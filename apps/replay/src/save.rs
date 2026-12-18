//! Writing what is in memory to an MP4: the video as it is, the sound compressed to AAC now.

use std::{
    io::{Read as _, Seek as _, SeekFrom, Write as _},
    path::{Path, PathBuf},
};

use windows::core::{HSTRING, Result};
use windows::Win32::{Media::MediaFoundation::*, System::SystemInformation::GetLocalTime};

use crate::audio::{self, Chunk, RATE, SECOND};
use crate::engine::Packet;

/// "Replay 2026-12-18 14.30.05", local time.
pub fn stamp(kind: &str) -> String {
    let t = unsafe { GetLocalTime() };
    format!("{kind} {}-{:02}-{:02} {:02}.{:02}.{:02}", t.wYear, t.wMonth, t.wDay, t.wHour, t.wMinute, t.wSecond)
}

/// A file that does not exist yet: saving twice in a second must not overwrite.
pub fn free_name(folder: &Path, name: &str) -> PathBuf {
    let mut path = folder.join(format!("{name}.mp4"));
    let mut n = 2;
    while path.exists() {
        path = folder.join(format!("{name} ({n}).mp4"));
        n += 1;
    }
    path
}

pub unsafe fn sample(bytes: &[u8], time: i64, duration: i64) -> Result<IMFSample> {
    unsafe {
        let buffer = MFCreateMemoryBuffer(bytes.len() as u32)?;
        let mut to = std::ptr::null_mut();
        buffer.Lock(&mut to, None, None)?;
        std::ptr::copy_nonoverlapping(bytes.as_ptr(), to, bytes.len());
        buffer.Unlock()?;
        buffer.SetCurrentLength(bytes.len() as u32)?;
        let sample = MFCreateSample()?;
        sample.AddBuffer(&buffer)?;
        sample.SetSampleTime(time)?;
        sample.SetSampleDuration(duration)?;
        Ok(sample)
    }
}

pub unsafe fn aac_stream(writer: &IMFSinkWriter, bytes_a_second: u32) -> Result<u32> {
    unsafe {
        let aac = MFCreateMediaType()?;
        aac.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Audio)?;
        aac.SetGUID(&MF_MT_SUBTYPE, &MFAudioFormat_AAC)?;
        aac.SetUINT32(&MF_MT_AUDIO_SAMPLES_PER_SECOND, RATE)?;
        aac.SetUINT32(&MF_MT_AUDIO_NUM_CHANNELS, 2)?;
        aac.SetUINT32(&MF_MT_AUDIO_BITS_PER_SAMPLE, 16)?;
        aac.SetUINT32(&MF_MT_AUDIO_AVG_BYTES_PER_SECOND, bytes_a_second)?;
        let sound = writer.AddStream(&aac)?;
        let raw = MFCreateMediaType()?;
        MFInitMediaTypeFromWaveFormatEx(&raw, &audio::pcm_format(), size_of_val(&audio::pcm_format()) as u32)?;
        writer.SetInputMediaType(sound, &raw, None)?;
        Ok(sound)
    }
}

/// One source of sound for a clip.
pub struct Sound {
    /// "pc", "voice" or "mic".
    pub name: &'static str,
    pub chunks: Vec<Chunk>,
    /// Percent.
    pub volume: u32,
}

/// What a file with its sources apart says at its end: a box players skip.
const MARK: &str = "talis-tracks:";

pub fn mark(path: &Path, names: &[&str]) -> std::io::Result<()> {
    let text = format!("{MARK}{};", names.join(","));
    let mut box_ = (text.len() as u32 + 8).to_be_bytes().to_vec();
    box_.extend_from_slice(b"free");
    box_.extend_from_slice(text.as_bytes());
    std::fs::OpenOptions::new().append(true).open(path)?.write_all(&box_)
}

/// The sources kept apart after the mix, in the order of their tracks; empty for any other file.
pub fn sources(path: &Path) -> Vec<String> {
    let mut tail = Vec::new();
    let read = std::fs::File::open(path).and_then(|mut f| {
        let length = f.metadata()?.len();
        f.seek(SeekFrom::Start(length.saturating_sub(64)))?;
        f.read_to_end(&mut tail)
    });
    let text = String::from_utf8_lossy(&tail);
    let names = read.ok().and_then(|_| text.rsplit_once(MARK)?.1.strip_suffix(';').map(str::to_owned));
    names.map_or_else(Vec::new, |n| n.split(',').map(str::to_owned).collect())
}

/// An MP4 being written: the video as it comes, the sound compressed to AAC.
pub struct Writer {
    writer: IMFSinkWriter,
    path: PathBuf,
    picture: u32,
    /// The track of the mix, and then one for each source kept apart.
    tracks: Vec<u32>,
    /// What each source kept apart is called.
    apart: Vec<&'static str>,
}

impl Writer {
    /// `names` are the sources there will be, in the order [`Writer::sound`] gets them.
    pub fn new(path: &Path, format: &IMFMediaType, names: &[&'static str]) -> Result<Writer> {
        unsafe {
            let mut options = None;
            MFCreateAttributes(&mut options, 1)?;
            if let Some(options) = &options {
                options.SetUINT32(&MF_SINK_WRITER_DISABLE_THROTTLING, 1)?;
            }
            let writer = MFCreateSinkWriterFromURL(&HSTRING::from(path), None, options.as_ref())?;
            let picture = writer.AddStream(format)?;
            writer.SetInputMediaType(picture, format, None)?;

            // The mix is the first track, the one players play. With more than one source, each follows at 96 kbps.
            // No sound chosen: no track at all.
            let apart = if names.len() > 1 && crate::config::current().tracks { names.to_vec() } else { Vec::new() };
            let mut tracks = Vec::new();
            if !names.is_empty() {
                tracks.push(aac_stream(&writer, 24_000)?); // 192 kbps
            }
            for _ in &apart {
                tracks.push(aac_stream(&writer, 12_000)?);
            }
            writer.BeginWriting()?;
            Ok(Writer { writer, path: path.to_path_buf(), picture, tracks, apart })
        }
    }

    /// One compressed picture, `at` this long after the start and showing until `duration` later.
    pub fn video(&self, packet: &Packet, at: i64, duration: i64) -> Result<()> {
        unsafe {
            let s = sample(&packet.data, at, duration.max(1))?;
            s.SetUINT32(&MFSampleExtension_CleanPoint, packet.key as u32)?;
            self.writer.WriteSample(self.picture, &s)
        }
    }

    /// The sound of [`from`, `to`) on the clock, in a file that starts at `start`.
    pub fn sound(&self, sounds: &[Sound], start: i64, from: i64, to: i64) -> Result<()> {
        for (i, &track) in self.tracks.iter().enumerate() {
            let of = if i == 0 { sounds } else { std::slice::from_ref(&sounds[i - 1]) };
            let parts: Vec<_> = of.iter().map(|s| (s.chunks.as_slice(), s.volume)).collect();
            let pcm = audio::mix(&parts, from, to - from);
            for (n, part) in pcm.chunks(RATE as usize / 5).enumerate() {
                // 0.1 s of stereo
                unsafe {
                    let bytes = std::slice::from_raw_parts(part.as_ptr() as *const u8, size_of_val(part));
                    let s = sample(bytes, from - start + n as i64 * SECOND / 10, part.len() as i64 / 2 * SECOND / RATE as i64)?;
                    self.writer.WriteSample(track, &s)?;
                }
            }
        }
        Ok(())
    }

    pub fn finish(self) -> Result<()> {
        unsafe { self.writer.Finalize()? };
        let Writer { writer, path, apart, .. } = self;
        drop(writer);
        // Without the note the file still plays; only choosing its sounds is lost.
        if !apart.is_empty() && mark(&path, &apart).is_err() {
            talis_shared::log::note("WARN", "the sources of a clip could not be noted");
        }
        Ok(())
    }
}

/// `video` starts with a keyframe and its last picture stays until `end`. On failure no half written file is left.
pub fn write(path: &Path, format: &IMFMediaType, video: &[Packet], end: i64, sounds: &[Sound]) -> Result<()> {
    let done = (|| {
        let Some(first) = video.first() else {
            return Err(windows::Win32::Foundation::E_FAIL.into());
        };
        let names: Vec<_> = sounds.iter().map(|s| s.name).collect();
        let writer = Writer::new(path, format, &names)?;
        for (i, p) in video.iter().enumerate() {
            // Frames are only sent on change: each one lasts until the next.
            let until = video.get(i + 1).map_or(end, |next| next.time);
            writer.video(p, p.time - first.time, until - p.time)?;
        }
        writer.sound(sounds, first.time, first.time, end)?;
        writer.finish()
    })();
    if done.is_err() {
        let _ = std::fs::remove_file(path);
    }
    done
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_sources_are_read_back_from_the_end_of_the_file() {
        let file = std::env::temp_dir().join(format!("talis-replay-mark-{}", std::process::id()));
        std::fs::write(&file, vec![0; 100]).unwrap();
        assert!(sources(&file).is_empty());
        mark(&file, &["pc", "voice", "mic"]).unwrap();
        assert_eq!(sources(&file), ["pc", "voice", "mic"]);
        let _ = std::fs::remove_file(file);
    }

    #[test]
    fn a_taken_name_gets_a_number() {
        let folder = std::env::temp_dir().join(format!("talis-replay-{}", std::process::id()));
        std::fs::create_dir_all(&folder).unwrap();
        std::fs::write(folder.join("a.mp4"), "").unwrap();
        assert_eq!(free_name(&folder, "a"), folder.join("a (2).mp4"));
        let _ = std::fs::remove_dir_all(folder);
    }
}
