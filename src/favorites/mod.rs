//! The first ScrollPocket's favourites, read from `FavoriteData\*.yaml`.
//!
//! Stage 1 only reads them: tabs, their tree of folders, and the items in
//! each folder. Nothing here writes a favourite file. `team_*.yaml` belongs
//! to team mode, which comes later, and is skipped.

use std::collections::HashMap;
use std::fmt;
use std::path::{Path, PathBuf};

use serde::de::DeserializeOwned;
use serde::Deserialize;

use crate::config::Rgba;
use crate::log;

pub mod launch;
pub mod panel;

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

    /// Kinds whose `FullPath` is a file or folder on disk.
    pub fn has_path(self) -> bool {
        matches!(self, Kind::Dir | Kind::File | Kind::Null)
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
}

/// Remote desktop settings. The password is kept only in memory and never
/// written by ScrollPocket2; the first generation's cmdkey hand-off is in
/// `launch`.
#[derive(Clone, PartialEq, Eq, Default)]
pub struct Rdp {
    pub server: String,
    pub user: String,
    /// Kept only in memory. `Debug` prints it masked.
    pub password: String,
    pub width: i32,
    pub height: i32,
    pub multimon: bool,
    pub credential_delete_wait_seconds: i32,
}

impl Rdp {
    pub fn password(&self) -> &str {
        &self.password
    }

    pub fn has_credential(&self) -> bool {
        !self.user.trim().is_empty() && !self.password.is_empty()
    }
}

impl fmt::Debug for Rdp {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Rdp")
            .field("server", &self.server)
            .field("user", &self.user)
            .field("password", &if self.password.is_empty() { "" } else { "***" })
            .field("width", &self.width)
            .field("height", &self.height)
            .field("multimon", &self.multimon)
            .field("credential_delete_wait_seconds", &self.credential_delete_wait_seconds)
            .finish()
    }
}

#[derive(Clone, Debug, PartialEq)]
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
}

#[derive(Clone, Debug, PartialEq)]
pub struct Folder {
    pub id: String,
    pub name: String,
    pub color: Option<Rgba>,
    pub expanded: bool,
    pub children: Vec<Folder>,
    /// Indexes into `Tab::items`, in the order of the YAML.
    pub items: Vec<usize>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Tab {
    pub id: String,
    pub name: String,
    /// File name, used to keep the selected tab over a reload.
    pub file_name: String,
    pub roots: Vec<Folder>,
    pub items: Vec<Favorite>,
}

/// `text` is one `<guid>.yaml` of the first generation.
pub fn parse_tab(text: &str, file_name: &str) -> Result<Tab, String> {
    // The first generation's StreamWriter may have written a UTF-8 BOM.
    let text = text.strip_prefix('\u{feff}').unwrap_or(text);
    if text.trim().is_empty() {
        return Ok(RawTab::default().into_tab(file_name));
    }
    let raw: RawTab = serde_yaml::from_str(text).map_err(|e| e.to_string())?;
    Ok(raw.into_tab(file_name))
}

/// Reads every personal favourite file, in file-name order. Team files are
/// left for team mode.
pub fn load_tabs_from(dir: &Path) -> Vec<Tab> {
    let mut files: Vec<PathBuf> = match std::fs::read_dir(dir) {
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
    files.sort_by_key(|path| path.file_name().unwrap_or_default().to_string_lossy().to_lowercase());

    let mut tabs = Vec::new();
    for path in files {
        let file_name = path.file_name().unwrap_or_default().to_string_lossy().into_owned();
        match std::fs::read_to_string(&path) {
            Ok(text) => match parse_tab(&text, &file_name) {
                Ok(tab) => tabs.push(tab),
                Err(e) => log::debug(&format!("favourites: cannot read {file_name}: {e}")),
            },
            Err(e) => log::debug(&format!("favourites: cannot read {file_name}: {e}")),
        }
    }
    tabs
}

/// `%APPDATA%\ScrollPocket2\FavoriteData` (or the portable `data` folder).
pub fn load_tabs() -> Vec<Tab> {
    load_tabs_from(&crate::config::data_dir().join("FavoriteData"))
}

/// Every item whose name contains all words, in folder order.
pub fn matching_items(tab: &Tab, query: &str) -> Vec<usize> {
    tab.items
        .iter()
        .enumerate()
        .filter(|(_, item)| name_matches(&item.name, query))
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

impl RawFavorite {
    fn into_favorite(self, key: String, tab_id: &str) -> Favorite {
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
            id: self.id.filter(|id| !id.is_empty()).unwrap_or(key),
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
            rdp: Rdp {
                server: self.rdp_server.unwrap_or_default(),
                user: self.rdp_user.unwrap_or_default(),
                password: self.rdp_password.unwrap_or_default(),
                width: self.rdp_width.unwrap_or(0),
                height: self.rdp_height.unwrap_or(0),
                multimon: self.rdp_multimon.unwrap_or(false),
                credential_delete_wait_seconds: self.rdp_wait.unwrap_or(10),
            },
            folder_id: String::new(),
            folder_name: String::new(),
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

fn entries<T: DeserializeOwned>(map: Option<&serde_yaml::Mapping>) -> Vec<(String, T)> {
    let Some(map) = map else { return Vec::new() };
    map.iter()
        .filter_map(|(key, value)| {
            let key = key.as_str()?.to_string();
            let value = from_yaml_value(value.clone())?;
            Some((key, value))
        })
        .collect()
}

fn data_entries(map: Option<&serde_yaml::Mapping>) -> Vec<(String, Vec<(String, RawFavorite)>)> {
    let Some(map) = map else { return Vec::new() };
    map.iter()
        .filter_map(|(key, value)| {
            let key = key.as_str()?.to_string();
            let items = entries::<RawFavorite>(value.as_mapping()).into_iter().collect();
            Some((key, items))
        })
        .collect()
}

fn build_folder(
    key: String,
    raw: RawTreeItem,
    by_folder: &HashMap<String, Vec<usize>>,
    tab: &mut Tab,
) -> Folder {
    let id = raw.id.filter(|id| !id.is_empty()).unwrap_or_else(|| key.clone());
    let name = raw.name.unwrap_or_default();
    let mut folder = Folder {
        id: id.clone(),
        name: name.clone(),
        color: raw.font_color.as_ref().and_then(RawColorValue::rgba),
        expanded: raw.is_expanded.unwrap_or(true),
        children: Vec::new(),
        items: by_folder.get(&id.to_ascii_lowercase()).cloned().unwrap_or_default(),
    };
    for (child_key, child) in entries::<RawTreeItem>(raw.children.as_ref()) {
        folder.children.push(build_folder(child_key, child, by_folder, tab));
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
    fn into_tab(self, file_name: &str) -> Tab {
        let stem = Path::new(file_name).file_stem().unwrap_or_default().to_string_lossy().into_owned();
        let id = self.id.filter(|id| !id.is_empty()).unwrap_or_else(|| stem.clone());
        let mut tab = Tab {
            id: id.clone(),
            name: self.tab_name.unwrap_or_default(),
            file_name: file_name.to_string(),
            roots: Vec::new(),
            items: Vec::new(),
        };

        let mut by_folder: HashMap<String, Vec<usize>> = HashMap::new();
        for (folder_key, items) in data_entries(self.data_dic.as_ref()) {
            for (item_key, raw) in items {
                let index = tab.items.len();
                tab.items.push(raw.into_favorite(item_key, &id));
                by_folder.entry(folder_key.to_ascii_lowercase()).or_default().push(index);
            }
        }
        let mut roots = Vec::new();
        for (key, raw) in entries::<RawTreeItem>(self.tree_list.as_ref()) {
            roots.push(build_folder(key, raw, &by_folder, &mut tab));
        }
        tab.roots = roots;
        tab
    }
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
        // The stored result and a fresh look are both allowed to say missing.
        assert!(missing.is_missing_with(true));
        assert!(missing.is_missing_with(false));
        assert!(!dir.is_missing_with(true));
        assert!(dir.is_missing_with(false));
    }

    #[test]
    fn search_filters_names_across_the_current_tab() {
        let tab = synthetic();
        let names = |query: &str| {
            matching_items(&tab, query).into_iter().map(|i| tab.items[i].name.as_str()).collect::<Vec<_>>()
        };
        assert_eq!(names(""), ["Projects", "Site", "Desktop", "Gone"]);
        assert_eq!(names("site"), ["Site"]);
        assert_eq!(names("DESK"), ["Desktop"]);
        assert_eq!(names("o"), ["Projects", "Desktop", "Gone"]);
        assert_eq!(names("projects gone"), Vec::<&str>::new());
        assert!(name_matches("Report final", "report FIN"));
        assert!(!name_matches("Report final", "report other"));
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
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("b.yaml"), SYNTHETIC.replace("基本", "Second")).unwrap();
        std::fs::write(dir.join("a.yaml"), SYNTHETIC.replace("基本", "First")).unwrap();
        std::fs::write(dir.join("team_abc_def.yaml"), SYNTHETIC).unwrap();
        std::fs::write(dir.join("notes.txt"), "ignored").unwrap();
        let tabs = load_tabs_from(&dir);
        let names: Vec<&str> = tabs.iter().map(|tab| tab.name.as_str()).collect();
        assert_eq!(names, ["First", "Second"]);
        let _ = std::fs::remove_dir_all(&dir);
    }
}