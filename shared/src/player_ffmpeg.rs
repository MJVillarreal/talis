//! Video and sound on Linux, with the `ffmpeg` and `ffprobe` programs the system already has: nothing is linked in and
//! nothing stays resident. Playing is one `ffmpeg` process that sends the pictures here and the sound to the
//! desktop's audio (PulseAudio or PipeWire); pausing, seeking or changing the volume ends it and starts another at the
//! right moment. The bar and the types are the same as on Windows, so the programs do not tell the difference.

use std::{
    io::Read,
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};

use gpui::RenderImage;

use super::{Shown, image_of};

/// The biggest picture asked of ffmpeg: what the preview can show, not more.
const WIDEST: u32 = 1280;
/// A volume change on a playing file restarts it: not more often than this.
const RESTART: Duration = Duration::from_millis(300);

type Frame = (u32, u32, Vec<u8>);

/// What the reader of the pictures leaves for the window to take.
#[derive(Default)]
struct Slot {
    /// Which run of ffmpeg the picture belongs to: a picture of an ended run is not kept.
    run: u64,
    frame: Option<Frame>,
    fresh: bool,
}

pub struct Player {
    clip: PathBuf,
    length: f32,
    /// The size of the pictures, if the file has video.
    size: Option<(u32, u32)>,
    slot: Arc<Mutex<Slot>>,
    child: Option<Child>,
    run: u64,
    /// Where it was when it was last started or stopped, and when that was.
    base: f32,
    started: Instant,
    playing: bool,
    volume: f32,
    muted: bool,
    /// The volume was changed while playing and the sound still has the old one.
    stale: Option<Instant>,
    /// Whether it was playing when the bar was taken hold of.
    held: Option<bool>,
    /// A picture is on its way: the first one, or the one of the moment moved to.
    pub waiting: bool,
}

/// What `ffprobe` says of a file: its length and the size of its video, if it has one.
fn probe(clip: &Path) -> Option<(f32, Option<(u32, u32)>)> {
    let out = Command::new("ffprobe")
        .args(["-v", "error", "-show_entries", "format=duration:stream=codec_type,width,height:stream_disposition=attached_pic", "-of", "default=noprint_wrappers=1"])
        .arg(clip)
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .output()
        .ok()?;
    let text = String::from_utf8_lossy(&out.stdout);
    let (mut length, mut video, mut width, mut height, mut cover) = (None, false, 0, 0, false);
    for line in text.lines() {
        match line.split_once('=') {
            Some(("duration", value)) => length = value.parse::<f32>().ok().filter(|l| l.is_finite()),
            Some(("codec_type", value)) => {
                // A new stream starts: only the first video counts.
                if value == "video" && !video {
                    video = true;
                } else if value == "video" {
                    cover = true;
                }
            }
            Some(("width", value)) if !cover && width == 0 => width = value.parse().unwrap_or(0),
            Some(("height", value)) if !cover && height == 0 => height = value.parse().unwrap_or(0),
            Some(("DISPOSITION:attached_pic", "1")) if width == 0 => video = false,
            _ => {}
        }
    }
    let size = (video && width > 0 && height > 0).then(|| {
        // Even sizes (video wants them), not wider than needed.
        let scale = (WIDEST as f32 / width as f32).min(1.0);
        (((width as f32 * scale) as u32).max(2) & !1, ((height as f32 * scale) as u32).max(2) & !1)
    });
    Some((length.unwrap_or(0.0), size))
}

impl Player {
    pub fn open(clip: &Path) -> std::io::Result<Self> {
        let (length, size) = probe(clip).filter(|(length, _)| *length > 0.0).ok_or_else(|| std::io::Error::other("ffmpeg cannot play it"))?;
        let mut player = Player {
            clip: clip.to_owned(),
            length,
            size,
            slot: Arc::default(),
            child: None,
            run: 0,
            base: 0.0,
            started: Instant::now(),
            playing: false,
            volume: 1.0,
            muted: false,
            stale: None,
            held: None,
            waiting: size.is_some(),
        };
        player.still();
        Ok(player)
    }

    pub fn failed(&self) -> bool {
        false
    }

    /// It cannot be played: `open` already said so.
    pub fn unplayable(&self) -> bool {
        false
    }

    /// In seconds.
    pub fn duration(&self) -> f32 {
        self.length
    }

    /// Plays or pauses; at the end, plays again from the start.
    pub fn toggle(&mut self) {
        match self.playing() {
            true => self.pause(),
            false => self.play(),
        }
    }

    /// The position bar is held at `share` of the whole: it stays there, paused, until [`Player::release`].
    pub fn grab(&mut self, share: f32) {
        if self.held.is_none() {
            self.held = Some(self.playing());
        }
        self.pause();
        self.seek(share * self.length);
    }

    pub fn release(&mut self) {
        if self.held.take() == Some(true) {
            self.play();
        }
    }

    pub fn shown(&self) -> Shown {
        Shown { at: self.at(), length: self.length, playing: self.playing(), muted: self.muted, volume: self.volume }
    }

    /// Where it is, in seconds.
    pub fn at(&self) -> f32 {
        match self.playing {
            true => (self.base + self.started.elapsed().as_secs_f32()).min(self.length),
            false => self.base,
        }
    }

    pub fn playing(&self) -> bool {
        self.playing && self.at() < self.length - 0.05
    }

    pub fn muted(&self) -> bool {
        self.muted
    }

    pub fn mute(&mut self) {
        self.muted = !self.muted;
        self.changed_sound();
    }

    /// From 0 to 1.
    pub fn volume(&self) -> f32 {
        self.volume
    }

    /// Turning it also brings the sound back.
    pub fn set_volume(&mut self, volume: f32) {
        self.volume = volume.clamp(0.0, 1.0);
        self.muted = false;
        self.changed_sound();
    }

    pub fn play(&mut self) {
        if self.at() >= self.length - 0.05 {
            self.base = 0.0;
        }
        self.start();
    }

    pub fn pause(&mut self) {
        if self.playing {
            self.base = self.at();
            self.stop();
            // The picture where it stopped is the one the next frame already left.
        }
    }

    pub fn seek(&mut self, seconds: f32) {
        self.base = seconds.clamp(0.0, (self.length - 0.1).max(0.0));
        match self.playing {
            true => self.start(),
            false => self.still(),
        }
    }

    /// Whether it has something to look at.
    pub fn has_picture(&self) -> bool {
        self.size.is_some()
    }

    /// The picture due now as something to draw, if it is a new one.
    pub fn picture(&mut self, _room: (u32, u32)) -> Option<Arc<RenderImage>> {
        // A change of volume waits a moment so that dragging the bar does not start ffmpeg at every pixel.
        if self.stale.is_some_and(|at| at.elapsed() >= RESTART) && self.playing() {
            self.start();
        }
        // The end: the run is over.
        if self.playing && self.at() >= self.length - 0.05 {
            self.base = self.length;
            self.stop();
        }
        let mut slot = self.slot.lock().ok()?;
        if !slot.fresh {
            return None;
        }
        slot.fresh = false;
        self.waiting = false;
        let frame = slot.frame.clone();
        drop(slot);
        image_of(frame)
    }

    fn changed_sound(&mut self) {
        if self.playing {
            self.stale = Some(Instant::now());
        }
    }

    fn stop(&mut self) {
        self.playing = false;
        self.stale = None;
        self.run += 1;
        // From here the pictures of the run that ended are no longer kept.
        if let Ok(mut slot) = self.slot.lock() {
            slot.run = self.run;
        }
        if let Some(mut child) = self.child.take() {
            let _ = child.kill();
            let _ = child.wait();
        }
    }

    /// Plays from `base`: video to be read here, sound to the audio of the desktop.
    fn start(&mut self) {
        self.stop();
        let mut command = Command::new("ffmpeg");
        command.args(["-hide_banner", "-loglevel", "quiet", "-nostdin", "-re", "-ss"]).arg(format!("{:.3}", self.base)).arg("-i").arg(&self.clip);
        if let Some((width, height)) = self.size {
            command.args(["-map", "0:v:0", "-vf"]).arg(format!("scale={width}:{height}")).args(["-r", "30", "-pix_fmt", "bgra", "-f", "rawvideo", "pipe:1"]);
        }
        let volume = if self.muted { 0.0 } else { self.volume };
        command.args(["-map", "0:a:0?", "-vn", "-af"]).arg(format!("volume={volume:.2}")).args(["-f", "pulse", "-name", "Talis Files", "default"]);
        command.stdin(Stdio::null()).stdout(if self.size.is_some() { Stdio::piped() } else { Stdio::null() }).stderr(Stdio::null());
        let Ok(mut child) = command.spawn() else { return };
        if let (Some((width, height)), Some(mut pipe)) = (self.size, child.stdout.take()) {
            self.reading(width, height, move |buffer| pipe.read_exact(buffer).is_ok());
        }
        self.child = Some(child);
        self.started = Instant::now();
        self.playing = true;
        self.stale = None;
        self.waiting = self.size.is_some();
    }

    /// The picture at `base`, with the file paused there.
    fn still(&mut self) {
        let Some((width, height)) = self.size else { return };
        self.stop();
        let Ok(mut child) = Command::new("ffmpeg")
            .args(["-hide_banner", "-loglevel", "quiet", "-nostdin", "-ss"])
            .arg(format!("{:.3}", self.base))
            .arg("-i")
            .arg(&self.clip)
            .args(["-map", "0:v:0", "-frames:v", "1", "-vf"])
            .arg(format!("scale={width}:{height}"))
            .args(["-pix_fmt", "bgra", "-f", "rawvideo", "pipe:1"])
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
        else {
            return;
        };
        if let Some(mut pipe) = child.stdout.take() {
            self.reading(width, height, move |buffer| pipe.read_exact(buffer).is_ok());
        }
        // It ends by itself after the one picture.
        self.waiting = true;
        std::thread::spawn(move || {
            let _ = child.wait();
        });
    }

    /// A thread that takes the pictures as they come, one at a time, and leaves the last one.
    fn reading(&mut self, width: u32, height: u32, mut next: impl FnMut(&mut [u8]) -> bool + Send + 'static) {
        let (slot, run) = (self.slot.clone(), self.run);
        std::thread::spawn(move || {
            let mut buffer = vec![0u8; width as usize * height as usize * 4];
            while next(&mut buffer) {
                let Ok(mut slot) = slot.lock() else { return };
                // Another run began: this one's pictures are no longer wanted.
                if slot.run != run {
                    return;
                }
                slot.frame = Some((width, height, buffer.clone()));
                slot.fresh = true;
            }
        });
    }
}

impl Drop for Player {
    fn drop(&mut self) {
        self.stop();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A clip of three seconds, made by ffmpeg itself. Without a sound: the tests must not make any.
    fn clip() -> Option<PathBuf> {
        let file = std::env::temp_dir().join(format!("talis-player-test-{}.mp4", std::process::id()));
        let made = Command::new("ffmpeg")
            .args(["-hide_banner", "-loglevel", "quiet", "-y", "-f", "lavfi", "-i", "testsrc=duration=3:size=320x180:rate=30"])
            .arg(&file)
            .status()
            .ok()?;
        made.success().then_some(file)
    }

    fn wait(player: &mut Player, what: impl Fn(&mut Player) -> bool) -> bool {
        for _ in 0..100 {
            if what(player) {
                return true;
            }
            std::thread::sleep(Duration::from_millis(50));
        }
        false
    }

    #[test]
    fn a_clip_has_a_length_a_picture_and_moves() {
        let Some(file) = clip() else { return };
        let mut player = Player::open(&file).unwrap();
        assert!((player.duration() - 3.0).abs() < 0.3);
        assert!(player.has_picture());
        assert!(wait(&mut player, |p| p.picture((320, 180)).is_some()), "no first picture");
        player.play();
        assert!(wait(&mut player, |p| p.at() > 0.5 && p.playing()));
        player.pause();
        let stopped = player.at();
        std::thread::sleep(Duration::from_millis(300));
        assert_eq!(player.at(), stopped);
        player.seek(2.0);
        assert!((player.at() - 2.0).abs() < 0.01);
        assert!(wait(&mut player, |p| p.picture((320, 180)).is_some()), "no picture after moving");
        let _ = std::fs::remove_file(file);
    }

    #[test]
    fn what_is_not_media_cannot_be_opened() {
        let file = std::env::temp_dir().join(format!("talis-player-text-{}.txt", std::process::id()));
        std::fs::write(&file, "hello").unwrap();
        assert!(Player::open(&file).is_err());
        let _ = std::fs::remove_file(file);
    }
}
