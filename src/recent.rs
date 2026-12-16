//! Los archivos abiertos hace poco: los accesos directos que Windows deja en "Recent", también por lo que se
//! abre desde otros programas. Si el usuario lo desactivó en Windows, no hay ninguno.

use std::{
    fs,
    os::windows::ffi::OsStrExt as _,
    path::{Path, PathBuf},
};

/// Apunta en Windows que se ha abierto `path`.
pub fn note(path: &Path) {
    #[link(name = "shell32")]
    unsafe extern "system" {
        fn SHAddToRecentDocs(flags: u32, path: *const u16);
    }
    const PATHW: u32 = 3;
    let wide: Vec<u16> = path.as_os_str().encode_wide().chain(Some(0)).collect();
    unsafe { SHAddToRecentDocs(PATHW, wide.as_ptr()) };
}

/// Como mucho `limit` archivos que sigan existiendo, del último al primero.
pub fn files(limit: usize) -> Vec<PathBuf> {
    let Some(dir) = std::env::var_os("APPDATA").map(|d| PathBuf::from(d).join(r"Microsoft\Windows\Recent")) else {
        return Vec::new();
    };
    let mut links: Vec<_> = fs::read_dir(dir)
        .into_iter()
        .flatten()
        .filter_map(Result::ok)
        .filter(|e| e.path().extension().is_some_and(|x| x.eq_ignore_ascii_case("lnk")))
        .filter_map(|e| Some((e.metadata().ok()?.modified().ok()?, e.path())))
        .collect();
    links.sort_by(|a, b| b.0.cmp(&a.0));
    let mut seen = std::collections::HashSet::new();
    links
        .into_iter()
        .filter_map(|(_, link)| target(&fs::read(link).ok()?))
        .filter(|path| path.is_file() && seen.insert(path.clone()))
        .take(limit)
        .collect()
}

/// A qué archivo local apunta un `.lnk` (formato MS-SHLLINK). Los de red se omiten: comprobar si existen
/// puede dejar la ventana esperando.
///
/// shortcut: sin la variante Unicode, las letras se leen como Latin-1; vale para el español.
fn target(link: &[u8]) -> Option<PathBuf> {
    let short = |at: usize| Some(u16::from_le_bytes(link.get(at..at + 2)?.try_into().ok()?) as usize);
    let long = |at: usize| Some(u32::from_le_bytes(link.get(at..at.checked_add(4)?)?.try_into().ok()?) as usize);
    let flags = long(0x14)?;
    // Cabecera de 0x4C bytes y con la sección "LinkInfo".
    if long(0)? != 0x4C || flags & 2 == 0 {
        return None;
    }
    let mut info = 0x4C;
    if flags & 1 != 0 {
        info += 2 + short(info)?;
    }
    if long(info + 8)? & 1 == 0 {
        return None;
    }
    let wide = long(info + 4)? >= 0x24;
    let text = |field: usize| -> Option<String> {
        let start = info.checked_add(long(info + field)?)?;
        let rest = link.get(start..)?;
        Some(if wide {
            let units: Vec<u16> = rest.chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).take_while(|&u| u != 0).collect();
            String::from_utf16_lossy(&units)
        } else {
            rest.iter().take_while(|&&b| b != 0).map(|&b| char::from(b)).collect()
        })
    };
    let (base, suffix) = if wide { (28, 32) } else { (16, 24) };
    let path = text(base)? + &text(suffix)?;
    (!path.is_empty()).then(|| PathBuf::from(path))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lee_el_destino_de_un_acceso_directo() {
        let mut link = vec![0u8; 0x4C];
        link[0] = 0x4C;
        link[0x14] = 3; // con lista de identificadores y LinkInfo
        link.extend([4, 0, 9, 9, 9, 9]);
        let base = b"C:\\Informaci\xf3n\\a.txt\0";
        let mut info = Vec::new();
        for value in [0u32, 0x1C, 1, 0, 0x1C, 0, 0x1C + base.len() as u32] {
            info.extend(value.to_le_bytes());
        }
        info.extend(base);
        info.push(0);
        link.extend(info);
        assert_eq!(target(&link), Some(PathBuf::from("C:\\Información\\a.txt")));
        // Cortado o sin ser un acceso directo, nada.
        assert_eq!(target(&link[..0x60]), None);
        assert_eq!(target(b"hola"), None);
    }
}
