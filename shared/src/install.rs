//! What every program of the suite needs to install itself for the current user, without administrator rights.

use std::{io, os::windows::process::CommandExt, path::PathBuf, process::Command};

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
