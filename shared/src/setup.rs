//! The installer window. It knows nothing about the explorer: each program of the suite uses it by giving it a
//! `Product` (name, version, icon, options and how to install itself).

use crate::window::WindowArea as _;
use crate::i18n::{tr, trf};
use std::{io, time::Duration};

use gpui::{
    Animation, AnimationExt as _, App, Bounds, Context, Div, FocusHandle, FontWeight, KeyDownEvent, Role,
    SharedString, Stateful, TitlebarOptions, Window, WindowBounds, WindowControlArea, WindowOptions, div,
    prelude::*, px, rgb, size,
};

use crate::theme::{self, Lucide, Palette, lucide};

const WIDTH: f32 = 460.0;
const HEIGHT: f32 = 560.0;
const BAR: f32 = 260.0;

pub struct Choice {
    pub icon: Lucide,
    pub title: SharedString,
    pub detail: SharedString,
    pub on: bool,
}

/// Something to show once installed: the shortcut of what was just turned on, with a button to try it.
pub struct Tip {
    /// Only shown if this choice ended up checked.
    pub choice: usize,
    pub keys: Vec<SharedString>,
    pub text: SharedString,
    pub button: SharedString,
    pub run: fn(),
}

pub struct Product {
    pub name: &'static str,
    pub version: &'static str,
    pub icon: Lucide,
    /// A version is already installed.
    pub installed: bool,
    pub choices: Vec<Choice>,
    /// Receives which options ended up checked, in the order of `choices`. Runs off the window thread.
    pub install: fn(&[bool]) -> io::Result<()>,
    pub open: fn() -> io::Result<()>,
    pub tip: Option<Tip>,
}

#[derive(Clone, PartialEq)]
enum Stage {
    Choosing,
    Working,
    Done,
    Failed(SharedString),
}

struct Setup {
    product: Product,
    stage: Stage,
    focus: FocusHandle,
    /// The window is the settings of an installed program: each switch applies as it is pressed.
    manage: bool,
    /// What went wrong with the last switch.
    problem: Option<SharedString>,
}

/// The installer: choose, and install.
pub fn run(product: Product) {
    open(product, false);
}

/// The options of a program already installed, as switches that apply at once: the same choices the installer asked,
/// kept where the program itself can reach them.
pub fn manage(product: Product) {
    open(product, true);
}

fn open(product: Product, manage: bool) {
    let rows = product.choices.len();
    // Room for the rows beyond the three that fit in the base height. On Linux the descriptions take two lines, and
    // the height is what the pieces add up to (head, rows, note, button) with some air.
    let height = if cfg!(windows) { HEIGHT + 80.0 * rows.saturating_sub(3) as f32 } else { 400.0 + 84.0 * rows as f32 };
    // Without the step of installing, the window is shorter.
    let height = if manage { height - 60.0 } else { height };
    gpui_platform::application().with_assets(gpui_kit_assets::Assets).run(move |cx: &mut App| {
        theme::load_fonts(cx);
        let options = WindowOptions {
            window_decorations: crate::window::decorations(),
            #[cfg(not(windows))]
            app_id: Some(crate::install::app_slug(product.name)),
            window_bounds: Some(WindowBounds::Windowed(Bounds::centered(None, size(px(WIDTH), px(height)), cx))),
            titlebar: Some(TitlebarOptions {
                title: Some(if manage { trf!("{} settings", "Ajustes de {}", product.name) } else { trf!("Install {}", "Instalar {}", product.name) }.into()),
                appears_transparent: true,
                ..Default::default()
            }),
            is_resizable: false,
            ..Default::default()
        };
        cx.open_window(options, move |window, cx| {
            let view = cx.new(|cx| Setup { product, stage: Stage::Choosing, focus: cx.focus_handle(), manage, problem: None });
            view.read(cx).focus.clone().focus(window, cx);
            let closing = view.downgrade();
            // Closing halfway would leave the installation incomplete.
            crate::window::on_should_close(window, cx, move |_, cx| closing.upgrade().is_none_or(|v| v.read(cx).stage != Stage::Working));
            view
        })
        .detach();
        cx.on_window_closed(|cx, _| {
            if cx.windows().is_empty() {
                cx.quit();
            }
        })
        .detach();
        cx.activate(true);
    });
}

impl Setup {
    /// The main button (and Enter).
    fn go(&mut self, cx: &mut Context<Self>) {
        if self.manage {
            return cx.quit();
        }
        match self.stage {
            Stage::Working => return,
            Stage::Done => match (self.product.open)() {
                Ok(()) => return cx.quit(),
                Err(e) => self.stage = Stage::Failed(e.to_string().into()),
            },
            Stage::Choosing | Stage::Failed(_) => {
                self.stage = Stage::Working;
                let on: Vec<bool> = self.product.choices.iter().map(|c| c.on).collect();
                let install = self.product.install;
                let work = cx.background_executor().spawn(async move { install(&on) });
                cx.spawn(async move |this, cx| {
                    let result = work.await;
                    let _ = this.update(cx, |this, cx| {
                        this.stage = match result {
                            Ok(()) => Stage::Done,
                            Err(e) => Stage::Failed(e.to_string().into()),
                        };
                        cx.notify();
                    });
                })
                .detach();
            }
        }
        cx.notify();
    }

    /// Puts what the switches say in place, without leaving the window; if it cannot, the switch goes back.
    fn apply(&mut self, index: usize, cx: &mut Context<Self>) {
        let on: Vec<bool> = self.product.choices.iter().map(|c| c.on).collect();
        let install = self.product.install;
        let work = cx.background_executor().spawn(async move { install(&on) });
        cx.spawn(async move |this, cx| {
            let result = work.await;
            let _ = this.update(cx, |this, cx| {
                if let Err(e) = result {
                    this.product.choices[index].on = !this.product.choices[index].on;
                    this.problem = Some(e.to_string().into());
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn tip(&self, p: &Palette, cx: &mut Context<Self>) -> Option<Div> {
        let tip = self.product.tip.as_ref().filter(|t| self.product.choices.get(t.choice).is_some_and(|c| c.on))?;
        let key = |text: SharedString| div().px(px(14.0)).py(px(8.0)).rounded(px(8.0)).bg(rgb(p.field)).border_1().border_color(rgb(p.line)).font_weight(FontWeight::SEMIBOLD).text_size(px(16.0)).child(text);
        let run = tip.run;
        let button = div()
            .id("try")
            .role(Role::Button)
            .aria_label(tip.button.clone())
            .px(px(16.0))
            .py(px(7.0))
            .rounded(px(8.0))
            .bg(rgb(p.field))
            .text_color(rgb(p.accent_text))
            .hover(|s| s.bg(rgb(p.hover)))
            .child(tip.button.clone())
            .cursor_pointer()
            .on_click(cx.listener(move |_, _, _, _| run()));
        Some(
            div()
                .flex()
                .flex_col()
                .items_center()
                .gap(px(10.0))
                .pb(px(14.0))
                .child(div().flex().items_center().gap(px(8.0)).children(tip.keys.iter().cloned().enumerate().flat_map(|(i, k)| {
                    let plus = (i > 0).then(|| div().text_size(px(16.0)).text_color(rgb(p.dim)).child("+"));
                    plus.into_iter().chain([key(k)])
                })))
                .child(note(tip.text.clone(), p.dim))
                .child(button),
        )
    }

    fn choice(&self, index: usize, p: &Palette, cx: &mut Context<Self>) -> Stateful<Div> {
        let choice = &self.product.choices[index];
        let on = choice.on;
        let switch = div()
            .flex()
            .flex_none()
            .items_center()
            .w(px(40.0))
            .h(px(22.0))
            .p(px(2.0))
            .rounded(px(11.0))
            .bg(rgb(if on { p.accent } else { p.track }))
            .when(on, |d| d.justify_end())
            .child(div().size(px(18.0)).rounded(px(9.0)).bg(rgb(p.on_accent)));
        // The whole row checks and unchecks.
        div()
            .id(("option", index))
            .role(Role::Button)
            .aria_label(format!("{}: {}", choice.title, if on { tr("on", "sí") } else { tr("off", "no") }))
            .flex()
            .items_center()
            .gap(px(12.0))
            .p(px(12.0))
            .rounded(px(12.0))
            .bg(rgb(p.field))
            .hover(|s| s.bg(rgb(p.hover)))
            .child(lucide(choice.icon, 20.0).text_color(rgb(p.accent_text)))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_w_0()
                    .child(div().font_weight(FontWeight::MEDIUM).child(choice.title.clone()))
                    .child(div().text_size(px(12.0)).text_color(rgb(p.dim)).child(choice.detail.clone())),
            )
            .child(switch)
            .cursor_pointer()
            .on_click(cx.listener(move |this, _, _, cx| {
                this.product.choices[index].on = !this.product.choices[index].on;
                this.problem = None;
                if this.manage {
                    this.apply(index, cx);
                }
                cx.notify();
            }))
    }
}

fn note(text: impl Into<SharedString>, color: u32) -> Div {
    div().w_full().text_center().text_size(px(12.5)).text_color(rgb(color)).child(text.into())
}

impl Render for Setup {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let dark = matches!(window.appearance(), gpui::WindowAppearance::Dark | gpui::WindowAppearance::VibrantDark);
        let p = theme::palette(dark);
        let animated = theme::animations_enabled();
        let name = self.product.name;

        let close = lucide(Lucide::X, 17.5)
            .id("close")
            .role(Role::Button)
            .aria_label(tr("Close", "Cerrar"))
            .flex()
            .items_center()
            .justify_center()
            .w(px(46.0))
            .h(px(40.0))
            .window_area(WindowControlArea::Close)
            .hover(|s| s.bg(rgb(p.danger_fill)).text_color(rgb(p.on_accent)));
        let top = div().flex().flex_none().h(px(40.0)).child(div().flex_1().h_full().window_area(WindowControlArea::Drag)).child(close);

        let badge = if self.stage == Stage::Done { Lucide::Check } else { self.product.icon };
        let head = div()
            .flex()
            .flex_col()
            .items_center()
            .gap(px(6.0))
            .child(
                lucide(badge, 38.0)
                    .flex()
                    .items_center()
                    .justify_center()
                    .size(px(84.0))
                    .mb(px(8.0))
                    .rounded(px(20.0))
                    .bg(rgb(p.accent))
                    .text_color(rgb(p.on_accent)),
            )
            .child(div().font_weight(FontWeight::SEMIBOLD).text_size(px(24.0)).child(name))
            .child(note(trf!("Version {}", "Versión {}", self.product.version), p.dim));

        let body = div().flex().flex_col().flex_1().justify_center().gap(px(10.0));
        let body = match &self.stage {
            Stage::Choosing => body
                .children((0..self.product.choices.len()).map(|i| self.choice(i, &p, cx)))
                .children(self.problem.clone().map(|why| note(why, p.danger).pt(px(4.0)))),
            Stage::Working => {
                let fill = div().absolute().top_0().h_full().rounded(px(2.0)).bg(rgb(p.accent));
                let fill = match animated {
                    true => fill
                        .w(px(BAR * 0.4))
                        .with_animation("bar", Animation::new(Duration::from_millis(1100)).repeat(), |d, t| d.left(px(t * BAR * 1.4 - BAR * 0.4)))
                        .into_any_element(),
                    false => fill.w_full().into_any_element(),
                };
                body.items_center()
                    .child(div().relative().overflow_hidden().w(px(BAR)).h(px(4.0)).rounded(px(2.0)).bg(rgb(p.track)).child(fill))
                    .child(note(tr("Installing…", "Instalando…"), p.dim))
            }
            Stage::Done => body
                .children(self.tip(&p, cx))
                .child(div().w_full().text_center().font_weight(FontWeight::MEDIUM).text_size(px(16.0)).child(tr("All set", "Todo listo")))
                .child(note(
                    if cfg!(windows) { tr("To remove it: Installed apps in Windows.", "Para quitarlo: Aplicaciones instaladas de Windows.") } else { tr("To remove it, run the program with --uninstall.", "Para quitarlo: ejecutá el programa con --uninstall.") },
                    p.dim,
                )),
            Stage::Failed(why) => body
                .child(div().w_full().text_center().font_weight(FontWeight::MEDIUM).text_size(px(16.0)).child(tr("Could not install", "No se pudo instalar")))
                .child(note(why.clone(), p.danger)),
        };

        let label: SharedString = match &self.stage {
            Stage::Choosing if self.manage => tr("Close", "Cerrar").into(),
            Stage::Choosing if self.product.installed => tr("Update", "Actualizar").into(),
            Stage::Choosing => tr("Install", "Instalar").into(),
            Stage::Working => tr("Installing…", "Instalando…").into(),
            Stage::Done => trf!("Open {name}", "Abrir {name}").into(),
            Stage::Failed(_) => tr("Retry", "Reintentar").into(),
        };
        let working = self.stage == Stage::Working;
        let button = div()
            .id("main")
            .role(Role::Button)
            .aria_label(label.clone())
            .flex()
            .flex_none()
            .items_center()
            .justify_center()
            .h(px(40.0))
            .rounded(px(10.0))
            .bg(rgb(p.accent))
            .text_color(rgb(p.on_accent))
            .font_weight(FontWeight::SEMIBOLD)
            .child(label)
            .map(|d| match working {
                true => d.opacity(0.5),
                false => d.hover(|s| s.opacity(0.85)).cursor_pointer().on_click(cx.listener(|this, _, _, cx| this.go(cx))),
            });

        // Each step fades in.
        let stage: &'static str = match self.stage {
            Stage::Choosing => "choose",
            Stage::Working => "working",
            Stage::Done => "done",
            Stage::Failed(_) => "failed",
        };
        let content = div().flex().flex_col().flex_1().gap(px(20.0)).px(px(32.0)).pb(px(28.0)).child(head).child(body).child(button);
        let content = match animated {
            true => content.with_animation(stage, Animation::new(Duration::from_millis(180)), |d, t| d.opacity(t)).into_any_element(),
            false => content.into_any_element(),
        };

        div()
            .track_focus(&self.focus)
            .on_key_down(cx.listener(|this, event: &KeyDownEvent, window, cx| match event.keystroke.key.as_str() {
                "enter" => this.go(cx),
                "escape" if this.stage != Stage::Working => window.remove_window(),
                _ => {}
            }))
            .flex()
            .flex_col()
            .size_full()
            .font_family("Inter")
            .text_size(px(13.5))
            .bg(rgb(p.surface))
            .text_color(rgb(p.text))
            .child(top)
            .child(content)
    }
}
