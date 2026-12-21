//! What every program of the Talis suite uses.

pub mod controls;
pub mod gpu;
pub mod i18n;
pub mod install;
pub mod log;
pub mod memory;
pub mod menu;
pub mod modal;
pub mod picker;
#[cfg(not(windows))]
pub mod plasma_keys;
pub mod player;
pub mod qr;
pub mod recycle;
pub mod screens;
pub mod setup;
pub mod share;
pub mod shortcut;
pub mod theme;
pub mod update;
pub mod window;

/// Rules of DESIGN.md that a program can break without noticing until someone sees it.
#[cfg(test)]
mod design {
    use std::{fs, path::Path};

    fn sources(dir: &Path, all: &mut Vec<(String, String)>) {
        for path in fs::read_dir(dir).into_iter().flatten().flatten().map(|e| e.path()) {
            if path.is_dir() && !path.ends_with("target") {
                sources(&path, all);
            } else if path.extension().is_some_and(|e| e == "rs") {
                let name = path.display().to_string().replace('\\', "/");
                all.push((name, fs::read_to_string(&path).unwrap_or_default()));
            }
        }
    }

    #[test]
    fn views_fill_the_window_and_fields_share_their_text_size() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("..");
        let mut all = Vec::new();
        sources(&root.join("apps"), &mut all);
        sources(&root.join("shared/src"), &mut all);
        all.retain(|(name, _)| !name.ends_with("shared/src/lib.rs"));
        assert!(all.len() > 20, "the sources were not found");
        // Older than the rule, and still to be decided: nothing new goes here.
        let older = [("files/src/ui/settings.rs", 900), ("files/src/ui/layout.rs", 640)];
        let mut wrong = Vec::new();
        for (name, text) in &all {
            for (number, line) in text.lines().enumerate() {
                let at = format!("{name}:{}: {}", number + 1, line.trim());
                let width = line.split("max_w(px(").nth(1).and_then(|rest| rest.split('.').next()?.parse::<u32>().ok());
                let capped = width.is_some_and(|w| w >= 600 && !older.iter().any(|(file, cap)| name.ends_with(file) && *cap == w));
                if capped || line.contains("mx_auto()") {
                    wrong.push(format!("a view is kept narrow in the middle: {at}"));
                }
                let sized = line.contains("text_size(") || line.contains(".large()") || name.ends_with("launcher.rs");
                if line.contains("Input::new(") && !sized {
                    wrong.push(format!("use controls::field: {at}"));
                }
            }
        }
        assert!(wrong.is_empty(), "\n{}", wrong.join("\n"));
    }
}
