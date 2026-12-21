//! Colors, font and icons. Everything ships inside the program: nothing depends on system fonts.

use std::{borrow::Cow, path::PathBuf, sync::{Mutex, RwLock}};

use crate::i18n::tr;

use gpui::{
    AnyElement, App, FontWeight, IntoElement, PathBuilder, Rgba, HighlightStyle, StyledText, Window, canvas, div, point,
    prelude::*, px, rgb, rgba,
};
use gpui_component::{Theme, ThemeMode};

/// Lucide icons (ISC license).
pub use lucide_icons::Icon as Lucide;

// DESIGN SYSTEM
//
// Every interface color comes from `Palette`; no loose colors are written in a program's interface.
// Each token has a use and a minimum contrast that `minimum_contrasts` (at the end of this
// file) checks in the light and dark themes. Minimums (WCAG 2.1): text 4.5:1,
// graphics and icons 3:1; for states (hover, selection) a visible difference from the
// base they are used on is required.
//
//   Surfaces      surface  content and bars        chrome  sidebar, tabs, menus
//                 field    inputs, cards           track   sunken background of a bar
//   States        hover    pointer over (on surface or chrome, ≥1.25:1)
//                 selected chosen item, or pointer over a field (≥1.6:1 on chrome)
//   Text          text     main                    dim     secondary (≥4.5:1 on every base)
//   Accent        accent   fill with `on_accent` text on it, and progress bars
//                 accent_text  accent as text, icon or line on a surface
//   Danger        danger   error text and bars, danger_fill the window close button
//   Git           git_*    the status mark of each row (small text: ≥4.5:1 on surface and hover)
//   Others        line     borders and separators (decorative, no minimum)
//
// The rest of the system (sizes, type, components, motion) is in DESIGN.md.
// To add a color: put it here, with its rule in the test; never a `0x…` in the interface.

/// Windows draws "restore" with the front square at the bottom left: Lucide's copy, mirrored.
pub const RESTORE: &[u8] = br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="black" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><rect width="14" height="14" x="2" y="8" rx="2"/><path d="M8 4a2 2 0 0 1 2-2h10a2 2 0 0 1 2 2v10a2 2 0 0 1-2 2"/></svg>"#;

pub struct Palette {
    pub chrome: u32,
    pub surface: u32,
    pub field: u32,
    pub track: u32,
    pub hover: u32,
    pub selected: u32,
    pub line: u32,
    pub text: u32,
    pub dim: u32,
    pub accent: u32,
    pub accent_text: u32,
    pub on_accent: u32,
    pub danger: u32,
    pub danger_fill: u32,
    pub git_staged: u32,
    pub git_new: u32,
    pub git_modified: u32,
    pub git_conflict: u32,
}

/// What the user changed in `theme.toml`.
struct Look {
    dark: Vec<(String, u32)>,
    light: Vec<(String, u32)>,
    font: Option<String>,
    roundness: f32,
    row_height: f32,
    acrylic: bool,
    /// How deep the dark theme is: 0 standard, 1 deep (the default), 2 black.
    depth: u8,
}

impl Look {
    const PLAIN: Look = Look { dark: Vec::new(), light: Vec::new(), font: None, roundness: 1.0, row_height: 34.0, acrylic: false, depth: 1 };
}

static LOOK: RwLock<Look> = RwLock::new(Look::PLAIN);

/// The colors of a theme, with the user's own over them.
pub fn palette(dark: bool) -> Palette {
    let depth = if dark { depth() } else { 0 };
    let mut palette = depth_palette(depth, dark);
    if let Ok(look) = LOOK.read() {
        for (name, color) in if dark { &look.dark } else { &look.light } {
            if let Some(token) = token(&mut palette, name) {
                *token = *color;
            }
        }
    }
    palette
}

/// The levels of the dark theme, by name.
pub const DEPTHS: [&str; 3] = ["standard", "deep", "black"];

/// The depth in use (an index of `DEPTHS`).
pub fn depth() -> u8 {
    LOOK.read().map_or(1, |l| l.depth)
}

pub fn set_depth(level: u8) -> std::io::Result<()> {
    save("depth", &format!("\"{}\"", DEPTHS[usize::from(level).min(2)]))
}

/// The built-in colors at a depth, without what the user changed: darker surfaces, thinner lines, same text and accent.
pub fn depth_palette(depth: u8, dark: bool) -> Palette {
    let base = built_in(dark);
    match (dark, depth) {
        (true, 1) => Palette { chrome: 0x111113, surface: 0x0b0b0d, field: 0x29292c, track: 0x030304, hover: 0x2d2d31, selected: 0x3f3f44, line: 0x1f1f23, ..base },
        (true, 2) => Palette { chrome: 0x0a0a0b, surface: 0x050506, field: 0x151517, track: 0x000000, hover: 0x1b1b1e, selected: 0x28282c, line: 0x1c1c20, ..base },
        _ => base,
    }
}

fn token<'a>(p: &'a mut Palette, name: &str) -> Option<&'a mut u32> {
    Some(match name {
        "chrome" => &mut p.chrome,
        "surface" => &mut p.surface,
        "field" => &mut p.field,
        "track" => &mut p.track,
        "hover" => &mut p.hover,
        "selected" => &mut p.selected,
        "line" => &mut p.line,
        "text" => &mut p.text,
        "dim" => &mut p.dim,
        "accent" => &mut p.accent,
        "accent_text" => &mut p.accent_text,
        "on_accent" => &mut p.on_accent,
        "danger" => &mut p.danger,
        "danger_fill" => &mut p.danger_fill,
        "git_staged" => &mut p.git_staged,
        "git_new" => &mut p.git_new,
        "git_modified" => &mut p.git_modified,
        "git_conflict" => &mut p.git_conflict,
        _ => return None,
    })
}

/// An accent ready to pick: its shades keep text readable in both themes.
pub struct Accent {
    pub id: &'static str,
    pub name: (&'static str, &'static str),
    /// Fill, with white text on it.
    pub fill: u32,
    /// As text or icon, on the dark and on the light theme.
    pub dark: u32,
    pub light: u32,
}

/// The first one is the built-in look.
pub const ACCENTS: [Accent; 7] = [
    Accent { id: "blue", name: ("Blue", "Azul"), fill: 0x0a64c8, dark: 0x4aa3ff, light: 0x0a64c8 },
    Accent { id: "indigo", name: ("Indigo", "Índigo"), fill: 0x4f5bd5, dark: 0xa3abff, light: 0x3f49b8 },
    Accent { id: "purple", name: ("Purple", "Violeta"), fill: 0x8445c8, dark: 0xcc9cff, light: 0x7434b8 },
    Accent { id: "pink", name: ("Pink", "Rosa"), fill: 0xb92572, dark: 0xff8cc6, light: 0xa81f68 },
    Accent { id: "red", name: ("Red", "Rojo"), fill: 0xbb2b2d, dark: 0xff908a, light: 0xae2224 },
    Accent { id: "orange", name: ("Orange", "Naranja"), fill: 0xac440a, dark: 0xff9d52, light: 0x963a04 },
    Accent { id: "green", name: ("Green", "Verde"), fill: 0x167246, dark: 0x5fd39a, light: 0x0d6038 },
];

/// The shades (fill, text on dark, text on light) of any color: the same hue, moved only as far towards
/// black or white as reading needs.
fn shades(color: u32) -> (u32, u32, u32) {
    let towards = |c: u32, end: u32| {
        let channel = |shift: u32| {
            let (from, to) = (c >> shift & 255, end >> shift & 255);
            // Five parts in a hundred of the way, and at least one step.
            let step = (from.abs_diff(to) / 20).max(u32::from(from != to));
            if to > from { from + step } else { from - step }
        };
        channel(16) << 16 | channel(8) << 8 | channel(0)
    };
    let until = |mut c: u32, end: u32, ok: &dyn Fn(u32) -> bool| {
        while !ok(c) && c != end {
            c = towards(c, end);
        }
        c
    };
    let (dark, light) = (built_in(true), built_in(false));
    let fill = until(color, 0x000000, &|c| contrast(0xffffff, c) >= 4.5 && contrast(c, light.track) >= 3.0);
    let fill = until(fill, 0xffffff, &|c| contrast(c, dark.track) >= 3.0);
    let readable = |p: &Palette, c: u32| [p.surface, p.chrome, p.field].iter().all(|&base| contrast(c, base) >= 4.5);
    (fill, until(color, 0xffffff, &|c| readable(&dark, c)), until(color, 0x000000, &|c| readable(&light, c)))
}

/// A theme file with `key` set to `value` for the whole suite; the rest is left as it was.
fn with_key(text: &str, key: &str, value: &str) -> String {
    let mut lines: Vec<String> = text.lines().map(str::to_owned).collect();
    // Only what is before the first table is of the whole file.
    let top = lines.iter().position(|l| l.trim_start().starts_with('[')).unwrap_or(lines.len());
    let is_key = |l: &String| l.trim_start_matches(['#', ' ']).strip_prefix(key).is_some_and(|rest| rest.trim_start().starts_with('='));
    let line = format!("{key} = {value}");
    // A line in use wins over a commented example.
    let used = lines[..top].iter().position(|l| is_key(l) && !l.trim_start().starts_with('#'));
    match used.or_else(|| lines[..top].iter().position(is_key)) {
        Some(at) => lines[at] = line,
        None => lines.insert(0, line),
    }
    lines.join("\n") + "\n"
}

/// The theme file as it is going to be written.
static PENDING: Mutex<Option<String>> = Mutex::new(None);

/// Applies a change at once and writes it a moment later: dragging in the color picker changes it many times
/// a second.
// shortcut: a change made within that moment of closing the program is lost.
fn save(key: &str, value: &str) -> std::io::Result<()> {
    if !file().exists() {
        write_guides();
    }
    let mut pending = PENDING.lock().map_err(|_| std::io::Error::other("theme"))?;
    let current = match pending.take() {
        Some(text) => (text, true),
        None => (std::fs::read_to_string(file())?, false),
    };
    let text = with_key(&current.0, key, value);
    if let Ok(mut look) = LOOK.write() {
        *look = parse(&text).0;
    }
    *pending = Some(text);
    if !current.1 {
        std::thread::spawn(|| {
            std::thread::sleep(std::time::Duration::from_millis(200));
            if let Ok(mut pending) = PENDING.lock()
                && let Some(text) = pending.take()
            {
                let _ = std::fs::write(file(), text);
            }
        });
    }
    Ok(())
}

/// Saves the chosen accent in `theme.toml`: a name of the list or "#rrggbb".
pub fn set_accent(accent: &str) -> std::io::Result<()> {
    save("accent", &format!("\"{accent}\""))
}

pub fn set_acrylic(on: bool) -> std::io::Result<()> {
    save("acrylic", if on { "true" } else { "false" })
}

/// Do the bars let what is behind the window show through, blurred?
pub fn acrylic() -> bool {
    LOOK.read().is_ok_and(|l| l.acrylic)
}

/// The accent in use, if it is one of the list.
pub fn accent() -> Option<&'static str> {
    let (dark, light) = (palette(true), palette(false));
    ACCENTS.iter().find(|a| (a.fill, a.dark, a.light) == (dark.accent, dark.accent_text, light.accent_text)).map(|a| a.id)
}

/// "#rrggbb".
fn color(value: &toml::Value) -> Option<u32> {
    let hex = value.as_str()?.strip_prefix('#')?;
    (hex.len() == 6 && hex.bytes().all(|b| b.is_ascii_hexdigit())).then(|| u32::from_str_radix(hex, 16).ok())?
}

/// Reads a theme file. What is wrong is skipped and named, so that whoever wrote it can fix it.
fn parse(text: &str) -> (Look, Vec<String>) {
    let mut look = Look::PLAIN;
    let mut wrong = Vec::new();
    let table: toml::Table = match text.parse() {
        Ok(table) => table,
        Err(e) => return (look, vec![e.to_string()]),
    };
    let number = |v: &toml::Value| v.as_float().or_else(|| v.as_integer().map(|i| i as f64)).map(|n| n as f32);
    let mut accent = None;
    let mut themes = [Vec::new(), Vec::new()];
    for (key, value) in &table {
        let ok = match key.as_str() {
            // A name of the list, or a color of one's own.
            "accent" => {
                let named = ACCENTS.iter().find(|a| value.as_str() == Some(a.id)).map(|a| (a.fill, a.dark, a.light));
                named.or_else(|| color(value).map(shades)).map(|found| accent = Some(found)).is_some()
            }
            "acrylic" => value.as_bool().map(|on| look.acrylic = on).is_some(),
            "depth" => value.as_str().and_then(|name| DEPTHS.iter().position(|d| *d == name)).map(|i| look.depth = i as u8).is_some(),
            "font" => value.as_str().map(|f| look.font = Some(f.to_owned())).is_some(),
            "roundness" => number(value).map(|n| look.roundness = n.clamp(0.0, 2.0)).is_some(),
            "row_height" => number(value).map(|n| look.row_height = n.clamp(24.0, 56.0)).is_some(),
            "dark" | "light" => value.as_table().map(|colors| {
                for (name, value) in colors {
                    match color(value).filter(|_| token(&mut built_in(true), name).is_some()) {
                        Some(c) => themes[usize::from(key == "light")].push((name.clone(), c)),
                        None => wrong.push(format!("{key}.{name}")),
                    }
                }
            }).is_some(),
            _ => false,
        };
        if !ok {
            wrong.push(key.clone());
        }
    }
    let [dark, light] = themes;
    // The general accent goes first: a theme's own colors win over it.
    let general = |fill: u32, text: u32| [("accent".to_owned(), fill), ("accent_text".to_owned(), text)];
    look.dark = accent.map(|(fill, text, _)| general(fill, text)).into_iter().flatten().chain(dark).collect();
    look.light = accent.map(|(fill, _, text)| general(fill, text)).into_iter().flatten().chain(light).collect();
    (look, wrong)
}

/// Where a user's settings live: `%APPDATA%`, or `$XDG_CONFIG_HOME` (`~/.config`).
pub fn config_dir() -> PathBuf {
    #[cfg(windows)]
    let base = std::env::var_os("APPDATA").map(PathBuf::from);
    #[cfg(not(windows))]
    let base = std::env::var_os("XDG_CONFIG_HOME").filter(|v| !v.is_empty()).map(PathBuf::from).or_else(|| std::env::var_os("HOME").map(|home| PathBuf::from(home).join(".config")));
    base.unwrap_or_else(std::env::temp_dir)
}

/// Where the suite keeps what every program shares.
pub fn folder() -> PathBuf {
    config_dir().join("Talis")
}

pub fn file() -> PathBuf {
    folder().join("theme.toml")
}

/// Reads `theme.toml` again; returns what to tell the user if something in it is wrong.
pub fn load_look() -> Option<String> {
    // What is waiting to be written is newer than the file.
    let waiting = PENDING.lock().ok().and_then(|p| p.clone());
    let (look, wrong) = parse(&waiting.unwrap_or_else(|| std::fs::read_to_string(file()).unwrap_or_default()));
    if let Ok(mut current) = LOOK.write() {
        *current = look;
    }
    (!wrong.is_empty()).then(|| format!("{}\n{}", tr("theme.toml has something that is not understood:", "theme.toml tiene algo que no se entiende:"), wrong.join("\n")))
}

/// Leaves in the folder a theme file to fill in and the guide for people and their agents.
pub fn write_guides() {
    const TEMPLATE: &str = "# The look of the Talis suite. Everything is explained in AGENTS.md, next to this file.\n\
        # Remove the \"#\" at the start of a line to use it.\n\n\
        # accent = \"blue\"\n# acrylic = true\n# font = \"Segoe UI\"\n# roundness = 1.0\n# row_height = 34\n\n\
        # [dark]\n# surface = \"#1c1c1e\"\n# chrome = \"#252527\"\n# text = \"#f2f2f7\"\n\n\
        # [light]\n# surface = \"#ffffff\"\n";
    let _ = std::fs::create_dir_all(folder());
    // The guide is ours and follows the version; the theme is the user's.
    let _ = std::fs::write(folder().join("AGENTS.md"), include_str!("../assets/CUSTOMIZING.md"));
    if !file().exists() {
        let _ = std::fs::write(file(), TEMPLATE);
    }
}

/// A corner radius of the design, as round as the user wants corners.
pub fn round(radius: f32) -> f32 {
    radius * LOOK.read().map_or(1.0, |l| l.roundness)
}

pub fn row_height() -> f32 {
    LOOK.read().map_or(34.0, |l| l.row_height)
}

/// The font of the interface.
pub fn font() -> gpui::SharedString {
    LOOK.read().ok().and_then(|l| l.font.clone()).map_or_else(|| "Inter".into(), Into::into)
}

fn built_in(dark: bool) -> Palette {
    if dark {
        Palette {
            chrome: 0x252527,
            surface: 0x1c1c1e,
            field: 0x303033,
            track: 0x101012,
            hover: 0x3a3a3c,
            selected: 0x4c4c4e,
            line: 0x38383c,
            text: 0xf2f2f7,
            dim: 0xa8a8b0,
            accent: 0x0a64c8,
            accent_text: 0x4aa3ff,
            on_accent: 0xffffff,
            danger: 0xff5a50,
            danger_fill: 0xc42b1c,
            git_staged: 0x8ab8ff,
            git_new: 0x5fd39a,
            git_modified: 0xf0ac4c,
            git_conflict: 0xff8a80,
        }
    } else {
        Palette {
            chrome: 0xf2f2f7,
            surface: 0xffffff,
            field: 0xe6e6ec,
            track: 0xc0c0c8,
            hover: 0xd8d8da,
            selected: 0xbebec0,
            line: 0xd2d2d8,
            text: 0x1c1c1e,
            dim: 0x5a5a62,
            accent: 0x0a64c8,
            accent_text: 0x0a64c8,
            on_accent: 0xffffff,
            danger: 0xc8102e,
            danger_fill: 0xc42b1c,
            git_staged: 0x1a55b0,
            git_new: 0x0d5e36,
            git_modified: 0x7a4700,
            git_conflict: 0xa00d24,
        }
    }
}

/// Badges with a meaning of their own, the same in both themes: (fill, drawing).
pub const BADGE_RED: (u32, u32) = (0xc42b1c, 0xffffff);
pub const BADGE_YELLOW: (u32, u32) = (0xffd60a, 0x1c1c1e);
pub const BADGE_BLUE: (u32, u32) = (0x0a64c8, 0xffffff);
pub const BADGE_MOON: (u32, u32) = (0x4b55a8, 0xffffff);

/// WCAG 2.1 contrast ratio between two colors.
pub fn contrast(a: u32, b: u32) -> f64 {
    let luminance = |c: u32| {
        let channel = |shift: u32| {
            let v = f64::from(c >> shift & 255) / 255.0;
            if v <= 0.03928 { v / 12.92 } else { ((v + 0.055) / 1.055).powf(2.4) }
        };
        0.2126 * channel(16) + 0.7152 * channel(8) + 0.0722 * channel(0)
    };
    let (a, b) = (luminance(a), luminance(b));
    (a.max(b) + 0.05) / (a.min(b) + 0.05)
}

/// Translucent wash of the accent color, to mark where something can be dropped.
pub fn drop_wash(p: &Palette) -> Rgba {
    rgba(p.accent << 8 | 0x66)
}

/// The system's "Show animations" setting.
#[cfg(windows)]
pub fn animations_enabled() -> bool {
    #[link(name = "user32")]
    unsafe extern "system" {
        fn SystemParametersInfoW(action: u32, param: u32, value: *mut i32, flags: u32) -> i32;
    }
    const GET_CLIENT_AREA_ANIMATION: u32 = 0x1042;
    let mut on = 1;
    unsafe { SystemParametersInfoW(GET_CLIENT_AREA_ANIMATION, 0, &mut on, 0) };
    on != 0
}

/// The desktop's "Show animations" setting (GNOME's `enable-animations`; others have none, so on). Asked once,
/// the first time an animation wants to know, and kept: it is a program, not a call.
#[cfg(not(windows))]
pub fn animations_enabled() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| {
        let asked = std::process::Command::new("gsettings").args(["get", "org.gnome.desktop.interface", "enable-animations"]).stderr(std::process::Stdio::null()).output();
        asked.map_or(true, |out| String::from_utf8_lossy(&out.stdout).trim() != "false")
    })
}

/// Inter (OFL license, in assets/fonts) for text and Lucide for icons.
pub fn load_fonts(cx: &App) {
    let fonts = vec![
        Cow::Borrowed(&include_bytes!("../assets/fonts/Inter-Regular.otf")[..]),
        Cow::Borrowed(&include_bytes!("../assets/fonts/Inter-Medium.otf")[..]),
        Cow::Borrowed(&include_bytes!("../assets/fonts/Inter-SemiBold.otf")[..]),
        Cow::Borrowed(lucide_icons::LUCIDE_FONT_BYTES),
    ];
    // If it failed, text would use the system font.
    let _ = cx.text_system().add_fonts(fonts);
}

/// Colors of the components (menus and text inputs).
pub fn apply(dark: bool, window: &mut Window, cx: &mut App) {
    let mode = if dark { ThemeMode::Dark } else { ThemeMode::Light };
    Theme::change(mode, Some(window), cx);
    let p = palette(dark);
    // `update` (not `global_mut`) keeps in sync the "tokens" used by menus and lists;
    // with `global_mut` the menu highlight stayed with the default color.
    Theme::update(cx, |theme| {
        theme.font_family = font();
        theme.font_size = px(13.5);
        theme.radius = px(round(8.0));
        theme.radius_lg = px(round(12.0));
        theme.shadow = false;
        let c = &mut theme.colors;
        let color = |v: u32| gpui::Hsla::from(rgb(v));
        c.background = color(p.surface);
        c.foreground = color(p.text);
        c.popover = color(p.chrome);
        c.popover_foreground = color(p.text);
        c.border = color(p.line);
        c.input = color(p.line);
        c.muted_foreground = color(p.dim);
        // Highlight of menu rows: neutral and clearly visible on the menu background.
        c.accent = color(p.selected);
        c.accent_foreground = color(p.text);
        c.caret = color(p.accent_text);
        c.ring = color(p.accent_text);
        c.selection = color(p.accent).opacity(0.55);
    });
    // Scroll bars (also in menus) are slim and hug the edge of what they scroll, so they do not cover the text
    // that ends near it, such as a menu's shortcuts. The library rebuilds this theme from its own, so it goes after.
    let base = gpui_base::Theme::global_mut(cx);
    let styles = base
        .scrollbar
        .styles()
        .clone()
        .track(|s| s.width(px(10.0)))
        .thumb(|s| s.width(px(4.0)).inset(px(2.0)))
        .thumb_hover(|s| s.width(px(6.0)).inset(px(2.0)))
        .thumb_active(|s| s.width(px(6.0)).inset(px(2.0)));
    base.scrollbar = base.scrollbar.clone().with_styles(styles);
}

pub fn lucide(icon: Lucide, size: f32) -> gpui::Div {
    // GPUI measures the line with its first font and requires it to have a space: Lucide has none
    // and the line would come out empty. A zero-width character in Inter goes first.
    const LEAD: &str = "\u{200b}";
    let glyph = char::from(icon);
    let text = format!("{LEAD}{glyph}");
    let range = LEAD.len()..text.len();
    div()
        .font_family("Inter")
        .font_weight(FontWeight::NORMAL)
        .text_size(px(size))
        .child(
            // The drawing goes from the baseline up and text is centered counting Inter's descenders:
            // without lowering it, it sits 0.136 times its size too high.
            // The line is measured wider than the drawing, which left it off center: the box is the drawing's.
            div().relative().top(px(size * 0.136)).w(px(size)).whitespace_nowrap().child(
            // The family change only applies to whole runs: the empty highlight splits the text.
            StyledText::new(text)
                .with_highlights([(0..LEAD.len(), HighlightStyle::default())])
                .with_font_family_overrides([(range, "lucide".into())]),
            ),
        )
}

#[derive(Clone, Copy)]
pub enum Icon {
    Folder,
    /// An encrypted folder: with a padlock.
    Vault,
    /// Page with a stripe of the file type color.
    File(u32),
    Drive,
    /// Line icon in the accent color, for quick access.
    Symbol(Lucide),
    /// Drawing on a rounded square of its own color.
    Badge(Lucide, (u32, u32)),
}

/// The icon in a square of `size` points.
pub fn icon(icon: Icon, size: f32, accent: u32) -> AnyElement {
    draw_icon(icon, size, accent, None)
}

/// The icon faded towards the background color `background`. Opacity is not used: the icon layers
/// overlap and would show through each other.
pub fn icon_faded(icon: Icon, size: f32, accent: u32, background: u32) -> AnyElement {
    draw_icon(icon, size, accent, Some(background))
}

fn draw_icon(icon: Icon, size: f32, accent: u32, fade: Option<u32>) -> AnyElement {
    let mix = move |c: u32| match fade {
        None => c,
        Some(bg) => {
            let channel = |shift: u32| (((c >> shift & 255) + (bg >> shift & 255)) / 2) << shift;
            channel(16) | channel(8) | channel(0)
        }
    };
    let k = size / 18.0;
    let base = div().relative().flex_none().size(px(size));
    let block = |x: f32, y: f32, w: f32, h: f32, radius: f32, color: Rgba| {
        div()
            .absolute()
            .left(px(x * k))
            .top(px(y * k))
            .w(px(w * k))
            .h(px(h * k))
            .rounded(px(radius * k))
            .bg(color)
    };
    let block = move |x: f32, y: f32, w: f32, h: f32, radius: f32, color: u32| block(x, y, w, h, radius, rgb(mix(color)));
    let symbol = |name: Lucide, color: u32| {
        lucide(name, size * 0.95)
            .flex()
            .items_center()
            .justify_center()
            .size(px(size))
            .line_height(px(size))
            .text_color(rgb(mix(color)))
    };
    match icon {
        Icon::Folder => base
            .child(block(1.0, 2.5, 7.5, 5.0, 1.8, 0x3896d6))
            .child(block(1.0, 4.0, 16.0, 11.5, 2.4, 0x3896d6))
            .child(block(1.0, 6.0, 16.0, 10.0, 2.4, 0x69c2f6))
            .into_any_element(),
        Icon::Vault => base
            .child(block(1.0, 2.5, 7.5, 5.0, 1.8, 0x3896d6))
            .child(block(1.0, 4.0, 16.0, 11.5, 2.4, 0x3896d6))
            .child(block(1.0, 6.0, 16.0, 10.0, 2.4, 0x69c2f6))
            // The padlock is one vector drawing: separate blocks snap to pixels one by one and lose their shape when small.
            .child(
                canvas(
                    |_, _, _| (),
                    move |bounds, _, window, _| {
                        let at = |x: f32, y: f32| bounds.origin + point(px(x * k), px(y * k));
                        let mut shackle = PathBuilder::stroke(px(1.4 * k));
                        shackle.move_to(at(7.0, 10.5));
                        shackle.line_to(at(7.0, 9.5));
                        shackle.curve_to(at(9.0, 7.5), at(7.0, 7.5));
                        shackle.curve_to(at(11.0, 9.5), at(11.0, 7.5));
                        shackle.line_to(at(11.0, 10.5));
                        let mut body = PathBuilder::fill();
                        body.move_to(at(5.5, 10.0));
                        for (x, y) in [(12.5, 10.0), (12.5, 14.5), (5.5, 14.5)] {
                            body.line_to(at(x, y));
                        }
                        body.close();
                        for path in [shackle.build(), body.build()].into_iter().flatten() {
                            window.paint_path(path, rgb(mix(0x123f63)));
                        }
                    },
                )
                .absolute()
                .size_full(),
            )
            .into_any_element(),
        Icon::File(band) => {
            // Sheet with the top right corner folded.
            let page = canvas(
                |_, _, _| (),
                move |bounds, _, window, _| {
                    let at = |x: f32, y: f32| bounds.origin + point(px(x * k), px(y * k));
                    let mut shape = |points: &[(f32, f32)], color: u32| {
                        let mut path = PathBuilder::fill();
                        path.move_to(at(points[0].0, points[0].1));
                        for &(x, y) in &points[1..] {
                            path.line_to(at(x, y));
                        }
                        path.close();
                        if let Ok(path) = path.build() {
                            window.paint_path(path, rgb(mix(color)));
                        }
                    };
                    shape(&[(3.5, 1.0), (10.5, 1.0), (14.5, 5.0), (14.5, 17.0), (3.5, 17.0)], 0xf8f8f8);
                    shape(&[(10.5, 1.0), (14.5, 5.0), (10.5, 5.0)], 0xcdcdcd);
                },
            )
            .absolute()
            .size_full();
            base.child(page)
                .child(block(5.5, 11.0, 7.0, 3.5, 1.0, band))
                .into_any_element()
        }
        Icon::Drive => symbol(Lucide::HardDrive, 0x919191).into_any_element(),
        Icon::Symbol(name) => symbol(name, accent).into_any_element(),
        Icon::Badge(name, (fill, drawing)) => base
            .rounded(px(size * 0.28))
            .bg(rgb(mix(fill)))
            .child(lucide(name, size * 0.62).flex().items_center().justify_center().size(px(size)).line_height(px(size)).text_color(rgb(mix(drawing))))
            .into_any_element(),
    }
}

/// Slices of the disk usage chart, the same in both themes.
pub const CHART: [u32; 8] = [0x4a80e8, 0x1e9e9e, 0x259462, 0xb07d1a, 0xc96a1a, 0xe5484d, 0xd4508c, 0x9d6ce8];

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn badge_drawings_stand_out() {
        for (fill, drawing) in [BADGE_RED, BADGE_YELLOW, BADGE_BLUE, BADGE_MOON] {
            assert!(contrast(fill, drawing) >= 4.5, "{fill:06x}");
        }
    }

    #[test]
    fn chart_slices_stand_out_on_both_themes() {
        for dark in [true, false] {
            for color in CHART {
                assert!(contrast(color, palette(dark).surface) >= 3.0, "{dark} {color:06x}");
            }
        }
    }

    #[test]
    fn a_theme_file_changes_what_it_says_and_names_what_is_wrong() {
        let (look, wrong) = parse("accent = \"#00ff00\"\nroundness = 9\nfont = \"Arial\"\n[dark]\ntext = \"#111111\"\nnope = \"#000000\"\ndim = \"red\"\n");
        assert_eq!(wrong, ["dark.dim", "dark.nope"]);
        assert_eq!((look.roundness, look.font.as_deref()), (2.0, Some("Arial")));
        assert!(look.dark.contains(&("text".to_owned(), 0x111111)) && look.light.contains(&("accent".to_owned(), shades(0x00ff00).0)));
        assert!(!parse("not a theme").1.is_empty());
        assert!(parse("").1.is_empty());
    }

    #[test]
    fn every_accent_keeps_text_readable() {
        let mut failures = Vec::new();
        for a in &ACCENTS {
            for (dark, text) in [(true, a.dark), (false, a.light)] {
                let p = built_in(dark);
                let checks = [("white", 0xffffff, a.fill, 4.5), ("track", a.fill, p.track, 3.0), ("surface", text, p.surface, 4.5), ("chrome", text, p.chrome, 4.5), ("field", text, p.field, 4.5)];
                for (on, color, base, min) in checks {
                    if contrast(color, base) < min {
                        failures.push(format!("{} {} {on}: {:.2} < {min}", a.id, if dark { "dark" } else { "light" }, contrast(color, base)));
                    }
                }
            }
        }
        assert!(failures.is_empty(), "{}", failures.join("\n"));
    }

    #[test]
    fn any_color_of_ones_own_stays_readable() {
        for color in [0x000000, 0xffffff, 0xffff00, 0x00ff00, 0x0000ff, 0xff00ff, 0x808080, 0x101012] {
            let (fill, dark, light) = shades(color);
            assert!(contrast(0xffffff, fill) >= 4.5 && contrast(fill, built_in(false).track) >= 3.0 && contrast(fill, built_in(true).track) >= 3.0, "{color:06x} fill {fill:06x}");
            for (theme, text) in [(true, dark), (false, light)] {
                let p = built_in(theme);
                assert!([p.surface, p.chrome, p.field].iter().all(|&base| contrast(text, base) >= 4.5), "{color:06x} text {text:06x}");
            }
        }
    }

    #[test]
    fn every_depth_of_the_dark_theme_stays_readable() {
        for depth in 0..DEPTHS.len() as u8 {
            let p = depth_palette(depth, true);
            for base in [p.surface, p.chrome, p.field] {
                assert!(contrast(p.text, base) >= 7.0 && contrast(p.dim, base) >= 4.5 && contrast(p.accent_text, base) >= 4.5, "depth {depth} over {base:06x}");
            }
            for base in [p.hover, p.selected] {
                assert!(contrast(p.text, base) >= 7.0, "depth {depth} over {base:06x}");
            }
            // Selected and hovered rows must still be told apart from the surface.
            assert!(contrast(p.selected, p.surface) >= 1.25 && contrast(p.hover, p.surface) >= 1.1, "depth {depth}");
        }
    }

    #[test]
    fn choosing_an_accent_keeps_the_rest_of_the_file() {
        assert_eq!(with_key("# accent = \"#000000\"\n# font = \"x\"\n", "accent", "\"red\""), "accent = \"red\"\n# font = \"x\"\n");
        assert_eq!(with_key("# accent = \"a\"\naccent=\"b\"\n", "accent", "\"red\""), "# accent = \"a\"\naccent = \"red\"\n");
        assert_eq!(with_key("[dark]\naccent = \"#111111\"\n", "accent", "\"red\""), "accent = \"red\"\n[dark]\naccent = \"#111111\"\n");
    }

    #[test]
    fn minimum_contrasts() {
        for dark in [true, false] {
            let p = palette(dark);
            let mut failures = Vec::new();
            let mut need = |name: &str, a: u32, b: u32, min: f64| {
                let got = contrast(a, b);
                if got < min {
                    failures.push(format!("{} {name}: {got:.2} < {min}", if dark { "dark" } else { "light" }));
                }
            };
            // Text: 4.5:1.
            for (n, base) in [("surface", p.surface), ("chrome", p.chrome), ("field", p.field), ("hover", p.hover), ("selected", p.selected)] {
                need(&format!("text/{n}"), p.text, base, 4.5);
            }
            for (n, base) in [("surface", p.surface), ("chrome", p.chrome), ("field", p.field), ("hover", p.hover)] {
                need(&format!("dim/{n}"), p.dim, base, 4.5);
            }
            for (n, base) in [("surface", p.surface), ("chrome", p.chrome), ("field", p.field)] {
                need(&format!("accent_text/{n}"), p.accent_text, base, 4.5);
            }
            need("on_accent/accent", p.on_accent, p.accent, 4.5);
            need("white/danger_fill", 0xffffff, p.danger_fill, 4.5);
            need("danger/surface", p.danger, p.surface, 4.5);
            need("danger/chrome", p.danger, p.chrome, 4.5);
            for (n, color) in [("git_staged", p.git_staged), ("git_new", p.git_new), ("git_modified", p.git_modified), ("git_conflict", p.git_conflict)] {
                need(&format!("{n}/surface"), color, p.surface, 4.5);
                need(&format!("{n}/hover"), color, p.hover, 4.5);
            }
            // Graphics: 3:1 against the bar background.
            need("accent/track", p.accent, p.track, 3.0);
            need("danger/track", p.danger, p.track, 3.0);
            // States and surfaces: visible difference from their base.
            need("hover/chrome", p.hover, p.chrome, 1.25);
            need("hover/surface", p.hover, p.surface, 1.25);
            need("selected/chrome", p.selected, p.chrome, 1.6);
            need("selected/field", p.selected, p.field, 1.35);
            need("field/surface", p.field, p.surface, 1.2);
            need("field/chrome", p.field, p.chrome, 1.1);
            need("track/field", p.track, p.field, 1.4);
            assert!(failures.is_empty(), "{}", failures.join("\n"));
        }
    }
}
