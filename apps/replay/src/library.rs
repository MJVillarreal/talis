//! The clips on disk and the page that shows them. Thumbnails and durations are the ones Windows already makes.

use std::{
    collections::{HashMap, HashSet},
    os::windows::fs::OpenOptionsExt as _,
    path::{Path, PathBuf},
    sync::Arc,
    time::{Instant, SystemTime},
};

use gpui::{AppContext as _, ClickEvent, Context, Div, Empty, Entity, MouseDownEvent, MouseUpEvent, Subscription, FontWeight, MouseButton, ObjectFit, RenderImage, Role, Stateful, StyledImage as _, PathBuilder, Window, canvas, div, img, point, prelude::*, px, rgb, uniform_list};
use gpui_component::{
    Sizable as _,
    input::{Input, InputEvent, InputState},
    spinner::Spinner,
};
use talis_shared::{
    controls::animated,
    i18n::{tr, trf},
    log,
    modal::{pill, popup},
    theme::{self, Lucide, Palette, lucide},
};
use windows::Win32::{
    Foundation::{PROPERTYKEY, SIZE},
    Graphics::Gdi::*,
    System::Com::*,
    UI::{Shell::*, WindowsAndMessaging::*},
};
use windows::core::{GUID, HSTRING, PCWSTR};

use crate::export;
use crate::save;
use crate::select::{Picked, Sweeping};
use crate::settings::{Settings, tell_recorder};
use crate::{HELD, HOTKEY, HOTKEY_RECORD, IDLE, ROLLING, WM_PAUSE};
use crate::trim::Trim;

/// Seconds the menu of a clip takes to come and go.
const MENU: f32 = 0.16;
/// The narrowest a card gets: they widen to share what is left of the row.
pub const CARD: f32 = 272.0;
/// The margin at each side of the grid.
pub const SIDE: f32 = 20.0;
/// The size thumbnails are asked at, for the widest cards.
const PICTURE: (u32, u32) = (384, 216);
pub const GAP: f32 = 12.0;
const DETAILS: f32 = 52.0;
/// The height of the picture of a card `card` wide.
fn picture_height(card: f32) -> f32 {
    (card * 9.0 / 16.0).round()
}

/// From the top of one row of cards to the next.
pub fn row_height(card: f32) -> f32 {
    picture_height(card) + 6.0 + DETAILS + GAP
}

/// How many cards go in a row of a window `width` wide, and how wide each is to fill it.
fn fit(width: f32) -> (usize, f32) {
    let room = width - 2.0 * SIDE;
    let columns = (((room + GAP) / (CARD + GAP)) as usize).max(1);
    (columns, ((room - (columns - 1) as f32 * GAP) / columns as f32).floor())
}
// The times of a deleted row in Talis Files.
const SLIDE: f32 = 0.22;
const COLLAPSE: f32 = 0.18;
/// System.Media.Duration, in 100 ns.
const DURATION: PROPERTYKEY = PROPERTYKEY { fmtid: GUID::from_u128(0x64440490_4c8b_11d1_8b70_080036b11a03), pid: 3 };

#[derive(Clone, PartialEq)]
pub struct Clip {
    pub path: PathBuf,
    pub name: String,
    pub bytes: u64,
    /// The folder it is in, when it is not the clips folder itself.
    pub game: Option<String>,
    /// Someone is still writing it.
    pub writing: bool,
    changed: SystemTime,
}

/// What takes a moment to get, read after the list shows.
#[derive(Clone, Default)]
pub struct Info {
    picture: Option<Arc<RenderImage>>,
    seconds: u64,
    /// The sources kept apart in the file.
    sources: Vec<String>,
}

pub struct Shown {
    pub clip: PathBuf,
    /// When it came up, or started to leave.
    pub since: Instant,
    pub closing: bool,
}

impl Shown {
    /// From 0 to 1 in `seconds`; already there without animations.
    fn progress(&self, seconds: f32) -> f32 {
        if animated() { (self.since.elapsed().as_secs_f32() / seconds).min(1.0) } else { 1.0 }
    }
}

#[derive(Default)]
pub struct Library {
    pub clips: Vec<Clip>,
    pub info: HashMap<PathBuf, Info>,
    pub loading: bool,
    /// The clip whose delete button was pressed once.
    /// The clip whose removal is being confirmed.
    pub asking: Option<Shown>,
    /// The clip whose menu is open.
    pub menu: Option<Shown>,
    /// The clip being cut.
    pub trim: Option<Trim>,
    /// The clip whose name is being typed.
    pub renaming: Option<(PathBuf, Entity<InputState>, Subscription)>,
    /// A clip that could not take the name typed.
    not_renamed: Option<PathBuf>,
    /// The clip whose sources are being chosen, and which stay.
    pub mixing: Option<(PathBuf, Vec<bool>)>,
    /// The clip being made small for Discord.
    exporting: Option<PathBuf>,
    /// How the last export went: the clip, and whether its copy is on the clipboard.
    exported: Option<(PathBuf, bool)>,
    /// The clips on their way out, before going to the Recycle Bin.
    pub leaving: Option<(Vec<PathBuf>, Instant)>,
    /// What the question on screen would remove.
    pub doomed: Vec<PathBuf>,
    pub picked: Picked,
    /// The clips that appeared with the window open.
    pub arriving: Option<(Vec<PathBuf>, Instant)>,
}

/// The videos in `folder` and in the folders right inside it, newest first.
pub fn scan(folder: &Path) -> Vec<Clip> {
    fn add(folder: &Path, deeper: bool, to: &mut Vec<Clip>) {
        for entry in std::fs::read_dir(folder).into_iter().flatten().flatten() {
            let path = entry.path();
            let Ok(data) = entry.metadata() else { continue };
            if data.is_dir() && deeper {
                add(&path, false, to);
            } else if path.extension().is_some_and(|e| e.eq_ignore_ascii_case("mp4")) {
                let name = path.file_stem().unwrap_or_default().to_string_lossy().into_owned();
                let changed = data.modified().unwrap_or(SystemTime::UNIX_EPOCH);
                // `deeper` is only true in the clips folder itself.
                let game = (!deeper).then(|| folder.file_name().unwrap_or_default().to_string_lossy().into_owned());
                let writing = writing(&path);
                to.push(Clip { path, name, bytes: data.len(), game, writing, changed });
            }
        }
    }
    let mut clips = Vec::new();
    add(folder, true, &mut clips);
    clips.sort_by(|a, b| b.changed.cmp(&a.changed).then_with(|| b.name.cmp(&a.name)));
    clips
}

/// Asking not to share it with writers fails while one has it open.
fn writing(path: &Path) -> bool {
    const FILE_SHARE_READ: u32 = 1;
    std::fs::OpenOptions::new().read(true).share_mode(FILE_SHARE_READ).open(path).is_err_and(|e| e.raw_os_error() == Some(32))
}

/// The clips to remove, oldest first, so that all of them weigh `limit` bytes or less. Only those the program
/// named itself: a renamed one was kept on purpose, and the folder may hold other people's videos. Never the newest.
pub fn over_limit(clips: &[Clip], limit: u64) -> Vec<PathBuf> {
    let mut total: u64 = clips.iter().map(|c| c.bytes).sum();
    let mut out = Vec::new();
    for clip in clips.iter().skip(1).rev() {
        if total <= limit {
            break;
        }
        if clip.name.starts_with("Replay ") && !clip.writing {
            total -= clip.bytes;
            out.push(clip.path.clone());
        }
    }
    out
}

/// Gives the file the name typed, without what a file name cannot hold. Never over another.
fn rename(path: &Path, typed: &str) -> std::io::Result<PathBuf> {
    let clean: String = typed.chars().filter(|c| !c.is_control() && !r#"<>:"/\|?*"#.contains(*c)).take(120).collect();
    let clean = clean.trim().trim_end_matches('.').trim();
    if clean.is_empty() {
        return Err(std::io::ErrorKind::InvalidInput.into());
    }
    let to = path.with_file_name(format!("{clean}.mp4"));
    // A change of capitals only is the same file.
    if to.exists() && !to.to_string_lossy().eq_ignore_ascii_case(&path.to_string_lossy()) {
        return Err(std::io::ErrorKind::AlreadyExists.into());
    }
    std::fs::rename(path, &to)?;
    Ok(to)
}

/// A clip with the name the program gave it goes without the word in front.
fn shown_name(name: &str) -> &str {
    name.strip_prefix("Replay ").unwrap_or(name)
}

/// Every word of the search is somewhere in the name, ignoring case.
pub fn matches(name: &str, search: &str) -> bool {
    let name = name.to_lowercase();
    search.to_lowercase().split_whitespace().all(|word| name.contains(word))
}

/// How far the card at `from` is from there when `share` of the way to the place `to`.
fn shift(from: usize, to: usize, columns: usize, card: f32, share: f32) -> (f32, f32) {
    let place = |i: usize| ((i % columns) as f32 * (card + GAP), (i / columns) as f32 * row_height(card));
    ((place(to).0 - place(from).0) * share, (place(to).1 - place(from).1) * share)
}

fn smooth(t: f32) -> f32 {
    let t = t.clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

/// Where each card is drawn while something comes or goes.
#[derive(Clone, Default)]
struct Motion {
    /// Places of the clips leaving, in order, and seconds since they did.
    leaving: Option<(Vec<usize>, f32)>,
    /// How many came in at the top, and seconds since.
    arriving: Option<(usize, f32)>,
    width: f32,
    card: f32,
}

impl Motion {
    /// Offset and opacity of the card at `index`.
    fn of(&self, index: usize, columns: usize) -> (f32, f32, f32) {
        if let Some((gone, t)) = &self.leaving {
            let t = *t;
            let before = gone.partition_point(|&g| g < index);
            if gone.get(before) == Some(&index) {
                // It leaves accelerating.
                let out = (t / SLIDE).min(1.0);
                return (out * out * self.width, 0.0, 1.0 - out);
            }
            if before > 0 {
                let (x, y) = shift(index, index - before, columns, self.card, smooth((t - SLIDE) / COLLAPSE));
                return (x, y, 1.0);
            }
        }
        if let Some((new, t)) = self.arriving {
            if index < new {
                // The reverse: first the others make room, then it comes in from the left.
                let left = 1.0 - ((t - COLLAPSE) / SLIDE).clamp(0.0, 1.0);
                return (-left * left * self.width, 0.0, 1.0 - left);
            }
            let (x, y) = shift(index, index - new, columns, self.card, 1.0 - smooth(t / COLLAPSE));
            return (x, y, 1.0);
        }
        (0.0, 0.0, 1.0)
    }
}

fn length(seconds: u64) -> String {
    format!("{}:{:02}", seconds / 60, seconds % 60)
}

unsafe fn picture(item: &IShellItem2) -> Option<Arc<RenderImage>> {
    unsafe {
        let factory: IShellItemImageFactory = windows::core::Interface::cast(item).ok()?;
        let bitmap = factory.GetImage(SIZE { cx: PICTURE.0 as i32, cy: PICTURE.1 as i32 }, SIIGBF_RESIZETOFIT | SIIGBF_THUMBNAILONLY).ok()?;
        let mut size = BITMAP::default();
        GetObjectW(bitmap.into(), size_of::<BITMAP>() as i32, Some(&mut size as *mut _ as *mut _));
        let (width, height) = (size.bmWidth.max(1), size.bmHeight.abs().max(1));
        let mut info = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: width,
                biHeight: -height, // top down
                biPlanes: 1,
                biBitCount: 32,
                ..Default::default()
            },
            ..Default::default()
        };
        let mut pixels = vec![0u8; (width * height * 4) as usize];
        let dc = CreateCompatibleDC(None);
        let lines = GetDIBits(dc, bitmap, 0, height as u32, Some(pixels.as_mut_ptr().cast()), &mut info, DIB_RGB_COLORS);
        let _ = DeleteDC(dc);
        let _ = DeleteObject(bitmap.into());
        if lines == 0 {
            return None;
        }
        // Already BGRA, which is what is drawn; a video has no transparency.
        pixels.chunks_exact_mut(4).for_each(|p| p[3] = 255);
        let frame = image::Frame::new(image::RgbaImage::from_raw(width as u32, height as u32, pixels)?);
        Some(Arc::new(RenderImage::new(vec![frame])))
    }
}

/// Picture and duration of one clip. Call off the window thread.
pub fn read(path: &Path) -> Info {
    unsafe {
        let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
        let Ok(item) = SHCreateItemFromParsingName::<_, _, IShellItem2>(&HSTRING::from(path), None) else { return Info::default() };
        Info { picture: picture(&item), seconds: item.GetUInt64(&DURATION).unwrap_or(0) / 10_000_000, sources: save::sources(path) }
    }
}

pub fn open(path: &Path) {
    // The default action: the person's player, or their file manager for a folder.
    unsafe { ShellExecuteW(None, PCWSTR::null(), &HSTRING::from(path), None, None, SW_SHOWNORMAL) };
}

/// To the Recycle Bin, never for good.
pub fn recycle(path: &Path) -> bool {
    // The list of files ends with two zeros.
    let from: Vec<u16> = path.as_os_str().to_string_lossy().encode_utf16().chain([0, 0]).collect();
    let mut operation = SHFILEOPSTRUCTW {
        wFunc: FO_DELETE,
        pFrom: PCWSTR(from.as_ptr()),
        fFlags: (FOF_ALLOWUNDO.0 | FOF_NOCONFIRMATION.0 | FOF_WANTNUKEWARNING.0) as u16,
        ..Default::default()
    };
    unsafe { SHFileOperationW(&mut operation) == 0 && !operation.fAnyOperationsAborted.as_bool() }
}

/// The drawings of the recording buttons, filled in: Lucide only has their outlines.
fn filled(icon: Lucide, ink: u32) -> Div {
    let block = |width: f32, height: f32, round: f32| div().w(px(width)).h(px(height)).rounded(px(round)).bg(rgb(ink));
    let slot = div().flex().flex_none().items_center().justify_center().gap(px(3.0)).size(px(15.0));
    // Triangles on a 15 px square: the rewind of the program's icon, and play.
    let triangles: &'static [[(f32, f32); 3]] = match icon {
        Lucide::Rewind => &[[(0.0, 7.5), (7.0, 2.5), (7.0, 12.5)], [(8.0, 7.5), (15.0, 2.5), (15.0, 12.5)]],
        Lucide::Play => &[[(3.0, 1.5), (13.5, 7.5), (3.0, 13.5)]],
        Lucide::Pause => return slot.child(block(4.0, 12.0, 1.0)).child(block(4.0, 12.0, 1.0)),
        Lucide::Circle => return slot.child(block(13.0, 13.0, 6.5)),
        _ => return slot.child(block(12.0, 12.0, 2.0)),
    };
    let drawing = canvas(
        |_, _, _| (),
        move |bounds, _, window, _| {
            for corners in triangles {
                let mut path = PathBuilder::fill();
                let at = |(x, y): (f32, f32)| bounds.origin + point(px(x), px(y));
                path.move_to(at(corners[0]));
                path.line_to(at(corners[1]));
                path.line_to(at(corners[2]));
                path.close();
                if let Ok(path) = path.build() {
                    window.paint_path(path, rgb(ink));
                }
            }
        },
    )
    .size_full();
    slot.child(drawing)
}

impl Settings {
    fn action(&self, id: (&'static str, usize), icon: Lucide, label: &'static str, destructive: bool, p: &Palette) -> Stateful<Div> {
        let (over, ink) = if destructive { (p.danger_fill, p.on_accent) } else { (p.hover, p.text) };
        lucide(icon, 15.0)
            .id(id)
            .role(Role::Button)
            .aria_label(label)
            .flex()
            .flex_none()
            .items_center()
            .justify_center()
            .size(px(28.0))
            .rounded(px(theme::round(8.0)))
            .hover(move |s| s.bg(rgb(over)).text_color(rgb(ink)))
            .cursor_pointer()
    }

    /// Saving what just happened and recording, asked of the program that does both.
    fn recorder_buttons(&self, p: &Palette, cx: &mut Context<Self>) -> Vec<Stateful<Div>> {
        let Some(state) = self.recording else { return Vec::new() };
        let button = |id: &'static str, icon: Lucide, label: String, ink: u32| {
            let hover = p.hover;
            div()
                .id(id)
                .role(Role::Button)
                .aria_label(label.clone())
                .flex()
                .flex_none()
                .items_center()
                .gap(px(8.0))
                .h(px(34.0))
                .px(px(12.0))
                .rounded(px(theme::round(8.0)))
                .bg(rgb(p.field))
                .hover(move |s| s.bg(rgb(hover)))
                .cursor_pointer()
                .child(filled(icon, ink))
                .child(label)
        };
        let seconds = self.config.seconds;
        let last = if seconds < 60 { format!("{seconds} s") } else { format!("{} min", seconds / 60) };
        let mut buttons = vec![
            button("clip-now", Lucide::Rewind, trf!("Save last {last}", "Guardar últimos {last}"), p.accent_text)
                .on_click(cx.listener(|_, _, _, _| tell_recorder(WM_HOTKEY, HOTKEY))),
        ];
        if state == IDLE {
            buttons.push(button("record", Lucide::Circle, tr("Record", "Grabar").to_owned(), p.danger).on_click(cx.listener(|_, _, _, _| tell_recorder(WM_HOTKEY, HOTKEY_RECORD))));
        } else {
            let (icon, label) = if state == HELD { (Lucide::Play, tr("Resume", "Reanudar")) } else { (Lucide::Pause, tr("Pause", "Pausar")) };
            buttons.push(button("pause", icon, label.to_owned(), p.text).on_click(cx.listener(|_, _, _, _| tell_recorder(WM_PAUSE, 0))));
            buttons.push(button("stop", Lucide::Square, tr("Finish", "Finalizar").to_owned(), p.danger).on_click(cx.listener(|_, _, _, _| tell_recorder(WM_HOTKEY, HOTKEY_RECORD))));
        }
        buttons
    }

    fn start_rename(&mut self, clip: PathBuf, window: &mut Window, cx: &mut Context<Self>) {
        let name = shown_name(&clip.file_stem().unwrap_or_default().to_string_lossy()).to_owned();
        let end = name.len();
        let input = cx.new(|cx| InputState::new(window, cx).default_value(name));
        input.update(cx, |input, cx| {
            input.focus(window, cx);
            input.set_selected_range(end..end, cx);
        });
        let done = cx.subscribe(&input, |this, _, event: &InputEvent, cx| {
            if matches!(event, InputEvent::PressEnter { .. } | InputEvent::Blur) {
                this.finish_rename(cx);
            }
        });
        self.library.not_renamed = None;
        self.library.renaming = Some((clip, input, done));
        cx.notify();
    }

    fn finish_rename(&mut self, cx: &mut Context<Self>) {
        let Some((from, input, _)) = self.library.renaming.take() else { return };
        let typed = input.read(cx).value().to_string();
        // Left as it was shown: the file keeps its whole name.
        if typed == shown_name(&from.file_stem().unwrap_or_default().to_string_lossy()) {
            return cx.notify();
        }
        match rename(&from, &typed) {
            // Moved on the list too, so that it does not come in as a new one.
            Ok(to) => {
                if let Some(clip) = self.library.clips.iter_mut().find(|c| c.path == from) {
                    clip.name = to.file_stem().unwrap_or_default().to_string_lossy().into_owned();
                    clip.path = to.clone();
                }
                if let Some(info) = self.library.info.remove(&from) {
                    self.library.info.insert(to, info);
                }
            }
            Err(_) => self.library.not_renamed = Some(from),
        }
        cx.notify();
    }

    /// Sends to the Recycle Bin what finished leaving. Only then, as in Talis Files: recycling while the
    /// card moves halves the frame rate.
    fn finish_leaving(&mut self) {
        if let Some((paths, _)) = self.library.leaving.take() {
            let gone: HashSet<PathBuf> = paths.into_iter().filter(|p| recycle(p)).collect();
            self.library.clips.retain(|c| !gone.contains(&c.path));
        }
    }

    /// Opens the menu of a clip, or closes it if it is the one open.
    fn toggle_menu(&mut self, clip: PathBuf, cx: &mut Context<Self>) {
        if self.library.menu.as_ref().is_some_and(|m| m.clip == clip && !m.closing) {
            self.close_menu(cx);
        } else {
            self.library.menu = Some(Shown { clip, since: Instant::now(), closing: false });
            cx.notify();
        }
    }

    /// Starts the menu on its way out; false if none was open.
    pub fn close_menu(&mut self, cx: &mut Context<Self>) -> bool {
        let Some(menu) = self.library.menu.as_mut().filter(|m| !m.closing) else { return false };
        (menu.since, menu.closing) = (Instant::now(), true);
        cx.notify();
        true
    }

    /// The rest of what can be done with a clip. It comes up from the three dots, over the card.
    fn menu(&self, index: usize, menu: &Shown, seconds: u64, sources: usize, p: &Palette, cx: &mut Context<Self>) -> Div {
        type Choose = fn(&mut Settings, PathBuf, u64, usize, &mut Context<Settings>);
        const RISE: f32 = 10.0;
        let t = menu.progress(MENU);
        // It slows down as it arrives and speeds up as it leaves.
        let away = if menu.closing { t * t } else { (1.0 - t).powi(3) };
        let mut choices: Vec<(Lucide, &'static str, bool, Choose)> = Vec::new();
        if seconds > 0 {
            choices.push((Lucide::Scissors, tr("Cut", "Recortar"), false, |this, clip, seconds, _, cx| this.start_trim(clip, seconds, cx)));
        }
        choices.push((Lucide::Send, tr("Copy for Discord", "Copiar para Discord"), false, |this, clip, _, _, cx| this.export(clip, cx)));
        if sources > 1 {
            choices.push((Lucide::SlidersVertical, tr("Edit audio", "Editar audio"), false, |this, clip, _, sources, cx| {
                this.library.mixing = match this.library.mixing.take() {
                    Some((of, _)) if of == clip => None,
                    _ => Some((clip, vec![true; sources])),
                };
                cx.notify();
            }));
        }
        choices.push((Lucide::Trash2, tr("Delete", "Eliminar"), true, |this, clip, _, _, cx| {
            this.library.doomed = vec![clip.clone()];
            this.library.asking = Some(Shown { clip, since: Instant::now(), closing: false });
            cx.notify();
        }));
        let rows = choices.into_iter().enumerate().map(|(i, (icon, label, destructive, run))| {
            let (over, ink) = if destructive { (p.danger_fill, p.on_accent) } else { (p.hover, p.text) };
            let clip = menu.clip.clone();
            div()
                .id(("choice", index * 8 + i))
                .role(Role::Button)
                .aria_label(label)
                .flex()
                .items_center()
                .gap(px(12.0))
                .h(px(30.0))
                .px(px(10.0))
                .rounded(px(theme::round(7.0)))
                .when(destructive, |d| d.text_color(rgb(p.danger)))
                .hover(move |s| s.bg(rgb(over)).text_color(rgb(ink)))
                .cursor_pointer()
                // The icon takes the color of the row.
                .child(lucide(icon, 15.0))
                .child(label)
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.close_menu(cx);
                    run(this, clip.clone(), seconds, sources, cx);
                }))
        });
        div()
            .absolute()
            .right_0()
            .bottom(px(32.0 - RISE * away))
            .opacity(1.0 - away)
            .w(px(230.0))
            .flex()
            .flex_col()
            .p(px(4.0))
            .rounded(px(theme::round(10.0)))
            .bg(rgb(p.chrome))
            .border_1()
            .border_color(rgb(p.line))
            .shadow_lg()
            .occlude()
            .children(rows)
    }

    /// Answers the question; `yes` removes the clip.
    pub fn answer(&mut self, yes: bool, cx: &mut Context<Self>) -> bool {
        let Some(asking) = self.library.asking.as_mut().filter(|a| !a.closing) else { return false };
        (asking.closing, asking.since) = (true, Instant::now());
        if yes {
            self.finish_leaving(); // in case another was still leaving
            self.library.picked.clear();
            self.library.leaving = Some((self.library.doomed.clone(), Instant::now()));
            if !animated() {
                self.finish_leaving();
            }
        }
        cx.notify();
        true
    }

    /// The confirmation of Talis Files: dimmed behind, the panel comes in rising and leaves going down.
    pub fn question(&mut self, window: &mut Window, p: &Palette, cx: &mut Context<Self>) -> Option<Stateful<Div>> {
        const RISE: f32 = 0.26;
        let asking = self.library.asking.as_ref()?;
        let t = asking.progress(RISE);
        if asking.closing && t >= 1.0 {
            self.library.asking = None;
            return None;
        }
        if t < 1.0 {
            window.request_animation_frame();
        }
        let name = asking.clip.file_stem().unwrap_or_default().to_string_lossy().into_owned();
        let what = match self.library.doomed.len() {
            0 | 1 => trf!("Move \"{}\" to the recycle bin?", "¿Mover «{}» a la papelera?", name),
            count => trf!("Move {count} clips to the recycle bin?", "¿Mover {count} clips a la papelera?"),
        };
        let panel = div()
            .child(div().text_size(px(17.0)).font_weight(FontWeight::SEMIBOLD).child(tr("Delete", "Eliminar")))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(8.0))
                    .pt(px(8.0))
                    .child(div().child(what))
                    .child(div().text_size(px(11.5)).text_color(rgb(p.dim)).child(tr("On drives without a recycle bin (USB or network) it may be deleted permanently.", "En discos sin papelera (USB o red) puede borrarse para siempre."))),
            )
            .child(
                div()
                    .flex()
                    .justify_end()
                    .gap(px(8.0))
                    .pt(px(14.0))
                    .child(pill("cancel-delete", tr("Cancel", "Cancelar"), p.field, p.text).cursor_pointer().on_click(cx.listener(|this, _, _, cx| {
                        this.answer(false, cx);
                    })))
                    .child(pill("accept-delete", tr("OK", "Aceptar"), p.accent, p.on_accent).cursor_pointer().on_click(cx.listener(|this, _, _, cx| {
                        this.answer(true, cx);
                    }))),
            );
        let (opening, closing) = if asking.closing { (1.0, Some(t)) } else { (t, None) };
        let (veil, panel) = popup("veil", 420.0, opening, closing, p, panel);
        Some(veil.on_mouse_down(MouseButton::Left, cx.listener(|this, _, _, cx| {
            this.answer(false, cx);
        }))
        .child(panel))
    }

    /// Makes the copy away from the window's thread and leaves it on the clipboard.
    fn export(&mut self, clip: PathBuf, cx: &mut Context<Self>) {
        if self.library.exporting.is_some() {
            return;
        }
        self.library.exporting = Some(clip.clone());
        self.library.exported = None;
        let limit = self.config.discord_mb;
        cx.spawn(async move |this, cx| {
            let from = clip.clone();
            let made = cx.background_executor().spawn(async move { export::fit(&from, limit) }).await;
            let _ = this.update(cx, |this, cx| {
                let copied = made.and_then(|file| export::copy(&[file], unsafe { FindWindowW(None, &HSTRING::from(crate::settings::TITLE)) }?));
                if let Err(e) = &copied {
                    log::note("ERROR", &format!("exporting failed: {:#010x}", e.code().0));
                }
                this.library.exporting = None;
                this.library.exported = Some((clip, copied.is_ok()));
                this.refresh(cx);
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    /// Saves a copy with only the chosen sources; it shows up on the list on its own.
    fn remix(&mut self, cx: &mut Context<Self>) {
        let Some((clip, keep)) = self.library.mixing.take() else { return };
        if self.library.exporting.is_some() {
            return;
        }
        self.library.exporting = Some(clip.clone());
        self.library.exported = None;
        let name = format!("{} ({})", clip.file_stem().unwrap_or_default().to_string_lossy(), tr("edited", "editado"));
        cx.spawn(async move |this, cx| {
            let from = clip.clone();
            let made = cx.background_executor().spawn(async move { export::remix(&from, &keep, &name) }).await;
            let _ = this.update(cx, |this, cx| {
                this.library.exporting = None;
                this.refresh(cx);
                if let Err(e) = made {
                    log::note("ERROR", &format!("changing the sound failed: {:#010x}", e.code().0));
                    this.library.exported = Some((clip, false));
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    /// The choice of sources, over the picture.
    fn mixer(&self, index: usize, sources: &[String], keep: &[bool], p: &Palette, cx: &mut Context<Self>) -> Stateful<Div> {
        let rows = sources.iter().zip(keep).enumerate().map(|(i, (name, &on))| {
            let (icon, label) = match name.as_str() {
                "voice" => (Lucide::Headphones, "Discord"),
                "mic" => (Lucide::Mic, tr("Microphone", "Micrófono")),
                _ => (Lucide::Volume2, tr("PC sound", "Sonido de la PC")),
            };
            div()
                .id(("source", index * 8 + i))
                .role(Role::Button)
                .aria_label(label)
                .flex()
                .items_center()
                .gap(px(8.0))
                .h(px(28.0))
                .px(px(8.0))
                .rounded(px(theme::round(8.0)))
                .hover({
                    let hover = p.hover;
                    move |s| s.bg(rgb(hover))
                })
                .when(!on, |d| d.text_color(rgb(p.dim)))
                .child(lucide(icon, 14.0))
                .child(div().flex_1().child(label))
                .when(on, |d| d.child(lucide(Lucide::Check, 14.0).text_color(rgb(p.accent_text))))
                .cursor_pointer()
                .on_click(cx.listener(move |this, _, _, cx| {
                    cx.stop_propagation();
                    if let Some((_, keep)) = &mut this.library.mixing {
                        keep[i] = !keep[i];
                    }
                    cx.notify();
                }))
        });
        div()
            .id(("mixer", index))
            // Clicks on it are not clicks on the picture under it.
            .occlude()
            .absolute()
            .top_0()
            .left_0()
            .size_full()
            .flex()
            .flex_col()
            .justify_center()
            .px(px(16.0))
            .rounded(px(theme::round(10.0)))
            .bg(rgb(p.chrome))
            .text_size(px(13.0))
            .children(rows)
            .child(
                self.button(("remix", index), tr("Save a copy like this", "Guardar una copia así").into(), p)
                    .mt(px(6.0))
                    .flex()
                    .justify_center()
                    .on_click(cx.listener(|this, _, _, cx| {
                        cx.stop_propagation();
                        this.remix(cx);
                    })),
            )
    }

    fn card(&self, index: usize, clip: &Clip, p: &Palette, cx: &mut Context<Self>) -> Div {
        let info = self.library.info.get(&clip.path).cloned().unwrap_or_default();
        let (path, folder) = (clip.path.clone(), clip.path.parent().map(Path::to_path_buf));
        let size = clip.bytes as f64 / 1e6;
        let exporting = self.library.exporting.as_ref() == Some(&clip.path);
        let mixing = self.library.mixing.as_ref().filter(|(of, _)| *of == clip.path).map(|(_, keep)| keep.clone());
        let sources = info.sources.clone();
        // Under the name: the game and the size, or what happened with the copy for Discord.
        let (note, color) = match &self.library.exported {
            _ if self.library.not_renamed.as_ref() == Some(&clip.path) => (tr("That name cannot be used", "Ese nombre no se puede usar").to_owned(), p.danger),
            _ if exporting => (tr("Making the copy…", "Haciendo la copia…").to_owned(), p.accent_text),
            Some((of, true)) if of == &clip.path => (tr("Ready to paste", "Listo para pegar").to_owned(), p.accent_text),
            Some((of, false)) if of == &clip.path => (tr("Could not make the copy", "No se pudo hacer la copia").to_owned(), p.danger),
            _ => (clip.game.as_ref().map_or_else(|| format!("{size:.0} MB"), |game| format!("{game}, {size:.0} MB")), p.dim),
        };
        // Opening a file that is unfinished, or was left so, only shows an error in the player.
        let writing = clip.writing;
        let playable = !writing && info.seconds > 0;
        let thumbnail = div()
            .id(("play", index))
            .role(Role::Button)
            .aria_label(trf!("Play {}", "Reproducir {}", clip.name))
            .relative()
            .flex()
            .items_center()
            .justify_center()
            .w(px(self.library.picked.card))
            .h(px(picture_height(self.library.picked.card)))
            .overflow_hidden()
            .rounded(px(theme::round(10.0)))
            .bg(rgb(p.track))
            .map(|d| match info.picture {
                _ if writing => d.child(Spinner::new().with_size(px(28.0)).color(rgb(p.accent_text).into())),
                Some(picture) => d.child(img(picture).size_full().object_fit(ObjectFit::Cover)),
                None => d.child(lucide(Lucide::Film, 28.0).text_color(rgb(p.dim))),
            })
            .when(info.seconds > 0, |d| {
                d.child(div().absolute().right(px(6.0)).bottom(px(6.0)).px(px(6.0)).py(px(1.0)).rounded(px(5.0)).bg(rgb(p.chrome)).text_size(px(12.0)).child(length(info.seconds)))
            })
            .when(self.library.picked.clips.contains(&clip.path), |d| {
                let mut wash: gpui::Hsla = rgb(p.accent).into();
                wash.a = 0.25;
                d.child(div().absolute().inset_0().rounded(px(theme::round(10.0))).border_2().border_color(rgb(p.accent)).bg(wash))
                    .child(div().absolute().left(px(8.0)).top(px(8.0)).flex().items_center().justify_center().size(px(20.0)).rounded(px(10.0)).bg(rgb(p.accent)).child(lucide(Lucide::Check, 13.0).relative().left(px(0.5)).top(px(1.0)).text_color(rgb(p.on_accent))))
            })
            .when_some(mixing.clone(), |d, keep| d.child(self.mixer(index, &sources, &keep, p, cx)))
            .when(playable, |d| d.hover(|s| s.opacity(0.85)).cursor_pointer().on_click(cx.listener(move |this, event: &ClickEvent, _, cx| {
                // With the menu open, the first press only closes it.
                if !this.close_menu(cx) && !this.library.picked.choosing(event.modifiers()) {
                    open(&path);
                }
            })));
        let title = shown_name(&clip.name).to_owned();
        let renaming = self.library.renaming.as_ref().filter(|(of, ..)| *of == clip.path).map(|(_, input, _)| input.clone());
        let named = clip.path.clone();
        // A click on the name changes it.
        let name = match renaming {
            Some(input) => div().h(px(22.0)).flex().items_center().rounded(px(5.0)).bg(rgb(p.field)).child(Input::new(&input).appearance(false).small().text_size(px(13.5))),
            None => div().h(px(22.0)).flex().items_center().child(
                div()
                    .id(("name", index))
                    .role(Role::Button)
                    .aria_label(tr("Rename", "Cambiar el nombre"))
                    .max_w_full()
                    .truncate()
                    .px(px(4.0))
                    .mx(px(-4.0))
                    .rounded(px(5.0))
                    .font_weight(FontWeight::MEDIUM)
                    .child(title.clone())
                    .when(!writing, |d| {
                        let hover = p.hover;
                        d.hover(move |s| s.bg(rgb(hover))).cursor_pointer().on_click(cx.listener(move |this, event: &ClickEvent, window, cx| {
                            if !this.library.picked.choosing(event.modifiers()) {
                                this.start_rename(named.clone(), window, cx);
                            }
                        }))
                    }),
            ),
        };
        let buttons = div()
            .flex()
            .flex_none()
            .gap(px(2.0))
            .child(self.action(("reveal", index), Lucide::FolderOpen, tr("Show in folder", "Ver en la carpeta"), false, p).on_click(move |_, _, _| {
                if let Some(folder) = &folder {
                    open(folder);
                }
            }))
            .child({
                let clip = clip.path.clone();
                let open = self.library.menu.as_ref().is_some_and(|m| m.clip == clip && !m.closing);
                self.action(("more", index), Lucide::Ellipsis, tr("More", "Más"), false, p)
                    .when(open, |d| d.bg(rgb(p.field)))
                    .on_click(cx.listener(move |this, _, _, cx| this.toggle_menu(clip.clone(), cx)))
            });
        let (note, color) = match self.recording {
            // The one being recorded is not being saved yet.
            Some(ROLLING) if writing && clip.name.starts_with("Recording ") => (tr("Recording…", "Grabando…").to_owned(), p.danger),
            Some(HELD) if writing && clip.name.starts_with("Recording ") => (tr("Paused", "En pausa").to_owned(), p.dim),
            _ if writing => (tr("Saving…", "Guardando…").to_owned(), p.accent_text),
            _ => (note, color),
        };
        // The name has the whole width; under it, what it weighs and what can be done with it.
        let details = div().h(px(DETAILS)).flex().flex_col().child(name).child(
            div()
                .flex()
                .items_center()
                .h(px(28.0))
                .child(div().flex_1().min_w_0().truncate().text_size(px(12.0)).text_color(rgb(color)).child(note))
                // Nothing can be done with it until it is whole.
                .when(!writing, |d| d.child(buttons)),
        );
        let menu = self.library.menu.as_ref().filter(|m| m.clip == clip.path && !writing);
        div()
            .relative()
            .flex()
            .flex_col()
            .flex_none()
            .gap(px(6.0))
            .w(px(self.library.picked.card))
            .child(thumbnail)
            .child(details)
            .when_some(menu, |d, menu| {
                // A press anywhere outside this card closes it.
                d.child(self.menu(index, menu, info.seconds, info.sources.len(), p, cx)).on_mouse_down_out(cx.listener(|this, _, _, cx| {
                    this.close_menu(cx);
                }))
            })
    }

    pub fn clips_page(&mut self, window: &mut Window, p: &Palette, cx: &mut Context<Self>) -> Div {
        let width = f32::from(window.viewport_size().width);
        let since = |at: &Instant| at.elapsed().as_secs_f32();
        if self.library.leaving.as_ref().is_some_and(|(_, at)| since(at) >= SLIDE + COLLAPSE) {
            self.finish_leaving();
        }
        if self.library.arriving.as_ref().is_some_and(|(_, at)| since(at) >= SLIDE + COLLAPSE || !animated()) {
            self.library.arriving = None;
        }
        if self.library.menu.as_ref().is_some_and(|m| m.closing && m.progress(MENU) >= 1.0) {
            self.library.menu = None;
        }
        let menu_moving = self.library.menu.as_ref().is_some_and(|m| m.progress(MENU) < 1.0 || m.closing);
        if self.library.leaving.is_some() || self.library.arriving.is_some() || menu_moving {
            window.request_animation_frame();
        }
        let search = self.search.read(cx).value().to_string();
        let shown: Vec<Clip> = self.library.clips.iter().filter(|c| matches(&format!("{} {}", c.name, c.game.as_deref().unwrap_or_default()), &search)).cloned().collect();
        let (columns, card) = fit(width);
        self.library.picked.card = card;
        let order: Vec<PathBuf> = shown.iter().filter(|c| !c.writing).map(|c| c.path.clone()).collect();
        // What the search hides is no longer chosen.
        self.library.picked.clips.retain(|path| order.contains(path));
        // The places must be the ones on screen, also with a clip still being written among them.
        self.library.picked.order = shown.iter().map(|c| c.path.clone()).collect();
        self.library.picked.columns = columns;
        if self.library.picked.marquee.is_some() && !cx.has_active_drag() {
            self.library.picked.marquee = None;
        }
        let frame = self.library.picked.sweep(window);
        if self.library.picked.marquee.is_some() {
            // Follows the pointer, the wheel and the automatic scrolling.
            window.request_animation_frame();
        }

        let bar = div()
            .flex()
            .flex_none()
            .items_center()
            .gap(px(8.0))
            .px(px(20.0))
            // As far from the tabs as from the clips.
            .pt(px(6.0))
            .pb(px(12.0))
            .child(
                div()
                    .flex()
                    .flex_1()
                    .items_center()
                    .gap(px(8.0))
                    .h(px(34.0))
                    .px(px(10.0))
                    .rounded(px(theme::round(8.0)))
                    .bg(rgb(p.field))
                    .child(lucide(Lucide::Search, 15.0).text_color(rgb(p.dim)))
                    .child(div().flex_1().child(Input::new(&self.search).appearance(false).text_size(px(13.5)))),
            )
            .child(self.action(("folder", 0), Lucide::FolderOpen, tr("Open clips folder", "Abrir carpeta de clips"), false, p).size(px(34.0)).bg(rgb(p.field)).on_click(|_, _, _| {
                if let Ok(folder) = crate::clips_folder() {
                    let _ = std::fs::create_dir_all(&folder);
                    open(&folder);
                }
            }))
            .children(self.recorder_buttons(p, cx));

        let bar = if self.library.picked.clips.is_empty() { bar } else { self.picked_bar(p, cx) };
        let page = div().flex().flex_col().flex_1().min_h_0().child(bar);
        if shown.is_empty() {
            let why = if self.library.clips.is_empty() {
                trf!("No clips yet. Press {} to save one.", "Todavía no hay clips. Apretá {} para guardar uno.", self.config.shortcut)
            } else {
                tr("No clip has that name.", "Ningún clip tiene ese nombre.").to_owned()
            };
            return page.child(div().flex().flex_col().flex_1().items_center().justify_center().gap(px(10.0)).text_color(rgb(p.dim)).child(lucide(Lucide::Film, 40.0)).child(why));
        }
        let motion = Motion {
            leaving: self.library.leaving.as_ref().map(|(paths, at)| (shown.iter().enumerate().filter(|(_, c)| paths.contains(&c.path)).map(|(i, _)| i).collect(), since(at))),
            // Newest first: the ones that came in are at the top.
            arriving: self.library.arriving.as_ref().map(|(paths, at)| (shown.iter().take_while(|c| paths.contains(&c.path)).count(), since(at))).filter(|(new, _)| *new > 0),
            width,
            card,
        };
        // Only the rows in sight are built.
        let rows = shown.len().div_ceil(columns);
        let entity = cx.entity();
        let list = uniform_list("clips", rows, move |range, _, cx| {
            entity.update(cx, |this, cx| {
                let p = theme::palette(this.dark);
                range
                    .map(|row| {
                        let cards: Vec<Div> = shown.iter().enumerate().skip(row * columns).take(columns).map(|(i, clip)| {
                            let (x, y, opacity) = motion.of(i, columns);
                            this.card(i, clip, &p, cx).relative().left(px(x)).top(px(y)).opacity(opacity)
                        }).collect();
                        div().flex().gap(px(GAP)).px(px(SIDE)).pb(px(GAP)).children(cards)
                    })
                    .collect()
            })
        })
        .track_scroll(&self.library.picked.scroll)
        .size_full();
        let sweeper = cx.entity().downgrade();
        let mut wash: gpui::Hsla = rgb(p.accent).into();
        wash.a = 0.18;
        page.child(
            div()
                .id("grid")
                .relative()
                .flex_1()
                .min_h_0()
                .overflow_hidden()
                .child(list)
                .when_some(frame, |d, (corner, size)| d.child(div().absolute().left(corner.x).top(corner.y).w(size.width).h(size.height).bg(wash).border_1().border_color(rgb(p.accent))))
                .capture_any_mouse_down(cx.listener(|this, event: &MouseDownEvent, window, cx| {
                    this.library.picked.press = event.position;
                    this.library.picked.pressed = true;
                    this.library.picked.swept = false;
                    // The keys go to the page, unless a name is being typed.
                    if this.library.renaming.is_none() {
                        window.focus(&this.focus, cx);
                    }
                }))
                .on_drag(Sweeping, move |_, _, window, cx| {
                    let ctrl = window.modifiers().control;
                    let _ = sweeper.update(cx, |this, cx| {
                        // Dragging inside a name or over the sources is theirs.
                        if this.library.renaming.is_none() && this.library.mixing.is_none() {
                            this.library.picked.begin(ctrl);
                            cx.notify();
                        }
                    });
                    cx.new(|_| Empty)
                })
                .on_mouse_up(MouseButton::Left, cx.listener(|this, event: &MouseUpEvent, _, cx| {
                    this.library.picked.clicked(event.position, event.modifiers);
                    cx.notify();
                })),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn search_takes_words_in_any_order_and_case() {
        assert!(matches("Replay 2026-12-18 14.30.05", "12-18 replay"));
        assert!(matches("Anything", "  "));
        assert!(!matches("Replay 2026-12-18", "replay 2025"));
        assert_eq!(length(95), "1:35");
    }

    #[test]
    fn cards_move_into_the_place_of_the_one_before_or_after() {
        // Three to a row: the first of the second row goes up to the end of the first.
        let gone = Motion { leaving: Some((vec![1], 1.0)), arriving: None, width: 900.0, card: CARD };
        assert_eq!(gone.of(3, 3), (2.0 * (CARD + GAP), -row_height(CARD), 1.0));
        assert_eq!(gone.of(1, 3), (900.0, 0.0, 0.0));
        assert_eq!(gone.of(0, 3), (0.0, 0.0, 1.0));
        let two = Motion { leaving: Some((vec![0, 2], 1.0)), arriving: None, width: 900.0, card: CARD };
        assert_eq!(two.of(3, 3), (CARD + GAP, -row_height(CARD), 1.0));
        // A new one starts outside, and the old first one where it was.
        let new = Motion { leaving: None, arriving: Some((1, 0.0)), width: 900.0, card: CARD };
        assert_eq!(new.of(0, 3), (-900.0, 0.0, 0.0));
        assert_eq!(new.of(1, 3), (-(CARD + GAP), 0.0, 1.0));
    }

    #[test]
    fn cards_fill_the_row() {
        for width in [800.0, 1280.0, 1920.0, 2560.0] {
            let (columns, card) = fit(width);
            let left = width - 2.0 * SIDE - columns as f32 * card - (columns - 1) as f32 * GAP;
            assert!(card >= CARD && left < columns as f32, "{width}: {columns} of {card}");
        }
    }

    #[test]
    fn only_old_clips_with_their_own_name_make_room() {
        let clip = |name: &str, bytes| Clip { path: name.into(), name: name.into(), bytes, game: None, writing: false, changed: SystemTime::UNIX_EPOCH };
        // Newest first.
        let clips = [clip("Replay 4", 40), clip("Replay 3", 30), clip("the good one", 20), clip("Replay 1", 10)];
        assert!(over_limit(&clips, 100).is_empty());
        assert_eq!(over_limit(&clips, 95), [PathBuf::from("Replay 1")]);
        // The renamed one and the newest stay, even over the limit.
        assert_eq!(over_limit(&clips, 0), [PathBuf::from("Replay 1"), PathBuf::from("Replay 3")]);
    }

    #[test]
    fn a_new_name_is_cleaned_and_never_covers_another() {
        let folder = std::env::temp_dir().join(format!("talis-replay-rename-{}", std::process::id()));
        std::fs::create_dir_all(&folder).unwrap();
        for file in ["a.mp4", "b.mp4"] {
            std::fs::write(folder.join(file), file).unwrap();
        }
        assert!(rename(&folder.join("a.mp4"), "b").is_err());
        assert!(rename(&folder.join("a.mp4"), " ?. ").is_err());
        assert_eq!(rename(&folder.join("a.mp4"), "../pentakill: 1").unwrap(), folder.join("..pentakill 1.mp4"));
        let _ = std::fs::remove_dir_all(folder);
    }

    #[test]
    fn a_file_being_written_is_told_apart() {
        let file = std::env::temp_dir().join(format!("talis-replay-writing-{}", std::process::id()));
        let writer = std::fs::File::create(&file).unwrap();
        assert!(writing(&file));
        drop(writer);
        assert!(!writing(&file));
        let _ = std::fs::remove_file(file);
    }

    #[test]
    fn only_videos_are_listed_also_one_folder_down() {
        let folder = std::env::temp_dir().join(format!("talis-replay-library-{}", std::process::id()));
        std::fs::create_dir_all(folder.join("game/deeper")).unwrap();
        for file in ["a.mp4", "notes.txt", "game/b.MP4", "game/deeper/c.mp4"] {
            std::fs::write(folder.join(file), "x").unwrap();
        }
        let mut names: Vec<String> = scan(&folder).into_iter().map(|c| c.name).collect();
        names.sort();
        assert_eq!(names, ["a", "b"]);
        let _ = std::fs::remove_dir_all(folder);
    }
}
