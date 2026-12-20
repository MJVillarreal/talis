//! Playing video and sound inside a window, for any program: Windows' media engine does the decoding, the sound
//! and keeping the two together; its pictures are copied to where the window can draw them. And the bar that
//! drives it.

use std::{
    ffi::c_void,
    path::Path,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::{Duration, Instant},
};

use gpui::{
    Bounds, Context, DispatchPhase, Div, ElementId, MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, Pixels, RenderImage, Role, Stateful, Window, canvas, div,
    prelude::*, px, relative, rgb,
};
use gpui_component::tooltip::Tooltip;
use windows::core::{BSTR, HRESULT, Interface, Result, s, w};
use windows::Win32::{
    Foundation::{E_FAIL, HMODULE, RECT, S_OK},
    Graphics::{
        Direct3D::D3D_DRIVER_TYPE_HARDWARE,
        Direct3D10::ID3D10Multithread,
        Direct3D11::*,
        Dxgi::Common::{DXGI_FORMAT_B8G8R8A8_UNORM, DXGI_SAMPLE_DESC},
    },
    Media::MediaFoundation::*,
    System::{
        Com::*,
        LibraryLoader::{GetProcAddress, LoadLibraryW},
    },
};
use windows_core::implement;

use crate::{
    i18n::tr,
    theme::{self, Lucide, Palette, lucide},
};

/// A function of mfplat.dll, looked for when it is needed: the "N" editions of Windows do not have it, and a
/// program that names it at startup would not even open there.
unsafe fn mfplat<F: Copy>(name: windows::core::PCSTR) -> Result<F> {
    unsafe {
        let found = GetProcAddress(LoadLibraryW(w!("mfplat.dll"))?, name).ok_or(windows::core::Error::from(E_FAIL))?;
        Ok(std::mem::transmute_copy::<_, F>(&found))
    }
}

/// Media Foundation started, and an empty set of attributes of it.
unsafe fn attributes(room: u32) -> Result<IMFAttributes> {
    unsafe {
        let startup: unsafe extern "system" fn(u32, u32) -> HRESULT = mfplat(s!("MFStartup"))?;
        startup(MF_VERSION, MFSTARTUP_FULL).ok()?;
        let create: unsafe extern "system" fn(*mut *mut c_void, u32) -> HRESULT = mfplat(s!("MFCreateAttributes"))?;
        let mut made = std::ptr::null_mut();
        create(&mut made, room).ok()?;
        Ok(IMFAttributes::from_raw(made))
    }
}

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
    opened: Instant,
    /// Whether it was playing when the bar was taken hold of.
    held: Option<bool>,
    /// A picture is on its way: the first one, or the one of the moment moved to.
    pub waiting: bool,
}

impl Player {
    pub fn open(clip: &Path) -> Result<Self> {
        unsafe {
            let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
            let attributes = attributes(3)?;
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
            let create: unsafe extern "system" fn(*mut u32, *mut *mut c_void) -> HRESULT = mfplat(s!("MFCreateDXGIDeviceManager"))?;
            let (mut token, mut made) = (0, std::ptr::null_mut());
            create(&mut token, &mut made).ok()?;
            let manager = IMFDXGIDeviceManager::from_raw(made);
            manager.ResetDevice(&device, token)?;
            attributes.SetUnknown(&MF_MEDIA_ENGINE_CALLBACK, &events)?;
            attributes.SetUnknown(&MF_MEDIA_ENGINE_DXGI_MANAGER, &manager)?;
            attributes.SetUINT32(&MF_MEDIA_ENGINE_VIDEO_OUTPUT_FORMAT, DXGI_FORMAT_B8G8R8A8_UNORM.0 as u32)?;
            let engines: IMFMediaEngineClassFactory = CoCreateInstance(&CLSID_MFMediaEngineClassFactory, None, CLSCTX_INPROC_SERVER)?;
            let engine = engines.CreateInstance(0, &attributes)?;
            engine.SetSource(&BSTR::from(clip.to_string_lossy().as_ref()))?;
            Ok(Self { engine, device, context, surfaces: None, failed, shown: None, start: None, opened: Instant::now(), held: None, waiting: true })
        }
    }

    pub fn failed(&self) -> bool {
        self.failed.load(Ordering::Relaxed)
    }

    /// Windows cannot play it: it said so, or after a while it still knows nothing about the file.
    // shortcut: a file slower than this to open (a sleeping network drive) is taken for one that cannot be played.
    pub fn unplayable(&self) -> bool {
        self.failed() || self.opened.elapsed() > Duration::from_secs(4) && unsafe { self.engine.GetReadyState() == 0 }
    }

    /// In seconds; 0 while it is not known.
    pub fn duration(&self) -> f32 {
        let seconds = unsafe { self.engine.GetDuration() as f32 };
        if seconds.is_finite() { seconds } else { 0.0 }
    }

    /// Plays or pauses; at the end, plays again from the start.
    pub fn toggle(&mut self) {
        if self.playing() {
            return self.pause();
        }
        if self.duration() > 0.0 && self.at() >= self.duration() - 0.2 {
            self.seek(0.0);
        }
        self.play();
    }

    /// The position bar is held at `share` of the whole: it stays there, paused, until [`Player::release`].
    pub fn grab(&mut self, share: f32) {
        self.held.get_or_insert(self.playing());
        self.pause();
        self.seek(share * self.duration());
    }

    pub fn release(&mut self) {
        if self.held.take() == Some(true) {
            self.play();
        }
    }

    pub fn shown(&self) -> Shown {
        Shown { at: self.at(), length: self.duration(), playing: self.playing(), muted: self.muted(), volume: self.volume() }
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

    /// Whether it has something to look at; not known (false) until it is loaded.
    pub fn has_picture(&self) -> bool {
        unsafe { self.engine.HasVideo().as_bool() }
    }

    /// The picture due now as something to draw, if it is a new one.
    pub fn picture(&mut self, room: (u32, u32)) -> Option<Arc<RenderImage>> {
        image_of(self.frame(room))
    }

    /// The picture due now, if it is a new one: width, height and BGRA pixels, as large as fits in `room`
    /// without passing the size of the video.
    fn frame(&mut self, room: (u32, u32)) -> Option<(u32, u32, Vec<u8>)> {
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
            if !self.has_picture() {
                self.waiting = false;
                return None;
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

/// BGRA pixels with their width and height, as something to draw.
pub fn image_of(frame: Option<(u32, u32, Vec<u8>)>) -> Option<Arc<RenderImage>> {
    let (width, height, pixels) = frame?;
    Some(Arc::new(RenderImage::new(vec![image::Frame::new(image::RgbaImage::from_raw(width, height, pixels)?)])))
}

/// What the bar shows.
#[derive(Clone, Copy)]
pub struct Shown {
    pub at: f32,
    pub length: f32,
    pub playing: bool,
    pub muted: bool,
    pub volume: f32,
}

impl Default for Shown {
    fn default() -> Self {
        Shown { at: 0.0, length: 0.0, playing: false, muted: false, volume: 1.0 }
    }
}

/// What is asked of the bar's program.
#[derive(Clone, Copy)]
pub enum Control {
    Play,
    Mute,
    /// The position bar is pressed or dragged at this share of the whole.
    Seek(f32),
    /// And now it is let go.
    LetGo,
    /// From 0 to 1.
    Volume(f32),
}

fn clock(seconds: f32) -> String {
    let s = seconds as u32;
    match s / 3600 {
        0 => format!("{}:{:02}", s / 60, s % 60),
        hours => format!("{hours}:{:02}:{:02}", s / 60 % 60, s % 60),
    }
}

/// The player bar: play, the time, the position in the whole, its length and the sound, with how loud.
pub fn bar<V: 'static>(shown: Shown, width: f32, p: &Palette, window: &mut Window, cx: &mut Context<V>, act: fn(&mut V, Control, &mut Context<V>)) -> Div {
    let hover = p.hover;
    let round = |id: &'static str, icon: Lucide, tip: &'static str, control: Control, cx: &mut Context<V>| {
        lucide(icon, 16.0)
            .id(id)
            .role(Role::Button)
            .aria_label(tip)
            .flex()
            .flex_none()
            .items_center()
            .justify_center()
            .size(px(36.0))
            .rounded(px(theme::round(18.0)))
            .hover(move |s| s.bg(rgb(hover)))
            .cursor_pointer()
            .tooltip(move |window, cx| Tooltip::new(tip).build(window, cx))
            .on_click(cx.listener(move |this, _, _, cx| act(this, control, cx)))
    };
    let loud = if shown.muted { 0.0 } else { shown.volume };
    let speaker = match loud {
        0.0 => Lucide::VolumeX,
        ..0.5 => Lucide::Volume1,
        _ => Lucide::Volume2,
    };
    let play = round("player-play", if shown.playing { Lucide::Pause } else { Lucide::Play }, tr("Play or pause", "Reproducir o pausar"), Control::Play, cx);
    let sound = round("player-mute", speaker, tr("Mute", "Silenciar"), Control::Mute, cx);
    let time = |seconds: f32| div().flex_none().w(px(60.0)).text_center().text_size(px(12.5)).text_color(rgb(p.dim)).child(clock(seconds));
    let share = if shown.length > 0.0 { shown.at / shown.length } else { 0.0 };
    let position = slider("player-position", tr("Position", "Posición"), share, Control::Seek, Some(Control::LetGo), p, window, cx, act).flex_1();
    let level = slider("player-volume", tr("Volume", "Volumen"), loud, Control::Volume, None, p, window, cx, act).flex_none().w(px(80.0));
    div()
        .flex()
        .flex_none()
        .items_center()
        .gap(px(14.0))
        .w(px(width))
        .child(play)
        .child(time(shown.at))
        .child(position)
        .child(time(shown.length))
        .child(div().flex().flex_none().items_center().gap(px(8.0)).pr(px(6.0)).child(sound).child(level))
}

/// A bar with a knob at `share` of it. `set` is asked where it is pressed or dragged to, and `release` at the
/// end of that.
#[allow(clippy::too_many_arguments)]
pub fn slider<V: 'static>(
    id: &'static str,
    label: &'static str,
    share: f32,
    set: fn(f32) -> Control,
    release: Option<Control>,
    p: &Palette,
    window: &mut Window,
    cx: &mut Context<V>,
    act: impl Fn(&mut V, Control, &mut Context<V>) + Clone + 'static,
) -> Stateful<Div> {
    const KNOB: f32 = 14.0;
    let share = share.clamp(0.0, 1.0);
    let line = |color: u32| div().absolute().top(px(9.5)).left_0().h(px(5.0)).rounded(px(theme::round(2.5))).bg(rgb(color));
    // The press, the move and the release are of the window: the bar is held also with the pointer off it.
    let held = window.use_keyed_state(ElementId::Name(id.into()), cx, |_, _| false);
    let view = cx.entity().downgrade();
    let press = canvas(
        |_, _, _| (),
        move |bounds: Bounds<Pixels>, _, window, _| {
            let to = move |x: Pixels| (f32::from(x - bounds.origin.x) / f32::from(bounds.size.width)).clamp(0.0, 1.0);
            let (down, taken, pressed) = (view.clone(), held.clone(), act.clone());
            window.on_mouse_event(move |event: &MouseDownEvent, phase, _, cx| {
                if phase == DispatchPhase::Bubble && event.button == MouseButton::Left && bounds.contains(&event.position) {
                    taken.update(cx, |held, _| *held = true);
                    let _ = down.update(cx, |this, cx| pressed(this, set(to(event.position.x)), cx));
                }
            });
            let (drag, taken, dragged) = (view.clone(), held.clone(), act.clone());
            window.on_mouse_event(move |event: &MouseMoveEvent, phase, _, cx| {
                if phase == DispatchPhase::Bubble && event.dragging() && *taken.read(cx) {
                    let _ = drag.update(cx, |this, cx| dragged(this, set(to(event.position.x)), cx));
                }
            });
            let (up, taken) = (view.clone(), held.clone());
            window.on_mouse_event(move |_: &MouseUpEvent, phase, _, cx| {
                if phase == DispatchPhase::Bubble && taken.update(cx, |held, _| std::mem::take(held)) {
                    if let Some(control) = release {
                        let _ = up.update(cx, |this, cx| act(this, control, cx));
                    }
                }
            });
        },
    )
    .absolute()
    .size_full();
    div()
        .id(id)
        .role(Role::Slider)
        .aria_label(label)
        .relative()
        .h(px(24.0))
        .cursor_pointer()
        .child(line(p.track).w_full())
        .child(line(p.accent).w(relative(share)))
        .child(div().absolute().top(px(5.0)).left(relative(share)).ml(px(-KNOB / 2.0)).size(px(KNOB)).rounded(px(theme::round(7.0))).bg(rgb(p.text)))
        .child(press)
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

    /// TALIS_CLIP=<mp4> cargo test -p talis-shared -- --ignored --nocapture it_plays
    /// TALIS_CLIP=<mp4 of 20 s or more> cargo test -p talis-shared -- --ignored --nocapture it_starts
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

    #[test]
    fn it_obeys_the_controls() {
        // Two seconds of silence.
        let wav = std::env::temp_dir().join(format!("talis-silence-{}.wav", std::process::id()));
        let mut data = b"RIFF\x24\x7d\0\0WAVEfmt \x10\0\0\0\x01\0\x01\0\x40\x1f\0\0\x80\x3e\0\0\x02\0\x10\0data\0\x7d\0\0".to_vec();
        data.resize(data.len() + 32_000, 0);
        std::fs::write(&wav, data).unwrap();
        let mut player = Player::open(&wav).unwrap();
        player.play();
        let wait = |player: &mut Player, ok: &dyn Fn(&Player) -> bool| {
            (0..80).any(|_| {
                std::thread::sleep(Duration::from_millis(50));
                player.picture((100, 100));
                ok(player)
            })
        };
        assert!(wait(&mut player, &|p| (p.duration() - 2.0).abs() < 0.1 && p.playing()), "does not start");
        assert!(!player.has_picture() && !player.waiting, "waits for a picture a sound does not have");
        player.toggle();
        assert!(wait(&mut player, &|p| !p.playing()), "does not pause");
        // Held and let go while paused: stays paused, where it was left.
        player.grab(0.5);
        player.release();
        assert!(wait(&mut player, &|p| (p.at() - 1.0).abs() < 0.1 && !p.playing()), "does not seek");
        player.toggle();
        player.grab(0.25);
        assert!(!player.playing(), "plays while held");
        player.release();
        assert!(wait(&mut player, &|p| p.playing()), "does not go on after being let go");
        std::fs::remove_file(wav).ok();
    }
}
