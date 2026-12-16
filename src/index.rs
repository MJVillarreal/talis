//! Index of the names of the whole computer, for instant search.
//!
//! Fixed drives are walked in the background (several threads) and only names are kept, each one
//! once, in two text blocks: the original and a lowercase one. The index is saved to disk:
//! next time it is ready at once while the drives are walked again. Searching means
//! scanning that second block in parallel, without touching the disk. What is shown is checked again
//! on disk, so a file deleted since the last walk does not show in the results.
//!
//! Between one walk and the next (every 15 minutes) drive changes are listened to, so what was just
//! created or renamed shows at once. No administrator permissions needed.

use std::{
    collections::{HashMap, HashSet},
    fs,
    io::{self, Write as _},
    os::windows::fs::MetadataExt as _,
    path::{Path, PathBuf},
    sync::{
        Arc, Mutex, RwLock,
        atomic::{AtomicBool, AtomicU64, Ordering::Relaxed},
        mpsc,
    },
    time::{Duration, Instant},
};

use notify::Watcher as _;

use crate::{Entry, extras};

const NO_PARENT: u32 = u32::MAX;
const DIR: u8 = 1;
const HIDDEN: u8 = 2;

/// How often the computer is walked again.
const REFRESH: Duration = Duration::from_secs(15 * 60);

#[derive(Clone, Copy)]
struct Item {
    parent: u32,
    name: u32,
    lower: u32,
    name_len: u16,
    lower_len: u16,
    flags: u8,
}

#[derive(Default)]
pub struct Data {
    items: Vec<Item>,
    names: String,
    lower: String,
    /// Only while building: where each name already is.
    seen: HashMap<Box<str>, (u32, u32, u16)>,
}

/// Header of the saved index; changes if the format changes.
const MAGIC: &[u8; 8] = b"EXPIDX01";
/// What each item takes in the file.
const RECORD: usize = 17;

fn lowered(name: &str) -> String {
    if name.is_ascii() { name.to_ascii_lowercase() } else { name.to_lowercase() }
}

impl Data {
    fn push(&mut self, name: &str, parent: u32, flags: u8) -> u32 {
        let id = self.items.len() as u32;
        let name_len = name.len().min(u16::MAX as usize) as u16;
        let (at, lower_at, lower_len) = match self.seen.get(name) {
            Some(&found) => found,
            None => {
                let at = (self.names.len() as u32, self.lower.len() as u32);
                self.names.push_str(name);
                let lower = lowered(name);
                // If it is already lowercase, it is not stored twice (`lower_len` 0 means "it is the same").
                let lower_len = if lower == name { 0 } else { lower.len().min(u16::MAX as usize) as u16 };
                if lower_len > 0 {
                    self.lower.push_str(&lower);
                }
                self.seen.insert(name.into(), (at.0, at.1, lower_len));
                (at.0, at.1, lower_len)
            }
        };
        self.items.push(Item { parent, name: at, lower: lower_at, name_len, lower_len, flags });
        id
    }

    /// When done building: what was only needed for that is dropped.
    fn compact(&mut self) {
        self.seen = HashMap::new();
        self.items.shrink_to_fit();
        self.names.shrink_to_fit();
        self.lower.shrink_to_fit();
    }

    /// Writes it to `path`, first aside so a half-written file is never left.
    pub fn save(&self, path: &Path) -> io::Result<()> {
        if let Some(dir) = path.parent() {
            fs::create_dir_all(dir)?;
        }
        let part = path.with_extension(format!("{}.part", std::process::id()));
        let mut out = io::BufWriter::new(fs::File::create(&part)?);
        out.write_all(MAGIC)?;
        for size in [self.items.len(), self.names.len(), self.lower.len()] {
            out.write_all(&(size as u64).to_le_bytes())?;
        }
        for item in &self.items {
            for n in [item.parent, item.name, item.lower] {
                out.write_all(&n.to_le_bytes())?;
            }
            for n in [item.name_len, item.lower_len] {
                out.write_all(&n.to_le_bytes())?;
            }
            out.write_all(&[item.flags])?;
        }
        out.write_all(self.names.as_bytes())?;
        out.write_all(self.lower.as_bytes())?;
        out.into_inner()?.sync_all()?;
        fs::rename(part, path)
    }

    /// Reads a saved index. `None` if missing or inconsistent: the file could be damaged.
    pub fn load(path: &Path) -> Option<Data> {
        let bytes = fs::read(path).ok()?;
        let rest = bytes.strip_prefix(MAGIC.as_slice())?;
        let (sizes, rest) = rest.split_at_checked(24)?;
        let size = |i: usize| usize::try_from(u64::from_le_bytes(sizes[i * 8..i * 8 + 8].try_into().unwrap())).ok();
        let (count, names_len, lower_len) = (size(0)?, size(1)?, size(2)?);
        let (table, rest) = rest.split_at_checked(count.checked_mul(RECORD)?)?;
        let (names, lower) = rest.split_at_checked(names_len)?;
        if lower.len() != lower_len {
            return None;
        }
        let names = String::from_utf8(names.to_vec()).ok()?;
        let lower = String::from_utf8(lower.to_vec()).ok()?;
        let mut items = Vec::with_capacity(count);
        for (i, r) in table.chunks_exact(RECORD).enumerate() {
            let long = |at: usize| u32::from_le_bytes(r[at..at + 4].try_into().unwrap());
            let short = |at: usize| u16::from_le_bytes(r[at..at + 2].try_into().unwrap());
            let item = Item { parent: long(0), name: long(4), lower: long(8), name_len: short(12), lower_len: short(14), flags: r[16] };
            // The parent always comes first (so there are no cycles) and names fall inside their text.
            let parent = item.parent == NO_PARENT || (item.parent as usize) < i;
            let name = names.get(item.name as usize..item.name as usize + item.name_len as usize);
            let low = item.lower_len == 0 || lower.get(item.lower as usize..item.lower as usize + item.lower_len as usize).is_some();
            if !parent || name.is_none() || !low {
                return None;
            }
            items.push(item);
        }
        Some(Data { items, names, lower, seen: HashMap::new() })
    }

    pub fn len(&self) -> usize {
        self.items.len()
    }

    fn name(&self, id: u32) -> &str {
        let item = &self.items[id as usize];
        &self.names[item.name as usize..item.name as usize + item.name_len as usize]
    }

    fn lower_name(&self, item: &Item) -> &str {
        match item.lower_len {
            0 => &self.names[item.name as usize..item.name as usize + item.name_len as usize],
            len => &self.lower[item.lower as usize..item.lower as usize + len as usize],
        }
    }

    /// The full path of an item, climbing its parents.
    pub fn path(&self, id: u32) -> PathBuf {
        let mut parts = Vec::new();
        let mut at = id;
        while at != NO_PARENT {
            parts.push(self.name(at));
            at = self.items[at as usize].parent;
        }
        parts.reverse();
        let mut path = parts.join("\\");
        // "C:" alone is the current directory of that drive: the root takes its backslash.
        if parts.len() == 1 {
            path.push('\\');
        }
        PathBuf::from(path)
    }

    fn hidden_inherited(&self, id: u32) -> bool {
        let mut at = id;
        while at != NO_PARENT {
            let item = &self.items[at as usize];
            if item.flags & HIDDEN != 0 {
                return true;
            }
            at = item.parent;
        }
        false
    }

    /// The items whose name contains all the words (case-insensitive). A word with
    /// `\` is looked up in the whole path. Returns at most `limit`, best first.
    pub fn query(&self, text: &str, hidden: bool, limit: usize, stop: &AtomicBool) -> Vec<u32> {
        let (names, paths) = words(text);
        if names.is_empty() && paths.is_empty() {
            return Vec::new();
        }
        // With many matches, ranking (those starting with the word first) is done over
        // a larger set than the one finally shown.
        let keep = limit.saturating_mul(4).max(1000);
        let threads = std::thread::available_parallelism().map_or(2, usize::from).clamp(1, 8);
        let chunk = self.items.len().div_ceil(threads).max(1);
        let mut found: Vec<u32> = std::thread::scope(|scope| {
            let workers: Vec<_> = (0..threads)
                .map(|t| {
                    let (names, paths) = (&names, &paths);
                    scope.spawn(move || {
                        let (from, to) = (t * chunk, ((t + 1) * chunk).min(self.items.len()));
                        let mut out = Vec::new();
                        for i in from..to {
                            if i % 8192 == 0 && stop.load(Relaxed) {
                                break;
                            }
                            let item = &self.items[i];
                            let lower = self.lower_name(item);
                            if !names.iter().all(|w| lower.contains(w.as_str())) {
                                continue;
                            }
                            if !hidden && item.flags & HIDDEN != 0 {
                                continue;
                            }
                            if !paths.is_empty() {
                                let full = self.path(i as u32).to_string_lossy().to_lowercase();
                                if !paths.iter().all(|w| full.contains(w.as_str())) {
                                    continue;
                                }
                            }
                            if !hidden && self.hidden_inherited(item.parent) {
                                continue;
                            }
                            out.push(i as u32);
                            if out.len() >= keep {
                                break;
                            }
                        }
                        out
                    })
                })
                .collect();
            workers.into_iter().flat_map(|w| w.join().unwrap_or_default()).collect()
        });
        // Best first: those starting with the first word, then the shortest names.
        let first = names.first().cloned().unwrap_or_default();
        found.sort_by_key(|&id| {
            let lower = self.lower_name(&self.items[id as usize]);
            (!lower.starts_with(first.as_str()), lower.len(), id)
        });
        found.truncate(limit);
        found
    }
}

/// What was typed, lowercased: the words looked up in the name and those (with `\`) in the path.
fn words(text: &str) -> (Vec<String>, Vec<String>) {
    text.to_lowercase().split_whitespace().map(|w| w.replace('/', "\\")).partition(|w| !w.contains('\\'))
}

/// What was created or renamed since the last walk.
type Fresh = Arc<Mutex<HashSet<PathBuf>>>;

/// Cap on what is remembered between walks, and on what is read from a folder that arrives whole.
const MAX_FRESH: usize = 100_000;

/// Records in `fresh` what appears under `roots` while the watcher lives.
///
/// shortcut: if the disk changes faster than notices are read, Windows drops some; those
/// show up in the next walk.
fn watch_new(roots: &[PathBuf], fresh: &Fresh) -> Option<notify::RecommendedWatcher> {
    let fresh = fresh.clone();
    let mut watcher = notify::recommended_watcher(move |event: notify::Result<notify::Event>| {
        use notify::{EventKind, event::ModifyKind};
        let Ok(event) = event else { return };
        if !matches!(event.kind, EventKind::Create(_) | EventKind::Modify(ModifyKind::Name(_))) {
            return;
        }
        let Ok(mut fresh) = fresh.lock() else { return };
        for path in event.paths {
            if path.components().any(|c| c.as_os_str().eq_ignore_ascii_case("$Recycle.Bin")) {
                continue;
            }
            // A moved or renamed folder does not report its contents.
            let mut inside = if matches!(event.kind, EventKind::Modify(_)) { vec![path.clone()] } else { Vec::new() };
            while let Some(dir) = inside.pop() {
                for entry in fs::read_dir(dir).into_iter().flatten().flatten() {
                    if fresh.len() >= MAX_FRESH {
                        return;
                    }
                    if entry.file_type().is_ok_and(|k| k.is_dir()) {
                        inside.push(entry.path());
                    }
                    fresh.insert(entry.path());
                }
            }
            if fresh.len() < MAX_FRESH {
                fresh.insert(path);
            }
        }
    })
    .ok()?;
    for root in roots {
        // A drive that cannot be watched relies on the periodic walk.
        let _ = watcher.watch(root, notify::RecursiveMode::Recursive);
    }
    Some(watcher)
}

/// It or some folder above is hidden (drive roots do not count: Windows marks them so).
fn hidden_path(path: &Path) -> bool {
    path.ancestors().filter(|a| a.parent().is_some()).any(|a| fs::symlink_metadata(a).is_ok_and(|m| m.file_attributes() & 0x2 != 0))
}

/// The new matches, those starting with the first word ahead.
fn fresh_matches(fresh: &Fresh, text: &str, hidden: bool, limit: usize) -> Vec<Entry> {
    let (names, paths) = words(text);
    if names.is_empty() && paths.is_empty() {
        return Vec::new();
    }
    let mut found: Vec<(bool, usize, PathBuf)> = fresh.lock().map_or_else(|_| Vec::new(), |fresh| {
        fresh
            .iter()
            .filter_map(|path| {
                let name = lowered(&path.file_name()?.to_string_lossy());
                let full = if paths.is_empty() { String::new() } else { lowered(&path.to_string_lossy()) };
                let fits = names.iter().all(|w| name.contains(w.as_str())) && paths.iter().all(|w| full.contains(w.as_str()));
                fits.then(|| (!names.first().is_some_and(|w| name.starts_with(w.as_str())), name.len(), path.clone()))
            })
            .collect()
    });
    found.sort();
    // The disk is only checked until there are enough: deleted and hidden ones are left out.
    found.into_iter().filter(|(.., path)| hidden || !hidden_path(path)).filter_map(|(.., path)| entry_for(path)).take(limit).collect()
}

/// Walks `roots` with several threads and returns the index. `progress` counts what has been seen.
pub fn build(roots: &[PathBuf], progress: &AtomicU64, stop: &AtomicBool, background: bool) -> Data {
    struct Task {
        dir: PathBuf,
        id: u32,
    }
    struct Listed {
        dir: PathBuf,
        id: u32,
        children: Vec<(String, u8)>,
    }
    let mut data = Data::default();
    let (task_tx, task_rx) = mpsc::channel::<Task>();
    let (done_tx, done_rx) = mpsc::channel::<Listed>();
    let tasks = Arc::new(Mutex::new(task_rx));
    let workers = std::thread::available_parallelism().map_or(4, usize::from).clamp(2, 8);
    let handles: Vec<_> = (0..workers)
        .map(|_| {
            let (tasks, done_tx) = (tasks.clone(), done_tx.clone());
            std::thread::spawn(move || {
                if background {
                    low_priority();
                }
                while let Ok(task) = tasks.lock().map_err(|_| ()).and_then(|rx| rx.recv().map_err(|_| ())) {
                    let mut children = Vec::new();
                    // A folder without permission is skipped.
                    for entry in fs::read_dir(&task.dir).into_iter().flatten().flatten() {
                        let Ok(kind) = entry.file_type() else { continue };
                        // The metadata of a Windows listing already comes with it: no extra call.
                        let hidden = entry.metadata().is_ok_and(|m| m.file_attributes() & 0x2 != 0);
                        // Links and junctions are not walked (they could loop forever), but they are indexed.
                        let flags = u8::from(kind.is_dir()) * DIR | u8::from(hidden) * HIDDEN;
                        children.push((entry.file_name().to_string_lossy().into_owned(), flags | u8::from(kind.is_symlink()) * 4));
                    }
                    if done_tx.send(Listed { dir: task.dir, id: task.id, children }).is_err() {
                        break;
                    }
                }
            })
        })
        .collect();
    drop(done_tx);
    let mut pending = 0usize;
    for root in roots {
        let name = root.to_string_lossy().trim_end_matches('\\').to_owned();
        let id = data.push(&name, NO_PARENT, DIR);
        if task_tx.send(Task { dir: root.clone(), id }).is_ok() {
            pending += 1;
        }
    }
    while pending > 0 {
        let Ok(listed) = done_rx.recv() else { break };
        pending -= 1;
        for (name, flags) in listed.children {
            let id = data.push(&name, listed.id, flags & (DIR | HIDDEN));
            // Bit 4: link. Stored as a folder (to see it as such) but not entered.
            if flags & DIR != 0 && flags & 4 == 0 && !stop.load(Relaxed) && task_tx.send(Task { dir: listed.dir.join(&name), id }).is_ok() {
                pending += 1;
            }
        }
        progress.store(data.len() as u64, Relaxed);
        if stop.load(Relaxed) {
            break;
        }
    }
    drop(task_tx);
    for handle in handles {
        let _ = handle.join();
    }
    data.compact();
    data
}

/// Where the index is kept between runs.
pub fn cache_file() -> Option<PathBuf> {
    std::env::var_os("LOCALAPPDATA").map(|base| PathBuf::from(base).join(r"Talis Files\index.bin"))
}

/// How often, at most, it is written to disk again.
const SAVE_EVERY: Duration = Duration::from_secs(60 * 60);

/// So walking the whole disk does not bother anything else: low CPU and disk priority for this thread.
fn low_priority() {
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn GetCurrentThread() -> isize;
        fn SetThreadPriority(thread: isize, priority: i32) -> i32;
    }
    const THREAD_MODE_BACKGROUND_BEGIN: i32 = 0x0001_0000;
    unsafe { SetThreadPriority(GetCurrentThread(), THREAD_MODE_BACKGROUND_BEGIN) };
}

/// The computer's fixed drives (not USB nor network).
pub fn fixed_drives() -> Vec<PathBuf> {
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn GetLogicalDrives() -> u32;
        fn GetDriveTypeW(root: *const u16) -> u32;
    }
    const DRIVE_FIXED: u32 = 3;
    let mask = unsafe { GetLogicalDrives() };
    ('A'..='Z')
        .enumerate()
        .filter(|(i, _)| mask >> i & 1 == 1)
        .map(|(_, letter)| PathBuf::from(format!("{letter}:\\")))
        .filter(|root| {
            let wide: Vec<u16> = root.to_string_lossy().encode_utf16().chain([0]).collect();
            unsafe { GetDriveTypeW(wide.as_ptr()) == DRIVE_FIXED }
        })
        .collect()
}

struct Shared {
    data: RwLock<Arc<Data>>,
    ready: AtomicBool,
    /// Items seen in the walk in progress.
    progress: AtomicU64,
    stop: AtomicBool,
}

/// The index and the thread that keeps it up to date. Dropping it stops the thread.
pub struct Index {
    shared: Arc<Shared>,
    fresh: Fresh,
    _watcher: Option<notify::RecommendedWatcher>,
}

impl Drop for Index {
    fn drop(&mut self) {
        self.shared.stop.store(true, Relaxed);
    }
}

/// Maximum number of results (the best ones).
pub const MAX_RESULTS: usize = 5000;

impl Index {
    pub fn start(wake: extras::Wake) -> Index {
        let shared = Arc::new(Shared { data: RwLock::new(Arc::new(Data::default())), ready: AtomicBool::new(false), progress: AtomicU64::new(0), stop: AtomicBool::new(false) });
        let worker = shared.clone();
        // Before starting to walk: what is created meanwhile is not lost either.
        let fresh = Fresh::default();
        let watcher = watch_new(&fixed_drives(), &fresh);
        let new = fresh.clone();
        std::thread::spawn(move || {
            let cache = cache_file();
            // What was saved last time serves while walking again.
            if let Some(data) = cache.as_deref().and_then(Data::load) {
                if let Ok(mut slot) = worker.data.write() {
                    *slot = Arc::new(data);
                }
                worker.ready.store(true, Relaxed);
                wake.ping();
            }
            let (mut first, mut saved) = (true, None::<Instant>);
            while !worker.stop.load(Relaxed) {
                // What was recorded so far will be seen by this walk.
                let seen: Vec<PathBuf> = new.lock().map_or_else(|_| Vec::new(), |n| n.iter().cloned().collect());
                // The first one runs unthrottled (missing or stale). The rest, without bothering.
                let background = !std::mem::take(&mut first);
                let data = build(&fixed_drives(), &worker.progress, &worker.stop, background);
                if worker.stop.load(Relaxed) {
                    return;
                }
                let data = Arc::new(data);
                if let Ok(mut slot) = worker.data.write() {
                    *slot = data.clone();
                }
                worker.ready.store(true, Relaxed);
                if let Ok(mut new) = new.lock() {
                    for path in &seen {
                        new.remove(path);
                    }
                }
                wake.ping();
                if let Some(cache) = cache.as_deref().filter(|_| saved.is_none_or(|at| at.elapsed() >= SAVE_EVERY)) {
                    // If it fails (disk full, another process reading it), retried after the next walk.
                    saved = data.save(cache).ok().map(|()| Instant::now());
                }
                // Waits, checking every second whether to stop.
                for _ in 0..REFRESH.as_secs() {
                    if worker.stop.load(Relaxed) {
                        return;
                    }
                    std::thread::sleep(Duration::from_secs(1));
                }
            }
        });
        Index { shared, fresh, _watcher: watcher }
    }

    /// (ready?, items): those of the index if ready, or those seen so far if it is being built.
    pub fn status(&self) -> (bool, usize) {
        let ready = self.shared.ready.load(Relaxed);
        let count = if ready { self.shared.data.read().map_or(0, |d| d.len()) } else { self.shared.progress.load(Relaxed) as usize };
        (ready, count)
    }

    /// Searches on another thread and sends the results (already checked on disk) through the search channel.
    pub fn search(&self, text: &str, hidden: bool, limit: usize, wake: extras::Wake) -> extras::Search {
        let (send, found) = mpsc::channel();
        let search = extras::Search::new(found);
        let (stop, done) = (search.stop_flag(), search.done_flag());
        let (data, text) = (self.shared.data.read().map(|d| d.clone()).unwrap_or_default(), text.to_owned());
        let fresh = self.fresh.clone();
        std::thread::spawn(move || {
            let _finish = extras::Finish::new(done, wake.clone());
            // First what was just created, which is what is searched most.
            let mut new = HashSet::new();
            for entry in fresh_matches(&fresh, &text, hidden, limit) {
                new.insert(entry.path.clone());
                if send.send(entry).is_err() {
                    return;
                }
            }
            wake.ping();
            // Extra, for those that no longer exist.
            let ids = data.query(&text, hidden, limit.saturating_mul(5).min(MAX_RESULTS), &stop);
            let mut sent = new.len();
            for id in ids {
                if stop.load(Relaxed) {
                    return;
                }
                if sent >= limit {
                    break;
                }
                // Checked on disk: what was deleted since the last walk is left out.
                if let Some(entry) = Some(data.path(id)).filter(|p| !new.contains(p)).and_then(entry_for) {
                    if send.send(entry).is_err() {
                        return;
                    }
                    sent += 1;
                    if sent <= 8 || sent % 200 == 0 {
                        wake.ping();
                    }
                }
            }
            wake.ping();
        });
        search
    }
}

pub(crate) fn entry_for(path: PathBuf) -> Option<Entry> {
    let meta = fs::symlink_metadata(&path).ok()?;
    Some(Entry {
        name: path.file_name().map_or_else(|| path.display().to_string(), |n| n.to_string_lossy().into_owned()),
        is_dir: meta.is_dir(),
        hidden: meta.file_attributes() & 0x2 != 0,
        size: if meta.is_dir() { 0 } else { meta.len() },
        modified: meta.modified().ok(),
        cloud: crate::cloud::state(&path, meta.file_attributes(), meta.is_dir()),
        path,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tree() -> (PathBuf, Data) {
        let root = std::env::temp_dir().join(format!("talis-index-{}-{}", std::process::id(), std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_nanos())));
        for dir in ["reports\\2026", "photos\\Holidays", "Año Nuevo", "hidden"] {
            fs::create_dir_all(root.join(dir)).unwrap();
        }
        for file in ["reports\\2026\\Report Annual.docx", "reports\\summary.txt", "photos\\Holidays\\beach.JPG", "Año Nuevo\\dinner.txt", "hidden\\secret.txt", "README.txt"] {
            fs::write(root.join(file), "x").unwrap();
        }
        // A hidden folder: what is inside is not seen either unless hidden files are asked for.
        std::process::Command::new("attrib").arg("+h").arg(root.join("hidden")).status().unwrap();
        let data = build(std::slice::from_ref(&root), &AtomicU64::new(0), &AtomicBool::new(false), false);
        (root, data)
    }

    fn names(data: &Data, ids: Vec<u32>) -> Vec<String> {
        ids.into_iter().map(|id| data.name(id).to_owned()).collect()
    }

    #[test]
    fn indexes_and_searches_ignoring_case() {
        let (root, data) = tree();
        let stop = AtomicBool::new(false);
        let q = |text: &str, hidden: bool| names(&data, data.query(text, hidden, 100, &stop));
        // Both start with the word: the shorter name goes first.
        assert_eq!(q("report", false), ["reports", "Report Annual.docx"].map(String::from));
        // Several words: all of them, in any order.
        assert_eq!(q("annual report", false), ["Report Annual.docx"]);
        assert_eq!(q("BEACH", false), ["beach.JPG"]);
        // With an uppercase and a non-ASCII letter in the name.
        assert_eq!(q("año", false), ["Año Nuevo"]);
        assert_eq!(q("AÑO nuevo", false), ["Año Nuevo"]);
        // A word with a backslash is looked up in the path: what is inside "reports".
        assert_eq!(q("reports\\summary", false), ["summary.txt"]);
        assert_eq!(q("reports/2026 annual", false), ["Report Annual.docx"]);
        // Nothing to search, nothing to return.
        assert!(q("   ", false).is_empty() && q("zzzz", false).is_empty());
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn hidden_items_show_only_on_request_and_paths_rebuild() {
        let (root, data) = tree();
        let stop = AtomicBool::new(false);
        assert!(data.query("secret", false, 10, &stop).is_empty());
        let hits = data.query("secret", true, 10, &stop);
        assert_eq!(hits.len(), 1);
        assert_eq!(data.path(hits[0]), root.join("hidden").join("secret.txt"));
        // A drive root keeps its backslash.
        let mut drive = Data::default();
        let id = drive.push("C:", NO_PARENT, DIR);
        assert_eq!(drive.path(id), PathBuf::from("C:\\"));
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn respects_the_limit_and_ranks() {
        let (root, data) = tree();
        let stop = AtomicBool::new(false);
        // With a limit of 1, the best: the one that starts with the word and is shortest.
        let best = names(&data, data.query("rep", false, 1, &stop));
        assert_eq!(best, ["reports"]);
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn repeated_names_are_stored_once() {
        let mut data = Data::default();
        let root = data.push("C:", NO_PARENT, DIR);
        let first = data.push("Index.js", root, 0);
        let again = data.push("Index.js", first, 0);
        assert_eq!((data.names.as_str(), data.lower.as_str()), ("C:Index.js", "c:index.js"));
        assert_eq!(data.path(again), PathBuf::from("C:\\Index.js\\Index.js"));
    }

    #[test]
    fn round_trips_and_rejects_damaged_files() {
        let (root, data) = tree();
        let file = root.join("index.bin");
        data.save(&file).unwrap();
        let back = Data::load(&file).expect("is read");
        let stop = AtomicBool::new(false);
        for text in ["report", "año", "dinner"] {
            let paths = |d: &Data| d.query(text, false, 50, &stop).into_iter().map(|id| d.path(id)).collect::<Vec<_>>();
            assert_eq!(paths(&data), paths(&back));
        }
        // Truncated, with another header or with an impossible parent: not used.
        let good = fs::read(&file).unwrap();
        let mut bad_parent = good.clone();
        bad_parent[32..36].copy_from_slice(&7u32.to_le_bytes());
        for broken in [good[..good.len() - 1].to_vec(), [b"X", &good[1..]].concat(), bad_parent] {
            fs::write(&file, broken).unwrap();
            assert!(Data::load(&file).is_none());
        }
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn new_items_are_found_without_walking_again() {
        let root = std::env::temp_dir().join(format!("talis-new-{}", std::process::id()));
        fs::create_dir_all(&root).unwrap();
        let fresh = Fresh::default();
        let _watcher = watch_new(std::slice::from_ref(&root), &fresh).expect("watcher");
        fs::create_dir(root.join("coolFolder")).unwrap();
        // The temp folder hangs from AppData, which is hidden: hidden files are asked for.
        let find = |text: &str| fresh_matches(&fresh, text, true, 8).into_iter().map(|e| e.name).collect::<Vec<_>>();
        let wait = |text: &str| {
            for _ in 0..100 {
                if !find(text).is_empty() {
                    break;
                }
                std::thread::sleep(Duration::from_millis(20));
            }
            find(text)
        };
        assert_eq!(wait("coolfolder"), ["coolFolder"]);
        fs::rename(root.join("coolFolder"), root.join("renamed")).unwrap();
        assert_eq!(wait("renamed"), ["renamed"]);
        // What no longer exists does not show.
        assert!(find("coolf").is_empty());
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn results_are_checked_on_disk() {
        let (root, data) = tree();
        let file = data.query("readme", false, 5, &AtomicBool::new(false)).into_iter().map(|id| data.path(id)).next().unwrap();
        assert!(entry_for(file.clone()).is_some());
        fs::remove_file(&file).unwrap();
        // Deleted after the walk: there is no entry anymore.
        assert!(entry_for(file).is_none());
        let _ = fs::remove_dir_all(root);
    }
}

#[cfg(test)]
mod measure {
    use super::*;

    /// Measurement on the real drives (`cargo test --release measure -- --ignored --nocapture`).
    #[test]
    #[ignore = "walks the real drives: run by hand"]
    fn walks_the_drives_and_searches() {
        let started = std::time::Instant::now();
        let progress = AtomicU64::new(0);
        let data = build(&fixed_drives(), &progress, &AtomicBool::new(false), false);
        println!("indexed {} items from {:?} in {:?}", data.len(), fixed_drives(), started.elapsed());
        println!("memory of the names: {:.1} MB (original) + {:.1} MB (lowercase) + {:.1} MB (table)", data.names.len() as f64 / 1e6, data.lower.len() as f64 / 1e6, (data.items.len() * std::mem::size_of::<Item>()) as f64 / 1e6);
        let file = std::env::temp_dir().join("talis-measure.bin");
        let started = std::time::Instant::now();
        data.save(&file).unwrap();
        println!("saved in {:?}: {:.1} MB", started.elapsed(), fs::metadata(&file).unwrap().len() as f64 / 1e6);
        let started = std::time::Instant::now();
        assert!(Data::load(&file).is_some());
        println!("read in {:?}", started.elapsed());
        let _ = fs::remove_file(file);
        for text in ["windows", "report", "dll", "a", "users appdata json", "program files\\micro"] {
            let started = std::time::Instant::now();
            let hits = data.query(text, false, MAX_RESULTS, &AtomicBool::new(false));
            println!("\"{text}\": {} results in {:?}", hits.len(), started.elapsed());
        }
    }
}
