//! The first generation's `Config\MemoSetting.yaml`.
//!
//! Values this version does not use stay in `root` and are written back as
//! they were read. The file itself is replaced whole, never edited in place.

use std::collections::BTreeMap;
use std::ffi::OsString;
use std::io;
use std::path::{Path, PathBuf};

use serde_yaml::{Mapping, Value};

use crate::{kept, log};

pub const FILE_NAME: &str = "MemoSetting.yaml";
pub const CONFIG_DIR: &str = "Config";

const VAULT_DIR: &str = "MemoVault";
const DEFAULT_FONT_SIZE: f32 = 13.0;
const DEFAULT_TREE_WIDTH: f32 = 200.0;
const DEFAULT_SAVE_DELAY_MS: u32 = 800;
const DEFAULT_PREVIEW_DELAY_MS: u32 = 350;

fn key(name: &str) -> Value {
    Value::String(name.to_string())
}

fn field<'a>(map: &'a Mapping, name: &str) -> Option<&'a Value> {
    map.get(key(name))
}

fn number(value: Option<&Value>) -> Option<f64> {
    match value? {
        Value::Number(n) => n.as_f64(),
        Value::String(s) => s.trim().parse().ok(),
        _ => None,
    }
}

fn f32_setting(map: &Mapping, name: &str, default: f32, min: f32, max: f32) -> f32 {
    match number(field(map, name)) {
        Some(value) if value.is_finite() => value.clamp(min as f64, max as f64) as f32,
        _ => default,
    }
}

fn u32_setting(map: &Mapping, name: &str, default: u32, min: u32, max: u32) -> u32 {
    match number(field(map, name)) {
        Some(value) if value.is_finite() => value.clamp(min as f64, max as f64) as u32,
        _ => default,
    }
}

fn bool_setting(map: &Mapping, name: &str, default: bool) -> bool {
    match field(map, name) {
        Some(Value::Bool(value)) => *value,
        Some(Value::String(value)) if value.eq_ignore_ascii_case("true") => true,
        Some(Value::String(value)) if value.eq_ignore_ascii_case("false") => false,
        _ => default,
    }
}

fn string_setting(map: &Mapping, name: &str) -> String {
    match field(map, name) {
        Some(Value::String(value)) => value.clone(),
        _ => String::new(),
    }
}

fn string_list(map: &Mapping, name: &str) -> Vec<String> {
    match field(map, name) {
        Some(Value::Sequence(values)) => values
            .iter()
            .filter_map(|value| match value {
                Value::String(text) => Some(text.clone()),
                _ => None,
            })
            .collect(),
        _ => Vec::new(),
    }
}

fn expanded_group_map(map: &Mapping, name: &str) -> BTreeMap<String, Vec<String>> {
    let Some(Value::Mapping(entries)) = field(map, name) else {
        return BTreeMap::new();
    };
    let mut groups = BTreeMap::new();
    for (work_folder, value) in entries {
        let Value::String(work_folder) = work_folder else {
            continue;
        };
        let Value::Sequence(paths) = value else {
            continue;
        };
        let paths: Option<Vec<String>> = paths
            .iter()
            .map(|path| match path {
                Value::String(path) => Some(path.clone()),
                _ => None,
            })
            .collect();
        if let Some(paths) = paths {
            groups.insert(work_folder.clone(), paths);
        }
    }
    groups
}

/// One memo of the time before memos were Markdown files.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LegacyMemo {
    pub title: String,
    pub memo: String,
}

#[derive(Clone, Debug, PartialEq)]
pub struct MemoSettings {
    file: PathBuf,
    /// This session could not read the file, so it must not be saved.
    load_failed: bool,
    root: Mapping,
    pub memo_vault_path: String,
    pub selected_memo_relative_path: String,
    pub font_size: f32,
    pub tree_width: f32,
    pub save_delay_ms: u32,
    pub preview_delay_ms: u32,
    pub large_document_preview_disabled: bool,
    pub force_edit_mode_on_activate: bool,
    pub memo_storage_version: u32,
    pub memo_list_width: f32,
    pub local_work_folder_paths: Vec<String>,
    pub shared_work_folder_paths: Vec<String>,
    pub work_folder_order_paths: Vec<String>,
    /// Group paths in the order the user arranged them in the tree.
    pub memo_group_order: Vec<String>,
    /// Expanded group paths, keyed by the work folder's absolute path.
    pub memo_expanded_groups_by_work_folder: BTreeMap<String, Vec<String>>,
    pub selected_work_folder_path: String,
    /// Whether `MemoTreeWidth` was a positive value in the file, for the
    /// first-generation migration's "tree width, else list width" rule.
    pub has_memo_tree_width: bool,
}
/// The file is named `MemoSetting.yaml`; both spellings are accepted in code.
pub type MemoSetting = MemoSettings;
impl Default for MemoSettings {
    fn default() -> Self {
        MemoSettings {
            file: PathBuf::new(),
            load_failed: false,
            root: Mapping::new(),
            memo_vault_path: String::new(),
            selected_memo_relative_path: String::new(),
            font_size: DEFAULT_FONT_SIZE,
            tree_width: DEFAULT_TREE_WIDTH,
            save_delay_ms: DEFAULT_SAVE_DELAY_MS,
            preview_delay_ms: DEFAULT_PREVIEW_DELAY_MS,
            large_document_preview_disabled: true,
            force_edit_mode_on_activate: true,
            memo_storage_version: 0,
            memo_list_width: 150.0,
            local_work_folder_paths: Vec::new(),
            shared_work_folder_paths: Vec::new(),
            work_folder_order_paths: Vec::new(),
            memo_group_order: Vec::new(),
            memo_expanded_groups_by_work_folder: BTreeMap::new(),
            selected_work_folder_path: String::new(),
            has_memo_tree_width: false,
        }
    }
}

impl MemoSettings {
    pub fn file_path() -> PathBuf {
        crate::config::data_dir().join(CONFIG_DIR).join(FILE_NAME)
    }

    pub fn load(file: PathBuf) -> MemoSettings {
        let bytes = match std::fs::read(&file) {
            Ok(bytes) => bytes,
            Err(e) if e.kind() == io::ErrorKind::NotFound => {
                log::debug(&format!(
                    "{} is missing; using memo defaults",
                    file.display()
                ));
                let mut setting = MemoSettings::default();
                setting.file = file;
                return setting;
            }
            Err(e) => {
                log::debug(&format!("reading {} failed: {e}", file.display()));
                let mut setting = MemoSettings::default();
                setting.file = file;
                setting.load_failed = true;
                return setting;
            }
        };
        match Self::parse(&String::from_utf8_lossy(&bytes)) {
            Ok(mut setting) => {
                if std::str::from_utf8(&bytes).is_err() {
                    // Shown lossily, but saving would replace the original bytes.
                    log::debug(&format!(
                        "{} is not valid UTF-8; it will not be saved",
                        file.display()
                    ));
                    setting.load_failed = true;
                }
                setting.file = file;
                setting
            }
            Err(e) => {
                log::debug(&format!("{} is damaged: {e}", file.display()));
                let bad = file.with_extension("yaml.bad");
                let mut setting = MemoSettings::default();
                if let Err(rename) = std::fs::rename(&file, &bad) {
                    log::debug(&format!(
                        "putting {} aside as {} failed: {rename}",
                        file.display(),
                        bad.display()
                    ));
                    setting.load_failed = true;
                }
                setting.file = file;
                setting
            }
        }
    }

    pub fn load_default() -> MemoSettings {
        Self::load(Self::file_path())
    }

    pub fn parse(text: &str) -> Result<MemoSettings, String> {
        let text = text.strip_prefix('\u{feff}').unwrap_or(text);
        let value: Value = serde_yaml::from_str(text).map_err(|e| e.to_string())?;
        let root = match value {
            Value::Mapping(map) => map,
            Value::Null => Mapping::new(),
            _ => return Err("the top level is not a mapping".to_string()),
        };
        Ok(MemoSettings {
            file: PathBuf::new(),
            load_failed: false,
            memo_vault_path: string_setting(&root, "MemoVaultPath"),
            selected_memo_relative_path: string_setting(&root, "SelectedMemoRelativePath"),
            font_size: f32_setting(&root, "MemoFontSize", DEFAULT_FONT_SIZE, 8.0, 32.0),
            tree_width: f32_setting(&root, "MemoTreeWidth", DEFAULT_TREE_WIDTH, 80.0, 600.0),
            save_delay_ms: u32_setting(
                &root,
                "MemoSaveDelayMilliseconds",
                DEFAULT_SAVE_DELAY_MS,
                200,
                5000,
            ),
            preview_delay_ms: u32_setting(
                &root,
                "MemoPreviewDelayMilliseconds",
                DEFAULT_PREVIEW_DELAY_MS,
                100,
                2000,
            ),
            large_document_preview_disabled: bool_setting(
                &root,
                "MemoLargeDocumentPreviewDisabled",
                true,
            ),
            force_edit_mode_on_activate: bool_setting(&root, "MemoForceEditModeOnActivate", true),
            memo_storage_version: u32_setting(&root, "MemoStorageVersion", 0, 0, u32::MAX),
            memo_list_width: f32_setting(&root, "MemoListWidth", 150.0, 0.0, 600.0),
            local_work_folder_paths: string_list(&root, "LocalMemoWorkFolderPaths"),
            shared_work_folder_paths: string_list(&root, "SharedMemoWorkFolderPaths"),
            work_folder_order_paths: string_list(&root, "MemoWorkFolderOrderPaths"),
            memo_group_order: string_list(&root, "MemoGroupOrder"),
            memo_expanded_groups_by_work_folder: expanded_group_map(
                &root,
                "MemoExpandedGroupsByWorkFolder",
            ),
            selected_work_folder_path: string_setting(&root, "SelectedMemoTabPath"),
            has_memo_tree_width: number(field(&root, "MemoTreeWidth"))
                .is_some_and(|width| width > 0.0),
            root,
        })
    }

    pub fn to_yaml(&self) -> Result<String, String> {
        let mut root = self.root.clone();
        root.insert(
            key("MemoVaultPath"),
            Value::String(self.memo_vault_path.clone()),
        );
        root.insert(
            key("SelectedMemoRelativePath"),
            Value::String(self.selected_memo_relative_path.clone()),
        );
        root.insert(
            key("MemoFontSize"),
            Value::Number(serde_yaml::Number::from(self.font_size)),
        );
        root.insert(
            key("MemoTreeWidth"),
            Value::Number(serde_yaml::Number::from(self.tree_width)),
        );
        root.insert(
            key("MemoSaveDelayMilliseconds"),
            Value::Number(serde_yaml::Number::from(self.save_delay_ms)),
        );
        root.insert(
            key("MemoPreviewDelayMilliseconds"),
            Value::Number(serde_yaml::Number::from(self.preview_delay_ms)),
        );
        root.insert(
            key("MemoLargeDocumentPreviewDisabled"),
            Value::Bool(self.large_document_preview_disabled),
        );
        root.insert(
            key("MemoForceEditModeOnActivate"),
            Value::Bool(self.force_edit_mode_on_activate),
        );
        root.insert(
            key("MemoStorageVersion"),
            Value::Number(serde_yaml::Number::from(self.memo_storage_version)),
        );
        root.insert(
            key("LocalMemoWorkFolderPaths"),
            Value::Sequence(
                self.local_work_folder_paths
                    .iter()
                    .cloned()
                    .map(Value::String)
                    .collect(),
            ),
        );
        root.insert(
            key("SharedMemoWorkFolderPaths"),
            Value::Sequence(
                self.shared_work_folder_paths
                    .iter()
                    .cloned()
                    .map(Value::String)
                    .collect(),
            ),
        );
        root.insert(
            key("MemoWorkFolderOrderPaths"),
            Value::Sequence(
                self.work_folder_order_paths
                    .iter()
                    .cloned()
                    .map(Value::String)
                    .collect(),
            ),
        );
        root.insert(
            key("MemoGroupOrder"),
            Value::Sequence(
                self.memo_group_order
                    .iter()
                    .cloned()
                    .map(Value::String)
                    .collect(),
            ),
        );
        let mut expanded_groups = Mapping::new();
        for (work_folder, paths) in &self.memo_expanded_groups_by_work_folder {
            let mut paths = paths.clone();
            paths.sort();
            expanded_groups.insert(
                key(work_folder),
                Value::Sequence(paths.into_iter().map(Value::String).collect()),
            );
        }
        root.insert(
            key("MemoExpandedGroupsByWorkFolder"),
            Value::Mapping(expanded_groups),
        );
        root.insert(
            key("SelectedMemoTabPath"),
            Value::String(self.selected_work_folder_path.clone()),
        );
        serde_yaml::to_string(&Value::Mapping(root)).map_err(|e| e.to_string())
    }

    pub fn load_failed(&self) -> bool {
        self.load_failed
    }

    pub fn save_to(&self, file: &Path) -> io::Result<()> {
        if self.load_failed {
            log::debug(&format!(
                "refusing to save {}; the file could not be read",
                file.display()
            ));
            return Err(io::Error::other(
                "refusing to save because the file could not be read",
            ));
        }
        if let Some(parent) = file
            .parent()
            .filter(|parent| !parent.as_os_str().is_empty())
        {
            std::fs::create_dir_all(parent)?;
        }
        let text = self.to_yaml().map_err(io::Error::other)?;
        kept::write(file, text.into_bytes())
    }

    pub fn save(&self) -> io::Result<()> {
        self.save_to(&self.file)
    }

    pub fn set_selected_memo_relative_path(&mut self, path: &str) {
        self.selected_memo_relative_path.clear();
        self.selected_memo_relative_path.push_str(path);
    }

    pub fn set_font_size(&mut self, size: f32) {
        self.font_size = if size.is_finite() {
            size.clamp(8.0, 32.0)
        } else {
            DEFAULT_FONT_SIZE
        };
    }

    pub fn set_tree_width(&mut self, width: f32) {
        self.tree_width = if width.is_finite() {
            width.clamp(80.0, 600.0)
        } else {
            DEFAULT_TREE_WIDTH
        };
    }

    pub fn set_memo_vault_path(&mut self, path: &str) {
        self.memo_vault_path.clear();
        self.memo_vault_path.push_str(path);
    }

    pub fn set_selected_work_folder_path(&mut self, path: &str) {
        self.selected_work_folder_path.clear();
        self.selected_work_folder_path.push_str(path);
    }

    pub fn set_work_folder_order_paths(&mut self, paths: Vec<String>) {
        self.work_folder_order_paths = paths;
    }
    pub fn set_memo_group_order(&mut self, paths: Vec<String>) {
        self.memo_group_order = paths;
    }

    /// The old `MemoDataList` entries, in the order YAML keeps them.
    pub fn legacy_memos(&self) -> Vec<LegacyMemo> {
        let Some(Value::Mapping(map)) = field(&self.root, "MemoDataList") else {
            return Vec::new();
        };
        map.values()
            .filter_map(|value| {
                let Value::Mapping(memo) = value else {
                    return None;
                };
                let title = match memo.get(key("Title")) {
                    Some(Value::String(title)) => title.clone(),
                    _ => String::new(),
                };
                let body = match memo.get(key("Memo")) {
                    Some(Value::String(body)) => body.clone(),
                    _ => String::new(),
                };
                Some(LegacyMemo { title, memo: body })
            })
            .collect()
    }

    /// `MemoDataList` exists and has entries, even if they are null.
    pub fn has_legacy_memo_data(&self) -> bool {
        matches!(
            field(&self.root, "MemoDataList"),
            Some(Value::Mapping(map)) if !map.is_empty()
        )
    }

    pub fn selected_path_matches(&self, path: &str) -> bool {
        fn normalized(path: &str) -> String {
            let path = path.replace('\\', "/");
            let path = path.strip_prefix("./").unwrap_or(&path);
            path.to_lowercase()
        }
        normalized(&self.selected_memo_relative_path) == normalized(path)
    }

    /// The vault path without consulting the environment, so callers can
    /// resolve a stored path deterministically.
    pub fn resolve_vault_path_from(data_root: &Path, stored: &str) -> PathBuf {
        if stored.trim().is_empty() {
            return data_root.join(VAULT_DIR);
        }
        let path = PathBuf::from(stored);
        if is_legacy_default_vault(stored, &path) {
            return data_root.join(VAULT_DIR);
        }
        if path.is_absolute() || has_windows_absolute_prefix(stored) {
            return path;
        }
        data_root.join(path)
    }

    pub fn resolve_vault_path_for(&self, data_root: &Path) -> PathBuf {
        let stored = expand_environment(&self.memo_vault_path);
        Self::resolve_vault_path_from(data_root, &stored)
    }

    pub fn vault_path(&self) -> PathBuf {
        self.resolve_vault_path_for(&crate::config::data_dir())
    }
}

fn is_legacy_default_vault(stored: &str, path: &Path) -> bool {
    if !(path.is_absolute() || has_windows_absolute_prefix(stored)) {
        return false;
    }
    let normalized = stored.replace('\\', "/");
    let mut parts = normalized
        .split('/')
        .filter(|part| !part.is_empty() && *part != ".")
        .rev();
    let last = parts.next();
    let parent = parts.next();
    matches!(last, Some(last) if last.eq_ignore_ascii_case(VAULT_DIR))
        && matches!(parent, Some(parent) if parent.eq_ignore_ascii_case("ScrollPocket")
            || parent.eq_ignore_ascii_case("ScrollPocket2"))
}

/// `Path::is_absolute` on Windows, plus the same forms when a test or a
/// conversion sees a Windows path on another system.
fn has_windows_absolute_prefix(path: &str) -> bool {
    let bytes = path.as_bytes();
    let drive = bytes.len() >= 3
        && bytes[0].is_ascii_alphabetic()
        && bytes[1] == b':'
        && (bytes[2] == b'\\' || bytes[2] == b'/');
    drive || path.starts_with("\\\\") || path.starts_with("//")
}

fn expand_environment(text: &str) -> String {
    expand_environment_with(text, |name| std::env::var_os(name))
}

fn expand_environment_with(text: &str, env: impl Fn(&str) -> Option<OsString>) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(start) = rest.find('%') {
        out.push_str(&rest[..start]);
        let after_start = &rest[start + 1..];
        let Some(end) = after_start.find('%') else {
            out.push_str(&rest[start..]);
            return out;
        };
        let name = &after_start[..end];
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

/// A module-level form for callers that prefer it.
pub fn resolve_vault_path_from(data_root: &Path, stored: &str) -> PathBuf {
    MemoSettings::resolve_vault_path_from(data_root, stored)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};

    static NEXT_DIR: AtomicUsize = AtomicUsize::new(0);

    struct TestDir(PathBuf);

    impl TestDir {
        fn new(label: &str) -> TestDir {
            let sequence = NEXT_DIR.fetch_add(1, Ordering::Relaxed);
            let path = std::env::temp_dir().join(format!(
                "scrollpocket2-memo-settings-{label}-{}-{sequence}",
                std::process::id()
            ));
            let _ = std::fs::remove_dir_all(&path);
            std::fs::create_dir_all(&path).unwrap();
            TestDir(path)
        }

        fn path(&self) -> &Path {
            &self.0
        }
    }

    impl Drop for TestDir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }
    fn assert_defaults(setting: &MemoSettings) {
        assert_eq!(setting.memo_vault_path, "");
        assert_eq!(setting.selected_memo_relative_path, "");
        assert_eq!(setting.font_size, 13.0);
        assert_eq!(setting.tree_width, 200.0);
        assert_eq!(setting.save_delay_ms, 800);
        assert_eq!(setting.preview_delay_ms, 350);
        assert!(setting.large_document_preview_disabled);
        assert!(setting.force_edit_mode_on_activate);
    }

    #[test]
    fn defaults_are_portable_and_values_are_clamped() {
        let setting = MemoSettings::default();
        assert_eq!(setting.memo_vault_path, "");
        assert_eq!(setting.selected_memo_relative_path, "");
        assert_eq!(setting.font_size, 13.0);
        assert_eq!(setting.tree_width, 200.0);
        assert_eq!(setting.save_delay_ms, 800);
        assert_eq!(setting.preview_delay_ms, 350);
        assert!(setting.large_document_preview_disabled);
        assert!(setting.force_edit_mode_on_activate);

        let setting = MemoSettings::parse(
            "MemoFontSize: 99\n\
             MemoTreeWidth: 10\n\
             MemoSaveDelayMilliseconds: -5\n\
             MemoPreviewDelayMilliseconds: 9000\n\
             MemoLargeDocumentPreviewDisabled: false\n\
             MemoForceEditModeOnActivate: false\n",
        )
        .unwrap();
        assert_eq!(setting.font_size, 32.0);
        assert_eq!(setting.tree_width, 80.0);
        assert_eq!(setting.save_delay_ms, 200);
        assert_eq!(setting.preview_delay_ms, 2000);
        assert!(!setting.large_document_preview_disabled);
        assert!(!setting.force_edit_mode_on_activate);

        let setting = MemoSettings::parse("MemoFontSize: .nan\nMemoTreeWidth: 100000\n").unwrap();
        assert_eq!(setting.font_size, 13.0);
        assert_eq!(setting.tree_width, 600.0);
    }

    #[test]
    fn a_missing_file_gives_defaults_at_that_path() {
        let dir = TestDir::new("missing");
        let file = dir.path().join(CONFIG_DIR).join(FILE_NAME);
        let setting = MemoSettings::load(file.clone());
        assert_defaults(&setting);
        assert_eq!(setting.file, file);
        assert!(!file.exists());

        setting.save().unwrap();
        assert!(file.is_file());
        let loaded = MemoSettings::load(file);
        assert_eq!(loaded.font_size, 13.0);
        assert_eq!(loaded.memo_vault_path, "");
    }

    #[test]
    fn unknown_values_and_first_generation_fields_survive_changes() {
        let text = r#"MemoVaultPath: D:\MemoData
MemoStorageVersion: 2
MemoListWidth: 177
SelectedMemoTabPath: Work
LocalMemoWorkFolderPaths:
  - D:\Work
MemoDataList:
  a-guid:
    Title: Keep me
    Nested:
      Values: [one, two]
CustomTop:
  Enabled: true
  List:
    - name: unknown
      value: 42
"#;
        let original = MemoSettings::parse(text).unwrap();
        let mut changed = original.clone();
        changed.set_selected_memo_relative_path("Work\\note.md");
        changed.set_font_size(18.0);
        changed.set_tree_width(240.0);

        let written = changed.to_yaml().unwrap();
        let reparsed = MemoSettings::parse(&written).unwrap();
        assert_eq!(reparsed.selected_memo_relative_path, "Work\\note.md");
        assert_eq!(reparsed.font_size, 18.0);
        assert_eq!(reparsed.tree_width, 240.0);
        assert_eq!(reparsed.memo_vault_path, r"D:\MemoData");
        assert_eq!(reparsed.selected_memo_relative_path, "Work\\note.md");
        for name in [
            "MemoDataList",
            "MemoStorageVersion",
            "MemoListWidth",
            "SelectedMemoTabPath",
            "LocalMemoWorkFolderPaths",
            "CustomTop",
        ] {
            assert_eq!(
                field(&reparsed.root, name),
                field(&original.root, name),
                "{name}"
            );
        }
    }

    #[test]
    fn key_names_are_case_sensitive() {
        let setting = MemoSettings::parse(
            "memovaultpath: lower\nMemoVaultPath: exact\nmemofontsize: 30\nMemoFontSize: 15\n",
        )
        .unwrap();
        assert_eq!(setting.memo_vault_path, "exact");
        assert_eq!(setting.font_size, 15.0);
        let reparsed = MemoSettings::parse(&setting.to_yaml().unwrap()).unwrap();
        assert_eq!(
            field(&reparsed.root, "memovaultpath").and_then(Value::as_str),
            Some("lower")
        );
        assert_eq!(
            field(&reparsed.root, "memofontsize").and_then(Value::as_i64),
            Some(30)
        );
    }

    #[test]
    fn vault_paths_are_resolved_without_the_environment() {
        let dir = TestDir::new("paths");
        let data = dir.path().join("data");
        let default = data.join(VAULT_DIR);
        assert_eq!(MemoSettings::resolve_vault_path_from(&data, ""), default);
        assert_eq!(
            MemoSettings::resolve_vault_path_from(&data, "MemoVault"),
            default
        );
        assert_eq!(
            resolve_vault_path_from(&data, "Work/Notes"),
            data.join("Work").join("Notes")
        );
        assert_eq!(
            MemoSettings::resolve_vault_path_from(&data, "ScrollPocket/MemoVault"),
            data.join("ScrollPocket").join("MemoVault")
        );

        let custom = dir.path().join("somewhere-else");
        assert_eq!(
            MemoSettings::resolve_vault_path_from(&data, &custom.to_string_lossy()),
            custom
        );
        for (vendor, vault) in [
            ("ScrollPocket", "MemoVault"),
            ("ScrollPocket2", "MemoVault"),
            ("scrollpocket", "memovault"),
            ("SCROLLPOCKET2", "MEMOVAULT"),
        ] {
            let old = dir.path().join(vendor).join(vault);
            assert_eq!(
                MemoSettings::resolve_vault_path_from(&data, &old.to_string_lossy()),
                default
            );
        }

        let setting = MemoSettings {
            memo_vault_path: "Work".to_string(),
            ..MemoSettings::default()
        };
        assert_eq!(setting.resolve_vault_path_for(&data), data.join("Work"));
    }

    #[test]
    fn environment_is_expanded_before_resolving_the_path() {
        let dir = TestDir::new("environment");
        let data = dir.path().join("data");
        let expanded =
            expand_environment_with(r"%MEMO_TEST_ROOT%\ScrollPocket\MemoVault", |name| {
                assert_eq!(name, "MEMO_TEST_ROOT");
                Some(OsString::from(r"D:\FirstGeneration"))
            });
        assert_eq!(
            MemoSettings::resolve_vault_path_from(&data, &expanded),
            data.join(VAULT_DIR)
        );

        let unchanged = expand_environment_with("%NOT_SET_ANYWHERE%\\MemoVault", |_| None);
        assert_eq!(unchanged, "%NOT_SET_ANYWHERE%\\MemoVault");
    }

    #[test]
    fn a_bom_is_accepted_and_bad_yaml_is_put_aside() {
        let setting =
            MemoSettings::parse("\u{feff}MemoFontSize: 17\nMemoVaultPath: Work\n").unwrap();
        assert_eq!(setting.font_size, 17.0);
        assert_eq!(setting.memo_vault_path, "Work");
        assert!(MemoSettings::parse("MemoFontSize: [\n").is_err());
        assert!(MemoSettings::parse("- not\n- a mapping\n").is_err());

        let dir = TestDir::new("bad");
        let file = dir.path().join(FILE_NAME);
        std::fs::write(&file, "MemoFontSize: [\n").unwrap();
        let setting = MemoSettings::load(file.clone());
        assert!(!setting.load_failed());
        assert_defaults(&setting);
        assert_eq!(setting.file, file);
        let bad = file.with_extension("yaml.bad");
        assert_eq!(std::fs::read_to_string(bad).unwrap(), "MemoFontSize: [\n");
        assert!(!file.exists());
    }

    #[test]
    fn selected_paths_match_across_separators_and_case() {
        let mut setting = MemoSettings::default();
        setting.set_selected_memo_relative_path("Work\\Note.md");
        assert!(setting.selected_path_matches("work/note.MD"));
        assert!(setting.selected_path_matches("./Work/Note.md"));
        assert!(!setting.selected_path_matches("Work/Other.md"));
    }

    #[test]
    fn expanded_groups_round_trip_per_work_folder_and_keep_empty_lists() {
        let setting = MemoSettings::parse(
            "MemoExpandedGroupsByWorkFolder:\n  D:\\Work\\Two: []\n  D:\\Work\\One:\n    - B\n    - A\n",
        )
        .unwrap();
        assert_eq!(
            setting
                .memo_expanded_groups_by_work_folder
                .get(r"D:\Work\One"),
            Some(&vec!["B".to_string(), "A".to_string()])
        );
        assert_eq!(
            setting
                .memo_expanded_groups_by_work_folder
                .get(r"D:\Work\Two"),
            Some(&Vec::new())
        );

        let written = setting.to_yaml().unwrap();
        let one = written.find(r"D:\Work\One").unwrap();
        let two = written.find(r"D:\Work\Two").unwrap();
        assert!(one < two, "work folders are sorted");
        let a = written.find("- A").unwrap();
        let b = written.find("- B").unwrap();
        assert!(a < b, "group paths are sorted");
        assert!(written.contains("[]"), "an empty list is written");

        let reparsed = MemoSettings::parse(&written).unwrap();
        let mut expected = BTreeMap::new();
        expected.insert(
            r"D:\Work\One".to_string(),
            vec!["A".to_string(), "B".to_string()],
        );
        expected.insert(r"D:\Work\Two".to_string(), Vec::new());
        assert_eq!(reparsed.memo_expanded_groups_by_work_folder, expected);
    }

    #[test]
    fn expanded_groups_of_work_folders_stay_separate() {
        let mut setting = MemoSettings::default();
        setting
            .memo_expanded_groups_by_work_folder
            .insert("D:\\One".into(), vec!["A".into()]);
        setting
            .memo_expanded_groups_by_work_folder
            .insert("D:\\Two".into(), vec!["B".into()]);
        let reparsed = MemoSettings::parse(&setting.to_yaml().unwrap()).unwrap();
        assert_eq!(
            reparsed.memo_expanded_groups_by_work_folder.get("D:\\One"),
            Some(&vec!["A".to_string()])
        );
        assert_eq!(
            reparsed.memo_expanded_groups_by_work_folder.get("D:\\Two"),
            Some(&vec!["B".to_string()])
        );
    }

    #[test]
    fn expanded_groups_ignore_values_of_the_wrong_type() {
        let setting = MemoSettings::parse("MemoExpandedGroupsByWorkFolder: 42\n").unwrap();
        assert!(setting.memo_expanded_groups_by_work_folder.is_empty());

        let setting = MemoSettings::parse(
            "MemoExpandedGroupsByWorkFolder:\n  D:\\Work: nope\n  D:\\Mixed:\n    - A\n    - 3\n  D:\\Good:\n    - B\n",
        )
        .unwrap();
        assert_eq!(setting.memo_expanded_groups_by_work_folder.len(), 1);
        assert_eq!(
            setting.memo_expanded_groups_by_work_folder.get(r"D:\Good"),
            Some(&vec!["B".to_string()])
        );
    }

    #[test]
    fn an_unreadable_settings_file_is_not_saved_over() {
        let dir = TestDir::new("readfail");
        let file = dir.path().join(FILE_NAME);
        std::fs::create_dir(&file).unwrap();
        let setting = MemoSettings::load(file.clone());
        assert!(setting.load_failed());
        let err = setting.save().unwrap_err();
        assert!(err.to_string().contains("could not be read"), "{err}");
        assert!(setting.save_to(&file).is_err());
    }

    #[test]
    fn a_damaged_settings_file_is_kept_when_the_bad_rename_fails() {
        let dir = TestDir::new("badrename");
        let file = dir.path().join(FILE_NAME);
        let broken = b"MemoFontSize: [\n";
        std::fs::write(&file, broken).unwrap();
        let bad = file.with_extension("yaml.bad");
        std::fs::create_dir(&bad).unwrap();
        std::fs::write(bad.join("occupied"), b"keep").unwrap();
        let setting = MemoSettings::load(file.clone());
        assert!(setting.load_failed());
        assert!(setting.save().unwrap_err().to_string().contains("could not be read"));
        assert_eq!(std::fs::read(&file).unwrap(), broken);
    }

    #[test]
    fn a_missing_settings_file_can_be_saved() {
        let dir = TestDir::new("missing-save");
        let file = dir.path().join(FILE_NAME);
        let setting = MemoSettings::load(file.clone());
        assert!(!setting.load_failed());
        setting.save().unwrap();
        assert!(file.is_file());
    }

    #[test]
    fn a_non_utf8_settings_file_is_not_saved_over() {
        let dir = TestDir::new("lossy");
        let file = dir.path().join(FILE_NAME);
        let original = b"MemoVaultPath: \x82\xa0\nMemoStorageVersion: 2\n";
        std::fs::write(&file, original).unwrap();
        let setting = MemoSettings::load(file.clone());
        assert!(setting.load_failed());
        assert!(setting.save().is_err());
        assert_eq!(std::fs::read(&file).unwrap(), original);
    }
}
