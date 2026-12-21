//! Installing for the current user: the program in `~/.local/share/Programs`, the application menu (a `.desktop`
//! file) and, if asked, "Open with" for `.md` and `.txt`. Nothing here needs administrator rights.

use std::{fs, io, process::Command};

use talis_shared::{
    i18n::tr,
    install::{desktop_entry, install_dir, installed_version, log_failure, replace_exe, roll_back, start_menu_link, start_staying, write_version},
    setup,
    theme::Lucide,
};

const APP: &str = "Talis Notes";
const EXE: &str = "talis-notes";

fn installed() -> bool {
    install_dir(APP).is_ok_and(|dir| dir.join(EXE).is_file())
}

/// Is this the installed copy, and not a downloaded or development one?
pub fn running_installed() -> bool {
    let target = install_dir(APP).map(|dir| dir.join(EXE));
    std::env::current_exe().is_ok_and(|exe| target.is_ok_and(|target| exe == target))
}

/// Copies this executable to its place, records the version and starts it again. A running program can be replaced
/// on Linux, but the old one is asked to quit so there are not two.
pub fn update() -> io::Result<()> {
    let source = std::env::current_exe()?;
    let dir = install_dir(APP)?;
    let target = dir.join(EXE);
    fs::create_dir_all(&dir)?;
    crate::single::stop();
    let old = dir.join("talis-notes.old");
    let swapped = source != target;
    let done = (|| {
        if swapped {
            replace_exe(&source, &target, &old)?;
        }
        write_version(&dir, env!("CARGO_PKG_VERSION"))?;
        start_staying(Command::new(&target))
    })();
    if let Err(e) = &done {
        let restored = swapped && roll_back(&target, &old);
        log_failure(&dir, env!("CARGO_PKG_VERSION"), e, restored);
        if restored {
            let _ = Command::new(&target).spawn();
        }
    }
    let _ = fs::remove_file(old);
    done
}

/// Is it offered in "Open with" now? Its entry says so.
fn offered() -> bool {
    start_menu_link(APP).ok().and_then(|file| fs::read_to_string(file).ok()).is_some_and(|text| text.contains("MimeType="))
}

/// Offered in "Open with" for `.md` and `.txt`, without taking the place of the program chosen today.
pub fn install(offer: bool) -> io::Result<()> {
    update()?;
    let target = install_dir(APP)?.join(EXE);
    talis_shared::install::install_icon(APP, include_bytes!("../assets/talis-notes.ico"))?;
    desktop_entry(APP, &target, if offer { &["text/markdown", "text/plain"] } else { &[] })
}

/// Removes the program and what it remembers. The notes stay where they are.
pub fn uninstall() -> io::Result<()> {
    crate::single::stop();
    let _ = fs::remove_file(start_menu_link(APP)?);
    talis_shared::install::remove_icon(APP);
    let _ = fs::remove_dir_all(crate::store::data());
    let dir = install_dir(APP)?;
    if dir.exists() {
        // Linux lets a running program be deleted.
        fs::remove_dir_all(dir)?;
    }
    Ok(())
}

fn open_notes() -> io::Result<()> {
    Command::new(install_dir(APP)?.join(EXE)).spawn().map(drop)
}

/// What is shown when the installer is opened by hand (`--setup`).
pub fn product() -> setup::Product {
    setup::Product {
        name: APP,
        version: env!("CARGO_PKG_VERSION"),
        icon: Lucide::NotebookPen,
        installed: installed() && installed_version(&install_dir(APP).unwrap_or_default()).is_some(),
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
