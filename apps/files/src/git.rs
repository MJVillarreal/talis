//! Git status of what is in a folder, asked to the installed `git`.

use crate::i18n::tr;
use std::{collections::HashMap, os::windows::process::CommandExt as _, path::Path, process::Command};

/// From least to most urgent: a folder shows the most urgent state of what it holds.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum State {
    Staged,
    New,
    Modified,
    Conflict,
}

impl State {
    pub fn label(self) -> &'static str {
        match self {
            State::Staged => tr("Staged", "Preparado"),
            State::New => tr("New", "Nuevo"),
            State::Modified => tr("Modified", "Modificado"),
            State::Conflict => tr("Conflict", "Conflicto"),
        }
    }
}

fn git(dir: &Path, args: &[&str]) -> Option<String> {
    const NO_WINDOW: u32 = 0x0800_0000;
    // No optional locks: `status` does not write to the repository (no clashes with others, no spurious reloads).
    let out = Command::new("git").arg("--no-optional-locks").arg("-C").arg(dir).args(args).creation_flags(NO_WINDOW).output().ok()?;
    out.status.success().then(|| String::from_utf8_lossy(&out.stdout).into_owned())
}

/// By name, the state of each item of `dir` with changes. Empty outside a repository.
///
/// shortcut: a change in a subfolder is not seen until reload, because only the open folder is watched.
pub fn status(dir: &Path) -> HashMap<String, State> {
    // Without a `.git` above, no process is started.
    if !dir.ancestors().any(|a| a.join(".git").exists()) {
        return HashMap::new();
    }
    let prefix = git(dir, &["rev-parse", "--show-prefix"]);
    // The folder may come from a download: its own configuration must not make `status` run programs.
    // shortcut: filters set in the repository itself are off, so its filtered files may show as modified.
    let scoped = git(dir, &["config", "--show-scope", "--name-only", "--get-regexp", r"^filter\."]).unwrap_or_default();
    let mut off = vec!["core.fsmonitor=false".to_owned()];
    for (scope, key) in scoped.lines().filter_map(|line| line.split_once('\t')) {
        if let ("local" | "worktree", Some((filter, _))) = (scope, key.rsplit_once('.')) {
            off.extend(["clean=", "process=", "required=false"].map(|value| format!("{filter}.{value}")));
        }
    }
    let mut args: Vec<&str> = off.iter().flat_map(|value| ["-c", value]).collect();
    // `dirty`: looking inside submodules would read their configuration too.
    args.extend(["status", "--porcelain=v1", "-z", "--ignore-submodules=dirty", "--", "."]);
    let listed = git(dir, &args);
    match (prefix, listed) {
        (Some(prefix), Some(listed)) => parse(&listed, prefix.trim()),
        _ => HashMap::new(),
    }
}

/// `porcelain` is the output of `status -z`, with paths from the root; `prefix`, the folder from the root.
fn parse(porcelain: &str, prefix: &str) -> HashMap<String, State> {
    let mut found: HashMap<String, State> = HashMap::new();
    let mut fields = porcelain.split('\0');
    while let Some(field) = fields.next() {
        let (Some(code), Some(path)) = (field.get(..2), field.get(3..)) else {
            continue;
        };
        // A rename carries the previous name right after.
        if code.contains(['R', 'C']) {
            fields.next();
        }
        let state = match code.as_bytes() {
            b"??" => State::New,
            b"AA" | b"DD" => State::Conflict,
            _ if code.contains('U') => State::Conflict,
            [_, b' '] => State::Staged,
            _ => State::Modified,
        };
        let Some(name) = path.strip_prefix(prefix).and_then(|p| p.split('/').next()).filter(|n| !n.is_empty()) else {
            continue;
        };
        let best = found.entry(name.to_owned()).or_insert(state);
        *best = (*best).max(state);
    }
    found
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_item_shows_the_most_urgent() {
        let out = " M src/a.rs\0?? src/new/\0A  src/b.rs\0 M src/sub/c.rs\0?? src/sub/d.rs\0R  src/e.rs\0src/old.rs\0UU src/f.rs\0 M outside.txt\0";
        let found = parse(out, "src/");
        let expect = [("a.rs", State::Modified), ("new", State::New), ("b.rs", State::Staged), ("sub", State::Modified), ("e.rs", State::Staged), ("f.rs", State::Conflict)];
        assert_eq!(found, expect.map(|(n, s)| (n.to_owned(), s)).into_iter().collect());
        assert_eq!(parse(" M a\0", "").get("a"), Some(&State::Modified));
    }

    #[test]
    fn in_a_real_repository() {
        let root = std::env::temp_dir().join(format!("talis-git-{}", std::process::id()));
        std::fs::create_dir_all(root.join("inside")).unwrap();
        git(&root, &["init", "-q"]).expect("git installed");
        std::fs::write(root.join("inside").join("año.txt"), "x").unwrap();
        assert_eq!(status(&root).get("inside"), Some(&State::New));
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn the_repository_cannot_make_it_run_programs() {
        let root = std::env::temp_dir().join(format!("talis-git-evil-{}", std::process::id()));
        let repo = root.join("repo");
        std::fs::create_dir_all(&repo).unwrap();
        git(&repo, &["init", "-q"]).expect("git installed");
        std::fs::write(repo.join("a.txt"), "a").unwrap();
        git(&repo, &["add", "a.txt"]).unwrap();
        git(&repo, &["config", "core.fsmonitor", "echo x > ../fsmonitor.ran; false"]).unwrap();
        git(&repo, &["config", "filter.p.clean", "echo x > ../filter.ran; cat"]).unwrap();
        std::fs::write(repo.join(".git/info/attributes"), "* filter=p").unwrap();
        // A different size, so that `status` has to look at the content.
        std::fs::write(repo.join("a.txt"), "changed").unwrap();
        assert!(status(&repo).contains_key("a.txt"));
        assert!(!root.join("fsmonitor.ran").exists() && !root.join("filter.ran").exists());
        let _ = std::fs::remove_dir_all(root);
    }
}
