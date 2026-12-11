//! Snippet タブ。初代 ScrollPocket の `Config\SnippetSetting.yaml` を読み書きする。
//!
//! 知らないキーや項目内の知らないフィールドは `serde_yaml::Value` のまま
//! 持ち、保存時に書き戻す。保存は同じフォルダーの一時ファイルへの書き込み
//! と rename で行う。本文の `{TODAY:yyyy/MM/dd}` などの日付タグは、初代と
//! 同じ書式でコピーするときに展開する。`{yyyy/MM/dd}` も今日の日付になる。

pub mod panel;

use std::io;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use chrono::{DateTime, Datelike, Local, NaiveDate, NaiveDateTime, Timelike};
use serde_yaml::{Mapping, Value};

use crate::{kept, log};

pub const FILE_NAME: &str = "SnippetSetting.yaml";

fn key(name: &str) -> Value {
    Value::String(name.to_string())
}

fn field<'a>(map: &'a Mapping, name: &str) -> Option<&'a Value> {
    map.get(&key(name))
}

fn text_of(value: Option<&Value>) -> Option<&str> {
    value.and_then(Value::as_str)
}

fn map_id(value: &Value) -> Option<String> {
    value.as_str().filter(|s| !s.is_empty()).map(str::to_string)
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

/// Uuid::new_v4 と同じ形。Windows 以外でもテストできるよう標準ライブラリだけで作る。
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
pub struct Snippet {
    /// `SnippetDataList` の中の key。map なら GUID、sequence なら Null。
    key: Value,
    id: String,
    /// ID/Title/Body/UpdateTime と、知らないフィールド。
    fields: Mapping,
}

impl Snippet {
    fn from_mapping(key: Value, fields: Mapping) -> Option<Snippet> {
        let id = text_of(field(&fields, "ID"))
            .filter(|s| !s.is_empty())
            .map(str::to_string)
            .or_else(|| map_id(&key))?;
        Some(Snippet { key, id, fields })
    }

    pub fn id(&self) -> &str {
        &self.id
    }

    pub fn title(&self) -> &str {
        text_of(field(&self.fields, "Title")).unwrap_or("")
    }

    pub fn body(&self) -> &str {
        text_of(field(&self.fields, "Body")).unwrap_or("")
    }

    pub fn update_time(&self) -> Option<NaiveDateTime> {
        parse_datetime(field(&self.fields, "UpdateTime"))
    }

    fn set_title(&mut self, title: &str) {
        self.fields.insert(key("Title"), Value::String(title.to_string()));
    }

    fn set_body(&mut self, body: &str) {
        self.fields.insert(key("Body"), Value::String(body.to_string()));
    }

    fn touch(&mut self) {
        self.fields.insert(key("UpdateTime"), now_value());
    }

    fn value(&self) -> Value {
        Value::Mapping(self.fields.clone())
    }
}

#[derive(Clone, Debug)]
enum Entry {
    Item(Snippet),
    Unknown(Value, Value),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Shape {
    Map,
    Sequence,
}

#[derive(Clone, Debug)]
pub struct SnippetSetting {
    file: PathBuf,
    root: Mapping,
    entries: Vec<Entry>,
    shape: Shape,
}

impl Default for SnippetSetting {
    fn default() -> Self {
        SnippetSetting { file: PathBuf::new(), root: Mapping::new(), entries: Vec::new(), shape: Shape::Map }
    }
}

impl SnippetSetting {
    pub fn file_path() -> PathBuf {
        crate::config::data_dir().join("Config").join(FILE_NAME)
    }

    pub fn load(file: PathBuf) -> SnippetSetting {
        let bytes = match std::fs::read(&file) {
            Ok(bytes) => bytes,
            Err(e) if e.kind() == io::ErrorKind::NotFound => {
                let mut setting = SnippetSetting::default();
                setting.file = file;
                return setting;
            }
            Err(e) => {
                log::debug(&format!("reading {} failed: {e}", file.display()));
                let mut setting = SnippetSetting::default();
                setting.file = file;
                return setting;
            }
        };
        match Self::parse(&String::from_utf8_lossy(&bytes)) {
            Ok(mut setting) => {
                setting.file = file;
                setting
            }
            Err(e) => {
                log::debug(&format!("{} is damaged: {e}", file.display()));
                let bad = file.with_extension("yaml.bad");
                let _ = std::fs::rename(&file, &bad);
                let mut setting = SnippetSetting::default();
                setting.file = file;
                setting
            }
        }
    }

    pub fn parse(text: &str) -> Result<SnippetSetting, String> {
        let text = text.strip_prefix('\u{feff}').unwrap_or(text);
        let value: Value = serde_yaml::from_str(text).map_err(|e| e.to_string())?;
        let root = match value {
            Value::Mapping(map) => map,
            Value::Null => Mapping::new(),
            _ => return Err("the top level is not a mapping".to_string()),
        };
        let (shape, entries) = parse_data(field(&root, "SnippetDataList"));
        Ok(SnippetSetting { file: PathBuf::new(), root, entries, shape })
    }

    pub fn to_yaml(&self) -> Result<String, String> {
        let mut root = self.root.clone();
        let data = match self.shape {
            Shape::Map => {
                let mut map = Mapping::new();
                for entry in &self.entries {
                    match entry {
                        Entry::Item(item) => {
                            map.insert(item.key.clone(), item.value());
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
                        Entry::Item(item) => item.value(),
                        Entry::Unknown(_, value) => value.clone(),
                    })
                    .collect(),
            ),
        };
        root.insert(key("SnippetDataList"), data);
        serde_yaml::to_string(&Value::Mapping(root)).map_err(|e| e.to_string())
    }

    pub fn save_to(&self, file: &Path) -> io::Result<()> {
        if let Some(parent) = file.parent() {
            std::fs::create_dir_all(parent)?;
        }
        let text = self.to_yaml().map_err(io::Error::other)?;
        kept::write(file, text.into_bytes())
    }

    pub fn save(&self) -> io::Result<()> {
        self.save_to(&self.file)
    }

    pub fn snippets(&self) -> Vec<&Snippet> {
        self.entries
            .iter()
            .filter_map(|entry| match entry {
                Entry::Item(item) => Some(item),
                Entry::Unknown(_, _) => None,
            })
            .collect()
    }

    pub fn len(&self) -> usize {
        self.entries.iter().filter(|e| matches!(e, Entry::Item(_))).count()
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// 題名と本文に `query` を含むもの。空なら全部。
    pub fn shown(&self, query: &str) -> Vec<&Snippet> {
        let q = query.trim().to_lowercase();
        self.snippets()
            .into_iter()
            .filter(|s| q.is_empty() || s.title().to_lowercase().contains(&q) || s.body().to_lowercase().contains(&q))
            .collect()
    }

    pub fn snippet(&self, id: &str) -> Option<&Snippet> {
        self.entries.iter().find_map(|entry| match entry {
            Entry::Item(item) if item.id() == id => Some(item),
            _ => None,
        })
    }

    fn snippet_mut(&mut self, id: &str) -> Option<&mut Snippet> {
        self.entries.iter_mut().find_map(|entry| match entry {
            Entry::Item(item) if item.id() == id => Some(item),
            _ => None,
        })
    }

    pub fn add(&mut self, title: &str, body: &str) -> String {
        let id = new_id();
        let mut fields = Mapping::new();
        fields.insert(key("ID"), Value::String(id.clone()));
        fields.insert(key("Title"), Value::String(title.to_string()));
        fields.insert(key("Body"), Value::String(body.to_string()));
        fields.insert(key("UpdateTime"), now_value());
        self.entries.push(Entry::Item(Snippet { key: Value::String(id.clone()), id: id.clone(), fields }));
        id
    }

    pub fn update(&mut self, id: &str, title: &str, body: &str) -> bool {
        let Some(item) = self.snippet_mut(id) else { return false };
        let title = title.trim();
        if item.title() == title && item.body() == body {
            return false;
        }
        item.set_title(title);
        item.set_body(body);
        item.touch();
        true
    }

    pub fn delete(&mut self, id: &str) -> bool {
        let before = self.entries.len();
        self.entries.retain(|entry| !matches!(entry, Entry::Item(item) if item.id() == id));
        self.entries.len() != before
    }
}

fn parse_data(value: Option<&Value>) -> (Shape, Vec<Entry>) {
    match value {
        Some(Value::Mapping(map)) => (
            Shape::Map,
            map.iter()
                .map(|(k, v)| match v {
                    Value::Mapping(fields) => match Snippet::from_mapping(k.clone(), fields.clone()) {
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
                    Value::Mapping(fields) => match Snippet::from_mapping(Value::Null, fields.clone()) {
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

/// `{TODAY:yyyy/MM/dd}` のような初代の日付タグを `now` で展開する。
/// キーは TODAY / NOW / YESTERDAY / TOMORROW / TODAY±n（大文字小文字不問）。
/// キーが無い `{yyyy/MM/dd}` は今日の日付として展開する。
pub fn expand(text: &str, now: NaiveDateTime) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(open) = rest.find('{') {
        out.push_str(&rest[..open]);
        let after = &rest[open + 1..];
        let Some(close) = after.find('}') else {
            out.push_str(&rest[open..]);
            return out;
        };
        let inner = &after[..close];
        match expand_braced(inner, now) {
            Some(expanded) => out.push_str(&expanded),
            None => {
                out.push('{');
                out.push_str(inner);
                out.push('}');
            }
        }
        rest = &after[close + 1..];
    }
    out.push_str(rest);
    out
}

pub fn expand_now(text: &str) -> String {
    expand(text, Local::now().naive_local())
}

/// The `{KEY:format}` half of a tag. Keys are TODAY / NOW / YESTERDAY /
/// TOMORROW / TODAY±n, as in the first generation's templates.
pub(crate) fn expand_keyed(inner: &str, now: NaiveDateTime) -> Option<String> {
    let colon = inner.find(':')?;
    let (name, format) = inner.split_at(colon);
    let target = key_date(name, now)?;
    let format = &format[1..];
    if format.is_empty() {
        return None;
    }
    format_date(format, target, false)
}

fn expand_braced(inner: &str, now: NaiveDateTime) -> Option<String> {
    if let Some(expanded) = expand_keyed(inner, now) {
        return Some(expanded);
    }
    if inner.is_empty() {
        return None;
    }
    format_date(inner, now, true)
}

fn key_date(name: &str, now: NaiveDateTime) -> Option<NaiveDateTime> {
    let upper = name.to_ascii_uppercase();
    let date = now.date();
    match upper.as_str() {
        "NOW" => Some(now),
        "TODAY" => date.and_hms_opt(0, 0, 0),
        "YESTERDAY" => (date - chrono::Duration::days(1)).and_hms_opt(0, 0, 0),
        "TOMORROW" => (date + chrono::Duration::days(1)).and_hms_opt(0, 0, 0),
        _ => {
            let rest = upper.strip_prefix("TODAY")?;
            let mut chars = rest.chars();
            let sign = chars.next()?;
            let digits: String = chars.collect();
            if digits.is_empty() || !digits.bytes().all(|b| b.is_ascii_digit()) {
                return None;
            }
            let days: i64 = digits.parse().ok()?;
            let days = match sign {
                '+' => days,
                '-' => -days,
                _ => return None,
            };
            (date + chrono::Duration::days(days)).and_hms_opt(0, 0, 0)
        }
    }
}

/// `None` は書式ではなかった（そのまま残す）、`Some(Err(()))` は .NET なら
/// FormatException になる並び。
fn token_at(chars: &[char]) -> Option<Result<(char, usize), ()>> {
    let c = *chars.first()?;
    let max = match c {
        'y' => 5,
        'M' => 4,
        'd' => 4,
        'H' | 'h' | 'm' | 's' | 't' => 2,
        'f' | 'F' => 7,
        _ => return None,
    };
    let run = chars.iter().take_while(|&&x| x == c).count();
    if run > max {
        return Some(Err(()));
    }
    Some(Ok((c, run)))
}

fn render_token(kind: char, n: usize, t: NaiveDateTime) -> String {
    match kind {
        'y' => {
            let year = t.year();
            match n {
                1 => format!("{}", (year % 100).abs()),
                2 => format!("{:02}", (year % 100).abs()),
                _ => format!("{:0width$}", year, width = n),
            }
        }
        'M' => match n {
            1 => t.month().to_string(),
            2 => format!("{:02}", t.month()),
            _ => format!("{}月", t.month()),
        },
        'd' => match n {
            1 => t.day().to_string(),
            2 => format!("{:02}", t.day()),
            3 => weekday_short(t).to_string(),
            _ => weekday_long(t).to_string(),
        },
        'H' => match n {
            1 => t.hour().to_string(),
            _ => format!("{:02}", t.hour()),
        },
        'h' => {
            let hour = match t.hour() % 12 {
                0 => 12,
                h => h,
            };
            match n {
                1 => hour.to_string(),
                _ => format!("{hour:02}"),
            }
        }
        'm' => match n {
            1 => t.minute().to_string(),
            _ => format!("{:02}", t.minute()),
        },
        's' => match n {
            1 => t.second().to_string(),
            _ => format!("{:02}", t.second()),
        },
        't' => {
            if n == 1 {
                "午".to_string()
            } else if t.hour() < 12 {
                "午前".to_string()
            } else {
                "午後".to_string()
            }
        }
        'f' | 'F' => {
            let digits = format!("{:09}", t.nanosecond());
            let part = &digits[..n.min(9)];
            if kind == 'F' { part.trim_end_matches('0').to_string() } else { part.to_string() }
        }
        _ => unreachable!("token_at only returns known kinds"),
    }
}

fn weekday_short(t: NaiveDateTime) -> &'static str {
    const NAMES: [&str; 7] = ["日", "月", "火", "水", "木", "金", "土"];
    NAMES[t.weekday().num_days_from_sunday() as usize]
}

fn weekday_long(t: NaiveDateTime) -> &'static str {
    const NAMES: [&str; 7] = ["日曜日", "月曜日", "火曜日", "水曜日", "木曜日", "金曜日", "土曜日"];
    NAMES[t.weekday().num_days_from_sunday() as usize]
}

/// .NET のカスタム日時書式のうち、日付タグで使うものを描く。
/// `bare` のときは `{yyyy/MM/dd}` のようにキーの無い形として扱い、
/// 書式に使えない ASCII の英字があれば展開しない。
fn format_date(format: &str, t: NaiveDateTime, bare: bool) -> Option<String> {
    let chars: Vec<char> = format.chars().collect();
    let mut out = String::new();
    let mut i = 0;
    let mut tokens = 0usize;
    while i < chars.len() {
        let c = chars[i];
        match c {
            '\\' => {
                if i + 1 < chars.len() {
                    out.push(chars[i + 1]);
                    i += 2;
                } else {
                    out.push('\\');
                    i += 1;
                }
            }
            '\'' | '"' => {
                let quote = c;
                i += 1;
                let mut closed = false;
                while i < chars.len() {
                    if chars[i] == '\\' && i + 1 < chars.len() {
                        out.push(chars[i + 1]);
                        i += 2;
                    } else if chars[i] == quote {
                        i += 1;
                        closed = true;
                        break;
                    } else {
                        out.push(chars[i]);
                        i += 1;
                    }
                }
                if !closed {
                    return None;
                }
            }
            '%' => {
                let rest = chars.get(i + 1..)?;
                match token_at(rest) {
                    Some(Ok((kind, n))) => {
                        out.push_str(&render_token(kind, n, t));
                        tokens += 1;
                        i += 1 + n;
                    }
                    _ => return None,
                }
            }
            _ => match token_at(&chars[i..]) {
                Some(Ok((kind, n))) => {
                    out.push_str(&render_token(kind, n, t));
                    tokens += 1;
                    i += n;
                }
                Some(Err(())) => return None,
                None => {
                    if bare && c.is_ascii_alphabetic() {
                        return None;
                    }
                    out.push(c);
                    i += 1;
                }
            },
        }
    }
    (tokens > 0).then_some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(y: i32, m: u32, d: u32, h: u32, min: u32, s: u32) -> NaiveDateTime {
        NaiveDate::from_ymd_opt(y, m, d).unwrap().and_hms_opt(h, min, s).unwrap()
    }

    #[test]
    fn expands_the_first_generations_date_tags() {
        let now = at(2026, 12, 3, 14, 5, 9);
        assert_eq!(expand("{TODAY:yyyy/MM/dd}", now), "2026/12/03");
        assert_eq!(expand("{today:yyyy/MM/dd(ddd) HH:mm}", now), "2026/12/03(木) 00:00");
        assert_eq!(expand("{NOW:yyyy/MM/dd HH:mm:ss}", now), "2026/12/03 14:05:09");
        assert_eq!(expand("{YESTERDAY:yyyy/MM/dd}", now), "2026/12/02");
        assert_eq!(expand("{TOMORROW:MM/dd}", now), "12/04");
        assert_eq!(expand("{TODAY+2:yyyy/MM/dd}", now), "2026/12/05");
        assert_eq!(expand("{TODAY-2:yyyy/MM/dd}", now), "2026/12/01");
        assert_eq!(expand("on {yyyy/MM/dd} at {HH:mm}", now), "on 2026/12/03 at 14:05");
        assert_eq!(expand("{yyyy年M月d日 dddd tt h:mm}", now), "2026年12月3日 木曜日 午後 2:05");
    }

    #[test]
    fn leaves_unknown_or_broken_tags_as_they_are() {
        let now = at(2026, 12, 3, 14, 5, 9);
        assert_eq!(expand("{UNKNOWN:yyyy}", now), "{UNKNOWN:yyyy}");
        assert_eq!(expand("{TODAY:}", now), "{TODAY:}");
        assert_eq!(expand("{NOW:MMMMM}", now), "{NOW:MMMMM}");
        assert_eq!(expand("{hello}", now), "{hello}");
        assert_eq!(expand("no tags", now), "no tags");
        assert_eq!(expand("{TODAY:yyyy/MM/dd", now), "{TODAY:yyyy/MM/dd");
    }

    #[test]
    fn text_around_tags_is_untouched() {
        let now = at(2026, 1, 2, 3, 4, 5);
        assert_eq!(expand("a {TODAY:yy/M/d} b {NOW:H:m:s} c", now), "a 26/1/2 b 3:4:5 c");
        assert_eq!(expand("{NOW:fff}", now), "000");
        assert_eq!(expand("{NOW:fff}x", now), "000x");
    }

    const SAMPLE: &str = r#"UnknownRoot: keep me
SnippetDataList:
  7d000000-0000-4000-8000-000000000001:
    ID: 7d000000-0000-4000-8000-000000000001
    Title: Old title
    Body: |-
      first line
      second line
    UpdateTime: 2026-05-24T00:00:00
    ExtraField: keep this too
  7d000000-0000-4000-8000-000000000002:
    ID: 7d000000-0000-4000-8000-000000000002
    Title: Other
    Body: body
    UpdateTime: 2026-05-25T12:34:56
AnotherRoot:
  nested: 1
"#;

    #[test]
    fn round_trip_keeps_unknown_keys_and_fields() {
        let mut setting = SnippetSetting::parse(SAMPLE).unwrap();
        assert_eq!(setting.len(), 2);
        let id = "7d000000-0000-4000-8000-000000000001";
        assert_eq!(setting.snippet(id).unwrap().body(), "first line\nsecond line");
        assert!(setting.update(id, "New title", "new body"));
        let text = setting.to_yaml().unwrap();
        let again = SnippetSetting::parse(&text).unwrap();
        let snippet = again.snippet(id).unwrap();
        assert_eq!(snippet.title(), "New title");
        assert_eq!(snippet.body(), "new body");
        assert!(snippet.update_time().is_some());
        assert_eq!(text_of(field(&again.root, "UnknownRoot")), Some("keep me"));
        assert_eq!(text_of(field(&snippet.fields, "ExtraField")), Some("keep this too"));
        assert_eq!(text_of(field(&again.root, "AnotherRoot").and_then(Value::as_mapping).and_then(|m| field(m, "nested"))), None);
        assert!(field(&again.root, "AnotherRoot").is_some());
        assert_eq!(again.len(), 2);
    }

    #[test]
    fn a_sequence_stays_a_sequence_and_keeps_extra_fields() {
        let text = r#"SnippetDataList:
  - ID: a
    Title: A
    Body: one
    UpdateTime: 2026-01-01T00:00:00
    Extra: kept
  - ID: b
    Title: B
    Body: two
    UpdateTime: 2026-01-02T00:00:00
"#;
        let mut setting = SnippetSetting::parse(text).unwrap();
        assert!(setting.update("b", "B2", "two\nlines"));
        let again = SnippetSetting::parse(&setting.to_yaml().unwrap()).unwrap();
        assert_eq!(again.snippet("b").unwrap().title(), "B2");
        assert_eq!(again.snippet("b").unwrap().body(), "two\nlines");
        let raw = again.to_yaml().unwrap();
        assert!(raw.contains("Extra: kept"));
        assert!(raw.contains("- ID: a"));
    }

    #[test]
    fn saving_writes_the_whole_file_and_no_temporary_one() {
        let file = std::env::temp_dir().join(format!("scrollpocket2-snippets-{}.yaml", std::process::id()));
        let mut setting = SnippetSetting::parse(SAMPLE).unwrap();
        setting.update("7d000000-0000-4000-8000-000000000002", "Changed", "body");
        setting.save_to(&file).unwrap();
        let mut tmp = file.as_os_str().to_owned();
        tmp.push(".tmp");
        assert!(!std::path::Path::new(&tmp).exists());
        let again = SnippetSetting::load(file.clone());
        assert_eq!(again.snippet("7d000000-0000-4000-8000-000000000002").unwrap().title(), "Changed");
        assert_eq!(text_of(field(&again.root, "UnknownRoot")), Some("keep me"));
        let _ = std::fs::remove_file(&file);
    }

    #[test]
    fn search_matches_title_and_body_and_ignores_case() {
        let setting = SnippetSetting::parse(SAMPLE).unwrap();
        assert_eq!(setting.shown("").len(), 2);
        assert_eq!(setting.shown("old").len(), 1);
        assert_eq!(setting.shown("SECOND").len(), 1);
        assert_eq!(setting.shown("nothing").len(), 0);
    }

    #[test]
    fn adding_gives_an_id_and_all_first_generation_fields() {
        let mut setting = SnippetSetting::default();
        let id = setting.add("Title", "Body");
        let snippet = setting.snippet(&id).unwrap();
        assert_eq!(snippet.title(), "Title");
        assert_eq!(snippet.body(), "Body");
        assert!(snippet.update_time().is_some());
        assert!(setting.delete(&id));
        assert!(setting.is_empty());
    }
}