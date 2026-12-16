//! The calendar's event editor, drawn inside the open island. It edits the
//! same fields as the first generation's event window; the storage layer keeps
//! fields it does not know.

use chrono::{Datelike, Local, NaiveDateTime, Timelike};
use windows::Win32::Foundation::HWND;
use windows::Win32::UI::Input::KeyboardAndMouse::{GetKeyState, VIRTUAL_KEY, VK_SHIFT, VK_TAB};

use super::dates::Day;
use super::panel::{CalAction, category_colour, on_accent};
use super::store::{self, CalendarEvent, ReminderKind};
use super::text;
use crate::i18n::{self, key};
use crate::layout::RectF;
use crate::panels::Ctx;
use crate::ui::field::Field;
use crate::ui::hit::{Action, HitRegion};
use crate::ui::painter::{
    Align, Painter, TextStyle, draw_label_button, label_button_width_for,
};
use crate::ui::textbox::TextBox;

const PAD: f32 = 16.0;
const LABEL_W: f32 = 74.0;
const ROW: f32 = 30.0;
const HEAD_H: f32 = 32.0;
const BUTTON_H: f32 = 30.0;
const SMALL: f32 = 26.0;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum EditorAction {
    Block,
    Close,
    Save,
    FocusTitle,
    FocusDate,
    FocusStart,
    FocusEnd,
    FocusCustomTime,
    FocusMemo,
    ToggleAllDay,
    NextCategory,
    NextReminder,
    DateBy(i64),
    Today,
    Tomorrow,
    CustomDateBy(i64),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Focus {
    None,
    Title,
    Date,
    Start,
    End,
    CustomTime,
    Memo,
}

pub enum EditorOutcome {
    None,
    Changed,
    Close,
    Save(CalendarEvent),
}

pub struct Editor {
    event: CalendarEvent,
    is_new: bool,
    title: Field,
    date: Field,
    start: Field,
    end: Field,
    custom_time: Field,
    memo: TextBox,
    focus: Focus,
    field_pressed: bool,
    custom_date: Day,
    error: Option<String>,
    memo_rect: RectF,
    scroll: f32,
    scroll_max: f32,
    body_area: RectF,
    original_schedule: (Day, bool, String, ReminderKind, Option<NaiveDateTime>),
}

impl Editor {
    pub fn new_event(date: Day) -> Editor {
        let event = CalendarEvent::new(date);
        Editor::of(event, true)
    }

    pub fn edit(event: &CalendarEvent) -> Editor {
        Editor::of(event.clone(), false)
    }

    fn of(event: CalendarEvent, is_new: bool) -> Editor {
        let mut title = Field::default();
        title.text = event.title.clone();
        let mut date = Field::default();
        date.text = date_text(event.date);
        let mut start = Field::default();
        start.text = event.start_time.clone();
        let mut end = Field::default();
        end.text = event.end_time.clone();
        let mut custom_time = Field::default();
        let custom_date = event
            .reminder_time
            .map(|t| Day {
                year: t.year(),
                month: t.month() as u8,
                day: t.day() as u8,
            })
            .unwrap_or(event.date);
        if let Some(t) = event.reminder_time {
            custom_time.text = format!("{:02}:{:02}", t.hour(), t.minute());
        } else {
            custom_time.text = if event.is_all_day {
                "09:00".into()
            } else {
                event.start_time.clone()
            };
        }
        let mut memo = TextBox::default();
        memo.set(&event.memo);
        let original_schedule = (
            event.date,
            event.is_all_day,
            event.start_time.clone(),
            event.reminder_kind,
            event.reminder_time,
        );
        Editor {
            event,
            is_new,
            title,
            date,
            start,
            end,
            custom_time,
            memo,
            focus: Focus::None,
            field_pressed: false,
            custom_date,
            error: None,
            memo_rect: RectF::default(),
            scroll: 0.0,
            scroll_max: 0.0,
            body_area: RectF::default(),
            original_schedule,
        }
    }

    pub fn is_new(&self) -> bool {
        self.is_new
    }

    pub fn release(&mut self) {
        self.title.release();
        self.date.release();
        self.start.release();
        self.end.release();
        self.custom_time.release();
        self.memo.keys.release();
        self.focus = Focus::None;
    }

    pub fn has_keyboard(&self) -> bool {
        self.title.has_keyboard()
            || self.date.has_keyboard()
            || self.start.has_keyboard()
            || self.end.has_keyboard()
            || self.custom_time.has_keyboard()
            || self.memo.keys.has_keyboard()
    }

    /// The focused field's caret, for the IME's composition window.
    pub fn caret_rect(&self) -> Option<RectF> {
        match self.focus {
            Focus::None => None,
            Focus::Title => self.title.caret_rect(),
            Focus::Date => self.date.caret_rect(),
            Focus::Start => self.start.caret_rect(),
            Focus::End => self.end.caret_rect(),
            Focus::CustomTime => self.custom_time.caret_rect(),
            Focus::Memo => self.memo.caret_rect(),
        }
    }

    /// The field a newly opened editor starts in.
    pub fn focus_default(&mut self, hwnd: HWND) {
        self.focus_title(hwnd);
    }

    fn focus_title(&mut self, hwnd: HWND) {
        self.release();
        self.title.focus(hwnd);
        self.focus = Focus::Title;
    }

    fn focus_date(&mut self, hwnd: HWND) {
        self.release();
        self.date.focus(hwnd);
        self.focus = Focus::Date;
    }

    fn focus_start(&mut self, hwnd: HWND) {
        self.release();
        self.start.focus(hwnd);
        self.focus = Focus::Start;
    }

    fn focus_end(&mut self, hwnd: HWND) {
        self.release();
        self.end.focus(hwnd);
        self.focus = Focus::End;
    }

    fn focus_custom_time(&mut self, hwnd: HWND) {
        self.release();
        self.custom_time.focus(hwnd);
        self.focus = Focus::CustomTime;
    }

    fn focus_memo(&mut self, hwnd: HWND) {
        self.release();
        self.memo.keys.focus(hwnd);
        self.focus = Focus::Memo;
    }

    fn focus(&mut self, focus: Focus, hwnd: HWND) {
        match focus {
            Focus::None => self.release(),
            Focus::Title => self.focus_title(hwnd),
            Focus::Date => self.focus_date(hwnd),
            Focus::Start => self.focus_start(hwnd),
            Focus::End => self.focus_end(hwnd),
            Focus::CustomTime => self.focus_custom_time(hwnd),
            Focus::Memo => self.focus_memo(hwnd),
        }
    }

    /// Tab / Shift+Tab: the next field in the order they are drawn,
    /// skipping the time fields on an all-day event and the reminder
    /// time unless it is shown. The memo is last; Tab there cycles on
    /// instead of inserting a tab character.
    fn cycle_focus(&mut self, forward: bool, hwnd: HWND) {
        let next = next_focus(
            self.focus,
            forward,
            self.event.is_all_day,
            self.event.reminder_kind == ReminderKind::Custom,
        );
        self.focus(next, hwnd);
    }

    fn cycle_category(&mut self) {
        const CANONICAL: [&str; 3] = ["個人", "仕事", "重要"];
        let next = match CANONICAL.iter().position(|c| *c == self.event.category) {
            Some(at) => CANONICAL[(at + 1) % CANONICAL.len()],
            None => CANONICAL[0],
        };
        self.event.category = next.to_string();
    }

    fn cycle_reminder(&mut self) {
        let choices = self.event.reminder_kind.available(self.event.is_all_day);
        let at = choices
            .iter()
            .position(|k| *k == self.event.reminder_kind)
            .unwrap_or(0);
        self.event.reminder_kind = choices[(at + 1) % choices.len()];
        if self.event.reminder_kind == ReminderKind::Custom && self.event.reminder_time.is_none() {
            self.event.reminder_time = Some(self.default_reminder_time());
            self.custom_date = self.event.date;
            self.custom_time.text = text::time(self.default_reminder_time());
        }
        self.error = None;
    }

    fn default_reminder_time(&self) -> NaiveDateTime {
        let time = if self.event.is_all_day {
            "09:00"
        } else {
            self.start.text.as_str()
        };
        let (h, m) = store::parse_hhmm(time).unwrap_or((9, 0));
        chrono::NaiveDate::from_ymd_opt(
            self.event.date.year,
            self.event.date.month.into(),
            self.event.date.day.into(),
        )
        .and_then(|d| d.and_hms_opt(h, m, 0))
        .unwrap_or_else(|| Local::now().naive_local())
    }

    fn set_all_day(&mut self, all_day: bool) {
        if self.event.is_all_day == all_day {
            return;
        }
        self.event.is_all_day = all_day;
        if all_day {
            self.start.text.clear();
            self.end.text.clear();
        } else if self.start.text.trim().is_empty() && self.end.text.trim().is_empty() {
            let now = Local::now();
            let start = now.hour();
            let end = (start + 1).min(23);
            self.start.text = format!("{start:02}:00");
            self.end.text = format!("{end:02}:{}", if start == 23 { "59" } else { "00" });
        }
        if !self
            .event
            .reminder_kind
            .available(all_day)
            .contains(&self.event.reminder_kind)
        {
            self.event.reminder_kind = ReminderKind::None;
            self.event.reminder_time = None;
        }
        self.error = None;
    }

    fn save(&mut self) -> EditorOutcome {
        self.error = None;
        let title = self.title.text.trim().to_string();
        if title.is_empty() {
            self.error = Some(i18n::text(key::CALENDAR_TITLE_REQUIRED).to_string());
            return EditorOutcome::Changed;
        }
        let Some(date) = parse_date_text(&self.date.text) else {
            self.error = Some(i18n::text(key::CALENDAR_BAD_DATE).to_string());
            return EditorOutcome::Changed;
        };
        let mut start = String::new();
        let mut end = String::new();
        if !self.event.is_all_day {
            let Some(s) = store::normalize_time(&self.start.text) else {
                self.error = Some(i18n::text(key::CALENDAR_TIME_INVALID).to_string());
                return EditorOutcome::Changed;
            };
            start = s;
            if !self.end.text.trim().is_empty() {
                let Some(e) = store::normalize_time(&self.end.text) else {
                    self.error = Some(i18n::text(key::CALENDAR_TIME_INVALID).to_string());
                    return EditorOutcome::Changed;
                };
                if e < start {
                    self.error = Some(i18n::text(key::CALENDAR_END_BEFORE_START).to_string());
                    return EditorOutcome::Changed;
                }
                end = e;
            }
        }
        if self.event.reminder_kind == ReminderKind::Custom {
            if self.event.reminder_time.is_none() {
                self.event.reminder_time = Some(self.default_reminder_time());
            }
            let Some((h, m)) = store::parse_hhmm(&self.custom_time.text) else {
                self.error = Some(i18n::text(key::CALENDAR_TIME_INVALID).to_string());
                return EditorOutcome::Changed;
            };
            self.event.reminder_time = chrono::NaiveDate::from_ymd_opt(
                self.custom_date.year,
                self.custom_date.month.into(),
                self.custom_date.day.into(),
            )
            .and_then(|d| d.and_hms_opt(h, m, 0));
        } else {
            self.event.reminder_time = None;
        }
        self.event.title = title;
        self.event.date = date;
        self.event.start_time = start;
        self.event.end_time = end;
        self.event.memo = self.memo.text().to_string();
        self.event.update_time = Some(Local::now().naive_local());
        if !self.is_new {
            let now_schedule = (
                self.event.date,
                self.event.is_all_day,
                self.event.start_time.clone(),
                self.event.reminder_kind,
                self.event.reminder_time,
            );
            if now_schedule != self.original_schedule {
                self.event.last_reminder_key.clear();
            }
        }
        EditorOutcome::Save(self.event.clone())
    }

    pub fn on_action(&mut self, action: &EditorAction, ctx: &mut Ctx) -> EditorOutcome {
        match action {
            EditorAction::Block => EditorOutcome::None,
            EditorAction::Close => EditorOutcome::Close,
            EditorAction::Save => self.save(),
            EditorAction::FocusTitle => {
                self.focus_title(ctx.hwnd);
                EditorOutcome::Changed
            }
            EditorAction::FocusDate => {
                self.focus_date(ctx.hwnd);
                EditorOutcome::Changed
            }
            EditorAction::FocusStart if !self.event.is_all_day => {
                self.focus_start(ctx.hwnd);
                EditorOutcome::Changed
            }
            EditorAction::FocusEnd if !self.event.is_all_day => {
                self.focus_end(ctx.hwnd);
                EditorOutcome::Changed
            }
            EditorAction::FocusCustomTime if self.event.reminder_kind == ReminderKind::Custom => {
                self.focus_custom_time(ctx.hwnd);
                EditorOutcome::Changed
            }
            EditorAction::FocusMemo => {
                self.focus_memo(ctx.hwnd);
                EditorOutcome::Changed
            }
            EditorAction::ToggleAllDay => {
                self.release();
                self.set_all_day(!self.event.is_all_day);
                EditorOutcome::Changed
            }
            EditorAction::NextCategory => {
                self.release();
                self.cycle_category();
                EditorOutcome::Changed
            }
            EditorAction::NextReminder => {
                self.release();
                self.cycle_reminder();
                EditorOutcome::Changed
            }
            EditorAction::DateBy(days) => {
                self.release();
                self.event.date = Day::from_number(self.event.date.number() + days);
                self.date.text = date_text(self.event.date);
                EditorOutcome::Changed
            }
            EditorAction::Today => {
                self.release();
                self.event.date = Day::today();
                self.date.text = date_text(self.event.date);
                EditorOutcome::Changed
            }
            EditorAction::Tomorrow => {
                self.release();
                self.event.date = Day::from_number(Day::today().number() + 1);
                self.date.text = date_text(self.event.date);
                EditorOutcome::Changed
            }
            EditorAction::CustomDateBy(days) => {
                self.release();
                self.custom_date = Day::from_number(self.custom_date.number() + days);
                self.event.reminder_time = None;
                EditorOutcome::Changed
            }
            _ => EditorOutcome::None,
        }
    }

    /// True when a key or character was for the editor.
    pub fn on_wheel(&mut self, delta: i32) -> bool {
        if self.scroll_max <= 0.0 {
            return false;
        }
        let old = self.scroll;
        self.scroll =
            (self.scroll - delta as f32 / 120.0 * ROW).clamp(0.0, self.scroll_max);
        self.scroll != old
    }

    fn focused_field(&mut self) -> Option<&mut Field> {
        match self.focus {
            Focus::Title => Some(&mut self.title),
            Focus::Date => Some(&mut self.date),
            Focus::Start => Some(&mut self.start),
            Focus::End => Some(&mut self.end),
            Focus::CustomTime => Some(&mut self.custom_time),
            Focus::None | Focus::Memo => None,
        }
    }

    pub fn on_char(&mut self, c: char, ctx: &mut Ctx) -> EditorOutcome {
        if c == '\t' {
            // Tab moved the focus in `on_key`; the character that follows
            // it must not land in the field (above all, the memo).
            return EditorOutcome::Changed;
        }
        if self.focus == Focus::None {
            return EditorOutcome::None;
        }
        if c == '\u{1b}' {
            return EditorOutcome::Close;
        }
        if self.focus == Focus::Memo {
            self.memo.on_char(c, ctx.hwnd);
            return EditorOutcome::Changed;
        }
        if c == '\r' {
            return self.save();
        }
        let Some(field) = self.focused_field() else {
            return EditorOutcome::None;
        };
        field.on_char(c, ctx.hwnd);
        self.error = None;
        EditorOutcome::Changed
    }

    pub fn on_key(&mut self, key: VIRTUAL_KEY, hwnd: HWND) -> bool {
        if key == VK_TAB {
            let forward = unsafe { GetKeyState(i32::from(VK_SHIFT.0)) >= 0 };
            self.cycle_focus(forward, hwnd);
            return true;
        }
        match self.focus {
            Focus::None => false,
            Focus::Memo => self.memo.on_key(key),
            _ => self.focused_field().is_some_and(|field| field.on_key(key)),
        }
    }

    pub fn on_press(&mut self, x: f32, y: f32, ctx: &mut Ctx) -> bool {
        if self.title.press(x, y) {
            self.focus_title(ctx.hwnd);
            self.field_pressed = true;
            return true;
        }
        if self.date.press(x, y) {
            self.focus_date(ctx.hwnd);
            self.field_pressed = true;
            return true;
        }
        self.field_pressed = false;
        if !self.memo_rect.contains(x, y) {
            return false;
        }
        self.focus_memo(ctx.hwnd);
        self.memo.press(x, y)
    }

    pub fn on_press_move(&mut self, x: f32, y: f32) {
        if self.field_pressed {
            if let Some(field) = self.focused_field() {
                field.drag(x, y);
            }
        } else {
            self.memo.drag(x, y);
        }
    }

    fn label(&self, p: &mut Painter, r: RectF, text: &str) {
        let theme = p.theme.clone();
        p.text(
            text,
            r,
            &TextStyle {
                size: 11.5,
                color: theme.subtext,
                align: Align::Right,
                ..TextStyle::default()
            },
        );
    }

    fn value_box(&self, p: &mut Painter, r: RectF, active: bool) {
        let t = p.theme.text;
        p.round_rect(
            r,
            6.0,
            crate::config::Rgba(t.0, t.1, t.2, if active { 0x28 } else { 0x12 }),
        );
        if active {
            let a = p.theme.accent;
            p.round_rect(
                RectF {
                    y: r.y + r.h - 2.0,
                    h: 2.0,
                    ..r
                },
                1.0,
                crate::config::Rgba(a.0, a.1, a.2, if p.theme.is_light() { 0xFF } else { 0xB0 }),
            );
        }
    }

    fn button(&self, p: &mut Painter, r: RectF, label: &str, accent: bool) {
        let theme = p.theme.clone();
        let (fill, text) = if accent {
            (theme.accent, on_accent(theme.accent))
        } else {
            let t = theme.text;
            (crate::config::Rgba(t.0, t.1, t.2, 0x18), theme.text)
        };
        p.round_rect(r, 7.0, fill);
        draw_label_button(
            p,
            r,
            label,
            &TextStyle {
                size: 12.0,
                weight: 600,
                color: text,
                align: Align::Center,
                ..TextStyle::default()
            },
        );
    }

    fn hit(hits: &mut Vec<HitRegion>, rect: RectF, action: EditorAction) {
        hits.push(HitRegion {
            rect,
            action: Action::Cal(CalAction::Editor(action)),
            drag: false,
        });
    }

    pub fn draw(&mut self, p: &mut Painter, area: RectF, hits: &mut Vec<HitRegion>) {
        let theme = p.theme.clone();
        // The editor is modal: clicks beside it must not reach the month.
        p.round_rect(area, 0.0, crate::config::Rgba(0, 0, 0, 0x99));
        Self::hit(hits, area, EditorAction::Block);
        let w = (area.w - 24.0).clamp(300.0, 520.0).min(area.w);
        let h = (area.h - 16.0).clamp(260.0, 450.0).min(area.h);
        let r = RectF {
            x: area.x + (area.w - w) / 2.0,
            y: area.y + (area.h - h) / 2.0,
            w,
            h,
        };
        p.round_rect(
            r,
            14.0,
            crate::config::Rgba(theme.tint.0, theme.tint.1, theme.tint.2, 0xF4),
        );
        p.round_rect(
            RectF { h: 1.0, ..r },
            0.5,
            crate::config::Rgba(theme.text.0, theme.text.1, theme.text.2, 0x20),
        );

        let title = if self.is_new {
            key::CALENDAR_ADD_EVENT
        } else {
            key::CALENDAR_EDIT_EVENT
        };
        p.text(
            i18n::text(title),
            RectF {
                x: r.x + PAD,
                y: r.y + 5.0,
                w: r.w - 56.0,
                h: HEAD_H - 6.0,
            },
            &TextStyle {
                size: 14.0,
                weight: 600,
                color: theme.text,
                ..TextStyle::default()
            },
        );
        let close = RectF {
            x: r.x + r.w - 36.0,
            y: r.y + 6.0,
            w: 26.0,
            h: 24.0,
        };
        p.icon('\u{E711}', close, 11.0, theme.subtext);
        Self::hit(hits, close, EditorAction::Close);

        let compact = r.h < 260.0;
        let error_h = if self.error.is_some() { 18.0 } else { 0.0 };
        let custom_h = if self.event.reminder_kind == ReminderKind::Custom {
            ROW
        } else {
            0.0
        };
        let y0 = r.y + HEAD_H + 7.0;
        let memo_h = if compact {
            60.0
        } else {
            (r.y + r.h - 42.0 - error_h - (y0 + 6.0 * ROW + custom_h) - 6.0).max(44.0)
        };
        let content_h = 6.0 * ROW + custom_h + memo_h + error_h + 5.0;
        let viewport = RectF {
            x: r.x,
            y: r.y + HEAD_H,
            w: r.w,
            h: (r.y + r.h - BUTTON_H - 10.0 - 6.0 - r.y - HEAD_H).max(0.0),
        };
        self.body_area = viewport;
        self.scroll_max = (content_h - viewport.h).max(0.0);
        self.scroll = self.scroll.clamp(0.0, self.scroll_max);
        p.push_clip(viewport);
        let mut y = y0 - self.scroll;
        let label_x = r.x + PAD;
        let value_x = r.x + PAD + LABEL_W;
        let value_w = r.w - PAD * 2.0 - LABEL_W;
        let label = |this: &Self, p: &mut Painter, y: f32, text: &str| {
            this.label(
                p,
                RectF {
                    x: label_x,
                    y,
                    w: LABEL_W - 10.0,
                    h: ROW,
                },
                text,
            );
        };
        let row = |y: f32| RectF {
            x: value_x,
            y,
            w: value_w,
            h: ROW - 3.0,
        };

        // Date, with first generation's Today and Tomorrow shortcuts.
        label(self, p, y, i18n::text(key::CALENDAR_DATE));
        let date = row(y);
        let shortcut_style = TextStyle {
            size: 12.0,
            weight: 600,
            ..TextStyle::default()
        };
        let today_label = i18n::text(key::CALENDAR_TODAY);
        let tomorrow_label = i18n::text(key::CALENDAR_TOMORROW);
        let today_w = label_button_width_for(p, today_label, &shortcut_style, 10.0, false);
        let tomorrow_w =
            label_button_width_for(p, tomorrow_label, &shortcut_style, 10.0, false);
        let shortcuts_w = today_w + 4.0 + tomorrow_w;
        let main = RectF {
            w: (date.w - shortcuts_w - 6.0).max(0.0),
            ..date
        };
        self.value_box(p, main, self.focus == Focus::Date);
        let minus = RectF {
            x: main.x + 4.0,
            y: main.y + 2.0,
            w: SMALL,
            h: main.h - 4.0,
        };
        let plus = RectF {
            x: main.x + main.w - SMALL - 4.0,
            y: main.y + 2.0,
            w: SMALL,
            h: main.h - 4.0,
        };
        p.text(
            "−",
            minus,
            &TextStyle {
                size: 15.0,
                color: theme.text,
                align: Align::Center,
                ..TextStyle::default()
            },
        );
        p.text(
            "+",
            plus,
            &TextStyle {
                size: 15.0,
                color: theme.text,
                align: Align::Center,
                ..TextStyle::default()
            },
        );
        Self::hit(hits, minus, EditorAction::DateBy(-1));
        Self::hit(hits, plus, EditorAction::DateBy(1));
        let date_text_r = RectF {
            x: minus.x + minus.w + 3.0,
            w: plus.x - minus.x - minus.w - 6.0,
            ..main
        };
        self.date.draw(p, date_text_r, "YYYY-MM-DD", 11.0);
        Self::hit(hits, date_text_r, EditorAction::FocusDate);
        let mut shortcut = RectF {
            x: main.x + main.w + 6.0,
            y: date.y,
            w: today_w,
            h: date.h,
        };
        self.button(p, shortcut, today_label, false);
        Self::hit(hits, shortcut, EditorAction::Today);
        shortcut.x += today_w + 4.0;
        shortcut.w = tomorrow_w;
        self.button(p, shortcut, tomorrow_label, false);
        Self::hit(hits, shortcut, EditorAction::Tomorrow);
        y += ROW;

        label(self, p, y, i18n::text(key::CALENDAR_TITLE));
        let title_r = row(y);
        self.value_box(p, title_r, self.focus == Focus::Title);
        // Only the sides: the field centres its line in the row, and a
        // shorter rect would clip large text.
        let title_inner = RectF { x: title_r.x + 8.0, w: (title_r.w - 16.0).max(0.0), ..title_r };
        self.title.draw(p, title_inner, "", 12.5);
        Self::hit(hits, title_r, EditorAction::FocusTitle);
        y += ROW;

        label(self, p, y, i18n::text(key::CALENDAR_ALL_DAY));
        let all = RectF { w: 120.0, ..row(y) };
        let on = self.event.is_all_day;
        let t = theme.text;
        p.round_rect(all, 6.0, crate::config::Rgba(t.0, t.1, t.2, 0x12));
        p.round_rect(
            RectF {
                x: all.x + 7.0,
                y: all.y + 6.0,
                w: 16.0,
                h: 16.0,
            },
            4.0,
            if on {
                theme.accent
            } else {
                crate::config::Rgba(t.0, t.1, t.2, 0x28)
            },
        );
        if on {
            p.icon(
                '\u{E73E}',
                RectF {
                    x: all.x + 7.0,
                    y: all.y + 6.0,
                    w: 16.0,
                    h: 16.0,
                },
                9.0,
                on_accent(theme.accent),
            );
        }
        p.text(
            i18n::text(key::CALENDAR_ALL_DAY),
            RectF {
                x: all.x + 30.0,
                w: all.w - 34.0,
                ..all
            },
            &TextStyle {
                size: 12.0,
                color: theme.text,
                ..TextStyle::default()
            },
        );
        Self::hit(hits, all, EditorAction::ToggleAllDay);
        y += ROW;

        let time_label = format!(
            "{} / {}",
            i18n::text(key::CALENDAR_START),
            i18n::text(key::CALENDAR_END)
        );
        label(self, p, y, &time_label);
        let time_row = row(y);
        let half = (time_row.w - 8.0) / 2.0;
        let start_r = RectF {
            w: half,
            ..time_row
        };
        let end_r = RectF {
            x: time_row.x + half + 8.0,
            w: half,
            ..time_row
        };
        for (r, focused) in [
            (start_r, self.focus == Focus::Start),
            (end_r, self.focus == Focus::End),
        ] {
            self.value_box(p, r, focused && !self.event.is_all_day);
        }
        let hint = if self.event.is_all_day {
            i18n::text(key::CALENDAR_ALL_DAY)
        } else {
            "HH:mm"
        };
        let time_style = TextStyle {
            size: 12.0,
            color: if self.event.is_all_day {
                theme.subtext
            } else {
                theme.text
            },
            align: Align::Center,
            ..TextStyle::default()
        };
        p.text(
            if self.start.text.is_empty() {
                hint
            } else {
                &self.start.text
            },
            start_r,
            &time_style,
        );
        p.text(
            if self.end.text.is_empty() {
                hint
            } else {
                &self.end.text
            },
            end_r,
            &time_style,
        );
        if self.event.is_all_day {
            p.text(
                "−",
                RectF {
                    x: start_r.x + start_r.w - 4.0,
                    w: 12.0,
                    ..start_r
                },
                &time_style,
            );
        } else {
            Self::hit(hits, start_r, EditorAction::FocusStart);
            Self::hit(hits, end_r, EditorAction::FocusEnd);
        }
        y += ROW;

        label(self, p, y, i18n::text(key::CALENDAR_CATEGORY));
        let cat = row(y);
        self.value_box(p, cat, false);
        let colour = category_colour(&self.event.category);
        p.round_rect(
            RectF {
                x: cat.x + 9.0,
                y: cat.y + 8.0,
                w: 12.0,
                h: 12.0,
            },
            6.0,
            colour,
        );
        p.text(
            text::category(&self.event.category),
            RectF {
                x: cat.x + 29.0,
                w: cat.w - 52.0,
                ..cat
            },
            &TextStyle {
                size: 12.0,
                color: theme.text,
                ..TextStyle::default()
            },
        );
        p.icon(
            '\u{E70D}',
            RectF {
                x: cat.x + cat.w - 28.0,
                w: 20.0,
                ..cat
            },
            10.0,
            theme.subtext,
        );
        Self::hit(hits, cat, EditorAction::NextCategory);
        y += ROW;

        label(self, p, y, i18n::text(key::CALENDAR_REMINDER));
        let rem = row(y);
        self.value_box(p, rem, false);
        p.text(
            text::reminder(self.event.reminder_kind),
            RectF {
                x: rem.x + 9.0,
                w: rem.w - 38.0,
                ..rem
            },
            &TextStyle {
                size: 12.0,
                color: theme.text,
                ..TextStyle::default()
            },
        );
        p.icon(
            '\u{E70D}',
            RectF {
                x: rem.x + rem.w - 28.0,
                w: 20.0,
                ..rem
            },
            10.0,
            theme.subtext,
        );
        Self::hit(hits, rem, EditorAction::NextReminder);
        y += ROW;

        if self.event.reminder_kind == ReminderKind::Custom {
            label(self, p, y, i18n::text(key::CALENDAR_REMINDER_TIME));
            let custom = row(y);
            self.value_box(p, custom, self.focus == Focus::CustomTime);
            let cm = RectF {
                x: custom.x + 3.0,
                y: custom.y + 2.0,
                w: SMALL,
                h: custom.h - 4.0,
            };
            let cp = RectF {
                x: custom.x + custom.w - SMALL - 3.0,
                y: custom.y + 2.0,
                w: SMALL,
                h: custom.h - 4.0,
            };
            p.text(
                "−",
                cm,
                &TextStyle {
                    size: 14.0,
                    color: theme.text,
                    align: Align::Center,
                    ..TextStyle::default()
                },
            );
            p.text(
                "+",
                cp,
                &TextStyle {
                    size: 14.0,
                    color: theme.text,
                    align: Align::Center,
                    ..TextStyle::default()
                },
            );
            Self::hit(hits, cm, EditorAction::CustomDateBy(-1));
            Self::hit(hits, cp, EditorAction::CustomDateBy(1));
            let time_w = 62.0;
            p.text(
                &text::date_long(self.custom_date),
                RectF {
                    x: custom.x + SMALL + 6.0,
                    w: custom.w - SMALL * 2.0 - time_w - 22.0,
                    ..custom
                },
                &TextStyle {
                    size: 11.5,
                    color: theme.text,
                    align: Align::Center,
                    ..TextStyle::default()
                },
            );
            let time_r = RectF {
                x: custom.x + custom.w - time_w - SMALL - 6.0,
                w: time_w,
                ..custom
            };
            p.text(
                if self.custom_time.text.is_empty() {
                    "HH:mm"
                } else {
                    &self.custom_time.text
                },
                time_r,
                &TextStyle {
                    size: 12.0,
                    color: theme.text,
                    align: Align::Center,
                    ..TextStyle::default()
                },
            );
            Self::hit(hits, time_r, EditorAction::FocusCustomTime);
            y += ROW;
        }

        label(self, p, y, i18n::text(key::CALENDAR_MEMO));
        let memo = RectF {
            x: value_x,
            y,
            w: value_w,
            h: memo_h,
        };
        self.value_box(p, memo, self.focus == Focus::Memo);
        self.memo_rect = clip_rect(memo.inset(5.0), viewport);
        if self.memo_rect.w > 0.0 && self.memo_rect.h > 0.0 {
            self.memo
                .draw(p, self.memo_rect, i18n::text(key::CALENDAR_MEMO), 12.0);
            Self::hit(hits, self.memo_rect, EditorAction::FocusMemo);
        }
        y += memo_h + 5.0;

        if let Some(error) = &self.error {
            p.text(
                error,
                RectF {
                    x: value_x,
                    y,
                    w: value_w,
                    h: error_h,
                },
                &TextStyle {
                    size: 11.0,
                    color: if theme.is_light() {
                        crate::config::Rgba(0xB0, 0x2A, 0x24, 0xFF)
                    } else {
                        crate::config::Rgba(0xFF, 0x80, 0x78, 0xFF)
                    },
                    ..TextStyle::default()
                },
            );
        }

        p.pop_clip();
        // Fields scrolled out of the body must not take clicks.
        Self::hit(
            hits,
            RectF {
                x: r.x,
                y: r.y,
                w: r.w,
                h: HEAD_H,
            },
            EditorAction::Block,
        );
        let below = viewport.y + viewport.h;
        Self::hit(
            hits,
            RectF {
                x: r.x,
                y: below,
                w: r.w,
                h: (r.y + r.h - below).max(0.0),
            },
            EditorAction::Block,
        );
        Self::hit(hits, close, EditorAction::Close);

        let gap = 10.0;
        let cancel_label = i18n::text(key::CALENDAR_CANCEL);
        let save_label = i18n::text(key::CALENDAR_SAVE);
        let button_style = TextStyle {
            size: 12.0,
            weight: 600,
            ..TextStyle::default()
        };
        let cancel_w = label_button_width_for(p, cancel_label, &button_style, 10.0, false);
        let save_w = label_button_width_for(p, save_label, &button_style, 10.0, false);
        let buttons = RectF {
            x: r.x + (r.w - cancel_w - save_w - gap) / 2.0,
            y: r.y + r.h - BUTTON_H - 10.0,
            w: cancel_w + save_w + gap,
            h: BUTTON_H,
        };
        let cancel = RectF {
            w: cancel_w,
            ..buttons
        };
        let save = RectF {
            x: buttons.x + cancel_w + gap,
            w: save_w,
            ..buttons
        };
        self.button(p, cancel, cancel_label, false);
        self.button(p, save, save_label, true);
        Self::hit(hits, cancel, EditorAction::Close);
        Self::hit(hits, save, EditorAction::Save);
    }
}

/// The field Tab (or Shift+Tab) moves to from `current`, in drawn order:
/// date, title, start, end, reminder time, memo.
fn next_focus(current: Focus, forward: bool, all_day: bool, custom_reminder: bool) -> Focus {
    let mut order = vec![Focus::Date, Focus::Title];
    if !all_day {
        order.extend([Focus::Start, Focus::End]);
    }
    if custom_reminder {
        order.push(Focus::CustomTime);
    }
    order.push(Focus::Memo);
    let Some(at) = order.iter().position(|f| *f == current) else {
        return if forward { order[0] } else { order[order.len() - 1] };
    };
    let len = order.len();
    order[if forward { (at + 1) % len } else { (at + len - 1) % len }]
}

fn clip_rect(r: RectF, clip: RectF) -> RectF {
    let left = r.x.max(clip.x);
    let top = r.y.max(clip.y);
    let right = (r.x + r.w).min(clip.x + clip.w);
    let bottom = (r.y + r.h).min(clip.y + clip.h);
    if right > left && bottom > top {
        RectF {
            x: left,
            y: top,
            w: right - left,
            h: bottom - top,
        }
    } else {
        RectF::default()
    }
}

fn date_text(day: Day) -> String {
    format!("{:04}-{:02}-{:02}", day.year, day.month, day.day)
}

fn parse_date_text(text: &str) -> Option<Day> {
    let date = chrono::NaiveDate::parse_from_str(text.trim(), "%Y-%m-%d").ok()?;
    Some(Day {
        year: date.year(),
        month: date.month() as u8,
        day: date.day() as u8,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_typed_date_is_read_as_a_day() {
        assert_eq!(
            parse_date_text(" 2026-02-28 "),
            Some(Day {
                year: 2026,
                month: 2,
                day: 28,
            })
        );
        assert!(parse_date_text("2026-02-30").is_none());
        assert!(parse_date_text("28/02/2026").is_none());
    }

    #[test]
    fn tab_cycles_the_fields_in_drawn_order_and_back() {
        let next = |f, forward| next_focus(f, forward, false, false);
        assert_eq!(next(Focus::Date, true), Focus::Title);
        assert_eq!(next(Focus::Title, true), Focus::Start);
        assert_eq!(next(Focus::Start, true), Focus::End);
        assert_eq!(next(Focus::End, true), Focus::Memo);
        assert_eq!(next(Focus::Memo, true), Focus::Date, "wraps");
        assert_eq!(next(Focus::Date, false), Focus::Memo, "Shift+Tab wraps back");
        assert_eq!(next(Focus::Memo, false), Focus::End);
        assert_eq!(next(Focus::None, true), Focus::Date);
        assert_eq!(next(Focus::None, false), Focus::Memo);
    }

    #[test]
    fn tab_skips_fields_that_are_not_shown() {
        // All-day: no start/end. Custom reminder: its time joins in.
        assert_eq!(next_focus(Focus::Title, true, true, false), Focus::Memo);
        assert_eq!(next_focus(Focus::Memo, false, true, false), Focus::Title);
        assert_eq!(next_focus(Focus::End, true, false, true), Focus::CustomTime);
        assert_eq!(next_focus(Focus::CustomTime, true, false, true), Focus::Memo);
        assert_eq!(next_focus(Focus::Title, true, true, true), Focus::CustomTime);
    }

    #[test]
    fn saving_uses_the_date_that_was_typed() {
        let mut editor = Editor::new_event(Day {
            year: 2026,
            month: 1,
            day: 2,
        });
        editor.title.text = "Meeting".into();
        editor.date.text = "2026-12-25".into();
        editor.start.text = "10:30".into();
        match editor.save() {
            EditorOutcome::Save(event) => assert_eq!(
                event.date,
                Day {
                    year: 2026,
                    month: 12,
                    day: 25,
                }
            ),
            _ => panic!("the event should save"),
        }
    }
}
