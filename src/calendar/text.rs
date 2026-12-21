//! The Calendar tab's own words. Dates and weekdays follow the language
//! chosen in Settings, not the language of Windows.

use chrono::{Datelike, NaiveDateTime, Timelike};

use super::dates::Day;
use super::store::{CalendarEvent, ReminderKind};
use crate::i18n::{self, ClockFormat, Language, key};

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
    time_of_day(at.hour(), at.minute(), None)
}

/// A time of day in the UI language and the chosen 24h/12h format.
/// Japanese and Korean put 午前/오전・午後/오후 before the hour;
/// English puts AM/PM after it. Midnight is 午前12時 / 오전 12시 /
/// 12 AM, noon 午後12時 / 오후 12시 / 12 PM.
pub fn time_of_day(hour: u32, minute: u32, second: Option<u32>) -> String {
    time_of_day_in(i18n::language(), i18n::clock_format(), hour, minute, second)
}

pub fn time_of_day_in(
    language: Language,
    format: ClockFormat,
    hour: u32,
    minute: u32,
    second: Option<u32>,
) -> String {
    let sec = second.map(|s| format!(":{s:02}")).unwrap_or_default();
    match format {
        ClockFormat::H24 => format!("{hour:02}:{minute:02}{sec}"),
        ClockFormat::H12 => {
            let h12 = match hour % 12 {
                0 => 12,
                h => h,
            };
            match language {
                Language::Ja => {
                    let ampm = if hour < 12 { "午前" } else { "午後" };
                    format!("{ampm}{h12}:{minute:02}{sec}")
                }
                Language::Ko => {
                    let ampm = if hour < 12 { "오전" } else { "오후" };
                    format!("{ampm} {h12}:{minute:02}{sec}")
                }
                Language::En => {
                    let ampm = if hour < 12 { "AM" } else { "PM" };
                    format!("{h12}:{minute:02}{sec} {ampm}")
                }
            }
        }
    }
}

/// The closed island's date: `12/22 火` in Japanese and Korean,
/// `Tue Dec 22` in English. No parentheses around the weekday.
pub fn pill_date(day: Day) -> String {
    pill_date_in(i18n::language(), day)
}

pub fn pill_date_in(language: Language, day: Day) -> String {
    let wd = match language {
        Language::Ja => WEEKDAYS_JA[usize::from(day.weekday() % 7)],
        Language::En => WEEKDAYS_EN[usize::from(day.weekday() % 7)],
        Language::Ko => WEEKDAYS_KO[usize::from(day.weekday() % 7)],
    };
    match language {
        Language::Ja | Language::Ko => format!("{:02}/{:02} {wd}", day.month, day.day),
        Language::En => format!(
            "{wd} {} {}",
            MONTHS_SHORT_EN[usize::from(day.month.saturating_sub(1)) % 12],
            day.day
        ),
    }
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

#[cfg(test)]
mod clock_format_tests {
    use super::*;

    #[test]
    fn midnight_and_noon_in_12h() {
        // 2026-12-22 is a Tuesday.
        assert_eq!(time_of_day_in(Language::Ja, ClockFormat::H12, 0, 28, None), "午前12:28");
        assert_eq!(time_of_day_in(Language::Ja, ClockFormat::H12, 12, 28, None), "午後12:28");
        assert_eq!(time_of_day_in(Language::Ko, ClockFormat::H12, 0, 28, None), "오전 12:28");
        assert_eq!(time_of_day_in(Language::Ko, ClockFormat::H12, 12, 28, None), "오후 12:28");
        assert_eq!(time_of_day_in(Language::En, ClockFormat::H12, 0, 28, None), "12:28 AM");
        assert_eq!(time_of_day_in(Language::En, ClockFormat::H12, 12, 28, None), "12:28 PM");
        assert_eq!(time_of_day_in(Language::En, ClockFormat::H12, 13, 5, Some(9)), "1:05:09 PM");
    }

    #[test]
    fn h24_keeps_zero_padded_hour() {
        assert_eq!(time_of_day_in(Language::Ja, ClockFormat::H24, 0, 28, None), "00:28");
        assert_eq!(time_of_day_in(Language::Ko, ClockFormat::H24, 23, 5, Some(9)), "23:05:09");
    }

    #[test]
    fn pill_date_has_no_parentheses() {
        let day = Day { year: 2026, month: 12, day: 22 };
        assert_eq!(pill_date_in(Language::Ja, day), "12/22 火");
        assert_eq!(pill_date_in(Language::Ko, day), "12/22 화");
        assert_eq!(pill_date_in(Language::En, day), "Tue Dec 22");
    }

    #[test]
    fn language_defaults() {
        assert_eq!(ClockFormat::default_for(Language::Ja), ClockFormat::H24);
        assert_eq!(ClockFormat::default_for(Language::Ko), ClockFormat::H12);
        assert_eq!(ClockFormat::default_for(Language::En), ClockFormat::H12);
    }
}
