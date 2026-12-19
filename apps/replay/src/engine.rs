//! Desktop Duplication -> hardware H.264 -> a ring in memory. The picture never goes through the CPU.

use std::{
    sync::Mutex,
    collections::VecDeque,
    mem::ManuallyDrop,
    path::PathBuf,
    sync::{Arc, mpsc::Receiver},
    time::{Duration, Instant},
};

use talis_shared::log;
use talis_shared::trf;
use windows::core::{GUID, Interface, Result};
use windows::Win32::{
    Devices::Display::*,
    Foundation::*,
    Graphics::{Direct3D::*, Direct3D10::ID3D10Multithread, Direct3D11::*, Dxgi::Common::*, Dxgi::*},
    Media::MediaFoundation::*,
    System::{Com::*, Variant::VARIANT},
};

use crate::audio::{self, Heard, SECOND, Source};
use crate::config::{self, Config};
use crate::pointer;
use crate::save;


#[derive(Clone)]
pub struct Packet {
    pub data: Arc<[u8]>,
    pub time: i64,
    pub key: bool,
}

/// Media Foundation objects may be used from any thread of the multithreaded apartment.
struct Shared<T>(T);
unsafe impl<T> Send for Shared<T> {}

/// What the program asks the recorder for.
pub enum Command {
    /// The last seconds, to a file.
    Save(PathBuf, u32),
    Record(PathBuf),
    /// Holds the recording, or goes on with it.
    Pause(bool),
    Stop,
}

/// A recording going to disk as it happens. Dropping it closes the file, whatever ended it.
struct Recording {
    path: PathBuf,
    heard: Vec<(Source, Heard)>,
    /// Made with the first whole picture.
    writer: Option<save::Writer>,
    /// Where the file starts, on the clock.
    start: i64,
    /// The last picture, waiting to know how long it lasts.
    pending: Option<Packet>,
    sound_to: i64,
    asked: i64,
    paused: bool,
    /// Where the file was left at a pause, on the clock, until a picture after it joins on.
    cut: Option<i64>,
    failed: Option<windows::core::Error>,
}

impl Recording {
    fn sounds(&self, from: i64) -> Vec<save::Sound> {
        let volume = config::current().mic_volume;
        self.heard
            .iter()
            .map(|(source, ring)| {
                // A second before too, so that pieces join as they would in one go.
                let chunks = ring.lock().unwrap_or_else(|e| e.into_inner()).iter().filter(|c| c.time >= from - SECOND).cloned().collect();
                save::Sound { name: name_of(*source), chunks, volume: if *source == Source::Mic { volume } else { 100 } }
            })
            .collect()
    }

    /// Takes the pictures that are new; `format` is asked for once.
    fn pictures(&mut self, ring: &VecDeque<Packet>, format: impl Fn() -> Result<IMFMediaType>) -> Result<()> {
        if self.paused {
            return Ok(());
        }
        let after = self.pending.as_ref().map_or(self.asked, |p| p.time);
        let mut next = ring.partition_point(|p| p.time <= after);
        while let Some(packet) = ring.get(next) {
            next += 1;
            if self.writer.is_none() {
                if !packet.key {
                    continue;
                }
                let names: Vec<_> = self.heard.iter().map(|h| name_of(h.0)).collect();
                self.writer = Some(save::Writer::new(&self.path, &format()?, &names)?);
                (self.start, self.sound_to, self.cut) = (packet.time, packet.time, None);
            }
            // Back from a pause: from a whole picture, and the file's clock skips what was held.
            if let Some(cut) = self.cut {
                if !packet.key {
                    continue;
                }
                self.start += packet.time - cut;
                (self.sound_to, self.cut) = (packet.time, None);
            }
            if let (Some(writer), Some(last)) = (&self.writer, self.pending.replace(packet.clone())) {
                writer.video(&last, last.time - self.start, packet.time - last.time)?;
            }
        }
        Ok(())
    }

    /// The file ends here for now, with the last picture shown for `frame`.
    fn pause(&mut self, frame: i64) -> Result<()> {
        self.paused = true;
        if let (Some(writer), Some(last)) = (&self.writer, self.pending.take()) {
            writer.video(&last, last.time - self.start, frame)?;
            self.cut = Some(last.time + frame);
        }
        Ok(())
    }

    fn resume(&mut self, now: i64) -> Result<()> {
        // What is still to be written of the sound before the pause.
        if let Some(cut) = self.cut {
            self.sound(cut)?;
        }
        (self.paused, self.asked) = (false, now);
        Ok(())
    }

    /// Writes the sound up to `to`.
    fn sound(&mut self, to: i64) -> Result<()> {
        // Nothing of a pause is heard.
        let to = self.cut.map_or(to, |cut| to.min(cut));
        if let Some(writer) = &self.writer
            && to > self.sound_to
        {
            // Whole milliseconds, so that samples do not drift from one piece to the next.
            let to = self.sound_to + (to - self.sound_to) / (SECOND / 1000) * (SECOND / 1000);
            writer.sound(&self.sounds(self.sound_to), self.start, self.sound_to, to)?;
            self.sound_to = to;
        }
        Ok(())
    }

    fn close(&mut self) -> Result<()> {
        let Some(last) = self.pending.take() else {
            // Stopped while paused: the pictures are all in.
            let cut = self.cut.ok_or(E_FAIL)?;
            self.sound(cut)?;
            return self.writer.take().ok_or(E_FAIL)?.finish();
        };
        let end = audio::now().max(last.time + 1);
        self.sound(end)?;
        let writer = self.writer.take().ok_or(E_FAIL)?;
        writer.video(&last, last.time - self.start, end - last.time)?;
        writer.finish()
    }
}

impl Drop for Recording {
    fn drop(&mut self) {
        let closed = self.close();
        let result = match self.failed.take() {
            Some(e) => Err(e),
            None => closed.map(|()| self.path.clone()),
        };
        crate::recorded(result);
    }
}

fn name_of(source: Source) -> &'static str {
    match source {
        Source::Pc => "pc",
        Source::Voice => "voice",
        Source::Mic => "mic",
    }
}

/// Drops whole groups from the front while what remains still covers `keep`.
fn trim(ring: &mut VecDeque<Packet>, keep: i64) {
    let Some(newest) = ring.back().map(|p| p.time) else { return };
    while let Some(next) = ring.iter().skip(1).position(|p| p.key).map(|i| i + 1) {
        if newest - ring[next].time < keep {
            break;
        }
        ring.drain(..next);
    }
}

/// A monitor that can be recorded.
pub struct Screen {
    /// What Windows calls it, such as \\.\DISPLAY1.
    pub name: String,
    /// What the monitor calls itself; empty on some built in panels.
    pub title: String,
    pub width: u32,
    pub height: u32,
    /// The one at 0, 0.
    pub main: bool,
}

unsafe fn outputs() -> Result<Vec<(IDXGIAdapter1, IDXGIOutput1, DXGI_OUTPUT_DESC)>> {
    unsafe {
        let factory: IDXGIFactory1 = CreateDXGIFactory1()?;
        let mut found = Vec::new();
        let mut a = 0;
        while let Ok(adapter) = factory.EnumAdapters1(a) {
            let mut o = 0;
            while let Ok(output) = adapter.EnumOutputs(o) {
                let desc = output.GetDesc()?;
                if desc.AttachedToDesktop.as_bool() {
                    found.push((adapter.clone(), output.cast()?, desc));
                }
                o += 1;
            }
            a += 1;
        }
        Ok(found)
    }
}

fn screen(desc: &DXGI_OUTPUT_DESC) -> Screen {
    let at = desc.DesktopCoordinates;
    let length = desc.DeviceName.iter().position(|&c| c == 0).unwrap_or(desc.DeviceName.len());
    Screen { name: String::from_utf16_lossy(&desc.DeviceName[..length]), title: String::new(), width: (at.right - at.left) as u32, height: (at.bottom - at.top) as u32, main: at.left == 0 && at.top == 0 }
}

pub fn screens() -> Vec<Screen> {
    unsafe {
        let mut found: Vec<Screen> = outputs().map(|all| all.iter().map(|o| screen(&o.2)).collect()).unwrap_or_default();
        for (name, title) in titles() {
            if let Some(screen) = found.iter_mut().find(|s| s.name == name) {
                screen.title = title;
            }
        }
        found
    }
}

/// Tries an encoder on another card, once: of two cards, not both have to be able to.
unsafe fn compresses(adapter: &IDXGIAdapter1, card: LUID) -> bool {
    static KNOWN: Mutex<Vec<(u32, i32, bool)>> = Mutex::new(Vec::new());
    let mut known = KNOWN.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(&(_, _, able)) = known.iter().find(|k| (k.0, k.1) == (card.LowPart, card.HighPart)) {
        return able;
    }
    let able = unsafe {
        let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
        MFStartup(MF_VERSION, MFSTARTUP_FULL).is_ok() && device(adapter).and_then(|(device, _)| encoder(adapter, &device, 1280, 720, &config::current())).is_ok()
    };
    known.push((card.LowPart, card.HighPart, able));
    able
}

/// Carries frames to the card that compresses them, when the monitor hangs from one that cannot: through
/// memory, already small and in NV12, which is a quarter of what the desktop weighs.
struct Bridge {
    device: ID3D11Device,
    context: ID3D11DeviceContext,
    /// Where the other card leaves a frame for the processor to read.
    staging: ID3D11Texture2D,
    pool: Vec<ID3D11Texture2D>,
}

impl Bridge {
    unsafe fn new(adapter: &IDXGIAdapter1, from: &ID3D11Device, width: u32, height: u32) -> Result<Bridge> {
        unsafe {
            let (device, context) = device(adapter)?;
            let desc = D3D11_TEXTURE2D_DESC {
                Width: width,
                Height: height,
                MipLevels: 1,
                ArraySize: 1,
                Format: DXGI_FORMAT_NV12,
                SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
                Usage: D3D11_USAGE_STAGING,
                CPUAccessFlags: D3D11_CPU_ACCESS_READ.0 as u32,
                ..Default::default()
            };
            let mut staging = None;
            from.CreateTexture2D(&desc, None, Some(&mut staging))?;
            let pool = (0..8).map(|_| texture(&device, width, height, DXGI_FORMAT_NV12, 0)).collect::<Result<Vec<_>>>()?;
            Ok(Bridge { device, context, staging: staging.ok_or(E_FAIL)?, pool })
        }
    }

    unsafe fn carry(&self, from: &ID3D11DeviceContext, frame: &ID3D11Texture2D, slot: usize) -> Result<&ID3D11Texture2D> {
        unsafe {
            from.CopyResource(&self.staging, frame);
            let mut mapped = D3D11_MAPPED_SUBRESOURCE::default();
            from.Map(&self.staging, 0, D3D11_MAP_READ, 0, Some(&mut mapped))?;
            let to = &self.pool[slot % self.pool.len()];
            self.context.UpdateSubresource(to, 0, None, mapped.pData, mapped.RowPitch, 0);
            from.Unmap(&self.staging, 0);
            Ok(to)
        }
    }
}

unsafe fn device(adapter: &IDXGIAdapter1) -> Result<(ID3D11Device, ID3D11DeviceContext)> {
    unsafe {
        let (mut device, mut context) = (None, None);
        D3D11CreateDevice(
            adapter,
            D3D_DRIVER_TYPE_UNKNOWN,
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
        Ok((device, context))
    }
}

/// The names monitors give themselves, by what Windows calls their output.
unsafe fn titles() -> Vec<(String, String)> {
    let text = |wide: &[u16]| String::from_utf16_lossy(&wide[..wide.iter().position(|&c| c == 0).unwrap_or(wide.len())]);
    unsafe {
        let (mut paths, mut modes) = (0, 0);
        if GetDisplayConfigBufferSizes(QDC_ONLY_ACTIVE_PATHS, &mut paths, &mut modes).is_err() {
            return Vec::new();
        }
        let mut path = vec![DISPLAYCONFIG_PATH_INFO::default(); paths as usize];
        let mut mode = vec![DISPLAYCONFIG_MODE_INFO::default(); modes as usize];
        if QueryDisplayConfig(QDC_ONLY_ACTIVE_PATHS, &mut paths, path.as_mut_ptr(), &mut modes, mode.as_mut_ptr(), None).is_err() {
            return Vec::new();
        }
        path.truncate(paths as usize);
        path.iter()
            .filter_map(|path| {
                let mut source = DISPLAYCONFIG_SOURCE_DEVICE_NAME {
                    header: DISPLAYCONFIG_DEVICE_INFO_HEADER { r#type: DISPLAYCONFIG_DEVICE_INFO_GET_SOURCE_NAME, size: size_of::<DISPLAYCONFIG_SOURCE_DEVICE_NAME>() as u32, adapterId: path.sourceInfo.adapterId, id: path.sourceInfo.id },
                    ..Default::default()
                };
                let mut target = DISPLAYCONFIG_TARGET_DEVICE_NAME {
                    header: DISPLAYCONFIG_DEVICE_INFO_HEADER { r#type: DISPLAYCONFIG_DEVICE_INFO_GET_TARGET_NAME, size: size_of::<DISPLAYCONFIG_TARGET_DEVICE_NAME>() as u32, adapterId: path.targetInfo.adapterId, id: path.targetInfo.id },
                    ..Default::default()
                };
                (DisplayConfigGetDeviceInfo(&mut source.header) == 0 && DisplayConfigGetDeviceInfo(&mut target.header) == 0)
                    .then(|| (text(&source.viewGdiDeviceName), text(&target.monitorFriendlyDeviceName)))
            })
            .collect()
    }
}

/// How each monitor is listed: its own name, or its number without one, or with a twin.
pub fn labels(screens: &[Screen]) -> Vec<String> {
    screens
        .iter()
        .enumerate()
        .map(|(i, s)| {
            let numbered = trf!("Screen {}", "Pantalla {}", i + 1);
            let name = match s.title.as_str() {
                "" => numbered,
                title if screens.iter().filter(|other| other.title == title).count() > 1 => format!("{title}, {}", numbered.to_lowercase()),
                title => title.to_owned(),
            };
            format!("{name} ({} x {})", s.width, s.height)
        })
        .collect()
}

/// The chosen monitor, or the main one when none was chosen or the chosen one is not there.
unsafe fn chosen(name: &str) -> Result<(IDXGIAdapter1, IDXGIOutput1)> {
    unsafe {
        let mut all = outputs()?;
        let at = all.iter().position(|o| screen(&o.2).name == name).or_else(|| all.iter().position(|o| screen(&o.2).main)).ok_or(E_FAIL)?;
        let (adapter, output, _) = all.swap_remove(at);
        Ok((adapter, output))
    }
}

pub(crate) fn video_type(subtype: GUID, width: u32, height: u32, fps: u32) -> Result<IMFMediaType> {
    unsafe {
        let t = MFCreateMediaType()?;
        t.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Video)?;
        t.SetGUID(&MF_MT_SUBTYPE, &subtype)?;
        t.SetUINT64(&MF_MT_FRAME_SIZE, (width as u64) << 32 | height as u64)?;
        t.SetUINT64(&MF_MT_FRAME_RATE, (fps as u64) << 32 | 1)?;
        t.SetUINT32(&MF_MT_INTERLACE_MODE, MFVideoInterlace_Progressive.0 as u32)?;
        // What the colors are, so players do not guess and crush the blacks.
        t.SetUINT32(&MF_MT_YUV_MATRIX, MFVideoTransferMatrix_BT709.0 as u32)?;
        t.SetUINT32(&MF_MT_VIDEO_NOMINAL_RANGE, MFNominalRange_16_235.0 as u32)?;
        t.SetUINT32(&MF_MT_VIDEO_PRIMARIES, MFVideoPrimaries_BT709.0 as u32)?;
        t.SetUINT32(&MF_MT_TRANSFER_FUNCTION, MFVideoTransFunc_709.0 as u32)?;
        Ok(t)
    }
}

/// The hardware H.264 encoder of the adapter that draws the monitor.
unsafe fn encoder(adapter: &IDXGIAdapter1, device: &ID3D11Device, width: u32, height: u32, config: &Config) -> Result<IMFTransform> {
    let (fps, bitrate) = (config.fps, config.bitrate(width, height));
    unsafe {
        let desc = adapter.GetDesc1()?;
        let mut filter = None;
        MFCreateAttributes(&mut filter, 1)?;
        let filter = filter.ok_or(E_FAIL)?;
        let luid = std::slice::from_raw_parts(&desc.AdapterLuid as *const LUID as *const u8, size_of::<LUID>());
        filter.SetBlob(&MFT_ENUM_ADAPTER_LUID, luid)?;
        let input = MFT_REGISTER_TYPE_INFO { guidMajorType: MFMediaType_Video, guidSubtype: MFVideoFormat_NV12 };
        let wanted = MFT_REGISTER_TYPE_INFO { guidMajorType: MFMediaType_Video, guidSubtype: MFVideoFormat_H264 };
        let (mut found, mut count) = (std::ptr::null_mut(), 0);
        MFTEnum2(
            MFT_CATEGORY_VIDEO_ENCODER,
            MFT_ENUM_FLAG_HARDWARE | MFT_ENUM_FLAG_SORTANDFILTER,
            Some(&input),
            Some(&wanted),
            &filter,
            &mut found,
            &mut count,
        )?;
        if count == 0 {
            return Err(MF_E_TOPO_CODEC_NOT_FOUND.into());
        }
        let activate = std::slice::from_raw_parts_mut(found, count as usize);
        let encoder = activate[0].as_ref().ok_or(E_FAIL).map_err(Into::into).and_then(|a| a.ActivateObject::<IMFTransform>());
        activate.iter_mut().for_each(|a| drop(a.take()));
        CoTaskMemFree(Some(found as *const _));
        let encoder = encoder?;

        encoder.GetAttributes()?.SetUINT32(&MF_TRANSFORM_ASYNC_UNLOCK, 1)?;
        let (mut token, mut manager) = (0, None);
        MFCreateDXGIDeviceManager(&mut token, &mut manager)?;
        let manager = manager.ok_or(E_FAIL)?;
        manager.ResetDevice(device, token)?;
        encoder.ProcessMessage(MFT_MESSAGE_SET_D3D_MANAGER, manager.as_raw() as usize)?;

        let codec: ICodecAPI = encoder.cast()?;
        // Variable rate: simple pictures take less memory than the target.
        codec.SetValue(&CODECAPI_AVEncCommonRateControlMode, &VARIANT::from(eAVEncCommonRateControlMode_PeakConstrainedVBR.0 as u32))?;
        codec.SetValue(&CODECAPI_AVEncCommonMeanBitRate, &VARIANT::from(bitrate))?;
        codec.SetValue(&CODECAPI_AVEncCommonMaxBitRate, &VARIANT::from(bitrate / 2 * 3))?;
        codec.SetValue(&CODECAPI_AVEncMPVGOPSize, &VARIANT::from(fps))?;
        // The least work per frame unless a better picture was chosen. Not every encoder has the setting.
        let _ = codec.SetValue(&CODECAPI_AVEncCommonQualityVsSpeed, &VARIANT::from(if config.careful { 100u32 } else { 0 }));

        let out_type = video_type(MFVideoFormat_H264, width, height, fps)?;
        out_type.SetUINT32(&MF_MT_AVG_BITRATE, bitrate)?;
        out_type.SetUINT32(&MF_MT_MPEG2_PROFILE, eAVEncH264VProfile_High.0 as u32)?;
        encoder.SetOutputType(0, &out_type, 0)?;
        encoder.SetInputType(0, &video_type(MFVideoFormat_NV12, width, height, fps)?, 0)?;
        Ok(encoder)
    }
}

unsafe fn texture(device: &ID3D11Device, width: u32, height: u32, format: DXGI_FORMAT, misc: u32) -> Result<ID3D11Texture2D> {
    unsafe {
        let desc = D3D11_TEXTURE2D_DESC {
            Width: width,
            Height: height,
            MipLevels: 1,
            ArraySize: 1,
            Format: format,
            SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
            Usage: D3D11_USAGE_DEFAULT,
            BindFlags: D3D11_BIND_RENDER_TARGET.0 as u32,
            MiscFlags: misc,
            ..Default::default()
        };
        let mut texture = None;
        device.CreateTexture2D(&desc, None, Some(&mut texture))?;
        texture.ok_or(E_FAIL.into())
    }
}

/// Turns the picture of a rotated monitor the way it is seen.
// shortcut: needs a graphics card whose video processor rotates, as current ones do
struct Turner {
    context: ID3D11VideoContext,
    processor: ID3D11VideoProcessor,
    /// The picture as it comes from the monitor.
    raw: ID3D11Texture2D,
    input: ID3D11VideoProcessorInputView,
    output: ID3D11VideoProcessorOutputView,
}

impl Turner {
    unsafe fn new(device: &ID3D11Device, context: &ID3D11DeviceContext, upright: &ID3D11Texture2D, rotation: D3D11_VIDEO_PROCESSOR_ROTATION, (width, height): (u32, u32)) -> Result<Turner> {
        unsafe {
            // Half a turn keeps the sides where they are.
            let (from_width, from_height) = if rotation == D3D11_VIDEO_PROCESSOR_ROTATION_180 { (width, height) } else { (height, width) };
            let raw = texture(device, from_width, from_height, DXGI_FORMAT_B8G8R8A8_UNORM, 0)?;
            let video: ID3D11VideoDevice = device.cast()?;
            let context: ID3D11VideoContext = context.cast()?;
            let content = D3D11_VIDEO_PROCESSOR_CONTENT_DESC {
                InputFrameFormat: D3D11_VIDEO_FRAME_FORMAT_PROGRESSIVE,
                InputWidth: from_width,
                InputHeight: from_height,
                OutputWidth: width,
                OutputHeight: height,
                Usage: D3D11_VIDEO_USAGE_PLAYBACK_NORMAL,
                ..Default::default()
            };
            let enumerator = video.CreateVideoProcessorEnumerator(&content)?;
            let processor = video.CreateVideoProcessor(&enumerator, 0)?;
            context.VideoProcessorSetStreamRotation(&processor, 0, true, rotation);
            let (mut input, mut output) = (None, None);
            let desc = D3D11_VIDEO_PROCESSOR_INPUT_VIEW_DESC { ViewDimension: D3D11_VPIV_DIMENSION_TEXTURE2D, ..Default::default() };
            video.CreateVideoProcessorInputView(&raw, &enumerator, &desc, Some(&mut input))?;
            let desc = D3D11_VIDEO_PROCESSOR_OUTPUT_VIEW_DESC { ViewDimension: D3D11_VPOV_DIMENSION_TEXTURE2D, ..Default::default() };
            video.CreateVideoProcessorOutputView(upright, &enumerator, &desc, Some(&mut output))?;
            Ok(Turner { context, processor, raw, input: input.ok_or(E_FAIL)?, output: output.ok_or(E_FAIL)? })
        }
    }

    unsafe fn stand(&self, context: &ID3D11DeviceContext, desktop: &ID3D11Texture2D) -> Result<()> {
        unsafe {
            context.CopyResource(&self.raw, desktop);
            let mut stream = D3D11_VIDEO_PROCESSOR_STREAM { Enable: true.into(), pInputSurface: ManuallyDrop::new(Some(self.input.clone())), ..Default::default() };
            let done = self.context.VideoProcessorBlt(&self.processor, &self.output, 0, std::slice::from_ref(&stream));
            ManuallyDrop::drop(&mut stream.pInputSurface);
            done
        }
    }
}

/// Records until something that cannot be kept going fails, or the monitor changes size.
unsafe fn session(requests: &Receiver<Command>, heard: &[(Source, Heard)]) -> Result<()> {
    unsafe {
        let (adapter, output) = chosen(&config::current().monitor)?;
        // Where it is on the desktop: the pointer is placed from there.
        let origin = output.GetDesc()?.DesktopCoordinates;
        let (device, context) = device(&adapter)?;
        let mut duplication = Some(output.DuplicateOutput(&device)?);
        let first = duplication.as_ref().ok_or(E_FAIL)?.GetDesc();
        // The size as it is seen on the desktop.
        let (width, height) = ((origin.right - origin.left) as u32, (origin.bottom - origin.top) as u32);
        let settings = config::current();
        let fps = settings.fps;
        // What is recorded may be smaller than the screen: the video processor scales it.
        let (out_width, out_height) = settings.size(width, height);
        // Of two graphics cards the monitor's may not be able to compress: the main one then does it.
        let bridge = match compresses(&adapter, adapter.GetDesc1()?.AdapterLuid) {
            true => None,
            false => {
                let (other, _) = chosen("")?;
                Some((Bridge::new(&other, &device, out_width, out_height)?, other))
            }
        };
        let encoder = match &bridge {
            Some((bridge, other)) => encoder(other, &bridge.device, out_width, out_height, &settings)?,
            None => encoder(&adapter, &device, out_width, out_height, &settings)?,
        };
        let codec: ICodecAPI = encoder.cast()?;

        // Color conversion on the GPU: BGRA desktop -> NV12.
        let video: ID3D11VideoDevice = device.cast()?;
        let video_context: ID3D11VideoContext = context.cast()?;
        let content = D3D11_VIDEO_PROCESSOR_CONTENT_DESC {
            InputFrameFormat: D3D11_VIDEO_FRAME_FORMAT_PROGRESSIVE,
            InputWidth: width,
            InputHeight: height,
            OutputWidth: out_width,
            OutputHeight: out_height,
            Usage: D3D11_VIDEO_USAGE_PLAYBACK_NORMAL,
            ..Default::default()
        };
        let enumerator = video.CreateVideoProcessorEnumerator(&content)?;
        let processor = video.CreateVideoProcessor(&enumerator, 0)?;
        // The same colors the file declares: full range RGB in, limited range BT.709 out.
        let colors: ID3D11VideoContext1 = context.cast()?;
        colors.VideoProcessorSetStreamColorSpace1(&processor, 0, DXGI_COLOR_SPACE_RGB_FULL_G22_NONE_P709);
        colors.VideoProcessorSetOutputColorSpace1(&processor, DXGI_COLOR_SPACE_YCBCR_STUDIO_G22_LEFT_P709);
        // The latest desktop picture: repeated while nothing changes.
        let last = texture(&device, width, height, DXGI_FORMAT_B8G8R8A8_UNORM, 0)?;
        // The same with the pointer on top, which GDI draws on a small square.
        let composed = texture(&device, width, height, DXGI_FORMAT_B8G8R8A8_UNORM, 0)?;
        let patch = texture(&device, pointer::PATCH, pointer::PATCH, DXGI_FORMAT_B8G8R8A8_UNORM, D3D11_RESOURCE_MISC_GDI_COMPATIBLE.0 as u32)?;
        let mut view = None;
        let in_desc = D3D11_VIDEO_PROCESSOR_INPUT_VIEW_DESC { ViewDimension: D3D11_VPIV_DIMENSION_TEXTURE2D, ..Default::default() };
        video.CreateVideoProcessorInputView(&composed, &enumerator, &in_desc, Some(&mut view))?;
        let view = view.ok_or(E_FAIL)?;
        let turn = match first.Rotation {
            DXGI_MODE_ROTATION_ROTATE90 => Some(D3D11_VIDEO_PROCESSOR_ROTATION_90),
            DXGI_MODE_ROTATION_ROTATE180 => Some(D3D11_VIDEO_PROCESSOR_ROTATION_180),
            DXGI_MODE_ROTATION_ROTATE270 => Some(D3D11_VIDEO_PROCESSOR_ROTATION_270),
            _ => None,
        };
        let turner = match turn {
            Some(rotation) => Some(Turner::new(&device, &context, &last, rotation, (width, height))?),
            None => None,
        };
        // shortcut: a fixed round of textures, assumes the encoder never holds 8 frames; track samples if clips show repeats
        let mut pool = Vec::new();
        for _ in 0..8 {
            let t = texture(&device, out_width, out_height, DXGI_FORMAT_NV12, 0)?;
            let mut v = None;
            let out_desc = D3D11_VIDEO_PROCESSOR_OUTPUT_VIEW_DESC { ViewDimension: D3D11_VPOV_DIMENSION_TEXTURE2D, ..Default::default() };
            video.CreateVideoProcessorOutputView(&t, &enumerator, &out_desc, Some(&mut v))?;
            pool.push((t, v.ok_or(E_FAIL)?));
        }

        let events: IMFMediaEventGenerator = encoder.cast()?;
        encoder.ProcessMessage(MFT_MESSAGE_NOTIFY_BEGIN_STREAMING, 0)?;
        encoder.ProcessMessage(MFT_MESSAGE_NOTIFY_START_OF_STREAM, 0)?;

        let (start, epoch) = (Instant::now(), audio::now());
        let mut ring: VecDeque<Packet> = VecDeque::new();
        let (mut fed, mut slot) = (0usize, 0i64);
        // Frames the encoder is waiting for, whether the screen changed, and when one was last sent.
        let (mut wanted, mut dirty, mut sent) = (0u32, true, 0i64);
        let mut drawn = None;
        let mut recording: Option<Recording> = None;
        let mut force_key = false;
        loop {
            slot += 1;
            let due = Duration::from_nanos(slot as u64 * 1_000_000_000 / fps as u64);
            // While the encoder has not asked for the next frame, stay attentive: it asks a moment after
            // its output is taken, and looking only once a frame fed it every other one.
            loop {
                take_events(&events, &encoder, &mut ring, &mut wanted)?;
                let left = due.saturating_sub(start.elapsed());
                if left.is_zero() {
                    break;
                }
                std::thread::sleep(if wanted == 0 { left.min(Duration::from_millis(2)) } else { left });
            }
            // Late by more than a frame: skip slots so timestamps stay on the wall clock.
            slot = slot.max((start.elapsed().as_nanos() * fps as u128 / 1_000_000_000) as i64);
            let time = epoch + slot * SECOND / fps as i64;
            // A recording is not cut short by a change in the settings: that waits for it to end.
            if recording.is_none() && slot % fps as i64 == 0 && !config::current().records_like(&settings) {
                return Ok(());
            }

            // Lost on lock screens and full screen switches: ask again, keeping what is in memory.
            if duplication.is_none() && slot % (fps as i64 / 4) == 0 {
                duplication = output.DuplicateOutput(&device).ok();
                if let Some(d) = &duplication {
                    let now = d.GetDesc();
                    if (now.ModeDesc.Width, now.ModeDesc.Height, now.Rotation) != (first.ModeDesc.Width, first.ModeDesc.Height, first.Rotation) {
                        return Ok(());
                    }
                }
            }
            if let Some(d) = &duplication {
                let (mut info, mut resource) = (DXGI_OUTDUPL_FRAME_INFO::default(), None);
                match d.AcquireNextFrame(0, &mut info, &mut resource) {
                    Ok(()) => {
                        if info.LastPresentTime != 0 {
                            let desktop: ID3D11Texture2D = resource.ok_or(E_FAIL)?.cast()?;
                            match &turner {
                                Some(turner) => turner.stand(&context, &desktop)?,
                                None => context.CopyResource(&last, &desktop),
                            }
                            dirty = true;
                        }
                        if d.ReleaseFrame().is_err() {
                            duplication = None;
                        }
                    }
                    Err(e) if e.code() == DXGI_ERROR_WAIT_TIMEOUT => {}
                    Err(_) => duplication = None,
                }
            }
            // A new size needs a new session; this is how a lost output reports it too.
            if slot % fps as i64 == 0 {
                let at = output.GetDesc()?.DesktopCoordinates;
                if (at.right - at.left, at.bottom - at.top) != (width as i32, height as i32) || (at.left, at.top) != (origin.left, origin.top) {
                    return Ok(());
                }
            }

            let shown = config::current().cursor.then(pointer::current).flatten().map(|p| p.from(origin.left, origin.top));
            dirty |= shown != drawn;

            // A still screen is not compressed again and again: one frame a second keeps the clip whole.
            if wanted > 0 && (dirty || time - sent >= SECOND) {
                context.CopyResource(&composed, &last);
                if let Some(shown) = shown {
                    // Some cursors cannot be drawn: the frame goes without it.
                    let _ = pointer::draw(&context, &composed, &patch, shown, width, height);
                }
                drawn = shown;
                let (nv12, out_view) = &pool[fed % pool.len()];
                let mut stream = D3D11_VIDEO_PROCESSOR_STREAM {
                    Enable: true.into(),
                    pInputSurface: ManuallyDrop::new(Some(view.clone())),
                    ..Default::default()
                };
                let blit = video_context.VideoProcessorBlt(&processor, out_view, 0, std::slice::from_ref(&stream));
                ManuallyDrop::drop(&mut stream.pInputSurface);
                blit?;
                let nv12 = match &bridge {
                    Some((bridge, _)) => bridge.carry(&context, nv12, fed)?,
                    None => nv12,
                };

                // Keyframes by time, not by count: the ring is cut at them.
                if time / SECOND != sent / SECOND || std::mem::take(&mut force_key) {
                    codec.SetValue(&CODECAPI_AVEncVideoForceKeyFrame, &VARIANT::from(1u32))?;
                }
                let sample = MFCreateSample()?;
                sample.AddBuffer(&MFCreateDXGISurfaceBuffer(&ID3D11Texture2D::IID, nv12, 0, false)?)?;
                sample.SetSampleTime(time)?;
                sample.SetSampleDuration(SECOND / fps as i64)?;
                encoder.ProcessInput(0, &sample, 0)?;
                fed += 1;
                wanted -= 1;
                dirty = false;
                sent = time;
            }

            if let Some(one) = &mut recording {
                let done = one
                    .pictures(&ring, || encoder.GetOutputCurrentType(0))
                    // The sound runs a second behind: what plays now has not all arrived.
                    .and_then(|()| if slot % fps as i64 == 0 { one.sound(audio::now() - SECOND) } else { Ok(()) });
                if let Err(e) = done {
                    one.failed = Some(e);
                    recording = None;
                }
            }

            match requests.try_recv() {
                // A snapshot goes to another thread, recording continues.
                Ok(Command::Save(path, seconds)) => {
                    let format = Shared(encoder.GetOutputCurrentType(0)?);
                    // Only the length asked for: the ring may hold more.
                    let from = ring.back().map_or(0, |p| p.time) - i64::from(seconds) * SECOND;
                    let skip = ring.iter().rposition(|p| p.key && p.time <= from).unwrap_or(0);
                    let clip: Vec<Packet> = ring.iter().skip(skip).cloned().collect();
                    let now = config::current();
                    let sound: Vec<save::Sound> = heard
                        .iter()
                        .filter_map(|(source, ring)| {
                            let volume = if *source == Source::Mic { now.mic_volume } else { 100 };
                            let on = if *source == Source::Mic { now.mic } else { now.audio };
                            let chunks: Vec<audio::Chunk> = ring.lock().unwrap_or_else(|e| e.into_inner()).iter().cloned().collect();
                            // Discord is a source only when something of it was heard.
                            (on && (*source != Source::Voice || !chunks.is_empty())).then_some(save::Sound { name: name_of(*source), chunks, volume })
                        })
                        .collect();
                    let end = time + SECOND / fps as i64;
                    std::thread::spawn(move || {
                        let format = format;
                        let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
                        crate::saved(save::write(&path, &format.0, &clip, end, &sound).map(|()| path));
                    });
                }
                Ok(Command::Record(path)) if recording.is_none() => {
                    let now = config::current();
                    let heard = heard
                        .iter()
                        .filter(|(source, _)| match source {
                            Source::Pc => now.audio,
                            Source::Voice => now.audio && now.tracks && audio::discord().is_some(),
                            Source::Mic => now.mic,
                        })
                        .map(|(source, ring)| (*source, ring.clone()))
                        .collect();
                    force_key = true;
                    dirty = true;
                    recording = Some(Recording { path, heard, writer: None, start: 0, pending: None, sound_to: 0, asked: ring.back().map_or(0, |p| p.time), paused: false, cut: None, failed: None });
                }
                Ok(Command::Pause(hold)) => {
                    if let Some(one) = &mut recording {
                        let done = match (hold, one.paused) {
                            (true, false) => one.pause(SECOND / fps as i64),
                            (false, true) => {
                                (force_key, dirty) = (true, true);
                                one.resume(time)
                            }
                            _ => Ok(()),
                        };
                        if let Err(e) = done {
                            one.failed = Some(e);
                            recording = None;
                        }
                    }
                }
                Ok(Command::Stop) => recording = None,
                _ => {}
            }
        }
    }
}

/// Stores what the encoder finished and counts the frames it asks for, without waiting.
unsafe fn take_events(events: &IMFMediaEventGenerator, encoder: &IMFTransform, ring: &mut VecDeque<Packet>, wanted: &mut u32) -> Result<()> {
    unsafe {
        loop {
            let event = match events.GetEvent(MF_EVENT_FLAG_NO_WAIT) {
                Ok(event) => event,
                Err(e) if e.code() == MF_E_NO_EVENTS_AVAILABLE => return Ok(()),
                Err(e) => return Err(e),
            };
            let kind = event.GetType()? as i32;
            if kind == METransformNeedInput.0 {
                *wanted += 1;
            } else if kind == METransformHaveOutput.0 {
                if let Some(packet) = output_packet(encoder)? {
                    ring.push_back(packet);
                    trim(ring, i64::from(config::current().keep()) * SECOND);
                }
            }
        }
    }
}

/// The frame the encoder finished, if it was one and not a change of format.
unsafe fn output_packet(encoder: &IMFTransform) -> Result<Option<Packet>> {
    unsafe {
        let mut out = [MFT_OUTPUT_DATA_BUFFER::default()];
        let mut status = 0;
        let result = encoder.ProcessOutput(0, &mut out, &mut status);
        let sample = ManuallyDrop::take(&mut out[0].pSample);
        drop(ManuallyDrop::take(&mut out[0].pEvents));
        match result {
            Ok(()) => {
                let sample = sample.ok_or(E_FAIL)?;
                let buffer = sample.ConvertToContiguousBuffer()?;
                let (mut data, mut len) = (std::ptr::null_mut(), 0);
                buffer.Lock(&mut data, None, Some(&mut len))?;
                let bytes: Arc<[u8]> = std::slice::from_raw_parts(data, len as usize).into();
                buffer.Unlock()?;
                Ok(Some(Packet {
                    data: bytes,
                    time: sample.GetSampleTime()?,
                    key: sample.GetUINT32(&MFSampleExtension_CleanPoint).unwrap_or(0) != 0,
                }))
            }
            Err(e) if e.code() == MF_E_TRANSFORM_STREAM_CHANGE => {
                encoder.SetOutputType(0, &encoder.GetOutputAvailableType(0, 0)?, 0)?;
                Ok(None)
            }
            Err(e) => Err(e),
        }
    }
}

/// Records for as long as the program runs, starting over when a session ends.
pub fn run(requests: Receiver<Command>) {
    unsafe {
        if let Err(e) = CoInitializeEx(None, COINIT_MULTITHREADED).ok().and_then(|()| MFStartup(MF_VERSION, MFSTARTUP_FULL)) {
            log::note("ERROR", &format!("Media Foundation did not start: {:#010x}", e.code().0));
            return;
        }
        let heard = [Source::Pc, Source::Voice, Source::Mic].map(|source| (source, Heard::default()));
        for (source, ring) in &heard {
            let (source, ring) = (*source, ring.clone());
            std::thread::spawn(move || audio::listen(ring, source));
        }
        let mut last = 0;
        loop {
            if let Err(e) = session(&requests, &heard) {
                // While locked it fails every second: log each reason once.
                if e.code().0 != last {
                    last = e.code().0;
                    log::note("WARN", &format!("recording stopped: {last:#010x}"));
                }
                // Nothing is being recorded: a request now has nothing to save.
                match requests.try_recv() {
                    Ok(Command::Save(..)) => crate::saved(Err(e)),
                    Ok(Command::Record(_)) => crate::recorded(Err(e)),
                    _ => {}
                }
            }
            std::thread::sleep(Duration::from_secs(1));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn trim_keeps_at_least_the_wanted_span_from_a_keyframe() {
        let mut ring: VecDeque<Packet> = (0..100).map(|i| Packet { data: Vec::new().into(), time: i, key: i % 10 == 0 }).collect();
        trim(&mut ring, 30);
        assert!(ring[0].key);
        assert_eq!(ring[0].time, 60);
    }
}

#[cfg(test)]
mod label_tests {
    use super::*;

    #[test]
    fn monitors_go_by_their_name_and_twins_get_a_number() {
        let screen = |title: &str| Screen { name: String::new(), title: title.into(), width: 2, height: 1, main: false };
        let found = labels(&[screen("LG"), screen(""), screen("Dell"), screen("Dell")]);
        assert_eq!(found[0], "LG (2 x 1)");
        assert!(found[1].ends_with(" 2 (2 x 1)"));
        assert!(found[2].starts_with("Dell, ") && found[2] != found[3]);
    }
}
