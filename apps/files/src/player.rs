//! Video and audio: mpv in a separate process, drawing into a child window. Not loaded until used.
//! The controls are ours and talk to it through a pipe.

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
    /// Seconds.
    pub time: f64,
    pub duration: f64,
    pub paused: bool,
    pub muted: bool,
    /// There is a picture to show now.
    pub ready: bool,
    /// When mpv answered, to advance the bar between one answer and the next.
    sampled: Option<Instant>,
}

pub struct Player {
    child: Child,
    window: isize,
    area: [i32; 4],
    commands: mpsc::Sender<String>,
    state: Arc<Mutex<State>>,
    /// Last seek requested: shown until mpv reaches it.
    held: Cell<Option<(f64, Instant)>>,
    /// While the bar is held: whether it was playing, to resume on release.
    grabbed: Cell<Option<bool>>,
    /// The window is born hidden: empty, it would be see-through.
    visible: Cell<bool>,
    started: Instant,
}

/// The value of `key` in an mpv reply; enough for numbers and booleans.
fn field<'a>(reply: &'a str, key: &str) -> Option<&'a str> {
    let after = reply.split_once(&format!("\"{key}\":"))?.1;
    after.split([',', '}']).next()
}

/// Sends the commands and asks for the state ten times a second, until mpv goes away.
fn talk(pipe: &str, commands: mpsc::Receiver<String>, state: &Mutex<State>) -> Option<()> {
    // mpv takes a moment to create the pipe.
    let pipe = (0..100).find_map(|_| {
        std::thread::sleep(Duration::from_millis(30));
        std::fs::OpenOptions::new().read(true).write(true).open(pipe).ok()
    })?;
    let mut pipe = BufReader::new(pipe);
    loop {
        match commands.recv_timeout(Duration::from_millis(100)) {
            Ok(command) => {
                let mut batch: Vec<String> = std::iter::once(command).chain(commands.try_iter()).collect();
                // Dragging piles up seeks: only the last one matters.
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
        // One question and its answer at a time: that way reading never blocks a write.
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

/// Next to the program or, when building, in the project folder.
fn mpv() -> Option<PathBuf> {
    let beside = std::env::current_exe().ok()?.with_file_name("mpv").join("mpv.exe");
    let project = Path::new(env!("CARGO_MANIFEST_DIR")).join(r"..\..\mpv\mpv.exe");
    [beside, project].into_iter().find(|p| p.is_file())
}

impl Player {
    /// `area` is [x, y, width, height] in pixels inside the `parent` window.
    pub fn start(parent: isize, area: [i32; 4], file: &Path) -> Option<Self> {
        let exe = mpv()?;
        static COUNT: AtomicUsize = AtomicUsize::new(0);
        let pipe = format!(
            r"\\.\pipe\talis-mpv-{}-{}",
            std::process::id(),
            COUNT.fetch_add(1, Relaxed)
        );
        let class: Vec<u16> = "STATIC\0".encode_utf16().collect();
        // Child, hidden, disabled (the mouse reaches the explorer) and black from the start.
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
        // If mpv is gone, there is nothing to do with the command.
        let _ = self.commands.send(command);
    }

    pub fn toggle(&self) {
        let now = self.state();
        // Finished: start over.
        if now.paused && now.duration > 0.0 && now.time >= now.duration - 0.2 {
            self.seek(0.0);
        }
        self.send(r#"["cycle","pause"]"#.to_owned());
    }

    pub fn seek(&self, seconds: f64) {
        self.held.set(Some((seconds, Instant::now())));
        self.send(format!(r#"["seek",{seconds:.3},"absolute+exact"]"#));
    }

    /// While the bar is held it does not advance.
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

    /// Shows or hides the video; it is only shown once it has a picture.
    pub fn show(&self, wanted: bool) -> bool {
        // If mpv says nothing in 3 seconds, show it anyway.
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
    fn obeys_the_controls() {
        if mpv().is_none() {
            return;
        }
        // Two seconds of silence.
        let wav = std::env::temp_dir().join(format!("talis-silence-{}.wav", std::process::id()));
        let mut data = b"RIFF\x24\x7d\0\0WAVEfmt \x10\0\0\0\x01\0\x01\0\x40\x1f\0\0\x80\x3e\0\0\x02\0\x10\0data\0\x7d\0\0".to_vec();
        data.resize(data.len() + 32_000, 0);
        std::fs::write(&wav, data).unwrap();
        let class: Vec<u16> = "STATIC\0".encode_utf16().collect();
        // A popup window without WS_VISIBLE: not seen.
        let parent = unsafe {
            CreateWindowExW(0, class.as_ptr(), std::ptr::null(), 0x8000_0000, 0, 0, 640, 400, 0, 0, 0, 0)
        };
        let mut player = Player::start(parent, [0, 0, 640, 400], &wav).expect("does not start");
        let wait = |ok: &dyn Fn(State) -> bool| {
            (0..80).any(|_| {
                std::thread::sleep(Duration::from_millis(50));
                ok(player.state())
            })
        };
        assert!(wait(&|s| (s.duration - 2.0).abs() < 0.1), "no duration");
        assert!(wait(&|s| s.ready), "never says it can be shown");
        player.toggle();
        assert!(wait(&|s| s.paused), "does not pause");
        player.seek(1.0);
        std::thread::sleep(Duration::from_millis(400));
        assert!((player.state().time - 1.0).abs() < 0.1, "does not seek");
        // Grabbing a paused bar does not start it playing on release.
        player.grab(true);
        player.grab(false);
        std::thread::sleep(Duration::from_millis(300));
        assert!(player.state().paused);
        player.toggle();
        assert!(wait(&|s| !s.paused), "does not resume");
        player.grab(true);
        assert!(wait(&|s| s.paused), "keeps playing while held");
        player.grab(false);
        assert!(wait(&|s| !s.paused), "does not resume on release");
        assert!(!player.finished());
        drop(player);
        unsafe { DestroyWindow(parent) };
        std::fs::remove_file(wav).unwrap();
    }
}
