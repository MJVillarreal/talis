//! The small things about files and programs that differ between systems, so the rest of the code asks for them
//! by what they mean.

use std::{fs::Metadata, path::Path, process::Command};

/// The Windows file attributes (`0x1` read only, `0x2` hidden, `0x4` system...). Elsewhere only read only is known.
#[cfg(windows)]
pub fn attributes(meta: &Metadata) -> u32 {
    use std::os::windows::fs::MetadataExt as _;
    meta.file_attributes()
}

#[cfg(not(windows))]
pub fn attributes(meta: &Metadata) -> u32 {
    u32::from(meta.permissions().readonly())
}

/// Is it hidden? Windows says so in the attributes; elsewhere a name that starts with a dot.
#[cfg(windows)]
pub fn is_hidden(_path: &Path, attributes: u32) -> bool {
    attributes & 0x2 != 0
}

#[cfg(not(windows))]
pub fn is_hidden(path: &Path, _attributes: u32) -> bool {
    path.file_name().is_some_and(|name| name.as_encoded_bytes().first() == Some(&b'.'))
}

/// What the properties window offers as switches: read only (1) and hidden (2). On Windows both are attributes; elsewhere
/// only the first is, and a file is hidden by a dot at the start of its name (see `Dialog::Properties`).
pub fn marks(path: &Path, meta: &Metadata) -> u32 {
    let attributes = attributes(meta);
    attributes | if is_hidden(path, attributes) { 0x2 } else { 0 }
}

/// A program started from here shows no console window of its own (only Windows has the problem).
pub trait Quiet {
    fn quiet(&mut self) -> &mut Self;
}

impl Quiet for Command {
    #[cfg(windows)]
    fn quiet(&mut self) -> &mut Self {
        use std::os::windows::process::CommandExt as _;
        self.creation_flags(0x0800_0000)
    }

    #[cfg(not(windows))]
    fn quiet(&mut self) -> &mut Self {
        self
    }
}

/// Cuts `text` into words as typed: spaces separate them, quotes keep a piece together.
#[cfg(not(windows))]
pub fn split(text: &str) -> Vec<String> {
    let (mut parts, mut current, mut quote, mut started) = (Vec::new(), String::new(), None, false);
    for c in text.chars() {
        match (c, quote) {
            ('"' | '\'', None) => (quote, started) = (Some(c), true),
            (c, Some(q)) if c == q => quote = None,
            (c, None) if c.is_whitespace() => {
                if started {
                    parts.push(std::mem::take(&mut current));
                    started = false;
                }
            }
            (c, _) => (current.push(c), started = true).1,
        }
    }
    if started {
        parts.push(current);
    }
    parts
}

#[cfg(all(test, not(windows)))]
mod split_tests {
    #[test]
    fn quotes_keep_a_piece_together() {
        assert_eq!(super::split(r#". -d "my folder" x"#), [".", "-d", "my folder", "x"]);
        assert!(super::split("  ").is_empty());
    }
}
