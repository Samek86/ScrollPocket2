//! Team multi-user synchronisation, following the first generation's
//! protocol: a `Revision`/`UpdatedAt`/`UpdatedBy` stamp in each shared
//! YAML, edit locks under `<root>\Locks`, and a status line that says
//! when somebody else changed the shared copy.
//!
//! The first generation watched the shared files with a
//! FileSystemWatcher and reloaded after a one-second debounce, unless
//! the pack was being edited, in which case it only marked "external
//! update". Here the open panel polls file stamps on a worker thread
//! instead (see `POLL`), so a slow SMB share never blocks the UI and a
//! closed panel costs nothing; reopening reloads as before.

use std::fs;
use std::io::{self, Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use serde_yaml::{Mapping, Value};

use crate::kept;

/// How often an open team panel checks the shared files on a worker.
/// The memo tab's shared poll is 45 s; Todo/Calendar/Favourites are
/// small files, so ten seconds of stamp checks is cheap and close
/// enough to the first generation's watcher for a file-server share.
pub const POLL: Duration = Duration::from_secs(10);

/// A poll worker stuck on a hung share is abandoned after this long
/// (its answer is dropped by generation) and a fresh poll may start,
/// like the first generation's network-path timeout and cooldown.
/// Blocking SMB I/O cannot be cancelled, only left behind.
pub const POLL_TIMEOUT: Duration = Duration::from_secs(30);

/// An edit lock whose heartbeat is older than this may be reclaimed,
/// matching the memo lock. Locks held by a live first-generation
/// client cannot be deleted anyway (it holds the file open without
/// delete sharing), so reclaiming only ever removes a dead lock.
pub const LOCK_STALE: Duration = Duration::from_secs(10 * 60);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Pack {
    Todo,
    Calendar,
    Favorite,
}

impl Pack {
    /// The first generation's lock target kind.
    pub fn lock_kind(self) -> &'static str {
        match self {
            Pack::Todo => "Todo",
            Pack::Calendar => "Calendar",
            Pack::Favorite => "Favorite",
        }
    }

    /// The first generation's conflict-draft pack key.
    pub fn draft_key(self) -> &'static str {
        self.lock_kind()
    }
}

/// The stamp the first generation keeps at the root of every shared
/// pack YAML (`TeamTodoData` and friends).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct RevisionStamp {
    pub revision: i64,
    pub updated_at: String,
    pub updated_by: String,
}

fn key(name: &str) -> Value {
    Value::String(name.to_string())
}

pub fn stamp_of(root: &Mapping) -> RevisionStamp {
    RevisionStamp {
        revision: root.get(key("Revision")).and_then(Value::as_i64).unwrap_or(0),
        updated_at: root
            .get(key("UpdatedAt"))
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_string(),
        updated_by: root
            .get(key("UpdatedBy"))
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_string(),
    }
}

/// Writes the stamp into a YAML root, preserving every other field,
/// including ones this version does not know. `Version` is only set
/// when missing, so a newer file is never downgraded.
pub fn apply_stamp(root: &mut Mapping, revision: i64, updated_by: &str, updated_at: &str) {
    if root.get(key("Version")).and_then(Value::as_i64).is_none() {
        root.insert(key("Version"), Value::Number(1.into()));
    }
    root.insert(key("Revision"), Value::Number(revision.into()));
    root.insert(key("UpdatedAt"), Value::String(updated_at.to_string()));
    root.insert(key("UpdatedBy"), Value::String(updated_by.to_string()));
}

/// The first generation's conflict rule: a newer shared revision than
/// the one that was loaded means somebody else saved in between.
pub fn has_conflict(loaded_revision: i64, latest_revision: i64) -> bool {
    latest_revision > loaded_revision
}

pub fn next_revision(loaded_revision: i64, latest_revision: i64) -> i64 {
    loaded_revision.max(latest_revision) + 1
}

/// `Rev 3 / name / 2026-12-16 18:50`, the first generation's status
/// text. Empty until the file has been saved as team data once.
pub fn status_text(stamp: &RevisionStamp) -> String {
    if stamp.revision <= 0 {
        return String::new();
    }
    let user = if stamp.updated_by.trim().is_empty() {
        "?"
    } else {
        stamp.updated_by.trim()
    };
    let at = stamp
        .updated_at
        .get(..16)
        .unwrap_or(&stamp.updated_at)
        .replace('T', " ");
    if at.is_empty() {
        format!("Rev {} / {user}", stamp.revision)
    } else {
        format!("Rev {} / {user} / {at}", stamp.revision)
    }
}

fn parse_root(text: &str) -> Option<Mapping> {
    let text = text.strip_prefix('\u{feff}').unwrap_or(text);
    match serde_yaml::from_str::<Value>(text).ok()? {
        Value::Mapping(map) => Some(map),
        Value::Null => Some(Mapping::new()),
        _ => None,
    }
}

/// The YAML with the stamp fields removed, canonically re-serialised,
/// so two copies can be compared for a content change that is not
/// just a new stamp. Unknown fields survive the round trip.
pub fn unstamped_yaml(text: &str) -> Option<String> {
    let mut root = parse_root(text)?;
    for name in ["Revision", "UpdatedAt", "UpdatedBy"] {
        root.shift_remove(key(name));
    }
    serde_yaml::to_string(&Value::Mapping(root)).ok()
}

/// The YAML with a fresh stamp, preserving unknown fields.
pub fn stamped_yaml(
    text: &str,
    revision: i64,
    updated_by: &str,
    updated_at: &str,
) -> Option<String> {
    let mut root = parse_root(text)?;
    apply_stamp(&mut root, revision, updated_by, updated_at);
    serde_yaml::to_string(&Value::Mapping(root)).ok()
}

/// Whether `text` is already what `baseline` holds, ignoring the
/// stamp: saving it would only churn the revision.
pub fn is_clean(text: &str, baseline: &kept::Baseline) -> bool {
    match baseline {
        kept::Baseline::Present(bytes) => {
            let before = String::from_utf8_lossy(bytes);
            unstamped_yaml(text).is_some()
                && unstamped_yaml(text) == unstamped_yaml(&before)
        }
        kept::Baseline::Missing | kept::Baseline::Unknown => false,
    }
}

/// Writes a shared pack YAML with the next revision stamp, the first
/// generation's save protocol: refuse when the shared copy moved on
/// (a newer revision, or any byte difference from the loaded
/// baseline), refuse when it could not be read, and write nothing
/// when only the stamp would change. Returns the written text, or
/// `None` for a no-op save.
pub fn write_stamped_guarded(
    file: &Path,
    text: &str,
    baseline: &kept::Baseline,
    loaded: &RevisionStamp,
    display_name: &str,
    updated_at: &str,
) -> io::Result<Option<String>> {
    if matches!(baseline, kept::Baseline::Unknown) {
        return Err(io::Error::other(
            "the shared file could not be read, so it will not be overwritten",
        ));
    }
    if is_clean(text, baseline) {
        return Ok(None);
    }
    // The revision check the first generation made under its save
    // lock. The baseline byte check in the guarded write below is
    // stricter and covers the race after this read.
    if let Ok(current) = fs::read_to_string(file) {
        let latest = parse_root(&current).map(|root| stamp_of(&root)).unwrap_or_default();
        let current_baseline = kept::Baseline::Present(current.into_bytes());
        if has_conflict(loaded.revision, latest.revision) && &current_baseline != baseline {
            return Err(io::Error::new(
                io::ErrorKind::AlreadyExists,
                format!(
                    "the shared file was updated by {} (revision {}); reload before saving",
                    if latest.updated_by.is_empty() { "another user" } else { &latest.updated_by },
                    latest.revision
                ),
            ));
        }
    }
    let stamped = stamped_yaml(
        text,
        next_revision(loaded.revision, loaded.revision),
        display_name,
        updated_at,
    )
    .ok_or_else(|| io::Error::other("the shared YAML could not be stamped"))?;
    kept::write_guarded(file, stamped.as_bytes(), baseline)?;
    Ok(Some(stamped))
}

/// Who saves are attributed to: the configured display name, else the
/// Windows account as `DOMAIN\user`, like the first generation.
pub fn display_name(configured: &str) -> String {
    let configured = configured.trim();
    if !configured.is_empty() {
        return configured.to_string();
    }
    let user = std::env::var("USERNAME")
        .or_else(|_| std::env::var("USER"))
        .unwrap_or_default();
    let domain = std::env::var("USERDOMAIN").unwrap_or_default();
    match (domain.trim(), user.trim()) {
        ("", "") => crate::notes::share::machine_name(),
        ("", user) => user.to_string(),
        (domain, "") => domain.to_string(),
        (domain, user) => format!("{domain}\\{user}"),
    }
}

/// Why a team save on a worker failed, for the panel's status line.
#[derive(Clone, Debug)]
pub struct SaveFailure {
    pub kind: io::ErrorKind,
    pub message: String,
    /// Where the local edits were drafted, on a conflict.
    pub draft: Option<PathBuf>,
    /// Who holds the edit lock, when that is why it failed.
    pub lock_owner: Option<LockOwner>,
}

/// "X is editing this" in the UI language, or the unnamed form.
pub fn locked_text(owner: &LockOwner) -> String {
    let name = owner.shown_name();
    if name.is_empty() {
        crate::i18n::text(crate::i18n::key::TEAM_LOCKED).to_string()
    } else {
        crate::i18n::fill(crate::i18n::key::TEAM_LOCKED_BY, &[("name", name)])
    }
}

/// The status line for a refused team save, with the draft path when
/// the local edits were drafted.
pub fn save_failure_text(
    kind: io::ErrorKind,
    draft: Option<&Path>,
    lock_owner: Option<&LockOwner>,
) -> String {
    let mut text = match kind {
        io::ErrorKind::AlreadyExists => {
            crate::i18n::text(crate::i18n::key::TEAM_CONFLICT).to_string()
        }
        io::ErrorKind::WouldBlock => lock_owner
            .map(locked_text)
            .unwrap_or_else(|| crate::i18n::text(crate::i18n::key::TEAM_LOCKED).to_string()),
        _ => crate::i18n::text(crate::i18n::key::TEAM_SAVE_FAILED).to_string(),
    };
    if let Some(draft) = draft {
        text.push_str(" / ");
        text.push_str(&crate::i18n::fill(
            crate::i18n::key::TEAM_DRAFT_SAVED,
            &[("path", &draft.display().to_string())],
        ));
    }
    text
}

/// The worker half of a team save: refuse while another editor holds
/// the pack's edit lock, save, and draft the local copy on failure
/// like the first generation. `yaml` is the local copy for the draft.
pub fn save_with_lock_check(
    root: &Path,
    pack: Pack,
    lock_id: &str,
    own_lock: Option<&str>,
    yaml: Option<String>,
    save: impl FnOnce() -> io::Result<()>,
) -> Result<(), SaveFailure> {
    let draft = |root: &Path| {
        yaml.as_deref()
            .and_then(|yaml| save_conflict_draft(pack, Some(root), yaml))
    };
    if let Some(owner) = foreign_lock_owner(root, pack.lock_kind(), lock_id, own_lock) {
        return Err(SaveFailure {
            kind: io::ErrorKind::WouldBlock,
            message: format!("{} is editing this", owner.shown_name()),
            draft: draft(root),
            lock_owner: Some(owner),
        });
    }
    save().map_err(|e| SaveFailure {
        kind: e.kind(),
        message: e.to_string(),
        draft: draft(root),
        lock_owner: None,
    })
}

/// Asks before discarding unsaved team edits for a reload, like the
/// first generation's refresh confirmation.
pub fn confirm_reload_discard(hwnd: windows::Win32::Foundation::HWND) -> bool {
    use windows::Win32::UI::WindowsAndMessaging::{
        IDYES, MB_DEFBUTTON2, MB_ICONQUESTION, MB_SETFOREGROUND, MB_YESNO, MessageBoxW,
    };
    use windows::core::{HSTRING, PCWSTR};
    let text = HSTRING::from(crate::i18n::text(crate::i18n::key::TEAM_RELOAD_DISCARD));
    let caption = HSTRING::from("ScrollPocket");
    unsafe {
        MessageBoxW(
            Some(hwnd),
            PCWSTR(text.as_ptr()),
            PCWSTR(caption.as_ptr()),
            MB_YESNO | MB_ICONQUESTION | MB_DEFBUTTON2 | MB_SETFOREGROUND,
        ) == IDYES
    }
}

/// A shared file's state as a poll sees it. `Unreadable` is kept apart
/// from `Missing`: a dropped share must not look like a deletion.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WatchStamp {
    Missing,
    Present { len: u64, modified: Option<SystemTime> },
    Unreadable,
}

pub fn watch_stamp(path: &Path) -> WatchStamp {
    match fs::metadata(path) {
        Ok(meta) => WatchStamp::Present {
            len: meta.len(),
            modified: meta.modified().ok(),
        },
        Err(e) if e.kind() == io::ErrorKind::NotFound => WatchStamp::Missing,
        Err(_) => WatchStamp::Unreadable,
    }
}

/// What an auto-refresh check should do with a changed shared file.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Refresh {
    /// Nothing changed, or the share could not be read.
    Nothing,
    /// Reload the shared copy; nothing local would be lost.
    Reload,
    /// Somebody else changed it while this side is editing or holds
    /// unsaved changes: keep the local copy and say so.
    MarkExternal,
}

pub fn refresh_decision(changed: bool, busy: bool) -> Refresh {
    match (changed, busy) {
        (false, _) => Refresh::Nothing,
        (true, false) => Refresh::Reload,
        (true, true) => Refresh::MarkExternal,
    }
}

/// Who holds an edit lock, from the lock file's text. The field names
/// are the first generation's, so its clients read ours and the other
/// way round.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct LockOwner {
    pub lock_id: String,
    pub display_name: String,
    pub account_name: String,
    pub machine_name: String,
    pub process_id: u32,
    pub heartbeat_utc: String,
}

impl LockOwner {
    pub fn shown_name(&self) -> &str {
        if !self.display_name.trim().is_empty() {
            self.display_name.trim()
        } else if !self.account_name.trim().is_empty() {
            self.account_name.trim()
        } else {
            self.machine_name.trim()
        }
    }
}

pub fn parse_lock_owner(text: &str) -> LockOwner {
    let mut owner = LockOwner::default();
    for line in text.lines() {
        let Some((name, value)) = line.split_once(':') else {
            continue;
        };
        let value = value.trim();
        match name.trim() {
            "LockId" => owner.lock_id = value.to_string(),
            "DisplayName" => owner.display_name = value.to_string(),
            "AccountName" => owner.account_name = value.to_string(),
            "MachineName" => owner.machine_name = value.to_string(),
            "ProcessId" => owner.process_id = value.parse().unwrap_or(0),
            "HeartbeatUtc" => owner.heartbeat_utc = value.to_string(),
            _ => {}
        }
    }
    owner
}

fn safe_lock_part(value: &str) -> String {
    let mut out: String = value
        .chars()
        .map(|c| {
            if c.is_control() || matches!(c, '<' | '>' | ':' | '"' | '/' | '\\' | '|' | '?' | '*') {
                '_'
            } else {
                c
            }
        })
        .collect();
    if out.trim().is_empty() {
        out = "target".to_string();
    }
    out.chars().take(80).collect()
}

/// `<root>\Locks\<kind>_<id>.lock`, the first generation's lock path.
pub fn lock_path(root: &Path, kind: &str, id: &str) -> PathBuf {
    root.join("Locks").join(format!(
        "{}_{}.lock",
        safe_lock_part(kind).to_lowercase(),
        safe_lock_part(id)
    ))
}

fn lock_text(
    lock_id: &str,
    kind: &str,
    id: &str,
    display_name: &str,
    locked_at: &str,
    heartbeat: &str,
) -> String {
    let account = self::display_name("");
    format!(
        "LockId: {lock_id}\n\
         TargetKind: {kind}\n\
         TargetId: {id}\n\
         DisplayName: {display_name}\n\
         AccountName: {account}\n\
         Sid: \n\
         MachineName: {}\n\
         ProcessId: {}\n\
         LockedAt: {locked_at}\n\
         HeartbeatUtc: {heartbeat}\n",
        crate::notes::share::machine_name(),
        std::process::id()
    )
}

fn unique_lock_id() -> String {
    use std::collections::hash_map::RandomState;
    use std::hash::{BuildHasher, Hasher};
    use std::sync::atomic::{AtomicU64, Ordering};
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let nanos = SystemTime::now()
        .duration_since(SystemTime::UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    let mut h = RandomState::new().build_hasher();
    h.write_u128(nanos);
    h.write_u64(NEXT.fetch_add(1, Ordering::Relaxed));
    h.write_u32(std::process::id());
    format!("{:016x}{:016x}", h.finish(), nanos as u64)
}

/// An edit-session lock on a shared pack or favourite tab.
///
/// The file is held open with read-only sharing, exactly like the
/// first generation's `FileStream(..., FileShare.Read)`, so its
/// clients fail to take a lock we hold and read our owner text; a lock
/// they hold exists as a file, so our create-new fails and we read
/// theirs. The heartbeat is refreshed by the owning panel's poll; a
/// lock with an old heartbeat whose file can be deleted is dead and
/// may be reclaimed.
pub struct EditLock {
    path: PathBuf,
    kind: String,
    id: String,
    display_name: String,
    locked_at: String,
    owner: LockOwner,
    file: Option<fs::File>,
}

impl std::fmt::Debug for EditLock {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("EditLock")
            .field("path", &self.path)
            .field("owner", &self.owner)
            .finish()
    }
}

impl EditLock {
    /// Takes the lock, or returns who holds it. An I/O failure that is
    /// not "somebody holds it" (a dropped share, no permission) is an
    /// owner with no name, so callers stay read-only either way.
    pub fn acquire(root: &Path, kind: &str, id: &str, display_name: &str) -> Result<EditLock, LockOwner> {
        let path = lock_path(root, kind, id);
        if let Some(dir) = path.parent() {
            let _ = fs::create_dir_all(dir);
        }
        match Self::create(&path, kind, id, display_name) {
            Ok(lock) => Ok(lock),
            Err(owner) => {
                // A dead lock (old heartbeat, deletable file) may be
                // reclaimed once. A live first-generation lock cannot
                // be deleted while it is held, so this cannot steal it.
                if lock_is_stale(&path) && fs::remove_file(&path).is_ok() {
                    if let Ok(lock) = Self::create(&path, kind, id, display_name) {
                        return Ok(lock);
                    }
                }
                Err(owner)
            }
        }
    }

    fn create(path: &Path, kind: &str, id: &str, display_name: &str) -> Result<EditLock, LockOwner> {
        let lock_id = unique_lock_id();
        let now = chrono::Utc::now().to_rfc3339();
        let text = lock_text(&lock_id, kind, id, display_name, &now, &now);
        let mut options = fs::OpenOptions::new();
        options.write(true).read(true).create_new(true);
        #[cfg(windows)]
        {
            use std::os::windows::fs::OpenOptionsExt;
            // FILE_SHARE_READ: others may read the owner text, nobody
            // may write or delete the file while we hold it.
            options.share_mode(0x0000_0001);
        }
        match options.open(path) {
            Ok(mut file) => {
                if file.write_all(text.as_bytes()).and_then(|()| file.sync_all()).is_err() {
                    drop(file);
                    let _ = fs::remove_file(path);
                    return Err(LockOwner::default());
                }
                Ok(EditLock {
                    path: path.to_path_buf(),
                    kind: kind.to_string(),
                    id: id.to_string(),
                    display_name: display_name.to_string(),
                    locked_at: now,
                    owner: parse_lock_owner(&text),
                    file: Some(file),
                })
            }
            Err(_) => Err(read_lock_owner(path).unwrap_or_default()),
        }
    }

    pub fn owner(&self) -> &LockOwner {
        &self.owner
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    /// True while the lock file on disk still carries our lock id.
    pub fn is_ours(&self) -> bool {
        read_lock_owner(&self.path)
            .is_some_and(|owner| !owner.lock_id.is_empty() && owner.lock_id == self.owner.lock_id)
    }

    /// Heartbeat: rewrites our lock file through the held handle.
    /// False when the lock is no longer ours (taken over after a long
    /// sleep, or deleted), so the caller stops claiming the edit.
    pub fn refresh(&mut self) -> bool {
        if !self.is_ours() {
            return false;
        }
        let Some(file) = self.file.as_mut() else {
            return false;
        };
        let text = lock_text(
            &self.owner.lock_id,
            &self.kind,
            &self.id,
            &self.display_name,
            &self.locked_at,
            &chrono::Utc::now().to_rfc3339(),
        );
        let written = file
            .seek(SeekFrom::Start(0))
            .and_then(|_| file.set_len(0))
            .and_then(|()| file.write_all(text.as_bytes()));
        // No sync_all: the heartbeat only needs the mtime to move,
        // and this runs on the UI thread every poll.
        match written {
            Ok(()) => true,
            Err(e) => {
                crate::log::debug(&format!("team lock heartbeat failed: {e}"));
                false
            }
        }
    }

    /// Releases the lock: the handle closes first (so the file can be
    /// deleted), and the file is removed only while it is still ours.
    pub fn release(mut self) {
        self.file = None;
        if self.is_ours() {
            let _ = fs::remove_file(&self.path);
        }
    }
}

impl Drop for EditLock {
    fn drop(&mut self) {
        // Best effort, like the memo lock: a dropped edit lock must not
        // block the team until it goes stale. The handle has to close
        // before the file can go, and only our own file is removed.
        let ours = self.is_ours();
        self.file = None;
        if ours {
            let _ = fs::remove_file(&self.path);
        }
    }
}

pub fn read_lock_owner(path: &Path) -> Option<LockOwner> {
    let mut text = String::new();
    fs::File::open(path).ok()?.read_to_string(&mut text).ok()?;
    Some(parse_lock_owner(&text))
}

/// The owner of the lock at `root`/`kind`/`id`, when a fresh lock is
/// held by somebody else. `ours` is the lock id this side holds, if
/// any; a stale lock counts as free.
pub fn foreign_lock_owner(
    root: &Path,
    kind: &str,
    id: &str,
    ours: Option<&str>,
) -> Option<LockOwner> {
    let path = lock_path(root, kind, id);
    let owner = read_lock_owner(&path)?;
    if ours.is_some_and(|id| !id.is_empty() && id == owner.lock_id) {
        return None;
    }
    if lock_is_stale(&path) {
        return None;
    }
    Some(owner)
}

fn lock_is_stale(path: &Path) -> bool {
    let Ok(meta) = fs::metadata(path) else {
        return false;
    };
    let Ok(modified) = meta.modified() else {
        return false;
    };
    SystemTime::now()
        .duration_since(modified)
        .is_ok_and(|age| age >= LOCK_STALE)
}

/// Saves a conflict draft the way the first generation did:
/// `Backups\TeamConflicts\<time>_<pack>_<team>.yaml` in the data
/// folder, so the local edits survive a refused save somewhere a
/// person can find them. The caller passes already-sanitised YAML
/// (never a team favourite with secrets).
pub fn save_conflict_draft(pack: Pack, team_root: Option<&Path>, yaml: &str) -> Option<PathBuf> {
    let dir = crate::config::data_dir().join("Backups").join("TeamConflicts");
    save_conflict_draft_in(&dir, pack, team_root, yaml)
}

fn save_conflict_draft_in(
    dir: &Path,
    pack: Pack,
    team_root: Option<&Path>,
    yaml: &str,
) -> Option<PathBuf> {
    let team = team_root
        .and_then(crate::team::team_id)
        .unwrap_or_else(|| "team".to_string());
    let name = format!(
        "{}_{}_{}.yaml",
        chrono::Local::now().format("%Y%m%d_%H%M%S_%3f"),
        pack.draft_key(),
        team
    );
    let path = dir.join(name);
    match kept::write(&path, yaml.as_bytes().to_vec()) {
        Ok(()) => Some(path),
        Err(e) => {
            crate::log::debug(&format!("team conflict draft failed: {e}"));
            None
        }
    }
}

/// `<root>\Packs\Favorite\FavoriteSetting.yaml`, the tab list the
/// first generation reads to find the team's favourite tabs.
pub fn favorite_setting_file(root: &Path) -> PathBuf {
    root.join("Packs").join("Favorite").join("FavoriteSetting.yaml")
}

/// The stamp in `FavoriteSetting.yaml`, for the status line.
pub fn favorite_setting_stamp(root: &Path) -> RevisionStamp {
    fs::read_to_string(favorite_setting_file(root))
        .ok()
        .and_then(|text| parse_root(&text))
        .map(|map| stamp_of(&map))
        .unwrap_or_default()
}

/// Records the team's favourite tabs in `FavoriteSetting.yaml` with a
/// fresh revision stamp, preserving unknown fields. `tab_ids` are the
/// GUID tab ids in display order; a tab that is not a GUID file is
/// not the first generation's to list. Nothing is written when the
/// list is unchanged, and a changed shared copy is never overwritten
/// (the guarded write refuses, like every team save here).
pub fn save_favorite_setting(
    root: &Path,
    tab_ids: &[String],
    display_name: &str,
) -> io::Result<()> {
    let file = favorite_setting_file(root);
    let baseline = kept::Baseline::of(&file);
    let current = match &baseline {
        kept::Baseline::Present(bytes) => String::from_utf8_lossy(bytes).into_owned(),
        kept::Baseline::Missing => String::new(),
        kept::Baseline::Unknown => {
            return Err(io::Error::other(
                "the shared favourite setting could not be read, so it will not be overwritten",
            ));
        }
    };
    let mut map = parse_root(&current).unwrap_or_default();
    let loaded = stamp_of(&map);
    let mut list = Mapping::new();
    for id in tab_ids {
        let Some(stem) = guid_stem(id) else {
            continue;
        };
        let shared = crate::team::favorite_dir(root).join(format!("{stem}.yaml"));
        list.insert(key(&stem), Value::String(shared.display().to_string()));
    }
    map.insert(key("FavoriteTabList"), Value::Mapping(list));
    let unstamped = serde_yaml::to_string(&Value::Mapping(map.clone()))
        .map_err(io::Error::other)?;
    if let Some(before) = unstamped_yaml(&current)
        && unstamped_yaml(&unstamped).as_deref() == Some(before.as_str())
    {
        return Ok(());
    }
    // The first generation holds this lock while it saves the setting;
    // take it briefly so the two clients cannot save over each other.
    let mut lock = None;
    for attempt in 0..5 {
        match EditLock::acquire(root, "Favorite", "FavoriteSetting", display_name) {
            Ok(held) => {
                lock = Some(held);
                break;
            }
            Err(_) if attempt < 4 => std::thread::sleep(Duration::from_millis(80)),
            Err(owner) => {
                return Err(io::Error::new(
                    io::ErrorKind::WouldBlock,
                    format!("the shared favourite setting is being saved by {}", owner.shown_name()),
                ));
            }
        }
    }
    apply_stamp(
        &mut map,
        next_revision(loaded.revision, loaded.revision),
        display_name,
        &chrono::Local::now().format("%Y-%m-%dT%H:%M:%S").to_string(),
    );
    let text = serde_yaml::to_string(&Value::Mapping(map)).map_err(io::Error::other)?;
    let result = kept::write_guarded(&file, text.as_bytes(), &baseline);
    if let Some(lock) = lock {
        lock.release();
    }
    result
}

fn guid_stem(text: &str) -> Option<String> {
    let compact: String = text
        .chars()
        .filter(|c| *c != '-' && *c != '{' && *c != '}')
        .collect();
    (compact.len() == 32 && compact.chars().all(|c| c.is_ascii_hexdigit()))
        .then_some(compact.to_lowercase())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_dir(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "scrollpocket2-team-sync-{name}-{}-{:?}",
            std::process::id(),
            std::thread::current().id()
        ));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn revision_conflict_and_next_follow_the_first_generation() {
        assert!(!has_conflict(3, 3));
        assert!(has_conflict(3, 4));
        assert!(!has_conflict(4, 3));
        assert_eq!(next_revision(3, 5), 6);
        assert_eq!(next_revision(5, 3), 6);
        assert_eq!(next_revision(0, 0), 1);
    }

    #[test]
    fn stamping_preserves_unknown_fields_and_never_downgrades_version() {
        let text = "TodoDataList: {}\nFutureField:\n  nested: keep\nVersion: 2\nRevision: 7\nUpdatedBy: old\n";
        let stamped = stamped_yaml(text, 8, "me", "2026-12-16T18:50:00").unwrap();
        assert!(stamped.contains("FutureField"), "{stamped}");
        assert!(stamped.contains("nested: keep"), "{stamped}");
        assert!(stamped.contains("Version: 2"), "{stamped}");
        assert!(stamped.contains("Revision: 8"), "{stamped}");
        assert!(stamped.contains("UpdatedBy: me"), "{stamped}");
        // A stamp-only difference is not a content change.
        assert_eq!(unstamped_yaml(text), unstamped_yaml(&stamped));
        let changed = stamped.replace("TodoDataList: {}", "TodoDataList: {a: b}");
        assert_ne!(unstamped_yaml(text), unstamped_yaml(&changed));
    }

    #[test]
    fn status_text_matches_the_first_generation_shape() {
        let stamp = RevisionStamp {
            revision: 3,
            updated_at: "2026-12-16T18:50:12".into(),
            updated_by: "sales\\tanaka".into(),
        };
        assert_eq!(status_text(&stamp), "Rev 3 / sales\\tanaka / 2026-12-16 18:50");
        assert_eq!(status_text(&RevisionStamp::default()), "");
    }

    #[test]
    fn an_edit_lock_is_exclusive_named_like_the_first_generation_and_released() {
        let root = temp_dir("lock");
        let lock = EditLock::acquire(&root, "Favorite", "0123ABCD", "Me").unwrap();
        assert_eq!(
            lock.path(),
            root.join("Locks").join("favorite_0123ABCD.lock").as_path()
        );
        let owner = EditLock::acquire(&root, "Favorite", "0123ABCD", "Other").unwrap_err();
        assert_eq!(owner.display_name, "Me");
        assert_eq!(owner.machine_name, crate::notes::share::machine_name());
        assert_eq!(owner.process_id, std::process::id());
        // Our own lock is not foreign; another id is.
        assert!(foreign_lock_owner(&root, "Favorite", "0123ABCD", Some(&lock.owner().lock_id)).is_none());
        assert!(foreign_lock_owner(&root, "Favorite", "0123ABCD", None).is_some());
        lock.release();
        assert!(!root.join("Locks").join("favorite_0123ABCD.lock").exists());
        assert!(foreign_lock_owner(&root, "Favorite", "0123ABCD", None).is_none());
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn a_stale_lock_is_reclaimed_and_a_taken_over_lock_is_left_alone() {
        let root = temp_dir("stale");
        let path = lock_path(&root, "Todo", "Todo");
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(&path, "DisplayName: Gone\nHeartbeatUtc: 2020-01-01T00:00:00Z\n").unwrap();
        // Fresh on disk, so it still blocks.
        assert!(EditLock::acquire(&root, "Todo", "Todo", "Me").is_err());
        let modified = fs::metadata(&path).unwrap().modified().unwrap();
        assert!(!lock_is_stale_at(&path, modified + Duration::from_secs(9 * 60)));
        assert!(lock_is_stale_at(&path, modified + LOCK_STALE));
        // Backdate it past the stale limit and it can be reclaimed.
        backdate(&path, LOCK_STALE + Duration::from_secs(60));
        let mut lock = EditLock::acquire(&root, "Todo", "Todo", "Me").unwrap();
        assert!(lock.is_ours());
        assert!(lock.refresh(), "our heartbeat goes through");

        // Taken over while we slept: heartbeat and release leave it.
        // The held handle's read-only sharing prevents another writer,
        // so simulate the handle being lost before the takeover.
        lock.file = None;
        let theirs = "LockId: theirs\nDisplayName: Other\n";
        fs::write(lock.path(), theirs).unwrap();
        assert!(!lock.is_ours());
        assert!(!lock.refresh());
        assert_eq!(fs::read_to_string(lock.path()).unwrap(), theirs);
        let path = lock.path().to_path_buf();
        lock.release();
        assert_eq!(fs::read_to_string(&path).unwrap(), theirs);
        let _ = fs::remove_dir_all(&root);
    }

    fn lock_is_stale_at(path: &Path, now: SystemTime) -> bool {
        let modified = fs::metadata(path).unwrap().modified().unwrap();
        now.duration_since(modified).is_ok_and(|age| age >= LOCK_STALE)
    }

    fn backdate(path: &Path, age: Duration) {
        let file = fs::OpenOptions::new().write(true).open(path).unwrap();
        file.set_modified(SystemTime::now() - age).unwrap();
    }

    #[test]
    fn refresh_decision_never_reloads_over_local_work() {
        assert_eq!(refresh_decision(false, false), Refresh::Nothing);
        assert_eq!(refresh_decision(false, true), Refresh::Nothing);
        assert_eq!(refresh_decision(true, false), Refresh::Reload);
        assert_eq!(refresh_decision(true, true), Refresh::MarkExternal);
    }

    #[test]
    fn watch_stamp_tells_missing_from_present() {
        let root = temp_dir("watch");
        let file = root.join("Todo.yaml");
        assert_eq!(watch_stamp(&file), WatchStamp::Missing);
        fs::write(&file, "x").unwrap();
        assert!(matches!(watch_stamp(&file), WatchStamp::Present { len: 1, .. }));
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn the_favourite_setting_keeps_unknown_fields_and_bumps_revision_once() {
        let root = temp_dir("fav-setting");
        let file = favorite_setting_file(&root);
        fs::create_dir_all(file.parent().unwrap()).unwrap();
        fs::write(
            &file,
            "FavoriteTabList: {}\nFutureField: keep\nVersion: 1\nRevision: 4\nUpdatedBy: old\n",
        )
        .unwrap();
        let id = "01234567-89ab-cdef-0123-456789abcdef".to_string();
        save_favorite_setting(&root, &[id.clone()], "Me").unwrap();
        let text = fs::read_to_string(&file).unwrap();
        assert!(text.contains("FutureField: keep"), "{text}");
        assert!(text.contains("0123456789abcdef0123456789abcdef"), "{text}");
        assert!(text.contains("Revision: 5"), "{text}");
        assert!(text.contains("UpdatedBy: Me"), "{text}");
        // Saving the same list again writes nothing and keeps the stamp.
        save_favorite_setting(&root, &[id], "Me").unwrap();
        assert_eq!(fs::read_to_string(&file).unwrap(), text);
        // No lock file is left behind.
        assert!(!lock_path(&root, "Favorite", "FavoriteSetting").exists());
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn a_stamped_save_bumps_revision_and_a_no_op_save_writes_nothing() {
        let root = temp_dir("stamped");
        let file = root.join("Todo.yaml");
        fs::write(&file, "TodoDataList: {}\nRevision: 2\nUpdatedBy: old\n").unwrap();
        let baseline = kept::Baseline::of(&file);
        let loaded = RevisionStamp { revision: 2, ..Default::default() };
        // No content change: no write, no revision churn.
        assert_eq!(
            write_stamped_guarded(&file, "TodoDataList: {}\n", &baseline, &loaded, "Me", "2026-12-16T19:00:00").unwrap(),
            None
        );
        let written = write_stamped_guarded(
            &file,
            "TodoDataList: {a: b}\nFutureField: keep\n",
            &baseline,
            &loaded,
            "Me",
            "2026-12-16T19:00:00",
        )
        .unwrap()
        .unwrap();
        assert!(written.contains("Revision: 3"), "{written}");
        assert!(written.contains("UpdatedBy: Me"), "{written}");
        assert!(written.contains("FutureField: keep"), "{written}");
        assert_eq!(fs::read_to_string(&file).unwrap(), written);
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn a_stamped_save_refuses_a_newer_shared_revision_and_an_unreadable_file() {
        let root = temp_dir("stamped-conflict");
        let file = root.join("Calendar.yaml");
        fs::write(&file, "CalendarEventList: []\nRevision: 2\n").unwrap();
        let baseline = kept::Baseline::of(&file);
        let loaded = RevisionStamp { revision: 2, ..Default::default() };
        // Somebody else saved revision 3 in between.
        let external = "CalendarEventList: []\nRevision: 3\nUpdatedBy: Other\n";
        fs::write(&file, external).unwrap();
        let err = write_stamped_guarded(
            &file,
            "CalendarEventList: [{Title: mine}]\n",
            &baseline,
            &loaded,
            "Me",
            "2026-12-16T19:00:00",
        )
        .unwrap_err();
        assert_eq!(err.kind(), io::ErrorKind::AlreadyExists);
        assert_eq!(fs::read_to_string(&file).unwrap(), external);
        // A file that could not be read is never overwritten.
        let err = write_stamped_guarded(
            &file,
            "CalendarEventList: []\n",
            &kept::Baseline::Unknown,
            &loaded,
            "Me",
            "2026-12-16T19:00:00",
        )
        .unwrap_err();
        assert!(err.to_string().contains("could not be read"), "{err}");
        assert_eq!(fs::read_to_string(&file).unwrap(), external);
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn a_conflict_draft_lands_in_the_team_conflicts_folder() {
        let root = temp_dir("draft");
        let dir = root.join("Backups").join("TeamConflicts");
        let path = save_conflict_draft_in(&dir, Pack::Todo, None, "TodoDataList: {}\n").unwrap();
        assert!(path.starts_with(&dir), "{path:?}");
        assert!(path.file_name().unwrap().to_string_lossy().contains("_Todo_team.yaml"));
        assert_eq!(fs::read_to_string(&path).unwrap(), "TodoDataList: {}\n");
        let _ = fs::remove_dir_all(&root);
    }
}
