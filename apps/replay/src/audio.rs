//! What the default output plays (WASAPI loopback) and what the microphone hears, kept as PCM until a clip is saved.

use std::{
    collections::VecDeque,
    sync::{Arc, Mutex, mpsc},
    time::Duration,
};

use talis_shared::log;

use crate::config::{self, Config};
use windows::core::{HRESULT, HSTRING, Interface, Ref, Result, implement};
use windows::Win32::{
    Media::Audio::*,
    Devices::FunctionDiscovery::PKEY_Device_FriendlyName,
    Foundation::E_FAIL,
    System::{Com::*, Com::StructuredStorage::PROPVARIANT, Diagnostics::ToolHelp::*, Performance::*, Variant::VT_BLOB},
};

pub const RATE: u32 = 48_000;
/// Media Foundation and WASAPI count in 100 ns.
pub const SECOND: i64 = 10_000_000;

#[derive(Clone)]
pub struct Chunk {
    /// When its first sample played, on the same clock as the video.
    pub time: i64,
    pub pcm: Arc<[i16]>, // stereo
}

pub type Heard = Arc<Mutex<VecDeque<Chunk>>>;

pub fn now() -> i64 {
    let (mut ticks, mut per_second) = (0, 0);
    unsafe {
        let _ = QueryPerformanceCounter(&mut ticks);
        let _ = QueryPerformanceFrequency(&mut per_second);
    }
    (ticks as i128 * SECOND as i128 / per_second.max(1) as i128) as i64
}

/// One continuous stereo track for [from, from + len): silence where nothing played.
/// Chunks within 20 ms of the previous one are joined to it, so timestamp jitter does not click.
pub fn track(chunks: &[Chunk], from: i64, len: i64) -> Vec<i16> {
    let total = len * RATE as i64 / SECOND;
    let mut out = vec![0i16; total as usize * 2];
    let mut next = i64::MIN / 2;
    for c in chunks {
        let mut at = (c.time - from) * RATE as i64 / SECOND;
        if (at - next).abs() < RATE as i64 / 50 {
            at = next;
        }
        let frames = c.pcm.len() as i64 / 2;
        next = at + frames;
        let (begin, end) = (at.max(0), (at + frames).min(total));
        if begin < end {
            out[begin as usize * 2..end as usize * 2]
                .copy_from_slice(&c.pcm[(begin - at) as usize * 2..(end - at) as usize * 2]);
        }
    }
    out
}

/// The sources on one track, each at its percent of volume.
pub fn mix(sources: &[(&[Chunk], u32)], from: i64, len: i64) -> Vec<i16> {
    let mut out = track(&[], from, len);
    for (chunks, percent) in sources {
        for (to, sample) in out.iter_mut().zip(track(chunks, from, len)) {
            let louder = i32::from(sample) * *percent as i32 / 100;
            *to = (i32::from(*to) + louder).clamp(i16::MIN.into(), i16::MAX.into()) as i16;
        }
    }
    out
}

pub fn pcm_format() -> WAVEFORMATEX {
    WAVEFORMATEX {
        wFormatTag: 1, // PCM
        nChannels: 2,
        nSamplesPerSec: RATE,
        nAvgBytesPerSec: RATE * 4,
        nBlockAlign: 4,
        wBitsPerSample: 16,
        cbSize: 0,
    }
}

unsafe fn id(device: &IMMDevice) -> Result<String> {
    unsafe {
        let raw = device.GetId()?;
        let id = raw.to_string().unwrap_or_default();
        CoTaskMemFree(Some(raw.0 as *const _));
        Ok(id)
    }
}

/// The microphones that can be chosen, as (id, name). The thread must have COM.
pub fn microphones() -> Vec<(String, String)> {
    unsafe fn list() -> Result<Vec<(String, String)>> {
        unsafe {
            let devices: IMMDeviceEnumerator = CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL)?;
            let found = devices.EnumAudioEndpoints(eCapture, DEVICE_STATE_ACTIVE)?;
            let mut list = Vec::new();
            for i in 0..found.GetCount()? {
                let device = found.Item(i)?;
                let name = device.OpenPropertyStore(STGM_READ)?.GetValue(&PKEY_Device_FriendlyName)?;
                list.push((id(&device)?, name.to_string()));
            }
            Ok(list)
        }
    }
    unsafe { list().unwrap_or_default() }
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Source {
    /// What the PC plays; with separate tracks, everything but Discord.
    Pc,
    /// What Discord plays, when tracks are kept apart.
    Voice,
    Mic,
}

/// Where a source is recorded from right now.
#[derive(Clone, PartialEq, Debug)]
enum Target {
    Output,
    Mic(String),
    /// One program and what it started, or (false) everything else.
    Program(u32, bool),
}

fn target(config: &Config, source: Source, discord: Option<u32>) -> Option<Target> {
    let apart = discord.filter(|_| config.tracks);
    match source {
        Source::Pc => config.audio.then(|| apart.map_or(Target::Output, |id| Target::Program(id, false))),
        Source::Voice => apart.filter(|_| config.audio).map(|id| Target::Program(id, true)),
        Source::Mic => config.mic.then(|| Target::Mic(config.mic_device.clone())),
    }
}

/// The process that started all of Discord's, when it is running.
pub fn discord() -> Option<u32> {
    // The variable is for testing with another program in Discord's place.
    let wanted = std::env::var("TALIS_VOICE_APP").unwrap_or_else(|_| "Discord".into()) + ".exe";
    unsafe {
        let snapshot = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0).ok()?;
        let mut entry = PROCESSENTRY32W { dwSize: size_of::<PROCESSENTRY32W>() as u32, ..Default::default() };
        let mut found = Vec::new();
        let mut more = Process32FirstW(snapshot, &mut entry).is_ok();
        while more {
            let length = entry.szExeFile.iter().position(|&c| c == 0).unwrap_or(0);
            if String::from_utf16_lossy(&entry.szExeFile[..length]).eq_ignore_ascii_case(&wanted) {
                found.push((entry.th32ProcessID, entry.th32ParentProcessID));
            }
            more = Process32NextW(snapshot, &mut entry).is_ok();
        }
        let _ = windows::Win32::Foundation::CloseHandle(snapshot);
        found.iter().find(|(_, parent)| !found.iter().any(|(id, _)| id == parent)).map(|(id, _)| *id)
    }
}

#[implement(IActivateAudioInterfaceCompletionHandler)]
struct Activated(mpsc::Sender<()>);

impl IActivateAudioInterfaceCompletionHandler_Impl for Activated_Impl {
    fn ActivateCompleted(&self, _: Ref<IActivateAudioInterfaceAsyncOperation>) -> Result<()> {
        let _ = self.0.send(());
        Ok(())
    }
}

/// A loopback of one program's sound, or of all but it (Windows 10 2004 and later).
unsafe fn program(id: u32, only: bool) -> Result<IAudioClient> {
    unsafe {
        let mut params = AUDIOCLIENT_ACTIVATION_PARAMS {
            ActivationType: AUDIOCLIENT_ACTIVATION_TYPE_PROCESS_LOOPBACK,
            Anonymous: AUDIOCLIENT_ACTIVATION_PARAMS_0 {
                ProcessLoopbackParams: AUDIOCLIENT_PROCESS_LOOPBACK_PARAMS {
                    TargetProcessId: id,
                    ProcessLoopbackMode: if only { PROCESS_LOOPBACK_MODE_INCLUDE_TARGET_PROCESS_TREE } else { PROCESS_LOOPBACK_MODE_EXCLUDE_TARGET_PROCESS_TREE },
                },
            },
        };
        // Points at `params`: it must not be cleared as if it owned that memory.
        let mut value = std::mem::ManuallyDrop::new(PROPVARIANT::default());
        let inner = &mut *value.Anonymous.Anonymous;
        inner.vt = VT_BLOB;
        inner.Anonymous.blob = BLOB { cbSize: size_of_val(&params) as u32, pBlobData: &mut params as *mut _ as *mut u8 };
        let (sender, done) = mpsc::channel();
        let handler: IActivateAudioInterfaceCompletionHandler = Activated(sender).into();
        let operation = ActivateAudioInterfaceAsync(VIRTUAL_AUDIO_DEVICE_PROCESS_LOOPBACK, &IAudioClient::IID, Some(&*value), &handler)?;
        done.recv_timeout(Duration::from_secs(5)).map_err(|_| windows::core::Error::from(E_FAIL))?;
        let (mut result, mut found) = (HRESULT(0), None);
        operation.GetActivateResult(&mut result, &mut found)?;
        result.ok()?;
        found.ok_or(E_FAIL)?.cast()
    }
}

/// The chosen microphone, or the default one when none was chosen or the chosen one is not there.
unsafe fn device(devices: &IMMDeviceEnumerator, target: &Target) -> Result<IMMDevice> {
    unsafe {
        let Target::Mic(chosen) = target else { return devices.GetDefaultAudioEndpoint(eRender, eConsole) };
        if !chosen.is_empty()
            && let Ok(found) = devices.GetDevice(&HSTRING::from(chosen.as_str()))
            && found.GetState()? == DEVICE_STATE_ACTIVE
        {
            return Ok(found);
        }
        devices.GetDefaultAudioEndpoint(eCapture, eConsole)
    }
}

/// Records one source until it should be recorded from somewhere else.
unsafe fn record(devices: &IMMDeviceEnumerator, heard: &Heard, source: Source, from: &Target) -> Result<()> {
    unsafe {
        let (client, ours) = match from {
            Target::Program(pid, only) => (program(*pid, *only)?, None),
            _ => {
                let device = device(devices, from)?;
                (device.Activate::<IAudioClient>(CLSCTX_ALL, None)?, Some(id(&device)?))
            }
        };
        let loopback = if matches!(from, Target::Mic(_)) { 0 } else { AUDCLNT_STREAMFLAGS_LOOPBACK };
        client.Initialize(
            AUDCLNT_SHAREMODE_SHARED,
            loopback | AUDCLNT_STREAMFLAGS_AUTOCONVERTPCM | AUDCLNT_STREAMFLAGS_SRC_DEFAULT_QUALITY,
            SECOND,
            0,
            &pcm_format(),
            None,
        )?;
        let capture: IAudioCaptureClient = client.GetService()?;
        client.Start()?;
        let mut checked = now();
        loop {
            std::thread::sleep(Duration::from_millis(10));
            while capture.GetNextPacketSize()? > 0 {
                let (mut data, mut frames, mut flags, mut time) = (std::ptr::null_mut(), 0, 0, 0u64);
                capture.GetBuffer(&mut data, &mut frames, &mut flags, None, Some(&mut time))?;
                // Silence is not stored: the saved track is silent wherever nothing was kept.
                let pcm: Option<Arc<[i16]>> = (flags & AUDCLNT_BUFFERFLAGS_SILENT.0 as u32 == 0)
                    .then(|| std::slice::from_raw_parts(data as *const i16, frames as usize * 2).into())
                    .filter(|pcm: &Arc<[i16]>| pcm.iter().any(|&s| s != 0));
                capture.ReleaseBuffer(frames)?;
                let Some(pcm) = pcm else { continue };
                // Some loopbacks of one program give no time: the moment it arrived, then.
                let time = if time == 0 { now() - pcm.len() as i64 / 2 * SECOND / i64::from(RATE) } else { time as i64 };
                let mut ring = heard.lock().unwrap_or_else(|e| e.into_inner());
                ring.push_back(Chunk { time, pcm });
                let keep = i64::from(config::current().keep() + 5) * SECOND;
                while ring.front().is_some_and(|c| c.time < time - keep) {
                    ring.pop_front();
                }
            }
            if now() - checked > SECOND {
                checked = now();
                if target(&config::current(), source, discord()).as_ref() != Some(from) {
                    return Ok(());
                }
                if let Some(ours) = &ours
                    && id(&device(devices, from)?)? != *ours
                {
                    return Ok(());
                }
            }
        }
    }
}

/// Keeps recording one source for as long as the program runs, moving with devices and with Discord.
pub fn listen(heard: Heard, source: Source) {
    unsafe {
        let devices: Result<IMMDeviceEnumerator> =
            CoInitializeEx(None, COINIT_MULTITHREADED).ok().and_then(|()| CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL));
        let Ok(devices) = devices else {
            log::note("ERROR", "audio is not available");
            return;
        };
        let mut last = 0;
        loop {
            let config = config::current();
            let Some(from) = target(&config, source, discord()) else {
                // Turned off: forget what it had. Discord closing keeps what was said.
                if !config.audio && source != Source::Mic || !config.mic && source == Source::Mic || !config.tracks && source == Source::Voice {
                    heard.lock().unwrap_or_else(|e| e.into_inner()).clear();
                }
                std::thread::sleep(Duration::from_secs(1));
                continue;
            };
            if let Err(e) = record(&devices, &heard, source, &from) {
                // With no device this repeats every second: log it once.
                if e.code().0 != last {
                    last = e.code().0;
                    log::note("WARN", &format!("{source:?} capture stopped: {last:#010x}"));
                }
                std::thread::sleep(Duration::from_secs(1));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mixing_adds_louder_and_never_wraps() {
        let chunk = |v| [Chunk { time: 0, pcm: vec![v; 480 * 2].into() }];
        let ms10 = SECOND / 100;
        assert_eq!(mix(&[(&chunk(100), 100), (&chunk(100), 150)], 0, ms10)[0], 250);
        assert_eq!(mix(&[(&chunk(30_000), 100), (&chunk(30_000), 200)], 0, ms10)[0], i16::MAX);
    }

    #[test]
    fn discord_is_apart_only_with_tracks() {
        let c = Config { tracks: true, mic: false, ..Default::default() };
        assert_eq!(target(&c, Source::Pc, Some(7)), Some(Target::Program(7, false)));
        assert_eq!(target(&c, Source::Voice, Some(7)), Some(Target::Program(7, true)));
        assert_eq!(target(&c, Source::Pc, None), Some(Target::Output));
        assert_eq!(target(&c, Source::Voice, None), None);
        let together = Config { tracks: false, ..c };
        assert_eq!(target(&together, Source::Pc, Some(7)), Some(Target::Output));
        assert_eq!(target(&together, Source::Mic, Some(7)), None);
    }

    /// Plays a sound from another program and records it both ways. Needs speakers; it is audible.
    #[test]
    #[ignore = "plays a sound and needs an output device"]
    fn one_program_can_be_recorded_alone_and_left_out() {
        let mut player = std::process::Command::new("powershell")
            .args(["-NoProfile", "-Command", r"$p = New-Object Media.SoundPlayer 'C:\Windows\Media\Alarm01.wav'; $p.PlayLooping(); Start-Sleep 8"])
            .spawn()
            .unwrap();
        std::thread::sleep(Duration::from_secs(2));
        let loud = |only: bool| unsafe {
            let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
            let client = program(player.id(), only).unwrap();
            client.Initialize(AUDCLNT_SHAREMODE_SHARED, AUDCLNT_STREAMFLAGS_LOOPBACK | AUDCLNT_STREAMFLAGS_AUTOCONVERTPCM, SECOND, 0, &pcm_format(), None).unwrap();
            let capture: IAudioCaptureClient = client.GetService().unwrap();
            client.Start().unwrap();
            let (mut peak, mut timed, started) = (0u16, 0, now());
            while now() - started < 2 * SECOND {
                std::thread::sleep(Duration::from_millis(10));
                while capture.GetNextPacketSize().unwrap() > 0 {
                    let (mut data, mut frames, mut flags, mut time) = (std::ptr::null_mut(), 0, 0, 0u64);
                    capture.GetBuffer(&mut data, &mut frames, &mut flags, None, Some(&mut time)).unwrap();
                    if flags & AUDCLNT_BUFFERFLAGS_SILENT.0 as u32 == 0 {
                        let pcm = std::slice::from_raw_parts(data as *const i16, frames as usize * 2);
                        peak = pcm.iter().map(|s| s.unsigned_abs()).max().unwrap_or(0).max(peak);
                        // Close to the clock the video uses.
                        timed += i32::from(time != 0 && (now() - time as i64).abs() < SECOND);
                    }
                    capture.ReleaseBuffer(frames).unwrap();
                }
            }
            (peak, timed)
        };
        let alone = loud(true);
        let others = loud(false);
        let _ = player.kill();
        println!("alone {alone:?}, everything else {others:?}");
        assert!(alone.0 > 500, "the program's sound was not heard");
        assert!(others.0 < alone.0 / 4, "it was not left out (or something else is playing)");
    }

    #[test]
    fn track_fills_silence_and_absorbs_jitter() {
        let ms = SECOND / 1000;
        let chunk = |time| Chunk { time, pcm: vec![1; 480 * 2].into() }; // 10 ms
        let out = track(&[chunk(0), chunk(11 * ms), chunk(100 * ms)], 0, 200 * ms);
        assert_eq!(out.len(), 9600 * 2);
        assert!(out[..960 * 2].iter().all(|&s| s == 1)); // joined despite 1 ms of jitter
        assert!(out[960 * 2..4800 * 2].iter().all(|&s| s == 0));
        assert_eq!(out[4800 * 2], 1);
    }
}
