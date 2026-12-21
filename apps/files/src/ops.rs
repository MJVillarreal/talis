//! Disk operations. None overwrites an existing file.

use crate::i18n::{tr, trf};
use sha2::{Digest, Sha256};
use std::{
    fs, io,
    path::{Path, PathBuf},
    sync::atomic::{AtomicBool, AtomicU64, Ordering::Relaxed},
};

/// What an image can be converted to: (name, extension).
pub const CONVERSIONS: [(&str, &str); 3] = [("JPEG", "jpg"), ("PNG", "png"), ("WebP", "webp")];

pub fn is_image(path: &Path) -> bool {
    let ext = path.extension().and_then(|e| e.to_str()).unwrap_or_default().to_ascii_lowercase();
    ["png", "jpg", "jpeg", "bmp", "gif", "webp", "tif", "tiff", "ico"].contains(&ext.as_str())
}

/// Saves next to `source` a copy in the `ext` format, upright (as the camera noted) and without
/// overwriting anything. An animation yields its first frame; WebP is lossless.
pub fn convert_image(source: &Path, ext: &str) -> Result<PathBuf, String> {
    use image::{DynamicImage, ImageDecoder as _};
    let fail = |e: image::ImageError| e.to_string();
    let reader = image::ImageReader::open(source).and_then(|r| r.with_guessed_format()).map_err(|e| e.to_string())?;
    let mut decoder = reader.into_decoder().map_err(fail)?;
    let turn = decoder.orientation().map_err(fail)?;
    let mut picture = DynamicImage::from_decoder(decoder).map_err(fail)?;
    picture.apply_orientation(turn);
    let picture = match ext {
        // JPEG has no transparency: transparent areas become white, not black.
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
        // WebP only takes 8 bits per channel.
        "webp" => DynamicImage::ImageRgba8(picture.to_rgba8()),
        _ => picture,
    };
    let stem = source.file_stem().unwrap_or_default().to_string_lossy();
    let target = free_name(source.parent().unwrap_or(Path::new(".")), &format!("{stem}.{ext}"), false);
    picture.save(&target).map_err(fail)?;
    Ok(target)
}

/// What `Enter` in the address bar does.
#[derive(Debug, PartialEq)]
pub enum Address {
    Go(PathBuf),
    /// A program and its arguments, to run in the open folder.
    Run(PathBuf, String),
}

/// A program found in the absolute folders of `path`. Never in the current folder: typing `cmd` must not
/// run a `cmd.exe` that happens to be lying there.
fn program(name: &str, path: &std::ffi::OsStr) -> Option<PathBuf> {
    if name.is_empty() || name.contains(['\\', '/', ':']) {
        return None;
    }
    let runs = |file: &Path| file.extension().is_some_and(|e| ["exe", "com", "cmd", "bat"].iter().any(|x| e.eq_ignore_ascii_case(x)));
    std::env::split_paths(path).filter(|dir| dir.is_absolute()).find_map(|dir| {
        let found = |file: PathBuf| (runs(&file) && fs::symlink_metadata(&file).is_ok_and(|m| !m.is_dir())).then_some(file);
        found(dir.join(name)).or_else(|| ["exe", "com", "cmd", "bat"].iter().find_map(|x| found(dir.join(format!("{name}.{x}")))))
    })
}

/// A folder that exists wins over a program of the same name.
pub fn address(dir: &Path, typed: &str, path: &std::ffi::OsStr) -> Address {
    let asked = PathBuf::from(typed);
    if typed.is_empty() || crate::is_virtual(&asked) || asked.is_absolute() || !dir.is_dir() {
        return Address::Go(asked);
    }
    let here = dir.join(typed);
    if here.exists() {
        return Address::Go(here);
    }
    let (name, args) = typed.split_once(' ').unwrap_or((typed, ""));
    match program(name, path) {
        Some(found) => Address::Run(found, args.trim().to_owned()),
        None => Address::Go(asked),
    }
}

/// The SHA-256 of a file, in hexadecimal. `cancel` stops it halfway.
pub fn sha256(path: &Path, cancel: &AtomicBool) -> io::Result<String> {
    let mut file = fs::File::open(path)?;
    let (mut hash, mut buffer) = (Sha256::new(), vec![0u8; 1 << 20]);
    loop {
        if cancel.load(Relaxed) {
            return Err(io::ErrorKind::Interrupted.into());
        }
        match io::Read::read(&mut file, &mut buffer)? {
            0 => return Ok(hash.finalize().iter().map(|b| format!("{b:02x}")).collect()),
            read => hash.update(&buffer[..read]),
        }
    }
}

/// The SHA-256 inside a pasted text, whatever surrounds it ("sha256:…", the output of Get-FileHash).
pub fn find_sha256(text: &str) -> Option<String> {
    let word = text.split(|c: char| !c.is_ascii_alphanumeric()).find(|w| w.len() == 64 && w.bytes().all(|b| b.is_ascii_hexdigit()));
    word.map(str::to_lowercase)
}

/// What the interface reads while copying on another thread.
#[derive(Default)]
pub struct Progress {
    pub files: AtomicU64,
    pub total_files: AtomicU64,
    pub bytes: AtomicU64,
    pub total_bytes: AtomicU64,
    pub cancel: AtomicBool,
    pub paused: AtomicBool,
    /// Files are being copied: only then can it be paused.
    pub copying: AtomicBool,
    /// What is being done ("Copying", "Compressing"…), to show it.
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

#[cfg(windows)]
type ProgressRoutine =
    unsafe extern "system" fn(i64, i64, i64, i64, u32, u32, isize, isize, *mut std::ffi::c_void) -> u32;

// std does not expose copy with progress nor lets you mark a folder as hidden.
#[cfg(windows)]
#[link(name = "kernel32")]
unsafe extern "system" {
    fn CopyFileExW(
        from: *const u16,
        to: *const u16,
        routine: Option<ProgressRoutine>,
        data: *mut std::ffi::c_void,
        cancel: *mut i32,
        flags: u32,
    ) -> i32;
    fn SetFileAttributesW(path: *const u16, attributes: u32) -> i32;
}

#[cfg(windows)]
fn wide(p: &Path) -> Vec<u16> {
    use std::os::windows::ffi::OsStrExt as _;
    p.as_os_str().encode_wide().chain([0]).collect()
}

/// Read only (the only one a file has here: a hidden file is one whose name starts with a dot).
#[cfg(not(windows))]
pub fn set_attributes(path: &Path, attributes: u32) -> io::Result<()> {
    let mut permissions = fs::metadata(path)?.permissions();
    permissions.set_readonly(attributes & 0x1 != 0);
    fs::set_permissions(path, permissions)
}

/// Read only, hidden and the rest, as Windows numbers them.
#[cfg(windows)]
pub fn set_attributes(path: &Path, attributes: u32) -> io::Result<()> {
    // 0x80 is "normal": zero is not accepted.
    match unsafe { SetFileAttributesW(wide(path).as_ptr(), if attributes == 0 { 0x80 } else { attributes }) } {
        0 => Err(io::Error::last_os_error()),
        _ => Ok(()),
    }
}

#[cfg(windows)]
struct FileCopy<'a> {
    progress: &'a Progress,
    seen: u64,
}

#[cfg(windows)]
unsafe extern "system" fn on_progress(
    _: i64,
    copied: i64,
    _: i64,
    _: i64,
    _: u32,
    _: u32,
    _: isize,
    _: isize,
    data: *mut std::ffi::c_void,
) -> u32 {
    // `data` is the FileCopy of `copy_file`, alive as long as the call lasts.
    let file = unsafe { &mut *data.cast::<FileCopy>() };
    let copied = copied as u64;
    file.progress.bytes.fetch_add(copied.saturating_sub(file.seen), Relaxed);
    file.seen = copied;
    // Holding this call holds the copy: it also comes at the start of each file.
    while file.progress.paused.load(Relaxed) && !file.progress.cancel.load(Relaxed) {
        std::thread::sleep(std::time::Duration::from_millis(100));
    }
    u32::from(file.progress.cancel.load(Relaxed)) // 0 continues, 1 cancels and deletes the partial file
}

/// How much goes in each step: between steps a copy can be paused or cancelled.
#[cfg(not(windows))]
const STEP: u64 = 16 << 20;

/// Copies content, date and permissions; fails if the destination exists. The kernel moves the bytes
/// (`copy_file_range`, which on a copy-on-write disk shares them instead of writing them again).
#[cfg(not(windows))]
fn copy_file(src: &Path, dst: &Path, progress: &Progress) -> io::Result<()> {
    use io::Read as _;
    use std::os::unix::fs::OpenOptionsExt as _;
    use std::os::unix::fs::PermissionsExt as _;
    progress.copying.store(true, Relaxed);
    let mut from = fs::File::open(src)?;
    let meta = from.metadata()?;
    let mut to = fs::OpenOptions::new().write(true).create_new(true).mode(meta.permissions().mode() & 0o7777).open(dst)?;
    loop {
        // Holding here holds the copy.
        while progress.paused.load(Relaxed) && !progress.cancel.load(Relaxed) {
            std::thread::sleep(std::time::Duration::from_millis(100));
        }
        if progress.cancel.load(Relaxed) {
            drop(to);
            let _ = fs::remove_file(dst);
            return Err(io::ErrorKind::Interrupted.into());
        }
        let copied = io::copy(&mut (&mut from).take(STEP), &mut to)?;
        progress.bytes.fetch_add(copied, Relaxed);
        if copied < STEP {
            break;
        }
    }
    if let Ok(modified) = meta.modified() {
        let _ = to.set_modified(modified);
    }
    Ok(())
}

/// Copies content, date and attributes; fails if the destination exists.
#[cfg(windows)]
fn copy_file(src: &Path, dst: &Path, progress: &Progress) -> io::Result<()> {
    const FAIL_IF_EXISTS: u32 = 1;
    let (from, to) = (wide(src), wide(dst));
    let mut file = FileCopy { progress, seen: 0 };
    progress.copying.store(true, Relaxed);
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

/// First free name in `dir`: "a.txt", "a - copy.txt", "a - copy (2).txt"...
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
            1 => dir.join(format!("{stem} - {}{ext}", tr("copy", "copia"))),
            n => dir.join(format!("{stem} - {} ({n}){ext}", tr("copy", "copia"))),
        })
        .find(|p| !taken(p))
        .expect("there are endless names")
}

/// Like `exists`, but broken links count too.
fn taken(p: &Path) -> bool {
    fs::symlink_metadata(p).is_ok()
}

/// Adds to `progress` what has to be copied. Does not follow links.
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

/// Notes in the log that something failed, without any name: what was being done, the kind of error and its code,
/// and the kind of place, so that a problem report says what went wrong.
pub fn log_failure(what: &str, path: &Path, e: &io::Error) {
    let text = path.to_string_lossy();
    let place = if text.starts_with(r"\\") && !text.starts_with(r"\\?\") || text.starts_with(r"\\?\UNC") { "network share" } else if text.len() >= 2 && text.as_bytes()[1] == b':' { "drive" } else { "other" };
    talis_shared::log::note("WARN", &format!("{what}: {:?}, os error {}, on a {place}", e.kind(), e.raw_os_error().map_or_else(|| "none".to_owned(), |c| c.to_string())));
}

/// Up to this size a file is copied together with others: they are slow because of what each one costs to open and
/// close, not because of its bytes, and doing several at once hides that cost.
const SMALL: u64 = 16 << 20;
/// How many small files are copied at once.
const THREADS: usize = 8;

/// Copies what it can and notes in `errors` what it cannot.
fn copy_tree(src: &Path, dst: &Path, progress: &Progress, errors: &mut Vec<String>) {
    let mut files = Vec::new();
    walk(src, dst, progress, errors, &mut files);
    copy_files(files, progress, errors);
}

/// Copies the files of the list: the small ones several at a time, the big ones one by one afterwards (two big
/// ones at once would only fight for the disk).
// shortcut: on a spinning disk many files at once can be slower than one by one; telling the kind of disk is for later.
fn copy_files(files: Vec<(PathBuf, PathBuf, u64)>, progress: &Progress, errors: &mut Vec<String>) {
    let (small, big): (Vec<_>, Vec<_>) = files.into_iter().partition(|(_, _, size)| *size <= SMALL);
    let one = |src: &Path, dst: &Path| -> Option<String> {
        match copy_file(src, dst, progress) {
            Ok(()) => {
                progress.files.fetch_add(1, Relaxed);
                None
            }
            Err(_) if progress.cancel.load(Relaxed) => None,
            Err(e) => {
                log_failure("copy", src, &e);
                Some(format!("{}: {e}", src.file_name().unwrap_or_default().to_string_lossy()))
            }
        }
    };
    if small.len() < 4 {
        for (src, dst, _) in small.iter().chain(&big) {
            errors.extend(one(src, dst));
        }
        return;
    }
    let (next, failed) = (std::sync::atomic::AtomicUsize::new(0), std::sync::Mutex::new(Vec::new()));
    std::thread::scope(|scope| {
        for _ in 0..THREADS.min(small.len()) {
            scope.spawn(|| {
                loop {
                    let i = next.fetch_add(1, Relaxed);
                    let Some((src, dst, _)) = small.get(i) else { break };
                    if progress.cancel.load(Relaxed) {
                        break;
                    }
                    if let Some(error) = one(src, dst) {
                        failed.lock().unwrap().push(error);
                    }
                }
            });
        }
    });
    errors.extend(failed.into_inner().unwrap());
    for (src, dst, _) in &big {
        if progress.cancel.load(Relaxed) {
            break;
        }
        errors.extend(one(src, dst));
    }
}

/// Makes the folders of the tree and lists its files, to copy them afterwards.
fn walk(src: &Path, dst: &Path, progress: &Progress, errors: &mut Vec<String>, files: &mut Vec<(PathBuf, PathBuf, u64)>) {
    if progress.cancel.load(Relaxed) {
        return;
    }
    let fail = |e: io::Error| {
        log_failure("copy", src, &e);
        format!("{}: {e}", src.file_name().unwrap_or_default().to_string_lossy())
    };
    let meta = match fs::symlink_metadata(src) {
        Ok(meta) => meta,
        Err(e) => return errors.push(fail(e)),
    };
    if meta.file_type().is_symlink() {
        // Following them could copy a whole other drive or loop forever.
        return errors.push(fail(io::Error::other(tr("it is a link and is not copied", "es un enlace y no se copia"))));
    }
    if !meta.is_dir() {
        files.push((src.to_owned(), dst.to_owned(), meta.len()));
        return;
    }
    let entries = match fs::create_dir(dst).and_then(|()| fs::read_dir(src)) {
        Ok(entries) => entries,
        Err(e) => return errors.push(fail(e)),
    };
    for entry in entries {
        match entry {
            Ok(entry) => walk(&entry.path(), &dst.join(entry.file_name()), progress, errors, files),
            Err(e) => errors.push(fail(e)),
        }
    }
    // Read only, hidden and system.
    #[cfg(windows)]
    {
        let marks = crate::sys::attributes(&meta) & 0x7;
        if marks != 0 && unsafe { SetFileAttributesW(wide(dst).as_ptr(), marks) } == 0 {
            errors.push(fail(io::Error::last_os_error()));
        }
    }
}

/// Moving to another drive: copy, and delete the source only if the copy was complete.
fn move_across(src: &Path, dst: &Path, progress: &Progress, errors: &mut Vec<String>) {
    let before = errors.len();
    copy_tree(src, dst, progress, errors);
    if errors.len() > before || progress.cancel.load(Relaxed) {
        errors.push(tr("The source was kept because the copy is not complete.", "El origen se ha conservado porque la copia no está completa.").into());
        return;
    }
    let removed = if src.is_dir() {
        fs::remove_dir_all(src)
    } else {
        fs::remove_file(src)
    };
    if let Err(e) = removed {
        errors.push(trf!("Copied, but the source could not be deleted: {e}", "Copiado, pero no se pudo borrar el origen: {e}"));
    }
}

/// What `src` would overwrite when pasted into `dir`, if replacing it is safe.
pub fn conflict(src: &Path, dir: &Path) -> Option<PathBuf> {
    let target = dir.join(src.file_name()?);
    let real = |p: &Path| p.canonicalize().ok();
    let (from, to, into) = (real(src)?, real(&target)?, real(dir)?);
    // Neither over itself, nor if removing the destination would make the source vanish.
    let unsafe_to_replace = from.starts_with(&to) || into.starts_with(&from);
    (!unsafe_to_replace).then_some(target)
}

/// Puts a moved or renamed item back at its previous path, without overwriting anything.
pub fn move_back(now: &Path, original: &Path, progress: &Progress) -> Vec<String> {
    let fail = |e: io::Error| vec![format!("{}: {e}", now.display())];
    if now.parent() == original.parent() {
        let Some(name) = original.file_name() else {
            return Vec::new();
        };
        return rename(now, &name.to_string_lossy()).err().map_or_else(Vec::new, fail);
    }
    if taken(original) {
        return fail(io::Error::other(tr("there is already another item at the original path", "ya hay otro elemento en la ruta original")));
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

/// Copies or moves `src` into `dir`. Returns the path created and what failed.
pub fn transfer(
    src: &Path,
    dir: &Path,
    cut: bool,
    progress: &Progress,
) -> (Option<PathBuf>, Vec<String>) {
    let mut errors = Vec::new();
    let prepared = (|| {
        let (Some(name), Some(parent)) = (src.file_name(), src.parent()) else {
            return Err(io::Error::other(tr("a whole drive cannot be copied", "no se puede copiar un disco entero")));
        };
        // Canonical paths to get past 260 characters. The last part of the source is not
        // resolved: if it is a link, its target must not be touched.
        let from = parent.canonicalize()?.join(name);
        let into = dir.canonicalize()?;
        if into.starts_with(&from) {
            return Err(io::Error::other(tr("the destination is inside the source", "el destino está dentro del origen")));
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
        Err(e) => {
            log_failure("transfer", src, &e);
            return (None, vec![format!("{}: {e}", src.display())]);
        }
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
        Err(e) => {
            log_failure("move", src, &e);
            errors.push(format!("{}: {e}", src.display()))
        }
    }
    (created, errors)
}

fn check_name(name: &str) -> io::Result<()> {
    if name.trim().is_empty() || name == "." || name == ".." || name.contains(['/', '\\', ':']) {
        return Err(io::Error::other(tr("invalid name", "nombre no válido")));
    }
    Ok(())
}

pub fn rename(src: &Path, name: &str) -> io::Result<()> {
    check_name(name)?;
    let dst = src.with_file_name(name);
    // fs::rename replaces the destination; only allowed if it is the same file (case change).
    let same = src.file_name().is_some_and(|old| {
        old.to_string_lossy().to_lowercase() == name.to_lowercase()
    });
    if !same && taken(&dst) {
        return Err(io::Error::other(tr("an item with that name already exists", "ya existe un elemento con ese nombre")));
    }
    fs::rename(src, dst)
}

/// New names for a batch: `{n}` is the number and `{name}` (or `{nombre}`) the original. The extension is kept.
pub fn bulk_names(paths: &[PathBuf], pattern: &str) -> Vec<(PathBuf, String)> {
    let numbered = pattern.contains("{n}") || pattern.contains("{name}") || pattern.contains("{nombre}");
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
                .replace("{nombre}", "{name}").replace("{name}", &stem.unwrap_or_default())
                .replace("{n}", &format!("{:0width$}", i + 1));
            if let Some(ext) = ext {
                name = format!("{name}.{ext}");
            }
            (path.clone(), name)
        })
        .collect()
}

/// Renames all or nothing on conflicts. Returns (new, previous) pairs and the failures.
pub fn bulk_rename(paths: &[PathBuf], pattern: &str) -> (Vec<(PathBuf, PathBuf)>, Vec<String>) {
    let plan = bulk_names(paths, pattern);
    let mut seen = std::collections::HashSet::new();
    for (old, name) in &plan {
        let new = old.with_file_name(name);
        let own = old
            .file_name()
            .is_some_and(|n| n.to_string_lossy().to_lowercase() == name.to_lowercase());
        if check_name(name).is_err() || !seen.insert(name.to_lowercase()) || (!own && taken(&new)) {
            let why = trf!("Nothing was renamed: «{name}» is invalid or already exists.", "No se ha renombrado nada: «{name}» no es válido o ya existe.");
            return (Vec::new(), vec![why]);
        }
    }
    let (mut done, mut errors) = (Vec::new(), Vec::new());
    for (old, name) in plan {
        match rename(&old, &name) {
            Ok(()) => done.push((old.with_file_name(name), old)),
            Err(e) => {
                log_failure("rename", &old, &e);
                errors.push(format!("{}: {e}", old.display()))
            }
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

    /// Times the copy engine on a folder from `TALIS_BENCH_SRC` into `TALIS_BENCH_DST`, three times each, to compare
    /// with other tools by hand: `cargo test --release -p talis-files copy_speed -- --ignored --nocapture`.
    #[test]
    #[ignore = "measures the real disks: run by hand with the TALIS_BENCH_* variables"]
    fn copy_speed() {
        let (Some(src), Some(dst)) = (std::env::var_os("TALIS_BENCH_SRC"), std::env::var_os("TALIS_BENCH_DST")) else { return };
        let (src, dst) = (PathBuf::from(src), PathBuf::from(dst));
        let mut times = Vec::new();
        for run in 0..3 {
            let target = dst.join(format!("run{run}"));
            fs::create_dir_all(&target).unwrap();
            let started = std::time::Instant::now();
            let (_, errors) = transfer(&src, &target, false, &Progress::default());
            times.push(started.elapsed().as_secs_f64());
            assert!(errors.is_empty(), "{errors:?}");
            fs::remove_dir_all(&target).unwrap();
        }
        times.sort_by(f64::total_cmp);
        eprintln!("TALIS copy {}: median {:.2} s (runs {:.2} {:.2} {:.2})", src.display(), times[1], times[0], times[1], times[2]);
    }
    #[cfg(windows)]
    #[test]
    fn attributes_are_set_and_cleared() {
        use std::os::windows::fs::MetadataExt;
        let file = std::env::temp_dir().join(format!("talis-attributes-{}", std::process::id()));
        std::fs::write(&file, "x").unwrap();
        super::set_attributes(&file, 0x2).unwrap();
        assert_eq!(file.metadata().unwrap().file_attributes() & 0x3, 0x2);
        super::set_attributes(&file, 0).unwrap();
        assert_eq!(file.metadata().unwrap().file_attributes() & 0x3, 0);
        std::fs::remove_file(file).unwrap();
    }

    #[test]
    fn hashes_a_file_and_finds_the_hash_in_what_is_pasted() {
        let file = std::env::temp_dir().join(format!("talis-hash-{}", std::process::id()));
        std::fs::write(&file, "abc").unwrap();
        let hash = super::sha256(&file, &Default::default()).unwrap();
        assert_eq!(hash, "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad");
        assert_eq!(super::find_sha256(&format!("SHA256 `{}` x.exe", hash.to_uppercase())), Some(hash));
        assert_eq!(super::find_sha256("sha256:abc123"), None);
        std::fs::remove_file(file).unwrap();
    }

    use super::*;

    #[test]
    fn the_address_bar_tells_folders_from_commands() {
        let dir = std::env::temp_dir().join(format!("talis-address-{}", std::process::id()));
        fs::create_dir_all(dir.join("code")).unwrap();
        fs::create_dir_all(dir.join("bin")).unwrap();
        for name in ["code.cmd", "tool.exe", "note.txt"] {
            fs::write(dir.join("bin").join(name), "").unwrap();
        }
        let path = dir.join("bin").into_os_string();
        let go = |typed: &str| Address::Go(PathBuf::from(typed));
        assert_eq!(address(&dir, "tool . -x", &path), Address::Run(dir.join("bin").join("tool.exe"), ". -x".into()));
        assert_eq!(address(&dir, "code", &path), Address::Go(dir.join("code")));
        assert_eq!(address(&dir, "note.txt", &path), go("note.txt"));
        assert_eq!(address(&dir, "missing", &path), go("missing"));
        // Not from the open folder.
        assert_eq!(address(&dir.join("bin"), "tool", std::ffi::OsStr::new("")), go("tool"));
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn converts_images_without_overwriting_on_white() {
        let root = scratch("convert");
        let png = root.join("photo.png");
        image::RgbaImage::from_pixel(4, 2, image::Rgba([0, 0, 0, 0])).save(&png).unwrap();
        fs::write(root.join("photo.jpg"), "already there").unwrap();
        let jpg = convert_image(&png, "jpg").unwrap();
        assert_eq!(jpg, root.join(format!("photo - {}.jpg", tr("copy", "copia"))));
        let back = image::open(&jpg).unwrap().to_rgb8();
        assert!(back.dimensions() == (4, 2) && back.get_pixel(0, 0)[0] > 250);
        assert_eq!(image::open(convert_image(&jpg, "webp").unwrap()).unwrap().to_rgb8().dimensions(), (4, 2));
        assert!(convert_image(&root.join("photo.jpg"), "png").is_err());
        assert!(is_image(Path::new("A.JPEG")) && !is_image(Path::new("a.txt")));
        let _ = fs::remove_dir_all(root);
    }

    fn scratch(name: &str) -> PathBuf {
        let root = std::env::temp_dir().join(format!("talis-{name}-{}", std::process::id()));
        fs::create_dir_all(&root).unwrap();
        root
    }

    fn copy(src: &Path, dir: &Path) -> Vec<String> {
        transfer(src, dir, false, &Progress::default()).1
    }

    #[test]
    fn never_overwrites() {
        let root = scratch("names");
        fs::create_dir_all(root.join("a/sub")).unwrap();
        fs::write(root.join("a/sub/f.txt"), "one").unwrap();
        fs::write(root.join("g.txt"), "two").unwrap();

        assert!(copy(&root.join("g.txt"), &root).is_empty());
        assert_eq!(fs::read_to_string(root.join(format!("g - {}.txt", tr("copy", "copia")))).unwrap(), "two");
        assert!(rename(&root.join(format!("g - {}.txt", tr("copy", "copia"))), "g.txt").is_err());
        assert!(rename(&root.join("g.txt"), "../outside.txt").is_err());
        assert!(!copy(&root.join("a"), &root.join("a/sub")).is_empty());

        assert!(copy(&root.join("a"), &root).is_empty());
        assert_eq!(fs::read_to_string(root.join(format!("a - {}/sub/f.txt", tr("copy", "copia")))).unwrap(), "one");

        fs::remove_dir_all(root).unwrap();
    }

    #[cfg(windows)]
    #[test]
    fn keeps_attributes_and_moves_across_drives() {
        use std::os::windows::fs::MetadataExt as _;
        let root = scratch("marks");
        let src = root.join("source");
        fs::create_dir_all(src.join("hidden")).unwrap();
        fs::write(src.join("hidden/f"), "x").unwrap();
        let mark = |p: &Path, m| assert_ne!(unsafe { SetFileAttributesW(wide(p).as_ptr(), m) }, 0);
        mark(&src.join("hidden/f"), 0x3);
        mark(&src.join("hidden"), 0x2);

        let progress = Progress::default();
        measure(&src, &progress);
        let mut errors = Vec::new();
        move_across(&src, &root.join("target"), &progress, &mut errors);

        assert!(errors.is_empty(), "{errors:?}");
        assert!(!src.exists());
        let attrs = |p: &str| fs::metadata(root.join(p)).unwrap().file_attributes() & 0x3;
        assert_eq!(attrs("target/hidden/f"), 0x3);
        assert_eq!(attrs("target/hidden"), 0x2);
        assert_eq!(progress.files.load(Relaxed), 1);
        assert_eq!(progress.bytes.load(Relaxed), progress.total_bytes.load(Relaxed));

        fs::remove_dir_all(root).unwrap();
    }

    #[cfg(windows)]
    #[test]
    fn a_failure_neither_stops_the_copy_nor_deletes_the_source() {
        use std::os::windows::fs::OpenOptionsExt;
        let root = scratch("failure");
        let src = root.join("source");
        fs::create_dir_all(&src).unwrap();
        for name in ["a", "b", "c"] {
            fs::write(src.join(name), name).unwrap();
        }
        let lock = fs::OpenOptions::new().read(true).share_mode(0).open(src.join("b")).unwrap();

        let mut errors = Vec::new();
        move_across(&src, &root.join("target"), &Progress::default(), &mut errors);
        drop(lock);

        assert_eq!(errors.len(), 2, "{errors:?}");
        assert!(root.join("target/a").exists() && root.join("target/c").exists());
        assert!(src.join("a").exists() && src.join("b").exists() && src.join("c").exists());

        fs::remove_dir_all(root).unwrap();
    }

    #[cfg(not(windows))]
    #[test]
    fn on_linux_a_failure_neither_stops_the_copy_nor_deletes_the_source() {
        use std::os::unix::fs::PermissionsExt as _;
        let root = scratch("failure");
        let src = root.join("source");
        fs::create_dir_all(&src).unwrap();
        for name in ["a", "b", "c"] {
            fs::write(src.join(name), name).unwrap();
        }
        // A file nobody can read, as a locked one is on Windows (root reads anything: the test is only meaningful without it).
        fs::set_permissions(src.join("b"), fs::Permissions::from_mode(0)).unwrap();
        if fs::File::open(src.join("b")).is_ok() {
            return;
        }

        let mut errors = Vec::new();
        move_across(&src, &root.join("target"), &Progress::default(), &mut errors);
        fs::set_permissions(src.join("b"), fs::Permissions::from_mode(0o644)).unwrap();

        assert_eq!(errors.len(), 2, "{errors:?}");
        assert!(root.join("target/a").exists() && root.join("target/c").exists());
        assert!(src.join("a").exists() && src.join("b").exists() && src.join("c").exists());

        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn does_not_replace_what_would_delete_the_source() {
        let root = scratch("conflict");
        fs::create_dir_all(root.join("a/a")).unwrap();
        fs::create_dir_all(root.join("b")).unwrap();
        fs::write(root.join("b/f"), "1").unwrap();
        fs::write(root.join("f"), "2").unwrap();

        assert_eq!(conflict(&root.join("b/f"), &root), Some(root.join("f")));
        assert_eq!(conflict(&root.join("f"), &root), None); // over itself
        assert_eq!(conflict(&root.join("a/a"), &root), None); // the source is inside
        assert_eq!(conflict(&root.join("a"), &root.join("a")), None); // into itself

        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn undo_puts_back_without_overwriting() {
        let root = scratch("undo");
        fs::create_dir_all(root.join("d")).unwrap();
        fs::write(root.join("f"), "x").unwrap();
        let progress = Progress::default();
        let (created, errors) = transfer(&root.join("f"), &root.join("d"), true, &progress);
        let created = created.unwrap();
        assert!(errors.is_empty() && !root.join("f").exists());

        fs::write(root.join("f"), "other").unwrap();
        assert!(!move_back(&created, &root.join("f"), &progress).is_empty());
        fs::remove_file(root.join("f")).unwrap();
        assert!(move_back(&created, &root.join("f"), &progress).is_empty());
        assert_eq!(fs::read_to_string(root.join("f")).unwrap(), "x");

        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn bulk_rename_is_all_or_nothing() {
        let root = scratch("batch");
        let paths = [root.join("a.txt"), root.join("b.txt")];
        for p in &paths {
            fs::write(p, "x").unwrap();
        }
        fs::write(root.join("photo 2.txt"), "not ours").unwrap();

        assert!(!bulk_rename(&paths, "photo {n}").1.is_empty());
        assert!(paths[0].exists() && !root.join("photo 1.txt").exists());

        let (done, errors) = bulk_rename(&paths, "trip");
        assert!(errors.is_empty() && done.len() == 2);
        assert!(root.join("trip (1).txt").exists() && root.join("trip (2).txt").exists());

        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn a_paused_copy_waits_to_be_resumed() {
        let root = scratch("pause");
        fs::write(root.join("f"), b"data").unwrap();
        let progress = std::sync::Arc::new(Progress::default());
        progress.paused.store(true, Relaxed);
        let (held, from, into) = (progress.clone(), root.join("f"), root.clone());
        let copy = std::thread::spawn(move || transfer(&from, &into, false, &held).1);
        std::thread::sleep(std::time::Duration::from_millis(300));
        assert!(!copy.is_finished() && progress.copying.load(Relaxed));
        progress.paused.store(false, Relaxed);
        assert!(copy.join().unwrap().is_empty());
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn cancel_stops_the_copy() {
        let root = scratch("cancel");
        fs::write(root.join("f"), "x").unwrap();
        let progress = Progress::default();
        progress.cancel.store(true, Relaxed);
        assert!(transfer(&root.join("f"), &root, false, &progress).1.is_empty());
        assert!(!root.join(format!("f - {}", tr("copy", "copia"))).exists());
        fs::remove_dir_all(root).unwrap();
    }
}
