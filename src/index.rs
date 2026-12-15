//! Índice de nombres de todo el equipo para buscar al instante.
//!
//! Se recorren los discos fijos en segundo plano (varios hilos, con prioridad baja de CPU y de disco) y
//! se guardan solo los nombres, en dos bloques de texto: el original y otro en minúsculas. Buscar es
//! recorrer ese segundo bloque en paralelo, sin tocar el disco. Lo que se muestra se vuelve a mirar en
//! el disco, así que un archivo borrado desde el último recorrido no sale en los resultados.
//!
//! shortcut: no requiere permisos de administrador (no lee el MFT de NTFS), así que los cambios entre
//! recorridos no se ven hasta el siguiente (cada 15 minutos); un archivo nuevo tarda ese tiempo en aparecer.

use std::{
    fs,
    os::windows::fs::MetadataExt as _,
    path::PathBuf,
    sync::{
        Arc, Mutex, RwLock,
        atomic::{AtomicBool, AtomicU64, Ordering::Relaxed},
        mpsc,
    },
    time::Duration,
};

use crate::{Entry, extras};

const NO_PARENT: u32 = u32::MAX;
const DIR: u8 = 1;
const HIDDEN: u8 = 2;

/// Cada cuánto se vuelve a recorrer el equipo.
const REFRESH: Duration = Duration::from_secs(15 * 60);

#[derive(Clone, Copy)]
struct Item {
    parent: u32,
    name: u32,
    lower: u32,
    name_len: u16,
    lower_len: u16,
    flags: u8,
}

#[derive(Default)]
pub struct Data {
    items: Vec<Item>,
    names: String,
    lower: String,
}

fn lowered(name: &str) -> String {
    if name.is_ascii() { name.to_ascii_lowercase() } else { name.to_lowercase() }
}

impl Data {
    fn push(&mut self, name: &str, parent: u32, flags: u8) -> u32 {
        let lower = lowered(name);
        let id = self.items.len() as u32;
        // Si ya está en minúsculas, no se guarda dos veces (`lower_len` 0 quiere decir "es el mismo").
        let same = lower == name;
        self.items.push(Item {
            parent,
            name: self.names.len() as u32,
            lower: self.lower.len() as u32,
            name_len: name.len().min(u16::MAX as usize) as u16,
            lower_len: if same { 0 } else { lower.len().min(u16::MAX as usize) as u16 },
            flags,
        });
        self.names.push_str(name);
        if !same {
            self.lower.push_str(&lower);
        }
        id
    }

    pub fn len(&self) -> usize {
        self.items.len()
    }

    fn name(&self, id: u32) -> &str {
        let item = &self.items[id as usize];
        &self.names[item.name as usize..item.name as usize + item.name_len as usize]
    }

    fn lower_name(&self, item: &Item) -> &str {
        match item.lower_len {
            0 => &self.names[item.name as usize..item.name as usize + item.name_len as usize],
            len => &self.lower[item.lower as usize..item.lower as usize + len as usize],
        }
    }

    /// La ruta completa de un elemento, subiendo por sus padres.
    pub fn path(&self, id: u32) -> PathBuf {
        let mut parts = Vec::new();
        let mut at = id;
        while at != NO_PARENT {
            parts.push(self.name(at));
            at = self.items[at as usize].parent;
        }
        parts.reverse();
        let mut path = parts.join("\\");
        // "C:" solo es la unidad actual en ese disco: la raíz lleva su barra.
        if parts.len() == 1 {
            path.push('\\');
        }
        PathBuf::from(path)
    }

    fn hidden_inherited(&self, id: u32) -> bool {
        let mut at = id;
        while at != NO_PARENT {
            let item = &self.items[at as usize];
            if item.flags & HIDDEN != 0 {
                return true;
            }
            at = item.parent;
        }
        false
    }

    /// Los elementos cuyo nombre contiene todas las palabras (sin distinguir mayúsculas). Una palabra con
    /// `\` se busca en la ruta entera. Devuelve como mucho `limit`, los mejores primero.
    pub fn query(&self, text: &str, hidden: bool, limit: usize, stop: &AtomicBool) -> Vec<u32> {
        let text = text.to_lowercase();
        let (mut names, mut paths) = (Vec::new(), Vec::new());
        for word in text.split_whitespace() {
            let word = word.replace('/', "\\");
            if word.contains('\\') {
                paths.push(word);
            } else {
                names.push(word);
            }
        }
        if names.is_empty() && paths.is_empty() {
            return Vec::new();
        }
        // Con mucho encontrado, la clasificación (primero los que empiezan por la palabra) se hace sobre
        // un conjunto mayor que el que se acaba mostrando.
        let keep = limit.saturating_mul(4).max(1000);
        let threads = std::thread::available_parallelism().map_or(2, usize::from).clamp(1, 8);
        let chunk = self.items.len().div_ceil(threads).max(1);
        let mut found: Vec<u32> = std::thread::scope(|scope| {
            let workers: Vec<_> = (0..threads)
                .map(|t| {
                    let (names, paths) = (&names, &paths);
                    scope.spawn(move || {
                        let (from, to) = (t * chunk, ((t + 1) * chunk).min(self.items.len()));
                        let mut out = Vec::new();
                        for i in from..to {
                            if i % 8192 == 0 && stop.load(Relaxed) {
                                break;
                            }
                            let item = &self.items[i];
                            let lower = self.lower_name(item);
                            if !names.iter().all(|w| lower.contains(w.as_str())) {
                                continue;
                            }
                            if !hidden && item.flags & HIDDEN != 0 {
                                continue;
                            }
                            if !paths.is_empty() {
                                let full = self.path(i as u32).to_string_lossy().to_lowercase();
                                if !paths.iter().all(|w| full.contains(w.as_str())) {
                                    continue;
                                }
                            }
                            if !hidden && self.hidden_inherited(item.parent) {
                                continue;
                            }
                            out.push(i as u32);
                            if out.len() >= keep {
                                break;
                            }
                        }
                        out
                    })
                })
                .collect();
            workers.into_iter().flat_map(|w| w.join().unwrap_or_default()).collect()
        });
        // Mejores primero: los que empiezan por la primera palabra, luego los de nombre más corto.
        let first = names.first().cloned().unwrap_or_default();
        found.sort_by_key(|&id| {
            let lower = self.lower_name(&self.items[id as usize]);
            (!lower.starts_with(first.as_str()), lower.len(), id)
        });
        found.truncate(limit);
        found
    }
}

/// Recorre `roots` con varios hilos y devuelve el índice. `progress` cuenta lo visto hasta ahora.
pub fn build(roots: &[PathBuf], progress: &AtomicU64, stop: &AtomicBool) -> Data {
    struct Task {
        dir: PathBuf,
        id: u32,
    }
    struct Listed {
        dir: PathBuf,
        id: u32,
        children: Vec<(String, u8)>,
    }
    let mut data = Data::default();
    let (task_tx, task_rx) = mpsc::channel::<Task>();
    let (done_tx, done_rx) = mpsc::channel::<Listed>();
    let tasks = Arc::new(Mutex::new(task_rx));
    let workers = std::thread::available_parallelism().map_or(4, usize::from).clamp(2, 8);
    let handles: Vec<_> = (0..workers)
        .map(|_| {
            let (tasks, done_tx) = (tasks.clone(), done_tx.clone());
            std::thread::spawn(move || {
                low_priority();
                while let Ok(task) = tasks.lock().map_err(|_| ()).and_then(|rx| rx.recv().map_err(|_| ())) {
                    let mut children = Vec::new();
                    // Una carpeta sin permiso se salta.
                    for entry in fs::read_dir(&task.dir).into_iter().flatten().flatten() {
                        let Ok(kind) = entry.file_type() else { continue };
                        // Los metadatos de un listado de Windows ya vienen con él: no cuesta otra llamada.
                        let hidden = entry.metadata().is_ok_and(|m| m.file_attributes() & 0x2 != 0);
                        // Los enlaces y uniones no se recorren (podrían dar vueltas sin fin), pero sí se indexan.
                        let flags = u8::from(kind.is_dir()) * DIR | u8::from(hidden) * HIDDEN;
                        children.push((entry.file_name().to_string_lossy().into_owned(), flags | u8::from(kind.is_symlink()) * 4));
                    }
                    if done_tx.send(Listed { dir: task.dir, id: task.id, children }).is_err() {
                        break;
                    }
                }
            })
        })
        .collect();
    drop(done_tx);
    let mut pending = 0usize;
    for root in roots {
        let name = root.to_string_lossy().trim_end_matches('\\').to_owned();
        let id = data.push(&name, NO_PARENT, DIR);
        if task_tx.send(Task { dir: root.clone(), id }).is_ok() {
            pending += 1;
        }
    }
    while pending > 0 {
        let Ok(listed) = done_rx.recv() else { break };
        pending -= 1;
        for (name, flags) in listed.children {
            let id = data.push(&name, listed.id, flags & (DIR | HIDDEN));
            // Bit 4: enlace. Se guarda como carpeta (para verla como tal) pero no se entra.
            if flags & DIR != 0 && flags & 4 == 0 && !stop.load(Relaxed) && task_tx.send(Task { dir: listed.dir.join(&name), id }).is_ok() {
                pending += 1;
            }
        }
        progress.store(data.len() as u64, Relaxed);
        if stop.load(Relaxed) {
            break;
        }
    }
    drop(task_tx);
    for handle in handles {
        let _ = handle.join();
    }
    data
}

/// Que recorrer todo el disco no moleste a lo demás: prioridad baja de CPU y de disco para este hilo.
fn low_priority() {
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn GetCurrentThread() -> isize;
        fn SetThreadPriority(thread: isize, priority: i32) -> i32;
    }
    const THREAD_MODE_BACKGROUND_BEGIN: i32 = 0x0001_0000;
    unsafe { SetThreadPriority(GetCurrentThread(), THREAD_MODE_BACKGROUND_BEGIN) };
}

/// Los discos fijos del equipo (no USB ni de red).
pub fn fixed_drives() -> Vec<PathBuf> {
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn GetLogicalDrives() -> u32;
        fn GetDriveTypeW(root: *const u16) -> u32;
    }
    const DRIVE_FIXED: u32 = 3;
    let mask = unsafe { GetLogicalDrives() };
    ('A'..='Z')
        .enumerate()
        .filter(|(i, _)| mask >> i & 1 == 1)
        .map(|(_, letter)| PathBuf::from(format!("{letter}:\\")))
        .filter(|root| {
            let wide: Vec<u16> = root.to_string_lossy().encode_utf16().chain([0]).collect();
            unsafe { GetDriveTypeW(wide.as_ptr()) == DRIVE_FIXED }
        })
        .collect()
}

struct Shared {
    data: RwLock<Arc<Data>>,
    ready: AtomicBool,
    /// Elementos vistos en el recorrido en marcha.
    progress: AtomicU64,
    stop: AtomicBool,
}

/// El índice y el hilo que lo mantiene al día. Al soltarlo, el hilo se detiene.
pub struct Index {
    shared: Arc<Shared>,
}

impl Drop for Index {
    fn drop(&mut self) {
        self.shared.stop.store(true, Relaxed);
    }
}

/// Cuántos resultados como máximo (los mejores).
const MAX_RESULTS: usize = 5000;

impl Index {
    pub fn start(wake: extras::Wake) -> Index {
        let shared = Arc::new(Shared { data: RwLock::new(Arc::new(Data::default())), ready: AtomicBool::new(false), progress: AtomicU64::new(0), stop: AtomicBool::new(false) });
        let worker = shared.clone();
        std::thread::spawn(move || {
            while !worker.stop.load(Relaxed) {
                let data = build(&fixed_drives(), &worker.progress, &worker.stop);
                if worker.stop.load(Relaxed) {
                    return;
                }
                if let Ok(mut slot) = worker.data.write() {
                    *slot = Arc::new(data);
                }
                worker.ready.store(true, Relaxed);
                wake.ping();
                // Se espera mirando cada segundo si hay que parar.
                for _ in 0..REFRESH.as_secs() {
                    if worker.stop.load(Relaxed) {
                        return;
                    }
                    std::thread::sleep(Duration::from_secs(1));
                }
            }
        });
        Index { shared }
    }

    /// (¿listo?, elementos): los del índice si está listo, o los vistos hasta ahora si se está construyendo.
    pub fn status(&self) -> (bool, usize) {
        let ready = self.shared.ready.load(Relaxed);
        let count = if ready { self.shared.data.read().map_or(0, |d| d.len()) } else { self.shared.progress.load(Relaxed) as usize };
        (ready, count)
    }

    /// Busca en otro hilo y manda los resultados (ya comprobados en el disco) por el canal de la búsqueda.
    pub fn search(&self, text: &str, hidden: bool, wake: extras::Wake) -> extras::Search {
        let (send, found) = mpsc::channel();
        let search = extras::Search::new(found);
        let (stop, done) = (search.stop_flag(), search.done_flag());
        let (data, text) = (self.shared.data.read().map(|d| d.clone()).unwrap_or_default(), text.to_owned());
        std::thread::spawn(move || {
            let _finish = extras::Finish::new(done, wake.clone());
            let ids = data.query(&text, hidden, MAX_RESULTS, &stop);
            let mut sent = 0;
            for id in ids {
                if stop.load(Relaxed) {
                    return;
                }
                // Se mira en el disco: lo borrado desde el último recorrido no sale.
                if let Some(entry) = entry_for(data.path(id)) {
                    if send.send(entry).is_err() {
                        return;
                    }
                    sent += 1;
                    if sent % 200 == 0 {
                        wake.ping();
                    }
                }
            }
            wake.ping();
        });
        search
    }
}

fn entry_for(path: PathBuf) -> Option<Entry> {
    let meta = fs::symlink_metadata(&path).ok()?;
    Some(Entry {
        name: path.file_name().map_or_else(|| path.display().to_string(), |n| n.to_string_lossy().into_owned()),
        is_dir: meta.is_dir(),
        hidden: meta.file_attributes() & 0x2 != 0,
        size: if meta.is_dir() { 0 } else { meta.len() },
        modified: meta.modified().ok(),
        path,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tree() -> (PathBuf, Data) {
        let root = std::env::temp_dir().join(format!("explorador-indice-{}-{}", std::process::id(), std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_nanos())));
        for dir in ["informes\\2026", "fotos\\Vacaciones", "Año Nuevo", "oculta"] {
            fs::create_dir_all(root.join(dir)).unwrap();
        }
        for file in ["informes\\2026\\Informe Anual.docx", "informes\\resumen.txt", "fotos\\Vacaciones\\playa.JPG", "Año Nuevo\\cena.txt", "oculta\\secreto.txt", "LEEME.txt"] {
            fs::write(root.join(file), "x").unwrap();
        }
        // Una carpeta oculta: lo que hay dentro tampoco se ve si no se piden los ocultos.
        std::process::Command::new("attrib").arg("+h").arg(root.join("oculta")).status().unwrap();
        let data = build(std::slice::from_ref(&root), &AtomicU64::new(0), &AtomicBool::new(false));
        (root, data)
    }

    fn names(data: &Data, ids: Vec<u32>) -> Vec<String> {
        ids.into_iter().map(|id| data.name(id).to_owned()).collect()
    }

    #[test]
    fn indexa_y_busca_sin_distinguir_mayusculas_ni_acentos_de_mayuscula() {
        let (root, data) = tree();
        let stop = AtomicBool::new(false);
        let q = |text: &str, hidden: bool| names(&data, data.query(text, hidden, 100, &stop));
        // Los dos empiezan por la palabra: va primero el de nombre más corto.
        assert_eq!(q("informe", false), ["informes", "Informe Anual.docx"].map(String::from));
        // Varias palabras: todas, en cualquier orden.
        assert_eq!(q("anual informe", false), ["Informe Anual.docx"]);
        assert_eq!(q("PLAYA", false), ["playa.JPG"]);
        // Con mayúscula y letra no ASCII en el nombre.
        assert_eq!(q("año", false), ["Año Nuevo"]);
        assert_eq!(q("AÑO nuevo", false), ["Año Nuevo"]);
        // Una palabra con barra se busca en la ruta: lo que está dentro de "informes".
        assert_eq!(q("informes\\resumen", false), ["resumen.txt"]);
        assert_eq!(q("informes/2026 anual", false), ["Informe Anual.docx"]);
        // Nada que buscar, nada que devolver.
        assert!(q("   ", false).is_empty() && q("zzzz", false).is_empty());
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn los_ocultos_solo_salen_si_se_piden_y_la_ruta_se_reconstruye() {
        let (root, data) = tree();
        let stop = AtomicBool::new(false);
        assert!(data.query("secreto", false, 10, &stop).is_empty());
        let hits = data.query("secreto", true, 10, &stop);
        assert_eq!(hits.len(), 1);
        assert_eq!(data.path(hits[0]), root.join("oculta").join("secreto.txt"));
        // La raíz de una unidad conserva su barra.
        let drive = Data { items: Vec::new(), names: String::new(), lower: String::new() };
        let mut drive = drive;
        let id = drive.push("C:", NO_PARENT, DIR);
        assert_eq!(drive.path(id), PathBuf::from("C:\\"));
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn respeta_el_limite_y_entra_en_la_clasificacion() {
        let (root, data) = tree();
        let stop = AtomicBool::new(false);
        // Con un límite de 1, el mejor: el que empieza por la palabra y es más corto.
        let best = names(&data, data.query("inf", false, 1, &stop));
        assert_eq!(best, ["informes"]);
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn el_resultado_se_comprueba_en_el_disco() {
        let (root, data) = tree();
        let file = data.query("leeme", false, 5, &AtomicBool::new(false)).into_iter().map(|id| data.path(id)).next().unwrap();
        assert!(entry_for(file.clone()).is_some());
        fs::remove_file(&file).unwrap();
        // Borrado después del recorrido: ya no hay entrada.
        assert!(entry_for(file).is_none());
        let _ = fs::remove_dir_all(root);
    }
}

#[cfg(test)]
mod medicion {
    use super::*;

    /// Medida sobre los discos reales (`cargo test --release medicion -- --ignored --nocapture`).
    #[test]
    #[ignore = "recorre los discos reales: se lanza a mano"]
    fn recorre_los_discos_y_busca() {
        let started = std::time::Instant::now();
        let progress = AtomicU64::new(0);
        let data = build(&fixed_drives(), &progress, &AtomicBool::new(false));
        println!("indexados {} elementos de {:?} en {:?}", data.len(), fixed_drives(), started.elapsed());
        println!("memoria de los nombres: {:.1} MB (original) + {:.1} MB (minúsculas) + {:.1} MB (tabla)", data.names.len() as f64 / 1e6, data.lower.len() as f64 / 1e6, (data.items.len() * std::mem::size_of::<Item>()) as f64 / 1e6);
        for text in ["windows", "informe", "dll", "a", "users appdata json", "program files\\micro"] {
            let started = std::time::Instant::now();
            let hits = data.query(text, false, MAX_RESULTS, &AtomicBool::new(false));
            println!("«{text}»: {} resultados en {:?}", hits.len(), started.elapsed());
        }
    }
}
