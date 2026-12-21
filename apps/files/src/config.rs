//! User settings: `%APPDATA%\Talis Files\config.toml` (on Linux, `~/.config/Talis Files/config.toml`).
//!
//! Everything configurable lives here and what is missing in the file takes its default value, which is
//! the built-in behavior. The logic (which entries a menu has, which shortcut triggers what,
//! how commands are filled in) does not depend on the interface and is tested on its own.

use crate::i18n::{tr, trf};
use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
};

use serde::{Deserialize, Serialize};

pub fn file() -> PathBuf {
    folder().join("config.toml")
}

/// Where the program keeps what it remembers: `%APPDATA%\Talis Files`, or `~/.config/Talis Files`.
pub fn folder() -> PathBuf {
    talis_shared::theme::config_dir().join("Talis Files")
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Theme {
    /// That of Windows.
    #[default]
    Auto,
    Dark,
    Light,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Animations {
    /// The Windows "Show animations" setting.
    #[default]
    Auto,
    On,
    Off,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum View {
    #[default]
    List,
    Grid,
}

#[derive(Clone, Debug, PartialEq, Deserialize, Serialize)]
#[serde(default)]
pub struct General {
    pub theme: Theme,
    pub animations: Animations,
    /// Icon size in icon view (48 to 192).
    pub icon_size: f32,
    pub show_hidden: bool,
    /// Maximum time between two clicks to count as a double click.
    pub double_click_ms: u64,
    /// Minutes without using a vault until it locks.
    pub vault_minutes: u64,
    pub default_view: View,
    /// Walks the fixed drives in the background to search the whole computer instantly.
    pub search_index: bool,
}

impl Default for General {
    fn default() -> Self {
        General { theme: Theme::Auto, animations: Animations::Auto, icon_size: 64.0, show_hidden: false, double_click_ms: 500, vault_minutes: 15, default_view: View::List, search_index: true }
    }
}

/// Which kind of item a command is offered on.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Target {
    #[default]
    Any,
    File,
    Folder,
}

/// A custom command: a program with arguments that can take the selection.
///
/// In the arguments: `{path}` (the first chosen item), `{paths}` (all, as separate
/// arguments), `{name}`, `{stem}` (name without extension), `{ext}`, `{parent}` (the item's
/// folder) and `{dir}` (the folder being viewed). Windows `%VARIABLES%` are expanded too.
#[derive(Clone, Debug, PartialEq, Deserialize, Serialize)]
#[serde(default)]
pub struct Command {
    /// Stable identifier: used by menus, shortcuts and the toolbar (`cmd:<id>`).
    pub id: String,
    pub name: String,
    /// Name of a Lucide icon ("terminal", "code", "git-branch"...).
    pub icon: String,
    /// Program (in the PATH or with a full path).
    pub run: String,
    pub args: Vec<String>,
    pub applies_to: Target,
    /// Only for these extensions (without dot). Empty: all.
    pub extensions: Vec<String>,
    /// Shows the program window. Off, a console is never seen.
    pub show_window: bool,
}

impl Default for Command {
    fn default() -> Self {
        Command { id: String::new(), name: String::new(), icon: "terminal".into(), run: String::new(), args: Vec::new(), applies_to: Target::Any, extensions: Vec::new(), show_window: true }
    }
}

/// A menu entry: the name of a built-in one, `cmd:<id>` for a command, `group:<id>` for a
/// custom submenu, `windows` for the Windows commands, or `-` for a separator.
pub const SEPARATOR: &str = "-";
pub const WINDOWS: &str = "windows";
/// The Windows "New" submenu (documents, shortcuts...), only in the background menu.
pub const NEW: &str = "new";

#[derive(Clone, Debug, PartialEq, Deserialize, Serialize)]
#[serde(default)]
pub struct MenuConfig {
    /// Menu of a file or folder.
    pub items: Vec<String>,
    /// The second menu of an item, "More options". "windows" in it is where the Windows commands go.
    pub more: Vec<String>,
    /// Menu of the empty space of the list.
    pub background: Vec<String>,
    /// Entries (menu or toolbar) painted as destructive, in red: the built-in name,
    /// `cmd:<id>` or `group:<id>`.
    pub destructive: Vec<String>,
    /// Version of the default lists this file was saved with: allows adding new entries to whoever
    /// keeps the previous default list without putting them back for whoever removed them on purpose.
    #[serde(default = "no_revision")]
    pub revision: u32,
}

/// The current default lists. 2: the background menu has "New". 3: and no longer "New folder", which
/// that submenu brings as "Folder". 4: the background menu has "Analyze space". 5: a shorter item menu.
const MENU_REVISION: u32 = 5;

fn no_revision() -> u32 {
    0
}

fn strings(list: &[&str]) -> Vec<String> {
    list.iter().map(|s| (*s).to_owned()).collect()
}

impl Default for MenuConfig {
    fn default() -> Self {
        MenuConfig {
            items: strings(&[
                "open", "open_in_tab", "open_with", "pin", "-", "cut", "copy", "compress", "extract", "-", "rename",
                "delete", "-", "send_qr", "properties", "windows",
            ]),
            more: strings(&["copy_path", "add_to_tray", "verify_hash", "-", "windows"]),
            background: strings(&["new", "paste", "undo", "select_all", "reload", "pin_here", "disk_usage", "folder_properties"]),
            destructive: strings(&["delete"]),
            revision: MENU_REVISION,
        }
    }
}

/// The global shortcut of the launcher. A short list: these do not fight with Windows.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize, Serialize)]
pub enum Hotkey {
    #[default]
    #[serde(rename = "win+alt+space")]
    WinAltSpace,
    #[serde(rename = "ctrl+alt+space")]
    CtrlAltSpace,
    #[serde(rename = "alt+shift+space")]
    AltShiftSpace,
    #[serde(rename = "ctrl+space")]
    CtrlSpace,
}

impl Hotkey {
    pub const ALL: [Hotkey; 4] = [Hotkey::WinAltSpace, Hotkey::CtrlAltSpace, Hotkey::AltShiftSpace, Hotkey::CtrlSpace];

    /// The keys joined with "+", for display.
    pub fn label(self) -> &'static str {
        match self {
            Hotkey::WinAltSpace if cfg!(windows) => tr("Win+Alt+Space", "Win+Alt+Espacio"),
            Hotkey::WinAltSpace => tr("Super+Alt+Space", "Super+Alt+Espacio"),
            Hotkey::CtrlAltSpace => tr("Ctrl+Alt+Space", "Ctrl+Alt+Espacio"),
            Hotkey::AltShiftSpace => tr("Alt+Shift+Space", "Alt+Mayús+Espacio"),
            Hotkey::CtrlSpace => tr("Ctrl+Space", "Ctrl+Espacio"),
        }
    }

    /// Windows `MOD_*` flags; the key is always Space.
    #[cfg(windows)]
    pub fn modifiers(self) -> u32 {
        const ALT: u32 = 1;
        const CTRL: u32 = 2;
        const SHIFT: u32 = 4;
        const WIN: u32 = 8;
        match self {
            Hotkey::WinAltSpace => WIN | ALT,
            Hotkey::CtrlAltSpace => CTRL | ALT,
            Hotkey::AltShiftSpace => ALT | SHIFT,
            Hotkey::CtrlSpace => CTRL,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Deserialize, Serialize)]
#[serde(default)]
pub struct LauncherConfig {
    pub shortcut: Hotkey,
    /// The icon next to the clock.
    pub tray_icon: bool,
    /// The Windows key, pressed alone, opens the launcher instead of Start.
    pub windows_key: bool,
    /// Offers the programs opened last when nothing is typed.
    pub recent: bool,
    /// The monitor it opens on (see `screens`); empty: the one in use.
    pub screen: String,
}

impl Default for LauncherConfig {
    fn default() -> Self {
        LauncherConfig { shortcut: Hotkey::default(), tray_icon: true, windows_key: false, recent: true, screen: String::new() }
    }
}

/// A custom submenu: holds entries like a menu's (and may hold others).
#[derive(Clone, Debug, PartialEq, Deserialize, Serialize)]
#[serde(default)]
pub struct Group {
    pub id: String,
    pub name: String,
    pub icon: String,
    pub items: Vec<String>,
}

impl Default for Group {
    fn default() -> Self {
        Group { id: String::new(), name: String::new(), icon: "folder".into(), items: Vec::new() }
    }
}

#[derive(Clone, Debug, PartialEq, Deserialize, Serialize)]
#[serde(default)]
pub struct Toolbar {
    pub new_folder: bool,
    /// Buttons of the capsule: built-in names or `cmd:<id>`.
    pub buttons: Vec<String>,
    pub hidden_toggle: bool,
    pub view_switch: bool,
}

impl Default for Toolbar {
    fn default() -> Self {
        Toolbar { new_folder: true, buttons: strings(&["cut", "copy", "paste", "rename", "delete"]), hidden_toggle: true, view_switch: true }
    }
}

/// The sections of the sidebar and the buttons beside the address bar that exist.
pub const SIDEBAR_SECTIONS: [&str; 3] = ["favorites", "drives", "tags"];
pub const NAVIGATION: [&str; 4] = ["back", "forward", "up", "reload"];
pub const BAR_RIGHT: [&str; 5] = ["new_folder", "toggle_hidden", "toggle_view", "split_view", "preview_panel"];

/// What can go in each of the three rows of buttons (before the address bar, after it, and at the bottom).
pub const TOOL_ITEMS: [&str; 24] = [
    "back", "forward", "up", "reload", "new_folder", "toggle_hidden", "toggle_view", "split_view", "preview_panel", "new_tab", "cut", "copy", "paste", "rename",
    "delete", "compress", "extract", "open", "properties", "copy_path", "undo", "settings", "deep_search", "search_everywhere",
];

/// What shows in the window, and in what order.
#[derive(Clone, Debug, PartialEq, Deserialize, Serialize)]
#[serde(default)]
pub struct Layout {
    pub sidebar: Vec<String>,
    pub sidebar_width: f32,
    /// On the right of the window instead of the left.
    pub sidebar_right: bool,
    /// Only the icons, in a narrow strip.
    pub collapsed: bool,
    /// The panel on the right with a preview and the data of the selection.
    pub preview: bool,
    pub preview_width: f32,
    /// Height of the tray strip; taller, its items wrap onto more lines.
    pub tray_height: f32,
    pub navigation: Vec<String>,
    /// The buttons after the address bar.
    pub bar_right: Vec<String>,
    pub status_bar: bool,
}

impl Default for Layout {
    fn default() -> Self {
        Layout { sidebar: strings(&SIDEBAR_SECTIONS), sidebar_width: 216.0, sidebar_right: false, collapsed: false, preview: false, preview_width: 300.0, tray_height: 96.0, navigation: strings(&NAVIGATION), bar_right: strings(&BAR_RIGHT), status_bar: true }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Deserialize, Serialize)]
#[serde(default)]
pub struct Config {
    pub general: General,
    pub menu: MenuConfig,
    pub toolbar: Toolbar,
    pub layout: Layout,
    pub launcher: LauncherConfig,
    /// Shortcuts that change the built-in ones: `copy = "ctrl+c"`. Several separated by comma; empty removes it.
    pub shortcuts: BTreeMap<String, String>,
    /// Shortcuts of custom commands, by their `id`.
    pub command_shortcuts: BTreeMap<String, String>,
    #[serde(rename = "command")]
    pub commands: Vec<Command>,
    #[serde(rename = "group")]
    pub groups: Vec<Group>,
}

/// The built-in actions that can go in a menu or the toolbar, or have a shortcut.
pub const BUILTINS: [&str; 39] = [
    "disk_usage", "send_qr", "verify_hash",
    "open", "open_in_tab", "open_with", "pin", "unpin", "cut", "copy", "paste", "compress", "extract", "copy_path", "rename", "delete",
    "properties", "new_folder", "undo", "redo", "select_all", "reload", "pin_here", "folder_properties", "back", "forward", "up", "edit_address",
    "new_tab", "close_tab", "toggle_hidden", "toggle_view", "settings", "preview", "deep_search", "search_everywhere", "split_view", "preview_panel", "add_to_tray",
];

/// Built-in shortcuts. Several are separated by comma. Arrows, Esc and typing to jump to a name
/// cannot be changed.
pub const DEFAULT_SHORTCUTS: [(&str, &str); 24] = [
    ("open", "enter"),
    ("properties", "alt+enter"),
    ("cut", "ctrl+x"),
    ("copy", "ctrl+c"),
    ("paste", "ctrl+v"),
    ("rename", "f2"),
    ("delete", "delete"),
    ("new_folder", "ctrl+shift+n"),
    ("undo", "ctrl+z"),
    ("redo", "ctrl+y, ctrl+shift+z"),
    ("select_all", "ctrl+a"),
    ("reload", "f5"),
    ("back", "alt+left, backspace"),
    ("forward", "alt+right"),
    ("up", "alt+up"),
    ("edit_address", "ctrl+l"),
    ("new_tab", "ctrl+t"),
    ("close_tab", "ctrl+w"),
    ("settings", "ctrl+,"),
    ("toggle_hidden", "ctrl+h"),
    ("copy_path", "ctrl+shift+c"),
    ("search_everywhere", "ctrl+shift+f"),
    ("split_view", "ctrl+shift+s"),
    ("preview_panel", "alt+p"),
];

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Shortcut {
    pub ctrl: bool,
    pub shift: bool,
    pub alt: bool,
    pub key: String,
}

impl Shortcut {
    /// "Ctrl+Shift+N" or "ctrl+shift+n": modifiers in any order and one key.
    pub fn parse(text: &str) -> Option<Shortcut> {
        let mut shortcut = Shortcut { ctrl: false, shift: false, alt: false, key: String::new() };
        for part in text.split('+').map(|p| p.trim().to_lowercase()) {
            match part.as_str() {
                "" if text.trim().ends_with('+') && shortcut.key.is_empty() => shortcut.key = "+".into(),
                "" => {}
                "ctrl" | "control" => shortcut.ctrl = true,
                "shift" | "mayus" => shortcut.shift = true,
                "alt" => shortcut.alt = true,
                "intro" | "return" => shortcut.key = "enter".into(),
                "supr" | "del" => shortcut.key = "delete".into(),
                "esc" => shortcut.key = "escape".into(),
                "espacio" => shortcut.key = "space".into(),
                other if shortcut.key.is_empty() => shortcut.key = other.to_owned(),
                // Two keys that are not modifiers: not a shortcut.
                _ => return None,
            }
        }
        (!shortcut.key.is_empty()).then_some(shortcut)
    }

    /// "ctrl+shift+n" -> "Ctrl+Shift+N", for display.
    pub fn label(&self) -> String {
        let key = match self.key.as_str() {
            "enter" => tr("Enter", "Intro").to_owned(),
            "delete" => tr("Del", "Supr").to_owned(),
            "backspace" => tr("Backspace", "Retroceso").to_owned(),
            "escape" => "Esc".to_owned(),
            "space" => tr("Space", "Espacio").to_owned(),
            "left" => "←".to_owned(),
            "right" => "→".to_owned(),
            "up" => "↑".to_owned(),
            "down" => "↓".to_owned(),
            k => k.to_uppercase(),
        };
        let mut parts = Vec::new();
        if self.ctrl {
            parts.push("Ctrl".to_owned());
        }
        if self.shift {
            parts.push(tr("Shift", "Mayús").to_owned());
        }
        if self.alt {
            parts.push("Alt".to_owned());
        }
        parts.push(key);
        parts.join("+")
    }

    pub fn matches(&self, key: &str, ctrl: bool, shift: bool, alt: bool) -> bool {
        self.key == key && self.ctrl == ctrl && self.shift == shift && self.alt == alt
    }
}

/// Several shortcuts of one action: "alt+left, backspace". Separated by comma and space, because
/// the comma can also be the key ("ctrl+,").
fn parse_many(text: &str) -> Vec<Shortcut> {
    text.split(", ").filter_map(Shortcut::parse).collect()
}

/// What a shortcut triggers.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Binding {
    Builtin(String),
    Command(String),
}

/// What must be known of an item to decide whether something is offered for it.
#[derive(Clone, Debug, Default)]
pub struct Subject {
    pub is_dir: bool,
    pub extension: String,
    pub is_archive: bool,
    pub pinned: bool,
}

/// A resolved menu entry.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Slot {
    Separator,
    Builtin(String),
    Command(String),
    Windows,
    /// The Windows "New".
    New,
    /// A custom submenu with its entries already resolved.
    Group { id: String, name: String, icon: String, items: Vec<Slot> },
}

impl Config {
    /// Reads the file. If it does not exist, the default settings come out; if it is malformed, too,
    /// with the reason to warn the user.
    pub fn load(path: &Path) -> (Config, Option<String>) {
        match std::fs::read_to_string(path) {
            Ok(text) => match toml::from_str::<Config>(&text) {
                Ok(mut config) => {
                    config.sanitize();
                    (config, None)
                }
                Err(e) => (Config::default(), Some(trf!("config.toml is not valid, using the default settings:\n{e}", "config.toml no es válido, se usa la configuración de serie:\n{e}"))),
            },
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => (Config::default(), None),
            Err(e) => (Config::default(), Some(trf!("Could not read config.toml: {e}", "No se pudo leer config.toml: {e}"))),
        }
    }

    pub fn save(&self, path: &Path) -> std::io::Result<()> {
        let text = toml::to_string_pretty(self).map_err(std::io::Error::other)?;
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir)?;
        }
        // Written to a neighbor file and renamed: an interrupted write does not leave the file broken.
        let temp = path.with_extension("toml.tmp");
        std::fs::write(&temp, format!("# Talis Files settings. You can edit this file by hand; it reloads by itself.\n\n{text}"))?;
        std::fs::rename(temp, path)
    }

    /// Leaves safe values: reasonable ranges and commands with a unique identifier.
    pub fn sanitize(&mut self) {
        // Files with the default background menu of an earlier version: the current one is set. A list
        // the user customized is not touched, and after saving with the new revision it is not touched again.
        let past: [Vec<String>; 3] = [
            strings(&["new", "paste", "undo", "select_all", "reload", "pin_here", "folder_properties"]),
            strings(&["new_folder", "paste", "undo", "select_all", "reload", "pin_here", "folder_properties"]),
            strings(&["new_folder", "new", "paste", "undo", "select_all", "reload", "pin_here", "folder_properties"]),
        ];
        if self.menu.revision < MENU_REVISION && past.contains(&self.menu.background) {
            self.menu.background = MenuConfig::default().background;
        }
        let past_items = strings(&[
            "open", "open_in_tab", "open_with", "pin", "-", "cut", "copy", "compress", "extract", "copy_path", "paste", "-", "rename",
            "delete", "-", "properties", "windows",
        ]);
        if self.menu.revision < MENU_REVISION {
            if self.menu.items == past_items {
                self.menu.items = MenuConfig::default().items;
            } else {
                // A customized menu keeps its entries: only the new one is added, and nothing is repeated.
                let at = self.menu.items.iter().position(|e| e == "properties").unwrap_or(self.menu.items.len());
                self.menu.items.insert(at, "send_qr".into());
                self.menu.more.retain(|e| e == SEPARATOR || e == WINDOWS || !self.menu.items.contains(e));
            }
        }
        self.menu.revision = MENU_REVISION;
        // Only what exists, once each.
        let mut seen = std::collections::HashSet::new();
        self.layout.sidebar.retain(|id| SIDEBAR_SECTIONS.contains(&id.as_str()) && seen.insert(id.clone()));
        for list in [&mut self.layout.navigation, &mut self.layout.bar_right] {
            let mut seen = std::collections::HashSet::new();
            list.retain(|id| (TOOL_ITEMS.contains(&id.as_str()) || id.starts_with("cmd:")) && seen.insert(id.clone()));
        }
        // Three switches that came before the lists of buttons: what they turned off leaves the list.
        for (on, id) in [(&mut self.toolbar.new_folder, "new_folder"), (&mut self.toolbar.hidden_toggle, "toggle_hidden"), (&mut self.toolbar.view_switch, "toggle_view")] {
            if !*on {
                self.layout.bar_right.retain(|b| b != id);
                *on = true;
            }
        }
        self.layout.sidebar_width = self.layout.sidebar_width.clamp(160.0, 360.0);
        self.layout.preview_width = self.layout.preview_width.clamp(220.0, 600.0);
        self.layout.tray_height = self.layout.tray_height.clamp(96.0, 360.0);
        self.general.icon_size = self.general.icon_size.clamp(48.0, 192.0);
        self.general.double_click_ms = self.general.double_click_ms.clamp(150, 2000);
        self.general.vault_minutes = self.general.vault_minutes.clamp(1, 1440);
        let mut seen = std::collections::HashSet::new();
        self.commands.retain(|c| !c.id.trim().is_empty() && !c.run.trim().is_empty() && seen.insert(c.id.clone()));
        let mut seen = std::collections::HashSet::new();
        self.groups.retain(|g| !g.id.trim().is_empty() && seen.insert(g.id.clone()));
        for command in &mut self.commands {
            command.extensions = command.extensions.iter().map(|e| e.trim_start_matches('.').to_lowercase()).filter(|e| !e.is_empty()).collect();
        }
    }

    pub fn command(&self, id: &str) -> Option<&Command> {
        self.commands.iter().find(|c| c.id == id)
    }

    pub fn group(&self, id: &str) -> Option<&Group> {
        self.groups.iter().find(|g| g.id == id)
    }

    /// Is this entry (built-in, `cmd:` or `group:`) painted as destructive?
    pub fn is_destructive(&self, id: &str) -> bool {
        self.menu.destructive.iter().any(|d| d == id)
    }

    /// The shortcuts of a built-in action, with the user's changes over the built-in ones.
    pub fn shortcuts_of(&self, builtin: &str) -> Vec<Shortcut> {
        let text = self.shortcuts.get(builtin).map(String::as_str).or_else(|| DEFAULT_SHORTCUTS.iter().find(|d| d.0 == builtin).map(|d| d.1));
        text.map(parse_many).unwrap_or_default()
    }

    pub fn command_shortcuts_of(&self, id: &str) -> Vec<Shortcut> {
        self.command_shortcuts.get(id).map(|t| parse_many(t)).unwrap_or_default()
    }

    /// The text of the first shortcut, for the menu ("Ctrl+C"); empty if none.
    pub fn shortcut_label(&self, builtin: &str) -> String {
        self.shortcuts_of(builtin).first().map(Shortcut::label).unwrap_or_default()
    }

    /// What this key press triggers. The custom command wins if it clashes with a built-in one.
    pub fn binding_for(&self, key: &str, ctrl: bool, shift: bool, alt: bool) -> Option<Binding> {
        for command in &self.commands {
            if self.command_shortcuts_of(&command.id).iter().any(|s| s.matches(key, ctrl, shift, alt)) {
                return Some(Binding::Command(command.id.clone()));
            }
        }
        BUILTINS.iter().find(|b| self.shortcuts_of(b).iter().any(|s| s.matches(key, ctrl, shift, alt))).map(|b| Binding::Builtin((*b).to_owned()))
    }

    /// Two actions with the same shortcut (to warn on the settings screen).
    pub fn conflicts(&self) -> Vec<(String, String)> {
        let mut all: Vec<(String, Shortcut)> = Vec::new();
        for b in BUILTINS {
            all.extend(self.shortcuts_of(b).into_iter().map(|s| (b.to_owned(), s)));
        }
        for c in &self.commands {
            all.extend(self.command_shortcuts_of(&c.id).into_iter().map(|s| (format!("cmd:{}", c.id), s)));
        }
        let mut out = Vec::new();
        for (i, (a, sa)) in all.iter().enumerate() {
            for (b, sb) in &all[i + 1..] {
                if sa == sb && a != b {
                    out.push((a.clone(), b.clone()));
                }
            }
        }
        out
    }

    /// Is this command offered for this item?
    pub fn offers(&self, command: &Command, subject: Option<&Subject>) -> bool {
        let Some(s) = subject else {
            // The empty space of the list has no item: only those for anything or for folders apply.
            return command.applies_to != Target::File && command.extensions.is_empty();
        };
        let kind_ok = match command.applies_to {
            Target::Any => true,
            Target::File => !s.is_dir,
            Target::Folder => s.is_dir,
        };
        kind_ok && (command.extensions.is_empty() || command.extensions.iter().any(|e| e.eq_ignore_ascii_case(&s.extension)))
    }

    /// The entries of an item's menu (`Some`) or of the list's empty space (`None`), without extra
    /// separators and without what does not apply to that item. Empty submenus are left out.
    pub fn menu_for(&self, subject: Option<&Subject>) -> Vec<Slot> {
        let list = if subject.is_some() { &self.menu.items } else { &self.menu.background };
        self.resolve(list, subject, &mut Vec::new())
    }

    /// The entries of "More options" for an item.
    pub fn more_for(&self, subject: &Subject) -> Vec<Slot> {
        self.resolve(&self.menu.more, Some(subject), &mut Vec::new())
    }

    /// `open` holds the submenus being opened: one already inside itself is cut.
    fn resolve(&self, list: &[String], subject: Option<&Subject>, open: &mut Vec<String>) -> Vec<Slot> {
        let mut out: Vec<Slot> = Vec::new();
        for id in list {
            let slot = match id.as_str() {
                SEPARATOR => Slot::Separator,
                WINDOWS if subject.is_some() => Slot::Windows,
                WINDOWS => continue,
                NEW if subject.is_none() => Slot::New,
                NEW => continue,
                other => {
                    if let Some(group) = other.strip_prefix("group:") {
                        let Some(group) = self.group(group).filter(|g| open.len() < MAX_DEPTH && !open.contains(&g.id)) else { continue };
                        open.push(group.id.clone());
                        let items = self.resolve(&group.items, subject, open);
                        open.pop();
                        if items.is_empty() {
                            continue;
                        }
                        Slot::Group { id: group.id.clone(), name: group.name.clone(), icon: group.icon.clone(), items }
                    } else if let Some(command) = other.strip_prefix("cmd:") {
                        match self.command(command).filter(|c| self.offers(c, subject)) {
                            Some(c) => Slot::Command(c.id.clone()),
                            None => continue,
                        }
                    } else if applies_builtin(other, subject) {
                        Slot::Builtin(other.to_owned())
                    } else {
                        continue;
                    }
                }
            };
            if matches!(slot, Slot::Separator) && matches!(out.last(), None | Some(Slot::Separator)) {
                continue;
            }
            out.push(slot);
        }
        while matches!(out.last(), Some(Slot::Separator)) {
            out.pop();
        }
        out
    }
}

/// Maximum levels of submenus inside submenus.
pub const MAX_DEPTH: usize = 4;

/// Does this built-in action make sense for this item?
fn applies_builtin(id: &str, subject: Option<&Subject>) -> bool {
    match (id, subject) {
        ("open_in_tab" | "pin" | "unpin", Some(s)) if !s.is_dir => false,
        ("pin", Some(s)) => !s.pinned,
        ("unpin", Some(s)) => s.pinned,
        ("open_with" | "send_qr" | "verify_hash", Some(s)) => !s.is_dir,
        ("extract", Some(s)) => s.is_archive,
        // Only valid in the item menu, or only in the empty space one.
        ("open" | "open_in_tab" | "open_with" | "pin" | "unpin" | "extract" | "copy_path" | "rename" | "delete" | "properties" | "send_qr" | "verify_hash", None) => false,
        ("pin_here" | "folder_properties" | "new_folder" | "undo" | "redo" | "select_all" | "reload" | "disk_usage", Some(_)) => false,
        _ => true,
    }
}

/// "a b \"c d\"" -> ["a", "b", "c d"]: splits on spaces respecting double quotes.
pub fn split_args(text: &str) -> Vec<String> {
    let (mut out, mut current, mut quoted, mut started) = (Vec::new(), String::new(), false, false);
    for c in text.chars() {
        match c {
            '"' => {
                quoted = !quoted;
                started = true;
            }
            c if c.is_whitespace() && !quoted => {
                if started {
                    out.push(std::mem::take(&mut current));
                    started = false;
                }
            }
            c => {
                current.push(c);
                started = true;
            }
        }
    }
    if started {
        out.push(current);
    }
    out
}

/// The opposite of `split_args`: quotes what has spaces.
pub fn join_args(args: &[String]) -> String {
    args.iter().map(|a| if a.is_empty() || a.contains(char::is_whitespace) { format!("\"{a}\"") } else { a.clone() }).collect::<Vec<_>>().join(" ")
}

/// A command ready to launch: program and arguments with the selection filled in.
#[derive(Debug, PartialEq, Eq)]
pub struct Launch {
    pub program: String,
    pub args: Vec<String>,
    pub dir: PathBuf,
    pub show_window: bool,
}

/// Replaces Windows `%VARIABLES%`. A missing one is left as is.
fn expand_env(text: &str) -> String {
    let mut out = String::new();
    let mut rest = text;
    while let Some(start) = rest.find('%') {
        out.push_str(&rest[..start]);
        let after = &rest[start + 1..];
        match after.find('%') {
            Some(end) if end > 0 => match std::env::var(&after[..end]) {
                Ok(value) => {
                    out.push_str(&value);
                    rest = &after[end + 1..];
                }
                Err(_) => {
                    out.push('%');
                    rest = after;
                }
            },
            _ => {
                out.push('%');
                rest = after;
            }
        }
    }
    out.push_str(rest);
    out
}

/// Fills the command with the selection. Without selection, `{path}` is the folder being viewed.
pub fn expand(command: &Command, selected: &[PathBuf], dir: &Path) -> Launch {
    let subject = selected.first().map_or(dir, PathBuf::as_path);
    let text = |p: &Path| p.display().to_string();
    let name = subject.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    let stem = subject.file_stem().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    let ext = subject.extension().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    let parent = subject.parent().map(text).unwrap_or_default();
    let mut args = Vec::new();
    for arg in &command.args {
        if arg == "{paths}" {
            if selected.is_empty() {
                args.push(text(dir));
            } else {
                args.extend(selected.iter().map(|p| text(p)));
            }
            continue;
        }
        let filled = arg
            .replace("{path}", &text(subject))
            .replace("{name}", &name)
            .replace("{stem}", &stem)
            .replace("{ext}", &ext)
            .replace("{parent}", &parent)
            .replace("{dir}", &text(dir));
        args.push(expand_env(&filled));
    }
    Launch { program: expand_env(&command.run), args, dir: dir.to_owned(), show_window: command.show_window }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cmd(id: &str, target: Target, extensions: &[&str]) -> Command {
        Command { id: id.into(), name: id.into(), run: "x.exe".into(), applies_to: target, extensions: strings(extensions), ..Command::default() }
    }

    #[test]
    fn the_layout_keeps_only_what_exists() {
        let mut config: Config = toml::from_str("[layout]\nsidebar = [\"tags\", \"nope\", \"tags\"]\nsidebar_width = 9000").unwrap();
        config.sanitize();
        assert_eq!((config.layout.sidebar, config.layout.sidebar_width), (strings(&["tags"]), 360.0));
        assert_eq!(config.layout.navigation, strings(&NAVIGATION));
    }

    #[test]
    fn default_settings_match_the_old_behavior() {
        let config = Config::default();
        let file = Subject { is_dir: false, extension: "txt".into(), ..Subject::default() };
        let menu = config.menu_for(Some(&file));
        assert_eq!(menu.first(), Some(&Slot::Builtin("open".into())));
        assert!(menu.contains(&Slot::Builtin("open_with".into())) && !menu.contains(&Slot::Builtin("open_in_tab".into())));
        assert_eq!(menu.last(), Some(&Slot::Windows));
        assert_eq!(config.shortcut_label("copy"), "Ctrl+C");
        assert_eq!(config.shortcut_label("delete"), tr("Del", "Supr"));
        // After typing `back` by hand, "backspace" is still "back" too.
        assert!(config.binding_for("backspace", false, false, false) == Some(Binding::Builtin("back".into())));
        assert!(config.conflicts().is_empty(), "{:?}", config.conflicts());
        // The comma is both the separator of several shortcuts and a key: "ctrl+," must stay one.
        assert_eq!(config.binding_for(",", true, false, false), Some(Binding::Builtin("settings".into())));
        assert_eq!(config.shortcuts_of("back").len(), 2);
    }

    #[test]
    fn the_menu_depends_on_the_item() {
        let config = Config::default();
        let folder = Subject { is_dir: true, pinned: false, ..Subject::default() };
        let pinned = Subject { is_dir: true, pinned: true, ..Subject::default() };
        let zip = Subject { is_archive: true, extension: "zip".into(), ..Subject::default() };
        assert!(config.menu_for(Some(&folder)).contains(&Slot::Builtin("open_in_tab".into())));
        assert!(config.menu_for(Some(&folder)).contains(&Slot::Builtin("pin".into())));
        assert!(!config.menu_for(Some(&pinned)).contains(&Slot::Builtin("pin".into())));
        assert!(config.menu_for(Some(&zip)).contains(&Slot::Builtin("extract".into())));
        assert!(!config.menu_for(Some(&folder)).contains(&Slot::Builtin("extract".into())));
        // The empty space has its own menu, without item things or Windows commands.
        let background = config.menu_for(None);
        // "New folder" is gone: Windows' "New ▸" brings "Folder", and it is first in the menu.
        assert!(!background.contains(&Slot::Builtin("new_folder".into())) && !background.contains(&Slot::Windows));
        assert_eq!(background.first(), Some(&Slot::New));
        // Windows "New": only on the empty space, never in an item's menu.
        assert!(background.contains(&Slot::New) && !config.menu_for(Some(&folder)).contains(&Slot::New));
        assert!(!background.contains(&Slot::Builtin("delete".into())));
    }

    #[test]
    fn commands_are_offered_by_kind_and_extension() {
        let mut config = Config::default();
        config.commands = vec![cmd("term", Target::Folder, &[]), cmd("edit", Target::File, &["rs", "toml"]), cmd("any", Target::Any, &[])];
        config.menu.items = strings(&["cmd:term", "cmd:edit", "-", "cmd:any", "cmd:missing"]);
        let folder = Subject { is_dir: true, ..Subject::default() };
        let rust = Subject { extension: "RS".into(), ..Subject::default() };
        let text = Subject { extension: "txt".into(), ..Subject::default() };
        assert_eq!(config.menu_for(Some(&folder)), vec![Slot::Command("term".into()), Slot::Separator, Slot::Command("any".into())]);
        assert_eq!(config.menu_for(Some(&rust)), vec![Slot::Command("edit".into()), Slot::Separator, Slot::Command("any".into())]);
        assert_eq!(config.menu_for(Some(&text)), vec![Slot::Command("any".into())]);
    }

    #[test]
    fn submenus_resolve_nested_and_without_empty_ones() {
        let mut config = Config::default();
        config.commands = vec![cmd("term", Target::Folder, &[]), cmd("edit", Target::File, &[])];
        config.groups = vec![
            Group { id: "git".into(), name: "Git".into(), items: strings(&["cmd:term", "-", "group:more"]), ..Group::default() },
            Group { id: "more".into(), name: "More".into(), items: strings(&["copy"]), ..Group::default() },
            Group { id: "empty".into(), name: "Empty".into(), items: strings(&["cmd:edit"]), ..Group::default() },
            Group { id: "loop".into(), name: "Loop".into(), items: strings(&["group:loop", "delete"]), ..Group::default() },
        ];
        config.menu.items = strings(&["group:git", "group:empty", "group:missing", "-", "group:loop"]);
        let folder = Subject { is_dir: true, ..Subject::default() };
        let menu = config.menu_for(Some(&folder));
        let Slot::Group { name, items, .. } = &menu[0] else { panic!("{menu:?}") };
        assert_eq!(name, "Git");
        assert!(matches!(&items[0], Slot::Command(c) if c == "term") && matches!(&items[2], Slot::Group { name, .. } if name == "More"));
        // "empty" only has a file command and this is a folder: not offered. "loop" contains itself: only "delete" stays.
        assert_eq!(menu.len(), 3, "{menu:?}");
        assert!(matches!(&menu[2], Slot::Group { items, .. } if items == &vec![Slot::Builtin("delete".into())]));
        // For a file, "Git" loses the folder command (its subgroup stays) and "empty" is now offered.
        let file = Subject::default();
        let menu = config.menu_for(Some(&file));
        assert!(matches!(&menu[0], Slot::Group { id, items, .. } if id == "git" && matches!(&items[..], [Slot::Group { id, .. }] if id == "more")));
        assert!(matches!(&menu[1], Slot::Group { id, .. } if id == "empty"));
    }

    #[test]
    fn the_old_background_menu_gets_new_only_once() {
        let old = r#"[menu]
background = ["new_folder", "paste", "undo", "select_all", "reload", "pin_here", "folder_properties"]
"#;
        let mut config: Config = toml::from_str(old).unwrap();
        config.sanitize();
        assert_eq!(config.menu.background, MenuConfig::default().background);
        assert!(config.menu.background.first().is_some_and(|e| e == NEW) && !config.menu.background.iter().any(|e| e == "new_folder"));
        // The same for the default list of the intermediate version (with "New" after "New folder").
        let middle = "[menu]\nrevision = 2\nbackground = [\"new_folder\", \"new\", \"paste\", \"undo\", \"select_all\", \"reload\", \"pin_here\", \"folder_properties\"]\n";
        let mut intermediate: Config = toml::from_str(middle).unwrap();
        intermediate.sanitize();
        assert_eq!(intermediate.menu.background, MenuConfig::default().background);
        // If the user removes it later, with the new revision already saved, it does not come back.
        let before: Config = toml::from_str("[menu]\nrevision = 3\nbackground = [\"new\", \"paste\", \"undo\", \"select_all\", \"reload\", \"pin_here\", \"folder_properties\"]\n").unwrap();
        let mut before = before;
        before.sanitize();
        assert!(before.menu.background.iter().any(|e| e == "disk_usage"));
        config.menu.background.retain(|e| e != NEW);
        let text = toml::to_string_pretty(&config).unwrap();
        let mut again: Config = toml::from_str(&text).unwrap();
        again.sanitize();
        assert!(!again.menu.background.iter().any(|e| e == NEW));
        // A customized list from an old file is not touched.
        let mut custom: Config = toml::from_str("[menu]
background = [\"paste\"]
").unwrap();
        custom.sanitize();
        assert_eq!(custom.menu.background, ["paste"]);
    }

    #[test]
    fn destructive_entries_are_configurable() {
        let mut config = Config::default();
        assert!(config.is_destructive("delete") && !config.is_destructive("copy"));
        config.menu.destructive = strings(&["cmd:erase", "group:danger"]);
        assert!(!config.is_destructive("delete") && config.is_destructive("group:danger"));
        // Round trip through the file, with submenus.
        config.groups = vec![Group { id: "danger".into(), name: "Danger".into(), items: strings(&["delete"]), ..Group::default() }];
        let text = toml::to_string_pretty(&config).unwrap();
        assert_eq!(toml::from_str::<Config>(&text).unwrap(), config);
        // An old file, without `destructive` or groups, still works and marks Delete.
        let old: Config = toml::from_str("[menu]\nitems = [\"delete\"]\n").unwrap();
        assert!(old.is_destructive("delete") && old.groups.is_empty());
    }

    #[test]
    fn shortcuts_can_change_and_clashes_are_detected() {
        let mut config = Config::default();
        config.shortcuts.insert("copy".into(), "ctrl+alt+k".into());
        config.shortcuts.insert("cut".into(), String::new());
        config.commands = vec![cmd("term", Target::Folder, &[])];
        config.command_shortcuts.insert("term".into(), "Ctrl+Shift+T".into());
        assert_eq!(config.binding_for("k", true, false, true), Some(Binding::Builtin("copy".into())));
        assert_eq!(config.binding_for("c", true, false, false), None);
        assert_eq!(config.binding_for("x", true, false, false), None);
        assert_eq!(config.binding_for("t", true, true, false), Some(Binding::Command("term".into())));
        assert!(config.conflicts().is_empty());
        config.command_shortcuts.insert("term".into(), "ctrl+v".into());
        assert_eq!(config.conflicts(), vec![("paste".to_owned(), "cmd:term".to_owned())]);
        // The command wins over the built-in one.
        assert_eq!(config.binding_for("v", true, false, false), Some(Binding::Command("term".into())));
    }

    #[test]
    fn splits_and_joins_arguments() {
        assert_eq!(split_args(r#"/c copy "{path}" {dir}\x.txt"#), ["/c", "copy", "{path}", r"{dir}\x.txt"]);
        assert_eq!(split_args("  a   b  "), ["a", "b"]);
        assert_eq!(split_args(r#"a "" b"#), ["a", "", "b"]);
        assert_eq!(split_args(""), Vec::<String>::new());
        let args = split_args(r#"-d "C:\my folder" x"#);
        assert_eq!(split_args(&join_args(&args)), args);
        assert_eq!(join_args(&["a b".to_owned(), "c".to_owned()]), r#""a b" c"#);
    }

    #[test]
    fn parses_shortcuts() {
        assert_eq!(Shortcut::parse("Ctrl+Shift+N"), Some(Shortcut { ctrl: true, shift: true, alt: false, key: "n".into() }));
        assert_eq!(Shortcut::parse("alt + Intro").map(|s| s.key), Some("enter".into()));
        assert_eq!(Shortcut::parse("ctrl+,").map(|s| s.key), Some(",".into()));
        assert_eq!(Shortcut::parse("ctrl++").map(|s| s.key), Some("+".into()));
        assert_eq!(Shortcut::parse("ctrl+a+b"), None);
        assert_eq!(Shortcut::parse("ctrl"), None);
        assert_eq!(Shortcut::parse("ctrl+shift+n").unwrap().label(), format!("Ctrl+{}+N", tr("Shift", "Mayús")));
        assert_eq!(Shortcut::parse("ctrl+,").unwrap().label(), "Ctrl+,");
    }

    #[cfg(windows)]
    #[test]
    fn fills_commands_with_the_selection() {
        let command = Command { id: "t".into(), run: "%COMSPEC%".into(), args: strings(&["/c", "echo", "{name}|{stem}|{ext}|{parent}|{dir}", "{paths}"]), ..Command::default() };
        let picked = vec![PathBuf::from(r"C:\x\photo.png"), PathBuf::from(r"C:\x\other.jpg")];
        let launch = expand(&command, &picked, Path::new(r"C:\x"));
        assert_ne!(launch.program, "%COMSPEC%");
        assert_eq!(launch.args[2], r"photo.png|photo|png|C:\x|C:\x");
        assert_eq!(&launch.args[3..], [r"C:\x\photo.png", r"C:\x\other.jpg"]);
        // Without selection, the folder in view acts as the item.
        let launch = expand(&Command { args: strings(&["{path}", "{paths}"]), ..command.clone() }, &[], Path::new(r"D:\folder"));
        assert_eq!(launch.args, [r"D:\folder", r"D:\folder"]);
        // Arguments go separately: a name with spaces or symbols is neither split nor interpreted.
        let weird = vec![PathBuf::from(r"C:\x\a b & c.txt")];
        assert_eq!(expand(&Command { args: strings(&["{path}"]), ..command }, &weird, Path::new(r"C:\x")).args, [r"C:\x\a b & c.txt"]);
        assert_eq!(expand_env("%NEVER_EXISTS% 100%"), "%NEVER_EXISTS% 100%");
    }

    #[cfg(not(windows))]
    #[test]
    fn fills_commands_with_the_selection() {
        let command = Command { id: "t".into(), run: "$SHELL".into(), args: strings(&["-c", "{name}|{stem}|{ext}|{parent}|{dir}", "{paths}"]), ..Command::default() };
        let picked = vec![PathBuf::from("/x/photo.png"), PathBuf::from("/x/other.jpg")];
        let launch = expand(&command, &picked, Path::new("/x"));
        assert_eq!(launch.args[1], "photo.png|photo|png|/x|/x");
        assert_eq!(&launch.args[2..], ["/x/photo.png", "/x/other.jpg"]);
        // Without selection, the folder in view acts as the item.
        let launch = expand(&Command { args: strings(&["{path}", "{paths}"]), ..command.clone() }, &[], Path::new("/folder"));
        assert_eq!(launch.args, ["/folder", "/folder"]);
        // Arguments go separately: a name with spaces or symbols is neither split nor interpreted.
        let weird = vec![PathBuf::from("/x/a b & c.txt")];
        assert_eq!(expand(&Command { args: strings(&["{path}"]), ..command }, &weird, Path::new("/x")).args, ["/x/a b & c.txt"]);
    }

    #[test]
    fn saves_loads_and_tolerates_errors() {
        let root = std::env::temp_dir().join(format!("talis-config-{}", std::process::id()));
        let path = root.join("config.toml");
        let mut config = Config::default();
        config.general.theme = Theme::Dark;
        config.commands = vec![cmd("term", Target::Folder, &["rs"])];
        config.shortcuts.insert("copy".into(), "ctrl+shift+c".into());
        config.save(&path).unwrap();
        let (loaded, error) = Config::load(&path);
        assert_eq!(error, None);
        assert_eq!(loaded, config);
        // A broken file does not prevent starting: it goes back to the default settings and says so.
        std::fs::write(&path, "[general\ntheme = ").unwrap();
        let (loaded, error) = Config::load(&path);
        assert_eq!(loaded, Config::default());
        assert!(error.is_some());
        // Out of range values or commands without a program are corrected.
        std::fs::write(&path, "[general]\nicon_size = 9999\ndouble_click_ms = 1\n[[command]]\nid = \"a\"\n[[command]]\nid = \"b\"\nrun = \"x\"\n[[command]]\nid = \"b\"\nrun = \"y\"\n").unwrap();
        let (loaded, error) = Config::load(&path);
        assert_eq!(error, None);
        assert_eq!((loaded.general.icon_size, loaded.general.double_click_ms), (192.0, 150));
        assert_eq!(loaded.commands.len(), 1);
        assert_eq!(loaded.commands[0].run, "x");
        // Missing file: default settings, no error.
        assert_eq!(Config::load(&root.join("none.toml")), (Config::default(), None));
        let _ = std::fs::remove_dir_all(&root);
    }
}
