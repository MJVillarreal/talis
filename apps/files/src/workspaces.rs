//! Named groups of tabs, saved to open them again. Its own file beside the settings: every window saves
//! its state on closing, and that would overwrite what another one added.

use std::{fs, io, path::PathBuf};

#[derive(Clone, Debug, PartialEq)]
pub struct Workspace {
    pub name: String,
    pub tabs: Vec<PathBuf>,
}

fn file() -> PathBuf {
    crate::config::file().with_file_name("workspaces.txt")
}

pub fn load() -> Vec<Workspace> {
    parse(&fs::read_to_string(file()).unwrap_or_default())
}

pub fn save(all: &[Workspace]) -> io::Result<()> {
    let file = file();
    file.parent().map_or(Ok(()), fs::create_dir_all)?;
    fs::write(file, text(all))
}

fn parse(saved: &str) -> Vec<Workspace> {
    let mut all: Vec<Workspace> = Vec::new();
    for line in saved.lines() {
        match line.split_once('=') {
            Some(("workspace", name)) => all.push(Workspace { name: name.to_owned(), tabs: Vec::new() }),
            Some(("tab", path)) => {
                if let Some(last) = all.last_mut() {
                    last.tabs.push(path.into());
                }
            }
            _ => {}
        }
    }
    all
}

fn text(all: &[Workspace]) -> String {
    all.iter().map(|w| format!("workspace={}\n", w.name) + &w.tabs.iter().map(|t| format!("tab={}\n", t.display())).collect::<String>()).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_is_saved_reads_back() {
        let all = vec![
            Workspace { name: "work = fun".into(), tabs: vec![r"C:\a".into(), "This PC".into()] },
            Workspace { name: "empty".into(), tabs: Vec::new() },
        ];
        assert_eq!(parse(&text(&all)), all);
        assert_eq!(parse("tab=C:\\orphan\nnonsense"), Vec::new());
    }
}
