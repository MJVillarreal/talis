//! Estado de Git de lo que hay en una carpeta, preguntándoselo al `git` instalado.

use std::{collections::HashMap, os::windows::process::CommandExt as _, path::Path, process::Command};

/// De menos a más urgente: una carpeta enseña lo más urgente de lo que lleva dentro.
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
            State::Staged => "Preparado",
            State::New => "Nuevo",
            State::Modified => "Modificado",
            State::Conflict => "Conflicto",
        }
    }
}

fn git(dir: &Path, args: &[&str]) -> Option<String> {
    const NO_WINDOW: u32 = 0x0800_0000;
    // Sin bloqueos opcionales: `status` no escribe en el repositorio (no choca con otros ni dispara recargas).
    let out = Command::new("git").arg("--no-optional-locks").arg("-C").arg(dir).args(args).creation_flags(NO_WINDOW).output().ok()?;
    out.status.success().then(|| String::from_utf8_lossy(&out.stdout).into_owned())
}

/// Por nombre, el estado de cada elemento de `dir` con cambios. Vacío fuera de un repositorio.
///
/// shortcut: un cambio en una subcarpeta no se ve hasta recargar, porque solo se vigila la carpeta abierta.
pub fn status(dir: &Path) -> HashMap<String, State> {
    // Sin `.git` por encima no se lanza ningún proceso.
    if !dir.ancestors().any(|a| a.join(".git").exists()) {
        return HashMap::new();
    }
    let prefix = git(dir, &["rev-parse", "--show-prefix"]);
    let listed = git(dir, &["status", "--porcelain=v1", "-z", "--", "."]);
    match (prefix, listed) {
        (Some(prefix), Some(listed)) => parse(&listed, prefix.trim()),
        _ => HashMap::new(),
    }
}

/// `porcelain` es la salida de `status -z`, con rutas desde la raíz; `prefix`, la carpeta desde la raíz.
fn parse(porcelain: &str, prefix: &str) -> HashMap<String, State> {
    let mut found: HashMap<String, State> = HashMap::new();
    let mut fields = porcelain.split('\0');
    while let Some(field) = fields.next() {
        let (Some(code), Some(path)) = (field.get(..2), field.get(3..)) else {
            continue;
        };
        // Un renombrado trae detrás el nombre de antes.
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
    fn cada_elemento_enseña_lo_mas_urgente() {
        let out = " M src/a.rs\0?? src/nuevo/\0A  src/b.rs\0 M src/sub/c.rs\0?? src/sub/d.rs\0R  src/e.rs\0src/viejo.rs\0UU src/f.rs\0 M fuera.txt\0";
        let found = parse(out, "src/");
        let expect = [("a.rs", State::Modified), ("nuevo", State::New), ("b.rs", State::Staged), ("sub", State::Modified), ("e.rs", State::Staged), ("f.rs", State::Conflict)];
        assert_eq!(found, expect.map(|(n, s)| (n.to_owned(), s)).into_iter().collect());
        assert_eq!(parse(" M a\0", "").get("a"), Some(&State::Modified));
    }

    #[test]
    fn en_un_repositorio_de_verdad() {
        let root = std::env::temp_dir().join(format!("explorador-git-{}", std::process::id()));
        std::fs::create_dir_all(root.join("dentro")).unwrap();
        git(&root, &["init", "-q"]).expect("git instalado");
        std::fs::write(root.join("dentro").join("año.txt"), "x").unwrap();
        assert_eq!(status(&root).get("dentro"), Some(&State::New));
        let _ = std::fs::remove_dir_all(root);
    }
}
