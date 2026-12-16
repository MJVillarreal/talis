//! Operaciones de disco. Ninguna sobrescribe un archivo existente.

use std::{
    ffi::c_void,
    fs, io,
    os::windows::{ffi::OsStrExt, fs::MetadataExt},
    path::{Path, PathBuf},
    sync::atomic::{AtomicBool, AtomicU64, Ordering::Relaxed},
};

/// A qué se puede convertir una imagen: (nombre, extensión).
pub const CONVERSIONS: [(&str, &str); 3] = [("JPEG", "jpg"), ("PNG", "png"), ("WebP", "webp")];

pub fn is_image(path: &Path) -> bool {
    let ext = path.extension().and_then(|e| e.to_str()).unwrap_or_default().to_ascii_lowercase();
    ["png", "jpg", "jpeg", "bmp", "gif", "webp", "tif", "tiff", "ico"].contains(&ext.as_str())
}

/// Guarda junto a `source` una copia en el formato de `ext`, derecha (según lo que anotó la cámara) y sin
/// pisar nada. De una animación sale el primer fotograma; el WebP es sin pérdida.
pub fn convert_image(source: &Path, ext: &str) -> Result<PathBuf, String> {
    use image::{DynamicImage, ImageDecoder as _};
    let fail = |e: image::ImageError| e.to_string();
    let reader = image::ImageReader::open(source).and_then(|r| r.with_guessed_format()).map_err(|e| e.to_string())?;
    let mut decoder = reader.into_decoder().map_err(fail)?;
    let turn = decoder.orientation().map_err(fail)?;
    let mut picture = DynamicImage::from_decoder(decoder).map_err(fail)?;
    picture.apply_orientation(turn);
    let picture = match ext {
        // JPEG no tiene transparencia: lo transparente queda blanco, no negro.
        "jpg" => {
            let mut flat = picture.to_rgba8();
            for pixel in flat.pixels_mut() {
                let alpha = u16::from(pixel[3]);
                for c in 0..3 {
                    pixel[c] = ((u16::from(pixel[c]) * alpha + 255 * (255 - alpha)) / 255) as u8;
                }
            }
            DynamicImage::ImageRgb8(DynamicImage::ImageRgba8(flat).to_rgb8())
        }
        // El WebP solo admite 8 bits por canal.
        "webp" => DynamicImage::ImageRgba8(picture.to_rgba8()),
        _ => picture,
    };
    let stem = source.file_stem().unwrap_or_default().to_string_lossy();
    let target = free_name(source.parent().unwrap_or(Path::new(".")), &format!("{stem}.{ext}"), false);
    picture.save(&target).map_err(fail)?;
    Ok(target)
}

/// Lo que la interfaz lee mientras se copia en otro hilo.
#[derive(Default)]
pub struct Progress {
    pub files: AtomicU64,
    pub total_files: AtomicU64,
    pub bytes: AtomicU64,
    pub total_bytes: AtomicU64,
    pub cancel: AtomicBool,
    /// Qué se está haciendo ("Copiando", "Comprimiendo"…), para mostrarlo.
    label: std::sync::Mutex<String>,
}

impl Progress {
    pub fn say(&self, text: &str) {
        if let Ok(mut label) = self.label.lock() {
            *label = text.to_owned();
        }
    }

    pub fn label(&self) -> String {
        self.label.lock().map(|l| l.clone()).unwrap_or_default()
    }
}

type ProgressRoutine =
    unsafe extern "system" fn(i64, i64, i64, i64, u32, u32, isize, isize, *mut c_void) -> u32;

// std no expone la copia con progreso ni permite marcar una carpeta como oculta.
#[link(name = "kernel32")]
unsafe extern "system" {
    fn CopyFileExW(
        from: *const u16,
        to: *const u16,
        routine: Option<ProgressRoutine>,
        data: *mut c_void,
        cancel: *mut i32,
        flags: u32,
    ) -> i32;
    fn SetFileAttributesW(path: *const u16, attributes: u32) -> i32;
}

fn wide(p: &Path) -> Vec<u16> {
    p.as_os_str().encode_wide().chain([0]).collect()
}

struct FileCopy<'a> {
    progress: &'a Progress,
    seen: u64,
}

unsafe extern "system" fn on_progress(
    _: i64,
    copied: i64,
    _: i64,
    _: i64,
    _: u32,
    _: u32,
    _: isize,
    _: isize,
    data: *mut c_void,
) -> u32 {
    // `data` es el FileCopy de `copy_file`, vivo mientras dura la llamada.
    let file = unsafe { &mut *data.cast::<FileCopy>() };
    let copied = copied as u64;
    file.progress.bytes.fetch_add(copied.saturating_sub(file.seen), Relaxed);
    file.seen = copied;
    u32::from(file.progress.cancel.load(Relaxed)) // 0 sigue, 1 cancela y borra lo parcial
}

/// Copia contenido, fecha y atributos; falla si el destino existe.
fn copy_file(src: &Path, dst: &Path, progress: &Progress) -> io::Result<()> {
    const FAIL_IF_EXISTS: u32 = 1;
    let (from, to) = (wide(src), wide(dst));
    let mut file = FileCopy { progress, seen: 0 };
    let ok = unsafe {
        CopyFileExW(
            from.as_ptr(),
            to.as_ptr(),
            Some(on_progress),
            (&raw mut file).cast(),
            std::ptr::null_mut(),
            FAIL_IF_EXISTS,
        )
    };
    if ok == 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}

/// Primer nombre libre en `dir`: "a.txt", "a - copia.txt", "a - copia (2).txt"...
pub fn free_name(dir: &Path, name: &str, is_dir: bool) -> PathBuf {
    let plain = dir.join(name);
    if !taken(&plain) {
        return plain;
    }
    let (stem, ext) = match name.rfind('.') {
        Some(i) if i > 0 && !is_dir => name.split_at(i),
        _ => (name, ""),
    };
    (1..)
        .map(|n| match n {
            1 => dir.join(format!("{stem} - copia{ext}")),
            n => dir.join(format!("{stem} - copia ({n}){ext}")),
        })
        .find(|p| !taken(p))
        .expect("hay infinitos nombres")
}

/// Como `exists`, pero también cuenta los enlaces rotos.
fn taken(p: &Path) -> bool {
    fs::symlink_metadata(p).is_ok()
}

/// Suma a `progress` lo que hay que copiar. No sigue enlaces.
pub fn measure(path: &Path, progress: &Progress) {
    let Ok(meta) = fs::symlink_metadata(path) else {
        return;
    };
    if meta.is_dir() {
        for entry in fs::read_dir(path).into_iter().flatten().flatten() {
            if progress.cancel.load(Relaxed) {
                return;
            }
            measure(&entry.path(), progress);
        }
    } else if meta.is_file() {
        progress.total_files.fetch_add(1, Relaxed);
        progress.total_bytes.fetch_add(meta.len(), Relaxed);
    }
}

/// Copia lo que puede y anota en `errors` lo que no.
fn copy_tree(src: &Path, dst: &Path, progress: &Progress, errors: &mut Vec<String>) {
    if progress.cancel.load(Relaxed) {
        return;
    }
    let fail = |e: io::Error| format!("{}: {e}", src.file_name().unwrap_or_default().to_string_lossy());
    let meta = match fs::symlink_metadata(src) {
        Ok(meta) => meta,
        Err(e) => return errors.push(fail(e)),
    };
    if meta.file_type().is_symlink() {
        // Seguirlos podría copiar otro disco entero o entrar en un bucle.
        return errors.push(fail(io::Error::other("es un enlace y no se copia")));
    }
    if !meta.is_dir() {
        match copy_file(src, dst, progress) {
            Ok(()) => {
                progress.files.fetch_add(1, Relaxed);
            }
            Err(_) if progress.cancel.load(Relaxed) => {}
            Err(e) => errors.push(fail(e)),
        }
        return;
    }
    let entries = match fs::create_dir(dst).and_then(|()| fs::read_dir(src)) {
        Ok(entries) => entries,
        Err(e) => return errors.push(fail(e)),
    };
    for entry in entries {
        match entry {
            Ok(entry) => copy_tree(&entry.path(), &dst.join(entry.file_name()), progress, errors),
            Err(e) => errors.push(fail(e)),
        }
    }
    // Solo lectura, oculto y sistema.
    let marks = meta.file_attributes() & 0x7;
    if marks != 0 && unsafe { SetFileAttributesW(wide(dst).as_ptr(), marks) } == 0 {
        errors.push(fail(io::Error::last_os_error()));
    }
}

/// Mover a otro disco: copiar y borrar el origen solo si la copia fue completa.
fn move_across(src: &Path, dst: &Path, progress: &Progress, errors: &mut Vec<String>) {
    let before = errors.len();
    copy_tree(src, dst, progress, errors);
    if errors.len() > before || progress.cancel.load(Relaxed) {
        errors.push("El origen se ha conservado porque la copia no está completa.".into());
        return;
    }
    let removed = if src.is_dir() {
        fs::remove_dir_all(src)
    } else {
        fs::remove_file(src)
    };
    if let Err(e) = removed {
        errors.push(format!("Copiado, pero no se pudo borrar el origen: {e}"));
    }
}

/// Lo que `src` pisaría al pegarlo en `dir`, si reemplazarlo es seguro.
pub fn conflict(src: &Path, dir: &Path) -> Option<PathBuf> {
    let target = dir.join(src.file_name()?);
    let real = |p: &Path| p.canonicalize().ok();
    let (from, to, into) = (real(src)?, real(&target)?, real(dir)?);
    // Ni sobre sí mismo, ni si al quitar el destino desaparecería el origen.
    let unsafe_to_replace = from.starts_with(&to) || into.starts_with(&from);
    (!unsafe_to_replace).then_some(target)
}

/// Devuelve un elemento movido o renombrado a su ruta anterior, sin pisar nada.
pub fn move_back(now: &Path, original: &Path, progress: &Progress) -> Vec<String> {
    let fail = |e: io::Error| vec![format!("{}: {e}", now.display())];
    if now.parent() == original.parent() {
        let Some(name) = original.file_name() else {
            return Vec::new();
        };
        return rename(now, &name.to_string_lossy()).err().map_or_else(Vec::new, fail);
    }
    if taken(original) {
        return fail(io::Error::other("ya hay otro elemento en la ruta original"));
    }
    match fs::rename(now, original) {
        Ok(()) => Vec::new(),
        Err(e) if e.kind() == io::ErrorKind::CrossesDevices => {
            let mut errors = Vec::new();
            move_across(now, original, progress, &mut errors);
            errors
        }
        Err(e) => fail(e),
    }
}

/// Copia o mueve `src` dentro de `dir`. Devuelve la ruta creada y lo que ha fallado.
pub fn transfer(
    src: &Path,
    dir: &Path,
    cut: bool,
    progress: &Progress,
) -> (Option<PathBuf>, Vec<String>) {
    let mut errors = Vec::new();
    let prepared = (|| {
        let (Some(name), Some(parent)) = (src.file_name(), src.parent()) else {
            return Err(io::Error::other("no se puede copiar un disco entero"));
        };
        // Rutas canónicas para superar los 260 caracteres. El último tramo del origen no se
        // resuelve: si es un enlace, no hay que tocar su destino.
        let from = parent.canonicalize()?.join(name);
        let into = dir.canonicalize()?;
        if into.starts_with(&from) {
            return Err(io::Error::other("el destino está dentro del origen"));
        }
        if cut && src.parent() == Some(dir) {
            return Ok(None);
        }
        let free = free_name(&into, &name.to_string_lossy(), from.is_dir());
        Ok(Some((from, free)))
    })();
    let (from, to) = match prepared {
        Ok(Some(paths)) => paths,
        Ok(None) => return (None, errors),
        Err(e) => return (None, vec![format!("{}: {e}", src.display())]),
    };
    let created = to.file_name().map(|name| dir.join(name));
    if !cut {
        copy_tree(&from, &to, progress, &mut errors);
        return (created, errors);
    }
    match fs::rename(&from, &to) {
        Ok(()) => {}
        Err(e) if e.kind() == io::ErrorKind::CrossesDevices => {
            move_across(&from, &to, progress, &mut errors)
        }
        Err(e) => errors.push(format!("{}: {e}", src.display())),
    }
    (created, errors)
}

fn check_name(name: &str) -> io::Result<()> {
    if name.trim().is_empty() || name == "." || name == ".." || name.contains(['/', '\\', ':']) {
        return Err(io::Error::other("nombre no válido"));
    }
    Ok(())
}

pub fn rename(src: &Path, name: &str) -> io::Result<()> {
    check_name(name)?;
    let dst = src.with_file_name(name);
    // fs::rename sustituye el destino; solo se permite si es el mismo archivo (cambio de mayúsculas).
    let same = src.file_name().is_some_and(|old| {
        old.to_string_lossy().to_lowercase() == name.to_lowercase()
    });
    if !same && taken(&dst) {
        return Err(io::Error::other("ya existe un elemento con ese nombre"));
    }
    fs::rename(src, dst)
}

/// Nombres nuevos para un lote: `{n}` es el número y `{nombre}` el original. Se conserva la extensión.
pub fn bulk_names(paths: &[PathBuf], pattern: &str) -> Vec<(PathBuf, String)> {
    let numbered = pattern.contains("{n}") || pattern.contains("{nombre}");
    let pattern = if numbered { pattern.to_owned() } else { format!("{pattern} ({{n}})") };
    let width = paths.len().to_string().len();
    paths
        .iter()
        .enumerate()
        .map(|(i, path)| {
            let part = |s: Option<&std::ffi::OsStr>| s.map(|s| s.to_string_lossy().into_owned());
            let (stem, ext) = if path.is_dir() {
                (part(path.file_name()), None)
            } else {
                (part(path.file_stem()), part(path.extension()))
            };
            let mut name = pattern
                .replace("{nombre}", &stem.unwrap_or_default())
                .replace("{n}", &format!("{:0width$}", i + 1));
            if let Some(ext) = ext {
                name = format!("{name}.{ext}");
            }
            (path.clone(), name)
        })
        .collect()
}

/// Renombra todo o nada ante conflictos. Devuelve pares (nuevo, anterior) y los fallos.
pub fn bulk_rename(paths: &[PathBuf], pattern: &str) -> (Vec<(PathBuf, PathBuf)>, Vec<String>) {
    let plan = bulk_names(paths, pattern);
    let mut seen = std::collections::HashSet::new();
    for (old, name) in &plan {
        let new = old.with_file_name(name);
        let own = old
            .file_name()
            .is_some_and(|n| n.to_string_lossy().to_lowercase() == name.to_lowercase());
        if check_name(name).is_err() || !seen.insert(name.to_lowercase()) || (!own && taken(&new)) {
            let why = format!("No se ha renombrado nada: «{name}» no es válido o ya existe.");
            return (Vec::new(), vec![why]);
        }
    }
    let (mut done, mut errors) = (Vec::new(), Vec::new());
    for (old, name) in plan {
        match rename(&old, &name) {
            Ok(()) => done.push((old.with_file_name(name), old)),
            Err(e) => errors.push(format!("{}: {e}", old.display())),
        }
    }
    (done, errors)
}

pub fn new_folder(dir: &Path, name: &str) -> io::Result<()> {
    check_name(name)?;
    fs::create_dir(dir.join(name))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn convierte_imagenes_sin_pisar_y_con_fondo_blanco() {
        let root = scratch("convertir");
        let png = root.join("foto.png");
        image::RgbaImage::from_pixel(4, 2, image::Rgba([0, 0, 0, 0])).save(&png).unwrap();
        fs::write(root.join("foto.jpg"), "ya estaba").unwrap();
        let jpg = convert_image(&png, "jpg").unwrap();
        assert_eq!(jpg, root.join("foto - copia.jpg"));
        let back = image::open(&jpg).unwrap().to_rgb8();
        assert!(back.dimensions() == (4, 2) && back.get_pixel(0, 0)[0] > 250);
        assert_eq!(image::open(convert_image(&jpg, "webp").unwrap()).unwrap().to_rgb8().dimensions(), (4, 2));
        assert!(convert_image(&root.join("foto.jpg"), "png").is_err());
        assert!(is_image(Path::new("A.JPEG")) && !is_image(Path::new("a.txt")));
        let _ = fs::remove_dir_all(root);
    }

    fn scratch(name: &str) -> PathBuf {
        let root = std::env::temp_dir().join(format!("explorador-{name}-{}", std::process::id()));
        fs::create_dir_all(&root).unwrap();
        root
    }

    fn copy(src: &Path, dir: &Path) -> Vec<String> {
        transfer(src, dir, false, &Progress::default()).1
    }

    #[test]
    fn nunca_sobrescribe() {
        let root = scratch("nombres");
        fs::create_dir_all(root.join("a/sub")).unwrap();
        fs::write(root.join("a/sub/f.txt"), "uno").unwrap();
        fs::write(root.join("g.txt"), "dos").unwrap();

        assert!(copy(&root.join("g.txt"), &root).is_empty());
        assert_eq!(fs::read_to_string(root.join("g - copia.txt")).unwrap(), "dos");
        assert!(rename(&root.join("g - copia.txt"), "g.txt").is_err());
        assert!(rename(&root.join("g.txt"), "../fuera.txt").is_err());
        assert!(!copy(&root.join("a"), &root.join("a/sub")).is_empty());

        assert!(copy(&root.join("a"), &root).is_empty());
        assert_eq!(fs::read_to_string(root.join("a - copia/sub/f.txt")).unwrap(), "uno");

        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn conserva_marcas_y_mueve_entre_discos() {
        let root = scratch("marcas");
        let src = root.join("origen");
        fs::create_dir_all(src.join("oculta")).unwrap();
        fs::write(src.join("oculta/f"), "x").unwrap();
        let mark = |p: &Path, m| assert_ne!(unsafe { SetFileAttributesW(wide(p).as_ptr(), m) }, 0);
        mark(&src.join("oculta/f"), 0x3);
        mark(&src.join("oculta"), 0x2);

        let progress = Progress::default();
        measure(&src, &progress);
        let mut errors = Vec::new();
        move_across(&src, &root.join("destino"), &progress, &mut errors);

        assert!(errors.is_empty(), "{errors:?}");
        assert!(!src.exists());
        let attrs = |p: &str| fs::metadata(root.join(p)).unwrap().file_attributes() & 0x3;
        assert_eq!(attrs("destino/oculta/f"), 0x3);
        assert_eq!(attrs("destino/oculta"), 0x2);
        assert_eq!(progress.files.load(Relaxed), 1);
        assert_eq!(progress.bytes.load(Relaxed), progress.total_bytes.load(Relaxed));

        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn un_fallo_no_corta_la_copia_ni_borra_el_origen() {
        use std::os::windows::fs::OpenOptionsExt;
        let root = scratch("fallo");
        let src = root.join("origen");
        fs::create_dir_all(&src).unwrap();
        for name in ["a", "b", "c"] {
            fs::write(src.join(name), name).unwrap();
        }
        let lock = fs::OpenOptions::new().read(true).share_mode(0).open(src.join("b")).unwrap();

        let mut errors = Vec::new();
        move_across(&src, &root.join("destino"), &Progress::default(), &mut errors);
        drop(lock);

        assert_eq!(errors.len(), 2, "{errors:?}");
        assert!(root.join("destino/a").exists() && root.join("destino/c").exists());
        assert!(src.join("a").exists() && src.join("b").exists() && src.join("c").exists());

        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn no_reemplaza_lo_que_borraria_el_origen() {
        let root = scratch("conflicto");
        fs::create_dir_all(root.join("a/a")).unwrap();
        fs::create_dir_all(root.join("b")).unwrap();
        fs::write(root.join("b/f"), "1").unwrap();
        fs::write(root.join("f"), "2").unwrap();

        assert_eq!(conflict(&root.join("b/f"), &root), Some(root.join("f")));
        assert_eq!(conflict(&root.join("f"), &root), None); // sobre sí mismo
        assert_eq!(conflict(&root.join("a/a"), &root), None); // el origen está dentro
        assert_eq!(conflict(&root.join("a"), &root.join("a")), None); // en sí mismo

        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn deshacer_devuelve_sin_pisar() {
        let root = scratch("deshacer");
        fs::create_dir_all(root.join("d")).unwrap();
        fs::write(root.join("f"), "x").unwrap();
        let progress = Progress::default();
        let (created, errors) = transfer(&root.join("f"), &root.join("d"), true, &progress);
        let created = created.unwrap();
        assert!(errors.is_empty() && !root.join("f").exists());

        fs::write(root.join("f"), "otro").unwrap();
        assert!(!move_back(&created, &root.join("f"), &progress).is_empty());
        fs::remove_file(root.join("f")).unwrap();
        assert!(move_back(&created, &root.join("f"), &progress).is_empty());
        assert_eq!(fs::read_to_string(root.join("f")).unwrap(), "x");

        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn renombrar_en_lote_es_todo_o_nada() {
        let root = scratch("lote");
        let paths = [root.join("a.txt"), root.join("b.txt")];
        for p in &paths {
            fs::write(p, "x").unwrap();
        }
        fs::write(root.join("foto 2.txt"), "ajeno").unwrap();

        assert!(!bulk_rename(&paths, "foto {n}").1.is_empty());
        assert!(paths[0].exists() && !root.join("foto 1.txt").exists());

        let (done, errors) = bulk_rename(&paths, "viaje");
        assert!(errors.is_empty() && done.len() == 2);
        assert!(root.join("viaje (1).txt").exists() && root.join("viaje (2).txt").exists());

        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn cancelar_no_copia_mas() {
        let root = scratch("cancelar");
        fs::write(root.join("f"), "x").unwrap();
        let progress = Progress::default();
        progress.cancel.store(true, Relaxed);
        assert!(transfer(&root.join("f"), &root, false, &progress).1.is_empty());
        assert!(!root.join("f - copia").exists());
        fs::remove_dir_all(root).unwrap();
    }
}
