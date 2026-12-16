//! El lanzador: un proceso en segundo plano (`--lanzador`) que con Win+Alt+Espacio abre una barra
//! flotante para buscar programas y abrirlos. Con la flecha derecha pasa a buscar archivos.

use std::{cell::RefCell, os::windows::process::CommandExt as _, path::PathBuf, process::Command, rc::Rc, sync::{Arc, Mutex}, time::{Duration, Instant}};

use futures::{StreamExt as _, channel::mpsc::{UnboundedSender, unbounded}};
use gpui::{
    AnyWindowHandle, App, Bounds, Context, Entity, MouseButton, QuitMode, Subscription, Window,
    WindowBackgroundAppearance, WindowBounds, WindowKind, WindowOptions, div, img, point, prelude::*, px, rgb, size,
};
use gpui_component::{
    Root, Sizable as _, Theme,
    input::{Escape, Input, InputEvent, InputState, MoveDown, MoveLeft, MoveRight, MoveUp},
};
use raw_window_handle::{HasWindowHandle, RawWindowHandle};

use crate::{config, extras::{self, Wake}, index::Index, system, theme::{self, Icon, Lucide, lucide}};

const WIDTH: f32 = 620.0;
const BAR: f32 = 58.0;
const ROW: f32 = 46.0;
const SHOWN: usize = 8;
/// Aire entre la barra y los resultados.
const GAP: f32 = 10.0;
/// Margen transparente alrededor, para la sombra.
const MARGIN: f32 = 24.0;
/// El selector de arriba y cada una de sus dos pestañas.
const TABS: f32 = 36.0;
const TAB: f32 = 134.0;
/// Alto de la ventana: fijo y transparente, así los resultados crecen sin que dé saltos.
/// Lo que el panel de resultados añade a sus filas: 6 de margen y 1 de borde, arriba y abajo.
const FRAME: f32 = 14.0;
const HEIGHT: f32 = MARGIN * 2.0 + TABS + GAP + BAR + GAP + SHOWN as f32 * ROW + FRAME;
#[derive(Clone, Copy, PartialEq)]
enum Mode {
    Programs,
    Files,
}

/// El índice de archivos: no existe hasta que alguien pide buscar archivos, y después se queda.
type Files = Rc<RefCell<Option<Index>>>;

/// Una fila de resultados.
#[derive(Clone)]
struct Hit {
    name: String,
    /// La carpeta donde está, en los archivos.
    detail: Option<String>,
    path: PathBuf,
    /// Dibujo si no hay miniatura (los programas siempre tienen la suya).
    icon: Option<Icon>,
}

/// Un programa tal como lo lista el menú Inicio (también los de la Microsoft Store).
#[derive(Clone)]
struct Program {
    name: String,
    id: String,
}

impl Program {
    /// El nombre con el que la shell lo abre y le da icono.
    fn shell_path(&self) -> PathBuf {
        PathBuf::from(format!(r"shell:AppsFolder\{}", self.id))
    }
}

type Programs = Arc<Mutex<Vec<Program>>>;

fn installed() -> Vec<Program> {
    let script = "[Console]::OutputEncoding = [Text.Encoding]::UTF8; Get-StartApps | ForEach-Object { $_.Name + \"`t\" + $_.AppID }";
    let Ok(out) = Command::new("powershell.exe").args(["-NoProfile", "-Command", script]).creation_flags(0x0800_0000).output() else {
        return Vec::new();
    };
    String::from_utf8_lossy(&out.stdout)
        .lines()
        .filter_map(|line| line.split_once('\t'))
        .map(|(name, id)| Program { name: name.trim().to_owned(), id: id.trim().to_owned() })
        .collect()
}

/// Vuelve a leer la lista en otro hilo (tarda cerca de un segundo): así aparece lo recién instalado.
fn refresh(programs: &Programs, wake: Wake) {
    let programs = programs.clone();
    std::thread::spawn(move || {
        let found = installed();
        if !found.is_empty() {
            *programs.lock().unwrap() = found;
            wake.ping();
        }
    });
}

/// Minúsculas y sin tildes, para que "camara" encuentre "Cámara".
fn fold(text: &str) -> String {
    text.to_lowercase()
        .chars()
        .map(|c| match c {
            'á' => 'a',
            'é' => 'e',
            'í' => 'i',
            'ó' => 'o',
            'ú' | 'ü' => 'u',
            c => c,
        })
        .collect()
}

/// Cuánto se parece: cuanto menor, mejor. Empieza así, empieza así alguna palabra, lo contiene, o son
/// sus iniciales ("vsc" para Visual Studio Code).
fn rank(name: &str, query: &str) -> Option<u8> {
    let (name, query) = (fold(name), fold(query));
    let initials: String = name.split_whitespace().filter_map(|w| w.chars().next()).collect();
    if name.starts_with(&query) {
        Some(0)
    } else if name.split_whitespace().any(|w| w.starts_with(&query)) {
        Some(1)
    } else if name.contains(&query) {
        Some(2)
    } else {
        initials.starts_with(&query).then_some(3)
    }
}

/// Los mejores `SHOWN` para lo escrito. Sin texto no se muestra nada: solo la barra.
fn matching(programs: &[Program], query: &str) -> Vec<Program> {
    let query = query.trim();
    if query.is_empty() {
        return Vec::new();
    }
    let mut found: Vec<(u8, usize, &Program)> = programs.iter().filter_map(|p| Some((rank(&p.name, query)?, p.name.len(), p))).collect();
    found.sort_by_key(|(score, length, _)| (*score, *length));
    found.into_iter().take(SHOWN).map(|(_, _, p)| p.clone()).collect()
}

struct Launcher {
    programs: Programs,
    thumbs: Rc<RefCell<extras::Thumbs>>,
    input: Entity<InputState>,
    mode: Mode,
    /// Cuándo se cambió de pestaña: el resaltado se desliza.
    switched: Instant,
    files: Files,
    search: Option<extras::Search>,
    wake: Wake,
    results: Vec<Hit>,
    selected: usize,
    dark: bool,
    /// Duración de las animaciones (0 si están desactivadas).
    animation: f32,
    opened: Instant,
    closing: Option<Instant>,
    /// Alto del cuadro de resultados desde el que se anima, y cuándo cambió.
    grow: (f32, Instant),
    /// Hay algo escrito esperando a que el índice esté listo.
    query_waiting: bool,
    /// La última búsqueda de archivos terminó sin nada.
    none: bool,
    _subscriptions: Vec<Subscription>,
}

impl Launcher {
    fn new(shared: Shared, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let Shared { programs, thumbs, files, wake } = shared;
        let general = config::Config::load(&config::file()).0.general;
        let animate = match general.animations {
            config::Animations::On => true,
            config::Animations::Off => false,
            config::Animations::Auto => theme::animations_enabled(),
        };
        let dark = match general.theme {
            config::Theme::Dark => true,
            config::Theme::Light => false,
            config::Theme::Auto => matches!(window.appearance(), gpui::WindowAppearance::Dark | gpui::WindowAppearance::VibrantDark),
        };
        theme::apply(dark, window, cx);
        // La ventana es transparente: solo se ven la barra y los resultados. Este proceso es solo del lanzador.
        Theme::update(cx, |theme| theme.colors.background = gpui::transparent_black());
        let input = cx.new(|cx| InputState::new(window, cx).placeholder("Buscar programas"));
        input.update(cx, |input, cx| input.focus(window, cx));
        let subscriptions = vec![
            cx.subscribe_in(&input, window, |this, input, event: &InputEvent, window, cx| match event {
                InputEvent::Change => {
                    let query = input.read(cx).value().to_string();
                    this.find(&query);
                    cx.notify();
                }
                InputEvent::PressEnter { .. } => this.launch(this.selected, window, cx),
                _ => {}
            }),
            // Al hacer clic fuera se cierra, como el de Mac.
            cx.observe_window_activation(window, |this, window, cx| {
                if !window.is_window_active() {
                    this.close(window, cx);
                }
            }),
        ];
        let now = Instant::now();
        let animation = if animate { 0.18 } else { 0.0 };
        Launcher { programs, thumbs, input, mode: Mode::Programs, switched: now - Duration::from_secs(1), files, search: None, wake, results: Vec::new(), selected: 0, dark, animation, opened: now, closing: None, grow: (0.0, now), query_waiting: false, none: false, _subscriptions: subscriptions }
    }

    /// De 0 a 1 desde `since`, frenando al final.
    fn progress(&self, since: Instant) -> f32 {
        let t = (since.elapsed().as_secs_f32() / self.animation.max(0.001)).min(1.0);
        1.0 - (1.0 - t).powi(3)
    }

    /// Alto del cuadro de resultados en este instante.
    fn card_height(&self) -> f32 {
        let rows = self.results.len() + usize::from(self.indexing() || self.none);
        let target = if rows == 0 { 0.0 } else { rows as f32 * ROW + FRAME };
        let (from, since) = self.grow;
        from + (target - from) * self.progress(since)
    }

    /// Se ha escrito algo en Archivos y el índice aún se está construyendo.
    fn indexing(&self) -> bool {
        self.mode == Mode::Files && self.results.is_empty() && self.search.is_none() && self.files.borrow().as_ref().is_some_and(|i| !i.status().0) && self.query_waiting
    }

    /// Los resultados de `query` en la pestaña actual.
    fn find(&mut self, query: &str) {
        let from = self.card_height();
        self.search = None;
        self.query_waiting = false;
        match self.mode {
            Mode::Programs => {
                self.results = matching(&self.programs.lock().unwrap(), query)
                    .into_iter()
                    .map(|p| Hit { path: p.shell_path(), name: p.name, detail: None, icon: None })
                    .collect();
                self.none = false;
                self.selected = 0;
            }
            Mode::Files => match self.files.borrow().as_ref().filter(|i| i.status().0 && !query.trim().is_empty()) {
                // Lo que había se queda hasta tener la respuesta: vaciarlo haría saltar el cuadro en cada letra.
                Some(index) => self.search = Some(index.search(query, false, SHOWN, self.wake.clone())),
                None => {
                    self.results.clear();
                    self.none = false;
                    self.query_waiting = !query.trim().is_empty();
                }
            },
        }
        self.grow = (from, Instant::now());
    }

    /// Recoge lo que la búsqueda de archivos ha ido encontrando.
    fn receive(&mut self, cx: &mut Context<Self>) {
        // El índice acabó de construirse con algo ya escrito: se busca ahora.
        if self.query_waiting && self.files.borrow().as_ref().is_some_and(|i| i.status().0) {
            let query = self.input.read(cx).value().to_string();
            self.find(&query);
        }
        // Los resultados se cambian de una vez, al terminar.
        if !self.search.as_ref().is_some_and(extras::Search::finished) {
            return;
        }
        let Some(search) = self.search.take() else {
            return;
        };
        let from = self.card_height();
        self.results = search
            .found
            .try_iter()
            .take(SHOWN)
            .map(|e| Hit {
                detail: e.path.parent().map(|p| p.display().to_string()),
                icon: Some(e.icon()),
                name: e.name,
                path: e.path,
            })
            .collect();
        self.none = self.results.is_empty();
        self.selected = 0;
        self.grow = (from, Instant::now());
    }

    fn switch(&mut self, mode: Mode, window: &mut Window, cx: &mut Context<Self>) {
        if self.mode == mode {
            return;
        }
        // Lo de la otra pestaña no se queda.
        let from = self.card_height();
        self.results.clear();
        self.none = false;
        self.grow = (from, Instant::now());
        self.mode = mode;
        self.switched = Instant::now();
        if mode == Mode::Files {
            let wake = self.wake.clone();
            self.files.borrow_mut().get_or_insert_with(|| Index::start(wake));
        }
        let placeholder = if mode == Mode::Files { "Buscar archivos" } else { "Buscar programas" };
        self.input.update(cx, |input, cx| input.set_placeholder(placeholder, window, cx));
        let query = self.input.read(cx).value().to_string();
        self.find(&query);
        cx.notify();
    }

    /// Las flechas laterales cambian de pestaña solo con el cursor en esa punta; si no, mueven el cursor.
    fn arrow(&mut self, to: Mode, window: &mut Window, cx: &mut Context<Self>) {
        let input = self.input.read(cx);
        let edge = if to == Mode::Files { input.value().len() } else { 0 };
        if self.mode != to && input.cursor() == edge {
            cx.stop_propagation();
            self.switch(to, window, cx);
        }
    }

    /// Las dos pestañas, con un resaltado que se desliza, como el selector de vista del explorador.
    fn tabs(&self, p: &theme::Palette, cx: &mut Context<Self>) -> gpui::Div {
        let moved = self.progress(self.switched);
        let at = if self.mode == Mode::Files { moved } else { 1.0 - moved };
        let tab = |id: &'static str, mode: Mode, label: &'static str| {
            let on = self.mode == mode;
            div()
                .id(id)
                .flex()
                .flex_none()
                .items_center()
                .justify_center()
                .w(px(TAB))
                .h_full()
                .text_size(px(12.5))
                .when(!on, |d| d.text_color(rgb(p.dim)))
                .child(label)
                .on_click(cx.listener(move |this, _, window, cx| this.switch(mode, window, cx)))
        };
        let group = div()
            .relative()
            .flex()
            .flex_none()
            .h(px(TABS))
            .p(px(3.0))
            .rounded(px(12.0))
            .bg(rgb(p.chrome))
            .border_1()
            .border_color(rgb(p.line))
            .shadow_lg()
            .occlude()
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .child(div().absolute().top(px(3.0)).bottom(px(3.0)).left(px(3.0 + TAB * at)).w(px(TAB)).rounded(px(9.0)).bg(rgb(p.selected)))
            .child(div().relative().flex().h_full().child(tab("programas", Mode::Programs, "Programas")).child(tab("archivos", Mode::Files, "Archivos")));
        // La tecla que lleva a la otra pestaña, en un cuadradito a ese lado. Las dos ocupan siempre su
        // sitio para que el selector no se mueva; una sale de detrás de él mientras la otra se guarda.
        let key = |id: &'static str, icon, to: Mode, shown: f32, from: f32| {
            div()
                .id(id)
                .relative()
                .left(px(from * (1.0 - shown)))
                .opacity(shown)
                .flex()
                .flex_none()
                .items_center()
                .justify_center()
                .size(px(TABS))
                .rounded(px(10.0))
                .bg(rgb(p.chrome))
                .border_1()
                .border_color(rgb(p.line))
                .shadow_lg()
                .child(lucide(icon, 14.0).text_color(rgb(p.dim)))
                .map(|k| match self.mode == to {
                    true => k,
                    false => k
                        .occlude()
                        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                        .on_click(cx.listener(move |this, _, window, cx| this.switch(to, window, cx))),
                })
        };
        div()
            .flex()
            .flex_none()
            .items_center()
            .gap(px(8.0))
            .child(key("tecla-izquierda", Lucide::ArrowLeft, Mode::Programs, at, 14.0))
            .child(group)
            .child(key("tecla-derecha", Lucide::ArrowRight, Mode::Files, 1.0 - at, -14.0))
    }

    /// Se desvanece y después se cierra la ventana.
    fn close(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.closing.is_some() {
            return;
        }
        self.closing = Some(Instant::now());
        cx.notify();
        let wait = Duration::from_secs_f32(self.animation);
        cx.spawn_in(window, async move |_, cx| {
            cx.background_executor().timer(wait).await;
            let _ = cx.update(|window, _| window.remove_window());
        })
        .detach();
    }

    fn launch(&mut self, index: usize, window: &mut Window, cx: &mut Context<Self>) {
        // Con una búsqueda en curso, lo que se ve es de lo escrito antes: no se abre.
        if self.search.is_some() {
            return;
        }
        let Some(hit) = self.results.get(index) else {
            return;
        };
        if self.mode == Mode::Files {
            if opener::open(&hit.path).is_ok() {
                crate::recent::note(&hit.path);
            }
        } else {
            let _ = Command::new("explorer.exe").arg(&hit.path).spawn();
        }
        self.close(window, cx);
    }
}

impl Render for Launcher {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.receive(cx);
        let p = theme::palette(self.dark);
        // Entra bajando y apareciendo; sale al revés.
        let shown = match self.closing {
            // Acelerando: frenando (como al entrar) casi todo el desvanecido caía en los primeros cuadros.
            Some(since) => 1.0 - (since.elapsed().as_secs_f32() / self.animation.max(0.001)).min(1.0).powi(2),
            None => self.progress(self.opened),
        };
        let moving = self.closing.is_some() || self.opened.elapsed().as_secs_f32() < self.animation || self.grow.1.elapsed().as_secs_f32() < self.animation || self.switched.elapsed().as_secs_f32() < self.animation;
        if moving {
            window.request_animation_frame();
        }
        // Las dos piezas: redondeadas, con su sombra, y un clic dentro no cierra.
        let panel = || {
            div()
                .flex_none()
                .w(px(WIDTH))
                .rounded(px(16.0))
                .overflow_hidden()
                .bg(rgb(p.chrome))
                .border_1()
                .border_color(rgb(p.line))
                .shadow_lg()
                .occlude()
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
        };
        let mut list = div().flex().flex_col().p(px(6.0));
        if self.indexing() {
            let seen = self.files.borrow().as_ref().map_or(0, |i| i.status().1);
            list = list.child(
                div().flex().flex_none().items_center().h(px(ROW)).px(px(10.0)).text_color(rgb(p.dim)).child(format!("Preparando la búsqueda de archivos… {seen} vistos")),
            );
        }
        if self.none {
            list = list.child(div().flex().flex_none().items_center().h(px(ROW)).px(px(10.0)).text_color(rgb(p.dim)).child("Sin resultados"));
        }
        for (i, hit) in self.results.clone().into_iter().enumerate() {
            let chosen = i == self.selected;
            let thumb = extras::has_thumbnail(&hit.path).then(|| self.thumbs.borrow_mut().get(&hit.path)).flatten();
            let picture = match (thumb, hit.icon) {
                (Some(image), _) => img(image).max_w(px(28.0)).max_h(px(28.0)).into_any_element(),
                (None, Some(icon)) => theme::icon(icon, 24.0, if chosen { p.on_accent } else { p.accent_text }),
                (None, None) => div().into_any_element(),
            };
            list = list.child(
                div()
                    .id(("resultado", i))
                    .flex()
                    .flex_none()
                    .items_center()
                    .gap(px(12.0))
                    .h(px(ROW))
                    .px(px(10.0))
                    .rounded(px(10.0))
                    .map(|r| match chosen {
                        true => r.bg(rgb(p.accent)).text_color(rgb(p.on_accent)),
                        false => r.hover(|s| s.bg(rgb(p.hover))),
                    })
                    .child(div().flex().flex_none().items_center().justify_center().size(px(28.0)).child(picture))
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .flex_1()
                            .min_w_0()
                            .child(div().truncate().child(hit.name))
                            .when_some(hit.detail, |d, detail| {
                                d.child(div().truncate().text_size(px(11.0)).when(!chosen, |d| d.text_color(rgb(p.dim))).child(detail))
                            }),
                    )
                    .on_click(cx.listener(move |this, _, window, cx| this.launch(i, window, cx))),
            );
        }
        let height = self.card_height();
        div()
            .flex()
            .flex_col()
            .items_center()
            .size_full()
            .pt(px(MARGIN - 12.0 * (1.0 - shown)))
            .gap(px(GAP))
            .opacity(shown)
            .text_color(rgb(p.text))
            .font_family("Inter")
            // La ventana es más grande que lo que se ve: un clic en lo transparente también cierra.
            .on_mouse_down(MouseButton::Left, cx.listener(|this, _, window, cx| this.close(window, cx)))
            // El campo de texto convierte estas teclas en acciones suyas: se interceptan antes que él.
            .capture_action(cx.listener(|this, _: &MoveDown, _, cx| {
                this.selected = (this.selected + 1).min(this.results.len().saturating_sub(1));
                cx.stop_propagation();
                cx.notify();
            }))
            .capture_action(cx.listener(|this, _: &MoveUp, _, cx| {
                this.selected = this.selected.saturating_sub(1);
                cx.stop_propagation();
                cx.notify();
            }))
            .capture_action(cx.listener(|this, _: &MoveRight, window, cx| this.arrow(Mode::Files, window, cx)))
            .capture_action(cx.listener(|this, _: &MoveLeft, window, cx| this.arrow(Mode::Programs, window, cx)))
            .capture_action(cx.listener(|this, _: &Escape, window, cx| this.close(window, cx)))
            .child(self.tabs(&p, cx))
            .child(
                panel()
                    .flex()
                    .items_center()
                    .gap(px(8.0))
                    .h(px(BAR))
                    .px(px(18.0))
                    .child(lucide(Lucide::Search, 20.0).text_color(rgb(p.dim)))
                    .child(div().flex_1().child(Input::new(&self.input).appearance(false).large())),
            )
            .when(height > 1.0, |d| d.child(panel().h(px(height)).child(list)))
    }
}

/// Win+Alt+Espacio, avisado desde un hilo con su propio bucle de mensajes.
fn listen(pressed: UnboundedSender<()>) {
    #[repr(C)]
    struct Message {
        window: isize,
        message: u32,
        wparam: usize,
        lparam: isize,
        time: u32,
        point: [i32; 2],
    }
    #[link(name = "user32")]
    unsafe extern "system" {
        fn RegisterHotKey(window: isize, id: i32, modifiers: u32, key: u32) -> i32;
        fn GetMessageW(message: *mut Message, window: isize, first: u32, last: u32) -> i32;
    }
    std::thread::spawn(move || {
        const ALT_WIN_NOREPEAT: u32 = 0x1 | 0x8 | 0x4000;
        const SPACE: u32 = 0x20;
        const HOTKEY: u32 = 0x312;
        unsafe {
            // Si otro programa ya tiene la combinación, no hay nada que hacer: el proceso se cierra.
            if RegisterHotKey(0, 1, ALT_WIN_NOREPEAT, SPACE) == 0 {
                std::process::exit(1);
            }
            let mut message: Message = std::mem::zeroed();
            while GetMessageW(&mut message, 0, 0, 0) > 0 {
                if message.message == HOTKEY && pressed.unbounded_send(()).is_err() {
                    break;
                }
            }
        }
    });
}

/// Lo que sobrevive entre una apertura y la siguiente.
#[derive(Clone)]
struct Shared {
    programs: Programs,
    thumbs: Rc<RefCell<extras::Thumbs>>,
    files: Files,
    wake: Wake,
}

/// La ventana abierta, si la hay.
type Open = Rc<RefCell<Option<AnyWindowHandle>>>;

/// Abre la barra; si ya estaba abierta, la cierra.
fn toggle(open: &Open, shared: &Shared, cx: &mut App) {
    let previous = open.borrow_mut().take();
    // Si ya se había cerrado sola (Esc o clic fuera), `update` falla y se abre una nueva.
    if let Some(window) = previous
        && window.update(cx, |_, window, _| window.remove_window()).is_ok()
    {
        return;
    }
    let screen = cx.primary_display().map_or_else(|| Bounds::new(point(px(0.0), px(0.0)), size(px(1920.0), px(1080.0))), |d| d.bounds());
    let window_size = size(px(WIDTH + MARGIN * 2.0), px(HEIGHT));
    let origin = point(screen.origin.x + (screen.size.width - window_size.width) / 2.0, screen.origin.y + screen.size.height * 0.22 - px(MARGIN));
    let options = WindowOptions {
        window_bounds: Some(WindowBounds::Windowed(Bounds::new(origin, window_size))),
        window_background: WindowBackgroundAppearance::Transparent,
        // Al salir ya no tiene el foco, y GPUI limitaría la animación a 30 fps.
        inactive_frame_interval: None,
        titlebar: None,
        kind: WindowKind::PopUp,
        // Se crea oculta y se muestra ya sin marco: si no, el marco parpadea un instante.
        show: false,
        is_movable: false,
        ..Default::default()
    };
    let shared = shared.clone();
    let opening = cx.open_window(options, move |window, cx| {
        let view = cx.new(|cx| Launcher::new(shared, window, cx));
        cx.new(|cx| Root::new(view, window, cx))
    });
    let open = open.clone();
    cx.spawn(async move |cx| {
        let Ok(handle) = opening.await else {
            return;
        };
        let _ = handle.update(cx, |_, window, _| {
            if let Ok(RawWindowHandle::Win32(native)) = HasWindowHandle::window_handle(window).map(|h| h.as_raw()) {
                system::remove_frame(native.hwnd.get());
            }
            // La muestra y le da el foco.
            window.activate_window();
        });
        *open.borrow_mut() = Some(handle.into());
    })
    .detach();
}

pub fn run() {
    // Uno solo: un segundo proceso no podría registrar la combinación.
    if !system::claim("Talis Files-lanzador") {
        return;
    }
    gpui_platform::application().with_assets(gpui_kit_assets::Assets).with_quit_mode(QuitMode::Explicit).run(|cx: &mut App| {
        gpui_component::init(cx);
        theme::load_fonts(cx);
        let (pressed, mut presses) = unbounded();
        let (wake, mut woken) = unbounded();
        listen(pressed);
        let programs: Programs = Arc::default();
        refresh(&programs, Wake(wake.clone()));
        let thumbs = Rc::new(RefCell::new(extras::Thumbs::new(Wake(wake.clone()))));
        // Iconos y lista llegan de otros hilos: se repinta.
        cx.spawn(async move |cx| {
            while woken.next().await.is_some() {
                while woken.try_recv().is_ok() {}
                cx.update(|cx| cx.refresh_windows());
            }
        })
        .detach();
        let open: Open = Open::default();
        let shared = Shared { programs: programs.clone(), thumbs, files: Files::default(), wake: Wake(wake.clone()) };
        cx.spawn(async move |cx| {
            while presses.next().await.is_some() {
                cx.update(|cx| {
                    refresh(&programs, Wake(wake.clone()));
                    toggle(&open, &shared, cx);
                });
            }
        })
        .detach();
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn primero_lo_que_empieza_asi() {
        let programs: Vec<Program> = ["Bloc de notas", "Cámara", "Notion", "Visual Studio Code"].map(|n| Program { name: n.into(), id: n.into() }).into();
        let names = |q| matching(&programs, q).into_iter().map(|p| p.name).collect::<Vec<_>>();
        assert_eq!(names("not"), ["Notion", "Bloc de notas"]);
        assert_eq!(names("camara"), ["Cámara"]);
        assert_eq!(names("vsc"), ["Visual Studio Code"]);
        assert!(names("  ").is_empty() && names("zzz").is_empty());
    }

    #[test]
    fn hay_programas_instalados_y_tienen_icono() {
        #[link(name = "ole32")]
        unsafe extern "system" {
            fn OleInitialize(reserved: *mut std::ffi::c_void) -> i32;
        }
        unsafe { OleInitialize(std::ptr::null_mut()) };
        let programs = installed();
        assert!(programs.len() > 5, "{}", programs.len());
        let with_icon = programs.iter().take(10).filter(|p| extras::shell_icon(&p.shell_path()).is_some()).count();
        assert!(with_icon >= 8, "{with_icon} de 10");
    }
}
