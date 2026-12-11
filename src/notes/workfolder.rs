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