//! The row of filters over the list while searching: kind, size and date. A chip opens its options right below it.

use super::*;
use crate::filter::{self, Date, Kind, Size};

impl Explorer {
    pub(super) fn filter_bar(&mut self, p: &Palette, window: &mut Window, cx: &mut Context<Self>) -> Option<Div> {
        let f = self.app.filter;
        if !(f.is_active() || !self.app.search.is_empty() || self.app.deep.is_some()) {
            self.filter_open = None;
            return None;
        }
        let open = self.filter_open;
        // What is drawn: the open list, or the one just closed while it fades.
        if let Some(slot) = open {
            if !self.filter_shown.is_some_and(|(s, _, closing)| s == slot && !closing) {
                self.filter_shown = Some((slot, Instant::now(), false));
            }
        } else if let Some((slot, _, false)) = self.filter_shown {
            self.filter_shown = Some((slot, Instant::now(), true));
        }
        let listed = self.filter_shown.and_then(|(slot, since, closing)| {
            let shown = talis_shared::menu::shown(since, closing, window);
            (!closing || shown > 0.0).then_some((slot, shown))
        });
        let chip = |slot: usize, label: &'static str, value: &'static str, on: bool, options: Vec<(&'static str, bool)>, cx: &mut Context<Self>| {
            let trigger = div()
                .id(("filter", slot))
                .role(Role::Button)
                .aria_label(label)
                .flex()
                .flex_none()
                .items_center()
                .gap(px(6.0))
                .h(px(28.0))
                .pl(px(10.0))
                .pr(px(6.0))
                .rounded(px(theme::round(14.0)))
                .text_size(px(12.5))
                .map(|d| match (on, open == Some(slot)) {
                    (true, _) => d.bg(rgb(p.accent)).text_color(rgb(p.on_accent)),
                    (false, true) => d.bg(glass(p.selected)),
                    _ => d.bg(glass(p.field)).hover(|s| s.bg(rgb(p.hover))),
                })
                .child(div().when(!on, |d| d.text_color(rgb(p.dim))).child(if on { value } else { label }))
                .child(lucide(if open == Some(slot) { Lucide::ChevronUp } else { Lucide::ChevronDown }, 13.0))
                .cursor_pointer()
                .on_click(cx.listener(move |this, _, _, cx| {
                    // Clicking outside closes it first: that same click must not open it again.
                    let just_closed = this.filter_closed.is_some_and(|(s, t)| s == slot && t.elapsed().as_millis() < 250);
                    this.filter_open = if this.filter_open == Some(slot) || just_closed { None } else { Some(slot) };
                    cx.notify();
                }));
            let menu = listed.filter(|l| l.0 == slot).map(|(_, shown)| {
                let mut list = div()
                    .id(("filter-menu", slot))
                    .occlude()
                    .flex()
                    .flex_col()
                    .w(px(210.0))
                    .p(px(4.0))
                    .relative()
                    .mt(px(6.0 - 6.0 * (1.0 - shown)))
                    .opacity(shown)
                    .rounded(px(theme::round(12.0)))
                    .bg(rgb(p.chrome))
                    .border_1()
                    .border_color(rgb(p.line))
                    .shadow_lg()
                    .on_mouse_down_out(cx.listener(move |this, _, _, cx| {
                        this.filter_open = None;
                        this.filter_closed = Some((slot, Instant::now()));
                        cx.notify();
                    }));
                for (i, (name, chosen)) in options.into_iter().enumerate() {
                    // A line sets the first one ("Any") apart from the rest.
                    if i == 1 {
                        list = list.child(div().h(px(1.0)).mx(px(6.0)).my(px(3.0)).bg(rgb(p.line)));
                    }
                    list = list.child(
                        div()
                            .id(("filter-option", i))
                            .role(Role::Button)
                            .aria_label(name)
                            .flex()
                            .items_center()
                            .gap(px(8.0))
                            .h(px(30.0))
                            .px(px(8.0))
                            .rounded(px(theme::round(8.0)))
                            .text_size(px(13.0))
                            .hover(|s| s.bg(rgb(p.hover)))
                            .child(div().flex().flex_none().justify_center().w(px(16.0)).when(chosen, |d| d.text_color(rgb(p.accent_text)).child(lucide(Lucide::Check, 14.0))))
                            .child(name)
                            .cursor_pointer()
                            .on_click(cx.listener(move |this, _, _, cx| {
                                match slot {
                                    0 => this.app.filter.kind = filter::KINDS[i].0,
                                    1 => this.app.filter.size = filter::SIZES[i].0,
                                    _ => this.app.filter.date = filter::DATES[i].0,
                                }
                                this.filter_open = None;
                                cx.notify();
                            })),
                    );
                }
                gpui::deferred(gpui::anchored().snap_to_window_with_margin(px(8.0)).child(list)).with_priority(1)
            });
            div().child(trigger).children(menu)
        };
        let kinds = filter::KINDS.iter().map(|(k, en, es)| (tr(en, es), *k == f.kind)).collect();
        let sizes = filter::SIZES.iter().map(|(k, en, es)| (tr(en, es), *k == f.size)).collect();
        let dates = filter::DATES.iter().map(|(k, en, es)| (tr(en, es), *k == f.date)).collect();
        let mut chips = div().flex().items_start().gap(px(6.0)).px(px(12.0)).pb(px(8.0));
        chips = chips
            .child(chip(0, tr("Kind", "Tipo"), filter::name(&filter::KINDS, f.kind), f.kind != Kind::Any, kinds, cx))
            .child(chip(1, tr("Size", "Tamaño"), filter::name(&filter::SIZES, f.size), f.size != Size::Any, sizes, cx))
            .child(chip(2, tr("Date", "Fecha"), filter::name(&filter::DATES, f.date), f.date != Date::Any, dates, cx));
        if f.is_active() {
            chips = chips.child(
                div()
                    .id("filter-clear")
                    .role(Role::Button)
                    .aria_label(tr("Clear the filters", "Quitar los filtros"))
                    .flex()
                    .items_center()
                    .h(px(28.0))
                    .px(px(8.0))
                    .text_size(px(12.5))
                    .text_color(rgb(p.accent_text))
                    .hover(|s| s.opacity(0.75))
                    .child(tr("Clear", "Quitar"))
                    .cursor_pointer()
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.app.filter = filter::Filter::default();
                        cx.notify();
                    })),
            );
        }
        Some(chips)
    }
}
