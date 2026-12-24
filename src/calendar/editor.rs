//! The calendar's event editor, drawn inside the open island. It edits the
//! same fields as the first generation's event window; the storage layer keeps
//! fields it does not know.

use chrono::{Datelike, Local, NaiveDateTime, Timelike};
use windows::Win32::Foundation::HWND;
use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetKeyState, VIRTUAL_KEY, VK_DOWN, VK_ESCAPE, VK_RETURN, VK_SHIFT, VK_TAB, VK_UP,
};

use super::dates::Day;
use super::panel::{CalAction, category_colour, on_accent};
use super::source::{self, EventHome};
use super::store::{self, CalendarEvent, ReminderKind};
use super::text;
use crate::i18n::{self, key};
use crate::layout::RectF;
use crate::panels::Ctx;
use crate::ui::field::Field;
use crate::ui::hit::{Action, HitRegion};
use crate::ui::painter::{
    Align, Painter, TextStyle, draw_label_button, label_button_width_for, tab_chip_width_for,
};
use crate::ui::textbox::TextBox;

const PAD: f32 = 16.0;
const LABEL_W: f32 = 74.0;
const ROW: f32 = 30.0;
const HEAD_H: f32 = 32.0;
const BUTTON_H: f32 = 30.0;
const SMALL: f32 = 26.0;
const COMBO_ROW_H: f32 = 28.0;
const COMBO_TEXT: f32 = 12.0;
const COMBO_PAD_L: f32 = 10.0;
const COMBO_DOT: f32 = 12.0;
const COMBO_DOT_GAP: f32 = 8.0;
const COMBO_CHECK: f32 = 16.0;
const COMBO_CHECK_GAP: f32 = 6.0;
const COMBO_PAD_R: f32 = 8.0;
const COMBO_SCROLL_W: f32 = 8.0;

/// Stored category values. The list always offers these three, even when the
/// event still holds some other string from an older file.
const CANONICAL: [&str; 3] = ["個人", "仕事", "重要"];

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
    ToggleCategoryList,
    ToggleReminderList,
    PickCategory(&'static str),
    PickReminder(ReminderKind),
    /// A click that misses the open list: dismiss it and nothing else.
    CloseCombo,
    /// Where a new event is saved. Followed calendars are not a choice.
    PickHome(EventHome),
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
    /// `home` is set for a new event and is `None` when an existing one is
    /// saved back to the calendar it already lives in.
    Save {
        event: CalendarEvent,
        home: Option<EventHome>,
    },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ComboKind {
    Category,
    Reminder,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Combo {
    kind: ComboKind,
    highlight: usize,
    /// First visible row. The wheel moves this; highlight movement pulls it.
    scroll: usize,
    /// The next layout should keep `highlight` inside the window.
    follow: bool,
}

/// What Esc does. An open list wins over a focused field, so the editor stays.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum EscapeEffect {
    CloseList,
    CloseEditor,
    None,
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
    combo: Option<Combo>,
    /// Visible rows of the open list, in the same order they were drawn.
    combo_rows: Vec<RectF>,
    combo_visible: usize,
    combo_wheel: i32,
    /// Where a new event will be saved. An existing event keeps this as the
    /// calendar it already belongs to, shown but not changed.
    home: EventHome,
    homes: Vec<EventHome>,
    /// Followed calendars, by name and colour. Shown disabled: they are
    /// read-only, so a new event cannot be saved there.
    readonly_targets: Vec<(String, crate::config::Rgba)>,
}

impl Editor {
    pub fn new_event(date: Day) -> Editor {
        Editor::new_in(date, EventHome::ThisPc, vec![EventHome::ThisPc], Vec::new())
    }

    /// A new event saved to `home`, which must be one of `homes`. `readonly`
    /// is the followed calendars, drawn disabled.
    pub fn new_in(
        date: Day,
        home: EventHome,
        homes: Vec<EventHome>,
        readonly: Vec<(String, crate::config::Rgba)>,
    ) -> Editor {
        let event = CalendarEvent::new(date);
        Editor::of(event, true, home, homes, readonly)
    }

    pub fn edit(event: &CalendarEvent, home: EventHome) -> Editor {
        Editor::of(event.clone(), false, home, vec![home], Vec::new())
    }

    fn of(
        event: CalendarEvent,
        is_new: bool,
        home: EventHome,
        mut homes: Vec<EventHome>,
        readonly: Vec<(String, crate::config::Rgba)>,
    ) -> Editor {
        if homes.is_empty() {
            homes.push(EventHome::ThisPc);
        }
        let home = if homes.contains(&home) {
            home
        } else {
            homes[0]
        };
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
            combo: None,
            combo_rows: Vec::new(),
            combo_visible: 0,
            combo_wheel: 0,
            home,
            homes,
            readonly_targets: readonly,
        }
    }

    pub fn is_new(&self) -> bool {
        self.is_new
    }

    /// The calendar a new event will be saved to. `None` while editing one
    /// that already has a calendar.
    pub fn chosen_home(&self) -> Option<EventHome> {
        self.is_new.then_some(self.home)
    }

    /// The calendar an open editor is showing, new or existing.
    pub fn shown_home(&self) -> EventHome {
        self.home
    }

    pub fn pick_home(&mut self, home: EventHome) {
        if self.is_new && self.homes.contains(&home) {
            self.home = home;
        }
    }

    /// The team calendar can no longer be written (someone else holds it).
    pub fn drop_team_target(&mut self) {
        self.homes.retain(|h| *h != EventHome::Team);
        if self.homes.is_empty() {
            self.homes.push(EventHome::ThisPc);
        }
        if self.home == EventHome::Team || !self.homes.contains(&self.home) {
            self.home = EventHome::ThisPc;
        }
    }

    pub fn readonly_names(&self) -> Vec<&str> {
        self.readonly_targets
            .iter()
            .map(|(name, _)| name.as_str())
            .collect()
    }

    pub fn release(&mut self) {
        self.release_inputs();
        self.close_list();
    }

    /// Drops the keyboard without dismissing an open list. Opening a combo
    /// does this, the same way the old cycle actions left the fields.
    fn release_inputs(&mut self) {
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

    fn combo_open(&self, kind: ComboKind) -> bool {
        self.combo.is_some_and(|c| c.kind == kind)
    }

    fn combo_len(&self, kind: ComboKind) -> usize {
        match kind {
            ComboKind::Category => CANONICAL.len(),
            ComboKind::Reminder => self.reminder_choices().len(),
        }
    }

    fn reminder_choices(&self) -> &'static [ReminderKind] {
        self.event.reminder_kind.available(self.event.is_all_day)
    }

    fn initial_highlight(&self, kind: ComboKind) -> usize {
        match kind {
            ComboKind::Category => category_index(&self.event.category).unwrap_or(0),
            ComboKind::Reminder => self
                .reminder_choices()
                .iter()
                .position(|k| *k == self.event.reminder_kind)
                .unwrap_or(0),
        }
    }

    fn toggle_list(&mut self, kind: ComboKind) {
        let same = self.combo_open(kind);
        self.release_inputs();
        if same {
            self.close_list();
            return;
        }
        self.combo = Some(Combo {
            kind,
            highlight: self.initial_highlight(kind),
            scroll: 0,
            follow: true,
        });
        self.combo_rows.clear();
        self.combo_visible = 0;
        self.combo_wheel = 0;
    }

    fn close_list(&mut self) {
        self.combo = None;
        self.combo_rows.clear();
        self.combo_visible = 0;
        self.combo_wheel = 0;
    }

    /// True when `action` is not part of the open list, and the list was
    /// dismissed so the action can run on its own.
    fn close_list_for(&mut self, action: &EditorAction) -> bool {
        if combo_action(action) {
            return false;
        }
        let open = self.combo.is_some();
        if open {
            self.close_list();
        }
        open
    }

    fn select_category(&mut self, value: &str) {
        self.event.category = value.to_string();
        self.close_list();
    }

    fn select_reminder(&mut self, kind: ReminderKind) {
        self.event.reminder_kind = kind;
        if kind == ReminderKind::Custom && self.event.reminder_time.is_none() {
            self.event.reminder_time = Some(self.default_reminder_time());
            self.custom_date = self.event.date;
            self.custom_time.text = text::time(self.default_reminder_time());
        }
        self.error = None;
        self.close_list();
    }

    fn move_combo(&mut self, delta: i32) {
        let Some(combo) = self.combo else { return };
        let count = self.combo_len(combo.kind);
        let highlight = move_highlight(combo.highlight, delta, count);
        if let Some(combo) = &mut self.combo {
            combo.highlight = highlight;
            combo.follow = true;
        }
    }

    fn pick_highlighted(&mut self) {
        let Some(combo) = self.combo else { return };
        match combo.kind {
            ComboKind::Category => {
                let value = CANONICAL
                    .get(combo.highlight)
                    .copied()
                    .unwrap_or(CANONICAL[0]);
                self.select_category(value);
            }
            ComboKind::Reminder => {
                if let Some(kind) = self.reminder_choices().get(combo.highlight).copied() {
                    self.select_reminder(kind);
                } else {
                    self.close_list();
                }
            }
        }
    }

    fn sync_combo_scroll(&mut self, visible: usize, count: usize) {
        let visible = if count == 0 {
            0
        } else {
            visible.clamp(1, count)
        };
        if let Some(combo) = &mut self.combo {
            let max_scroll = count.saturating_sub(visible);
            if combo.follow && visible > 0 {
                combo.scroll = scroll_to_show(combo.highlight, combo.scroll, visible, count);
                combo.follow = false;
            }
            combo.scroll = combo.scroll.min(max_scroll);
            if count > 0 {
                combo.highlight = combo.highlight.min(count - 1);
            }
        }
        self.combo_visible = visible;
    }

    fn scroll_combo(&mut self, delta: i32) {
        let Some(combo) = self.combo else { return };
        let count = self.combo_len(combo.kind);
        let visible = self.combo_visible;
        if visible == 0 || count <= visible {
            return;
        }
        let max_scroll = count - visible;
        self.combo_wheel += delta;
        let steps = self.combo_wheel / 120;
        self.combo_wheel -= steps * 120;
        if steps == 0 {
            return;
        }
        if let Some(combo) = &mut self.combo {
            combo.scroll = scroll_rows(combo.scroll, steps, max_scroll);
            combo.follow = false;
        }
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
        EditorOutcome::Save {
            event: self.event.clone(),
            home: self.is_new.then_some(self.home),
        }
    }

    pub fn on_action(&mut self, action: &EditorAction, ctx: &mut Ctx) -> EditorOutcome {
        let closed = self.close_list_for(action);
        let outcome = match action {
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
            EditorAction::ToggleCategoryList => {
                self.toggle_list(ComboKind::Category);
                EditorOutcome::Changed
            }
            EditorAction::ToggleReminderList => {
                self.toggle_list(ComboKind::Reminder);
                EditorOutcome::Changed
            }
            EditorAction::PickCategory(value) => {
                self.select_category(value);
                EditorOutcome::Changed
            }
            EditorAction::PickReminder(kind) => {
                self.select_reminder(*kind);
                EditorOutcome::Changed
            }
            EditorAction::CloseCombo => {
                self.close_list();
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
            EditorAction::PickHome(home) => {
                self.pick_home(*home);
                EditorOutcome::Changed
            }
            _ => EditorOutcome::None,
        };
        if closed && matches!(outcome, EditorOutcome::None) {
            EditorOutcome::Changed
        } else {
            outcome
        }
    }

    /// True when a key or character was for the editor.
    pub fn on_wheel(&mut self, delta: i32) -> bool {
        if self.combo.is_some() {
            // The list takes the wheel even when every row is already visible,
            // so the editor behind it does not scroll.
            self.scroll_combo(delta);
            return true;
        }
        if self.scroll_max <= 0.0 {
            return false;
        }
        let old = self.scroll;
        self.scroll = (self.scroll - delta as f32 / 120.0 * ROW).clamp(0.0, self.scroll_max);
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
        if c == '\u{1b}' {
            return match escape_effect(self.combo.is_some(), self.focus != Focus::None) {
                EscapeEffect::CloseList => {
                    self.close_list();
                    EditorOutcome::Changed
                }
                EscapeEffect::CloseEditor => EditorOutcome::Close,
                EscapeEffect::None => EditorOutcome::None,
            };
        }
        if c == '\t' {
            // Tab moved the focus in `on_key`; the character that follows
            // it must not land in the field (above all, the memo).
            return EditorOutcome::Changed;
        }
        if self.focus == Focus::None {
            return EditorOutcome::None;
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
        if self.combo.is_some() {
            match key {
                VK_ESCAPE => {
                    self.close_list();
                    return true;
                }
                VK_UP => {
                    self.move_combo(-1);
                    return true;
                }
                VK_DOWN => {
                    self.move_combo(1);
                    return true;
                }
                VK_RETURN => {
                    self.pick_highlighted();
                    return true;
                }
                VK_TAB => self.close_list(),
                _ => return false,
            }
        }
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
        // While a list is open the click is a hit (a choice, the combo, or
        // a miss that only closes it). Claiming it here would focus the
        // field underneath on the way down.
        if self.combo.is_some() {
            return false;
        }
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

    /// Moves the list's highlight onto the row under the pointer.
    pub fn on_hover(&mut self, x: f32, y: f32) -> bool {
        let Some(combo) = self.combo else {
            return false;
        };
        let Some(i) = self.combo_rows.iter().position(|r| r.contains(x, y)) else {
            return false;
        };
        let index = combo.scroll + i;
        if index == combo.highlight {
            return false;
        }
        if let Some(combo) = &mut self.combo {
            combo.highlight = index;
            combo.follow = false;
        }
        true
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

    /// Writable calendars as chips. Followed ones sit after them, greyed
    /// out, and take no click: a secret iCal feed cannot be written.
    fn draw_home_choices(&self, p: &mut Painter, value: RectF, hits: &mut Vec<HitRegion>) {
        let theme = p.theme.clone();
        let style = TextStyle {
            size: 12.0,
            weight: 600,
            ..TextStyle::default()
        };
        let right = value.x + value.w;
        let mut x = value.x;
        let clickable = self.is_new;
        for home in &self.homes {
            let label = source::home_label(*home);
            let w = tab_chip_width_for(p, label, &style, 10.0, 0.0);
            if x + w > right + 0.5 {
                break;
            }
            let chip = RectF {
                x,
                y: value.y,
                w,
                h: value.h,
            };
            let on = self.home == *home;
            let fill = if on {
                crate::config::Rgba(theme.accent.0, theme.accent.1, theme.accent.2, 0x40)
            } else {
                crate::config::Rgba(theme.text.0, theme.text.1, theme.text.2, 0x14)
            };
            p.round_rect(chip, chip.h / 2.0, fill);
            draw_label_button(
                p,
                chip,
                label,
                &TextStyle {
                    size: 12.0,
                    weight: if on { 600 } else { 400 },
                    color: if on { theme.text } else { theme.subtext },
                    align: Align::Center,
                    ..TextStyle::default()
                },
            );
            if clickable {
                Self::hit(hits, chip, EditorAction::PickHome(*home));
            }
            x += w + 6.0;
        }
        if !self.is_new {
            return;
        }
        let dot_style = TextStyle {
            size: 11.0,
            ..TextStyle::default()
        };
        for (name, colour) in &self.readonly_targets {
            let label = if name.trim().is_empty() {
                i18n::text(key::CALENDAR_UNTITLED)
            } else {
                name.as_str()
            };
            let text_w = p.text_width(label, &dot_style).min(120.0);
            let w = (8.0 + 6.0 + text_w + 12.0).min(150.0);
            if x + w > right + 0.5 {
                break;
            }
            let chip = RectF {
                x,
                y: value.y,
                w,
                h: value.h,
            };
            p.round_rect(
                chip,
                chip.h / 2.0,
                crate::config::Rgba(theme.text.0, theme.text.1, theme.text.2, 0x10),
            );
            p.circle(
                chip.x + 10.0,
                chip.y + chip.h / 2.0,
                3.5,
                crate::config::Rgba(colour.0, colour.1, colour.2, 0x88),
            );
            p.text(
                label,
                RectF {
                    x: chip.x + 18.0,
                    w: (chip.w - 22.0).max(0.0),
                    ..chip
                },
                &TextStyle {
                    size: 11.0,
                    color: crate::config::Rgba(theme.subtext.0, theme.subtext.1, theme.subtext.2, 0x88),
                    ellipsis: true,
                    ..TextStyle::default()
                },
            );
            x += w + 6.0;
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
        let home_h = ROW;
        let custom_h = if self.event.reminder_kind == ReminderKind::Custom {
            ROW
        } else {
            0.0
        };
        let y0 = r.y + HEAD_H + 7.0;
        let memo_h = if compact {
            60.0
        } else {
            (r.y + r.h - 42.0 - error_h - (y0 + 6.0 * ROW + home_h + custom_h) - 6.0).max(44.0)
        };
        let content_h = 6.0 * ROW + home_h + custom_h + memo_h + error_h + 5.0;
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
        let category_anchor;
        let reminder_anchor;

        // Where the event lives. A new one can pick a writable calendar;
        // an existing one only shows the calendar it is already in.
        label(self, p, y, i18n::text(key::CALENDAR_SAVE_TO));
        self.draw_home_choices(p, row(y), hits);
        y += ROW;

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
        let tomorrow_w = label_button_width_for(p, tomorrow_label, &shortcut_style, 10.0, false);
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
        let title_inner = RectF {
            x: title_r.x + 8.0,
            w: (title_r.w - 16.0).max(0.0),
            ..title_r
        };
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
        category_anchor = cat;
        self.value_box(p, cat, false);
        if self.combo_open(ComboKind::Category) {
            p.round_rect(cat, 6.0, faint(theme.accent, 0x30));
        }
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
            if self.combo_open(ComboKind::Category) {
                '\u{E70E}'
            } else {
                '\u{E70D}'
            },
            RectF {
                x: cat.x + cat.w - 28.0,
                w: 20.0,
                ..cat
            },
            10.0,
            theme.subtext,
        );
        Self::hit(hits, cat, EditorAction::ToggleCategoryList);
        y += ROW;

        label(self, p, y, i18n::text(key::CALENDAR_REMINDER));
        let rem = row(y);
        reminder_anchor = rem;
        self.value_box(p, rem, false);
        if self.combo_open(ComboKind::Reminder) {
            p.round_rect(rem, 6.0, faint(theme.accent, 0x30));
        }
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
            if self.combo_open(ComboKind::Reminder) {
                '\u{E70E}'
            } else {
                '\u{E70D}'
            },
            RectF {
                x: rem.x + rem.w - 28.0,
                w: 20.0,
                ..rem
            },
            10.0,
            theme.subtext,
        );
        Self::hit(hits, rem, EditorAction::ToggleReminderList);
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
        // After the buttons, so the list paints and hits above the card.
        self.draw_open_list(p, r, viewport, category_anchor, reminder_anchor, hits);
    }

    fn draw_open_list(
        &mut self,
        p: &mut Painter,
        card: RectF,
        viewport: RectF,
        category_anchor: RectF,
        reminder_anchor: RectF,
        hits: &mut Vec<HitRegion>,
    ) {
        let Some(kind) = self.combo.map(|c| c.kind) else {
            self.combo_rows.clear();
            return;
        };
        // Everything under the list, including the other rows, only closes it.
        Self::hit(hits, card, EditorAction::CloseCombo);
        let anchor = match kind {
            ComboKind::Category => category_anchor,
            ComboKind::Reminder => reminder_anchor,
        };
        let toggle = match kind {
            ComboKind::Category => EditorAction::ToggleCategoryList,
            ComboKind::Reminder => EditorAction::ToggleReminderList,
        };
        let seen = clip_rect(anchor, viewport);
        if seen.w > 0.0 && seen.h > 0.0 {
            Self::hit(hits, seen, toggle);
        }
        self.draw_combo_list(p, card, anchor, kind, hits);
    }

    fn draw_combo_list(
        &mut self,
        p: &mut Painter,
        card: RectF,
        anchor: RectF,
        kind: ComboKind,
        hits: &mut Vec<HitRegion>,
    ) {
        let count = self.combo_len(kind);
        if count == 0 {
            self.combo_rows.clear();
            return;
        }
        let labels = self.combo_labels(kind);
        let measure = TextStyle {
            size: COMBO_TEXT,
            weight: 600,
            ellipsis: true,
            ..TextStyle::default()
        };
        let probe = place_combo_list(anchor, count, COMBO_ROW_H, anchor.w, card);
        let overflow = count > probe.visible;
        let mut widest = 0.0_f32;
        for label in &labels {
            widest = widest.max(p.text_width(label, &measure));
        }
        let width = combo_list_width(
            anchor.w,
            widest + combo_extra(kind == ComboKind::Category, overflow),
            card.w,
        );
        let place = place_combo_list(anchor, count, COMBO_ROW_H, width, card);
        self.sync_combo_scroll(place.visible, count);
        let scroll = self.combo.map(|c| c.scroll).unwrap_or(0);
        let highlight = self.combo.map(|c| c.highlight).unwrap_or(0);
        let selected = self.combo_selected(kind);
        let theme = p.theme.clone();
        let list = place.rect;
        p.round_rect(
            list,
            4.0,
            crate::config::Rgba(theme.tint.0, theme.tint.1, theme.tint.2, 0xFF),
        );
        p.push_clip(list);
        let mut rows = Vec::with_capacity(place.visible);
        let category = kind == ComboKind::Category;
        let scroll_w = if overflow { COMBO_SCROLL_W } else { 0.0 };
        for i in 0..place.visible {
            let index = scroll + i;
            if index >= count {
                break;
            }
            let rect = RectF {
                y: list.y + i as f32 * COMBO_ROW_H,
                h: COMBO_ROW_H,
                ..list
            };
            let is_selected = selected == Some(index);
            let is_highlight = index == highlight;
            if is_highlight && !is_selected {
                p.round_rect(rect, 3.0, faint(theme.text, 0x18));
            }
            if is_selected {
                p.round_rect(rect, 3.0, faint(theme.accent, 0x44));
            }
            if is_highlight {
                p.round_rect(
                    RectF {
                        x: rect.x + 3.0,
                        y: rect.y + 6.0,
                        w: 3.0,
                        h: (rect.h - 12.0).max(0.0),
                    },
                    1.5,
                    theme.accent,
                );
            }
            let mut text_x = rect.x + COMBO_PAD_L;
            if category {
                let dot = RectF {
                    x: text_x,
                    y: rect.y + (rect.h - COMBO_DOT) / 2.0,
                    w: COMBO_DOT,
                    h: COMBO_DOT,
                };
                let key = CANONICAL.get(index).copied().unwrap_or(CANONICAL[0]);
                p.round_rect(dot, COMBO_DOT / 2.0, category_colour(key));
                text_x += COMBO_DOT + COMBO_DOT_GAP;
            }
            let check_x = rect.x + rect.w - COMBO_PAD_R - scroll_w - COMBO_CHECK;
            if is_selected {
                p.icon(
                    '\u{E73E}',
                    RectF {
                        x: check_x,
                        w: COMBO_CHECK,
                        ..rect
                    },
                    11.0,
                    theme.accent,
                );
            }
            let text_w = (check_x - COMBO_CHECK_GAP - text_x).max(0.0);
            p.text(
                labels.get(index).copied().unwrap_or(""),
                RectF {
                    x: text_x,
                    w: text_w,
                    ..rect
                },
                &TextStyle {
                    size: COMBO_TEXT,
                    weight: if is_selected { 600 } else { 400 },
                    color: theme.text,
                    ellipsis: true,
                    ..TextStyle::default()
                },
            );
            if let Some(action) = self.combo_item_action(kind, index) {
                let hit = clip_rect(rect, list);
                if hit.w > 0.0 && hit.h > 0.0 {
                    Self::hit(hits, hit, action);
                }
            }
            rows.push(rect);
        }
        if overflow {
            let max_scroll = count.saturating_sub(place.visible) as f32;
            let track = RectF {
                x: list.x + list.w - 5.0,
                y: list.y + 3.0,
                w: 3.0,
                h: (list.h - 6.0).max(0.0),
            };
            p.round_rect(track, 1.5, faint(theme.text, 0x18));
            let thumb_h = (track.h * place.visible as f32 / count as f32)
                .max(14.0)
                .min(track.h);
            let travel = (track.h - thumb_h).max(0.0);
            let thumb_y = track.y
                + if max_scroll <= 0.0 {
                    0.0
                } else {
                    travel * (scroll as f32 / max_scroll)
                };
            p.round_rect(
                RectF {
                    y: thumb_y,
                    h: thumb_h,
                    ..track
                },
                1.5,
                faint(theme.text, 0x66),
            );
        }
        p.pop_clip();
        p.round_rect_stroke(list, 4.0, 1.0, faint(theme.text, 0x40));
        self.combo_rows = rows;
    }

    fn combo_labels(&self, kind: ComboKind) -> Vec<&'static str> {
        match kind {
            ComboKind::Category => CANONICAL.iter().copied().map(text::category).collect(),
            ComboKind::Reminder => self
                .reminder_choices()
                .iter()
                .copied()
                .map(text::reminder)
                .collect(),
        }
    }

    fn combo_selected(&self, kind: ComboKind) -> Option<usize> {
        match kind {
            ComboKind::Category => category_index(&self.event.category),
            ComboKind::Reminder => self
                .reminder_choices()
                .iter()
                .position(|k| *k == self.event.reminder_kind),
        }
    }

    fn combo_item_action(&self, kind: ComboKind, index: usize) -> Option<EditorAction> {
        match kind {
            ComboKind::Category => CANONICAL
                .get(index)
                .copied()
                .map(EditorAction::PickCategory),
            ComboKind::Reminder => self
                .reminder_choices()
                .get(index)
                .copied()
                .map(EditorAction::PickReminder),
        }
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
        return if forward {
            order[0]
        } else {
            order[order.len() - 1]
        };
    };
    let len = order.len();
    order[if forward {
        (at + 1) % len
    } else {
        (at + len - 1) % len
    }]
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

fn faint(c: crate::config::Rgba, a: u8) -> crate::config::Rgba {
    crate::config::Rgba(c.0, c.1, c.2, a)
}

fn combo_action(action: &EditorAction) -> bool {
    matches!(
        action,
        EditorAction::ToggleCategoryList
            | EditorAction::ToggleReminderList
            | EditorAction::PickCategory(_)
            | EditorAction::PickReminder(_)
            | EditorAction::CloseCombo
    )
}

fn category_index(stored: &str) -> Option<usize> {
    CANONICAL.iter().position(|c| *c == stored)
}

fn combo_extra(category: bool, overflow: bool) -> f32 {
    let mut extra = COMBO_PAD_L + COMBO_CHECK_GAP + COMBO_CHECK + COMBO_PAD_R;
    if category {
        extra += COMBO_DOT + COMBO_DOT_GAP;
    }
    if overflow {
        extra += COMBO_SCROLL_W;
    }
    extra
}

/// At least the anchor, wide enough for the longest label, and inside the card.
fn combo_list_width(anchor_w: f32, content_w: f32, card_w: f32) -> f32 {
    content_w.max(anchor_w).min(card_w.max(0.0)).max(0.0)
}

struct ListPlace {
    rect: RectF,
    visible: usize,
}

/// The list hangs under `anchor`. It flips above when the rows do not fit
/// below and there is more room above, then keeps only as many whole rows
/// as the chosen side (and the card) can hold.
fn place_combo_list(anchor: RectF, count: usize, row_h: f32, width: f32, card: RectF) -> ListPlace {
    let count = count.max(1);
    let row_h = if row_h > 1.0 { row_h } else { 1.0 };
    let full_h = count as f32 * row_h;
    let below = (card.y + card.h - (anchor.y + anchor.h)).max(0.0);
    let above = (anchor.y - card.y).max(0.0);
    let flip = full_h > below && above > below;
    let space = if flip { above } else { below };
    let by_space = (space / row_h).floor() as usize;
    let by_card = (card.h / row_h).floor() as usize;
    let visible = by_space.max(1).min(by_card.max(1)).min(count);
    let h = if card.h >= row_h {
        visible as f32 * row_h
    } else {
        card.h.max(0.0)
    };
    let y_raw = if flip {
        anchor.y - h
    } else {
        anchor.y + anchor.h
    };
    let max_y = (card.y + card.h - h).max(card.y);
    let y = y_raw.clamp(card.y, max_y);
    let w = width.max(0.0).min(card.w.max(0.0));
    let max_x = (card.x + card.w - w).max(card.x);
    let x = anchor.x.clamp(card.x, max_x);
    ListPlace {
        rect: RectF { x, y, w, h },
        visible,
    }
}

fn move_highlight(current: usize, delta: i32, count: usize) -> usize {
    if count == 0 {
        return 0;
    }
    let n = count as i32;
    (current as i32 + delta).rem_euclid(n) as usize
}

/// `scroll` is the first visible row. The highlight stays inside that window.
fn scroll_to_show(highlight: usize, scroll: usize, visible: usize, count: usize) -> usize {
    if count == 0 || visible == 0 {
        return 0;
    }
    let visible = visible.min(count);
    let max_scroll = count - visible;
    let highlight = highlight.min(count - 1);
    let scroll = scroll.min(max_scroll);
    if highlight < scroll {
        highlight
    } else if highlight >= scroll + visible {
        highlight + 1 - visible
    } else {
        scroll
    }
}

/// Positive `steps` (wheel up) reveals earlier rows.
fn scroll_rows(scroll: usize, steps: i32, max_scroll: usize) -> usize {
    (scroll as i32 - steps).clamp(0, max_scroll as i32) as usize
}

fn escape_effect(list_open: bool, field_focused: bool) -> EscapeEffect {
    if list_open {
        EscapeEffect::CloseList
    } else if field_focused {
        EscapeEffect::CloseEditor
    } else {
        EscapeEffect::None
    }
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
        assert_eq!(
            next(Focus::Date, false),
            Focus::Memo,
            "Shift+Tab wraps back"
        );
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
        assert_eq!(
            next_focus(Focus::CustomTime, true, false, true),
            Focus::Memo
        );
        assert_eq!(
            next_focus(Focus::Title, true, true, true),
            Focus::CustomTime
        );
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
            EditorOutcome::Save { event, home } => {
                assert_eq!(
                    event.date,
                    Day {
                        year: 2026,
                        month: 12,
                        day: 25,
                    }
                );
                assert_eq!(home, Some(EventHome::ThisPc));
            }
            _ => panic!("the event should save"),
        }
    }

    #[test]
    fn a_new_event_can_only_be_saved_to_a_writable_calendar() {
        let mut editor = Editor::new_in(
            day(),
            EventHome::ThisPc,
            vec![EventHome::ThisPc, EventHome::Team],
            vec![(
                "가족용".into(),
                crate::config::Rgba(0x4C, 0x9A, 0xFF, 0xFF),
            )],
        );
        assert_eq!(editor.chosen_home(), Some(EventHome::ThisPc));
        assert_eq!(editor.readonly_names(), vec!["가족용"]);
        editor.pick_home(EventHome::Team);
        assert_eq!(editor.chosen_home(), Some(EventHome::Team));
        editor.title.text = "Meeting".into();
        match editor.save() {
            EditorOutcome::Save { home, .. } => assert_eq!(home, Some(EventHome::Team)),
            _ => panic!("the event should save"),
        }

        let mut local = Editor::new_in(
            day(),
            EventHome::Team,
            vec![EventHome::ThisPc],
            Vec::new(),
        );
        assert_eq!(
            local.chosen_home(),
            Some(EventHome::ThisPc),
            "a team choice that is not offered falls back"
        );
        local.pick_home(EventHome::Team);
        assert_eq!(local.chosen_home(), Some(EventHome::ThisPc));
        local.drop_team_target();
        assert_eq!(local.chosen_home(), Some(EventHome::ThisPc));
        assert!(!local.readonly_names().iter().any(|n| n.contains("가족")));
    }

    #[test]
    fn editing_keeps_the_event_on_its_own_calendar() {
        let event = CalendarEvent::new(day());
        let mut editor = Editor::edit(&event, EventHome::Team);
        assert!(editor.chosen_home().is_none());
        assert_eq!(editor.shown_home(), EventHome::Team);
        editor.pick_home(EventHome::ThisPc);
        assert_eq!(editor.shown_home(), EventHome::Team, "an existing event does not move");
        editor.title.text = "Keep".into();
        match editor.save() {
            EditorOutcome::Save { home, event } => {
                assert!(home.is_none());
                assert_eq!(event.title, "Keep");
            }
            _ => panic!("the event should save"),
        }
    }

    fn day() -> Day {
        Day {
            year: 2026,
            month: 3,
            day: 4,
        }
    }

    fn card() -> RectF {
        RectF {
            x: 0.0,
            y: 0.0,
            w: 400.0,
            h: 320.0,
        }
    }

    #[test]
    fn the_list_opens_under_the_row_and_flips_when_it_does_not_fit() {
        let anchor = RectF {
            x: 30.0,
            y: 50.0,
            w: 140.0,
            h: 27.0,
        };
        let below = place_combo_list(anchor, 3, 28.0, 140.0, card());
        assert_eq!(below.rect.y, 77.0);
        assert_eq!(below.rect.h, 84.0);
        assert_eq!(below.visible, 3);
        assert!(below.rect.y >= anchor.y + anchor.h);

        let low = RectF { y: 280.0, ..anchor };
        let above = place_combo_list(low, 3, 28.0, 140.0, card());
        assert!(above.rect.y + above.rect.h <= low.y);
        assert!(above.rect.y >= 0.0);
        assert_eq!(above.visible, 3);
        assert_eq!(above.rect.h, 84.0);
    }

    #[test]
    fn the_list_caps_rows_to_the_room_in_the_card_and_stays_inside_it() {
        let tight = RectF {
            x: 0.0,
            y: 0.0,
            w: 200.0,
            h: 200.0,
        };
        let anchor = RectF {
            x: 40.0,
            y: 40.0,
            w: 80.0,
            h: 27.0,
        };
        let place = place_combo_list(anchor, 8, 28.0, 80.0, tight);
        assert!(place.visible < 8);
        assert_eq!(place.visible, 4);
        assert_eq!(place.rect.y, 67.0);
        assert!(place.rect.y + place.rect.h <= tight.y + tight.h);

        let low = RectF {
            x: 10.0,
            y: 90.0,
            w: 80.0,
            h: 27.0,
        };
        let short = RectF {
            x: 0.0,
            y: 0.0,
            w: 220.0,
            h: 140.0,
        };
        let flipped = place_combo_list(low, 6, 28.0, 80.0, short);
        assert!(flipped.rect.y + flipped.rect.h <= low.y);
        assert!(flipped.visible < 6);
        assert_eq!(flipped.visible, 3);
        assert!(flipped.rect.y >= short.y);
        assert!(flipped.rect.y + flipped.rect.h <= short.y + short.h);
    }

    #[test]
    fn the_list_is_at_least_as_wide_as_the_anchor_and_clamped_to_the_card() {
        assert_eq!(combo_list_width(100.0, 160.0, 400.0), 160.0);
        assert_eq!(combo_list_width(100.0, 80.0, 400.0), 100.0);
        assert_eq!(combo_list_width(100.0, 500.0, 220.0), 220.0);

        let card = RectF {
            x: 10.0,
            y: 0.0,
            w: 220.0,
            h: 300.0,
        };
        let anchor = RectF {
            x: 150.0,
            y: 40.0,
            w: 50.0,
            h: 27.0,
        };
        let place = place_combo_list(anchor, 3, 28.0, 180.0, card);
        assert_eq!(place.rect.w, 180.0);
        assert_eq!(place.rect.x, 50.0);
        assert!(place.rect.x + place.rect.w <= card.x + card.w);
    }

    #[test]
    fn highlight_movement_wraps_and_the_window_follows_it() {
        assert_eq!(move_highlight(0, -1, 6), 5);
        assert_eq!(move_highlight(5, 1, 6), 0);
        assert_eq!(move_highlight(2, 1, 6), 3);
        assert_eq!(move_highlight(2, -1, 6), 1);
        assert_eq!(move_highlight(0, 1, 1), 0);

        assert_eq!(scroll_to_show(5, 0, 3, 6), 3);
        assert_eq!(scroll_to_show(1, 3, 3, 6), 1);
        assert_eq!(scroll_to_show(4, 2, 3, 6), 2);
        assert_eq!(scroll_to_show(0, 0, 6, 6), 0);
        assert_eq!(scroll_rows(3, 1, 5), 2);
        assert_eq!(scroll_rows(0, 1, 5), 0);
        assert_eq!(scroll_rows(3, -2, 5), 5);
    }

    #[test]
    fn a_non_canonical_category_is_not_marked_and_a_pick_stores_the_canonical_value() {
        assert_eq!(category_index("個人"), Some(0));
        assert_eq!(category_index("仕事"), Some(1));
        assert_eq!(category_index("重要"), Some(2));
        assert_eq!(category_index("学校"), None);

        let mut editor = Editor::new_event(day());
        editor.event.category = "学校".into();
        assert_eq!(editor.combo_selected(ComboKind::Category), None);
        assert_eq!(editor.initial_highlight(ComboKind::Category), 0);
        editor.toggle_list(ComboKind::Category);
        editor.move_combo(1);
        editor.pick_highlighted();
        assert_eq!(editor.event.category, "仕事");
        assert!(editor.combo.is_none());
        assert_eq!(
            editor.combo_item_action(ComboKind::Category, 2),
            Some(EditorAction::PickCategory("重要"))
        );
    }

    #[test]
    fn picking_a_reminder_sets_custom_time_and_clears_an_error() {
        let mut editor = Editor::new_event(day());
        editor.error = Some("bad".into());
        editor.select_reminder(ReminderKind::Before15);
        assert_eq!(editor.event.reminder_kind, ReminderKind::Before15);
        assert!(editor.event.reminder_time.is_none());
        assert!(editor.error.is_none());
        assert!(editor.combo.is_none());

        editor.error = Some("bad".into());
        editor.select_reminder(ReminderKind::Custom);
        assert_eq!(editor.event.reminder_kind, ReminderKind::Custom);
        let at = editor.event.reminder_time.expect("custom gets a time");
        assert_eq!(
            (at.year(), at.month(), at.day(), at.hour(), at.minute()),
            (2026, 3, 4, 9, 0)
        );
        assert_eq!(editor.custom_time.text, "09:00");
        assert_eq!(editor.custom_date, day());
        assert!(editor.error.is_none());

        editor.event.is_all_day = false;
        editor.start.text = "14:30".into();
        editor.event.reminder_time = None;
        editor.event.reminder_kind = ReminderKind::None;
        editor.select_reminder(ReminderKind::Custom);
        let at = editor.event.reminder_time.expect("timed custom");
        assert_eq!((at.hour(), at.minute()), (14, 30));
        assert_eq!(editor.custom_time.text, "14:30");
    }

    #[test]
    fn toggling_a_combo_opens_it_and_the_same_toggle_closes_it() {
        let mut editor = Editor::new_event(day());
        editor.toggle_list(ComboKind::Category);
        assert!(editor.combo_open(ComboKind::Category));
        assert_eq!(editor.combo.unwrap().highlight, 0);
        editor.toggle_list(ComboKind::Category);
        assert!(editor.combo.is_none());

        editor.toggle_list(ComboKind::Category);
        editor.toggle_list(ComboKind::Reminder);
        assert!(editor.combo_open(ComboKind::Reminder));
        assert!(!editor.close_list_for(&EditorAction::ToggleReminderList));
        assert!(editor.combo.is_some());
        assert!(editor.close_list_for(&EditorAction::Save));
        assert!(editor.combo.is_none());

        editor.toggle_list(ComboKind::Category);
        editor.release();
        assert!(editor.combo.is_none());
    }

    #[test]
    fn escape_closes_the_list_and_leaves_the_editor_open() {
        assert_eq!(escape_effect(true, true), EscapeEffect::CloseList);
        assert_eq!(escape_effect(true, false), EscapeEffect::CloseList);
        assert_eq!(escape_effect(false, true), EscapeEffect::CloseEditor);
        assert_eq!(escape_effect(false, false), EscapeEffect::None);

        let mut editor = Editor::new_event(day());
        editor.toggle_list(ComboKind::Reminder);
        assert!(editor.on_key(VK_ESCAPE, HWND::default()));
        assert!(editor.combo.is_none());
        assert_eq!(editor.event.reminder_kind, ReminderKind::None);
    }

    #[test]
    fn arrows_wrap_the_highlight_and_enter_picks_it() {
        let mut editor = Editor::new_event(day());
        editor.toggle_list(ComboKind::Category);
        assert!(editor.on_key(VK_UP, HWND::default()));
        assert_eq!(editor.combo.unwrap().highlight, 2);
        assert!(editor.on_key(VK_RETURN, HWND::default()));
        assert_eq!(editor.event.category, "重要");
        assert!(editor.combo.is_none());
    }

    #[test]
    fn the_open_list_scrolls_on_the_wheel_and_keeps_the_highlight_in_view() {
        let mut editor = Editor::new_event(day());
        editor.event.is_all_day = false;
        editor.toggle_list(ComboKind::Reminder);
        assert_eq!(editor.combo_len(ComboKind::Reminder), 6);
        editor.sync_combo_scroll(2, 6);
        editor.move_combo(-1);
        editor.sync_combo_scroll(2, 6);
        assert_eq!(editor.combo.unwrap().highlight, 5);
        assert_eq!(editor.combo.unwrap().scroll, 4);
        assert!(!editor.combo.unwrap().follow);

        editor.combo.as_mut().unwrap().scroll = 1;
        editor.scroll_combo(-120);
        assert_eq!(editor.combo.unwrap().scroll, 2);
        editor.scroll_combo(-120 * 8);
        assert_eq!(editor.combo.unwrap().scroll, 4);
        let held = editor.combo.unwrap().scroll;
        editor.combo_visible = 6;
        assert!(editor.on_wheel(-240));
        assert_eq!(editor.combo.unwrap().scroll, held);
        editor.combo_visible = 2;
        assert!(editor.on_wheel(120));
        assert_eq!(editor.combo.unwrap().scroll, 3);
    }

    #[test]
    fn hovering_a_row_moves_the_highlight() {
        let mut editor = Editor::new_event(day());
        editor.toggle_list(ComboKind::Category);
        editor.combo_rows = vec![
            RectF {
                x: 0.0,
                y: 0.0,
                w: 120.0,
                h: 28.0,
            },
            RectF {
                x: 0.0,
                y: 28.0,
                w: 120.0,
                h: 28.0,
            },
            RectF {
                x: 0.0,
                y: 56.0,
                w: 120.0,
                h: 28.0,
            },
        ];
        assert!(!editor.on_hover(4.0, 90.0));
        assert!(editor.on_hover(4.0, 40.0));
        assert_eq!(editor.combo.unwrap().highlight, 1);
        assert!(!editor.combo.unwrap().follow);
        assert!(!editor.on_hover(4.0, 40.0));
    }
}
