//! La interfaz, dibujada con GPUI. La lógica está en `main.rs`.

use std::{
    rc::Rc,borrow::Cow, sync::atomic::Ordering::Relaxed};

use futures::{StreamExt as _, channel::mpsc::unbounded};
use gpui::{
    AnyElement, App as Gpui, Bounds, ClickEvent, ClipboardItem, Context, Div, DragMoveEvent, Empty,
    Entity, ExternalPaths, FocusHandle, FontWeight, KeyDownEvent, MouseButton, Pixels, Point, Role,
    ScrollStrategy, ScrollEvent, SharedString, Stateful, Subscription, TitlebarOptions,
    UniformListScrollHandle, WeakEntity, Window, WindowBounds, WindowControlArea, WindowOptions,
    canvas, div, img, point, prelude::*, px, rgb, size, uniform_list,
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

mod settings;
use theme::{Palette, lucide};

const ROW: f32 = 34.0;
/// Margen a los lados de la lista. También responde: desde ahí se selecciona con el recuadro.
const EDGE: f32 = 12.0;

/// Un título de grupo intercalado en la lista: en qué línea va, delante de qué fila y qué dice.
struct Header {
    line: usize,
    row: usize,
    label: SharedString,
}

/// Qué hay en la línea `line`: un título (`Ok`, su número) o una fila (`Err`, su número).
fn line_at(headers: &[Header], line: usize) -> Result<usize, usize> {
    headers.binary_search_by_key(&line, |h| h.line).map_err(|before| line - before)
}

fn line_of(headers: &[Header], row: usize) -> usize {
    row + headers.partition_point(|h| h.row <= row)
}
const SIDEBAR: f32 = 216.0;

/// Una pestaña que se arrastra para cambiarla de sitio o sacarla a otra ventana.
#[derive(Clone)]
struct DragTab(usize);

/// Lo que se arrastra dentro del explorador.
#[derive(Clone)]
struct DragFiles(Rc<[PathBuf]>);

/// La marca de OneDrive: nube (solo en la nube), visto (descargado) o doble visto (siempre en este equipo).
fn cloud_mark(state: cloud::State, over: Option<u32>, p: &Palette) -> Div {
    let (icon, color) = match state {
        cloud::State::Online => (Lucide::Cloud, p.accent_text),
        cloud::State::Local => (Lucide::CircleCheck, p.dim),
        cloud::State::Pinned => (Lucide::CircleCheckBig, p.accent_text),
    };
    lucide(icon, 13.0).flex_none().text_color(rgb(over.unwrap_or(color)))
}

/// El punto de color de una etiqueta.
fn tag_dot(tag: usize) -> Div {
    div().flex_none().size(px(8.0)).rounded(px(4.0)).bg(rgb(tags::COLORS[tag].1))
}

/// Recuadro de selección: se arrastra desde el hueco de la lista.
#[derive(Clone)]
struct DragMarquee;

struct Marquee {
    slot: usize,
    /// Esquina donde empezó, en coordenadas del contenido; se sabe al pintar el primer fotograma.
    start: Option<(f32, f32)>,
    /// Lo que ya estaba seleccionado (con Ctrl).
    base: HashSet<PathBuf>,
}

/// Las posiciones (en orden de pantalla) que toca el recuadro de `a` a `b`, en una rejilla de `cols`
/// columnas con celdas de tamaño `cell` separadas por `gap`.
fn swept(a: (f32, f32), b: (f32, f32), count: usize, cols: usize, cell: (f32, f32), gap: f32) -> Vec<usize> {
    let (left, right) = (a.0.min(b.0), a.0.max(b.0));
    let (top, bottom) = (a.1.min(b.1), a.1.max(b.1));
    (0..count)
        .filter(|i| {
            let x = (i % cols) as f32 * (cell.0 + gap);
            let y = (i / cols) as f32 * (cell.1 + gap);
            left < x + cell.0 && right > x && top < y + cell.1 && bottom > y
        })
        .collect()
}

/// Segundos que tardan en deslizarse los favoritos al reordenarlos.
const REORDER: f32 = 0.2;


/// Un panel de la vista dividida que se arrastra (por su cabecera) para cambiarlo de lado.
#[derive(Clone)]
struct DragPane(usize);

/// El divisor entre los dos paneles, que se arrastra para repartir el ancho.
#[derive(Clone)]
struct DragSplit;

/// Ancho del divisor entre paneles.
const DIVIDER: f32 = 7.0;

/// Las columnas de la lista que caben en un panel, con su ancho.
struct Columns {
    name: f32,
    date: Option<f32>,
    kind: Option<f32>,
    size: bool,
}

/// Borde de columna que se arrastra.
#[derive(Clone)]
/// (columna, panel de origen): con la vista dividida hay dos cabeceras y solo debe responder la del arrastre.
struct Resize(usize, usize);

/// La etiqueta que sigue al puntero mientras se arrastra.
struct Ghost {
    what: String,
    at: Point<Pixels>,
    /// Sin "Mover"/"Copiar" delante (al reordenar favoritos).
    plain: bool,
}

/// Un favorito del panel lateral que se arrastra para reordenarlo.
#[derive(Clone)]
struct DragFavorite(PathBuf);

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
                .child(match self.plain {
                    true => self.what.clone(),
                    false => format!("{verb} {}", self.what),
                }),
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
    /// El desplazamiento del panel que no está activo (se intercambia con `scroll`).
    scroll_other: UniformListScrollHandle,
    /// Los paneles de la vista dividida van intercambiados (el de la ranura 1 a la izquierda).
    flipped: bool,
    /// El favorito de la barra lateral cuyo menú contextual está abierto: se pinta como en hover mientras tanto.
    sidebar_menu: Option<PathBuf>,
    /// Lo mismo para las tarjetas de "Este equipo" (aparte, para no resaltar también el panel lateral).
    card_menu: Option<PathBuf>,
    /// Parte del ancho que se lleva el panel de la izquierda (de 0,2 a 0,8).
    split_ratio: f32,
    /// Cuándo empezó a cerrarse un panel: el otro se expande mientras tanto.
    closing: Option<Instant>,
    /// Índices de las entradas visibles en este fotograma.
    rows: Vec<usize>,
    /// Los títulos de grupo del panel que se dibuja (vacío sin agrupar).
    headers: Vec<Header>,
    /// Pestaña sobre la que se pulsó, por si se suelta fuera de la ventana.
    tab_pressed: Option<usize>,
    /// Lo seleccionado y visible en este fotograma, compartido: cada fila seleccionada lo lleva al arrastrarse.
    targets: Rc<[PathBuf]>,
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
    /// La tarjeta del trabajo en curso está plegada.
    job_collapsed: bool,
    /// Último clic sobre una fila, para reconocer el doble clic.
    last_click: Option<(PathBuf, Instant)>,
    /// Estado de la pantalla de Configuración.
    settings: settings::State,
    /// Archivos de un arrastre interno en curso, para sacarlos a otros programas.
    dragging: Option<Vec<PathBuf>>,
    /// Dónde se pulsó por última vez en una lista (en la ventana).
    press: Point<Pixels>,
    marquee: Option<Marquee>,
    _subscriptions: Vec<Subscription>,
}

fn state_file() -> PathBuf {
    let base = std::env::var_os("APPDATA").map_or_else(std::env::temp_dir, PathBuf::from);
    base.join(r"Talis Files\estado.txt")
}

/// Una ventana sacada de otra (`--solo`) se abre un poco corrida, para que no la tape del todo.
fn cascaded(bounds: WindowBounds) -> WindowBounds {
    match bounds {
        WindowBounds::Windowed(mut b) if std::env::args().any(|a| a == "--solo") => {
            b.origin += point(px(40.0), px(40.0));
            WindowBounds::Windowed(b)
        }
        other => other,
    }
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
    gpui_platform::application().with_assets(gpui_kit_assets::Assets).run(|cx: &mut Gpui| {
        gpui_component::init(cx);
        theme::load_fonts(cx);
        let saved = fs::read_to_string(state_file()).unwrap_or_default();
        let options = WindowOptions {
            window_bounds: Some(saved_bounds(&saved).map(cascaded).unwrap_or_else(|| {
                WindowBounds::Windowed(Bounds::centered(None, size(px(1100.0), px(700.0)), cx))
            })),
            // La barra de título va en la fila de pestañas.
            titlebar: Some(TitlebarOptions {
                title: Some("Talis Files".into()),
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
fn icon_button(id: impl Into<gpui::ElementId>, icon: Lucide, tip: impl Into<SharedString>, enabled: bool, p: &Palette) -> Stateful<Div> {
    let hover = rgb(p.hover);
    let tip: SharedString = tip.into();
    let shown = tip.clone();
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
        .tooltip(move |window, cx| Tooltip::new(shown.clone()).build(window, cx))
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

/// Una orden del menú de Windows: icono de 15 px y 8 de separación (medido: así su texto alinea con el de
/// las filas con submenú, cuyo texto se desplaza con espacios porque no admiten icono). Sin icono deja el hueco.
fn shell_item(view: &WeakEntity<Explorer>, label: &str, enabled: bool, id: u32, icon: Option<shellmenu::Icon>) -> PopupMenuItem {
    let view = view.clone();
    let label: SharedString = label.to_owned().into();
    PopupMenuItem::element(move |_, _| {
        let picture = match &icon {
            Some(icon) => img(icon.0.clone()).size(px(15.0)).flex_none().into_any_element(),
            None => div().size(px(15.0)).flex_none().into_any_element(),
        };
        div().flex().items_center().w_full().gap(px(8.0)).py(px(3.0)).child(picture).child(label.clone())
    })
    .icon(no_column())
    .disabled(!enabled)
    .on_click(move |_, _, cx| {
        let _ = view.update(cx, |this, cx| this.act(Action::ShellInvoke(id), cx));
    })
}

// Los dibujos de Lucide para los desplegables: la librería solo pinta en ellos SVG, y el paquete de iconos
// que se incluye no los trae.
const IMAGE_ICON: &[u8] = br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><rect width="18" height="18" x="3" y="3" rx="2" ry="2"/><circle cx="9" cy="9" r="2"/><path d="m21 15-3.086-3.086a2 2 0 0 0-2.828 0L6 21"/></svg>"#;
const ARCHIVE_ICON: &[u8] = br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><rect width="20" height="5" x="2" y="3" rx="1"/><path d="M4 8v11a2 2 0 0 0 2 2h12a2 2 0 0 0 2-2V8"/><path d="M10 12h4"/></svg>"#;
const GROUP_ICON: &[u8] = br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><path d="M12.83 2.18a2 2 0 0 0-1.66 0L2.6 6.08a1 1 0 0 0 0 1.83l8.58 3.91a2 2 0 0 0 1.66 0l8.58-3.9a1 1 0 0 0 0-1.83z"/><path d="M2 12a1 1 0 0 0 .58.91l8.6 3.91a2 2 0 0 0 1.65 0l8.58-3.9A1 1 0 0 0 22 12"/><path d="M2 17a1 1 0 0 0 .58.91l8.6 3.91a2 2 0 0 0 1.65 0l8.58-3.9A1 1 0 0 0 22 17"/></svg>"#;
const TAG_ICON: &[u8] = br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><path d="M12.586 2.586A2 2 0 0 0 11.172 2H4a2 2 0 0 0-2 2v7.172a2 2 0 0 0 .586 1.414l8.704 8.704a2.426 2.426 0 0 0 3.42 0l6.58-6.58a2.426 2.426 0 0 0 0-3.42z"/><circle cx="7.5" cy="7.5" r=".5" fill="currentColor"/></svg>"#;

/// Las filas de desplegable las dibuja la librería con un alto fijo (26 px), menor que el de las nuestras
/// (32). Respeta el tamaño de un icono que se le dé, así que se le pone uno invisible de 32 de alto y
/// ancho cero. Las demás filas llevan `no_column` para que la columna de iconos que la librería reserva
/// no ocupe nada y todo quede pegado a la izquierda.
fn tall_icon() -> gpui_component::Icon {
    gpui_component::Icon::empty().w(px(0.0)).h(px(32.0))
}

fn no_column() -> gpui_component::Icon {
    gpui_component::Icon::empty().w(px(0.0)).h(px(0.0))
}

/// Pinta las órdenes de Windows en nuestro menú, con sus submenús.
fn shell_items(mut menu: PopupMenu, items: &[shellmenu::Entry], view: &WeakEntity<Explorer>, window: &mut Window, cx: &mut Context<PopupMenu>) -> PopupMenu {
    for entry in items {
        menu = match entry {
            shellmenu::Entry::Separator => menu.separator(),
            shellmenu::Entry::Command { id, label, enabled, icon } => menu.item(shell_item(view, label, *enabled, *id, icon.clone())),
            shellmenu::Entry::Submenu { label, items, .. } => {
                let (items, view) = (items.clone(), view.clone());
                menu.submenu_with_icon(Some(tall_icon()), indented(label), window, cx, move |m, w, c| shell_items(m, &items, &view, w, c))
            }
        };
    }
    menu
}

/// El texto de un submenú no admite icono: dos espacios eme (2 x 13,5 px) equivalen a los 27 px del
/// icono y su separación, y así alinea con las demás filas.
fn indented(label: &str) -> String {
    format!("\u{2003}\u{2003}\u{2009}{label}")
}

/// Icono de Lucide por su nombre ("terminal", "git-branch"...); uno genérico si no existe.
fn animation_for(config: &config::Config) -> f32 {
    let on = match config.general.animations {
        config::Animations::On => true,
        config::Animations::Off => false,
        config::Animations::Auto => theme::animations_enabled(),
    };
    if on { 0.18 } else { 0.0 }
}

/// 1234567 -> "1.234.567".
fn thousands(n: usize) -> String {
    let digits = n.to_string();
    let mut out = String::new();
    for (i, c) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i) % 3 == 0 {
            out.push('.');
        }
        out.push(c);
    }
    out
}

fn icon_by_name(name: &str) -> Lucide {
    Lucide::try_from(name.trim()).unwrap_or(Lucide::Terminal)
}

/// Icono y texto de una acción de serie, para el menú y la barra.
fn builtin_meta(id: &str) -> Option<(Lucide, &'static str)> {
    use Lucide as L;
    Some(match id {
        "open" => (L::FolderOpen, "Abrir"),
        "open_in_tab" => (L::SquarePlus, "Abrir en pestaña nueva"),
        "open_with" => (L::AppWindow, "Abrir con…"),
        "pin" | "pin_here" => (L::Pin, "Fijar en favoritos"),
        "unpin" => (L::PinOff, "Quitar de favoritos"),
        "cut" => (L::Scissors, "Cortar"),
        "copy" => (L::Copy, "Copiar"),
        "paste" => (L::ClipboardPaste, "Pegar"),
        "compress" => (L::Archive, "Comprimir en ZIP"),
        "extract" => (L::PackageOpen, "Extraer aquí"),
        "copy_path" => (L::Link, "Copiar ruta"),
        "rename" => (L::PenLine, "Cambiar nombre"),
        "delete" => (L::Trash2, "Eliminar"),
        "properties" | "folder_properties" => (L::Info, "Propiedades"),
        "new_folder" => (L::FolderPlus, "Nueva carpeta"),
        "undo" => (L::Undo2, "Deshacer"),
        "select_all" => (L::CopyCheck, "Seleccionar todo"),
        "reload" => (L::RotateCw, "Actualizar"),
        "back" => (L::ChevronLeft, "Atrás"),
        "forward" => (L::ChevronRight, "Adelante"),
        "up" => (L::ChevronUp, "Subir"),
        "edit_address" => (L::TextCursorInput, "Escribir la ruta"),
        "new_tab" => (L::Plus, "Pestaña nueva"),
        "close_tab" => (L::X, "Cerrar pestaña"),
        "toggle_hidden" => (L::EyeOff, "Ver u ocultar archivos ocultos"),
        "toggle_view" => (L::LayoutGrid, "Cambiar de vista"),
        "settings" => (L::Settings, "Configuración"),
        "preview" => (L::Eye, "Vista previa"),
        "deep_search" => (L::Search, "Buscar en subcarpetas"),
        "search_everywhere" => (L::HardDrive, "Buscar en todo el equipo"),
        "split_view" => (L::Columns2, "Vista dividida"),
        _ => return None,
    })
}

/// Una fila del menú contextual ya resuelta, lista para pintar con la ventana en la mano.
enum MenuPart {
    Separator,
    /// Icono, texto, atajo, acción y, si es destructiva, su color.
    Entry(Lucide, SharedString, SharedString, Action, Option<u32>),
    /// Un desplegable propio y, si lleva, su icono (el dibujo en SVG).
    Group(SharedString, Option<&'static [u8]>, Vec<MenuPart>),
    Windows(Vec<shellmenu::Entry>),
    /// Entradas de Windows puestas directamente en el menú (el "Nuevo ▸" del hueco).
    Shell(Vec<shellmenu::Entry>),
}

/// Clic derecho en una unidad: lo propio (abrir y fijar) y debajo lo que ofrece Windows para ella.
fn drive_menu(menu: PopupMenu, view: &WeakEntity<Explorer>, root: &Path, window: &mut Window, cx: &mut Context<PopupMenu>) -> PopupMenu {
    let Some(this) = view.upgrade() else {
        return menu;
    };
    let app = &this.read(cx).app;
    let entry = |icon, label: &'static str, action| MenuPart::Entry(icon, label.into(), SharedString::default(), action, None);
    let root = root.to_owned();
    let mut parts = vec![
        entry(Lucide::FolderOpen, "Abrir", Action::Go(root.clone())),
        entry(Lucide::SquarePlus, "Abrir en pestaña nueva", Action::OpenInTab(root.clone())),
        entry(Lucide::AppWindow, "Abrir en ventana nueva", Action::OpenInWindow(root.clone())),
        match app.favorites.contains(&root) {
            true => entry(Lucide::PinOff, "Quitar de favoritos", Action::Unpin(root)),
            false => entry(Lucide::Pin, "Fijar en favoritos", Action::Pin(root)),
        },
        MenuPart::Separator,
    ];
    parts.push(MenuPart::Shell(app.shell_items.clone()));
    let height = window.viewport_size().height * 0.85;
    assemble(menu.min_w(px(230.0)).max_h(height), parts, view, window, cx)
}

/// Desde qué tramo de la ruta se muestra para que quepa en `room` píxeles. El último sale siempre.
fn first_crumb(labels: &[String], room: f32) -> usize {
    // Ancho por lo alto: texto, márgenes y la flecha que lo precede.
    let wide = |label: &String| (label.chars().count() as f32 * 8.0 + 20.0).min(220.0) + 26.0;
    // Reserva para el tramo "…".
    let mut used = 50.0;
    let mut first = labels.len().saturating_sub(1);
    for (i, label) in labels.iter().enumerate().rev() {
        used += wide(label);
        if used > room {
            break;
        }
        first = i;
    }
    first
}

#[cfg(test)]
mod tests {
    #[test]
    fn los_titulos_de_grupo_no_descuadran_las_filas() {
        // Dos grupos: filas 0-1 y 2-4.
        let header = |line, row| Header { line, row, label: "".into() };
        let headers = [header(0, 0), header(3, 2)];
        let lines: Vec<_> = (0..7).map(|line| line_at(&headers, line)).collect();
        assert_eq!(lines, [Ok(0), Err(0), Err(1), Ok(1), Err(2), Err(3), Err(4)]);
        assert_eq!([0, 1, 2, 4].map(|row| line_of(&headers, row)), [1, 2, 4, 6]);
    }

    use super::*;

    #[test]
    fn el_recuadro_coge_lo_que_toca() {
        // Lista: de mitad de la segunda fila a mitad de la tercera, arrastrando hacia arriba.
        assert_eq!(swept((500.0, 75.0), (300.0, 45.0), 10, 1, (800.0, 30.0), 0.0), [1, 2]);
        // Cuadrícula de 3 columnas: las dos primeras de las dos primeras líneas.
        assert_eq!(swept((10.0, 10.0), (150.0, 150.0), 8, 3, (100.0, 100.0), 4.0), [0, 1, 3, 4]);
        // En el hueco entre celdas o debajo de la última no hay nada.
        assert!(swept((101.0, 0.0), (103.0, 90.0), 8, 3, (100.0, 100.0), 4.0).is_empty());
        assert!(swept((0.0, 400.0), (300.0, 500.0), 8, 3, (100.0, 100.0), 4.0).is_empty());
    }

    #[test]
    fn la_ruta_muestra_solo_los_tramos_que_caben() {
        let labels: Vec<String> = ["C:", "s", "430283232269", "scratchpad", "mostrar"].map(String::from).into();
        assert_eq!(first_crumb(&labels, 2000.0), 0);
        assert_eq!(first_crumb(&labels, 420.0), 2);
        assert_eq!(first_crumb(&labels, 10.0), 4);
    }
}

/// Los accesos directos se muestran sin el `.lnk`, como en Windows.
fn shown_name(name: &str) -> String {
    match name.len().checked_sub(4).and_then(|at| name.split_at_checked(at)) {
        Some((stem, ext)) if !stem.is_empty() && ext.eq_ignore_ascii_case(".lnk") => stem.to_owned(),
        _ => name.to_owned(),
    }
}

/// Monta las filas en el menú, con sus desplegables.
fn assemble(mut menu: PopupMenu, parts: Vec<MenuPart>, view: &WeakEntity<Explorer>, window: &mut Window, cx: &mut Context<PopupMenu>) -> PopupMenu {
    for part in parts {
        menu = match part {
            MenuPart::Separator => menu.separator(),
            MenuPart::Entry(icon, label, shortcut, action, color) => menu.item(menu_item_colored(view, icon, label, shortcut, action, color)),
            MenuPart::Group(label, drawing, inner) => {
                let view = view.clone();
                // Las demás filas empiezan 4 px más adentro (la columna de iconos vacía y su separación): el
                // dibujo se corre lo mismo. Sin dibujo, los dos huecos.
                let (icon, label) = match drawing {
                    Some(svg) => (tall_icon().data(svg).w(px(15.0)).ml(px(4.0)), format!("\u{2002}\u{200A}{label}")),
                    None => (tall_icon(), indented(&label)),
                };
                menu.submenu_with_icon(Some(icon), label, window, cx, move |m, w, c| assemble(m, inner.clone_parts(), &view, w, c))
            }
            MenuPart::Shell(items) => shell_items(menu, &items, view, window, cx),
            // Las de Windows van aparte, en un submenú: así el menú propio sigue corto.
            MenuPart::Windows(items) => {
                let view = view.clone();
                menu.submenu_with_icon(Some(tall_icon()), indented("Más opciones"), window, cx, move |m, w, c| {
                    let height = w.viewport_size().height * 0.85;
                    shell_items(m.max_h(height), &items, &view, w, c)
                })
            }
        };
    }
    menu
}

trait CloneParts {
    fn clone_parts(&self) -> Vec<MenuPart>;
}

impl CloneParts for Vec<MenuPart> {
    fn clone_parts(&self) -> Vec<MenuPart> {
        self.iter().map(MenuPart::duplicate).collect()
    }
}

impl MenuPart {
    fn duplicate(&self) -> MenuPart {
        match self {
            MenuPart::Separator => MenuPart::Separator,
            MenuPart::Entry(i, l, s, a, c) => MenuPart::Entry(*i, l.clone(), s.clone(), a.clone(), *c),
            MenuPart::Group(l, d, inner) => MenuPart::Group(l.clone(), *d, inner.clone_parts()),
            MenuPart::Windows(items) => MenuPart::Windows(items.clone()),
            MenuPart::Shell(items) => MenuPart::Shell(items.clone()),
        }
    }
}

fn menu_item(view: &WeakEntity<Explorer>, icon: Lucide, label: impl Into<SharedString>, shortcut: impl Into<SharedString>, action: Action) -> PopupMenuItem {
    menu_item_colored(view, icon, label, shortcut, action, None)
}

/// Como `menu_item`; con un color, el icono y el texto salen de ese color (acciones destructivas).
fn menu_item_colored(
    view: &WeakEntity<Explorer>,
    icon: Lucide,
    label: impl Into<SharedString>,
    shortcut: impl Into<SharedString>,
    action: Action,
    color: Option<u32>,
) -> PopupMenuItem {
    let view = view.clone();
    let label: SharedString = label.into();
    let shortcut: SharedString = shortcut.into();
    PopupMenuItem::element(move |_, _| {
        div()
            .flex()
            .items_center()
            .w_full()
            .gap(px(12.0))
            .py(px(3.0))
            .when_some(color, |d, c| d.text_color(rgb(c)))
            .child(lucide(icon, 15.0))
            .child(label.clone())
            .child(div().ml_auto().pl(px(24.0)).text_size(px(11.5)).opacity(0.6).child(shortcut.clone()))
    })
    .icon(no_column())
    .on_click(move |_, _, cx| {
        let _ = view.update(cx, |this, cx| this.act(action.clone(), cx));
    })
}

impl Explorer {
    fn new(saved: &str, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let (wake, mut woken) = unbounded();
        system::listen(Wake(wake.clone()));
        let mut app = App::new(Wake(wake));
        app.restore(saved);
        // Solo la instalada se actualiza sola; una compilación o una descarga, no.
        if system::installed() {
            let (state, wake) = (app.update.clone(), app.wake.clone());
            std::thread::spawn(move || {
                if let Some(release) = update::check() {
                    *state.lock().unwrap() = update::State::Ready(release);
                    wake.ping();
                }
            });
        }
        app.open_arg();
        app.load();
        // Al abrir la ventana la lista sale ya puesta: la subida es para cuando se cambia de carpeta.
        app.fresh = false;
        app.changed = Instant::now().checked_sub(Duration::from_secs(60)).unwrap_or(app.changed);
        app.refresh_volumes();
        // Lo que terminan otros hilos llega aquí.
        cx.spawn_in(window, async move |this, cx| {
            while woken.next().await.is_some() {
                while woken.try_recv().is_ok() {}
                let alive = this.update_in(cx, |this, window, cx| {
                    this.app.poll();
                    // Aquí y no al pintar: una ventana minimizada no se pinta.
                    if std::mem::take(&mut this.app.front) {
                        window.activate_window();
                    }
                    // Se recargó config.toml: tema y animaciones se aplican al momento.
                    if std::mem::take(&mut this.app.config_applied) {
                        this.apply_config(window, cx);
                    }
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
                        if this.app.search_everywhere {
                            // Se busca en el índice a cada tecla: es instantáneo.
                            this.app.global_search();
                        } else if this.app.deep.is_some() {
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
        let config_now = app.config.clone();
        let mut this = Self {
            app,
            focus,
            address,
            search,
            name,
            scroll: UniformListScrollHandle::new(),
            scroll_other: UniformListScrollHandle::new(),
            flipped: false,
            sidebar_menu: None,
            card_menu: None,
            split_ratio: 0.5,
            closing: None,
            rows: Vec::new(), targets: Rc::default(), headers: Vec::new(), tab_pressed: None,
            context: None,
            columns: [380.0, 150.0, 130.0],
            seeking: None,
            dialog_focused: false,
            dark: true,
            animation: animation_for(&config_now),
            ticking: false,
            job_collapsed: false,
            last_click: None,
            settings: settings::State::default(),
            dragging: None, press: Point::default(), marquee: None,
            _subscriptions: subscriptions,
        };
        this.follow_appearance(window, cx);
        this
    }

    /// Aplica lo de la configuración que no se lee al pintar: tema y animaciones.
    fn apply_config(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.animation = animation_for(&self.app.config);
        self.follow_appearance(window, cx);
    }

    /// Las filas y la selección del panel actual, para este fotograma.
    fn refresh_rows(&mut self) {
        self.rows = self.app.visible();
        self.targets = self.app.targets().into();
        let group = self.app.grouping();
        let mut headers: Vec<Header> = Vec::new();
        if group != Group::None {
            // shortcut: el título de cada fila se calcula en cada fotograma; con carpetas enormes, guardarlo.
            let today = local_date(SystemTime::now()).unwrap_or_default();
            for (row, &i) in self.rows.iter().enumerate() {
                let label = group.of(&self.app.entries[i], today).1;
                if headers.last().is_none_or(|h| h.label != label) {
                    headers.push(Header { line: row + headers.len(), row, label: label.into() });
                }
            }
        }
        self.headers = headers;
    }

    /// Pasa a ser "el actual" el otro panel de la vista dividida (y se recalculan sus filas).
    fn swap_panes(&mut self) {
        self.app.swap_pane();
        std::mem::swap(&mut self.scroll, &mut self.scroll_other);
        self.refresh_rows();
    }

    /// El usuario pulsó en el panel `slot`: pasa a ser el activo. La caja de búsqueda y la barra de
    /// dirección son de un solo panel, así que se ponen al día para el nuevo.
    fn activate_pane(&mut self, slot: usize, cx: &mut Context<Self>) {
        if self.app.other.is_none() || slot == self.app.active || self.closing.is_some() {
            return;
        }
        // Una búsqueda del panel que se deja se cierra (la caja se vacía): se vuelve a su carpeta.
        if self.app.deep.is_some() {
            self.app.load();
        }
        self.swap_panes();
        self.app.search.clear();
        self.app.clear_search = true;
        self.app.address_stale = true;
        self.app.search_everywhere = false;
        self.context = None;
        cx.notify();
    }

    /// Cierra el panel `slot` de la vista dividida: el otro queda como vista normal. Con animaciones, el
    /// cerrado se encoge mientras el otro se expande, y al terminar se retira (`finish_close`).
    fn close_pane(&mut self, slot: usize, cx: &mut Context<Self>) {
        if self.app.other.is_none() || self.closing.is_some() {
            return;
        }
        // Si es el activo, el que se queda pasa a serlo ya: lo que se retira es siempre "el otro".
        if slot == self.app.active {
            self.activate_pane(slot ^ 1, cx);
        }
        if self.animation > 0.0 {
            self.closing = Some(Instant::now());
        } else {
            self.finish_close();
        }
        cx.notify();
    }

    /// Retira el panel que no está activo y deja una sola vista.
    fn finish_close(&mut self) {
        self.app.other = None;
        self.app.active = 0;
        self.flipped = false;
        self.closing = None;
        self.scroll_other = UniformListScrollHandle::new();
    }

    /// Ejecuta `f` con el estado del panel `slot` como actual, y lo deja como estaba. Las filas se
    /// dibujan más tarde, cuando ya puede haber otro panel activo: cada lista pide el suyo.
    fn with_slot<R>(&mut self, slot: usize, f: impl FnOnce(&mut Self) -> R) -> R {
        if self.app.other.is_none() || slot == self.app.active {
            return f(self);
        }
        self.swap_panes();
        let result = f(self);
        self.swap_panes();
        result
    }

    /// Un panel de la vista dividida: su carpeta arriba (resaltada si es el activo), con su ✕ para cerrarlo y
    /// arrastrable por ahí para cambiarlo de lado, y su lista debajo.
    fn pane_frame(&self, slot: usize, width: f32, title: String, list: Div, active: bool, p: &Palette, cx: &mut Context<Self>) -> Stateful<Div> {
        let wash = theme::drop_wash(p);
        let ghost = title.clone();
        div()
            .id(format!("panel{slot}"))
            .flex()
            .flex_col()
            .flex_none()
            .w(px(width))
            .min_h_0()
            .overflow_hidden()
            // Antes de que llegue el clic a una fila o a un botón, ese panel pasa a ser el activo.
            .capture_any_mouse_down(cx.listener(move |this, _, _, cx| this.activate_pane(slot, cx)))
            // Al arrastrar archivos por encima se ve dónde se van a soltar.
            .drag_over::<DragFiles>(move |s, _, _, _| s.bg(wash))
            // Soltar aquí otro panel lo intercambia de lado con este.
            .drag_over::<DragPane>(move |s, _, _, _| s.bg(wash))
            .on_drop(cx.listener(move |this, dragged: &DragPane, _, cx| {
                if dragged.0 != slot {
                    this.flipped = !this.flipped;
                    cx.notify();
                }
            }))
            .child(
                div()
                    .id(format!("cabecera{slot}"))
                    .flex()
                    .flex_none()
                    .items_center()
                    .gap(px(6.0))
                    .h(px(30.0))
                    .pl(px(12.0))
                    .pr(px(4.0))
                    .border_b_2()
                    .border_color(rgb(if active { p.accent_text } else { p.line }))
                    .text_size(px(12.5))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(rgb(if active { p.text } else { p.dim }))
                    .on_drag(DragPane(slot), move |_, at, _, cx| cx.new(|_| Ghost { what: ghost.clone(), at, plain: true }))
                    .child(lucide(Lucide::Folder, 13.0).text_color(rgb(if active { p.accent_text } else { p.dim })))
                    .child(div().flex_1().min_w_0().truncate().child(title))
                    .child(icon_button(format!("cerrar-panel{slot}"), Lucide::X, "Cerrar este panel", true, p).size(px(22.0)).on_click(cx.listener(move |this, _, _, cx| this.close_pane(slot, cx)))),
            )
            .child(list)
    }

    fn follow_appearance(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        use gpui::WindowAppearance::{Dark, VibrantDark};
        self.dark = match self.app.config.general.theme {
            config::Theme::Dark => true,
            config::Theme::Light => false,
            config::Theme::Auto => matches!(window.appearance(), Dark | VibrantDark),
        };
        theme::apply(self.dark, window, cx);
        cx.notify();
    }

    fn save(&self, window: &Window) {
        if self.app.solo {
            return;
        }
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
        // Sin vista dividida no hay lados que intercambiar (también si se cerró con el botón o el atajo).
        if self.app.other.is_none() && (self.flipped || self.closing.is_some()) {
            self.flipped = false;
            self.closing = None;
            self.scroll_other = UniformListScrollHandle::new();
        }
        cx.notify();
    }

    /// Cuánto lleva una animación de ventana emergente, de 0 a 1.
    fn progress(&self, since: Instant) -> f32 {
        (since.elapsed().as_secs_f32() / (self.animation * 1.3).max(0.001)).min(1.0)
    }

    fn key(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        // Cualquier tecla (Esc, por ejemplo) cierra el menú abierto: la fila deja de estar resaltada.
        if self.sidebar_menu.take().is_some() | self.card_menu.take().is_some() {
            cx.notify();
        }
        // Escribiendo en un campo, las teclas son del campo.
        if !self.focus.is_focused(window) {
            return;
        }
        let key = event.keystroke.key.as_str();
        let mods = event.keystroke.modifiers;
        let (ctrl, shift, alt) = (mods.control, mods.shift, mods.alt);
        // En la pantalla de Configuración, la próxima tecla fija el atajo que se estaba grabando.
        if let Some(target) = self.settings.recording.take() {
            cx.stop_propagation();
            if key != "escape" {
                self.set_shortcut(window, cx, &target, Some(settings::shortcut_text(ctrl, shift, alt, key)));
            }
            cx.notify();
            return;
        }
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
            // Todo lo demás depende de la configuración: atajos de serie (cambiables) y de los comandos propios.
            _ => {
                // Mientras se escribe un nombre para saltar a él, una letra suelta no dispara nada.
                let bound = if typing && !ctrl && !alt { None } else { app.config.binding_for(key, ctrl, shift, alt) };
                match bound {
                    Some(config::Binding::Builtin(id)) => app.builtin_action(&id, None),
                    Some(config::Binding::Command(id)) => Some(Action::RunCommand(id)),
                    None if !ctrl && !alt => event.keystroke.key_char.clone().filter(|c| typing || !c.trim().is_empty()).map(Action::Type),
                    None => None,
                }
            }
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
        let wash = theme::drop_wash(&theme::palette(self.dark));
        target
            .drag_over::<DragFiles>(move |s, _, _, _| s.bg(wash))
            .drag_over::<ExternalPaths>(move |s, _, _, _| s.bg(wash))
            .on_drop(cx.listener(move |this, files: &DragFiles, window, cx| {
                let copy = window.modifiers().control;
                this.drop_files(files.0.to_vec(), inner.clone(), copy, cx);
            }))
            .on_drop(cx.listener(move |this, files: &ExternalPaths, _, cx| {
                this.drop_files(files.0.to_vec(), outer.clone(), true, cx);
            }))
            .on_drag_move(cx.listener(move |this, e: &DragMoveEvent<DragFiles>, _, cx| {
                this.hover_drag(&over, e.bounds.contains(&e.event.position), cx);
            }))
    }

    /// Permite arrastrar el elemento de `row` (y lo seleccionado con él) agarrándolo por `el`.
    fn draggable(&self, el: Stateful<Div>, row: usize, targets: &Rc<[PathBuf]>, cx: &mut Context<Self>) -> Stateful<Div> {
        // De la papelera no se arrastra nada hacia fuera.
        if is_trash(&self.app.dir()) {
            return el;
        }
        let path = self.app.entries[self.rows[row]].path.clone();
        let files: Rc<[PathBuf]> = if self.app.selected.contains(&path) { targets.clone() } else { Rc::from([path.clone()]) };
        let what = match &files[..] {
            [one] => title(one),
            many => format!("{} elementos", many.len()),
        };
        let carried = files.clone();
        let view = cx.entity().downgrade();
        el.on_drag(DragFiles(files), move |_, at, _, cx| {
            // Arrastrar algo sin seleccionar lo selecciona.
            let _ = view.update(cx, |this, cx| {
                this.dragging = Some(carried.to_vec());
                // Sin repintar no se llegaría a ver cuándo el cursor sale de la ventana.
                cx.notify();
                if !this.app.selected.contains(&path) {
                    this.act(Action::Click(row, Default::default()), cx);
                }
            });
            cx.new(|_| Ghost { what: what.clone(), at, plain: false })
        })
    }

    /// Ancho de cada celda de la cuadrícula: lo que sobra al encajar las columnas se reparte.
    fn cell_width(&self) -> f32 {
        (self.app.view_width / self.app.grid_cols.max(1) as f32 - 4.0).max(self.app.icon_size + 52.0)
    }

    /// Selecciona lo que toca el recuadro, desplaza la lista si el puntero se sale y devuelve dónde pintarlo.
    fn sweep(&mut self, window: &mut Window) -> Option<Bounds<Pixels>> {
        let handle = self.scroll.0.borrow().base_handle.clone();
        let (area, mut offset) = (handle.bounds(), handle.offset());
        let mouse = window.mouse_position();
        // Fuera por arriba o por abajo, la lista se desplaza: más deprisa cuanto más lejos.
        let beyond = (mouse.y - area.bottom()).max(px(0.0)) + (mouse.y - area.top()).min(px(0.0));
        if beyond != px(0.0) {
            offset.y = (offset.y - (beyond * 0.25).clamp(px(-30.0), px(30.0))).clamp(-handle.max_offset().y, px(0.0));
            handle.set_offset(offset);
        }
        let origin = area.origin + offset;
        let relative = |p: Point<Pixels>| (f32::from(p.x - origin.x), f32::from(p.y - origin.y));
        let press = self.press;
        let marquee = self.marquee.as_mut()?;
        let start = *marquee.start.get_or_insert_with(|| relative(press));
        let end = relative(mouse);
        let base = marquee.base.clone();
        // En la lista una fila se toca también desde los márgenes; en iconos solo por sus celdas.
        let (cols, cell, gap, edge) = match self.app.grid {
            true => (self.app.grid_cols.max(1), (self.cell_width(), self.app.icon_size + 54.0), 4.0, 0.0),
            false => (1, (f32::from(area.size.width) + 2.0 * EDGE, ROW), 0.0, EDGE),
        };
        let widened = |(x, y): (f32, f32)| (x + edge, y);
        // Los títulos de grupo ocupan línea pero no se seleccionan.
        let lines = self.rows.len() + self.headers.len();
        let hit: Vec<usize> = swept(widened(start), widened(end), lines, cols, cell, gap).into_iter().filter_map(|line| line_at(&self.headers, line).err()).collect();
        let mut selected = base;
        for &row in &hit {
            let path = &self.app.entries[self.rows[row]].path;
            // Con Ctrl, lo que ya estaba seleccionado se quita.
            if !selected.remove(path) {
                selected.insert(path.clone());
            }
        }
        self.app.selected = selected;
        if let (Some(&first), Some(&last)) = (hit.first(), hit.last()) {
            (self.app.anchor, self.app.cursor) = (first, last);
        }
        let corner = |(x, y): (f32, f32)| point(px(x + EDGE), px(y) + offset.y);
        let (a, b) = (corner(start), corner(end));
        Some(Bounds::from_corners(point(a.x.min(b.x), a.y.min(b.y)), point(a.x.max(b.x), a.y.max(b.y))))
    }

    /// Clics, menú y arrastre de una fila o una celda.
    fn item(&self, cell: Stateful<Div>, row: usize, targets: &Rc<[PathBuf]>, cx: &mut Context<Self>) -> Stateful<Div> {
        let e = &self.app.entries[self.rows[row]];
        let (path, is_dir) = (e.path.clone(), e.is_dir);
        let binned = is_trash(&self.app.dir());
        let chosen = self.app.selected.contains(&path);
        let (click, menu, tab) = (path.clone(), path.clone(), path.clone());
        let cell = cell
            .role(Role::ListItem)
            .aria_label(e.name.clone())
            .on_click(cx.listener(move |this, event: &ClickEvent, _, cx| {
                // GPUI cuenta los clics de toda la ventana: un clic en otra pantalla (p. ej. un disco de
                // "Este equipo") sumaría. Es doble clic solo si el anterior fue en esta misma fila.
                let double = this.last_click.as_ref().is_some_and(|(p, at)| p == &click && at.elapsed() < Duration::from_millis(this.app.config.general.double_click_ms));
                if double {
                    this.last_click = None;
                    this.act(Action::Activate(click.clone()), cx);
                } else {
                    this.last_click = Some((click.clone(), Instant::now()));
                    this.act(Action::Click(row, event.modifiers()), cx);
                }
            }))
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(move |this, _, _, cx| {
                    this.context = Some(menu.clone());
                    this.act(Action::Context(row), cx);
                }),
            );
        // Lo seleccionado se arrastra desde cualquier punto; lo demás, solo desde su icono o su nombre
        // (desde el resto empieza el recuadro de selección).
        let cell = if chosen { self.draggable(cell, row, targets, cx) } else { cell };
        // En la papelera las carpetas no se abren ni reciben nada.
        if !is_dir || binned {
            return cell;
        }
        let cell = cell.on_mouse_down(
            MouseButton::Middle,
            cx.listener(move |this, _, _, cx| this.act(Action::OpenInTab(tab.clone()), cx)),
        );
        self.droppable(cell, e.path.clone(), cx)
    }

    /// Las filas del menú contextual según la configuración y lo que hay bajo el cursor.
    fn menu_parts(&self) -> Vec<MenuPart> {
        let path = self.context.as_deref();
        if is_trash(&self.app.dir()) {
            let danger = Some(theme::palette(self.dark).danger);
            let entry = |icon, label: &'static str, action, color| MenuPart::Entry(icon, label.into(), SharedString::default(), action, color);
            return match path {
                Some(_) => vec![
                    entry(Lucide::RotateCcw, "Restaurar", Action::Restore, None),
                    entry(Lucide::Trash2, "Eliminar para siempre", Action::Delete, danger),
                ],
                None => vec![entry(Lucide::Trash2, "Vaciar papelera", Action::EmptyTrash, danger)],
            };
        }
        let subject = path.map(|p| self.app.subject_for(p));
        let mut parts = self.parts_of(&self.app.config.menu_for(subject.as_ref()), path);
        let compress = |parts: &[MenuPart]| parts.iter().position(|p| matches!(p, MenuPart::Entry(_, _, _, Action::Compress, _)));
        if let Some(at) = compress(&parts) {
            let formats = zips::OTHER_FORMATS
                .iter()
                .map(|&(name, ext)| MenuPart::Entry(Lucide::Archive, name.into(), SharedString::default(), Action::CompressAs(ext), None))
                .collect();
            parts.insert(at + 1, MenuPart::Group("Comprimir en".into(), Some(ARCHIVE_ICON), formats));
        }
        // Agrupar: desde el hueco de la lista de una carpeta.
        if path.is_none() && !self.app.grid && self.app.deep.is_none() {
            let groups = Group::ALL
                .iter()
                .map(|&(group, name)| {
                    let icon = if self.app.group == group { Lucide::CircleCheckBig } else { Lucide::Circle };
                    MenuPart::Entry(icon, name.into(), SharedString::default(), Action::GroupBy(group), None)
                })
                .collect();
            let windows = parts.iter().position(|p| matches!(p, MenuPart::Windows(_)));
            parts.insert(windows.unwrap_or(parts.len()), MenuPart::Group("Agrupar por".into(), Some(GROUP_ICON), groups));
        }
        // Solo cuando todo lo seleccionado son imágenes.
        if path.is_some() && !self.targets.is_empty() && self.targets.iter().all(|p| ops::is_image(p)) {
            let formats = ops::CONVERSIONS
                .iter()
                .map(|&(name, ext)| MenuPart::Entry(Lucide::Image, name.into(), SharedString::default(), Action::Convert(ext), None))
                .collect();
            parts.insert(compress(&parts).map_or(parts.len(), |i| i + 1), MenuPart::Group("Convertir a".into(), Some(IMAGE_ICON), formats));
        }
        parts
    }

    fn parts_of(&self, slots: &[config::Slot], path: Option<&Path>) -> Vec<MenuPart> {
        let config = &self.app.config;
        let danger = theme::palette(self.dark).danger;
        let colored = |id: &str| config.is_destructive(id).then_some(danger);
        let mut parts = Vec::new();
        for slot in slots {
            match slot {
                config::Slot::Separator => parts.push(MenuPart::Separator),
                config::Slot::Windows => {
                    if !self.app.shell_items.is_empty() {
                        parts.push(MenuPart::Windows(self.app.shell_items.clone()));
                    }
                }
                config::Slot::New => {
                    if !self.app.shell_new_items.is_empty() {
                        parts.push(MenuPart::Shell(self.app.shell_new_items.clone()));
                    }
                }
                config::Slot::Builtin(id) => {
                    if let (Some((icon, label)), Some(action)) = (builtin_meta(id), self.app.builtin_action(id, path)) {
                        parts.push(MenuPart::Entry(icon, label.into(), config.shortcut_label(id).into(), action, colored(id)));
                    }
                }
                config::Slot::Command(id) => {
                    if let Some(command) = config.command(id) {
                        let shortcut = config.command_shortcuts_of(id).first().map(config::Shortcut::label).unwrap_or_default();
                        let action = Action::RunCommand(id.clone());
                        parts.push(MenuPart::Entry(icon_by_name(&command.icon), command.name.clone().into(), shortcut.into(), action, colored(&format!("cmd:{id}"))));
                    }
                }
                config::Slot::Group { name, items, .. } => {
                    let inner = self.parts_of(items, path);
                    if !inner.is_empty() {
                        parts.push(MenuPart::Group(name.clone().into(), None, inner));
                    }
                }
            }
        }
        if path.is_some() && !self.targets.is_empty() {
            let dot = |label: &'static str, color, tag| MenuPart::Entry(Lucide::Tag, label.into(), SharedString::default(), Action::Tag(tag), color);
            let mut tags: Vec<MenuPart> = tags::COLORS.iter().enumerate().map(|(i, &(name, color))| dot(name, Some(color), Some(i))).collect();
            if self.targets.iter().any(|p| self.app.tags.get(p).is_some()) {
                tags.push(MenuPart::Separator);
                tags.push(dot("Quitar etiqueta", None, None));
            }
            let windows = parts.iter().position(|p| matches!(p, MenuPart::Windows(_)));
            parts.insert(windows.unwrap_or(parts.len()), MenuPart::Group("Etiqueta".into(), Some(TAG_ICON), tags));
        }
        parts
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
                // Sobre la pestaña actual (ya `selected`) el resalte tiene que ser otro.
                .hover({
                    let over = if active { p.field } else { p.selected };
                    move |s| s.bg(rgb(over))
                })
                .child(lucide(Lucide::X, 13.0))
                .on_click(cx.listener(move |this, _, _, cx| {
                    cx.stop_propagation();
                    this.act(Action::CloseTab(i), cx);
                }));
            let (ghost, over) = (name.to_string(), theme::drop_wash(p));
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
                    true => t.bg(rgb(p.selected)),
                    // Con fondo también las demás: sin él no se ve dónde acaba cada una.
                    false => t.bg(rgb(p.field)).hover(|s| s.bg(rgb(p.hover))),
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
                )
                // Arrastrada sobre otra cambia de sitio; soltada fuera de la ventana, se va a una nueva.
                .on_mouse_down(MouseButton::Left, cx.listener(move |this, _, _, _| this.tab_pressed = Some(i)))
                .on_mouse_up_out(
                    MouseButton::Left,
                    cx.listener(move |this, event: &gpui::MouseUpEvent, window, cx| {
                        let area = Bounds::new(Point::default(), window.viewport_size());
                        if this.tab_pressed == Some(i) && !area.contains(&event.position) {
                            this.tab_pressed = None;
                            this.act(Action::DetachTab(i), cx);
                        }
                    }),
                )
                .on_drag(DragTab(i), {
                    let what = ghost.clone();
                    move |_, at, _, cx| cx.new(|_| Ghost { what: what.clone(), at, plain: true })
                })
                .drag_over::<DragTab>(move |s, _, _, _| s.bg(over))
                .on_drop(cx.listener(move |this, from: &DragTab, _, cx| this.act(Action::MoveTab(from.0, i), cx)));
            tabs = tabs.child(self.droppable(tab, path, cx));
        }
        let plus = icon_button("nueva-pestaña", Lucide::Plus, "Nueva pestaña (Ctrl+T)", true, p)
            .on_click(cx.listener(|this, _, _, cx| this.act(Action::NewTab, cx)));

        let caption = |id: &'static str, icon: Lucide, size: f32, name: &'static str, area: WindowControlArea| {
            let close = area == WindowControlArea::Close;
            let fill = rgb(if close { p.danger_fill } else { p.hover });
            lucide(icon, size)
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
                    true => s.bg(fill).text_color(rgb(p.on_accent)),
                    false => s.bg(fill),
                })
        };
        // Los dibujos de Lucide no llenan igual su caja (la X, solo la mitad): el tamaño los iguala.
        let restore = if window.is_maximized() { Lucide::Copy } else { Lucide::Square };
        div()
            .flex()
            .items_center()
            .flex_none()
            .h(px(44.0))
            .pl(px(10.0))
            .bg(rgb(p.chrome))
            .child(tabs)
            .child(plus.ml(px(6.0)))
            // El hueco libre arrastra la ventana y, con doble clic, la maximiza.
            .child(div().flex_1().h_full().min_w(px(40.0)).window_control_area(WindowControlArea::Drag))
            .child(
                div()
                    .flex()
                    .self_start()
                    .child(caption("minimizar", Lucide::Minus, 16.0, "Minimizar", WindowControlArea::Min))
                    .child(caption("maximizar", restore, 13.0, "Maximizar o restaurar", WindowControlArea::Max))
                    .child(caption("cerrar", Lucide::X, 17.5, "Cerrar", WindowControlArea::Close)),
            )
    }

    /// La ruta por tramos; al pulsar en el hueco (o Ctrl+L) se puede escribir.
    fn address_bar(&mut self, width: f32, p: &Palette, cx: &mut Context<Self>) -> Div {
        let field = div()
            .flex()
            .flex_1()
            .min_w_0()
            .items_center()
            .gap(px(2.0))
            .h(px(32.0))
            .px(px(10.0))
            .rounded(px(8.0))
            .bg(rgb(p.field))
            .overflow_hidden();
        if self.app.editing_address {
            return field.child(Input::new(&self.address).appearance(false));
        }
        let dir = self.app.dir();
        let mut parts: Vec<&Path> = if is_virtual(&dir) { vec![&dir] } else { dir.ancestors().collect() };
        parts.reverse();
        // Si no cabe, se muestran solo los últimos tramos.
        let skip = first_crumb(&parts.iter().map(|p| title(p)).collect::<Vec<_>>(), width);
        // La flecha con aire a los lados: pegada a la miga, el resalte al pasar el ratón la tocaba.
        let arrow = || div().flex().flex_none().items_center().px(px(4.0)).child(lucide(Lucide::ChevronRight, 14.0).text_color(rgb(p.dim)));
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
                .px(px(10.0))
                .h(px(26.0))
                .flex()
                .items_center()
                .rounded(px(6.0))
                .max_w(px(220.0))
                // Solo la carpeta actual se encoge (con puntos suspensivos) si ni ella cabe.
                .map(|c| if i + 1 == parts.len() { c.min_w_0() } else { c.flex_none() })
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

    fn top_bar(&mut self, width: f32, p: &Palette, cx: &mut Context<Self>) -> Div {
        const SPIN: f32 = 0.6;
        let spin = self.app.spin.filter(|t| self.animation > 0.0 && t.elapsed().as_secs_f32() < SPIN);
        let tab = &self.app.tabs[self.app.current];
        let early = self.app.config.clone();
        let hint = |label: &str, id: &str| match early.shortcut_label(id) {
            s if s.is_empty() => label.to_owned(),
            s => format!("{label} ({s})"),
        };
        let navigation = [
            (SharedString::from("atras"), tab.pos > 0, Lucide::ChevronLeft, SharedString::from(hint("Atrás", "back")), Action::Back),
            (SharedString::from("adelante"), tab.pos + 1 < tab.history.len(), Lucide::ChevronRight, SharedString::from(hint("Adelante", "forward")), Action::Forward),
            (SharedString::from("subir"), !is_virtual(tab.path()), Lucide::ChevronUp, SharedString::from(hint("Subir", "up")), Action::Up),
            (SharedString::from("actualizar"), true, Lucide::RotateCw, SharedString::from(hint("Actualizar", "reload")), Action::Reload),
        ];
        let button = |(id, enabled, icon, tip, action): (SharedString, bool, Lucide, SharedString, Action), cx: &mut Context<Self>| {
            let spins = id.as_ref() == "actualizar";
            let mut b = icon_button(id, icon, tip, enabled, p);
            if spins {
                // El glifo de la fuente no se puede rotar: se oculta y se usa siempre el SVG de Lucide
                // (también en reposo, para que al terminar el giro no cambie de dibujo).
                const ROTATE_CW: &[u8] = br#"<svg xmlns="http://www.w3.org/2000/svg" width="24" height="24" viewBox="0 0 24 24" fill="none" stroke="black" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><path d="M21 12a9 9 0 1 1-9-9c2.52 0 4.93 1 6.74 2.74L21 8"/><path d="M21 3v5h-5"/></svg>"#;
                let x = spin.map_or(1.0, |t| (t.elapsed().as_secs_f32() / SPIN).min(1.0));
                // Con x = 1 son 360° justos: la misma posición que en reposo.
                let angle = (1.0 - (1.0 - x).powi(3)) * std::f32::consts::TAU;
                b = b.relative().text_color(gpui::transparent_black()).child(
                    div().absolute().size_full().flex().items_center().justify_center().child(
                        gpui::svg()
                            .data(ROTATE_CW)
                            .size(px(16.0))
                            .text_color(rgb(p.text))
                            .with_transformation(gpui::Transformation::rotate(gpui::radians(angle))),
                    ),
                );
            }
            match enabled {
                true => b.on_click(cx.listener(move |this, _, _, cx| this.act(action.clone(), cx))),
                false => b,
            }
        };
        let mut first = div().flex().items_center().gap(px(4.0));
        for spec in navigation {
            first = first.child(button(spec, cx));
        }
        // Mientras se busca, la lupa es un círculo que gira.
        let search_icon = if self.app.deep.as_ref().is_some_and(|s| !s.finished()) {
            const LOADER: &[u8] = br#"<svg xmlns="http://www.w3.org/2000/svg" width="24" height="24" viewBox="0 0 24 24" fill="none" stroke="black" stroke-width="2.4" stroke-linecap="round" stroke-linejoin="round"><path d="M21 12a9 9 0 1 1-6.219-8.56"/></svg>"#;
            let turn = self.app.search_since.map_or(0.0, |t| (t.elapsed().as_secs_f32() % 0.9) / 0.9);
            div()
                .size(px(15.0))
                .flex_none()
                .child(gpui::svg().data(LOADER).size(px(15.0)).text_color(rgb(p.accent_text)).with_transformation(gpui::Transformation::rotate(gpui::radians(turn * std::f32::consts::TAU))))
                .into_any_element()
        } else {
            lucide(Lucide::Search, 15.0).text_color(rgb(p.dim)).into_any_element()
        };
        let everywhere = self.app.search_everywhere;
        let scope_tip = match (&self.app.index, everywhere) {
            (None, _) if !self.app.config.general.search_index => {
                "Buscar solo en esta carpeta (el índice del equipo está desactivado en Configuración)".to_owned()
            }
            (None, _) | (Some(_), false) => "Buscar solo en esta carpeta. Pulsa para buscar en todo el equipo".to_owned(),
            (Some(index), true) => match index.status() {
                (true, n) => format!("Buscando en todo el equipo ({} elementos indexados). Pulsa para buscar solo aquí", thousands(n)),
                (false, n) => format!("Indexando el equipo… {} elementos", thousands(n)),
            },
        };
        let scope = div()
            .id("ambito-busqueda")
            .role(Role::Button)
            .aria_label(scope_tip.clone())
            .flex()
            .flex_none()
            .items_center()
            .gap(px(4.0))
            .h(px(24.0))
            .px(px(8.0))
            .mr(px(4.0))
            .rounded(px(6.0))
            .text_size(px(11.5))
            .font_weight(FontWeight::MEDIUM)
            .map(|d| match everywhere {
                true => d.bg(rgb(p.accent)).text_color(rgb(p.on_accent)),
                false => d.bg(rgb(p.surface)).text_color(rgb(p.dim)).hover(|s| s.bg(rgb(p.hover))),
            })
            .child(lucide(if everywhere { Lucide::HardDrive } else { Lucide::Folder }, 12.0))
            .child(if everywhere { "Equipo" } else { "Aquí" })
            .tooltip(move |window, cx| Tooltip::new(scope_tip.clone()).build(window, cx))
            .on_click(cx.listener(|this, _, _, cx| this.act(Action::ToggleSearchScope, cx)));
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
            .child(search_icon)
            .child(div().flex_1().min_w_0().child(Input::new(&self.search).appearance(false)))
            .child(scope);
        let first = first
            .child(div().w(px(4.0)))
            .child(self.address_bar(width - 660.0, p, cx))
            .child(div().w(px(2.0)))
            .child(search);

        let config = self.app.config.clone();
        let new_tip = hint("Nueva carpeta", "new_folder");
        let new = icon_button("nueva-carpeta", Lucide::FolderPlus, new_tip, true, p)
            .on_click(cx.listener(|this, _, _, cx| this.act(Action::NewFolder, cx)));
        let (eye, tip) = match self.app.show_hidden {
            true => (Lucide::Eye, "Ocultar archivos ocultos"),
            false => (Lucide::EyeOff, "Ver archivos ocultos"),
        };
        let hidden = button((SharedString::from("ocultos"), true, eye, tip.into(), Action::ToggleHidden), cx);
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
        // Una sola fila: navegar, ruta, buscar y vista. Las acciones sobre archivos salen abajo al seleccionar.
        first
            .flex_none()
            .px(px(12.0))
            .py(px(10.0))
            .border_b_1()
            .border_color(rgb(p.line))
            .child(div().w(px(2.0)))
            .when(config.toolbar.new_folder, |d| d.child(new))
            .when(config.toolbar.hidden_toggle, |d| d.child(hidden))
            .when(config.toolbar.view_switch, |d| d.child(views))
            .child({
                let on = self.app.other.is_some();
                icon_button("dividir", Lucide::Columns2, hint(if on { "Cerrar la vista dividida" } else { "Vista dividida" }, "split_view"), true, p)
                    .when(on, |b| b.bg(rgb(p.selected)))
                    .on_click(cx.listener(|this, _, _, cx| this.act(Action::ToggleSplit, cx)))
            })
            .child(
                icon_button("ajustes", Lucide::Settings, hint("Configuración", "settings"), true, p)
                    .on_click(cx.listener(|this, _, _, cx| this.act(Action::OpenSettings, cx))),
            )
    }

    /// Los botones de acción: solo se ven los que se pueden usar ahora (con selección, o "Pegar" si hay
    /// algo en el portapapeles). Cuáles y en qué orden sale de la configuración.
    fn actions(&mut self, selected: usize, p: &Palette, cx: &mut Context<Self>) -> Div {
        let mut row = div().flex().items_center().gap(px(2.0));
        if is_trash(&self.app.dir()) {
            let button = |id: &'static str, label: &'static str, color: u32, action: Action, cx: &mut Context<Self>| {
                pill(id, label, p.field, color)
                    .h(px(28.0))
                    .px(px(10.0))
                    .on_click(cx.listener(move |this, _, _, cx| this.act(action.clone(), cx)))
            };
            return match selected {
                0 if self.rows.is_empty() => row,
                0 => row.child(button("vaciar", "Vaciar papelera", p.danger, Action::EmptyTrash, cx)),
                _ => row
                    .child(button("restaurar", "Restaurar", p.text, Action::Restore, cx))
                    .child(button("purgar", "Eliminar para siempre", p.danger, Action::Delete, cx)),
            };
        }
        if is_virtual(&self.app.dir()) && self.app.deep.is_none() {
            return row;
        }
        let any = selected > 0;
        let idle = self.app.job.is_none();
        let config = self.app.config.clone();
        let first_selected = self.targets.first().cloned();
        let subject = first_selected.as_ref().map(|p| self.app.subject_for(p));
        for id in &config.toolbar.buttons {
            if let Some(command_id) = id.strip_prefix("cmd:") {
                let Some(command) = config.command(command_id) else { continue };
                if !config.offers(command, subject.as_ref()) {
                    continue;
                }
                let command_id = command_id.to_owned();
                let shortcut = config.command_shortcuts_of(&command.id).first().map(config::Shortcut::label).unwrap_or_default();
                let tip = if shortcut.is_empty() { command.name.clone() } else { format!("{} ({shortcut})", command.name) };
                row = row.child(
                    icon_button(format!("cmd-{command_id}"), icon_by_name(&command.icon), tip, true, p)
                        .h(px(28.0))
                        .when(config.is_destructive(&format!("cmd:{command_id}")), |b| b.text_color(rgb(p.danger)))
                        .on_click(cx.listener(move |this, _, _, cx| this.act(Action::RunCommand(command_id.clone()), cx))),
                );
                continue;
            }
            let Some((icon, label)) = builtin_meta(id) else { continue };
            let Some(action) = self.app.builtin_action(id, first_selected.as_deref()) else { continue };
            let enabled = match id.as_str() {
                "paste" => idle && extras::clipboard_has_files(),
                "cut" | "copy" | "rename" | "delete" | "compress" | "extract" | "open" | "properties" | "copy_path" => any,
                _ => true,
            };
            if !enabled {
                continue;
            }
            let tip = match config.shortcut_label(id) {
                s if s.is_empty() => label.to_owned(),
                s => format!("{label} ({s})"),
            };
            row = row.child(
                icon_button(format!("tb-{id}"), icon, tip, true, p)
                    .h(px(28.0))
                    .when(config.is_destructive(id), |b| b.text_color(rgb(p.danger)))
                    .on_click(cx.listener(move |this, _, _, cx| this.act(action.clone(), cx))),
            );
        }
        row
    }

    /// "Recientes": se abre como una lista y, como un favorito, se puede quitar con clic derecho.
    fn recent_row(&self, p: &Palette, cx: &mut Context<Self>) -> AnyElement {
        let view = cx.entity().downgrade();
        let key = PathBuf::from("Recientes");
        let menu_open = self.sidebar_menu.as_ref() == Some(&key);
        let current = self.app.shown() == Some(extras::Shown::Recent);
        let row = div()
            .id("recientes")
            .role(Role::Button)
            .aria_label("Recientes")
            .flex()
            .flex_none()
            .items_center()
            .gap(px(9.0))
            .h(px(30.0))
            .px(px(10.0))
            .rounded(px(8.0))
            .map(|r| match (current, menu_open) {
                (true, _) => r.bg(rgb(p.selected)),
                (false, true) => r.bg(rgb(p.hover)),
                (false, false) => r.hover(|s| s.bg(rgb(p.hover))),
            })
            .child(theme::icon(Icon::Symbol(Lucide::Clock), 17.0, p.accent_text))
            .child("Recientes")
            .on_click(cx.listener(|this, _, _, cx| this.act(Action::ShowRecent, cx)));
        div()
            .id("menu-recientes")
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(move |this, _, _, cx| {
                    this.sidebar_menu = Some(key.clone());
                    cx.notify();
                }),
            )
            .child(row)
            .context_menu(move |menu, _, _| menu.min_w(px(210.0)).item(menu_item(&view, Lucide::PinOff, "Quitar de favoritos", "", Action::PinRecent(false))))
            .into_any_element()
    }

    /// Clic derecho en "Favoritos": volver a mostrar los de serie que se quitaron.
    fn favorites_header(&self, header: Div, cx: &mut Context<Self>) -> AnyElement {
        let view = cx.entity().downgrade();
        let missing: Vec<PathBuf> = default_favorites().into_iter().filter(|d| !self.app.favorites.contains(d)).collect();
        let hidden_recent = self.app.hide_recent;
        header.id("favoritos").context_menu(move |menu, _, _| {
            let mut menu = menu.min_w(px(230.0));
            if hidden_recent {
                menu = menu.item(menu_item(&view, Lucide::Eye, "Mostrar Recientes", "", Action::PinRecent(true)));
            }
            for path in &missing {
                let (_, name) = favorite(path);
                menu = menu.item(menu_item(&view, Lucide::Eye, format!("Mostrar {name}"), "", Action::Pin(path.clone())));
            }
            menu.item(menu_item(&view, Lucide::RotateCcw, "Restaurar predeterminados", "", Action::ResetFavorites))
        })
        .into_any_element()
    }

    fn sidebar(&mut self, p: &Palette, cx: &mut Context<Self>) -> Div {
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
            .flex_1()
            .min_h_0()
            .px(px(10.0))
            .py(px(4.0))
            .overflow_y_scroll()
            // Una carpeta soltada en un hueco del panel se fija (sobre una fila, se mueve ahí dentro).
            .on_drop(cx.listener(|this, files: &DragFiles, _, cx| {
                for dir in files.0.iter().filter(|f| f.is_dir()) {
                    this.act(Action::Pin(dir.clone()), cx);
                }
            }))
            .child(self.favorites_header(section("Favoritos"), cx));
        if !self.app.hide_recent {
            list = list.child(self.recent_row(p, cx));
        }
        let volumes = self.app.volumes.lock().map(|v| v.clone()).unwrap_or_default();
        let favorites = self.app.favorites.len();
        let accent = p.accent_text;
        for (i, (icon, label, path)) in self.app.places.clone().into_iter().enumerate() {
            if i == favorites {
                list = list.child(section("Unidades"));
            }
            let current = dir == path;
            let target = path.clone();
            let pinned = i < favorites;
            // De un disco se muestra su nombre y cuánto lleva ocupado.
            let volume = volumes.iter().find(|v| v.root == path);
            let label = volume.map_or(label, |v| v.name.clone());
            let used = volume.filter(|v| v.total > 0).map(|v| v.total.saturating_sub(v.free) as f32 / v.total as f32);
            let view = cx.entity().downgrade();
            let menu_path = path.clone();
            let menu_open = self.sidebar_menu.as_ref() == Some(&path);
            let open_path = path.clone();
            let path_drag = path.clone();
            let label_text = label.clone();
            // Tras reordenar, la fila parte de donde estaba y se desliza a su sitio.
            let slide = match (&self.app.reordered, pinned) {
                (Some((t, old)), true) => {
                    let was = old.iter().position(|f| f == &path).unwrap_or(i);
                    let left = 1.0 - (t.elapsed().as_secs_f32() / REORDER).min(1.0);
                    (was as f32 - i as f32) * 31.0 * left * left * left
                }
                _ => 0.0,
            };
            let row = div()
                .relative()
                .top(px(slide))
                .id(("lugar", i))
                .role(Role::Button)
                .aria_label(label.clone())
                .flex()
                .flex_none()
                .items_center()
                .gap(px(9.0))
                .h(px(if used.is_some() { 40.0 } else { 30.0 }))
                .px(px(10.0))
                .rounded(px(8.0))
                .map(|r| match (current, menu_open) {
                    (true, _) => r.bg(rgb(p.selected)),
                    // Con su menú contextual abierto, la fila sigue resaltada aunque el ratón ya esté en el menú.
                    (false, true) => r.bg(rgb(p.hover)),
                    (false, false) => r.hover(|s| s.bg(rgb(p.hover))),
                })
                .child(theme::icon(icon, 17.0, p.accent_text))
                .child(div().flex().flex_col().flex_1().min_w_0().gap(px(4.0)).child(div().truncate().child(label)).when_some(used, |d, ratio| {
                    // Como en "Este equipo": rojo cuando queda menos del 10 %.
                    d.child(div().h(px(3.0)).w_full().rounded(px(2.0)).bg(rgb(p.track)).child(
                        div().h_full().w(gpui::relative(ratio)).rounded(px(2.0)).bg(rgb(if ratio > 0.9 { p.danger } else { p.accent })),
                    ))
                }))
                .on_click(cx.listener(move |this, _, _, cx| this.act(Action::Go(target.clone()), cx)));
            let row = self.droppable(row, path, cx);
            let row = match pinned {
                true => {
                    let (name, from, onto, favs) = (label_text.clone(), path_drag.clone(), path_drag.clone(), self.app.favorites.clone());
                    row.on_drag(DragFavorite(from), move |_, at, _, cx| {
                        cx.new(|_| Ghost { what: name.clone(), at, plain: true })
                    })
                    // La línea marca dónde caerá: arriba si sube, abajo si baja.
                    .drag_over::<DragFavorite>({
                        let onto = onto.clone();
                        move |s, d, _, _| {
                            let down = favs.iter().position(|f| f == &d.0) < favs.iter().position(|f| f == &onto);
                            let s = if down { s.border_b_2() } else { s.border_t_2() };
                            s.border_color(rgb(accent))
                        }
                    })
                    .on_drop(cx.listener(move |this, d: &DragFavorite, _, cx| {
                        this.act(Action::MoveFavorite(d.0.clone(), onto.clone()), cx);
                    }))
                    .into_any_element()
                }
                false => row.into_any_element(),
            };
            let drive = !is_virtual(&open_path) && open_path.parent().is_none();
            list = list.child(match drive || pinned {
                // Se anota antes de que la librería abra el menú (su manejador va después de este).
                true => div()
                    .id(("menu-lugar", i))
                    .flex_none()
                    .on_mouse_down(
                        MouseButton::Right,
                        cx.listener(move |this, _, _, cx| {
                            if drive {
                                this.app.refresh_drive_shell(&open_path);
                            }
                            this.sidebar_menu = Some(open_path.clone());
                            cx.notify();
                        }),
                    )
                    .child(row)
                    .context_menu(move |menu, window, cx| match drive {
                        true => drive_menu(menu, &view, &menu_path, window, cx),
                        false => menu.min_w(px(210.0)).item(menu_item(&view, Lucide::PinOff, "Quitar de favoritos", "", Action::Unpin(menu_path.clone()))),
                    })
                    .into_any_element(),
                false => row,
            });
        }
        // Las etiquetas en uso, al final.
        let used = self.app.tags.used();
        if !used.is_empty() {
            list = list.child(section("Etiquetas"));
        }
        let shown = self.app.shown();
        for tag in used {
            list = list.child(
                div()
                    .id(("etiqueta", tag))
                    .role(Role::Button)
                    .aria_label(tags::COLORS[tag].0)
                    .flex()
                    .flex_none()
                    .items_center()
                    .gap(px(9.0))
                    .h(px(30.0))
                    .px(px(10.0))
                    .rounded(px(8.0))
                    .map(|r| match shown == Some(extras::Shown::Tag(tag)) {
                        true => r.bg(rgb(p.selected)),
                        false => r.hover(|s| s.bg(rgb(p.hover))),
                    })
                    .child(div().flex().flex_none().justify_center().w(px(17.0)).child(tag_dot(tag)))
                    .child(tags::COLORS[tag].0)
                    .on_click(cx.listener(move |this, _, _, cx| this.act(Action::ShowTag(tag), cx))),
            );
        }
        div().flex().flex_col().flex_none().w(px(SIDEBAR)).h_full().bg(rgb(p.chrome)).child(list).children(self.update_button(p, cx))
    }

    /// Abajo a la izquierda, solo cuando hay una versión nueva.
    fn update_button(&self, p: &Palette, cx: &mut Context<Self>) -> Option<Stateful<Div>> {
        let (label, ready): (SharedString, bool) = match &*self.app.update.lock().unwrap() {
            update::State::Ready(release) => (format!("Actualizar a {}", release.version).into(), true),
            update::State::Failed(..) => ("Reintentar actualización".into(), true),
            update::State::Working => ("Actualizando…".into(), false),
            update::State::Idle | update::State::Done => return None,
        };
        let why: Option<SharedString> = match &*self.app.update.lock().unwrap() {
            update::State::Failed(_, error) => Some(error.clone().into()),
            _ => None,
        };
        Some(
            div()
                .id("actualizar")
                .role(Role::Button)
                .aria_label(label.clone())
                .flex()
                .flex_none()
                .items_center()
                .gap(px(9.0))
                .mx(px(10.0))
                .mb(px(10.0))
                .h(px(32.0))
                .px(px(10.0))
                .rounded(px(8.0))
                .bg(rgb(p.accent))
                .text_color(rgb(p.on_accent))
                .font_weight(FontWeight::MEDIUM)
                .child(lucide(Lucide::CircleArrowDown, 17.0))
                .child(div().min_w_0().truncate().child(label))
                .when_some(why, |d, why| d.tooltip(move |window, cx| Tooltip::new(why.clone()).build(window, cx)))
                .map(|d| match ready {
                    true => d.hover(|s| s.opacity(0.85)).on_click(cx.listener(|this, _, _, cx| this.act(Action::Update, cx))),
                    false => d.opacity(0.6),
                }),
        )
    }

    /// Qué columnas caben en el panel activo. Si falta ancho se quita primero "Tipo", luego "Fecha", luego se
    /// estrecha el nombre y, con muy poco, se quita también "Tamaño".
    fn columns_for(&self) -> Columns {
        const SIZE_MIN: f32 = 90.0;
        let w = self.app.view_width;
        let [name, date, kind] = self.columns;
        if w >= name + date + kind + SIZE_MIN {
            Columns { name, date: Some(date), kind: Some(kind), size: true }
        } else if w >= name + date + SIZE_MIN {
            Columns { name, date: Some(date), kind: None, size: true }
        } else if w >= name + SIZE_MIN {
            Columns { name, date: None, kind: None, size: true }
        } else if w >= 140.0 + SIZE_MIN {
            Columns { name: w - SIZE_MIN, date: None, kind: None, size: true }
        } else {
            Columns { name: w.max(60.0), date: None, kind: None, size: false }
        }
    }

    fn header(&mut self, p: &Palette, cx: &mut Context<Self>) -> Div {
        let (cols, slot) = (self.columns_for(), self.app.active);
        let deep = self.app.deep.is_some();
        let binned = is_trash(&self.app.dir());
        let mut header = div()
            .flex()
            .flex_none()
            .h(px(28.0))
            .px(px(2.0))
            .text_size(px(11.5))
            .font_weight(FontWeight::MEDIUM)
            .text_color(rgb(p.dim))
            .on_drag_move(cx.listener(move |this, e: &DragMoveEvent<Resize>, _, cx| {
                let (i, origin) = (e.drag(cx).0, e.drag(cx).1);
                // Con la vista dividida cada cabecera recibe el arrastre de la otra: solo vale la de origen.
                if origin != slot {
                    return;
                }
                let before: f32 = this.columns[..i].iter().sum();
                let width = f32::from(e.event.position.x - e.bounds.left()) - before - 2.0;
                this.columns[i] = width.clamp(80.0, 900.0);
                cx.notify();
            }));
        for (i, (label, by)) in [
            ("Nombre", Sort::Name),
            (if binned { "Eliminado" } else { "Fecha de modificación" }, Sort::Date),
            (if binned { "Ubicación original" } else if deep { "Carpeta" } else { "Tipo" }, Sort::Kind),
            ("Tamaño", Sort::Size),
        ]
        .into_iter()
        .enumerate()
        {
            // Las columnas que no caben en este panel no se dibujan.
            if (i == 1 && cols.date.is_none()) || (i == 2 && cols.kind.is_none()) || (i == 3 && !cols.size) {
                continue;
            }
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
                .on_drag(Resize(i, slot), |_, _, _, cx| cx.new(|_| Empty));
            let width = match i {
                0 => cols.name,
                1 => cols.date.unwrap_or_default(),
                _ => cols.kind.unwrap_or_default(),
            };
            header = header.child(
                div().flex().flex_none().w(px(width)).child(cell).child(handle),
            );
        }
        header
    }

    fn detail_rows(&mut self, range: std::ops::Range<usize>, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let p = theme::palette(self.dark);
        let targets = self.targets.clone();
        let (dx, closed, leaving) = self.exit_motion();
        let deep = self.app.deep.is_some();
        let cols = self.columns_for();
        let binned = is_trash(&self.app.dir());
        // En los resultados de una búsqueda hay cosas de muchas carpetas: ahí no se marca nada.
        let git = self.app.git.lock().unwrap().get(&self.app.dir()).filter(|_| !deep).cloned();
        let bin = self.app.trash.clone();
        let bin = bin.lock().unwrap();
        range
            .filter_map(|line| {
                let row = match line_at(&self.headers, line) {
                    Ok(i) => {
                        let header = &self.headers[i];
                        let above = leaving.iter().filter(|&&r| r < header.row).count() as f32;
                        return Some(
                            div()
                                .flex()
                                .items_end()
                                .w_full()
                                .h(px(ROW))
                                .px(px(10.0))
                                .pb(px(6.0))
                                .top(px(-ROW * closed * above))
                                .text_size(px(12.5))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(rgb(p.accent_text))
                                .child(header.label.clone())
                                .into_any_element(),
                        );
                    }
                    Err(row) => row,
                };
                let e = &self.app.entries[*self.rows.get(row)?];
                let chosen = self.app.selected.contains(&e.path);
                let gone = leaving.contains(&row);
                // Al cerrarse el hueco, lo de debajo sube.
                let above = leaving.iter().filter(|&&r| r < row).count() as f32;
                let name = shown_name(&e.name);
                let thumb = (!e.is_dir && extras::has_thumbnail(&e.path)).then(|| self.app.thumbs.get(&e.path)).flatten();
                let third = match e.path.parent() {
                    _ if binned => bin.get(&e.path).map(|i| i.original_parent.display().to_string()).unwrap_or_default(),
                    Some(parent) if deep => parent.display().to_string(),
                    _ => e.kind(),
                };
                let extra = [
                    format_date(e.modified),
                    third,
                    if e.is_dir { String::new() } else { format_size(e.size) },
                ];
                let icon = e.icon();
                let hidden = e.hidden;
                let mut line = div()
                    .flex()
                    .items_center()
                    .size_full()
                    .rounded(px(8.0))
                    .map(|l| match chosen {
                        true => l.bg(rgb(p.accent)).text_color(rgb(p.on_accent)),
                        false => l.hover(|s| s.bg(rgb(p.hover))),
                    })
                    .child({
                        let name = div()
                            .id("nombre")
                            .flex()
                            .flex_none()
                            .items_center()
                            .gap(px(8.0))
                            .w(px(cols.name))
                            .px(px(8.0))
                            .child(div().flex().flex_none().items_center().justify_center().size(px(22.0)).child(match thumb {
                                Some(image) => {
                                    img(image).opacity(if hidden { 0.5 } else { 1.0 }).max_w(px(22.0)).max_h(px(22.0)).rounded(px(3.0)).into_any_element()
                                }
                                // Los ocultos se ven desvanecidos (el icono mezclando colores, no con opacidad).
                                None if hidden => theme::icon_faded(icon, 18.0, p.accent_text, if chosen { p.accent } else { p.surface }),
                                None => theme::icon(icon, 18.0, p.accent_text),
                            }))
                            .child(div().min_w_0().truncate().when(hidden, |d| d.opacity(0.5)).child(name))
                            .when_some(self.app.tags.get(&e.path), |d, tag| d.child(tag_dot(tag)))
                            .when_some(e.cloud, |d, state| d.child(cloud_mark(state, chosen.then_some(p.on_accent), &p)))
                            .when_some(git.as_ref().and_then(|g| g.get(&e.name)), |d, state| {
                                let color = match state {
                                    git::State::Staged => p.git_staged,
                                    git::State::New => p.git_new,
                                    git::State::Modified => p.git_modified,
                                    git::State::Conflict => p.git_conflict,
                                };
                                let color = if chosen { p.on_accent } else { color };
                                d.child(div().flex_none().ml_auto().text_size(px(10.5)).text_color(rgb(color)).child(state.label()))
                            });
                        // Seleccionada, se arrastra la fila entera.
                        if chosen { name } else { self.draggable(name, row, &targets, cx) }
                    });
                // Some(Some(ancho)): columna fija; Some(None): ocupa lo que sobra; None: no cabe y no se dibuja.
                let slots = [cols.date.map(Some), cols.kind.map(Some), cols.size.then_some(None)];
                for (text, slot) in extra.into_iter().zip(slots) {
                    let Some(width) = slot else { continue };
                    let cell = div()
                        .px(px(8.0))
                        .text_size(px(12.5))
                        .when(!chosen, |c| c.text_color(rgb(p.dim)))
                        .when(hidden, |c| c.opacity(0.5))
                        .truncate()
                        .child(text);
                    line = line.child(match width {
                        Some(width) => cell.flex_none().w(px(width)),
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
        let targets = self.targets.clone();
        let (dx, _, leaving) = self.exit_motion();
        let icon = self.app.icon_size;
        let cols = self.app.grid_cols;
        let cell_w = self.cell_width();
        let mut out = Vec::new();
        for line in range {
            let mut cells = div().flex().gap(px(4.0)).pb(px(4.0)).h(px(icon + 58.0));
            for row in line * cols..((line + 1) * cols).min(self.rows.len()) {
                let e = &self.app.entries[self.rows[row]];
                let (path, name, is_dir, kind) = (e.path.clone(), e.name.clone(), e.is_dir, e.icon());
                let hidden = e.hidden;
                let selected = self.app.selected.contains(&path);
                let thumb = (!is_dir && extras::has_thumbnail(&path)).then(|| self.app.thumbs.get(&path)).flatten();
                let picture = match thumb {
                    Some(image) => {
                        let full = image.size(0);
                        let (w, h) = (u32::from(full.width) as f32, u32::from(full.height) as f32);
                        let fit = (icon * 1.125 / w.max(h)).min(1.0);
                        img(image).opacity(if hidden { 0.5 } else { 1.0 }).w(px(w * fit)).h(px(h * fit)).into_any_element()
                    }
                    None if hidden => theme::icon_faded(kind, icon, p.accent_text, if selected { p.selected } else { p.surface }),
                    None => theme::icon(kind, icon, p.accent_text),
                };
                let tip: SharedString = path.display().to_string().into();
                let cell = div()
                    .id(("celda", row))
                    .relative()
                    .flex()
                    .flex_col()
                    .flex_none()
                    .items_center()
                    .w(px(cell_w))
                    .h(px(icon + 54.0))
                    .rounded(px(8.0))
                    .map(|c| match selected {
                        true => c.bg(rgb(p.selected)),
                        false => c.hover(|s| s.bg(rgb(p.hover))),
                    })
                    .when(leaving.contains(&row), |c| c.left(px(dx)))
                    .tooltip(move |window, cx| Tooltip::new(tip.clone()).build(window, cx))
                    .child({
                        let picture = div()
                            .id("icono")
                            .flex()
                            .items_center()
                            .justify_center()
                            .mt(px(8.0))
                            .h(px(icon))
                            .child(picture);
                        if selected { picture } else { self.draggable(picture, row, &targets, cx) }
                    })
                    .when_some(self.app.tags.get(&path), |c, tag| c.child(tag_dot(tag).absolute().top(px(6.0)).right(px(8.0))))
                    .when_some(e.cloud, |c, state| c.child(cloud_mark(state, None, &p).absolute().top(px(4.0)).left(px(6.0))))
                    // El nombre, centrado y en dos líneas como mucho.
                    .child({
                        let label = div()
                            .id("nombre")
                            .mt(px(8.0))
                            .px(px(5.0))
                            .w_full()
                            .text_center()
                            .text_size(px(12.5))
                            .line_height(px(16.0))
                            .line_clamp(2)
                            .text_ellipsis()
                            .when(hidden, |d| d.opacity(0.5))
                            .child(shown_name(&name));
                        if selected { label } else { self.draggable(label, row, &targets, cx) }
                    });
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
        // Eliminar se va hacia la derecha; restaurar, al revés.
        let side = if self.app.restoring { -2000.0 } else { 2000.0 };
        (out * out * side, close * close * (3.0 - 2.0 * close), rows)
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
        app.sort_entries();
        cx.notify();
    }

    /// "Este equipo": una tarjeta por disco con su espacio libre.
    fn this_pc(&mut self, p: &Palette, cx: &mut Context<Self>) -> Div {
        let volumes = self.app.volumes.lock().map(|v| v.clone()).unwrap_or_default();
        let mut cards = div().flex().flex_wrap().gap(px(12.0)).pt(px(8.0));
        for (i, v) in volumes.into_iter().enumerate() {
            let ratio = if v.total > 0 { v.total.saturating_sub(v.free) as f32 / v.total as f32 } else { 0.0 };
            let text = if v.total > 0 {
                format!("{} libres de {}", format_size(v.free), format_size(v.total))
            } else {
                "No disponible".to_owned()
            };
            let root = v.root.clone();
            let (view, menu_root, down_root) = (cx.entity().downgrade(), v.root.clone(), v.root.clone());
            let menu_open = self.card_menu.as_ref() == Some(&v.root);
            let card =                 div()
                    .id(("unidad", i))
                    .role(Role::Button)
                    .aria_label(v.name.clone())
                    .flex()
                    .flex_col()
                    .gap(px(10.0))
                    .w(px(280.0))
                    .p(px(14.0))
                    .rounded(px(10.0))
                    .bg(rgb(if menu_open { p.selected } else { p.field }))
                    .hover(|s| s.bg(rgb(p.selected)))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(10.0))
                            .child(theme::icon(Icon::Drive, 28.0, p.accent_text))
                            .child(div().truncate().font_weight(FontWeight::MEDIUM).child(v.name)),
                    )
                    .child(div().h(px(8.0)).w_full().rounded(px(4.0)).bg(rgb(p.track)).child(
                        // Rojo cuando queda menos del 10 %.
                        div().h_full().w(gpui::relative(ratio)).rounded(px(4.0)).bg(rgb(if ratio > 0.9 { p.danger } else { p.accent })),
                    ))
                    .child(div().text_size(px(12.0)).text_color(rgb(p.dim)).child(text))
                    .on_click(cx.listener(move |this, _, _, cx| this.act(Action::Go(root.clone()), cx)));
            cards = cards.child(
                div()
                    .id(("menu-unidad", i))
                    .on_mouse_down(
                        MouseButton::Right,
                        cx.listener(move |this, _, _, cx| {
                            this.app.refresh_drive_shell(&down_root);
                            this.card_menu = Some(down_root.clone());
                            cx.notify();
                        }),
                    )
                    .child(card)
                    .context_menu(move |menu, window, cx| drive_menu(menu, &view, &menu_root, window, cx)),
            );
        }
        div().flex().flex_col().flex_1().min_h_0().px(px(12.0)).pt(px(8.0)).child(cards)
    }

    fn file_list(&mut self, width: f32, window: &mut Window, p: &Palette, cx: &mut Context<Self>) -> Div {
        // Con una búsqueda en marcha se ven sus resultados, también desde "Este equipo" o la Configuración.
        let searching_now = self.app.deep.is_some();
        if is_settings(&self.app.dir()) && !searching_now {
            return self.settings_view(window, p, cx);
        }
        if is_this_pc(&self.app.dir()) && !searching_now {
            return self.this_pc(p, cx);
        }
        // La lista sube al cambiar de carpeta. Sin animaciones, t es 1 desde el principio.
        let t = (self.app.changed.elapsed().as_secs_f32() / (self.animation * 1.4).max(0.001)).min(1.0);
        if t < 1.0 {
            window.request_animation_frame();
        }
        let eased = 1.0 - (1.0 - t).powi(3);

        // Qué columnas caben depende del ancho de este panel.
        self.app.view_width = width;
        let count = self.rows.len();
        let slot = self.app.active;
        let list = if self.app.grid {
            self.app.grid_cols = ((width / (self.app.icon_size + 56.0)) as usize).max(1);
            let cols = self.app.grid_cols;
            if let Some(row) = self.app.scroll_to.take() {
                self.scroll.scroll_to_item(row / cols, ScrollStrategy::Nearest);
            }
            uniform_list(format!("cuadricula{slot}"), count.div_ceil(cols), cx.processor(move |this, range, _, cx| this.with_slot(slot, |this| this.grid_rows(range, cx))))
        } else {
            if let Some(row) = self.app.scroll_to.take() {
                self.scroll.scroll_to_item(line_of(&self.headers, row), ScrollStrategy::Nearest);
            }
            uniform_list(format!("detalles{slot}"), count + self.headers.len(), cx.processor(move |this, range, _, cx| this.with_slot(slot, |this| this.detail_rows(range, cx))))
        };

        if self.marquee.is_some() && !cx.has_active_drag() {
            self.marquee = None;
        }
        let selecting = self.marquee.as_ref().is_some_and(|m| m.slot == slot);
        let frame_of = selecting.then(|| self.sweep(window)).flatten();
        if selecting {
            // Sigue al puntero, a la rueda y al desplazamiento automático.
            window.request_animation_frame();
        }

        let view = cx.entity().downgrade();
        let wheel = view.clone();
        let sweeper = view.clone();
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
            .id(format!("lista{slot}"))
            .relative()
            .flex_1()
            .min_h_0()
            .overflow_hidden()
            .child(zoom)
            .child(div().size_full().px(px(EDGE)).child(list.track_scroll(&self.scroll).size_full()))
            .when_some(frame_of, |d, r| {
                let mut fill: gpui::Hsla = rgb(p.accent).into();
                fill.a = 0.18;
                d.child(div().absolute().left(r.origin.x).top(r.origin.y).w(r.size.width).h(r.size.height).bg(fill).border_1().border_color(rgb(p.accent)))
            })
            .on_drag(DragMarquee, move |_, _, window, cx| {
                let ctrl = window.modifiers().control;
                let _ = sweeper.update(cx, |this, cx| {
                    let base = if ctrl { this.app.selected.clone() } else { HashSet::new() };
                    this.marquee = Some(Marquee { slot, start: None, base });
                    cx.notify();
                });
                cx.new(|_| Empty)
            })
            .child(div().absolute().inset_0().child(Scrollbar::vertical(&self.scroll)))
            .capture_any_mouse_down(cx.listener(|this, event: &gpui::MouseDownEvent, window, cx| {
                this.context = None;
                this.press = event.position;
                // El "Nuevo" de Windows se pide antes de abrirse el menú del hueco.
                if event.button == MouseButton::Right {
                    this.app.refresh_new_menu();
                }
                window.focus(&this.focus, cx);
            }))
            .on_click(cx.listener(|this, event: &ClickEvent, window, cx| {
                // Un clic en el hueco, debajo de lo que haya, deselecciona.
                let cell = if this.app.grid { this.app.icon_size + 58.0 } else { ROW };
                let lines = if this.app.grid {
                    this.rows.len().div_ceil(this.app.grid_cols.max(1))
                } else {
                    this.rows.len() + this.headers.len()
                };
                let state = this.scroll.0.borrow();
                let bounds = state.base_handle.bounds();
                let offset = state.base_handle.offset();
                drop(state);
                let at = event.position();
                let y = f32::from(at.y - bounds.top() - offset.y);
                let beside = this.app.grid
                    && f32::from(at.x - bounds.left()) > this.app.grid_cols as f32 * (this.app.view_width / this.app.grid_cols.max(1) as f32);
                let _ = window;
                let margin = at.x < bounds.left() || at.x > bounds.right();
                if y > lines as f32 * cell || beside || margin {
                    this.app.selected.clear();
                    cx.notify();
                }
            }));
        // Soltar en el hueco de la lista deja los archivos en esta carpeta.
        let here = self.app.dir();
        let (wash, frame) = (theme::drop_wash(p), p.accent_text);
        let area = match self.app.deep {
            Some(_) => area,
            None => {
                let outside = here.clone();
                area.on_drop(cx.listener(move |this, files: &DragFiles, window, cx| {
                    let copy = window.modifiers().control;
                    this.drop_files(files.0.to_vec(), here.clone(), copy, cx);
                }))
                // Archivos de otros programas: el área ocupa el hueco y tapa al manejador de la ventana.
                .on_drop(cx.listener(move |this, files: &ExternalPaths, _, cx| {
                    this.drop_files(files.0.to_vec(), outside.clone(), true, cx);
                }))
                // Mientras se arrastra algo de fuera por encima, la lista se tiñe y se enmarca.
                .drag_over::<ExternalPaths>(move |s, _, _, _| {
                    s.bg(wash).border_2().border_color(rgb(frame)).rounded(px(10.0))
                })
            }
        };
        let area = area
            .context_menu(move |menu, window, cx| match view.upgrade() {
                Some(this) => {
                    let parts = this.read(cx).menu_parts();
                    assemble(menu.min_w(px(230.0)), parts, &view, window, cx)
                }
                None => menu,
            })
            .occlude(true);

        div()
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .pt(px(8.0 + 16.0 * (1.0 - eased)))
            .when_some(self.app.error.clone(), |d, error| d.child(div().px(px(EDGE)).text_color(rgb(p.danger)).child(error)))
            .when(!self.app.grid, |d| d.child(div().flex().flex_col().flex_none().px(px(EDGE)).child(self.header(p, cx))))
            .when(self.rows.is_empty() && self.app.deep.is_some(), |d| {
                let running = self.app.deep.as_ref().is_some_and(|s| !s.finished());
                let message = if let Some(shown) = self.app.shown() {
                    match shown {
                        extras::Shown::Tag(_) => "No queda nada con esta etiqueta".to_owned(),
                        extras::Shown::Recent => "No hay archivos recientes".to_owned(),
                    }
                } else if self.app.search_everywhere && self.app.index_pending {
                    "Indexando el equipo…".to_owned()
                } else if running { "Buscando…".to_owned() } else { format!("Sin resultados para «{}»", self.app.search.trim()) };
                d.child(div().px(px(EDGE + 8.0)).py(px(14.0)).text_size(px(13.0)).text_color(rgb(p.dim)).child(message))
            })
            .child(area)
    }

    fn status_bar(&mut self, selected: usize, p: &Palette, cx: &mut Context<Self>) -> Div {
        let total = self.rows.len();
        let text = if self.app.loading.is_some() && total == 0 {
            "Cargando…".to_owned()
        } else if self.app.deep.as_ref().is_some_and(|s| !s.finished()) {
            format!("Buscando… {} encontrados", thousands(total))
        } else if let (true, Some(index)) = (self.app.search_everywhere, &self.app.index) {
            match index.status() {
                (false, n) => format!("Indexando el equipo… {} elementos (ya se puede buscar cuando termine)", thousands(n)),
                (true, n) if self.app.search.trim().is_empty() => format!("Escribe para buscar en todo el equipo ({} elementos indexados)", thousands(n)),
                (true, n) => format!("{} resultados (de {} elementos indexados)", thousands(total), thousands(n)),
            }
        } else if let Some(shown) = self.app.shown() {
            match shown {
                extras::Shown::Tag(tag) => format!("Etiqueta {}: {total}", tags::COLORS[tag].0),
                extras::Shown::Recent => format!("Recientes: {total}"),
            }
        } else if is_settings(&self.app.dir()) {
            "Configuración".to_owned()
        } else if is_this_pc(&self.app.dir()) {
            format!("{} unidades", self.app.volumes.lock().map_or(0, |v| v.len()))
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
            // Alto fijo: la lista no salta cuando aparecen los botones.
            .h(px(36.0))
            .px(px(12.0))
            .text_size(px(11.5))
            .text_color(rgb(p.dim))
            .child(text)
            .child(div().flex_1())
            .child(self.actions(selected, p, cx).text_color(rgb(p.text)));
        bar
    }

    /// Tarjeta abajo a la derecha con el trabajo en curso; se puede plegar y cancelar.
    fn job_card(&self, p: &Palette, cx: &mut Context<Self>) -> Option<Stateful<Div>> {
        let (_, progress) = self.app.job.as_ref()?;
        let progress = progress.clone();
        let (bytes, all) = (progress.bytes.load(Relaxed), progress.total_bytes.load(Relaxed));
        let fraction = if all > 0 { (bytes as f32 / all as f32).min(1.0) } else { 0.0 };
        let (files, total_files) = (progress.files.load(Relaxed), progress.total_files.load(Relaxed));
        let label = match progress.label() {
            l if l.is_empty() => "Trabajando".to_owned(),
            l => l,
        };
        let title = if all > 0 { format!("{label} {}%", (fraction * 100.0) as u32) } else { format!("{label}…") };
        let button = |id: &'static str, icon: Lucide, name: &'static str| {
            div()
                .id(id)
                .role(Role::Button)
                .aria_label(name)
                .flex()
                .items_center()
                .justify_center()
                .size(px(22.0))
                .rounded(px(6.0))
                .hover(|s| s.bg(rgb(p.hover)))
                .child(lucide(icon, 13.0))
        };
        let collapsed = self.job_collapsed;
        let header = div()
            .flex()
            .items_center()
            .gap(px(4.0))
            .child(div().flex_1().font_weight(FontWeight::MEDIUM).child(title))
            .child(
                button("trabajo-plegar", if collapsed { Lucide::ChevronUp } else { Lucide::ChevronDown }, "Mostrar u ocultar detalles")
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.job_collapsed = !this.job_collapsed;
                        cx.notify();
                    })),
            )
            .child(
                button("trabajo-cancelar", Lucide::X, "Cancelar")
                    .on_click(cx.listener(move |_, _, _, _| progress.cancel.store(true, Relaxed))),
            );
        let track = div()
            .h(px(6.0))
            .w_full()
            .rounded(px(3.0))
            .bg(rgb(p.track))
            .child(div().h_full().w(gpui::relative(fraction)).rounded(px(3.0)).bg(rgb(p.accent)));
        let details = div().text_size(px(11.5)).text_color(rgb(p.dim)).child(match all {
            0 => "Calculando…".to_owned(),
            _ => format!(
                "{} de {} archivos, {} de {}",
                files,
                total_files,
                format_size(bytes),
                format_size(all)
            ),
        });
        Some(
            div()
                .id("trabajo")
                .absolute()
                .right(px(16.0))
                .bottom(px(40.0))
                .w(px(300.0))
                .flex()
                .flex_col()
                .gap(px(8.0))
                .p(px(12.0))
                .rounded(px(12.0))
                .bg(rgb(p.chrome))
                .border_1()
                .border_color(rgb(p.line))
                .text_size(px(12.5))
                .occlude()
                .child(header)
                .child(track)
                .when(!collapsed, |c| c.child(details)),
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
        // Al cerrarse ya estaba abierto del todo; no se toca `dialog_opened` para que el siguiente anime.
        let opening = match closed_at {
            Some(_) => 1.0,
            None => {
                let opened = *self.app.dialog_opened.get_or_insert_with(Instant::now);
                self.progress(opened)
            }
        };
        let closing = closed_at.map(|at| self.progress(at));
        if closing.is_some() || opening < 1.0 {
            window.request_animation_frame();
        }

        let heading = match &dialog {
            Dialog::Rename(..) => "Cambiar nombre",
            Dialog::NewFolder(_) => "Nueva carpeta",
            Dialog::BulkRename(..) => "Cambiar varios nombres",
            Dialog::Delete(_) => "Eliminar",
            Dialog::Purge(_) => "Eliminar para siempre",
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
            Dialog::Purge(paths) => {
                body = body
                    .child(div().child(format!("¿Eliminar {} elementos para siempre?", paths.len())))
                    .child(small("No se puede deshacer.".into()));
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
            buttons = buttons.child(pill("aceptar", "Aceptar", p.accent, p.on_accent).on_click(cx.listener(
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
        if let [one] = &self.targets.clone()[..]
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
        // Lo que sale de la ventana de páginas se suelta después, cuando `quick` ya no está prestado.
        let mut evicted: Vec<Arc<RenderImage>> = Vec::new();
        let mut page_label: Option<String> = None;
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
            Shown::Document(view) => {
                const GAP: f32 = 10.0;
                let n = view.pages.len();
                // Medidas en pantalla de cada página (con una sola, se ajusta a la vista entera).
                let shown: Vec<(f32, f32)> = view
                    .doc
                    .sizes
                    .iter()
                    .map(|&(w, h)| {
                        let k = if n == 1 { (aw / w).min(content / h) } else { aw / w };
                        let k = k.min(1.0);
                        (w * k, h * k)
                    })
                    .collect();
                let (mut tops, mut y) = (Vec::with_capacity(n), 0.0f32);
                for &(_, h) in &shown {
                    tops.push(y);
                    y += h + GAP;
                }
                let heights: Vec<f32> = shown.iter().map(|s| s.1).collect();
                let scrolled = -f32::from(view.scroll.offset().y);
                let (first, last) = extras::visible_pages(&tops, &heights, scrolled, content);
                // Se mantienen las que se ven, las 2 siguientes y las 2 anteriores; el resto suelta su imagen.
                let (lo, hi, order) = extras::load_plan(first, last, n);
                view.keep = (lo, hi);
                for (i, slot) in view.pages.iter_mut().enumerate() {
                    if (i < lo || i > hi) && let Some(image) = slot.take() {
                        evicted.push(image);
                    }
                }
                let needed: Vec<usize> = order.into_iter().filter(|&i| view.pages[i].is_none()).collect();
                if needed != view.requested {
                    view.doc.want(needed.clone());
                    view.requested = needed;
                }
                page_label = Some(format!("Página {} de {n}", first + 1));
                // Solo se montan las páginas de la ventana; el resto es un hueco con su altura exacta.
                let mut list = div()
                    .id(SharedString::from(path.display().to_string()))
                    .flex()
                    .flex_col()
                    .items_center()
                    .size_full()
                    .overflow_y_scroll()
                    .track_scroll(&view.scroll)
                    .child(div().flex_none().h(px(tops[lo])));
                for i in lo..=hi {
                    let (w, h) = shown[i];
                    list = list.child(match &view.pages[i] {
                        Some(image) => img(image.clone()).w(px(w)).h(px(h)).flex_none().mb(px(GAP)).into_any_element(),
                        // Hasta que llega, un marco del tamaño exacto: nada se mueve al cargarse.
                        None => div()
                            .flex()
                            .flex_none()
                            .items_center()
                            .justify_center()
                            .w(px(w))
                            .h(px(h))
                            .mb(px(GAP))
                            .rounded(px(4.0))
                            .bg(rgb(p.field))
                            .text_color(rgb(p.dim))
                            .child(format!("Página {}", i + 1))
                            .into_any_element(),
                    });
                }
                let below = (y - tops[hi] - heights[hi] - GAP).max(0.0);
                list.child(div().flex_none().h(px(below))).into_any_element()
            }
            Shown::Sheet(view) => {
                let names = view.names.clone().unwrap_or_default();
                if view.names.is_none() {
                    message("Cargando…")
                } else if names.is_empty() {
                    message("No se pudo leer la hoja de cálculo")
                } else {
                    let current = view.current.min(names.len() - 1);
                    if !view.sheets.contains_key(&current) && view.requested != Some(current) {
                        view.book.want(current);
                        view.requested = Some(current);
                    }
                    let mut tabs = div().flex().flex_none().gap(px(6.0)).pb(px(8.0)).overflow_hidden();
                    for (i, name) in names.iter().enumerate() {
                        let on = i == current;
                        tabs = tabs.child(
                            div()
                                .id(("hoja", i))
                                .px(px(10.0))
                                .h(px(26.0))
                                .flex()
                                .items_center()
                                .rounded(px(6.0))
                                .text_size(px(12.5))
                                .cursor_pointer()
                                .when(on, |d| d.bg(rgb(p.selected)))
                                .when(!on, |d| d.text_color(rgb(p.dim)).hover(|s| s.bg(rgb(p.hover))))
                                .child(name.clone())
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    if let Some(Shown::Sheet(v)) = this.app.quick.as_mut().map(|q| &mut q.shown) {
                                        v.current = i;
                                        v.scroll = gpui::UniformListScrollHandle::new();
                                    }
                                    cx.notify();
                                })),
                        );
                    }
                    let grid: AnyElement = match view.sheets.get(&current).cloned() {
                        None => div().text_color(rgb(p.dim)).child("Cargando…").into_any_element(),
                        Some(sheet) => {
                            let total: f32 = 48.0 + sheet.widths.iter().sum::<f32>();
                            let (line, dim, field) = (p.line, p.dim, p.field);
                            let scroll = view.scroll.clone();
                            let rows = sheet.rows.len();
                            let list = uniform_list(
                                SharedString::from(format!("hoja{current}")),
                                rows,
                                move |range: std::ops::Range<usize>, _, _| {
                                    range
                                        .filter(|&r| r < sheet.rows.len())
                                        .map(|r| {
                                            let mut row = div()
                                                .flex()
                                                .h(px(24.0))
                                                .w(px(total))
                                                .border_b_1()
                                                .border_color(rgb(line))
                                                .child(
                                                    div()
                                                        .flex_none()
                                                        .w(px(48.0))
                                                        .px(px(6.0))
                                                        .bg(rgb(field))
                                                        .text_color(rgb(dim))
                                                        .text_size(px(11.5))
                                                        .flex()
                                                        .items_center()
                                                        .justify_end()
                                                        .child((r + 1).to_string()),
                                                );
                                            for (c, w) in sheet.widths.iter().enumerate() {
                                                row = row.child(
                                                    div()
                                                        .flex_none()
                                                        .w(px(*w))
                                                        .px(px(8.0))
                                                        .flex()
                                                        .items_center()
                                                        .overflow_hidden()
                                                        .whitespace_nowrap()
                                                        .child(SharedString::from(sheet.rows[r].get(c).cloned().unwrap_or_default())),
                                                );
                                            }
                                            row
                                        })
                                        .collect()
                                },
                            )
                            .with_horizontal_sizing_behavior(gpui::ListHorizontalSizingBehavior::Unconstrained)
                            .with_width_from_item((rows > 0).then_some(0))
                            .track_scroll(&scroll)
                            .size_full();
                            div()
                                .relative()
                                .size_full()
                                .text_size(px(12.5))
                                .child(list)
                                .child(div().absolute().inset_0().child(Scrollbar::vertical(&scroll)))
                                .into_any_element()
                        }
                    };
                    div().flex().flex_col().size_full().child(tabs).child(div().flex_1().min_h_0().child(grid)).into_any_element()
                }
            }
            Shown::Text(view) => {
                let count = view.lines.len();
                // Al acercarse al final de lo cargado se pide el siguiente tramo.
                if !view.done && !view.requested && view.text.len() < TEXT_CAP
                    && ((-f32::from(view.scroll.0.borrow().base_handle.offset().y) / 18.0) as usize) + 300 >= count
                    && let Some(loader) = &view.loader
                {
                    loader.more();
                    view.requested = true;
                }
                if view.text.len() >= TEXT_CAP {
                    view.done = true;
                }
                let longest = view.longest;
                let scroll = view.scroll.clone();
                let more = !view.done;
                let list = uniform_list(
                    SharedString::from(path.display().to_string()),
                    count,
                    cx.processor(|this, range: std::ops::Range<usize>, _, _| {
                        let Some(Shown::Text(view)) = this.app.quick.as_ref().map(|q| &q.shown) else {
                            return Vec::new();
                        };
                        range
                            .filter(|&i| i < view.lines.len())
                            .map(|i| {
                                div()
                                    .h(px(18.0))
                                    .px(px(4.0))
                                    .whitespace_nowrap()
                                    .child(SharedString::from(view.line(i).replace('\t', "    ")))
                            })
                            .collect()
                    }),
                )
                .with_horizontal_sizing_behavior(gpui::ListHorizontalSizingBehavior::Unconstrained)
                .with_width_from_item((count > 0).then_some(longest))
                .track_scroll(&scroll)
                .size_full();
                let _ = more;
                div()
                    .size_full()
                    .font_family("Consolas")
                    .text_size(px(12.5))
                    .child(list)
                    .child(div().absolute().inset_0().child(Scrollbar::vertical(&scroll)))
                    .into_any_element()
            }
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
        self.app.garbage.extend(evicted);
        if ended {
            self.app.close_quick();
        }
        if let Some(label) = page_label {
            head = head.child(div().flex_none().text_size(px(12.5)).text_color(rgb(p.dim)).child(label));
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
                // El fondo del vídeo es negro en los dos temas.
                .text_color(rgb(theme::palette(true).dim))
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
        .child(line(track, p.track))
        .child(line(track * part, p.accent))
        .child(
            div()
                .absolute()
                .top(px(5.0))
                .left(px(track * part - 7.0))
                .size(px(14.0))
                .rounded(px(7.0))
                .bg(rgb(p.text)),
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
        if let Some(id) = self.app.shell_invoke.take() {
            // Cada orden pertenece al menú de su rango: el de un archivo o el "Nuevo" del hueco.
            let owner = if id >= shellmenu::NEW_FIRST {
                self.app.shell_new_for = None;
                self.app.shell_new.take()
            } else {
                self.app.shell.take()
            };
            if let Some(menu) = owner {
                let hwnd = match HasWindowHandle::window_handle(window).map(|h| h.as_raw()) {
                    Ok(RawWindowHandle::Win32(handle)) => handle.hwnd.get(),
                    _ => 0,
                };
                // Lo creado por el "Nuevo ▸" de Windows llega con el nombre por defecto: se abre el cambio de
                // nombre sobre ello, con el texto seleccionado, para escribir otro o dar Intro.
                let creates = id >= shellmenu::NEW_FIRST;
                let dir = self.app.dir();
                // En una tarea (fuera del repintado): la orden puede abrir diálogos y tardar.
                cx.spawn(async move |this, cx| {
                    let list = |dir: &Path| -> HashSet<PathBuf> { fs::read_dir(dir).map(|d| d.flatten().map(|e| e.path()).collect()).unwrap_or_default() };
                    let before = if creates { list(&dir) } else { HashSet::new() };
                    menu.invoke(id, hwnd);
                    if !creates {
                        return;
                    }
                    // Windows termina de crear el archivo justo al volver; se espera un momento a verlo.
                    for _ in 0..20 {
                        let added: Vec<PathBuf> = list(&dir).difference(&before).cloned().collect();
                        if let [new] = added.as_slice() {
                            let new = new.clone();
                            let _ = this.update(cx, |this, cx| {
                                this.app.rename_new(new);
                                cx.notify();
                            });
                            return;
                        }
                        cx.background_executor().timer(Duration::from_millis(50)).await;
                    }
                })
                .detach();
            }
        }
        if self.dragging.is_some() {
            if !cx.has_active_drag() {
                self.dragging = None;
            } else {
                window.request_animation_frame();
                let hwnd = match HasWindowHandle::window_handle(window).map(|h| h.as_raw()) {
                    Ok(RawWindowHandle::Win32(handle)) => handle.hwnd.get(),
                    _ => 0,
                };
                // Al salir de la ventana el arrastre pasa a ser el de Windows y suelta en otros programas.
                if hwnd != 0 && extras::cursor_outside(hwnd) {
                    if let Some(files) = self.dragging.take() {
                        cx.stop_active_drag(window);
                        // En una tarea (fuera del repintado) porque el arrastre de Windows es modal.
                        cx.spawn(async move |_, _| extras::drag_out(&files)).detach();
                    }
                }
            }
        }
        if let Some((_, since)) = &self.app.leaving {
            if self.animation == 0.0 || since.elapsed().as_secs_f32() >= SLIDE + COLLAPSE {
                self.app.finish_delete();
            } else {
                window.request_animation_frame();
            }
        }
        if let Some((t, _)) = &self.app.reordered {
            if self.animation == 0.0 || t.elapsed().as_secs_f32() >= REORDER {
                self.app.reordered = None;
            } else {
                window.request_animation_frame();
            }
        }
        if self.animation > 0.0 && self.app.spin.is_some_and(|t| t.elapsed().as_secs_f32() < 0.6) {
            window.request_animation_frame();
        }
        if let Some(text) = self.app.copy_text.take() {
            cx.write_to_clipboard(ClipboardItem::new_string(text));
        }
        let updated = matches!(*self.app.update.lock().unwrap(), update::State::Done);
        if updated {
            *self.app.update.lock().unwrap() = update::State::Idle;
            let reopen = std::env::current_exe().and_then(|exe| std::process::Command::new(exe).arg(format!("--despues-de={}", std::process::id())).spawn());
            self.app.quit = reopen.is_ok();
        }
        if std::mem::take(&mut self.app.quit) && self.may_close(window) {
            window.remove_window();
        }

        // Los campos de texto.
        if let Some(since) = self.closing {
            if since.elapsed().as_secs_f32() >= self.animation * 1.4 {
                self.finish_close();
            } else {
                window.request_animation_frame();
            }
        }
        if self.app.deep.as_ref().is_some_and(|s| !s.finished()) {
            window.request_animation_frame();
        }
        if std::mem::take(&mut self.app.focus_search) {
            self.search.update(cx, |s, cx| s.focus(window, cx));
        }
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

        self.refresh_rows();
        let selected = self.targets.len();
        let p = theme::palette(self.dark);
        let width = f32::from(window.viewport_size().width);
        let title_bar = self.title_bar(width, window, &p, cx);
        let top_bar = self.top_bar(width, &p, cx);
        let sidebar = self.sidebar(&p, cx);
        let split = self.app.other.is_some();
        // Reparto del ancho. Al cerrarse un panel, el suyo se encoge hasta 0 y el divisor desaparece.
        let avail = width - SIDEBAR;
        let mine = self.app.active;
        let mine_left = (mine == 0) != self.flipped;
        let shrink = self.closing.map_or(0.0, |t| {
            let x = (t.elapsed().as_secs_f32() / (self.animation * 1.4).max(0.001)).min(1.0);
            1.0 - (1.0 - x).powi(3)
        });
        let divider_w = if split { DIVIDER * (1.0 - shrink) } else { 0.0 };
        let panes_w = (avail - divider_w).max(200.0);
        let (left_w, right_w) = (panes_w * self.split_ratio, panes_w * (1.0 - self.split_ratio));
        let their_w = (if mine_left { right_w } else { left_w }) * (1.0 - shrink);
        let mine_w = if split { panes_w - their_w } else { avail };
        let list = self.file_list((mine_w - 24.0).max(0.0), window, &p, cx);
        let content = if split {
            // El panel que no está activo se construye con su estado como actual y se deja todo como estaba.
            let my_title = self.app.dir().display().to_string();
            self.swap_panes();
            let their_list = self.file_list((their_w - 24.0).max(0.0), window, &p, cx);
            let their_title = self.app.dir().display().to_string();
            self.swap_panes();
            let (mine_frame, their_frame) = (self.pane_frame(mine, mine_w, my_title, list, true, &p, cx), self.pane_frame(mine ^ 1, their_w, their_title, their_list, false, &p, cx));
            let (left, right) = if mine_left { (mine_frame, their_frame) } else { (their_frame, mine_frame) };
            let divider = div()
                .id("divisor")
                .flex()
                .flex_none()
                .justify_center()
                .w(px(divider_w))
                .h_full()
                .overflow_hidden()
                .cursor_col_resize()
                .hover(|s| s.bg(rgb(p.hover)))
                .child(div().w(px(1.0)).h_full().bg(rgb(p.line)))
                .on_drag(DragSplit, |_, _, _, cx| cx.new(|_| Empty));
            div()
                .id("paneles")
                .flex()
                .flex_1()
                .min_w_0()
                .min_h_0()
                // Arrastrar el divisor reparte el ancho: el de la izquierda se lleva la parte que queda a su izquierda.
                .on_drag_move(cx.listener(|this, e: &DragMoveEvent<DragSplit>, _, cx| {
                    let total = (f32::from(e.bounds.size.width) - DIVIDER).max(1.0);
                    let x = f32::from(e.event.position.x - e.bounds.left()) - DIVIDER / 2.0;
                    this.split_ratio = (x / total).clamp(0.2, 0.8);
                    cx.notify();
                }))
                .child(left)
                .child(divider)
                .child(right)
                .into_any_element()
        } else {
            list.into_any_element()
        };
        let status = self.status_bar(selected, &p, cx);
        let card = self.job_card(&p, cx);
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
            .capture_any_mouse_down(cx.listener(|this, _, _, cx| {
                if this.sidebar_menu.take().is_some() | this.card_menu.take().is_some() {
                    cx.notify();
                }
            }))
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
                div().flex().flex_col().flex_1().min_w_0().child(content).child(status),
            ))
            .children(card)
            .children(quick)
            .children(dialog)
    }
}
