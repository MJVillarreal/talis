//! How the resident launcher is reached on Linux. Its global shortcut comes from the desktop's portal
//! (`GlobalShortcuts`: Plasma and GNOME have it), so the desktop shows it among its shortcuts and the user can
//! change it there. Other Talis Files processes (the installer's "Try it now", Settings, `--toggle-launcher`, a
//! shortcut set by hand on a desktop without the portal) talk to it through a socket in the runtime folder.
//!
//! Both wait without doing anything: a thread in `accept` and one on a D-Bus signal.

use std::{
    fs,
    io::{Read, Write},
    os::unix::net::{UnixListener, UnixStream},
    path::PathBuf,
    time::Duration,
};

use ashpd::desktop::global_shortcuts::{BindShortcutsOptions, GlobalShortcuts, NewShortcut};
use futures::{StreamExt as _, channel::mpsc::{UnboundedSender, unbounded}};

use crate::config::{self, Hotkey};

/// What the desktop calls this program when it is asked to register it.
pub const APP_ID: &str = "dev.talis.Launcher";
const SHORTCUT: &str = "open";

fn socket() -> PathBuf {
    std::env::var_os("XDG_RUNTIME_DIR").map_or_else(std::env::temp_dir, PathBuf::from).join("talis-files-launcher.sock")
}

/// Is no other program using this shortcut? The desktop settles that when the shortcut is asked for.
pub fn available(_hotkey: Hotkey) -> bool {
    true
}

/// One word to the launcher that is running; `false` if there is none.
pub fn send(word: &str) -> bool {
    UnixStream::connect(socket()).and_then(|mut stream| stream.write_all(word.as_bytes())).is_ok()
}

pub fn open_running() {
    send("open");
}

pub fn reload_running() {
    send("reload");
}

/// The shortcut as the portal writes it: `LOGO+ALT+space`.
fn trigger(hotkey: Hotkey) -> &'static str {
    match hotkey {
        Hotkey::WinAltSpace => "LOGO+ALT+space",
        Hotkey::CtrlAltSpace => "CTRL+ALT+space",
        Hotkey::AltShiftSpace => "ALT+SHIFT+space",
        Hotkey::CtrlSpace => "CTRL+space",
    }
}

/// Asks the portal for the shortcut and tells `pressed` each time it is used. Returns when the session ends.
async fn portal(pressed: UnboundedSender<()>, hotkey: Hotkey) -> Result<(), ashpd::Error> {
    // A program that is not in a sandbox has to say who it is, or the portal does not know it.
    let _ = ashpd::register_host_app(ashpd::AppID::try_from(APP_ID)?).await;
    let shortcuts = GlobalShortcuts::new().await?;
    let session = shortcuts.create_session(Default::default()).await?;
    let wanted = [NewShortcut::new(SHORTCUT, crate::i18n::tr("Open the launcher", "Abrir el launcher")).preferred_trigger(trigger(hotkey))];
    let bound = shortcuts.bind_shortcuts(&session, &wanted, None, BindShortcutsOptions::default()).await?.response()?;
    // Plasma keeps what was proposed as the default and leaves the shortcut without a key until the user picks one.
    if bound.shortcuts().iter().all(|s| s.trigger_description().is_empty()) {
        let _ = give_key(hotkey).await;
    }
    // The key alone, if the settings say so (now that the shortcut exists, it can be given).
    sync_windows_key(config::Config::load(&config::file()).0.launcher.windows_key);
    crate::system::sync_explorer_key();
    let mut activated = shortcuts.receive_activated().await?;
    while let Some(event) = activated.next().await {
        if event.shortcut_id() == SHORTCUT && pressed.unbounded_send(()).is_err() {
            break;
        }
    }
    Ok(())
}

/// The icon next to the clock, as the desktop's tray asks programs to offer it (StatusNotifierItem): a click opens
/// the launcher. It is a name on the session bus, so it costs nothing while nobody asks it anything.
struct Icon {
    pressed: UnboundedSender<()>,
}

#[zbus::interface(name = "org.kde.StatusNotifierItem")]
impl Icon {
    fn activate(&self, _x: i32, _y: i32) {
        let _ = self.pressed.unbounded_send(());
    }

    fn secondary_activate(&self, _x: i32, _y: i32) {
        let _ = self.pressed.unbounded_send(());
    }

    fn context_menu(&self, _x: i32, _y: i32) {
        let _ = self.pressed.unbounded_send(());
    }

    fn scroll(&self, _delta: i32, _orientation: &str) {}

    #[zbus(property)]
    fn category(&self) -> &str {
        "ApplicationStatus"
    }

    #[zbus(property)]
    fn id(&self) -> &str {
        "talis-files-launcher"
    }

    #[zbus(property)]
    fn title(&self) -> &str {
        crate::system::LAUNCHER_NAME
    }

    #[zbus(property)]
    fn status(&self) -> &str {
        "Active"
    }

    #[zbus(property)]
    fn window_id(&self) -> u32 {
        0
    }

    /// The icon `--setup` put in the icon theme.
    #[zbus(property)]
    fn icon_name(&self) -> &str {
        "talis-files"
    }

    #[zbus(property)]
    fn item_is_menu(&self) -> bool {
        false
    }

    #[zbus(property)]
    fn menu(&self) -> zbus::zvariant::ObjectPath<'_> {
        zbus::zvariant::ObjectPath::from_static_str_unchecked("/NO_DBUSMENU")
    }
}

/// Puts the icon in the tray. It stays while the returned connection is kept.
async fn show_icon(pressed: UnboundedSender<()>) -> zbus::Result<zbus::Connection> {
    let name = format!("org.kde.StatusNotifierItem-{}-1", std::process::id());
    let connection = zbus::connection::Builder::session()?.name(name.clone())?.serve_at("/StatusNotifierItem", Icon { pressed })?.build().await?;
    connection
        .call_method(Some("org.kde.StatusNotifierWatcher"), "/StatusNotifierWatcher", Some("org.kde.StatusNotifierWatcher"), "RegisterStatusNotifierItem", &name.as_str())
        .await?;
    Ok(connection)
}

/// Listens for the shortcut and for the other processes; every use of either is a `()` in `pressed`.
pub fn listen(pressed: UnboundedSender<()>) {
    let path = socket();
    if UnixStream::connect(&path).is_ok() {
        return;
    }
    let _ = fs::remove_file(&path);
    let (reload, mut reloaded) = unbounded::<()>();
    if let Ok(listener) = UnixListener::bind(&path) {
        let pressed = pressed.clone();
        std::thread::spawn(move || {
            for stream in listener.incoming().flatten() {
                let mut word = String::new();
                let _ = stream.set_read_timeout(Some(Duration::from_secs(1)));
                if stream.take(64).read_to_string(&mut word).is_ok() {
                    match word.trim() {
                        "open" => drop(pressed.unbounded_send(())),
                        "reload" => drop(reload.unbounded_send(())),
                        // The launcher was turned off.
                        "quit" => std::process::exit(0),
                        _ => {}
                    }
                }
            }
        });
    }
    std::thread::spawn(move || {
        // Asked again whenever the settings change: the desktop keeps what the user chose and only a new
        // shortcut takes the one proposed.
        loop {
            let launcher = config::Config::load(&config::file()).0.launcher;
            let hotkey = launcher.shortcut;
            // Kept until the settings change: leaving the loop takes the icon away.
            let _icon = launcher.tray_icon.then(|| futures::executor::block_on(show_icon(pressed.clone())).ok()).flatten();
            let session = portal(pressed.clone(), hotkey);
            let alive = futures::executor::block_on(async {
                futures::pin_mut!(session);
                match futures::future::select(session, reloaded.next()).await {
                    // Told to start again.
                    futures::future::Either::Right((message, _)) => message.is_some(),
                    // The desktop has no portal, or the user refused: nothing to do until the settings change.
                    futures::future::Either::Left(_) => reloaded.next().await.is_some(),
                }
            });
            if !alive {
                break;
            }
        }
    });
}

/// The key as Qt numbers it: the modifiers and the letter added together.
fn qt_key(hotkey: Hotkey) -> i32 {
    const META: i32 = 0x1000_0000;
    const ALT: i32 = 0x0800_0000;
    const CTRL: i32 = 0x0400_0000;
    const SHIFT: i32 = 0x0200_0000;
    const SPACE: i32 = 0x20;
    SPACE
        | match hotkey {
            Hotkey::WinAltSpace => META | ALT,
            Hotkey::CtrlAltSpace => CTRL | ALT,
            Hotkey::AltShiftSpace => ALT | SHIFT,
            Hotkey::CtrlSpace => CTRL,
        }
}

/// Where it is remembered that the key was already given once, and which: after that it is the user's to change.
fn offered() -> PathBuf {
    config::folder().join("shortcut-offered")
}

/// Plasma's own shortcut service gives the shortcut its first key (only once per choice of shortcut).
async fn give_key(hotkey: Hotkey) -> Result<(), ashpd::Error> {
    if fs::read_to_string(offered()).is_ok_and(|text| text.trim() == trigger(hotkey)) {
        return Ok(());
    }
    let connection = ashpd::zbus::Connection::session().await?;
    let action = vec![APP_ID.to_owned(), SHORTCUT.to_owned(), "Talis Launcher".to_owned(), crate::i18n::tr("Open the launcher", "Abrir el launcher").to_owned()];
    // 4: do not load what was saved before.
    connection.call_method(Some("org.kde.kglobalaccel"), "/kglobalaccel", Some("org.kde.KGlobalAccel"), "setShortcut", &(action, vec![qt_key(hotkey)], 4u32)).await?;
    let _ = fs::create_dir_all(config::folder());
    let _ = fs::write(offered(), trigger(hotkey));
    Ok(())
}

const META_ALONE: i32 = 0x0100_0022;
const ALT_F1: i32 = 0x0800_0000 | 0x0100_0030;

/// Where it is remembered that the Meta key was taken from the application menu, to give it back.
fn taken() -> PathBuf {
    config::folder().join("meta-taken")
}

/// Gives `action` of `component` exactly these keys, through Plasma's shortcut service.
fn set_keys(component: &str, action: &str, component_name: &str, action_name: &str, keys: &[i32]) -> bool {
    let mut args: Vec<String> = ["--user", "call", "org.kde.kglobalaccel", "/kglobalaccel", "org.kde.KGlobalAccel", "setShortcut", "asaiu", "4"].map(str::to_owned).to_vec();
    args.extend([component, action, component_name, action_name].map(str::to_owned));
    args.push(keys.len().to_string());
    args.extend(keys.iter().map(i32::to_string));
    // 4: do not load what was saved before.
    args.push("4".to_owned());
    std::process::Command::new("busctl").args(args).stdout(std::process::Stdio::null()).status().is_ok_and(|s| s.success())
}

/// In Plasma the Meta key alone belongs to the application menu (with Alt+F1). Taking it is leaving the menu with
/// Alt+F1 and giving Meta to the launcher next to its own shortcut; giving it back is the opposite. Only the
/// launcher can do the first part: the shortcut has to exist.
pub fn windows_key(on: bool) -> std::io::Result<()> {
    let hotkey = config::Config::load(&config::file()).0.launcher.shortcut;
    let menu = |keys: &[i32]| set_keys("plasmashell", "activate application launcher", "Plasma", "activate application launcher", keys);
    let ours = |keys: &[i32]| set_keys(APP_ID, SHORTCUT, "Talis Launcher", &crate::i18n::tr("Open the launcher", "Abrir el launcher"), keys);
    let done = if on { menu(&[ALT_F1]) && ours(&[qt_key(hotkey), META_ALONE]) } else { menu(&[META_ALONE, ALT_F1]) && ours(&[qt_key(hotkey)]) };
    if !done {
        return Err(std::io::Error::other(crate::i18n::tr("this needs the KDE Plasma desktop", "esto necesita el escritorio KDE Plasma")));
    }
    if on {
        let _ = fs::create_dir_all(config::folder());
        fs::write(taken(), "")?;
    } else {
        let _ = fs::remove_file(taken());
    }
    Ok(())
}

/// Puts the key as the settings want it (it is only touched when it is not so already).
pub fn sync_windows_key(on: bool) {
    if crate::system::plasma() && taken().exists() != on {
        let _ = windows_key(on);
    }
}
