//! The Windows context menu commands (7-Zip, Git, "Send to"…) to draw them in our own menu.
//! The shell is asked to fill one of its menus, which is read, and the chosen command is run.

use std::{ffi::c_void, os::windows::ffi::OsStrExt as _, path::{Path, PathBuf}, sync::Arc};

use gpui::RenderImage;

#[repr(C)]
struct Guid(u32, u16, u16, [u8; 8]);
const IID_ISHELLFOLDER: Guid = Guid(0x0002_14e6, 0, 0, [0xc0, 0, 0, 0, 0, 0, 0, 0x46]);
const IID_ICONTEXTMENU: Guid = Guid(0x0002_14e4, 0, 0, [0xc0, 0, 0, 0, 0, 0, 0, 0x46]);
const IID_ICONTEXTMENU2: Guid = Guid(0x0002_14f4, 0, 0, [0xc0, 0, 0, 0, 0, 0, 0, 0x46]);
/// The Windows "New" menu (Folder, Shortcut, Text document...): a shell object that is
/// initialized with the folder and fills a menu.
const CLSID_NEWMENU: Guid = Guid(0xd969_a300, 0xe7ff, 0x11d0, [0xa9, 0x3b, 0x00, 0xa0, 0xc9, 0x0f, 0x27, 0x19]);
const IID_ISHELLEXTINIT: Guid = Guid(0x0002_14e8, 0, 0, [0xc0, 0, 0, 0, 0, 0, 0, 0x46]);

/// First command number of the "New" menu: a range other than that of a file menu, so that when
/// a command runs it is known which one it belongs to.
pub const NEW_FIRST: u32 = 0x4000;

const IID_ICONTEXTMENU3: Guid = Guid(0xbcfc_e0a0, 0xec17, 0x11d0, [0x8d, 0x10, 0x00, 0xa0, 0xc9, 0x0f, 0x27, 0x19]);

#[repr(C)]
struct InvokeInfo {
    size: u32,
    mask: u32,
    hwnd: isize,
    verb: *const u8,
    parameters: *const u8,
    directory: *const u8,
    show: i32,
    hotkey: u32,
    icon: isize,
}

#[repr(C)]
struct MenuItemInfo {
    size: u32,
    mask: u32,
    kind: u32,
    state: u32,
    id: u32,
    submenu: isize,
    checked: isize,
    unchecked: isize,
    data: usize,
    text: *mut u16,
    chars: u32,
    bitmap: isize,
}

/// GDI BITMAP: only its size and bits per pixel are needed.
#[repr(C)]
struct Bitmap {
    kind: i32,
    width: i32,
    height: i32,
    width_bytes: i32,
    planes: u16,
    bits_per_pixel: u16,
    bits: *mut c_void,
}

/// BITMAPINFO to request the pixels as 32 bits, top to bottom.
#[repr(C)]
struct BitmapInfo {
    size: u32,
    width: i32,
    height: i32,
    planes: u16,
    bit_count: u16,
    compression: u32,
    size_image: u32,
    x_pels: i32,
    y_pels: i32,
    colors_used: u32,
    colors_important: u32,
    colors: [u32; 1],
}

#[link(name = "shell32")]
unsafe extern "system" {
    fn ILCreateFromPathW(path: *const u16) -> *mut c_void;
    fn ILFree(pidl: *mut c_void);
    fn ILFindLastID(pidl: *const c_void) -> *const c_void;
    fn SHBindToParent(pidl: *const c_void, iid: *const Guid, out: *mut *mut c_void, last: *mut *const c_void) -> i32;
}

#[link(name = "ole32")]
unsafe extern "system" {
    fn CoCreateInstance(clsid: *const Guid, outer: *mut c_void, context: u32, iid: *const Guid, out: *mut *mut c_void) -> i32;
}

#[link(name = "user32")]
unsafe extern "system" {
    fn CreatePopupMenu() -> isize;
    fn DestroyMenu(menu: isize) -> i32;
    fn GetMenuItemCount(menu: isize) -> i32;
    fn GetMenuItemInfoW(menu: isize, position: u32, by_position: i32, info: *mut MenuItemInfo) -> i32;
    fn GetDC(hwnd: isize) -> isize;
    fn ReleaseDC(hwnd: isize, dc: isize) -> i32;
}

#[link(name = "gdi32")]
unsafe extern "system" {
    fn GetObjectW(handle: isize, size: i32, out: *mut c_void) -> i32;
    fn GetDIBits(dc: isize, bitmap: isize, start: u32, lines: u32, bits: *mut c_void, info: *mut BitmapInfo, usage: u32) -> i32;
}

/// The icon of a command, already an image GPUI can paint.
#[derive(Clone)]
pub struct Icon(pub Arc<RenderImage>);

impl std::fmt::Debug for Icon {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Icon")
    }
}

impl PartialEq for Icon {
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.0, &other.0)
    }
}

/// Converts the HBITMAP Windows attaches to a menu command. Small values (1 to 11, and -1)
/// are not images but special marks ("draw it yourself"), and those are not read.
pub(crate) unsafe fn icon_of(bitmap: isize) -> Option<Icon> {
    // A GDI handle may come out negative and be valid: only -1 and 0..=11 are marks.
    if (-1..=11).contains(&bitmap) {
        return None;
    }
    unsafe {
        let mut info = Bitmap { kind: 0, width: 0, height: 0, width_bytes: 0, planes: 0, bits_per_pixel: 0, bits: std::ptr::null_mut() };
        if GetObjectW(bitmap, std::mem::size_of::<Bitmap>() as i32, (&raw mut info).cast()) == 0 {
            return None;
        }
        let (width, height) = (info.width, info.height.abs());
        if !(1..=128).contains(&width) || !(1..=128).contains(&height) {
            return None;
        }
        let mut pixels = vec![0u8; (width * height * 4) as usize];
        let mut header = BitmapInfo {
            size: 40,
            width,
            height: -height, // negative: top to bottom
            planes: 1,
            bit_count: 32,
            compression: 0,
            size_image: 0,
            x_pels: 0,
            y_pels: 0,
            colors_used: 0,
            colors_important: 0,
            colors: [0],
        };
        let dc = GetDC(0);
        let lines = GetDIBits(dc, bitmap, 0, height as u32, pixels.as_mut_ptr().cast(), &mut header, 0);
        ReleaseDC(0, dc);
        if lines == 0 {
            return None;
        }
        // Windows gives BGRA. If no transparency came filled in, the bitmap had no alpha: opaque.
        let has_alpha = pixels.chunks_exact(4).any(|p| p[3] != 0);
        for p in pixels.chunks_exact_mut(4) {
            p.swap(0, 2);
            if !has_alpha {
                p[3] = 255;
            }
        }
        let image = image::RgbaImage::from_raw(width as u32, height as u32, pixels)?;
        // Menu bitmaps with alpha come premultiplied.
        Some(Icon(crate::extras::render(image, has_alpha)))
    }
}

/// A Windows menu command ready to draw.
#[derive(Clone, Debug, PartialEq)]
pub enum Entry {
    Separator,
    Command { id: u32, label: String, enabled: bool, icon: Option<Icon> },
    Submenu { label: String, items: Vec<Entry>, enabled: bool },
}

/// A COM pointer: its methods are in the function table it points to.
unsafe fn method(object: *mut c_void, index: usize) -> usize {
    unsafe { *(*object.cast::<*const usize>()).add(index) }
}

unsafe fn release(object: *mut c_void) {
    if !object.is_null() {
        let call: unsafe extern "system" fn(*mut c_void) -> u32 = unsafe { std::mem::transmute(method(object, 2)) };
        unsafe { call(object) };
    }
}

/// Commands the program already offers in its own menu: not repeated.
const OWN_VERBS: [&str; 14] = [
    "open", "opennew", "opennewwindow", "opennewtab", "openas", "cut", "copy", "paste", "delete", "rename",
    "properties", "copyaspath", "pintohome", "explore",
];

/// Without the `&` mnemonic or the shortcut after the tab: "&Copy\tCtrl+C" -> "Copy".
pub fn clean_label(raw: &str) -> String {
    let text = raw.split('\t').next().unwrap_or_default();
    let mut out = String::new();
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        match (c, chars.peek()) {
            ('&', Some('&')) => {
                out.push('&');
                chars.next();
            }
            ('&', _) => {}
            _ => out.push(c),
        }
    }
    out.trim().to_owned()
}

/// Removes leading, trailing and repeated separators, and submenus left empty.
pub fn tidy(items: Vec<Entry>) -> Vec<Entry> {
    let mut out: Vec<Entry> = Vec::new();
    for item in items {
        let item = match item {
            Entry::Submenu { label, items, enabled } => {
                let items = tidy(items);
                if items.is_empty() {
                    continue;
                }
                Entry::Submenu { label, items, enabled }
            }
            other => other,
        };
        if matches!(item, Entry::Separator) && matches!(out.last(), None | Some(Entry::Separator)) {
            continue;
        }
        out.push(item);
    }
    while matches!(out.last(), Some(Entry::Separator)) {
        out.pop();
    }
    out
}

/// The shell menu for these items, already filled with commands. The items must be in
/// the same folder; the others are ignored.
pub struct ShellMenu {
    menu: isize,
    context: *mut c_void,
    handler: *mut c_void,
    handler_is_v3: bool,
    folder: *mut c_void,
    pidls: Vec<*mut c_void>,
    directory: Vec<u8>,
    /// Number of the first command of this menu (those of `Entry::Command` start there).
    first: u32,
    /// Menu of a drive (`D:\`): filtered differently.
    drive: bool,
}

/// On a drive, Windows provides "Copy" and "Properties"; the program only has open and pin.
const OWN_DRIVE_VERBS: [&str; 7] = ["open", "opennew", "opennewwindow", "opennewtab", "explore", "pintohome", "rename"];

impl ShellMenu {
    pub fn new(paths: &[PathBuf]) -> Option<Self> {
        // A drive root has no parent folder: the shell looks for it in "This PC".
        let parent = paths.first()?.parent();
        let mut me = ShellMenu {
            menu: 0,
            context: std::ptr::null_mut(),
            handler: std::ptr::null_mut(),
            handler_is_v3: false,
            folder: std::ptr::null_mut(),
            pidls: Vec::new(),
            directory: Vec::new(),
            first: 1,
            drive: parent.is_none(),
        };
        unsafe {
            let mut children: Vec<*const c_void> = Vec::new();
            for path in paths.iter().filter(|p| p.parent() == parent) {
                let pidl = ILCreateFromPathW(path.as_os_str().encode_wide().chain([0]).collect::<Vec<u16>>().as_ptr());
                if pidl.is_null() {
                    continue;
                }
                me.pidls.push(pidl);
                if me.folder.is_null() {
                    let mut last = std::ptr::null();
                    if SHBindToParent(pidl, &IID_ISHELLFOLDER, &mut me.folder, &mut last) < 0 {
                        return None;
                    }
                    children.push(last);
                } else {
                    children.push(ILFindLastID(pidl));
                }
            }
            if me.folder.is_null() || children.is_empty() {
                return None;
            }
            // IShellFolder::GetUIObjectOf is method 10.
            let get_ui: unsafe extern "system" fn(*mut c_void, isize, u32, *const *const c_void, *const Guid, *mut u32, *mut *mut c_void) -> i32 =
                std::mem::transmute(method(me.folder, 10));
            let made = get_ui(me.folder, 0, children.len() as u32, children.as_ptr(), &IID_ICONTEXTMENU, std::ptr::null_mut(), &mut me.context);
            if made < 0 || me.context.is_null() {
                return None;
            }
        }
        me.finish(parent.unwrap_or(&paths[0]))
    }

    /// The Windows "New" menu for this folder (the one for the list background). It comes as a
    /// "New" submenu with its entries.
    pub fn new_menu(dir: &Path) -> Option<Self> {
        let mut me = ShellMenu {
            menu: 0,
            context: std::ptr::null_mut(),
            handler: std::ptr::null_mut(),
            handler_is_v3: false,
            folder: std::ptr::null_mut(),
            pidls: Vec::new(),
            directory: Vec::new(),
            first: NEW_FIRST,
            drive: false,
        };
        unsafe {
            let pidl = ILCreateFromPathW(dir.as_os_str().encode_wide().chain([0]).collect::<Vec<u16>>().as_ptr());
            if pidl.is_null() {
                return None;
            }
            me.pidls.push(pidl);
            const CLSCTX_INPROC_SERVER: u32 = 1;
            if CoCreateInstance(&CLSID_NEWMENU, std::ptr::null_mut(), CLSCTX_INPROC_SERVER, &IID_ICONTEXTMENU, &mut me.context) < 0 || me.context.is_null() {
                return None;
            }
            // IShellExtInit::Initialize (method 3) tells it in which folder the new item will be created.
            let query: unsafe extern "system" fn(*mut c_void, *const Guid, *mut *mut c_void) -> i32 = std::mem::transmute(method(me.context, 0));
            let mut init: *mut c_void = std::ptr::null_mut();
            if query(me.context, &IID_ISHELLEXTINIT, &mut init) < 0 || init.is_null() {
                return None;
            }
            let initialize: unsafe extern "system" fn(*mut c_void, *const c_void, *mut c_void, isize) -> i32 = std::mem::transmute(method(init, 3));
            let started = initialize(init, pidl, std::ptr::null_mut(), 0);
            release(init);
            if started < 0 {
                return None;
            }
        }
        me.finish(dir)
    }

    /// What all menus share: request the submenus, fill the menu and remember the folder.
    fn finish(mut self, parent: &Path) -> Option<Self> {
        unsafe {
            // IContextMenu3 and IContextMenu2 are requested too: without them submenus are not filled.
            let query: unsafe extern "system" fn(*mut c_void, *const Guid, *mut *mut c_void) -> i32 = std::mem::transmute(method(self.context, 0));
            self.handler_is_v3 = query(self.context, &IID_ICONTEXTMENU3, &mut self.handler) >= 0 && !self.handler.is_null();
            if !self.handler_is_v3 {
                self.handler = std::ptr::null_mut();
                if query(self.context, &IID_ICONTEXTMENU2, &mut self.handler) < 0 {
                    self.handler = std::ptr::null_mut();
                }
            }
            self.menu = CreatePopupMenu();
            // IContextMenu::QueryContextMenu is method 3: (menu, position, first id, last id, flags).
            let fill: unsafe extern "system" fn(*mut c_void, isize, u32, u32, u32, u32) -> i32 = std::mem::transmute(method(self.context, 3));
            const CMF_EXTENDEDVERBS: u32 = 0x100;
            let last = if self.first == 1 { NEW_FIRST - 1 } else { 0x7fff };
            if fill(self.context, self.menu, 0, self.first, last, if self.drive { 0 } else { CMF_EXTENDEDVERBS }) < 0 {
                return None;
            }
            self.directory = parent.as_os_str().to_string_lossy().into_owned().into_bytes();
            self.directory.push(0);
        }
        Some(self)
    }

    /// The internal name of the command ("open", "delete"…), if the shell gives it.
    unsafe fn verb(&self, id: u32) -> Option<String> {
        let get: unsafe extern "system" fn(*mut c_void, usize, u32, *mut u32, *mut u8, u32) -> i32 = unsafe { std::mem::transmute(method(self.context, 5)) };
        let mut buffer = [0u16; 128];
        const GCS_VERBW: u32 = 4;
        let ok = unsafe { get(self.context, (id - self.first) as usize, GCS_VERBW, std::ptr::null_mut(), buffer.as_mut_ptr().cast(), 128) };
        (ok >= 0).then(|| String::from_utf16_lossy(&buffer[..buffer.iter().position(|&c| c == 0).unwrap_or(0)]).to_lowercase())
    }

    /// The shell fills submenus when they open (WM_INITMENUPOPUP): it must be told before reading them.
    unsafe fn open_submenu(&self, submenu: isize, position: u32) {
        if self.handler.is_null() {
            return;
        }
        const WM_INITMENUPOPUP: u32 = 0x117;
        let lparam = (position & 0xffff) as isize; // the high word (0) says it is not the system menu
        unsafe {
            if self.handler_is_v3 {
                let mut result = 0isize;
                let call: unsafe extern "system" fn(*mut c_void, u32, usize, isize, *mut isize) -> i32 = std::mem::transmute(method(self.handler, 7));
                call(self.handler, WM_INITMENUPOPUP, submenu as usize, lparam, &mut result);
            } else {
                let call: unsafe extern "system" fn(*mut c_void, u32, usize, isize) -> i32 = std::mem::transmute(method(self.handler, 6));
                call(self.handler, WM_INITMENUPOPUP, submenu as usize, lparam);
            }
        }
    }

    unsafe fn read(&self, menu: isize, depth: u32) -> Vec<Entry> {
        const MIIM_STATE: u32 = 0x1;
        const MIIM_ID: u32 = 0x2;
        const MIIM_SUBMENU: u32 = 0x4;
        const MIIM_STRING: u32 = 0x40;
        const MIIM_FTYPE: u32 = 0x100;
        const MIIM_BITMAP: u32 = 0x80;
        const MFT_SEPARATOR: u32 = 0x800;
        const MFT_OWNERDRAW: u32 = 0x100;
        const MFS_GRAYED: u32 = 0x3;
        let mut out = Vec::new();
        for position in 0..unsafe { GetMenuItemCount(menu) }.max(0) as u32 {
            let mut info = MenuItemInfo {
                size: std::mem::size_of::<MenuItemInfo>() as u32,
                mask: MIIM_STATE | MIIM_ID | MIIM_SUBMENU | MIIM_STRING | MIIM_FTYPE | MIIM_BITMAP,
                kind: 0,
                state: 0,
                id: 0,
                submenu: 0,
                checked: 0,
                unchecked: 0,
                data: 0,
                text: std::ptr::null_mut(),
                chars: 0,
                bitmap: 0,
            };
            // With a null text it only returns the length; then it is requested with a buffer of that size.
            if unsafe { GetMenuItemInfoW(menu, position, 1, &mut info) } == 0 {
                continue;
            }
            if info.kind & MFT_SEPARATOR != 0 {
                out.push(Entry::Separator);
                continue;
            }
            // Commands drawn by the program that created them have no text to read.
            if info.kind & MFT_OWNERDRAW != 0 || info.chars == 0 {
                continue;
            }
            let mut text = vec![0u16; info.chars as usize + 1];
            info.text = text.as_mut_ptr();
            info.chars += 1;
            if unsafe { GetMenuItemInfoW(menu, position, 1, &mut info) } == 0 {
                continue;
            }
            let label = clean_label(&String::from_utf16_lossy(&text[..text.iter().position(|&c| c == 0).unwrap_or(0)]));
            let enabled = info.state & MFS_GRAYED == 0;
            if info.submenu != 0 {
                if depth < 3 {
                    unsafe { self.open_submenu(info.submenu, position) };
                    let items = unsafe { self.read(info.submenu, depth + 1) };
                    out.push(Entry::Submenu { label, items, enabled });
                }
            } else if unsafe { self.verb(info.id) }.is_some_and(|v| {
                let own: &[&str] = if self.drive { &OWN_DRIVE_VERBS } else { &OWN_VERBS };
                // "Open in Talis Files", which our installer adds to Windows, means nothing in here.
                own.contains(&v.as_str()) || v == crate::system::APP.to_lowercase()
            }) {
                // the program already offers it
            } else {
                out.push(Entry::Command { id: info.id, label, enabled, icon: unsafe { icon_of(info.bitmap) } });
            }
        }
        out
    }

    /// The Windows commands the program does not already have, ready to draw.
    pub fn entries(&self) -> Vec<Entry> {
        tidy(unsafe { self.read(self.menu, 0) })
    }

    /// Runs command `id` (that of `Entry::Command`). `hwnd` owns whatever the command shows.
    /// It may take a while (dialogs), so it must not be called during a repaint.
    pub fn invoke(&self, id: u32, hwnd: isize) {
        let info = InvokeInfo {
            size: std::mem::size_of::<InvokeInfo>() as u32,
            mask: 0,
            hwnd,
            // MAKEINTRESOURCE: the command number (counted from the first) is used as a pointer.
            verb: (id - self.first) as usize as *const u8,
            parameters: std::ptr::null(),
            directory: self.directory.as_ptr(),
            show: 1,
            hotkey: 0,
            icon: 0,
        };
        // IContextMenu::InvokeCommand is method 4.
        unsafe {
            let invoke: unsafe extern "system" fn(*mut c_void, *const InvokeInfo) -> i32 = std::mem::transmute(method(self.context, 4));
            invoke(self.context, &info);
        }
    }
}

impl Drop for ShellMenu {
    fn drop(&mut self) {
        unsafe {
            if self.menu != 0 {
                DestroyMenu(self.menu);
            }
            release(self.handler);
            release(self.context);
            release(self.folder);
            for pidl in &self.pidls {
                ILFree(*pidl);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cleans_labels() {
        assert_eq!(clean_label("&Copy\tCtrl+C"), "Copy");
        assert_eq!(clean_label("Things && more"), "Things & more");
        assert_eq!(clean_label("7-Zip"), "7-Zip");
    }

    #[test]
    fn tidies_separators_and_empties() {
        let cmd = |id| Entry::Command { id, label: id.to_string(), enabled: true, icon: None };
        let tidy_up = tidy(vec![
            Entry::Separator,
            cmd(1),
            Entry::Separator,
            Entry::Separator,
            Entry::Submenu { label: "empty".into(), items: vec![Entry::Separator], enabled: true },
            Entry::Separator,
            cmd(2),
            Entry::Separator,
        ]);
        assert_eq!(tidy_up, vec![cmd(1), Entry::Separator, cmd(2)]);
    }

    #[test]
    fn windows_offers_a_drive_menu() {
        #[link(name = "ole32")]
        unsafe extern "system" {
            fn OleInitialize(reserved: *mut c_void) -> i32;
        }
        unsafe { OleInitialize(std::ptr::null_mut()) };
        let entries = ShellMenu::new(&[PathBuf::from("C:\\")]).expect("the menu of C:").entries();
        println!("{entries:#?}");
        let labels = format!("{entries:?}");
        assert!(labels.contains("\"Propiedades\"") || labels.contains("\"Properties\""), "{labels}");
        assert!(!labels.contains(crate::system::APP), "{labels}");
    }

    #[test]
    fn windows_offers_the_new_menu_of_a_folder() {
        #[link(name = "ole32")]
        unsafe extern "system" {
            fn OleInitialize(reserved: *mut c_void) -> i32;
        }
        unsafe { OleInitialize(std::ptr::null_mut()) };
        let menu = ShellMenu::new_menu(&std::env::temp_dir()).expect("the shell New object");
        let entries = menu.entries();
        println!("{entries:#?}");
        // A submenu ("New") with at least Folder and Text document, and the numbers within its range.
        let Some(Entry::Submenu { items, .. }) = entries.iter().find(|e| matches!(e, Entry::Submenu { .. })) else { panic!("{entries:?}") };
        let commands: Vec<&Entry> = items.iter().filter(|e| matches!(e, Entry::Command { .. })).collect();
        assert!(commands.len() >= 2, "{items:?}");
        assert!(commands.iter().all(|e| matches!(e, Entry::Command { id, .. } if *id >= NEW_FIRST)));
    }

    #[test]
    fn the_shell_menu_offers_commands_for_a_file() {
        #[link(name = "ole32")]
        unsafe extern "system" {
            fn OleInitialize(reserved: *mut c_void) -> i32;
        }
        unsafe { OleInitialize(std::ptr::null_mut()) };
        let file = std::env::temp_dir().join(format!("talis-menu-{}.txt", std::process::id()));
        std::fs::write(&file, "x").unwrap();
        let menu = ShellMenu::new(&[file.clone()]);
        let entries = menu.as_ref().map(ShellMenu::entries).unwrap_or_default();
        let _ = std::fs::remove_file(&file);
        fn icons(items: &[Entry]) -> (usize, usize) {
            items.iter().fold((0, 0), |(with, all), e| match e {
                Entry::Command { icon, .. } => (with + usize::from(icon.is_some()), all + 1),
                Entry::Submenu { items, .. } => {
                    let (w, a) = icons(items);
                    (with + w, all + a)
                }
                Entry::Separator => (with, all),
            })
        }
        let (with, all) = icons(&entries);
        println!("commands with icon: {with} of {all}");
        // Something the program lacks (Send to, Share, Give access to…), and nothing of its own.
        assert!(!entries.is_empty());
        let labels = format!("{entries:?}");
        assert!(["Cortar", "Copiar", "Cut", "Copy"].iter().all(|own| !labels.contains(&format!("\"{own}\""))), "{labels}");
    }
}
