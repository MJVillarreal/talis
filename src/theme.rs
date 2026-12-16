//! Colores, letra e iconos. Todo va dentro del programa: no depende de fuentes del sistema.

use std::borrow::Cow;

use gpui::{
    AnyElement, App, FontWeight, IntoElement, PathBuilder, Rgba, HighlightStyle, StyledText, Window, canvas, div, point,
    prelude::*, px, rgb, rgba,
};
use gpui_component::{Theme, ThemeMode};

/// Iconos Lucide (licencia ISC).
pub use lucide_icons::Icon as Lucide;

// SISTEMA DE DISEÑO
//
// Todo color de la interfaz sale de `Palette`; no se escriben colores sueltos en `ui.rs`.
// Cada token tiene un uso y un contraste mínimo que `contrastes_minimos` (al final de este
// archivo) comprueba en el tema claro y en el oscuro. Mínimos (WCAG 2.1): texto 4,5:1,
// gráficos e iconos 3:1; para estados (pasar el ratón, selección) se exige una diferencia
// visible sobre la base en la que se usan.
//
//   Superficies   surface  contenido y barras      chrome  panel lateral, pestañas, menús
//                 field    campos, tarjetas        track   fondo hundido de una barra
//   Estados       hover    ratón encima (sobre surface o chrome, ≥1,25:1)
//                 selected elemento elegido o ratón encima de un field (≥1,6:1 sobre chrome)
//   Texto         text     principal               dim     secundario (≥4,5:1 en todas las bases)
//   Acento        accent   relleno con texto `on_accent` encima, y barras de progreso
//                 accent_text  acento como texto, icono o línea sobre una superficie
//   Peligro       danger   texto y barras de error, danger_fill el cierre de ventana
//   Git           git_*    la marca de estado de cada fila (texto pequeño: ≥4,5:1 en surface y hover)
//   Otros         line     bordes y separadores (decorativos, sin mínimo)
//
// El resto del sistema (medidas, letra, componentes, movimiento) está en DESIGN.md.
// Al añadir un color: ponerlo aquí, con su regla en el test; nunca un `0x…` en la interfaz.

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

/// Velo translúcido del color de acento, para marcar dónde se puede soltar.
pub fn drop_wash(p: &Palette) -> Rgba {
    rgba(p.accent << 8 | 0x66)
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
    // `update` (no `global_mut`) mantiene en sintonía los "tokens" que usan menús y listas;
    // con `global_mut` el resalte de los menús se quedaba con el color por defecto.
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
        // Resalte de las filas de un menú: neutro y bien visible sobre el fondo del menú.
        c.accent = color(p.selected);
        c.accent_foreground = color(p.text);
        c.caret = color(p.accent_text);
        c.ring = color(p.accent_text);
        c.selection = color(p.accent).opacity(0.55);
    });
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
pub fn icon(icon: Icon, size: f32, accent: u32) -> AnyElement {
    draw_icon(icon, size, accent, None)
}

/// El icono desvanecido hacia el color de fondo `background`. No se usa opacidad: las capas del icono se
/// superponen y con ella se transparentarían unas a otras.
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
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn luminance(c: u32) -> f64 {
        let channel = |shift: u32| {
            let v = f64::from(c >> shift & 255) / 255.0;
            if v <= 0.03928 { v / 12.92 } else { ((v + 0.055) / 1.055).powf(2.4) }
        };
        0.2126 * channel(16) + 0.7152 * channel(8) + 0.0722 * channel(0)
    }

    fn ratio(a: u32, b: u32) -> f64 {
        let (a, b) = (luminance(a), luminance(b));
        (a.max(b) + 0.05) / (a.min(b) + 0.05)
    }

    #[test]
    fn contrastes_minimos() {
        for dark in [true, false] {
            let p = palette(dark);
            let mut failures = Vec::new();
            let mut need = |name: &str, a: u32, b: u32, min: f64| {
                let got = ratio(a, b);
                if got < min {
                    failures.push(format!("{} {name}: {got:.2} < {min}", if dark { "oscuro" } else { "claro" }));
                }
            };
            // Texto: 4,5:1.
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
            // Los puntos de etiqueta son los mismos en los dos temas.
            for (n, color) in crate::tags::COLORS {
                need(&format!("etiqueta {n}/surface"), color, p.surface, 3.0);
                need(&format!("etiqueta {n}/chrome"), color, p.chrome, 3.0);
            }
            // Gráficos: 3:1 contra el fondo de la barra.
            need("accent/track", p.accent, p.track, 3.0);
            need("danger/track", p.danger, p.track, 3.0);
            // Estados y superficies: diferencia visible con su base.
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
