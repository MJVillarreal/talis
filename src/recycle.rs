//! La papelera de reciclaje: listar, restaurar y borrar para siempre.

use std::{collections::HashMap, io, path::PathBuf, time::{Duration, UNIX_EPOCH}};

use trash::{TrashItem, os_limited};

use crate::Entry;

/// Cada elemento se identifica por la ruta del archivo que Windows guarda dentro de `$Recycle.Bin`.
pub type Items = HashMap<PathBuf, TrashItem>;

/// Lo que hay en las papeleras de todos los discos: las filas y lo necesario para actuar sobre ellas.
pub fn list() -> io::Result<(Vec<Entry>, Items)> {
    let mut entries = Vec::new();
    let mut items = Items::new();
    for item in os_limited::list().map_err(io::Error::other)? {
        let path = PathBuf::from(&item.id);
        let meta = std::fs::metadata(&path).ok();
        entries.push(Entry {
            cloud: None,
            name: item.name.to_string_lossy().into_owned(),
            is_dir: meta.as_ref().is_some_and(|m| m.is_dir()),
            hidden: false,
            size: meta.as_ref().filter(|m| m.is_file()).map_or(0, |m| m.len()),
            // En la papelera la fecha que importa es la de cuando se eliminó.
            modified: u64::try_from(item.time_deleted).ok().map(|s| UNIX_EPOCH + Duration::from_secs(s)),
            path: path.clone(),
        });
        items.insert(path, item);
    }
    Ok((entries, items))
}

/// Devuelve cada uno a su sitio. Uno que no se pueda (ya hay algo con su nombre) no frena a los demás.
pub fn restore(items: Vec<TrashItem>) -> Vec<String> {
    items
        .into_iter()
        .filter_map(|item| {
            let name = item.name.to_string_lossy().into_owned();
            os_limited::restore_all([item]).err().map(|e| match e {
                trash::Error::RestoreCollision { path, .. } => format!("{name}: ya existe «{}»", path.display()),
                e => format!("{name}: {e}"),
            })
        })
        .collect()
}

/// Borra para siempre.
pub fn purge(items: Vec<TrashItem>) -> Vec<String> {
    os_limited::purge_all(items).err().map(|e| e.to_string()).into_iter().collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Solo toca el archivo que él mismo manda a la papelera.
    #[test]
    fn lo_eliminado_se_lista_se_restaura_y_se_purga() {
        let name = format!("explorador-papelera-{}.txt", std::process::id());
        let file = std::env::temp_dir().join(&name);
        std::fs::write(&file, "x").unwrap();
        let find = || {
            let (entries, mut items) = list().unwrap();
            let entry = entries.into_iter().find(|e| e.name == name).expect("está en la papelera");
            items.remove(&entry.path).unwrap()
        };
        trash::delete(&file).unwrap();
        assert!(restore(vec![find()]).is_empty());
        assert!(file.is_file(), "vuelve a su sitio");
        trash::delete(&file).unwrap();
        assert!(purge(vec![find()]).is_empty());
        assert!(!list().unwrap().0.iter().any(|e| e.name == name) && !file.exists());
    }
}
