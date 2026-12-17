//! Timer タブ。残り時間・プリセット・開始/一時停止/リセット・
//! ポモドーロと、指定した時刻に鳴るアラームを描く。
//!
//! 計測は Windows の uptime clock 上の終端時刻で行う。タブが閉じていても
//! App の背景 tick が `TimerTick` を届けるので、UI スレッドを止めずに
//! 終了と壁時計のアラームを検知できる。

use std::f32::consts::TAU;

use chrono::{Local, NaiveDateTime};
use windows::Foundation::Numerics::Vector2;
use windows::Win32::Foundation::HWND;
use windows::Win32::System::Diagnostics::Debug::MessageBeep;
use windows::Win32::UI::Input::KeyboardAndMouse::{VK_RETURN, VK_ESCAPE, VIRTUAL_KEY};
use windows::Win32::UI::WindowsAndMessaging::MB_ICONINFORMATION;

use super::{AlarmClock, ClockTime, Mode, Phase, TimerSetting, TimerState, now_ms, remaining_text};
use crate::config::{MAIN_COLOR, MAIN_COLOR_LIGHT, Rgba, Theme};
use crate::events::AppEvent;
use crate::i18n::{self, key};
use crate::layout::RectF;
use crate::log;
use crate::panels::{Ctx, Panel, PanelId, StripIndicator};
use crate::popups::PopupKind;
use crate::ui::field::Field;
use crate::ui::hit::{Action, HitRegion};
use crate::ui::painter::{
    Align, Painter, TextStyle, draw_label_button, label_button_width_for, tab_chip_width_for,
};
use crate::ui::reorder::{self, ReorderDrag};
use crate::ui::tooltip::{IconTips, MeasuredTooltip, measure_label};

const TICK_MS: u32 = 250;
const RING_W: f32 = 8.0;
/// The closed island only needs to notice the end, not every second.
const BACKGROUND_TICK_MS: u32 = 500;
/// An alarm further away than this sleeps in one stretch, waking this
/// long before it to poll at `BACKGROUND_TICK_MS` as before. The cap
/// also bounds how stale the wait can be after the clock is changed.
const ALARM_SLEEP_CAP_MS: u64 = 30 * 60 * 1000;
const ALARM_NEAR_MS: u64 = 60 * 1000;

/// How long to sleep before the next alarm poll, given the milliseconds
/// until it (negative when it is already due).
fn alarm_tick_ms(until_ms: i64) -> u32 {
    if until_ms <= ALARM_NEAR_MS as i64 {
        return BACKGROUND_TICK_MS;
    }
    let sleep = (until_ms as u64 - ALARM_NEAR_MS).min(ALARM_SLEEP_CAP_MS);
    u32::try_from(sleep).unwrap_or(u32::MAX)
}
const WARNING: Rgba = Rgba(0xFF, 0x6B, 0x6B, 0xFF);
const WARNING_ON_LIGHT: Rgba = Rgba(0xC4, 0x2B, 0x23, 0xFF);
const PAUSED: Rgba = Rgba(0xE4, 0xE4, 0x00, 0xFF);
const PAUSED_ON_LIGHT: Rgba = Rgba(0x7A, 0x65, 0x00, 0xFF);
const WHITE_DIM: Rgba = Rgba(0xFF, 0xFF, 0xFF, 0x99);

fn warning_color(theme: &Theme) -> Rgba {
    if theme.is_light() { WARNING_ON_LIGHT } else { WARNING }
}

fn paused_color(theme: &Theme) -> Rgba {
    if theme.is_light() { PAUSED_ON_LIGHT } else { PAUSED }
}

fn main_color(theme: &Theme) -> Rgba {
    if theme.is_light() { MAIN_COLOR_LIGHT } else { MAIN_COLOR }
}
const GLYPH_BACK: char = '\u{E76B}';
const GLYPH_FORWARD: char = '\u{E76C}';
const GLYPH_TIMER: char = '\u{E916}';

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TimerView {
    Countdown,
    Alarm,
    Pomodoro,
}

impl TimerView {
    pub fn label(self) -> &'static str {
        match self {
            TimerView::Countdown => i18n::text(key::TIMER_COUNTDOWN),
            TimerView::Alarm => i18n::text(key::TIMER_ALARM),
            TimerView::Pomodoro => i18n::text(key::TIMER_POMODORO),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum AlarmFocus {
    None,
    Time,
    Label,
}

#[derive(Clone, Debug, PartialEq)]
pub enum TimerAction {
    /// A preset's length in minutes.
    Preset(u32),
    Adjust(i32),
    ToggleStart,
    Reset,
    TogglePomodoro,
    ShowView(TimerView),
    ScrollPresets(i32),
    FocusAlarmTime,
    FocusAlarmLabel,
    SaveAlarm,
    ToggleAlarm,
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum TimerTip {
    PreviousPresets,
    NextPresets,
}

fn timer_tip_key(tip: TimerTip) -> &'static str {
    match tip {
        TimerTip::PreviousPresets => key::TIP_PREVIOUS_PRESETS,
        TimerTip::NextPresets => key::TIP_NEXT_PRESETS,
    }
}

pub struct TimerPanel {
    store: TimerSetting,
    state: TimerState,
    loaded: bool,
    view: TimerView,
    alarm_clock: AlarmClock,
    alarm_time: Field,
    alarm_label: Field,
    alarm_focus: AlarmFocus,
    alarm_time_rect: RectF,
    alarm_label_rect: RectF,
    alarm_pressed: bool,
    alarm_error: bool,
    popups: Vec<PopupKind>,
    preset_row: RectF,
    preset_scroll: f32,
    preset_max_scroll: f32,
    over_presets: bool,
    preset_chips: Vec<(usize, RectF)>,
    preset_area: RectF,
    preset_drag: Option<ReorderDrag>,
    /// The flash was on at the last background tick, so the last redraw
    /// happens when it ends.
    flash_drawn: bool,
    tips: IconTips<TimerTip>,
}

struct Rows {
    time: RectF,
    presets: RectF,
    adjust: RectF,
    controls: RectF,
    modes: RectF,
}

fn field_with(text: String) -> Field {
    let mut field = Field::default();
    field.text = text;
    field
}

impl TimerPanel {
    fn move_alarm_field(&mut self, x: f32, y: f32) {
        if !self.alarm_pressed {
            return;
        }
        match self.alarm_focus {
            AlarmFocus::Time => self.alarm_time.drag(x, y),
            AlarmFocus::Label => self.alarm_label.drag(x, y),
            AlarmFocus::None => {}
        }
    }

    fn press_alarm_field(&mut self, x: f32, y: f32, ctx: &mut Ctx) -> bool {
        if self.view != TimerView::Alarm {
            self.alarm_pressed = false;
            return false;
        }
        let which = if self.alarm_time_rect.contains(x, y) {
            AlarmFocus::Time
        } else if self.alarm_label_rect.contains(x, y) {
            AlarmFocus::Label
        } else {
            self.alarm_pressed = false;
            return false;
        };
        self.focus_alarm(which, ctx.hwnd);
        match which {
            AlarmFocus::Time => self.alarm_time.press(x, y),
            AlarmFocus::Label => self.alarm_label.press(x, y),
            AlarmFocus::None => false,
        };
        self.alarm_pressed = true;
        true
    }

    pub fn new() -> Self {
        let store = TimerSetting::load(TimerSetting::file_path());
        let state = TimerState::new(&store);
        let mut panel = TimerPanel {
            alarm_time: field_with(store.alarm_time.clone()),
            alarm_label: field_with(store.alarm_label.clone()),
            store,
            state,
            loaded: true,
            view: TimerView::Countdown,
            alarm_clock: AlarmClock::default(),
            alarm_focus: AlarmFocus::None,
            alarm_time_rect: RectF::default(),
            alarm_label_rect: RectF::default(),
            alarm_pressed: false,
            alarm_error: false,
            popups: Vec::new(),
            preset_row: RectF::default(),
            preset_scroll: 0.0,
            preset_max_scroll: 0.0,
            over_presets: false,
            preset_chips: Vec::new(),
            preset_area: RectF::default(),
            preset_drag: None,
            flash_drawn: false,
            tips: IconTips::default(),
        };
        panel.rearm_alarm(Local::now().naive_local());
        panel
    }

    fn ensure_loaded(&mut self) {
        if self.loaded {
            return;
        }
        self.store = TimerSetting::load(TimerSetting::file_path());
        self.state = TimerState::new(&self.store);
        self.sync_alarm_fields();
        self.rearm_alarm(Local::now().naive_local());
        self.loaded = true;
    }

    fn save(&self) {
        if let Err(e) = self.store.save() {
            log::debug(&format!("keeping the timer settings failed: {e}"));
        }
    }

    fn sync_alarm_fields(&mut self) {
        self.alarm_time.text = self.store.alarm_time.clone();
        self.alarm_label.text = self.store.alarm_label.clone();
        self.alarm_error = false;
    }

    fn rearm_alarm(&mut self, now: NaiveDateTime) {
        self.alarm_clock.next = match (self.store.alarm_enabled, self.store.alarm_clock_time()) {
            (true, Some(time)) => Some(self.alarm_clock.arm(now, time)),
            _ => None,
        };
    }

    /// Writes valid fields into the setting, preserving unknown keys, and
    /// starts a new next-fire calculation when the alarm is on.
    fn commit_alarm(&mut self, now: NaiveDateTime) -> bool {
        let Some(time) = ClockTime::parse(&self.alarm_time.text) else {
            self.alarm_error = true;
            return false;
        };
        let label = self.alarm_label.text.trim().to_string();
        let time_text = time.format();
        let changed = self.store.alarm_time != time_text || self.store.alarm_label != label;
        self.store.alarm_time = time_text.clone();
        self.store.alarm_label = label.clone();
        self.alarm_time.text = time_text;
        self.alarm_label.text = label;
        self.alarm_error = false;
        if changed {
            self.save();
        }
        if self.store.alarm_enabled {
            self.alarm_clock.arm(now, time);
        } else {
            self.alarm_clock.next = None;
        }
        true
    }

    fn release_alarm_focus(&mut self) {
        match self.alarm_focus {
            AlarmFocus::Time => self.alarm_time.release(),
            AlarmFocus::Label => self.alarm_label.release(),
            AlarmFocus::None => {}
        }
        self.alarm_focus = AlarmFocus::None;
    }

    fn focus_alarm(&mut self, which: AlarmFocus, hwnd: HWND) {
        self.alarm_time.release();
        self.alarm_label.release();
        self.alarm_focus = which;
        match which {
            AlarmFocus::Time => self.alarm_time.focus(hwnd),
            AlarmFocus::Label => self.alarm_label.focus(hwnd),
            AlarmFocus::None => {}
        }
    }

    fn switch_view(&mut self, view: TimerView) {
        if self.view == view {
            return;
        }
        if self.view == TimerView::Alarm && view != TimerView::Alarm {
            if !self.commit_alarm(Local::now().naive_local()) {
                self.sync_alarm_fields();
            }
            self.release_alarm_focus();
        }
        self.view = view;
        if view == TimerView::Alarm {
            self.sync_alarm_fields();
            return;
        }
        self.alarm_error = false;
        // Selecting a timer mode is what the next Start uses. A timer that is
        // already running keeps its own mode.
        if !self.state.is_running() {
            let mode = match view {
                TimerView::Countdown => Mode::Countdown,
                TimerView::Pomodoro => Mode::Pomodoro,
                TimerView::Alarm => return,
            };
            if self.state.mode != mode {
                self.state.set_mode(mode, &self.store);
            }
        }
    }

    fn phase_text(&self) -> String {
        let phase = match self.state.pomodoro.phase {
            Phase::Work => i18n::text(key::TIMER_WORK),
            Phase::ShortBreak => i18n::text(key::TIMER_SHORT_BREAK),
            Phase::LongBreak => i18n::text(key::TIMER_LONG_BREAK),
        };
        format!("{phase} · {} {}", i18n::text(key::TIMER_ROUND), self.state.pomodoro.cycle)
    }

    fn draw_modes(&self, p: &mut Painter, row: RectF, hits: &mut Vec<HitRegion>) {
        let gap = 4.0;
        let w = ((row.w - 2.0 * gap) / 3.0).max(0.0);
        for (i, view) in [TimerView::Countdown, TimerView::Alarm, TimerView::Pomodoro].into_iter().enumerate() {
            let r = RectF { x: row.x + i as f32 * (w + gap), w, ..row };
            button(p, r, view.label(), TimerAction::ShowView(view), hits, self.view == view);
        }
    }

    fn preset_drop_index_at(&self, x: f32, y: f32) -> Option<usize> {
        if !self.preset_area.contains(x, y) {
            return None;
        }
        let rects: Vec<RectF> = self.preset_chips.iter().map(|(_, rect)| *rect).collect();
        let at = reorder::nearest_slot(&rects, x, y, true)?;
        self.preset_chips.get(at).map(|(index, _)| *index)
    }

    fn draw_presets(&mut self, p: &mut Painter, row: RectF, hits: &mut Vec<HitRegion>) {
        let presets = self.store.enabled_presets();
        if presets.is_empty() {
            self.preset_max_scroll = 0.0;
        self.preset_chips.clear();
        self.preset_area = row;
            return;
        }
        let theme = p.theme.clone();
        let style = TextStyle { size: 11.0, weight: 500, color: theme.text, ..TextStyle::default() };
        let labels: Vec<String> = presets.iter().map(|preset| minutes_label(preset.minutes())).collect();
        let widths: Vec<f32> = labels
            .iter()
            .map(|label| tab_chip_width_for(p, label, &style, 9.0, 38.0))
            .collect();
        let gap = 4.0;
        let total: f32 = widths.iter().sum::<f32>() + gap * (presets.len().saturating_sub(1)) as f32;
        let scrollable = total > row.w;
        let arrow_w = 18.0;
        let view = if scrollable {
            RectF { x: row.x + arrow_w, w: (row.w - 2.0 * arrow_w).max(0.0), ..row }
        } else {
            row
        };
        self.preset_area = view;
        self.preset_max_scroll = (total - view.w).max(0.0);
        self.preset_scroll = self.preset_scroll.clamp(0.0, self.preset_max_scroll);

        if scrollable {
            let left = RectF { x: row.x, w: arrow_w, ..row };
            let right = RectF { x: row.x + row.w - arrow_w, w: arrow_w, ..row };
            let on = self.preset_scroll > 0.5;
            p.icon(
                GLYPH_BACK,
                left,
                9.0,
                if on { theme.text } else { Rgba(theme.subtext.0, theme.subtext.1, theme.subtext.2, 0x55) },
            );
            if on {
                hits.push(HitRegion { rect: left, action: Action::Timer(TimerAction::ScrollPresets(-1)), drag: false });
                self.tips.push(left, TimerTip::PreviousPresets);
            }
            let on = self.preset_scroll < self.preset_max_scroll - 0.5;
            p.icon(
                GLYPH_FORWARD,
                right,
                9.0,
                if on { theme.text } else { Rgba(theme.subtext.0, theme.subtext.1, theme.subtext.2, 0x55) },
            );
            if on {
                hits.push(HitRegion { rect: right, action: Action::Timer(TimerAction::ScrollPresets(1)), drag: false });
                self.tips.push(right, TimerTip::NextPresets);
            }
        }

        let mut x = view.x - self.preset_scroll;
        for (index, (preset, (label, width))) in presets
            .iter()
            .zip(labels.iter().zip(widths.iter()))
            .enumerate()
        {
            let chip = RectF { x, y: row.y, w: *width, h: row.h };
            // Only a chip wholly inside the viewport is drawn: the painter
            // has no clip rectangle, and text must not spill into the arrows.
            if chip.x >= view.x - 0.5 && chip.x + chip.w <= view.x + view.w + 0.5 {
                let selected = self.view == TimerView::Countdown
                    && self.state.mode == Mode::Countdown
                    && self.state.timer.minutes == preset.minutes();
                let dragged = self
                    .preset_drag
                    .is_some_and(|drag| drag.moved && drag.from == index);
                let bg = if dragged {
                    Rgba(theme.text.0, theme.text.1, theme.text.2, 0x08)
                } else if selected {
                    Rgba(theme.accent.0, theme.accent.1, theme.accent.2, 0x38)
                } else {
                    Rgba(theme.text.0, theme.text.1, theme.text.2, 0x10)
                };
                p.round_rect(chip, chip.h / 2.0, bg);
                let mut color = if selected { theme.accent } else { theme.text };
                if dragged {
                    color = Rgba(color.0, color.1, color.2, 0x38);
                }
                draw_label_button(p, chip, label, &TextStyle { color, align: Align::Center, ..style });
                self.preset_chips.push((index, chip));
                hits.push(HitRegion {
                    rect: chip,
                    action: Action::Timer(TimerAction::Preset(preset.minutes())),
                    drag: false,
                });
            }
            x += width + gap;
        }
        if let Some(drag) = self.preset_drag.filter(|drag| drag.moved) {
            if let Some(to) = drag.to.filter(|to| *to != drag.from)
                && let Some((_, target)) = self
                    .preset_chips
                    .iter()
                    .find(|(index, _)| *index == to)
            {
                let x = if to > drag.from {
                    target.x + target.w + 2.0
                } else {
                    target.x - 2.0
                };
                reorder::draw_insert_line_v(p, x, target.y, target.h, theme.accent);
            }
            if let Some(label) = labels.get(drag.from) {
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
                    label,
                    &TextStyle {
                        color: Rgba(theme.text.0, theme.text.1, theme.text.2, 0xC0),
                        align: Align::Center,
                        ..style
                    },
                );
            }
        }
    }

    fn draw_adjust(&self, p: &mut Painter, row: RectF, hits: &mut Vec<HitRegion>) {
        let theme = p.theme.clone();
        let mut x = row.x;
        if self.state.can_adjust() {
            let labels = [
                (format!("−{}", minutes_label(5)), -5),
                (format!("−{}", minutes_label(1)), -1),
                (format!("+{}", minutes_label(1)), 1),
                (format!("+{}", minutes_label(5)), 5),
            ];
            for (label, delta) in labels {
                let style = TextStyle { size: 11.0, weight: 500, color: theme.text, align: Align::Center, ..TextStyle::default() };
                let w = label_button_width_for(p, &label, &style, 8.0, false);
                let button = RectF { x, y: row.y, w, h: row.h };
                p.round_rect(button, button.h / 2.0, Rgba(theme.text.0, theme.text.1, theme.text.2, 0x10));
                draw_label_button(p, button, &label, &style);
                hits.push(HitRegion { rect: button, action: Action::Timer(TimerAction::Adjust(delta)), drag: false });
                x += button.w + 4.0;
            }
        }
        let text = if self.view == TimerView::Pomodoro {
            self.phase_text()
        } else {
            i18n::text(key::TIMER_COUNTDOWN).to_string()
        };
        p.text(
            &text,
            RectF { x: x + 4.0, w: (row.x + row.w - x - 4.0).max(0.0), ..row },
            &TextStyle { size: 11.5, color: theme.subtext, align: Align::Right, ..TextStyle::default() },
        );
    }

    fn draw_controls(&self, p: &mut Painter, row: RectF, hits: &mut Vec<HitRegion>) {
        let gap = 8.0;
        let reset_w = button_width(p, i18n::text(key::TIMER_RESET));
        let reset = RectF { x: row.x + row.w - reset_w, w: reset_w, ..row };
        let start = RectF { x: row.x, w: (reset.x - gap - row.x).max(0.0), ..row };
        let label = if self.state.is_running() {
            i18n::text(key::TIMER_PAUSE)
        } else if matches!(self.state.timer.state, super::State::Paused { .. }) {
            i18n::text(key::TIMER_RESUME)
        } else {
            i18n::text(key::TIMER_START)
        };
        button(p, start, label, TimerAction::ToggleStart, hits, true);
        button(p, reset, i18n::text(key::TIMER_RESET), TimerAction::Reset, hits, false);
    }

    fn alarm_status(&self) -> String {
        if self.alarm_error {
            return i18n::text(key::TIMER_ALARM_INVALID).to_string();
        }
        if !self.store.alarm_enabled {
            return i18n::text(key::TIMER_ALARM_OFF).to_string();
        }
        match self.alarm_clock.next {
            Some(next) => format!(
                "{} {}",
                i18n::text(key::TIMER_ALARM_NEXT),
                next.format("%Y-%m-%d %H:%M")
            ),
            None => i18n::text(key::TIMER_ALARM_ON).to_string(),
        }
    }

    fn draw_alarm_field(
        p: &mut Painter,
        r: RectF,
        field: &mut Field,
        hint: &str,
        focused: bool,
        action: TimerAction,
        hits: &mut Vec<HitRegion>,
    ) {
        let theme = p.theme.clone();
        let bg = if focused {
            Rgba(theme.accent.0, theme.accent.1, theme.accent.2, 0x28)
        } else {
            Rgba(theme.text.0, theme.text.1, theme.text.2, 0x10)
        };
        p.round_rect(r, 8.0, bg);
        let inner = RectF { x: r.x + 8.0, w: (r.w - 16.0).max(0.0), ..r };
        field.draw(p, inner, hint, 12.0);
        hits.push(HitRegion { rect: r, action: Action::Timer(action), drag: false });
    }

    fn draw_alarm(&mut self, p: &mut Painter, rows: &Rows, hits: &mut Vec<HitRegion>) {
        let theme = p.theme.clone();
        let time_text = ClockTime::parse(&self.alarm_time.text)
            .map(ClockTime::format)
            .unwrap_or_else(|| self.store.alarm_time.clone());
        let mut style = TextStyle {
            size: (rows.time.h * 0.62).clamp(8.0, 58.0),
            weight: 600,
            color: if self.alarm_error { warning_color(&theme) } else { theme.text },
            align: Align::Center,
            mono: true,
            ..TextStyle::default()
        };
        let width = p.text_width(&time_text, &style);
        if width > rows.time.w - 16.0 && width > 0.0 {
            style.size = (style.size * (rows.time.w - 16.0) / width).max(8.0);
        }
        p.text(&time_text, rows.time, &style);

        let time_box = RectF { w: 110.0, ..rows.presets };
        let label_box = RectF {
            x: time_box.x + time_box.w + 6.0,
            w: (rows.presets.w - time_box.w - 6.0).max(0.0),
            ..rows.presets
        };
        self.alarm_time_rect = time_box;
        self.alarm_label_rect = label_box;
        Self::draw_alarm_field(
            p,
            time_box,
            &mut self.alarm_time,
            i18n::text(key::TIMER_ALARM_TIME_HINT),
            self.alarm_focus == AlarmFocus::Time,
            TimerAction::FocusAlarmTime,
            hits,
        );
        Self::draw_alarm_field(
            p,
            label_box,
            &mut self.alarm_label,
            i18n::text(key::TIMER_ALARM_LABEL_HINT),
            self.alarm_focus == AlarmFocus::Label,
            TimerAction::FocusAlarmLabel,
            hits,
        );

        let status = self.alarm_status();
        let color = if self.alarm_error { warning_color(&theme) } else { theme.subtext };
        p.text(
            &status,
            rows.adjust,
            &TextStyle { size: 11.5, color, ..TextStyle::default() },
        );

        let gap = 8.0;
        let save_label = i18n::text(key::TIMER_SAVE);
        let save_w = button_width(p, save_label);
        let save = RectF { w: save_w, ..rows.controls };
        let label = if self.store.alarm_enabled {
            i18n::text(key::TIMER_ALARM_DISABLE)
        } else {
            i18n::text(key::TIMER_ALARM_ENABLE)
        };
        let toggle_w = button_width(p, label);
        let toggle = RectF {
            x: save.x + save.w + gap,
            w: toggle_w,
            ..rows.controls
        };
        button(p, save, save_label, TimerAction::SaveAlarm, hits, false);
        button(p, toggle, label, TimerAction::ToggleAlarm, hits, self.store.alarm_enabled);
    }
}

fn button_width(p: &Painter, label: &str) -> f32 {
    let style = TextStyle {
        size: 12.0,
        weight: 600,
        ..TextStyle::default()
    };
    label_button_width_for(p, label, &style, 10.0, false)
}

fn button(p: &mut Painter, r: RectF, label: &str, action: TimerAction, hits: &mut Vec<HitRegion>, accent: bool) {
    let theme = p.theme;
    let bg = if accent {
        Rgba(theme.accent.0, theme.accent.1, theme.accent.2, 0x38)
    } else {
        Rgba(theme.text.0, theme.text.1, theme.text.2, 0x10)
    };
    p.round_rect(r, r.h / 2.0, bg);
    let color = if accent { theme.accent } else { theme.text };
    draw_label_button(
        p,
        r,
        label,
        &TextStyle { size: 12.0, weight: 600, color, align: Align::Center, ..TextStyle::default() },
    );
    hits.push(HitRegion { rect: r, action: Action::Timer(action), drag: false });
}
fn faint(c: Rgba, a: u8) -> Rgba {
    Rgba(c.0, c.1, c.2, a)
}

/// Points round a circle from the top, clockwise, for `part` (0..=1) of it.
fn arc(cx: f32, cy: f32, r: f32, part: f32) -> Vec<Vector2> {
    const STEPS: f32 = 96.0;
    let part = part.clamp(0.0, 1.0);
    let n = (STEPS * part).ceil().max(1.0) as usize;
    (0..=n)
        .map(|i| {
            let (sin, cos) = (TAU * part * i as f32 / n as f32).sin_cos();
            Vector2 { x: cx + r * sin, y: cy - r * cos }
        })
        .collect()
}

/// 5 -> 5分 / 5m, 60 -> 1時間 / 1h, 90 -> 1時間30分 / 1h30m.
pub fn minutes_label(minutes: u32) -> String {
    minutes_label_in(i18n::language(), minutes)
}

pub fn minutes_label_in(language: i18n::Language, minutes: u32) -> String {
    let hours = minutes / 60;
    let minutes = minutes % 60;
    let hour = i18n::text_in(language, key::TIMER_HOUR_UNIT);
    let minute = i18n::text_in(language, key::TIMER_MINUTE_UNIT);
    match (hours, minutes) {
        (0, m) => format!("{m}{minute}"),
        (h, 0) => format!("{h}{hour}"),
        (h, m) => format!("{h}{hour}{m}{minute}"),
    }
}

fn rows(area: RectF) -> Rows {
    let modes = RectF { y: area.y, h: 24.0, ..area };
    let controls = RectF { y: area.y + area.h - 32.0, h: 32.0, ..area };
    let adjust = RectF { y: controls.y - 6.0 - 24.0, h: 24.0, ..area };
    let presets = RectF { y: adjust.y - 6.0 - 26.0, h: 26.0, ..area };
    let time_y = modes.y + modes.h + 2.0;
    let time = RectF {
        x: area.x,
        y: time_y,
        w: area.w,
        h: (presets.y - 8.0 - time_y).max(0.0),
    };
    Rows { time, presets, adjust, controls, modes }
}

impl Panel for TimerPanel {
    fn id(&self) -> PanelId {
        PanelId::Timer
    }

    fn on_open(&mut self, _ctx: &mut Ctx) {
        self.ensure_loaded();
        if self.alarm_focus == AlarmFocus::None {
            self.sync_alarm_fields();
        }
    }

    fn on_close(&mut self, _ctx: &mut Ctx) {
        if self.view == TimerView::Alarm && !self.commit_alarm(Local::now().naive_local()) {
            self.sync_alarm_fields();
        }
        self.release_alarm_focus();
    }

    fn draw(&mut self, p: &mut Painter, area: RectF, hits: &mut Vec<HitRegion>) {
        self.tips.clear();
        let rows = rows(area);
        self.draw_modes(p, rows.modes, hits);
        if self.view == TimerView::Alarm {
            self.draw_alarm(p, &rows, hits);
            return;
        }

        let now = now_ms();
        let theme = p.theme.clone();
        let remaining = self.state.remaining_ms(now);
        let warning = self.state.warning(&self.store, now);
        let flashing = self.state.flashing(now);
        let flash_on = self.state.flash_on(now);
        let done = matches!(self.state.timer.state, super::State::Done);

        let text = remaining_text(remaining);
        let ring_d = (rows.time.h - 8.0).min(rows.time.w - 16.0).min(220.0);
        let ringed = ring_d >= 60.0;
        let mut size = if ringed {
            (ring_d * 0.20).clamp(8.0, 46.0)
        } else {
            (rows.time.h * 0.62).clamp(8.0, 58.0)
        };
        let mut style = TextStyle {
            size,
            weight: 600,
            color: theme.text,
            align: Align::Center,
            mono: true,
            ..TextStyle::default()
        };
        let room = if ringed { ring_d * 0.72 } else { rows.time.w - 16.0 };
        let width = p.text_width(&text, &style);
        if width > room && width > 0.0 {
            size = (size * room / width).max(10.0);
            style.size = size;
        }
        let warn = warning_color(&theme);
        style.color = if done {
            if flashing && !flash_on { Rgba(warn.0, warn.1, warn.2, 0x55) } else { warn }
        } else if warning {
            warn
        } else if matches!(self.state.timer.state, super::State::Paused { .. }) {
            paused_color(&theme)
        } else {
            theme.text
        };
        let color = if warning || done { warn } else { theme.accent };
        if ringed {
            let (cx, cy) = (rows.time.x + rows.time.w / 2.0, rows.time.y + rows.time.h / 2.0);
            let radius = (ring_d - RING_W) / 2.0;
            // The old Widgets timer's ring: a faint whole circle and the
            // part that is left, draining clockwise from the top.
            p.stroke(&arc(cx, cy, radius, 1.0), RING_W, faint(color, 0x30));
            let left = if done { 1.0 } else { 1.0 - self.state.elapsed_fraction(now) };
            if left > 0.0 {
                p.stroke(&arc(cx, cy, radius, left), RING_W, color);
            }
            let face = RectF {
                x: cx - ring_d / 2.0,
                y: cy - ring_d * 0.22,
                w: ring_d,
                h: ring_d * 0.44,
            };
            p.text(&text, face, &style);
        } else {
            p.text(&text, rows.time, &style);
        }
        if self.view == TimerView::Countdown {
            self.preset_row = rows.presets;
            self.draw_presets(p, rows.presets, hits);
        } else {
            self.preset_row = RectF::default();
            p.text(
                &self.phase_text(),
                rows.presets,
                &TextStyle { size: 12.0, color: theme.subtext, align: Align::Center, ..TextStyle::default() },
            );
        }
        self.draw_adjust(p, rows.adjust, hits);
        self.draw_controls(p, rows.controls, hits);
    }

    fn on_action(&mut self, action: &Action, ctx: &mut Ctx) -> bool {
        let Action::Timer(action) = action else { return false };
        self.ensure_loaded();
        match *action {
            TimerAction::Preset(minutes) => {
                self.view = TimerView::Countdown;
                self.state.select_preset(minutes);
            }
            TimerAction::Adjust(delta) => {
                // After a Pomodoro phase the next phase is already shown, so
                // adjust that phase's length, not the one that just ended.
                if self.view == TimerView::Pomodoro
                    && matches!(self.state.timer.state, super::State::Done)
                {
                    self.state.timer.minutes = self.state.pomodoro.minutes(&self.store);
                }
                let max = if self.view == TimerView::Pomodoro {
                    let phase_max = match self.state.pomodoro.phase {
                        Phase::Work => 240,
                        Phase::ShortBreak => 120,
                        Phase::LongBreak => 240,
                    };
                    self.store.timer_max_minutes.min(phase_max)
                } else {
                    self.store.timer_max_minutes
                };
                if self.state.adjust(delta, max, now_ms()) && self.view == TimerView::Pomodoro {
                    // In Pomodoro mode the buttons change this phase's
                    // length, which is one of the Pomodoro settings.
                    let minutes = self.state.timer.minutes;
                    let (mut work, mut short, mut long) = (
                        self.store.pomodoro_work_minutes,
                        self.store.pomodoro_short_break_minutes,
                        self.store.pomodoro_long_break_minutes,
                    );
                    match self.state.pomodoro.phase {
                        Phase::Work => work = minutes,
                        Phase::ShortBreak => short = minutes,
                        Phase::LongBreak => long = minutes,
                    }
                    self.store.set_pomodoro(work, short, long, self.store.pomodoro_long_break_every);
                    self.save();
                }
            }
            TimerAction::ToggleStart => {
                let mode = match self.view {
                    TimerView::Countdown => Mode::Countdown,
                    TimerView::Pomodoro => Mode::Pomodoro,
                    TimerView::Alarm => return true,
                };
                if !self.state.is_running() && self.state.mode != mode {
                    self.state.set_mode(mode, &self.store);
                }
                self.state.start_pause(now_ms(), &self.store);
            }
            TimerAction::Reset => self.state.reset(&self.store),
            TimerAction::TogglePomodoro => {
                let view = match self.view {
                    TimerView::Pomodoro => TimerView::Countdown,
                    _ => TimerView::Pomodoro,
                };
                self.switch_view(view);
            }
            TimerAction::ShowView(view) => self.switch_view(view),
            TimerAction::ScrollPresets(direction) => {
                self.preset_scroll = (self.preset_scroll + direction as f32 * 120.0)
                    .clamp(0.0, self.preset_max_scroll);
            }
            TimerAction::FocusAlarmTime => self.focus_alarm(AlarmFocus::Time, ctx.hwnd),
            TimerAction::FocusAlarmLabel => self.focus_alarm(AlarmFocus::Label, ctx.hwnd),
            TimerAction::SaveAlarm => {
                self.commit_alarm(Local::now().naive_local());
                self.release_alarm_focus();
            }
            TimerAction::ToggleAlarm => {
                if self.store.alarm_enabled {
                    self.store.alarm_enabled = false;
                    self.alarm_clock.next = None;
                    self.save();
                } else if self.commit_alarm(Local::now().naive_local()) {
                    self.store.alarm_enabled = true;
                    self.save();
                    self.rearm_alarm(Local::now().naive_local());
                }
                self.release_alarm_focus();
            }
        }
        true
    }

    fn on_event(&mut self, event: &AppEvent, _ctx: &mut Ctx) -> bool {
        if !matches!(event, AppEvent::TimerTick) {
            return false;
        }
        self.ensure_loaded();
        let now = now_ms();
        let local = Local::now().naive_local();
        let mut changed = false;

        if let Some(time) = self.store.alarm_clock_time().filter(|_| self.store.alarm_enabled) {
            if self.alarm_clock.next.is_none() {
                self.alarm_clock.arm(local, time);
            }
            if self.alarm_clock.poll(local, time) {
                self.popups.push(PopupKind::TimerAlarm {
                    label: self.store.alarm_label.clone(),
                    time: time.format(),
                });
                unsafe {
                    let _ = MessageBeep(MB_ICONINFORMATION);
                }
                changed = true;
            }
        } else {
            self.alarm_clock.next = None;
        }

        let finished = self.state.tick(now, &self.store);
        if finished {
            self.popups.push(PopupKind::Timer { minutes: self.state.finished_minutes });
            unsafe {
                let _ = MessageBeep(MB_ICONINFORMATION);
            }
        }
        let flashing = self.state.flashing(now);
        changed |= finished || flashing || self.flash_drawn;
        self.flash_drawn = flashing;
        changed
    }

    fn on_char(&mut self, c: char, ctx: &mut Ctx) -> bool {
        if self.alarm_focus == AlarmFocus::None || self.view != TimerView::Alarm {
            return false;
        }
        if c == '\r' {
            self.commit_alarm(Local::now().naive_local());
            self.release_alarm_focus();
            return true;
        }
        if c == '\u{1b}' {
            self.sync_alarm_fields();
            self.release_alarm_focus();
            return true;
        }
        match self.alarm_focus {
            AlarmFocus::Time => self.alarm_time.on_char(c, ctx.hwnd),
            AlarmFocus::Label => self.alarm_label.on_char(c, ctx.hwnd),
            AlarmFocus::None => return false,
        }
        self.alarm_error = false;
        true
    }

    fn on_press(&mut self, x: f32, y: f32, ctx: &mut Ctx) -> bool {
        if self.view != TimerView::Countdown {
            return self.press_alarm_field(x, y, ctx);
        }
        if let Some(&(index, rect)) = self
            .preset_chips
            .iter()
            .find(|(_, rect)| rect.contains(x, y))
        {
            self.preset_drag = Some(ReorderDrag::new(index, x, y, rect));
            return true;
        }
        false
    }

    fn on_press_move(&mut self, x: f32, y: f32) {
        if self.alarm_pressed {
            self.move_alarm_field(x, y);
            return;
        }
        if self.preset_drag.is_some() {
            let to = self.preset_drop_index_at(x, y);
            if let Some(drag) = self.preset_drag.as_mut() {
                drag.follow(x, y, to);
            }
        }
    }

    fn on_press_end(&mut self, x: f32, y: f32, _ctx: &mut Ctx) -> bool {
        let Some(drag) = self.preset_drag.take() else {
            return false;
        };
        if !drag.moved {
            if let Some(&(index, _)) = self
                .preset_chips
                .iter()
                .find(|(_, rect)| rect.contains(x, y))
                && let Some(preset) = self.store.enabled_presets().get(index)
            {
                self.view = TimerView::Countdown;
                self.state.select_preset(preset.minutes());
            }
            return true;
        }
        if let Some(to) = self.preset_drop_index_at(x, y)
            && self.store.reorder_enabled_presets(drag.from, to)
        {
            self.save();
        }
        true
    }

    fn on_key(&mut self, key: VIRTUAL_KEY, _ctx: &mut Ctx) -> bool {
        if key == VK_ESCAPE && self.preset_drag.take().is_some() {
            return true;
        }
        if self.alarm_focus == AlarmFocus::None || self.view != TimerView::Alarm {
            return false;
        }
        let handled = match self.alarm_focus {
            AlarmFocus::Time => self.alarm_time.on_key(key),
            AlarmFocus::Label => self.alarm_label.on_key(key),
            AlarmFocus::None => false,
        };
        if handled {
            return true;
        }
        match key {
            VK_RETURN => {
                self.commit_alarm(Local::now().naive_local());
                self.release_alarm_focus();
                true
            }
            VK_ESCAPE => {
                self.sync_alarm_fields();
                self.release_alarm_focus();
                true
            }
            _ => false,
        }
    }



    fn caret_rect(&self) -> Option<RectF> {
        if self.view != TimerView::Alarm {
            return None;
        }
        match self.alarm_focus {
            AlarmFocus::None => None,
            AlarmFocus::Time => self.alarm_time.caret_rect(),
            AlarmFocus::Label => self.alarm_label.caret_rect(),
        }
    }

    fn holds_open(&self) -> bool {
        self.preset_drag.is_some()
            || (self.alarm_focus != AlarmFocus::None
                && (self.alarm_time.has_keyboard() || self.alarm_label.has_keyboard()))
    }

    fn tick_ms(&self) -> Option<u32> {
        let now = now_ms();
        (self.state.is_running()
            || self.state.flashing(now)
            || (self.view == TimerView::Alarm && self.alarm_focus != AlarmFocus::None))
        .then_some(TICK_MS)
    }

    fn background_tick_ms(&self) -> Option<u32> {
        let now = now_ms();
        if self.state.is_running() || self.state.flashing(now) {
            return Some(BACKGROUND_TICK_MS);
        }
        if !self.store.alarm_enabled {
            return None;
        }
        let next = self.alarm_clock.next?;
        let until = (next - Local::now().naive_local()).num_milliseconds();
        Some(alarm_tick_ms(until))
    }

    fn on_hover(&mut self, x: f32, y: f32, _ctx: &mut Ctx) -> bool {
        self.over_presets = self.view == TimerView::Countdown && self.preset_row.contains(x, y);
        self.tips.hover(x, y)
    }

    fn hover_tooltip(&self, p: &Painter, max_w: f32) -> Option<MeasuredTooltip> {
        if self.preset_drag.is_some() {
            return None;
        }
        measure_label(p, i18n::text(timer_tip_key(self.tips.current()?)), max_w)
    }

    fn on_leave(&mut self) -> bool {
        self.tips.leave()
    }

    fn on_wheel(&mut self, delta: i32) -> bool {
        if !self.over_presets || self.preset_max_scroll <= 0.0 {
            return false;
        }
        self.preset_scroll = (self.preset_scroll - delta as f32 / 120.0 * 120.0)
            .clamp(0.0, self.preset_max_scroll);
        true
    }

    fn take_popups(&mut self) -> Vec<PopupKind> {
        std::mem::take(&mut self.popups)
    }

    fn countdown(&self) -> Option<String> {
        self.state.is_running().then(|| remaining_text(self.state.remaining_ms(now_ms())))
    }

    fn strip_indicator(&self, theme: &Theme) -> Option<StripIndicator> {
        let now = now_ms();
        let main = main_color(theme);
        let color = if matches!(self.state.timer.state, super::State::Done) {
            if self.state.flash_on(now) {
                warning_color(theme)
            } else if theme.is_light() {
                theme.subtext
            } else {
                WHITE_DIM
            }
        } else if self.state.is_running() {
            main
        } else if matches!(self.state.timer.state, super::State::Paused { .. }) {
            paused_color(theme)
        } else if self.store.alarm_enabled && self.alarm_clock.next.is_some() {
            return Some(StripIndicator { glyph: GLYPH_TIMER, color: main });
        } else {
            return None;
        };
        Some(StripIndicator { glyph: GLYPH_TIMER, color })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lengths_read_as_minutes_and_hours() {
        use i18n::Language;
        for language in [Language::Ja, Language::En, Language::Ko] {
            assert!(!minutes_label_in(language, 5).is_empty());
            assert!(minutes_label_in(language, 60).contains('1'));
            assert!(minutes_label_in(language, 90).contains('3'));
        }
        assert_eq!(minutes_label_in(Language::Ja, 5), "5分");
        assert_eq!(minutes_label_in(Language::Ja, 60), "1時間");
        assert_eq!(minutes_label_in(Language::Ja, 90), "1時間30分");
        assert_eq!(minutes_label_in(Language::En, 5), "5m");
        assert_eq!(minutes_label_in(Language::En, 60), "1h");
        assert_eq!(minutes_label_in(Language::En, 90), "1h30m");
    }

    #[test]
    fn the_ring_starts_at_the_top_and_drains_clockwise() {
        let near = |p: Vector2, x: f32, y: f32| (p.x - x).abs() < 0.01 && (p.y - y).abs() < 0.01;
        let quarter = arc(0.0, 0.0, 10.0, 0.25);
        assert!(near(quarter[0], 0.0, -10.0) && near(*quarter.last().unwrap(), 10.0, 0.0));
        assert!(near(*arc(0.0, 0.0, 10.0, 1.0).last().unwrap(), 0.0, -10.0));
    }

    #[test]
    fn an_enabled_alarm_keeps_the_closed_island_ticking() {
        let mut panel = TimerPanel::new();
        panel.store = TimerSetting::default();
        panel.state = TimerState::new(&panel.store);
        panel.store.alarm_enabled = true;
        panel.store.alarm_time = "09:00".into();
        let morning = chrono::NaiveDate::from_ymd_opt(2026, 12, 11)
            .unwrap()
            .and_hms_opt(8, 0, 0)
            .unwrap();
        panel.rearm_alarm(morning);
        assert_eq!(panel.alarm_clock.next, Some(morning + chrono::Duration::hours(1)));
        // Two hours from the real clock the island sleeps instead of
        // waking twice a second.
        let now = Local::now().naive_local();
        panel.store.alarm_time = (now + chrono::Duration::hours(2)).format("%H:%M").to_string();
        panel.rearm_alarm(now);
        assert!(panel.background_tick_ms().is_some_and(|ms| ms > BACKGROUND_TICK_MS));
        panel.store.alarm_enabled = false;
        panel.rearm_alarm(morning);
        assert_eq!(panel.background_tick_ms(), None);
    }

    #[test]
    fn a_distant_alarm_sleeps_and_a_near_one_polls() {
        let hour = 60 * 60 * 1000;
        assert_eq!(alarm_tick_ms(-1), BACKGROUND_TICK_MS, "already due");
        assert_eq!(alarm_tick_ms(0), BACKGROUND_TICK_MS);
        assert_eq!(alarm_tick_ms(ALARM_NEAR_MS as i64), BACKGROUND_TICK_MS);
        assert_eq!(
            alarm_tick_ms(ALARM_NEAR_MS as i64 + 5_000),
            5_000,
            "wakes one near-window before the alarm"
        );
        assert_eq!(
            alarm_tick_ms(8 * hour),
            ALARM_SLEEP_CAP_MS as u32,
            "overnight is capped, not 57,600 half-second wakes"
        );
        // Waking from the long sleep still leaves the near window of
        // 500 ms polling before the alarm itself.
        assert_eq!(alarm_tick_ms(hour), ALARM_SLEEP_CAP_MS as u32);
    }

    #[test]
    #[ignore = "a picture for the README"]
    fn picture_timer() {
        let mut panel = TimerPanel::new();
        panel.store = TimerSetting::default();
        panel.state = TimerState::new(&panel.store);
        panel.sync_alarm_fields();
        panel.rearm_alarm(Local::now().naive_local());
        panel.state.select_preset(25);
        crate::ui::painter::shot::tab(PanelId::Timer, |p, area, hits| panel.draw(p, area, hits));
    }

    #[test]
    fn every_timer_icon_tip_has_a_translation() {
        for tip in [TimerTip::PreviousPresets, TimerTip::NextPresets] {
            let key = timer_tip_key(tip);
            assert!(!key.is_empty());
            for language in [i18n::Language::Ja, i18n::Language::En, i18n::Language::Ko] {
                let text = i18n::text_in(language, key);
                assert!(!text.is_empty(), "{language:?} {key}");
                assert_ne!(text, key, "{language:?} {key}");
            }
        }
    }
}