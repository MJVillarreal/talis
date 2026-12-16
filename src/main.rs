#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod cloud;
mod config;
mod extras;
mod git;
mod index;
mod launcher;
mod ops;
mod player;
mod recent;
mod recycle;
mod setup;
mod shellmenu;
mod system;
mod tags;
mod theme;
mod update;
mod ui;
mod zips;

use std::{
    collections::{HashMap, HashSet},
    os::windows::process::CommandExt,
    fs,
    path::{Path, PathBuf},
    sync::{Arc, Mutex, atomic::Ordering::Relaxed, mpsc},
    time::{Duration, Instant, SystemTime},
};

use extras::Wake;
use gpui::{Modifiers, RenderImage};
use theme::{Icon, Lucide};

struct Entry {
    path: PathBuf,
    name: String,
    is_dir: bool,
    hidden: bool,
    size: u64,
    /// Si está en OneDrive: solo en la nube o también aquí.
    cloud: Option<cloud::State>,
    modified: Option<SystemTime>,
}

impl Entry {
    fn kind(&self) -> String {
        if self.is_dir {
            return "Carpeta".into();
        }
        match self.path.extension() {
            Some(e) if e.eq_ignore_ascii_case("lnk") => "Acceso directo".into(),
            Some(e) if e.eq_ignore_ascii_case("exe") => "Aplicación".into(),
            Some(e) => format!("Archivo {}", e.to_string_lossy().to_uppercase()),
            None => "Archivo".into(),
        }
    }

    fn icon(&self) -> Icon {
        if self.is_dir {
            return Icon::Folder;
        }
        let ext = self.path.extension().unwrap_or_default();
        let (r, g, b): (u8, u8, u8) = match ext.to_string_lossy().to_lowercase().as_str() {
            "png" | "jpg" | "jpeg" | "gif" | "bmp" | "webp" | "svg" => (46, 160, 110),
            "mp3" | "wav" | "flac" | "ogg" => (222, 100, 50),
            "mp4" | "mkv" | "avi" | "mov" => (140, 90, 210),
            "zip" | "rar" | "7z" | "tar" | "gz" => (190, 140, 30),
            "exe" | "msi" | "bat" => (60, 130, 215),
            "pdf" => (210, 60, 60),
            _ => (150, 150, 155),
        };
        Icon::File(u32::from_be_bytes([0, r, g, b]))
    }
}

impl From<fs::DirEntry> for Entry {
    fn from(e: fs::DirEntry) -> Self {
        use std::os::windows::fs::MetadataExt;
        let path = e.path();
        let meta = e.metadata().ok();
        Entry {
            name: e.file_name().to_string_lossy().into_owned(),
            // Consultar el disco solo en enlaces: el listado ya dice si es carpeta.
            is_dir: match &meta {
                Some(m) if !m.file_type().is_symlink() => m.is_dir(),
                _ => path.is_dir(),
            },
            hidden: meta.as_ref().is_some_and(|m| m.file_attributes() & 0x2 != 0),
            size: meta.as_ref().map_or(0, |m| m.len()),
            cloud: meta.as_ref().and_then(|m| cloud::state(&path, m.file_attributes(), m.is_dir())),
            modified: meta.and_then(|m| m.modified().ok()),
            path,
        }
    }
}

// Se llama desde otro hilo: una carpeta de red lenta no congela la ventana.
fn read_entries(dir: &Path) -> std::io::Result<Vec<Entry>> {
    Ok(fs::read_dir(dir)?.filter_map(Result::ok).map(Entry::from).collect())
}

/// Qué pestaña sigue siendo la actual al pasar la de `from` a `to`.
fn moved_index(current: usize, from: usize, to: usize) -> usize {
    if current == from {
        to
    } else if from < current && current <= to {
        current - 1
    } else if to <= current && current < from {
        current + 1
    } else {
        current
    }
}

#[derive(Clone, Copy, PartialEq)]
enum Group {
    None,
    Kind,
    Date,
    Size,
}

impl Group {
    const ALL: [(Group, &str); 4] = [(Group::None, "Nada"), (Group::Kind, "Tipo"), (Group::Date, "Fecha"), (Group::Size, "Tamaño")];

    /// El grupo de `e`: su orden entre los grupos y su título.
    fn of(self, e: &Entry, today: jiff::civil::Date) -> (u8, String) {
        let fixed = |rank: u8, name: &str| (rank, name.to_owned());
        match self {
            Group::None => fixed(0, ""),
            Group::Kind => (u8::from(!e.is_dir), e.kind()),
            Group::Size if e.is_dir => fixed(0, "Carpetas"),
            Group::Size => match e.size {
                s if s >= 1 << 30 => fixed(1, "Más de 1 GB"),
                s if s >= 100 << 20 => fixed(2, "De 100 MB a 1 GB"),
                s if s >= 1 << 20 => fixed(3, "De 1 a 100 MB"),
                _ => fixed(4, "Menos de 1 MB"),
            },
            Group::Date => {
                match e.modified.and_then(local_date) {
                    Some(day) => date_group(day, today),
                    None => fixed(6, "Sin fecha"),
                }
            }
        }
    }
}

fn date_group(day: jiff::civil::Date, today: jiff::civil::Date) -> (u8, String) {
    let week = today.checked_sub(jiff::Span::new().days(6)).unwrap_or(today);
    let (rank, name) = if day >= today {
        (0, "Hoy")
    } else if today.yesterday().ok() == Some(day) {
        (1, "Ayer")
    } else if day >= week {
        (2, "Últimos 7 días")
    } else if (day.year(), day.month()) == (today.year(), today.month()) {
        (3, "Este mes")
    } else if day.year() == today.year() {
        (4, "Este año")
    } else {
        (5, "Antes")
    };
    (rank, name.to_owned())
}

/// `needle` (ya en minúsculas) está en `name`, sin distinguir mayúsculas. Se llama por cada elemento en
/// cada fotograma: lo normal (ASCII, o nada escrito) no reserva memoria.
fn name_matches(name: &str, needle: &str) -> bool {
    if needle.is_empty() {
        return true;
    }
    if name.is_ascii() && needle.is_ascii() {
        return name.as_bytes().windows(needle.len()).any(|w| w.eq_ignore_ascii_case(needle.as_bytes()));
    }
    name.to_lowercase().contains(needle)
}

fn format_size(bytes: u64) -> String {
    let units = ["B", "KB", "MB", "GB", "TB"];
    let (mut n, mut i) = (bytes as f64, 0);
    while n >= 1024.0 && i < units.len() - 1 {
        n /= 1024.0;
        i += 1;
    }
    if i == 0 {
        format!("{bytes} B")
    } else {
        format!("{n:.1} {}", units[i])
    }
}

/// El día, en la hora de este equipo.
fn local_date(time: SystemTime) -> Option<jiff::civil::Date> {
    jiff::Timestamp::try_from(time).ok().map(|t| t.to_zoned_datetime(jiff::tz::TimeZone::system()).datetime().date())
}

fn format_date(time: Option<SystemTime>) -> String {
    let local = |t: SystemTime| jiff::Timestamp::try_from(t).ok().map(|t| t.to_zoned_datetime(jiff::tz::TimeZone::system()).datetime());
    match (time.and_then(local), local(SystemTime::now())) {
        (Some(then), Some(now)) => date_label(then, now.date()),
        _ => String::new(),
    }
}

/// "Hoy, 23:15", "Ayer, 09:02", "5 dic, 23:09" y, de otros años, "5 dic 2025".
fn date_label(then: jiff::civil::DateTime, today: jiff::civil::Date) -> String {
    const MONTHS: [&str; 12] = ["ene", "feb", "mar", "abr", "may", "jun", "jul", "ago", "sep", "oct", "nov", "dic"];
    let (date, time) = (then.date(), format!("{:02}:{:02}", then.hour(), then.minute()));
    let month = MONTHS[date.month() as usize - 1];
    if date == today {
        format!("Hoy, {time}")
    } else if today.yesterday().ok() == Some(date) {
        format!("Ayer, {time}")
    } else if date.year() == today.year() {
        format!("{} {month}, {time}", date.day())
    } else {
        format!("{} {month} {}", date.day(), date.year())
    }
}

fn title(path: &Path) -> String {
    path.file_name()
        .unwrap_or(path.as_os_str())
        .to_string_lossy()
        .into_owned()
}

#[derive(Clone, Copy, PartialEq)]
enum Sort {
    Name,
    Date,
    Kind,
    Size,
}

struct Tab {
    history: Vec<PathBuf>,
    pos: usize,
}

impl Tab {
    fn path(&self) -> &Path {
        &self.history[self.pos]
    }
}

#[derive(Clone)]
enum Dialog {
    Rename(PathBuf, String),
    NewFolder(String),
    Delete(Vec<PathBuf>),
    /// Borrar para siempre lo que está en la papelera.
    Purge(Vec<PathBuf>),
    Message(String),
    /// Origen, destino, si se mueve y cuántos nombres ya existen.
    Conflict(Vec<PathBuf>, PathBuf, bool, usize),
    /// El tamaño de las carpetas se calcula en otro hilo.
    Properties(PathBuf, Arc<ops::Progress>),
    BulkRename(Vec<PathBuf>, String),
}

#[derive(Clone, Copy, PartialEq)]
enum Policy {
    Replace,
    Skip,
    KeepBoth,
}

/// Un PDF a la vista: sus páginas se dibujan según se necesitan, y las que quedan lejos se sueltan.
struct DocView {
    doc: extras::Document,
    /// La imagen de cada página, si está cargada.
    pages: Vec<Option<Arc<RenderImage>>>,
    scroll: gpui::ScrollHandle,
    /// Páginas ya pedidas al hilo que las dibuja (en orden de urgencia).
    requested: Vec<usize>,
    /// Las páginas que se mantienen cargadas (primera, última): lo que llega fuera de ahí se tira.
    keep: (usize, usize),
}

/// Un texto a la vista: sus líneas, y el lector que trae más cuando te acercas al final de lo cargado.
struct TextView {
    text: String,
    /// Inicio y largo de cada línea dentro de `text`.
    lines: Vec<(u32, u32)>,
    /// Cuál es la más larga (para el ancho del desplazamiento horizontal).
    longest: usize,
    loader: Option<extras::TextLoader>,
    /// Ya se pidió el siguiente tramo y aún no llegó.
    requested: bool,
    /// No hay más que leer (fin del archivo o tope de memoria).
    done: bool,
    scroll: gpui::UniformListScrollHandle,
}

/// Lo máximo que se carga de un archivo de texto; más allá, la vista es parcial.
const TEXT_CAP: usize = 48 << 20;

impl TextView {
    fn new(first: String, loader: Option<extras::TextLoader>) -> TextView {
        let mut view = TextView {
            text: String::new(),
            lines: Vec::new(),
            longest: 0,
            done: loader.is_none(),
            loader,
            requested: false,
            scroll: gpui::UniformListScrollHandle::new(),
        };
        view.append(&first);
        view
    }

    /// Añade un tramo: se guardan los inicios de sus líneas (sin el salto de línea).
    fn append(&mut self, chunk: &str) {
        let base = self.text.len();
        self.text.push_str(chunk);
        let mut start = 0;
        let push = |view: &mut TextView, from: usize, to: usize| {
            let line = &chunk[from..to];
            let line = line.strip_suffix('\r').unwrap_or(line);
            if line.len() > view.lines.get(view.longest).map_or(0, |l| l.1 as usize) {
                view.longest = view.lines.len();
            }
            view.lines.push(((base + from) as u32, line.len() as u32));
        };
        for (i, byte) in chunk.bytes().enumerate() {
            if byte == b'\n' {
                push(self, start, i);
                start = i + 1;
            }
        }
        if start < chunk.len() {
            push(self, start, chunk.len());
        }
    }

    fn line(&self, i: usize) -> &str {
        let (start, len) = self.lines[i];
        &self.text[start as usize..start as usize + len as usize]
    }
}

/// Un libro de cálculo a la vista: la hoja elegida y las que ya se leyeron.
struct SheetView {
    book: extras::Workbook,
    names: Option<Vec<String>>,
    current: usize,
    sheets: std::collections::HashMap<usize, Arc<extras::Sheet>>,
    /// La hoja pedida y aún no recibida.
    requested: Option<usize>,
    scroll: gpui::UniformListScrollHandle,
}

enum Shown {
    Loading,
    Sheet(SheetView),
    Pages(Vec<Arc<RenderImage>>),
    Document(DocView),
    Text(TextView),
    /// Imagen animada.
    Frames(Arc<RenderImage>),
    /// El reproductor se crea al dibujar, cuando ya se sabe dónde va.
    Media(PathBuf, Option<player::Player>),
    Nothing(&'static str),
}

struct Quick {
    /// Para animar la entrada y la salida.
    opened: Instant,
    closing: Option<Instant>,
    path: PathBuf,
    result: mpsc::Receiver<extras::Preview>,
    shown: Shown,
    /// La animación completa de un GIF o WebP, que llega después de su primer fotograma.
    later: Option<mpsc::Receiver<Arc<RenderImage>>>,
}

/// Resultado de un trabajo en otro hilo.
#[derive(Default)]
struct Done {
    errors: Vec<String>,
    /// Pares (ruta actual, ruta anterior) que Ctrl+Z puede devolver.
    moved: Vec<(PathBuf, PathBuf)>,
    /// Lo que Ctrl+Z devolvió a su sitio (de, a): sus etiquetas vuelven con ello.
    retag: Vec<(PathBuf, PathBuf)>,
    /// Extraídos de un ZIP, para dejar en el portapapeles o para abrir.
    clipboard: Vec<PathBuf>,
    open: Vec<PathBuf>,
}

/// Lo que pide la interfaz.
#[derive(Clone)]
enum Action {
    /// Descargar e instalar la versión nueva, y reabrir.
    Update,
    /// Ver todo lo que lleva la etiqueta de este color.
    ShowTag(usize),
    /// Ver los archivos abiertos hace poco.
    ShowRecent,
    /// Mostrar u ocultar "Recientes" en el panel lateral.
    PinRecent(bool),
    /// Comprimir en un formato que no es ZIP (su extensión).
    CompressAs(&'static str),
    /// Cambiar de sitio una pestaña (de, a).
    MoveTab(usize, usize),
    /// Sacar una pestaña a una ventana nueva.
    DetachTab(usize),
    GroupBy(Group),
    /// Poner (o quitar) la etiqueta a lo seleccionado.
    Tag(Option<usize>),
    /// Las imágenes seleccionadas, a esta extensión.
    Convert(&'static str),
    Go(PathBuf),
    Activate(PathBuf),
    Back,
    Forward,
    Up,
    Reload,
    NewTab,
    CloseTab(usize),
    SwitchTab(usize),
    Open,
    Cut,
    Copy,
    Paste,
    Rename,
    Delete,
    NewFolder,
    SortBy(Sort),
    SelectAll,
    EditAddress,
    Click(usize, Modifiers),
    Context(usize),
    Step(isize, Modifiers),
    Undo,
    OpenInTab(PathBuf),
    OpenWith,
    CopyPath,
    Properties,
    FolderProperties,
    ToggleGrid,
    ToggleHidden,
    DeepSearch,
    Type(String),
    Preview,
    Compress,
    /// Ejecuta una orden del menú de Windows (la de ese número).
    ShellInvoke(u32),
    /// Lanza un comando propio (el `id` de config.toml) con lo seleccionado.
    RunCommand(String),
    OpenSettings,
    /// Buscar en todo el equipo (con el índice) y poner el cursor en la caja de búsqueda.
    SearchEverywhere,
    /// Cambia entre buscar solo aquí o en todo el equipo.
    ToggleSearchScope,
    OpenInWindow(PathBuf),
    ExtractHere,
    Pin(PathBuf),
    Unpin(PathBuf),
    /// Mueve el primero a la posición del segundo.
    MoveFavorite(PathBuf, PathBuf),
    ResetFavorites,
    /// Abre o cierra la vista dividida (dos paneles, cada uno con su carpeta, selección y pestañas).
    ToggleSplit,
    /// Devolver lo seleccionado de la papelera a su sitio.
    Restore,
    EmptyTrash,
}

/// El estado propio de un panel de la vista dividida. El del panel activo vive en los campos de `App`;
/// el del otro, aquí. Al pasar de uno a otro se intercambian (`App::swap_pane`).
struct Pane {
    tabs: Vec<Tab>,
    current: usize,
    entries: Vec<Entry>,
    selected: HashSet<PathBuf>,
    anchor: usize,
    cursor: usize,
    scroll_to: Option<usize>,
    editing_address: bool,
    changed: Instant,
    sort: (Sort, bool),
    deep: Option<extras::Search>,
    watch: Option<extras::Watch>,
    reloaded: Instant,
    waiting: bool,
    typed: (String, Instant),
    loading: Option<mpsc::Receiver<std::io::Result<Vec<Entry>>>>,
    fresh: bool,
    error: Option<String>,
    /// Ancho en el que se dibuja su lista (decide qué columnas caben).
    view_width: f32,
}

impl Pane {
    /// Un panel recién abierto en `dir` (se lista al activarse por primera vez).
    fn at(dir: PathBuf, sort: (Sort, bool)) -> Pane {
        Pane {
            tabs: vec![Tab { history: vec![dir], pos: 0 }],
            current: 0,
            entries: Vec::new(),
            selected: HashSet::new(),
            anchor: 0,
            cursor: 0,
            scroll_to: Some(0),
            editing_address: false,
            changed: Instant::now(),
            sort,
            deep: None,
            watch: None,
            reloaded: Instant::now(),
            waiting: false,
            typed: (String::new(), Instant::now()),
            loading: None,
            fresh: true,
            error: None,
            view_width: 800.0,
        }
    }
}

struct App {
    /// El otro panel de la vista dividida, si está abierta, y cuál es el que está en los campos de `App`.
    other: Option<Pane>,
    active: usize,
    /// Ancho en el que se dibuja la lista del panel activo.
    view_width: f32,
    tabs: Vec<Tab>,
    current: usize,
    entries: Vec<Entry>,
    selected: HashSet<PathBuf>,
    anchor: usize,
    cursor: usize,
    scroll_to: Option<usize>,
    editing_address: bool,
    /// Cuándo cambió la carpeta a la vista, para animar su entrada.
    changed: Instant,
    /// Cuándo se pulsó actualizar, para girar su icono.
    spin: Option<Instant>,
    /// Discos de "Este equipo", rellenados desde el hilo que lista.
    volumes: Arc<std::sync::Mutex<Vec<Volume>>>,
    /// Lo que hay en la papelera, para restaurarlo o borrarlo.
    trash: Arc<std::sync::Mutex<recycle::Items>>,
    focus_address: bool,
    search: String,
    /// Los campos de texto se ponen al día al dibujar.
    address_stale: bool,
    clear_search: bool,
    error: Option<String>,
    sort: (Sort, bool),
    show_hidden: bool,
    places: Vec<(Icon, String, PathBuf)>,
    /// Carpetas fijadas en Favoritos, en su orden.
    favorites: Vec<PathBuf>,
    /// Último reordenamiento: cuándo y el orden anterior, para deslizar las filas.
    reordered: Option<(Instant, Vec<PathBuf>)>,
    /// Otra apertura pidió que esta ventana pase al frente.
    front: bool,
    /// Configuración del usuario (`config.toml`); se recarga sola al cambiar el archivo.
    config: config::Config,
    config_stamp: Option<SystemTime>,
    config_watch: Option<extras::Watch>,
    /// La configuración cambió y la interfaz debe aplicarla (tema, animaciones...).
    config_applied: bool,
    /// Las órdenes de Windows para lo que está seleccionado con el botón derecho, y el objeto de la
    /// shell que las ejecuta (ha de seguir vivo hasta elegir una).
    shell: Option<shellmenu::ShellMenu>,
    shell_items: Vec<shellmenu::Entry>,
    /// Selección para la que se calcularon `shell` y `shell_items`.
    shell_for: Vec<PathBuf>,
    /// Orden elegida: se ejecuta en el siguiente repintado, fuera de cualquier préstamo interno.
    shell_invoke: Option<u32>,
    /// El menú "Nuevo" de Windows para la carpeta que se ve, y sus entradas (para el menú del hueco).
    shell_new: Option<shellmenu::ShellMenu>,
    shell_new_items: Vec<shellmenu::Entry>,
    shell_new_for: Option<PathBuf>,
    job: Option<(mpsc::Receiver<Done>, Arc<ops::Progress>)>,
    undo: Vec<Vec<(PathBuf, PathBuf)>>,
    grid: bool,
    grid_cols: usize,
    thumbs: extras::Thumbs,
    deep: Option<extras::Search>,
    /// Índice de nombres de todo el equipo (si está activado en la configuración).
    tags: tags::Tags,
    index: Option<index::Index>,
    update: Arc<Mutex<update::State>>,
    group: Group,
    hide_recent: bool,
    /// Ventana con una sola pestaña sacada de otra: no guarda su estado.
    solo: bool,
    /// Estado de Git de cada carpeta abierta (lo llenan otros hilos).
    git: Arc<Mutex<HashMap<PathBuf, Arc<HashMap<String, git::State>>>>>,
    /// Se buscó mientras el índice se construía: hay que repetir la búsqueda cuando esté.
    index_pending: bool,
    /// La caja de búsqueda busca en todo el equipo en vez de en esta carpeta.
    search_everywhere: bool,
    focus_search: bool,
    /// Cuándo empezó la búsqueda en marcha (para girar el icono de la caja).
    search_since: Option<Instant>,
    watch: Option<extras::Watch>,
    reloaded: Instant,
    /// Ya hay un aviso programado para refrescar más tarde.
    waiting: bool,
    typed: (String, Instant),
    wake: Wake,
    /// Listado de la carpeta que llega desde otro hilo.
    loading: Option<mpsc::Receiver<std::io::Result<Vec<Entry>>>>,
    /// La próxima lista es de una carpeta recién abierta: arriba y con animación.
    fresh: bool,
    quick: Option<Quick>,
    icon_size: f32,
    /// Carpeta sobre la que se está esperando al arrastrar.
    spring: Option<(PathBuf, Instant)>,
    dialog: Option<Dialog>,
    /// Diálogo ya resuelto que se está cerrando.
    fading: Option<(Dialog, Instant)>,
    dialog_opened: Option<Instant>,
    /// Lo que se está yendo de la lista antes de ir a la papelera.
    leaving: Option<(Vec<PathBuf>, Instant)>,
    /// Lo que sale se está restaurando (se va hacia la izquierda) en vez de eliminando.
    restoring: bool,
    /// Texturas que ya no se usan.
    garbage: Vec<Arc<RenderImage>>,
    copy_text: Option<String>,
    quit: bool,
}

/// Segundos que tarda en salir lo eliminado y en cerrarse su hueco.
const SLIDE: f32 = 0.22;
const COLLAPSE: f32 = 0.18;

/// Ubicación virtual con todos los discos. No es una carpeta real.
const THIS_PC: &str = "Este equipo";

/// Marca de tiempo del archivo de configuración, para saber si cambió.
fn config_stamp() -> Option<SystemTime> {
    fs::metadata(config::file()).and_then(|m| m.modified()).ok()
}

fn is_this_pc(path: &Path) -> bool {
    path == Path::new(THIS_PC)
}

/// La pantalla de Configuración: otra ubicación virtual, sin carpeta detrás.
const SETTINGS: &str = "Configuración";

fn is_settings(path: &Path) -> bool {
    path == Path::new(SETTINGS)
}

/// La papelera de reciclaje, también virtual.
const TRASH: &str = "Papelera";

fn is_trash(path: &Path) -> bool {
    path == Path::new(TRASH)
}

/// La papelera o algo que está dentro de ella: ahí no se copia, mueve ni crea nada.
fn in_trash(path: &Path) -> bool {
    is_trash(path) || path.components().any(|c| c.as_os_str().eq_ignore_ascii_case("$Recycle.Bin"))
}

/// Ubicaciones que no son carpetas de verdad.
fn is_virtual(path: &Path) -> bool {
    is_this_pc(path) || is_settings(path) || is_trash(path)
}

#[derive(Clone)]
struct Volume {
    root: PathBuf,
    name: String,
    total: u64,
    free: u64,
}

/// Discos con su espacio. Puede tardar en unidades de red desconectadas: llamar desde otro hilo.
fn volumes() -> Vec<Volume> {
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn GetLogicalDrives() -> u32;
        fn GetDriveTypeW(root: *const u16) -> u32;
        fn GetVolumeInformationW(root: *const u16, name: *mut u16, len: u32, a: *mut u32, b: *mut u32, c: *mut u32, fs: *mut u16, fs_len: u32) -> i32;
        fn GetDiskFreeSpaceExW(root: *const u16, avail: *mut u64, total: *mut u64, free: *mut u64) -> i32;
    }
    let mask = unsafe { GetLogicalDrives() };
    let mut list = Vec::new();
    for letter in ('A'..='Z').enumerate().filter(|(i, _)| mask >> i & 1 == 1).map(|(_, l)| l) {
        let root = PathBuf::from(format!("{letter}:\\"));
        let wide: Vec<u16> = format!("{letter}:\\").encode_utf16().chain([0]).collect();
        let mut label = [0u16; 261];
        let named = unsafe {
            GetVolumeInformationW(wide.as_ptr(), label.as_mut_ptr(), 261, std::ptr::null_mut(), std::ptr::null_mut(), std::ptr::null_mut(), std::ptr::null_mut(), 0)
        } != 0;
        let label = String::from_utf16_lossy(&label[..label.iter().position(|&c| c == 0).unwrap_or(0)]);
        let kind = unsafe { GetDriveTypeW(wide.as_ptr()) };
        let label = match (named && !label.is_empty(), kind) {
            (true, _) => label,
            (_, 2) => "Unidad extraíble".to_owned(),
            (_, 4) => "Unidad de red".to_owned(),
            (_, 5) => "Unidad de CD".to_owned(),
            _ => "Disco local".to_owned(),
        };
        let (mut avail, mut total, mut free) = (0u64, 0u64, 0u64);
        // Sin medio (lector vacío) falla y se queda en 0.
        unsafe { GetDiskFreeSpaceExW(wide.as_ptr(), &mut avail, &mut total, &mut free) };
        list.push(Volume { root, name: format!("{label} ({letter}:)"), total, free: avail });
    }
    list
}

/// Carpetas del usuario que aparecen en Favoritos de serie: símbolo, nombre y subcarpeta de inicio.
const KNOWN: [(Lucide, &str, &str); 7] = [
    (Lucide::House, "Inicio", ""),
    (Lucide::Monitor, "Escritorio", "Desktop"),
    (Lucide::Download, "Descargas", "Downloads"),
    (Lucide::FileText, "Documentos", "Documents"),
    (Lucide::Image, "Imágenes", "Pictures"),
    (Lucide::Music, "Música", "Music"),
    (Lucide::Video, "Vídeos", "Videos"),
];

fn known_path(folder: &str) -> Option<PathBuf> {
    let home = std::env::home_dir()?;
    Some(if folder.is_empty() { home } else { home.join(folder) })
}

fn default_favorites() -> Vec<PathBuf> {
    KNOWN.iter().filter_map(|k| known_path(k.2)).filter(|p| p.is_dir()).collect()
}

/// Icono y nombre de un favorito: los de serie tienen los suyos, el resto es una carpeta.
fn favorite(path: &Path) -> (Icon, String) {
    match KNOWN.iter().find(|k| known_path(k.2).as_deref() == Some(path)) {
        Some(k) => (Icon::Symbol(k.0), k.1.to_owned()),
        None => (Icon::Folder, title(path)),
    }
}

fn places(favorites: &[PathBuf]) -> Vec<(Icon, String, PathBuf)> {
    // Primero los favoritos (su posición en la lista es la misma que en `favorites`) y luego las unidades.
    let mut list: Vec<_> = favorites
        .iter()
        .map(|path| {
            let (icon, label) = favorite(path);
            (icon, label, path.clone())
        })
        .collect();
    list.push((Icon::Symbol(Lucide::Computer), THIS_PC.to_owned(), PathBuf::from(THIS_PC)));
    for letter in 'A'..='Z' {
        let drive = PathBuf::from(format!("{letter}:\\"));
        if drive.exists() {
            list.push((Icon::Drive, format!("Disco local ({letter}:)"), drive));
        }
    }
    list.push((Icon::Symbol(Lucide::Trash2), TRASH.to_owned(), PathBuf::from(TRASH)));
    list
}

fn clock(seconds: f64) -> String {
    let total = seconds.max(0.0) as u64;
    let (hours, minutes, seconds) = (total / 3600, total / 60 % 60, total % 60);
    if hours > 0 {
        format!("{hours}:{minutes:02}:{seconds:02}")
    } else {
        format!("{minutes}:{seconds:02}")
    }
}

impl App {
    fn new(wake: Wake) -> Self {
        let start = std::env::home_dir().unwrap_or_else(|| PathBuf::from("."));
        let (config, config_error) = config::Config::load(&config::file());
        let mut app = Self {
            tabs: vec![Tab { history: vec![start], pos: 0 }],
            current: 0,
            entries: Vec::new(),
            selected: HashSet::new(),
            anchor: 0,
            cursor: 0,
            scroll_to: None,
            editing_address: false,
            changed: Instant::now(),
            spin: None,
            volumes: Arc::default(),
            trash: Arc::default(),
            focus_address: false,
            search: String::new(),
            address_stale: true,
            clear_search: false,
            error: None,
            sort: (Sort::Name, true),
            show_hidden: config.general.show_hidden,
            places: places(&default_favorites()),
            favorites: default_favorites(),
            reordered: None,
            front: false,
            config_stamp: config_stamp(),
            config_watch: None,
            config_applied: false,
            shell: None,
            shell_items: Vec::new(),
            shell_for: Vec::new(),
            shell_invoke: None,
            shell_new: None,
            shell_new_items: Vec::new(),
            shell_new_for: None,
            job: None,
            dialog: config_error.map(Dialog::Message),
            fading: None,
            dialog_opened: None,
            leaving: None,
            restoring: false,
            undo: Vec::new(),
            grid: config.general.default_view == config::View::Grid,
            grid_cols: 1,
            thumbs: extras::Thumbs::new(wake.clone()),
            other: None,
            active: 0,
            view_width: 800.0,
            deep: None,
            tags: tags::Tags::load(config::file().with_file_name("etiquetas.txt")),
            index: None,
            update: Arc::default(),
            group: Group::None,
            hide_recent: false,
            solo: false,
            git: Arc::default(),
            index_pending: false,
            search_everywhere: false,
            focus_search: false,
            search_since: None,
            watch: None,
            reloaded: Instant::now(),
            waiting: false,
            typed: (String::new(), Instant::now()),
            wake,
            loading: None,
            fresh: true,
            quick: None,
            icon_size: config.general.icon_size,
            spring: None,
            garbage: Vec::new(),
            copy_text: None,
            quit: false,
            config,
        };
        // Vigila la carpeta de la configuración para recargarla al editar el archivo.
        if let Some(dir) = config::file().parent() {
            let _ = fs::create_dir_all(dir);
            app.config_watch = extras::watch(dir, app.wake.clone());
        }
        app
    }

    /// Recarga `config.toml` si cambió. Si está mal escrito se avisa y se conserva la anterior.
    fn reload_config_if_changed(&mut self) {
        if !self.config_watch.as_ref().is_some_and(|w| w.dirty.swap(false, Relaxed)) {
            return;
        }
        let stamp = config_stamp();
        if stamp == self.config_stamp {
            return;
        }
        self.config_stamp = stamp;
        let (config, error) = config::Config::load(&config::file());
        match error {
            Some(text) => self.dialog = Some(Dialog::Message(text)),
            None => {
                self.config = config;
                self.config_applied = true;
                self.sync_index();
            }
        }
    }

    /// Guarda la configuración (por ejemplo desde la pantalla de ajustes) y la deja aplicada.
    fn set_config(&mut self, config: config::Config) {
        self.config = config;
        if let Err(e) = self.config.save(&config::file()) {
            self.dialog = Some(Dialog::Message(format!("No se pudo guardar la configuración: {e}")));
        }
        // Guardar cambia la marca del archivo: se anota para no recargar lo que acabamos de escribir.
        self.config_stamp = config_stamp();
        self.config_applied = true;
        self.sync_index();
    }

    /// La lista que se está viendo en lugar de la carpeta, si es el caso.
    fn shown(&self) -> Option<extras::Shown> {
        self.deep.as_ref().and_then(|s| s.shown)
    }

    /// Muestra una etiqueta o los recientes como unos resultados de búsqueda: así todo lo que se puede hacer
    /// con ellos (abrir, copiar, borrar…) funciona igual.
    fn show_list(&mut self, shown: extras::Shown) {
        // Desde la papelera (donde casi todo está prohibido) se sale antes.
        if is_trash(&self.dir()) {
            self.navigate(PathBuf::from(THIS_PC));
        }
        // shortcut: se mira cada archivo en este hilo; con miles de etiquetados habría que hacerlo aparte.
        let paths = match shown {
            extras::Shown::Tag(color) => self.tags.paths(color),
            extras::Shown::Recent => recent::files(60),
        };
        self.entries = paths.into_iter().filter_map(index::entry_for).collect();
        self.selected.clear();
        self.search.clear();
        self.clear_search = true;
        self.search_everywhere = false;
        self.loading = None;
        let mut list = extras::Search::new(mpsc::channel().1);
        list.shown = Some(shown);
        list.done_flag().store(true, Relaxed);
        self.deep = Some(list);
        // Los recientes van por cuándo se abrieron.
        if shown != extras::Shown::Recent {
            self.sort_entries();
        }
        self.scroll_to = Some(0);
    }

    /// Suelta el índice de búsqueda si se ha apagado en la configuración. Encenderlo no lo construye:
    /// eso pasa en la primera búsqueda en todo el equipo.
    fn sync_index(&mut self) {
        if self.config.general.search_index {
            return;
        }
        // Apagado, tampoco queda en disco la lista de nombres.
        if let Some(file) = index::cache_file() {
            let _ = fs::remove_file(file);
        }
        if self.index.take().is_some() && self.search_everywhere && self.deep.is_some() {
            self.load();
        }
    }

    /// Busca `self.search` en el índice de todo el equipo y muestra los resultados en la lista. Sin texto
    /// (o sin índice) se vuelve a la carpeta.
    fn global_search(&mut self) {
        if self.config.general.search_index {
            let wake = self.wake.clone();
            self.index.get_or_insert_with(|| index::Index::start(wake));
        }
        self.index_pending = self.index.as_ref().is_some_and(|i| !i.status().0);
        let Some(index) = self.index.as_ref().filter(|_| !self.search.trim().is_empty()) else {
            if self.deep.is_some() {
                self.load();
            }
            return;
        };
        self.entries.clear();
        self.selected.clear();
        self.loading = None;
        self.deep = Some(index.search(&self.search, self.show_hidden, index::MAX_RESULTS, self.wake.clone()));
        self.search_since = Some(Instant::now());
        self.scroll_to = Some(0);
    }

    /// La acción de serie con este nombre (el de config.toml). `path` es el elemento sobre el que se
    /// pide, si lo hay; si no, el primero de la selección.
    fn builtin_action(&self, id: &str, path: Option<&Path>) -> Option<Action> {
        let first = || path.map(Path::to_path_buf).or_else(|| self.targets().into_iter().next());
        Some(match id {
            "open" => Action::Open,
            "open_in_tab" => Action::OpenInTab(first()?),
            "open_with" => Action::OpenWith,
            "pin" => Action::Pin(first()?),
            "unpin" => Action::Unpin(first()?),
            "pin_here" => Action::Pin(self.dir()),
            "cut" => Action::Cut,
            "copy" => Action::Copy,
            "paste" => Action::Paste,
            "compress" => Action::Compress,
            "extract" => Action::ExtractHere,
            "copy_path" => Action::CopyPath,
            "rename" => Action::Rename,
            "delete" => Action::Delete,
            "properties" => Action::Properties,
            "folder_properties" => Action::FolderProperties,
            "new_folder" => Action::NewFolder,
            "undo" => Action::Undo,
            "select_all" => Action::SelectAll,
            "reload" => Action::Reload,
            "back" => Action::Back,
            "forward" => Action::Forward,
            "up" => Action::Up,
            "edit_address" => Action::EditAddress,
            "new_tab" => Action::NewTab,
            "close_tab" => Action::CloseTab(self.current),
            "toggle_hidden" => Action::ToggleHidden,
            "toggle_view" => Action::ToggleGrid,
            "preview" => Action::Preview,
            "deep_search" => Action::DeepSearch,
            "settings" => Action::OpenSettings,
            "search_everywhere" => Action::SearchEverywhere,
            "split_view" => Action::ToggleSplit,
            _ => return None,
        })
    }

    /// Lo que hace falta saber de un elemento para decidir qué comandos y entradas de menú se le ofrecen.
    fn subject_for(&self, path: &Path) -> config::Subject {
        let entry = self.entries.iter().find(|e| e.path == path);
        config::Subject {
            is_dir: entry.map_or_else(|| path.is_dir(), |e| e.is_dir),
            extension: path.extension().map(|e| e.to_string_lossy().to_lowercase()).unwrap_or_default(),
            is_archive: zips::is_archive(path),
            pinned: self.favorites.iter().any(|f| f == path),
        }
    }

    /// Lanza un comando propio con la selección (o la carpeta actual si no hay).
    fn run_command(&mut self, id: &str) {
        let Some(command) = self.config.command(id).cloned() else {
            return;
        };
        let (selected, dir) = (self.targets(), self.dir());
        let inside_archive = selected.iter().chain([&dir]).any(|p| zips::split(p).is_some());
        if inside_archive || is_virtual(&dir) {
            self.dialog = Some(Dialog::Message("Los comandos no se pueden lanzar dentro de un archivo comprimido ni en «Este equipo».".into()));
            return;
        }
        let launch = config::expand(&command, &selected, &dir);
        let mut process = std::process::Command::new(&launch.program);
        process.args(&launch.args).current_dir(&launch.dir);
        // Una consola abre la suya (si no, un programa de consola no tendría dónde verse); o ninguna.
        const CREATE_NEW_CONSOLE: u32 = 0x10;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        process.creation_flags(if launch.show_window { CREATE_NEW_CONSOLE } else { CREATE_NO_WINDOW });
        if let Err(e) = process.spawn() {
            self.dialog = Some(Dialog::Message(format!("No se pudo ejecutar «{}»: {e}", command.name)));
        }
    }

    fn state(&self) -> String {
        let sort = match self.sort.0 {
            Sort::Name => 0,
            Sort::Date => 1,
            Sort::Kind => 2,
            Sort::Size => 3,
        };
        let mut text = format!(
            "orden={sort},{}\ncuadricula={}\nocultos={}\nactual={}\n",
            u8::from(self.sort.1),
            u8::from(self.grid),
            u8::from(self.show_hidden),
            self.current
        );
        text += &format!("icono={}\n", self.icon_size);
        text += &format!("agrupar={}\n", Group::ALL.iter().position(|g| g.0 == self.group).unwrap_or(0));
        for tab in &self.tabs {
            text += &format!("pestaña={}\n", tab.path().display());
        }
        if self.hide_recent {
            text += "recientes=0\n";
        }
        text += "favoritos=1
";
        for path in &self.favorites {
            text += &format!("favorito={}
", path.display());
        }
        text
    }

    fn restore(&mut self, saved: &str) {
        let mut tabs = Vec::new();
        let mut current = 0;
        let mut favorites: Option<Vec<PathBuf>> = None;
        for (key, value) in saved.lines().filter_map(|l| l.split_once('=')) {
            match key {
                "orden" => {
                    let sorts = [Sort::Name, Sort::Date, Sort::Kind, Sort::Size];
                    let (by, asc) = value.split_once(',').unwrap_or_default();
                    let by = by.parse::<usize>().ok().and_then(|i| sorts.get(i));
                    self.sort = (by.copied().unwrap_or(Sort::Name), asc != "0");
                }
                "cuadricula" => self.grid = value == "1",
                "recientes" => self.hide_recent = value == "0",
                "agrupar" => self.group = value.parse().ok().and_then(|i: usize| Group::ALL.get(i)).map_or(Group::None, |g| g.0),
                "icono" => self.icon_size = value.parse().unwrap_or(64.0f32).clamp(48.0, 192.0),
                "ocultos" => self.show_hidden = value == "1",
                // Su presencia marca que la lista es la del usuario, aunque esté vacía.
                "favoritos" => {
                    favorites.get_or_insert_with(Vec::new);
                }
                "favorito" if Path::new(value).is_dir() => favorites.get_or_insert_with(Vec::new).push(value.into()),
                "actual" => current = value.parse().unwrap_or(0),
                // Las carpetas que ya no existen se omiten.
                "pestaña" if Path::new(value).is_dir() => {
                    tabs.push(Tab { history: vec![value.into()], pos: 0 });
                }
                _ => {}
            }
        }
        if let Some(favorites) = favorites {
            self.favorites = favorites;
            self.places = places(&self.favorites);
        }
        if !tabs.is_empty() {
            self.current = current.min(tabs.len() - 1);
            self.tabs = tabs;
        }
    }

    /// Una carpeta pasada como argumento (`talis-files.exe C:\x`) se abre en una pestaña nueva.
    fn open_arg(&mut self) {
        let arg = std::env::args_os().skip(1).find(|a| !a.to_string_lossy().starts_with("--"));
        let solo = std::env::args_os().any(|a| a == "--solo");
        let Some(path) = arg.map(PathBuf::from).filter(|p| p.is_dir() || (solo && is_virtual(p))) else {
            return;
        };
        if solo {
            (self.tabs, self.solo) = (Vec::new(), true);
        }
        self.tabs.push(Tab { history: vec![path], pos: 0 });
        self.current = self.tabs.len() - 1;
    }

    /// Intercambia el panel activo con el otro: lo que era "el actual" pasa a guardarse y viceversa.
    fn swap_pane(&mut self) {
        let Some(mut other) = self.other.take() else {
            return;
        };
        macro_rules! swap {
            ($a:expr, $b:expr; $($field:ident),*) => { $( std::mem::swap(&mut $a.$field, &mut $b.$field); )* };
        }
        swap!(self, other; tabs, current, entries, selected, anchor, cursor, scroll_to, editing_address, changed, sort, deep, watch, reloaded, waiting, typed, loading, fresh, error, view_width);
        self.other = Some(other);
        self.active ^= 1;
    }

    /// Algo recién creado por Windows (el "Nuevo ▸"): se muestra, se selecciona y se pide su nombre.
    fn rename_new(&mut self, path: PathBuf) {
        if path.parent() != Some(self.dir().as_path()) {
            return; // mientras tanto se cambió de carpeta
        }
        self.load();
        self.selected.clear();
        self.selected.insert(path.clone());
        self.dialog = Some(Dialog::Rename(path.clone(), title(&path)));
    }

    /// Pide a Windows el menú "Nuevo" de la carpeta actual, si el menú del hueco lo lleva.
    fn refresh_new_menu(&mut self) {
        let dir = self.dir();
        let wanted = self.config.menu.background.iter().any(|e| e == config::NEW) && !is_virtual(&dir) && zips::split(&dir).is_none();
        if !wanted {
            (self.shell_new, self.shell_new_for) = (None, None);
            self.shell_new_items.clear();
            return;
        }
        // Es el mismo para toda la carpeta: no hace falta pedirlo en cada clic derecho.
        if self.shell_new.is_some() && self.shell_new_for.as_ref() == Some(&dir) {
            return;
        }
        self.shell_new = shellmenu::ShellMenu::new_menu(&dir);
        self.shell_new_items = self.shell_new.as_ref().map(shellmenu::ShellMenu::entries).unwrap_or_default();
        self.shell_new_for = Some(dir);
    }

    /// Pide a Windows sus órdenes de menú para la selección. Dentro de un archivo comprimido no hay.
    fn refresh_shell(&mut self) {
        let targets = self.targets();
        if targets == self.shell_for && self.shell.is_some() {
            return;
        }
        self.shell_for = targets.clone();
        let real = targets.first().is_some_and(|p| zips::split(p).is_none());
        self.shell = if real { shellmenu::ShellMenu::new(&targets) } else { None };
        self.shell_items = self.shell.as_ref().map(shellmenu::ShellMenu::entries).unwrap_or_default();
    }

    /// Nombre y espacio de los discos, sin esperar (lo pinta el panel lateral).
    fn refresh_volumes(&self) {
        let (disks, wake) = (self.volumes.clone(), self.wake.clone());
        std::thread::spawn(move || {
            let found = volumes();
            *disks.lock().unwrap() = found;
            wake.ping();
        });
    }

    /// Las órdenes de Windows para una unidad (BitLocker, Formatear, Expulsar, Propiedades...).
    fn refresh_drive_shell(&mut self, root: &Path) {
        self.shell_for = vec![root.to_owned()];
        self.shell = shellmenu::ShellMenu::new(&self.shell_for);
        self.shell_items = self.shell.as_ref().map(shellmenu::ShellMenu::entries).unwrap_or_default();
    }

    /// Carpetas que otras aperturas mandaron a esta ventana: cada una, en una pestaña nueva.
    fn receive_opened(&mut self) {
        for text in system::take_inbox() {
            self.front = true;
            let path = PathBuf::from(text.trim().trim_matches('"'));
            if path.is_dir() {
                self.tabs.push(Tab { history: vec![path], pos: 0 });
                self.current = self.tabs.len() - 1;
                self.reset_view();
            }
        }
    }

    fn dir(&self) -> PathBuf {
        self.tabs[self.current].path().to_owned()
    }

    fn load(&mut self) {
        let dir = self.dir();
        if is_settings(&dir) {
            // No hay carpeta que listar.
            (self.deep, self.loading, self.error) = (None, None, None);
            self.entries.clear();
            self.selected.clear();
            self.address_stale = true;
            return;
        }
        self.deep = None;
        self.reloaded = Instant::now();
        if self.watch.as_ref().is_none_or(|w| w.path != dir) {
            self.watch = extras::watch(&dir, self.wake.clone());
        }
        self.address_stale = true;
        self.error = None;
        let (tx, rx) = mpsc::channel();
        self.loading = Some(rx);
        let wake = self.wake.clone();
        let disks = self.volumes.clone();
        let bin = self.trash.clone();
        if !is_virtual(&dir) {
            // Aparte del listado: la carpeta sale sin esperar a Git.
            let (cache, dir, wake) = (self.git.clone(), dir.clone(), self.wake.clone());
            std::thread::spawn(move || {
                let found = Arc::new(git::status(&dir));
                cache.lock().unwrap().insert(dir, found);
                wake.ping();
            });
        }
        std::thread::spawn(move || {
            let listed = if is_trash(&dir) {
                recycle::list().map(|(entries, items)| {
                    *bin.lock().unwrap() = items;
                    entries
                })
            } else if is_this_pc(&dir) {
                *disks.lock().unwrap() = volumes();
                Ok(Vec::new())
            } else {
                match zips::split(&dir) {
                    Some((zip, inner)) => zips::list(&zip, &inner),
                    None => read_entries(&dir),
                }
            };
            // Si ya se ha cambiado de carpeta, no hay quien lo reciba.
            let _ = tx.send(listed);
            wake.ping();
        });
    }

    fn receive_listing(&mut self) {
        let Some(listed) = self.loading.as_ref().and_then(|rx| rx.try_recv().ok()) else {
            return;
        };
        self.loading = None;
        self.entries = listed.unwrap_or_else(|e| {
            self.error = Some(format!("No se puede abrir la carpeta: {e}"));
            Vec::new()
        });
        self.selected.retain(|p| self.entries.iter().any(|e| &e.path == p));
        self.sort_entries();
        if std::mem::take(&mut self.fresh) {
            self.changed = Instant::now();
            self.scroll_to = Some(0);
        }
    }

    /// Cómo se agrupa lo que se ve: solo la lista de una carpeta (no los iconos ni los resultados).
    fn grouping(&self) -> Group {
        if self.grid || self.deep.is_some() { Group::None } else { self.group }
    }

    fn sort_entries(&mut self) {
        let (by, asc) = self.sort;
        self.entries.sort_by_cached_key(|e| (e.name.to_lowercase(), e.name.clone()));
        match by {
            Sort::Name => {}
            Sort::Date => self.entries.sort_by_key(|e| e.modified),
            Sort::Kind => self.entries.sort_by_cached_key(Entry::kind),
            Sort::Size => self.entries.sort_by_key(|e| e.size),
        }
        if !asc {
            self.entries.reverse();
        }
        // Las carpetas siempre primero.
        self.entries.sort_by_key(|e| !e.is_dir);
        let group = self.grouping();
        if group != Group::None {
            let today = local_date(SystemTime::now()).unwrap_or_default();
            // Estable: dentro de cada grupo se conserva el orden anterior.
            self.entries.sort_by_cached_key(|e| group.of(e, today));
        }
    }

    /// Índices de `entries` que pasan el filtro, en orden de pantalla.
    fn visible(&self) -> Vec<usize> {
        let needle = self.search.to_lowercase();
        (0..self.entries.len())
            .filter(|&i| {
                let e = &self.entries[i];
                (self.show_hidden || !e.hidden) && name_matches(&e.name, &needle)
            })
            .collect()
    }

    /// Lo seleccionado y visible: nunca se actúa sobre algo oculto por el filtro.
    fn targets(&self) -> Vec<PathBuf> {
        if self.selected.is_empty() {
            return Vec::new();
        }
        self.visible()
            .into_iter()
            .map(|i| &self.entries[i].path)
            .filter(|p| self.selected.contains(*p))
            .cloned()
            .collect()
    }

    fn navigate(&mut self, path: PathBuf) {
        // La ruta de un archivo escrita en la barra lo abre; un comprimido se recorre como carpeta.
        if path.is_file() && zips::split(&path).is_none() {
            return self.open(path);
        }
        // shortcut: esta comprobación aún espera al disco; quitarla si molesta en redes lentas.
        if !is_virtual(&path) && !path.is_dir() && zips::split(&path).is_none() {
            self.error = Some(format!("No existe la carpeta: {}", path.display()));
            return;
        }
        let tab = &mut self.tabs[self.current];
        if tab.path() != path {
            tab.history.truncate(tab.pos + 1);
            tab.history.push(path);
            tab.pos += 1;
        }
        self.reset_view();
    }

    fn reset_view(&mut self) {
        self.selected.clear();
        self.search.clear();
        self.clear_search = true;
        (self.anchor, self.cursor) = (0, 0);
        self.scroll_to = Some(0);
        self.editing_address = false;
        self.changed = std::time::Instant::now();
        self.garbage.extend(self.thumbs.images());
        self.thumbs = extras::Thumbs::new(self.wake.clone());
        self.entries.clear();
        self.fresh = true;
        self.drop_quick();
        self.load();
    }

    fn open(&mut self, path: PathBuf) {
        let inside = zips::split(&path).is_some_and(|(_, inner)| !inner.as_os_str().is_empty());
        let folder = if inside {
            self.entries.iter().any(|e| e.path == path && e.is_dir)
        } else {
            path.is_dir() || zips::split(&path).is_some()
        };
        if folder {
            self.navigate(path);
        } else if inside {
            self.spawn_job(move |_| match zips::extract_temp(&path) {
                Ok(file) => Done { open: vec![file], ..Done::default() },
                Err(e) => Done { errors: vec![e.to_string()], ..Done::default() },
            });
        } else if let Err(e) = opener::open(&path).inspect(|()| recent::note(&path)) {
            self.dialog = Some(Dialog::Message(format!("No se pudo abrir: {e}")));
        }
    }

    fn report(&mut self, result: Result<(), impl std::fmt::Display>) {
        if let Err(e) = result {
            self.dialog = Some(Dialog::Message(e.to_string()));
        }
        self.load();
    }

    /// Los ZIP son de solo lectura; avisa y devuelve `true` si la carpeta está dentro de uno.
    fn read_only(&mut self, dir: &Path) -> bool {
        if in_trash(dir) {
            self.dialog = Some(Dialog::Message("En la papelera solo se puede restaurar o eliminar. Para mandar algo ahí, usa Supr.".to_owned()));
            return true;
        }
        let zipped = zips::split(dir).is_some();
        if zipped {
            let why = "Dentro de un ZIP solo se puede ver y copiar.";
            self.dialog = Some(Dialog::Message(why.to_owned()));
        }
        zipped
    }

    /// Pide confirmación si algún nombre ya existe en el destino.
    fn transfer_to(&mut self, sources: Vec<PathBuf>, dir: PathBuf, cut: bool) {
        if self.job.is_some() || sources.is_empty() || self.read_only(&dir) {
            return;
        }
        let clashes = sources.iter().filter(|s| ops::conflict(s, &dir).is_some()).count();
        if clashes > 0 {
            self.dialog = Some(Dialog::Conflict(sources, dir, cut, clashes));
        } else {
            self.run_transfer(sources, dir, cut, Policy::KeepBoth);
        }
    }

    /// Copiar y mover van en un hilo para no congelar la ventana.
    fn run_transfer(&mut self, sources: Vec<PathBuf>, dir: PathBuf, cut: bool, policy: Policy) {
        self.spawn_job(move |progress| {
            progress.say(if cut { "Moviendo" } else { "Copiando" });
            for src in &sources {
                ops::measure(src, progress);
            }
            let mut done = Done::default();
            for original in &sources {
                if progress.cancel.load(Relaxed) {
                    break;
                }
                // Lo que viene de un ZIP se extrae y se copia: nunca se "mueve".
                let zipped = zips::split(original)
                    .is_some_and(|(_, inner)| !inner.as_os_str().is_empty());
                let (src, cut) = if zipped {
                    match zips::extract_temp(original) {
                        Ok(extracted) => (&extracted.clone(), false),
                        Err(e) => {
                            done.errors.push(format!("{}: {e}", title(original)));
                            continue;
                        }
                    }
                } else {
                    (original, cut)
                };
                if let Some(target) = ops::conflict(src, &dir) {
                    match policy {
                        Policy::Skip => continue,
                        // Lo reemplazado va a la papelera, no se destruye.
                        Policy::Replace => {
                            if let Err(e) = trash::delete(&target) {
                                done.errors.push(format!("{}: {e}", title(&target)));
                                continue;
                            }
                        }
                        Policy::KeepBoth => {}
                    }
                }
                let (created, errors) = ops::transfer(src, &dir, cut, progress);
                if let Some(created) = created.filter(|_| cut && errors.is_empty()) {
                    done.moved.push((created, src.clone()));
                }
                done.errors.extend(errors);
            }
            done
        });
    }

    fn undo(&mut self) {
        if self.job.is_some() {
            return;
        }
        let Some(step) = self.undo.pop() else {
            return;
        };
        self.spawn_job(move |progress| {
            progress.say("Deshaciendo");
            let mut done = Done::default();
            for (now, original) in step.iter().rev() {
                let errors = ops::move_back(now, original, progress);
                if errors.is_empty() {
                    done.retag.push((now.clone(), original.clone()));
                }
                done.errors.extend(errors);
            }
            done
        });
    }

    fn spawn_job(&mut self, work: impl FnOnce(&ops::Progress) -> Done + Send + 'static) {
        let wake = self.wake.clone();
        let (tx, rx) = mpsc::channel();
        let progress = Arc::new(ops::Progress::default());
        self.job = Some((rx, progress.clone()));
        std::thread::spawn(move || {
            let _ = tx.send(work(&progress));
            wake.ping();
        });
    }

    fn paste(&mut self) {
        if let Some((sources, cut)) = extras::clipboard_get() {
            if cut && self.job.is_none() {
                extras::clipboard_clear();
            }
            let dir = self.dir();
            self.transfer_to(sources, dir, cut);
        }
    }

    fn show_properties(&mut self, path: PathBuf) {
        let progress = Arc::new(ops::Progress::default());
        let (counter, target, wake) = (progress.clone(), path.clone(), self.wake.clone());
        std::thread::spawn(move || {
            ops::measure(&target, &counter);
            wake.ping();
        });
        self.dialog = Some(Dialog::Properties(path, progress));
    }

    /// Vista previa del único elemento seleccionado, leída en otro hilo.
    fn show_quick(&mut self) {
        let [path] = &self.targets()[..] else {
            return;
        };
        let (path, wake) = (path.clone(), self.wake.clone());
        let (tx, rx) = mpsc::channel();
        let target = path.clone();
        std::thread::spawn(move || {
            let _ = tx.send(extras::preview(&target, &wake));
            wake.ping();
        });
        // Al pasar de un archivo a otro no se repite la animación.
        let opened = self.quick.as_ref().map_or_else(Instant::now, |q| q.opened);
        self.drop_quick();
        self.quick = Some(Quick { path, result: rx, shown: Shown::Loading, opened, closing: None, later: None });
    }

    fn drop_quick(&mut self) {
        match self.quick.take().map(|q| q.shown) {
            Some(Shown::Pages(pages)) => self.garbage.extend(pages),
            Some(Shown::Document(view)) => self.garbage.extend(view.pages.into_iter().flatten()),
            Some(Shown::Frames(image)) => self.garbage.push(image),
            _ => {}
        }
    }

    fn close_quick(&mut self) {
        if let Some(quick) = &mut self.quick
            && quick.closing.is_none()
        {
            quick.closing = Some(Instant::now());
            if let Shown::Media(_, Some(player)) = &quick.shown {
                player.pause();
            }
        }
    }

    fn select_to(&mut self, row: usize, mods: Modifiers) {
        let visible = self.visible();
        let Some(&i) = visible.get(row) else {
            return;
        };
        let path = self.entries[i].path.clone();
        if mods.shift {
            let anchor = self.anchor.min(visible.len() - 1);
            self.selected = visible[anchor.min(row)..=anchor.max(row)]
                .iter()
                .map(|&i| self.entries[i].path.clone())
                .collect();
        } else if mods.control {
            if !self.selected.remove(&path) {
                self.selected.insert(path);
            }
            self.anchor = row;
        } else {
            self.selected = HashSet::from([path]);
            self.anchor = row;
        }
        self.cursor = row;
    }

    /// Dentro de la papelera solo se mira, se navega, se restaura y se elimina: las filas apuntan a los
    /// archivos internos de Windows. `false` si la acción no debe seguir su camino normal.
    fn allowed_in_trash(&mut self, action: &Action) -> bool {
        match action {
            Action::Delete => {
                let targets = self.targets();
                if !targets.is_empty() {
                    self.dialog = Some(Dialog::Purge(targets));
                }
                false
            }
            Action::OpenInTab(path) | Action::Pin(path) => !self.selected.contains(path),
            Action::Cut
            | Action::Copy
            | Action::Paste
            | Action::Rename
            | Action::NewFolder
            | Action::Undo
            | Action::Open
            | Action::Activate(_)
            | Action::OpenWith
            | Action::CopyPath
            | Action::Properties
            | Action::FolderProperties
            | Action::DeepSearch
            | Action::Compress
            | Action::CompressAs(_)
            | Action::ExtractHere
            | Action::Convert(_)
            | Action::Tag(_)
            | Action::RunCommand(_) => false,
            _ => true,
        }
    }

    /// Lo seleccionado en la papelera (o los elementos de `paths`).
    fn trash_items(&self, paths: &[PathBuf]) -> Vec<trash::TrashItem> {
        let items = self.trash.lock().unwrap();
        paths.iter().filter_map(|p| items.get(p).cloned()).collect()
    }

    fn apply(&mut self, action: Action) {
        if is_trash(&self.dir()) && !self.allowed_in_trash(&action) {
            return;
        }
        let changes = matches!(
            action,
            Action::Cut
                | Action::Rename
                | Action::Delete
                | Action::NewFolder
                | Action::OpenWith
                | Action::Properties
                | Action::FolderProperties
                | Action::DeepSearch
        );
        if changes && self.read_only(&self.dir()) {
            return;
        }
        match action {
            Action::Go(path) => self.navigate(path),
            Action::Activate(path) => self.open(path),
            Action::Back | Action::Forward => {
                let tab = &mut self.tabs[self.current];
                let next = if matches!(action, Action::Back) {
                    tab.pos.checked_sub(1)
                } else {
                    Some(tab.pos + 1).filter(|&p| p < tab.history.len())
                };
                if let Some(pos) = next {
                    tab.pos = pos;
                    self.reset_view();
                }
            }
            Action::Up => {
                let dir = self.dir();
                if !is_virtual(&dir) {
                    // Desde la raíz de un disco se sube a "Este equipo".
                    self.navigate(dir.parent().map_or_else(|| PathBuf::from(THIS_PC), Path::to_path_buf));
                }
            }
            Action::Reload => {
                self.places = places(&self.favorites);
                self.refresh_volumes();
                self.spin = Some(Instant::now());
                self.load();
            }
            Action::OpenInWindow(path) => {
                let spawned = std::env::current_exe().and_then(|exe| std::process::Command::new(exe).arg("--nueva-ventana").arg(path).spawn());
                if let Err(e) = spawned {
                    self.dialog = Some(Dialog::Message(format!("No se pudo abrir: {e}")));
                }
            }
            Action::ShellInvoke(id) => self.shell_invoke = Some(id),
            Action::RunCommand(id) => self.run_command(&id),
            Action::OpenSettings => self.navigate(PathBuf::from(SETTINGS)),
            Action::ShowTag(color) => self.show_list(extras::Shown::Tag(color)),
            Action::ShowRecent => self.show_list(extras::Shown::Recent),
            Action::PinRecent(show) => self.hide_recent = !show,
            Action::MoveTab(from, to) => {
                if from < self.tabs.len() && to < self.tabs.len() {
                    let tab = self.tabs.remove(from);
                    self.tabs.insert(to, tab);
                    self.current = moved_index(self.current, from, to);
                }
            }
            Action::DetachTab(i) => {
                if self.tabs.len() > 1 && i < self.tabs.len() {
                    let spawned = std::env::current_exe().and_then(|exe| {
                        std::process::Command::new(exe).args(["--nueva-ventana", "--solo"]).arg(self.tabs[i].path()).spawn()
                    });
                    match spawned {
                        Ok(_) => self.apply(Action::CloseTab(i)),
                        Err(e) => self.dialog = Some(Dialog::Message(format!("No se pudo abrir: {e}"))),
                    }
                }
            }
            Action::Update => {
                let release = match &*self.update.lock().unwrap() {
                    update::State::Ready(release) | update::State::Failed(release, _) => release.clone(),
                    _ => return,
                };
                // Con una copia en marcha no se puede reiniciar.
                if self.job.is_some() {
                    return;
                }
                *self.update.lock().unwrap() = update::State::Working;
                let (state, wake) = (self.update.clone(), self.wake.clone());
                std::thread::spawn(move || {
                    let next = match update::apply(&release) {
                        Ok(()) => update::State::Done,
                        Err(e) => update::State::Failed(release, e.to_string()),
                    };
                    *state.lock().unwrap() = next;
                    wake.ping();
                });
            }
            Action::GroupBy(group) => {
                self.group = group;
                self.sort_entries();
            }
            Action::Tag(color) => {
                let targets = self.targets();
                if let Err(e) = self.tags.set(&targets, color) {
                    self.dialog = Some(Dialog::Message(format!("No se pudo guardar la etiqueta: {e}")));
                }
                // Si se está viendo una etiqueta, lo que la pierde sale de la lista.
                if let Some(shown @ extras::Shown::Tag(_)) = self.shown() {
                    self.show_list(shown);
                }
            }
            Action::Convert(ext) => {
                let (mut items, dir) = (self.targets(), self.dir());
                items.retain(|p| ops::is_image(p));
                if items.is_empty() || self.job.is_some() || self.read_only(&dir) {
                    return;
                }
                self.spawn_job(move |progress| {
                    let mut done = Done::default();
                    progress.say("Convirtiendo");
                    progress.total_files.store(items.len() as u64, Relaxed);
                    for source in &items {
                        if progress.cancel.load(Relaxed) {
                            break;
                        }
                        if let Err(e) = ops::convert_image(source, ext) {
                            done.errors.push(format!("{}: {e}", title(source)));
                        }
                        progress.files.fetch_add(1, Relaxed);
                    }
                    done
                });
            }
            Action::Compress | Action::CompressAs(_) | Action::ExtractHere => {
                let ext = match action {
                    Action::CompressAs(ext) => ext,
                    _ => "zip",
                };
                let (items, dir) = (self.targets(), self.dir());
                if items.is_empty() || self.job.is_some() || self.read_only(&dir) {
                    return;
                }
                let extract = matches!(action, Action::ExtractHere);
                self.spawn_job(move |progress| {
                    let mut done = Done::default();
                    let mut fail = |what: &Path, e: std::io::Error| {
                        // Cancelar no es un error que avisar.
                        if !progress.cancel.load(Relaxed) {
                            done.errors.push(format!("{}: {e}", title(what)));
                        }
                    };
                    if extract {
                        progress.say("Extrayendo");
                        for archive in items.iter().filter(|p| zips::is_archive(p)) {
                            if let Err(e) = zips::extract_all(archive, progress) {
                                fail(archive, e);
                            }
                        }
                    } else {
                        progress.say("Comprimiendo");
                        let name = match items.as_slice() {
                            [one] if one.is_dir() => title(one),
                            [one] => one.file_stem().map_or_else(|| title(one), |s| s.to_string_lossy().into_owned()),
                            _ => "Archivo".to_owned(),
                        };
                        let zip = ops::free_name(&dir, &format!("{name}.{ext}"), false);
                        if let Err(e) = zips::compress(&items, &zip, progress) {
                            fail(&zip, e);
                        }
                    }
                    done
                });
            }
            Action::Pin(path) => {
                if !self.favorites.contains(&path) {
                    self.favorites.push(path);
                }
                self.places = places(&self.favorites);
            }
            Action::Unpin(path) => {
                self.favorites.retain(|f| f != &path);
                self.places = places(&self.favorites);
            }
            Action::MoveFavorite(from, onto) => {
                let at = |p: &PathBuf| self.favorites.iter().position(|f| f == p);
                if let (Some(i), Some(j)) = (at(&from), at(&onto)) {
                    self.reordered = Some((Instant::now(), self.favorites.clone()));
                    let item = self.favorites.remove(i);
                    self.favorites.insert(j, item);
                    self.places = places(&self.favorites);
                }
            }
            Action::ResetFavorites => {
                self.hide_recent = false;
                self.favorites = default_favorites();
                self.places = places(&self.favorites);
            }
            Action::NewTab => {
                self.tabs.push(Tab { history: vec![self.dir()], pos: 0 });
                self.current = self.tabs.len() - 1;
                self.reset_view();
            }
            Action::CloseTab(i) => {
                if self.tabs.len() == 1 {
                    self.quit = true;
                    return;
                }
                self.tabs.remove(i);
                if i < self.current || self.current == self.tabs.len() {
                    self.current -= 1;
                }
                self.reset_view();
            }
            // Ya estás en esa pestaña: no se reinicia la vista ni su animación.
            Action::SwitchTab(i) if i != self.current => {
                self.current = i;
                self.reset_view();
            }
            Action::SwitchTab(_) => {}
            Action::Open => {
                let targets = self.targets();
                if let [one] = targets.as_slice() {
                    self.open(one.clone());
                } else {
                    for p in targets.into_iter().filter(|p| p.is_file()) {
                        self.open(p);
                    }
                }
            }
            Action::Cut | Action::Copy => {
                let targets = self.targets();
                if !targets.is_empty() {
                    let cut = matches!(action, Action::Cut);
                    if zips::split(&self.dir()).is_some() {
                        // El portapapeles necesita archivos reales: se extraen antes.
                        self.spawn_job(move |_| {
                            let mut done = Done::default();
                            for target in &targets {
                                match zips::extract_temp(target) {
                                    Ok(file) => done.clipboard.push(file),
                                    Err(e) => done.errors.push(e.to_string()),
                                }
                            }
                            done
                        });
                    } else if let Err(e) = extras::clipboard_set(&targets, cut) {
                        self.dialog = Some(Dialog::Message(e));
                    }
                }
            }
            Action::Paste => self.paste(),
            Action::Undo => self.undo(),
            Action::OpenInTab(path) => {
                self.tabs.push(Tab { history: vec![path], pos: 0 });
                self.current = self.tabs.len() - 1;
                self.reset_view();
            }
            Action::OpenWith => {
                if let [one] = self.targets().as_slice() {
                    // rundll32 toma el resto de la línea como ruta; no pasa por ninguna consola.
                    let spawned = std::process::Command::new("rundll32.exe")
                        .raw_arg(format!("shell32.dll,OpenAs_RunDLL {}", one.display()))
                        .spawn();
                    if let Err(e) = spawned {
                        self.dialog = Some(Dialog::Message(format!("No se pudo abrir: {e}")));
                    }
                }
            }
            Action::CopyPath => {
                let paths: Vec<_> = self.targets().iter().map(|p| p.display().to_string()).collect();
                if !paths.is_empty() {
                    self.copy_text = Some(paths.join("\n"));
                }
            }
            Action::Properties => {
                if let Some(first) = self.targets().into_iter().next() {
                    self.show_properties(first);
                }
            }
            Action::FolderProperties => self.show_properties(self.dir()),
            Action::ToggleHidden => self.show_hidden = !self.show_hidden,
            Action::ToggleGrid => {
                self.grid = !self.grid;
                self.sort_entries();
                self.scroll_to = Some(self.cursor);
            }
            Action::ToggleSplit => {
                if self.other.is_some() {
                    self.other = None;
                    self.active = 0;
                } else {
                    // El segundo panel arranca en la misma carpeta que el primero.
                    self.other = Some(Pane::at(self.dir(), self.sort));
                    self.swap_pane();
                    self.load();
                    self.swap_pane();
                }
            }
            Action::SearchEverywhere => {
                self.search_everywhere = true;
                self.focus_search = true;
                self.global_search();
            }
            Action::ToggleSearchScope => {
                self.search_everywhere = !self.search_everywhere;
                if self.search_everywhere {
                    self.global_search();
                } else if self.deep.is_some() {
                    self.load();
                }
            }
            Action::DeepSearch if self.search_everywhere => self.global_search(),
            Action::DeepSearch => {
                if !self.search.is_empty() {
                    self.entries.clear();
                    self.selected.clear();
                    self.loading = None;
                    let search =
                        extras::search(self.dir(), &self.search, self.show_hidden, self.wake.clone());
                    self.deep = Some(search);
                    self.search_since = Some(Instant::now());
                }
            }
            // Con un vídeo o audio abierto, Espacio pausa; se cierra con Escape.
            Action::Preview => match &mut self.quick {
                Some(quick) if quick.closing.is_none() => match &quick.shown {
                    Shown::Media(_, Some(player)) => player.toggle(),
                    _ => self.close_quick(),
                },
                _ => {
                    self.drop_quick();
                    self.show_quick();
                }
            },
            Action::Type(text) => {
                if self.typed.1.elapsed() > Duration::from_secs(1) {
                    self.typed.0.clear();
                }
                self.typed.0 += &text.to_lowercase();
                self.typed.1 = Instant::now();
                let row = self
                    .visible()
                    .iter()
                    .position(|&i| self.entries[i].name.to_lowercase().starts_with(&self.typed.0));
                if let Some(row) = row {
                    self.select_to(row, Modifiers::default());
                    self.scroll_to = Some(row);
                }
            }
            Action::Rename => {
                let targets = self.targets();
                if let [one] = targets.as_slice() {
                    self.dialog = Some(Dialog::Rename(one.clone(), title(one)));
                } else if !targets.is_empty() {
                    self.dialog = Some(Dialog::BulkRename(targets, "{nombre}".to_owned()));
                }
            }
            Action::Delete => {
                let targets = self.targets();
                if !targets.is_empty() {
                    self.dialog = Some(Dialog::Delete(targets));
                }
            }
            Action::Restore => {
                let targets = self.targets();
                if !targets.is_empty() && self.job.is_none() {
                    self.finish_delete(); // por si quedaba otro a medio salir
                    (self.leaving, self.restoring) = (Some((targets, Instant::now())), true);
                }
            }
            Action::EmptyTrash => {
                let all: Vec<PathBuf> = self.entries.iter().map(|e| e.path.clone()).collect();
                if is_trash(&self.dir()) && !all.is_empty() {
                    self.dialog = Some(Dialog::Purge(all));
                }
            }
            Action::NewFolder => {
                let free = ops::free_name(&self.dir(), "Nueva carpeta", true);
                self.dialog = Some(Dialog::NewFolder(title(&free)));
            }
            Action::SortBy(by) => {
                self.sort = (by, self.sort.0 != by || !self.sort.1);
                self.sort_entries();
            }
            Action::SelectAll => {
                self.selected = self
                    .visible()
                    .into_iter()
                    .map(|i| self.entries[i].path.clone())
                    .collect();
            }
            Action::EditAddress => {
                self.editing_address = true;
                self.focus_address = true;
            }
            Action::Click(row, mods) => self.select_to(row, mods),
            Action::Context(row) => {
                let visible = self.visible();
                let selected = visible
                    .get(row)
                    .is_some_and(|&i| self.selected.contains(&self.entries[i].path));
                if !selected {
                    self.select_to(row, Modifiers::default());
                }
                self.refresh_shell();
            }
            Action::Step(delta, mods) => {
                let len = self.visible().len();
                if len > 0 {
                    let row = if self.selected.is_empty() {
                        0
                    } else {
                        self.cursor.saturating_add_signed(delta).min(len - 1)
                    };
                    self.select_to(row, mods);
                    self.scroll_to = Some(row);
                }
            }
        }
    }

    /// Manda a la papelera lo que terminó de salir.
    fn finish_delete(&mut self) {
        let Some((paths, _)) = self.leaving.take() else {
            return;
        };
        if std::mem::take(&mut self.restoring) {
            let items = self.trash_items(&paths);
            self.entries.retain(|e| !paths.contains(&e.path));
            self.selected.retain(|p| !paths.contains(p));
            self.spawn_job(move |progress| {
                progress.say("Restaurando");
                Done { errors: recycle::restore(items), ..Done::default() }
            });
            return;
        }
        let result = trash::delete_all(&paths);
        // Fuera ya, sin esperar al listado, para que no reaparezcan un instante.
        if result.is_ok() {
            self.entries.retain(|e| !paths.contains(&e.path));
            self.selected.retain(|p| !paths.contains(p));
        }
        self.report(result);
    }

    /// Lo que se contestó en un diálogo. `accept` es "Aceptar"; `policy`, la elección ante
    /// nombres repetidos. Sin ninguno de los dos, se canceló.
    fn resolve(&mut self, accept: bool, policy: Option<Policy>) {
        let Some(dialog) = self.dialog.take() else {
            return;
        };
        self.fading = Some((dialog.clone(), Instant::now()));
        self.dialog_opened = None;
        if let Dialog::Properties(_, progress) = &dialog {
            // Deja de contar si se cierra antes de terminar.
            progress.cancel.store(true, Relaxed);
            return;
        }
        if let (Some(policy), Dialog::Conflict(sources, dir, cut, _)) = (policy, &dialog) {
            self.run_transfer(sources.clone(), dir.clone(), *cut, policy);
            return;
        }
        if !accept {
            return;
        }
        match dialog {
            Dialog::Rename(path, name) => {
                let result = ops::rename(&path, &name);
                if result.is_ok() {
                    self.tags.moved(&path, &path.with_file_name(&name));
                    self.undo.push(vec![(path.with_file_name(&name), path)]);
                }
                self.report(result);
            }
            Dialog::BulkRename(paths, pattern) => {
                let (done, errors) = ops::bulk_rename(&paths, &pattern);
                if !done.is_empty() {
                    for (now, before) in &done {
                        self.tags.moved(before, now);
                    }
                    self.undo.push(done);
                }
                if !errors.is_empty() {
                    self.dialog = Some(Dialog::Message(errors.join("\n")));
                }
                self.load();
            }
            Dialog::NewFolder(name) => {
                let dir = self.dir();
                self.report(ops::new_folder(&dir, &name));
            }
            Dialog::Delete(paths) => {
                self.finish_delete(); // por si quedaba otro a medio salir
                self.leaving = Some((paths, Instant::now()));
            }
            Dialog::Purge(paths) => {
                let items = self.trash_items(&paths);
                if self.job.is_none() {
                    self.spawn_job(move |progress| {
                        progress.say("Eliminando");
                        Done { errors: recycle::purge(items), ..Done::default() }
                    });
                }
            }
            Dialog::Message(_) | Dialog::Conflict(..) | Dialog::Properties(..) => {}
        }
    }

    /// Recoge lo que terminaron otros hilos.
    fn poll(&mut self) {
        self.reload_config_if_changed();
        self.receive_opened();
        if self.index_pending && self.index.as_ref().is_some_and(|i| i.status().0) {
            self.index_pending = false;
            if self.search_everywhere && !self.search.trim().is_empty() {
                self.global_search();
            }
        }
        if let Some(done) = self.job.as_ref().and_then(|(rx, _)| rx.try_recv().ok()) {
            self.job = None;
            for (from, to) in &done.retag {
                self.tags.moved(from, to);
            }
            if !done.moved.is_empty() {
                for (now, before) in &done.moved {
                    self.tags.moved(before, now);
                }
                self.undo.push(done.moved);
            }
            if !done.clipboard.is_empty() {
                if let Err(e) = extras::clipboard_set(&done.clipboard, false) {
                    self.dialog = Some(Dialog::Message(e));
                }
            }
            for file in &done.open {
                if let Err(e) = opener::open(file) {
                    self.dialog = Some(Dialog::Message(format!("No se pudo abrir: {e}")));
                }
            }
            let errors = done.errors;
            if !errors.is_empty() {
                let mut text = errors[..errors.len().min(10)].join("\n");
                if errors.len() > 10 {
                    text += &format!("\n…y {} avisos más.", errors.len() - 10);
                }
                self.dialog = Some(Dialog::Message(text));
            }
            self.load();
            // Lo que se copió o movió puede haber llegado a la carpeta del otro panel.
            if self.other.is_some() {
                self.swap_pane();
                self.load();
                self.swap_pane();
            }
        }
        self.poll_pane();
        if self.other.is_some() {
            self.swap_pane();
            self.poll_pane();
            self.swap_pane();
        }
        // Las páginas de un PDF, según las va dibujando su hilo.
        let mut dropped = Vec::new();
        if let Some(quick) = &mut self.quick
            && let Shown::Document(view) = &mut quick.shown
        {
            for (index, image) in view.doc.ready.try_iter() {
                // Si ya se desplazó lejos, lo que llega tarde se tira (y no se queda en memoria).
                if (view.keep.0..=view.keep.1).contains(&index) && index < view.pages.len() {
                    dropped.extend(view.pages[index].replace(image));
                } else {
                    dropped.push(image);
                }
            }
        }
        // Hojas de cálculo, según se leen.
        if let Some(quick) = &mut self.quick
            && let Shown::Sheet(view) = &mut quick.shown
        {
            for msg in view.book.ready.try_iter().collect::<Vec<_>>() {
                match msg {
                    extras::SheetMsg::Names(names) => view.names = Some(names),
                    extras::SheetMsg::Sheet(i, sheet) => {
                        view.sheets.insert(i, sheet);
                        if view.requested == Some(i) {
                            view.requested = None;
                        }
                    }
                }
            }
        }
        // Más texto, según llega.
        if let Some(quick) = &mut self.quick
            && let Shown::Text(view) = &mut quick.shown
        {
            let chunks: Vec<extras::TextChunk> = view.loader.as_ref().map(|l| l.ready.try_iter().collect()).unwrap_or_default();
            for chunk in chunks {
                view.append(&chunk.text);
                view.requested = false;
                view.done |= chunk.done;
            }
        }
        // La animación completa sustituye al primer fotograma.
        if let Some(quick) = &mut self.quick
            && let Some(Ok(full)) = quick.later.as_ref().map(|rx| rx.try_recv())
        {
            quick.later = None;
            if let Shown::Frames(still) = std::mem::replace(&mut quick.shown, Shown::Frames(full)) {
                dropped.push(still);
            }
        }
        self.garbage.extend(dropped);
        if let Some(quick) = &mut self.quick
            && let Ok(result) = quick.result.try_recv()
        {
            quick.shown = match result {
                extras::Preview::Pages(pages) => Shown::Pages(pages),
                extras::Preview::Document(doc) => Shown::Document(DocView {
                    pages: vec![None; doc.sizes.len()],
                    doc,
                    scroll: gpui::ScrollHandle::new(),
                    // El hilo empieza por las tres primeras sin que se las pidan.
                    requested: vec![0, 1, 2],
                    keep: (0, 2),
                }),
                extras::Preview::Sheets(book) => Shown::Sheet(SheetView {
                    book,
                    names: None,
                    current: 0,
                    sheets: std::collections::HashMap::new(),
                    requested: None,
                    scroll: gpui::UniformListScrollHandle::new(),
                }),
                extras::Preview::Text(text) => Shown::Text(TextView::new(text, None)),
                extras::Preview::TextFile { first, loader } => Shown::Text(TextView::new(first, Some(loader))),
                extras::Preview::Animation { still, full } => {
                    quick.later = Some(full);
                    Shown::Frames(still)
                }
                extras::Preview::Media(file) => Shown::Media(file, None),
                extras::Preview::Nothing(why) => Shown::Nothing(why),
            };
        }
    }

    /// Lo que llega a un panel desde otros hilos: su listado, los resultados de su búsqueda y los cambios
    /// de su carpeta. Se hace para el panel activo y, en la vista dividida, también para el otro.
    fn poll_pane(&mut self) {
        self.receive_listing();
        // Resultados de la búsqueda, según llegan.
        if let Some(search) = &self.deep {
            let found: Vec<Entry> = search.found.try_iter().collect();
            if !found.is_empty() {
                self.entries.extend(found);
                self.sort_entries();
            }
        }
        self.refresh();
    }

    /// Refresco automático, sin recargar más de unas pocas veces por segundo.
    fn refresh(&mut self) {
        let dirty = self.watch.as_ref().is_some_and(|w| w.dirty.load(Relaxed));
        if !dirty || self.deep.is_some() || self.loading.is_some() {
            return;
        }
        let wait = Duration::from_millis(if self.job.is_some() { 1000 } else { 300 });
        let left = wait.saturating_sub(self.reloaded.elapsed());
        if left.is_zero() {
            if let Some(watch) = &self.watch {
                watch.dirty.store(false, Relaxed);
            }
            self.waiting = false;
            self.load();
        } else if !self.waiting || self.reloaded.elapsed() < Duration::from_millis(20) {
            self.waiting = true;
            let wake = self.wake.clone();
            std::thread::spawn(move || {
                std::thread::sleep(left);
                wake.ping();
            });
        }
    }
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    // Instalar o quitar el "Abrir en Explorador" de las carpetas: solo a petición, en el registro del usuario.
    let register = |commands, tolerant| {
        let result = system::run_registry(commands, tolerant);
        match &result {
            Ok(()) => println!("Hecho."),
            Err(e) => eprintln!("No se pudo: {e}"),
        }
        std::process::exit(i32::from(result.is_err()));
    };
    let exe = std::env::current_exe().unwrap_or_default().display().to_string();
    match args.first().map(String::as_str) {
        Some("--registrar") => register(system::register_commands(&exe, false), false),
        Some("--predeterminado") => register(system::register_commands(&exe, true), false),
        Some("--quitar-registro") => register(system::unregister_commands(), true),
        Some(option @ ("--instalar" | "--actualizar" | "--desinstalar")) => {
            let result = match option {
                "--instalar" => system::install(system::proposed()),
                "--actualizar" => system::update(),
                _ => system::uninstall(),
            };
            match &result {
                Ok(()) => println!("Hecho."),
                Err(e) => eprintln!("No se pudo: {e}"),
            }
            std::process::exit(i32::from(result.is_err()));
        }
        Some("--lanzador") => return launcher::run(),
        // Abierto a mano como TalisFiles-Setup.exe: es el instalador.
        None if exe.to_lowercase().ends_with("setup.exe") => return setup::run(system::product()),
        _ => {}
    }
    // Reabierta tras actualizar: hay que dejar que la anterior guarde su estado y se cierre.
    if let Some(pid) = args.iter().find_map(|a| a.strip_prefix("--despues-de=")?.parse().ok()) {
        system::wait_for(pid);
    }
    // Una sola ventana: si ya hay una abierta, se le pasa la carpeta y esta se cierra.
    // `--nueva-ventana` fuerza una aparte.
    if !args.iter().any(|a| a == "--nueva-ventana") && !system::first_instance() {
        let folder = args.iter().find(|a| !a.starts_with("--")).map_or("", String::as_str);
        if system::forward(folder) {
            return;
        }
    }
    ui::run();
    // Lo extraído de ZIP para abrir o copiar.
    let _ = fs::remove_dir_all(zips::temp_root());
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mover_una_pestana_no_cambia_la_actual() {
        for current in 0..4 {
            for from in 0..4 {
                for to in 0..4 {
                    let mut tabs = vec![0, 1, 2, 3];
                    let tab = tabs.remove(from);
                    tabs.insert(to, tab);
                    assert_eq!(tabs[moved_index(current, from, to)], current, "{current} {from}->{to}");
                }
            }
        }
    }

    #[test]
    fn las_fechas_se_agrupan_de_lo_nuevo_a_lo_viejo() {
        let today = jiff::civil::date(2026, 12, 15);
        let group = |y, m, d| date_group(jiff::civil::date(y, m, d), today);
        let groups = [group(2026, 12, 15), group(2026, 12, 14), group(2026, 12, 9), group(2026, 12, 1), group(2026, 3, 1), group(2025, 12, 31)];
        assert_eq!(groups.map(|g| g.0), [0, 1, 2, 3, 4, 5]);
    }

    #[test]
    fn el_filtro_no_distingue_mayusculas() {
        assert!(name_matches("Informe Anual.docx", "anual") && name_matches("LEEME", "leeme"));
        assert!(name_matches("Año Nuevo", "año") && name_matches("ÑANDÚ", "ñandú"));
        assert!(name_matches("x", "") && !name_matches("ab", "abc") && !name_matches("informe", "anual"));
    }

    #[test]
    fn las_fechas_se_dicen_como_se_hablan() {
        let today = jiff::civil::date(2026, 1, 1);
        let at = |y, m, d| date_label(jiff::civil::datetime(y, m, d, 9, 5, 0, 0), today);
        assert_eq!(at(2026, 1, 1), "Hoy, 09:05");
        assert_eq!(at(2025, 12, 31), "Ayer, 09:05");
        assert_eq!(at(2025, 12, 5), "5 dic 2025");
        assert_eq!(date_label(jiff::civil::datetime(2026, 1, 5, 23, 9, 0, 0), jiff::civil::date(2026, 3, 1)), "5 ene, 23:09");
    }

    #[test]
    fn el_texto_se_parte_en_lineas_tramo_a_tramo() {
        let mut view = TextView::new("uno\r\ndos\n\ntres".into(), None);
        let all = |v: &TextView| (0..v.lines.len()).map(|i| v.line(i).to_owned()).collect::<Vec<_>>();
        assert_eq!(all(&view), ["uno", "dos", "", "tres"]);
        // El siguiente tramo sigue donde acabó el anterior, con otra línea más larga.
        view.append("\ncuatro lineas largas\ncinco\n");
        assert_eq!(all(&view), ["uno", "dos", "", "tres", "", "cuatro lineas largas", "cinco"].map(String::from));
        assert_eq!(view.line(view.longest), "cuatro lineas largas");
    }

    #[test]
    fn cada_panel_conserva_su_carpeta_al_cambiar_de_activo() {
        let (tx, _rx) = futures::channel::mpsc::unbounded();
        let mut app = App::new(Wake(tx));
        // Sin el índice de búsqueda: no hace falta para esto y recorrería el disco.
        app.index = None;
        let first = app.dir();
        app.apply(Action::ToggleSplit);
        assert!(app.other.is_some());
        // Al abrirse, el segundo panel empieza donde estaba el primero.
        app.swap_pane();
        assert_eq!((app.active, app.dir()), (1, first.clone()));
        app.swap_pane();
        // Navegar en el activo no mueve al otro.
        let moved = std::env::temp_dir();
        app.apply(Action::Go(moved.clone()));
        assert_eq!(app.dir(), moved);
        app.swap_pane();
        assert_eq!((app.active, app.dir()), (1, first));
        app.swap_pane();
        assert_eq!((app.active, app.dir()), (0, moved));
        // Cerrar la vista dividida deja un solo panel, el activo.
        app.apply(Action::ToggleSplit);
        assert!(app.other.is_none() && app.active == 0);
    }
}
