//! Updates from GitHub releases. Every program of the suite publishes in the same repository, with tags like
//! `files-v1.2.3`: the newest one of this program, if greater than the running version, is offered; it is
//! downloaded, its SHA-256 is checked and it installs over this one (the downloaded .exe is run with `--update`,
//! which each program has to handle). Uses `curl` (Windows' `curl.exe`).
//!
//! Every release file is signed (minisign, Ed25519) with a key that only the owner holds, and the public half is in
//! this file: a download is only run if its signature is valid, so a compromised GitHub account or a swapped file
//! cannot make the programs install something that was not published with the key. The SHA-256 also detects a
//! damaged download. Releases without a `.minisig` next to the installer are not offered.

use crate::i18n::tr;
use std::{
    fs, io,
    path::{Path, PathBuf},
    process::Command,
    time::Duration,
};

use sha2::{Digest as _, Sha256};

/// The repository must be public: it is queried without credentials.
const REPO: &str = "juanigarciadev/talis";

/// The public key the releases are signed with (made by `talis-sign keygen`; the secret one is not in the repository).
const PUBLIC_KEY: &str = "RWRNVVm7bs+edPvyS0nENPz8ELTvNERWS7312Wh2HD04uNSdKbih90o3";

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
    /// Where the signature of the installer is.
    signature_url: String,
    sha256: String,
    size: u64,
}

/// What a running update is doing, to show it.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Stage {
    /// Percent downloaded.
    Downloading(u8),
    /// Downloaded and checked: its installer is running.
    Installing,
}

/// Where this window's update is at.
#[derive(Default)]
pub enum State {
    #[default]
    Idle,
    Ready(Release),
    Working(Stage),
    /// Installed: it has to reopen.
    Done,
    Failed(Release, String),
}

#[cfg(windows)]
fn curl() -> Command {
    use std::os::windows::process::CommandExt as _;
    let windows = std::env::var_os("SystemRoot").map_or_else(|| PathBuf::from(r"C:\Windows"), PathBuf::from);
    let mut command = Command::new(windows.join(r"System32\curl.exe"));
    command.creation_flags(0x0800_0000).args(["-fsSL", "--proto", "=https", "-H", "User-Agent: TalisFiles"]);
    command
}

/// The `curl` every Linux has, from the `PATH`.
#[cfg(not(windows))]
fn curl() -> Command {
    let mut command = Command::new("curl");
    command.args(["-fsSL", "--proto", "=https", "-H", "User-Agent: TalisFiles"]);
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
    let signature = release["assets"].as_array()?.iter().find(|a| a["name"].as_str() == Some(&format!("{}.minisig", source.asset)))?;
    let signature_url = signature["browser_download_url"].as_str()?;
    // Only downloads from the releases of this repository.
    let trusted = format!("https://github.com/{REPO}/releases/download/");
    (url.starts_with(&trusted) && signature_url.starts_with(&trusted)).then(|| Release {
        version: version.map(|n| n.to_string()).join("."),
        asset: source.asset,
        url: url.to_owned(),
        signature_url: signature_url.to_owned(),
        sha256: sha256.to_lowercase(),
        size: asset["size"].as_u64().unwrap_or(0),
    })
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

/// Downloads and checks the release, and lets it install itself over the current one.
pub fn apply(release: &Release, stage: impl Fn(Stage)) -> io::Result<()> {
    let dir = std::env::temp_dir().join(format!("talis-update-{}", std::process::id()));
    let done = (|| {
        // Told only when the percent changes.
        let last = std::cell::Cell::new(255);
        let file = download(release, &dir, |p| {
            if last.replace(p) != p {
                stage(Stage::Downloading(p));
            }
        })?;
        stage(Stage::Installing);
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
    let bytes = fs::read(&file)?;
    if hex(&Sha256::digest(&bytes)) != release.sha256 {
        return Err(io::Error::other(tr("the download does not match what was published", "lo descargado no coincide con lo publicado")));
    }
    let signature = curl().args(["--max-time", "30"]).arg(&release.signature_url).output()?;
    if !signature.status.success() {
        return Err(io::Error::other(tr("could not download the signature", "no se pudo descargar la firma")));
    }
    verify(&bytes, &String::from_utf8_lossy(&signature.stdout))?;
    // A download has no permission to run until it is checked.
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt as _;
        fs::set_permissions(&file, fs::Permissions::from_mode(0o755))?;
    }
    Ok(file)
}

/// Is `signature` (the text of a `.minisig`) a valid signature of `bytes` by the key of the suite?
pub fn verify(bytes: &[u8], signature: &str) -> io::Result<()> {
    let wrong = || io::Error::other(tr("the signature is not valid: this file was not published by Talis", "la firma no es válida: este archivo no lo publicó Talis"));
    let key = minisign_verify::PublicKey::from_base64(PUBLIC_KEY).map_err(|_| wrong())?;
    let signature = minisign_verify::Signature::decode(signature).map_err(|_| wrong())?;
    key.verify(bytes, &signature, false).map_err(|_| wrong())
}

#[cfg(test)]
mod tests {
    use super::*;

    const FILES: Source = Source { app: "files", asset: "Setup.exe", version: "0.9.1" };

    fn release(tag: &str, url: &str) -> String {
        format!(r#"{{"tag_name":"{tag}","assets":[{{"name":"Setup.exe","browser_download_url":"{url}","digest":"sha256:AB12"}},{{"name":"Setup.exe.minisig","browser_download_url":"{url}.minisig"}}]}}"#)
    }

    /// The text `b"talis"` signed with the real key.
    const SIGNED: &str = "untrusted comment: Talis release\nRURNVVm7bs+edN9VfaSh5/g3xLknRUf2DcGmt38m38we6LRjHHpZpBsLWbBRhBrVuEwY9i0A/GGTgf2yL7K+44vHVGE0SLhJEg0=\ntrusted comment: file:vector.bin\nHalFK5Zt4m3N7u5NXKK8FgZEovXUwuHiDQzDSnrAkHQA6NPLJ2Pid9AgwmSU/gqx/MTGWhDx23KFgoxfX3xZDw==\n";

    #[test]
    fn only_what_the_owner_signed_is_accepted() {
        assert!(verify(b"talis", SIGNED).is_ok());
        // Another content, a damaged signature or none at all.
        assert!(verify(b"talis!", SIGNED).is_err());
        assert!(verify(b"talis", &SIGNED.replace("RURNVV", "RURNVW")).is_err());
        assert!(verify(b"talis", "").is_err());
    }

    #[test]
    fn a_release_without_its_signature_is_not_offered() {
        let url = format!("https://github.com/{REPO}/releases/download/x/Setup.exe");
        let unsigned = format!(r#"[{{"tag_name":"files-v9.0.0","assets":[{{"name":"Setup.exe","browser_download_url":"{url}","digest":"sha256:AB12"}}]}}]"#);
        assert_eq!(parse(unsigned.as_bytes(), &FILES), None);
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
