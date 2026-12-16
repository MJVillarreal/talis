//! La pantalla de Configuración: edita `config.toml` sin tocar el archivo. Cada cambio se guarda y
//! se aplica al momento.

use std::collections::HashMap;

use super::*;
use crate::config::{self, Config};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum List {
    Menu,
    Background,
    Toolbar,
    /// Las entradas de un desplegable propio (por su posición en `groups`).
    Group(usize),
}

/// A qué acción pertenece un atajo.
#[derive(Clone, PartialEq, Eq, Debug)]
pub(super) enum Target {
    Builtin(String),
    Command(String),
}

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
enum Field {
    Name,
    Icon,
    Run,
    Args,
    Extensions,
}

/// Una entrada de una lista que se arrastra para cambiarla de sitio.
#[derive(Clone)]
struct DragRow {
    list: List,
    from: usize,
}

#[derive(Default)]
pub(super) struct State {
    /// Lista a la que se está añadiendo (el panel de "Añadir" abierto).
    adding: Option<List>,
    /// Atajo que se está grabando: la próxima tecla lo fija.
    pub(super) recording: Option<Target>,
    /// La fila de una lista (comando o desplegable) que se está editando a la vista.
    open_row: Option<String>,
    /// Campos de texto de los comandos, creados al abrirlos.
    inputs: HashMap<(String, Field), Entity<InputState>>,
    subscriptions: Vec<Subscription>,
    confirm_reset: bool,
    /// Lo leído del registro; se consulta al abrir Configuración.
    windows: Option<system::Options>,
}

/// "ctrl+shift+k" a partir de lo que se pulsó.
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

fn list_mut(config: &mut Config, list: List) -> Option<&mut Vec<String>> {
    Some(match list {
        List::Menu => &mut config.menu.items,
        List::Background => &mut config.menu.background,
        List::Toolbar => &mut config.toolbar.buttons,
        List::Group(i) => &mut config.groups.get_mut(i)?.items,
    })
}

fn list_ref(config: &Config, list: List) -> Vec<String> {
    match list {
        List::Menu => config.menu.items.clone(),
        List::Background => config.menu.background.clone(),
        List::Toolbar => config.toolbar.buttons.clone(),
        List::Group(i) => config.groups.get(i).map(|g| g.items.clone()).unwrap_or_default(),
    }
}

fn list_key(list: List) -> String {
    match list {
        List::Menu => "lm".to_owned(),
        List::Background => "lb".to_owned(),
        List::Toolbar => "lt".to_owned(),
        List::Group(i) => format!("lg{i}"),
    }
}

/// Acciones de serie que tiene sentido poner en cada lista.
fn allowed(list: List) -> &'static [&'static str] {
    match list {
        List::Menu | List::Group(_) => &["open", "open_in_tab", "open_with", "pin", "unpin", "cut", "copy", "paste", "compress", "extract", "copy_path", "rename", "delete", "properties"],
        List::Background => &["new_folder", "paste", "undo", "select_all", "reload", "pin_here", "folder_properties"],
        List::Toolbar => &[
            "cut", "copy", "paste", "rename", "delete", "compress", "extract", "open", "properties", "copy_path", "undo", "back", "forward", "up", "reload", "new_tab",
            "toggle_hidden", "toggle_view", "settings", "deep_search", "search_everywhere", "split_view",
        ],
    }
}

/// Acciones con atajo que se muestran en la tabla.
const SHORTCUT_ROWS: [&str; 23] = [
    "open", "properties", "cut", "copy", "paste", "rename", "delete", "new_folder", "undo", "select_all", "reload", "back", "forward", "up", "edit_address", "new_tab",
    "close_tab", "toggle_hidden", "copy_path", "deep_search", "search_everywhere", "split_view", "settings",
];

/// Opciones de "Añadir…" que crean algo en vez de añadir una entrada existente.
const NEW_COMMAND: &str = "new:command";
const NEW_GROUP: &str = "new:group";
const PRESET_TERMINAL: &str = "preset:terminal";
const PRESET_CODE: &str = "preset:vscode";

/// Icono y nombre de una entrada de lista.
fn entry_info(config: &Config, id: &str) -> (Lucide, String) {
    match id {
        config::SEPARATOR => (Lucide::Minus, "Separador".to_owned()),
        config::WINDOWS => (Lucide::Ellipsis, "Más opciones (órdenes de Windows)".to_owned()),
        config::NEW => (Lucide::FilePlus, "Nuevo ▸ (documento, acceso directo…)".to_owned()),
        NEW_COMMAND => (Lucide::SquareTerminal, "Nuevo comando…".to_owned()),
        NEW_GROUP => (Lucide::FolderPlus, "Nuevo desplegable…".to_owned()),
        PRESET_TERMINAL => (Lucide::Terminal, "Ejemplo: abrir terminal aquí".to_owned()),
        PRESET_CODE => (Lucide::Code, "Ejemplo: abrir en VS Code".to_owned()),
        other => {
            if let Some(command) = other.strip_prefix("cmd:") {
                match config.command(command) {
                    Some(c) => (icon_by_name(&c.icon), c.name.clone()),
                    None => (Lucide::CircleAlert, format!("Comando «{command}» (ya no existe)")),
                }
            } else if let Some(group) = other.strip_prefix("group:") {
                match config.group(group) {
                    Some(g) => (icon_by_name(&g.icon), format!("{} ▸ desplegable", g.name)),
                    None => (Lucide::CircleAlert, format!("Desplegable «{group}» (ya no existe)")),
                }
            } else {
                builtin_meta(other).map_or((Lucide::Circle, other.to_owned()), |(i, l)| (i, l.to_owned()))
            }
        }
    }
}

impl Explorer {
    /// Cambia la configuración, la guarda y la aplica al momento.
    fn edit_config(&mut self, window: &mut Window, cx: &mut Context<Self>, change: impl FnOnce(&mut Config)) {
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

    // ---- piezas ----

    fn card(&self, title: &str, hint: &str, p: &Palette) -> Div {
        div()
            .flex()
            .flex_col()
            .gap(px(12.0))
            .p(px(16.0))
            .rounded(px(12.0))
            .bg(rgb(p.field))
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

    fn segmented(
        &self,
        id: &'static str,
        labels: &[&'static str],
        active: usize,
        p: &Palette,
        cx: &mut Context<Self>,
        on: impl Fn(&mut Self, usize, &mut Window, &mut Context<Self>) + Clone + 'static,
    ) -> Div {
        self.segmented_on(id, labels, active, p.surface, p, cx, on)
    }

    #[allow(clippy::too_many_arguments)]
    fn segmented_on(
        &self,
        id: &'static str,
        labels: &[&'static str],
        active: usize,
        background: u32,
        p: &Palette,
        cx: &mut Context<Self>,
        on: impl Fn(&mut Self, usize, &mut Window, &mut Context<Self>) + Clone + 'static,
    ) -> Div {
        let mut row = div().flex().flex_none().gap(px(2.0)).p(px(2.0)).rounded(px(8.0)).bg(rgb(background));
        for (i, label) in labels.iter().enumerate() {
            let on = on.clone();
            row = row.child(
                div()
                    .id((id, i))
                    .role(Role::Button)
                    .aria_label(*label)
                    .flex()
                    .items_center()
                    .px(px(12.0))
                    .h(px(26.0))
                    .rounded(px(6.0))
                    .text_size(px(12.5))
                    .font_weight(FontWeight::MEDIUM)
                    .map(|d| match i == active {
                        true => d.bg(rgb(p.accent)).text_color(rgb(p.on_accent)),
                        false => d.text_color(rgb(p.dim)).hover(|s| s.bg(rgb(p.hover))),
                    })
                    .child(*label)
                    .on_click(cx.listener(move |this, _, window, cx| on(this, i, window, cx))),
            );
        }
        row
    }

    fn toggle(&self, id: impl Into<gpui::ElementId>, on: bool, name: &str, p: &Palette, cx: &mut Context<Self>, change: impl Fn(&mut Self, &mut Window, &mut Context<Self>) + 'static) -> Stateful<Div> {
        div()
            .id(id)
            .role(Role::Button)
            .aria_label(format!("{name}: {}", if on { "sí" } else { "no" }))
            .flex()
            .flex_none()
            .items_center()
            .w(px(40.0))
            .h(px(22.0))
            .p(px(2.0))
            .rounded(px(11.0))
            .bg(rgb(if on { p.accent } else { p.track }))
            .when(on, |d| d.justify_end())
            .child(div().size(px(18.0)).rounded(px(9.0)).bg(rgb(p.on_accent)))
            .on_click(cx.listener(move |this, _, window, cx| change(this, window, cx)))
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
            icon_button((id, usize::from(sign == "+")), icon, if sign == "+" { "Más" } else { "Menos" }, true, p)
                .w(px(30.0))
                .on_click(cx.listener(move |this, _, window, cx| handler(this, window, cx)))
        };
        div()
            .flex()
            .flex_none()
            .items_center()
            .gap(px(4.0))
            .p(px(2.0))
            .rounded(px(8.0))
            .bg(rgb(p.surface))
            .child(step("-", Lucide::Minus, Box::new(less), cx))
            .child(div().min_w(px(64.0)).text_center().text_size(px(13.0)).child(text))
            .child(step("+", Lucide::Plus, Box::new(more), cx))
    }

    fn small_button(&self, id: impl Into<gpui::ElementId>, label: &str, icon: Option<Lucide>, p: &Palette) -> Stateful<Div> {
        self.small_button_colored(id, label, icon, p.accent_text, p)
    }

    /// Botón con texto; `icon_color` es el del icono (rojo en los que borran).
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
            .rounded(px(8.0))
            .bg(rgb(p.surface))
            .hover(|s| s.bg(rgb(p.hover)))
            .text_size(px(12.5))
            .font_weight(FontWeight::MEDIUM)
            .when_some(icon, |d, i| d.child(lucide(i, 14.0).text_color(rgb(icon_color))))
            .child(label.to_owned())
    }

    // ---- secciones ----

    pub(super) fn settings_view(&mut self, window: &mut Window, p: &Palette, cx: &mut Context<Self>) -> Div {
        let c = self.app.config.clone();
        let title = div().flex().items_center().gap(px(10.0)).pt(px(6.0)).child(lucide(Lucide::Settings, 20.0)).child(div().font_weight(FontWeight::SEMIBOLD).text_size(px(20.0)).child("Configuración"));
        let general = self.general_section(&c, p, cx);
        let windows = self.windows_section(p, cx);
        let menus = self.menu_section(&c, window, p, cx);
        let toolbar = self.toolbar_section(&c, window, p, cx);
        let shortcuts = self.shortcuts_section(&c, p, cx);
        let footer = self.footer(p, cx);
        let column = || div().flex().flex_col().gap(px(14.0)).flex_1().min_w_0();
        // Con mucho ancho, dos columnas: lo general y la barra a un lado, y los menús y atajos al otro.
        let wide = f32::from(window.viewport_size().width) >= 1400.0;
        let content = if wide {
            div()
                .flex()
                .flex_col()
                .gap(px(14.0))
                .w_full()
                .max_w(px(1760.0))
                .pb(px(40.0))
                .child(title)
                .child(div().flex().items_start().gap(px(14.0)).child(column().child(general).children(windows).child(toolbar).child(shortcuts)).child(column().child(menus)))
                .child(footer)
        } else {
            div()
                .flex()
                .flex_col()
                .gap(px(14.0))
                .w_full()
                .max_w(px(900.0))
                .pb(px(40.0))
                .child(title)
                .child(general)
                .children(windows)
                .child(menus)
                .child(toolbar)
                .child(shortcuts)
                .child(footer)
        };
        div().flex().flex_1().min_h_0().px(px(12.0)).pt(px(8.0)).child(div().id("configuracion").size_full().overflow_y_scroll().child(content))
    }

    /// Lo mismo que se elige al instalar. Solo en la copia instalada.
    fn windows_section(&mut self, p: &Palette, cx: &mut Context<Self>) -> Option<Div> {
        if !system::installed() {
            return None;
        }
        let now = *self.settings.windows.get_or_insert_with(system::options);
        let default = self.toggle("predeterminado", now.default_explorer, "Explorador predeterminado", p, cx, move |this, _, cx| {
            this.set_windows(cx, system::Options { default_explorer: !now.default_explorer, ..now }, move || system::set_default_explorer(!now.default_explorer));
        });
        let launcher = self.toggle("lanzador", now.launcher, system::LAUNCHER_NAME, p, cx, move |this, _, cx| {
            this.set_windows(cx, system::Options { launcher: !now.launcher, ..now }, move || system::set_launcher(!now.launcher));
        });
        Some(
            self.card("Windows", "", p)
                .child(self.setting_row("Explorador predeterminado", "Las carpetas y Win+E abren Talis Files.", default, p))
                .child(self.setting_row(system::LAUNCHER_NAME, "Win+Alt+Espacio para abrir programas y archivos. Arranca con Windows.", launcher, p)),
        )
    }

    fn set_windows(&mut self, cx: &mut Context<Self>, shown: system::Options, change: impl FnOnce() -> std::io::Result<()> + Send + 'static) {
        self.settings.windows = Some(shown);
        let work = cx.background_executor().spawn(async move { change() });
        cx.spawn(async move |this, cx| {
            if let Err(e) = work.await {
                let _ = this.update(cx, |this, cx| {
                    // Se vuelve a leer lo que haya quedado.
                    this.settings.windows = None;
                    this.app.dialog = Some(Dialog::Message(format!("No se pudo cambiar: {e}")));
                    cx.notify();
                });
            }
        })
        .detach();
        cx.notify();
    }

    fn general_section(&mut self, c: &Config, p: &Palette, cx: &mut Context<Self>) -> Div {
        let g = &c.general;
        let theme = self.segmented("tema", &["Automático", "Oscuro", "Claro"], g.theme as usize, p, cx, |this, i, window, cx| {
            this.edit_config(window, cx, |c| c.general.theme = [config::Theme::Auto, config::Theme::Dark, config::Theme::Light][i]);
        });
        let animations = self.segmented("animaciones", &["Automático", "Sí", "No"], g.animations as usize, p, cx, |this, i, window, cx| {
            this.edit_config(window, cx, |c| c.general.animations = [config::Animations::Auto, config::Animations::On, config::Animations::Off][i]);
        });
        let view = self.segmented("vista-inicial", &["Detalles", "Iconos"], g.default_view as usize, p, cx, |this, i, window, cx| {
            this.edit_config(window, cx, |c| c.general.default_view = [config::View::List, config::View::Grid][i]);
        });
        let hidden = self.toggle("ocultos-inicial", g.show_hidden, "Ver archivos ocultos", p, cx, |this, window, cx| {
            this.edit_config(window, cx, |c| c.general.show_hidden = !c.general.show_hidden);
        });
        let size = self.stepper(
            "tam-iconos",
            format!("{} px", g.icon_size as u32),
            p,
            cx,
            |this, window, cx| this.edit_config(window, cx, |c| c.general.icon_size = (c.general.icon_size - 8.0).clamp(48.0, 192.0)),
            |this, window, cx| this.edit_config(window, cx, |c| c.general.icon_size = (c.general.icon_size + 8.0).clamp(48.0, 192.0)),
        );
        let click = self.stepper(
            "doble-clic",
            format!("{} ms", g.double_click_ms),
            p,
            cx,
            |this, window, cx| this.edit_config(window, cx, |c| c.general.double_click_ms = c.general.double_click_ms.saturating_sub(50).clamp(150, 2000)),
            |this, window, cx| this.edit_config(window, cx, |c| c.general.double_click_ms = (c.general.double_click_ms + 50).clamp(150, 2000)),
        );
        let index = self.toggle("indice-busqueda", g.search_index, "Índice de búsqueda", p, cx, |this, window, cx| {
            this.edit_config(window, cx, |c| c.general.search_index = !c.general.search_index);
        });
        self.card("General", "Cambia al instante. La vista, los archivos ocultos y el tamaño de iconos valen como punto de partida: después el programa recuerda lo último que usaste.", p)
            .child(self.setting_row("Tema", "Automático sigue al de Windows.", theme, p))
            .child(self.setting_row("Animaciones", "Automático sigue el ajuste «Mostrar animaciones» de Windows.", animations, p))
            .child(self.setting_row("Vista inicial", "", view, p))
            .child(self.setting_row("Ver archivos ocultos", "", hidden, p))
            .child(self.setting_row("Tamaño de los iconos", "En la vista de iconos.", size, p))
            .child(self.setting_row("Doble clic", "Tiempo máximo entre los dos clics.", click, p))
            .child(self.setting_row(
                "Índice de búsqueda",
                "Recorre los discos fijos en segundo plano (unos 75 MB por millón y medio de archivos) para buscar al instante en todo el equipo, con el selector «Equipo» de la caja de búsqueda o Ctrl+Mayús+F. Se actualiza cada 15 minutos.",
                index,
                p,
            ))
    }

    fn menu_section(&mut self, c: &Config, window: &mut Window, p: &Palette, cx: &mut Context<Self>) -> Div {
        self.card("Menú contextual", "Arrastra las filas para reordenarlas. «Añadir…» también crea comandos propios y desplegables; púlsalos en la lista para editarlos. «Más opciones» reúne las órdenes de Windows (7-Zip, Git, Enviar a…). El triángulo de una fila la pinta en rojo (acción destructiva); vale también para la barra.", p)
            .child(div().text_size(px(12.5)).font_weight(FontWeight::MEDIUM).text_color(rgb(p.dim)).child("Al hacer clic derecho en un archivo o carpeta"))
            .child(self.list_editor(List::Menu, c, window, p, cx))
            .child(div().pt(px(6.0)).text_size(px(12.5)).font_weight(FontWeight::MEDIUM).text_color(rgb(p.dim)).child("Al hacer clic derecho en el hueco de la lista"))
            .child(self.list_editor(List::Background, c, window, p, cx))
    }

    /// Crea un desplegable y lo añade a esta lista, abierto para editarlo.
    fn add_group(&mut self, window: &mut Window, cx: &mut Context<Self>, list: List) {
        let index = list_ref(&self.app.config, list).len();
        let key = list_key(list);
        self.edit_config(window, cx, |c| {
            let id = (1..).map(|n| format!("grupo{n}")).find(|id| c.group(id).is_none()).unwrap_or_default();
            if let Some(items) = list_mut(c, list) {
                items.push(format!("group:{id}"));
            }
            c.groups.push(config::Group { id, name: "Nuevo desplegable".into(), ..config::Group::default() });
        });
        self.settings.open_row = Some(format!("{key}-{index}"));
    }

    fn delete_group(&mut self, id: &str, window: &mut Window, cx: &mut Context<Self>) {
        let entry = format!("group:{id}");
        self.edit_config(window, cx, |c| {
            c.groups.retain(|g| g.id != id);
            c.menu.items.retain(|e| *e != entry);
            c.menu.background.retain(|e| *e != entry);
            c.menu.destructive.retain(|e| *e != entry);
            for group in &mut c.groups {
                group.items.retain(|e| *e != entry);
            }
        });
        self.settings.inputs.retain(|(owner, _), _| *owner != format!("g:{id}"));
        self.settings.open_row = None;
    }

    /// Editor de un desplegable: nombre, icono y sus propias entradas (que pueden ser otros desplegables).
    fn group_editor(&mut self, index: usize, c: &Config, window: &mut Window, p: &Palette, cx: &mut Context<Self>) -> Div {
        let Some(group) = c.groups.get(index) else { return div() };
        let owner = format!("g:{}", group.id);
        let field_row = |label: &'static str, input: Div| div().flex().items_center().gap(px(10.0)).child(div().w(px(110.0)).flex_none().text_size(px(12.5)).text_color(rgb(p.dim)).child(label)).child(input);
        let name = self.input_box(&owner, Field::Name, group.name.clone(), "Nombre que se ve en el menú", window, cx, p);
        let icon = self.input_box(&owner, Field::Icon, group.icon.clone(), "Nombre de icono de Lucide, p. ej. git-branch", window, cx, p);
        let delete_id = group.id.clone();
        div()
            .flex()
            .flex_col()
            .gap(px(8.0))
            .p(px(12.0))
            .ml(px(26.0))
            .rounded(px(8.0))
            .bg(rgb(p.surface))
            .child(field_row("Nombre", name))
            .child(field_row("Icono", icon))
            .child(div().text_size(px(12.5)).font_weight(FontWeight::MEDIUM).text_color(rgb(p.dim)).child("Entradas del desplegable"))
            .child(self.list_editor(List::Group(index), c, window, p, cx))
            .child(
                div().flex().justify_end().child(
                    self.small_button_colored(format!("grupo-borrar-{index}"), "Eliminar este desplegable", Some(Lucide::Trash2), p.danger, p)
                        .text_color(rgb(p.danger))
                        .on_click(cx.listener(move |this, _, window, cx| this.delete_group(&delete_id, window, cx))),
                ),
            )
    }

    fn toolbar_section(&mut self, c: &Config, window: &mut Window, p: &Palette, cx: &mut Context<Self>) -> Div {
        let new_folder = self.toggle("tb-nueva", c.toolbar.new_folder, "Botón Nueva carpeta", p, cx, |this, window, cx| {
            this.edit_config(window, cx, |c| c.toolbar.new_folder = !c.toolbar.new_folder);
        });
        let hidden = self.toggle("tb-ocultos", c.toolbar.hidden_toggle, "Botón de archivos ocultos", p, cx, |this, window, cx| {
            this.edit_config(window, cx, |c| c.toolbar.hidden_toggle = !c.toolbar.hidden_toggle);
        });
        let views = self.toggle("tb-vista", c.toolbar.view_switch, "Selector de vista", p, cx, |this, window, cx| {
            this.edit_config(window, cx, |c| c.toolbar.view_switch = !c.toolbar.view_switch);
        });
        self.card("Barra de herramientas", "Los botones de acción (abajo, al seleccionar algo), en su orden. «Añadir…» también crea comandos propios; púlsalos en la lista para editarlos.", p)
            .child(self.setting_row("Botón «Nueva carpeta»", "", new_folder, p))
            .child(self.setting_row("Botón de archivos ocultos", "", hidden, p))
            .child(self.setting_row("Selector de vista (iconos o detalles)", "", views, p))
            .child(div().pt(px(6.0)).text_size(px(12.5)).font_weight(FontWeight::MEDIUM).text_color(rgb(p.dim)).child("Botones de acción"))
            .child(self.list_editor(List::Toolbar, c, window, p, cx))
    }

    /// Lista de entradas que se reordenan arrastrando, con quitar y añadir. Un comando o un desplegable
    /// se edita ahí mismo, al pulsar su nombre.
    fn list_editor(&mut self, list: List, c: &Config, window: &mut Window, p: &Palette, cx: &mut Context<Self>) -> Div {
        let key = list_key(list);
        let entries = list_ref(c, list);
        let accent = p.accent_text;
        let mut rows = div().flex().flex_col().gap(px(2.0));
        for (i, id) in entries.iter().enumerate() {
            let (icon, label) = entry_info(c, id);
            let separator = id == config::SEPARATOR;
            let destructive = c.is_destructive(id);
            // Solo tiene sentido en acciones y comandos: un separador, un desplegable o las órdenes de Windows no.
            let can_flag = !separator && id != config::WINDOWS && id != config::NEW && !id.starts_with("group:");
            let (tone_icon, tone_text) = (if destructive { p.danger } else { p.accent_text }, if separator { p.dim } else if destructive { p.danger } else { p.text });
            let flag_id = id.clone();
            let ghost = label.clone();
            let row_key = format!("{key}-{i}");
            let editable = id.starts_with("cmd:") || id.starts_with("group:");
            let open = editable && self.settings.open_row.as_deref() == Some(row_key.as_str());
            // El editor se monta antes de pintar la fila: necesita crear sus campos de texto.
            let expanded = if !open {
                None
            } else if let Some(command) = id.strip_prefix("cmd:").and_then(|cid| c.command(cid)).cloned() {
                Some(self.command_editor(&command, window, p, cx))
            } else {
                id.strip_prefix("group:").and_then(|gid| c.groups.iter().position(|g| g.id == gid)).map(|index| self.group_editor(index, c, window, p, cx))
            };
            let toggle_key = row_key.clone();
            let name = div()
                .id(format!("{row_key}-nombre"))
                .flex()
                .items_center()
                .gap(px(10.0))
                .flex_1()
                .min_w_0()
                .h_full()
                .child(lucide(icon, 15.0).text_color(rgb(tone_icon)))
                .child(div().min_w_0().truncate().text_color(rgb(tone_text)).child(label))
                .when(editable, |d| {
                    d.child(lucide(if open { Lucide::ChevronUp } else { Lucide::ChevronDown }, 14.0).text_color(rgb(p.dim))).on_click(cx.listener(move |this, _, _, cx| {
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
                .rounded(px(8.0))
                .bg(rgb(p.surface))
                .on_drag(DragRow { list, from: i }, move |_, at, _, cx| cx.new(|_| Ghost { what: ghost.clone(), at, plain: true }))
                .drag_over::<DragRow>(move |s, _, _, _| s.border_t_2().border_color(rgb(accent)))
                .on_drop(cx.listener(move |this, d: &DragRow, window, cx| {
                    if d.list == list && d.from != i {
                        let from = d.from;
                        this.edit_config(window, cx, move |c| {
                            let Some(items) = list_mut(c, list) else { return };
                            if from < items.len() && i < items.len() {
                                let item = items.remove(from);
                                items.insert(i, item);
                            }
                        });
                    }
                }))
                .child(lucide(Lucide::GripVertical, 15.0).text_color(rgb(p.dim)))
                .child(name)
                .when(can_flag, |d| {
                    d.child(
                        icon_button(
                            format!("{key}-d-{i}"),
                            Lucide::TriangleAlert,
                            if destructive { "Quitar el estilo destructivo (rojo)" } else { "Marcar como destructivo (rojo)" },
                            true,
                            p,
                        )
                        .size(px(26.0))
                        .text_color(rgb(if destructive { p.danger } else { p.dim }))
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
                .child(icon_button(format!("{key}-x-{i}"), Lucide::X, "Quitar", true, p).size(px(26.0)).on_click(cx.listener(move |this, _, window, cx| {
                    this.edit_config(window, cx, move |c| {
                        if let Some(items) = list_mut(c, list).filter(|items| i < items.len()) {
                            items.remove(i);
                        }
                    });
                })));
            rows = rows.child(div().flex().flex_col().gap(px(4.0)).child(row).when_some(expanded, |d, editor| d.child(editor)));
        }
        let adding = self.settings.adding == Some(list);
        let add_button = self.small_button(format!("{key}-abrir"), if adding { "Cerrar" } else { "Añadir…" }, Some(if adding { Lucide::X } else { Lucide::Plus }), p).on_click(cx.listener(move |this, _, _, cx| {
            this.settings.adding = if this.settings.adding == Some(list) { None } else { Some(list) };
            cx.notify();
        }));
        let mut editor = div().flex().flex_col().gap(px(8.0)).child(rows);
        if adding {
            // Primero lo que crea algo, luego lo que ya existe.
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
            if list == List::Menu && !entries.iter().any(|e| e == config::WINDOWS) {
                options.push(config::WINDOWS.to_owned());
            }
            if list == List::Background && !entries.iter().any(|e| e == config::NEW) {
                options.push(config::NEW.to_owned());
            }
            options.extend(allowed(list).iter().filter(|b| !entries.iter().any(|e| e == *b)).map(|b| (*b).to_owned()));
            options.extend(c.commands.iter().map(|command| format!("cmd:{}", command.id)).filter(|id| !entries.contains(id)));
            // Los desplegables también se pueden anidar (no uno dentro de sí mismo).
            if list != List::Toolbar {
                let own = if let List::Group(i) = list { c.groups.get(i).map(|g| g.id.clone()) } else { None };
                options.extend(c.groups.iter().filter(|g| Some(&g.id) != own.as_ref()).map(|g| format!("group:{}", g.id)).filter(|id| !entries.contains(id)));
            }
            let mut chips = div().flex().flex_wrap().gap(px(6.0)).p(px(8.0)).rounded(px(8.0)).bg(rgb(p.surface));
            for (n, id) in options.into_iter().enumerate() {
                let (icon, label) = entry_info(c, &id);
                let creates = id.starts_with("new:") || id.starts_with("preset:");
                chips = chips.child(
                    self.small_button(format!("{key}-add-{n}"), &label, Some(icon), p)
                        .bg(rgb(if creates { p.selected } else { p.field }))
                        .on_click(cx.listener(move |this, _, window, cx| {
                            this.settings.adding = None;
                            match id.as_str() {
                                NEW_COMMAND => this.add_command(window, cx, list, config::Command { name: "Nuevo comando".into(), ..config::Command::default() }),
                                NEW_GROUP => this.add_group(window, cx, list),
                                PRESET_TERMINAL => this.add_command(
                                    window,
                                    cx,
                                    list,
                                    config::Command {
                                        id: "terminal".into(),
                                        name: "Abrir terminal aquí".into(),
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
                                        name: "Abrir en VS Code".into(),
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
            "Pulsa las teclas…".to_owned()
        } else if text.is_empty() {
            "Sin atajo".to_owned()
        } else {
            text
        };
        self.small_button(id, &label, None, p)
            .min_w(px(130.0))
            .justify_center()
            .when(recording, |d| d.bg(rgb(p.accent)).text_color(rgb(p.on_accent)))
            .on_click(cx.listener(move |this, _, window, cx| {
                this.settings.recording = Some(target.clone());
                // Las teclas las recibe la ventana, no un campo de texto.
                window.focus(&this.focus, cx);
                cx.notify();
            }))
    }

    fn shortcuts_section(&mut self, c: &Config, p: &Palette, cx: &mut Context<Self>) -> Div {
        let conflicts = c.conflicts();
        let mut card = self.card("Atajos de teclado", "Pulsa un atajo y luego la combinación nueva (Esc cancela). Las flechas, Esc y escribir para saltar a un nombre no se pueden cambiar.", p);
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
                    .when(clash, |d| d.child(div().text_size(px(12.0)).text_color(rgb(p.danger)).child("Atajo repetido")))
                    .child(self.shortcut_button(("atajo", id.len() * 100 + SHORTCUT_ROWS.iter().position(|r| *r == id).unwrap_or(0)), target, current.join(" / "), p, cx))
                    .child(icon_button(("atajo-quitar", SHORTCUT_ROWS.iter().position(|r| *r == id).unwrap_or(0)), Lucide::X, "Quitar el atajo", !current.is_empty(), p).size(px(26.0)).on_click(
                        cx.listener(move |this, _, window, cx| this.set_shortcut(window, cx, &clear, Some(String::new()))),
                    ))
                    .child(icon_button(("atajo-reset", SHORTCUT_ROWS.iter().position(|r| *r == id).unwrap_or(0)), Lucide::RotateCcw, "Volver al de serie", changed, p).size(px(26.0)).on_click(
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
        div().flex().flex_1().min_w_0().items_center().h(px(32.0)).px(px(8.0)).rounded(px(8.0)).bg(rgb(p.field)).overflow_hidden().child(Input::new(&state).appearance(false))
    }

    fn apply_field(&mut self, id: &str, field: Field, text: String, window: &mut Window, cx: &mut Context<Self>) {
        // Los campos de los desplegables llevan el prefijo "g:" para no chocar con los de los comandos.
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

    /// Crea un comando y lo añade a esta lista, abierto para editarlo.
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
        let name = self.input_box(&id, Field::Name, command.name.clone(), "Nombre que se ve en el menú", window, cx, p);
        let icon = self.input_box(&id, Field::Icon, command.icon.clone(), "Nombre de icono de Lucide, p. ej. terminal", window, cx, p);
        let run = self.input_box(&id, Field::Run, command.run.clone(), "Programa, p. ej. code.cmd o C:\\ruta\\programa.exe", window, cx, p);
        let args = self.input_box(&id, Field::Args, config::join_args(&command.args), "Argumentos, p. ej. {paths}", window, cx, p);
        let extensions = self.input_box(&id, Field::Extensions, command.extensions.join(", "), "Solo estas extensiones (vacío: todas), p. ej. rs, toml", window, cx, p);
        let target_id = id.clone();
        let applies = self.segmented_on("aplica", &["Todo", "Archivos", "Carpetas"], command.applies_to as usize, p.field, p, cx, move |this, i, window, cx| {
            let id = target_id.clone();
            this.edit_config(window, cx, move |c| {
                if let Some(command) = c.commands.iter_mut().find(|x| x.id == id) {
                    command.applies_to = [config::Target::Any, config::Target::File, config::Target::Folder][i];
                }
            });
        });
        let window_id = id.clone();
        let show = self.toggle(("ventana", 0usize), command.show_window, "Mostrar la ventana del programa", p, cx, move |this, window, cx| {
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
            .rounded(px(8.0))
            .bg(rgb(p.surface))
            .child(field_row("Nombre", name))
            .child(field_row("Icono", icon))
            .child(field_row("Programa", run))
            .child(field_row("Argumentos", args))
            .child(field_row("Se ofrece en", applies))
            .child(field_row("Extensiones", extensions))
            .child(field_row("Ventana", div().flex().items_center().gap(px(8.0)).child(show).child(div().text_size(px(12.0)).text_color(rgb(p.dim)).child("Mostrar la ventana del programa (una consola, si no, no llega a verse)"))))
            .child(field_row(
                "Atajo",
                div()
                    .flex()
                    .items_center()
                    .gap(px(8.0))
                    .child(self.shortcut_button(("atajo-cmd", 0usize), target, shortcut.clone(), p, cx).bg(rgb(p.field)))
                    .child(icon_button(("atajo-cmd-x", 0usize), Lucide::X, "Quitar el atajo", !shortcut.is_empty(), p).size(px(26.0)).on_click(cx.listener(move |this, _, window, cx| this.set_shortcut(window, cx, &clear, None)))),
            ))
            .child(
                div().flex().justify_end().child(
                    self.small_button_colored(("cmd-borrar", 0usize), "Eliminar este comando", Some(Lucide::Trash2), p.danger, p)
                        .text_color(rgb(p.danger))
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
            .child(div().text_size(px(12.0)).text_color(rgb(p.dim)).child(format!("Talis Files {}", crate::update::VERSION)))
            .child(self.small_button("cfg-abrir", "Abrir config.toml", Some(Lucide::FileText), p).on_click(cx.listener(|this, _, window, cx| {
                let file = config::file();
                // El archivo puede no existir aún (solo se crea al cambiar algo): se escribe el actual.
                if !file.exists() {
                    let config = this.app.config.clone();
                    this.app.set_config(config);
                }
                if let Err(e) = opener::open(&file) {
                    this.app.dialog = Some(Dialog::Message(format!("No se pudo abrir {}: {e}", file.display())));
                }
                let _ = window;
                cx.notify();
            })))
            .child(
                self.small_button_colored("cfg-reset", if confirm { "¿Seguro? Pulsa otra vez para borrar tus cambios" } else { "Restablecer toda la configuración" }, Some(Lucide::RotateCcw), if confirm { p.on_accent } else { p.danger }, p)
                    .when(confirm, |d| d.bg(rgb(p.danger_fill)).text_color(rgb(p.on_accent)))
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
            .child(div().text_size(px(12.0)).text_color(rgb(p.dim)).child(format!("Archivo: {}", config::file().display())))
    }
}

/// El atajo del comando, como texto, o vacío.
fn c_shortcut_text(config: &Config, id: &str) -> String {
    config.command_shortcuts_of(id).first().map(config::Shortcut::label).unwrap_or_default()
}
