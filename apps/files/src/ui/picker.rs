//! The dot of an accent color of one's own; the picker it opens is the suite's.

use talis_shared::picker::{ColorPicker, Picked};

use super::*;

pub(super) struct Own {
    picker: Entity<ColorPicker>,
    _picked: Subscription,
}

impl Explorer {
    fn open_picker(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let (color, dark) = (theme::palette(self.dark).accent, self.dark);
        if let Some(own) = &self.settings.picker {
            own.picker.update(cx, |picker, cx| picker.toggle(color, dark, window, cx));
        }
    }

    /// The dot that opens the picker (filled with the color when it is one's own) and, open, its panel.
    pub(super) fn custom_color(&mut self, own: bool, window: &mut Window, p: &Palette, cx: &mut Context<Self>) -> Div {
        if self.settings.picker.is_none() {
            let picker = cx.new(|cx| ColorPicker::new(window, cx));
            // Takes it as the accent, at once.
            let picked = cx.subscribe_in(&picker, window, |this, _, Picked(color), window, cx| {
                let saved = theme::set_accent(&format!("#{color:06x}"));
                this.edit_theme(saved, window, cx);
            });
            self.settings.picker = Some(Own { picker, _picked: picked });
        }
        let picker = self.settings.picker.as_ref().map(|o| o.picker.clone());
        let name = tr("Your own color", "Color propio");
        let trigger = div()
            .id("own-color")
            .role(Role::Button)
            .aria_label(name)
            .flex()
            .items_center()
            .justify_center()
            .size(px(34.0))
            .rounded_full()
            .border_2()
            .border_color(if own { gpui::Hsla::from(rgb(p.text)) } else { gpui::transparent_black() })
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_center()
                    .size(px(24.0))
                    .rounded_full()
                    .map(|d| if own { d.bg(rgb(p.accent)).text_color(rgb(p.on_accent)) } else { d.bg(glass(p.surface)).text_color(rgb(p.text)).hover(|s| s.bg(rgb(p.hover))) })
                    .child(lucide(Lucide::Pipette, 13.0)),
            )
            .tooltip(move |window, cx| Tooltip::new(name).build(window, cx))
            .on_click(cx.listener(|this, _, window, cx| this.open_picker(window, cx)));
        div().child(trigger).children(picker)
    }
}
