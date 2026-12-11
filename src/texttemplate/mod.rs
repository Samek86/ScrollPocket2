//! Text templates: the first generation's `Config\TextTemplateSetting.yaml`.
//!
//! The file is read and written in YamlDotNet's shape, so templates made by
//! the first ScrollPocket keep working. Unknown root keys, template fields
//! and field properties are kept as `serde_yaml::Value` and written back.
//! `{TODAY:yyyy/MM/dd}` and the other date tags expand when a template is
//! copied or inserted.

pub mod panel;

use std::io;
use std::path::{Path, PathBuf};

use chrono::{DateTime, Local, NaiveDate, NaiveDateTime};
use serde_yaml::{Mapping, Value};

use crate::{kept, log};

pub const FILE_NAME: &str = "TextTemplateSetting.yaml";
pub const FIELD_TO: &str = "To";
pub const FIELD_CC: &str = "Cc";
pub const FIELD_BCC: &str = "Bcc";
pub const FIELD_SUBJECT: &str = "Subject";
pub const FIELD_BODY: &str = "Body";

fn key(name: &str) -> Value {
    Value::String(name.to_string())
}

fn field<'a>(map: &'a Mapping, name: &str) -> Option<&'a Value> {
    map.get(key(name))
}

fn text_of(value: Option<&Value>) -> Option<&str> {
    value.and_then(Value::as_str)
}

fn bool_of(value: Option<&Value>) -> Option<bool> {
    value.and_then(Value::as_bool)
}

fn i64_of(value: Option<&Value>) -> Option<i64> {
    let value = value?;
    value
        .as_i64()
        .or_else(|| value.as_u64().map(|v| v as i64))
        .or_else(|| value.as_f64().map(|v| v as i64))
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

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TemplateKind {
    General,
    Mail,
}

impl TemplateKind {
    pub fn as_str(self) -> &'static str {
        match self {
            TemplateKind::General => "General",
            TemplateKind::Mail => "Mail",
        }
    }

    pub fn normalize(value: &str) -> TemplateKind {
        if value.eq_ignore_ascii_case("mail") {
            TemplateKind::Mail
        } else {
            TemplateKind::General
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            TemplateKind::General => crate::i18n::text(crate::i18n::key::TEXT_TEMPLATE_KIND_GENERAL),
            TemplateKind::Mail => crate::i18n::text(crate::i18n::key::TEXT_TEMPLATE_KIND_MAIL),
        }
    }
}

/// One entry of a template's `Fields` list.
#[derive(Clone, Debug)]
pub struct TemplateField {
    fields: Mapping,
}

impl TemplateField {
    fn new(fields: Mapping) -> TemplateField {
        TemplateField { fields }
    }

    pub fn key(&self) -> &str {
        text_of(field(&self.fields, "Key")).unwrap_or("")
    }

    pub fn label(&self) -> &str {
        text_of(field(&self.fields, "Label")).unwrap_or("")
    }

    pub fn value(&self) -> &str {
        text_of(field(&self.fields, "Value")).unwrap_or("")
    }

    pub fn is_multiline(&self) -> bool {
        bool_of(field(&self.fields, "IsMultiLine")).unwrap_or(false)
    }

    pub fn is_list(&self) -> bool {
        bool_of(field(&self.fields, "IsList")).unwrap_or(false)
    }

    pub fn sort_order(&self) -> i64 {
        i64_of(field(&self.fields, "SortOrder")).unwrap_or(0)
    }

    pub fn set_value(&mut self, value: &str) {
        self.fields.insert(key("Value"), Value::String(value.to_string()));
    }

    fn set_label(&mut self, label: &str) {
        self.fields.insert(key("Label"), Value::String(label.to_string()));
    }

    fn set_flag(&mut self, name: &str, value: bool) {
        self.fields.insert(key(name), Value::Bool(value));
    }

    fn set_sort_order(&mut self, value: i64) {
        self.fields.insert(key("SortOrder"), Value::Number(value.into()));
    }

    fn normalize(&mut self) {
        for name in ["Key", "Label", "Value"] {
            if !self.fields.contains_key(key(name)) {
                self.fields.insert(key(name), Value::String(String::new()));
            }
        }
    }

    fn value_yaml(&self) -> Value {
        Value::Mapping(self.fields.clone())
    }

    pub fn raw(&self) -> &Mapping {
        &self.fields
    }
}

struct FieldDefault {
    key: &'static str,
    label: &'static str,
    multiline: bool,
    list: bool,
    order: i64,
}

fn default_fields(kind: TemplateKind) -> Vec<FieldDefault> {
    match kind {
        TemplateKind::Mail => vec![
            FieldDefault { key: FIELD_TO, label: "To", multiline: false, list: true, order: 1 },
            FieldDefault { key: FIELD_CC, label: "CC", multiline: false, list: true, order: 2 },
            FieldDefault { key: FIELD_BCC, label: "BCC", multiline: false, list: true, order: 3 },
            FieldDefault { key: FIELD_SUBJECT, label: "件名", multiline: false, list: false, order: 4 },
            FieldDefault { key: FIELD_BODY, label: "本文", multiline: true, list: false, order: 5 },
        ],
        TemplateKind::General => vec![FieldDefault {
            key: FIELD_BODY,
            label: "本文",
            multiline: true,
            list: false,
            order: 1,
        }],
    }
}

/// One `TextTemplateDataList` entry.
#[derive(Clone, Debug)]
pub struct TextTemplate {
    key: Value,
    fields: Mapping,
}

impl TextTemplate {
    fn from_mapping(key: Value, fields: Mapping) -> Option<TextTemplate> {
        let id = text_of(field(&fields, "ID"))
            .filter(|s| !s.is_empty())
            .map(str::to_string)
            .or_else(|| text_of(Some(&key)).filter(|s| !s.is_empty()).map(str::to_string))?;
        Some(TextTemplate { key, fields }).filter(|_| !id.is_empty())
    }

    pub fn id(&self) -> &str {
        text_of(field(&self.fields, "ID"))
            .filter(|s| !s.is_empty())
            .or_else(|| text_of(Some(&self.key)))
            .unwrap_or("")
    }

    pub fn name(&self) -> &str {
        text_of(field(&self.fields, "TemplateName")).unwrap_or("")
    }

    pub fn kind(&self) -> TemplateKind {
        TemplateKind::normalize(text_of(field(&self.fields, "TemplateKind")).unwrap_or(""))
    }

    pub fn tags(&self) -> Vec<String> {
        match field(&self.fields, "Tags") {
            Some(Value::Sequence(items)) => items
                .iter()
                .filter_map(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .fold(Vec::new(), |mut tags, tag| {
                    if !tags.iter().any(|t: &String| t.eq_ignore_ascii_case(tag)) {
                        tags.push(tag.to_string());
                    }
                    tags
                }),
            _ => Vec::new(),
        }
    }

    pub fn create_time(&self) -> Option<NaiveDateTime> {
        parse_datetime(field(&self.fields, "CreateTime"))
    }

    pub fn update_time(&self) -> Option<NaiveDateTime> {
        parse_datetime(field(&self.fields, "UpdateTime"))
    }

    pub fn sort_order(&self) -> i64 {
        i64_of(field(&self.fields, "SortOrder")).unwrap_or(0)
    }

    pub fn set_name(&mut self, name: &str) {
        self.fields.insert(key("TemplateName"), Value::String(name.to_string()));
    }

    pub fn set_kind(&mut self, kind: TemplateKind) {
        self.fields.insert(key("TemplateKind"), Value::String(kind.as_str().to_string()));
        self.ensure_fields();
    }

    pub fn set_tags(&mut self, tags: &[String]) {
        self.fields.insert(
            key("Tags"),
            Value::Sequence(tags.iter().map(|tag| Value::String(tag.clone())).collect()),
        );
    }

    pub fn set_sort_order(&mut self, order: i64) {
        self.fields.insert(key("SortOrder"), Value::Number(order.into()));
    }

    pub fn touch(&mut self) {
        self.fields.insert(key("UpdateTime"), now_value());
    }

    pub fn fields(&self) -> Vec<TemplateField> {
        match field(&self.fields, "Fields") {
            Some(Value::Sequence(items)) => items
                .iter()
                .filter_map(Value::as_mapping)
                .map(|fields| TemplateField::new(fields.clone()))
                .collect(),
            _ => Vec::new(),
        }
    }

    pub fn field_value(&self, field_key: &str) -> String {
        self.fields()
            .into_iter()
            .find(|field| field.key().eq_ignore_ascii_case(field_key))
            .map(|field| field.value().to_string())
            .unwrap_or_default()
    }

    pub fn set_field_value(&mut self, field_key: &str, value: &str) {
        self.ensure_fields();
        let mut list = self.fields();
        if let Some(field) = list.iter_mut().find(|field| field.key().eq_ignore_ascii_case(field_key)) {
            field.set_value(value);
        } else {
            let mut fields = Mapping::new();
            fields.insert(key("Key"), Value::String(field_key.to_string()));
            fields.insert(key("Label"), Value::String(field_key.to_string()));
            fields.insert(key("Value"), Value::String(value.to_string()));
            fields.insert(key("IsMultiLine"), Value::Bool(false));
            fields.insert(key("IsList"), Value::Bool(false));
            fields.insert(key("SortOrder"), Value::Number((list.len() as i64 + 1).into()));
            list.push(TemplateField::new(fields));
        }
        self.write_fields(&list);
    }

    fn write_fields(&mut self, list: &[TemplateField]) {
        self.fields.insert(
            key("Fields"),
            Value::Sequence(list.iter().map(TemplateField::value_yaml).collect()),
        );
    }

    /// Adds the kind's usual fields and fills their labels/flags, without
    /// removing or rewriting anything unknown.
    pub fn ensure_fields(&mut self) {
        let mut list = self.fields();
        for default in default_fields(self.kind()) {
            if let Some(field) = list.iter_mut().find(|field| field.key().eq_ignore_ascii_case(default.key)) {
                if field.label().trim().is_empty() {
                    field.set_label(default.label);
                }
                field.set_flag("IsMultiLine", default.multiline);
                field.set_flag("IsList", default.list);
                if field.sort_order() <= 0 {
                    field.set_sort_order(default.order);
                }
            } else {
                let mut fields = Mapping::new();
                fields.insert(key("Key"), Value::String(default.key.to_string()));
                fields.insert(key("Label"), Value::String(default.label.to_string()));
                fields.insert(key("Value"), Value::String(String::new()));
                fields.insert(key("IsMultiLine"), Value::Bool(default.multiline));
                fields.insert(key("IsList"), Value::Bool(default.list));
                fields.insert(key("SortOrder"), Value::Number(default.order.into()));
                list.push(TemplateField::new(fields));
            }
        }
        for field in &mut list {
            field.normalize();
        }
        self.write_fields(&list);
    }

    pub fn normalize(&mut self) {
        if self.id().is_empty() {
            let id = crate::sticky::data::new_id();
            self.fields.insert(key("ID"), Value::String(id));
        }
        if !self.fields.contains_key(key("TemplateName")) {
            self.fields.insert(key("TemplateName"), Value::String(String::new()));
        }
        let kind = self.kind();
        self.fields.insert(key("TemplateKind"), Value::String(kind.as_str().to_string()));
        if !self.fields.contains_key(key("Tags")) {
            self.fields.insert(key("Tags"), Value::Sequence(Vec::new()));
        }
        if !self.fields.contains_key(key("CreateTime")) {
            self.fields.insert(key("CreateTime"), now_value());
        }
        if !self.fields.contains_key(key("UpdateTime")) {
            self.fields.insert(key("UpdateTime"), self.fields.get(key("CreateTime")).cloned().unwrap_or_else(now_value));
        }
        self.ensure_fields();
    }

    pub fn value(&self) -> Value {
        Value::Mapping(self.fields.clone())
    }

    pub fn raw(&self) -> &Mapping {
        &self.fields
    }
}

#[derive(Clone, Debug)]
enum Entry {
    Item(TextTemplate),
    Unknown(Value, Value),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Shape {
    Map,
    Sequence,
}

/// The whole `TextTemplateSetting.yaml`.
#[derive(Clone, Debug)]
pub struct TextTemplateStore {
    file: PathBuf,
    root: Mapping,
    entries: Vec<Entry>,
    shape: Shape,
}

impl Default for TextTemplateStore {
    fn default() -> Self {
        TextTemplateStore {
            file: PathBuf::new(),
            root: Mapping::new(),
            entries: Vec::new(),
            shape: Shape::Map,
        }
    }
}

impl TextTemplateStore {
    pub fn file_path() -> PathBuf {
        crate::config::data_dir().join("Config").join(FILE_NAME)
    }

    /// The sample template the first generation starts with.
    pub fn with_sample() -> TextTemplateStore {
        let mut store = TextTemplateStore::default();
        let id = "7fd68a9d-1f01-4a65-a6af-fc62a7f1c8f1";
        let mut template = TextTemplate {
            key: Value::String(id.to_string()),
            fields: Mapping::new(),
        };
        template.fields.insert(key("ID"), Value::String(id.to_string()));
        template.set_name("電話伝言 折り返し依頼");
        template.set_kind(TemplateKind::General);
        template.set_tags(&["電話".to_string(), "伝言".to_string(), "折り返し".to_string()]);
        template.set_field_value(
            FIELD_BODY,
            "電話伝言\r\n日時: {NOW:yyyy/MM/dd(ddd) HH:mm}\r\n○○さんからお電話がありました。折り返しのお電話をお願いします。",
        );
        template.fields.insert(key("CreateTime"), Value::String("2026-06-06T00:00:00".into()));
        template.fields.insert(key("UpdateTime"), Value::String("2026-06-06T00:00:00".into()));
        template.set_sort_order(1);
        template.ensure_fields();
        store.entries.push(Entry::Item(template));
        store
    }

    pub fn load(file: PathBuf) -> TextTemplateStore {
        let bytes = match std::fs::read(&file) {
            Ok(bytes) => bytes,
            Err(e) if e.kind() == io::ErrorKind::NotFound => {
                let mut store = TextTemplateStore::with_sample();
                store.file = file;
                return store;
            }
            Err(e) => {
                log::debug(&format!("reading {} failed: {e}", file.display()));
                let mut store = TextTemplateStore::with_sample();
                store.file = file;
                return store;
            }
        };
        match Self::parse(&String::from_utf8_lossy(&bytes)) {
            Ok(mut store) => {
                store.file = file;
                store
            }
            Err(e) => {
                log::debug(&format!("{} is damaged: {e}", file.display()));
                let bad = file.with_extension("yaml.bad");
                let _ = std::fs::rename(&file, &bad);
                let mut store = TextTemplateStore::with_sample();
                store.file = file;
                store
            }
        }
    }

    pub fn parse(text: &str) -> Result<TextTemplateStore, String> {
        let text = text.strip_prefix('\u{feff}').unwrap_or(text);
        let value: Value = serde_yaml::from_str(text).map_err(|e| e.to_string())?;
        let root = match value {
            Value::Mapping(map) => map,
            Value::Null => Mapping::new(),
            _ => return Err("the top level is not a mapping".to_string()),
        };
        let data = field(&root, "TextTemplateDataList");
        if data.is_none() || matches!(data, Some(Value::Null)) {
            let mut store = TextTemplateStore::with_sample();
            store.root = root;
            return Ok(store);
        }
        let (shape, entries) = parse_templates(data);
        Ok(TextTemplateStore { file: PathBuf::new(), root, entries, shape })
    }

    pub fn to_yaml(&self) -> Result<String, String> {
        let mut root = self.root.clone();
        let data = match self.shape {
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
        root.insert(key("TextTemplateDataList"), data);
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

    pub fn templates(&self) -> Vec<&TextTemplate> {
        let mut items: Vec<&TextTemplate> = self
            .entries
            .iter()
            .filter_map(|entry| match entry {
                Entry::Item(item) => Some(item),
                Entry::Unknown(_, _) => None,
            })
            .collect();
        items.sort_by(|a, b| {
            let order = |t: &TextTemplate| if t.sort_order() <= 0 { i64::MAX } else { t.sort_order() };
            order(a).cmp(&order(b)).then_with(|| b.update_time().cmp(&a.update_time()))
        });
        items
    }

    pub fn len(&self) -> usize {
        self.entries.iter().filter(|e| matches!(e, Entry::Item(_))).count()
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    pub fn template(&self, id: &str) -> Option<&TextTemplate> {
        self.entries.iter().find_map(|entry| match entry {
            Entry::Item(item) if item.id() == id => Some(item),
            _ => None,
        })
    }

    pub fn template_mut(&mut self, id: &str) -> Option<&mut TextTemplate> {
        self.entries.iter_mut().find_map(|entry| match entry {
            Entry::Item(item) if item.id() == id => Some(item),
            _ => None,
        })
    }

    pub fn add(&mut self, kind: TemplateKind, name: &str) -> String {
        let id = crate::sticky::data::new_id();
        let mut template = TextTemplate {
            key: Value::String(id.clone()),
            fields: Mapping::new(),
        };
        template.fields.insert(key("ID"), Value::String(id.clone()));
        template.set_name(name);
        template.set_kind(kind);
        template.fields.insert(key("CreateTime"), now_value());
        template.fields.insert(key("UpdateTime"), now_value());
        template.set_sort_order(self.len() as i64 + 1);
        template.ensure_fields();
        self.entries.push(Entry::Item(template));
        id
    }

    pub fn remove(&mut self, id: &str) -> bool {
        let before = self.entries.len();
        self.entries.retain(|entry| !matches!(entry, Entry::Item(item) if item.id() == id));
        self.entries.len() != before
    }

    /// Name, tags, kind and field values contain `query` (case-insensitive).
    pub fn shown(&self, query: &str, kind: Option<TemplateKind>) -> Vec<&TextTemplate> {
        let query = query.trim().to_lowercase();
        self.templates()
            .into_iter()
            .filter(|template| kind.is_none_or(|kind| template.kind() == kind))
            .filter(|template| {
                if query.is_empty() {
                    return true;
                }
                let mut haystack = format!(
                    "{}\n{}\n{}\n{}",
                    template.name(),
                    template.kind().label(),
                    template.tags().join("\n"),
                    template
                        .fields()
                        .iter()
                        .map(|field| field.value())
                        .collect::<Vec<_>>()
                        .join("\n")
                );
                haystack.make_ascii_lowercase();
                // Japanese has no case; this only folds the ASCII parts.
                haystack.contains(&query)
            })
            .collect()
    }
}

fn parse_templates(value: Option<&Value>) -> (Shape, Vec<Entry>) {
    match value {
        Some(Value::Mapping(map)) => (
            Shape::Map,
            map.iter()
                .map(|(k, v)| match v {
                    Value::Mapping(fields) => match TextTemplate::from_mapping(k.clone(), fields.clone()) {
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
                    Value::Mapping(fields) => match TextTemplate::from_mapping(Value::Null, fields.clone()) {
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

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Expansion {
    pub text: String,
    pub unresolved: usize,
}

/// Expands the first generation's `{KEY:format}` date tags. `now` is a
/// parameter so the same template can be tested at any time.
pub fn expand(text: &str, now: NaiveDateTime) -> Expansion {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(open) = rest.find('{') {
        out.push_str(&rest[..open]);
        let after = &rest[open + 1..];
        let Some(close) = after.find('}') else {
            out.push_str(&rest[open..]);
            let unresolved = count_unresolved(&out);
            return Expansion { text: out, unresolved };
        };
        let inner = &after[..close];
        match crate::snippet::expand_keyed(inner, now) {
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
    Expansion { unresolved: count_unresolved(&out), text: out }
}

/// `{NAME:...}` left after expansion: a name of letters/digits/`_+`- then a
/// colon, with no braces inside.
fn count_unresolved(text: &str) -> usize {
    let bytes = text.as_bytes();
    let mut count = 0;
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] != b'{' {
            i += 1;
            continue;
        }
        let Some(close) = text[i + 1..].find('}') else {
            break;
        };
        let inner = &text[i + 1..i + 1 + close];
        if let Some(colon) = inner.find(':') {
            let name = &inner[..colon];
            if !name.is_empty()
                && name
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'+' | b'-'))
                && !inner[colon + 1..].contains('{')
            {
                count += 1;
            }
        }
        i += close + 2;
    }
    count
}

pub fn expand_now(text: &str) -> Expansion {
    expand(text, Local::now().naive_local())
}

/// The addresses in a list field, the way the first generation copies them.
pub fn format_list(value: &str) -> String {
    value
        .split(['\r', '\n', ';'])
        .map(str::trim)
        .filter(|item| !item.is_empty())
        .collect::<Vec<_>>()
        .join("; ")
}

/// The tags text: commas, semicolons, Japanese commas and newlines.
pub fn parse_tags(value: &str) -> Vec<String> {
    value
        .split([',', ';', '、', '\r', '\n'])
        .map(str::trim)
        .filter(|tag| !tag.is_empty())
        .fold(Vec::new(), |mut tags, tag| {
            if !tags.iter().any(|t: &String| t.eq_ignore_ascii_case(tag)) {
                tags.push(tag.to_string());
            }
            tags
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(y: i32, m: u32, d: u32, h: u32, min: u32, s: u32) -> NaiveDateTime {
        NaiveDate::from_ymd_opt(y, m, d).unwrap().and_hms_opt(h, min, s).unwrap()
    }

    #[test]
    fn expands_the_first_generations_template_tags() {
        let now = at(2026, 12, 3, 14, 5, 9);
        assert_eq!(expand("{TODAY:yyyy/MM/dd}", now).text, "2026/12/03");
        assert_eq!(expand("{today:yyyy/MM/dd(ddd) HH:mm}", now).text, "2026/12/03(木) 00:00");
        assert_eq!(expand("{NOW:yyyy/MM/dd HH:mm:ss}", now).text, "2026/12/03 14:05:09");
        assert_eq!(expand("{YESTERDAY:yyyy/MM/dd}", now).text, "2026/12/02");
        assert_eq!(expand("{TOMORROW:MM/dd}", now).text, "12/04");
        assert_eq!(expand("{TODAY+2:yyyy/MM/dd}", now).text, "2026/12/05");
        assert_eq!(expand("{TODAY-2:yyyy/MM/dd}", now).text, "2026/12/01");
        assert_eq!(expand("on {TODAY:yyyy-MM-dd} at {NOW:HH:mm}", now).text, "on 2026-12-03 at 14:05");
    }

    #[test]
    fn unknown_tags_stay_and_are_counted() {
        let now = at(2026, 12, 3, 14, 5, 9);
        let result = expand("{UNKNOWN:yyyy} {TODAY:} {hello} {NOW:yyyy}", now);
        assert_eq!(result.text, "{UNKNOWN:yyyy} {TODAY:} {hello} 2026");
        assert_eq!(result.unresolved, 2);
        assert_eq!(expand("no tags", now).unresolved, 0);
        assert_eq!(expand("{TODAY:yyyy/MM/dd", now).text, "{TODAY:yyyy/MM/dd");
    }

    #[test]
    fn tags_split_like_the_first_generation() {
        assert_eq!(parse_tags("a, b; a、\nc"), ["a", "b", "c"]);
        assert_eq!(format_list("a@example.com\nb@example.com; c@example.com"), "a@example.com; b@example.com; c@example.com");
        assert_eq!(format_list("  "), "");
    }

    const SAMPLE: &str = r#"UnknownRoot: keep me
TextTemplateDataList:
  7d000000-0000-4000-8000-000000000001:
    ID: 7d000000-0000-4000-8000-000000000001
    TemplateName: Old template
    TemplateKind: Mail
    Tags:
    - one
    - two
    Fields:
    - Key: To
      Label: To
      Value: old@example.com
      IsMultiLine: false
      IsList: true
      SortOrder: 1
      ExtraField: keep this too
    - Key: Body
      Label: 本文
      Value: old body
      IsMultiLine: true
      IsList: false
      SortOrder: 5
    CreateTime: 2026-05-24T00:00:00
    UpdateTime: 2026-05-25T12:34:56
    SortOrder: 1
    ExtraTemplate: keep this too
AnotherRoot:
  nested: 1
"#;

    #[test]
    fn round_trip_keeps_unknown_keys_templates_and_fields() {
        let mut store = TextTemplateStore::parse(SAMPLE).unwrap();
        assert_eq!(store.len(), 1);
        let id = "7d000000-0000-4000-8000-000000000001";
        assert_eq!(store.template(id).unwrap().name(), "Old template");
        assert_eq!(store.template(id).unwrap().kind(), TemplateKind::Mail);
        assert_eq!(store.template(id).unwrap().tags(), ["one", "two"]);
        assert_eq!(store.template(id).unwrap().field_value(FIELD_TO), "old@example.com");
        store.template_mut(id).unwrap().set_field_value(FIELD_TO, "new@example.com");
        store.template_mut(id).unwrap().set_name("New name");
        let text = store.to_yaml().unwrap();
        let again = TextTemplateStore::parse(&text).unwrap();
        let template = again.template(id).unwrap();
        assert_eq!(template.name(), "New name");
        assert_eq!(template.field_value(FIELD_TO), "new@example.com");
        assert_eq!(text_of(field(template.raw(), "ExtraTemplate")), Some("keep this too"));
        let to = template.fields().into_iter().find(|field| field.key() == FIELD_TO).unwrap();
        assert_eq!(text_of(field(to.raw(), "ExtraField")), Some("keep this too"));
        assert_eq!(text_of(field(&again.root, "UnknownRoot")), Some("keep me"));
        assert!(field(&again.root, "AnotherRoot").is_some());
    }

    #[test]
    fn ensure_fields_adds_the_kinds_fields_without_dropping_unknown_ones() {
        let mut store = TextTemplateStore::parse(SAMPLE).unwrap();
        let id = "7d000000-0000-4000-8000-000000000001";
        store.template_mut(id).unwrap().set_kind(TemplateKind::General);
        let template = store.template(id).unwrap();
        assert!(template.field_value(FIELD_BODY).contains("old body"));
        let fields = template.fields();
        assert!(fields.iter().any(|field| field.key() == FIELD_BODY));
        assert!(fields.iter().any(|field| field.key() == FIELD_TO));
    }

    #[test]
    fn a_missing_file_starts_with_the_first_generations_sample() {
        let file = std::env::temp_dir().join(format!("scrollpocket2-templates-{}.yaml", std::process::id()));
        let _ = std::fs::remove_file(&file);
        let store = TextTemplateStore::load(file.clone());
        assert_eq!(store.len(), 1);
        let template = store.templates()[0];
        assert_eq!(template.name(), "電話伝言 折り返し依頼");
        assert_eq!(template.tags(), ["電話", "伝言", "折り返し"]);
        assert!(template.field_value(FIELD_BODY).contains("{NOW:yyyy/MM/dd(ddd) HH:mm}"));
        let _ = std::fs::remove_file(&file);
    }

    #[test]
    fn saving_writes_the_whole_file_and_no_temporary_one() {
        let file = std::env::temp_dir().join(format!("scrollpocket2-templates-save-{}.yaml", std::process::id()));
        let mut store = TextTemplateStore::parse(SAMPLE).unwrap();
        let id = store.add(TemplateKind::General, "New");
        store.template_mut(&id).unwrap().set_field_value(FIELD_BODY, "{TOMORROW:yyyy/MM/dd}");
        store.save_to(&file).unwrap();
        let mut tmp = file.as_os_str().to_owned();
        tmp.push(".tmp");
        assert!(!Path::new(&tmp).exists());
        let again = TextTemplateStore::load(file.clone());
        assert_eq!(again.template(&id).unwrap().field_value(FIELD_BODY), "{TOMORROW:yyyy/MM/dd}");
        assert_eq!(again.template(&id).unwrap().name(), "New");
        let _ = std::fs::remove_file(&file);
    }
}