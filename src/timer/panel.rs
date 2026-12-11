//! Timer タブ。残り時間・プリセット・開始/一時停止/リセット・
//! ポモドーロを、開いている間は 250 ms ごとに描き直す。
//!
//! 計測は Windows の uptime clock 上の終端時刻で行う。タブが閉じていても
//! App の背景 tick が `TimerTick` を届けるので、UI スレッドを止めずに
//! 終了を検知できる。

use windows::Win32::System::Diagnostics::Debug::MessageBeep;
use windows::Win32::UI::WindowsAndMessaging::MB_ICONINFORMATION;

use super::{Mode, Phase, TimerSetting, TimerState, now_ms, remaining_text};
use crate::config::Rgba;
use crate::events::AppEvent;
use crate::i18n::{self, key};
use crate::layout::RectF;
use crate::log;
use crate::panels::{Ctx, Panel, PanelId, StripIndicator};
use crate::popups::PopupKind;
use crate::ui::hit::{Action, HitRegion};
use crate::ui::painter::{Align, Painter, TextStyle};

const TICK_MS: u32 = 250;
/// The closed island only needs to notice the end, not every second.
const BACKGROUND_TICK_MS: u32 = 500;
const WARNING: Rgba = Rgba(0xFF, 0x6B, 0x6B, 0xFF);
const PAUSED: Rgba = Rgba(0xE4, 0xE4, 0x00, 0xFF);
const ACCENT: Rgba = Rgba(0x2B, 0xE4, 0xEA, 0xFF);
const WHITE_DIM: Rgba = Rgba(0xFF, 0xFF, 0xFF, 0x99);
const GLYPH_BACK: char = '\u{E76B}';
const GLYPH_FORWARD: char = '\u{E76C}';
const GLYPH_TIMER: char = '\u{E916}';

#[derive(Clone, Debug, PartialEq)]
pub enum TimerAction {
    /// A preset's length in minutes.
    Preset(u32),
    Adjust(i32),
    ToggleStart,
    Reset,
    TogglePomodoro,
    ScrollPresets(i32),
}

pub struct TimerPanel {
    store: TimerSetting,
    state: TimerState,
    loaded: bool,
    popups: Vec<PopupKind>,
    preset_row: RectF,
    preset_scroll: f32,
    preset_max_scroll: f32,
    over_presets: bool,
    /// The flash was on at the last background tick, so the last redraw
    /// happens when it ends.
    flash_drawn: bool,
}

impl TimerPanel {
    pub fn new() -> Self {
        let store = TimerSetting::default();
        let state = TimerState::new(&store);
        TimerPanel {
            store,
            state,
            loaded: false,
            popups: Vec::new(),
            preset_row: RectF::default(),
            preset_scroll: 0.0,
            preset_max_scroll: 0.0,
            over_presets: false,
            flash_drawn: false,
        }
    }

    fn ensure_loaded(&mut self) {
        if self.loaded {
            return;
        }
        self.store = TimerSetting::load(TimerSetting::file_path());
        self.state = TimerState::new(&self.store);
        self.loaded = true;
    }

    fn save(&self) {
        if let Err(e) = self.store.save() {
            log::debug(&format!("keeping the timer settings failed: {e}"));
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

    fn draw_presets(&mut self, p: &mut Painter, row: RectF, hits: &mut Vec<HitRegion>) {
        let presets = self.store.enabled_presets();
        if presets.is_empty() {
            self.preset_max_scroll = 0.0;
            return;
        }
        let theme = p.theme.clone();
        let style = TextStyle { size: 11.0, weight: 500, color: theme.text, ..TextStyle::default() };
        let labels: Vec<String> = presets.iter().map(|preset| minutes_label(preset.minutes())).collect();
        let widths: Vec<f32> = labels
            .iter()
            .map(|label| (p.text_width(label, &style) + 18.0).clamp(38.0, 96.0))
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
            }
        }

        let mut x = view.x - self.preset_scroll;
        for (preset, (label, width)) in presets.iter().zip(labels.iter().zip(widths.iter())) {
            let chip = RectF { x, y: row.y, w: *width, h: row.h };
            // Only a chip wholly inside the viewport is drawn: the painter
            // has no clip rectangle, and text must not spill into the arrows.
            if chip.x >= view.x - 0.5 && chip.x + chip.w <= view.x + view.w + 0.5 {
                let selected = self.state.mode == Mode::Countdown && self.state.timer.minutes == preset.minutes();
                let bg = if selected {
                    Rgba(theme.accent.0, theme.accent.1, theme.accent.2, 0x38)
                } else {
                    Rgba(theme.text.0, theme.text.1, theme.text.2, 0x10)
                };
                p.round_rect(chip, chip.h / 2.0, bg);
                let color = if selected { theme.accent } else { theme.text };
                p.text(label, chip, &TextStyle { color, align: Align::Center, ..style });
                hits.push(HitRegion {
                    rect: chip,
                    action: Action::Timer(TimerAction::Preset(preset.minutes())),
                    drag: false,
                });
            }
            x += width + gap;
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
                let button = RectF { x, y: row.y, w: 46.0, h: row.h };
                p.round_rect(button, button.h / 2.0, Rgba(theme.text.0, theme.text.1, theme.text.2, 0x10));
                p.text(
                    &label,
                    button,
                    &TextStyle { size: 11.0, weight: 500, color: theme.text, align: Align::Center, ..TextStyle::default() },
                );
                hits.push(HitRegion { rect: button, action: Action::Timer(TimerAction::Adjust(delta)), drag: false });
                x += button.w + 4.0;
            }
        }
        let text = if self.state.mode == Mode::Pomodoro {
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
        let pomodoro_w = 130.0;
        let reset_w = 80.0;
        let gap = 8.0;
        let pomodoro = RectF { x: row.x + row.w - pomodoro_w, w: pomodoro_w, ..row };
        let reset = RectF { x: pomodoro.x - gap - reset_w, w: reset_w, ..row };
        let start = RectF { x: row.x, w: (reset.x - gap - row.x).max(0.0), ..row };

        let label = if self.state.is_running() {
            i18n::text(key::TIMER_PAUSE)
        } else if matches!(self.state.timer.state, crate::widgets::timer::State::Paused { .. }) {
            i18n::text(key::TIMER_RESUME)
        } else {
            i18n::text(key::TIMER_START)
        };
        button(p, start, label, TimerAction::ToggleStart, hits, true);
        button(p, reset, i18n::text(key::TIMER_RESET), TimerAction::Reset, hits, false);
        let on = self.state.mode == Mode::Pomodoro;
        let label = format!("{}: {}", i18n::text(key::TIMER_POMODORO), if on { "ON" } else { "OFF" });
        button(p, pomodoro, &label, TimerAction::TogglePomodoro, hits, on);
    }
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
    p.text(
        label,
        r,
        &TextStyle { size: 12.0, weight: 600, color, align: Align::Center, ..TextStyle::default() },
    );
    hits.push(HitRegion { rect: r, action: Action::Timer(action), drag: false });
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

fn rows(area: RectF) -> (RectF, RectF, RectF, RectF, RectF) {
    let controls = RectF { y: area.y + area.h - 32.0, h: 32.0, ..area };
    let adjust = RectF { y: controls.y - 6.0 - 24.0, h: 24.0, ..area };
    let presets = RectF { y: adjust.y - 6.0 - 26.0, h: 26.0, ..area };
    let progress = RectF {
        x: area.x + 20.0,
        y: presets.y - 8.0 - 5.0,
        w: (area.w - 40.0).max(0.0),
        h: 5.0,
    };
    let time = RectF { h: (progress.y - 2.0 - area.y).max(24.0), ..area };
    (time, progress, presets, adjust, controls)
}

impl Panel for TimerPanel {
    fn id(&self) -> PanelId {
        PanelId::Timer
    }

    fn on_open(&mut self, _ctx: &mut Ctx) {
        self.ensure_loaded();
    }

    fn on_close(&mut self, _ctx: &mut Ctx) {}

    fn draw(&mut self, p: &mut Painter, area: RectF, hits: &mut Vec<HitRegion>) {
        let now = now_ms();
        let (time_rect, progress, presets, adjust, controls) = rows(area);
        let theme = p.theme.clone();
        let remaining = self.state.remaining_ms(now);
        let warning = self.state.warning(&self.store, now);
        let flashing = self.state.flashing(now);
        let flash_on = self.state.flash_on(now);
        let done = matches!(self.state.timer.state, crate::widgets::timer::State::Done);

        let mut size = (time_rect.h * 0.62).clamp(26.0, 58.0);
        let text = remaining_text(remaining);
        let mut style = TextStyle {
            size,
            weight: 600,
            color: theme.text,
            align: Align::Center,
            mono: true,
            ..TextStyle::default()
        };
        let width = p.text_width(&text, &style);
        if width > time_rect.w - 16.0 && width > 0.0 {
            size = (size * (time_rect.w - 16.0) / width).max(18.0);
            style.size = size;
        }
        style.color = if done {
            if flashing && !flash_on { Rgba(WARNING.0, WARNING.1, WARNING.2, 0x55) } else { WARNING }
        } else if warning {
            WARNING
        } else if matches!(self.state.timer.state, crate::widgets::timer::State::Paused { .. }) {
            PAUSED
        } else {
            theme.text
        };
        p.text(&text, time_rect, &style);

        let color = if warning || done { WARNING } else { theme.accent };
        p.progress(progress, self.state.elapsed_fraction(now), color);

        self.preset_row = presets;
        self.draw_presets(p, presets, hits);
        self.draw_adjust(p, adjust, hits);
        self.draw_controls(p, controls, hits);
    }

    fn on_action(&mut self, action: &Action, _ctx: &mut Ctx) -> bool {
        let Action::Timer(action) = action else { return false };
        self.ensure_loaded();
        match *action {
            TimerAction::Preset(minutes) => self.state.select_preset(minutes),
            TimerAction::Adjust(delta) => {
                // After a Pomodoro phase the next phase is already shown, so
                // adjust that phase's length, not the one that just ended.
                if self.state.mode == Mode::Pomodoro
                    && matches!(self.state.timer.state, crate::widgets::timer::State::Done)
                {
                    self.state.timer.minutes = self.state.pomodoro.minutes(&self.store);
                }
                let max = if self.state.mode == Mode::Pomodoro {
                    let phase_max = match self.state.pomodoro.phase {
                        Phase::Work => 240,
                        Phase::ShortBreak => 120,
                        Phase::LongBreak => 240,
                    };
                    self.store.timer_max_minutes.min(phase_max)
                } else {
                    self.store.timer_max_minutes
                };
                if self.state.adjust(delta, max, now_ms()) && self.state.mode == Mode::Pomodoro {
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
            TimerAction::ToggleStart => self.state.start_pause(now_ms(), &self.store),
            TimerAction::Reset => self.state.reset(&self.store),
            TimerAction::TogglePomodoro => {
                let mode = match self.state.mode {
                    Mode::Countdown => Mode::Pomodoro,
                    Mode::Pomodoro => Mode::Countdown,
                };
                self.state.set_mode(mode, &self.store);
            }
            TimerAction::ScrollPresets(direction) => {
                self.preset_scroll = (self.preset_scroll + direction as f32 * 120.0)
                    .clamp(0.0, self.preset_max_scroll);
            }
        }
        true
    }

    fn on_event(&mut self, event: &AppEvent, _ctx: &mut Ctx) -> bool {
        if !matches!(event, AppEvent::TimerTick) {
            return false;
        }
        let now = now_ms();
        let finished = self.state.tick(now, &self.store);
        if finished {
            self.popups.push(PopupKind::Timer { minutes: self.state.finished_minutes });
            unsafe {
                let _ = MessageBeep(MB_ICONINFORMATION);
            }
        }
        let flashing = self.state.flashing(now);
        let changed = finished || flashing || self.flash_drawn;
        self.flash_drawn = flashing;
        changed
    }

    fn tick_ms(&self) -> Option<u32> {
        let now = now_ms();
        (self.state.is_running() || self.state.flashing(now)).then_some(TICK_MS)
    }

    fn background_tick_ms(&self) -> Option<u32> {
        let now = now_ms();
        (self.state.is_running() || self.state.flashing(now)).then_some(BACKGROUND_TICK_MS)
    }

    fn on_hover(&mut self, x: f32, y: f32, _ctx: &mut Ctx) -> bool {
        self.over_presets = self.preset_row.contains(x, y);
        false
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

    fn strip_indicator(&self) -> Option<StripIndicator> {
        let now = now_ms();
        let color = if matches!(self.state.timer.state, crate::widgets::timer::State::Done) {
            if self.state.flash_on(now) { WARNING } else { WHITE_DIM }
        } else if self.state.is_running() {
            ACCENT
        } else if matches!(self.state.timer.state, crate::widgets::timer::State::Paused { .. }) {
            PAUSED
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
    #[ignore = "a picture for the README"]
    fn picture_timer() {
        let mut panel = TimerPanel::new();
        panel.loaded = true;
        panel.state.select_preset(25);
        crate::ui::painter::shot::tab(PanelId::Timer, |p, area, hits| panel.draw(p, area, hits));
    }
}