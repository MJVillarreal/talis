//! Playing a clip inside the window: Windows' media engine does the decoding, the sound and keeping the two
//! together; its pictures are copied to where the window can draw them.

use std::{
    path::Path,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
};

use windows::core::{BSTR, Interface, Result};
use windows::Win32::{
    Foundation::{E_FAIL, HMODULE, RECT, S_OK},
    Graphics::{
        Direct3D::D3D_DRIVER_TYPE_HARDWARE,
        Direct3D10::ID3D10Multithread,
        Direct3D11::*,
        Dxgi::Common::{DXGI_FORMAT_B8G8R8A8_UNORM, DXGI_SAMPLE_DESC},
    },
    Media::MediaFoundation::*,
    System::Com::*,
};
use windows_core::implement;

#[implement(IMFMediaEngineNotify)]
struct Events(Arc<AtomicBool>);

impl IMFMediaEngineNotify_Impl for Events_Impl {
    fn EventNotify(&self, event: u32, _: usize, _: u32) -> Result<()> {
        if event == MF_MEDIA_ENGINE_EVENT_ERROR.0 as u32 {
            self.0.store(true, Ordering::Relaxed);
        }
        Ok(())
    }
}

struct Surfaces {
    drawn: ID3D11Texture2D,
    read: ID3D11Texture2D,
    width: u32,
    height: u32,
}

unsafe fn surfaces(device: &ID3D11Device, width: u32, height: u32) -> Result<Surfaces> {
    let texture = |usage, bind: i32, access: i32| -> Result<ID3D11Texture2D> {
        let desc = D3D11_TEXTURE2D_DESC {
            Width: width,
            Height: height,
            MipLevels: 1,
            ArraySize: 1,
            Format: DXGI_FORMAT_B8G8R8A8_UNORM,
            SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
            Usage: usage,
            BindFlags: bind as u32,
            CPUAccessFlags: access as u32,
            ..Default::default()
        };
        let mut made = None;
        unsafe { device.CreateTexture2D(&desc, None, Some(&mut made))? };
        made.ok_or(windows::core::Error::from(E_FAIL))
    };
    let drawn = texture(D3D11_USAGE_DEFAULT, D3D11_BIND_RENDER_TARGET.0, 0)?;
    let read = texture(D3D11_USAGE_STAGING, 0, D3D11_CPU_ACCESS_READ.0)?;
    Ok(Surfaces { drawn, read, width, height })
}

/// The size of a `video` shown inside `room`: its shape, never larger than it is.
fn fit(room: (u32, u32), video: (u32, u32)) -> Option<(u32, u32)> {
    let width = video.0.min(room.0).min((u64::from(room.1) * u64::from(video.0) / u64::from(video.1.max(1))) as u32) & !1;
    let height = (u64::from(width) * u64::from(video.1) / u64::from(video.0.max(1))) as u32 & !1;
    (width > 0 && height > 0).then_some((width, height))
}

pub struct Player {
    engine: IMFMediaEngine,
    device: ID3D11Device,
    context: ID3D11DeviceContext,
    /// Where the engine leaves each picture and where it is read from, once the size of the video is known.
    surfaces: Option<Surfaces>,
    failed: Arc<AtomicBool>,
    shown: Option<i64>,
    /// Where to go once it is loaded: before that, moving has no effect.
    start: Option<f32>,
    /// A picture is on its way: the first one, or the one of the moment moved to.
    pub waiting: bool,
}

impl Player {
    pub fn open(clip: &Path) -> Result<Self> {
        unsafe {
            let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
            MFStartup(MF_VERSION, MFSTARTUP_FULL)?;
            let failed = Arc::new(AtomicBool::new(false));
            let events: IMFMediaEngineNotify = Events(failed.clone()).into();
            // Without a graphics device of its own the engine cannot hand out pictures.
            let (mut device, mut context) = (None, None);
            D3D11CreateDevice(
                None,
                D3D_DRIVER_TYPE_HARDWARE,
                HMODULE::default(),
                D3D11_CREATE_DEVICE_BGRA_SUPPORT | D3D11_CREATE_DEVICE_VIDEO_SUPPORT,
                None,
                D3D11_SDK_VERSION,
                Some(&mut device),
                None,
                Some(&mut context),
            )?;
            let (device, context) = (device.ok_or(E_FAIL)?, context.ok_or(E_FAIL)?);
            let _ = device.cast::<ID3D10Multithread>()?.SetMultithreadProtected(true);
            let (mut token, mut manager) = (0, None);
            MFCreateDXGIDeviceManager(&mut token, &mut manager)?;
            let manager = manager.ok_or(E_FAIL)?;
            manager.ResetDevice(&device, token)?;
            let mut attributes = None;
            MFCreateAttributes(&mut attributes, 3)?;
            let attributes = attributes.ok_or(E_FAIL)?;
            attributes.SetUnknown(&MF_MEDIA_ENGINE_CALLBACK, &events)?;
            attributes.SetUnknown(&MF_MEDIA_ENGINE_DXGI_MANAGER, &manager)?;
            attributes.SetUINT32(&MF_MEDIA_ENGINE_VIDEO_OUTPUT_FORMAT, DXGI_FORMAT_B8G8R8A8_UNORM.0 as u32)?;
            let engines: IMFMediaEngineClassFactory = CoCreateInstance(&CLSID_MFMediaEngineClassFactory, None, CLSCTX_INPROC_SERVER)?;
            let engine = engines.CreateInstance(0, &attributes)?;
            engine.SetSource(&BSTR::from(clip.to_string_lossy().as_ref()))?;
            Ok(Self { engine, device, context, surfaces: None, failed, shown: None, start: None, waiting: true })
        }
    }

    pub fn failed(&self) -> bool {
        self.failed.load(Ordering::Relaxed)
    }

    /// Where it is, in seconds.
    pub fn at(&self) -> f32 {
        unsafe { self.engine.GetCurrentTime() as f32 }
    }

    pub fn playing(&self) -> bool {
        unsafe { !self.engine.IsPaused().as_bool() && !self.engine.IsEnded().as_bool() }
    }

    pub fn muted(&self) -> bool {
        unsafe { self.engine.GetMuted().as_bool() }
    }

    pub fn mute(&mut self) {
        let _ = unsafe { self.engine.SetMuted(!self.muted()) };
    }

    /// From 0 to 1.
    pub fn volume(&self) -> f32 {
        unsafe { self.engine.GetVolume() as f32 }
    }

    /// Turning it also brings the sound back.
    pub fn set_volume(&mut self, volume: f32) {
        let _ = unsafe { self.engine.SetVolume(f64::from(volume)).and_then(|()| self.engine.SetMuted(false)) };
    }

    pub fn play(&mut self) {
        let _ = unsafe { self.engine.Play() };
    }

    pub fn pause(&mut self) {
        let _ = unsafe { self.engine.Pause() };
    }

    pub fn seek(&mut self, seconds: f32) {
        match unsafe { self.engine.GetReadyState() } {
            0 => self.start = Some(seconds),
            _ => _ = unsafe { self.engine.SetCurrentTime(f64::from(seconds)) },
        }
        self.waiting = !self.failed();
    }

    /// The picture due now, if it is a new one: width, height and BGRA pixels, as large as fits in `room`
    /// without passing the size of the video.
    pub fn frame(&mut self, room: (u32, u32)) -> Option<(u32, u32, Vec<u8>)> {
        if self.failed() {
            self.waiting = false;
            return None;
        }
        unsafe {
            if self.engine.GetReadyState() == 0 {
                return None;
            }
            if let Some(seconds) = self.start.take() {
                self.seek(seconds);
            }
            // Ok also when there is no new picture, so the result itself has to be looked at.
            let mut pts = 0;
            if (Interface::vtable(&self.engine).OnVideoStreamTick)(Interface::as_raw(&self.engine), &mut pts) != S_OK || self.shown == Some(pts) && !self.waiting {
                return None;
            }
            // A new player would show the start of the clip before getting where it was sent. Asked after the
            // tick: without it the engine never gets there.
            if self.shown.is_none() && self.engine.IsSeeking().as_bool() {
                return None;
            }
            let (mut across, mut down) = (0, 0);
            self.engine.GetNativeVideoSize(Some(&mut across), Some(&mut down)).ok()?;
            let size = fit(room, (across, down))?;
            if self.surfaces.as_ref().is_none_or(|s| (s.width, s.height) != size) {
                self.surfaces = Some(surfaces(&self.device, size.0, size.1).ok()?);
            }
            let Surfaces { drawn, read, width, height } = self.surfaces.as_ref()?;
            let (width, height) = (*width, *height);
            let whole = RECT { left: 0, top: 0, right: width as i32, bottom: height as i32 };
            self.engine.TransferVideoFrame(drawn, None, &whole, None).ok()?;
            self.context.CopyResource(read, drawn);
            let mut mapped = D3D11_MAPPED_SUBRESOURCE::default();
            self.context.Map(read, 0, D3D11_MAP_READ, 0, Some(&mut mapped)).ok()?;
            let (row, pitch) = (width as usize * 4, mapped.RowPitch as usize);
            let mut pixels = Vec::with_capacity(row * height as usize);
            for line in 0..height as usize {
                pixels.extend_from_slice(std::slice::from_raw_parts(mapped.pData.cast::<u8>().add(line * pitch), row));
            }
            self.context.Unmap(read, 0);
            // The fourth byte means nothing here.
            pixels.chunks_exact_mut(4).for_each(|p| p[3] = 255);
            self.shown = Some(pts);
            self.waiting = self.engine.IsSeeking().as_bool();
            Some((width, height, pixels))
        }
    }
}

impl Drop for Player {
    fn drop(&mut self) {
        let _ = unsafe { self.engine.Shutdown() };
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_picture_fits_the_room_and_keeps_its_shape() {
        assert_eq!(fit((800, 800), (1920, 1080)), Some((800, 450)));
        assert_eq!(fit((4000, 4000), (1920, 1080)), Some((1920, 1080)));
        assert_eq!(fit((800, 450), (1080, 1920)), Some((252, 448)));
        assert_eq!(fit((0, 450), (1920, 1080)), None);
    }

    /// TALIS_CLIP=<mp4> cargo test -p talis-replay -- --ignored --nocapture it_plays
    /// TALIS_CLIP=<mp4 of 20 s or more> cargo test -p talis-replay -- --ignored --nocapture it_starts
    #[test]
    #[ignore = "needs a clip"]
    fn it_starts_where_it_is_sent() {
        let mut player = Player::open(Path::new(&std::env::var_os("TALIS_CLIP").expect("TALIS_CLIP"))).unwrap();
        player.seek(10.0);
        let started = std::time::Instant::now();
        while player.frame((560, 560)).is_none() {
            assert!(started.elapsed().as_secs() < 5, "no picture");
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        let first = player.shown.unwrap() as f64 / 1e7;
        println!("first picture at {first:.2}s after {:?}", started.elapsed());
        assert!((first - 10.0).abs() < 0.2);
    }

    #[test]
    #[ignore = "needs a clip and makes sound"]
    fn it_plays() {
        let mut player = Player::open(Path::new(&std::env::var_os("TALIS_CLIP").expect("TALIS_CLIP"))).unwrap();
        player.mute();
        let (mut frames, started) = (0, std::time::Instant::now());
        player.play();
        while started.elapsed().as_secs() < 3 {
            frames += usize::from(player.frame((560, 560)).is_some());
            std::thread::sleep(std::time::Duration::from_millis(16));
        }
        unsafe {
            let engine = player.engine.cast::<IMFMediaEngineEx>().unwrap();
            let on: Vec<bool> = (0..engine.GetNumberOfStreams().unwrap()).map(|i| engine.GetStreamSelection(i).unwrap().as_bool()).collect();
            for i in 0..on.len() as u32 {
                let number = |key| engine.GetStreamAttribute(i, key).ok().and_then(|v| u32::try_from(&v).ok());
                println!("stream {i} on={} bytes a second={:?}", on[i as usize], number(&MF_MT_AUDIO_AVG_BYTES_PER_SECOND));
            }
            // The picture and one sound: the sources kept apart stay quiet.
            assert_eq!(on.iter().filter(|on| **on).count(), 2);
        }
        println!("{frames} pictures, at {:.2}s", player.at());
        assert!(!player.failed() && frames > 30 && player.at() > 2.0);
    }
}
