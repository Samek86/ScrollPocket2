//! データルート配下の小さなファイルを、全体として書くか一切書かないかする。

use std::fmt;
use std::fs;
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use serde::Serialize;
use serde::de::DeserializeOwned;

use crate::clipboard::secret::protect;
use crate::log;

/// In front of a file that only this Windows account can read.
const SEALED: &[u8] = b"sealed:";

/// The exact state of a file when it was loaded. A guarded save compares
/// the file against this before replacing it, so a stale in-memory copy
/// cannot silently overwrite a newer shared file.
#[derive(Clone, PartialEq, Eq)]
pub enum Baseline {
    Missing,
    Present(Vec<u8>),
    Unknown,
}

impl fmt::Debug for Baseline {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Baseline::Missing => f.write_str("Missing"),
            Baseline::Present(bytes) => write!(f, "Present({} bytes)", bytes.len()),
            Baseline::Unknown => f.write_str("Unknown"),
        }
    }
}

impl Baseline {
    pub fn of(file: &Path) -> Baseline {
        match fs::read(file) {
            Ok(bytes) => Baseline::Present(bytes),
            Err(e) if e.kind() == io::ErrorKind::NotFound => Baseline::Missing,
            Err(_) => Baseline::Unknown,
        }
    }
}

static TEMP_COUNTER: AtomicU64 = AtomicU64::new(0);

fn unique_suffix() -> String {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    format!(
        "{}-{}-{}",
        std::process::id(),
        nanos,
        TEMP_COUNTER.fetch_add(1, Ordering::Relaxed)
    )
}

fn parent_dir(file: &Path) -> &Path {
    file.parent()
        .filter(|dir| !dir.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."))
}

/// Writes `file` whole or not at all, through a uniquely named temporary
/// file in the same folder. Two writers (including two PCs saving a shared
/// file) therefore never share or truncate each other's temporary file.
pub fn write(file: &Path, bytes: Vec<u8>) -> io::Result<()> {
    write_atomically(file, &bytes)
}

fn write_atomically(file: &Path, bytes: &[u8]) -> io::Result<()> {
    let dir = parent_dir(file);
    fs::create_dir_all(dir)?;
    let name = file.file_name().unwrap_or_default().to_string_lossy();
    let mut tmp = PathBuf::new();
    let mut opened = None;
    for _ in 0..16 {
        tmp = dir.join(format!(".{name}.{}.tmp", unique_suffix()));
        match fs::OpenOptions::new().write(true).create_new(true).open(&tmp) {
            Ok(handle) => {
                opened = Some(handle);
                break;
            }
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(e),
        }
    }
    let Some(mut handle) = opened else {
        return Err(io::Error::new(
            io::ErrorKind::AlreadyExists,
            "could not create a unique temporary file",
        ));
    };
    let written = handle.write_all(bytes).and_then(|()| handle.sync_all());
    drop(handle);
    if let Err(e) = written {
        let _ = fs::remove_file(&tmp);
        return Err(e);
    }
    fs::rename(&tmp, file).map_err(|e| {
        let _ = fs::remove_file(&tmp);
        e
    })
}

/// Writes `file` only if it is still in the `baseline` state (or already
/// holds exactly `bytes`). The check and the replace are serialised with a
/// short-lived lock file beside the target, so simultaneous ScrollPocket2
/// saves cannot both pass the check; a writer that does not take the lock
/// is still caught when it finished before the check.
pub fn write_guarded(file: &Path, bytes: &[u8], baseline: &Baseline) -> io::Result<()> {
    if matches!(baseline, Baseline::Unknown) {
        return Err(io::Error::other(
            "the file could not be read, so it will not be overwritten",
        ));
    }
    let _lock = FileLock::acquire(file)?;
    let current = match fs::read(file) {
        Ok(current) => Baseline::Present(current),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Baseline::Missing,
        Err(e) => return Err(e),
    };
    if current == Baseline::Present(bytes.to_vec()) {
        return Ok(());
    }
    if &current != baseline {
        return Err(io::Error::new(
            io::ErrorKind::AlreadyExists,
            "the file changed on disk; reopen it before saving",
        ));
    }
    write_atomically(file, bytes)
}

/// A lock file beside the target. The token check on drop keeps a process
/// from deleting a lock that was reclaimed as stale and taken by another.
struct FileLock {
    path: PathBuf,
    token: String,
}

impl FileLock {
    fn acquire(target: &Path) -> io::Result<FileLock> {
        Self::acquire_within(target, Duration::from_secs(2))
    }

    fn acquire_within(target: &Path, wait: Duration) -> io::Result<FileLock> {
        let dir = parent_dir(target);
        fs::create_dir_all(dir)?;
        let name = target.file_name().unwrap_or_default().to_string_lossy();
        let path = dir.join(format!(".{name}.scrollpocket2.lock"));
        let token = unique_suffix();
        let deadline = Instant::now() + wait;
        loop {
            match fs::OpenOptions::new().write(true).create_new(true).open(&path) {
                Ok(mut handle) => {
                    if let Err(e) = handle.write_all(token.as_bytes()) {
                        drop(handle);
                        let _ = fs::remove_file(&path);
                        return Err(e);
                    }
                    return Ok(FileLock { path, token });
                }
                Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {
                    let stale = fs::metadata(&path)
                        .and_then(|meta| meta.modified())
                        .is_ok_and(|at| {
                            SystemTime::now()
                                .duration_since(at)
                                .is_ok_and(|age| age >= Duration::from_secs(30))
                        });
                    if stale {
                        let _ = fs::remove_file(&path);
                        continue;
                    }
                    if Instant::now() >= deadline {
                        return Err(io::Error::new(
                            io::ErrorKind::WouldBlock,
                            "the file is being saved by someone else",
                        ));
                    }
                    std::thread::sleep(Duration::from_millis(25));
                }
                Err(e) => return Err(e),
            }
        }
    }
}

impl Drop for FileLock {
    fn drop(&mut self) {
        if fs::read_to_string(&self.path).is_ok_and(|text| text == self.token) {
            let _ = fs::remove_file(&self.path);
        }
    }
}

/// What `write` wrote, sealed or not.
pub fn read(file: &Path) -> io::Result<Vec<u8>> {
    let bytes = std::fs::read(file)?;
    match bytes.strip_prefix(SEALED) {
        Some(s) => protect(s, false).ok_or_else(|| io::Error::other("another account's")),
        None => Ok(bytes),
    }
}

fn sealed(bytes: &[u8]) -> Option<Vec<u8>> {
    Some([SEALED, &protect(bytes, true)?].concat())
}

/// Like `load`, and also whether this session must not write the file back.
///
/// A missing file is `(default, false)`. Any other read error, including a
/// failed unseal, is `(default, true)` and nothing is copied aside. A file
/// that cannot be parsed is renamed to `.bad`: that succeeds as
/// `(default, false)`, and a failed rename is `(default, true)`.
pub fn load_checked<T: DeserializeOwned + Default>(file: &Path) -> (T, bool) {
    let bytes = match read(file) {
        Ok(bytes) => bytes,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return (T::default(), false),
        Err(e) => {
            log::debug(&format!("reading {} failed: {e}", file.display()));
            return (T::default(), true);
        }
    };
    match serde_json::from_slice::<T>(&bytes) {
        Ok(value) => (value, false),
        Err(e) => {
            log::debug(&format!("{} is damaged: {e}", file.display()));
            let bad = file.with_extension("bad");
            match std::fs::rename(file, &bad) {
                Ok(()) => (T::default(), false),
                Err(rename) => {
                    log::debug(&format!(
                        "putting {} aside as {} failed: {rename}",
                        file.display(),
                        bad.display()
                    ));
                    (T::default(), true)
                }
            }
        }
    }
}

/// What is in `file`; the default when there is none. One that can't be
/// understood is put aside as ".bad", not written over.
pub fn load<T: DeserializeOwned + Default>(file: &Path) -> T {
    let bytes = match read(file) {
        Ok(b) => b,
        Err(e) => {
            if e.kind() != io::ErrorKind::NotFound {
                log::debug(&format!("reading {} failed: {e}", file.display()));
                let _ = std::fs::copy(file, file.with_extension("bad"));
            }
            return T::default();
        }
    };
    serde_json::from_slice(&bytes).unwrap_or_else(|e| {
        log::debug(&format!("{} is damaged: {e}", file.display()));
        let _ = std::fs::rename(file, file.with_extension("bad"));
        T::default()
    })
}

pub fn save<T: Serialize>(file: &Path, v: &T) -> io::Result<()> {
    write(file, serde_json::to_vec(v)?)
}

#[cfg(test)]
pub fn test_file(name: &str) -> std::path::PathBuf {
    std::env::temp_dir().join(format!("scrollpocket2-{name}-{}.json", std::process::id()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_sealed_file_reads_as_it_was() {
        let file = test_file("sealed");
        std::fs::write(&file, sealed(br#"["secret"]"#).unwrap()).unwrap();
        assert!(!String::from_utf8_lossy(&std::fs::read(&file).unwrap()).contains("secret"));
        assert_eq!(load::<Vec<String>>(&file), ["secret"]);
        std::fs::remove_file(&file).unwrap();
    }

    #[test]
    fn what_is_saved_comes_back_and_a_damaged_file_is_kept() {
        let file = test_file("kept");
        assert_eq!(load::<Vec<String>>(&file), Vec::<String>::new());
        save(&file, &["চা", "b"]).unwrap();
        assert_eq!(load::<Vec<String>>(&file), ["চা", "b"]);
        std::fs::write(&file, "[\"cut o").unwrap();
        assert_eq!(load::<Vec<String>>(&file), Vec::<String>::new());
        let bad = file.with_extension("bad");
        assert_eq!(std::fs::read_to_string(&bad).unwrap(), "[\"cut o");
        std::fs::remove_file(&bad).unwrap();
    }
    #[test]
    fn guarded_write_refuses_a_file_changed_since_load() {
        let dir = std::env::temp_dir().join(format!(
            "scrollpocket2-kept-guarded-{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("Todo.yaml");
        std::fs::write(&file, "old\n").unwrap();
        let baseline = Baseline::of(&file);
        std::fs::write(&file, "external\n").unwrap();
        assert!(write_guarded(&file, b"stale\n", &baseline).is_err());
        assert_eq!(std::fs::read_to_string(&file).unwrap(), "external\n");
        // Saving exactly what is already there is fine, and a fresh
        // baseline lets the next save through.
        write_guarded(&file, b"external\n", &baseline).unwrap();
        let baseline = Baseline::of(&file);
        write_guarded(&file, b"new\n", &baseline).unwrap();
        assert_eq!(std::fs::read_to_string(&file).unwrap(), "new\n");
        // No temporary or lock files are left behind.
        let leftovers: Vec<_> = std::fs::read_dir(&dir)
            .unwrap()
            .flatten()
            .map(|entry| entry.file_name().to_string_lossy().into_owned())
            .filter(|name| name != "Todo.yaml")
            .collect();
        assert!(leftovers.is_empty(), "{leftovers:?}");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_held_lock_blocks_a_guarded_write() {
        let dir = std::env::temp_dir().join(format!(
            "scrollpocket2-kept-lock-{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("Calendar.yaml");
        std::fs::write(&file, "old\n").unwrap();
        let baseline = Baseline::of(&file);
        let lock = FileLock::acquire(&file).unwrap();
        // A second writer cannot take the same lock.
        assert!(FileLock::acquire_within(&file, Duration::from_millis(50)).is_err());
        assert!(dir.join(".Calendar.yaml.scrollpocket2.lock").is_file());
        drop(lock);
        assert!(!dir.join(".Calendar.yaml.scrollpocket2.lock").exists());
        write_guarded(&file, b"new\n", &baseline).unwrap();
        assert_eq!(std::fs::read_to_string(&file).unwrap(), "new\n");
        let _ = std::fs::remove_dir_all(&dir);
    }

}
