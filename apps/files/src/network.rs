//! Network locations: a shared folder (`\\server\share`) or a WebDAV server, given a drive letter so that every
//! program sees it. Windows does the connecting (and, if asked, remembers the password).

#[cfg(windows)]
use std::os::windows::ffi::OsStrExt;

use std::path::PathBuf;

use crate::i18n::tr;

#[cfg(windows)]
#[repr(C)]
struct NetResource {
    scope: u32,
    kind: u32,
    display: u32,
    usage: u32,
    local: *const u16,
    remote: *const u16,
    comment: *const u16,
    provider: *const u16,
}

#[cfg(windows)]
#[link(name = "mpr")]
unsafe extern "system" {
    fn WNetAddConnection2W(resource: *const NetResource, password: *const u16, user: *const u16, flags: u32) -> u32;
}

#[cfg(windows)]
unsafe extern "system" {
    fn GetLogicalDrives() -> u32;
}

#[cfg(windows)]
const DISK: u32 = 1;
#[cfg(windows)]
const UPDATE_PROFILE: u32 = 0x1;
#[cfg(windows)]
const COMMAND_LINE: u32 = 0x800;
#[cfg(windows)]
const SAVE_CREDENTIALS: u32 = 0x1000;

/// Letters nobody uses, from E on, in order. Linux has no drive letters: its mounts are folders.
#[cfg(not(windows))]
pub fn free_letters() -> Vec<char> {
    Vec::new()
}

/// Letters nobody uses, from E on, in order.
#[cfg(windows)]
pub fn free_letters() -> Vec<char> {
    let used = unsafe { GetLogicalDrives() };
    ('E'..='Z').filter(|c| used & (1 << (*c as u8 - b'A')) == 0).collect()
}

/// `https://cloud.example.com:8443/remote.php/dav` as the path Windows reaches WebDAV by:
/// `\\cloud.example.com@SSL@8443\remote.php\dav`. Without a scheme it is https.
#[cfg(windows)]
pub fn webdav_path(address: &str, port: Option<u16>) -> String {
    let address = address.trim();
    let (secure, rest) = match address.split_once("://") {
        Some((scheme, rest)) => (!scheme.eq_ignore_ascii_case("http"), rest),
        None => (true, address),
    };
    let (host, path) = rest.split_once('/').unwrap_or((rest, ""));
    // The port can come with the host ("nas:5006").
    let (host, inline) = match host.rsplit_once(':') {
        Some((h, n)) if n.parse::<u16>().is_ok() => (h, n.parse().ok()),
        _ => (host, None),
    };
    let port = port.or(inline).filter(|p| *p != if secure { 443 } else { 80 });
    let mut out = format!(r"\\{host}");
    if secure {
        out.push_str("@SSL");
    }
    if let Some(port) = port {
        out.push_str(&format!("@{port}"));
    }
    for part in path.split('/').filter(|p| !p.is_empty()) {
        out.push('\\');
        out.push_str(part);
    }
    out
}

/// What the typed address is.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Kind {
    Share,
    WebDav,
    /// Needs its own client: only offered where the desktop brings one (Linux).
    Sftp,
}

/// Told from how it is written, so nobody has to choose: `\\nas\photos`, `https://cloud.example.com/dav`, `sftp://host`.
pub fn detect(typed: &str) -> Option<Kind> {
    let typed = typed.trim().to_lowercase();
    match () {
        _ if typed.is_empty() => None,
        _ if typed.starts_with("sftp://") || typed.starts_with("ssh://") => Some(Kind::Sftp),
        _ if typed.starts_with("smb://") => Some(Kind::Share),
        _ if typed.starts_with("http://") || typed.starts_with("https://") || typed.starts_with("webdav") => Some(Kind::WebDav),
        _ if typed.contains(['\\']) || typed.starts_with("//") => Some(Kind::Share),
        // "nas.local/files": a host with a path is a web address.
        _ if typed.contains('/') => Some(Kind::WebDav),
        // A bare name is a server: its shares are asked for next.
        _ => None,
    }
}

/// `\\server\share`, also if it was typed with slashes or without the leading ones.
#[cfg(windows)]
pub fn share_path(typed: &str) -> String {
    format!(r"\\{}", typed.trim().replace('/', r"\").trim_start_matches('\\'))
}

#[cfg(windows)]
fn wide(text: &str) -> Vec<u16> {
    std::ffi::OsStr::new(text).encode_wide().chain(Some(0)).collect()
}

/// What is written as a text with the user and password inside, for the address to connect to.
#[cfg(not(windows))]
fn escaped(text: &str) -> String {
    text.bytes().map(|b| if b.is_ascii_alphanumeric() || b"-._~".contains(&b) { (b as char).to_string() } else { format!("%{b:02X}") }).collect()
}

/// The address a desktop opens it by: `smb://server/share`, `webdavs://cloud/dav`, `sftp://user@host/path`. The account, if any, goes inside.
#[cfg(not(windows))]
pub fn address(typed: &str, kind: Kind, user: &str, password: &str) -> Option<String> {
    let typed = typed.trim();
    let (scheme, rest) = match kind {
        Kind::Share => ("smb", typed.split_once("://").map_or(typed, |(_, rest)| rest).replace('\\', "/").trim_start_matches('/').to_owned()),
        Kind::WebDav => match typed.split_once("://") {
            Some((scheme, rest)) if scheme.eq_ignore_ascii_case("http") => ("webdav", rest.to_owned()),
            Some((_, rest)) => ("webdavs", rest.to_owned()),
            None => ("webdavs", typed.to_owned()),
        },
        Kind::Sftp => ("sftp", typed.split_once("://").map_or(typed, |(_, rest)| rest).to_owned()),
    };
    // An account already written in the address stays, unless one is asked for in the window.
    let (written, host) = rest.rsplit_once('@').map_or(("", rest.as_str()), |(account, host)| (account, host));
    let account = match (user.is_empty(), password.is_empty()) {
        (true, _) if written.is_empty() => String::new(),
        (true, _) => format!("{written}@"),
        (false, true) => format!("{}@", escaped(user)),
        (false, false) => format!("{}:{}@", escaped(user), escaped(password)),
    };
    let rest = host.to_owned();
    (!rest.is_empty()).then(|| format!("{scheme}://{account}{rest}"))
}

/// The address in the shape this system connects to.
#[cfg(windows)]
pub fn address(typed: &str, kind: Kind, _user: &str, _password: &str) -> Option<String> {
    match kind {
        Kind::Share => Some(share_path(typed)),
        Kind::WebDav => Some(webdav_path(typed, None)),
        Kind::Sftp => None,
    }
}

/// Opens `remote` through the desktop's own mounts (KDE's `kio-fuse`): the folder it shows up as comes back.
#[cfg(not(windows))]
pub fn connect(remote: &str, _letter: char, _user: &str, _password: &str, _remember: bool) -> Result<PathBuf, (String, bool)> {
    let out = std::process::Command::new("busctl")
        .args(["--user", "call", "org.kde.KIOFuse", "/org/kde/KIOFuse", "org.kde.KIOFuse.VFS", "mountUrl", "s", remote])
        .output()
        .map_err(|_| (tr("This system has no way to open network locations (KDE's kio-fuse).", "Este sistema no puede abrir ubicaciones de red (falta kio-fuse de KDE).").to_owned(), false))?;
    let said = String::from_utf8_lossy(&out.stderr).to_lowercase();
    if out.status.success() {
        // `s "/run/user/1000/kio-fuse-AbC/smb/server/share"`
        let text = String::from_utf8_lossy(&out.stdout);
        let path = text.trim().strip_prefix("s ").unwrap_or(&text).trim().trim_matches('"').to_owned();
        return match std::path::Path::new(&path).is_dir() {
            true => Ok(PathBuf::from(path)),
            false => Err((tr("It connected, but the folder cannot be read.", "Conectó, pero no se puede leer la carpeta.").to_owned(), false)),
        };
    }
    let wrong_account = ["access denied", "authentication", "permission", "login", "password", "denied", "denegado", "autentic", "permiso", "contraseña", "credencial"].iter().any(|w| said.contains(w));
    Err(match wrong_account {
        true => (tr("The user or the password is wrong.", "El usuario o la contraseña no son correctos.").to_owned(), true),
        false => (tr("That address was not found. Check the name and that the device is on.", "No se encontró esa dirección. Puede que el nombre esté mal o que el equipo esté apagado.").to_owned(), false),
    })
}

/// Connects `remote` as drive `letter`. The error is already written for people; with it comes whether the
/// account is what failed (so the user and password can be asked for).
#[cfg(windows)]
pub fn connect(remote: &str, letter: char, user: &str, password: &str, remember: bool) -> Result<PathBuf, (String, bool)> {
    let (local, remote) = (wide(&format!("{letter}:")), wide(remote));
    let resource = NetResource { scope: 0, kind: DISK, display: 0, usage: 0, local: local.as_ptr(), remote: remote.as_ptr(), comment: std::ptr::null(), provider: std::ptr::null() };
    let (user, password) = (wide(user), wide(password));
    // Without a user, Windows uses the account of the session.
    let user_ptr = if user.len() > 1 { user.as_ptr() } else { std::ptr::null() };
    let password_ptr = if user.len() > 1 { password.as_ptr() } else { std::ptr::null() };
    let mut flags = UPDATE_PROFILE;
    if remember {
        flags |= COMMAND_LINE | SAVE_CREDENTIALS;
    }
    match unsafe { WNetAddConnection2W(&resource, password_ptr, user_ptr, flags) } {
        0 => Ok(PathBuf::from(format!("{letter}:\\"))),
        code => Err((explain(code), matches!(code, 5 | 86 | 1219 | 1326))),
    }
}

#[cfg(windows)]
fn explain(code: u32) -> String {
    match code {
        53 | 67 | 1203 | 1222 => tr("That address was not found. Check the name and that the device is on.", "No se encontró esa dirección. Puede que el nombre esté mal o que el equipo esté apagado.").to_owned(),
        86 | 1326 => tr("The user or the password is wrong.", "El usuario o la contraseña no son correctos.").to_owned(),
        85 => tr("That drive letter is already in use.", "Esa letra de unidad ya está en uso.").to_owned(),
        1219 => tr("Windows already has a connection to that server with another user. Disconnect it first.", "Windows ya tiene una conexión a ese servidor con otro usuario. Desconectala primero.").to_owned(),
        5 => tr("Access denied.", "Acceso denegado.").to_owned(),
        1231 => tr("The server cannot be reached from this network.", "No se puede llegar al servidor desde esta red.").to_owned(),
        code => crate::trf!("Windows could not connect (error {}).", "Windows no pudo conectar (error {}).", code),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(windows)]
    #[test]
    fn addresses_become_windows_paths() {
        assert_eq!(webdav_path("https://cloud.example.com/remote.php/dav/", None), r"\\cloud.example.com@SSL\remote.php\dav");
        assert_eq!(webdav_path("nas.local", Some(5006)), r"\\nas.local@SSL@5006");
        assert_eq!(webdav_path("http://nas:8080/files", None), r"\\nas@8080\files");
        assert_eq!(webdav_path("https://nas:443", None), r"\\nas@SSL");
        assert_eq!(share_path("//server/share"), r"\\server\share");
        assert_eq!(detect(r"\\nas\photos"), Some(Kind::Share));
        assert_eq!(detect("https://x.org/dav"), Some(Kind::WebDav));
        assert_eq!(detect("nas.local/files"), Some(Kind::WebDav));
        assert_eq!(detect("sftp://host"), Some(Kind::Sftp));
        assert_eq!(detect("nas"), None);
        assert_eq!(share_path(r"server\share"), r"\\server\share");
    }

    #[cfg(not(windows))]
    #[test]
    fn addresses_become_urls_with_the_account_inside() {
        assert_eq!(address(r"\\nas\photos", Kind::Share, "", "").as_deref(), Some("smb://nas/photos"));
        assert_eq!(address("smb://nas/photos", Kind::Share, "ana", "p@ss w").as_deref(), Some("smb://ana:p%40ss%20w@nas/photos"));
        assert_eq!(address("https://cloud.example.com/dav", Kind::WebDav, "", "").as_deref(), Some("webdavs://cloud.example.com/dav"));
        assert_eq!(address("http://nas:8080/files", Kind::WebDav, "ana", "").as_deref(), Some("webdav://ana@nas:8080/files"));
        assert_eq!(address("sftp://root@host/etc", Kind::Sftp, "", "").as_deref(), Some("sftp://root@host/etc"));
        assert_eq!(address("sftp://host", Kind::Sftp, "ana", "x").as_deref(), Some("sftp://ana:x@host"));
        assert_eq!(address("smb://", Kind::Share, "", ""), None);
    }
}
