//! Files with the same content under a folder. Told apart by size, then by their first bytes, then by the
//! SHA-256 of everything: only what still ties is read whole.

use std::{
    collections::{BTreeMap, HashMap},
    fs, io,
    io::Read as _,
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicBool, AtomicU32, Ordering::Relaxed},
        mpsc, Arc, Mutex,
    },
};

use crate::{
    extras::{Finish, Search, Shown, Wake},
    Entry,
};

/// Which set of identical files each path belongs to.
pub type Sets = Arc<Mutex<HashMap<PathBuf, u32>>>;

const START: usize = 64 << 10;

/// Folders where a repeated file is there on purpose: deleting one would break something.
fn kept_out(dir: &Path) -> bool {
    let Some(name) = dir.file_name().map(|n| n.to_string_lossy().to_lowercase()) else {
        return false;
    };
    let at_drive_root = dir.parent().is_some_and(|p| p.parent().is_none());
    matches!(name.as_str(), ".git" | "$recycle.bin")
        || (at_drive_root && matches!(name.as_str(), "windows" | "program files" | "program files (x86)" | "programdata"))
        || crate::vaults::named(dir)
}

fn start_of(path: &Path) -> io::Result<Vec<u8>> {
    let mut start = Vec::with_capacity(START);
    fs::File::open(path)?.take(START as u64).read_to_end(&mut start)?;
    Ok(start)
}

/// The groups of two or more that share a `key`. What cannot be read is left out.
fn split<K: Ord>(files: Vec<Entry>, stop: &AtomicBool, key: impl Fn(&Path) -> io::Result<K>) -> Vec<Vec<Entry>> {
    let mut by: BTreeMap<K, Vec<Entry>> = BTreeMap::new();
    for file in files {
        if stop.load(Relaxed) {
            return Vec::new();
        }
        if let Ok(key) = key(&file.path) {
            by.entry(key).or_default().push(file);
        }
    }
    by.into_values().filter(|group| group.len() > 1).collect()
}

/// Hands each set to `found`, the biggest files first and, within a set, the oldest first.
// shortcut: hard links to one file count as copies, though deleting them frees nothing.
pub fn scan(root: &Path, hidden: bool, stop: &AtomicBool, mut found: impl FnMut(Vec<Entry>)) {
    let mut sizes: BTreeMap<u64, Vec<Entry>> = BTreeMap::new();
    let mut pending = vec![root.to_owned()];
    while let Some(dir) = pending.pop() {
        let Ok(entries) = fs::read_dir(&dir) else {
            continue;
        };
        for entry in entries.flatten() {
            if stop.load(Relaxed) {
                return;
            }
            let (Ok(kind), Ok(meta)) = (entry.file_type(), entry.metadata()) else {
                continue;
            };
            // Links point somewhere else; what is only in the cloud would have to be downloaded.
            if kind.is_symlink() || (!hidden && crate::sys::is_hidden(&entry.path(), crate::sys::attributes(&meta))) {
                continue;
            }
            if kind.is_dir() {
                if !kept_out(&entry.path()) {
                    pending.push(entry.path());
                }
            } else if meta.len() > 0 && !crate::cloud::online_only(crate::sys::attributes(&meta)) {
                sizes.entry(meta.len()).or_default().push(Entry::from(entry));
            }
        }
    }
    for (size, files) in sizes.into_iter().rev().filter(|(_, files)| files.len() > 1) {
        for alike in split(files, stop, start_of) {
            let same = match size > START as u64 {
                true => split(alike, stop, |path| crate::ops::sha256(path, stop)),
                false => vec![alike],
            };
            for mut set in same {
                set.sort_by(|a, b| a.modified.cmp(&b.modified).then_with(|| a.path.cmp(&b.path)));
                if stop.load(Relaxed) {
                    return;
                }
                found(set);
            }
        }
    }
}

/// The scan in the background, shown as a list of results.
pub fn find(root: PathBuf, hidden: bool, sets: Sets, wake: Wake) -> Search {
    static SET: AtomicU32 = AtomicU32::new(0);
    let (send, found) = mpsc::channel();
    let mut search = Search::new(found);
    search.shown = Some(Shown::Duplicates);
    let (stop, done) = (search.stop_flag(), search.done_flag());
    std::thread::spawn(move || {
        let _finish = Finish::new(done, wake.clone());
        scan(&root, hidden, &stop, |set| {
            let id = SET.fetch_add(1, Relaxed);
            if let Ok(mut sets) = sets.lock() {
                sets.extend(set.iter().map(|e| (e.path.clone(), id)));
            }
            for entry in set {
                let _ = send.send(entry);
            }
            wake.ping();
        });
    });
    search
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_only_identical_files_and_stays_out_of_git() {
        let root = std::env::temp_dir().join(format!("talis-dupes-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(root.join("sub")).unwrap();
        fs::create_dir_all(root.join(".git")).unwrap();
        let big = vec![7u8; START + 10];
        let mut tail = big.clone();
        *tail.last_mut().unwrap() = 8;
        for (name, data) in [("a", &big[..]), ("sub/b", &big), ("same-start", &tail), (".git/c", &big), ("x", b"hi"), ("y", b"ho"), ("e1", b""), ("e2", b"")] {
            fs::write(root.join(name), data).unwrap();
        }
        let mut sets = Vec::new();
        scan(&root, false, &AtomicBool::new(false), |set| {
            let mut names: Vec<String> = set.iter().map(|e| e.name.clone()).collect();
            names.sort();
            sets.push(names);
        });
        assert_eq!(sets, [["a", "b"]]);
        fs::remove_dir_all(root).unwrap();
    }
}
