//! The disk usage view: the folder's contents by size on the left and its rings on the right.

use super::*;
use crate::usage::{BAND, CENTER, Hit, Item, Kind, Slice, hit, slices, toward};
use gpui::{MouseDownEvent, MouseMoveEvent, PathBuilder};

const LIST: f32 = 320.0;
const LINE: f32 = 44.0;

/// What a row or a slice stands for.
fn label(item: Option<&Item>) -> String {
    match item {
        Some(Item { kind: Kind::Rest(n), .. }) => counted(*n as usize, ("{} smaller file", "{} archivo más chico"), ("{} smaller files", "{} archivos más chicos")),
        Some(item) => item.name.clone(),
        None => tr("Small items", "Elementos pequeños").to_owned(),
    }
}

/// What is drawn of a folder, redone only when there is something new, and where each slice is now.
pub(super) struct Chart {
    key: (PathBuf, u64),
    total: u64,
    items: Rc<Vec<Item>>,
    slices: Rc<Vec<Slice>>,
    paths: Rc<Vec<Option<PathBuf>>>,
    /// Start and end of each slice on screen, to glide from there to the new ones.
    shown: HashMap<(usize, u32, String), (f32, f32)>,
    frame: Instant,
}

/// Outer rings are paler: the color mixed with the background.
fn shade(color: u32, base: u32, amount: f32) -> u32 {
    let channel = |shift: u32| {
        let (from, to) = ((color >> shift & 255) as f32, (base >> shift & 255) as f32);
        ((from + (to - from) * amount) as u32) << shift
    };
    channel(16) | channel(8) | channel(0)
}

impl Explorer {
    fn point_at(&mut self, path: Option<PathBuf>, cx: &mut Context<Self>) {
        if self.usage_hover != path {
            self.usage_hover = path;
            cx.notify();
        }
    }

    /// Next to the numbers in the status bar, while the walk goes on.
    pub(super) fn stop_scan_button(&self, p: &Palette, cx: &mut Context<Self>) -> Option<Stateful<Div>> {
        usage_of(&self.app.dir())?;
        self.app.usage.as_ref().filter(|s| !s.done() && !s.stopped())?;
        let button = pill("stop-scan", tr("Stop", "Detener"), p.field, p.text).h(px(24.0)).px(px(10.0));
        Some(button.cursor_pointer().on_click(cx.listener(|this, _, _, cx| {
            if let Some(scan) = &this.app.usage {
                scan.stop();
            }
            cx.notify();
        })))
    }

    pub(super) fn usage_view(&mut self, target: PathBuf, window: &mut Window, p: &Palette, cx: &mut Context<Self>) -> Div {
        let message = |text: String| div().flex().flex_col().flex_1().min_h_0().items_center().justify_center().gap(px(12.0)).text_color(rgb(p.dim)).child(text);
        let Some(scan) = self.app.usage.as_ref().filter(|s| target.starts_with(&s.root)) else {
            return message(tr("Not scanned yet", "Todavía sin analizar").to_owned()).child(
                pill("scan", tr("Scan", "Analizar"), p.field, p.text).cursor_pointer().on_click(cx.listener(|this, _, _, cx| this.act(Action::Reload, cx))),
            );
        };
        let done = scan.done();
        let key = (target.clone(), scan.seen());
        if self.usage_chart.as_ref().is_none_or(|c| c.key != key) {
            let tree = scan.tree();
            let Some(folder) = tree.find(&target) else {
                return message(tr("This folder was not in the scan", "Esta carpeta no estaba en el análisis").to_owned())
                    .child(pill("scan", tr("Scan again", "Volver a analizar"), p.field, p.text).cursor_pointer().on_click(cx.listener(|this, _, _, cx| this.act(Action::Reload, cx))));
            };
            let found = slices(&tree, folder);
            let paths = found.iter().map(|s| s.item.as_ref().filter(|i| !matches!(i.kind, Kind::Rest(_))).map(|i| tree.path(s.parent).join(&i.name))).collect();
            // Slices of the same folder glide from where they were; another folder starts over.
            let shown = self.usage_chart.take().filter(|c| c.key.0 == target).map(|c| c.shown).unwrap_or_default();
            self.usage_chart = Some(Chart { key, total: tree.size(folder), items: Rc::new(tree.items(folder)), slices: Rc::new(found), paths: Rc::new(paths), shown, frame: Instant::now() });
        }
        let Some(chart) = self.usage_chart.as_mut() else { return div() };
        let (total, items, slices, paths) = (chart.total, chart.items.clone(), chart.slices.clone(), chart.paths.clone());
        // At most a 30th of a second per step: after a pause it must not jump.
        let passed = chart.frame.elapsed().as_secs_f32().min(1.0 / 30.0);
        chart.frame = Instant::now();
        let k = if self.animation > 0.0 { 1.0 - (-passed / (self.animation * 0.6)).exp() } else { 1.0 };
        // On entering, the rings open clockwise from the top; a slice that appears later grows from its start.
        let entering = chart.shown.is_empty();
        let mut moving = false;
        let angles: Vec<(f32, f32)> = slices
            .iter()
            .map(|s| {
                // The gathered slice has no item: "/" is no file's name, nor that of the smaller files (empty).
                let name = s.item.as_ref().map_or_else(|| "/".to_owned(), |i| i.name.clone());
                let place = chart.shown.entry((s.ring, s.parent, name)).or_insert(if entering { (0.0, 0.0) } else { (s.start, s.start) });
                *place = toward(*place, (s.start, s.end), k);
                moving |= *place != (s.start, s.end);
                *place
            })
            .collect();
        if moving {
            window.request_animation_frame();
        }
        let hovered = self.usage_hover.clone();
        let pointed = paths.iter().position(|path| path.is_some() && *path == hovered);
        // What the center says: the slice under the mouse, or the whole folder.
        let (name, size) = match pointed {
            Some(i) => (label(slices[i].item.as_ref()), slices[i].size),
            None => (title(&target), total),
        };
        let rows = {
            let (items, dir, hovered) = (items.clone(), target.clone(), hovered.clone());
            let count = items.len();
            uniform_list(
                "usage-list",
                count,
                cx.processor(move |this, range: std::ops::Range<usize>, _, cx| {
                    let p = theme::palette(this.dark);
                    range.map(|i| this.usage_row(i, &items[i], &dir, total, hovered.as_deref(), &p, cx)).collect::<Vec<_>>()
                }),
            )
            .flex_1()
        };
        let list = div()
            .flex()
            .flex_col()
            .flex_none()
            .w(px(LIST))
            .h_full()
            .border_r_1()
            .border_color(rgb(p.line))
            .px(px(8.0))
            .child(rows);

        let view = cx.entity().downgrade();
        let colors = theme::palette(self.dark);
        let (drawn, found, dir) = (slices.clone(), paths.clone(), target.clone());
        let rings = canvas(
            |_, _, _| (),
            move |bounds, _, window, _| {
                let radius = (f32::from(bounds.size.width).min(f32::from(bounds.size.height)) / 2.0 - 20.0).max(0.0);
                let middle = bounds.center();
                let at = |turn: f32, r: f32| {
                    let angle = turn * std::f32::consts::TAU;
                    middle + point(px(angle.sin() * r * radius), px(-angle.cos() * r * radius))
                };
                for (i, slice) in drawn.iter().enumerate() {
                    let Slice { ring, hue, .. } = *slice;
                    let (start, end) = angles[i];
                    let (near, far) = (CENTER + BAND * ring as f32, CENTER + BAND * (ring + 1) as f32);
                    // One point every 2° or so is smooth enough.
                    let steps = ((end - start) * 180.0).ceil().max(1.0) as usize;
                    let turn = |k: usize| start + (end - start) * k as f32 / steps as f32;
                    let outline: Vec<_> = (0..=steps).map(|k| at(turn(k), far)).chain((0..=steps).rev().map(|k| at(turn(k), near))).collect();
                    let base = match &slice.item {
                        Some(item) if !matches!(item.kind, Kind::Rest(_)) => theme::CHART[hue % theme::CHART.len()],
                        _ => colors.track,
                    };
                    let mut color = shade(base, colors.surface, ring as f32 * 0.13);
                    if pointed == Some(i) {
                        color = shade(color, colors.text, 0.3);
                    }
                    for (mut path, color) in [(PathBuilder::fill(), color), (PathBuilder::stroke(px(2.0)), colors.surface)] {
                        path.move_to(outline[0]);
                        for &point in &outline[1..] {
                            path.line_to(point);
                        }
                        path.close();
                        if let Ok(path) = path.build() {
                            window.paint_path(path, rgb(color));
                        }
                    }
                }
                let under = {
                    let (drawn, middle) = (drawn.clone(), middle);
                    move |position: Point<Pixels>| {
                        let offset = position - middle;
                        hit(&drawn, f32::from(offset.x), f32::from(offset.y), radius)
                    }
                };
                let (mover, moved, names, inside) = (view.clone(), under.clone(), found.clone(), bounds);
                window.on_mouse_event(move |e: &MouseMoveEvent, phase, _, cx| {
                    if !phase.bubble() {
                        return;
                    }
                    let path = match inside.contains(&e.position).then(|| moved(e.position)).flatten() {
                        Some(Hit::Slice(i)) => names[i].clone(),
                        _ => None,
                    };
                    // Outside the chart the pointer may be on a row, which says its own.
                    if inside.contains(&e.position) {
                        let _ = mover.update(cx, |this, cx| this.point_at(path, cx));
                    }
                });
                let (presser, pressed, drawn, names, dir) = (view.clone(), under, drawn.clone(), found.clone(), dir.clone());
                window.on_mouse_event(move |e: &MouseDownEvent, phase, _, cx| {
                    if !phase.bubble() || e.button != MouseButton::Left || !bounds.contains(&e.position) {
                        return;
                    }
                    let action = match pressed(e.position) {
                        // The center goes up.
                        Some(Hit::Center) => Some(Action::Up),
                        Some(Hit::Slice(i)) => match (&drawn[i].item, &names[i]) {
                            (Some(Item { kind: Kind::Folder(_), .. }), Some(path)) => Some(Action::ShowUsage(path.clone())),
                            (Some(Item { kind: Kind::File, .. }), Some(path)) => Some(Action::Reveal(path.clone())),
                            // The small ones: the folder that holds them.
                            _ => Some(dir.clone()).map(Action::Go),
                        },
                        None => None,
                    };
                    if let Some(action) = action {
                        let _ = presser.update(cx, |this, cx| this.act(action, cx));
                    }
                });
            },
        )
        .absolute()
        .size_full();
        let center = div()
            .absolute()
            .size_full()
            .flex()
            .flex_col()
            .items_center()
            .justify_center()
            .child(div().max_w(px(150.0)).truncate().text_size(px(12.5)).text_color(rgb(p.dim)).child(name))
            .child(div().text_size(px(20.0)).font_weight(FontWeight::SEMIBOLD).child(format_size(size)));
        let mut body = div().flex().flex_1().min_h_0().child(list).child(div().relative().flex_1().h_full().child(rings).child(center));
        if total == 0 && done {
            body = message(tr("This folder takes no space", "Esta carpeta no ocupa espacio").to_owned());
        }
        body
    }

    #[allow(clippy::too_many_arguments)]
    fn usage_row(&self, i: usize, item: &Item, dir: &Path, total: u64, hovered: Option<&Path>, p: &Palette, cx: &mut Context<Self>) -> AnyElement {
        let name = label(Some(item));
        let path = (!matches!(item.kind, Kind::Rest(_))).then(|| dir.join(&item.name));
        let share = if total > 0 { (item.size as f64 / total as f64) as f32 } else { 0.0 };
        // Slices of the first ring come in the same order as the rows: the same color.
        let color = match item.kind {
            Kind::Rest(_) => p.track,
            _ => theme::CHART[i % theme::CHART.len()],
        };
        let icon = match item.kind {
            Kind::Folder(_) => Icon::Folder,
            _ => Icon::File(color),
        };
        let lit = path.is_some() && (hovered == path.as_deref() || self.card_menu == path);
        let row = div()
            .id(("usage", i))
            .flex()
            .items_center()
            .gap(px(10.0))
            .h(px(LINE))
            .px(px(8.0))
            .rounded(px(theme::round(8.0)))
            .when(lit, |d| d.bg(rgb(p.hover)))
            .child(theme::icon(icon, 18.0, p.accent_text))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_w_0()
                    .gap(px(5.0))
                    .child(
                        div()
                            .flex()
                            .justify_between()
                            .gap(px(8.0))
                            .child(div().min_w_0().truncate().child(name.clone()))
                            .child(div().flex_none().text_size(px(11.5)).text_color(rgb(p.dim)).child(format_size(item.size))),
                    )
                    .child(div().h(px(3.0)).w_full().rounded(px(theme::round(2.0))).bg(rgb(p.track)).child(div().h_full().w(gpui::relative(share)).rounded(px(theme::round(2.0))).bg(rgb(color)))),
            );
        let Some(path) = path else {
            return row.into_any_element();
        };
        let folder = matches!(item.kind, Kind::Folder(_));
        let (hover, open, down) = (path.clone(), path.clone(), path.clone());
        let row = row
            .role(Role::Button)
            .aria_label(format!("{name}, {}", format_size(item.size)))
            .on_hover(cx.listener(move |this, over: &bool, _, cx| this.point_at(over.then(|| hover.clone()), cx)))
            .cursor_pointer()
            .on_click(cx.listener(move |this, _, _, cx| {
                let action = if folder { Action::ShowUsage(open.clone()) } else { Action::Reveal(open.clone()) };
                this.act(action, cx);
            }));
        let view = cx.entity().downgrade();
        div()
            .id(("menu-usage", i))
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(move |this, _, _, cx| {
                    this.card_menu = Some(down.clone());
                    cx.notify();
                }),
            )
            .child(row)
            .animated_menu(("usage-context", i), move |menu, _, _| {
                let menu = menu.min_w(px(220.0)).item(menu_item(&view, Lucide::FolderOpen, tr("Show in folder", "Ver en su carpeta"), "", Action::Reveal(path.clone())));
                match folder {
                    true => menu.item(menu_item(&view, Lucide::SquarePlus, tr("Open in new tab", "Abrir en pestaña nueva"), "", Action::OpenInTab(path.clone()))),
                    false => menu,
                }
            })
            .into_any_element()
    }
}
