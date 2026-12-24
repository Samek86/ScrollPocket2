//! The Calendar tab: the picked day's own events at the left, the month at
//! the right. Events are the first ScrollPocket generation's, read from and
//! written to its CalendarSetting.yaml.

use std::time::{Duration, Instant};

use windows::Win32::Foundation::HWND;
use windows::Win32::System::Diagnostics::Debug::MessageBeep;
use windows::Win32::UI::WindowsAndMessaging::{
    IDYES, MB_DEFBUTTON2, MB_ICONINFORMATION, MB_ICONQUESTION, MB_SETFOREGROUND, MB_YESNO,
    MessageBoxW,
};
use windows::core::{HSTRING, PCWSTR};

use super::dates::{Day, Month};
use super::editor::{Editor, EditorAction, EditorOutcome};
use super::feeds;
use super::holidays::{self, HolidaySet};
use super::ics::Event;
use super::remind::{self, Reminder, Reminders, when_text};
use super::source::{self, EventHome};
use super::store::{self, CalendarEvent, CalendarHoliday, CalendarSetting};
use super::text;
use super::words::DAY_MIN;
use crate::config::{Rgba, Theme, data_dir};
use crate::events::{AppEvent, EventSender};
use crate::i18n::{self, key};
use crate::layout::RectF;
use crate::panels::{Ctx, Panel, PanelId, StripIndicator};
use crate::popups::PopupKind;
use crate::team_sync::{self, EditLock, LockOwner, Pack, Refresh, WatchStamp};
use crate::ui::hit::{Action, HitRegion};
use crate::ui::painter::{
    Align, Painter, TextStyle, draw_label_button, effective_text_scale, label_button_width_for,
    tab_chip_width_for, text_scale,
};
use crate::ui::tooltip::{CalendarTip, IconTips, MeasuredTooltip, Tooltip, measure_label};
use crate::{log, shelf};

/// The day's column, and the space between it and the month (DIP).
const DAY_W_WIDE: f32 = 244.0;
const DAY_W: f32 = 196.0;
const DAY_W_NARROW: f32 = 166.0;
const GAP: f32 = 12.0;
const HEAD_H: f32 = 28.0;
const SCOPE_H: f32 = 26.0;
const NAMES_H: f32 = 20.0;
/// Today's number plate: wider than tall, with room for the scaled number
/// and rounded corners.
const TODAY_MARK_MIN_W: f32 = 30.0;
const TODAY_MARK_MIN_H: f32 = 24.0;
const TODAY_MARK_PAD_X: f32 = 6.0;
const TODAY_MARK_PAD_Y: f32 = 4.0;
const TODAY_MARK_RADIUS: f32 = 7.0;
const BUTTON: f32 = 26.0;
/// Space between the header's arrows and the Today pill.
const HEAD_GAP: f32 = 2.0;
/// The mark on the closed island for one that was missed.
const MISSED: Rgba = Rgba(0xFF, 0xC4, 0x4D, 0xFF);
const MISSED_ON_LIGHT: Rgba = Rgba(0x8A, 0x52, 0x00, 0xFF);
const SUNDAY: Rgba = Rgba(0xFF, 0x7B, 0x75, 0xFF);
const SATURDAY: Rgba = Rgba(0x75, 0xB9, 0xFF, 0xFF);
const HOLIDAY: Rgba = Rgba(0xFF, 0x8B, 0x85, 0xFF);
const SUNDAY_ON_LIGHT: Rgba = Rgba(0xB0, 0x2A, 0x24, 0xFF);
const SATURDAY_ON_LIGHT: Rgba = Rgba(0x17, 0x5F, 0x9E, 0xFF);
const HOLIDAY_ON_LIGHT: Rgba = Rgba(0xB0, 0x2A, 0x24, 0xFF);

fn sunday(theme: &Theme) -> Rgba {
    if theme.is_light() { SUNDAY_ON_LIGHT } else { SUNDAY }
}

fn saturday(theme: &Theme) -> Rgba {
    if theme.is_light() { SATURDAY_ON_LIGHT } else { SATURDAY }
}

fn holiday_colour(theme: &Theme) -> Rgba {
    if theme.is_light() { HOLIDAY_ON_LIGHT } else { HOLIDAY }
}

fn missed_colour(theme: &Theme) -> Rgba {
    if theme.is_light() { MISSED_ON_LIGHT } else { MISSED }
}

fn feed_colour(colour: Rgba, theme: &Theme) -> Rgba {
    if !theme.is_light() {
        return colour;
    }
    let dark = |v: u8| ((u16::from(v) * 60) / 100) as u8;
    Rgba(dark(colour.0), dark(colour.1), dark(colour.2), colour.3)
}

fn number_outside_month(theme: &Theme) -> Rgba {
    let sub = theme.subtext;
    if theme.is_light() {
        Rgba(sub.0, sub.1, sub.2, 0x99)
    } else {
        Rgba(sub.0, sub.1, sub.2, sub.3 / 2)
    }
}
const WHEEL_NOTCH: i32 = 120;
/// Calendar reminders are looked at as often as the first generation did.
const REMINDER_LOOK_MS: u32 = 30_000;
/// Other panels may tick faster; calendar reminders are still checked at
/// most this often.
const REMINDER_CHECK_EVERY: Duration = Duration::from_millis(900);
const DETAIL_ROW_H: f32 = 38.0;
/// The followed calendars' tick chips along the bottom: one row of
/// 24 DIP chips in 34 DIP, wrapping when they don't fit.
const FEED_ROW_H: f32 = 34.0;
const FEED_CHIP_H: f32 = 24.0;
const FEED_CHIP_GAP: f32 = 6.0;
const FEED_NAME_MAX_W: f32 = 150.0;
const DETAIL_HEAD_H: f32 = 57.0;
const DETAIL_FOOT_H: f32 = 58.0;

/// The size of today's mark for a number measured at the current text scale.
/// It grows with the number, keeps one- and two-digit days the same size,
/// and shrinks to fit the cell.
fn today_mark_size(
    number_w: f32,
    number_size: f32,
    scale: f32,
    cell_w: f32,
    cell_h: f32,
) -> (f32, f32) {
    let scale = if scale.is_finite() {
        scale.clamp(0.5, 2.0)
    } else {
        1.0
    };
    let scaled_size = number_size * effective_text_scale(number_size, scale);
    let w = (number_w.max(0.0) + 2.0 * TODAY_MARK_PAD_X)
        .max(TODAY_MARK_MIN_W * scale)
        .min(cell_w.max(0.0));
    let h = (scaled_size + 2.0 * TODAY_MARK_PAD_Y)
        .max(TODAY_MARK_MIN_H)
        .min(cell_h.max(0.0));
    (w, h)
}

const GLYPH_BELL: char = '\u{EA8F}';
const GLYPH_REMOVE: char = '\u{E711}';
const GLYPH_ADD: char = '\u{E710}';
const GLYPH_EDIT: char = '\u{E70F}';

#[derive(Clone, Debug, PartialEq)]
pub enum CalAction {
    /// Months forward (or back).
    Move(i32),
    MoveYears(i32),
    Pick(Day),
    Today,
    ToggleWeekStart,
    NewEvent(Day),
    EditEvent(String),
    DeleteEvent(String),
    Editor(EditorAction),
    /// Into a legacy reminder's delete button.
    RemoveLegacy(i64, String),
    /// Personal calendar or the team's shared Calendar.yaml.
    SetTeamScope(bool),
    /// Reload the shared copy, discarding unsaved team edits.
    ReloadTeam,
    /// Open the holiday source so a proxy sign-in can be completed.
    OpenHolidayAuth,
    /// Tick a followed calendar on or off.
    ToggleFeed(usize),
    /// A followed event. The editor stays closed; a read-only notice shows.
    ReadOnlyFeed { name: String, google: bool },
    DismissFeedNotice,
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum CalTip {
    PreviousYear,
    PreviousMonth,
    NextMonth,
    NextYear,
    ReloadTeam,
    DeleteEvent,
    RemoveReminder,
}

fn cal_tip_key(tip: CalTip) -> &'static str {
    match tip {
        CalTip::PreviousYear => key::TIP_PREVIOUS_YEAR,
        CalTip::PreviousMonth => key::TIP_PREVIOUS_MONTH,
        CalTip::NextMonth => key::TIP_NEXT_MONTH,
        CalTip::NextYear => key::TIP_NEXT_YEAR,
        CalTip::ReloadTeam => key::TEAM_RELOAD,
        CalTip::DeleteEvent => key::CALENDAR_DELETE,
        CalTip::RemoveReminder => key::TIP_REMOVE_REMINDER,
    }
}

pub struct CalendarPanel {
    month: Month,
    picked: Day,
    wheel: i32,
    setting: CalendarSetting,
    personal_setting: CalendarSetting,
    team_setting: Option<CalendarSetting>,
    team_scope: bool,
    team_enabled: bool,
    team_root: Option<std::path::PathBuf>,
    team_display_name: String,
    team_stamp_seen: Option<WatchStamp>,
    external_update: bool,
    status: String,
    pending_save: bool,
    save_in_flight: bool,
    save_again: bool,
    save_generation: u64,
    poll_generation: u64,
    poll_save_generation: u64,
    reload_after_save: bool,
    fired_reminders: std::collections::HashSet<String>,
    poll_in_flight: bool,
    last_poll: Instant,
    edit_lock: Option<EditLock>,
    foreign_lock: Option<LockOwner>,
    tx: Option<EventSender>,
    open: bool,
    holidays: HolidaySet,
    reminders: Reminders,
    editor: Option<Editor>,
    popups: Vec<PopupKind>,
    /// The day under the pointer, and the cells as last drawn.
    hovered: Option<Day>,
    day_cells: Vec<(Day, RectF)>,
    month_area: RectF,
    /// Whether the wheel is over the month's day grid.
    over_grid: bool,
    /// The 42 days of `feed_cache`, refreshed only when the month changes or
    /// the followed calendars were fetched again.
    feed_range: Option<(Day, Day)>,
    feed_cache: Vec<feeds::Placed>,
    /// Rows of the day's list scrolled past, and whether the wheel is over it.
    first: usize,
    over_day: bool,
    list_area: RectF,
    last_reminder_check: Option<Instant>,
    /// When to refresh the holidays again after opening the sign-in page.
    holiday_retry_at: Option<Instant>,
    tips: IconTips<CalTip>,
    /// Last calendar a new event was saved to (`None` until one is chosen).
    saved_home: Option<EventHome>,
    /// Shown when a followed event is clicked. The editor does not open.
    feed_notice: Option<String>,
}

impl CalendarPanel {
    /// Without stored events or reminders, for tests and pictures.
    fn bare() -> Self {
        let today = Day::today();
        CalendarPanel {
            month: Month::of(today),
            picked: today,
            wheel: 0,
            setting: CalendarSetting::default(),
            personal_setting: CalendarSetting::default(),
            team_setting: None,
            team_scope: false,
            team_enabled: false,
            team_root: None,
            team_display_name: String::new(),
            team_stamp_seen: None,
            external_update: false,
            status: String::new(),
            pending_save: false,
            save_in_flight: false,
            save_again: false,
            save_generation: 0,
            poll_generation: 0,
            poll_save_generation: 0,
            reload_after_save: false,
            fired_reminders: std::collections::HashSet::new(),
            poll_in_flight: false,
            last_poll: Instant::now(),
            edit_lock: None,
            foreign_lock: None,
            tx: None,
            open: false,
            holidays: HolidaySet::default(),
            reminders: Reminders::default(),
            editor: None,
            popups: Vec::new(),
            hovered: None,
            day_cells: Vec::new(),
            month_area: RectF::default(),
            over_grid: false,
            feed_range: None,
            feed_cache: Vec::new(),
            first: 0,
            over_day: false,
            list_area: RectF::default(),
            last_reminder_check: None,
            holiday_retry_at: None,
            tips: IconTips::default(),
            saved_home: None,
            feed_notice: None,
        }
    }

    /// Loads the first generation's files. Reminders are waited for from the
    /// start, whether the tab is opened or not. The app starts the enabled
    /// countries' holiday refreshes before it builds the panels.
    pub fn new(tx: &EventSender) -> Self {
        feeds::start(tx.clone());
        let setting = CalendarSetting::load_from(CalendarSetting::file_path());
        let personal_setting = setting.clone();
        let holiday_caches = HolidaySet::load();
        let mut panel = CalendarPanel {
            setting,
            personal_setting,
            holidays: holiday_caches,
            reminders: Reminders::load(data_dir().join("reminders.json"), Some(tx.clone())),
            saved_home: source::load_saved_home(),
            ..Self::bare()
        };
        panel.show_stored_month();
        panel
    }

    fn show_stored_month(&mut self) {
        let year = self.setting.view_year;
        let month = self.setting.view_month;
        if (1700..=2500).contains(&year) && (1..=12).contains(&month) {
            self.month = Month {
                year,
                month: month as u8,
            };
        }
    }

    fn sync_active_setting(&mut self) {
        if self.team_scope {
            if self.team_setting.is_some() {
                self.team_setting = Some(self.setting.clone());
            }
        } else {
            self.personal_setting = self.setting.clone();
        }
    }

    fn configure_team(&mut self, cfg: &crate::config::Config) -> bool {
        let enabled = cfg.team.enabled;
        let root = if enabled { crate::team::active_root(&cfg.team) } else { None };
        let changed = self.team_enabled != enabled || self.team_root != root;
        self.team_enabled = enabled;
        self.team_display_name = team_sync::display_name(&cfg.team.display_name);
        if changed {
            if self.pending_save {
                self.sync_active_setting();
                if let Some(yaml) =
                    self.team_setting.as_ref().and_then(|s| s.to_yaml().ok())
                {
                    team_sync::save_conflict_draft(
                        Pack::Calendar,
                        self.team_root.as_deref(),
                        &yaml,
                    );
                }
            }
            self.reload_after_save = false;
            self.poll_generation += 1;
            self.poll_in_flight = false;
            self.save_generation += 1;
            self.save_in_flight = false;
            self.pending_save = false;
            self.external_update = false;
            self.status.clear();
            self.foreign_lock = None;
            if let Some(lock) = self.edit_lock.take() {
                lock.release();
            }
        }
        self.team_root = root.clone();
        self.sync_active_setting();
        // Unsaved team edits live in the cached setting; reopening
        // must not reload over them.
        let keep = !changed
            && (self.pending_save || self.save_in_flight)
            && self.team_setting.is_some();
        if !keep {
            let display_name = self.team_display_name.clone();
            self.team_setting = root.map(|root| {
                CalendarSetting::load_team(
                    crate::team::existing_calendar_file(&root),
                    display_name,
                )
            });
            self.team_stamp_seen = self
                .team_setting
                .as_ref()
                .map(|setting| team_sync::watch_stamp(setting.file()));
            self.external_update = false;
        }
        if !self.team_enabled || self.team_setting.is_none() {
            self.team_scope = false;
        }
        self.setting = if self.team_scope {
            self.team_setting.clone().unwrap_or_default()
        } else {
            self.personal_setting.clone()
        };
        self.show_stored_month();
        self.feed_range = None;
        self.first = 0;
        self.hovered = None;
        changed
    }

    fn set_team_scope(&mut self, team: bool) {
        if team && self.team_setting.is_none() {
            return;
        }
        self.sync_active_setting();
        if let Some(lock) = self.edit_lock.take() {
            lock.release();
        }
        self.team_scope = team;
        self.feed_notice = None;
        self.setting = if self.team_scope {
            self.team_setting.clone().unwrap_or_default()
        } else {
            self.personal_setting.clone()
        };
        self.show_stored_month();
        self.feed_range = None;
        self.first = 0;
        self.hovered = None;
    }

    /// Each followed calendar's chip width: checkbox, gap, name, padding.
    fn feed_chip_widths(p: &Painter, list: &[feeds::Feed]) -> Vec<f32> {
        let style = TextStyle { size: 12.0, weight: 600, ..TextStyle::default() };
        list.iter()
            .map(|f| 7.0 + 14.0 + 6.0 + p.text_width(&f.name, &style).min(FEED_NAME_MAX_W) + 9.0)
            .collect()
    }

    /// The bottom strip: a checkbox chip per followed calendar, ticked
    /// ones overlaid on the month in their colour.
    fn draw_feeds(&mut self, p: &mut Painter, r: RectF, hits: &mut Vec<HitRegion>) {
        let theme = p.theme.clone();
        let list = feeds::feeds();
        let widths = Self::feed_chip_widths(p, &list);
        for (i, (f, chip)) in list.iter().zip(feed_chip_rects(&widths, r)).enumerate() {
            let colour = feed_colour(f.colour, &theme);
            if f.shown {
                p.round_rect(chip, FEED_CHIP_H / 2.0, Rgba(colour.0, colour.1, colour.2, 0x2E));
                p.round_rect_stroke(chip, FEED_CHIP_H / 2.0, 1.0, colour);
            } else {
                p.round_rect(
                    chip,
                    FEED_CHIP_H / 2.0,
                    Rgba(theme.text.0, theme.text.1, theme.text.2, 0x0D),
                );
                p.round_rect_stroke(
                    chip,
                    FEED_CHIP_H / 2.0,
                    1.0,
                    Rgba(theme.text.0, theme.text.1, theme.text.2, 0x2A),
                );
            }
            let tick = RectF {
                x: chip.x + 7.0,
                y: chip.y + (FEED_CHIP_H - 14.0) / 2.0,
                w: 14.0,
                h: 14.0,
            };
            if f.shown {
                p.round_rect(tick, 4.0, colour);
                p.icon('\u{E73E}', tick, 9.0, Rgba(0xFF, 0xFF, 0xFF, 0xFF));
            } else {
                p.round_rect_stroke(tick, 4.0, 1.5, colour);
            }
            let style = TextStyle {
                size: 12.0,
                weight: if f.shown { 600 } else { 400 },
                color: if f.shown { theme.text } else { theme.subtext },
                ellipsis: true,
                ..TextStyle::default()
            };
            p.text(
                &f.name,
                RectF {
                    x: tick.x + tick.w + 6.0,
                    y: chip.y,
                    w: (chip.x + chip.w - 9.0) - (tick.x + tick.w + 6.0),
                    h: chip.h,
                },
                &style,
            );
            hits.push(HitRegion {
                rect: chip,
                action: Action::Cal(CalAction::ToggleFeed(i)),
                drag: false,
            });
        }
    }

    fn draw_scope(&mut self, p: &mut Painter, r: RectF, hits: &mut Vec<HitRegion>) {
        let theme = p.theme.clone();
        let mut x = r.x;
        for (team, label) in [
            (false, i18n::text(key::PERSONAL)),
            (true, i18n::text(key::TEAM_SCOPE)),
        ] {
            let enabled = !team || self.team_setting.is_some();
            let on = self.team_scope == team;
            let style = TextStyle {
                size: 11.0,
                weight: if on { 600 } else { 400 },
                color: if !enabled {
                    Rgba(theme.subtext.0, theme.subtext.1, theme.subtext.2, 0x66)
                } else if on {
                    theme.text
                } else {
                    theme.subtext
                },
                align: Align::Center,
                ..TextStyle::default()
            };
            let w = tab_chip_width_for(p, label, &style, 10.0, 0.0);
            let chip = RectF { x, y: r.y, w, h: r.h };
            p.round_rect(
                chip,
                chip.h / 2.0,
                Rgba(theme.text.0, theme.text.1, theme.text.2, if on { 0x28 } else { 0x10 }),
            );
            draw_label_button(p, chip, label, &style);
            if enabled {
                hits.push(HitRegion {
                    rect: chip,
                    action: Action::Cal(CalAction::SetTeamScope(team)),
                    drag: false,
                });
            }
            x += w + 6.0;
        }
        let mut status_right = r.x + r.w;
        if self.external_update || self.pending_save || self.foreign_lock.is_some() {
            let button = RectF { x: r.x + r.w - r.h, y: r.y, w: r.h, h: r.h };
            p.icon('\u{E72C}', button, 12.0, theme.accent);
            hits.push(HitRegion {
                rect: button,
                action: Action::Cal(CalAction::ReloadTeam),
                drag: false,
            });
            self.tips.push(button, CalTip::ReloadTeam);
            status_right = button.x;
        }
        let status = self.team_status_text();
        if !status.is_empty() && status_right > x + 8.0 {
            let color = if self.external_update || !self.status.is_empty() {
                theme.accent
            } else {
                theme.subtext
            };
            p.text(
                &status,
                RectF { x: x + 8.0, y: r.y, w: status_right - x - 8.0, h: r.h },
                &TextStyle {
                    size: 10.5,
                    color,
                    align: Align::Right,
                    ellipsis: true,
                    ..TextStyle::default()
                },
            );
        }
    }

    fn team_status_text(&self) -> String {
        if !self.status.is_empty() {
            return self.status.clone();
        }
        if self.external_update {
            return i18n::text(key::TEAM_EXTERNAL_UPDATE).to_string();
        }
        if let Some(owner) = &self.foreign_lock {
            return team_sync::locked_text(owner);
        }
        if self.team_scope {
            return team_sync::status_text(&self.setting.stamp());
        }
        String::new()
    }

    fn reload_team(&mut self, hwnd: HWND) {
        if self.team_root.is_none() {
            return;
        };
        if (self.pending_save || self.team_busy())
            && !team_sync::confirm_reload_discard(hwnd)
        {
            return;
        }
        if self.save_in_flight {
            self.reload_after_save = true;
            return;
        }
        self.reload_team_confirmed();
    }

    fn reload_team_confirmed(&mut self) {
        let Some(root) = self.team_root.clone() else {
            return;
        };
        if let Some(mut editor) = self.editor.take() {
            editor.release();
        }
        if let Some(lock) = self.edit_lock.take() {
            lock.release();
        }
        self.pending_save = false;
        self.save_again = false;
        self.external_update = false;
        self.status.clear();
        let (year, month, sunday) = (
            self.setting.view_year,
            self.setting.view_month,
            self.setting.week_starts_sunday,
        );
        self.team_setting = Some(CalendarSetting::load_team(
            crate::team::existing_calendar_file(&root),
            self.team_display_name.clone(),
        ));
        self.team_stamp_seen = self
            .team_setting
            .as_ref()
            .map(|setting| team_sync::watch_stamp(setting.file()));
        if self.team_scope {
            self.setting = self.team_setting.clone().unwrap_or_default();
            self.setting.view_year = year;
            self.setting.view_month = month;
            self.setting.week_starts_sunday = sunday;
            self.feed_range = None;
            self.hovered = None;
        }
    }

    fn team_busy(&self) -> bool {
        self.pending_save || self.save_in_flight || self.editor.is_some()
    }

    fn acquire_edit_lock(&mut self) -> bool {
        if !self.team_scope || self.edit_lock.is_some() {
            return true;
        }
        if self.team_root.is_none() {
            return true;
        }
        self.acquire_team_lock()
    }

    /// Takes the team calendar's lock even when the view is still personal,
    /// so a new event can be saved there.
    fn acquire_team_lock(&mut self) -> bool {
        if self.edit_lock.is_some() {
            return true;
        }
        let Some(root) = self.team_root.clone() else {
            return false;
        };
        match EditLock::acquire(&root, "Calendar", "Calendar", &self.team_display_name) {
            Ok(lock) => {
                self.edit_lock = Some(lock);
                self.foreign_lock = None;
                true
            }
            Err(owner) => {
                self.status = team_sync::locked_text(&owner);
                self.foreign_lock = Some(owner);
                false
            }
        }
    }

    /// This PC, plus the team calendar when it can actually be written.
    fn offered_homes(&self) -> Vec<EventHome> {
        let team = self.team_enabled
            && self.team_root.is_some()
            && self
                .team_setting
                .as_ref()
                .is_some_and(|setting| !setting.load_failed())
            && self.foreign_lock.is_none();
        source::homes_for(team)
    }

    fn readonly_targets(&self) -> Vec<(String, Rgba)> {
        feeds::feeds()
            .into_iter()
            .map(|f| (f.name, f.colour))
            .collect()
    }

    fn remember_home(&mut self, home: EventHome) {
        if self.saved_home == Some(home) {
            return;
        }
        self.saved_home = Some(home);
        source::store_saved_home(home);
    }

    fn show_feed_notice(&mut self, name: &str, google: bool) {
        self.feed_notice = Some(source::readonly_notice(name, google));
    }

    fn release_edit_lock_if_idle(&mut self) {
        if self.editor.is_none() && !self.pending_save && !self.save_in_flight {
            if let Some(lock) = self.edit_lock.take() {
                lock.release();
            }
        }
    }

    fn poll_team_if_due(&mut self) {
        if !self.open
            || !self.team_enabled
            || self.team_root.is_none()
            || (self.poll_in_flight && self.last_poll.elapsed() < team_sync::POLL_TIMEOUT)
            || self.save_in_flight
            || self.last_poll.elapsed() < team_sync::POLL
        {
            return;
        }
        self.last_poll = Instant::now();
        if let Some(lock) = self.edit_lock.as_mut()
            && !lock.refresh()
            && self.status.is_empty()
        {
            self.status = i18n::text(key::TEAM_LOCKED).to_string();
        }
        let (Some(root), Some(tx)) = (self.team_root.clone(), self.tx.clone()) else {
            return;
        };
        self.poll_in_flight = true;
        self.poll_generation += 1;
        self.poll_save_generation = self.save_generation;
        let generation = self.poll_generation;
        let known = if self.external_update && !self.team_busy() {
            None
        } else {
            self.team_stamp_seen
        };
        let display_name = self.team_display_name.clone();
        let own_lock = self.edit_lock.as_ref().map(|lock| lock.owner().lock_id.clone());
        let spawned = std::thread::Builder::new()
            .name("team-calendar-poll".into())
            .spawn(move || {
                let file = crate::team::existing_calendar_file(&root);
                let stamp = team_sync::watch_stamp(&file);
                let lock_owner = team_sync::foreign_lock_owner(
                    &root,
                    "Calendar",
                    "Calendar",
                    own_lock.as_deref(),
                );
                let vanished =
                    stamp == WatchStamp::Missing && known != Some(WatchStamp::Missing);
                let stamp = if vanished { known.unwrap_or(stamp) } else { stamp };
                let loaded = (!vanished
                    && known != Some(stamp)
                    && stamp != WatchStamp::Unreadable)
                    .then(|| Box::new(CalendarSetting::load_team(file, display_name)));
                tx.send(AppEvent::TeamCalendarRefresh {
                    root,
                    generation,
                    stamp,
                    lock_owner,
                    loaded,
                });
            });
        if spawned.is_err() {
            self.poll_in_flight = false;
        }
    }

    fn team_refreshed(
        &mut self,
        root: &std::path::Path,
        generation: u64,
        stamp: WatchStamp,
        lock_owner: Option<LockOwner>,
        loaded: Option<Box<CalendarSetting>>,
    ) -> bool {
        if generation != self.poll_generation || self.team_root.as_deref() != Some(root) {
            return false;
        }
        self.poll_in_flight = false;
        if self.poll_save_generation != self.save_generation {
            return false;
        }
        let lock_changed = self.foreign_lock != lock_owner;
        self.foreign_lock = lock_owner;
        let Some(loaded) = loaded else {
            if stamp != WatchStamp::Unreadable {
                self.team_stamp_seen = Some(stamp);
            }
            if stamp == WatchStamp::Missing {
                self.external_update = false;
            }
            if lock_changed
                && self.foreign_lock.is_none()
                && self.pending_save
                && !self.save_in_flight
                && self.editor.is_none()
            {
                self.save_setting();
                return true;
            }
            return lock_changed;
        };
        match team_sync::refresh_decision(true, self.team_busy()) {
            Refresh::Reload => {
                self.team_stamp_seen = Some(stamp);
                self.external_update = false;
                self.status.clear();
                // The viewed month and picked day are this panel's,
                // not the shared file's.
                let (year, month, sunday) = (
                    self.setting.view_year,
                    self.setting.view_month,
                    self.setting.week_starts_sunday,
                );
                self.team_setting = Some((*loaded).clone());
                if self.team_scope {
                    self.setting = *loaded;
                    self.setting.view_year = year;
                    self.setting.view_month = month;
                    self.setting.week_starts_sunday = sunday;
                    self.feed_range = None;
                    self.hovered = None;
                }
                true
            }
            Refresh::MarkExternal => {
                if !self.external_update {
                    self.external_update = true;
                    self.status =
                        i18n::text(key::TEAM_EXTERNAL_UPDATE_EDITING).to_string();
                    return true;
                }
                lock_changed
            }
            Refresh::Nothing => lock_changed,
        }
    }

    fn team_saved(
        &mut self,
        root: &std::path::Path,
        generation: u64,
        stamp: WatchStamp,
        result: Result<Box<CalendarSetting>, team_sync::SaveFailure>,
    ) -> bool {
        if generation != self.save_generation || self.team_root.as_deref() != Some(root) {
            return false;
        }
        self.save_in_flight = false;
        match result {
            Ok(saved) => {
                self.team_stamp_seen = Some(stamp);
                self.external_update = false;
                if self.team_scope {
                    self.setting.adopt_saved(&saved);
                }
                if let Some(team_setting) = self.team_setting.as_mut() {
                    team_setting.adopt_saved(&saved);
                }
                if self.save_again {
                    self.save_again = false;
                    self.save_setting();
                } else {
                    self.pending_save = false;
                    self.status.clear();
                }
                self.sync_active_setting();
                self.release_edit_lock_if_idle();
                if self.reload_after_save && !self.save_in_flight {
                    self.reload_after_save = false;
                    self.reload_team_confirmed();
                }
                true
            }
            Err(failure) => {
                let draft = if self.save_again {
                    self.team_setting
                        .as_ref()
                        .and_then(|setting| setting.to_yaml().ok())
                        .and_then(|yaml| {
                            team_sync::save_conflict_draft(
                                Pack::Calendar,
                                self.team_root.as_deref(),
                                &yaml,
                            )
                        })
                        .or(failure.draft.clone())
                } else {
                    failure.draft.clone()
                };
                self.save_again = false;
                self.pending_save = true;
                self.status = team_sync::save_failure_text(
                    failure.kind,
                    draft.as_deref(),
                    failure.lock_owner.as_ref(),
                );
                log::debug(&format!("keeping the team calendar failed: {}", failure.message));
                self.sync_active_setting();
                if self.reload_after_save {
                    self.reload_after_save = false;
                    self.reload_team_confirmed();
                }
                true
            }
        }
    }

    fn save_setting(&mut self) {
        if self.team_scope && self.team_root.is_some() {
            self.save_team();
            self.sync_active_setting();
            return;
        }
        match self.setting.save() {
            Ok(()) => self.sync_active_setting(),
            Err(e) => log::debug(&format!("keeping the calendar failed: {e}")),
        }
    }

    /// Saves the shared Calendar.yaml on a worker, like the Todo tab.
    /// Month navigation alone is clean (view state is personal), so
    /// it spawns nothing and writes nothing.
    fn save_team(&mut self) {
        if self.save_in_flight {
            self.pending_save = true;
            self.save_again = true;
            return;
        }
        if self.setting.is_clean() {
            self.pending_save = false;
            if !self.external_update {
                self.status.clear();
            }
            self.release_edit_lock_if_idle();
            return;
        }
        self.pending_save = true;
        let (Some(root), Some(tx)) = (self.team_root.clone(), self.tx.clone()) else {
            match self.setting.save() {
                Ok(()) => {
                    self.pending_save = false;
                    self.status.clear();
                }
                Err(e) => {
                    self.status = team_sync::save_failure_text(e.kind(), None, None);
                    log::debug(&format!("keeping the team calendar failed: {e}"));
                }
            }
            return;
        };
        self.save_in_flight = true;
        self.save_generation += 1;
        let generation = self.save_generation;
        let mut setting = self.setting.clone();
        let own_lock = self.edit_lock.as_ref().map(|lock| lock.owner().lock_id.clone());
        let spawned = std::thread::Builder::new()
            .name("team-calendar-save".into())
            .spawn(move || {
                let yaml = setting.to_yaml().ok();
                let result = team_sync::save_with_lock_check(
                    &root,
                    Pack::Calendar,
                    "Calendar",
                    own_lock.as_deref(),
                    yaml,
                    || setting.save(),
                )
                .map(|()| Box::new(setting.clone()));
                let stamp = team_sync::watch_stamp(setting.file());
                tx.send(AppEvent::TeamCalendarSaved {
                    root,
                    generation,
                    stamp,
                    result,
                });
            });
        if spawned.is_err() {
            self.save_in_flight = false;
            self.status = i18n::text(key::TEAM_SAVE_FAILED).to_string();
        }
    }

    fn save_view(&mut self) {
        self.setting
            .set_view_month(self.month.year, self.month.month.into());
        self.save_setting();
    }

    /// The memo tab's "send to Calendar": an all-day event today, the same
    /// as the first generation's AddEventFromMemo.
    fn add_memo_event(&mut self, title: &str, memo: &str) -> bool {
        let title = title.trim();
        if title.is_empty() {
            return false;
        }
        let today = Day::today();
        let mut event = CalendarEvent::new(today);
        event.title = title.to_string();
        event.is_all_day = true;
        event.start_time.clear();
        event.end_time.clear();
        event.memo = memo.to_string();
        self.setting.upsert(event);
        self.picked = today;
        self.month = Month::of(today);
        self.first = 0;
        self.feed_range = None;
        self.save_setting();
        self.save_view();
        true
    }

    fn week_starts(&self) -> u8 {
        if self.setting.week_starts_sunday {
            6
        } else {
            0
        }
    }

    fn go_to(&mut self, d: Day) {
        self.picked = d;
        self.month = Month::of(d);
        self.first = 0;
        self.hovered = None;
        self.feed_notice = None;
        self.save_view();
    }

    fn open_new_event(&mut self, date: Day, ctx: &mut Ctx) {
        let mut homes = self.offered_homes();
        let mut home = source::choose_home(self.saved_home, &homes);
        if home == EventHome::Team && !self.acquire_team_lock() {
            home = EventHome::ThisPc;
            homes.retain(|h| *h != EventHome::Team);
        }
        let mut editor = Editor::new_in(date, home, homes, self.readonly_targets());
        editor.focus_default(ctx.hwnd);
        self.editor = Some(editor);
        self.hovered = None;
        self.over_grid = false;
        self.feed_notice = None;
    }

    fn open_edit_event(&mut self, id: &str, ctx: &mut Ctx) {
        if !self.acquire_edit_lock() {
            return;
        }
        let Some(event) = self.setting.event(id).cloned() else {
            self.release_edit_lock_if_idle();
            return;
        };
        let home = if self.team_scope {
            EventHome::Team
        } else {
            EventHome::ThisPc
        };
        let mut editor = Editor::edit(&event, home);
        editor.focus_default(ctx.hwnd);
        self.editor = Some(editor);
        self.hovered = None;
        self.over_grid = false;
        self.feed_notice = None;
    }

    fn delete_event(&mut self, id: &str, hwnd: HWND) -> bool {
        let Some(event) = self.setting.event(id).cloned() else {
            return false;
        };
        let title = if event.title.trim().is_empty() {
            i18n::text(key::CALENDAR_UNTITLED)
        } else {
            &event.title
        };
        let message = HSTRING::from(format!(
            "{}\n\n{}",
            i18n::text(key::CALENDAR_DELETE_SURE),
            title
        ));
        let caption = HSTRING::from(i18n::text(key::CALENDAR_DELETE));
        let answer = unsafe {
            MessageBoxW(
                Some(hwnd),
                PCWSTR(message.as_ptr()),
                PCWSTR(caption.as_ptr()),
                MB_YESNO | MB_ICONQUESTION | MB_DEFBUTTON2 | MB_SETFOREGROUND,
            )
        };
        if answer != IDYES {
            return false;
        }
        let removed = self.setting.remove(id);
        if removed {
            self.save_setting();
        }
        removed
    }

    fn finish_editor(&mut self, outcome: EditorOutcome) -> bool {
        match outcome {
            EditorOutcome::None => false,
            EditorOutcome::Changed => true,
            EditorOutcome::Close => {
                if let Some(mut editor) = self.editor.take() {
                    editor.release();
                }
                self.release_edit_lock_if_idle();
                true
            }
            EditorOutcome::Save { event, home } => {
                let is_new = self.editor.as_ref().is_some_and(|editor| editor.is_new());
                if is_new {
                    let homes = self.offered_homes();
                    let home = source::choose_home(home, &homes);
                    if home == EventHome::Team && !self.acquire_team_lock() {
                        if let Some(editor) = self.editor.as_mut() {
                            editor.drop_team_target();
                        }
                        return true;
                    }
                    if let Some(mut editor) = self.editor.take() {
                        editor.release();
                    }
                    self.remember_home(home);
                    self.store_new_event(home, event);
                    return true;
                }
                if let Some(mut editor) = self.editor.take() {
                    editor.release();
                }
                let day = event.date;
                self.setting.upsert(event);
                self.picked = day;
                self.month = Month::of(day);
                self.first = 0;
                self.save_view();
                true
            }
        }
    }

    /// Writes a new event to `home` and shows that calendar, so the event
    /// is on the day just saved.
    fn store_new_event(&mut self, home: EventHome, event: CalendarEvent) {
        let day = event.date;
        self.sync_active_setting();
        match home {
            EventHome::ThisPc => {
                self.personal_setting.upsert(event);
                self.team_scope = false;
                self.setting = self.personal_setting.clone();
            }
            EventHome::Team => {
                let Some(team) = self.team_setting.as_mut() else {
                    self.personal_setting.upsert(event);
                    self.team_scope = false;
                    self.setting = self.personal_setting.clone();
                    self.finish_stored_day(day);
                    self.release_edit_lock_if_idle();
                    return;
                };
                team.upsert(event);
                self.team_scope = true;
                self.setting = self.team_setting.clone().unwrap_or_default();
            }
        }
        self.finish_stored_day(day);
        if !self.team_scope {
            self.release_edit_lock_if_idle();
        }
    }

    fn finish_stored_day(&mut self, day: Day) {
        self.picked = day;
        self.month = Month::of(day);
        self.first = 0;
        self.feed_range = None;
        self.hovered = None;
        self.feed_notice = None;
        self.save_view();
    }

    fn editor_action(&mut self, action: &EditorAction, ctx: &mut Ctx) -> bool {
        let Some(editor) = self.editor.as_mut() else {
            return false;
        };
        let outcome = editor.on_action(action, ctx);
        if let EditorAction::PickHome(home) = action {
            if *home == EventHome::Team && !self.acquire_team_lock() {
                if let Some(editor) = self.editor.as_mut() {
                    editor.drop_team_target();
                }
            } else if let Some(editor) = self.editor.as_ref()
                && let Some(chosen) = editor.chosen_home()
            {
                self.remember_home(chosen);
            }
        }
        self.finish_editor(outcome)
    }

    /// Says due reminders from CalendarEventList once, and remembers the
    /// reminder key in the same file, like the first generation.
    fn check_event_reminders(&mut self) -> bool {
        let now = chrono::Local::now().naive_local();
        let due: Vec<_> = store::due_from(self.setting.events(), now)
            .into_iter()
            .filter(|item| {
                !self
                    .fired_reminders
                    .contains(&format!("{}:{}", item.event_id, item.key))
            })
            .collect();
        if due.is_empty() {
            return false;
        }
        for item in due.iter().take(5) {
            self.fired_reminders
                .insert(format!("{}:{}", item.event_id, item.key));
        }
        let mut previous = Vec::new();
        for item in due.iter().take(5) {
            let Some(mut event) = self.setting.event(&item.event_id).cloned() else {
                continue;
            };
            previous.push(event.clone());
            event.last_reminder_key = item.key.clone();
            self.setting.upsert(event);
        }
        // A team file never carries the personal reminder key (it is
        // cleared on save), and a direct save would bypass the save
        // worker and its lock check; the session set above remembers.
        if !self.team_scope && let Err(e) = self.setting.save() {
            // A panel built without a file is a picture or a test; there is
            // nowhere to remember the key, but the due event still shows.
            if e.kind() != std::io::ErrorKind::InvalidInput {
                for event in previous {
                    self.setting.upsert(event);
                }
                return false;
            }
        }
        for item in due.iter().take(5) {
            if let Some(event) = self.setting.event(&item.event_id) {
                let title = if event.title.trim().is_empty() {
                    i18n::text(key::CALENDAR_UNTITLED)
                } else {
                    &event.title
                };
                let when = if event.is_all_day {
                    format!(
                        "{} · {}",
                        text::date_long(event.date),
                        text::reminder(item.kind)
                    )
                } else {
                    format!(
                        "{} · {}",
                        text::date_time_short(item.event_time),
                        text::reminder(item.kind)
                    )
                };
                self.popups.push(PopupKind::Reminder {
                    what: title.to_string(),
                    when,
                });
            }
        }
        unsafe {
            let _ = MessageBeep(MB_ICONINFORMATION);
        }
        true
    }

    fn say_due_legacy(&mut self, now: i64) -> bool {
        let due = self.reminders.take_due(now);
        if due.is_empty() {
            return false;
        }
        self.popups.extend(due.iter().map(|r| PopupKind::Reminder {
            what: r.what.clone(),
            when: when_text(r.at, now),
        }));
        unsafe {
            let _ = MessageBeep(MB_ICONINFORMATION);
        }
        true
    }

    fn draw_head(&mut self, p: &mut Painter, r: RectF, hits: &mut Vec<HitRegion>) {
        let theme = p.theme.clone();
        let title = TextStyle {
            size: 14.0,
            weight: 600,
            color: theme.text,
            ..TextStyle::default()
        };
        let today_style = TextStyle {
            size: 11.0,
            weight: 600,
            color: theme.text,
            align: Align::Center,
            ..TextStyle::default()
        };
        let today_w =
            label_button_width_for(p, i18n::text(key::CALENDAR_TODAY), &today_style, 10.0, false);
        // Today in the middle, the arrows mirrored around it with equal gaps.
        let today = RectF {
            x: r.x + (r.w - today_w) / 2.0,
            w: today_w,
            y: r.y + 2.0,
            h: r.h - 4.0,
        };
        let years_left = today.x - 2.0 * (BUTTON + HEAD_GAP);
        let title_w = (years_left - (r.x + 8.0)).max(0.0);
        p.text(
            &text::month_year(self.month.year, self.month.month),
            RectF {
                x: r.x + 8.0,
                w: title_w,
                ..r
            },
            &title,
        );
        // Left to right: previous year, previous month.
        let mut x = years_left;
        for (symbol, action, tip) in [
            ("«", CalAction::MoveYears(-1), CalTip::PreviousYear),
            ("‹", CalAction::Move(-1), CalTip::PreviousMonth),
        ] {
            let cell = RectF { x, w: BUTTON, ..r };
            p.text(
                symbol,
                cell,
                &TextStyle {
                    size: 18.0,
                    weight: 600,
                    color: theme.text,
                    align: Align::Center,
                    ..TextStyle::default()
                },
            );
            hits.push(HitRegion {
                rect: cell,
                action: Action::Cal(action),
                drag: false,
            });
            self.tips.push(cell, tip);
            x += BUTTON + HEAD_GAP;
        }
        p.round_rect(
            today,
            today.h / 2.0,
            Rgba(theme.text.0, theme.text.1, theme.text.2, 0x1F),
        );
        draw_label_button(
            p,
            today,
            i18n::text(key::CALENDAR_TODAY),
            &today_style,
        );
        hits.push(HitRegion {
            rect: today,
            action: Action::Cal(CalAction::Today),
            drag: false,
        });
        // Next month, next year.
        let mut x = today.x + today.w + HEAD_GAP;
        for (symbol, action, tip) in [
            ("›", CalAction::Move(1), CalTip::NextMonth),
            ("»", CalAction::MoveYears(1), CalTip::NextYear),
        ] {
            let cell = RectF { x, w: BUTTON, ..r };
            p.text(
                symbol,
                cell,
                &TextStyle {
                    size: 18.0,
                    weight: 600,
                    color: theme.text,
                    align: Align::Center,
                    ..TextStyle::default()
                },
            );
            hits.push(HitRegion {
                rect: cell,
                action: Action::Cal(action),
                drag: false,
            });
            self.tips.push(cell, tip);
            x += BUTTON + HEAD_GAP;
        }
    }

    fn cell_hit(cell: RectF) -> RectF {
        cell.inset(0.75)
    }

    fn draw_month(&mut self, p: &mut Painter, r: RectF, today: Day, hits: &mut Vec<HitRegion>) {
        let theme = p.theme.clone();
        self.month_area = r;
        self.day_cells.clear();
        let days = self.month.grid(self.week_starts());
        let range = (days[0], days[41]);
        if self.feed_range != Some(range) {
            self.feed_cache = feeds::range(range.0, range.1);
            self.feed_range = Some(range);
        }
        let (cw, ch) = (r.w / 7.0, (r.h - NAMES_H) / 6.0);
        let holiday_countries = holidays::enabled();
        let name = TextStyle {
            size: 10.5,
            weight: 600,
            color: theme.subtext,
            align: Align::Center,
            ..TextStyle::default()
        };
        for i in 0..7 {
            let wd = text::weekday_column(i, self.week_starts());
            let colour = match wd {
                6 => sunday(&theme),
                5 => saturday(&theme),
                _ => theme.subtext,
            };
            p.text(
                text::weekday(wd),
                RectF {
                    x: r.x + i as f32 * cw,
                    y: r.y,
                    w: cw,
                    h: NAMES_H,
                },
                &TextStyle {
                    color: colour,
                    ..name
                },
            );
        }
        for (i, d) in days.iter().enumerate() {
            let cell = RectF {
                x: r.x + (i % 7) as f32 * cw,
                y: r.y + NAMES_H + (i / 7) as f32 * ch,
                w: cw,
                h: ch,
            };
            let hit = Self::cell_hit(cell);
            self.day_cells.push((*d, hit));
            let ours = Month::of(*d) == self.month;
            let holiday_names = self.holidays.names_on(*d, holiday_countries);
            let has_holiday = !holiday_names.is_empty();
            let holiday = holiday_names.join(" / ");
            let local: Vec<&CalendarEvent> = self.setting.events_on(*d);
            let mut feed_count = 0;
            let mut feed_dots = [Rgba(0, 0, 0, 0); 3];
            let mut feed_dot_count = 0;
            let mut feed_titles = [(Rgba(0, 0, 0, 0), ""); 2];
            let mut feed_title_count = 0;
            for placed in &self.feed_cache {
                let colour = feed_colour(placed.colour, &theme);
                if touches_day(&placed.event, *d) {
                    feed_count += 1;
                    if feed_dot_count < 3 {
                        feed_dots[feed_dot_count] = colour;
                        feed_dot_count += 1;
                    }
                    if feed_title_count < 2 && !placed.event.title.trim().is_empty() {
                        feed_titles[feed_title_count] = (colour, placed.event.title.as_str());
                        feed_title_count += 1;
                    }
                }
            }
            let weekend = d.weekday();
            let is_today = *d == today;
            let is_picked = *d == self.picked;
            let is_hovered = self.hovered == Some(*d);
            if is_picked {
                // Today keeps its rounded mark; the outline says it is picked too.
                if !is_today {
                    p.round_rect(
                        hit,
                        4.0,
                        Rgba(theme.accent.0, theme.accent.1, theme.accent.2, 0x1A),
                    );
                }
                p.round_rect_stroke(
                    hit,
                    4.0,
                    1.5,
                    Rgba(
                        theme.accent.0,
                        theme.accent.1,
                        theme.accent.2,
                        if theme.is_light() { 0xFF } else { 0x99 },
                    ),
                );
            } else if is_hovered && !is_today {
                p.round_rect(
                    hit,
                    4.0,
                    Rgba(theme.text.0, theme.text.1, theme.text.2, 0x0F),
                );
            }
            let number_colour = if !ours {
                number_outside_month(&theme)
            } else if weekend == 6 || has_holiday {
                sunday(&theme)
            } else if weekend == 5 {
                saturday(&theme)
            } else {
                theme.text
            };
            let number = d.day.to_string();
            let number_size = if ch < 30.0 {
                10.0
            } else if cw >= 62.0 && ch >= 48.0 {
                16.0
            } else {
                14.0
            };
            let mut number_style = TextStyle {
                size: number_size,
                weight: if is_today || is_picked { 700 } else { 500 },
                color: number_colour,
                align: Align::Center,
                ..TextStyle::default()
            };
            let number_rect = if is_today {
                let (w, h) = today_mark_size(
                    p.text_width(&number, &number_style),
                    number_size,
                    text_scale(),
                    hit.w,
                    hit.h,
                );
                let mark = RectF {
                    x: hit.x + (hit.w - w) / 2.0,
                    y: hit.y + (hit.h - h).min(2.0).max(0.0),
                    w,
                    h,
                };
                p.round_rect(mark, TODAY_MARK_RADIUS.min(w.min(h) / 2.0), theme.accent);
                number_style.color = on_accent(theme.accent);
                mark
            } else {
                RectF {
                    x: hit.x,
                    y: hit.y + 1.0,
                    w: hit.w,
                    h: 21.0f32.min((ch - 2.0).max(10.0)),
                }
            };
            p.text(&number, number_rect, &number_style);
            // A holiday is named in the cell when there is room; it is always
            // in the hover card and the day's own column.
            let holiday_line = has_holiday && cw >= 68.0 && ch >= 48.0;
            if holiday_line {
                p.text(
                    &holiday,
                    RectF {
                        x: hit.x + 2.0,
                        y: hit.y + 23.0,
                        w: hit.w - 4.0,
                        h: 12.0,
                    },
                    &TextStyle {
                        size: 8.5,
                        color: holiday_colour(&theme),
                        ellipsis: true,
                        align: Align::Center,
                        ..TextStyle::default()
                    },
                );
            }
            // Dots say which categories have something; the chips name the
            // first two when the cell is tall enough.
            let mut dots = [Rgba(0, 0, 0, 0); 3];
            let mut dot_count = 0;
            for event in &local {
                if dot_count == 3 {
                    break;
                }
                dots[dot_count] = category_colour(&event.category);
                dot_count += 1;
            }
            for colour in feed_dots.iter().take(feed_dot_count) {
                if dot_count == 3 {
                    break;
                }
                dots[dot_count] = *colour;
                dot_count += 1;
            }
            let dots_top = hit.y + if holiday_line { 36.0 } else { 28.0 };
            let dots_fit = dots_top + 5.0 <= hit.y + hit.h;
            if !dots_fit {
                dot_count = 0;
            }
            const CHIP_H: f32 = 13.0;
            const CHIP_GAP: f32 = 2.0;
            let chips_top = dots_top + 6.0;
            let chips_fit = if !dots_fit {
                0
            } else if chips_top + 2.0 * CHIP_H + CHIP_GAP <= hit.y + hit.h {
                2
            } else if chips_top + CHIP_H <= hit.y + hit.h {
                1
            } else {
                0
            };
            let mut chips = [(Rgba(0, 0, 0, 0), ""); 2];
            let mut chip_count = 0;
            if chips_fit > 0 {
                for event in &local {
                    if chip_count == chips_fit {
                        break;
                    }
                    if !event.title.trim().is_empty() {
                        chips[chip_count] =
                            (category_colour(&event.category), event.title.as_str());
                        chip_count += 1;
                    }
                }
                for (colour, title) in feed_titles.iter().take(feed_title_count) {
                    if chip_count == chips_fit {
                        break;
                    }
                    chips[chip_count] = (*colour, *title);
                    chip_count += 1;
                }
            }
            for (k, (colour, title)) in chips.iter().take(chip_count).enumerate() {
                let chip = RectF {
                    x: hit.x + 4.0,
                    y: chips_top + k as f32 * (CHIP_H + CHIP_GAP),
                    w: hit.w - 8.0,
                    h: CHIP_H,
                };
                p.round_rect(chip, 3.0, Rgba(colour.0, colour.1, colour.2, 0x2E));
                p.round_rect(RectF { w: 2.0, ..chip }, 1.0, *colour);
                p.text(
                    title,
                    RectF {
                        x: chip.x + 6.0,
                        w: chip.w - 9.0,
                        ..chip
                    },
                    &TextStyle {
                        size: 11.0,
                        weight: 500,
                        color: theme.text,
                        ellipsis: true,
                        align: Align::Left,
                        ..TextStyle::default()
                    },
                );
            }
            let total = local.len() + feed_count;
            let extra = total.saturating_sub(if chip_count > 0 {
                chip_count
            } else {
                dot_count
            });
            let show_extra = dots_fit && dot_count > 0 && extra > 0;
            if dots_fit && dot_count > 0 {
                let dots_w = dot_count as f32 * 5.0 + (dot_count as f32 - 1.0) * 2.0;
                let count_w = if show_extra { 20.0 } else { 0.0 };
                let group_w = dots_w + if show_extra { 3.0 + count_w } else { 0.0 };
                let start = hit.x + (hit.w - group_w) / 2.0;
                for (k, colour) in dots.iter().take(dot_count).enumerate() {
                    p.circle(start + 2.5 + k as f32 * 7.0, dots_top + 2.5, 2.5, *colour);
                }
                if show_extra {
                    p.text(
                        &format!("+{extra}"),
                        RectF {
                            x: start + dots_w + 3.0,
                            y: dots_top - 2.0,
                            w: count_w,
                            h: 10.0,
                        },
                        &TextStyle {
                            size: 9.0,
                            color: theme.subtext,
                            ellipsis: true,
                            align: Align::Left,
                            ..TextStyle::default()
                        },
                    );
                }
            }
            hits.push(HitRegion {
                rect: hit,
                action: Action::Cal(CalAction::Pick(*d)),
                drag: false,
            });
        }
    }

    /// The hover card for the day under the pointer, or none when the day has
    /// no local event, feed event or holiday.
    fn hover_tip(&self) -> Option<CalendarTip> {
        let day = self.hovered?;
        if !self.day_cells.iter().any(|(d, _)| *d == day) {
            return None;
        }
        let local = self.setting.events_on(day);
        let feed = feeds::on(day);
        let holiday_names = self.holidays.names_on(day, holidays::enabled());
        if local.is_empty() && feed.is_empty() && holiday_names.is_empty() {
            return None;
        }
        let events = hover_events(self.team_scope, &local, &feed, day);
        let hidden = local.len() + feed.len() - events.len();
        let more = (hidden > 0).then(|| format!("+{hidden} {}", i18n::text(key::CALENDAR_MORE)));
        Some(CalendarTip {
            title: text::date_long(day),
            holidays: holiday_names
                .iter()
                .map(|name| format!("{}: {name}", i18n::text(key::CALENDAR_HOLIDAY)))
                .collect(),
            events,
            more,
        })
    }

    fn detail_items(&self) -> Vec<DetailItem<'_>> {
        let mut items: Vec<DetailItem<'_>> = self
            .setting
            .events_on(self.picked)
            .into_iter()
            .map(DetailItem::Local)
            .chain(self.feeds_today().into_iter().map(DetailItem::Feed))
            .chain(
                self.reminders
                    .on(self.picked)
                    .into_iter()
                    .map(DetailItem::Legacy),
            )
            .collect();
        items.sort_by_key(|item| item.order());
        items
    }

    fn feeds_today(&self) -> Vec<feeds::Placed> {
        feeds::on(self.picked)
    }

    fn draw_day(&mut self, p: &mut Painter, r: RectF, today: Day, hits: &mut Vec<HitRegion>) {
        let theme = p.theme.clone();
        let compact = r.h < 180.0;
        let day = self.picked;
        let holiday_names = self.holidays.names_on(day, holidays::enabled());
        let extra_holidays = holiday_names.len().saturating_sub(1) as f32 * 15.0;
        let head_h = if compact { 48.0 } else { DETAIL_HEAD_H } + extra_holidays;
        let foot_h = if compact { 30.0 } else { DETAIL_FOOT_H };
        self.list_area = RectF {
            y: r.y + head_h,
            h: (r.h - head_h - foot_h).max(0.0),
            ..r
        };
        let (number_w, number_h, number_size, text_x) = if compact {
            (44.0, 34.0, 30.0, 46.0)
        } else {
            (58.0, 47.0, 38.0, 61.0)
        };
        p.text(
            &day.day.to_string(),
            RectF {
                x: r.x,
                y: r.y - 3.0,
                w: number_w,
                h: number_h,
            },
            &TextStyle {
                size: number_size,
                weight: 600,
                color: theme.text,
                ..TextStyle::default()
            },
        );
        p.text(
            text::weekday(day.weekday()),
            RectF {
                x: r.x + text_x,
                y: r.y + 3.0,
                w: r.w - text_x,
                h: 18.0,
            },
            &TextStyle {
                size: 13.0,
                weight: 600,
                color: theme.accent,
                ..TextStyle::default()
            },
        );
        p.text(
            &text::date_long(day),
            RectF {
                x: r.x + text_x,
                y: r.y + if compact { 19.0 } else { 22.0 },
                w: r.w - text_x,
                h: 17.0,
            },
            &TextStyle {
                size: 10.5,
                color: theme.subtext,
                ellipsis: true,
                ..TextStyle::default()
            },
        );
        for (line, name) in holiday_names.iter().enumerate() {
            p.text(
                name,
                RectF {
                    x: r.x + text_x,
                    y: r.y + if compact { 34.0 } else { 39.0 } + line as f32 * 15.0,
                    w: r.w - text_x,
                    h: 15.0,
                },
                &TextStyle {
                    size: 10.5,
                    color: holiday_colour(&theme),
                    ellipsis: true,
                    ..TextStyle::default()
                },
            );
        }
        let notice = self.feed_notice.clone();
        // Stay inside the list, above the footer, even when the column is short.
        let notice_h = if notice.is_some() {
            52.0_f32.min(self.list_area.h)
        } else {
            0.0
        };
        self.list_area = RectF {
            y: self.list_area.y + notice_h,
            h: (self.list_area.h - notice_h).max(0.0),
            ..self.list_area
        };
        if let Some(notice) = notice {
            let box_r = RectF {
                x: r.x,
                y: self.list_area.y - notice_h,
                w: r.w,
                h: (notice_h - 4.0).max(0.0),
            };
            p.round_rect(
                box_r,
                6.0,
                Rgba(theme.accent.0, theme.accent.1, theme.accent.2, 0x24),
            );
            let style = TextStyle {
                size: 10.5,
                ellipsis: false,
                ..TextStyle::default()
            };
            p.push_clip(box_r);
            if let Some(lines) = p.lines(&notice, (box_r.w - 12.0).max(1.0), &style) {
                p.draw_lines(&lines, box_r.x + 6.0, box_r.y + 4.0, theme.text);
            }
            p.pop_clip();
            hits.push(HitRegion {
                rect: box_r,
                action: Action::Cal(CalAction::DismissFeedNotice),
                drag: false,
            });
        }
        let items = self.detail_items();
        let visible = (self.list_area.h / DETAIL_ROW_H).floor().max(1.0) as usize;
        let first = self.first.min(items.len().saturating_sub(visible));
        let empty = items.is_empty();
        let mut y = self.list_area.y;
        let mut detail_tips = Vec::new();
        p.push_clip(self.list_area);
        for item in items.iter().skip(first).take(visible) {
            let row = RectF {
                y,
                h: DETAIL_ROW_H,
                ..self.list_area
            };
            match item {
                DetailItem::Local(event) => {
                    let colour = category_colour(&event.category);
                    p.round_rect(
                        RectF {
                            x: row.x,
                            y: row.y + 3.0,
                            w: 3.0,
                            h: row.h - 6.0,
                        },
                        1.5,
                        colour,
                    );
                    let title = if event.title.trim().is_empty() {
                        i18n::text(key::CALENDAR_UNTITLED)
                    } else {
                        &event.title
                    };
                    p.text(
                        title,
                        RectF {
                            x: row.x + 10.0,
                            y: row.y + 2.0,
                            w: row.w - 52.0,
                            h: 18.0,
                        },
                        &TextStyle {
                            size: 12.0,
                            weight: 600,
                            color: theme.text,
                            ellipsis: true,
                            ..TextStyle::default()
                        },
                    );
                    let detail = source::detail_line(
                        source::home_label(if self.team_scope {
                            EventHome::Team
                        } else {
                            EventHome::ThisPc
                        }),
                        &format!(
                            "{} · {} · {}",
                            text::event_time(event),
                            text::category(&event.category),
                            text::reminder(event.reminder_kind)
                        ),
                    );
                    p.text(
                        &detail,
                        RectF {
                            x: row.x + 10.0,
                            y: row.y + 20.0,
                            w: row.w - 52.0,
                            h: 14.0,
                        },
                        &TextStyle {
                            size: 9.5,
                            color: theme.subtext,
                            ellipsis: true,
                            ..TextStyle::default()
                        },
                    );
                    let edit = RectF {
                        x: row.x + row.w - 42.0,
                        y: row.y + 8.0,
                        w: 18.0,
                        h: 20.0,
                    };
                    let delete = RectF {
                        x: row.x + row.w - 22.0,
                        y: row.y + 8.0,
                        w: 18.0,
                        h: 20.0,
                    };
                    p.icon(GLYPH_EDIT, edit, 10.0, theme.subtext);
                    p.icon(GLYPH_REMOVE, delete, 10.0, theme.subtext);
                    hits.push(HitRegion {
                        rect: row,
                        action: Action::Cal(CalAction::EditEvent(event.id.clone())),
                        drag: false,
                    });
                    hits.push(HitRegion {
                        rect: delete,
                        action: Action::Cal(CalAction::DeleteEvent(event.id.clone())),
                        drag: false,
                    });
                    detail_tips.push((delete, CalTip::DeleteEvent));
                }
                DetailItem::Feed(placed) => {
                    let colour = feed_colour(placed.colour, &theme);
                    p.round_rect(
                        RectF {
                            x: row.x,
                            y: row.y + 3.0,
                            w: 3.0,
                            h: row.h - 6.0,
                        },
                        1.5,
                        colour,
                    );
                    p.text(
                        &placed.event.title,
                        RectF {
                            x: row.x + 10.0,
                            y: row.y + 2.0,
                            w: row.w - 18.0,
                            h: 18.0,
                        },
                        &TextStyle {
                            size: 12.0,
                            color: theme.text,
                            ellipsis: true,
                            ..TextStyle::default()
                        },
                    );
                    p.text(
                        &source::detail_line(&placed.name, &event_time(&placed.event, self.picked)),
                        RectF {
                            x: row.x + 10.0,
                            y: row.y + 20.0,
                            w: row.w - 18.0,
                            h: 14.0,
                        },
                        &TextStyle {
                            size: 9.5,
                            color: colour,
                            ellipsis: true,
                            ..TextStyle::default()
                        },
                    );
                    hits.push(HitRegion {
                        rect: row,
                        action: Action::Cal(CalAction::ReadOnlyFeed {
                            name: placed.name.clone(),
                            google: placed.google,
                        }),
                        drag: false,
                    });
                }
                DetailItem::Legacy(reminder) => {
                    p.icon(
                        GLYPH_BELL,
                        RectF {
                            x: row.x,
                            y: row.y + 2.0,
                            w: 16.0,
                            h: 18.0,
                        },
                        10.0,
                        theme.accent,
                    );
                    p.text(
                        &reminder.what,
                        RectF {
                            x: row.x + 20.0,
                            y: row.y + 2.0,
                            w: row.w - 46.0,
                            h: 18.0,
                        },
                        &TextStyle {
                            size: 12.0,
                            color: if reminder.said {
                                theme.subtext
                            } else {
                                theme.text
                            },
                            ellipsis: true,
                            ..TextStyle::default()
                        },
                    );
                    p.text(
                        &remind::when_text(reminder.at, remind::now()),
                        RectF {
                            x: row.x + 20.0,
                            y: row.y + 20.0,
                            w: row.w - 46.0,
                            h: 14.0,
                        },
                        &TextStyle {
                            size: 9.5,
                            color: theme.subtext,
                            ellipsis: true,
                            ..TextStyle::default()
                        },
                    );
                    let remove = RectF {
                        x: row.x + row.w - 22.0,
                        y: row.y + 8.0,
                        w: 18.0,
                        h: 20.0,
                    };
                    p.icon(GLYPH_REMOVE, remove, 10.0, theme.subtext);
                    hits.push(HitRegion {
                        rect: remove,
                        action: Action::Cal(CalAction::RemoveLegacy(
                            reminder.at,
                            reminder.what.clone(),
                        )),
                        drag: false,
                    });
                    detail_tips.push((remove, CalTip::RemoveReminder));
                }
            }
            y += DETAIL_ROW_H;
        }
        p.pop_clip();
        drop(items);
        for (rect, tip) in detail_tips {
            self.tips.push(rect, tip);
        }
        self.first = first;
        if empty {
            let message = if day == today {
                key::CALENDAR_NOTHING_ON_DAY
            } else {
                key::CALENDAR_NO_EVENTS
            };
            p.text(
                i18n::text(message),
                RectF {
                    x: self.list_area.x + 4.0,
                    y: self.list_area.y + 3.0,
                    w: self.list_area.w - 8.0,
                    h: 20.0,
                },
                &TextStyle {
                    size: 11.5,
                    color: theme.subtext,
                    ..TextStyle::default()
                },
            );
        }
        let foot_y = if compact {
            r.y + r.h - foot_h
        } else {
            r.y + r.h - DETAIL_FOOT_H + 5.0
        };
        if !compact {
            let week = RectF {
                x: r.x,
                y: foot_y,
                w: r.w,
                h: 20.0,
            };
            let week_text = if self.setting.week_starts_sunday {
                format!(
                    "{}: {}",
                    i18n::text(key::CALENDAR_WEEK_START),
                    i18n::text(key::CALENDAR_WEEK_STARTS_SUNDAY)
                )
            } else {
                format!(
                    "{}: {}",
                    i18n::text(key::CALENDAR_WEEK_START),
                    i18n::text(key::CALENDAR_WEEK_STARTS_MONDAY)
                )
            };
            p.text(
                &week_text,
                week,
                &TextStyle {
                    size: 10.0,
                    color: theme.subtext,
                    ellipsis: true,
                    ..TextStyle::default()
                },
            );
            hits.push(HitRegion {
                rect: week,
                action: Action::Cal(CalAction::ToggleWeekStart),
                drag: false,
            });
        }
        let add = RectF {
            x: r.x,
            y: if compact { foot_y + 2.0 } else { foot_y + 25.0 },
            w: r.w,
            h: 26.0,
        };
        p.round_rect(add, 7.0, theme.accent);
        p.icon(
            GLYPH_ADD,
            RectF {
                x: add.x + 9.0,
                w: 18.0,
                ..add
            },
            10.0,
            on_accent(theme.accent),
        );
        p.text(
            i18n::text(key::CALENDAR_ADD_EVENT),
            RectF {
                x: add.x + 29.0,
                w: add.w - 36.0,
                ..add
            },
            &TextStyle {
                size: 11.5,
                weight: 600,
                color: on_accent(theme.accent),
                ..TextStyle::default()
            },
        );
        hits.push(HitRegion {
            rect: add,
            action: Action::Cal(CalAction::NewEvent(self.picked)),
            drag: false,
        });
    }
}

/// One line of the day's list.
enum DetailItem<'a> {
    Local(&'a CalendarEvent),
    Feed(feeds::Placed),
    Legacy(&'a Reminder),
}

impl DetailItem<'_> {
    fn order(&self) -> (u8, String, String) {
        match self {
            DetailItem::Local(e) if e.is_all_day || e.start_time.is_empty() => {
                (0, String::new(), e.title.clone())
            }
            DetailItem::Local(e) => (1, e.start_time.clone(), e.title.clone()),
            DetailItem::Feed(p) if p.event.all_day => (0, String::new(), p.event.title.clone()),
            DetailItem::Feed(p) => (1, format!("{:012}", p.event.start), p.event.title.clone()),
            DetailItem::Legacy(r) => (2, format!("{:012}", r.at), r.what.clone()),
        }
    }
}

/// Tooltip lines for one day. The source leads, and a followed event keeps
/// its calendar's colour.
fn hover_events(
    team_scope: bool,
    local: &[&CalendarEvent],
    feed: &[feeds::Placed],
    day: Day,
) -> Vec<(Rgba, String)> {
    let mut events = Vec::new();
    let source = source::home_label(if team_scope {
        EventHome::Team
    } else {
        EventHome::ThisPc
    });
    for event in local.iter().take(5) {
        let title = if event.title.trim().is_empty() {
            i18n::text(key::CALENDAR_UNTITLED)
        } else {
            event.title.as_str()
        };
        events.push((
            category_colour(&event.category),
            source::tip_line(source, &text::event_time(event), title),
        ));
    }
    for placed in feed.iter().take(5usize.saturating_sub(events.len())) {
        events.push((
            placed.colour,
            source::tip_line(
                &placed.name,
                &event_time(&placed.event, day),
                &placed.event.title,
            ),
        ));
    }
    events
}

/// Whether an ICS event touches `day` (it may last several days).
fn touches_day(event: &Event, day: Day) -> bool {
    let start = day.number() * DAY_MIN;
    event.start < start + DAY_MIN && event.end.max(event.start + 1) > start
}

/// When an ICS event is, as the day's list says it.
fn event_time(e: &Event, day: Day) -> String {
    let midnight = day.number() * DAY_MIN;
    let clock = |minutes: i64| {
        let minutes = minutes.clamp(0, DAY_MIN - 1);
        format!("{:02}:{:02}", minutes / 60, minutes % 60)
    };
    match () {
        _ if e.all_day => i18n::text(key::CALENDAR_ALL_DAY).into(),
        _ if e.start < midnight => format!(
            "{} {}",
            i18n::text(key::CALENDAR_END),
            clock(e.end - midnight)
        ),
        _ => clock(e.start - midnight),
    }
}

/// Black or white, whichever reads better on the accent.
pub(crate) fn on_accent(c: Rgba) -> Rgba {
    crate::config::ink_on(c)
}

/// The first generation's category colours: red, blue, then green.
pub(crate) fn category_colour(category: &str) -> Rgba {
    match category {
        "重要" => Rgba(0xC6, 0x48, 0x48, 0xFF),
        "仕事" => Rgba(0x46, 0x73, 0xBE, 0xFF),
        _ => Rgba(0x46, 0x91, 0x5A, 0xFF),
    }
}

/// Where the feed chips go in the bottom strip `r`, wrapping to a new
/// row when one doesn't fit; a chip wider than the strip is clamped.
fn feed_chip_rects(widths: &[f32], r: RectF) -> Vec<RectF> {
    let mut out = Vec::with_capacity(widths.len());
    let (mut x, mut y) = (r.x, r.y + (FEED_ROW_H - FEED_CHIP_H) / 2.0);
    for w in widths {
        let w = (*w).min(r.w).max(0.0);
        if x > r.x && x + w > r.x + r.w {
            x = r.x;
            y += FEED_ROW_H;
        }
        out.push(RectF { x, y, w, h: FEED_CHIP_H });
        x += w + FEED_CHIP_GAP;
    }
    out
}

/// The strip's height for those chips in a strip `w` wide.
fn feed_strip_height(widths: &[f32], w: f32) -> f32 {
    if widths.is_empty() {
        return 0.0;
    }
    let rows = feed_chip_rects(widths, RectF { x: 0.0, y: 0.0, w, h: 0.0 })
        .last()
        .map_or(1, |last| ((last.y - (FEED_ROW_H - FEED_CHIP_H) / 2.0) / FEED_ROW_H) as usize + 1);
    rows as f32 * FEED_ROW_H
}

/// The sign-in banner weather and trains show, for a holiday refresh
/// a proxy answered instead of the source. The cached list stays.
fn draw_holiday_auth( p: &mut Painter, r: RectF, hits: &mut Vec<HitRegion>) {
    let theme = p.theme.clone();
    p.round_rect(r, 8.0, Rgba(theme.accent.0, theme.accent.1, theme.accent.2, 0x30));
    let label = i18n::text(key::AUTH_OPEN_SITE);
    let style = TextStyle {
        size: 10.5,
        weight: 600,
        color: theme.text,
        align: Align::Center,
        ..TextStyle::default()
    };
    let w = label_button_width_for(p, label, &style, 8.0, false);
    let button = RectF { x: r.x + r.w - 8.0 - w, y: r.y + 3.0, w, h: (r.h - 6.0).max(0.0) };
    p.text(
        i18n::text(key::AUTH_REQUIRED),
        RectF { x: r.x + 10.0, w: (button.x - r.x - 18.0).max(0.0), ..r },
        &TextStyle { size: 11.0, weight: 600, color: theme.text, ellipsis: true, ..TextStyle::default() },
    );
    p.round_rect(button, button.h / 2.0, Rgba(theme.accent.0, theme.accent.1, theme.accent.2, 0x50));
    draw_label_button(p, button, label, &style);
    hits.push(HitRegion { rect: button, action: Action::Cal(CalAction::OpenHolidayAuth), drag: false });
}


impl Panel for CalendarPanel {
    fn id(&self) -> PanelId {
        PanelId::Calendar
    }

    fn on_open(&mut self, ctx: &mut Ctx) {
        self.open = true;
        self.tx = Some(ctx.tx.clone());
        self.last_poll = Instant::now() - team_sync::POLL;
        self.configure_team(ctx.cfg);
        if self.editor.is_some() {
            self.acquire_edit_lock();
        }
        self.wheel = 0;
        self.picked = Day::today();
        self.show_stored_month();
        self.first = 0;
        self.hovered = None;
        self.reminders.see();
    }

    fn on_close(&mut self, _ctx: &mut Ctx) {
        self.open = false;
        if let Some(editor) = &mut self.editor {
            editor.release();
        }
        // The editor stays open across a close, but polling and the
        // heartbeat stop; release now and retake on reopen.
        if let Some(lock) = self.edit_lock.take() {
            lock.release();
        }
        self.reminders.see();
    }

    fn draw(&mut self, p: &mut Painter, area: RectF, hits: &mut Vec<HitRegion>) {
        self.tips.clear();
        let today = Day::today();
        let area = if holidays::auth_country().is_some() && area.h > 120.0 {
            draw_holiday_auth(p, RectF { h: 30.0, ..area }, hits);
            RectF { y: area.y + 34.0, h: area.h - 34.0, ..area }
        } else {
            area
        };
        let content = if self.team_enabled {
            self.draw_scope(
                p,
                RectF {
                    h: SCOPE_H,
                    ..area
                },
                hits,
            );
            RectF {
                y: area.y + SCOPE_H + 4.0,
                h: (area.h - SCOPE_H - 4.0).max(0.0),
                ..area
            }
        } else {
            area
        };
        let feed_list = feeds::feeds();
        let strip_h = if feed_list.is_empty() {
            0.0
        } else {
            feed_strip_height(&Self::feed_chip_widths(p, &feed_list), content.w)
        };
        let content = RectF {
            h: (content.h - strip_h).max(0.0),
            ..content
        };
        let day_w = if content.w >= 740.0 {
            DAY_W_WIDE
        } else if content.w >= 560.0 {
            DAY_W
        } else {
            DAY_W_NARROW
        };
        let left = RectF { w: day_w, ..content };
        self.draw_day(p, left, today, hits);
        let right = RectF {
            x: content.x + day_w + GAP,
            w: content.w - day_w - GAP,
            ..content
        };
        self.draw_head(p, RectF { h: HEAD_H, ..right }, hits);
        self.draw_month(
            p,
            RectF {
                y: right.y + HEAD_H + 2.0,
                h: right.h - HEAD_H - 2.0,
                ..right
            },
            today,
            hits,
        );
        if strip_h > 0.0 {
            self.draw_feeds(
                p,
                RectF {
                    y: content.y + content.h,
                    h: strip_h,
                    ..content
                },
                hits,
            );
        }
        if let Some(editor) = &mut self.editor {
            editor.draw(p, area, hits);
        }
    }

    fn on_action(&mut self, a: &Action, ctx: &mut Ctx) -> bool {
        let Action::Cal(a) = a else { return false };
        match a {
            CalAction::Move(by) => {
                self.month = self.month.moved(*by);
                self.hovered = None;
                self.save_view();
                true
            }
            CalAction::MoveYears(by) => {
                self.month = self.month.moved(by.saturating_mul(12));
                self.hovered = None;
                self.save_view();
                true
            }
            CalAction::Pick(d) => {
                self.go_to(*d);
                true
            }
            CalAction::Today => {
                self.go_to(Day::today());
                true
            }
            CalAction::ToggleWeekStart => {
                self.setting.week_starts_sunday = !self.setting.week_starts_sunday;
                self.save_setting();
                true
            }
            CalAction::NewEvent(day) => {
                self.open_new_event(*day, ctx);
                true
            }
            CalAction::EditEvent(id) => {
                self.open_edit_event(id, ctx);
                true
            }
            CalAction::DeleteEvent(id) => self.delete_event(id, ctx.hwnd),
            CalAction::RemoveLegacy(at, what) => {
                self.reminders.remove(*at, what);
                true
            }
            CalAction::ReloadTeam => {
                self.reload_team(ctx.hwnd);
                true
            }
            CalAction::SetTeamScope(team) => {
                self.set_team_scope(*team);
                true
            }
            CalAction::OpenHolidayAuth => {
                if let Some(country) = holidays::auth_country() {
                    shelf::open(holidays::auth_url(country));
                    self.holiday_retry_at = Some(Instant::now() + Duration::from_secs(5));
                }
                true
            }
            CalAction::ToggleFeed(i) => {
                feeds::toggle(*i);
                self.feed_range = None;
                true
            }
            CalAction::ReadOnlyFeed { name, google } => {
                self.show_feed_notice(name, *google);
                true
            }
            CalAction::DismissFeedNotice => {
                self.feed_notice = None;
                true
            }
            CalAction::Editor(action) => self.editor_action(action, ctx),
        }
    }

    fn on_event(&mut self, e: &AppEvent, ctx: &mut Ctx) -> bool {
        match e {
            AppEvent::TeamCalendarRefresh {
                root,
                generation,
                stamp,
                lock_owner,
                loaded,
            } => {
                return self.team_refreshed(
                    root,
                    *generation,
                    *stamp,
                    lock_owner.clone(),
                    loaded.clone(),
                );
            }
            AppEvent::TeamCalendarSaved {
                root,
                generation,
                stamp,
                result,
            } => return self.team_saved(root, *generation, *stamp, result.clone()),
            AppEvent::TimerTick => {
                self.poll_team_if_due();
                let now = Instant::now();
                if self.holiday_retry_at.is_some_and(|at| now >= at) {
                    self.holiday_retry_at = None;
                    holidays::retry_auth(ctx.tx);
                }
                if self
                    .last_reminder_check
                    .is_some_and(|at| now.duration_since(at) < REMINDER_CHECK_EVERY)
                {
                    return false;
                }
                self.last_reminder_check = Some(now);
                self.check_event_reminders()
            }
            AppEvent::ReminderDue => {
                let old = self.say_due_legacy(remind::now());
                let events = self.check_event_reminders();
                old || events
            }
            AppEvent::CalendarsChanged => {
                self.feed_range = None;
                true
            }
            AppEvent::HolidaysUpdated => {
                self.holidays = HolidaySet::load();
                self.feed_range = None;
                true
            }
            AppEvent::EventSoon { what, at } => {
                self.popups.push(PopupKind::Reminder {
                    what: what.clone(),
                    when: when_text(*at, remind::now()),
                });
                true
            }
            AppEvent::AddCalendarFromMemo { title, memo } => self.add_memo_event(title, memo),
            AppEvent::ConfigChanged if self.open => self.configure_team(ctx.cfg),
            _ => false,
        }
    }

    fn on_char(&mut self, c: char, ctx: &mut Ctx) -> bool {
        if self.editor.is_none() {
            return false;
        }
        let outcome = self
            .editor
            .as_mut()
            .map(|editor| editor.on_char(c, ctx))
            .unwrap_or(EditorOutcome::None);
        self.finish_editor(outcome);
        true
    }

    fn on_key(
        &mut self,
        key: windows::Win32::UI::Input::KeyboardAndMouse::VIRTUAL_KEY,
        ctx: &mut Ctx,
    ) -> bool {
        self.editor
            .as_mut()
            .is_some_and(|editor| editor.on_key(key, ctx.hwnd))
    }

    fn on_press(&mut self, x: f32, y: f32, ctx: &mut Ctx) -> bool {
        self.editor
            .as_mut()
            .is_some_and(|editor| editor.on_press(x, y, ctx))
    }

    fn on_press_move(&mut self, x: f32, y: f32) {
        if let Some(editor) = &mut self.editor {
            editor.on_press_move(x, y);
        }
    }

    fn on_context_menu(&mut self, x: f32, y: f32, ctx: &mut Ctx) -> bool {
        if self.editor.is_some() {
            return true;
        }
        let Some(day) = self
            .day_cells
            .iter()
            .find(|(_, r)| r.contains(x, y))
            .map(|(d, _)| *d)
        else {
            return false;
        };
        self.go_to(day);
        let events: Vec<CalendarEvent> = self.setting.events_on(day).into_iter().cloned().collect();
        let feed_events = feeds::on(day);
        const ADD: u32 = 1;
        const TODAY: u32 = 2;
        const WEEK: u32 = 3;
        const EDIT: u32 = 100;
        const DELETE: u32 = 200;
        const FEED: u32 = 300;
        let mut entries: Vec<(u32, String)> = Vec::new();
        entries.push((
            ADD,
            format!(
                "{} ({})",
                i18n::text(key::CALENDAR_ADD_EVENT),
                text::date_long(day)
            ),
        ));
        for (i, event) in events.iter().take(8).enumerate() {
            let title = if event.title.trim().is_empty() {
                i18n::text(key::CALENDAR_UNTITLED)
            } else {
                &event.title
            };
            entries.push((
                EDIT + i as u32,
                format!("{}: {title}", i18n::text(key::CALENDAR_EDIT_EVENT)),
            ));
            entries.push((
                DELETE + i as u32,
                format!("{}: {title}", i18n::text(key::CALENDAR_DELETE)),
            ));
        }
        for (i, placed) in feed_events.iter().take(6).enumerate() {
            let title = if placed.event.title.trim().is_empty() {
                i18n::text(key::CALENDAR_UNTITLED)
            } else {
                placed.event.title.as_str()
            };
            entries.push((FEED + i as u32, format!("{}: {title}", placed.name)));
        }
        entries.push((TODAY, i18n::text(key::CALENDAR_TODAY).to_string()));
        let week = if self.setting.week_starts_sunday {
            key::CALENDAR_WEEK_STARTS_MONDAY
        } else {
            key::CALENDAR_WEEK_STARTS_SUNDAY
        };
        entries.push((WEEK, i18n::text(week).to_string()));
        let refs: Vec<(u32, &str)> = entries
            .iter()
            .map(|(id, label)| (*id, label.as_str()))
            .collect();
        match shelf::context_menu(ctx.dev, ctx.cfg.active_theme(), ctx.hwnd, &refs) {
            Some(ADD) => {
                self.open_new_event(day, ctx);
                true
            }
            Some(TODAY) => {
                self.go_to(Day::today());
                true
            }
            Some(WEEK) => {
                self.setting.week_starts_sunday = !self.setting.week_starts_sunday;
                self.save_setting();
                true
            }
            Some(id) if (EDIT..EDIT + 8).contains(&id) => {
                if let Some(event) = events.get((id - EDIT) as usize) {
                    self.open_edit_event(&event.id, ctx);
                }
                true
            }
            Some(id) if (DELETE..DELETE + 8).contains(&id) => {
                if let Some(event) = events.get((id - DELETE) as usize) {
                    self.delete_event(&event.id, ctx.hwnd);
                }
                true
            }
            Some(id) if (FEED..FEED + 6).contains(&id) => {
                if let Some(placed) = feed_events.get((id - FEED) as usize) {
                    self.show_feed_notice(&placed.name, placed.google);
                }
                true
            }
            _ => true,
        }
    }

    fn hover_tooltip(&self, p: &Painter, max_w: f32) -> Option<MeasuredTooltip> {
        if let Some(tip) = self.tips.current() {
            return measure_label(p, i18n::text(cal_tip_key(tip)), max_w);
        }
        Some(Tooltip::Calendar(self.hover_tip()?).measure(p, max_w))
    }

    fn on_hover(&mut self, x: f32, y: f32, _ctx: &mut Ctx) -> bool {
        if let Some(editor) = &mut self.editor {
            self.over_day = false;
            self.over_grid = false;
            let editor_hover = editor.on_hover(x, y);
            let tip_hover = self.tips.hover(x, y);
            return editor_hover || tip_hover;
        }
        self.over_day = self.list_area.contains(x, y);
        self.over_grid = self.month_area.contains(x, y);
        let now = self
            .day_cells
            .iter()
            .find(|(_, r)| r.contains(x, y))
            .map(|(d, _)| *d);
        let tips = self.tips.hover(x, y);
        if now == self.hovered {
            return tips;
        }
        self.hovered = now;
        true
    }

    fn on_leave(&mut self) -> bool {
        self.over_day = false;
        self.over_grid = false;
        let tip = self.tips.leave();
        self.hovered.take().is_some() || tip
    }

    fn caret_rect(&self) -> Option<RectF> {
        self.editor.as_ref().and_then(|editor| editor.caret_rect())
    }

    fn holds_open(&self) -> bool {
        self.editor.is_some()
    }

    fn tick_ms(&self) -> Option<u32> {
        Some(REMINDER_LOOK_MS)
    }

    fn background_tick_ms(&self) -> Option<u32> {
        let poll = (self.open && self.team_enabled && self.team_root.is_some())
            .then_some(team_sync::POLL.as_millis() as u32);
        let now = chrono::Local::now().naive_local();
        let reminder = self.setting.next_pending_target(now).map(|target| {
            if target <= now {
                1000
            } else {
                let until = u64::try_from((target - now).num_milliseconds()).unwrap_or(0);
                (until + 500).clamp(1000, u64::from(REMINDER_LOOK_MS)) as u32
            }
        });
        match (poll, reminder) {
            (Some(poll), Some(reminder)) => Some(poll.min(reminder)),
            (poll, reminder) => poll.or(reminder),
        }
    }

    fn take_popups(&mut self) -> Vec<PopupKind> {
        std::mem::take(&mut self.popups)
    }

    /// One was said that the user may have missed.
    fn strip_indicator(&self, theme: &Theme) -> Option<StripIndicator> {
        self.reminders.unseen().then_some(StripIndicator {
            glyph: GLYPH_BELL,
            color: missed_colour(theme),
        })
    }

    /// One notch, one month; touchpads send notches in small pieces.
    fn on_wheel(&mut self, delta: i32) -> bool {
        if let Some(editor) = self.editor.as_mut() {
            return editor.on_wheel(delta);
        }
        // The day list scrolls over itself; the month only over the grid.
        if !self.over_day && !self.over_grid {
            return false;
        }
        self.wheel += delta;
        let notches = self.wheel / WHEEL_NOTCH;
        self.wheel -= notches * WHEEL_NOTCH;
        if notches == 0 {
            return false;
        }
        if self.over_day {
            self.first = self.first.saturating_add_signed(-notches as isize);
            return true;
        }
        self.month = self.month.moved(-notches);
        self.hovered = None;
        self.save_view();
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_icon_button_tip_has_words_in_japanese_english_and_korean() {
        for tip in [
            CalTip::PreviousYear,
            CalTip::PreviousMonth,
            CalTip::NextMonth,
            CalTip::NextYear,
            CalTip::ReloadTeam,
            CalTip::DeleteEvent,
            CalTip::RemoveReminder,
        ] {
            let label = cal_tip_key(tip);
            assert!(!label.is_empty(), "{tip:?}");
            for language in [i18n::Language::Ja, i18n::Language::En, i18n::Language::Ko] {
                let text = i18n::text_in(language, label);
                assert!(!text.is_empty(), "{tip:?} {language:?}");
                assert_ne!(text, label, "{tip:?} {language:?}");
            }
        }
    }

    #[test]
    fn todays_mark_is_wide_and_rounded_at_the_normal_text_size() {
        let (w, h) = today_mark_size(18.0, 16.0, 1.0, 80.0, 60.0);
        assert!(w > h);
        assert!(w > 25.0);
        assert!(w >= TODAY_MARK_MIN_W);
        assert!(h >= TODAY_MARK_MIN_H);
    }

    #[test]
    fn todays_mark_grows_with_large_numbers() {
        let measured = 44.0;
        let (w, h) = today_mark_size(measured, 16.0, 1.3, 200.0, 200.0);
        assert!(w >= measured + 2.0 * TODAY_MARK_PAD_X);
        assert!(h > TODAY_MARK_MIN_H);
    }

    #[test]
    fn todays_mark_shrinks_to_stay_inside_a_small_cell() {
        let (w, h) = today_mark_size(40.0, 16.0, 1.3, 22.0, 18.0);
        assert!(w <= 22.0);
        assert!(h <= 18.0);
    }

    #[test]
    fn one_and_two_digit_days_have_the_same_todays_mark() {
        let one = today_mark_size(12.0, 16.0, 1.3, 200.0, 200.0);
        let two = today_mark_size(24.0, 16.0, 1.3, 200.0, 200.0);
        assert_eq!(one, two);
    }

    fn hover_day() -> Day {
        Day {
            year: 2001,
            month: 2,
            day: 3,
        }
    }

    #[test]
    fn a_day_with_nothing_has_no_hover_tooltip() {
        let mut c = CalendarPanel::bare();
        let day = hover_day();
        c.hovered = Some(day);
        c.day_cells = vec![(day, RectF::default())];
        assert!(c.hover_tip().is_none());
    }

    #[test]
    fn a_day_with_a_local_event_has_a_hover_tooltip() {
        let mut c = CalendarPanel::bare();
        let day = hover_day();
        add(&mut c.setting, day, "Dentist", "10:00", false, "仕事");
        c.hovered = Some(day);
        c.day_cells = vec![(day, RectF::default())];
        let tip = c.hover_tip().expect("an event's day has a tooltip");
        assert_eq!(tip.title, text::date_long(day));
        assert_eq!(tip.events.len(), 1);
        assert!(tip.more.is_none());
        assert!(
            tip.events[0].1.starts_with(i18n::text(key::CALENDAR_SOURCE_THIS_PC)),
            "{}",
            tip.events[0].1
        );
    }

    #[test]
    fn a_team_event_is_labelled_as_the_team_on_the_tooltip() {
        let mut c = CalendarPanel::bare();
        let day = hover_day();
        add(&mut c.setting, day, "Stand-up", "09:30", false, "仕事");
        c.team_scope = true;
        c.hovered = Some(day);
        c.day_cells = vec![(day, RectF::default())];
        let tip = c.hover_tip().expect("tooltip");
        assert!(
            tip.events[0].1.starts_with(i18n::text(key::CALENDAR_SOURCE_TEAM)),
            "{}",
            tip.events[0].1
        );
    }

    #[test]
    fn a_followed_event_keeps_its_calendar_name_and_colour_on_the_tooltip() {
        let day = hover_day();
        let midnight = day.number() * DAY_MIN;
        let placed = feeds::Placed {
            colour: Rgba(0x34, 0xC7, 0x59, 0xFF),
            name: "가족용".into(),
            google: true,
            event: Event {
                title: "저녁".into(),
                start: midnight + 19 * 60,
                end: midnight + 20 * 60,
                all_day: false,
            },
        };
        let lines = hover_events(false, &[], &[placed.clone()], day);
        assert_eq!(lines.len(), 1);
        assert_eq!(lines[0].0, placed.colour);
        assert!(lines[0].1.starts_with("가족용"), "{}", lines[0].1);
        assert!(lines[0].1.contains("저녁"));
    }

    #[test]
    fn clicking_a_followed_event_does_not_open_the_editor() {
        let mut c = CalendarPanel::bare();
        c.editor = None;
        c.show_feed_notice("가족용", true);
        assert!(c.editor.is_none());
        let notice = c.feed_notice.as_deref().expect("a read-only notice");
        assert!(notice.contains("가족용"), "{notice}");
        assert!(notice.contains("Google"), "{notice}");
        assert!(notice.contains("読み取り専用"), "{notice}");
        c.show_feed_notice("Outlook", false);
        let notice = c.feed_notice.as_deref().expect("notice");
        assert!(notice.contains("Outlook"));
        assert!(!notice.contains("Google"), "{notice}");
        assert!(c.editor.is_none());
    }

    #[test]
    fn a_new_event_offers_only_calendars_that_can_be_written() {
        let mut c = CalendarPanel::bare();
        assert_eq!(c.offered_homes(), vec![EventHome::ThisPc]);
        c.team_enabled = true;
        c.team_root = Some(std::path::PathBuf::from("team"));
        c.team_setting = Some(CalendarSetting::default());
        assert_eq!(
            c.offered_homes(),
            vec![EventHome::ThisPc, EventHome::Team]
        );
        c.foreign_lock = Some(team_sync::LockOwner {
            lock_id: "other".into(),
            display_name: "Other".into(),
            account_name: String::new(),
            machine_name: String::new(),
            process_id: 1,
            heartbeat_utc: String::new(),
        });
        assert_eq!(
            c.offered_homes(),
            vec![EventHome::ThisPc],
            "a calendar someone else is editing is not a place to save"
        );
        c.foreign_lock = None;
        c.saved_home = Some(EventHome::Team);
        assert_eq!(
            source::choose_home(c.saved_home, &c.offered_homes()),
            EventHome::Team
        );
    }

    #[test]
    fn a_day_with_only_a_holiday_has_a_hover_tooltip() {
        let mut c = CalendarPanel::bare();
        let day = hover_day();
        c.holidays.cache_mut(holidays::HolidayCountry::Japan).replace(
            vec![CalendarHoliday::new(day, "Holiday".into())],
            "test",
            chrono::Local::now().naive_local(),
        );
        c.hovered = Some(day);
        c.day_cells = vec![(day, RectF::default())];
        let tip = c.hover_tip().expect("a holiday's day has a tooltip");
        assert_eq!(tip.holidays.len(), 1);
        assert!(tip.holidays[0].contains("Holiday"));
        assert!(tip.events.is_empty());
    }

    #[test]
    fn an_event_says_when_it_is_on_the_day_shown() {
        let d = Day {
            year: 2026,
            month: 12,
            day: 10,
        };
        let midnight = d.number() * DAY_MIN;
        let ev = |start: i64, end: i64, all_day| Event {
            title: String::new(),
            start,
            end,
            all_day,
        };
        assert_eq!(
            event_time(&ev(midnight, midnight + DAY_MIN, true), d),
            i18n::text(key::CALENDAR_ALL_DAY)
        );
        assert_eq!(
            event_time(&ev(midnight + 570, midnight + 600, false), d),
            "09:30"
        );
        assert!(
            event_time(&ev(midnight - 60, midnight + 90, false), d)
                .starts_with(i18n::text(key::CALENDAR_END))
        );
    }

    #[test]
    fn the_wheel_moves_whole_months_and_collects_small_steps() {
        let mut c = CalendarPanel::bare();
        c.month = Month {
            year: 2026,
            month: 12,
        };
        c.over_grid = true;
        assert!(c.on_wheel(-120));
        assert_eq!(
            c.month,
            Month {
                year: 2027,
                month: 1
            }
        );
        assert!(!c.on_wheel(60));
        assert!(c.on_wheel(60));
        assert_eq!(
            c.month,
            Month {
                year: 2026,
                month: 12
            }
        );
    }

    #[test]
    fn the_wheel_changes_months_only_over_the_day_grid() {
        let mut c = CalendarPanel::bare();
        c.month = Month {
            year: 2026,
            month: 12,
        };
        assert!(!c.on_wheel(-120));
        assert_eq!(
            c.month,
            Month {
                year: 2026,
                month: 12
            }
        );
        c.over_grid = true;
        assert!(c.on_wheel(-120));
        assert_eq!(
            c.month,
            Month {
                year: 2027,
                month: 1
            }
        );
    }

    #[test]
    fn picking_a_neighbouring_months_day_goes_there() {
        let mut c = CalendarPanel::bare();
        c.go_to(Day {
            year: 2027,
            month: 1,
            day: 2,
        });
        assert_eq!(
            (c.month, c.picked.day),
            (
                Month {
                    year: 2027,
                    month: 1
                },
                2
            )
        );
    }

    #[test]
    fn a_date_cell_is_almost_all_clickable() {
        let cell = RectF {
            x: 10.0,
            y: 20.0,
            w: 80.0,
            h: 60.0,
        };
        let hit = CalendarPanel::cell_hit(cell);
        assert!(hit.w * hit.h >= cell.w * cell.h * 0.94);
        assert!(cell.w - hit.w <= 2.0 && cell.h - hit.h <= 2.0);
    }

    #[test]
    fn events_show_on_their_own_date_only() {
        let day = Day {
            year: 2026,
            month: 12,
            day: 11,
        };
        let mut event = CalendarEvent::new(day);
        event.title = "Dentist".into();
        let mut setting = CalendarSetting::default();
        setting.upsert(event);
        assert_eq!(setting.events_on(day).len(), 1);
        assert!(
            setting
                .events_on(Day {
                    year: 2026,
                    month: 12,
                    day: 12
                })
                .is_empty()
        );
    }

    fn add(
        setting: &mut CalendarSetting,
        day: Day,
        title: &str,
        start: &str,
        all_day: bool,
        category: &str,
    ) {
        let mut event = CalendarEvent::new(day);
        event.title = title.into();
        event.start_time = start.into();
        event.is_all_day = all_day;
        event.category = category.into();
        setting.upsert(event);
    }

    #[test]
    #[ignore = "pictures to look at"]
    fn look_calendar() {
        let mut c = CalendarPanel::bare();
        let today = Day::today();
        add(
            &mut c.setting,
            today,
            "Water the plants",
            "19:00",
            false,
            "個人",
        );
        add(&mut c.setting, today, "Call Mum", "21:00", false, "個人");
        add(
            &mut c.setting,
            Day::from_number(today.number() + 3),
            "Dentist",
            "10:00",
            false,
            "仕事",
        );
        add(
            &mut c.setting,
            Day::from_number(today.number() + 8),
            "Hand in the report",
            "09:00",
            false,
            "重要",
        );
        c.picked = Day::from_number(today.number() + 3);
        crate::ui::painter::shot::tab(PanelId::Calendar, |p, area, hits| c.draw(p, area, hits));
    }

    #[test]
    #[ignore = "pictures to look at"]
    fn look_calendar_with_editor() {
        let mut c = CalendarPanel::bare();
        c.editor = Some(Editor::new_event(c.picked));
        crate::ui::painter::shot::tab(PanelId::Calendar, |p, area, hits| c.draw(p, area, hits));
    }

    #[test]
    #[ignore = "pictures to look at"]
    fn look_calendar_with_events() {
        let mut c = CalendarPanel::bare();
        let today = Day::today();
        add(&mut c.setting, today, "Stand-up", "09:30", false, "仕事");
        add(
            &mut c.setting,
            today,
            "Design review with the whole team",
            "14:00",
            false,
            "仕事",
        );
        add(&mut c.setting, today, "Pay rent", "", true, "重要");
        let now = today.number() * DAY_MIN;
        let ev = |title: &str, start: i64, len: i64, all_day| Event {
            title: title.into(),
            start,
            end: start + len,
            all_day,
        };
        feeds::pretend(
            &["Work", "Todoist"],
            vec![
                (0, ev("Stand-up", now + 9 * 60 + 30, 15, false)),
                (
                    0,
                    ev(
                        "Design review with the whole team",
                        now + 14 * 60,
                        60,
                        false,
                    ),
                ),
                (1, ev("Pay rent", now, DAY_MIN, true)),
                (0, ev("Sync", now + 3 * DAY_MIN + 600, 30, false)),
                (1, ev("Groceries", now + 3 * DAY_MIN, DAY_MIN, true)),
            ],
        );
        crate::ui::painter::shot::tab_as(
            "tab-calendar-events",
            PanelId::Calendar,
            |p, area, hits| c.draw(p, area, hits),
        );
    }

    #[test]
    #[ignore = "a picture for the README"]
    fn picture_calendar() {
        let mut c = CalendarPanel::bare();
        let today = Day::today();
        for (title, day, hour, category) in [
            ("Water the plants", 0, 19, "個人"),
            ("Call Mum", 0, 21, "個人"),
            ("Dentist", 3, 10, "仕事"),
            ("Hand in the report", 8, 9, "重要"),
            ("Film night", 12, 20, "個人"),
        ] {
            add(
                &mut c.setting,
                Day::from_number(today.number() + day),
                title,
                &format!("{hour:02}:00"),
                false,
                category,
            );
        }
        c.picked = today;
        crate::ui::painter::shot::tab(PanelId::Calendar, |p, area, hits| c.draw(p, area, hits));
    }

    #[test]
    fn feed_chips_wrap_and_the_strip_grows() {
        let r = RectF { x: 10.0, y: 400.0, w: 300.0, h: FEED_ROW_H };
        let one = feed_chip_rects(&[90.0, 90.0, 90.0], r);
        assert_eq!(one.len(), 3);
        assert!(one.iter().all(|c| c.y == one[0].y), "one row when they fit");
        assert_eq!(feed_strip_height(&[90.0, 90.0, 90.0], 300.0), FEED_ROW_H);
        let wrapped = feed_chip_rects(&[140.0, 140.0, 140.0], r);
        assert_eq!(wrapped[2].x, r.x, "the third wraps to the next row");
        assert_eq!(wrapped[2].y, one[0].y + FEED_ROW_H);
        assert_eq!(feed_strip_height(&[140.0, 140.0, 140.0], 300.0), 2.0 * FEED_ROW_H);
        assert_eq!(feed_strip_height(&[], 300.0), 0.0, "no calendars, no strip");
        let clamped = feed_chip_rects(&[500.0], r);
        assert_eq!(clamped[0].w, 300.0, "a long name is clamped, not overflowing");
    }

    #[test]
    #[ignore = "pictures to look at"]
    fn look_calendar_feed_chips() {
        let mut c = CalendarPanel::bare();
        let today = Day::today();
        let now = today.number() * DAY_MIN;
        let ev = |title: &str, start: i64, len: i64, all_day| Event {
            title: title.into(),
            start,
            end: start + len,
            all_day,
        };
        feeds::pretend_shown(
            &["家族", "会社", "個人"],
            &[true, true, false],
            vec![
                (0, ev("家族の夕食", now + 19 * 60, 60, false)),
                (1, ev("定例会議", now + 10 * 60, 30, false)),
                (2, ev("隠れた予定", now + 12 * 60, 30, false)),
            ],
        );
        c.picked = today;
        crate::ui::painter::shot::tab_as(
            "tab-calendar-feed-chips",
            PanelId::Calendar,
            |p, area, hits| c.draw(p, area, hits),
        );
    }
}
