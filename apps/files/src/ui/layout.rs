//! The layout editor. The window itself turns into the editor: the sidebar, the rows of buttons above and below
//! the list become zones where each piece is dragged to where it goes (also from one zone to another) or removed
//! with its ×, and the middle shows what is left out, the switches of the window and "Done".
//!
//! Also here: how every button of those rows is drawn, so that any of them can live in any row.

use crate::config::{self, Config};
use crate::i18n::tr;

use super::settings::{List, entry_info, list_key, list_mut, list_ref};
use super::*;
use talis_shared::controls;

/// The four places where pieces can be put.
const ZONES: [List; 4] = [List::Sidebar, List::Navigation, List::BarRight, List::Toolbar];

/// A piece dragged to another place.
#[derive(Clone)]
struct DragItem {
    list: List,
    from: usize,
}

/// A piece that was left out, dragged into a zone.
#[derive(Clone)]
struct DragNewItem {
    id: String,
}

/// Does this piece make sense in this zone? Sections go in the sidebar, buttons in the rows.
fn fits(list: List, id: &str) -> bool {
    match list {
        List::Sidebar => config::SIDEBAR_SECTIONS.contains(&id),
        List::Navigation | List::BarRight | List::Toolbar => config::TOOL_ITEMS.contains(&id) || id.starts_with("cmd:"),
        _ => false,
    }
}

/// Everything that is already somewhere.
fn placed(config: &Config) -> Vec<String> {
    ZONES.iter().flat_map(|zone| list_ref(config, *zone)).collect()
}

/// Moves a piece so that it ends before position `at` of `to` (which may be another zone).
fn move_item(config: &mut Config, (from, index): (List, usize), to: List, at: usize) {
    let Some(id) = list_ref(config, from).get(index).cloned() else { return };
    if !fits(to, &id) {
        return;
    }
    if let Some(items) = list_mut(config, from) {
        items.remove(index);
    }
    // Taken out from before the place, everything after it moved one up.
    let at = if from == to && index < at { at - 1 } else { at };
    if let Some(items) = list_mut(config, to) {
        items.insert(at.min(items.len()), id);
    }
}

/// Puts a piece that was left out in a zone; it is never in two places.
fn add_item(config: &mut Config, id: &str, to: List, at: usize) {
    if !fits(to, id) || placed(config).iter().any(|p| p == id) {
        return;
    }
    if let Some(items) = list_mut(config, to) {
        items.insert(at.min(items.len()), id.to_owned());
    }
}

/// What is not in any zone: sections and buttons, and the commands of one's own.
fn left_out(config: &Config) -> Vec<String> {
    let used = placed(config);
    let all = config::SIDEBAR_SECTIONS.iter().chain(config::TOOL_ITEMS.iter()).map(|id| (*id).to_owned()).chain(config.commands.iter().map(|c| format!("cmd:{}", c.id)));
    all.filter(|id| !used.contains(id)).collect()
}

impl Explorer {
    // ---- how a button of the rows is drawn ----

    /// The button for `id`, or nothing if it cannot be shown. Rows at the top show what cannot be used now as
    /// dimmed (so nothing moves); the bottom one (`compact`) leaves it out.
    pub(super) fn tool_item(&self, window: &mut Window, id: &str, compact: bool, p: &Palette, cx: &mut Context<Self>) -> Option<AnyElement> {
        const SPIN: f32 = 0.6;
        let config = &self.app.config;
        let any = !self.targets.is_empty();
        let first = self.targets.first().cloned();
        let height = if compact { 28.0 } else { 30.0 };
        let finish = |button: Stateful<Div>, action: Option<Action>, cx: &mut Context<Self>| -> AnyElement {
            match action {
                Some(action) => button.cursor_pointer().on_click(cx.listener(move |this, _, _, cx| this.act(action.clone(), cx))).into_any_element(),
                None => button.into_any_element(),
            }
        };
        let hint = |label: &str, id: &str| match config.shortcut_label(id) {
            s if s.is_empty() => label.to_owned(),
            s => format!("{label} ({s})"),
        };
        if let Some(command_id) = id.strip_prefix("cmd:") {
            let command = config.command(command_id)?;
            let subject = first.as_ref().map(|p| self.app.subject_for(p));
            let offered = config.offers(command, subject.as_ref());
            if !offered && compact {
                return None;
            }
            let shortcut = config.command_shortcuts_of(&command.id).first().map(config::Shortcut::label).unwrap_or_default();
            let tip = if shortcut.is_empty() { command.name.clone() } else { format!("{} ({shortcut})", command.name) };
            let button = icon_button(format!("cmd-{command_id}"), icon_by_name(&command.icon), tip, offered, p).h(px(height)).when(config.is_destructive(id), |b| b.text_color(rgb(p.danger)));
            return Some(finish(button, offered.then(|| Action::RunCommand(command_id.to_owned())), cx));
        }
        if id == "toggle_view" {
            // The two views as one segmented control, like on iOS.
            // As big as the other buttons: the row's own padding, under the highlight, takes no room.
            let mut views = Vec::new();
            for (key, grid, icon, tip) in [("icons", true, Lucide::LayoutGrid, tr("Icons", "Iconos")), ("details", false, Lucide::List, tr("Details", "Detalles"))] {
                views.push(icon_button(key, icon, tip, true, p).h(px(height)).cursor_pointer().on_click(cx.listener(move |this, _, _, cx| {
                    if this.app.grid != grid {
                        this.act(Action::ToggleGrid, cx);
                    }
                })));
            }
            let views = controls::segmented("view-switch", views, usize::from(!self.app.grid), p.selected, window, cx).m(px(-2.0)).gap(px(4.0));
            return Some(views.into_any_element());
        }
        let (mut icon, label) = builtin_meta(id)?;
        let tab = &self.app.tabs[self.app.current];
        let enabled = match id {
            "paste" => self.app.job.is_none() && extras::clipboard_has_files(),
            "cut" | "copy" | "rename" | "delete" | "compress" | "extract" | "open" | "properties" | "copy_path" => any,
            "back" => tab.pos > 0,
            "forward" => tab.pos + 1 < tab.history.len(),
            "up" => !is_virtual(tab.path()) || usage_of(tab.path()).is_some(),
            _ => true,
        };
        if !enabled && compact {
            return None;
        }
        let on = match id {
            "split_view" => self.app.other.is_some(),
            "preview_panel" => config.layout.preview,
            _ => false,
        };
        let mut tip = label.to_owned();
        match id {
            "toggle_hidden" => {
                (icon, tip) = match self.app.show_hidden {
                    true => (Lucide::Eye, tr("Hide hidden files", "Ocultar archivos ocultos").to_owned()),
                    false => (Lucide::EyeOff, tr("Show hidden files", "Ver archivos ocultos").to_owned()),
                }
            }
            "split_view" => tip = if on { tr("Close split view", "Cerrar la vista dividida").to_owned() } else { label.to_owned() },
            "preview_panel" => tip = if on { tr("Hide the preview panel", "Ocultar el panel de vista previa").to_owned() } else { label.to_owned() },
            _ => {}
        }
        let mut button = icon_button(format!("tb-{id}"), icon, hint(&tip, id), enabled, p).h(px(height)).when(on, |b| b.bg(glass(p.selected))).when(config.is_destructive(id), |b| b.text_color(rgb(p.danger)));
        if id == "reload" {
            // The font glyph cannot be rotated: it is hidden and the Lucide SVG is always used
            // (also at rest, so the drawing does not change when the spin ends).
            const ROTATE_CW: &[u8] = br#"<svg xmlns="http://www.w3.org/2000/svg" width="24" height="24" viewBox="0 0 24 24" fill="none" stroke="black" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><path d="M21 12a9 9 0 1 1-9-9c2.52 0 4.93 1 6.74 2.74L21 8"/><path d="M21 3v5h-5"/></svg>"#;
            let spin = self.app.spin.filter(|t| self.animation > 0.0 && t.elapsed().as_secs_f32() < SPIN);
            let x = spin.map_or(1.0, |t| (t.elapsed().as_secs_f32() / SPIN).min(1.0));
            // With x = 1 it is exactly 360°: the same position as at rest.
            let angle = (1.0 - (1.0 - x).powi(3)) * std::f32::consts::TAU;
            button = button.relative().text_color(gpui::transparent_black()).child(
                div().absolute().size_full().flex().items_center().justify_center().child(
                    gpui::svg().data(ROTATE_CW).size(px(16.0)).text_color(rgb(p.text)).with_transformation(gpui::Transformation::rotate(gpui::radians(angle))),
                ),
            );
        }
        let action = if enabled { self.app.builtin_action(id, first.as_deref()) } else { None };
        Some(finish(button, action, cx))
    }

    /// The pieces of a row, in order.
    pub(super) fn tool_row(&self, window: &mut Window, ids: &[String], compact: bool, p: &Palette, cx: &mut Context<Self>) -> Div {
        let mut row = div().flex().items_center().gap(px(if compact { 2.0 } else { 4.0 }));
        for id in ids {
            row = row.children(self.tool_item(window, id, compact, p, cx));
        }
        row
    }

    // ---- the editor ----

    /// A piece in a zone: draggable, with its × to take it out. Dropping something on it puts that before it.
    fn edit_piece(&self, list: List, index: usize, id: &str, wide: bool, p: &Palette, cx: &mut Context<Self>) -> AnyElement {
        let (icon, label) = short_info(&self.app.config, id);
        let (accent, ghost) = (p.accent, label.clone());
        let key = format!("edit-{}-{index}", list_key(list));
        let remove = div()
            .id(format!("{key}-x"))
            .role(Role::Button)
            .aria_label(tr("Take it out", "Quitar"))
            .flex()
            .items_center()
            .justify_center()
            .size(px(18.0))
            .rounded_full()
            .bg(rgb(p.chrome))
            .border_1()
            .border_color(rgb(p.line))
            .text_color(rgb(p.dim))
            .hover(|s| s.bg(rgb(p.danger_fill)).text_color(rgb(p.on_accent)))
            .child(lucide(Lucide::X, 11.0))
            .cursor_pointer()
            .on_click(cx.listener(move |this, _, window, cx| {
                cx.stop_propagation();
                this.edit_config(window, cx, move |c| {
                    if let Some(items) = list_mut(c, list).filter(|items| index < items.len()) {
                        items.remove(index);
                    }
                });
            }));
        let piece = div()
            .id(key)
            .relative()
            .flex()
            .items_center()
            .rounded(px(theme::round(8.0)))
            .bg(glass(p.field))
            .border_1()
            .border_color(rgb(p.line))
            .hover(|s| s.border_color(rgb(accent)))
            .cursor_grab()
            .on_drag(DragItem { list, from: index }, move |_, at, _, cx| cx.new(|_| Ghost { what: ghost.clone(), at }))
            .drag_over::<DragItem>(move |s, _, _, _| if wide { s.border_t_2().border_color(rgb(accent)) } else { s.border_l_2().border_color(rgb(accent)) })
            .on_drop(cx.listener(move |this, d: &DragItem, window, cx| {
                let from = (d.list, d.from);
                this.edit_config(window, cx, move |c| move_item(c, from, list, index));
            }))
            .drag_over::<DragNewItem>(move |s, _, _, _| if wide { s.border_t_2().border_color(rgb(accent)) } else { s.border_l_2().border_color(rgb(accent)) })
            .on_drop(cx.listener(move |this, new: &DragNewItem, window, cx| {
                let id = new.id.clone();
                this.edit_config(window, cx, move |c| add_item(c, &id, list, index));
            }));
        match wide {
            true => piece.gap(px(10.0)).h(px(40.0)).px(px(10.0)).child(lucide(Lucide::GripVertical, 15.0).text_color(rgb(p.dim))).child(lucide(icon, 16.0).text_color(rgb(p.accent_text))).child(div().flex_1().min_w_0().truncate().child(label)).child(remove).into_any_element(),
            false => {
                let tip: SharedString = label.into();
                piece
                    .justify_center()
                    .size(px(36.0))
                    .child(lucide(icon, 16.0).text_color(rgb(p.text)))
                    .child(remove.absolute().top(px(-8.0)).right(px(-8.0)))
                    .tooltip(move |window, cx| Tooltip::new(tip.clone()).build(window, cx))
                    .into_any_element()
            }
        }
    }

    /// A row of pieces with a dashed outline, and at its end room to drop one more.
    fn edit_zone(&self, list: List, wide: bool, p: &Palette, cx: &mut Context<Self>) -> Div {
        let ids = list_ref(&self.app.config, list);
        let (accent, wash) = (p.accent, theme::drop_wash(p));
        let mut zone = div()
            .flex()
            .gap(px(6.0))
            .px(px(7.0))
            .pb(px(7.0))
            .pt(px(10.0))
            .rounded(px(theme::round(10.0)))
            .border_1()
            .border_dashed()
            .border_color(rgb(p.accent_text));
        zone = if wide { zone.flex_col() } else { zone.items_center() };
        for (i, id) in ids.iter().enumerate() {
            zone = zone.child(self.edit_piece(list, i, id, wide, p, cx));
        }
        let end = ids.len();
        let slot = div()
            .id(format!("edit-{}-end", list_key(list)))
            .flex()
            .flex_1()
            .items_center()
            .justify_center()
            .when(wide, |s| s.min_h(px(if ids.is_empty() { 40.0 } else { 24.0 })))
            .when(!wide, |s| s.min_w(px(if ids.is_empty() { 120.0 } else { 28.0 })).h(px(36.0)))
            .rounded(px(theme::round(8.0)))
            .text_size(px(11.5))
            .text_color(rgb(p.dim))
            .drag_over::<DragItem>(move |s, _, _, _| s.bg(wash).border_1().border_color(rgb(accent)))
            .on_drop(cx.listener(move |this, d: &DragItem, window, cx| {
                let from = (d.list, d.from);
                this.edit_config(window, cx, move |c| move_item(c, from, list, end));
            }))
            .drag_over::<DragNewItem>(move |s, _, _, _| s.bg(wash).border_1().border_color(rgb(accent)))
            .on_drop(cx.listener(move |this, new: &DragNewItem, window, cx| {
                let id = new.id.clone();
                this.edit_config(window, cx, move |c| add_item(c, &id, list, end));
            }))
            .when(ids.is_empty(), |s| s.child(tr("Drop here", "Soltar aquí")));
        zone.child(slot)
    }

    /// The sidebar while editing: its sections as cards to put in order.
    pub(super) fn sidebar_editor(&self, p: &Palette, cx: &mut Context<Self>) -> Div {
        div()
            .flex()
            .flex_col()
            .flex_none()
            .gap(px(8.0))
            .w(px(self.sidebar_width()))
            .h_full()
            .px(px(10.0))
            .py(px(8.0))
            .child(div().px(px(4.0)).font_weight(FontWeight::SEMIBOLD).text_size(px(12.0)).text_color(rgb(p.dim)).child(tr("Sidebar", "Barra lateral")))
            .child(self.edit_zone(List::Sidebar, true, p, cx))
            .child(div().px(px(4.0)).text_size(px(11.5)).text_color(rgb(p.dim)).child(tr("Home, Recent and Settings are always there.", "Inicio, Recientes y Configuración siempre están.")))
    }

    /// The top row while editing: its two groups of buttons, and between them the address bar, which stays.
    pub(super) fn toolbar_editor(&self, p: &Palette, cx: &mut Context<Self>) -> Div {
        div()
            .flex()
            .flex_none()
            .items_center()
            .gap(px(8.0))
            .px(px(8.0))
            .py(px(8.0))
            .child(self.edit_zone(List::Navigation, false, p, cx))
            .child(
                div()
                    .flex()
                    .flex_1()
                    .min_w_0()
                    .items_center()
                    .justify_center()
                    .h(px(34.0))
                    .rounded(px(theme::round(8.0)))
                    .bg(glass(p.field))
                    .text_size(px(12.0))
                    .text_color(rgb(p.dim))
                    .child(tr("Address bar", "Barra de direcciones")),
            )
            .child(self.edit_zone(List::BarRight, false, p, cx))
    }

    /// The bottom row while editing: the status text and, on the right, the buttons that show when selecting.
    pub(super) fn bottom_editor(&self, p: &Palette, cx: &mut Context<Self>) -> Div {
        let on = self.app.config.layout.status_bar;
        div()
            .flex()
            .flex_none()
            .items_center()
            .gap(px(12.0))
            .px(px(12.0))
            .py(px(6.0))
            .child(div().flex_none().text_size(px(11.5)).text_color(rgb(p.dim)).child(if on { tr("Status bar", "Barra de estado") } else { tr("Status bar (off: the buttons are not shown either)", "Barra de estado (apagada: tampoco se ven los botones)") }))
            .child(div().flex_1())
            .child(div().min_w(px(200.0)).child(self.edit_zone(List::Toolbar, false, p, cx)))
    }

    /// A left out piece, to drag into a zone or to click to add where it usually goes.
    fn left_out_chip(&self, n: usize, id: &str, p: &Palette, cx: &mut Context<Self>) -> Stateful<Div> {
        let (icon, label) = short_info(&self.app.config, id);
        let (to, ghost, add) = (if id_is_section(id) { List::Sidebar } else { List::BarRight }, label.clone(), id.to_owned());
        let drag = DragNewItem { id: id.to_owned() };
        div()
            .id(("left-out", n))
            .role(Role::Button)
            .aria_label(label.clone())
            .flex()
            .items_center()
            .gap(px(8.0))
            .h(px(32.0))
            .px(px(10.0))
            .rounded(px(theme::round(8.0)))
            .bg(glass(p.surface))
            .border_1()
            .border_color(rgb(p.line))
            .hover(|s| s.bg(rgb(p.hover)))
            .cursor_grab()
            .child(lucide(icon, 15.0).text_color(rgb(p.accent_text)))
            .child(label)
            .on_drag(drag, move |_, at, _, cx| cx.new(|_| Ghost { what: ghost.clone(), at }))
            .on_click(cx.listener(move |this, _, window, cx| {
                let id = add.clone();
                this.edit_config(window, cx, move |c| add_item(c, &id, to, usize::MAX));
            }))
    }

    /// The middle of the window while editing: what is left out, the switches and the buttons to finish.
    pub(super) fn layout_stage(&mut self, window: &mut Window, p: &Palette, cx: &mut Context<Self>) -> Stateful<Div> {
        let left = left_out(&self.app.config);
        let heading = |text: &'static str| div().font_weight(FontWeight::SEMIBOLD).text_size(px(13.0)).child(text);
        let dim = |text: &'static str| div().text_size(px(12.0)).text_color(rgb(p.dim)).child(text);
        let mut shelf = div().flex().flex_wrap().gap(px(8.0));
        for (n, id) in left.iter().enumerate() {
            shelf = shelf.child(self.left_out_chip(n, id, p, cx));
        }
        if left.is_empty() {
            shelf = shelf.child(dim(tr("Everything is in use.", "Todo está en uso.")));
        }
        let c = self.app.config.clone();
        let switch = |this: &Self, window: &mut Window, id: &'static str, name: &'static str, on: bool, change: fn(&mut Config), cx: &mut Context<Self>| {
            let toggle = this.toggle(window, id, on, name, p, cx, move |this, window, cx| this.edit_config(window, cx, change));
            div().flex().items_center().justify_between().gap(px(12.0)).child(name).child(toggle)
        };
        let switches = div()
            .flex()
            .flex_col()
            .gap(px(10.0))
            .child(switch(self, window, "ed-status", tr("Status bar", "Barra de estado"), c.layout.status_bar, |c| c.layout.status_bar = !c.layout.status_bar, cx))
            .child(switch(self, window, "ed-preview", tr("Preview panel", "Panel de vista previa"), c.layout.preview, |c| c.layout.preview = !c.layout.preview, cx))
            .child(switch(self, window, "ed-compact", tr("Compact sidebar (icons only)", "Barra lateral compacta (solo íconos)"), c.layout.collapsed, |c| c.layout.collapsed = !c.layout.collapsed, cx));
        let side = self.segmented(window, "ed-side", &[tr("Left", "Izquierda"), tr("Right", "Derecha")], c.layout.sidebar_right as usize, p, cx, |this, i, window, cx| {
            this.edit_config(window, cx, move |c| c.layout.sidebar_right = i == 1);
        });
        let reset = self
            .small_button("ed-reset", tr("Reset the layout", "Restablecer el diseño"), Some(Lucide::RotateCcw), p)
            .cursor_pointer()
            .on_click(cx.listener(|this, _, window, cx| {
                this.edit_config(window, cx, |c| {
                    let fresh = Config::default();
                    c.layout = fresh.layout;
                    c.toolbar.buttons = fresh.toolbar.buttons;
                });
            }));
        let done = div()
            .id("ed-done")
            .role(Role::Button)
            .aria_label(tr("Done", "Listo"))
            .flex()
            .items_center()
            .h(px(32.0))
            .px(px(20.0))
            .rounded(px(theme::round(8.0)))
            .bg(rgb(p.accent))
            .text_color(rgb(p.on_accent))
            .font_weight(FontWeight::MEDIUM)
            .hover(|s| s.opacity(0.85))
            .child(tr("Done", "Listo"))
            .cursor_pointer()
            .on_click(cx.listener(|this, _, _, cx| {
                this.editing_layout = false;
                cx.notify();
            }));
        let card = div()
            .flex()
            .flex_col()
            .gap(px(14.0))
            .w_full()
            .max_w(px(640.0))
            .p(px(18.0))
            .rounded(px(theme::round(14.0)))
            .bg(glass(p.field))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(10.0))
                    .child(lucide(Lucide::PencilRuler, 20.0).text_color(rgb(p.accent_text)))
                    .child(div().flex_1().font_weight(FontWeight::SEMIBOLD).text_size(px(18.0)).child(tr("Customize the layout", "Personalizar el diseño")))
                    .child(reset)
                    .child(done),
            )
            .child(dim(tr("Drag the pieces of the sidebar and of the rows of buttons to where you want them, also from one row to another. Take out with the × what you do not use; what is left out waits here.", "Las secciones de la barra lateral y los botones de las barras se pueden arrastrar a cualquier lugar, también de una barra a otra. La × quita lo que no uses; lo que quede fuera espera aquí.")))
            .child(heading(tr("Left out", "Afuera")))
            .child(shelf)
            .child(dim(tr("Click one to add it, or drag it into place.", "Un clic lo suma; también se puede arrastrar a su lugar.")))
            .child(heading(tr("Window", "Ventana")))
            .child(switches)
            .child(div().flex().items_center().justify_between().gap(px(12.0)).child(tr("Sidebar side (its width is changed by dragging its edge)", "Lado de la barra lateral (su ancho se cambia arrastrando el borde)")).child(side));
        div().id("layout-stage").flex().flex_col().flex_1().min_h_0().items_center().overflow_y_scroll().px(px(24.0)).py(px(20.0)).child(card)
    }
}

/// The icon and name of a piece, without the explanation that settings add in parentheses.
fn short_info(config: &Config, id: &str) -> (Lucide, String) {
    let (icon, label) = entry_info(config, id);
    (icon, label.split(" (").next().unwrap_or_default().to_owned())
}

fn id_is_section(id: &str) -> bool {
    config::SIDEBAR_SECTIONS.contains(&id)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ids(list: &[&str]) -> Vec<String> {
        list.iter().map(|s| (*s).to_owned()).collect()
    }

    #[test]
    fn pieces_move_within_a_zone_and_between_zones() {
        let mut c = Config::default();
        c.layout.navigation = ids(&["back", "forward", "up", "reload"]);
        c.layout.bar_right = ids(&["new_folder", "split_view"]);
        // Down: "before the third" leaves it second.
        move_item(&mut c, (List::Navigation, 0), List::Navigation, 3);
        assert_eq!(c.layout.navigation, ids(&["forward", "up", "back", "reload"]));
        move_item(&mut c, (List::Navigation, 3), List::BarRight, 1);
        assert_eq!((c.layout.navigation, c.layout.bar_right), (ids(&["forward", "up", "back"]), ids(&["new_folder", "reload", "split_view"])));
    }

    #[test]
    fn a_piece_only_goes_where_it_fits_and_never_twice() {
        let mut c = Config::default();
        c.layout.sidebar = ids(&["favorites"]);
        // A section is not a button, and the other way round.
        move_item(&mut c, (List::Sidebar, 0), List::BarRight, 0);
        assert_eq!(c.layout.sidebar, ids(&["favorites"]));
        add_item(&mut c, "drives", List::BarRight, 0);
        add_item(&mut c, "back", List::BarRight, 0);
        assert!(!c.layout.bar_right.contains(&"drives".to_owned()) && c.layout.navigation.contains(&"back".to_owned()));
        assert_eq!(c.layout.bar_right.iter().filter(|b| *b == "back").count(), 0);
        c.layout.navigation.retain(|b| b != "back");
        add_item(&mut c, "back", List::Toolbar, usize::MAX);
        assert_eq!(c.toolbar.buttons.last().map(String::as_str), Some("back"));
        assert!(!left_out(&c).contains(&"back".to_owned()) && left_out(&c).contains(&"drives".to_owned()));
    }
}
