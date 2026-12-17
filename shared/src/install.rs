//! What every program of the suite needs to install itself for the current user, without administrator rights.

use std::{fs, io, os::windows::process::CommandExt, path::{Path, PathBuf}, process::Command, time::Duration};

use crate::i18n::{tr, trf};

const NO_WINDOW: u32 = 0x0800_0000;

pub fn words(args: &[&str]) -> Vec<String> {
    args.iter().map(|a| (*a).to_owned()).collect()
}

/// Runs `reg.exe` commands. When unregistering, something not existing is not a failure.
pub fn run_registry(commands: Vec<Vec<String>>, tolerant: bool) -> io::Result<()> {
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
pub fn install_dir(name: &str) -> io::Result<PathBuf> {
    Ok(env_dir("LOCALAPPDATA")?.join("Programs").join(name))
}

pub fn start_menu_link(name: &str) -> io::Result<PathBuf> {
    Ok(env_dir("APPDATA")?.join(format!(r"Microsoft\Windows\Start Menu\Programs\{name}.lnk")))
}

/// Puts the program in the Start menu.
pub fn start_menu_shortcut(name: &str, target: &std::path::Path) -> io::Result<()> {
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
