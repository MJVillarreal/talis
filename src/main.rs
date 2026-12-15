#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod extras;
mod ops;
mod player;
mod theme;
mod zips;

use std::{
    collections::HashSet,
    os::windows::process::CommandExt,
    fs,
    path::{Path, PathBuf},
    sync::{Arc, atomic::Ordering::Relaxed, mpsc},
    time::{Duration, Instant, SystemTime},
};

use eframe::egui::{self, Key, Modifiers};
use egui_extras::{Column, TableBuilder};
use theme::{ACCENT, Icon, Lucide, lucide};

fn main() -> eframe::Result {
    let options = eframe::NativeOptions {
        // Sin sincronizado de OpenGL: el ritmo lo pone pace_frames.
        glow_options: eframe::egui_glow::GlowConfiguration { vsync: false, ..Default::default() },
        viewport: egui::ViewportBuilder::default()
            .with_inner_size([1100.0, 700.0])
            .with_min_inner_size([760.0, 420.0])
            // La barra de título va en la fila de pestañas.
            .with_decorations(false),
        ..Default::default()
    };
    let result = eframe::run_native(
        "Explorador",
        options,
        Box::new(|cc| {
            theme::apply(&cc.egui_ctx);
            Ok(Box::new(App::new(&cc.egui_ctx, cc.storage)))
        }),
    );
    // Lo extraído de ZIP para abrir o copiar.
    let _ = fs::remove_dir_all(zips::temp_root());
    result
}

struct Entry {
    path: PathBuf,
    name: String,
    is_dir: bool,
    hidden: bool,
    size: u64,
    modified: Option<SystemTime>,
}

impl Entry {
    fn kind(&self) -> String {
        if self.is_dir {
            return "Carpeta de archivos".into();
        }
        match self.path.extension() {
            Some(e) => format!("Archivo {}", e.to_string_lossy().to_uppercase()),
            None => "Archivo".into(),
        }
    }

    fn icon(&self) -> Icon {
        if self.is_dir {
            return Icon::Folder;
        }
        let ext = self.path.extension().unwrap_or_default();
        let (r, g, b) = match ext.to_string_lossy().to_lowercase().as_str() {
            "png" | "jpg" | "jpeg" | "gif" | "bmp" | "webp" | "svg" => (46, 160, 110),
            "mp3" | "wav" | "flac" | "ogg" => (222, 100, 50),
            "mp4" | "mkv" | "avi" | "mov" => (140, 90, 210),
            "zip" | "rar" | "7z" | "tar" | "gz" => (190, 140, 30),
            "exe" | "msi" | "bat" => (60, 130, 215),
            "pdf" => (210, 60, 60),
            _ => (150, 150, 155),
        };
        Icon::File(egui::Color32::from_rgb(r, g, b))
    }
}

impl From<fs::DirEntry> for Entry {
    fn from(e: fs::DirEntry) -> Self {
        use std::os::windows::fs::MetadataExt;
        let path = e.path();
        let meta = e.metadata().ok();
        Entry {
            name: e.file_name().to_string_lossy().into_owned(),
            // Consultar el disco solo en enlaces: el listado ya dice si es carpeta.
            is_dir: match &meta {
                Some(m) if !m.file_type().is_symlink() => m.is_dir(),
                _ => path.is_dir(),
            },
            hidden: meta.as_ref().is_some_and(|m| m.file_attributes() & 0x2 != 0),
            size: meta.as_ref().map_or(0, |m| m.len()),
            modified: meta.and_then(|m| m.modified().ok()),
            path,
        }
    }
}

// Se llama desde otro hilo: una carpeta de red lenta no congela la ventana.
fn read_entries(dir: &Path) -> std::io::Result<Vec<Entry>> {
    Ok(fs::read_dir(dir)?.filter_map(Result::ok).map(Entry::from).collect())
}

fn format_size(bytes: u64) -> String {
    let units = ["B", "KB", "MB", "GB", "TB"];
    let (mut n, mut i) = (bytes as f64, 0);
    while n >= 1024.0 && i < units.len() - 1 {
        n /= 1024.0;
        i += 1;
    }
    if i == 0 {
        format!("{bytes} B")
    } else {
        format!("{n:.1} {}", units[i])
    }
}

fn format_date(time: Option<SystemTime>) -> String {
    time.and_then(|t| jiff::Timestamp::try_from(t).ok())
        .map(|t| {
            t.to_zoned_datetime(jiff::tz::TimeZone::system())
                .strftime("%d/%m/%Y %H:%M")
                .to_string()
        })
        .unwrap_or_default()
}

fn title(path: &Path) -> String {
    path.file_name()
        .unwrap_or(path.as_os_str())
        .to_string_lossy()
        .into_owned()
}

#[derive(Clone, Copy, PartialEq)]
enum Sort {
    Name,
    Date,
    Kind,
    Size,
}

struct Tab {
    history: Vec<PathBuf>,
    pos: usize,
}

impl Tab {
    fn path(&self) -> &Path {
        &self.history[self.pos]
    }
}

#[derive(Clone)]
enum Dialog {
    Rename(PathBuf, String),
    NewFolder(String),
    Delete(Vec<PathBuf>),
    Message(String),
    /// Origen, destino, si se mueve y cuántos nombres ya existen.
    Conflict(Vec<PathBuf>, PathBuf, bool, usize),
    /// El tamaño de las carpetas se calcula en otro hilo.
    Properties(PathBuf, Arc<ops::Progress>),
    BulkRename(Vec<PathBuf>, String),
}

#[derive(Clone, Copy, PartialEq)]
enum Policy {
    Replace,
    Skip,
    KeepBoth,
}

enum Shown {
    Loading,
    Pages(Vec<egui::TextureHandle>),
    Text(String),
    /// Fotogramas con su duración y desde cuándo se reproducen.
    Frames(Vec<(egui::TextureHandle, f32)>, Instant),
    /// El reproductor se crea al dibujar, cuando ya se sabe dónde va.
    Media(PathBuf, Option<player::Player>),
    Nothing(&'static str),
}

struct Quick {
    /// Para animar la entrada y la salida.
    opened: Instant,
    closing: Option<Instant>,
    path: PathBuf,
    result: mpsc::Receiver<extras::Preview>,
    shown: Shown,
}

/// Resultado de un trabajo en otro hilo.
#[derive(Default)]
struct Done {
    errors: Vec<String>,
    /// Pares (ruta actual, ruta anterior) que Ctrl+Z puede devolver.
    moved: Vec<(PathBuf, PathBuf)>,
    /// Extraídos de un ZIP, para dejar en el portapapeles o para abrir.
    clipboard: Vec<PathBuf>,
    open: Vec<PathBuf>,
}

/// Lo que pide la interfaz; se aplica al terminar de dibujar.
enum Action {
    Go(PathBuf),
    Activate(PathBuf),
    Back,
    Forward,
    Up,
    Reload,
    NewTab,
    CloseTab(usize),
    SwitchTab(usize),
    Open,
    Cut,
    Copy,
    Paste,
    Rename,
    Delete,
    NewFolder,
    SortBy(Sort),
    SelectAll,
    EditAddress,
    Click(usize, Modifiers),
    Context(usize),
    Step(isize, Modifiers),
    Undo,
    OpenInTab(PathBuf),
    OpenWith,
    CopyPath,
    Properties,
    FolderProperties,
    ToggleGrid,
    DeepSearch,
    Type(String),
    Preview,
}

struct App {
    tabs: Vec<Tab>,
    current: usize,
    entries: Vec<Entry>,
    selected: HashSet<PathBuf>,
    anchor: usize,
    cursor: usize,
    scroll_to: Option<usize>,
    address: String,
    editing_address: bool,
    /// Cuándo cambió la carpeta a la vista, para animar su entrada.
    changed: std::time::Instant,
    focus_address: bool,
    search: String,
    error: Option<String>,
    sort: (Sort, bool),
    show_hidden: bool,
    places: Vec<(Icon, String, PathBuf)>,
    job: Option<(mpsc::Receiver<Done>, Arc<ops::Progress>)>,
    undo: Vec<Vec<(PathBuf, PathBuf)>>,
    grid: bool,
    grid_cols: usize,
    /// Posición y alto visibles de la cuadrícula.
    grid_view: (f32, f32),
    thumbs: extras::Thumbs,
    deep: Option<extras::Search>,
    watch: Option<extras::Watch>,
    reloaded: Instant,
    typed: (String, Instant),
    /// Lo que se está arrastrando y la carpeta que hay bajo el puntero.
    drag: Vec<PathBuf>,
    drop_on: Option<PathBuf>,
    ctx: egui::Context,
    /// Listado de la carpeta que llega desde otro hilo.
    loading: Option<mpsc::Receiver<std::io::Result<Vec<Entry>>>>,
    /// La próxima lista es de una carpeta recién abierta: arriba y con animación.
    fresh: bool,
    quick: Option<Quick>,
    /// Identificador de la ventana, para incrustar el reproductor.
    window: isize,
    icon_size: f32,
    /// Carpeta sobre la que se está esperando al arrastrar.
    spring: Option<(PathBuf, Instant)>,
    list_rect: egui::Rect,
    dialog: Option<Dialog>,
    /// Diálogo ya resuelto que se está cerrando.
    fading: Option<(Dialog, Instant)>,
    dialog_opened: Option<Instant>,
    last_frame: Instant,
    /// Lo que se está yendo de la lista antes de ir a la papelera.
    leaving: Option<(Vec<PathBuf>, Instant)>,
}

fn places() -> Vec<(Icon, String, PathBuf)> {
    let mut list = Vec::new();
    if let Some(home) = std::env::home_dir() {
        list.push((Icon::Symbol(Lucide::House), "Inicio".to_owned(), home.clone()));
        for (symbol, label, folder) in [
            (Lucide::Monitor, "Escritorio", "Desktop"),
            (Lucide::Download, "Descargas", "Downloads"),
            (Lucide::FileText, "Documentos", "Documents"),
            (Lucide::Image, "Imágenes", "Pictures"),
            (Lucide::Music, "Música", "Music"),
            (Lucide::Video, "Vídeos", "Videos"),
        ] {
            let path = home.join(folder);
            if path.is_dir() {
                list.push((Icon::Symbol(symbol), label.to_owned(), path));
            }
        }
    }
    for letter in 'A'..='Z' {
        let drive = PathBuf::from(format!("{letter}:\\"));
        if drive.exists() {
            list.push((Icon::Drive, format!("Disco local ({letter}:)"), drive));
        }
    }
    list
}

/// Fila del panel lateral.
fn place_row(ui: &mut egui::Ui, icon: Icon, label: &str, current: bool) -> egui::Response {
    let size = egui::vec2(ui.available_width(), 30.0);
    let (rect, response) = ui.allocate_exact_size(size, egui::Sense::click());
    response.widget_info(|| {
        egui::WidgetInfo::selected(egui::Role::Button, true, current, label)
    });
    let p = theme::palette(ui.visuals().dark_mode);
    let ctx = ui.ctx();
    let hover = ctx.animate_bool(response.id, response.hovered() || response.has_focus());
    let active = ctx.animate_bool(response.id.with("actual"), current);
    let painter = ui.painter();
    painter.rect_filled(rect, 8.0, p.hover.gamma_multiply(hover));
    painter.rect_filled(rect, 8.0, p.selected.gamma_multiply(active));
    let icon_rect = egui::Rect::from_center_size(
        egui::pos2(rect.left() + 19.0, rect.center().y),
        egui::Vec2::splat(17.0),
    );
    theme::paint(painter, icon_rect, icon);
    painter.text(
        egui::pos2(rect.left() + 36.0, rect.center().y),
        egui::Align2::LEFT_CENTER,
        label,
        egui::FontId::proportional(13.5),
        p.text,
    );
    response
}

/// Título de una sección del panel lateral.
fn section(ui: &mut egui::Ui, text: &str) {
    let dim = theme::palette(ui.visuals().dark_mode).dim;
    ui.add_space(8.0);
    ui.horizontal(|ui| {
        ui.add_space(10.0);
        ui.label(egui::RichText::new(text).font(theme::semibold(11.5)).color(dim));
    });
    ui.add_space(2.0);
}

/// Botón de barra: solo icono, con nombre accesible y descripción al pasar el ratón.
fn tool_button(ui: &mut egui::Ui, enabled: bool, icon: Lucide, tip: &str) -> bool {
    let button = egui::Button::new(lucide(icon)).min_size(egui::vec2(32.0, 30.0));
    let response = ui.add_enabled(enabled, button);
    response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, enabled, tip));
    response.on_hover_text(tip).clicked()
}

/// Botones de un menú contextual.
fn menu<const N: usize>(ui: &mut egui::Ui, actions: &mut Vec<Action>, items: [(&str, Action); N]) {
    ui.set_min_width(230.0);
    let hovered = &mut ui.visuals_mut().widgets.hovered;
    hovered.weak_bg_fill = ACCENT;
    hovered.fg_stroke.color = egui::Color32::WHITE;
    // El estilo de menú de egui deja el texto pegado al borde del resaltado.
    let spacing = ui.spacing_mut();
    spacing.button_padding = egui::vec2(12.0, 6.0);
    spacing.icon_spacing = 12.0;
    spacing.item_spacing.y = 2.0;
    spacing.interact_size.y = 30.0;
    for (label, action) in items {
        let (icon, shortcut) = match action {
            Action::Open => (Lucide::FolderOpen, "Intro"),
            Action::OpenInTab(_) => (Lucide::SquarePlus, ""),
            Action::OpenWith => (Lucide::AppWindow, ""),
            Action::Cut => (Lucide::Scissors, "Ctrl+X"),
            Action::Copy => (Lucide::Copy, "Ctrl+C"),
            Action::CopyPath => (Lucide::Link, ""),
            Action::Paste => (Lucide::ClipboardPaste, "Ctrl+V"),
            Action::Undo => (Lucide::Undo2, "Ctrl+Z"),
            Action::SelectAll => (Lucide::CopyCheck, "Ctrl+A"),
            Action::NewFolder => (Lucide::FolderPlus, "Ctrl+Shift+N"),
            Action::Reload => (Lucide::RotateCw, "F5"),
            Action::Rename => (Lucide::PenLine, "F2"),
            Action::Delete => (Lucide::Trash2, "Supr"),
            Action::Properties => (Lucide::Info, "Alt+Intro"),
            _ => (Lucide::Info, ""),
        };
        let button = egui::Button::new((lucide(icon), label)).shortcut_text(shortcut);
        if ui.add(button).clicked() {
            actions.push(action);
            ui.close();
        }
    }
}

/// Si se arrastra algo y el puntero está sobre `rect`, `path` es el destino.
fn drop_target(
    ui: &egui::Ui,
    drag: &[PathBuf],
    drop_on: &mut Option<PathBuf>,
    rect: egui::Rect,
    path: &Path,
) {
    if !drag.is_empty() && ui.rect_contains_pointer(rect) {
        let stroke = egui::Stroke::new(1.5, ui.visuals().text_cursor.stroke.color);
        ui.painter().rect_stroke(rect, 6.0, stroke, egui::StrokeKind::Inside);
        *drop_on = Some(path.to_owned());
    }
}

/// Una fila o una celda: clics, menú y arrastre.
/// Segundos que tarda en salir lo eliminado y en cerrarse su hueco.
const SLIDE: f32 = 0.22;
const COLLAPSE: f32 = 0.18;

/// Dibuja desplazado hacia la derecha, sin cambiar la disposición.
fn slid(ui: &mut egui::Ui, dx: f32, add: impl FnOnce(&mut egui::Ui)) {
    if dx == 0.0 {
        add(ui);
    } else {
        let shift = egui::emath::TSTransform::from_translation(egui::vec2(dx, 0.0));
        ui.with_visual_transform(shift, add);
    }
}

fn clock(seconds: f64) -> String {
    let total = seconds.max(0.0) as u64;
    let (hours, minutes, seconds) = (total / 3600, total / 60 % 60, total % 60);
    if hours > 0 {
        format!("{hours}:{minutes:02}:{seconds:02}")
    } else {
        format!("{minutes}:{seconds:02}")
    }
}

fn round_button(ui: &mut egui::Ui, icon: Lucide, tip: &str) -> bool {
    let button = egui::Button::new(lucide(icon)).min_size(egui::Vec2::splat(36.0)).corner_radius(18.0);
    ui.add(button).on_hover_text(tip).clicked()
}

/// Barra del reproductor: pausa, línea de tiempo y sonido. Pulsar el vídeo también pausa.
fn media_controls(ui: &mut egui::Ui, player: &player::Player, video: egui::Rect, full: egui::Rect) {
    let p = theme::palette(ui.visuals().dark_mode);
    let now = player.state();
    // Sonando, la barra se redibuja en cada fotograma.
    if !now.paused {
        ui.ctx().request_repaint_after(Duration::from_millis(16));
    }
    if ui.interact(video, ui.scope_id().with("video"), egui::Sense::click()).clicked() {
        player.toggle();
    }
    let bar = egui::Rect::from_min_max(egui::pos2(full.left(), video.bottom() + 12.0), full.max);
    let layout = egui::Layout::left_to_right(egui::Align::Center);
    ui.scope_builder(egui::UiBuilder::new().max_rect(bar).layout(layout), |ui| {
        ui.spacing_mut().item_spacing.x = 14.0;
        let icon = if now.paused { Lucide::Play } else { Lucide::Pause };
        if round_button(ui, icon, "Reproducir o pausar") {
            player.toggle();
        }
        let dim = |text| egui::RichText::new(text).size(12.5).color(p.dim);
        ui.label(dim(clock(now.time)));
        // Lo que sobra, menos el hueco de la duración y el botón de sonido.
        let width = (ui.available_width() - 112.0).max(60.0);
        let (rect, response) =
            ui.allocate_exact_size(egui::vec2(width, 24.0), egui::Sense::click_and_drag());
        let length = now.duration.max(0.001);
        if let Some(at) = response.interact_pointer_pos()
            && (response.clicked() || response.drag_started() || response.drag_delta().x != 0.0)
        {
            let part = ((at.x - rect.left()) / rect.width()).clamp(0.0, 1.0);
            player.seek(f64::from(part) * now.duration);
        }
        player.grab(response.is_pointer_button_down_on());
        response.widget_info(|| egui::WidgetInfo::slider(true, now.time, "Posición"));
        let part = (now.time / length).clamp(0.0, 1.0) as f32;
        let track = egui::Rect::from_center_size(rect.center(), egui::vec2(rect.width(), 5.0));
        let mut done = track;
        done.set_width(track.width() * part);
        ui.painter().rect_filled(track, 2.5, p.selected);
        ui.painter().rect_filled(done, 2.5, ACCENT);
        let knob = if response.hovered() || response.dragged() { 8.0 } else { 6.0 };
        ui.painter().circle_filled(done.right_center(), knob, egui::Color32::WHITE);
        ui.label(dim(clock(now.duration)));
        let sound = if now.muted { Lucide::VolumeX } else { Lucide::Volume2 };
        if round_button(ui, sound, "Silenciar") {
            player.mute();
        }
    });
}

/// Cuánto lleva una animación de ventana emergente, de 0 a 1.
fn progress(ctx: &egui::Context, since: Instant) -> f32 {
    let duration = (ctx.global_style().animation_time * 1.3).max(0.001);
    (since.elapsed().as_secs_f32() / duration).min(1.0)
}

/// Posición de una ventana emergente: cuánto está por debajo de su sitio y con qué opacidad.
/// Entra subiendo y sale bajando.
fn pop(opening: f32, closing: Option<f32>) -> (f32, f32) {
    const DROP: f32 = 90.0;
    match closing {
        Some(t) => (DROP * t * t, 1.0 - t),
        // El desvanecido termina mucho antes que el movimiento.
        None => (DROP * (1.0 - opening).powi(3), (opening * 2.5).min(1.0)),
    }
}

/// Oscurece el fondo. Va aparte para que no se mueva con la ventana.
fn veil(ctx: &egui::Context, opacity: f32) {
    let layer = egui::LayerId::new(egui::Order::Middle, egui::Id::unique("velo"));
    let shade = egui::Color32::from_black_alpha(100).gamma_multiply(opacity);
    ctx.layer_painter(layer).rect_filled(ctx.viewport_rect(), 0.0, shade);
}

/// Desplaza hacia abajo lo ya dibujado en la capa.
fn lower(ctx: &egui::Context, layer: egui::LayerId, drop: f32) {
    if drop != 0.0 {
        let transform = egui::emath::TSTransform::from_translation(egui::vec2(0.0, drop));
        ctx.transform_layer_shapes(layer, transform);
        ctx.request_repaint();
    }
}

/// Tope de 250 fotogramas por segundo, en lugar del sincronizado de OpenGL: con dos monitores
/// de distinta frecuencia entregaba los fotogramas a destiempo y las animaciones temblaban.
fn pace_frames(last: &mut Instant) {
    std::thread::sleep(Duration::from_millis(4).saturating_sub(last.elapsed()));
    *last = Instant::now();
}

struct Item<'a> {
    index: usize,
    path: &'a Path,
    is_dir: bool,
    selected: bool,
}

impl Item<'_> {
    fn handle(
        &self,
        ctx: &egui::Context,
        response: &egui::Response,
        drag: &mut Vec<PathBuf>,
        drop_on: &mut Option<PathBuf>,
        actions: &mut Vec<Action>,
    ) {
        if response.clicked() {
            let mods = ctx.input(|i| i.modifiers);
            actions.push(Action::Click(self.index, mods));
        }
        if response.double_clicked() {
            actions.push(Action::Activate(self.path.to_owned()));
        }
        if response.secondary_clicked() {
            actions.push(Action::Context(self.index));
        }
        if self.is_dir && response.middle_clicked() {
            actions.push(Action::OpenInTab(self.path.to_owned()));
        }
        if response.drag_started_by(egui::PointerButton::Primary) {
            if !self.selected {
                actions.push(Action::Click(self.index, Modifiers::NONE));
            }
            // La selección se aplica al final del fotograma: se completa entonces.
            drag.push(self.path.to_owned());
        }
        if self.is_dir && !drag.is_empty() && response.contains_pointer() {
            *drop_on = Some(self.path.to_owned());
        }
        response.context_menu(|ui| {
            menu(ui, actions, [("Abrir", Action::Open)]);
            if self.is_dir {
                menu(ui, actions, [("Abrir en pestaña nueva", Action::OpenInTab(self.path.to_owned()))]);
            } else {
                menu(ui, actions, [("Abrir con…", Action::OpenWith)]);
            }
            ui.separator();
            menu(ui, actions, [
                ("Cortar", Action::Cut),
                ("Copiar", Action::Copy),
                ("Copiar ruta", Action::CopyPath),
                ("Pegar", Action::Paste),
            ]);
            ui.separator();
            menu(ui, actions, [("Cambiar nombre", Action::Rename), ("Eliminar", Action::Delete)]);
            ui.separator();
            menu(ui, actions, [("Propiedades", Action::Properties)]);
        });
    }
}

#[derive(Clone, Copy, PartialEq)]
enum WindowButton {
    Minimize,
    Maximize,
    Close,
}

fn window_button(ui: &mut egui::Ui, kind: WindowButton, maximized: bool) -> bool {
    let (rect, response) = ui.allocate_exact_size(egui::vec2(46.0, 40.0), egui::Sense::click());
    let name = match kind {
        WindowButton::Minimize => "Minimizar",
        WindowButton::Maximize if maximized => "Restaurar",
        WindowButton::Maximize => "Maximizar",
        WindowButton::Close => "Cerrar",
    };
    response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, name));
    let p = theme::palette(ui.visuals().dark_mode);
    let mut color = p.text;
    let hover = ui
        .ctx()
        .animate_bool(response.id, response.hovered() || response.has_focus());
    let fill = if kind == WindowButton::Close {
        color = color.lerp_to_gamma(egui::Color32::WHITE, hover);
        egui::Color32::from_rgb(196, 43, 28)
    } else {
        p.hover
    };
    ui.painter().rect_filled(rect, 0.0, fill.gamma_multiply(hover));
    let painter = ui.painter();
    let stroke = egui::Stroke::new(1.0, color);
    let c = rect.center();
    let at = |x: f32, y: f32| c + egui::vec2(x, y);
    let square = |x: f32, y: f32, side: f32| {
        egui::Rect::from_min_size(at(x, y), egui::vec2(side, side))
    };
    match kind {
        WindowButton::Minimize => {
            painter.line_segment([at(-5.0, 0.0), at(5.0, 0.0)], stroke);
        }
        WindowButton::Maximize if maximized => {
            painter.rect_stroke(square(-5.0, -3.0, 8.0), 1.0, stroke, egui::StrokeKind::Middle);
            painter.line_segment([at(-3.0, -5.0), at(5.0, -5.0)], stroke);
            painter.line_segment([at(5.0, -5.0), at(5.0, 3.0)], stroke);
        }
        WindowButton::Maximize => {
            painter.rect_stroke(square(-5.0, -5.0, 10.0), 1.0, stroke, egui::StrokeKind::Middle);
        }
        WindowButton::Close => {
            painter.line_segment([at(-5.0, -5.0), at(5.0, 5.0)], stroke);
            painter.line_segment([at(-5.0, 5.0), at(5.0, -5.0)], stroke);
        }
    }
    response.on_hover_text(name).clicked()
}

/// Sin la barra de Windows, el redimensionado desde los bordes hay que pedirlo a mano.
fn resize_edges(ctx: &egui::Context) {
    use egui::{CursorIcon, ResizeDirection as Dir, ViewportCommand};
    if ctx.input(|i| i.viewport().maximized == Some(true)) {
        return;
    }
    let rect = ctx.viewport_rect();
    let Some(pos) = ctx.input(|i| i.pointer.hover_pos()) else {
        return;
    };
    let margin = 5.0;
    let (west, east) = (pos.x < rect.left() + margin, pos.x > rect.right() - margin);
    let (north, south) = (pos.y < rect.top() + margin, pos.y > rect.bottom() - margin);
    let (direction, cursor) = match (north, south, west, east) {
        (true, _, true, _) => (Dir::NorthWest, CursorIcon::ResizeNorthWest),
        (true, _, _, true) => (Dir::NorthEast, CursorIcon::ResizeNorthEast),
        (_, true, true, _) => (Dir::SouthWest, CursorIcon::ResizeSouthWest),
        (_, true, _, true) => (Dir::SouthEast, CursorIcon::ResizeSouthEast),
        (true, ..) => (Dir::North, CursorIcon::ResizeNorth),
        (_, true, ..) => (Dir::South, CursorIcon::ResizeSouth),
        (_, _, true, _) => (Dir::West, CursorIcon::ResizeWest),
        (_, _, _, true) => (Dir::East, CursorIcon::ResizeEast),
        _ => return,
    };
    ctx.set_cursor_icon(cursor);
    if ctx.input(|i| i.pointer.primary_pressed()) {
        ctx.send_viewport_cmd(ViewportCommand::BeginResize(direction));
    }
}

/// Botón cuadrado con un + o una × dibujados, centrados al píxel.
fn glyph_button(ui: &mut egui::Ui, rect: egui::Rect, id: egui::Id, plus: bool, tip: &str) -> bool {
    let response = ui.interact(rect, id, egui::Sense::click());
    response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, tip));
    let p = theme::palette(ui.visuals().dark_mode);
    let hover = ui
        .ctx()
        .animate_bool(response.id, response.hovered() || response.has_focus());
    let painter = ui.painter();
    painter.rect_filled(rect, 6.0, p.hover.gamma_multiply(hover));
    let stroke = egui::Stroke::new(1.2, p.text);
    let c = rect.center();
    let arms = if plus {
        [egui::vec2(5.0, 0.0), egui::vec2(0.0, 5.0)]
    } else {
        [egui::vec2(3.5, 3.5), egui::vec2(3.5, -3.5)]
    };
    for arm in arms {
        painter.line_segment([c - arm, c + arm], stroke);
    }
    response.on_hover_text(tip).clicked()
}

impl App {
    fn new(ctx: &egui::Context, storage: Option<&dyn eframe::Storage>) -> Self {
        let start = std::env::home_dir().unwrap_or_else(|| PathBuf::from("."));
        let mut app = Self {
            tabs: vec![Tab { history: vec![start], pos: 0 }],
            current: 0,
            entries: Vec::new(),
            selected: HashSet::new(),
            anchor: 0,
            cursor: 0,
            scroll_to: None,
            address: String::new(),
            editing_address: false,
            changed: std::time::Instant::now(),
            focus_address: false,
            search: String::new(),
            error: None,
            sort: (Sort::Name, true),
            show_hidden: false,
            places: places(),
            job: None,
            dialog: None,
            fading: None,
            dialog_opened: None,
            last_frame: Instant::now(),
            leaving: None,
            undo: Vec::new(),
            grid: false,
            grid_cols: 1,
            grid_view: (0.0, 0.0),
            thumbs: extras::Thumbs::new(ctx),
            deep: None,
            watch: None,
            reloaded: Instant::now(),
            typed: (String::new(), Instant::now()),
            drag: Vec::new(),
            drop_on: None,
            ctx: ctx.clone(),
            loading: None,
            fresh: true,
            quick: None,
            window: 0,
            icon_size: 64.0,
            spring: None,
            list_rect: egui::Rect::NOTHING,
        };
        if let Some(saved) = storage.and_then(|s| s.get_string("estado")) {
            app.restore(&saved);
        }
        app.load();
        app
    }

    fn state(&self) -> String {
        let sort = match self.sort.0 {
            Sort::Name => 0,
            Sort::Date => 1,
            Sort::Kind => 2,
            Sort::Size => 3,
        };
        let mut text = format!(
            "orden={sort},{}\ncuadricula={}\nocultos={}\nactual={}\n",
            u8::from(self.sort.1),
            u8::from(self.grid),
            u8::from(self.show_hidden),
            self.current
        );
        text += &format!("icono={}\n", self.icon_size);
        for tab in &self.tabs {
            text += &format!("pestaña={}\n", tab.path().display());
        }
        text
    }

    fn restore(&mut self, saved: &str) {
        let mut tabs = Vec::new();
        let mut current = 0;
        for (key, value) in saved.lines().filter_map(|l| l.split_once('=')) {
            match key {
                "orden" => {
                    let sorts = [Sort::Name, Sort::Date, Sort::Kind, Sort::Size];
                    let (by, asc) = value.split_once(',').unwrap_or_default();
                    let by = by.parse::<usize>().ok().and_then(|i| sorts.get(i));
                    self.sort = (by.copied().unwrap_or(Sort::Name), asc != "0");
                }
                "cuadricula" => self.grid = value == "1",
                "icono" => self.icon_size = value.parse().unwrap_or(64.0f32).clamp(48.0, 192.0),
                "ocultos" => self.show_hidden = value == "1",
                "actual" => current = value.parse().unwrap_or(0),
                // Las carpetas que ya no existen se omiten.
                "pestaña" if Path::new(value).is_dir() => {
                    tabs.push(Tab { history: vec![value.into()], pos: 0 });
                }
                _ => {}
            }
        }
        if !tabs.is_empty() {
            self.current = current.min(tabs.len() - 1);
            self.tabs = tabs;
        }
    }

    fn dir(&self) -> PathBuf {
        self.tabs[self.current].path().to_owned()
    }

    fn load(&mut self) {
        let dir = self.dir();
        self.deep = None;
        self.reloaded = Instant::now();
        if self.watch.as_ref().is_none_or(|w| w.path != dir) {
            self.watch = extras::watch(&dir, &self.ctx);
        }
        self.address = dir.display().to_string();
        self.error = None;
        let (tx, rx) = mpsc::channel();
        self.loading = Some(rx);
        let ctx = self.ctx.clone();
        std::thread::spawn(move || {
            let listed = match zips::split(&dir) {
                Some((zip, inner)) => zips::list(&zip, &inner),
                None => read_entries(&dir),
            };
            // Si ya se ha cambiado de carpeta, no hay quien lo reciba.
            let _ = tx.send(listed);
            ctx.request_repaint();
        });
    }

    fn receive_listing(&mut self) {
        let Some(listed) = self.loading.as_ref().and_then(|rx| rx.try_recv().ok()) else {
            return;
        };
        self.loading = None;
        self.entries = listed.unwrap_or_else(|e| {
            self.error = Some(format!("No se puede abrir la carpeta: {e}"));
            Vec::new()
        });
        self.selected.retain(|p| self.entries.iter().any(|e| &e.path == p));
        self.sort_entries();
        if std::mem::take(&mut self.fresh) {
            self.changed = Instant::now();
            self.scroll_to = Some(0);
        }
    }

    fn sort_entries(&mut self) {
        let (by, asc) = self.sort;
        self.entries.sort_by_cached_key(|e| (e.name.to_lowercase(), e.name.clone()));
        match by {
            Sort::Name => {}
            Sort::Date => self.entries.sort_by_key(|e| e.modified),
            Sort::Kind => self.entries.sort_by_cached_key(Entry::kind),
            Sort::Size => self.entries.sort_by_key(|e| e.size),
        }
        if !asc {
            self.entries.reverse();
        }
        // Las carpetas siempre primero.
        self.entries.sort_by_key(|e| !e.is_dir);
    }

    /// Índices de `entries` que pasan el filtro, en orden de pantalla.
    fn visible(&self) -> Vec<usize> {
        let needle = self.search.to_lowercase();
        (0..self.entries.len())
            .filter(|&i| {
                let e = &self.entries[i];
                (self.show_hidden || !e.hidden) && e.name.to_lowercase().contains(&needle)
            })
            .collect()
    }

    /// Lo seleccionado y visible: nunca se actúa sobre algo oculto por el filtro.
    fn targets(&self) -> Vec<PathBuf> {
        self.visible()
            .into_iter()
            .map(|i| &self.entries[i].path)
            .filter(|p| self.selected.contains(*p))
            .cloned()
            .collect()
    }

    fn navigate(&mut self, path: PathBuf) {
        // shortcut: esta comprobación aún espera al disco; quitarla si molesta en redes lentas.
        if !path.is_dir() && zips::split(&path).is_none() {
            self.error = Some(format!("No existe la carpeta: {}", path.display()));
            return;
        }
        let tab = &mut self.tabs[self.current];
        if tab.path() != path {
            tab.history.truncate(tab.pos + 1);
            tab.history.push(path);
            tab.pos += 1;
        }
        self.reset_view();
    }

    fn reset_view(&mut self) {
        self.selected.clear();
        self.search.clear();
        (self.anchor, self.cursor) = (0, 0);
        self.scroll_to = Some(0);
        self.editing_address = false;
        self.changed = std::time::Instant::now();
        self.thumbs = extras::Thumbs::new(&self.ctx);
        self.entries.clear();
        self.fresh = true;
        self.quick = None;
        self.load();
    }

    fn open(&mut self, path: PathBuf) {
        let inside = zips::split(&path).is_some_and(|(_, inner)| !inner.as_os_str().is_empty());
        let folder = if inside {
            self.entries.iter().any(|e| e.path == path && e.is_dir)
        } else {
            path.is_dir() || zips::split(&path).is_some()
        };
        if folder {
            self.navigate(path);
        } else if inside {
            self.spawn_job(move |_| match zips::extract_temp(&path) {
                Ok(file) => Done { open: vec![file], ..Done::default() },
                Err(e) => Done { errors: vec![e.to_string()], ..Done::default() },
            });
        } else if let Err(e) = opener::open(&path) {
            self.dialog = Some(Dialog::Message(format!("No se pudo abrir: {e}")));
        }
    }

    fn report(&mut self, result: Result<(), impl std::fmt::Display>) {
        if let Err(e) = result {
            self.dialog = Some(Dialog::Message(e.to_string()));
        }
        self.load();
    }

    /// Los ZIP son de solo lectura; avisa y devuelve `true` si la carpeta está dentro de uno.
    fn read_only(&mut self, dir: &Path) -> bool {
        let zipped = zips::split(dir).is_some();
        if zipped {
            let why = "Dentro de un ZIP solo se puede ver y copiar.";
            self.dialog = Some(Dialog::Message(why.to_owned()));
        }
        zipped
    }

    /// Pide confirmación si algún nombre ya existe en el destino.
    fn transfer_to(&mut self, sources: Vec<PathBuf>, dir: PathBuf, cut: bool) {
        if self.job.is_some() || sources.is_empty() || self.read_only(&dir) {
            return;
        }
        let clashes = sources.iter().filter(|s| ops::conflict(s, &dir).is_some()).count();
        if clashes > 0 {
            self.dialog = Some(Dialog::Conflict(sources, dir, cut, clashes));
        } else {
            self.run_transfer(sources, dir, cut, Policy::KeepBoth);
        }
    }

    /// Copiar y mover van en un hilo para no congelar la ventana.
    fn run_transfer(&mut self, sources: Vec<PathBuf>, dir: PathBuf, cut: bool, policy: Policy) {
        self.spawn_job(move |progress| {
            for src in &sources {
                ops::measure(src, progress);
            }
            let mut done = Done::default();
            for original in &sources {
                if progress.cancel.load(Relaxed) {
                    break;
                }
                // Lo que viene de un ZIP se extrae y se copia: nunca se "mueve".
                let zipped = zips::split(original)
                    .is_some_and(|(_, inner)| !inner.as_os_str().is_empty());
                let (src, cut) = if zipped {
                    match zips::extract_temp(original) {
                        Ok(extracted) => (&extracted.clone(), false),
                        Err(e) => {
                            done.errors.push(format!("{}: {e}", title(original)));
                            continue;
                        }
                    }
                } else {
                    (original, cut)
                };
                if let Some(target) = ops::conflict(src, &dir) {
                    match policy {
                        Policy::Skip => continue,
                        // Lo reemplazado va a la papelera, no se destruye.
                        Policy::Replace => {
                            if let Err(e) = trash::delete(&target) {
                                done.errors.push(format!("{}: {e}", title(&target)));
                                continue;
                            }
                        }
                        Policy::KeepBoth => {}
                    }
                }
                let (created, errors) = ops::transfer(src, &dir, cut, progress);
                if let Some(created) = created.filter(|_| cut && errors.is_empty()) {
                    done.moved.push((created, src.clone()));
                }
                done.errors.extend(errors);
            }
            done
        });
    }

    fn undo(&mut self) {
        if self.job.is_some() {
            return;
        }
        let Some(step) = self.undo.pop() else {
            return;
        };
        self.spawn_job(move |progress| {
            let errors = step
                .iter()
                .rev()
                .flat_map(|(now, original)| ops::move_back(now, original, progress))
                .collect();
            Done { errors, ..Done::default() }
        });
    }

    fn spawn_job(&mut self, work: impl FnOnce(&ops::Progress) -> Done + Send + 'static) {
        let ctx = self.ctx.clone();
        let (tx, rx) = mpsc::channel();
        let progress = Arc::new(ops::Progress::default());
        self.job = Some((rx, progress.clone()));
        std::thread::spawn(move || {
            let _ = tx.send(work(&progress));
            ctx.request_repaint();
        });
    }

    fn paste(&mut self) {
        if let Some((sources, cut)) = extras::clipboard_get() {
            if cut && self.job.is_none() {
                extras::clipboard_clear();
            }
            let dir = self.dir();
            self.transfer_to(sources, dir, cut);
        }
    }

    fn show_properties(&mut self, path: PathBuf) {
        let progress = Arc::new(ops::Progress::default());
        let (counter, target, ctx) = (progress.clone(), path.clone(), self.ctx.clone());
        std::thread::spawn(move || {
            ops::measure(&target, &counter);
            ctx.request_repaint();
        });
        self.dialog = Some(Dialog::Properties(path, progress));
    }

    /// Vista previa del único elemento seleccionado, leída en otro hilo.
    fn show_quick(&mut self) {
        let [path] = &self.targets()[..] else {
            return;
        };
        let (path, ctx) = (path.clone(), self.ctx.clone());
        let (tx, rx) = mpsc::channel();
        let target = path.clone();
        std::thread::spawn(move || {
            let _ = tx.send(extras::preview(&target));
            ctx.request_repaint();
        });
        // Al pasar de un archivo a otro no se repite la animación.
        let opened = self.quick.as_ref().map_or_else(Instant::now, |q| q.opened);
        self.quick = Some(Quick { path, result: rx, shown: Shown::Loading, opened, closing: None });
    }

    fn quick_view(&mut self, ctx: &egui::Context) {
        let Some(open) = &self.quick else {
            return;
        };
        let closing = open.closing.map(|since| progress(ctx, since));
        if closing.is_some_and(|t| t >= 1.0) {
            self.quick = None;
            return;
        }
        // Al moverse con las flechas, la vista sigue a la selección.
        if let [one] = &self.targets()[..] {
            if closing.is_none() && self.quick.as_ref().is_some_and(|q| &q.path != one) {
                self.show_quick();
            }
        }
        let Some(quick) = &mut self.quick else {
            return;
        };
        if let Ok(result) = quick.result.try_recv() {
            quick.shown = match result {
                extras::Preview::Pages(pages) => Shown::Pages(
                    pages
                        .into_iter()
                        .map(|p| ctx.load_texture("vista", p, egui::TextureOptions::LINEAR))
                        .collect(),
                ),
                extras::Preview::Text(text) => Shown::Text(text),
                extras::Preview::Frames(frames) => Shown::Frames(
                    frames
                        .into_iter()
                        .map(|(f, s)| (ctx.load_texture("vista", f, egui::TextureOptions::LINEAR), s))
                        .collect(),
                    Instant::now(),
                ),
                extras::Preview::Media(file) => Shown::Media(file, None),
                extras::Preview::Nothing(why) => Shown::Nothing(why),
            };
        }
        let area = ctx.viewport_rect().size() * 0.75;
        let opening = progress(ctx, quick.opened);
        let (drop, opacity) = pop(opening, closing);
        // La ventana del vídeo no se puede mover ni desvanecer: aparece al acabar de entrar y se va antes.
        let settled = closing.is_none() && opening >= 1.0;
        let frame = egui::Frame::popup(&ctx.global_style())
            .corner_radius(14.0)
            .inner_margin(18)
            .multiply_with_opacity(opacity);
        veil(ctx, opacity);
        let id = egui::Id::unique("vista");
        let window = egui::Modal::new(id)
            .area(egui::Modal::default_area(id).fade_in(false))
            .frame(frame)
            .backdrop_color(egui::Color32::TRANSPARENT);
        let modal = window.show(ctx, |ui| {
            ui.multiply_opacity(opacity);
            ui.set_width(area.x);
            ui.horizontal(|ui| {
                ui.label(egui::RichText::new(title(&quick.path)).font(theme::semibold(15.0)));
                let web = quick.path.extension().is_some_and(|e| {
                    e.eq_ignore_ascii_case("html") || e.eq_ignore_ascii_case("htm")
                });
                if web && quick.path.is_file() && ui.button("Abrir en el navegador").clicked() {
                    let _ = opener::open(&quick.path);
                }
            });
            ui.add_space(8.0);
            let size = egui::vec2(area.x, area.y - 40.0);
            let window = self.window;
            ui.allocate_ui(size, |ui| {
                ui.set_min_size(size);
                match &mut quick.shown {
                    Shown::Frames(frames, since) => {
                        let total: f32 = frames.iter().map(|f| f.1).sum();
                        let mut at = since.elapsed().as_secs_f32() % total;
                        let mut index = 0;
                        while index + 1 < frames.len() && at >= frames[index].1 {
                            at -= frames[index].1;
                            index += 1;
                        }
                        let image = egui::Image::new(&frames[index].0).shrink_to_fit();
                        ui.centered_and_justified(|ui| ui.add(image));
                        let left = Duration::from_secs_f32((frames[index].1 - at).max(0.01));
                        ui.ctx().request_repaint_after(left);
                    }
                    Shown::Media(file, player) => {
                        // Abajo quedan 52 puntos para los controles.
                        let full = ui.max_rect();
                        let video = egui::Rect::from_min_max(full.min, full.max - egui::vec2(0.0, 52.0));
                        let rect = video * ui.ctx().pixels_per_point();
                        let place = [rect.min.x, rect.min.y, rect.width(), rect.height()].map(|v| v as i32);
                        // En la pasada de medida el hueco aún no está en su sitio.
                        if !ui.is_sizing_pass() {
                            match player {
                                Some(player) => player.place(place),
                                None => *player = player::Player::start(window, place, file),
                            }
                            match player {
                                Some(player) => {
                                    if !player.show(settled) {
                                        ui.painter().rect_filled(video, 0.0, egui::Color32::BLACK);
                                        if !player.state().ready {
                                            ui.put(video, egui::Spinner::new());
                                        }
                                    }
                                    media_controls(ui, player, video, full);
                                }
                                None => {
                                    ui.centered_and_justified(|ui| ui.label("No se pudo iniciar mpv"));
                                }
                            }
                        }
                        ui.ctx().request_repaint_after(Duration::from_millis(100));
                    }
                    Shown::Loading => {
                        ui.centered_and_justified(|ui| ui.spinner());
                    }
                    Shown::Pages(pages) => {
                        let image = |t| egui::Image::new(t).shrink_to_fit().corner_radius(8.0);
                        if let [one] = pages.as_slice() {
                            ui.centered_and_justified(|ui| ui.add(image(one)));
                        } else {
                            let id = egui::Id::unique(&quick.path);
                            let area = egui::ScrollArea::vertical().id_salt(id).auto_shrink(false);
                            area.show(ui, |ui| {
                                ui.vertical_centered(|ui| {
                                    for page in pages {
                                        ui.add(egui::Image::new(&*page).max_width(ui.available_width()));
                                        ui.add_space(10.0);
                                    }
                                });
                            });
                        }
                    }
                    Shown::Text(text) => {
                        egui::ScrollArea::vertical().auto_shrink(false).show(ui, |ui| {
                            ui.add(egui::Label::new(egui::RichText::new(text.as_str()).monospace()).wrap());
                        });
                    }
                    Shown::Nothing(why) => {
                        ui.centered_and_justified(|ui| ui.label(*why));
                    }
                }
            });
        });
        lower(ctx, modal.response.layer_id, drop);
        let ended = match &mut quick.shown {
            Shown::Media(_, Some(player)) => player.finished(),
            _ => false,
        };
        if closing.is_none() && (modal.should_close() || ended) {
            quick.closing = Some(Instant::now());
            if let Shown::Media(_, Some(player)) = &quick.shown {
                player.pause();
            }
            ctx.request_repaint();
        }
    }

    fn select_to(&mut self, row: usize, mods: Modifiers) {
        let visible = self.visible();
        let Some(&i) = visible.get(row) else {
            return;
        };
        let path = self.entries[i].path.clone();
        if mods.shift {
            let anchor = self.anchor.min(visible.len() - 1);
            self.selected = visible[anchor.min(row)..=anchor.max(row)]
                .iter()
                .map(|&i| self.entries[i].path.clone())
                .collect();
        } else if mods.command {
            if !self.selected.remove(&path) {
                self.selected.insert(path);
            }
            self.anchor = row;
        } else {
            self.selected = HashSet::from([path]);
            self.anchor = row;
        }
        self.cursor = row;
    }

    fn apply(&mut self, action: Action, ctx: &egui::Context) {
        let changes = matches!(
            action,
            Action::Cut
                | Action::Rename
                | Action::Delete
                | Action::NewFolder
                | Action::OpenWith
                | Action::Properties
                | Action::FolderProperties
                | Action::DeepSearch
        );
        if changes && self.read_only(&self.dir()) {
            return;
        }
        match action {
            Action::Go(path) => self.navigate(path),
            Action::Activate(path) => self.open(path),
            Action::Back | Action::Forward => {
                let tab = &mut self.tabs[self.current];
                let next = if matches!(action, Action::Back) {
                    tab.pos.checked_sub(1)
                } else {
                    Some(tab.pos + 1).filter(|&p| p < tab.history.len())
                };
                if let Some(pos) = next {
                    tab.pos = pos;
                    self.reset_view();
                }
            }
            Action::Up => {
                if let Some(parent) = self.dir().parent() {
                    self.navigate(parent.to_owned());
                }
            }
            Action::Reload => {
                self.places = places();
                self.load();
            }
            Action::NewTab => {
                self.tabs.push(Tab { history: vec![self.dir()], pos: 0 });
                self.current = self.tabs.len() - 1;
                self.reset_view();
            }
            Action::CloseTab(i) => {
                if self.tabs.len() == 1 {
                    ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                    return;
                }
                self.tabs.remove(i);
                if i < self.current || self.current == self.tabs.len() {
                    self.current -= 1;
                }
                self.reset_view();
            }
            Action::SwitchTab(i) => {
                self.current = i;
                self.reset_view();
            }
            Action::Open => {
                let targets = self.targets();
                if let [one] = targets.as_slice() {
                    self.open(one.clone());
                } else {
                    for p in targets.into_iter().filter(|p| p.is_file()) {
                        self.open(p);
                    }
                }
            }
            Action::Cut | Action::Copy => {
                let targets = self.targets();
                if !targets.is_empty() {
                    let cut = matches!(action, Action::Cut);
                    if zips::split(&self.dir()).is_some() {
                        // El portapapeles necesita archivos reales: se extraen antes.
                        self.spawn_job(move |_| {
                            let mut done = Done::default();
                            for target in &targets {
                                match zips::extract_temp(target) {
                                    Ok(file) => done.clipboard.push(file),
                                    Err(e) => done.errors.push(e.to_string()),
                                }
                            }
                            done
                        });
                    } else if let Err(e) = extras::clipboard_set(&targets, cut) {
                        self.dialog = Some(Dialog::Message(e));
                    }
                }
            }
            Action::Paste => self.paste(),
            Action::Undo => self.undo(),
            Action::OpenInTab(path) => {
                self.tabs.push(Tab { history: vec![path], pos: 0 });
                self.current = self.tabs.len() - 1;
                self.reset_view();
            }
            Action::OpenWith => {
                if let [one] = self.targets().as_slice() {
                    // rundll32 toma el resto de la línea como ruta; no pasa por ninguna consola.
                    let spawned = std::process::Command::new("rundll32.exe")
                        .raw_arg(format!("shell32.dll,OpenAs_RunDLL {}", one.display()))
                        .spawn();
                    if let Err(e) = spawned {
                        self.dialog = Some(Dialog::Message(format!("No se pudo abrir: {e}")));
                    }
                }
            }
            Action::CopyPath => {
                let paths: Vec<_> = self.targets().iter().map(|p| p.display().to_string()).collect();
                if !paths.is_empty() {
                    ctx.copy_text(paths.join("\n"));
                }
            }
            Action::Properties => {
                if let Some(first) = self.targets().into_iter().next() {
                    self.show_properties(first);
                }
            }
            Action::FolderProperties => self.show_properties(self.dir()),
            Action::ToggleGrid => {
                self.grid = !self.grid;
                self.scroll_to = Some(self.cursor);
            }
            Action::DeepSearch => {
                if !self.search.is_empty() {
                    self.entries.clear();
                    self.selected.clear();
                    self.loading = None;
                    let search = extras::search(self.dir(), &self.search, self.show_hidden, ctx);
                    self.deep = Some(search);
                }
            }
            // Con un vídeo o audio abierto, Espacio pausa; se cierra con Escape.
            Action::Preview => match &mut self.quick {
                Some(quick) if quick.closing.is_none() => match &quick.shown {
                    Shown::Media(_, Some(player)) => player.toggle(),
                    _ => quick.closing = Some(Instant::now()),
                },
                _ => {
                    self.quick = None;
                    self.show_quick();
                }
            },
            Action::Type(text) => {
                if self.typed.1.elapsed() > Duration::from_secs(1) {
                    self.typed.0.clear();
                }
                self.typed.0 += &text.to_lowercase();
                self.typed.1 = Instant::now();
                let row = self
                    .visible()
                    .iter()
                    .position(|&i| self.entries[i].name.to_lowercase().starts_with(&self.typed.0));
                if let Some(row) = row {
                    self.select_to(row, Modifiers::NONE);
                    self.scroll_to = Some(row);
                }
            }
            Action::Rename => {
                let targets = self.targets();
                if let [one] = targets.as_slice() {
                    self.dialog = Some(Dialog::Rename(one.clone(), title(one)));
                } else if !targets.is_empty() {
                    self.dialog = Some(Dialog::BulkRename(targets, "{nombre}".to_owned()));
                }
            }
            Action::Delete => {
                let targets = self.targets();
                if !targets.is_empty() {
                    self.dialog = Some(Dialog::Delete(targets));
                }
            }
            Action::NewFolder => {
                let free = ops::free_name(&self.dir(), "Nueva carpeta", true);
                self.dialog = Some(Dialog::NewFolder(title(&free)));
            }
            Action::SortBy(by) => {
                self.sort = (by, self.sort.0 != by || !self.sort.1);
                self.sort_entries();
            }
            Action::SelectAll => {
                self.selected = self
                    .visible()
                    .into_iter()
                    .map(|i| self.entries[i].path.clone())
                    .collect();
            }
            Action::EditAddress => {
                self.editing_address = true;
                self.focus_address = true;
            }
            Action::Click(row, mods) => self.select_to(row, mods),
            Action::Context(row) => {
                let visible = self.visible();
                let selected = visible
                    .get(row)
                    .is_some_and(|&i| self.selected.contains(&self.entries[i].path));
                if !selected {
                    self.select_to(row, Modifiers::NONE);
                }
            }
            Action::Step(delta, mods) => {
                let len = self.visible().len();
                if len > 0 {
                    let row = if self.selected.is_empty() {
                        0
                    } else {
                        self.cursor.saturating_add_signed(delta).min(len - 1)
                    };
                    self.select_to(row, mods);
                    self.scroll_to = Some(row);
                }
            }
        }
    }

    fn shortcuts(&self, ctx: &egui::Context, actions: &mut Vec<Action>) {
        if self.dialog.is_some() || ctx.text_edit_focused() {
            return;
        }
        let grid = self.grid;
        let previewing = self.quick.as_ref().is_some_and(|q| q.closing.is_none());
        // Escribiendo un nombre, el espacio forma parte de él.
        let typing = !self.typed.0.is_empty() && self.typed.1.elapsed() < Duration::from_secs(1);
        let up = if grid { self.grid_cols as isize } else { 1 };
        ctx.input_mut(|i| {
            for event in &i.events {
                match event {
                    egui::Event::Copy => actions.push(Action::Copy),
                    egui::Event::Cut => actions.push(Action::Cut),
                    // Al pulsar Ctrl+V egui se queda la tecla y no avisa si solo hay
                    // archivos en el portapapeles; al soltarla sí llega.
                    egui::Event::Key { key: Key::V, pressed: false, modifiers, .. }
                        if modifiers.command =>
                    {
                        actions.push(Action::Paste);
                    }
                    egui::Event::Text(text) if !previewing && (typing || !text.trim().is_empty()) => {
                        actions.push(Action::Type(text.clone()));
                    }
                    _ => {}
                }
            }
            let ctrl_shift = Modifiers::COMMAND | Modifiers::SHIFT;
            let mut key = |mods, key, action| {
                if i.consume_key(mods, key) {
                    actions.push(action);
                }
            };
            if !typing {
                key(Modifiers::NONE, Key::Space, Action::Preview);
            }
            // Con la vista previa abierta solo se pasa de un archivo a otro.
            if previewing {
                for (arrow, step) in [(Key::ArrowUp, -1), (Key::ArrowLeft, -1), (Key::ArrowDown, 1), (Key::ArrowRight, 1)] {
                    key(Modifiers::NONE, arrow, Action::Step(step, Modifiers::NONE));
                }
                return;
            }
            key(Modifiers::ALT, Key::ArrowLeft, Action::Back);
            key(Modifiers::ALT, Key::ArrowRight, Action::Forward);
            key(Modifiers::ALT, Key::ArrowUp, Action::Up);
            key(ctrl_shift, Key::N, Action::NewFolder);
            key(Modifiers::COMMAND, Key::L, Action::EditAddress);
            key(Modifiers::COMMAND, Key::T, Action::NewTab);
            key(Modifiers::COMMAND, Key::W, Action::CloseTab(self.current));
            key(Modifiers::COMMAND, Key::A, Action::SelectAll);
            key(Modifiers::SHIFT, Key::ArrowUp, Action::Step(-up, Modifiers::SHIFT));
            key(Modifiers::SHIFT, Key::ArrowDown, Action::Step(up, Modifiers::SHIFT));
            key(Modifiers::NONE, Key::ArrowUp, Action::Step(-up, Modifiers::NONE));
            key(Modifiers::NONE, Key::ArrowDown, Action::Step(up, Modifiers::NONE));
            if grid {
                key(Modifiers::NONE, Key::ArrowLeft, Action::Step(-1, Modifiers::NONE));
                key(Modifiers::NONE, Key::ArrowRight, Action::Step(1, Modifiers::NONE));
            }
            key(Modifiers::COMMAND, Key::Z, Action::Undo);
            key(Modifiers::ALT, Key::Enter, Action::Properties);
            key(Modifiers::NONE, Key::Enter, Action::Open);
            key(Modifiers::NONE, Key::Backspace, Action::Back);
            key(Modifiers::NONE, Key::F2, Action::Rename);
            key(Modifiers::NONE, Key::F5, Action::Reload);
            key(Modifiers::NONE, Key::Delete, Action::Delete);
        });
    }

    /// Fila superior: pestañas, zona para arrastrar la ventana y sus tres botones.
    fn title_bar(&mut self, ui: &mut egui::Ui, actions: &mut Vec<Action>) {
        use egui::ViewportCommand;
        let ctx = ui.ctx().clone();
        let maximized = ctx.input(|i| i.viewport().maximized == Some(true));
        let size = egui::vec2(ui.available_width(), 44.0);
        // Se crea antes que los botones para que ellos tengan prioridad.
        let (bar, drag) = ui.allocate_exact_size(size, egui::Sense::click_and_drag());
        if drag.double_clicked() {
            ctx.send_viewport_cmd(ViewportCommand::Maximized(!maximized));
        } else if drag.drag_started_by(egui::PointerButton::Primary) {
            ctx.send_viewport_cmd(ViewportCommand::StartDrag);
        }
        let layout = egui::Layout::right_to_left(egui::Align::Center);
        ui.scope_builder(egui::UiBuilder::new().max_rect(bar).layout(layout), |ui| {
            ui.spacing_mut().item_spacing.x = 0.0;
            if window_button(ui, WindowButton::Close, maximized) {
                ctx.send_viewport_cmd(ViewportCommand::Close);
            }
            if window_button(ui, WindowButton::Maximize, maximized) {
                ctx.send_viewport_cmd(ViewportCommand::Maximized(!maximized));
            }
            if window_button(ui, WindowButton::Minimize, maximized) {
                ctx.send_viewport_cmd(ViewportCommand::Minimized(true));
            }
            // Rectángulo explícito: las pestañas apoyan en el borde inferior de la barra.
            // Quedan 40 puntos libres para arrastrar aunque haya muchas.
            let mut tabs = bar;
            tabs.max.x = ui.cursor().max.x - 40.0;
            let layout = egui::Layout::left_to_right(egui::Align::Center);
            ui.scope_builder(egui::UiBuilder::new().max_rect(tabs).layout(layout), |ui| {
                self.tab_strip(ui, actions);
            });
        });
    }

    fn tab_strip(&mut self, ui: &mut egui::Ui, actions: &mut Vec<Action>) {
        let p = theme::palette(ui.visuals().dark_mode);
        // Las pestañas se estrechan cuando no caben.
        let slot = (ui.available_width() - 44.0) / self.tabs.len() as f32;
        let width = (slot - 4.0).clamp(90.0, 210.0);
        let scroll = egui::ScrollArea::horizontal()
            .auto_shrink(false)
            .scroll_bar_visibility(egui::scroll_area::ScrollBarVisibility::AlwaysHidden);
        scroll.show(ui, |ui| {
            ui.spacing_mut().item_spacing.x = 4.0;
            for (i, tab) in self.tabs.iter().enumerate() {
                let active = i == self.current;
                let name = title(tab.path());
                let size = egui::vec2(width, 30.0);
                let (rect, response) = ui.allocate_exact_size(size, egui::Sense::click());
                response.widget_info(|| {
                    egui::WidgetInfo::selected(egui::Role::Button, true, active, &name)
                });
                let over = ui.rect_contains_pointer(rect);
                if active || over {
                    let fill = if active { p.field } else { p.hover };
                    ui.painter().rect_filled(rect, 8.0, fill);
                }
                let color = if active { p.text } else { p.dim };
                let mut job = egui::text::LayoutJob::simple_singleline(
                    name,
                    theme::medium(12.5),
                    color,
                );
                job.wrap.max_width = width - 44.0;
                job.wrap.max_rows = 1;
                job.wrap.break_anywhere = true;
                let galley = ui.painter().layout_job(job);
                let at = egui::pos2(rect.left() + 12.0, rect.center().y - galley.size().y / 2.0);
                ui.painter().galley(at, galley, color);
                if response.clicked() {
                    actions.push(Action::SwitchTab(i));
                }
                // Clic con la rueda en cualquier punto de la pestaña.
                if over && ui.input(|input| input.pointer.button_clicked(egui::PointerButton::Middle)) {
                    actions.push(Action::CloseTab(i));
                }
                // La × solo aparece en la pestaña actual o bajo el puntero.
                if active || over {
                    let close = egui::Rect::from_center_size(
                        egui::pos2(rect.right() - 16.0, rect.center().y),
                        egui::Vec2::splat(20.0),
                    );
                    let id = response.id.with("x");
                    if glyph_button(ui, close, id, false, "Cerrar pestaña (Ctrl+W)") {
                        actions.push(Action::CloseTab(i));
                    }
                }
                drop_target(ui, &self.drag, &mut self.drop_on, rect, tab.path());
            }
            let (area, slot) =
                ui.allocate_exact_size(egui::Vec2::splat(30.0), egui::Sense::hover());
            if glyph_button(ui, area, slot.id.with("mas"), true, "Nueva pestaña (Ctrl+T)") {
                actions.push(Action::NewTab);
            }
        });
    }

    /// La ruta por tramos; al pulsar en el hueco (o Ctrl+L) se puede escribir.
    fn address_bar(&mut self, ui: &mut egui::Ui, width: f32, actions: &mut Vec<Action>) {
        if self.editing_address {
            let edit = egui::TextEdit::singleline(&mut self.address)
                .desired_width(width - 20.0)
                .margin(egui::Margin::symmetric(10, 6));
            let address = ui.add(edit);
            if std::mem::take(&mut self.focus_address) {
                address.request_focus();
            } else if address.lost_focus() {
                self.editing_address = false;
                if ui.input(|i| i.key_pressed(Key::Enter)) {
                    let typed = self.address.trim().trim_matches('"');
                    actions.push(Action::Go(PathBuf::from(typed)));
                } else {
                    self.address = self.dir().display().to_string();
                }
            }
            return;
        }
        let p = theme::palette(ui.visuals().dark_mode);
        egui::Frame::new()
            .fill(p.field)
            .corner_radius(8.0)
            .inner_margin(egui::Margin::symmetric(6, 0))
            .show(ui, |ui| {
                ui.set_width(width - 12.0);
                ui.set_height(32.0);
                ui.horizontal_centered(|ui| {
                    ui.spacing_mut().item_spacing.x = 0.0;
                    ui.spacing_mut().button_padding.x = 6.0;
                    ui.spacing_mut().interact_size.y = 24.0;
                    let dir = self.dir();
                    let mut parts: Vec<&Path> = dir.ancestors().collect();
                    parts.reverse();
                    // Si no cabe, se muestran solo los últimos tramos.
                    let shown = ((width / 130.0) as usize).max(1);
                    let skip = parts.len().saturating_sub(shown);
                    if skip > 0 {
                        if ui.button("…").clicked() {
                            actions.push(Action::Go(parts[skip - 1].to_owned()));
                        }
                        ui.label(egui::RichText::new("›").color(p.dim));
                    }
                    for (i, part) in parts.iter().enumerate().skip(skip) {
                        if i > skip {
                            ui.label(egui::RichText::new("›").color(p.dim));
                        }
                        let button = egui::Button::new(title(part)).truncate();
                        let response = ui.add(button);
                        drop_target(ui, &self.drag, &mut self.drop_on, response.rect, part);
                        if response.clicked() {
                            actions.push(Action::Go(part.to_path_buf()));
                        }
                    }
                    let rest = ui.available_size();
                    let (_, blank) = ui.allocate_exact_size(rest, egui::Sense::click());
                    if blank.on_hover_text("Escribir ruta (Ctrl+L)").clicked() {
                        actions.push(Action::EditAddress);
                    }
                });
            });
    }

    fn top_bar(&mut self, ui: &mut egui::Ui, actions: &mut Vec<Action>) {
        let p = theme::palette(ui.visuals().dark_mode);
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 4.0;
            let tab = &self.tabs[self.current];
            for (enabled, icon, tip, action) in [
                (tab.pos > 0, Lucide::ChevronLeft, "Atrás (Alt+Izquierda)", Action::Back),
                (tab.pos + 1 < tab.history.len(), Lucide::ChevronRight, "Adelante (Alt+Derecha)", Action::Forward),
                (tab.path().parent().is_some(), Lucide::ChevronUp, "Subir (Alt+Arriba)", Action::Up),
                (true, Lucide::RotateCw, "Actualizar (F5)", Action::Reload),
            ] {
                if tool_button(ui, enabled, icon, tip) {
                    actions.push(action);
                }
            }
            ui.add_space(6.0);
            let width = (ui.available_width() - 260.0).max(160.0);
            self.address_bar(ui, width, actions);
            ui.add_space(4.0);
            let search = egui::TextEdit::singleline(&mut self.search)
                .prefix(lucide(Lucide::Search).color(p.dim))
                .hint_text("Buscar")
                .desired_width(f32::INFINITY)
                .margin(egui::Margin::symmetric(10, 7));
            let search = ui.add(search).on_hover_text("Intro: buscar también en subcarpetas");
            if search.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter)) {
                actions.push(Action::DeepSearch);
            } else if search.changed() && self.deep.is_some() {
                actions.push(Action::Reload);
            }
        });
        ui.add_space(6.0);

        ui.horizontal(|ui| {
            let count = self.targets().len();
            let idle = self.job.is_none();
            let new = egui::Button::new((
                lucide(Lucide::FolderPlus).color(ACCENT),
                egui::RichText::new("Nueva carpeta").font(theme::medium(13.0)),
            ))
            .fill(p.field);
            if ui.add(new).on_hover_text("Ctrl+Shift+N").clicked() {
                actions.push(Action::NewFolder);
            }
            ui.add_space(6.0);
            // Las acciones sobre archivos, agrupadas en una sola cápsula.
            egui::Frame::new().fill(p.field).corner_radius(8.0).show(ui, |ui| {
                ui.spacing_mut().item_spacing.x = 0.0;
                for (enabled, icon, tip, action) in [
                    (count > 0, Lucide::Scissors, "Cortar (Ctrl+X)", Action::Cut),
                    (count > 0, Lucide::Copy, "Copiar (Ctrl+C)", Action::Copy),
                    (idle && extras::clipboard_has_files(), Lucide::ClipboardPaste, "Pegar (Ctrl+V)", Action::Paste),
                    (count > 0, Lucide::PenLine, "Cambiar nombre (F2)", Action::Rename),
                    (count > 0, Lucide::Trash2, "Eliminar (Supr)", Action::Delete),
                ] {
                    if tool_button(ui, enabled, icon, tip) {
                        actions.push(action);
                    }
                }
            });

            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                // Control segmentado de vista, como en iOS.
                egui::Frame::new()
                    .fill(p.field)
                    .corner_radius(8.0)
                    .inner_margin(egui::Margin::same(2))
                    .show(ui, |ui| {
                        ui.spacing_mut().item_spacing.x = 2.0;
                        ui.spacing_mut().interact_size.y = 26.0;
                        for (grid, icon, tip) in [
                            (true, Lucide::LayoutGrid, "Iconos"),
                            (false, Lucide::List, "Detalles"),
                        ] {
                            let on = self.grid == grid;
                            let fill = if on { p.selected } else { egui::Color32::TRANSPARENT };
                            let button = egui::Button::new(lucide(icon))
                                .fill(fill)
                                .corner_radius(6.0)
                                .min_size(egui::vec2(34.0, 26.0));
                            let response = ui.add(button);
                            response.widget_info(|| {
                                egui::WidgetInfo::selected(egui::Role::Button, true, on, tip)
                            });
                            if response.on_hover_text(tip).clicked() && !on {
                                actions.push(Action::ToggleGrid);
                            }
                        }
                    });
                ui.add_space(6.0);
                let (icon, tip) = if self.show_hidden {
                    (Lucide::Eye, "Ocultar archivos ocultos")
                } else {
                    (Lucide::EyeOff, "Ver archivos ocultos")
                };
                if tool_button(ui, true, icon, tip) {
                    self.show_hidden = !self.show_hidden;
                }
            });
        });
    }

    fn file_list(&mut self, ui: &mut egui::Ui, actions: &mut Vec<Action>) {
        if let Some(error) = &self.error {
            ui.colored_label(ui.visuals().error_fg_color, error);
        }
        let visible = self.visible();
        let p = theme::palette(ui.visuals().dark_mode);
        // La lista sube. Con duración 0 el resultado es 1: sin animación.
        let duration = ui.style().animation_time * 1.4;
        let t = (self.changed.elapsed().as_secs_f32() / duration).min(1.0);
        if t < 1.0 {
            ui.ctx().request_repaint();
        }
        let eased = 1.0 - (1.0 - t).powi(3);
        ui.add_space(16.0 * (1.0 - eased));
        // Clic derecho en el hueco. Se registra antes para que las filas tengan prioridad.
        let blank = ui.interact(ui.max_rect(), ui.scope_id().with("fondo"), egui::Sense::click());
        blank.context_menu(|ui| {
            menu(ui, actions, [
                ("Nueva carpeta", Action::NewFolder),
                ("Pegar", Action::Paste),
                ("Deshacer", Action::Undo),
                ("Seleccionar todo", Action::SelectAll),
                ("Actualizar", Action::Reload),
                ("Propiedades", Action::FolderProperties),
            ]);
        });
        if blank.clicked() {
            self.selected.clear();
        }
        self.list_rect = ui.max_rect();
        // Ctrl + rueda: agranda o encoge los iconos, y pasa entre lista e iconos.
        let zoom = ui.input(|i| i.zoom_delta());
        if zoom != 1.0 && ui.rect_contains_pointer(self.list_rect) {
            if self.grid {
                let size = self.icon_size * zoom;
                self.grid = size >= 44.0;
                self.icon_size = size.clamp(48.0, 192.0);
            } else if zoom > 1.0 {
                self.grid = true;
            }
        }
        if self.grid {
            self.icon_grid(ui, &visible, actions);
            return;
        }
        // Sin líneas entre columnas.
        ui.visuals_mut().widgets.noninteractive.bg_stroke = egui::Stroke::NONE;
        let visuals = ui.visuals_mut();
        visuals.selection.bg_fill = egui::Color32::TRANSPARENT;
        visuals.widgets.hovered.bg_fill = egui::Color32::TRANSPARENT;
        let mut table = TableBuilder::new(ui)
            .striped(false)
            .sense(egui::Sense::click_and_drag())
            .auto_shrink(false)
            .cell_layout(egui::Layout::left_to_right(egui::Align::Center))
            .column(Column::initial(380.0).resizable(true).clip(true))
            .column(Column::initial(150.0).resizable(true).clip(true))
            .column(Column::initial(130.0).resizable(true).clip(true))
            .column(Column::remainder().clip(true));
        let deep = self.deep.is_some();
        if let Some(row) = self.scroll_to.take() {
            table = table.scroll_to_row(row, None);
        }
        table
            .header(28.0, |mut header| {
                for (label, by) in [
                    ("Nombre", Sort::Name),
                    ("Fecha de modificación", Sort::Date),
                    (if deep { "Carpeta" } else { "Tipo" }, Sort::Kind),
                    ("Tamaño", Sort::Size),
                ] {
                    header.col(|ui| {
                        let arrow = match self.sort {
                            (s, true) if s == by => " ⏶",
                            (s, false) if s == by => " ⏷",
                            _ => "",
                        };
                        let text = egui::RichText::new(format!("{label}{arrow}"))
                            .font(theme::medium(11.5))
                            .color(p.dim);
                        if ui.add(egui::Button::new(text).frame(false)).clicked() {
                            actions.push(Action::SortBy(by));
                        }
                    });
                }
            })
            .body(|mut body| {
                let (dx, closed) = self.exit_motion(body.ui_mut().ctx());
                let heights: Vec<f32> = visible
                    .iter()
                    .map(|&i| {
                        let gone = self.is_leaving(&self.entries[i].path);
                        if gone { 34.0 * (1.0 - closed) } else { 34.0 }
                    })
                    .collect();
                // Ancho y recorte de toda la lista, para pintar la fila desde su primera celda.
                let across = body.ui_mut().max_rect().x_range();
                let clip = body.ui_mut().clip_rect();
                body.heterogeneous_rows(heights.into_iter(), |mut row| {
                    let index = row.index();
                    let e = &self.entries[visible[index]];
                    let chosen = self.selected.contains(&e.path);
                    row.set_selected(chosen);
                    let dx = if self.is_leaving(&e.path) { dx } else { 0.0 };
                    let size = if e.is_dir { String::new() } else { format_size(e.size) };
                    row.col(|ui| slid(ui, dx, |ui| {
                        let line = egui::Rect::from_x_y_ranges(across, ui.max_rect().y_range())
                            .shrink2(egui::vec2(2.0, 1.0));
                        let over = ui
                            .input(|i| i.pointer.hover_pos())
                            .is_some_and(|at| {
                                // Con un menú o un diálogo encima, la fila no se resalta.
                                line.intersect(clip).contains(at)
                                    && ui.ctx().layer_id_at(at) == Some(ui.layer_id())
                            });
                        if chosen || over {
                            let fill = if chosen { ACCENT } else { p.hover };
                            let mut painter = ui.painter().clone();
                            painter.set_clip_rect(clip);
                            painter.rect_filled(line, 8.0, fill);
                        }
                        let size = egui::vec2(18.0, 18.0);
                        ui.add_space(8.0);
                        let (rect, _) = ui.allocate_exact_size(size, egui::Sense::hover());
                        theme::paint(ui.painter(), rect, e.icon());
                        ui.add(egui::Label::new(&e.name).selectable(false).truncate());
                    }));
                    let third = match e.path.parent() {
                        Some(parent) if deep => parent.display().to_string(),
                        _ => e.kind(),
                    };
                    for text in [format_date(e.modified), third, size] {
                        row.col(|ui| slid(ui, dx, |ui| {
                            let color = if chosen { egui::Color32::WHITE } else { p.dim };
                            let text = egui::RichText::new(text).size(12.5).color(color);
                            ui.add(egui::Label::new(text).selectable(false).truncate());
                        }));
                    }
                    let response = row.response();
                    let selected = self.selected.contains(&e.path);
                    let item = Item { index, path: &e.path, is_dir: e.is_dir, selected };
                    let ui_ctx = response.ctx.clone();
                    item.handle(&ui_ctx, &response, &mut self.drag, &mut self.drop_on, actions);
                });
            });
    }

    fn icon_grid(&mut self, ui: &mut egui::Ui, visible: &[usize], actions: &mut Vec<Action>) {
        let icon = self.icon_size;
        let cell = egui::vec2(icon + 52.0, icon + 54.0);
        let p = theme::palette(ui.visuals().dark_mode);
        ui.spacing_mut().item_spacing = egui::vec2(4.0, 4.0);
        let cols = ((ui.available_width() / (cell.x + 4.0)) as usize).max(1);
        self.grid_cols = cols;
        let mut area = egui::ScrollArea::vertical().auto_shrink(false);
        if let Some(row) = self.scroll_to.take() {
            // Solo se desplaza si la fila queda fuera de la vista.
            let top = (row / cols) as f32 * (cell.y + 4.0);
            let (offset, height) = self.grid_view;
            if top < offset || row == 0 {
                area = area.vertical_scroll_offset(top);
            } else if top + cell.y > offset + height {
                area = area.vertical_scroll_offset(top + cell.y - height);
            }
        }
        let (dx, _) = self.exit_motion(ui.ctx());
        let output = area.show_rows(ui, cell.y, visible.len().div_ceil(cols), |ui, rows| {
            for row in rows {
                ui.horizontal(|ui| {
                    for index in row * cols..((row + 1) * cols).min(visible.len()) {
                        let e = &self.entries[visible[index]];
                        let (rect, response) =
                            ui.allocate_exact_size(cell, egui::Sense::click_and_drag());
                        let selected = self.selected.contains(&e.path);
                        let gone = self.leaving.as_ref().is_some_and(|l| l.0.contains(&e.path));
                        response.widget_info(|| {
                            egui::WidgetInfo::selected(egui::Role::Button, true, selected, &e.name)
                        });
                        let dx = if gone { dx } else { 0.0 };
                        slid(ui, dx, |ui| {
                            if selected || response.hovered() {
                                let fill = if selected { p.selected } else { p.hover };
                                ui.painter().rect_filled(rect, 6.0, fill);
                            }
                            let picture = egui::Rect::from_center_size(
                                rect.center_top() + egui::vec2(0.0, 8.0 + icon / 2.0),
                                egui::Vec2::splat(icon),
                            );
                            let thumb = (!e.is_dir && extras::is_image(&e.path))
                                .then(|| self.thumbs.get(ui.ctx(), &e.path))
                                .flatten();
                            match thumb {
                                Some(texture) => {
                                    let size = texture.resolution_vec2();
                                    let fit = size * (icon * 1.125 / size.x.max(size.y)).min(1.0);
                                    egui::Image::new(&texture).paint_at(
                                        ui,
                                        egui::Rect::from_center_size(picture.center(), fit),
                                    );
                                }
                                None => theme::paint(ui.painter(), picture, e.icon()),
                            }
                            // El nombre, centrado y en dos líneas como mucho.
                            let mut job = egui::text::LayoutJob::simple(
                                e.name.clone(),
                                egui::FontId::proportional(12.5),
                                p.text,
                                cell.x - 10.0,
                            );
                            job.wrap.max_rows = 2;
                            job.halign = egui::Align::Center;
                            let galley = ui.painter().layout_job(job);
                            ui.painter().galley(rect.center_top() + egui::vec2(0.0, icon + 16.0), galley, p.text);
                        });

                        let item = Item { index, path: &e.path, is_dir: e.is_dir, selected };
                        let ctx = ui.ctx().clone();
                        item.handle(&ctx, &response, &mut self.drag, &mut self.drop_on, actions);
                        response.on_hover_text(e.path.display().to_string());
                    }
                });
            }
        });
        self.grid_view = (output.state.clamped_offset().y, output.inner_rect.height());
    }

    /// Desplazamiento de lo que se está eliminando y parte de su hueco que ya se cerró.
    fn exit_motion(&self, ctx: &egui::Context) -> (f32, f32) {
        let Some((_, since)) = &self.leaving else {
            return (0.0, 0.0);
        };
        let t = since.elapsed().as_secs_f32();
        let out = (t / SLIDE).min(1.0);
        let close = ((t - SLIDE) / COLLAPSE).clamp(0.0, 1.0);
        // Sale acelerando y el hueco se cierra suave por ambos extremos.
        (out * out * ctx.viewport_rect().width(), close * close * (3.0 - 2.0 * close))
    }

    fn is_leaving(&self, path: &Path) -> bool {
        self.leaving.as_ref().is_some_and(|(paths, _)| paths.iter().any(|p| p == path))
    }

    /// Manda a la papelera lo que terminó de salir.
    fn finish_delete(&mut self) {
        let Some((paths, _)) = self.leaving.take() else {
            return;
        };
        let result = trash::delete_all(&paths);
        // Fuera ya, sin esperar al listado, para que no reaparezcan un instante.
        if result.is_ok() {
            self.entries.retain(|e| !paths.contains(&e.path));
            self.selected.retain(|p| !paths.contains(p));
        }
        self.report(result);
    }

    fn dialogs(&mut self, ctx: &egui::Context) {
        // `closed_at` solo existe mientras un diálogo ya resuelto se está encogiendo.
        let (mut dialog, closed_at) = if let Some(dialog) = self.dialog.take() {
            self.fading = None;
            (dialog, None)
        } else if let Some((dialog, since)) = self.fading.take() {
            if progress(ctx, since) >= 1.0 {
                return;
            }
            (dialog, Some(since))
        } else {
            return;
        };
        let opened = *self.dialog_opened.get_or_insert_with(Instant::now);
        let (drop, opacity) = pop(progress(ctx, opened), closed_at.map(|at| progress(ctx, at)));
        let (mut accept, mut cancel) = (false, false);
        let mut policy = None;
        let frame = egui::Frame::popup(&ctx.global_style())
            .corner_radius(14.0)
            .inner_margin(egui::Margin::symmetric(26, 22))
            .multiply_with_opacity(opacity);
        veil(ctx, opacity);
        let id = egui::Id::unique("dialog");
        let window = egui::Modal::new(id)
            .area(egui::Modal::default_area(id).fade_in(false))
            .frame(frame)
            .backdrop_color(egui::Color32::TRANSPARENT);
        let modal = window.show(ctx, |ui| {
            ui.multiply_opacity(opacity);
            ui.set_width(380.0);
            ui.spacing_mut().item_spacing.y = 8.0;
            let heading = match &dialog {
                Dialog::Rename(..) => "Cambiar nombre",
                Dialog::NewFolder(_) => "Nueva carpeta",
                Dialog::Delete(_) => "Eliminar",
                Dialog::Message(_) => "Aviso",
                Dialog::Conflict(..) => "Ya existe",
                Dialog::Properties(..) => "Propiedades",
                Dialog::BulkRename(..) => "Cambiar nombre a varios",
            };
            ui.label(egui::RichText::new(heading).font(theme::semibold(17.0)));
            ui.add_space(6.0);
            match &mut dialog {
                Dialog::Rename(_, name) | Dialog::NewFolder(name) => {
                    let field = egui::TextEdit::singleline(name)
                        .desired_width(f32::INFINITY)
                        .margin(egui::Margin::symmetric(10, 7));
                    let edit = ui.add(field);
                    if edit.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter)) {
                        accept = true;
                    } else if closed_at.is_none() && ui.memory(|m| m.focused().is_none()) {
                        edit.request_focus();
                    }
                }
                Dialog::BulkRename(paths, pattern) => {
                    let field = egui::TextEdit::singleline(pattern)
                        .desired_width(f32::INFINITY)
                        .margin(egui::Margin::symmetric(10, 7));
                    let edit = ui.add(field);
                    if edit.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter)) {
                        accept = true;
                    } else if closed_at.is_none() && ui.memory(|m| m.focused().is_none()) {
                        edit.request_focus();
                    }
                    ui.small("{n} es el número y {nombre} el nombre actual.");
                    let first = &paths[..paths.len().min(3)];
                    for (old, new) in ops::bulk_names(first, pattern) {
                        ui.label(format!("{}  →  {new}", title(&old)));
                    }
                    ui.small(format!("{} elementos", paths.len()));
                }
                Dialog::Delete(paths) => {
                    let what = match paths.as_slice() {
                        [one] => format!("«{}»", title(one)),
                        many => format!("{} elementos", many.len()),
                    };
                    ui.label(format!("¿Mover {what} a la papelera?"));
                    ui.small("En discos sin papelera (USB o red) puede borrarse para siempre.");
                }
                Dialog::Message(text) => {
                    ui.label(text.as_str());
                }
                Dialog::Conflict(_, dir, _, clashes) => {
                    ui.label(format!("{clashes} elementos ya existen en «{}».", title(dir)));
                    ui.small(
                        "Lo reemplazado va a la papelera (en USB o red puede borrarse para \
                         siempre). Las carpetas se reemplazan enteras, no se combinan.",
                    );
                    ui.add_space(6.0);
                    ui.horizontal(|ui| {
                        for (label, choice) in [
                            ("Reemplazar", Policy::Replace),
                            ("Conservar ambos", Policy::KeepBoth),
                            ("Omitir", Policy::Skip),
                        ] {
                            if ui.button(label).clicked() {
                                policy = Some(choice);
                            }
                        }
                    });
                }
                Dialog::Properties(path, progress) => {
                    let meta = fs::metadata(&*path).ok();
                    let size = progress.total_bytes.load(Relaxed);
                    let grid = egui::Grid::new("propiedades").num_columns(2).spacing(egui::vec2(24.0, 12.0));
                    grid.show(ui, |ui| {
                        let mut line = |key: &str, value: String| {
                            ui.label(key);
                            ui.add(egui::Label::new(value).wrap());
                            ui.end_row();
                        };
                        line("Nombre", title(path));
                        line("Ruta", path.display().to_string());
                        line("Tamaño", format!("{} ({size} bytes)", format_size(size)));
                        if meta.as_ref().is_some_and(|m| m.is_dir()) {
                            line("Archivos", progress.total_files.load(Relaxed).to_string());
                        }
                        if let Some(meta) = &meta {
                            line("Creado", format_date(meta.created().ok()));
                            line("Modificado", format_date(meta.modified().ok()));
                            let readonly = meta.permissions().readonly();
                            line("Solo lectura", if readonly { "Sí" } else { "No" }.to_owned());
                        }
                    });
                }
            }
            ui.add_space(14.0);
            // Como en Apple: la acción principal, a la derecha.
            let row = egui::vec2(ui.available_width(), 32.0);
            let right = egui::Layout::right_to_left(egui::Align::Center);
            ui.allocate_ui_with_layout(row, right, |ui| {
                ui.spacing_mut().button_padding.x = 18.0;
                if !matches!(dialog, Dialog::Conflict(..)) {
                    let ok = egui::RichText::new("Aceptar").color(egui::Color32::WHITE);
                    accept |= ui.add(egui::Button::new(ok).fill(ACCENT)).clicked();
                }
                if !matches!(dialog, Dialog::Message(_) | Dialog::Properties(..)) {
                    let fill = theme::palette(ui.visuals().dark_mode).field;
                    cancel = ui.add(egui::Button::new("Cancelar").fill(fill)).clicked();
                }
            });
        });
        lower(ctx, modal.response.layer_id, drop);
        if let Some(since) = closed_at {
            self.fading = Some((dialog, since));
            ctx.request_repaint();
            return;
        }
        // Sin campo de texto no hay quien recoja Intro. En "Ya existe" hay que elegir a propósito.
        if matches!(dialog, Dialog::Delete(_) | Dialog::Message(_) | Dialog::Properties(..))
            && ctx.memory(|m| m.focused().is_none())
            && ctx.input_mut(|i| i.consume_key(Modifiers::NONE, Key::Enter))
        {
            accept = true;
        }
        let dismissed = cancel || modal.should_close();
        if accept || dismissed || policy.is_some() {
            self.fading = Some((dialog.clone(), Instant::now()));
            self.dialog_opened = None;
            ctx.request_repaint();
        }
        if dismissed || (accept && matches!(dialog, Dialog::Properties(..))) {
            // Deja de contar si se cierra antes de terminar.
            if let Dialog::Properties(_, progress) = &dialog {
                progress.cancel.store(true, Relaxed);
            }
            return;
        }
        if let (Some(policy), Dialog::Conflict(sources, dir, cut, _)) = (policy, &dialog) {
            self.run_transfer(sources.clone(), dir.clone(), *cut, policy);
            return;
        }
        if !accept {
            self.dialog = Some(dialog);
            return;
        }
        match dialog {
            Dialog::Rename(path, name) => {
                let result = ops::rename(&path, &name);
                if result.is_ok() {
                    self.undo.push(vec![(path.with_file_name(&name), path)]);
                }
                self.report(result);
            }
            Dialog::BulkRename(paths, pattern) => {
                let (done, errors) = ops::bulk_rename(&paths, &pattern);
                if !done.is_empty() {
                    self.undo.push(done);
                }
                if !errors.is_empty() {
                    self.dialog = Some(Dialog::Message(errors.join("\n")));
                }
                self.load();
            }
            Dialog::NewFolder(name) => {
                let dir = self.dir();
                self.report(ops::new_folder(&dir, &name));
            }
            Dialog::Delete(paths) => {
                self.finish_delete(); // por si quedaba otro a medio salir
                self.leaving = Some((paths, Instant::now()));
                if ctx.global_style().animation_time == 0.0 {
                    self.finish_delete();
                }
            }
            Dialog::Message(_) | Dialog::Conflict(..) | Dialog::Properties(..) => {}
        }
    }
}

impl App {
    fn finish_drag(&mut self, ctx: &egui::Context) {
        if self.drag.is_empty() {
            return;
        }
        let (released, escape, copy, pointer) = ctx.input(|i| {
            (i.pointer.any_released(), i.key_pressed(Key::Escape), i.modifiers.command, i.pointer.latest_pos())
        });
        if escape {
            self.drag.clear();
            return;
        }
        if !released {
            match (&self.drop_on, &self.spring) {
                (Some(over), Some((waiting, since))) if over == waiting => {
                    if since.elapsed() > Duration::from_millis(800) && *over != self.dir() {
                        let over = over.clone();
                        self.spring = None;
                        let open_tab = self.tabs.iter().position(|t| t.path() == over);
                        match open_tab {
                            Some(i) => {
                                self.current = i;
                                self.reset_view();
                            }
                            None if !self.drag.contains(&over) => self.navigate(over),
                            None => {}
                        }
                    }
                }
                (over, _) => self.spring = over.clone().map(|p| (p, Instant::now())),
            }
        }
        if released {
            let sources = std::mem::take(&mut self.drag);
            self.spring = None;
            // Soltar en el hueco de la lista deja los archivos en esa carpeta.
            let here = pointer.filter(|p| self.deep.is_none() && self.list_rect.contains(*p));
            if let Some(dir) = self.drop_on.take().or_else(|| here.map(|_| self.dir())) {
                // Soltar en su propia carpeta no hace nada.
                let moves_nothing = sources.iter().all(|s| s.parent() == Some(&dir));
                if !sources.contains(&dir) && (copy || !moves_nothing) {
                    self.transfer_to(sources, dir, !copy);
                }
            }
            return;
        }
        if let Some(pointer) = pointer {
            let verb = if copy { "Copiar" } else { "Mover" };
            let what = match self.drag.as_slice() {
                [one] => title(one),
                many => format!("{} elementos", many.len()),
            };
            egui::Area::new(egui::Id::unique("arrastre"))
                .order(egui::Order::Tooltip)
                .fixed_pos(pointer + egui::vec2(14.0, 10.0))
                .interactable(false)
                .show(ctx, |ui| {
                    egui::Frame::popup(ui.style()).show(ui, |ui| {
                        ui.add(egui::Label::new(format!("{verb} {what}")).extend());
                    });
                });
            ctx.request_repaint();
        }
    }
}

impl eframe::App for App {
    fn save(&mut self, storage: &mut dyn eframe::Storage) {
        storage.set_string("estado", self.state());
    }

    fn ui(&mut self, ui: &mut egui::Ui, frame: &mut eframe::Frame) {
        use raw_window_handle::{HasWindowHandle as _, RawWindowHandle};
        if let Ok(RawWindowHandle::Win32(handle)) = frame.window_handle().map(|h| h.as_raw()) {
            self.window = handle.hwnd.get();
        }
        let ctx = ui.ctx().clone();
        if let Some(done) = self.job.as_ref().and_then(|(rx, _)| rx.try_recv().ok()) {
            self.job = None;
            if !done.moved.is_empty() {
                self.undo.push(done.moved);
            }
            if !done.clipboard.is_empty() {
                if let Err(e) = extras::clipboard_set(&done.clipboard, false) {
                    self.dialog = Some(Dialog::Message(e));
                }
            }
            for file in &done.open {
                if let Err(e) = opener::open(file) {
                    self.dialog = Some(Dialog::Message(format!("No se pudo abrir: {e}")));
                }
            }
            let errors = done.errors;
            if !errors.is_empty() {
                let mut text = errors[..errors.len().min(10)].join("\n");
                if errors.len() > 10 {
                    text += &format!("\n…y {} avisos más.", errors.len() - 10);
                }
                self.dialog = Some(Dialog::Message(text));
            }
            self.load();
        }
        // Cerrar a media copia dejaría archivos incompletos.
        if self.job.is_some() && ctx.input(|i| i.viewport().close_requested()) {
            ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
        }

        self.receive_listing();
        if let Some((_, since)) = &self.leaving {
            let done = since.elapsed().as_secs_f32() >= SLIDE + COLLAPSE;
            // Al cerrar el programa no se espera a la animación.
            if done || ctx.input(|i| i.viewport().close_requested()) {
                self.finish_delete();
            } else {
                ctx.request_repaint();
            }
        }
        // Resultados de la búsqueda, según llegan.
        if let Some(search) = &self.deep {
            let found: Vec<Entry> = search.found.try_iter().collect();
            if !found.is_empty() {
                self.entries.extend(found);
                self.sort_entries();
            }
        }
        // Refresco automático, sin recargar más de unas pocas veces por segundo.
        let dirty = self.watch.as_ref().is_some_and(|w| w.dirty.load(Relaxed));
        if dirty && self.deep.is_none() && self.drag.is_empty() && self.loading.is_none() {
            let wait = Duration::from_millis(if self.job.is_some() { 1000 } else { 300 });
            if self.reloaded.elapsed() >= wait {
                if let Some(watch) = &self.watch {
                    watch.dirty.store(false, Relaxed);
                }
                self.load();
            } else {
                ctx.request_repaint_after(wait);
            }
        }
        // Archivos soltados desde otro programa: se copian a la carpeta actual.
        let dropped: Vec<PathBuf> = ctx.input(|i| {
            i.raw.dropped_files.iter().map(|f| f.path().to_owned()).collect()
        });
        if !dropped.is_empty() && self.dialog.is_none() {
            let dir = self.dir();
            self.transfer_to(dropped, dir, false);
        }
        self.drop_on = None;

        let mut actions = Vec::new();
        self.shortcuts(&ctx, &mut actions);

        let p = theme::palette(ui.visuals().dark_mode);
        let frame = |fill, x, y| {
            egui::Frame::new()
                .fill(fill)
                .inner_margin(egui::Margin::symmetric(x, y))
        };
        egui::Panel::top("tabs")
            .show_separator_line(false)
            .frame(frame(p.chrome, 0, 0).inner_margin(egui::Margin { left: 10, right: 0, top: 0, bottom: 0 }))
            .show(ui, |ui| self.title_bar(ui, &mut actions));
        egui::Panel::top("top")
            .frame(frame(p.surface, 12, 10))
            .show(ui, |ui| self.top_bar(ui, &mut actions));
        egui::Panel::left("places")
            .default_size(216.0)
            .frame(frame(p.chrome, 10, 4))
            .show(ui, |ui| {
                egui::ScrollArea::vertical().auto_shrink(false).show(ui, |ui| {
                    ui.spacing_mut().item_spacing.y = 1.0;
                    let dir = self.dir();
                    let mut drives = false;
                    section(ui, "Favoritos");
                    for (icon, label, path) in &self.places {
                        if !drives && matches!(icon, Icon::Drive) {
                            drives = true;
                            ui.add_space(6.0);
                            section(ui, "Ubicaciones");
                        }
                        let response = place_row(ui, *icon, label, dir == *path);
                        drop_target(ui, &self.drag, &mut self.drop_on, response.rect, path);
                        if response.clicked() {
                            actions.push(Action::Go(path.clone()));
                        }
                    }
                });
            });
        egui::Panel::bottom("status")
            .show_separator_line(false)
            .frame(frame(p.surface, 12, 5))
            .show(ui, |ui| {
                ui.horizontal(|ui| {
                    ui.spacing_mut().interact_size.y = 18.0;
                    let dim = |text: String| egui::RichText::new(text).color(p.dim).size(11.5);
                    let selected = self.targets().len();
                    let total = self.visible().len();
                    ui.label(dim(if self.loading.is_some() && total == 0 {
                        "Cargando…".to_owned()
                    } else if selected > 0 {
                        format!("{selected} de {total} seleccionados")
                    } else {
                        format!("{total} elementos")
                    }));
                    if let Some((_, progress)) = &self.job {
                        ui.add_space(12.0);
                        let bytes = progress.bytes.load(Relaxed);
                        let total = progress.total_bytes.load(Relaxed);
                        let fraction = bytes as f32 / total.max(1) as f32;
                        ui.add(egui::ProgressBar::new(fraction).desired_width(160.0).desired_height(6.0).fill(ACCENT));
                        ui.label(dim(format!(
                            "Copiando {} de {} archivos · {} de {}",
                            progress.files.load(Relaxed),
                            progress.total_files.load(Relaxed),
                            format_size(bytes),
                            format_size(total),
                        )));
                        if ui.button("Cancelar").clicked() {
                            progress.cancel.store(true, Relaxed);
                        }
                        ui.ctx().request_repaint_after(std::time::Duration::from_millis(200));
                    }
                });
            });
        egui::CentralPanel::default().show(ui, |ui| self.file_list(ui, &mut actions));

        for action in actions {
            self.apply(action, &ctx);
        }
        if let [first] = self.drag.as_slice() {
            if self.selected.contains(first) {
                self.drag = self.targets();
            }
        }
        self.finish_drag(&ctx);
        self.quick_view(&ctx);
        self.dialogs(&ctx);
        pace_frames(&mut self.last_frame);

        // Borde fino: sin marco de Windows la ventana se confunde con el fondo.
        if ctx.input(|i| i.viewport().maximized != Some(true)) {
            let layer = egui::LayerId::new(egui::Order::Foreground, egui::Id::unique("border"));
            ctx.layer_painter(layer).rect_stroke(
                ctx.viewport_rect(),
                0.0,
                egui::Stroke::new(1.0, p.line),
                egui::StrokeKind::Inside,
            );
        }
        resize_edges(&ctx);
    }
}
