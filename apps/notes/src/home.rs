//! The first screen: new notes, the pinned ones and the last written.

use std::{path::PathBuf, time::SystemTime};

use gpui::{AnyElement, Context, Div, FontWeight, Role, Stateful, Window, div, prelude::*, px, rgb};
use lucide_icons::Icon as Lucide;
use talis_shared::{
    controls::{self, icon_button},
    i18n::{tr, trf},
    modal::pill,
    theme::{self, Palette, lucide},
};

use crate::{
    Notes,
    motion,
    store::{self, Note},
};

fn ago(changed: SystemTime) -> String {
    let minutes = changed.elapsed().unwrap_or_default().as_secs() / 60;
    match minutes {
        0 => tr("just now", "recién").to_string(),
        1..60 => trf!("{minutes} min ago", "hace {minutes} min"),
        60..1440 => trf!("{} h ago", "hace {} h", minutes / 60),
        1440..2880 => tr("yesterday", "ayer").to_string(),
        _ => trf!("{} days ago", "hace {} días", minutes / 1440),
    }
}

impl Notes {
    fn kinds(&self, p: &Palette, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let item = |id: &'static str, label: &'static str, plain: bool, cx: &mut Context<Self>| {
            let on = self.state.plain == plain;
            div()
                .id(id)
                .role(Role::Button)
                .aria_label(label)
                .px(px(10.0))
                .py(px(5.0))
                .rounded(px(theme::round(8.0)))
                .map(|d| match on {
                    true => d.font_weight(FontWeight::SEMIBOLD),
                    false => d.text_color(rgb(p.dim)).hover(|s| s.bg(rgb(p.hover))),
                })
                .child(label)
                .cursor_pointer()
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.state.plain = plain;
                    this.state.save();
                    cx.notify();
                }))
        };
        let items = vec![item("kind-md", "Markdown", false, cx), item("kind-txt", tr("Plain text", "Texto plano"), true, cx)];
        controls::segmented("kind", items, usize::from(self.state.plain), p.field, window, cx)
    }

    #[allow(clippy::too_many_arguments)]
    fn note_row(&self, index: usize, note: &Note, pinned: bool, p: &Palette, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let row = self.row_of(index, note, pinned, p, cx).overflow_hidden().flex_none();
        if let Some((_, since)) = self.leaving.as_ref().filter(|l| l.0 == note.path) {
            let left = 1.0 - motion::ease(motion::along(*since, motion::ITEM, window));
            return row.h(px(46.0 * left)).opacity(left).into_any_element();
        }
        // Pinning moves it to the other list, where it grows in.
        let id = gpui::SharedString::from(format!("{pinned}{}", note.path.display()));
        motion::enter(row, id, motion::ITEM, |d, t| d.h(px(46.0 * t)).opacity(t))
    }

    fn row_of(&self, index: usize, note: &Note, pinned: bool, p: &Palette, cx: &mut Context<Self>) -> Stateful<Div> {
        let kind = if store::is_markdown(&note.path) { "Markdown" } else { tr("Plain text", "Texto plano") };
        let (open, pin, doomed): (PathBuf, PathBuf, PathBuf) = (note.path.clone(), note.path.clone(), note.path.clone());
        let hover = p.field;
        div()
            .id(("note", index))
            .role(Role::Button)
            .aria_label(store::name(&note.path))
            .flex()
            .items_center()
            .gap(px(12.0))
            .h(px(46.0))
            .px(px(10.0))
            .rounded(px(theme::round(8.0)))
            .hover(move |s| s.bg(rgb(hover)))
            .cursor_pointer()
            .child(lucide(if store::is_markdown(&note.path) { Lucide::FileText } else { Lucide::File }, 16.0).text_color(rgb(p.dim)))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .child(div().truncate().child(store::name(&note.path)))
                    .child(div().text_size(px(12.0)).text_color(rgb(p.dim)).child(format!("{kind}, {}", ago(note.changed)))),
            )
            .child(
                icon_button(("pin", index), if pinned { Lucide::PinOff } else { Lucide::Pin }, if pinned { tr("Unpin", "Desfijar") } else { tr("Pin", "Fijar") }, false, p)
                    .on_click(cx.listener(move |this, _, _, cx| {
                        cx.stop_propagation();
                        this.state.toggle_pin(&pin);
                        this.state.save();
                        cx.notify();
                    })),
            )
            .child(icon_button(("delete", index), Lucide::Trash2, tr("Delete", "Eliminar"), true, p).on_click(cx.listener(move |this, _, _, cx| {
                cx.stop_propagation();
                this.ask(doomed.clone(), cx);
            })))
            .on_click(cx.listener(move |this, _, window, cx| this.open(open.clone(), window, cx)))
    }

    pub fn home(&self, window: &mut Window, p: &Palette, cx: &mut Context<Self>) -> Stateful<Div> {
        let wanted = self.search.read(cx).value().to_lowercase();
        let (pinned, recent) = store::list(&self.state, &store::folder());
        // What is inside is read once per drawing, and only when something is searched or tags are listed.
        let texts: Vec<(PathBuf, String)> = pinned.iter().chain(&recent).take(500).map(|n| (n.path.clone(), store::read(&n.path).map(|t| t.text).unwrap_or_default())).collect();
        let text = |path: &PathBuf| texts.iter().find(|(p, _)| p == path).map_or("", |(_, t)| t.as_str());
        let matches = |n: &Note| store::matches(&store::name(&n.path), text(&n.path), &wanted);
        let mut tags: Vec<String> = texts.iter().flat_map(|(_, t)| store::tags(t)).collect();
        tags.sort();
        tags.dedup();
        let mut column = div().flex().flex_col().w_full().px(px(24.0)).pb(px(24.0));

        let primary = |id: &'static str, icon: Lucide, label: &'static str, fill: u32, ink: u32| {
            pill(id, label, fill, ink).gap(px(8.0)).cursor_pointer().flex_row_reverse().child(lucide(icon, 15.0))
        };
        column = column
            .child(
                div()
                    .flex()
                    .items_center()
                    .h(px(34.0))
                    .px(px(10.0))
                    .gap(px(8.0))
                    .rounded(px(theme::round(8.0)))
                    .bg(rgb(p.field))
                    .child(lucide(Lucide::Search, 15.0).text_color(rgb(p.dim)))
                    .child(div().flex_1().min_w_0().child(talis_shared::controls::field(&self.search))),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(8.0))
                    .pt(px(12.0))
                    .flex_wrap()
                    .child(self.kinds(p, window, cx))
                    .child(div().flex_1())
                    .child(primary("graph", Lucide::Waypoints, tr("Graph", "Grafo"), p.field, p.text).on_click(cx.listener(|this, _, _, cx| this.show_graph(None, cx))))
                    .child(primary("today", Lucide::Calendar, tr("Today's note", "Nota de hoy"), p.field, p.text).on_click(cx.listener(|this, _, window, cx| this.today(window, cx))))
                    .child(primary("open-file", Lucide::FolderOpen, tr("Open file", "Abrir archivo"), p.field, p.text).on_click(cx.listener(|this, _, window, cx| this.pick(window, cx))))
                    .child(icon_button("settings", Lucide::Settings, tr("Settings", "Ajustes"), false, p).on_click(cx.listener(|_, _, _, _| {
                        if let Ok(exe) = std::env::current_exe() {
                            let _ = std::process::Command::new(exe).arg("--settings").spawn();
                        }
                    })))
                    .child(primary("new-note", Lucide::Plus, tr("New note", "Nueva nota"), p.accent, p.on_accent).on_click(cx.listener(|this, _, window, cx| this.create(window, cx)))),
            )
            .when_some(self.message.clone(), |d, message| d.child(div().pt(px(12.0)).text_color(rgb(p.danger)).child(message)));

        if !tags.is_empty() {
            let mut chips = div().flex().flex_wrap().gap(px(6.0)).pt(px(12.0));
            for (i, tag) in tags.into_iter().take(30).enumerate() {
                let label = format!("#{tag}");
                let on = wanted == label;
                let (hover, click) = (p.hover, label.clone());
                chips = chips.child(
                    div()
                        .id(("tag", i))
                        .role(Role::Button)
                        .aria_label(label.clone())
                        .px(px(10.0))
                        .py(px(3.0))
                        .rounded_full()
                        .text_size(px(12.0))
                        .cursor_pointer()
                        .map(|d| match on {
                            true => d.bg(rgb(p.accent)).text_color(rgb(p.on_accent)),
                            false => d.bg(rgb(p.field)).hover(move |s| s.bg(rgb(hover))),
                        })
                        .child(label)
                        .on_click(cx.listener(move |this, _, window, cx| {
                            // A second press shows everything again.
                            let next = if on { String::new() } else { click.clone() };
                            this.search.update(cx, |input, cx| input.set_value(next, window, cx));
                            cx.notify();
                        })),
                );
            }
            column = column.child(chips);
        }

        let mut shown = 0;
        // As many columns of notes as fit.
        let room = f32::from(window.viewport_size().width) - 48.0;
        let columns = (room / 360.0).floor().max(1.0);
        let cell = ((room - 8.0 * (columns - 1.0)) / columns).floor();
        for (title, notes, is_pinned) in [(tr("Pinned", "Fijadas"), &pinned, true), (tr("Recent", "Recientes"), &recent, false)] {
            let rows: Vec<_> = notes.iter().filter(|n| matches(n)).take(50).collect();
            if rows.is_empty() {
                continue;
            }
            column = column.child(div().pt(px(20.0)).pb(px(6.0)).px(px(10.0)).text_size(px(12.0)).font_weight(FontWeight::SEMIBOLD).text_color(rgb(p.dim)).child(title));
            let mut grid = div().flex().flex_wrap().gap_x(px(8.0));
            for note in rows {
                grid = grid.child(div().w(px(cell)).child(self.note_row(shown, note, is_pinned, p, window, cx)));
                shown += 1;
            }
            column = column.child(grid);
        }
        if shown == 0 {
            let empty = if wanted.is_empty() { tr("No notes yet", "Todavía no hay notas") } else { tr("No results", "Sin resultados") };
            column = column.child(div().pt(px(40.0)).flex().justify_center().text_color(rgb(p.dim)).child(empty));
        }
        div().id("home").flex_1().min_h_0().overflow_y_scroll().child(column)
    }
}
