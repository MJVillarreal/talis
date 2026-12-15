//! La interfaz, dibujada con GPUI. La lógica está en `main.rs`.

use std::{borrow::Cow, sync::atomic::Ordering::Relaxed};

use futures::{StreamExt as _, channel::mpsc::unbounded};
use gpui::{
    AnyElement, App as Gpui, Bounds, ClickEvent, ClipboardItem, Context, Div, DragMoveEvent, Empty,
    Entity, ExternalPaths, FocusHandle, FontWeight, KeyDownEvent, MouseButton, Pixels, Point, Role,
    ScrollStrategy, ScrollEvent, SharedString, Stateful, Subscription, TitlebarOptions,
    UniformListScrollHandle, WeakEntity, Window, WindowBounds, WindowControlArea, WindowOptions,
    canvas, div, img, point, prelude::*, px, rgb, rgba, size, uniform_list,
};
use gpui_component::{
    Root,
    input::{Escape, Input, InputEvent, InputState, SelectAll},
    menu::{ContextMenuExt as _, PopupMenu, PopupMenuItem},
    scroll::Scrollbar,
    tooltip::Tooltip,
};
use raw_window_handle::{HasWindowHandle, RawWindowHandle};

use super::*;
use theme::{ACCENT, Palette, lucide};

const ROW: f32 = 34.0;
const SIDEBAR: f32 = 216.0;

/// Lo que se arrastra dentro del explorador.
#[derive(Clone)]
struct DragFiles(Vec<PathBuf>);

/// Borde de columna que se arrastra.
#[derive(Clone)]
struct Resize(usize);

/// La etiqueta que sigue al puntero mientras se arrastra.
struct Ghost {
    what: String,
    at: Point<Pixels>,
}

impl Render for Ghost {
    fn render(&mut self, window: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let p = theme::palette(true);
        let verb = if window.modifiers().control { "Copiar" } else { "Mover" };
        div().pl(self.at.x + px(14.0)).pt(self.at.y + px(10.0)).child(
            div()
                .px(px(10.0))
                .py(px(6.0))
                .rounded(px(10.0))
                .bg(rgb(p.chrome))
                .border_1()
                .border_color(rgb(p.line))
                .text_color(rgb(p.text))
                .text_size(px(13.0))
                .font_family("Inter")
                .child(format!("{verb} {}", self.what)),
        )
    }
}

struct Explorer {
    app: App,
    focus: FocusHandle,
    address: Entity<InputState>,
    search: Entity<InputState>,
    name: Entity<InputState>,
    scroll: UniformListScrollHandle,
    /// Índices de las entradas visibles en este fotograma.
    rows: Vec<usize>,
    /// Elemento sobre el que se abrió el menú contextual; ninguno es el fondo.
    context: Option<PathBuf>,
    /// Anchos de Nombre, Fecha y Tipo.
    columns: [f32; 3],
    /// Barra de tiempo agarrada: dónde empieza y cuánto mide.
    seeking: Option<(f32, f32)>,
    dialog_focused: bool,
    dark: bool,
    animation: f32,
    ticking: bool,
    _subscriptions: Vec<Subscription>,
}

fn state_file() -> PathBuf {
    let base = std::env::var_os("APPDATA").map_or_else(std::env::temp_dir, PathBuf::from);
    base.join(r"Explorador\estado.txt")
}

/// La línea `ventana=x,y,ancho,alto,maximizada` del estado guardado.
fn saved_bounds(saved: &str) -> Option<WindowBounds> {
    let line = saved.lines().find_map(|l| l.strip_prefix("ventana="))?;
    let v: Vec<f32> = line.split(',').filter_map(|n| n.parse().ok()).collect();
    let [x, y, w, h, max] = v[..] else {
        return None;
    };
    let bounds = Bounds::new(point(px(x), px(y)), size(px(w.max(760.0)), px(h.max(420.0))));
    Some(if max == 1.0 { WindowBounds::Maximized(bounds) } else { WindowBounds::Windowed(bounds) })
}

pub fn run() {
    gpui_platform::application().run(|cx: &mut Gpui| {
        gpui_component::init(cx);
        theme::load_fonts(cx);
        let saved = fs::read_to_string(state_file()).unwrap_or_default();
        let options = WindowOptions {
            window_bounds: Some(saved_bounds(&saved).unwrap_or_else(|| {
                WindowBounds::Windowed(Bounds::centered(None, size(px(1100.0), px(700.0)), cx))
            })),
            // La barra de título va en la fila de pestañas.
            titlebar: Some(TitlebarOptions {
                title: Some("Explorador".into()),
                appears_transparent: true,
                ..Default::default()
            }),
            window_min_size: Some(size(px(760.0), px(420.0))),
            ..Default::default()
        };
        cx.open_window(options, move |window, cx| {
            let view = cx.new(|cx| Explorer::new(&saved, window, cx));
            let closing = view.downgrade();
            window.on_window_should_close(cx, move |window, cx| {
                closing.update(cx, |this, _| this.may_close(window)).unwrap_or(true)
            });
            cx.new(|cx| Root::new(view, window, cx))
        })
        .detach();
        cx.on_window_closed(|cx, _| {
            if cx.windows().is_empty() {
                cx.quit();
            }
        })
        .detach();
        cx.activate(true);
    });
}

/// Botón cuadrado con un icono, con nombre accesible y descripción al pasar el ratón.
fn icon_button(id: &'static str, icon: Lucide, tip: &'static str, enabled: bool, p: &Palette) -> Stateful<Div> {
    let hover = rgb(p.hover);
    lucide(icon, 16.0)
        .id(id)
        .role(Role::Button)
        .aria_label(tip)
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .w(px(32.0))
        .h(px(30.0))
        .rounded(px(8.0))
        .tooltip(move |window, cx| Tooltip::new(tip).build(window, cx))
        .map(|b| match enabled {
            true => b.hover(move |s| s.bg(hover)),
            false => b.opacity(0.35),
        })
}

/// Botón con texto.
fn pill(id: &'static str, label: &'static str, fill: u32, color: u32) -> Stateful<Div> {
    div()
        .id(id)
        .role(Role::Button)
        .aria_label(label)
        .flex()
        .items_center()
        .h(px(30.0))
        .px(px(16.0))
        .rounded(px(8.0))
        .bg(rgb(fill))
        .text_color(rgb(color))
        .font_weight(FontWeight::MEDIUM)
        .hover(|s| s.opacity(0.85))
        .child(label)
}

fn menu_item(
    view: &WeakEntity<Explorer>,
    icon: Lucide,
    label: &'static str,
    shortcut: &'static str,
    action: Action,
) -> PopupMenuItem {
    let view = view.clone();
    PopupMenuItem::element(move |_, _| {
        div()
            .flex()
            .items_center()
            .w_full()
            .gap(px(12.0))
            .py(px(3.0))
            .child(lucide(icon, 15.0))
            .child(label)
            .child(div().ml_auto().pl(px(24.0)).text_size(px(11.5)).opacity(0.6).child(shortcut))
    })
    .on_click(move |_, _, cx| {
        let _ = view.update(cx, |this, cx| this.act(action.clone(), cx));
    })
}

impl Explorer {
    fn new(saved: &str, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let (wake, mut woken) = unbounded();
        let mut app = App::new(Wake(wake));
        app.restore(saved);
        app.load();
        // Lo que terminan otros hilos llega aquí.
        cx.spawn(async move |this, cx| {
            while woken.next().await.is_some() {
                while woken.try_recv().is_ok() {}
                let alive = this.update(cx, |this, cx| {
                    this.app.poll();
                    cx.notify();
                });
                if alive.is_err() {
                    break;
                }
            }
        })
        .detach();

        let address = cx.new(|cx| InputState::new(window, cx));
        let search = cx.new(|cx| InputState::new(window, cx).placeholder("Buscar"));
        let name = cx.new(|cx| InputState::new(window, cx));
        let subscriptions = vec![
            cx.subscribe_in(&address, window, |this, input, event: &InputEvent, window, cx| {
                match event {
                    InputEvent::PressEnter { .. } => {
                        let typed = input.read(cx).value().trim().trim_matches('"').to_owned();
                        this.app.editing_address = false;
                        this.app.address_stale = true;
                        window.focus(&this.focus, cx);
                        this.act(Action::Go(typed.into()), cx);
                    }
                    InputEvent::Blur => {
                        this.app.editing_address = false;
                        this.app.address_stale = true;
                        cx.notify();
                    }
                    _ => {}
                }
            }),
            cx.subscribe_in(&search, window, |this, input, event: &InputEvent, window, cx| {
                match event {
                    InputEvent::Change => {
                        this.app.search = input.read(cx).value().to_string();
                        if this.app.deep.is_some() {
                            // Volver a la carpeta sin borrar lo que se está escribiendo.
                            this.app.load();
                        }
                        cx.notify();
                    }
                    InputEvent::PressEnter { .. } => {
                        window.focus(&this.focus, cx);
                        this.act(Action::DeepSearch, cx);
                    }
                    _ => {}
                }
            }),
            cx.subscribe_in(&name, window, |this, input, event: &InputEvent, _, cx| match event {
                InputEvent::Change => {
                    let value = input.read(cx).value().to_string();
                    if let Some(
                        Dialog::Rename(_, text) | Dialog::NewFolder(text) | Dialog::BulkRename(_, text),
                    ) = &mut this.app.dialog
                    {
                        *text = value;
                    }
                    cx.notify();
                }
                InputEvent::PressEnter { .. } => {
                    this.app.resolve(true, None);
                    cx.notify();
                }
                _ => {}
            }),
            cx.observe_window_appearance(window, |this, window, cx| {
                this.follow_appearance(window, cx);
            }),
        ];
        let focus = cx.focus_handle();
        window.focus(&focus, cx);
        let mut this = Self {
            app,
            focus,
            address,
            search,
            name,
            scroll: UniformListScrollHandle::new(),
            rows: Vec::new(),
            context: None,
            columns: [380.0, 150.0, 130.0],
            seeking: None,
            dialog_focused: false,
            dark: true,
            animation: if theme::animations_enabled() { 0.18 } else { 0.0 },
            ticking: false,
            _subscriptions: subscriptions,
        };
        this.follow_appearance(window, cx);
        this
    }

    fn follow_appearance(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        use gpui::WindowAppearance::{Dark, VibrantDark};
        self.dark = matches!(window.appearance(), Dark | VibrantDark);
        theme::apply(self.dark, window, cx);
        cx.notify();
    }

    fn save(&self, window: &Window) {
        let (bounds, max) = match window.window_bounds() {
            WindowBounds::Windowed(b) => (b, 0),
            WindowBounds::Maximized(b) | WindowBounds::Fullscreen(b) => (b, 1),
        };
        let text = format!(
            "{}ventana={},{},{},{},{max}\n",
            self.app.state(),
            f32::from(bounds.origin.x),
            f32::from(bounds.origin.y),
            f32::from(bounds.size.width),
            f32::from(bounds.size.height),
        );
        let file = state_file();
        // Si no se puede guardar, la próxima vez se empieza de cero.
        if let Some(dir) = file.parent() {
            let _ = fs::create_dir_all(dir).and_then(|()| fs::write(&file, text));
        }
    }

    /// Cerrar a media copia dejaría archivos incompletos.
    fn may_close(&mut self, window: &Window) -> bool {
        if self.app.job.is_some() {
            return false;
        }
        self.app.finish_delete();
        self.app.drop_quick();
        self.save(window);
        true
    }

    fn act(&mut self, action: Action, cx: &mut Context<Self>) {
        self.app.apply(action);
        cx.notify();
    }

    /// Cuánto lleva una animación de ventana emergente, de 0 a 1.
    fn progress(&self, since: Instant) -> f32 {
        (since.elapsed().as_secs_f32() / (self.animation * 1.3).max(0.001)).min(1.0)
    }

    fn key(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        // Escribiendo en un campo, las teclas son del campo.
        if !self.focus.is_focused(window) {
            return;
        }
        let key = event.keystroke.key.as_str();
        let mods = event.keystroke.modifiers;
        let (ctrl, shift, alt) = (mods.control, mods.shift, mods.alt);
        let app = &mut self.app;
        if let Some(dialog) = &app.dialog {
            // En "Ya existe" hay que elegir a propósito.
            let plain = matches!(dialog, Dialog::Delete(_) | Dialog::Message(_) | Dialog::Properties(..));
            match key {
                "escape" => app.resolve(false, None),
                "enter" if plain => app.resolve(true, None),
                _ => {}
            }
            cx.notify();
            return;
        }
        // Escribiendo un nombre, el espacio forma parte de él.
        let typing = !app.typed.0.is_empty() && app.typed.1.elapsed() < Duration::from_secs(1);
        let previewing = app.quick.as_ref().is_some_and(|q| q.closing.is_none());
        let up = if app.grid { app.grid_cols as isize } else { 1 };
        let step = |delta| Some(Action::Step(delta, mods));
        let action = match key {
            "escape" if previewing => {
                app.close_quick();
                cx.notify();
                return;
            }
            "space" if !typing => Some(Action::Preview),
            "up" if !alt => step(-up),
            "down" if !alt => step(up),
            "left" if !alt && (app.grid || previewing) => step(-1),
            "right" if !alt && (app.grid || previewing) => step(1),
            // Con la vista previa abierta solo se pasa de un archivo a otro.
            _ if previewing => None,
            "left" if alt => Some(Action::Back),
            "right" if alt => Some(Action::Forward),
            "up" if alt => Some(Action::Up),
            "n" if ctrl && shift => Some(Action::NewFolder),
            "l" if ctrl => Some(Action::EditAddress),
            "t" if ctrl => Some(Action::NewTab),
            "w" if ctrl => Some(Action::CloseTab(app.current)),
            "a" if ctrl => Some(Action::SelectAll),
            "c" if ctrl => Some(Action::Copy),
            "x" if ctrl => Some(Action::Cut),
            "v" if ctrl => Some(Action::Paste),
            "z" if ctrl => Some(Action::Undo),
            "enter" if alt => Some(Action::Properties),
            "enter" => Some(Action::Open),
            "backspace" => Some(Action::Back),
            "f2" => Some(Action::Rename),
            "f5" => Some(Action::Reload),
            "delete" => Some(Action::Delete),
            _ if !ctrl && !alt => event
                .keystroke
                .key_char
                .clone()
                .filter(|c| typing || !c.trim().is_empty())
                .map(Action::Type),
            _ => None,
        };
        if let Some(action) = action {
            cx.stop_propagation();
            self.act(action, cx);
        }
    }

    /// Soltar `sources` sobre la carpeta `dir`.
    fn drop_files(&mut self, sources: Vec<PathBuf>, dir: PathBuf, copy: bool, cx: &mut Context<Self>) {
        self.app.spring = None;
        // Soltar en su propia carpeta no hace nada.
        let moves_nothing = sources.iter().all(|s| s.parent() == Some(&dir));
        if !sources.contains(&dir) && (copy || !moves_nothing) {
            self.app.transfer_to(sources, dir, !copy);
        }
        cx.notify();
    }

    /// Esperando sobre una carpeta mientras se arrastra, se abre.
    fn hover_drag(&mut self, dir: &Path, inside: bool, cx: &mut Context<Self>) {
        let waiting = self.app.spring.as_ref().is_some_and(|(p, _)| p == dir);
        if !inside {
            if waiting {
                self.app.spring = None;
            }
        } else if !waiting {
            self.app.spring = Some((dir.to_owned(), Instant::now()));
            cx.spawn(async move |this, cx| {
                cx.background_executor().timer(Duration::from_millis(800)).await;
                let _ = this.update(cx, |this, cx| this.spring_open(cx));
            })
            .detach();
        }
    }

    fn spring_open(&mut self, cx: &mut Context<Self>) {
        let Some((over, since)) = self.app.spring.clone() else {
            return;
        };
        if !cx.has_active_drag() || since.elapsed() < Duration::from_millis(780) || over == self.app.dir() {
            return;
        }
        self.app.spring = None;
        match self.app.tabs.iter().position(|t| t.path() == over) {
            Some(i) => self.act(Action::SwitchTab(i), cx),
            None => self.act(Action::Go(over), cx),
        }
    }

    /// Hace de `target` un destino donde soltar archivos.
    fn droppable(&self, target: Stateful<Div>, dir: PathBuf, cx: &mut Context<Self>) -> Stateful<Div> {
        let (inner, outer, over) = (dir.clone(), dir.clone(), dir);
        target
            .drag_over::<DragFiles>(|s, _, _, _| s.bg(rgba(0x0a84ff55)))
            .drag_over::<ExternalPaths>(|s, _, _, _| s.bg(rgba(0x0a84ff55)))
            .on_drop(cx.listener(move |this, files: &DragFiles, window, cx| {
                let copy = window.modifiers().control;
                this.drop_files(files.0.clone(), inner.clone(), copy, cx);
            }))
            .on_drop(cx.listener(move |this, files: &ExternalPaths, _, cx| {
                this.drop_files(files.0.to_vec(), outer.clone(), true, cx);
            }))
            .on_drag_move(cx.listener(move |this, e: &DragMoveEvent<DragFiles>, _, cx| {
                this.hover_drag(&over, e.bounds.contains(&e.event.position), cx);
            }))
    }

    /// Clics, menú y arrastre de una fila o una celda.
    fn item(&self, cell: Stateful<Div>, row: usize, targets: &[PathBuf], cx: &mut Context<Self>) -> Stateful<Div> {
        let e = &self.app.entries[self.rows[row]];
        let (path, is_dir) = (e.path.clone(), e.is_dir);
        let files = if self.app.selected.contains(&path) { targets.to_vec() } else { vec![path.clone()] };
        let what = match files.as_slice() {
            [one] => title(one),
            many => format!("{} elementos", many.len()),
        };
        let view = cx.entity().downgrade();
        let (click, menu, tab) = (path.clone(), path.clone(), path.clone());
        let cell = cell
            .role(Role::ListItem)
            .aria_label(e.name.clone())
            .on_click(cx.listener(move |this, event: &ClickEvent, _, cx| {
                if event.click_count() == 2 {
                    this.act(Action::Activate(click.clone()), cx);
                } else {
                    this.act(Action::Click(row, event.modifiers()), cx);
                }
            }))
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(move |this, _, _, cx| {
                    this.context = Some(menu.clone());
                    this.act(Action::Context(row), cx);
                }),
            )
            .on_drag(DragFiles(files), move |_, at, _, cx| {
                // Arrastrar algo sin seleccionar lo selecciona.
                let _ = view.update(cx, |this, cx| {
                    if !this.app.selected.contains(&path) {
                        this.act(Action::Click(row, Default::default()), cx);
                    }
                });
                cx.new(|_| Ghost { what: what.clone(), at })
            });
        if !is_dir {
            return cell;
        }
        let cell = cell.on_mouse_down(
            MouseButton::Middle,
            cx.listener(move |this, _, _, cx| this.act(Action::OpenInTab(tab.clone()), cx)),
        );
        self.droppable(cell, e.path.clone(), cx)
    }

    fn build_menu(&self, menu: PopupMenu, view: &WeakEntity<Self>) -> PopupMenu {
        use Lucide as L;
        let item = |icon, label, shortcut, action| menu_item(view, icon, label, shortcut, action);
        let menu = menu.min_w(px(230.0));
        let Some(path) = &self.context else {
            return menu
                .item(item(L::FolderPlus, "Nueva carpeta", "Ctrl+Shift+N", Action::NewFolder))
                .item(item(L::ClipboardPaste, "Pegar", "Ctrl+V", Action::Paste))
                .item(item(L::Undo2, "Deshacer", "Ctrl+Z", Action::Undo))
                .item(item(L::CopyCheck, "Seleccionar todo", "Ctrl+A", Action::SelectAll))
                .item(item(L::RotateCw, "Actualizar", "F5", Action::Reload))
                .item(item(L::Info, "Propiedades", "", Action::FolderProperties));
        };
        let folder = self.app.entries.iter().any(|e| &e.path == path && e.is_dir);
        menu.item(item(L::FolderOpen, "Abrir", "Intro", Action::Open))
            .item(match folder {
                true => item(L::SquarePlus, "Abrir en pestaña nueva", "", Action::OpenInTab(path.clone())),
                false => item(L::AppWindow, "Abrir con…", "", Action::OpenWith),
            })
            .separator()
            .item(item(L::Scissors, "Cortar", "Ctrl+X", Action::Cut))
            .item(item(L::Copy, "Copiar", "Ctrl+C", Action::Copy))
            .item(item(L::Link, "Copiar ruta", "", Action::CopyPath))
            .item(item(L::ClipboardPaste, "Pegar", "Ctrl+V", Action::Paste))
            .separator()
            .item(item(L::PenLine, "Cambiar nombre", "F2", Action::Rename))
            .item(item(L::Trash2, "Eliminar", "Supr", Action::Delete))
            .separator()
            .item(item(L::Info, "Propiedades", "Alt+Intro", Action::Properties))
    }

    fn title_bar(&mut self, width: f32, window: &Window, p: &Palette, cx: &mut Context<Self>) -> Div {
        let count = self.app.tabs.len() as f32;
        // Quedan 40 puntos libres para arrastrar la ventana.
        let strip = (width - 10.0 - 3.0 * 46.0 - 40.0).max(100.0);
        let tab_width = ((strip - 44.0) / count - 4.0).clamp(90.0, 210.0);
        let mut tabs = div().id("pestañas").flex().items_center().gap(px(4.0)).max_w(px(strip)).overflow_x_scroll();
        for i in 0..self.app.tabs.len() {
            let active = i == self.app.current;
            let path = self.app.tabs[i].path().to_owned();
            let name: SharedString = title(&path).into();
            let group: SharedString = format!("pestaña{i}").into();
            let close = div()
                .id(("cerrar-pestaña", i))
                .role(Role::Button)
                .aria_label("Cerrar pestaña (Ctrl+W)")
                .flex()
                .flex_none()
                .items_center()
                .justify_center()
                .size(px(20.0))
                .rounded(px(6.0))
                .hover(|s| s.bg(rgb(p.selected)))
                .child(lucide(Lucide::X, 13.0))
                .on_click(cx.listener(move |this, _, _, cx| {
                    cx.stop_propagation();
                    this.act(Action::CloseTab(i), cx);
                }));
            let tab = div()
                .id(("pestaña", i))
                .group(group.clone())
                .role(Role::Tab)
                .aria_label(name.clone())
                .flex()
                .flex_none()
                .items_center()
                .gap(px(4.0))
                .w(px(tab_width))
                .h(px(30.0))
                .pl(px(12.0))
                .pr(px(6.0))
                .rounded(px(8.0))
                .text_size(px(12.5))
                .font_weight(FontWeight::MEDIUM)
                .text_color(rgb(if active { p.text } else { p.dim }))
                .map(|t| match active {
                    true => t.bg(rgb(p.field)),
                    false => t.hover(|s| s.bg(rgb(p.hover))),
                })
                .child(div().flex_1().min_w_0().truncate().child(name))
                // La × solo aparece en la pestaña actual o bajo el puntero.
                .child(match active {
                    true => close,
                    false => close.invisible().group_hover(group, |s| s.visible()),
                })
                .on_click(cx.listener(move |this, _, _, cx| this.act(Action::SwitchTab(i), cx)))
                .on_mouse_down(
                    MouseButton::Middle,
                    cx.listener(move |this, _, _, cx| this.act(Action::CloseTab(i), cx)),
                );
            tabs = tabs.child(self.droppable(tab, path, cx));
        }
        let plus = icon_button("nueva-pestaña", Lucide::Plus, "Nueva pestaña (Ctrl+T)", true, p)
            .on_click(cx.listener(|this, _, _, cx| this.act(Action::NewTab, cx)));

        let caption = |id: &'static str, icon: Lucide, name: &'static str, area: WindowControlArea| {
            let close = area == WindowControlArea::Close;
            let fill = rgb(if close { 0xc42b1c } else { p.hover });
            lucide(icon, 14.0)
                .id(id)
                .role(Role::Button)
                .aria_label(name)
                .flex()
                .items_center()
                .justify_center()
                .w(px(46.0))
                .h(px(40.0))
                .window_control_area(area)
                .hover(move |s| match close {
                    true => s.bg(fill).text_color(rgb(0xffffff)),
                    false => s.bg(fill),
                })
        };
        let restore = if window.is_maximized() { Lucide::Copy } else { Lucide::Square };
        div()
            .flex()
            .items_center()
            .flex_none()
            .h(px(44.0))
            .pl(px(10.0))
            .bg(rgb(p.chrome))
            .child(tabs)
            .child(plus)
            // El hueco libre arrastra la ventana y, con doble clic, la maximiza.
            .child(div().flex_1().h_full().min_w(px(40.0)).window_control_area(WindowControlArea::Drag))
            .child(
                div()
                    .flex()
                    .self_start()
                    .child(caption("minimizar", Lucide::Minus, "Minimizar", WindowControlArea::Min))
                    .child(caption("maximizar", restore, "Maximizar o restaurar", WindowControlArea::Max))
                    .child(caption("cerrar", Lucide::X, "Cerrar", WindowControlArea::Close)),
            )
    }

    /// La ruta por tramos; al pulsar en el hueco (o Ctrl+L) se puede escribir.
    fn address_bar(&mut self, width: f32, p: &Palette, cx: &mut Context<Self>) -> Div {
        let field = div()
            .flex()
            .flex_1()
            .min_w_0()
            .items_center()
            .h(px(32.0))
            .px(px(6.0))
            .rounded(px(8.0))
            .bg(rgb(p.field))
            .overflow_hidden();
        if self.app.editing_address {
            return field.child(Input::new(&self.address).appearance(false));
        }
        let dir = self.app.dir();
        let mut parts: Vec<&Path> = dir.ancestors().collect();
        parts.reverse();
        // Si no cabe, se muestran solo los últimos tramos.
        let skip = parts.len().saturating_sub(((width / 130.0) as usize).max(1));
        let arrow = || div().text_color(rgb(p.dim)).child("›");
        let mut field = field;
        for (i, part) in parts.iter().enumerate().skip(skip.saturating_sub(1)) {
            let label = if i < skip { "…".to_owned() } else { title(part) };
            if i > 0 && i >= skip {
                field = field.child(arrow());
            }
            let target = part.to_path_buf();
            let crumb = div()
                .id(("tramo", i))
                .role(Role::Button)
                .aria_label(label.clone())
                .px(px(6.0))
                .h(px(24.0))
                .flex()
                .items_center()
                .rounded(px(6.0))
                .max_w(px(220.0))
                .hover(|s| s.bg(rgb(p.selected)))
                .child(div().truncate().child(label))
                .on_click(cx.listener(move |this, _, _, cx| this.act(Action::Go(target.clone()), cx)));
            field = field.child(self.droppable(crumb, part.to_path_buf(), cx));
        }
        field.child(
            div()
                .id("hueco-ruta")
                .flex_1()
                .h_full()
                .tooltip(|window, cx| Tooltip::new("Escribir ruta (Ctrl+L)").build(window, cx))
                .on_click(cx.listener(|this, _, _, cx| this.act(Action::EditAddress, cx))),
        )
    }

    fn top_bar(&mut self, width: f32, selected: usize, p: &Palette, cx: &mut Context<Self>) -> Div {
        let tab = &self.app.tabs[self.app.current];
        let navigation = [
            ("atras", tab.pos > 0, Lucide::ChevronLeft, "Atrás (Alt+Izquierda)", Action::Back),
            ("adelante", tab.pos + 1 < tab.history.len(), Lucide::ChevronRight, "Adelante (Alt+Derecha)", Action::Forward),
            ("subir", tab.path().parent().is_some(), Lucide::ChevronUp, "Subir (Alt+Arriba)", Action::Up),
            ("actualizar", true, Lucide::RotateCw, "Actualizar (F5)", Action::Reload),
        ];
        let button = |(id, enabled, icon, tip, action): (&'static str, bool, Lucide, &'static str, Action), cx: &mut Context<Self>| {
            let b = icon_button(id, icon, tip, enabled, p);
            match enabled {
                true => b.on_click(cx.listener(move |this, _, _, cx| this.act(action.clone(), cx))),
                false => b,
            }
        };
        let mut first = div().flex().items_center().gap(px(4.0));
        for spec in navigation {
            first = first.child(button(spec, cx));
        }
        let search = div()
            .flex()
            .flex_none()
            .items_center()
            .gap(px(2.0))
            .w(px(250.0))
            .h(px(32.0))
            .pl(px(10.0))
            .rounded(px(8.0))
            .bg(rgb(p.field))
            .child(lucide(Lucide::Search, 15.0).text_color(rgb(p.dim)))
            .child(Input::new(&self.search).appearance(false));
        let first = first
            .child(div().w(px(4.0)))
            .child(self.address_bar(width - 440.0, p, cx))
            .child(div().w(px(2.0)))
            .child(search);

        let any = selected > 0;
        let idle = self.app.job.is_none();
        let new = div()
            .id("nueva-carpeta")
            .role(Role::Button)
            .aria_label("Nueva carpeta")
            .flex()
            .items_center()
            .gap(px(8.0))
            .h(px(30.0))
            .px(px(10.0))
            .rounded(px(8.0))
            .bg(rgb(p.field))
            .hover(|s| s.bg(rgb(p.selected)))
            .font_weight(FontWeight::MEDIUM)
            .text_size(px(13.0))
            .child(lucide(Lucide::FolderPlus, 15.0).text_color(rgb(ACCENT)))
            .child("Nueva carpeta")
            .tooltip(|window, cx| Tooltip::new("Ctrl+Shift+N").build(window, cx))
            .on_click(cx.listener(|this, _, _, cx| this.act(Action::NewFolder, cx)));
        // Las acciones sobre archivos, agrupadas en una sola cápsula.
        let mut capsule = div().flex().rounded(px(8.0)).bg(rgb(p.field));
        for spec in [
            ("cortar", any, Lucide::Scissors, "Cortar (Ctrl+X)", Action::Cut),
            ("copiar", any, Lucide::Copy, "Copiar (Ctrl+C)", Action::Copy),
            ("pegar", idle && extras::clipboard_has_files(), Lucide::ClipboardPaste, "Pegar (Ctrl+V)", Action::Paste),
            ("renombrar", any, Lucide::PenLine, "Cambiar nombre (F2)", Action::Rename),
            ("eliminar", any, Lucide::Trash2, "Eliminar (Supr)", Action::Delete),
        ] {
            capsule = capsule.child(button(spec, cx));
        }
        let (eye, tip) = match self.app.show_hidden {
            true => (Lucide::Eye, "Ocultar archivos ocultos"),
            false => (Lucide::EyeOff, "Ver archivos ocultos"),
        };
        let hidden = button(("ocultos", true, eye, tip, Action::ToggleHidden), cx);
        // Control segmentado de vista, como en iOS.
        let mut views = div().flex().gap(px(2.0)).p(px(2.0)).rounded(px(8.0)).bg(rgb(p.field));
        for (id, grid, icon, tip) in [
            ("iconos", true, Lucide::LayoutGrid, "Iconos"),
            ("detalles", false, Lucide::List, "Detalles"),
        ] {
            let on = self.app.grid == grid;
            let segment = icon_button(id, icon, tip, true, p)
                .w(px(34.0))
                .h(px(26.0))
                .rounded(px(6.0))
                .when(on, |s| s.bg(rgb(p.selected)))
                .on_click(cx.listener(move |this, _, _, cx| {
                    if this.app.grid != grid {
                        this.act(Action::ToggleGrid, cx);
                    }
                }));
            views = views.child(segment);
        }
        div()
            .flex()
            .flex_col()
            .flex_none()
            .gap(px(8.0))
            .px(px(12.0))
            .py(px(10.0))
            .border_b_1()
            .border_color(rgb(p.line))
            .child(first)
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(10.0))
                    .child(new)
                    .child(capsule)
                    .child(div().flex_1())
                    .child(hidden)
                    .child(views),
            )
    }

    fn sidebar(&mut self, p: &Palette, cx: &mut Context<Self>) -> Stateful<Div> {
        let dir = self.app.dir();
        let section = |text: &'static str| {
            div()
                .px(px(10.0))
                .pt(px(8.0))
                .pb(px(2.0))
                .text_size(px(11.5))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(rgb(p.dim))
                .child(text)
        };
        let mut list = div()
            .id("lugares")
            .flex()
            .flex_col()
            .flex_none()
            .gap(px(1.0))
            .w(px(SIDEBAR))
            .h_full()
            .px(px(10.0))
            .py(px(4.0))
            .bg(rgb(p.chrome))
            .overflow_y_scroll()
            .child(section("Favoritos"));
        let mut drives = false;
        for (i, (icon, label, path)) in self.app.places.clone().into_iter().enumerate() {
            if !drives && matches!(icon, Icon::Drive) {
                drives = true;
                list = list.child(section("Ubicaciones"));
            }
            let current = dir == path;
            let target = path.clone();
            let row = div()
                .id(("lugar", i))
                .role(Role::Button)
                .aria_label(label.clone())
                .flex()
                .flex_none()
                .items_center()
                .gap(px(9.0))
                .h(px(30.0))
                .px(px(10.0))
                .rounded(px(8.0))
                .map(|r| match current {
                    true => r.bg(rgb(p.selected)),
                    false => r.hover(|s| s.bg(rgb(p.hover))),
                })
                .child(theme::icon(icon, 17.0))
                .child(div().truncate().child(label))
                .on_click(cx.listener(move |this, _, _, cx| this.act(Action::Go(target.clone()), cx)));
            list = list.child(self.droppable(row, path, cx));
        }
        list
    }

    fn header(&mut self, p: &Palette, cx: &mut Context<Self>) -> Div {
        let deep = self.app.deep.is_some();
        let mut header = div()
            .flex()
            .flex_none()
            .h(px(28.0))
            .px(px(2.0))
            .text_size(px(11.5))
            .font_weight(FontWeight::MEDIUM)
            .text_color(rgb(p.dim))
            .on_drag_move(cx.listener(|this, e: &DragMoveEvent<Resize>, _, cx| {
                let i = e.drag(cx).0;
                let before: f32 = this.columns[..i].iter().sum();
                let width = f32::from(e.event.position.x - e.bounds.left()) - before - 2.0;
                this.columns[i] = width.clamp(80.0, 900.0);
                cx.notify();
            }));
        for (i, (label, by)) in [
            ("Nombre", Sort::Name),
            ("Fecha de modificación", Sort::Date),
            (if deep { "Carpeta" } else { "Tipo" }, Sort::Kind),
            ("Tamaño", Sort::Size),
        ]
        .into_iter()
        .enumerate()
        {
            let (current, ascending) = self.app.sort;
            let cell = div()
                .id(("columna", i))
                .role(Role::ColumnHeader)
                .aria_label(label)
                .flex()
                .flex_1()
                .min_w_0()
                .items_center()
                .gap(px(4.0))
                .px(px(8.0))
                .child(div().truncate().child(label))
                .when(current == by, |c| {
                    c.child(lucide(if ascending { Lucide::ChevronUp } else { Lucide::ChevronDown }, 12.0))
                })
                .on_click(cx.listener(move |this, _, _, cx| this.act(Action::SortBy(by), cx)));
            if i == 3 {
                header = header.child(cell);
                continue;
            }
            let handle = div()
                .id(("ancho", i))
                .flex_none()
                .w(px(6.0))
                .h_full()
                .cursor_col_resize()
                .hover(|s| s.bg(rgb(p.line)))
                .on_drag(Resize(i), |_, _, _, cx| cx.new(|_| Empty));
            header = header.child(
                div().flex().flex_none().w(px(self.columns[i])).child(cell).child(handle),
            );
        }
        header
    }

    fn detail_rows(&mut self, range: std::ops::Range<usize>, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let p = theme::palette(self.dark);
        let targets = self.app.targets();
        let (dx, closed, leaving) = self.exit_motion();
        let deep = self.app.deep.is_some();
        range
            .filter_map(|row| {
                let e = &self.app.entries[*self.rows.get(row)?];
                let chosen = self.app.selected.contains(&e.path);
                let gone = leaving.contains(&row);
                // Al cerrarse el hueco, lo de debajo sube.
                let above = leaving.iter().filter(|&&r| r < row).count() as f32;
                let name = e.name.clone();
                let third = match e.path.parent() {
                    Some(parent) if deep => parent.display().to_string(),
                    _ => e.kind(),
                };
                let extra = [
                    format_date(e.modified),
                    third,
                    if e.is_dir { String::new() } else { format_size(e.size) },
                ];
                let icon = e.icon();
                let mut line = div()
                    .flex()
                    .items_center()
                    .size_full()
                    .rounded(px(8.0))
                    .map(|l| match chosen {
                        true => l.bg(rgb(ACCENT)).text_color(rgb(0xffffff)),
                        false => l.hover(|s| s.bg(rgb(p.hover))),
                    })
                    .child(
                        div()
                            .flex()
                            .flex_none()
                            .items_center()
                            .gap(px(8.0))
                            .w(px(self.columns[0]))
                            .px(px(8.0))
                            .child(theme::icon(icon, 18.0))
                            .child(div().min_w_0().truncate().child(name)),
                    );
                for (i, text) in extra.into_iter().enumerate() {
                    let cell = div()
                        .px(px(8.0))
                        .text_size(px(12.5))
                        .when(!chosen, |c| c.text_color(rgb(p.dim)))
                        .truncate()
                        .child(text);
                    line = line.child(match self.columns.get(i + 1) {
                        Some(&width) => cell.flex_none().w(px(width)),
                        None => cell.flex_1().min_w_0(),
                    });
                }
                let cell = div()
                    .id(("fila", row))
                    .relative()
                    .w_full()
                    .h(px(ROW))
                    .px(px(2.0))
                    .py(px(1.0))
                    .when(gone, |c| c.left(px(dx)))
                    .top(px(-ROW * closed * above))
                    .child(line);
                Some(self.item(cell, row, &targets, cx).into_any_element())
            })
            .collect()
    }

    fn grid_rows(&mut self, range: std::ops::Range<usize>, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let p = theme::palette(self.dark);
        let targets = self.app.targets();
        let (dx, _, leaving) = self.exit_motion();
        let icon = self.app.icon_size;
        let cols = self.app.grid_cols;
        let mut out = Vec::new();
        for line in range {
            let mut cells = div().flex().gap(px(4.0)).pb(px(4.0)).h(px(icon + 58.0));
            for row in line * cols..((line + 1) * cols).min(self.rows.len()) {
                let e = &self.app.entries[self.rows[row]];
                let (path, name, is_dir, kind) = (e.path.clone(), e.name.clone(), e.is_dir, e.icon());
                let selected = self.app.selected.contains(&path);
                let thumb = (!is_dir && extras::is_image(&path)).then(|| self.app.thumbs.get(&path)).flatten();
                let picture = match thumb {
                    Some(image) => {
                        let full = image.size(0);
                        let (w, h) = (u32::from(full.width) as f32, u32::from(full.height) as f32);
                        let fit = (icon * 1.125 / w.max(h)).min(1.0);
                        img(image).w(px(w * fit)).h(px(h * fit)).into_any_element()
                    }
                    None => theme::icon(kind, icon),
                };
                let tip: SharedString = path.display().to_string().into();
                let cell = div()
                    .id(("celda", row))
                    .relative()
                    .flex()
                    .flex_col()
                    .flex_none()
                    .items_center()
                    .w(px(icon + 52.0))
                    .h(px(icon + 54.0))
                    .rounded(px(8.0))
                    .map(|c| match selected {
                        true => c.bg(rgb(p.selected)),
                        false => c.hover(|s| s.bg(rgb(p.hover))),
                    })
                    .when(leaving.contains(&row), |c| c.left(px(dx)))
                    .tooltip(move |window, cx| Tooltip::new(tip.clone()).build(window, cx))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .justify_center()
                            .mt(px(8.0))
                            .h(px(icon))
                            .child(picture),
                    )
                    // El nombre, centrado y en dos líneas como mucho.
                    .child(
                        div()
                            .mt(px(8.0))
                            .px(px(5.0))
                            .w_full()
                            .text_center()
                            .text_size(px(12.5))
                            .line_height(px(16.0))
                            .line_clamp(2)
                            .text_ellipsis()
                            .child(name),
                    );
                cells = cells.child(self.item(cell, row, &targets, cx));
            }
            out.push(cells.into_any_element());
        }
        out
    }

    /// Desplazamiento de lo que se está eliminando, parte de su hueco ya cerrada y sus filas.
    fn exit_motion(&self) -> (f32, f32, Vec<usize>) {
        let Some((paths, since)) = &self.app.leaving else {
            return (0.0, 0.0, Vec::new());
        };
        let t = since.elapsed().as_secs_f32();
        let out = (t / SLIDE).min(1.0);
        let close = ((t - SLIDE) / COLLAPSE).clamp(0.0, 1.0);
        let rows = (0..self.rows.len())
            .filter(|&row| paths.contains(&self.app.entries[self.rows[row]].path))
            .collect();
        // Sale acelerando y el hueco se cierra suave por ambos extremos.
        (out * out * 2000.0, close * close * (3.0 - 2.0 * close), rows)
    }

    /// Ctrl + rueda: agranda o encoge los iconos, y pasa entre lista e iconos.
    fn zoom(&mut self, larger: bool, cx: &mut Context<Self>) {
        let app = &mut self.app;
        if app.grid {
            let size = app.icon_size * if larger { 1.15 } else { 1.0 / 1.15 };
            app.grid = size >= 44.0;
            app.icon_size = size.clamp(48.0, 192.0);
        } else if larger {
            app.grid = true;
        }
        cx.notify();
    }

    fn file_list(&mut self, width: f32, window: &mut Window, p: &Palette, cx: &mut Context<Self>) -> Div {
        // La lista sube al cambiar de carpeta. Sin animaciones, t es 1 desde el principio.
        let t = (self.app.changed.elapsed().as_secs_f32() / (self.animation * 1.4).max(0.001)).min(1.0);
        if t < 1.0 {
            window.request_animation_frame();
        }
        let eased = 1.0 - (1.0 - t).powi(3);

        let count = self.rows.len();
        let list = if self.app.grid {
            self.app.grid_cols = ((width / (self.app.icon_size + 56.0)) as usize).max(1);
            let cols = self.app.grid_cols;
            if let Some(row) = self.app.scroll_to.take() {
                self.scroll.scroll_to_item(row / cols, ScrollStrategy::Nearest);
            }
            uniform_list("cuadricula", count.div_ceil(cols), cx.processor(|this, range, _, cx| this.grid_rows(range, cx)))
        } else {
            if let Some(row) = self.app.scroll_to.take() {
                self.scroll.scroll_to_item(row, ScrollStrategy::Nearest);
            }
            uniform_list("detalles", count, cx.processor(|this, range, _, cx| this.detail_rows(range, cx)))
        };

        let view = cx.entity().downgrade();
        let wheel = view.clone();
        let zoom = canvas(
            |_, _, _| (),
            move |bounds, _, window, _| {
                window.on_mouse_event(move |e: &ScrollEvent, phase, _, cx| {
                    // Antes de que la lista se desplace.
                    if phase.capture() && e.modifiers.control && bounds.contains(&e.position) {
                        let larger = f32::from(e.delta.pixel_delta(px(20.0)).y) > 0.0;
                        let _ = wheel.update(cx, |this, cx| this.zoom(larger, cx));
                        cx.stop_propagation();
                    }
                });
            },
        )
        .absolute()
        .size_full();

        let area = div()
            .id("lista")
            .relative()
            .flex_1()
            .min_h_0()
            .child(zoom)
            .child(list.track_scroll(&self.scroll).size_full())
            .child(div().absolute().inset_0().child(Scrollbar::vertical(&self.scroll)))
            .capture_any_mouse_down(cx.listener(|this, _, window, cx| {
                this.context = None;
                window.focus(&this.focus, cx);
            }))
            .on_click(cx.listener(|this, event: &ClickEvent, window, cx| {
                // Un clic en el hueco, debajo de lo que haya, deselecciona.
                let cell = if this.app.grid { this.app.icon_size + 58.0 } else { ROW };
                let lines = if this.app.grid {
                    this.rows.len().div_ceil(this.app.grid_cols.max(1))
                } else {
                    this.rows.len()
                };
                let state = this.scroll.0.borrow();
                let bounds = state.base_handle.bounds();
                let offset = state.base_handle.offset();
                drop(state);
                let at = event.position();
                let y = f32::from(at.y - bounds.top() - offset.y);
                let beside = this.app.grid
                    && f32::from(at.x - bounds.left()) > this.app.grid_cols as f32 * (this.app.icon_size + 56.0);
                let _ = window;
                if y > lines as f32 * cell || beside {
                    this.app.selected.clear();
                    cx.notify();
                }
            }));
        // Soltar en el hueco de la lista deja los archivos en esta carpeta.
        let here = self.app.dir();
        let area = match self.app.deep {
            Some(_) => area,
            None => area.on_drop(cx.listener(move |this, files: &DragFiles, window, cx| {
                let copy = window.modifiers().control;
                this.drop_files(files.0.clone(), here.clone(), copy, cx);
            })),
        };
        let area = area
            .context_menu(move |menu, _, cx| match view.upgrade() {
                Some(this) => this.read(cx).build_menu(menu, &view),
                None => menu,
            })
            .occlude(true);

        div()
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .px(px(12.0))
            .pt(px(8.0 + 16.0 * (1.0 - eased)))
            .when_some(self.app.error.clone(), |d, error| d.child(div().text_color(rgb(0xff453a)).child(error)))
            .when(!self.app.grid, |d| d.child(self.header(p, cx)))
            .child(area)
    }

    fn status_bar(&mut self, selected: usize, p: &Palette, cx: &mut Context<Self>) -> Div {
        let total = self.rows.len();
        let text = if self.app.loading.is_some() && total == 0 {
            "Cargando…".to_owned()
        } else if selected > 0 {
            format!("{selected} de {total} seleccionados")
        } else {
            format!("{total} elementos")
        };
        let bar = div()
            .flex()
            .flex_none()
            .items_center()
            .gap(px(12.0))
            .h(px(28.0))
            .px(px(12.0))
            .text_size(px(11.5))
            .text_color(rgb(p.dim))
            .child(text);
        let Some((_, progress)) = &self.app.job else {
            return bar;
        };
        let progress = progress.clone();
        let bytes = progress.bytes.load(Relaxed);
        let all = progress.total_bytes.load(Relaxed);
        let fraction = bytes as f32 / all.max(1) as f32;
        bar.child(
            div()
                .w(px(160.0))
                .h(px(6.0))
                .rounded(px(3.0))
                .bg(rgb(p.field))
                .child(div().w(px(160.0 * fraction.min(1.0))).h_full().rounded(px(3.0)).bg(rgb(ACCENT))),
        )
        .child(format!(
            "Copiando {} de {} archivos · {} de {}",
            progress.files.load(Relaxed),
            progress.total_files.load(Relaxed),
            format_size(bytes),
            format_size(all),
        ))
        .child(
            div()
                .id("cancelar-copia")
                .role(Role::Button)
                .px(px(8.0))
                .rounded(px(6.0))
                .bg(rgb(p.field))
                .text_color(rgb(p.text))
                .child("Cancelar")
                .on_click(cx.listener(move |_, _, _, _| progress.cancel.store(true, Relaxed))),
        )
    }

    /// Fondo oscurecido y panel que entra subiendo y sale bajando.
    fn popup(&self, id: &'static str, width: f32, opening: f32, closing: Option<f32>, p: &Palette, panel: Div) -> (Stateful<Div>, Div) {
        const DROP: f32 = 90.0;
        let (drop, opacity) = match closing {
            Some(t) => (DROP * t * t, 1.0 - t),
            // El desvanecido termina mucho antes que el movimiento.
            None => (DROP * (1.0 - opening).powi(3), (opening * 2.5).min(1.0)),
        };
        let veil = div()
            .id(id)
            .absolute()
            .top_0()
            .left_0()
            .size_full()
            .flex()
            .items_center()
            .justify_center()
            .occlude()
            .bg(gpui::black().opacity(0.39 * opacity));
        let panel = panel
            .relative()
            .top(px(drop))
            .opacity(opacity)
            .flex()
            .flex_col()
            .w(px(width))
            .p(px(18.0))
            .rounded(px(14.0))
            .bg(rgb(p.chrome))
            .border_1()
            .border_color(rgb(p.line))
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation());
        (veil, panel)
    }

    fn dialog_view(&mut self, window: &mut Window, p: &Palette, cx: &mut Context<Self>) -> Option<AnyElement> {
        let closed_at = if self.app.dialog.is_some() {
            self.app.fading = None;
            None
        } else {
            let since = self.app.fading.as_ref()?.1;
            if self.progress(since) >= 1.0 {
                self.app.fading = None;
                return None;
            }
            Some(since)
        };
        let dialog = self.app.dialog.clone().or_else(|| self.app.fading.as_ref().map(|f| f.0.clone()))?;
        let opened = *self.app.dialog_opened.get_or_insert_with(Instant::now);
        let opening = self.progress(opened);
        let closing = closed_at.map(|at| self.progress(at));
        if closing.is_some() || opening < 1.0 {
            window.request_animation_frame();
        }

        let heading = match &dialog {
            Dialog::Rename(..) => "Cambiar nombre",
            Dialog::NewFolder(_) => "Nueva carpeta",
            Dialog::BulkRename(..) => "Cambiar varios nombres",
            Dialog::Delete(_) => "Eliminar",
            Dialog::Message(_) => "Aviso",
            Dialog::Conflict(..) => "Ya existe",
            Dialog::Properties(..) => "Propiedades",
        };
        let small = |text: String| div().text_size(px(11.5)).text_color(rgb(p.dim)).child(text);
        let field = || {
            div()
                .flex()
                .items_center()
                .h(px(34.0))
                .px(px(4.0))
                .rounded(px(8.0))
                .bg(rgb(p.field))
                .child(Input::new(&self.name).appearance(false))
        };
        let mut body = div().flex().flex_col().gap(px(8.0)).pt(px(8.0));
        match &dialog {
            Dialog::Rename(..) | Dialog::NewFolder(_) => body = body.child(field()),
            Dialog::BulkRename(paths, pattern) => {
                body = body.child(field()).child(small("{n} es el número y {nombre} el nombre actual.".into()));
                for (old, new) in ops::bulk_names(&paths[..paths.len().min(3)], pattern) {
                    body = body.child(div().truncate().child(format!("{}  →  {new}", title(&old))));
                }
                body = body.child(small(format!("{} elementos", paths.len())));
            }
            Dialog::Delete(paths) => {
                let what = match paths.as_slice() {
                    [one] => format!("«{}»", title(one)),
                    many => format!("{} elementos", many.len()),
                };
                body = body
                    .child(div().child(format!("¿Mover {what} a la papelera?")))
                    .child(small("En discos sin papelera (USB o red) puede borrarse para siempre.".into()));
            }
            Dialog::Message(text) => {
                body = body.child(div().id("aviso").max_h(px(260.0)).overflow_y_scroll().child(text.clone()));
            }
            Dialog::Conflict(_, dir, _, clashes) => {
                let mut choices = div().flex().gap(px(8.0)).pt(px(6.0));
                for (id, label, policy) in [
                    ("reemplazar", "Reemplazar", Policy::Replace),
                    ("ambos", "Conservar ambos", Policy::KeepBoth),
                    ("omitir", "Omitir", Policy::Skip),
                ] {
                    choices = choices.child(pill(id, label, p.field, p.text).on_click(cx.listener(
                        move |this, _, _, cx| {
                            this.app.resolve(false, Some(policy));
                            cx.notify();
                        },
                    )));
                }
                body = body
                    .child(div().child(format!("{clashes} elementos ya existen en «{}».", title(dir))))
                    .child(small(
                        "Lo reemplazado va a la papelera (en USB o red puede borrarse para \
                         siempre). Las carpetas se reemplazan enteras, no se combinan."
                            .into(),
                    ))
                    .child(choices);
            }
            Dialog::Properties(path, progress) => {
                let meta = fs::metadata(path).ok();
                let size = progress.total_bytes.load(Relaxed);
                let mut lines = vec![
                    ("Nombre", title(path)),
                    ("Ruta", path.display().to_string()),
                    ("Tamaño", format!("{} ({size} bytes)", format_size(size))),
                ];
                if let Some(meta) = &meta {
                    if meta.is_dir() {
                        lines.push(("Archivos", progress.total_files.load(Relaxed).to_string()));
                    }
                    lines.push(("Creado", format_date(meta.created().ok())));
                    lines.push(("Modificado", format_date(meta.modified().ok())));
                    let readonly = if meta.permissions().readonly() { "Sí" } else { "No" };
                    lines.push(("Solo lectura", readonly.to_owned()));
                }
                for (key, value) in lines {
                    body = body.child(
                        div()
                            .flex()
                            .gap(px(12.0))
                            .child(div().flex_none().w(px(96.0)).text_color(rgb(p.dim)).child(key))
                            .child(div().flex_1().min_w_0().child(value)),
                    );
                }
            }
        }
        // Como en Apple: la acción principal, a la derecha.
        let mut buttons = div().flex().justify_end().gap(px(8.0)).pt(px(14.0));
        if !matches!(dialog, Dialog::Message(_) | Dialog::Properties(..)) {
            buttons = buttons.child(pill("cancelar", "Cancelar", p.field, p.text).on_click(cx.listener(
                |this, _, _, cx| {
                    this.app.resolve(false, None);
                    cx.notify();
                },
            )));
        }
        if !matches!(dialog, Dialog::Conflict(..)) {
            buttons = buttons.child(pill("aceptar", "Aceptar", ACCENT, 0xffffff).on_click(cx.listener(
                |this, _, _, cx| {
                    this.app.resolve(true, None);
                    cx.notify();
                },
            )));
        }
        let panel = div()
            .child(div().text_size(px(17.0)).font_weight(FontWeight::SEMIBOLD).child(heading))
            .child(body)
            .child(buttons);
        let (veil, panel) = self.popup("velo-dialogo", 420.0, opening, closing, p, panel);
        let veil = veil
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _, _, cx| {
                    this.app.resolve(false, None);
                    cx.notify();
                }),
            )
            .child(panel);
        Some(veil.into_any_element())
    }

    fn quick_view(&mut self, window: &mut Window, p: &Palette, cx: &mut Context<Self>) -> Option<AnyElement> {
        let closing = self.app.quick.as_ref()?.closing.map(|since| self.progress(since));
        if closing.is_some_and(|t| t >= 1.0) {
            self.app.drop_quick();
            return None;
        }
        // Al moverse con las flechas, la vista sigue a la selección.
        if let [one] = &self.app.targets()[..]
            && closing.is_none()
            && self.app.quick.as_ref().is_some_and(|q| &q.path != one)
        {
            self.app.show_quick();
        }
        let viewport = window.viewport_size();
        let (vw, vh) = (f32::from(viewport.width), f32::from(viewport.height));
        let (aw, ah) = ((vw * 0.75).round(), (vh * 0.75).round());
        let content = ah - 40.0;
        let scale = window.scale_factor();
        let parent = match HasWindowHandle::window_handle(window).map(|h| h.as_raw()) {
            Ok(RawWindowHandle::Win32(handle)) => handle.hwnd.get(),
            _ => 0,
        };
        let opening = self.progress(self.app.quick.as_ref()?.opened);
        if closing.is_some() || opening < 1.0 {
            window.request_animation_frame();
        }
        // La ventana del vídeo no se puede desvanecer: aparece al acabar de entrar y se va antes.
        let settled = closing.is_none() && opening >= 1.0;

        let quick = self.app.quick.as_mut()?;
        let path = quick.path.clone();
        let web = path.extension().is_some_and(|e| {
            e.eq_ignore_ascii_case("html") || e.eq_ignore_ascii_case("htm")
        }) && path.is_file();
        let mut head = div()
            .flex()
            .flex_none()
            .items_center()
            .gap(px(12.0))
            .h(px(30.0))
            .mb(px(8.0))
            .child(div().min_w_0().truncate().text_size(px(15.0)).font_weight(FontWeight::SEMIBOLD).child(title(&path)));
        if web {
            let target = path.clone();
            head = head.child(pill("navegador", "Abrir en el navegador", p.field, p.text).flex_none().on_click(
                move |_, _, _| {
                    // Si falla, la vista previa sigue abierta.
                    let _ = opener::open(&target);
                },
            ));
        }
        let fit = |image: &Arc<RenderImage>, max_w: f32, max_h: f32| {
            let full = image.size(0);
            let (w, h) = (u32::from(full.width) as f32, u32::from(full.height) as f32);
            let k = (max_w / w).min(max_h / h).min(1.0);
            img(image.clone()).w(px(w * k)).h(px(h * k))
        };
        let body = div().flex().flex_col().items_center().justify_center().w(px(aw)).h(px(content));
        let message = |text: &'static str| div().text_color(rgb(p.dim)).child(text).into_any_element();
        let mut ended = false;
        let inner: AnyElement = match &mut quick.shown {
            Shown::Loading => message("Cargando…"),
            Shown::Nothing(why) => message(why),
            Shown::Frames(image) => fit(image, aw, content).id("animacion").into_any_element(),
            Shown::Pages(pages) => match pages.as_slice() {
                [one] => fit(one, aw, content).rounded(px(8.0)).into_any_element(),
                many => {
                    let mut list = div()
                        .id(SharedString::from(path.display().to_string()))
                        .flex()
                        .flex_col()
                        .items_center()
                        .gap(px(10.0))
                        .size_full()
                        .overflow_y_scroll();
                    for page in many {
                        list = list.child(fit(page, aw, f32::MAX).flex_none());
                    }
                    list.into_any_element()
                }
            },
            Shown::Text(text) => div()
                .id(SharedString::from(path.display().to_string()))
                .size_full()
                .overflow_y_scroll()
                .font_family("Consolas")
                .text_size(px(12.5))
                .child(SharedString::from(text.clone()))
                .into_any_element(),
            Shown::Media(file, player) => {
                // El panel va centrado, así que la posición del vídeo se calcula.
                // shortcut: se supone el panel centrado con sus medidas fijas; medirlo si cambia.
                let left = (vw - (aw + 38.0)) / 2.0 + 19.0;
                let top = (vh - (ah + 36.0)) / 2.0 + 19.0 + 38.0;
                let video_h = content - 52.0;
                let place = [left, top, aw, video_h].map(|v| (v * scale).round() as i32);
                match player {
                    Some(player) => player.place(place),
                    None => *player = player::Player::start(parent, place, file),
                }
                match player {
                    Some(player) => {
                        let showing = player.show(settled);
                        ended = player.finished();
                        // La barra avanza y el estado de mpv cambia sin avisar.
                        window.request_animation_frame();
                        media(player, showing, left, aw, video_h, p, cx)
                    }
                    None => message("No se pudo iniciar mpv"),
                }
            }
        };
        if ended {
            self.app.close_quick();
        }
        let panel = div().child(head).child(body.child(inner));
        let (veil, panel) = self.popup("velo-vista", aw + 38.0, opening, closing, p, panel);
        let release = |this: &mut Self, _: &gpui::MouseUpEvent, _: &mut Window, cx: &mut Context<Self>| {
            if this.seeking.take().is_some()
                && let Some(Shown::Media(_, Some(player))) = this.app.quick.as_ref().map(|q| &q.shown)
            {
                player.grab(false);
                cx.notify();
            }
        };
        let veil = veil
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _, _, cx| {
                    this.app.close_quick();
                    cx.notify();
                }),
            )
            .on_mouse_move(cx.listener(|this, e: &gpui::MouseMoveEvent, _, _| this.seek_to(f32::from(e.position.x))))
            .on_mouse_up(MouseButton::Left, cx.listener(release))
            .on_mouse_up_out(MouseButton::Left, cx.listener(release))
            .child(panel);
        Some(veil.into_any_element())
    }

    /// Lleva el vídeo al punto de la barra que está en `x`.
    fn seek_to(&mut self, x: f32) {
        if let Some((left, width)) = self.seeking
            && let Some(Shown::Media(_, Some(player))) = self.app.quick.as_ref().map(|q| &q.shown)
        {
            let part = ((x - left) / width).clamp(0.0, 1.0);
            player.seek(f64::from(part) * player.state().duration);
        }
    }
}

/// Vídeo y barra del reproductor: pausa, línea de tiempo y sonido. Pulsar el vídeo también pausa.
fn media(
    player: &player::Player,
    showing: bool,
    left: f32,
    width: f32,
    video_h: f32,
    p: &Palette,
    cx: &mut Context<Explorer>,
) -> AnyElement {
    const BUTTON: f32 = 36.0;
    const CLOCK: f32 = 60.0;
    const GAP: f32 = 14.0;
    let now = player.state();
    let track = (width - 2.0 * (BUTTON + CLOCK) - 4.0 * GAP).max(60.0);
    let start = left + BUTTON + CLOCK + 2.0 * GAP;
    let part = (now.time / now.duration.max(0.001)).clamp(0.0, 1.0) as f32;

    fn with_player(this: &mut Explorer, act: impl FnOnce(&player::Player)) {
        if let Some(Shown::Media(_, Some(player))) = this.app.quick.as_ref().map(|q| &q.shown) {
            act(player);
        }
    }
    let round = |id: &'static str, icon: Lucide, tip: &'static str| {
        icon_button(id, icon, tip, true, p).size(px(BUTTON)).rounded(px(BUTTON / 2.0))
    };
    let time = |seconds| {
        div().flex_none().w(px(CLOCK)).text_center().text_size(px(12.5)).text_color(rgb(p.dim)).child(clock(seconds))
    };
    let video = div()
        .id("video")
        .w(px(width))
        .h(px(video_h))
        .flex()
        .items_center()
        .justify_center()
        .when(!showing, |v| {
            v.bg(gpui::black())
                .text_color(rgb(0x98989f))
                .when(!now.ready, |v| v.child("Cargando…"))
        })
        .on_click(cx.listener(|this, _, _, _| with_player(this, player::Player::toggle)));
    let line = |w: f32, color: u32| {
        div().absolute().top(px(9.5)).left_0().w(px(w)).h(px(5.0)).rounded(px(2.5)).bg(rgb(color))
    };
    let timeline = div()
        .id("linea")
        .role(Role::Slider)
        .aria_label("Posición")
        .relative()
        .flex_none()
        .w(px(track))
        .h(px(24.0))
        .child(line(track, p.selected))
        .child(line(track * part, ACCENT))
        .child(
            div()
                .absolute()
                .top(px(5.0))
                .left(px(track * part - 7.0))
                .size(px(14.0))
                .rounded(px(7.0))
                .bg(rgb(0xffffff)),
        )
        .on_mouse_down(
            MouseButton::Left,
            cx.listener(move |this, e: &gpui::MouseDownEvent, _, cx| {
                this.seeking = Some((start, track));
                with_player(this, |player| player.grab(true));
                this.seek_to(f32::from(e.position.x));
                cx.notify();
            }),
        );
    let play = if now.paused { Lucide::Play } else { Lucide::Pause };
    let sound = if now.muted { Lucide::VolumeX } else { Lucide::Volume2 };
    div()
        .flex()
        .flex_col()
        .child(video)
        .child(
            div()
                .flex()
                .items_center()
                .gap(px(GAP))
                .pt(px(12.0))
                .h(px(52.0))
                .child(
                    round("reproducir", play, "Reproducir o pausar")
                        .on_click(cx.listener(|this, _, _, _| with_player(this, player::Player::toggle))),
                )
                .child(time(now.time))
                .child(timeline)
                .child(time(now.duration))
                .child(
                    round("silencio", sound, "Silenciar")
                        .on_click(cx.listener(|this, _, _, _| with_player(this, player::Player::mute))),
                ),
        )
        .into_any_element()
}

impl Render for Explorer {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if let Some((_, since)) = &self.app.leaving {
            if self.animation == 0.0 || since.elapsed().as_secs_f32() >= SLIDE + COLLAPSE {
                self.app.finish_delete();
            } else {
                window.request_animation_frame();
            }
        }
        if let Some(text) = self.app.copy_text.take() {
            cx.write_to_clipboard(ClipboardItem::new_string(text));
        }
        if std::mem::take(&mut self.app.quit) && self.may_close(window) {
            window.remove_window();
        }

        // Los campos de texto.
        if std::mem::take(&mut self.app.clear_search) {
            self.search.update(cx, |s, cx| s.set_value("", window, cx));
        }
        if std::mem::take(&mut self.app.address_stale) {
            let dir = self.app.dir().display().to_string();
            self.address.update(cx, |s, cx| s.set_value(dir, window, cx));
        }
        if std::mem::take(&mut self.app.focus_address) {
            self.address.update(cx, |s, cx| s.focus(window, cx));
            window.dispatch_action(Box::new(SelectAll), cx);
        }
        if self.app.dialog.is_some() && self.app.dialog_opened.is_none() {
            self.app.dialog_opened = Some(Instant::now());
            match &self.app.dialog {
                Some(Dialog::Rename(_, text) | Dialog::NewFolder(text) | Dialog::BulkRename(_, text)) => {
                    let text = text.clone();
                    self.name.update(cx, |s, cx| {
                        s.set_value(text, window, cx);
                        s.focus(window, cx);
                    });
                    window.dispatch_action(Box::new(SelectAll), cx);
                    self.dialog_focused = true;
                }
                _ => window.focus(&self.focus, cx),
            }
        } else if self.app.dialog.is_none() && std::mem::take(&mut self.dialog_focused) {
            window.focus(&self.focus, cx);
        }

        // Mientras se copia o se cuenta, la pantalla se pone al día cinco veces por segundo.
        let counting = self.app.job.is_some() || matches!(self.app.dialog, Some(Dialog::Properties(..)));
        if counting && !self.ticking {
            self.ticking = true;
            cx.spawn(async move |this, cx| {
                cx.background_executor().timer(Duration::from_millis(200)).await;
                let _ = this.update(cx, |this, cx| {
                    this.ticking = false;
                    cx.notify();
                });
            })
            .detach();
        }

        self.rows = self.app.visible();
        let selected = self.app.targets().len();
        let p = theme::palette(self.dark);
        let width = f32::from(window.viewport_size().width);
        let title_bar = self.title_bar(width, window, &p, cx);
        let top_bar = self.top_bar(width, selected, &p, cx);
        let sidebar = self.sidebar(&p, cx);
        let list = self.file_list(width - SIDEBAR - 24.0, window, &p, cx);
        let status = self.status_bar(selected, &p, cx);
        let quick = self.quick_view(window, &p, cx);
        let dialog = self.dialog_view(window, &p, cx);
        for image in self.app.garbage.drain(..) {
            // Libera la textura; si no estaba subida, no hay nada que hacer.
            let _ = window.drop_image(image);
        }

        div()
            .id("explorador")
            .track_focus(&self.focus)
            .relative()
            .flex()
            .flex_col()
            .size_full()
            .font_family(Cow::Borrowed("Inter"))
            .text_size(px(13.5))
            .bg(rgb(p.surface))
            .text_color(rgb(p.text))
            // Sin marco de Windows la ventana se confunde con el fondo.
            .when(!window.is_maximized(), |d| d.border_1().border_color(rgb(p.line)))
            .on_key_down(cx.listener(Self::key))
            // Escape en un campo de texto.
            .capture_action(cx.listener(|this, _: &Escape, window, cx| {
                if this.app.dialog.is_some() {
                    this.app.resolve(false, None);
                } else {
                    this.app.editing_address = false;
                    this.app.address_stale = true;
                    window.focus(&this.focus, cx);
                }
                cx.notify();
            }))
            // Archivos soltados desde otro programa: se copian a la carpeta actual.
            .on_drop(cx.listener(|this, files: &ExternalPaths, _, cx| {
                if this.app.dialog.is_none() {
                    let dir = this.app.dir();
                    this.drop_files(files.0.to_vec(), dir, true, cx);
                }
            }))
            .child(title_bar)
            .child(top_bar)
            .child(div().flex().flex_1().min_h_0().child(sidebar).child(
                div().flex().flex_col().flex_1().min_w_0().child(list).child(status),
            ))
            .children(quick)
            .children(dialog)
    }
}
