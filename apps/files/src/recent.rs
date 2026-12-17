//! Recently opened files: the shortcuts Windows leaves in "Recent", so also what other programs open.
//! If the user turned it off in Windows, there are none.

use std::{
    fs,
    os::windows::ffi::OsStrExt as _,
    path::{Path, PathBuf},
};

/// Tells Windows that `path` was opened.
pub fn note(path: &Path) {
    #[link(name = "shell32")]
    unsafe extern "system" {
        fn SHAddToRecentDocs(flags: u32, path: *const u16);
    }
    const PATHW: u32 = 3;
    let wide: Vec<u16> = path.as_os_str().encode_wide().chain(Some(0)).collect();
    unsafe { SHAddToRecentDocs(PATHW, wide.as_ptr()) };
}

/// At most `limit` files that still exist, newest first.
pub fn files(limit: usize) -> Vec<PathBuf> {
    timed(limit).into_iter().map(|(path, _)| path).collect()
}

/// The same, with when each was opened.
pub fn timed(limit: usize) -> Vec<(PathBuf, std::time::SystemTime)> {
    let Some(dir) = std::env::var_os("APPDATA").map(|d| PathBuf::from(d).join(r"Microsoft\Windows\Recent")) else {
        return Vec::new();
    };
    let mut links: Vec<_> = fs::read_dir(dir)
        .into_iter()
        .flatten()
        .filter_map(Result::ok)
        .filter(|e| e.path().extension().is_some_and(|x| x.eq_ignore_ascii_case("lnk")))
        .filter_map(|e| Some((e.metadata().ok()?.modified().ok()?, e.path())))
        .collect();
    links.sort_by(|a, b| b.0.cmp(&a.0));
    let mut seen = std::collections::HashSet::new();
    links
        .into_iter()
        .filter_map(|(when, link)| Some((target(&fs::read(link).ok()?)?, when)))
        .filter(|(path, _)| path.is_file() && seen.insert(path.clone()))
        .take(limit)
        .collect()
}

/// The local file a `.lnk` points to (MS-SHLLINK format). Network ones are skipped: checking that they exist
/// can leave the window waiting.
///
/// shortcut: without the Unicode variant, letters are read as Latin-1; good enough for western languages.
fn target(link: &[u8]) -> Option<PathBuf> {
    let short = |at: usize| Some(u16::from_le_bytes(link.get(at..at + 2)?.try_into().ok()?) as usize);
    let long = |at: usize| Some(u32::from_le_bytes(link.get(at..at.checked_add(4)?)?.try_into().ok()?) as usize);
    let flags = long(0x14)?;
    // A 0x4C-byte header and the "LinkInfo" section.
    if long(0)? != 0x4C || flags & 2 == 0 {
        return None;
    }
    let mut info = 0x4C;
    if flags & 1 != 0 {
        info += 2 + short(info)?;
    }
    if long(info + 8)? & 1 == 0 {
        return None;
    }
    let wide = long(info + 4)? >= 0x24;
    let text = |field: usize| -> Option<String> {
        let start = info.checked_add(long(info + field)?)?;
        let rest = link.get(start..)?;
        Some(if wide {
            let units: Vec<u16> = rest.chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).take_while(|&u| u != 0).collect();
            String::from_utf16_lossy(&units)
        } else {
            rest.iter().take_while(|&&b| b != 0).map(|&b| char::from(b)).collect()
        })
    };
    let (base, suffix) = if wide { (28, 32) } else { (16, 24) };
    let path = text(base)? + &text(suffix)?;
    (!path.is_empty()).then(|| PathBuf::from(path))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_a_shortcut_target() {
        let mut link = vec![0u8; 0x4C];
        link[0] = 0x4C;
        link[0x14] = 3; // with item id list and LinkInfo
        link.extend([4, 0, 9, 9, 9, 9]);
        let base = b"C:\\Informaci\xf3n\\a.txt\0";
        let mut info = Vec::new();
        for value in [0u32, 0x1C, 1, 0, 0x1C, 0, 0x1C + base.len() as u32] {
            info.extend(value.to_le_bytes());
        }
        info.extend(base);
        info.push(0);
        link.extend(info);
        assert_eq!(target(&link), Some(PathBuf::from("C:\\Información\\a.txt")));
        // Truncated or not a shortcut, nothing.
        assert_eq!(target(&link[..0x60]), None);
        assert_eq!(target(b"hello"), None);
    }
}
