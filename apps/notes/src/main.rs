//! Talis Notes: notes in markdown or plain text, as ordinary files.
#![windows_subsystem = "windows"]

mod editor;
mod format;
mod graph;
mod history;
mod home;
#[cfg(windows)]
mod install;
#[cfg(not(windows))]
#[path = "install_linux.rs"]
mod install;
mod marks;
mod md;
mod motion;
#[cfg(not(windows))]
mod single;
mod store;

use talis_shared::window::WindowArea as _;
use std::{path::PathBuf, time::Instant};

use gpui::{
    App, Bounds, Context, Entity, EntityId, Role, FocusHandle, MouseButton, PathPromptOptions, Subscription, TitlebarOptions, Window,
    WindowBounds, WindowControlArea, WindowOptions, div, prelude::*, px, rgb, size,
};
use gpui_component::{
    Root,
    input::{Escape, InputEvent, InputState, Redo, Undo},
};
use lucide_icons::Icon as Lucide;
use talis_shared::{
    controls::icon_button,
    picker::{ColorPicker, Picked},
    i18n::{tr, trf},
    modal::{pill, popup, question},
    recycle::recycle,
    setup, theme, update,
};
#[cfg(windows)]
use windows::{
    Win32::UI::WindowsAndMessaging::{FindWindowW, IsIconic, SW_RESTORE, SetForegroundWindow, ShowWindow},
    core::{HSTRING, PCWSTR},
};

use editor::Block;
use md::Kind;

const TITLE: &str = "Talis Notes";
const RELEASES: update::Source = update::Source { app: "notes", asset: if cfg!(windows) { "TalisNotes-Setup.exe" } else { "TalisNotes-linux-x86_64" }, version: env!("CARGO_PKG_VERSION") };
/// Above this a markdown file is edited as plain text: a field for each line would be too heavy.
const MOST_BLOCKS: usize = 2000;

/// The note on screen.
struct Doc {
    path: PathBuf,
    plain: bool,
    crlf: bool,
    bom: bool,
    /// The last save did not work.
    failed: bool,
    /// The notes with a link to this one.
    linked: Vec<PathBuf>,
    /// The file as it was last read or written here, to notice another program's changes.
    seen: String,
    history: history::History,
}

/// The confirmation before deleting.
struct Asking {
    path: PathBuf,
    since: Instant,
    closing: bool,
}

struct Notes {
    state: store::State,
    doc: Option<Doc>,
    blocks: Vec<Block>,
    /// Whole blocks chosen by dragging across them: where it began and where it is.
    chosen: Option<(usize, usize)>,
    pressed: Option<usize>,
    search: Entity<InputState>,
    name: Entity<InputState>,
    asking: Option<Asking>,
    message: Option<String>,
    /// The line being written, which the bar acts on.
    active: Option<EntityId>,
    /// The right click menu: of which line and where.
    menu: Option<format::Menu>,
    picker: Option<format::Picker>,
    /// Counts the notes opened, so that each one comes in.
    opened: usize,
    /// The tab just added, the one going away and the note being deleted.
    added: Option<(PathBuf, Instant)>,
    closing_tab: Option<(PathBuf, Instant)>,
    leaving: Option<(PathBuf, Instant)>,
    find: Entity<InputState>,
    graph: Option<graph::Graph>,
    /// A version that can be installed.
    newer: Option<update::Release>,
    /// The color of one's own.
    own: Entity<ColorPicker>,
    focus: FocusHandle,
    dark: bool,
    _events: Vec<Subscription>,
}

impl Notes {
    fn new(dark: bool, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let search = cx.new(|cx| InputState::new(window, cx).placeholder(tr("Search notes", "Buscar notas")));
        let name = cx.new(|cx| InputState::new(window, cx));
        let find = cx.new(|cx| InputState::new(window, cx).placeholder(tr("Search notes", "Buscar notas")));
        let own = cx.new(|cx| ColorPicker::new(window, cx));
        let events = vec![
            cx.subscribe_in(&own, window, |this, _, Picked(color), window, cx| this.paint(Some(*color), window, cx)),
            cx.subscribe_in(&find, window, |this, _, event: &InputEvent, window, cx| {
                if matches!(event, InputEvent::PressEnter { .. }) {
                    this.accept_link(window, cx);
                }
                cx.notify();
            }),
            cx.subscribe_in(&search, window, |_, _, _: &InputEvent, _, cx| cx.notify()),
            cx.subscribe_in(&name, window, |this, _, event: &InputEvent, window, cx| {
                if matches!(event, InputEvent::Blur | InputEvent::PressEnter { .. }) {
                    this.rename(window, cx);
                }
            }),
        ];
        let mut notes = Notes {
            state: store::State::load(),
            doc: None,
            blocks: Vec::new(),
            chosen: None,
            pressed: None,
            search,
            name,
            asking: None,
            message: None,
            active: None,
            menu: None,
            picker: None,
            opened: 0,
            added: None,
            closing_tab: None,
            leaving: None,
            find,
            graph: None,
            newer: None,
            own,
            focus: cx.focus_handle(),
            dark,
            _events: events,
        };
        // Back to the window: the file may have changed, or another one may be asked for.
        let activation = cx.observe_window_activation(window, |this, window, cx| {
            if window.is_window_active() {
                this.look_again(window, cx);
            }
        });
        notes._events.push(activation);
        // A development copy has nothing to update.
        if install::running_installed() {
            let found = cx.background_executor().spawn(async { update::latest(&RELEASES).ok().flatten() });
            cx.spawn(async move |this, cx| {
                let found = found.await;
                let _ = this.update(cx, |this, cx| {
                    this.newer = found;
                    cx.notify();
                });
            })
            .detach();
        }
        // A file asked for by name (a double click) goes before the one left open.
        if let Some(path) = asked().or_else(|| notes.state.open.clone()) {
            notes.open(path, window, cx);
        }
        notes
    }

    fn open(&mut self, path: PathBuf, window: &mut Window, cx: &mut Context<Self>) {
        let Ok(read) = store::read(&path) else {
            self.message = Some(trf!("\"{}\" could not be opened as text.", "No se pudo abrir «{}» como texto.", store::name(&path)));
            self.state.open = None;
            self.state.save();
            return cx.notify();
        };
        let plain = !store::is_markdown(&path) || read.text.split('\n').count() > MOST_BLOCKS;
        self.doc = None;
        self.blocks = match plain {
            true => vec![self.block(Kind::Text, &read.text, true, window, cx)],
            false => md::blocks(&read.text).into_iter().map(|(kind, text)| self.block(kind, &text, false, window, cx)).collect(),
        };
        (self.chosen, self.pressed, self.message, self.menu, self.picker, self.active) = (None, None, None, None, None, None);
        self.name.update(cx, |input, cx| input.set_value(store::name(&path), window, cx));
        if !path.starts_with(store::folder()) && !self.state.known.contains(&path) {
            self.state.known.push(path.clone());
        }
        self.graph = None;
        self.state.open = Some(path.clone());
        if !self.state.tabs.contains(&path) {
            self.state.tabs.push(path.clone());
            self.added = Some((path.clone(), Instant::now()));
        }
        self.opened += 1;
        self.state.save();
        let linked = format::linking(&self.state, &path);
        let seen = store::encode(&read.text, read.crlf, read.bom);
        let history = history::History::new(read.text.clone());
        self.doc = Some(Doc { path, plain, crlf: read.crlf, bom: read.bom, failed: false, linked, seen, history });
        self.decorate(cx);
        if let Some(first) = self.blocks.first() {
            self.active = Some(first.input.entity_id());
            first.input.update(cx, |input, cx| input.focus(window, cx));
        }
        cx.notify();
    }

    /// Another program's changes are taken, and so is a file sent by a second copy of this one.
    fn look_again(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let sent = store::data().join("open.txt");
        if let Ok(path) = std::fs::read_to_string(&sent) {
            let _ = std::fs::remove_file(&sent);
            self.rename(window, cx);
            return self.open(PathBuf::from(path), window, cx);
        }
        let Some(doc) = &self.doc else { return cx.notify() };
        match std::fs::read_to_string(&doc.path) {
            Ok(now) if now != doc.seen => self.open(doc.path.clone(), window, cx),
            _ => cx.notify(),
        }
    }

    /// Ctrl+Z and Ctrl+Y over the whole note.
    fn travel(&mut self, back: bool, window: &mut Window, cx: &mut Context<Self>) {
        let Some(doc) = &mut self.doc else { return };
        let step = if back { doc.history.undo() } else { doc.history.redo() };
        let Some(text) = step.map(str::to_string) else { return };
        let at = self.active_index().unwrap_or(0);
        self.build(&text, window, cx);
        let at = at.min(self.blocks.len() - 1);
        self.active = Some(self.blocks[at].input.entity_id());
        self.blocks[at].input.update(cx, |input, cx| input.focus(window, cx));
        self.save(cx);
    }

    /// The lines of a note, as they are edited.
    fn build(&mut self, text: &str, window: &mut Window, cx: &mut Context<Self>) {
        let plain = self.doc.as_ref().is_some_and(|d| d.plain);
        self.blocks = match plain {
            true => vec![self.block(Kind::Text, text, true, window, cx)],
            false => md::blocks(text).into_iter().map(|(kind, text)| self.block(kind, &text, false, window, cx)).collect(),
        };
        (self.chosen, self.pressed) = (None, None);
    }

    /// The installer closes this window and opens the new one; everything is saved as it is written.
    fn update(&mut self, cx: &mut Context<Self>) {
        let Some(release) = self.newer.take() else { return };
        let done = cx.background_executor().spawn(async move { update::apply(&release, |_| {}) });
        cx.spawn(async move |this, cx| {
            if let Err(e) = done.await {
                let _ = this.update(cx, |this, cx| {
                    this.message = Some(e.to_string());
                    cx.notify();
                });
            }
        })
        .detach();
        cx.notify();
    }

    fn today(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let date = local_date();
        match store::daily(&store::folder(), &date) {
            Ok(path) => self.open(path, window, cx),
            Err(_) => {
                self.message = Some(tr("The note could not be created.", "No se pudo crear la nota.").to_string());
                cx.notify();
            }
        }
    }

    fn close(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.rename(window, cx);
        self.doc = None;
        self.blocks.clear();
        self.state.open = None;
        self.state.save();
        window.focus(&self.focus, cx);
        cx.notify();
    }

    /// Takes a note off the tabs; if it was on screen, its neighbor comes.
    /// Closes a tab: the next one shows at once, while this one narrows.
    fn leave_tab(&mut self, mut path: PathBuf, window: &mut Window, cx: &mut Context<Self>) {
        let Some(at) = self.state.tabs.iter().position(|p| *p == path) else { return };
        if self.doc.as_ref().is_some_and(|d| d.path == path) {
            // With no other tab it goes back home, with that view's own entrance.
            if self.state.tabs.len() == 1 {
                return self.close_tab(path, window, cx);
            }
            self.rename(window, cx);
            path = self.state.tabs[at].clone();
            let next = self.state.tabs[if at + 1 < self.state.tabs.len() { at + 1 } else { at - 1 }].clone();
            self.doc = None;
            self.open(next, window, cx);
        }
        self.closing_tab = Some((path, Instant::now()));
        cx.notify();
    }

    fn close_tab(&mut self, path: PathBuf, window: &mut Window, cx: &mut Context<Self>) {
        let Some(at) = self.state.tabs.iter().position(|p| *p == path) else { return };
        let on_screen = self.doc.as_ref().is_some_and(|d| d.path == path);
        if on_screen {
            self.rename(window, cx);
        }
        // Renaming may have changed it, in place.
        self.state.tabs.remove(at.min(self.state.tabs.len() - 1));
        if on_screen {
            match self.state.tabs.get(at.min(self.state.tabs.len().saturating_sub(1))).cloned() {
                Some(next) => {
                    self.doc = None;
                    self.open(next, window, cx);
                }
                None => self.close(window, cx),
            }
        }
        self.state.save();
        cx.notify();
    }

    fn create(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        match store::create(&store::folder(), tr("Note", "Nota"), self.state.plain) {
            Ok(path) => self.open(path, window, cx),
            Err(_) => {
                self.message = Some(tr("The note could not be created.", "No se pudo crear la nota.").to_string());
                cx.notify();
            }
        }
    }

    fn pick(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let chosen = cx.prompt_for_paths(PathPromptOptions { files: true, directories: false, multiple: false, prompt: None });
        cx.spawn_in(window, async move |this, cx| {
            if let Ok(Ok(Some(paths))) = chosen.await
                && let Some(path) = paths.into_iter().next()
            {
                let _ = this.update_in(cx, |this, window, cx| this.open(path, window, cx));
            }
        })
        .detach();
    }

    /// Takes the name written over the note to its file.
    fn rename(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(doc) = &mut self.doc else { return };
        if let Some(to) = store::rename(&doc.path, &self.name.read(cx).value()) {
            // The links to it follow.
            for other in format::linking(&self.state, &doc.path) {
                if let Ok(read) = store::read(&other)
                    && let Some(text) = marks::relink(&read.text, &store::name(&doc.path), &store::name(&to))
                {
                    let _ = store::write(&other, &store::encode(&text, read.crlf, read.bom));
                }
            }
            self.state.moved(&doc.path, Some(&to));
            self.state.save();
            doc.path = to;
        }
        // A name that could not be used goes back to the one it has.
        let current = store::name(&doc.path);
        if self.name.read(cx).value() != current {
            self.name.update(cx, |input, cx| input.set_value(current, window, cx));
        }
        cx.notify();
    }

    /// The font the note is seen in; the file knows nothing of it.
    fn font(&self) -> gpui::SharedString {
        match format::FONTS.iter().find(|f| **f == self.state.font && **f != "Inter") {
            Some(font) => (*font).into(),
            None => theme::font(),
        }
    }

    fn ask(&mut self, path: PathBuf, cx: &mut Context<Self>) {
        self.asking = Some(Asking { path, since: Instant::now(), closing: false });
        cx.notify();
    }

    fn answer(&mut self, yes: bool, cx: &mut Context<Self>) {
        let Some(asking) = self.asking.as_mut().filter(|a| !a.closing) else { return };
        (asking.closing, asking.since) = (true, Instant::now());
        if yes {
            let path = asking.path.clone();
            // One still on its way out goes now.
            self.remove_left();
            self.leaving = Some((path, Instant::now()));
        }
        cx.notify();
    }

    fn remove_left(&mut self) {
        if let Some((path, _)) = self.leaving.take()
            && recycle(&path)
        {
            self.state.moved(&path, None);
            self.state.save();
        }
    }

    /// What finished leaving is taken away.
    fn finish(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.leaving.as_ref().is_some_and(|(_, since)| motion::along(*since, motion::ITEM, window) >= 1.0) {
            self.remove_left();
        }
        if let Some((path, since)) = self.closing_tab.clone()
            && motion::along(since, motion::ITEM, window) >= 1.0
        {
            self.closing_tab = None;
            self.close_tab(path, window, cx);
        }
    }

    fn confirmation(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Option<gpui::Stateful<gpui::Div>> {
        let p = theme::palette(self.dark);
        let asking = self.asking.as_ref()?;
        let rise = if theme::animations_enabled() { 0.26 } else { 0.0 };
        let t = if rise == 0.0 { 1.0 } else { (asking.since.elapsed().as_secs_f32() / rise).min(1.0) };
        let closing = asking.closing;
        if closing && t >= 1.0 {
            self.asking = None;
            return None;
        }
        if t < 1.0 {
            window.request_animation_frame();
        }
        let what = trf!("Move \"{}\" to the recycle bin?", "¿Mover «{}» a la papelera?", store::name(&asking.path));
        let cancel = pill("cancel-delete", tr("Cancel", "Cancelar"), p.field, p.text).cursor_pointer().on_click(cx.listener(|this, _, _, cx| this.answer(false, cx)));
        let accept = pill("accept-delete", tr("OK", "Aceptar"), p.accent, p.on_accent).cursor_pointer().on_click(cx.listener(|this, _, _, cx| this.answer(true, cx)));
        let note = tr("On drives without a recycle bin (USB or network) it may be deleted permanently.", "En discos sin papelera (USB o red) puede borrarse para siempre.");
        let panel = question(tr("Delete", "Eliminar"), what, note, cancel, accept, &p);
        let (opening, closing) = if closing { (1.0, Some(t)) } else { (t, None) };
        let (veil, panel) = popup("veil", 420.0, opening, closing, &p, panel);
        Some(veil.on_mouse_down(MouseButton::Left, cx.listener(|this, _, _, cx| this.answer(false, cx))).child(panel))
    }

    fn title_bar(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = theme::palette(self.dark);
        let drag = || div().flex_1().h_full().min_w(px(40.0)).window_area(WindowControlArea::Drag);
        let bar = div().flex().flex_none().items_center().h(px(44.0));
        let bar = match &self.doc {
            _ if self.graph.is_some() => bar.pl(px(8.0)).child(icon_button("leave-graph", Lucide::ArrowLeft, tr("Back", "Volver"), false, &p).on_click(cx.listener(|this, _, _, cx| {
                this.graph = None;
                cx.notify();
            }))),
            None => bar,
            Some(doc) => {
                let pinned = self.state.pinned.contains(&doc.path);
                let path = doc.path.clone();
                let mut tabs = div().flex().flex_shrink(1.0).min_w_0().items_center().gap(px(4.0));
                for (i, tab) in self.state.tabs.iter().enumerate() {
                    let on = *tab == doc.path;
                    let (go, gone) = (tab.clone(), tab.clone());
                    let close = icon_button(("close-tab", i), Lucide::X, tr("Close tab", "Cerrar pestaña"), false, &p).size(px(22.0)).on_click(cx.listener(move |this, _, window, cx| {
                        cx.stop_propagation();
                        // Another one still closing goes now.
                        if let Some((path, _)) = this.closing_tab.take() {
                            this.close_tab(path, window, cx);
                        }
                        this.leave_tab(gone.clone(), window, cx);
                    }));
                    let going = self.closing_tab.as_ref().filter(|c| c.0 == *tab).map(|c| 1.0 - motion::ease(motion::along(c.1, motion::ITEM, window)));
                    let coming = self.added.as_ref().filter(|c| c.0 == *tab).map(|c| motion::ease(motion::along(c.1, motion::ITEM, window)));
                    let shown = going.or(coming).unwrap_or(1.0);
                    let face = div().id(("tab", i)).flex().items_center().overflow_hidden().opacity(shown).w(px(200.0 * shown)).min_w_0().flex_shrink(1.0).h(px(30.0)).pr(px(4.0 * shown)).mr(px(-4.0 * (1.0 - shown))).rounded(px(theme::round(8.0)));
                    tabs = tabs.child(match on {
                        // The one on screen is where its name is changed.
                        true => face.bg(rgb(p.field)).child(div().flex_1().min_w_0().child(talis_shared::controls::field(&self.name))).child(close),
                        false => face
                            .role(Role::Button)
                            .aria_label(store::name(tab))
                            .pl(px(12.0))
                            .text_color(rgb(p.dim))
                            .cursor_pointer()
                            .hover(|s| s.bg(rgb(p.hover)))
                            .child(div().flex_1().min_w_0().truncate().child(store::name(tab)))
                            .child(close)
                            .on_click(cx.listener(move |this, _, window, cx| {
                                this.rename(window, cx);
                                this.open(go.clone(), window, cx);
                            })),
                    });
                }
                bar.pl(px(8.0))
                    .gap(px(4.0))
                    .child(icon_button("back", Lucide::ArrowLeft, tr("All notes", "Todas las notas"), false, &p).on_click(cx.listener(|this, _, window, cx| this.close(window, cx))))
                    .child(tabs)
                    .child(icon_button("new-tab", Lucide::Plus, tr("New note", "Nueva nota"), false, &p).on_click(cx.listener(|this, _, window, cx| {
                        this.rename(window, cx);
                        this.create(window, cx);
                    })))
                    .child(
                        icon_button("pin-open", if pinned { Lucide::PinOff } else { Lucide::Pin }, if pinned { tr("Unpin", "Desfijar") } else { tr("Pin", "Fijar") }, false, &p)
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.state.toggle_pin(&path);
                                this.state.save();
                                cx.notify();
                            })),
                    )
                    .child(icon_button("local-graph", Lucide::Waypoints, tr("Graph of this note", "Grafo de esta nota"), false, &p).on_click(cx.listener(|this, _, _, cx| {
                        let around = this.doc.as_ref().map(|d| d.path.clone());
                        this.show_graph(around, cx);
                    })))
                    .when(doc.failed, |d| d.child(div().pl(px(8.0)).text_size(px(12.0)).text_color(rgb(p.danger)).child(tr("Could not be saved", "No se pudo guardar"))))
            }
        };
        let update = self.newer.as_ref().map(|release| {
            let label = trf!("Update to {}", "Actualizar a {}", release.version);
            div()
                .id("update")
                .role(Role::Button)
                .flex()
                .flex_none()
                .items_center()
                .h(px(30.0))
                .px(px(12.0))
                .mr(px(8.0))
                .rounded(px(theme::round(8.0)))
                .bg(rgb(p.accent))
                .text_color(rgb(p.on_accent))
                .cursor_pointer()
                .hover(|s| s.opacity(0.85))
                .child(label)
                .on_click(cx.listener(|this, _, _, cx| this.update(cx)))
        });
        bar.child(drag()).children(update).child(talis_shared::window::buttons(window, &p))
    }
}

impl Render for Notes {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.finish(window, cx);
        let p = theme::palette(self.dark);
        let body = match &self.doc {
            _ if self.graph.is_some() => self.graph_view(&p, window, cx).into_any_element(),
            None => self.home(window, &p, cx).into_any_element(),
            Some(_) => {
                let mut rows = Vec::new();
                for i in 0..self.blocks.len() {
                    rows.push(self.row(i, window, cx).into_any_element());
                }
                let bar = self.doc.as_ref().is_some_and(|d| !d.plain).then(|| self.toolbar(&p, window, cx));
                let linked = self.linked_here(&p, cx);
                let message = self.message.clone().map(|m| div().flex_none().px(px(16.0)).py(px(6.0)).text_size(px(12.0)).text_color(rgb(p.danger)).child(m));
                let note = div()
                    .id("note")
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .py(px(24.0))
                    .child(div().w_full().pl(px(36.0)).pr(px(4.0)).font_family(self.font()).children(rows).children(linked));
                div().flex_1().min_h_0().flex().flex_col().children(bar).children(message).child(note).into_any_element()
            }
        };
        let (view, number) = match (&self.graph, &self.doc) {
            (Some(_), _) => ("graph", 0),
            (None, None) => ("home", 0),
            (None, Some(_)) => ("note", self.opened),
        };
        let body = motion::enter(div().flex_1().min_h_0().flex().flex_col().child(body), (view, number), motion::VIEW, |d, t| d.opacity(t).pt(px(8.0 * (1.0 - t))));
        let confirmation = self.confirmation(window, cx);
        let picker = self.search_to_link(&p, window, cx);
        let menu = self.menu(&p, window, cx);
        let root = div()
            .size_full()
            .relative()
            .flex()
            .flex_col()
            .bg(rgb(p.surface))
            .text_color(rgb(p.text))
            .font_family(theme::font())
            .track_focus(&self.focus)
            .on_key_down(cx.listener(Self::keys))
            // Before the line's own undo, which does not reach the other lines.
            .capture_action(cx.listener(|this, _: &Undo, window, cx| {
                if this.doc.is_some() {
                    cx.stop_propagation();
                    this.travel(true, window, cx);
                }
            }))
            .capture_action(cx.listener(|this, _: &Redo, window, cx| {
                if this.doc.is_some() {
                    cx.stop_propagation();
                    this.travel(false, window, cx);
                }
            }))
            .capture_action(cx.listener(|this, _: &Escape, _, cx| {
                if this.picker.is_some() {
                    this.close_picker(cx);
                    cx.stop_propagation();
                }
            }))
            .on_mouse_up(MouseButton::Left, cx.listener(|this, _, _, _| this.pressed = None))
            .child(self.title_bar(window, cx))
            .child(body)
            .children(confirmation)
            .children(picker)
            .children(menu);
        root
    }
}

/// The file given on the command line, as when a note is double clicked.
fn asked() -> Option<PathBuf> {
    std::env::args_os().skip(1).map(PathBuf::from).find(|p| p.is_file()).and_then(|p| std::path::absolute(p).ok())
}

/// Today, as "2026-12-21".
#[cfg(windows)]
fn local_date() -> String {
    let now = unsafe { windows::Win32::System::SystemInformation::GetLocalTime() };
    format!("{:04}-{:02}-{:02}", now.wYear, now.wMonth, now.wDay)
}

#[cfg(not(windows))]
fn local_date() -> String {
    let (mut now, mut parts) = (0 as libc::time_t, unsafe { std::mem::zeroed::<libc::tm>() });
    unsafe {
        libc::time(&mut now);
        libc::localtime_r(&now, &mut parts);
    }
    format!("{:04}-{:02}-{:02}", parts.tm_year + 1900, parts.tm_mon + 1, parts.tm_mday)
}

/// What the next copies say to the first one, on Linux.
#[cfg(not(windows))]
static WAKE: std::sync::Mutex<Option<async_channel::Receiver<single::Message>>> = std::sync::Mutex::new(None);

/// Two windows would write over each other: the first one comes forward and gets the file asked for.
#[cfg(not(windows))]
fn already_open() -> bool {
    match single::claim() {
        Err(()) => {
            if let Some(path) = asked() {
                let _ = std::fs::create_dir_all(store::data());
                let _ = std::fs::write(store::data().join("open.txt"), path.to_string_lossy().as_bytes());
                // Told again, now that what it has to look at is there.
                single::tell("raise");
            }
            true
        }
        Ok(receiver) => {
            *WAKE.lock().unwrap() = receiver;
            false
        }
    }
}

/// Two windows would write over each other: the one already open comes forward.
#[cfg(windows)]
fn already_open() -> bool {
    unsafe {
        let Ok(window) = FindWindowW(PCWSTR::null(), &HSTRING::from(TITLE)) else { return false };
        // Left where the open one looks when it comes forward.
        if let Some(path) = asked() {
            let _ = std::fs::create_dir_all(store::data());
            let _ = std::fs::write(store::data().join("open.txt"), path.to_string_lossy().as_bytes());
        }
        if IsIconic(window).as_bool() {
            let _ = ShowWindow(window, SW_RESTORE);
        }
        let _ = SetForegroundWindow(window);
        true
    }
}

fn main() {
    talis_shared::gpu::lean_vulkan();
    let done = |result: std::io::Result<()>| std::process::exit(i32::from(result.is_err()));
    match std::env::args().nth(1).as_deref() {
        Some("--install") => done(install::install(true)),
        #[cfg(not(windows))]
        Some("--setup") => return setup::run(install::product()),
        // The same options as the installer, as switches inside the program.
        Some("--settings") => return setup::manage(install::product()),
        Some("--update") => done(install::update()),
        Some("--uninstall") => done(install::uninstall()),
        // Opened by hand as TalisNotes-Setup.exe: it is the installer.
        #[cfg(windows)]
        None if std::env::current_exe().is_ok_and(|e| e.to_string_lossy().to_lowercase().ends_with("setup.exe")) => return setup::run(install::product()),
        _ => {}
    }
    if already_open() {
        return;
    }
    let _ = theme::load_look();
    gpui_platform::application().with_assets(gpui_kit_assets::Assets).run(|cx: &mut App| {
        gpui_component::init(cx);
        theme::load_fonts(cx);
        talis_shared::memory::give_back_when_minimized();
        let options = WindowOptions {
            window_decorations: talis_shared::window::decorations(),
            #[cfg(not(windows))]
            app_id: Some("talis-notes".into()),
            window_bounds: Some(WindowBounds::Windowed(Bounds::centered(None, size(px(860.0), px(720.0)), cx))),
            window_min_size: Some(size(px(640.0), px(360.0))),
            titlebar: Some(TitlebarOptions { title: Some(TITLE.into()), appears_transparent: true, ..Default::default() }),
            ..Default::default()
        };
        let opened = cx.open_window(options, |window, cx| {
            let dark = matches!(window.appearance(), gpui::WindowAppearance::Dark | gpui::WindowAppearance::VibrantDark);
            theme::apply(dark, window, cx);
            let view = cx.new(|cx| Notes::new(dark, window, cx));
            cx.new(|cx| Root::new(view, window, cx))
        });
        #[cfg(not(windows))]
        match WAKE.lock().unwrap().take() {
            Some(wake) => cx
                .spawn(async move |cx| {
                    let Ok(handle) = opened.await else { return };
                    while let Ok(message) = wake.recv().await {
                        match message {
                            single::Message::Raise => drop(handle.update(cx, |_, window, _| window.activate_window())),
                            single::Message::Quit => drop(cx.update(|cx| cx.quit())),
                        }
                    }
                })
                .detach(),
            None => opened.detach(),
        }
        #[cfg(windows)]
        opened.detach();
        #[cfg(not(windows))]
        cx.on_app_quit(|_| async { single::release() }).detach();
        cx.on_window_closed(|cx, _| cx.quit()).detach();
        cx.activate(true);
    });
}
