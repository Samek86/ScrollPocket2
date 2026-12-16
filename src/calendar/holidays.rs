//!
//! Holiday calendars from the Cabinet Office (Japan) and Nager.Date
//! (Korea and the United States). Each country's list is kept in its own
//! `CalendarHolidayCache*.yaml` file and read by the month view.

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU8, Ordering};

use chrono::{Datelike, Local, NaiveDate, NaiveDateTime};
use serde::Deserialize;

use super::dates::Day;
use super::store::{
    CalendarHoliday, HOLIDAY_FILE_NAME, HOLIDAY_FILE_NAME_KR, HOLIDAY_FILE_NAME_US, HolidayCache,
};
use crate::config::CalendarCfg;
use crate::events::{AppEvent, EventSender};
use crate::{log, net};

pub const OFFICIAL_PAGE: &str = "https://www8.cao.go.jp/chosei/shukujitsu/gaiyou.html";
pub const NAGER_SOURCE: &str = "https://date.nager.at/";
const NAGER_API: &str = "https://date.nager.at/api/v3/PublicHolidays";
const FALLBACK_CSV: [&str; 2] = [
    "https://www8.cao.go.jp/chosei/shukujitsu/syukujitsu.csv",
    "https://www8.cao.go.jp/chosei/shukujitsu/shukujitsu.csv",
];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u8)]
pub enum HolidayCountry {
    Japan = 0,
    Korea = 1,
    Usa = 2,
}

impl HolidayCountry {
    pub const ALL: [HolidayCountry; 3] = [HolidayCountry::Japan, HolidayCountry::Korea, HolidayCountry::Usa];

    pub const fn bit(self) -> u8 {
        1 << self as u8
    }

    pub const fn file_name(self) -> &'static str {
        match self {
            HolidayCountry::Japan => HOLIDAY_FILE_NAME,
            HolidayCountry::Korea => HOLIDAY_FILE_NAME_KR,
            HolidayCountry::Usa => HOLIDAY_FILE_NAME_US,
        }
    }

    pub fn cache_path(self) -> PathBuf {
        crate::config::data_dir().join("Config").join(self.file_name())
    }

    fn thread_name(self) -> &'static str {
        match self {
            HolidayCountry::Japan => "holidays-jp",
            HolidayCountry::Korea => "holidays-kr",
            HolidayCountry::Usa => "holidays-us",
        }
    }

    fn nager_code(self) -> Option<&'static str> {
        match self {
            HolidayCountry::Japan => None,
            HolidayCountry::Korea => Some("KR"),
            HolidayCountry::Usa => Some("US"),
        }
    }
}

/// Which countries' holidays are shown.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct HolidayCountries(u8);

impl HolidayCountries {
    pub const NONE: HolidayCountries = HolidayCountries(0);
    pub const DEFAULT: HolidayCountries = HolidayCountries(HolidayCountry::Japan.bit());
    const ALL_BITS: u8 =
        HolidayCountry::Japan.bit() | HolidayCountry::Korea.bit() | HolidayCountry::Usa.bit();

    pub const fn from_bits(bits: u8) -> HolidayCountries {
        HolidayCountries(bits & Self::ALL_BITS)
    }

    pub const fn bits(self) -> u8 {
        self.0
    }

    pub const fn contains(self, country: HolidayCountry) -> bool {
        self.0 & country.bit() != 0
    }

    pub const fn any(self) -> bool {
        self.0 != 0
    }

    pub const fn newly_enabled(self, new: HolidayCountries) -> HolidayCountries {
        HolidayCountries(!self.0 & new.0)
    }

    pub fn from_config(cfg: &CalendarCfg) -> HolidayCountries {
        let mut bits = 0;
        for (on, country) in [
            (cfg.holidays_japan, HolidayCountry::Japan),
            (cfg.holidays_korea, HolidayCountry::Korea),
            (cfg.holidays_usa, HolidayCountry::Usa),
        ] {
            if on {
                bits |= country.bit();
            }
        }
        HolidayCountries(bits)
    }
}

impl Default for HolidayCountries {
    fn default() -> Self {
        Self::DEFAULT
    }
}

/// The three caches the month view reads. The Japanese file keeps its first
/// generation name; the other two sit beside it.
#[derive(Clone, Debug)]
pub struct HolidaySet {
    caches: [HolidayCache; 3],
}

impl Default for HolidaySet {
    fn default() -> Self {
        Self { caches: std::array::from_fn(|_| HolidayCache::default()) }
    }
}

impl HolidaySet {
    pub fn load() -> HolidaySet {
        HolidaySet {
            caches: HolidayCountry::ALL.map(|country| HolidayCache::load_from(country.cache_path())),
        }
    }

    pub fn cache(&self, country: HolidayCountry) -> &HolidayCache {
        &self.caches[country as usize]
    }

    pub(crate) fn cache_mut(&mut self, country: HolidayCountry) -> &mut HolidayCache {
        &mut self.caches[country as usize]
    }

    /// Holidays of the enabled countries, in country order.
    pub fn holidays_on(&self, day: Day, enabled: HolidayCountries) -> Vec<&CalendarHoliday> {
        let mut found = Vec::new();
        for country in HolidayCountry::ALL {
            if enabled.contains(country) {
                found.extend(self.cache(country).holidays_on(day));
            }
        }
        found
    }

    pub fn names_on(&self, day: Day, enabled: HolidayCountries) -> Vec<&str> {
        self.holidays_on(day, enabled).into_iter().map(|holiday| holiday.name.as_str()).collect()
    }
}

static ENABLED: AtomicU8 = AtomicU8::new(HolidayCountries::DEFAULT.bits());
static RUNNING: [AtomicBool; 3] = [
    AtomicBool::new(false),
    AtomicBool::new(false),
    AtomicBool::new(false),
];

/// Per country: the last refresh was answered by a proxy sign-in page
/// instead of the holiday source. The cached list stays in use and the
/// calendar tab shows the same sign-in banner as weather and trains.
static AUTH: [AtomicBool; 3] = [
    AtomicBool::new(false),
    AtomicBool::new(false),
    AtomicBool::new(false),
];

/// The first enabled country whose refresh needs sign-in, if any.
pub fn auth_country() -> Option<HolidayCountry> {
    let enabled = enabled();
    HolidayCountry::ALL
        .into_iter()
        .find(|country| enabled.contains(*country) && AUTH[*country as usize].load(Ordering::Relaxed))
}

/// Refreshes the countries waiting on sign-in again (after the user has
/// had a chance to sign in from the banner).
pub fn retry_auth(tx: &EventSender) {
    let enabled = enabled();
    for country in HolidayCountry::ALL {
        if enabled.contains(country) && AUTH[country as usize].load(Ordering::Relaxed) {
            start_country(country, tx);
        }
    }
}

/// The page to open so the proxy lets the next refresh through: the
/// holiday source itself, as with weather and trains.
pub fn auth_url(country: HolidayCountry) -> &'static str {
    match country {
        HolidayCountry::Japan => OFFICIAL_PAGE,
        HolidayCountry::Korea | HolidayCountry::Usa => NAGER_SOURCE,
    }
}

/// Why a refresh did not replace the cache.
#[derive(Debug)]
enum UpdateError {
    /// A proxy sign-in page answered instead of the source.
    Auth,
    Failed(String),
}

impl From<net::FetchError> for UpdateError {
    fn from(e: net::FetchError) -> Self {
        match e {
            net::FetchError::Auth { .. } => UpdateError::Auth,
            net::FetchError::Offline => UpdateError::Failed("offline".into()),
            net::FetchError::Http(status) => UpdateError::Failed(format!("HTTP {status}")),
        }
    }
}

pub fn enabled() -> HolidayCountries {
    HolidayCountries::from_bits(ENABLED.load(Ordering::Relaxed))
}

fn set_enabled(countries: HolidayCountries) -> HolidayCountries {
    HolidayCountries::from_bits(ENABLED.swap(countries.bits(), Ordering::Relaxed))
}

/// At launch every enabled country is refreshed, however new its cache is.
pub fn should_update(enabled: bool, running: bool) -> bool {
    enabled && !running
}

/// Sets the countries to show and starts their first refresh.
pub fn start_at_launch(cfg: &CalendarCfg, tx: &EventSender) {
    let countries = HolidayCountries::from_config(cfg);
    set_enabled(countries);
    for country in HolidayCountry::ALL {
        if should_update(countries.contains(country), RUNNING[country as usize].load(Ordering::Relaxed)) {
            start_country(country, tx);
        }
    }
}

/// Applies the settings' countries and refreshes the ones just switched on.
/// Returns whether the set changed, so the caller can redraw.
pub fn apply_config(cfg: &CalendarCfg, tx: &EventSender) -> bool {
    let new = HolidayCountries::from_config(cfg);
    let old = set_enabled(new);
    if old == new {
        return false;
    }
    let start = old.newly_enabled(new);
    for country in HolidayCountry::ALL {
        if start.contains(country) {
            start_country(country, tx);
        }
    }
    true
}

fn start_country(country: HolidayCountry, tx: &EventSender) {
    let slot = country as usize;
    if !should_update(true, RUNNING[slot].load(Ordering::Relaxed))
        || RUNNING[slot].swap(true, Ordering::SeqCst)
    {
        return;
    }
    let tx = tx.clone();
    net::spawn(country.thread_name(), move || {
        match update_country(country, Local::now().naive_local()) {
            Ok(()) => AUTH[slot].store(false, Ordering::Relaxed),
            Err(UpdateError::Auth) => {
                AUTH[slot].store(true, Ordering::Relaxed);
                log::debug(&format!("{} holiday update needs sign-in; keeping the cache", country.thread_name()));
            }
            Err(UpdateError::Failed(e)) => {
                log::debug(&format!("{} holiday update failed: {e}", country.thread_name()));
            }
        }
        RUNNING[slot].store(false, Ordering::SeqCst);
        tx.send(AppEvent::HolidaysUpdated);
    });
}

fn update_country(country: HolidayCountry, now: NaiveDateTime) -> Result<(), UpdateError> {
    let net = net::Net::new().map_err(|e| UpdateError::Failed(e.to_string()))?;
    let mut cache = HolidayCache::load_from(country.cache_path());
    let (holidays, source) = match country {
        HolidayCountry::Japan => {
            let (url, bytes) = download(&net)?;
            (parse_csv(&decode_csv(&bytes)), url)
        }
        HolidayCountry::Korea | HolidayCountry::Usa => download_nager(&net, country, now)?,
    };
    if holidays.is_empty() {
        // Not the answer the source gives; the cache stays as it was.
        return Err(UpdateError::Failed(format!("no holidays in the {} answer", country.thread_name())));
    }
    cache.replace(holidays, &source, now);
    cache.save().map_err(|e| UpdateError::Failed(e.to_string()))
}

/// The Cabinet Office host; a CSV link anywhere else is not followed, so
/// a sign-in page (or any other page) cannot send the download elsewhere.
const CAO_HOST: &str = "cao.go.jp";

fn download(net: &net::Net) -> Result<(String, Vec<u8>), UpdateError> {
    // The same sign-in detection as weather and trains: status, the host
    // the request ended on, and markers only the real page carries.
    let page = net.fetch(
        OFFICIAL_PAGE,
        CAO_HOST,
        net::Expect::Html(&["国民の祝日", "syukujitsu", "shukujitsu"]),
    );
    match page {
        Ok(answer) => {
            if let Some(url) = csv_link(&answer.body).filter(|url| host_is(url, CAO_HOST)) {
                match net.fetch_bytes(&url, CAO_HOST) {
                    Ok(csv) => return Ok((url, csv)),
                    Err(e @ net::FetchError::Auth { .. }) => return Err(e.into()),
                    Err(_) => {}
                }
            }
        }
        Err(e @ net::FetchError::Auth { .. }) => return Err(e.into()),
        Err(_) => {}
    }
    for url in FALLBACK_CSV {
        match net.fetch_bytes(url, CAO_HOST) {
            Ok(csv) => return Ok((url.to_string(), csv)),
            Err(e @ net::FetchError::Auth { .. }) => return Err(e.into()),
            Err(_) => {}
        }
    }
    Err(UpdateError::Failed("the Cabinet Office CSV could not be downloaded".into()))
}

/// Whether `url`'s host is `expected` or one of its subdomains.
fn host_is(url: &str, expected: &str) -> bool {
    let Some(rest) = url.split("://").nth(1) else {
        return false;
    };
    let host = rest.split(['/', '?', '#', ':']).next().unwrap_or_default();
    let host = host.rsplit('@').next().unwrap_or_default().trim_end_matches('.').to_ascii_lowercase();
    host == expected || host.strip_suffix(expected).is_some_and(|rest| rest.ends_with('.'))
}

/// This year and next, so December can already show next year's days.
fn download_nager(
    net: &net::Net,
    country: HolidayCountry,
    now: NaiveDateTime,
) -> Result<(Vec<CalendarHoliday>, String), UpdateError> {
    let code = country
        .nager_code()
        .ok_or_else(|| UpdateError::Failed("not a Nager.Date country".into()))?;
    let mut found: BTreeMap<Day, String> = BTreeMap::new();
    for year in [now.year(), now.year() + 1] {
        let url = format!("{NAGER_API}/{year}/{code}");
        let answer = net.fetch(&url, "date.nager.at", net::Expect::Json)?;
        let text = answer.body.trim_start_matches('\u{feff}');
        for holiday in parse_nager_json(text).map_err(UpdateError::Failed)? {
            found.insert(holiday.date, holiday.name);
        }
    }
    Ok((
        found.into_iter().map(|(day, name)| CalendarHoliday::new(day, name)).collect(),
        NAGER_SOURCE.to_string(),
    ))
}

#[derive(Debug, Deserialize)]
struct NagerHoliday {
    date: String,
    #[serde(rename = "localName")]
    local_name: Option<String>,
    name: Option<String>,
    global: Option<bool>,
    types: Option<Vec<String>>,
}

/// The public, nationwide days: `global` is true and `types` has "Public".
/// `localName` wins, with `name` as the fallback.
pub fn parse_nager_json(text: &str) -> Result<Vec<CalendarHoliday>, String> {
    let rows: Vec<NagerHoliday> = serde_json::from_str(text).map_err(|e| e.to_string())?;
    Ok(rows
        .into_iter()
        .filter(|row| row.global == Some(true))
        .filter(|row| {
            row.types
                .as_ref()
                .is_some_and(|types| types.iter().any(|kind| kind == "Public"))
        })
        .filter_map(|row| {
            let day = parse_day(row.date.trim())?;
            let local = row.local_name.as_deref().map(str::trim).unwrap_or("");
            let english = row.name.as_deref().map(str::trim).unwrap_or("");
            let name = if local.is_empty() { english } else { local };
            (!name.is_empty()).then(|| CalendarHoliday::new(day, name.to_string()))
        })
        .collect())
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
    fn launch_refreshes_every_enabled_country_unless_it_is_already_running() {
        assert!(should_update(true, false));
        assert!(!should_update(false, false));
        assert!(!should_update(true, true));
    }

    #[test]
    fn country_cache_files_are_separate_and_japan_keeps_its_name() {
        assert_eq!(HolidayCountry::Japan.file_name(), "CalendarHolidayCache.yaml");
        assert_eq!(HolidayCountry::Korea.file_name(), "CalendarHolidayCacheKR.yaml");
        assert_eq!(HolidayCountry::Usa.file_name(), "CalendarHolidayCacheUS.yaml");
    }

    #[test]
    fn nager_json_keeps_only_public_nationwide_days_and_prefers_local_names() {
        let json = r#"[
            {"date":"2026-01-01","localName":"신정","name":"New Year's Day","global":true,"types":["Public"]},
            {"date":"2026-03-01","localName":"삼일절","name":"Independence Movement Day","global":false,"types":["Public"]},
            {"date":"2026-07-17","localName":"","name":"Constitution Day","global":true,"types":["Public"]},
            {"date":"2026-12-25","localName":"성탄절","name":"Christmas Day","global":true,"types":["Bank"]},
            {"date":"2027-01-01","localName":"신정","name":"New Year's Day","global":true,"types":["Public","Bank"]}
        ]"#;
        let holidays = parse_nager_json(json).unwrap();
        assert_eq!(holidays.len(), 3);
        assert_eq!(holidays[0].date, Day { year: 2026, month: 1, day: 1 });
        assert_eq!(holidays[0].name, "신정");
        assert_eq!(holidays[1].name, "Constitution Day");
        assert_eq!(holidays[2].date, Day { year: 2027, month: 1, day: 1 });
        assert!(parse_nager_json("<html>sign in</html>").is_err());
    }

    #[test]
    fn disabled_countries_are_left_out_of_the_month_view() {
        let day = Day { year: 2026, month: 1, day: 1 };
        let at = NaiveDate::from_ymd_opt(2026, 1, 1).unwrap().and_hms_opt(0, 0, 0).unwrap();
        let mut set = HolidaySet::default();
        for (country, name) in [
            (HolidayCountry::Japan, "元日"),
            (HolidayCountry::Korea, "신정"),
            (HolidayCountry::Usa, "New Year's Day"),
        ] {
            set.cache_mut(country).replace(
                vec![CalendarHoliday::new(day, name.into())],
                "test",
                at,
            );
        }
        let all = HolidayCountries::from_config(&CalendarCfg {
            holidays_japan: true,
            holidays_korea: true,
            holidays_usa: true,
            ..CalendarCfg::default()
        });
        assert_eq!(set.names_on(day, all), ["元日", "신정", "New Year's Day"]);

        let korea_only = HolidayCountries::from_config(&CalendarCfg {
            holidays_japan: false,
            holidays_korea: true,
            holidays_usa: false,
            ..CalendarCfg::default()
        });
        assert_eq!(set.names_on(day, korea_only), ["신정"]);
        assert!(set.names_on(day, HolidayCountries::NONE).is_empty());
    }

    #[test]
    fn only_newly_enabled_countries_start_on_a_config_change() {
        let old = HolidayCountries::DEFAULT;
        let new = HolidayCountries::from_config(&CalendarCfg {
            holidays_japan: true,
            holidays_korea: true,
            holidays_usa: false,
            ..CalendarCfg::default()
        });
        let start = old.newly_enabled(new);
        assert!(!start.contains(HolidayCountry::Japan));
        assert!(start.contains(HolidayCountry::Korea));
        assert!(!start.contains(HolidayCountry::Usa));
        assert_eq!(old.newly_enabled(old), HolidayCountries::NONE);
    }

    #[test]
    fn a_csv_link_off_the_cabinet_office_host_is_not_followed() {
        assert!(host_is("https://www8.cao.go.jp/chosei/shukujitsu/syukujitsu.csv", CAO_HOST));
        assert!(host_is("https://cao.go.jp/a.csv", CAO_HOST));
        assert!(!host_is("https://cao.go.jp.evil.example/a.csv", CAO_HOST));
        assert!(!host_is("https://evil.example/a.csv", CAO_HOST));
        assert!(!host_is("https://www8.cao.go.jp@evil.example/a.csv", CAO_HOST));
        assert!(!host_is("/chosei/shukujitsu/syukujitsu.csv", CAO_HOST));
    }

    #[test]
    fn a_proxy_sign_in_answer_is_told_from_an_ordinary_failure() {
        assert!(matches!(
            UpdateError::from(net::FetchError::Auth { url: "https://tenant.goskope.com/".into() }),
            UpdateError::Auth
        ));
        assert!(matches!(UpdateError::from(net::FetchError::Http(500)), UpdateError::Failed(_)));
        assert!(matches!(UpdateError::from(net::FetchError::Offline), UpdateError::Failed(_)));
        assert_eq!(auth_url(HolidayCountry::Japan), OFFICIAL_PAGE);
        assert_eq!(auth_url(HolidayCountry::Korea), NAGER_SOURCE);
    }
}