//! Installing for the current user: the program in `~/.local/share/Programs`, the application menu (a `.desktop` file),
//! its icon and, if asked, the Print Screen key. Nothing here needs administrator rights, and nothing stays running:
//! the desktop starts the program when the key is pressed.

use std::{fs, io, path::PathBuf, process::Command};

use talis_shared::{
    i18n::tr,
    install::{app_slug, data_home, install_dir, install_icon, installed_version, log_failure, remove_icon, replace_exe, roll_back, start_menu_link, write_version},
    setup,
    theme::Lucide,
};

const APP: &str = "Talis Shot";
const EXE: &str = "talis-shot";

/// Print Screen as Qt numbers it (`Qt::Key_Print`).
const PRINT: i32 = 0x0100_0009;
/// What Spectacle (Plasma's own tool) is started with besides Print Screen.
const SPECTACLE_OWN: i32 = 301_989_971;

fn installed() -> bool {
    install_dir(APP).is_ok_and(|dir| dir.join(EXE).is_file())
}

/// Where it is remembered that Print Screen was taken from Spectacle, to give it back.
fn taken() -> io::Result<PathBuf> {
    Ok(data_home()?.join("Programs").join(APP).join("print-taken"))
}

/// Plasma is the one desktop that lets a program assign a global shortcut to another by itself.
fn plasma() -> bool {
    std::env::var("XDG_CURRENT_DESKTOP").is_ok_and(|desktop| desktop.to_lowercase().contains("kde"))
}

/// Gives `action` of `component` exactly these keys, through Plasma's shortcut service.
fn set_keys(component: &str, action: &str, component_name: &str, action_name: &str, keys: &[i32]) -> bool {
    let mut args: Vec<String> = ["--user", "call", "org.kde.kglobalaccel", "/kglobalaccel", "org.kde.KGlobalAccel", "setShortcut", "asaiu", "4"].map(str::to_owned).to_vec();
    args.extend([component, action, component_name, action_name].map(str::to_owned));
    args.push(keys.len().to_string());
    args.extend(keys.iter().map(i32::to_string));
    // 4: do not load what was saved before.
    args.push("4".to_owned());
    Command::new("busctl").args(args).stdout(std::process::Stdio::null()).stderr(std::process::Stdio::null()).status().is_ok_and(|s| s.success())
}

/// Print Screen goes from Spectacle to this program, or comes back. The application menu entry is what Plasma runs.
fn set_print_key(on: bool) -> io::Result<()> {
    if !plasma() {
        return Ok(());
    }
    let entry = format!("{}.desktop", app_slug(APP));
    let spectacle = |keys: &[i32]| set_keys("org.kde.spectacle.desktop", "_launch", "Spectacle", "Iniciar Spectacle", keys);
    let ours = |keys: &[i32]| set_keys(&entry, "_launch", APP, APP, keys);
    let done = match on {
        true => spectacle(&[SPECTACLE_OWN]) && ours(&[PRINT]),
        false => ours(&[]) && spectacle(&[SPECTACLE_OWN, PRINT]),
    };
    if !done && on {
        return Err(io::Error::other(tr("could not assign Print Screen: this needs the KDE Plasma desktop", "no se pudo asignar Impr Pant: esto necesita el escritorio KDE Plasma")));
    }
    match on {
        true => fs::write(taken()?, ""),
        false => {
            let _ = fs::remove_file(taken()?);
            Ok(())
        }
    }
}

/// Copies this executable to its place and records the version. A running program can be replaced on Linux.
pub fn update() -> io::Result<()> {
    let source = std::env::current_exe()?;
    let dir = install_dir(APP)?;
    let target = dir.join(EXE);
    fs::create_dir_all(&dir)?;
    let old = dir.join("talis-shot.old");
    let swapped = source != target;
    let done = (|| {
        if swapped {
            replace_exe(&source, &target, &old)?;
        }
        write_version(&dir, env!("CARGO_PKG_VERSION"))
    })();
    if let Err(e) = &done {
        let restored = swapped && roll_back(&target, &old);
        log_failure(&dir, env!("CARGO_PKG_VERSION"), e, restored);
    }
    let _ = fs::remove_file(old);
    done
}

/// The entry of the application menu: it starts a capture, which is also what Print Screen runs.
fn entry(target: &std::path::Path) -> io::Result<()> {
    let exec = target.display().to_string().replace('\\', r"\\").replace('"', "\\\"").replace('$', "\\$").replace('`', "\\`");
    let file = start_menu_link(APP)?;
    if let Some(parent) = file.parent() {
        fs::create_dir_all(parent)?;
    }
    fs::write(
        file,
        format!("[Desktop Entry]\nType=Application\nName={APP}\nComment=Screenshots you can draw on\nExec=\"{exec}\" --capture\nIcon={}\nTerminal=false\nCategories=Graphics;Utility;\nStartupNotify=false\n", app_slug(APP)),
    )
}

/// Installs: the program, the application menu and, if chosen, the Print Screen key.
pub fn install(print_key: bool) -> io::Result<()> {
    update()?;
    let target = install_dir(APP)?.join(EXE);
    install_icon(APP, include_bytes!("../assets/talis-shot.ico"))?;
    entry(&target)?;
    set_print_key(print_key)
}

/// Removes the program and gives Print Screen back to Spectacle.
pub fn uninstall() -> io::Result<()> {
    let _ = set_print_key(false);
    let _ = fs::remove_file(start_menu_link(APP)?);
    remove_icon(APP);
    let dir = install_dir(APP)?;
    if dir.exists() {
        // Linux lets a running program be deleted.
        fs::remove_dir_all(dir)?;
    }
    Ok(())
}

fn capture() {
    if let Ok(dir) = install_dir(APP) {
        let _ = Command::new(dir.join(EXE)).arg("--capture").spawn();
    }
}

/// What is shown when the installer is opened by hand (`--setup`).
pub fn product() -> setup::Product {
    let mut choices = Vec::new();
    if plasma() {
        choices.push(setup::Choice {
            icon: Lucide::Camera,
            title: tr("Print Screen key", "Tecla Impr Pant").into(),
            detail: tr("Captures with Talis Shot instead of Spectacle. Turning it off gives the key back.", "Captura con Talis Shot en vez de Spectacle. Al apagarlo se le devuelve la tecla.").into(),
            on: taken().is_ok_and(|file| file.exists()) || !installed(),
        });
    }
    setup::Product {
        name: APP,
        version: env!("CARGO_PKG_VERSION"),
        icon: Lucide::Camera,
        installed: installed() && installed_version(&install_dir(APP).unwrap_or_default()).is_some(),
        choices,
        install: |on| install(on.first().copied().unwrap_or(false)),
        open: || Command::new(install_dir(APP)?.join(EXE)).arg("--capture").spawn().map(drop),
        tip: plasma().then(|| setup::Tip {
            choice: 0,
            keys: vec!["Print".into()],
            text: tr("captures the screen", "captura la pantalla").into(),
            button: tr("Try it now", "Probarlo ahora").into(),
            run: capture,
        }),
    }
}
