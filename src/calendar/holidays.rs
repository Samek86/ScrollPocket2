//! Japanese holidays from the Cabinet Office's CSV, as the first
//! generation fetched them. The list is kept in `CalendarHolidayCache.yaml`
//! and read by the month view.

use std::collections::BTreeMap;
use std::sync::atomic::{AtomicBool, Ordering};

use chrono::{Datelike, Local, NaiveDate, NaiveDateTime};

use super::dates::Day;
use super::store::{CalendarHoliday, HolidayCache};
use crate::events::{AppEvent, EventSender};
use crate::{log, net};

pub const OFFICIAL_PAGE: &str = "https://www8.cao.go.jp/chosei/shukujitsu/gaiyou.html";
const FALLBACK_CSV: [&str; 2] = [
    "https://www8.cao.go.jp/chosei/shukujitsu/syukujitsu.csv",
    "https://www8.cao.go.jp/chosei/shukujitsu/shukujitsu.csv",
];

static RUNNING: AtomicBool = AtomicBool::new(false);

/// Empty caches are fetched at once; a full one is refreshed in January,
/// once a year, like the first generation.
pub fn should_update(cache: &HolidayCache, now: NaiveDateTime) -> bool {
    if RUNNING.load(Ordering::Relaxed) {
        return false;
    }
    cache.all().is_empty()
        || (now.month() == 1 && cache.last_successful_year() != Some(now.year()))
}

pub fn start_if_due(cache: &HolidayCache, tx: &EventSender) {
    if !should_update(cache, Local::now().naive_local()) {
        return;
    }
    if RUNNING.swap(true, Ordering::SeqCst) {
        return;
    }
    let tx = tx.clone();
    net::spawn("holidays", move || {
        if let Err(e) = update() {
            log::debug(&format!("holiday update failed: {e}"));
        }
        RUNNING.store(false, Ordering::SeqCst);
        tx.send(AppEvent::HolidaysUpdated);
    });
}

fn update() -> Result<(), String> {
    let net = net::Net::new().map_err(|e| e.to_string())?;
    let (url, bytes) = download(&net)?;
    let holidays = parse_csv(&decode_csv(&bytes));
    if holidays.is_empty() {
        return Err("no holidays in the Cabinet Office CSV".into());
    }
    let mut cache = HolidayCache::load();
    cache.replace(holidays, &url, Local::now().naive_local());
    cache.save().map_err(|e| e.to_string())
}

fn download(net: &net::Net) -> Result<(String, Vec<u8>), String> {
    if let Some(bytes) = net.bytes(OFFICIAL_PAGE).map_err(|e| e.to_string())? {
        let html = decode_csv(&bytes);
        if let Some(url) = csv_link(&html) {
            if let Some(csv) = net.bytes(&url).map_err(|e| e.to_string())? {
                return Ok((url, csv));
            }
        }
    }
    for url in FALLBACK_CSV {
        if let Some(csv) = net.bytes(url).map_err(|e| e.to_string())? {
            return Ok((url.to_string(), csv));
        }
    }
    Err("the Cabinet Office CSV could not be downloaded".into())
}

/// The first `href` that points at a CSV, made absolute.
pub fn csv_link(html: &str) -> Option<String> {
    let lower = html.to_ascii_lowercase();
    let mut from = 0;
    while let Some(found) = lower[from..].find("href") {
        let at = from + found + 4;
        let rest = &html[at..];
        let rest = rest.trim_start();
        let Some(rest) = rest.strip_prefix('=') else {
            from = at;
            continue;
        };
        let rest = rest.trim_start();
        let Some(quote) = rest.chars().next().filter(|c| *c == '"' || *c == '\'') else {
            from = at;
            continue;
        };
        let value = &rest[1..];
        let Some(end) = value.find(quote) else {
            return None;
        };
        let href = crate::html::decode_entities(&value[..end]);
        if href.to_ascii_lowercase().contains(".csv") {
            return Some(absolute(&href));
        }
        from = at + end + 2;
    }
    None
}

fn absolute(href: &str) -> String {
    if href.starts_with("http://") || href.starts_with("https://") {
        return href.to_string();
    }
    if let Some(rest) = href.strip_prefix("//") {
        return format!("https:{rest}");
    }
    if href.starts_with('/') {
        return format!("https://www8.cao.go.jp{href}");
    }
    format!("https://www8.cao.go.jp/chosei/shukujitsu/{href}")
}

/// UTF-8 (with or without BOM), otherwise the Shift-JIS the file used for
/// years.
pub fn decode_csv(bytes: &[u8]) -> String {
    let bytes = bytes.strip_prefix(&[0xEF, 0xBB, 0xBF]).unwrap_or(bytes);
    if let Ok(text) = std::str::from_utf8(bytes) {
        return text.to_string();
    }
    decode_shift_jis(bytes)
}

#[cfg(windows)]
fn decode_shift_jis(bytes: &[u8]) -> String {
    use windows::Win32::Globalization::MultiByteToWideChar;
    const SHIFT_JIS: u32 = 932;
    unsafe {
        let len = MultiByteToWideChar(SHIFT_JIS, Default::default(), bytes, None);
        if len <= 0 {
            return String::new();
        }
        let mut wide = vec![0u16; len as usize];
        let written = MultiByteToWideChar(SHIFT_JIS, Default::default(), bytes, Some(&mut wide));
        String::from_utf16_lossy(&wide[..written.max(0) as usize])
    }
}

#[cfg(not(windows))]
fn decode_shift_jis(bytes: &[u8]) -> String {
    String::from_utf8_lossy(bytes).into_owned()
}

/// `date,name` lines, quoted fields allowed, later lines winning a date.
pub fn parse_csv(text: &str) -> Vec<CalendarHoliday> {
    let mut found: BTreeMap<Day, String> = BTreeMap::new();
    for line in text.replace("\r\n", "\n").replace('\r', "\n").lines() {
        let columns = csv_line(line);
        if columns.len() < 2 {
            continue;
        }
        let Some(day) = parse_day(columns[0].trim().trim_matches('"')) else {
            continue;
        };
        let name = columns[1].trim().trim_matches('"').trim();
        if !name.is_empty() {
            found.insert(day, name.to_string());
        }
    }
    found
        .into_iter()
        .map(|(day, name)| CalendarHoliday::new(day, name))
        .collect()
}

fn parse_day(text: &str) -> Option<Day> {
    for format in ["%Y/%m/%d", "%Y/%m/%d", "%Y-%m-%d"] {
        if let Ok(date) = NaiveDate::parse_from_str(text, format) {
            return Some(Day {
                year: date.year(),
                month: date.month() as u8,
                day: date.day() as u8,
            });
        }
    }
    None
}

fn csv_line(line: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut field = String::new();
    let mut quoted = false;
    let mut chars = line.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '"' if quoted && chars.peek() == Some(&'"') => {
                field.push('"');
                chars.next();
            }
            '"' => quoted = !quoted,
            ',' if !quoted => out.push(std::mem::take(&mut field)),
            _ => field.push(c),
        }
    }
    out.push(field);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn csv_reads_quoted_lines_dates_and_later_duplicates() {
        let text = "国民の祝日・休日月日,国民の祝日・休日名称\r\n\
                    \"2026/01/01\",\"元日\"\r\n\
                    2026-01-12,成人の日\r\n\
                    2026/01/01,元日（重複）\r\n\
                    not a date,無視\r\n";
        let holidays = parse_csv(text);
        assert_eq!(holidays.len(), 2);
        assert_eq!(holidays[0].date, Day { year: 2026, month: 1, day: 1 });
        assert_eq!(holidays[0].name, "元日（重複）");
        assert_eq!(holidays[1].name, "成人の日");
    }

    #[test]
    fn a_csv_link_is_found_and_made_absolute() {
        let html = r#"<a href="/chosei/shukujitsu/syukujitsu.csv">CSV</a>"#;
        assert_eq!(
            csv_link(html).as_deref(),
            Some("https://www8.cao.go.jp/chosei/shukujitsu/syukujitsu.csv")
        );
        assert_eq!(
            csv_link("<a href='https://example.test/a.csv?x=1'>x</a>").as_deref(),
            Some("https://example.test/a.csv?x=1")
        );
        assert!(csv_link("<a href='x.html'>none</a>").is_none());
    }

    #[test]
    fn empty_cache_or_a_new_january_asks_for_an_update() {
        let empty = HolidayCache::default();
        let at = |month| {
            NaiveDate::from_ymd_opt(2027, month, 2)
                .unwrap()
                .and_hms_opt(0, 0, 0)
                .unwrap()
        };
        assert!(should_update(&empty, at(5)));
        let mut full = HolidayCache::default();
        full.replace(
            vec![CalendarHoliday::new(
                Day {
                    year: 2026,
                    month: 1,
                    day: 1,
                },
                "元日".into(),
            )],
            "test",
            at(1),
        );
        assert!(!should_update(&full, at(5)));
        assert!(!should_update(&full, at(1)));
        assert!(should_update(&full, at(1).with_year(2028).unwrap()));
    }
}