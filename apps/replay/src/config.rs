//! What the person chose, kept in %APPDATA%\Talis Replay\replay.toml, and what it costs.

use std::{
    path::PathBuf,
    sync::{LazyLock, RwLock},
};

use talis_shared::log;
use windows::Win32::UI::Input::KeyboardAndMouse::{MOD_ALT, MOD_CONTROL, MOD_SHIFT, MOD_WIN};

pub const DURATIONS: [u32; 4] = [30, 60, 120, 300];
pub const LIMITS: [u32; 5] = [0, 5, 10, 25, 50];
pub const LOW: u32 = 0;
pub const MEDIUM: u32 = 1;
pub const HIGH: u32 = 2;
/// Memory the capture and the encoder take before keeping anything, as measured at 1080p.
const BASE_MB: f64 = 90.0;

#[derive(Clone, PartialEq, Debug)]
pub struct Config {
    pub seconds: u32,
    pub quality: u32,
    /// Height of the recording; 0 keeps the screen's.
    pub height: u32,
    pub fps: u32,
    pub audio: bool,
    pub mic: bool,
    /// Which microphone; empty follows the Windows default.
    pub mic_device: String,
    /// Percent.
    pub mic_volume: u32,
    /// The clip keeps the PC, Discord and the microphone apart too, to take one out later.
    pub tracks: bool,
    /// The encoder takes its time: a better picture for more work of the graphics card.
    pub careful: bool,
    /// Clips of a full screen program go to a folder with its name.
    pub per_game: bool,
    /// The most a copy for Discord weighs.
    pub discord_mb: u32,
    pub cursor: bool,
    pub shortcut: String,
    /// Saves a different length; empty is off.
    pub shortcut2: String,
    pub seconds2: u32,
    /// Starts and stops a recording; empty is off.
    pub record_shortcut: String,
    /// The most the clips folder holds, in GB, before the oldest clips go; 0 is no limit.
    pub limit_gb: u32,
    /// The screen to record, as Windows names it; empty is the main one.
    pub monitor: String,
    /// Empty: Videos\Talis Clips.
    pub folder: String,
    pub card: bool,
    pub sound: bool,
    /// Where the card shows: 0 top left, 1 top right, 2 bottom left, 3 bottom right.
    pub corner: u32,
}

impl Default for Config {
    fn default() -> Self {
        Config { seconds: 30, quality: MEDIUM, height: 0, fps: 30, audio: true, mic: false, mic_device: String::new(), mic_volume: 100, tracks: true, careful: false, per_game: true, discord_mb: 10, cursor: true, shortcut: "Ctrl+Alt+S".into(), shortcut2: String::new(), seconds2: 120, record_shortcut: "Ctrl+Alt+R".into(), limit_gb: 0, monitor: String::new(), folder: String::new(), card: true, sound: true, corner: 1 }
    }
}

impl Config {
    /// Anything missing or out of range keeps its default.
    pub fn parse(text: &str) -> Config {
        let table: toml::Table = toml::from_str(text).unwrap_or_default();
        let mut c = Config::default();
        let number = |key: &str, allowed: &[u32], to: &mut u32| {
            if let Some(n) = table.get(key).and_then(|v| v.as_integer()).and_then(|n| u32::try_from(n).ok()).filter(|n| allowed.contains(n)) {
                *to = n;
            }
        };
        number("seconds", &DURATIONS, &mut c.seconds);
        number("seconds2", &DURATIONS, &mut c.seconds2);
        number("limit_gb", &LIMITS, &mut c.limit_gb);
        number("quality", &[LOW, MEDIUM, HIGH], &mut c.quality);
        number("height", &[0, 1080, 720], &mut c.height);
        number("fps", &[30, 60], &mut c.fps);
        number("corner", &[0, 1, 2, 3], &mut c.corner);
        number("mic_volume", &[50, 100, 150, 200], &mut c.mic_volume);
        number("discord_mb", &[10, 50, 500], &mut c.discord_mb);
        for (key, to) in [("audio", &mut c.audio), ("mic", &mut c.mic), ("tracks", &mut c.tracks), ("careful", &mut c.careful), ("per_game", &mut c.per_game), ("cursor", &mut c.cursor), ("card", &mut c.card), ("sound", &mut c.sound)] {
            *to = table.get(key).and_then(|v| v.as_bool()).unwrap_or(*to);
        }
        if let Some(s) = table.get("shortcut").and_then(|v| v.as_str()).filter(|s| keys(s).is_some()) {
            c.shortcut = s.into();
        }
        // These two can be off.
        for (key, to) in [("shortcut2", &mut c.shortcut2), ("record_shortcut", &mut c.record_shortcut)] {
            if let Some(s) = table.get(key).and_then(|v| v.as_str()).filter(|s| s.is_empty() || keys(s).is_some()) {
                *to = s.into();
            }
        }
        for (key, to) in [("folder", &mut c.folder), ("mic_device", &mut c.mic_device), ("monitor", &mut c.monitor)] {
            if let Some(s) = table.get(key).and_then(|v| v.as_str()) {
                *to = s.into();
            }
        }
        c
    }

    pub fn text(&self) -> String {
        let mut t = toml::Table::new();
        for (key, n) in [("seconds", self.seconds), ("quality", self.quality), ("height", self.height), ("fps", self.fps), ("corner", self.corner), ("mic_volume", self.mic_volume), ("discord_mb", self.discord_mb), ("seconds2", self.seconds2), ("limit_gb", self.limit_gb)] {
            t.insert(key.into(), i64::from(n).into());
        }
        for (key, on) in [("audio", self.audio), ("mic", self.mic), ("tracks", self.tracks), ("careful", self.careful), ("per_game", self.per_game), ("cursor", self.cursor), ("card", self.card), ("sound", self.sound)] {
            t.insert(key.into(), on.into());
        }
        t.insert("shortcut".into(), self.shortcut.clone().into());
        t.insert("folder".into(), self.folder.clone().into());
        for (key, text) in [("mic_device", &self.mic_device), ("shortcut2", &self.shortcut2), ("record_shortcut", &self.record_shortcut), ("monitor", &self.monitor)] {
            t.insert(key.into(), text.clone().into());
        }
        t.to_string()
    }

    /// The recorded size for a screen of `width` x `height`: never bigger, always even.
    pub fn size(&self, width: u32, height: u32) -> (u32, u32) {
        // The short side is what is named, so that a tall screen is not squeezed.
        let short = width.min(height);
        if self.height == 0 || self.height >= short {
            return (width, height);
        }
        let scale = |side: u32| (u64::from(side) * u64::from(self.height) / u64::from(short)) as u32 & !1;
        (scale(width), scale(height))
    }

    /// Bits a second of video for a recording of that size.
    pub fn bitrate(&self, width: u32, height: u32) -> u32 {
        let full_hd30 = [6.0, 12.0, 20.0][self.quality.min(HIGH) as usize] * 1e6;
        let pixels = f64::from(width) * f64::from(height) / (1920.0 * 1080.0);
        let rate = if self.fps > 30 { 5.0 / 3.0 } else { 1.0 };
        (full_hd30 * pixels * rate) as u32
    }

    /// How many sounds are recorded at once, at most: the PC, Discord apart from it, the microphone.
    fn sources(&self) -> u32 {
        u32::from(self.audio) * (1 + u32::from(self.tracks)) + u32::from(self.mic)
    }

    /// Seconds that stay in memory: the longest a shortcut saves.
    pub fn keep(&self) -> u32 {
        if self.shortcut2.is_empty() { self.seconds } else { self.seconds.max(self.seconds2) }
    }

    /// The most a saved clip weighs, in MB.
    pub fn clip_mb(&self, width: u32, height: u32) -> f64 {
        // The mix, and at half its rate each source that is also kept apart.
        let apart = if self.tracks { f64::from(self.sources()) } else { 0.0 };
        let sound = if self.audio || self.mic { 24_000.0 + 12_000.0 * apart } else { 0.0 };
        (f64::from(self.bitrate(width, height)) / 8.0 + sound) * f64::from(self.seconds) / 1e6
    }

    /// The most memory recording takes, in MB. Sound waits compressed four to one.
    pub fn memory_mb(&self, width: u32, height: u32) -> f64 {
        let video = f64::from(self.bitrate(width, height)) / 8.0;
        // Each source waits apart until a clip is saved.
        let sound = 50_000.0 * f64::from(self.sources());
        BASE_MB + (video + sound) * f64::from(self.keep()) / 1e6
    }

    /// Changing these starts the buffer over.
    pub fn records_like(&self, other: &Config) -> bool {
        (self.quality, self.height, self.fps, self.careful, &self.monitor) == (other.quality, other.height, other.fps, other.careful, &other.monitor)
    }
}

/// "Ctrl+Shift+S" as modifiers and virtual key. A key that types needs a modifier.
pub fn keys(text: &str) -> Option<(u32, u32)> {
    let mut parts: Vec<&str> = text.split('+').collect();
    let key = parts.pop()?.to_ascii_uppercase();
    let mut modifiers = 0;
    for part in parts {
        modifiers |= match part.to_ascii_lowercase().as_str() {
            "ctrl" => MOD_CONTROL.0,
            "alt" => MOD_ALT.0,
            "shift" => MOD_SHIFT.0,
            "win" => MOD_WIN.0,
            _ => return None,
        };
    }
    let function = key.strip_prefix('F').and_then(|n| n.parse::<u32>().ok()).filter(|n| (1..=24).contains(n));
    let vk = match function {
        Some(n) => 0x6F + n,
        None => match key.as_bytes() {
            [c] if c.is_ascii_alphanumeric() && modifiers & !MOD_SHIFT.0 != 0 => u32::from(*c),
            _ => return None,
        },
    };
    Some((modifiers, vk))
}

fn file() -> Option<PathBuf> {
    std::env::var_os("APPDATA").map(|data| PathBuf::from(data).join("Talis Replay").join("replay.toml"))
}

fn read() -> Config {
    file().and_then(|f| std::fs::read_to_string(f).ok()).map_or_else(Config::default, |text| Config::parse(&text))
}

static CURRENT: LazyLock<RwLock<Config>> = LazyLock::new(|| RwLock::new(read()));

pub fn current() -> Config {
    CURRENT.read().unwrap_or_else(|e| e.into_inner()).clone()
}

/// Reads the file again (the settings window wrote it).
pub fn reload() {
    let new = read();
    *CURRENT.write().unwrap_or_else(|e| e.into_inner()) = new;
}

pub fn save(config: &Config) {
    let Some(file) = file() else { return };
    let done = file.parent().map_or(Ok(()), std::fs::create_dir_all).and_then(|()| std::fs::write(&file, config.text()));
    if done.is_err() {
        log::note("WARN", "the settings could not be saved");
    }
    *CURRENT.write().unwrap_or_else(|e| e.into_inner()) = config.clone();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn settings_survive_the_file_and_nonsense_keeps_defaults() {
        let c = Config { seconds: 120, height: 720, audio: false, mic: true, mic_device: "{0.0.1}.{a}".into(), mic_volume: 150, tracks: false, careful: true, per_game: false, discord_mb: 50, shortcut: "Ctrl+Shift+S".into(), folder: r"D:\clips".into(), shortcut2: "Ctrl+Alt+D".into(), seconds2: 300, record_shortcut: String::new(), limit_gb: 10, monitor: r"\\.\DISPLAY2".into(), ..Default::default() };
        assert_eq!(Config::parse(&c.text()), c);
        assert_eq!(Config::parse("seconds = 7\nfps = -1\nshortcut = \"S\"\nnope"), Config::default());
    }

    #[test]
    fn shortcuts_and_sizes() {
        assert_eq!(keys("Alt+F10"), Some((MOD_ALT.0, 0x79)));
        assert_eq!(keys("F9"), Some((0, 0x78)));
        assert_eq!(keys("Shift+A"), None);
        assert_eq!(keys("Ctrl+"), None);
        let c = Config { height: 720, ..Default::default() };
        assert_eq!(c.size(2560, 1080), (1706, 720));
        assert_eq!(c.size(1280, 720), (1280, 720));
        // 12 Mbps for 30 s, plus the sound.
        assert!((Config { tracks: false, ..Default::default() }.clip_mb(1920, 1080) - 45.72).abs() < 0.01);
    }
}
