//! The Settings screen: edits `config.toml` without touching the file. Each change is saved and
//! applied at once.

use std::time::Instant;
use crate::i18n::{tr, trf};
use std::collections::HashMap;

use super::*;
use talis_shared::controls;
use crate::config::{self, Config};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum List {
    Menu,
    /// The second menu of an item.
    More,
    Background,
    Toolbar,
    /// The sections of the sidebar.
    Sidebar,
    /// The buttons beside the address bar.
    Navigation,
    /// The buttons after the address bar.
    BarRight,
    /// The entries of a custom submenu (by its position in `groups`).
    Group(usize),
}

/// Which action a shortcut belongs to.
#[derive(Clone, PartialEq, Eq, Debug)]
pub(super) enum Target {
    Builtin(String),
    Command(String),
}

/// The drawings offered for a command or a submenu (Lucide names). Any other can be written in config.toml.
const ICONS: [&str; 48] = [
    "terminal", "code", "folder", "folder-open", "file", "file-text", "image", "film", "music", "archive", "package", "download",
    "upload", "copy", "scissors", "clipboard", "trash-2", "pen-line", "search", "eye", "lock", "key", "shield", "wrench",
    "settings", "hammer", "bug", "play", "rocket", "zap", "git-branch", "database", "server", "cloud", "globe", "link",
    "send", "mail", "printer", "monitor", "cpu", "hard-drive", "star", "heart", "tag", "bookmark", "palette", "gamepad-2",
];

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
enum Field {
    Name,
    Icon,
    Run,
    Args,
    Extensions,
}

/// A list entry dragged to move it.
#[derive(Clone)]
struct DragRow {
    list: List,
    from: usize,
}

/// An entry that is in neither menu, dragged into one. `only` is for "windows", which means a
/// different thing in each.
#[derive(Clone)]
struct DragNew {
    id: String,
    only: Option<List>,
}

/// Moves a row to position `at` of a list: the same one, or from one item menu to the other.
fn move_row(config: &mut Config, (from, index): (List, usize), to: List, at: usize) {
    let item_menu = |l| matches!(l, List::Menu | List::More);
    let source = list_ref(config, from);
    let Some(id) = source.get(index) else { return };
    if from != to && (!item_menu(from) || !item_menu(to) || id == config::WINDOWS) {
        return;
    }
    let repeated = from != to && id != config::SEPARATOR && list_ref(config, to).contains(id);
    let Some(item) = list_mut(config, from).map(|items| items.remove(index)) else { return };
    if let Some(items) = list_mut(config, to).filter(|_| !repeated) {
        items.insert(at.min(items.len()), item);
    }
}

fn add_row(config: &mut Config, new: &DragNew, to: List, at: usize) {
    if new.only.is_some_and(|only| only != to) || (new.id != config::SEPARATOR && list_ref(config, to).contains(&new.id)) {
        return;
    }
    if let Some(items) = list_mut(config, to) {
        items.insert(at.min(items.len()), new.id.clone());
    }
}

/// What the list on the left of Settings chooses.
#[derive(Default, Clone, Copy, PartialEq)]
enum Section {
    #[default]
    Appearance,
    General,
    Windows,
    Menu,
    Layout,
    Shortcuts,
    About,
}

#[derive(Default)]
pub(super) struct State {
    /// The section shown.
    section: Section,
    /// When it was chosen.
    turned: Option<Instant>,
    /// List being added to (the open "Add" panel).
    adding: Option<List>,
    /// Shortcut being recorded: the next key sets it.
    pub(super) recording: Option<Target>,
    /// The row of a list (command or submenu) being edited in view.
    open_row: Option<String>,
    /// Text inputs of the commands, created when opening them.
    inputs: HashMap<(String, Field), Entity<InputState>>,
    subscriptions: Vec<Subscription>,
    confirm_reset: bool,
    /// The picker of an accent color of one's own.
    pub(super) picker: Option<super::picker::Own>,
    /// What was read from the registry; queried when Settings opens.
    windows: Option<system::Options>,
}

/// "ctrl+shift+k" from what was pressed.
pub(super) fn shortcut_text(ctrl: bool, shift: bool, alt: bool, key: &str) -> String {
    let mut parts: Vec<&str> = Vec::new();
    if ctrl {
        parts.push("ctrl");
    }
    if shift {
        parts.push("shift");
    }
    if alt {
        parts.push("alt");
    }
    parts.push(key);
    parts.join("+")
}

pub(super) fn list_mut(config: &mut Config, list: List) -> Option<&mut Vec<String>> {
    Some(match list {
        List::Menu => &mut config.menu.items,
        List::More => &mut config.menu.more,
        List::Background => &mut config.menu.background,
        List::Toolbar => &mut config.toolbar.buttons,
        List::Sidebar => &mut config.layout.sidebar,
        List::Navigation => &mut config.layout.navigation,
        List::BarRight => &mut config.layout.bar_right,
        List::Group(i) => &mut config.groups.get_mut(i)?.items,
    })
}

pub(super) fn list_ref(config: &Config, list: List) -> Vec<String> {
    match list {
        List::Menu => config.menu.items.clone(),
        List::More => config.menu.more.clone(),
        List::Background => config.menu.background.clone(),
        List::Toolbar => config.toolbar.buttons.clone(),
        List::Sidebar => config.layout.sidebar.clone(),
        List::Navigation => config.layout.navigation.clone(),
        List::BarRight => config.layout.bar_right.clone(),
        List::Group(i) => config.groups.get(i).map(|g| g.items.clone()).unwrap_or_default(),
    }
}

pub(super) fn list_key(list: List) -> String {
    match list {
        List::Menu => "lm".to_owned(),
        List::More => "lo".to_owned(),
        List::Background => "lb".to_owned(),
        List::Toolbar => "lt".to_owned(),
        List::Sidebar => "ls".to_owned(),
        List::Navigation => "ln".to_owned(),
        List::BarRight => "lr".to_owned(),
        List::Group(i) => format!("lg{i}"),
    }
}

/// Built-in actions that make sense in each list.
fn allowed(list: List) -> &'static [&'static str] {
    match list {
        List::Menu | List::More | List::Group(_) => &[
            "open", "open_in_tab", "open_with", "pin", "unpin", "cut", "copy", "paste", "compress", "extract", "copy_path", "rename", "delete", "send_qr",
            "verify_hash", "properties", "add_to_tray",
        ],
        List::Sidebar => &config::SIDEBAR_SECTIONS,
        List::Navigation | List::BarRight => &config::TOOL_ITEMS,
        List::Background => &["new_folder", "paste", "undo", "select_all", "reload", "pin_here", "folder_properties"],
        List::Toolbar => &[
            "cut", "copy", "paste", "rename", "delete", "compress", "extract", "open", "properties", "copy_path", "undo", "back", "forward", "up", "reload", "new_tab",
            "toggle_hidden", "toggle_view", "settings", "deep_search", "search_everywhere", "split_view",
        ],
    }
}

/// Actions with a shortcut shown in the table.
const SHORTCUT_ROWS: [&str; 24] = [
    "open", "properties", "cut", "copy", "paste", "rename", "delete", "new_folder", "undo", "select_all", "reload", "back", "forward", "up", "edit_address", "new_tab",
    "close_tab", "toggle_hidden", "copy_path", "deep_search", "search_everywhere", "split_view", "preview_panel", "settings",
];

/// "Add…" options that create something instead of adding an existing entry.
const NEW_COMMAND: &str = "new:command";
const NEW_GROUP: &str = "new:group";
const PRESET_TERMINAL: &str = "preset:terminal";
const PRESET_CODE: &str = "preset:vscode";

/// Icon and name of a list entry.
pub(super) fn entry_info(config: &Config, id: &str) -> (Lucide, String) {
    match id {
        "favorites" => (Lucide::Star, tr("Favorites", "Favoritos").to_owned()),
        "drives" => (Lucide::HardDrive, tr("Drives", "Unidades").to_owned()),
        "tags" => (Lucide::Tag, tr("Tags (when any is in use)", "Etiquetas (cuando hay alguna en uso)").to_owned()),
        config::SEPARATOR => (Lucide::Minus, tr("Separator", "Separador").to_owned()),
        config::WINDOWS => (Lucide::Ellipsis, tr("More options ▸", "Más opciones ▸").to_owned()),
        config::NEW => (Lucide::FilePlus, tr("New ▸ (document, shortcut…)", "Nuevo ▸ (documento, acceso directo…)").to_owned()),
        NEW_COMMAND => (Lucide::SquareTerminal, tr("New command…", "Nuevo comando…").to_owned()),
        NEW_GROUP => (Lucide::FolderPlus, tr("New submenu…", "Nuevo desplegable…").to_owned()),
        PRESET_TERMINAL => (Lucide::Terminal, tr("Example: open terminal here", "Ejemplo: abrir terminal aquí").to_owned()),
        PRESET_CODE => (Lucide::Code, tr("Example: open in VS Code", "Ejemplo: abrir en VS Code").to_owned()),
        other => {
            if let Some(command) = other.strip_prefix("cmd:") {
                match config.command(command) {
                    Some(c) => (icon_by_name(&c.icon), c.name.clone()),
                    None => (Lucide::CircleAlert, trf!("Command \"{command}\" (no longer exists)", "Comando «{command}» (ya no existe)")),
                }
            } else if let Some(group) = other.strip_prefix("group:") {
                match config.group(group) {
                    Some(g) => (icon_by_name(&g.icon), trf!("{} ▸ submenu", "{} ▸ desplegable", g.name)),
                    None => (Lucide::CircleAlert, trf!("Submenu \"{group}\" (no longer exists)", "Desplegable «{group}» (ya no existe)")),
                }
            } else {
                builtin_meta(other).map_or((Lucide::Circle, other.to_owned()), |(i, l)| (i, l.to_owned()))
            }
        }
    }
}

impl Explorer {
    /// Changes the settings, saves them and applies them at once.
    pub(super) fn edit_config(&mut self, window: &mut Window, cx: &mut Context<Self>, change: impl FnOnce(&mut Config)) {
        let mut config = self.app.config.clone();
        change(&mut config);
        if config != self.app.config {
            self.app.set_config(config);
            self.apply_config(window, cx);
        }
        cx.notify();
    }

    pub(super) fn set_shortcut(&mut self, window: &mut Window, cx: &mut Context<Self>, target: &Target, text: Option<String>) {
        self.edit_config(window, cx, |c| {
            let map = match target {
                Target::Builtin(_) => &mut c.shortcuts,
                Target::Command(_) => &mut c.command_shortcuts,
            };
            let (Target::Builtin(id) | Target::Command(id)) = target;
            match text {
                Some(text) => map.insert(id.clone(), text),
                None => map.remove(id),
            };
        });
    }

    // ---- pieces ----

    fn card(&self, title: &str, hint: &str, p: &Palette) -> Div {
        div()
            .flex()
            .flex_col()
            .gap(px(12.0))
            .p(px(16.0))
            .rounded(px(theme::round(12.0)))
            .bg(glass(p.field))
            .child(div().font_weight(FontWeight::SEMIBOLD).text_size(px(15.0)).child(title.to_owned()))
            .when(!hint.is_empty(), |d| d.child(div().text_size(px(12.0)).text_color(rgb(p.dim)).child(hint.to_owned())))
    }

    fn setting_row(&self, title: &str, hint: &str, control: impl IntoElement, p: &Palette) -> Div {
        div()
            .flex()
            .items_center()
            .gap(px(16.0))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_w_0()
                    .child(div().text_size(px(13.5)).child(title.to_owned()))
                    .when(!hint.is_empty(), |d| d.child(div().text_size(px(12.0)).text_color(rgb(p.dim)).child(hint.to_owned()))),
            )
            .child(control)
    }

    pub(super) fn segmented(
        &self,
        window: &mut Window,
        id: &'static str,
        labels: &[&'static str],
        active: usize,
        p: &Palette,
        cx: &mut Context<Self>,
        on: impl Fn(&mut Self, usize, &mut Window, &mut Context<Self>) + Clone + 'static,
    ) -> Div {
        self.segmented_on(window, id, labels, active, p.surface, p, cx, on)
    }

    #[allow(clippy::too_many_arguments)]
    fn segmented_on(
        &self,
        window: &mut Window,
        id: &'static str,
        labels: &[&'static str],
        active: usize,
        background: u32,
        p: &Palette,
        cx: &mut Context<Self>,
        on: impl Fn(&mut Self, usize, &mut Window, &mut Context<Self>) + Clone + 'static,
    ) -> Div {
        let mut items = Vec::new();
        for (i, label) in labels.iter().enumerate() {
            let on = on.clone();
            items.push(
                div()
                    .id((id, i))
                    .role(Role::Button)
                    .aria_label(*label)
                    .flex()
                    .items_center()
                    .px(px(12.0))
                    .h(px(26.0))
                    .rounded(px(theme::round(6.0)))
                    .text_size(px(12.5))
                    .font_weight(FontWeight::MEDIUM)
                    .map(|d| match i == active {
                        true => d.text_color(rgb(p.on_accent)),
                        false => d.text_color(rgb(p.dim)).hover(|s| s.bg(rgb(p.hover))),
                    })
                    .child(*label)
                    .cursor_pointer()
                    .on_click(cx.listener(move |this, _, window, cx| on(this, i, window, cx))),
            );
        }
        controls::segmented(id, items, active, p.accent, window, cx).rounded(px(theme::round(8.0))).bg(glass(background))
    }

    #[allow(clippy::too_many_arguments)]
    pub(super) fn toggle(&self, window: &mut Window, id: impl Into<gpui::ElementId>, on: bool, name: &str, p: &Palette, cx: &mut Context<Self>, change: impl Fn(&mut Self, &mut Window, &mut Context<Self>) + 'static) -> Stateful<Div> {
        let label = format!("{name}: {}", if on { tr("on", "sí") } else { tr("off", "no") });
        controls::toggle(id, on, label, p, window, cx).on_click(cx.listener(move |this, _, window, cx| change(this, window, cx)))
    }

    fn stepper(
        &self,
        id: &'static str,
        text: String,
        p: &Palette,
        cx: &mut Context<Self>,
        less: impl Fn(&mut Self, &mut Window, &mut Context<Self>) + 'static,
        more: impl Fn(&mut Self, &mut Window, &mut Context<Self>) + 'static,
    ) -> Div {
        let step = |sign: &'static str, icon: Lucide, handler: Box<dyn Fn(&mut Self, &mut Window, &mut Context<Self>)>, cx: &mut Context<Self>| {
            icon_button((id, usize::from(sign == "+")), icon, if sign == "+" { tr("More", "Más") } else { tr("Less", "Menos") }, true, p)
                .w(px(30.0))
                .cursor_pointer()
                .on_click(cx.listener(move |this, _, window, cx| handler(this, window, cx)))
        };
        div()
            .flex()
            .flex_none()
            .items_center()
            .gap(px(4.0))
            .p(px(2.0))
            .rounded(px(theme::round(8.0)))
            .bg(glass(p.surface))
            .child(step("-", Lucide::Minus, Box::new(less), cx))
            .child(div().min_w(px(64.0)).text_center().text_size(px(13.0)).child(text))
            .child(step("+", Lucide::Plus, Box::new(more), cx))
    }

    pub(super) fn small_button(&self, id: impl Into<gpui::ElementId>, label: &str, icon: Option<Lucide>, p: &Palette) -> Stateful<Div> {
        self.small_button_colored(id, label, icon, p.accent_text, p)
    }

    /// Button with text; `icon_color` is that of the icon (red on those that delete).
    fn small_button_colored(&self, id: impl Into<gpui::ElementId>, label: &str, icon: Option<Lucide>, icon_color: u32, p: &Palette) -> Stateful<Div> {
        div()
            .id(id)
            .role(Role::Button)
            .aria_label(label.to_owned())
            .flex()
            .flex_none()
            .items_center()
            .gap(px(6.0))
            .h(px(28.0))
            .px(px(10.0))
            .rounded(px(theme::round(8.0)))
            .bg(glass(p.surface))
            .hover(|s| s.bg(rgb(p.hover)))
            .text_size(px(12.5))
            .font_weight(FontWeight::MEDIUM)
            .when_some(icon, |d, i| d.child(lucide(i, 14.0).text_color(rgb(icon_color))))
            .child(label.to_owned())
    }

    // ---- sections ----

    pub(super) fn settings_view(&mut self, window: &mut Window, p: &Palette, cx: &mut Context<Self>) -> Div {
        let c = self.app.config.clone();
        let shown = self.settings.section;
        let sections = [
            (Section::Appearance, Lucide::Palette, tr("Appearance", "Apariencia")),
            (Section::General, Lucide::SlidersHorizontal, tr("General", "General")),
            (Section::Windows, Lucide::AppWindow, system_name()),
            (Section::Menu, Lucide::SquareMenu, tr("Context menu", "Menú contextual")),
            (Section::Layout, Lucide::PanelsTopLeft, tr("Layout and toolbar", "Diseño y barra")),
            (Section::Shortcuts, Lucide::Keyboard, tr("Shortcuts", "Atajos")),
            (Section::About, Lucide::Info, tr("About", "Acerca de")),
        ];
        let title = div().px(px(10.0)).pb(px(8.0)).font_weight(FontWeight::SEMIBOLD).text_size(px(18.0)).child(tr("Settings", "Configuración"));
        let mut list = div().flex().flex_col().flex_none().w(px(190.0)).gap(px(2.0)).pt(px(4.0)).pr(px(12.0)).child(title);
        for (section, icon, name) in sections {
            // Only the installed copy changes how Windows behaves.
            if section == Section::Windows && !system::installed() {
                continue;
            }
            let row = div()
                .id(("section", section as usize))
                .role(Role::Tab)
                .aria_label(name)
                .flex()
                .flex_none()
                .items_center()
                .gap(px(9.0))
                .h(px(32.0))
                .px(px(10.0))
                .rounded(px(theme::round(8.0)))
                .map(|r| match section == shown {
                    true => r.bg(glass(p.selected)),
                    false => r.hover(|s| s.bg(rgb(p.hover))),
                })
                .child(lucide(icon, 16.0).text_color(rgb(p.accent_text)))
                .child(div().min_w_0().truncate().child(name))
                .cursor_pointer()
                .on_click(cx.listener(move |this, _, _, cx| {
                    // What was half done in the section left behind is dropped.
                    let settings = &mut this.settings;
                    (settings.section, settings.recording, settings.adding, settings.confirm_reset) = (section, None, None, false);
                    settings.turned = Some(Instant::now());
                    cx.notify();
                }));
            list = list.child(row);
        }
        let content = div().flex().flex_col().gap(px(14.0)).w_full().max_w(px(900.0)).pb(px(24.0));
        let content = match shown {
            Section::Appearance => content.child(self.appearance_section(&c, window, p, cx)),
            Section::General => content.child(self.general_section(&c, window, p, cx)),
            Section::Windows => content.children(self.windows_section(window, p, cx)),
            Section::Menu => content.child(self.menu_section(&c, window, p, cx)),
            Section::Layout => {
                let layout = self.layout_section(&c, window, p, cx);
                content.child(layout).child(self.toolbar_section(&c, window, p, cx))
            }
            Section::Shortcuts => content.child(self.shortcuts_section(&c, p, cx)),
            Section::About => {
                let footer = self.footer(p, cx);
                content.child(self.card("Talis Files", "", p).child(footer))
            }
        };
        // One scroll per section: each opens at its top.
        let content = match self.settings.turned {
            Some(since) => self.risen(since, content, window),
            None => content,
        };
        let scroll = div().id(("settings", shown as usize)).flex_1().min_w_0().h_full().overflow_y_scroll().child(content);
        div().flex().flex_1().min_h_0().px(px(12.0)).pt(px(8.0)).child(list).child(scroll)
    }

    /// The same that is chosen when installing. Only on the installed copy.
    fn windows_section(&mut self, window: &mut Window, p: &Palette, cx: &mut Context<Self>) -> Option<Div> {
        if !system::installed() {
            return None;
        }
        let now = *self.settings.windows.get_or_insert_with(system::options);
        let default = self.toggle(window, "default-explorer", now.default_explorer, tr("Default file explorer", "Explorador predeterminado"), p, cx, move |this, _, cx| {
            this.set_windows(cx, system::Options { default_explorer: !now.default_explorer, ..now }, move || system::set_default_explorer(!now.default_explorer));
        });
        let background = self.toggle(window, "background", now.background, tr("Keep running in the background", "Mantener en segundo plano"), p, cx, move |this, _, cx| {
            this.set_windows(cx, system::Options { background: !now.background, ..now }, move || system::set_background(!now.background));
        });
        let launcher = self.toggle(window, "launcher", now.launcher, system::LAUNCHER_NAME, p, cx, move |this, _, cx| {
            this.set_windows(cx, system::Options { launcher: !now.launcher, ..now }, move || system::set_launcher(!now.launcher));
        });
        let (shortcut, tray_icon) = (self.app.config.launcher.shortcut, self.app.config.launcher.tray_icon);
        // The Windows key is one more choice; the combination chosen before keeps working with it.
        let takes = self.app.config.launcher.windows_key;
        let labels: Vec<&'static str> = [if cfg!(windows) { "Windows" } else { tr("Super", "Super") }].into_iter().chain(config::Hotkey::ALL.map(config::Hotkey::label)).collect();
        let picked = if takes { 0 } else { 1 + config::Hotkey::ALL.iter().position(|h| *h == shortcut).unwrap_or(0) };
        // A drop-down: the five do not fit side by side.
        let choose = move |this: &mut Self, i: usize, window: &mut Window, cx: &mut Context<Self>| {
            let Some(wanted) = i.checked_sub(1).map(|i| config::Hotkey::ALL[i]) else {
                return this.edit_config(window, cx, |c| c.launcher.windows_key = true);
            };
            if wanted != shortcut && !tray::available(wanted) {
                let keys = wanted.label();
                this.app.dialog = Some(Dialog::Message(trf!("Another program already uses {keys}.", "Otro programa ya usa {keys}.")));
                cx.notify();
                return;
            }
            this.edit_config(window, cx, |c| (c.launcher.shortcut, c.launcher.windows_key) = (wanted, false));
        };
        let view = self.me.clone();
        let options = labels.iter().map(|label| SharedString::from(label.to_string())).collect();
        let keys = controls::select("launcher-shortcut", options, picked, 190.0, p, window, cx, move |i, window, cx| {
            let _ = view.update(cx, |this, cx| choose(this, i, window, cx));
        });
        let also = match takes {
            true => {
                let keys = shortcut.label();
                if cfg!(windows) {
                    trf!("The key alone, instead of Start. {keys} still works.", "La tecla sola, en vez de Inicio. {keys} sigue funcionando.")
                } else {
                    trf!("The Super key (the one with the Windows logo) alone, instead of the application menu. {keys} still works.", "La tecla Super (la del logo de Windows) sola, en vez del menú de aplicaciones. {keys} sigue funcionando.")
                }
            }
            false => String::new(),
        };
        // Only worth asking with more than one monitor.
        let found = crate::screens::list(cx);
        let screen = (found.len() > 1).then(|| {
            let saved = self.app.config.launcher.screen.clone();
            let picked = 1 + found.iter().position(|s| s.name == saved).unwrap_or(usize::MAX - 1);
            let picked = if picked > found.len() { 0 } else { picked };
            let options: Vec<SharedString> = std::iter::once(SharedString::from(tr("Active screen", "Pantalla activa"))).chain(talis_shared::screens::labels(&found).into_iter().map(SharedString::from)).collect();
            let names: Vec<String> = found.iter().map(|s| s.name.clone()).collect();
            let view = self.me.clone();
            controls::select("launcher-screen", options, picked, 260.0, p, window, cx, move |i, window, cx| {
                let wanted = i.checked_sub(1).map(|i| names[i].clone()).unwrap_or_default();
                let _ = view.update(cx, |this, cx| this.edit_config(window, cx, |c| c.launcher.screen = wanted));
            })
        });
        let icon = self.toggle(window, "launcher-tray", tray_icon, tr("Icon next to the clock", "Icono junto al reloj"), p, cx, move |this, window, cx| {
            this.edit_config(window, cx, |c| c.launcher.tray_icon = !tray_icon);
        });
        let offers = self.app.config.launcher.recent;
        let recent = self.toggle(window, "launcher-recent", offers, tr("Recent programs", "Programas recientes"), p, cx, move |this, window, cx| {
            this.edit_config(window, cx, |c| c.launcher.recent = !offers);
        });
        Some(
            self.card(system_name(), "", p)
                .child(self.setting_row(tr("Default file explorer", "Explorador predeterminado"), if cfg!(windows) { tr("Folders and Win+E open Talis Files.", "Las carpetas y Win+E abren Talis Files.") } else { tr("Folders open in Talis Files.", "Las carpetas abren en Talis Files.") }, default, p))
                .child(self.setting_row(tr("Keep running in the background", "Mantener en segundo plano"), if cfg!(windows) { tr("Starts with Windows without a window, so folders open instantly. Uses some memory all the time.", "Arranca con Windows sin ventana, así las carpetas abren al instante. Usa algo de memoria todo el tiempo.") } else { tr("Starts with the session without a window, so folders open instantly. Uses some memory all the time.", "Arranca con la sesión sin ventana, así las carpetas abren al instante. Usa algo de memoria todo el tiempo.") }, background, p))
                .child(self.setting_row(system::LAUNCHER_NAME, if cfg!(windows) { tr("Opens programs and files from anywhere. Starts with Windows.", "Abre programas y archivos desde cualquier lado. Arranca con Windows.") } else { tr("Opens programs and files from anywhere. Starts with the session.", "Abre programas y archivos desde cualquier lado. Arranca con la sesión.") }, launcher, p))
                .when(now.launcher, |card| {
                    card.child(self.setting_row(tr("Launcher shortcut", "Atajo del launcher"), &also, keys, p))
                        .children(screen.map(|select| self.setting_row(tr("Screen", "Pantalla"), tr("The active one is where you are working: it follows the mouse. Or always the same one.", "La activa es donde estás trabajando: sigue al mouse. O siempre la misma."), select, p)))
                        .child(self.setting_row(tr("Recent programs", "Programas recientes"), tr("Shows the last ones opened before you type.", "Muestra los últimos abiertos antes de escribir."), recent, p))
                        // The icon in the tray is only drawn on Windows for now.
                        .when(cfg!(windows), |card| card.child(self.setting_row(tr("Icon next to the clock", "Icono junto al reloj"), tr("Click it to open the launcher.", "Haz clic para abrir el launcher."), icon, p)))
                }),
        )
    }

    fn set_windows(&mut self, cx: &mut Context<Self>, shown: system::Options, change: impl FnOnce() -> std::io::Result<()> + Send + 'static) {
        self.settings.windows = Some(shown);
        let work = cx.background_executor().spawn(async move { change() });
        cx.spawn(async move |this, cx| {
            if let Err(e) = work.await {
                let _ = this.update(cx, |this, cx| {
                    // Read again whatever ended up there.
                    this.settings.windows = None;
                    this.app.dialog = Some(Dialog::Message(trf!("Could not change it: {e}", "No se pudo cambiar: {e}")));
                    cx.notify();
                });
            }
        })
        .detach();
        cx.notify();
    }

    fn general_section(&mut self, c: &Config, window: &mut Window, p: &Palette, cx: &mut Context<Self>) -> Div {
        let g = &c.general;
        let animations = self.segmented(window, "animations", &[tr("Automatic", "Automático"), tr("Yes", "Sí"), "No"], g.animations as usize, p, cx, |this, i, window, cx| {
            this.edit_config(window, cx, |c| c.general.animations = [config::Animations::Auto, config::Animations::On, config::Animations::Off][i]);
        });
        let view = self.segmented(window, "initial-view", &[tr("Details", "Detalles"), tr("Icons", "Iconos")], g.default_view as usize, p, cx, |this, i, window, cx| {
            this.edit_config(window, cx, |c| c.general.default_view = [config::View::List, config::View::Grid][i]);
        });
        let hidden = self.toggle(window, "initial-hidden", g.show_hidden, tr("Show hidden files", "Ver archivos ocultos"), p, cx, |this, window, cx| {
            this.edit_config(window, cx, |c| c.general.show_hidden = !c.general.show_hidden);
        });
        let size = self.stepper(
            "icon-size",
            format!("{} px", g.icon_size as u32),
            p,
            cx,
            |this, window, cx| this.edit_config(window, cx, |c| c.general.icon_size = (c.general.icon_size - 8.0).clamp(48.0, 192.0)),
            |this, window, cx| this.edit_config(window, cx, |c| c.general.icon_size = (c.general.icon_size + 8.0).clamp(48.0, 192.0)),
        );
        let click = self.stepper(
            "double-click",
            format!("{} ms", g.double_click_ms),
            p,
            cx,
            |this, window, cx| this.edit_config(window, cx, |c| c.general.double_click_ms = c.general.double_click_ms.saturating_sub(50).clamp(150, 2000)),
            |this, window, cx| this.edit_config(window, cx, |c| c.general.double_click_ms = (c.general.double_click_ms + 50).clamp(150, 2000)),
        );
        let index = self.toggle(window, "search-index", g.search_index, tr("Search index", "Índice de búsqueda"), p, cx, |this, window, cx| {
            this.edit_config(window, cx, |c| c.general.search_index = !c.general.search_index);
        });
        self.card(tr("General", "General"), tr("Changes apply at once. View, hidden files and icon size are only the starting point: afterwards the program remembers what you last used.", "Cambia al instante. La vista, los archivos ocultos y el tamaño de iconos valen como punto de partida: después el programa recuerda lo último que usaste."), p)
            .child(self.setting_row(tr("Animations", "Animaciones"), tr("Automatic follows the Windows \"Show animations\" setting.", "Automático sigue el ajuste «Mostrar animaciones» de Windows."), animations, p))
            .child(self.setting_row(tr("Initial view", "Vista inicial"), "", view, p))
            .child(self.setting_row(tr("Show hidden files", "Ver archivos ocultos"), "", hidden, p))
            .child(self.setting_row(tr("Icon size", "Tamaño de los iconos"), tr("In icon view.", "En la vista de iconos."), size, p))
            .child(self.setting_row(tr("Double click", "Doble clic"), tr("Maximum time between the two clicks.", "Tiempo máximo entre los dos clics."), click, p))
            .child(self.setting_row(
                tr("Search index", "Índice de búsqueda"),
                tr("Walks the fixed drives in the background (about 75 MB per million and a half files) to search the whole computer instantly, with the \"PC\" selector of the search box or Ctrl+Shift+F. Updated every 15 minutes.", "Recorre los discos fijos en segundo plano (unos 75 MB por millón y medio de archivos) para buscar al instante en todo el equipo, con el selector «Equipo» de la caja de búsqueda o Ctrl+Mayús+F. Se actualiza cada 15 minutos."),
                index,
                p,
            ))
    }

    /// Saves a change of the theme file and applies it.
    pub(super) fn edit_theme(&mut self, saved: std::io::Result<()>, window: &mut Window, cx: &mut Context<Self>) {
        match saved {
            Ok(()) => self.apply_config(window, cx),
            Err(e) => self.app.dialog = Some(Dialog::Message(trf!("Could not save the theme: {e}", "No se pudo guardar el tema: {e}"))),
        }
        cx.notify();
    }

    /// The theme, as small drawings of the window, and the accent color, as dots.
    fn appearance_section(&mut self, c: &Config, window: &mut Window, p: &Palette, cx: &mut Context<Self>) -> Div {
        let accent = theme::palette(self.dark).accent;
        let acrylic = self.toggle(window, "acrylic", theme::acrylic(), tr("Acrylic bars", "Barras acrílicas"), p, cx, |this, window, cx| {
            let saved = theme::set_acrylic(!theme::acrylic());
            this.edit_theme(saved, window, cx);
        });
        // Half a window drawn small: sidebar, content and a button.
        let drawing_with = |colors: theme::Palette, width: f32| {
            let bar = |w: f32, color: u32| div().w(px(w)).h(px(4.0)).rounded(px(theme::round(2.0))).bg(rgb(color));
            div()
                .flex()
                .w(px(width))
                .h_full()
                .overflow_hidden()
                .bg(rgb(colors.surface))
                .child(div().flex().flex_col().flex_none().gap(px(5.0)).w(px(28.0)).h_full().px(px(5.0)).py(px(9.0)).bg(rgb(colors.chrome)).children([16.0, 12.0, 14.0].map(|w| bar(w, colors.dim))))
                .child(div().flex().flex_col().flex_none().items_start().gap(px(6.0)).p(px(9.0)).child(bar(38.0, colors.text)).child(bar(30.0, colors.track)).child(bar(34.0, colors.track)).child(bar(22.0, accent).h(px(9.0))))
        };
        let drawing = |dark: bool, width: f32| drawing_with(theme::palette(dark), width);
        let mut cards = div().flex().flex_wrap().gap(px(10.0));
        for (theme_of, name) in [(config::Theme::Light, tr("Light", "Claro")), (config::Theme::Dark, tr("Dark", "Oscuro")), (config::Theme::Auto, tr("System", "Sistema"))] {
            let chosen = c.general.theme == theme_of;
            let picture = match theme_of {
                config::Theme::Light => div().flex().child(drawing(false, 100.0)),
                config::Theme::Dark => div().flex().child(drawing(true, 100.0)),
                // Half and half.
                config::Theme::Auto => div().flex().child(drawing(false, 50.0)).child(div().flex().w(px(50.0)).h_full().overflow_hidden().child(drawing(true, 100.0).relative().left(px(-50.0)).flex_none())),
            };
            cards = cards.child(
                div()
                    .id(("theme-card", theme_of as usize))
                    .role(Role::Button)
                    .aria_label(name)
                    .flex()
                    .flex_col()
                    .items_center()
                    .gap(px(6.0))
                    .p(px(6.0))
                    .rounded(px(theme::round(10.0)))
                    .border_2()
                    .border_color(rgb(if chosen { accent } else { p.line }))
                    .hover(|s| s.bg(rgb(p.hover)))
                    .child(picture.h(px(62.0)).rounded(px(theme::round(6.0))).overflow_hidden())
                    .child(div().text_size(px(12.5)).when(chosen, |d| d.font_weight(FontWeight::SEMIBOLD)).child(name))
                    .cursor_pointer()
                    .on_click(cx.listener(move |this, _, window, cx| this.edit_config(window, cx, |c| c.general.theme = theme_of))),
            );
        }
        // How dark the dark theme is: three small drawings, like the theme ones.
        let depth_now = theme::depth();
        let mut depths = div().flex().flex_wrap().gap(px(10.0));
        for (level, name) in [(0u8, tr("Standard", "Estándar")), (1, tr("Deep", "Profundo")), (2, tr("Black", "Negro"))] {
            let chosen = depth_now == level;
            depths = depths.child(
                div()
                    .id(("depth-card", usize::from(level)))
                    .role(Role::Button)
                    .aria_label(name)
                    .flex()
                    .flex_col()
                    .items_center()
                    .gap(px(6.0))
                    .p(px(6.0))
                    .rounded(px(theme::round(10.0)))
                    .border_2()
                    .border_color(rgb(if chosen { accent } else { p.line }))
                    .hover(|s| s.bg(rgb(p.hover)))
                    .child(div().flex().child(drawing_with(theme::depth_palette(level, true), 100.0)).h(px(62.0)).rounded(px(theme::round(6.0))).overflow_hidden())
                    .child(div().text_size(px(12.5)).when(chosen, |d| d.font_weight(FontWeight::SEMIBOLD)).child(name))
                    .cursor_pointer()
                    .on_click(cx.listener(move |this, _, window, cx| {
                        let saved = theme::set_depth(level);
                        this.edit_theme(saved, window, cx);
                    })),
            );
        }
        let using = theme::accent();
        let mut dots = div().flex().flex_wrap().gap(px(10.0));
        for a in &theme::ACCENTS {
            let chosen = using == Some(a.id);
            let (id, name) = (a.id, tr(a.name.0, a.name.1));
            dots = dots.child(
                div()
                    .id(a.id)
                    .role(Role::Button)
                    .aria_label(name)
                    .flex()
                    .items_center()
                    .justify_center()
                    .size(px(34.0))
                    .rounded_full()
                    .border_2()
                    .border_color(if chosen { gpui::Hsla::from(rgb(p.text)) } else { gpui::transparent_black() })
                    .child(div().size(px(24.0)).rounded_full().bg(rgb(a.fill)))
                    .tooltip(move |window, cx| Tooltip::new(name).build(window, cx))
                    .cursor_pointer()
                    .on_click(cx.listener(move |this, _, window, cx| {
                        let saved = theme::set_accent(id);
                        this.edit_theme(saved, window, cx);
                    })),
            );
        }
        let own = self.custom_color(using.is_none(), window, p, cx);
        dots = dots.child(own);
        let color_name = theme::ACCENTS.iter().find(|a| using == Some(a.id)).map_or(tr("Your own color (adjusted so it can be read)", "Color propio (ajustado para que se lea)"), |a| tr(a.name.0, a.name.1));
        let label = |title: &'static str, hint: &'static str| div().flex().flex_col().child(div().text_size(px(13.5)).child(title)).child(div().text_size(px(12.0)).text_color(rgb(p.dim)).child(hint));
        self.card(tr("Theme and color", "Tema y color"), "", p)
            .child(label(tr("Theme", "Tema"), tr("System follows Windows.", "Sistema sigue al de Windows.")))
            .child(cards)
            .child(label(tr("Dark theme level", "Nivel del tema oscuro"), tr("How dark the surfaces are. Black suits OLED screens.", "Qué tan oscuras son las superficies. Negro va bien con pantallas OLED.")))
            .child(depths)
            .child(label(tr("Accent color", "Color de acento"), tr("Buttons, focus and icons, in the whole suite.", "Botones, foco e iconos, en toda la suite.")))
            .child(dots)
            .child(div().text_size(px(12.0)).text_color(rgb(p.dim)).child(color_name))
            .child(self.setting_row(tr("Acrylic bars", "Barras acrílicas"), tr("The window lets what is behind it show through, blurred. On Windows 10, moving or resizing it can feel slow.", "La ventana deja ver, borroso, lo que hay detrás. En Windows 10, moverla o agrandarla puede ir a tirones."), acrylic, p))
    }

    fn menu_section(&mut self, c: &Config, window: &mut Window, p: &Palette, cx: &mut Context<Self>) -> Div {
        let heading = |text: &'static str| div().text_size(px(12.5)).font_weight(FontWeight::MEDIUM).text_color(rgb(p.dim)).child(text);
        self.card(tr("Context menu", "Menú contextual"), tr("Drag entries between the three columns and up or down. \"Add…\" also creates custom commands and submenus; click them to edit them. The triangle paints an entry red (destructive action); this applies to the toolbar too.", "Arrastra las entradas entre las tres columnas y arriba o abajo. «Añadir…» también crea comandos propios y desplegables; púlsalos para editarlos. El triángulo pinta una entrada en rojo (acción destructiva); vale también para la barra."), p)
            .child(heading(tr("When right-clicking a file or folder", "Al hacer clic derecho en un archivo o carpeta")))
            .child(self.menu_board(c, window, p, cx))
            .child(heading(tr("When right-clicking the empty space of the list", "Al hacer clic derecho en el hueco de la lista")).pt(px(6.0)))
            .child(self.list_editor(List::Background, c, window, p, cx))
    }

    /// The item menu at a glance: what it shows, what "More options" shows and what is left out.
    fn menu_board(&mut self, c: &Config, window: &mut Window, p: &Palette, cx: &mut Context<Self>) -> Div {
        let accent = p.accent_text;
        let column = |title: &'static str| {
            let title = div().font_weight(FontWeight::SEMIBOLD).text_size(px(13.0)).child(title);
            div().flex().flex_col().flex_1().min_w(px(250.0)).gap(px(8.0)).p(px(8.0)).rounded(px(theme::round(10.0))).border_1().border_color(rgb(p.line)).child(title)
        };
        let mut board = div().flex().flex_wrap().items_stretch().gap(px(10.0));
        for (list, id, title) in [(List::Menu, "board-menu", tr("Main menu", "Menú principal")), (List::More, "board-more", tr("More options", "Más opciones"))] {
            let editor = self.list_editor(list, c, window, p, cx);
            // Dropped below the last row: it goes to the end.
            let zone = column(title)
                .id(id)
                .drag_over::<DragRow>(move |s, _, _, _| s.border_color(rgb(accent)))
                .drag_over::<DragNew>(move |s, _, _, _| s.border_color(rgb(accent)))
                .on_drop(cx.listener(move |this, d: &DragRow, window, cx| {
                    let from = (d.list, d.from);
                    this.settings.open_row = None;
                    this.edit_config(window, cx, move |c| move_row(c, from, list, usize::MAX));
                }))
                .on_drop(cx.listener(move |this, new: &DragNew, window, cx| {
                    let new = new.clone();
                    this.settings.open_row = None;
                    this.edit_config(window, cx, move |c| add_row(c, &new, list, usize::MAX));
                }))
                .child(editor);
            board = board.child(zone);
        }
        let used = |id: &str| c.menu.items.iter().chain(&c.menu.more).any(|e| e == id);
        let mut unused: Vec<DragNew> = allowed(List::Menu).iter().map(|id| (*id).to_owned())
            .chain(c.commands.iter().map(|command| format!("cmd:{}", command.id)))
            .chain(c.groups.iter().map(|group| format!("group:{}", group.id)))
            .filter(|id| !used(id))
            .map(|id| DragNew { id, only: None })
            .collect();
        for list in [List::Menu, List::More] {
            if !list_ref(c, list).iter().any(|e| e == config::WINDOWS) {
                unused.push(DragNew { id: config::WINDOWS.to_owned(), only: Some(list) });
            }
        }
        let mut left = column(tr("Not used", "Sin usar"))
            .id("board-unused")
            .drag_over::<DragRow>(move |s, _, _, _| s.border_color(rgb(accent)))
            // Dropped here: out of the menu it came from.
            .on_drop(cx.listener(|this, d: &DragRow, window, cx| {
                let (list, from) = (d.list, d.from);
                if matches!(list, List::Menu | List::More) {
                    this.settings.open_row = None;
                    this.edit_config(window, cx, move |c| {
                        if let Some(items) = list_mut(c, list).filter(|items| from < items.len()) {
                            items.remove(from);
                        }
                    });
                }
            }));
        let mut rows = div().flex().flex_col().gap(px(2.0));
        for (n, new) in unused.into_iter().enumerate() {
            let (icon, mut label) = entry_info(c, &new.id);
            if new.only == Some(List::More) {
                label = tr("Windows commands (7-Zip, Git, Send to…)", "Órdenes de Windows (7-Zip, Git, Enviar a…)").to_owned();
            }
            let ghost = label.clone();
            let add = new.clone();
            rows = rows.child(
                div()
                    .id(("board-unused", n))
                    .role(Role::Button)
                    .aria_label(label.clone())
                    .flex()
                    .items_center()
                    .gap(px(10.0))
                    .h(px(32.0))
                    .px(px(8.0))
                    .rounded(px(theme::round(8.0)))
                    .bg(glass(p.surface))
                    .hover(|s| s.bg(rgb(p.hover)))
                    .on_drag(new, move |_, at, _, cx| cx.new(|_| Ghost { what: ghost.clone(), at }))
                    // A click adds it too, without dragging.
                    .cursor_pointer()
                    .on_click(cx.listener(move |this, _, window, cx| {
                        let to = add.only.unwrap_or(List::Menu);
                        this.edit_config(window, cx, |c| add_row(c, &add, to, usize::MAX));
                    }))
                    .child(lucide(Lucide::GripVertical, 15.0).text_color(rgb(p.dim)))
                    .child(lucide(icon, 15.0).text_color(rgb(p.dim)))
                    .child(div().min_w_0().truncate().child(label)),
            );
        }
        left = left.child(rows);
        board.child(left)
    }

    /// Creates a submenu and adds it to this list, open for editing.
    fn add_group(&mut self, window: &mut Window, cx: &mut Context<Self>, list: List) {
        let index = list_ref(&self.app.config, list).len();
        let key = list_key(list);
        self.edit_config(window, cx, |c| {
            let id = (1..).map(|n| format!("group{n}")).find(|id| c.group(id).is_none()).unwrap_or_default();
            if let Some(items) = list_mut(c, list) {
                items.push(format!("group:{id}"));
            }
            c.groups.push(config::Group { id, name: tr("New submenu", "Nuevo desplegable").into(), ..config::Group::default() });
        });
        self.settings.open_row = Some(format!("{key}-{index}"));
    }

    fn delete_group(&mut self, id: &str, window: &mut Window, cx: &mut Context<Self>) {
        let entry = format!("group:{id}");
        self.edit_config(window, cx, |c| {
            c.groups.retain(|g| g.id != id);
            c.menu.items.retain(|e| *e != entry);
            c.menu.more.retain(|e| *e != entry);
            c.menu.background.retain(|e| *e != entry);
            c.menu.destructive.retain(|e| *e != entry);
            for group in &mut c.groups {
                group.items.retain(|e| *e != entry);
            }
        });
        self.settings.inputs.retain(|(owner, _), _| *owner != format!("g:{id}"));
        self.settings.open_row = None;
    }

    /// Editor of a submenu: name, icon and its own entries (which may be other submenus).
    fn group_editor(&mut self, index: usize, c: &Config, window: &mut Window, p: &Palette, cx: &mut Context<Self>) -> Div {
        let Some(group) = c.groups.get(index) else { return div() };
        let owner = format!("g:{}", group.id);
        let field_row = |label: &'static str, input: Div| div().flex().items_center().gap(px(10.0)).child(div().w(px(110.0)).flex_none().text_size(px(12.5)).text_color(rgb(p.dim)).child(label)).child(input);
        let name = self.input_box(&owner, Field::Name, group.name.clone(), tr("Name shown in the menu", "Nombre que se ve en el menú"), window, cx, p);
        let icon = self.icon_picker(&owner, &group.icon, p, cx);
        let delete_id = group.id.clone();
        div()
            .flex()
            .flex_col()
            .gap(px(8.0))
            .p(px(12.0))
            .ml(px(26.0))
            .rounded(px(theme::round(8.0)))
            .bg(glass(p.surface))
            .child(field_row(tr("Name", "Nombre"), name))
            .child(field_row(tr("Icon", "Icono"), icon))
            .child(div().text_size(px(12.5)).font_weight(FontWeight::MEDIUM).text_color(rgb(p.dim)).child(tr("Submenu entries", "Entradas del desplegable")))
            .child(self.list_editor(List::Group(index), c, window, p, cx))
            .child(
                div().flex().justify_end().child(
                    self.small_button_colored(format!("group-delete-{index}"), tr("Delete this submenu", "Eliminar este desplegable"), Some(Lucide::Trash2), p.danger, p)
                        .text_color(rgb(p.danger))
                        .cursor_pointer()
                        .on_click(cx.listener(move |this, _, window, cx| this.delete_group(&delete_id, window, cx))),
                ),
            )
    }

    fn toolbar_section(&mut self, c: &Config, window: &mut Window, p: &Palette, cx: &mut Context<Self>) -> Div {
        self.card(tr("Toolbar", "Barra de herramientas"), tr("The action buttons (at the bottom, when something is selected), in order. \"Add…\" also creates custom commands; click them in the list to edit them.", "Los botones de acción (abajo, al seleccionar algo), en su orden. «Añadir…» también crea comandos propios; púlsalos en la lista para editarlos."), p)
            .child(self.list_editor(List::Toolbar, c, window, p, cx))
    }

    fn layout_section(&mut self, c: &Config, window: &mut Window, p: &Palette, cx: &mut Context<Self>) -> Div {
        let status = self.toggle(window, "ly-status", c.layout.status_bar, tr("Status bar", "Barra de estado"), p, cx, |this, window, cx| {
            this.edit_config(window, cx, |c| c.layout.status_bar = !c.layout.status_bar);
        });
        let heading = |text: &'static str| div().pt(px(6.0)).text_size(px(12.5)).font_weight(FontWeight::MEDIUM).text_color(rgb(p.dim)).child(text);
        let folder = self
            .small_button("ly-folder", tr("Open the theme folder", "Abrir la carpeta del tema"), Some(Lucide::Palette), p)
            .cursor_pointer()
            .on_click(cx.listener(|this, _, _, cx| {
                theme::write_guides();
                if let Err(e) = opener::open(theme::folder()) {
                    this.app.dialog = Some(Dialog::Message(trf!("Could not open {}: {e}", "No se pudo abrir {}: {e}", theme::folder().display())));
                }
                cx.notify();
            }));
        let edit = self
            .small_button("ly-edit", tr("Customize on the window", "Personalizar en la ventana"), Some(Lucide::PencilRuler), p)
            .cursor_pointer()
            .on_click(cx.listener(|this, _, _, cx| {
                this.editing_layout = true;
                this.act(Action::Go(PathBuf::from(HOME)), cx);
            }));
        self.card(tr("Layout and look", "Disposición y aspecto"), tr("Drag to reorder; remove what you do not use. Colors, font and corners are in the theme file, and its folder has a guide to ask your AI agent for changes.", "Se ordena arrastrando y puedes quitar lo que no uses. Los colores, la fuente y los bordes están en el archivo de tema, y su carpeta trae una guía para pedirle cambios a tu agente de IA."), p)
            .child(div().flex().child(edit))
            .child(self.setting_row(tr("Status bar", "Barra de estado"), "", status, p))
            .child(heading(tr("Sidebar sections", "Secciones de la barra lateral")))
            .child(self.list_editor(List::Sidebar, c, window, p, cx))
            .child(heading(tr("Buttons beside the address bar", "Botones junto a la barra de direcciones")))
            .child(self.list_editor(List::Navigation, c, window, p, cx))
            .child(div().flex().child(folder))
    }

    /// List of entries reordered by dragging, with remove and add. A command or a submenu
    /// is edited right there, by clicking its name.
    fn list_editor(&mut self, list: List, c: &Config, window: &mut Window, p: &Palette, cx: &mut Context<Self>) -> Div {
        let key = list_key(list);
        let entries = list_ref(c, list);
        let accent = p.accent_text;
        let mut rows = div().flex().flex_col().gap(px(2.0));
        for (i, id) in entries.iter().enumerate() {
            let (icon, mut label) = entry_info(c, id);
            if list == List::More && id == config::WINDOWS {
                label = tr("Windows commands (7-Zip, Git, Send to…)", "Órdenes de Windows (7-Zip, Git, Enviar a…)").to_owned();
            }
            let separator = id == config::SEPARATOR;
            let destructive = c.is_destructive(id);
            // Only makes sense on actions and commands: not on a separator, a submenu or the Windows commands.
            let fixed = matches!(list, List::Sidebar | List::Navigation);
            let can_flag = !fixed && !separator && id != config::WINDOWS && id != config::NEW && !id.starts_with("group:");
            let (tone_icon, tone_text) = (if destructive { p.danger } else { p.accent_text }, if separator { p.dim } else if destructive { p.danger } else { p.text });
            let flag_id = id.clone();
            let ghost = label.clone();
            let row_key = format!("{key}-{i}");
            let editable = id.starts_with("cmd:") || id.starts_with("group:");
            let open = editable && self.settings.open_row.as_deref() == Some(row_key.as_str());
            // The editor is built before painting the row: it needs to create its text inputs.
            let expanded = if !open {
                None
            } else if let Some(command) = id.strip_prefix("cmd:").and_then(|cid| c.command(cid)).cloned() {
                Some(self.command_editor(&command, window, p, cx))
            } else {
                id.strip_prefix("group:").and_then(|gid| c.groups.iter().position(|g| g.id == gid)).map(|index| self.group_editor(index, c, window, p, cx))
            };
            let toggle_key = row_key.clone();
            let name = div()
                .id(format!("{row_key}-name"))
                .flex()
                .items_center()
                .gap(px(10.0))
                .flex_1()
                .min_w_0()
                .h_full()
                .child(lucide(icon, 15.0).text_color(rgb(tone_icon)))
                .child(div().min_w_0().truncate().text_color(rgb(tone_text)).child(label))
                .when(editable, |d| {
                    d.child(lucide(if open { Lucide::ChevronUp } else { Lucide::ChevronDown }, 14.0).text_color(rgb(p.dim))).cursor_pointer().on_click(cx.listener(move |this, _, _, cx| {
                        this.settings.open_row = if this.settings.open_row.as_deref() == Some(toggle_key.as_str()) { None } else { Some(toggle_key.clone()) };
                        cx.notify();
                    }))
                });
            let row = div()
                .id(row_key.clone())
                .flex()
                .items_center()
                .gap(px(10.0))
                .h(px(32.0))
                .px(px(8.0))
                .rounded(px(theme::round(8.0)))
                .bg(glass(p.surface))
                .on_drag(DragRow { list, from: i }, move |_, at, _, cx| cx.new(|_| Ghost { what: ghost.clone(), at }))
                .drag_over::<DragRow>(move |s, _, _, _| s.border_t_2().border_color(rgb(accent)))
                .on_drop(cx.listener(move |this, d: &DragRow, window, cx| {
                    let from = (d.list, d.from);
                    this.settings.open_row = None;
                    if from.0 != list && (fixed || matches!(from.0, List::Sidebar | List::Navigation)) {
                        return;
                    }
                    this.edit_config(window, cx, move |c| move_row(c, from, list, i));
                }))
                .drag_over::<DragNew>(move |s, _, _, _| s.border_t_2().border_color(rgb(accent)))
                .on_drop(cx.listener(move |this, new: &DragNew, window, cx| {
                    let new = new.clone();
                    this.settings.open_row = None;
                    if fixed {
                        return;
                    }
                    this.edit_config(window, cx, move |c| add_row(c, &new, list, i));
                }))
                .child(lucide(Lucide::GripVertical, 15.0).text_color(rgb(p.dim)))
                .child(name)
                .when(can_flag, |d| {
                    d.child(
                        icon_button(
                            format!("{key}-d-{i}"),
                            Lucide::TriangleAlert,
                            if destructive { tr("Remove the destructive (red) style", "Quitar el estilo destructivo (rojo)") } else { tr("Mark as destructive (red)", "Marcar como destructivo (rojo)") },
                            true,
                            p,
                        )
                        .size(px(26.0))
                        .text_color(rgb(if destructive { p.danger } else { p.dim }))
                        .cursor_pointer()
                        .on_click(cx.listener(move |this, _, window, cx| {
                            let id = flag_id.clone();
                            this.edit_config(window, cx, move |c| match c.menu.destructive.iter().position(|d| *d == id) {
                                Some(pos) => {
                                    c.menu.destructive.remove(pos);
                                }
                                None => c.menu.destructive.push(id),
                            });
                        })),
                    )
                })
                .child(icon_button(format!("{key}-x-{i}"), Lucide::X, tr("Remove", "Quitar"), true, p).size(px(26.0)).cursor_pointer().on_click(cx.listener(move |this, _, window, cx| {
                    this.edit_config(window, cx, move |c| {
                        if let Some(items) = list_mut(c, list).filter(|items| i < items.len()) {
                            items.remove(i);
                        }
                    });
                })));
            rows = rows.child(div().flex().flex_col().gap(px(4.0)).child(row).when_some(expanded, |d, editor| d.child(editor)));
        }
        let adding = self.settings.adding == Some(list);
        let add_button = self.small_button(format!("{key}-open"), if adding { tr("Close", "Cerrar") } else { tr("Add…", "Añadir…") }, Some(if adding { Lucide::X } else { Lucide::Plus }), p).cursor_pointer().on_click(cx.listener(move |this, _, _, cx| {
            this.settings.adding = if this.settings.adding == Some(list) { None } else { Some(list) };
            cx.notify();
        }));
        let mut editor = div().flex().flex_col().gap(px(8.0)).child(rows);
        if adding {
            // First what creates something, then what already exists.
            let mut options: Vec<String> = vec![NEW_COMMAND.to_owned()];
            if list != List::Toolbar {
                options.push(NEW_GROUP.to_owned());
            }
            if c.command("terminal").is_none() {
                options.push(PRESET_TERMINAL.to_owned());
            }
            if c.command("vscode").is_none() {
                options.push(PRESET_CODE.to_owned());
            }
            if list != List::Toolbar {
                options.push(config::SEPARATOR.to_owned());
            }
            if matches!(list, List::Menu | List::More) && !entries.iter().any(|e| e == config::WINDOWS) {
                options.push(config::WINDOWS.to_owned());
            }
            if list == List::Background && !entries.iter().any(|e| e == config::NEW) {
                options.push(config::NEW.to_owned());
            }
            options.extend(allowed(list).iter().filter(|b| !entries.iter().any(|e| e == *b)).map(|b| (*b).to_owned()));
            options.extend(c.commands.iter().map(|command| format!("cmd:{}", command.id)).filter(|id| !entries.contains(id)));
            // Submenus can be nested too (not one inside itself).
            if list != List::Toolbar {
                let own = if let List::Group(i) = list { c.groups.get(i).map(|g| g.id.clone()) } else { None };
                options.extend(c.groups.iter().filter(|g| Some(&g.id) != own.as_ref()).map(|g| format!("group:{}", g.id)).filter(|id| !entries.contains(id)));
            }
            if matches!(list, List::Sidebar | List::Navigation) {
                options = allowed(list).iter().filter(|b| !entries.iter().any(|e| e == *b)).map(|b| (*b).to_owned()).collect();
            }
            let mut chips = div().flex().flex_wrap().gap(px(6.0)).p(px(8.0)).rounded(px(theme::round(8.0))).bg(glass(p.surface));
            for (n, id) in options.into_iter().enumerate() {
                let (icon, label) = entry_info(c, &id);
                let creates = id.starts_with("new:") || id.starts_with("preset:");
                chips = chips.child(
                    self.small_button(format!("{key}-add-{n}"), &label, Some(icon), p)
                        .bg(rgb(if creates { p.selected } else { p.field }))
                        .cursor_pointer()
                        .on_click(cx.listener(move |this, _, window, cx| {
                            this.settings.adding = None;
                            match id.as_str() {
                                NEW_COMMAND => this.add_command(window, cx, list, config::Command { name: tr("New command", "Nuevo comando").into(), ..config::Command::default() }),
                                NEW_GROUP => this.add_group(window, cx, list),
                                PRESET_TERMINAL => this.add_command(
                                    window,
                                    cx,
                                    list,
                                    config::Command {
                                        id: "terminal".into(),
                                        name: tr("Open terminal here", "Abrir terminal aquí").into(),
                                        icon: "terminal".into(),
                                        run: "powershell.exe".into(),
                                        args: vec!["-NoExit".into(), "-Command".into(), "Set-Location -LiteralPath '{dir}'".into()],
                                        ..config::Command::default()
                                    },
                                ),
                                PRESET_CODE => this.add_command(
                                    window,
                                    cx,
                                    list,
                                    config::Command {
                                        id: "vscode".into(),
                                        name: tr("Open in VS Code", "Abrir en VS Code").into(),
                                        icon: "code".into(),
                                        run: "code.cmd".into(),
                                        args: vec!["{paths}".into()],
                                        show_window: false,
                                        ..config::Command::default()
                                    },
                                ),
                                existing => {
                                    let id = existing.to_owned();
                                    this.edit_config(window, cx, move |c| {
                                        if let Some(items) = list_mut(c, list) {
                                            items.push(id);
                                        }
                                    });
                                }
                            }
                        })),
                );
            }
            editor = editor.child(chips);
        }
        editor.child(div().flex().child(add_button))
    }

    fn shortcut_button(&self, id: impl Into<gpui::ElementId>, target: Target, text: String, p: &Palette, cx: &mut Context<Self>) -> Stateful<Div> {
        let recording = self.settings.recording.as_ref() == Some(&target);
        let label = if recording {
            tr("Press the keys…", "Pulsa las teclas…").to_owned()
        } else if text.is_empty() {
            tr("No shortcut", "Sin atajo").to_owned()
        } else {
            text
        };
        self.small_button(id, &label, None, p)
            .min_w(px(130.0))
            .justify_center()
            .when(recording, |d| d.bg(rgb(p.accent)).text_color(rgb(p.on_accent)))
            .cursor_pointer()
            .on_click(cx.listener(move |this, _, window, cx| {
                this.settings.recording = Some(target.clone());
                // The keys reach the window, not a text input.
                window.focus(&this.focus, cx);
                cx.notify();
            }))
    }

    fn shortcuts_section(&mut self, c: &Config, p: &Palette, cx: &mut Context<Self>) -> Div {
        let conflicts = c.conflicts();
        let mut card = self.card(tr("Keyboard shortcuts", "Atajos de teclado"), tr("Click a shortcut and then the new combination (Esc cancels). Arrows, Esc and typing to jump to a name cannot be changed.", "Pulsa un atajo y luego la combinación nueva (Esc cancela). Las flechas, Esc y escribir para saltar a un nombre no se pueden cambiar."), p);
        for id in SHORTCUT_ROWS {
            let Some((icon, label)) = builtin_meta(id) else { continue };
            let current: Vec<String> = c.shortcuts_of(id).iter().map(config::Shortcut::label).collect();
            let changed = c.shortcuts.contains_key(id);
            let clash = conflicts.iter().any(|(a, b)| a == id || b == id);
            let target = Target::Builtin(id.to_owned());
            let (clear, reset) = (target.clone(), target.clone());
            card = card.child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(10.0))
                    .child(lucide(icon, 15.0).text_color(rgb(p.accent_text)))
                    .child(div().flex_1().min_w_0().child(label))
                    .when(clash, |d| d.child(div().text_size(px(12.0)).text_color(rgb(p.danger)).child(tr("Duplicate shortcut", "Atajo repetido"))))
                    .child(self.shortcut_button(("shortcut", id.len() * 100 + SHORTCUT_ROWS.iter().position(|r| *r == id).unwrap_or(0)), target, current.join(" / "), p, cx))
                    .child(icon_button(("shortcut-remove", SHORTCUT_ROWS.iter().position(|r| *r == id).unwrap_or(0)), Lucide::X, tr("Remove the shortcut", "Quitar el atajo"), !current.is_empty(), p).size(px(26.0)).cursor_pointer().on_click(
                        cx.listener(move |this, _, window, cx| this.set_shortcut(window, cx, &clear, Some(String::new()))),
                    ))
                    .child(icon_button(("shortcut-reset", SHORTCUT_ROWS.iter().position(|r| *r == id).unwrap_or(0)), Lucide::RotateCcw, tr("Restore the default", "Volver al de serie"), changed, p).size(px(26.0)).cursor_pointer().on_click(
                        cx.listener(move |this, _, window, cx| this.set_shortcut(window, cx, &reset, None)),
                    )),
            );
        }
        card
    }

    fn input_box(&mut self, command: &str, field: Field, initial: String, placeholder: &'static str, window: &mut Window, cx: &mut Context<Self>, p: &Palette) -> Div {
        let key = (command.to_owned(), field);
        let state = match self.settings.inputs.get(&key) {
            Some(state) => state.clone(),
            None => {
                let state = cx.new(|cx| InputState::new(window, cx).placeholder(placeholder));
                state.update(cx, |s, cx| s.set_value(initial, window, cx));
                let id = command.to_owned();
                let subscription = cx.subscribe_in(&state, window, move |this, input, event: &InputEvent, window, cx| {
                    if matches!(event, InputEvent::Change) {
                        let text = input.read(cx).value().to_string();
                        this.apply_field(&id, field, text, window, cx);
                    }
                });
                self.settings.subscriptions.push(subscription);
                self.settings.inputs.insert(key, state.clone());
                state
            }
        };
        div().flex().flex_1().min_w_0().items_center().h(px(32.0)).px(px(8.0)).rounded(px(theme::round(8.0))).bg(glass(p.field)).overflow_hidden().child(talis_shared::controls::field(&state))
    }

    /// Every drawing at hand, to choose with a click.
    fn icon_picker(&mut self, owner: &str, current: &str, p: &Palette, cx: &mut Context<Self>) -> Div {
        let current = icon_by_name(current);
        ICONS.iter().enumerate().fold(div().flex().flex_1().min_w_0().flex_wrap().gap(px(2.0)), |grid, (i, &name)| {
            let chosen = icon_by_name(name) as u32 == current as u32;
            let id = owner.to_owned();
            grid.child(
                icon_button((SharedString::from(format!("icon-{owner}")), i), icon_by_name(name), name, true, p)
                    .when(chosen, |b| b.bg(glass(p.selected)))
                    .cursor_pointer()
                    .on_click(cx.listener(move |this, _, window, cx| this.apply_field(&id, Field::Icon, name.to_owned(), window, cx))),
            )
        })
    }

    fn apply_field(&mut self, id: &str, field: Field, text: String, window: &mut Window, cx: &mut Context<Self>) {
        // Submenu fields carry the "g:" prefix so they do not clash with those of commands.
        if let Some(group_id) = id.strip_prefix("g:") {
            self.edit_config(window, cx, |c| {
                let Some(group) = c.groups.iter_mut().find(|g| g.id == group_id) else { return };
                match field {
                    Field::Name => group.name = text,
                    Field::Icon => group.icon = text.trim().to_owned(),
                    _ => {}
                }
            });
            return;
        }
        self.edit_config(window, cx, |c| {
            let Some(command) = c.commands.iter_mut().find(|x| x.id == id) else { return };
            match field {
                Field::Name => command.name = text,
                Field::Icon => command.icon = text.trim().to_owned(),
                Field::Run => command.run = text,
                Field::Args => command.args = config::split_args(&text),
                Field::Extensions => {
                    command.extensions = text.split(',').map(|e| e.trim().trim_start_matches('.').to_lowercase()).filter(|e| !e.is_empty()).collect();
                }
            }
        });
    }

    /// Creates a command and adds it to this list, open for editing.
    fn add_command(&mut self, window: &mut Window, cx: &mut Context<Self>, list: List, template: config::Command) {
        let index = list_ref(&self.app.config, list).len();
        let key = list_key(list);
        let mut command = template;
        self.edit_config(window, cx, |c| {
            if command.id.is_empty() || c.command(&command.id).is_some() {
                let base = if command.id.is_empty() { "cmd".to_owned() } else { command.id.clone() };
                command.id = (1..).map(|n| format!("{base}{n}")).find(|id| c.command(id).is_none()).unwrap_or_default();
            }
            if let Some(items) = list_mut(c, list) {
                items.push(format!("cmd:{}", command.id));
            }
            c.commands.push(command.clone());
        });
        self.settings.open_row = Some(format!("{key}-{index}"));
    }

    fn delete_command(&mut self, id: &str, window: &mut Window, cx: &mut Context<Self>) {
        let entry = format!("cmd:{id}");
        self.edit_config(window, cx, |c| {
            c.commands.retain(|x| x.id != id);
            c.menu.items.retain(|e| *e != entry);
            c.menu.more.retain(|e| *e != entry);
            c.menu.background.retain(|e| *e != entry);
            c.toolbar.buttons.retain(|e| *e != entry);
            c.command_shortcuts.remove(id);
            c.menu.destructive.retain(|e| *e != entry);
            for group in &mut c.groups {
                group.items.retain(|e| *e != entry);
            }
        });
        self.settings.inputs.retain(|(command, _), _| command != id);
        self.settings.open_row = None;
    }

    fn command_editor(&mut self, command: &config::Command, window: &mut Window, p: &Palette, cx: &mut Context<Self>) -> Div {
        let id = command.id.clone();
        let field_row = |label: &'static str, input: Div| div().flex().items_center().gap(px(10.0)).child(div().w(px(110.0)).flex_none().text_size(px(12.5)).text_color(rgb(p.dim)).child(label)).child(input);
        let name = self.input_box(&id, Field::Name, command.name.clone(), tr("Name shown in the menu", "Nombre que se ve en el menú"), window, cx, p);
        let icon = self.icon_picker(&id, &command.icon, p, cx);
        let run = self.input_box(&id, Field::Run, command.run.clone(), tr("Program, e.g. code.cmd or C:\\path\\program.exe", "Programa, p. ej. code.cmd o C:\\ruta\\programa.exe"), window, cx, p);
        let args = self.input_box(&id, Field::Args, config::join_args(&command.args), tr("Arguments, e.g. {paths}", "Argumentos, p. ej. {paths}"), window, cx, p);
        let extensions = self.input_box(&id, Field::Extensions, command.extensions.join(", "), tr("Only these extensions (empty: all), e.g. rs, toml", "Solo estas extensiones (vacío: todas), p. ej. rs, toml"), window, cx, p);
        let target_id = id.clone();
        let applies = self.segmented_on(window, "applies", &[tr("All", "Todo"), tr("Files", "Archivos"), tr("Folders", "Carpetas")], command.applies_to as usize, p.field, p, cx, move |this, i, window, cx| {
            let id = target_id.clone();
            this.edit_config(window, cx, move |c| {
                if let Some(command) = c.commands.iter_mut().find(|x| x.id == id) {
                    command.applies_to = [config::Target::Any, config::Target::File, config::Target::Folder][i];
                }
            });
        });
        let window_id = id.clone();
        let show = self.toggle(window, ("window", 0usize), command.show_window, tr("Show the program window", "Mostrar la ventana del programa"), p, cx, move |this, window, cx| {
            let id = window_id.clone();
            this.edit_config(window, cx, move |c| {
                if let Some(command) = c.commands.iter_mut().find(|x| x.id == id) {
                    command.show_window = !command.show_window;
                }
            });
        });
        let shortcut = c_shortcut_text(&self.app.config, &id);
        let target = Target::Command(id.clone());
        let (clear, delete_id) = (target.clone(), id.clone());
        div()
            .flex()
            .flex_col()
            .gap(px(8.0))
            .p(px(12.0))
            .ml(px(26.0))
            .rounded(px(theme::round(8.0)))
            .bg(glass(p.surface))
            .child(field_row(tr("Name", "Nombre"), name))
            .child(field_row(tr("Icon", "Icono"), icon))
            .child(field_row(tr("Program", "Programa"), run))
            .child(field_row(tr("Arguments", "Argumentos"), args))
            .child(field_row(tr("Offered on", "Se ofrece en"), applies))
            .child(field_row(tr("Extensions", "Extensiones"), extensions))
            .child(field_row(tr("Window", "Ventana"), div().flex().items_center().gap(px(8.0)).child(show).child(div().text_size(px(12.0)).text_color(rgb(p.dim)).child(tr("Show the program window (otherwise a console is never seen)", "Mostrar la ventana del programa (una consola, si no, no llega a verse)")))))
            .child(field_row(
                tr("Shortcut", "Atajo"),
                div()
                    .flex()
                    .items_center()
                    .gap(px(8.0))
                    .child(self.shortcut_button(("shortcut-cmd", 0usize), target, shortcut.clone(), p, cx).bg(glass(p.field)))
                    .child(icon_button(("shortcut-cmd-x", 0usize), Lucide::X, tr("Remove the shortcut", "Quitar el atajo"), !shortcut.is_empty(), p).size(px(26.0)).cursor_pointer().on_click(cx.listener(move |this, _, window, cx| this.set_shortcut(window, cx, &clear, None)))),
            ))
            .child(
                div().flex().justify_end().child(
                    self.small_button_colored(("cmd-delete", 0usize), tr("Delete this command", "Eliminar este comando"), Some(Lucide::Trash2), p.danger, p)
                        .text_color(rgb(p.danger))
                        .cursor_pointer()
                        .on_click(cx.listener(move |this, _, window, cx| this.delete_command(&delete_id, window, cx))),
                ),
            )
    }

    fn footer(&mut self, p: &Palette, cx: &mut Context<Self>) -> Div {
        let confirm = self.settings.confirm_reset;
        div()
            .flex()
            .items_center()
            .flex_wrap()
            .gap(px(8.0))
            .child(div().text_size(px(12.0)).text_color(rgb(p.dim)).child(format!("Talis Files {}", crate::VERSION)))
            .child(self.small_button("cfg-open", tr("Open config.toml", "Abrir config.toml"), Some(Lucide::FileText), p).cursor_pointer().on_click(cx.listener(|this, _, window, cx| {
                let file = config::file();
                // The file may not exist yet (it is only created on a change): the current one is written.
                if !file.exists() {
                    let config = this.app.config.clone();
                    this.app.set_config(config);
                }
                if let Err(e) = opener::open(&file) {
                    this.app.dialog = Some(Dialog::Message(trf!("Could not open {}: {e}", "No se pudo abrir {}: {e}", file.display())));
                }
                let _ = window;
                cx.notify();
            })))
            .child(
                self.small_button_colored("cfg-reset", if confirm { tr("Sure? Click again to discard your changes", "¿Seguro? Pulsa otra vez para borrar tus cambios") } else { tr("Reset all settings", "Restablecer toda la configuración") }, Some(Lucide::RotateCcw), if confirm { p.on_accent } else { p.danger }, p)
                    .when(confirm, |d| d.bg(rgb(p.danger_fill)).text_color(rgb(p.on_accent)))
                    .cursor_pointer()
                    .on_click(cx.listener(|this, _, window, cx| {
                        if this.settings.confirm_reset {
                            this.settings = State::default();
                            this.edit_config(window, cx, |c| *c = Config::default());
                        } else {
                            this.settings.confirm_reset = true;
                            cx.notify();
                        }
                    })),
            )
            .child(self.small_button("report-problem", tr("Report a problem", "Informar de un problema"), Some(Lucide::Bug), p).cursor_pointer().on_click(cx.listener(|this, _, window, cx| {
                let size = window.viewport_size();
                let extra = [
                    ("Window", format!("{} x {} px, scale {:.2}", f32::from(size.width), f32::from(size.height), window.scale_factor())),
                    ("Theme", if this.dark { "dark" } else { "light" }.to_owned()),
                    ("Language", if talis_shared::i18n::spanish() { "Spanish" } else { "English" }.to_owned()),
                ];
                let text = talis_shared::log::report("Talis Files", crate::VERSION, system::installed(), &extra);
                this.app.dialog = Some(Dialog::Report(text));
                cx.notify();
            })))
            .child(div().text_size(px(12.0)).text_color(rgb(p.dim)).child(trf!("File: {}", "Archivo: {}", config::file().display())))
    }
}

/// The command shortcut, as text, or empty.
fn c_shortcut_text(config: &Config, id: &str) -> String {
    config.command_shortcuts_of(id).first().map(config::Shortcut::label).unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::{Config, DragNew, List, add_row, move_row};

    #[test]
    fn entries_move_between_the_two_item_menus() {
        let mut c = Config::default();
        let at = |list: &[String], id: &str| list.iter().position(|e| e == id);
        let from = at(&c.menu.more, "verify_hash").unwrap();
        move_row(&mut c, (List::More, from), List::Menu, 0);
        assert_eq!((at(&c.menu.items, "verify_hash"), at(&c.menu.more, "verify_hash")), (Some(0), None));
        // "windows" stays where it is: in each menu it is something else.
        let from = at(&c.menu.more, "windows").unwrap();
        move_row(&mut c, (List::More, from), List::Menu, 0);
        assert_eq!(at(&c.menu.more, "windows"), Some(from));
        // Never twice in a menu.
        add_row(&mut c, &DragNew { id: "copy".into(), only: None }, List::Menu, 0);
        assert_eq!(c.menu.items.iter().filter(|e| *e == "copy").count(), 1);
        add_row(&mut c, &DragNew { id: "paste".into(), only: None }, List::More, usize::MAX);
        assert_eq!(c.menu.more.last().unwrap(), "paste");
    }

    #[test]
    fn every_offered_icon_exists() {
        for name in super::ICONS {
            assert!(super::Lucide::try_from(name).is_ok(), "{name}");
        }
    }
}

/// What the section of the system is called: where the program is installed and how it starts.
fn system_name() -> &'static str {
    if cfg!(windows) { "Windows" } else { tr("System", "Sistema") }
}
