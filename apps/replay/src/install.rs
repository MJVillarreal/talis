//! Installing for the current user: the program, the Start menu, "Installed apps" and starting with Windows.

use std::{fs, io, os::windows::process::CommandExt, process::Command};

use talis_shared::{
    i18n::tr,
    install::{install_dir, log_failure, replace_exe, roll_back, run_registry, start_menu_link, start_menu_shortcut, start_staying, words},
    setup,
    theme::Lucide,
};
use windows::core::{HSTRING, PCWSTR};
use windows::Win32::{
    Foundation::*,
    System::Threading::*,
    UI::WindowsAndMessaging::*,
};

use crate::settings::{AUTOSTART, RUN, TITLE, autostarts};

const APP: &str = "Talis Replay";
const EXE: &str = "talis-replay.exe";
const UNINSTALL: &str = r"HKCU\Software\Microsoft\Windows\CurrentVersion\Uninstall\Talis Replay";

fn installed() -> bool {
    install_dir(APP).is_ok_and(|dir| dir.join(EXE).is_file())
}

/// Is this the installed copy, and not a downloaded or development one?
pub fn running_installed() -> bool {
    let target = install_dir(APP).map(|dir| dir.join(EXE));
    std::env::current_exe().is_ok_and(|exe| target.is_ok_and(|target| exe.to_string_lossy().eq_ignore_ascii_case(&target.to_string_lossy())))
}

/// Closes the recorder and its window, and waits for them: they hold the executable.
fn stop() {
    let title = HSTRING::from(TITLE);
    for (class, name) in [(crate::CLASS, PCWSTR::null()), (PCWSTR::null(), PCWSTR(title.as_ptr()))] {
        let mut after = None;
        while let Ok(window) = unsafe { FindWindowExW(None, after, class, name) } {
            after = Some(window);
            unsafe {
                let mut id = 0;
                GetWindowThreadProcessId(window, Some(&mut id));
                // The installer's own window has the same title.
                if id == std::process::id() {
                    continue;
                }
                let process = OpenProcess(PROCESS_SYNCHRONIZE, false, id);
                let _ = PostMessageW(Some(window), WM_CLOSE, WPARAM(0), LPARAM(0));
                if let Ok(process) = process {
                    // A recording is closed first, which takes a moment.
                    WaitForSingleObject(process, 15_000);
                    let _ = CloseHandle(process);
                }
            }
        }
    }
}

/// Copies this executable to its place, records the version and starts it again.
pub fn update() -> io::Result<()> {
    let source = std::env::current_exe()?;
    let dir = install_dir(APP)?;
    let target = dir.join(EXE);
    fs::create_dir_all(&dir)?;
    stop();
    let old = dir.join("talis-replay.old.exe");
    let swapped = source != target;
    let done = (|| {
        if swapped {
            replace_exe(&source, &target, &old)?;
        }
        let exe = target.display().to_string();
        let entry = [("DisplayName", APP.to_owned()), ("DisplayVersion", env!("CARGO_PKG_VERSION").to_owned()), ("DisplayIcon", exe.clone()), ("Publisher", "Talis".to_owned()), ("UninstallString", format!("\"{exe}\" --uninstall"))];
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
    if autostart {
        let command = format!("\"{}\"", target.display());
        run_registry(vec![words(&["add", RUN, "/v", AUTOSTART, "/d", &command, "/f"])], false)
    } else {
        run_registry(vec![words(&["delete", RUN, "/v", AUTOSTART, "/f"])], true)
    }
}

/// What is proposed when installing: what was already chosen or, from scratch, everything.
pub fn proposed() -> bool {
    !installed() || autostarts()
}

/// Removes the program and its settings. The clips stay.
pub fn uninstall() -> io::Result<()> {
    run_registry(vec![words(&["delete", RUN, "/v", AUTOSTART, "/f"]), words(&["delete", UNINSTALL, "/f"])], true)?;
    stop();
    let _ = fs::remove_file(start_menu_link(APP)?);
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

/// The window with the clips, from the installed copy.
fn open_clips() -> io::Result<()> {
    Command::new(install_dir(APP)?.join(EXE)).arg("--library").spawn().map(drop)
}

/// What is shown when the installer is opened by hand.
pub fn product() -> setup::Product {
    setup::Product {
        name: APP,
        version: env!("CARGO_PKG_VERSION"),
        icon: Lucide::Rewind,
        installed: installed(),
        choices: vec![setup::Choice { icon: Lucide::Power, title: tr("Start with Windows", "Arrancar con Windows").into(), detail: tr("So it is always ready to save.", "Para que siempre esté listo para guardar.").into(), on: proposed() }],
        install: |on| install(on[0]),
        open: open_clips,
        tip: Some(setup::Tip {
            choice: 0,
            keys: vec!["Ctrl".into(), "Alt".into(), "S".into()],
            text: tr("saves what just happened, from anywhere", "guarda lo que acaba de pasar, desde cualquier lado").into(),
            button: tr("See the clips", "Ver los clips").into(),
            run: || {
                let _ = open_clips();
            },
        }),
    }
}
