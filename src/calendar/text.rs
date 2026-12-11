//! The Calendar tab's own words. Dates and weekdays follow the language
//! chosen in Settings, not the language of Windows.

use chrono::{Datelike, NaiveDateTime, Timelike};

use super::dates::Day;
use super::store::{CalendarEvent, ReminderKind};
use crate::i18n::{self, Language, key};

const MONTHS_EN: [&str; 12] = [
    "January",
    "February",
    "March",
    "April",
    "May",
    "June",
    "July",
    "August",
    "September",
    "October",
    "November",
    "December",
];
const MONTHS_SHORT_EN: [&str; 12] = [
    "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
];
const WEEKDAYS_EN: [&str; 7] = ["Mon", "Tue", "Wed", "Thu", "Fri", "Sat", "Sun"];
const WEEKDAYS_JA: [&str; 7] = ["月", "火", "水", "木", "金", "土", "日"];
const WEEKDAYS_KO: [&str; 7] = ["월", "화", "수", "목", "금", "토", "일"];

/// `month` is 1..=12.
pub fn month_year(year: i32, month: u8) -> String {
    let m = usize::from(month.saturating_sub(1)) % 12;
    match i18n::language() {
        Language::Ja => format!("{year}年 {}月", m + 1),
        Language::En => format!("{} {year}", MONTHS_EN[m]),
        Language::Ko => format!("{year}년 {}월", m + 1),
    }
}

/// 0 = Monday .. 6 = Sunday.
pub fn weekday(index: u8) -> &'static str {
    let i = usize::from(index % 7);
    match i18n::language() {
        Language::Ja => WEEKDAYS_JA[i],
        Language::En => WEEKDAYS_EN[i],
        Language::Ko => WEEKDAYS_KO[i],
    }
}

pub fn weekday_column(column: usize, week_starts: u8) -> u8 {
    (week_starts % 7 + column as u8) % 7
}

pub fn date_long(day: Day) -> String {
    let wd = weekday(day.weekday());
    match i18n::language() {
        Language::Ja => format!("{}/{}/{} ({wd})", day.year, day.month, day.day),
        Language::En => format!(
            "{wd}, {} {}, {}",
            MONTHS_SHORT_EN[usize::from(day.month - 1) % 12],
            day.day,
            day.year
        ),
        Language::Ko => format!("{}. {}. {} ({wd})", day.year, day.month, day.day),
    }
}

pub fn time(at: NaiveDateTime) -> String {
    format!("{:02}:{:02}", at.hour(), at.minute())
}

pub fn date_time_short(at: NaiveDateTime) -> String {
    match i18n::language() {
        Language::Ja => format!("{}/{} {}", at.month(), at.day(), time(at)),
        Language::En => format!(
            "{} {} {}",
            MONTHS_SHORT_EN[usize::from(at.month() as u8 - 1) % 12],
            at.day(),
            time(at)
        ),
        Language::Ko => format!("{}/{} {}", at.month(), at.day(), time(at)),
    }
}

pub fn event_time(event: &CalendarEvent) -> String {
    if event.is_all_day {
        return i18n::text(key::CALENDAR_ALL_DAY).to_string();
    }
    match (event.start_time.as_str(), event.end_time.as_str()) {
        ("", _) => String::new(),
        (start, "") => start.to_string(),
        (start, end) => format!("{start}-{end}"),
    }
}

pub fn category(stored: &str) -> &str {
    match stored {
        "個人" => i18n::text(key::CALENDAR_CATEGORY_PERSONAL),
        "仕事" => i18n::text(key::CALENDAR_CATEGORY_WORK),
        "重要" => i18n::text(key::CALENDAR_CATEGORY_IMPORTANT),
        other => other,
    }
}

pub fn reminder(kind: ReminderKind) -> &'static str {
    let key = match kind {
        ReminderKind::None => key::CALENDAR_REMINDER_NONE,
        ReminderKind::AtStart => key::CALENDAR_REMINDER_AT_START,
        ReminderKind::Before5 => key::CALENDAR_REMINDER_BEFORE_5,
        ReminderKind::Before15 => key::CALENDAR_REMINDER_BEFORE_15,
        ReminderKind::Before30 => key::CALENDAR_REMINDER_BEFORE_30,
        ReminderKind::AllDayMorning => key::CALENDAR_REMINDER_ALL_DAY_MORNING,
        ReminderKind::AllDayNoon => key::CALENDAR_REMINDER_ALL_DAY_NOON,
        ReminderKind::DayBeforeEvening => key::CALENDAR_REMINDER_DAY_BEFORE,
        ReminderKind::Custom => key::CALENDAR_REMINDER_CUSTOM,
    };
    i18n::text(key)
}
