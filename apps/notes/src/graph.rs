//! The notes as dots and the links between them as lines: all of them, or one and its neighbors.

use std::path::PathBuf;

use gpui::{Context, Div, PathBuilder, Role, Stateful, Window, canvas, div, point, prelude::*, px, rgb};
use talis_shared::{
    i18n::tr,
    theme::{self, Palette},
};

use crate::{Notes, marks, store};

pub struct Graph {
    nodes: Vec<(PathBuf, String)>,
    links: Vec<(usize, usize)>,
    /// From 0 to 1 in both directions.
    places: Vec<(f32, f32)>,
    /// The note in the middle of a local graph.
    around: Option<usize>,
}

/// Places the dots: all push each other away and the linked ones pull. The same input gives the same drawing.
pub fn layout(count: usize, links: &[(usize, usize)]) -> Vec<(f32, f32)> {
    let mut at: Vec<(f32, f32)> = (0..count)
        .map(|i| {
            let angle = i as f32 / count.max(1) as f32 * std::f32::consts::TAU;
            (angle.cos(), angle.sin())
        })
        .collect();
    let ideal = 2.0 / (count.max(1) as f32).sqrt();
    for step in 0..200 {
        let heat = 0.1 * (1.0 - step as f32 / 200.0);
        let mut push = vec![(0.0f32, 0.0f32); count];
        for i in 0..count {
            for j in 0..count {
                if i != j {
                    let (dx, dy) = (at[i].0 - at[j].0, at[i].1 - at[j].1);
                    let d2 = (dx * dx + dy * dy).max(1e-4);
                    push[i].0 += dx / d2 * ideal * ideal;
                    push[i].1 += dy / d2 * ideal * ideal;
                }
            }
            // A slight pull to the middle keeps the loose ones in sight.
            push[i].0 -= at[i].0 * 0.3;
            push[i].1 -= at[i].1 * 0.3;
        }
        for &(a, b) in links {
            let (dx, dy) = (at[a].0 - at[b].0, at[a].1 - at[b].1);
            let pull = (dx * dx + dy * dy).sqrt() / ideal;
            push[a] = (push[a].0 - dx * pull, push[a].1 - dy * pull);
            push[b] = (push[b].0 + dx * pull, push[b].1 + dy * pull);
        }
        for (place, force) in at.iter_mut().zip(push) {
            let length = (force.0 * force.0 + force.1 * force.1).sqrt().max(1e-6);
            let moved = length.min(heat);
            *place = (place.0 + force.0 / length * moved, place.1 + force.1 / length * moved);
        }
    }
    let span = |pick: fn(&(f32, f32)) -> f32| {
        let (low, high) = at.iter().map(pick).fold((f32::MAX, f32::MIN), |(l, h), v| (l.min(v), h.max(v)));
        move |v: f32| if high - low < 1e-3 { 0.5 } else { (v - low) / (high - low) }
    };
    let (x, y) = (span(|p| p.0), span(|p| p.1));
    at.iter().map(|p| (x(p.0), y(p.1))).collect()
}

impl Notes {
    /// Every note, or the one given with those it links to and those that link to it.
    pub fn show_graph(&mut self, around: Option<PathBuf>, cx: &mut Context<Self>) {
        let (pinned, rest) = store::list(&self.state, &store::folder());
        // Above this the drawing says nothing and takes long to place.
        let paths: Vec<PathBuf> = pinned.into_iter().chain(rest).map(|n| n.path).take(300).collect();
        let names: Vec<String> = paths.iter().map(|p| store::name(p).to_lowercase()).collect();
        let mut links: Vec<(usize, usize)> = Vec::new();
        for (from, path) in paths.iter().enumerate() {
            let Ok(read) = store::read(path) else { continue };
            for name in marks::links(&read.text) {
                if let Some(to) = names.iter().position(|n| *n == name.to_lowercase())
                    && to != from
                    && !links.contains(&(from.min(to), from.max(to)))
                {
                    links.push((from.min(to), from.max(to)));
                }
            }
        }
        let mut nodes: Vec<usize> = (0..paths.len()).collect();
        let center = around.and_then(|a| paths.iter().position(|p| *p == a));
        if let Some(c) = center {
            nodes.retain(|&i| i == c || links.contains(&(c.min(i), c.max(i))));
        }
        let new = |old: usize| nodes.iter().position(|&n| n == old);
        let links: Vec<(usize, usize)> = links.iter().filter_map(|&(a, b)| Some((new(a)?, new(b)?))).collect();
        let around = center.and_then(new);
        let places = layout(nodes.len(), &links);
        let nodes = nodes.iter().map(|&i| (paths[i].clone(), store::name(&paths[i]))).collect();
        self.graph = Some(Graph { nodes, links, places, around });
        cx.notify();
    }

    pub fn graph_view(&self, p: &Palette, window: &mut Window, cx: &mut Context<Self>) -> Stateful<Div> {
        let body = div().id("graph").flex_1().min_h_0().relative().overflow_hidden();
        let Some(graph) = &self.graph else { return body };
        if graph.nodes.is_empty() {
            return body.flex().items_center().justify_center().text_color(rgb(p.dim)).child(tr("No notes yet", "Todavía no hay notas"));
        }
        let view = window.viewport_size();
        let (width, height) = (f32::from(view.width), f32::from(view.height) - 44.0);
        // Room for the names at the edges.
        let place = move |(x, y): (f32, f32)| (90.0 + x * (width - 180.0), 30.0 + y * (height - 90.0));
        let lines: Vec<_> = graph.links.iter().map(|&(a, b)| (place(graph.places[a]), place(graph.places[b]))).collect();
        let color = rgb(p.selected);
        let mut body = body.child(
            canvas(|_, _, _| {}, move |bounds, _, window, _| {
                for (a, b) in &lines {
                    let mut path = PathBuilder::stroke(px(1.5));
                    path.move_to(bounds.origin + point(px(a.0), px(a.1)));
                    path.line_to(bounds.origin + point(px(b.0), px(b.1)));
                    if let Ok(path) = path.build() {
                        window.paint_path(path, color);
                    }
                }
            })
            .absolute()
            .size_full(),
        );
        for (i, (path, name)) in graph.nodes.iter().enumerate() {
            let (x, y) = place(graph.places[i]);
            let degree = graph.links.iter().filter(|(a, b)| *a == i || *b == i).count();
            let size = 10.0 + (degree.min(6) as f32) * 2.0;
            let open = path.clone();
            let dot = if graph.around == Some(i) { p.accent_text } else { p.dim };
            let hover = p.hover;
            body = body.child(
                div()
                    .id(("node", i))
                    .role(Role::Button)
                    .aria_label(name.clone())
                    .absolute()
                    .left(px(x - 80.0))
                    .top(px(y - 14.0))
                    .w(px(160.0))
                    .flex()
                    .flex_col()
                    .items_center()
                    .gap(px(2.0))
                    .py(px(4.0))
                    .rounded(px(theme::round(8.0)))
                    .cursor_pointer()
                    .hover(move |s| s.bg(rgb(hover)))
                    .child(div().h(px(20.0)).flex().items_center().child(div().size(px(size)).rounded_full().bg(rgb(dot))))
                    .child(div().max_w_full().truncate().text_size(px(12.0)).child(name.clone()))
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.graph = None;
                        this.open(open.clone(), window, cx);
                    })),
            );
        }
        body
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn linked_dots_end_closer() {
        let at = layout(4, &[(0, 1)]);
        assert!(at.iter().all(|p| (0.0..=1.0).contains(&p.0) && (0.0..=1.0).contains(&p.1)));
        let apart = |a: usize, b: usize| (at[a].0 - at[b].0).hypot(at[a].1 - at[b].1);
        assert!(apart(0, 1) < apart(0, 2));
        assert_eq!(layout(1, &[]), [(0.5, 0.5)]);
    }
}
