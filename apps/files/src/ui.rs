//! The interface, drawn with GPUI. The logic is in `main.rs`.

use talis_shared::window::WindowArea as _;
use crate::i18n::{tr, trf};
use talis_shared::{
    menu::AnimatedMenu as _,
    modal::{pill, popup},
    player::{self, Control},
};
use std::{
    cell::Cell, rc::Rc, sync::atomic::Ordering::Relaxed};

use futures::{StreamExt as _, channel::mpsc::unbounded};
use gpui::{
    AnyElement, App as Gpui, Bounds, ClickEvent, ClipboardItem, Context, Div, DragMoveEvent, Empty,
    Entity, ExternalPaths, FocusHandle, FontWeight, KeyDownEvent, MouseButton, Pixels, Point, Role,
    ScrollStrategy, ScrollEvent, SharedString, Stateful, Subscription, TitlebarOptions,
    ObjectFit, StyledImage as _, UniformListScrollHandle, WeakEntity, Window, WindowBounds, WindowControlArea, WindowOptions,
    canvas, div, img, point, prelude::*, px, rgb, size, uniform_list,
};
use gpui_component::{Theme, button::{Button, ButtonVariants as _}, menu::DropdownMenu as _, Sizable as _, 
    Root,
    input::{Escape, IndentInline, Input, InputEvent, InputState, MoveDown, MoveUp, OutdentInline, SelectAll},
    menu::{PopupMenu, PopupMenuItem},
    scroll::Scrollbar,
    tooltip::Tooltip,
};
use raw_window_handle::{HasWindowHandle, RawWindowHandle};

use super::*;

mod filters;
mod finder;
mod layout;
mod network;
mod picker;
mod settings;
mod usage;
use theme::{Palette, lucide};

/// Margin at the sides of the list. It also responds: the selection rectangle starts from there.
const EDGE: f32 = 12.0;
/// Around the content panel.
const MARGIN: f32 = 8.0;
/// Something that opens and closes smoothly: 0 is closed, 1 is open. Changing the goal while it moves turns it
/// around from where it is.
struct Glide {
    value: f32,
    last: Instant,
}

impl Glide {
    fn new(open: bool) -> Self {
        Glide { value: if open { 1.0 } else { 0.0 }, last: Instant::now() }
    }

    /// Moves toward the goal in `seconds` (zero is at once). True while it is still moving.
    fn step(&mut self, open: bool, seconds: f32) -> bool {
        // After a long pause the first step is a small one, not a jump.
        let passed = self.last.elapsed().as_secs_f32().min(0.05);
        self.last = Instant::now();
        let goal = if open { 1.0 } else { 0.0 };
        self.value = match (seconds > 0.0, open) {
            (false, _) => goal,
            (true, true) => (self.value + passed / seconds).min(1.0),
            (true, false) => (self.value - passed / seconds).max(0.0),
        };
        self.value != goal
    }

    /// Eased: slow at both ends.
    fn eased(&self) -> f32 {
        self.value * self.value * (3.0 - 2.0 * self.value)
    }
}

/// The collapsed sidebar: just its icons.
const RAIL: f32 = 52.0;
/// A path whose line may break after each folder: without it a long one wraps after "C:" and no better.
fn breakable(path: String) -> String {
    path.replace('\\', "\\\u{200B}")
}

/// The preview panel.

/// A group title interleaved in the list: which line it goes on, before which row and what it says.
struct Header {
    line: usize,
    row: usize,
    label: SharedString,
}

/// What is on line `line`: a title (`Ok`, its number) or a row (`Err`, its number).
fn line_at(headers: &[Header], line: usize) -> Result<usize, usize> {
    headers.binary_search_by_key(&line, |h| h.line).map_err(|before| line - before)
}

fn line_of(headers: &[Header], row: usize) -> usize {
    row + headers.partition_point(|h| h.row <= row)
}

/// A tab dragged to move it or to pull it out into another window.
#[derive(Clone)]
struct DragTab(usize);

/// What is dragged inside the explorer.
#[derive(Clone)]
struct DragFiles(Rc<[PathBuf]>);

/// The OneDrive mark: cloud (online only), check (downloaded) or double check (always on this PC).
fn cloud_mark(state: cloud::State, over: Option<u32>, p: &Palette) -> Div {
    let (icon, color) = match state {
        cloud::State::Online => (Lucide::Cloud, p.accent_text),
        cloud::State::Local => (Lucide::CircleCheck, p.dim),
        cloud::State::Pinned => (Lucide::CircleCheckBig, p.accent_text),
    };
    lucide(icon, 13.0).flex_none().text_color(rgb(over.unwrap_or(color)))
}

/// The colored dot of a tag.
fn tag_dot(tag: usize) -> Div {
    div().flex_none().size(px(8.0)).rounded(px(theme::round(4.0))).bg(rgb(tags::COLORS[tag].1))
}

/// Selection rectangle: dragged from empty space in the list.
#[derive(Clone)]
struct DragMarquee;

struct Marquee {
    slot: usize,
    /// Corner where it started, in content coordinates; known when the first frame is painted.
    start: Option<(f32, f32)>,
    /// What was already selected (with Ctrl).
    base: HashSet<PathBuf>,
}

/// The positions (in screen order) the rectangle from `a` to `b` touches, in a grid of `cols`
/// columns with cells of size `cell` separated by `gap`.
fn swept(a: (f32, f32), b: (f32, f32), count: usize, cols: usize, cell: (f32, f32), gap: f32) -> Vec<usize> {
    let (left, right) = (a.0.min(b.0), a.0.max(b.0));
    let (top, bottom) = (a.1.min(b.1), a.1.max(b.1));
    (0..count)
        .filter(|i| {
            let x = (i % cols) as f32 * (cell.0 + gap);
            let y = (i / cols) as f32 * (cell.1 + gap);
            left < x + cell.0 && right > x && top < y + cell.1 && bottom > y
        })
        .collect()
}

/// Seconds favorites take to slide when reordered.
const REORDER: f32 = 0.2;


/// A split view pane dragged (by its header) to switch sides.
#[derive(Clone)]
struct DragPane(usize);

/// The divider between both panes, dragged to share the width.
#[derive(Clone)]
struct DragSplit;

/// Width of the divider between panes.
const DIVIDER: f32 = 7.0;

/// The list columns that fit a pane, with their width.
struct Columns {
    name: f32,
    date: Option<f32>,
    kind: Option<f32>,
    size: bool,
}

/// The top edge of the tray being dragged.
#[derive(Clone)]
struct TrayEdge;

/// The left edge of the preview panel being dragged.
#[derive(Clone)]
struct PreviewEdge;

/// The edge of the sidebar being dragged.
#[derive(Clone)]
struct SidebarEdge;

/// Column edge being dragged.
#[derive(Clone)]
/// (column, source pane): in split view there are two headers and only the dragging one must respond.
struct Resize(usize, usize);

/// The label that follows the pointer while dragging.
struct Ghost {
    what: String,
    at: Point<Pixels>,
}

/// What follows the pointer while dragging files: a heap of the first ones and how many there are.
struct Pile {
    /// The grabbed one first, on top.
    cards: Vec<Card>,
    /// When the drag began: the heap forms from there.
    born: Instant,
    name: String,
    count: usize,
    at: Point<Pixels>,
    motion: bool,
    /// Where each card is, on the window: they catch up with the pointer, the lower ones later.
    trail: Vec<(f32, f32)>,
    last: Instant,
}

struct Card {
    thumb: Option<std::sync::Arc<gpui::RenderImage>>,
    icon: Icon,
    /// A picture fills its square; an icon is drawn loose.
    photo: bool,
    /// Where its row was, seen from the grabbed one: it flies in from there.
    from: (f32, f32),
}

/// Seconds the heap takes to form.
const GATHER: f32 = 0.28;
/// Side of a card.
const CARD: f32 = 56.0;

/// How many cards show, and where each one rests.
const FAN: [(f32, f32); 4] = [(0.0, 0.0), (5.0, -4.0), (-5.0, -3.0), (2.0, -7.0)];

impl Render for Pile {
    fn render(&mut self, window: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let p = theme::palette(true);
        let mouse = window.mouse_position();
        let (x, y) = (f32::from(mouse.x), f32::from(mouse.y));
        if self.trail.is_empty() {
            self.trail = FAN.iter().map(|&(dx, dy)| (x + dx, y + dy)).collect();
        }
        let elapsed = self.last.elapsed().as_secs_f32().min(0.05);
        self.last = Instant::now();
        let formed = if self.motion { (self.born.elapsed().as_secs_f32() / GATHER).min(1.0) } else { 1.0 };
        // Fast at first, settling at the end.
        let ease = 1.0 - (1.0 - formed).powi(3);
        let mut heap = div().relative().w(px(96.0)).h(px(86.0));
        for (i, card) in self.cards.iter().enumerate().rev() {
            let target = (x + FAN[i].0, y + FAN[i].1);
            let caught = if self.motion { 1.0 - (-elapsed * 45.0 / (1.0 + i as f32 * 0.8)).exp() } else { 1.0 };
            let at = &mut self.trail[i];
            *at = (at.0 + (target.0 - at.0) * caught, at.1 + (target.1 - at.1) * caught);
            let picture = match &card.thumb {
                Some(image) => {
                    let fit = if card.photo { gpui::ObjectFit::Cover } else { gpui::ObjectFit::Contain };
                    gpui::img(image.clone()).size(px(CARD)).object_fit(fit).when(card.photo, |i| i.rounded(px(theme::round(10.0)))).into_any_element()
                }
                None => theme::icon(card.icon, CARD, p.accent_text).into_any_element(),
            };
            heap = heap.child(
                div()
                    .absolute()
                    .left(px(18.0 + (at.0 - x).clamp(-14.0, 14.0) + card.from.0 * (1.0 - ease)))
                    .top(px(22.0 + (at.1 - y).clamp(-14.0, 14.0) + card.from.1 * (1.0 - ease)))
                    .size(px(CARD))
                    .when(card.photo, |c| c.rounded(px(theme::round(10.0))).shadow_md())
                    .child(picture),
            );
        }
        if self.motion {
            window.request_animation_frame();
        }
        if self.count > 1 {
            heap = heap.child(
                div()
                    .absolute()
                    .left(px(62.0))
                    .top(px(12.0))
                    .opacity(ease)
                    .flex()
                    .items_center()
                    .justify_center()
                    .h(px(22.0))
                    .min_w(px(22.0))
                    .px(px(6.0))
                    .rounded_full()
                    .bg(rgb(p.accent))
                    .text_color(rgb(p.on_accent))
                    .text_size(px(12.0))
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(self.count.to_string()),
            );
        }
        let verb = if window.modifiers().control { tr("Copy", "Copiar") } else { tr("Move", "Mover") };
        let label = if self.count == 1 { format!("{verb} {}", self.name) } else { verb.to_owned() };
        div().pl(self.at.x + px(8.0)).pt(self.at.y).font_family("Inter").text_color(rgb(p.text)).child(heap).child(
            div().flex().pl(px(18.0)).opacity(ease).child(div().max_w(px(240.0)).truncate().px(px(8.0)).py(px(3.0)).rounded(px(theme::round(8.0))).bg(rgb(p.chrome)).border_1().border_color(rgb(p.line)).text_size(px(12.0)).child(label)),
        )
    }
}

/// A sidebar favorite dragged to reorder it.
#[derive(Clone)]
struct DragFavorite(PathBuf);

impl Render for Ghost {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let p = theme::palette(true);
        div().pl(self.at.x + px(14.0)).pt(self.at.y + px(10.0)).child(
            div()
                .px(px(10.0))
                .py(px(6.0))
                .rounded(px(theme::round(10.0)))
                .bg(rgb(p.chrome))
                .border_1()
                .border_color(rgb(p.line))
                .text_color(rgb(p.text))
                .text_size(px(13.0))
                .font_family("Inter")
                .child(self.what.clone()),
        )
    }
}

struct Explorer {
    app: App,
    /// Itself, for the menu entries that are built without a context at hand.
    me: WeakEntity<Explorer>,
    focus: FocusHandle,
    address: Entity<InputState>,
    search: Entity<InputState>,
    name: Entity<InputState>,
    /// The password fields of the vault dialogs.
    secret: Entity<InputState>,
    repeat: Entity<InputState>,
    /// Which of the two passwords of the vault dialogs are visible.
    shown: [bool; 2],
    /// The list of the search box: the row picked, closed with Escape, when it opened and its scroll.
    suggest_picked: usize,
    suggest_hidden: bool,
    suggest_since: Option<Instant>,
    suggest_scroll: gpui::ScrollHandle,
    /// The field of the new tab and workspaces overlay.
    find: Entity<InputState>,
    finder: Option<finder::Finder>,
    finder_focused: bool,
    /// Which filter chip (kind, size, date) shows its options.
    filter_open: Option<usize>,
    /// The chip whose menu was closed by a click outside, and when (the click that did it may be on the chip).
    filter_closed: Option<(usize, Instant)>,
    /// The "add network location" window and its fields.
    net: Option<network::Net>,
    net_server: Entity<InputState>,
    net_user: Entity<InputState>,
    net_pass: Entity<InputState>,
    /// The window is the layout editor.
    editing_layout: bool,
    /// Collapsing the sidebar, showing the preview panel and the tray: each one glides.
    sidebar_glide: Glide,
    /// How open each sidebar section is, by `SIDEBAR_SECTIONS`.
    section_glides: [Glide; 3],
    preview_glide: Glide,
    tray_glide: Glide,
    scroll: UniformListScrollHandle,
    /// The scroll of the inactive pane (swapped with `scroll`).
    scroll_other: UniformListScrollHandle,
    /// The split view panes are swapped (slot 1 on the left).
    flipped: bool,
    /// The sidebar favorite whose context menu is open: painted as hovered meanwhile.
    sidebar_menu: Option<PathBuf>,
    /// The same for the "This PC" cards (apart, so the sidebar is not highlighted too).
    card_menu: Option<PathBuf>,
    /// The filter list drawn, since when and whether it is leaving.
    filter_shown: Option<(usize, Instant, bool)>,
    /// The tab just added, the one on its way out and the last move, to animate them.
    tab_born: Option<(usize, Instant)>,
    tab_leaving: Option<(usize, Instant)>,
    /// The one above has not started to move yet.
    tab_waiting: bool,
    tab_moved: Option<(usize, usize, Instant)>,
    /// In the disk usage view, what is under the mouse, in the list or in the chart.
    usage_hover: Option<PathBuf>,
    usage_chart: Option<usage::Chart>,
    /// Share of the width the left pane takes (0.2 to 0.8).
    split_ratio: f32,
    /// When a pane started closing: the other one expands meanwhile.
    closing: Option<Instant>,
    /// Indices of the entries visible in this frame.
    rows: Vec<usize>,
    /// The group titles of the pane being drawn (empty without grouping).
    headers: Vec<Header>,
    /// Tab that was pressed, in case it is released outside the window.
    tab_pressed: Option<usize>,
    /// What is selected and visible in this frame, shared: each selected row carries it when dragged.
    targets: Rc<[PathBuf]>,
    /// Item the context menu was opened on; none is the background.
    context: Option<PathBuf>,
    /// Widths of Name, Date and Type.
    columns: [f32; 3],
    /// Grabbed time bar: where it starts and how long it is.
    dialog_focused: bool,
    dark: bool,
    animation: f32,
    ticking: bool,
    /// The card of the running job is collapsed.
    job_collapsed: bool,
    /// Last click on a row, to recognize the double click.
    last_click: Option<(PathBuf, Instant)>,
    /// State of the Settings screen.
    settings: settings::State,
    /// Files of an internal drag in progress, to take them out to other programs.
    dragging: Option<Vec<PathBuf>>,
    /// Where a list was last pressed (in the window).
    press: Point<Pixels>,
    marquee: Option<Marquee>,
    _subscriptions: Vec<Subscription>,
}

fn state_file() -> PathBuf {
    crate::config::folder().join("state.txt")
}

/// A window pulled out of another (`--solo`) opens slightly offset, so it does not cover it entirely.
fn cascaded(bounds: WindowBounds) -> WindowBounds {
    match bounds {
        WindowBounds::Windowed(mut b) if std::env::args().any(|a| a == "--solo") => {
            b.origin += point(px(40.0), px(40.0));
            WindowBounds::Windowed(b)
        }
        other => other,
    }
}

/// The `window=x,y,width,height,maximized` line of the saved state.
fn saved_bounds(saved: &str) -> Option<WindowBounds> {
    let line = saved.lines().find_map(|l| l.strip_prefix("window="))?;
    let v: Vec<f32> = line.split(',').filter_map(|n| n.parse().ok()).collect();
    let [x, y, w, h, max] = v[..] else {
        return None;
    };
    let bounds = Bounds::new(point(px(x), px(y)), size(px(w.max(760.0)), px(h.max(420.0))));
    Some(if max == 1.0 { WindowBounds::Maximized(bounds) } else { WindowBounds::Windowed(bounds) })
}

/// Opens a window with the tabs of last time.
fn open_explorer(cx: &mut Gpui) {
    let saved = fs::read_to_string(state_file()).unwrap_or_default();
    let options = WindowOptions {
            window_decorations: talis_shared::window::decorations(),
            // What the desktop matches with the `.desktop` file to draw the icon.
            #[cfg(not(windows))]
            app_id: Some("talis-files".into()),
        window_bounds: Some(saved_bounds(&saved).map(cascaded).unwrap_or_else(|| {
            WindowBounds::Windowed(Bounds::centered(None, size(px(1100.0), px(700.0)), cx))
        })),
        // The title bar goes in the tab row.
        titlebar: Some(TitlebarOptions {
            title: Some("Talis Files".into()),
            appears_transparent: true,
            ..Default::default()
        }),
        window_min_size: Some(size(px(760.0), px(420.0))),
        ..Default::default()
    };
    cx.open_window(options, move |window, cx| {
        let view = cx.new(|cx| Explorer::new(&saved, window, cx));
        let closing = view.downgrade();
        talis_shared::window::on_should_close(window, cx, move |window, cx| {
            closing.update(cx, |this, _| this.may_close(window)).unwrap_or(true)
        });
        cx.new(|cx| Root::new(view, window, cx))
    })
    .detach();
    cx.activate(true);
}

/// With `background` it starts without a window and waits for a folder to open (`--background`).
pub fn run(background: bool) {
    gpui_platform::application().with_assets(gpui_kit_assets::Assets).with_quit_mode(gpui::QuitMode::Explicit).run(move |cx: &mut Gpui| {
        gpui_component::init(cx);
        theme::load_fonts(cx);
        talis_shared::memory::give_back_when_minimized();
        if !background {
            open_explorer(cx);
        }
        // With no window open the launches that arrive wake this: a folder opens a window, and a request to end ends it.
        let (idle, mut launches) = unbounded();
        let waiting = Wake(idle);
        system::listen(waiting.clone());
        cx.spawn(async move |cx| {
            while launches.next().await.is_some() {
                while launches.try_recv().is_ok() {}
                cx.update(|cx| {
                    if !cx.windows().is_empty() {
                        return;
                    }
                    if system::take_quit() {
                        cx.quit();
                    } else if system::has_launches() {
                        open_explorer(cx);
                    }
                });
            }
        })
        .detach();
        cx.on_window_closed(move |cx, _| {
            if !cx.windows().is_empty() {
                return;
            }
            if system::stays_running() {
                // From here on the launches wake the program and not a window that is gone.
                system::listen(waiting.clone());
            } else {
                cx.quit();
            }
        })
        .detach();
    });
}

/// Square button with an icon, with an accessible name and a description on hover.
fn icon_button(id: impl Into<gpui::ElementId>, icon: Lucide, tip: impl Into<SharedString>, enabled: bool, p: &Palette) -> Stateful<Div> {
    let hover = rgb(p.hover);
    let tip: SharedString = tip.into();
    let shown = tip.clone();
    lucide(icon, 16.0)
        .id(id)
        .role(Role::Button)
        .aria_label(tip)
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .w(px(32.0))
        .h(px(30.0))
        .rounded(px(theme::round(8.0)))
        .tooltip(move |window, cx| Tooltip::new(shown.clone()).build(window, cx))
        .map(|b| match enabled {
            true => b.hover(move |s| s.bg(hover)),
            false => b.opacity(0.35),
        })
}

/// A QR code, black on white with its margin whatever the theme: that is what cameras read.
fn qr_view(code: [[bool; crate::qr::SIZE]; crate::qr::SIZE]) -> impl IntoElement {
    const MODULE: f32 = 7.0;
    const MARGIN: f32 = 4.0 * MODULE;
    let side = px(crate::qr::SIZE as f32 * MODULE + 2.0 * MARGIN);
    gpui::canvas(
        |_, _, _| (),
        move |bounds, _, window, _| {
            window.paint_quad(gpui::fill(bounds, gpui::white()));
            for (y, row) in code.iter().enumerate() {
                for (x, _) in row.iter().enumerate().filter(|(_, dark)| **dark) {
                    let at = bounds.origin + gpui::point(px(MARGIN + x as f32 * MODULE), px(MARGIN + y as f32 * MODULE));
                    window.paint_quad(gpui::fill(gpui::Bounds::new(at, gpui::size(px(MODULE), px(MODULE))), gpui::black()));
                }
            }
        },
    )
    .size(side)
}

/// A Windows menu command: 15 px icon and 8 of gap (measured: that way its text aligns with that of
/// rows with a submenu, whose text is shifted with spaces since they take no icon). Without icon it leaves the gap.
fn shell_item(view: &WeakEntity<Explorer>, label: &str, enabled: bool, id: u32, icon: Option<shellmenu::Icon>) -> PopupMenuItem {
    let view = view.clone();
    let label: SharedString = label.to_owned().into();
    PopupMenuItem::element(move |_, _| {
        let picture = match &icon {
            Some(icon) => img(icon.0.clone()).size(px(15.0)).flex_none().into_any_element(),
            None => div().size(px(15.0)).flex_none().into_any_element(),
        };
        div().flex().items_center().w_full().gap(px(8.0)).h(px(ROW)).child(picture).child(label.clone())
    })
    .icon(no_column())
    .disabled(!enabled)
    .on_click(move |_, _, cx| {
        let _ = view.update(cx, |this, cx| this.act(Action::ShellInvoke(id), cx));
    })
}

// The Lucide drawings for submenus: the library only paints SVG in them, and the icon bundle
// included does not carry them.
const IMAGE_ICON: &[u8] = br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><rect width="18" height="18" x="3" y="3" rx="2" ry="2"/><circle cx="9" cy="9" r="2"/><path d="m21 15-3.086-3.086a2 2 0 0 0-2.828 0L6 21"/></svg>"#;
const ARCHIVE_ICON: &[u8] = br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><rect width="20" height="5" x="2" y="3" rx="1"/><path d="M4 8v11a2 2 0 0 0 2 2h12a2 2 0 0 0 2-2V8"/><path d="M10 12h4"/></svg>"#;
const GROUP_ICON: &[u8] = br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><path d="M12.83 2.18a2 2 0 0 0-1.66 0L2.6 6.08a1 1 0 0 0 0 1.83l8.58 3.91a2 2 0 0 0 1.66 0l8.58-3.9a1 1 0 0 0 0-1.83z"/><path d="M2 12a1 1 0 0 0 .58.91l8.6 3.91a2 2 0 0 0 1.65 0l8.58-3.9A1 1 0 0 0 22 12"/><path d="M2 17a1 1 0 0 0 .58.91l8.6 3.91a2 2 0 0 0 1.65 0l8.58-3.9A1 1 0 0 0 22 17"/></svg>"#;
const TAG_ICON: &[u8] = br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><path d="M12.586 2.586A2 2 0 0 0 11.172 2H4a2 2 0 0 0-2 2v7.172a2 2 0 0 0 .586 1.414l8.704 8.704a2.426 2.426 0 0 0 3.42 0l6.58-6.58a2.426 2.426 0 0 0 0-3.42z"/><circle cx="7.5" cy="7.5" r=".5" fill="currentColor"/></svg>"#;

/// Every row of the menus is this high, with or without an icon, with or without a submenu.
const ROW: f32 = 30.0;

/// Submenu rows are drawn by the library with a fixed height (26 px), smaller than ours
/// (30). It respects the size of an icon it is given, so it gets an invisible one 32 high and
/// zero wide. The other rows use `no_column` so the icon column the library reserves
/// takes nothing and everything stays flush left.
fn tall_icon() -> gpui_component::Icon {
    gpui_component::Icon::empty().w(px(0.0)).h(px(ROW))
}

fn no_column() -> gpui_component::Icon {
    gpui_component::Icon::empty().w(px(0.0)).h(px(0.0))
}

/// Paints the Windows commands in our menu, with their submenus.
fn shell_items(mut menu: PopupMenu, items: &[shellmenu::Entry], view: &WeakEntity<Explorer>, window: &mut Window, cx: &mut Context<PopupMenu>) -> PopupMenu {
    for entry in items {
        menu = match entry {
            shellmenu::Entry::Separator => menu.separator(),
            shellmenu::Entry::Command { id, label, enabled, icon } => menu.item(shell_item(view, label, *enabled, *id, icon.clone())),
            shellmenu::Entry::Submenu { label, items, .. } => {
                let (items, view) = (items.clone(), view.clone());
                menu.submenu_with_icon(Some(tall_icon()), indented(label), window, cx, move |m, w, c| shell_items(m, &items, &view, w, c))
            }
        };
    }
    menu
}

/// A submenu's text takes no icon: two em spaces (2 x 13.5 px) equal the 27 px of the
/// icon and its gap, and so it aligns with the other rows.
fn indented(label: &str) -> String {
    format!("\u{2003}\u{2003}\u{2009}{label}")
}

/// Lucide icon by name ("terminal", "git-branch"...); a generic one if it does not exist.
fn animation_for(config: &config::Config) -> f32 {
    let on = match config.general.animations {
        config::Animations::On => true,
        config::Animations::Off => false,
        config::Animations::Auto => theme::animations_enabled(),
    };
    talis_shared::controls::set_animated(on);
    if on { 0.18 } else { 0.0 }
}

/// 1234567 -> "1,234,567".
fn thousands(n: usize) -> String {
    let digits = n.to_string();
    let mut out = String::new();
    for (i, c) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i) % 3 == 0 {
            out.push(if crate::i18n::spanish() { '.' } else { ',' });
        }
        out.push(c);
    }
    out
}

/// `one` or `many` by the number, which goes where the `{}` is: never "1 items". Each is (English, Spanish).
fn counted(n: usize, one: (&'static str, &'static str), many: (&'static str, &'static str)) -> String {
    let (en, es) = if n == 1 { one } else { many };
    tr(en, es).replace("{}", &thousands(n))
}

fn items_count(n: usize) -> String {
    counted(n, ("{} item", "{} elemento"), ("{} items", "{} elementos"))
}

fn icon_by_name(name: &str) -> Lucide {
    Lucide::try_from(name.trim()).unwrap_or(Lucide::Terminal)
}

/// The color of a bar: with the acrylic look, what is behind the window shows through it.
fn bar_color(color: u32) -> gpui::Rgba {
    gpui::rgba(color << 8 | if theme::acrylic() { 0xbf } else { 0xff })
}

/// The color of what is written on: fields, tabs, cards and what is selected. It lets only a little light
/// through, so that it reads the same.
fn glass(color: u32) -> gpui::Rgba {
    gpui::rgba(color << 8 | if theme::acrylic() { 0x99 } else { 0xff })
}

/// The color of what holds the files. It lies over the window's own color, so little of it is enough to read on
/// and what is behind still shows.
fn content_color(color: u32) -> gpui::Rgba {
    gpui::rgba(color << 8 | if theme::acrylic() { 0x59 } else { 0xff })
}

/// Icon and text of a built-in action, for the menu and the toolbar.
fn builtin_meta(id: &str) -> Option<(Lucide, &'static str)> {
    use Lucide as L;
    Some(match id {
        "open" => (L::FolderOpen, tr("Open", "Abrir")),
        "open_in_tab" => (L::SquarePlus, tr("Open in new tab", "Abrir en pestaña nueva")),
        "open_with" => (L::AppWindow, tr("Open with…", "Abrir con…")),
        "pin" | "pin_here" => (L::Pin, tr("Pin to favorites", "Fijar en favoritos")),
        "unpin" => (L::PinOff, tr("Remove from favorites", "Quitar de favoritos")),
        "cut" => (L::Scissors, tr("Cut", "Cortar")),
        "copy" => (L::Copy, tr("Copy", "Copiar")),
        "paste" => (L::ClipboardPaste, tr("Paste", "Pegar")),
        "compress" => (L::Archive, tr("Compress to ZIP", "Comprimir en ZIP")),
        "extract" => (L::PackageOpen, tr("Extract here", "Extraer aquí")),
        "copy_path" => (L::Link, tr("Copy path", "Copiar ruta")),
        "rename" => (L::PenLine, tr("Rename", "Renombrar")),
        "delete" => (L::Trash2, tr("Delete", "Eliminar")),
        "properties" | "folder_properties" => (L::Info, tr("Properties", "Propiedades")),
        "send_qr" => (L::QrCode, tr("Transfer by QR", "Transferir por QR")),
        "verify_hash" => (L::ShieldCheck, tr("Verify SHA-256…", "Verificar SHA-256…")),
        "new_folder" => (L::FolderPlus, tr("New folder", "Nueva carpeta")),
        "undo" => (L::Undo2, tr("Undo", "Deshacer")),
        "redo" => (L::Redo2, tr("Redo", "Rehacer")),
        "select_all" => (L::CopyCheck, tr("Select all", "Seleccionar todo")),
        "reload" => (L::RotateCw, tr("Refresh", "Actualizar")),
        "back" => (L::ChevronLeft, tr("Back", "Atrás")),
        "forward" => (L::ChevronRight, tr("Forward", "Adelante")),
        "up" => (L::ChevronUp, tr("Up", "Subir")),
        "edit_address" => (L::TextCursorInput, tr("Type a path", "Escribir la ruta")),
        "new_tab" => (L::Plus, tr("New tab", "Pestaña nueva")),
        "close_tab" => (L::X, tr("Close tab", "Cerrar pestaña")),
        "toggle_hidden" => (L::EyeOff, tr("Show or hide hidden files", "Ver u ocultar archivos ocultos")),
        "toggle_view" => (L::LayoutGrid, tr("Change view", "Cambiar de vista")),
        "settings" => (L::Settings, tr("Settings", "Configuración")),
        "disk_usage" => (L::ChartPie, tr("Analyze space", "Analizar espacio")),
        "preview" => (L::Eye, tr("Preview", "Vista previa")),
        "deep_search" => (L::Search, tr("Search in subfolders", "Buscar en subcarpetas")),
        "search_everywhere" => (L::HardDrive, tr("Search the whole computer", "Buscar en todo el equipo")),
        "split_view" => (L::Columns2, tr("Split view", "Vista dividida")),
        "preview_panel" => (L::PanelRight, tr("Preview panel", "Panel de vista previa")),
        "add_to_tray" => (L::Inbox, tr("Add to the tray", "Añadir a la bandeja")),
        _ => return None,
    })
}

/// A context menu row already resolved, ready to paint with the window at hand.
enum MenuPart {
    Separator,
    /// Icon, text, shortcut, action and, if destructive, its color.
    Entry(Lucide, SharedString, SharedString, Action, Option<u32>),
    /// A custom submenu and, if it has one, its icon (the SVG drawing).
    Group(SharedString, Option<&'static [u8]>, Vec<MenuPart>),
    Windows(Vec<shellmenu::Entry>),
    /// "More options" of an item: opens the second menu.
    More(WeakEntity<Explorer>),
    /// Windows entries placed directly in the menu (the "New ▸" of the background).
    Shell(Vec<shellmenu::Entry>),
}

/// Right click on a drive: our own (open and pin) and below what Windows offers for it.
fn drive_menu(menu: PopupMenu, view: &WeakEntity<Explorer>, root: &Path, window: &mut Window, cx: &mut Context<PopupMenu>) -> PopupMenu {
    let Some(this) = view.upgrade() else {
        return menu;
    };
    let app = &this.read(cx).app;
    let entry = |icon, label: &'static str, action| MenuPart::Entry(icon, label.into(), SharedString::default(), action, None);
    let root = root.to_owned();
    let mut parts = vec![
        entry(Lucide::FolderOpen, tr("Open", "Abrir"), Action::Go(root.clone())),
        entry(Lucide::SquarePlus, tr("Open in new tab", "Abrir en pestaña nueva"), Action::OpenInTab(root.clone())),
        entry(Lucide::AppWindow, tr("Open in new window", "Abrir en ventana nueva"), Action::OpenInWindow(root.clone())),
        entry(Lucide::ChartPie, tr("Analyze space", "Analizar espacio"), Action::ShowUsage(root.clone())),
        entry(Lucide::Files, tr("Find duplicates", "Buscar duplicados"), Action::FindDuplicates(root.clone())),
        match app.favorites.contains(&root) {
            true => entry(Lucide::PinOff, tr("Remove from favorites", "Quitar de favoritos"), Action::Unpin(root)),
            false => entry(Lucide::Pin, tr("Pin to favorites", "Fijar en favoritos"), Action::Pin(root)),
        },
        MenuPart::Separator,
    ];
    parts.push(MenuPart::Shell(app.shell_items.clone()));
    let height = window.viewport_size().height * 0.85;
    assemble(menu.min_w(px(230.0)).max_h(height), parts, view, window, cx)
}

/// From which path segment to show so it fits in `room` pixels. The last one always shows.
fn first_crumb(labels: &[String], room: f32) -> usize {
    // Rough width: text, margins and the arrow before it.
    let wide = |label: &String| (label.chars().count() as f32 * 8.0 + 20.0).min(220.0) + 26.0;
    // Room for the "…" segment.
    let mut used = 50.0;
    let mut first = labels.len().saturating_sub(1);
    for (i, label) in labels.iter().enumerate().rev() {
        used += wide(label);
        if used > room {
            break;
        }
        first = i;
    }
    first
}

#[cfg(test)]
mod tests {
    use super::Glide;

    #[test]
    fn a_glide_goes_to_its_goal_and_stays_there() {
        let mut glide = Glide::new(false);
        // At rest it does not move on its own.
        assert!(!glide.step(false, 0.2) && glide.value == 0.0);
        std::thread::sleep(std::time::Duration::from_millis(10));
        // A very short glide is over at the first step; without animations it is at once.
        assert!(!glide.step(true, 0.001) && glide.value == 1.0);
        assert!(!glide.step(false, 0.0) && glide.value == 0.0);
        // Turning around in the middle goes back from where it is.
        glide.value = 0.5;
        assert!((glide.eased() - 0.5).abs() < 1e-6);
        std::thread::sleep(std::time::Duration::from_millis(10));
        assert!(glide.step(false, 100.0) && glide.value < 0.5 && glide.value > 0.49);
    }

    #[test]
    fn group_titles_do_not_shift_rows() {
        // Two groups: rows 0-1 and 2-4.
        let header = |line, row| Header { line, row, label: "".into() };
        let headers = [header(0, 0), header(3, 2)];
        let lines: Vec<_> = (0..7).map(|line| line_at(&headers, line)).collect();
        assert_eq!(lines, [Ok(0), Err(0), Err(1), Ok(1), Err(2), Err(3), Err(4)]);
        assert_eq!([0, 1, 2, 4].map(|row| line_of(&headers, row)), [1, 2, 4, 6]);
    }

    use super::*;

    #[test]
    fn the_rectangle_takes_what_it_touches() {
        // List: from the middle of the second row to the middle of the third, dragging upwards.
        assert_eq!(swept((500.0, 75.0), (300.0, 45.0), 10, 1, (800.0, 30.0), 0.0), [1, 2]);
        // 3-column grid: the first two of the first two lines.
        assert_eq!(swept((10.0, 10.0), (150.0, 150.0), 8, 3, (100.0, 100.0), 4.0), [0, 1, 3, 4]);
        // In the gap between cells or below the last one there is nothing.
        assert!(swept((101.0, 0.0), (103.0, 90.0), 8, 3, (100.0, 100.0), 4.0).is_empty());
        assert!(swept((0.0, 400.0), (300.0, 500.0), 8, 3, (100.0, 100.0), 4.0).is_empty());
    }

    #[test]
    fn the_path_shows_only_the_segments_that_fit() {
        let labels: Vec<String> = ["C:", "s", "430283232269", "scratchpad", "show"].map(String::from).into();
        assert_eq!(first_crumb(&labels, 2000.0), 0);
        assert_eq!(first_crumb(&labels, 420.0), 2);
        assert_eq!(first_crumb(&labels, 10.0), 4);
    }
}

/// Shortcuts are shown without `.lnk`, as in Windows.
/// A password box: what is typed shows as dots until the eye is clicked.
fn password_field(input: &Entity<InputState>, id: &'static str, hidden: bool, p: &Palette, toggle: impl Fn(&gpui::ClickEvent, &mut Window, &mut gpui::App) + 'static) -> Div {
    let tip = if hidden { tr("Show the password", "Ver la contraseña") } else { tr("Hide the password", "Ocultar la contraseña") };
    let eye = icon_button(id, if hidden { Lucide::Eye } else { Lucide::EyeOff }, tip, true, p).size(px(28.0)).cursor_pointer().on_click(toggle);
    div().flex().items_center().h(px(36.0)).px(px(6.0)).rounded(px(theme::round(8.0))).bg(glass(p.field)).child(talis_shared::controls::field(input)).child(eye)
}

fn shown_name(name: &str) -> String {
    match name.len().checked_sub(4).and_then(|at| name.split_at_checked(at)) {
        Some((stem, ext)) if !stem.is_empty() && ext.eq_ignore_ascii_case(".lnk") => stem.to_owned(),
        _ => name.to_owned(),
    }
}

/// Asks Windows for the commands of the selection (after a moment, so the "Loading..." row is seen first) and
/// puts them in the submenu that is open.
fn load_more(view: &WeakEntity<Explorer>, menu: &Entity<PopupMenu>, window: &mut Window, cx: &mut gpui::App) {
    let (view, menu) = (view.clone(), menu.clone());
    window
        .spawn(cx, async move |cx| {
            cx.background_executor().timer(Duration::from_millis(30)).await;
            let _ = cx.update(|window, cx| {
                let Ok(parts) = view.update(cx, |this, _| {
                    this.app.refresh_shell();
                    this.more_parts()
                }) else {
                    return;
                };
                let height = window.viewport_size().height * 0.85;
                menu.update(cx, |menu, cx| menu.rebuild(window, cx, move |m, w, c| assemble(m.min_w(px(230.0)).max_h(height), parts, &view, w, c)));
            });
        })
        .detach();
}

/// Builds the rows into the menu, with its submenus.
fn assemble(mut menu: PopupMenu, parts: Vec<MenuPart>, view: &WeakEntity<Explorer>, window: &mut Window, cx: &mut Context<PopupMenu>) -> PopupMenu {
    for part in parts {
        menu = match part {
            MenuPart::Separator => menu.separator(),
            MenuPart::Entry(icon, label, shortcut, action, color) => menu.item(menu_item_colored(view, icon, label, shortcut, action, color)),
            MenuPart::Group(label, drawing, inner) => {
                let view = view.clone();
                // The other rows start 4 px further in (the empty icon column and its gap): the drawing
                // shifts the same. Without a drawing, both gaps.
                let (icon, label) = match drawing {
                    Some(svg) => (tall_icon().data(svg).w(px(15.0)).ml(px(4.0)), format!("\u{2002}\u{200A}{label}")),
                    None => (tall_icon(), indented(&label)),
                };
                menu.submenu_with_icon(Some(icon), label, window, cx, move |m, w, c| assemble(m, inner.clone_parts(), &view, w, c))
            }
            MenuPart::Shell(items) => shell_items(menu, &items, view, window, cx),
            // A submenu like the others, but Windows is only asked for its commands once it is shown
            // (every extension installed answers, and that takes a while).
            MenuPart::More(view) => {
                let started = Rc::new(Cell::new(false));
                menu.submenu_with_icon(Some(tall_icon()), indented(tr("More options", "Más opciones")), window, cx, move |m, _, c| {
                    let (shown, view, started) = (c.entity(), view.clone(), started.clone());
                    m.min_w(px(230.0)).item(
                        PopupMenuItem::element(move |window, cx| {
                            // Drawn only when the submenu opens: the first time, the commands are asked for.
                            if !started.replace(true) {
                                load_more(&view, &shown, window, cx);
                            }
                            div().flex().items_center().w_full().h(px(ROW)).text_color(gpui::hsla(0.0, 0.0, 0.6, 1.0)).child(tr("Loading...", "Cargando..."))
                        })
                        .icon(no_column())
                        .disabled(true),
                    )
                })
            }
            // Windows ones go apart, in a submenu: that way our own menu stays short.
            MenuPart::Windows(items) => {
                let view = view.clone();
                menu.submenu_with_icon(Some(tall_icon()), indented(tr("More options", "Más opciones")), window, cx, move |m, w, c| {
                    let height = w.viewport_size().height * 0.85;
                    shell_items(m.max_h(height), &items, &view, w, c)
                })
            }
        };
    }
    menu
}

trait CloneParts {
    fn clone_parts(&self) -> Vec<MenuPart>;
}

impl CloneParts for Vec<MenuPart> {
    fn clone_parts(&self) -> Vec<MenuPart> {
        self.iter().map(MenuPart::duplicate).collect()
    }
}

impl MenuPart {
    fn duplicate(&self) -> MenuPart {
        match self {
            MenuPart::Separator => MenuPart::Separator,
            MenuPart::Entry(i, l, s, a, c) => MenuPart::Entry(*i, l.clone(), s.clone(), a.clone(), *c),
            MenuPart::Group(l, d, inner) => MenuPart::Group(l.clone(), *d, inner.clone_parts()),
            MenuPart::Windows(items) => MenuPart::Windows(items.clone()),
            MenuPart::More(view) => MenuPart::More(view.clone()),
            MenuPart::Shell(items) => MenuPart::Shell(items.clone()),
        }
    }
}

fn menu_item(view: &WeakEntity<Explorer>, icon: Lucide, label: impl Into<SharedString>, shortcut: impl Into<SharedString>, action: Action) -> PopupMenuItem {
    menu_item_colored(view, icon, label, shortcut, action, None)
}

/// Like `menu_item`; with a color, icon and text take that color (destructive actions).
fn menu_item_colored(
    view: &WeakEntity<Explorer>,
    icon: Lucide,
    label: impl Into<SharedString>,
    shortcut: impl Into<SharedString>,
    action: Action,
    color: Option<u32>,
) -> PopupMenuItem {
    let view = view.clone();
    let label: SharedString = label.into();
    let shortcut: SharedString = shortcut.into();
    PopupMenuItem::element(move |_, _| {
        div()
            .flex()
            .items_center()
            .w_full()
            .pr(px(6.0))
            .gap(px(12.0))
            .h(px(ROW))
            .when_some(color, |d, c| d.text_color(rgb(c)))
            .child(lucide(icon, 15.0))
            .child(label.clone())
            .child(div().ml_auto().pl(px(24.0)).text_size(px(11.5)).opacity(0.6).child(shortcut.clone()))
    })
    .icon(no_column())
    .on_click(move |_, _, cx| {
        let _ = view.update(cx, |this, cx| this.act(action.clone(), cx));
    })
}

impl Explorer {
    fn new(saved: &str, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let (wake, mut woken) = unbounded();
        system::listen(Wake(wake.clone()));
        let mut app = App::new(Wake(wake));
        app.restore(saved);
        // Only the installed one updates itself; a build or a download does not.
        if system::installed() {
            let (state, wake) = (app.update.clone(), app.wake.clone());
            std::thread::spawn(move || {
                if let Some(release) = update::check(&crate::RELEASES) {
                    *state.lock().unwrap() = update::State::Ready(release);
                    wake.ping();
                }
            });
        }
        app.open_arg();
        // What was asked for while there was no window (the program was running in the background).
        app.receive_opened();
        app.load();
        // When the window opens the list appears already in place: the rise is for folder changes.
        app.fresh = false;
        app.changed = Instant::now().checked_sub(Duration::from_secs(60)).unwrap_or(app.changed);
        app.refresh_volumes();
        // Space also changes from outside: ask only that of the listed drives, and repaint if it did.
        cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(Duration::from_secs(5)).await;
                let Ok(volumes) = this.update(cx, |this, _| this.app.volumes.clone()) else {
                    break;
                };
                let roots: Vec<PathBuf> = volumes.lock().map(|v| v.iter().map(|d| d.root.clone()).collect()).unwrap_or_default();
                // One at a time: a slow network drive delays the next look instead of piling them up.
                let found = cx.background_executor().spawn(async move { roots.into_iter().map(|r| (crate::space(&r), r)).collect::<Vec<_>>() }).await;
                let mut changed = false;
                if let Ok(mut list) = volumes.lock() {
                    for ((total, free), root) in found {
                        if let Some(d) = list.iter_mut().find(|d| d.root == root && (d.total, d.free) != (total, free)) {
                            (d.total, d.free, changed) = (total, free, true);
                        }
                    }
                }
                let alive = this.update(cx, |this, cx| {
                    if this.app.vault_idle() || changed {
                        cx.notify();
                    }
                });
                if alive.is_err() {
                    break;
                }
            }
        })
        .detach();
        // What other threads finish arrives here.
        cx.spawn_in(window, async move |this, cx| {
            while woken.next().await.is_some() {
                while woken.try_recv().is_ok() {}
                let alive = this.update_in(cx, |this, window, cx| {
                    this.app.poll();
                    // Here and not when painting: a minimized window is not painted.
                    if std::mem::take(&mut this.app.front) {
                        window.activate_window();
                    }
                    // config.toml was reloaded: theme and animations apply at once.
                    if std::mem::take(&mut this.app.config_applied) {
                        this.apply_config(window, cx);
                    }
                    cx.notify();
                });
                if alive.is_err() {
                    break;
                }
            }
        })
        .detach();

        let address = cx.new(|cx| InputState::new(window, cx));
        let search = cx.new(|cx| InputState::new(window, cx).placeholder(tr("Search", "Buscar")));
        let name = cx.new(|cx| InputState::new(window, cx));
        let secret = cx.new(|cx| InputState::new(window, cx).masked(true).placeholder(tr("Password", "Contraseña")));
        let repeat = cx.new(|cx| InputState::new(window, cx).masked(true).placeholder(tr("Repeat the password", "Repite la contraseña")));
        let find = cx.new(|cx| InputState::new(window, cx));
        let net_server = cx.new(|cx| InputState::new(window, cx));
        let net_user = cx.new(|cx| InputState::new(window, cx).placeholder(tr("name or DOMAIN\\name", "nombre o DOMINIO\\nombre")));
        let net_pass = cx.new(|cx| InputState::new(window, cx).masked(true).placeholder(tr("Password", "Contraseña")));
        let subscriptions = vec![
            cx.subscribe_in(&secret, window, |this, input, event: &InputEvent, _, cx| {
                match event {
                    InputEvent::Change => {
                        if let Some(Dialog::NewVault(_, text, _, _) | Dialog::Unlock(_, text, _)) = &mut this.app.dialog {
                            *text = input.read(cx).value().to_string();
                        }
                    }
                    InputEvent::PressEnter { .. } if matches!(this.app.dialog, Some(Dialog::Unlock(..))) => this.app.resolve(true, None),
                    _ => {}
                }
                cx.notify();
            }),
            cx.subscribe_in(&repeat, window, |this, input, event: &InputEvent, _, cx| {
                match event {
                    InputEvent::Change => {
                        if let Some(Dialog::NewVault(_, _, text, _)) = &mut this.app.dialog {
                            *text = input.read(cx).value().to_string();
                        }
                    }
                    InputEvent::PressEnter { .. } => this.app.resolve(true, None),
                    _ => {}
                }
                cx.notify();
            }),
            cx.subscribe_in(&address, window, |this, input, event: &InputEvent, window, cx| {
                match event {
                    InputEvent::PressEnter { .. } => {
                        let typed = input.read(cx).value().trim().trim_matches('"').to_owned();
                        this.app.editing_address = false;
                        this.app.address_stale = true;
                        window.focus(&this.focus, cx);
                        let path = std::env::var_os("PATH").unwrap_or_default();
                        match ops::address(&this.app.dir(), &typed, &path) {
                            ops::Address::Go(to) => this.act(Action::Go(to), cx),
                            ops::Address::Run(program, args) => {
                                if !crate::launcher::shell_execute_in("open", program.as_os_str(), &args, this.app.dir().as_os_str()) {
                                    this.app.dialog = Some(Dialog::Message(trf!("Could not run \"{typed}\".", "No se pudo ejecutar «{typed}».")));
                                }
                                cx.notify();
                            }
                        }
                    }
                    InputEvent::Blur => {
                        this.app.editing_address = false;
                        this.app.address_stale = true;
                        cx.notify();
                    }
                    _ => {}
                }
            }),
            cx.subscribe_in(&search, window, |this, input, event: &InputEvent, window, cx| {
                match event {
                    InputEvent::Change => {
                        let typed = input.read(cx).value().to_string();
                        this.search_changed(typed, cx);
                    }
                    InputEvent::PressEnter { .. } => {
                        // With the list open, Enter takes what is picked.
                        if !this.suggestions(window, cx).1.is_empty() {
                            return this.accept_suggestion(this.suggest_picked, window, cx);
                        }
                        window.focus(&this.focus, cx);
                        this.act(Action::DeepSearch, cx);
                    }
                    _ => {}
                }
            }),
            cx.subscribe_in(&find, window, |this, _, event: &InputEvent, _, cx| match event {
                InputEvent::Change => {
                    if let Some(finder) = &mut this.finder {
                        finder.picked = 0;
                    }
                    cx.notify();
                }
                InputEvent::PressEnter { .. } => this.finder_accept(cx),
                _ => {}
            }),
            cx.subscribe_in(&name, window, |this, input, event: &InputEvent, _, cx| match event {
                InputEvent::Change => {
                    let value = input.read(cx).value().to_string();
                    if let Some(
                        Dialog::Rename(_, text) | Dialog::NewFolder(text) | Dialog::BulkRename(_, text) | Dialog::Hash(_, _, text) | Dialog::Properties(_, _, text, _) | Dialog::NewVault(text, ..),
                    ) = &mut this.app.dialog
                    {
                        *text = value;
                    }
                    cx.notify();
                }
                InputEvent::PressEnter { .. } => {
                    this.app.resolve(true, None);
                    cx.notify();
                }
                _ => {}
            }),
            cx.observe_window_appearance(window, |this, window, cx| {
                this.follow_appearance(window, cx);
            }),
        ];
        let focus = cx.focus_handle();
        window.focus(&focus, cx);
        let config_now = app.config.clone();
        let folded = app.folded;
        let mut this = Self {
            app,
            focus,
            address,
            search,
            name,
            secret,
            repeat,
            shown: [false; 2],
            suggest_picked: 0,
            suggest_hidden: false,
            suggest_since: None,
            suggest_scroll: Default::default(),
            find,
            finder: None,
            finder_focused: false,
            filter_open: None,
            filter_closed: None,
            net: None,
            net_server,
            net_user,
            net_pass,
            editing_layout: false,
            sidebar_glide: Glide::new(config_now.layout.collapsed),
            section_glides: folded.map(|folded| Glide::new(!folded)),
            preview_glide: Glide::new(false),
            tray_glide: Glide::new(false),
            scroll: UniformListScrollHandle::new(),
            scroll_other: UniformListScrollHandle::new(),
            flipped: false,
            me: cx.weak_entity(),
            sidebar_menu: None,
            card_menu: None,
            filter_shown: None,
            tab_born: None,
            tab_leaving: None,
            tab_waiting: false,
            tab_moved: None,
            usage_hover: None,
            usage_chart: None,
            split_ratio: 0.5,
            closing: None,
            rows: Vec::new(), targets: Rc::default(), headers: Vec::new(), tab_pressed: None,
            context: None,
            columns: [380.0, 150.0, 130.0],
            dialog_focused: false,
            dark: true,
            animation: animation_for(&config_now),
            ticking: false,
            job_collapsed: false,
            last_click: None,
            settings: settings::State::default(),
            dragging: None, press: Point::default(), marquee: None,
            _subscriptions: subscriptions,
        };
        cx.set_reduce_motion(this.animation == 0.0);
        this.follow_appearance(window, cx);
        this
    }

    /// Applies what of the settings is not read while painting: theme and animations.
    fn apply_config(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.animation = animation_for(&self.app.config);
        cx.set_reduce_motion(self.animation == 0.0);
        self.follow_appearance(window, cx);
    }

    /// The rows and selection of the current pane, for this frame.
    fn refresh_rows(&mut self) {
        self.rows = self.app.visible();
        self.targets = self.app.targets().into();
        let group = self.app.grouping();
        let mut headers: Vec<Header> = Vec::new();
        if group != Group::None {
            // shortcut: the title of each row is computed every frame; with huge folders, store it.
            let today = local_date(SystemTime::now()).unwrap_or_default();
            for (row, &i) in self.rows.iter().enumerate() {
                let label = group.of(&self.app.entries[i], today).1;
                if headers.last().is_none_or(|h| h.label != label) {
                    headers.push(Header { line: row + headers.len(), row, label: label.into() });
                }
            }
        }
        if !self.app.grid && self.app.shown() == Some(extras::Shown::Duplicates) {
            if let Ok(sets) = self.app.dupes.lock() {
                let set_of = |i: usize| sets.get(&self.app.entries[i].path).copied();
                let mut count = HashMap::new();
                self.rows.iter().for_each(|&i| *count.entry(set_of(i)).or_insert(0usize) += 1);
                let mut last = None;
                for (row, &i) in self.rows.iter().enumerate() {
                    let set = set_of(i);
                    if last != Some(set) {
                        let size = format_size(self.app.entries[i].size);
                        let label = counted(count[&set], ("{} identical file of that size", "{} archivo igual"), ("{} identical files", "{} archivos iguales"));
                        headers.push(Header { line: row + headers.len(), row, label: format!("{label}, {size}").into() });
                        last = Some(set);
                    }
                }
            }
        }
        self.headers = headers;
    }

    /// Makes the other split view pane "the current one" (and recomputes its rows).
    fn swap_panes(&mut self) {
        self.app.swap_pane();
        std::mem::swap(&mut self.scroll, &mut self.scroll_other);
        self.refresh_rows();
    }

    /// The user pressed in pane `slot`: it becomes the active one. The search box and the address
    /// bar belong to one pane only, so they are brought up to date for the new one.
    fn activate_pane(&mut self, slot: usize, cx: &mut Context<Self>) {
        if self.app.other.is_none() || slot == self.app.active || self.closing.is_some() {
            return;
        }
        // A search of the pane being left is closed (the box empties): back to its folder.
        if self.app.deep.is_some() {
            self.app.load();
        }
        self.swap_panes();
        self.app.search.clear();
        self.app.clear_search = true;
        self.app.address_stale = true;
        (self.app.search_everywhere, self.app.search_contents) = (false, false);
        self.context = None;
        cx.notify();
    }

    /// Closes pane `slot` of the split view: the other stays as a normal view. With animations, the
    /// closed one shrinks while the other expands, and at the end it is removed (`finish_close`).
    fn close_pane(&mut self, slot: usize, cx: &mut Context<Self>) {
        if self.app.other.is_none() || self.closing.is_some() {
            return;
        }
        // If it is the active one, the one that stays becomes active now: what gets removed is always "the other".
        if slot == self.app.active {
            self.activate_pane(slot ^ 1, cx);
        }
        if self.animation > 0.0 {
            self.closing = Some(Instant::now());
        } else {
            self.finish_close();
        }
        cx.notify();
    }

    /// Removes the inactive pane and leaves a single view.
    fn finish_close(&mut self) {
        self.app.other = None;
        self.app.active = 0;
        self.flipped = false;
        self.closing = None;
        self.scroll_other = UniformListScrollHandle::new();
    }

    /// Runs `f` with the state of pane `slot` as current, and leaves it as it was. Rows are
    /// drawn later, when another pane may be active: each list asks for its own.
    fn with_slot<R>(&mut self, slot: usize, f: impl FnOnce(&mut Self) -> R) -> R {
        if self.app.other.is_none() || slot == self.app.active {
            return f(self);
        }
        self.swap_panes();
        let result = f(self);
        self.swap_panes();
        result
    }

    /// A split view pane: its folder on top (highlighted if active), with its ✕ to close it and
    /// draggable there to switch sides, and its list below.
    fn pane_frame(&self, slot: usize, width: f32, title: String, list: Div, active: bool, p: &Palette, cx: &mut Context<Self>) -> Stateful<Div> {
        let wash = theme::drop_wash(p);
        let ghost = title.clone();
        div()
            .id(format!("pane{slot}"))
            .flex()
            .flex_col()
            .flex_none()
            .w(px(width))
            .min_h_0()
            .overflow_hidden()
            // Before the click reaches a row or a button, that pane becomes the active one.
            .capture_any_mouse_down(cx.listener(move |this, _, _, cx| this.activate_pane(slot, cx)))
            // Dragging files over it shows where they will be dropped.
            .drag_over::<DragFiles>(move |s, _, _, _| s.bg(wash))
            // Dropping another pane here swaps its side with this one.
            .drag_over::<DragPane>(move |s, _, _, _| s.bg(wash))
            .on_drop(cx.listener(move |this, dragged: &DragPane, _, cx| {
                if dragged.0 != slot {
                    this.flipped = !this.flipped;
                    cx.notify();
                }
            }))
            .child(
                div()
                    .id(format!("header{slot}"))
                    .flex()
                    .flex_none()
                    .items_center()
                    .gap(px(6.0))
                    .h(px(30.0))
                    .pl(px(12.0))
                    .pr(px(4.0))
                    .border_b_2()
                    .border_color(rgb(if active { p.accent_text } else { p.line }))
                    .text_size(px(12.5))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(rgb(if active { p.text } else { p.dim }))
                    .on_drag(DragPane(slot), move |_, at, _, cx| cx.new(|_| Ghost { what: ghost.clone(), at }))
                    .child(lucide(Lucide::Folder, 13.0).text_color(rgb(if active { p.accent_text } else { p.dim })))
                    .child(div().flex_1().min_w_0().truncate().child(title))
                    .child(icon_button(format!("close-pane{slot}"), Lucide::X, tr("Close this pane", "Cerrar este panel"), true, p).size(px(22.0)).cursor_pointer().on_click(cx.listener(move |this, _, _, cx| this.close_pane(slot, cx)))),
            )
            .child(list)
    }

    fn follow_appearance(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        use gpui::WindowAppearance::{Dark, VibrantDark};
        self.dark = match self.app.config.general.theme {
            config::Theme::Dark => true,
            config::Theme::Light => false,
            config::Theme::Auto => matches!(window.appearance(), Dark | VibrantDark),
        };
        theme::apply(self.dark, window, cx);
        let acrylic = theme::acrylic();
        if acrylic {
            // The window itself must not paint: each part does, and the bars only halfway.
            Theme::update(cx, |theme| theme.colors.background = gpui::transparent_black());
        }
        // Only when it changes: this also runs on every movement in the color picker.
        static APPLIED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
        if APPLIED.swap(acrylic, Relaxed) != acrylic {
            window.set_background_appearance(if acrylic { gpui::WindowBackgroundAppearance::Blurred } else { gpui::WindowBackgroundAppearance::Opaque });
        }
        if let Ok(RawWindowHandle::Win32(handle)) = HasWindowHandle::window_handle(window).map(|h| h.as_raw()) {
            let hwnd = handle.hwnd.get();
            // Outside the repaint: it resizes the window.
            cx.spawn(async move |_, _| crate::frame::borderless(hwnd, acrylic)).detach();
        }
        cx.notify();
    }

    fn save(&self, window: &Window) {
        if self.app.solo {
            return;
        }
        let (bounds, max) = match window.window_bounds() {
            WindowBounds::Windowed(b) => (b, 0),
            WindowBounds::Maximized(b) | WindowBounds::Fullscreen(b) => (b, 1),
        };
        let text = format!(
            "{}window={},{},{},{},{max}\n",
            self.app.state(),
            f32::from(bounds.origin.x),
            f32::from(bounds.origin.y),
            f32::from(bounds.size.width),
            f32::from(bounds.size.height),
        );
        let file = state_file();
        // If it cannot be saved, next time it starts from scratch.
        if let Some(dir) = file.parent() {
            let _ = fs::create_dir_all(dir).and_then(|()| fs::write(&file, text));
        }
    }

    /// Closing halfway through a copy would leave incomplete files.
    fn may_close(&mut self, window: &Window) -> bool {
        if self.app.job.is_some() {
            return false;
        }
        self.app.finish_delete();
        if !self.app.binning.is_empty() {
            let why = tr("Still sending to the Recycle Bin. Close again in a moment.", "Todavía se está enviando a la Papelera. Se puede cerrar en un momento.");
            self.app.dialog = Some(Dialog::Message(why.to_owned()));
            self.app.wake.ping();
            return false;
        }
        self.app.drop_quick();
        self.save(window);
        true
    }

    fn act(&mut self, action: Action, cx: &mut Context<Self>) {
        // A tab still on its way out goes first, and the ones after it move one place.
        let gone = self.tab_leaving.map(|(i, _)| i);
        self.finish_tab();
        let shift = |i: usize| if gone.is_some_and(|g| i > g) { i - 1 } else { i };
        let action = match action {
            Action::CloseTab(i) => Action::CloseTab(shift(i)),
            Action::SwitchTab(i) => Action::SwitchTab(shift(i)),
            Action::MoveTab(from, to) => Action::MoveTab(shift(from), shift(to)),
            other => other,
        };
        let tabs = self.app.tabs.len();
        match action {
            Action::NewTab => self.open_finder(false),
            Action::CloseTab(i) if self.animation > 0.0 && tabs > 1 && i < tabs => {
                // The next one shows at once, while this one narrows.
                if i == self.app.current {
                    self.app.apply(Action::SwitchTab(if i + 1 < tabs { i + 1 } else { i - 1 }));
                }
                // Still until the next folder is on screen: drawing it would eat the movement.
                self.tab_leaving = Some((i, Instant::now() + Duration::from_secs(1)));
                self.tab_waiting = true;
            }
            Action::MoveTab(from, to) => {
                self.app.apply(Action::MoveTab(from, to));
                if from != to && from < tabs && to < tabs && self.app.tabs.len() == tabs {
                    self.tab_moved = Some((from, to, Instant::now()));
                }
            }
            action => self.app.apply(action),
        }
        if self.app.tabs.len() == tabs + 1 {
            self.tab_born = Some((tabs, Instant::now()));
        }
        // Without split view there are no sides to swap (also if closed with the button or shortcut).
        if self.app.other.is_none() && (self.flipped || self.closing.is_some()) {
            self.flipped = false;
            self.closing = None;
            self.scroll_other = UniformListScrollHandle::new();
        }
        cx.notify();
    }

    fn finish_tab(&mut self) {
        if let Some((i, _)) = self.tab_leaving.take() {
            self.app.apply(Action::CloseTab(i));
            (self.tab_born, self.tab_moved) = (None, None);
        }
    }

    /// How far a popup window animation is, from 0 to 1.
    fn progress(&self, since: Instant) -> f32 {
        (since.elapsed().as_secs_f32() / (self.animation * 1.3).max(0.001)).min(1.0)
    }

    fn key(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        // Any key (Esc, for instance) closes the open menu: the row stops being highlighted.
        if self.sidebar_menu.take().is_some() | self.card_menu.take().is_some() {
            cx.notify();
        }
        // Typing in a field, the keys belong to the field.
        if !self.focus.is_focused(window) {
            return;
        }
        let key = event.keystroke.key.as_str();
        let mods = event.keystroke.modifiers;
        let (ctrl, shift, alt) = (mods.control, mods.shift, mods.alt);
        // On the Settings screen, the next key sets the shortcut being recorded.
        if let Some(target) = self.settings.recording.take() {
            cx.stop_propagation();
            if key != "escape" {
                self.set_shortcut(window, cx, &target, Some(settings::shortcut_text(ctrl, shift, alt, key)));
            }
            cx.notify();
            return;
        }
        if self.editing_layout {
            if key == "escape" {
                self.editing_layout = false;
                cx.notify();
            }
            return;
        }
        if self.net.as_ref().is_some_and(|n| n.closing.is_none()) {
            match key {
                "escape" => self.close_network(),
                "enter" => self.connect_network(cx),
                _ => {}
            }
            cx.notify();
            return;
        }
        if self.finder.as_ref().is_some_and(|f| f.closing.is_none()) {
            if key == "escape" {
                self.close_finder();
                cx.notify();
            }
            return;
        }
        let app = &mut self.app;
        if let Some(dialog) = &app.dialog {
            // In "Already exists" one must choose on purpose.
            let plain = matches!(dialog, Dialog::Delete(_) | Dialog::Message(_) | Dialog::Properties(..) | Dialog::Phone(_) | Dialog::Hash(..));
            // In a text field Enter is the field's.
            let typing = matches!(dialog, Dialog::Properties(..)) && gpui::Focusable::focus_handle(self.name.read(cx), cx).is_focused(window);
            match key {
                "escape" => app.resolve(false, None),
                "enter" if plain && !typing => app.resolve(true, None),
                _ => {}
            }
            cx.notify();
            return;
        }
        // Typing a name, space is part of it.
        let typing = !app.typed.0.is_empty() && app.typed.1.elapsed() < Duration::from_secs(1);
        let previewing = app.quick.as_ref().is_some_and(|q| q.closing.is_none());
        let up = if app.grid { app.grid_cols as isize } else { 1 };
        let step = |delta| Some(Action::Step(delta, mods));
        let action = match key {
            "escape" if previewing => {
                app.close_quick();
                cx.notify();
                return;
            }
            "escape" if app.shown() == Some(extras::Shown::Duplicates) => Some(Action::CloseDuplicates),
            "space" if !typing => Some(Action::Preview),
            "up" if !alt => step(-up),
            "down" if !alt => step(up),
            "left" if !alt && (app.grid || previewing) => step(-1),
            "right" if !alt && (app.grid || previewing) => step(1),
            // With the preview open you only move from one file to another.
            _ if previewing => None,
            // Everything else depends on the settings: built-in shortcuts (changeable) and custom commands.
            _ => {
                // While typing a name to jump to it, a lone letter triggers nothing.
                let bound = if typing && !ctrl && !alt { None } else { app.config.binding_for(key, ctrl, shift, alt) };
                match bound {
                    Some(config::Binding::Builtin(id)) => app.builtin_action(&id, None),
                    Some(config::Binding::Command(id)) => Some(Action::RunCommand(id)),
                    None if !ctrl && !alt => event.keystroke.key_char.clone().filter(|c| typing || !c.trim().is_empty()).map(Action::Type),
                    None => None,
                }
            }
        };
        if let Some(action) = action {
            cx.stop_propagation();
            self.act(action, cx);
        }
    }

    /// Drop `sources` on folder `dir`.
    fn drop_files(&mut self, sources: Vec<PathBuf>, dir: PathBuf, copy: bool, cx: &mut Context<Self>) {
        self.app.spring = None;
        // Dropping into its own folder does nothing.
        let moves_nothing = sources.iter().all(|s| s.parent() == Some(&dir));
        if !sources.contains(&dir) && (copy || !moves_nothing) {
            self.app.transfer_to(sources, dir, !copy);
        }
        cx.notify();
    }

    /// Waiting over a folder while dragging opens it.
    fn hover_drag(&mut self, dir: &Path, inside: bool, cx: &mut Context<Self>) {
        let waiting = self.app.spring.as_ref().is_some_and(|(p, _)| p == dir);
        if !inside {
            if waiting {
                self.app.spring = None;
            }
        } else if !waiting {
            self.app.spring = Some((dir.to_owned(), Instant::now()));
            cx.spawn(async move |this, cx| {
                cx.background_executor().timer(Duration::from_millis(800)).await;
                let _ = this.update(cx, |this, cx| this.spring_open(cx));
            })
            .detach();
        }
    }

    fn spring_open(&mut self, cx: &mut Context<Self>) {
        let Some((over, since)) = self.app.spring.clone() else {
            return;
        };
        if !cx.has_active_drag() || since.elapsed() < Duration::from_millis(780) || over == self.app.dir() {
            return;
        }
        self.app.spring = None;
        match self.app.tabs.iter().position(|t| t.path() == over) {
            Some(i) => self.act(Action::SwitchTab(i), cx),
            None => self.act(Action::Go(over), cx),
        }
    }

    /// Makes `target` a destination where files can be dropped.
    fn droppable(&self, target: Stateful<Div>, dir: PathBuf, cx: &mut Context<Self>) -> Stateful<Div> {
        let (inner, outer, over) = (dir.clone(), dir.clone(), dir);
        let wash = theme::drop_wash(&theme::palette(self.dark));
        target
            .drag_over::<DragFiles>(move |s, _, _, _| s.bg(wash))
            .drag_over::<ExternalPaths>(move |s, _, _, _| s.bg(wash))
            .on_drop(cx.listener(move |this, files: &DragFiles, window, cx| {
                let copy = window.modifiers().control;
                this.drop_files(files.0.to_vec(), inner.clone(), copy, cx);
            }))
            .on_drop(cx.listener(move |this, files: &ExternalPaths, _, cx| {
                this.drop_files(files.0.to_vec(), outer.clone(), true, cx);
            }))
            .on_drag_move(cx.listener(move |this, e: &DragMoveEvent<DragFiles>, _, cx| {
                this.hover_drag(&over, e.bounds.contains(&e.event.position), cx);
            }))
    }

    /// Lets the item of `row` (and what is selected with it) be dragged by grabbing it at `el`.
    fn draggable(&self, el: Stateful<Div>, row: usize, targets: &Rc<[PathBuf]>, cx: &mut Context<Self>) -> Stateful<Div> {
        // Nothing is dragged out of the recycle bin.
        if is_trash(&self.app.dir()) {
            return el;
        }
        let path = self.app.entries[self.rows[row]].path.clone();
        let files: Rc<[PathBuf]> = if self.app.selected.contains(&path) { targets.clone() } else { Rc::from([path.clone()]) };
        // The heap shows the grabbed one on top and a few of the rest.
        let shown: Vec<PathBuf> = std::iter::once(&path).chain(files.iter().filter(|f| **f != path)).take(FAN.len()).cloned().collect();
        let (name, count, motion) = (title(&path), files.len(), self.animation > 0.0);
        let carried = files.clone();
        let view = cx.entity().downgrade();
        el.on_drag(DragFiles(files), move |_, at, _, cx| {
            let mut cards = Vec::new();
            // Dragging something unselected selects it.
            let _ = view.update(cx, |this, cx| {
                this.dragging = Some(carried.to_vec());
                // Without a repaint we would not see when the cursor leaves the window.
                cx.notify();
                let step = match this.app.grid {
                    true => (this.cell_width() + 4.0, this.app.icon_size + 58.0),
                    false => (0.0, theme::row_height()),
                };
                let cols = if this.app.grid { this.app.grid_cols.max(1) as isize } else { 1 };
                for file in &shown {
                    // shortcut: group headers between two rows are not counted; it is where the flight starts.
                    let other = this.rows.iter().position(|&r| this.app.entries[r].path == *file).unwrap_or(row) as isize;
                    let across = (other % cols - row as isize % cols) as f32 * step.0;
                    let down = (other / cols - row as isize / cols) as f32 * step.1;
                    let from = (across.clamp(-260.0, 260.0), down.clamp(-260.0, 260.0));
                    let is_dir = file.is_dir();
                    let thumb = (!is_dir && extras::has_thumbnail(file)).then(|| this.app.thumbs.get(file)).flatten();
                    let photo = thumb.is_some() && extras::is_image(file);
                    cards.push(Card { thumb, icon: Entry::icon_of(file, is_dir), photo, from });
                }
                if !this.app.selected.contains(&path) {
                    this.act(Action::Click(row, Default::default()), cx);
                }
            });
            cx.new(|_| Pile { cards, name: name.clone(), count, at, motion, trail: Vec::new(), born: Instant::now(), last: Instant::now() })
        })
    }

    /// Width of each grid cell: what is left after fitting the columns is shared.
    fn cell_width(&self) -> f32 {
        (self.app.view_width / self.app.grid_cols.max(1) as f32 - 4.0).max(self.app.icon_size + 52.0)
    }

    /// Selects what the rectangle touches, scrolls the list if the pointer leaves it and returns where to paint it.
    fn sweep(&mut self, window: &mut Window) -> Option<Bounds<Pixels>> {
        let handle = self.scroll.0.borrow().base_handle.clone();
        let (area, mut offset) = (handle.bounds(), handle.offset());
        let mouse = window.mouse_position();
        // Out above or below, the list scrolls: faster the further away.
        let beyond = (mouse.y - area.bottom()).max(px(0.0)) + (mouse.y - area.top()).min(px(0.0));
        if beyond != px(0.0) {
            offset.y = (offset.y - (beyond * 0.25).clamp(px(-30.0), px(30.0))).clamp(-handle.max_offset().y, px(0.0));
            handle.set_offset(offset);
        }
        let origin = area.origin + offset;
        let relative = |p: Point<Pixels>| (f32::from(p.x - origin.x), f32::from(p.y - origin.y));
        let press = self.press;
        let marquee = self.marquee.as_mut()?;
        let start = *marquee.start.get_or_insert_with(|| relative(press));
        let end = relative(mouse);
        let base = marquee.base.clone();
        // In the list a row is also touched from the margins; in icons only by its cells.
        let (cols, cell, gap, edge) = match self.app.grid {
            true => (self.app.grid_cols.max(1), (self.cell_width(), self.app.icon_size + 54.0), 4.0, 0.0),
            false => (1, (f32::from(area.size.width) + 2.0 * EDGE, theme::row_height()), 0.0, EDGE),
        };
        let widened = |(x, y): (f32, f32)| (x + edge, y);
        // Group titles take a line but are not selected.
        let lines = self.rows.len() + self.headers.len();
        let hit: Vec<usize> = swept(widened(start), widened(end), lines, cols, cell, gap).into_iter().filter_map(|line| line_at(&self.headers, line).err()).collect();
        let mut selected = base;
        for &row in &hit {
            let path = &self.app.entries[self.rows[row]].path;
            // With Ctrl, what was already selected is removed.
            if !selected.remove(path) {
                selected.insert(path.clone());
            }
        }
        self.app.selected = selected;
        if let (Some(&first), Some(&last)) = (hit.first(), hit.last()) {
            (self.app.anchor, self.app.cursor) = (first, last);
        }
        let corner = |(x, y): (f32, f32)| point(px(x + EDGE), px(y) + offset.y);
        let (a, b) = (corner(start), corner(end));
        Some(Bounds::from_corners(point(a.x.min(b.x), a.y.min(b.y)), point(a.x.max(b.x), a.y.max(b.y))))
    }

    /// Clicks, menu and drag of a row or cell.
    fn item(&self, cell: Stateful<Div>, row: usize, targets: &Rc<[PathBuf]>, cx: &mut Context<Self>) -> Stateful<Div> {
        let e = &self.app.entries[self.rows[row]];
        let (path, is_dir) = (e.path.clone(), e.is_dir);
        let binned = is_trash(&self.app.dir());
        let chosen = self.app.selected.contains(&path);
        let (click, menu, tab) = (path.clone(), path.clone(), path.clone());
        let cell = cell
            .role(Role::ListItem)
            .aria_label(e.name.clone())
            .on_click(cx.listener(move |this, event: &ClickEvent, _, cx| {
                // GPUI counts clicks of the whole window: a click on another screen (e.g. a drive in
                // "This PC") would add up. It is a double click only if the previous one was on this same row.
                let double = this.last_click.as_ref().is_some_and(|(p, at)| p == &click && at.elapsed() < Duration::from_millis(this.app.config.general.double_click_ms));
                if double {
                    this.last_click = None;
                    this.act(Action::Activate(click.clone()), cx);
                } else {
                    this.last_click = Some((click.clone(), Instant::now()));
                    this.act(Action::Click(row, event.modifiers()), cx);
                }
            }))
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(move |this, _, _, cx| {
                    this.context = Some(menu.clone());
                    this.act(Action::Context(row), cx);
                }),
            );
        // What is selected is dragged from anywhere; the rest only from its icon or name
        // (from elsewhere the selection rectangle starts).
        let cell = if chosen { self.draggable(cell, row, targets, cx) } else { cell };
        // In the recycle bin folders are not opened and receive nothing.
        if !is_dir || binned {
            return cell;
        }
        let cell = cell.on_mouse_down(
            MouseButton::Middle,
            cx.listener(move |this, _, _, cx| this.act(Action::OpenInTab(tab.clone()), cx)),
        );
        self.droppable(cell, e.path.clone(), cx)
    }

    /// The context menu rows according to the settings and what is under the cursor.
    fn menu_parts(&self) -> Vec<MenuPart> {
        let path = self.context.as_deref();
        if is_trash(&self.app.dir()) {
            let danger = Some(theme::palette(self.dark).danger);
            let entry = |icon, label: &'static str, action, color| MenuPart::Entry(icon, label.into(), SharedString::default(), action, color);
            return match path {
                Some(_) => vec![
                    entry(Lucide::RotateCcw, tr("Restore", "Restaurar"), Action::Restore, None),
                    entry(Lucide::Trash2, tr("Delete permanently", "Eliminar para siempre"), Action::Delete, danger),
                ],
                None => vec![entry(Lucide::Trash2, tr("Empty recycle bin", "Vaciar papelera"), Action::EmptyTrash, danger)],
            };
        }
        let entry = |icon, label: &str, action| MenuPart::Entry(icon, label.to_owned().into(), SharedString::default(), action, None);
        if crate::vaults::split(&self.app.dir()).is_some() {
            let Some(path) = path else {
                return vec![
                    entry(Lucide::FolderPlus, tr("New folder", "Nueva carpeta"), Action::NewFolder),
                    entry(Lucide::ClipboardPaste, tr("Paste", "Pegar"), Action::Paste),
                    entry(Lucide::Lock, tr("Lock vault", "Bloquear bóveda"), Action::LockVault),
                ];
            };
            let mut parts = vec![
                entry(Lucide::FolderOpen, tr("Open", "Abrir"), Action::Open),
                entry(Lucide::Copy, tr("Copy", "Copiar"), Action::Copy),
                entry(Lucide::Pencil, tr("Rename", "Renombrar"), Action::Rename),
                entry(Lucide::Trash2, tr("Delete", "Eliminar"), Action::Delete),
            ];
            if self.app.entries.iter().any(|e| e.path == *path && e.is_dir) {
                let asks = self.app.vault_asks(path);
                let label = if asks { tr("Stop asking for the password", "Dejar de pedir contraseña") } else { tr("Ask for the password to enter", "Pedir contraseña para entrar") };
                parts.push(entry(Lucide::Lock, label, Action::AskAgain(path.to_owned(), !asks)));
            }
            return parts;
        }
        // Read now: `self.targets` is that of the last frame, from before this right click selected the item.
        let targets = self.app.targets();
        let subject = path.map(|p| self.app.subject_for(p));
        let mut parts = self.parts_of(&self.app.config.menu_for(subject.as_ref()), path);
        // Compressing, in one row: ZIP and the rest inside.
        let compress = parts.iter().position(|p| matches!(p, MenuPart::Entry(_, _, _, Action::Compress, _)));
        if let Some(at) = compress {
            let format = |name: &'static str, action| MenuPart::Entry(Lucide::Archive, name.into(), SharedString::default(), action, None);
            let mut formats = vec![format("ZIP", Action::Compress)];
            formats.extend(zips::OTHER_FORMATS.iter().map(|&(name, ext)| format(name, Action::CompressAs(ext))));
            parts[at] = MenuPart::Group(tr("Compress to", "Comprimir en").into(), Some(ARCHIVE_ICON), formats);
        }
        // Group: from the empty space of a folder list.
        if path.is_none() && !self.app.grid && self.app.deep.is_none() {
            let groups = Group::ALL
                .iter()
                .map(|&(group, en, es)| {
                    let icon = if self.app.group == group { Lucide::CircleCheckBig } else { Lucide::Circle };
                    MenuPart::Entry(icon, tr(en, es).into(), SharedString::default(), Action::GroupBy(group), None)
                })
                .collect();
            let windows = parts.iter().position(|p| matches!(p, MenuPart::Windows(_) | MenuPart::More(_)));
            parts.insert(windows.unwrap_or(parts.len()), MenuPart::Group(tr("Group by", "Agrupar por").into(), Some(GROUP_ICON), groups));
        }
        if path.is_none() && !is_virtual(&self.app.dir()) && zips::split(&self.app.dir()).is_none() {
            parts.push(entry(Lucide::Lock, tr("New vault", "Nueva bóveda"), Action::NewVault));
            parts.push(entry(Lucide::Files, tr("Find duplicates", "Buscar duplicados"), Action::FindDuplicates(self.app.dir())));
        }
        // Only when everything selected is images.
        if path.is_some() && !targets.is_empty() && targets.iter().all(|p| ops::is_image(p)) {
            let formats = ops::CONVERSIONS
                .iter()
                .map(|&(name, ext)| MenuPart::Entry(Lucide::Image, name.into(), SharedString::default(), Action::Convert(ext), None))
                .collect();
            parts.insert(compress.map_or(parts.len(), |i| i + 1), MenuPart::Group(tr("Convert to", "Convertir a").into(), Some(IMAGE_ICON), formats));
        }
        parts
    }

    /// What the second menu holds, as set in the settings.
    fn more_parts(&self) -> Vec<MenuPart> {
        let Some(path) = self.context.as_deref() else { return Vec::new() };
        let parts = self.parts_of(&self.app.config.more_for(&self.app.subject_for(path)), Some(path));
        // Here "windows" is not another menu: it is where the Windows commands go.
        let windows = |part| match part {
            MenuPart::More(_) => MenuPart::Shell(self.app.shell_items.clone()),
            other => other,
        };
        parts.into_iter().map(windows).collect()
    }

    fn parts_of(&self, slots: &[config::Slot], path: Option<&Path>) -> Vec<MenuPart> {
        let config = &self.app.config;
        let danger = theme::palette(self.dark).danger;
        let colored = |id: &str| config.is_destructive(id).then_some(danger);
        let mut parts = Vec::new();
        for slot in slots {
            match slot {
                config::Slot::Separator => parts.push(MenuPart::Separator),
                config::Slot::Windows => {
                    if path.is_some() {
                        // Emptied in the settings: no row that opens nothing.
                        if !config.menu.more.is_empty() {
                            parts.push(MenuPart::More(self.me.clone()));
                        }
                    } else if !self.app.shell_items.is_empty() {
                        parts.push(MenuPart::Windows(self.app.shell_items.clone()));
                    }
                }
                config::Slot::New => {
                    if !self.app.shell_new_items.is_empty() {
                        parts.push(MenuPart::Shell(self.app.shell_new_items.clone()));
                    }
                }
                config::Slot::Builtin(id) => {
                    // These two go by the whole selection, and only for files really on disk.
                    let fits = match id.as_str() {
                        "send_qr" => self.app.targets().iter().all(|p| p.is_file()),
                        "verify_hash" => matches!(&self.app.targets()[..], [one] if one.is_file()),
                        _ => true,
                    };
                    if fits
                        && let (Some((icon, label)), Some(action)) = (builtin_meta(id), self.app.builtin_action(id, path)) {
                        parts.push(MenuPart::Entry(icon, label.into(), config.shortcut_label(id).into(), action, colored(id)));
                    }
                }
                config::Slot::Command(id) => {
                    if let Some(command) = config.command(id) {
                        let shortcut = config.command_shortcuts_of(id).first().map(config::Shortcut::label).unwrap_or_default();
                        let action = Action::RunCommand(id.clone());
                        parts.push(MenuPart::Entry(icon_by_name(&command.icon), command.name.clone().into(), shortcut.into(), action, colored(&format!("cmd:{id}"))));
                    }
                }
                config::Slot::Group { name, items, .. } => {
                    let inner = self.parts_of(items, path);
                    if !inner.is_empty() {
                        parts.push(MenuPart::Group(name.clone().into(), None, inner));
                    }
                }
            }
        }
        let targets = self.app.targets();
        if path.is_some() && !targets.is_empty() {
            let dot = |label: &'static str, color, tag| MenuPart::Entry(Lucide::Tag, label.into(), SharedString::default(), Action::Tag(tag), color);
            let mut tags: Vec<MenuPart> = tags::COLORS.iter().enumerate().map(|(i, &(_, color))| dot(tags::name(i), Some(color), Some(i))).collect();
            if targets.iter().any(|p| self.app.tags.get(p).is_some()) {
                tags.push(MenuPart::Separator);
                tags.push(dot(tr("Remove tag", "Quitar etiqueta"), None, None));
            }
            let windows = parts.iter().position(|p| matches!(p, MenuPart::Windows(_) | MenuPart::More(_)));
            parts.insert(windows.unwrap_or(parts.len()), MenuPart::Group(tr("Tag", "Etiqueta").into(), Some(TAG_ICON), tags));
        }
        parts
    }

    /// The tabs, over the panel and with all its width; on the right, the workspaces.
    fn tab_row(&mut self, width: f32, p: &Palette, cx: &mut Context<Self>) -> Div {
        let going = self.tab_leaving.map_or(0.0, |(_, since)| 1.0 - (1.0 - self.progress(since)).powi(3));
        let count = self.app.tabs.len() as f32 - going;
        // The rest is "+", the workspaces button and room to drag the window.
        let strip = (width - 38.0 - 34.0 - 40.0).max(100.0);
        let tab_width = (strip / count - 4.0).clamp(52.0, 210.0);
        // Narrow ones only keep the × on the current tab, which stays wide enough to be read.
        const NARROW: f32 = 100.0;
        let narrow = tab_width < NARROW && count > 1.0;
        let other_width = if narrow { ((strip - NARROW - 4.0) / (count - 1.0) - 4.0).clamp(44.0, NARROW) } else { tab_width };
        let tab_width = if narrow { NARROW } else { tab_width };
        let mut tabs = div().id("tabs").flex().items_center().gap(px(4.0)).max_w(px(strip)).overflow_x_scroll();
        for i in 0..self.app.tabs.len() {
            let active = i == self.app.current;
            let path = self.app.tabs[i].path().to_owned();
            let name: SharedString = title(&path).into();
            let group: SharedString = format!("tab{i}").into();
            let close = div()
                .id(("close-tab", i))
                .role(Role::Button)
                .aria_label(tr("Close tab (Ctrl+W)", "Cerrar pestaña (Ctrl+W)"))
                .flex()
                .flex_none()
                .items_center()
                .justify_center()
                .size(px(20.0))
                .rounded(px(theme::round(6.0)))
                // Over the current tab (already `selected`) the highlight must be another.
                .hover({
                    let over = if active { p.field } else { p.selected };
                    move |s| s.bg(rgb(over))
                })
                .child(lucide(Lucide::X, 13.0))
                .cursor_pointer()
                .on_click(cx.listener(move |this, _, _, cx| {
                    cx.stop_propagation();
                    this.act(Action::CloseTab(i), cx);
                }));
            let (ghost, over) = (name.to_string(), theme::drop_wash(p));
            let tab = div()
                .id(("tab", i))
                .group(group.clone())
                .role(Role::Tab)
                .aria_label(name.clone())
                .flex()
                .flex_none()
                .items_center()
                .gap(px(4.0))
                .map(|t| {
                    let width = if active { tab_width } else { other_width };
                    let eased = |since| 1.0 - (1.0 - self.progress(since)).powi(3);
                    // It widens as it comes and narrows as it goes.
                    let there = match (self.tab_leaving, self.tab_born) {
                        (Some((gone, since)), _) if gone == i => 1.0 - eased(since),
                        (_, Some((born, since))) if born == i => eased(since),
                        _ => 1.0,
                    };
                    // After a move, each one starts where it was and slides into place.
                    let slide = self.tab_moved.map_or(0.0, |(from, to, since)| {
                        let places = if i == to {
                            from as f32 - to as f32
                        } else if from < to && (from..to).contains(&i) {
                            1.0
                        } else if to < from && i > to && i <= from {
                            -1.0
                        } else {
                            0.0
                        };
                        places * (width + 4.0) * (1.0 - eased(since))
                    });
                    // Its padding and the gap after it go too: nothing is left to jump when it is removed.
                    t.w(px(width * there))
                        .pl(px(if narrow && !active { 8.0 } else { 12.0 } * there))
                        .pr(px(6.0 * there))
                        .mr(px(-4.0 * (1.0 - there)))
                        .opacity(there).overflow_hidden().relative().left(px(slide))
                })
                .h(px(30.0))
                .rounded(px(theme::round(8.0)))
                .text_size(px(12.5))
                .font_weight(FontWeight::MEDIUM)
                .text_color(rgb(if active { p.text } else { p.dim }))
                .map(|t| match active {
                    true => t.bg(glass(p.selected)),
                    // The others have a background too: without it you cannot see where each one ends.
                    false => t.bg(glass(p.field)).hover(|s| s.bg(rgb(p.hover))),
                })
                .child(div().flex_1().min_w_0().truncate().child(name))
                // The × only shows on the current tab or under the pointer.
                .children(match (active, narrow) {
                    (true, _) => Some(close),
                    (false, false) => Some(close.invisible().group_hover(group, |s| s.visible())),
                    (false, true) => None,
                })
                .cursor_pointer()
                .on_click(cx.listener(move |this, _, _, cx| this.act(Action::SwitchTab(i), cx)))
                .on_mouse_down(
                    MouseButton::Middle,
                    cx.listener(move |this, _, _, cx| this.act(Action::CloseTab(i), cx)),
                )
                // Dragged over another it moves; released outside the window, it goes to a new one.
                .on_mouse_down(MouseButton::Left, cx.listener(move |this, _, _, _| this.tab_pressed = Some(i)))
                .on_mouse_up_out(
                    MouseButton::Left,
                    cx.listener(move |this, event: &gpui::MouseUpEvent, window, cx| {
                        let area = Bounds::new(Point::default(), window.viewport_size());
                        if this.tab_pressed == Some(i) && !area.contains(&event.position) {
                            this.tab_pressed = None;
                            this.act(Action::DetachTab(i), cx);
                        }
                    }),
                )
                .on_drag(DragTab(i), {
                    let what = ghost.clone();
                    move |_, at, _, cx| cx.new(|_| Ghost { what: what.clone(), at })
                })
                .drag_over::<DragTab>(move |s, _, _, _| s.bg(over))
                .on_drop(cx.listener(move |this, from: &DragTab, _, cx| this.act(Action::MoveTab(from.0, i), cx)));
            tabs = tabs.child(self.droppable(tab, path, cx));
        }
        let plus = icon_button("new-tab", Lucide::Plus, tr("New tab (Ctrl+T)", "Nueva pestaña (Ctrl+T)"), true, p)
            .cursor_pointer()
            .on_click(cx.listener(|this, _, _, cx| this.act(Action::NewTab, cx)));
        let (held, open) = (self.app.tray.len(), self.app.tray_open);
        let wash = theme::drop_wash(p);
        let tray_button = icon_button("tray", Lucide::Inbox, if open { tr("Hide the tray", "Ocultar la bandeja") } else { tr("Tray", "Bandeja") }, true, p)
            .relative()
            .when(open, |b| b.bg(glass(p.selected)))
            .when(held > 0, |b| b.child(div().absolute().top(px(1.0)).right(px(1.0)).flex().items_center().justify_center().h(px(14.0)).min_w(px(14.0)).px(px(3.0)).rounded_full().bg(rgb(p.accent)).text_color(rgb(p.on_accent)).text_size(px(9.5)).font_weight(FontWeight::SEMIBOLD).child(held.to_string())))
            // Dropping files on the button sets them aside.
            .drag_over::<DragFiles>(move |s, _, _, _| s.bg(wash))
            .on_drop(cx.listener(|this, files: &DragFiles, _, cx| this.act(Action::AddToTray(files.0.to_vec()), cx)))
            .cursor_pointer()
            .on_click(cx.listener(|this, _, _, cx| {
                this.app.tray_open = !this.app.tray_open;
                cx.notify();
            }));
        let workspaces = icon_button("workspaces", Lucide::Layers, tr("Workspaces", "Espacios de trabajo"), true, p)
            .cursor_pointer()
            .on_click(cx.listener(|this, _, _, cx| {
                this.open_finder(true);
                cx.notify();
            }));
        div()
            .flex()
            .items_center()
            .flex_none()
            .h(px(36.0))
            .pb(px(4.0))
            .child(tabs)
            .child(plus.ml(px(6.0)))
            .child(div().flex_1().h_full().min_w(px(40.0)).window_area(WindowControlArea::Drag))
            .child(tray_button)
            .child(workspaces.ml(px(4.0)))
    }

    /// Collapse, search in the middle and the window buttons; the rest drags the window.
    fn title_bar(&mut self, width: f32, window: &mut Window, p: &Palette, cx: &mut Context<Self>) -> Div {
        let search_width = (width * 0.4).clamp(200.0, 520.0);
        // What is left of the search before it: the margin and the collapse button.
        let lead = ((width - search_width) / 2.0 - 82.0).max(8.0);
        let search = self.search_box(search_width, p, window, cx);

        div()
            .flex()
            .items_center()
            .flex_none()
            .h(px(44.0))
            .pl(px(10.0))
            .child({
                let label = match self.app.config.layout.collapsed {
                    true => tr("Expand the sidebar", "Expandir la barra lateral"),
                    false => tr("Collapse the sidebar", "Contraer la barra lateral"),
                };
                icon_button("collapse", Lucide::PanelLeft, label, true, p)
                    .mr(px(4.0))
                    .cursor_pointer()
                    .on_click(cx.listener(|this, _, window, cx| this.edit_config(window, cx, |c| c.layout.collapsed = !c.layout.collapsed)))
            })
            // The free gaps drag the window and, on double click, maximize it.
            .child(
                icon_button("edit-layout", Lucide::PencilRuler, if self.editing_layout { tr("Finish customizing", "Terminar de personalizar") } else { tr("Customize the layout", "Personalizar el diseño") }, true, p)
                    .when(self.editing_layout, |b| b.bg(glass(p.selected)))
                    .cursor_pointer()
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.editing_layout = !this.editing_layout;
                        cx.notify();
                    })),
            )
            .child(div().w(px(lead)).h_full().window_area(WindowControlArea::Drag))
            .child(search)
            .child(div().flex_1().h_full().min_w(px(40.0)).window_area(WindowControlArea::Drag))
            .child(talis_shared::window::buttons(window, p))
    }

    /// The path by segments; clicking on the gap (or Ctrl+L) lets you type.
    fn address_bar(&mut self, width: f32, p: &Palette, cx: &mut Context<Self>) -> Div {
        let field = div()
            .flex()
            .flex_1()
            .min_w_0()
            .items_center()
            .gap(px(2.0))
            .h(px(32.0))
            .px(px(10.0))
            .rounded(px(theme::round(8.0)))
            .bg(glass(p.field))
            .overflow_hidden();
        if self.app.editing_address {
            return field.child(talis_shared::controls::field(&self.address));
        }
        let dir = self.app.dir();
        // The space view keeps the path: each segment is the view of that folder.
        let inside: Vec<PathBuf> = usage_of(&dir).map_or_else(Vec::new, |folder| folder.ancestors().map(usage_at).collect());
        let mut parts: Vec<&Path> = if !inside.is_empty() { inside.iter().map(PathBuf::as_path).collect() } else if is_virtual(&dir) { vec![&dir] } else { dir.ancestors().collect() };
        parts.reverse();
        // If it does not fit, only the last segments show.
        // In the space view the tab already says so: the segments are just the folder names.
        let name = |p: &Path| title(usage_of(p).as_deref().unwrap_or(p));
        let skip = first_crumb(&parts.iter().map(|p| name(p)).collect::<Vec<_>>(), width);
        // The arrow with air on the sides: glued to the crumb, the hover highlight touched it.
        let arrow = || div().flex().flex_none().items_center().px(px(4.0)).child(lucide(Lucide::ChevronRight, 14.0).text_color(rgb(p.dim)));
        let mut field = field;
        for (i, part) in parts.iter().enumerate().skip(skip.saturating_sub(1)) {
            let label = if i < skip { "…".to_owned() } else { name(part) };
            if i > 0 && i >= skip {
                field = field.child(arrow());
            }
            let target = part.to_path_buf();
            let crumb = div()
                .id(("segment", i))
                .role(Role::Button)
                .aria_label(label.clone())
                .px(px(10.0))
                .h(px(26.0))
                .flex()
                .items_center()
                .rounded(px(theme::round(6.0)))
                .max_w(px(220.0))
                // Only the current folder shrinks (with an ellipsis) if not even it fits.
                .map(|c| if i + 1 == parts.len() { c.min_w_0() } else { c.flex_none() })
                .hover(|s| s.bg(glass(p.selected)))
                .child(div().truncate().child(label))
                .cursor_pointer()
                .on_click(cx.listener(move |this, _, _, cx| this.act(Action::Go(target.clone()), cx)));
            field = field.child(self.droppable(crumb, part.to_path_buf(), cx));
        }
        field.child(
            div()
                .id("path-gap")
                .flex_1()
                .h_full()
                .tooltip(|window, cx| Tooltip::new(tr("Type a path (Ctrl+L)", "Escribir ruta (Ctrl+L)")).build(window, cx))
                .cursor_pointer()
                .on_click(cx.listener(|this, _, _, cx| this.act(Action::EditAddress, cx))),
        )
    }

    /// The list under the search box, while `kind:`, `tipo:`, `date:` or `fecha:` is being written.
    fn suggestions(&self, window: &Window, cx: &gpui::App) -> (usize, Vec<filter::Suggestion>) {
        if self.suggest_hidden || !gpui::Focusable::focus_handle(self.search.read(cx), cx).is_focused(window) {
            return (0, Vec::new());
        }
        filter::suggest(&self.app.search)
    }

    fn search_changed(&mut self, typed: String, cx: &mut Context<Self>) {
        self.app.search = typed;
        (self.suggest_picked, self.suggest_hidden) = (0, false);
        if self.app.search_everywhere {
            // The index is searched on every key: it is instant.
            self.app.global_search();
        } else if self.app.deep.is_some() {
            // Back to the folder without clearing what is being typed.
            self.app.load();
        }
        cx.notify();
    }

    fn accept_suggestion(&mut self, picked: usize, window: &mut Window, cx: &mut Context<Self>) {
        let (at, options) = self.suggestions(window, cx);
        let Some(&(word, ..)) = options.get(picked) else { return };
        let text = format!("{}{word}", &self.app.search[..at]);
        self.search.update(cx, |s, cx| {
            s.set_value(text.clone(), window, cx);
            s.focus(window, cx);
        });
        self.search_changed(text, cx);
    }

    /// Moves through the list; `false` if there is none, so the key does what it always does.
    fn step_suggestion(&mut self, by: isize, window: &Window, cx: &mut Context<Self>) -> bool {
        let count = self.suggestions(window, cx).1.len();
        if count == 0 {
            return false;
        }
        self.suggest_picked = (self.suggest_picked as isize + by).rem_euclid(count as isize) as usize;
        self.suggest_scroll.scroll_to_item(self.suggest_picked);
        cx.notify();
        true
    }

    fn suggestion_list(&mut self, width: f32, p: &Palette, window: &mut Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        let (at, options) = self.suggestions(window, cx);
        if options.is_empty() {
            self.suggest_since = None;
            return None;
        }
        let shown = talis_shared::menu::shown(*self.suggest_since.get_or_insert_with(Instant::now), false, window);
        // It hangs right after the ":": measured with the font and size of the field.
        let written: SharedString = self.app.search[..at].to_owned().into();
        let run = gpui::TextRun { len: written.len(), font: gpui::font(Theme::global(cx).font_family.clone()), color: gpui::black(), background_color: None, underline: None, strikethrough: None };
        let typed = f32::from(window.text_system().shape_line(written, px(13.5), &[run], None).width);
        // Where the text starts inside the box: its margin, the magnifier and the field's padding.
        let left = (47.0 + typed).min(width - 40.0);
        // Ten whole rows: the ones scrolled to are never cut by the frame.
        let mut list = div().id("suggestions").flex().flex_col().max_h(px(10.0 * 30.0)).overflow_y_scroll().track_scroll(&self.suggest_scroll);
        for (i, (word, kind)) in options.into_iter().enumerate() {
            use filter::Kind;
            let icon = match kind {
                Some(Kind::Folders) => Lucide::Folder,
                Some(Kind::Documents) => Lucide::FileText,
                Some(Kind::Images) => Lucide::Image,
                Some(Kind::Audio) => Lucide::Music,
                Some(Kind::Video) => Lucide::Film,
                Some(Kind::Archives) => Lucide::Archive,
                Some(Kind::Code) => Lucide::Code,
                Some(Kind::Programs) => Lucide::AppWindow,
                _ => Lucide::Calendar,
            };
            list = list.child(
                div()
                    .id(("suggestion", i))
                    .role(Role::Button)
                    .aria_label(word)
                    .flex()
                    .flex_none()
                    .items_center()
                    .gap(px(8.0))
                    .h(px(30.0))
                    .px(px(8.0))
                    .rounded(px(theme::round(8.0)))
                    .text_size(px(13.0))
                    .when(i == self.suggest_picked, |d| d.bg(rgb(p.hover)))
                    .on_mouse_move(cx.listener(move |this, _, _, cx| {
                        if this.suggest_picked != i {
                            this.suggest_picked = i;
                            cx.notify();
                        }
                    }))
                    .child(lucide(icon, 15.0).text_color(rgb(p.dim)))
                    .child(div().flex_1().child(word))
                    .cursor_pointer()
                    // On press, before the box loses the focus.
                    .on_mouse_down(MouseButton::Left, cx.listener(move |this, _, window, cx| {
                        window.prevent_default();
                        cx.stop_propagation();
                        this.accept_suggestion(i, window, cx);
                    })),
            );
        }
        let frame = div()
            .occlude()
            .w(px(156.0))
            .p(px(4.0))
            .relative()
            .ml(px(left))
            .mt(px(-6.0 * (1.0 - shown)))
            .opacity(shown)
            .rounded(px(theme::round(12.0)))
            .bg(rgb(p.chrome))
            .border_1()
            .border_color(rgb(p.line))
            .shadow_lg()
            .child(list);
        Some(gpui::deferred(gpui::anchored().snap_to_window_with_margin(px(8.0)).child(frame)).with_priority(1).into_any_element())
    }

    fn search_box(&mut self, width: f32, p: &Palette, window: &mut Window, cx: &mut Context<Self>) -> Div {
        // While searching, the magnifier is a spinning circle.
        let search_icon = if self.app.deep.as_ref().is_some_and(|s| !s.finished()) {
            const LOADER: &[u8] = br#"<svg xmlns="http://www.w3.org/2000/svg" width="24" height="24" viewBox="0 0 24 24" fill="none" stroke="black" stroke-width="2.4" stroke-linecap="round" stroke-linejoin="round"><path d="M21 12a9 9 0 1 1-6.219-8.56"/></svg>"#;
            let turn = self.app.search_since.map_or(0.0, |t| (t.elapsed().as_secs_f32() % 0.9) / 0.9);
            div()
                .size(px(15.0))
                .flex_none()
                .child(gpui::svg().data(LOADER).size(px(15.0)).text_color(rgb(p.accent_text)).with_transformation(gpui::Transformation::rotate(gpui::radians(turn * std::f32::consts::TAU))))
                .into_any_element()
        } else {
            lucide(Lucide::Search, 15.0).text_color(rgb(p.dim)).into_any_element()
        };
        let everywhere = self.app.search_everywhere;
        let scope_tip = match (&self.app.index, everywhere) {
            (None, _) if !self.app.config.general.search_index => {
                tr("Search only in this folder (the computer index is turned off in Settings)", "Buscar solo en esta carpeta (el índice del equipo está desactivado en Configuración)").to_owned()
            }
            (None, _) | (Some(_), false) => tr("Search only in this folder. Click to search the whole computer", "Buscar solo en esta carpeta. Pulsa para buscar en todo el equipo").to_owned(),
            (Some(index), true) => match index.status() {
                (true, n) => trf!("Searching the whole computer ({} items indexed). Click to search only here", "Buscando en todo el equipo ({} elementos indexados). Pulsa para buscar solo aquí", thousands(n)),
                (false, n) => trf!("Indexing the computer… {} items", "Indexando el equipo… {} elementos", thousands(n)),
            },
        };
        let scope = div()
            .id("search-scope")
            .role(Role::Button)
            .aria_label(scope_tip.clone())
            .flex()
            .flex_none()
            .items_center()
            .gap(px(4.0))
            .h(px(24.0))
            .px(px(8.0))
            .mr(px(4.0))
            .rounded(px(theme::round(6.0)))
            .text_size(px(11.5))
            .font_weight(FontWeight::MEDIUM)
            .map(|d| match everywhere {
                true => d.bg(rgb(p.accent)).text_color(rgb(p.on_accent)),
                false => d.bg(glass(p.surface)).text_color(rgb(p.dim)).hover(|s| s.bg(rgb(p.hover))),
            })
            .child(lucide(if everywhere { Lucide::HardDrive } else { Lucide::Folder }, 12.0))
            .child(if everywhere { tr("PC", "Equipo") } else { tr("Here", "Aquí") })
            .tooltip(move |window, cx| Tooltip::new(scope_tip.clone()).build(window, cx))
            .cursor_pointer()
            .on_click(cx.listener(|this, _, _, cx| this.act(Action::ToggleSearchScope, cx)));
        let inside = self.app.search_contents;
        let inside_tip = tr("Search inside files (in this folder and its subfolders). Press Enter", "Buscar dentro de los archivos (en esta carpeta y sus subcarpetas). Se busca con Enter");
        let contents = div()
            .id("search-contents")
            .role(Role::Button)
            .aria_label(inside_tip)
            .flex()
            .flex_none()
            .items_center()
            .justify_center()
            .size(px(24.0))
            .rounded(px(theme::round(6.0)))
            .map(|d| match inside {
                true => d.bg(rgb(p.accent)).text_color(rgb(p.on_accent)),
                false => d.text_color(rgb(p.dim)).hover(|s| s.bg(rgb(p.hover))),
            })
            .child(lucide(Lucide::FileSearch, 13.0))
            .tooltip(move |window, cx| Tooltip::new(inside_tip).build(window, cx))
            .cursor_pointer()
            .on_click(cx.listener(|this, _, _, cx| this.act(Action::ToggleSearchContents, cx)));
        let list = self.suggestion_list(width, p, window, cx);
        let row = div()
            .flex()
            .flex_none()
            .items_center()
            .gap(px(2.0))
            .w(px(width))
            .h(px(32.0))
            .pl(px(10.0))
            .rounded(px(theme::round(8.0)))
            .bg(glass(p.field))
            .child(search_icon)
            .child(div().flex_1().min_w_0().child(talis_shared::controls::field(&self.search)))
            .child(contents)
            .child(scope);
        div()
            .flex()
            .flex_col()
            .flex_none()
            .w(px(width))
            .h(px(32.0))
            .relative()
            .capture_action(cx.listener(|this, _: &MoveDown, window, cx| {
                if this.step_suggestion(1, window, cx) {
                    cx.stop_propagation();
                }
            }))
            .capture_action(cx.listener(|this, _: &MoveUp, window, cx| {
                if this.step_suggestion(-1, window, cx) {
                    cx.stop_propagation();
                }
            }))
            .capture_action(cx.listener(|this, _: &IndentInline, window, cx| {
                if this.step_suggestion(1, window, cx) {
                    cx.stop_propagation();
                }
            }))
            .capture_action(cx.listener(|this, _: &OutdentInline, window, cx| {
                if this.step_suggestion(-1, window, cx) {
                    cx.stop_propagation();
                }
            }))
            .child(row)
            // Placed by hand right under the box: left in the flow it ended up on top of what is typed.
            .children(list.map(|list| div().absolute().top(px(36.0)).left_0().child(list)))
    }

    /// The thin row on top of the content: navigate, path and view.
    fn toolbar(&mut self, width: f32, window: &mut Window, p: &Palette, cx: &mut Context<Self>) -> Div {
        if self.editing_layout {
            return self.toolbar_editor(p, cx);
        }
        let config = self.app.config.clone();
        let (left, right) = (&config.layout.navigation, &config.layout.bar_right);
        // What the address bar has left once the buttons take theirs.
        let room = (width - 60.0 - 38.0 * (left.len() + right.len()) as f32).max(120.0);
        let (left, right) = (self.tool_row(window, left, false, p, cx), self.tool_row(window, right, false, p, cx));
        div().flex().flex_none().items_center().gap(px(4.0)).px(px(8.0)).py(px(8.0)).child(left).child(div().w(px(4.0))).child(self.address_bar(room, p, cx)).child(div().w(px(4.0))).child(right)
    }

    /// The strip with what was set aside: drag from it to any folder, or move or copy it all here.
    fn tray_strip(&mut self, p: &Palette, cx: &mut Context<Self>) -> Option<Stateful<Div>> {
        if self.tray_glide.value <= 0.0 {
            return None;
        }
        self.app.tray.retain(|f| f.exists());
        let wash = theme::drop_wash(p);
        let items = self.app.tray.clone();
        let mut chips = div().id("tray-chips").flex().flex_wrap().content_start().flex_1().min_h_0().pb(px(8.0)).gap(px(8.0)).overflow_y_scroll();
        for (i, file) in items.iter().enumerate() {
            let (is_dir, name) = (file.is_dir(), title(file));
            let thumb = (!is_dir && extras::has_thumbnail(file)).then(|| self.app.thumbs.get(file)).flatten();
            let picture = match thumb {
                Some(image) => img(image).size(px(28.0)).object_fit(gpui::ObjectFit::Cover).rounded(px(theme::round(5.0))).into_any_element(),
                None => theme::icon(Entry::icon_of(file, is_dir), 26.0, p.accent_text).into_any_element(),
            };
            let (open, gone, carried, label) = (file.clone(), file.clone(), file.clone(), name.clone());
            let view = cx.entity().downgrade();
            chips = chips.child(
                div()
                    .id(("tray-item", i))
                    .role(Role::Button)
                    .aria_label(name.clone())
                    .flex()
                    .flex_none()
                    .items_center()
                    .gap(px(8.0))
                    .w(px(170.0))
                    .h(px(40.0))
                    .pl(px(8.0))
                    .pr(px(4.0))
                    .rounded(px(theme::round(8.0)))
                    .bg(glass(p.field))
                    .hover(|s| s.bg(rgb(p.hover)))
                    .child(div().flex().flex_none().items_center().justify_center().size(px(28.0)).child(picture))
                    .child(div().flex_1().min_w_0().truncate().text_size(px(12.5)).child(name))
                    .child(icon_button(("tray-remove", i), Lucide::X, tr("Take it out of the tray", "Sacar de la bandeja"), true, p).size(px(22.0)).cursor_pointer().on_click(cx.listener(move |this, _, _, cx| {
                        cx.stop_propagation();
                        this.act(Action::RemoveFromTray(gone.clone()), cx);
                    })))
                    .cursor_pointer()
                    .on_click(cx.listener(move |this, _, _, cx| this.act(Action::Activate(open.clone()), cx)))
                    .on_drag(DragFiles(Rc::from([carried.clone()])), move |_, at, _, cx| {
                        // The same as dragging from the list: leaving the window it drops into other programs.
                        let _ = view.update(cx, |this, cx| {
                            this.dragging = Some(vec![carried.clone()]);
                            cx.notify();
                        });
                        cx.new(|_| Ghost { what: label.clone(), at })
                    }),
            );
        }
        if items.is_empty() {
            chips = chips.child(div().text_color(rgb(p.dim)).child(tr("Drag files here to keep them at hand.", "Los archivos que arrastres aquí quedan a mano.")));
        }
        let here = !is_virtual(&self.app.dir()) && !items.is_empty();
        let mut buttons = div().flex().flex_none().items_center().gap(px(6.0));
        if here {
            buttons = buttons
                .child(self.small_button("tray-move", tr("Move here", "Mover aquí"), Some(Lucide::FolderInput), p).cursor_pointer().on_click(cx.listener(|this, _, _, cx| this.act(Action::TrayHere(false), cx))))
                .child(self.small_button("tray-copy", tr("Copy here", "Copiar aquí"), Some(Lucide::Copy), p).cursor_pointer().on_click(cx.listener(|this, _, _, cx| this.act(Action::TrayHere(true), cx))));
        }
        if !items.is_empty() {
            buttons = buttons.child(self.small_button("tray-clear", tr("Empty", "Vaciar"), Some(Lucide::Trash2), p).cursor_pointer().on_click(cx.listener(|this, _, _, cx| this.act(Action::ClearTray, cx))));
        }
        Some(
            div()
                .id("tray")
                .flex()
                .flex_col()
                .flex_none()
                .gap(px(6.0))
                .h(px(self.app.config.layout.tray_height))
                .px(px(12.0))
                .pt(px(10.0))
                .border_y_1()
                .border_color(rgb(p.line))
                .drag_over::<DragFiles>(move |s, _, _, _| s.bg(wash))
                .drag_over::<ExternalPaths>(move |s, _, _, _| s.bg(wash))
                .on_drop(cx.listener(|this, files: &DragFiles, _, cx| this.act(Action::AddToTray(files.0.to_vec()), cx)))
                .on_drop(cx.listener(|this, files: &ExternalPaths, _, cx| this.act(Action::AddToTray(files.0.to_vec()), cx)))
                .child(div().flex().flex_none().items_center().justify_between().child(div().flex().items_center().gap(px(6.0)).font_weight(FontWeight::SEMIBOLD).child(lucide(Lucide::Inbox, 16.0).text_color(rgb(p.accent_text))).child(tr("Tray", "Bandeja"))).child(buttons))
                .child(chips),
        )
    }

    /// What the preview panel is about: the selected item, several, or the folder.
    fn preview_panel(&mut self, p: &Palette, cx: &mut Context<Self>) -> Stateful<Div> {
        let targets = self.targets.clone();
        let (picture, name, kind): (AnyElement, String, String);
        let mut facts: Vec<(&'static str, String)> = Vec::new();
        let mut actions = false;
        let holder = |inner: AnyElement| div().flex().flex_none().items_center().justify_center().w_full().h(px(180.0)).rounded(px(theme::round(12.0))).bg(glass(p.field)).overflow_hidden().child(inner);
        match &targets[..] {
            [one] => {
                let entry = self.app.entries.iter().find(|e| e.path == *one);
                let is_dir = entry.map_or_else(|| one.is_dir(), |e| e.is_dir);
                let thumb = (!is_dir && extras::has_thumbnail(one)).then(|| self.app.thumbs.get(one)).flatten();
                picture = holder(match thumb {
                    Some(image) => img(image).max_w(px(260.0)).max_h(px(172.0)).object_fit(gpui::ObjectFit::Contain).into_any_element(),
                    None => theme::icon(Entry::icon_of(one, is_dir), 72.0, p.accent_text).into_any_element(),
                })
                .into_any_element();
                name = title(one);
                kind = Entry::kind_of(one, is_dir);
                let meta = fs::metadata(one).ok();
                if !is_dir {
                    facts.push((tr("Size", "Tamaño"), format_size(entry.map_or_else(|| meta.as_ref().map_or(0, |m| m.len()), |e| e.size))));
                }
                facts.push((tr("Modified", "Modificado"), format_date(entry.and_then(|e| e.modified).or_else(|| meta.as_ref().and_then(|m| m.modified().ok())))));
                facts.push((tr("Created", "Creado"), format_date(meta.as_ref().and_then(|m| m.created().ok()))));
                facts.push((tr("Location", "Ubicación"), breakable(one.parent().map(|d| d.display().to_string()).unwrap_or_default())));
                actions = true;
            }
            [] => {
                let dir = self.app.dir();
                picture = holder(theme::icon(Icon::Folder, 72.0, p.accent_text).into_any_element()).into_any_element();
                name = title(&dir);
                kind = items_count(self.rows.len());
                facts.push((tr("Location", "Ubicación"), breakable(dir.display().to_string())));
            }
            many => {
                let bytes: u64 = self.app.entries.iter().filter(|e| !e.is_dir && self.app.selected.contains(&e.path)).map(|e| e.size).sum();
                picture = holder(div().text_size(px(40.0)).font_weight(FontWeight::SEMIBOLD).text_color(rgb(p.accent_text)).child(many.len().to_string()).into_any_element()).into_any_element();
                name = trf!("{} items selected", "{} elementos seleccionados", many.len());
                kind = String::new();
                facts.push((tr("Size", "Tamaño"), format_size(bytes)));
            }
        }
        let mut buttons = div().flex().gap(px(4.0));
        if actions {
            for (id, icon, tip, action) in [
                ("pv-open", Lucide::FolderOpen, tr("Open", "Abrir"), Action::Open),
                ("pv-with", Lucide::AppWindow, tr("Open with…", "Abrir con…"), Action::OpenWith),
                ("pv-copy", Lucide::Link, tr("Copy path", "Copiar ruta"), Action::CopyPath),
                ("pv-quick", Lucide::Eye, tr("Quick view (Space)", "Vista rápida (Espacio)"), Action::Preview),
                ("pv-info", Lucide::Info, tr("Properties", "Propiedades"), Action::Properties),
            ] {
                buttons = buttons.child(icon_button(id, icon, tip, true, p).cursor_pointer().on_click(cx.listener(move |this, _, _, cx| this.act(action.clone(), cx))));
            }
        }
        let mut info = div().flex().flex_col().gap(px(10.0)).pt(px(12.0)).border_t_1().border_color(rgb(p.line));
        for (label, value) in facts {
            info = info.child(div().flex().flex_col().child(div().text_size(px(11.5)).text_color(rgb(p.dim)).child(label)).child(div().child(value)));
        }
        div()
            .id("preview-panel-body")
            .flex()
            .flex_col()
            .flex_none()
            .gap(px(12.0))
            .w(px(self.app.config.layout.preview_width))
            .h_full()
            .p(px(12.0))
            .border_l_1()
            .border_color(rgb(p.line))
            .overflow_y_scroll()
            .child(picture)
            .child(div().flex().flex_col().gap(px(2.0)).child(div().font_weight(FontWeight::SEMIBOLD).text_size(px(15.0)).child(name)).child(div().text_size(px(12.0)).text_color(rgb(p.dim)).child(kind)))
            .child(buttons)
            .child(info)
    }

    /// Action buttons: only those usable now show (with a selection, or "Paste" if there is
    /// something on the clipboard). Which ones and in what order comes from the settings.
    fn actions(&mut self, selected: usize, window: &mut Window, p: &Palette, cx: &mut Context<Self>) -> Div {
        let mut row = div().flex().items_center().gap(px(2.0));
        if is_trash(&self.app.dir()) {
            let button = |id: &'static str, label: &'static str, color: u32, action: Action, cx: &mut Context<Self>| {
                pill(id, label, p.field, color)
                    .h(px(28.0))
                    .px(px(10.0))
                    .cursor_pointer()
                    .on_click(cx.listener(move |this, _, _, cx| this.act(action.clone(), cx)))
            };
            return match selected {
                0 if self.rows.is_empty() => row,
                0 => row.child(button("empty", tr("Empty recycle bin", "Vaciar papelera"), p.danger, Action::EmptyTrash, cx)),
                _ => row
                    .child(button("restore", tr("Restore", "Restaurar"), p.text, Action::Restore, cx))
                    .child(button("purge", tr("Delete permanently", "Eliminar para siempre"), p.danger, Action::Delete, cx)),
            };
        }
        if is_virtual(&self.app.dir()) && self.app.deep.is_none() {
            return row;
        }
        let _ = selected;
        let ids = self.app.config.toolbar.buttons.clone();
        row = row.child(self.tool_row(window, &ids, true, p, cx));
        row
    }

    /// "Recent": opens as a list and, like a favorite, can be removed with a right click.
    fn recent_row(&self, p: &Palette, cx: &mut Context<Self>) -> AnyElement {
        let view = cx.entity().downgrade();
        let key = PathBuf::from("Recent");
        let menu_open = self.sidebar_menu.as_ref() == Some(&key);
        let current = self.app.shown() == Some(extras::Shown::Recent);
        let row = div()
            .id("recent")
            .role(Role::Button)
            .aria_label(tr("Recent", "Recientes"))
            .flex()
            .flex_none()
            .items_center()
            .gap(px(9.0))
            .h(px(30.0))
            .px(px(7.5))
            .rounded(px(theme::round(8.0)))
            .map(|r| match (current, menu_open) {
                (true, _) => r.bg(glass(p.selected)),
                (false, true) => r.bg(rgb(p.hover)),
                (false, false) => r.hover(|s| s.bg(rgb(p.hover))),
            })
            .child(theme::icon(Icon::Symbol(Lucide::Clock), 17.0, p.accent_text))
            .map(|r| match self.rail() {
                true => r.tooltip(|window, cx| Tooltip::new(tr("Recent", "Recientes")).build(window, cx)),
                false => r.child(tr("Recent", "Recientes")),
            })
            .cursor_pointer()
            .on_click(cx.listener(|this, _, _, cx| this.act(Action::ShowRecent, cx)));
        div()
            .id("menu-recent")
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(move |this, _, _, cx| {
                    this.sidebar_menu = Some(key.clone());
                    cx.notify();
                }),
            )
            .child(row)
            .animated_menu("recent-context", move |menu, _, _| menu.min_w(px(210.0)).item(menu_item(&view, Lucide::PinOff, tr("Remove from favorites", "Quitar de favoritos"), "", Action::PinRecent(false))))
            .into_any_element()
    }

    /// The title of a sidebar section: a click folds it. The favorites one also has the menu of what is in it.
    fn section_header(&self, at: usize, title: &'static str, p: &Palette, cx: &mut Context<Self>) -> AnyElement {
        // Collapsed, a line stands for the title.
        if self.rail() {
            return div().flex_none().mx(px(6.0)).my(px(6.0)).h(px(1.0)).bg(rgb(p.line)).into_any_element();
        }
        let folded = self.app.folded[at];
        let group = SharedString::from(config::SIDEBAR_SECTIONS[at]);
        let arrow = lucide(if folded { Lucide::ChevronRight } else { Lucide::ChevronDown }, 13.0);
        let header = div()
            .id(("section", at))
            .group(group.clone())
            .role(Role::Button)
            .aria_label(title)
            .flex()
            .flex_none()
            .items_center()
            .gap(px(4.0))
            .h(px(28.0))
            .pt(px(4.0))
            .pl(px(10.0))
            .pr(px(2.0))
            .rounded(px(theme::round(8.0)))
            .text_size(px(11.5))
            .font_weight(FontWeight::SEMIBOLD)
            .text_color(rgb(p.dim))
            .child(title)
            // Folded, the arrow stays in sight: it says there is more.
            .child(div().when(!folded, |d| d.opacity(0.0).group_hover(group.clone(), |s| s.opacity(1.0))).child(arrow))
            .cursor_pointer()
            .on_click(cx.listener(move |this, _, _, cx| this.act(Action::ToggleSection(at), cx)));
        if at != 0 {
            return header.into_any_element();
        }
        let wash = theme::drop_wash(p);
        let more = Button::new("favorites-more").ghost().xsmall().cursor_pointer().child(lucide(Lucide::Ellipsis, 15.0));
        let menu = self.favorites_menu(cx);
        let same = menu.clone();
        header
            // A folder dropped here gets pinned (the list takes the drop).
            .drag_over::<DragFiles>(move |s, _, _, _| s.bg(wash))
            .child(div().flex_1())
            .child(
                div()
                    .id("favorites-more-area")
                    .opacity(0.0)
                    .group_hover(group, |s| s.opacity(1.0))
                    // Opening the menu does not fold the section.
                    .on_click(|_, _, cx| cx.stop_propagation())
                    .child(more.dropdown_menu(move |m, _, _| menu(m))),
            )
            .animated_menu(("section-context", at), move |m, _, _| same(m))
            .into_any_element()
    }

    fn toggle_password(&mut self, which: usize, window: &mut Window, cx: &mut Context<Self>) {
        self.shown[which] = !self.shown[which];
        let hidden = !self.shown[which];
        [&self.secret, &self.repeat][which].update(cx, |s, cx| s.set_masked(hidden, window, cx));
        cx.notify();
    }

    /// What can be in favorites, ticked if it is.
    fn favorites_menu(&self, cx: &mut Context<Self>) -> Rc<dyn Fn(PopupMenu) -> PopupMenu> {
        let view = cx.entity().downgrade();
        let pinned = self.app.favorites.clone();
        let mut known = default_favorites();
        for path in pinned.iter().chain(&self.app.removed) {
            if !known.contains(path) {
                known.push(path.clone());
            }
        }
        let recent = !self.app.hide_recent;
        let dir = self.app.dir();
        let here = (dir.is_dir() && !known.contains(&dir)).then_some(dir);
        let mark = |on: bool| if on { Lucide::SquareCheck } else { Lucide::Square };
        Rc::new(move |menu: PopupMenu| {
            let mut menu = menu.min_w(px(230.0)).item(menu_item(&view, mark(recent), tr("Recent", "Recientes"), "", Action::PinRecent(!recent)));
            for path in &known {
                let on = pinned.contains(path);
                let action = if on { Action::Unpin(path.clone()) } else { Action::Pin(path.clone()) };
                menu = menu.item(menu_item(&view, mark(on), favorite(path).1, "", action));
            }
            menu = menu.separator();
            if let Some(here) = &here {
                menu = menu.item(menu_item(&view, Lucide::Plus, tr("Add this folder", "Agregar esta carpeta"), "", Action::Pin(here.clone())));
            }
            menu.item(menu_item(&view, Lucide::RotateCcw, tr("Restore defaults", "Restaurar predeterminados"), "", Action::ResetFavorites))
        })
    }

    /// Drawn as the strip of icons: from halfway through the collapse.
    fn rail(&self) -> bool {
        self.sidebar_glide.value > 0.5
    }

    fn sidebar_width(&self) -> f32 {
        // The editor shows the sidebar whole, with its sections.
        RAIL + (self.app.config.layout.sidebar_width - RAIL) * (1.0 - self.sidebar_glide.eased())
    }

    fn sidebar(&mut self, p: &Palette, cx: &mut Context<Self>) -> Div {
        let dir = self.app.dir();
        let (collapsed, width) = (self.rail(), self.sidebar_width());
        let mut list = div()
            .id("places")
            .flex()
            .flex_col()
            .flex_none()
            .gap(px(1.0))
            .w(px(width))
            .flex_1()
            .min_h_0()
            .overflow_x_hidden()
            .px(px(10.0))
            .py(px(4.0))
            .overflow_y_scroll()
            // A folder dropped on an empty spot of the sidebar gets pinned (on a row, it moves inside it).
            .on_drop(cx.listener(|this, files: &DragFiles, _, cx| {
                for dir in files.0.iter().filter(|f| f.is_dir()) {
                    this.act(Action::Pin(dir.clone()), cx);
                }
            }));
        // Each section is built on its own and they are put in the order chosen.
        let row_height = if collapsed { 32.0 } else { 30.0 };
        let mut favorite_rows = vec![self.home_row(p, cx)];
        if !self.app.hide_recent {
            favorite_rows.push(self.recent_row(p, cx));
        }
        // The height of each section whole, to fold it smoothly: its rows and the gaps between them.
        let mut tall = [favorite_rows.len() as f32 * (row_height + 1.0), 0.0, 0.0];
        let mut drive_rows = Vec::new();
        let volumes = self.app.volumes.lock().map(|v| v.clone()).unwrap_or_default();
        let favorites = self.app.favorites.len();
        let accent = p.accent_text;
        for (i, (icon, label, path)) in self.app.places.clone().into_iter().enumerate() {
            let current = dir == path;
            let target = path.clone();
            let pinned = i < favorites;
            // For a drive its name and how full it is are shown.
            let volume = volumes.iter().find(|v| v.root == path);
            let label = volume.map_or(label, |v| v.name.clone());
            let used = volume.filter(|v| v.total > 0).map(|v| v.total.saturating_sub(v.free) as f32 / v.total as f32);
            // Whole units from 10 up: the decimal would push the name out.
            let free = volume.filter(|v| v.total > 0).map(|v| {
                let size = format_size(v.free);
                match size.split_once('.') {
                    Some((whole, rest)) if whole.len() > 1 => format!("{whole}{}", rest.trim_start_matches(|c: char| c.is_ascii_digit())),
                    _ => size,
                }
            });
            let view = cx.entity().downgrade();
            let menu_path = path.clone();
            let menu_key = SharedString::from(format!("side-context {}", path.display()));
            let menu_open = self.sidebar_menu.as_ref() == Some(&path);
            let open_path = path.clone();
            let path_drag = path.clone();
            let label_text = label.clone();
            // After reordering, the row starts where it was and slides into place.
            let slide = match (&self.app.reordered, pinned) {
                (Some((t, old)), true) => {
                    let was = old.iter().position(|f| f == &path).unwrap_or(i);
                    let left = 1.0 - (t.elapsed().as_secs_f32() / REORDER).min(1.0);
                    (was as f32 - i as f32) * 31.0 * left * left * left
                }
                _ => 0.0,
            };
            let row = div()
                .relative()
                .top(px(slide))
                .id(("place", i))
                .role(Role::Button)
                .aria_label(label.clone())
                .flex()
                .flex_none()
                .items_center()
                .gap(px(9.0))
                .h(px(if used.is_some() && !collapsed { 40.0 } else if collapsed { 32.0 } else { 30.0 }))
                .px(px(7.5))
                .rounded(px(theme::round(8.0)))
                .map(|r| match (current, menu_open) {
                    (true, _) => r.bg(glass(p.selected)),
                    // With its context menu open, the row stays highlighted even if the mouse is on the menu.
                    (false, true) => r.bg(rgb(p.hover)),
                    (false, false) => r.hover(|s| s.bg(rgb(p.hover))),
                })
                // Collapsed, a drive is told apart by its letter.
                .child(match volume {
                    Some(_) if collapsed => div().w(px(17.0)).flex().justify_center().text_size(px(12.0)).font_weight(FontWeight::SEMIBOLD).child(path.display().to_string().trim_end_matches('\\').to_owned()).into_any_element(),
                    _ => theme::icon(icon, 17.0, p.accent_text).into_any_element(),
                })
                .when(collapsed, |r| {
                    let tip: SharedString = match &free {
                        Some(free) => trf!("{label}: {free} free", "{label}: {free} libres").into(),
                        None => label.clone().into(),
                    };
                    r.tooltip(move |window, cx| Tooltip::new(tip.clone()).build(window, cx))
                })
                .when(!collapsed, |r| r.child(div().flex().flex_col().flex_1().min_w_0().gap(px(4.0)).child(div().flex().items_center().gap(px(6.0)).child(div().flex_1().min_w_0().truncate().child(label)).when_some(free, |d, free| {
                    d.child(div().flex_none().text_size(px(11.5)).text_color(rgb(p.dim)).child(free))
                })).when_some(used, |d, ratio| {
                    // As in "This PC": red when less than 10 % is left.
                    d.child(div().h(px(3.0)).w_full().rounded(px(theme::round(2.0))).bg(rgb(p.track)).child(
                        div().h_full().w(gpui::relative(ratio)).rounded(px(theme::round(2.0))).bg(rgb(if ratio > 0.9 { p.danger } else { p.accent })),
                    ))
                })))
                .cursor_pointer()
                .on_click(cx.listener(move |this, _, _, cx| this.act(Action::Go(target.clone()), cx)));
            let row = self.droppable(row, path, cx);
            let row = match pinned {
                true => {
                    let (name, from, onto, favs) = (label_text.clone(), path_drag.clone(), path_drag.clone(), self.app.favorites.clone());
                    row.on_drag(DragFavorite(from), move |_, at, _, cx| {
                        cx.new(|_| Ghost { what: name.clone(), at })
                    })
                    // The line marks where it will land: above if going up, below if going down.
                    .drag_over::<DragFavorite>({
                        let onto = onto.clone();
                        move |s, d, _, _| {
                            let down = favs.iter().position(|f| f == &d.0) < favs.iter().position(|f| f == &onto);
                            let s = if down { s.border_b_2() } else { s.border_t_2() };
                            s.border_color(rgb(accent))
                        }
                    })
                    .on_drop(cx.listener(move |this, d: &DragFavorite, _, cx| {
                        this.act(Action::MoveFavorite(d.0.clone(), onto.clone()), cx);
                    }))
                    .into_any_element()
                }
                false => row.into_any_element(),
            };
            let drive = !is_virtual(&open_path) && open_path.parent().is_none();
            let rows = if pinned { &mut favorite_rows } else { &mut drive_rows };
            tall[usize::from(!pinned)] += if used.is_some() && !collapsed { 40.0 } else { row_height } + 1.0;
            rows.push(match drive || pinned {
                // Noted before the library opens the menu (its handler goes after this one).
                true => div()
                    .id(("menu-place", i))
                    .flex_none()
                    .on_mouse_down(
                        MouseButton::Right,
                        cx.listener(move |this, _, _, cx| {
                            if drive {
                                this.app.refresh_drive_shell(&open_path);
                            }
                            this.sidebar_menu = Some(open_path.clone());
                            cx.notify();
                        }),
                    )
                    .child(row)
                    .animated_menu(menu_key, move |menu, window, cx| match drive {
                        true => drive_menu(menu, &view, &menu_path, window, cx),
                        false => menu.min_w(px(210.0)).item(menu_item(&view, Lucide::PinOff, tr("Remove from favorites", "Quitar de favoritos"), "", Action::Unpin(menu_path.clone()))),
                    })
                    .into_any_element(),
                false => row.into_any_element(),
            });
        }
        tall[1] += row_height + 1.0;
        drive_rows.push(
            div()
                .id("add-network")
                .role(Role::Button)
                .aria_label(tr("Add network location", "Agregar ubicación de red"))
                .flex()
                .flex_none()
                .items_center()
                .gap(px(9.0))
                .h(px(if self.rail() { 32.0 } else { 30.0 }))
                .px(px(7.5))
                .rounded(px(theme::round(8.0)))
                .text_color(rgb(p.dim))
                .hover(|s| s.bg(rgb(p.hover)))
                .child(div().flex().flex_none().justify_center().w(px(17.0)).child(lucide(Lucide::Plus, 16.0)))
                .map(|r| match collapsed {
                    true => r.tooltip(|window, cx| Tooltip::new(tr("Add network location", "Agregar ubicación de red")).build(window, cx)),
                    false => r.child(tr("Network location", "Ubicación de red")),
                })
                .cursor_pointer()
                .on_click(cx.listener(|this, _, _, cx| {
                    this.open_network();
                    cx.notify();
                }))
                .into_any_element(),
        );
        // The tags in use, at the end.
        let used = self.app.tags.used();
        let mut tag_rows = Vec::new();
        tall[2] = used.len() as f32 * (row_height + 1.0);
        let shown = self.app.shown();
        for tag in used {
            tag_rows.push(
                div()
                    .id(("tag", tag))
                    .role(Role::Button)
                    .aria_label(tags::name(tag))
                    .flex()
                    .flex_none()
                    .items_center()
                    .gap(px(9.0))
                    .h(px(if self.rail() { 32.0 } else { 30.0 }))
                    .px(px(7.5))
                    .rounded(px(theme::round(8.0)))
                    .map(|r| match shown == Some(extras::Shown::Tag(tag)) {
                        true => r.bg(glass(p.selected)),
                        false => r.hover(|s| s.bg(rgb(p.hover))),
                    })
                    .child(div().flex().flex_none().justify_center().w(px(17.0)).child(tag_dot(tag)))
                    .map(|r| match collapsed {
                        true => r.tooltip(move |window, cx| Tooltip::new(tags::name(tag)).build(window, cx)),
                        false => r.child(tags::name(tag)),
                    })
                    .cursor_pointer()
                    .on_click(cx.listener(move |this, _, _, cx| this.act(Action::ShowTag(tag), cx)))
                    .into_any_element(),
            );
        }
        for id in &self.app.config.layout.sidebar {
            let (at, title, rows) = match id.as_str() {
                "favorites" => (0, tr("Favorites", "Favoritos"), std::mem::take(&mut favorite_rows)),
                "drives" => (1, tr("Drives", "Unidades"), std::mem::take(&mut drive_rows)),
                _ => (2, tr("Tags", "Etiquetas"), std::mem::take(&mut tag_rows)),
            };
            if rows.is_empty() {
                continue;
            }
            list = list.child(self.section_header(at, title, p, cx));
            // As a strip of icons there are no titles to open them with: everything shows.
            let open = if collapsed { 1.0 } else { self.section_glides[at].eased() };
            if open > 0.0 {
                let body = div().flex().flex_col().flex_none().gap(px(1.0)).children(rows);
                list = list.child(body.when(open < 1.0, |d| d.overflow_hidden().h(px((tall[at] - 1.0) * open))));
            }
        }
        div().flex().flex_col().flex_none().w(px(width)).h_full().overflow_hidden().child(list).children(self.update_button(p, cx)).child(self.settings_row(p, cx))
    }

    /// Bottom of the sidebar.
    /// The home page, first of the favorites.
    fn home_row(&self, p: &Palette, cx: &mut Context<Self>) -> AnyElement {
        let label = tr("Home", "Inicio");
        let current = is_home(&self.app.dir()) && self.app.shown().is_none();
        div()
            .id("home-row")
            .role(Role::Button)
            .aria_label(label)
            .flex()
            .flex_none()
            .items_center()
            .gap(px(9.0))
            .h(px(if self.rail() { 32.0 } else { 30.0 }))
            .px(px(7.5))
            .rounded(px(theme::round(8.0)))
            .map(|r| match current {
                true => r.bg(glass(p.selected)),
                false => r.hover(|s| s.bg(rgb(p.hover))),
            })
            .child(theme::icon(Icon::Symbol(Lucide::House), 17.0, p.accent_text))
            .map(|r| match self.rail() {
                true => r.tooltip(move |window, cx| Tooltip::new(label).build(window, cx)),
                false => r.child(label),
            })
            .cursor_pointer()
            .on_click(cx.listener(|this, _, _, cx| this.act(Action::Go(PathBuf::from(HOME)), cx)))
            .into_any_element()
    }

    fn settings_row(&self, p: &Palette, cx: &mut Context<Self>) -> Stateful<Div> {
        let label = tr("Settings", "Configuración");
        let current = is_settings(&self.app.dir());
        div()
            .id("settings")
            .role(Role::Button)
            .aria_label(label)
            .flex()
            .flex_none()
            .items_center()
            .gap(px(9.0))
            .h(px(if self.rail() { 32.0 } else { 30.0 }))
            .mx(px(10.0)).mb(px(2.0)).px(px(7.5))
            .rounded(px(theme::round(8.0)))
            .map(|r| match current {
                true => r.bg(glass(p.selected)),
                false => r.hover(|s| s.bg(rgb(p.hover))),
            })
            .child(lucide(Lucide::Settings, 17.0).text_color(rgb(p.accent_text)))
            .map(|r| match self.rail() {
                true => r.tooltip(move |window, cx| Tooltip::new(label).build(window, cx)),
                false => r.child(label),
            })
            .cursor_pointer()
            .on_click(cx.listener(|this, _, _, cx| this.act(Action::OpenSettings, cx)))
    }

    /// Bottom left, only when there is a new version.
    fn update_button(&self, p: &Palette, cx: &mut Context<Self>) -> Option<Stateful<Div>> {
        // How much of the bar is painted: the download as it goes, all of it while installing.
        let mut filled = None;
        let (label, ready): (SharedString, bool) = match &*self.app.update.lock().unwrap() {
            update::State::Ready(release) => (trf!("Update to {}", "Actualizar a {}", release.version).into(), true),
            update::State::Failed(..) => (tr("Retry update", "Reintentar actualización").into(), true),
            update::State::Working(update::Stage::Downloading(percent)) => {
                filled = Some(f32::from(*percent) / 100.0);
                (trf!("Downloading {}%", "Descargando {}%", percent).into(), false)
            }
            update::State::Working(update::Stage::Installing) => {
                filled = Some(1.0);
                (tr("Installing…", "Instalando…").into(), false)
            }
            update::State::Idle | update::State::Done => return None,
        };
        // A lighter blue over the button in the dark theme, a darker one in the light theme.
        let paint = if self.dark { gpui::hsla(0.0, 0.0, 1.0, 0.30) } else { gpui::hsla(0.0, 0.0, 0.0, 0.28) };
        let why: Option<SharedString> = match &*self.app.update.lock().unwrap() {
            update::State::Failed(_, error) => Some(error.clone().into()),
            _ => None,
        };
        Some(
            div()
                .id("update")
                .role(Role::Button)
                .aria_label(label.clone())
                .flex()
                .flex_none()
                .items_center()
                .gap(px(9.0))
                .mb(px(10.0))
                .h(px(32.0))
                .mx(px(10.0)).px(px(7.5))
                .rounded(px(theme::round(8.0)))
                .bg(rgb(p.accent))
                .text_color(rgb(p.on_accent))
                .font_weight(FontWeight::MEDIUM)
                .relative()
                // Clips are square here: the paint is as big and as round as the button, and what cuts it is the part done.
                .when_some(filled.filter(|part| *part > 0.0), |d, part| {
                    let whole = div().h_full().w(gpui::relative(1.0 / part)).rounded(px(theme::round(8.0))).bg(paint);
                    d.child(div().absolute().top_0().left_0().bottom_0().w(gpui::relative(part)).overflow_hidden().child(whole))
                })
                .child(lucide(Lucide::CircleArrowDown, 17.0))
                .when(!self.rail(), |d| d.child(div().min_w_0().truncate().child(label.clone())))
                .when_some(why.or_else(|| self.rail().then(|| label.clone())), |d, why| d.tooltip(move |window, cx| Tooltip::new(why.clone()).build(window, cx)))
                .map(|d| match ready {
                    true => d.hover(|s| s.opacity(0.85)).cursor_pointer().on_click(cx.listener(|this, _, _, cx| this.act(Action::Update, cx))),
                    false => d,
                }),
        )
    }

    /// Which columns fit the active pane. If width is short, "Type" goes first, then "Date", then the
    /// name is narrowed and, with very little, "Size" goes too.
    fn columns_for(&self) -> Columns {
        const SIZE_MIN: f32 = 90.0;
        let w = self.app.view_width;
        let [name, date, kind] = self.columns;
        if w >= name + date + kind + SIZE_MIN {
            Columns { name, date: Some(date), kind: Some(kind), size: true }
        } else if w >= name + date + SIZE_MIN {
            Columns { name, date: Some(date), kind: None, size: true }
        } else if w >= name + SIZE_MIN {
            Columns { name, date: None, kind: None, size: true }
        } else if w >= 140.0 + SIZE_MIN {
            Columns { name: w - SIZE_MIN, date: None, kind: None, size: true }
        } else {
            Columns { name: w.max(60.0), date: None, kind: None, size: false }
        }
    }

    fn header(&mut self, p: &Palette, cx: &mut Context<Self>) -> Div {
        let (cols, slot) = (self.columns_for(), self.app.active);
        let deep = self.app.deep.is_some();
        let binned = is_trash(&self.app.dir());
        let mut header = div()
            .flex()
            .flex_none()
            .h(px(28.0))
            .px(px(2.0))
            .text_size(px(11.5))
            .font_weight(FontWeight::MEDIUM)
            .text_color(rgb(p.dim))
            .on_drag_move(cx.listener(move |this, e: &DragMoveEvent<Resize>, _, cx| {
                let (i, origin) = (e.drag(cx).0, e.drag(cx).1);
                // In split view each header receives the other's drag: only the source one counts.
                if origin != slot {
                    return;
                }
                let before: f32 = this.columns[..i].iter().sum();
                let width = f32::from(e.event.position.x - e.bounds.left()) - before - 2.0;
                this.columns[i] = width.clamp(80.0, 900.0);
                cx.notify();
            }));
        for (i, (label, by)) in [
            (tr("Name", "Nombre"), Sort::Name),
            (if binned { tr("Deleted", "Eliminado") } else { tr("Date modified", "Fecha de modificación") }, Sort::Date),
            (if binned { tr("Original location", "Ubicación original") } else if deep { tr("Folder", "Carpeta") } else { tr("Type", "Tipo") }, Sort::Kind),
            (tr("Size", "Tamaño"), Sort::Size),
        ]
        .into_iter()
        .enumerate()
        {
            // Columns that do not fit this pane are not drawn.
            if (i == 1 && cols.date.is_none()) || (i == 2 && cols.kind.is_none()) || (i == 3 && !cols.size) {
                continue;
            }
            let (current, ascending) = self.app.sort;
            let cell = div()
                .id(("column", i))
                .role(Role::ColumnHeader)
                .aria_label(label)
                .flex()
                .flex_1()
                .min_w_0()
                .items_center()
                .gap(px(4.0))
                .px(px(8.0))
                .child(div().truncate().child(label))
                .when(current == by, |c| {
                    c.child(lucide(if ascending { Lucide::ChevronUp } else { Lucide::ChevronDown }, 12.0))
                })
                .cursor_pointer()
                .on_click(cx.listener(move |this, _, _, cx| this.act(Action::SortBy(by), cx)));
            if i == 3 {
                header = header.child(cell);
                continue;
            }
            let handle = div()
                .id(("width", i))
                .flex_none()
                .w(px(6.0))
                .h_full()
                .cursor_col_resize()
                .hover(|s| s.bg(rgb(p.line)))
                .on_drag(Resize(i, slot), |_, _, _, cx| cx.new(|_| Empty));
            let width = match i {
                0 => cols.name,
                1 => cols.date.unwrap_or_default(),
                _ => cols.kind.unwrap_or_default(),
            };
            header = header.child(
                div().flex().flex_none().w(px(width)).child(cell).child(handle),
            );
        }
        header
    }

    fn detail_rows(&mut self, range: std::ops::Range<usize>, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let p = theme::palette(self.dark);
        let targets = self.targets.clone();
        let (dx, closed, leaving) = self.exit_motion();
        let deep = self.app.deep.is_some();
        let cols = self.columns_for();
        let binned = is_trash(&self.app.dir());
        // Search results hold things from many folders: nothing is marked there.
        let git = self.app.git.lock().unwrap().get(&self.app.dir()).filter(|_| !deep).cloned();
        let bin = self.app.trash.clone();
        let bin = bin.lock().unwrap();
        range
            .filter_map(|line| {
                let row = match line_at(&self.headers, line) {
                    Ok(i) => {
                        let header = &self.headers[i];
                        let above = leaving.iter().filter(|&&r| r < header.row).count() as f32;
                        return Some(
                            div()
                                .flex()
                                .items_end()
                                .w_full()
                                .h(px(theme::row_height()))
                                .px(px(10.0))
                                .pb(px(6.0))
                                .top(px(-theme::row_height() * closed * above))
                                .text_size(px(12.5))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(rgb(p.accent_text))
                                .child(header.label.clone())
                                .into_any_element(),
                        );
                    }
                    Err(row) => row,
                };
                let e = &self.app.entries[*self.rows.get(row)?];
                let chosen = self.app.selected.contains(&e.path);
                let gone = leaving.contains(&row);
                // As the gap closes, what is below moves up.
                let above = leaving.iter().filter(|&&r| r < row).count() as f32;
                let name = if e.is_dir && crate::vaults::named(&e.path) { title(&e.path) } else { shown_name(&e.name) };
                let thumb = (!e.is_dir && extras::has_thumbnail(&e.path)).then(|| self.app.thumbs.get(&e.path)).flatten();
                let third = match e.path.parent() {
                    _ if binned => bin.get(&e.path).map(|i| i.original_parent.display().to_string()).unwrap_or_default(),
                    Some(parent) if deep => parent.display().to_string(),
                    _ => e.kind(),
                };
                let extra = [
                    format_date(e.modified),
                    third,
                    if e.is_dir { String::new() } else { format_size(e.size) },
                ];
                let icon = e.icon();
                let hidden = e.hidden;
                let mut line = div()
                    // Without an id GPUI does not repaint when the mouse enters, and the hover never shows.
                    .id("line")
                    .flex()
                    .items_center()
                    .size_full()
                    .rounded(px(theme::round(8.0)))
                    .map(|l| match chosen {
                        true => l.bg(rgb(p.accent)).text_color(rgb(p.on_accent)),
                        false => l.hover(|s| s.bg(rgb(p.hover))),
                    })
                    .child({
                        let name = div()
                            .id("name")
                            .flex()
                            .flex_none()
                            .items_center()
                            .gap(px(8.0))
                            .w(px(cols.name))
                            .px(px(8.0))
                            .child(div().flex().flex_none().items_center().justify_center().size(px(22.0)).child(match thumb {
                                Some(image) => {
                                    img(image).opacity(if hidden { 0.5 } else { 1.0 }).max_w(px(22.0)).max_h(px(22.0)).rounded(px(theme::round(3.0))).into_any_element()
                                }
                                // Hidden ones look faded (the icon by mixing colors, not with opacity).
                                None if hidden => theme::icon_faded(icon, 18.0, p.accent_text, if chosen { p.accent } else { p.surface }),
                                None => theme::icon(icon, 18.0, p.accent_text),
                            }))
                            .child(div().min_w_0().truncate().when(hidden, |d| d.opacity(0.5)).child(name))
                            .when_some(self.app.tags.get(&e.path), |d, tag| d.child(tag_dot(tag)))
                            .when_some(e.cloud, |d, state| d.child(cloud_mark(state, chosen.then_some(p.on_accent), &p)))
                            .when_some(git.as_ref().and_then(|g| g.get(&e.name)), |d, state| {
                                let color = match state {
                                    git::State::Staged => p.git_staged,
                                    git::State::New => p.git_new,
                                    git::State::Modified => p.git_modified,
                                    git::State::Conflict => p.git_conflict,
                                };
                                let color = if chosen { p.on_accent } else { color };
                                d.child(div().flex_none().ml_auto().text_size(px(10.5)).text_color(rgb(color)).child(state.label()))
                            });
                        // Selected, the whole row is dragged.
                        if chosen { name } else { self.draggable(name, row, &targets, cx) }
                    });
                // Some(Some(width)): fixed column; Some(None): takes what is left; None: does not fit and is not drawn.
                let slots = [cols.date.map(Some), cols.kind.map(Some), cols.size.then_some(None)];
                for (text, slot) in extra.into_iter().zip(slots) {
                    let Some(width) = slot else { continue };
                    let cell = div()
                        .px(px(8.0))
                        .text_size(px(12.5))
                        .when(!chosen, |c| c.text_color(rgb(p.dim)))
                        .when(hidden, |c| c.opacity(0.5))
                        .truncate()
                        .child(text);
                    line = line.child(match width {
                        Some(width) => cell.flex_none().w(px(width)),
                        None => cell.flex_1().min_w_0(),
                    });
                }
                let cell = div()
                    .id(("row", row))
                    .relative()
                    .when(self.dragging.as_ref().is_some_and(|d| d.contains(&e.path)), |c| c.opacity(0.4))
                    .w_full()
                    .h(px(theme::row_height()))
                    .px(px(2.0))
                    .py(px(1.0))
                    .when(gone, |c| c.left(px(dx)))
                    .top(px(-theme::row_height() * closed * above))
                    .child(line);
                Some(self.item(cell, row, &targets, cx).into_any_element())
            })
            .collect()
    }

    fn grid_rows(&mut self, range: std::ops::Range<usize>, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let p = theme::palette(self.dark);
        let targets = self.targets.clone();
        let (dx, _, leaving) = self.exit_motion();
        let icon = self.app.icon_size;
        let cols = self.app.grid_cols;
        let cell_w = self.cell_width();
        let mut out = Vec::new();
        for line in range {
            let mut cells = div().flex().gap(px(4.0)).pb(px(4.0)).h(px(icon + 58.0));
            for row in line * cols..((line + 1) * cols).min(self.rows.len()) {
                let e = &self.app.entries[self.rows[row]];
                let (path, name, is_dir, kind) = (e.path.clone(), e.name.clone(), e.is_dir, e.icon());
                let hidden = e.hidden;
                let selected = self.app.selected.contains(&path);
                let thumb = (!is_dir && extras::has_thumbnail(&path)).then(|| self.app.thumbs.get(&path)).flatten();
                let picture = match thumb {
                    Some(image) => {
                        let full = image.size(0);
                        let (w, h) = (u32::from(full.width) as f32, u32::from(full.height) as f32);
                        let fit = (icon * 1.125 / w.max(h)).min(1.0);
                        img(image).opacity(if hidden { 0.5 } else { 1.0 }).w(px(w * fit)).h(px(h * fit)).into_any_element()
                    }
                    None if hidden => theme::icon_faded(kind, icon, p.accent_text, if selected { p.selected } else { p.surface }),
                    None => theme::icon(kind, icon, p.accent_text),
                };
                let tip: SharedString = path.display().to_string().into();
                let cell = div()
                    .id(("cell", row))
                    .relative()
                    .when(self.dragging.as_ref().is_some_and(|d| d.contains(&path)), |c| c.opacity(0.4))
                    .flex()
                    .flex_col()
                    .flex_none()
                    .items_center()
                    .w(px(cell_w))
                    .h(px(icon + 54.0))
                    .rounded(px(theme::round(8.0)))
                    .map(|c| match selected {
                        true => c.bg(glass(p.selected)),
                        false => c.hover(|s| s.bg(rgb(p.hover))),
                    })
                    .when(leaving.contains(&row), |c| c.left(px(dx)))
                    .tooltip(move |window, cx| Tooltip::new(tip.clone()).build(window, cx))
                    .child({
                        let picture = div()
                            .id("icon")
                            .flex()
                            .items_center()
                            .justify_center()
                            .mt(px(8.0))
                            .h(px(icon))
                            .child(picture);
                        if selected { picture } else { self.draggable(picture, row, &targets, cx) }
                    })
                    .when_some(self.app.tags.get(&path), |c, tag| c.child(tag_dot(tag).absolute().top(px(6.0)).right(px(8.0))))
                    .when_some(e.cloud, |c, state| c.child(cloud_mark(state, None, &p).absolute().top(px(4.0)).left(px(6.0))))
                    // The name, centered and two lines at most.
                    .child({
                        let label = div()
                            .id("name")
                            .mt(px(8.0))
                            .px(px(5.0))
                            .w_full()
                            .text_center()
                            .text_size(px(12.5))
                            .line_height(px(16.0))
                            .line_clamp(2)
                            .text_ellipsis()
                            .when(hidden, |d| d.opacity(0.5))
                            .child(shown_name(&name));
                        if selected { label } else { self.draggable(label, row, &targets, cx) }
                    });
                cells = cells.child(self.item(cell, row, &targets, cx));
            }
            out.push(cells.into_any_element());
        }
        out
    }

    /// Offset of what is being deleted, share of its gap already closed, and its rows.
    fn exit_motion(&self) -> (f32, f32, Vec<usize>) {
        let Some((paths, since)) = &self.app.leaving else {
            return (0.0, 0.0, Vec::new());
        };
        let t = since.elapsed().as_secs_f32();
        let out = (t / SLIDE).min(1.0);
        let close = ((t - SLIDE) / COLLAPSE).clamp(0.0, 1.0);
        let rows = (0..self.rows.len())
            .filter(|&row| paths.contains(&self.app.entries[self.rows[row]].path))
            .collect();
        // It leaves accelerating and the gap closes smoothly at both ends.
        // Deleting goes right; restoring, the opposite.
        let side = if self.app.restoring { -2000.0 } else { 2000.0 };
        (out * out * side, close * close * (3.0 - 2.0 * close), rows)
    }

    /// Ctrl + wheel: enlarges or shrinks icons, and switches between list and icons.
    fn zoom(&mut self, larger: bool, cx: &mut Context<Self>) {
        let app = &mut self.app;
        if app.grid {
            let size = app.icon_size * if larger { 1.15 } else { 1.0 / 1.15 };
            app.grid = size >= 44.0;
            app.icon_size = size.clamp(48.0, 192.0);
        } else if larger {
            app.grid = true;
        }
        app.sort_entries();
        cx.notify();
    }

    /// A card per drive with its free space.
    fn drive_cards(&mut self, p: &Palette, cx: &mut Context<Self>) -> Div {
        let volumes = self.app.volumes.lock().map(|v| v.clone()).unwrap_or_default();
        let mut cards = div().flex().flex_wrap().gap(px(12.0)).pt(px(8.0));
        for (i, v) in volumes.into_iter().enumerate() {
            let ratio = if v.total > 0 { v.total.saturating_sub(v.free) as f32 / v.total as f32 } else { 0.0 };
            let text = if v.total > 0 {
                trf!("{} free of {}", "{} libres de {}", format_size(v.free), format_size(v.total))
            } else {
                tr("Not available", "No disponible").to_owned()
            };
            let root = v.root.clone();
            let (view, menu_root, down_root) = (cx.entity().downgrade(), v.root.clone(), v.root.clone());
            let menu_open = self.card_menu.as_ref() == Some(&v.root);
            let card =                 div()
                    .id(("drive", i))
                    .role(Role::Button)
                    .aria_label(v.name.clone())
                    .flex()
                    .flex_col()
                    .gap(px(10.0))
                    .w(px(280.0))
                    .p(px(14.0))
                    .rounded(px(theme::round(10.0)))
                    .bg(rgb(if menu_open { p.selected } else { p.field }))
                    .hover(|s| s.bg(glass(p.selected)))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(10.0))
                            .child(theme::icon(Icon::Drive, 28.0, p.accent_text))
                            .child(div().truncate().font_weight(FontWeight::MEDIUM).child(v.name)),
                    )
                    .child(div().h(px(8.0)).w_full().rounded(px(theme::round(4.0))).bg(rgb(p.track)).child(
                        // Red when less than 10 % is left.
                        div().h_full().w(gpui::relative(ratio)).rounded(px(theme::round(4.0))).bg(rgb(if ratio > 0.9 { p.danger } else { p.accent })),
                    ))
                    .child(div().text_size(px(12.0)).text_color(rgb(p.dim)).child(text))
                    .cursor_pointer()
                    .on_click(cx.listener(move |this, _, _, cx| this.act(Action::Go(root.clone()), cx)));
            cards = cards.child(
                div()
                    .id(("menu-drive", i))
                    .on_mouse_down(
                        MouseButton::Right,
                        cx.listener(move |this, _, _, cx| {
                            this.app.refresh_drive_shell(&down_root);
                            this.card_menu = Some(down_root.clone());
                            cx.notify();
                        }),
                    )
                    .child(card)
                    .animated_menu(("drive-context", i), move |menu, window, cx| drive_menu(menu, &view, &menu_root, window, cx)),
            );
        }
        cards
    }

    /// "This PC": the drives.
    fn this_pc(&mut self, p: &Palette, cx: &mut Context<Self>) -> Div {
        let cards = self.drive_cards(p, cx);
        div().flex().flex_col().flex_1().min_h_0().px(px(12.0)).pt(px(8.0)).child(cards)
    }

    /// The home page: where one goes most, the drives and what was opened lately.
    fn home_view(&mut self, p: &Palette, cx: &mut Context<Self>) -> Div {
        let heading = |text: &'static str| div().pt(px(10.0)).font_weight(FontWeight::SEMIBOLD).text_size(px(15.0)).child(text);
        let mut favorites = div().flex().flex_wrap().gap(px(12.0));
        for (i, dir) in self.app.favorites.clone().into_iter().enumerate() {
            let (icon, name) = favorite(&dir);
            let target = dir.clone();
            let card = div()
                .id(("home-favorite", i))
                .role(Role::Button)
                .aria_label(name.clone())
                .flex()
                .items_center()
                .gap(px(12.0))
                .w(px(176.0))
                .h(px(48.0))
                .px(px(12.0))
                .rounded(px(theme::round(10.0)))
                .bg(glass(p.field))
                .hover(|s| s.bg(glass(p.selected)))
                .child(theme::icon(icon, 24.0, p.accent_text))
                .child(div().min_w_0().truncate().font_weight(FontWeight::MEDIUM).child(name))
                .cursor_pointer()
                .on_click(cx.listener(move |this, _, _, cx| this.act(Action::Go(target.clone()), cx)));
            favorites = favorites.child(self.droppable(card, dir, cx));
        }
        let drives = self.drive_cards(p, cx);

        let recents = self.app.recents.lock().map(|r| r.clone()).unwrap_or_default();
        let mut recent = div().flex().flex_col().gap(px(2.0));
        for (i, (path, when)) in recents.into_iter().enumerate() {
            let thumb = extras::has_thumbnail(&path).then(|| self.app.thumbs.get(&path)).flatten();
            let picture = match thumb {
                Some(image) => img(image).max_w(px(24.0)).max_h(px(24.0)).rounded(px(theme::round(3.0))).into_any_element(),
                None => theme::icon(Entry::icon_of(&path, false), 20.0, p.accent_text).into_any_element(),
            };
            let (open, reveal) = (path.clone(), path.clone());
            let row = div()
                .id(("home-recent", i))
                .role(Role::Button)
                .aria_label(title(&path))
                .group("home-recent")
                .flex()
                .items_center()
                .gap(px(12.0))
                .h(px(40.0))
                .px(px(10.0))
                .rounded(px(theme::round(8.0)))
                .hover(|s| s.bg(rgb(p.hover)))
                .child(div().flex().flex_none().items_center().justify_center().size(px(24.0)).child(picture))
                .child(div().flex_none().max_w(px(320.0)).truncate().child(title(&path)))
                .child(div().flex_1().min_w_0().truncate().text_size(px(12.0)).text_color(rgb(p.dim)).child(path.parent().map(|d| d.display().to_string()).unwrap_or_default()))
                .child(div().flex_none().text_size(px(12.0)).text_color(rgb(p.dim)).child(ago(when)))
                .child(
                    icon_button(("home-reveal", i), Lucide::FolderSearch, tr("Show in folder", "Mostrar en la carpeta"), true, p)
                        .cursor_pointer()
                        .on_click(cx.listener(move |this, _, _, cx| {
                            cx.stop_propagation();
                            this.act(Action::Reveal(reveal.clone()), cx);
                        })),
                )
                .cursor_pointer()
                .on_click(cx.listener(move |this, _, _, cx| this.act(Action::Activate(open.clone()), cx)));
            recent = recent.child(row);
        }
        if self.app.recents.lock().is_ok_and(|r| r.is_empty()) {
            recent = recent.child(div().py(px(10.0)).text_color(rgb(p.dim)).child(tr("Nothing opened lately.", "Todavía no abriste nada.")));
        }
        let more = div()
            .id("home-more")
            .role(Role::Button)
            .aria_label(tr("See all recent files", "Ver todos los recientes"))
            .pt(px(6.0))
            .pl(px(10.0))
            .text_size(px(12.5))
            .text_color(rgb(p.accent_text))
            .child(tr("See all", "Ver todos"))
            .cursor_pointer()
            .on_click(cx.listener(|this, _, _, cx| this.act(Action::ShowRecent, cx)));
        let page = div()
            .flex()
            .flex_col()
            .gap(px(12.0))
            .w_full()
            .pb(px(24.0))
            .child(heading(tr("Favorites", "Favoritos")))
            .child(favorites)
            .child(heading(tr("Drives", "Unidades")))
            .child(drives)
            .child(heading(tr("Recent", "Recientes")))
            .child(recent)
            .child(more);
        div().flex().flex_1().min_h_0().px(px(16.0)).pt(px(4.0)).child(div().id("home").size_full().overflow_y_scroll().child(page))
    }

    /// `view` coming up and in since `since`.
    fn risen<E: Styled>(&self, since: Instant, view: E, window: &mut Window) -> E {
        let t = (since.elapsed().as_secs_f32() / (self.animation * 1.4).max(0.001)).min(1.0);
        if t < 1.0 {
            window.request_animation_frame();
        }
        let eased = 1.0 - (1.0 - t).powi(3);
        view.relative().top(px(16.0 * (1.0 - eased))).opacity(eased)
    }

    fn file_list(&mut self, width: f32, window: &mut Window, p: &Palette, cx: &mut Context<Self>) -> Div {
        // With a search running its results show, also from "This PC" or Settings.
        let searching_now = self.app.deep.is_some();
        if is_settings(&self.app.dir()) && !searching_now {
            let view = self.settings_view(window, p, cx);
            return self.risen(self.app.changed, view, window);
        }
        if is_this_pc(&self.app.dir()) && !searching_now {
            let view = self.this_pc(p, cx);
            return self.risen(self.app.changed, view, window);
        }
        if is_home(&self.app.dir()) && !searching_now {
            let view = self.home_view(p, cx);
            return self.risen(self.app.changed, view, window);
        }
        if let Some(folder) = usage_of(&self.app.dir()).filter(|_| !searching_now) {
            let view = self.usage_view(folder, window, p, cx);
            return self.risen(self.app.changed, view, window);
        }
        // The list rises on folder change. Without animations, t is 1 from the start.
        let t = (self.app.changed.elapsed().as_secs_f32() / (self.animation * 1.4).max(0.001)).min(1.0);
        if t < 1.0 {
            window.request_animation_frame();
        }
        let eased = 1.0 - (1.0 - t).powi(3);

        // Which columns fit depends on the width of this pane.
        self.app.view_width = width;
        let count = self.rows.len();
        let slot = self.app.active;
        let list = if self.app.grid {
            self.app.grid_cols = ((width / (self.app.icon_size + 56.0)) as usize).max(1);
            let cols = self.app.grid_cols;
            if let Some(row) = self.app.scroll_to.take() {
                self.scroll.scroll_to_item(row / cols, ScrollStrategy::Nearest);
            }
            uniform_list(format!("grid{slot}"), count.div_ceil(cols), cx.processor(move |this, range, _, cx| this.with_slot(slot, |this| this.grid_rows(range, cx))))
        } else {
            if let Some(row) = self.app.scroll_to.take() {
                self.scroll.scroll_to_item(line_of(&self.headers, row), ScrollStrategy::Nearest);
            }
            uniform_list(format!("details{slot}"), count + self.headers.len(), cx.processor(move |this, range, _, cx| this.with_slot(slot, |this| this.detail_rows(range, cx))))
        };

        if self.marquee.is_some() && !cx.has_active_drag() {
            self.marquee = None;
        }
        let selecting = self.marquee.as_ref().is_some_and(|m| m.slot == slot);
        let frame_of = selecting.then(|| self.sweep(window)).flatten();
        if selecting {
            // Follows the pointer, the wheel and the automatic scrolling.
            window.request_animation_frame();
        }

        let view = cx.entity().downgrade();
        let wheel = view.clone();
        let sweeper = view.clone();
        let zoom = canvas(
            |_, _, _| (),
            move |bounds, _, window, _| {
                window.on_mouse_event(move |e: &ScrollEvent, phase, _, cx| {
                    // Before the list scrolls.
                    if phase.capture() && e.modifiers.control && bounds.contains(&e.position) {
                        let larger = f32::from(e.delta.pixel_delta(px(20.0)).y) > 0.0;
                        let _ = wheel.update(cx, |this, cx| this.zoom(larger, cx));
                        cx.stop_propagation();
                    }
                });
            },
        )
        .absolute()
        .size_full();

        let area = div()
            .id(format!("list{slot}"))
            .relative()
            .flex_1()
            .min_h_0()
            .overflow_hidden()
            .child(zoom)
            .child(div().size_full().px(px(EDGE)).child(list.track_scroll(&self.scroll).size_full()))
            .when_some(frame_of, |d, r| {
                let mut fill: gpui::Hsla = rgb(p.accent).into();
                fill.a = 0.18;
                d.child(div().absolute().left(r.origin.x).top(r.origin.y).w(r.size.width).h(r.size.height).bg(fill).border_1().border_color(rgb(p.accent)))
            })
            .on_drag(DragMarquee, move |_, _, window, cx| {
                let ctrl = window.modifiers().control;
                let _ = sweeper.update(cx, |this, cx| {
                    let base = if ctrl { this.app.selected.clone() } else { HashSet::new() };
                    this.marquee = Some(Marquee { slot, start: None, base });
                    cx.notify();
                });
                cx.new(|_| Empty)
            })
            .child(div().absolute().inset_0().child(Scrollbar::vertical(&self.scroll).viewport_from_layout()))
            .capture_any_mouse_down(cx.listener(|this, event: &gpui::MouseDownEvent, window, cx| {
                this.context = None;
                this.press = event.position;
                // The Windows "New" is requested before the background menu opens.
                if event.button == MouseButton::Right {
                    this.app.refresh_new_menu();
                }
                window.focus(&this.focus, cx);
            }))
            .on_click(cx.listener(|this, event: &ClickEvent, window, cx| {
                // A click on the empty space, below whatever there is, deselects.
                let cell = if this.app.grid { this.app.icon_size + 58.0 } else { theme::row_height() };
                let lines = if this.app.grid {
                    this.rows.len().div_ceil(this.app.grid_cols.max(1))
                } else {
                    this.rows.len() + this.headers.len()
                };
                let state = this.scroll.0.borrow();
                let bounds = state.base_handle.bounds();
                let offset = state.base_handle.offset();
                drop(state);
                let at = event.position();
                let y = f32::from(at.y - bounds.top() - offset.y);
                let beside = this.app.grid
                    && f32::from(at.x - bounds.left()) > this.app.grid_cols as f32 * (this.app.view_width / this.app.grid_cols.max(1) as f32);
                let _ = window;
                let margin = at.x < bounds.left() || at.x > bounds.right();
                if y > lines as f32 * cell || beside || margin {
                    this.app.selected.clear();
                    cx.notify();
                }
            }));
        // Dropping on the list's empty space leaves the files in this folder.
        let here = self.app.dir();
        let (wash, frame) = (theme::drop_wash(p), p.accent_text);
        let area = match self.app.deep {
            Some(_) => area,
            None => {
                let outside = here.clone();
                area.on_drop(cx.listener(move |this, files: &DragFiles, window, cx| {
                    let copy = window.modifiers().control;
                    this.drop_files(files.0.to_vec(), here.clone(), copy, cx);
                }))
                // Files from other programs: the area takes the empty space and covers the window's handler.
                .on_drop(cx.listener(move |this, files: &ExternalPaths, _, cx| {
                    this.drop_files(files.0.to_vec(), outside.clone(), true, cx);
                }))
                // While something from outside is dragged over, the list is tinted and framed.
                .drag_over::<ExternalPaths>(move |s, _, _, _| {
                    s.bg(wash).border_2().border_color(rgb(frame)).rounded(px(theme::round(10.0)))
                })
            }
        };
        let area = area
            .animated_menu(("area-context", slot), move |menu, window, cx| match view.upgrade() {
                Some(this) => {
                    let parts = this.read(cx).menu_parts();
                    assemble(menu.min_w(px(230.0)), parts, &view, window, cx)
                }
                None => menu,
            })
            .occlude();

        div()
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .pt(px(8.0 + 16.0 * (1.0 - eased)))
            .when_some(self.app.error.clone(), |d, error| d.child(div().px(px(EDGE)).text_color(rgb(p.danger)).child(error)))
            .when(!self.app.grid, |d| d.child(div().flex().flex_col().flex_none().px(px(EDGE)).child(self.header(p, cx))))
            .when(self.rows.is_empty() && self.app.deep.is_some(), |d| {
                let running = self.app.deep.as_ref().is_some_and(|s| !s.finished());
                let message = if let Some(shown) = self.app.shown() {
                    match shown {
                        extras::Shown::Tag(_) => tr("Nothing left with this tag", "No queda nada con esta etiqueta").to_owned(),
                        extras::Shown::Recent => tr("No recent files", "No hay archivos recientes").to_owned(),
                        extras::Shown::Duplicates if running => tr("Looking for duplicates…", "Buscando duplicados…").to_owned(),
                        extras::Shown::Duplicates => tr("No duplicate files here", "No hay archivos duplicados aquí").to_owned(),
                    }
                } else if self.app.search_everywhere && self.app.index_pending {
                    tr("Indexing the computer…", "Indexando el equipo…").to_owned()
                } else if running { tr("Searching…", "Buscando…").to_owned() } else { trf!("No results for \"{}\"", "Sin resultados para «{}»", self.app.search.trim()) };
                d.child(div().px(px(EDGE + 8.0)).py(px(14.0)).text_size(px(13.0)).text_color(rgb(p.dim)).child(message))
            })
            .child(area)
    }

    /// Next to the count while the duplicates are shown.
    fn duplicate_buttons(&self, p: &Palette, cx: &mut Context<Self>) -> Vec<Stateful<Div>> {
        if self.app.shown() != Some(extras::Shown::Duplicates) {
            return Vec::new();
        }
        let button = |id, label: &'static str| pill(id, label, p.field, p.text).h(px(24.0)).px(px(10.0)).cursor_pointer();
        vec![
            button("select-copies", tr("Select the extra copies", "Seleccionar las copias")).on_click(cx.listener(|this, _, _, cx| this.act(Action::SelectCopies, cx))),
            button("close-duplicates", tr("Back to the folder", "Volver a la carpeta")).on_click(cx.listener(|this, _, _, cx| this.act(Action::CloseDuplicates, cx))),
        ]
    }

    fn status_bar(&mut self, selected: usize, window: &mut Window, p: &Palette, cx: &mut Context<Self>) -> Div {
        let total = self.rows.len();
        let text = if self.app.loading.is_some() && total == 0 {
            tr("Loading…", "Cargando…").to_owned()
        } else if self.app.deep.as_ref().is_some_and(|s| !s.finished()) {
            counted(total, ("Searching… {} found", "Buscando… {} encontrado"), ("Searching… {} found", "Buscando… {} encontrados"))
        } else if self.app.search_contents && self.app.deep.is_none() && !self.app.search.is_empty() {
            tr("Press Enter to search inside the files", "Pulsa Enter para buscar dentro de los archivos").to_owned()
        } else if let (true, Some(index)) = (self.app.search_everywhere, &self.app.index) {
            match index.status() {
                (false, n) => trf!("Indexing the computer… {} items (you can search when it finishes)", "Indexando el equipo… {} elementos (ya se puede buscar cuando termine)", thousands(n)),
                (true, n) if self.app.search.trim().is_empty() => trf!("Type to search the whole computer ({} items indexed)", "Escribe para buscar en todo el equipo ({} elementos indexados)", thousands(n)),
                (true, n) => {
                    let results = counted(total, ("{} result", "{} resultado"), ("{} results", "{} resultados"));
                    trf!("{results} (of {} items indexed)", "{results} (de {} elementos indexados)", thousands(n))
                }
            }
        } else if let Some(shown) = self.app.shown() {
            match shown {
                extras::Shown::Tag(tag) => trf!("Tag {}: {total}", "Etiqueta {}: {total}", tags::name(tag)),
                extras::Shown::Recent => trf!("Recent: {total}", "Recientes: {total}"),
                extras::Shown::Duplicates => {
                    // All but one of each set.
                    let mut seen = std::collections::HashSet::new();
                    let spare: u64 = self.app.dupes.lock().map_or(0, |sets| {
                        let entries = self.rows.iter().map(|&i| &self.app.entries[i]);
                        entries.filter(|e| sets.get(&e.path).is_some_and(|set| !seen.insert(*set))).map(|e| e.size).sum()
                    });
                    trf!("Duplicates: {total} files, {} can be freed", "Duplicados: {total} archivos, se pueden liberar {}", format_size(spare))
                }
            }
        } else if is_settings(&self.app.dir()) {
            tr("Settings", "Configuración").to_owned()
        } else if is_home(&self.app.dir()) {
            tr("Home", "Inicio").to_owned()
        } else if let Some(folder) = usage_of(&self.app.dir()) {
            self.app.usage.as_ref().and_then(|scan| {
                let tree = scan.tree();
                let at = tree.find(&folder)?;
                let files = counted(tree.files as usize, ("{} file", "{} archivo"), ("{} files", "{} archivos"));
                let mut text = trf!("{} in {files}", "{} en {files}", format_size(tree.size(at)));
                if tree.unread > 0 {
                    text += &counted(tree.unread as usize, (", {} folder could not be read", ", {} carpeta no se pudo leer"), (", {} folders could not be read", ", {} carpetas no se pudieron leer"));
                }
                if scan.stopped() {
                    text += tr(", stopped halfway", ", detenido a medias");
                }
                Some(text)
            }).unwrap_or_default()
        } else if is_this_pc(&self.app.dir()) {
            counted(self.app.volumes.lock().map_or(0, |v| v.len()), ("{} drive", "{} unidad"), ("{} drives", "{} unidades"))
        } else if selected > 0 {
            trf!("{selected} of {total} selected", "{selected} de {total} seleccionados")
        } else {
            items_count(total)
        };
        let bar = div()
            .flex()
            .flex_none()
            .items_center()
            .gap(px(12.0))
            // Fixed height: the list does not jump when the buttons appear.
            .h(px(36.0))
            .px(px(12.0))
            .text_size(px(11.5))
            .text_color(rgb(p.dim))
            .child(text)
            .children(self.stop_scan_button(p, cx))
            .children(self.duplicate_buttons(p, cx))
            .child(div().flex_1())
            .child(self.actions(selected, window, p, cx).text_color(rgb(p.text)));
        bar
    }

    /// Card at the bottom right with the running job; it can be collapsed and cancelled.
    fn job_card(&self, p: &Palette, cx: &mut Context<Self>) -> Option<Stateful<Div>> {
        let (_, progress) = self.app.job.as_ref()?;
        let progress = progress.clone();
        let (bytes, all) = (progress.bytes.load(Relaxed), progress.total_bytes.load(Relaxed));
        let fraction = if all > 0 { (bytes as f32 / all as f32).min(1.0) } else { 0.0 };
        let (files, total_files) = (progress.files.load(Relaxed), progress.total_files.load(Relaxed));
        let label = match progress.label() {
            l if l.is_empty() => tr("Working", "Trabajando").to_owned(),
            l => l,
        };
        let paused = progress.paused.load(Relaxed);
        let label = if paused { tr("Paused", "En pausa").to_owned() } else { label };
        let title = if all > 0 { format!("{label} {}%", (fraction * 100.0) as u32) } else { format!("{label}…") };
        let button = |id: &'static str, icon: Lucide, name: &'static str| {
            div()
                .id(id)
                .role(Role::Button)
                .aria_label(name)
                .flex()
                .items_center()
                .justify_center()
                .size(px(22.0))
                .rounded(px(theme::round(6.0)))
                .hover(|s| s.bg(rgb(p.hover)))
                .child(lucide(icon, 13.0))
        };
        let collapsed = self.job_collapsed;
        let pause = progress.copying.load(Relaxed).then(|| {
            let progress = progress.clone();
            let (icon, name) = if paused { (Lucide::Play, tr("Resume", "Reanudar")) } else { (Lucide::Pause, tr("Pause", "Pausar")) };
            button("job-pause", icon, name).cursor_pointer().on_click(cx.listener(move |_, _, _, cx| {
                progress.paused.store(!paused, Relaxed);
                cx.notify();
            }))
        });
        let header = div()
            .flex()
            .items_center()
            .gap(px(4.0))
            .child(div().flex_1().font_weight(FontWeight::MEDIUM).child(title))
            .children(pause)
            .child(
                button("job-collapse", if collapsed { Lucide::ChevronUp } else { Lucide::ChevronDown }, tr("Show or hide details", "Mostrar u ocultar detalles"))
                    .cursor_pointer()
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.job_collapsed = !this.job_collapsed;
                        cx.notify();
                    })),
            )
            .child(
                button("job-cancel", Lucide::X, tr("Cancel", "Cancelar"))
                    .cursor_pointer()
                    .on_click(cx.listener(move |_, _, _, _| progress.cancel.store(true, Relaxed))),
            );
        let track = div()
            .h(px(6.0))
            .w_full()
            .rounded(px(theme::round(3.0)))
            .bg(rgb(p.track))
            .child(div().h_full().w(gpui::relative(fraction)).rounded(px(theme::round(3.0))).bg(rgb(p.accent)));
        let details = div().text_size(px(11.5)).text_color(rgb(p.dim)).child(match all {
            0 => tr("Calculating…", "Calculando…").to_owned(),
            _ => {
                let (en, es) = if total_files == 1 { ("file", "archivo") } else { ("files", "archivos") };
                let what = tr(en, es);
                trf!("{} of {} {what}, {} of {}", "{} de {} {what}, {} de {}", files, total_files, format_size(bytes), format_size(all))
            }
        });
        Some(
            div()
                .id("job")
                .absolute()
                .right(px(16.0))
                .bottom(px(40.0))
                .w(px(300.0))
                .flex()
                .flex_col()
                .gap(px(8.0))
                .p(px(12.0))
                .rounded(px(theme::round(12.0)))
                .bg(rgb(p.chrome))
                .border_1()
                .border_color(rgb(p.line))
                .text_size(px(12.5))
                .occlude()
                .child(header)
                .child(track)
                .when(!collapsed, |c| c.child(details)),
        )
    }

    fn dialog_view(&mut self, window: &mut Window, p: &Palette, cx: &mut Context<Self>) -> Option<AnyElement> {
        let closed_at = if self.app.dialog.is_some() {
            self.app.fading = None;
            None
        } else {
            let since = self.app.fading.as_ref()?.1;
            if self.progress(since) >= 1.0 {
                self.app.fading = None;
                return None;
            }
            Some(since)
        };
        let dialog = self.app.dialog.clone().or_else(|| self.app.fading.as_ref().map(|f| f.0.clone()))?;
        // When closing it was fully open already; `dialog_opened` is not touched so the next one animates.
        let opening = match closed_at {
            Some(_) => 1.0,
            None => {
                let opened = *self.app.dialog_opened.get_or_insert_with(Instant::now);
                self.progress(opened)
            }
        };
        let closing = closed_at.map(|at| self.progress(at));
        if closing.is_some() || opening < 1.0 {
            window.request_animation_frame();
        }

        let heading = match &dialog {
            Dialog::Rename(..) => tr("Rename", "Renombrar"),
            Dialog::NewFolder(_) => tr("New folder", "Nueva carpeta"),
            Dialog::BulkRename(..) => tr("Rename several", "Cambiar varios nombres"),
            Dialog::Delete(_) => tr("Delete", "Eliminar"),
            Dialog::Purge(_) => tr("Delete permanently", "Eliminar para siempre"),
            Dialog::Message(_) => tr("Notice", "Aviso"),
            Dialog::Conflict(..) => tr("Already exists", "Ya existe"),
            Dialog::Properties(..) => tr("Properties", "Propiedades"),
            Dialog::Phone(_) => tr("Transfer by QR", "Transferir por QR"),
            Dialog::Hash(..) => tr("Verify SHA-256", "Verificar SHA-256"),
            Dialog::Report(_) => tr("Report a problem", "Informar de un problema"),
            Dialog::NewVault(..) => tr("New vault", "Nueva bóveda"),
            Dialog::Unlock(..) => tr("Locked vault", "Bóveda bloqueada"),
        };
        let small = |text: String| div().text_size(px(11.5)).text_color(rgb(p.dim)).child(text);
        let field = || {
            div()
                .flex()
                .items_center()
                .h(px(34.0))
                .px(px(4.0))
                .rounded(px(theme::round(8.0)))
                .bg(glass(p.field))
                .child(talis_shared::controls::field(&self.name))
        };
        let mut body = div().flex().flex_col().gap(px(8.0)).pt(px(8.0));
        match &dialog {
            Dialog::NewVault(_, _, _, problem) => {
                body = body
                    .child(small(tr("Name", "Nombre").into()))
                    .child(field())
                    .child(password_field(&self.secret, "secret-eye", !self.shown[0], p, cx.listener(|this, _, window, cx| this.toggle_password(0, window, cx))))
                    .child(password_field(&self.repeat, "repeat-eye", !self.shown[1], p, cx.listener(|this, _, window, cx| this.toggle_password(1, window, cx))))
                    .child(small(tr("If the password is lost, what is inside cannot be recovered. Files are added as encrypted copies: the originals stay where they are.", "Si pierdes la contraseña, lo de adentro no se puede recuperar. Los archivos entran como copias cifradas: los originales quedan donde están.").into()));
                if let Some(problem) = problem {
                    body = body.child(div().text_color(rgb(p.danger)).child(problem.clone()));
                }
            }
            Dialog::Unlock(target, _, problem) => {
                let eye = cx.listener(|this, _, window, cx| this.toggle_password(0, window, cx));
                body = body.child(div().truncate().child(title(target))).child(password_field(&self.secret, "secret-eye", !self.shown[0], p, eye));
                if let Some(problem) = problem {
                    body = body.child(div().text_color(rgb(p.danger)).child(problem.clone()));
                }
            }
            Dialog::Rename(..) | Dialog::NewFolder(_) => body = body.child(field()),
            Dialog::BulkRename(paths, pattern) => {
                body = body.child(field()).child(small(tr("{n} is the number and {name} the current name.", "{n} es el número y {name} el nombre actual.").into()));
                for (old, new) in ops::bulk_names(&paths[..paths.len().min(3)], pattern) {
                    body = body.child(div().truncate().child(format!("{}  →  {new}", title(&old))));
                }
                body = body.child(small(items_count(paths.len())));
            }
            Dialog::Delete(paths) => {
                let what = match paths.as_slice() {
                    [one] => trf!("\"{}\"", "«{}»", title(one)),
                    many => trf!("{} items", "{} elementos", many.len()),
                };
                let (question, note) = if crate::vaults::split(&self.app.dir()).is_some() {
                    (
                        trf!("Delete {what} from the vault?", "¿Eliminar {what} de la bóveda?"),
                        tr("There is no recycle bin inside a vault: this cannot be undone.", "Dentro de una bóveda no hay papelera: no se puede deshacer."),
                    )
                } else {
                    (
                        trf!("Move {what} to the recycle bin?", "¿Mover {what} a la papelera?"),
                        tr("On drives without a recycle bin (USB or network) it may be deleted permanently.", "En discos sin papelera (USB o red) puede borrarse para siempre."),
                    )
                };
                body = body.child(div().child(question)).child(small(note.into()));
            }
            Dialog::Purge(paths) => {
                body = body
                    .child(div().child(counted(paths.len(), ("Delete {} item permanently?", "¿Eliminar {} elemento para siempre?"), ("Delete {} items permanently?", "¿Eliminar {} elementos para siempre?"))))
                    .child(small(tr("This cannot be undone.", "No se puede deshacer.").into()));
            }
            Dialog::Message(text) => {
                body = body.child(div().id("notice").max_h(px(260.0)).overflow_y_scroll().child(text.clone()));
            }
            Dialog::Conflict(_, dir, _, clashes) => {
                let mut choices = div().flex().gap(px(8.0)).pt(px(6.0));
                for (id, label, policy) in [
                    ("replace", tr("Replace", "Reemplazar"), Policy::Replace),
                    ("both", tr("Keep both", "Conservar ambos"), Policy::KeepBoth),
                    ("skip", tr("Skip", "Omitir"), Policy::Skip),
                ] {
                    choices = choices.child(pill(id, label, p.field, p.text).cursor_pointer().on_click(cx.listener(
                        move |this, _, _, cx| {
                            this.app.resolve(false, Some(policy));
                            cx.notify();
                        },
                    )));
                }
                body = body
                    .child(div().child({
                        let exist = counted(*clashes, ("{} item already exists", "{} elemento ya existe"), ("{} items already exist", "{} elementos ya existen"));
                        trf!("{exist} in \"{}\".", "{exist} en «{}».", title(dir))
                    }))
                    .child(small(tr("What is replaced goes to the recycle bin (on USB or network drives it may be deleted permanently). Folders are replaced whole, not merged.", "Lo reemplazado va a la papelera (en USB o red puede borrarse para siempre). Las carpetas se reemplazan enteras, no se combinan.").into()))
                    .child(choices);
            }
            Dialog::Phone(server) => {
                body = body
                    .child(div().flex().justify_center().child(qr_view(server.code)))
                    .child(div().child(match server.count {
                        1 => tr("Scan it with the phone's camera to download the file.", "Para bajar el archivo, escanea el código con la cámara del celular.").to_owned(),
                        many => trf!("Scan it with the phone's camera to download {many} files.", "Para bajar {many} archivos, escanea el código con la cámara del celular."),
                    }))
                    .child(small(server.url.clone()))
                    .child(small(tr("Both on the same network. Closing this stops sharing. The transfer is not encrypted: avoid public networks.", "Los dos en la misma red. Al cerrar esto se deja de compartir. La transferencia no va cifrada: mejor no usarla en redes públicas.").into()))
                    .child(small(tr("If it does not open, allow Talis Files in the Windows firewall (private networks).", "Si no abre, hay que permitir Talis Files en el firewall de Windows (redes privadas).").into()));
            }
            Dialog::Hash(path, hashing, pasted) => {
                body = body.child(div().truncate().child(title(path)));
                let computed = hashing.result.get();
                body = body.child(small(match computed {
                    None => tr("Calculating…", "Calculando…").to_owned(),
                    Some(Ok(hash)) => hash.clone(),
                    Some(Err(e)) => e.clone(),
                }));
                body = body.child(small(tr("Paste the published SHA-256:", "SHA-256 publicado:").into())).child(field());
                if let (Some(Ok(hash)), false) = (computed, pasted.trim().is_empty()) {
                    let (text, color) = match ops::find_sha256(pasted) {
                        Some(expected) if expected == *hash => (tr("✓ It matches", "✓ Coincide"), p.accent),
                        Some(_) => (tr("✗ It does NOT match: do not run it", "✗ NO coincide: no lo ejecutes"), p.danger),
                        None => (tr("That is not a SHA-256", "Eso no es un SHA-256"), p.dim),
                    };
                    body = body.child(div().font_weight(FontWeight::SEMIBOLD).text_color(rgb(color)).child(text));
                }
            }
            Dialog::Properties(path, progress, name, marks) => {
                body = body.child(self.properties(window, path, progress, name, *marks, p, cx));
            }
            Dialog::Report(text) => {
                body = body
                    .child(small(tr("This is everything that will be sent. It holds no file or folder names, and nothing leaves your computer until you send the form on GitHub.", "Esto es todo lo que se enviará. No tiene nombres de archivos ni carpetas, y nada sale de tu equipo hasta que envíes el formulario en GitHub.").into()))
                    .child(div().id("report-text").max_h(px(260.0)).overflow_y_scroll().p(px(10.0)).rounded(px(theme::round(8.0))).bg(glass(p.field)).text_size(px(11.5)).font_family("Consolas").child(text.clone()))
                    .child(small(tr("The whole text is copied to the clipboard: paste it in the form if it is cut.", "Todo el texto se copia al portapapeles: pegalo en el formulario si queda cortado.").into()));
            }
        }
        // As Apple does: the main action, on the right.
        let mut buttons = div().flex().justify_end().gap(px(8.0)).pt(px(14.0));
        if !matches!(dialog, Dialog::Message(_) | Dialog::Phone(_) | Dialog::Hash(..)) {
            buttons = buttons.child(pill("cancel", tr("Cancel", "Cancelar"), p.field, p.text).cursor_pointer().on_click(cx.listener(
                |this, _, _, cx| {
                    this.app.resolve(false, None);
                    cx.notify();
                },
            )));
        }
        if !matches!(dialog, Dialog::Conflict(..)) {
            let accept = if matches!(dialog, Dialog::Report(_)) { tr("Copy and open GitHub", "Copiar y abrir GitHub") } else { tr("OK", "Aceptar") };
            buttons = buttons.child(pill("accept", accept, p.accent, p.on_accent).cursor_pointer().on_click(cx.listener(
                |this, _, _, cx| {
                    this.app.resolve(true, None);
                    cx.notify();
                },
            )));
        }
        let panel = div()
            .child(div().text_size(px(17.0)).font_weight(FontWeight::SEMIBOLD).child(heading))
            .child(body)
            .child(buttons);
        let width = if matches!(dialog, Dialog::Properties(..) | Dialog::Report(_)) { 520.0 } else { 420.0 };
        let (veil, panel) = popup("dialog-veil", width, opening, closing, p, panel);
        let veil = veil
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _, _, cx| {
                    this.app.resolve(false, None);
                    cx.notify();
                }),
            )
            .child(panel);
        Some(veil.into_any_element())
    }

    /// Big icon and editable name, what can be done with it, its data and its attributes.
    #[allow(clippy::too_many_arguments)]
    fn properties(&mut self, window: &mut Window, path: &Path, progress: &ops::Progress, name: &str, marks: u32, p: &Palette, cx: &mut Context<Self>) -> Div {
        let meta = fs::metadata(path).ok();
        let is_dir = meta.as_ref().is_some_and(|m| m.is_dir());
        let renamable = meta.is_some() && path.file_name().is_some();
        let thumb = (!is_dir && extras::has_thumbnail(path)).then(|| self.app.thumbs.get(path)).flatten();
        let picture = match thumb {
            Some(image) => gpui::img(image).size(px(52.0)).object_fit(gpui::ObjectFit::Contain).into_any_element(),
            None => theme::icon(Entry::icon_of(path, is_dir), 52.0, p.accent_text).into_any_element(),
        };
        let naming = match renamable {
            true => div().child(Input::new(&self.name).text_size(px(13.5))),
            false => div().font_weight(FontWeight::SEMIBOLD).child(name.to_owned()),
        };
        let head = div()
            .flex()
            .items_center()
            .gap(px(14.0))
            .child(picture)
            .child(div().flex().flex_col().flex_1().min_w_0().gap(px(4.0)).child(naming).child(div().text_size(px(12.0)).text_color(rgb(p.dim)).child(Entry::kind_of(path, is_dir))));

        let target = path.to_path_buf();
        let mut actions = div().flex().flex_wrap().gap(px(8.0)).child(self.small_button("prop-open", tr("Open", "Abrir"), Some(Lucide::FolderOpen), p).cursor_pointer().on_click(cx.listener({
            let target = target.clone();
            move |this, _, _, cx| {
                this.app.resolve(false, None);
                this.app.open(target.clone());
                cx.notify();
            }
        })));
        if meta.is_some() && !is_dir {
            actions = actions.child(self.small_button("prop-with", tr("Open with...", "Abrir con..."), Some(Lucide::AppWindow), p).cursor_pointer().on_click(cx.listener({
                let target = target.clone();
                move |this, _, _, cx| {
                    this.app.resolve(false, None);
                    this.app.open_with(&target);
                    cx.notify();
                }
            })));
        }
        actions = actions.child(self.small_button("prop-copy", tr("Copy path", "Copiar ruta"), Some(Lucide::Link), p).cursor_pointer().on_click(cx.listener({
            let target = target.clone();
            move |this, _, _, cx| {
                this.app.copy_text = Some(target.display().to_string());
                cx.notify();
            }
        })));
        if meta.is_some() && !is_dir {
            actions = actions.child(self.small_button("prop-hash", "SHA-256", Some(Lucide::ShieldCheck), p).cursor_pointer().on_click(cx.listener(move |this, _, _, cx| {
                this.app.resolve(false, None);
                this.app.verify_hash(target.clone());
                cx.notify();
            })));
        }

        let fact = |label: &'static str, value: String| {
            div().flex().flex_col().flex_1().min_w_0().child(div().text_size(px(11.5)).text_color(rgb(p.dim)).child(label)).child(div().child(value))
        };
        let pair = |left: Div, right: Div| div().flex().gap(px(12.0)).child(left).child(right);
        let size = progress.total_bytes.load(Relaxed);
        let mut facts = div().flex().flex_col().gap(px(10.0)).py(px(12.0)).border_t_1().border_b_1().border_color(rgb(p.line));
        facts = facts.child(fact(tr("Location", "Ubicación"), breakable(path.parent().unwrap_or(path).display().to_string())));
        facts = facts.child(pair(
            fact(tr("Size", "Tamaño"), format!("{} ({size} bytes)", format_size(size))),
            match is_dir {
                true => fact(tr("Contains", "Contiene"), counted(progress.total_files.load(Relaxed) as usize, ("{} file", "{} archivo"), ("{} files", "{} archivos"))),
                false => fact("", String::new()),
            },
        ));
        if let Some(meta) = &meta {
            facts = facts
                .child(pair(fact(tr("Created", "Creado"), format_date(meta.created().ok())), fact(tr("Modified", "Modificado"), format_date(meta.modified().ok()))))
                .child(pair(fact(tr("Accessed", "Último acceso"), format_date(meta.accessed().ok())), fact("", String::new())));
        }

        // On folders Windows gives "read only" another meaning: only hidden is offered.
        let mut attributes = div().flex().gap(px(24.0));
        for (id, label, bit) in [("prop-readonly", tr("Read only", "Solo lectura"), 1u32), ("prop-hidden", tr("Hidden", "Oculto"), 2u32)] {
            if meta.is_none() || (is_dir && bit == 1) {
                continue;
            }
            let toggle = self.toggle(window, id, marks & bit != 0, label, p, cx, move |this, _, cx| {
                if let Some(Dialog::Properties(_, _, _, marks)) = &mut this.app.dialog {
                    *marks ^= bit;
                }
                cx.notify();
            });
            attributes = attributes.child(div().flex().items_center().gap(px(8.0)).child(toggle).child(label));
        }
        div().flex().flex_col().gap(px(12.0)).child(head).child(actions).child(facts).child(attributes)
    }

    fn quick_view(&mut self, window: &mut Window, p: &Palette, cx: &mut Context<Self>) -> Option<AnyElement> {
        let closing = self.app.quick.as_ref()?.closing.map(|since| self.progress(since));
        if closing.is_some_and(|t| t >= 1.0) {
            self.app.drop_quick();
            return None;
        }
        // When moving with the arrows, the view follows the selection.
        if let [one] = &self.targets.clone()[..]
            && closing.is_none()
            && self.app.quick.as_ref().is_some_and(|q| &q.path != one)
        {
            self.app.show_quick();
        }
        let viewport = window.viewport_size();
        let (vw, vh) = (f32::from(viewport.width), f32::from(viewport.height));
        let (aw, ah) = ((vw * 0.75).round(), (vh * 0.75).round());
        let content = ah - 40.0;
        let scale = window.scale_factor();
        let opening = self.progress(self.app.quick.as_ref()?.opened);
        if closing.is_some() || opening < 1.0 {
            window.request_animation_frame();
        }

        let quick = self.app.quick.as_mut()?;
        let path = quick.path.clone();
        let web = path.extension().is_some_and(|e| {
            e.eq_ignore_ascii_case("html") || e.eq_ignore_ascii_case("htm")
        }) && path.is_file();
        let mut head = div()
            .flex()
            .flex_none()
            .items_center()
            .gap(px(12.0))
            .h(px(30.0))
            .mb(px(8.0))
            .child(div().min_w_0().truncate().text_size(px(15.0)).font_weight(FontWeight::SEMIBOLD).child(title(&path)));
        if web {
            let target = path.clone();
            head = head.child(pill("browser", tr("Open in browser", "Abrir en el navegador"), p.field, p.text).flex_none().cursor_pointer().on_click(
                move |_, _, _| {
                    // If it fails, the preview stays open.
                    let _ = opener::open(&target);
                },
            ));
        }
        let fit = |image: &Arc<RenderImage>, max_w: f32, max_h: f32| {
            let full = image.size(0);
            let (w, h) = (u32::from(full.width) as f32, u32::from(full.height) as f32);
            let k = (max_w / w).min(max_h / h).min(1.0);
            img(image.clone()).w(px(w * k)).h(px(h * k))
        };
        let body = div().flex().flex_col().items_center().justify_center().w(px(aw)).h(px(content));
        let message = |text: &'static str| div().text_color(rgb(p.dim)).child(text).into_any_element();
        // What leaves the page window is released later, once `quick` is no longer borrowed.
        let mut evicted: Vec<Arc<RenderImage>> = Vec::new();
        let mut page_label: Option<String> = None;
        let inner: AnyElement = match &mut quick.shown {
            Shown::Loading => message(tr("Loading…", "Cargando…")),
            Shown::Nothing(why) => message(why),
            Shown::Frames(image) => fit(image, aw, content).id("animation").into_any_element(),
            Shown::Pages(pages) => match pages.as_slice() {
                [one] => fit(one, aw, content).rounded(px(theme::round(8.0))).into_any_element(),
                many => {
                    let mut list = div()
                        .id(SharedString::from(path.display().to_string()))
                        .flex()
                        .flex_col()
                        .items_center()
                        .gap(px(10.0))
                        .size_full()
                        .overflow_y_scroll();
                    for page in many {
                        list = list.child(fit(page, aw, f32::MAX).flex_none());
                    }
                    list.into_any_element()
                }
            },
            Shown::Document(view) => {
                const GAP: f32 = 10.0;
                let n = view.pages.len();
                // On-screen measures of each page (with only one, it fits the whole view).
                let shown: Vec<(f32, f32)> = view
                    .doc
                    .sizes
                    .iter()
                    .map(|&(w, h)| {
                        let k = if n == 1 { (aw / w).min(content / h) } else { aw / w };
                        let k = k.min(1.0);
                        (w * k, h * k)
                    })
                    .collect();
                let (mut tops, mut y) = (Vec::with_capacity(n), 0.0f32);
                for &(_, h) in &shown {
                    tops.push(y);
                    y += h + GAP;
                }
                let heights: Vec<f32> = shown.iter().map(|s| s.1).collect();
                let scrolled = -f32::from(view.scroll.offset().y);
                let (first, last) = extras::visible_pages(&tops, &heights, scrolled, content);
                // The visible ones are kept, the next 2 and the previous 2; the rest release their image.
                let (lo, hi, order) = extras::load_plan(first, last, n);
                view.keep = (lo, hi);
                for (i, slot) in view.pages.iter_mut().enumerate() {
                    if (i < lo || i > hi) && let Some(image) = slot.take() {
                        evicted.push(image);
                    }
                }
                let needed: Vec<usize> = order.into_iter().filter(|&i| view.pages[i].is_none()).collect();
                if needed != view.requested {
                    view.doc.want(needed.clone());
                    view.requested = needed;
                }
                page_label = Some(trf!("Page {} of {n}", "Página {} de {n}", first + 1));
                // Only the pages of the window are mounted; the rest is a gap with its exact height.
                let mut list = div()
                    .id(SharedString::from(path.display().to_string()))
                    .flex()
                    .flex_col()
                    .items_center()
                    .size_full()
                    .overflow_y_scroll()
                    .track_scroll(&view.scroll)
                    .child(div().flex_none().h(px(tops[lo])));
                for i in lo..=hi {
                    let (w, h) = shown[i];
                    list = list.child(match &view.pages[i] {
                        Some(image) => img(image.clone()).w(px(w)).h(px(h)).flex_none().mb(px(GAP)).into_any_element(),
                        // Until it arrives, a frame of the exact size: nothing moves when it loads.
                        None => div()
                            .flex()
                            .flex_none()
                            .items_center()
                            .justify_center()
                            .w(px(w))
                            .h(px(h))
                            .mb(px(GAP))
                            .rounded(px(theme::round(4.0)))
                            .bg(glass(p.field))
                            .text_color(rgb(p.dim))
                            .child(trf!("Page {}", "Página {}", i + 1))
                            .into_any_element(),
                    });
                }
                let below = (y - tops[hi] - heights[hi] - GAP).max(0.0);
                list.child(div().flex_none().h(px(below))).into_any_element()
            }
            Shown::Sheet(view) => {
                let names = view.names.clone().unwrap_or_default();
                if view.names.is_none() {
                    message(tr("Loading…", "Cargando…"))
                } else if names.is_empty() {
                    message(tr("Could not read the spreadsheet", "No se pudo leer la hoja de cálculo"))
                } else {
                    let current = view.current.min(names.len() - 1);
                    if !view.sheets.contains_key(&current) && view.requested != Some(current) {
                        view.book.want(current);
                        view.requested = Some(current);
                    }
                    let mut tabs = div().flex().flex_none().gap(px(6.0)).pb(px(8.0)).overflow_hidden();
                    for (i, name) in names.iter().enumerate() {
                        let on = i == current;
                        tabs = tabs.child(
                            div()
                                .id(("sheet", i))
                                .px(px(10.0))
                                .h(px(26.0))
                                .flex()
                                .items_center()
                                .rounded(px(theme::round(6.0)))
                                .text_size(px(12.5))
                                .cursor_pointer()
                                .when(on, |d| d.bg(glass(p.selected)))
                                .when(!on, |d| d.text_color(rgb(p.dim)).hover(|s| s.bg(rgb(p.hover))))
                                .child(name.clone())
                                .cursor_pointer()
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    if let Some(Shown::Sheet(v)) = this.app.quick.as_mut().map(|q| &mut q.shown) {
                                        v.current = i;
                                        v.scroll = gpui::UniformListScrollHandle::new();
                                    }
                                    cx.notify();
                                })),
                        );
                    }
                    let grid: AnyElement = match view.sheets.get(&current).cloned() {
                        None => div().text_color(rgb(p.dim)).child(tr("Loading…", "Cargando…")).into_any_element(),
                        Some(sheet) => {
                            let total: f32 = 48.0 + sheet.widths.iter().sum::<f32>();
                            let (line, dim, field) = (p.line, p.dim, p.field);
                            let scroll = view.scroll.clone();
                            let rows = sheet.rows.len();
                            let list = uniform_list(
                                SharedString::from(format!("sheet{current}")),
                                rows,
                                move |range: std::ops::Range<usize>, _, _| {
                                    range
                                        .filter(|&r| r < sheet.rows.len())
                                        .map(|r| {
                                            let mut row = div()
                                                .flex()
                                                .h(px(24.0))
                                                .w(px(total))
                                                .border_b_1()
                                                .border_color(rgb(line))
                                                .child(
                                                    div()
                                                        .flex_none()
                                                        .w(px(48.0))
                                                        .px(px(6.0))
                                                        .bg(rgb(field))
                                                        .text_color(rgb(dim))
                                                        .text_size(px(11.5))
                                                        .flex()
                                                        .items_center()
                                                        .justify_end()
                                                        .child((r + 1).to_string()),
                                                );
                                            for (c, w) in sheet.widths.iter().enumerate() {
                                                row = row.child(
                                                    div()
                                                        .flex_none()
                                                        .w(px(*w))
                                                        .px(px(8.0))
                                                        .flex()
                                                        .items_center()
                                                        .overflow_hidden()
                                                        .whitespace_nowrap()
                                                        .child(SharedString::from(sheet.rows[r].get(c).cloned().unwrap_or_default())),
                                                );
                                            }
                                            row
                                        })
                                        .collect()
                                },
                            )
                            .with_horizontal_sizing_behavior(gpui::ListHorizontalSizingBehavior::Unconstrained)
                            .with_width_from_item((rows > 0).then_some(0))
                            .track_scroll(&scroll)
                            .size_full();
                            div()
                                .relative()
                                .size_full()
                                .text_size(px(12.5))
                                .child(list)
                                .child(div().absolute().inset_0().child(Scrollbar::vertical(&scroll)))
                                .into_any_element()
                        }
                    };
                    div().flex().flex_col().size_full().child(tabs).child(div().flex_1().min_h_0().child(grid)).into_any_element()
                }
            }
            Shown::Text(view) => {
                let count = view.lines.len();
                // Nearing the end of what is loaded, the next chunk is requested.
                if !view.done && !view.requested && view.text.len() < TEXT_CAP
                    && ((-f32::from(view.scroll.0.borrow().base_handle.offset().y) / 18.0) as usize) + 300 >= count
                    && let Some(loader) = &view.loader
                {
                    loader.more();
                    view.requested = true;
                }
                if view.text.len() >= TEXT_CAP {
                    view.done = true;
                }
                let longest = view.longest;
                let scroll = view.scroll.clone();
                let more = !view.done;
                let list = uniform_list(
                    SharedString::from(path.display().to_string()),
                    count,
                    cx.processor(|this, range: std::ops::Range<usize>, _, _| {
                        let Some(Shown::Text(view)) = this.app.quick.as_ref().map(|q| &q.shown) else {
                            return Vec::new();
                        };
                        range
                            .filter(|&i| i < view.lines.len())
                            .map(|i| {
                                div()
                                    .h(px(18.0))
                                    .px(px(4.0))
                                    .whitespace_nowrap()
                                    .child(SharedString::from(view.line(i).replace('\t', "    ")))
                            })
                            .collect()
                    }),
                )
                .with_horizontal_sizing_behavior(gpui::ListHorizontalSizingBehavior::Unconstrained)
                .with_width_from_item((count > 0).then_some(longest))
                .track_scroll(&scroll)
                .size_full();
                let _ = more;
                div()
                    .size_full()
                    .font_family("Consolas")
                    .text_size(px(12.5))
                    .child(list)
                    .child(div().absolute().inset_0().child(Scrollbar::vertical(&scroll)))
                    .into_any_element()
            }
            Shown::Media(film) => {
                let video_h = content - 52.0;
                match film {
                    Some(film) if !film.player.unplayable() => {
                        if let Some(new) = film.player.picture(((aw * scale) as u32, (video_h * scale) as u32)) {
                            evicted.extend(film.picture.replace(new));
                        }
                        if closing.is_none() && (film.player.playing() || film.player.waiting) {
                            window.request_animation_frame();
                        }
                        media(film, aw, video_h, p, window, cx)
                    }
                    _ => message(tr("No preview for this format", "No hay vista previa para este formato")),
                }
            }
        };
        self.app.garbage.extend(evicted);
        if let Some(label) = page_label {
            head = head.child(div().flex_none().text_size(px(12.5)).text_color(rgb(p.dim)).child(label));
        }
        let panel = div().child(head).child(body.child(inner));
        let (veil, panel) = popup("view-veil", aw + 38.0, opening, closing, p, panel);
        let veil = veil
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _, _, cx| {
                    this.app.close_quick();
                    cx.notify();
                }),
            )
            .child(panel);
        Some(veil.into_any_element())
    }

}

/// Video and player bar. Clicking the video also pauses.
fn media(film: &Film, width: f32, video_h: f32, p: &Palette, window: &mut Window, cx: &mut Context<Explorer>) -> AnyElement {
    fn control(this: &mut Explorer, control: Control, cx: &mut Context<Explorer>) {
        let Some(Shown::Media(Some(film))) = this.app.quick.as_mut().map(|q| &mut q.shown) else {
            return;
        };
        match control {
            Control::Play => film.player.toggle(),
            Control::Mute => film.player.mute(),
            Control::Seek(share) => film.player.grab(share),
            Control::LetGo => film.player.release(),
            Control::Volume(volume) => film.player.set_volume(volume),
        }
        cx.notify();
    }
    let video = div()
        .id("video")
        .flex()
        .items_center()
        .justify_center()
        .w(px(width))
        .h(px(video_h))
        // The video background is black in both themes.
        .bg(gpui::black())
        .text_color(rgb(theme::palette(true).dim))
        .cursor_pointer()
        .map(|video| match &film.picture {
            Some(picture) => video.child(img(picture.clone()).size_full().object_fit(ObjectFit::Contain)),
            None if film.player.duration() == 0.0 => video.child(tr("Loading…", "Cargando…")),
            // Only sound: nothing to look at.
            None if !film.player.has_picture() => video.child(lucide(Lucide::Music, 48.0)),
            None => video,
        })
        .on_click(cx.listener(|this, _, _, cx| control(this, Control::Play, cx)));
    let bar = player::bar(film.player.shown(), width, p, window, cx, control);
    div().flex().flex_col().child(video).child(div().flex().items_center().pt(px(12.0)).h(px(52.0)).child(bar)).into_any_element()
}

impl Render for Explorer {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if let Some(id) = self.app.shell_invoke.take() {
            // Each command belongs to the menu of its range: that of a file or the background "New".
            let owner = if id >= shellmenu::NEW_FIRST {
                self.app.shell_new_for = None;
                self.app.shell_new.take()
            } else {
                self.app.shell.take()
            };
            if let Some(menu) = owner {
                let hwnd = match HasWindowHandle::window_handle(window).map(|h| h.as_raw()) {
                    Ok(RawWindowHandle::Win32(handle)) => handle.hwnd.get(),
                    _ => 0,
                };
                // What Windows' "New ▸" creates arrives with the default name: renaming opens on it,
                // with the text selected, to type another or press Enter.
                let creates = id >= shellmenu::NEW_FIRST;
                let dir = self.app.dir();
                // In a task (outside the repaint): the command may open dialogs and take long.
                cx.spawn(async move |this, cx| {
                    let list = |dir: &Path| -> HashSet<PathBuf> { fs::read_dir(dir).map(|d| d.flatten().map(|e| e.path()).collect()).unwrap_or_default() };
                    let before = if creates { list(&dir) } else { HashSet::new() };
                    menu.invoke(id, hwnd);
                    if !creates {
                        return;
                    }
                    // Windows finishes creating the file just after returning; wait a moment to see it.
                    for _ in 0..20 {
                        let added: Vec<PathBuf> = list(&dir).difference(&before).cloned().collect();
                        if let [new] = added.as_slice() {
                            let new = new.clone();
                            let _ = this.update(cx, |this, cx| {
                                this.app.rename_new(new);
                                cx.notify();
                            });
                            return;
                        }
                        cx.background_executor().timer(Duration::from_millis(50)).await;
                    }
                })
                .detach();
            }
        }
        if self.dragging.is_some() {
            if !cx.has_active_drag() {
                self.dragging = None;
            } else {
                window.request_animation_frame();
                let hwnd = match HasWindowHandle::window_handle(window).map(|h| h.as_raw()) {
                    Ok(RawWindowHandle::Win32(handle)) => handle.hwnd.get(),
                    _ => 0,
                };
                // Leaving the window the drag becomes the Windows one and drops into other programs.
                if hwnd != 0 && extras::cursor_outside(hwnd) {
                    if let Some(files) = self.dragging.take() {
                        cx.stop_active_drag(window);
                        // In a task (outside the repaint) because the Windows drag is modal.
                        cx.spawn(async move |_, _| extras::drag_out(&files)).detach();
                    }
                }
            }
        }
        if std::mem::take(&mut self.tab_waiting) {
            cx.on_next_frame(window, |this, _, cx| {
                if let Some((_, since)) = &mut this.tab_leaving {
                    *since = Instant::now();
                }
                cx.notify();
            });
        }
        if self.tab_leaving.is_some_and(|(_, since)| self.progress(since) >= 1.0) {
            self.finish_tab();
        }
        let tabs_moving = [self.tab_leaving.map(|t| t.1), self.tab_born.map(|t| t.1), self.tab_moved.map(|t| t.2)];
        if tabs_moving.into_iter().flatten().any(|since| self.progress(since) < 1.0) {
            window.request_animation_frame();
        }
        if let Some((_, since)) = &self.app.leaving {
            if self.animation == 0.0 || since.elapsed().as_secs_f32() >= SLIDE + COLLAPSE {
                self.app.finish_delete();
            } else {
                window.request_animation_frame();
            }
        }
        if let Some((t, _)) = &self.app.reordered {
            if self.animation == 0.0 || t.elapsed().as_secs_f32() >= REORDER {
                self.app.reordered = None;
            } else {
                window.request_animation_frame();
            }
        }
        if self.animation > 0.0 && self.app.spin.is_some_and(|t| t.elapsed().as_secs_f32() < 0.6) {
            window.request_animation_frame();
        }
        if let Some(text) = self.app.copy_text.take() {
            cx.write_to_clipboard(ClipboardItem::new_string(text));
        }
        let updated = matches!(*self.app.update.lock().unwrap(), update::State::Done);
        if updated {
            *self.app.update.lock().unwrap() = update::State::Idle;
            // It ends with this window even if it stays running otherwise: the new version takes its place.
            system::leave();
            let reopen = std::env::current_exe().and_then(|exe| std::process::Command::new(exe).arg(format!("--after={}", std::process::id())).spawn());
            self.app.quit = reopen.is_ok();
        }
        if std::mem::take(&mut self.app.quit) && self.may_close(window) {
            window.remove_window();
        }

        // Text inputs.
        if let Some(since) = self.closing {
            if since.elapsed().as_secs_f32() >= self.animation * 1.4 {
                self.finish_close();
            } else {
                window.request_animation_frame();
            }
        }
        if self.app.deep.as_ref().is_some_and(|s| !s.finished()) {
            window.request_animation_frame();
        }
        if std::mem::take(&mut self.app.focus_search) {
            self.search.update(cx, |s, cx| s.focus(window, cx));
        }
        if std::mem::take(&mut self.app.clear_search) {
            self.search.update(cx, |s, cx| s.set_value("", window, cx));
        }
        if std::mem::take(&mut self.app.address_stale) {
            let dir = self.app.dir().display().to_string();
            self.address.update(cx, |s, cx| s.set_value(dir, window, cx));
        }
        if std::mem::take(&mut self.app.focus_address) {
            self.address.update(cx, |s, cx| s.focus(window, cx));
            window.dispatch_action(Box::new(SelectAll), cx);
        }
        if self.app.dialog.is_some() && self.app.dialog_opened.is_none() {
            self.app.dialog_opened = Some(Instant::now());
            self.shown = [false; 2];
            for input in [&self.secret, &self.repeat] {
                input.update(cx, |s, cx| s.set_masked(true, window, cx));
            }
            match &self.app.dialog {
                Some(Dialog::Rename(_, text) | Dialog::NewFolder(text) | Dialog::BulkRename(_, text) | Dialog::Hash(_, _, text)) => {
                    let text = text.clone();
                    self.name.update(cx, |s, cx| {
                        s.set_value(text, window, cx);
                        s.focus(window, cx);
                    });
                    window.dispatch_action(Box::new(SelectAll), cx);
                    self.dialog_focused = true;
                }
                Some(Dialog::NewVault(text, password, repeat, _)) => {
                    let (text, password, repeat) = (text.clone(), password.clone(), repeat.clone());
                    self.secret.update(cx, |s, cx| s.set_value(password, window, cx));
                    self.repeat.update(cx, |s, cx| s.set_value(repeat, window, cx));
                    self.name.update(cx, |s, cx| {
                        s.set_value(text, window, cx);
                        s.focus(window, cx);
                    });
                    self.dialog_focused = true;
                }
                Some(Dialog::Unlock(..)) => {
                    self.secret.update(cx, |s, cx| {
                        s.set_value("", window, cx);
                        s.focus(window, cx);
                    });
                    self.dialog_focused = true;
                }
                // Filled but not focused: typing by accident must not rename.
                Some(Dialog::Properties(_, _, text, _)) => {
                    let text = text.clone();
                    self.name.update(cx, |s, cx| s.set_value(text, window, cx));
                    window.focus(&self.focus, cx);
                    self.dialog_focused = true;
                }
                _ => window.focus(&self.focus, cx),
            }
        } else if self.app.dialog.is_none() && std::mem::take(&mut self.dialog_focused) {
            // The password does not stay in the fields.
            self.secret.update(cx, |s, cx| s.set_value("", window, cx));
            self.repeat.update(cx, |s, cx| s.set_value("", window, cx));
            window.focus(&self.focus, cx);
        }

        // While copying or counting, the screen is refreshed five times a second.
        let counting = self.app.job.is_some() || matches!(self.app.dialog, Some(Dialog::Properties(..)));
        if counting && !self.ticking {
            self.ticking = true;
            cx.spawn(async move |this, cx| {
                cx.background_executor().timer(Duration::from_millis(200)).await;
                let _ = this.update(cx, |this, cx| {
                    this.ticking = false;
                    cx.notify();
                });
            })
            .detach();
        }

        self.refresh_rows();
        let selected = self.targets.len();
        let p = theme::palette(self.dark);
        let width = f32::from(window.viewport_size().width);
        // Collapsing, the preview panel and the tray glide to where they go.
        let seconds = self.animation * 1.1;
        let panel_goal = self.app.config.layout.preview && !is_virtual(&self.app.dir()) && !self.editing_layout;
        let (collapse_goal, tray_goal) = (self.app.config.layout.collapsed && !self.editing_layout, self.app.tray_open && !self.editing_layout);
        let moving = [self.sidebar_glide.step(collapse_goal, seconds), self.preview_glide.step(panel_goal, seconds), self.tray_glide.step(tray_goal, seconds)];
        if moving.contains(&true) {
            window.request_animation_frame();
        }
        for (glide, folded) in self.section_glides.iter_mut().zip(self.app.folded) {
            if glide.step(!folded, seconds) {
                window.request_animation_frame();
            }
        }
        let title_bar = self.title_bar(width, window, &p, cx);
        let sidebar = if self.editing_layout { self.sidebar_editor(&p, cx) } else { self.sidebar(&p, cx) };
        // Dragging its edge changes the width; the edge is the side that faces the files.
        let sidebar_right = self.app.config.layout.sidebar_right;
        let edge = div()
            .id("sidebar-edge")
            .absolute()
            .top_0()
            .bottom_0()
            .w(px(6.0))
            .map(|d| if sidebar_right { d.left(px(-3.0)) } else { d.right(px(-3.0)) })
            .cursor_col_resize()
            .hover(|s| s.bg(rgb(p.line)))
            .on_drag(SidebarEdge, |_, _, _, cx| cx.new(|_| Empty));
        let side = div().relative().flex_none().h_full().child(sidebar).when(!self.rail(), |d| d.child(edge));
        let side_width = |this: &Self, e: &DragMoveEvent<SidebarEdge>| {
            let x = f32::from(e.event.position.x);
            let wide = if this.app.config.layout.sidebar_right { f32::from(e.bounds.right()) - x - MARGIN } else { x - f32::from(e.bounds.left()) };
            wide.clamp(160.0, 360.0)
        };
        let body = div()
            .flex()
            .flex_1()
            .min_h_0()
            .pb(px(MARGIN))
            .map(|d| if sidebar_right { d.pl(px(MARGIN)) } else { d.pr(px(MARGIN)) })
            .on_drag_move(cx.listener(move |this, e: &DragMoveEvent<SidebarEdge>, _, cx| {
                this.app.config.layout.sidebar_width = side_width(this, e);
                cx.notify();
            }))
            .on_drop(cx.listener(move |this, _: &SidebarEdge, window, cx| {
                // Saved once, when it is let go.
                let wide = this.app.config.layout.sidebar_width;
                this.edit_config(window, cx, move |c| c.layout.sidebar_width = wide);
            }));
        let split = self.app.other.is_some();
        // Width split. When a pane closes, its own shrinks to 0 and the divider disappears.
        // The panel leaves a margin on the right and has its own border.
        let avail = width - self.sidebar_width() - MARGIN - 2.0;
        let tab_row = self.tab_row(avail, &p, cx);
        let toolbar = self.toolbar(avail, window, &p, cx);
        let filters = if self.editing_layout { None } else { self.filter_bar(&p, window, cx) };
        let mine = self.app.active;
        let mine_left = (mine == 0) != self.flipped;
        let shrink = self.closing.map_or(0.0, |t| {
            let x = (t.elapsed().as_secs_f32() / (self.animation * 1.4).max(0.001)).min(1.0);
            1.0 - (1.0 - x).powi(3)
        });
        let divider_w = if split { DIVIDER * (1.0 - shrink) } else { 0.0 };
        // Where the files are shown, and the panel with the preview beside them.
        let panel = self.preview_glide.value > 0.0;
        let panel_width = self.app.config.layout.preview_width;
        let view_w = avail - panel_width * self.preview_glide.eased();
        let panes_w = (view_w - divider_w).max(200.0);
        let (left_w, right_w) = (panes_w * self.split_ratio, panes_w * (1.0 - self.split_ratio));
        let their_w = (if mine_left { right_w } else { left_w }) * (1.0 - shrink);
        let mine_w = if split { panes_w - their_w } else { view_w };
        let list = self.file_list((mine_w - 24.0).max(0.0), window, &p, cx);
        let content = if split {
            // The inactive pane is built with its state as current and everything is left as it was.
            let my_title = self.app.dir().display().to_string();
            self.swap_panes();
            let their_list = self.file_list((their_w - 24.0).max(0.0), window, &p, cx);
            let their_title = self.app.dir().display().to_string();
            self.swap_panes();
            let (mine_frame, their_frame) = (self.pane_frame(mine, mine_w, my_title, list, true, &p, cx), self.pane_frame(mine ^ 1, their_w, their_title, their_list, false, &p, cx));
            let (left, right) = if mine_left { (mine_frame, their_frame) } else { (their_frame, mine_frame) };
            let divider = div()
                .id("divider")
                .flex()
                .flex_none()
                .justify_center()
                .w(px(divider_w))
                .h_full()
                .overflow_hidden()
                .cursor_col_resize()
                .hover(|s| s.bg(rgb(p.hover)))
                .child(div().w(px(1.0)).h_full().bg(rgb(p.line)))
                .on_drag(DragSplit, |_, _, _, cx| cx.new(|_| Empty));
            div()
                .id("panes")
                .flex()
                .flex_1()
                .min_w_0()
                .min_h_0()
                // Dragging the divider splits the width: the left one gets the part to its left.
                .on_drag_move(cx.listener(|this, e: &DragMoveEvent<DragSplit>, _, cx| {
                    let total = (f32::from(e.bounds.size.width) - DIVIDER).max(1.0);
                    let x = f32::from(e.event.position.x - e.bounds.left()) - DIVIDER / 2.0;
                    this.split_ratio = (x / total).clamp(0.2, 0.8);
                    cx.notify();
                }))
                .child(left)
                .child(divider)
                .child(right)
                .into_any_element()
        } else {
            list.into_any_element()
        };
        let content = match panel {
            true => {
                // Its left edge is dragged to change the width, saved when let go.
                let edge = div().id("preview-edge").absolute().top_0().bottom_0().left_0().w(px(6.0)).cursor_col_resize().hover(|s| s.bg(rgb(p.line))).on_drag(PreviewEdge, |_, _, _, cx| cx.new(|_| Empty));
                let wide = |e: &DragMoveEvent<PreviewEdge>| (f32::from(e.bounds.right()) - f32::from(e.event.position.x)).clamp(220.0, 600.0);
                div()
                    .flex()
                    .flex_1()
                    .min_h_0()
                    .on_drag_move(cx.listener(move |this, e: &DragMoveEvent<PreviewEdge>, _, cx| {
                        this.app.config.layout.preview_width = wide(e);
                        cx.notify();
                    }))
                    .on_drop(cx.listener(|this, _: &PreviewEdge, window, cx| {
                        let wide = this.app.config.layout.preview_width;
                        this.edit_config(window, cx, move |c| c.layout.preview_width = wide);
                    }))
                    .child(div().flex().flex_1().min_w_0().child(content))
                    .child(div().relative().flex_none().w(px(panel_width * self.preview_glide.eased())).h_full().overflow_hidden().child(self.preview_panel(&p, cx)).child(edge))
                    .into_any_element()
            }
            false => content,
        };
        // Editing, the middle is the editor and the bottom row is always there to be edited.
        let (content, tray, status) = if self.editing_layout {
            (self.layout_stage(window, &p, cx).into_any_element(), None, Some(self.bottom_editor(&p, cx)))
        } else {
            (
                content,
                self.tray_strip(&p, cx).map(|strip| {
                    // Its top edge is dragged to change the height, saved when let go.
                    let edge = div().id("tray-edge").absolute().top_0().left_0().right_0().h(px(6.0)).cursor_row_resize().hover(|s| s.bg(rgb(p.line))).on_drag(TrayEdge, |_, _, _, cx| cx.new(|_| Empty));
                    div()
                        .relative()
                        .flex_none()
                        .h(px(self.app.config.layout.tray_height * self.tray_glide.eased()))
                        .overflow_hidden()
                        .on_drag_move(cx.listener(|this, e: &DragMoveEvent<TrayEdge>, _, cx| {
                            this.app.config.layout.tray_height = (f32::from(e.bounds.bottom()) - f32::from(e.event.position.y)).clamp(96.0, 360.0);
                            cx.notify();
                        }))
                        .on_drop(cx.listener(|this, _: &TrayEdge, window, cx| {
                            let tall = this.app.config.layout.tray_height;
                            this.edit_config(window, cx, move |c| c.layout.tray_height = tall);
                        }))
                        .child(strip)
                        .child(edge)
                }),
                self.app.config.layout.status_bar.then(|| self.status_bar(selected, window, &p, cx)),
            )
        };
        let card = self.job_card(&p, cx);
        let quick = self.quick_view(window, &p, cx);
        let dialog = self.dialog_view(window, &p, cx);
        self.sync_finder(window, cx);
        let finder = self.finder_view(window, &p, cx);
        let network = self.network_view(window, &p, cx);
        for image in self.app.garbage.drain(..) {
            // Frees the texture; if it was not uploaded, there is nothing to do.
            let _ = window.drop_image(image);
        }

        let root = div()
            .id("explorer")
            .track_focus(&self.focus)
            .relative()
            .flex()
            .flex_col()
            .size_full()
            .font_family(theme::font())
            .text_size(px(13.5))
            .text_color(rgb(p.text))
            .bg(bar_color(p.chrome))
            // Without a Windows frame the window blends into the background.
            .when(cfg!(windows) && !window.is_maximized(), |d| d.border_1().border_color(rgb(p.line)))
            .capture_any_mouse_down(cx.listener(|this, _, _, cx| {
                if this.sidebar_menu.take().is_some() | this.card_menu.take().is_some() {
                    cx.notify();
                }
            }))
            .on_key_down(cx.listener(Self::key))
            // Escape in a text field.
            .capture_action(cx.listener(|this, _: &Escape, window, cx| {
                if !this.suggestions(window, cx).1.is_empty() {
                    this.suggest_hidden = true;
                    cx.stop_propagation();
                } else if this.net.as_ref().is_some_and(|n| n.closing.is_none()) {
                    this.close_network();
                } else if this.finder.as_ref().is_some_and(|f| f.closing.is_none()) {
                    this.close_finder();
                } else if this.editing_layout {
                    this.editing_layout = false;
                } else if this.app.dialog.is_some() {
                    this.app.resolve(false, None);
                } else {
                    this.app.editing_address = false;
                    this.app.address_stale = true;
                    window.focus(&this.focus, cx);
                }
                cx.notify();
            }))
            // Files dropped from another program: copied to the current folder.
            .on_drop(cx.listener(|this, files: &ExternalPaths, _, cx| {
                if this.app.dialog.is_none() {
                    let dir = this.app.dir();
                    this.drop_files(files.0.to_vec(), dir, true, cx);
                }
            }))
            .child(title_bar)
            .child(body.child(side).child(
                div().flex().flex_col().flex_1().min_w_0().child(tab_row).child(
                div()
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_h_0()
                    .overflow_hidden()
                    .rounded(px(theme::round(12.0)))
                    .border_1()
                    .border_color(rgb(p.line))
                    .bg(content_color(p.surface))
                    .child(toolbar)
                    .children(filters)
                    .child(content)
                    .children(tray)
                    .children(status),
                ),
            ).when(sidebar_right, |d| d.flex_row_reverse()))
            .children(card)
            .children(quick)
            .children(finder)
            .children(network)
            .children(dialog);
        root
    }
}
