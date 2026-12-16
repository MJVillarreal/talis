//! Updates from GitHub releases. Every program of the suite publishes in the same repository, with tags like
//! `files-v1.2.3`: the newest one of this program, if greater than the running version, is offered; it is
//! downloaded, its SHA-256 is checked and it installs over this one (the downloaded .exe is run with `--update`,
//! which each program has to handle). Uses Windows' `curl.exe`.
//!
//! shortcut: the .exe is not signed; the SHA-256 detects a damaged download, not a compromised account.

use crate::i18n::tr;
use std::{
    fs, io,
    os::windows::process::CommandExt as _,
    path::{Path, PathBuf},
    process::Command,
    time::Duration,
};

use sha2::{Digest as _, Sha256};

/// The repository must be public: it is queried without credentials.
const REPO: &str = "juanigarciadev/talis";

/// Where a program's releases are.
pub struct Source {
    /// The start of its tags: "files" for `files-v1.2.3`.
    pub app: &'static str,
    /// The file of each release that is downloaded (and that, opened by hand, installs).
    pub asset: &'static str,
    /// The running version.
    pub version: &'static str,
}

#[derive(Clone, PartialEq, Debug)]
pub struct Release {
    pub version: String,
    asset: &'static str,
    url: String,
    sha256: String,
    size: u64,
}

/// Where this window's update is at.
#[derive(Default)]
pub enum State {
    #[default]
    Idle,
    Ready(Release),
    Working,
    /// Installed: it has to reopen.
    Done,
    Failed(Release, String),
}

fn curl() -> Command {
    let windows = std::env::var_os("SystemRoot").map_or_else(|| PathBuf::from(r"C:\Windows"), PathBuf::from);
    let mut command = Command::new(windows.join(r"System32\curl.exe"));
    command.creation_flags(0x0800_0000).args(["-fsSL", "--proto", "=https", "-H", "User-Agent: TalisFiles"]);
    command
}

/// The latest published version, if newer than this one. Without network (or releases) there is nothing.
///
/// shortcut: only looks at the last 100 releases of the suite; page through them if it gets that far.
pub fn check(source: &Source) -> Option<Release> {
    latest(source).ok().flatten()
}

/// The same, telling "up to date" from "could not find out": for when someone asks.
pub fn latest(source: &Source) -> io::Result<Option<Release>> {
    Ok(parse(&fetch()?, source))
}

/// The list of releases of the suite, to `parse` for one program or several.
pub fn fetch() -> io::Result<Vec<u8>> {
    let out = curl().args(["--max-time", "20", "-H", "Accept: application/vnd.github+json"]).arg(format!("https://api.github.com/repos/{REPO}/releases?per_page=100")).output()?;
    if !out.status.success() {
        return Err(io::Error::other(tr("could not reach GitHub", "no se pudo consultar GitHub")));
    }
    Ok(out.stdout)
}

/// "v1.2.3" or "1.2.3".
pub fn numbers(version: &str) -> Option<[u64; 3]> {
    let mut parts = version.strip_prefix('v').unwrap_or(version).split('.').map(|p| p.parse().ok());
    let all = [parts.next()??, parts.next()??, parts.next()??];
    parts.next().is_none().then_some(all)
}

pub fn parse(json: &[u8], source: &Source) -> Option<Release> {
    let releases: Vec<serde_json::Value> = serde_json::from_slice(json).ok()?;
    let (version, release) = releases
        .iter()
        .filter(|r| r["draft"] != true && r["prerelease"] != true)
        .filter_map(|r| {
            let version = r["tag_name"].as_str()?.strip_prefix(source.app)?.strip_prefix('-')?;
            Some((numbers(version)?, r))
        })
        .max_by_key(|(version, _)| *version)?;
    if version <= numbers(source.version)? {
        return None;
    }
    let asset = release["assets"].as_array()?.iter().find(|a| a["name"] == source.asset)?;
    let url = asset["browser_download_url"].as_str()?;
    let sha256 = asset["digest"].as_str()?.strip_prefix("sha256:")?;
    // Only downloads from the releases of this repository.
    url.starts_with(&format!("https://github.com/{REPO}/releases/download/")).then(|| Release {
        version: version.map(|n| n.to_string()).join("."),
        asset: source.asset,
        url: url.to_owned(),
        sha256: sha256.to_lowercase(),
        size: asset["size"].as_u64().unwrap_or(0),
    })
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

/// Downloads and checks the release, and lets it install itself over the current one.
pub fn apply(release: &Release) -> io::Result<()> {
    let dir = std::env::temp_dir().join(format!("talis-update-{}", std::process::id()));
    let done = (|| {
        let file = download(release, &dir, |_| {})?;
        if !Command::new(&file).arg("--update").status()?.success() {
            return Err(io::Error::other(tr("installation failed", "no se pudo instalar")));
        }
        Ok(())
    })();
    let _ = fs::remove_dir_all(dir);
    done
}

/// Downloads the release into `dir` and checks it. `percent` is told how far it got.
pub fn download(release: &Release, dir: &Path, percent: impl Fn(u8)) -> io::Result<PathBuf> {
    fs::create_dir_all(dir)?;
    let file = dir.join(release.asset);
    let _ = fs::remove_file(&file);
    let mut child = curl().args(["--max-time", "600", "-o"]).arg(&file).arg(&release.url).spawn()?;
    let status = loop {
        if let Some(status) = child.try_wait()? {
            break status;
        }
        let got = fs::metadata(&file).map_or(0, |m| m.len());
        percent((got * 100 / release.size.max(1)).min(100) as u8);
        std::thread::sleep(Duration::from_millis(100));
    };
    if !status.success() {
        return Err(io::Error::other(tr("download failed", "no se pudo descargar")));
    }
    percent(100);
    if hex(&Sha256::digest(fs::read(&file)?)) != release.sha256 {
        return Err(io::Error::other(tr("the download does not match what was published", "lo descargado no coincide con lo publicado")));
    }
    Ok(file)
}

#[cfg(test)]
mod tests {
    use super::*;

    const FILES: Source = Source { app: "files", asset: "Setup.exe", version: "0.9.1" };

    fn release(tag: &str, url: &str) -> String {
        format!(r#"{{"tag_name":"{tag}","assets":[{{"name":"Setup.exe","browser_download_url":"{url}","digest":"sha256:AB12"}}]}}"#)
    }

    #[test]
    #[ignore = "downloads from GitHub"]
    fn downloads_the_latest_and_reports_progress() {
        let source = Source { app: "shot", asset: "TalisShot-Setup.exe", version: "0.0.0" };
        let release = latest(&source).unwrap().expect("a release");
        let dir = std::env::temp_dir().join(format!("talis-download-{}", std::process::id()));
        let last = std::cell::Cell::new(0);
        let file = download(&release, &dir, |p| last.set(p)).unwrap();
        assert!(release.size > 0 && file.is_file());
        assert_eq!(last.get(), 100);
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn only_offers_newer_versions_of_this_program_from_this_repository() {
        let url = format!("https://github.com/{REPO}/releases/download/x/Setup.exe");
        let list = |tags: &[&str]| format!("[{}]", tags.iter().map(|t| release(t, &url)).collect::<Vec<_>>().join(",")).into_bytes();
        // The newest of this program, whatever the order and however many other programs release.
        let found = parse(&list(&["notes-v9.0.0", "files-v0.9.5", "files-v0.10.0"]), &FILES).unwrap();
        assert_eq!((found.version.as_str(), found.sha256.as_str()), ("0.10.0", "ab12"));
        assert_eq!(parse(&list(&["files-v0.9.1", "notes-v9.0.0", "v9.0.0"]), &FILES), None);
        let elsewhere = format!("[{}]", release("files-v9.0.0", "https://example.com/x.exe"));
        assert_eq!(parse(elsewhere.as_bytes(), &FILES), None);
        assert_eq!(parse(br#"{"message":"Not Found"}"#, &FILES), None);
        assert_eq!(hex(&Sha256::digest(b"abc"))[..8], *"ba7816bf");
    }
}
