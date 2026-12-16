//! Where what lives in OneDrive is: online only or also on this PC. Without OneDrive nothing is marked.
//! It comes from the file attributes: reading them does not download the file.

use std::{
    path::{Path, PathBuf},
    sync::LazyLock,
};

const OFFLINE: u32 = 0x1000;
const PINNED: u32 = 0x0008_0000;
const UNPINNED: u32 = 0x0010_0000;
const RECALL_ON_DATA_ACCESS: u32 = 0x0040_0000;

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum State {
    /// Online only: opening it downloads it.
    Online,
    /// Downloaded; Windows may free it if space is needed.
    Local,
    /// "Always keep on this device".
    Pinned,
}

/// Reading the content would download it (from OneDrive or any other cloud).
pub fn online_only(attributes: u32) -> bool {
    attributes & (OFFLINE | RECALL_ON_DATA_ACCESS) != 0
}

/// This user's OneDrive folders; none if there is no OneDrive.
fn roots() -> &'static [String] {
    static ROOTS: LazyLock<Vec<String>> = LazyLock::new(|| {
        ["OneDrive", "OneDriveConsumer", "OneDriveCommercial"]
            .iter()
            .filter_map(std::env::var_os)
            .map(PathBuf::from)
            .filter(|root| root.is_dir())
            .map(|root| folded(&root) + "\\")
            .collect()
    });
    &ROOTS
}

fn folded(path: &Path) -> String {
    path.to_string_lossy().to_lowercase()
}

/// The mark of `path`; `None` outside OneDrive.
pub fn state(path: &Path, attributes: u32, is_dir: bool) -> Option<State> {
    let roots = roots();
    if roots.is_empty() {
        return None;
    }
    let path = folded(path);
    roots.iter().any(|root| path.starts_with(root)).then(|| classify(attributes, is_dir))
}

fn classify(attributes: u32, is_dir: bool) -> State {
    if online_only(attributes) || (is_dir && attributes & UNPINNED != 0) {
        State::Online
    } else if attributes & PINNED != 0 {
        State::Pinned
    } else {
        State::Local
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn attributes_say_where_it_is() {
        assert_eq!(classify(0x20, false), State::Local);
        assert_eq!(classify(0x20 | RECALL_ON_DATA_ACCESS | UNPINNED, false), State::Online);
        assert_eq!(classify(0x20 | PINNED, false), State::Pinned);
        // A file marked to be freed that is still on disk is still local.
        assert_eq!(classify(0x20 | UNPINNED, false), State::Local);
        assert!(!online_only(0x20 | PINNED) && online_only(OFFLINE));
    }
}
