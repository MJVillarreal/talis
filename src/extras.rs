//! Portapapeles de Windows, vistas previas, miniaturas, búsqueda en subcarpetas y vigilancia.

use std::{
    collections::HashMap,
    fs,
    path::{Path, PathBuf},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering::Relaxed},
        mpsc,
    },
};

use clipboard_win::{Clipboard, Getter, formats, raw, register_format};
use futures::channel::mpsc::UnboundedSender;
use gpui::RenderImage;
use notify::Watcher as _;

use crate::Entry;

/// Despierta a la interfaz desde otro hilo.
#[derive(Clone)]
pub struct Wake(pub UnboundedSender<()>);

impl Wake {
    pub fn ping(&self) {
        // Sin ventana ya no hay a quién avisar.
        let _ = self.0.unbounded_send(());
    }
}

const EFFECT_FORMAT: &str = "Preferred DropEffect";

/// Pone los archivos en el portapapeles como lo hace el Explorador.
pub fn clipboard_set(paths: &[PathBuf], cut: bool) -> Result<(), String> {
    let text = |e: clipboard_win::ErrorCode| format!("Portapapeles: {e}");
    let _open = Clipboard::new_attempts(10).map_err(text)?;
    raw::empty().map_err(text)?;
    let list: Vec<String> = paths.iter().map(|p| p.to_string_lossy().into_owned()).collect();
    raw::set_file_list_with(&list, clipboard_win::options::NoClear).map_err(text)?;
    if let Some(format) = register_format(EFFECT_FORMAT) {
        let effect: u32 = if cut { 2 } else { 5 };
        raw::set_without_clear(format.get(), &effect.to_le_bytes()).map_err(text)?;
    }
    Ok(())
}

/// Archivos del portapapeles y si hay que moverlos.
pub fn clipboard_get() -> Option<(Vec<PathBuf>, bool)> {
    let _open = Clipboard::new_attempts(10).ok()?;
    let mut paths: Vec<PathBuf> = Vec::new();
    formats::FileList.read_clipboard(&mut paths).ok()?;
    let mut effect = Vec::new();
    if let Some(format) = register_format(EFFECT_FORMAT) {
        let _ = raw::get_vec(format.get(), &mut effect);
    }
    let cut = effect.first().is_some_and(|e| e & 2 != 0 && e & 1 == 0);
    (!paths.is_empty()).then_some((paths, cut))
}

pub fn clipboard_has_files() -> bool {
    raw::is_format_avail(formats::CF_HDROP)
}

/// Tras mover lo cortado, el portapapeles apunta a rutas que ya no existen.
pub fn clipboard_clear() {
    if let Ok(_open) = Clipboard::new_attempts(10) {
        let _ = raw::empty();
    }
}

fn kind(path: &Path) -> String {
    path.extension()
        .map(|e| e.to_string_lossy().to_lowercase())
        .unwrap_or_default()
}

pub fn is_image(path: &Path) -> bool {
    matches!(
        kind(path).as_str(),
        "png" | "jpg" | "jpeg" | "gif" | "bmp" | "webp" | "svg" | "tif" | "tiff" | "ico"
    )
}

/// Lo que reproduce mpv. Sin `.ts`: casi siempre es código.
fn is_media(path: &Path) -> bool {
    matches!(
        kind(path).as_str(),
        "mp4" | "mkv" | "mov" | "avi" | "webm" | "wmv" | "flv" | "m4v" | "mpg" | "mpeg" | "m2ts" | "3gp"
            | "mp3" | "wav" | "flac" | "ogg" | "m4a" | "aac" | "opus" | "wma"
    )
}

/// GPUI espera BGRA sin premultiplicar.
fn to_frame(mut pixels: image::RgbaImage, premultiplied: bool) -> image::Frame {
    for p in pixels.chunks_exact_mut(4) {
        let alpha = u16::from(p[3]);
        if premultiplied && alpha > 0 && alpha < 255 {
            for c in &mut p[..3] {
                *c = (u16::from(*c) * 255 / alpha).min(255) as u8;
            }
        }
        p.swap(0, 2);
    }
    image::Frame::new(pixels)
}

fn render(pixels: image::RgbaImage, premultiplied: bool) -> Arc<RenderImage> {
    Arc::new(RenderImage::new(vec![to_frame(pixels, premultiplied)]))
}

fn shrunk(picture: image::DynamicImage, max: u32) -> image::RgbaImage {
    if picture.width() > max || picture.height() > max {
        picture.thumbnail(max, max).to_rgba8()
    } else {
        picture.to_rgba8()
    }
}

fn vector(path: &Path, max: u32) -> Option<Arc<RenderImage>> {
    use resvg::{tiny_skia, usvg};
    // Las fuentes del sistema se leen una sola vez, y solo si hay texto que dibujar.
    static FONTS: std::sync::LazyLock<usvg::FontdbResolver> =
        std::sync::LazyLock::new(usvg::FontdbResolver::system);
    let resolvers = usvg::Resolvers { font: &*FONTS, ..Default::default() };
    let tree = usvg::Tree::from_data(&fs::read(path).ok()?, &usvg::Options::default(), &resolvers).ok()?;
    let size = tree.size();
    let scale = max as f32 / size.width().max(size.height());
    let mut pixmap = tiny_skia::Pixmap::new(
        (size.width() * scale).ceil() as u32,
        (size.height() * scale).ceil() as u32,
    )?;
    let transform = tiny_skia::Transform::from_scale(scale, scale);
    resvg::render(&tree, transform, &mut pixmap.as_mut());
    let pixels = image::RgbaImage::from_raw(pixmap.width(), pixmap.height(), pixmap.take())?;
    Some(render(pixels, true))
}

fn thumbnail(path: &Path, max: u32) -> Option<Arc<RenderImage>> {
    if kind(path) == "svg" {
        return vector(path, max);
    }
    let mut reader = image::ImageReader::open(path).ok()?.with_guessed_format().ok()?;
    // Un archivo dañado o enorme no debe agotar la memoria.
    let mut limits = image::Limits::default();
    limits.max_alloc = Some(256 << 20);
    reader.limits(limits);
    Some(render(shrunk(reader.decode().ok()?, max), false))
}

/// GIF o WebP animado, como una sola imagen de varios fotogramas.
// shortcut: 200 fotogramas como mucho, para acotar la memoria.
fn frames(path: &Path) -> Option<Arc<RenderImage>> {
    use image::{AnimationDecoder, codecs::gif::GifDecoder, codecs::webp::WebPDecoder};
    let file = std::io::BufReader::new(fs::File::open(path).ok()?);
    let frames = match kind(path).as_str() {
        "gif" => GifDecoder::new(file).ok()?.into_frames(),
        "webp" => {
            let decoder = WebPDecoder::new(file).ok()?;
            if !decoder.has_animation() {
                return None;
            }
            decoder.into_frames()
        }
        _ => return None,
    };
    let all: Vec<_> = frames
        .take(200)
        .map_while(Result::ok)
        .map(|frame| {
            let (num, den) = frame.delay().numer_denom_ms();
            // Como los navegadores: un retardo casi nulo significa "rápido", no "sin pausa".
            let delay = if num / den.max(1) < 20 {
                image::Delay::from_numer_denom_ms(100, 1)
            } else {
                frame.delay()
            };
            let pixels = shrunk(frame.into_buffer().into(), 800);
            let still = to_frame(pixels, false);
            image::Frame::from_parts(still.into_buffer(), 0, 0, delay)
        })
        .collect();
    (all.len() > 1).then(|| Arc::new(RenderImage::new(all)))
}

const TEXT_LIMIT: usize = 32 << 10;

/// Texto de un XML de ofimática, con un salto de línea por párrafo.
fn xml_text(xml: &str, out: &mut String) {
    for part in xml.split('<') {
        let Some((tag, text)) = part.split_once('>') else {
            continue;
        };
        if matches!(tag, "/w:p" | "/a:p" | "/text:p" | "/text:h" | "w:br/") {
            out.push('\n');
        }
        // Los códigos de campo de Word no son texto del documento.
        if !tag.starts_with("w:instrText") && !tag.starts_with('?') {
            let text = text.replace("&lt;", "<").replace("&gt;", ">");
            let text = text.replace("&quot;", "\"").replace("&apos;", "'").replace("&amp;", "&");
            out.push_str(&text);
        }
    }
}

/// Solo el texto: sin el diseño del documento.
fn office_text(path: &Path) -> Option<String> {
    let kind = kind(path);
    let mut zip = zip::ZipArchive::new(fs::File::open(path).ok()?).ok()?;
    let parts: Vec<String> = match kind.as_str() {
        "docx" => vec!["word/document.xml".into()],
        "pptx" => (1..=50).map(|n| format!("ppt/slides/slide{n}.xml")).collect(),
        _ => vec!["content.xml".into()],
    };
    let mut out = String::new();
    for name in parts {
        let Ok(part) = zip.by_name(&name) else {
            break;
        };
        let mut xml = Vec::new();
        std::io::Read::read_to_end(&mut std::io::Read::take(part, 4 << 20), &mut xml).ok()?;
        xml_text(&String::from_utf8_lossy(&xml), &mut out);
        out.push('\n');
        if out.len() > TEXT_LIMIT {
            break;
        }
    }
    (!out.trim().is_empty()).then_some(out)
}

/// Las primeras filas de las primeras hojas.
fn sheet_text(path: &Path) -> Option<String> {
    use calamine::Reader as _;
    let mut book = calamine::open_workbook_auto(path).ok()?;
    let mut out = String::new();
    for name in book.sheet_names().into_iter().take(3) {
        let range = book.worksheet_range(&name).ok()?;
        out += &format!("— {name} —\n");
        for row in range.rows().take(100) {
            let cells: Vec<String> = row.iter().map(ToString::to_string).collect();
            out += &cells.join("  |  ");
            out.push('\n');
        }
        out.push('\n');
    }
    Some(out)
}

// shortcut: las 10 primeras páginas; dibujar según se desplaza si hace falta ver más.
fn pdf_pages(path: &Path) -> Option<Vec<Arc<RenderImage>>> {
    use hayro::{PixmapSettings, RenderCache, RenderSettings, hayro_interpret::InterpreterSettings};
    let pdf = hayro::hayro_syntax::Pdf::new(fs::read(path).ok()?).ok()?;
    let cache = RenderCache::new();
    let pages: Vec<_> = pdf
        .pages()
        .iter()
        .take(10)
        .filter_map(|page| {
            let (width, height) = page.render_dimensions();
            let scale = (1000.0 / width).min(1600.0 / height);
            let settings = PixmapSettings {
                x_scale: scale,
                y_scale: scale,
                bg_color: hayro::vello_cpu::color::palette::css::WHITE,
            };
            let pixels = hayro::render(
                page,
                &cache,
                &InterpreterSettings::default(),
                &RenderSettings::default(),
                &settings,
            );
            let (width, height) = (u32::from(pixels.width()), u32::from(pixels.height()));
            let data = pixels.data_as_u8_slice().to_vec();
            image::RgbaImage::from_raw(width, height, data).map(|p| render(p, true))
        })
        .collect();
    (!pages.is_empty()).then_some(pages)
}

pub enum Preview {
    /// Una imagen, o las páginas de un documento.
    Pages(Vec<Arc<RenderImage>>),
    Text(String),
    /// Imagen animada.
    Frames(Arc<RenderImage>),
    /// Vídeo o audio: ruta real que se le pasa al reproductor.
    Media(PathBuf),
    Nothing(&'static str),
}

/// Lo que se enseña al pulsar Espacio.
pub fn preview(path: &Path) -> Preview {
    // Un archivo dañado no debe dejar la vista cargando para siempre.
    std::panic::catch_unwind(|| read_preview(path))
        .unwrap_or(Preview::Nothing("No se pudo leer el archivo"))
}

fn read_preview(path: &Path) -> Preview {
    let temporary;
    let path = if crate::zips::split(path).is_some_and(|(_, inner)| !inner.as_os_str().is_empty()) {
        match crate::zips::extract_temp(path) {
            Ok(p) => {
                temporary = p;
                &temporary
            }
            Err(_) => return Preview::Nothing("No se pudo extraer del archivo comprimido"),
        }
    } else {
        path
    };
    if path.is_dir() {
        return Preview::Nothing("Carpeta");
    }
    if is_media(path) {
        return Preview::Media(path.to_owned());
    }
    if let Some(frames) = frames(path) {
        return Preview::Frames(frames);
    }
    if is_image(path) {
        return thumbnail(path, 1600).map_or(Preview::Nothing("No se pudo leer la imagen"), |p| {
            Preview::Pages(vec![p])
        });
    }
    match kind(path).as_str() {
        "pdf" => {
            return pdf_pages(path).map_or(Preview::Nothing("No se pudo leer el PDF"), Preview::Pages);
        }
        "docx" | "pptx" | "odt" | "odp" => {
            return office_text(path)
                .map_or(Preview::Nothing("No se pudo leer el documento"), Preview::Text);
        }
        "xlsx" | "xlsm" | "xlsb" | "xls" | "ods" => {
            return sheet_text(path)
                .map_or(Preview::Nothing("No se pudo leer la hoja de cálculo"), Preview::Text);
        }
        _ => {}
    }
    let mut start = Vec::new();
    let read = fs::File::open(path)
        .and_then(|f| std::io::Read::read_to_end(&mut std::io::Read::take(f, TEXT_LIMIT as u64), &mut start));
    match read {
        // Un byte cero delata un archivo binario.
        Ok(_) if !start.contains(&0) => Preview::Text(String::from_utf8_lossy(&start).into_owned()),
        Ok(_) => Preview::Nothing("Sin vista previa para este tipo de archivo"),
        Err(_) => Preview::Nothing("No se pudo abrir el archivo"),
    }
}

/// Miniaturas decodificadas en otro hilo, solo para lo que llega a verse.
pub struct Thumbs {
    ask: mpsc::Sender<PathBuf>,
    done: mpsc::Receiver<(PathBuf, Option<Arc<RenderImage>>)>,
    cache: HashMap<PathBuf, Option<Arc<RenderImage>>>,
}

impl Thumbs {
    pub fn new(wake: Wake) -> Self {
        let (ask, asked) = mpsc::channel::<PathBuf>();
        let (send, done) = mpsc::channel();
        std::thread::spawn(move || {
            // Termina solo cuando se descarta `Thumbs`.
            for path in asked {
                let image = thumbnail(&path, 256);
                if send.send((path, image)).is_err() {
                    break;
                }
                wake.ping();
            }
        });
        Self { ask, done, cache: HashMap::new() }
    }

    pub fn get(&mut self, path: &Path) -> Option<Arc<RenderImage>> {
        self.cache.extend(self.done.try_iter());
        if !self.cache.contains_key(path) {
            self.cache.insert(path.to_owned(), None);
            let _ = self.ask.send(path.to_owned());
        }
        self.cache[path].clone()
    }

    /// Lo decodificado, para liberar sus texturas al cambiar de carpeta.
    pub fn images(&mut self) -> impl Iterator<Item = Arc<RenderImage>> + '_ {
        self.cache.extend(self.done.try_iter());
        self.cache.drain().filter_map(|(_, image)| image)
    }
}

/// Búsqueda recursiva en marcha. Al descartarla, el hilo se detiene.
pub struct Search {
    pub found: mpsc::Receiver<Entry>,
    stop: Arc<AtomicBool>,
}

impl Drop for Search {
    fn drop(&mut self) {
        self.stop.store(true, Relaxed);
    }
}

// shortcut: se corta en 5.000 resultados; paginar si hiciera falta ver más.
const MAX_RESULTS: usize = 5000;

pub fn search(root: PathBuf, needle: &str, hidden: bool, wake: Wake) -> Search {
    let (send, found) = mpsc::channel();
    let stop = Arc::new(AtomicBool::new(false));
    let (needle, stopped) = (needle.to_lowercase(), stop.clone());
    std::thread::spawn(move || {
        let mut pending = vec![root];
        let mut count = 0;
        while let Some(dir) = pending.pop() {
            let Ok(entries) = fs::read_dir(&dir) else {
                continue; // sin permiso: se salta
            };
            for entry in entries.flatten() {
                if stopped.load(Relaxed) || count >= MAX_RESULTS {
                    return;
                }
                let entry = Entry::from(entry);
                if entry.hidden && !hidden {
                    continue;
                }
                // No se entra en enlaces: podrían formar bucles.
                if entry.is_dir && !entry.path.is_symlink() {
                    pending.push(entry.path.clone());
                }
                if entry.name.to_lowercase().contains(&needle) {
                    count += 1;
                    if send.send(entry).is_err() {
                        return;
                    }
                    wake.ping();
                }
            }
        }
        wake.ping();
    });
    Search { found, stop }
}

/// Avisa de cambios en una carpeta (sin subcarpetas).
pub struct Watch {
    pub path: PathBuf,
    pub dirty: Arc<AtomicBool>,
    _watcher: notify::RecommendedWatcher,
}

pub fn watch(path: &Path, wake: Wake) -> Option<Watch> {
    let dirty = Arc::new(AtomicBool::new(false));
    let flag = dirty.clone();
    let mut watcher = notify::recommended_watcher(move |event: notify::Result<notify::Event>| {
        if event.is_ok_and(|e| !e.kind.is_access()) {
            flag.store(true, Relaxed);
            wake.ping();
        }
    })
    .ok()?;
    watcher.watch(path, notify::RecursiveMode::NonRecursive).ok()?;
    Some(Watch { path: path.to_owned(), dirty, _watcher: watcher })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn previsualiza_svg_animacion_y_texto_de_word() {
        let root = std::env::temp_dir().join(format!("explorador-tipos-{}", std::process::id()));
        fs::create_dir_all(&root).unwrap();
        let svg = root.join("a.svg");
        fs::write(&svg, "<svg xmlns='http://www.w3.org/2000/svg' width='20' height='10'/>").unwrap();
        assert!(matches!(preview(&svg), Preview::Pages(p) if u32::from(p[0].size(0).width) == 1600));

        let gif = root.join("a.gif");
        let mut encoder = image::codecs::gif::GifEncoder::new(fs::File::create(&gif).unwrap());
        for shade in [0, 255] {
            let buffer = image::RgbaImage::from_pixel(2, 2, image::Rgba([shade, 0, 0, 255]));
            encoder.encode_frame(image::Frame::new(buffer)).unwrap();
        }
        drop(encoder);
        assert!(matches!(preview(&gif), Preview::Frames(f) if f.frame_count() == 2));

        let mut text = String::new();
        xml_text("<w:p><w:t>uno &amp; dos</w:t></w:p><w:p><w:t>tres</w:t></w:p>", &mut text);
        assert_eq!(text, "uno & dos\ntres\n");
        assert!(matches!(preview(&root.join("v.MP4")), Preview::Media(_)));
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn previsualiza_pdf() {
        let root = std::env::temp_dir().join(format!("explorador-vista-{}", std::process::id()));
        fs::create_dir_all(&root).unwrap();
        let pdf = root.join("a.pdf");
        fs::write(&pdf, "%PDF-1.4\n1 0 obj<</Type/Catalog/Pages 2 0 R>>endobj\n\
            2 0 obj<</Type/Pages/Kids[3 0 R]/Count 1>>endobj\n\
            3 0 obj<</Type/Page/Parent 2 0 R/MediaBox[0 0 200 100]>>endobj\n\
            trailer<</Root 1 0 R>>\n%%EOF").unwrap();
        let size = |p: &[Arc<RenderImage>]| (u32::from(p[0].size(0).width), u32::from(p[0].size(0).height));
        assert!(matches!(preview(&pdf), Preview::Pages(p) if size(&p) == (1000, 500)));
        fs::write(&pdf, "%PDF roto").unwrap();
        assert!(matches!(preview(&pdf), Preview::Nothing(_)));

        fs::remove_dir_all(root).unwrap();
    }
}
