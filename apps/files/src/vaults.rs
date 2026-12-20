//! Folder vaults inside the window: what is unlocked, and how each action applies to what is inside.
//! The format and the encryption are in `vault.rs`.

use std::{
    collections::{BTreeMap, HashSet},
    fs, io,
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicUsize, Ordering::Relaxed},
        Arc, Mutex,
    },
    time::{Duration, Instant},
};

use crate::{
    i18n::tr,
    title,
    vault::{Item, Vault},
    Action, App, Dialog, Done, Entry,
};

pub const EXTENSION: &str = "vault";

/// An unlocked vault of this window. Dropping it forgets the key and deletes the decrypted copies.
pub struct Unlocked {
    vault: Arc<Mutex<Vault>>,
    /// The index as last seen: the window lists from it while a job holds the vault.
    items: BTreeMap<String, Item>,
    used: Instant,
    /// Protected folders the password was given for.
    granted: HashSet<String>,
    temp: PathBuf,
}

impl Drop for Unlocked {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.temp);
    }
}

pub fn temp_root() -> PathBuf {
    std::env::temp_dir().join(format!("talis-vault-open-{}", std::process::id()))
}

/// Whether a folder is shown as a vault: by its extension, which the window then hides.
pub fn named(path: &Path) -> bool {
    path.extension().is_some_and(|e| e.eq_ignore_ascii_case(EXTENSION))
}

/// Errors are written lowercase to follow "Cannot ...:"; shown alone they start with a capital.
pub fn sentence(text: &str) -> String {
    let mut chars = text.chars();
    chars.next().map_or_else(String::new, |first| first.to_uppercase().chain(chars).collect())
}

/// Splits a path into the vault folder and what is inside, with `/`. `None` outside vaults.
pub fn split(path: &Path) -> Option<(PathBuf, String)> {
    let root = path.ancestors().find(|a| a.extension().is_some_and(|e| e.eq_ignore_ascii_case(EXTENSION)) && Vault::is_vault(a))?;
    let inner = path.strip_prefix(root).ok()?.components().map(|c| c.as_os_str().to_string_lossy()).collect::<Vec<_>>().join("/");
    Some((root.to_owned(), inner))
}

fn busy() -> io::Error {
    io::Error::other(tr("the vault is working: try again when it finishes", "la bóveda está trabajando: prueba cuando termine"))
}

/// The folders from the root down to `inner`, itself included.
fn folders(inner: &str) -> impl Iterator<Item = &str> {
    inner.match_indices('/').map(|(i, _)| &inner[..i]).chain((!inner.is_empty()).then_some(inner))
}

/// Decrypts a file or folder of a vault to a temporary copy, from any thread.
#[derive(Clone)]
pub struct Extractor(Vec<(PathBuf, Arc<Mutex<Vault>>, PathBuf)>);

impl Extractor {
    /// `None` if `path` is not inside an unlocked vault.
    pub fn extract(&self, path: &Path) -> Option<io::Result<PathBuf>> {
        static COUNT: AtomicUsize = AtomicUsize::new(0);
        let (root, inner) = split(path).filter(|(_, inner)| !inner.is_empty())?;
        let (_, vault, temp) = self.0.iter().find(|(r, ..)| *r == root)?;
        let dir = temp.join(COUNT.fetch_add(1, Relaxed).to_string());
        Some(fs::create_dir_all(&dir).and_then(|()| vault.lock().map_err(|_| busy())?.extract(&inner, &dir)))
    }
}

impl App {
    pub fn extractor(&self) -> Extractor {
        Extractor(self.vaults.iter().map(|(root, v)| (root.clone(), v.vault.clone(), v.temp.clone())).collect())
    }

    /// Whether entering `inner` needs the password: the vault is locked or a folder on the way is protected.
    pub fn vault_needs_password(&self, root: &Path, inner: &str) -> bool {
        let Some(open) = self.vaults.get(root) else {
            return true;
        };
        // While it is working the listing says so.
        folders(inner).any(|f| matches!(open.items.get(f), Some(Item::Folder { ask: true })) && !open.granted.contains(f))
    }

    /// The listing of a folder of a vault. Asks for the password if it is locked or protected.
    pub fn vault_list(&mut self, dir: &Path, root: &Path, inner: &str) -> io::Result<Vec<Entry>> {
        let locked = |app: &mut App| {
            if app.dialog.is_none() {
                app.dialog = Some(Dialog::Unlock(dir.to_owned(), String::new(), None));
            }
            Err(io::Error::other(tr("it is locked", "está bloqueada")))
        };
        if let Some(open) = self.vaults.get_mut(root) {
            if let Ok(vault) = open.vault.try_lock() {
                open.items.clone_from(&vault.items);
            }
            // Leaving a protected folder forgets it: entering again asks again.
            open.granted.retain(|folder| folders(inner).any(|f| f == folder));
        }
        if self.vault_needs_password(root, inner) {
            return locked(self);
        }
        let Some(open) = self.vaults.get_mut(root) else {
            return locked(self);
        };
        open.used = Instant::now();
        let prefix = if inner.is_empty() { String::new() } else { format!("{inner}/") };
        let entries = open.items.iter().filter_map(|(path, item)| {
            let name = path.strip_prefix(&prefix).filter(|rest| !rest.contains('/'))?;
            let (is_dir, size) = match item {
                Item::File { size, .. } => (false, *size),
                Item::Folder { .. } => (true, 0),
            };
            Some(Entry { path: dir.join(name), name: name.to_owned(), is_dir, hidden: false, size, cloud: None, modified: None })
        });
        Ok(entries.collect())
    }

    pub fn vault_create(&mut self, name: String, password: String, repeat: String) {
        let parent = self.dir();
        let problem = if name.trim().is_empty() {
            Some(tr("Write a name.", "Escribe un nombre."))
        } else if password.chars().count() < 8 {
            Some(tr("The password needs at least 8 characters.", "La contraseña necesita al menos 8 caracteres."))
        } else if password != repeat {
            Some(tr("The passwords do not match.", "Las contraseñas no coinciden."))
        } else {
            None
        };
        if let Some(problem) = problem {
            self.dialog = Some(Dialog::NewVault(name, password, repeat, Some(problem.to_owned())));
            return;
        }
        let root = parent.join(format!("{}.{EXTENSION}", name.trim()));
        match Vault::create(&root, &password) {
            Ok(vault) => {
                self.keep(root.clone(), vault);
                self.navigate(root);
            }
            Err(e) => self.dialog = Some(Dialog::Message(sentence(&e.to_string()))),
        }
    }

    fn keep(&mut self, root: PathBuf, vault: Vault) {
        static COUNT: AtomicUsize = AtomicUsize::new(0);
        let temp = temp_root().join(COUNT.fetch_add(1, Relaxed).to_string());
        let items = vault.items.clone();
        self.vaults.insert(root, Unlocked { vault: Arc::new(Mutex::new(vault)), items, used: Instant::now(), granted: HashSet::new(), temp });
    }

    /// The answer to the password dialog, to open the vault or to enter a protected folder.
    pub fn vault_unlock(&mut self, target: PathBuf, password: String) {
        let Some((root, inner)) = split(&target) else {
            return;
        };
        let opened = match self.vaults.get(&root) {
            Some(open) => match open.vault.try_lock() {
                Ok(vault) if vault.password_is(&password) => Ok(()),
                Ok(_) => Err(io::Error::other(tr("wrong password", "contraseña incorrecta"))),
                Err(_) => Err(busy()),
            },
            // shortcut: deriving the key holds the window for a moment; move to a thread if it shows.
            None => Vault::unlock(&root, &password).map(|vault| self.keep(root.clone(), vault)),
        };
        match opened {
            Ok(()) => {
                if let Some(open) = self.vaults.get_mut(&root) {
                    open.granted.extend(folders(&inner).map(str::to_owned));
                }
                // Asked from outside (nothing was opened yet) or while already standing there.
                if target == self.dir() {
                    self.load();
                } else {
                    self.navigate(target);
                }
            }
            Err(e) => self.dialog = Some(Dialog::Unlock(target, String::new(), Some(sentence(&e.to_string())))),
        }
    }

    /// Forgets the keys; the tabs that were inside go to the folder that holds the vault.
    pub fn vault_lock(&mut self, roots: Vec<PathBuf>) {
        for root in &roots {
            self.vaults.remove(root);
        }
        let outside = |tab: &mut crate::Tab| {
            for place in &mut tab.history {
                if let Some(root) = roots.iter().find(|r| place.starts_with(r)) {
                    *place = root.parent().unwrap_or(root).to_owned();
                }
            }
        };
        self.tabs.iter_mut().for_each(outside);
        if let Some(other) = &mut self.other {
            other.tabs.iter_mut().for_each(outside);
            self.swap_pane();
            self.reset_view();
            self.swap_pane();
        }
        self.reset_view();
    }

    /// Locks what has not been used for the configured time. Not during a job.
    pub fn vault_idle(&mut self) -> bool {
        if self.job.is_some() {
            return false;
        }
        let limit = Duration::from_secs(self.config.general.vault_minutes * 60);
        let idle: Vec<PathBuf> = self.vaults.iter().filter(|(_, v)| v.used.elapsed() >= limit).map(|(root, _)| root.clone()).collect();
        let any = !idle.is_empty();
        if any {
            self.vault_lock(idle);
        }
        any
    }

    /// Whether an action makes sense inside a vault; the rest need a real file on the disk.
    pub fn allowed_in_vault(&mut self, action: &Action) -> bool {
        if let Some((root, _)) = split(&self.dir())
            && let Some(open) = self.vaults.get_mut(&root)
        {
            open.used = Instant::now();
        }
        !matches!(
            action,
            Action::Cut
                | Action::Tag(_)
                | Action::Convert(_)
                | Action::Compress
                | Action::CompressAs(_)
                | Action::ExtractHere
                | Action::Properties
                | Action::FolderProperties
                | Action::OpenWith
                | Action::SendToPhone
                | Action::VerifyHash
                | Action::AddToTray(_)
                | Action::Pin(_)
                | Action::RunCommand(_)
                | Action::DeepSearch
                | Action::ShellInvoke(_)
                | Action::SearchEverywhere
        )
    }

    /// Runs a change to the index of a vault, and lists again.
    fn vault_change(&mut self, root: &Path, change: impl FnOnce(&mut Vault) -> io::Result<()>) {
        let Some(open) = self.vaults.get_mut(root) else {
            return;
        };
        open.used = Instant::now();
        let result = open.vault.try_lock().map_err(|_| busy()).and_then(|mut v| change(&mut v));
        let result = result.map_err(|e| io::Error::other(sentence(&e.to_string())));
        self.report(result);
    }

    pub fn vault_new_folder(&mut self, root: PathBuf, inner: String, name: &str) {
        let path = if inner.is_empty() { name.to_owned() } else { format!("{inner}/{name}") };
        self.vault_change(&root, |v| v.new_folder(&path));
    }

    pub fn vault_rename(&mut self, root: PathBuf, inner: String, name: &str) {
        let to = match inner.rsplit_once('/') {
            Some((parent, _)) => format!("{parent}/{name}"),
            None => name.to_owned(),
        };
        if to != inner {
            self.vault_change(&root, |v| v.rename(&inner, &to));
        }
    }

    pub fn vault_delete(&mut self, root: PathBuf, paths: &[PathBuf]) {
        let inners: Vec<String> = paths.iter().filter_map(|p| split(p)).map(|(_, inner)| inner).collect();
        self.vault_change(&root, |v| inners.iter().try_for_each(|inner| v.remove(inner)));
    }

    pub fn vault_ask(&mut self, folder: &Path, ask: bool) {
        if let Some((root, inner)) = split(folder) {
            self.vault_change(&root, |v| v.set_ask(&inner, ask));
        }
    }

    /// Whether a folder of a vault asks for the password again.
    pub fn vault_asks(&self, folder: &Path) -> bool {
        split(folder).is_some_and(|(root, inner)| {
            self.vaults.get(&root).is_some_and(|v| matches!(v.items.get(&inner), Some(Item::Folder { ask: true })))
        })
    }

    /// Copying or moving into a vault. From outside it encrypts a copy and keeps the original;
    /// within the same vault a move only rewrites the index.
    pub fn vault_receive(&mut self, sources: Vec<PathBuf>, root: PathBuf, inner: String, cut: bool) {
        let within: Vec<String> = sources.iter().filter_map(|s| split(s)).filter(|(r, i)| *r == root && !i.is_empty()).map(|(_, i)| i).collect();
        if cut && within.len() == sources.len() {
            self.vault_change(&root, |v| {
                within.iter().try_for_each(|from| {
                    let name = from.rsplit('/').next().unwrap_or(from);
                    let to = if inner.is_empty() { name.to_owned() } else { format!("{inner}/{name}") };
                    if to == *from { Ok(()) } else { v.rename(from, &to) }
                })
            });
            return;
        }
        let extractor = self.extractor();
        let Some(open) = self.vaults.get_mut(&root) else {
            // Dropped on a locked vault: open it first.
            let target = if inner.is_empty() { root } else { root.join(inner) };
            self.dialog = Some(Dialog::Unlock(target, String::new(), Some(tr("Unlock it and drop the files again.", "Desbloquéala y vuelve a soltar los archivos.").to_owned())));
            return;
        };
        open.used = Instant::now();
        let vault = open.vault.clone();
        self.spawn_job(move |progress| {
            progress.say(tr("Encrypting a copy", "Cifrando una copia"));
            for source in &sources {
                crate::ops::measure(source, progress);
            }
            let mut done = Done::default();
            for source in &sources {
                if progress.cancel.load(Relaxed) {
                    break;
                }
                // What comes from a vault is decrypted first, before taking the lock of this one.
                let added = match extractor.extract(source) {
                    Some(copy) => copy.and_then(|copy| vault.lock().map_err(|_| busy())?.add(&copy, &inner, progress)),
                    None => vault.lock().map_err(|_| busy()).and_then(|mut v| v.add(source, &inner, progress)),
                };
                if let Err(e) = added
                    && !progress.cancel.load(Relaxed)
                {
                    done.errors.push(format!("{}: {e}", title(source)));
                }
            }
            done
        });
    }
}
