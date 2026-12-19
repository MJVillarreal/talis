//! Editing by blocks (markdown) or as a single one (plain text).

use gpui::{
    App, ClipboardEntry, ClipboardItem, Context, Div, Entity, Focusable as _, FontWeight, ImageFormat, KeyDownEvent,
    MouseButton, MouseDownEvent, MouseMoveEvent, Role, StyledText, Subscription, Window, div, img, prelude::*, px, rgb,
};
use gpui_component::{
    Sizable as _,
    input::{Backspace, IndentInline, InputEvent, MoveDown, MoveUp, OutdentInline, Paste, Textarea, TextareaState},
};
use lucide_icons::Icon as Lucide;
use talis_shared::{
    i18n::{tr, trf},
    modal::pill,
    theme::{self, Palette, lucide},
};

use crate::{
    Notes,
    format::{Menu, Sign, style},
    marks,
    md::{self, Kind},
    store,
};

pub struct Block {
    pub kind: Kind,
    pub input: Entity<TextareaState>,
    /// Only in a table: a field per cell. `input` then holds the table as written and is not shown.
    pub cells: Vec<Vec<(Entity<TextareaState>, Subscription)>>,
    _events: Subscription,
}

fn text_size(kind: Kind) -> f32 {
    match kind {
        Kind::Title(1) => 28.0,
        Kind::Title(2) => 21.0,
        Kind::Title(_) => 17.0,
        _ => 14.5,
    }
}

fn line_height(kind: Kind) -> f32 {
    text_size(kind) * 1.6
}

impl Notes {
    pub fn block(&self, kind: Kind, text: &str, plain: bool, window: &mut Window, cx: &mut Context<Self>) -> Block {
        let text = text.to_string();
        // In plain text Enter is a new line; in blocks it starts another one.
        let input = cx.new(|cx| TextareaState::new(window, cx).auto_grow(1, 1_000_000).submit_on_enter(!plain).default_value(text));
        let events = cx.subscribe_in(&input, window, |this, input, event: &InputEvent, window, cx| {
            let Some(i) = this.blocks.iter().position(|b| &b.input == input) else { return };
            match event {
                InputEvent::Change => this.changed(i, window, cx),
                InputEvent::PressEnter { shift: false, .. } => this.split(i, window, cx),
                InputEvent::Focus => {
                    this.active = Some(input.entity_id());
                    cx.notify();
                }
                _ => {}
            }
        });
        let cells = match kind {
            Kind::Table => md::cells(&input.read(cx).value()).iter().map(|row| row.iter().map(|text| self.cell(text, window, cx)).collect()).collect(),
            _ => Vec::new(),
        };
        Block { kind, input, cells, _events: events }
    }

    fn cell(&self, text: &str, window: &mut Window, cx: &mut Context<Self>) -> (Entity<TextareaState>, Subscription) {
        let text = text.to_string();
        let input = cx.new(|cx| TextareaState::new(window, cx).auto_grow(1, 100).submit_on_enter(true).default_value(text));
        let events = cx.subscribe_in(&input, window, |this, input, event: &InputEvent, window, cx| {
            if matches!(event, InputEvent::Change) {
                let table = this.blocks.iter().position(|b| b.cells.iter().flatten().any(|c| &c.0 == input));
                if let Some(i) = table {
                    this.write_table(i, window, cx);
                }
            }
        });
        (input, events)
    }

    /// Takes what is in the cells to the table's text.
    fn write_table(&mut self, i: usize, window: &mut Window, cx: &mut Context<Self>) {
        let rows: Vec<Vec<String>> = self.blocks[i].cells.iter().map(|r| r.iter().map(|c| c.0.read(cx).value().replace('\n', " ")).collect()).collect();
        let text = md::table(&rows);
        self.blocks[i].input.update(cx, |input, cx| input.set_value(text, window, cx));
        self.save(cx);
    }

    fn grow_table(&mut self, i: usize, column: bool, window: &mut Window, cx: &mut Context<Self>) {
        let (rows, width) = (self.blocks[i].cells.len(), self.blocks[i].cells.first().map_or(0, Vec::len));
        if column {
            for row in 0..rows {
                let cell = self.cell("", window, cx);
                self.blocks[i].cells[row].push(cell);
            }
        } else {
            let row = (0..width).map(|_| self.cell("", window, cx)).collect();
            self.blocks[i].cells.push(row);
        }
        self.write_table(i, window, cx);
    }

    pub fn insert_table(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let at = self.active_index().map_or(self.blocks.len(), |i| i + 1);
        let table = self.block(Kind::Table, "|  |  |\n| --- | --- |\n|  |  |", false, window, cx);
        let first = table.cells[0][0].0.clone();
        self.blocks.insert(at, table);
        // A line after it, to go on writing.
        if at + 1 == self.blocks.len() {
            let after = self.block(Kind::Text, "", false, window, cx);
            self.blocks.push(after);
        }
        first.update(cx, |input, cx| input.focus(window, cx));
        self.save(cx);
    }

    /// Tab and Shift+Tab go from cell to cell; past the last one comes a new row.
    fn next_cell(&mut self, i: usize, back: bool, window: &mut Window, cx: &mut Context<Self>) {
        let cells: Vec<Entity<TextareaState>> = self.blocks[i].cells.iter().flatten().map(|c| c.0.clone()).collect();
        let Some(at) = cells.iter().position(|c| c.focus_handle(cx).is_focused(window)) else { return };
        let to = if back { at.checked_sub(1) } else { Some(at + 1) };
        match to.and_then(|t| cells.get(t)) {
            Some(cell) => cell.update(cx, |input, cx| input.focus(window, cx)),
            None if !back => {
                self.grow_table(i, false, window, cx);
                let first = self.blocks[i].cells.last().expect("just added")[0].0.clone();
                first.update(cx, |input, cx| input.focus(window, cx));
            }
            None => {}
        }
    }

    /// A pasted picture goes to a file and a line of its own.
    fn paste_picture(&mut self, item: ClipboardItem, window: &mut Window, cx: &mut Context<Self>) {
        let Some(doc) = &self.doc else { return };
        let Some(image) = item.entries().iter().find_map(|e| match e {
            ClipboardEntry::Image(image) => Some(image),
            _ => None,
        }) else {
            return;
        };
        let extension = match image.format {
            ImageFormat::Jpeg => "jpg",
            ImageFormat::Gif => "gif",
            ImageFormat::Webp => "webp",
            ImageFormat::Bmp => "bmp",
            ImageFormat::Svg => "svg",
            ImageFormat::Tiff => "tiff",
            _ => "png",
        };
        let Ok(line) = store::keep_picture(&doc.path, extension, &image.bytes) else {
            self.message = Some(tr("The picture could not be saved.", "No se pudo guardar la imagen.").to_string());
            return cx.notify();
        };
        let at = self.active_index().map_or(self.blocks.len(), |i| i + 1);
        let picture = self.block(Kind::Text, &line, false, window, cx);
        self.blocks.insert(at, picture);
        let after = self.block(Kind::Text, "", false, window, cx);
        self.blocks.insert(at + 1, after);
        self.set(at + 1, "", 0, window, cx);
        self.save(cx);
    }

    /// A line that is not being written: without its signs, and pressing a link opens it.
    fn reading(&self, i: usize, text: &str, line: f32, p: &Palette, cx: &mut Context<Self>) -> Div {
        let shown = marks::shown(text);
        let highlights: Vec<_> = shown.marks.iter().map(|(r, m)| (r.clone(), style(m, p))).collect();
        let styled = StyledText::new(shown.text.clone()).with_highlights(highlights);
        let layout = styled.layout().clone();
        div().px(px(4.0)).min_h(px(line)).line_height(px(line)).cursor_text().child(styled).on_mouse_down(
            MouseButton::Left,
            cx.listener(move |this, event: &MouseDownEvent, window, cx| {
                window.prevent_default();
                let (at, on_text) = match layout.index_for_position(event.position) {
                    Ok(at) => (at, true),
                    Err(at) => (at, false),
                };
                let value = this.text(i, cx);
                let written = shown.written(at.min(shown.text.len())).min(value.len());
                if on_text && let Some(name) = marks::link_at(&value, written).map(str::to_string) {
                    return this.follow(name, window, cx);
                }
                this.set(i, &value, written, window, cx);
                cx.notify();
            }),
        )
    }

    fn table_view(&self, i: usize, p: &Palette, window: &Window, cx: &mut Context<Self>) -> Div {
        let block = &self.blocks[i];
        let inside = block.cells.iter().flatten().any(|c| c.0.focus_handle(cx).is_focused(window));
        let mut grid = div().flex().flex_col().border_t_1().border_l_1().border_color(rgb(p.line));
        for (r, row) in block.cells.iter().enumerate() {
            let mut line = div().flex().when(r == 0, |d| d.bg(rgb(p.field)).font_weight(FontWeight::SEMIBOLD));
            for (input, _) in row {
                line = line.child(div().flex_1().min_w_0().py(px(3.0)).px(px(4.0)).border_r_1().border_b_1().border_color(rgb(p.line)).child(Textarea::new(input).appearance(false).xsmall().text_size(px(14.0))));
            }
            grid = grid.child(line);
        }
        let add = |id: &'static str, label: &'static str| pill(id, label, p.field, p.text).cursor_pointer().gap(px(6.0)).flex_row_reverse().child(lucide(Lucide::Plus, 13.0));
        div()
            .py(px(4.0))
            .px(px(4.0))
            .capture_action(cx.listener(move |this, _: &IndentInline, window, cx| {
                cx.stop_propagation();
                this.next_cell(i, false, window, cx);
            }))
            .capture_action(cx.listener(move |this, _: &OutdentInline, window, cx| {
                cx.stop_propagation();
                this.next_cell(i, true, window, cx);
            }))
            .child(grid)
            .when(inside, |d| {
                d.child(
                    div()
                        .flex()
                        .gap(px(8.0))
                        .pt(px(6.0))
                        .child(add("add-row", tr("Row", "Fila")).on_click(cx.listener(move |this, _, window, cx| this.grow_table(i, false, window, cx))))
                        .child(add("add-column", tr("Column", "Columna")).on_click(cx.listener(move |this, _, window, cx| this.grow_table(i, true, window, cx)))),
                )
            })
    }

    fn text(&self, i: usize, cx: &App) -> String {
        self.blocks[i].input.read(cx).value().to_string()
    }

    fn markdown(&self, from: usize, to: usize, cx: &App) -> String {
        (from..=to).map(|i| format!("{}{}", self.blocks[i].kind.mark(), self.text(i, cx))).collect::<Vec<_>>().join("\n")
    }

    pub fn save(&mut self, cx: &mut Context<Self>) {
        let content = self.markdown(0, self.blocks.len() - 1, cx);
        if let Some(doc) = &mut self.doc {
            doc.history.record(&content, std::time::Instant::now());
            let out = store::encode(&content, doc.crlf, doc.bom);
            if let Ok(now) = std::fs::read_to_string(&doc.path)
                && now != doc.seen
                && now != out
            {
                match store::set_aside(&doc.path, &now) {
                    Ok(copy) => self.message = Some(trf!("Another program changed this note. Its version is in \"{}\".", "Otro programa cambió esta nota. Su versión quedó en «{}».", store::name(&copy))),
                    // Without a copy it is not written over.
                    Err(_) => {
                        doc.failed = true;
                        return cx.notify();
                    }
                }
            }
            doc.failed = store::write(&doc.path, &out).is_err();
            if !doc.failed {
                doc.seen = out;
            }
        }
        self.decorate(cx);
        cx.notify();
    }

    fn set(&mut self, i: usize, text: &str, at: usize, window: &mut Window, cx: &mut Context<Self>) {
        self.active = Some(self.blocks[i].input.entity_id());
        self.blocks[i].input.update(cx, |input, cx| {
            input.set_value(text.to_string(), window, cx);
            let before = &text[..at];
            let line = before.matches('\n').count() as u32;
            let column = before.rsplit('\n').next().unwrap_or("").encode_utf16().count() as u32;
            input.set_cursor_position(gpui_component::input::Position::new(line, column), window, cx);
            input.focus(window, cx);
        });
    }

    fn changed(&mut self, i: usize, window: &mut Window, cx: &mut Context<Self>) {
        if self.doc.as_ref().is_some_and(|d| d.plain) {
            return self.save(cx);
        }
        let text = self.text(i, cx);
        // Several lines pasted: a block each.
        if text.contains('\n') {
            let mut lines = text.split('\n');
            let first = lines.next().unwrap_or("");
            let (kind, first) = md::typed(self.blocks[i].kind, first).unwrap_or((self.blocks[i].kind, first));
            self.blocks[i].kind = kind;
            let first = first.to_string();
            self.set(i, &first, first.len(), window, cx);
            let mut last = i;
            for line in lines {
                let (kind, text) = md::line(line);
                last += 1;
                let block = self.block(kind, text, false, window, cx);
                self.blocks.insert(last, block);
            }
            let end = self.text(last, cx);
            self.set(last, &end, end.len(), window, cx);
        } else if let Some(before) = text.get(..self.blocks[i].input.read(cx).cursor()).filter(|b| b.ends_with("[[")) {
            // "[[" asks what to link with.
            let at = before.len() - 2;
            self.active = Some(self.blocks[i].input.entity_id());
            self.blocks[i].input.update(cx, |input, cx| input.set_selected_range(at..at + 2, cx));
            self.save(cx);
            self.link(window, cx);
            // The brackets are what will be replaced, not the words to search.
            return self.find.update(cx, |input, cx| input.set_value("", window, cx));
        } else if let Some((kind, rest)) = md::typed(self.blocks[i].kind, &text) {
            self.blocks[i].kind = kind;
            let rest = rest.to_string();
            self.set(i, &rest, 0, window, cx);
        }
        self.save(cx);
    }

    fn split(&mut self, i: usize, window: &mut Window, cx: &mut Context<Self>) {
        let text = self.text(i, cx);
        let kind = self.blocks[i].kind;
        // Enter on an empty item leaves the list.
        if text.is_empty() && kind != Kind::Text {
            self.blocks[i].kind = Kind::Text;
            return self.save(cx);
        }
        let at = self.blocks[i].input.read(cx).cursor().min(text.len());
        let (head, tail) = text.split_at(at);
        self.set(i, head, head.len(), window, cx);
        let block = self.block(kind.next(), tail, false, window, cx);
        self.blocks.insert(i + 1, block);
        self.set(i + 1, tail, 0, window, cx);
        self.save(cx);
    }

    /// Backspace with the cursor at the start of a block.
    fn back(&mut self, i: usize, window: &mut Window, cx: &mut Context<Self>) {
        if self.blocks[i].kind != Kind::Text {
            self.blocks[i].kind = Kind::Text;
        } else if i > 0 && self.blocks[i - 1].kind != Kind::Table {
            let (above, text) = (self.text(i - 1, cx), self.text(i, cx));
            self.blocks.remove(i);
            self.set(i - 1, &format!("{above}{text}"), above.len(), window, cx);
        }
        self.save(cx);
    }

    /// The arrow did not move the cursor: it is at the edge, so it goes to the next block.
    fn leave(&mut self, i: usize, down: bool, window: &mut Window, cx: &mut Context<Self>) {
        let before = self.blocks[i].input.read(cx).cursor();
        cx.defer_in(window, move |this, window, cx| {
            let Some(block) = this.blocks.get(i) else { return };
            if block.input.read(cx).cursor() != before {
                return;
            }
            let to = if down { i + 1 } else { i.wrapping_sub(1) };
            if to < this.blocks.len() && this.blocks[to].kind != Kind::Table {
                let text = this.text(to, cx);
                this.set(to, &text, if down { 0 } else { text.len() }, window, cx);
                cx.notify();
            }
        });
    }

    fn remove_chosen(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some((a, b)) = self.chosen.take() else { return };
        let (from, to) = (a.min(b), a.max(b));
        self.blocks.drain(from..=to);
        if self.blocks.is_empty() {
            let block = self.block(Kind::Text, "", false, window, cx);
            self.blocks.push(block);
        }
        let i = from.min(self.blocks.len() - 1);
        let text = self.text(i, cx);
        self.set(i, &text, 0, window, cx);
        self.save(cx);
    }

    pub fn keys(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let Some((a, b)) = self.chosen else {
            let sign = match event.keystroke.key.as_str() {
                "b" => Sign::Bold,
                "i" => Sign::Italic,
                "u" => Sign::Underline,
                _ => return,
            };
            if event.keystroke.modifiers.control && self.doc.as_ref().is_some_and(|d| !d.plain) {
                self.sign(sign, window, cx);
                cx.stop_propagation();
            }
            return;
        };
        let (from, to) = (a.min(b), a.max(b));
        let ctrl = event.keystroke.modifiers.control;
        match event.keystroke.key.as_str() {
            "c" if ctrl => cx.write_to_clipboard(ClipboardItem::new_string(self.markdown(from, to, cx))),
            "x" if ctrl => {
                cx.write_to_clipboard(ClipboardItem::new_string(self.markdown(from, to, cx)));
                self.remove_chosen(window, cx);
            }
            "a" if ctrl => self.chosen = Some((0, self.blocks.len() - 1)),
            "backspace" | "delete" => self.remove_chosen(window, cx),
            "escape" => self.chosen = None,
            _ => return,
        }
        cx.stop_propagation();
        cx.notify();
    }

    pub fn row(&self, i: usize, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = theme::palette(self.dark);
        let block = &self.blocks[i];
        let chosen = self.chosen.is_some_and(|(a, b)| (a.min(b)..=a.max(b)).contains(&i));
        let size = text_size(block.kind);
        let above = match block.kind {
            Kind::Title(1) => 14.0,
            Kind::Title(2) => 10.0,
            Kind::Title(_) => 6.0,
            _ => 0.0,
        };
        let done = block.kind == Kind::Todo(true);
        let plain = self.doc.as_ref().is_some_and(|d| d.plain);
        // Signs show only in the line being written.
        let raw = plain || self.active == Some(block.input.entity_id());
        let value = self.text(i, cx);
        let picture = (!plain).then(|| md::picture(&value)).flatten().and_then(|file| Some(self.doc.as_ref()?.path.parent()?.join(file)));
        let body = match (block.kind, raw) {
            (Kind::Table, _) => self.table_view(i, &p, window, cx),
            // Empty lines keep their field, so that they can be pressed.
            (_, false) if !value.is_empty() && picture.is_none() => self.reading(i, &value, line_height(block.kind), &p, cx),
            (_, false) if picture.is_some() => div(),
            _ => div().child(Textarea::new(&self.blocks[i].input).appearance(false).xsmall().text_size(px(text_size(block.kind))).line_height(px(line_height(block.kind)))),
        };
        let color = if done || block.kind == Kind::Quote { p.dim } else { p.text };
        let line = line_height(block.kind);
        let mark = |child: gpui::AnyElement| div().flex_none().w(px(26.0)).h(px(line)).flex().items_center().justify_center().child(child);

        div()
            .id(("block", i))
            .flex()
            .items_start()
            .mt(px(above))
            .py(px(1.0))
            .rounded(px(theme::round(8.0)))
            .when(chosen, |d| d.bg(rgb(p.selected)))
            .capture_action(cx.listener(move |this, _: &Paste, window, cx| {
                // Text goes on to the field; a picture is taken here.
                if let Some(item) = cx.read_from_clipboard().filter(|c| c.entries().iter().any(|e| matches!(e, ClipboardEntry::Image(_)))) {
                    cx.stop_propagation();
                    this.paste_picture(item, window, cx);
                }
            }))
            .on_action(cx.listener(move |this, _: &Backspace, window, cx| this.back(i, window, cx)))
            .capture_action(cx.listener(move |this, _: &MoveUp, window, cx| this.leave(i, false, window, cx)))
            .capture_action(cx.listener(move |this, _: &MoveDown, window, cx| this.leave(i, true, window, cx)))
            .capture_any_mouse_down(cx.listener(move |this, event: &MouseDownEvent, window, cx| {
                // Our own menu instead of the library's. The selection stays as it is.
                if event.button == MouseButton::Right && this.doc.as_ref().is_some_and(|d| !d.plain) {
                    cx.stop_propagation();
                    this.menu = Some(Menu { line: i, at: event.position, since: std::time::Instant::now(), closing: false });
                    this.blocks[i].input.update(cx, |input, cx| input.focus(window, cx));
                    this.active = Some(this.blocks[i].input.entity_id());
                    return cx.notify();
                }
                if event.button == MouseButton::Left {
                    if event.modifiers.control {
                        cx.defer_in(window, move |this, window, cx| this.follow_at_cursor(i, window, cx));
                    }
                    this.pressed = Some(i);
                    this.chosen = None;
                    cx.notify();
                }
            }))
            .on_mouse_move(cx.listener(move |this, event: &MouseMoveEvent, window, cx| {
                let Some(from) = this.pressed else { return };
                if event.pressed_button != Some(MouseButton::Left) {
                    this.pressed = None;
                } else if from != i || this.chosen.is_some() {
                    this.chosen = Some((from, i));
                    window.focus(&this.focus, cx);
                    cx.notify();
                }
            }))
            .map(|d| match block.kind {
                Kind::Bullet => d.child(mark(div().size(px(6.0)).rounded_full().bg(rgb(p.text)).into_any_element())),
                Kind::Todo(on) => d.child(mark(
                    div()
                        .id(("todo", i))
                        .role(Role::CheckBox)
                        .aria_label(tr("Done", "Hecho"))
                        .size(px(17.0))
                        .flex()
                        .items_center()
                        .justify_center()
                        .rounded(px(theme::round(5.0)))
                        .border_1()
                        .border_color(rgb(if on { p.accent } else { p.dim }))
                        .cursor_pointer()
                        .when(on, |d| d.bg(rgb(p.accent)).text_color(rgb(p.on_accent)).child(lucide(Lucide::Check, 12.0)))
                        .when(!on, |d| d.hover(move |s| s.bg(rgb(p.hover))))
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.blocks[i].kind = Kind::Todo(!on);
                            this.save(cx);
                        }))
                        .into_any_element(),
                )),
                Kind::Quote => d.child(mark(div().w(px(3.0)).h_full().rounded_full().bg(rgb(p.accent_text)).into_any_element())),
                _ => d,
            })
            .child(
                body.flex_1()
                    .relative()
                    .min_w_0()
                    .text_size(px(size))
                    .text_color(rgb(color))
                    .when(matches!(block.kind, Kind::Title(_)), |d| d.font_weight(FontWeight::SEMIBOLD))
                    .when(done, |d| d.line_through())
                    .when_some(picture, |d, file| {
                        let pressed = img(file).max_w_full().max_h(px(480.0)).rounded(px(theme::round(8.0)));
                        d.child(div().py(px(4.0)).px(px(4.0)).child(pressed).on_mouse_down(MouseButton::Left, cx.listener(move |this, _, window, cx| {
                            window.prevent_default();
                            let value = this.text(i, cx);
                            this.set(i, &value, value.len(), window, cx);
                            cx.notify();
                        })))
                    })
                    // Just past the caret, which sits where the text starts.
                    .when(self.blocks.len() == 1 && block.input.focus_handle(cx).is_focused(window) && self.text(i, cx).is_empty(), |d| {
                        d.child(div().absolute().top_0().left(px(7.0)).text_color(rgb(p.dim)).child(tr("Write something", "Escribir algo")))
                    }),
            )
    }
}
