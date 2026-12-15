#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod extras;
mod ops;
mod player;
mod theme;
mod ui;
mod zips;

use std::{
    collections::HashSet,
    os::windows::process::CommandExt,
    fs,
    path::{Path, PathBuf},
    sync::{Arc, atomic::Ordering::Relaxed, mpsc},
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
    modified: Option<SystemTime>,
}

impl Entry {
    fn kind(&self) -> String {
        if self.is_dir {
            return "Carpeta de archivos".into();
        }
        match self.path.extension() {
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
            modified: meta.and_then(|m| m.modified().ok()),
            path,
        }
    }
}

// Se llama desde otro hilo: una carpeta de red lenta no congela la ventana.
fn read_entries(dir: &Path) -> std::io::Result<Vec<Entry>> {
    Ok(fs::read_dir(dir)?.filter_map(Result::ok).map(Entry::from).collect())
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

fn format_date(time: Option<SystemTime>) -> String {
    time.and_then(|t| jiff::Timestamp::try_from(t).ok())
        .map(|t| {
            t.to_zoned_datetime(jiff::tz::TimeZone::system())
                .strftime("%d/%m/%Y %H:%M")
                .to_string()
        })
        .unwrap_or_default()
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

enum Shown {
    Loading,
    Pages(Vec<Arc<RenderImage>>),
    Text(String),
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
}

/// Resultado de un trabajo en otro hilo.
#[derive(Default)]
struct Done {
    errors: Vec<String>,
    /// Pares (ruta actual, ruta anterior) que Ctrl+Z puede devolver.
    moved: Vec<(PathBuf, PathBuf)>,
    /// Extraídos de un ZIP, para dejar en el portapapeles o para abrir.
    clipboard: Vec<PathBuf>,
    open: Vec<PathBuf>,
}

/// Lo que pide la interfaz.
#[derive(Clone)]
enum Action {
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
}

struct App {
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
    focus_address: bool,
    search: String,
    /// Los campos de texto se ponen al día al dibujar.
    address_stale: bool,
    clear_search: bool,
    error: Option<String>,
    sort: (Sort, bool),
    show_hidden: bool,
    places: Vec<(Icon, String, PathBuf)>,
    job: Option<(mpsc::Receiver<Done>, Arc<ops::Progress>)>,
    undo: Vec<Vec<(PathBuf, PathBuf)>>,
    grid: bool,
    grid_cols: usize,
    thumbs: extras::Thumbs,
    deep: Option<extras::Search>,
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
    /// Texturas que ya no se usan.
    garbage: Vec<Arc<RenderImage>>,
    copy_text: Option<String>,
    quit: bool,
}

/// Segundos que tarda en salir lo eliminado y en cerrarse su hueco.
const SLIDE: f32 = 0.22;
const COLLAPSE: f32 = 0.18;

fn places() -> Vec<(Icon, String, PathBuf)> {
    let mut list = Vec::new();
    if let Some(home) = std::env::home_dir() {
        list.push((Icon::Symbol(Lucide::House), "Inicio".to_owned(), home.clone()));
        for (symbol, label, folder) in [
            (Lucide::Monitor, "Escritorio", "Desktop"),
            (Lucide::Download, "Descargas", "Downloads"),
            (Lucide::FileText, "Documentos", "Documents"),
            (Lucide::Image, "Imágenes", "Pictures"),
            (Lucide::Music, "Música", "Music"),
            (Lucide::Video, "Vídeos", "Videos"),
        ] {
            let path = home.join(folder);
            if path.is_dir() {
                list.push((Icon::Symbol(symbol), label.to_owned(), path));
            }
        }
    }
    for letter in 'A'..='Z' {
        let drive = PathBuf::from(format!("{letter}:\\"));
        if drive.exists() {
            list.push((Icon::Drive, format!("Disco local ({letter}:)"), drive));
        }
    }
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
        Self {
            tabs: vec![Tab { history: vec![start], pos: 0 }],
            current: 0,
            entries: Vec::new(),
            selected: HashSet::new(),
            anchor: 0,
            cursor: 0,
            scroll_to: None,
            editing_address: false,
            changed: Instant::now(),
            focus_address: false,
            search: String::new(),
            address_stale: true,
            clear_search: false,
            error: None,
            sort: (Sort::Name, true),
            show_hidden: false,
            places: places(),
            job: None,
            dialog: None,
            fading: None,
            dialog_opened: None,
            leaving: None,
            undo: Vec::new(),
            grid: false,
            grid_cols: 1,
            thumbs: extras::Thumbs::new(wake.clone()),
            deep: None,
            watch: None,
            reloaded: Instant::now(),
            waiting: false,
            typed: (String::new(), Instant::now()),
            wake,
            loading: None,
            fresh: true,
            quick: None,
            icon_size: 64.0,
            spring: None,
            garbage: Vec::new(),
            copy_text: None,
            quit: false,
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
        for tab in &self.tabs {
            text += &format!("pestaña={}\n", tab.path().display());
        }
        text
    }

    fn restore(&mut self, saved: &str) {
        let mut tabs = Vec::new();
        let mut current = 0;
        for (key, value) in saved.lines().filter_map(|l| l.split_once('=')) {
            match key {
                "orden" => {
                    let sorts = [Sort::Name, Sort::Date, Sort::Kind, Sort::Size];
                    let (by, asc) = value.split_once(',').unwrap_or_default();
                    let by = by.parse::<usize>().ok().and_then(|i| sorts.get(i));
                    self.sort = (by.copied().unwrap_or(Sort::Name), asc != "0");
                }
                "cuadricula" => self.grid = value == "1",
                "icono" => self.icon_size = value.parse().unwrap_or(64.0f32).clamp(48.0, 192.0),
                "ocultos" => self.show_hidden = value == "1",
                "actual" => current = value.parse().unwrap_or(0),
                // Las carpetas que ya no existen se omiten.
                "pestaña" if Path::new(value).is_dir() => {
                    tabs.push(Tab { history: vec![value.into()], pos: 0 });
                }
                _ => {}
            }
        }
        if !tabs.is_empty() {
            self.current = current.min(tabs.len() - 1);
            self.tabs = tabs;
        }
    }

    fn dir(&self) -> PathBuf {
        self.tabs[self.current].path().to_owned()
    }

    fn load(&mut self) {
        let dir = self.dir();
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
        std::thread::spawn(move || {
            let listed = match zips::split(&dir) {
                Some((zip, inner)) => zips::list(&zip, &inner),
                None => read_entries(&dir),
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
    }

    /// Índices de `entries` que pasan el filtro, en orden de pantalla.
    fn visible(&self) -> Vec<usize> {
        let needle = self.search.to_lowercase();
        (0..self.entries.len())
            .filter(|&i| {
                let e = &self.entries[i];
                (self.show_hidden || !e.hidden) && e.name.to_lowercase().contains(&needle)
            })
            .collect()
    }

    /// Lo seleccionado y visible: nunca se actúa sobre algo oculto por el filtro.
    fn targets(&self) -> Vec<PathBuf> {
        self.visible()
            .into_iter()
            .map(|i| &self.entries[i].path)
            .filter(|p| self.selected.contains(*p))
            .cloned()
            .collect()
    }

    fn navigate(&mut self, path: PathBuf) {
        // shortcut: esta comprobación aún espera al disco; quitarla si molesta en redes lentas.
        if !path.is_dir() && zips::split(&path).is_none() {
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
        } else if let Err(e) = opener::open(&path) {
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
            let errors = step
                .iter()
                .rev()
                .flat_map(|(now, original)| ops::move_back(now, original, progress))
                .collect();
            Done { errors, ..Done::default() }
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
            let _ = tx.send(extras::preview(&target));
            wake.ping();
        });
        // Al pasar de un archivo a otro no se repite la animación.
        let opened = self.quick.as_ref().map_or_else(Instant::now, |q| q.opened);
        self.drop_quick();
        self.quick = Some(Quick { path, result: rx, shown: Shown::Loading, opened, closing: None });
    }

    fn drop_quick(&mut self) {
        match self.quick.take().map(|q| q.shown) {
            Some(Shown::Pages(pages)) => self.garbage.extend(pages),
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

    fn apply(&mut self, action: Action) {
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
                if let Some(parent) = self.dir().parent() {
                    self.navigate(parent.to_owned());
                }
            }
            Action::Reload => {
                self.places = places();
                self.load();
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
            Action::SwitchTab(i) => {
                self.current = i;
                self.reset_view();
            }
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
                self.scroll_to = Some(self.cursor);
            }
            Action::DeepSearch => {
                if !self.search.is_empty() {
                    self.entries.clear();
                    self.selected.clear();
                    self.loading = None;
                    let search =
                        extras::search(self.dir(), &self.search, self.show_hidden, self.wake.clone());
                    self.deep = Some(search);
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
                    self.undo.push(vec![(path.with_file_name(&name), path)]);
                }
                self.report(result);
            }
            Dialog::BulkRename(paths, pattern) => {
                let (done, errors) = ops::bulk_rename(&paths, &pattern);
                if !done.is_empty() {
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
            Dialog::Message(_) | Dialog::Conflict(..) | Dialog::Properties(..) => {}
        }
    }

    /// Recoge lo que terminaron otros hilos.
    fn poll(&mut self) {
        if let Some(done) = self.job.as_ref().and_then(|(rx, _)| rx.try_recv().ok()) {
            self.job = None;
            if !done.moved.is_empty() {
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
        }
        self.receive_listing();
        // Resultados de la búsqueda, según llegan.
        if let Some(search) = &self.deep {
            let found: Vec<Entry> = search.found.try_iter().collect();
            if !found.is_empty() {
                self.entries.extend(found);
                self.sort_entries();
            }
        }
        if let Some(quick) = &mut self.quick
            && let Ok(result) = quick.result.try_recv()
        {
            quick.shown = match result {
                extras::Preview::Pages(pages) => Shown::Pages(pages),
                extras::Preview::Text(text) => Shown::Text(text),
                extras::Preview::Frames(image) => Shown::Frames(image),
                extras::Preview::Media(file) => Shown::Media(file, None),
                extras::Preview::Nothing(why) => Shown::Nothing(why),
            };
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
    ui::run();
    // Lo extraído de ZIP para abrir o copiar.
    let _ = fs::remove_dir_all(zips::temp_root());
}
