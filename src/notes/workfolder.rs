//! Memo Work folders: the personal vault, extra local folders, shared
//! folders and the team's folder, in the order the user arranged them.
//!
//! The paths come from the first generation's `MemoSetting.yaml`
//! (`LocalMemoWorkFolderPaths`, `SharedMemoWorkFolderPaths` and
//! `MemoWorkFolderOrderPaths`). Relative paths belong to the data folder.

use std::ffi::OsString;
use std::path::{Path, PathBuf};

use super::settings::MemoSettings;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WorkFolderKind {
    Local,
    Shared,
    Team,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WorkFolder {
    pub name: String,
    pub path: PathBuf,
    pub kind: WorkFolderKind,
    /// The first local vault, whose selection is remembered in the settings.
    pub primary: bool,
    pub connected: bool,
}

impl WorkFolder {
    pub fn is_shared(&self) -> bool {
        matches!(self.kind, WorkFolderKind::Shared | WorkFolderKind::Team)
    }

    pub fn is_team(&self) -> bool {
        self.kind == WorkFolderKind::Team
    }
}

fn folder_name(path: &Path) -> String {
    path.file_name()
        .map(|name| name.to_string_lossy().to_string())
        .filter(|name| !name.is_empty())
        .unwrap_or_else(|| path.to_string_lossy().to_string())
}

fn has_windows_absolute_prefix(path: &str) -> bool {
    let bytes = path.as_bytes();
    (bytes.len() >= 3
        && bytes[0].is_ascii_alphabetic()
        && bytes[1] == b':'
        && (bytes[2] == b'\\' || bytes[2] == b'/'))
        || path.starts_with("\\\\")
        || path.starts_with("//")
}

fn expand_environment(text: &str) -> String {
    fn with_env(text: &str, env: impl Fn(&str) -> Option<OsString>) -> String {
        let mut out = String::with_capacity(text.len());
        let mut rest = text;
        while let Some(start) = rest.find('%') {
            out.push_str(&rest[..start]);
            let after = &rest[start + 1..];
            let Some(end) = after.find('%') else {
                out.push_str(&rest[start..]);
                return out;
            };
            let name = &after[..end];
            let token_end = start + end + 2;
            if !name.is_empty()
                && let Some(value) = env(name)
            {
                out.push_str(&value.to_string_lossy());
            } else {
                out.push_str(&rest[start..token_end]);
            }
            rest = &rest[token_end..];
        }
        out.push_str(rest);
        out
    }
    with_env(text, |name| std::env::var_os(name))
}

pub fn resolve_path_from(data_root: &Path, stored: &str) -> PathBuf {
    let stored = expand_environment(stored.trim());
    let path = PathBuf::from(&stored);
    if path.is_absolute() || has_windows_absolute_prefix(&stored) {
        path
    } else {
        data_root.join(path)
    }
}

/// The same path for ordering, which may be written with either separator or
/// another case. It does not touch the file system.
pub fn same_work_path(left: &Path, right: &Path) -> bool {
    let normalize = |path: &Path| {
        path.to_string_lossy()
            .replace('\\', "/")
            .trim_end_matches('/')
            .to_lowercase()
    };
    normalize(left) == normalize(right)
}

pub fn apply_order(mut folders: Vec<WorkFolder>, order: &[String]) -> Vec<WorkFolder> {
    if order.is_empty() {
        return folders;
    }
    let mut ordered = Vec::with_capacity(folders.len());
    for path in order {
        if path.trim().is_empty() {
            continue;
        }
        let wanted = PathBuf::from(path);
        if let Some(at) = folders
            .iter()
            .position(|folder| same_work_path(&folder.path, &wanted))
        {
            ordered.push(folders.remove(at));
        }
    }
    ordered.append(&mut folders);
    ordered
}

/// Builds the list: first local vault, extra local folders, shared folders,
/// then the team's folder. Paths already present are not repeated.
pub fn build(
    settings: &MemoSettings,
    data_root: &Path,
    team: Option<(PathBuf, String)>,
) -> Vec<WorkFolder> {
    let mut folders = Vec::new();
    let primary_path = settings.resolve_vault_path_for(data_root);
    folders.push(WorkFolder {
        name: folder_name(&primary_path),
        connected: primary_path.is_dir(),
        path: primary_path,
        kind: WorkFolderKind::Local,
        primary: true,
    });
    let push = |path: PathBuf, kind: WorkFolderKind, folders: &mut Vec<WorkFolder>| {
        if path.as_os_str().is_empty()
            || folders
                .iter()
                .any(|folder| same_work_path(&folder.path, &path))
        {
            return;
        }
        folders.push(WorkFolder {
            name: folder_name(&path),
            connected: path.is_dir(),
            path,
            kind,
            primary: false,
        });
    };
    for stored in &settings.local_work_folder_paths {
        if !stored.trim().is_empty() {
            push(
                resolve_path_from(data_root, stored),
                WorkFolderKind::Local,
                &mut folders,
            );
        }
    }
    for stored in &settings.shared_work_folder_paths {
        if !stored.trim().is_empty() {
            push(
                resolve_path_from(data_root, stored),
                WorkFolderKind::Shared,
                &mut folders,
            );
        }
    }
    if let Some((path, _name)) = team {
        push(path, WorkFolderKind::Team, &mut folders);
    }
    let order: Vec<String> = settings
        .work_folder_order_paths
        .iter()
        .map(|path| {
            resolve_path_from(data_root, path)
                .to_string_lossy()
                .to_string()
        })
        .collect();
    apply_order(folders, &order)
}

/// The paths to remember after the user moved a tab.
pub fn order_paths(folders: &[WorkFolder]) -> Vec<String> {
    folders
        .iter()
        .map(|folder| folder.path.to_string_lossy().to_string())
        .collect()
}

/// Whether `path` is a UNC network path (`\\server\share`). Extended
/// (`\\?\`) and device (`\\.\`) paths are local. A mapped network drive
/// does not look like one; the caller ORs in the drive type.
pub fn is_network_path(path: &Path) -> bool {
    let text = path.to_string_lossy().replace('/', "\\");
    text.starts_with("\\\\")
        && !text.starts_with("\\\\?\\")
        && !text.starts_with("\\\\.\\")
}

/// Why a folder cannot be added as a Work folder.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AddWorkFolderError {
    /// Already in the list (primary, local, shared or team).
    Duplicate,
    /// Not there, or not a folder.
    Missing,
    /// There, but its contents cannot be read.
    NotReadable,
    /// A network folder added as local (the original kept them apart:
    /// local folders get a watcher, shared ones locks and polling).
    NetworkAsLocal,
    /// A local folder added as shared.
    LocalAsShared,
}

/// Checks a folder the user picked, without changing anything: on error
/// the settings and the folder itself stay exactly as they were.
/// `network` is `is_network_path` or a mapped network drive.
pub fn validate_add(
    existing: &[WorkFolder],
    path: &Path,
    shared: bool,
    network: bool,
) -> Result<(), AddWorkFolderError> {
    if existing
        .iter()
        .any(|folder| same_work_path(&folder.path, path))
    {
        return Err(AddWorkFolderError::Duplicate);
    }
    if !shared && network {
        return Err(AddWorkFolderError::NetworkAsLocal);
    }
    if !path.is_dir() {
        return Err(AddWorkFolderError::Missing);
    }
    match std::fs::read_dir(path) {
        Ok(mut entries) => {
            if matches!(entries.next(), Some(Err(_))) {
                return Err(AddWorkFolderError::NotReadable);
            }
        }
        Err(_) => return Err(AddWorkFolderError::NotReadable),
    }
    if shared && !network {
        return Err(AddWorkFolderError::LocalAsShared);
    }
    Ok(())
}

/// Registers `path` in the settings and puts it last in the tab order,
/// seeding the order from `current` first when none was saved (the
/// original's append). The folder itself is not touched.
pub fn register_work_folder(
    settings: &mut MemoSettings,
    data_root: &Path,
    path: &Path,
    shared: bool,
    current: &[WorkFolder],
) {
    let stored = path.to_string_lossy().to_string();
    let list = if shared {
        &mut settings.shared_work_folder_paths
    } else {
        &mut settings.local_work_folder_paths
    };
    if !list
        .iter()
        .any(|entry| same_work_path(&resolve_path_from(data_root, entry), path))
    {
        list.push(stored.clone());
    }
    if settings.work_folder_order_paths.is_empty() {
        settings.work_folder_order_paths = order_paths(current);
    }
    settings
        .work_folder_order_paths
        .retain(|entry| !same_work_path(&resolve_path_from(data_root, entry), path));
    settings.work_folder_order_paths.push(stored);
}

/// Whether the user may take this folder out of the list: the primary
/// vault and the team's folder (which follows team membership) stay.
pub fn removable(folder: &WorkFolder) -> bool {
    !folder.primary && !folder.is_team()
}

/// Takes `path` out of the local, shared and order lists. Only the
/// lists change: the folder and its memos are never deleted, and the
/// remembered expanded groups stay, so re-adding restores the view.
/// Returns whether anything was removed.
pub fn unregister_work_folder(
    settings: &mut MemoSettings,
    data_root: &Path,
    path: &Path,
) -> bool {
    let mut removed = false;
    for list in [
        &mut settings.local_work_folder_paths,
        &mut settings.shared_work_folder_paths,
        &mut settings.work_folder_order_paths,
    ] {
        let before = list.len();
        list.retain(|entry| !same_work_path(&resolve_path_from(data_root, entry), path));
        removed |= list.len() != before;
    }
    removed
}

/// The folder to show after `removed` leaves the list: the next one, or
/// the previous when it was last (the original's choice).
pub fn next_after_removal(folders: &[WorkFolder], removed: &Path) -> Option<PathBuf> {
    let at = folders
        .iter()
        .position(|folder| same_work_path(&folder.path, removed))?;
    folders
        .get(at + 1)
        .or_else(|| at.checked_sub(1).and_then(|prev| folders.get(prev)))
        .map(|folder| folder.path.clone())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn settings(text: &str) -> MemoSettings {
        MemoSettings::parse(text).unwrap()
    }

    #[test]
    fn work_folders_keep_local_shared_team_and_skip_duplicates() {
        let dir = std::env::temp_dir().join(format!(
            "scrollpocket2-workfolders-{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("One")).unwrap();
        std::fs::create_dir_all(dir.join("Shared")).unwrap();
        let setting = settings(&format!(
            "MemoVaultPath: {}\nLocalMemoWorkFolderPaths:\n  - One\n  - Missing\nSharedMemoWorkFolderPaths:\n  - Shared\n",
            dir.join("MemoVault").display()
        ));
        let folders = build(
            &setting,
            &dir,
            Some((dir.join("Shared"), "Team".into())),
        );
        let names: Vec<_> = folders.iter().map(|f| f.name.as_str()).collect();
        assert_eq!(names, ["MemoVault", "One", "Missing", "Shared"]);
        assert_eq!(folders[0].kind, WorkFolderKind::Local);
        assert!(folders[0].primary);
        assert_eq!(folders[1].kind, WorkFolderKind::Local);
        assert_eq!(folders[2].kind, WorkFolderKind::Local);
        assert!(!folders[2].connected);
        assert_eq!(folders[3].kind, WorkFolderKind::Shared);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn order_paths_move_known_folders_first_and_keep_new_ones() {
        let dir = std::env::temp_dir().join(format!(
            "scrollpocket2-workorder-{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        let setting = settings(&format!(
            "MemoVaultPath: {}\nLocalMemoWorkFolderPaths:\n  - A\n  - B\n  - C\n",
            dir.join("MemoVault").display()
        ));
        let mut folders = build(&setting, &dir, None);
        folders = apply_order(
            folders,
            &[
                dir.join("C").to_string_lossy().to_string(),
                dir.join("A").to_string_lossy().to_string(),
                dir.join("not-there").to_string_lossy().to_string(),
            ],
        );
        let names: Vec<_> = folders.iter().map(|f| f.name.as_str()).collect();
        assert_eq!(names, ["C", "A", "MemoVault", "B"]);
        assert_eq!(
            order_paths(&folders)[0],
            dir.join("C").to_string_lossy().to_string()
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    fn temp_dir(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "scrollpocket2-{tag}-{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn adding_a_work_folder_rejects_duplicates_missing_and_wrong_side() {
        let dir = temp_dir("workadd");
        let vault = dir.join("MemoVault");
        let extra = dir.join("Extra");
        std::fs::create_dir_all(&vault).unwrap();
        std::fs::create_dir_all(&extra).unwrap();
        std::fs::write(dir.join("a-file"), "x").unwrap();
        let setting = settings(&format!("MemoVaultPath: {}\n", vault.display()));
        let folders = build(&setting, &dir, None);

        assert_eq!(validate_add(&folders, &extra, false, false), Ok(()));
        // The primary vault again, in another case, is a duplicate.
        let same = PathBuf::from(vault.to_string_lossy().to_uppercase());
        assert_eq!(
            validate_add(&folders, &same, false, false),
            Err(AddWorkFolderError::Duplicate)
        );
        assert_eq!(
            validate_add(&folders, &dir.join("Missing"), false, false),
            Err(AddWorkFolderError::Missing)
        );
        assert_eq!(
            validate_add(&folders, &dir.join("a-file"), false, false),
            Err(AddWorkFolderError::Missing)
        );
        // Local and shared stay apart, as in the original.
        assert_eq!(
            validate_add(&folders, &extra, true, false),
            Err(AddWorkFolderError::LocalAsShared)
        );
        assert_eq!(
            validate_add(&folders, Path::new(r"\\server\share\Notes"), false, true),
            Err(AddWorkFolderError::NetworkAsLocal)
        );
        assert!(is_network_path(Path::new(r"\\server\share\Notes")));
        assert!(is_network_path(Path::new("//server/share/Notes")));
        assert!(!is_network_path(Path::new(r"\\?\D:\Notes")));
        assert!(!is_network_path(Path::new(r"D:\Notes")));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn registering_and_unregistering_only_change_the_lists() {
        let dir = temp_dir("workregister");
        let vault = dir.join("MemoVault");
        let extra = dir.join("Extra");
        std::fs::create_dir_all(&vault).unwrap();
        std::fs::create_dir_all(&extra).unwrap();
        std::fs::write(extra.join("memo.md"), "keep me").unwrap();
        let mut setting = settings(&format!("MemoVaultPath: {}\n", vault.display()));
        let folders = build(&setting, &dir, None);

        register_work_folder(&mut setting, &dir, &extra, false, &folders);
        assert_eq!(setting.local_work_folder_paths.len(), 1);
        // The order is seeded from the current tabs, new folder last.
        assert_eq!(setting.work_folder_order_paths.len(), 2);
        assert!(same_work_path(
            Path::new(&setting.work_folder_order_paths[1]),
            &extra
        ));
        // Registering again does not duplicate the entry.
        let folders = build(&setting, &dir, None);
        register_work_folder(&mut setting, &dir, &extra, false, &folders);
        assert_eq!(setting.local_work_folder_paths.len(), 1);

        assert!(unregister_work_folder(&mut setting, &dir, &extra));
        assert!(setting.local_work_folder_paths.is_empty());
        assert_eq!(setting.work_folder_order_paths.len(), 1);
        assert!(!unregister_work_folder(&mut setting, &dir, &extra));
        // The folder and its memo are untouched.
        assert_eq!(
            std::fs::read_to_string(extra.join("memo.md")).unwrap(),
            "keep me"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn removal_moves_to_the_next_folder_or_the_previous() {
        let dir = temp_dir("worknext");
        let setting = settings(&format!(
            "MemoVaultPath: {}\nLocalMemoWorkFolderPaths:\n  - A\n  - B\n",
            dir.join("MemoVault").display()
        ));
        let folders = build(&setting, &dir, None);
        assert!(removable(&folders[1]));
        assert!(!removable(&folders[0]));
        assert_eq!(
            next_after_removal(&folders, &folders[1].path),
            Some(folders[2].path.clone())
        );
        assert_eq!(
            next_after_removal(&folders, &folders[2].path),
            Some(folders[1].path.clone())
        );
        assert_eq!(next_after_removal(&folders, &dir.join("Nope")), None);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn relative_work_folder_paths_belong_to_the_data_folder() {
        let data = Path::new("/data/ScrollPocket2");
        assert_eq!(
            resolve_path_from(data, "Work/Notes"),
            data.join("Work").join("Notes")
        );
        assert_eq!(
            resolve_path_from(data, r"D:\Work\Notes"),
            PathBuf::from(r"D:\Work\Notes")
        );
    }
}