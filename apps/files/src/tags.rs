//! Color tags for files and folders. Kept apart (the file is not touched), by path.
//!
//! shortcut: what is moved or renamed outside the explorer loses its tag, and with two windows the last one to
//! save wins.

use std::{
    collections::BTreeMap,
    fs,
    path::{Path, PathBuf},
};

/// The available colors: (name, color). `name` translates the name for display.
pub const COLORS: [(&str, u32); 5] = [("Red", 0xE5484D), ("Orange", 0xC96A1A), ("Green", 0x259462), ("Blue", 0x4A80E8), ("Purple", 0x9D6CE8)];

/// The name of color `index`, for display.
pub fn name(index: usize) -> &'static str {
    crate::i18n::tr(COLORS[index].0, ["Rojo", "Naranja", "Verde", "Azul", "Violeta"][index])
}

#[derive(Default)]
pub struct Tags {
    map: BTreeMap<PathBuf, usize>,
    file: PathBuf,
}

impl Tags {
    pub fn load(file: PathBuf) -> Tags {
        let map = fs::read_to_string(&file)
            .unwrap_or_default()
            .lines()
            .filter_map(|line| {
                let (color, path) = line.split_once('\t')?;
                Some((PathBuf::from(path), COLORS.iter().position(|c| c.0 == color)?))
            })
            .collect();
        Tags { map, file }
    }

    fn save(&self) -> std::io::Result<()> {
        if let Some(dir) = self.file.parent() {
            fs::create_dir_all(dir)?;
        }
        let text: String = self.map.iter().map(|(path, &color)| format!("{}\t{}\n", COLORS[color].0, path.display())).collect();
        let part = self.file.with_extension("part");
        fs::write(&part, text)?;
        fs::rename(part, &self.file)
    }

    pub fn get(&self, path: &Path) -> Option<usize> {
        self.map.get(path).copied()
    }

    /// Sets (or with `None` removes) the tag of `paths`.
    pub fn set(&mut self, paths: &[PathBuf], color: Option<usize>) -> std::io::Result<()> {
        for path in paths {
            match color {
                Some(color) => self.map.insert(path.clone(), color),
                None => self.map.remove(path),
            };
        }
        self.save()
    }

    /// `from` is now called `to`: its tag, and those of what it holds, follow it.
    pub fn moved(&mut self, from: &Path, to: &Path) {
        let inside: Vec<PathBuf> = self.map.keys().filter(|p| p.starts_with(from)).cloned().collect();
        if inside.is_empty() {
            return;
        }
        for old in inside {
            if let Some(color) = self.map.remove(&old) {
                let rest = old.strip_prefix(from).unwrap_or(Path::new(""));
                let new = if rest.as_os_str().is_empty() { to.to_owned() } else { to.join(rest) };
                self.map.insert(new, color);
            }
        }
        // If it cannot be written, the next change will try again.
        let _ = self.save();
    }

    pub fn paths(&self, color: usize) -> Vec<PathBuf> {
        self.map.iter().filter(|(_, c)| **c == color).map(|(p, _)| p.clone()).collect()
    }

    /// The colors that have something, in their order.
    pub fn used(&self) -> Vec<usize> {
        (0..COLORS.len()).filter(|color| self.map.values().any(|c| c == color)).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tags_persist_and_follow_moves() {
        let root = std::env::temp_dir().join(format!("talis-tags-{}", std::process::id()));
        let file = root.join("tags.txt");
        // Written as on Windows and read with the separator of the system the test runs on.
        let p = |text: &str| PathBuf::from(text.replace('\\', std::path::MAIN_SEPARATOR_STR));
        let paths = [r"C:\photos", r"C:\photos\a.jpg", r"C:\photos2\b.jpg"].map(p);
        let mut tags = Tags::load(file.clone());
        tags.set(&paths, Some(3)).unwrap();
        tags.set(&paths[..1], Some(0)).unwrap();
        // Renaming the folder moves what is inside, but not what merely starts the same.
        tags.moved(&p(r"C:\photos"), &p(r"D:\old"));
        let back = Tags::load(file);
        assert_eq!(back.get(&p(r"D:\old")), Some(0));
        assert_eq!(back.paths(3), [r"C:\photos2\b.jpg", r"D:\old\a.jpg"].map(p));
        assert_eq!(back.used(), [0, 3]);
        let mut back = back;
        back.set(&[p(r"D:\old")], None).unwrap();
        assert_eq!(back.used(), [3]);
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn tag_dots_stand_out_in_both_themes() {
        for dark in [true, false] {
            let p = crate::theme::palette(dark);
            for (name, color) in super::COLORS {
                for base in [p.surface, p.chrome] {
                    assert!(crate::theme::contrast(color, base) >= 3.0, "{name}, dark: {dark}");
                }
            }
        }
    }
}
