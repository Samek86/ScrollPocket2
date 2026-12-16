//! データルート配下の小さなファイルを、全体として書くか一切書かないかする。

use std::io;
use std::path::Path;

use serde::Serialize;
use serde::de::DeserializeOwned;

use crate::clipboard::secret::protect;
use crate::log;

/// In front of a file that only this Windows account can read.
const SEALED: &[u8] = b"sealed:";

/// Writes `file` whole or not at all.
pub fn write(file: &Path, bytes: Vec<u8>) -> io::Result<()> {
    let mut new = file.as_os_str().to_owned();
    new.push(".tmp");
    std::fs::write(&new, bytes)?;
    std::fs::rename(&new, file)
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
}
