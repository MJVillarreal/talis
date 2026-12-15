//! El lanzador: un proceso en segundo plano (`--lanzador`) que con Win+Alt+Espacio abre una barra
//! flotante para buscar programas y abrirlos.

use std::{cell::RefCell, os::windows::process::CommandExt as _, path::PathBuf, process::Command, rc::Rc, sync::{Arc, Mutex}, time::{Duration, Instant}};

use futures::{StreamExt as _, channel::mpsc::{UnboundedSender, unbounded}};
use gpui::{
    AnyWindowHandle, App, Bounds, Context, Entity, KeyDownEvent, MouseButton, QuitMode, Subscription, Window,
    WindowBackgroundAppearance, WindowBounds, WindowKind, WindowOptions, div, img, point, prelude::*, px, rgb, size,
};
use gpui_component::{Root, Sizable as _, Theme, input::{Escape, Input, InputEvent, InputState}};
use raw_window_handle::{HasWindowHandle, RawWindowHandle};

use crate::{config, extras::{self, Wake}, system, theme::{self, Lucide, lucide}};

const WIDTH: f32 = 620.0;
const BAR: f32 = 58.0;
const ROW: f32 = 46.0;
const SHOWN: usize = 8;
/// Aire entre la barra y los resultados.
const GAP: f32 = 10.0;
/// Margen transparente alrededor, para la sombra.
const MARGIN: f32 = 24.0;
/// Alto de la ventana: fijo y transparente, así los resultados crecen sin que dé saltos.
const HEIGHT: f32 = MARGIN * 2.0 + BAR + GAP + SHOWN as f32 * ROW + 12.0;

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
    results: Vec<Program>,
    selected: usize,
    dark: bool,
    /// Duración de las animaciones (0 si están desactivadas).
    animation: f32,
    opened: Instant,
    closing: Option<Instant>,
    /// Alto del cuadro de resultados desde el que se anima, y cuándo cambió.
    grow: (f32, Instant),
    _subscriptions: Vec<Subscription>,
}

impl Launcher {
    fn new(programs: Programs, thumbs: Rc<RefCell<extras::Thumbs>>, window: &mut Window, cx: &mut Context<Self>) -> Self {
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
                    let from = this.card_height();
                    this.results = matching(&this.programs.lock().unwrap(), &query);
                    this.selected = 0;
                    this.grow = (from, Instant::now());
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
        Launcher { programs, thumbs, input, results: Vec::new(), selected: 0, dark, animation, opened: now, closing: None, grow: (0.0, now), _subscriptions: subscriptions }
    }

    /// De 0 a 1 desde `since`, frenando al final.
    fn progress(&self, since: Instant) -> f32 {
        let t = (since.elapsed().as_secs_f32() / self.animation.max(0.001)).min(1.0);
        1.0 - (1.0 - t).powi(3)
    }

    /// Alto del cuadro de resultados en este instante.
    fn card_height(&self) -> f32 {
        let target = if self.results.is_empty() { 0.0 } else { self.results.len() as f32 * ROW + 12.0 };
        let (from, since) = self.grow;
        from + (target - from) * self.progress(since)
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
        if let Some(program) = self.results.get(index) {
            let _ = Command::new("explorer.exe").arg(program.shell_path()).spawn();
            self.close(window, cx);
        }
    }
}

impl Render for Launcher {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = theme::palette(self.dark);
        // Entra bajando y apareciendo; sale al revés.
        let shown = match self.closing {
            // Acelerando: frenando (como al entrar) casi todo el desvanecido caía en los primeros cuadros.
            Some(since) => 1.0 - (since.elapsed().as_secs_f32() / self.animation.max(0.001)).min(1.0).powi(2),
            None => self.progress(self.opened),
        };
        let moving = self.closing.is_some() || self.opened.elapsed().as_secs_f32() < self.animation || self.grow.1.elapsed().as_secs_f32() < self.animation;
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
        for (i, program) in self.results.clone().into_iter().enumerate() {
            let icon = self.thumbs.borrow_mut().get(&program.shell_path());
            list = list.child(
                div()
                    .id(("programa", i))
                    .flex()
                    .flex_none()
                    .items_center()
                    .gap(px(12.0))
                    .h(px(ROW))
                    .px(px(10.0))
                    .rounded(px(10.0))
                    .map(|r| match i == self.selected {
                        true => r.bg(rgb(p.accent)).text_color(rgb(p.on_accent)),
                        false => r.hover(|s| s.bg(rgb(p.hover))),
                    })
                    .child(div().size(px(28.0)).flex_none().when_some(icon, |d, icon| d.child(img(icon).size(px(28.0)))))
                    .child(div().truncate().child(program.name))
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
            .capture_key_down(cx.listener(|this, event: &KeyDownEvent, window, cx| {
                let last = this.results.len().saturating_sub(1);
                match event.keystroke.key.as_str() {
                    "down" => this.selected = (this.selected + 1).min(last),
                    "up" => this.selected = this.selected.saturating_sub(1),
                    "escape" => this.close(window, cx),
                    _ => return,
                }
                cx.stop_propagation();
                cx.notify();
            }))
            // El campo de texto se queda con Escape antes de que llegue como tecla.
            .capture_action(cx.listener(|this, _: &Escape, window, cx| this.close(window, cx)))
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

/// La ventana abierta, si la hay.
type Open = Rc<RefCell<Option<AnyWindowHandle>>>;

/// Abre la barra; si ya estaba abierta, la cierra.
fn toggle(open: &Open, programs: &Programs, thumbs: &Rc<RefCell<extras::Thumbs>>, cx: &mut App) {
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
    let (list, icons) = (programs.clone(), thumbs.clone());
    let opening = cx.open_window(options, move |window, cx| {
        let view = cx.new(|cx| Launcher::new(list, icons, window, cx));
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
    if !system::claim("Explorador-lanzador") {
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
        cx.spawn(async move |cx| {
            while presses.next().await.is_some() {
                cx.update(|cx| {
                    refresh(&programs, Wake(wake.clone()));
                    toggle(&open, &programs, &thumbs, cx);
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
