//! Vídeo y audio: mpv en un proceso aparte, dibujando en una ventana hija. No se carga hasta usarlo.
//! Los controles son nuestros y hablan con él por una tubería.

use std::{
    cell::Cell,
    io::{BufRead as _, BufReader, Write as _},
    path::{Path, PathBuf},
    process::{Child, Command},
    sync::{
        Arc, Mutex,
        atomic::{AtomicUsize, Ordering::Relaxed},
        mpsc,
    },
    time::{Duration, Instant},
};

#[link(name = "user32")]
unsafe extern "system" {
    fn CreateWindowExW(
        ex_style: u32, class: *const u16, title: *const u16, style: u32,
        x: i32, y: i32, width: i32, height: i32,
        parent: isize, menu: isize, instance: isize, param: isize,
    ) -> isize;
    fn MoveWindow(window: isize, x: i32, y: i32, width: i32, height: i32, repaint: i32) -> i32;
    fn DestroyWindow(window: isize) -> i32;
    fn ShowWindow(window: isize, command: i32) -> i32;
}

#[derive(Clone, Copy, Default)]
pub struct State {
    /// Segundos.
    pub time: f64,
    pub duration: f64,
    pub paused: bool,
    pub muted: bool,
    /// Ya hay imagen que enseñar.
    pub ready: bool,
    /// Cuándo contestó mpv, para avanzar la barra entre respuesta y respuesta.
    sampled: Option<Instant>,
}

pub struct Player {
    child: Child,
    window: isize,
    area: [i32; 4],
    commands: mpsc::Sender<String>,
    state: Arc<Mutex<State>>,
    /// Último salto pedido: se enseña hasta que mpv lo alcanza.
    held: Cell<Option<(f64, Instant)>>,
    /// Con la barra agarrada: si estaba sonando, para reanudar al soltar.
    grabbed: Cell<Option<bool>>,
    /// La ventana nace oculta: vacía dejaría ver a través.
    visible: Cell<bool>,
    started: Instant,
}

/// El valor de `key` en una respuesta de mpv; basta para números y booleanos.
fn field<'a>(reply: &'a str, key: &str) -> Option<&'a str> {
    let after = reply.split_once(&format!("\"{key}\":"))?.1;
    after.split([',', '}']).next()
}

/// Manda las órdenes y pregunta el estado diez veces por segundo, hasta que mpv se va.
fn talk(pipe: &str, commands: mpsc::Receiver<String>, state: &Mutex<State>) -> Option<()> {
    // mpv tarda un momento en crear la tubería.
    let pipe = (0..100).find_map(|_| {
        std::thread::sleep(Duration::from_millis(30));
        std::fs::OpenOptions::new().read(true).write(true).open(pipe).ok()
    })?;
    let mut pipe = BufReader::new(pipe);
    loop {
        match commands.recv_timeout(Duration::from_millis(100)) {
            Ok(command) => {
                let mut batch: Vec<String> = std::iter::once(command).chain(commands.try_iter()).collect();
                // Al arrastrar se acumulan saltos: solo importa el último.
                let last = batch.iter().rposition(|c| c.starts_with(r#"["seek""#));
                let mut index = 0;
                batch.retain(|c| {
                    index += 1;
                    !c.starts_with(r#"["seek""#) || Some(index - 1) == last
                });
                for command in batch {
                    writeln!(pipe.get_mut(), "{{\"command\":{command}}}").ok()?;
                }
            }
            Err(mpsc::RecvTimeoutError::Timeout) => {}
            Err(mpsc::RecvTimeoutError::Disconnected) => return Some(()),
        }
        // Una pregunta y su respuesta cada vez: así leer nunca bloquea una escritura.
        let mut ask = |id: u8, property: &str| {
            let question = format!("{{\"command\":[\"get_property\",\"{property}\"],\"request_id\":{id}}}");
            writeln!(pipe.get_mut(), "{question}").ok()?;
            loop {
                let mut line = String::new();
                if pipe.read_line(&mut line).ok()? == 0 {
                    return None;
                }
                if field(&line, "request_id") == Some(&id.to_string()) {
                    return Some(field(&line, "data").map(str::to_owned));
                }
            }
        };
        let time = ask(1, "time-pos")?;
        let duration = ask(2, "duration")?;
        let paused = ask(3, "pause")?;
        let muted = ask(4, "mute")?;
        let drawing = ask(5, "vo-configured")?;
        let mut state = state.lock().ok()?;
        let number = |value: Option<String>| value.and_then(|v| v.parse::<f64>().ok());
        state.ready |= time.is_some() && drawing.is_some_and(|v| v == "true");
        state.time = number(time).unwrap_or(state.time);
        state.duration = number(duration).unwrap_or(state.duration);
        state.paused = paused.is_some_and(|v| v == "true");
        state.muted = muted.is_some_and(|v| v == "true");
        state.sampled = Some(Instant::now());
    }
}

/// Junto al programa o, al compilar, en la carpeta del proyecto.
fn mpv() -> Option<PathBuf> {
    let beside = std::env::current_exe().ok()?.with_file_name("mpv").join("mpv.exe");
    let project = Path::new(env!("CARGO_MANIFEST_DIR")).join(r"mpv\mpv.exe");
    [beside, project].into_iter().find(|p| p.is_file())
}

impl Player {
    /// `area` es [x, y, ancho, alto] en píxeles dentro de la ventana `parent`.
    pub fn start(parent: isize, area: [i32; 4], file: &Path) -> Option<Self> {
        let exe = mpv()?;
        static COUNT: AtomicUsize = AtomicUsize::new(0);
        let pipe = format!(
            r"\\.\pipe\explorador-mpv-{}-{}",
            std::process::id(),
            COUNT.fetch_add(1, Relaxed)
        );
        let class: Vec<u16> = "STATIC\0".encode_utf16().collect();
        // Hija, oculta, desactivada (el ratón llega al explorador) y negra desde el principio.
        const STYLE: u32 = 0x4000_0000 | 0x0400_0000 | 0x0800_0000 | 0x0004;
        let [x, y, w, h] = area;
        let window = unsafe {
            CreateWindowExW(
                0, class.as_ptr(), std::ptr::null(), STYLE,
                x, y, w, h, parent, 0, 0, 0,
            )
        };
        if window == 0 {
            return None;
        }
        let child = Command::new(exe)
            .arg(format!("--wid={window}"))
            .arg(format!("--input-ipc-server={pipe}"))
            .args(["--osc=no", "--input-vo-keyboard=no", "--input-cursor=no", "--background-color=#000000"])
            .args(["--no-config", "--force-window=yes", "--keep-open=yes", "--hwdec=auto-safe"])
            .args(["--really-quiet", "--"])
            .arg(file)
            .spawn();
        match child {
            Ok(child) => {
                let (commands, received) = mpsc::channel();
                let state = Arc::new(Mutex::new(State::default()));
                let shared = state.clone();
                std::thread::spawn(move || talk(&pipe, received, &shared));
                Some(Self { child, window, area, commands, state, held: Cell::new(None), grabbed: Cell::new(None), visible: Cell::new(false), started: Instant::now() })
            }
            Err(_) => {
                unsafe { DestroyWindow(window) };
                None
            }
        }
    }

    pub fn state(&self) -> State {
        let mut now = self.state.lock().map(|s| *s).unwrap_or_default();
        match (self.held.get(), now.sampled) {
            (Some((target, since)), _) if since.elapsed() < Duration::from_millis(350) => {
                now.time = target;
            }
            (_, Some(sampled)) if !now.paused => {
                now.time = (now.time + sampled.elapsed().as_secs_f64()).min(now.duration);
            }
            _ => {}
        }
        now
    }

    fn send(&self, command: String) {
        // Si mpv ya no está, no hay nada que hacer con la orden.
        let _ = self.commands.send(command);
    }

    pub fn toggle(&self) {
        let now = self.state();
        // Terminado: volver a empezar.
        if now.paused && now.duration > 0.0 && now.time >= now.duration - 0.2 {
            self.seek(0.0);
        }
        self.send(r#"["cycle","pause"]"#.to_owned());
    }

    pub fn seek(&self, seconds: f64) {
        self.held.set(Some((seconds, Instant::now())));
        self.send(format!(r#"["seek",{seconds:.3},"absolute+exact"]"#));
    }

    /// Mientras se sujeta la barra no avanza.
    pub fn grab(&self, holding: bool) {
        match (holding, self.grabbed.get()) {
            (true, None) => {
                self.grabbed.set(Some(!self.state().paused));
                self.send(r#"["set_property","pause",true]"#.to_owned());
            }
            (false, Some(playing)) => {
                self.grabbed.set(None);
                if playing {
                    self.send(r#"["set_property","pause",false]"#.to_owned());
                }
            }
            _ => {}
        }
    }

    pub fn mute(&self) {
        self.send(r#"["cycle","mute"]"#.to_owned());
    }

    /// Enseña u oculta el vídeo; solo se enseña cuando ya tiene imagen.
    pub fn show(&self, wanted: bool) -> bool {
        // Si mpv no avisa en 3 segundos, se enseña igual.
        let ready = self.state().ready || self.started.elapsed() > Duration::from_secs(3);
        let visible = wanted && ready;
        if visible != self.visible.get() {
            self.visible.set(visible);
            const HIDE: i32 = 0;
            const SHOW_WITHOUT_FOCUS: i32 = 8;
            unsafe { ShowWindow(self.window, if visible { SHOW_WITHOUT_FOCUS } else { HIDE }) };
        }
        visible
    }

    pub fn pause(&self) {
        self.send(r#"["set_property","pause",true]"#.to_owned());
    }

    pub fn place(&mut self, area: [i32; 4]) {
        if self.area != area {
            self.area = area;
            let [x, y, w, h] = area;
            unsafe { MoveWindow(self.window, x, y, w, h, 1) };
        }
    }

    pub fn finished(&mut self) -> bool {
        !matches!(self.child.try_wait(), Ok(None))
    }
}

impl Drop for Player {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
        unsafe { DestroyWindow(self.window) };
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn obedece_los_controles() {
        if mpv().is_none() {
            return;
        }
        // Dos segundos de silencio.
        let wav = std::env::temp_dir().join(format!("explorador-silencio-{}.wav", std::process::id()));
        let mut data = b"RIFF\x24\x7d\0\0WAVEfmt \x10\0\0\0\x01\0\x01\0\x40\x1f\0\0\x80\x3e\0\0\x02\0\x10\0data\0\x7d\0\0".to_vec();
        data.resize(data.len() + 32_000, 0);
        std::fs::write(&wav, data).unwrap();
        let class: Vec<u16> = "STATIC\0".encode_utf16().collect();
        // Ventana emergente sin WS_VISIBLE: no se ve.
        let parent = unsafe {
            CreateWindowExW(0, class.as_ptr(), std::ptr::null(), 0x8000_0000, 0, 0, 640, 400, 0, 0, 0, 0)
        };
        let mut player = Player::start(parent, [0, 0, 640, 400], &wav).expect("no arranca");
        let wait = |ok: &dyn Fn(State) -> bool| {
            (0..80).any(|_| {
                std::thread::sleep(Duration::from_millis(50));
                ok(player.state())
            })
        };
        assert!(wait(&|s| (s.duration - 2.0).abs() < 0.1), "sin duración");
        assert!(wait(&|s| s.ready), "no avisa de que ya se puede enseñar");
        player.toggle();
        assert!(wait(&|s| s.paused), "no pausa");
        player.seek(1.0);
        std::thread::sleep(Duration::from_millis(400));
        assert!((player.state().time - 1.0).abs() < 0.1, "no salta");
        // Agarrar una barra en pausa no la pone a sonar al soltar.
        player.grab(true);
        player.grab(false);
        std::thread::sleep(Duration::from_millis(300));
        assert!(player.state().paused);
        player.toggle();
        assert!(wait(&|s| !s.paused), "no reanuda");
        player.grab(true);
        assert!(wait(&|s| s.paused), "sigue sonando agarrada");
        player.grab(false);
        assert!(wait(&|s| !s.paused), "no reanuda al soltar");
        assert!(!player.finished());
        drop(player);
        unsafe { DestroyWindow(parent) };
        std::fs::remove_file(wav).unwrap();
    }
}
