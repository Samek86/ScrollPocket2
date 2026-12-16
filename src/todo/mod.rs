//! Todo タブ。初代 ScrollPocket の `Config\TodoSetting.yaml` を読み書きする。
//!
//! 知らないキーや項目内の知らないフィールドは `serde_yaml::Value` のまま
//! 持ち、保存時に書き戻す。保存は同じフォルダーの一時ファイルへの書き込み
//! と rename で行う。

pub mod panel;

use std::io;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use chrono::{DateTime, Local, NaiveDate, NaiveDateTime};
use serde_yaml::{Mapping, Value};

use crate::{kept, log};

pub const FILE_NAME: &str = "TodoSetting.yaml";
pub const DEFAULT_GROUP_ID: &str = "b1d9c3a0-9d9f-45e7-a8e8-0f83a6b25f0a";
const DEFAULT_GROUP_TITLE: &str = "Todo";

fn key(name: &str) -> Value {
    Value::String(name.to_string())
}

fn field<'a>(map: &'a Mapping, name: &str) -> Option<&'a Value> {
    map.get(&key(name))
}

fn text_of(value: Option<&Value>) -> Option<&str> {
    value.and_then(Value::as_str)
}

fn bool_of(value: Option<&Value>) -> bool {
    value.and_then(Value::as_bool).unwrap_or(false)
}

fn int_of(value: Option<&Value>) -> Option<i64> {
    value.and_then(Value::as_i64)
}

/// `mapping` の文字列キーを取り出す。GUID は YAML 上ただの文字列として来る。
fn map_id(value: &Value) -> Option<String> {
    value.as_str().filter(|s| !s.is_empty()).map(str::to_string)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Priority {
    Low = 0,
    Normal = 1,
    High = 2,
}

impl Priority {
    pub fn from_value(value: Option<&Value>) -> Priority {
        match int_of(value) {
            Some(0) => Priority::Low,
            Some(2) => Priority::High,
            _ => Priority::Normal,
        }
    }
}

fn parse_datetime(value: Option<&Value>) -> Option<NaiveDateTime> {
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
    NaiveDate::parse_from_str(s, "%Y-%m-%d").ok().and_then(|d| d.and_hms_opt(0, 0, 0))
}

fn now_text() -> String {
    Local::now().format("%Y-%m-%dT%H:%M:%S").to_string()
}

fn now_value() -> Value {
    Value::String(now_text())
}

/// Uuid::new_v4 と同じ形の ID。Windows 以外でもテストできるよう、標準ライブラリ
/// だけの乱数で作る。同じ PC 内の Todo を区別できれば十分。
fn new_id() -> String {
    use std::collections::hash_map::RandomState;
    use std::hash::{BuildHasher, Hasher};
    use std::time::{SystemTime, UNIX_EPOCH};

    static NEXT: AtomicU64 = AtomicU64::new(0);
    let count = NEXT.fetch_add(1, Ordering::Relaxed);
    let nanos = SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().as_nanos();
    let mut bytes = [0u8; 16];
    for (i, chunk) in bytes.chunks_mut(8).enumerate() {
        let mut h = RandomState::new().build_hasher();
        h.write_u128(nanos);
        h.write_u64(count);
        h.write_usize(i);
        chunk.copy_from_slice(&h.finish().to_le_bytes());
    }
    bytes[6] = (bytes[6] & 0x0f) | 0x40;
    bytes[8] = (bytes[8] & 0x3f) | 0x80;
    let hex: String = bytes.iter().map(|b| format!("{b:02x}")).collect();
    format!("{}-{}-{}-{}-{}", &hex[0..8], &hex[8..12], &hex[12..16], &hex[16..20], &hex[20..32])
}

#[derive(Clone, Debug, PartialEq)]
pub struct TodoItem {
    key: Value,
    id: String,
    fields: Mapping,
}

impl TodoItem {
    fn from_mapping(key: Value, fields: Mapping) -> Option<TodoItem> {
        let id = text_of(field(&fields, "ID"))
            .filter(|s| !s.is_empty())
            .map(str::to_string)
            .or_else(|| map_id(&key))?;
        Some(TodoItem { key, id, fields })
    }

    pub fn id(&self) -> &str {
        &self.id
    }

    pub fn title(&self) -> &str {
        text_of(field(&self.fields, "Title")).unwrap_or("")
    }

    pub fn status(&self) -> bool {
        bool_of(field(&self.fields, "Status"))
    }

    pub fn group_id(&self) -> &str {
        text_of(field(&self.fields, "GroupId")).unwrap_or("")
    }

    pub fn has_due_time(&self) -> bool {
        bool_of(field(&self.fields, "HasDueTime"))
    }

    pub fn priority(&self) -> Priority {
        Priority::from_value(field(&self.fields, "Priority"))
    }

    pub fn due(&self) -> Option<NaiveDateTime> {
        parse_datetime(field(&self.fields, "DueDate"))
    }

    pub fn end_time(&self) -> Option<NaiveDateTime> {
        parse_datetime(field(&self.fields, "EndTime"))
    }

    pub fn create_time(&self) -> Option<NaiveDateTime> {
        parse_datetime(field(&self.fields, "CreateTime"))
    }

    pub fn update_time(&self) -> Option<NaiveDateTime> {
        parse_datetime(field(&self.fields, "UpdateTime"))
    }

    pub fn alarm_enabled(&self) -> bool {
        bool_of(field(&self.fields, "AlarmEnabled"))
    }

    pub fn last_alarm_key(&self) -> &str {
        text_of(field(&self.fields, "LastAlarmKey")).unwrap_or("")
    }

    fn set_last_alarm_key(&mut self, alarm_key: &str) {
        self.fields
            .insert(key("LastAlarmKey"), Value::String(alarm_key.to_string()));
    }

    /// The first generation's alarm identity for this due time.
    fn alarm_key(&self, due: NaiveDateTime) -> String {
        format!("{}_{}", self.id.replace('-', ""), due.format("%Y%m%d%H%M"))
    }

    /// 完了の切り替え。初代と同じく `UpdateTime` は変えない。
    pub fn set_done(&mut self, done: bool) {
        self.fields.insert(key("Status"), Value::Bool(done));
        self.fields.insert(key("EndTime"), if done { now_value() } else { Value::Null });
    }

    fn set_title(&mut self, title: &str) {
        self.fields.insert(key("Title"), Value::String(title.to_string()));
        self.touch();
    }

    fn touch(&mut self) {
        self.fields.insert(key("UpdateTime"), now_value());
    }

    fn set_group(&mut self, group: &str) {
        self.fields.insert(key("GroupId"), Value::String(group.to_string()));
        self.touch();
    }

    pub fn is_overdue_at(&self, now: NaiveDateTime) -> bool {
        if self.status() {
            return false;
        }
        let Some(due) = self.due() else {
            return false;
        };
        if self.has_due_time() {
            due <= now
        } else {
            due.date() < now.date()
        }
    }

    fn value(&self) -> Value {
        Value::Mapping(self.fields.clone())
    }
}

#[derive(Clone, Debug)]
pub struct TodoGroup {
    id: String,
    title: String,
    /// 元の形（文字列、または ID/Title を含む mapping）を保つ。
    raw: Value,
}

impl TodoGroup {
    pub fn id(&self) -> &str {
        &self.id
    }

    pub fn title(&self) -> &str {
        &self.title
    }

    fn sync_title(&mut self) {
        match &mut self.raw {
            Value::String(s) => *s = self.title.clone(),
            Value::Mapping(map) => {
                map.insert(key("Title"), Value::String(self.title.clone()));
            }
            _ => {}
        }
    }
}

/// A Todo alarm whose due time has come, as the first generation
/// decided it: enabled, unfinished, timed, within the last 24 hours,
/// and not already said for this due time.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DueTodoAlarm {
    pub id: String,
    pub title: String,
    pub due: NaiveDateTime,
    pub key: String,
}

#[derive(Clone, Debug)]
enum DataEntry {
    Item(TodoItem),
    Unknown(Value, Value),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum DataShape {
    Map,
    Sequence,
}

#[derive(Clone, Debug)]
enum GroupEntry {
    Group(TodoGroup),
    Unknown(Value, Value),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum GroupShape {
    MapNames,
    MapObjects,
    Sequence,
}

#[derive(Clone, Debug)]
pub struct TodoSetting {
    file: PathBuf,
    /// This session could not read the file, so it must not be saved.
    load_failed: bool,
    /// The file as it was when loaded; a save refuses to replace a
    /// different (newer shared) copy.
    baseline: kept::Baseline,
    /// `Some(display name)` when this is the team's shared Todo.yaml:
    /// saves carry the first generation's revision stamp, and the
    /// personal-only fields stay out of the shared file.
    team_display_name: Option<String>,
    root: Mapping,
    data: Vec<DataEntry>,
    data_shape: DataShape,
    groups: Vec<GroupEntry>,
    group_shape: GroupShape,
    group_order: Vec<Value>,
    group_order_present: bool,
    selected_group: String,
    show_completed: bool,
}

impl Default for TodoSetting {
    fn default() -> Self {
        let mut setting = TodoSetting {
            file: PathBuf::new(),
            load_failed: false,
            baseline: kept::Baseline::Unknown,
            team_display_name: None,
            root: Mapping::new(),
            data: Vec::new(),
            data_shape: DataShape::Map,
            groups: Vec::new(),
            group_shape: GroupShape::MapNames,
            group_order: Vec::new(),
            group_order_present: false,
            selected_group: DEFAULT_GROUP_ID.to_string(),
            show_completed: true,
        };
        setting.groups.push(GroupEntry::Group(TodoGroup {
            id: DEFAULT_GROUP_ID.to_string(),
            title: DEFAULT_GROUP_TITLE.to_string(),
            raw: Value::String(DEFAULT_GROUP_TITLE.to_string()),
        }));
        setting
    }
}

impl TodoSetting {
    pub fn file_path() -> PathBuf {
        crate::config::data_dir().join("Config").join(FILE_NAME)
    }

    pub fn load(file: PathBuf) -> TodoSetting {
        let bytes = match std::fs::read(&file) {
            Ok(bytes) => bytes,
            Err(e) if e.kind() == io::ErrorKind::NotFound => {
                let mut setting = TodoSetting::default();
                setting.file = file;
                setting.baseline = kept::Baseline::Missing;
                return setting;
            }
            Err(e) => {
                log::debug(&format!("reading {} failed: {e}", file.display()));
                let mut setting = TodoSetting::default();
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
                    setting.baseline = kept::Baseline::Unknown;
                } else {
                    setting.baseline = kept::Baseline::Present(bytes.clone());
                }
                setting.file = file;
                setting
            }
            Err(e) => {
                log::debug(&format!("{} is damaged: {e}", file.display()));
                let bad = file.with_extension("yaml.bad");
                let mut setting = TodoSetting::default();
                setting.baseline = kept::Baseline::Missing;
                if let Err(rename) = std::fs::rename(&file, &bad) {
                    log::debug(&format!(
                        "putting {} aside as {} failed: {rename}",
                        file.display(),
                        bad.display()
                    ));
                    setting.load_failed = true;
                    setting.baseline = kept::Baseline::Unknown;
                }
                setting.file = file;
                setting
            }
        }
    }

    /// Loads the team's shared file. Unlike the personal load, a
    /// damaged or unreadable shared copy is never renamed or copied
    /// aside: it belongs to the whole team, and this session simply
    /// must not save over it.
    pub fn load_team(file: PathBuf, display_name: String) -> TodoSetting {
        let mut setting = TodoSetting::default();
        setting.file = file.clone();
        setting.team_display_name = Some(display_name);
        let bytes = match std::fs::read(&file) {
            Ok(bytes) => bytes,
            Err(e) if e.kind() == io::ErrorKind::NotFound => {
                setting.baseline = kept::Baseline::Missing;
                return setting;
            }
            Err(e) => {
                log::debug(&format!("reading {} failed: {e}", file.display()));
                setting.load_failed = true;
                return setting;
            }
        };
        match std::str::from_utf8(&bytes).map_err(|e| e.to_string()).and_then(Self::parse) {
            Ok(mut loaded) => {
                loaded.file = file;
                loaded.team_display_name = setting.team_display_name;
                loaded.baseline = kept::Baseline::Present(bytes);
                loaded
            }
            Err(e) => {
                log::debug(&format!("{} is damaged: {e}", file.display()));
                setting.load_failed = true;
                setting
            }
        }
    }

    pub fn parse(text: &str) -> Result<TodoSetting, String> {
        let text = text.strip_prefix('\u{feff}').unwrap_or(text);
        let value: Value = serde_yaml::from_str(text).map_err(|e| e.to_string())?;
        let root = match value {
            Value::Mapping(map) => map,
            Value::Null => Mapping::new(),
            _ => return Err("the top level is not a mapping".to_string()),
        };
        let (data_shape, data) = parse_data(field(&root, "TodoDataList"));
        let mut setting = TodoSetting {
            file: PathBuf::new(),
            load_failed: false,
            baseline: kept::Baseline::Unknown,
            team_display_name: None,
            root: root.clone(),
            data,
            data_shape,
            groups: Vec::new(),
            group_shape: GroupShape::MapNames,
            group_order: Vec::new(),
            group_order_present: false,
            selected_group: text_of(field(&root, "SelectedTodoGroupId")).unwrap_or_default().to_string(),
            show_completed: field(&root, "IsEndTaskVisible").and_then(Value::as_bool).unwrap_or(true),
        };
        match field(&root, "TodoGroupList") {
            Some(Value::Mapping(map)) => {
                setting.group_shape = if map.values().any(Value::is_mapping) {
                    GroupShape::MapObjects
                } else {
                    GroupShape::MapNames
                };
                for (k, v) in map {
                    setting.groups.push(match group_from_map(k, v) {
                        Some(group) => GroupEntry::Group(group),
                        None => GroupEntry::Unknown(k.clone(), v.clone()),
                    });
                }
            }
            Some(Value::Sequence(seq)) => {
                setting.group_shape = GroupShape::Sequence;
                for value in seq {
                    setting.groups.push(match group_from_sequence(value) {
                        Some(group) => GroupEntry::Group(group),
                        None => GroupEntry::Unknown(Value::Null, value.clone()),
                    });
                }
            }
            Some(_) => {}
            None => {}
        }
        if let Some(Value::Sequence(order)) = field(&root, "TodoGroupOrder") {
            setting.group_order = order.clone();
            setting.group_order_present = true;
        }
        if setting.groups.is_empty() {
            setting.groups.push(GroupEntry::Group(TodoGroup {
                id: DEFAULT_GROUP_ID.to_string(),
                title: DEFAULT_GROUP_TITLE.to_string(),
                raw: Value::String(DEFAULT_GROUP_TITLE.to_string()),
            }));
        }
        setting.normalize_groups();
        Ok(setting)
    }

    fn normalize_groups(&mut self) {
        let valid: Vec<String> = self.groups().into_iter().map(|g| g.id).collect();
        if !valid.iter().any(|id| id == &self.selected_group) {
            self.selected_group = valid.first().cloned().unwrap_or_else(|| DEFAULT_GROUP_ID.to_string());
        }
        let selected = self.selected_group.clone();
        for entry in &mut self.data {
            if let DataEntry::Item(item) = entry {
                if item.group_id().is_empty() || !valid.iter().any(|id| id == item.group_id()) {
                    item.fields.insert(key("GroupId"), Value::String(selected.clone()));
                }
            }
        }
    }

    pub fn to_yaml(&self) -> Result<String, String> {
        let mut root = self.root.clone();
        let data = match self.data_shape {
            DataShape::Map => {
                let mut map = Mapping::new();
                for entry in &self.data {
                    match entry {
                        DataEntry::Item(item) => {
                            map.insert(item.key.clone(), item.value());
                        }
                        DataEntry::Unknown(k, v) => {
                            map.insert(k.clone(), v.clone());
                        }
                    }
                }
                Value::Mapping(map)
            }
            DataShape::Sequence => Value::Sequence(
                self.data
                    .iter()
                    .map(|entry| match entry {
                        DataEntry::Item(item) => item.value(),
                        DataEntry::Unknown(_, value) => value.clone(),
                    })
                    .collect(),
            ),
        };
        root.insert(key("TodoDataList"), data);

        let groups = match self.group_shape {
            GroupShape::Sequence => Value::Sequence(
                self.groups
                    .iter()
                    .map(|entry| match entry {
                        GroupEntry::Group(group) => group.raw.clone(),
                        GroupEntry::Unknown(_, value) => value.clone(),
                    })
                    .collect(),
            ),
            GroupShape::MapNames | GroupShape::MapObjects => {
                let mut map = Mapping::new();
                for entry in &self.groups {
                    match entry {
                        GroupEntry::Group(group) => {
                            map.insert(Value::String(group.id.clone()), group.raw.clone());
                        }
                        GroupEntry::Unknown(k, v) => {
                            map.insert(k.clone(), v.clone());
                        }
                    }
                }
                Value::Mapping(map)
            }
        };
        root.insert(key("TodoGroupList"), groups);
        let order = if self.group_order_present {
            self.group_order.clone()
        } else {
            self.groups().into_iter().map(|g| Value::String(g.id)).collect()
        };
        root.insert(key("TodoGroupOrder"), Value::Sequence(order));
        root.insert(
            key("SelectedTodoGroupId"),
            Value::String(self.selected_group.clone()),
        );
        if self.team_display_name.is_some() {
            // Personal-only in the first generation; the shared file
            // does not carry it.
            root.shift_remove(key("IsEndTaskVisible"));
        } else {
            root.insert(key("IsEndTaskVisible"), Value::Bool(self.show_completed));
        }
        serde_yaml::to_string(&Value::Mapping(root)).map_err(|e| e.to_string())
    }

    pub fn load_failed(&self) -> bool {
        self.load_failed
    }

    pub fn file(&self) -> &Path {
        &self.file
    }

    /// The revision stamp of the copy that was loaded (or last saved).
    pub fn stamp(&self) -> crate::team_sync::RevisionStamp {
        crate::team_sync::stamp_of(&self.root)
    }

    /// Whether saving now would change the file, stamp aside. A team
    /// save that only moves personal view state writes nothing.
    pub fn is_clean(&self) -> bool {
        !self.load_failed
            && self
                .to_yaml()
                .is_ok_and(|text| crate::team_sync::is_clean(&text, &self.baseline))
    }

    /// Adopts the baseline and stamp of a copy that was just saved on
    /// a worker, keeping this copy's (possibly newer) edits.
    pub fn adopt_saved(&mut self, saved: &TodoSetting) {
        self.baseline = saved.baseline.clone();
        for name in ["Version", "Revision", "UpdatedAt", "UpdatedBy"] {
            match saved.root.get(key(name)) {
                Some(value) => {
                    self.root.insert(key(name), value.clone());
                }
                None => {
                    self.root.shift_remove(key(name));
                }
            }
        }
    }

    pub fn save_to(&mut self, file: &Path) -> io::Result<()> {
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
        if file == self.file {
            if let Some(name) = self.team_display_name.clone() {
                let written = crate::team_sync::write_stamped_guarded(
                    file,
                    &text,
                    &self.baseline,
                    &self.stamp(),
                    &name,
                    &now_text(),
                )?;
                if let Some(written) = written {
                    self.baseline = kept::Baseline::Present(written.clone().into_bytes());
                    if let Ok(parsed) = Self::parse(&written) {
                        self.adopt_saved(&TodoSetting {
                            baseline: self.baseline.clone(),
                            root: parsed.root,
                            ..TodoSetting::default()
                        });
                    }
                }
                return Ok(());
            }
            kept::write_guarded(file, text.as_bytes(), &self.baseline)?;
            self.baseline = kept::Baseline::Present(text.into_bytes());
            Ok(())
        } else {
            kept::write(file, text.into_bytes())
        }
    }

    pub fn save(&mut self) -> io::Result<()> {
        let file = self.file.clone();
        self.save_to(&file)
    }

    pub fn selected_group(&self) -> &str {
        &self.selected_group
    }

    pub fn show_completed(&self) -> bool {
        self.show_completed
    }

    pub fn set_show_completed(&mut self, show: bool) {
        self.show_completed = show;
    }

    pub fn groups(&self) -> Vec<TodoGroup> {
        self.groups
            .iter()
            .filter_map(|entry| match entry {
                GroupEntry::Group(group) => Some(group.clone()),
                GroupEntry::Unknown(_, _) => None,
            })
            .collect()
    }

    pub fn ordered_groups(&self) -> Vec<TodoGroup> {
        let groups = self.groups();
        let mut out = Vec::new();
        for id in self.group_order.iter().filter_map(Value::as_str) {
            if let Some(group) = groups.iter().find(|g| g.id == id) {
                if !out.iter().any(|g: &TodoGroup| g.id == group.id) {
                    out.push(group.clone());
                }
            }
        }
        for group in groups {
            if !out.iter().any(|g: &TodoGroup| g.id == group.id) {
                out.push(group);
            }
        }
        out
    }

    /// Puts the group at `from` at `to` in the user's order. The groups
    /// themselves stay where the file has them; `TodoGroupOrder` is what
    /// decides the display order.
    pub fn reorder_groups(&mut self, from: usize, to: usize) -> bool {
        let groups = self.ordered_groups();
        if from >= groups.len() || to >= groups.len() || from == to {
            return false;
        }
        let mut ids: Vec<String> = groups.iter().map(|group| group.id.clone()).collect();
        let moved = ids.remove(from);
        ids.insert(to, moved);
        let mut order: Vec<Value> = ids.iter().cloned().map(Value::String).collect();
        // Keep entries this version doesn't understand, so saving a reorder
        // doesn't drop another tool's data.
        for value in &self.group_order {
            if value
                .as_str()
                .is_none_or(|id| !ids.iter().any(|known| known == id))
            {
                order.push(value.clone());
            }
        }
        self.group_order = order;
        self.group_order_present = true;
        true
    }

    /// Puts the shown item at `from` at `to`. Items are ordered by their
    /// position in `TodoDataList` inside their open/done section; a move
    /// never crosses that section, and other groups' items keep their slots.
    pub fn reorder_items(
        &mut self,
        group: &str,
        show_completed: bool,
        from: usize,
        to: usize,
    ) -> bool {
        let shown = self.shown_items(group, show_completed);
        if from >= shown.len() || to >= shown.len() || from == to {
            return false;
        }
        let (source, target) = (shown[from], shown[to]);
        if source.status() != target.status() {
            return false;
        }
        let (source_id, target_id) = (source.id().to_string(), target.id().to_string());
        let Some(from_data) = self
            .data
            .iter()
            .position(|entry| matches!(entry, DataEntry::Item(item) if item.id() == source_id))
        else {
            return false;
        };
        let Some(to_data) = self
            .data
            .iter()
            .position(|entry| matches!(entry, DataEntry::Item(item) if item.id() == target_id))
        else {
            return false;
        };
        crate::ui::reorder::move_element(&mut self.data, from_data, to_data)
    }

    pub fn select_group(&mut self, id: &str) -> bool {
        if !self.groups().iter().any(|g| g.id == id) {
            return false;
        }
        self.selected_group = id.to_string();
        true
    }

    pub fn add_group(&mut self, title: &str) -> Option<String> {
        let title = title.trim();
        if title.is_empty() {
            return None;
        }
        let id = new_id();
        let raw = match self.group_shape {
            GroupShape::MapNames => Value::String(title.to_string()),
            GroupShape::MapObjects | GroupShape::Sequence => {
                let mut map = Mapping::new();
                map.insert(key("ID"), Value::String(id.clone()));
                map.insert(key("Title"), Value::String(title.to_string()));
                Value::Mapping(map)
            }
        };
        self.groups.push(GroupEntry::Group(TodoGroup {
            id: id.clone(),
            title: title.to_string(),
            raw,
        }));
        self.materialize_group_order();
        self.group_order.push(Value::String(id.clone()));
        self.selected_group = id.clone();
        Some(id)
    }

    pub fn rename_group(&mut self, id: &str, title: &str) -> bool {
        let title = title.trim();
        if title.is_empty() {
            return false;
        }
        let Some(group) = self.groups.iter_mut().find_map(|entry| match entry {
            GroupEntry::Group(group) if group.id == id => Some(group),
            _ => None,
        }) else {
            return false;
        };
        group.title = title.to_string();
        group.sync_title();
        true
    }

    pub fn delete_group(&mut self, id: &str) -> Option<String> {
        let groups = self.groups();
        if groups.len() <= 1 || !groups.iter().any(|g| g.id == id) {
            return None;
        }
        let fallback = self.ordered_groups().into_iter().find(|g| g.id != id)?.id;
        for entry in &mut self.data {
            if let DataEntry::Item(item) = entry {
                if item.group_id() == id {
                    item.set_group(&fallback);
                }
            }
        }
        self.groups.retain(|entry| !matches!(entry, GroupEntry::Group(g) if g.id == id));
        if self.group_order_present {
            self.group_order.retain(|value| value.as_str() != Some(id));
        }
        if self.selected_group == id {
            self.selected_group = fallback.clone();
        }
        Some(fallback)
    }

    fn materialize_group_order(&mut self) {
        if self.group_order_present {
            return;
        }
        self.group_order = self.ordered_groups().into_iter().map(|g| Value::String(g.id)).collect();
        self.group_order_present = true;
    }

    pub fn add_item(&mut self, title: &str, group: &str) -> Option<String> {
        let title = title.trim();
        if title.is_empty() {
            return None;
        }
        let group = if self.groups().iter().any(|g| g.id == group) { group } else { &self.selected_group };
        let id = new_id();
        let now = now_value();
        let mut fields = Mapping::new();
        fields.insert(key("ID"), Value::String(id.clone()));
        fields.insert(key("Title"), Value::String(title.to_string()));
        fields.insert(key("Status"), Value::Bool(false));
        fields.insert(key("CreateTime"), now.clone());
        fields.insert(key("UpdateTime"), now);
        fields.insert(key("EndTime"), Value::Null);
        fields.insert(key("DueDate"), Value::Null);
        fields.insert(key("HasDueTime"), Value::Bool(false));
        fields.insert(key("Priority"), Value::Number(1.into()));
        fields.insert(key("GroupId"), Value::String(group.to_string()));
        fields.insert(key("AlarmEnabled"), Value::Bool(false));
        fields.insert(key("LastAlarmKey"), Value::String(String::new()));
        self.data.push(DataEntry::Item(TodoItem {
            key: Value::String(id.clone()),
            id: id.clone(),
            fields,
        }));
        Some(id)
    }

    pub fn toggle_item(&mut self, id: &str) -> bool {
        let Some(item) = self.item_mut(id) else {
            return false;
        };
        let done = !item.status();
        item.set_done(done);
        true
    }

    pub fn rename_item(&mut self, id: &str, title: &str) -> bool {
        let title = title.trim();
        if title.is_empty() {
            return false;
        }
        let Some(item) = self.item_mut(id) else {
            return false;
        };
        item.set_title(title);
        true
    }

    pub fn delete_item(&mut self, id: &str) -> bool {
        let before = self.data.len();
        self.data.retain(|entry| !matches!(entry, DataEntry::Item(item) if item.id() == id));
        self.data.len() != before
    }

    fn item_mut(&mut self, id: &str) -> Option<&mut TodoItem> {
        self.data.iter_mut().find_map(|entry| match entry {
            DataEntry::Item(item) if item.id() == id => Some(item),
            _ => None,
        })
    }

    pub fn item(&self, id: &str) -> Option<&TodoItem> {
        self.data.iter().find_map(|entry| match entry {
            DataEntry::Item(item) if item.id() == id => Some(item),
            _ => None,
        })
    }

    /// 開いているものを先に、完了したものを後に並べる。空の題名は出さない。
    pub fn shown_items(&self, group: &str, show_completed: bool) -> Vec<&TodoItem> {
        let in_group = |item: &&TodoItem| item.group_id() == group && !item.title().is_empty();
        self.data
            .iter()
            .filter_map(|entry| match entry {
                DataEntry::Item(item) if !item.status() => Some(item),
                _ => None,
            })
            .filter(in_group)
            .chain(
                self.data
                    .iter()
                    .filter_map(|entry| match entry {
                        DataEntry::Item(item) if show_completed && item.status() => Some(item),
                        _ => None,
                    })
                    .filter(in_group),
            )
            .collect()
    }

    /// Due Todo alarms at `now`, oldest first, at most five at once
    /// like the first generation.
    pub fn due_alarms(&self, now: NaiveDateTime) -> Vec<DueTodoAlarm> {
        let mut due: Vec<DueTodoAlarm> = self
            .data
            .iter()
            .filter_map(|entry| match entry {
                DataEntry::Item(item) => Some(item),
                DataEntry::Unknown(_, _) => None,
            })
            .filter(|item| !item.status() && item.alarm_enabled() && item.has_due_time())
            .filter_map(|item| {
                let due = item.due()?;
                if due > now || due < now - chrono::Duration::hours(24) {
                    return None;
                }
                let key = item.alarm_key(due);
                if item.last_alarm_key() == key {
                    return None;
                }
                Some(DueTodoAlarm {
                    id: item.id.clone(),
                    title: item.title().to_string(),
                    due,
                    key,
                })
            })
            .collect();
        due.sort_by_key(|a| a.due);
        due.truncate(5);
        due
    }

    /// The next future Todo alarm time, for sleeping until it is near.
    pub fn next_alarm_at(&self, now: NaiveDateTime) -> Option<NaiveDateTime> {
        self.data
            .iter()
            .filter_map(|entry| match entry {
                DataEntry::Item(item) => Some(item),
                DataEntry::Unknown(_, _) => None,
            })
            .filter(|item| !item.status() && item.alarm_enabled() && item.has_due_time())
            .filter_map(|item| item.due())
            .filter(|due| *due > now)
            .min()
    }

    /// Remembers that this alarm was said, so it fires once.
    pub fn mark_alarm_said(&mut self, id: &str, key: &str) -> bool {
        let Some(item) = self.item_mut(id) else {
            return false;
        };
        item.set_last_alarm_key(key);
        true
    }

    pub fn item_count(&self) -> usize {
        self.data.iter().filter(|e| matches!(e, DataEntry::Item(_))).count()
    }
}

fn parse_data(value: Option<&Value>) -> (DataShape, Vec<DataEntry>) {
    match value {
        Some(Value::Mapping(map)) => (
            DataShape::Map,
            map.iter()
                .map(|(k, v)| match v {
                    Value::Mapping(fields) => {
                        match TodoItem::from_mapping(k.clone(), fields.clone()) {
                        Some(item) => DataEntry::Item(item),
                        None => DataEntry::Unknown(k.clone(), v.clone()),
                        }
                    }
                    _ => DataEntry::Unknown(k.clone(), v.clone()),
                })
                .collect(),
        ),
        Some(Value::Sequence(seq)) => (
            DataShape::Sequence,
            seq.iter()
                .map(|v| match v {
                    Value::Mapping(fields) => {
                        match TodoItem::from_mapping(Value::Null, fields.clone()) {
                        Some(item) => DataEntry::Item(item),
                        None => DataEntry::Unknown(Value::Null, v.clone()),
                        }
                    }
                    _ => DataEntry::Unknown(Value::Null, v.clone()),
                })
                .collect(),
        ),
        _ => (DataShape::Map, Vec::new()),
    }
}

fn group_from_map(id: &Value, value: &Value) -> Option<TodoGroup> {
    let id = map_id(id)?;
    let title = match value {
        Value::String(title) => title.clone(),
        Value::Mapping(map) => text_of(field(map, "Title"))?.to_string(),
        _ => return None,
    };
    Some(TodoGroup {
        id,
        title,
        raw: value.clone(),
    })
}

fn group_from_sequence(value: &Value) -> Option<TodoGroup> {
    let map = value.as_mapping()?;
    let id = text_of(field(map, "ID"))?.to_string();
    let title = text_of(field(map, "Title"))?.to_string();
    Some(TodoGroup {
        id,
        title,
        raw: value.clone(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const SYNTHETIC: &str = r#"TodoDataList:
  7d000000-0000-4000-8000-000000000001:
    ID: 7d000000-0000-4000-8000-000000000001
    Title: Write the report
    Status: false
    CreateTime: 2026-12-01T09:00:00
    UpdateTime: 2026-12-01T09:30:00
    EndTime:
    DueDate: 2026-12-10T00:00:00
    HasDueTime: false
    Priority: 2
    GroupId: 7c000000-0000-4000-8000-000000000001
    AlarmEnabled: true
    LastAlarmKey: keep-this-key
    FutureItemField:
      nested: [1, 2, 3]
  7d000000-0000-4000-8000-000000000002:
    ID: 7d000000-0000-4000-8000-000000000002
    Title: Already done
    Status: true
    CreateTime: 2026-12-01T10:00:00
    UpdateTime: 2026-12-01T10:00:00
    EndTime: 2026-12-02T11:00:00
    DueDate:
    HasDueTime: false
    Priority: 1
    GroupId: 7c000000-0000-4000-8000-000000000001
    AlarmEnabled: false
    LastAlarmKey:
TodoGroupList:
  7c000000-0000-4000-8000-000000000001: Work
  7c000000-0000-4000-8000-000000000002: Personal
TodoGroupOrder:
  - 7c000000-0000-4000-8000-000000000001
  - 7c000000-0000-4000-8000-000000000002
SelectedTodoGroupId: 7c000000-0000-4000-8000-000000000001
IsEndTaskVisible: true
FutureRootField:
  keep: this too
"#;

    fn work() -> &'static str {
        "7c000000-0000-4000-8000-000000000001"
    }

    fn report() -> &'static str {
        "7d000000-0000-4000-8000-000000000001"
    }

    #[test]
    fn a_first_generation_file_round_trips_with_unknown_fields() {
        let mut setting = TodoSetting::parse(SYNTHETIC).unwrap();
        assert!(setting.toggle_item(report()));
        assert_eq!(setting.item(report()).unwrap().status(), true);
        assert!(setting.item(report()).unwrap().end_time().is_some());
        assert!(setting.rename_item(report(), "Write the final report"));
        let id = setting.add_item("  Buy milk  ", work()).unwrap();
        assert_eq!(setting.item(&id).unwrap().title(), "Buy milk");
        assert!(setting.delete_item("7d000000-0000-4000-8000-000000000002"));

        let text = setting.to_yaml().unwrap();
        let value: Value = serde_yaml::from_str(&text).unwrap();
        let root = value.as_mapping().unwrap();
        assert!(field(root, "FutureRootField").is_some());
        assert_eq!(
            field(root, "FutureRootField").and_then(|v| v.as_mapping()).and_then(|m| field(m, "keep")),
            Some(&Value::String("this too".to_string()))
        );
        let data = field(root, "TodoDataList").and_then(Value::as_mapping).unwrap();
        let report_value = data
            .get(&Value::String(report().to_string()))
            .and_then(Value::as_mapping)
            .unwrap();
        assert!(field(report_value, "FutureItemField").is_some());
        assert_eq!(text_of(field(report_value, "LastAlarmKey")), Some("keep-this-key"));
        assert_eq!(text_of(field(report_value, "Title")), Some("Write the final report"));
        let again = TodoSetting::parse(&text).unwrap();
        assert_eq!(again.item(report()).unwrap().priority(), Priority::High);
        assert_eq!(again.item(report()).unwrap().last_alarm_key(), "keep-this-key");
        assert_eq!(again.item(report()).unwrap().title(), "Write the final report");
        assert_eq!(again.shown_items(work(), true).len(), 2);
        assert_eq!(again.item_count(), 2);
        assert!(again.item("7d000000-0000-4000-8000-000000000002").is_none());
    }

    #[test]
    fn unknown_fields_in_group_objects_survive_group_changes() {
        let mut setting = TodoSetting::parse(
            r#"TodoGroupList:
  g1:
    ID: g1
    Title: Work
    Colour: blue
TodoGroupOrder: [g1]
SelectedTodoGroupId: g1
IsEndTaskVisible: false
FutureRoot: 42
"#,
        )
        .unwrap();
        assert_eq!(setting.groups()[0].title, "Work");
        assert_eq!(setting.show_completed(), false);
        setting.rename_group("g1", "Office");
        let id = setting.add_group("Home").unwrap();
        assert!(setting.select_group(&id));
        let text = setting.to_yaml().unwrap();
        let root: Value = serde_yaml::from_str(&text).unwrap();
        let groups = field(root.as_mapping().unwrap(), "TodoGroupList").and_then(Value::as_mapping).unwrap();
        let g1 = groups
            .get(&Value::String("g1".into()))
            .and_then(Value::as_mapping)
            .unwrap();
        assert_eq!(text_of(field(g1, "Title")), Some("Office"));
        assert_eq!(text_of(field(g1, "Colour")), Some("blue"));
        assert_eq!(int_of(field(root.as_mapping().unwrap(), "FutureRoot")), Some(42));
        let new_group = groups
            .get(&Value::String(id))
            .and_then(Value::as_mapping)
            .unwrap();
        assert_eq!(text_of(field(new_group, "Title")), Some("Home"));
        assert!(field(new_group, "ID").is_some());
    }

    #[test]
    fn a_sequence_shaped_list_is_saved_as_a_sequence() {
        let mut setting = TodoSetting::parse(
            r#"TodoDataList:
  - ID: t1
    Title: First
    Status: false
    GroupId: g1
    FutureItem: keep
  - just a scalar we do not understand
TodoGroupList:
  g1: Work
TodoGroupOrder: [g1]
SelectedTodoGroupId: g1
IsEndTaskVisible: true
"#,
        )
        .unwrap();
        assert!(setting.toggle_item("t1"));
        assert!(setting.add_item("Second", "g1").is_some());
        let text = setting.to_yaml().unwrap();
        let root: Value = serde_yaml::from_str(&text).unwrap();
        let list = field(root.as_mapping().unwrap(), "TodoDataList")
            .and_then(Value::as_sequence)
            .unwrap();
        assert_eq!(list.len(), 3);
        assert_eq!(
            text_of(list[0].as_mapping().and_then(|m| field(m, "FutureItem"))),
            Some("keep")
        );
        assert!(list[0].as_mapping().unwrap().get(&key("Status")).and_then(Value::as_bool).unwrap());
        assert_eq!(list[1].as_str(), Some("just a scalar we do not understand"));
    }

    #[test]
    fn first_generation_timestamps_and_a_bom_are_understood() {
        for text in [
            "2026-12-11T12:34:56",
            "2026-12-11T12:34:56.1234567",
            "2026-12-11T12:34:56Z",
            "2026-12-11T12:34:56.1234567+09:00",
            "2026-12-11",
        ] {
            assert!(parse_datetime(Some(&Value::String(text.to_string()))).is_some(), "{text}");
        }
        let setting = TodoSetting::parse("\u{feff}TodoGroupList:\n  g1: Work\n").unwrap();
        assert_eq!(setting.groups()[0].title, "Work");
    }

    #[test]
    fn done_items_are_appended_only_when_requested() {
        let mut setting = TodoSetting::parse(SYNTHETIC).unwrap();
        let open = setting.shown_items(work(), false);
        assert_eq!(open.iter().map(|i| i.title()).collect::<Vec<_>>(), ["Write the report"]);
        let all = setting.shown_items(work(), true);
        assert_eq!(all.iter().map(|i| i.title()).collect::<Vec<_>>(), ["Write the report", "Already done"]);
        setting.toggle_item(report());
        assert_eq!(setting.shown_items(work(), false).len(), 0);
        assert_eq!(setting.shown_items(work(), true).len(), 2);
        setting.toggle_item(report());
        assert!(setting.item(report()).unwrap().end_time().is_none());
    }

    #[test]
    fn due_todo_alarms_follow_the_first_generation_rules() {
        let yaml = r#"
TodoDataList:
  aaaa0000-0000-4000-8000-000000000001:
    ID: aaaa0000-0000-4000-8000-000000000001
    Title: Due now
    Status: false
    DueDate: 2026-12-17T09:00:00
    HasDueTime: true
    GroupId: g1
    AlarmEnabled: true
    LastAlarmKey: ""
  aaaa0000-0000-4000-8000-000000000002:
    ID: aaaa0000-0000-4000-8000-000000000002
    Title: Already said
    Status: false
    DueDate: 2026-12-17T09:00:00
    HasDueTime: true
    GroupId: g1
    AlarmEnabled: true
    LastAlarmKey: aaaa0000000040008000000000000002_202612170900
  aaaa0000-0000-4000-8000-000000000003:
    ID: aaaa0000-0000-4000-8000-000000000003
    Title: Too old
    Status: false
    DueDate: 2026-12-15T09:00:00
    HasDueTime: true
    GroupId: g1
    AlarmEnabled: true
    LastAlarmKey: ""
  aaaa0000-0000-4000-8000-000000000004:
    ID: aaaa0000-0000-4000-8000-000000000004
    Title: No time
    Status: false
    DueDate: 2026-12-17T00:00:00
    HasDueTime: false
    GroupId: g1
    AlarmEnabled: true
    LastAlarmKey: ""
TodoGroupList:
  g1: Todo
"#;
        let mut setting = TodoSetting::parse(yaml).unwrap();
        let now =
            NaiveDateTime::parse_from_str("2026-12-17T09:01:00", "%Y-%m-%dT%H:%M:%S").unwrap();
        let due = setting.due_alarms(now);
        assert_eq!(due.len(), 1);
        assert_eq!(due[0].title, "Due now");
        assert!(setting.mark_alarm_said(&due[0].id, &due[0].key));
        assert!(setting.due_alarms(now).is_empty());
    }

    #[test]
    fn dates_use_the_first_generations_overdue_rule() {
        let mut setting = TodoSetting::parse(SYNTHETIC).unwrap();
        let now = NaiveDate::from_ymd_opt(2026, 12, 11).unwrap().and_hms_opt(12, 0, 0).unwrap();
        assert!(setting.item(report()).unwrap().is_overdue_at(now));
        setting.item_mut(report()).unwrap().fields.insert(key("DueDate"), Value::String("2026-12-11T00:00:00".into()));
        assert!(!setting.item(report()).unwrap().is_overdue_at(now));
        setting.item_mut(report()).unwrap().fields.insert(key("HasDueTime"), Value::Bool(true));
        setting.item_mut(report()).unwrap().fields.insert(key("DueDate"), Value::String("2026-12-11T11:59:00".into()));
        assert!(setting.item(report()).unwrap().is_overdue_at(now));
        setting.toggle_item(report());
        assert!(!setting.item(report()).unwrap().is_overdue_at(now));
    }

    #[test]
    fn group_order_selection_and_deletion_move_items() {
        let mut setting = TodoSetting::parse(SYNTHETIC).unwrap();
        let personal = "7c000000-0000-4000-8000-000000000002";
        assert_eq!(setting.ordered_groups().iter().map(|g| g.id.as_str()).collect::<Vec<_>>(), [work(), personal]);
        assert!(setting.select_group(personal));
        assert_eq!(setting.selected_group(), personal);
        assert_eq!(setting.delete_group(work()).as_deref(), Some(personal));
        assert_eq!(setting.selected_group(), personal);
        assert_eq!(setting.item(report()).unwrap().group_id(), personal);
        assert!(setting.delete_group(personal).is_none());
        let text = setting.to_yaml().unwrap();
        assert!(TodoSetting::parse(&text).is_ok());
    }

    #[test]
    fn a_missing_file_is_written_only_when_saved() {
        let file = std::env::temp_dir().join(format!("scrollpocket2-todo-missing-{}.yaml", std::process::id()));
        let _ = std::fs::remove_file(&file);
        let mut setting = TodoSetting::load(file.clone());
        assert!(!setting.load_failed());
        assert!(!file.exists());
        let group = setting.selected_group().to_string();
        setting.add_item("First task", &group).unwrap();
        setting.save().unwrap();
        assert!(file.exists());
        let text = std::fs::read_to_string(&file).unwrap();
        let again = TodoSetting::parse(&text).unwrap();
        assert_eq!(again.shown_items(DEFAULT_GROUP_ID, true)[0].title(), "First task");
        assert!(!file.with_extension("yaml.tmp").exists());
        std::fs::remove_file(file).unwrap();
    }

    fn guard_dir(label: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "scrollpocket2-todo-{label}-{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn an_unreadable_todo_file_is_not_saved_over() {
        let dir = guard_dir("readfail");
        let file = dir.join(FILE_NAME);
        std::fs::create_dir(&file).unwrap();
        let mut setting = TodoSetting::load(file.clone());
        assert!(setting.load_failed());
        let err = setting.save().unwrap_err();
        assert!(err.to_string().contains("could not be read"), "{err}");
        assert!(setting.save_to(&file).is_err());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_damaged_todo_file_is_kept_when_the_bad_rename_fails() {
        let dir = guard_dir("badrename");
        let file = dir.join(FILE_NAME);
        let broken = b"TodoDataList: [";
        std::fs::write(&file, broken).unwrap();
        let bad = file.with_extension("yaml.bad");
        std::fs::create_dir(&bad).unwrap();
        std::fs::write(bad.join("occupied"), b"keep").unwrap();
        let mut setting = TodoSetting::load(file.clone());
        assert!(setting.load_failed());
        assert!(setting.save().unwrap_err().to_string().contains("could not be read"));
        assert_eq!(std::fs::read(&file).unwrap(), broken);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_non_utf8_todo_file_is_not_saved_over() {
        let dir = guard_dir("lossy");
        let file = dir.join(FILE_NAME);
        let original = b"SelectedTodoGroupId: \x82\xa0\n";
        std::fs::write(&file, original).unwrap();
        let mut setting = TodoSetting::load(file.clone());
        assert!(setting.load_failed());
        assert!(setting.save().is_err());
        assert_eq!(std::fs::read(&file).unwrap(), original);
        let _ = std::fs::remove_dir_all(&dir);
    }
    #[test]
    fn a_damaged_shared_todo_is_left_in_place_and_not_saved_over() {
        let dir = guard_dir("team-damaged");
        let file = dir.join("Todo.yaml");
        std::fs::write(&file, "TodoDataList: [").unwrap();
        let mut setting = TodoSetting::load_team(file.clone(), "Me".into());
        assert!(setting.load_failed());
        assert!(setting.save().is_err());
        assert_eq!(std::fs::read_to_string(&file).unwrap(), "TodoDataList: [");
        assert!(!file.with_extension("yaml.bad").exists());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_team_todo_save_stamps_revision_and_keeps_personal_fields_out() {
        let dir = guard_dir("team-stamp");
        let file = dir.join("Todo.yaml");
        std::fs::write(
            &file,
            "TodoDataList: {}\nVersion: 1\nRevision: 2\nUpdatedBy: old\nFutureField: keep\n",
        )
        .unwrap();
        let mut setting = TodoSetting::load_team(file.clone(), "Me".into());
        assert_eq!(setting.stamp().revision, 2);
        let group = setting.selected_group().to_string();
        setting.add_item("Team task", &group).unwrap();
        setting.save().unwrap();
        let text = std::fs::read_to_string(&file).unwrap();
        assert!(text.contains("Revision: 3"), "{text}");
        assert!(text.contains("UpdatedBy: Me"), "{text}");
        assert!(text.contains("FutureField: keep"), "{text}");
        assert!(!text.contains("IsEndTaskVisible"), "{text}");
        assert_eq!(setting.stamp().revision, 3);
        // Saving again with no change does not churn the revision.
        setting.save().unwrap();
        assert_eq!(std::fs::read_to_string(&file).unwrap(), text);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_todo_file_changed_since_load_is_not_overwritten() {
        let dir = guard_dir("conflict");
        let file = dir.join(FILE_NAME);
        let original = format!("{SYNTHETIC}\nFutureField: keep-me\n");
        std::fs::write(&file, &original).unwrap();
        let mut setting = TodoSetting::load(file.clone());
        // A normal save keeps fields this version does not know.
        setting.save().unwrap();
        assert!(std::fs::read_to_string(&file).unwrap().contains("FutureField: keep-me"));
        // Someone else saved in between: the stale copy must not win.
        let external = original.replace("TabName", "ExternalName");
        let external = format!("{external}\nExternalMarker: yes\n");
        std::fs::write(&file, &external).unwrap();
        let group = setting.selected_group().to_string();
        setting.add_item("Stale task", &group).unwrap();
        assert!(setting.save().is_err());
        assert_eq!(std::fs::read_to_string(&file).unwrap(), external);
        let _ = std::fs::remove_dir_all(&dir);
    }
}