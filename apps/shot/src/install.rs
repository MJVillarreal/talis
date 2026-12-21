//! Installing for the current user: the program, the Start menu, "Installed apps" and starting with Windows.

use std::{fs, io, os::windows::process::CommandExt, process::Command};

use talis_shared::{
    i18n::tr,
    install::{install_dir, log_failure, replace_exe, roll_back, run_registry, start_menu_link, start_menu_shortcut, start_staying, words},
    setup,
    theme::Lucide,
};

use crate::{shortcut, tray};

const APP: &str = "Talis Shot";
const EXE: &str = "talis-shot.exe";
const RUN: &str = r"HKCU\Software\Microsoft\Windows\CurrentVersion\Run";
const AUTOSTART: &str = "TalisShot";
const UNINSTALL: &str = r"HKCU\Software\Microsoft\Windows\CurrentVersion\Uninstall\Talis Shot";

fn installed() -> bool {
    install_dir(APP).is_ok_and(|dir| dir.join(EXE).is_file())
}

/// Is this the installed copy, and not a downloaded or development one?
pub fn running_installed() -> bool {
    let target = install_dir(APP).map(|dir| dir.join(EXE));
    std::env::current_exe().is_ok_and(|exe| target.is_ok_and(|target| exe.to_string_lossy().eq_ignore_ascii_case(&target.to_string_lossy())))
}

fn autostarts() -> bool {
    Command::new("reg.exe").args(["query", RUN, "/v", AUTOSTART]).creation_flags(0x0800_0000).output().is_ok_and(|out| out.status.success())
}

/// Copies this executable to its place, records the version and starts it again.
pub fn update() -> io::Result<()> {
    let source = std::env::current_exe()?;
    let dir = install_dir(APP)?;
    let target = dir.join(EXE);
    fs::create_dir_all(&dir)?;
    tray::stop();
    let old = dir.join("talis-shot.old.exe");
    let swapped = source != target;
    let done = (|| {
        if swapped {
            replace_exe(&source, &target, &old)?;
        }
        let exe = target.display().to_string();
        let entry = [("DisplayName", APP.to_owned()), ("DisplayVersion", env!("CARGO_PKG_VERSION").to_owned()), ("DisplayIcon", exe.clone()), ("Publisher", APP.to_owned()), ("UninstallString", format!("\"{exe}\" --uninstall"))];
        run_registry(entry.iter().map(|(name, value)| words(&["add", UNINSTALL, "/v", name, "/d", value, "/f"])).collect(), false)?;
        start_staying(Command::new(&target))
    })();
    if let Err(e) = &done {
        // The previous version comes back and opens again.
        let restored = swapped && roll_back(&target, &old);
        log_failure(&dir, env!("CARGO_PKG_VERSION"), e, restored);
        if restored {
            let _ = Command::new(&target).spawn();
        }
    }
    done
}

pub fn install(autostart: bool) -> io::Result<()> {
    update()?;
    let target = install_dir(APP)?.join(EXE);
    start_menu_shortcut(APP, &target)?;
    set_autostart(autostart)
}

/// Starts with Windows or not. It is also a switch in the menu of the icon, so it can be changed without the installer.
pub fn set_autostart(on: bool) -> io::Result<()> {
    if on {
        let command = format!("\"{}\"", install_dir(APP)?.join(EXE).display());
        run_registry(vec![words(&["add", RUN, "/v", AUTOSTART, "/d", &command, "/f"])], false)
    } else {
        run_registry(vec![words(&["delete", RUN, "/v", AUTOSTART, "/f"])], true)
    }
}

/// Does it start with Windows now?
pub fn starts_with_windows() -> bool {
    autostarts()
}

/// What is proposed when installing: what was already chosen or, from scratch, everything.
pub fn proposed() -> bool {
    !installed() || autostarts()
}

pub fn uninstall() -> io::Result<()> {
    run_registry(vec![words(&["delete", RUN, "/v", AUTOSTART, "/f"]), words(&["delete", UNINSTALL, "/f"])], true)?;
    tray::stop();
    let _ = fs::remove_file(start_menu_link(APP)?);
    // The remembered color.
    if let Some(data) = std::env::var_os("APPDATA") {
        let _ = fs::remove_dir_all(std::path::PathBuf::from(data).join(APP));
    }
    let dir = install_dir(APP)?;
    if std::env::current_exe().is_ok_and(|exe| exe.starts_with(&dir)) {
        // A running executable cannot be deleted: a hidden console does it a moment later.
        Command::new("cmd.exe")
            .raw_arg(format!("/c ping -n 4 127.0.0.1 >nul & rmdir /s /q \"{}\"", dir.display()))
            .current_dir(std::env::temp_dir())
            .creation_flags(0x0800_0000)
            .spawn()?;
    } else if dir.exists() {
        fs::remove_dir_all(dir)?;
    }
    Ok(())
}

/// What is shown when the installer is opened by hand.
pub fn product() -> setup::Product {
    setup::Product {
        name: APP,
        version: env!("CARGO_PKG_VERSION"),
        icon: Lucide::Crop,
        installed: installed(),
        choices: vec![setup::Choice { icon: Lucide::Power, title: tr("Start with Windows", "Arrancar con Windows").into(), detail: tr("So the shortcut always works.", "Para que el atajo funcione siempre.").into(), on: proposed() }],
        install: |on| install(on[0]),
        // It is already running: opening it means a first capture.
        open: || {
            tray::ask_capture();
            Ok(())
        },
        tip: Some(setup::Tip {
            choice: 0,
            keys: vec![shortcut::label(&shortcut::current()).into()],
            text: tr("captures from anywhere. Close other capture programs that use it", "captura desde cualquier lado. No tiene que haber otro programa de captura usándola").into(),
            button: tr("Try it now", "Probarlo ahora").into(),
            run: || {
                tray::ask_capture();
            },
        }),
    }
}
