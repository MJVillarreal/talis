//! What takes up the space of a folder: the walk that adds up sizes and the geometry of the rings.

use std::{
    fs,
    os::windows::fs::MetadataExt as _,
    path::{Path, PathBuf},
    sync::{
        Arc, Mutex, MutexGuard,
        atomic::{AtomicBool, AtomicU64, Ordering::Relaxed},
        mpsc,
    },
    time::{Duration, Instant},
};

/// Levels drawn around the center.
pub const RINGS: usize = 4;
/// The center and the ring width, as parts of the outer radius.
pub const CENTER: f32 = 0.34;
pub const BAND: f32 = (1.0 - CENTER) / RINGS as f32;
/// Slices thinner than this (in turns) are drawn together as one.
const THINNEST: f32 = 0.004;
/// Files listed by name in each folder: the biggest ones, and every one from this size up.
// shortcut: smaller files are only counted together; keep them all if someone needs to list them.
const NAMED_FILES: usize = 50;
const NAMED_SIZE: u64 = 1 << 20;

struct Folder {
    name: Box<str>,
    parent: u32,
    size: u64,
    folders: Vec<u32>,
    files: Vec<(Box<str>, u64)>,
    /// The files not listed by name: how many and how much.
    rest: (u64, u64),
}

pub struct Tree {
    root: PathBuf,
    folders: Vec<Folder>,
    pub files: u64,
    /// Folders Windows did not let us read.
    pub unread: u64,
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Kind {
    Folder(u32),
    File,
    /// Several small files together (how many).
    Rest(u64),
}

#[derive(Clone, Debug)]
pub struct Item {
    pub name: String,
    pub size: u64,
    pub kind: Kind,
}

impl Tree {
    /// The folder of the tree at `path`, if the walk went through it.
    pub fn find(&self, path: &Path) -> Option<u32> {
        let inside = path.strip_prefix(&self.root).ok()?;
        inside.components().try_fold(0, |at, part| {
            let part = part.as_os_str().to_string_lossy().to_lowercase();
            self.folders[at as usize].folders.iter().copied().find(|&f| self.folders[f as usize].name.to_lowercase() == part)
        })
    }

    pub fn size(&self, folder: u32) -> u64 {
        self.folders[folder as usize].size
    }

    pub fn path(&self, folder: u32) -> PathBuf {
        let mut parts = Vec::new();
        let mut at = folder;
        while at != 0 {
            parts.push(&*self.folders[at as usize].name);
            at = self.folders[at as usize].parent;
        }
        parts.iter().rev().fold(self.root.clone(), |path, part| path.join(part))
    }

    /// What is directly inside a folder, biggest first.
    pub fn items(&self, folder: u32) -> Vec<Item> {
        let f = &self.folders[folder as usize];
        let folders = f.folders.iter().map(|&id| {
            let inner = &self.folders[id as usize];
            Item { name: inner.name.to_string(), size: inner.size, kind: Kind::Folder(id) }
        });
        let files = f.files.iter().map(|(name, size)| Item { name: name.to_string(), size: *size, kind: Kind::File });
        let mut items: Vec<Item> = folders.chain(files).collect();
        if f.rest.0 > 0 {
            items.push(Item { name: String::new(), size: f.rest.1, kind: Kind::Rest(f.rest.0) });
        }
        items.sort_by(|a, b| b.size.cmp(&a.size).then_with(|| a.name.cmp(&b.name)));
        items
    }
}

/// A slice of a ring. `start` and `end` are turns, from the top and clockwise.
pub struct Slice {
    pub ring: usize,
    pub start: f32,
    pub end: f32,
    /// The color family: that of the first ring it hangs from.
    pub hue: usize,
    /// The folder that holds it.
    pub parent: u32,
    /// `None`: what was too thin to draw one by one.
    pub item: Option<Item>,
    /// Size of what it draws.
    pub size: u64,
}

pub fn slices(tree: &Tree, folder: u32) -> Vec<Slice> {
    let mut out = Vec::new();
    split(tree, folder, 0, 0.0, 1.0, None, &mut out);
    out
}

fn split(tree: &Tree, folder: u32, ring: usize, start: f32, span: f32, hue: Option<usize>, out: &mut Vec<Slice>) {
    let total = tree.size(folder);
    if ring == RINGS || total == 0 {
        return;
    }
    let (mut at, mut drawn) = (start, 0);
    for (i, item) in tree.items(folder).into_iter().enumerate() {
        let width = (item.size as f64 / total as f64) as f32 * span;
        // Biggest first: from the first thin one on, all are thin.
        if width < THINNEST {
            let left = total - drawn;
            let width = (left as f64 / total as f64) as f32 * span;
            if width >= THINNEST {
                out.push(Slice { ring, start: at, end: at + width, hue: hue.unwrap_or(i), parent: folder, item: None, size: left });
            }
            return;
        }
        let (kind, own) = (item.kind, hue.unwrap_or(i));
        drawn += item.size;
        out.push(Slice { ring, start: at, end: at + width, hue: own, parent: folder, size: item.size, item: Some(item) });
        if let Kind::Folder(id) = kind {
            split(tree, id, ring + 1, at, width, Some(own), out);
        }
        at += width;
    }
}

/// One frame of a slice on its way to its new place: `k` of what is left, and there when nearly there.
pub fn toward(from: (f32, f32), to: (f32, f32), k: f32) -> (f32, f32) {
    let step = |from: f32, to: f32| if (to - from).abs() < 0.0005 { to } else { from + (to - from) * k };
    (step(from.0, to.0), step(from.1, to.1))
}

/// What is under a point, measured from the center of a chart of outer radius `radius`.
#[derive(PartialEq, Debug)]
pub enum Hit {
    Center,
    Slice(usize),
}

pub fn hit(slices: &[Slice], x: f32, y: f32, radius: f32) -> Option<Hit> {
    let r = x.hypot(y) / radius;
    if r < CENTER {
        return Some(Hit::Center);
    }
    let ring = ((r - CENTER) / BAND) as usize;
    let turn = (x.atan2(-y) / std::f32::consts::TAU).rem_euclid(1.0);
    slices.iter().position(|s| s.ring == ring && turn >= s.start && turn < s.end).map(Hit::Slice)
}

/// A number never given before, also across scans.
fn stamp() -> u64 {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    NEXT.fetch_add(1, Relaxed)
}

/// A walk in the background. Dropping it stops it.
pub struct Scan {
    pub root: PathBuf,
    tree: Arc<Mutex<Tree>>,
    done: Arc<AtomicBool>,
    stop: Arc<AtomicBool>,
    /// Changes every time there is something new to look at.
    seen: Arc<AtomicU64>,
}

impl Drop for Scan {
    fn drop(&mut self) {
        self.stop();
    }
}

impl Scan {
    pub fn start(root: PathBuf, ping: impl Fn() + Send + 'static) -> Scan {
        let scan = Scan { root: root.clone(), tree: Arc::new(Mutex::new(Tree::new(root))), done: Arc::default(), stop: Arc::default(), seen: Arc::new(AtomicU64::new(stamp())) };
        let (tree, done, stop, seen) = (scan.tree.clone(), scan.done.clone(), scan.stop.clone(), scan.seen.clone());
        std::thread::spawn(move || {
            let news = || {
                seen.store(stamp(), Relaxed);
                ping();
            };
            walk(&tree, &stop, &news);
            done.store(!stop.load(Relaxed), Relaxed);
            news();
        });
        scan
    }

    /// What has been added up so far.
    pub fn tree(&self) -> MutexGuard<'_, Tree> {
        self.tree.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    pub fn seen(&self) -> u64 {
        self.seen.load(Relaxed)
    }

    /// The whole folder was walked.
    pub fn done(&self) -> bool {
        self.done.load(Relaxed)
    }

    /// Leaves the walk where it is.
    pub fn stop(&self) {
        self.stop.store(true, Relaxed);
    }

    pub fn stopped(&self) -> bool {
        self.stop.load(Relaxed)
    }
}

struct Listed {
    id: u32,
    dir: PathBuf,
    folders: Vec<String>,
    files: Vec<(Box<str>, u64)>,
    rest: (u64, u64),
    size: u64,
    count: u64,
    unread: bool,
}

fn list(id: u32, dir: PathBuf) -> Listed {
    // Files of OneDrive and similar that are only in the cloud take no space here.
    const NOT_ON_DISK: u32 = 0x1000 | 0x40_0000;
    let mut listed = Listed { id, dir, folders: Vec::new(), files: Vec::new(), rest: (0, 0), size: 0, count: 0, unread: false };
    let Ok(entries) = fs::read_dir(&listed.dir) else {
        listed.unread = true;
        return listed;
    };
    for entry in entries.flatten() {
        let Ok(kind) = entry.file_type() else { continue };
        // Links and junctions point somewhere else: counting them would count twice, or forever.
        if kind.is_symlink() {
            continue;
        }
        let name = entry.file_name().to_string_lossy().into_owned();
        if kind.is_dir() {
            listed.folders.push(name);
        } else {
            // The metadata of a Windows listing already comes with it: no extra call.
            let size = entry.metadata().map_or(0, |m| if m.file_attributes() & NOT_ON_DISK != 0 { 0 } else { m.len() });
            listed.size += size;
            listed.count += 1;
            listed.files.push((name.into_boxed_str(), size));
        }
    }
    if listed.files.len() > NAMED_FILES {
        listed.files.sort_by_key(|f| std::cmp::Reverse(f.1));
        let keep = listed.files.iter().take_while(|f| f.1 >= NAMED_SIZE).count().max(NAMED_FILES);
        let small = listed.files.split_off(keep);
        listed.rest = (small.len() as u64, small.iter().map(|f| f.1).sum());
        listed.files.shrink_to_fit();
    }
    listed
}

impl Folder {
    fn new(name: String, parent: u32) -> Folder {
        Folder { name: name.into_boxed_str(), parent, size: 0, folders: Vec::new(), files: Vec::new(), rest: (0, 0) }
    }
}

impl Tree {
    fn new(root: PathBuf) -> Tree {
        Tree { folders: vec![Folder::new(String::new(), 0)], files: 0, unread: 0, root }
    }
}

/// Fills the tree level by level, so it can be looked at meanwhile: every size is already added to
/// the folders above. Sizes are the length of each file: compressed files and hard links count in full.
fn walk(tree: &Mutex<Tree>, stop: &AtomicBool, ping: &impl Fn()) {
    let (task_tx, task_rx) = mpsc::channel::<(u32, PathBuf)>();
    let (done_tx, done_rx) = mpsc::channel::<Listed>();
    let tasks = Arc::new(Mutex::new(task_rx));
    let workers = std::thread::available_parallelism().map_or(4, usize::from).clamp(2, 8);
    for _ in 0..workers {
        let (tasks, done_tx) = (tasks.clone(), done_tx.clone());
        std::thread::spawn(move || {
            while let Ok((id, dir)) = tasks.lock().map_err(|_| ()).and_then(|rx| rx.recv().map_err(|_| ())) {
                if done_tx.send(list(id, dir)).is_err() {
                    break;
                }
            }
        });
    }
    drop(done_tx);
    let Ok(root) = tree.lock().map(|t| t.root.clone()) else { return };
    if task_tx.send((0, root)).is_err() {
        return;
    }
    let (mut pending, mut said) = (1usize, Instant::now());
    while pending > 0 {
        let Ok(listed) = done_rx.recv() else { break };
        if stop.load(Relaxed) {
            break;
        }
        pending -= 1;
        let Ok(mut tree) = tree.lock() else { break };
        for name in listed.folders {
            let id = tree.folders.len() as u32;
            let path = listed.dir.join(&name);
            tree.folders.push(Folder::new(name, listed.id));
            tree.folders[listed.id as usize].folders.push(id);
            if task_tx.send((id, path)).is_ok() {
                pending += 1;
            }
        }
        let folder = &mut tree.folders[listed.id as usize];
        (folder.files, folder.rest) = (listed.files, listed.rest);
        tree.files += listed.count;
        tree.unread += u64::from(listed.unread);
        let mut at = listed.id;
        loop {
            tree.folders[at as usize].size += listed.size;
            if at == 0 {
                break;
            }
            at = tree.folders[at as usize].parent;
        }
        drop(tree);
        if said.elapsed() > Duration::from_millis(250) {
            said = Instant::now();
            ping();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample() -> (PathBuf, Tree) {
        let root = std::env::temp_dir().join(format!("talis-usage-{}-{:?}", std::process::id(), std::thread::current().id()));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(root.join("big").join("Deeper")).unwrap();
        fs::write(root.join("big").join("Deeper").join("a.bin"), vec![0; 6000]).unwrap();
        fs::write(root.join("big").join("b.bin"), vec![0; 2000]).unwrap();
        fs::write(root.join("c.txt"), vec![0; 2000]).unwrap();
        // Many tiny files: only the biggest are kept by name.
        for i in 0..NAMED_FILES + 5 {
            fs::write(root.join(format!("tiny{i}")), [0]).unwrap();
        }
        let tree = Mutex::new(Tree::new(root.clone()));
        walk(&tree, &AtomicBool::new(false), &|| {});
        let tree = tree.into_inner().unwrap();
        (root, tree)
    }

    #[test]
    fn adds_up_sizes_and_keeps_the_biggest_by_name() {
        let (root, tree) = sample();
        assert_eq!(tree.size(0), 10_000 + NAMED_FILES as u64 + 5);
        assert_eq!((tree.files, tree.unread), (NAMED_FILES as u64 + 8, 0));
        let items = tree.items(0);
        assert_eq!((items[0].name.as_str(), items[0].size), ("big", 8000));
        assert!(items.iter().any(|i| i.kind == Kind::Rest(6) && i.size == 6));
        let deeper = tree.find(&root.join("BIG").join("deeper")).unwrap();
        assert_eq!((tree.size(deeper), tree.path(deeper)), (6000, root.join("big").join("Deeper")));
        assert_eq!(tree.find(&root.join("missing")), None);
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn a_moving_slice_arrives() {
        let to = (0.25, 0.5);
        let after = (0..60).fold((0.0, 0.0), |from, _| toward(from, to, 0.2));
        assert_eq!(after, to);
        assert_eq!(toward((0.0, 0.0), to, 1.0), to);
    }

    #[test]
    fn slices_fill_their_parent_and_are_found_under_the_mouse() {
        let (root, tree) = sample();
        let all = slices(&tree, 0);
        let first: f32 = all.iter().filter(|s| s.ring == 0).map(|s| s.end - s.start).sum();
        assert!((first - 1.0).abs() < 0.001, "{first}");
        let big = &all[0];
        let child = all.iter().find(|s| s.ring == 1).unwrap();
        assert!(child.start >= big.start && child.end <= big.end && child.hue == big.hue);
        // Right of the center, in the first ring, is the big folder (it starts at the top).
        assert_eq!(hit(&all, 100.0 * (CENTER + BAND / 2.0), 0.0, 100.0), Some(Hit::Slice(0)));
        assert_eq!(hit(&all, 0.0, 0.0, 100.0), Some(Hit::Center));
        assert_eq!(hit(&all, 200.0, 0.0, 100.0), None);
        fs::remove_dir_all(root).unwrap();
    }
}
