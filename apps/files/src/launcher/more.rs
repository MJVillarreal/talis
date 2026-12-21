//! What the Start menu also has: running what is typed (like Win+R), the pages of Windows settings and the
//! pinned and recent programs.

use std::{ffi::OsStr, fs, path::{Path, PathBuf}};

use crate::config;

/// (English, Spanish, other words it is looked for by, page of Windows settings).
#[cfg(windows)]
pub const SETTINGS: [(&str, &str, &[&str], &str); 23] = [
    ("Bluetooth", "Bluetooth", &[], "ms-settings:bluetooth"),
    ("Wi-Fi", "Wi-Fi", &["wifi"], "ms-settings:network-wifi"),
    ("Network and Internet", "Red e Internet", &["ethernet"], "ms-settings:network"),
    ("VPN", "VPN", &[], "ms-settings:network-vpn"),
    ("Sound", "Sonido", &["audio", "volume", "volumen", "microphone", "micrófono"], "ms-settings:sound"),
    ("Display", "Pantalla", &["resolution", "resolución", "brightness", "brillo", "monitor"], "ms-settings:display"),
    ("Notifications", "Notificaciones", &[], "ms-settings:notifications"),
    ("Power and sleep", "Inicio/apagado y suspensión", &["energy", "energía", "battery", "batería"], "ms-settings:powersleep"),
    ("Storage", "Almacenamiento", &["disk", "disco"], "ms-settings:storagesense"),
    ("Installed apps", "Aplicaciones instaladas", &["uninstall", "desinstalar"], "ms-settings:appsfeatures"),
    ("Default apps", "Aplicaciones predeterminadas", &[], "ms-settings:defaultapps"),
    ("Startup apps", "Aplicaciones de inicio", &[], "ms-settings:startupapps"),
    ("Date and time", "Fecha y hora", &["clock", "reloj", "time zone", "zona horaria"], "ms-settings:dateandtime"),
    ("Language", "Idioma", &["region", "región"], "ms-settings:regionlanguage"),
    ("Mouse", "Mouse", &["ratón", "touchpad"], "ms-settings:mousetouchpad"),
    ("Printers and scanners", "Impresoras y escáneres", &["printer", "impresora"], "ms-settings:printers"),
    ("Personalization", "Personalización", &["theme", "tema", "colors", "colores"], "ms-settings:personalization"),
    ("Background", "Fondo de pantalla", &["wallpaper"], "ms-settings:personalization-background"),
    ("Taskbar", "Barra de tareas", &[], "ms-settings:taskbar"),
    ("Windows Update", "Windows Update", &["updates", "actualizaciones"], "ms-settings:windowsupdate"),
    ("Accounts", "Cuentas", &["password", "contraseña", "pin"], "ms-settings:signinoptions"),
    ("Privacy and security", "Privacidad y seguridad", &["camera", "cámara", "antivirus"], "ms-settings:privacy"),
    ("About this PC", "Acerca de este equipo", &["system", "sistema", "version", "versión"], "ms-settings:about"),
];

/// The same on Linux: the page is the module of Plasma's settings and, after a `|`, the panel of GNOME's.
#[cfg(not(windows))]
pub const SETTINGS: [(&str, &str, &[&str], &str); 22] = [
    ("Bluetooth", "Bluetooth", &[], "kcm_bluetooth|bluetooth"),
    ("Wi-Fi", "Wi-Fi", &["wifi"], "kcm_networkmanagement|wifi"),
    ("Network and Internet", "Red e Internet", &["ethernet"], "kcm_networkmanagement|network"),
    ("VPN", "VPN", &[], "kcm_networkmanagement|network"),
    ("Sound", "Sonido", &["audio", "volume", "volumen", "microphone", "micrófono"], "kcm_pulseaudio|sound"),
    ("Display", "Pantalla", &["resolution", "resolución", "brightness", "brillo", "monitor"], "kcm_kscreen|display"),
    ("Notifications", "Notificaciones", &[], "kcm_notifications|notifications"),
    ("Power and sleep", "Energía y suspensión", &["energy", "energía", "battery", "batería"], "kcm_powerdevilprofilesconfig|power"),
    ("Storage", "Almacenamiento", &["disk", "disco"], "kcm_device_automounter|system"),
    ("Installed apps", "Aplicaciones instaladas", &["uninstall", "desinstalar"], "discover:"),
    ("Default apps", "Aplicaciones predeterminadas", &[], "kcm_componentchooser|default-apps"),
    ("Startup apps", "Aplicaciones de inicio", &[], "kcm_autostart|applications"),
    ("Date and time", "Fecha y hora", &["clock", "reloj", "time zone", "zona horaria"], "kcm_clock|datetime"),
    ("Language", "Idioma", &["region", "región"], "kcm_regionandlang|region"),
    ("Mouse", "Mouse", &["ratón", "touchpad"], "kcm_mouse|mouse"),
    ("Printers and scanners", "Impresoras y escáneres", &["printer", "impresora"], "kcm_printer_manager|printers"),
    ("Personalization", "Personalización", &["theme", "tema", "colors", "colores"], "kcm_lookandfeel|background"),
    ("Background", "Fondo de pantalla", &["wallpaper"], "kcm_wallpaper|background"),
    ("Software updates", "Actualizaciones de software", &["updates", "actualizaciones"], "discover:update"),
    ("Accounts", "Cuentas", &["password", "contraseña", "pin"], "kcm_users|user-accounts"),
    ("Privacy and security", "Privacidad y seguridad", &["camera", "cámara", "antivirus"], "kcm_activities|privacy"),
    ("About this PC", "Acerca de este equipo", &["system", "sistema", "version", "versión"], "kcm_about-distro|about"),
];

/// What to hand to Windows to run.
#[derive(Clone, Debug, PartialEq)]
pub struct Run {
    pub file: String,
    pub args: String,
}

#[cfg(windows)]
mod native {
    use super::*;
    use std::os::windows::ffi::OsStrExt as _;

    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn ExpandEnvironmentStringsW(source: *const u16, to: *mut u16, size: u32) -> u32;
        fn SearchPathW(path: *const u16, name: *const u16, extension: *const u16, size: u32, to: *mut u16, part: *mut *mut u16) -> u32;
    }

    fn wide(text: impl AsRef<OsStr>) -> Vec<u16> {
        text.as_ref().encode_wide().chain([0]).collect()
    }

    /// `%appdata%` and the like, replaced.
    fn expand(text: &str) -> String {
        let mut to = [0u16; 2048];
        let length = unsafe { ExpandEnvironmentStringsW(wide(text).as_ptr(), to.as_mut_ptr(), to.len() as u32) } as usize;
        match length {
            1..=2048 => String::from_utf16_lossy(&to[..length - 1]),
            _ => text.to_owned(),
        }
    }

    /// A program by its name alone, wherever Windows looks for them.
    fn on_the_path(name: &str) -> Option<PathBuf> {
        let mut to = [0u16; 2048];
        let exe = wide(".exe");
        let length = unsafe { SearchPathW(std::ptr::null(), wide(name).as_ptr(), exe.as_ptr(), to.len() as u32, to.as_mut_ptr(), std::ptr::null_mut()) } as usize;
        let found = (1..to.len()).contains(&length).then(|| PathBuf::from(String::from_utf16_lossy(&to[..length])))?;
        let kind = found.extension()?.to_string_lossy().to_lowercase();
        ["exe", "com", "bat", "cmd", "msc", "cpl"].contains(&kind.as_str()).then_some(found)
    }

    /// What Win+R would run with this text, if there is something to run: a folder or file, a `shell:` or
    /// `ms-settings:` address, or a command with its arguments.
    pub fn command(text: &str) -> Option<Run> {
        let text = text.trim();
        if text.chars().count() < 2 {
            return None;
        }
        let run = |file: String, args: &str| Some(Run { file, args: args.to_owned() });
        let lower = text.to_lowercase();
        if ["shell:", "ms-settings:"].iter().any(|start| lower.starts_with(start)) {
            return run(text.to_owned(), "");
        }
        let expanded = expand(text);
        if Path::new(&expanded).is_absolute() || expanded.starts_with(r"\\") {
            // A network address is not looked for here: a server that does not answer would freeze the typing.
            return (expanded.starts_with(r"\\") || Path::new(&expanded).exists()).then(|| Run { file: expanded, args: String::new() });
        }
        let (name, args) = text.split_once(' ').unwrap_or((text, ""));
        if name.contains(['\\', '/', ':']) {
            return None;
        }
        run(on_the_path(name)?.display().to_string(), args.trim())
    }

    /// Opens (`open`) or opens as administrator (`runas`), from the user's folder like Win+R. `false` if
    /// Windows could not; saying no to the confirmation counts as done.
    pub fn shell_execute(verb: &str, file: &OsStr, args: &str) -> bool {
        shell_execute_in(verb, file, args, &std::env::var_os("USERPROFILE").unwrap_or_default())
    }

    /// The same, started in `folder`.
    pub fn shell_execute_in(verb: &str, file: &OsStr, args: &str, folder: &OsStr) -> bool {
        #[cfg(test)]
        {
            let _ = folder;
            ASKED.with_borrow_mut(|asked| asked.push(format!("{verb} {} {args}", file.to_string_lossy())));
            true
        }
        #[cfg(not(test))]
        {
            #[link(name = "shell32")]
            unsafe extern "system" {
                fn ShellExecuteW(window: isize, verb: *const u16, file: *const u16, arguments: *const u16, folder: *const u16, show: i32) -> isize;
            }
            let folder = wide(folder);
            let (verb, file, args) = (wide(verb), wide(file), wide(args));
            let result = unsafe { ShellExecuteW(0, verb.as_ptr(), file.as_ptr(), args.as_ptr(), folder.as_ptr(), 1) };
            result > 32 || result == 5
        }
    }

}

#[cfg(windows)]
pub use native::{command, shell_execute, shell_execute_in};
#[cfg(not(windows))]
pub use linux::{command, shell_execute, shell_execute_in};

#[cfg(not(windows))]
mod linux {
    use super::*;
    use std::process::{Command, Stdio};

    /// `~` and `$HOME`-like words, replaced.
    fn expand(text: &str) -> String {
        let text = match text.strip_prefix('~') {
            Some(rest) if rest.is_empty() || rest.starts_with('/') => format!("{}{rest}", std::env::var("HOME").unwrap_or_default()),
            _ => text.to_owned(),
        };
        let mut out = String::new();
        let mut rest = text.as_str();
        while let Some(at) = rest.find('$') {
            out.push_str(&rest[..at]);
            let name: String = rest[at + 1..].chars().take_while(|c| c.is_alphanumeric() || *c == '_').collect();
            match std::env::var(&name).ok().filter(|_| !name.is_empty()) {
                Some(value) => out.push_str(&value),
                None => (out.push('$'), out.push_str(&name)).1,
            }
            rest = &rest[at + 1 + name.len()..];
        }
        out + rest
    }

    /// A program by its name alone, wherever the shell looks for them.
    fn on_the_path(name: &str) -> Option<PathBuf> {
        use std::os::unix::fs::PermissionsExt as _;
        std::env::split_paths(&std::env::var_os("PATH")?)
            .map(|dir| dir.join(name))
            .find(|p| fs::metadata(p).is_ok_and(|m| m.is_file() && m.permissions().mode() & 0o111 != 0))
    }

    fn is_address(text: &str) -> bool {
        ["http://", "https://", "mailto:", "file://", "ftp://"].iter().any(|start| text.to_lowercase().starts_with(start))
    }

    /// What the run box of the desktop would start with this text, if there is something to start: an address,
    /// a folder or file, or a command with its arguments.
    pub fn command(text: &str) -> Option<Run> {
        let text = text.trim();
        if text.chars().count() < 2 {
            return None;
        }
        if is_address(text) {
            return Some(Run { file: text.to_owned(), args: String::new() });
        }
        let expanded = expand(text);
        if expanded.starts_with('/') {
            return Path::new(&expanded).exists().then(|| Run { file: expanded, args: String::new() });
        }
        let (name, args) = text.split_once(' ').unwrap_or((text, ""));
        if name.contains(['/', ':']) {
            return None;
        }
        Some(Run { file: on_the_path(name)?.display().to_string(), args: expand(args.trim()) })
    }

    /// Opens (`open`) or opens as administrator (`runas`), from the home folder.
    pub fn shell_execute(verb: &str, file: &OsStr, args: &str) -> bool {
        shell_execute_in(verb, file, args, &std::env::var_os("HOME").unwrap_or_default())
    }

    /// The same, started in `folder`. A program is started; anything else (a folder, a document, an address)
    /// is opened with what the desktop has for it. A page of the system settings opens the settings.
    pub fn shell_execute_in(verb: &str, file: &OsStr, args: &str, folder: &OsStr) -> bool {
        #[cfg(test)]
        {
            let _ = folder;
            ASKED.with_borrow_mut(|asked| asked.push(format!("{verb} {} {args}", file.to_string_lossy())));
            true
        }
        #[cfg(not(test))]
        {
            use std::os::unix::fs::PermissionsExt as _;
            let name = file.to_string_lossy();
            let quiet = |mut command: Command| command.stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).spawn().is_ok();
            if let Some(page) = name.strip_prefix("setting:") {
                return open_setting(page);
            }
            let program = fs::metadata(file).is_ok_and(|m| m.is_file() && m.permissions().mode() & 0o111 != 0);
            let words = crate::sys::split(args);
            if !program {
                return opener::open(file).is_ok();
            }
            let mut command = if verb == "runas" { Command::new("pkexec") } else { Command::new(file) };
            if verb == "runas" {
                command.arg(file);
            }
            command.args(words).current_dir(folder);
            quiet(command)
        }
    }

    /// The module of the settings the desktop has: Plasma's, GNOME's or the software center.
    pub fn open_setting(page: &str) -> bool {
        let quiet = |mut command: Command| command.stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).spawn().is_ok();
        if let Some(mode) = page.strip_prefix("discover:") {
            let mut discover = Command::new("plasma-discover");
            if !mode.is_empty() {
                discover.args(["--mode", mode]);
            }
            return quiet(discover) || quiet(Command::new("gnome-software"));
        }
        let (kde, gnome) = page.split_once('|').unwrap_or((page, page));
        let desktop = std::env::var("XDG_CURRENT_DESKTOP").unwrap_or_default().to_lowercase();
        let on_the_path = |name: &str| on_the_path(name).is_some();
        if (desktop.contains("kde") || !on_the_path("gnome-control-center")) && on_the_path("systemsettings") {
            let mut settings = Command::new("systemsettings");
            settings.arg(kde);
            return quiet(settings);
        }
        let mut settings = Command::new("gnome-control-center");
        settings.arg(gnome);
        quiet(settings)
    }
}
#[cfg(not(windows))]
pub use linux::open_setting;

#[cfg(test)]
thread_local! {
    /// In tests nothing is run: what would have been is noted here.
    pub static ASKED: std::cell::RefCell<Vec<String>> = const { std::cell::RefCell::new(Vec::new()) };
}

/// The programs pinned by hand and the last ones opened from the launcher, by their Start menu id.
#[derive(Default, Debug, PartialEq)]
pub struct History {
    pub pinned: Vec<String>,
    pub recent: Vec<String>,
}

const RECENT: usize = 8;

fn history_file() -> PathBuf {
    config::file().with_file_name("launcher.txt")
}

impl History {
    fn parse(text: &str) -> History {
        let mut history = History::default();
        for (kind, id) in text.lines().filter_map(|line| line.split_once('\t')) {
            match kind {
                "pin" => history.pinned.push(id.to_owned()),
                "recent" => history.recent.push(id.to_owned()),
                _ => {}
            }
        }
        history
    }

    fn text(&self) -> String {
        let lines = |kind: &'static str, ids: &[String]| ids.iter().map(|id| format!("{kind}\t{id}\n")).collect::<String>();
        lines("pin", &self.pinned) + &lines("recent", &self.recent)
    }

    pub fn load() -> History {
        History::parse(&fs::read_to_string(history_file()).unwrap_or_default())
    }

    /// Losing it only loses the suggestions: an error is not worth a message.
    pub fn save(&self) {
        let file = history_file();
        let _ = file.parent().map(fs::create_dir_all);
        let _ = fs::write(file, self.text());
    }

    pub fn opened(&mut self, id: &str) {
        self.recent.retain(|r| r != id);
        self.recent.insert(0, id.to_owned());
        self.recent.truncate(RECENT);
    }

    pub fn toggle_pin(&mut self, id: &str) {
        let before = self.pinned.len();
        self.pinned.retain(|p| p != id);
        if before == self.pinned.len() {
            self.pinned.push(id.to_owned());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(windows)]
    #[test]
    fn what_is_typed_runs_like_in_win_r() {
        let file = |text: &str| command(text).map(|run| (run.file.to_lowercase(), run.args));
        let (cmd, args) = file("cmd /k echo hi").unwrap();
        assert!(cmd.ends_with(r"\cmd.exe") && args == "/k echo hi", "{cmd} {args}");
        assert!(file("regedit").unwrap().0.ends_with(r"\regedit.exe"));
        assert!(file("services.msc").unwrap().0.ends_with(r"\services.msc"));
        assert!(file("%windir%").unwrap().0.ends_with("windows"));
        assert_eq!(file("shell:startup").unwrap().0, "shell:startup");
        for nothing in ["c", "no such program", r"C:\not\there", "notes about things"] {
            assert_eq!(command(nothing), None, "{nothing}");
        }
    }

    #[cfg(not(windows))]
    #[test]
    fn what_is_typed_runs_like_in_a_run_box() {
        let file = |text: &str| command(text).map(|run| (run.file, run.args));
        let (sh, args) = file("sh -c true").unwrap();
        assert!(sh.ends_with("/sh") && args == "-c true", "{sh} {args}");
        assert_eq!(file("/usr").unwrap().0, "/usr");
        assert_eq!(file("~/").unwrap().0.trim_end_matches('/'), std::env::var("HOME").unwrap());
        assert_eq!(file("https://example.com").unwrap().0, "https://example.com");
        for nothing in ["c", "no such program", "/not/there", "notes about things"] {
            assert_eq!(command(nothing), None, "{nothing}");
        }
    }

    #[test]
    fn pinned_and_recent_are_kept() {
        let mut history = History::default();
        for id in ["a", "b", "a"] {
            history.opened(id);
        }
        history.toggle_pin("b");
        assert_eq!(history, History { pinned: vec!["b".into()], recent: vec!["a".into(), "b".into()] });
        assert_eq!(History::parse(&history.text()), history);
        history.toggle_pin("b");
        assert!(history.pinned.is_empty());
        (0..20).for_each(|i| history.opened(&i.to_string()));
        assert_eq!(history.recent.len(), RECENT);
    }
}
