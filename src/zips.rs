//! Los ZIP, RAR y 7z se ven como carpetas de solo lectura: `C:\x\fotos.zip\verano` es una ruta válida aquí.

use std::{
    collections::HashMap,
    fs, io,
    path::{Path, PathBuf},
    os::windows::process::CommandExt as _,
    process::{Command, Stdio},
    sync::atomic::{AtomicUsize, Ordering::Relaxed},
};

use crate::{Entry, ops::Progress};

/// Separa la ruta en el archivo comprimido real y lo que hay dentro. `None` si no pasa por ninguno.
pub fn split(path: &Path) -> Option<(PathBuf, PathBuf)> {
    let archive = path.ancestors().find(|a| {
        matches!(kind(a).as_str(), "zip" | "rar" | "7z") && a.is_file()
    })?;
    Some((archive.to_owned(), path.strip_prefix(archive).ok()?.to_owned()))
}

fn kind(path: &Path) -> String {
    path.extension()
        .map(|e| e.to_string_lossy().to_lowercase())
        .unwrap_or_default()
}

fn open(zip: &Path) -> io::Result<zip::ZipArchive<io::BufReader<fs::File>>> {
    Ok(zip::ZipArchive::new(io::BufReader::new(fs::File::open(zip)?))?)
}

/// El `UnRAR.exe` que trae WinRAR.
fn unrar() -> io::Result<Command> {
    let exe = ["ProgramFiles", "ProgramFiles(x86)"]
        .iter()
        .filter_map(std::env::var_os)
        .map(|root| Path::new(&root).join(r"WinRAR\UnRAR.exe"))
        .find(|exe| exe.is_file())
        .ok_or_else(|| io::Error::other("para abrir un RAR hace falta WinRAR instalado"))?;
    let mut command = Command::new(exe);
    // Sin consola a la vista y sin esperar nunca una contraseña.
    command.creation_flags(0x0800_0000).stdin(Stdio::null());
    Ok(command)
}

/// Rutas de dentro del archivo, con su tamaño y si son carpetas.
fn entries(archive: &Path) -> io::Result<Vec<(PathBuf, bool, u64)>> {
    let mut all = Vec::new();
    match kind(archive).as_str() {
        "7z" => {
            let read = sevenz_rust2::Archive::open(archive).map_err(io::Error::other)?;
            for f in &read.files {
                all.push((PathBuf::from(&f.name), f.is_directory, f.size));
            }
        }
        "rar" => {
            let out = unrar()?.args(["lt", "-scfr", "-p-", "-@", "--"]).arg(archive).output()?;
            if !out.status.success() {
                return Err(io::Error::other("RAR dañado o con contraseña"));
            }
            // Las etiquetas salen traducidas: se lee por posición (nombre, tipo, tamaño o fecha).
            let text = String::from_utf8_lossy(&out.stdout).replace('\r', "");
            for block in text.split("\n\n") {
                let values: Vec<&str> = block
                    .lines()
                    .filter_map(|l| l.split_once(": ").map(|(_, v)| v))
                    .collect();
                if values.len() >= 4 {
                    let size = values[2].parse::<u64>();
                    all.push((PathBuf::from(values[0]), size.is_err(), size.unwrap_or(0)));
                }
            }
        }
        _ => {
            let mut zip = open(archive)?;
            for i in 0..zip.len() {
                let file = zip.by_index_raw(i)?;
                if let Some(path) = file.enclosed_name() {
                    all.push((path, file.is_dir(), file.size()));
                }
            }
        }
    }
    all.retain(|(path, ..)| safe(path));
    Ok(all)
}

/// `io::copy` que cuenta lo copiado y se detiene si se cancela.
fn copy_counting(from: &mut dyn io::Read, to: &mut dyn io::Write, progress: &Progress) -> io::Result<()> {
    let mut buffer = vec![0u8; 256 * 1024];
    loop {
        if progress.cancel.load(Relaxed) {
            return Err(io::Error::new(io::ErrorKind::Interrupted, "cancelado"));
        }
        let n = from.read(&mut buffer)?;
        if n == 0 {
            return Ok(());
        }
        to.write_all(&buffer[..n])?;
        progress.bytes.fetch_add(n as u64, Relaxed);
    }
}

/// Sin `..` ni rutas absolutas: nada puede salirse de la carpeta de destino.
fn safe(path: &Path) -> bool {
    path.components().all(|c| matches!(c, std::path::Component::Normal(_)))
}

/// Lo que hay directamente en la carpeta `inner` del archivo.
pub fn list(archive: &Path, inner: &Path) -> io::Result<Vec<Entry>> {
    let base = if inner.as_os_str().is_empty() { archive.to_owned() } else { archive.join(inner) };
    let mut found: HashMap<String, Entry> = HashMap::new();
    for (path, folder, size) in entries(archive)? {
        let Ok(rest) = path.strip_prefix(inner) else {
            continue;
        };
        let mut parts = rest.components();
        let Some(first) = parts.next() else {
            continue;
        };
        let name = first.as_os_str().to_string_lossy().into_owned();
        // Muchos ZIP no listan las carpetas: se deducen de las rutas.
        let is_dir = parts.next().is_some() || folder;
        found.entry(name.clone()).or_insert_with(|| Entry {
            path: base.join(&name),
            hidden: false,
            size: if is_dir { 0 } else { size },
            modified: None,
            name,
            is_dir,
        });
    }
    Ok(found.into_values().collect())
}

/// Extrae `inner` dentro de `scratch`, conservando su ruta.
fn unpack(archive: &Path, inner: &Path, scratch: &Path, progress: &Progress) -> io::Result<()> {
    let write = |path: &Path, folder: bool, data: &mut dyn io::Read| -> io::Result<()> {
        let target = scratch.join(path);
        if folder {
            return fs::create_dir_all(target);
        }
        if let Some(parent) = target.parent() {
            fs::create_dir_all(parent)?;
        }
        copy_counting(data, &mut fs::File::create_new(target)?, progress)?;
        progress.files.fetch_add(1, Relaxed);
        Ok(())
    };
    match kind(archive).as_str() {
        "7z" => sevenz_rust2::decompress_file_with_extract_fn(archive, scratch, |entry, data, _| {
            let path = Path::new(&entry.name);
            if safe(path) && path.starts_with(inner) {
                write(path, entry.is_directory, data)?;
            } else {
                // En un 7z sólido hay que leerlo aunque no se quiera.
                io::copy(data, &mut io::sink())?;
            }
            Ok(true)
        })
        .map_err(io::Error::other)?,
        "rar" => {
            let mut folder = scratch.as_os_str().to_owned();
            folder.push("\\");
            let mut command = unrar()?;
            command.args(["x", "-idq", "-p-", "-y", "-@", "--"]).arg(archive);
            // Sin nombre se extrae todo el archivo.
            if !inner.as_os_str().is_empty() {
                command.arg(inner);
            }
            let status = command.arg(folder).status()?;
            if !status.success() {
                return Err(io::Error::other("no se pudo extraer del RAR"));
            }
        }
        _ => {
            let mut zip = open(archive)?;
            for i in 0..zip.len() {
                let Some(path) = zip.by_index_raw(i)?.enclosed_name() else {
                    continue;
                };
                if safe(&path) && path.starts_with(inner) {
                    let mut file = zip.by_index(i)?;
                    let folder = file.is_dir();
                    write(&path, folder, &mut file)?;
                }
            }
        }
    }
    Ok(())
}

/// Extrae un archivo o carpeta en `dir`, sin sobrescribir. Devuelve la ruta creada.
pub fn extract(archive: &Path, inner: &Path, dir: &Path) -> io::Result<PathBuf> {
    let name = inner
        .file_name()
        .ok_or_else(|| io::Error::other("nada que extraer"))?;
    let target = dir.join(name);
    if target.exists() {
        return Err(io::Error::other("ya existe en el destino"));
    }
    let scratch = dir.join(format!(".explorador-{}", std::process::id()));
    fs::create_dir_all(&scratch)?;
    let done = unpack(archive, inner, &scratch, &Progress::default()).and_then(|()| fs::rename(scratch.join(inner), &target));
    let _ = fs::remove_dir_all(&scratch);
    done.map(|()| target)
}

pub fn is_archive(path: &Path) -> bool {
    matches!(kind(path).as_str(), "zip" | "rar" | "7z") && path.is_file()
}

/// Extrae todo el archivo en una carpeta nueva junto a él y con su nombre. Devuelve esa carpeta.
pub fn extract_all(archive: &Path, progress: &Progress) -> io::Result<PathBuf> {
    let dir = archive.parent().ok_or_else(|| io::Error::other("sin carpeta de destino"))?;
    let stem = archive.file_stem().map_or_else(|| "Extraído".into(), |s| s.to_string_lossy().into_owned());
    let target = crate::ops::free_name(dir, &stem, true);
    let scratch = dir.join(format!(".explorador-{}", std::process::id()));
    // Para la barra: un RAR no informa de lo que va extrayendo, así que su barra queda vacía.
    let all = entries(archive)?;
    let files = all.iter().filter(|e| !e.1).count() as u64;
    progress.total_files.fetch_add(files, Relaxed);
    progress.total_bytes.fetch_add(all.iter().map(|e| e.2).sum::<u64>(), Relaxed);
    fs::create_dir_all(&scratch)?;
    let done = unpack(archive, Path::new(""), &scratch, progress).and_then(|()| fs::rename(&scratch, &target));
    if done.is_err() {
        let _ = fs::remove_dir_all(&scratch);
    }
    done.map(|()| target)
}

fn add<W: io::Write + io::Seek>(writer: &mut zip::ZipWriter<W>, path: &Path, name: &Path, progress: &Progress) -> io::Result<()> {
    // Los enlaces simbólicos se omiten: seguirlos podría salirse de lo elegido o dar vueltas sin fin.
    let meta = fs::symlink_metadata(path)?;
    let options = zip::write::SimpleFileOptions::default().large_file(meta.len() > u64::from(u32::MAX));
    let text = name.to_string_lossy().replace('\\', "/");
    if meta.is_dir() {
        writer.add_directory(format!("{text}/"), options)?;
        for entry in fs::read_dir(path)? {
            let entry = entry?;
            add(writer, &entry.path(), &name.join(entry.file_name()), progress)?;
        }
    } else if meta.is_file() {
        writer.start_file(text, options)?;
        copy_counting(&mut fs::File::open(path)?, writer, progress)?;
        progress.files.fetch_add(1, Relaxed);
    }
    Ok(())
}

/// Crea `zip_path` (que no debe existir) con las rutas dadas. Si falla no deja un ZIP a medias.
pub fn compress(paths: &[PathBuf], zip_path: &Path, progress: &Progress) -> io::Result<()> {
    for path in paths {
        crate::ops::measure(path, progress);
    }
    // Si ya existe falla aquí, antes de que haya nada propio que limpiar.
    let file = fs::File::create_new(zip_path)?;
    let build = || -> io::Result<()> {
        let mut writer = zip::ZipWriter::new(io::BufWriter::new(file));
        for path in paths {
            let name = path.file_name().ok_or_else(|| io::Error::other("ruta sin nombre"))?;
            add(&mut writer, path, Path::new(name), progress)?;
        }
        writer.finish()?;
        Ok(())
    };
    let result = build();
    if result.is_err() {
        let _ = fs::remove_file(zip_path);
    }
    result
}

pub fn temp_root() -> PathBuf {
    std::env::temp_dir().join(format!("explorador-zip-{}", std::process::id()))
}

/// Extrae a una carpeta temporal nueva, para abrir, previsualizar o copiar.
pub fn extract_temp(path: &Path) -> io::Result<PathBuf> {
    static COUNT: AtomicUsize = AtomicUsize::new(0);
    let (zip, inner) = split(path).ok_or_else(|| io::Error::other("no es un archivo comprimido"))?;
    let dir = temp_root().join(COUNT.fetch_add(1, Relaxed).to_string());
    fs::create_dir_all(&dir)?;
    extract(&zip, &inner, &dir)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write as _;

    #[test]
    fn lista_extrae_y_no_se_sale() {
        let root = std::env::temp_dir().join(format!("explorador-ziptest-{}", std::process::id()));
        fs::create_dir_all(root.join("salida")).unwrap();
        let zip_path = root.join("a.zip");
        let mut writer = zip::ZipWriter::new(fs::File::create(&zip_path).unwrap());
        for (name, text) in [("sub/f.txt", "hola"), ("g.txt", "x"), ("../fuera.txt", "mal")] {
            writer.start_file(name, zip::write::SimpleFileOptions::default()).unwrap();
            writer.write_all(text.as_bytes()).unwrap();
        }
        writer.finish().unwrap();

        let (zip, inner) = split(&zip_path.join("sub")).unwrap();
        assert_eq!((zip.as_path(), inner.as_path()), (zip_path.as_path(), Path::new("sub")));
        let mut names: Vec<_> = list(&zip, Path::new("")).unwrap().into_iter().map(|e| e.name).collect();
        names.sort();
        assert_eq!(names, ["g.txt", "sub"]);

        let out = extract(&zip, &inner, &root.join("salida")).unwrap();
        assert_eq!(fs::read_to_string(out.join("f.txt")).unwrap(), "hola");
        assert!(extract(&zip, &inner, &root.join("salida")).is_err()); // no sobrescribe
        assert!(!root.join("fuera.txt").exists());

        // Los otros dos formatos, si están las herramientas para crearlos.
        let source = root.join("origen");
        fs::create_dir_all(source.join("sub")).unwrap();
        fs::write(source.join("sub/ñ.txt"), "hola").unwrap();
        let seven = root.join("b.7z");
        sevenz_rust2::compress_to_path(&source, &seven).unwrap();
        let mut made = vec![seven];
        if let Some(files) = std::env::var_os("ProgramFiles") {
            let rar = root.join("c.rar");
            let tool = Path::new(&files).join(r"WinRAR\Rar.exe");
            let ran = Command::new(tool).args(["a", "-r", "-idq"]).arg(&rar).arg(".").current_dir(&source).status();
            if ran.is_ok_and(|s| s.success()) {
                made.push(rar);
            }
        }
        for (i, archive) in made.iter().enumerate() {
            let listed = list(archive, Path::new("")).unwrap();
            assert!(listed.len() == 1 && listed[0].is_dir && listed[0].name == "sub");
            assert_eq!(list(archive, Path::new("sub")).unwrap()[0].size, 4);
            let into = root.join(format!("salida{i}"));
            fs::create_dir_all(&into).unwrap();
            let out = extract(archive, Path::new("sub"), &into).unwrap();
            assert_eq!(fs::read_to_string(out.join("ñ.txt")).unwrap(), "hola");
            assert_eq!(fs::read_dir(&into).unwrap().count(), 1);
        }

        fs::remove_dir_all(root).unwrap();
    }

    /// Para nombres de carpetas temporales que no choquen con restos de ejecuciones anteriores.
    fn nanos() -> u128 {
        std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_nanos())
    }

    #[test]
    fn comprime_y_extrae_todo() {
        let root = std::env::temp_dir().join(format!("explorador-prueba-{}-{}", std::process::id(), nanos()));
        let folder = root.join("datos");
        fs::create_dir_all(folder.join("sub")).unwrap();
        fs::write(folder.join("a.txt"), "hola").unwrap();
        fs::write(folder.join("sub").join("b.txt"), "adios").unwrap();
        let zip = root.join("datos.zip");
        compress(&[folder.clone()], &zip, &Progress::default()).unwrap();
        // No se sobrescribe un ZIP que ya existe.
        assert!(compress(&[folder], &zip, &Progress::default()).is_err());
        let progress = Progress::default();
        let out = extract_all(&zip, &progress).unwrap();
        assert_eq!(progress.total_files.load(Relaxed), 2);
        assert_eq!(progress.bytes.load(Relaxed), 9);
        // La carpeta "datos" ya existe: sale con otro nombre, sin pisarla.
        assert_ne!(out, root.join("datos"));
        assert_eq!(fs::read_to_string(out.join("datos").join("sub").join("b.txt")).unwrap(), "adios");
        assert!(zip.is_file());
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn cancelar_no_deja_zip_a_medias() {
        // Nombre único por proceso: no se borra antes, porque Windows retrasa el borrado y falla al recrear.
        let root = std::env::temp_dir().join(format!("explorador-cancelar-{}-{}", std::process::id(), nanos()));
        fs::create_dir_all(&root).unwrap();
        fs::write(root.join("a.txt"), "hola").unwrap();
        let progress = Progress::default();
        progress.cancel.store(true, Relaxed);
        let zip = root.join("a.zip");
        assert!(compress(&[root.join("a.txt")], &zip, &progress).is_err());
        assert!(!zip.exists());
        let _ = fs::remove_dir_all(&root);
    }
}
