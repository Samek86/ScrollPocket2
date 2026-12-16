//! The first ScrollPocket's favourites, kept in `FavoriteData\*.yaml`.
//!
//! Tabs, their tree of folders and the items in each folder are read and
//! written here. `team_*.yaml` belongs to team mode, which comes later, and
//! is left alone. Writes keep the YAML that was read, so fields this version
//! does not know survive a save, and go through a temporary file with a
//! backup of the previous one beside it.

use std::collections::{HashMap, HashSet};
use std::fmt;
use std::fs;
use std::io;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};

use crate::config::Rgba;
use crate::i18n::{self, key};
use crate::log;

pub mod editor;
pub mod launch;
pub mod panel;
pub mod picker;

/// A drag from Explorer or a browser, after the app has turned the point into
/// island coordinates.
#[derive(Clone, Debug)]
pub enum News {
    Over { x: f32, y: f32 },
    Left,
    Dropped { files: Vec<String>, url: Option<String>, x: f32, y: f32 },
}

/// What a file/folder dialog is for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PickTarget {
    EditorPath,
    EditorFolder,
    EditorIcon,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Dir,
    File,
    Command,
    RemoteDesktop,
    Null,
    Url,
}

impl Kind {
    pub fn from_name(name: &str) -> Option<Kind> {
        Some(match name.trim().to_ascii_lowercase().as_str() {
            "dir" | "directory" | "folder" => Kind::Dir,
            "file" => Kind::File,
            "command" => Kind::Command,
            "remotedesktop" | "remote_desktop" | "rdp" => Kind::RemoteDesktop,
            "null" | "none" => Kind::Null,
            "url" | "uri" => Kind::Url,
            _ => return None,
        })
    }

    pub fn as_name(self) -> &'static str {
        match self {
            Kind::Dir => "Dir",
            Kind::File => "File",
            Kind::Command => "Command",
            Kind::RemoteDesktop => "RemoteDesktop",
            Kind::Null => "Null",
            Kind::Url => "Url",
        }
    }

    /// Kinds whose `FullPath` is a file or folder on disk.
    pub fn has_path(self) -> bool {
        matches!(self, Kind::Dir | Kind::File | Kind::Null)
    }

    pub const ALL: [Kind; 6] = [Kind::Dir, Kind::File, Kind::Command, Kind::Url, Kind::RemoteDesktop, Kind::Null];
}

/// The kind's name in the current language.
pub(crate) fn kind_label(kind: Kind) -> &'static str {
    match kind {
        Kind::Dir => i18n::text(key::FAV_KIND_DIR),
        Kind::File => i18n::text(key::FAV_KIND_FILE),
        Kind::Command => i18n::text(key::FAV_KIND_COMMAND),
        Kind::Url => i18n::text(key::FAV_KIND_URL),
        Kind::RemoteDesktop => i18n::text(key::FAV_KIND_RDP),
        Kind::Null => i18n::text(key::FAV_KIND_NULL),
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DoubleClickKind {
    Open,
    ReadOnlyOpen,
    CopyOpen,
    Null,
}

impl DoubleClickKind {
    pub fn from_name(name: &str) -> Option<DoubleClickKind> {
        Some(match name.trim().to_ascii_lowercase().as_str() {
            "open" => DoubleClickKind::Open,
            "readonlyopen" | "read_only_open" | "readonly" => DoubleClickKind::ReadOnlyOpen,
            "copyopen" | "copy_open" => DoubleClickKind::CopyOpen,
            "null" | "none" => DoubleClickKind::Null,
            _ => return None,
        })
    }

    pub fn as_name(self) -> &'static str {
        match self {
            DoubleClickKind::Open => "Open",
            DoubleClickKind::ReadOnlyOpen => "ReadOnlyOpen",
            DoubleClickKind::CopyOpen => "CopyOpen",
            DoubleClickKind::Null => "Null",
        }
    }

    pub const ALL: [DoubleClickKind; 4] = [
        DoubleClickKind::Open,
        DoubleClickKind::ReadOnlyOpen,
        DoubleClickKind::CopyOpen,
        DoubleClickKind::Null,
    ];
}

/// Remote desktop settings. `password` is the plaintext held in memory;
/// `sealed_password` is the DPAPI ciphertext it came from, kept so an
/// unchanged secret is not resealed and another user's ciphertext is not
/// silently erased. `Debug` prints both masked.
#[derive(Clone, PartialEq, Eq)]
pub struct Rdp {
    pub server: String,
    pub user: String,
    pub password: String,
    pub sealed_password: Option<String>,
    pub width: i32,
    pub height: i32,
    pub multimon: bool,
    pub credential_delete_wait_seconds: i32,
}

impl Default for Rdp {
    fn default() -> Self {
        Rdp {
            server: String::new(),
            user: String::new(),
            password: String::new(),
            sealed_password: None,
            width: 0,
            height: 0,
            multimon: false,
            credential_delete_wait_seconds: 10,
        }
    }
}

impl Rdp {
    pub fn password(&self) -> &str {
        &self.password
    }

    pub fn has_credential(&self) -> bool {
        !self.user.trim().is_empty() && !self.password.is_empty()
    }

    /// Builds the in-memory form of a stored password. Legacy plaintext is
    /// accepted for migration; DPAPI ciphertext is decrypted when this
    /// Windows user can, and otherwise preserved opaquely.
    fn from_stored(stored: String) -> Rdp {
        if crate::clipboard::secret::is_sealed(&stored) {
            let password = crate::clipboard::secret::unseal(&stored).unwrap_or_default();
            Rdp {
                password,
                sealed_password: Some(stored),
                ..Rdp::default()
            }
        } else {
            Rdp {
                password: stored,
                ..Rdp::default()
            }
        }
    }

    /// The ciphertext to store for this password. `Ok(None)` means no
    /// password; an error means DPAPI refused, in which case callers must
    /// not fall back to plaintext.
    fn sealed_for_save(&self) -> Result<Option<String>, String> {
        if self.password.is_empty() {
            return Ok(self.sealed_password.clone());
        }
        if let Some(sealed) = &self.sealed_password {
            if crate::clipboard::secret::unseal(sealed).as_deref() == Some(self.password.as_str()) {
                return Ok(Some(sealed.clone()));
            }
        }
        crate::clipboard::secret::seal(&self.password)
            .map(Some)
            .ok_or_else(|| "could not encrypt the remote desktop password".to_string())
    }
}

impl fmt::Debug for Rdp {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Rdp")
            .field("server", &self.server)
            .field("user", &self.user)
            .field("password", &if self.password.is_empty() { "" } else { "***" })
            .field(
                "sealed_password",
                &self.sealed_password.as_ref().map(|_| "***"),
            )
            .field("width", &self.width)
            .field("height", &self.height)
            .field("multimon", &self.multimon)
            .field("credential_delete_wait_seconds", &self.credential_delete_wait_seconds)
            .finish()
    }
}

#[derive(Clone, Debug)]
pub struct Favorite {
    pub id: String,
    pub tab_id: String,
    pub name: String,
    pub font_color: Option<Rgba>,
    pub folder: String,
    pub full_path: String,
    pub kind: Kind,
    pub double_click: DoubleClickKind,
    pub icon_path: String,
    pub is_excel: bool,
    pub args: String,
    pub memo: String,
    pub exists: bool,
    pub rdp: Rdp,
    /// The tree folder this item is shown under (not part of the YAML).
    pub folder_id: String,
    pub folder_name: String,
    /// Key in the YAML map; kept when it differs from `id`.
    pub key: String,
    /// The item's YAML map, for fields this version does not know.
    pub raw: Option<serde_yaml::Mapping>,
}
impl PartialEq for Favorite {
    fn eq(&self, other: &Self) -> bool {
        self.id == other.id
            && self.tab_id == other.tab_id
            && self.name == other.name
            && self.font_color == other.font_color
            && self.folder == other.folder
            && self.full_path == other.full_path
            && self.kind == other.kind
            && self.double_click == other.double_click
            && self.icon_path == other.icon_path
            && self.is_excel == other.is_excel
            && self.args == other.args
            && self.memo == other.memo
            && self.exists == other.exists
            && self.rdp == other.rdp
            && self.folder_id == other.folder_id
            && self.folder_name == other.folder_name
    }
}
impl Default for Favorite {
    fn default() -> Self {
        Favorite {
            id: String::new(),
            tab_id: String::new(),
            name: String::new(),
            font_color: None,
            folder: String::new(),
            full_path: String::new(),
            kind: Kind::Dir,
            double_click: DoubleClickKind::Open,
            icon_path: String::new(),
            is_excel: false,
            args: String::new(),
            memo: String::new(),
            exists: true,
            rdp: Rdp::default(),
            folder_id: String::new(),
            folder_name: String::new(),
            key: String::new(),
            raw: None,
        }
    }
}

impl Favorite {
    /// The first generation's stored `Exists` check. Commands, URLs and
    /// remote desktops are never paths, so they are never missing.
    pub fn is_missing(&self) -> bool {
        self.kind.has_path() && (!self.exists || self.full_path.trim().is_empty())
    }

    /// `is_missing` plus a fresh look at the disk, when a caller has one.
    pub fn is_missing_with(&self, path_exists: bool) -> bool {
        self.is_missing() || (self.kind.has_path() && !path_exists)
    }

    pub fn launch_plan(&self) -> launch::LaunchPlan {
        launch::plan(self)
    }

    /// A new item for `folder_id`, with a fresh ID.
    pub fn new_in(folder_id: &str, kind: Kind) -> Favorite {
        let mut item = Favorite {
            id: new_id(),
            kind,
            exists: true,
            folder_id: folder_id.to_string(),
            ..Favorite::default()
        };
        item.key = item.id.clone();
        if kind == Kind::Url {
            item.double_click = DoubleClickKind::Open;
        }
        item
    }

    /// A file/folder picked on disk.
    pub fn from_path(folder_id: &str, path: &str) -> Favorite {
        let p = Path::new(path);
        let is_dir = p.is_dir();
        let name = p
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .filter(|n| !n.is_empty())
            .unwrap_or_else(|| path.to_string());
        let mut item = Favorite::new_in(folder_id, if is_dir { Kind::Dir } else { Kind::File });
        item.name = name;
        item.full_path = path.to_string();
        item.folder = p.parent().map(|p| p.to_string_lossy().into_owned()).unwrap_or_default();
        item.icon_path = path.to_string();
        item.exists = p.exists();
        item.is_excel = !is_dir && p.extension().is_some_and(|e| e.to_string_lossy().to_ascii_lowercase().starts_with("xls"));
        item
    }

    /// A dropped or pasted link.
    pub fn from_url(folder_id: &str, url: &str) -> Favorite {
        let mut item = Favorite::new_in(folder_id, Kind::Url);
        item.name = url_name(url);
        item.full_path = url.to_string();
        item.exists = true;
        item
    }
}

#[derive(Clone, Debug)]
pub struct Folder {
    pub id: String,
    pub name: String,
    pub color: Option<Rgba>,
    pub expanded: bool,
    pub children: Vec<Folder>,
    /// Indexes into `Tab::items`, in the order of the YAML.
    pub items: Vec<usize>,
    /// The first generation's icon name; kept even though it is not drawn.
    pub icon: String,
    /// Key in the YAML map; kept when it differs from `id`.
    pub key: String,
    /// The folder's YAML map, for fields this version does not know.
    pub raw: Option<serde_yaml::Mapping>,
    /// The YAML had a `DataDic` entry for this folder.
    pub had_data: bool,
}

impl Folder {
    pub fn new(name: &str) -> Folder {
        let id = new_id();
        Folder {
            id: id.clone(),
            name: name.to_string(),
            color: Some(Rgba(255, 255, 255, 255)),
            expanded: true,
            children: Vec::new(),
            items: Vec::new(),
            icon: "RegularFolder".to_string(),
            key: id,
            raw: None,
            had_data: true,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TabOrigin {
    Personal,
    /// A team tab. `shared` is the file-server copy when this is a local
    /// cache; writing keeps both, as the first generation did.
    Team { root: PathBuf, shared: Option<PathBuf> },
}

/// The exact shared-file state a team tab was loaded from. Keeping the bytes
/// (rather than only a timestamp) lets a save tell a real external change
/// from a file-server clock or timestamp-granularity quirk.
#[derive(Clone, PartialEq, Eq)]
pub enum SharedBaseline {
    Missing,
    Present(Vec<u8>),
    Unknown,
}

impl fmt::Debug for SharedBaseline {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            SharedBaseline::Missing => f.write_str("Missing"),
            // The YAML can contain credentials; never print its bytes.
            SharedBaseline::Present(bytes) => write!(f, "Present({} bytes)", bytes.len()),
            SharedBaseline::Unknown => f.write_str("Unknown"),
        }
    }
}

/// A remote-desktop secret found in YAML, including one on an item this
/// version does not place in a folder. Team tabs move these into the local
/// secret store before the shared YAML is sanitised.
#[derive(Clone, PartialEq, Eq)]
pub struct YamlSecret {
    pub item_id: String,
    pub item_key: String,
    pub server: String,
    pub user: String,
    pub stored: String,
}

impl fmt::Debug for YamlSecret {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("YamlSecret")
            .field("item_id", &self.item_id)
            .field("item_key", &self.item_key)
            .field("server", &self.server)
            .field("user", &self.user)
            .field("stored", &"***")
            .finish()
    }
}

#[derive(Clone, Debug)]
pub struct Tab {
    pub id: String,
    pub name: String,
    /// File name, used to keep the selected tab over a reload.
    pub file_name: String,
    pub roots: Vec<Folder>,
    pub items: Vec<Favorite>,
    /// The file still has a legacy tab password or a plaintext
    /// remote-desktop password.
    pub needs_secret_migration: bool,
    /// The YAML itself carried a remote-desktop secret. Personal tabs may
    /// keep DPAPI ciphertext there; team tabs must move it to local storage.
    pub has_yaml_secret: bool,
    /// Remote-desktop secrets read from YAML, for team migration.
    pub yaml_secrets: Vec<YamlSecret>,
    /// Local team secret store. Never inside the shared team folder.
    pub secret_store: Option<PathBuf>,
    /// Stable team identity used to key local secrets.
    pub secret_scope: String,
    /// Where this tab was read from, if it came from disk.
    pub source: Option<PathBuf>,
    /// Personal data, or a team tab and its shared copy.
    pub origin: TabOrigin,
    /// The whole YAML map, for fields this version does not know.
    pub raw: Option<serde_yaml::Mapping>,
    /// Folder IDs and item keys seen in the file, so deleting one does not
    /// make its old YAML look like an unknown field worth keeping.
    pub known_folders: HashSet<String>,
    pub known_items: HashSet<String>,
    /// For a team tab, the shared copy as it was when this tab was loaded
    /// (or last saved). A save refuses to replace a different shared copy.
    pub shared_baseline: SharedBaseline,
}

impl Tab {
    pub fn new(name: &str) -> Tab {
        let id = new_id();
        Tab {
            id: id.clone(),
            name: name.to_string(),
            file_name: format!("{id}.yaml"),
            roots: Vec::new(),
            items: Vec::new(),
            needs_secret_migration: false,
            has_yaml_secret: false,
            yaml_secrets: Vec::new(),
            secret_store: None,
            secret_scope: String::new(),
            source: None,
            origin: TabOrigin::Personal,
            raw: None,
            known_folders: HashSet::new(),
            known_items: HashSet::new(),
            shared_baseline: SharedBaseline::Unknown,
        }
    }
    pub fn is_team(&self) -> bool {
        matches!(self.origin, TabOrigin::Team { .. })
    }

    pub fn team_root(&self) -> Option<&Path> {
        match &self.origin {
            TabOrigin::Team { root, .. } if !root.as_os_str().is_empty() => Some(root),
            _ => None,
        }
    }

    pub fn folder(&self, id: &str) -> Option<&Folder> {
        find_folder(&self.roots, id)
    }

    pub fn folder_mut(&mut self, id: &str) -> Option<&mut Folder> {
        find_folder_mut(&mut self.roots, id)
    }

    pub fn first_folder_id(&self) -> Option<String> {
        self.roots.first().map(|f| f.id.clone())
    }

    pub fn add_folder(&mut self, parent: Option<&str>, name: &str) -> String {
        let folder = Folder::new(name);
        let id = folder.id.clone();
        self.known_folders.insert(id.to_ascii_lowercase());
        match parent.and_then(|p| find_folder_mut(&mut self.roots, p)) {
            Some(parent) => {
                parent.expanded = true;
                parent.children.push(folder);
            }
            None => self.roots.push(folder),
        }
        id
    }

    pub fn rename_folder(&mut self, id: &str, name: &str) -> bool {
        match self.folder_mut(id) {
            Some(folder) => {
                folder.name = name.to_string();
                true
            }
            None => false,
        }
    }

    pub fn remove_folder(&mut self, id: &str) -> bool {
        let order = self.item_order();
        let Some(folder) = take_folder(&mut self.roots, id) else {
            return false;
        };
        let mut gone = HashSet::new();
        collect_folder_ids(&folder, &mut gone);
        self.items.retain(|item| !gone.contains(&item.folder_id));
        self.restore_item_order(&order);
        true
    }

    /// Adds an item to a folder; `None` when the folder is unknown.
    pub fn add_item(&mut self, folder_id: &str, mut item: Favorite) -> Option<usize> {
        if self.folder(folder_id).is_none() {
            return None;
        }
        if item.id.is_empty() {
            item.id = new_id();
        }
        if item.key.is_empty() {
            item.key = item.id.clone();
        }
        self.known_items.insert(item.id.clone());
        self.known_items.insert(item.key.clone());
        item.folder_id = folder_id.to_string();
        item.folder_name = self.folder(folder_id).map(|f| f.name.clone()).unwrap_or_default();
        item.tab_id = folder_id.to_string();
        let index = self.items.len();
        self.items.push(item);
        if let Some(folder) = self.folder_mut(folder_id) {
            folder.items.push(index);
            folder.had_data = true;
        }
        Some(index)
    }

    pub fn update_item(&mut self, index: usize, mut item: Favorite) -> bool {
        let Some(old) = self.items.get(index) else {
            return false;
        };
        item.id = old.id.clone();
        item.key = old.key.clone();
        item.folder_id = old.folder_id.clone();
        item.folder_name = old.folder_name.clone();
        item.tab_id = old.folder_id.clone();
        self.items[index] = item;
        true
    }

    pub fn remove_item(&mut self, index: usize) -> Option<Favorite> {
        if index >= self.items.len() {
            return None;
        }
        let order = self.item_order();
        let removed = self.items.remove(index);
        self.restore_item_order(&order);
        Some(removed)
    }

    /// Moves an item into another folder at `position` (the end by default).
    pub fn move_item_to_folder(&mut self, index: usize, folder_id: &str, position: Option<usize>) -> bool {
        if index >= self.items.len() || self.folder(folder_id).is_none() {
            return false;
        }
        let mut found = false;
        for folder in &mut self.roots {
            remove_item_from_folders(folder, index, &mut found);
        }
        if !found {
            return false;
        }
        let name = self.folder(folder_id).map(|f| f.name.clone()).unwrap_or_default();
        if let Some(folder) = self.folder_mut(folder_id) {
            let at = position.unwrap_or(folder.items.len()).min(folder.items.len());
            folder.items.insert(at, index);
            folder.had_data = true;
        }
        self.items[index].folder_id = folder_id.to_string();
        self.items[index].folder_name = name;
        self.items[index].tab_id = folder_id.to_string();
        true
    }

    /// Moves the item at `from` to `to` inside one folder.
    pub fn reorder_item(&mut self, folder_id: &str, from: usize, to: usize) -> bool {
        let Some(folder) = self.folder_mut(folder_id) else {
            return false;
        };
        if from >= folder.items.len() || to >= folder.items.len() || from == to {
            return false;
        }
        let index = folder.items.remove(from);
        folder.items.insert(to, index);
        true
    }

    /// Moves a folder before/after another folder, or into a parent at
    /// `index`. `parent == None` means the top level.
    pub fn move_folder(&mut self, id: &str, parent: Option<&str>, index: usize) -> bool {
        if parent == Some(id) || parent.is_some_and(|p| folder_contains(&self.roots, id, p)) {
            return false;
        }
        let Some(folder) = take_folder(&mut self.roots, id) else {
            return false;
        };
        insert_folder(&mut self.roots, parent, index, folder)
    }

    /// Item IDs per folder, to rebuild indexes after the item vector changes.
    fn item_order(&self) -> Vec<(String, Vec<String>)> {
        fn collect(folder: &Folder, items: &[Favorite], out: &mut Vec<(String, Vec<String>)>) {
            let ids = folder
                .items
                .iter()
                .filter_map(|&index| items.get(index))
                .map(|item| item.id.clone())
                .collect();
            out.push((folder.id.clone(), ids));
            for child in &folder.children {
                collect(child, items, out);
            }
        }
        let mut out = Vec::new();
        for folder in &self.roots {
            collect(folder, &self.items, &mut out);
        }
        out
    }

    fn restore_item_order(&mut self, order: &[(String, Vec<String>)]) {
        let by_id: HashMap<String, usize> = self
            .items
            .iter()
            .enumerate()
            .map(|(index, item)| (item.id.clone(), index))
            .collect();
        for (folder_id, ids) in order {
            if let Some(folder) = self.folder_mut(folder_id) {
                folder.items = ids.iter().filter_map(|id| by_id.get(id).copied()).collect();
            }
        }
    }

    /// Writes this tab if it came from a file (or has been given one). A
    /// local team cache is written first, then its file-server copy, but only
    /// after checking that the shared copy is still the one this tab was
    /// loaded from. A changed shared copy is never overwritten by an older
    /// local cache.
    pub fn save(&mut self) -> io::Result<Option<PathBuf>> {
        let path = self.source.clone().unwrap_or_else(|| {
            crate::config::data_dir()
                .join("FavoriteData")
                .join(&self.file_name)
        });
        self.source = Some(path.clone());
        if !self.is_team() {
            let backup = save_tab_to(&path, self)?;
            self.needs_secret_migration = false;
            self.has_yaml_secret = self
                .items
                .iter()
                .any(|item| item.rdp.sealed_password.is_some() || !item.rdp.password.is_empty());
            self.yaml_secrets.clear();
            return Ok(backup);
        }

        // Team YAML, local cache and shared copy alike, never carries an
        // RDP secret. Secrets go to this user's local store instead.
        let yaml = tab_to_yaml_for(self, YamlDestination::Team).map_err(io::Error::other)?;
        let shared = match &self.origin {
            TabOrigin::Team { shared, .. } => shared.clone(),
            TabOrigin::Personal => None,
        };
        let backup = match shared {
            None => {
                sync_team_secrets(self)?;
                save_tab_bytes_to(&path, yaml.as_bytes(), YamlDestination::Team)?
            }
            Some(shared) if shared == path => {
                let _lock = SharedFileLock::acquire(&shared)?;
                let already_shared =
                    check_shared_current(&shared, &self.shared_baseline, yaml.as_bytes())?;
                sync_team_secrets(self)?;
                let backup = if already_shared {
                    None
                } else {
                    save_tab_bytes_to(&shared, yaml.as_bytes(), YamlDestination::Team)?
                };
                self.shared_baseline = SharedBaseline::Present(yaml.clone().into_bytes());
                backup
            }
            Some(shared) => {
                // Hold the shared lock across the re-check and both writes,
                // so two ScrollPocket2 clients cannot both pass the check
                // and then race. The local secret store is written only
                // after the shared copy is known to be current.
                let _lock = SharedFileLock::acquire(&shared)?;
                let already_shared =
                    check_shared_current(&shared, &self.shared_baseline, yaml.as_bytes())?;
                sync_team_secrets(self)?;
                let backup =
                    save_tab_bytes_to(&path, yaml.as_bytes(), YamlDestination::Team)?;
                if !already_shared {
                    save_tab_bytes_to(&shared, yaml.as_bytes(), YamlDestination::Team)?;
                }
                self.shared_baseline = SharedBaseline::Present(yaml.clone().into_bytes());
                backup
            }
        };
        self.needs_secret_migration = false;
        self.has_yaml_secret = false;
        self.yaml_secrets.clear();
        Ok(backup)
    }
}

/// Drafts a team tab's local edits after a refused save, sanitised
/// exactly like the shared YAML (no RDP secret), in the first
/// generation's conflict-draft folder.
pub fn save_team_conflict_draft(tab: &Tab) -> Option<PathBuf> {
    let yaml = tab_to_yaml_for(tab, YamlDestination::Team).ok()?;
    crate::team_sync::save_conflict_draft(
        crate::team_sync::Pack::Favorite,
        tab.team_root(),
        &yaml,
    )
}

fn find_folder<'a>(roots: &'a [Folder], id: &str) -> Option<&'a Folder> {
    for folder in roots {
        if folder.id == id {
            return Some(folder);
        }
        if let Some(found) = find_folder(&folder.children, id) {
            return Some(found);
        }
    }
    None
}

fn find_folder_mut<'a>(roots: &'a mut [Folder], id: &str) -> Option<&'a mut Folder> {
    for folder in roots {
        if folder.id == id {
            return Some(folder);
        }
        if let Some(found) = find_folder_mut(&mut folder.children, id) {
            return Some(found);
        }
    }
    None
}

fn take_folder(roots: &mut Vec<Folder>, id: &str) -> Option<Folder> {
    let at = roots.iter().position(|folder| folder.id == id);
    if let Some(at) = at {
        return Some(roots.remove(at));
    }
    for folder in roots {
        if let Some(found) = take_folder(&mut folder.children, id) {
            return Some(found);
        }
    }
    None
}

fn insert_folder(roots: &mut Vec<Folder>, parent: Option<&str>, index: usize, folder: Folder) -> bool {
    match parent {
        None => {
            let at = index.min(roots.len());
            roots.insert(at, folder);
            true
        }
        Some(parent) => match find_folder_mut(roots, parent) {
            Some(parent) => {
                parent.expanded = true;
                let at = index.min(parent.children.len());
                parent.children.insert(at, folder);
                true
            }
            None => false,
        },
    }
}

fn folder_contains(roots: &[Folder], id: &str, maybe_child: &str) -> bool {
    let Some(folder) = find_folder(roots, id) else { return false };
    find_folder(std::slice::from_ref(folder), maybe_child).is_some()
}

fn collect_folder_ids(folder: &Folder, out: &mut HashSet<String>) {
    out.insert(folder.id.clone());
    for child in &folder.children {
        collect_folder_ids(child, out);
    }
}

fn remove_item_from_folders(folder: &mut Folder, index: usize, found: &mut bool) {
    let before = folder.items.len();
    folder.items.retain(|&i| i != index);
    *found |= folder.items.len() != before;
    for child in &mut folder.children {
        remove_item_from_folders(child, index, found);
    }
}

/// `text` is one `<guid>.yaml` of the first generation.
pub fn parse_tab(text: &str, file_name: &str) -> Result<Tab, String> {
    // The first generation's StreamWriter may have written a UTF-8 BOM.
    let text = text.strip_prefix('\u{feff}').unwrap_or(text);
    if text.trim().is_empty() {
        let mut tab = RawTab::default().into_tab(file_name, None);
        tab.raw = Some(serde_yaml::Mapping::new());
        return Ok(tab);
    }
    let value: serde_yaml::Value = serde_yaml::from_str(text).map_err(|e| e.to_string())?;
    let map = value
        .as_mapping()
        .cloned()
        .ok_or_else(|| "the favourite file is not a YAML map".to_string())?;
    let raw: RawTab = from_yaml_value(serde_yaml::Value::Mapping(map.clone())).unwrap_or_default();
    Ok(raw.into_tab(file_name, Some(map)))
}

/// Reads every personal favourite file, in the saved tab order (or file-name
/// order when there is none). Team files are left for team mode.
pub fn load_tabs_from(dir: &Path) -> Vec<Tab> {
    let mut files: Vec<PathBuf> = match fs::read_dir(dir) {
        Ok(entries) => entries
            .flatten()
            .map(|entry| entry.path())
            .filter(|path| {
                let name = path.file_name().unwrap_or_default().to_string_lossy();
                let lower = name.to_ascii_lowercase();
                path.is_file()
                    && !lower.starts_with("team_")
                    && (lower.ends_with(".yaml") || lower.ends_with(".yml"))
            })
            .collect(),
        Err(_) => return Vec::new(),
    };
    let order = load_order(dir);
    let rank = |path: &Path| {
        let name = path.file_name().unwrap_or_default().to_string_lossy().to_lowercase();
        order
            .iter()
            .position(|n| n.to_lowercase() == name)
            .unwrap_or(order.len())
    };
    files.sort_by_key(|path| {
        (
            rank(path),
            path.file_name().unwrap_or_default().to_string_lossy().to_lowercase(),
        )
    });

    files
        .into_iter()
        .filter_map(|path| read_tab_file(&path))
        .map(|mut tab| {
            migrate_personal_tab(&mut tab);
            tab
        })
        .collect()
}

/// Rewrites a personal tab once when it still carries a legacy tab password
/// or a plaintext RDP password. A failed write leaves the original file and
/// the in-memory tab untouched apart from the migration flag.
fn migrate_personal_tab(tab: &mut Tab) {
    if !tab.needs_secret_migration {
        return;
    }
    match tab.save() {
        Ok(_) => {}
        Err(e) => log::debug(&format!(
            "favourites: secret migration failed for {}: {e}",
            tab.file_name
        )),
    }
}
fn read_tab_file(path: &Path) -> Option<Tab> {
    read_tab_file_with_bytes(path).map(|(tab, _)| tab)
}

fn read_tab_file_with_bytes(path: &Path) -> Option<(Tab, Vec<u8>)> {
    let bytes = match fs::read(path) {
        Ok(bytes) => bytes,
        Err(e) => {
            log::debug(&format!("favourites: cannot read {}: {e}", path.display()));
            return None;
        }
    };
    match parse_tab_bytes(&bytes, path) {
        Ok(tab) => Some((tab, bytes)),
        Err(e) => {
            log::debug(&format!("favourites: cannot read {}: {e}", path.display()));
            None
        }
    }
}

fn parse_tab_bytes(bytes: &[u8], source: &Path) -> Result<Tab, String> {
    let file_name = source
        .file_name()
        .unwrap_or_default()
        .to_string_lossy()
        .into_owned();
    let text = std::str::from_utf8(bytes).map_err(|e| e.to_string())?;
    let mut tab = parse_tab(text, &file_name)?;
    tab.source = Some(source.to_path_buf());
    Ok(tab)
}

fn file_state(path: &Path) -> io::Result<SharedBaseline> {
    match fs::read(path) {
        Ok(bytes) => Ok(SharedBaseline::Present(bytes)),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(SharedBaseline::Missing),
        Err(e) => Err(e),
    }
}

fn modified_at(path: &Path) -> Option<SystemTime> {
    fs::metadata(path).and_then(|meta| meta.modified()).ok()
}

/// Loads one local team cache, refreshing it from the shared copy when the
/// shared copy is newer. A newer local cache is an offline edit and wins;
/// either way the shared bytes seen here become the save baseline.
fn load_local_team_tab(local: &Path, shared: Option<&Path>) -> Option<Tab> {
    let local_bytes = fs::read(local).ok();
    let local_tab = local_bytes
        .as_deref()
        .and_then(|bytes| parse_tab_bytes(bytes, local).ok());
    let Some(shared) = shared else {
        return local_tab;
    };
    let shared_state = match file_state(shared) {
        Ok(state) => state,
        Err(e) => {
            log::debug(&format!(
                "favourites: cannot read shared {}: {e}",
                shared.display()
            ));
            return local_tab.map(|mut tab| {
                tab.shared_baseline = SharedBaseline::Unknown;
                tab
            });
        }
    };
    let SharedBaseline::Present(shared_bytes) = shared_state else {
        return local_tab.map(|mut tab| {
            tab.shared_baseline = SharedBaseline::Missing;
            tab
        });
    };
    let shared_tab = parse_tab_bytes(&shared_bytes, local).ok();
    let shared_newer = match (modified_at(local), modified_at(shared)) {
        (Some(local_at), Some(shared_at)) => shared_at > local_at,
        _ => false,
    };
    let same = local_bytes.as_deref() == Some(shared_bytes.as_slice());
    if let Some(mut tab) = shared_tab {
        if local_tab.is_none() || (shared_newer && !same) {
            // A save may have raced this load (the poll worker loads
            // while the UI saves): never copy bytes read before that
            // save over the cache it just wrote, and never copy a
            // shared copy that has already moved on.
            let local_now = fs::read(local).ok();
            if local_now != local_bytes {
                let baseline = fs::read(shared)
                    .map(SharedBaseline::Present)
                    .unwrap_or(SharedBaseline::Unknown);
                return local_now
                    .as_deref()
                    .and_then(|bytes| parse_tab_bytes(bytes, local).ok())
                    .map(|mut tab| {
                        tab.shared_baseline = baseline;
                        tab
                    });
            }
            if fs::read(shared).ok().as_deref() != Some(shared_bytes.as_slice()) {
                return local_tab.map(|mut tab| {
                    tab.shared_baseline = SharedBaseline::Unknown;
                    tab
                });
            }
            if let Err(e) = atomic_write(local, &shared_bytes) {
                log::debug(&format!(
                    "favourites: cannot refresh team cache {}: {e}",
                    local.display()
                ));
            }
            tab.shared_baseline = SharedBaseline::Present(shared_bytes);
            return Some(tab);
        }
    } else if shared_newer && !same {
        // The newer shared copy cannot be understood yet (for example it is
        // still being written by the first generation). Show the cache, but
        // do not let a save replace that newer shared copy.
        return local_tab.map(|mut tab| {
            tab.shared_baseline = SharedBaseline::Unknown;
            tab
        });
    }
    local_tab.map(|mut tab| {
        tab.shared_baseline = SharedBaseline::Present(shared_bytes);
        tab
    })
}

/// Personal tabs, plus team tabs only while team mode is on.
pub fn load_tabs_for(cfg: &crate::config::Config) -> Vec<Tab> {
    let mut tabs = load_tabs();
    if !cfg.team.enabled {
        return tabs;
    }
    let data_root = crate::config::data_dir();
    let root = crate::team::active_root(&cfg.team);
    tabs.extend(load_team_tabs_from(root.as_deref(), &data_root));
    tabs
}

/// Team tabs from the old local `team_*.yaml` caches and, when a root is
/// configured, the shared `Packs/Favorite/FavoriteData` folder. Whichever
/// copy is newer wins: a newer shared copy refreshes the local cache, and a
/// newer local cache is kept as an offline edit.
pub fn load_team_tabs_from(root: Option<&Path>, data_root: &Path) -> Vec<Tab> {
    let mut tabs = Vec::new();
    let mut local_keys = HashSet::new();
    let mut local = crate::team::discover_local_favorite_caches(data_root);
    let root_team_id = root.and_then(crate::team::team_id);
    let order = load_order(&crate::team::local_favorite_cache_dir(data_root));
    local.sort_by_key(|path| {
        let name = path.file_name().unwrap_or_default().to_string_lossy().to_lowercase();
        let rank = order
            .iter()
            .position(|item| item.to_lowercase() == name)
            .unwrap_or(order.len());
        (rank, name)
    });
    for path in local {
        if !crate::team::local_cache_belongs_to_team_id(root_team_id.as_deref(), &path) {
            continue;
        }
        let shared = root.and_then(|root| crate::team::shared_path_for_local_cache(root, &path));
        if let Some(key) = local_cache_tab_key(&path) {
            local_keys.insert(key);
        }
        if let Some(mut tab) = load_local_team_tab(&path, shared.as_deref()) {
            tab.origin = TabOrigin::Team {
                root: root.map(Path::to_path_buf).unwrap_or_default(),
                shared,
            };
            prepare_team_tab(&mut tab, root, data_root);
            tabs.push(tab);
        }
    }
    let Some(root) = root else {
        return tabs;
    };
    for path in crate::team::discover_favorite_files(root) {
        let key = path
            .file_stem()
            .unwrap_or_default()
            .to_string_lossy()
            .to_lowercase();
        if local_keys.contains(&key) {
            continue;
        }
        if let Some((mut tab, bytes)) = read_tab_file_with_bytes(&path) {
            tab.origin = TabOrigin::Team {
                root: root.to_path_buf(),
                shared: Some(path.clone()),
            };
            tab.shared_baseline = SharedBaseline::Present(bytes);
            prepare_team_tab(&mut tab, Some(root), data_root);
            tabs.push(tab);
        }
    }
    tabs
}

fn team_secret_store_path(data_root: &Path) -> PathBuf {
    data_root.join("FavoriteData").join("team-rdp-secrets.json")
}

fn normalized_scope(path: &Path) -> String {
    path.to_string_lossy()
        .replace('/', "\\")
        .trim_end_matches('\\')
        .to_lowercase()
}

fn prepare_team_tab(tab: &mut Tab, root: Option<&Path>, data_root: &Path) {
    tab.secret_store = Some(team_secret_store_path(data_root));
    tab.secret_scope = root
        .and_then(crate::team::team_id)
        .or_else(|| {
            tab.source
                .as_deref()
                .and_then(|path| path.file_stem())
                .and_then(|stem| stem.to_str())
                .and_then(|stem| stem.strip_prefix(crate::team::TEAM_FILE_PREFIX))
                .and_then(|rest| rest.split_once('_'))
                .map(|(team, _)| team.to_lowercase())
        })
        .or_else(|| root.map(normalized_scope))
        .unwrap_or_default();
    if let Err(e) = apply_team_secrets(tab) {
        log::debug(&format!(
            "favourites: cannot read local team secrets for {}: {e}",
            tab.file_name
        ));
    }
    if tab.needs_secret_migration || tab.has_yaml_secret {
        if let Err(e) = tab.save() {
            log::debug(&format!(
                "favourites: team secret migration failed for {}: {e}",
                tab.file_name
            ));
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
struct TeamSecretRecord {
    tab_id: String,
    item_id: String,
    item_key: String,
    server: String,
    user: String,
    sealed: String,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
struct TeamSecretStore {
    version: u32,
    #[serde(default)]
    records: std::collections::BTreeMap<String, TeamSecretRecord>,
}

impl Default for TeamSecretStore {
    fn default() -> Self {
        TeamSecretStore {
            version: 1,
            records: Default::default(),
        }
    }
}

fn secret_store_path(tab: &Tab) -> PathBuf {
    tab.secret_store.clone().unwrap_or_else(|| {
        crate::config::data_dir()
            .join("FavoriteData")
            .join("team-rdp-secrets.json")
    })
}

fn secret_scope(tab: &Tab) -> String {
    if !tab.secret_scope.is_empty() {
        return tab.secret_scope.clone();
    }
    match &tab.origin {
        TabOrigin::Team { root, .. } if !root.as_os_str().is_empty() => normalized_scope(root),
        _ => tab
            .source
            .as_deref()
            .and_then(Path::parent)
            .map(normalized_scope)
            .unwrap_or_default(),
    }
}

fn secret_key(scope: &str, tab_id: &str, item_id: &str, item_key: &str) -> String {
    serde_json::to_string(&(scope, tab_id, item_id, item_key))
        .unwrap_or_else(|_| format!("{scope}\0{tab_id}\0{item_id}\0{item_key}"))
}

fn read_team_secret_store(path: &Path) -> io::Result<TeamSecretStore> {
    match fs::read(path) {
        Ok(bytes) => {
            let store: TeamSecretStore = serde_json::from_slice(&bytes).map_err(|e| {
                io::Error::new(
                    io::ErrorKind::InvalidData,
                    format!("the local team secret store cannot be read: {e}"),
                )
            })?;
            if store.version != 1 {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidData,
                    "the local team secret store has an unsupported version",
                ));
            }
            Ok(store)
        }
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(TeamSecretStore::default()),
        Err(e) => Err(e),
    }
}

fn write_team_secret_store(path: &Path, store: &TeamSecretStore) -> io::Result<()> {
    let json = serde_json::to_vec_pretty(store).map_err(io::Error::other)?;
    atomic_write(path, &json)
}

fn apply_team_secrets(tab: &mut Tab) -> io::Result<()> {
    let store = read_team_secret_store(&secret_store_path(tab))?;
    let scope = secret_scope(tab);
    for item in &mut tab.items {
        if !item.rdp.password.is_empty() || item.rdp.sealed_password.is_some() {
            continue;
        }
        let key = secret_key(&scope, &tab.id, &item.id, &item.key);
        let Some(record) = store.records.get(&key) else {
            continue;
        };
        // A secret follows the item identity only while it still points at
        // the same server and user. A shared edit to either must not inherit
        // this user's credential.
        if record.server != item.rdp.server || record.user != item.rdp.user {
            continue;
        }
        item.rdp.password =
            crate::clipboard::secret::unseal(&record.sealed).unwrap_or_default();
        item.rdp.sealed_password = Some(record.sealed.clone());
    }
    Ok(())
}

fn sync_team_secrets(tab: &Tab) -> io::Result<()> {
    let path = secret_store_path(tab);
    let mut store = read_team_secret_store(&path)?;
    let scope = secret_scope(tab);

    // Secrets that arrived in YAML first, including orphan items, so
    // sanitising the shared file cannot lose them.
    for secret in &tab.yaml_secrets {
        if secret.stored.is_empty() {
            continue;
        }
        let sealed = if crate::clipboard::secret::is_sealed(&secret.stored) {
            secret.stored.clone()
        } else {
            crate::clipboard::secret::seal(&secret.stored).ok_or_else(|| {
                io::Error::other("could not encrypt the remote desktop password")
            })?
        };
        store.records.insert(
            secret_key(&scope, &tab.id, &secret.item_id, &secret.item_key),
            TeamSecretRecord {
                tab_id: tab.id.clone(),
                item_id: secret.item_id.clone(),
                item_key: secret.item_key.clone(),
                server: secret.server.clone(),
                user: secret.user.clone(),
                sealed,
            },
        );
    }

    for item in &tab.items {
        let key = secret_key(&scope, &tab.id, &item.id, &item.key);
        match item.rdp.sealed_for_save().map_err(io::Error::other)? {
            Some(sealed) => {
                store.records.insert(
                    key,
                    TeamSecretRecord {
                        tab_id: tab.id.clone(),
                        item_id: item.id.clone(),
                        item_key: item.key.clone(),
                        server: item.rdp.server.clone(),
                        user: item.rdp.user.clone(),
                        sealed,
                    },
                );
            }
            None => {
                // Only an explicit clear for the same server/user removes a
                // record. A mismatch means the shared item changed and the
                // local secret is left alone.
                if store.records.get(&key).is_some_and(|record| {
                    record.server == item.rdp.server && record.user == item.rdp.user
                }) {
                    store.records.remove(&key);
                }
            }
        }
    }
    write_team_secret_store(&path, &store)
}

/// Removes this tab's local team secrets after the tab itself is deleted.
pub fn forget_team_secrets(tab: &Tab) -> io::Result<()> {
    if !tab.is_team() {
        return Ok(());
    }
    let path = secret_store_path(tab);
    let mut store = read_team_secret_store(&path)?;
    let scope = secret_scope(tab);
    let before = store.records.len();
    store.records.retain(|key, record| {
        if record.tab_id != tab.id {
            return true;
        }
        let parsed: Option<(String, String, String, String)> =
            serde_json::from_str(key).ok();
        !parsed.is_some_and(|(record_scope, record_tab, _, _)| {
            record_scope == scope && record_tab == tab.id
        })
    });
    if store.records.len() != before {
        write_team_secret_store(&path, &store)?;
    }
    Ok(())
}

fn local_cache_tab_key(path: &Path) -> Option<String> {
    let stem = path.file_stem()?.to_str()?;
    let rest = stem.strip_prefix(crate::team::TEAM_FILE_PREFIX)?;
    let (_, tab) = rest.split_once('_')?;
    Some(tab.to_lowercase())
}

/// `%APPDATA%\ScrollPocket2\FavoriteData` (or the portable `data` folder).
pub fn load_tabs() -> Vec<Tab> {
    load_tabs_from(&crate::config::data_dir().join("FavoriteData"))
}

/// One file's identity for change detection: path, length, modified.
pub type FileStamp = (PathBuf, u64, Option<SystemTime>);

fn stamp_of(path: &Path) -> FileStamp {
    match fs::metadata(path) {
        Ok(meta) => (path.to_path_buf(), meta.len(), meta.modified().ok()),
        Err(_) => (path.to_path_buf(), 0, None),
    }
}

/// The stamps of every file `load_tabs` + `load_team_tabs_from` would
/// read: personal YAML and order, and in team mode the local caches,
/// their shared copies, the shared files, the team order and the
/// secret store. Comparing signatures is a directory listing plus
/// stats, so reopening the tab need not re-read and re-parse every
/// YAML file; any external change (new, removed, resized or
/// rewritten file) changes the signature and reloads as before.
pub fn tabs_signature(
    team_enabled: bool,
    team_root: Option<&Path>,
    data_root: &Path,
) -> Vec<FileStamp> {
    let personal = data_root.join("FavoriteData");
    let mut paths: Vec<PathBuf> = Vec::new();
    if let Ok(entries) = fs::read_dir(&personal) {
        for path in entries.flatten().map(|entry| entry.path()) {
            let name = path.file_name().unwrap_or_default().to_string_lossy();
            let lower = name.to_ascii_lowercase();
            if path.is_file()
                && !lower.starts_with("team_")
                && (lower.ends_with(".yaml") || lower.ends_with(".yml"))
            {
                paths.push(path);
            }
        }
    }
    paths.push(personal.join("order.json"));
    if team_enabled {
        paths.push(personal.join("team-rdp-secrets.json"));
        let local = crate::team::discover_local_favorite_caches(data_root);
        if let Some(root) = team_root {
            for cache in &local {
                if let Some(shared) = crate::team::shared_path_for_local_cache(root, cache) {
                    paths.push(shared);
                }
            }
            paths.extend(crate::team::discover_favorite_files(root));
            paths.push(crate::team_sync::favorite_setting_file(root));
            paths.push(crate::team::favorite_dir(root).join("order.json"));
        }
        paths.extend(local);
        paths.push(crate::team::local_favorite_cache_dir(data_root).join("order.json"));
    }
    paths.sort();
    paths.dedup();
    paths.iter().map(|path| stamp_of(path)).collect()
}

/// Every item whose fields contain all words, in folder order.
pub fn matching_items(tab: &Tab, query: &str) -> Vec<usize> {
    tab.items
        .iter()
        .enumerate()
        .filter(|(_, item)| item_matches(item, query))
        .map(|(index, _)| index)
        .collect()
}

/// Case-insensitive, all whitespace-separated words, like the first
/// generation's search; an empty query matches everything.
pub fn name_matches(name: &str, query: &str) -> bool {
    let words: Vec<String> = query.split_whitespace().map(str::to_lowercase).collect();
    if words.is_empty() {
        return true;
    }
    let name = name.to_lowercase();
    words.iter().all(|word| name.contains(word))
}

/// The first generation searches name, path, folder, memo, arguments and the
/// remote-desktop server/user, not just the name.
pub fn item_matches(item: &Favorite, query: &str) -> bool {
    let words: Vec<String> = query
        .split(|c: char| c.is_whitespace() || c == '\u{3000}')
        .filter(|w| !w.is_empty())
        .map(str::to_lowercase)
        .collect();
    if words.is_empty() {
        return true;
    }
    let fields = [
        &item.name,
        &item.full_path,
        &item.folder,
        &item.memo,
        &item.args,
        &item.rdp.server,
        &item.rdp.user,
    ];
    words.iter().all(|word| {
        fields
            .iter()
            .any(|field| field.to_lowercase().contains(word.as_str()))
    })
}

/// `http`/`https` only, trimmed, like the first generation's URL helper.
pub fn normalize_url(value: &str) -> Option<String> {
    let value = value.trim();
    if value.is_empty() {
        return None;
    }
    let lower = value.to_ascii_lowercase();
    let rest = if lower.starts_with("https://") {
        &value[8..]
    } else if lower.starts_with("http://") {
        &value[7..]
    } else {
        return None;
    };
    let host = rest.split(['/', '?', '#']).next().unwrap_or("");
    if host.is_empty() || host.starts_with('.') || host.contains(char::is_whitespace) {
        return None;
    }
    Some(value.to_string())
}

/// The first `http(s)` URL in dropped text or HTML.
pub fn extract_url(text: &str) -> Option<String> {
    if let Some(url) = normalize_url(text) {
        return Some(url);
    }
    for part in text.split(|c: char| {
        c.is_whitespace() || matches!(c, '"' | '\'' | '<' | '>' | '[' | ']' | '(' | ')' | '{' | '}' | ',' | ';')
    }) {
        if let Some(url) = normalize_url(part) {
            return Some(url);
        }
    }
    // HTML often has href="https://…" with punctuation after it.
    let lower = text.to_ascii_lowercase();
    for scheme in ["https://", "http://"] {
        if let Some(at) = lower.find(scheme) {
            let candidate: String = text[at..]
                .chars()
                .take_while(|c| !c.is_whitespace() && !matches!(c, '"' | '\'' | '<' | '>' | ')' | '}' | ','))
                .collect();
            if let Some(url) = normalize_url(&candidate) {
                return Some(url);
            }
        }
    }
    None
}

/// A host name for a URL, or the URL itself.
pub fn url_name(url: &str) -> String {
    let Some(normalized) = normalize_url(url) else { return "URL".to_string() };
    let rest = normalized
        .strip_prefix("https://")
        .or_else(|| normalized.strip_prefix("http://"))
        .unwrap_or(&normalized);
    let host = rest.split(['/', '?', '#']).next().unwrap_or("");
    if host.is_empty() { normalized } else { host.to_string() }
}

/// A UUID-shaped identifier for a new tab, folder or item.
pub fn new_id() -> String {
    static COUNTER: AtomicU64 = AtomicU64::new(0);
    let count = COUNTER.fetch_add(1, Ordering::Relaxed);
    let now = SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default();
    let mut x = now.as_nanos() as u64 ^ ((std::process::id() as u64) << 32) ^ count.wrapping_mul(0x9E37_79B9_7F4A_7C15);
    let mut bytes = [0u8; 16];
    for byte in &mut bytes {
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        *byte = x as u8;
    }
    bytes[6] = (bytes[6] & 0x0F) | 0x40;
    bytes[8] = (bytes[8] & 0x3F) | 0x80;
    format!(
        "{:02x}{:02x}{:02x}{:02x}-{:02x}{:02x}-{:02x}{:02x}-{:02x}{:02x}-{:02x}{:02x}{:02x}{:02x}{:02x}{:02x}",
        bytes[0], bytes[1], bytes[2], bytes[3], bytes[4], bytes[5], bytes[6], bytes[7],
        bytes[8], bytes[9], bytes[10], bytes[11], bytes[12], bytes[13], bytes[14], bytes[15]
    )
}

// --- YAML, in the shape YamlDotNet writes it -----------------------------

#[derive(Clone, Debug, Deserialize)]
#[serde(untagged)]
enum RawChoice {
    Name(String),
    Number(i64),
}

#[derive(Clone, Copy, Debug, Default, Deserialize)]
#[serde(default)]
struct RawColor {
    #[serde(rename = "A")]
    a: Option<u8>,
    #[serde(rename = "R")]
    r: Option<u8>,
    #[serde(rename = "G")]
    g: Option<u8>,
    #[serde(rename = "B")]
    b: Option<u8>,
}

impl RawColor {
    fn rgba(self) -> Option<Rgba> {
        Some(Rgba(self.r?, self.g?, self.b?, self.a.unwrap_or(0xFF)))
    }
}

#[derive(Clone, Debug, Deserialize)]
#[serde(untagged)]
enum RawColorValue {
    Map(RawColor),
    Text(String),
}

impl RawColorValue {
    fn rgba(&self) -> Option<Rgba> {
        match self {
            RawColorValue::Map(color) => color.rgba(),
            RawColorValue::Text(text) => Rgba::parse(text),
        }
    }
}

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
struct RawFavorite {
    #[serde(rename = "ID")]
    id: Option<String>,
    #[serde(rename = "TabId")]
    tab_id: Option<String>,
    #[serde(rename = "Name")]
    name: Option<String>,
    #[serde(rename = "FontColor")]
    font_color: Option<RawColorValue>,
    #[serde(rename = "Folder")]
    folder: Option<String>,
    #[serde(rename = "FullPath")]
    full_path: Option<String>,
    #[serde(rename = "Kind")]
    kind: Option<RawChoice>,
    #[serde(rename = "DoubleClickKind")]
    double_click: Option<RawChoice>,
    #[serde(rename = "IconPath")]
    icon_path: Option<String>,
    #[serde(rename = "IsExcel")]
    is_excel: Option<bool>,
    #[serde(rename = "Args")]
    args: Option<String>,
    #[serde(rename = "Memo")]
    memo: Option<String>,
    #[serde(rename = "Exists")]
    exists: Option<bool>,
    #[serde(rename = "RemoteDesktopServer")]
    rdp_server: Option<String>,
    #[serde(rename = "RemoteDesktopUserName")]
    rdp_user: Option<String>,
    #[serde(rename = "RemoteDesktopPassword")]
    rdp_password: Option<String>,
    #[serde(rename = "RemoteDesktopWidth")]
    rdp_width: Option<i32>,
    #[serde(rename = "RemoteDesktopHeight")]
    rdp_height: Option<i32>,
    #[serde(rename = "RemoteDesktopUseMultimon")]
    rdp_multimon: Option<bool>,
    #[serde(rename = "RemoteDesktopCredentialDeleteWaitSeconds")]
    rdp_wait: Option<i32>,
}

fn choice_name(choice: &RawChoice) -> String {
    match choice {
        RawChoice::Name(name) => name.clone(),
        RawChoice::Number(n) => n.to_string(),
    }
}

impl RawFavorite {
    fn into_favorite(self, key: String, tab_id: &str, raw: Option<serde_yaml::Mapping>) -> Favorite {
        let kind = match self.kind {
            Some(RawChoice::Name(name)) => Kind::from_name(&name).unwrap_or(Kind::Null),
            Some(RawChoice::Number(n)) => match n {
                0 => Kind::Dir,
                1 => Kind::File,
                2 => Kind::Command,
                3 => Kind::RemoteDesktop,
                5 => Kind::Url,
                _ => Kind::Null,
            },
            None => Kind::Dir,
        };
        let double_click = match self.double_click {
            Some(RawChoice::Name(name)) => DoubleClickKind::from_name(&name).unwrap_or(DoubleClickKind::Open),
            Some(RawChoice::Number(n)) => match n {
                1 => DoubleClickKind::ReadOnlyOpen,
                2 => DoubleClickKind::CopyOpen,
                3 => DoubleClickKind::Null,
                _ => DoubleClickKind::Open,
            },
            None => DoubleClickKind::Open,
        };
        Favorite {
            id: self.id.filter(|id| !id.is_empty()).unwrap_or_else(|| key.clone()),
            tab_id: self.tab_id.unwrap_or_else(|| tab_id.to_string()),
            name: self.name.unwrap_or_default(),
            font_color: self.font_color.as_ref().and_then(RawColorValue::rgba),
            folder: self.folder.unwrap_or_default(),
            full_path: self.full_path.unwrap_or_default(),
            kind,
            double_click,
            icon_path: self.icon_path.unwrap_or_default(),
            is_excel: self.is_excel.unwrap_or(false),
            args: self.args.unwrap_or_default(),
            memo: self.memo.unwrap_or_default(),
            exists: self.exists.unwrap_or(true),
            rdp: {
                let mut rdp = Rdp::from_stored(self.rdp_password.unwrap_or_default());
                rdp.server = self.rdp_server.unwrap_or_default();
                rdp.user = self.rdp_user.unwrap_or_default();
                rdp.width = self.rdp_width.unwrap_or(0);
                rdp.height = self.rdp_height.unwrap_or(0);
                rdp.multimon = self.rdp_multimon.unwrap_or(false);
                rdp.credential_delete_wait_seconds = self.rdp_wait.unwrap_or(10);
                rdp
            },
            folder_id: String::new(),
            folder_name: String::new(),
            key,
            raw,
        }
    }
}

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
struct RawTreeItem {
    #[serde(rename = "ID")]
    id: Option<String>,
    #[serde(rename = "Name")]
    name: Option<String>,
    #[serde(rename = "Icon")]
    icon: Option<RawChoice>,
    #[serde(rename = "FontColor")]
    font_color: Option<RawColorValue>,
    #[serde(rename = "IsExpanded")]
    is_expanded: Option<bool>,
    #[serde(rename = "Children")]
    children: Option<serde_yaml::Mapping>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
struct RawTab {
    #[serde(rename = "ID")]
    id: Option<String>,
    #[serde(rename = "TabName")]
    tab_name: Option<String>,
    #[serde(rename = "Password")]
    password: Option<String>,
    #[serde(rename = "TreeList")]
    tree_list: Option<serde_yaml::Mapping>,
    #[serde(rename = "DataDic")]
    data_dic: Option<serde_yaml::Mapping>,
}

/// `from_value` is strict about a number where a string is expected, while
/// YamlDotNet writes such names as plain scalars and reads them back. If the
/// direct conversion fails, go through YAML text once, which coerces them.
fn from_yaml_value<T: DeserializeOwned>(value: serde_yaml::Value) -> Option<T> {
    match serde_yaml::from_value(value.clone()) {
        Ok(parsed) => Some(parsed),
        Err(_) => serde_yaml::from_str(&serde_yaml::to_string(&value).ok()?).ok(),
    }
}

fn raw_entries<T: DeserializeOwned>(
    map: Option<&serde_yaml::Mapping>,
) -> Vec<(String, T, Option<serde_yaml::Mapping>)> {
    let Some(map) = map else { return Vec::new() };
    map.iter()
        .filter_map(|(key, value)| {
            let key = key.as_str()?.to_string();
            let raw = value.as_mapping().cloned();
            let value = from_yaml_value(value.clone())?;
            Some((key, value, raw))
        })
        .collect()
}

fn data_entries(
    map: Option<&serde_yaml::Mapping>,
) -> Vec<(String, Vec<(String, RawFavorite, Option<serde_yaml::Mapping>)>)> {
    let Some(map) = map else { return Vec::new() };
    map.iter()
        .filter_map(|(key, value)| {
            let key = key.as_str()?.to_string();
            let items = raw_entries::<RawFavorite>(value.as_mapping()).into_iter().collect();
            Some((key, items))
        })
        .collect()
}

fn build_folder(
    key: String,
    raw: RawTreeItem,
    raw_map: Option<serde_yaml::Mapping>,
    by_folder: &HashMap<String, Vec<usize>>,
    tab: &mut Tab,
) -> Folder {
    let id = raw.id.filter(|id| !id.is_empty()).unwrap_or_else(|| key.clone());
    let name = raw.name.unwrap_or_default();
    let icon = raw.icon.as_ref().map(choice_name).unwrap_or_default();
    let mut folder = Folder {
        id: id.clone(),
        name: name.clone(),
        color: raw.font_color.as_ref().and_then(RawColorValue::rgba),
        expanded: raw.is_expanded.unwrap_or(true),
        children: Vec::new(),
        items: by_folder.get(&id.to_ascii_lowercase()).cloned().unwrap_or_default(),
        icon,
        key,
        raw: raw_map,
        had_data: by_folder.contains_key(&id.to_ascii_lowercase()),
    };
    for (child_key, child, child_raw) in raw_entries::<RawTreeItem>(raw.children.as_ref()) {
        folder.children.push(build_folder(child_key, child, child_raw, by_folder, tab));
    }
    for &index in &folder.items {
        if let Some(item) = tab.items.get_mut(index) {
            item.folder_id = id.clone();
            item.folder_name = name.clone();
        }
    }
    folder
}

impl RawTab {
    fn into_tab(self, file_name: &str, raw: Option<serde_yaml::Mapping>) -> Tab {
        let stem = Path::new(file_name)
            .file_stem()
            .unwrap_or_default()
            .to_string_lossy()
            .into_owned();
        let id = self.id.filter(|id| !id.is_empty()).unwrap_or_else(|| stem.clone());
        let mut tab = Tab {
            id: id.clone(),
            name: self.tab_name.unwrap_or_default(),
            file_name: file_name.to_string(),
            roots: Vec::new(),
            items: Vec::new(),
            // The legacy tab password is discarded here; its mere presence
            // marks the file for a sanitising rewrite.
            needs_secret_migration: self.password.is_some(),
            has_yaml_secret: false,
            yaml_secrets: Vec::new(),
            secret_store: None,
            secret_scope: String::new(),
            source: None,
            origin: TabOrigin::Personal,
            raw,
            known_folders: HashSet::new(),
            known_items: HashSet::new(),
            shared_baseline: SharedBaseline::Unknown,
        };

        let mut by_folder: HashMap<String, Vec<usize>> = HashMap::new();
        for (folder_key, items) in data_entries(self.data_dic.as_ref()) {
            for (item_key, raw, raw_map) in items {
                if let Some(stored) = raw.rdp_password.clone().filter(|s| !s.is_empty()) {
                    tab.has_yaml_secret = true;
                    if !crate::clipboard::secret::is_sealed(&stored) {
                        tab.needs_secret_migration = true;
                    }
                    tab.yaml_secrets.push(YamlSecret {
                        item_id: raw
                            .id
                            .clone()
                            .filter(|id| !id.is_empty())
                            .unwrap_or_else(|| item_key.clone()),
                        item_key: item_key.clone(),
                        server: raw.rdp_server.clone().unwrap_or_default(),
                        user: raw.rdp_user.clone().unwrap_or_default(),
                        stored,
                    });
                }
                let index = tab.items.len();
                tab.items.push(raw.into_favorite(item_key, &id, raw_map));
                by_folder.entry(folder_key.to_ascii_lowercase()).or_default().push(index);
            }
        }
        let mut roots = Vec::new();
        for (key, raw, raw_map) in raw_entries::<RawTreeItem>(self.tree_list.as_ref()) {
            roots.push(build_folder(key, raw, raw_map, &by_folder, &mut tab));
        }
        tab.roots = roots;
        for folder in &tab.roots {
            let mut ids = HashSet::new();
            collect_folder_ids(folder, &mut ids);
            tab.known_folders.extend(ids.into_iter().map(|id| id.to_ascii_lowercase()));
        }
        for item in &tab.items {
            tab.known_items.insert(item.id.clone());
            tab.known_items.insert(item.key.clone());
        }
        tab
    }
}

// --- writing --------------------------------------------------------------

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum YamlDestination {
    /// A personal favourite file: RDP secrets are DPAPI ciphertext.
    Personal,
    /// A team file, shared or local cache: no RDP secret at all.
    Team,
}

fn value_key(key: &str) -> serde_yaml::Value {
    serde_yaml::Value::String(key.to_string())
}

fn put(map: &mut serde_yaml::Mapping, key: &str, value: serde_yaml::Value) {
    map.insert(value_key(key), value);
}

fn put_string(map: &mut serde_yaml::Mapping, key: &str, value: &str) {
    put(map, key, serde_yaml::Value::String(value.to_string()));
}

fn put_bool(map: &mut serde_yaml::Mapping, key: &str, value: bool) {
    put(map, key, serde_yaml::Value::Bool(value));
}

fn put_int(map: &mut serde_yaml::Mapping, key: &str, value: i64) {
    put(map, key, serde_yaml::Value::Number(value.into()));
}

/// Removes legacy tab passwords anywhere in preserved YAML and makes every
/// preserved RDP password safe for `destination`. Unknown fields otherwise
/// survive untouched.
fn sanitize_secret_value(
    value: &mut serde_yaml::Value,
    destination: YamlDestination,
) -> Result<(), String> {
    match value {
        serde_yaml::Value::Mapping(map) => {
            // shift_remove, not remove: unknown fields keep their order.
            map.shift_remove(&value_key("Password"));
            for (key, value) in map.iter_mut() {
                if key.as_str() == Some("RemoteDesktopPassword") {
                    let stored = value.as_str().unwrap_or_default().to_string();
                    let safe = match destination {
                        YamlDestination::Team => String::new(),
                        YamlDestination::Personal
                            if stored.is_empty()
                                || crate::clipboard::secret::is_sealed(&stored) =>
                        {
                            stored
                        }
                        YamlDestination::Personal => {
                            crate::clipboard::secret::seal(&stored).ok_or_else(|| {
                                "could not encrypt the remote desktop password".to_string()
                            })?
                        }
                    };
                    *value = serde_yaml::Value::String(safe);
                } else {
                    sanitize_secret_value(value, destination)?;
                }
            }
            Ok(())
        }
        serde_yaml::Value::Sequence(items) => {
            for item in items {
                sanitize_secret_value(item, destination)?;
            }
            Ok(())
        }
        _ => Ok(()),
    }
}

fn sanitized_mapping(
    map: Option<serde_yaml::Mapping>,
    destination: YamlDestination,
) -> Result<serde_yaml::Mapping, String> {
    let mut value = serde_yaml::Value::Mapping(map.unwrap_or_default());
    sanitize_secret_value(&mut value, destination)?;
    Ok(value.as_mapping().cloned().unwrap_or_default())
}

fn put_color(map: &mut serde_yaml::Mapping, key: &str, color: Option<Rgba>) {
    match color {
        None => {
            map.remove(&value_key(key));
        }
        Some(Rgba(r, g, b, a)) => {
            let mut color_map = map
                .get(&value_key(key))
                .and_then(serde_yaml::Value::as_mapping)
                .cloned()
                .unwrap_or_default();
            put_int(&mut color_map, "A", a as i64);
            put_int(&mut color_map, "R", r as i64);
            put_int(&mut color_map, "G", g as i64);
            put_int(&mut color_map, "B", b as i64);
            // Keep the extended channels the first generation can write,
            // and keep them consistent with the ARGB value.
            fn linear(c: u8) -> f64 {
                let s = c as f64 / 255.0;
                if s <= 0.04045 { s / 12.92 } else { ((s + 0.055) / 1.055).powf(2.4) }
            }
            for (name, value) in [
                ("ScA", a as f64 / 255.0),
                ("ScR", linear(r)),
                ("ScG", linear(g)),
                ("ScB", linear(b)),
            ] {
                if color_map.contains_key(&value_key(name)) {
                    if let Ok(value) = serde_yaml::to_value(value) {
                        put(&mut color_map, name, value);
                    }
                }
            }
            put(map, key, serde_yaml::Value::Mapping(color_map));
        }
    }
}

fn write_item(
    item: &Favorite,
    folder_id: &str,
    key: &str,
    destination: YamlDestination,
) -> Result<serde_yaml::Mapping, String> {
    let mut map = sanitized_mapping(item.raw.clone(), destination)?;
    put_string(&mut map, "ID", if item.id.is_empty() { key } else { &item.id });
    put_string(&mut map, "TabId", folder_id);
    put_string(&mut map, "Name", &item.name);
    put_color(&mut map, "FontColor", item.font_color);
    put_string(&mut map, "Folder", &item.folder);
    put_string(&mut map, "FullPath", &item.full_path);
    put_string(&mut map, "Kind", item.kind.as_name());
    put_string(&mut map, "DoubleClickKind", item.double_click.as_name());
    put_string(&mut map, "IconPath", &item.icon_path);
    put_bool(&mut map, "IsExcel", item.is_excel);
    put_string(&mut map, "Args", &item.args);
    put_string(&mut map, "Memo", &item.memo);
    put_bool(&mut map, "Exists", item.exists);
    put_string(&mut map, "RemoteDesktopServer", &item.rdp.server);
    put_string(&mut map, "RemoteDesktopUserName", &item.rdp.user);
    let stored_password = match destination {
        YamlDestination::Personal => item.rdp.sealed_for_save()?.unwrap_or_default(),
        YamlDestination::Team => String::new(),
    };
    put_string(&mut map, "RemoteDesktopPassword", &stored_password);
    put_int(&mut map, "RemoteDesktopWidth", item.rdp.width as i64);
    put_int(&mut map, "RemoteDesktopHeight", item.rdp.height as i64);
    put_bool(&mut map, "RemoteDesktopUseMultimon", item.rdp.multimon);
    put_int(
        &mut map,
        "RemoteDesktopCredentialDeleteWaitSeconds",
        item.rdp.credential_delete_wait_seconds as i64,
    );
    Ok(map)
}

fn write_folder(
    folder: &Folder,
    destination: YamlDestination,
) -> Result<serde_yaml::Mapping, String> {
    let mut map = sanitized_mapping(folder.raw.clone(), destination)?;
    let is_new = folder.raw.is_none();
    put_string(&mut map, "ID", &folder.id);
    put_string(&mut map, "Name", &folder.name);
    if !folder.icon.is_empty() || (is_new && !map.contains_key(&value_key("Icon"))) {
        put_string(&mut map, "Icon", if folder.icon.is_empty() { "RegularFolder" } else { &folder.icon });
    }
    put_color(&mut map, "FontColor", folder.color);
    put_bool(&mut map, "IsExpanded", folder.expanded);
    if is_new && !map.contains_key(&value_key("Parent")) {
        put(&mut map, "Parent", serde_yaml::Value::Null);
    }
    let mut children = serde_yaml::Mapping::new();
    for child in &folder.children {
        let key = if child.key.is_empty() { child.id.clone() } else { child.key.clone() };
        children.insert(
            value_key(&key),
            serde_yaml::Value::Mapping(write_folder(child, destination)?),
        );
    }
    put(&mut map, "Children", serde_yaml::Value::Mapping(children));
    Ok(map)
}

fn raw_data(tab: &Tab) -> serde_yaml::Mapping {
    tab.raw
        .as_ref()
        .and_then(|raw| raw.get(&value_key("DataDic")))
        .and_then(serde_yaml::Value::as_mapping)
        .cloned()
        .unwrap_or_default()
}

fn raw_items_for(data: &serde_yaml::Mapping, folder_key: &str) -> Option<serde_yaml::Mapping> {
    data.get(&value_key(folder_key))
        .and_then(serde_yaml::Value::as_mapping)
        .cloned()
}

fn write_items_in_folder(
    tab: &Tab,
    folder: &Folder,
    raw_items: Option<serde_yaml::Mapping>,
    destination: YamlDestination,
) -> Result<serde_yaml::Mapping, String> {
    let mut out = serde_yaml::Mapping::new();
    let mut written = HashSet::new();
    for &index in &folder.items {
        let Some(item) = tab.items.get(index) else {
            continue;
        };
        let key = if item.key.is_empty() { item.id.clone() } else { item.key.clone() };
        out.insert(
            value_key(&key),
            serde_yaml::Value::Mapping(write_item(item, &folder.id, &key, destination)?),
        );
        written.insert(key);
    }
    // Items this version does not know about (no folder, or a stale key)
    // stay in the file, with any secret made safe for the destination.
    if let Some(raw_items) = raw_items {
        for (key, mut value) in raw_items {
            if key.as_str().is_some_and(|k| written.contains(k) || tab.known_items.contains(k)) {
                continue;
            }
            sanitize_secret_value(&mut value, destination)?;
            out.insert(key, value);
        }
    }
    Ok(out)
}

/// The personal YAML for `tab`, keeping every unknown field of the parsed
/// file. Team tabs use the sanitised form in `Tab::save`.
pub fn tab_to_yaml(tab: &Tab) -> Result<String, String> {
    tab_to_yaml_for(tab, YamlDestination::Personal)
}

fn tab_to_yaml_for(tab: &Tab, destination: YamlDestination) -> Result<String, String> {
    let mut root = tab.raw.clone().unwrap_or_default();
    let new = tab.raw.is_none();
    root.shift_remove(&value_key("Password"));
    // Preserved fields outside the rebuilt tree/data are sanitised too.
    for (key, value) in root.iter_mut() {
        if !matches!(key.as_str(), Some("TreeList" | "DataDic")) {
            sanitize_secret_value(value, destination)?;
        }
    }
    put_string(&mut root, "ID", &tab.id);
    put_string(&mut root, "TabName", &tab.name);
    if new {
        put_string(&mut root, "Location", "");
        put_string(&mut root, "ServerLocation", "");
        put(&mut root, "LastWriteTime", serde_yaml::Value::Null);
    }

    let mut tree = serde_yaml::Mapping::new();
    for folder in &tab.roots {
        let key = if folder.key.is_empty() { folder.id.clone() } else { folder.key.clone() };
        tree.insert(
            value_key(&key),
            serde_yaml::Value::Mapping(write_folder(folder, destination)?),
        );
    }
    put(&mut root, "TreeList", serde_yaml::Value::Mapping(tree));

    let raw_data = raw_data(tab);
    let mut data = serde_yaml::Mapping::new();
    let mut folders_by_id = HashMap::new();
    fn collect<'a>(folder: &'a Folder, out: &mut HashMap<String, &'a Folder>) {
        out.insert(folder.id.to_ascii_lowercase(), folder);
        for child in &folder.children {
            collect(child, out);
        }
    }
    for folder in &tab.roots {
        collect(folder, &mut folders_by_id);
    }

    // Keep the old DataDic key order, then append folders that are new.
    for (key, raw_value) in &raw_data {
        let Some(key_text) = key.as_str() else { continue };
        let Some(folder) = folders_by_id.get(&key_text.to_ascii_lowercase()) else {
            // A folder that was in the file but is gone now stays gone; a
            // DataDic key this version never knew is kept, sanitised.
            if !tab.known_folders.contains(&key_text.to_ascii_lowercase()) {
                let mut value = raw_value.clone();
                sanitize_secret_value(&mut value, destination)?;
                data.insert(key.clone(), value);
            }
            continue;
        };
        let raw_items = raw_items_for(&raw_data, key_text);
        data.insert(
            key.clone(),
            serde_yaml::Value::Mapping(write_items_in_folder(
                tab,
                folder,
                raw_items,
                destination,
            )?),
        );
    }
    fn append_new_folders(
        tab: &Tab,
        folder: &Folder,
        data: &mut serde_yaml::Mapping,
        raw_data: &serde_yaml::Mapping,
        destination: YamlDestination,
    ) -> Result<(), String> {
        if !raw_data.contains_key(&value_key(&folder.id)) && (folder.raw.is_none() || folder.had_data || !folder.items.is_empty()) {
            let raw_items = raw_items_for(raw_data, &folder.id);
            data.insert(
                value_key(&folder.id),
                serde_yaml::Value::Mapping(write_items_in_folder(
                    tab,
                    folder,
                    raw_items,
                    destination,
                )?),
            );
        }
        for child in &folder.children {
            append_new_folders(tab, child, data, raw_data, destination)?;
        }
        Ok(())
    }
    for folder in &tab.roots {
        append_new_folders(tab, folder, &mut data, &raw_data, destination)?;
    }
    put(&mut root, "DataDic", serde_yaml::Value::Mapping(data));

    serde_yaml::to_string(&serde_yaml::Value::Mapping(root)).map_err(|e| e.to_string())
}

/// Writes a personal `tab` to `path` atomically, after putting a sanitised
/// copy of the previous file into `Backups`.
pub fn save_tab_to(path: &Path, tab: &Tab) -> io::Result<Option<PathBuf>> {
    let yaml = tab_to_yaml(tab).map_err(io::Error::other)?;
    save_tab_bytes_to(path, yaml.as_bytes(), YamlDestination::Personal)
}

fn save_tab_bytes_to(
    path: &Path,
    bytes: &[u8],
    destination: YamlDestination,
) -> io::Result<Option<PathBuf>> {
    let backup = if path.exists() {
        Some(backup_tab_file_for(path, destination)?)
    } else {
        None
    };
    if let Some(dir) = path.parent() {
        fs::create_dir_all(dir)?;
    }
    atomic_write(path, bytes)?;
    Ok(backup)
}

/// `Ok(true)` when the shared file already holds `new_bytes`. Any other
/// difference from the loaded baseline is a conflict and nothing is written.
fn check_shared_current(
    path: &Path,
    baseline: &SharedBaseline,
    new_bytes: &[u8],
) -> io::Result<bool> {
    if matches!(baseline, SharedBaseline::Unknown) {
        return Err(io::Error::other(
            "the shared favourite could not be read, so it will not be overwritten",
        ));
    }
    let current = file_state(path)?;
    if current == SharedBaseline::Present(new_bytes.to_vec()) {
        return Ok(true);
    }
    if &current != baseline {
        return Err(io::Error::new(
            io::ErrorKind::AlreadyExists,
            "the shared favourite changed on the file server; reopen the tab before saving",
        ));
    }
    Ok(false)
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

/// A short-lived lock beside a shared favourite file. It only serialises
/// ScrollPocket2 saves; the baseline check above also catches writers that
/// do not take the lock, as long as they finished before the check.
struct SharedFileLock {
    path: PathBuf,
    token: String,
}

impl SharedFileLock {
    fn acquire(target: &Path) -> io::Result<SharedFileLock> {
        let dir = target.parent().unwrap_or_else(|| Path::new("."));
        fs::create_dir_all(dir)?;
        let name = target.file_name().unwrap_or_default().to_string_lossy();
        let path = dir.join(format!(".{name}.scrollpocket2.lock"));
        let token = unique_suffix();
        let deadline = Instant::now() + Duration::from_secs(2);
        loop {
            match fs::OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(&path)
            {
                Ok(mut file) => {
                    if let Err(e) = file.write_all(token.as_bytes()) {
                        drop(file);
                        let _ = fs::remove_file(&path);
                        return Err(e);
                    }
                    return Ok(SharedFileLock { path, token });
                }
                Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {
                    let stale = modified_at(&path).is_some_and(|at| {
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
                            "the shared favourite is being saved by someone else",
                        ));
                    }
                    std::thread::sleep(Duration::from_millis(25));
                }
                Err(e) => return Err(e),
            }
        }
    }
}

impl Drop for SharedFileLock {
    fn drop(&mut self) {
        if fs::read_to_string(&self.path).is_ok_and(|text| text == self.token) {
            let _ = fs::remove_file(&self.path);
        }
    }
}

/// The `Backups` copy of a favourite file. It is sanitised for its
/// destination, so a migration backup never keeps a plaintext secret.
pub fn backup_tab_file(path: &Path) -> io::Result<PathBuf> {
    let destination = if path
        .file_name()
        .unwrap_or_default()
        .to_string_lossy()
        .to_ascii_lowercase()
        .starts_with(crate::team::TEAM_FILE_PREFIX)
    {
        YamlDestination::Team
    } else {
        YamlDestination::Personal
    };
    backup_tab_file_for(path, destination)
}

fn backup_tab_file_for(path: &Path, destination: YamlDestination) -> io::Result<PathBuf> {
    let dir = path.parent().unwrap_or_else(|| Path::new(".")).join("Backups");
    fs::create_dir_all(&dir)?;
    let name = path.file_name().unwrap_or_default().to_string_lossy();
    let backup = dir.join(format!("{name}.{}.{}.bak", stamp(), unique_suffix()));
    let bytes = fs::read(path)?;
    let text = std::str::from_utf8(&bytes).unwrap_or_default();
    match serde_yaml::from_str::<serde_yaml::Value>(text.strip_prefix('\u{feff}').unwrap_or(text)) {
        Ok(mut value) => {
            sanitize_secret_value(&mut value, destination).map_err(io::Error::other)?;
            let yaml = serde_yaml::to_string(&value).map_err(io::Error::other)?;
            atomic_write(&backup, yaml.as_bytes())?;
        }
        Err(_) => {
            if bytes
                .windows(b"Password".len())
                .any(|window| window.eq_ignore_ascii_case(b"Password"))
            {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidData,
                    "the previous favourite file cannot be backed up without keeping a password",
                ));
            }
            atomic_write(&backup, &bytes)?;
        }
    }
    Ok(backup)
}

fn stamp() -> String {
    chrono::Local::now().format("%Y%m%d_%H%M%S_%3f").to_string()
}

/// Whole file or nothing: a uniquely named temporary file is written on the
/// same volume, then moved over the destination.
pub fn atomic_write(path: &Path, bytes: &[u8]) -> io::Result<()> {
    let dir = path.parent().unwrap_or_else(|| Path::new("."));
    fs::create_dir_all(dir)?;
    let name = path.file_name().unwrap_or_default().to_string_lossy();
    let mut tmp = PathBuf::new();
    let mut file = None;
    for _ in 0..16 {
        tmp = dir.join(format!(".{name}.{}.tmp", unique_suffix()));
        match fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&tmp)
        {
            Ok(opened) => {
                file = Some(opened);
                break;
            }
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(e),
        }
    }
    let Some(mut file) = file else {
        return Err(io::Error::new(
            io::ErrorKind::AlreadyExists,
            "could not create a unique temporary file",
        ));
    };
    let written = file.write_all(bytes).and_then(|()| file.sync_all());
    drop(file);
    if let Err(e) = written {
        let _ = fs::remove_file(&tmp);
        return Err(e);
    }
    #[cfg(windows)]
    {
        use windows::Win32::Storage::FileSystem::{
            MOVEFILE_REPLACE_EXISTING, MOVEFILE_WRITE_THROUGH, MoveFileExW,
        };
        use windows::core::HSTRING;
        let from = HSTRING::from(tmp.as_os_str());
        let to = HSTRING::from(path.as_os_str());
        if let Err(e) = unsafe {
            MoveFileExW(
                &from,
                &to,
                MOVEFILE_REPLACE_EXISTING | MOVEFILE_WRITE_THROUGH,
            )
        } {
            let _ = fs::remove_file(&tmp);
            return Err(io::Error::other(e.to_string()));
        }
        Ok(())
    }
    #[cfg(not(windows))]
    {
        fs::rename(&tmp, path).map_err(|e| {
            let _ = fs::remove_file(&tmp);
            e
        })
    }
}

/// Tab order, in `FavoriteData\order.json`. File names, not ids, because a
/// file may be renamed by hand.
pub fn load_order(dir: &Path) -> Vec<String> {
    let Ok(bytes) = fs::read(dir.join("order.json")) else {
        return Vec::new();
    };
    serde_json::from_slice(&bytes).unwrap_or_default()
}

pub fn save_order_to(dir: &Path, tabs: &[Tab]) -> io::Result<()> {
    let names: Vec<&str> = tabs.iter().map(|tab| tab.file_name.as_str()).collect();
    let json = serde_json::to_vec_pretty(&names).map_err(io::Error::other)?;
    atomic_write(&dir.join("order.json"), &json)
}

pub fn create_tab_in(dir: &Path, name: &str) -> io::Result<Tab> {
    let mut tab = Tab::new(name);
    let path = dir.join(&tab.file_name);
    tab.source = Some(path.clone());
    save_tab_to(&path, &tab)?;
    Ok(tab)
}

/// A new shared team tab. `dir` is where its YAML lives, `root` the team
/// folder for the UI, and `shared` the copy to keep in step when `dir` is a
/// local cache.
pub fn create_team_tab_in(
    dir: &Path,
    root: &Path,
    shared_dir: Option<PathBuf>,
    secret_store: PathBuf,
    name: &str,
) -> io::Result<Tab> {
    let mut tab = Tab::new(name);
    tab.file_name = format!("{}{}.yaml", crate::team::TEAM_FILE_PREFIX, tab.id);
    let shared = shared_dir.map(|dir| dir.join(&tab.file_name));
    tab.origin = TabOrigin::Team { root: root.to_path_buf(), shared };
    tab.secret_store = Some(secret_store);
    tab.secret_scope = crate::team::team_id(root).unwrap_or_else(|| normalized_scope(root));
    let path = dir.join(&tab.file_name);
    tab.source = Some(path);
    tab.shared_baseline = SharedBaseline::Missing;
    tab.save()?;
    Ok(tab)
}

pub fn delete_tab_file(path: &Path) -> io::Result<Option<PathBuf>> {
    delete_tab_file_for(path, false)
}

pub fn delete_tab_file_for(path: &Path, team: bool) -> io::Result<Option<PathBuf>> {
    if !path.exists() {
        return Ok(None);
    }
    let destination = if team {
        YamlDestination::Team
    } else {
        YamlDestination::Personal
    };
    let backup = backup_tab_file_for(path, destination)?;
    fs::remove_file(path)?;
    Ok(Some(backup))
}

#[cfg(test)]
mod tests {
    use super::*;

    const SYNTHETIC: &str = r#"ID: 11111111-1111-1111-1111-111111111111
TabName: 基本
TreeList:
  folder-a:
    ID: folder-a
    Name: Work
    FontColor:
      ColorContext:
      A: 255
      R: 17
      G: 34
      B: 51
    IsExpanded: true
    Children:
      folder-b:
        ID: folder-b
        Name: Nested
        IsExpanded: false
        Children: {}
  folder-empty:
    ID: folder-empty
    Name: Empty
    IsExpanded: true
    Children: {}
DataDic:
  folder-a:
    item-dir:
      ID: item-dir
      TabId: folder-a
      Name: Projects
      FontColor:
        A: 255
        R: 255
        G: 128
        B: 0
      Folder: C:\Work
      FullPath: C:\Work
      Kind: Dir
      DoubleClickKind: Open
      IconPath: ''
      IsExcel: false
      Args: ''
      Memo: ''
      Exists: true
    item-url:
      ID: item-url
      TabId: folder-a
      Name: Site
      FullPath: https://example.com/
      Kind: Url
      DoubleClickKind: Open
      Exists: true
  folder-b:
    item-rdp:
      ID: item-rdp
      TabId: folder-b
      Name: Desktop
      FullPath: ''
      Kind: RemoteDesktop
      DoubleClickKind: Open
      Exists: true
      RemoteDesktopServer: server.example.com
      RemoteDesktopUserName: user
      RemoteDesktopPassword: synthetic-password
      RemoteDesktopWidth: 1280
      RemoteDesktopHeight: 720
      RemoteDesktopUseMultimon: false
      RemoteDesktopCredentialDeleteWaitSeconds: 3
    item-missing:
      ID: item-missing
      TabId: folder-b
      Name: Gone
      FullPath: D:\gone.txt
      Kind: File
      DoubleClickKind: CopyOpen
      Exists: false
"#;

    fn synthetic() -> Tab {
        parse_tab(SYNTHETIC, "11111111-1111-1111-1111-111111111111.yaml").unwrap()
    }

    fn find<'a>(folder: &'a Folder, id: &str) -> Option<&'a Folder> {
        if folder.id == id {
            return Some(folder);
        }
        folder.children.iter().find_map(|child| find(child, id))
    }

    #[test]
    fn parses_first_generation_tree_items_and_kinds() {
        let tab = synthetic();
        assert_eq!(tab.id, "11111111-1111-1111-1111-111111111111");
        assert_eq!(tab.name, "基本");
        assert_eq!(tab.roots.len(), 2);
        let work = &tab.roots[0];
        assert_eq!(work.name, "Work");
        assert_eq!(work.color, Some(Rgba(17, 34, 51, 255)));
        assert!(work.expanded);
        assert_eq!(work.items.len(), 2);
        assert_eq!(work.children.len(), 1);
        assert_eq!(work.children[0].name, "Nested");
        assert!(!work.children[0].expanded);
        assert_eq!(work.children[0].items.len(), 2);
        assert!(find(work, "folder-b").is_some());

        let dir = &tab.items[work.items[0]];
        assert_eq!(dir.name, "Projects");
        assert_eq!(dir.kind, Kind::Dir);
        assert_eq!(dir.font_color, Some(Rgba(255, 128, 0, 255)));
        assert_eq!(dir.folder_name, "Work");
        assert!(!dir.is_missing());

        let url = &tab.items[work.items[1]];
        assert_eq!(url.kind, Kind::Url);
        assert_eq!(url.full_path, "https://example.com/");
        assert!(!url.is_missing(), "a URL has no path to be missing");

        let rdp = &tab.items[work.children[0].items[0]];
        assert_eq!(rdp.kind, Kind::RemoteDesktop);
        assert_eq!(rdp.rdp.server, "server.example.com");
        assert_eq!(rdp.rdp.user, "user");
        assert_eq!(rdp.rdp.password(), "synthetic-password");
        assert!(rdp.rdp.has_credential());
        assert_eq!((rdp.rdp.width, rdp.rdp.height), (1280, 720));

        let missing = &tab.items[work.children[0].items[1]];
        assert_eq!(missing.kind, Kind::File);
        assert!(missing.is_missing());
        assert!(missing.is_missing_with(true));
        assert!(missing.is_missing_with(false));
        assert!(!dir.is_missing_with(true));
        assert!(dir.is_missing_with(false));
    }

    #[test]
    fn search_filters_names_across_the_current_tab() {
        let tab = synthetic();
        let names = |query: &str| {
            matching_items(&tab, query)
                .into_iter()
                .map(|i| tab.items[i].name.as_str())
                .collect::<Vec<_>>()
        };
        assert_eq!(names(""), ["Projects", "Site", "Desktop", "Gone"]);
        assert_eq!(names("site"), ["Site"]);
        assert_eq!(names("DESK"), ["Desktop"]);
        // The path and memo are searched too, so Site matches "o" in .com.
        assert_eq!(names("o"), ["Projects", "Site", "Desktop", "Gone"]);
        assert_eq!(names("projects gone"), Vec::<&str>::new());
        assert!(name_matches("Report final", "report FIN"));
        assert!(!name_matches("Report final", "report other"));
        assert_eq!(names("server.example.com"), ["Desktop"]);
        assert_eq!(names("D:\\gone"), ["Gone"]);
    }

    #[test]
    fn first_generation_enum_names_are_understood() {
        for (name, kind) in [
            ("Dir", Kind::Dir),
            ("File", Kind::File),
            ("Command", Kind::Command),
            ("RemoteDesktop", Kind::RemoteDesktop),
            ("Null", Kind::Null),
            ("Url", Kind::Url),
        ] {
            assert_eq!(Kind::from_name(name), Some(kind), "{name}");
        }
        for (name, kind) in [
            ("Open", DoubleClickKind::Open),
            ("ReadOnlyOpen", DoubleClickKind::ReadOnlyOpen),
            ("CopyOpen", DoubleClickKind::CopyOpen),
            ("Null", DoubleClickKind::Null),
        ] {
            assert_eq!(DoubleClickKind::from_name(name), Some(kind), "{name}");
        }
        assert_eq!(Kind::from_name("something-new"), None);
        assert_eq!(DoubleClickKind::from_name(""), None);
        assert_eq!(Kind::from_name(Kind::Url.as_name()), Some(Kind::Url));
    }

    #[test]
    fn a_utf8_bom_from_the_first_generation_is_accepted() {
        let text = format!("\u{feff}{SYNTHETIC}");
        let tab = parse_tab(&text, "bom.yaml").unwrap();
        assert_eq!(tab.name, "基本");
        assert_eq!(tab.items.len(), 4);
    }

    #[test]
    fn an_empty_file_is_an_empty_tab() {
        let tab = parse_tab("", "empty.yaml").unwrap();
        assert_eq!(tab.id, "empty");
        assert!(tab.name.is_empty());
        assert!(tab.roots.is_empty());
        assert!(tab.items.is_empty());
    }

    #[test]
    fn numeric_looking_names_are_read_as_text() {
        let text = "ID: 123\nTabName: 456\nTreeList:\n  f:\n    ID: f\n    Name: 789\n    Children: {}\nDataDic:\n  f:\n    i:\n      ID: i\n      Name: 12345\n      FullPath: 678\n      Kind: File\n      Exists: true\n";
        let tab = parse_tab(text, "numeric.yaml").unwrap();
        assert_eq!(tab.id, "123");
        assert_eq!(tab.name, "456");
        assert_eq!(tab.roots[0].name, "789");
        assert_eq!(tab.items[0].name, "12345");
        assert_eq!(tab.items[0].full_path, "678");
    }

    #[test]
    fn team_files_are_not_loaded_and_file_order_is_used() {
        let dir = std::env::temp_dir().join(format!("scrollpocket2-favourites-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join("b.yaml"), SYNTHETIC.replace("基本", "Second")).unwrap();
        fs::write(dir.join("a.yaml"), SYNTHETIC.replace("基本", "First")).unwrap();
        fs::write(dir.join("team_abc_def.yaml"), SYNTHETIC).unwrap();
        fs::write(dir.join("notes.txt"), "ignored").unwrap();
        let tabs = load_tabs_from(&dir);
        let names: Vec<&str> = tabs.iter().map(|tab| tab.name.as_str()).collect();
        assert_eq!(names, ["First", "Second"]);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn the_tabs_signature_changes_only_when_a_file_does() {
        let root = std::env::temp_dir().join(format!("scrollpocket2-favourites-sig-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        let dir = root.join("FavoriteData");
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join("a.yaml"), SYNTHETIC).unwrap();
        let before = tabs_signature(false, None, &root);
        assert_eq!(before, tabs_signature(false, None, &root), "unchanged on disk");
        // A rewritten file (different size) is an external change.
        fs::write(dir.join("a.yaml"), format!("{SYNTHETIC}\n# edited\n")).unwrap();
        assert_ne!(before, tabs_signature(false, None, &root));
        // So are a new tab file and a new order.
        let edited = tabs_signature(false, None, &root);
        fs::write(dir.join("b.yaml"), SYNTHETIC).unwrap();
        assert_ne!(edited, tabs_signature(false, None, &root));
        let added = tabs_signature(false, None, &root);
        fs::write(dir.join("order.json"), "[\"b.yaml\",\"a.yaml\"]").unwrap();
        assert_ne!(added, tabs_signature(false, None, &root));
        // Team files do not count while team mode is off.
        let ordered = tabs_signature(false, None, &root);
        fs::write(dir.join("team_abc_def.yaml"), SYNTHETIC).unwrap();
        assert_eq!(ordered, tabs_signature(false, None, &root));
        assert_ne!(ordered, tabs_signature(true, None, &root));
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn order_file_decides_the_tabs_and_unknown_files_follow() {
        let dir = std::env::temp_dir().join(format!("scrollpocket2-favourites-order-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join("a.yaml"), SYNTHETIC.replace("基本", "A")).unwrap();
        fs::write(dir.join("b.yaml"), SYNTHETIC.replace("基本", "B")).unwrap();
        fs::write(dir.join("c.yaml"), SYNTHETIC.replace("基本", "C")).unwrap();
        save_order_to(&dir, &[Tab { file_name: "c.yaml".into(), ..Tab::new("C") }, Tab { file_name: "a.yaml".into(), ..Tab::new("A") }]).unwrap();
        let names: Vec<String> = load_tabs_from(&dir).into_iter().map(|tab| tab.name).collect();
        assert_eq!(names, ["C", "A", "B"]);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn write_back_keeps_unknown_fields_and_their_order() {
        let text = r#"ID: tab-id
TabName: Before
Location: keep-location
Password: keep-password
TreeList:
  folder-a:
    ID: folder-a
    Name: Old folder
    FutureFolderField: keep-folder
    FontColor:
      ColorContext: keep-context
      A: 255
      R: 1
      G: 2
      B: 3
      FutureColorField: keep-color
    IsExpanded: true
    Children: {}
DataDic:
  folder-a:
    item-a:
      ID: item-a
      TabId: folder-a
      Name: Old name
      FutureItemField: keep-item
      FullPath: C:\old.txt
      Kind: File
      DoubleClickKind: Open
      Exists: true
UnknownTail: keep-tail
"#;
        let mut tab = parse_tab(text, "tab-id.yaml").unwrap();
        tab.name = "After".into();
        tab.roots[0].name = "New folder".into();
        tab.items[0].name = "New name".into();
        tab.items[0].memo = "edited".into();
        let yaml = tab_to_yaml(&tab).unwrap();
        assert!(tab.needs_secret_migration);
        for kept in [
            "Location: keep-location",
            "FutureFolderField: keep-folder",
            "ColorContext: keep-context",
            "FutureColorField: keep-color",
            "FutureItemField: keep-item",
            "UnknownTail: keep-tail",
        ] {
            assert!(yaml.contains(kept), "missing {kept} in:\n{yaml}");
        }
        assert!(!yaml.contains("\nPassword:"));
        assert!(!yaml.contains("keep-password"));
        assert!(yaml.find("Location: keep-location").unwrap() < yaml.find("TreeList:").unwrap());
        assert!(yaml.find("FutureFolderField: keep-folder").unwrap() < yaml.find("FontColor:").unwrap());
        assert!(yaml.find("FutureItemField: keep-item").unwrap() < yaml.find("FullPath:").unwrap());
        assert!(yaml.find("UnknownTail: keep-tail").unwrap() > yaml.find("DataDic:").unwrap());
        let again = parse_tab(&yaml, "tab-id.yaml").unwrap();
        assert_eq!(again.name, "After");
        assert_eq!(again.roots[0].name, "New folder");
        assert_eq!(again.items[0].name, "New name");
        assert_eq!(again.items[0].memo, "edited");
        assert!(!again.needs_secret_migration);
    }

    #[test]
    fn write_back_puts_items_in_folder_order_and_moves_them_between_folders() {
        let mut tab = synthetic();
        let work = tab.roots[0].id.clone();
        let nested = tab.roots[0].children[0].id.clone();
        let site = tab.items.iter().position(|item| item.name == "Site").unwrap();
        assert!(tab.move_item_to_folder(site, &nested, Some(0)));
        let yaml = tab_to_yaml(&tab).unwrap();
        let again = parse_tab(&yaml, &tab.file_name).unwrap();
        let nested = find(&again.roots[0], "folder-b").unwrap();
        assert_eq!(again.items[nested.items[0]].name, "Site");
        assert_eq!(again.items[nested.items[0]].folder_id, "folder-b");
        assert!(again.roots[0].items.iter().all(|&i| again.items[i].name != "Site"));
        let _ = work;
    }

    #[test]
    fn adding_editing_deleting_and_reordering_the_model() {
        let mut tab = Tab::new("Test");
        let root = tab.add_folder(None, "Root");
        let child = tab.add_folder(Some(&root), "Child");
        let other = tab.add_folder(None, "Other");
        assert_eq!(tab.roots.len(), 2);
        assert_eq!(tab.roots[0].children.len(), 1);

        let a = tab.add_item(&root, Favorite { name: "A".into(), full_path: "C:\\a.txt".into(), kind: Kind::File, ..Favorite::default() }).unwrap();
        let b = tab.add_item(&root, Favorite { name: "B".into(), full_path: "C:\\b.txt".into(), kind: Kind::File, ..Favorite::default() }).unwrap();
        let c = tab.add_item(&child, Favorite { name: "C".into(), full_path: "https://example.com/".into(), kind: Kind::Url, ..Favorite::default() }).unwrap();
        assert_eq!(tab.roots[0].items, [a, b]);
        assert_eq!(tab.roots[0].children[0].items, [c]);

        assert!(tab.reorder_item(&root, 0, 1));
        assert_eq!(tab.roots[0].items.iter().map(|&i| tab.items[i].name.as_str()).collect::<Vec<_>>(), ["B", "A"]);
        assert!(tab.move_item_to_folder(a, &other, None));
        assert_eq!(tab.roots[1].items, [a]);
        assert_eq!(tab.items[a].folder_id, other);
        assert!(tab.update_item(b, Favorite { name: "B2".into(), ..tab.items[b].clone() }));
        assert_eq!(tab.items[b].name, "B2");
        assert_eq!(tab.items[b].id, tab.items[b].id);

        assert!(tab.move_folder(&child, Some(&other), 0));
        assert_eq!(tab.roots[0].children.len(), 0);
        assert_eq!(tab.roots[1].children[0].id, child);
        assert!(!tab.move_folder(&other, Some(&child), 0), "cannot move a folder into itself");
        assert!(tab.remove_folder(&root));
        assert_eq!(tab.roots.len(), 1);
        assert_eq!(tab.roots[0].id, other);
        assert_eq!(tab.roots[0].children[0].id, child);
        assert_eq!(tab.roots[0].children[0].items.len(), 1);
        let c = tab.items.iter().position(|item| item.name == "C").unwrap();
        assert!(tab.remove_item(c).is_some());
        assert!(tab.roots[0].children[0].items.is_empty());
    }

    #[test]
    fn save_writes_a_backup_and_replaces_the_file_atomically() {
        let dir = std::env::temp_dir().join(format!("scrollpocket2-favourites-save-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        let path = dir.join("tab.yaml");
        fs::write(&path, SYNTHETIC).unwrap();
        let mut tab = parse_tab(SYNTHETIC, "tab.yaml").unwrap();
        tab.name = "Changed".into();
        let backup = save_tab_to(&path, &tab).unwrap().unwrap();
        assert!(backup.starts_with(dir.join("Backups")));
        let backup_text = fs::read_to_string(&backup).unwrap();
        assert!(!backup_text.contains("synthetic-password"));
        assert_eq!(parse_tab(&backup_text, "tab.yaml").unwrap().name, "基本");
        assert_eq!(parse_tab(&fs::read_to_string(&path).unwrap(), "tab.yaml").unwrap().name, "Changed");
        assert!(!fs::read_dir(&dir).unwrap().any(|e| e.unwrap().file_name().to_string_lossy().ends_with(".tmp")));
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn personal_yaml_seals_rdp_password_and_team_yaml_excludes_it() {
        let tab = synthetic();
        let personal = tab_to_yaml(&tab).unwrap();
        assert!(!personal.contains("synthetic-password"));
        assert!(personal.contains("RemoteDesktopPassword: dpapi:"));
        let again = parse_tab(&personal, &tab.file_name).unwrap();
        let rdp = again.items.iter().find(|item| item.name == "Desktop").unwrap();
        assert_eq!(rdp.rdp.password(), "synthetic-password");

        let team = tab_to_yaml_for(&tab, YamlDestination::Team).unwrap();
        assert!(!team.contains("synthetic-password"));
        assert!(!team.contains("dpapi:"));
        assert!(team.contains("RemoteDesktopPassword: ''"));
    }

    #[test]
    fn team_rdp_secret_lives_only_in_the_local_store() {
        let dir = std::env::temp_dir().join(format!(
            "scrollpocket2-favourites-team-secret-{}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        let cache = dir.join("team_cache.yaml");
        let store = dir.join("team-rdp-secrets.json");
        fs::write(&cache, SYNTHETIC).unwrap();

        let mut tab = synthetic();
        tab.source = Some(cache.clone());
        tab.origin = TabOrigin::Team {
            root: dir.clone(),
            shared: None,
        };
        tab.secret_store = Some(store.clone());
        tab.secret_scope = "test-scope".into();
        tab.save().unwrap();

        let cache_text = fs::read_to_string(&cache).unwrap();
        assert!(!cache_text.contains("synthetic-password"));
        assert!(!cache_text.contains("dpapi:"));
        let store_text = fs::read_to_string(&store).unwrap();
        assert!(!store_text.contains("synthetic-password"));
        assert!(store_text.contains("dpapi:"));

        // A refreshed shared copy has no secret in YAML; the local record
        // reapplies by tab/item identity while server and user match.
        let mut refreshed = parse_tab(&cache_text, &tab.file_name).unwrap();
        refreshed.secret_store = Some(store.clone());
        refreshed.secret_scope = "test-scope".into();
        apply_team_secrets(&mut refreshed).unwrap();
        let rdp = refreshed
            .items
            .iter()
            .find(|item| item.name == "Desktop")
            .unwrap();
        assert_eq!(rdp.rdp.password(), "synthetic-password");

        // A server change must not inherit the old secret.
        let mut changed = parse_tab(&cache_text, &tab.file_name).unwrap();
        changed.secret_store = Some(store.clone());
        changed.secret_scope = "test-scope".into();
        for item in &mut changed.items {
            if item.name == "Desktop" {
                item.rdp.server = "other.example.com".into();
            }
        }
        apply_team_secrets(&mut changed).unwrap();
        let rdp = changed.items.iter().find(|item| item.name == "Desktop").unwrap();
        assert!(rdp.rdp.password().is_empty());

        // An externally created duplicate with a different ID gets nothing.
        let mut duplicate = parse_tab(&cache_text, &tab.file_name).unwrap();
        duplicate.secret_store = Some(store);
        duplicate.secret_scope = "test-scope".into();
        for item in &mut duplicate.items {
            if item.name == "Desktop" {
                item.id = "duplicate-item".into();
                item.key = "duplicate-item".into();
            }
        }
        apply_team_secrets(&mut duplicate).unwrap();
        let rdp = duplicate
            .items
            .iter()
            .find(|item| item.name == "Desktop")
            .unwrap();
        assert!(rdp.rdp.password().is_empty());
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_new_tab_is_a_valid_empty_first_generation_file() {
        let dir = std::env::temp_dir().join(format!("scrollpocket2-favourites-new-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        let mut tab = create_tab_in(&dir, "New").unwrap();
        assert!(tab.source.as_ref().unwrap().exists());
        assert_eq!(tab.roots.len(), 0);
        let text = fs::read_to_string(tab.source.as_ref().unwrap()).unwrap();
        assert!(text.contains("TabName: New"));
        tab.name = "Renamed".into();
        tab.save().unwrap();
        assert_eq!(load_tabs_from(&dir)[0].name, "Renamed");
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn url_helpers_take_http_and_find_a_link_in_dropped_text() {
        assert_eq!(normalize_url(" https://example.com/a "), Some("https://example.com/a".into()));
        assert_eq!(normalize_url("ftp://example.com/"), None);
        assert_eq!(normalize_url("https://"), None);
        assert_eq!(extract_url("see https://example.com/x."), Some("https://example.com/x.".into()));
        assert_eq!(extract_url("<a href=\"http://example.org/a\">x</a>"), Some("http://example.org/a".into()));
        assert_eq!(url_name("https://www.example.com/path"), "www.example.com");
    }

    #[test]
    fn deleted_items_and_folders_are_not_written_back_from_the_old_yaml() {
        let mut tab = synthetic();
        let site = tab.items.iter().position(|item| item.name == "Site").unwrap();
        assert!(tab.remove_item(site).is_some());
        assert!(tab.remove_folder("folder-b"));
        let yaml = tab_to_yaml(&tab).unwrap();
        assert!(!yaml.contains("item-url"), "{yaml}");
        assert!(!yaml.contains("item-rdp"), "{yaml}");
        assert!(!yaml.contains("folder-b"), "{yaml}");
        let again = parse_tab(&yaml, &tab.file_name).unwrap();
        assert_eq!(again.items.iter().map(|item| item.name.as_str()).collect::<Vec<_>>(), ["Projects"]);
        assert_eq!(again.roots.len(), 2);
    }

    #[test]
    fn item_order_is_written_in_the_folder_order() {
        let mut tab = synthetic();
        assert!(tab.reorder_item("folder-a", 0, 1));
        let yaml = tab_to_yaml(&tab).unwrap();
        let again = parse_tab(&yaml, &tab.file_name).unwrap();
        let names: Vec<&str> = again.roots[0].items.iter().map(|&i| again.items[i].name.as_str()).collect();
        assert_eq!(names, ["Site", "Projects"]);
    }
    #[test]
    fn team_files_are_loaded_and_written_back_like_other_tabs() {
        let root = std::env::temp_dir().join(format!("scrollpocket2-team-favourites-{}", std::process::id()));
        let data = root.join("data");
        let _ = fs::remove_dir_all(&root);
        let shared_dir = crate::team::favorite_dir(&root);
        fs::create_dir_all(&shared_dir).unwrap();
        fs::create_dir_all(crate::team::local_favorite_cache_dir(&data)).unwrap();

        // A normal shared team_*.yaml file.
        let shared_team = shared_dir.join("team_sales.yaml");
        fs::write(&shared_team, SYNTHETIC).unwrap();
        let mut tabs = load_team_tabs_from(Some(&root), &data);
        let tab = tabs.iter_mut().find(|tab| tab.source.as_ref() == Some(&shared_team)).unwrap();
        assert!(tab.is_team());
        assert_eq!(tab.team_root(), Some(root.as_path()));
        tab.name = "Team changed".into();
        tab.save().unwrap();
        let text = fs::read_to_string(&shared_team).unwrap();
        assert!(text.contains("Team changed"));

        // An identical local cache syncs to its GUID file.
        let guid = "0123456789abcdef0123456789abcdef";
        let local = crate::team::local_favorite_cache_dir(&data)
            .join(format!("team_aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa_{guid}.yaml"));
        let shared = shared_dir.join(format!("{guid}.yaml"));
        fs::write(&local, SYNTHETIC).unwrap();
        fs::write(&shared, SYNTHETIC).unwrap();
        let mut tabs = load_team_tabs_from(Some(&root), &data);
        let tab = tabs.iter_mut().find(|tab| tab.source.as_ref() == Some(&local)).unwrap();
        assert!(matches!(tab.origin, TabOrigin::Team { shared: Some(_), .. }));
        tab.name = "Synced".into();
        tab.save().unwrap();
        assert!(fs::read_to_string(&local).unwrap().contains("Synced"));
        assert!(fs::read_to_string(&shared).unwrap().contains("Synced"));
        let _ = fs::remove_dir_all(&root);
    }
    fn set_modified(path: &Path, at: SystemTime) {
        let file = fs::OpenOptions::new().write(true).open(path).unwrap();
        file.set_modified(at).unwrap();
    }

    fn team_cache_paths(name: &str) -> (PathBuf, PathBuf, PathBuf, PathBuf) {
        let root = std::env::temp_dir().join(format!(
            "scrollpocket2-team-favourites-{name}-{}",
            std::process::id()
        ));
        let data = root.join("data");
        let _ = fs::remove_dir_all(&root);
        let shared_dir = crate::team::favorite_dir(&root);
        fs::create_dir_all(&shared_dir).unwrap();
        fs::create_dir_all(crate::team::local_favorite_cache_dir(&data)).unwrap();
        let guid = "0123456789abcdef0123456789abcdef";
        let local = crate::team::local_favorite_cache_dir(&data)
            .join(format!("team_aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa_{guid}.yaml"));
        let shared = shared_dir.join(format!("{guid}.yaml"));
        (root, data, local, shared)
    }

    #[test]
    fn a_newer_shared_team_tab_refreshes_the_local_cache() {
        let (root, data, local, shared) = team_cache_paths("shared-newer");
        let shared_text = SYNTHETIC.replace("TabName: 基本", "TabName: Shared newer");
        fs::write(&local, SYNTHETIC).unwrap();
        fs::write(&shared, &shared_text).unwrap();
        let base = UNIX_EPOCH + Duration::from_secs(1_700_000_000);
        set_modified(&local, base);
        set_modified(&shared, base + Duration::from_secs(60));

        let tabs = load_team_tabs_from(Some(&root), &data);
        let tab = tabs
            .iter()
            .find(|tab| tab.source.as_ref() == Some(&local))
            .unwrap();
        assert_eq!(tab.name, "Shared newer");
        for path in [&local, &shared] {
            let text = fs::read_to_string(path).unwrap();
            assert!(text.contains("TabName: Shared newer"));
            assert!(!text.contains("synthetic-password"));
            assert!(!text.contains("dpapi:"));
        }
        let rdp = tab.items.iter().find(|item| item.name == "Desktop").unwrap();
        assert_eq!(rdp.rdp.password(), "synthetic-password");
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn a_newer_local_team_cache_is_kept_and_can_sync() {
        let (root, data, local, shared) = team_cache_paths("local-newer");
        let local_text = SYNTHETIC.replace("TabName: 基本", "TabName: Offline edit");
        fs::write(&local, &local_text).unwrap();
        fs::write(&shared, SYNTHETIC).unwrap();
        let base = UNIX_EPOCH + Duration::from_secs(1_700_000_000);
        set_modified(&shared, base);
        set_modified(&local, base + Duration::from_secs(60));

        let mut tabs = load_team_tabs_from(Some(&root), &data);
        let tab = tabs
            .iter_mut()
            .find(|tab| tab.source.as_ref() == Some(&local))
            .unwrap();
        assert_eq!(tab.name, "Offline edit");
        tab.save().unwrap();
        assert!(
            fs::read_to_string(&shared)
                .unwrap()
                .contains("Offline edit")
        );
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn a_changed_shared_team_tab_is_not_overwritten_by_the_cache() {
        let (root, data, local, shared) = team_cache_paths("conflict");
        fs::write(&local, SYNTHETIC).unwrap();
        fs::write(&shared, SYNTHETIC).unwrap();
        let mut tabs = load_team_tabs_from(Some(&root), &data);
        let tab = tabs
            .iter_mut()
            .find(|tab| tab.source.as_ref() == Some(&local))
            .unwrap();

        let external = SYNTHETIC.replace("TabName: 基本", "TabName: External");
        fs::write(&shared, &external).unwrap();
        tab.name = "Stale local edit".into();
        assert!(tab.save().is_err());
        assert_eq!(fs::read_to_string(&shared).unwrap(), external);
        let local_text = fs::read_to_string(&local).unwrap();
        assert!(!local_text.contains("Stale local edit"));
        assert!(!local_text.contains("synthetic-password"));
        assert!(!local_text.contains("dpapi:"));
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn a_changed_direct_shared_team_tab_is_not_overwritten() {
        let root = std::env::temp_dir().join(format!(
            "scrollpocket2-team-favourites-direct-conflict-{}",
            std::process::id()
        ));
        let data = root.join("data");
        let _ = fs::remove_dir_all(&root);
        let shared_dir = crate::team::favorite_dir(&root);
        fs::create_dir_all(&shared_dir).unwrap();
        let shared = shared_dir.join("team_sales.yaml");
        fs::write(&shared, SYNTHETIC).unwrap();
        let mut tabs = load_team_tabs_from(Some(&root), &data);
        let tab = tabs
            .iter_mut()
            .find(|tab| tab.source.as_ref() == Some(&shared))
            .unwrap();

        let external = SYNTHETIC.replace("TabName: 基本", "TabName: External");
        fs::write(&shared, &external).unwrap();
        tab.name = "Stale edit".into();
        assert!(tab.save().is_err());
        assert_eq!(fs::read_to_string(&shared).unwrap(), external);
        let _ = fs::remove_dir_all(&root);
    }
}
