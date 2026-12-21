//! What Windows keeps in its Start menu, Linux keeps in `.desktop` files: the programs the launcher offers, how
//! to start them and the icon each one draws.

use std::{
    collections::HashSet,
    fs,
    path::{Path, PathBuf},
    process::{Command, Stdio},
};

/// A program as its `.desktop` file describes it.
pub struct Entry {
    pub name: String,
    /// The file it was read from.
    pub file: PathBuf,
    /// The program it starts, when it is a file of its own.
    pub target: Option<PathBuf>,
}

fn data_dirs() -> Vec<PathBuf> {
    let home = std::env::var_os("XDG_DATA_HOME").filter(|v| !v.is_empty()).map(PathBuf::from).or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".local/share")));
    let system = std::env::var("XDG_DATA_DIRS").ok().filter(|v| !v.is_empty()).unwrap_or_else(|| "/usr/local/share:/usr/share".to_owned());
    home.into_iter().chain(system.split(':').filter(|d| !d.is_empty()).map(PathBuf::from)).collect()
}

/// The keys of the `[Desktop Entry]` group.
struct Keys(Vec<(String, String)>);

impl Keys {
    fn parse(text: &str) -> Keys {
        let mut inside = false;
        let mut keys = Vec::new();
        for line in text.lines().map(str::trim) {
            if line.starts_with('[') {
                inside = line == "[Desktop Entry]";
            } else if inside && let Some((key, value)) = line.split_once('=') {
                keys.push((key.trim().to_owned(), value.trim().to_owned()));
            }
        }
        Keys(keys)
    }

    fn get(&self, key: &str) -> Option<&str> {
        self.0.iter().find(|(k, _)| k == key).map(|(_, v)| v.as_str())
    }

    fn yes(&self, key: &str) -> bool {
        self.get(key) == Some("true")
    }

    /// `Name` in the language of the session when it has one.
    fn localized(&self, key: &str) -> Option<&str> {
        let lang = ["LC_ALL", "LC_MESSAGES", "LANG"].iter().filter_map(|v| std::env::var(v).ok()).find(|v| !v.is_empty()).unwrap_or_default();
        let lang = lang.split('.').next().unwrap_or_default();
        let short = lang.split('_').next().unwrap_or_default();
        [lang, short].iter().filter(|l| !l.is_empty()).find_map(|l| self.get(&format!("{key}[{l}]"))).or_else(|| self.get(key))
    }
}

fn desktops() -> Vec<String> {
    std::env::var("XDG_CURRENT_DESKTOP").unwrap_or_default().split(':').filter(|d| !d.is_empty()).map(str::to_owned).collect()
}

/// `Exec` without the codes that stand for files and the like (`%u`, `%F`…), cut into its words.
pub fn words(exec: &str) -> Vec<String> {
    let (mut parts, mut current, mut quoted, mut started) = (Vec::new(), String::new(), false, false);
    let mut chars = exec.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '"' => (quoted, started) = (!quoted, true),
            '\\' if quoted => {
                if let Some(next) = chars.next() {
                    current.push(next);
                }
            }
            '%' => match chars.next() {
                Some('%') => (current.push('%'), started = true).1,
                // Codes with nothing to stand for.
                _ => {}
            },
            c if c.is_whitespace() && !quoted => {
                if started {
                    parts.push(std::mem::take(&mut current));
                    started = false;
                }
            }
            c => (current.push(c), started = true).1,
        }
    }
    if started {
        parts.push(current);
    }
    parts.retain(|p| !p.is_empty());
    parts
}

fn on_the_path(name: &str) -> Option<PathBuf> {
    if name.contains('/') {
        return Some(PathBuf::from(name)).filter(|p| p.is_file());
    }
    std::env::split_paths(&std::env::var_os("PATH")?).map(|dir| dir.join(name)).find(|p| p.is_file())
}

fn read(file: &Path) -> Option<(Keys, Entry)> {
    let keys = Keys::parse(&fs::read_to_string(file).ok()?);
    if keys.get("Type") != Some("Application") || keys.yes("NoDisplay") || keys.yes("Hidden") {
        return None;
    }
    let here = desktops();
    let listed = |key: &str| keys.get(key).map(|v| v.split(';').filter(|s| !s.is_empty()).map(str::to_owned).collect::<Vec<_>>());
    if listed("OnlyShowIn").is_some_and(|only| !only.iter().any(|d| here.contains(d))) || listed("NotShowIn").is_some_and(|not| not.iter().any(|d| here.contains(d))) {
        return None;
    }
    // A program that is gone leaves its entry behind sometimes.
    if keys.get("TryExec").is_some_and(|t| on_the_path(t).is_none()) {
        return None;
    }
    let name = keys.localized("Name")?.to_owned();
    let target = words(keys.get("Exec")?).into_iter().next().and_then(|first| on_the_path(&first));
    Some((keys, Entry { name, file: file.to_owned(), target }))
}

/// Every program of the application menu: the ones of the user first, so they win over the system's.
pub fn programs() -> Vec<Entry> {
    fn walk(base: &Path, dir: &Path, seen: &mut HashSet<String>, found: &mut Vec<Entry>) {
        let Ok(items) = fs::read_dir(dir) else { return };
        for item in items.flatten() {
            let path = item.path();
            if path.is_dir() {
                walk(base, &path, seen, found);
            } else if path.extension().is_some_and(|e| e == "desktop") {
                // `a/b.desktop` is `a-b.desktop`.
                let id = path.strip_prefix(base).map(|p| p.to_string_lossy().replace('/', "-")).unwrap_or_default();
                if seen.insert(id)
                    && let Some((_, entry)) = read(&path)
                {
                    found.push(entry);
                }
            }
        }
    }
    let (mut seen, mut found) = (HashSet::new(), Vec::new());
    for dir in data_dirs() {
        let apps = dir.join("applications");
        walk(&apps, &apps, &mut seen, &mut found);
    }
    found
}

/// Starts the program of a `.desktop` file.
pub fn start(file: &Path) {
    let quiet = |mut command: Command| command.stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).spawn();
    // `gio` knows what the file asks for: a terminal, being activated through the bus…
    let mut gio = Command::new("gio");
    gio.arg("launch").arg(file);
    if quiet(gio).is_ok() {
        return;
    }
    let Some((keys, _)) = read(file) else { return };
    let mut words = words(keys.get("Exec").unwrap_or_default()).into_iter();
    if let Some(first) = words.next() {
        let mut command = Command::new(first);
        command.args(words);
        let _ = quiet(command);
    }
}

/// Starts it as the administrator (`pkexec` asks for the password).
pub fn start_as_admin(program: &Path) {
    let _ = Command::new("pkexec").arg(program).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).spawn();
}

fn config_home() -> PathBuf {
    talis_shared::theme::config_dir()
}

/// The icon theme of the desktop, if it says so.
fn theme() -> Option<String> {
    let read = |file: PathBuf, group: &str, key: &str| {
        let text = fs::read_to_string(file).ok()?;
        let mut inside = false;
        text.lines().map(str::trim).find_map(|line| {
            if line.starts_with('[') {
                inside = line == group;
                None
            } else if inside { line.strip_prefix(key)?.strip_prefix('=').map(str::to_owned) } else { None }
        })
    };
    read(config_home().join("kdeglobals"), "[Icons]", "Theme")
        .or_else(|| read(config_home().join("gtk-3.0/settings.ini"), "[Settings]", "gtk-icon-theme-name"))
        .filter(|t| !t.is_empty())
}

/// The file that draws `name` (a name in the icon themes, or a path).
pub fn icon_file(name: &str) -> Option<PathBuf> {
    if name.starts_with('/') {
        return Some(PathBuf::from(name)).filter(|p| p.is_file());
    }
    // A name with its extension is also given.
    let name = name.strip_suffix(".png").or_else(|| name.strip_suffix(".svg")).unwrap_or(name);
    let mut themes: Vec<String> = theme().into_iter().collect();
    themes.extend(["hicolor", "breeze", "Adwaita"].map(str::to_owned));
    let sizes = ["256x256", "128x128", "512x512", "64x64", "48x48", "scalable", "96x96", "32x32", "256", "128", "64", "48", "32", "22"];
    for base in data_dirs().iter().map(|d| d.join("icons")).chain(std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".icons"))) {
        for theme in &themes {
            let root = base.join(theme);
            for size in sizes {
                // Two layouts: `256x256/apps/x.png` and `apps/256/x.svg`.
                for (kind, relative) in [("png", format!("{size}/apps")), ("svg", format!("{size}/apps")), ("svg", format!("apps/{size}")), ("png", format!("apps/{size}"))] {
                    let file = root.join(&relative).join(format!("{name}.{kind}"));
                    if file.is_file() {
                        return Some(file);
                    }
                }
            }
        }
    }
    ["png", "svg"].iter().map(|kind| PathBuf::from(format!("/usr/share/pixmaps/{name}.{kind}"))).find(|p| p.is_file())
}

/// The icon a `.desktop` file asks for.
pub fn icon_of(file: &Path) -> Option<PathBuf> {
    let keys = Keys::parse(&fs::read_to_string(file).ok()?);
    icon_file(keys.get("Icon")?)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn exec_loses_its_codes() {
        assert_eq!(words(r#"firefox %u"#), ["firefox"]);
        assert_eq!(words(r#"env A=1 "/opt/my app/run" --new-window %F"#), ["env", "A=1", "/opt/my app/run", "--new-window"]);
        assert_eq!(words(r#"sh -c "echo 100%% \"x\"""#), ["sh", "-c", r#"echo 100% "x""#]);
    }

    #[test]
    fn keys_come_in_the_language_of_the_session() {
        let keys = Keys::parse("[Desktop Entry]\nName=Files\nName[es]=Archivos\n[Desktop Action x]\nName=Other\n");
        assert_eq!(keys.get("Name"), Some("Files"));
        assert_eq!(keys.get("Name[es]"), Some("Archivos"));
    }
}
