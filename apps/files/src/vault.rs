//! Folder vaults: a folder with one AES-256 encrypted 7z per file and an encrypted `index.7z` that holds
//! the names and the tree. A change writes only what changed, and 7-Zip opens every part with the password.
//!
//! Paths inside the vault use `/` and have no leading slash.

use std::{
    collections::BTreeMap,
    fs,
    io::{self, Read, Write},
    path::{Path, PathBuf},
    sync::atomic::Ordering::Relaxed,
};

use sevenz_rust2::{
    encoder_options::AesEncoderOptions, ArchiveEntry, ArchiveReader, ArchiveWriter, EncoderConfiguration, EncoderMethod, Password,
};

use crate::{i18n::tr, ops::Progress};

const INDEX: &str = "index.7z";
/// 2^19 rounds, as 7-Zip does. The salt is one per vault, so the key is derived once, not per file.
const CYCLES: u8 = 19;

#[derive(Clone, Debug, PartialEq)]
pub enum Item {
    File { part: String, size: u64 },
    /// `ask`: the password is asked for again to enter it. A barrier of the program, not a second encryption.
    Folder { ask: bool },
}

pub struct Vault {
    dir: PathBuf,
    password: String,
    salt: [u8; 16],
    pub items: BTreeMap<String, Item>,
    /// Held while unlocked, so two windows do not overwrite each other's index.
    _lock: fs::File,
}

fn lock(dir: &Path) -> io::Result<fs::File> {
    let mut open = fs::OpenOptions::new();
    open.write(true).create(true).truncate(false);
    #[cfg(windows)]
    std::os::windows::fs::OpenOptionsExt::share_mode(&mut open, 0);
    open
        .open(dir.join(".lock"))
        .map_err(|_| busy())
        .and_then(|file| exclusive(file).map_err(|_| busy()))
}

fn busy() -> io::Error {
    io::Error::other(tr("the vault is open in another window", "la bóveda está abierta en otra ventana"))
}

/// Windows opens the file without sharing it. Elsewhere the lock is asked for, and goes with the file.
#[cfg(windows)]
fn exclusive(file: fs::File) -> io::Result<fs::File> {
    Ok(file)
}

#[cfg(not(windows))]
fn exclusive(file: fs::File) -> io::Result<fs::File> {
    use std::os::fd::AsRawFd as _;
    match unsafe { libc::flock(file.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) } {
        0 => Ok(file),
        _ => Err(io::Error::last_os_error()),
    }
}

fn options(password: &str) -> AesEncoderOptions {
    let mut options = AesEncoderOptions::new(Password::new(password));
    options.num_cycles_power = CYCLES;
    options
}

/// A name for a new part, from the system's random generator.
fn random_name(password: &str) -> String {
    options(password).iv.iter().map(|b| format!("{b:02x}")).collect::<String>() + ".7z"
}

/// Writes one encrypted 7z holding `data` as `name`. It appears complete or not at all.
fn write_part(to: &Path, name: &str, data: &mut dyn Read, password: &str, salt: [u8; 16]) -> io::Result<()> {
    let mut aes = options(password);
    aes.salt = salt;
    // Encrypted, not compressed: LZMA2 managed under 3 MB/s here, and a vault is for keeping, not for shrinking.
    let method = EncoderConfiguration::new(EncoderMethod::COPY);
    let tmp = to.with_extension("tmp");
    let written = (|| {
        // Buffered: the encryption writes in tiny pieces, and each one would be a write to the disk.
        let file = io::BufWriter::with_capacity(1 << 20, fs::File::create(&tmp)?);
        let mut writer = ArchiveWriter::new(file).map_err(io::Error::other)?;
        writer.set_content_methods(vec![aes.into(), method]);
        writer.push_archive_entry(ArchiveEntry::new_file(name), Some(data)).map_err(io::Error::other)?;
        writer.finish()?.into_inner()?.sync_all()?;
        fs::rename(&tmp, to)
    })();
    if written.is_err() {
        let _ = fs::remove_file(&tmp);
    }
    written
}

/// Decrypts the only entry of a part into `out`.
fn read_part(from: &Path, password: &str, out: &mut dyn Write) -> io::Result<()> {
    let mut reader = ArchiveReader::open(from, Password::new(password)).map_err(io::Error::other)?;
    reader
        .for_each_entries(|_, data| {
            io::copy(data, out)?;
            Ok(true)
        })
        .map_err(io::Error::other)
}

/// A name Windows accepts and that cannot leave the vault when extracted.
fn valid(path: &str) -> bool {
    path.split('/').all(|part| !matches!(part, "" | "." | "..") && !part.contains(['\\', ':', '\t', '\n', '\r']))
}

fn parent(path: &str) -> &str {
    path.rsplit_once('/').map_or("", |(parent, _)| parent)
}

impl Vault {
    /// A new vault in `dir`, which must not exist or be empty.
    pub fn create(dir: &Path, password: &str) -> io::Result<Vault> {
        fs::create_dir_all(dir)?;
        if fs::read_dir(dir)?.next().is_some() {
            return Err(io::Error::other(tr("the folder is not empty", "la carpeta no está vacía")));
        }
        let vault = Vault { dir: dir.into(), password: password.into(), salt: options(password).salt, items: BTreeMap::new(), _lock: lock(dir)? };
        vault.save(&vault.items)?;
        Ok(vault)
    }

    pub fn is_vault(dir: &Path) -> bool {
        dir.join(INDEX).is_file()
    }

    pub fn unlock(dir: &Path, password: &str) -> io::Result<Vault> {
        let held = lock(dir)?;
        let wrong = || io::Error::other(tr("wrong password or damaged vault", "contraseña incorrecta o bóveda dañada"));
        let mut text = Vec::new();
        read_part(&dir.join(INDEX), password, &mut text).map_err(|_| wrong())?;
        let text = String::from_utf8(text).map_err(|_| wrong())?;
        let mut lines = text.lines();
        let hex = lines.next().filter(|s| s.len() == 32).ok_or_else(wrong)?;
        let mut salt = [0u8; 16];
        for (i, byte) in salt.iter_mut().enumerate() {
            *byte = u8::from_str_radix(hex.get(i * 2..i * 2 + 2).ok_or_else(wrong)?, 16).map_err(|_| wrong())?;
        }
        let mut items = BTreeMap::new();
        for line in lines {
            let mut field = line.splitn(4, '\t');
            let (Some(kind), Some(part), Some(number), Some(path)) = (field.next(), field.next(), field.next(), field.next()) else {
                return Err(wrong());
            };
            let number: u64 = number.parse().map_err(|_| wrong())?;
            let item = match kind {
                "d" => Item::Folder { ask: number == 1 },
                // The part is a file of the vault, never a path to somewhere else.
                "f" if part.strip_suffix(".7z").is_some_and(|s| s.bytes().all(|b| b.is_ascii_hexdigit())) => {
                    Item::File { part: part.into(), size: number }
                }
                _ => return Err(wrong()),
            };
            if !valid(path) {
                return Err(wrong());
            }
            items.insert(path.to_owned(), item);
        }
        Ok(Vault { dir: dir.into(), password: password.into(), salt, items, _lock: held })
    }

    /// To ask again before entering a protected folder.
    pub fn password_is(&self, typed: &str) -> bool {
        self.password == typed
    }

    fn save(&self, items: &BTreeMap<String, Item>) -> io::Result<()> {
        let mut text: String = self.salt.iter().map(|b| format!("{b:02x}")).collect();
        for (path, item) in items {
            text += &match item {
                Item::File { part, size } => format!("\nf\t{part}\t{size}\t{path}"),
                Item::Folder { ask } => format!("\nd\t\t{}\t{path}", u8::from(*ask)),
            };
        }
        write_part(&self.dir.join(INDEX), "index.txt", &mut text.as_bytes(), &self.password, self.salt)
    }

    /// Whether `path` can be created: a valid name, inside an existing folder, not taken (ignoring case).
    fn free(&self, items: &BTreeMap<String, Item>, path: &str) -> io::Result<()> {
        let inside = parent(path);
        if !valid(path) || !(inside.is_empty() || matches!(items.get(inside), Some(Item::Folder { .. }))) {
            return Err(io::Error::other(tr("invalid name", "nombre no válido")));
        }
        let lower = path.to_lowercase();
        if items.keys().any(|k| k.to_lowercase() == lower) {
            return Err(io::Error::other(tr("something with that name already exists", "ya existe algo con ese nombre")));
        }
        Ok(())
    }

    /// Encrypts a file or a whole folder into the folder `into` ("" is the root). All or nothing;
    /// the originals are not touched.
    pub fn add(&mut self, source: &Path, into: &str, progress: &Progress) -> io::Result<()> {
        // Adding the vault (or what holds it) would read the parts being written.
        if self.dir.starts_with(source) || source.starts_with(&self.dir) {
            return Err(io::Error::other(tr("the vault cannot go inside itself", "la bóveda no puede ir dentro de sí misma")));
        }
        let mut items = self.items.clone();
        let mut parts = Vec::new();
        let added = self.add_to(source, into, &mut items, &mut parts, progress).and_then(|()| self.save(&items));
        match added {
            Ok(()) => self.items = items,
            Err(_) => parts.iter().for_each(|p| drop(fs::remove_file(p))),
        }
        added
    }

    fn add_to(&self, source: &Path, into: &str, items: &mut BTreeMap<String, Item>, parts: &mut Vec<PathBuf>, progress: &Progress) -> io::Result<()> {
        let name = source.file_name().and_then(|n| n.to_str()).ok_or_else(|| io::Error::other(tr("invalid name", "nombre no válido")))?;
        let path = if into.is_empty() { name.to_owned() } else { format!("{into}/{name}") };
        self.free(items, &path)?;
        let meta = fs::symlink_metadata(source)?;
        if meta.is_symlink() {
            // A link could lead anywhere, or back to its own folder.
            return Ok(());
        }
        if meta.is_dir() {
            items.insert(path.clone(), Item::Folder { ask: false });
            for entry in fs::read_dir(source)? {
                self.add_to(&entry?.path(), &path, items, parts, progress)?;
            }
        } else {
            let part = random_name(&self.password);
            let to = self.dir.join(&part);
            write_part(&to, &path, &mut Counted(fs::File::open(source)?, progress), &self.password, self.salt)?;
            parts.push(to);
            items.insert(path, Item::File { part, size: meta.len() });
            progress.files.fetch_add(1, Relaxed);
        }
        Ok(())
    }

    /// Decrypts a file into `out`: memory to look at it, or a file to take it out.
    pub fn read(&self, path: &str, out: &mut dyn Write) -> io::Result<()> {
        match self.items.get(path) {
            Some(Item::File { part, .. }) => read_part(&self.dir.join(part), &self.password, out),
            _ => Err(io::ErrorKind::NotFound.into()),
        }
    }

    /// Decrypts a file or a whole folder into the folder `to`, and returns what it created.
    pub fn extract(&self, path: &str, to: &Path) -> io::Result<PathBuf> {
        let target = to.join(path.rsplit('/').next().unwrap_or(path));
        match self.items.get(path) {
            Some(Item::File { .. }) => self.read(path, &mut fs::File::create_new(&target)?)?,
            Some(Item::Folder { .. }) => {
                fs::create_dir(&target)?;
                let inside = format!("{path}/");
                for child in self.items.keys().filter(|k| k.strip_prefix(&inside).is_some_and(|r| !r.contains('/'))) {
                    self.extract(child, &target)?;
                }
            }
            None => return Err(io::ErrorKind::NotFound.into()),
        }
        Ok(target)
    }

    fn change(&mut self, edit: impl FnOnce(&Self, &mut BTreeMap<String, Item>) -> io::Result<()>) -> io::Result<()> {
        let mut items = self.items.clone();
        edit(self, &mut items)?;
        self.save(&items)?;
        self.items = items;
        Ok(())
    }

    pub fn new_folder(&mut self, path: &str) -> io::Result<()> {
        self.change(|vault, items| {
            vault.free(items, path)?;
            items.insert(path.into(), Item::Folder { ask: false });
            Ok(())
        })
    }

    pub fn set_ask(&mut self, folder: &str, ask: bool) -> io::Result<()> {
        self.change(|_, items| match items.get_mut(folder) {
            Some(Item::Folder { ask: now }) => {
                *now = ask;
                Ok(())
            }
            _ => Err(io::ErrorKind::NotFound.into()),
        })
    }

    /// Renames or moves. Only the index is written.
    pub fn rename(&mut self, from: &str, to: &str) -> io::Result<()> {
        self.change(|vault, items| {
            let inside = format!("{from}/");
            if to.starts_with(&inside) {
                return Err(io::Error::other(tr("a folder cannot go inside itself", "una carpeta no puede ir dentro de sí misma")));
            }
            let item = items.remove(from).ok_or(io::ErrorKind::NotFound)?;
            vault.free(items, to)?;
            items.insert(to.into(), item);
            let below: Vec<String> = items.keys().filter(|k| k.starts_with(&inside)).cloned().collect();
            for old in below {
                if let Some(item) = items.remove(&old) {
                    items.insert(format!("{to}/{}", &old[inside.len()..]), item);
                }
            }
            Ok(())
        })
    }

    /// Deletes a file or a folder with what it holds. There is no recycle bin inside a vault.
    pub fn remove(&mut self, path: &str) -> io::Result<()> {
        let inside = format!("{path}/");
        let mut parts = Vec::new();
        self.change(|_, items| {
            items.retain(|k, item| {
                let gone = k == path || k.starts_with(&inside);
                if let (true, Item::File { part, .. }) = (gone, item) {
                    parts.push(part.clone());
                }
                !gone
            });
            Ok(())
        })?;
        // After the index: an interruption leaves a spare part, never a listed file without content.
        parts.iter().for_each(|p| drop(fs::remove_file(self.dir.join(p))));
        Ok(())
    }
}

/// Counts what is read for the progress bar, and stops if cancelled.
struct Counted<'a>(fs::File, &'a Progress);

impl Read for Counted<'_> {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        if self.1.cancel.load(Relaxed) {
            return Err(io::Error::other(tr("cancelled", "cancelado")));
        }
        let read = self.0.read(buf)?;
        self.1.bytes.fetch_add(read as u64, Relaxed);
        Ok(read)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scratch(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("talis-vault-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn content(vault: &Vault, path: &str) -> Vec<u8> {
        let mut out = Vec::new();
        vault.read(path, &mut out).unwrap();
        out
    }

    fn parts(dir: &Path) -> usize {
        fs::read_dir(dir).unwrap().flatten().filter(|e| e.path().extension().is_some_and(|x| x == "7z")).count()
    }

    #[test]
    fn keeps_encrypts_and_changes_files() {
        let root = scratch("basic");
        let source = root.join("docs");
        fs::create_dir(&source).unwrap();
        fs::write(source.join("secret-name.txt"), b"hidden words").unwrap();
        fs::write(source.join("photo.jpg"), b"raw picture bytes").unwrap();
        fs::write(source.join("empty"), b"").unwrap();
        let dir = root.join("v.vault");

        let mut vault = Vault::create(&dir, "pass").unwrap();
        let (progress, stopped) = (Progress::default(), Progress::default());
        stopped.cancel.store(true, Relaxed);
        assert!(vault.add(&source, "", &stopped).is_err());
        assert_eq!(parts(&dir), 1, "a cancelled copy leaves nothing");
        vault.add(&source, "", &progress).unwrap();
        assert!(vault.add(&source, "", &progress).is_err(), "never overwrites");
        assert!(vault.add(&root, "", &progress).is_err(), "not inside itself");
        assert_eq!(parts(&dir), 4);
        assert!(Vault::unlock(&dir, "pass").is_err(), "one holder at a time");
        drop(vault);

        // Neither names nor content can be read from the disk, also of what is stored uncompressed.
        for entry in fs::read_dir(&dir).unwrap().flatten() {
            let bytes = fs::read(entry.path()).unwrap();
            for plain in ["secret-name", "hidden words", "raw picture"] {
                assert!(!bytes.windows(plain.len()).any(|w| w == plain.as_bytes()));
                let wide: Vec<u8> = plain.encode_utf16().flat_map(u16::to_le_bytes).collect();
                assert!(!bytes.windows(wide.len()).any(|w| w == wide));
            }
            if entry.path().extension().is_some_and(|x| x == "7z") {
                assert!(sevenz_rust2::Archive::open(entry.path()).is_err(), "header is encrypted");
            }
        }
        assert!(Vault::unlock(&dir, "other").is_err());

        let mut vault = Vault::unlock(&dir, "pass").unwrap();
        assert_eq!(content(&vault, "docs/secret-name.txt"), b"hidden words");
        assert_eq!(content(&vault, "docs/photo.jpg"), b"raw picture bytes");
        assert_eq!(content(&vault, "docs/empty"), b"");

        vault.new_folder("private").unwrap();
        vault.set_ask("private", true).unwrap();
        vault.rename("docs", "private/docs").unwrap();
        assert!(vault.rename("private", "private/docs/x").is_err());
        drop(vault);
        let mut vault = Vault::unlock(&dir, "pass").unwrap();
        assert_eq!(vault.items["private"], Item::Folder { ask: true });
        assert_eq!(content(&vault, "private/docs/photo.jpg"), b"raw picture bytes");
        let out = vault.extract("private", &root).unwrap();
        assert_eq!(fs::read(out.join("docs/secret-name.txt")).unwrap(), b"hidden words");

        vault.remove("private").unwrap();
        assert!(vault.items.is_empty());
        assert_eq!(parts(&dir), 1, "only the index is left");
        drop(vault);
        fs::remove_dir_all(root).unwrap();
    }

    /// `cargo test --release -p talis-files vault_speed -- --ignored --nocapture`
    #[test]
    #[ignore = "writes 100 MB to disk: run by hand"]
    fn vault_speed() {
        let root = scratch("speed");
        // Not a media extension and nothing to squeeze: the worst case for whatever compresses.
        let source = root.join("big.bin");
        let mut file = fs::File::create(&source).unwrap();
        let mut seed = 0x9e37_79b9_u32;
        for _ in 0..48 {
            let block: Vec<u8> = (0..1 << 20)
                .map(|_| {
                    seed ^= seed << 13;
                    seed ^= seed >> 17;
                    seed ^= seed << 5;
                    seed as u8
                })
                .collect();
            file.write_all(&block).unwrap();
        }
        file.sync_all().unwrap();
        let mut vault = Vault::create(&root.join("v"), "pass").unwrap();
        let started = std::time::Instant::now();
        vault.add(&source, "", &Progress::default()).unwrap();
        println!("add 48 MB: {:?}", started.elapsed());
        let started = std::time::Instant::now();
        vault.read("big.bin", &mut io::sink()).unwrap();
        println!("read 48 MB: {:?}", started.elapsed());
        let started = std::time::Instant::now();
        vault.rename("big.bin", "other.bin").unwrap();
        println!("rename: {:?}", started.elapsed());
        drop(vault);
        fs::remove_dir_all(root).unwrap();
    }
}
