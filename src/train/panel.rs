//! The train tab: the lines the user chose, from JR西日本 (近畿) and 阪急.
//! Each subtab shows one line's running state; the manage view adds, removes
//! and orders them. A proxy sign-in page is shown as a banner over the last
//! good data.

use std::collections::HashMap;
use std::path::PathBuf;

use windows::Win32::Graphics::Direct2D::ID2D1Bitmap1;
use windows::Win32::UI::Input::KeyboardAndMouse::{VIRTUAL_KEY, VK_ESCAPE};

use super::{Category, LineEntry, TrainReport, TrainTrouble, line_entries, source_url};
use crate::config::{Rgba, TrainSource};
use crate::events::AppEvent;
use crate::i18n::{self, key};
use crate::layout::RectF;
use crate::panels::{Ctx, Panel, PanelId};
use crate::popups::PopupKind;
use crate::render::device::RenderDevice;
use crate::settings::edit::{save_key, toml_array};
use crate::timer::now_ms;
use crate::ui::hit::{Action, HitRegion};
use crate::ui::painter::{
    Align, Painter, TextStyle, draw_label_button, label_button_width_for, tab_chip_width_for,
};
use crate::ui::reorder::{self, ReorderDrag};
use crate::ui::tooltip::{IconTips, MeasuredTooltip, measure_label};

const TOP_H: f32 = 30.0;
const GAP: f32 = 8.0;
const BANNER_H: f32 = 28.0;
const MANAGE_ROW_H: f32 = 30.0;
/// The route map is decoded once, at most this many pixels on a side.
const OFFICIAL_IMAGE_MAX_PX: u32 = 2048;
/// Its section never takes more than this share of the open panel.
const OFFICIAL_IMAGE_MAX_FRACTION: f32 = 0.4;
const OFFICIAL_IMAGE_PAD: f32 = 5.0;
/// The line's own state keeps at least this much above the map.
const OFFICIAL_IMAGE_MIN_DETAIL_H: f32 = 90.0;
/// A dragged map is never shorter than this, unless the body is too small.
const OFFICIAL_IMAGE_MIN_H: f32 = 60.0;
/// The splitter's grab band reaches this far above and below the gap.
const IMAGE_SPLITTER_HIT_HALF_H: f32 = 6.0;
const IMAGE_SPLITTER_GRIP_W: f32 = 36.0;
const IMAGE_SPLITTER_GRIP_H: f32 = 3.0;

#[derive(Clone, Copy, Debug)]
struct ImageHeightDrag {
    start_y: f32,
    start_height: f32,
    current_height: f32,
    body_h: f32,
    /// The config value before the drag, restored when nothing changed.
    start_value: f32,
}
const GLYPH_ADD: char = '\u{E710}';
const GLYPH_REFRESH: char = '\u{E72C}';
const GLYPH_OPEN: char = '\u{E8A7}';
const GLYPH_UP: char = '\u{E70E}';
const GLYPH_DOWN: char = '\u{E70D}';
const GLYPH_CHECK: char = '\u{E73E}';
const GLYPH_BACK: char = '\u{E76B}';
const GLYPH_FORWARD: char = '\u{E76C}';

#[derive(Clone, Debug, PartialEq)]
pub enum TrainAction {
    SelectLine(usize),
    /// Opens or closes the line picker.
    Manage,
    ToggleLine(TrainSource, String),
    MoveLine(usize, isize),
    ScrollLines(i32),
    Refresh,
    OpenOfficial,
    OpenAuth(TrainSource),
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum TrainTip {
    PreviousLines,
    NextLines,
    ManageLines,
    Refresh,
    OpenPage,
    ShowLine,
    HideLine,
    MoveDown,
    MoveUp,
}

fn train_tip_key(tip: TrainTip) -> &'static str {
    match tip {
        TrainTip::PreviousLines => key::TIP_PREVIOUS_LINES,
        TrainTip::NextLines => key::TIP_NEXT_LINES,
        TrainTip::ManageLines => key::TRAIN_MANAGE_LINES,
        TrainTip::Refresh => key::TRAIN_REFRESH,
        TrainTip::OpenPage => key::TRAIN_OPEN_PAGE,
        TrainTip::ShowLine => key::TIP_SHOW_LINE,
        TrainTip::HideLine => key::TIP_HIDE_LINE,
        TrainTip::MoveDown => key::TIP_MOVE_DOWN,
        TrainTip::MoveUp => key::TIP_MOVE_UP,
    }
}

struct OfficialImage {
    url: String,
    bitmap: ID2D1Bitmap1,
    width: f32,
    height: f32,
}

#[derive(Clone, Default, PartialEq, serde::Serialize, serde::Deserialize)]
struct TrainAlertState {
    /// `source:line` to its last abnormal signature; empty is normal.
    /// A line's presence here is its baseline: the first report seen for
    /// each operator's line is recorded silently, so a report arriving
    /// later from another operator cannot alert for trouble that was
    /// already there. (Older state files also carry an `initialized`
    /// flag; it is ignored on load.)
    known: HashMap<String, String>,
    /// `source:line` to when it last alerted (Unix seconds), so the
    /// same line's trouble is not told again inside the repeat
    /// interval the user chose.
    #[serde(default)]
    last_alert: HashMap<String, i64>,
}

/// A line that flaps between normal and abnormal inside this many
/// seconds alerts only once; it is one bout of trouble, not several.
const FLAP_GUARD_SECS: i64 = 30 * 60;

impl TrainAlertState {
    /// Records `signature` for `key`, returning whether it should
    /// alert. Only a line with an established baseline alerts, and
    /// only when it turns abnormal, gets worse, or its trouble has
    /// lasted past the repeat interval (`repeat_hours`, 0 = never
    /// repeat). A changed detail inside the interval stays quiet:
    /// operators reword the same trouble at every refresh.
    fn observe(
        &mut self,
        key: &str,
        signature: &str,
        alert_enabled: bool,
        now_secs: i64,
        repeat_hours: u32,
    ) -> bool {
        let previous = self.known.get(key).cloned();
        let since_last = self
            .last_alert
            .get(key)
            .map(|at| now_secs.saturating_sub(*at));
        let alert = alert_enabled
            && match previous.as_deref() {
                // No baseline yet: record silently.
                None => false,
                // Normal now: never an alert.
                _ if signature.is_empty() => false,
                // Back to abnormal after normal, unless it just
                // alerted and is only flapping.
                Some("") => since_last.is_none_or(|s| s >= FLAP_GUARD_SECS),
                // Worse trouble is told at once, interval or not.
                Some(prev) if severity(signature) > severity(prev) => true,
                // Same or milder trouble: only once the repeat
                // interval has passed since the last alert.
                Some(_) => {
                    repeat_hours > 0
                        && since_last.is_some_and(|s| s >= i64::from(repeat_hours) * 3600)
                }
            };
        if previous.as_deref() != Some(signature) {
            self.known.insert(key.to_string(), signature.to_string());
        }
        if alert || (!alert_enabled && !signature.is_empty()) {
            // Trouble seen while alerts are off also counts as told,
            // so switching them back on does not replay it at once.
            self.last_alert.insert(key.to_string(), now_secs);
        }
        alert
    }
}

/// How bad a signature's status is, so worsening can break through
/// the repeat interval: suspended over delayed over anything else.
fn severity(signature: &str) -> u8 {
    let status = signature.split('|').next().unwrap_or("");
    if status.is_empty() {
        0
    } else if ["見合わせ", "運休", "取りやめ", "取り止め"]
        .iter()
        .any(|word| status.contains(word))
    {
        3
    } else if ["遅延", "遅れ", "徐行"]
        .iter()
        .any(|word| status.contains(word))
    {
        2
    } else {
        1
    }
}

fn alert_state_file() -> PathBuf {
    crate::config::data_dir()
        .join("Config")
        .join("TrainAlertState.json")
}

fn abnormal_signature(line: &super::LineStatus) -> String {
    if line.normal {
        String::new()
    } else {
        format!(
            "{}|{}",
            normalize_signature_text(&line.status),
            normalize_signature_text(&line.detail)
        )
    }
}

/// The same trouble, worded the same way every refresh: digits
/// (delay minutes, times, platform numbers) and spacing differences
/// are dropped, so "10分遅れ" becoming "20分遅れ" is not new trouble.
fn normalize_signature_text(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for ch in text.chars() {
        if ch.is_ascii_digit() || ('０'..='９').contains(&ch) {
            continue;
        }
        if ch.is_whitespace() {
            if !out.is_empty() && !out.ends_with(' ') {
                out.push(' ');
            }
        } else {
            out.push(ch);
        }
    }
    out.trim().to_string()
}

pub struct TrainPanel {
    /// The operator in the file, used for plain line names and as a fallback.
    source: TrainSource,
    refresh_minutes: u32,
    show_normal: bool,
    show_official_image: bool,
    alert_abnormal: bool,
    alert_repeat_hours: u32,
    alert_state: TrainAlertState,
    alert_state_load_failed: bool,
    popups: Vec<PopupKind>,
    lines: Vec<LineEntry>,
    selected: usize,
    reports: HashMap<TrainSource, TrainReport>,
    troubles: HashMap<TrainSource, TrainTrouble>,
    pending: usize,
    last_ask: u64,
    open: bool,
    retry_at: Option<u64>,
    /// The first-generation file only fills in the tab once.
    legacy_checked: bool,
    managing: bool,
    scroll: f32,
    max_scroll: f32,
    sub_scroll: f32,
    sub_max_scroll: f32,
    subtab_row: RectF,
    over_subtabs: bool,
    /// Last drawn line chips, by their index into `lines`.
    sub_chips: Vec<(usize, RectF)>,
    /// The visible chip strip, for accepting a drop.
    sub_chip_area: RectF,
    sub_drag: Option<ReorderDrag>,
    official_image: Option<OfficialImage>,
    /// Saved map height; 0 means the automatic aspect-fit height.
    image_height: f32,
    /// Body height used by the most recent draw, for drag limits.
    image_body_h: f32,
    /// Where the map and its splitter were last drawn.
    image_rect: Option<RectF>,
    splitter_rect: Option<RectF>,
    splitter_hover: bool,
    image_drag: Option<ImageHeightDrag>,
    tips: IconTips<TrainTip>,
}

impl Default for TrainPanel {
    fn default() -> Self {
        let cache = super::load_cache();
        let mut reports = HashMap::new();
        if let Some(r) = cache.jr {
            reports.insert(TrainSource::Jr, r);
        }
        if let Some(r) = cache.hankyu {
            reports.insert(TrainSource::Hankyu, r);
        }
        TrainPanel {
            source: TrainSource::Jr,
            refresh_minutes: 10,
            show_normal: true,
            show_official_image: true,
            alert_abnormal: true,
            alert_repeat_hours: 3,
            alert_state: TrainAlertState::default(),
            alert_state_load_failed: false,
            popups: Vec::new(),
            lines: Vec::new(),
            selected: 0,
            reports,
            troubles: HashMap::new(),
            pending: 0,
            last_ask: 0,
            open: false,
            retry_at: None,
            legacy_checked: false,
            managing: false,
            scroll: 0.0,
            max_scroll: 0.0,
            sub_scroll: 0.0,
            sub_max_scroll: 0.0,
            subtab_row: RectF::default(),
            over_subtabs: false,
            sub_chips: Vec::new(),
            sub_chip_area: RectF::default(),
            sub_drag: None,
            official_image: None,
            image_height: 0.0,
            image_body_h: 0.0,
            image_rect: None,
            splitter_rect: None,
            splitter_hover: false,
            image_drag: None,
            tips: IconTips::default(),
        }
    }
}

#[derive(Default)]
struct TrainTop {
    height: f32,
    chips: Vec<(usize, RectF)>,
    viewport: RectF,
    left: Option<RectF>,
    right: Option<RectF>,
    add: RectF,
    refresh: RectF,
    open: RectF,
    title: Option<RectF>,
}

/// Most room the body can give the map while the line state keeps its
/// minimum height above it.
fn image_height_limit(body_h: f32) -> f32 {
    (body_h - GAP - OFFICIAL_IMAGE_MIN_DETAIL_H).max(0.0)
}

/// A manually chosen map height inside the body's room. A body too short
/// for the usual minimum gets the whole remaining room instead.
fn clamp_image_height(requested: f32, body_h: f32) -> f32 {
    let max_h = image_height_limit(body_h);
    if max_h < OFFICIAL_IMAGE_MIN_H {
        max_h
    } else {
        requested.clamp(OFFICIAL_IMAGE_MIN_H, max_h)
    }
}

/// Dragging up (a smaller y) makes the map taller.
fn dragged_image_height(start_height: f32, start_y: f32, y: f32, body_h: f32) -> f32 {
    clamp_image_height(start_height + start_y - y, body_h)
}

/// The grab band across the gap between the line state and the map.
fn image_splitter_rect(body: RectF, image: RectF) -> RectF {
    let center_y = image.y - GAP / 2.0;
    RectF {
        x: body.x,
        y: center_y - IMAGE_SPLITTER_HIT_HALF_H,
        w: body.w,
        h: 2.0 * IMAGE_SPLITTER_HIT_HALF_H,
    }
}

impl TrainPanel {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn with_config(cfg: &crate::config::TrainCfg) -> Self {
        let mut panel = Self::default();
        let cfg = super::effective_config(cfg);
        panel.legacy_checked = true;
        panel.source = cfg.source;
        panel.refresh_minutes = cfg.refresh_minutes;
        panel.show_normal = cfg.show_normal;
        panel.show_official_image = cfg.show_official_image;
        panel.alert_abnormal = cfg.alert_abnormal;
        panel.alert_repeat_hours = cfg.repeat_hours();
        panel.image_height = cfg.image_height;
        panel.lines = line_entries(&cfg);
        let (state, failed) = crate::kept::load_checked(&alert_state_file());
        panel.alert_state = state;
        panel.alert_state_load_failed = failed;
        panel
    }

    fn save_alert_state(&self) {
        if !self.alert_state_load_failed {
            let _ = crate::kept::save(&alert_state_file(), &self.alert_state);
        }
    }

    fn note_report(&mut self, source: TrainSource, report: &TrainReport) {
        let before = self.alert_state.clone();
        let now_secs = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_secs() as i64)
            .unwrap_or(0);
        for entry in self.lines.iter().filter(|entry| entry.source == source) {
            let Some(line) = report.lines.iter().find(|line| line.line == entry.line) else {
                continue;
            };
            let signature = abnormal_signature(line);
            if self
                .alert_state
                .observe(
                    &entry.prefixed(),
                    &signature,
                    self.alert_abnormal,
                    now_secs,
                    self.alert_repeat_hours,
                )
            {
                let when = if line.status.trim().is_empty() {
                    i18n::text(key::TRAIN_DELAY).to_string()
                } else {
                    line.status.clone()
                };
                self.popups.push(PopupKind::Train {
                    title: entry.line.clone(),
                    when,
                    detail: line.detail.clone(),
                });
            }
        }
        if self.alert_state != before {
            self.save_alert_state();
        }
    }

    fn current(&self) -> Option<&LineEntry> {
        self.lines.get(self.selected)
    }

    fn current_source(&self) -> Option<TrainSource> {
        self.current().map(|entry| entry.source)
    }

    fn report_for(&self, source: TrainSource) -> Option<&TrainReport> {
        self.reports.get(&source)
    }

    fn follow(&mut self, ctx: &Ctx) {
        let mut cfg = ctx.cfg.train.clone();
        if !self.legacy_checked {
            self.legacy_checked = true;
            cfg = super::effective_config(&cfg);
        }
        self.source = cfg.source;
        self.refresh_minutes = cfg.refresh_minutes;
        self.show_normal = cfg.show_normal;
        self.show_official_image = cfg.show_official_image;
        self.alert_abnormal = cfg.alert_abnormal;
        self.alert_repeat_hours = cfg.repeat_hours();
        if self.image_drag.is_none() {
            self.image_height = cfg.image_height;
        }
        let previous = self.current().cloned();
        self.lines = line_entries(&cfg);
        if let Some(previous) = previous
            && let Some(i) = self.lines.iter().position(|entry| *entry == previous)
        {
            self.selected = i;
        }
        self.selected = self.selected.min(self.lines.len().saturating_sub(1));
    }

    fn ask(&mut self, ctx: &Ctx) {
        if self.pending > 0 {
            return;
        }
        self.pending = 2;
        self.last_ask = now_ms();
        let selected_jr: Vec<String> = self
            .lines
            .iter()
            .filter(|entry| entry.source == TrainSource::Jr)
            .map(|entry| entry.line.clone())
            .collect();
        super::fetch_all(ctx.tx.clone(), selected_jr);
    }

    /// Designated lines to show as subtabs. With `show_normal` off, a line
    /// the operator reports as normal waits in the picker instead.
    fn subtab_indices(&self) -> Vec<usize> {
        self.lines
            .iter()
            .enumerate()
            .filter(|(_, entry)| {
                if self.show_normal {
                    return true;
                }
                let Some(line) = self
                    .reports
                    .get(&entry.source)
                    .and_then(|report| report.lines.iter().find(|line| line.line == entry.line))
                else {
                    return true;
                };
                !line.normal
            })
            .map(|(i, _)| i)
            .collect()
    }

    /// The picker needs both operators' line lists.
    fn ensure_reports(&mut self, ctx: &Ctx) {
        if !self.reports.contains_key(&TrainSource::Jr)
            || !self.reports.contains_key(&TrainSource::Hankyu)
        {
            self.ask(ctx);
        }
    }

    fn save_lines(&self) {
        let lines: Vec<String> = self.lines.iter().map(LineEntry::prefixed).collect();
        if let Err(e) = save_key("train", "lines", &toml_array(&lines)) {
            crate::log::debug(&e);
        }
    }

    fn save_image_height(&self) {
        let value = format!("{:.1}", self.image_height);
        if let Err(e) = save_key("train", "image_height", &value) {
            crate::log::debug(&e);
        }
    }

    fn toggle_line(&mut self, source: TrainSource, line: &str) {
        if let Some(i) = self
            .lines
            .iter()
            .position(|entry| entry.source == source && entry.line == line)
        {
            let previous = self.current().cloned();
            self.lines.remove(i);
            if let Some(previous) = previous {
                if let Some(i) = self.lines.iter().position(|entry| *entry == previous) {
                    self.selected = i;
                } else {
                    self.selected = self.selected.min(self.lines.len().saturating_sub(1));
                }
            } else {
                self.selected = 0;
            }
        } else {
            self.lines.push(LineEntry {
                source,
                line: line.to_string(),
            });
            self.selected = self.lines.len() - 1;
        }
        self.save_lines();
    }

    fn move_line(&mut self, from: usize, delta: isize) {
        if from >= self.lines.len() {
            return;
        }
        let to = from as isize + delta;
        if to < 0 || to >= self.lines.len() as isize {
            return;
        }
        let entry = self.lines.remove(from);
        self.lines.insert(to as usize, entry);
        self.selected = to as usize;
        self.save_lines();
    }

    /// Designated lines first in their saved order, then every line the
    /// operators' latest reports offer.
    fn manage_entries(&self) -> Vec<LineEntry> {
        let mut out = self.lines.clone();
        for source in [TrainSource::Jr, TrainSource::Hankyu] {
            let Some(report) = self.reports.get(&source) else {
                continue;
            };
            for line in &report.lines {
                let entry = LineEntry {
                    source,
                    line: line.line.clone(),
                };
                if !out.contains(&entry) {
                    out.push(entry);
                }
            }
        }
        out
    }

    fn open_url(url: &str) {
        use windows::Win32::UI::Shell::ShellExecuteW;
        use windows::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;
        use windows::core::{HSTRING, w};
        unsafe {
            ShellExecuteW(None, w!("open"), &HSTRING::from(url), None, None, SW_SHOWNORMAL);
        }
    }

    fn style(size: f32, weight: u16, color: Rgba) -> TextStyle {
        TextStyle {
            size,
            weight,
            color,
            ..TextStyle::default()
        }
    }

    fn faint(c: Rgba, a: u8) -> Rgba {
        Rgba(c.0, c.1, c.2, a)
    }

    fn category_color(category: Category, theme: &crate::config::Theme) -> Rgba {
        match category {
            Category::Normal => theme.subtext,
            Category::Delay if theme.is_light() => Rgba(0x8A, 0x5A, 0x00, 0xFF),
            Category::Delay => Rgba(0xFF, 0xC0, 0x5A, 0xFF),
            Category::Suspended if theme.is_light() => Rgba(0xB3, 0x26, 0x1E, 0xFF),
            Category::Suspended => Rgba(0xFF, 0x70, 0x70, 0xFF),
            Category::Notice => theme.accent,
        }
    }

    fn source_words(source: TrainSource) -> &'static str {
        match source {
            TrainSource::Jr => i18n::text(key::TRAIN_JR),
            TrainSource::Hankyu => i18n::text(key::TRAIN_HANKYU),
        }
    }

    fn source_short(source: TrainSource) -> &'static str {
        match source {
            TrainSource::Jr => i18n::text(key::TRAIN_JR_SHORT),
            TrainSource::Hankyu => i18n::text(key::TRAIN_HANKYU_SHORT),
        }
    }

    /// Subtabs name their operator too: both have a 神戸線.
    fn entry_label(entry: &LineEntry) -> String {
        format!("{} {}", Self::source_short(entry.source), entry.line)
    }

    fn category_words(category: Category) -> &'static str {
        match category {
            Category::Normal => i18n::text(key::TRAIN_NORMAL),
            Category::Delay => i18n::text(key::TRAIN_DELAY),
            Category::Suspended => i18n::text(key::TRAIN_SUSPENDED),
            Category::Notice => i18n::text(key::TRAIN_NOTICE),
        }
    }

    fn top_layout(&mut self, p: &Painter, w: f32) -> TrainTop {
        let mut out = TrainTop {
            height: TOP_H,
            ..TrainTop::default()
        };
        let mut right = w - 4.0;
        right -= 26.0;
        out.open = RectF {
            x: right,
            y: 2.0,
            w: 26.0,
            h: TOP_H - 4.0,
        };
        right -= 4.0 + 26.0;
        out.refresh = RectF {
            x: right,
            y: 2.0,
            w: 26.0,
            h: TOP_H - 4.0,
        };
        right -= 4.0 + 26.0;
        out.add = RectF {
            x: right,
            y: 2.0,
            w: 26.0,
            h: TOP_H - 4.0,
        };
        let controls_left = (right - 8.0).max(40.0);
        let indices = self.subtab_indices();
        if indices.is_empty() {
            out.title = Some(RectF {
                x: 4.0,
                y: 0.0,
                w: (controls_left - 8.0).max(0.0),
                h: TOP_H,
            });
            self.sub_scroll = 0.0;
            self.sub_max_scroll = 0.0;
            self.subtab_row = RectF::default();
            return out;
        }
        let chip_style = Self::style(11.5, 600, p.theme.text);
        let widths: Vec<f32> = indices
            .iter()
            .map(|&i| {
                let entry = &self.lines[i];
                tab_chip_width_for(p, &Self::entry_label(entry), &chip_style, 9.0, 0.0)
            })
            .collect();
        let total = widths.iter().sum::<f32>() + 4.0 * (widths.len().saturating_sub(1)) as f32;
        let full = RectF {
            x: 4.0,
            y: 0.0,
            w: (controls_left - 4.0).max(0.0),
            h: TOP_H,
        };
        let overflow = total > full.w;
        let viewport = if overflow {
            RectF {
                x: full.x + 24.0,
                w: (full.w - 48.0).max(0.0),
                ..full
            }
        } else {
            full
        };
        self.sub_max_scroll = (total - viewport.w).max(0.0);
        if let Some(selected) = indices.iter().position(|&i| i == self.selected) {
            let start = widths[..selected].iter().sum::<f32>() + 4.0 * selected as f32;
            let end = start + widths[selected];
            if start < self.sub_scroll {
                self.sub_scroll = start;
            }
            if end > self.sub_scroll + viewport.w {
                self.sub_scroll = end - viewport.w;
            }
        }
        self.sub_scroll = self.sub_scroll.clamp(0.0, self.sub_max_scroll);
        let mut x = viewport.x - self.sub_scroll;
        for (i, width) in widths.iter().enumerate() {
            out.chips.push((
                indices[i],
                RectF {
                    x,
                    y: 2.0,
                    w: *width,
                    h: TOP_H - 4.0,
                },
            ));
            x += width + 4.0;
        }
        out.viewport = viewport;
        if overflow {
            out.left = Some(RectF {
                x: full.x,
                y: 2.0,
                w: 20.0,
                h: TOP_H - 4.0,
            });
            out.right = Some(RectF {
                x: full.x + full.w - 20.0,
                y: 2.0,
                w: 20.0,
                h: TOP_H - 4.0,
            });
        }
        self.subtab_row = full;
        out
    }

    /// The line a drop at `(x, y)` would put the dragged chip at, or `None`
    /// outside the visible chip strip.
    fn sub_drop_index_at(&self, x: f32, y: f32) -> Option<usize> {
        if !self.sub_chip_area.contains(x, y) {
            return None;
        }
        let rects: Vec<RectF> = self.sub_chips.iter().map(|(_, rect)| *rect).collect();
        let at = reorder::nearest_slot(&rects, x, y, true)?;
        self.sub_chips.get(at).map(|(index, _)| *index)
    }

    fn draw_top(&mut self, p: &mut Painter, r: RectF, hits: &mut Vec<HitRegion>, layout: &TrainTop) {
        self.sub_chips.clear();
        let theme = p.theme.clone();
        p.round_rect(r, 10.0, Self::faint(theme.text, 0x10));
        if let Some(title) = layout.title {
            p.text(
                i18n::text(key::TRAIN_TITLE),
                RectF {
                    x: r.x + title.x,
                    y: r.y + title.y,
                    w: title.w,
                    h: title.h,
                },
                &TextStyle {
                    size: 13.0,
                    weight: 600,
                    color: theme.text,
                    ellipsis: true,
                    ..TextStyle::default()
                },
            );
        }
        let viewport = RectF {
            x: r.x + layout.viewport.x,
            y: r.y + layout.viewport.y,
            w: layout.viewport.w,
            h: layout.viewport.h,
        };
        self.sub_chip_area = viewport;
        p.push_clip(viewport);
        for (i, chip) in &layout.chips {
            let Some(entry) = self.lines.get(*i) else {
                continue;
            };
            let selected = *i == self.selected;
            let rect = RectF {
                x: r.x + chip.x,
                y: r.y + chip.y,
                w: chip.w,
                h: chip.h,
            };
            let x = rect.x.max(viewport.x);
            let right = (rect.x + rect.w).min(viewport.x + viewport.w);
            if right <= x {
                continue;
            }
            let hit = RectF {
                x,
                w: right - x,
                ..rect
            };
            let dragged = self
                .sub_drag
                .is_some_and(|drag| drag.moved && drag.from == *i);
            let mut color = if selected { theme.accent } else { theme.text };
            if dragged {
                color = Self::faint(color, 0x38);
            }
            let chip_style = TextStyle {
                size: 11.5,
                weight: 600,
                color,
                align: Align::Center,
                ..TextStyle::default()
            };
            p.round_rect(
                rect,
                rect.h / 2.0,
                Self::faint(
                    if selected { theme.accent } else { theme.text },
                    if dragged {
                        0x08
                    } else if selected {
                        0x38
                    } else {
                        0x10
                    },
                ),
            );
            draw_label_button(p, rect, &Self::entry_label(entry), &chip_style);
            self.sub_chips.push((*i, hit));
            hits.push(HitRegion {
                rect: hit,
                action: Action::Train(TrainAction::SelectLine(*i)),
                drag: false,
            });
        }
        p.pop_clip();
        if let Some(drag) = self.sub_drag.filter(|drag| drag.moved) {
            if let Some(to) = drag.to.filter(|to| *to != drag.from)
                && let Some((_, target)) = self
                    .sub_chips
                    .iter()
                    .find(|(index, _)| *index == to)
            {
                let x = if to > drag.from {
                    target.x + target.w + 2.0
                } else {
                    target.x - 2.0
                };
                p.push_clip(viewport);
                reorder::draw_insert_line_v(p, x, target.y, target.h, theme.accent);
                p.pop_clip();
            }
            if let Some(entry) = self.lines.get(drag.from) {
                let ghost = RectF {
                    x: drag.x - drag.grab.0,
                    y: drag.y - drag.grab.1,
                    w: drag.size.0,
                    h: drag.size.1,
                };
                reorder::draw_ghost_box(p, ghost, ghost.h / 2.0, &theme);
                draw_label_button(
                    p,
                    ghost,
                    &Self::entry_label(entry),
                    &TextStyle {
                        size: 11.5,
                        weight: 600,
                        color: Self::faint(theme.text, 0xC0),
                        align: Align::Center,
                        ..TextStyle::default()
                    },
                );
            }
        }
        if let Some(left) = layout.left {
            let rect = RectF {
                x: r.x + left.x,
                y: r.y + left.y,
                w: left.w,
                h: left.h,
            };
            p.round_rect(rect, rect.h / 2.0, Self::faint(theme.text, 0x10));
            p.icon(GLYPH_BACK, rect, 10.0, theme.subtext);
            hits.push(HitRegion {
                rect,
                action: Action::Train(TrainAction::ScrollLines(-1)),
                drag: false,
            });
            self.tips.push(rect, TrainTip::PreviousLines);
        }
        if let Some(right) = layout.right {
            let rect = RectF {
                x: r.x + right.x,
                y: r.y + right.y,
                w: right.w,
                h: right.h,
            };
            p.round_rect(rect, rect.h / 2.0, Self::faint(theme.text, 0x10));
            p.icon(GLYPH_FORWARD, rect, 10.0, theme.subtext);
            hits.push(HitRegion {
                rect,
                action: Action::Train(TrainAction::ScrollLines(1)),
                drag: false,
            });
            self.tips.push(rect, TrainTip::NextLines);
        }
        let add = RectF {
            x: r.x + layout.add.x,
            y: r.y + layout.add.y,
            w: layout.add.w,
            h: layout.add.h,
        };
        p.round_rect(
            add,
            add.h / 2.0,
            Self::faint(if self.managing { theme.accent } else { theme.text }, if self.managing { 0x38 } else { 0x10 }),
        );
        p.icon(
            GLYPH_ADD,
            add,
            11.0,
            if self.managing { theme.accent } else { theme.subtext },
        );
        hits.push(HitRegion {
            rect: add,
            action: Action::Train(TrainAction::Manage),
            drag: false,
        });
        self.tips.push(add, TrainTip::ManageLines);
        let refresh = RectF {
            x: r.x + layout.refresh.x,
            y: r.y + layout.refresh.y,
            w: layout.refresh.w,
            h: layout.refresh.h,
        };
        p.round_rect(refresh, refresh.h / 2.0, Self::faint(theme.text, 0x10));
        p.icon(GLYPH_REFRESH, refresh, 11.0, theme.subtext);
        hits.push(HitRegion {
            rect: refresh,
            action: Action::Train(TrainAction::Refresh),
            drag: false,
        });
        self.tips.push(refresh, TrainTip::Refresh);
        let open = RectF {
            x: r.x + layout.open.x,
            y: r.y + layout.open.y,
            w: layout.open.w,
            h: layout.open.h,
        };
        p.round_rect(open, open.h / 2.0, Self::faint(theme.text, 0x10));
        p.icon(GLYPH_OPEN, open, 11.0, theme.subtext);
        hits.push(HitRegion {
            rect: open,
            action: Action::Train(TrainAction::OpenOfficial),
            drag: false,
        });
        self.tips.push(open, TrainTip::OpenPage);
    }

    fn draw_auth_banner(
        &self,
        p: &mut Painter,
        r: RectF,
        hits: &mut Vec<HitRegion>,
        source: TrainSource,
    ) {
        let theme = p.theme.clone();
        p.round_rect(r, 8.0, Self::faint(theme.accent, 0x30));
        let text = if self.retry_at.is_some() {
            i18n::text(key::AUTH_RETRYING)
        } else {
            i18n::text(key::AUTH_REQUIRED)
        };
        p.text(
            text,
            RectF {
                x: r.x + 10.0,
                w: (r.w - 128.0).max(0.0),
                ..r
            },
            &TextStyle {
                size: 11.0,
                weight: 600,
                color: theme.text,
                ellipsis: true,
                ..TextStyle::default()
            },
        );
        let label = i18n::text(key::AUTH_OPEN_SITE);
        let style = TextStyle {
            size: 10.5,
            weight: 600,
            color: theme.text,
            align: Align::Center,
            ..TextStyle::default()
        };
        let w = label_button_width_for(p, label, &style, 8.0, false);
        let button = RectF {
            x: r.x + r.w - 8.0 - w,
            y: r.y + 3.0,
            w,
            h: (r.h - 6.0).max(0.0),
        };
        p.round_rect(button, button.h / 2.0, Self::faint(theme.accent, 0x50));
        draw_label_button(p, button, label, &style);
        hits.push(HitRegion {
            rect: button,
            action: Action::Train(TrainAction::OpenAuth(source)),
            drag: false,
        });
    }

    fn draw_status(&self, p: &mut Painter, r: RectF, source: TrainSource) {
        let theme = p.theme.clone();
        let text = if self.pending > 0 {
            i18n::text(key::TRAIN_LOADING)
        } else {
            match self.troubles.get(&source) {
                Some(TrainTrouble::AuthRequired) => i18n::text(key::AUTH_REQUIRED),
                Some(TrainTrouble::Offline) => i18n::text(key::TRAIN_OFFLINE),
                None => i18n::text(key::TRAIN_NO_DATA),
            }
        };
        p.text(
            text,
            r,
            &TextStyle {
                align: Align::Center,
                ..Self::style(12.0, 400, theme.subtext)
            },
        );
    }

    /// Decodes the route map kept for the JR report, once per URL. Missing
    /// or undecodable bytes simply leave the section out.
    fn load_official_image(&mut self, dev: &RenderDevice) {
        if !self.show_official_image {
            self.official_image = None;
            return;
        }
        let url = self
            .reports
            .get(&TrainSource::Jr)
            .map(|report| report.image_url.clone())
            .unwrap_or_default();
        if url.is_empty() {
            self.official_image = None;
            return;
        }
        if self.official_image.as_ref().is_some_and(|image| image.url == url) {
            return;
        }
        self.official_image = None;
        let Some(bytes) = super::cached_official_image(&url) else {
            return;
        };
        let Ok((bitmap, width, height)) =
            crate::render::image::decode_bitmap(dev, &bytes, OFFICIAL_IMAGE_MAX_PX)
        else {
            return;
        };
        self.official_image = Some(OfficialImage {
            url,
            bitmap,
            width: width as f32,
            height: height as f32,
        });
    }

    /// The bordered section at the bottom of the line detail. A saved height
    /// wins; otherwise it is the width's aspect height, capped so the line
    /// state keeps its room.
    fn official_image_rect(&self, area: RectF, body: RectF) -> Option<RectF> {
        if !self.show_official_image {
            return None;
        }
        let image = self.official_image.as_ref()?;
        if image.width <= 0.0 || image.height <= 0.0 {
            return None;
        }
        let manual = self.image_height > 0.0;
        let max_h = if manual {
            image_height_limit(body.h)
        } else {
            let room = (body.h - OFFICIAL_IMAGE_MIN_DETAIL_H - GAP).max(0.0);
            (area.h * OFFICIAL_IMAGE_MAX_FRACTION).min(room)
        };
        if max_h < 40.0 || body.w < 40.0 {
            return None;
        }
        let h = if manual {
            clamp_image_height(self.image_height, body.h)
        } else {
            (body.w * image.height / image.width).min(max_h)
        };
        if h < 24.0 {
            return None;
        }
        Some(RectF {
            x: body.x,
            y: body.y + body.h - h,
            w: body.w,
            h,
        })
    }

    fn draw_official_image(&self, p: &mut Painter, r: RectF, hits: &mut Vec<HitRegion>) {
        let Some(image) = self.official_image.as_ref() else {
            return;
        };
        let theme = p.theme.clone();
        p.round_rect(r, 8.0, Self::faint(theme.text, 0x08));
        let inner = RectF {
            x: r.x + OFFICIAL_IMAGE_PAD,
            y: r.y + OFFICIAL_IMAGE_PAD,
            w: (r.w - 2.0 * OFFICIAL_IMAGE_PAD).max(0.0),
            h: (r.h - 2.0 * OFFICIAL_IMAGE_PAD).max(0.0),
        };
        if inner.w > 0.0 && inner.h > 0.0 {
            let scale = (inner.w / image.width).min(inner.h / image.height);
            let (w, h) = (image.width * scale, image.height * scale);
            p.scaled_image(
                &image.bitmap,
                RectF {
                    x: inner.x + (inner.w - w) / 2.0,
                    y: inner.y + (inner.h - h) / 2.0,
                    w,
                    h,
                },
            );
        }
        p.round_rect_stroke(r, 8.0, 1.0, Self::faint(theme.text, 0x30));
        hits.push(HitRegion {
            rect: r,
            action: Action::Train(TrainAction::OpenOfficial),
            drag: false,
        });
    }

    /// The short rounded grip in the middle of the splitter's grab band.
    fn draw_image_splitter(&self, p: &mut Painter, split: RectF) {
        let theme = p.theme.clone();
        let active = self.splitter_hover || self.image_drag.is_some();
        let color = if active {
            Self::faint(theme.accent, 0xD0)
        } else {
            Self::faint(theme.subtext, 0x50)
        };
        let grip = RectF {
            x: split.x + (split.w - IMAGE_SPLITTER_GRIP_W) / 2.0,
            y: split.y + (split.h - IMAGE_SPLITTER_GRIP_H) / 2.0,
            w: IMAGE_SPLITTER_GRIP_W,
            h: IMAGE_SPLITTER_GRIP_H,
        };
        p.round_rect(grip, IMAGE_SPLITTER_GRIP_H / 2.0, color);
    }

    fn draw_line_detail(
        &self,
        p: &mut Painter,
        r: RectF,
        entry: &LineEntry,
        report: &TrainReport,
    ) {
        let theme = p.theme.clone();
        let mut updated = format!(
            "{} · {} {}",
            Self::source_words(report.source),
            i18n::text(key::TRAIN_UPDATED),
            report.updated
        );
        if !report.page_updated.is_empty() {
            updated.push_str(&format!(" ({})", report.page_updated));
        }
        if report.cached {
            updated.push_str(&format!(" · {}", i18n::text(key::TRAIN_CACHED)));
        }
        p.text(&updated, RectF { h: 16.0, ..r }, &Self::style(10.5, 400, theme.subtext));
        let Some(line) = report.lines.iter().find(|line| line.line == entry.line) else {
            p.text(
                i18n::text(key::TRAIN_NO_DATA),
                RectF {
                    y: r.y + 24.0,
                    h: (r.h - 24.0).max(0.0),
                    ..r
                },
                &TextStyle {
                    align: Align::Center,
                    ..Self::style(12.0, 400, theme.subtext)
                },
            );
            return;
        };
        let color = Self::category_color(line.category, &theme);
        p.text(
            &line.line,
            RectF {
                x: r.x + 4.0,
                y: r.y + 24.0,
                w: (r.w - 8.0).max(0.0),
                h: 26.0,
            },
            &Self::style(18.0, 600, theme.text),
        );
        let status = if line.normal {
            Self::category_words(Category::Normal).to_string()
        } else if line.status.trim().is_empty() {
            Self::category_words(line.category).to_string()
        } else {
            line.status.clone()
        };
        let status_style = TextStyle {
            size: 13.0,
            weight: 600,
            color,
            ellipsis: false,
            ..TextStyle::default()
        };
        let status_w = (r.w - 12.0).max(1.0);
        let (_, status_h) = p.wrapped_size(&status, status_w, &status_style);
        p.text(
            &status,
            RectF {
                x: r.x + 6.0,
                y: r.y + 56.0,
                w: status_w,
                h: status_h + 2.0,
            },
            &status_style,
        );
        if !line.detail.trim().is_empty() {
            let detail_style = TextStyle {
                size: 12.0,
                weight: 400,
                color: theme.text,
                ellipsis: false,
                ..TextStyle::default()
            };
            let (_, detail_h) = p.wrapped_size(&line.detail, status_w, &detail_style);
            p.text(
                &line.detail,
                RectF {
                    x: r.x + 6.0,
                    y: r.y + 56.0 + status_h + 10.0,
                    w: status_w,
                    h: detail_h + 2.0,
                },
                &detail_style,
            );
        }
    }

    fn draw_empty(&self, p: &mut Painter, r: RectF, hits: &mut Vec<HitRegion>) {
        let theme = p.theme.clone();
        let mid = |size, weight, color| TextStyle {
            align: Align::Center,
            ..Self::style(size, weight, color)
        };
        p.text(
            i18n::text(key::TRAIN_NO_LINES),
            RectF {
                y: r.y + 18.0,
                h: 24.0,
                ..r
            },
            &mid(15.0, 600, theme.text),
        );
        let hint_style = TextStyle {
            align: Align::Center,
            ellipsis: false,
            ..Self::style(12.0, 400, theme.subtext)
        };
        let hint_w = (r.w - 48.0).max(1.0);
        let (_, hint_h) = p.wrapped_size(i18n::text(key::TRAIN_NO_LINES_HINT), hint_w, &hint_style);
        p.text(
            i18n::text(key::TRAIN_NO_LINES_HINT),
            RectF {
                x: r.x + 24.0,
                y: r.y + 50.0,
                w: hint_w,
                h: hint_h + 2.0,
            },
            &hint_style,
        );
        let label = i18n::text(key::TRAIN_ADD_LINES);
        let label_style = TextStyle {
            color: theme.accent,
            align: Align::Center,
            ..Self::style(12.5, 600, theme.accent)
        };
        let w = label_button_width_for(p, label, &label_style, 14.0, false)
            .min((r.w - 32.0).max(0.0));
        let button = RectF {
            x: r.x + (r.w - w) / 2.0,
            y: (r.y + 50.0 + hint_h + 14.0).min((r.y + r.h - 36.0).max(r.y)),
            w,
            h: 32.0,
        };
        p.round_rect(button, button.h / 2.0, Self::faint(theme.accent, 0x38));
        draw_label_button(p, button, label, &label_style);
        hits.push(HitRegion {
            rect: button,
            action: Action::Train(TrainAction::Manage),
            drag: false,
        });
    }

    fn draw_manage(&mut self, p: &mut Painter, r: RectF, hits: &mut Vec<HitRegion>) {
        let theme = p.theme.clone();
        let title_style = Self::style(14.0, 600, theme.text);
        p.text(
            i18n::text(key::TRAIN_MANAGE_LINES),
            RectF {
                x: r.x + 4.0,
                y: r.y,
                w: (r.w - 100.0).max(0.0),
                h: 24.0,
            },
            &title_style,
        );
        let done_label = i18n::text(key::TRAIN_DONE);
        let done_style = TextStyle {
            size: 11.5,
            weight: 600,
            color: theme.accent,
            align: Align::Center,
            ..TextStyle::default()
        };
        let done_w = label_button_width_for(p, done_label, &done_style, 10.0, false);
        let done = RectF {
            x: r.x + r.w - done_w - 4.0,
            y: r.y,
            w: done_w,
            h: 24.0,
        };
        p.round_rect(done, done.h / 2.0, Self::faint(theme.accent, 0x28));
        draw_label_button(p, done, done_label, &done_style);
        hits.push(HitRegion {
            rect: done,
            action: Action::Train(TrainAction::Manage),
            drag: false,
        });
        let hint_style = TextStyle {
            size: 10.5,
            weight: 400,
            color: theme.subtext,
            ellipsis: false,
            ..TextStyle::default()
        };
        let hint_w = (r.w - 8.0).max(1.0);
        let (_, hint_h) = p.wrapped_size(i18n::text(key::TRAIN_ORDER_HINT), hint_w, &hint_style);
        p.text(
            i18n::text(key::TRAIN_ORDER_HINT),
            RectF {
                x: r.x + 4.0,
                y: r.y + 28.0,
                w: hint_w,
                h: hint_h + 2.0,
            },
            &hint_style,
        );
        let list = RectF {
            x: r.x,
            y: r.y + 28.0 + hint_h + 8.0,
            w: r.w,
            h: (r.h - 28.0 - hint_h - 8.0).max(0.0),
        };
        let entries = self.manage_entries();
        if entries.is_empty() {
            let text = if self.pending > 0 {
                i18n::text(key::TRAIN_LOADING)
            } else {
                i18n::text(key::TRAIN_NO_DATA)
            };
            p.text(
                text,
                list,
                &TextStyle {
                    align: Align::Center,
                    ..Self::style(12.0, 400, theme.subtext)
                },
            );
            self.max_scroll = 0.0;
            return;
        }
        let content_h = entries.len() as f32 * MANAGE_ROW_H;
        self.max_scroll = (content_h - list.h).max(0.0);
        self.scroll = self.scroll.clamp(0.0, self.max_scroll);
        p.push_clip(list);
        for (i, entry) in entries.iter().enumerate() {
            let y = list.y + i as f32 * MANAGE_ROW_H - self.scroll;
            if y + MANAGE_ROW_H < list.y || y > list.y + list.h {
                continue;
            }
            let row = RectF {
                x: list.x,
                y,
                w: list.w,
                h: MANAGE_ROW_H,
            };
            let designated = i < self.lines.len();
            if designated && i == self.selected {
                p.round_rect(row, 6.0, Self::faint(theme.accent, 0x20));
            }
            let action = if designated {
                TrainAction::SelectLine(i)
            } else {
                TrainAction::ToggleLine(entry.source, entry.line.clone())
            };
            hits.push(HitRegion {
                rect: row,
                action: Action::Train(action),
                drag: false,
            });
            let toggle = RectF {
                x: row.x + 2.0,
                y: row.y + 5.0,
                w: 20.0,
                h: 20.0,
            };
            p.round_rect(
                toggle,
                5.0,
                Self::faint(
                    if designated { theme.accent } else { theme.text },
                    if designated { 0x50 } else { 0x18 },
                ),
            );
            if designated {
                p.icon(GLYPH_CHECK, toggle, 10.0, theme.accent);
            }
            hits.push(HitRegion {
                rect: toggle,
                action: Action::Train(TrainAction::ToggleLine(
                    entry.source,
                    entry.line.clone(),
                )),
                drag: false,
            });
            self.tips.push(
                toggle,
                if designated {
                    TrainTip::HideLine
                } else {
                    TrainTip::ShowLine
                },
            );
            let mut right = row.x + row.w - 4.0;
            if designated {
                right -= 24.0;
                let down = RectF {
                    x: right,
                    y: row.y + 3.0,
                    w: 24.0,
                    h: 24.0,
                };
                p.icon(GLYPH_DOWN, down, 11.0, theme.subtext);
                hits.push(HitRegion {
                    rect: down,
                    action: Action::Train(TrainAction::MoveLine(i, 1)),
                    drag: false,
                });
                self.tips.push(down, TrainTip::MoveDown);
                right -= 26.0;
                let up = RectF {
                    x: right,
                    y: row.y + 3.0,
                    w: 24.0,
                    h: 24.0,
                };
                p.icon(GLYPH_UP, up, 11.0, theme.subtext);
                hits.push(HitRegion {
                    rect: up,
                    action: Action::Train(TrainAction::MoveLine(i, -1)),
                    drag: false,
                });
                self.tips.push(up, TrainTip::MoveUp);
            }
            let source_style = TextStyle {
                size: 10.5,
                weight: 400,
                color: theme.subtext,
                align: Align::Right,
                ..TextStyle::default()
            };
            let source_w = p
                .text_width(Self::source_short(entry.source), &source_style)
                .min(110.0);
            let label_right = (right - source_w - 8.0).max(row.x + 30.0);
            p.text(
                &entry.line,
                RectF {
                    x: row.x + 30.0,
                    y: row.y,
                    w: (label_right - row.x - 30.0).max(0.0),
                    h: row.h,
                },
                &TextStyle {
                    size: 12.0,
                    weight: if designated { 600 } else { 400 },
                    color: theme.text,
                    ellipsis: true,
                    ..TextStyle::default()
                },
            );
            p.text(
                Self::source_short(entry.source),
                RectF {
                    x: label_right,
                    y: row.y,
                    w: source_w,
                    h: row.h,
                },
                &source_style,
            );
        }
        p.pop_clip();
        if self.max_scroll > 0.0 {
            let track = RectF {
                x: list.x + list.w - 3.0,
                w: 3.0,
                ..list
            };
            p.round_rect(track, 1.5, Self::faint(theme.text, 0x10));
            let thumb_h = (list.h * list.h / content_h).max(20.0);
            let thumb_y = list.y + (list.h - thumb_h) * (self.scroll / self.max_scroll);
            p.round_rect(
                RectF {
                    y: thumb_y,
                    h: thumb_h,
                    ..track
                },
                1.5,
                Self::faint(theme.text, 0x40),
            );
        }
    }
}

impl Panel for TrainPanel {
    fn id(&self) -> PanelId {
        PanelId::Train
    }

    fn on_open(&mut self, ctx: &mut Ctx) {
        self.open = true;
        self.follow(ctx);
        self.load_official_image(ctx.dev);
        let interval = u64::from(self.refresh_minutes) * 60_000;
        if self.last_ask == 0 || interval == 0 || now_ms().saturating_sub(self.last_ask) >= interval {
            self.ask(ctx);
        }
    }

    fn on_close(&mut self, _ctx: &mut Ctx) {
        self.open = false;
        self.sub_drag = None;
        self.managing = false;
        if let Some(drag) = self.image_drag.take() {
            if drag.current_height != drag.start_height {
                self.image_height = drag.current_height;
                self.save_image_height();
            } else {
                self.image_height = drag.start_value;
            }
        }
        self.image_rect = None;
        self.splitter_rect = None;
        self.splitter_hover = false;
        self.over_subtabs = false;
    }

    fn draw(&mut self, p: &mut Painter, area: RectF, hits: &mut Vec<HitRegion>) {
        self.tips.clear();
        self.max_scroll = 0.0;
        self.image_rect = None;
        self.splitter_rect = None;
        let layout = self.top_layout(p, area.w);
        let top = RectF {
            h: layout.height,
            ..area
        };
        self.draw_top(p, top, hits, &layout);
        let mut body = RectF {
            y: area.y + layout.height + GAP,
            h: (area.h - layout.height - GAP).max(0.0),
            ..area
        };
        if self.managing {
            let auth_source = [TrainSource::Jr, TrainSource::Hankyu]
                .into_iter()
                .find(|source| {
                    self.report_for(*source).is_some_and(|r| r.auth_required)
                        || self.troubles.get(source) == Some(&TrainTrouble::AuthRequired)
                });
            if let Some(source) = auth_source {
                self.draw_auth_banner(p, RectF { h: BANNER_H, ..body }, hits, source);
                body.y += BANNER_H + 6.0;
                body.h = (body.h - BANNER_H - 6.0).max(0.0);
            }
            self.draw_manage(p, body, hits);
            self.splitter_hover = false;
            return;
        }
        if self.lines.is_empty() {
            self.draw_empty(p, body, hits);
            self.splitter_hover = false;
            return;
        }
        let entry = self.lines[self.selected.min(self.lines.len() - 1)].clone();
        let report = self.report_for(entry.source).cloned();
        let needs_auth = report.as_ref().is_some_and(|r| r.auth_required)
            || (report.is_none()
                && self.troubles.get(&entry.source) == Some(&TrainTrouble::AuthRequired));
        if needs_auth {
            self.draw_auth_banner(p, RectF { h: BANNER_H, ..body }, hits, entry.source);
            body.y += BANNER_H + 6.0;
            body.h = (body.h - BANNER_H - 6.0).max(0.0);
        }
        let image_rect = if entry.source == TrainSource::Jr && report.is_some() {
            self.official_image_rect(area, body)
        } else {
            None
        };
        self.image_rect = image_rect;
        if let Some(r) = image_rect {
            self.image_body_h = body.h;
            self.splitter_rect = Some(image_splitter_rect(body, r));
        } else {
            self.splitter_hover = false;
        }
        let detail = match image_rect {
            Some(r) => RectF {
                h: (body.h - r.h - GAP).max(0.0),
                ..body
            },
            None => body,
        };
        let clip = image_rect.is_some();
        if clip {
            p.push_clip(detail);
        }
        match report {
            Some(report) => self.draw_line_detail(p, detail, &entry, &report),
            None => self.draw_status(p, detail, entry.source),
        }
        if clip {
            p.pop_clip();
        }
        if let Some(r) = image_rect {
            self.draw_official_image(p, r, hits);
            if let Some(split) = self.splitter_rect {
                self.draw_image_splitter(p, split);
            }
        }
    }

    fn on_action(&mut self, a: &Action, ctx: &mut Ctx) -> bool {
        let Action::Train(a) = a else {
            return false;
        };
        match a {
            TrainAction::SelectLine(i) => {
                if *i < self.lines.len() {
                    self.selected = *i;
                    self.scroll = 0.0;
                }
            }
            TrainAction::Manage => {
                self.managing = !self.managing;
                self.scroll = 0.0;
                if self.managing {
                    self.ensure_reports(ctx);
                }
            }
            TrainAction::ToggleLine(source, line) => self.toggle_line(*source, line),
            TrainAction::MoveLine(i, delta) => self.move_line(*i, *delta),
            TrainAction::ScrollLines(direction) => {
                self.sub_scroll = (self.sub_scroll + *direction as f32 * 120.0)
                    .clamp(0.0, self.sub_max_scroll);
            }
            TrainAction::Refresh => self.ask(ctx),
            TrainAction::OpenOfficial => {
                Self::open_url(source_url(self.current_source().unwrap_or(self.source)))
            }
            TrainAction::OpenAuth(source) => {
                let url = self
                    .report_for(*source)
                    .map(|r| r.auth_url.clone())
                    .filter(|u| !u.is_empty())
                    .unwrap_or_else(|| source_url(*source).to_string());
                Self::open_url(&url);
                self.retry_at = Some(now_ms() + 5_000);
            }
        }
        true
    }

    fn on_event(&mut self, e: &AppEvent, ctx: &mut Ctx) -> bool {
        match e {
            AppEvent::Train { source, answer } => {
                self.pending = self.pending.saturating_sub(1);
                match answer {
                    Ok(report) => {
                        self.note_report(*source, report);
                        self.reports.insert(*source, report.clone());
                        self.troubles.remove(source);
                    }
                    Err(trouble) => {
                        self.troubles.insert(*source, *trouble);
                    }
                }
                if *source == TrainSource::Jr && self.open {
                    self.load_official_image(ctx.dev);
                }
                self.managing || self.current_source() == Some(*source)
            }
            AppEvent::TimerTick => {
                if !self.open && !self.alert_abnormal {
                    return false;
                }
                if let Some(at) = self.retry_at {
                    if now_ms() >= at {
                        self.retry_at = None;
                        self.ask(ctx);
                        return true;
                    }
                }
                let interval = u64::from(self.refresh_minutes) * 60_000;
                if interval > 0 && now_ms().saturating_sub(self.last_ask) >= interval {
                    self.ask(ctx);
                    return true;
                }
                false
            }
            AppEvent::ConfigChanged => {
                self.follow(ctx);
                if self.open {
                    self.load_official_image(ctx.dev);
                }
                self.open
            }
            _ => false,
        }
    }

    fn on_press(&mut self, x: f32, y: f32, _ctx: &mut Ctx) -> bool {
        if let Some(&(index, rect)) = self
            .sub_chips
            .iter()
            .find(|(_, rect)| rect.contains(x, y))
        {
            self.sub_drag = Some(ReorderDrag::new(index, x, y, rect));
            return true;
        }
        if !self.splitter_rect.is_some_and(|r| r.contains(x, y)) {
            return false;
        }
        let Some(image) = self.image_rect else {
            return false;
        };
        self.image_drag = Some(ImageHeightDrag {
            start_y: y,
            start_height: image.h,
            current_height: image.h,
            body_h: self.image_body_h,
            start_value: self.image_height,
        });
        true
    }

    fn on_press_move(&mut self, x: f32, y: f32) {
        if self.sub_drag.is_some() {
            let to = self.sub_drop_index_at(x, y);
            if let Some(drag) = self.sub_drag.as_mut() {
                drag.follow(x, y, to);
            }
            return;
        }
        let Some(drag) = self.image_drag.as_mut() else {
            return;
        };
        drag.current_height =
            dragged_image_height(drag.start_height, drag.start_y, y, drag.body_h);
        self.image_height = drag.current_height;
    }

    fn on_press_end(&mut self, x: f32, y: f32, _ctx: &mut Ctx) -> bool {
        if let Some(drag) = self.sub_drag.take() {
            if !drag.moved {
                if let Some(&(index, _)) = self
                    .sub_chips
                    .iter()
                    .find(|(_, rect)| rect.contains(x, y))
                {
                    self.selected = index;
                    self.scroll = 0.0;
                }
                return true;
            }
            if let Some(to) = self.sub_drop_index_at(x, y)
                && reorder::move_element(&mut self.lines, drag.from, to)
            {
                self.selected = reorder::selected_after_move(
                    self.selected,
                    drag.from,
                    to,
                    self.lines.len(),
                );
                self.save_lines();
            }
            return true;
        }
        let Some(drag) = self.image_drag.take() else {
            return false;
        };
        let height = dragged_image_height(drag.start_height, drag.start_y, y, drag.body_h);
        if height != drag.start_height {
            self.image_height = height;
            self.save_image_height();
            return true;
        }
        // No change means no save; keep automatic sizing automatic.
        let redraw = self.image_height != drag.start_value;
        self.image_height = drag.start_value;
        redraw
    }

    fn on_hover(&mut self, x: f32, y: f32, _ctx: &mut Ctx) -> bool {
        let over_subtabs = self.subtab_row.contains(x, y);
        let over_splitter = self.splitter_rect.is_some_and(|r| r.contains(x, y));
        let changed = over_subtabs != self.over_subtabs || over_splitter != self.splitter_hover;
        self.over_subtabs = over_subtabs;
        self.splitter_hover = over_splitter;
        changed || self.tips.hover(x, y)
    }

    fn hover_tooltip(&self, p: &Painter, max_w: f32) -> Option<MeasuredTooltip> {
        if self.sub_drag.is_some() || self.image_drag.is_some() {
            return None;
        }
        measure_label(p, i18n::text(train_tip_key(self.tips.current()?)), max_w)
    }

    fn on_leave(&mut self) -> bool {
        let changed = self.over_subtabs || self.splitter_hover;
        self.over_subtabs = false;
        self.splitter_hover = false;
        changed || self.tips.leave()
    }
    fn on_key(&mut self, key: VIRTUAL_KEY, _ctx: &mut Ctx) -> bool {
        if key == VK_ESCAPE && self.sub_drag.take().is_some() {
            return true;
        }
        false
    }

    fn holds_open(&self) -> bool {
        self.sub_drag.is_some() || self.image_drag.is_some()
    }

    fn wants_vertical_resize_cursor(&self) -> bool {
        self.splitter_hover || self.image_drag.is_some()
    }

    fn on_wheel(&mut self, delta: i32) -> bool {
        if self.over_subtabs && self.sub_max_scroll > 0.0 {
            self.sub_scroll = (self.sub_scroll - delta as f32 / 120.0 * 80.0)
                .clamp(0.0, self.sub_max_scroll);
            return true;
        }
        if !self.managing || self.max_scroll <= 0.0 {
            return false;
        }
        self.scroll = (self.scroll - delta as f32 / 120.0 * MANAGE_ROW_H * 2.0)
            .clamp(0.0, self.max_scroll);
        true
    }

    fn background_tick_ms(&self) -> Option<u32> {
        if !self.open && !(self.alert_abnormal && !self.lines.is_empty()) {
            return None;
        }
        if self.retry_at.is_some() {
            return Some(1_000);
        }
        (self.refresh_minutes > 0).then_some(5_000)
    }

    fn take_popups(&mut self) -> Vec<PopupKind> {
        std::mem::take(&mut self.popups)
    }
}


#[cfg(test)]
mod tests {
    use super::{
        TrainAlertState, abnormal_signature, clamp_image_height, dragged_image_height,
    };
    use crate::i18n::key;

    #[test]
    fn dragged_map_height_is_clamped_and_grows_upwards() {
        // Body 400: the map may take 400 - 8 gap - 90 detail = 302 at most.
        assert_eq!(clamp_image_height(10.0, 400.0), 60.0);
        assert_eq!(clamp_image_height(180.0, 400.0), 180.0);
        assert_eq!(clamp_image_height(500.0, 400.0), 302.0);
        assert_eq!(dragged_image_height(180.0, 300.0, 260.0, 400.0), 220.0);
        assert_eq!(dragged_image_height(180.0, 300.0, 340.0, 400.0), 140.0);
        // A body too short for the usual minimum gives the map what remains.
        assert_eq!(clamp_image_height(180.0, 140.0), 42.0);
    }

    #[test]
    fn the_same_trouble_is_not_told_twice_inside_the_interval() {
        let mut state = TrainAlertState::default();
        let line = "jr:京都線";
        // No baseline yet: the first report never alerts.
        assert!(!state.observe(line, "", true, 0, 3));
        // Turning abnormal alerts once.
        assert!(state.observe(line, "遅延|強風", true, 0, 3));
        // The same trouble, and the same trouble reworded, stay quiet
        // at every refresh inside the 3-hour interval.
        assert!(!state.observe(line, "遅延|強風", true, 600, 3));
        assert!(!state.observe(line, "遅延|強風による列車の遅れ", true, 1200, 3));
        assert!(!state.observe(line, "遅延|強風による列車の遅れ", true, 3 * 3600 - 1, 3));
        // Once the interval has passed it is told once more.
        assert!(state.observe(line, "遅延|強風による列車の遅れ", true, 3 * 3600, 3));
        assert!(!state.observe(line, "遅延|強風による列車の遅れ", true, 3 * 3600 + 600, 3));
    }

    #[test]
    fn worse_trouble_breaks_through_and_never_means_never() {
        let mut state = TrainAlertState::default();
        let line = "jr:神戸線";
        assert!(!state.observe(line, "", true, 0, 0));
        assert!(state.observe(line, "遅延|", true, 0, 0));
        // 0 = never repeat the same trouble, however long it lasts.
        assert!(!state.observe(line, "遅延|", true, 24 * 3600, 0));
        // But getting worse is told at once.
        assert!(state.observe(line, "運転見合わせ|", true, 24 * 3600 + 600, 0));
        // Getting milder again is not.
        assert!(!state.observe(line, "遅延|", true, 24 * 3600 + 1200, 0));
    }

    #[test]
    fn returning_trouble_alerts_but_flapping_does_not() {
        let mut state = TrainAlertState::default();
        let line = "hankyu:京都線";
        assert!(!state.observe(line, "", true, 0, 3));
        assert!(state.observe(line, "遅延|", true, 0, 3));
        // Normal, then abnormal again ten minutes later: one bout.
        assert!(!state.observe(line, "", true, 300, 3));
        assert!(!state.observe(line, "遅延|", true, 600, 3));
        // Normal for a good while, then abnormal: told again.
        assert!(!state.observe(line, "", true, 3600, 3));
        assert!(state.observe(line, "遅延|", true, 7200, 3));
    }

    #[test]
    fn each_line_gets_its_own_baseline_whichever_operator_reports_first() {
        let mut state = TrainAlertState::default();
        assert!(!state.observe("jr:神戸線", "", true, 0, 3));
        // Hankyu's first report arrives later with trouble already on
        // it: that is its baseline, not new trouble.
        assert!(!state.observe("hankyu:神戸線", "遅延|", true, 0, 3));
        assert!(state.observe("jr:神戸線", "遅延|", true, 0, 3));
        assert!(!state.observe("hankyu:神戸線", "遅延|", true, 600, 3));
        assert!(state.observe("hankyu:神戸線", "運転見合わせ|", true, 600, 3));
        // With alerts off the baseline still moves, so turning them
        // back on does not replay trouble that is already known.
        assert!(!state.observe("jr:神戸線", "運転見合わせ|", false, 600, 3));
        assert!(!state.observe("jr:神戸線", "運転見合わせ|", true, 1200, 3));
    }

    #[test]
    fn delay_minutes_do_not_make_new_trouble() {
        let line = |detail: &str| super::super::LineStatus {
            line: "京都線".to_string(),
            status: "遅延".to_string(),
            detail: detail.to_string(),
            category: super::super::Category::Delay,
            normal: false,
            sort: 0,
        };
        assert_eq!(
            abnormal_signature(&line("【ＪＲ神戸線】強風による列車の遅れ 10分")),
            abnormal_signature(&line("【ＪＲ神戸線】強風による列車の遅れ 25分")),
        );
    }

    #[test]
    fn labels_are_translated() {
        for language in [
            crate::i18n::Language::Ja,
            crate::i18n::Language::En,
            crate::i18n::Language::Ko,
        ] {
            for key in [
                key::TAB_TRAIN,
                key::TRAIN_TITLE,
                key::TRAIN_JR,
                key::TRAIN_HANKYU,
                key::TRAIN_REFRESH,
                key::TRAIN_OPEN_PAGE,
                key::TRAIN_UPDATED,
                key::TRAIN_NO_DATA,
                key::TRAIN_LOADING,
                key::TRAIN_CACHED,
                key::TRAIN_OFFLINE,
                key::TRAIN_NORMAL,
                key::TRAIN_DELAY,
                key::TRAIN_SUSPENDED,
                key::TRAIN_NOTICE,
                key::TRAIN_SHOW_NORMAL,
                key::DESC_TRAIN_SHOW_NORMAL,
                key::TRAIN_SHOW_OFFICIAL_IMAGE,
                key::DESC_TRAIN_SHOW_OFFICIAL_IMAGE,
                key::TRAIN_REFRESH_INTERVAL,
                key::DESC_TRAIN_REFRESH_INTERVAL,
                key::TRAIN_REFRESH_5,
                key::TRAIN_REFRESH_10,
                key::TRAIN_REFRESH_30,
                key::TRAIN_ALERT_ABNORMAL,
                key::DESC_TRAIN_ALERT_ABNORMAL,
                key::TRAIN_ALERT_REPEAT,
                key::DESC_TRAIN_ALERT_REPEAT,
                key::TRAIN_ALERT_REPEAT_NEVER,
                key::TRAIN_ALERT_REPEAT_1,
                key::TRAIN_ALERT_REPEAT_3,
                key::TRAIN_ALERT_REPEAT_6,
                key::TRAIN_ALERT_REPEAT_12,
                key::TRAIN_ALERT_REPEAT_24,
                key::TRAIN_ADD_LINES,
                key::TRAIN_MANAGE_LINES,
                key::TRAIN_DONE,
                key::TRAIN_NO_LINES,
                key::TRAIN_NO_LINES_HINT,
                key::TRAIN_JR_SHORT,
                key::TRAIN_HANKYU_SHORT,
                key::TRAIN_ORDER_HINT,
                key::DESC_TRAIN_LINES,
                key::AUTH_REQUIRED,
                key::AUTH_OPEN_SITE,
                key::AUTH_RETRYING,
            ] {
                let text = crate::i18n::text_in(language, key);
                assert_ne!(text, key, "{language:?} {key}");
                assert!(!text.is_empty(), "{language:?} {key}");
            }
        }
    }

    #[test]
    fn every_train_icon_tip_has_a_translation() {
        for tip in [
            super::TrainTip::PreviousLines,
            super::TrainTip::NextLines,
            super::TrainTip::ManageLines,
            super::TrainTip::Refresh,
            super::TrainTip::OpenPage,
            super::TrainTip::ShowLine,
            super::TrainTip::HideLine,
            super::TrainTip::MoveDown,
            super::TrainTip::MoveUp,
        ] {
            let key = super::train_tip_key(tip);
            assert!(!key.is_empty());
            for language in [
                crate::i18n::Language::Ja,
                crate::i18n::Language::En,
                crate::i18n::Language::Ko,
            ] {
                let text = crate::i18n::text_in(language, key);
                assert!(!text.is_empty(), "{language:?} {key}");
                assert_ne!(text, key, "{language:?} {key}");
            }
        }
    }
}
// The rest of the Panel trait's input hooks keep their defaults.