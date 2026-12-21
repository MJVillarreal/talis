//! Installing for the current user: the program, the Start menu, "Installed apps" and "Open with".

use std::{fs, io, os::windows::process::CommandExt, process::Command};

use talis_shared::{
    i18n::tr,
    install::{install_dir, log_failure, replace_exe, roll_back, run_registry, start_menu_link, start_menu_shortcut, start_staying, words},
    setup,
    theme::Lucide,
};
use windows::{
    Win32::{Foundation::*, System::Threading::*, UI::WindowsAndMessaging::*},
    core::{HSTRING, PCWSTR},
};

const APP: &str = "Talis Notes";
const EXE: &str = "talis-notes.exe";
const UNINSTALL: &str = r"HKCU\Software\Microsoft\Windows\CurrentVersion\Uninstall\Talis Notes";
/// How Windows knows a note of this program.
const KIND: &str = r"HKCU\Software\Classes\Talis.Note";
const EXTENSIONS: [&str; 2] = [r"HKCU\Software\Classes\.md\OpenWithProgids", r"HKCU\Software\Classes\.txt\OpenWithProgids"];

fn installed() -> bool {
    install_dir(APP).is_ok_and(|dir| dir.join(EXE).is_file())
}

/// Is this the installed copy, and not a downloaded or development one?
pub fn running_installed() -> bool {
    let target = install_dir(APP).map(|dir| dir.join(EXE));
    std::env::current_exe().is_ok_and(|exe| target.is_ok_and(|target| exe.to_string_lossy().eq_ignore_ascii_case(&target.to_string_lossy())))
}

/// Closes the open window and waits for it: it holds the executable. Every change is already saved.
fn stop() {
    let title = HSTRING::from(APP);
    let mut after = None;
    while let Ok(window) = unsafe { FindWindowExW(None, after, PCWSTR::null(), PCWSTR(title.as_ptr())) } {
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
                WaitForSingleObject(process, 15_000);
                let _ = CloseHandle(process);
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
    let old = dir.join("talis-notes.old.exe");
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
        let restored = swapped && roll_back(&target, &old);
        log_failure(&dir, env!("CARGO_PKG_VERSION"), e, restored);
        if restored {
            let _ = Command::new(&target).spawn();
        }
    }
    done
}

fn forget_kind() -> io::Result<()> {
    let mut commands = vec![words(&["delete", KIND, "/f"])];
    commands.extend(EXTENSIONS.iter().map(|key| words(&["delete", key, "/v", "Talis.Note", "/f"])));
    run_registry(commands, true)
}

/// Is it offered in "Open with" now?
fn offered() -> bool {
    Command::new("reg").args(["query", EXTENSIONS[0], "/v", "Talis.Note"]).creation_flags(0x0800_0000).output().is_ok_and(|out| out.status.success())
}

/// Offered in "Open with" for `.md` and `.txt`, without taking the place of the program chosen today.
pub fn install(offer: bool) -> io::Result<()> {
    update()?;
    let target = install_dir(APP)?.join(EXE);
    start_menu_shortcut(APP, &target)?;
    if !offer {
        return forget_kind();
    }
    let open = format!("\"{}\" \"%1\"", target.display());
    let command = format!(r"{KIND}\shell\open\command");
    let mut commands = vec![words(&["add", KIND, "/ve", "/d", APP, "/f"]), words(&["add", &command, "/ve", "/d", &open, "/f"])];
    commands.extend(EXTENSIONS.iter().map(|key| words(&["add", key, "/v", "Talis.Note", "/t", "REG_SZ", "/f"])));
    run_registry(commands, false)
}

/// Removes the program and what it remembers. The notes stay where they are.
pub fn uninstall() -> io::Result<()> {
    forget_kind()?;
    run_registry(vec![words(&["delete", UNINSTALL, "/f"])], true)?;
    stop();
    let _ = fs::remove_file(start_menu_link(APP)?);
    let _ = fs::remove_dir_all(crate::store::data());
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

fn open_notes() -> io::Result<()> {
    Command::new(install_dir(APP)?.join(EXE)).spawn().map(drop)
}

/// What is shown when the installer is opened by hand.
pub fn product() -> setup::Product {
    setup::Product {
        name: APP,
        version: env!("CARGO_PKG_VERSION"),
        icon: Lucide::NotebookPen,
        installed: installed(),
        choices: vec![setup::Choice {
            icon: Lucide::FileText,
            title: tr("Show in \"Open with\"", "Aparecer en «Abrir con»").into(),
            detail: tr("For .md and .txt files.", "Para archivos .md y .txt.").into(),
            on: offered() || !installed(),
        }],
        install: |on| install(on[0]),
        open: open_notes,
        tip: None,
    }
}
