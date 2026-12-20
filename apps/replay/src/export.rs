//! A copy of a clip small enough to drop into a chat, left on the clipboard.

use std::path::{Path, PathBuf};

use windows::core::{GUID, HSTRING, Result};
use windows::Win32::{
    Foundation::{E_FAIL, HANDLE, HWND},
    Media::MediaFoundation::*,
    System::{Com::*, Com::StructuredStorage::PROPVARIANT, DataExchange::*, Memory::*, Ole::CF_HDROP},
    UI::Shell::DROPFILES,
};

use crate::audio::{self, Chunk, RATE, SECOND};
use crate::engine::video_type;
use crate::save;

/// Writes to `to` a copy of `clip` with each source at its percent of volume in `levels` (one for each of
/// [`save::sources`], 0 leaves it out). The picture is copied as it is.
pub fn remix(clip: &Path, levels: &[u32], to: &Path) -> Result<()> {
    unsafe {
        let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
        MFStartup(MF_VERSION, MFSTARTUP_FULL)?;
        if let Err(e) = copy_with(clip, to, levels) {
            let _ = std::fs::remove_file(to);
            return Err(e);
        }
    }
    Ok(())
}

unsafe fn copy_with(from: &Path, to: &Path, levels: &[u32]) -> Result<()> {
    unsafe {
        let reader = MFCreateSourceReaderFromURL(&HSTRING::from(from), None)?;
        let (video, sounds) = streams(&reader)?;
        let picture = reader.GetNativeMediaType(video, 0)?;
        reader.SetStreamSelection(video, true)?;
        // The first sound is the mix of them all: the sources follow it.
        if sounds.len() != levels.len() + 1 {
            return Err(E_FAIL.into());
        }

        // Each kept source, decoded whole: a few minutes of sound fit easily.
        let mut kept = Vec::new();
        for (&stream, &level) in sounds[1..].iter().zip(levels).filter(|(_, level)| **level > 0) {
            let pcm = MFCreateMediaType()?;
            pcm.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Audio)?;
            pcm.SetGUID(&MF_MT_SUBTYPE, &MFAudioFormat_PCM)?;
            pcm.SetUINT32(&MF_MT_AUDIO_BITS_PER_SAMPLE, 16)?;
            pcm.SetUINT32(&MF_MT_AUDIO_SAMPLES_PER_SECOND, RATE)?;
            pcm.SetUINT32(&MF_MT_AUDIO_NUM_CHANNELS, 2)?;
            reader.SetStreamSelection(stream, true)?;
            reader.SetCurrentMediaType(stream, None, &pcm)?;
            // The reader is one for the whole file: the track before left it at the end.
            reader.SetCurrentPosition(&GUID::zeroed(), &PROPVARIANT::from(0i64))?;
            let mut chunks = Vec::new();
            loop {
                let (mut flags, mut time, mut sample) = (0, 0, None);
                reader.ReadSample(stream, 0, None, Some(&mut flags), Some(&mut time), Some(&mut sample))?;
                if let Some(sample) = sample {
                    let buffer = sample.ConvertToContiguousBuffer()?;
                    let (mut data, mut length) = (std::ptr::null_mut(), 0);
                    buffer.Lock(&mut data, None, Some(&mut length))?;
                    chunks.push(Chunk::raw(time, std::slice::from_raw_parts(data as *const i16, length as usize / 2)));
                    buffer.Unlock()?;
                }
                if flags & MF_SOURCE_READERF_ENDOFSTREAM.0 as u32 != 0 {
                    break;
                }
            }
            reader.SetStreamSelection(stream, false)?;
            // Every track covers the whole clip, silent or not: nothing read is a failure, not a quiet copy.
            if chunks.is_empty() {
                return Err(E_FAIL.into());
            }
            kept.push((chunks, level));
        }

        // All the picture goes in before the sound: a writer that waits for the two to keep pace would never go on.
        let mut options = None;
        MFCreateAttributes(&mut options, 1)?;
        let options = options.ok_or(E_FAIL)?;
        options.SetUINT32(&MF_SINK_WRITER_DISABLE_THROTTLING, 1)?;
        let writer = MFCreateSinkWriterFromURL(&HSTRING::from(to), None, &options)?;
        let out = writer.AddStream(&picture)?;
        writer.SetInputMediaType(out, &picture, None)?;
        let sound = if kept.is_empty() { None } else { Some(save::aac_stream(&writer, 24_000)?) };
        writer.BeginWriting()?;
        let mut end = 0;
        reader.SetCurrentPosition(&GUID::zeroed(), &PROPVARIANT::from(0i64))?;
        loop {
            let (mut flags, mut time, mut sample) = (0, 0, None);
            reader.ReadSample(video, 0, None, Some(&mut flags), Some(&mut time), Some(&mut sample))?;
            if let Some(sample) = sample {
                end = time + sample.GetSampleDuration().unwrap_or(0);
                writer.WriteSample(out, &sample)?;
            }
            if flags & MF_SOURCE_READERF_ENDOFSTREAM.0 as u32 != 0 {
                break;
            }
        }
        if let Some(sound) = sound {
            let parts: Vec<_> = kept.iter().map(|(chunks, level)| (chunks.as_slice(), *level)).collect();
            let pcm = audio::mix(&parts, 0, end);
            for (i, part) in pcm.chunks(RATE as usize / 5).enumerate() {
                let bytes = std::slice::from_raw_parts(part.as_ptr() as *const u8, size_of_val(part));
                let sample = save::sample(bytes, i as i64 * SECOND / 10, part.len() as i64 / 2 * SECOND / i64::from(RATE))?;
                writer.WriteSample(sound, &sample)?;
            }
        }
        writer.Finalize()
    }
}

/// The mix is written at twice the rate of the sources. Windows lists the tracks of an MP4 backwards,
/// so the order is told by that and not taken from the list.
fn mix_first(sounds: &mut [(u32, u32)]) {
    if sounds.last().map(|s| s.1) > sounds.first().map(|s| s.1) {
        sounds.reverse();
    }
}

/// The picture of a clip and its sounds, as stream numbers: the mix, then each source in the order they
/// were written. Leaves every stream unselected.
unsafe fn streams(reader: &IMFSourceReader) -> Result<(u32, Vec<u32>)> {
    unsafe {
        let (mut video, mut sounds) = (None, Vec::new());
        let mut stream = 0;
        while let Ok(kind) = reader.GetNativeMediaType(stream, 0) {
            if kind.GetGUID(&MF_MT_MAJOR_TYPE)? == MFMediaType_Video {
                video = Some(stream);
            } else {
                sounds.push((stream, kind.GetUINT32(&MF_MT_AUDIO_AVG_BYTES_PER_SECOND).unwrap_or(0)));
            }
            stream += 1;
        }
        mix_first(&mut sounds);
        reader.SetStreamSelection(MF_SOURCE_READER_ALL_STREAMS.0 as u32, false)?;
        Ok((video.ok_or(E_FAIL)?, sounds.into_iter().map(|s| s.0).collect()))
    }
}

/// Width of the pictures shown while cutting.
pub const PREVIEW: u32 = 560;

/// The picture at `at` seconds: width, height and BGRA pixels.
pub fn frame(clip: &Path, at: f64) -> Option<(u32, u32, Vec<u8>)> {
    unsafe fn read(clip: &Path, at: i64) -> Result<(u32, u32, Vec<u8>)> {
        unsafe {
            let mut attributes = None;
            MFCreateAttributes(&mut attributes, 1)?;
            let attributes = attributes.ok_or(E_FAIL)?;
            attributes.SetUINT32(&MF_SOURCE_READER_ENABLE_ADVANCED_VIDEO_PROCESSING, 1)?;
            let reader = MFCreateSourceReaderFromURL(&HSTRING::from(clip), &attributes)?;
            let (video, _) = streams(&reader)?;
            reader.SetStreamSelection(video, true)?;
            let size = reader.GetNativeMediaType(video, 0)?.GetUINT64(&MF_MT_FRAME_SIZE)?;
            let height = ((u64::from(PREVIEW) * (size & 0xffff_ffff)) / (size >> 32).max(1)) as u32 & !1;
            let rgb = video_type(MFVideoFormat_RGB32, PREVIEW, height, 30)?;
            rgb.SetUINT32(&MF_MT_DEFAULT_STRIDE, PREVIEW * 4)?;
            reader.SetCurrentMediaType(video, None, &rgb)?;
            reader.SetCurrentPosition(&GUID::zeroed(), &PROPVARIANT::from(at))?;
            // It lands on the whole picture before: the ones up to the moment are decoded in turn.
            let mut last = None;
            loop {
                let (mut flags, mut time, mut sample) = (0, 0, None);
                reader.ReadSample(video, 0, None, Some(&mut flags), Some(&mut time), Some(&mut sample))?;
                if let Some(sample) = sample {
                    let done = time + sample.GetSampleDuration().unwrap_or(0) > at;
                    last = Some(sample);
                    if done {
                        break;
                    }
                }
                if flags & MF_SOURCE_READERF_ENDOFSTREAM.0 as u32 != 0 {
                    break;
                }
            }
            let buffer = last.ok_or(E_FAIL)?.ConvertToContiguousBuffer()?;
            let (mut data, mut length) = (std::ptr::null_mut(), 0);
            buffer.Lock(&mut data, None, Some(&mut length))?;
            let row = PREVIEW as usize * 4;
            let mut pixels = std::slice::from_raw_parts(data, length as usize).get(..row * height as usize).map(<[u8]>::to_vec).unwrap_or_default();
            buffer.Unlock()?;
            // The colors come in the range of video, 16 to 235; the fourth byte means nothing here.
            let full = |v: u8| (u32::from(v.saturating_sub(16)) * 255 / 219).min(255) as u8;
            pixels.chunks_exact_mut(4).for_each(|p| p.copy_from_slice(&[full(p[0]), full(p[1]), full(p[2]), 255]));
            Ok((PREVIEW, height, pixels))
        }
    }
    unsafe {
        let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
        MFStartup(MF_VERSION, MFSTARTUP_FULL).ok()?;
        read(clip, (at * SECOND as f64) as i64).ok()
    }
}

/// Writes to `out` the part between `from` and `to` seconds, nothing compressed again: it starts at the whole
/// picture at or before `from`.
pub fn trim(clip: &Path, from: f64, to: f64, out: &Path) -> Result<()> {
    let done = unsafe {
        let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
        MFStartup(MF_VERSION, MFSTARTUP_FULL)?;
        cut(clip, out, (from * SECOND as f64) as i64, (to * SECOND as f64) as i64)
    };
    if let Err(e) = done {
        let _ = std::fs::remove_file(out);
        return Err(e);
    }
    // The sources stay apart in the copy too.
    let apart = save::sources(clip);
    if !apart.is_empty() {
        let names: Vec<&str> = apart.iter().map(String::as_str).collect();
        let _ = save::mark(out, &names);
    }
    Ok(())
}

unsafe fn cut(from: &Path, to: &Path, start: i64, end: i64) -> Result<()> {
    unsafe {
        let reader = MFCreateSourceReaderFromURL(&HSTRING::from(from), None)?;
        let (video, sounds) = streams(&reader)?;
        let mut options = None;
        MFCreateAttributes(&mut options, 1)?;
        let options = options.ok_or(E_FAIL)?;
        options.SetUINT32(&MF_SINK_WRITER_DISABLE_THROTTLING, 1)?;
        let writer = MFCreateSinkWriterFromURL(&HSTRING::from(to), None, &options)?;
        // In the order they were in: the picture, the mix and each source.
        let mut tracks = Vec::new();
        for &stream in std::iter::once(&video).chain(&sounds) {
            let kind = reader.GetNativeMediaType(stream, 0)?;
            let track = writer.AddStream(&kind)?;
            writer.SetInputMediaType(track, &kind, None)?;
            reader.SetStreamSelection(stream, true)?;
            tracks.push((stream, track));
        }
        writer.BeginWriting()?;
        reader.SetCurrentPosition(&GUID::zeroed(), &PROPVARIANT::from(start))?;
        // The picture first: where it begins is where the file begins.
        let mut base = None;
        for (stream, track) in tracks {
            loop {
                let (mut flags, mut time, mut sample) = (0, 0, None);
                reader.ReadSample(stream, 0, None, Some(&mut flags), Some(&mut time), Some(&mut sample))?;
                if let Some(sample) = sample {
                    if time >= end {
                        break;
                    }
                    let first = *base.get_or_insert(time);
                    if time >= first {
                        sample.SetSampleTime(time - first)?;
                        sample.SetSampleDuration(sample.GetSampleDuration().unwrap_or(0).min(end - time))?;
                        writer.WriteSample(track, &sample)?;
                    }
                }
                if flags & MF_SOURCE_READERF_ENDOFSTREAM.0 as u32 != 0 {
                    break;
                }
            }
        }
        writer.Finalize()
    }
}

/// Video bits a second, height and frames a second that fit `seconds` into `bytes`.
pub fn plan(seconds: f64, bytes: u64) -> (u32, u32, u32) {
    // A tenth is left for the container and for an encoder that overshoots; the sound takes 96 kbps.
    let video = (bytes as f64 * 8.0 * 0.9 / seconds.max(1.0) - 96_000.0).max(150_000.0) as u32;
    let height = match video {
        7_000_000.. => 1080,
        1_800_000.. => 720,
        _ => 480,
    };
    (video, height, if video >= 5_000_000 { 60 } else { 30 })
}

/// The clip itself if it already fits; else "name (Discord).mp4" next to it.
pub fn fit(clip: &Path, limit_mb: u32) -> Result<PathBuf> {
    let limit = u64::from(limit_mb) * 1_000_000;
    let size = std::fs::metadata(clip).map_or(0, |m| m.len());
    if size <= limit {
        return Ok(clip.to_path_buf());
    }
    let folder = clip.parent().ok_or(E_FAIL)?;
    let name = format!("{} (Discord)", clip.file_stem().unwrap_or_default().to_string_lossy());
    let to = save::free_name(folder, &name);
    unsafe {
        let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
        MFStartup(MF_VERSION, MFSTARTUP_FULL)?;
        let mut aim = limit;
        // Encoders aim at a rate without promising it: once more, lower, if it came out too big.
        for _ in 0..3 {
            if let Err(e) = transcode(clip, &to, aim) {
                let _ = std::fs::remove_file(&to);
                return Err(e);
            }
            let got = std::fs::metadata(&to).map_or(0, |m| m.len());
            if got <= limit {
                return Ok(to);
            }
            aim = aim * limit / got * 9 / 10;
        }
        let _ = std::fs::remove_file(&to);
        Err(E_FAIL.into())
    }
}

unsafe fn transcode(from: &Path, to: &Path, bytes: u64) -> Result<()> {
    unsafe {
        let mut attributes = None;
        MFCreateAttributes(&mut attributes, 2)?;
        let attributes = attributes.ok_or(E_FAIL)?;
        // Scaling and color conversion inside the reader, on the hardware when there is any.
        attributes.SetUINT32(&MF_SOURCE_READER_ENABLE_ADVANCED_VIDEO_PROCESSING, 1)?;
        attributes.SetUINT32(&MF_READWRITE_ENABLE_HARDWARE_TRANSFORMS, 1)?;
        let reader = MFCreateSourceReaderFromURL(&HSTRING::from(from), &attributes)?;

        let (video_stream, sounds) = streams(&reader)?;
        reader.SetStreamSelection(video_stream, true)?;
        let native = reader.GetNativeMediaType(video_stream, 0)?;
        let size = native.GetUINT64(&MF_MT_FRAME_SIZE)?;
        let (width, height) = ((size >> 32) as u32, size as u32);
        let duration = reader.GetPresentationAttribute(MF_SOURCE_READER_MEDIASOURCE.0 as u32, &MF_PD_DURATION)?;
        let seconds = u64::try_from(&duration)? as f64 / SECOND as f64;
        let (bitrate, wanted, fps) = plan(seconds, bytes);
        let out_height = wanted.min(height) & !1;
        let out_width = (u64::from(width) * u64::from(out_height) / u64::from(height.max(1))) as u32 & !1;

        let picture = video_type(MFVideoFormat_NV12, out_width, out_height, fps)?;
        reader.SetCurrentMediaType(video_stream, None, &picture)?;
        let pcm = MFCreateMediaType()?;
        pcm.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Audio)?;
        pcm.SetGUID(&MF_MT_SUBTYPE, &MFAudioFormat_PCM)?;
        pcm.SetUINT32(&MF_MT_AUDIO_BITS_PER_SAMPLE, 16)?;
        pcm.SetUINT32(&MF_MT_AUDIO_SAMPLES_PER_SECOND, RATE)?;
        pcm.SetUINT32(&MF_MT_AUDIO_NUM_CHANNELS, 2)?;
        // A clip without sound has no such stream.
        let audio_stream = sounds.first().copied().unwrap_or(0);
        let has_sound = !sounds.is_empty();
        if has_sound {
            reader.SetStreamSelection(audio_stream, true)?;
            reader.SetCurrentMediaType(audio_stream, None, &pcm)?;
        }

        let mut options = None;
        MFCreateAttributes(&mut options, 1)?;
        let options = options.ok_or(E_FAIL)?;
        options.SetUINT32(&MF_READWRITE_ENABLE_HARDWARE_TRANSFORMS, 1)?;
        let writer = MFCreateSinkWriterFromURL(&HSTRING::from(to), None, &options)?;
        let out = video_type(MFVideoFormat_H264, out_width, out_height, fps)?;
        out.SetUINT32(&MF_MT_AVG_BITRATE, bitrate)?;
        out.SetUINT32(&MF_MT_MPEG2_PROFILE, eAVEncH264VProfile_High.0 as u32)?;
        let video = writer.AddStream(&out)?;
        writer.SetInputMediaType(video, &reader.GetCurrentMediaType(video_stream)?, None)?;
        let sound = if has_sound { Some(save::aac_stream(&writer, 12_000)?) } else { None };
        writer.BeginWriting()?;

        // The video and, apart, the sound: whichever is behind goes next, so neither piles up.
        let (mut video_done, mut sound_done) = (false, sound.is_none());
        let (mut video_at, mut sound_at, mut due) = (0i64, 0i64, 0i64);
        while !video_done || !sound_done {
            let take_video = !video_done && (sound_done || video_at <= sound_at);
            let (mut flags, mut time, mut sample) = (0, 0, None);
            reader.ReadSample(if take_video { video_stream } else { audio_stream }, 0, None, Some(&mut flags), Some(&mut time), Some(&mut sample))?;
            let ended = flags & MF_SOURCE_READERF_ENDOFSTREAM.0 as u32 != 0;
            if take_video {
                (video_done, video_at) = (ended, time);
                // Fewer frames than the original when the rate is low.
                if let Some(sample) = sample
                    && time >= due
                {
                    due = time + SECOND / i64::from(fps) - SECOND / 500;
                    writer.WriteSample(video, &sample)?;
                }
            } else {
                (sound_done, sound_at) = (ended, time);
                if let (Some(sample), Some(sound)) = (sample, sound) {
                    writer.WriteSample(sound, &sample)?;
                }
            }
        }
        writer.Finalize()
    }
}

/// Puts the file itself on the clipboard, as copying it in a file manager does.
pub fn copy(files: &[PathBuf], owner: HWND) -> Result<()> {
    // Each name ends with a zero, and the list with another.
    let list: Vec<u16> = files.iter().flat_map(|f| f.as_os_str().to_string_lossy().encode_utf16().chain([0]).collect::<Vec<_>>()).chain([0]).collect();
    let header = size_of::<DROPFILES>();
    unsafe {
        let memory = GlobalAlloc(GMEM_MOVEABLE | GMEM_ZEROINIT, header + list.len() * 2)?;
        let to = GlobalLock(memory) as *mut u8;
        if to.is_null() {
            return Err(E_FAIL.into());
        }
        to.cast::<DROPFILES>().write_unaligned(DROPFILES { pFiles: header as u32, fWide: true.into(), ..Default::default() });
        std::ptr::copy_nonoverlapping(list.as_ptr().cast::<u8>(), to.add(header), list.len() * 2);
        let _ = GlobalUnlock(memory);
        OpenClipboard(Some(owner))?;
        let done = EmptyClipboard().and_then(|()| SetClipboardData(CF_HDROP.0 as u32, Some(HANDLE(memory.0))).map(drop));
        let _ = CloseClipboard();
        done
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// TALIS_CLIP=<mp4 with sources apart> cargo test -p talis-replay -- --ignored a_source
    #[test]
    #[ignore = "needs a clip with its sources apart"]
    fn a_source_can_be_taken_out() {
        let clip = PathBuf::from(std::env::var_os("TALIS_CLIP").expect("TALIS_CLIP"));
        let names = save::sources(&clip);
        assert!(names.len() > 1, "{names:?}");
        let mut levels = vec![100; names.len()];
        levels[0] = 150;
        *levels.last_mut().unwrap() = 0;
        let out = std::env::temp_dir().join("talis-remixed.mp4");
        remix(&clip, &levels, &out).unwrap();
        println!("{names:?} -> {}", out.display());
        assert!(save::sources(&out).is_empty());
    }

    #[test]
    fn the_mix_is_found_however_windows_lists_the_tracks() {
        let mut listed = [(0, 12_000), (1, 12_000), (2, 24_000)];
        mix_first(&mut listed);
        assert_eq!(listed.map(|s| s.0), [2, 1, 0]);
        mix_first(&mut listed);
        assert_eq!(listed.map(|s| s.0), [2, 1, 0]);
    }

    /// TALIS_CLIP=<mp4 of 20 s or more> cargo test -p talis-replay -- --ignored a_part
    #[test]
    #[ignore = "needs a clip"]
    fn a_part_can_be_cut_out() {
        let clip = PathBuf::from(std::env::var_os("TALIS_CLIP").expect("TALIS_CLIP"));
        let out = std::env::temp_dir().join("talis-cut.mp4");
        trim(&clip, 5.0, 12.0, &out).unwrap();
        assert_eq!(save::sources(&out), save::sources(&clip));
        let (width, height, pixels) = frame(&out, 2.0).expect("a picture");
        assert_eq!(pixels.len(), (width * height * 4) as usize);
        println!("{}", out.display());
    }

    #[test]
    fn the_plan_fits_the_limit() {
        let (bitrate, height, fps) = plan(30.0, 10_000_000);
        assert!(f64::from(bitrate + 96_000) * 30.0 / 8.0 < 10e6);
        assert_eq!((height, fps), (720, 30));
        assert_eq!(plan(30.0, 500_000_000).1, 1080);
        assert_eq!(plan(300.0, 10_000_000).1, 480);
    }

    /// TALIS_CLIP=<mp4> cargo test -p talis-replay -- --ignored
    #[test]
    #[ignore = "needs a clip and the hardware encoder"]
    fn a_real_clip_comes_out_under_the_limit() {
        let clip = PathBuf::from(std::env::var_os("TALIS_CLIP").expect("TALIS_CLIP"));
        let out = fit(&clip, 10).unwrap();
        let size = std::fs::metadata(&out).unwrap().len();
        println!("{} bytes in {}", size, out.display());
        assert!(size <= 10_000_000);
    }
}
