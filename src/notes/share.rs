//! The first generation's shared Work folder protocol.
//!
//! A shared memo is locked while it is open: a small file below
//! `.scrollpocket/locks`, named from its relative path, with a heartbeat
//! every so often. A lock older than ten minutes is stale. When a memo
//! changed on disk while it was being edited, the editor's text is kept in a
//! `.conflict-<machine>-<time>.md` file next to it. The names and the lock
//! name hash match the C# version, so both can share one folder.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use chrono::{DateTime, Local};

use super::vault::{self, normalize_name};

pub const SYSTEM_DIR: &str = ".scrollpocket";
pub const LOCKS_DIR: &str = "locks";
pub const SHARED_TRASH_DIR: &str = "trash";
pub const STALE_MINUTES: u64 = 10;
const SAVE_TRIES: usize = 5;
const SAVE_RETRY_MS: u64 = 80;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FileStamp {
    pub modified: SystemTime,
    pub len: u64,
}

pub fn file_stamp(path: &Path) -> Option<FileStamp> {
    let meta = fs::metadata(path).ok()?;
    Some(FileStamp {
        modified: meta.modified().unwrap_or(UNIX_EPOCH),
        len: meta.len(),
    })
}

pub fn system_dir(root: &Path) -> PathBuf {
    root.join(SYSTEM_DIR)
}

pub fn locks_dir(root: &Path) -> PathBuf {
    system_dir(root).join(LOCKS_DIR)
}

pub fn shared_trash_dir(root: &Path) -> PathBuf {
    system_dir(root).join(SHARED_TRASH_DIR)
}

/// The folders the first generation expects in a shared Work folder.
pub fn ensure_shared_dirs(root: &Path) -> io::Result<()> {
    if !root.is_dir() {
        return Err(io::Error::new(
            io::ErrorKind::NotFound,
            "shared memo folder is not connected",
        ));
    }
    fs::create_dir_all(locks_dir(root))?;
    fs::create_dir_all(shared_trash_dir(root))?;
    Ok(())
}

/// `CreateSafeLockName`: invalid characters and separators become `_`, the
/// name is at most 80 UTF-16 units, then the .NET string hash of the
/// upper-case relative path is appended.
pub fn lock_file_name(relative_path: &str) -> String {
    let mut value: String = relative_path
        .chars()
        .map(|c| if is_invalid_file_char(c) { '_' } else { c })
        .collect();
    value = value.replace(['/', '\\'], "_");
    let value = truncate_utf16(&value, 80);
    let hash = dotnet_hash(&relative_path.to_uppercase());
    format!("{value}_{hash:X}")
}

pub fn lock_path(root: &Path, relative_path: &str) -> PathBuf {
    locks_dir(root).join(format!("{}.lock", lock_file_name(relative_path)))
}

fn is_invalid_file_char(c: char) -> bool {
    c.is_control() || matches!(c, '<' | '>' | ':' | '"' | '/' | '\\' | '|' | '?' | '*')
}

fn truncate_utf16(text: &str, units: usize) -> String {
    let taken: Vec<u16> = text.encode_utf16().take(units).collect();
    String::from_utf16_lossy(&taken)
}

/// The deterministic `string.GetHashCode()` of .NET Framework. It is not the
/// randomized hash of .NET Core. Two 32-bit accumulators walk the UTF-16 code
/// units two at a time; the final pair may include the terminating zero.
pub fn dotnet_hash(text: &str) -> u32 {
    let units: Vec<u16> = text.encode_utf16().collect();
    let mut hash1: u32 = 5381;
    let mut hash2: u32 = 5381;
    let mut at = 0usize;
    let mut len = units.len();
    let pair = |at: usize| -> u32 {
        let lo = units.get(at).copied().unwrap_or(0) as u32;
        let hi = units.get(at + 1).copied().unwrap_or(0) as u32;
        lo | (hi << 16)
    };
    // C# shifts a signed int, so the high bits are sign-filled.
    let mix = |hash: u32| {
        (hash << 5)
            .wrapping_add(hash)
            .wrapping_add(((hash as i32) >> 27) as u32)
    };
    while len > 2 {
        hash1 = mix(hash1) ^ pair(at);
        hash2 = mix(hash2) ^ pair(at + 2);
        at += 4;
        len = len.saturating_sub(4);
    }
    if len > 0 {
        hash1 = mix(hash1) ^ pair(at);
    }
    hash1.wrapping_add(hash2.wrapping_mul(1_566_083_941))
}

pub fn lock_content(relative_path: &str) -> String {
    lock_content_for(relative_path, &machine_name(), std::process::id())
}

fn lock_content_for(relative_path: &str, machine: &str, process_id: u32) -> String {
    lock_content_named(relative_path, machine, process_id, "")
}

fn lock_content_named(
    relative_path: &str,
    machine: &str,
    process_id: u32,
    display_name: &str,
) -> String {
    let user = std::env::var("USERNAME")
        .or_else(|_| std::env::var("USER"))
        .unwrap_or_else(|_| machine.to_string());
    let display = if display_name.trim().is_empty() {
        user.as_str()
    } else {
        display_name.trim()
    };
    format!(
        "RelativePath: {relative_path}\n\
         DisplayName: {display}\n\
         AccountName: {user}\n\
         Sid: \n\
         MachineName: {machine}\n\
         ProcessId: {process_id}\n\
         HeartbeatUtc: {}\n",
        chrono::Utc::now().to_rfc3339()
    )
}

/// The machine and process that own a lock file, from its text.
fn lock_owner(lock_text: &str) -> Option<(String, u32)> {
    let mut machine = None;
    let mut process_id = None;
    for line in lock_text.lines() {
        if let Some(value) = line.strip_prefix("MachineName:") {
            machine = Some(value.trim().to_string());
        } else if let Some(value) = line.strip_prefix("ProcessId:") {
            process_id = value.trim().parse::<u32>().ok();
        }
    }
    match (machine, process_id) {
        (Some(machine), Some(process_id)) if !machine.is_empty() => Some((machine, process_id)),
        _ => None,
    }
}

pub fn machine_name() -> String {
    std::env::var("COMPUTERNAME")
        .or_else(|_| std::env::var("HOSTNAME"))
        .ok()
        .filter(|name| !name.trim().is_empty())
        .unwrap_or_else(|| "PC".to_string())
}

/// The name a person sees in the lock file, or the first line.
pub fn owner_name(lock_text: &str) -> String {
    for line in lock_text.lines() {
        if let Some(name) = line.strip_prefix("DisplayName:") {
            let name = name.trim();
            if !name.is_empty() {
                return name.to_string();
            }
        }
    }
    lock_text
        .lines()
        .next()
        .unwrap_or("")
        .trim()
        .to_string()
}

/// Moves a memo or group into the shared Work folder's trash.
pub fn move_to_trash(root: &Path, relative: &str) -> io::Result<PathBuf> {
    ensure_shared_dirs(root)?;
    vault::move_to_trash_into(root, relative, &shared_trash_dir(root), Local::now())
}

#[derive(Debug)]
pub struct MemoLock {
    path: PathBuf,
    relative_path: String,
    /// The owner written into the lock file when it was taken. A heartbeat
    /// or a release may only touch the file while it still names this
    /// machine and process: after a sleep longer than the stale limit
    /// another editor may have taken the lock over, and writing or deleting
    /// it then would steal it back.
    machine: String,
    process_id: u32,
    display_name: String,
}

impl MemoLock {
    pub fn path(&self) -> &Path {
        &self.path
    }

    /// Takes the lock, or returns the text of the lock that is in the way.
    pub fn acquire(root: &Path, relative_path: &str) -> Result<MemoLock, String> {
        Self::acquire_named(root, relative_path, "")
    }

    /// Like `acquire`, with the team display name other editors see.
    pub fn acquire_named(
        root: &Path,
        relative_path: &str,
        display_name: &str,
    ) -> Result<MemoLock, String> {
        let dir = locks_dir(root);
        fs::create_dir_all(&dir).map_err(|e| format!("lock folder: {e}"))?;
        let path = lock_path(root, relative_path);
        let machine = machine_name();
        let process_id = std::process::id();
        let content = lock_content_named(relative_path, &machine, process_id, display_name);
        let taken = |path: PathBuf| MemoLock {
            path,
            relative_path: relative_path.to_string(),
            machine: machine.clone(),
            process_id,
            display_name: display_name.to_string(),
        };
        if create_lock(&path, &content).is_ok() {
            return Ok(taken(path));
        }
        if is_stale_at(&path, SystemTime::now()) {
            let _ = fs::remove_file(&path);
            if create_lock(&path, &content).is_ok() {
                return Ok(taken(path));
            }
        }
        Err(fs::read_to_string(&path).unwrap_or_default())
    }

    /// True while the lock file on disk still names this machine and
    /// process as its owner. A missing or unreadable file is not ours.
    pub fn is_ours(&self) -> bool {
        if self.path.as_os_str().is_empty() {
            return false;
        }
        let Ok(text) = fs::read_to_string(&self.path) else {
            return false;
        };
        lock_owner(&text).is_some_and(|(machine, process_id)| {
            process_id == self.process_id && machine.eq_ignore_ascii_case(&self.machine)
        })
    }

    /// Heartbeat: rewrites the lock file only while it is still ours.
    /// Returns false when somebody else owns it now (or it is gone), so the
    /// caller can stop treating the memo as locked by this editor.
    pub fn refresh(&mut self) -> bool {
        if !self.is_ours() {
            return false;
        }
        let content = lock_content_named(
            &self.relative_path,
            &self.machine,
            self.process_id,
            &self.display_name,
        );
        match fs::write(&self.path, content) {
            Ok(()) => true,
            Err(e) => {
                crate::log::debug(&format!("memo lock heartbeat failed: {e}"));
                false
            }
        }
    }

    /// Removes the lock file only while it is still ours; a lock taken over
    /// by another editor is left alone.
    pub fn release(self) {
        if self.is_ours() {
            let _ = fs::remove_file(&self.path);
        }
    }
}

fn create_lock(path: &Path, content: &str) -> io::Result<()> {
    use std::io::Write;
    let mut file = fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(path)?;
    file.write_all(content.as_bytes())
}

fn is_stale_at(path: &Path, now: SystemTime) -> bool {
    let Ok(meta) = fs::metadata(path) else {
        return false;
    };
    let Ok(modified) = meta.modified() else {
        return false;
    };
    now.duration_since(modified)
        .is_ok_and(|age| age.as_secs() >= STALE_MINUTES * 60)
}

/// `note.md` becomes `note.conflict-PC-20261212-131415.md`, with `-2`, `-3`
/// before the extension when that name is taken.
pub fn conflict_file_name(file_name: &str, machine: &str, now: DateTime<Local>, index: usize) -> String {
    let stem = Path::new(file_name)
        .file_stem()
        .map(|s| s.to_string_lossy().to_string())
        .unwrap_or_else(|| file_name.to_string());
    let mut base = normalize_name(&stem);
    if base.is_empty() {
        base = "memo".to_string();
    }
    let stamp = now.format("%Y%m%d-%H%M%S");
    if index <= 1 {
        format!("{base}.conflict-{machine}-{stamp}.md")
    } else {
        format!("{base}.conflict-{machine}-{stamp}-{index}.md")
    }
}

pub fn unique_conflict_path(
    parent: &Path,
    file_name: &str,
    machine: &str,
    now: DateTime<Local>,
) -> PathBuf {
    let mut index = 1usize;
    loop {
        let candidate = parent.join(conflict_file_name(file_name, machine, now, index));
        if !candidate.exists() {
            return candidate;
        }
        index += 1;
    }
}

pub fn write_conflict(
    parent: &Path,
    file_name: &str,
    machine: &str,
    now: DateTime<Local>,
    text: &str,
) -> io::Result<PathBuf> {
    let path = unique_conflict_path(parent, file_name, machine, now);
    vault::write_atomic(&path, text.as_bytes())?;
    Ok(path)
}

#[derive(Debug)]
pub enum SharedSave {
    Saved,
    Conflict(PathBuf),
    Missing,
}

/// Saves a memo of a shared Work folder. `loaded` is the state the editor was
/// loaded from; a different file on disk means somebody else saved.
pub fn save_shared(
    root: &Path,
    relative_path: &str,
    text: &str,
    loaded: Option<&FileStamp>,
    machine: &str,
    now: DateTime<Local>,
) -> io::Result<SharedSave> {
    let path = vault::resolve_path(root, relative_path)?;
    if !path.is_file() {
        return Ok(SharedSave::Missing);
    }
    let existing = fs::read(&path)?;
    if std::str::from_utf8(&existing).is_err() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "refusing to overwrite a memo that is not valid UTF-8",
        ));
    }
    if let Some(loaded) = loaded {
        let changed = file_stamp(&path).is_some_and(|now| now != *loaded);
        if changed {
            let disk = vault::read_memo(root, relative_path)?;
            if disk == text {
                return Ok(SharedSave::Saved);
            }
            let parent = path.parent().unwrap_or(root);
            let name = path
                .file_name()
                .map(|n| n.to_string_lossy().to_string())
                .unwrap_or_else(|| "memo.md".to_string());
            let conflict = write_conflict(parent, &name, machine, now, text)?;
            return Ok(SharedSave::Conflict(conflict));
        }
    }
    let mut last = None;
    for attempt in 0..SAVE_TRIES {
        match vault::write_atomic(&path, text.as_bytes()) {
            Ok(()) => return Ok(SharedSave::Saved),
            Err(e) => {
                last = Some(e);
                if attempt + 1 < SAVE_TRIES {
                    std::thread::sleep(std::time::Duration::from_millis(SAVE_RETRY_MS));
                }
            }
        }
    }
    Err(last.unwrap_or_else(|| io::Error::other("saving the memo failed")))
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::TimeZone;
    

    fn temp_dir(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "scrollpocket2-share-{name}-{}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn lock_names_match_the_first_generation_shape() {
        let name = lock_file_name("Work/Note.md");
        assert!(name.starts_with("Work_Note.md_"), "{name}");
        assert!(!name.contains('/') && !name.contains('\\'));
        assert_eq!(lock_file_name("Work/Note.md"), name, "stable");
        assert_ne!(lock_file_name("Work/Other.md"), name);
        assert_eq!(dotnet_hash(""), 371857150);
        assert_eq!(dotnet_hash("ABC"), 0x8F265BA2);
        assert_eq!(dotnet_hash("A"), 0x162CB7DD);
        assert_eq!(lock_file_name(""), "_162A16FE");
    }

    #[test]
    fn a_lock_is_exclusive_and_can_be_released() {
        let root = temp_dir("lock");
        let first = MemoLock::acquire(&root, "A/note.md").unwrap();
        assert!(first.path().is_file());
        let blocked = MemoLock::acquire(&root, "A/note.md").unwrap_err();
        assert!(blocked.contains("RelativePath: A/note.md"), "{blocked}");
        let owner = owner_name(&blocked);
        assert!(!owner.is_empty(), "{blocked}");
        assert!(blocked.contains(&format!("DisplayName: {owner}")), "{blocked}");
        let other = MemoLock::acquire(&root, "A/other.md").unwrap();
        assert!(other.path().is_file());
        other.release();
        assert!(!lock_path(&root, "A/other.md").exists());
        first.release();
        assert!(!lock_path(&root, "A/note.md").exists());
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn a_taken_over_lock_is_not_refreshed_or_released() {
        let root = temp_dir("takeover");
        let mut lock = MemoLock::acquire(&root, "note.md").unwrap();
        assert!(lock.is_ours());
        assert!(lock.refresh(), "our own heartbeat goes through");

        // Another editor took the stale lock over while this one slept.
        let theirs = lock_content_for("note.md", "OTHER-PC", 4242);
        fs::write(lock.path(), &theirs).unwrap();
        assert!(!lock.is_ours());
        assert!(!lock.refresh(), "heartbeat must not steal it back");
        assert_eq!(fs::read_to_string(lock.path()).unwrap(), theirs);
        // Re-acquiring (what ensure_lock does before a save) must also
        // leave the other editor's fresh lock alone.
        assert!(MemoLock::acquire(&root, "note.md").is_err());
        assert_eq!(fs::read_to_string(lock.path()).unwrap(), theirs);
        let path = lock.path().to_path_buf();
        lock.release();
        assert_eq!(
            fs::read_to_string(&path).unwrap(),
            theirs,
            "release must not delete another editor's lock"
        );

        // Same machine, another process is also another owner.
        let mut lock = MemoLock::acquire(&root, "other.md").unwrap();
        let sibling = lock_content_for("other.md", &machine_name(), std::process::id() + 1);
        fs::write(lock.path(), &sibling).unwrap();
        assert!(!lock.is_ours());
        assert!(!lock.refresh());
        assert_eq!(fs::read_to_string(lock.path()).unwrap(), sibling);
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn a_missing_lock_file_is_not_ours() {
        let root = temp_dir("gone");
        let mut lock = MemoLock::acquire(&root, "note.md").unwrap();
        fs::remove_file(lock.path()).unwrap();
        assert!(!lock.is_ours());
        assert!(!lock.refresh(), "heartbeat does not recreate a lost lock");
        assert!(!lock.path().exists());
        lock.release();
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn stale_locks_are_replaced_after_ten_minutes() {
        let root = temp_dir("stale");
        let path = lock_path(&root, "note.md");
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(&path, "old").unwrap();
        let modified = fs::metadata(&path).unwrap().modified().unwrap();
        assert!(!is_stale_at(&path, modified + std::time::Duration::from_secs(9 * 60)));
        assert!(is_stale_at(&path, modified + std::time::Duration::from_secs(10 * 60)));
        let _ = fs::remove_file(&path);
        let lock = MemoLock::acquire(&root, "note.md").unwrap();
        assert!(lock.path().is_file());
        lock.release();
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn conflict_names_are_unique_and_keep_the_memo_name() {
        let dir = temp_dir("conflict");
        let at = Local.with_ymd_and_hms(2026, 12, 12, 13, 14, 15).unwrap();
        assert_eq!(
            conflict_file_name("Trip plan.md", "DESKTOP-1", at, 1),
            "Trip plan.conflict-DESKTOP-1-20261212-131415.md"
        );
        let first = write_conflict(&dir, "Trip plan.md", "DESKTOP-1", at, "mine").unwrap();
        let second = write_conflict(&dir, "Trip plan.md", "DESKTOP-1", at, "yours").unwrap();
        assert_eq!(first.file_name().unwrap().to_string_lossy(), "Trip plan.conflict-DESKTOP-1-20261212-131415.md");
        assert_eq!(second.file_name().unwrap().to_string_lossy(), "Trip plan.conflict-DESKTOP-1-20261212-131415-2.md");
        assert_eq!(fs::read_to_string(second).unwrap(), "yours");
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_save_over_an_external_change_keeps_both_versions() {
        let root = temp_dir("save");
        vault::ensure_vault(&root).unwrap();
        let rel = vault::create_memo(&root, "", "Note").unwrap();
        vault::write_memo(&root, &rel, "theirs").unwrap();
        let loaded = FileStamp {
            modified: SystemTime::UNIX_EPOCH,
            len: 1,
        };
        let at = Local.with_ymd_and_hms(2026, 12, 12, 13, 14, 15).unwrap();
        let outcome = save_shared(&root, &rel, "mine", Some(&loaded), "PC", at).unwrap();
        let SharedSave::Conflict(conflict) = outcome else {
            panic!("expected a conflict, got {outcome:?}");
        };
        assert_eq!(fs::read_to_string(&conflict).unwrap(), "mine");
        assert_eq!(vault::read_memo(&root, &rel).unwrap(), "theirs");
        assert_eq!(
            conflict.file_name().unwrap().to_string_lossy(),
            "Note.conflict-PC-20261212-131415.md"
        );
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn a_missing_shared_memo_is_not_recreated() {
        let root = temp_dir("missing");
        vault::ensure_vault(&root).unwrap();
        let at = Local.with_ymd_and_hms(2026, 12, 12, 13, 14, 15).unwrap();
        assert!(matches!(
            save_shared(&root, "gone.md", "text", None, "PC", at).unwrap(),
            SharedSave::Missing
        ));
        assert!(!root.join("gone.md").exists());
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn a_non_utf8_shared_memo_is_not_written_or_copied_aside() {
        let root = temp_dir("lossy");
        vault::ensure_vault(&root).unwrap();
        let rel = "legacy.md";
        let original = [0x82u8, 0xA0, 0x82, 0xA2];
        fs::write(root.join(rel), original).unwrap();
        let at = Local.with_ymd_and_hms(2026, 12, 12, 13, 14, 15).unwrap();
        let loaded = FileStamp {
            modified: SystemTime::UNIX_EPOCH,
            len: 1,
        };
        let err = save_shared(&root, rel, "mine", Some(&loaded), "PC", at).unwrap_err();
        assert!(err.to_string().contains("not valid UTF-8"), "{err}");
        assert_eq!(fs::read(root.join(rel)).unwrap(), original);
        assert!(save_shared(&root, rel, "mine", None, "PC", at).is_err());
        assert_eq!(fs::read(root.join(rel)).unwrap(), original);
        let leaked = fs::read_dir(&root).unwrap().flatten().any(|entry| {
            entry.file_name().to_string_lossy().contains("conflict")
        });
        assert!(!leaked);
        let _ = fs::remove_dir_all(&root);
    }
}