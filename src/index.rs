//! Índice de nombres de todo el equipo para buscar al instante.
//!
//! Se recorren los discos fijos en segundo plano (varios hilos) y se guardan solo los nombres, cada uno
//! una sola vez, en dos bloques de texto: el original y otro en minúsculas. El índice se guarda en disco:
//! la vez siguiente está listo al momento mientras se vuelve a recorrer. Buscar es
//! recorrer ese segundo bloque en paralelo, sin tocar el disco. Lo que se muestra se vuelve a mirar en
//! el disco, así que un archivo borrado desde el último recorrido no sale en los resultados.
//!
//! Entre un recorrido y otro (cada 15 minutos) se escuchan los cambios de los discos, así lo recién
//! creado o renombrado sale al momento. No hacen falta permisos de administrador.

use std::{
    collections::{HashMap, HashSet},
    fs,
    io::{self, Write as _},
    os::windows::fs::MetadataExt as _,
    path::{Path, PathBuf},
    sync::{
        Arc, Mutex, RwLock,
        atomic::{AtomicBool, AtomicU64, Ordering::Relaxed},
        mpsc,
    },
    time::{Duration, Instant},
};

use notify::Watcher as _;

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
    /// Solo mientras se construye: dónde está ya cada nombre.
    seen: HashMap<Box<str>, (u32, u32, u16)>,
}

/// Cabecera del índice guardado; cambia si cambia el formato.
const MAGIC: &[u8; 8] = b"EXPIDX01";
/// Lo que ocupa cada elemento en el archivo.
const RECORD: usize = 17;

fn lowered(name: &str) -> String {
    if name.is_ascii() { name.to_ascii_lowercase() } else { name.to_lowercase() }
}

impl Data {
    fn push(&mut self, name: &str, parent: u32, flags: u8) -> u32 {
        let id = self.items.len() as u32;
        let name_len = name.len().min(u16::MAX as usize) as u16;
        let (at, lower_at, lower_len) = match self.seen.get(name) {
            Some(&found) => found,
            None => {
                let at = (self.names.len() as u32, self.lower.len() as u32);
                self.names.push_str(name);
                let lower = lowered(name);
                // Si ya está en minúsculas, no se guarda dos veces (`lower_len` 0 quiere decir "es el mismo").
                let lower_len = if lower == name { 0 } else { lower.len().min(u16::MAX as usize) as u16 };
                if lower_len > 0 {
                    self.lower.push_str(&lower);
                }
                self.seen.insert(name.into(), (at.0, at.1, lower_len));
                (at.0, at.1, lower_len)
            }
        };
        self.items.push(Item { parent, name: at, lower: lower_at, name_len, lower_len, flags });
        id
    }

    /// Al terminar de construirlo: se suelta lo que solo hacía falta para ello.
    fn compact(&mut self) {
        self.seen = HashMap::new();
        self.items.shrink_to_fit();
        self.names.shrink_to_fit();
        self.lower.shrink_to_fit();
    }

    /// Lo escribe en `path`, primero aparte para no dejar nunca un archivo a medias.
    pub fn save(&self, path: &Path) -> io::Result<()> {
        if let Some(dir) = path.parent() {
            fs::create_dir_all(dir)?;
        }
        let part = path.with_extension(format!("{}.parte", std::process::id()));
        let mut out = io::BufWriter::new(fs::File::create(&part)?);
        out.write_all(MAGIC)?;
        for size in [self.items.len(), self.names.len(), self.lower.len()] {
            out.write_all(&(size as u64).to_le_bytes())?;
        }
        for item in &self.items {
            for n in [item.parent, item.name, item.lower] {
                out.write_all(&n.to_le_bytes())?;
            }
            for n in [item.name_len, item.lower_len] {
                out.write_all(&n.to_le_bytes())?;
            }
            out.write_all(&[item.flags])?;
        }
        out.write_all(self.names.as_bytes())?;
        out.write_all(self.lower.as_bytes())?;
        out.into_inner()?.sync_all()?;
        fs::rename(part, path)
    }

    /// Lee un índice guardado. `None` si no está o no es coherente: el archivo podría estar dañado.
    pub fn load(path: &Path) -> Option<Data> {
        let bytes = fs::read(path).ok()?;
        let rest = bytes.strip_prefix(MAGIC.as_slice())?;
        let (sizes, rest) = rest.split_at_checked(24)?;
        let size = |i: usize| usize::try_from(u64::from_le_bytes(sizes[i * 8..i * 8 + 8].try_into().unwrap())).ok();
        let (count, names_len, lower_len) = (size(0)?, size(1)?, size(2)?);
        let (table, rest) = rest.split_at_checked(count.checked_mul(RECORD)?)?;
        let (names, lower) = rest.split_at_checked(names_len)?;
        if lower.len() != lower_len {
            return None;
        }
        let names = String::from_utf8(names.to_vec()).ok()?;
        let lower = String::from_utf8(lower.to_vec()).ok()?;
        let mut items = Vec::with_capacity(count);
        for (i, r) in table.chunks_exact(RECORD).enumerate() {
            let long = |at: usize| u32::from_le_bytes(r[at..at + 4].try_into().unwrap());
            let short = |at: usize| u16::from_le_bytes(r[at..at + 2].try_into().unwrap());
            let item = Item { parent: long(0), name: long(4), lower: long(8), name_len: short(12), lower_len: short(14), flags: r[16] };
            // El padre va siempre antes (así no hay vueltas) y los nombres caen dentro de su texto.
            let parent = item.parent == NO_PARENT || (item.parent as usize) < i;
            let name = names.get(item.name as usize..item.name as usize + item.name_len as usize);
            let low = item.lower_len == 0 || lower.get(item.lower as usize..item.lower as usize + item.lower_len as usize).is_some();
            if !parent || name.is_none() || !low {
                return None;
            }
            items.push(item);
        }
        Some(Data { items, names, lower, seen: HashMap::new() })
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
        let (names, paths) = words(text);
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

/// Lo escrito, en minúsculas: las palabras que se buscan en el nombre y las que (con `\`) en la ruta.
fn words(text: &str) -> (Vec<String>, Vec<String>) {
    text.to_lowercase().split_whitespace().map(|w| w.replace('/', "\\")).partition(|w| !w.contains('\\'))
}

/// Lo creado o renombrado desde el último recorrido.
type Fresh = Arc<Mutex<HashSet<PathBuf>>>;

/// Tope de lo recordado entre recorridos, y de lo que se mira de una carpeta que llega entera.
const MAX_FRESH: usize = 100_000;

/// Apunta en `fresh` lo que aparece bajo `roots` mientras el observador siga vivo.
///
/// shortcut: si el disco cambia más rápido de lo que se leen los avisos, Windows descarta algunos; esos
/// salen en el siguiente recorrido.
fn watch_new(roots: &[PathBuf], fresh: &Fresh) -> Option<notify::RecommendedWatcher> {
    let fresh = fresh.clone();
    let mut watcher = notify::recommended_watcher(move |event: notify::Result<notify::Event>| {
        use notify::{EventKind, event::ModifyKind};
        let Ok(event) = event else { return };
        if !matches!(event.kind, EventKind::Create(_) | EventKind::Modify(ModifyKind::Name(_))) {
            return;
        }
        let Ok(mut fresh) = fresh.lock() else { return };
        for path in event.paths {
            if path.components().any(|c| c.as_os_str().eq_ignore_ascii_case("$Recycle.Bin")) {
                continue;
            }
            // Una carpeta movida o renombrada no avisa de lo que lleva dentro.
            let mut inside = if matches!(event.kind, EventKind::Modify(_)) { vec![path.clone()] } else { Vec::new() };
            while let Some(dir) = inside.pop() {
                for entry in fs::read_dir(dir).into_iter().flatten().flatten() {
                    if fresh.len() >= MAX_FRESH {
                        return;
                    }
                    if entry.file_type().is_ok_and(|k| k.is_dir()) {
                        inside.push(entry.path());
                    }
                    fresh.insert(entry.path());
                }
            }
            if fresh.len() < MAX_FRESH {
                fresh.insert(path);
            }
        }
    })
    .ok()?;
    for root in roots {
        // Un disco que no se pueda observar se queda con el recorrido periódico.
        let _ = watcher.watch(root, notify::RecursiveMode::Recursive);
    }
    Some(watcher)
}

/// Está oculto él o alguna carpeta por encima (las raíces de disco no cuentan: Windows las marca así).
fn hidden_path(path: &Path) -> bool {
    path.ancestors().filter(|a| a.parent().is_some()).any(|a| fs::symlink_metadata(a).is_ok_and(|m| m.file_attributes() & 0x2 != 0))
}

/// Lo nuevo que coincide, con lo que empieza por la primera palabra delante.
fn fresh_matches(fresh: &Fresh, text: &str, hidden: bool, limit: usize) -> Vec<Entry> {
    let (names, paths) = words(text);
    if names.is_empty() && paths.is_empty() {
        return Vec::new();
    }
    let mut found: Vec<(bool, usize, PathBuf)> = fresh.lock().map_or_else(|_| Vec::new(), |fresh| {
        fresh
            .iter()
            .filter_map(|path| {
                let name = lowered(&path.file_name()?.to_string_lossy());
                let full = if paths.is_empty() { String::new() } else { lowered(&path.to_string_lossy()) };
                let fits = names.iter().all(|w| name.contains(w.as_str())) && paths.iter().all(|w| full.contains(w.as_str()));
                fits.then(|| (!names.first().is_some_and(|w| name.starts_with(w.as_str())), name.len(), path.clone()))
            })
            .collect()
    });
    found.sort();
    // En el disco se mira solo hasta tener suficientes: lo borrado y lo oculto no salen.
    found.into_iter().filter(|(.., path)| hidden || !hidden_path(path)).filter_map(|(.., path)| entry_for(path)).take(limit).collect()
}

/// Recorre `roots` con varios hilos y devuelve el índice. `progress` cuenta lo visto hasta ahora.
pub fn build(roots: &[PathBuf], progress: &AtomicU64, stop: &AtomicBool, background: bool) -> Data {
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
                if background {
                    low_priority();
                }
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
    data.compact();
    data
}

/// Dónde se guarda el índice entre una vez y otra.
pub fn cache_file() -> Option<PathBuf> {
    std::env::var_os("LOCALAPPDATA").map(|base| PathBuf::from(base).join(r"Explorador\indice.bin"))
}

/// Cada cuánto se vuelve a escribir en disco, como mucho.
const SAVE_EVERY: Duration = Duration::from_secs(60 * 60);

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
    fresh: Fresh,
    _watcher: Option<notify::RecommendedWatcher>,
}

impl Drop for Index {
    fn drop(&mut self) {
        self.shared.stop.store(true, Relaxed);
    }
}

/// Cuántos resultados como máximo (los mejores).
pub const MAX_RESULTS: usize = 5000;

impl Index {
    pub fn start(wake: extras::Wake) -> Index {
        let shared = Arc::new(Shared { data: RwLock::new(Arc::new(Data::default())), ready: AtomicBool::new(false), progress: AtomicU64::new(0), stop: AtomicBool::new(false) });
        let worker = shared.clone();
        // Antes de empezar a recorrer: lo que se cree mientras tanto tampoco se pierde.
        let fresh = Fresh::default();
        let watcher = watch_new(&fixed_drives(), &fresh);
        let new = fresh.clone();
        std::thread::spawn(move || {
            let cache = cache_file();
            // Lo guardado la vez anterior sirve mientras se recorre de nuevo.
            if let Some(data) = cache.as_deref().and_then(Data::load) {
                if let Ok(mut slot) = worker.data.write() {
                    *slot = Arc::new(data);
                }
                worker.ready.store(true, Relaxed);
                wake.ping();
            }
            let (mut first, mut saved) = (true, None::<Instant>);
            while !worker.stop.load(Relaxed) {
                // Lo apuntado hasta ahora ya lo verá este recorrido.
                let seen: Vec<PathBuf> = new.lock().map_or_else(|_| Vec::new(), |n| n.iter().cloned().collect());
                // El primero va sin frenos (falta o está atrasado). Los demás, sin molestar.
                let background = !std::mem::take(&mut first);
                let data = build(&fixed_drives(), &worker.progress, &worker.stop, background);
                if worker.stop.load(Relaxed) {
                    return;
                }
                let data = Arc::new(data);
                if let Ok(mut slot) = worker.data.write() {
                    *slot = data.clone();
                }
                worker.ready.store(true, Relaxed);
                if let Ok(mut new) = new.lock() {
                    for path in &seen {
                        new.remove(path);
                    }
                }
                wake.ping();
                if let Some(cache) = cache.as_deref().filter(|_| saved.is_none_or(|at| at.elapsed() >= SAVE_EVERY)) {
                    // Si falla (disco lleno, otro proceso leyéndolo), se intenta tras el siguiente recorrido.
                    saved = data.save(cache).ok().map(|()| Instant::now());
                }
                // Se espera mirando cada segundo si hay que parar.
                for _ in 0..REFRESH.as_secs() {
                    if worker.stop.load(Relaxed) {
                        return;
                    }
                    std::thread::sleep(Duration::from_secs(1));
                }
            }
        });
        Index { shared, fresh, _watcher: watcher }
    }

    /// (¿listo?, elementos): los del índice si está listo, o los vistos hasta ahora si se está construyendo.
    pub fn status(&self) -> (bool, usize) {
        let ready = self.shared.ready.load(Relaxed);
        let count = if ready { self.shared.data.read().map_or(0, |d| d.len()) } else { self.shared.progress.load(Relaxed) as usize };
        (ready, count)
    }

    /// Busca en otro hilo y manda los resultados (ya comprobados en el disco) por el canal de la búsqueda.
    pub fn search(&self, text: &str, hidden: bool, limit: usize, wake: extras::Wake) -> extras::Search {
        let (send, found) = mpsc::channel();
        let search = extras::Search::new(found);
        let (stop, done) = (search.stop_flag(), search.done_flag());
        let (data, text) = (self.shared.data.read().map(|d| d.clone()).unwrap_or_default(), text.to_owned());
        let fresh = self.fresh.clone();
        std::thread::spawn(move || {
            let _finish = extras::Finish::new(done, wake.clone());
            // Primero lo recién creado, que es lo que más se busca.
            let mut new = HashSet::new();
            for entry in fresh_matches(&fresh, &text, hidden, limit) {
                new.insert(entry.path.clone());
                if send.send(entry).is_err() {
                    return;
                }
            }
            wake.ping();
            // De más, por los que ya no existan.
            let ids = data.query(&text, hidden, limit.saturating_mul(5).min(MAX_RESULTS), &stop);
            let mut sent = new.len();
            for id in ids {
                if stop.load(Relaxed) {
                    return;
                }
                if sent >= limit {
                    break;
                }
                // Se mira en el disco: lo borrado desde el último recorrido no sale.
                if let Some(entry) = Some(data.path(id)).filter(|p| !new.contains(p)).and_then(entry_for) {
                    if send.send(entry).is_err() {
                        return;
                    }
                    sent += 1;
                    if sent <= 8 || sent % 200 == 0 {
                        wake.ping();
                    }
                }
            }
            wake.ping();
        });
        search
    }
}

pub(crate) fn entry_for(path: PathBuf) -> Option<Entry> {
    let meta = fs::symlink_metadata(&path).ok()?;
    Some(Entry {
        name: path.file_name().map_or_else(|| path.display().to_string(), |n| n.to_string_lossy().into_owned()),
        is_dir: meta.is_dir(),
        hidden: meta.file_attributes() & 0x2 != 0,
        size: if meta.is_dir() { 0 } else { meta.len() },
        modified: meta.modified().ok(),
        cloud: crate::cloud::state(&path, meta.file_attributes(), meta.is_dir()),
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
        let data = build(std::slice::from_ref(&root), &AtomicU64::new(0), &AtomicBool::new(false), false);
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
        let mut drive = Data::default();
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
    fn los_nombres_repetidos_se_guardan_una_vez() {
        let mut data = Data::default();
        let root = data.push("C:", NO_PARENT, DIR);
        let first = data.push("Index.js", root, 0);
        let again = data.push("Index.js", first, 0);
        assert_eq!((data.names.as_str(), data.lower.as_str()), ("C:Index.js", "c:index.js"));
        assert_eq!(data.path(again), PathBuf::from("C:\\Index.js\\Index.js"));
    }

    #[test]
    fn se_guarda_y_se_vuelve_a_leer_y_lo_danado_se_rechaza() {
        let (root, data) = tree();
        let file = root.join("indice.bin");
        data.save(&file).unwrap();
        let back = Data::load(&file).expect("se lee");
        let stop = AtomicBool::new(false);
        for text in ["informe", "año", "cena"] {
            let paths = |d: &Data| d.query(text, false, 50, &stop).into_iter().map(|id| d.path(id)).collect::<Vec<_>>();
            assert_eq!(paths(&data), paths(&back));
        }
        // Cortado, con otra cabecera o con un padre imposible: no se usa.
        let good = fs::read(&file).unwrap();
        let mut bad_parent = good.clone();
        bad_parent[32..36].copy_from_slice(&7u32.to_le_bytes());
        for broken in [good[..good.len() - 1].to_vec(), [b"X", &good[1..]].concat(), bad_parent] {
            fs::write(&file, broken).unwrap();
            assert!(Data::load(&file).is_none());
        }
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn lo_recien_creado_se_encuentra_sin_volver_a_recorrer() {
        let root = std::env::temp_dir().join(format!("explorador-nuevo-{}", std::process::id()));
        fs::create_dir_all(&root).unwrap();
        let fresh = Fresh::default();
        let _watcher = watch_new(std::slice::from_ref(&root), &fresh).expect("observador");
        fs::create_dir(root.join("carpetaCopada")).unwrap();
        // La carpeta temporal cuelga de AppData, que está oculta: se piden los ocultos.
        let find = |text: &str| fresh_matches(&fresh, text, true, 8).into_iter().map(|e| e.name).collect::<Vec<_>>();
        let wait = |text: &str| {
            for _ in 0..100 {
                if !find(text).is_empty() {
                    break;
                }
                std::thread::sleep(Duration::from_millis(20));
            }
            find(text)
        };
        assert_eq!(wait("carpetacopada"), ["carpetaCopada"]);
        fs::rename(root.join("carpetaCopada"), root.join("renombrada")).unwrap();
        assert_eq!(wait("renombrada"), ["renombrada"]);
        // Lo que ya no existe no sale.
        assert!(find("copada").is_empty());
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
        let data = build(&fixed_drives(), &progress, &AtomicBool::new(false), false);
        println!("indexados {} elementos de {:?} en {:?}", data.len(), fixed_drives(), started.elapsed());
        println!("memoria de los nombres: {:.1} MB (original) + {:.1} MB (minúsculas) + {:.1} MB (tabla)", data.names.len() as f64 / 1e6, data.lower.len() as f64 / 1e6, (data.items.len() * std::mem::size_of::<Item>()) as f64 / 1e6);
        let file = std::env::temp_dir().join("explorador-medicion.bin");
        let started = std::time::Instant::now();
        data.save(&file).unwrap();
        println!("guardado en {:?}: {:.1} MB", started.elapsed(), fs::metadata(&file).unwrap().len() as f64 / 1e6);
        let started = std::time::Instant::now();
        assert!(Data::load(&file).is_some());
        println!("leído en {:?}", started.elapsed());
        let _ = fs::remove_file(file);
        for text in ["windows", "informe", "dll", "a", "users appdata json", "program files\\micro"] {
            let started = std::time::Instant::now();
            let hits = data.query(text, false, MAX_RESULTS, &AtomicBool::new(false));
            println!("«{text}»: {} resultados en {:?}", hits.len(), started.elapsed());
        }
    }
}
