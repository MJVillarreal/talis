//! Updates from GitHub releases. The version is the one in `Cargo.toml`: if the latest published one is
//! greater, it is offered; it is downloaded, its SHA-256 is checked and it installs over this one. Uses Windows' `curl.exe`.
//!
//! shortcut: the .exe is not signed; the SHA-256 detects a damaged download, not a compromised account.

use crate::i18n::tr;
use std::{
    fs, io,
    os::windows::process::CommandExt as _,
    path::PathBuf,
    process::Command,
};

use sha2::{Digest as _, Sha256};

/// The repository must be public: it is queried without credentials.
const REPO: &str = "juanigarciadev/talis-files";
/// The file of each release that is downloaded (and that, opened by hand, installs).
const ASSET: &str = "TalisFiles-Setup.exe";
pub const VERSION: &str = env!("CARGO_PKG_VERSION");

#[derive(Clone, PartialEq, Debug)]
pub struct Release {
    pub version: String,
    url: String,
    sha256: String,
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
pub fn check() -> Option<Release> {
    let out = curl().args(["--max-time", "20", "-H", "Accept: application/vnd.github+json"]).arg(format!("https://api.github.com/repos/{REPO}/releases/latest")).output().ok()?;
    parse(&out.stdout, VERSION)
}

/// "v1.2.3" or "1.2.3".
fn numbers(version: &str) -> Option<[u64; 3]> {
    let mut parts = version.strip_prefix('v').unwrap_or(version).split('.').map(|p| p.parse().ok());
    let all = [parts.next()??, parts.next()??, parts.next()??];
    parts.next().is_none().then_some(all)
}

fn parse(json: &[u8], current: &str) -> Option<Release> {
    let release: serde_json::Value = serde_json::from_slice(json).ok()?;
    let tag = release["tag_name"].as_str()?;
    if numbers(tag)? <= numbers(current)? {
        return None;
    }
    let asset = release["assets"].as_array()?.iter().find(|a| a["name"] == ASSET)?;
    let url = asset["browser_download_url"].as_str()?;
    let sha256 = asset["digest"].as_str()?.strip_prefix("sha256:")?;
    // Only downloads from the releases of this repository.
    url.starts_with(&format!("https://github.com/{REPO}/releases/download/")).then(|| Release {
        version: tag.trim_start_matches('v').to_owned(),
        url: url.to_owned(),
        sha256: sha256.to_lowercase(),
    })
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

/// Downloads and checks the release, and lets it install itself over the current one.
pub fn apply(release: &Release) -> io::Result<()> {
    let dir = std::env::temp_dir().join(format!("talis-update-{}", std::process::id()));
    fs::create_dir_all(&dir)?;
    let file = dir.join(ASSET);
    let done = (|| {
        if !curl().args(["--max-time", "600", "-o"]).arg(&file).arg(&release.url).status()?.success() {
            return Err(io::Error::other(tr("download failed", "no se pudo descargar")));
        }
        if hex(&Sha256::digest(fs::read(&file)?)) != release.sha256 {
            return Err(io::Error::other(tr("the download does not match what was published", "lo descargado no coincide con lo publicado")));
        }
        if !Command::new(&file).arg("--update").status()?.success() {
            return Err(io::Error::other(tr("installation failed", "no se pudo instalar")));
        }
        Ok(())
    })();
    let _ = fs::remove_dir_all(dir);
    done
}

#[cfg(test)]
mod tests {
    use super::*;

    fn answer(tag: &str, url: &str) -> Vec<u8> {
        format!(r#"{{"tag_name":"{tag}","assets":[{{"name":"{ASSET}","browser_download_url":"{url}","digest":"sha256:AB12"}}]}}"#).into_bytes()
    }

    #[test]
    fn only_offers_newer_versions_from_this_repository() {
        let url = format!("https://github.com/{REPO}/releases/download/v0.10.0/{ASSET}");
        let found = parse(&answer("v0.10.0", &url), "0.9.1").unwrap();
        assert_eq!((found.version.as_str(), found.sha256.as_str()), ("0.10.0", "ab12"));
        assert_eq!(parse(&answer("v0.10.0", &url), "0.10.0"), None);
        assert_eq!(parse(&answer("v0.9.0", &url), "0.10.0"), None);
        assert_eq!(parse(&answer("v9.0.0", "https://example.com/x.exe"), "0.1.0"), None);
        assert_eq!(parse(br#"{"message":"Not Found"}"#, "0.1.0"), None);
        assert_eq!(hex(&Sha256::digest(b"abc"))[..8], *"ba7816bf");
    }
}
