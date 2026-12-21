//! What every program of the suite needs to install itself for the current user, without administrator rights.

use std::{fs, io, path::{Path, PathBuf}, process::Command, time::Duration};

use crate::i18n::{tr, trf};

#[cfg(windows)]
const NO_WINDOW: u32 = 0x0800_0000;

pub fn words(args: &[&str]) -> Vec<String> {
    args.iter().map(|a| (*a).to_owned()).collect()
}

#[cfg(windows)]
/// Runs `reg.exe` commands. When unregistering, something not existing is not a failure.
pub fn run_registry(commands: Vec<Vec<String>>, tolerant: bool) -> io::Result<()> {
    use std::os::windows::process::CommandExt as _;
    for args in commands {
        let status = Command::new("reg.exe").args(&args).creation_flags(NO_WINDOW).stdout(std::process::Stdio::null()).stderr(std::process::Stdio::null()).status()?;
        if !status.success() && !tolerant {
            return Err(io::Error::other(trf!("reg {} failed", "reg {} falló", args.join(" "))));
        }
    }
    Ok(())
}

/// Puts `source` at `target`, setting the current one aside as `old` first (a running .exe cannot be overwritten, but it
/// can be renamed, so it updates with windows open). If the copy fails or does not arrive whole, the previous one
/// comes back: there is never a moment, after this returns, with no program installed.
pub fn replace_exe(source: &Path, target: &Path, old: &Path) -> io::Result<()> {
    let _ = fs::remove_file(old);
    let had = target.is_file();
    if had {
        fs::rename(target, old)?;
    }
    let copied = fs::copy(source, target).and_then(|bytes| match bytes == fs::metadata(source)?.len() {
        true => Ok(()),
        false => Err(io::Error::other(tr("the copy is incomplete", "la copia quedó incompleta"))),
    });
    if let Err(e) = copied {
        if had {
            roll_back(target, old);
        }
        return Err(e);
    }
    Ok(())
}

/// Brings back the version set aside by `replace_exe`. True if there is one to bring back and it is back.
pub fn roll_back(target: &Path, old: &Path) -> bool {
    if !old.is_file() {
        return false;
    }
    let _ = fs::remove_file(target);
    fs::rename(old, target).is_ok()
}

/// Starts a program that is meant to stay running (a tray program or a launcher) and tells if it stopped right
/// away, which is what a version that cannot start does.
pub fn start_staying(mut command: Command) -> io::Result<()> {
    let mut child = command.spawn()?;
    std::thread::sleep(Duration::from_millis(1500));
    match child.try_wait()? {
        Some(status) => Err(io::Error::other(trf!("the new version stopped right after starting ({status})", "la versión nueva se cerró al abrir ({status})"))),
        None => Ok(()),
    }
}

/// One line about a failed installation, kept in `setup-failed.log` in the program's folder: what went wrong and
/// whether the previous version came back. It has no file or folder names of the user.
pub fn log_failure(dir: &Path, version: &str, error: &io::Error, restored: bool) {
    let when = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs());
    let line = format!("{when} installing {version}: {error}; previous version {}\n", if restored { "restored" } else { "not restored" });
    let _ = fs::create_dir_all(dir);
    let _ = fs::OpenOptions::new().create(true).append(true).open(dir.join("setup-failed.log")).and_then(|mut f| io::Write::write_all(&mut f, line.as_bytes()));
}

pub fn env_dir(name: &str) -> io::Result<PathBuf> {
    std::env::var_os(name).map(PathBuf::from).ok_or_else(|| io::Error::other(trf!("{name} is missing", "falta {name}")))
}

/// Where a program gets installed: a user folder.
#[cfg(windows)]
pub fn install_dir(name: &str) -> io::Result<PathBuf> {
    Ok(env_dir("LOCALAPPDATA")?.join("Programs").join(name))
}

/// The user's data folder: `$XDG_DATA_HOME`, or `~/.local/share`.
#[cfg(not(windows))]
pub fn data_home() -> io::Result<PathBuf> {
    match std::env::var_os("XDG_DATA_HOME").filter(|v| !v.is_empty()) {
        Some(dir) => Ok(PathBuf::from(dir)),
        None => Ok(env_dir("HOME")?.join(".local/share")),
    }
}

/// Where a program gets installed: a user folder, `~/.local/share/Programs/<name>`.
#[cfg(not(windows))]
pub fn install_dir(name: &str) -> io::Result<PathBuf> {
    Ok(data_home()?.join("Programs").join(name))
}

#[cfg(windows)]
pub fn start_menu_link(name: &str) -> io::Result<PathBuf> {
    Ok(env_dir("APPDATA")?.join(format!(r"Microsoft\Windows\Start Menu\Programs\{name}.lnk")))
}

/// What the desktop calls a program: the name of its `.desktop` file, its icon and the `app_id` of its windows.
#[cfg(not(windows))]
pub fn app_slug(name: &str) -> String {
    name.to_lowercase().replace(' ', "-")
}

/// The launcher entry of the application menu: a `.desktop` file.
#[cfg(not(windows))]
pub fn start_menu_link(name: &str) -> io::Result<PathBuf> {
    Ok(data_home()?.join("applications").join(format!("{}.desktop", app_slug(name))))
}

#[cfg(not(windows))]
fn icon_file(name: &str, size: u32) -> io::Result<PathBuf> {
    Ok(data_home()?.join("icons/hicolor").join(format!("{size}x{size}")).join("apps").join(format!("{}.png", name.to_lowercase().replace(' ', "-"))))
}

/// Puts the icon of the program where the desktop looks for it, taking the pictures out of its `.ico` (the same
/// file Windows uses, made of PNGs).
#[cfg(not(windows))]
pub fn install_icon(name: &str, ico: &[u8]) -> io::Result<()> {
    let count = ico.get(4..6).map_or(0, |c| usize::from(u16::from_le_bytes([c[0], c[1]])));
    for i in 0..count {
        let Some(entry) = ico.get(6 + 16 * i..22 + 16 * i) else { break };
        let width = if entry[0] == 0 { 256 } else { u32::from(entry[0]) };
        let len = u32::from_le_bytes([entry[8], entry[9], entry[10], entry[11]]) as usize;
        let at = u32::from_le_bytes([entry[12], entry[13], entry[14], entry[15]]) as usize;
        // The desktop draws it at 48, 64 or 128 and scales the rest.
        if [48, 64, 128, 256].contains(&width)
            && let Some(png) = ico.get(at..at + len)
            && png.starts_with(b"\x89PNG")
        {
            let file = icon_file(name, width)?;
            fs::create_dir_all(file.parent().unwrap_or(&PathBuf::new()))?;
            fs::write(file, png)?;
        }
    }
    Ok(())
}

#[cfg(not(windows))]
pub fn remove_icon(name: &str) {
    for size in [48, 64, 128, 256] {
        if let Ok(file) = icon_file(name, size) {
            let _ = fs::remove_file(file);
        }
    }
}

/// Puts the program in the Start menu.
#[cfg(windows)]
pub fn start_menu_shortcut(name: &str, target: &std::path::Path) -> io::Result<()> {
    use std::os::windows::process::CommandExt as _;
    // Paths go through environment variables: that way they need no escaping inside the command.
    let script = "$s = (New-Object -ComObject WScript.Shell).CreateShortcut($env:TALIS_LINK); $s.TargetPath = $env:TALIS_EXE; $s.Save()";
    let status = Command::new("powershell.exe")
        .args(["-NoProfile", "-Command", script])
        .env("TALIS_LINK", start_menu_link(name)?)
        .env("TALIS_EXE", target)
        .creation_flags(NO_WINDOW)
        .status()?;
    match status.success() {
        true => Ok(()),
        false => Err(io::Error::other(tr("could not create the Start menu shortcut", "no se pudo crear el acceso del menú Inicio"))),
    }
}

/// Puts the program in the application menu, with a `.desktop` file (it is plain text: nothing runs to make it).
#[cfg(not(windows))]
pub fn start_menu_shortcut(name: &str, target: &std::path::Path) -> io::Result<()> {
    desktop_entry(name, target, &[])
}

/// The same, offering the program for those MIME types in "Open with" (`text/markdown`).
#[cfg(not(windows))]
pub fn desktop_entry(name: &str, target: &std::path::Path, mime: &[&str]) -> io::Result<()> {
    // Inside quotes, the Exec key wants these four escaped.
    let exec = target.display().to_string().replace('\\', r"\\").replace('"', "\\\"").replace('$', "\\$").replace('`', "\\`");
    let link = start_menu_link(name)?;
    if let Some(parent) = link.parent() {
        fs::create_dir_all(parent)?;
    }
    fs::write(link, format!("[Desktop Entry]\nType=Application\nName={name}\nExec=\"{exec}\" %F\nIcon={}\nTerminal=false\nCategories=Utility;\nStartupNotify=false\n{}", app_slug(name), if mime.is_empty() { String::new() } else { format!("MimeType={};\n", mime.join(";")) }))
}

/// What there is to know about an installed program, where Linux has no "Installed apps": its version, in a file.
#[cfg(not(windows))]
pub fn write_version(dir: &Path, version: &str) -> io::Result<()> {
    fs::write(dir.join("version"), version)
}

#[cfg(not(windows))]
pub fn installed_version(dir: &Path) -> Option<String> {
    fs::read_to_string(dir.join("version")).ok().map(|v| v.trim().to_owned()).filter(|v| !v.is_empty())
}
