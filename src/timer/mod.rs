//! Timer タブ。初代 ScrollPocket の `Config\TimerSetting.yaml` を読み書きし、
//! カウントダウン・ポモドーロ・時刻アラームの状態を進める。
//!
//! 知らないキーとプリセット内の知らないフィールドは `serde_yaml::Value` の
//! まま持ち、保存時に書き戻す。保存は同じフォルダーの一時ファイルへの
//! 書き込みと rename で行う。

pub mod countdown;
pub mod panel;

use chrono::{Days, NaiveDateTime, NaiveTime};
use std::io;
use std::path::{Path, PathBuf};

use serde_yaml::{Mapping, Value};

pub use countdown::now_ms;
use countdown::{State, Timer};
use crate::{kept, log};

pub const FILE_NAME: &str = "TimerSetting.yaml";
pub const DEFAULT_MINUTES: u32 = 10;
pub const DEFAULT_ALARM_TIME: &str = "09:00";

/// How long the time display and the closed pill flash after the end.
pub const FLASH_MS: u64 = 10_000;
const MINUTE_MS: u64 = 60_000;

/// A wall-clock time of day for the alarm.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ClockTime {
    pub hour: u8,
    pub minute: u8,
}

impl ClockTime {
    pub fn new(hour: u8, minute: u8) -> Option<ClockTime> {
        (hour < 24 && minute < 60).then_some(ClockTime { hour, minute })
    }

    /// `H:mm` or `HH:mm`, as in the first generation's alarm box.
    pub fn parse(text: &str) -> Option<ClockTime> {
        let (hour, minute) = text.trim().split_once(':')?;
        if hour.is_empty()
            || hour.len() > 2
            || !hour.bytes().all(|b| b.is_ascii_digit())
            || minute.len() != 2
            || !minute.bytes().all(|b| b.is_ascii_digit())
        {
            return None;
        }
        ClockTime::new(hour.parse().ok()?, minute.parse().ok()?)
    }

    pub fn format(self) -> String {
        format!("{:02}:{:02}", self.hour, self.minute)
    }

    fn naive(self) -> NaiveTime {
        NaiveTime::from_hms_opt(u32::from(self.hour), u32::from(self.minute), 0)
            .unwrap_or(NaiveTime::MIN)
    }
}

/// The first alarm at `hour:minute` strictly after `now`. The first
/// generation treats a time that is already here as tomorrow's.
pub fn next_alarm_at(now: NaiveDateTime, hour: u8, minute: u8) -> Option<NaiveDateTime> {
    Some(next_alarm_occurrence(now, ClockTime::new(hour, minute)?.naive()))
}

/// The next local wall-clock occurrence, so a daily alarm stays at the same
/// time across daylight-saving changes.
pub fn next_alarm_occurrence(now: NaiveDateTime, time: NaiveTime) -> NaiveDateTime {
    let today = now.date().and_time(time);
    if today > now {
        return today;
    }
    now.date()
        .checked_add_days(Days::new(1))
        .unwrap_or_else(|| now.date())
        .and_time(time)
}

/// The scheduled next fire for an enabled alarm. Kept apart from the timer
/// countdown so the alarm also works while the island is closed.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct AlarmClock {
    pub next: Option<NaiveDateTime>,
}

impl AlarmClock {
    pub fn arm(&mut self, now: NaiveDateTime, time: ClockTime) -> NaiveDateTime {
        let next = next_alarm_occurrence(now, time.naive());
        self.next = Some(next);
        next
    }

    /// Returns true once when the scheduled time has arrived, then schedules
    /// the following day.
    pub fn poll(&mut self, now: NaiveDateTime, time: ClockTime) -> bool {
        let Some(next) = self.next else {
            self.arm(now, time);
            return false;
        };
        if now < next {
            return false;
        }
        self.arm(now, time);
        true
    }
}

/// `MM:SS`, or `H:MM:SS` once there is an hour. A started second counts whole.
pub fn remaining_text(ms: u64) -> String {
    let s = ms.div_ceil(1000);
    let (h, m, s) = (s / 3600, s / 60 % 60, s % 60);
    if h > 0 { format!("{h}:{m:02}:{s:02}") } else { format!("{m:02}:{s:02}") }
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

fn int_of(value: Option<&Value>) -> Option<i64> {
    value.and_then(Value::as_i64)
}

fn bool_or(value: Option<&Value>, default: bool) -> bool {
    value.and_then(Value::as_bool).unwrap_or(default)
}

fn number(value: i64) -> Value {
    Value::Number(value.into())
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TimerPreset {
    name: String,
    minutes: u32,
    is_default: bool,
    is_enabled: bool,
    /// The fields this version does not know, and the original spelling.
    raw: Mapping,
}

impl TimerPreset {
    fn new(name: &str, minutes: u32) -> TimerPreset {
        TimerPreset {
            name: name.to_string(),
            minutes,
            is_default: true,
            is_enabled: true,
            raw: Mapping::new(),
        }
    }

    fn from_mapping(map: &Mapping) -> TimerPreset {
        TimerPreset {
            name: text_of(field(map, "Name")).unwrap_or_default().to_string(),
            minutes: int_of(field(map, "Minutes")).unwrap_or(5).clamp(0, 100_000) as u32,
            is_default: bool_or(field(map, "IsDefault"), false),
            is_enabled: bool_or(field(map, "IsEnabled"), true),
            raw: map.clone(),
        }
    }

    fn to_value(&self) -> Value {
        let mut raw = self.raw.clone();
        raw.insert(key("Name"), Value::String(self.name.clone()));
        raw.insert(key("Minutes"), number(i64::from(self.minutes)));
        raw.insert(key("IsDefault"), Value::Bool(self.is_default));
        raw.insert(key("IsEnabled"), Value::Bool(self.is_enabled));
        Value::Mapping(raw)
    }

    pub fn name(&self) -> &str {
        &self.name
    }

    pub fn minutes(&self) -> u32 {
        self.minutes
    }

    pub fn is_default(&self) -> bool {
        self.is_default
    }

    pub fn is_enabled(&self) -> bool {
        self.is_enabled
    }
}

#[derive(Clone, Debug)]
enum PresetEntry {
    Preset(TimerPreset),
    Unknown(Value),
}

#[derive(Clone, Debug)]
pub struct TimerSetting {
    file: PathBuf,
    /// This session could not read the file, so it must not be saved.
    load_failed: bool,
    root: Mapping,
    presets: Vec<PresetEntry>,
    pub timer_snap_minutes: u32,
    pub timer_max_minutes: u32,
    pub timer_warning_threshold_percent: u32,
    pub timer_warning_threshold_minutes: u32,
    pub timer_overlay_enabled: bool,
    pub timer_overlay_time_label_visible: bool,
    pub timer_progress_bar_height: f64,
    pub pomodoro_work_minutes: u32,
    pub pomodoro_short_break_minutes: u32,
    pub pomodoro_long_break_minutes: u32,
    pub pomodoro_long_break_every: u32,
    /// Second-generation alarm settings. The first generation has no keys
    /// for these, so they use their own names alongside the old ones.
    pub alarm_enabled: bool,
    pub alarm_time: String,
    pub alarm_label: String,
}

fn default_presets() -> Vec<PresetEntry> {
    [
        ("短い休憩", 5),
        ("コーヒーブレイク", 15),
        ("集中タイム", 25),
        ("長い休憩", 30),
        ("会議", 60),
        ("深い作業", 90),
        ("長時間集中", 120),
    ]
    .into_iter()
    .map(|(name, minutes)| PresetEntry::Preset(TimerPreset::new(name, minutes)))
    .collect()
}

impl Default for TimerSetting {
    fn default() -> Self {
        TimerSetting {
            file: PathBuf::new(),
            load_failed: false,
            root: Mapping::new(),
            presets: default_presets(),
            timer_snap_minutes: 5,
            timer_max_minutes: 180,
            timer_warning_threshold_percent: 10,
            timer_warning_threshold_minutes: 5,
            timer_overlay_enabled: true,
            timer_overlay_time_label_visible: false,
            timer_progress_bar_height: 3.0,
            pomodoro_work_minutes: 25,
            pomodoro_short_break_minutes: 5,
            pomodoro_long_break_minutes: 15,
            pomodoro_long_break_every: 4,
            alarm_enabled: false,
            alarm_time: DEFAULT_ALARM_TIME.to_string(),
            alarm_label: String::new(),
        }
    }
}

impl TimerSetting {
    pub fn file_path() -> PathBuf {
        crate::config::data_dir().join("Config").join(FILE_NAME)
    }

    pub fn load(file: PathBuf) -> TimerSetting {
        let bytes = match std::fs::read(&file) {
            Ok(bytes) => bytes,
            Err(e) if e.kind() == io::ErrorKind::NotFound => {
                let mut setting = TimerSetting::default();
                setting.file = file;
                return setting;
            }
            Err(e) => {
                log::debug(&format!("reading {} failed: {e}", file.display()));
                let mut setting = TimerSetting::default();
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
                let mut setting = TimerSetting::default();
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

    pub fn parse(text: &str) -> Result<TimerSetting, String> {
        let text = text.strip_prefix('\u{feff}').unwrap_or(text);
        let value: Value = serde_yaml::from_str(text).map_err(|e| e.to_string())?;
        let root = match value {
            Value::Mapping(map) => map,
            Value::Null => Mapping::new(),
            _ => return Err("the top level is not a mapping".to_string()),
        };
        let mut setting = TimerSetting {
            file: PathBuf::new(),
            load_failed: false,
            root: root.clone(),
            presets: Vec::new(),
            timer_snap_minutes: int_of(field(&root, "TimerSnapMinutes")).unwrap_or(5).clamp(1, 60) as u32,
            timer_max_minutes: int_of(field(&root, "TimerMaxMinutes")).unwrap_or(180).clamp(1, 1440) as u32,
            timer_warning_threshold_percent: int_of(field(&root, "TimerWarningThresholdPercent"))
                .unwrap_or(10)
                .clamp(1, 50) as u32,
            timer_warning_threshold_minutes: int_of(field(&root, "TimerWarningThresholdMinutes"))
                .unwrap_or(5)
                .clamp(1, 60) as u32,
            timer_overlay_enabled: bool_or(field(&root, "TimerOverlayEnabled"), true),
            timer_overlay_time_label_visible: bool_or(field(&root, "TimerOverlayTimeLabelVisible"), false),
            timer_progress_bar_height: match field(&root, "TimerProgressBarHeight").and_then(Value::as_f64) {
                Some(v) if v.is_finite() => v.clamp(1.0, 10.0),
                _ => 3.0,
            },
            pomodoro_work_minutes: int_of(field(&root, "PomodoroWorkMinutes")).unwrap_or(25).clamp(1, 240) as u32,
            pomodoro_short_break_minutes: int_of(field(&root, "PomodoroShortBreakMinutes"))
                .unwrap_or(5)
                .clamp(1, 120) as u32,
            pomodoro_long_break_minutes: int_of(field(&root, "PomodoroLongBreakMinutes"))
                .unwrap_or(15)
                .clamp(1, 240) as u32,
            pomodoro_long_break_every: int_of(field(&root, "PomodoroLongBreakEvery")).unwrap_or(4).clamp(1, 12) as u32,
            alarm_enabled: bool_or(field(&root, "AlarmEnabled"), false),
            alarm_time: text_of(field(&root, "AlarmTime"))
                .and_then(ClockTime::parse)
                .map(ClockTime::format)
                .unwrap_or_else(|| DEFAULT_ALARM_TIME.to_string()),
            alarm_label: text_of(field(&root, "AlarmLabel")).unwrap_or_default().to_string(),
        };
        if let Some(Value::Sequence(list)) = field(&root, "TimerPresetList") {
            for value in list {
                setting.presets.push(match value {
                    Value::Mapping(map) => PresetEntry::Preset(TimerPreset::from_mapping(map)),
                    other => PresetEntry::Unknown(other.clone()),
                });
            }
        }
        if !setting.presets.iter().any(|entry| matches!(entry, PresetEntry::Preset(_))) {
            // Keep anything we did not understand, then the defaults.
            setting.presets.extend(default_presets());
        }
        Ok(setting)
    }

    pub fn presets(&self) -> Vec<TimerPreset> {
        self.presets
            .iter()
            .filter_map(|entry| match entry {
                PresetEntry::Preset(preset) => Some(preset.clone()),
                PresetEntry::Unknown(_) => None,
            })
            .collect()
    }

    /// Presets the first generation would make buttons for.
    pub fn enabled_presets(&self) -> Vec<TimerPreset> {
        self.presets()
            .into_iter()
            .filter(|preset| preset.is_enabled && preset.minutes > 0)
            .collect()
    }
    /// Indices in `presets` of the buttons the panel draws.
    pub fn enabled_preset_indices(&self) -> Vec<usize> {
        self.presets
            .iter()
            .enumerate()
            .filter(|(_, entry)| {
                matches!(entry, PresetEntry::Preset(preset) if preset.is_enabled && preset.minutes > 0)
            })
            .map(|(index, _)| index)
            .collect()
    }

    /// Moves a visible preset; disabled and unknown entries keep their
    /// slots, so a drag can't lose or reorder hidden data.
    pub fn reorder_enabled_presets(&mut self, from: usize, to: usize) -> bool {
        let visible = self.enabled_preset_indices();
        let all: Vec<usize> = (0..self.presets.len()).collect();
        let Some(order) = crate::ui::reorder::reorder_subset(&all, &visible, from, to) else {
            return false;
        };
        let old = std::mem::take(&mut self.presets);
        self.presets = order.into_iter().map(|index| old[index].clone()).collect();
        true
    }

    /// The first preset's length, as the first generation's initial value.
    pub fn initial_minutes(&self) -> u32 {
        let presets = self.presets();
        presets
            .iter()
            .find(|preset| preset.is_enabled && preset.minutes > 0)
            .or_else(|| presets.first())
            .map(|preset| preset.minutes.max(1))
            .unwrap_or(DEFAULT_MINUTES)
    }

    pub fn set_preset_name(&mut self, index: usize, name: &str) -> bool {
        match self.presets.get_mut(index) {
            Some(PresetEntry::Preset(preset)) => {
                preset.name = name.to_string();
                true
            }
            _ => false,
        }
    }

    pub fn set_preset_minutes(&mut self, index: usize, minutes: u32) -> bool {
        match self.presets.get_mut(index) {
            Some(PresetEntry::Preset(preset)) => {
                preset.minutes = minutes;
                true
            }
            _ => false,
        }
    }

    pub fn set_preset_default(&mut self, index: usize, is_default: bool) -> bool {
        match self.presets.get_mut(index) {
            Some(PresetEntry::Preset(preset)) => {
                preset.is_default = is_default;
                true
            }
            _ => false,
        }
    }

    pub fn set_preset_enabled(&mut self, index: usize, is_enabled: bool) -> bool {
        match self.presets.get_mut(index) {
            Some(PresetEntry::Preset(preset)) => {
                preset.is_enabled = is_enabled;
                true
            }
            _ => false,
        }
    }

    pub fn set_pomodoro(&mut self, work: u32, short_break: u32, long_break: u32, every: u32) {
        self.pomodoro_work_minutes = work.clamp(1, 240);
        self.pomodoro_short_break_minutes = short_break.clamp(1, 120);
        self.pomodoro_long_break_minutes = long_break.clamp(1, 240);
        self.pomodoro_long_break_every = every.clamp(1, 12);
    }

    pub fn alarm_clock_time(&self) -> Option<ClockTime> {
        ClockTime::parse(&self.alarm_time)
    }

    pub fn set_alarm_time(&mut self, time: ClockTime) {
        self.alarm_time = time.format();
    }

    pub fn set_alarm(&mut self, enabled: bool, time: ClockTime, label: &str) {
        self.alarm_enabled = enabled;
        self.set_alarm_time(time);
        self.alarm_label = label.to_string();
    }

    pub fn set_alarm_enabled(&mut self, enabled: bool) {
        self.alarm_enabled = enabled;
    }

    pub fn to_yaml(&self) -> Result<String, String> {
        let mut root = self.root.clone();
        root.insert(
            key("TimerPresetList"),
            Value::Sequence(
                self.presets
                    .iter()
                    .map(|entry| match entry {
                        PresetEntry::Preset(preset) => preset.to_value(),
                        PresetEntry::Unknown(value) => value.clone(),
                    })
                    .collect(),
            ),
        );
        root.insert(key("TimerSnapMinutes"), number(i64::from(self.timer_snap_minutes)));
        root.insert(key("TimerMaxMinutes"), number(i64::from(self.timer_max_minutes)));
        root.insert(
            key("TimerWarningThresholdPercent"),
            number(i64::from(self.timer_warning_threshold_percent)),
        );
        root.insert(
            key("TimerWarningThresholdMinutes"),
            number(i64::from(self.timer_warning_threshold_minutes)),
        );
        root.insert(key("TimerOverlayEnabled"), Value::Bool(self.timer_overlay_enabled));
        root.insert(
            key("TimerOverlayTimeLabelVisible"),
            Value::Bool(self.timer_overlay_time_label_visible),
        );
        root.insert(
            key("TimerProgressBarHeight"),
            Value::Number(serde_yaml::Number::from(self.timer_progress_bar_height)),
        );
        root.insert(key("PomodoroWorkMinutes"), number(i64::from(self.pomodoro_work_minutes)));
        root.insert(
            key("PomodoroShortBreakMinutes"),
            number(i64::from(self.pomodoro_short_break_minutes)),
        );
        root.insert(
            key("PomodoroLongBreakMinutes"),
            number(i64::from(self.pomodoro_long_break_minutes)),
        );
        root.insert(
            key("PomodoroLongBreakEvery"),
            number(i64::from(self.pomodoro_long_break_every)),
        );
        root.insert(key("AlarmEnabled"), Value::Bool(self.alarm_enabled));
        root.insert(key("AlarmTime"), Value::String(self.alarm_time.clone()));
        root.insert(key("AlarmLabel"), Value::String(self.alarm_label.clone()));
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
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mode {
    Countdown,
    Pomodoro,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Phase {
    Work,
    ShortBreak,
    LongBreak,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Pomodoro {
    pub phase: Phase,
    /// The work round, starting at 1. A break after work keeps its round.
    pub cycle: u32,
}

impl Pomodoro {
    pub fn new() -> Pomodoro {
        Pomodoro { phase: Phase::Work, cycle: 1 }
    }

    pub fn minutes(self, setting: &TimerSetting) -> u32 {
        match self.phase {
            Phase::Work => setting.pomodoro_work_minutes,
            Phase::ShortBreak => setting.pomodoro_short_break_minutes,
            Phase::LongBreak => setting.pomodoro_long_break_minutes,
        }
        .max(1)
    }

    /// Work goes to a break (long after every Nth round); a break goes to the
    /// next work round.
    pub fn advance(&mut self, setting: &TimerSetting) {
        match self.phase {
            Phase::Work => {
                let every = setting.pomodoro_long_break_every.max(1);
                self.phase = if self.cycle % every == 0 { Phase::LongBreak } else { Phase::ShortBreak };
            }
            Phase::ShortBreak | Phase::LongBreak => {
                self.phase = Phase::Work;
                self.cycle = self.cycle.saturating_add(1);
            }
        }
    }
}

#[derive(Clone, Debug)]
pub struct TimerState {
    pub timer: Timer,
    pub mode: Mode,
    pub pomodoro: Pomodoro,
    /// What the countdown goes back to, kept while Pomodoro is on.
    pub countdown_minutes: u32,
    /// When the last end happened, for the flash.
    pub finished_at_ms: Option<u64>,
    /// The length that just ran out, for the popup.
    pub finished_minutes: u32,
}

impl TimerState {
    pub fn new(setting: &TimerSetting) -> TimerState {
        let minutes = setting.initial_minutes();
        TimerState {
            timer: Timer { state: State::Idle, minutes, run: 0 },
            mode: Mode::Countdown,
            pomodoro: Pomodoro::new(),
            countdown_minutes: minutes,
            finished_at_ms: None,
            finished_minutes: minutes,
        }
    }

    pub fn is_running(&self) -> bool {
        matches!(self.timer.state, State::Running { .. })
    }

    /// Stopped or paused: the +/- buttons may change the length.
    pub fn can_adjust(&self) -> bool {
        !self.is_running()
    }

    pub fn select_preset(&mut self, minutes: u32) {
        let minutes = minutes.max(1);
        self.mode = Mode::Countdown;
        self.countdown_minutes = minutes;
        self.timer = Timer { state: State::Idle, minutes, run: self.timer.run };
        self.finished_at_ms = None;
    }

    pub fn set_mode(&mut self, mode: Mode, setting: &TimerSetting) {
        if self.mode == mode {
            return;
        }
        self.mode = mode;
        self.finished_at_ms = None;
        let minutes = match mode {
            Mode::Countdown => self.countdown_minutes,
            Mode::Pomodoro => {
                self.pomodoro = Pomodoro::new();
                self.pomodoro.minutes(setting)
            }
        };
        self.timer = Timer { state: State::Idle, minutes: minutes.max(1), run: self.timer.run };
    }

    pub fn start_pause(&mut self, now: u64, setting: &TimerSetting) {
        match self.timer.state {
            State::Running { .. } | State::Paused { .. } => {
                self.timer = self.timer.pause_or_go_on(now);
            }
            State::Idle => {
                self.finished_at_ms = None;
                self.timer = self.timer.start(self.timer.minutes.max(1), now);
            }
            State::Done => {
                let minutes = match self.mode {
                    Mode::Countdown => self.countdown_minutes,
                    Mode::Pomodoro => self.pomodoro.minutes(setting),
                };
                self.timer = Timer { state: State::Idle, minutes: minutes.max(1), run: self.timer.run };
                self.finished_at_ms = None;
                self.timer = self.timer.start(self.timer.minutes, now);
            }
        }
    }

    pub fn reset(&mut self, setting: &TimerSetting) {
        let minutes = match self.mode {
            Mode::Countdown => self.countdown_minutes,
            Mode::Pomodoro => self.pomodoro.minutes(setting),
        };
        self.timer = Timer { state: State::Idle, minutes: minutes.max(1), run: self.timer.run };
        self.finished_at_ms = None;
    }

    /// Adds (or takes away) minutes while stopped or paused. The remaining
    /// time moves with the new length, so a paused timer keeps its elapsed part.
    pub fn adjust(&mut self, delta_minutes: i32, max_minutes: u32, _now: u64) -> bool {
        if self.is_running() {
            return false;
        }
        let old = self.timer.minutes.max(1);
        let max = max_minutes.max(1);
        let new = (i64::from(old) + i64::from(delta_minutes)).clamp(1, i64::from(max)) as u32;
        let change = i64::from(new) - i64::from(old);
        match self.timer.state {
            State::Paused { left } => {
                let total = u64::from(new) * MINUTE_MS;
                let left = (i128::from(left) + i128::from(change) * i128::from(MINUTE_MS))
                    .clamp(1_000, i128::from(total)) as u64;
                self.timer.state = State::Paused { left };
            }
            State::Done => {
                self.timer.state = State::Idle;
                self.finished_at_ms = None;
            }
            State::Idle | State::Running { .. } => {}
        }
        self.timer.minutes = new;
        if self.mode == Mode::Countdown {
            self.countdown_minutes = new;
        }
        true
    }

    pub fn remaining_ms(&self, now: u64) -> u64 {
        match self.timer.state {
            State::Running { end } => end.saturating_sub(now),
            State::Paused { left } => left,
            State::Idle => u64::from(self.timer.minutes.max(1)) * MINUTE_MS,
            State::Done => 0,
        }
    }

    /// How much of the countdown has gone, 0 to 1.
    pub fn elapsed_fraction(&self, now: u64) -> f32 {
        match self.timer.state {
            State::Idle => 0.0,
            State::Done => 1.0,
            State::Running { .. } | State::Paused { .. } => {
                let total = u64::from(self.timer.minutes.max(1)) * MINUTE_MS;
                (1.0 - self.remaining_ms(now) as f32 / total as f32).clamp(0.0, 1.0)
            }
        }
    }

    pub fn warning(&self, setting: &TimerSetting, now: u64) -> bool {
        if !matches!(self.timer.state, State::Running { .. } | State::Paused { .. }) {
            return false;
        }
        let total = u64::from(self.timer.minutes.max(1)) * MINUTE_MS;
        let by_percent = total * u64::from(setting.timer_warning_threshold_percent) / 100;
        let by_minutes = u64::from(setting.timer_warning_threshold_minutes) * MINUTE_MS;
        let left = self.remaining_ms(now);
        left > 0 && left <= by_percent.min(by_minutes)
    }

    /// Ends a running countdown whose time has come. Returns whether it ended.
    pub fn tick(&mut self, now: u64, setting: &TimerSetting) -> bool {
        let State::Running { end } = self.timer.state else { return false };
        if now < end {
            return false;
        }
        self.timer = self.timer.ended(self.timer.run).unwrap_or(self.timer);
        self.finished_minutes = self.timer.minutes.max(1);
        self.finished_at_ms = Some(now);
        if self.mode == Mode::Pomodoro {
            self.pomodoro.advance(setting);
        }
        true
    }

    pub fn flashing(&self, now: u64) -> bool {
        self.finished_at_ms.is_some_and(|at| now.saturating_sub(at) < FLASH_MS)
    }

    pub fn flash_on(&self, now: u64) -> bool {
        self.flashing(now) && (now / 450) % 2 == 0
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SYNTHETIC: &str = r#"TimerPresetList:
  - Name: 集中
    Minutes: 25
    IsDefault: true
    IsEnabled: true
    FuturePresetField: keep
  - Name: Off
    Minutes: 45
    IsDefault: false
    IsEnabled: false
TimerSnapMinutes: 5
TimerMaxMinutes: 180
TimerWarningThresholdPercent: 10
TimerWarningThresholdMinutes: 5
TimerOverlayEnabled: true
TimerOverlayTimeLabelVisible: false
TimerProgressBarHeight: 3
AlarmEnabled: true
AlarmTime: '07:30'
AlarmLabel: Wake up
PomodoroWorkMinutes: 25
PomodoroShortBreakMinutes: 5
PomodoroLongBreakMinutes: 15
PomodoroLongBreakEvery: 4
FutureRootField:
  keep: this too
"#;

    #[test]
    fn a_first_generation_file_round_trips_with_unknown_fields() {
        let mut setting = TimerSetting::parse(SYNTHETIC).unwrap();
        assert_eq!(setting.presets().len(), 2);
        assert_eq!(setting.enabled_presets().len(), 1);
        assert_eq!(setting.initial_minutes(), 25);
        assert_eq!(setting.pomodoro_long_break_every, 4);
        assert_eq!(setting.timer_max_minutes, 180);
        assert!(setting.timer_overlay_enabled);
        assert!(setting.alarm_enabled);
        assert_eq!(setting.alarm_clock_time(), ClockTime::new(7, 30));
        assert_eq!(setting.alarm_label, "Wake up");
        assert!(setting.set_preset_minutes(1, 50));
        assert!(setting.set_preset_enabled(1, true));
        assert!(setting.set_preset_name(0, "深い集中"));
        assert!(!setting.set_preset_minutes(9, 1));
        setting.set_pomodoro(50, 10, 20, 3);
        setting.timer_warning_threshold_minutes = 7;

        let text = setting.to_yaml().unwrap();
        let value: Value = serde_yaml::from_str(&text).unwrap();
        let root = value.as_mapping().unwrap();
        let future = field(root, "FutureRootField").and_then(Value::as_mapping).unwrap();
        assert_eq!(field(future, "keep"), Some(&Value::String("this too".to_string())));
        let list = field(root, "TimerPresetList").and_then(Value::as_sequence).unwrap();
        let first = list[0].as_mapping().unwrap();
        assert_eq!(text_of(field(first, "Name")), Some("深い集中"));
        assert_eq!(text_of(field(first, "FuturePresetField")), Some("keep"));
        let second = list[1].as_mapping().unwrap();
        assert_eq!(int_of(field(second, "Minutes")), Some(50));
        assert_eq!(field(second, "IsEnabled").and_then(Value::as_bool), Some(true));
        assert_eq!(field(root, "AlarmEnabled").and_then(Value::as_bool), Some(true));
        assert_eq!(text_of(field(root, "AlarmTime")), Some("07:30"));
        assert_eq!(text_of(field(root, "AlarmLabel")), Some("Wake up"));

        let again = TimerSetting::parse(&text).unwrap();
        assert_eq!(again.pomodoro_work_minutes, 50);
        assert_eq!(again.pomodoro_short_break_minutes, 10);
        assert_eq!(again.pomodoro_long_break_minutes, 20);
        assert_eq!(again.pomodoro_long_break_every, 3);
        assert_eq!(again.timer_warning_threshold_minutes, 7);
        assert_eq!(again.enabled_presets().len(), 2);
        assert_eq!(again.presets()[0].name(), "深い集中");
        assert!(again.alarm_enabled);
        assert_eq!(again.alarm_clock_time(), ClockTime::new(7, 30));
        assert_eq!(again.alarm_label, "Wake up");
    }

    #[test]
    fn missing_values_take_the_first_generations_defaults() {
        let setting = TimerSetting::parse("Future: 1\n").unwrap();
        assert_eq!(setting.enabled_presets().len(), 7);
        assert_eq!(setting.initial_minutes(), 5);
        assert_eq!(setting.timer_snap_minutes, 5);
        assert_eq!(setting.timer_max_minutes, 180);
        assert_eq!(setting.pomodoro_work_minutes, 25);
        assert_eq!(setting.pomodoro_short_break_minutes, 5);
        assert_eq!(setting.pomodoro_long_break_minutes, 15);
        assert_eq!(setting.pomodoro_long_break_every, 4);
        assert_eq!(setting.timer_warning_threshold_percent, 10);
        assert_eq!(setting.timer_warning_threshold_minutes, 5);
        assert!(!setting.alarm_enabled);
        assert_eq!(setting.alarm_clock_time(), ClockTime::new(9, 0));
        assert_eq!(setting.alarm_label, "");
    }

    #[test]
    fn saving_replaces_the_file_without_leaving_a_temporary_one() {
        let file = std::env::temp_dir().join(format!("scrollpocket2-timer-{}.yaml", std::process::id()));
        let _ = std::fs::remove_file(&file);
        let mut setting = TimerSetting::parse(SYNTHETIC).unwrap();
        setting.set_pomodoro(40, 8, 20, 2);
        setting.save_to(&file).unwrap();
        assert!(file.exists());
        assert!(!file.with_extension("yaml.tmp").exists());
        let again = TimerSetting::load(file.clone());
        assert_eq!(again.pomodoro_work_minutes, 40);
        assert_eq!(again.presets()[0].name(), "集中");
        std::fs::remove_file(file).unwrap();
    }

    #[test]
    fn alarm_times_accept_the_first_generations_format_only() {
        assert_eq!(ClockTime::parse("9:05"), ClockTime::new(9, 5));
        assert_eq!(ClockTime::parse(" 09:05 "), ClockTime::new(9, 5));
        assert_eq!(ClockTime::parse("23:59"), ClockTime::new(23, 59));
        for bad in ["", "9", "9:5", "24:00", "12:60", "9:05:00", "ab:cd"] {
            assert_eq!(ClockTime::parse(bad), None, "{bad}");
        }
        assert_eq!(ClockTime::new(7, 5).unwrap().format(), "07:05");
    }

    #[test]
    fn alarm_next_fire_uses_the_injected_time_and_skips_to_tomorrow() {
        let at = |month, day, hour, minute, second| {
            chrono::NaiveDate::from_ymd_opt(2026, month, day)
                .unwrap()
                .and_hms_opt(hour, minute, second)
                .unwrap()
        };
        assert_eq!(next_alarm_at(at(12, 11, 8, 59, 59), 9, 0), Some(at(12, 11, 9, 0, 0)));
        assert_eq!(next_alarm_at(at(12, 11, 9, 0, 0), 9, 0), Some(at(12, 12, 9, 0, 0)), "the original treats the current minute as already reached");
        assert_eq!(next_alarm_at(at(12, 11, 10, 0, 0), 9, 0), Some(at(12, 12, 9, 0, 0)));
        let new_year = chrono::NaiveDate::from_ymd_opt(2027, 1, 1).unwrap().and_hms_opt(9, 0, 0).unwrap();
        assert_eq!(next_alarm_at(at(12, 31, 23, 59, 0), 9, 0), Some(new_year));
        assert_eq!(next_alarm_at(at(12, 11, 8, 0, 0), 24, 0), None);
    }

    #[test]
    fn a_scheduled_alarm_fires_once_then_moves_to_the_next_day() {
        let at = |day, hour, minute| {
            chrono::NaiveDate::from_ymd_opt(2026, 12, day)
                .unwrap()
                .and_hms_opt(hour, minute, 0)
                .unwrap()
        };
        let time = ClockTime::new(9, 0).unwrap();
        let mut clock = AlarmClock::default();
        assert_eq!(clock.arm(at(11, 8, 0), time), at(11, 9, 0));
        assert!(!clock.poll(at(11, 8, 59), time));
        assert!(clock.poll(at(11, 9, 0), time));
        assert!(!clock.poll(at(11, 9, 1), time), "no second popup in the same minute");
        assert_eq!(clock.next, Some(at(12, 9, 0)));
    }
    #[test]
    fn the_remaining_time_reads_like_a_clock() {
        assert_eq!(remaining_text(25 * 60_000), "25:00");
        assert_eq!(remaining_text(5 * 60_000), "05:00");
        assert_eq!(remaining_text(59_001), "01:00");
        assert_eq!(remaining_text(9_000), "00:09");
        assert_eq!(remaining_text(60 * 60_000), "1:00:00");
        assert_eq!(remaining_text(0), "00:00");
    }

    #[test]
    fn countdown_transitions_use_the_injected_clock() {
        let setting = TimerSetting::default();
        let mut state = TimerState::new(&setting);
        state.select_preset(5);
        assert_eq!(state.remaining_ms(0), 300_000);

        state.start_pause(1_000, &setting);
        assert!(state.is_running());
        assert_eq!(state.remaining_ms(61_000), 240_000);
        assert!((state.elapsed_fraction(61_000) - 0.2).abs() < 0.001);

        state.start_pause(61_000, &setting);
        assert!(matches!(state.timer.state, State::Paused { .. }));
        assert_eq!(state.remaining_ms(999_000), 240_000);

        state.start_pause(900_000, &setting);
        assert_eq!(state.remaining_ms(1_020_000), 120_000);
        assert!(!state.tick(1_139_999, &setting));
        assert!(state.tick(1_140_000, &setting));
        assert_eq!(state.timer.state, State::Done);
        assert_eq!(state.remaining_ms(1_140_000), 0);
        assert_eq!(state.elapsed_fraction(1_140_000), 1.0);
        assert_eq!(state.finished_minutes, 5);
        assert!(state.flashing(1_140_000));
        assert!(!state.flashing(1_140_000 + FLASH_MS));

        state.reset(&setting);
        assert_eq!(state.timer.state, State::Idle);
        assert_eq!(state.remaining_ms(0), 300_000);
    }

    #[test]
    fn adjusting_changes_the_length_and_keeps_the_elapsed_part() {
        let setting = TimerSetting::default();
        let mut state = TimerState::new(&setting);
        state.select_preset(5);
        state.start_pause(0, &setting);
        assert!(!state.adjust(1, 180, 0), "a running timer is not adjusted");

        state.start_pause(0, &setting);
        assert!(state.adjust(1, 180, 0));
        assert_eq!(state.timer.minutes, 6);
        assert_eq!(state.remaining_ms(0), 360_000);
        assert!(state.adjust(-10, 180, 0));
        assert_eq!(state.timer.minutes, 1);
        assert_eq!(state.remaining_ms(0), 60_000);
        assert!(state.adjust(500, 180, 0));
        assert_eq!(state.timer.minutes, 180, "the configured maximum wins");
        assert_eq!(state.countdown_minutes, 180);
    }

    #[test]
    fn pomodoro_goes_work_short_work_long_and_counts_rounds() {
        let mut setting = TimerSetting::default();
        setting.set_pomodoro(25, 5, 15, 2);
        let mut state = TimerState::new(&setting);
        state.set_mode(Mode::Pomodoro, &setting);
        assert_eq!((state.pomodoro.phase, state.pomodoro.cycle, state.timer.minutes), (Phase::Work, 1, 25));

        state.start_pause(0, &setting);
        assert!(state.tick(25 * 60_000, &setting));
        assert_eq!((state.pomodoro.phase, state.pomodoro.cycle), (Phase::ShortBreak, 1));
        assert_eq!(state.pomodoro.minutes(&setting), 5);

        state.start_pause(25 * 60_000, &setting);
        assert!(state.tick(30 * 60_000, &setting));
        assert_eq!((state.pomodoro.phase, state.pomodoro.cycle), (Phase::Work, 2));

        state.start_pause(30 * 60_000, &setting);
        assert!(state.tick(55 * 60_000, &setting));
        assert_eq!((state.pomodoro.phase, state.pomodoro.cycle), (Phase::LongBreak, 2));
        assert_eq!(state.pomodoro.minutes(&setting), 15);

        state.start_pause(55 * 60_000, &setting);
        assert_eq!(state.timer.minutes, 15, "starting the long break uses its length");
        assert!(state.tick(70 * 60_000, &setting));
        assert_eq!((state.pomodoro.phase, state.pomodoro.cycle), (Phase::Work, 3));
    }

    #[test]
    fn the_warning_starts_inside_both_thresholds() {
        let mut setting = TimerSetting::default();
        setting.timer_warning_threshold_percent = 10;
        setting.timer_warning_threshold_minutes = 5;
        let mut state = TimerState::new(&setting);
        state.select_preset(5);
        state.start_pause(0, &setting);
        assert!(!state.warning(&setting, 269_999));
        assert!(state.warning(&setting, 270_000));
        assert!((state.elapsed_fraction(270_000) - 0.9).abs() < 0.001);
    }

    fn guard_dir(label: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "scrollpocket2-timer-{label}-{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn an_unreadable_timer_file_is_not_saved_over() {
        let dir = guard_dir("readfail");
        let file = dir.join(FILE_NAME);
        std::fs::create_dir(&file).unwrap();
        let setting = TimerSetting::load(file.clone());
        assert!(setting.load_failed());
        let err = setting.save().unwrap_err();
        assert!(err.to_string().contains("could not be read"), "{err}");
        assert!(setting.save_to(&file).is_err());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_damaged_timer_file_is_kept_when_the_bad_rename_fails() {
        let dir = guard_dir("badrename");
        let file = dir.join(FILE_NAME);
        let broken = b"TimerPresetList: [";
        std::fs::write(&file, broken).unwrap();
        let bad = file.with_extension("yaml.bad");
        std::fs::create_dir(&bad).unwrap();
        std::fs::write(bad.join("occupied"), b"keep").unwrap();
        let setting = TimerSetting::load(file.clone());
        assert!(setting.load_failed());
        assert!(setting.save().unwrap_err().to_string().contains("could not be read"));
        assert_eq!(std::fs::read(&file).unwrap(), broken);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_missing_timer_file_can_be_saved() {
        let dir = guard_dir("missing");
        let file = dir.join(FILE_NAME);
        let setting = TimerSetting::load(file.clone());
        assert!(!setting.load_failed());
        setting.save().unwrap();
        assert!(file.is_file());
        let _ = std::fs::remove_dir_all(&dir);
    }
}