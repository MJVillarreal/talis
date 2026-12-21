#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod cloud;
mod config;
mod dupes;
mod extras;
mod filter;
#[cfg(windows)]
mod frame;
#[cfg(not(windows))]
#[path = "frame_linux.rs"]
mod frame;
mod git;
mod sys;
mod index;
mod launcher;
#[cfg(not(windows))]
mod desktop_linux;
mod network;
mod ops;
#[cfg(windows)]
mod recent;
#[cfg(not(windows))]
#[path = "recent_linux.rs"]
mod recent;
mod recycle;
mod screens;
#[cfg(windows)]
mod shellmenu;
#[cfg(not(windows))]
#[path = "shellmenu_linux.rs"]
mod shellmenu;
#[cfg(windows)]
mod system;
#[cfg(not(windows))]
#[path = "system_linux.rs"]
mod system;
mod tags;
#[cfg(windows)]
mod tray;
#[cfg(not(windows))]
#[path = "tray_linux.rs"]
mod tray;
mod ui;
mod usage;
mod vault;
mod vaults;
mod workspaces;
mod zips;

use talis_shared::player::Player;
use talis_shared::{i18n, qr, setup, share, theme, update};
use i18n::{tr, trf};
use std::{
    collections::{HashMap, HashSet},
    fs,
    path::{Path, PathBuf},
    sync::{Arc, Mutex, OnceLock, atomic::{AtomicBool, Ordering::Relaxed}, mpsc},
    time::{Duration, Instant, SystemTime},
};

use extras::Wake;
use gpui::{Modifiers, RenderImage};
use theme::{Icon, Lucide};

const VERSION: &str = env!("CARGO_PKG_VERSION");
const RELEASES: update::Source = update::Source { app: "files", asset: if cfg!(windows) { "TalisFiles-Setup.exe" } else { "TalisFiles-linux-x86_64" }, version: VERSION };

struct Entry {
    path: PathBuf,
    name: String,
    is_dir: bool,
    hidden: bool,
    size: u64,
    /// Whether it is in OneDrive: online only or also here.
    cloud: Option<cloud::State>,
    modified: Option<SystemTime>,
}

impl Entry {
    fn kind(&self) -> String {
        Self::kind_of(&self.path, self.is_dir)
    }

    fn kind_of(path: &Path, is_dir: bool) -> String {
        if is_dir && vaults::named(path) {
            return tr("Vault", "Bóveda").into();
        }
        if is_dir {
            return tr("Folder", "Carpeta").into();
        }
        match path.extension() {
            Some(e) if e.eq_ignore_ascii_case("lnk") => tr("Shortcut", "Acceso directo").into(),
            Some(e) if e.eq_ignore_ascii_case("exe") => tr("Application", "Aplicación").into(),
            Some(e) => trf!("{} File", "Archivo {}", e.to_string_lossy().to_uppercase()),
            None => tr("File", "Archivo").into(),
        }
    }

    fn icon(&self) -> Icon {
        Self::icon_of(&self.path, self.is_dir)
    }

    fn icon_of(path: &Path, is_dir: bool) -> Icon {
        if is_dir {
            return if vaults::named(path) { Icon::Vault } else { Icon::Folder };
        }
        let ext = path.extension().unwrap_or_default();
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
        let path = e.path();
        let meta = e.metadata().ok();
        Entry {
            name: e.file_name().to_string_lossy().into_owned(),
            // Query the disk only for links: the listing already says whether it is a folder.
            is_dir: match &meta {
                Some(m) if !m.file_type().is_symlink() => m.is_dir(),
                _ => path.is_dir(),
            },
            hidden: meta.as_ref().is_some_and(|m| crate::sys::is_hidden(&path, crate::sys::attributes(m))),
            size: meta.as_ref().map_or(0, |m| m.len()),
            cloud: meta.as_ref().and_then(|m| cloud::state(&path, crate::sys::attributes(&m), m.is_dir())),
            modified: meta.and_then(|m| m.modified().ok()),
            path,
        }
    }
}

// Called from another thread: a slow network folder does not freeze the window.
fn read_entries(dir: &Path) -> std::io::Result<Vec<Entry>> {
    Ok(fs::read_dir(dir)?.filter_map(Result::ok).map(Entry::from).collect())
}

/// Which tab is still the current one after moving `from` to `to`.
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
    const ALL: [(Group, &str, &str); 4] = [(Group::None, "None", "Nada"), (Group::Kind, "Type", "Tipo"), (Group::Date, "Date", "Fecha"), (Group::Size, "Size", "Tamaño")];

    /// The group of `e`: its order among the groups and its title.
    fn of(self, e: &Entry, today: jiff::civil::Date) -> (u8, String) {
        let fixed = |rank: u8, name: &str| (rank, name.to_owned());
        match self {
            Group::None => fixed(0, ""),
            Group::Kind => (u8::from(!e.is_dir), e.kind()),
            Group::Size if e.is_dir => fixed(0, tr("Folders", "Carpetas")),
            Group::Size => match e.size {
                s if s >= 1 << 30 => fixed(1, tr("Over 1 GB", "Más de 1 GB")),
                s if s >= 100 << 20 => fixed(2, tr("100 MB to 1 GB", "De 100 MB a 1 GB")),
                s if s >= 1 << 20 => fixed(3, tr("1 to 100 MB", "De 1 a 100 MB")),
                _ => fixed(4, tr("Under 1 MB", "Menos de 1 MB")),
            },
            Group::Date => {
                match e.modified.and_then(local_date) {
                    Some(day) => date_group(day, today),
                    None => fixed(6, tr("No date", "Sin fecha")),
                }
            }
        }
    }
}

fn date_group(day: jiff::civil::Date, today: jiff::civil::Date) -> (u8, String) {
    let week = today.checked_sub(jiff::Span::new().days(6)).unwrap_or(today);
    let (rank, name) = if day >= today {
        (0, tr("Today", "Hoy"))
    } else if today.yesterday().ok() == Some(day) {
        (1, tr("Yesterday", "Ayer"))
    } else if day >= week {
        (2, tr("Last 7 days", "Últimos 7 días"))
    } else if (day.year(), day.month()) == (today.year(), today.month()) {
        (3, tr("This month", "Este mes"))
    } else if day.year() == today.year() {
        (4, tr("This year", "Este año"))
    } else {
        (5, tr("Earlier", "Antes"))
    };
    (rank, name.to_owned())
}

/// `needle` (already lowercase) is in `name`, case-insensitive. It is called for every item on
/// every frame: the usual case (ASCII, or nothing typed) does not allocate.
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

/// The day, in this computer's time.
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

/// "Today, 23:15", "Yesterday, 09:02", "5 Dec, 23:09" and, for other years, "5 Dec 2025".
fn date_label(then: jiff::civil::DateTime, today: jiff::civil::Date) -> String {
    const MONTHS: [(&str, &str); 12] = [("Jan", "ene"), ("Feb", "feb"), ("Mar", "mar"), ("Apr", "abr"), ("May", "may"), ("Jun", "jun"), ("Jul", "jul"), ("Aug", "ago"), ("Sep", "sep"), ("Oct", "oct"), ("Nov", "nov"), ("Dec", "dic")];
    let (date, time) = (then.date(), format!("{:02}:{:02}", then.hour(), then.minute()));
    let (en, es) = MONTHS[date.month() as usize - 1];
    let month = tr(en, es);
    if date == today {
        trf!("Today, {time}", "Hoy, {time}")
    } else if today.yesterday().ok() == Some(date) {
        trf!("Yesterday, {time}", "Ayer, {time}")
    } else if date.year() == today.year() {
        format!("{} {month}, {time}", date.day())
    } else {
        format!("{} {month} {}", date.day(), date.year())
    }
}

fn title(path: &Path) -> String {
    if let Some(folder) = usage_of(path) {
        return trf!("Space: {}", "Espacio: {}", title(&folder));
    }
    // The virtual locations are identified by their English name and shown in the user's language.
    for (id, spanish) in [(THIS_PC, "Este equipo"), (HOME, "Inicio"), (SETTINGS, "Configuración"), (TRASH, "Papelera")] {
        if path == Path::new(id) {
            return tr(id, spanish).to_owned();
        }
    }
    let name = if vaults::named(path) && path.is_dir() { path.file_stem() } else { path.file_name() };
    name.unwrap_or(path.as_os_str())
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
    /// Delete for good what is in the recycle bin.
    Purge(Vec<PathBuf>),
    Message(String),
    /// Source, destination, whether it moves and how many names already exist.
    Conflict(Vec<PathBuf>, PathBuf, bool, usize),
    /// Folder sizes are computed on another thread.
    /// The path, what is counted inside, and the name and attributes as edited.
    Properties(PathBuf, Arc<ops::Progress>, String, u32),
    BulkRename(Vec<PathBuf>, String),
    /// The selected files, offered to a phone while this is open.
    Phone(Arc<share::Server>),
    /// The file, its hash (computed on another thread) and the one pasted to compare.
    Hash(PathBuf, Arc<Hashing>, String),
    /// The text of a problem report, shown before anything is sent.
    Report(String),
    /// Name, password, repeated, and what was wrong.
    NewVault(String, String, String, Option<String>),
    /// The folder to enter, the password typed and what was wrong.
    Unlock(PathBuf, String, Option<String>),
}

#[derive(Default)]
struct Hashing {
    cancel: AtomicBool,
    result: OnceLock<Result<String, String>>,
}

/// What Ctrl+Z can take back.
enum Step {
    /// Pairs (current path, previous path).
    Moved(Vec<(PathBuf, PathBuf)>),
    /// What went to the recycle bin, and when.
    Deleted(Vec<PathBuf>, SystemTime),
    /// What an undone deletion brought back: redoing sends it to the bin again.
    Restored(Vec<PathBuf>),
}

#[derive(Clone, Copy, PartialEq)]
enum Policy {
    Replace,
    Skip,
    KeepBoth,
}

/// A PDF in view: its pages are drawn as needed, and those left far away are dropped.
struct DocView {
    doc: extras::Document,
    /// The image of each page, if loaded.
    pages: Vec<Option<Arc<RenderImage>>>,
    scroll: gpui::ScrollHandle,
    /// Pages already asked of the drawing thread (in order of urgency).
    requested: Vec<usize>,
    /// The pages kept loaded (first, last): what arrives outside them is thrown away.
    keep: (usize, usize),
}

/// A text in view: its lines, and the loader that brings more as you near the end of what is loaded.
struct TextView {
    text: String,
    /// Start and length of each line inside `text`.
    lines: Vec<(u32, u32)>,
    /// Which one is longest (for the width of the horizontal scroll).
    longest: usize,
    loader: Option<extras::TextLoader>,
    /// The next chunk was asked for and has not arrived yet.
    requested: bool,
    /// There is nothing more to read (end of file or memory cap).
    done: bool,
    scroll: gpui::UniformListScrollHandle,
}

/// The most that is loaded of a text file; beyond that, the view is partial.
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

    /// Appends a chunk: the starts of its lines are stored (without the line break).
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

/// A spreadsheet in view: the chosen sheet and those already read.
struct SheetView {
    book: extras::Workbook,
    names: Option<Vec<String>>,
    current: usize,
    sheets: std::collections::HashMap<usize, Arc<extras::Sheet>>,
    /// The sheet asked for and not yet received.
    requested: Option<usize>,
    scroll: gpui::UniformListScrollHandle,
}

enum Shown {
    Loading,
    Sheet(SheetView),
    Pages(Vec<Arc<RenderImage>>),
    Document(DocView),
    Text(TextView),
    /// Animated image.
    Frames(Arc<RenderImage>),
    /// `None` if Windows could not even start a player.
    Media(Option<Film>),
    Nothing(&'static str),
}

/// Video or sound being previewed, and the last picture of it.
struct Film {
    player: Player,
    picture: Option<Arc<RenderImage>>,
}

impl Film {
    fn open(file: &Path) -> Option<Self> {
        let mut player = Player::open(file).ok()?;
        player.play();
        Some(Film { player, picture: None })
    }
}

struct Quick {
    /// To animate the entry and exit.
    opened: Instant,
    closing: Option<Instant>,
    path: PathBuf,
    result: mpsc::Receiver<extras::Preview>,
    shown: Shown,
    /// The full animation of a GIF or WebP, which arrives after its first frame.
    later: Option<mpsc::Receiver<Arc<RenderImage>>>,
}

/// Result of a job on another thread.
#[derive(Default)]
struct Done {
    errors: Vec<String>,
    /// Pairs (current path, previous path) that Ctrl+Z can put back.
    moved: Vec<(PathBuf, PathBuf)>,
    /// What Ctrl+Z put back (from, to): their tags return with them.
    retag: Vec<(PathBuf, PathBuf)>,
    /// How to take back what was just undone (or redone, then `redoing`).
    reverse: Option<Step>,
    redoing: bool,
    /// Extracted from a ZIP, to leave on the clipboard or to open.
    clipboard: Vec<PathBuf>,
    open: Vec<PathBuf>,
}

/// A batch that finished going to the recycle bin: what, since when and how it went.
type Binned = (Vec<PathBuf>, SystemTime, Result<(), String>);

/// What the interface asks for.
#[derive(Clone)]
enum Action {
    /// Download and install the new version, and reopen.
    Update,
    /// See everything that carries the tag of this color.
    ShowTag(usize),
    /// See the recently opened files.
    ShowRecent,
    /// Show or hide "Recent" in the sidebar.
    PinRecent(bool),
    /// Compress into a format other than ZIP (its extension).
    CompressAs(&'static str),
    /// Move a tab (from, to).
    MoveTab(usize, usize),
    /// Pull a tab out into a new window.
    DetachTab(usize),
    GroupBy(Group),
    /// Put (or remove) the tag on the selection.
    Tag(Option<usize>),
    /// The selected images, to this extension.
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
    Redo,
    OpenInTab(PathBuf),
    OpenWith,
    CopyPath,
    Properties,
    SendToPhone,
    VerifyHash,
    FolderProperties,
    ToggleGrid,
    ToggleHidden,
    DeepSearch,
    /// Files with the same content under this folder.
    FindDuplicates(PathBuf),
    /// Selects every duplicate but the oldest of each set.
    SelectCopies,
    CloseDuplicates,
    Type(String),
    Preview,
    Compress,
    /// Runs a Windows menu command (the one with that number).
    ShellInvoke(u32),
    /// Launches a custom command (its `id` in config.toml) with the selection.
    RunCommand(String),
    OpenSettings,
    /// See what takes up the space of a folder.
    ShowUsage(PathBuf),
    /// Go to the folder of something, with it selected.
    Reveal(PathBuf),
    /// Search the whole computer (with the index) and put the cursor in the search box.
    SearchEverywhere,
    /// Switches between searching only here or the whole computer.
    ToggleSearchScope,
    ToggleSearchContents,
    OpenInWindow(PathBuf),
    ExtractHere,
    Pin(PathBuf),
    Unpin(PathBuf),
    /// Moves the first to the position of the second.
    MoveFavorite(PathBuf, PathBuf),
    ResetFavorites,
    ToggleSection(usize),
    /// Opens or closes the split view (two panes, each with its folder, selection and tabs).
    ToggleSplit,
    /// Shows or hides the panel with the preview of the selection.
    TogglePreview,
    AddToTray(Vec<PathBuf>),
    RemoveFromTray(PathBuf),
    ClearTray,
    /// Moves (or copies) what is in the tray to the current folder.
    TrayHere(bool),
    /// Put what is selected in the recycle bin back.
    Restore,
    EmptyTrash,
    NewVault,
    /// Forget the password of the vault that holds the current folder.
    LockVault,
    /// Ask (or stop asking) for the password to enter a folder of a vault.
    AskAgain(PathBuf, bool),
}

/// The state of one pane of the split view. The active pane's lives in the fields of `App`;
/// the other's, here. Switching from one to the other swaps them (`App::swap_pane`).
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
    /// Width its list is drawn at (decides which columns fit).
    view_width: f32,
}

impl Pane {
    /// A freshly opened pane at `dir` (listed when first activated).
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
    /// The other pane of the split view, if open, and which one is in the fields of `App`.
    other: Option<Pane>,
    active: usize,
    /// Width the active pane's list is drawn at.
    view_width: f32,
    tabs: Vec<Tab>,
    current: usize,
    entries: Vec<Entry>,
    selected: HashSet<PathBuf>,
    anchor: usize,
    cursor: usize,
    scroll_to: Option<usize>,
    editing_address: bool,
    /// When the folder in view changed, to animate its entry.
    changed: Instant,
    /// When refresh was pressed, to spin its icon.
    spin: Option<Instant>,
    /// Drives of "This PC", filled from the listing thread.
    volumes: Arc<std::sync::Mutex<Vec<Volume>>>,
    /// What the home page shows of the files opened lately.
    recents: Arc<std::sync::Mutex<Vec<(PathBuf, SystemTime)>>>,
    /// What is in the recycle bin, to restore or delete it.
    trash: Arc<std::sync::Mutex<recycle::Items>>,
    /// Unlocked in this window, by their folder.
    vaults: std::collections::HashMap<PathBuf, vaults::Unlocked>,
    focus_address: bool,
    search: String,
    /// Text inputs are brought up to date when drawing.
    address_stale: bool,
    clear_search: bool,
    error: Option<String>,
    sort: (Sort, bool),
    show_hidden: bool,
    places: Vec<(Icon, String, PathBuf)>,
    /// Folders pinned in Favorites, in order.
    favorites: Vec<PathBuf>,
    /// Last reordering: when and the previous order, to slide the rows.
    reordered: Option<(Instant, Vec<PathBuf>)>,
    /// The disk usage walk, kept while some tab may go back to it.
    usage: Option<usage::Scan>,
    dupes: dupes::Sets,
    /// What to select when the list being loaded arrives.
    reveal: Option<PathBuf>,
    /// Another launch asked this window to come to the front.
    front: bool,
    /// User settings (`config.toml`); reloaded by itself when the file changes.
    config: config::Config,
    config_stamp: Option<SystemTime>,
    config_watch: Option<extras::Watch>,
    look_watch: Option<extras::Watch>,
    /// The settings changed and the interface must apply them (theme, animations...).
    config_applied: bool,
    /// The Windows commands for what was right-clicked, and the shell object that runs them
    /// (it must stay alive until one is chosen).
    shell: Option<shellmenu::ShellMenu>,
    shell_items: Vec<shellmenu::Entry>,
    /// Selection `shell` and `shell_items` were computed for.
    shell_for: Vec<PathBuf>,
    /// Chosen command: run on the next repaint, outside any internal borrow.
    shell_invoke: Option<u32>,
    /// The Windows "New" menu for the folder in view, and its entries (for the background menu).
    shell_new: Option<shellmenu::ShellMenu>,
    shell_new_items: Vec<shellmenu::Entry>,
    shell_new_for: Option<PathBuf>,
    job: Option<(mpsc::Receiver<Done>, Arc<ops::Progress>)>,
    undo: Vec<Step>,
    redo: Vec<Step>,
    grid: bool,
    grid_cols: usize,
    thumbs: extras::Thumbs,
    deep: Option<extras::Search>,
    /// Index of the names of the whole computer (if enabled in the settings).
    tags: tags::Tags,
    index: Option<index::Index>,
    update: Arc<Mutex<update::State>>,
    group: Group,
    hide_recent: bool,
    /// Sidebar sections shown as just their title, as indexes of `SIDEBAR_SECTIONS`.
    folded: [bool; 3],
    /// Folders of the user's own taken out of favorites, newest last: the menu of the section offers them again.
    removed: Vec<PathBuf>,
    /// Window with a single tab pulled out of another: it does not save its state.
    solo: bool,
    /// Git status of each open folder (filled by other threads).
    git: Arc<Mutex<HashMap<PathBuf, Arc<HashMap<String, git::State>>>>>,
    /// A search was made while the index was being built: it must be repeated when ready.
    index_pending: bool,
    /// The search box searches the whole computer instead of this folder.
    search_everywhere: bool,
    /// The search looks inside the files of this folder, not at their names.
    search_contents: bool,
    /// Kind, size and date: what does not pass is not listed.
    filter: filter::Filter,
    focus_search: bool,
    /// When the running search started (to spin the icon in the box).
    search_since: Option<Instant>,
    watch: Option<extras::Watch>,
    reloaded: Instant,
    /// A later refresh is already scheduled.
    waiting: bool,
    typed: (String, Instant),
    wake: Wake,
    /// Folder listing arriving from another thread.
    loading: Option<mpsc::Receiver<std::io::Result<Vec<Entry>>>>,
    /// The next list is of a just opened folder: top and animated.
    fresh: bool,
    quick: Option<Quick>,
    /// Files set aside to move or copy them later, and whether its strip shows.
    tray: Vec<PathBuf>,
    tray_open: bool,
    icon_size: f32,
    /// Folder being hovered while dragging.
    spring: Option<(PathBuf, Instant)>,
    dialog: Option<Dialog>,
    /// Dialog already answered that is closing.
    fading: Option<(Dialog, Instant)>,
    dialog_opened: Option<Instant>,
    /// What is leaving the list before going to the recycle bin.
    leaving: Option<(Vec<PathBuf>, Instant)>,
    /// What leaves is being restored (goes left) instead of deleted.
    restoring: bool,
    /// What is on its way to the recycle bin, on another thread, and where each batch reports back.
    binning: Vec<PathBuf>,
    binned: (mpsc::Sender<Binned>, mpsc::Receiver<Binned>),
    /// Textures no longer used.
    garbage: Vec<Arc<RenderImage>>,
    copy_text: Option<String>,
    quit: bool,
}

/// Seconds it takes for what is deleted to leave and its gap to close.
const SLIDE: f32 = 0.22;
const COLLAPSE: f32 = 0.18;

/// Virtual location with all the drives. Not a real folder.
const THIS_PC: &str = "This PC";

/// The home page: favorites, drives and recent files. Another virtual location.
const HOME: &str = "Home";

fn is_home(path: &Path) -> bool {
    path == Path::new(HOME)
}

/// "5 min ago", "yesterday"...: how long ago something happened.
fn ago(then: SystemTime) -> String {
    let seconds = SystemTime::now().duration_since(then).map_or(0, |d| d.as_secs());
    match seconds {
        0..60 => tr("Just now", "Ahora").to_owned(),
        60..3600 => trf!("{} min ago", "hace {} min", seconds / 60),
        3600..86_400 => trf!("{} h ago", "hace {} h", seconds / 3600),
        86_400..172_800 => tr("Yesterday", "Ayer").to_owned(),
        _ => trf!("{} days ago", "hace {} días", seconds / 86_400),
    }
}

/// Timestamp of the settings file, to know whether it changed.
fn config_stamp() -> Option<SystemTime> {
    fs::metadata(config::file()).and_then(|m| m.modified()).ok()
}

fn is_this_pc(path: &Path) -> bool {
    path == Path::new(THIS_PC)
}

/// The Settings screen: another virtual location, with no folder behind.
const SETTINGS: &str = "Settings";

fn is_settings(path: &Path) -> bool {
    path == Path::new(SETTINGS)
}

/// What takes up the space of a folder: `usage:` and its path, one more location to go to and back from.
const USAGE: &str = "usage:";

fn usage_of(path: &Path) -> Option<PathBuf> {
    path.to_str()?.strip_prefix(USAGE).map(PathBuf::from)
}

fn usage_at(path: &Path) -> PathBuf {
    PathBuf::from(format!("{USAGE}{}", path.display()))
}

/// The recycle bin, also virtual.
const TRASH: &str = "Recycle Bin";

fn is_trash(path: &Path) -> bool {
    path == Path::new(TRASH)
}

/// The recycle bin or something inside it: nothing is copied, moved or created there.
fn in_trash(path: &Path) -> bool {
    is_trash(path) || path.components().any(|c| c.as_os_str().eq_ignore_ascii_case("$Recycle.Bin"))
}

/// Locations that are not real folders.
fn is_virtual(path: &Path) -> bool {
    is_this_pc(path) || is_home(path) || is_settings(path) || is_trash(path) || usage_of(path).is_some()
}

#[derive(Clone)]
struct Volume {
    root: PathBuf,
    name: String,
    total: u64,
    free: u64,
}

/// Drives with their space. May take long on disconnected network drives: call from another thread.
#[cfg(windows)]
fn volumes() -> Vec<Volume> {
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn GetLogicalDrives() -> u32;
        fn GetDriveTypeW(root: *const u16) -> u32;
        fn GetVolumeInformationW(root: *const u16, name: *mut u16, len: u32, a: *mut u32, b: *mut u32, c: *mut u32, fs: *mut u16, fs_len: u32) -> i32;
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
            (_, 2) => tr("Removable drive", "Unidad extraíble").to_owned(),
            (_, 4) => tr("Network drive", "Unidad de red").to_owned(),
            (_, 5) => tr("CD drive", "Unidad de CD").to_owned(),
            _ => tr("Local disk", "Disco local").to_owned(),
        };
        let (total, free) = space(&root);
        list.push(Volume { root, name: format!("{label} ({letter}:)"), total, free });
    }
    list
}

/// Total and free bytes of a drive; 0 without a medium (empty reader).
#[cfg(windows)]
fn space(root: &Path) -> (u64, u64) {
    use std::os::windows::ffi::OsStrExt;
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn GetDiskFreeSpaceExW(root: *const u16, avail: *mut u64, total: *mut u64, free: *mut u64) -> i32;
    }
    let wide: Vec<u16> = root.as_os_str().encode_wide().chain([0]).collect();
    let (mut avail, mut total, mut free) = (0u64, 0u64, 0u64);
    unsafe { GetDiskFreeSpaceExW(wide.as_ptr(), &mut avail, &mut total, &mut free) };
    (total, avail)
}

/// What is mounted and worth a row in the sidebar: local filesystems, each device once (a Btrfs disk with
/// subvolumes is mounted several times; the shortest path stands for all). May take long on a disconnected drive:
/// call from another thread.
#[cfg(not(windows))]
fn volumes() -> Vec<Volume> {
    let text = fs::read_to_string("/proc/self/mountinfo").unwrap_or_default();
    let mut found: Vec<(String, PathBuf, String)> = text
        .lines()
        .filter_map(|line| {
            let (before, after) = line.split_once(" - ")?;
            let fields: Vec<&str> = before.split(' ').collect();
            let (device, point) = (fields.get(2)?, fields.get(4)?.replace("\\040", " "));
            Some(((*device).to_owned(), PathBuf::from(point), after.split(' ').next()?.to_owned()))
        })
        .filter(|(_, point, kind)| index::is_real(kind, point))
        .collect();
    found.sort_by_key(|(_, point, _)| point.as_os_str().len());
    let mut seen = HashSet::new();
    found.retain(|(device, ..)| seen.insert(device.clone()));
    found.sort_by(|a, b| a.1.cmp(&b.1));
    found
        .into_iter()
        .map(|(_, root, _)| {
            let removable = root.starts_with("/run/media") || root.starts_with("/media");
            let label = root.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
            let name = match removable {
                true => format!("{label} ({})", tr("Removable drive", "Unidad extraíble")),
                false => format!("{} ({})", tr("Local disk", "Disco local"), root.display()),
            };
            let (total, free) = space(&root);
            Volume { root, name, total, free }
        })
        .collect()
}

/// Total and free bytes of a filesystem; 0 if it cannot be asked.
#[cfg(not(windows))]
fn space(root: &Path) -> (u64, u64) {
    use std::os::unix::ffi::OsStrExt as _;
    let Ok(path) = std::ffi::CString::new(root.as_os_str().as_bytes()) else { return (0, 0) };
    let mut stats: libc::statvfs = unsafe { std::mem::zeroed() };
    match unsafe { libc::statvfs(path.as_ptr(), &mut stats) } {
        0 => (u64::from(stats.f_blocks) * u64::from(stats.f_frsize), u64::from(stats.f_bavail) * u64::from(stats.f_frsize)),
        _ => (0, 0),
    }
}

/// User folders shown in Favorites by default: symbol, name (English, Spanish) and subfolder of the home.
const KNOWN: [(Lucide, (&str, &str), &str); 7] = [
    (Lucide::User, ("Personal folder", "Carpeta personal"), ""),
    (Lucide::Monitor, ("Desktop", "Escritorio"), "Desktop"),
    (Lucide::Download, ("Downloads", "Descargas"), "Downloads"),
    (Lucide::FileText, ("Documents", "Documentos"), "Documents"),
    (Lucide::Image, ("Pictures", "Imágenes"), "Pictures"),
    (Lucide::Music, ("Music", "Música"), "Music"),
    (Lucide::Video, ("Videos", "Vídeos"), "Videos"),
];

fn known_path(folder: &str) -> Option<PathBuf> {
    let home = std::env::home_dir()?;
    Some(if folder.is_empty() { home } else { home.join(folder) })
}

fn default_favorites() -> Vec<PathBuf> {
    KNOWN.iter().filter_map(|k| known_path(k.2)).filter(|p| p.is_dir()).collect()
}

/// Icon and name of a favorite: the default ones have their own, the rest is a folder.
fn favorite(path: &Path) -> (Icon, String) {
    match KNOWN.iter().find(|k| known_path(k.2).as_deref() == Some(path)) {
        // The personal folder is named as it is on disk.
        Some(k) if k.2.is_empty() => (Icon::Symbol(k.0), title(path)),
        Some(k) => (Icon::Symbol(k.0), tr(k.1.0, k.1.1).to_owned()),
        None => (Entry::icon_of(path, true), title(path)),
    }
}

fn places(favorites: &[PathBuf]) -> Vec<(Icon, String, PathBuf)> {
    // Favorites first (their position in the list is that in `favorites`), then the drives.
    let mut list: Vec<_> = favorites
        .iter()
        .map(|path| {
            let (icon, label) = favorite(path);
            (icon, label, path.clone())
        })
        .collect();
    list.push((Icon::Symbol(Lucide::Computer), title(Path::new(THIS_PC)), PathBuf::from(THIS_PC)));
    for letter in 'A'..='Z' {
        let drive = PathBuf::from(format!("{letter}:\\"));
        if drive.exists() {
            list.push((Icon::Drive, trf!("Local disk ({letter}:)", "Disco local ({letter}:)"), drive));
        }
    }
    list.push((Icon::Symbol(Lucide::Trash2), title(Path::new(TRASH)), PathBuf::from(TRASH)));
    list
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
            recents: Arc::default(),
            trash: Arc::default(),
            vaults: Default::default(),
            focus_address: false,
            search: String::new(),
            address_stale: true,
            clear_search: false,
            error: None,
            sort: (Sort::Date, false),
            show_hidden: config.general.show_hidden,
            places: places(&default_favorites()),
            favorites: default_favorites(),
            reordered: None,
            usage: None,
            dupes: Default::default(),
            reveal: None,
            front: false,
            config_stamp: config_stamp(),
            config_watch: None,
            look_watch: None,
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
            binning: Vec::new(),
            binned: mpsc::channel(),
            undo: Vec::new(),
            redo: Vec::new(),
            grid: config.general.default_view == config::View::Grid,
            grid_cols: 1,
            thumbs: extras::Thumbs::new(wake.clone()),
            other: None,
            active: 0,
            view_width: 800.0,
            deep: None,
            tags: tags::Tags::load(config::file().with_file_name("tags.txt")),
            index: None,
            update: Arc::default(),
            group: Group::None,
            hide_recent: false,
            folded: [false; 3],
            removed: Vec::new(),
            solo: false,
            git: Arc::default(),
            index_pending: false,
            search_everywhere: false,
            search_contents: false,
            filter: filter::Filter::default(),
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
            tray: Vec::new(),
            tray_open: false,
            icon_size: config.general.icon_size,
            spring: None,
            garbage: Vec::new(),
            copy_text: None,
            quit: false,
            config,
        };
        // Watches the settings folder to reload it when the file is edited.
        if let Some(dir) = config::file().parent() {
            let _ = fs::create_dir_all(dir);
            app.config_watch = extras::watch(dir, app.wake.clone());
        }
        theme::write_guides();
        if let Some(text) = theme::load_look() {
            app.dialog = Some(Dialog::Message(text));
        }
        app.look_watch = extras::watch(&theme::folder(), app.wake.clone());
        app
    }

    /// Reloads `config.toml` if it changed. If it is malformed, warns and keeps the previous one.
    fn reload_config_if_changed(&mut self) {
        if self.look_watch.as_ref().is_some_and(|w| w.dirty.swap(false, Relaxed)) {
            if let Some(text) = theme::load_look() {
                self.dialog = Some(Dialog::Message(text));
            }
            self.config_applied = true;
        }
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
                if config.launcher != self.config.launcher {
                    tray::reload_running();
                }
                self.config = config;
                self.config_applied = true;
                self.sync_index();
            }
        }
    }

    /// Saves the settings (for instance from the settings screen) and leaves them applied.
    fn set_config(&mut self, config: config::Config) {
        let launcher = config.launcher != self.config.launcher;
        self.config = config;
        if let Err(e) = self.config.save(&config::file()) {
            self.dialog = Some(Dialog::Message(trf!("Could not save the settings: {e}", "No se pudo guardar la configuración: {e}")));
        }
        // The launcher is another process: it reads the file again.
        if launcher {
            tray::reload_running();
        }
        // Saving changes the file timestamp: it is noted so we do not reload what we just wrote.
        self.config_stamp = config_stamp();
        self.config_applied = true;
        self.sync_index();
    }

    /// The list being viewed instead of the folder, if that is the case.
    fn shown(&self) -> Option<extras::Shown> {
        self.deep.as_ref().and_then(|s| s.shown)
    }

    /// Shows a tag or the recent files as search results: that way everything that can be done
    /// with them (open, copy, delete…) works the same.
    fn show_list(&mut self, shown: extras::Shown) {
        // From the recycle bin (where almost everything is forbidden) we leave first.
        if is_trash(&self.dir()) {
            self.navigate(PathBuf::from(THIS_PC));
        }
        // shortcut: each file is checked on this thread; with thousands tagged it should be done apart.
        let paths = match shown {
            extras::Shown::Tag(color) => self.tags.paths(color),
            extras::Shown::Recent => recent::files(60),
            extras::Shown::Duplicates => return,
        };
        self.entries = paths.into_iter().filter_map(index::entry_for).collect();
        self.selected.clear();
        self.search.clear();
        self.clear_search = true;
        (self.search_everywhere, self.search_contents) = (false, false);
        self.loading = None;
        let mut list = extras::Search::new(mpsc::channel().1);
        list.shown = Some(shown);
        list.done_flag().store(true, Relaxed);
        self.deep = Some(list);
        // Recent files go by when they were opened.
        if shown != extras::Shown::Recent {
            self.sort_entries();
        }
        self.scroll_to = Some(0);
    }

    /// Drops the search index if it was turned off in the settings. Turning it on does not build it:
    /// that happens on the first whole-computer search.
    fn sync_index(&mut self) {
        if self.config.general.search_index {
            return;
        }
        // Off, the list of names does not stay on disk either.
        if let Some(file) = index::cache_file() {
            let _ = fs::remove_file(file);
        }
        if self.index.take().is_some() && self.search_everywhere && self.deep.is_some() {
            self.load();
        }
    }

    /// Searches `self.search` in the whole-computer index and shows the results in the list. Without text
    /// (or without index) it goes back to the folder.
    fn global_search(&mut self) {
        if self.config.general.search_index {
            let wake = self.wake.clone();
            self.index.get_or_insert_with(|| index::Index::start(wake));
        }
        self.index_pending = self.index.as_ref().is_some_and(|i| !i.status().0);
        // shortcut: the index only knows names, so the typed filters narrow what it returns, and filters
        // alone do not search the whole computer.
        let text = filter::Query::parse(&self.search).text;
        let Some(index) = self.index.as_ref().filter(|_| !text.trim().is_empty()) else {
            if self.deep.is_some() {
                self.load();
            }
            return;
        };
        self.entries.clear();
        self.selected.clear();
        self.loading = None;
        self.deep = Some(index.search(&text, self.show_hidden, index::MAX_RESULTS, self.wake.clone()));
        self.search_since = Some(Instant::now());
        self.scroll_to = Some(0);
    }

    /// The built-in action with this name (that of config.toml). `path` is the item it is asked on,
    /// if any; otherwise, the first of the selection.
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
            "send_qr" => Action::SendToPhone,
            "verify_hash" => Action::VerifyHash,
            "folder_properties" => Action::FolderProperties,
            "new_folder" => Action::NewFolder,
            "undo" => Action::Undo,
            "redo" => Action::Redo,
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
            "add_to_tray" => Action::AddToTray(path.map_or_else(|| self.targets(), |p| vec![p.to_path_buf()])),
            "deep_search" => Action::DeepSearch,
            "settings" => Action::OpenSettings,
            "disk_usage" => Action::ShowUsage(self.dir()),
            "search_everywhere" => Action::SearchEverywhere,
            "split_view" => Action::ToggleSplit,
            "preview_panel" => Action::TogglePreview,
            _ => return None,
        })
    }

    /// What must be known of an item to decide which commands and menu entries are offered for it.
    fn subject_for(&self, path: &Path) -> config::Subject {
        let entry = self.entries.iter().find(|e| e.path == path);
        config::Subject {
            is_dir: entry.map_or_else(|| path.is_dir(), |e| e.is_dir),
            extension: path.extension().map(|e| e.to_string_lossy().to_lowercase()).unwrap_or_default(),
            is_archive: zips::is_archive(path),
            pinned: self.favorites.iter().any(|f| f == path),
        }
    }

    /// Launches a custom command with the selection (or the current folder if none).
    fn run_command(&mut self, id: &str) {
        let Some(command) = self.config.command(id).cloned() else {
            return;
        };
        let (selected, dir) = (self.targets(), self.dir());
        let inside_archive = selected.iter().chain([&dir]).any(|p| zips::split(p).is_some());
        if inside_archive || is_virtual(&dir) {
            self.dialog = Some(Dialog::Message(tr("Commands cannot be run inside an archive or in \"This PC\".", "Los comandos no se pueden lanzar dentro de un archivo comprimido ni en «Este equipo».").into()));
            return;
        }
        let launch = config::expand(&command, &selected, &dir);
        let mut process = std::process::Command::new(&launch.program);
        process.args(&launch.args).current_dir(&launch.dir);
        // A console opens its own (otherwise a console program would have nowhere to show); or none.
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt as _;
            const CREATE_NEW_CONSOLE: u32 = 0x10;
            const CREATE_NO_WINDOW: u32 = 0x0800_0000;
            process.creation_flags(if launch.show_window { CREATE_NEW_CONSOLE } else { CREATE_NO_WINDOW });
        }
        if let Err(e) = process.spawn() {
            self.dialog = Some(Dialog::Message(trf!("Could not run \"{}\": {e}", "No se pudo ejecutar «{}»: {e}", command.name)));
        }
    }

    /// The default folders are always offered: only the user's own have to be remembered.
    fn remember_removed(&mut self, path: &Path) {
        if default_favorites().iter().any(|f| f == path) {
            return;
        }
        self.removed.retain(|f| f != path);
        self.removed.push(path.to_path_buf());
        if self.removed.len() > 8 {
            self.removed.remove(0);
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
            "sort={sort},{}\ngrid={}\nhidden={}\ncurrent={}\n",
            u8::from(self.sort.1),
            u8::from(self.grid),
            u8::from(self.show_hidden),
            self.current
        );
        text += &format!("icon_size={}\n", self.icon_size);
        text += &format!("group={}\n", Group::ALL.iter().position(|g| g.0 == self.group).unwrap_or(0));
        for tab in &self.tabs {
            text += &format!("tab={}\n", tab.path().display());
        }
        if self.hide_recent {
            text += "recent=0\n";
        }
        for (name, folded) in config::SIDEBAR_SECTIONS.iter().zip(self.folded) {
            if folded {
                text += &format!("folded={name}\n");
            }
        }
        for path in &self.removed {
            text += &format!("removed={}\n", path.display());
        }
        for path in &self.tray {
            text += &format!("tray={}\n", path.display());
        }
        text += "favorites=1\n";
        for path in &self.favorites {
            text += &format!("favorite={}\n", path.display());
        }
        text
    }

    fn restore(&mut self, saved: &str) {
        let mut tabs = Vec::new();
        let mut current = 0;
        let mut favorites: Option<Vec<PathBuf>> = None;
        for (key, value) in saved.lines().filter_map(|l| l.split_once('=')) {
            match key {
                "sort" => {
                    let sorts = [Sort::Name, Sort::Date, Sort::Kind, Sort::Size];
                    let (by, asc) = value.split_once(',').unwrap_or_default();
                    let by = by.parse::<usize>().ok().and_then(|i| sorts.get(i));
                    self.sort = (by.copied().unwrap_or(Sort::Name), asc != "0");
                }
                "grid" => self.grid = value == "1",
                "recent" => self.hide_recent = value == "0",
                "folded" => {
                    if let Some(i) = config::SIDEBAR_SECTIONS.iter().position(|s| *s == value) {
                        self.folded[i] = true;
                    }
                }
                "removed" if Path::new(value).is_dir() => self.removed.push(value.into()),
                "group" => self.group = value.parse().ok().and_then(|i: usize| Group::ALL.get(i)).map_or(Group::None, |g| g.0),
                "icon_size" => self.icon_size = value.parse().unwrap_or(64.0f32).clamp(48.0, 192.0),
                "hidden" => self.show_hidden = value == "1",
                // Its presence marks the list as the user's own, even if empty.
                "favorites" => {
                    favorites.get_or_insert_with(Vec::new);
                }
                "favorite" if Path::new(value).is_dir() => favorites.get_or_insert_with(Vec::new).push(value.into()),
                "tray" if Path::new(value).exists() => self.tray.push(value.into()),
                "current" => current = value.parse().unwrap_or(0),
                // Folders that no longer exist are skipped.
                "tab" if Path::new(value).is_dir() || is_home(Path::new(value)) => {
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

    /// A folder passed as an argument (`talis-files.exe C:\x`) opens in a new tab.
    fn open_arg(&mut self) {
        let arg = std::env::args_os().skip(1).find(|a| !a.to_string_lossy().starts_with("--"));
        let solo = std::env::args_os().any(|a| a == "--solo");
        let Some(mut path) = arg.map(PathBuf::from).filter(|p| p.exists() || (solo && is_virtual(p))) else {
            return;
        };
        // A file: its folder, with it selected.
        if path.is_file() && let Some(folder) = path.parent().map(Path::to_owned) {
            self.reveal = Some(std::mem::replace(&mut path, folder));
        }
        if solo {
            (self.tabs, self.solo) = (Vec::new(), true);
        }
        self.tabs.push(Tab { history: vec![path], pos: 0 });
        self.current = self.tabs.len() - 1;
    }

    /// Swaps the active pane with the other: what was "the current one" gets stored and vice versa.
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

    /// Something just created by Windows (the "New ▸"): shown, selected and its name asked.
    fn rename_new(&mut self, path: PathBuf) {
        if path.parent() != Some(self.dir().as_path()) {
            return; // the folder changed meanwhile
        }
        self.load();
        self.selected.clear();
        self.selected.insert(path.clone());
        self.dialog = Some(Dialog::Rename(path.clone(), title(&path)));
    }

    /// Asks Windows for the "New" menu of the current folder, if the background menu carries it.
    fn refresh_new_menu(&mut self) {
        let dir = self.dir();
        let wanted = self.config.menu.background.iter().any(|e| e == config::NEW) && !is_virtual(&dir) && zips::split(&dir).is_none();
        if !wanted {
            (self.shell_new, self.shell_new_for) = (None, None);
            self.shell_new_items.clear();
            return;
        }
        // It is the same for the whole folder: no need to ask on each right click.
        if self.shell_new.is_some() && self.shell_new_for.as_ref() == Some(&dir) {
            return;
        }
        self.shell_new = shellmenu::ShellMenu::new_menu(&dir);
        self.shell_new_items = self.shell_new.as_ref().map(shellmenu::ShellMenu::entries).unwrap_or_default();
        self.shell_new_for = Some(dir);
    }

    /// Asks Windows for its menu commands for the selection. Inside an archive there are none.
    fn refresh_shell(&mut self) {
        let targets = self.targets();
        if targets == self.shell_for && self.shell.is_some() {
            return;
        }
        self.shell_for = targets.clone();
        let real = targets.first().is_some_and(|p| zips::split(p).is_none() && vaults::split(p).is_none());
        self.shell = if real { shellmenu::ShellMenu::new(&targets) } else { None };
        self.shell_items = self.shell.as_ref().map(shellmenu::ShellMenu::entries).unwrap_or_default();
    }

    /// Name and space of the drives, without waiting (the sidebar paints it).
    fn refresh_volumes(&self) {
        let (disks, wake) = (self.volumes.clone(), self.wake.clone());
        std::thread::spawn(move || {
            let found = volumes();
            *disks.lock().unwrap() = found;
            wake.ping();
        });
    }

    /// The Windows commands for a drive (BitLocker, Format, Eject, Properties...).
    fn refresh_drive_shell(&mut self, root: &Path) {
        self.shell_for = vec![root.to_owned()];
        self.shell = shellmenu::ShellMenu::new(&self.shell_for);
        self.shell_items = self.shell.as_ref().map(shellmenu::ShellMenu::entries).unwrap_or_default();
    }

    /// Folders other launches sent to this window: each one in a new tab.
    fn receive_opened(&mut self) {
        for text in system::take_inbox() {
            // A request to the program itself ("--quit-if-idle"), not a folder: with a window open it does not apply.
            if text.starts_with("--") {
                continue;
            }
            self.front = true;
            let mut path = PathBuf::from(text.trim().trim_matches('"'));
            let file = path.is_file().then(|| path.clone());
            if file.is_some() {
                path.pop();
            }
            if path.is_dir() {
                self.tabs.push(Tab { history: vec![path], pos: 0 });
                self.current = self.tabs.len() - 1;
                self.reset_view();
                self.reveal = file;
            }
        }
    }

    fn dir(&self) -> PathBuf {
        self.tabs[self.current].path().to_owned()
    }

    fn load(&mut self) {
        let dir = self.dir();
        let shown = self.tabs.iter().any(|t| t.history.iter().any(|p| usage_of(p).is_some()));
        if !shown && self.other.is_none() {
            self.usage = None;
        }
        if let Some(target) = usage_of(&dir) {
            if !self.usage.as_ref().is_some_and(|s| target.starts_with(&s.root)) {
                let wake = self.wake.clone();
                self.usage = Some(usage::Scan::start(target, move || wake.ping()));
            }
            (self.deep, self.loading, self.error, self.watch) = (None, None, None, None);
            self.entries.clear();
            self.selected.clear();
            self.address_stale = true;
            return;
        }
        if is_settings(&dir) {
            // There is no folder to list.
            (self.deep, self.loading, self.error) = (None, None, None);
            self.entries.clear();
            self.selected.clear();
            self.address_stale = true;
            return;
        }
        // Deleting or restoring from the duplicates keeps them on screen.
        if self.shown() == Some(extras::Shown::Duplicates) {
            self.entries.retain(|e| e.path.exists());
            self.selected.retain(|p| p.exists());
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
        let recents = self.recents.clone();
        let bin = self.trash.clone();
        if let Some((root, inner)) = vaults::split(&dir) {
            // It is all in memory: no thread needed.
            let _ = tx.send(self.vault_list(&dir, &root, &inner));
            self.wake.ping();
            return;
        }
        if !is_virtual(&dir) {
            // Apart from the listing: the folder shows without waiting for Git.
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
            } else if is_home(&dir) {
                *disks.lock().unwrap() = volumes();
                *recents.lock().unwrap() = recent::timed(12);
                Ok(Vec::new())
            } else {
                match zips::split(&dir) {
                    Some((zip, inner)) => zips::list(&zip, &inner),
                    None => read_entries(&dir),
                }
            };
            // If the folder already changed, there is nobody to receive it.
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
            self.error = Some(trf!("Cannot open the folder: {e}", "No se puede abrir la carpeta: {e}"));
            Vec::new()
        });
        // What is still going to the bin does not come back to the list meanwhile.
        if !self.binning.is_empty() {
            self.entries.retain(|e| !self.binning.contains(&e.path));
        }
        self.selected.retain(|p| self.entries.iter().any(|e| &e.path == p));
        self.sort_entries();
        if std::mem::take(&mut self.fresh) {
            self.changed = Instant::now();
            self.scroll_to = Some(0);
        }
        if let Some(path) = self.reveal.take() {
            if let Some(row) = self.visible().iter().position(|&i| self.entries[i].path == path) {
                (self.anchor, self.cursor, self.scroll_to) = (row, row, Some(row));
                self.selected.insert(path);
            }
        }
    }

    /// How what is seen gets grouped: only the list of a folder (not icons nor results).
    fn grouping(&self) -> Group {
        if self.grid || self.deep.is_some() { Group::None } else { self.group }
    }

    fn sort_entries(&mut self) {
        // Duplicates arrive set by set and stay that way.
        if self.shown() == Some(extras::Shown::Duplicates) {
            return;
        }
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
        // Folders first, except by date: there the newest goes on top, whatever it is.
        if by != Sort::Date {
            self.entries.sort_by_key(|e| !e.is_dir);
        }
        let group = self.grouping();
        if group != Group::None {
            let today = local_date(SystemTime::now()).unwrap_or_default();
            // Stable: within each group the previous order is kept.
            self.entries.sort_by_cached_key(|e| group.of(e, today));
        }
    }

    /// Indices of `entries` that pass the filter, in screen order.
    fn visible(&self) -> Vec<usize> {
        // Results of looking inside files need not have the text in their name.
        let query = filter::Query::parse(&self.search);
        let needle = if self.search_contents { String::new() } else { query.text.to_lowercase() };
        let now = SystemTime::now();
        (0..self.entries.len())
            .filter(|&i| {
                let e = &self.entries[i];
                (self.show_hidden || !e.hidden)
                    && name_matches(&e.name, &needle)
                    && query.allows(&e.name, e.is_dir, e.size, e.modified, now)
                    && self.filter.allows(&e.name, e.is_dir, e.size, e.modified, now)
            })
            .collect()
    }

    /// What is selected and visible: never act on something hidden by the filter.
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
        // The path of a file typed in the address bar opens it; an archive is browsed as a folder.
        let vaulted = vaults::split(&path).is_some();
        if !vaulted && path.is_file() && zips::split(&path).is_none() {
            return self.open(path);
        }
        // A locked vault asks first: the window stays where it is until the password is right.
        if let Some((root, inner)) = vaults::split(&path)
            && self.vault_needs_password(&root, &inner)
        {
            self.dialog = Some(Dialog::Unlock(path, String::new(), None));
            return;
        }
        // shortcut: this check still waits for the disk; remove it if it bothers on slow networks.
        if !vaulted && !is_virtual(&path) && !path.is_dir() && zips::split(&path).is_none() {
            self.error = Some(trf!("The folder does not exist: {}", "No existe la carpeta: {}", path.display()));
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
        self.deep = None;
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
        if vaults::split(&path).is_some_and(|(_, inner)| !inner.is_empty()) {
            if self.entries.iter().any(|e| e.path == path && e.is_dir) {
                return self.navigate(path);
            }
            let extractor = self.extractor();
            return self.spawn_job(move |_| match extractor.extract(&path) {
                Some(Ok(file)) => Done { open: vec![file], ..Done::default() },
                Some(Err(e)) => Done { errors: vec![e.to_string()], ..Done::default() },
                None => Done::default(),
            });
        }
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
            self.dialog = Some(Dialog::Message(trf!("Could not open: {e}", "No se pudo abrir: {e}")));
        }
    }

    fn report(&mut self, result: Result<(), impl std::fmt::Display>) {
        if let Err(e) = result {
            self.dialog = Some(Dialog::Message(e.to_string()));
        }
        self.load();
    }

    /// ZIPs are read-only; warns and returns `true` if the folder is inside one.
    fn read_only(&mut self, dir: &Path) -> bool {
        if usage_of(dir).is_some() {
            return true;
        }
        if in_trash(dir) {
            self.dialog = Some(Dialog::Message(tr("In the recycle bin you can only restore or delete. To send something there, press Del.", "En la papelera solo se puede restaurar o eliminar. Para mandar algo ahí, usa Supr.").to_owned()));
            return true;
        }
        let zipped = zips::split(dir).is_some();
        if zipped {
            let why = tr("Inside a ZIP you can only view and copy.", "Dentro de un ZIP solo se puede ver y copiar.");
            self.dialog = Some(Dialog::Message(why.to_owned()));
        }
        zipped
    }

    /// Asks for confirmation if some name already exists at the destination.
    fn transfer_to(&mut self, sources: Vec<PathBuf>, dir: PathBuf, cut: bool) {
        if self.job.is_some() || sources.is_empty() {
            return;
        }
        if let Some((root, inner)) = vaults::split(&dir) {
            return self.vault_receive(sources, root, inner, cut);
        }
        if self.read_only(&dir) {
            return;
        }
        let clashes = sources.iter().filter(|s| ops::conflict(s, &dir).is_some()).count();
        if clashes > 0 {
            self.dialog = Some(Dialog::Conflict(sources, dir, cut, clashes));
        } else {
            self.run_transfer(sources, dir, cut, Policy::KeepBoth);
        }
    }

    /// Copy and move run on a thread so the window does not freeze.
    fn run_transfer(&mut self, sources: Vec<PathBuf>, dir: PathBuf, cut: bool, policy: Policy) {
        let extractor = self.extractor();
        self.spawn_job(move |progress| {
            progress.say(if cut { tr("Moving", "Moviendo") } else { tr("Copying", "Copiando") });
            for src in &sources {
                ops::measure(src, progress);
            }
            let mut done = Done::default();
            for original in &sources {
                if progress.cancel.load(Relaxed) {
                    break;
                }
                // What comes from a ZIP is extracted and copied: it is never "moved".
                let zipped = zips::split(original)
                    .is_some_and(|(_, inner)| !inner.as_os_str().is_empty());
                // Out of a vault a decrypted copy is made, and the vault keeps its own.
                let (src, cut) = if let Some(copy) = extractor.extract(original) {
                    match copy {
                        Ok(copy) => (&copy.clone(), false),
                        Err(e) => {
                            done.errors.push(format!("{}: {e}", title(original)));
                            continue;
                        }
                    }
                } else if zipped {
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
                        // What is replaced goes to the recycle bin, it is not destroyed.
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

    /// Something new was done: what had been undone can no longer be redone.
    fn record(&mut self, step: Step) {
        self.redo.clear();
        self.undo.push(step);
    }

    /// Takes back the last step, or with `redoing` the last one taken back.
    fn undo(&mut self, redoing: bool) {
        // What is still leaving the list goes to the bin first: it is what gets undone.
        if !self.restoring {
            self.finish_delete();
        }
        // Until the bin finishes there is nothing to take back yet: undoing would reach the step before.
        if self.job.is_some() || !self.binning.is_empty() {
            return;
        }
        let stack = if redoing { &mut self.redo } else { &mut self.undo };
        let Some(step) = stack.pop() else {
            return;
        };
        self.spawn_job(move |progress| {
            progress.say(if redoing { tr("Redoing", "Rehaciendo") } else { tr("Undoing", "Deshaciendo") });
            let mut done = Done { redoing, ..Done::default() };
            match step {
                Step::Moved(pairs) => {
                    let mut back = Vec::new();
                    for (now, original) in pairs.iter().rev() {
                        let errors = ops::move_back(now, original, progress);
                        if errors.is_empty() {
                            done.retag.push((now.clone(), original.clone()));
                            back.push((original.clone(), now.clone()));
                        }
                        done.errors.extend(errors);
                    }
                    done.reverse = (!back.is_empty()).then_some(Step::Moved(back));
                }
                Step::Deleted(paths, since) => {
                    done.errors = recycle::undo_delete(&paths, since);
                    // Only if all came back: otherwise redoing could bin something else found there.
                    done.reverse = done.errors.is_empty().then_some(Step::Restored(paths));
                }
                Step::Restored(paths) => {
                    let since = SystemTime::now();
                    let mut binned = Vec::new();
                    for path in paths {
                        match trash::delete(&path) {
                            Ok(()) => binned.push(path),
                            Err(e) => done.errors.push(format!("{}: {e}", title(&path))),
                        }
                    }
                    done.reverse = (!binned.is_empty()).then_some(Step::Deleted(binned, since));
                }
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

    fn open_with(&mut self, path: &Path) {
        // rundll32 takes the rest of the line as a path; it goes through no console.
        #[cfg(windows)]
        let spawned = {
            use std::os::windows::process::CommandExt as _;
            std::process::Command::new("rundll32.exe").raw_arg(format!("shell32.dll,OpenAs_RunDLL {}", path.display())).spawn()
        };
        // No desktop has a chooser a program can call: the default one opens it.
        #[cfg(not(windows))]
        let spawned = opener::open(path).map_err(std::io::Error::other);
        if let Err(e) = spawned {
            self.dialog = Some(Dialog::Message(trf!("Could not open: {e}", "No se pudo abrir: {e}")));
        }
    }

    fn rename_to(&mut self, path: PathBuf, name: &str) {
        if let Some((root, inner)) = vaults::split(&path).filter(|(_, inner)| !inner.is_empty()) {
            return self.vault_rename(root, inner, name);
        }
        // shortcut: any running job blocks renaming a folder, not only one copying into it; refining it needs the job's destination.
        if self.job.is_some() && path.is_dir() {
            self.dialog = Some(Dialog::Message(tr("A copy is in progress: wait for it to finish before renaming a folder.", "Hay una copia en curso: para renombrar una carpeta hay que esperar a que termine.").into()));
            return;
        }
        let mut name = name.to_owned();
        if vaults::named(&path) && path.is_dir() {
            // The extension is hidden, so it is not typed; and an open vault holds its folder.
            if !vaults::named(Path::new(&name)) {
                name = format!("{name}.{}", vaults::EXTENSION);
            }
            if self.vaults.contains_key(&path) {
                self.vault_lock(vec![path.clone()]);
            }
        }
        let name = name.as_str();
        let result = ops::rename(&path, name);
        if result.is_ok() {
            self.tags.moved(&path, &path.with_file_name(name));
            self.record(Step::Moved(vec![(path.with_file_name(name), path)]));
        }
        self.report(result);
    }

    fn show_properties(&mut self, path: PathBuf) {
        let progress = Arc::new(ops::Progress::default());
        let (counter, target, wake) = (progress.clone(), path.clone(), self.wake.clone());
        std::thread::spawn(move || {
            ops::measure(&target, &counter);
            wake.ping();
        });
        let name = title(&path);
        let marks = fs::metadata(&path).map_or(0, |m| crate::sys::marks(&path, &m));
        self.dialog = Some(Dialog::Properties(path, progress, name, marks));
    }

    fn verify_hash(&mut self, path: PathBuf) {
        let hashing = Arc::new(Hashing::default());
        let (job, target, wake) = (hashing.clone(), path.clone(), self.wake.clone());
        std::thread::spawn(move || {
            let _ = job.result.set(ops::sha256(&target, &job.cancel).map_err(|e| e.to_string()));
            wake.ping();
        });
        // A hash already on the clipboard is compared without pasting it.
        let copied = extras::clipboard_text().and_then(|t| ops::find_sha256(&t)).unwrap_or_default();
        self.dialog = Some(Dialog::Hash(path, hashing, copied));
    }

    /// Preview of the only selected item, read on another thread.
    fn show_quick(&mut self) {
        let [path] = &self.targets()[..] else {
            return;
        };
        let (path, wake) = (path.clone(), self.wake.clone());
        let (tx, rx) = mpsc::channel();
        let target = path.clone();
        let extractor = self.extractor();
        std::thread::spawn(move || {
            // What is in a vault is previewed from a temporary copy, deleted when it locks.
            let target = match extractor.extract(&target) {
                Some(Ok(copy)) => copy,
                _ => target,
            };
            let _ = tx.send(extras::preview(&target, &wake));
            wake.ping();
        });
        // Going from one file to another does not repeat the animation.
        let opened = self.quick.as_ref().map_or_else(Instant::now, |q| q.opened);
        self.drop_quick();
        self.quick = Some(Quick { path, result: rx, shown: Shown::Loading, opened, closing: None, later: None });
    }

    fn drop_quick(&mut self) {
        match self.quick.take().map(|q| q.shown) {
            Some(Shown::Pages(pages)) => self.garbage.extend(pages),
            Some(Shown::Document(view)) => self.garbage.extend(view.pages.into_iter().flatten()),
            Some(Shown::Frames(image)) => self.garbage.push(image),
            Some(Shown::Media(Some(film))) => self.garbage.extend(film.picture),
            _ => {}
        }
    }

    fn close_quick(&mut self) {
        if let Some(quick) = &mut self.quick
            && quick.closing.is_none()
        {
            quick.closing = Some(Instant::now());
            if let Shown::Media(Some(film)) = &mut quick.shown {
                film.player.pause();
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

    /// Inside the recycle bin you only look, browse, restore and delete: the rows point to Windows'
    /// internal files. `false` if the action must not follow its normal path.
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
            | Action::Redo
            | Action::Open
            | Action::Activate(_)
            | Action::OpenWith
            | Action::CopyPath
            | Action::Properties
            | Action::SendToPhone
            | Action::VerifyHash
            | Action::FolderProperties
            | Action::AddToTray(_)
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

    /// What is selected in the recycle bin (or the items in `paths`).
    fn trash_items(&self, paths: &[PathBuf]) -> Vec<trash::TrashItem> {
        let items = self.trash.lock().unwrap();
        paths.iter().filter_map(|p| items.get(p).cloned()).collect()
    }

    fn apply(&mut self, action: Action) {
        if is_trash(&self.dir()) && !self.allowed_in_trash(&action) {
            return;
        }
        let vaulted = vaults::split(&self.dir());
        if vaulted.is_some() && !self.allowed_in_vault(&action) {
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
            Action::NewVault => self.dialog = Some(Dialog::NewVault(String::new(), String::new(), String::new(), None)),
            Action::LockVault => {
                if let Some((root, _)) = vaulted {
                    self.vault_lock(vec![root]);
                }
            }
            Action::AskAgain(folder, ask) => self.vault_ask(&folder, ask),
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
                if let Some(folder) = usage_of(&dir) {
                    self.navigate(folder.parent().map_or_else(|| PathBuf::from(THIS_PC), usage_at));
                } else if !is_virtual(&dir) {
                    // From a drive root you go up to "This PC".
                    self.navigate(dir.parent().map_or_else(|| PathBuf::from(THIS_PC), Path::to_path_buf));
                }
            }
            Action::Reload => {
                self.places = places(&self.favorites);
                self.refresh_volumes();
                self.spin = Some(Instant::now());
                if usage_of(&self.dir()).is_some() {
                    self.usage = None;
                }
                self.load();
            }
            Action::OpenInWindow(path) => {
                let spawned = std::env::current_exe().and_then(|exe| std::process::Command::new(exe).arg("--new-window").arg(path).spawn());
                if let Err(e) = spawned {
                    self.dialog = Some(Dialog::Message(trf!("Could not open: {e}", "No se pudo abrir: {e}")));
                }
            }
            Action::ShellInvoke(id) => self.shell_invoke = Some(id),
            Action::RunCommand(id) => self.run_command(&id),
            Action::OpenSettings => self.navigate(PathBuf::from(SETTINGS)),
            Action::ShowUsage(folder) => self.navigate(usage_at(&folder)),
            Action::Reveal(path) => {
                if let Some(parent) = path.parent() {
                    self.navigate(parent.to_path_buf());
                    self.reveal = Some(path);
                }
            }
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
                        std::process::Command::new(exe).args(["--new-window", "--solo"]).arg(self.tabs[i].path()).spawn()
                    });
                    match spawned {
                        Ok(_) => self.apply(Action::CloseTab(i)),
                        Err(e) => self.dialog = Some(Dialog::Message(trf!("Could not open: {e}", "No se pudo abrir: {e}"))),
                    }
                }
            }
            Action::Update => {
                let release = match &*self.update.lock().unwrap() {
                    update::State::Ready(release) | update::State::Failed(release, _) => release.clone(),
                    _ => return,
                };
                // With a copy in progress it cannot restart.
                if self.job.is_some() || !self.binning.is_empty() {
                    return;
                }
                *self.update.lock().unwrap() = update::State::Working(update::Stage::Downloading(0));
                let (state, wake) = (self.update.clone(), self.wake.clone());
                std::thread::spawn(move || {
                    let next = match update::apply(&release, |stage| {
                        *state.lock().unwrap() = update::State::Working(stage);
                        wake.ping();
                    }) {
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
                    self.dialog = Some(Dialog::Message(trf!("Could not save the tag: {e}", "No se pudo guardar la etiqueta: {e}")));
                }
                // If a tag is being viewed, what loses it leaves the list.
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
                    progress.say(tr("Converting", "Convirtiendo"));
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
                        // Cancelling is not an error to report.
                        if !progress.cancel.load(Relaxed) {
                            done.errors.push(format!("{}: {e}", title(what)));
                        }
                    };
                    if extract {
                        progress.say(tr("Extracting", "Extrayendo"));
                        for archive in items.iter().filter(|p| zips::is_archive(p)) {
                            if let Err(e) = zips::extract_all(archive, progress) {
                                fail(archive, e);
                            }
                        }
                    } else {
                        progress.say(tr("Compressing", "Comprimiendo"));
                        let name = match items.as_slice() {
                            [one] if one.is_dir() => title(one),
                            [one] => one.file_stem().map_or_else(|| title(one), |s| s.to_string_lossy().into_owned()),
                            _ => tr("Archive", "Archivo").to_owned(),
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
                self.removed.retain(|f| f != &path);
                if !self.favorites.contains(&path) {
                    self.favorites.push(path);
                }
                self.places = places(&self.favorites);
            }
            Action::ToggleSection(i) => self.folded[i] = !self.folded[i],
            Action::Unpin(path) => {
                self.remember_removed(&path);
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
                for path in self.favorites.clone() {
                    self.remember_removed(&path);
                }
                self.favorites = default_favorites();
                self.removed.retain(|f| !self.favorites.contains(f));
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
                let shown = i == self.current;
                self.tabs.remove(i);
                if i < self.current || self.current == self.tabs.len() {
                    self.current -= 1;
                }
                // Closing another one leaves the view as it is.
                if shown {
                    self.reset_view();
                }
            }
            // Already on that tab: the view and its animation do not restart.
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
                    if vaulted.is_some() {
                        let extractor = self.extractor();
                        self.spawn_job(move |_| {
                            let mut done = Done::default();
                            for target in &targets {
                                match extractor.extract(target) {
                                    Some(Ok(file)) => done.clipboard.push(file),
                                    Some(Err(e)) => done.errors.push(e.to_string()),
                                    None => {}
                                }
                            }
                            done
                        });
                    } else if zips::split(&self.dir()).is_some() {
                        // The clipboard needs real files: they are extracted first.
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
            Action::Undo => self.undo(false),
            Action::Redo => self.undo(true),
            Action::OpenInTab(path) => {
                self.tabs.push(Tab { history: vec![path], pos: 0 });
                self.current = self.tabs.len() - 1;
                self.reset_view();
            }
            Action::OpenWith => {
                if let [one] = self.targets().as_slice() {
                    self.open_with(one);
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
            Action::SendToPhone => {
                self.dialog = Some(match share::start(self.targets()) {
                    Ok(server) => Dialog::Phone(Arc::new(server)),
                    Err(e) => Dialog::Message(trf!("Could not share: {e}", "No se pudo compartir: {e}")),
                });
            }
            Action::VerifyHash => {
                if let Some(file) = self.targets().into_iter().next() {
                    self.verify_hash(file);
                }
            }
            Action::ToggleHidden => self.show_hidden = !self.show_hidden,
            Action::ToggleGrid => {
                self.grid = !self.grid;
                self.sort_entries();
                self.scroll_to = Some(self.cursor);
            }
            Action::AddToTray(files) => {
                for file in files {
                    if !self.tray.contains(&file) {
                        self.tray.push(file);
                    }
                }
                self.tray_open = true;
            }
            Action::RemoveFromTray(file) => self.tray.retain(|f| *f != file),
            Action::ClearTray => self.tray.clear(),
            Action::TrayHere(copy) => {
                let dir = self.dir();
                let items: Vec<PathBuf> = self.tray.iter().filter(|f| f.exists() && f.parent() != Some(&dir)).cloned().collect();
                if !is_virtual(&dir) {
                    self.transfer_to(items, dir, !copy);
                }
            }
            Action::TogglePreview => {
                let mut config = self.config.clone();
                config.layout.preview = !config.layout.preview;
                self.set_config(config);
            }
            Action::ToggleSplit => {
                if self.other.is_some() {
                    self.other = None;
                    self.active = 0;
                } else {
                    // The second pane starts in the same folder as the first.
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
            Action::ToggleSearchContents => {
                self.search_contents = !self.search_contents;
                self.search_everywhere &= !self.search_contents;
                if self.deep.is_some() {
                    self.load();
                }
            }
            Action::ToggleSearchScope => {
                self.search_everywhere = !self.search_everywhere;
                self.search_contents &= !self.search_everywhere;
                if self.search_everywhere {
                    self.global_search();
                } else if self.deep.is_some() {
                    self.load();
                }
            }
            Action::FindDuplicates(folder) => {
                self.navigate(folder.clone());
                if self.dir() == folder && folder.is_dir() {
                    self.entries.clear();
                    self.selected.clear();
                    (self.loading, self.search_everywhere, self.search_contents) = (None, false, false);
                    self.deep = Some(dupes::find(folder, self.show_hidden, self.dupes.clone(), self.wake.clone()));
                    self.search_since = Some(Instant::now());
                }
            }
            Action::SelectCopies => {
                let sets = self.dupes.clone();
                let Ok(sets) = sets.lock() else { return };
                // The first visible of each set stays: never all the copies of a file.
                let mut kept = HashSet::new();
                self.selected = self
                    .visible()
                    .into_iter()
                    .map(|i| &self.entries[i].path)
                    .filter(|path| sets.get(*path).is_some_and(|set| !kept.insert(*set)))
                    .cloned()
                    .collect();
            }
            Action::CloseDuplicates => {
                self.deep = None;
                self.reset_view();
            }
            Action::DeepSearch if self.search_everywhere => self.global_search(),
            Action::DeepSearch => {
                if !self.search.is_empty() {
                    self.entries.clear();
                    self.selected.clear();
                    self.loading = None;
                    let search =
                        extras::search(self.dir(), &self.search, self.search_contents, self.show_hidden, self.wake.clone());
                    self.deep = Some(search);
                    self.search_since = Some(Instant::now());
                }
            }
            // With a video or audio open, Space pauses; Escape closes it.
            Action::Preview => match &mut self.quick {
                Some(quick) if quick.closing.is_none() => match &mut quick.shown {
                    Shown::Media(Some(film)) => film.player.toggle(),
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
                } else if !targets.is_empty() && vaulted.is_none() {
                    self.dialog = Some(Dialog::BulkRename(targets, "{name}".to_owned()));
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
                    self.finish_delete(); // in case another was still leaving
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
                let free = ops::free_name(&self.dir(), tr("New folder", "Nueva carpeta"), true);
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

    /// Sends to the recycle bin what finished leaving.
    fn finish_delete(&mut self) {
        let Some((paths, _)) = self.leaving.take() else {
            return;
        };
        if std::mem::take(&mut self.restoring) {
            let items = self.trash_items(&paths);
            self.entries.retain(|e| !paths.contains(&e.path));
            self.selected.retain(|p| !paths.contains(p));
            self.spawn_job(move |progress| {
                progress.say(tr("Restoring", "Restaurando"));
                Done { errors: recycle::restore(items), ..Done::default() }
            });
            return;
        }
        // Removed right now: with thousands of files the bin takes seconds, and the window does not wait.
        self.entries.retain(|e| !paths.contains(&e.path));
        self.selected.retain(|p| !paths.contains(p));
        self.binning.extend(paths.iter().cloned());
        let (done, wake) = (self.binned.0.clone(), self.wake.clone());
        std::thread::spawn(move || {
            let since = SystemTime::now();
            let result = trash::delete_all(&paths).map_err(|e| e.to_string());
            let _ = done.send((paths, since, result));
            wake.ping();
        });
    }

    fn receive_binned(&mut self) {
        while let Ok((paths, since, result)) = self.binned.1.try_recv() {
            self.binning.retain(|p| !paths.contains(p));
            // Also brings back what could not go.
            self.report(result);
            // Also after an error: part of them may have gone.
            let before = self.favorites.len();
            self.favorites.retain(|f| f.exists() || !paths.iter().any(|p| f.starts_with(p)));
            if self.favorites.len() != before {
                self.places = places(&self.favorites);
            }
            self.record(Step::Deleted(paths, since));
        }
    }

    /// What was answered in a dialog. `accept` is "OK"; `policy`, the choice for repeated names.
    /// With neither, it was cancelled.
    fn resolve(&mut self, accept: bool, policy: Option<Policy>) {
        let Some(dialog) = self.dialog.take() else {
            return;
        };
        self.fading = Some((dialog.clone(), Instant::now()));
        self.dialog_opened = None;
        if let Dialog::Properties(path, progress, name, marks) = &dialog {
            // It stops counting if closed before finishing.
            progress.cancel.store(true, Relaxed);
            if let (true, Ok(meta)) = (accept, fs::metadata(path)) {
                // Attributes first: they go by the old path.
                if crate::sys::marks(path, &meta) != *marks {
                    let result = ops::set_attributes(path, *marks);
                    self.report(result);
                }
                // Where hiding is a dot in the name, the switch adds or takes it off (a dot typed by hand stays).
                let mut name = name.clone();
                if !cfg!(windows) && (*marks & 0x2 != 0) != crate::sys::is_hidden(path, 0) {
                    name = match *marks & 0x2 != 0 {
                        true => format!(".{name}"),
                        false => name.trim_start_matches('.').to_owned(),
                    };
                }
                if path.file_name().is_some() && name != title(path) {
                    self.rename_to(path.clone(), &name);
                }
            }
            return;
        }
        if let (Some(policy), Dialog::Conflict(sources, dir, cut, _)) = (policy, &dialog) {
            self.run_transfer(sources.clone(), dir.clone(), *cut, policy);
            return;
        }
        match &dialog {
            Dialog::Phone(server) => server.stop(),
            Dialog::Hash(_, hashing, _) => hashing.cancel.store(true, Relaxed),
            _ => {}
        }
        if !accept {
            // Without the password there is nothing to see there.
            if matches!(&dialog, Dialog::Unlock(target, ..) if *target == self.dir()) {
                self.apply(Action::Back);
            }
            return;
        }
        match dialog {
            Dialog::NewVault(name, password, repeat, _) => self.vault_create(name, password, repeat),
            Dialog::Unlock(target, password, _) => self.vault_unlock(target, password),
            Dialog::Rename(path, name) => self.rename_to(path, &name),
            Dialog::Report(text) => {
                // The whole report goes by the clipboard (the address of the form has a limit) and the form opens.
                self.copy_text = Some(text.clone());
                let url = talis_shared::log::issue_url("juanigarciadev/talis", &format!("Talis Files {}: ", VERSION), &text);
                if let Err(e) = opener::open(url) {
                    self.dialog = Some(Dialog::Message(trf!("Could not open the browser: {e}", "No se pudo abrir el navegador: {e}")));
                }
            }
            Dialog::BulkRename(paths, pattern) => {
                let (done, errors) = ops::bulk_rename(&paths, &pattern);
                if !done.is_empty() {
                    for (now, before) in &done {
                        self.tags.moved(before, now);
                    }
                    self.record(Step::Moved(done));
                }
                if !errors.is_empty() {
                    self.dialog = Some(Dialog::Message(errors.join("\n")));
                }
                self.load();
            }
            Dialog::NewFolder(name) => {
                let dir = self.dir();
                match vaults::split(&dir) {
                    Some((root, inner)) => self.vault_new_folder(root, inner, &name),
                    None => self.report(ops::new_folder(&dir, &name)),
                }
            }
            Dialog::Delete(paths) => {
                if let Some((root, _)) = vaults::split(&self.dir()) {
                    return self.vault_delete(root, &paths);
                }
                // An open vault holds its folder.
                let open: Vec<PathBuf> = paths.iter().filter(|p| self.vaults.contains_key(*p)).cloned().collect();
                if !open.is_empty() {
                    self.vault_lock(open);
                }
                self.finish_delete(); // in case another was still leaving
                self.leaving = Some((paths, Instant::now()));
            }
            Dialog::Purge(paths) => {
                let items = self.trash_items(&paths);
                if self.job.is_none() {
                    self.spawn_job(move |progress| {
                        progress.say(tr("Deleting", "Eliminando"));
                        Done { errors: recycle::purge(items), ..Done::default() }
                    });
                }
            }
            Dialog::Message(_) | Dialog::Conflict(..) | Dialog::Properties(..) | Dialog::Phone(_) | Dialog::Hash(..) => {}
        }
    }

    /// Collects what other threads finished.
    fn poll(&mut self) {
        self.reload_config_if_changed();
        self.receive_opened();
        self.receive_binned();
        if self.index_pending && self.index.as_ref().is_some_and(|i| i.status().0) {
            self.index_pending = false;
            if self.search_everywhere && !self.search.trim().is_empty() {
                self.global_search();
            }
        }
        if let Some(done) = self.job.as_ref().and_then(|(rx, _)| rx.try_recv().ok()) {
            self.job = None;
            if let Some(step) = done.reverse {
                if done.redoing { self.undo.push(step) } else { self.redo.push(step) }
            }
            for (from, to) in &done.retag {
                self.tags.moved(from, to);
            }
            if !done.moved.is_empty() {
                for (now, before) in &done.moved {
                    self.tags.moved(before, now);
                }
                self.record(Step::Moved(done.moved));
            }
            if !done.clipboard.is_empty() {
                if let Err(e) = extras::clipboard_set(&done.clipboard, false) {
                    self.dialog = Some(Dialog::Message(e));
                }
            }
            for file in &done.open {
                if let Err(e) = opener::open(file) {
                    self.dialog = Some(Dialog::Message(trf!("Could not open: {e}", "No se pudo abrir: {e}")));
                }
            }
            let errors = done.errors;
            if !errors.is_empty() {
                let mut text = errors[..errors.len().min(10)].join("\n");
                if errors.len() > 10 {
                    text += &match errors.len() - 10 {
                        1 => tr("\n…and 1 more warning.", "\n…y 1 aviso más.").to_owned(),
                        more => trf!("\n…and {more} more warnings.", "\n…y {more} avisos más."),
                    };
                }
                self.dialog = Some(Dialog::Message(text));
            }
            self.load();
            // What was copied or moved may have reached the other pane's folder.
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
        // The pages of a PDF, as its thread draws them.
        let mut dropped = Vec::new();
        if let Some(quick) = &mut self.quick
            && let Shown::Document(view) = &mut quick.shown
        {
            for (index, image) in view.doc.ready.try_iter() {
                // If it was scrolled far away already, what arrives late is thrown away (and does not stay in memory).
                if (view.keep.0..=view.keep.1).contains(&index) && index < view.pages.len() {
                    dropped.extend(view.pages[index].replace(image));
                } else {
                    dropped.push(image);
                }
            }
        }
        // Spreadsheets, as they are read.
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
        // More text, as it arrives.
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
        // The full animation replaces the first frame.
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
                    // The thread starts with the first three without being asked.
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
                extras::Preview::Media(file) => Shown::Media(Film::open(&file)),
                extras::Preview::Nothing(why) => Shown::Nothing(why),
            };
        }
    }

    /// What reaches a pane from other threads: its listing, its search results and the changes of its
    /// folder. Done for the active pane and, in split view, for the other one too.
    fn poll_pane(&mut self) {
        self.receive_listing();
        // Search results, as they arrive.
        if let Some(search) = &self.deep {
            let found: Vec<Entry> = search.found.try_iter().collect();
            if !found.is_empty() {
                self.entries.extend(found);
                self.sort_entries();
            }
        }
        self.refresh();
    }

    /// Automatic refresh, without reloading more than a few times a second.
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
    talis_shared::gpu::lean_vulkan();
    let args: Vec<String> = std::env::args().skip(1).collect();
    // Add or remove "Open in Explorer" on folders: only on request, in the user's registry.
    #[cfg(windows)]
    let register = |commands, tolerant| {
        let result = system::run_registry(commands, tolerant);
        match &result {
            Ok(()) => println!("Done."),
            Err(e) => eprintln!("Failed: {e}"),
        }
        std::process::exit(i32::from(result.is_err()));
    };
    #[cfg(windows)]
    let exe = std::env::current_exe().unwrap_or_default().display().to_string();
    #[cfg(windows)]
    let exe_name = exe.to_lowercase();
    match args.first().map(String::as_str) {
        #[cfg(windows)]
        Some("--register") => register(system::register_commands(&exe, false), false),
        #[cfg(windows)]
        Some("--set-default") => register(system::register_commands(&exe, true), false),
        #[cfg(windows)]
        Some("--unregister") => register(system::unregister_commands(), true),
        // Make this the program that opens folders, or give that back.
        #[cfg(not(windows))]
        Some(option @ ("--set-default" | "--unset-default")) => {
            let result = system::set_default_explorer(option == "--set-default");
            match &result {
                Ok(()) => println!("Done."),
                Err(e) => eprintln!("Failed: {e}"),
            }
            std::process::exit(i32::from(result.is_err()));
        }
        #[cfg(not(windows))]
        Some("--setup") => return setup::run(system::product()),
        Some(option @ ("--install" | "--update" | "--uninstall")) => {
            let result = match option {
                "--install" => system::install(system::proposed()),
                "--update" => system::update(),
                _ => system::uninstall(),
            };
            match &result {
                Ok(()) => println!("Done."),
                Err(e) => eprintln!("Failed: {e}"),
            }
            std::process::exit(i32::from(result.is_err()));
        }
        Some("--launcher") => return launcher::run(),
        // For a shortcut set by hand in a desktop without the portal.
        #[cfg(not(windows))]
        Some("--toggle-launcher") => return if !tray::send("open") { launcher::run() },
        // Resident without a window: if the program is already running there is nothing to do.
        Some("--background") => {
            if system::first_instance() {
                ui::run(true);
            }
            return;
        }
        // Opened by hand as TalisFiles-Setup.exe: it is the installer.
        #[cfg(windows)]
        None if exe_name.ends_with("setup.exe") => return setup::run(system::product()),
        _ => {}
    }
    // Reopened after updating: the previous one must save its state and close first.
    if let Some(pid) = args.iter().find_map(|a| a.strip_prefix("--after=")?.parse().ok()) {
        system::wait_for(pid);
    }
    // A single window: if one is already open, the folder is passed to it and this one closes.
    // `--new-window` forces a separate one.
    if !args.iter().any(|a| a == "--new-window") && !system::first_instance() {
        let folder = args.iter().find(|a| !a.starts_with("--")).map_or("", String::as_str);
        if system::forward(folder) {
            return;
        }
    }
    if let Some(dir) = config::file().parent() {
        talis_shared::log::init(dir);
    }
    ui::run(false);
    // What was extracted from ZIPs to open or copy.
    let _ = fs::remove_dir_all(zips::temp_root());
    let _ = fs::remove_dir_all(vaults::temp_root());
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn moving_a_tab_keeps_the_current_one() {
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
    fn dates_group_newest_first() {
        let today = jiff::civil::date(2026, 12, 15);
        let group = |y, m, d| date_group(jiff::civil::date(y, m, d), today);
        let groups = [group(2026, 12, 15), group(2026, 12, 14), group(2026, 12, 9), group(2026, 12, 1), group(2026, 3, 1), group(2025, 12, 31)];
        assert_eq!(groups.map(|g| g.0), [0, 1, 2, 3, 4, 5]);
    }

    #[test]
    fn the_filter_ignores_case() {
        assert!(name_matches("Annual Report.docx", "annual") && name_matches("README", "readme"));
        assert!(name_matches("Año Nuevo", "año") && name_matches("ÑANDÚ", "ñandú"));
        assert!(name_matches("x", "") && !name_matches("ab", "abc") && !name_matches("report", "annual"));
    }

    #[test]
    fn dates_read_naturally() {
        let today = jiff::civil::date(2026, 1, 1);
        let at = |y, m, d| date_label(jiff::civil::datetime(y, m, d, 9, 5, 0, 0), today);
        assert_eq!(at(2026, 1, 1), format!("{}, 09:05", tr("Today", "Hoy")));
        assert_eq!(at(2025, 12, 31), format!("{}, 09:05", tr("Yesterday", "Ayer")));
        assert_eq!(at(2025, 12, 5), format!("5 {} 2025", tr("Dec", "dic")));
        assert_eq!(date_label(jiff::civil::datetime(2026, 1, 5, 23, 9, 0, 0), jiff::civil::date(2026, 3, 1)), format!("5 {}, 23:09", tr("Jan", "ene")));
    }

    #[test]
    fn text_splits_into_lines_chunk_by_chunk() {
        let mut view = TextView::new("one\r\ntwo\n\nthree".into(), None);
        let all = |v: &TextView| (0..v.lines.len()).map(|i| v.line(i).to_owned()).collect::<Vec<_>>();
        assert_eq!(all(&view), ["one", "two", "", "three"]);
        // The next chunk goes on where the previous one ended, with a longer line.
        view.append("\nfour long long lines\nfive\n");
        assert_eq!(all(&view), ["one", "two", "", "three", "", "four long long lines", "five"].map(String::from));
        assert_eq!(view.line(view.longest), "four long long lines");
    }

    #[test]
    fn each_pane_keeps_its_folder() {
        let (tx, _rx) = futures::channel::mpsc::unbounded();
        let mut app = App::new(Wake(tx));
        // Without the search index: not needed for this and it would walk the disk.
        app.index = None;
        let first = app.dir();
        app.apply(Action::ToggleSplit);
        assert!(app.other.is_some());
        // On opening, the second pane starts where the first was.
        app.swap_pane();
        assert_eq!((app.active, app.dir()), (1, first.clone()));
        app.swap_pane();
        // Navigating in the active one does not move the other.
        let moved = std::env::temp_dir();
        app.apply(Action::Go(moved.clone()));
        assert_eq!(app.dir(), moved);
        app.swap_pane();
        assert_eq!((app.active, app.dir()), (1, first));
        app.swap_pane();
        assert_eq!((app.active, app.dir()), (0, moved));
        // Closing the split view leaves a single pane, the active one.
        app.apply(Action::ToggleSplit);
        assert!(app.other.is_none() && app.active == 0);
    }

    #[test]
    fn the_recycle_bin_does_not_block() {
        let root = std::env::temp_dir().join(format!("talis-binning-{}", std::process::id()));
        fs::create_dir_all(&root).unwrap();
        let file = root.join("gone.txt");
        fs::write(&file, "x").unwrap();
        let (tx, _rx) = futures::channel::mpsc::unbounded();
        let mut app = App::new(Wake(tx));
        app.index = None;
        app.leaving = Some((vec![file.clone()], Instant::now()));
        app.finish_delete();
        assert_eq!(app.binning, [file.clone()]);
        // Nothing to undo until the bin answers.
        app.undo(false);
        assert!(app.job.is_none() && app.undo.is_empty());
        let start = Instant::now();
        while !app.binning.is_empty() {
            assert!(start.elapsed() < Duration::from_secs(30));
            std::thread::sleep(Duration::from_millis(5));
            app.receive_binned();
        }
        assert!(!file.exists() && app.undo.len() == 1);
        // Taken back out, so the test leaves nothing in the bin.
        let Some(Step::Deleted(paths, since)) = app.undo.pop() else { panic!() };
        assert!(recycle::undo_delete(&paths, since).is_empty() && file.exists());
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn a_removed_favorite_of_ones_own_is_remembered() {
        let (tx, _rx) = futures::channel::mpsc::unbounded();
        let mut app = App::new(Wake(tx));
        app.removed.clear();
        for i in 0..10 {
            app.remember_removed(Path::new(&format!("mine{i}")));
        }
        app.remember_removed(Path::new("mine5"));
        assert_eq!((app.removed.len(), app.removed.last().unwrap().as_path()), (8, Path::new("mine5")));
        // The default ones are always in the menu: they take no room here.
        for path in default_favorites() {
            app.remember_removed(&path);
        }
        assert_eq!(app.removed.len(), 8);
    }

    #[test]
    fn what_is_saved_is_read_back() {
        let (tx, _rx) = futures::channel::mpsc::unbounded();
        let mut app = App::new(Wake(tx));
        app.index = None;
        app.favorites = vec![std::env::temp_dir()];
        (app.grid, app.show_hidden, app.hide_recent, app.icon_size) = (true, true, true, 96.0);
        (app.folded, app.removed) = ([true, false, true], vec![std::env::temp_dir()]);
        let saved = app.state();
        app.favorites.clear();
        (app.folded, app.removed) = ([false; 3], Vec::new());
        (app.grid, app.show_hidden, app.hide_recent, app.icon_size) = (false, false, false, 64.0);
        app.restore(&saved);
        assert_eq!(app.state(), saved);
    }
}
