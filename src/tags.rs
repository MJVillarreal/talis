//! Etiquetas de color de archivos y carpetas. Se guardan aparte (no se toca el archivo), por ruta.
//!
//! shortcut: lo que se mueva o renombre fuera del explorador pierde su etiqueta, y con dos ventanas gana la
//! última que guarde.

use std::{
    collections::BTreeMap,
    fs,
    path::{Path, PathBuf},
};

/// Los colores disponibles: (nombre, color).
pub const COLORS: [(&str, u32); 5] = [("Rojo", 0xE5484D), ("Naranja", 0xC96A1A), ("Verde", 0x259462), ("Azul", 0x4A80E8), ("Violeta", 0x9D6CE8)];

#[derive(Default)]
pub struct Tags {
    map: BTreeMap<PathBuf, usize>,
    file: PathBuf,
}

impl Tags {
    pub fn load(file: PathBuf) -> Tags {
        let map = fs::read_to_string(&file)
            .unwrap_or_default()
            .lines()
            .filter_map(|line| {
                let (color, path) = line.split_once('\t')?;
                Some((PathBuf::from(path), COLORS.iter().position(|c| c.0 == color)?))
            })
            .collect();
        Tags { map, file }
    }

    fn save(&self) -> std::io::Result<()> {
        if let Some(dir) = self.file.parent() {
            fs::create_dir_all(dir)?;
        }
        let text: String = self.map.iter().map(|(path, &color)| format!("{}\t{}\n", COLORS[color].0, path.display())).collect();
        let part = self.file.with_extension("parte");
        fs::write(&part, text)?;
        fs::rename(part, &self.file)
    }

    pub fn get(&self, path: &Path) -> Option<usize> {
        self.map.get(path).copied()
    }

    /// Pone (o con `None` quita) la etiqueta de `paths`.
    pub fn set(&mut self, paths: &[PathBuf], color: Option<usize>) -> std::io::Result<()> {
        for path in paths {
            match color {
                Some(color) => self.map.insert(path.clone(), color),
                None => self.map.remove(path),
            };
        }
        self.save()
    }

    /// `from` pasa a llamarse `to`: su etiqueta, y las de lo que lleve dentro, lo siguen.
    pub fn moved(&mut self, from: &Path, to: &Path) {
        let inside: Vec<PathBuf> = self.map.keys().filter(|p| p.starts_with(from)).cloned().collect();
        if inside.is_empty() {
            return;
        }
        for old in inside {
            if let Some(color) = self.map.remove(&old) {
                let rest = old.strip_prefix(from).unwrap_or(Path::new(""));
                let new = if rest.as_os_str().is_empty() { to.to_owned() } else { to.join(rest) };
                self.map.insert(new, color);
            }
        }
        // Si no se puede escribir, se intentará en el siguiente cambio.
        let _ = self.save();
    }

    pub fn paths(&self, color: usize) -> Vec<PathBuf> {
        self.map.iter().filter(|(_, c)| **c == color).map(|(p, _)| p.clone()).collect()
    }

    /// Los colores que tienen algo, en su orden.
    pub fn used(&self) -> Vec<usize> {
        (0..COLORS.len()).filter(|color| self.map.values().any(|c| c == color)).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn las_etiquetas_se_guardan_y_siguen_a_lo_que_se_mueve() {
        let root = std::env::temp_dir().join(format!("explorador-etiquetas-{}", std::process::id()));
        let file = root.join("etiquetas.txt");
        let paths = [r"C:\fotos", r"C:\fotos\a.jpg", r"C:\fotos2\b.jpg"].map(PathBuf::from);
        let mut tags = Tags::load(file.clone());
        tags.set(&paths, Some(3)).unwrap();
        tags.set(&paths[..1], Some(0)).unwrap();
        // Al renombrar la carpeta se mueve lo de dentro, pero no lo que solo empieza igual.
        tags.moved(Path::new(r"C:\fotos"), Path::new(r"D:\viejas"));
        let back = Tags::load(file);
        assert_eq!(back.get(Path::new(r"D:\viejas")), Some(0));
        assert_eq!(back.paths(3), [r"C:\fotos2\b.jpg", r"D:\viejas\a.jpg"].map(PathBuf::from));
        assert_eq!(back.used(), [0, 3]);
        let mut back = back;
        back.set(&[PathBuf::from(r"D:\viejas")], None).unwrap();
        assert_eq!(back.used(), [3]);
        let _ = fs::remove_dir_all(root);
    }
}
