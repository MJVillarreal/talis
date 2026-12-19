//! What can be done to a selection: the bar over the note, the right click menu, links and who links here.

use std::{ops::Range, path::PathBuf, time::Instant};

use gpui::{
    Context, Div, EntityId, FontStyle, FontWeight, HighlightStyle, MouseButton, Pixels, Point, Role, SharedString,
    Stateful, StrikethroughStyle, UnderlineStyle, Window, anchored, deferred, div, prelude::*, px, rgb, rgba,
};
use gpui_component::input::{Copy, Cut, Paste, TextDecoration};
use lucide_icons::Icon as Lucide;
use talis_shared::{
    controls::{self, icon_button},
    i18n::{tr, trf},
    modal::popup,
    theme::{self, Palette, lucide},
};

use crate::{
    Notes,
    marks::{self, Mark},
    md::Kind,
    motion,
    store,
};

/// Red, orange, green, blue and purple: the tags of the suite.
const COLORS: [u32; 5] = [0xe5484d, 0xc96a1a, 0x259462, 0x4a80e8, 0x9d6ce8];

pub const FONTS: [&str; 5] = ["Inter", "Segoe UI", "Georgia", "Times New Roman", "Consolas"];

#[derive(Clone, std::marker::Copy)]
pub enum Sign {
    Bold,
    Italic,
    Underline,
    Strike,
    Highlight,
}

impl Sign {
    fn around(self) -> (&'static str, &'static str) {
        match self {
            Sign::Bold => ("**", "**"),
            Sign::Italic => ("*", "*"),
            Sign::Underline => ("<u>", "</u>"),
            Sign::Strike => ("~~", "~~"),
            Sign::Highlight => ("==", "=="),
        }
    }

    fn look(self) -> (&'static str, Lucide, &'static str) {
        match self {
            Sign::Bold => ("bold", Lucide::Bold, tr("Bold", "Negrita")),
            Sign::Italic => ("italic", Lucide::Italic, tr("Italic", "Cursiva")),
            Sign::Underline => ("underline", Lucide::Underline, tr("Underline", "Subrayado")),
            Sign::Strike => ("strike", Lucide::Strikethrough, tr("Strikethrough", "Tachado")),
            Sign::Highlight => ("highlight", Lucide::Highlighter, tr("Highlight", "Resaltado")),
        }
    }
}

/// How a piece of text with these marks looks.
pub fn style(found: &[Mark], p: &Palette) -> HighlightStyle {
    let line = || Some(UnderlineStyle { thickness: px(1.0), ..Default::default() });
    let mut style = HighlightStyle::default();
    for mark in found {
        match *mark {
            Mark::Bold => style.font_weight = Some(FontWeight::BOLD),
            Mark::Italic => style.font_style = Some(FontStyle::Italic),
            Mark::Underline => style.underline = line(),
            Mark::Strike => style.strikethrough = Some(StrikethroughStyle { thickness: px(1.0), ..Default::default() }),
            Mark::Highlight => style.background_color = Some(rgba(0xc9961a55).into()),
            Mark::Color(c) => style.color = Some(rgb(c).into()),
            Mark::Link => (style.color, style.underline) = (Some(rgb(p.accent_text).into()), line()),
            Mark::Syntax => style.color = Some(gpui::Hsla::from(rgb(p.dim)).opacity(0.6)),
        }
    }
    style
}

/// The right click menu: of which line, where, and whether it is on its way out.
pub struct Menu {
    pub line: usize,
    pub at: Point<Pixels>,
    pub since: Instant,
    pub closing: bool,
}

impl Menu {
    pub fn close(&mut self) {
        if !self.closing {
            (self.closing, self.since) = (true, Instant::now());
        }
    }
}

/// The search for what to link with, over the selection it will replace.
pub struct Picker {
    block: EntityId,
    range: Range<usize>,
    label: String,
    since: Instant,
    closing: bool,
}

impl Notes {
    pub fn active_index(&self) -> Option<usize> {
        self.blocks.iter().position(|b| Some(b.input.entity_id()) == self.active)
    }

    /// Draws the marks of every line.
    pub fn decorate(&self, cx: &mut Context<Self>) {
        if self.doc.as_ref().is_none_or(|d| d.plain) {
            return;
        }
        let p = theme::palette(self.dark);
        for block in &self.blocks {
            block.input.update(cx, |input, cx| {
                let decorations = marks::flat(&marks::spans(&input.value())).into_iter().map(|(range, found)| TextDecoration::new(range, style(&found, &p))).collect();
                input.set_decorations(decorations, cx);
            });
        }
    }

    /// Replaces a line's text, keeping its undo history, and leaves `selection` chosen.
    fn rewrite(&mut self, i: usize, text: String, selection: Range<usize>, window: &mut Window, cx: &mut Context<Self>) {
        self.blocks[i].input.update(cx, |input, cx| {
            let all = 0..input.value().len();
            input.set_selected_range(all, cx);
            input.replace(text, window, cx);
            input.set_selected_range(selection, cx);
            input.focus(window, cx);
        });
        self.save(cx);
    }

    fn selection(&self, cx: &Context<Self>) -> Option<(usize, String, Range<usize>)> {
        let i = self.active_index()?;
        let input = self.blocks[i].input.read(cx);
        Some((i, input.value().to_string(), input.selected_range()))
    }

    pub fn sign(&mut self, sign: Sign, window: &mut Window, cx: &mut Context<Self>) {
        let Some((i, text, range)) = self.selection(cx) else { return };
        let (open, close) = sign.around();
        let (text, range) = marks::toggle(&text, range, open, close);
        self.rewrite(i, text, range, window, cx);
    }

    pub fn paint(&mut self, color: Option<u32>, window: &mut Window, cx: &mut Context<Self>) {
        // With nothing chosen it would leave empty tags.
        let Some((i, text, range)) = self.selection(cx).filter(|(_, text, range)| !text[range.clone()].trim().is_empty()) else { return };
        let (text, range) = marks::color(&text, range, color);
        self.rewrite(i, text, range, window, cx);
    }

    fn reshape(&mut self, kind: Kind, cx: &mut Context<Self>) {
        let Some(i) = self.active_index() else { return };
        self.blocks[i].kind = kind;
        self.save(cx);
    }

    pub fn link(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some((i, text, range)) = self.selection(cx) else { return };
        let label = text[range.clone()].trim().to_string();
        self.picker = Some(Picker { block: self.blocks[i].input.entity_id(), range, label: label.clone(), since: Instant::now(), closing: false });
        self.find.update(cx, |input, cx| {
            input.set_value(label, window, cx);
            input.focus(window, cx);
        });
        cx.notify();
    }

    fn matches(&self, wanted: &str) -> Vec<PathBuf> {
        let (pinned, rest) = store::list(&self.state, &store::folder());
        let current = self.doc.as_ref().map(|d| d.path.clone());
        let wanted = wanted.trim().to_lowercase();
        pinned.into_iter().chain(rest).map(|n| n.path).filter(|p| Some(p) != current.as_ref() && store::name(p).to_lowercase().contains(&wanted)).take(8).collect()
    }

    /// Writes the link to `name` where the search was opened.
    fn insert_link(&mut self, name: &str, window: &mut Window, cx: &mut Context<Self>) {
        let Some(picker) = self.picker.as_mut().filter(|p| !p.closing) else { return };
        (picker.closing, picker.since) = (true, Instant::now());
        let (block, range, label) = (picker.block, picker.range.clone(), picker.label.clone());
        let Some(i) = self.blocks.iter().position(|b| b.input.entity_id() == block) else { return };
        let mut text = self.blocks[i].input.read(cx).value().to_string();
        let link = match label.is_empty() || label.to_lowercase() == name.to_lowercase() {
            true => format!("[[{name}]]"),
            false => format!("[[{name}|{label}]]"),
        };
        let end = range.start + link.len();
        text.replace_range(range, &link);
        self.rewrite(i, text, end..end, window, cx);
    }

    /// Enter in the search: the first found, or a new one with that name.
    pub fn accept_link(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let wanted = self.find.read(cx).value().trim().to_string();
        match self.matches(&wanted).first() {
            Some(path) => self.insert_link(&store::name(path), window, cx),
            // Signs that would break the link or the file name are left out.
            None => {
                let name: String = wanted.chars().filter(|c| !r#"\/:*?"<>|[]#"#.contains(*c)).collect();
                if !name.trim().is_empty() {
                    self.insert_link(name.trim(), window, cx);
                }
            }
        }
    }

    pub fn close_picker(&mut self, cx: &mut Context<Self>) {
        if let Some(picker) = self.picker.as_mut().filter(|p| !p.closing) {
            (picker.closing, picker.since) = (true, Instant::now());
            cx.notify();
        }
    }

    /// Opens the note a link names, making it if there is none.
    pub fn follow(&mut self, name: String, window: &mut Window, cx: &mut Context<Self>) {
        let (pinned, rest) = store::list(&self.state, &store::folder());
        let found = pinned.into_iter().chain(rest).map(|n| n.path).filter(|p| store::name(p).to_lowercase() == name.to_lowercase());
        // Two with the name: the markdown one.
        let path = found.max_by_key(|p| store::is_markdown(p)).or_else(|| {
            let path = store::create(&store::folder(), &name, false).ok()?;
            Some(path)
        });
        if let Some(path) = path {
            self.rename(window, cx);
            self.open(path, window, cx);
        }
    }

    pub fn follow_at_cursor(&mut self, i: usize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(block) = self.blocks.get(i) else { return };
        let input = block.input.read(cx);
        let value = input.value();
        if let Some(name) = marks::link_at(&value, input.cursor()).map(str::to_string) {
            self.follow(name, window, cx);
        }
    }

    pub fn toolbar(&self, p: &Palette, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let entity = cx.entity();
        let kinds = [Kind::Text, Kind::Title(1), Kind::Title(2), Kind::Title(3), Kind::Bullet, Kind::Todo(false), Kind::Quote];
        let names: Vec<SharedString> = [
            tr("Text", "Texto"),
            tr("Heading 1", "Título 1"),
            tr("Heading 2", "Título 2"),
            tr("Heading 3", "Título 3"),
            tr("List", "Lista"),
            tr("Task", "Tarea"),
            tr("Quote", "Cita"),
        ]
        .map(SharedString::from)
        .to_vec();
        let now = self.active_index().map_or(Kind::Text, |i| self.blocks[i].kind);
        let now = kinds.iter().position(|k| std::mem::discriminant(k) == std::mem::discriminant(&now) && (!matches!(now, Kind::Title(_)) || *k == now)).unwrap_or(0);
        // In the list, each one looks like what it makes of a line.
        let dim = p.dim;
        let look = move |i: usize, label: Div, listed: bool| {
            if !listed {
                return label;
            }
            let marked = |label: Div, mark: Div| label.flex().items_center().gap(px(8.0)).child(mark.flex_none());
            match kinds[i] {
                Kind::Title(level) => label.font_weight(FontWeight::BOLD).text_size(px(match level {
                    1 => 19.0,
                    2 => 16.5,
                    _ => 14.5,
                })),
                Kind::Bullet => marked(label, div().size(px(5.0)).rounded_full().bg(rgb(dim))),
                Kind::Todo(_) => marked(label, div().size(px(11.0)).rounded(px(theme::round(3.0))).border_1().border_color(rgb(dim))),
                Kind::Quote => marked(label, div().w(px(3.0)).h(px(15.0)).rounded_full().bg(rgb(dim))).italic().text_color(rgb(dim)),
                _ => label,
            }
        };
        let style = controls::select_looks("style", names, look, now, 130.0, p, window, cx, {
            let entity = entity.clone();
            move |i, _, cx| entity.update(cx, |this, cx| this.reshape(kinds[i], cx))
        });
        let font = FONTS.iter().position(|f| *f == self.state.font).unwrap_or(0);
        let names = FONTS.map(SharedString::from).to_vec();
        let fonts = controls::select_fonts("font", names.clone(), names, font, 160.0, p, window, cx, move |i, _, cx| {
            entity.update(cx, |this, cx| {
                this.state.font = FONTS[i].to_string();
                this.state.save();
                cx.notify();
            })
        });
        let gap = || div().w(px(1.0)).h(px(18.0)).mx(px(4.0)).bg(rgb(p.line));
        let group = || div().flex().flex_none().items_center().gap(px(4.0));
        let mut signs = group();
        for sign in [Sign::Bold, Sign::Italic, Sign::Underline, Sign::Strike, Sign::Highlight] {
            let (id, icon, label) = sign.look();
            signs = signs.child(icon_button(id, icon, label, false, p).on_click(cx.listener(move |this, _, window, cx| this.sign(sign, window, cx))));
        }
        let hover = p.hover;
        let dot = |id: usize, label: &'static str| {
            div()
                .id(("color", id))
                .role(Role::Button)
                .aria_label(label)
                .flex()
                .items_center()
                .justify_center()
                .size(px(28.0))
                .rounded(px(theme::round(8.0)))
                .cursor_pointer()
                .hover(move |s| s.bg(rgb(hover)))
        };
        let filled = |color: u32| div().size(px(14.0)).rounded_full().bg(rgb(color));
        let mut colors = group().child(dot(0, tr("No color", "Sin color")).child(filled(p.text)).on_click(cx.listener(|this, _, window, cx| this.paint(None, window, cx))));
        let labels = [tr("Red", "Rojo"), tr("Orange", "Naranja"), tr("Green", "Verde"), tr("Blue", "Azul"), tr("Purple", "Violeta")];
        for (i, (color, label)) in COLORS.into_iter().zip(labels).enumerate() {
            colors = colors.child(dot(i + 1, label).child(filled(color)).on_click(cx.listener(move |this, _, window, cx| this.paint(Some(color), window, cx))));
        }
        let own = dot(COLORS.len() + 1, tr("Your own color", "Color propio")).child(lucide(Lucide::Pipette, 14.0)).on_click(cx.listener(|this, _, window, cx| {
            let (accent, dark) = (theme::palette(this.dark).accent, this.dark);
            this.own.update(cx, |picker, cx| picker.toggle(accent, dark, window, cx));
        }));
        colors = colors.child(div().child(own).child(self.own.clone()));
        let link = icon_button("link", Lucide::Link, tr("Link with a note", "Enlazar con una nota"), false, p).on_click(cx.listener(|this, _, window, cx| this.link(window, cx)));
        let table = icon_button("table", Lucide::Table, tr("Insert a table", "Insertar una tabla"), false, p).on_click(cx.listener(|this, _, window, cx| this.insert_table(window, cx)));
        let link = group().child(link).child(table);
        // It starts under the name of the note and ends with the window buttons; the rest is shared out between.
        div()
            .flex()
            .flex_none()
            .items_center()
            .pl(px(40.0))
            .pr(px(8.0))
            .pb(px(8.0))
            .border_b_1()
            .border_color(rgb(p.line))
            .child(style)
            // Spread while the window is small; wider than this the groups drift apart.
            .child(div().flex_1().min_w_0().max_w(px(560.0)).flex().flex_wrap().items_center().justify_evenly().child(signs).child(gap()).child(colors).child(gap()).child(link))
            .child(fonts)
    }

    pub fn menu(&mut self, p: &Palette, window: &mut Window, cx: &mut Context<Self>) -> Option<impl IntoElement + use<>> {
        let menu = self.menu.as_ref()?;
        let (i, position, closing) = (menu.line, menu.at, menu.closing);
        let t = motion::along(menu.since, motion::MENU, window);
        if closing && t >= 1.0 {
            self.menu = None;
            return None;
        }
        let shown = if closing { 1.0 - t * t } else { motion::ease(t) };
        let row = |id: &'static str, icon: Lucide, label: &'static str| {
            let hover = p.hover;
            div()
                .id(id)
                .role(Role::Button)
                .aria_label(label)
                .flex()
                .items_center()
                .gap(px(10.0))
                .h(px(30.0))
                .px(px(8.0))
                .rounded(px(theme::round(8.0)))
                .cursor_pointer()
                .hover(move |s| s.bg(rgb(hover)))
                .child(lucide(icon, 15.0))
                .child(label)
        };
        let act = |row: Stateful<Div>, cx: &mut Context<Self>, run: fn(&mut Notes, usize, &mut Window, &mut Context<Notes>)| {
            row.on_click(cx.listener(move |this, _, window, cx| {
                let Some(menu) = this.menu.as_mut().filter(|m| !m.closing) else { return };
                menu.close();
                run(this, i, window, cx);
                cx.notify();
            }))
        };
        let input = self.blocks.get(i)?.input.read(cx);
        let on_link = marks::link_at(&input.value(), input.cursor()).is_some();
        let mut menu = div()
            .occlude()
            .w(px(220.0))
            .p(px(4.0))
            .rounded(px(theme::round(12.0)))
            .bg(rgb(p.chrome))
            .border_1()
            .border_color(rgb(p.line))
            .shadow_lg()
            .text_size(px(13.0))
            .text_color(rgb(p.text))
            .mt(px(-6.0 * (1.0 - shown)))
            .opacity(shown)
            .on_mouse_down_out(cx.listener(|this, _, _, cx| {
                if let Some(menu) = &mut this.menu {
                    menu.close();
                }
                cx.notify();
            }));
        if on_link {
            menu = menu.child(act(row("m-open", Lucide::ExternalLink, tr("Open link", "Abrir enlace")), cx, |this, i, window, cx| this.follow_at_cursor(i, window, cx)));
        }
        menu = menu
            .child(act(row("m-link", Lucide::Link, tr("Link with…", "Enlazar con…")), cx, |this, _, window, cx| this.link(window, cx)))
            .child(act(row("m-bold", Lucide::Bold, tr("Bold", "Negrita")), cx, |this, _, window, cx| this.sign(Sign::Bold, window, cx)))
            .child(act(row("m-italic", Lucide::Italic, tr("Italic", "Cursiva")), cx, |this, _, window, cx| this.sign(Sign::Italic, window, cx)))
            .child(act(row("m-underline", Lucide::Underline, tr("Underline", "Subrayado")), cx, |this, _, window, cx| this.sign(Sign::Underline, window, cx)))
            .child(act(row("m-cut", Lucide::Scissors, tr("Cut", "Cortar")), cx, |_, _, window, cx| window.dispatch_action(Box::new(Cut), cx)))
            .child(act(row("m-copy", Lucide::Copy, tr("Copy", "Copiar")), cx, |_, _, window, cx| window.dispatch_action(Box::new(Copy), cx)))
            .child(act(row("m-paste", Lucide::ClipboardPaste, tr("Paste", "Pegar")), cx, |_, _, window, cx| window.dispatch_action(Box::new(Paste), cx)));
        Some(deferred(anchored().position(position).snap_to_window().child(menu)).with_priority(1))
    }

    pub fn search_to_link(&mut self, p: &Palette, window: &mut Window, cx: &mut Context<Self>) -> Option<Stateful<Div>> {
        let picker = self.picker.as_ref()?;
        let rise = if theme::animations_enabled() { 0.23 } else { 0.0 };
        let t = if rise == 0.0 { 1.0 } else { (picker.since.elapsed().as_secs_f32() / rise).min(1.0) };
        let closing = picker.closing;
        if closing && t >= 1.0 {
            self.picker = None;
            return None;
        }
        if t < 1.0 {
            window.request_animation_frame();
        }
        let wanted = self.find.read(cx).value().trim().to_string();
        let found = self.matches(&wanted);
        let row = |id: usize, icon: Lucide, label: String| {
            let hover = p.hover;
            div()
                .id(("found", id))
                .role(Role::Button)
                .aria_label(label.clone())
                .flex()
                .items_center()
                .gap(px(10.0))
                .h(px(30.0))
                .px(px(8.0))
                .rounded(px(theme::round(8.0)))
                .cursor_pointer()
                .hover(move |s| s.bg(rgb(hover)))
                .child(lucide(icon, 15.0))
                .child(div().truncate().child(label))
        };
        let mut panel = div()
            .gap(px(4.0))
            .child(div().text_size(px(17.0)).font_weight(FontWeight::SEMIBOLD).pb(px(6.0)).child(tr("Link with", "Enlazar con")))
            .child(div().flex().items_center().h(px(32.0)).px(px(8.0)).rounded(px(theme::round(8.0))).bg(rgb(p.field)).child(talis_shared::controls::field(&self.find)));
        for (i, path) in found.iter().enumerate() {
            let name = store::name(path);
            panel = panel.child(row(i, Lucide::FileText, name.clone()).on_click(cx.listener(move |this, _, window, cx| this.insert_link(&name, window, cx))));
        }
        if found.is_empty() && !wanted.is_empty() {
            panel = panel.child(row(0, Lucide::Plus, trf!("Link to a new note \"{}\"", "Enlazar a una nota nueva «{}»", wanted)).on_click(cx.listener(|this, _, window, cx| this.accept_link(window, cx))));
        }
        let (opening, closing) = if closing { (1.0, Some(t)) } else { (t, None) };
        let (veil, panel) = popup("picker", 420.0, opening, closing, p, panel);
        Some(veil.on_mouse_down(MouseButton::Left, cx.listener(|this, _, _, cx| this.close_picker(cx))).child(panel))
    }

    /// The notes that point at this one.
    pub fn linked_here(&self, p: &Palette, cx: &mut Context<Self>) -> Option<Div> {
        let doc = self.doc.as_ref().filter(|d| !d.linked.is_empty())?;
        let mut list = div()
            .mt(px(32.0))
            .pt(px(12.0))
            .mx(px(4.0))
            .border_t_1()
            .border_color(rgb(p.line))
            .child(div().pb(px(4.0)).text_size(px(12.0)).font_weight(FontWeight::SEMIBOLD).text_color(rgb(p.dim)).child(tr("Linked from", "Enlazan aquí")));
        for (i, path) in doc.linked.iter().enumerate() {
            let (name, hover, open) = (store::name(path), p.field, path.clone());
            list = list.child(
                div()
                    .id(("linked", i))
                    .role(Role::Button)
                    .aria_label(name.clone())
                    .flex()
                    .items_center()
                    .gap(px(10.0))
                    .h(px(30.0))
                    .px(px(8.0))
                    .rounded(px(theme::round(8.0)))
                    .cursor_pointer()
                    .hover(move |s| s.bg(rgb(hover)))
                    .child(lucide(Lucide::FileText, 15.0).text_color(rgb(p.dim)))
                    .child(name)
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.rename(window, cx);
                        this.open(open.clone(), window, cx);
                    })),
            );
        }
        Some(list)
    }
}

/// The other notes with a link to `path`.
pub fn linking(state: &store::State, path: &std::path::Path) -> Vec<PathBuf> {
    let name = store::name(path).to_lowercase();
    let (pinned, rest) = store::list(state, &store::folder());
    pinned
        .into_iter()
        .chain(rest)
        .map(|n| n.path)
        .filter(|other| other != path && store::read(other).is_ok_and(|t| marks::links(&t.text).iter().any(|l| l.to_lowercase() == name)))
        .collect()
}
