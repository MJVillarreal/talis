//! Dónde está lo que vive en OneDrive: solo en la nube o también en este equipo. Sin OneDrive no se marca nada.
//! Saberlo sale de los atributos del archivo: mirarlos no lo descarga.

use std::{
    path::{Path, PathBuf},
    sync::LazyLock,
};

const OFFLINE: u32 = 0x1000;
const PINNED: u32 = 0x0008_0000;
const UNPINNED: u32 = 0x0010_0000;
const RECALL_ON_DATA_ACCESS: u32 = 0x0040_0000;

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum State {
    /// Solo en la nube: abrirlo lo descarga.
    Online,
    /// Descargado; Windows puede liberarlo si hace falta sitio.
    Local,
    /// "Mantener siempre en este dispositivo".
    Pinned,
}

/// Leer el contenido lo descargaría (de OneDrive o de cualquier otra nube).
pub fn online_only(attributes: u32) -> bool {
    attributes & (OFFLINE | RECALL_ON_DATA_ACCESS) != 0
}

/// Las carpetas de OneDrive de este usuario; ninguna si no lo tiene.
fn roots() -> &'static [String] {
    static ROOTS: LazyLock<Vec<String>> = LazyLock::new(|| {
        ["OneDrive", "OneDriveConsumer", "OneDriveCommercial"]
            .iter()
            .filter_map(std::env::var_os)
            .map(PathBuf::from)
            .filter(|root| root.is_dir())
            .map(|root| folded(&root) + "\\")
            .collect()
    });
    &ROOTS
}

fn folded(path: &Path) -> String {
    path.to_string_lossy().to_lowercase()
}

/// La marca de `path`; `None` fuera de OneDrive.
pub fn state(path: &Path, attributes: u32, is_dir: bool) -> Option<State> {
    let roots = roots();
    if roots.is_empty() {
        return None;
    }
    let path = folded(path);
    roots.iter().any(|root| path.starts_with(root)).then(|| classify(attributes, is_dir))
}

fn classify(attributes: u32, is_dir: bool) -> State {
    if online_only(attributes) || (is_dir && attributes & UNPINNED != 0) {
        State::Online
    } else if attributes & PINNED != 0 {
        State::Pinned
    } else {
        State::Local
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn los_atributos_dicen_donde_esta() {
        assert_eq!(classify(0x20, false), State::Local);
        assert_eq!(classify(0x20 | RECALL_ON_DATA_ACCESS | UNPINNED, false), State::Online);
        assert_eq!(classify(0x20 | PINNED, false), State::Pinned);
        // Un archivo marcado para liberar que aún está en disco sigue siendo local.
        assert_eq!(classify(0x20 | UNPINNED, false), State::Local);
        assert!(!online_only(0x20 | PINNED) && online_only(OFFLINE));
    }
}
