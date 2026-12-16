//! The recycle bin: list, restore and delete for good.

use crate::i18n::trf;
use std::{collections::HashMap, io, path::PathBuf, time::{Duration, UNIX_EPOCH}};

use trash::{TrashItem, os_limited};

use crate::Entry;

/// Each item is identified by the path of the file Windows keeps inside `$Recycle.Bin`.
pub type Items = HashMap<PathBuf, TrashItem>;

/// What is in the recycle bins of all drives: the rows and what is needed to act on them.
pub fn list() -> io::Result<(Vec<Entry>, Items)> {
    let mut entries = Vec::new();
    let mut items = Items::new();
    for item in os_limited::list().map_err(io::Error::other)? {
        let path = PathBuf::from(&item.id);
        let meta = std::fs::metadata(&path).ok();
        entries.push(Entry {
            cloud: None,
            name: item.name.to_string_lossy().into_owned(),
            is_dir: meta.as_ref().is_some_and(|m| m.is_dir()),
            hidden: false,
            size: meta.as_ref().filter(|m| m.is_file()).map_or(0, |m| m.len()),
            // In the bin the date that matters is when it was deleted.
            modified: u64::try_from(item.time_deleted).ok().map(|s| UNIX_EPOCH + Duration::from_secs(s)),
            path: path.clone(),
        });
        items.insert(path, item);
    }
    Ok((entries, items))
}

/// Puts each one back. One that cannot be (something with its name exists) does not stop the others.
pub fn restore(items: Vec<TrashItem>) -> Vec<String> {
    items
        .into_iter()
        .filter_map(|item| {
            let name = item.name.to_string_lossy().into_owned();
            os_limited::restore_all([item]).err().map(|e| match e {
                trash::Error::RestoreCollision { path, .. } => trf!("{name}: «{}» already exists", "{name}: ya existe «{}»", path.display()),
                e => format!("{name}: {e}"),
            })
        })
        .collect()
}

/// Deletes for good.
pub fn purge(items: Vec<TrashItem>) -> Vec<String> {
    os_limited::purge_all(items).err().map(|e| e.to_string()).into_iter().collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Only touches the file it sends to the bin itself.
    #[test]
    fn deleted_items_list_restore_and_purge() {
        let name = format!("talis-bin-{}.txt", std::process::id());
        let file = std::env::temp_dir().join(&name);
        std::fs::write(&file, "x").unwrap();
        let find = || {
            let (entries, mut items) = list().unwrap();
            let entry = entries.into_iter().find(|e| e.name == name).expect("is in the bin");
            items.remove(&entry.path).unwrap()
        };
        trash::delete(&file).unwrap();
        assert!(restore(vec![find()]).is_empty());
        assert!(file.is_file(), "is back in place");
        trash::delete(&file).unwrap();
        assert!(purge(vec![find()]).is_empty());
        assert!(!list().unwrap().0.iter().any(|e| e.name == name) && !file.exists());
    }
}
