//! The first generation's `Config\StickyNoteSetting.yaml` and the note
//! bodies in `StickyNoteVault`.
//!
//! Both are read and written whole. Unknown keys stay in `raw` mappings at
//! every level, so a newer first-generation file can pass through this
//! version without losing fields. A note's text lives in its `PlainText`
//! property, in `<vault>\<id>\body.txt`, and as a rich document in
//! `<vault>\<id>\body.xamlpackage`; the package is read when it is there
//! and written again on every save.

use std::collections::HashSet;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use chrono::{DateTime, Duration, Local, NaiveDate, NaiveDateTime};
use serde::{Deserialize, Deserializer, Serialize, Serializer};
use serde_yaml::{Mapping, Number, Value};

use crate::{kept, log};
use super::rich::{self, Document};

pub const CONFIG_DIR: &str = "Config";
pub const FILE_NAME: &str = "StickyNoteSetting.yaml";
pub const VAULT_DIR: &str = "StickyNoteVault";
pub const DEFAULT_NOTEBOOK_ID: &str = "d3e4d31a-6f7e-40de-a2b4-43d81d9db05a";
pub const MIN_WIDTH: f64 = 180.0;
pub const MIN_HEIGHT: f64 = 120.0;
pub const MIN_FONT_SIZE: f64 = 10.0;
pub const MAX_FONT_SIZE: f64 = 50.0;
pub const DEFAULT_FONT_SIZE: f64 = 15.0;

/// A sticky reminder that has come due.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DueStickyReminder {
    pub id: String,
    pub title: String,
    pub at: NaiveDateTime,
    pub key: String,
}

/// The reminder choices the note menu offers.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ReminderPreset {
    Off,
    In10Minutes,
    In1Hour,
    Tomorrow9,
    Daily9,
    Weekly9,
}

impl ReminderPreset {
    pub fn repeat_kind(self) -> &'static str {
        match self {
            ReminderPreset::Daily9 => "Daily",
            ReminderPreset::Weekly9 => "Weekly",
            _ => "None",
        }
    }

    pub fn first_time(self, now: NaiveDateTime) -> Option<NaiveDateTime> {
        let at9 = |day: NaiveDate| day.and_hms_opt(9, 0, 0);
        match self {
            ReminderPreset::Off => None,
            ReminderPreset::In10Minutes => Some(now + Duration::minutes(10)),
            ReminderPreset::In1Hour => Some(now + Duration::hours(1)),
            ReminderPreset::Tomorrow9 => at9(now.date() + Duration::days(1)),
            ReminderPreset::Daily9 => {
                let today = at9(now.date())?;
                Some(if today > now {
                    today
                } else {
                    at9(now.date() + Duration::days(1))?
                })
            }
            ReminderPreset::Weekly9 => at9(now.date() + Duration::days(7)),
        }
    }
}

fn parse_reminder_time(text: &str) -> Option<NaiveDateTime> {
    let text = text.trim();
    if text.is_empty() {
        return None;
    }
    if let Ok(at) = DateTime::parse_from_rfc3339(text) {
        return Some(at.with_timezone(&Local).naive_local());
    }
    for format in [
        "%Y-%m-%dT%H:%M:%S%.f",
        "%Y-%m-%dT%H:%M:%S",
        "%Y-%m-%dT%H:%M",
        "%Y-%m-%d %H:%M:%S%.f",
        "%Y-%m-%d %H:%M:%S",
        "%Y-%m-%d %H:%M",
        "%Y/%m/%d %H:%M:%S",
        "%Y/%m/%d %H:%M",
    ] {
        if let Ok(at) = NaiveDateTime::parse_from_str(text, format) {
            return Some(at);
        }
    }
    NaiveDate::parse_from_str(text, "%Y-%m-%d")
        .ok()
        .and_then(|day| day.and_hms_opt(9, 0, 0))
}

fn format_reminder_time(at: NaiveDateTime) -> String {
    at.format("%Y-%m-%dT%H:%M:%S").to_string()
}

fn reminder_key(id: &str, at: NaiveDateTime) -> String {
    format!("{id}|{}", at.format("%Y-%m-%dT%H:%M"))
}

fn repeat_step(kind: &str) -> Option<Duration> {
    match kind.trim().to_ascii_lowercase().as_str() {
        "daily" | "day" => Some(Duration::days(1)),
        "weekly" | "week" => Some(Duration::days(7)),
        _ => None,
    }
}

fn key(name: &str) -> Value {
    Value::String(name.to_string())
}

fn field<'a>(map: &'a Mapping, name: &str) -> Option<&'a Value> {
    map.get(key(name))
}

fn text_of(value: Option<&Value>) -> Option<&str> {
    value.and_then(Value::as_str)
}

fn string_of(value: Option<&Value>) -> String {
    text_of(value).unwrap_or_default().to_string()
}

fn number_of(value: Option<&Value>) -> Option<f64> {
    match value? {
        Value::Number(n) => n.as_f64(),
        Value::String(s) => s.trim().parse().ok(),
        _ => None,
    }
}

fn bool_of(value: Option<&Value>) -> Option<bool> {
    match value? {
        Value::Bool(b) => Some(*b),
        Value::String(s) if s.eq_ignore_ascii_case("true") => Some(true),
        Value::String(s) if s.eq_ignore_ascii_case("false") => Some(false),
        _ => None,
    }
}

fn string_value(s: &str) -> Value {
    Value::String(s.to_string())
}

fn put(map: &mut Mapping, name: &str, value: Value) {
    map.insert(key(name), value);
}

fn put_string(map: &mut Mapping, name: &str, value: &str) {
    put(map, name, string_value(value));
}

fn put_number(map: &mut Mapping, name: &str, value: f64) {
    put(map, name, Value::Number(Number::from(value)));
}

fn put_bool(map: &mut Mapping, name: &str, value: bool) {
    put(map, name, Value::Bool(value));
}

fn put_optional_string(map: &mut Mapping, name: &str, value: &Option<String>) {
    put(
        map,
        name,
        match value {
            Some(v) => string_value(v),
            None => Value::Null,
        },
    );
}

/// `12:34` minutes and seconds used by the clock and the tests.
pub fn clamp(value: f64, low: f64, high: f64) -> f64 {
    if !value.is_finite() {
        return low;
    }
    value.clamp(low, high)
}

/// A UUID-shaped id, made with the standard library so tests need no OS.
pub fn new_id() -> String {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let count = NEXT.fetch_add(1, Ordering::Relaxed);
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    let mut bytes = [0u8; 16];
    for (i, chunk) in bytes.chunks_mut(8).enumerate() {
        use std::collections::hash_map::RandomState;
        use std::hash::{BuildHasher, Hasher};
        let mut h = RandomState::new().build_hasher();
        h.write_u128(nanos);
        h.write_u64(count);
        h.write_usize(i);
        chunk.copy_from_slice(&h.finish().to_le_bytes());
    }
    bytes[6] = (bytes[6] & 0x0f) | 0x40;
    bytes[8] = (bytes[8] & 0x3f) | 0x80;
    let hex: String = bytes.iter().map(|b| format!("{b:02x}")).collect();
    format!(
        "{}-{}-{}-{}-{}",
        &hex[0..8],
        &hex[8..12],
        &hex[12..16],
        &hex[16..20],
        &hex[20..32]
    )
}

/// `Guid.ToString("N")`: the folder a note's body lives in.
pub fn note_folder_name(id: &str) -> String {
    let compact: String = id
        .trim()
        .trim_start_matches('{')
        .trim_end_matches('}')
        .chars()
        .filter(|c| *c != '-')
        .collect();
    if compact.len() == 32 && compact.chars().all(|c| c.is_ascii_hexdigit()) {
        return compact.to_ascii_lowercase();
    }
    // A damaged id must not be able to point outside the vault.
    let safe: String = id
        .chars()
        .filter(|c| c.is_ascii_alphanumeric())
        .collect::<String>()
        .to_ascii_lowercase();
    if safe.is_empty() { "note".to_string() } else { safe }
}

pub fn now_stamp() -> String {
    Local::now().to_rfc3339()
}

fn parse_datetime(text: &str) -> Option<NaiveDateTime> {
    let s = text.trim();
    if s.is_empty() {
        return None;
    }
    if let Ok(dt) = DateTime::parse_from_rfc3339(s) {
        return Some(dt.with_timezone(&Local).naive_local());
    }
    for format in [
        "%Y-%m-%dT%H:%M:%S%.f%:z",
        "%Y-%m-%dT%H:%M:%S%.f",
        "%Y-%m-%d %H:%M:%S%.f",
        "%Y-%m-%dT%H:%M",
    ] {
        if let Ok(dt) = NaiveDateTime::parse_from_str(s, format) {
            return Some(dt);
        }
        if let Ok(dt) = DateTime::parse_from_str(s, format) {
            return Some(dt.with_timezone(&Local).naive_local());
        }
    }
    NaiveDate::parse_from_str(s, "%Y-%m-%d")
        .ok()?
        .and_hms_opt(0, 0, 0)
}

fn time_key(text: &str) -> i64 {
    parse_datetime(text)
        .map(|dt| dt.and_utc().timestamp_millis())
        .unwrap_or(0)
}

/// The first line, at most 40 characters, as the first generation's
/// `StickyNoteService.CreateTitle` did it. Empty text uses the creation time.
pub fn create_title(text: &str, create_time: &str) -> String {
    let empty = parse_datetime(create_time)
        .map(|dt| dt.format("%Y/%m/%d %H:%M").to_string())
        .unwrap_or_default();
    if text.trim().is_empty() {
        return empty;
    }
    let first = text
        .replace("\r\n", "\n")
        .split('\n')
        .next()
        .unwrap_or_default()
        .trim()
        .to_string();
    let first = if first.is_empty() { empty } else { first };
    first.chars().take(40).collect()
}

#[derive(Clone, Debug, PartialEq)]
pub struct StickyNote {
    pub id: String,
    pub notebook_id: String,
    pub title: String,
    pub plain_text: String,
    /// Not part of the YAML: the formatted body kept in `body.xamlpackage`.
    pub document: Document,
    pub body_format: String,
    pub create_time: String,
    pub update_time: String,
    pub is_visible: bool,
    pub is_deleted: bool,
    pub deleted_at: Option<String>,
    pub is_starred: bool,
    pub is_locked: bool,
    pub is_topmost: bool,
    pub keep_visible_when_folded: bool,
    pub color_key: String,
    pub opacity: f64,
    pub left: f64,
    pub top: f64,
    pub width: f64,
    pub height: f64,
    pub font_size: f64,
    pub is_title_custom: bool,
    pub is_minimized: bool,
    pub reminder_time: Option<String>,
    pub reminder_repeat_kind: String,
    pub last_reminder_key: String,
    pub sort_order: i64,
    raw: Mapping,
}

impl Default for StickyNote {
    fn default() -> Self {
        let now = now_stamp();
        StickyNote {
            id: new_id(),
            notebook_id: DEFAULT_NOTEBOOK_ID.to_string(),
            title: String::new(),
            plain_text: String::new(),
            document: Document::default(),
            body_format: "XamlPackage".to_string(),
            create_time: now.clone(),
            update_time: now,
            is_visible: true,
            is_deleted: false,
            deleted_at: None,
            is_starred: false,
            is_locked: false,
            is_topmost: false,
            keep_visible_when_folded: false,
            color_key: "Yellow".to_string(),
            opacity: 1.0,
            left: 100.0,
            top: 100.0,
            width: 260.0,
            height: 220.0,
            font_size: 0.0,
            is_title_custom: false,
            is_minimized: false,
            reminder_time: None,
            reminder_repeat_kind: "None".to_string(),
            last_reminder_key: String::new(),
            sort_order: 0,
            raw: Mapping::new(),
        }
    }
}

impl StickyNote {
    pub fn from_mapping(map: &Mapping, fallback_id: &str) -> StickyNote {
        let now = now_stamp();
        let plain_text = string_of(field(map, "PlainText"));
        let mut note = StickyNote {
            id: string_of(field(map, "ID")),
            notebook_id: string_of(field(map, "NotebookId")),
            title: string_of(field(map, "Title")),
            plain_text: plain_text.clone(),
            document: Document::from_plain_text(&plain_text),
            body_format: string_of(field(map, "BodyFormat")),
            create_time: text_of(field(map, "CreateTime"))
                .filter(|s| !s.trim().is_empty())
                .unwrap_or(&now)
                .to_string(),
            update_time: text_of(field(map, "UpdateTime"))
                .filter(|s| !s.trim().is_empty())
                .unwrap_or(&now)
                .to_string(),
            is_visible: bool_of(field(map, "IsVisible")).unwrap_or(true),
            is_deleted: bool_of(field(map, "IsDeleted")).unwrap_or(false),
            deleted_at: text_of(field(map, "DeletedAt")).map(str::to_string),
            is_starred: bool_of(field(map, "IsStarred")).unwrap_or(false),
            is_locked: bool_of(field(map, "IsLocked")).unwrap_or(false),
            is_topmost: bool_of(field(map, "IsTopmost")).unwrap_or(false),
            keep_visible_when_folded: bool_of(field(map, "KeepVisibleWhenFolded")).unwrap_or(false),
            color_key: string_of(field(map, "ColorKey")),
            opacity: number_of(field(map, "Opacity")).unwrap_or(1.0),
            left: number_of(field(map, "Left")).unwrap_or(100.0),
            top: number_of(field(map, "Top")).unwrap_or(100.0),
            width: number_of(field(map, "Width")).unwrap_or(260.0),
            height: number_of(field(map, "Height")).unwrap_or(220.0),
            font_size: number_of(field(map, "FontSize")).unwrap_or(0.0),
            is_title_custom: bool_of(field(map, "IsTitleCustom")).unwrap_or(false),
            is_minimized: bool_of(field(map, "IsMinimized")).unwrap_or(false),
            reminder_time: text_of(field(map, "ReminderTime")).map(str::to_string),
            reminder_repeat_kind: string_of(field(map, "ReminderRepeatKind")),
            last_reminder_key: string_of(field(map, "LastReminderKey")),
            sort_order: number_of(field(map, "SortOrder")).unwrap_or(0.0) as i64,
            raw: map.clone(),
        };
        if note.id.trim().is_empty() {
            note.id = fallback_id.to_string();
        }
        note.normalize();
        note
    }

    /// The first generation's `Normalize`, including its font size limits.
    pub fn normalize(&mut self) {
        if self.id.trim().is_empty() {
            self.id = new_id();
        }
        if self.body_format.trim().is_empty() {
            self.body_format = "XamlPackage".to_string();
        }
        if self.color_key.trim().is_empty() {
            self.color_key = "Yellow".to_string();
        }
        if self.opacity <= 0.25 || self.opacity > 1.0 || !self.opacity.is_finite() {
            self.opacity = 1.0;
        }
        if self.width < MIN_WIDTH {
            self.width = MIN_WIDTH;
        }
        if self.height < MIN_HEIGHT {
            self.height = MIN_HEIGHT;
        }
        if !(self.font_size > 0.0) {
            self.font_size = 0.0;
        } else {
            self.font_size = self.font_size.clamp(MIN_FONT_SIZE, MAX_FONT_SIZE);
        }
        if self.reminder_repeat_kind.is_empty() {
            self.reminder_repeat_kind = "None".to_string();
        }
    }

    /// The property names the first generation's C# class exposes.
    #[allow(non_snake_case)]
    pub fn ID(&self) -> &str { &self.id }
    #[allow(non_snake_case)]
    pub fn NotebookId(&self) -> &str { &self.notebook_id }
    #[allow(non_snake_case)]
    pub fn Title(&self) -> &str { &self.title }
    #[allow(non_snake_case)]
    pub fn PlainText(&self) -> &str { &self.plain_text }
    #[allow(non_snake_case)]
    pub fn BodyFormat(&self) -> &str { &self.body_format }
    #[allow(non_snake_case)]
    pub fn CreateTime(&self) -> &str { &self.create_time }
    #[allow(non_snake_case)]
    pub fn UpdateTime(&self) -> &str { &self.update_time }
    #[allow(non_snake_case)]
    pub fn IsVisible(&self) -> bool { self.is_visible }
    #[allow(non_snake_case)]
    pub fn IsDeleted(&self) -> bool { self.is_deleted }
    #[allow(non_snake_case)]
    pub fn IsTopmost(&self) -> bool { self.is_topmost }
    #[allow(non_snake_case)]
    pub fn KeepVisibleWhenFolded(&self) -> bool { self.keep_visible_when_folded }
    #[allow(non_snake_case)]
    pub fn ColorKey(&self) -> &str { &self.color_key }
    #[allow(non_snake_case)]
    pub fn Opacity(&self) -> f64 { self.opacity }
    #[allow(non_snake_case)]
    pub fn Left(&self) -> f64 { self.left }
    #[allow(non_snake_case)]
    pub fn Top(&self) -> f64 { self.top }
    #[allow(non_snake_case)]
    pub fn Width(&self) -> f64 { self.width }
    #[allow(non_snake_case)]
    pub fn Height(&self) -> f64 { self.height }
    #[allow(non_snake_case)]
    pub fn FontSize(&self) -> f64 { self.font_size }
    #[allow(non_snake_case)]
    pub fn IsTitleCustom(&self) -> bool { self.is_title_custom }
    #[allow(non_snake_case)]
    pub fn IsMinimized(&self) -> bool { self.is_minimized }
    #[allow(non_snake_case)]
    pub fn SortOrder(&self) -> i64 { self.sort_order }

    /// Unknown properties, kept from the first generation's file.
    pub fn raw(&self) -> &Mapping { &self.raw }

    pub fn to_mapping(&self) -> Mapping {
        let mut map = self.raw.clone();
        put_string(&mut map, "ID", &self.id);
        put_string(&mut map, "NotebookId", &self.notebook_id);
        put_string(&mut map, "Title", &self.title);
        put_string(&mut map, "PlainText", &self.plain_text);
        put_string(&mut map, "BodyFormat", &self.body_format);
        let now = now_stamp();
        put_string(&mut map, "CreateTime", if self.create_time.is_empty() { &now } else { &self.create_time });
        put_string(&mut map, "UpdateTime", if self.update_time.is_empty() { &now } else { &self.update_time });
        put_bool(&mut map, "IsVisible", self.is_visible);
        put_bool(&mut map, "IsDeleted", self.is_deleted);
        put_optional_string(&mut map, "DeletedAt", &self.deleted_at);
        put_bool(&mut map, "IsStarred", self.is_starred);
        put_bool(&mut map, "IsLocked", self.is_locked);
        put_bool(&mut map, "IsTopmost", self.is_topmost);
        put_bool(&mut map, "KeepVisibleWhenFolded", self.keep_visible_when_folded);
        put_string(&mut map, "ColorKey", &self.color_key);
        put_number(&mut map, "Opacity", self.opacity);
        put_number(&mut map, "Left", self.left);
        put_number(&mut map, "Top", self.top);
        put_number(&mut map, "Width", self.width);
        put_number(&mut map, "Height", self.height);
        put_number(&mut map, "FontSize", self.font_size);
        put_bool(&mut map, "IsTitleCustom", self.is_title_custom);
        put_bool(&mut map, "IsMinimized", self.is_minimized);
        put_optional_string(&mut map, "ReminderTime", &self.reminder_time);
        put_string(&mut map, "ReminderRepeatKind", &self.reminder_repeat_kind);
        put_string(&mut map, "LastReminderKey", &self.last_reminder_key);
        put(&mut map, "SortOrder", Value::Number(Number::from(self.sort_order)));
        map
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct StickyNotebook {
    pub id: String,
    pub name: String,
    pub create_time: String,
    pub update_time: String,
    pub is_deleted: bool,
    raw: Mapping,
}

impl Default for StickyNotebook {
    fn default() -> Self {
        let now = now_stamp();
        StickyNotebook {
            id: DEFAULT_NOTEBOOK_ID.to_string(),
            name: "Notes".to_string(),
            create_time: now.clone(),
            update_time: now,
            is_deleted: false,
            raw: Mapping::new(),
        }
    }
}

impl StickyNotebook {
    pub fn from_mapping(map: &Mapping, fallback_id: &str) -> StickyNotebook {
        let now = now_stamp();
        let mut book = StickyNotebook {
            id: string_of(field(map, "ID")),
            name: string_of(field(map, "Name")),
            create_time: text_of(field(map, "CreateTime"))
                .filter(|s| !s.trim().is_empty())
                .unwrap_or(&now)
                .to_string(),
            update_time: text_of(field(map, "UpdateTime"))
                .filter(|s| !s.trim().is_empty())
                .unwrap_or(&now)
                .to_string(),
            is_deleted: bool_of(field(map, "IsDeleted")).unwrap_or(false),
            raw: map.clone(),
        };
        if book.id.trim().is_empty() {
            book.id = fallback_id.to_string();
        }
        book
    }

    pub fn to_mapping(&self) -> Mapping {
        let mut map = self.raw.clone();
        put_string(&mut map, "ID", &self.id);
        put_string(&mut map, "Name", &self.name);
        let now = now_stamp();
        put_string(&mut map, "CreateTime", if self.create_time.is_empty() { &now } else { &self.create_time });
        put_string(&mut map, "UpdateTime", if self.update_time.is_empty() { &now } else { &self.update_time });
        put_bool(&mut map, "IsDeleted", self.is_deleted);
        map
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct StickyNoteSettings {
    pub default_color_key: String,
    pub palette_kind: String,
    pub default_width: f64,
    pub default_height: f64,
    pub default_opacity: f64,
    pub default_font_family: String,
    pub default_font_size: f64,
    pub ask_before_delete: bool,
    pub show_all_on_startup: bool,
    raw: Mapping,
}

impl Default for StickyNoteSettings {
    fn default() -> Self {
        StickyNoteSettings {
            default_color_key: "Yellow".to_string(),
            palette_kind: "Standard".to_string(),
            default_width: 260.0,
            default_height: 220.0,
            default_opacity: 1.0,
            default_font_family: "Meiryo".to_string(),
            default_font_size: DEFAULT_FONT_SIZE,
            ask_before_delete: true,
            show_all_on_startup: false,
            raw: Mapping::new(),
        }
    }
}

impl StickyNoteSettings {
    pub fn from_mapping(map: &Mapping) -> StickyNoteSettings {
        let mut setting = StickyNoteSettings {
            default_color_key: string_of(field(map, "DefaultColorKey")),
            palette_kind: string_of(field(map, "PaletteKind")),
            default_width: number_of(field(map, "DefaultWidth")).unwrap_or(260.0),
            default_height: number_of(field(map, "DefaultHeight")).unwrap_or(220.0),
            default_opacity: number_of(field(map, "DefaultOpacity")).unwrap_or(1.0),
            default_font_family: string_of(field(map, "DefaultFontFamily")),
            default_font_size: number_of(field(map, "DefaultFontSize")).unwrap_or(DEFAULT_FONT_SIZE),
            ask_before_delete: bool_of(field(map, "AskBeforeDelete")).unwrap_or(true),
            show_all_on_startup: bool_of(field(map, "ShowAllOnStartup")).unwrap_or(false),
            raw: map.clone(),
        };
        setting.normalize();
        setting
    }

    /// The old settings could not change these values, so their defaults mean
    /// "not chosen". The old Purple default is replaced by the new Yellow one.
    pub fn normalize(&mut self) {
        if self.default_color_key.trim().is_empty()
            || self.default_color_key.eq_ignore_ascii_case("Purple")
        {
            self.default_color_key = "Yellow".to_string();
        }
        if self.palette_kind.trim().is_empty() {
            self.palette_kind = "Standard".to_string();
        }
        self.default_width = clamp(self.default_width, MIN_WIDTH, 900.0);
        self.default_height = clamp(self.default_height, MIN_HEIGHT, 700.0);
        self.default_opacity = clamp(self.default_opacity, 0.25, 1.0);
        if self.default_font_family.trim().is_empty() {
            self.default_font_family = "Meiryo".to_string();
        }
        if self.default_font_size == 12.0 {
            self.default_font_size = DEFAULT_FONT_SIZE;
        }
        self.default_font_size = clamp(self.default_font_size, MIN_FONT_SIZE, MAX_FONT_SIZE);
    }

    pub fn to_mapping(&self) -> Mapping {
        let mut map = self.raw.clone();
        put_string(&mut map, "DefaultColorKey", &self.default_color_key);
        put_string(&mut map, "PaletteKind", &self.palette_kind);
        put_number(&mut map, "DefaultWidth", self.default_width);
        put_number(&mut map, "DefaultHeight", self.default_height);
        put_number(&mut map, "DefaultOpacity", self.default_opacity);
        put_string(&mut map, "DefaultFontFamily", &self.default_font_family);
        put_number(&mut map, "DefaultFontSize", self.default_font_size);
        put_bool(&mut map, "AskBeforeDelete", self.ask_before_delete);
        put_bool(&mut map, "ShowAllOnStartup", self.show_all_on_startup);
        map
    }
}

/// `StickyNoteSetting.yaml` plus the bodies in `StickyNoteVault`.
#[derive(Clone, Debug, PartialEq)]
pub struct StickyStore {
    file: PathBuf,
    /// This session could not read the file, so it must not be saved.
    load_failed: bool,
    vault: PathBuf,
    notes: Vec<StickyNote>,
    notebooks: Vec<StickyNotebook>,
    notebook_order: Vec<String>,
    settings: StickyNoteSettings,
    root: Mapping,
    /// Values under `StickyNoteDataList` that aren't mappings; kept as-is.
    extra_notes: Vec<(String, Value)>,
    extra_notebooks: Vec<(String, Value)>,
}

/// The same type under the name used in the task and the first generation.
pub type StickyNoteVault = StickyStore;

impl Default for StickyStore {
    fn default() -> Self {
        let mut store = StickyStore {
            file: PathBuf::new(),
            load_failed: false,
            vault: PathBuf::new(),
            notes: Vec::new(),
            notebooks: Vec::new(),
            notebook_order: Vec::new(),
            settings: StickyNoteSettings::default(),
            root: Mapping::new(),
            extra_notes: Vec::new(),
            extra_notebooks: Vec::new(),
        };
        store.ensure_defaults();
        store
    }
}

impl StickyStore {
    pub fn default_file() -> PathBuf {
        crate::config::data_dir().join(CONFIG_DIR).join(FILE_NAME)
    }

    pub fn default_vault() -> PathBuf {
        crate::config::data_dir().join(VAULT_DIR)
    }

    pub fn load_default() -> StickyStore {
        Self::load(Self::default_file(), Self::default_vault())
    }

    /// Reads `file`; `vault` holds the `<id>\body.txt` folders.
    pub fn load(file: impl AsRef<Path>, vault: impl AsRef<Path>) -> StickyStore {
        let file = file.as_ref().to_path_buf();
        let vault = vault.as_ref().to_path_buf();
        let text = match std::fs::read_to_string(&file) {
            Ok(text) => text,
            Err(e) if e.kind() == io::ErrorKind::NotFound => String::new(),
            Err(e) => {
                log::debug(&format!("reading {} failed: {e}", file.display()));
                let mut store = StickyStore::default();
                store.file = file;
                store.vault = vault;
                store.load_failed = true;
                return store;
            }
        };
        match Self::parse(&text) {
            Ok(mut store) => {
                store.file = file;
                store.vault = vault;
                store.read_body_fallbacks();
                store
            }
            Err(e) => {
                log::debug(&format!("{} is damaged: {e}", file.display()));
                let bad = file.with_extension("yaml.bad");
                let mut store = StickyStore::default();
                if let Err(rename) = std::fs::rename(&file, &bad) {
                    log::debug(&format!(
                        "putting {} aside as {} failed: {rename}",
                        file.display(),
                        bad.display()
                    ));
                    store.load_failed = true;
                }
                store.file = file;
                store.vault = vault;
                store
            }
        }
    }

    /// A file next to a `StickyNoteVault` folder, as after an import.
    pub fn load_file(file: impl AsRef<Path>) -> StickyStore {
        let file = file.as_ref();
        let base = file.parent().and_then(Path::parent).unwrap_or_else(|| Path::new("."));
        Self::load(file, base.join(VAULT_DIR))
    }

    /// Reads a `StickyNoteVault` folder. The metadata is the first
    /// generation's `Config\StickyNoteSetting.yaml` next to the vault, or a
    /// copy inside it when that is all a backup has.
    pub fn load_vault(vault: impl AsRef<Path>) -> StickyStore {
        let vault = vault.as_ref();
        let base = vault.parent().unwrap_or_else(|| Path::new("."));
        let beside = base.join(CONFIG_DIR).join(FILE_NAME);
        let inside = vault.join(FILE_NAME);
        let file = if beside.is_file() || !inside.is_file() { beside } else { inside };
        Self::load(file, vault)
    }

    pub fn load_from_vault(vault: impl AsRef<Path>) -> StickyStore {
        Self::load_vault(vault)
    }

    pub fn from_yaml(text: &str) -> Result<StickyStore, String> {
        Self::parse(text)
    }

    pub fn to_yaml_string(&self) -> Result<String, String> {
        self.to_yaml()
    }

    pub fn get_note(&self, id: &str) -> Option<&StickyNote> {
        self.note(id)
    }

    pub fn get_notes(&self) -> Vec<&StickyNote> {
        self.notes_sorted()
    }

    pub fn notes_mut(&mut self) -> &mut Vec<StickyNote> {
        &mut self.notes
    }

    pub fn settings_mut(&mut self) -> &mut StickyNoteSettings {
        &mut self.settings
    }

    pub fn parse(text: &str) -> Result<StickyStore, String> {
        let text = text.strip_prefix('\u{feff}').unwrap_or(text);
        let value: Value = if text.trim().is_empty() {
            Value::Null
        } else {
            serde_yaml::from_str(text).map_err(|e| e.to_string())?
        };
        let root = match value {
            Value::Mapping(map) => map,
            Value::Null => Mapping::new(),
            _ => return Err("the top level is not a mapping".to_string()),
        };
        let mut store = StickyStore { root: root.clone(), ..StickyStore::default() };
        store.root = root;

        if let Some(Value::Mapping(map)) = field(&store.root, "StickyNoteDataList") {
            for (key, value) in map {
                let id = key.as_str().unwrap_or_default().to_string();
                match value {
                    Value::Mapping(note) => store.notes.push(StickyNote::from_mapping(note, &id)),
                    _ => store.extra_notes.push((id, value.clone())),
                }
            }
        }
        if let Some(Value::Mapping(map)) = field(&store.root, "StickyNotebookList") {
            for (key, value) in map {
                let id = key.as_str().unwrap_or_default().to_string();
                match value {
                    Value::Mapping(book) => {
                        store.notebooks.push(StickyNotebook::from_mapping(book, &id))
                    }
                    _ => store.extra_notebooks.push((id, value.clone())),
                }
            }
        }
        if let Some(Value::Sequence(order)) = field(&store.root, "StickyNotebookOrder") {
            store.notebook_order = order
                .iter()
                .filter_map(|v| v.as_str().map(str::to_string))
                .collect();
        }
        if let Some(Value::Mapping(setting)) = field(&store.root, "StickyNoteSettingData") {
            store.settings = StickyNoteSettings::from_mapping(setting);
        }
        store.ensure_defaults();
        store.read_body_fallbacks();
        Ok(store)
    }

    fn ensure_defaults(&mut self) {
        let mut seen = HashSet::new();
        for note in &mut self.notes {
            if note.id.trim().is_empty() || !seen.insert(note.id.clone()) {
                note.id = new_id();
                seen.insert(note.id.clone());
            }
            note.normalize();
            if note.notebook_id.is_empty()
                || !self.notebooks.iter().any(|book| book.id == note.notebook_id)
            {
                note.notebook_id = DEFAULT_NOTEBOOK_ID.to_string();
            }
        }
        if self.notebooks.is_empty() {
            self.notebooks.push(StickyNotebook::default());
        }
        if self.notebook_order.is_empty() {
            self.notebook_order.push(DEFAULT_NOTEBOOK_ID.to_string());
        }
        if !self.notebooks.iter().any(|book| book.id == DEFAULT_NOTEBOOK_ID) {
            self.notebooks.insert(0, StickyNotebook::default());
        }
        self.settings.normalize();
    }

    fn body_path(&self, id: &str) -> PathBuf {
        self.vault.join(note_folder_name(id)).join("body.txt")
    }

    fn rich_body_path(&self, id: &str) -> PathBuf {
        self.vault
            .join(note_folder_name(id))
            .join("body.xamlpackage")
    }

    /// The package is what the first generation shows when it can read it;
    /// its `PlainText` stays as it is until the note is saved. A package that
    /// is missing or damaged falls back to the metadata, then `body.txt`.
    fn read_body_fallbacks(&mut self) {
        let has_vault = !self.vault.as_os_str().is_empty();
        for index in 0..self.notes.len() {
            if !has_vault {
                let text = self.notes[index].plain_text.clone();
                self.notes[index].document = Document::from_plain_text(&text);
                continue;
            }
            let id = self.notes[index].id.clone();
            let package_path = self.rich_body_path(&id);
            let package = std::fs::read(&package_path);
            let parsed = match &package {
                Ok(bytes) => rich::parse_xaml_package(bytes),
                Err(_) => None,
            };
            if package.is_ok() && parsed.is_none() {
                log::debug(&format!("reading {} failed", package_path.display()));
            }
            if let Some(document) = parsed {
                if self.notes[index].plain_text.is_empty() {
                    self.notes[index].plain_text = document.plain_text();
                }
                self.notes[index].document = document;
                continue;
            }
            if self.notes[index].plain_text.is_empty() {
                if let Ok(text) = std::fs::read_to_string(self.body_path(&id)) {
                    self.notes[index].plain_text = text.trim().to_string();
                }
            }
            let text = self.notes[index].plain_text.clone();
            self.notes[index].document = Document::from_plain_text(&text);
        }
    }

    pub fn file(&self) -> &Path {
        &self.file
    }

    pub fn vault(&self) -> &Path {
        &self.vault
    }

    pub fn notes(&self) -> &[StickyNote] {
        &self.notes
    }

    pub fn notebooks(&self) -> &[StickyNotebook] {
        &self.notebooks
    }

    pub fn settings(&self) -> &StickyNoteSettings {
        &self.settings
    }

    pub fn note(&self, id: &str) -> Option<&StickyNote> {
        self.notes.iter().find(|note| note.id == id)
    }

    pub fn note_mut(&mut self, id: &str) -> Option<&mut StickyNote> {
        self.notes.iter_mut().find(|note| note.id == id)
    }

    /// Live notes in the user's order, then the trash by most recent change.
    /// `SortOrder` is the first generation's field; notes without one keep
    /// the old newest-first order after the ordered ones.
    pub fn notes_sorted(&self) -> Vec<&StickyNote> {
        fn order_key(note: &StickyNote) -> (u8, i64) {
            if note.sort_order > 0 {
                (0, note.sort_order)
            } else {
                (1, 0)
            }
        }
        let mut notes: Vec<&StickyNote> = self.notes.iter().collect();
        notes.sort_by(|a, b| {
            (a.is_deleted)
                .cmp(&b.is_deleted)
                .then_with(|| {
                    if a.is_deleted {
                        std::cmp::Reverse(time_key(&a.update_time))
                            .cmp(&std::cmp::Reverse(time_key(&b.update_time)))
                    } else {
                        order_key(a).cmp(&order_key(b)).then_with(|| {
                            std::cmp::Reverse(time_key(&a.update_time))
                                .cmp(&std::cmp::Reverse(time_key(&b.update_time)))
                        })
                    }
                })
        });
        notes
    }

    /// Puts the live note at `from` at `to` and renumbers the live notes.
    pub fn reorder_live(&mut self, from: usize, to: usize) -> bool {
        let mut ids: Vec<String> = self
            .notes_sorted()
            .into_iter()
            .filter(|note| !note.is_deleted)
            .map(|note| note.id.clone())
            .collect();
        if from >= ids.len() || to >= ids.len() || from == to {
            return false;
        }
        let moved = ids.remove(from);
        ids.insert(to, moved);
        for (index, id) in ids.iter().enumerate() {
            if let Some(note) = self.note_mut(id) {
                note.sort_order = index as i64 + 1;
            }
        }
        true
    }

    pub fn create_note(&mut self, text: &str) -> String {
        let now = now_stamp();
        let setting = self.settings.clone();
        // A new note appears centred on the monitor under the mouse
        // cursor. Consecutive notes cascade down-right so they do not
        // land exactly on top of each other. Existing notes keep their
        // saved positions; only creation is centred.
        let (left, top) = crate::monitors::cursor_monitor()
            .or_else(|| {
                crate::monitors::enumerate()
                    .into_iter()
                    .find(|m| m.primary)
            })
            .map(|monitor| {
                let base = crate::monitors::centered_dip_position(
                    monitor.work_rect,
                    monitor.scale,
                    setting.default_width,
                    setting.default_height,
                    0.0,
                );
                let mut step = 0.0;
                while step < 28.0 * 8.0
                    && self.notes.iter().any(|note| {
                        note.is_visible
                            && !note.is_deleted
                            && (note.left - (base.0 + step)).abs() < 2.0
                            && (note.top - (base.1 + step)).abs() < 2.0
                    })
                {
                    step += 28.0;
                }
                crate::monitors::centered_dip_position(
                    monitor.work_rect,
                    monitor.scale,
                    setting.default_width,
                    setting.default_height,
                    step,
                )
            })
            .unwrap_or((100.0, 100.0));
        let mut note = StickyNote {
            left,
            top,
            id: new_id(),
            notebook_id: DEFAULT_NOTEBOOK_ID.to_string(),
            title: String::new(),
            plain_text: text.trim().to_string(),
            document: Document::from_plain_text(text),
            body_format: "XamlPackage".to_string(),
            create_time: now.clone(),
            update_time: now.clone(),
            is_visible: true,
            is_topmost: true,
            keep_visible_when_folded: false,
            color_key: setting.default_color_key.clone(),
            opacity: setting.default_opacity,
            width: setting.default_width,
            height: setting.default_height,
            sort_order: self.notes.len() as i64 + 1,
            ..StickyNote::default()
        };
        note.title = create_title(text, &now);
        note.normalize();
        let id = note.id.clone();
        self.notes.push(note);
        self.write_body(&id, text);
        id
    }


    pub fn set_note_reminder(&mut self, id: &str, preset: ReminderPreset, now: NaiveDateTime) {
        if let Some(note) = self.note_mut(id) {
            note.reminder_time = preset.first_time(now).map(format_reminder_time);
            note.reminder_repeat_kind = preset.repeat_kind().to_string();
            note.last_reminder_key.clear();
        }
    }

    /// Reminders due at `now`, marked as said and advanced when they
    /// repeat. A one-shot reminder more than a day late is left alone:
    /// it was set for a moment that has plainly passed. A repeating one
    /// says its latest occurrence and moves to the next future time.
    pub fn take_due_reminders(&mut self, now: NaiveDateTime) -> Vec<DueStickyReminder> {
        let mut due = Vec::new();
        for note in &mut self.notes {
            if note.is_deleted {
                continue;
            }
            let Some(mut at) = note.reminder_time.as_deref().and_then(parse_reminder_time) else {
                continue;
            };
            if at > now {
                continue;
            }
            let step = repeat_step(&note.reminder_repeat_kind);
            if let Some(step) = step {
                while at + step <= now {
                    at += step;
                }
            } else if now - at > Duration::hours(24) {
                continue;
            }
            let key = reminder_key(&note.id, at);
            if note.last_reminder_key == key {
                if let Some(step) = step {
                    note.reminder_time = Some(format_reminder_time(at + step));
                }
                continue;
            }
            note.last_reminder_key = key.clone();
            note.reminder_time = step.map(|step| format_reminder_time(at + step));
            if step.is_none() {
                note.reminder_repeat_kind = "None".to_string();
            }
            let title = if note.title.trim().is_empty() {
                note.plain_text
                    .lines()
                    .next()
                    .unwrap_or_default()
                    .trim()
                    .chars()
                    .take(80)
                    .collect()
            } else {
                note.title.clone()
            };
            due.push(DueStickyReminder {
                id: note.id.clone(),
                title,
                at,
                key,
            });
        }
        due
    }

    pub fn set_note_text(&mut self, id: &str, title: &str, body: &str) {
        let now = now_stamp();
        let Some(note) = self.note_mut(id) else { return };
        note.title = title.to_string();
        note.plain_text = body.trim().to_string();
        note.document = Document::from_plain_text(body);
        note.body_format = "XamlPackage".to_string();
        note.update_time = now;
        if !note.is_title_custom {
            note.title = create_title(body, &note.create_time);
        }
        let write = note.id.clone();
        self.write_body(&write, body);
    }

    /// Replaces the formatted body, and the plain text derived from it.
    pub fn set_note_document(&mut self, id: &str, document: Document) {
        let now = now_stamp();
        let Some(note) = self.note_mut(id) else { return };
        let mut document = document;
        document.normalize();
        let plain = document.plain_text();
        note.plain_text = plain.trim().to_string();
        note.document = document;
        note.body_format = "XamlPackage".to_string();
        note.update_time = now;
        if !note.is_title_custom {
            note.title = create_title(&plain, &note.create_time);
        }
        self.write_body(id, &plain);
    }

    pub fn set_note_title(&mut self, id: &str, title: &str) {
        let now = now_stamp();
        if let Some(note) = self.note_mut(id) {
            note.title = title.to_string();
            note.is_title_custom = true;
            note.update_time = now;
        }
    }

    pub fn set_note_color(&mut self, id: &str, color_key: &str) {
        if let Some(note) = self.note_mut(id) {
            note.color_key = if color_key.trim().is_empty() {
                "Yellow".to_string()
            } else {
                color_key.to_string()
            };
        }
    }

    pub fn set_note_opacity(&mut self, id: &str, opacity: f64) {
        if let Some(note) = self.note_mut(id) {
            note.opacity = if opacity <= 0.25 || opacity > 1.0 || !opacity.is_finite() {
                1.0
            } else {
                opacity
            };
        }
    }

    pub fn set_note_geometry(&mut self, id: &str, left: f64, top: f64, width: f64, height: f64) {
        if let Some(note) = self.note_mut(id) {
            note.left = left;
            note.top = top;
            note.width = width.max(MIN_WIDTH);
            note.height = height.max(MIN_HEIGHT);
        }
    }

    pub fn set_note_visible(&mut self, id: &str, visible: bool) {
        if let Some(note) = self.note_mut(id) {
            note.is_visible = visible;
            if visible {
                note.is_deleted = false;
            }
        }
    }

    pub fn set_note_topmost(&mut self, id: &str, topmost: bool) {
        if let Some(note) = self.note_mut(id) {
            note.is_topmost = topmost;
        }
    }

    pub fn set_note_keep_visible_when_folded(&mut self, id: &str, keep: bool) {
        if let Some(note) = self.note_mut(id) {
            note.keep_visible_when_folded = keep;
        }
    }

    pub fn set_note_minimized(&mut self, id: &str, minimized: bool) {
        if let Some(note) = self.note_mut(id) {
            note.is_minimized = minimized;
        }
    }

    pub fn delete_note(&mut self, id: &str) {
        let now = now_stamp();
        if let Some(note) = self.note_mut(id) {
            note.is_deleted = true;
            note.is_visible = false;
            note.deleted_at = Some(now.clone());
            note.update_time = now;
        }
    }

    pub fn restore_note(&mut self, id: &str) {
        let now = now_stamp();
        if let Some(note) = self.note_mut(id) {
            note.is_deleted = false;
            note.deleted_at = None;
            note.update_time = now;
        }
    }

    /// Removes the note and its body folder. Returns whether it was there.
    pub fn purge_note(&mut self, id: &str) -> bool {
        let before = self.notes.len();
        self.notes.retain(|note| note.id != id);
        if self.notes.len() == before {
            return false;
        }
        if !self.vault.as_os_str().is_empty() {
            let folder = self.vault.join(note_folder_name(id));
            if folder.is_dir() {
                let _ = std::fs::remove_dir_all(folder);
            }
        }
        true
    }

    pub fn touch(&mut self, id: &str) {
        let now = now_stamp();
        if let Some(note) = self.note_mut(id) {
            note.update_time = now;
        }
    }

    fn write_body(&self, id: &str, body: &str) {
        if self.vault.as_os_str().is_empty() {
            return;
        }
        let folder = self.vault.join(note_folder_name(id));
        if let Err(e) = std::fs::create_dir_all(&folder) {
            log::debug(&format!("making {} failed: {e}", folder.display()));
            return;
        }
        let text_path = folder.join("body.txt");
        if let Err(e) = kept::write(&text_path, body.as_bytes().to_vec()) {
            log::debug(&format!("writing {} failed: {e}", text_path.display()));
        }
        let Some(note) = self.note(id) else { return };
        let package_path = self.rich_body_path(id);
        if let Err(e) = kept::write(&package_path, rich::write_xaml_package(&note.document)) {
            log::debug(&format!("writing {} failed: {e}", package_path.display()));
        }
    }

    pub fn to_yaml(&self) -> Result<String, String> {
        let mut root = self.root.clone();
        let mut notes = Mapping::new();
        for note in &self.notes {
            notes.insert(key(&note.id), Value::Mapping(note.to_mapping()));
        }
        for (id, value) in &self.extra_notes {
            notes.insert(key(id), value.clone());
        }
        put(&mut root, "StickyNoteDataList", Value::Mapping(notes));

        let mut notebooks = Mapping::new();
        for book in &self.notebooks {
            notebooks.insert(key(&book.id), Value::Mapping(book.to_mapping()));
        }
        for (id, value) in &self.extra_notebooks {
            notebooks.insert(key(id), value.clone());
        }
        put(&mut root, "StickyNotebookList", Value::Mapping(notebooks));
        put(
            &mut root,
            "StickyNotebookOrder",
            Value::Sequence(self.notebook_order.iter().map(|id| string_value(id)).collect()),
        );
        put(
            &mut root,
            "StickyNoteSettingData",
            Value::Mapping(self.settings.to_mapping()),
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
        if let Some(parent) = file.parent().filter(|p| !p.as_os_str().is_empty()) {
            std::fs::create_dir_all(parent)?;
        }
        if !self.vault.as_os_str().is_empty() {
            std::fs::create_dir_all(&self.vault)?;
        }
        let text = self.to_yaml().map_err(io::Error::other)?;
        kept::write(file, text.into_bytes())
    }

    pub fn save(&self) -> io::Result<()> {
        if self.file.as_os_str().is_empty() {
            return Err(io::Error::new(io::ErrorKind::InvalidInput, "no sticky note file"));
        }
        self.save_to(&self.file)
    }
}

impl Serialize for StickyNote {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        self.to_mapping().serialize(serializer)
    }
}

impl<'de> Deserialize<'de> for StickyNote {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let map = Mapping::deserialize(deserializer)?;
        Ok(StickyNote::from_mapping(&map, ""))
    }
}

impl Serialize for StickyNotebook {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        self.to_mapping().serialize(serializer)
    }
}

impl<'de> Deserialize<'de> for StickyNotebook {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let map = Mapping::deserialize(deserializer)?;
        Ok(StickyNotebook::from_mapping(&map, ""))
    }
}

impl Serialize for StickyNoteSettings {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        self.to_mapping().serialize(serializer)
    }
}

impl<'de> Deserialize<'de> for StickyNoteSettings {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let map = Mapping::deserialize(deserializer)?;
        Ok(StickyNoteSettings::from_mapping(&map))
    }
}

// The names the first generation's DATA classes use.
pub type StickyNoteData = StickyNote;
pub type StickyNoteSettingData = StickyNoteSettings;
pub type StickyNotebookData = StickyNotebook;

#[cfg(test)]
mod tests {
    use super::*;

    const FIRST_GEN: &str = r#"StickyNoteDataList:
  9b7e7a2e-9a4f-4a1f-8e5e-1e2a1f0a9b7c:
    ID: 9b7e7a2e-9a4f-4a1f-8e5e-1e2a1f0a9b7c
    NotebookId: d3e4d31a-6f7e-40de-a2b4-43d81d9db05a
    Title: Shopping
    PlainText: milk and eggs
    BodyFormat: XamlPackage
    CreateTime: 2026-12-02T15:35:00.0000000+09:00
    UpdateTime: 2026-12-03T08:00:00.0000000+09:00
    IsVisible: true
    IsDeleted: false
    DeletedAt:
    IsStarred: true
    IsLocked: false
    IsTopmost: true
    KeepVisibleWhenFolded: true
    ColorKey: Blue
    Opacity: 0.8
    Left: 42.5
    Top: 64.25
    Width: 320
    Height: 240
    FontSize: 18
    IsTitleCustom: true
    IsMinimized: false
    ReminderTime:
    ReminderRepeatKind: None
    LastReminderKey: ""
    SortOrder: 3
    FutureField:
      Nested: keep me
StickyNotebookList:
  d3e4d31a-6f7e-40de-a2b4-43d81d9db05a:
    ID: d3e4d31a-6f7e-40de-a2b4-43d81d9db05a
    Name: Notes
    CreateTime: 2026-12-01T00:00:00
    UpdateTime: 2026-12-01T00:00:00
    IsDeleted: false
    FutureNotebook: 17
StickyNotebookOrder:
  - d3e4d31a-6f7e-40de-a2b4-43d81d9db05a
StickyNoteSettingData:
  DefaultColorKey: Yellow
  PaletteKind: Standard
  DefaultWidth: 260
  DefaultHeight: 220
  DefaultOpacity: 1
  DefaultFontFamily: Meiryo
  DefaultFontSize: 15
  AskBeforeDelete: true
  ShowAllOnStartup: false
  FutureSetting: keep me too
FutureTopLevel:
  - one
  - two
"#;

    #[test]
    fn a_first_generation_file_round_trips_with_unknown_fields() {
        let mut store = StickyStore::parse(FIRST_GEN).unwrap();
        let note = store.notes().first().unwrap();
        assert_eq!(note.id, "9b7e7a2e-9a4f-4a1f-8e5e-1e2a1f0a9b7c");
        assert_eq!(note.title, "Shopping");
        assert_eq!(note.plain_text, "milk and eggs");
        assert_eq!(note.document.plain_text(), "milk and eggs");
        assert_eq!(note.color_key, "Blue");
        assert_eq!(store.settings().default_color_key, "Yellow");
        assert_eq!(note.opacity, 0.8);
        assert_eq!(note.left, 42.5);
        assert_eq!(note.top, 64.25);
        assert_eq!(note.width, 320.0);
        assert_eq!(note.height, 240.0);
        assert_eq!(note.font_size, 18.0);
        assert!(note.is_topmost);
        assert!(note.keep_visible_when_folded);
        assert_eq!(note.sort_order, 3);
        assert_eq!(note.raw.get(key("FutureField")).unwrap()[key("Nested")].as_str(), Some("keep me"));

        store.set_note_color(&note.id.clone(), "Pink");
        let yaml = store.to_yaml().unwrap();
        let again = StickyStore::parse(&yaml).unwrap();
        let note = again.notes().first().unwrap();
        assert_eq!(note.color_key, "Pink");
        assert_eq!(note.title, "Shopping");
        assert_eq!(note.raw.get(key("FutureField")).unwrap()[key("Nested")].as_str(), Some("keep me"));
        let root = match serde_yaml::from_str::<Value>(&yaml).unwrap() {
            Value::Mapping(map) => map,
            _ => panic!("mapping"),
        };
        assert_eq!(root.get(key("FutureTopLevel")).unwrap().as_sequence().unwrap().len(), 2);
        let books = match root.get(key("StickyNotebookList")).unwrap() {
            Value::Mapping(map) => map,
            _ => panic!("notebooks"),
        };
        let book = books.get(key(DEFAULT_NOTEBOOK_ID)).unwrap().as_mapping().unwrap();
        assert_eq!(book.get(key("FutureNotebook")).unwrap().as_i64(), Some(17));
        let setting = match root.get(key("StickyNoteSettingData")).unwrap() {
            Value::Mapping(map) => map,
            _ => panic!("setting"),
        };
        assert_eq!(setting.get(key("FutureSetting")).unwrap().as_str(), Some("keep me too"));
    }

    #[test]
    fn a_new_note_gets_its_title_from_the_first_line_and_a_body() {
        let dir = std::env::temp_dir().join(format!("scrollpocket2-sticky-data-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let file = dir.join(CONFIG_DIR).join(FILE_NAME);
        let vault = dir.join(VAULT_DIR);
        let mut store = StickyStore::load(&file, &vault);
        let id = store.create_note("first line\r\nsecond line");
        let note = store.note(&id).unwrap();
        assert_eq!(note.title, "first line");
        assert_eq!(note.plain_text, "first line\r\nsecond line");
        assert_eq!(note.color_key, "Yellow");
        assert!(note.is_topmost);
        assert!(!note.keep_visible_when_folded);
        assert_eq!(std::fs::read_to_string(vault.join(note_folder_name(&id)).join("body.txt")).unwrap(), "first line\r\nsecond line");
        store.save().unwrap();
        let again = StickyStore::load(&file, &vault);
        assert_eq!(again.note(&id).unwrap().title, "first line");
        assert_eq!(again.note(&id).unwrap().plain_text, "first line\r\nsecond line");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn default_color_is_yellow_and_an_explicit_color_is_kept() {
        let settings = StickyNoteSettings::from_mapping(&Mapping::new());
        assert_eq!(settings.default_color_key, "Yellow");

        for old_default in ["Purple", "pUrPlE"] {
            let mut settings = StickyNoteSettings {
                default_color_key: old_default.to_string(),
                ..StickyNoteSettings::default()
            };
            settings.normalize();
            assert_eq!(settings.default_color_key, "Yellow");
        }

        let mut settings = StickyNoteSettings {
            default_color_key: "Blue".to_string(),
            ..StickyNoteSettings::default()
        };
        settings.normalize();
        assert_eq!(settings.default_color_key, "Blue");
    }

    #[test]
    fn the_title_is_the_creation_time_for_an_empty_note() {
        assert_eq!(create_title("", "2026-12-02T15:35:00"), "2026/12/02 15:35");
        assert_eq!(create_title("  \nsecond", "2026-12-02T15:35:00"), "2026/12/02 15:35");
        assert_eq!(create_title(&"x".repeat(60), "").chars().count(), 40);
    }

    #[test]
    fn a_note_serializes_as_the_first_generations_properties() {
        let map: Mapping = serde_yaml::from_str(
            "ID: note-1\nTitle: A\nFutureField: keep\n",
        )
        .unwrap();
        let note = StickyNote::from_mapping(&map, "");
        let json = serde_json::to_string(&note).unwrap();
        assert!(json.contains("\"Title\":\"A\""));
        let back: StickyNote = serde_json::from_str(&json).unwrap();
        assert_eq!(back.title, "A");
        assert_eq!(back.raw.get(key("FutureField")).unwrap().as_str(), Some("keep"));
    }

    #[test]
    fn note_folders_use_the_guid_n_format() {
        assert_eq!(
            note_folder_name("9B7E7A2E-9A4F-4A1F-8E5E-1E2A1F0A9B7C"),
            "9b7e7a2e9a4f4a1f8e5e1e2a1f0a9b7c"
        );
    }
    fn rich_sample() -> Document {
        use crate::sticky::rich::{Align, ListKind, Paragraph, Run};
        Document {
            paragraphs: vec![
                Paragraph {
                    runs: vec![
                        Run { text: "Rich title".to_string(), bold: true, ..Run::default() },
                        Run {
                            text: " and italic".to_string(),
                            italic: true,
                            ..Run::default()
                        },
                    ],
                    align: Align::Center,
                    list: ListKind::None,
                },
                Paragraph {
                    runs: vec![Run::new("bullet")],
                    align: Align::Left,
                    list: ListKind::Bullets,
                },
            ],
        }
    }

    #[test]
    fn a_rich_body_in_the_vault_loads_and_is_saved_again() {
        use crate::sticky::rich::{self, Align, ListKind, Paragraph, Run};
        let dir = std::env::temp_dir()
            .join(format!("scrollpocket2-sticky-rich-data-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let file = dir.join(CONFIG_DIR).join(FILE_NAME);
        let vault = dir.join(VAULT_DIR);
        let id = "9b7e7a2e-9a4f-4a1f-8e5e-1e2a1f0a9b7c";
        let folder = vault.join(note_folder_name(id));
        std::fs::create_dir_all(&folder).unwrap();
        std::fs::write(folder.join("body.xamlpackage"), rich::write_xaml_package(&rich_sample()))
            .unwrap();
        std::fs::create_dir_all(file.parent().unwrap()).unwrap();
        std::fs::write(
            &file,
            format!(
                "StickyNoteDataList:\n  {id}:\n    ID: {id}\n    NotebookId: {DEFAULT_NOTEBOOK_ID}\n    Title: old\n    PlainText: old words\n    BodyFormat: XamlPackage\n    CreateTime: 2026-12-02T15:35:00\n    UpdateTime: 2026-12-02T15:35:00\n"
            ),
        )
        .unwrap();

        let mut store = StickyStore::load(&file, &vault);
        let note = store.note(id).unwrap();
        assert_eq!(note.document, rich_sample().normalized());
        // Loading shows the package but leaves the YAML text until a save.
        assert_eq!(note.plain_text, "old words");

        let updated = Document {
            paragraphs: vec![
                Paragraph {
                    runs: vec![
                        Run::new("New first line"),
                        Run { text: " bold".to_string(), bold: true, ..Run::default() },
                    ],
                    align: Align::Left,
                    list: ListKind::None,
                },
                Paragraph {
                    runs: vec![Run::new("item")],
                    align: Align::Left,
                    list: ListKind::Bullets,
                },
            ],
        };
        store.set_note_document(id, updated.clone());
        let note = store.note(id).unwrap();
        assert_eq!(note.plain_text, updated.plain_text().trim());
        assert_eq!(note.title, "New first line bold");
        let package = std::fs::read(folder.join("body.xamlpackage")).unwrap();
        assert_eq!(rich::parse_xaml_package(&package).unwrap(), updated.normalized());
        assert_eq!(
            std::fs::read_to_string(folder.join("body.txt")).unwrap(),
            updated.plain_text()
        );

        store.save().unwrap();
        let again = StickyStore::load(&file, &vault);
        let note = again.note(id).unwrap();
        assert_eq!(note.document, updated.normalized());
        assert_eq!(note.plain_text, updated.plain_text().trim());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_package_fills_plain_text_that_is_empty_in_the_yaml() {
        use crate::sticky::rich;
        let dir = std::env::temp_dir()
            .join(format!("scrollpocket2-sticky-rich-empty-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let file = dir.join(CONFIG_DIR).join(FILE_NAME);
        let vault = dir.join(VAULT_DIR);
        let id = "9b7e7a2e-9a4f-4a1f-8e5e-1e2a1f0a9b7c";
        let folder = vault.join(note_folder_name(id));
        std::fs::create_dir_all(&folder).unwrap();
        let document = rich_sample();
        std::fs::write(folder.join("body.xamlpackage"), rich::write_xaml_package(&document))
            .unwrap();
        std::fs::create_dir_all(file.parent().unwrap()).unwrap();
        std::fs::write(
            &file,
            format!(
                "StickyNoteDataList:\n  {id}:\n    ID: {id}\n    NotebookId: {DEFAULT_NOTEBOOK_ID}\n    Title: old\n    PlainText:\n    BodyFormat: XamlPackage\n"
            ),
        )
        .unwrap();

        let store = StickyStore::load(&file, &vault);
        let note = store.note(id).unwrap();
        assert_eq!(note.document, document.normalized());
        assert_eq!(note.plain_text, document.plain_text());
        let _ = std::fs::remove_dir_all(&dir);
    }

    fn guard_dir(label: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "scrollpocket2-sticky-{label}-{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn an_unreadable_sticky_file_is_not_saved_over() {
        let dir = guard_dir("readfail");
        let file = dir.join(FILE_NAME);
        std::fs::create_dir(&file).unwrap();
        let store = StickyStore::load(&file, dir.join(VAULT_DIR));
        assert!(store.load_failed());
        let err = store.save().unwrap_err();
        assert!(err.to_string().contains("could not be read"), "{err}");
        assert!(store.save_to(&file).is_err());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_damaged_sticky_file_is_kept_when_the_bad_rename_fails() {
        let dir = guard_dir("badrename");
        let file = dir.join(FILE_NAME);
        let broken = b"StickyNoteDataList: [";
        std::fs::write(&file, broken).unwrap();
        let bad = file.with_extension("yaml.bad");
        std::fs::create_dir(&bad).unwrap();
        std::fs::write(bad.join("occupied"), b"keep").unwrap();
        let store = StickyStore::load(&file, dir.join(VAULT_DIR));
        assert!(store.load_failed());
        assert!(store.save().unwrap_err().to_string().contains("could not be read"));
        assert_eq!(std::fs::read(&file).unwrap(), broken);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_missing_sticky_file_can_still_be_saved() {
        let dir = guard_dir("missing");
        let file = dir.join(FILE_NAME);
        let store = StickyStore::load(&file, dir.join(VAULT_DIR));
        assert!(!store.load_failed());
        store.save().unwrap();
        assert!(file.is_file());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn sticky_reminders_fire_once_and_repeat_from_the_latest_occurrence() {
        let at = |day, hour| {
            NaiveDate::from_ymd_opt(2026, 12, day)
                .unwrap()
                .and_hms_opt(hour, 0, 0)
                .unwrap()
        };
        let mut store = StickyStore::default();
        let id = store.create_note("買い物");
        store.set_note_reminder(&id, ReminderPreset::In10Minutes, at(17, 9));
        assert!(store.take_due_reminders(at(17, 9)).is_empty());
        let due = store.take_due_reminders(at(17, 10));
        assert_eq!(due.len(), 1);
        assert_eq!(due[0].title, "買い物");
        assert!(store.take_due_reminders(at(17, 10)).is_empty());
        assert!(store.note(&id).unwrap().reminder_time.is_none());

        store.set_note_reminder(&id, ReminderPreset::Daily9, at(17, 10));
        assert_eq!(
            store.note(&id).unwrap().reminder_time.as_deref(),
            Some("2026-12-18T09:00:00")
        );
        // Three days later only the latest daily occurrence is said.
        let due = store.take_due_reminders(at(20, 10));
        assert_eq!(due.len(), 1);
        assert_eq!(due[0].at, at(20, 9));
        assert_eq!(
            store.note(&id).unwrap().reminder_time.as_deref(),
            Some("2026-12-21T09:00:00")
        );

        // A one-shot reminder more than a day late stays silent.
        store.set_note_reminder(&id, ReminderPreset::In10Minutes, at(17, 9));
        assert!(store.take_due_reminders(at(19, 9)).is_empty());
    }
}
