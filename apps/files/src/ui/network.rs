//! "Add network location": a shared folder or a WebDAV server, as a drive letter.

use super::*;
use crate::network;

pub(super) struct Net {
    /// None: the first free one, from the end of the alphabet.
    letter: Option<char>,
    letters_open: bool,
    /// The account of the session is tried first; the fields for another one show when asked or when it failed.
    account: bool,
    remember: bool,
    /// The password shows as dots.
    hidden: bool,
    busy: bool,
    error: Option<String>,
    opened: Instant,
    pub(super) closing: Option<Instant>,
    ready: bool,
}

impl Explorer {
    pub(super) fn open_network(&mut self) {
        self.net = Some(Net { letter: None, letters_open: false, account: false, remember: false, hidden: true, busy: false, error: None, opened: Instant::now(), ready: false, closing: None });
    }

    /// Clears the fields the first time it is drawn, and puts the cursor in the address.
    pub(super) fn sync_network(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(net) = self.net.as_mut().filter(|n| !n.ready) else { return };
        net.ready = true;
        self.net_user.update(cx, |s, cx| s.set_value("", window, cx));
        self.net_pass.update(cx, |s, cx| {
            s.set_value("", window, cx);
            s.set_masked(true, window, cx);
        });
        self.net_server.update(cx, |s, cx| {
            s.set_value("", window, cx);
            s.focus(window, cx);
        });
    }

    pub(super) fn connect_network(&mut self, cx: &mut Context<Self>) {
        let Some(net) = self.net.as_mut().filter(|n| !n.busy) else { return };
        let typed = self.net_server.read(cx).value().to_string();
        let (user, password) = match net.account {
            true => (self.net_user.read(cx).value().trim().to_owned(), self.net_pass.read(cx).value().to_string()),
            false => (String::new(), String::new()),
        };
        let Some(kind) = network::detect(&typed) else {
            net.error = Some(match cfg!(windows) {
                true => tr(r"Write it as \\server\folder or as a web address (https://...).", r"Escribila como \\servidor\carpeta o como dirección web (https://...).").to_owned(),
                false => tr("Write it as smb://server/folder, sftp://server or as a web address (https://...).", "Escribila como smb://servidor/carpeta, sftp://servidor o como dirección web (https://...).").to_owned(),
            });
            return;
        };
        let Some(remote) = network::address(&typed, kind, &user, &password) else {
            net.error = Some(tr("SFTP is not supported yet.", "SFTP todavía no está disponible.").to_owned());
            return;
        };
        // Linux has no drive letters: the mount is a folder.
        let letter = match net.letter.or_else(|| network::free_letters().last().copied()) {
            Some(letter) => letter,
            None if cfg!(windows) => {
                net.error = Some(tr("There is no drive letter left.", "No queda ninguna letra de unidad.").to_owned());
                return;
            }
            None => 'Z',
        };
        let remember = net.remember && net.account;
        (net.busy, net.error) = (true, None);
        let work = cx.background_executor().spawn(async move { network::connect(&remote, letter, &user, &password, remember) });
        cx.spawn(async move |this, cx| {
            let result = work.await;
            let _ = this.update(cx, |this, cx| {
                match result {
                    Ok(folder) => {
                        this.close_network();
                        this.act(Action::Go(folder), cx);
                    }
                    Err((why, wrong_account)) => {
                        if let Some(net) = &mut this.net {
                            net.busy = false;
                            net.error = Some(why);
                            // Asked for only when the session's account was not enough.
                            net.account |= wrong_account;
                        }
                    }
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    pub(super) fn close_network(&mut self) {
        if let Some(net) = self.net.as_mut().filter(|n| n.closing.is_none()) {
            net.closing = Some(Instant::now());
        }
    }

    pub(super) fn network_view(&mut self, window: &mut Window, p: &Palette, cx: &mut Context<Self>) -> Option<AnyElement> {
        self.sync_network(window, cx);
        if self.net.as_ref()?.closing.is_some_and(|at| self.progress(at) >= 1.0) {
            self.net = None;
        }
        let net = self.net.as_ref()?;
        let closing = net.closing.map(|at| self.progress(at));
        let (letters_open, account, remember, busy, opened, net_hidden) = (net.letters_open, net.account, net.remember, net.busy, self.progress(net.opened), net.hidden);
        let error = net.error.clone();
        let typed = self.net_server.read(cx).value().to_string();
        let kind = network::detect(&typed);
        let free = network::free_letters();
        let letter = net.letter.or_else(|| free.last().copied()).unwrap_or('Z');
        if opened < 1.0 || closing.is_some() {
            window.request_animation_frame();
        }
        let dim = |text: &str| div().text_size(px(12.0)).text_color(rgb(p.dim)).child(text.to_owned());
        let boxed = |input: &Entity<InputState>| div().flex().items_center().h(px(36.0)).px(px(6.0)).rounded(px(theme::round(8.0))).bg(glass(p.field)).child(talis_shared::controls::field(input));
        // What it was taken for, next to the field, so a mistake shows before connecting.
        let (badge_icon, badge) = match kind {
            Some(network::Kind::Share) => (Lucide::FolderSymlink, tr("Shared folder", "Carpeta compartida")),
            Some(network::Kind::WebDav) => (Lucide::Globe, "WebDAV"),
            Some(network::Kind::Sftp) => (if cfg!(windows) { Lucide::TriangleAlert } else { Lucide::Server }, "SFTP"),
            None => (Lucide::Network, tr("Address", "Dirección")),
        };
        let address = div()
            .flex()
            .items_center()
            .gap(px(8.0))
            .h(px(40.0))
            .px(px(12.0))
            .rounded(px(theme::round(10.0)))
            .bg(glass(p.field))
            .child(lucide(badge_icon, 16.0).text_color(rgb(if kind.is_some() { p.accent_text } else { p.dim })))
            .child(div().flex_1().min_w_0().child(talis_shared::controls::field(&self.net_server)))
            .child(div().flex_none().text_size(px(11.5)).text_color(rgb(p.dim)).child(badge));
        self.net_server.update(cx, |s, cx| s.set_placeholder(if cfg!(windows) { tr(r"\\server\folder or https://cloud.example.com/dav", r"\\servidor\carpeta o https://nube.ejemplo.com/dav") } else { tr("smb://server/folder, sftp://host or https://cloud.example.com/dav", "smb://servidor/carpeta, sftp://host o https://nube.ejemplo.com/dav") }, window, cx));
        let link = |id: &'static str, text: String| div().id(id).role(Role::Button).aria_label(text.clone()).text_size(px(12.5)).text_color(rgb(p.accent_text)).hover(|s| s.opacity(0.75)).cursor_pointer().child(text);
        let mut body = div().flex().flex_col().gap(px(10.0)).child(address);
        if account {
            body = body
                .child(div().flex().gap(px(8.0)).child(div().flex_1().child(boxed(&self.net_user))).child(div().flex_1().child({
                    // Typed it shows dots; the eye shows what was written.
                    password_field(&self.net_pass, "net-eye", net_hidden, p, cx.listener(|this, _, window, cx| {
                        if let Some(net) = &mut this.net {
                            net.hidden = !net.hidden;
                            let hidden = net.hidden;
                            this.net_pass.update(cx, |s, cx| s.set_masked(hidden, window, cx));
                        }
                        cx.notify();
                    }))
                })))
                .child(
                    div()
                        .id("net-remember")
                        .role(Role::CheckBox)
                        .aria_label(tr("Remember", "Recordar"))
                        .flex()
                        .items_center()
                        .gap(px(8.0))
                        .text_size(px(12.5))
                        .cursor_pointer()
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .justify_center()
                                .size(px(16.0))
                                .rounded(px(4.0))
                                .border_1()
                                .border_color(rgb(if remember { p.accent } else { p.line }))
                                .when(remember, |d| d.bg(rgb(p.accent)).text_color(rgb(p.on_accent)).child(lucide(Lucide::Check, 11.0))),
                        )
                        .child(tr("Keep this account in Windows", "Guardar esta cuenta en Windows"))
                        .on_click(cx.listener(|this, _, _, cx| {
                            if let Some(net) = &mut this.net {
                                net.remember = !net.remember;
                            }
                            cx.notify();
                        })),
                );
        }
        let mut options = div().flex().items_center().gap(px(16.0));
        // The same link goes and comes back.
        let (text, id) = if account { (if cfg!(windows) { tr("Use my Windows account", "Usar mi cuenta de Windows") } else { tr("Connect without an account", "Conectar sin cuenta") }, "net-session") } else { (tr("Use another account", "Usar otra cuenta"), "net-account") };
        options = options.child(link(id, text.to_owned()).on_click(cx.listener(move |this, _, _, cx| {
            if let Some(net) = &mut this.net {
                (net.account, net.error) = (!account, None);
            }
            cx.notify();
        })));
        if cfg!(windows) {
            options = options.child(link("net-letter", crate::trf!("Will be drive {}:", "Será la unidad {}:", letter)).on_click(cx.listener(|this, _, _, cx| {
                if let Some(net) = &mut this.net {
                    net.letters_open = !net.letters_open;
                }
                cx.notify();
            })));
        }
        body = body.child(options);
        if letters_open {
            let mut letters = div().flex().flex_wrap().gap(px(2.0));
            for (i, c) in free.into_iter().enumerate() {
                letters = letters.child(
                    div()
                        .id(("net-letter-pick", i))
                        .role(Role::Button)
                        .aria_label(format!("{c}:"))
                        .flex()
                        .items_center()
                        .justify_center()
                        .w(px(34.0))
                        .h(px(26.0))
                        .rounded(px(theme::round(6.0)))
                        .text_size(px(12.0))
                        .map(|d| match c == letter {
                            true => d.bg(rgb(p.accent)).text_color(rgb(p.on_accent)),
                            false => d.text_color(rgb(p.dim)).hover(|s| s.bg(rgb(p.hover))),
                        })
                        .child(format!("{c}:"))
                        .cursor_pointer()
                        .on_click(cx.listener(move |this, _, _, cx| {
                            if let Some(net) = &mut this.net {
                                (net.letter, net.letters_open) = (Some(c), false);
                            }
                            cx.notify();
                        })),
                );
            }
            body = body.child(letters);
        }
        body = body.children(error.map(|e| div().text_size(px(12.5)).text_color(rgb(p.danger)).child(e)));
        let connect = pill("net-connect", if busy { tr("Connecting...", "Conectando...") } else { tr("Connect", "Conectar") }, p.accent, p.on_accent).cursor_pointer().on_click(cx.listener(|this, _, _, cx| this.connect_network(cx)));
        let cancel = pill("net-cancel", tr("Cancel", "Cancelar"), p.field, p.text).cursor_pointer().on_click(cx.listener(|this, _, _, cx| {
            this.close_network();
            cx.notify();
        }));
        let panel = div()
            .flex()
            .flex_col()
            .gap(px(12.0))
            .child(div().text_size(px(17.0)).font_weight(FontWeight::SEMIBOLD).child(tr("Connect to a network location", "Conectar a una ubicación de red")))
            .child(dim(tr("Paste the address: Talis tells what it is. It becomes a drive that every program can use.", "Talis reconoce qué es cualquier dirección que pegues. Queda como una unidad que usan todos los programas.")))
            .child(body)
            .child(div().flex().justify_end().gap(px(8.0)).pt(px(6.0)).child(cancel).child(connect));
        let (veil, panel) = popup("net-veil", 500.0, opened, closing, p, panel);
        let veil = veil
            .on_mouse_down(MouseButton::Left, cx.listener(|this, _, _, cx| {
                this.close_network();
                cx.notify();
            }))
            .child(panel);
        Some(veil.into_any_element())
    }
}
