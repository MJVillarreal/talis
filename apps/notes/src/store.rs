//! The notes are plain files. Besides them only this is kept: the open one, the pinned ones and those opened
//! from elsewhere.

use std::{
    fs,
    path::{Path, PathBuf},
    time::SystemTime,
};

use serde_json::{Value, json};
#[cfg(windows)]
use windows::Win32::{
    System::Com::CoTaskMemFree,
    UI::Shell::{FOLDERID_Documents, KF_FLAG_DEFAULT, SHGetKnownFolderPath},
};

#[derive(Default)]
pub struct State {
    pub open: Option<PathBuf>,
    pub pinned: Vec<PathBuf>,
    /// Opened from outside the notes folder.
    pub known: Vec<PathBuf>,
    pub plain: bool,
    /// The font the notes are seen in.
    pub font: String,
    pub tabs: Vec<PathBuf>,
}

/// Where what is not a note is kept.
#[cfg(windows)]
pub fn data() -> PathBuf {
    PathBuf::from(std::env::var_os("APPDATA").unwrap_or_default()).join("Talis Notes")
}

/// Where what is not a note is kept: `~/.config/talis-notes`.
#[cfg(not(windows))]
pub fn data() -> PathBuf {
    talis_shared::theme::config_dir().join("talis-notes")
}

fn state_file() -> PathBuf {
    data().join("state.json")
}

/// The user's Documents folder, as `~/.config/user-dirs.dirs` says (`XDG_DOCUMENTS_DIR="$HOME/Documentos"`).
#[cfg(not(windows))]
pub fn folder() -> PathBuf {
    let home = PathBuf::from(std::env::var_os("HOME").unwrap_or_default());
    let dirs = fs::read_to_string(talis_shared::theme::config_dir().join("user-dirs.dirs")).unwrap_or_default();
    let documents = dirs.lines().find_map(|l| l.strip_prefix("XDG_DOCUMENTS_DIR=")).map(|v| v.trim().trim_matches('"').replace("$HOME", &home.to_string_lossy()));
    documents.map(PathBuf::from).filter(|d| d.is_absolute() && d != &home).unwrap_or_else(|| home.join("Documents")).join("Talis Notes")
}

#[cfg(windows)]
pub fn folder() -> PathBuf {
    let documents = unsafe {
        SHGetKnownFolderPath(&FOLDERID_Documents, KF_FLAG_DEFAULT, None).ok().and_then(|raw| {
            let path = raw.to_string().ok();
            CoTaskMemFree(Some(raw.0.cast()));
            path
        })
    };
    documents.map(PathBuf::from).unwrap_or_else(|| PathBuf::from(std::env::var_os("USERPROFILE").unwrap_or_default())).join("Talis Notes")
}

impl State {
    pub fn load() -> State {
        let value: Value = fs::read_to_string(state_file()).ok().and_then(|t| serde_json::from_str(&t).ok()).unwrap_or_default();
        let paths = |key: &str| value[key].as_array().map(|a| a.iter().filter_map(|v| v.as_str()).map(PathBuf::from).collect()).unwrap_or_default();
        State { open: value["open"].as_str().map(PathBuf::from), pinned: paths("pinned"), known: paths("known"), plain: value["plain"] == true, font: value["font"].as_str().unwrap_or_default().to_string(), tabs: paths("tabs") }
    }

    pub fn save(&self) {
        let value = json!({ "open": self.open, "pinned": self.pinned, "known": self.known, "plain": self.plain, "font": self.font, "tabs": self.tabs });
        let file = state_file();
        let _ = file.parent().map(fs::create_dir_all);
        let _ = write(&file, &value.to_string());
    }

    /// A note changed its path (renamed) or is gone.
    pub fn moved(&mut self, from: &Path, to: Option<&Path>) {
        for list in [&mut self.pinned, &mut self.known, &mut self.tabs] {
            if let Some(i) = list.iter().position(|p| p == from) {
                match to {
                    Some(to) => list[i] = to.to_path_buf(),
                    None => drop(list.remove(i)),
                }
            }
        }
        if self.open.as_deref() == Some(from) {
            self.open = to.map(Path::to_path_buf);
        }
    }

    pub fn toggle_pin(&mut self, path: &Path) {
        match self.pinned.iter().position(|p| p == path) {
            Some(i) => drop(self.pinned.remove(i)),
            None => self.pinned.push(path.to_path_buf()),
        }
    }
}

pub struct Note {
    pub path: PathBuf,
    pub changed: SystemTime,
}

pub fn name(path: &Path) -> String {
    path.file_stem().unwrap_or_default().to_string_lossy().into_owned()
}

pub fn is_markdown(path: &Path) -> bool {
    path.extension().is_some_and(|e| e.eq_ignore_ascii_case("md"))
}

/// The pinned notes and the rest, the last written first.
pub fn list(state: &State, folder: &Path) -> (Vec<Note>, Vec<Note>) {
    let inside = fs::read_dir(folder).into_iter().flatten().flatten().map(|e| e.path()).filter(|p| {
        is_markdown(p) || p.extension().is_some_and(|e| e.eq_ignore_ascii_case("txt"))
    });
    let mut paths: Vec<PathBuf> = inside.chain(state.known.iter().cloned()).chain(state.pinned.iter().cloned()).collect();
    paths.sort();
    paths.dedup();
    let mut notes: Vec<Note> = paths.into_iter().filter_map(|path| Some(Note { changed: fs::metadata(&path).ok()?.modified().ok()?, path })).collect();
    notes.sort_by(|a, b| b.changed.cmp(&a.changed));
    notes.into_iter().partition(|n| state.pinned.contains(&n.path))
}

/// A file as text with `\n` ends, and how it had them, to write it back the same way.
pub struct Text {
    pub text: String,
    pub crlf: bool,
    pub bom: bool,
}

/// Fails on what is not UTF-8: opening it and saving would ruin it.
pub fn read(path: &Path) -> std::io::Result<Text> {
    let raw = fs::read_to_string(path)?;
    let bom = raw.starts_with('\u{feff}');
    let raw = raw.trim_start_matches('\u{feff}');
    Ok(Text { crlf: raw.contains("\r\n"), text: raw.replace("\r\n", "\n"), bom })
}

pub fn encode(text: &str, crlf: bool, bom: bool) -> String {
    let text = if crlf { text.replace('\n', "\r\n") } else { text.to_string() };
    if bom { format!("\u{feff}{text}") } else { text }
}

/// Written aside and then swapped in, so that a failure halfway does not leave the note cut.
pub fn write(path: &Path, content: &str) -> std::io::Result<()> {
    let mut aside = path.as_os_str().to_owned();
    aside.push(".talis-tmp");
    fs::write(&aside, content)?;
    fs::rename(&aside, path)
}

/// The `#words` of a text: not the headings, not the `#part` of a link, not what is inside an address.
pub fn tags(text: &str) -> Vec<String> {
    let mut found: Vec<String> = text
        .split(|c: char| c.is_whitespace() || ",;()".contains(c))
        .filter_map(|word| word.strip_prefix('#'))
        .map(|tag| tag.trim_end_matches(['.', ':', '!', '?']).to_lowercase())
        .filter(|tag| tag.chars().any(char::is_alphabetic) && tag.chars().all(|c| c.is_alphanumeric() || "-_/".contains(c)))
        .collect();
    found.sort();
    found.dedup();
    found
}

/// Whether the note is one of those searched: by its name or what is in it, or by a `#tag`.
pub fn matches(name: &str, text: &str, wanted: &str) -> bool {
    let wanted = wanted.trim().to_lowercase();
    match wanted.strip_prefix('#') {
        Some(tag) if !tag.is_empty() => tags(text).iter().any(|t| t.starts_with(tag)),
        _ => name.to_lowercase().contains(&wanted) || text.to_lowercase().contains(&wanted),
    }
}

/// Keeps what is on disk in a file beside the note, before writing over it.
pub fn set_aside(path: &Path, content: &str) -> std::io::Result<PathBuf> {
    let folder = path.parent().unwrap_or(Path::new("."));
    let plain = !is_markdown(path);
    let copy = create(folder, &format!("{} (other)", name(path)), plain)?;
    fs::write(&copy, content)?;
    Ok(copy)
}

/// Saves a pasted picture beside the note; returns the line that shows it.
pub fn keep_picture(note: &Path, extension: &str, bytes: &[u8]) -> std::io::Result<String> {
    let folder_name = format!("{}.assets", name(note));
    let folder = note.parent().unwrap_or(Path::new(".")).join(&folder_name);
    fs::create_dir_all(&folder)?;
    let millis = SystemTime::now().duration_since(SystemTime::UNIX_EPOCH).unwrap_or_default().as_millis();
    let file = format!("image-{millis}.{extension}");
    fs::write(folder.join(&file), bytes)?;
    Ok(format!("![]({}/{file})", folder_name.replace(' ', "%20")))
}

/// The note of a day, made if it is not there.
pub fn daily(folder: &Path, date: &str) -> std::io::Result<PathBuf> {
    fs::create_dir_all(folder)?;
    let path = folder.join(format!("{date}.md"));
    match fs::File::create_new(&path) {
        Err(e) if e.kind() != std::io::ErrorKind::AlreadyExists => Err(e),
        _ => Ok(path),
    }
}

/// A new empty note that replaces nothing.
pub fn create(folder: &Path, base: &str, plain: bool) -> std::io::Result<PathBuf> {
    fs::create_dir_all(folder)?;
    let extension = if plain { "txt" } else { "md" };
    let mut n = 1;
    loop {
        let name = if n == 1 { format!("{base}.{extension}") } else { format!("{base} {n}.{extension}") };
        let path = folder.join(name);
        match fs::File::create_new(&path) {
            Ok(_) => return Ok(path),
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => n += 1,
            Err(e) => return Err(e),
        }
    }
}

/// The path with another name, if the name can be used and is free.
pub fn rename(path: &Path, wanted: &str) -> Option<PathBuf> {
    let clean: String = wanted.chars().filter(|c| !c.is_control() && !r#"\/:*?"<>|"#.contains(*c)).collect();
    let clean = clean.trim().trim_end_matches('.');
    if clean.is_empty() || clean == name(path) {
        return None;
    }
    let extension = path.extension().unwrap_or_default().to_string_lossy();
    let to = path.with_file_name(format!("{clean}.{extension}"));
    // Only a change of capitals may find itself there.
    let free = !to.exists() || clean.to_lowercase() == name(path).to_lowercase();
    (free && fs::rename(path, &to).is_ok()).then_some(to)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_note_is_written_back_as_it_was_and_never_over_another() {
        let folder = std::env::temp_dir().join(format!("talis-notes-test-{}", std::process::id()));
        let first = create(&folder, "a", false).unwrap();
        let second = create(&folder, "a", false).unwrap();
        assert_eq!(name(&second), "a 2");

        let original = "\u{feff}# t\r\nx\r\n";
        write(&first, original).unwrap();
        let read_back = read(&first).unwrap();
        assert_eq!(read_back.text, "# t\nx\n");
        assert_eq!(encode(&read_back.text, read_back.crlf, read_back.bom), original);

        assert_eq!(rename(&second, "a"), None);
        assert_eq!(rename(&second, "  ?? "), None);
        assert_eq!(name(&rename(&second, "b: c.").unwrap()), "b c");

        fs::write(&first, [0xff, 0xfe, 0x00]).unwrap();
        assert!(read(&first).is_err());
        fs::remove_dir_all(folder).unwrap();
    }

    #[test]
    fn tags_are_found_and_searched() {
        let text = "# Title\nsee [[a#part]] #Idea, #work/home. #1 http://x/#no";
        assert_eq!(tags(text), ["idea", "work/home"]);
        assert!(matches("n", text, "#ide") && matches("n", text, "TITLE") && matches("Name", "", "am"));
        assert!(!matches("n", text, "#part"));
    }
}
