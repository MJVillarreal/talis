//! Las órdenes del menú contextual de Windows (7-Zip, Git, "Enviar a"…) para pintarlas en nuestro
//! menú. Se le pide a la shell que rellene un menú suyo, se lee y se ejecuta la orden elegida.

use std::{ffi::c_void, os::windows::ffi::OsStrExt as _, path::{Path, PathBuf}, sync::Arc};

use gpui::RenderImage;

#[repr(C)]
struct Guid(u32, u16, u16, [u8; 8]);
const IID_ISHELLFOLDER: Guid = Guid(0x0002_14e6, 0, 0, [0xc0, 0, 0, 0, 0, 0, 0, 0x46]);
const IID_ICONTEXTMENU: Guid = Guid(0x0002_14e4, 0, 0, [0xc0, 0, 0, 0, 0, 0, 0, 0x46]);
const IID_ICONTEXTMENU2: Guid = Guid(0x0002_14f4, 0, 0, [0xc0, 0, 0, 0, 0, 0, 0, 0x46]);
/// El menú "Nuevo" de Windows (Carpeta, Acceso directo, Documento de texto...): un objeto de la shell que
/// se inicia con la carpeta y rellena un menú.
const CLSID_NEWMENU: Guid = Guid(0xd969_a300, 0xe7ff, 0x11d0, [0xa9, 0x3b, 0x00, 0xa0, 0xc9, 0x0f, 0x27, 0x19]);
const IID_ISHELLEXTINIT: Guid = Guid(0x0002_14e8, 0, 0, [0xc0, 0, 0, 0, 0, 0, 0, 0x46]);

/// Primer número de orden del menú "Nuevo": otro rango que el del menú de un archivo, para que al
/// ejecutar una orden se sepa a cuál pertenece.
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

/// BITMAP de GDI: solo hace falta su tamaño y sus bits por píxel.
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

/// BITMAPINFO para pedir los píxeles como 32 bits, de arriba abajo.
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

/// El icono de una orden, ya como imagen que GPUI sabe pintar.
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

/// Convierte el HBITMAP que adjunta Windows a una orden del menú. Los valores pequeños (1 a 11, y -1)
/// no son imágenes sino marcas especiales ("dibújalo tú"), y esas no se leen.
pub(crate) unsafe fn icon_of(bitmap: isize) -> Option<Icon> {
    // Un identificador de GDI puede salir negativo y ser válido: solo -1 y 0..=11 son marcas.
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
            height: -height, // negativo: de arriba abajo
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
        // Windows da BGRA. Si ninguna transparencia vino rellena, el bitmap no tenía alfa: opaco.
        let has_alpha = pixels.chunks_exact(4).any(|p| p[3] != 0);
        for p in pixels.chunks_exact_mut(4) {
            p.swap(0, 2);
            if !has_alpha {
                p[3] = 255;
            }
        }
        let image = image::RgbaImage::from_raw(width as u32, height as u32, pixels)?;
        // Los bitmaps de menú con alfa vienen premultiplicados.
        Some(Icon(crate::extras::render(image, has_alpha)))
    }
}

/// Una orden del menú de Windows ya lista para pintar.
#[derive(Clone, Debug, PartialEq)]
pub enum Entry {
    Separator,
    Command { id: u32, label: String, enabled: bool, icon: Option<Icon> },
    Submenu { label: String, items: Vec<Entry>, enabled: bool },
}

/// Un puntero COM: sus métodos están en la tabla de funciones a la que apunta.
unsafe fn method(object: *mut c_void, index: usize) -> usize {
    unsafe { *(*object.cast::<*const usize>()).add(index) }
}

unsafe fn release(object: *mut c_void) {
    if !object.is_null() {
        let call: unsafe extern "system" fn(*mut c_void) -> u32 = unsafe { std::mem::transmute(method(object, 2)) };
        unsafe { call(object) };
    }
}

/// Órdenes que el programa ya ofrece con su propio menú: no se repiten.
const OWN_VERBS: [&str; 14] = [
    "open", "opennew", "opennewwindow", "opennewtab", "openas", "cut", "copy", "paste", "delete", "rename",
    "properties", "copyaspath", "pintohome", "explore",
];

/// Sin el `&` de acceso rápido ni el atajo tras el tabulador: "&Copiar\tCtrl+C" -> "Copiar".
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

/// Quita separadores al principio, al final y repetidos, y submenús que quedaron vacíos.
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

/// El menú de la shell para estos elementos, ya relleno de órdenes. Los elementos han de estar
/// en la misma carpeta; los demás se ignoran.
pub struct ShellMenu {
    menu: isize,
    context: *mut c_void,
    handler: *mut c_void,
    handler_is_v3: bool,
    folder: *mut c_void,
    pidls: Vec<*mut c_void>,
    directory: Vec<u8>,
    /// Número de la primera orden de este menú (las de `Entry::Command` van desde ahí).
    first: u32,
    /// Menú de una unidad (`D:\`): se filtra distinto.
    drive: bool,
}

/// En una unidad, "Copiar" y "Propiedades" los da Windows; el programa solo tiene las de abrir y fijar.
const OWN_DRIVE_VERBS: [&str; 7] = ["open", "opennew", "opennewwindow", "opennewtab", "explore", "pintohome", "rename"];

impl ShellMenu {
    pub fn new(paths: &[PathBuf]) -> Option<Self> {
        // La raíz de una unidad no tiene carpeta padre: la shell la busca en "Este equipo".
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
            // IShellFolder::GetUIObjectOf es el método 10.
            let get_ui: unsafe extern "system" fn(*mut c_void, isize, u32, *const *const c_void, *const Guid, *mut u32, *mut *mut c_void) -> i32 =
                std::mem::transmute(method(me.folder, 10));
            let made = get_ui(me.folder, 0, children.len() as u32, children.as_ptr(), &IID_ICONTEXTMENU, std::ptr::null_mut(), &mut me.context);
            if made < 0 || me.context.is_null() {
                return None;
            }
        }
        me.finish(parent.unwrap_or(&paths[0]))
    }

    /// El menú "Nuevo" de Windows para esta carpeta (el del hueco de la lista). Sale como un
    /// desplegable "Nuevo" con sus entradas.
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
            // IShellExtInit::Initialize (método 3) le dice en qué carpeta se va a crear lo nuevo.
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

    /// Lo que comparten todos los menús: pedir los submenús, rellenar el menú y recordar la carpeta.
    fn finish(mut self, parent: &Path) -> Option<Self> {
        unsafe {
            // Se piden también IContextMenu3 e IContextMenu2: sin ellos no se rellenan los submenús.
            let query: unsafe extern "system" fn(*mut c_void, *const Guid, *mut *mut c_void) -> i32 = std::mem::transmute(method(self.context, 0));
            self.handler_is_v3 = query(self.context, &IID_ICONTEXTMENU3, &mut self.handler) >= 0 && !self.handler.is_null();
            if !self.handler_is_v3 {
                self.handler = std::ptr::null_mut();
                if query(self.context, &IID_ICONTEXTMENU2, &mut self.handler) < 0 {
                    self.handler = std::ptr::null_mut();
                }
            }
            self.menu = CreatePopupMenu();
            // IContextMenu::QueryContextMenu es el método 3: (menú, posición, primer id, último id, opciones).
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

    /// El nombre interno de la orden ("open", "delete"…), si la shell lo da.
    unsafe fn verb(&self, id: u32) -> Option<String> {
        let get: unsafe extern "system" fn(*mut c_void, usize, u32, *mut u32, *mut u8, u32) -> i32 = unsafe { std::mem::transmute(method(self.context, 5)) };
        let mut buffer = [0u16; 128];
        const GCS_VERBW: u32 = 4;
        let ok = unsafe { get(self.context, (id - self.first) as usize, GCS_VERBW, std::ptr::null_mut(), buffer.as_mut_ptr().cast(), 128) };
        (ok >= 0).then(|| String::from_utf16_lossy(&buffer[..buffer.iter().position(|&c| c == 0).unwrap_or(0)]).to_lowercase())
    }

    /// La shell rellena los submenús al abrirse (WM_INITMENUPOPUP): hay que avisarle antes de leerlos.
    unsafe fn open_submenu(&self, submenu: isize, position: u32) {
        if self.handler.is_null() {
            return;
        }
        const WM_INITMENUPOPUP: u32 = 0x117;
        let lparam = (position & 0xffff) as isize; // la palabra alta (0) dice que no es el menú del sistema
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
            // Con el texto nulo solo devuelve su longitud; luego se pide con un búfer de ese tamaño.
            if unsafe { GetMenuItemInfoW(menu, position, 1, &mut info) } == 0 {
                continue;
            }
            if info.kind & MFT_SEPARATOR != 0 {
                out.push(Entry::Separator);
                continue;
            }
            // Las órdenes dibujadas por el programa que las creó no tienen texto que leer.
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
                own.contains(&v.as_str())
            }) {
                // ya la ofrece el programa
            } else {
                out.push(Entry::Command { id: info.id, label, enabled, icon: unsafe { icon_of(info.bitmap) } });
            }
        }
        out
    }

    /// Las órdenes de Windows que el programa no tiene ya, listas para pintar.
    pub fn entries(&self) -> Vec<Entry> {
        tidy(unsafe { self.read(self.menu, 0) })
    }

    /// Ejecuta la orden `id` (la de `Entry::Command`). `hwnd` es la ventana propietaria de lo que
    /// la orden muestre. Puede tardar (diálogos), así que no debe llamarse dentro de un repintado.
    pub fn invoke(&self, id: u32, hwnd: isize) {
        let info = InvokeInfo {
            size: std::mem::size_of::<InvokeInfo>() as u32,
            mask: 0,
            hwnd,
            // MAKEINTRESOURCE: el número de la orden (contado desde la primera) hace de puntero.
            verb: (id - self.first) as usize as *const u8,
            parameters: std::ptr::null(),
            directory: self.directory.as_ptr(),
            show: 1,
            hotkey: 0,
            icon: 0,
        };
        // IContextMenu::InvokeCommand es el método 4.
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
    fn limpia_etiquetas() {
        assert_eq!(clean_label("&Copiar\tCtrl+C"), "Copiar");
        assert_eq!(clean_label("Cosas && más"), "Cosas & más");
        assert_eq!(clean_label("7-Zip"), "7-Zip");
    }

    #[test]
    fn ordena_separadores_y_vacios() {
        let cmd = |id| Entry::Command { id, label: id.to_string(), enabled: true, icon: None };
        let tidy_up = tidy(vec![
            Entry::Separator,
            cmd(1),
            Entry::Separator,
            Entry::Separator,
            Entry::Submenu { label: "vacío".into(), items: vec![Entry::Separator], enabled: true },
            Entry::Separator,
            cmd(2),
            Entry::Separator,
        ]);
        assert_eq!(tidy_up, vec![cmd(1), Entry::Separator, cmd(2)]);
    }

    #[test]
    fn windows_ofrece_el_menu_de_una_unidad() {
        #[link(name = "ole32")]
        unsafe extern "system" {
            fn OleInitialize(reserved: *mut c_void) -> i32;
        }
        unsafe { OleInitialize(std::ptr::null_mut()) };
        let entries = ShellMenu::new(&[PathBuf::from("C:\\")]).expect("el menú de C:").entries();
        println!("{entries:#?}");
        let labels = format!("{entries:?}");
        assert!(labels.contains("\"Propiedades\"") || labels.contains("\"Properties\""), "{labels}");
    }

    #[test]
    fn windows_ofrece_el_menu_nuevo_de_una_carpeta() {
        #[link(name = "ole32")]
        unsafe extern "system" {
            fn OleInitialize(reserved: *mut c_void) -> i32;
        }
        unsafe { OleInitialize(std::ptr::null_mut()) };
        let menu = ShellMenu::new_menu(&std::env::temp_dir()).expect("el objeto Nuevo de la shell");
        let entries = menu.entries();
        println!("{entries:#?}");
        // Un desplegable ("Nuevo") con, al menos, Carpeta y Documento de texto, y los números dentro de su rango.
        let Some(Entry::Submenu { items, .. }) = entries.iter().find(|e| matches!(e, Entry::Submenu { .. })) else { panic!("{entries:?}") };
        let commands: Vec<&Entry> = items.iter().filter(|e| matches!(e, Entry::Command { .. })).collect();
        assert!(commands.len() >= 2, "{items:?}");
        assert!(commands.iter().all(|e| matches!(e, Entry::Command { id, .. } if *id >= NEW_FIRST)));
    }

    #[test]
    fn el_menu_de_la_shell_ofrece_ordenes_para_un_archivo() {
        #[link(name = "ole32")]
        unsafe extern "system" {
            fn OleInitialize(reserved: *mut c_void) -> i32;
        }
        unsafe { OleInitialize(std::ptr::null_mut()) };
        let file = std::env::temp_dir().join(format!("explorador-menu-{}.txt", std::process::id()));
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
        println!("órdenes con icono: {with} de {all}");
        // Algo que el programa no tiene (Enviar a, Compartir, Conceder acceso…), y nada de lo propio.
        assert!(!entries.is_empty());
        let labels = format!("{entries:?}");
        assert!(!labels.contains("\"Cortar\"") && !labels.contains("\"Copiar\""), "{labels}");
    }
}
