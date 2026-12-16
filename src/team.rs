//! Team mode: one optional file-server root, used only while it is enabled.
//!
//! The first generation kept its joined teams in `Config\TeamSetting.yaml`.
//! ScrollPocket2 keeps the switch and the root in `config.toml`; when the
//! root is empty, an enabled team mode can still use the first joined team of
//! the old file. Nothing here is called while team mode is off.

use std::ffi::OsString;
use std::fs;
use std::path::{Path, PathBuf};

use serde::Deserialize;

use crate::config::TeamCfg;

pub const TEAM_FILE_PREFIX: &str = "team_";
pub const TEAM_SETTING_FILE: &str = "TeamSetting.yaml";
const CONFIG_DIR: &str = "Config";
const PACKS_DIR: &str = "Packs";
const FAVORITE_DIR: &str = "FavoriteData";
const FAVORITE_SETTING_FILE: &str = "FavoriteSetting.yaml";

/// What the Settings window says about the configured root.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Connection {
    Disabled,
    NotSet,
    Reachable,
    Unreachable,
}

impl Connection {
    pub fn is_reachable(self) -> bool {
        self == Connection::Reachable
    }
}

/// A path from config, expanded enough for a person typing it.
///
/// Relative paths belong to the data folder, like the first generation's
/// portable paths. Windows absolute forms are recognised on every host so a
/// config can be tested or inspected on another system.
pub fn resolve_root_from(data_root: &Path, stored: &str) -> Option<PathBuf> {
    resolve_root_with(data_root, stored, |name| std::env::var_os(name))
}

fn resolve_root_with(
    data_root: &Path,
    stored: &str,
    env: impl Fn(&str) -> Option<OsString>,
) -> Option<PathBuf> {
    let stored = expand_environment_with(stored.trim(), env);
    let stored = stored.trim();
    if stored.is_empty() {
        return None;
    }
    let path = PathBuf::from(stored);
    if path.is_absolute() || has_windows_absolute_prefix(stored) || stored.starts_with("\\\\") {
        Some(path)
    } else {
        Some(data_root.join(path))
    }
}

/// `Path::is_absolute` on Windows, plus the same forms on another system.
fn has_windows_absolute_prefix(path: &str) -> bool {
    let bytes = path.as_bytes();
    (bytes.len() >= 3 && bytes[0].is_ascii_alphabetic() && bytes[1] == b':' && (bytes[2] == b'\\' || bytes[2] == b'/'))
        || path.starts_with("\\\\")
}

fn expand_environment_with(text: &str, env: impl Fn(&str) -> Option<OsString>) -> String {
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
        if name.is_empty() {
            out.push_str("%%");
        } else if let Some(value) = env(name) {
            out.push_str(&value.to_string_lossy());
        } else {
            out.push('%');
            out.push_str(name);
            out.push('%');
        }
        rest = &after[end + 1..];
    }
    out.push_str(rest);
    out
}

/// The root from the first generation's local `TeamSetting.yaml`, if there is
/// one. An explicitly configured root wins over this.
pub fn legacy_root_from(data_root: &Path) -> Option<PathBuf> {
    let file = data_root.join(CONFIG_DIR).join(TEAM_SETTING_FILE);
    let text = fs::read_to_string(file).ok()?;
    let setting: LegacyTeamSetting = serde_yaml::from_str(text.strip_prefix('\u{feff}').unwrap_or(&text)).ok()?;
    setting
        .joined_teams
        .iter()
        .find(|team| team.is_enabled && !team.team_root_path.trim().is_empty())
        .and_then(|team| resolve_root_from(data_root, &team.team_root_path))
        .or_else(|| resolve_root_from(data_root, &setting.team_root_path))
}

/// The active root, or `None` without touching the file system when team
/// mode is disabled.
pub fn active_root(cfg: &TeamCfg) -> Option<PathBuf> {
    if !cfg.enabled {
        return None;
    }
    active_root_in(&crate::config::data_dir(), cfg)
}

pub fn active_root_in(data_root: &Path, cfg: &TeamCfg) -> Option<PathBuf> {
    if !cfg.enabled {
        return None;
    }
    if cfg.root_path.trim().is_empty() {
        legacy_root_from(data_root)
    } else {
        resolve_root_from(data_root, &cfg.root_path)
    }
}

/// Connection state without any file-server access while disabled.
pub fn connection(cfg: &TeamCfg) -> Connection {
    if !cfg.enabled {
        return Connection::Disabled;
    }
    connection_in(&crate::config::data_dir(), cfg)
}

pub fn connection_in(data_root: &Path, cfg: &TeamCfg) -> Connection {
    if !cfg.enabled {
        return Connection::Disabled;
    }
    match active_root_in(data_root, cfg) {
        None => Connection::NotSet,
        Some(root) if path_is_reachable(&root) => Connection::Reachable,
        Some(_) => Connection::Unreachable,
    }
}

pub fn path_is_reachable(path: &Path) -> bool {
    fs::metadata(path).is_ok_and(|meta| meta.is_dir())
}

/// `<root>\Packs\Favorite\FavoriteData`, the shared favorite folder.
pub fn favorite_dir(root: &Path) -> PathBuf {
    root.join(PACKS_DIR).join("Favorite").join(FAVORITE_DIR)
}

/// `<root>\Packs\Memo\Vault`, the team's Work folder.
pub fn memo_vault(root: &Path) -> PathBuf {
    root.join(PACKS_DIR).join("Memo").join("Vault")
}

/// `<root>\Packs\Todo\Todo.yaml`.
pub fn todo_file(root: &Path) -> PathBuf {
    root.join(PACKS_DIR).join("Todo").join("Todo.yaml")
}

/// `<root>\Packs\Calendar\Calendar.yaml`.
pub fn calendar_file(root: &Path) -> PathBuf {
    root.join(PACKS_DIR).join("Calendar").join("Calendar.yaml")
}

/// Existing layouts this version understands, best first. The first-gen
/// paths are the ones written.
pub fn memo_vault_candidates(root: &Path) -> Vec<PathBuf> {
    vec![
        memo_vault(root),
        root.join("MemoVault"),
        root.join("Memo"),
        root.join("Vault"),
        root.to_path_buf(),
    ]
}

pub fn todo_file_candidates(root: &Path) -> Vec<PathBuf> {
    vec![
        todo_file(root),
        root.join("Todo.yaml"),
        root.join(CONFIG_DIR).join("TodoSetting.yaml"),
    ]
}

pub fn calendar_file_candidates(root: &Path) -> Vec<PathBuf> {
    vec![
        calendar_file(root),
        root.join("Calendar.yaml"),
        root.join(CONFIG_DIR).join("CalendarSetting.yaml"),
    ]
}

fn first_existing(paths: Vec<PathBuf>) -> Option<PathBuf> {
    paths.into_iter().find(|path| path.is_file())
}

/// Where the team's memo Work folder is read from. The first-gen location is
/// used for a new one.
pub fn existing_memo_vault(root: &Path) -> PathBuf {
    memo_vault_candidates(root)
        .into_iter()
        .find(|path| path.is_dir())
        .unwrap_or_else(|| memo_vault(root))
}

pub fn existing_todo_file(root: &Path) -> PathBuf {
    first_existing(todo_file_candidates(root)).unwrap_or_else(|| todo_file(root))
}

pub fn existing_calendar_file(root: &Path) -> PathBuf {
    first_existing(calendar_file_candidates(root)).unwrap_or_else(|| calendar_file(root))
}

/// Team favourite files under `root`, without reading their contents.
///
/// Known first-gen shared folders also accept GUID-named tab files. In the
/// team root itself only `team_*.yaml` is considered, so a folder containing
/// unrelated YAML is never mistaken for team data.
pub fn discover_favorite_files(root: &Path) -> Vec<PathBuf> {
    let mut out = Vec::new();
    let shared = favorite_dir(root);
    if shared.is_dir() {
        push_shared_favorites(&shared, &mut out);
    }

    let direct_shared = root.join(FAVORITE_DIR);
    if direct_shared.is_dir() && direct_shared != shared {
        push_shared_favorites(&direct_shared, &mut out);
    }

    // A root that is itself a favourite folder is a common file-server setup.
    if root.is_dir()
        && root.file_name().is_some_and(|name| name.eq_ignore_ascii_case(FAVORITE_DIR))
        && !out.iter().any(|path| path.parent() == Some(root))
    {
        push_shared_favorites(root, &mut out);
    }

    // The deliberately small root-level convention: team_*.yaml.
    if root.is_dir() {
        push_team_favorites(root, &mut out);
    }
    let mut seen = std::collections::HashSet::new();
    out.retain(|path| seen.insert(path.clone()));
    out
}

fn push_shared_favorites(dir: &Path, out: &mut Vec<PathBuf>) {
    let start = out.len();
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    for path in entries.flatten().map(|entry| entry.path()) {
        if !path.is_file() {
            continue;
        }
        let Some(name) = path.file_name().and_then(|name| name.to_str()) else {
            continue;
        };
        if is_team_favorite_name(name) || is_guid_yaml_name(name) {
            out.push(path);
        }
    }
    out[start..].sort();
    order_from_favorite_setting(dir, start, out);
    order_from_order_json(dir, start, out);
}

fn push_team_favorites(dir: &Path, out: &mut Vec<PathBuf>) {
    let start = out.len();
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    for path in entries.flatten().map(|entry| entry.path()) {
        if !path.is_file() {
            continue;
        }
        let Some(name) = path.file_name().and_then(|name| name.to_str()) else {
            continue;
        };
        if is_team_favorite_name(name) {
            out.push(path);
        }
    }
    out[start..].sort();
}

/// The order recorded by `FavoriteSetting.yaml`, when present, is applied
/// without trusting the paths it contains: a file server may have moved.
fn order_from_favorite_setting(dir: &Path, start: usize, out: &mut Vec<PathBuf>) {
    let file = dir.join(FAVORITE_SETTING_FILE);
    let Ok(text) = fs::read_to_string(file) else {
        return;
    };
    let Ok(value) = serde_yaml::from_str::<serde_yaml::Value>(&text) else {
        return;
    };
    let Some(list) = value
        .as_mapping()
        .and_then(|map| map.get(serde_yaml::Value::String("FavoriteTabList".into())))
        .and_then(serde_yaml::Value::as_mapping)
    else {
        return;
    };
    let mut ordered = Vec::new();
    for key in list.keys() {
        let Some(id) = key.as_str() else {
            continue;
        };
        let Some(stem) = guid_stem(id) else {
            continue;
        };
        if let Some(path) = out[start..]
            .iter()
            .find(|path| {
                path.file_stem()
                    .and_then(|name| name.to_str())
                    .is_some_and(|name| name.eq_ignore_ascii_case(&stem))
            })
            .cloned()
        {
            ordered.push(path);
        }
    }
    if ordered.is_empty() {
        return;
    }
    let mut rest = out.split_off(start);
    for path in ordered {
        if let Some(at) = rest.iter().position(|item| item == &path) {
            out.push(rest.remove(at));
        }
    }
    out.extend(rest);
}

fn order_from_order_json(dir: &Path, start: usize, out: &mut Vec<PathBuf>) {
    let Ok(bytes) = fs::read(dir.join("order.json")) else {
        return;
    };
    let Ok(names) = serde_json::from_slice::<Vec<String>>(&bytes) else {
        return;
    };
    if names.is_empty() {
        return;
    }
    let mut rest = out.split_off(start);
    for name in names {
        let lower = name.to_lowercase();
        if let Some(at) = rest.iter().position(|path| {
            path.file_name()
                .unwrap_or_default()
                .to_string_lossy()
                .to_lowercase()
                == lower
        }) {
            out.push(rest.remove(at));
        }
    }
    out.extend(rest);
}

fn guid_stem(text: &str) -> Option<String> {
    let compact: String = text.chars().filter(|c| *c != '-' && *c != '{' && *c != '}').collect();
    (compact.len() == 32 && compact.chars().all(|c| c.is_ascii_hexdigit())).then_some(compact.to_lowercase())
}

/// The `TeamId` of the team's `Team.yaml`, if it is a GUID.
pub fn team_id(root: &Path) -> Option<String> {
    let text = fs::read_to_string(root.join("Team.yaml")).ok()?;
    let value: serde_yaml::Value =
        serde_yaml::from_str(text.strip_prefix('\u{feff}').unwrap_or(&text)).ok()?;
    let id = value
        .as_mapping()?
        .get(serde_yaml::Value::String("TeamId".into()))?
        .as_str()?;
    guid_stem(id)
}

/// Does a local `team_<team>_<tab>.yaml` cache belong to `root`?
///
/// Without a Team.yaml there is no way to tell teams apart, so the cache is
/// kept. A file without the two GUID parts is the simpler team_*.yaml form
/// and belongs to the configured root too.
pub fn local_cache_belongs_to(root: &Path, local: &Path) -> bool {
    local_cache_belongs_to_team_id(team_id(root).as_deref(), local)
}

/// `local_cache_belongs_to` with the TeamId read once for a folder of caches.
pub fn local_cache_belongs_to_team_id(root_id: Option<&str>, local: &Path) -> bool {
    let Some(root_id) = root_id else {
        return true;
    };
    let Some(stem) = local.file_stem().and_then(|stem| stem.to_str()) else {
        return true;
    };
    let Some(rest) = stem.strip_prefix(TEAM_FILE_PREFIX) else {
        return true;
    };
    let Some((team, _)) = rest.split_once('_') else {
        return true;
    };
    match guid_stem(team) {
        Some(team_id) => team_id == root_id,
        None => true,
    }
}

fn is_guid_yaml_name(name: &str) -> bool {
    let path = Path::new(name);
    let Some(ext) = path.extension().and_then(|ext| ext.to_str()) else {
        return false;
    };
    if !ext.eq_ignore_ascii_case("yaml") && !ext.eq_ignore_ascii_case("yml") {
        return false;
    }
    path.file_stem()
        .and_then(|stem| stem.to_str())
        .and_then(guid_stem)
        .is_some()
}

pub fn is_team_favorite_name(name: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    lower.starts_with(TEAM_FILE_PREFIX)
        && (lower.ends_with(".yaml") || lower.ends_with(".yml"))
}

/// The old local cache next to the personal tabs: `team_<team>_<tab>.yaml`.
pub fn local_favorite_cache_dir(data_root: &Path) -> PathBuf {
    data_root.join(FAVORITE_DIR)
}

pub fn discover_local_favorite_caches(data_root: &Path) -> Vec<PathBuf> {
    let dir = local_favorite_cache_dir(data_root);
    let mut out = Vec::new();
    if dir.is_dir() {
        push_team_favorites(&dir, &mut out);
    }
    out.sort();
    out
}

/// The shared file a local `team_<team>_<tab>.yaml` cache belongs to.
pub fn shared_path_for_local_cache(root: &Path, local: &Path) -> Option<PathBuf> {
    let stem = local.file_stem()?.to_str()?;
    let rest = stem.strip_prefix(TEAM_FILE_PREFIX)?;
    let (_, tab) = rest.split_once('_')?;
    if tab.is_empty() {
        return None;
    }
    let file = format!("{tab}.yaml");
    let shared = favorite_dir(root).join(&file);
    if shared.is_file() {
        return Some(shared);
    }
    let direct = root.join(FAVORITE_DIR).join(&file);
    if direct.is_file() {
        return Some(direct);
    }
    // Keep the first-gen destination for a save even if it isn't there yet.
    Some(shared)
}

#[derive(Clone, Debug, Default, Deserialize)]
struct LegacyTeamSetting {
    #[serde(rename = "TeamRootPath", default)]
    team_root_path: String,
    #[serde(rename = "JoinedTeams", default)]
    joined_teams: Vec<LegacyTeamMembership>,
}

#[derive(Clone, Debug, Default, Deserialize)]
struct LegacyTeamMembership {
    #[serde(rename = "TeamRootPath", default)]
    team_root_path: String,
    #[serde(rename = "IsEnabled", default = "yes")]
    is_enabled: bool,
}

fn yes() -> bool {
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_dir(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "scrollpocket2-team-{name}-{}-{:?}",
            std::process::id(),
            std::thread::current().id()
        ));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn a_disabled_team_never_resolves_a_path() {
        let cfg = TeamCfg { enabled: false, root_path: "\\\\server\\share\\team".into(), display_name: String::new() };
        assert_eq!(active_root_in(Path::new("unused"), &cfg), None);
        assert_eq!(connection_in(Path::new("unused"), &cfg), Connection::Disabled);
    }

    #[test]
    fn paths_are_trimmed_and_relative_paths_belong_to_the_data_folder() {
        let data = Path::new("data-root");
        assert_eq!(
            resolve_root_with(data, "  TeamRoot  ", |_| None),
            Some(data.join("TeamRoot"))
        );
        assert_eq!(resolve_root_with(data, "   ", |_| None), None);
        assert_eq!(
            resolve_root_with(data, "%TEAM_ROOT%", |name| {
                (name == "TEAM_ROOT").then(|| OsString::from("resolved"))
            }),
            Some(data.join("resolved"))
        );
    }

    #[test]
    fn windows_and_unc_paths_are_not_made_relative() {
        let data = Path::new("data-root");
        for path in [r"C:\Teams\Sales", r"\\server\share\Sales"] {
            assert_eq!(
                resolve_root_with(data, path, |_| None),
                Some(PathBuf::from(path))
            );
        }
    }

    #[test]
    fn the_first_joined_team_of_the_old_setting_is_a_fallback() {
        let data = temp_dir("legacy");
        fs::create_dir_all(data.join(CONFIG_DIR)).unwrap();
        fs::write(
            data.join(CONFIG_DIR).join(TEAM_SETTING_FILE),
            "TeamRootPath: ''\nJoinedTeams:\n  - TeamRootPath: '\\\\server\\share\\old'\n    IsEnabled: true\n",
        )
        .unwrap();
        let cfg = TeamCfg { enabled: true, root_path: String::new(), display_name: String::new() };
        assert_eq!(
            legacy_root_from(&data),
            Some(PathBuf::from(r"\\server\share\old"))
        );
        assert_eq!(active_root_in(&data, &cfg), legacy_root_from(&data));
        let _ = fs::remove_dir_all(&data);
    }

    #[test]
    fn team_favorite_discovery_uses_temp_dirs_and_only_team_files_at_the_root() {
        let root = temp_dir("favorites");
        let shared = favorite_dir(&root);
        fs::create_dir_all(&shared).unwrap();
        fs::create_dir_all(root.join(FAVORITE_DIR)).unwrap();
        let first = root.join("team_sales.yaml");
        let second = shared.join("team_shared.yml");
        let guid = shared.join("0123456789abcdef0123456789abcdef.yaml");
        let direct = root.join(FAVORITE_DIR).join("team_local.yaml");
        for path in [&first, &second, &guid, &direct] {
            fs::write(path, "Name: test\n").unwrap();
        }
        fs::write(shared.join("FavoriteSetting.yaml"), "FavoriteTabList: {}\n").unwrap();
        fs::write(root.join("unrelated.yaml"), "Name: no\n").unwrap();
        fs::write(root.join(FAVORITE_DIR).join("personal.yaml"), "Name: no\n").unwrap();

        let found = discover_favorite_files(&root);
        assert!(found.contains(&first), "{found:?}");
        assert!(found.contains(&second), "{found:?}");
        assert!(found.contains(&guid), "{found:?}");
        assert!(found.contains(&direct), "{found:?}");
        assert!(!found.iter().any(|path| path.ends_with("unrelated.yaml")), "{found:?}");
        assert!(!found.iter().any(|path| path.ends_with("personal.yaml")), "{found:?}");
        assert!(!found.iter().any(|path| path.ends_with(FAVORITE_SETTING_FILE)), "{found:?}");
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn a_local_team_cache_maps_back_to_the_shared_tab() {
        let root = temp_dir("cache");
        let local = root.join("FavoriteData").join("team_0123_4567.yaml");
        assert_eq!(
            shared_path_for_local_cache(&root, &local),
            Some(favorite_dir(&root).join("4567.yaml"))
        );
        assert_eq!(shared_path_for_local_cache(&root, &root.join("team_only.yaml")), None);
        let _ = fs::remove_dir_all(&root);
    }
    #[test]
    fn local_caches_belong_to_the_team_in_team_yaml() {
        let root = temp_dir("team-id");
        fs::write(
            root.join("Team.yaml"),
            "TeamId: 01234567-89ab-cdef-0123-456789abcdef\nTeamName: Sales\n",
        )
        .unwrap();
        let mine = root.join("team_0123456789abcdef0123456789abcdef_aaaa.yaml");
        let other = root.join("team_ffffffffffffffffffffffffffffffff_bbbb.yaml");
        let simple = root.join("team_sales.yaml");
        assert_eq!(
            team_id(&root).as_deref(),
            Some("0123456789abcdef0123456789abcdef")
        );
        assert!(local_cache_belongs_to(&root, &mine));
        assert!(!local_cache_belongs_to(&root, &other));
        assert!(local_cache_belongs_to(&root, &simple));
        let _ = fs::remove_dir_all(&root);
    }
}