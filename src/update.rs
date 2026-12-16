//! Actualizaciones desde las "releases" de GitHub. La versión es la de `Cargo.toml`: si la última publicada es
//! mayor, se ofrece; se descarga, se comprueba su SHA-256 y se instala encima. Usa el `curl.exe` de Windows.
//!
//! shortcut: el .exe no va firmado; el SHA-256 detecta una descarga dañada, no una cuenta comprometida.

use std::{
    fs, io,
    os::windows::process::CommandExt as _,
    path::PathBuf,
    process::Command,
};

use sha2::{Digest as _, Sha256};

/// El repositorio tiene que ser público: se consulta sin credenciales.
const REPO: &str = "juanigarciadev/talis-files";
/// El archivo de cada release que se descarga (y que, abierto a mano, instala).
const ASSET: &str = "TalisFiles-Setup.exe";
pub const VERSION: &str = env!("CARGO_PKG_VERSION");

#[derive(Clone, PartialEq, Debug)]
pub struct Release {
    pub version: String,
    url: String,
    sha256: String,
}

/// En qué va la actualización de esta ventana.
#[derive(Default)]
pub enum State {
    #[default]
    Idle,
    Ready(Release),
    Working,
    /// Instalada: hay que reabrir.
    Done,
    Failed(Release, String),
}

fn curl() -> Command {
    let windows = std::env::var_os("SystemRoot").map_or_else(|| PathBuf::from(r"C:\Windows"), PathBuf::from);
    let mut command = Command::new(windows.join(r"System32\curl.exe"));
    command.creation_flags(0x0800_0000).args(["-fsSL", "--proto", "=https", "-H", "User-Agent: TalisFiles"]);
    command
}

/// La última versión publicada, si es más nueva que esta. Sin red (o sin releases) no hay nada.
pub fn check() -> Option<Release> {
    let out = curl().args(["--max-time", "20", "-H", "Accept: application/vnd.github+json"]).arg(format!("https://api.github.com/repos/{REPO}/releases/latest")).output().ok()?;
    parse(&out.stdout, VERSION)
}

/// "v1.2.3" o "1.2.3".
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
    // Solo se descarga de las releases de este repositorio.
    url.starts_with(&format!("https://github.com/{REPO}/releases/download/")).then(|| Release {
        version: tag.trim_start_matches('v').to_owned(),
        url: url.to_owned(),
        sha256: sha256.to_lowercase(),
    })
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

/// Descarga y comprueba la release, y deja que ella misma se instale sobre la actual.
pub fn apply(release: &Release) -> io::Result<()> {
    let dir = std::env::temp_dir().join(format!("talis-update-{}", std::process::id()));
    fs::create_dir_all(&dir)?;
    let file = dir.join(ASSET);
    let done = (|| {
        if !curl().args(["--max-time", "600", "-o"]).arg(&file).arg(&release.url).status()?.success() {
            return Err(io::Error::other("no se pudo descargar"));
        }
        if hex(&Sha256::digest(fs::read(&file)?)) != release.sha256 {
            return Err(io::Error::other("lo descargado no coincide con lo publicado"));
        }
        if !Command::new(&file).arg("--actualizar").status()?.success() {
            return Err(io::Error::other("no se pudo instalar"));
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
    fn solo_ofrece_versiones_mayores_de_este_repositorio() {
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
