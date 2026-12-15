//! Colores, letra e iconos. Todo va dentro del programa: no depende de fuentes del sistema.

use std::borrow::Cow;

use gpui::{
    AnyElement, App, FontWeight, IntoElement, PathBuilder, Rgba, HighlightStyle, StyledText, Window, canvas, div, point,
    prelude::*, px, rgb,
};
use gpui_component::{Theme, ThemeMode};

/// Iconos Lucide (licencia ISC).
pub use lucide_icons::Icon as Lucide;

pub const ACCENT: u32 = 0x0a84ff;

pub struct Palette {
    /// Panel lateral y fila de pestañas.
    pub chrome: u32,
    /// Barras y lista.
    pub surface: u32,
    pub field: u32,
    pub hover: u32,
    pub selected: u32,
    pub line: u32,
    pub text: u32,
    pub dim: u32,
}

pub fn palette(dark: bool) -> Palette {
    if dark {
        Palette {
            chrome: 0x252527,
            surface: 0x1c1c1e,
            field: 0x303033,
            hover: 0x2c2c2f,
            selected: 0x404044,
            line: 0x323235,
            text: 0xf2f2f7,
            dim: 0x98989f,
        }
    } else {
        Palette {
            chrome: 0xf2f2f7,
            surface: 0xffffff,
            field: 0xededf2,
            hover: 0xe8e8ed,
            selected: 0xd8d8de,
            line: 0xe5e5ea,
            text: 0x1c1c1e,
            dim: 0x7a7a80,
        }
    }
}

/// El ajuste de Windows "Mostrar animaciones".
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

/// Inter (licencia OFL, en assets/fonts) para el texto y Lucide para los iconos.
pub fn load_fonts(cx: &App) {
    let fonts = vec![
        Cow::Borrowed(&include_bytes!("../assets/fonts/Inter-Regular.otf")[..]),
        Cow::Borrowed(&include_bytes!("../assets/fonts/Inter-Medium.otf")[..]),
        Cow::Borrowed(&include_bytes!("../assets/fonts/Inter-SemiBold.otf")[..]),
        Cow::Borrowed(lucide_icons::LUCIDE_FONT_BYTES),
    ];
    // Si fallara, el texto saldría con la letra del sistema.
    let _ = cx.text_system().add_fonts(fonts);
}

/// Colores de los componentes (menús y campos de texto).
pub fn apply(dark: bool, window: &mut Window, cx: &mut App) {
    let mode = if dark { ThemeMode::Dark } else { ThemeMode::Light };
    Theme::change(mode, Some(window), cx);
    let p = palette(dark);
    let theme = Theme::global_mut(cx);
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
    c.accent = color(ACCENT);
    c.accent_foreground = color(0xffffff);
    c.caret = color(ACCENT);
    c.ring = color(ACCENT);
    c.selection = color(ACCENT).opacity(0.45);
}

pub fn lucide(icon: Lucide, size: f32) -> gpui::Div {
    // GPUI mide la línea con su primera fuente y exige que tenga espacio: Lucide no lo trae
    // y la línea saldría vacía. Un carácter de ancho nulo en Inter va por delante.
    const LEAD: &str = "\u{200b}";
    let glyph = char::from(icon);
    let text = format!("{LEAD}{glyph}");
    let range = LEAD.len()..text.len();
    div()
        .font_family("Inter")
        .font_weight(FontWeight::NORMAL)
        .text_size(px(size))
        .child(
            // El dibujo ocupa de la línea base hacia arriba y el texto se centra contando los
            // descendentes de Inter: sin bajarlo queda 0,136 veces su tamaño demasiado alto.
            div().relative().top(px(size * 0.136)).child(
            // El cambio de familia solo afecta a tramos enteros: el resaltado vacío parte el texto.
            StyledText::new(text)
                .with_highlights([(0..LEAD.len(), HighlightStyle::default())])
                .with_font_family_overrides([(range, "lucide".into())]),
            ),
        )
}

#[derive(Clone, Copy)]
pub enum Icon {
    Folder,
    /// Página con una franja del color del tipo de archivo.
    File(u32),
    Drive,
    /// Icono de línea en el color de acento, para los accesos rápidos.
    Symbol(Lucide),
}

/// El icono en un cuadrado de `size` puntos.
pub fn icon(icon: Icon, size: f32) -> AnyElement {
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
    let symbol = |name: Lucide, color: u32| {
        lucide(name, size * 0.95)
            .flex()
            .items_center()
            .justify_center()
            .size(px(size))
            .line_height(px(size))
            .text_color(rgb(color))
    };
    match icon {
        Icon::Folder => base
            .child(block(1.0, 2.5, 7.5, 5.0, 1.8, rgb(0x3896d6)))
            .child(block(1.0, 4.0, 16.0, 11.5, 2.4, rgb(0x3896d6)))
            .child(block(1.0, 6.0, 16.0, 10.0, 2.4, rgb(0x69c2f6)))
            .into_any_element(),
        Icon::File(band) => {
            // Hoja con la esquina superior derecha doblada.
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
                            window.paint_path(path, rgb(color));
                        }
                    };
                    shape(&[(3.5, 1.0), (10.5, 1.0), (14.5, 5.0), (14.5, 17.0), (3.5, 17.0)], 0xf8f8f8);
                    shape(&[(10.5, 1.0), (14.5, 5.0), (10.5, 5.0)], 0xcdcdcd);
                },
            )
            .absolute()
            .size_full();
            base.child(page)
                .child(block(5.5, 11.0, 7.0, 3.5, 1.0, rgb(band)))
                .into_any_element()
        }
        Icon::Drive => symbol(Lucide::HardDrive, 0x919191).into_any_element(),
        Icon::Symbol(name) => symbol(name, ACCENT).into_any_element(),
    }
}
