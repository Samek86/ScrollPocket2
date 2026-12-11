//! Yahoo!天気: the public pinpoint page, read as HTML. No WebView, no
//! account. A saved place may be a town name, a pinpoint URL, or the
//! `pref/area/city` part of one; a town is looked up once in Yahoo's search.

use super::{DAYS, HOURS, Report, Sky, key};
use crate::calendar::dates::Day;
use crate::config::WeatherSource;
use crate::html;
use crate::net::url_encode;

pub struct Candidate {
    pub name: &'static str,
    pub url: &'static str,
}

/// The first generation's pinpoint places. Other names go through search.
pub const CANDIDATES: &[Candidate] = &[
    Candidate { name: "札幌市中央区", url: "https://weather.yahoo.co.jp/weather/jp/1b/1400/1101.html" },
    Candidate { name: "仙台市青葉区", url: "https://weather.yahoo.co.jp/weather/jp/4/3410/4101.html" },
    Candidate { name: "千代田区", url: "https://weather.yahoo.co.jp/weather/jp/13/4410/13101.html" },
    Candidate { name: "名古屋市中区", url: "https://weather.yahoo.co.jp/weather/jp/23/5110/23106.html" },
    Candidate { name: "京都市中京区", url: "https://weather.yahoo.co.jp/weather/jp/26/6110/26104.html" },
    Candidate { name: "大津市", url: "https://weather.yahoo.co.jp/weather/jp/25/6010/25201.html" },
    Candidate { name: "大阪市北区", url: "https://weather.yahoo.co.jp/weather/jp/27/6200/27127.html" },
    Candidate { name: "広島市中区", url: "https://weather.yahoo.co.jp/weather/jp/34/6710/34101.html" },
    Candidate { name: "福岡市中央区", url: "https://weather.yahoo.co.jp/weather/jp/40/8210/40133.html" },
    Candidate { name: "那覇市", url: "https://weather.yahoo.co.jp/weather/jp/47/9110/47201.html" },
];

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Target {
    Url(String),
    Search(String),
}

/// `/weather/jp/13/4410/13101.html` (the old spelling without `jp` is fine).
pub fn normalize_url(value: &str) -> Option<String> {
    let value = value.trim();
    let path = if let Some(i) = value.find("weather.yahoo.co.jp") {
        &value[i + "weather.yahoo.co.jp".len()..]
    } else if value.starts_with('/') {
        value
    } else {
        return None;
    };
    let path = path.split(['?', '#']).next()?;
    let path = path.strip_prefix("/weather/")?;
    let path = path.strip_prefix("jp/").unwrap_or(path);
    let mut parts = path.split('/');
    let (pref, area, city) = (parts.next()?, parts.next()?, parts.next()?);
    if parts.next().is_some() || pref.is_empty() || !pref.chars().all(|c| c.is_ascii_alphanumeric()) {
        return None;
    }
    let city = city.strip_suffix(".html")?;
    if !area.chars().all(|c| c.is_ascii_digit()) || city.is_empty() || !city.chars().all(|c| c.is_ascii_digit()) {
        return None;
    }
    Some(format!("https://weather.yahoo.co.jp/weather/jp/{pref}/{area}/{city}.html"))
}

/// The saved place as a URL, or as a query for Yahoo's search.
pub fn target_for(place: &str) -> Target {
    let place = place.trim();
    if let Some(url) = normalize_url(place) {
        return Target::Url(url);
    }
    let bare = place.strip_suffix(".html").unwrap_or(place).trim_matches('/');
    let mut parts = bare.split('/');
    if let (Some(pref), Some(area), Some(city), None) = (parts.next(), parts.next(), parts.next(), parts.next()) {
        let url = format!("https://weather.yahoo.co.jp/weather/jp/{pref}/{area}/{city}.html");
        if let Some(url) = normalize_url(&url) {
            return Target::Url(url);
        }
    }
    if let Some(c) = CANDIDATES.iter().find(|c| c.name == place) {
        return Target::Url(c.url.to_string());
    }
    Target::Search(place.to_string())
}

pub fn search_url(query: &str) -> String {
    format!("https://weather.yahoo.co.jp/weather/search/?p={}", url_encode(query))
}

/// The first pinpoint link on a search result page.
pub fn parse_search_result(html_text: &str) -> Option<String> {
    let mut rest = html_text;
    while let Some(i) = rest.find("href=") {
        let after = &rest[i + 5..];
        let quote = after.chars().next()?;
        if quote != '"' && quote != '\'' {
            rest = after;
            continue;
        }
        let value = &after[1..];
        let end = value.find(quote)?;
        let href = html::decode_entities(&value[..end]);
        if let Some(url) = normalize_url(&href) {
            return Some(url);
        }
        rest = &value[end..];
    }
    None
}

fn first_number(text: &str) -> Option<f32> {
    let mut start = None;
    let mut seen_dot = false;
    for (i, c) in text.char_indices() {
        if c == '-' && start.is_none() {
            start = Some(i);
        } else if c.is_ascii_digit() {
            if start.is_none() {
                start = Some(i);
            }
        } else if c == '.' && start.is_some() && !seen_dot {
            seen_dot = true;
        } else if let Some(s) = start {
            return text[s..i].parse().ok();
        }
    }
    start.and_then(|s| text[s..].parse().ok())
}

fn numbers(text: &str) -> Vec<f32> {
    let mut out = Vec::new();
    let mut start = None;
    let mut seen_dot = false;
    for (i, c) in text.char_indices() {
        if c == '-' && start.is_none() {
            start = Some(i);
        } else if c.is_ascii_digit() {
            if start.is_none() {
                start = Some(i);
            }
        } else if c == '.' && start.is_some() && !seen_dot {
            seen_dot = true;
        } else if let Some(s) = start.take() {
            if let Ok(n) = text[s..i].parse() {
                out.push(n);
            }
            seen_dot = false;
        }
    }
    if let Some(s) = start
        && let Ok(n) = text[s..].parse()
    {
        out.push(n);
    }
    out
}

fn resolve_date(month: u8, day: u8, today: Day) -> Option<Day> {
    if !(1..=12).contains(&month) || !(1..=31).contains(&day) {
        return None;
    }
    let mut date = Day { year: today.year, month, day };
    if date.number() < today.number() - 14 {
        date.year += 1;
    }
    Some(date)
}

fn month_day(text: &str) -> Option<(u8, u8)> {
    let month_at = text.find('月')?;
    let before = &text[..month_at];
    let start = before
        .char_indices()
        .rev()
        .find(|(_, c)| !c.is_ascii_digit())
        .map_or(0, |(i, c)| i + c.len_utf8());
    let month = before[start..].parse().ok()?;
    let after = &text[month_at + '月'.len_utf8()..];
    let day_end = after.find('日')?;
    let day = after[..day_end].trim().parse().ok()?;
    Some((month, day))
}

fn day_only(text: &str, today: Day) -> Option<Day> {
    let day = numbers(text).first().copied()? as u8;
    if !(1..=31).contains(&day) {
        return None;
    }
    let mut month = today.month;
    let mut year = today.year;
    if day < today.day.saturating_sub(14) {
        if month == 12 {
            month = 1;
            year += 1;
        } else {
            month += 1;
        }
    }
    Some(Day { year, month, day })
}

/// Yahoo's words and icon codes, as the sky picture and an i18n key.
pub fn describe_text(text: &str) -> (Sky, &'static str) {
    if text.contains('雷') {
        return (Sky::Storm, key::WEATHER_THUNDERSTORM);
    }
    if text.contains('雪') || text.contains("吹雪") {
        return (Sky::Snow, key::WEATHER_SNOW);
    }
    if text.contains('霧') && !text.contains('雨') {
        return (Sky::Fog, key::WEATHER_FOG);
    }
    if text.contains('雨') {
        return (Sky::Rain, key::WEATHER_RAIN);
    }
    if text.contains('曇') && text.contains('晴') {
        return (Sky::Partly, key::WEATHER_PARTLY_CLOUDY);
    }
    if text.contains('曇') {
        return (Sky::Cloudy, key::WEATHER_CLOUDY);
    }
    if text.contains('晴') {
        return (Sky::Clear, key::WEATHER_MOSTLY_CLEAR);
    }
    (Sky::Cloudy, key::WEATHER_CLOUDY)
}

fn card(html_text: &str, class: &str, fallback: Day) -> Option<super::DayAhead> {
    let card = html::element(html_text, "div", "class", class)?;
    let day = html::element(card, "div", "class", "title")
        .and_then(|t| month_day(&html::text(t)))
        .and_then(|(m, d)| resolve_date(m, d, fallback))
        .unwrap_or(fallback);
    let sky_text = html::element(card, "p", "class", "telop").map(html::text).unwrap_or_default();
    let high = html::element(card, "p", "class", "high").and_then(|t| first_number(&html::text(t)))?;
    let low = html::element(card, "p", "class", "low").and_then(|t| first_number(&html::text(t)))?;
    let rain = html::element(card, "p", "class", "precip")
        .and_then(|t| first_number(&html::text(t)))
        .map(|n| n.clamp(0.0, 100.0) as u8);
    Some(super::DayAhead { day, sky: describe_text(&sky_text).0, high, low, precipitation: rain })
}

struct HourMark {
    day: Day,
    hour: u8,
}

fn hourly_marks(time_cells: &[html::Cell], today: Day, tomorrow: Day) -> Vec<HourMark> {
    let mut marks = Vec::new();
    let mut next_day = today;
    for cell in time_cells {
        if cell.text.contains('明') {
            next_day = tomorrow;
            continue;
        }
        let Ok(hour) = cell.text.trim().parse::<u8>() else {
            continue;
        };
        if hour < 24 {
            marks.push(HourMark { day: next_day, hour });
        }
    }
    marks
}

fn cell_at(row: Option<&Vec<html::Cell>>, index: usize) -> Option<&html::Cell> {
    row.and_then(|r| r.get(index))
}

fn hourly(html_text: &str, today: Day, tomorrow: Day) -> (Vec<super::HourAhead>, String, String) {
    let Some(at) = html_text.find("pptWeather_hourList") else {
        return (Vec::new(), String::new(), String::new());
    };
    let Some(start) = html_text[..at].rfind("<table") else {
        return (Vec::new(), String::new(), String::new());
    };
    let Some(end) = html_text[at..].find("</table>") else {
        return (Vec::new(), String::new(), String::new());
    };
    let table = &html_text[start..at + end + "</table>".len()];
    let rows = html::rows(table);
    let Some(time_row) = rows.iter().find(|r| r.first().is_some_and(|c| c.text.contains("時刻"))) else {
        return (Vec::new(), String::new(), String::new());
    };
    let marks = hourly_marks(&time_row[1..], today, tomorrow);
    let row_starting = |label: &str| {
        rows.iter().find(|r| r.first().is_some_and(|c| c.text.starts_with(label)))
    };
    let weather = row_starting("天気");
    let temps = row_starting("気温");
    let rain = row_starting("降水");
    let wind = row_starting("風");
    let mut hours = Vec::new();
    let mut first_text = String::new();
    let mut first_img = String::new();
    for (i, mark) in marks.iter().enumerate() {
        let weather_cell = cell_at(weather, i + 1);
        let weather_text = weather_cell.map(|c| c.text.clone()).unwrap_or_default();
        if i == 0 {
            first_text = weather_text.clone();
            first_img = weather_cell.map(|c| c.img.clone()).unwrap_or_default();
        }
        let Some(temp) = cell_at(temps, i + 1).and_then(|c| first_number(&c.text)) else {
            continue;
        };
        hours.push(super::HourAhead {
            day: mark.day,
            hour: mark.hour,
            sky: describe_text(&weather_text).0,
            temp,
            precipitation: cell_at(rain, i + 1)
                .and_then(|c| first_number(&c.text))
                .map(|n| n.clamp(0.0, 100.0) as u8),
            wind: cell_at(wind, i + 1).and_then(|c| numbers(&c.text).last().copied()).unwrap_or(0.0),
            is_day: weather_cell.is_some_and(|c| c.img.contains("_day")),
        });
        if hours.len() == HOURS {
            break;
        }
    }
    (hours, first_text, first_img)
}

fn weekly(html_text: &str, today: Day) -> Vec<super::DayAhead> {
    let Some(root) = html::element(html_text, "div", "id", "yjw_week") else {
        return Vec::new();
    };
    let Some(table) = html::table_after(root, "<table") else {
        return Vec::new();
    };
    let rows = html::rows(table);
    let starting = |label: &str| rows.iter().find(|r| r.first().is_some_and(|c| c.text.starts_with(label)));
    let (Some(dates), Some(weathers), Some(temps)) = (starting("日付"), starting("天気"), starting("気温")) else {
        return Vec::new();
    };
    let rain = starting("降水");
    let mut out = Vec::new();
    for (i, date_cell) in dates.iter().skip(1).enumerate() {
        let Some(day) = day_only(&date_cell.text, today) else {
            continue;
        };
        let weather = weathers.get(i + 1).map(|c| c.text.clone()).unwrap_or_default();
        let temp_cell = temps.get(i + 1);
        let high = temp_cell
            .and_then(|c| html::element(&c.html, "span", "class", "high"))
            .and_then(|h| html::element(h, "span", "class", "value"))
            .and_then(|v| first_number(&html::text(v)))
            .or_else(|| temp_cell.and_then(|c| numbers(&c.text).first().copied()));
        let low = temp_cell
            .and_then(|c| html::element(&c.html, "span", "class", "low"))
            .and_then(|h| html::element(h, "span", "class", "value"))
            .and_then(|v| first_number(&html::text(v)))
            .or_else(|| temp_cell.and_then(|c| numbers(&c.text).get(1).copied()));
        let (Some(high), Some(low)) = (high, low) else {
            continue;
        };
        out.push(super::DayAhead {
            day,
            sky: describe_text(&weather).0,
            high,
            low,
            precipitation: rain
                .and_then(|r| r.get(i + 1))
                .and_then(|c| first_number(&c.text))
                .map(|n| n.clamp(0.0, 100.0) as u8),
        });
    }
    out
}

fn place_name(html_text: &str) -> String {
    let path = html::element(html_text, "div", "id", "cat-pass")
        .map(html::text)
        .unwrap_or_default();
    let name = path.split('>').next_back().unwrap_or_default().trim();
    if name.is_empty() { "Yahoo!天気".to_string() } else { name.to_string() }
}

/// Reads a pinpoint page. `today` and `now_hour` are the place's own date and
/// hour, so the hourly table can be split at its 明日 marker.
pub fn parse(html_text: &str, today: Day, now_hour: u8, updated: &str) -> Option<Report> {
    let tomorrow = Day::from_number(today.number() + 1);
    let (hours, first_weather, first_img) = hourly(html_text, today, tomorrow);
    let mut days = Vec::new();
    if let Some(today_card) = card(html_text, "today_weather", today) {
        days.push(today_card);
    }
    if let Some(tomorrow_card) = card(html_text, "tomorrow_weather", tomorrow) {
        days.push(tomorrow_card);
    }
    days.extend(weekly(html_text, today));
    days.sort_by_key(|d| d.day.number());
    days.dedup_by_key(|d| d.day);
    days.retain(|d| d.day.number() >= today.number());
    days.truncate(DAYS);
    if hours.is_empty() && days.is_empty() {
        return None;
    }
    let now = hours.first().map(|h| h.temp).or_else(|| days.first().map(|d| d.high)).unwrap_or(0.0);
    let sky_text = if first_weather.is_empty() {
        days.first().map(|_| "").unwrap_or("").to_string()
    } else {
        first_weather
    };
    let (sky, words) = describe_text(&sky_text);
    let is_day = if !first_img.is_empty() {
        first_img.contains("_day")
    } else {
        (6..18).contains(&now_hour)
    };
    Some(Report {
        place: place_name(html_text),
        country: "JP".into(),
        now,
        feels: now,
        sky,
        words: words.to_string(),
        is_day,
        hours,
        days,
        updated: updated.to_string(),
        source: WeatherSource::Yahoo,
        cached: false,
        auth_required: false,
        auth_url: String::new(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::weather::sky::Sky;

    const PAGE: &str = include_str!("fixtures/yahoo_pinpoint.html");

    fn today() -> Day {
        Day { year: 2026, month: 12, day: 11 }
    }

    #[test]
    fn saved_places_become_pinpoint_urls_or_searches() {
        assert_eq!(
            target_for("https://weather.yahoo.co.jp/weather/jp/13/4410/13101.html"),
            Target::Url("https://weather.yahoo.co.jp/weather/jp/13/4410/13101.html".into())
        );
        assert_eq!(
            target_for("https://weather.yahoo.co.jp/weather/27/6200/27127.html"),
            Target::Url("https://weather.yahoo.co.jp/weather/jp/27/6200/27127.html".into())
        );
        assert_eq!(
            target_for("13/4410/13101"),
            Target::Url("https://weather.yahoo.co.jp/weather/jp/13/4410/13101.html".into())
        );
        assert!(matches!(target_for("London"), Target::Search(q) if q == "London"));
        assert!(matches!(target_for("札幌市中央区"), Target::Url(u) if u.ends_with("/1101.html")));
        assert_eq!(normalize_url("https://example.com/weather/jp/13/4410/13101.html"), None);
        assert_eq!(normalize_url("https://weather.yahoo.co.jp/weather/jp/leisure/baseball/"), None);
    }

    #[test]
    fn the_first_pinpoint_search_result_is_used() {
        let html = r#"<a href="/weather/jp/leisure/baseball/">野球</a>
            <a href="https://weather.yahoo.co.jp/weather/27/6200/27128.html">大阪府大阪市中央区</a>"#;
        assert_eq!(
            parse_search_result(html).as_deref(),
            Some("https://weather.yahoo.co.jp/weather/jp/27/6200/27128.html")
        );
    }

    #[test]
    fn reads_the_pinpoint_page_current_hours_and_days() {
        let r = parse(PAGE, today(), 22, "22:40").unwrap();
        assert_eq!((r.place.as_str(), r.country.as_str()), ("千代田区", "JP"));
        assert_eq!(r.source, WeatherSource::Yahoo);
        assert_eq!(r.hours.first().map(|h| (h.day, h.hour, h.temp)), Some((today(), 22, 11.0)));
        assert_eq!(r.hours.len(), HOURS);
        assert!(r.hours.iter().any(|h| h.day == Day::from_number(today().number() + 1) && h.hour == 0));
        assert_eq!(r.days.first().map(|d| (d.day, d.high, d.low)), Some((today(), 14.0, 7.0)));
        assert_eq!(r.days.get(1).map(|d| (d.high, d.low, d.precipitation)), Some((16.0, 10.0, Some(20))));
        assert_eq!(r.updated, "22:40");
        assert_eq!(r.words, key::WEATHER_CLOUDY);
    }

    #[test]
    fn weekly_days_keep_their_high_low_and_rain() {
        let days = weekly(PAGE, today());
        assert!(days.iter().any(|d| d.day == (Day { year: 2026, month: 12, day: 13 }) && d.high == 13.0 && d.low == 7.0));
        assert!(days.iter().any(|d| d.precipitation == Some(90)));
        assert_eq!(describe_text("晴のち雨").0, Sky::Rain);
        assert_eq!(describe_text("曇時々晴").0, Sky::Partly);
        assert_eq!(describe_text("雪").0, Sky::Snow);
    }
}
