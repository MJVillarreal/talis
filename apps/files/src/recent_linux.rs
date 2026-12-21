//! Recently opened files, from the list the desktop keeps (`~/.local/share/recently-used.xbel`, which GTK and
//! most programs write), so also what other programs open.

use std::{
    fs,
    path::{Path, PathBuf},
    time::{Duration, SystemTime, UNIX_EPOCH},
};

/// Nothing is written: that list is the desktop's, and the programs that own it do it better than a guess.
pub fn note(_path: &Path) {}

/// At most `limit` files that still exist, newest first.
pub fn files(limit: usize) -> Vec<PathBuf> {
    timed(limit).into_iter().map(|(path, _)| path).collect()
}

/// The same, with when each was opened.
pub fn timed(limit: usize) -> Vec<(PathBuf, SystemTime)> {
    let file = std::env::var_os("XDG_DATA_HOME").filter(|v| !v.is_empty()).map(PathBuf::from).or_else(|| std::env::var_os("HOME").map(|home| PathBuf::from(home).join(".local/share")));
    let Some(text) = file.and_then(|dir| fs::read_to_string(dir.join("recently-used.xbel")).ok()) else { return Vec::new() };
    let mut found: Vec<(PathBuf, SystemTime)> = text
        .split("<bookmark ")
        .skip(1)
        .filter_map(|bookmark| {
            let head = bookmark.split('>').next()?;
            let path = PathBuf::from(decode(attribute(head, "href")?.strip_prefix("file://")?));
            let when = attribute(head, "modified").or_else(|| attribute(head, "visited"))?.parse::<jiff::Timestamp>().ok()?;
            Some((path, UNIX_EPOCH + Duration::from_secs(u64::try_from(when.as_second()).ok()?)))
        })
        .collect();
    found.sort_by(|a, b| b.1.cmp(&a.1));
    let mut seen = std::collections::HashSet::new();
    found.into_iter().filter(|(path, _)| path.is_file() && seen.insert(path.clone())).take(limit).collect()
}

fn attribute<'a>(head: &'a str, name: &str) -> Option<&'a str> {
    let start = head.find(&format!("{name}=\""))? + name.len() + 2;
    head[start..].split('"').next()
}

/// `%20` and the rest of a URL's escapes.
fn decode(text: &str) -> String {
    let bytes = text.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut at = 0;
    while at < bytes.len() {
        match (bytes[at], bytes.get(at + 1..at + 3).and_then(|h| std::str::from_utf8(h).ok()).and_then(|h| u8::from_str_radix(h, 16).ok())) {
            (b'%', Some(byte)) => (out.push(byte), at += 3).1,
            (byte, _) => (out.push(byte), at += 1).1,
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

#[cfg(test)]
mod tests {
    #[test]
    fn reads_a_bookmark() {
        let head = r#"href="file:///home/a/My%20file.txt" added="2026-01-01T10:00:00Z" modified="2026-01-02T10:00:00Z" visited="x""#;
        assert_eq!(super::decode(super::attribute(head, "href").unwrap().strip_prefix("file://").unwrap()), "/home/a/My file.txt");
        assert_eq!(super::attribute(head, "modified"), Some("2026-01-02T10:00:00Z"));
    }
}
