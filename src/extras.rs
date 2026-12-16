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
/// ¿Hay otra ventana (o nada de esta aplicación) bajo el cursor? Sirve para saber cuándo un
/// arrastre sale hacia otro programa, también si esa ventana se solapa con la nuestra.
pub fn cursor_outside(hwnd: isize) -> bool {
    #[repr(C)]
    struct Point {
        x: i32,
        y: i32,
    }
    #[link(name = "user32")]
    unsafe extern "system" {
        fn GetCursorPos(point: *mut Point) -> i32;
        fn WindowFromPoint(point: Point) -> isize;
        fn GetAncestor(hwnd: isize, flags: u32) -> isize;
    }
    const GA_ROOT: u32 = 2;
    let mut at = Point { x: 0, y: 0 };
    unsafe {
        if GetCursorPos(&mut at) == 0 {
            return false;
        }
        // La ventana del vídeo es hija de la nuestra: su raíz sigue siendo `hwnd`.
        GetAncestor(WindowFromPoint(at), GA_ROOT) != hwnd
    }
}

/// Arrastre nativo de Windows con estos archivos (como el del Explorador): se puede soltar en
/// cualquier programa. Bloquea hasta que se suelta: Windows exige hacerlo en el hilo que recibió
/// el clic. Si algo se mueve, el vigilante de la carpeta refresca la lista.
pub fn drag_out(paths: &[PathBuf]) {
    use std::{ffi::c_void, os::windows::ffi::OsStrExt as _};
    #[repr(C)]
    struct Guid(u32, u16, u16, [u8; 8]);
    const IID_IDATAOBJECT: Guid = Guid(0x0000_010e, 0, 0, [0xc0, 0, 0, 0, 0, 0, 0, 0x46]);
    #[link(name = "shell32")]
    unsafe extern "system" {
        fn ILCreateFromPathW(path: *const u16) -> *mut c_void;
        fn ILFree(pidl: *mut c_void);
        fn ILFindLastID(pidl: *const c_void) -> *const c_void;
        fn SHCreateDataObject(parent: *const c_void, count: u32, children: *const *const c_void, inner: *mut c_void, iid: *const Guid, out: *mut *mut c_void) -> i32;
        fn SHDoDragDrop(hwnd: isize, data: *mut c_void, source: *mut c_void, ok: u32, effect: *mut u32) -> i32;
    }
    #[link(name = "user32")]
    unsafe extern "system" {
        fn ReleaseCapture() -> i32;
    }
    unsafe {
        // GPUI mantiene capturado el ratón con el botón pulsado; el arrastre de Windows lo necesita libre.
        ReleaseCapture();
        let wide = |p: &Path| p.as_os_str().encode_wide().chain([0]).collect::<Vec<u16>>();
        // Carpeta padre y elementos relativos a ella, como hace el Explorador: así el objeto ofrece
        // los archivos también como lista HDROP, que es lo que leen la mayoría de programas.
        let parent_path = paths.first().and_then(|p| p.parent());
        let parent = parent_path.map_or(std::ptr::null_mut(), |p| ILCreateFromPathW(wide(p).as_ptr()));
        let pidls: Vec<*mut c_void> = paths
            .iter()
            .filter(|p| p.parent() == parent_path)
            .map(|p| ILCreateFromPathW(wide(p).as_ptr()))
            .filter(|p| !p.is_null())
            .collect();
        let mut object: *mut c_void = std::ptr::null_mut();
        if !pidls.is_empty() && !parent.is_null() {
            let children: Vec<*const c_void> = pidls.iter().map(|p| ILFindLastID(*p)).collect();
            SHCreateDataObject(parent, children.len() as u32, children.as_ptr(), std::ptr::null_mut(), &IID_IDATAOBJECT, &mut object);
        }
        if !object.is_null() {
            let mut effect = 0u32;
            // COPY | MOVE | LINK. Sin origen propio: Windows pone el del Explorador.
            SHDoDragDrop(0, object, std::ptr::null_mut(), 7, &mut effect);
            // Release: tercera entrada de la tabla de métodos de todo objeto COM.
            let table = *object.cast::<*const usize>();
            let release: unsafe extern "system" fn(*mut c_void) -> u32 = std::mem::transmute(*table.add(2));
            release(object);
        }
        for pidl in pidls.into_iter().chain([parent]).filter(|p| !p.is_null()) {
            ILFree(pidl);
        }
    }
}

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

/// Programas y accesos directos: su miniatura es el icono que les pone Windows.
fn has_own_icon(path: &Path) -> bool {
    matches!(kind(path).as_str(), "exe" | "lnk" | "msi") || path.starts_with("shell:AppsFolder")
}

/// Lo que en la lista y en la cuadrícula se ve con su propio dibujo.
pub fn has_thumbnail(path: &Path) -> bool {
    is_image(path) || has_own_icon(path)
}

/// El icono que Windows muestra para este archivo (`IShellItemImageFactory`). El hilo ha de tener COM.
pub fn shell_icon(path: &Path) -> Option<Arc<RenderImage>> {
    use std::{ffi::c_void, os::windows::ffi::OsStrExt as _};
    #[repr(C)]
    struct Guid(u32, u16, u16, [u8; 8]);
    const IID_IMAGE_FACTORY: Guid = Guid(0xbcc1_8b79, 0xba16, 0x442f, [0x80, 0xc4, 0x8a, 0x59, 0xc3, 0x0c, 0x46, 0x3b]);
    #[repr(C)]
    struct Size(i32, i32);
    #[link(name = "shell32")]
    unsafe extern "system" {
        fn SHCreateItemFromParsingName(path: *const u16, context: *mut c_void, iid: *const Guid, out: *mut *mut c_void) -> i32;
    }
    #[link(name = "gdi32")]
    unsafe extern "system" {
        fn DeleteObject(object: isize) -> i32;
    }
    const SIIGBF_ICONONLY: u32 = 0x4;
    let wide: Vec<u16> = path.as_os_str().encode_wide().chain([0]).collect();
    unsafe {
        let mut factory: *mut c_void = std::ptr::null_mut();
        if SHCreateItemFromParsingName(wide.as_ptr(), std::ptr::null_mut(), &IID_IMAGE_FACTORY, &mut factory) < 0 || factory.is_null() {
            return None;
        }
        let table = *factory.cast::<*const usize>();
        // Método 3: GetImage(tamaño, opciones, &bitmap). Método 2: Release.
        let get: unsafe extern "system" fn(*mut c_void, Size, u32, *mut isize) -> i32 = std::mem::transmute(*table.add(3));
        let release: unsafe extern "system" fn(*mut c_void) -> u32 = std::mem::transmute(*table.add(2));
        let mut bitmap = 0isize;
        let got = get(factory, Size(128, 128), SIIGBF_ICONONLY, &mut bitmap);
        release(factory);
        if got < 0 {
            return None;
        }
        let icon = crate::shellmenu::icon_of(bitmap);
        DeleteObject(bitmap);
        icon.map(|i| i.0)
    }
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

pub(crate) fn render(pixels: image::RgbaImage, premultiplied: bool) -> Arc<RenderImage> {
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
    if has_own_icon(path) {
        return shell_icon(path);
    }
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

/// Los fotogramas de un GIF o WebP animado, de uno en uno.
fn frame_source(path: &Path) -> Option<image::Frames<'static>> {
    use image::{AnimationDecoder, codecs::gif::GifDecoder, codecs::webp::WebPDecoder};
    let file = std::io::BufReader::new(fs::File::open(path).ok()?);
    match kind(path).as_str() {
        "gif" => Some(GifDecoder::new(file).ok()?.into_frames()),
        "webp" => {
            let decoder = WebPDecoder::new(file).ok()?;
            decoder.has_animation().then(|| decoder.into_frames())
        }
        _ => None,
    }
}

/// Un fotograma listo para pintar: con el retardo corregido y reducido a 800 px como mucho.
fn prepared(frame: image::Frame) -> image::Frame {
    let (num, den) = frame.delay().numer_denom_ms();
    // Como los navegadores: un retardo casi nulo significa "rápido", no "sin pausa".
    let delay = if num / den.max(1) < 20 { image::Delay::from_numer_denom_ms(100, 1) } else { frame.delay() };
    let pixels = shrunk(frame.into_buffer().into(), 800);
    let still = to_frame(pixels, false);
    image::Frame::from_parts(still.into_buffer(), 0, 0, delay)
}

/// Memoria máxima de los fotogramas de una animación (en vez de un número fijo de ellos: un GIF pequeño
/// cabe con miles de fotogramas, y uno enorme con pocos).
const ANIMATION_BUDGET: usize = 192 << 20;

/// Todos los fotogramas que caben en el presupuesto, como una sola imagen animada.
fn all_frames(path: &Path) -> Option<Arc<RenderImage>> {
    let (mut bytes, mut all) = (0usize, Vec::new());
    for frame in frame_source(path)? {
        let Ok(frame) = frame else { break };
        let frame = prepared(frame);
        bytes += frame.buffer().as_raw().len();
        all.push(frame);
        if bytes > ANIMATION_BUDGET || all.len() >= 5000 {
            break;
        }
    }
    (all.len() > 1).then(|| Arc::new(RenderImage::new(all)))
}

/// GIF o WebP animado: se enseña el primer fotograma al instante y la animación completa llega después,
/// decodificada en otro hilo.
fn animation(path: &Path, wake: &Wake) -> Option<Preview> {
    let mut source = frame_source(path)?;
    let first = prepared(source.next()?.ok()?);
    // Sin un segundo fotograma no es una animación.
    source.next()?.ok()?;
    let still = Arc::new(RenderImage::new(vec![first]));
    let (send, full) = mpsc::channel();
    let (path, wake) = (path.to_owned(), wake.clone());
    std::thread::spawn(move || {
        if let Some(all) = all_frames(&path) {
            let _ = send.send(all);
            wake.ping();
        }
    });
    Some(Preview::Animation { still, full })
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

/// Una hoja ya leída: sus filas y el ancho en píxeles de cada columna.
pub struct Sheet {
    pub rows: Vec<Vec<String>>,
    pub widths: Vec<f32>,
}

pub enum SheetMsg {
    /// Los nombres de las hojas, en cuanto se abre el libro.
    Names(Vec<String>),
    Sheet(usize, Arc<Sheet>),
}

/// Un libro de cálculo: se abre y se lee en otro hilo, hoja a hoja, solo las que se piden.
pub struct Workbook {
    ask: mpsc::Sender<usize>,
    pub ready: mpsc::Receiver<SheetMsg>,
}

impl Workbook {
    pub fn want(&self, sheet: usize) {
        let _ = self.ask.send(sheet);
    }
}

/// Lo máximo que se lee de una hoja.
const SHEET_ROWS: usize = 200_000;
const SHEET_COLS: usize = 200;

fn open_workbook(path: &Path, wake: &Wake) -> Workbook {
    use calamine::Reader as _;
    let (ask, asked) = mpsc::channel::<usize>();
    let (send, ready) = mpsc::channel();
    let (path, wake) = (path.to_owned(), wake.clone());
    std::thread::spawn(move || {
        let Ok(mut book) = calamine::open_workbook_auto(&path) else {
            let _ = send.send(SheetMsg::Names(Vec::new()));
            wake.ping();
            return;
        };
        let names = book.sheet_names();
        let _ = send.send(SheetMsg::Names(names.clone()));
        wake.ping();
        while let Ok(index) = asked.recv() {
            let Some(name) = names.get(index) else { continue };
            let range = book.worksheet_range(name).ok();
            let rows: Vec<Vec<String>> = range
                .iter()
                .flat_map(|r| r.rows())
                .take(SHEET_ROWS)
                .map(|row| {
                    row.iter()
                        .take(SHEET_COLS)
                        .map(|c| c.to_string().chars().take(300).collect::<String>())
                        .collect()
                })
                .collect();
            let columns = rows.iter().map(Vec::len).max().unwrap_or(0);
            // El ancho de cada columna sale de las primeras filas.
            let widths = (0..columns)
                .map(|c| {
                    let chars = rows.iter().take(300).filter_map(|r| r.get(c)).map(|s| s.chars().count()).max().unwrap_or(0);
                    (chars as f32 * 7.4 + 16.0).clamp(56.0, 320.0)
                })
                .collect();
            if send.send(SheetMsg::Sheet(index, Arc::new(Sheet { rows, widths }))).is_err() {
                return;
            }
            wake.ping();
        }
    });
    Workbook { ask, ready }
}

/// Tamaño de cada tramo que se lee de un archivo de texto.
const TEXT_CHUNK: usize = 256 << 10;

/// Un tramo de texto, cortado siempre al final de una línea (salvo el último).
pub struct TextChunk {
    pub text: String,
    /// Era el final del archivo.
    pub done: bool,
}

/// Lee un archivo de texto por tramos, cuando se piden.
pub struct TextLoader {
    ask: mpsc::Sender<()>,
    pub ready: mpsc::Receiver<TextChunk>,
}

impl TextLoader {
    /// Pide el siguiente tramo (si ya hay uno pedido, no pasa nada).
    pub fn more(&self) {
        let _ = self.ask.send(());
    }
}

fn read_fill(file: &mut fs::File, buffer: &mut [u8]) -> usize {
    let mut filled = 0;
    while filled < buffer.len() {
        match std::io::Read::read(file, &mut buffer[filled..]) {
            Ok(0) | Err(_) => break,
            Ok(n) => filled += n,
        }
    }
    filled
}

/// Hasta el final de la última línea completa: lo que sobra se arrastra al tramo siguiente. Sin ningún salto
/// de línea (una sola línea enorme), se corta donde toca.
fn cut_at_line(data: &[u8]) -> usize {
    data.iter().rposition(|&b| b == b'\n').map_or(data.len(), |i| i + 1)
}

/// Un archivo de texto: el primer tramo ya, y el resto a petición, en otro hilo.
fn text_file(path: &Path, wake: &Wake) -> Preview {
    let Ok(mut file) = fs::File::open(path) else { return Preview::Nothing("No se pudo abrir el archivo") };
    let mut first = vec![0u8; TEXT_CHUNK];
    let read = read_fill(&mut file, &mut first);
    first.truncate(read);
    // Un byte cero delata un archivo binario.
    if first.contains(&0) {
        return Preview::Nothing("Sin vista previa para este tipo de archivo");
    }
    if read < TEXT_CHUNK {
        return Preview::Text(String::from_utf8_lossy(&first).into_owned());
    }
    let cut = cut_at_line(&first);
    let mut carry = first.split_off(cut);
    let head = String::from_utf8_lossy(&first).into_owned();
    let (ask, asked) = mpsc::channel::<()>();
    let (send, ready) = mpsc::channel();
    let wake = wake.clone();
    std::thread::spawn(move || {
        // Cada petición lee un tramo; si llegan varias juntas, se contestan con uno.
        while asked.recv().is_ok() {
            while asked.try_recv().is_ok() {}
            let mut chunk = vec![0u8; TEXT_CHUNK];
            let read = read_fill(&mut file, &mut chunk);
            chunk.truncate(read);
            let mut data = std::mem::take(&mut carry);
            data.extend(chunk);
            let done = read < TEXT_CHUNK;
            let cut = if done { data.len() } else { cut_at_line(&data) };
            carry = data.split_off(cut);
            let text = String::from_utf8_lossy(&data).into_owned();
            if send.send(TextChunk { text, done }).is_err() {
                return;
            }
            wake.ping();
            if done {
                return;
            }
        }
    });
    Preview::TextFile { first: head, loader: TextLoader { ask, ready } }
}

/// Un PDF abierto. Se conocen las medidas de todas sus páginas desde el primer momento (así el documento
/// tiene su altura y su barra de desplazamiento ya), pero solo se dibujan las que se piden, en otro hilo.
pub struct Document {
    /// Ancho y alto en píxeles de cada página al dibujarla.
    pub sizes: Vec<(f32, f32)>,
    ask: mpsc::Sender<Vec<usize>>,
    /// Páginas ya dibujadas, según terminan.
    pub ready: mpsc::Receiver<(usize, Arc<RenderImage>)>,
}

impl Document {
    /// Las páginas que interesan, la más urgente primero. Sustituye a lo pedido antes: lo que ya no está en
    /// la lista deja de dibujarse. Al soltar el documento, el hilo termina.
    pub fn want(&self, pages: Vec<usize>) {
        let _ = self.ask.send(pages);
    }
}

/// Cuántas páginas se mantienen cargadas por delante y por detrás de las que se ven.
const PAGES_AHEAD: usize = 2;
const PAGES_BEHIND: usize = 2;

/// Las páginas que se ven con este desplazamiento: (primera, última). `tops` y `heights` son la posición
/// y el alto de cada una, y `view` el alto de la zona visible.
pub fn visible_pages(tops: &[f32], heights: &[f32], scrolled: f32, view: f32) -> (usize, usize) {
    let n = tops.len().min(heights.len());
    if n == 0 {
        return (0, 0);
    }
    let first = (0..n).find(|&i| tops[i] + heights[i] > scrolled).unwrap_or(n - 1);
    let last = (first..n).take_while(|&i| tops[i] < scrolled + view).last().unwrap_or(first);
    (first, last)
}

/// Qué páginas mantener cargadas, `(primera, última)`, y en qué orden pedirlas: primero las que se ven, luego
/// las siguientes (que es hacia donde se lee) y por último las anteriores.
pub fn load_plan(first: usize, last: usize, pages: usize) -> (usize, usize, Vec<usize>) {
    if pages == 0 {
        return (0, 0, Vec::new());
    }
    let last = last.min(pages - 1);
    let (lo, hi) = (first.saturating_sub(PAGES_BEHIND), (last + PAGES_AHEAD).min(pages - 1));
    let mut order: Vec<usize> = (first..=last).collect();
    order.extend(last + 1..=hi);
    order.extend((lo..first).rev());
    (lo, hi, order)
}

/// Abre el PDF y arranca el hilo que dibuja sus páginas a petición. Dibuja ya las tres primeras.
fn open_pdf(path: &Path, wake: Wake) -> Option<Document> {
    use hayro::{PixmapSettings, RenderCache, RenderSettings, hayro_interpret::InterpreterSettings};
    let pdf = hayro::hayro_syntax::Pdf::new(fs::read(path).ok()?).ok()?;
    let sizes: Vec<(f32, f32)> = pdf
        .pages()
        .iter()
        .map(|page| {
            let (width, height) = page.render_dimensions();
            let scale = (1000.0 / width).min(1600.0 / height);
            (width * scale, height * scale)
        })
        .collect();
    if sizes.is_empty() {
        return None;
    }
    let (ask, asked) = mpsc::channel::<Vec<usize>>();
    let (done, ready) = mpsc::channel();
    std::thread::spawn(move || {
        let cache = RenderCache::new();
        let mut pending: Vec<usize> = vec![0, 1, 2];
        loop {
            // Manda la lista más reciente: si llegó otra, lo que quedaba de la anterior ya no interesa.
            while let Ok(newer) = asked.try_recv() {
                pending = newer;
            }
            if pending.is_empty() {
                match asked.recv() {
                    Ok(list) => pending = list,
                    Err(_) => return, // se soltó el documento
                }
                continue;
            }
            let index = pending.remove(0);
            let Some(page) = pdf.pages().get(index) else { continue };
            let (width, height) = page.render_dimensions();
            let scale = (1000.0 / width).min(1600.0 / height);
            let settings = PixmapSettings { x_scale: scale, y_scale: scale, bg_color: hayro::vello_cpu::color::palette::css::WHITE };
            // Una página dañada no debe tumbar el resto: se salta.
            let drawn = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                hayro::render(page, &cache, &InterpreterSettings::default(), &RenderSettings::default(), &settings)
            }));
            let Ok(pixels) = drawn else { continue };
            let (width, height) = (u32::from(pixels.width()), u32::from(pixels.height()));
            let Some(image) = image::RgbaImage::from_raw(width, height, pixels.data_as_u8_slice().to_vec()) else { continue };
            if done.send((index, render(image, true))).is_err() {
                return;
            }
            wake.ping();
        }
    });
    Some(Document { sizes, ask, ready })
}

pub enum Preview {
    /// Una imagen, o las páginas de un documento.
    Pages(Vec<Arc<RenderImage>>),
    /// Un PDF: sus páginas se dibujan según se necesitan.
    Document(Document),
    Text(String),
    /// Imagen animada: el primer fotograma ya, y la animación completa cuando termine de decodificarse.
    Animation { still: Arc<RenderImage>, full: mpsc::Receiver<Arc<RenderImage>> },
    /// Un libro de cálculo: sus hojas se leen al pedirlas.
    Sheets(Workbook),
    /// Un archivo de texto grande: el primer tramo, y el resto a petición.
    TextFile { first: String, loader: TextLoader },
    /// Vídeo o audio: ruta real que se le pasa al reproductor.
    Media(PathBuf),
    Nothing(&'static str),
}

/// Lo que se enseña al pulsar Espacio.
pub fn preview(path: &Path, wake: &Wake) -> Preview {
    // Un archivo dañado no debe dejar la vista cargando para siempre.
    std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| read_preview(path, wake)))
        .unwrap_or(Preview::Nothing("No se pudo leer el archivo"))
}

fn read_preview(path: &Path, wake: &Wake) -> Preview {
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
    if let Some(animation) = animation(path, wake) {
        return animation;
    }
    if is_image(path) {
        return thumbnail(path, 1600).map_or(Preview::Nothing("No se pudo leer la imagen"), |p| {
            Preview::Pages(vec![p])
        });
    }
    match kind(path).as_str() {
        "pdf" => {
            return open_pdf(path, wake.clone()).map_or(Preview::Nothing("No se pudo leer el PDF"), Preview::Document);
        }
        "docx" | "pptx" | "odt" | "odp" => {
            return office_text(path)
                .map_or(Preview::Nothing("No se pudo leer el documento"), Preview::Text);
        }
        "xlsx" | "xlsm" | "xlsb" | "xls" | "ods" => return Preview::Sheets(open_workbook(path, wake)),
        _ => {}
    }
    text_file(path, wake)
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
            #[link(name = "ole32")]
            unsafe extern "system" {
                fn OleInitialize(reserved: *mut std::ffi::c_void) -> i32;
                fn OleUninitialize();
            }
            unsafe { OleInitialize(std::ptr::null_mut()) };
            // Termina solo cuando se descarta `Thumbs`.
            for path in asked {
                // De lo que solo está en la nube no se lee nada: hacerlo lo descargaría.
                use std::os::windows::fs::MetadataExt as _;
                let away = fs::symlink_metadata(&path).is_ok_and(|m| crate::cloud::online_only(m.file_attributes()));
                let image = if away { None } else { thumbnail(&path, 256) };
                if send.send((path, image)).is_err() {
                    break;
                }
                wake.ping();
            }
            unsafe { OleUninitialize() };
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

#[derive(Clone, Copy, PartialEq)]
pub enum Shown {
    Tag(usize),
    Recent,
}

/// Búsqueda recursiva en marcha. Al descartarla, el hilo se detiene.
pub struct Search {
    pub found: mpsc::Receiver<Entry>,
    stop: Arc<AtomicBool>,
    /// El hilo ya terminó de buscar (para mostrar "Buscando…" mientras no).
    done: Arc<AtomicBool>,
    /// No es una búsqueda por nombre: se está viendo una lista (una etiqueta o los recientes).
    pub shown: Option<Shown>,
}

/// Al soltarse, marca la búsqueda como terminada y avisa a la ventana: así se cubre cualquier salida del hilo.
pub struct Finish(Arc<AtomicBool>, Wake);

impl Finish {
    pub fn new(done: Arc<AtomicBool>, wake: Wake) -> Finish {
        Finish(done, wake)
    }
}

impl Drop for Finish {
    fn drop(&mut self) {
        self.0.store(true, Relaxed);
        self.1.ping();
    }
}

impl Drop for Search {
    fn drop(&mut self) {
        self.stop.store(true, Relaxed);
    }
}

impl Search {
    /// Una búsqueda cuyos resultados los manda otro (el índice) por este canal.
    pub fn new(found: mpsc::Receiver<Entry>) -> Search {
        Search { found, stop: Arc::new(AtomicBool::new(false)), done: Arc::new(AtomicBool::new(false)), shown: None }
    }

    pub fn done_flag(&self) -> Arc<AtomicBool> {
        self.done.clone()
    }

    /// ¿Ya no queda nada por buscar?
    pub fn finished(&self) -> bool {
        self.done.load(Relaxed)
    }

    /// Se activa al soltar la búsqueda: quien produce los resultados debe dejar de hacerlo.
    pub fn stop_flag(&self) -> Arc<AtomicBool> {
        self.stop.clone()
    }
}

// shortcut: se corta en 5.000 resultados; paginar si hiciera falta ver más.
const MAX_RESULTS: usize = 5000;

pub fn search(root: PathBuf, needle: &str, hidden: bool, wake: Wake) -> Search {
    let (send, found) = mpsc::channel();
    let stop = Arc::new(AtomicBool::new(false));
    let done = Arc::new(AtomicBool::new(false));
    let (needle, stopped, finished) = (needle.to_lowercase(), stop.clone(), done.clone());
    std::thread::spawn(move || {
        let _finish = Finish::new(finished, wake.clone());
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
    Search { found, stop, done, shown: None }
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
    fn un_programa_tiene_su_icono() {
        #[link(name = "ole32")]
        unsafe extern "system" {
            fn OleInitialize(reserved: *mut std::ffi::c_void) -> i32;
        }
        unsafe { OleInitialize(std::ptr::null_mut()) };
        let windows = std::env::var("WINDIR").unwrap();
        assert!(thumbnail(&Path::new(&windows).join("explorer.exe"), 256).is_some());
    }

    /// Un aviso que no llega a nadie: las pruebas no tienen ventana.
    fn quiet() -> Wake {
        let (tx, _rx) = futures::channel::mpsc::unbounded();
        Wake(tx)
    }

    #[test]
    fn previsualiza_svg_animacion_y_texto_de_word() {
        let root = std::env::temp_dir().join(format!("explorador-tipos-{}", std::process::id()));
        fs::create_dir_all(&root).unwrap();
        let svg = root.join("a.svg");
        fs::write(&svg, "<svg xmlns='http://www.w3.org/2000/svg' width='20' height='10'/>").unwrap();
        assert!(matches!(preview(&svg, &quiet()), Preview::Pages(p) if u32::from(p[0].size(0).width) == 1600));

        let gif = root.join("a.gif");
        let mut encoder = image::codecs::gif::GifEncoder::new(fs::File::create(&gif).unwrap());
        for shade in [0, 255] {
            let buffer = image::RgbaImage::from_pixel(2, 2, image::Rgba([shade, 0, 0, 255]));
            encoder.encode_frame(image::Frame::new(buffer)).unwrap();
        }
        drop(encoder);
        // El primer fotograma llega ya; la animación completa, después.
        let Preview::Animation { still, full } = preview(&gif, &quiet()) else { panic!("un GIF de dos fotogramas es una animación") };
        assert_eq!(still.frame_count(), 1);
        assert_eq!(full.recv_timeout(std::time::Duration::from_secs(20)).unwrap().frame_count(), 2);

        let mut text = String::new();
        xml_text("<w:p><w:t>uno &amp; dos</w:t></w:p><w:p><w:t>tres</w:t></w:p>", &mut text);
        assert_eq!(text, "uno & dos\ntres\n");
        assert!(matches!(preview(&root.join("v.MP4"), &quiet()), Preview::Media(_)));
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
        // Se conocen las medidas ya, y la primera página llega dibujada enseguida.
        let Preview::Document(doc) = preview(&pdf, &quiet()) else { panic!("un PDF es un documento") };
        assert_eq!(doc.sizes, [(1000.0, 500.0)]);
        let (index, page) = doc.ready.recv_timeout(std::time::Duration::from_secs(20)).unwrap();
        assert_eq!((index, u32::from(page.size(0).width), u32::from(page.size(0).height)), (0, 1000, 500));
        fs::write(&pdf, "%PDF roto").unwrap();
        assert!(matches!(preview(&pdf, &quiet()), Preview::Nothing(_)));

        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn un_pdf_largo_abre_al_instante_y_solo_dibuja_lo_que_se_pide() {
        let root = std::env::temp_dir().join(format!("explorador-pdf-largo-{}-{}", std::process::id(), std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_nanos())));
        fs::create_dir_all(&root).unwrap();
        // 500 páginas: la 1 es el catálogo, la 2 el árbol, de la 3 en adelante las páginas.
        let pages = 500;
        let kids: String = (0..pages).map(|i| format!("{} 0 R ", i + 3)).collect();
        let mut text = format!("%PDF-1.4
1 0 obj<</Type/Catalog/Pages 2 0 R>>endobj
2 0 obj<</Type/Pages/Kids[{kids}]/Count {pages}>>endobj
");
        for i in 0..pages {
            text += &format!("{} 0 obj<</Type/Page/Parent 2 0 R/MediaBox[0 0 612 792]>>endobj
", i + 3);
        }
        text += "trailer<</Root 1 0 R>>
%%EOF";
        let pdf = root.join("largo.pdf");
        fs::write(&pdf, text).unwrap();
        let started = std::time::Instant::now();
        let Preview::Document(doc) = preview(&pdf, &quiet()) else { panic!("un PDF es un documento") };
        let opened = started.elapsed();
        eprintln!("abierto en {opened:?}: {} páginas de {:?}", doc.sizes.len(), doc.sizes[0]);
        assert_eq!(doc.sizes.len(), pages);
        assert!(opened < std::time::Duration::from_secs(2), "abrir tardó {opened:?}");
        // Saltar lejos: se piden solo las de allí y llegan; no se dibujan las 500.
        doc.want(vec![300, 301, 302]);
        let mut seen = Vec::new();
        let limit = std::time::Instant::now() + std::time::Duration::from_secs(30);
        while !(seen.contains(&300) && seen.contains(&301) && seen.contains(&302)) {
            let left = limit.saturating_duration_since(std::time::Instant::now());
            let (index, _) = doc.ready.recv_timeout(left).expect("llegan las páginas pedidas");
            seen.push(index);
        }
        eprintln!("páginas recibidas hasta tener las pedidas: {seen:?} en {:?}", started.elapsed());
        assert!(seen.len() <= 6, "se dibujó de más: {seen:?}");
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn la_ventana_de_paginas_lleva_dos_por_delante_y_dos_por_detras() {
        // Diez páginas de 100 de alto con 10 de hueco.
        let heights = vec![100.0; 10];
        let tops: Vec<f32> = (0..10).map(|i| i as f32 * 110.0).collect();
        assert_eq!(visible_pages(&tops, &heights, 0.0, 150.0), (0, 1));
        assert_eq!(visible_pages(&tops, &heights, 500.0, 120.0), (4, 5));
        // Más allá del final, la última.
        assert_eq!(visible_pages(&tops, &heights, 5000.0, 100.0), (9, 9));
        // Se ven la 4 y la 5: se mantienen de la 2 a la 7, y se piden en orden de urgencia.
        assert_eq!(load_plan(4, 5, 10), (2, 7, vec![4, 5, 6, 7, 3, 2]));
        // Al principio no hay anteriores; al final, no hay siguientes.
        assert_eq!(load_plan(0, 0, 10), (0, 2, vec![0, 1, 2]));
        assert_eq!(load_plan(8, 9, 10), (6, 9, vec![8, 9, 7, 6]));
        // Un documento de una página.
        assert_eq!(load_plan(0, 0, 1), (0, 0, vec![0]));
        assert_eq!(load_plan(0, 0, 0), (0, 0, vec![]));
    }

    #[test]
    fn un_texto_grande_se_lee_por_tramos_sin_perder_ni_cortar_nada() {
        let root = std::env::temp_dir().join(format!("explorador-texto-{}-{}", std::process::id(), std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_nanos())));
        fs::create_dir_all(&root).unwrap();
        // Unos 1,5 MB de líneas numeradas, con acentos y fin de línea de Windows en algunas.
        let original: String = (0..40_000).map(|i| format!("línea {i} con ñandú y acentos{}", if i % 3 == 0 { "\r\n" } else { "\n" })).collect();
        assert!(original.len() > 3 * TEXT_CHUNK);
        let file = root.join("grande.log");
        fs::write(&file, &original).unwrap();
        let Preview::TextFile { first, loader } = preview(&file, &quiet()) else { panic!("un texto grande se lee por tramos") };
        // El primer tramo ya trae mucho y acaba en una línea completa; el resto llega al pedirlo.
        assert!(first.len() <= TEXT_CHUNK && first.ends_with('\n'));
        let mut joined = first;
        loop {
            loader.more();
            let chunk = loader.ready.recv_timeout(std::time::Duration::from_secs(20)).unwrap();
            assert!(chunk.done || chunk.text.ends_with('\n'), "un tramo cortó una línea");
            joined.push_str(&chunk.text);
            if chunk.done {
                break;
            }
        }
        assert_eq!(joined, original);
        // Uno pequeño se lee entero, sin lector.
        let small = root.join("pequeno.txt");
        fs::write(&small, "hola\nadiós\n").unwrap();
        assert!(matches!(preview(&small, &quiet()), Preview::Text(t) if t == "hola\nadiós\n"));
        // Y uno binario no se enseña.
        fs::write(root.join("b.bin"), [0u8, 1, 2, 3]).unwrap();
        assert!(matches!(preview(&root.join("b.bin"), &quiet()), Preview::Nothing(_)));
        let _ = fs::remove_dir_all(root);
    }
}
