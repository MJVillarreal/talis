//! Colores, letra, estilo e iconos. Todo va dentro del programa: no depende de fuentes del sistema.

use eframe::egui::{
    self, Align2, Color32, CornerRadius, FontData, FontFamily, FontId, Painter, Rect, Stroke,
    Theme, epaint::Shadow, vec2,
};

/// Iconos Lucide (licencia ISC).
pub use lucide_icons::Icon as Lucide;

pub const ACCENT: Color32 = Color32::from_rgb(10, 132, 255);

fn family(name: &str) -> FontFamily {
    FontFamily::Name(name.into())
}

pub fn semibold(size: f32) -> FontId {
    FontId::new(size, family("semibold"))
}

pub fn medium(size: f32) -> FontId {
    FontId::new(size, family("medium"))
}

fn lucide_font(size: f32) -> FontId {
    FontId::new(size, family("lucide"))
}

pub fn lucide(icon: Lucide) -> egui::RichText {
    egui::RichText::new(char::from(icon).to_string()).font(lucide_font(16.0))
}

/// Inter (licencia OFL, en assets/fonts) para el texto y Lucide para los iconos.
fn install_fonts(ctx: &egui::Context) {
    let mut fonts = egui::FontDefinitions::default();
    // Los caracteres que Inter no tenga siguen saliendo de las fuentes de egui.
    let fallback = fonts.families[&FontFamily::Proportional].clone();
    for (family_of_it, name, bytes) in [
        (
            FontFamily::Proportional,
            "inter",
            &include_bytes!("../assets/fonts/Inter-Regular.otf")[..],
        ),
        (
            family("medium"),
            "inter-medium",
            &include_bytes!("../assets/fonts/Inter-Medium.otf")[..],
        ),
        (
            family("semibold"),
            "inter-semibold",
            &include_bytes!("../assets/fonts/Inter-SemiBold.otf")[..],
        ),
    ] {
        fonts.font_data.insert(name.into(), FontData::from_static(bytes).into());
        let mut list = vec![name.to_owned()];
        list.extend(fallback.clone());
        fonts.families.insert(family_of_it, list);
    }
    let icons = FontData::from_static(lucide_icons::LUCIDE_FONT_BYTES);
    fonts.font_data.insert("lucide".into(), icons.into());
    fonts.families.insert(family("lucide"), vec!["lucide".into()]);
    ctx.set_fonts(fonts);
}

pub struct Palette {
    /// Panel lateral y fila de pestañas.
    pub chrome: Color32,
    /// Barras y lista.
    pub surface: Color32,
    pub field: Color32,
    pub hover: Color32,
    pub selected: Color32,
    pub line: Color32,
    pub text: Color32,
    pub dim: Color32,
}

pub fn palette(dark: bool) -> Palette {
    let rgb = Color32::from_rgb;
    if dark {
        Palette {
            chrome: rgb(37, 37, 39),
            surface: rgb(28, 28, 30),
            field: rgb(48, 48, 51),
            hover: rgb(44, 44, 47),
            selected: rgb(64, 64, 68),
            line: rgb(50, 50, 53),
            text: rgb(242, 242, 247),
            dim: rgb(152, 152, 159),
        }
    } else {
        Palette {
            chrome: rgb(242, 242, 247),
            surface: rgb(255, 255, 255),
            field: rgb(237, 237, 242),
            hover: rgb(232, 232, 237),
            selected: rgb(216, 216, 222),
            line: rgb(229, 229, 234),
            text: rgb(28, 28, 30),
            dim: rgb(122, 122, 128),
        }
    }
}

/// El ajuste de Windows "Mostrar animaciones".
fn animations_enabled() -> bool {
    #[link(name = "user32")]
    unsafe extern "system" {
        fn SystemParametersInfoW(action: u32, param: u32, value: *mut i32, flags: u32) -> i32;
    }
    const GET_CLIENT_AREA_ANIMATION: u32 = 0x1042;
    let mut on = 1;
    unsafe { SystemParametersInfoW(GET_CLIENT_AREA_ANIMATION, 0, &mut on, 0) };
    on != 0
}

pub fn apply(ctx: &egui::Context) {
    install_fonts(ctx);
    let animation_time = if animations_enabled() { 0.18 } else { 0.0 };
    for (theme, dark) in [(Theme::Dark, true), (Theme::Light, false)] {
        let p = palette(dark);
        ctx.style_mut_of(theme, |style| {
            use egui::{FontFamily::Proportional, TextStyle};
            style.text_styles.insert(TextStyle::Body, FontId::new(13.5, Proportional));
            style.text_styles.insert(TextStyle::Button, FontId::new(13.5, Proportional));
            style.text_styles.insert(TextStyle::Small, FontId::new(11.5, Proportional));
            style.animation_time = animation_time;
            style.spacing.item_spacing = vec2(6.0, 4.0);
            style.spacing.button_padding = vec2(10.0, 6.0);
            style.spacing.interact_size.y = 30.0;
            // Barras de desplazamiento finas que flotan sobre el contenido.
            style.spacing.scroll = egui::style::ScrollStyle::floating();

            let v = &mut style.visuals;
            v.panel_fill = p.surface;
            v.window_fill = p.chrome;
            v.window_corner_radius = CornerRadius::same(14);
            v.menu_corner_radius = CornerRadius::same(12);
            v.popup_shadow = Shadow::NONE;
            v.window_shadow = Shadow::NONE;
            v.window_stroke = Stroke::new(1.0, p.line);
            v.extreme_bg_color = p.field;
            v.selection.bg_fill = ACCENT;
            v.selection.stroke = Stroke::new(1.0, Color32::WHITE);
            v.text_cursor.stroke.color = ACCENT;
            let w = &mut v.widgets;
            for state in [
                &mut w.noninteractive,
                &mut w.inactive,
                &mut w.hovered,
                &mut w.active,
                &mut w.open,
            ] {
                state.corner_radius = CornerRadius::same(8);
                state.fg_stroke.color = p.text;
                state.bg_stroke = Stroke::NONE;
                state.expansion = 0.0;
            }
            w.noninteractive.bg_stroke = Stroke::new(1.0, p.line);
            // Los botones no tienen fondo hasta que se pasa el ratón.
            w.inactive.weak_bg_fill = Color32::TRANSPARENT;
            w.inactive.bg_fill = p.selected;
            w.hovered.weak_bg_fill = p.hover;
            w.hovered.bg_fill = p.hover;
            w.active.weak_bg_fill = p.selected;
            w.active.bg_fill = p.selected;
            w.open.weak_bg_fill = p.hover;
        });
    }
}

#[derive(Clone, Copy)]
pub enum Icon {
    Folder,
    /// Página con una franja del color del tipo de archivo.
    File(Color32),
    Drive,
    /// Icono de línea en el color de acento, para los accesos rápidos.
    Symbol(Lucide),
}

/// Dibuja el icono centrado en `rect`, tan grande como su ancho.
pub fn paint(painter: &Painter, rect: Rect, icon: Icon) {
    let k = rect.width() / 18.0;
    let o = rect.center() - vec2(9.0, 9.0) * k;
    let at = |x: f32, y: f32| o + vec2(x, y) * k;
    let r = |x: f32, y: f32, w: f32, h: f32| Rect::from_min_size(at(x, y), vec2(w, h) * k);
    let symbol = |icon: Lucide, color: Color32| {
        painter.text(
            rect.center(),
            Align2::CENTER_CENTER,
            char::from(icon),
            lucide_font(rect.width() * 0.95),
            color,
        );
    };
    match icon {
        Icon::Folder => {
            let back = Color32::from_rgb(56, 150, 214);
            let front = Color32::from_rgb(105, 194, 246);
            painter.rect_filled(r(1.0, 2.5, 7.5, 5.0), 1.8 * k, back);
            painter.rect_filled(r(1.0, 4.0, 16.0, 11.5), 2.4 * k, back);
            painter.rect_filled(r(1.0, 6.0, 16.0, 10.0), 2.4 * k, front);
        }
        Icon::File(color) => {
            // Hoja con la esquina superior derecha doblada.
            let page = vec![at(3.5, 1.0), at(10.5, 1.0), at(14.5, 5.0), at(14.5, 17.0), at(3.5, 17.0)];
            let edge = Stroke::new(0.6 * k, Color32::from_gray(185));
            painter.add(egui::Shape::convex_polygon(page, Color32::from_gray(248), edge));
            let fold = vec![at(10.5, 1.0), at(14.5, 5.0), at(10.5, 5.0)];
            painter.add(egui::Shape::convex_polygon(fold, Color32::from_gray(205), Stroke::NONE));
            painter.rect_filled(r(5.5, 11.0, 7.0, 3.5), 1.0 * k, color);
        }
        Icon::Drive => symbol(Lucide::HardDrive, Color32::from_gray(145)),
        Icon::Symbol(icon) => symbol(icon, ACCENT),
    }
}
