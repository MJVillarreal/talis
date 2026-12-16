//! Colors, font and icons. Everything ships inside the program: nothing depends on system fonts.

use std::borrow::Cow;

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

pub fn palette(dark: bool) -> Palette {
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

/// The Windows "Show animations" setting.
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
        theme.font_family = "Inter".into();
        theme.font_size = px(13.5);
        theme.radius = px(8.0);
        theme.radius_lg = px(12.0);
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
            div().relative().top(px(size * 0.136)).child(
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
