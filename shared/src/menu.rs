//! The library's menus, which appear and go at once, with the movement of the rest of the suite.

use std::{cell::Cell, rc::Rc, time::Instant};

use gpui::{
    AnyElement, App, Context, DismissEvent, ElementId, Entity, Focusable as _, InteractiveElement, IntoElement, MouseButton,
    MouseDownEvent, ParentElement, Pixels, Point, RenderOnce, Styled, Subscription, ViewElement, Window, anchored, deferred, div, prelude::*, px,
};
use gpui_component::menu::PopupMenu;

use crate::controls::animated;

/// Seconds a menu takes to show or to go.
const TIME: f32 = 0.16;

/// How visible something is that started to show, or to leave, at `since`: 0 gone, 1 there. Asks for the frames.
pub fn shown(since: Instant, closing: bool, window: &mut Window) -> f32 {
    let t = if animated() { (since.elapsed().as_secs_f32() / TIME).min(1.0) } else { 1.0 };
    if t < 1.0 {
        window.request_animation_frame();
    }
    if closing { 1.0 - t * t } else { 1.0 - (1.0 - t).powi(3) }
}

/// An open menu: where, and since when it is showing or leaving.
pub struct Menu {
    pub view: Entity<PopupMenu>,
    at: Point<Pixels>,
    since: Instant,
    closing: bool,
    _dismissed: Subscription,
}

impl Menu {
    /// `dismissed` is what listens to the menu's `DismissEvent`.
    pub fn new(view: Entity<PopupMenu>, at: Point<Pixels>, dismissed: Subscription) -> Self {
        Menu { view, at, since: Instant::now(), closing: false, _dismissed: dismissed }
    }

    pub fn close(&mut self) {
        if !self.closing {
            (self.closing, self.since) = (true, Instant::now());
        }
    }

    /// The menu over everything else; None once it finished leaving.
    pub fn element(&self, window: &mut Window) -> Option<AnyElement> {
        let shown = shown(self.since, self.closing, window);
        if self.closing && shown <= 0.0 {
            return None;
        }
        let menu = div()
            .relative()
            .occlude()
            .mt(px(-6.0 * (1.0 - shown)))
            .opacity(shown)
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .child(self.view.clone())
            // On its way out it takes no more clicks: an entry must not run twice.
            .when(self.closing, |d| d.child(div().absolute().top_0().left_0().size_full().occlude()));
        Some(deferred(anchored().position(self.at).snap_to_window_with_margin(px(8.0)).child(menu)).with_priority(1).into_any_element())
    }
}

type Build = dyn Fn(PopupMenu, &mut Window, &mut Context<PopupMenu>) -> PopupMenu;

#[derive(Default)]
struct State(Option<Menu>);

thread_local! {
    /// A right press belongs to the innermost element with a menu.
    static TAKEN: Cell<bool> = const { Cell::new(false) };
}

/// An element with a right click menu.
pub struct WithMenu<E> {
    element: E,
    id: ElementId,
    build: Rc<Build>,
    occlude: bool,
}

pub trait AnimatedMenu: InteractiveElement + ParentElement + IntoElement + Sized + 'static {
    /// `id` tells this menu apart from the others around it.
    fn animated_menu(self, id: impl Into<ElementId>, build: impl Fn(PopupMenu, &mut Window, &mut Context<PopupMenu>) -> PopupMenu + 'static) -> WithMenu<Self> {
        WithMenu { element: self, id: id.into(), build: Rc::new(build), occlude: false }
    }
}

impl<E: InteractiveElement + ParentElement + IntoElement + 'static> AnimatedMenu for E {}

impl<E> WithMenu<E> {
    /// The click that closes the menu does nothing else.
    pub fn occlude(mut self) -> Self {
        self.occlude = true;
        self
    }
}

impl<E: InteractiveElement + ParentElement + IntoElement + 'static> IntoElement for WithMenu<E> {
    type Element = ViewElement<Self>;

    fn into_element(self) -> Self::Element {
        ViewElement::new(self)
    }
}

impl<E: InteractiveElement + ParentElement + IntoElement + 'static> RenderOnce for WithMenu<E> {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let state = window.use_keyed_state(self.id, cx, |_, _| State::default());
        let (menu, open) = match &state.read(cx).0 {
            Some(menu) => (menu.element(window), !menu.closing),
            None => (None, false),
        };
        // Behind an open menu nothing scrolls.
        let blocker = open.then(|| {
            let size = window.viewport_size();
            let blocker = div().w(size.width).h(size.height).on_scroll(|_, _, cx| cx.stop_propagation()).when(self.occlude, |d| d.occlude());
            deferred(anchored().position(Point::default()).child(blocker)).with_priority(1)
        });
        let build = self.build;
        self.element
            .on_mouse_down(MouseButton::Right, move |event: &MouseDownEvent, window, cx| {
                if TAKEN.replace(true) {
                    return;
                }
                let (at, previous, state, build) = (event.position, window.focused(cx), state.clone(), build.clone());
                // Once the press has reached everything: what is selected by now is what the menu is about.
                window.defer(cx, move |window, cx| {
                    TAKEN.set(false);
                    open_menu(&state, at, previous, build, window, cx);
                });
            })
            .children(blocker)
            .children(menu)
    }
}

fn open_menu(state: &Entity<State>, at: Point<Pixels>, previous: Option<gpui::FocusHandle>, build: Rc<Build>, window: &mut Window, cx: &mut App) {
    let view = PopupMenu::build(window, cx, move |menu, window, cx| build(menu, window, cx));
    if view.read(cx).is_empty() {
        return;
    }
    let owner = state.downgrade();
    let dismissed = window.subscribe(&view, cx, move |menu, _: &DismissEvent, window, cx| {
        // An entry that moved the focus elsewhere (to rename, say) keeps it there.
        if menu.focus_handle(cx).contains_focused(window, cx)
            && let Some(previous) = &previous
        {
            previous.focus(window, cx);
        }
        let _ = owner.update(cx, |state, cx| {
            if let Some(menu) = &mut state.0 {
                menu.close();
            }
            cx.notify();
        });
    });
    view.focus_handle(cx).focus(window, cx);
    state.update(cx, |state, cx| {
        state.0 = Some(Menu::new(view, at, dismissed));
        cx.notify();
    });
}
