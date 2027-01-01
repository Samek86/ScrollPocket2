//! 設定の型・既定値・解析・ライブリロード保持。
//!
//! 設定ファイルは `%APPDATA%\ScrollPocket2\config.toml`。ポータブル時は
//! exe 隣の `data\config.toml`。各キーは省略でき、空ファイルは全既定値を
//! 意味する。打ち間違いを黙って無視しないため、未知のキーはエラーにする。

pub mod watch;

use std::collections::BTreeMap;
use std::fmt;

use serde::{Deserialize, Deserializer, Serialize};

pub use crate::i18n::{ClockFormat, Language};
pub use crate::storage::{cache_dir, config_path, data_dir};
use crate::window::hotkeys::{Hotkey, Job};

/// An RGBA colour, written in the config as `"#RRGGBB"` or `"#RRGGBBAA"`.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub struct Rgba(pub u8, pub u8, pub u8, pub u8);

impl Rgba {
    pub fn parse(s: &str) -> Option<Rgba> {
        let hex = s.strip_prefix('#')?;
        if !hex.chars().all(|c| c.is_ascii_hexdigit()) {
            return None;
        }
        let byte = |i: usize| u8::from_str_radix(&hex[i..i + 2], 16).ok();
        match hex.len() {
            6 => Some(Rgba(byte(0)?, byte(2)?, byte(4)?, 0xFF)),
            8 => Some(Rgba(byte(0)?, byte(2)?, byte(4)?, byte(6)?)),
            _ => None,
        }
    }
}

impl<'de> Deserialize<'de> for Rgba {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let s = String::deserialize(d)?;
        Rgba::parse(&s).ok_or_else(|| {
            serde::de::Error::custom(format!("invalid colour {s:?}, expected \"#RRGGBB\" or \"#RRGGBBAA\""))
        })
    }
}

pub const TEXT_SIZE_VERSION: u32 = 3;

/// `text_size` のコードが今と同じ意味になったバージョン。
const TEXT_SIZE_CODE_VERSION: i64 = 2;

/// アプリ全体の文字サイズ。設定画面の「文字サイズ」で選ぶ。
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum TextSize {
    Small,
    #[default]
    Normal,
    Large,
}

impl TextSize {
    pub const fn scale(self) -> f32 {
        match self {
            TextSize::Small => 1.0,
            TextSize::Normal => 1.15,
            TextSize::Large => 1.3,
        }
    }

    pub const fn code(self) -> &'static str {
        match self {
            TextSize::Small => "small",
            TextSize::Normal => "normal",
            TextSize::Large => "large",
        }
    }

    pub fn from_code(code: &str) -> TextSize {
        match code {
            "small" => TextSize::Small,
            "large" => TextSize::Large,
            _ => TextSize::Normal,
        }
    }

    /// バージョン2より前のコードは別の大きさを意味していた。
    fn from_legacy_code(code: &str) -> TextSize {
        match code {
            "small" | "normal" => TextSize::Small,
            "large" => TextSize::Normal,
            "extra_large" => TextSize::Large,
            _ => TextSize::Normal,
        }
    }

    fn from_saved(code: Option<&str>, version: i64) -> TextSize {
        match code {
            None => TextSize::Normal,
            // バージョン2の extra_small は今の small。
            Some("extra_small") if version >= TEXT_SIZE_CODE_VERSION => TextSize::Small,
            Some(code) if version >= TEXT_SIZE_CODE_VERSION => TextSize::from_code(code),
            Some(code) => TextSize::from_legacy_code(code),
        }
    }
}

impl<'de> Deserialize<'de> for TextSize {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        Ok(TextSize::from_code(&String::deserialize(d)?))
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum FollowMode {
    #[default]
    Follow,
    Primary,
    Fixed,
}

pub const DEFAULT_ISLAND_POSITION: f32 = 0.5;

/// The island's horizontal anchor as a fraction of the monitor width:
/// 0.0 is the left edge, 0.5 the centre and 1.0 the right edge.
pub fn clamp_position(position: f32) -> f32 {
    if position.is_finite() { position.clamp(0.0, 1.0) } else { DEFAULT_ISLAND_POSITION }
}

/// Limits for the open island (DIPs). A saved size inside them is kept.
pub const OPEN_WIDTH_MIN: f32 = 520.0;
pub const OPEN_WIDTH_MAX: f32 = 1200.0;
pub const OPEN_HEIGHT_MIN: f32 = 200.0;
pub const OPEN_HEIGHT_MAX: f32 = 800.0;

/// Keeps an open size inside the range Settings and the renderer support.
pub fn clamp_open_size(w: f32, h: f32) -> (f32, f32) {
    (w.clamp(OPEN_WIDTH_MIN, OPEN_WIDTH_MAX), h.clamp(OPEN_HEIGHT_MIN, OPEN_HEIGHT_MAX))
}

#[derive(Clone, Copy, PartialEq, Eq, Debug, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum Shape {
    Floating,
    /// Flush with the top edge, with curved shoulders (like a laptop notch).
    #[default]
    Hanging,
    /// Nothing is drawn while closed; the open island uses floating geometry.
    None,
}

/// What the closed island shows while nothing is going on.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum Idle {
    /// A small pill with the time and the day.
    #[default]
    Clock,
    /// Only the thin line at the top edge.
    Line,
    /// The empty pill.
    Pill,
}

/// What the collapsed island does when a maximized window is under it.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum Dodge {
    /// Shrink to a thin line at the top edge; grows back on hover.
    Slim,
    /// Stay as the normal closed island, whatever its shape.
    #[default]
    Off,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum Backdrop {
    #[default]
    Glass,
    Solid,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum SortBy {
    Cpu,
    #[default]
    Memory,
    Name,
}

#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct TeamCfg {
    /// Team UI and every access to the file-server root.
    pub enabled: bool,
    /// The team folder on the file server. Empty can use TeamSetting.yaml.
    #[serde(alias = "root", alias = "path", alias = "team_root", alias = "team_root_path")]
    pub root_path: String,
    /// Name stamped as `UpdatedBy` on shared team files and shown as
    /// the edit-lock owner. Empty uses the Windows account.
    #[serde(alias = "display")]
    pub display_name: String,
}

impl Default for TeamCfg {
    fn default() -> Self {
        Self { enabled: false, root_path: String::new(), display_name: String::new() }
    }
}

/// Automatic update checks, in the shape the first PoitoMark used:
/// check at every startup and then once per interval while running,
/// remember the last check and any version the user chose to skip.
#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct UpdateCfg {
    /// Check GitHub for a newer release when the app starts.
    pub check_on_startup: bool,
    /// Hours between automatic checks while running. Below 1 reads as 24.
    pub check_interval_hours: u32,
    /// Unix seconds of the last automatic check, as text ("" = never).
    pub last_check_utc: String,
    /// A release version the user skipped; it is not offered again.
    pub skipped_version: String,
}

impl Default for UpdateCfg {
    fn default() -> Self {
        Self {
            check_on_startup: true,
            check_interval_hours: 24,
            last_check_utc: String::new(),
            skipped_version: String::new(),
        }
    }
}

impl UpdateCfg {
    pub fn interval_hours(&self) -> u32 {
        if self.check_interval_hours < 1 { 24 } else { self.check_interval_hours }
    }
}

/// Local bridge API for other apps on this PC (e.g. the desktop pet).
/// Off by default; when on it listens on 127.0.0.1 only and each scope
/// gates one read endpoint. The token itself is not in this file: it is
/// DPAPI-sealed next to the data (see `crate::bridge`).
#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct BridgeCfg {
    pub enabled: bool,
    /// `GET /v1/schedule/upcoming`
    pub schedule: bool,
    /// `GET /v1/todos`
    pub todo: bool,
    /// `GET /v1/weather`
    pub weather: bool,
}

impl Default for BridgeCfg {
    fn default() -> Self {
        Self { enabled: false, schedule: true, todo: true, weather: true }
    }
}

#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct General {
    pub start_with_windows: bool,
    pub follow: FollowMode,
    pub fixed_monitor: Option<String>,
}

impl Default for General {
    fn default() -> Self {
        Self { start_with_windows: true, follow: FollowMode::Follow, fixed_monitor: None }
    }
}

/// Island geometry. All sizes are in DIPs (scaled by monitor DPI at runtime).
#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct IslandCfg {
    pub shape: Shape,
    /// Horizontal centre of the island on the current monitor, as a fraction
    /// of its width. The layout clamps it so the island stays on screen.
    pub position: f32,
    pub collapsed_w: f32,
    pub collapsed_h: f32,
    pub expanded_w: f32,
    pub expanded_h: f32,
    pub radius_collapsed: f32,
    pub radius_expanded: f32,
    /// Gap from the top edge; ignored when `shape = "hanging"`.
    pub top_offset: f32,
    pub collapse_delay_ms: u32,
    /// How long the pointer must rest on the closed island before it opens.
    pub hover_delay_ms: u32,
    /// Open by resting the pointer on the closed island. Off: wheel, click,
    /// or the hotkey only.
    pub open_on_hover: bool,
    pub hide_in_fullscreen: bool,
    /// 上端のピルを表示する。false でも上端ホイールと Ctrl+Alt+S で開ける。
    pub show_pill: bool,
    pub dodge: Dodge,
    pub idle: Idle,
    pub slim_w: f32,
    pub slim_h: f32,
}

impl IslandCfg {
    /// The open size, kept inside the range the settings and renderer support.
    pub fn expanded_size(&self) -> (f32, f32) {
        clamp_open_size(self.expanded_w, self.expanded_h)
    }

    /// Whether anything is drawn for the closed island. `show_pill = false`
    /// is the old spelling of `shape = "none"`.
    pub fn draws_closed_pill(&self) -> bool {
        self.show_pill && self.shape != Shape::None
    }

    fn clamp_open_size(&mut self) {
        let (w, h) = self.expanded_size();
        self.expanded_w = w;
        self.expanded_h = h;
    }

    fn clamp_position(&mut self) {
        self.position = clamp_position(self.position);
    }
}

impl Default for IslandCfg {
    fn default() -> Self {
        Self {
            shape: Shape::Hanging,
            position: DEFAULT_ISLAND_POSITION,
            collapsed_w: 200.0,
            collapsed_h: 34.0,
            expanded_w: 900.0,
            expanded_h: 500.0,
            radius_collapsed: 17.0,
            radius_expanded: 28.0,
            top_offset: 8.0,
            collapse_delay_ms: 350,
            hover_delay_ms: 250,
            open_on_hover: false,
            hide_in_fullscreen: false,
            show_pill: true,
            dodge: Dodge::Off,
            idle: Idle::Clock,
            slim_w: 120.0,
            slim_h: 6.0,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Theme {
    pub backdrop: Backdrop,
    pub tint: Rgba,
    pub text: Rgba,
    pub subtext: Rgba,
    pub accent: Rgba,
}
impl Theme {
    /// Whether the surface behind the panels is light. The tint decides:
    /// every built-in dark theme has a dark tint, whatever its text colour.
    pub fn is_light(&self) -> bool {
        luma(self.tint) >= 150.0
    }

    /// Text and icons on top of this theme's accent colour.
    pub fn on_accent(&self) -> Rgba {
        ink_on(self.accent)
    }
}

/// Black or white, whichever reads better on `c`.
pub fn ink_on(c: Rgba) -> Rgba {
    if luma(c) > 140.0 { Rgba(0x10, 0x10, 0x12, 0xFF) } else { Rgba(0xFF, 0xFF, 0xFF, 0xFF) }
}

fn luma(c: Rgba) -> f32 {
    0.299 * f32::from(c.0) + 0.587 * f32::from(c.1) + 0.114 * f32::from(c.2)
}

fn relative_luminance(c: Rgba) -> f32 {
    let channel = |v: u8| {
        let v = f32::from(v) / 255.0;
        if v <= 0.04045 { v / 12.92 } else { ((v + 0.055) / 1.055).powf(2.4) }
    };
    0.2126 * channel(c.0) + 0.7152 * channel(c.1) + 0.0722 * channel(c.2)
}

/// WCAG contrast ratio between two opaque colours.
pub fn contrast_ratio(a: Rgba, b: Rgba) -> f32 {
    let (a, b) = (relative_luminance(a), relative_luminance(b));
    let (hi, lo) = if a > b { (a, b) } else { (b, a) };
    (hi + 0.05) / (lo + 0.05)
}

/// The main colour on a light surface: blue instead of the dark theme's cyan.
pub const MAIN_COLOR_LIGHT: Rgba = Rgba(0x0F, 0x71, 0xC4, 0xFF);


/// メインカラー。黒い背景の上の文字・アイコン・アクセントに使う鮮やかなシアン。
/// 初代の紫を直書きせず、この定数を使う。
pub const MAIN_COLOR: Rgba = Rgba(0x2B, 0xE4, 0xEA, 0xFF);

/// メインカラーの深い色。白文字が乗る面や明るい背景の上で使う。
pub const MAIN_COLOR_DEEP: Rgba = Rgba(0x12, 0x83, 0x8F, 0xFF);
const WHITE: Rgba = Rgba(0xFF, 0xFF, 0xFF, 0xFF);
const WHITE_DIM: Rgba = Rgba(0xFF, 0xFF, 0xFF, 0x99);
/// Subtext on glass: brighter than on a solid theme, because the surface
/// behind it can be a white window. At the tint floor below, white text
/// is ~8:1 and this subtext ~5:1 over white; the old 0x80 tint with
/// 0x99 subtext was ~3.3:1 / ~2.2:1.
const WHITE_DIM_GLASS: Rgba = Rgba(0xFF, 0xFF, 0xFF, 0xCC);
/// The least opaque a glass tint may be, blur or not. Below this, white
/// text over a bright desktop falls under WCAG AA; at 0xC4 the blur
/// still shows through while text and subtext pass (see the test).
pub const GLASS_MIN_ALPHA: u8 = 0xC4;
const INK: Rgba = Rgba(0x1C, 0x1C, 0x1E, 0xFF);
const INK_DIM: Rgba = Rgba(0x1C, 0x1C, 0x1E, 0xB3);

impl Default for Theme {
    /// A dark glass theme; user themes fill missing fields from this.
    fn default() -> Self {
        Self {
            backdrop: Backdrop::Glass,
            tint: Rgba(0x1C, 0x1C, 0x1E, GLASS_MIN_ALPHA),
            text: WHITE,
            subtext: WHITE_DIM_GLASS,
            accent: MAIN_COLOR,
        }
    }
}

/// Every tab, in the usual order.
pub const PANELS: [&str; 16] = [
    "calendar", "favorites", "notes", "sticky", "texttemplate", "todo", "timer", "clock",
    "weather", "train", "tools", "shelf", "taskmgr", "clipboard", "capture", "controls",
];

/// Which tabs there were when `panels` was written.
pub const PANELS_VERSION: u32 = 10;

/// Tabs that came later, and with which version.
const LATER_PANELS: [(&str, u32); 11] = [
    ("notes", 1),
    ("shelf", 1),
    ("todo", 2),
    ("timer", 3),
    ("favorites", 5),
    ("weather", 6),
    ("train", 7),
    ("sticky", 8),
    ("clock", 8),
    ("texttemplate", 9),
    ("capture", 9),
];

/// The old Widgets tab is now Weather and the Timer tab. Both are put where
/// Widgets was, unless the list already had the Timer tab.
fn without_widgets(names: &[String]) -> Vec<String> {
    let has = |name: &str| names.iter().any(|n| n.eq_ignore_ascii_case(name));
    let has_timer = has("timer");
    let has_weather = has("weather");
    let mut out: Vec<String> = Vec::new();
    for name in names {
        if !name.eq_ignore_ascii_case("widgets") {
            out.push(name.clone());
            continue;
        }
        if !has_weather && !out.iter().any(|n| n.eq_ignore_ascii_case("weather")) {
            out.push("weather".to_string());
        }
        if !has_timer && !out.iter().any(|n| n.eq_ignore_ascii_case("timer")) {
            out.push("timer".to_string());
        }
    }
    out
}
/// `list` with the tab `name` after the one it usually comes after (or the
/// next one before that which is there).
pub fn with_panel(list: &[String], name: &str) -> Vec<String> {
    let mut out: Vec<String> = list.iter().filter(|p| p.as_str() != name).cloned().collect();
    let before = PANELS.iter().position(|p| *p == name).unwrap_or(PANELS.len());
    let at = PANELS[..before].iter().rev().find_map(|b| out.iter().position(|p| p == b)).map_or(0, |i| i + 1);
    out.insert(at, name.to_string());
    out
}

/// `tabs` の値を正規化する。名前は `PanelId::config_name` にそろえ、
/// 未知の名前と重複（先頭だけ残す）を除く。空なら全タブの既定順に戻す。
pub fn normalize_tabs(names: &[String]) -> Vec<String> {
    let names = without_removed_panels(names);
    let mut out: Vec<String> = Vec::new();
    for id in names.iter().filter_map(|name| crate::panels::PanelId::from_config_name(name)) {
        let name = id.config_name();
        if !out.iter().any(|existing| existing == name) {
            out.push(name.to_string());
        }
    }
    if out.is_empty() { PANELS.map(String::from).to_vec() } else { out }
}

/// `without_widgets` に加え、廃止したタブも一覧から除く。
fn without_removed_panels(names: &[String]) -> Vec<String> {
    without_widgets(names)
        .into_iter()
        .filter(|name| !name.eq_ignore_ascii_case("snippet"))
        .collect()
}


/// In the order Settings shows them.
fn builtin_themes() -> [(&'static str, Theme); 9] {
    let solid = |tint| Theme { backdrop: Backdrop::Solid, tint, subtext: WHITE_DIM, ..Theme::default() };
    let glass = |(r, g, b), accent| Theme { tint: Rgba(r, g, b, GLASS_MIN_ALPHA), accent, ..Theme::default() };
    [
        ("glass", Theme::default()),
        ("black", solid(Rgba(0x00, 0x00, 0x00, 0xFF))),
        ("graphite", solid(Rgba(0x2B, 0x2B, 0x2E, 0xFF))),
        (
            "light",
            Theme {
                // Opaque: the background is exactly #EEEEEE, not blended
                // with the blurred desktop behind it.
                backdrop: Backdrop::Solid,
                tint: Rgba(0xEE, 0xEE, 0xEE, 0xFF),
                text: INK,
                subtext: INK_DIM,
                accent: MAIN_COLOR_LIGHT,
            },
        ),
        ("ocean", glass((0x0B, 0x25, 0x3B), Rgba(0x66, 0xCC, 0xFF, 0xFF))),
        ("forest", glass((0x0F, 0x29, 0x1C), Rgba(0x83, 0xE3, 0xA2, 0xFF))),
        ("sunset", glass((0x35, 0x18, 0x14), Rgba(0xFF, 0xA5, 0x6E, 0xFF))),
        ("rose", glass((0x34, 0x13, 0x28), Rgba(0xFF, 0x98, 0xC8, 0xFF))),
        ("violet", glass((0x22, 0x18, 0x3A), Rgba(0xBE, 0xA6, 0xFF, 0xFF))),
    ]
}

#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct PopupsCfg {
    pub volume: bool,
    pub mic: bool,
    pub caps_lock: bool,
    pub brightness: bool,
    pub bluetooth: bool,
    pub duration_ms: u32,
    /// Alarms (calendar, Todo, timer) in a centre-screen window
    /// instead of only in the notch.
    pub center_alerts: bool,
}

impl Default for PopupsCfg {
    fn default() -> Self {
        Self {
            volume: true,
            mic: true,
            caps_lock: true,
            brightness: true,
            bluetooth: true,
            duration_ms: 1500,
            center_alerts: true,
        }
    }
}


#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct CalendarCfg {
    /// A note on the island shortly before a followed calendar's events.
    pub notes: bool,
    /// Japanese holidays, from the Cabinet Office.
    pub holidays_japan: bool,
    /// Korean holidays, from Nager.Date.
    pub holidays_korea: bool,
    /// United States federal holidays, from Nager.Date.
    pub holidays_usa: bool,
    /// How often followed calendars are fetched again, in minutes.
    /// Kept between 5 minutes and 24 hours; the settings window offers
    /// fixed choices and writes the number as a string.
    #[serde(deserialize_with = "sync_minutes")]
    pub sync_minutes: u32,
}

fn sync_minutes<'de, D>(d: D) -> Result<u32, D::Error>
where
    D: serde::Deserializer<'de>,
{
    #[derive(Deserialize)]
    #[serde(untagged)]
    enum Raw {
        Number(u32),
        Text(String),
    }
    let minutes = match Raw::deserialize(d)? {
        Raw::Number(n) => n,
        Raw::Text(t) => t.trim().parse().unwrap_or(30),
    };
    Ok(minutes.clamp(5, 24 * 60))
}

impl Default for CalendarCfg {
    fn default() -> Self {
        Self { notes: true, holidays_japan: true, holidays_korea: false, holidays_usa: false, sync_minutes: 30 }
    }
}

#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct ClipboardCfg {
    pub enabled: bool,
    pub max_items: usize,
    /// Clicking a card also pastes it into the app that had the keyboard.
    ///
    /// Older builds defaulted a missing key to paste, and wrote the key
    /// only after the user changed the setting. A missing key is that old
    /// default, not a choice, so it loads as copy-only. A written true or
    /// false is kept. See [`paste_on_click_chosen`].
    pub paste_on_click: bool,
}

impl Default for ClipboardCfg {
    fn default() -> Self {
        Self { enabled: true, max_items: 200, paste_on_click: false }
    }
}

/// `Some` when `[clipboard] paste_on_click` is written as a boolean.
fn explicit_paste_on_click(raw: &toml::Value) -> Option<bool> {
    raw.get("clipboard").and_then(|table| table.get("paste_on_click")).and_then(toml::Value::as_bool)
}

/// Copy-only, unless the file explicitly chose paste (`Some(true)`) or
/// copy (`Some(false)`). `None` is a key the file never mentioned.
pub fn paste_on_click_chosen(explicit: Option<bool>) -> bool {
    explicit.unwrap_or(false)
}


#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct TaskMgrCfg {
    pub rows: usize,
    pub sort: SortBy,
}

impl Default for TaskMgrCfg {
    fn default() -> Self {
        Self { rows: 12, sort: SortBy::Memory }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum TempUnit {
    /// As they do where the weather is.
    #[default]
    Auto,
    Celsius,
    Fahrenheit,
}

impl TempUnit {
    pub fn name(self) -> &'static str {
        match self {
            TempUnit::Auto => "auto",
            TempUnit::Celsius => "celsius",
            TempUnit::Fahrenheit => "fahrenheit",
        }
    }
}

/// Settings writes choice values as TOML strings, while a hand-written
/// config may use a number.
fn number_or_string<'de, D: Deserializer<'de>>(d: D) -> Result<u32, D::Error> {
    #[derive(Deserialize)]
    #[serde(untagged)]
    enum Value {
        Number(u32),
        Text(String),
    }
    match Value::deserialize(d)? {
        Value::Number(n) => Ok(n),
        Value::Text(s) => s.parse().map_err(serde::de::Error::custom),
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum WeatherSource {
    /// Yahoo!天気: the default, and the owner's most accurate source.
    #[default]
    Yahoo,
    #[serde(rename = "openmeteo")]
    OpenMeteo,
    Jma,
}

impl WeatherSource {
    pub fn name(self) -> &'static str {
        match self {
            WeatherSource::Yahoo => "yahoo",
            WeatherSource::OpenMeteo => "openmeteo",
            WeatherSource::Jma => "jma",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct WeatherCfg {
    /// The selected town, as typed; none is asked for while empty.
    pub place: String,
    /// Saved towns, in the order the subtab strip shows them. A town may
    /// also be a Yahoo!天気 URL or `pref/area/city` code.
    pub places: Vec<String>,
    pub units: TempUnit,
    /// Where the forecast comes from unless a place has its own source.
    pub source: WeatherSource,
    /// Per-place source overrides, keyed by the place as saved.
    pub place_sources: BTreeMap<String, WeatherSource>,
    /// Hours between the hourly forecasts: 1 or 3.
    #[serde(deserialize_with = "number_or_string")]
    pub interval: u32,
}

impl Default for WeatherCfg {
    fn default() -> Self {
        WeatherCfg {
            place: String::new(),
            places: Vec::new(),
            units: TempUnit::Auto,
            source: WeatherSource::Yahoo,
            place_sources: BTreeMap::new(),
            interval: 3,
        }
    }
}

impl WeatherCfg {
    /// The value of `interval` as a settings choice.
    pub fn interval_name(&self) -> &'static str {
        if self.interval == 1 { "1" } else { "3" }
    }

    /// A place's own source, or the default.
    pub fn source_for(&self, place: &str) -> WeatherSource {
        self.place_sources.get(place).copied().unwrap_or(self.source)
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug, Hash, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum TrainSource {
    #[default]
    Jr,
    Hankyu,
}

impl TrainSource {
    pub fn name(self) -> &'static str {
        match self {
            TrainSource::Jr => "jr",
            TrainSource::Hankyu => "hankyu",
        }
    }
}

#[derive(Clone, Debug, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct TrainCfg {
    /// Which operator the tab shows.
    pub source: TrainSource,
    /// Minutes between automatic refreshes: 5, 10 or 30.
    #[serde(deserialize_with = "number_or_string")]
    pub refresh_minutes: u32,
    /// Show lines that run normally too.
    pub show_normal: bool,
    /// Show JR West's official route map under the line's state.
    pub show_official_image: bool,
    /// Tell the user in the centre of the screen when a chosen line
    /// stops running normally.
    pub alert_abnormal: bool,
    /// Hours before the same line's trouble is told again: 0 never
    /// repeats it, otherwise 1, 3, 6, 12 or 24. Trouble that gets
    /// worse is always told at once.
    #[serde(deserialize_with = "number_or_string")]
    pub alert_repeat_hours: u32,
    /// Height of the route map in DIPs. 0 keeps the automatic height.
    pub image_height: f32,
    /// Designated lines, in subtab order. New entries are `jr:<name>` or
    /// `hankyu:<name>`; plain names from older files mean `source`.
    pub lines: Vec<String>,
    /// The file has a `[train]` table. The first generation's settings are
    /// only used while it does not.
    #[serde(skip)]
    pub present: bool,
}

impl Default for TrainCfg {
    fn default() -> Self {
        TrainCfg {
            source: TrainSource::Jr,
            refresh_minutes: 10,
            show_normal: true,
            show_official_image: true,
            alert_abnormal: true,
            alert_repeat_hours: 3,
            image_height: 0.0,
            lines: Vec::new(),
            present: false,
        }
    }
}

impl PartialEq for TrainCfg {
    fn eq(&self, other: &Self) -> bool {
        self.source == other.source
            && self.refresh_minutes == other.refresh_minutes
            && self.show_normal == other.show_normal
            && self.show_official_image == other.show_official_image
            && self.alert_abnormal == other.alert_abnormal
            && self.alert_repeat_hours == other.alert_repeat_hours
            && self.image_height == other.image_height
            && self.lines == other.lines
    }
}

impl TrainCfg {
    pub fn refresh_name(&self) -> &'static str {
        match self.refresh_minutes {
            5 => "5",
            30 => "30",
            _ => "10",
        }
    }

    /// The repeat interval as one of the offered choices; anything
    /// else in the file means the 3-hour default.
    pub fn repeat_hours(&self) -> u32 {
        match self.alert_repeat_hours {
            0 | 1 | 6 | 12 | 24 => self.alert_repeat_hours,
            _ => 3,
        }
    }

    pub fn repeat_name(&self) -> &'static str {
        match self.repeat_hours() {
            0 => "0",
            1 => "1",
            6 => "6",
            12 => "12",
            24 => "24",
            _ => "3",
        }
    }
}

/// A saved map height: 0 (automatic), at most 800 DIPs, never negative or
/// non-finite.
fn normalize_train_image_height(height: f32) -> f32 {
    if height.is_finite() && height >= 0.0 {
        height.min(800.0)
    } else {
        0.0
    }
}

#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct PreviewCfg {
    /// Space on a file in Explorer shows what is in it.
    pub enabled: bool,
}

impl Default for PreviewCfg {
    fn default() -> Self {
        Self { enabled: true }
    }
}


/// A removed config table: its contents are read and thrown away.
#[doc(hidden)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct RemovedSection;

impl<'de> Deserialize<'de> for RemovedSection {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        serde::de::IgnoredAny::deserialize(d)?;
        Ok(Self)
    }
}

/// `[shortcuts]`. Keys are the actions' config names; unknown names are kept
/// and ignored, so a newer config still loads on an older app.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ShortcutsCfg(BTreeMap<String, Hotkey>);

impl ShortcutsCfg {
    pub fn get(&self, key: &str) -> Option<Hotkey> {
        self.0.get(key).copied()
    }
}

impl<'de> Deserialize<'de> for ShortcutsCfg {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        Ok(ShortcutsCfg(BTreeMap::deserialize(d)?))
    }
}

#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Config {
    pub general: General,
    pub team: TeamCfg,
    pub island: IslandCfg,
    /// UI の表示言語。未知の値は日本語として読む。
    pub language: Language,
    /// 24h/12h clock display. `None` (unset) follows the language
    /// default; an explicit choice survives language changes.
    pub clock_format: Option<ClockFormat>,
    /// アプリ全体の文字サイズ。未知の値は普通として読む。
    pub text_size: TextSize,
    /// `TEXT_SIZE_VERSION` when `text_size` was written.
    pub text_size_version: u32,
    /// 初代 ScrollPocket の自動取り込み確認を断った。
    pub first_gen_import_declined: bool,
    pub theme: String,
    pub themes: BTreeMap<String, Theme>,
    pub panels: Vec<String>,
    /// `PANELS_VERSION` when `panels` was written: tabs that came later are
    /// added to it, those left out on purpose aren't.
    pub panels_version: u32,
    /// タブバーに出すタブを表示順に並べる。未設定・空なら全タブ。
    /// 例: `tabs = ["calendar", "notes", "clipboard"]`
    pub tabs: Vec<String>,
    pub popups: PopupsCfg,
    pub calendar: CalendarCfg,
    pub clipboard: ClipboardCfg,
    pub shortcuts: ShortcutsCfg,
    pub taskmgr: TaskMgrCfg,
    pub weather: WeatherCfg,
    pub train: TrainCfg,
    /// The old `[widgets]` table. Read once, so its place and units move
    /// to `[weather]`; then ignored.
    #[serde(default, rename = "widgets")]
    pub legacy_widgets: Option<WeatherCfg>,
    pub preview: PreviewCfg,
    pub update: UpdateCfg,
    pub bridge: BridgeCfg,
    /// The old `[screenshots]` table. It has no effect; old configs must load.
    #[serde(default, rename = "screenshots")]
    pub removed_screenshots: RemovedSection,
}

impl Default for Config {
    fn default() -> Self {
        let mut c = Self {
            general: General::default(),
            team: TeamCfg::default(),
            island: IslandCfg::default(),
            language: Language::Ja,
            clock_format: None,
            text_size: TextSize::Normal,
            text_size_version: TEXT_SIZE_VERSION,
            first_gen_import_declined: false,
            theme: "graphite".into(),
            themes: BTreeMap::new(),
            panels: PANELS.map(String::from).to_vec(),
            panels_version: 0,
            // 未設定時は全タブを表示する。
            tabs: PANELS.map(String::from).to_vec(),
            popups: PopupsCfg::default(),
            calendar: CalendarCfg::default(),
            clipboard: ClipboardCfg::default(),
            shortcuts: ShortcutsCfg::default(),
            taskmgr: TaskMgrCfg::default(),
            weather: WeatherCfg::default(),
            train: TrainCfg::default(),
            legacy_widgets: None,
            preview: PreviewCfg::default(),
            update: UpdateCfg::default(),
            bridge: BridgeCfg::default(),
            removed_screenshots: RemovedSection,
        };
        c.add_builtin_themes();
        c
    }
}

impl Config {
    /// Adds built-in themes that the user hasn't overridden.
    fn add_builtin_themes(&mut self) {
        for (name, theme) in builtin_themes() {
            self.themes.entry(name.to_string()).or_insert(theme);
        }
    }

    /// Every theme's name: the built-in ones, then the user's own.
    pub fn theme_names(&self) -> Vec<&str> {
        let built_in = builtin_themes().map(|(n, _)| n);
        let own = self.themes.keys().map(String::as_str).filter(|n| !built_in.contains(n));
        built_in.into_iter().chain(own).collect()
    }

    /// Adds the tabs that are newer than the user's list of them.
    fn add_later_panels(&mut self) {
        if self.panels.is_empty() {
            return;
        }
        for (name, since) in LATER_PANELS {
            if since > self.panels_version && !self.panels.iter().any(|p| p.eq_ignore_ascii_case(name)) {
                self.panels = with_panel(&self.panels, name);
            }
        }
    }

    /// The key for `job`, or its default when the config doesn't name it.
    pub fn shortcut(&self, job: Job) -> Hotkey {
        self.shortcuts.get(job.config_key()).unwrap_or_else(|| job.default_hotkey())
    }

    /// The selected theme, or the default `graphite` when the name is
    /// unknown. A theme named in the config is always kept as written.
    pub fn active_theme(&self) -> &Theme {
        self.themes
            .get(&self.theme)
            .or_else(|| self.themes.get("graphite"))
            // `add_builtin_themes` always inserts "graphite", so this cannot fail.
            .expect("built-in graphite theme is always present")
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct ConfigError {
    pub line: Option<usize>,
    pub message: String,
}

impl fmt::Display for ConfigError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self.line {
            Some(l) => write!(f, "config.toml line {l}: {}", self.message),
            None => write!(f, "config.toml: {}", self.message),
        }
    }
}

/// Parses config text. Missing keys take defaults; built-in themes are always present.
pub fn parse(text: &str) -> Result<Config, ConfigError> {
    let to_error = |e: toml::de::Error| ConfigError {
        line: e.span().map(|s| text[..s.start.min(text.len())].matches('\n').count() + 1),
        message: e.message().to_string(),
    };
    // The same codes meant other sizes before version 2, so read this first.
    let mut raw: toml::Value = toml::from_str(text).map_err(to_error)?;
    // `capture_private` was the old password-masking toggle. The feature
    // is gone, so a leftover key is ignored rather than an error.
    let had_capture_private = raw
        .get_mut("clipboard")
        .and_then(toml::Value::as_table_mut)
        .is_some_and(|table| table.remove("capture_private").is_some());
    let saved_text_size = raw.get("text_size").and_then(toml::Value::as_str);
    let saved_text_size_version = raw.get("text_size_version").and_then(toml::Value::as_integer).unwrap_or(0);
    // `[weather]` wins over the old `[widgets]` table as soon as it exists.
    let has_weather_table = text.lines().any(|l| l.trim_start().starts_with("[weather]"));
    let has_train_table = text.lines().any(|l| l.trim() == "[train]");
    let mut cfg: Config = if had_capture_private {
        raw.clone().try_into().map_err(to_error)?
    } else {
        toml::from_str(text).map_err(to_error)?
    };
    cfg.text_size = TextSize::from_saved(saved_text_size, saved_text_size_version);
    cfg.text_size_version = TEXT_SIZE_VERSION;
    if let Some(old) = cfg.legacy_widgets.take()
        && !has_weather_table
    {
        cfg.weather = old;
    }
    if cfg.weather.places.is_empty() && !cfg.weather.place.trim().is_empty() {
        cfg.weather.places.push(cfg.weather.place.trim().to_string());
    }
    if cfg.weather.interval != 1 {
        cfg.weather.interval = 3;
    }
    if !matches!(cfg.train.refresh_minutes, 5 | 10 | 30) {
        cfg.train.refresh_minutes = 10;
    }
    cfg.train.alert_repeat_hours = cfg.train.repeat_hours();
    cfg.train.image_height = normalize_train_image_height(cfg.train.image_height);
    cfg.train.present = has_train_table;
    cfg.panels = without_removed_panels(&cfg.panels);
    cfg.tabs = normalize_tabs(&cfg.tabs);
    // Applied after deserialize so a missing key cannot keep the old
    // serde default of paste. An explicit true or false still wins.
    cfg.clipboard.paste_on_click = paste_on_click_chosen(explicit_paste_on_click(&raw));
    cfg.island.clamp_open_size();
    cfg.island.clamp_position();
    cfg.add_builtin_themes();
    cfg.add_later_panels();
    Ok(cfg)
}

// 保存先の決定は storage.rs に集約する。既存モジュールからは
// `config::data_dir()` / `config::cache_dir()` をそのまま使う。

/// Holds the live config; a failed reload keeps the last good one.
pub struct ConfigHolder {
    pub current: Config,
}

impl ConfigHolder {
    pub fn reload(&mut self, text: &str) -> Result<(), ConfigError> {
        self.current = parse(text)?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn composite(over: Rgba, under: Rgba) -> Rgba {
        let a = u32::from(over.3);
        let mix = |f: u8, b: u8| ((u32::from(f) * a + u32::from(b) * (255 - a) + 127) / 255) as u8;
        Rgba(mix(over.0, under.0), mix(over.1, under.1), mix(over.2, under.2), 0xFF)
    }

    #[test]
    fn the_light_theme_is_bright_with_readable_ink_and_a_blue_accent() {
        let c = parse("").unwrap();
        let theme = &c.themes["light"];
        assert_eq!(theme.tint, Rgba(0xEE, 0xEE, 0xEE, 0xFF));
        assert_eq!(theme.backdrop, Backdrop::Solid);
        assert_eq!(theme.text, Rgba(0x1C, 0x1C, 0x1E, 0xFF));
        assert_eq!(theme.subtext, Rgba(0x1C, 0x1C, 0x1E, 0xB3));
        assert_eq!(theme.accent, Rgba(0x0F, 0x71, 0xC4, 0xFF));
        assert_eq!(theme.accent, MAIN_COLOR_LIGHT);
        assert!(theme.is_light());
        let surface = Rgba(0xEE, 0xEE, 0xEE, 0xFF);
        let subtext = composite(theme.subtext, surface);
        assert!(contrast_ratio(theme.text, surface) >= 4.5);
        assert!(contrast_ratio(subtext, surface) >= 4.5);
    }

    #[test]
    fn glass_text_meets_aa_over_a_white_desktop() {
        // The worst case for a glass theme: a white window behind the
        // island, with a panel card (text colour at 0x12) over the tint.
        let white = Rgba(0xFF, 0xFF, 0xFF, 0xFF);
        let c = Config::default();
        for name in ["glass", "ocean", "forest", "sunset", "rose", "violet"] {
            let theme = &c.themes[name];
            assert_eq!(theme.backdrop, Backdrop::Glass, "{name}");
            assert!(theme.tint.3 >= GLASS_MIN_ALPHA, "{name}: tint alpha {:#x}", theme.tint.3);
            let surface = composite(theme.tint, white);
            let card = composite(Rgba(theme.text.0, theme.text.1, theme.text.2, 0x12), surface);
            for (what, ink, on) in [
                ("text", theme.text, surface),
                ("subtext", composite(theme.subtext, surface), surface),
                ("subtext on card", composite(theme.subtext, card), card),
            ] {
                let ratio = contrast_ratio(ink, on);
                assert!(ratio >= 4.5, "{name} {what}: {ratio:.2} on {on:?}");
            }
        }
    }

    #[test]
    fn every_dark_builtin_is_not_light() {
        let c = Config::default();
        for name in ["glass", "black", "graphite", "ocean", "forest", "sunset", "rose", "violet"] {
            assert!(!c.themes[name].is_light(), "{name}");
        }
    }

    #[test]
    fn accent_ink_is_black_on_cyan_and_white_on_light_blue() {
        assert_eq!(Theme::default().on_accent(), Rgba(0x10, 0x10, 0x12, 0xFF));
        let light = Theme { accent: MAIN_COLOR_LIGHT, ..Theme::default() };
        assert_eq!(light.on_accent(), Rgba(0xFF, 0xFF, 0xFF, 0xFF));
    }


    #[test]
    fn shortcuts_take_defaults_and_unknown_action_keys_are_ignored() {
        let c = parse("").unwrap();
        assert_eq!(c.shortcut(Job::ToggleIsland), Hotkey::parse("ctrl+alt+s").unwrap());
        assert_eq!(c.shortcut(Job::CaptureStartSelection), Hotkey::parse("ctrl+alt+c").unwrap());
        assert_eq!(c.shortcut(Job::CaptureOpenImageFile), Hotkey::default());
        assert_eq!(c.shortcut(Job::StickyNoteHideAll), Hotkey::default());

        let c = parse(
            "[shortcuts]\ncapture_start_selection = \"ctrl+shift+x\"\nsticky_note_hide = \"off\"\na_future_action = \"alt+f9\"\n",
        )
        .unwrap();
        assert_eq!(c.shortcut(Job::CaptureStartSelection), Hotkey::parse("ctrl+shift+x").unwrap());
        assert_eq!(c.shortcut(Job::StickyNoteHide), Hotkey::default());
        // 未知のアクション名は、値まで読めたうえで無視する。
        assert_eq!(c.shortcuts.get("a_future_action"), Hotkey::parse("alt+f9"));
        // 書かれていないアクションは既定のまま。
        assert_eq!(c.shortcut(Job::ToggleIsland), Hotkey::parse("ctrl+alt+s").unwrap());
    }

    #[test]
    fn a_broken_shortcut_value_is_reported_like_other_bad_values() {
        assert!(parse("[shortcuts]\ncapture_start_selection = \"ctrl+nonsense\"\n").is_err());
    }

    #[test]
    fn empty_text_gives_defaults() {
        let c = parse("").unwrap();
        assert_eq!(c.panels, PANELS);
        assert_eq!(c.theme, "graphite");
        assert_eq!(c.clipboard.max_items, 200);
        assert!(!c.clipboard.paste_on_click);
        assert_eq!(c.island.collapsed_w, 200.0);
        assert_eq!(c.island.shape, Shape::Hanging);
    }

    #[test]
    fn clipboard_click_defaults_to_copy_and_keeps_an_explicit_paste() {
        assert!(!ClipboardCfg::default().paste_on_click);
        assert!(!paste_on_click_chosen(None));
        assert!(paste_on_click_chosen(Some(true)));
        assert!(!paste_on_click_chosen(Some(false)));

        // A file that never mentions the key carried the old default
        // (paste). That is not a choice, so it becomes copy-only.
        let old = parse("[clipboard]\nenabled = true\nmax_items = 200\ncapture_private = true\n").unwrap();
        assert!(!old.clipboard.paste_on_click);
        // The removed password-masking toggle is ignored either way.
        assert!(parse("[clipboard]\ncapture_private = false\n").is_ok());
        assert!(parse("[clipboard]\ncapture_private = false\nbogus = true\n").is_err());
        assert!(!parse("").unwrap().clipboard.paste_on_click);

        let chose_paste = parse("[clipboard]\npaste_on_click = true\n").unwrap();
        assert!(chose_paste.clipboard.paste_on_click);
        let chose_copy = parse("[clipboard]\npaste_on_click = false\n").unwrap();
        assert!(!chose_copy.clipboard.paste_on_click);
        // The other clipboard keys stay as written beside an explicit choice.
        let mixed = parse("[clipboard]\nenabled = false\npaste_on_click = true\nmax_items = 40\n").unwrap();
        assert!(mixed.clipboard.paste_on_click);
        assert!(!mixed.clipboard.enabled);
        assert_eq!(mixed.clipboard.max_items, 40);
    }

    #[test]
    fn holiday_countries_default_to_japan_and_can_be_set_separately() {
        let c = parse("").unwrap();
        assert!(c.calendar.holidays_japan);
        assert!(!c.calendar.holidays_korea);
        assert!(!c.calendar.holidays_usa);

        let c = parse("[calendar]\nholidays_japan = false\nholidays_korea = true\nholidays_usa = true\n").unwrap();
        assert!(!c.calendar.holidays_japan);
        assert!(c.calendar.holidays_korea);
        assert!(c.calendar.holidays_usa);
        assert!(parse("[calendar]\nholidays_mars = true\n").is_err());
        assert_eq!(parse("").unwrap().calendar.sync_minutes, 30);
        assert_eq!(parse("[calendar]\nsync_minutes = 1\n").unwrap().calendar.sync_minutes, 5);
        assert_eq!(parse("[calendar]\nsync_minutes = \"60\"\n").unwrap().calendar.sync_minutes, 60);
        assert_eq!(parse("[calendar]\nsync_minutes = 99999\n").unwrap().calendar.sync_minutes, 1440);
    }

    #[test]
    fn open_size_defaults_to_900_by_500_and_saved_sizes_are_kept() {
        let default = parse("").unwrap().island;
        assert_eq!((default.expanded_w, default.expanded_h), (900.0, 500.0));

        let saved = parse("[island]\nexpanded_w = 700.0\nexpanded_h = 350.0").unwrap().island;
        assert_eq!((saved.expanded_w, saved.expanded_h), (700.0, 350.0));

        // A config that never mentioned the open size gets the new defaults.
        let old = parse("[island]\ncollapsed_w = 220.0").unwrap().island;
        assert_eq!((old.expanded_w, old.expanded_h), (900.0, 500.0));
    }

    #[test]
    fn open_size_is_clamped_to_the_supported_range() {
        let size = |w: f32, h: f32| {
            let i = parse(&format!("[island]\nexpanded_w = {w:.1}\nexpanded_h = {h:.1}")).unwrap().island;
            (i.expanded_w, i.expanded_h)
        };
        assert_eq!(size(100.0, 100.0), (OPEN_WIDTH_MIN, OPEN_HEIGHT_MIN));
        assert_eq!(size(5000.0, 5000.0), (OPEN_WIDTH_MAX, OPEN_HEIGHT_MAX));
        assert_eq!(size(800.0, 400.0), (800.0, 400.0));
    }

    #[test]
    fn the_island_position_is_a_fraction_and_is_clamped() {
        assert_eq!(parse("").unwrap().island.position, DEFAULT_ISLAND_POSITION);
        let position = |p: &str| parse(&format!("[island]\nposition = {p}")).unwrap().island.position;
        assert_eq!(position("0.25"), 0.25);
        assert_eq!(position("-1.0"), 0.0);
        assert_eq!(position("2.0"), 1.0);
        assert_eq!(clamp_position(f32::NAN), DEFAULT_ISLAND_POSITION);
        assert_eq!(clamp_position(f32::INFINITY), DEFAULT_ISLAND_POSITION);
    }

    #[test]
    fn open_on_hover_is_off_by_default_and_can_be_turned_on() {
        assert!(!parse("").unwrap().island.open_on_hover);
        assert!(parse("[island]\nopen_on_hover = true").unwrap().island.open_on_hover);
    }

    #[test]
    fn shape_none_parses_and_hides_the_closed_island() {
        for shape in ["hanging", "floating", "none"] {
            assert!(parse(&format!("[island]\nshape = \"{shape}\"")).is_ok(), "{shape}");
        }
        let none = parse("[island]\nshape = \"none\"").unwrap().island;
        assert_eq!(none.shape, Shape::None);
        assert!(!none.draws_closed_pill());
        assert!(none.show_pill, "the old key stays independent and parseable");

        let hanging = parse("").unwrap().island;
        assert!(hanging.draws_closed_pill());
        let hidden = parse("[island]\nshow_pill = false").unwrap().island;
        assert!(!hidden.draws_closed_pill());
    }

    #[test]
    fn tabs_default_to_all_panels() {
        let c = parse("").unwrap();
        assert_eq!(c.tabs, PANELS);
        assert_eq!(c.tabs, Config::default().tabs);
    }

    #[test]
    fn tabs_keep_order_and_drop_unknown_names_and_duplicates() {
        let c = parse("tabs = [\"clipboard\", \"bogus\", \"calendar\", \"clipboard\", \"NOTES\"]").unwrap();
        assert_eq!(c.tabs, ["clipboard", "calendar", "notes"]);
    }

    #[test]
    fn empty_tabs_fall_back_to_all_panels() {
        assert_eq!(parse("tabs = []").unwrap().tabs, PANELS);
        // 未知の名前だけでも、表示できるタブが無いので既定に戻す。
        assert_eq!(parse("tabs = [\"bogus\", \"unknown\"]").unwrap().tabs, PANELS);
    }



    #[test]
    fn new_tabs_join_an_older_list_once() {
        let panels = |text: &str| parse(text).unwrap().panels;
        assert_eq!(
            panels("panels = [\"controls\", \"calendar\", \"clipboard\"]"),
            ["controls", "calendar", "favorites", "notes", "sticky", "texttemplate", "todo", "timer", "clock", "weather", "train", "shelf", "clipboard", "capture"]
        );
        assert_eq!(
            panels("panels = [\"calendar\", \"tools\"]"),
            ["calendar", "favorites", "notes", "sticky", "texttemplate", "todo", "timer", "clock", "weather", "train", "tools", "shelf", "capture"]
        );
        assert_eq!(
            panels("panels = [\"calendar\", \"tools\"]\npanels_version = 1"),
            ["calendar", "favorites", "sticky", "texttemplate", "todo", "timer", "clock", "weather", "train", "tools", "capture"]
        );
        assert_eq!(
            panels("panels = [\"calendar\", \"tools\"]\npanels_version = 2"),
            ["calendar", "favorites", "sticky", "texttemplate", "timer", "clock", "weather", "train", "tools", "capture"]
        );
        assert_eq!(
            panels("panels = [\"calendar\", \"tools\"]\npanels_version = 3"),
            ["calendar", "favorites", "sticky", "texttemplate", "clock", "weather", "train", "tools", "capture"]
        );
        assert_eq!(
            panels("panels = [\"calendar\", \"tools\"]\npanels_version = 4"),
            ["calendar", "favorites", "sticky", "texttemplate", "clock", "weather", "train", "tools", "capture"]
        );
        assert_eq!(
            panels("panels = [\"calendar\", \"tools\"]\npanels_version = 5"),
            ["calendar", "sticky", "texttemplate", "clock", "weather", "train", "tools", "capture"]
        );
    }

    #[test]
    fn the_removed_snippet_tab_is_dropped_from_tabs_and_panels_in_order() {
        let c = parse(
            "panels = [\"calendar\", \"snippet\", \"notes\", \"texttemplate\"]\npanels_version = 10\ntabs = [\"snippet\", \"clipboard\", \"notes\", \"snippet\"]",
        )
        .unwrap();
        assert_eq!(c.panels, ["calendar", "notes", "texttemplate"]);
        assert_eq!(c.tabs, ["clipboard", "notes"]);
    }

    #[test]
    fn capture_and_template_tabs_join_an_older_panel_list_once() {
        assert!(PANELS.contains(&"capture"));
        assert!(PANELS.contains(&"texttemplate"));
        assert!(PANELS_VERSION >= 10);
        let panels = |text: &str| parse(text).unwrap().panels;
        assert_eq!(
            panels("panels = [\"calendar\", \"tools\"]\npanels_version = 8"),
            ["calendar", "texttemplate", "tools", "capture"]
        );
        // At the current version the list is left as it is.
        assert_eq!(
            panels("panels = [\"calendar\", \"tools\"]\npanels_version = 10"),
            ["calendar", "tools"]
        );
    }

    #[test]
    fn the_train_tab_joins_an_older_panel_list_once() {
        assert!(PANELS.contains(&"train"));
        assert!(PANELS_VERSION >= 10);
        let panels = |text: &str| parse(text).unwrap().panels;
        assert_eq!(
            panels("panels = [\"weather\", \"tools\"]\npanels_version = 6"),
            ["sticky", "texttemplate", "clock", "weather", "train", "tools", "capture"]
        );
        assert_eq!(
            panels("panels = [\"weather\", \"train\", \"tools\"]\npanels_version = 6"),
            ["sticky", "texttemplate", "clock", "weather", "train", "tools", "capture"]
        );
        assert_eq!(
            panels("panels = [\"weather\", \"tools\"]\npanels_version = 7"),
            ["sticky", "texttemplate", "clock", "weather", "tools", "capture"]
        );
    }

    #[test]
    fn sticky_and_clock_tabs_join_an_older_panel_list_once() {
        assert!(PANELS.contains(&"sticky"));
        assert!(PANELS.contains(&"clock"));
        assert!(PANELS_VERSION >= 10);
        let panels = |text: &str| parse(text).unwrap().panels;
        assert_eq!(
            panels("panels = [\"calendar\", \"tools\"]\npanels_version = 7"),
            ["calendar", "sticky", "texttemplate", "clock", "tools", "capture"]
        );
        // At the current version the list is left as it is.
        assert_eq!(
            panels("panels = [\"calendar\", \"tools\"]\npanels_version = 8"),
            ["calendar", "texttemplate", "tools", "capture"]
        );
    }


    #[test]
    fn a_saved_widgets_tab_becomes_weather_and_timer() {
        let tabs = |text: &str| parse(text).unwrap().tabs;
        assert_eq!(
            tabs("tabs = [\"calendar\", \"widgets\", \"clipboard\"]"),
            ["calendar", "weather", "timer", "clipboard"]
        );
        // The Timer tab was already there: only Weather is added.
        assert_eq!(
            tabs("tabs = [\"calendar\", \"timer\", \"widgets\"]"),
            ["calendar", "timer", "weather"]
        );
        assert_eq!(tabs("tabs = [\"widgets\"]"), ["weather", "timer"]);
        assert_eq!(
            parse("panels = [\"calendar\", \"widgets\"]\npanels_version = 6").unwrap().panels,
            ["calendar", "sticky", "texttemplate", "weather", "train", "capture", "timer", "clock"]
        );
        // The old table's place and units move to the Weather tab.
        let c = parse("[widgets]\nplace = \"Lisbon\"\nunits = \"celsius\"").unwrap();
        assert_eq!((c.weather.place.as_str(), c.weather.places, c.weather.units), ("Lisbon", vec!["Lisbon".to_string()], TempUnit::Celsius));
        assert_eq!(c.legacy_widgets, None);
        // Once [weather] exists it wins.
        let c = parse("[widgets]\nplace = \"Lisbon\"\n[weather]\nplace = \"Porto\"").unwrap();
        assert_eq!(c.weather.place, "Porto");
    }

    #[test]
    fn weather_defaults_to_yahoo_and_train_has_its_own_settings() {
        let c = parse("").unwrap();
        assert_eq!(c.weather.source, WeatherSource::Yahoo);
        assert_eq!(c.train.source, TrainSource::Jr);
        assert_eq!(c.train.refresh_minutes, 10);
        assert!(c.train.show_normal);
        assert!(c.train.show_official_image);
        assert!(!parse("[train]\nshow_official_image = false").unwrap().train.show_official_image);
        assert_eq!(parse("[weather]\nsource = \"openmeteo\"").unwrap().weather.source, WeatherSource::OpenMeteo);
        assert_eq!(parse("[weather]\nsource = \"jma\"").unwrap().weather.source, WeatherSource::Jma);
        assert_eq!(parse("[train]\nsource = \"hankyu\"\nrefresh_minutes = \"30\"").unwrap().train.source, TrainSource::Hankyu);
        assert_eq!(parse("[train]\nrefresh_minutes = \"30\"").unwrap().train.refresh_minutes, 30);
        assert_eq!(parse("[train]\nrefresh_minutes = 7").unwrap().train.refresh_minutes, 10);
        assert_eq!(c.train.alert_repeat_hours, 3);
        assert_eq!(parse("[train]\nalert_repeat_hours = \"0\"").unwrap().train.alert_repeat_hours, 0);
        assert_eq!(parse("[train]\nalert_repeat_hours = 24").unwrap().train.alert_repeat_hours, 24);
        assert_eq!(parse("[train]\nalert_repeat_hours = 5").unwrap().train.alert_repeat_hours, 3);
        assert!(!parse("").unwrap().train.present);
        assert!(parse("[train]\nshow_normal = false").unwrap().train.present);
    }

    #[test]
    fn train_image_height_defaults_reads_and_normalises() {
        assert_eq!(parse("").unwrap().train.image_height, 0.0);
        assert_eq!(
            parse("[train]\nimage_height = 132.5").unwrap().train.image_height,
            132.5
        );
        assert_eq!(
            parse("[train]\nimage_height = -4.0").unwrap().train.image_height,
            0.0
        );
        assert_eq!(
            parse("[train]\nimage_height = 1200.0").unwrap().train.image_height,
            800.0
        );
    }

    #[test]
    fn weather_can_keep_a_source_per_place() {
        let c = parse("[weather]\nplace_sources = { Tokyo = \"jma\", \"New York\" = \"openmeteo\" }").unwrap();
        assert_eq!(c.weather.source_for("Tokyo"), WeatherSource::Jma);
        assert_eq!(c.weather.source_for("New York"), WeatherSource::OpenMeteo);
        assert_eq!(c.weather.source_for("London"), WeatherSource::Yahoo);
    }

    #[test]
    fn the_hourly_interval_accepts_the_settings_spelling() {
        assert_eq!(parse("[weather]\ninterval = \"1\"").unwrap().weather.interval, 1);
        assert_eq!(parse("[weather]\ninterval = 3").unwrap().weather.interval, 3);
        assert_eq!(parse("[weather]\ninterval = 2").unwrap().weather.interval, 3);
    }

    #[test]
    fn user_theme_overrides_builtin_and_builtins_remain() {
        let c = parse("[themes.black]\nbackdrop=\"solid\"\ntint=\"#101010\"").unwrap();
        assert_eq!(c.themes["black"].tint, Rgba(0x10, 0x10, 0x10, 0xFF));
        assert!(c.themes.contains_key("glass"));
    }

    #[test]
    fn themes_are_listed_built_in_ones_first() {
        let c = parse("[themes.aqua]\ntint=\"#101010\"").unwrap();
        let names = c.theme_names();
        assert_eq!((names[0], names[1], *names.last().unwrap()), ("glass", "black", "aqua"));
        assert_eq!(names.len(), c.themes.len());
        assert_eq!(parse("theme = \"ocean\"").unwrap().active_theme().accent, Rgba(0x66, 0xCC, 0xFF, 0xFF));
    }

    #[test]
    fn the_removed_screenshots_table_is_ignored() {
        let c = parse("[screenshots]\nkey = \"ctrl+printscreen\"\ncopy = false").unwrap();
        assert_eq!(c, Config::default());
    }

    #[test]
    fn unknown_key_is_error_with_line() {
        let e = parse("theme = \"glass\"\ntheem = \"x\"").unwrap_err();
        assert_eq!(e.line, Some(2));
    }

    #[test]
    fn bad_color_is_error() {
        assert!(parse("[themes.x]\ntint=\"blue\"").is_err());
    }

    #[test]
    fn reload_keeps_last_good_on_error() {
        let mut h = ConfigHolder { current: parse("theme=\"black\"").unwrap() };
        assert!(h.reload("theme = ").is_err());
        assert_eq!(h.current.theme, "black");
    }

    #[test]
    fn island_defaults_include_hover_dwell_and_always_show() {
        let i = parse("").unwrap().island;
        assert_eq!(i.hover_delay_ms, 250);
        assert_eq!(i.dodge, Dodge::Off);
        assert_eq!((i.slim_w, i.slim_h), (120.0, 6.0));
        assert_eq!(parse("[island]
dodge = \"off\"").unwrap().island.dodge, Dodge::Off);
    }

    #[test]
    fn fullscreen_shows_the_island_by_default_and_an_explicit_hide_is_kept() {
        assert!(!parse("").unwrap().island.hide_in_fullscreen);
        assert!(
            parse("[island]\nhide_in_fullscreen = true")
                .unwrap()
                .island
                .hide_in_fullscreen
        );
    }

    #[test]
    fn task_manager_defaults_to_memory_sort_and_twelve_rows() {
        let default = parse("").unwrap().taskmgr;
        assert_eq!(default.sort, SortBy::Memory);
        assert_eq!(default.rows, 12);
        assert_eq!(SortBy::default(), SortBy::Memory);

        let explicit = parse("[taskmgr]\nrows = 8\nsort = \"cpu\"").unwrap().taskmgr;
        assert_eq!(explicit.sort, SortBy::Cpu);
        assert_eq!(explicit.rows, 8);
    }

    #[test]
    fn the_pill_is_shown_by_default_and_can_be_hidden() {
        assert!(parse("").unwrap().island.show_pill);
        assert!(!parse("[island]\nshow_pill = false").unwrap().island.show_pill);
    }

    #[test]
    fn parse_accepts_utf8_bom_from_editors() {
        assert_eq!(parse("\u{FEFF}theme = \"black\"").unwrap().theme, "black");
    }

    #[test]
    fn unknown_theme_name_falls_back_to_graphite() {
        let c = parse("theme=\"nope\"").unwrap();
        assert_eq!(c.active_theme().backdrop, Backdrop::Solid);
        assert_eq!(c.active_theme().tint, Rgba(0x2B, 0x2B, 0x2E, 0xFF));
    }

    #[test]
    fn graphite_is_the_default_and_a_named_theme_is_kept() {
        // No theme named: new and default configs get Graphite.
        for c in [Config::default(), parse("").unwrap()] {
            assert_eq!(c.theme, "graphite");
            assert_eq!(c.active_theme().backdrop, Backdrop::Solid);
            assert_eq!(c.active_theme().tint, Rgba(0x2B, 0x2B, 0x2E, 0xFF));
        }
        // A theme the user already chose is never overwritten, including
        // the previous default when it is written in the config.
        assert_eq!(parse("theme = \"glass\"").unwrap().theme, "glass");
        assert_eq!(
            parse("theme = \"glass\"").unwrap().active_theme().backdrop,
            Backdrop::Glass
        );
        assert_eq!(parse("theme = \"light\"").unwrap().theme, "light");
    }

    #[test]
    fn language_defaults_to_japanese_and_can_be_changed() {
        assert_eq!(parse("").unwrap().language, Language::Ja);
        assert_eq!(parse("language = \"en\"").unwrap().language, Language::En);
        assert_eq!(parse("language = \"ko\"").unwrap().language, Language::Ko);
        assert_eq!(parse("language = \"ja\"").unwrap().language, Language::Ja);
    }

    #[test]
    fn unknown_language_falls_back_to_japanese() {
        for code in ["fr", "EN", "", "ja-JP"] {
            let text = format!("language = \"{code}\"");
            assert_eq!(parse(&text).unwrap().language, Language::Ja, "{code}");
        }
    }

    #[test]
    fn a_declined_first_gen_import_is_remembered() {
        assert!(!parse("").unwrap().first_gen_import_declined);
        assert!(parse("first_gen_import_declined = true").unwrap().first_gen_import_declined);
    }
    #[test]
    fn text_size_defaults_to_normal_and_unknown_codes_fall_back() {
        let default = parse("").unwrap();
        assert_eq!(default.text_size, TextSize::Normal);
        assert_eq!(default.text_size.scale(), 1.15);
        assert_eq!(default.text_size_version, TEXT_SIZE_VERSION);

        let old = parse("language = \"en\"").unwrap();
        assert_eq!(old.text_size, TextSize::Normal);
        assert_eq!(old.text_size.scale(), 1.15);
        assert_eq!(old.text_size_version, TEXT_SIZE_VERSION);

        for text in ["text_size = \"huge\"", "text_size = \"extra_small\""] {
            assert_eq!(parse(text).unwrap().text_size, TextSize::Normal, "{text}");
        }
    }

    #[test]
    fn old_text_size_codes_keep_their_real_scale() {
        for (code, expected, scale) in [
            ("small", TextSize::Small, 1.0),
            ("normal", TextSize::Small, 1.0),
            ("large", TextSize::Normal, 1.15),
            ("extra_large", TextSize::Large, 1.3),
        ] {
            let c = parse(&format!("text_size = \"{code}\"")).unwrap();
            assert_eq!(c.text_size, expected, "{code}");
            assert_eq!(c.text_size.scale(), scale, "{code}");
            assert_eq!(c.text_size_version, TEXT_SIZE_VERSION, "{code}");
        }
        let c = parse("text_size = \"normal\"\ntext_size_version = 1").unwrap();
        assert_eq!(c.text_size, TextSize::Small);
        assert_eq!(c.text_size.scale(), 1.0);
    }

    #[test]
    fn version_two_extra_small_becomes_small_and_other_codes_stay() {
        for (code, expected, scale) in [
            ("extra_small", TextSize::Small, 1.0),
            ("small", TextSize::Small, 1.0),
            ("normal", TextSize::Normal, 1.15),
            ("large", TextSize::Large, 1.3),
        ] {
            let c = parse(&format!("text_size = \"{code}\"\ntext_size_version = 2")).unwrap();
            assert_eq!(c.text_size, expected, "{code}");
            assert_eq!(c.text_size.scale(), scale, "{code}");
            assert_eq!(c.text_size_version, TEXT_SIZE_VERSION, "{code}");
        }
        for code in ["extra_large", "huge"] {
            let text = format!("text_size = \"{code}\"\ntext_size_version = 2");
            assert_eq!(parse(&text).unwrap().text_size, TextSize::Normal, "{code}");
        }
    }

    #[test]
    fn text_size_migration_uses_the_closest_remaining_size() {
        // バージョン2の extra_small は small へ。
        let c = parse("text_size = \"extra_small\"\ntext_size_version = 2").unwrap();
        assert_eq!(c.text_size, TextSize::Small);
        assert_eq!(c.text_size.scale(), 1.0);

        // バージョン1の small（0.9）も small（1.0）へ。
        let c = parse("text_size = \"small\"\ntext_size_version = 1").unwrap();
        assert_eq!(c.text_size, TextSize::Small);
        assert_eq!(c.text_size.scale(), 1.0);

        // バージョン2の normal は normal のまま。
        let c = parse("text_size = \"normal\"\ntext_size_version = 2").unwrap();
        assert_eq!(c.text_size, TextSize::Normal);
        assert_eq!(c.text_size.scale(), 1.15);
    }

    #[test]
    fn text_size_codes_and_scales_match() {
        for (size, code, scale) in [
            (TextSize::Small, "small", 1.0),
            (TextSize::Normal, "normal", 1.15),
            (TextSize::Large, "large", 1.3),
        ] {
            assert_eq!(size.code(), code);
            assert_eq!(TextSize::from_code(code), size);
            assert_eq!(size.scale(), scale);
        }
    }

    #[test]
    fn team_mode_is_personal_by_default_and_keeps_the_root() {
        let default = parse("").unwrap();
        assert!(!default.team.enabled);
        assert!(default.team.root_path.is_empty());

        let c = parse("[team]\nenabled = true\nroot_path = \"//server/share/team\"").unwrap();
        assert!(c.team.enabled);
        assert_eq!(c.team.root_path, "//server/share/team");

        let alias = parse("[team]\npath = \"D:/Teams/Sales\"").unwrap();
        assert_eq!(alias.team.root_path, "D:/Teams/Sales");

        let named = parse("[team]\ndisplay_name = \"Tanaka\"").unwrap();
        assert_eq!(named.team.display_name, "Tanaka");
    }
}
