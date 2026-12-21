//! Windows clipboard, previews, thumbnails, subfolder search and watching.

use crate::i18n::tr;
#[cfg(windows)]
use crate::i18n::trf;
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

#[cfg(windows)]
use clipboard_win::{Clipboard, Getter, formats, raw, register_format};
use futures::channel::mpsc::UnboundedSender;
use gpui::RenderImage;
use notify::Watcher as _;

use crate::Entry;

/// Wakes the interface from another thread.
#[derive(Clone)]
pub struct Wake(pub UnboundedSender<()>);

impl Wake {
    pub fn ping(&self) {
        // Without a window there is nobody left to tell.
        let _ = self.0.unbounded_send(());
    }
}

#[cfg(windows)]
mod clipboard_windows {
    use super::*;
    const EFFECT_FORMAT: &str = "Preferred DropEffect";

    /// Puts the files on the clipboard the way Explorer does.
    #[repr(C)]
    struct Point {
        x: i32,
        y: i32,
    }

    fn cursor() -> Option<Point> {
        #[link(name = "user32")]
        unsafe extern "system" {
            fn GetCursorPos(point: *mut Point) -> i32;
        }
        let mut at = Point { x: 0, y: 0 };
        (unsafe { GetCursorPos(&mut at) } != 0).then_some(at)
    }

    /// The handle of the screen the mouse pointer is on.
    pub fn cursor_monitor() -> Option<isize> {
        #[link(name = "user32")]
        unsafe extern "system" {
            fn MonitorFromPoint(point: Point, flags: u32) -> isize;
        }
        const NEAREST: u32 = 2;
        cursor().map(|at| unsafe { MonitorFromPoint(at, NEAREST) })
    }

    /// Is there another window (or nothing of this application) under the cursor? Used to know when a
    /// drag leaves towards another program, also if that window overlaps ours.
    pub fn cursor_outside(hwnd: isize) -> bool {
        #[link(name = "user32")]
        unsafe extern "system" {
            fn WindowFromPoint(point: Point) -> isize;
            fn GetAncestor(hwnd: isize, flags: u32) -> isize;
        }
        const GA_ROOT: u32 = 2;
        let Some(at) = cursor() else {
            return false;
        };
        unsafe {
            // The video window is a child of ours: its root is still `hwnd`.
            GetAncestor(WindowFromPoint(at), GA_ROOT) != hwnd
        }
    }

    /// Native Windows drag with these files (like Explorer's): they can be dropped on any
    /// program. Blocks until dropped: Windows requires doing it on the thread that got the
    /// click. If something moves, the folder watcher refreshes the list.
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
            // GPUI keeps the mouse captured while the button is down; the Windows drag needs it free.
            ReleaseCapture();
            let wide = |p: &Path| p.as_os_str().encode_wide().chain([0]).collect::<Vec<u16>>();
            // Parent folder and items relative to it, as Explorer does: that way the object also offers
            // the files as an HDROP list, which is what most programs read.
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
                // COPY | MOVE | LINK. No drag source of our own: Windows uses Explorer's.
                SHDoDragDrop(0, object, std::ptr::null_mut(), 7, &mut effect);
                // Release: third entry of the method table of every COM object.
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
        let text = |e: clipboard_win::ErrorCode| trf!("Clipboard: {e}", "Portapapeles: {e}");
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

    /// Files on the clipboard and whether they must be moved.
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

    pub fn clipboard_text() -> Option<String> {
        clipboard_win::get_clipboard_string().ok()
    }

    pub fn clipboard_has_files() -> bool {
        raw::is_format_avail(formats::CF_HDROP)
    }

    /// After moving what was cut, the clipboard points to paths that no longer exist.
    pub fn clipboard_clear() {
        if let Ok(_open) = Clipboard::new_attempts(10) {
            let _ = raw::empty();
        }
    }


}
#[cfg(windows)]
pub use clipboard_windows::*;

/// Files on the clipboard, Linux way: the type `x-special/gnome-copied-files` ("copy" or "cut", then one `file://`
/// address per line), which GNOME, KDE and the rest of the file managers read and write. Wayland and X11 have no
/// call for it in std or GPUI, so `wl-copy` and `xclip` do the talking when they are installed; whatever happens,
/// what was copied here can be pasted here.
#[cfg(not(windows))]
mod clipboard_linux {
    use std::{
        io::Write as _,
        path::PathBuf,
        process::{Command, Stdio},
        sync::Mutex,
        time::{Duration, Instant},
    };

    use crate::i18n::tr;

    const KIND: &str = "x-special/gnome-copied-files";
    static LOCAL: Mutex<Option<(Vec<PathBuf>, bool)>> = Mutex::new(None);
    /// When the system's clipboard was last asked whether it holds files, and what it said.
    static ASKED: Mutex<Option<(Instant, bool)>> = Mutex::new(None);

    fn wayland() -> bool {
        std::env::var_os("WAYLAND_DISPLAY").is_some_and(|v| !v.is_empty())
    }

    /// The program that reads the clipboard, with what it needs to be asked for `kind`.
    fn reader(kind: &str) -> Command {
        let mut command = if wayland() { Command::new("wl-paste") } else { Command::new("xclip") };
        match wayland() {
            true => command.args(["--no-newline", "--type", kind]),
            false => command.args(["-selection", "clipboard", "-o", "-t", kind]),
        };
        command.stdin(Stdio::null()).stderr(Stdio::null());
        command
    }

    /// Gives `data` to the clipboard as `kind`; it stays served by the tool after this returns.
    fn offer(kind: &str, data: &[u8]) -> bool {
        let mut command = if wayland() { Command::new("wl-copy") } else { Command::new("xclip") };
        match wayland() {
            true => command.args(["--type", kind]),
            false => command.args(["-selection", "clipboard", "-t", kind]),
        };
        let Ok(mut child) = command.stdin(Stdio::piped()).stdout(Stdio::null()).stderr(Stdio::null()).spawn() else { return false };
        let sent = child.stdin.take().is_some_and(|mut stdin| stdin.write_all(data).is_ok());
        // The tool stays alive serving the clipboard: it is not waited for.
        std::thread::spawn(move || drop(child.wait()));
        sent
    }

    fn encode(path: &std::path::Path) -> String {
        let mut out = String::from("file://");
        for byte in path.as_os_str().as_encoded_bytes() {
            match byte {
                b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' | b'/' => out.push(char::from(*byte)),
                other => out.push_str(&format!("%{other:02X}")),
            }
        }
        out
    }

    fn decode(address: &str) -> Option<PathBuf> {
        let text = address.trim().strip_prefix("file://")?;
        let bytes = text.as_bytes();
        let (mut out, mut at) = (Vec::with_capacity(bytes.len()), 0);
        while at < bytes.len() {
            let escaped = (bytes[at] == b'%').then(|| bytes.get(at + 1..at + 3).and_then(|h| std::str::from_utf8(h).ok()).and_then(|h| u8::from_str_radix(h, 16).ok())).flatten();
            match escaped {
                Some(byte) => (out.push(byte), at += 3).1,
                None => (out.push(bytes[at]), at += 1).1,
            }
        }
        Some(PathBuf::from(String::from_utf8_lossy(&out).into_owned()))
    }

    fn parse(text: &str) -> Option<(Vec<PathBuf>, bool)> {
        let mut lines = text.lines();
        let cut = lines.next()? == "cut";
        let paths: Vec<PathBuf> = lines.filter_map(decode).collect();
        (!paths.is_empty()).then_some((paths, cut))
    }

    pub fn clipboard_set(paths: &[PathBuf], cut: bool) -> Result<(), String> {
        if let Ok(mut local) = LOCAL.lock() {
            *local = Some((paths.to_vec(), cut));
        }
        let text = std::iter::once((if cut { "cut" } else { "copy" }).to_owned()).chain(paths.iter().map(|p| encode(p))).collect::<Vec<_>>().join("\n");
        // Without wl-copy or xclip the files can still be pasted inside Talis Files.
        let _ = offer(KIND, text.as_bytes());
        Ok(())
    }

    /// Files on the clipboard and whether they must be moved.
    pub fn clipboard_get() -> Option<(Vec<PathBuf>, bool)> {
        let system = reader(KIND).output().ok().filter(|out| out.status.success()).and_then(|out| parse(&String::from_utf8_lossy(&out.stdout)));
        system.or_else(|| LOCAL.lock().ok().and_then(|local| local.clone()))
    }

    pub fn clipboard_has_files() -> bool {
        if LOCAL.lock().is_ok_and(|local| local.is_some()) {
            return true;
        }
        // A menu asks every time it is drawn: the tool is only run once in a while.
        let mut asked = ASKED.lock().unwrap_or_else(|e| e.into_inner());
        if let Some((when, answer)) = *asked {
            if when.elapsed() < Duration::from_secs(2) {
                return answer;
            }
        }
        let list = if wayland() { Command::new("wl-paste").arg("--list-types").stdin(Stdio::null()).stderr(Stdio::null()).output() } else { Command::new("xclip").args(["-selection", "clipboard", "-o", "-t", "TARGETS"]).stdin(Stdio::null()).stderr(Stdio::null()).output() };
        let answer = list.is_ok_and(|out| String::from_utf8_lossy(&out.stdout).lines().any(|line| line.trim() == KIND || line.trim() == "text/uri-list"));
        *asked = Some((Instant::now(), answer));
        answer
    }

    /// After moving what was cut, the clipboard points to paths that no longer exist.
    pub fn clipboard_clear() {
        if let Ok(mut local) = LOCAL.lock() {
            *local = None;
        }
        if let Ok(mut asked) = ASKED.lock() {
            *asked = None;
        }
        let _ = if wayland() { Command::new("wl-copy").arg("--clear").status() } else { offer("text/plain", b"").then(|| std::process::ExitStatus::default()).ok_or_else(|| std::io::Error::other(tr("no clipboard", "sin portapapeles"))) };
    }

    pub fn clipboard_text() -> Option<String> {
        let out = if wayland() { Command::new("wl-paste").arg("--no-newline").stdin(Stdio::null()).stderr(Stdio::null()).output() } else { Command::new("xclip").args(["-selection", "clipboard", "-o"]).stdin(Stdio::null()).stderr(Stdio::null()).output() }.ok()?;
        out.status.success().then(|| String::from_utf8_lossy(&out.stdout).into_owned())
    }

    /// Nothing starts a drag towards other programs here yet (GPUI's own drag works inside the window).
    pub fn drag_out(_paths: &[PathBuf]) {}

    pub fn cursor_outside(_window: isize) -> bool {
        false
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        #[test]
        fn files_go_through_the_clipboard_format_and_back() {
            let paths = [PathBuf::from("/home/a/My file é.txt"), PathBuf::from("/tmp/b")];
            let text = std::iter::once("cut".to_owned()).chain(paths.iter().map(|p| encode(p))).collect::<Vec<_>>().join("\n");
            assert!(text.contains("My%20file%20%C3%A9.txt"));
            assert_eq!(parse(&text), Some((paths.to_vec(), true)));
            assert_eq!(parse("copy"), None);
        }
    }
}
#[cfg(not(windows))]
pub use clipboard_linux::*;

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

/// Programs and shortcuts: their thumbnail is the icon Windows gives them.
fn has_own_icon(path: &Path) -> bool {
    matches!(kind(path).as_str(), "exe" | "lnk" | "msi" | "desktop") || path.starts_with("shell:AppsFolder")
}

/// What shows with its own drawing in the list and in the grid.
pub fn has_thumbnail(path: &Path) -> bool {
    is_image(path) || has_own_icon(path)
}

/// The icon of a program: the one its `.desktop` file names, looked for in the icon themes.
#[cfg(not(windows))]
pub fn shell_icon(path: &Path) -> Option<Arc<RenderImage>> {
    if kind(path) != "desktop" {
        return None;
    }
    let icon = crate::desktop_linux::icon_of(path)?;
    if kind(&icon) == "svg" {
        return vector(&icon, 128);
    }
    let mut reader = image::ImageReader::open(icon).ok()?.with_guessed_format().ok()?;
    let mut limits = image::Limits::default();
    limits.max_alloc = Some(64 << 20);
    reader.limits(limits);
    Some(render(shrunk(reader.decode().ok()?, 128), false))
}

/// The icon Windows shows for this file (`IShellItemImageFactory`). The thread must have COM.
#[cfg(windows)]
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
        // Method 3: GetImage(size, options, &bitmap). Method 2: Release.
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

/// What is tried with the player; which of these play depends on the codecs Windows has. No `.ts`: it is almost always code.
fn is_media(path: &Path) -> bool {
    matches!(
        kind(path).as_str(),
        "mp4" | "mkv" | "mov" | "avi" | "webm" | "wmv" | "flv" | "m4v" | "mpg" | "mpeg" | "m2ts" | "3gp"
            | "mp3" | "wav" | "flac" | "ogg" | "m4a" | "aac" | "opus" | "wma"
    )
}

/// GPUI expects non-premultiplied BGRA.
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
    // System fonts are read only once, and only if there is text to draw.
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
    // A damaged or huge file must not exhaust memory.
    let mut limits = image::Limits::default();
    limits.max_alloc = Some(256 << 20);
    reader.limits(limits);
    Some(render(shrunk(reader.decode().ok()?, max), false))
}

/// The frames of an animated GIF or WebP, one at a time.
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

/// A frame ready to paint: with the delay corrected and reduced to 800 px at most.
fn prepared(frame: image::Frame) -> image::Frame {
    let (num, den) = frame.delay().numer_denom_ms();
    // Like browsers: an almost null delay means "fast", not "no pause".
    let delay = if num / den.max(1) < 20 { image::Delay::from_numer_denom_ms(100, 1) } else { frame.delay() };
    let pixels = shrunk(frame.into_buffer().into(), 800);
    let still = to_frame(pixels, false);
    image::Frame::from_parts(still.into_buffer(), 0, 0, delay)
}

/// Maximum memory for the frames of an animation (instead of a fixed number of them: a small GIF
/// fits with thousands of frames, and a huge one with few).
const ANIMATION_BUDGET: usize = 192 << 20;

/// All the frames that fit the budget, as a single animated image.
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

/// Animated GIF or WebP: the first frame shows instantly and the full animation arrives later,
/// decoded on another thread.
fn animation(path: &Path, wake: &Wake) -> Option<Preview> {
    let mut source = frame_source(path)?;
    let first = prepared(source.next()?.ok()?);
    // Without a second frame it is not an animation.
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

/// Text of an office XML, with a line break per paragraph.
fn xml_text(xml: &str, out: &mut String) {
    for part in xml.split('<') {
        let Some((tag, text)) = part.split_once('>') else {
            continue;
        };
        if matches!(tag, "/w:p" | "/a:p" | "/text:p" | "/text:h" | "w:br/") {
            out.push('\n');
        }
        // Word field codes are not document text.
        if !tag.starts_with("w:instrText") && !tag.starts_with('?') {
            let text = text.replace("&lt;", "<").replace("&gt;", ">");
            let text = text.replace("&quot;", "\"").replace("&apos;", "'").replace("&amp;", "&");
            out.push_str(&text);
        }
    }
}

/// Just the text: without the document layout. Stops after `limit` bytes.
fn office_text(path: &Path, limit: usize) -> Option<String> {
    let kind = kind(path);
    let mut zip = zip::ZipArchive::new(fs::File::open(path).ok()?).ok()?;
    let parts: Vec<String> = match kind.as_str() {
        "docx" => vec!["word/document.xml".into()],
        "pptx" => (1..=50).map(|n| format!("ppt/slides/slide{n}.xml")).collect(),
        // The words of the cells: numbers are kept apart and are not searched.
        "xlsx" | "xlsm" => vec!["xl/sharedStrings.xml".into()],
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
        if out.len() > limit {
            break;
        }
    }
    (!out.trim().is_empty()).then_some(out)
}

/// A sheet already read: its rows and the width in pixels of each column.
pub struct Sheet {
    pub rows: Vec<Vec<String>>,
    pub widths: Vec<f32>,
}

pub enum SheetMsg {
    /// The sheet names, as soon as the workbook opens.
    Names(Vec<String>),
    Sheet(usize, Arc<Sheet>),
}

/// A spreadsheet: opened and read on another thread, sheet by sheet, only those asked for.
pub struct Workbook {
    ask: mpsc::Sender<usize>,
    pub ready: mpsc::Receiver<SheetMsg>,
}

impl Workbook {
    pub fn want(&self, sheet: usize) {
        let _ = self.ask.send(sheet);
    }
}

/// The most that is read of a sheet.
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
            // The width of each column comes from the first rows.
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

/// Size of each chunk read from a text file.
const TEXT_CHUNK: usize = 256 << 10;

/// A chunk of text, always cut at the end of a line (except the last one).
pub struct TextChunk {
    pub text: String,
    /// It was the end of the file.
    pub done: bool,
}

/// Reads a text file in chunks, when asked.
pub struct TextLoader {
    ask: mpsc::Sender<()>,
    pub ready: mpsc::Receiver<TextChunk>,
}

impl TextLoader {
    /// Asks for the next chunk (if one is already asked for, nothing happens).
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

/// Up to the end of the last complete line: the rest is carried to the next chunk. Without any line
/// break (one huge line), it is cut where due.
fn cut_at_line(data: &[u8]) -> usize {
    data.iter().rposition(|&b| b == b'\n').map_or(data.len(), |i| i + 1)
}

/// A text file: the first chunk now, and the rest on demand, on another thread.
fn text_file(path: &Path, wake: &Wake) -> Preview {
    let Ok(mut file) = fs::File::open(path) else { return Preview::Nothing(tr("Could not open the file", "No se pudo abrir el archivo")) };
    let mut first = vec![0u8; TEXT_CHUNK];
    let read = read_fill(&mut file, &mut first);
    first.truncate(read);
    // A zero byte gives away a binary file.
    if first.contains(&0) {
        return Preview::Nothing(tr("No preview for this type of file", "Sin vista previa para este tipo de archivo"));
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
        // Each request reads a chunk; if several arrive together, they are answered with one.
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

/// An open PDF. The sizes of all its pages are known from the start (so the document has its
/// height and scrollbar right away), but only those asked for are drawn, on another thread.
pub struct Document {
    /// Width and height in pixels of each page when drawn.
    pub sizes: Vec<(f32, f32)>,
    ask: mpsc::Sender<Vec<usize>>,
    /// Pages already drawn, as they finish.
    pub ready: mpsc::Receiver<(usize, Arc<RenderImage>)>,
}

impl Document {
    /// The pages of interest, most urgent first. Replaces what was asked before: what is no longer in
    /// the list stops being drawn. Dropping the document ends the thread.
    pub fn want(&self, pages: Vec<usize>) {
        let _ = self.ask.send(pages);
    }
}

/// How many pages are kept loaded ahead of and behind the visible ones.
const PAGES_AHEAD: usize = 2;
const PAGES_BEHIND: usize = 2;

/// The pages visible with this scroll: (first, last). `tops` and `heights` are the position
/// and height of each one, and `view` the height of the visible area.
pub fn visible_pages(tops: &[f32], heights: &[f32], scrolled: f32, view: f32) -> (usize, usize) {
    let n = tops.len().min(heights.len());
    if n == 0 {
        return (0, 0);
    }
    let first = (0..n).find(|&i| tops[i] + heights[i] > scrolled).unwrap_or(n - 1);
    let last = (first..n).take_while(|&i| tops[i] < scrolled + view).last().unwrap_or(first);
    (first, last)
}

/// Which pages to keep loaded, `(first, last)`, and in what order to ask for them: the visible first, then
/// the following ones (where reading goes) and last the previous ones.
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

/// Opens the PDF and starts the thread that draws its pages on demand. Draws the first three now.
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
            // The latest list rules: if another arrived, what was left of the previous one no longer matters.
            while let Ok(newer) = asked.try_recv() {
                pending = newer;
            }
            if pending.is_empty() {
                match asked.recv() {
                    Ok(list) => pending = list,
                    Err(_) => return, // the document was dropped
                }
                continue;
            }
            let index = pending.remove(0);
            let Some(page) = pdf.pages().get(index) else { continue };
            let (width, height) = page.render_dimensions();
            let scale = (1000.0 / width).min(1600.0 / height);
            let settings = PixmapSettings { x_scale: scale, y_scale: scale, bg_color: hayro::vello_cpu::color::palette::css::WHITE };
            // A damaged page must not take down the rest: it is skipped.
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
    /// An image, or the pages of a document.
    Pages(Vec<Arc<RenderImage>>),
    /// A PDF: its pages are drawn as needed.
    Document(Document),
    Text(String),
    /// Animated image: the first frame now, and the full animation when it finishes decoding.
    Animation { still: Arc<RenderImage>, full: mpsc::Receiver<Arc<RenderImage>> },
    /// A spreadsheet: its sheets are read when asked for.
    Sheets(Workbook),
    /// A big text file: the first chunk, and the rest on demand.
    TextFile { first: String, loader: TextLoader },
    /// Video or audio: real path handed to the player.
    Media(PathBuf),
    Nothing(&'static str),
}

/// What is shown when pressing Space.
pub fn preview(path: &Path, wake: &Wake) -> Preview {
    // A damaged file must not leave the view loading forever.
    std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| read_preview(path, wake)))
        .unwrap_or(Preview::Nothing(tr("Could not read the file", "No se pudo leer el archivo")))
}

fn read_preview(path: &Path, wake: &Wake) -> Preview {
    let temporary;
    let path = if crate::zips::split(path).is_some_and(|(_, inner)| !inner.as_os_str().is_empty()) {
        match crate::zips::extract_temp(path) {
            Ok(p) => {
                temporary = p;
                &temporary
            }
            Err(_) => return Preview::Nothing(tr("Could not extract from the archive", "No se pudo extraer del archivo comprimido")),
        }
    } else {
        path
    };
    if path.is_dir() {
        return Preview::Nothing(tr("Folder", "Carpeta"));
    }
    if is_media(path) {
        return Preview::Media(path.to_owned());
    }
    if let Some(animation) = animation(path, wake) {
        return animation;
    }
    if is_image(path) {
        return thumbnail(path, 1600).map_or(Preview::Nothing(tr("Could not read the image", "No se pudo leer la imagen")), |p| {
            Preview::Pages(vec![p])
        });
    }
    match kind(path).as_str() {
        "pdf" => {
            return open_pdf(path, wake.clone()).map_or(Preview::Nothing(tr("Could not read the PDF", "No se pudo leer el PDF")), Preview::Document);
        }
        "docx" | "pptx" | "odt" | "odp" => {
            return office_text(path, TEXT_LIMIT)
                .map_or(Preview::Nothing(tr("Could not read the document", "No se pudo leer el documento")), Preview::Text);
        }
        "xlsx" | "xlsm" | "xlsb" | "xls" | "ods" => return Preview::Sheets(open_workbook(path, wake)),
        _ => {}
    }
    text_file(path, wake)
}

/// Thumbnails decoded on another thread, only for what gets to be seen.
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
            #[cfg(windows)]
            #[link(name = "ole32")]
            unsafe extern "system" {
                fn OleInitialize(reserved: *mut std::ffi::c_void) -> i32;
                fn OleUninitialize();
            }
            #[cfg(windows)]
            unsafe { OleInitialize(std::ptr::null_mut()) };
            // Ends by itself when `Thumbs` is dropped.
            for path in asked {
                // Nothing is read of what is only in the cloud: doing it would download it.
                let away = fs::symlink_metadata(&path).is_ok_and(|m| crate::cloud::online_only(crate::sys::attributes(&m)));
                let image = if away { None } else { thumbnail(&path, 256) };
                if send.send((path, image)).is_err() {
                    break;
                }
                wake.ping();
            }
            #[cfg(windows)]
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

    /// What was decoded, to free its textures when changing folder.
    pub fn images(&mut self) -> impl Iterator<Item = Arc<RenderImage>> + '_ {
        self.cache.extend(self.done.try_iter());
        self.cache.drain().filter_map(|(_, image)| image)
    }
}

#[derive(Clone, Copy, PartialEq)]
pub enum Shown {
    Tag(usize),
    Recent,
    Duplicates,
}

/// Recursive search in progress. Dropping it stops the thread.
pub struct Search {
    pub found: mpsc::Receiver<Entry>,
    stop: Arc<AtomicBool>,
    /// The thread has finished searching (to show "Searching…" while it has not).
    done: Arc<AtomicBool>,
    /// It is not a search by name: a list is being viewed (a tag or the recent files).
    pub shown: Option<Shown>,
}

/// When dropped, marks the search as finished and tells the window: that covers any way out of the thread.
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
    /// A search whose results are sent by someone else (the index) through this channel.
    pub fn new(found: mpsc::Receiver<Entry>) -> Search {
        Search { found, stop: Arc::new(AtomicBool::new(false)), done: Arc::new(AtomicBool::new(false)), shown: None }
    }

    pub fn done_flag(&self) -> Arc<AtomicBool> {
        self.done.clone()
    }

    /// Is there nothing left to search?
    pub fn finished(&self) -> bool {
        self.done.load(Relaxed)
    }

    /// Set when the search is dropped: whoever produces the results must stop.
    pub fn stop_flag(&self) -> Arc<AtomicBool> {
        self.stop.clone()
    }
}

// shortcut: bigger files are not looked into, nor PDFs; an index of contents if that falls short.
const CONTENT_LIMIT: u64 = 8 << 20;

/// A text file (UTF-8 or UTF-16). What is not text is told by its start, without reading the rest.
fn plain_text(path: &Path) -> Option<String> {
    use std::io::Read as _;
    let mut file = fs::File::open(path).ok()?;
    let mut bytes = Vec::with_capacity(8193);
    (&mut file).take(8192).read_to_end(&mut bytes).ok()?;
    let utf16 = bytes.starts_with(&[0xff, 0xfe]);
    // A zero byte means it is not text.
    if !utf16 && bytes.contains(&0) {
        return None;
    }
    // Most files are smaller than the start already read: nothing more to ask the disk.
    if bytes.len() == 8192 {
        file.read_to_end(&mut bytes).ok()?;
    }
    Some(if utf16 {
        String::from_utf16_lossy(&bytes[2..].chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect::<Vec<_>>())
    } else {
        String::from_utf8_lossy(&bytes).into_owned()
    })
}

/// Is `needle` (already lowercase) written inside the file? Office documents and plain text (UTF-8 or UTF-16).
fn contains_text(path: &Path, needle: &str) -> bool {
    let Ok(meta) = fs::metadata(path) else { return false };
    // Reading what is only in the cloud would download it.
    if meta.len() > CONTENT_LIMIT || crate::cloud::online_only(crate::sys::attributes(&meta)) {
        return false;
    }
    let text = match kind(path).as_str() {
        "docx" | "pptx" | "xlsx" | "xlsm" | "odt" | "odp" | "ods" => office_text(path, CONTENT_LIMIT as usize),
        _ => plain_text(path),
    };
    text.is_some_and(|t| t.to_lowercase().contains(needle))
}

// shortcut: cut at 5,000 results; paginate if more ever need to be seen.
const MAX_RESULTS: usize = 5000;

/// Looks under `root` for names with `needle` or, with `contents`, for files that have it written inside.
pub fn search(root: PathBuf, typed: &str, contents: bool, hidden: bool, wake: Wake) -> Search {
    let (send, found) = mpsc::channel();
    let stop = Arc::new(AtomicBool::new(false));
    let done = Arc::new(AtomicBool::new(false));
    // Filtered here too: otherwise the limit would fill up with what is not wanted.
    let query = crate::filter::Query::parse(typed);
    let (needle, stopped, finished) = (query.text.to_lowercase(), stop.clone(), done.clone());
    std::thread::spawn(move || {
        let _finish = Finish::new(finished, wake.clone());
        let mut pending = vec![root];
        let mut count = 0;
        while let Some(dir) = pending.pop() {
            let Ok(entries) = fs::read_dir(&dir) else {
                continue; // no permission: skipped
            };
            for entry in entries.flatten() {
                if stopped.load(Relaxed) || count >= MAX_RESULTS {
                    return;
                }
                let entry = Entry::from(entry);
                if entry.hidden && !hidden {
                    continue;
                }
                // Links are not entered: they could form loops.
                if entry.is_dir && !entry.path.is_symlink() {
                    pending.push(entry.path.clone());
                }
                let found = query.allows(&entry.name, entry.is_dir, entry.size, entry.modified, std::time::SystemTime::now())
                    && match contents {
                        true => !entry.is_dir && !needle.is_empty() && contains_text(&entry.path, &needle),
                        false => entry.name.to_lowercase().contains(&needle),
                    };
                if found {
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

/// Reports changes in a folder (no subfolders).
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
    fn looks_for_text_inside_files() {
        let root = std::env::temp_dir().join(format!("talis-inside-{}", std::process::id()));
        fs::create_dir_all(&root).unwrap();
        fs::write(root.join("a.txt"), "The Invoice").unwrap();
        fs::write(root.join("b.txt"), [0xff, 0xfe].into_iter().chain("Invoice".encode_utf16().flat_map(u16::to_le_bytes)).collect::<Vec<_>>()).unwrap();
        fs::write(root.join("c.bin"), b"\0invoice").unwrap();
        let mut docx = zip::ZipWriter::new(fs::File::create(root.join("d.docx")).unwrap());
        docx.start_file("word/document.xml", zip::write::SimpleFileOptions::default()).unwrap();
        std::io::Write::write_all(&mut docx, b"<w:p><w:t>Invoice</w:t></w:p>").unwrap();
        docx.finish().unwrap();
        let found = ["a.txt", "b.txt", "c.bin", "d.docx", "missing"].map(|name| contains_text(&root.join(name), "invoice"));
        assert_eq!(found, [true, true, false, true, false]);
        let _ = fs::remove_dir_all(root);
    }

    #[cfg(windows)]
    #[test]
    fn a_program_has_its_icon() {
        #[link(name = "ole32")]
        unsafe extern "system" {
            fn OleInitialize(reserved: *mut std::ffi::c_void) -> i32;
        }
        unsafe { OleInitialize(std::ptr::null_mut()) };
        let windows = std::env::var("WINDIR").unwrap();
        assert!(thumbnail(&Path::new(&windows).join("explorer.exe"), 256).is_some());
    }

    /// A notice that reaches nobody: tests have no window.
    fn quiet() -> Wake {
        let (tx, _rx) = futures::channel::mpsc::unbounded();
        Wake(tx)
    }

    #[test]
    fn previews_svg_animation_and_word_text() {
        let root = std::env::temp_dir().join(format!("talis-types-{}", std::process::id()));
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
        // The first frame arrives now; the full animation later.
        let Preview::Animation { still, full } = preview(&gif, &quiet()) else { panic!("a two-frame GIF is an animation") };
        assert_eq!(still.frame_count(), 1);
        assert_eq!(full.recv_timeout(std::time::Duration::from_secs(20)).unwrap().frame_count(), 2);

        let mut text = String::new();
        xml_text("<w:p><w:t>one &amp; two</w:t></w:p><w:p><w:t>three</w:t></w:p>", &mut text);
        assert_eq!(text, "one & two\nthree\n");
        assert!(matches!(preview(&root.join("v.MP4"), &quiet()), Preview::Media(_)));
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn previews_pdf() {
        let root = std::env::temp_dir().join(format!("talis-view-{}", std::process::id()));
        fs::create_dir_all(&root).unwrap();
        let pdf = root.join("a.pdf");
        fs::write(&pdf, "%PDF-1.4\n1 0 obj<</Type/Catalog/Pages 2 0 R>>endobj\n\
            2 0 obj<</Type/Pages/Kids[3 0 R]/Count 1>>endobj\n\
            3 0 obj<</Type/Page/Parent 2 0 R/MediaBox[0 0 200 100]>>endobj\n\
            trailer<</Root 1 0 R>>\n%%EOF").unwrap();
        // The sizes are known already, and the first page arrives drawn right away.
        let Preview::Document(doc) = preview(&pdf, &quiet()) else { panic!("a PDF is a document") };
        assert_eq!(doc.sizes, [(1000.0, 500.0)]);
        let (index, page) = doc.ready.recv_timeout(std::time::Duration::from_secs(20)).unwrap();
        assert_eq!((index, u32::from(page.size(0).width), u32::from(page.size(0).height)), (0, 1000, 500));
        fs::write(&pdf, "%PDF broken").unwrap();
        assert!(matches!(preview(&pdf, &quiet()), Preview::Nothing(_)));

        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn a_long_pdf_opens_at_once_and_draws_only_what_is_asked() {
        let root = std::env::temp_dir().join(format!("talis-long-pdf-{}-{}", std::process::id(), std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_nanos())));
        fs::create_dir_all(&root).unwrap();
        // 500 pages: 1 is the catalog, 2 the tree, from 3 on the pages.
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
        let pdf = root.join("long.pdf");
        fs::write(&pdf, text).unwrap();
        let started = std::time::Instant::now();
        let Preview::Document(doc) = preview(&pdf, &quiet()) else { panic!("a PDF is a document") };
        let opened = started.elapsed();
        eprintln!("opened in {opened:?}: {} pages of {:?}", doc.sizes.len(), doc.sizes[0]);
        assert_eq!(doc.sizes.len(), pages);
        assert!(opened < std::time::Duration::from_secs(2), "opening took {opened:?}");
        // Jump far: only those pages are asked for and they arrive; the 500 are not drawn.
        doc.want(vec![300, 301, 302]);
        let mut seen = Vec::new();
        let limit = std::time::Instant::now() + std::time::Duration::from_secs(30);
        while !(seen.contains(&300) && seen.contains(&301) && seen.contains(&302)) {
            let left = limit.saturating_duration_since(std::time::Instant::now());
            let (index, _) = doc.ready.recv_timeout(left).expect("the requested pages arrive");
            seen.push(index);
        }
        eprintln!("pages received until having the requested ones: {seen:?} in {:?}", started.elapsed());
        assert!(seen.len() <= 6, "drew too many: {seen:?}");
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn the_page_window_keeps_two_ahead_and_two_behind() {
        // Ten pages 100 high with 10 of gap.
        let heights = vec![100.0; 10];
        let tops: Vec<f32> = (0..10).map(|i| i as f32 * 110.0).collect();
        assert_eq!(visible_pages(&tops, &heights, 0.0, 150.0), (0, 1));
        assert_eq!(visible_pages(&tops, &heights, 500.0, 120.0), (4, 5));
        // Past the end, the last one.
        assert_eq!(visible_pages(&tops, &heights, 5000.0, 100.0), (9, 9));
        // 4 and 5 are visible: 2 to 7 are kept, and asked for in order of urgency.
        assert_eq!(load_plan(4, 5, 10), (2, 7, vec![4, 5, 6, 7, 3, 2]));
        // At the start there are no previous ones; at the end, no following ones.
        assert_eq!(load_plan(0, 0, 10), (0, 2, vec![0, 1, 2]));
        assert_eq!(load_plan(8, 9, 10), (6, 9, vec![8, 9, 7, 6]));
        // A one-page document.
        assert_eq!(load_plan(0, 0, 1), (0, 0, vec![0]));
        assert_eq!(load_plan(0, 0, 0), (0, 0, vec![]));
    }

    #[test]
    fn a_big_text_is_read_in_chunks_without_losing_anything() {
        let root = std::env::temp_dir().join(format!("talis-text-{}-{}", std::process::id(), std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_nanos())));
        fs::create_dir_all(&root).unwrap();
        // About 1.5 MB of numbered lines, with accents and Windows line endings in some.
        let original: String = (0..40_000).map(|i| format!("line {i} with ñandú and accents{}", if i % 3 == 0 { "\r\n" } else { "\n" })).collect();
        assert!(original.len() > 3 * TEXT_CHUNK);
        let file = root.join("big.log");
        fs::write(&file, &original).unwrap();
        let Preview::TextFile { first, loader } = preview(&file, &quiet()) else { panic!("a big text is read in chunks") };
        // The first chunk already brings a lot and ends on a full line; the rest arrives when asked.
        assert!(first.len() <= TEXT_CHUNK && first.ends_with('\n'));
        let mut joined = first;
        loop {
            loader.more();
            let chunk = loader.ready.recv_timeout(std::time::Duration::from_secs(20)).unwrap();
            assert!(chunk.done || chunk.text.ends_with('\n'), "a chunk cut a line");
            joined.push_str(&chunk.text);
            if chunk.done {
                break;
            }
        }
        assert_eq!(joined, original);
        // A small one is read whole, without a reader.
        let small = root.join("small.txt");
        fs::write(&small, "hello\nadiós\n").unwrap();
        assert!(matches!(preview(&small, &quiet()), Preview::Text(t) if t == "hello\nadiós\n"));
        // And a binary one is not shown.
        fs::write(root.join("b.bin"), [0u8, 1, 2, 3]).unwrap();
        assert!(matches!(preview(&root.join("b.bin"), &quiet()), Preview::Nothing(_)));
        let _ = fs::remove_dir_all(root);
    }
}
