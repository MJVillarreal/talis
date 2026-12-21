//! What opens over the window with a text field: where to go in a new tab, and the workspaces.

use std::fs;

use crate::i18n::{tr, trf};
use crate::workspaces::{self, Workspace};

use super::*;

/// The most rows of the list: it never scrolls.
const ROWS: usize = 9;

pub(super) struct Finder {
    /// Workspaces instead of a new tab.
    pub(super) workspaces: bool,
    opened: Instant,
    pub(super) closing: Option<Instant>,
    /// The row Enter opens.
    pub(super) picked: usize,
    /// Folders offered before typing, with where each comes from.
    known: Vec<(PathBuf, &'static str)>,
    saved: Vec<Workspace>,
    /// Whether the field was already filled and focused.
    pub(super) ready: bool,
}

/// Where a new tab can go: what is typed as a path, or the known folders and those inside the current one
/// whose name or path contains it.
fn suggestions(typed: &str, current: &Path, known: &[(PathBuf, &'static str)]) -> Vec<(PathBuf, &'static str)> {
    let typed = typed.trim().trim_matches('"');
    let mut list: Vec<(PathBuf, &'static str)> = Vec::new();
    let folders = |dir: &Path, start: &str| {
        let mut found: Vec<PathBuf> = fs::read_dir(dir)
            .into_iter()
            .flatten()
            .filter_map(Result::ok)
            .filter(|e| e.file_type().is_ok_and(|t| t.is_dir()) && e.file_name().to_string_lossy().to_lowercase().contains(start))
            .map(|e| e.path())
            .collect();
        found.sort();
        found
    };
    if typed.is_empty() {
        list.push((current.to_path_buf(), tr("New tab here", "Nueva pestaña aquí")));
        list.extend_from_slice(known);
    } else if typed.contains(['\\', '/']) || typed.ends_with(':') {
        // A network path is not listed while typing: it can leave the window waiting.
        let path = PathBuf::from(if typed.ends_with(':') { format!("{typed}\\") } else { typed.to_owned() });
        if path.is_dir() {
            list.push((path.clone(), tr("Path", "Ruta")));
        }
        if !typed.starts_with(r"\\") {
            let (dir, start) = match typed.rfind(['\\', '/']) {
                Some(at) => (PathBuf::from(&typed[..=at]), typed[at + 1..].to_lowercase()),
                None => (path, String::new()),
            };
            list.extend(folders(&dir, &start).into_iter().map(|p| (p, tr("Path", "Ruta"))));
        }
    } else {
        let wanted = typed.to_lowercase();
        list.extend(known.iter().filter(|(p, _)| favorite(p).1.to_lowercase().contains(&wanted) || p.to_string_lossy().to_lowercase().contains(&wanted)).cloned());
        list.extend(folders(current, &wanted).into_iter().map(|p| (p, tr("Here", "Aquí"))));
    }
    let mut seen = std::collections::HashSet::new();
    list.retain(|(p, _)| seen.insert(p.clone()));
    list.truncate(ROWS);
    list
}

impl Explorer {
    pub(super) fn open_finder(&mut self, workspaces: bool) {
        let mut known = Vec::new();
        if !workspaces {
            // Where the tabs have been, the folders of the files opened lately and the places.
            let visited = self.app.tabs.iter().flat_map(|t| t.history.iter().rev()).filter(|p| !is_virtual(p)).cloned();
            let used = recent::files(20).into_iter().filter_map(|f| f.parent().map(Path::to_path_buf));
            let mut seen = std::collections::HashSet::from([self.app.dir()]);
            known.extend(visited.chain(used).filter(|p| seen.insert(p.clone())).take(4).map(|p| (p, tr("Recent", "Reciente"))));
            known.extend(self.app.places.iter().filter(|(_, _, p)| !is_trash(p)).map(|(_, _, p)| (p.clone(), tr("Place", "Lugar"))));
        }
        let saved = if workspaces { workspaces::load() } else { Vec::new() };
        self.finder = Some(Finder { workspaces, opened: Instant::now(), picked: 0, known, saved, ready: false, closing: None });
    }

    /// Fills and focuses the field on opening; gives the focus back on closing.
    pub(super) fn sync_finder(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        match &mut self.finder {
            Some(finder) if !finder.ready => {
                finder.ready = true;
                let (text, hint) = match finder.workspaces {
                    true => (title(&self.app.dir()), tr("Name", "Nombre")),
                    false => (String::new(), tr("Type a folder or a path", "Carpeta o ruta")),
                };
                self.find.update(cx, |s, cx| {
                    s.set_placeholder(hint, window, cx);
                    s.set_value(text, window, cx);
                    s.focus(window, cx);
                });
                window.dispatch_action(Box::new(SelectAll), cx);
                self.finder_focused = true;
            }
            // On its way out it no longer takes the keys.
            Some(finder) if finder.closing.is_some() && std::mem::take(&mut self.finder_focused) => window.focus(&self.focus, cx),
            None if std::mem::take(&mut self.finder_focused) => window.focus(&self.focus, cx),
            _ => {}
        }
    }

    fn found(&self, cx: &mut Context<Self>) -> Vec<(PathBuf, &'static str)> {
        match &self.finder {
            Some(f) if !f.workspaces => suggestions(&self.find.read(cx).value(), &self.app.dir(), &f.known),
            _ => Vec::new(),
        }
    }

    fn move_pick(&mut self, down: bool, cx: &mut Context<Self>) {
        let count = self.found(cx).len();
        if let Some(finder) = self.finder.as_mut().filter(|_| count > 0) {
            finder.picked = (finder.picked.min(count - 1) + if down { 1 } else { count - 1 }) % count;
            cx.stop_propagation();
            cx.notify();
        }
    }

    /// Enter: opens the picked folder, or saves the tabs under the typed name.
    pub(super) fn finder_accept(&mut self, cx: &mut Context<Self>) {
        let Some(finder) = self.finder.as_ref().filter(|f| f.closing.is_none()) else {
            return;
        };
        if finder.workspaces {
            let name = self.find.read(cx).value().trim().to_owned();
            if name.is_empty() {
                return;
            }
            let tabs = self.app.tabs.iter().map(|t| t.path().to_path_buf()).collect();
            self.change_workspaces(|all| {
                all.retain(|w| w.name != name);
                all.push(Workspace { name, tabs });
            });
        } else {
            let picked = finder.picked;
            let found = self.found(cx);
            if let Some((path, _)) = found.get(picked.min(found.len().saturating_sub(1))) {
                let path = path.clone();
                self.close_finder();
                self.act(Action::OpenInTab(path), cx);
            }
        }
        cx.notify();
    }

    /// Read again before changing: another window may have saved meanwhile.
    fn change_workspaces(&mut self, change: impl FnOnce(&mut Vec<Workspace>)) {
        let mut all = workspaces::load();
        change(&mut all);
        if let Err(e) = workspaces::save(&all) {
            self.finder = None;
            self.app.dialog = Some(Dialog::Message(trf!("Could not save: {e}", "No se pudo guardar: {e}")));
        } else if let Some(finder) = &mut self.finder {
            finder.saved = all;
        }
    }

    fn open_workspace(&mut self, workspace: &Workspace) {
        // Folders that no longer exist are skipped.
        let tabs: Vec<Tab> = workspace.tabs.iter().filter(|p| p.is_dir() || is_this_pc(p) || is_home(p)).map(|p| Tab { history: vec![p.clone()], pos: 0 }).collect();
        self.close_finder();
        if tabs.is_empty() {
            self.app.dialog = Some(Dialog::Message(tr("None of its folders exists any more.", "Ya no existe ninguna de sus carpetas.").to_owned()));
            return;
        }
        self.app.tabs = tabs;
        self.app.current = 0;
        self.app.reset_view();
    }

    /// Starts closing it. True if it was open.
    pub(super) fn close_finder(&mut self) -> bool {
        let open = self.finder.as_mut().filter(|f| f.closing.is_none());
        let was = open.is_some();
        if let Some(finder) = open {
            finder.closing = Some(Instant::now());
        }
        was
    }

    pub(super) fn finder_view(&mut self, window: &mut Window, p: &Palette, cx: &mut Context<Self>) -> Option<AnyElement> {
        let found = self.found(cx);
        if self.finder.as_ref()?.closing.is_some_and(|at| self.progress(at) >= 1.0) {
            self.finder = None;
        }
        let finder = self.finder.as_ref()?;
        let closing = finder.closing.map(|at| self.progress(at));
        let (workspaces, picked, opening) = (finder.workspaces, finder.picked.min(found.len().saturating_sub(1)), self.progress(finder.opened));
        if opening < 1.0 || closing.is_some() {
            window.request_animation_frame();
        }
        let dim = |text: String| div().text_size(px(12.0)).text_color(rgb(p.dim)).child(text);
        let field = div()
            .flex()
            .flex_1()
            .min_w_0()
            .items_center()
            .gap(px(8.0))
            .h(px(36.0))
            .px(px(10.0))
            .rounded(px(theme::round(8.0)))
            .bg(glass(p.field))
            .when(!workspaces, |d| d.child(lucide(Lucide::Search, 15.0).text_color(rgb(p.dim))))
            .child(div().flex_1().min_w_0().child(talis_shared::controls::field(&self.find)));
        let row = |id: (&'static str, usize), label: String| {
            div()
                .id(id)
                .role(Role::Button)
                .aria_label(label)
                .flex()
                .items_center()
                .gap(px(10.0))
                .h(px(34.0))
                .px(px(10.0))
                .rounded(px(theme::round(8.0)))
                .cursor_pointer()
        };
        let mut list = div().flex().flex_col().gap(px(2.0));
        // Drawn like keys: a thicker edge below.
        let key = || div().flex().items_center().justify_center().h(px(20.0)).min_w(px(20.0)).px(px(5.0)).rounded(px(theme::round(5.0))).bg(glass(p.field)).border_1().border_b_2().border_color(rgb(p.line)).text_size(px(11.0)).font_weight(FontWeight::MEDIUM);
        let hint = |keys: Vec<Div>, what: &'static str| div().flex().items_center().gap(px(4.0)).children(keys).child(dim(what.to_owned()).pl(px(3.0)));
        let panel = if workspaces {
            for (i, workspace) in finder.saved.iter().enumerate() {
                let (open, name) = (workspace.clone(), workspace.name.clone());
                let delete = icon_button(("delete-workspace", i), Lucide::X, tr("Delete", "Eliminar"), true, p).cursor_pointer().on_click(cx.listener(move |this, _, _, cx| {
                    cx.stop_propagation();
                    this.change_workspaces(|all| all.retain(|w| w.name != name));
                    cx.notify();
                }));
                list = list.child(
                    row(("workspace", i), workspace.name.clone())
                        .hover(|s| s.bg(rgb(p.hover)))
                        .child(lucide(Lucide::Layers, 15.0).text_color(rgb(p.accent_text)))
                        .child(div().flex_1().min_w_0().truncate().child(workspace.name.clone()))
                        .child(dim(counted(workspace.tabs.len(), ("{} tab", "{} pestaña"), ("{} tabs", "{} pestañas"))))
                        .child(delete)
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.open_workspace(&open);
                            cx.notify();
                        })),
                );
            }
            if finder.saved.is_empty() {
                list = list.child(dim(tr("No workspaces saved yet.", "Todavía no hay espacios guardados.").to_owned()));
            }
            let save = div()
                .id("save-workspace")
                .role(Role::Button)
                .aria_label(tr("Save", "Guardar"))
                .flex()
                .flex_none()
                .items_center()
                .h(px(36.0))
                .px(px(16.0))
                .rounded(px(theme::round(8.0)))
                .bg(rgb(p.accent))
                .text_color(rgb(p.on_accent))
                .font_weight(FontWeight::MEDIUM)
                .hover(|s| s.opacity(0.85))
                .child(tr("Save", "Guardar"))
                .cursor_pointer()
                .on_click(cx.listener(|this, _, _, cx| this.finder_accept(cx)));
            div()
                .gap(px(10.0))
                .child(div().text_size(px(17.0)).font_weight(FontWeight::SEMIBOLD).child(tr("Workspaces", "Espacios de trabajo")))
                .child(dim(tr("Save these tabs to come back to them later. Opening one replaces the open tabs.", "Guardar estas pestañas permite volver después. Abrir un espacio reemplaza las pestañas abiertas.").to_owned()))
                .child(div().flex().gap(px(8.0)).child(field).child(save))
                .child(list)
        } else {
            for (i, (path, from)) in found.iter().enumerate() {
                // Named and drawn as in the sidebar: "Escritorio", not "Desktop".
                let ((icon, name), target) = (favorite(path), path.clone());
                let parent = path.parent().map(|p| p.display().to_string()).unwrap_or_default();
                list = list.child(
                    row(("found", i), name.clone())
                        .map(|r| if i == picked { r.bg(glass(p.selected)) } else { r.hover(|s| s.bg(rgb(p.hover))) })
                        .child(theme::icon(icon, 16.0, p.accent_text))
                        .child(div().flex_none().max_w(px(220.0)).truncate().child(name))
                        .child(dim(parent).flex_1().min_w_0().truncate())
                        .child(dim((*from).to_owned()).flex_none())
                        .on_click(cx.listener(move |this, _, _, cx| {
                            if !this.close_finder() {
                                return;
                            }
                            this.act(Action::OpenInTab(target.clone()), cx);
                        })),
                );
            }
            if found.is_empty() {
                list = list.child(dim(tr("No folder matches.", "Ninguna carpeta coincide.").to_owned()));
            }
            div()
                .gap(px(8.0))
                .child(field)
                .child(list)
                .child(
                    div()
                        .flex()
                        .gap(px(18.0))
                        .pt(px(10.0))
                        .border_t_1()
                        .border_color(rgb(p.line))
                        .child(hint(vec![key().child("Enter")], tr("Open in a new tab", "Abrir en pestaña nueva")))
                        .child(hint(vec![key().child(lucide(Lucide::ArrowUp, 11.0)), key().child(lucide(Lucide::ArrowDown, 11.0))], tr("Choose", "Elegir")))
                        .child(hint(vec![key().child("Esc")], tr("Close", "Cerrar"))),
                )
        };
        let panel = panel
            .capture_action(cx.listener(|this, _: &MoveUp, _, cx| this.move_pick(false, cx)))
            .capture_action(cx.listener(|this, _: &MoveDown, _, cx| this.move_pick(true, cx)));
        let (veil, panel) = popup("finder-veil", if workspaces { 460.0 } else { 600.0 }, opening, closing, p, panel);
        let veil = veil
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _, _, cx| {
                    this.close_finder();
                    cx.notify();
                }),
            )
            .child(panel);
        Some(veil.into_any_element())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn suggests_by_name_or_path() {
        let root = std::env::temp_dir().join(format!("talis-finder-{}", std::process::id()));
        for name in ["Photos", "Projects"] {
            fs::create_dir_all(root.join(name)).unwrap();
        }
        let known = [(root.join("Photos"), "Place")];
        let names = |typed: &str| suggestions(typed, &root, &known).into_iter().map(|(p, _)| p).collect::<Vec<_>>();
        assert_eq!(names(""), [root.clone(), root.join("Photos")]);
        assert_eq!(names("pro"), [root.join("Projects")]);
        // A known one is not repeated by being inside the current folder too.
        assert_eq!(names("pho"), [root.join("Photos")]);
        assert_eq!(names(&format!("{}{}pro", root.display(), std::path::MAIN_SEPARATOR)), [root.join("Projects")]);
        fs::remove_dir_all(root).unwrap();
    }
}
