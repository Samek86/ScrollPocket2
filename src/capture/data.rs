//! The first generation's `Config\CaptureSetting.yaml`.
//!
//! Capture history and its settings are kept in YamlDotNet's shape so an
//! imported file keeps working. Unknown root keys, unknown item fields and
//! unknown setting fields are held as `serde_yaml::Value` and written back.

use std::io;
use std::path::{Path, PathBuf};

use chrono::{DateTime, Local, NaiveDate, NaiveDateTime};
use serde_yaml::{Mapping, Value};

use crate::{kept, log};

pub const FILE_NAME: &str = "CaptureSetting.yaml";
pub const DEFAULT_IMAGE_DIR: &str = "Capture/Images";
pub const DEFAULT_THUMB_DIR: &str = "Capture/Thumbnails";

fn key(name: &str) -> Value {
    Value::String(name.to_string())
}

fn field<'a>(map: &'a Mapping, name: &str) -> Option<&'a Value> {
    map.get(key(name))
}

fn text_of(value: Option<&Value>) -> Option<&str> {
    value.and_then(Value::as_str)
}

fn f64_of(value: Option<&Value>) -> Option<f64> {
    let value = value?;
    value
        .as_f64()
        .or_else(|| value.as_i64().map(|v| v as f64))
        .or_else(|| value.as_u64().map(|v| v as f64))
}

fn bool_of(value: Option<&Value>) -> Option<bool> {
    value.and_then(Value::as_bool)
}

/// The dates YamlDotNet writes, with or without a zone.
pub fn parse_datetime(value: Option<&Value>) -> Option<NaiveDateTime> {
    let s = text_of(value)?;
    if let Ok(dt) = NaiveDateTime::parse_from_str(s, "%Y-%m-%dT%H:%M:%S%.f") {
        return Some(dt);
    }
    if let Ok(dt) = NaiveDateTime::parse_from_str(s, "%Y-%m-%d %H:%M:%S%.f") {
        return Some(dt);
    }
    if let Ok(dt) = DateTime::parse_from_rfc3339(s) {
        return Some(dt.with_timezone(&Local).naive_local());
    }
    NaiveDate::parse_from_str(s, "%Y-%m-%d")
        .ok()
        .and_then(|d| d.and_hms_opt(0, 0, 0))
}

fn now_text() -> String {
    Local::now().format("%Y-%m-%dT%H:%M:%S").to_string()
}

fn now_value() -> Value {
    Value::String(now_text())
}

/// A path as YamlDotNet stores it: relative to the data root when possible.
pub fn portable_path(path: &Path) -> String {
    let root = crate::config::data_dir();
    path.strip_prefix(&root)
        .unwrap_or(path)
        .to_string_lossy()
        .replace('\\', "/")
}

/// A stored path. Relative paths belong to the data root; a first-gen
/// absolute path below its `ScrollPocket` root is mapped to this one.
pub fn resolve_path(stored: &str, default_dir: &str) -> PathBuf {
    let trimmed = stored.trim();
    if trimmed.is_empty() {
        return crate::config::data_dir().join(default_dir);
    }
    let path = Path::new(trimmed);
    if path.is_absolute() {
        if let Some(mapped) = map_first_gen(path) {
            return mapped;
        }
        return path.to_path_buf();
    }
    crate::config::data_dir().join(trimmed.replace('/', "\\"))
}

fn map_first_gen(path: &Path) -> Option<PathBuf> {
    let text = path.to_string_lossy().replace('\\', "/");
    let at = text.to_ascii_lowercase().find("/scrollpocket/")?;
    let rest = &text[at + "/scrollpocket/".len()..];
    Some(crate::config::data_dir().join(rest))
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CaptureStatus {
    Active,
    Archived,
}

impl CaptureStatus {
    pub fn as_str(self) -> &'static str {
        match self {
            CaptureStatus::Active => "Active",
            CaptureStatus::Archived => "Archived",
        }
    }

    fn from_value(value: Option<&Value>) -> CaptureStatus {
        match value {
            Some(Value::String(s)) if s.eq_ignore_ascii_case("archived") => CaptureStatus::Archived,
            Some(Value::String(s)) if s.eq_ignore_ascii_case("active") => CaptureStatus::Active,
            Some(Value::Number(n)) => match n.as_u64() {
                Some(0) => CaptureStatus::Active,
                _ => CaptureStatus::Archived,
            },
            _ => CaptureStatus::Active,
        }
    }
}

/// One `CaptureItemList` entry: the fields YamlDotNet writes plus anything
/// it didn't know, kept verbatim.
#[derive(Clone, Debug)]
pub struct CaptureItem {
    key: Value,
    fields: Mapping,
}

impl CaptureItem {
    fn from_mapping(key: Value, fields: Mapping) -> Option<CaptureItem> {
        text_of(field(&fields, "ID"))
            .filter(|s| !s.is_empty())
            .or_else(|| text_of(Some(&key)).filter(|s| !s.is_empty()))?;
        Some(CaptureItem { key, fields })
    }
    /// A fresh item with the fields the first generation writes.
    pub fn new(id: &str) -> CaptureItem {
        let mut fields = Mapping::new();
        fields.insert(key("ID"), Value::String(id.to_string()));
        fields.insert(key("CreateTime"), now_value());
        fields.insert(key("UpdateTime"), now_value());
        fields.insert(key("IsTopmost"), Value::Bool(true));
        fields.insert(key("Opacity"), Value::Number(serde_yaml::Number::from(1.0)));
        fields.insert(key("Status"), Value::String(CaptureStatus::Active.as_str().to_string()));
        let mut item = CaptureItem { key: Value::String(id.to_string()), fields };
        item.normalize();
        item
    }

    pub fn set_source(&mut self, kind: &str, path: &str) {
        self.fields.insert(key("SourceKind"), Value::String(kind.to_string()));
        self.fields.insert(key("SourcePath"), Value::String(path.to_string()));
    }

    pub fn set_pixel_size(&mut self, width: u32, height: u32) {
        self.fields.insert(key("PixelWidth"), Value::Number(width.into()));
        self.fields.insert(key("PixelHeight"), Value::Number(height.into()));
    }

    pub fn set_original_size(&mut self, width: f64, height: f64) {
        self.fields.insert(key("OriginalWindowWidth"), number(width));
        self.fields.insert(key("OriginalWindowHeight"), number(height));
    }
    pub fn id(&self) -> &str {
        text_of(field(&self.fields, "ID"))
            .filter(|s| !s.is_empty())
            .or_else(|| text_of(Some(&self.key)))
            .unwrap_or("")
    }

    pub fn image_path(&self) -> &str {
        text_of(field(&self.fields, "ImagePath")).unwrap_or("")
    }

    pub fn thumbnail_path(&self) -> &str {
        text_of(field(&self.fields, "ThumbnailPath")).unwrap_or("")
    }

    pub fn source_path(&self) -> &str {
        text_of(field(&self.fields, "SourcePath")).unwrap_or("")
    }

    pub fn source_kind(&self) -> &str {
        text_of(field(&self.fields, "SourceKind")).unwrap_or("")
    }

    pub fn create_time(&self) -> Option<NaiveDateTime> {
        parse_datetime(field(&self.fields, "CreateTime"))
    }

    pub fn update_time(&self) -> Option<NaiveDateTime> {
        parse_datetime(field(&self.fields, "UpdateTime"))
    }

    pub fn pixel_width(&self) -> u32 {
        f64_of(field(&self.fields, "PixelWidth")).unwrap_or(0.0).max(0.0) as u32
    }

    pub fn pixel_height(&self) -> u32 {
        f64_of(field(&self.fields, "PixelHeight")).unwrap_or(0.0).max(0.0) as u32
    }

    pub fn window_left(&self) -> f64 {
        f64_of(field(&self.fields, "WindowLeft")).unwrap_or(120.0)
    }

    pub fn window_top(&self) -> f64 {
        f64_of(field(&self.fields, "WindowTop")).unwrap_or(120.0)
    }

    pub fn window_width(&self) -> f64 {
        f64_of(field(&self.fields, "WindowWidth")).unwrap_or(480.0)
    }

    pub fn window_height(&self) -> f64 {
        f64_of(field(&self.fields, "WindowHeight")).unwrap_or(320.0)
    }

    pub fn original_window_width(&self) -> f64 {
        f64_of(field(&self.fields, "OriginalWindowWidth")).unwrap_or_else(|| self.window_width())
    }

    pub fn original_window_height(&self) -> f64 {
        f64_of(field(&self.fields, "OriginalWindowHeight")).unwrap_or_else(|| self.window_height())
    }

    pub fn is_topmost(&self) -> bool {
        bool_of(field(&self.fields, "IsTopmost")).unwrap_or(true)
    }

    pub fn opacity(&self) -> f64 {
        f64_of(field(&self.fields, "Opacity")).unwrap_or(1.0)
    }

    pub fn status(&self) -> CaptureStatus {
        CaptureStatus::from_value(field(&self.fields, "Status"))
    }

    pub fn set_image_path(&mut self, value: &str) {
        self.fields.insert(key("ImagePath"), Value::String(value.to_string()));
    }

    pub fn set_thumbnail_path(&mut self, value: &str) {
        self.fields.insert(key("ThumbnailPath"), Value::String(value.to_string()));
    }

    pub fn set_status(&mut self, status: CaptureStatus) {
        self.fields.insert(key("Status"), Value::String(status.as_str().to_string()));
    }

    pub fn set_topmost(&mut self, topmost: bool) {
        self.fields.insert(key("IsTopmost"), Value::Bool(topmost));
    }

    pub fn set_opacity(&mut self, opacity: f64) {
        self.fields.insert(key("Opacity"), Value::Number(serde_yaml::Number::from(opacity)));
    }

    pub fn set_geometry(&mut self, left: f64, top: f64, width: f64, height: f64) {
        self.fields.insert(key("WindowLeft"), number(left));
        self.fields.insert(key("WindowTop"), number(top));
        self.fields.insert(key("WindowWidth"), number(width));
        self.fields.insert(key("WindowHeight"), number(height));
    }

    pub fn touch(&mut self) {
        self.fields.insert(key("UpdateTime"), now_value());
    }

    pub fn normalize(&mut self) {
        if self.id().is_empty() {
            let id = crate::sticky::data::new_id();
            self.fields.insert(key("ID"), Value::String(id));
        }
        for (name, default) in [
            ("ImagePath", ""),
            ("ThumbnailPath", ""),
            ("SourcePath", ""),
            ("SourceKind", ""),
        ] {
            if !self.fields.contains_key(key(name)) {
                self.fields.insert(key(name), Value::String(default.to_string()));
            }
        }
        if !self.fields.contains_key(key("CreateTime")) {
            self.fields.insert(key("CreateTime"), now_value());
        }
        if !self.fields.contains_key(key("UpdateTime")) {
            self.fields.insert(key("UpdateTime"), self.fields.get(key("CreateTime")).cloned().unwrap_or_else(now_value));
        }
        if self.window_width() < 24.0 {
            self.fields.insert(key("WindowWidth"), number(24.0));
        }
        if self.window_height() < 44.0 {
            self.fields.insert(key("WindowHeight"), number(44.0));
        }
        if f64_of(field(&self.fields, "OriginalWindowWidth")).unwrap_or(0.0) <= 0.0 {
            self.fields.insert(key("OriginalWindowWidth"), number(self.window_width()));
        }
        if f64_of(field(&self.fields, "OriginalWindowHeight")).unwrap_or(0.0) <= 0.0 {
            self.fields.insert(key("OriginalWindowHeight"), number(self.window_height()));
        }
        if !self.fields.contains_key(key("IsTopmost")) {
            self.fields.insert(key("IsTopmost"), Value::Bool(true));
        }
        let status = self.status();
        self.set_status(status);
        let opacity = self.opacity().clamp(0.25, 1.0);
        self.set_opacity(opacity);
    }

    pub fn value(&self) -> Value {
        Value::Mapping(self.fields.clone())
    }

    pub fn fields(&self) -> &Mapping {
        &self.fields
    }

    /// Name used in the list: the file name or the localized fallback.
    pub fn file_name(&self) -> String {
        Path::new(self.image_path())
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default()
    }
}

fn number(value: f64) -> Value {
    Value::Number(serde_yaml::Number::from(value))
}

#[derive(Clone, Debug)]
enum Entry {
    Item(CaptureItem),
    Unknown(Value, Value),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Shape {
    Map,
    Sequence,
}

/// The whole `CaptureSetting.yaml`.
#[derive(Clone, Debug)]
pub struct CaptureStore {
    file: PathBuf,
    /// This session could not read the file, so it must not be saved.
    load_failed: bool,
    root: Mapping,
    entries: Vec<Entry>,
    shape: Shape,
    settings: Mapping,
}

impl Default for CaptureStore {
    fn default() -> Self {
        CaptureStore {
            file: PathBuf::new(),
            load_failed: false,
            root: Mapping::new(),
            entries: Vec::new(),
            shape: Shape::Map,
            settings: Mapping::new(),
        }
    }
}

impl CaptureStore {
    pub fn file_path() -> PathBuf {
        crate::config::data_dir().join("Config").join(FILE_NAME)
    }

    pub fn load(file: PathBuf) -> CaptureStore {
        let bytes = match std::fs::read(&file) {
            Ok(bytes) => bytes,
            Err(e) if e.kind() == io::ErrorKind::NotFound => {
                let mut store = CaptureStore::default();
                store.file = file;
                return store;
            }
            Err(e) => {
                log::debug(&format!("reading {} failed: {e}", file.display()));
                let mut store = CaptureStore::default();
                store.file = file;
                store.load_failed = true;
                return store;
            }
        };
        match Self::parse(&String::from_utf8_lossy(&bytes)) {
            Ok(mut store) => {
                if std::str::from_utf8(&bytes).is_err() {
                    // Shown lossily, but saving would replace the original bytes.
                    log::debug(&format!(
                        "{} is not valid UTF-8; it will not be saved",
                        file.display()
                    ));
                    store.load_failed = true;
                }
                store.file = file;
                store
            }
            Err(e) => {
                log::debug(&format!("{} is damaged: {e}", file.display()));
                let bad = file.with_extension("yaml.bad");
                let mut store = CaptureStore::default();
                if let Err(rename) = std::fs::rename(&file, &bad) {
                    log::debug(&format!(
                        "putting {} aside as {} failed: {rename}",
                        file.display(),
                        bad.display()
                    ));
                    store.load_failed = true;
                }
                store.file = file;
                store
            }
        }
    }

    pub fn parse(text: &str) -> Result<CaptureStore, String> {
        let text = text.strip_prefix('\u{feff}').unwrap_or(text);
        let value: Value = serde_yaml::from_str(text).map_err(|e| e.to_string())?;
        let root = match value {
            Value::Mapping(map) => map,
            Value::Null => Mapping::new(),
            _ => return Err("the top level is not a mapping".to_string()),
        };
        let (shape, entries) = parse_items(field(&root, "CaptureItemList"));
        let settings = field(&root, "CaptureSettingData")
            .and_then(Value::as_mapping)
            .cloned()
            .unwrap_or_default();
        Ok(CaptureStore {
            file: PathBuf::new(),
            load_failed: false,
            root,
            entries,
            shape,
            settings,
        })
    }

    pub fn to_yaml(&self) -> Result<String, String> {
        let mut root = self.root.clone();
        let items = match self.shape {
            Shape::Map => {
                let mut map = Mapping::new();
                for entry in &self.entries {
                    match entry {
                        Entry::Item(item) => {
                            let mut item = item.clone();
                            item.normalize();
                            let key = if item.key.is_null() {
                                Value::String(item.id().to_string())
                            } else {
                                item.key.clone()
                            };
                            map.insert(key, item.value());
                        }
                        Entry::Unknown(k, v) => {
                            map.insert(k.clone(), v.clone());
                        }
                    }
                }
                Value::Mapping(map)
            }
            Shape::Sequence => Value::Sequence(
                self.entries
                    .iter()
                    .map(|entry| match entry {
                        Entry::Item(item) => {
                            let mut item = item.clone();
                            item.normalize();
                            item.value()
                        }
                        Entry::Unknown(_, value) => value.clone(),
                    })
                    .collect(),
            ),
        };
        root.insert(key("CaptureItemList"), items);
        let mut settings = self.settings.clone();
        for (name, value) in default_settings() {
            settings.entry(key(name)).or_insert(value);
        }
        // The first generation's Normalize: these values are clamped on
        // every save, and the removed Alt double-tap stays off.
        let max_history = f64_of(field(&settings, "MaxHistoryCount")).unwrap_or(200.0).clamp(20.0, 2000.0) as i64;
        settings.insert(key("MaxHistoryCount"), Value::Number(max_history.into()));
        let thumb = f64_of(field(&settings, "ThumbnailSize")).unwrap_or(160.0).clamp(80.0, 360.0) as i64;
        settings.insert(key("ThumbnailSize"), Value::Number(thumb.into()));
        let opacity = f64_of(field(&settings, "DefaultFloatOpacity")).unwrap_or(1.0).clamp(0.25, 1.0);
        settings.insert(key("DefaultFloatOpacity"), Value::Number(serde_yaml::Number::from(opacity)));
        settings.insert(key("EnableAltDoubleTapCapture"), Value::Bool(false));
        for name in ["ImageFolderPath", "ThumbnailFolderPath"] {
            if text_of(field(&settings, name)).unwrap_or("").trim().is_empty() {
                let default = if name == "ImageFolderPath" { DEFAULT_IMAGE_DIR } else { DEFAULT_THUMB_DIR };
                settings.insert(key(name), Value::String(default.to_string()));
            }
        }
        root.insert(key("CaptureSettingData"), Value::Mapping(settings));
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
        if let Some(parent) = file.parent() {
            std::fs::create_dir_all(parent)?;
        }
        let text = self.to_yaml().map_err(io::Error::other)?;
        kept::write(file, text.into_bytes())
    }

    pub fn save(&self) -> io::Result<()> {
        self.save_to(&self.file)
    }

    /// Active first, then newest change first, like the first generation.
    pub fn items(&self) -> Vec<&CaptureItem> {
        let mut items: Vec<&CaptureItem> = self
            .entries
            .iter()
            .filter_map(|entry| match entry {
                Entry::Item(item) => Some(item),
                Entry::Unknown(_, _) => None,
            })
            .collect();
        items.sort_by(|a, b| {
            let archived = |i: &CaptureItem| i.status() == CaptureStatus::Archived;
            archived(a)
                .cmp(&archived(b))
                .then_with(|| b.update_time().cmp(&a.update_time()))
                .then_with(|| b.create_time().cmp(&a.create_time()))
        });
        items
    }

    pub fn len(&self) -> usize {
        self.entries.iter().filter(|e| matches!(e, Entry::Item(_))).count()
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    pub fn item(&self, id: &str) -> Option<&CaptureItem> {
        self.entries.iter().find_map(|entry| match entry {
            Entry::Item(item) if item.id() == id => Some(item),
            _ => None,
        })
    }

    pub fn item_mut(&mut self, id: &str) -> Option<&mut CaptureItem> {
        self.entries.iter_mut().find_map(|entry| match entry {
            Entry::Item(item) if item.id() == id => Some(item),
            _ => None,
        })
    }

    pub fn add(&mut self, mut item: CaptureItem) {
        item.normalize();
        self.entries.push(Entry::Item(item));
    }

    pub fn remove(&mut self, id: &str) -> Option<CaptureItem> {
        let at = self.entries.iter().position(|entry| matches!(entry, Entry::Item(item) if item.id() == id))?;
        match self.entries.remove(at) {
            Entry::Item(item) => Some(item),
            Entry::Unknown(_, _) => None,
        }
    }

    /// Drops archived items beyond the history limit; returns their paths so
    /// the caller can delete the files.
    pub fn trim_history(&mut self) -> Vec<(PathBuf, PathBuf)> {
        let max = self.max_history_count().max(0) as usize;
        let mut archived: Vec<&CaptureItem> = self
            .entries
            .iter()
            .filter_map(|entry| match entry {
                Entry::Item(item) if item.status() == CaptureStatus::Archived => Some(item),
                _ => None,
            })
            .collect();
        archived.sort_by(|a, b| b.update_time().cmp(&a.update_time()));
        let remove: Vec<String> = archived.into_iter().skip(max).map(|item| item.id().to_string()).collect();
        let path = |stored: &str| {
            if stored.trim().is_empty() {
                PathBuf::new()
            } else {
                resolve_path(stored, "")
            }
        };
        remove
            .into_iter()
            .filter_map(|id| self.remove(&id))
            .map(|item| (path(item.image_path()), path(item.thumbnail_path())))
            .collect()
    }

    pub fn image_dir(&self) -> PathBuf {
        resolve_path(self.image_folder(), DEFAULT_IMAGE_DIR)
    }

    pub fn thumbnail_dir(&self) -> PathBuf {
        resolve_path(self.thumbnail_folder(), DEFAULT_THUMB_DIR)
    }

    pub fn image_folder(&self) -> &str {
        text_of(field(&self.settings, "ImageFolderPath")).unwrap_or("")
    }

    pub fn thumbnail_folder(&self) -> &str {
        text_of(field(&self.settings, "ThumbnailFolderPath")).unwrap_or("")
    }

    pub fn max_history_count(&self) -> i64 {
        (f64_of(field(&self.settings, "MaxHistoryCount")).unwrap_or(200.0) as i64).clamp(20, 2000)
    }

    pub fn thumbnail_size(&self) -> u32 {
        (f64_of(field(&self.settings, "ThumbnailSize")).unwrap_or(160.0) as u32).clamp(80, 360)
    }

    pub fn ask_before_delete(&self) -> bool {
        bool_of(field(&self.settings, "AskBeforeDelete")).unwrap_or(true)
    }

    pub fn only_clipboard(&self) -> bool {
        bool_of(field(&self.settings, "IsOnlyClipboard")).unwrap_or(false)
    }

    pub fn set_only_clipboard(&mut self, value: bool) {
        self.settings.insert(key("IsOnlyClipboard"), Value::Bool(value));
    }

    pub fn path_quick_menu(&self) -> bool {
        bool_of(field(&self.settings, "EnablePathQuickMenu")).unwrap_or(false)
    }

    pub fn set_path_quick_menu(&mut self, value: bool) {
        self.settings.insert(key("EnablePathQuickMenu"), Value::Bool(value));
    }

    pub fn default_opacity(&self) -> f64 {
        f64_of(field(&self.settings, "DefaultFloatOpacity")).unwrap_or(1.0).clamp(0.25, 1.0)
    }

    pub fn settings_mut(&mut self) -> &mut Mapping {
        &mut self.settings
    }
}

fn default_settings() -> Vec<(&'static str, Value)> {
    vec![
        ("ImageFolderPath", Value::String(DEFAULT_IMAGE_DIR.to_string())),
        ("ThumbnailFolderPath", Value::String(DEFAULT_THUMB_DIR.to_string())),
        ("MaxHistoryCount", Value::Number(200.into())),
        ("ThumbnailSize", Value::Number(160.into())),
        ("AskBeforeDelete", Value::Bool(true)),
        ("IsOnlyClipboard", Value::Bool(false)),
        ("EnableAltDoubleTapCapture", Value::Bool(false)),
        ("EnablePathQuickMenu", Value::Bool(false)),
        ("DefaultFloatOpacity", Value::Number(serde_yaml::Number::from(1.0))),
    ]
}

fn parse_items(value: Option<&Value>) -> (Shape, Vec<Entry>) {
    match value {
        Some(Value::Mapping(map)) => (
            Shape::Map,
            map.iter()
                .map(|(k, v)| match v {
                    Value::Mapping(fields) => match CaptureItem::from_mapping(k.clone(), fields.clone()) {
                        Some(item) => Entry::Item(item),
                        None => Entry::Unknown(k.clone(), v.clone()),
                    },
                    _ => Entry::Unknown(k.clone(), v.clone()),
                })
                .collect(),
        ),
        Some(Value::Sequence(seq)) => (
            Shape::Sequence,
            seq.iter()
                .map(|v| match v {
                    Value::Mapping(fields) => match CaptureItem::from_mapping(Value::Null, fields.clone()) {
                        Some(item) => Entry::Item(item),
                        None => Entry::Unknown(Value::Null, v.clone()),
                    },
                    _ => Entry::Unknown(Value::Null, v.clone()),
                })
                .collect(),
        ),
        _ => (Shape::Map, Vec::new()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SAMPLE: &str = r#"UnknownRoot: keep me
CaptureItemList:
  7d000000-0000-4000-8000-000000000001:
    ID: 7d000000-0000-4000-8000-000000000001
    ImagePath: Capture/Images/one.png
    ThumbnailPath: Capture/Thumbnails/one.png
    SourcePath: C:/tmp/source.png
    SourceKind: File
    CreateTime: 2026-05-24T00:00:00
    UpdateTime: 2026-05-24T01:02:03
    PixelWidth: 640
    PixelHeight: 480
    WindowLeft: 10
    WindowTop: 20
    WindowWidth: 640
    WindowHeight: 480
    OriginalWindowWidth: 640
    OriginalWindowHeight: 480
    IsTopmost: true
    Opacity: 0.75
    Status: Archived
    ExtraField: keep this too
CaptureSettingData:
  ImageFolderPath: Capture/Images
  ThumbnailFolderPath: Capture/Thumbnails
  MaxHistoryCount: 50
  ThumbnailSize: 120
  AskBeforeDelete: false
  IsOnlyClipboard: false
  EnableAltDoubleTapCapture: true
  EnablePathQuickMenu: true
  DefaultFloatOpacity: 0.8
  FutureSetting: keep me too
AnotherRoot:
  nested: 1
"#;

    #[test]
    fn round_trip_keeps_unknown_keys_fields_and_settings() {
        let mut store = CaptureStore::parse(SAMPLE).unwrap();
        assert_eq!(store.len(), 1);
        let id = "7d000000-0000-4000-8000-000000000001";
        let item = store.item(id).unwrap();
        assert_eq!(item.image_path(), "Capture/Images/one.png");
        assert_eq!(item.pixel_width(), 640);
        assert_eq!(item.status(), CaptureStatus::Archived);
        assert_eq!(store.max_history_count(), 50);
        assert!(store.path_quick_menu());
        store.item_mut(id).unwrap().set_status(CaptureStatus::Active);
        store.item_mut(id).unwrap().set_geometry(1.0, 2.0, 300.0, 200.0);
        let text = store.to_yaml().unwrap();
        let again = CaptureStore::parse(&text).unwrap();
        let item = again.item(id).unwrap();
        assert_eq!(item.status(), CaptureStatus::Active);
        assert_eq!(item.window_width(), 300.0);
        assert_eq!(text_of(field(item.fields(), "ExtraField")), Some("keep this too"));
        assert_eq!(text_of(field(&again.settings, "FutureSetting")), Some("keep me too"));
        assert_eq!(text_of(field(&again.root, "UnknownRoot")), Some("keep me"));
        assert!(field(&again.root, "AnotherRoot").is_some());
    }

    #[test]
    fn status_accepts_the_first_generations_number_form() {
        let text = "CaptureItemList:\n  a:\n    ID: a\n    Status: 1\n  b:\n    ID: b\n    Status: Active\n";
        let store = CaptureStore::parse(text).unwrap();
        assert_eq!(store.item("a").unwrap().status(), CaptureStatus::Archived);
        assert_eq!(store.item("b").unwrap().status(), CaptureStatus::Active);
    }

    #[test]
    fn adding_normalizes_defaults_and_sorts_active_first() {
        let mut store = CaptureStore::default();
        let mut old = CaptureItem::from_mapping(Value::String("old".into()), Mapping::new()).unwrap();
        old.fields.insert(key("UpdateTime"), Value::String("2026-01-01T00:00:00".into()));
        old.set_status(CaptureStatus::Archived);
        store.add(old);
        let mut fresh = CaptureItem::from_mapping(Value::String("fresh".into()), Mapping::new()).unwrap();
        fresh.fields.insert(key("UpdateTime"), Value::String("2026-02-01T00:00:00".into()));
        store.add(fresh);
        let items = store.items();
        assert_eq!(items[0].id(), "fresh");
        assert_eq!(items[1].id(), "old");
        let fresh = store.item("fresh").unwrap();
        assert_eq!(fresh.window_width(), 480.0);
        assert!(fresh.original_window_width() > 0.0);
        assert_eq!(fresh.status(), CaptureStatus::Active);
    }

    #[test]
    fn damaged_and_missing_files_fall_back_without_touching_them() {
        let file = std::env::temp_dir().join(format!("scrollpocket2-capture-{}.yaml", std::process::id()));
        let _ = std::fs::remove_file(&file);
        assert!(CaptureStore::load(file.clone()).is_empty());
        std::fs::write(&file, "CaptureItemList: [").unwrap();
        let damaged = CaptureStore::load(file.clone());
        assert!(damaged.is_empty());
        assert!(!damaged.load_failed());
        assert!(file.with_extension("yaml.bad").exists());
        let _ = std::fs::remove_file(file.with_extension("yaml.bad"));
    }

    #[test]
    fn saving_writes_the_whole_file_atomically() {
        let file = std::env::temp_dir().join(format!("scrollpocket2-capture-save-{}.yaml", std::process::id()));
        let mut store = CaptureStore::parse(SAMPLE).unwrap();
        store.set_only_clipboard(true);
        store.save_to(&file).unwrap();
        let mut tmp = file.as_os_str().to_owned();
        tmp.push(".tmp");
        assert!(!Path::new(&tmp).exists());
        let again = CaptureStore::load(file.clone());
        assert!(again.only_clipboard());
        assert_eq!(again.max_history_count(), 50);
        let _ = std::fs::remove_file(&file);
    }

    fn guard_dir(label: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "scrollpocket2-capture-{label}-{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn an_unreadable_capture_file_is_not_saved_over() {
        let dir = guard_dir("readfail");
        let file = dir.join(FILE_NAME);
        std::fs::create_dir(&file).unwrap();
        let store = CaptureStore::load(file.clone());
        assert!(store.load_failed());
        let err = store.save().unwrap_err();
        assert!(err.to_string().contains("could not be read"), "{err}");
        assert!(store.save_to(&file).is_err());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_damaged_capture_file_is_kept_when_the_bad_rename_fails() {
        let dir = guard_dir("badrename");
        let file = dir.join(FILE_NAME);
        let broken = b"CaptureItemList: [";
        std::fs::write(&file, broken).unwrap();
        let bad = file.with_extension("yaml.bad");
        std::fs::create_dir(&bad).unwrap();
        std::fs::write(bad.join("occupied"), b"keep").unwrap();
        let store = CaptureStore::load(file.clone());
        assert!(store.load_failed());
        assert!(store.save().unwrap_err().to_string().contains("could not be read"));
        assert_eq!(std::fs::read(&file).unwrap(), broken);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_missing_capture_file_can_be_saved() {
        let dir = guard_dir("missing");
        let file = dir.join(FILE_NAME);
        let store = CaptureStore::load(file.clone());
        assert!(!store.load_failed());
        store.save().unwrap();
        assert!(file.is_file());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_non_utf8_capture_file_is_not_saved_over() {
        let dir = guard_dir("lossy");
        let file = dir.join(FILE_NAME);
        let original = b"CaptureSettingData:\n  MaxHistoryCount: 50\n# \x82\xa0\n";
        std::fs::write(&file, original).unwrap();
        let store = CaptureStore::load(file.clone());
        assert!(store.load_failed());
        assert!(store.save().is_err());
        assert_eq!(std::fs::read(&file).unwrap(), original);
        let _ = std::fs::remove_dir_all(&dir);
    }
}