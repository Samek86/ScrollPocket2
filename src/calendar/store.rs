//! The first ScrollPocket generation's calendar files.
//!
//! `CalendarSetting.yaml` and the holiday caches live in `Config`. The
//! Japanese cache keeps `CalendarHolidayCache.yaml`; Korea and the United
//! States have `CalendarHolidayCacheKR.yaml` and `CalendarHolidayCacheUS.yaml`.
//! Files are read as `serde_yaml::Value`: keys this version does not know stay
//! in the file when it saves, including unknown fields inside an event.

use std::io;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use chrono::{DateTime, Datelike, Duration, Local, NaiveDate, NaiveDateTime};
use serde_yaml::{Mapping, Value};

use super::dates::Day;
use crate::{kept, log};

pub const FILE_NAME: &str = "CalendarSetting.yaml";
pub const HOLIDAY_FILE_NAME: &str = "CalendarHolidayCache.yaml";
pub const HOLIDAY_FILE_NAME_KR: &str = "CalendarHolidayCacheKR.yaml";
pub const HOLIDAY_FILE_NAME_US: &str = "CalendarHolidayCacheUS.yaml";
pub const DEFAULT_CATEGORY: &str = "個人";
const DEFAULT_TITLE: &str = "";

fn key(name: &str) -> Value {
    Value::String(name.to_string())
}

fn field<'a>(map: &'a Mapping, name: &str) -> Option<&'a Value> {
    map.get(&key(name))
}

fn text_of(value: Option<&Value>) -> Option<&str> {
    value.and_then(Value::as_str)
}

fn string_of(value: Option<&Value>) -> String {
    text_of(value).unwrap_or_default().to_string()
}

fn int_of(value: Option<&Value>) -> Option<i64> {
    value.and_then(Value::as_i64)
}

fn bool_of(value: Option<&Value>) -> Option<bool> {
    value.and_then(Value::as_bool)
}

/// `9:05` and `09:05`, as the first generation's time boxes accept them.
pub fn parse_hhmm(text: &str) -> Option<(u32, u32)> {
    let (h, m) = text.trim().split_once(':')?;
    if h.is_empty()
        || h.len() > 2
        || m.len() != 2
        || !h.bytes().all(|b| b.is_ascii_digit())
        || !m.bytes().all(|b| b.is_ascii_digit())
    {
        return None;
    }
    let (h, m) = (h.parse::<u32>().ok()?, m.parse::<u32>().ok()?);
    (h < 24 && m < 60).then_some((h, m))
}

pub fn normalize_time(text: &str) -> Option<String> {
    parse_hhmm(text).map(|(h, m)| format!("{h:02}:{m:02}"))
}

fn parse_datetime(value: Option<&Value>) -> Option<NaiveDateTime> {
    let s = text_of(value)?.trim();
    if s.is_empty() {
        return None;
    }
    for format in [
        "%Y-%m-%dT%H:%M:%S%.f",
        "%Y-%m-%d %H:%M:%S%.f",
        "%Y-%m-%dT%H:%M",
    ] {
        if let Ok(dt) = NaiveDateTime::parse_from_str(s, format) {
            return Some(dt);
        }
    }
    if let Ok(dt) = DateTime::parse_from_rfc3339(s) {
        return Some(dt.with_timezone(&Local).naive_local());
    }
    NaiveDate::parse_from_str(s, "%Y-%m-%d")
        .ok()?
        .and_hms_opt(0, 0, 0)
}

fn day_of(date: NaiveDate) -> Day {
    Day {
        year: date.year(),
        month: date.month() as u8,
        day: date.day() as u8,
    }
}

fn naive_of(day: Day) -> Option<NaiveDate> {
    NaiveDate::from_ymd_opt(day.year, day.month.into(), day.day.into())
}

fn date_value(day: Day) -> Value {
    Value::String(format!(
        "{:04}-{:02}-{:02}T00:00:00",
        day.year, day.month, day.day
    ))
}

fn datetime_value(at: NaiveDateTime) -> Value {
    Value::String(at.format("%Y-%m-%dT%H:%M:%S").to_string())
}

fn now() -> NaiveDateTime {
    Local::now().naive_local()
}

/// Uuid::new_v4's shape, made with the standard library so tests need no OS.
fn new_id() -> String {
    use std::collections::hash_map::RandomState;
    use std::hash::{BuildHasher, Hasher};
    use std::time::{SystemTime, UNIX_EPOCH};

    static NEXT: AtomicU64 = AtomicU64::new(0);
    let count = NEXT.fetch_add(1, Ordering::Relaxed);
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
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
    format!(
        "{}-{}-{}-{}-{}",
        &hex[0..8],
        &hex[8..12],
        &hex[12..16],
        &hex[16..20],
        &hex[20..32]
    )
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ReminderKind {
    None,
    AtStart,
    Before5,
    Before15,
    Before30,
    AllDayMorning,
    AllDayNoon,
    DayBeforeEvening,
    Custom,
}

impl Default for ReminderKind {
    fn default() -> Self {
        ReminderKind::None
    }
}

impl ReminderKind {
    pub const fn as_str(self) -> &'static str {
        match self {
            ReminderKind::None => "None",
            ReminderKind::AtStart => "AtStart",
            ReminderKind::Before5 => "Before5",
            ReminderKind::Before15 => "Before15",
            ReminderKind::Before30 => "Before30",
            ReminderKind::AllDayMorning => "AllDayMorning",
            ReminderKind::AllDayNoon => "AllDayNoon",
            ReminderKind::DayBeforeEvening => "DayBeforeEvening",
            ReminderKind::Custom => "Custom",
        }
    }

    pub fn parse(value: &str) -> ReminderKind {
        match value {
            "AtStart" => ReminderKind::AtStart,
            "Before5" => ReminderKind::Before5,
            "Before15" => ReminderKind::Before15,
            "Before30" => ReminderKind::Before30,
            "AllDayMorning" => ReminderKind::AllDayMorning,
            "AllDayNoon" => ReminderKind::AllDayNoon,
            "DayBeforeEvening" => ReminderKind::DayBeforeEvening,
            "Custom" => ReminderKind::Custom,
            _ => ReminderKind::None,
        }
    }

    pub fn normalize(self) -> ReminderKind {
        self
    }

    pub const fn is_none(self) -> bool {
        matches!(self, ReminderKind::None)
    }

    /// The choices the first generation's editor offered for this kind of day.
    pub fn available(self, all_day: bool) -> &'static [ReminderKind] {
        const TIMED: [ReminderKind; 6] = [
            ReminderKind::None,
            ReminderKind::AtStart,
            ReminderKind::Before5,
            ReminderKind::Before15,
            ReminderKind::Before30,
            ReminderKind::Custom,
        ];
        const ALL_DAY: [ReminderKind; 5] = [
            ReminderKind::None,
            ReminderKind::AllDayMorning,
            ReminderKind::AllDayNoon,
            ReminderKind::DayBeforeEvening,
            ReminderKind::Custom,
        ];
        if all_day { &ALL_DAY } else { &TIMED }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct CalendarEvent {
    pub id: String,
    pub title: String,
    pub date: Day,
    pub is_all_day: bool,
    pub start_time: String,
    pub end_time: String,
    pub category: String,
    pub memo: String,
    pub reminder_kind: ReminderKind,
    pub reminder_time: Option<NaiveDateTime>,
    pub last_reminder_key: String,
    pub create_time: Option<NaiveDateTime>,
    pub update_time: Option<NaiveDateTime>,
    /// Every key this version does not edit.
    raw: Mapping,
}

impl CalendarEvent {
    pub fn new(date: Day) -> CalendarEvent {
        let now = now();
        CalendarEvent {
            id: new_id(),
            title: DEFAULT_TITLE.into(),
            date,
            is_all_day: true,
            start_time: String::new(),
            end_time: String::new(),
            category: DEFAULT_CATEGORY.into(),
            memo: String::new(),
            reminder_kind: ReminderKind::None,
            reminder_time: None,
            last_reminder_key: String::new(),
            create_time: Some(now),
            update_time: Some(now),
            raw: Mapping::new(),
        }
    }

    pub fn on(&self, day: Day) -> bool {
        self.date == day
    }

    fn from_mapping(map: &Mapping) -> Option<CalendarEvent> {
        let date = parse_datetime(field(map, "Date")).map(|d| day_of(d.date()))?;
        let id = text_of(field(map, "ID"))
            .filter(|s| !s.is_empty())
            .map(str::to_string)
            .unwrap_or_else(new_id);
        Some(CalendarEvent {
            id,
            title: string_of(field(map, "Title")),
            date,
            is_all_day: bool_of(field(map, "IsAllDay")).unwrap_or(true),
            start_time: string_of(field(map, "StartTime")),
            end_time: string_of(field(map, "EndTime")),
            category: text_of(field(map, "Category"))
                .filter(|s| !s.is_empty())
                .unwrap_or(DEFAULT_CATEGORY)
                .to_string(),
            memo: string_of(field(map, "Memo")),
            reminder_kind: text_of(field(map, "ReminderKind"))
                .map(ReminderKind::parse)
                .unwrap_or_default(),
            reminder_time: parse_datetime(field(map, "ReminderTime")),
            last_reminder_key: string_of(field(map, "LastReminderKey")),
            create_time: parse_datetime(field(map, "CreateTime")),
            update_time: parse_datetime(field(map, "UpdateTime")),
            raw: map.clone(),
        })
    }

    /// The event as YAML, with fields this version does not know left as they
    /// were read.
    pub fn mapping(&self) -> Mapping {
        let mut map = self.raw.clone();
        map.insert(key("ID"), Value::String(self.id.clone()));
        map.insert(key("Title"), Value::String(self.title.clone()));
        map.insert(key("Date"), date_value(self.date));
        map.insert(key("IsAllDay"), Value::Bool(self.is_all_day));
        map.insert(key("StartTime"), Value::String(self.start_time.clone()));
        map.insert(key("EndTime"), Value::String(self.end_time.clone()));
        map.insert(key("Category"), Value::String(self.category.clone()));
        map.insert(key("Memo"), Value::String(self.memo.clone()));
        map.insert(
            key("ReminderKind"),
            Value::String(self.reminder_kind.as_str().to_string()),
        );
        map.insert(
            key("ReminderTime"),
            self.reminder_time
                .map(datetime_value)
                .unwrap_or(Value::Null),
        );
        map.insert(
            key("LastReminderKey"),
            Value::String(self.last_reminder_key.clone()),
        );
        if let Some(at) = self.create_time {
            map.insert(key("CreateTime"), datetime_value(at));
        }
        if let Some(at) = self.update_time {
            map.insert(key("UpdateTime"), datetime_value(at));
        }
        map
    }

    pub fn value(&self) -> Value {
        Value::Mapping(self.mapping())
    }
}

#[derive(Clone, Debug)]
enum Entry {
    Event(CalendarEvent),
    Unknown(Value),
}

#[derive(Clone, Debug)]
pub struct CalendarSetting {
    file: PathBuf,
    /// This session could not read the file, so it must not be saved.
    load_failed: bool,
    /// The file as it was when loaded; a save refuses to replace a
    /// different (newer shared) copy.
    baseline: kept::Baseline,
    /// `Some(display name)` when this is the team's shared
    /// Calendar.yaml: saves carry the first generation's revision
    /// stamp, and the personal view state stays out of the file.
    team_display_name: Option<String>,
    root: Mapping,
    entries: Vec<Entry>,
    pub view_year: i32,
    pub view_month: u8,
    pub week_starts_sunday: bool,
}

impl Default for CalendarSetting {
    fn default() -> Self {
        let today = Local::now();
        CalendarSetting {
            file: PathBuf::new(),
            load_failed: false,
            baseline: kept::Baseline::Unknown,
            team_display_name: None,
            root: Mapping::new(),
            entries: Vec::new(),
            view_year: today.year(),
            view_month: today.month() as u8,
            week_starts_sunday: false,
        }
    }
}

impl CalendarSetting {
    pub fn file_path() -> PathBuf {
        crate::config::data_dir().join("Config").join(FILE_NAME)
    }

    /// The file in `Config`; a missing or damaged one starts empty.
    pub fn load() -> CalendarSetting {
        CalendarSetting::load_from(CalendarSetting::file_path())
    }

    pub fn load_from(file: PathBuf) -> CalendarSetting {
        let mut setting = CalendarSetting {
            file: file.clone(),
            ..CalendarSetting::default()
        };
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
        match CalendarSetting::parse(&String::from_utf8_lossy(&bytes)) {
            Ok(mut loaded) => {
                if std::str::from_utf8(&bytes).is_err() {
                    // Shown lossily, but saving would replace the original bytes.
                    log::debug(&format!(
                        "{} is not valid UTF-8; it will not be saved",
                        file.display()
                    ));
                    loaded.load_failed = true;
                    loaded.baseline = kept::Baseline::Unknown;
                } else {
                    loaded.baseline = kept::Baseline::Present(bytes.clone());
                }
                loaded.file = file;
                loaded
            }
            Err(e) => {
                log::debug(&format!("{} is damaged: {e}", file.display()));
                let bad = file.with_extension("yaml.bad");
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

    /// Loads the team's shared file. A damaged or unreadable shared
    /// copy is never renamed or copied aside; this session simply
    /// must not save over it.
    pub fn load_team(file: PathBuf, display_name: String) -> CalendarSetting {
        let mut setting = CalendarSetting {
            file: file.clone(),
            team_display_name: Some(display_name),
            ..CalendarSetting::default()
        };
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
        match std::str::from_utf8(&bytes)
            .map_err(|e| e.to_string())
            .and_then(CalendarSetting::parse)
        {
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

    pub fn parse(text: &str) -> Result<CalendarSetting, String> {
        let text = text.strip_prefix('\u{feff}').unwrap_or(text);
        if text.trim().is_empty() {
            return Ok(CalendarSetting::default());
        }
        let value: Value = serde_yaml::from_str(text).map_err(|e| e.to_string())?;
        let root = match value {
            Value::Mapping(map) => map,
            Value::Null => Mapping::new(),
            _ => return Err("the top level is not a mapping".into()),
        };
        let entries = match field(&root, "CalendarEventList") {
            Some(Value::Sequence(list)) => list
                .iter()
                .map(|value| match value {
                    Value::Mapping(map) => CalendarEvent::from_mapping(map)
                        .map(Entry::Event)
                        .unwrap_or_else(|| Entry::Unknown(value.clone())),
                    _ => Entry::Unknown(value.clone()),
                })
                .collect(),
            _ => Vec::new(),
        };
        let today = Local::now();
        Ok(CalendarSetting {
            file: PathBuf::new(),
            load_failed: false,
            baseline: kept::Baseline::Unknown,
            team_display_name: None,
            view_year: int_of(field(&root, "CalendarViewYear"))
                .map(|y| y as i32)
                .unwrap_or_else(|| today.year()),
            view_month: int_of(field(&root, "CalendarViewMonth"))
                .map(|m| m as u8)
                .unwrap_or_else(|| today.month() as u8),
            week_starts_sunday: bool_of(field(&root, "CalendarWeekStartsOnSunday"))
                .unwrap_or(false),
            entries,
            root,
        })
    }

    pub fn events(&self) -> impl Iterator<Item = &CalendarEvent> {
        self.entries.iter().filter_map(|entry| match entry {
            Entry::Event(event) => Some(event),
            Entry::Unknown(_) => None,
        })
    }

    pub fn event(&self, id: &str) -> Option<&CalendarEvent> {
        self.events().find(|event| event.id == id)
    }

    /// Adds or replaces by ID. Returns whether an event was already there.
    pub fn upsert(&mut self, event: CalendarEvent) -> bool {
        if let Some(slot) = self
            .entries
            .iter_mut()
            .find(|entry| matches!(entry, Entry::Event(e) if e.id == event.id))
        {
            *slot = Entry::Event(event);
            return true;
        }
        self.entries.push(Entry::Event(event));
        false
    }

    pub fn remove(&mut self, id: &str) -> bool {
        let before = self.entries.len();
        self.entries
            .retain(|entry| !matches!(entry, Entry::Event(event) if event.id == id));
        self.entries.len() != before
    }

    pub fn events_on(&self, day: Day) -> Vec<&CalendarEvent> {
        let mut events: Vec<&CalendarEvent> = self.events().filter(|event| event.on(day)).collect();
        // All-day events come first, then timed ones by their start, as the
        // first generation's list did.
        events.sort_by_key(|event| {
            (
                if event.is_all_day { 0 } else { 1 },
                event.start_time.clone(),
                event.title.to_lowercase(),
            )
        });
        events
    }

    pub fn set_view_month(&mut self, year: i32, month: u8) {
        self.view_year = year;
        self.view_month = month;
    }

    pub fn set_week_starts_sunday(&mut self, sunday: bool) {
        self.week_starts_sunday = sunday;
    }

    /// Whether the calendar has a reminder still worth waking up for.
    pub fn has_active_reminders(&self) -> bool {
        self.has_pending_reminders()
    }

    /// The next moment a reminder may need to be said, or `None` when no
    /// reminder is waiting. A past time means it is due now.
    pub fn next_pending_target(&self, now: NaiveDateTime) -> Option<NaiveDateTime> {
        let today = day_of(now.date());
        let oldest = now.checked_sub_signed(Duration::hours(24)).unwrap_or(now);
        self.events()
            .filter_map(|event| {
                let (target, _) = reminder_target(event)?;
                if target > now {
                    let key = reminder_key(event, event.reminder_kind, target);
                    return (event.last_reminder_key != key).then_some(target);
                }
                if target < oldest
                    || (event.reminder_kind != ReminderKind::Custom && event.date < today)
                {
                    return None;
                }
                (event.last_reminder_key != reminder_key(event, event.reminder_kind, target))
                    .then_some(target)
            })
            .min()
    }

    /// Whether a wake-up can still have something to say.
    pub fn has_pending_reminders(&self) -> bool {
        self.next_pending_target(now()).is_some()
    }

    pub fn to_yaml(&self) -> Result<String, String> {
        let mut root = self.root.clone();
        root.insert(
            key("CalendarEventList"),
            Value::Sequence(
                self.entries
                    .iter()
                    .map(|entry| match entry {
                        Entry::Event(event) if self.team_display_name.is_some() => {
                            // The first generation clears the reminder
                            // key in shared data; it is per-user state.
                            let mut event = event.clone();
                            event.last_reminder_key.clear();
                            event.value()
                        }
                        Entry::Event(event) => event.value(),
                        Entry::Unknown(value) => value.clone(),
                    })
                    .collect(),
            ),
        );
        if self.team_display_name.is_some() {
            // The viewed month is personal state in the first
            // generation; navigating months must not churn the
            // shared file or its revision.
            for name in [
                "CalendarViewYear",
                "CalendarViewMonth",
                "CalendarWeekStartsOnSunday",
            ] {
                root.shift_remove(key(name));
            }
        } else {
            root.insert(
                key("CalendarViewYear"),
                Value::Number(self.view_year.into()),
            );
            root.insert(
                key("CalendarViewMonth"),
                Value::Number(self.view_month.into()),
            );
            root.insert(
                key("CalendarWeekStartsOnSunday"),
                Value::Bool(self.week_starts_sunday),
            );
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

    /// Whether saving now would change the file, stamp aside.
    pub fn is_clean(&self) -> bool {
        !self.load_failed
            && self
                .to_yaml()
                .is_ok_and(|text| crate::team_sync::is_clean(&text, &self.baseline))
    }

    /// Adopts the baseline and stamp of a copy that was just saved on
    /// a worker, keeping this copy's (possibly newer) edits.
    pub fn adopt_saved(&mut self, saved: &CalendarSetting) {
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
                    &now().format("%Y-%m-%dT%H:%M:%S").to_string(),
                )?;
                if let Some(written) = written {
                    self.baseline = kept::Baseline::Present(written.clone().into_bytes());
                    if let Ok(parsed) = CalendarSetting::parse(&written) {
                        self.adopt_saved(&CalendarSetting {
                            baseline: self.baseline.clone(),
                            root: parsed.root,
                            ..CalendarSetting::default()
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
        if self.file.as_os_str().is_empty() {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "no calendar file",
            ));
        }
        let file = self.file.clone();
        self.save_to(&file)
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct CalendarHoliday {
    pub date: Day,
    pub name: String,
    raw: Mapping,
}

impl CalendarHoliday {
    pub(crate) fn new(date: Day, name: String) -> CalendarHoliday {
        CalendarHoliday {
            date,
            name,
            raw: Mapping::new(),
        }
    }

    fn from_mapping(map: &Mapping) -> Option<CalendarHoliday> {
        Some(CalendarHoliday {
            date: parse_datetime(field(map, "Date")).map(|d| day_of(d.date()))?,
            name: string_of(field(map, "Name")),
            raw: map.clone(),
        })
    }

    fn value(&self) -> Value {
        let mut map = self.raw.clone();
        map.insert(key("Date"), date_value(self.date));
        map.insert(key("Name"), Value::String(self.name.clone()));
        Value::Mapping(map)
    }
}

#[derive(Clone, Debug)]
pub struct HolidayCache {
    file: PathBuf,
    root: Mapping,
    holidays: Vec<CalendarHoliday>,
}

impl Default for HolidayCache {
    fn default() -> Self {
        HolidayCache {
            file: PathBuf::new(),
            root: Mapping::new(),
            holidays: Vec::new(),
        }
    }
}

impl HolidayCache {
    pub fn file_path() -> PathBuf {
        crate::config::data_dir()
            .join("Config")
            .join(HOLIDAY_FILE_NAME)
    }
    /// The cache in `Config`; a missing or damaged one starts empty.
    pub fn load() -> HolidayCache {
        HolidayCache::load_from(HolidayCache::file_path())
    }

    pub fn load_from(file: PathBuf) -> HolidayCache {
        let mut cache = HolidayCache {
            file: file.clone(),
            ..HolidayCache::default()
        };
        let Ok(bytes) = std::fs::read(&file) else {
            return cache;
        };
        match HolidayCache::parse(&String::from_utf8_lossy(&bytes)) {
            Ok(mut loaded) => {
                loaded.file = file;
                loaded
            }
            Err(e) => {
                log::debug(&format!("{} is damaged: {e}", file.display()));
                cache.file = file;
                cache
            }
        }
    }

    pub fn parse(text: &str) -> Result<HolidayCache, String> {
        let text = text.strip_prefix('\u{feff}').unwrap_or(text);
        if text.trim().is_empty() {
            return Ok(HolidayCache::default());
        }
        let value: Value = serde_yaml::from_str(text).map_err(|e| e.to_string())?;
        let root = match value {
            Value::Mapping(map) => map,
            Value::Null => Mapping::new(),
            _ => return Err("the top level is not a mapping".into()),
        };
        let holidays = match field(&root, "CalendarHolidayList") {
            Some(Value::Sequence(list)) => list
                .iter()
                .filter_map(|value| value.as_mapping().and_then(CalendarHoliday::from_mapping))
                .collect(),
            _ => Vec::new(),
        };
        Ok(HolidayCache {
            file: PathBuf::new(),
            root,
            holidays,
        })
    }

    pub fn all(&self) -> Vec<&CalendarHoliday> {
        self.holidays.iter().collect()
    }

    pub fn source_url(&self) -> &str {
        text_of(field(&self.root, "CalendarHolidaySourceUrl")).unwrap_or("")
    }

    pub fn last_updated(&self) -> Option<NaiveDateTime> {
        parse_datetime(field(&self.root, "CalendarHolidayLastUpdated"))
    }

    pub fn last_successful_year(&self) -> Option<i32> {
        int_of(field(
            &self.root,
            "CalendarHolidayLastSuccessfulAutoUpdateYear",
        ))
        .map(|year| year as i32)
    }

    /// Puts a freshly downloaded list in, with the first generation's
    /// metadata; unknown root keys stay.
    pub fn replace(&mut self, holidays: Vec<CalendarHoliday>, source: &str, at: NaiveDateTime) {
        self.holidays = holidays;
        self.root.insert(
            key("CalendarHolidaySourceUrl"),
            Value::String(source.to_string()),
        );
        self.root
            .insert(key("CalendarHolidayLastUpdated"), datetime_value(at));
        self.root.insert(
            key("CalendarHolidayLastUpdateAttempt"),
            datetime_value(at),
        );
        self.root
            .insert(key("CalendarHolidayLastError"), Value::String(String::new()));
        self.root.insert(
            key("CalendarHolidayLastSuccessfulAutoUpdateYear"),
            Value::Number((at.year() as i64).into()),
        );
    }

    pub fn note_failure(&mut self, at: NaiveDateTime, error: &str) {
        self.root.insert(
            key("CalendarHolidayLastUpdateAttempt"),
            datetime_value(at),
        );
        self.root.insert(
            key("CalendarHolidayLastError"),
            Value::String(error.to_string()),
        );
    }

    pub fn holidays_on(&self, day: Day) -> Vec<&CalendarHoliday> {
        self.holidays
            .iter()
            .filter(|holiday| holiday.date == day)
            .collect()
    }

    pub fn to_yaml(&self) -> Result<String, String> {
        let mut root = self.root.clone();
        root.insert(
            key("CalendarHolidayList"),
            Value::Sequence(self.holidays.iter().map(CalendarHoliday::value).collect()),
        );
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
        if self.file.as_os_str().is_empty() {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "no holiday cache file",
            ));
        }
        self.save_to(&self.file)
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DueReminder {
    pub event_id: String,
    pub kind: ReminderKind,
    pub target: NaiveDateTime,
    pub event_time: NaiveDateTime,
    pub key: String,
}

/// When a reminder is due, and the event time it belongs to.
pub fn reminder_target(event: &CalendarEvent) -> Option<(NaiveDateTime, NaiveDateTime)> {
    let date = naive_of(event.date)?;
    let midnight = date.and_hms_opt(0, 0, 0)?;
    let start = parse_hhmm(&event.start_time).and_then(|(h, m)| date.and_hms_opt(h, m, 0));
    if event.reminder_kind == ReminderKind::Custom {
        let custom = event.reminder_time?;
        let event_time = if event.is_all_day {
            midnight
        } else {
            start.unwrap_or(midnight)
        };
        return Some((custom, event_time));
    }
    let event_time = if event.is_all_day { midnight } else { start? };
    let target = match event.reminder_kind {
        ReminderKind::None => return None,
        ReminderKind::AllDayMorning if event.is_all_day => date.and_hms_opt(9, 0, 0)?,
        ReminderKind::AllDayNoon if event.is_all_day => date.and_hms_opt(12, 0, 0)?,
        ReminderKind::DayBeforeEvening if event.is_all_day => date
            .checked_sub_signed(Duration::days(1))?
            .and_hms_opt(18, 0, 0)?,
        ReminderKind::AtStart if !event.is_all_day => event_time,
        ReminderKind::Before5 if !event.is_all_day => {
            event_time.checked_sub_signed(Duration::minutes(5))?
        }
        ReminderKind::Before15 if !event.is_all_day => {
            event_time.checked_sub_signed(Duration::minutes(15))?
        }
        ReminderKind::Before30 if !event.is_all_day => {
            event_time.checked_sub_signed(Duration::minutes(30))?
        }
        _ => return None,
    };
    Some((target, event_time))
}

pub fn reminder_key(event: &CalendarEvent, kind: ReminderKind, target: NaiveDateTime) -> String {
    let id: String = event
        .id
        .chars()
        .filter(|c| *c != '-')
        .flat_map(char::to_lowercase)
        .collect();
    format!("{}_{}_{}", id, kind.as_str(), target.format("%Y%m%d%H%M"))
}

/// The reminders whose time has come at `now`, without the ones already said.
/// Same limits as the first generation: not before its time, a non-custom
/// reminder not after its event's day, and nothing older than 24 hours.
pub fn due_reminders(events: &[CalendarEvent], now: NaiveDateTime) -> Vec<DueReminder> {
    due_from(events.iter(), now)
}

/// `due_reminders` over borrowed events, so a timer does not clone the whole
/// calendar every time it looks.
pub fn due_from<'a>(
    events: impl IntoIterator<Item = &'a CalendarEvent>,
    now: NaiveDateTime,
) -> Vec<DueReminder> {
    let today = day_of(now.date());
    let oldest = now.checked_sub_signed(Duration::hours(24)).unwrap_or(now);
    let mut due = Vec::new();
    for event in events {
        let Some((target, event_time)) = reminder_target(event) else {
            continue;
        };
        if target > now || target < oldest {
            continue;
        }
        if event.reminder_kind != ReminderKind::Custom && event.date < today {
            continue;
        }
        let key = reminder_key(event, event.reminder_kind, target);
        if event.last_reminder_key == key {
            continue;
        }
        due.push(DueReminder {
            event_id: event.id.clone(),
            kind: event.reminder_kind,
            target,
            event_time,
            key,
        });
    }
    due.sort_by_key(|item| item.target);
    due
}

#[cfg(test)]
mod tests {
    use super::*;

    const SOURCE: &str = r#"CalendarEventList:
  - ID: 11111111-2222-4333-8444-555555555555
    Title: Dentist
    Date: 2026-12-11T00:00:00
    IsAllDay: false
    StartTime: '10:30'
    EndTime: '11:15'
    Category: 仕事
    Memo: Bring the card
    ReminderKind: Before15
    ReminderTime:
    LastReminderKey: ''
    CreateTime: 2026-12-01T09:00:00
    UpdateTime: 2026-12-01T09:30:00
    FutureEventField: keep me
  - ID: 66666666-7777-4888-9999-000000000000
    Title: Holiday
    Date: 2026-12-23T00:00:00
    IsAllDay: true
    StartTime:
    EndTime:
    Category: 個人
    Memo:
    ReminderKind: AllDayMorning
    ReminderTime:
    LastReminderKey: ''
    CreateTime: 2026-12-01T09:00:00
    UpdateTime: 2026-12-01T09:30:00
  - a future entry this version does not understand
CalendarViewYear: 2026
CalendarViewMonth: 12
CalendarWeekStartsOnSunday: true
UnknownRootKey:
  nested: keep this too
"#;

    fn day(year: i32, month: u8, day: u8) -> Day {
        Day { year, month, day }
    }

    fn at(year: i32, month: u32, day: u32, hour: u32, minute: u32) -> NaiveDateTime {
        NaiveDate::from_ymd_opt(year, month, day)
            .unwrap()
            .and_hms_opt(hour, minute, 0)
            .unwrap()
    }

    #[test]
    fn yaml_round_trip_keeps_unknown_keys_and_first_gen_values() {
        let mut setting = CalendarSetting::parse(SOURCE).unwrap();
        assert_eq!(setting.events().count(), 2);
        assert!(setting.week_starts_sunday);
        assert_eq!((setting.view_year, setting.view_month), (2026, 12));
        let event = setting
            .event("11111111-2222-4333-8444-555555555555")
            .unwrap();
        assert_eq!(event.title, "Dentist");
        assert_eq!(
            (event.start_time.as_str(), event.end_time.as_str()),
            ("10:30", "11:15")
        );
        assert_eq!(event.reminder_kind, ReminderKind::Before15);
        setting
            .event("66666666-7777-4888-9999-000000000000")
            .unwrap();
        let mut changed = setting
            .event("11111111-2222-4333-8444-555555555555")
            .unwrap()
            .clone();
        changed.title = "Dentist moved".into();
        setting.upsert(changed);
        let text = setting.to_yaml().unwrap();
        let again = CalendarSetting::parse(&text).unwrap();
        assert_eq!(
            again
                .event("11111111-2222-4333-8444-555555555555")
                .unwrap()
                .title,
            "Dentist moved"
        );
        assert!(text.contains("FutureEventField: keep me"), "{text}");
        assert!(
            text.contains("a future entry this version does not understand"),
            "{text}"
        );
        assert!(text.contains("nested: keep this too"), "{text}");
        assert_eq!(again.events().count(), 2);
    }

    #[test]
    fn holiday_cache_reads_japanese_holidays_and_keeps_unknown_fields() {
        let cache = HolidayCache::parse(
            r#"CalendarHolidayList:
  - Date: 2026-01-01T00:00:00
    Name: 元日
    FutureHolidayField: keep me
CalendarHolidaySourceUrl: https://example.invalid/holidays.csv
UnknownHolidayRoot: keep this too
"#,
        )
        .unwrap();
        assert_eq!(cache.holidays_on(day(2026, 1, 1))[0].name, "元日");
        assert!(cache.holidays_on(day(2026, 1, 2)).is_empty());
        let text = cache.to_yaml().unwrap();
        assert!(text.contains("FutureHolidayField: keep me"), "{text}");
        assert!(text.contains("UnknownHolidayRoot: keep this too"), "{text}");
        assert!(text.contains("CalendarHolidaySourceUrl"), "{text}");
    }

    #[test]
    fn an_event_is_on_its_date_only() {
        let the_day = day(2026, 12, 11);
        let mut event = CalendarEvent::new(the_day);
        event.start_time = "23:30".into();
        event.end_time = "23:59".into();
        event.is_all_day = false;
        let mut setting = CalendarSetting::default();
        setting.upsert(event);
        assert_eq!(setting.events_on(the_day).len(), 1);
        assert!(setting.events_on(day(2026, 12, 12)).is_empty());
        assert!(setting.events_on(day(2026, 12, 10)).is_empty());
    }

    #[test]
    fn timed_reminders_are_due_at_the_injected_time_and_only_once() {
        let mut event = CalendarEvent::new(day(2026, 12, 11));
        event.is_all_day = false;
        event.start_time = "10:00".into();
        event.reminder_kind = ReminderKind::Before15;
        let target = at(2026, 12, 11, 9, 45);
        assert!(due_reminders(&[event.clone()], at(2026, 12, 11, 9, 44)).is_empty());
        let due = due_reminders(&[event.clone()], at(2026, 12, 11, 9, 45));
        assert_eq!(due.len(), 1);
        assert_eq!(due[0].target, target);
        assert_eq!(due[0].event_time, at(2026, 12, 11, 10, 0));
        event.last_reminder_key = due[0].key.clone();
        assert!(due_reminders(&[event], at(2026, 12, 11, 9, 46)).is_empty());
    }

    #[test]
    fn all_day_and_custom_reminders_follow_their_own_times() {
        let mut all_day = CalendarEvent::new(day(2026, 12, 11));
        all_day.reminder_kind = ReminderKind::AllDayMorning;
        assert_eq!(reminder_target(&all_day).unwrap().0, at(2026, 12, 11, 9, 0));
        all_day.reminder_kind = ReminderKind::DayBeforeEvening;
        assert_eq!(
            reminder_target(&all_day).unwrap().0,
            at(2026, 12, 10, 18, 0)
        );

        let mut custom = CalendarEvent::new(day(2026, 12, 11));
        custom.is_all_day = false;
        custom.start_time = "18:30".into();
        custom.reminder_kind = ReminderKind::Custom;
        custom.reminder_time = Some(at(2026, 12, 10, 9, 0));
        // A custom reminder is not tied to its event's date, but still only
        // fires for 24 hours after it was due.
        assert_eq!(
            due_reminders(&[custom.clone()], at(2026, 12, 11, 8, 59)).len(),
            1
        );
        assert!(due_reminders(&[custom], at(2026, 12, 11, 9, 1)).is_empty());
    }

    #[test]
    fn saving_a_calendar_file_creates_its_folder_and_reads_back() {
        let dir = std::env::temp_dir().join(format!(
            "scrollpocket2-calendar-store-{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        let file = dir.join(FILE_NAME);
        let mut setting = CalendarSetting::default();
        let mut event = CalendarEvent::new(day(2026, 12, 11));
        event.title = "Dentist".into();
        setting.upsert(event);
        setting.save_to(&file).unwrap();
        let loaded = CalendarSetting::load_from(file);
        assert_eq!(
            loaded
                .event(&loaded.events().next().unwrap().id)
                .unwrap()
                .title,
            "Dentist"
        );
        assert!(loaded.week_starts_sunday == false);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_reminder_stays_pending_until_its_key_is_saved() {
        let mut event = CalendarEvent::new(day(2026, 12, 11));
        event.is_all_day = false;
        event.start_time = "10:00".into();
        event.reminder_kind = ReminderKind::Before15;
        let mut setting = CalendarSetting::default();
        setting.upsert(event.clone());
        let early = at(2026, 12, 11, 9, 0);
        let due_at = at(2026, 12, 11, 9, 45);
        assert_eq!(setting.next_pending_target(early), Some(due_at));
        event.last_reminder_key = reminder_key(&event, event.reminder_kind, due_at);
        setting.upsert(event.clone());
        assert_eq!(setting.next_pending_target(early), None);
        assert!(!setting.has_active_reminders());
        assert_eq!(setting.next_pending_target(at(2026, 12, 11, 9, 46)), None);
        assert!(!setting.has_active_reminders());
    }

    fn guard_dir(label: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "scrollpocket2-calendar-{label}-{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn a_team_calendar_save_stamps_revision_and_month_navigation_writes_nothing() {
        let dir = guard_dir("team-stamp");
        let file = dir.join("Calendar.yaml");
        std::fs::write(
            &file,
            "CalendarEventList: []\nVersion: 1\nRevision: 4\nUpdatedBy: old\nFutureField: keep\n",
        )
        .unwrap();
        let mut setting = CalendarSetting::load_team(file.clone(), "Me".into());
        assert_eq!(setting.stamp().revision, 4);
        // Month navigation is personal state: no write, no churn.
        setting.set_view_month(2027, 1);
        setting.save().unwrap();
        assert!(std::fs::read_to_string(&file).unwrap().contains("Revision: 4"));
        setting.upsert(CalendarEvent::new(day(2026, 12, 20)));
        setting.save().unwrap();
        let text = std::fs::read_to_string(&file).unwrap();
        assert!(text.contains("Revision: 5"), "{text}");
        assert!(text.contains("UpdatedBy: Me"), "{text}");
        assert!(text.contains("FutureField: keep"), "{text}");
        assert!(!text.contains("CalendarViewYear"), "{text}");
        assert_eq!(setting.stamp().revision, 5);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_damaged_shared_calendar_is_left_in_place_and_not_saved_over() {
        let dir = guard_dir("team-damaged");
        let file = dir.join("Calendar.yaml");
        std::fs::write(&file, "CalendarEventList: [").unwrap();
        let mut setting = CalendarSetting::load_team(file.clone(), "Me".into());
        assert!(setting.load_failed());
        assert!(setting.save().is_err());
        assert_eq!(std::fs::read_to_string(&file).unwrap(), "CalendarEventList: [");
        assert!(!file.with_extension("yaml.bad").exists());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn an_unreadable_calendar_file_is_not_saved_over() {
        let dir = guard_dir("readfail");
        let file = dir.join(FILE_NAME);
        std::fs::create_dir(&file).unwrap();
        let mut setting = CalendarSetting::load_from(file.clone());
        assert!(setting.load_failed());
        let err = setting.save().unwrap_err();
        assert!(err.to_string().contains("could not be read"), "{err}");
        assert!(setting.save_to(&file).is_err());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_damaged_calendar_file_is_kept_when_the_bad_rename_fails() {
        let dir = guard_dir("badrename");
        let file = dir.join(FILE_NAME);
        let broken = b"CalendarEventList: [";
        std::fs::write(&file, broken).unwrap();
        let bad = file.with_extension("yaml.bad");
        std::fs::create_dir(&bad).unwrap();
        std::fs::write(bad.join("occupied"), b"keep").unwrap();
        let mut setting = CalendarSetting::load_from(file.clone());
        assert!(setting.load_failed());
        assert!(setting.save().unwrap_err().to_string().contains("could not be read"));
        assert_eq!(std::fs::read(&file).unwrap(), broken);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_missing_calendar_file_can_be_saved() {
        let dir = guard_dir("missing");
        let file = dir.join(FILE_NAME);
        let mut setting = CalendarSetting::load_from(file.clone());
        assert!(!setting.load_failed());
        setting.save().unwrap();
        assert!(file.is_file());
        let _ = std::fs::remove_dir_all(&dir);
    }
    #[test]
    fn a_calendar_file_changed_since_load_is_not_overwritten() {
        let dir = guard_dir("conflict");
        let file = dir.join(FILE_NAME);
        let original = "CalendarEventList: []\nFutureField: keep-me\n";
        std::fs::write(&file, original).unwrap();
        let mut setting = CalendarSetting::load_from(file.clone());
        setting.save().unwrap();
        assert!(std::fs::read_to_string(&file).unwrap().contains("FutureField: keep-me"));
        let external = "CalendarEventList: []\nFutureField: external\n";
        std::fs::write(&file, external).unwrap();
        setting.set_view_month(2027, 1);
        assert!(setting.save().is_err());
        assert_eq!(std::fs::read_to_string(&file).unwrap(), external);
        let _ = std::fs::remove_dir_all(&dir);
    }

}
