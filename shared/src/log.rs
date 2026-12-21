//! A small log kept in the program's data folder (`talis.log`) and the problem report built from it.
//!
//! The log never holds file or folder names: only what happened (the kind of error, its code, what kind of place
//! it was on). The report is shown to the person before anything is sent, and nothing is sent by the program: it is
//! copied to the clipboard and a GitHub form opens, which the person submits.

use std::{
    fs,
    io::Write as _,
    path::{Path, PathBuf},
    sync::OnceLock,
    time::{SystemTime, UNIX_EPOCH},
};

static FILE: OnceLock<PathBuf> = OnceLock::new();

/// Above this size the oldest half is dropped when starting.
const LIMIT: u64 = 256 * 1024;
/// What of the report fits in the address of the GitHub form (the rest goes by the clipboard).
const URL_BODY: usize = 5500;

/// Starts logging into `dir/talis.log` and records panics (where they happened and a short message).
pub fn init(dir: &Path) {
    let file = dir.join("talis.log");
    let _ = fs::create_dir_all(dir);
    if fs::metadata(&file).is_ok_and(|m| m.len() > LIMIT) {
        if let Ok(text) = fs::read_to_string(&file) {
            let half = text.len() / 2;
            let start = text[half..].find('\n').map_or(text.len(), |at| half + at + 1);
            let _ = fs::write(&file, &text[start..]);
        }
    }
    if FILE.set(file).is_ok() {
        let previous = std::panic::take_hook();
        std::panic::set_hook(Box::new(move |info| {
            let place = info.location().map(|l| format!("{}:{}", l.file(), l.line())).unwrap_or_default();
            let message = info.payload().downcast_ref::<&str>().map(|s| (*s).to_owned()).or_else(|| info.payload().downcast_ref::<String>().cloned()).unwrap_or_default();
            note("PANIC", &format!("at {place}: {}", message.chars().take(160).collect::<String>()));
            previous(info);
        }));
    }
}

/// Adds a line. Never put file or folder names in `what`.
pub fn note(level: &str, what: &str) {
    let Some(file) = FILE.get() else { return };
    let when = SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs());
    let line = format!("{when} {level} {}\n", what.replace('\n', " "));
    let _ = fs::OpenOptions::new().create(true).append(true).open(file).and_then(|mut f| f.write_all(line.as_bytes()));
}

/// The last `max` lines that are warnings, errors or panics, oldest first.
pub fn recent(max: usize) -> Vec<String> {
    let text = FILE.get().and_then(|f| fs::read_to_string(f).ok()).unwrap_or_default();
    let mut lines: Vec<String> = text.lines().filter(|l| l.split(' ').nth(1).is_some_and(|level| matches!(level, "WARN" | "ERROR" | "PANIC"))).map(str::to_owned).collect();
    let extra = lines.len().saturating_sub(max);
    lines.drain(..extra);
    lines
}

/// "Fedora Linux 45 (Workstation Edition), kernel 7.2.11", read from `/etc/os-release` and `/proc`.
#[cfg(not(windows))]
pub fn system_version() -> String {
    let release = fs::read_to_string("/etc/os-release").unwrap_or_default();
    let name = release.lines().find_map(|l| l.strip_prefix("PRETTY_NAME=")).map_or("Linux", |v| v.trim_matches('"'));
    let kernel = fs::read_to_string("/proc/sys/kernel/osrelease").unwrap_or_default();
    let session = std::env::var("XDG_SESSION_TYPE").unwrap_or_default();
    format!("{name}, kernel {}{}", kernel.trim(), if session.is_empty() { String::new() } else { format!(", {session}") })
}

/// "Windows 10 22H2 (build 19045.5555)", read from the registry.
#[cfg(windows)]
pub fn system_version() -> String {
    use std::{os::windows::process::CommandExt as _, process::Command};
    let query = |name: &str| {
        let out = Command::new("reg.exe").args(["query", r"HKLM\SOFTWARE\Microsoft\Windows NT\CurrentVersion", "/v", name]).creation_flags(0x0800_0000).output().ok()?;
        let text = String::from_utf8_lossy(&out.stdout).into_owned();
        text.lines().find(|l| l.contains(name)).map(|l| l.split("REG_").nth(1).unwrap_or_default().splitn(2, char::is_whitespace).nth(1).unwrap_or_default().trim().to_owned())
    };
    let build = query("CurrentBuildNumber").unwrap_or_default();
    // The product name says "Windows 10" also on Windows 11: from build 22000 on it is 11.
    let name = if build.parse::<u32>().is_ok_and(|b| b >= 22000) { "Windows 11".to_owned() } else { query("ProductName").unwrap_or_else(|| "Windows".to_owned()) };
    format!("{name} {} (build {build}.{})", query("DisplayVersion").unwrap_or_default(), query("UBR").map(|n| u32::from_str_radix(n.trim_start_matches("0x"), 16).unwrap_or(0).to_string()).unwrap_or_default())
}

/// The text of the report: what the program and the system are, what the caller adds and the last problems.
pub fn report(app: &str, version: &str, installed: bool, extra: &[(&str, String)]) -> String {
    let mut out = format!("**{app} {version}**{}\n\n", if installed { "" } else { " (not installed: a build or a download)" });
    out.push_str(&format!("- {}: {}\n- Architecture: {}\n", if cfg!(windows) { "Windows" } else { "System" }, system_version(), std::env::consts::ARCH));
    for (name, value) in extra {
        out.push_str(&format!("- {name}: {value}\n"));
    }
    let problems = recent(30);
    out.push_str("\n**What happened**\n\n(write here what you did and what you expected)\n\n**Latest warnings and errors**\n\n```\n");
    if problems.is_empty() {
        out.push_str("none\n");
    }
    for line in problems {
        out.push_str(&line);
        out.push('\n');
    }
    out.push_str("```\n");
    out
}

/// The address of the new-issue form with the report filled in, cut to what fits.
pub fn issue_url(repo: &str, title: &str, report: &str) -> String {
    let mut body = report.to_owned();
    while encode(&body).len() > URL_BODY {
        let keep = body.len() * 9 / 10;
        body.truncate(body.char_indices().map(|(i, _)| i).take_while(|i| *i <= keep).last().unwrap_or(0));
    }
    format!("https://github.com/{repo}/issues/new?title={}&body={}", encode(title), encode(&body))
}

fn encode(text: &str) -> String {
    text.bytes().map(|b| if b.is_ascii_alphanumeric() || b"-_.~".contains(&b) { (b as char).to_string() } else { format!("%{b:02X}") }).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_form_address_holds_the_report_cut_to_fit() {
        let url = issue_url("a/b", "Problem: x", &"line é\n".repeat(2000));
        assert!(url.starts_with("https://github.com/a/b/issues/new?title=Problem%3A%20x&body=") || url.contains("title=Problem%3A%20x"));
        assert!(url.len() < 6500, "{}", url.len());
        assert!(!url.contains(' ') && !url.contains('\n'));
    }

    #[test]
    fn only_problems_are_listed_and_the_oldest_go_first() {
        let dir = std::env::temp_dir().join(format!("talis-log-{}", std::process::id()));
        init(&dir);
        note("INFO", "started");
        for n in 0..5 {
            note("WARN", &format!("copy {n}"));
        }
        note("ERROR", "last");
        let found = recent(3);
        assert_eq!(found.len(), 3);
        assert!(found[0].ends_with("copy 3") && found[2].ends_with("last"));
        let _ = fs::remove_dir_all(dir);
    }
}
