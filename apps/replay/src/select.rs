//! Choosing several clips, as in Talis Files: a rectangle dragged over them, Ctrl+click and Shift+click,
//! and what can be done with all of them at once.

use std::{collections::HashSet, path::PathBuf, time::Instant};

use gpui::{Context, Div, Modifiers, Pixels, Point, Role, Stateful, UniformListScrollHandle, Window, div, point, prelude::*, px, rgb};
use talis_shared::{
    i18n::{tr, trf},
    log,
    theme::{self, Lucide, Palette, lucide},
};
use windows::Win32::UI::WindowsAndMessaging::FindWindowW;
use windows::core::HSTRING;

use crate::export;
use crate::library::{GAP, SIDE, Shown, row_height};
use crate::settings::Settings;

/// How far the pointer goes before a press counts as a rectangle and not a click.
const REACH: f32 = 6.0;

#[derive(Default)]
pub struct Picked {
    pub clips: HashSet<PathBuf>,
    /// Where a Shift+click starts from.
    anchor: Option<PathBuf>,
    /// The clips on screen, in their order, and how many to a row.
    pub order: Vec<PathBuf>,
    pub columns: usize,
    /// How wide each card is drawn.
    pub card: f32,
    pub scroll: UniformListScrollHandle,
    pub marquee: Option<Marquee>,
    pub press: Point<Pixels>,
    /// The button went down on the list and is still down.
    pub pressed: bool,
    /// A rectangle was drawn since the last press: letting go is not a click.
    pub swept: bool,
    copied: bool,
}

#[derive(Default)]
pub struct Marquee {
    /// Where it started, in the list's own coordinates; known when first drawn.
    start: Option<(f32, f32)>,
    /// What was already chosen (with Ctrl).
    base: HashSet<PathBuf>,
}

/// The dragged value: there is nothing to carry.
#[derive(Clone)]
pub struct Sweeping;

/// The places the rectangle from `a` to `b` touches, among `count` cards.
fn swept(a: (f32, f32), b: (f32, f32), count: usize, columns: usize, card: f32) -> Vec<usize> {
    let row = row_height(card);
    let (left, right) = (a.0.min(b.0), a.0.max(b.0));
    let (top, bottom) = (a.1.min(b.1), a.1.max(b.1));
    (0..count)
        .filter(|i| {
            let x = SIDE + (i % columns) as f32 * (card + GAP);
            // Half the gap is above each row.
            let y = GAP / 2.0 + (i / columns) as f32 * row;
            left < x + card && right > x && top < y + row - GAP && bottom > y
        })
        .collect()
}

impl Picked {
    /// Ctrl adds or takes one; Shift takes everything from the last one to this one.
    fn click(&mut self, at: Option<usize>, modifiers: Modifiers) {
        self.copied = false;
        let Some(path) = at.and_then(|i| self.order.get(i)).cloned() else {
            // The empty space: nothing stays, unless more are being added.
            if !modifiers.control && !modifiers.shift {
                self.clips.clear();
            }
            return;
        };
        let from = self.anchor.as_ref().filter(|_| !self.clips.is_empty()).and_then(|a| self.order.iter().position(|p| p == a));
        if let (true, Some(from), Some(to)) = (modifiers.shift, from, at) {
            if !modifiers.control {
                self.clips.clear();
            }
            self.clips.extend(self.order[from.min(to)..=from.max(to)].iter().cloned());
            return;
        }
        if modifiers.control || modifiers.shift {
            if !self.clips.remove(&path) {
                self.clips.insert(path.clone());
            }
            self.anchor = Some(path);
        } else {
            self.clips.clear();
        }
    }

    /// Whether a click on a card is about choosing, and must not play or rename it.
    pub fn choosing(&self, modifiers: Modifiers) -> bool {
        self.swept || !self.clips.is_empty() || modifiers.control || modifiers.shift
    }

    pub fn clear(&mut self) {
        self.clips.clear();
        self.copied = false;
    }

    pub fn all(&mut self) {
        self.clips = self.order.iter().cloned().collect();
        self.copied = false;
    }

    /// The chosen ones, in the order they are shown.
    fn in_order(&self) -> Vec<PathBuf> {
        self.order.iter().filter(|p| self.clips.contains(*p)).cloned().collect()
    }

    /// Where `at` is inside the list, counting what has scrolled away.
    fn inside(&self, at: Point<Pixels>) -> (f32, f32) {
        let handle = self.scroll.0.borrow().base_handle.clone();
        let origin = handle.bounds().origin + handle.offset();
        (f32::from(at.x - origin.x), f32::from(at.y - origin.y))
    }

    /// A click anywhere on the list.
    pub fn clicked(&mut self, at: Point<Pixels>, modifiers: Modifiers) {
        if std::mem::take(&mut self.pressed) && !self.swept {
            let at = self.inside(at);
            let card = swept(at, (at.0 + 0.1, at.1 + 0.1), self.order.len(), self.columns.max(1), self.card).first().copied();
            self.click(card, modifiers);
        }
    }

    pub fn begin(&mut self, ctrl: bool) {
        let base = if ctrl { self.clips.clone() } else { HashSet::new() };
        self.marquee = Some(Marquee { start: None, base });
    }

    /// Chooses what the rectangle touches and gives it back to be drawn, as a corner and a size
    /// inside the list's area.
    pub fn sweep(&mut self, window: &mut Window) -> Option<(Point<Pixels>, gpui::Size<Pixels>)> {
        self.marquee.as_ref()?;
        let handle = self.scroll.0.borrow().base_handle.clone();
        let (area, mut offset) = (handle.bounds(), handle.offset());
        let mouse = window.mouse_position();
        // Out above or below, the list scrolls: faster the further away.
        let beyond = (mouse.y - area.bottom()).max(px(0.0)) + (mouse.y - area.top()).min(px(0.0));
        if beyond != px(0.0) {
            offset.y = (offset.y - (beyond * 0.25).clamp(px(-30.0), px(30.0))).clamp(-handle.max_offset().y, px(0.0));
            handle.set_offset(offset);
        }
        let (press, end) = (self.inside(self.press), self.inside(mouse));
        let marquee = self.marquee.as_mut()?;
        let start = *marquee.start.get_or_insert(press);
        if !self.swept && (end.0 - start.0).abs().max((end.1 - start.1).abs()) < REACH {
            return None;
        }
        self.swept = true;
        self.copied = false;
        let mut chosen = marquee.base.clone();
        for i in swept(start, end, self.order.len(), self.columns.max(1), self.card) {
            // With Ctrl, what was already chosen is taken out.
            if !chosen.remove(&self.order[i]) {
                chosen.insert(self.order[i].clone());
                self.anchor = Some(self.order[i].clone());
            }
        }
        self.clips = chosen;
        let corner = point(px(start.0.min(end.0)), px(start.1.min(end.1)) + offset.y);
        Some((corner, gpui::size(px((end.0 - start.0).abs()), px((end.1 - start.1).abs()))))
    }
}

impl Settings {
    /// Asks before sending all the chosen ones to the Recycle Bin.
    pub fn delete_picked(&mut self, cx: &mut Context<Self>) {
        let chosen = self.library.picked.in_order();
        if let Some(first) = chosen.first().cloned() {
            self.library.doomed = chosen;
            self.library.asking = Some(Shown { clip: first, since: Instant::now(), closing: false });
            cx.notify();
        }
    }

    fn copy_picked(&mut self, cx: &mut Context<Self>) {
        let chosen = self.library.picked.in_order();
        let done = unsafe { FindWindowW(None, &HSTRING::from(crate::settings::TITLE)) }.and_then(|window| export::copy(&chosen, window));
        match done {
            Ok(()) => self.library.picked.copied = true,
            Err(e) => log::note("WARN", &format!("could not copy the clips: {e}")),
        }
        cx.notify();
    }

    /// Takes the place of the search while something is chosen.
    pub fn picked_bar(&self, p: &Palette, cx: &mut Context<Self>) -> Div {
        let picked = &self.library.picked;
        let count = picked.clips.len();
        let note = match (picked.copied, count) {
            (true, _) => tr("Ready to paste", "Listo para pegar").to_owned(),
            (false, 1) => tr("1 clip selected", "1 clip seleccionado").to_owned(),
            _ => trf!("{count} clips selected", "{count} clips seleccionados"),
        };
        let button = |id: &'static str, icon: Lucide, label: &'static str, destructive: bool| -> Stateful<Div> {
            let (over, ink) = if destructive { (p.danger_fill, p.on_accent) } else { (p.hover, p.text) };
            div()
                .id(id)
                .role(Role::Button)
                .aria_label(label)
                .flex()
                .flex_none()
                .items_center()
                .gap(px(8.0))
                .h(px(34.0))
                .px(px(12.0))
                .rounded(px(theme::round(8.0)))
                .bg(rgb(p.field))
                .when(destructive, |d| d.text_color(rgb(p.danger)))
                .hover(move |s| s.bg(rgb(over)).text_color(rgb(ink)))
                .cursor_pointer()
                .child(lucide(icon, 15.0))
        };
        div()
            .flex()
            .flex_none()
            .items_center()
            .gap(px(8.0))
            .px(px(SIDE))
            .pb(px(12.0))
            .child(button("unpick", Lucide::X, tr("Clear the selection", "Quitar la selección"), false).on_click(cx.listener(|this, _, _, cx| {
                this.library.picked.clear();
                cx.notify();
            })))
            .child(div().flex_1().min_w_0().truncate().font_weight(gpui::FontWeight::SEMIBOLD).child(note))
            .child(button("copy-picked", Lucide::Copy, tr("Copy", "Copiar"), false).child(tr("Copy", "Copiar")).on_click(cx.listener(|this, _, _, cx| this.copy_picked(cx))))
            .child(button("delete-picked", Lucide::Trash2, tr("Delete", "Eliminar"), true).child(tr("Delete", "Eliminar")).on_click(cx.listener(|this, _, _, cx| this.delete_picked(cx))))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_rectangle_takes_what_it_touches() {
        // Three to a row: from the middle of the first card to the second card of the second row.
        let (card, row) = (272.0, row_height(272.0));
        let second = SIDE + card + GAP;
        assert_eq!(swept((SIDE + 10.0, 10.0), (second + 10.0, row + 10.0), 6, 3, card), [0, 1, 3, 4]);
        // The space between cards is nobody's.
        assert!(swept((SIDE + card + 1.0, 0.0), (second - 1.0, 500.0), 6, 3, card).is_empty());
    }

    #[test]
    fn ctrl_takes_one_and_shift_takes_the_stretch() {
        let mut picked = Picked { order: (0..5).map(|i| PathBuf::from(i.to_string())).collect(), ..Default::default() };
        let (ctrl, shift) = (Modifiers { control: true, ..Default::default() }, Modifiers { shift: true, ..Default::default() });
        picked.click(Some(3), ctrl);
        picked.click(Some(1), shift);
        assert_eq!(picked.in_order(), ["1", "2", "3"].map(PathBuf::from));
        picked.click(Some(2), ctrl);
        assert_eq!(picked.in_order(), ["1", "3"].map(PathBuf::from));
        picked.click(None, Modifiers::default());
        assert!(picked.clips.is_empty());
        // With nothing marked, the first Shift+click marks one end and the second the other.
        picked.click(Some(4), shift);
        assert_eq!(picked.in_order(), ["4"].map(PathBuf::from));
        picked.click(Some(2), shift);
        assert_eq!(picked.in_order(), ["2", "3", "4"].map(PathBuf::from));
    }
}
