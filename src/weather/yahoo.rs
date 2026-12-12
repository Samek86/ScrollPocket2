//! Yahoo!天気: the public pinpoint page, read as HTML. No WebView, no
//! account. A saved place may be a town name, a pinpoint URL, or the
//! `pref/area/city` part of one; a town is looked up once in Yahoo's search.

use super::{HOURS, Report, Sky, YAHOO_DAYS, key};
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
    Candidate {
        name: "札幌市中央区",
        url: "https://weather.yahoo.co.jp/weather/jp/1b/1400/1101.html",
    },
    Candidate {
        name: "仙台市青葉区",
        url: "https://weather.yahoo.co.jp/weather/jp/4/3410/4101.html",
    },
    Candidate {
        name: "千代田区",
        url: "https://weather.yahoo.co.jp/weather/jp/13/4410/13101.html",
    },
    Candidate {
        name: "名古屋市中区",
        url: "https://weather.yahoo.co.jp/weather/jp/23/5110/23106.html",
    },
    Candidate {
        name: "京都市中京区",
        url: "https://weather.yahoo.co.jp/weather/jp/26/6110/26104.html",
    },
    Candidate {
        name: "大津市",
        url: "https://weather.yahoo.co.jp/weather/jp/25/6010/25201.html",
    },
    Candidate {
        name: "大阪市北区",
        url: "https://weather.yahoo.co.jp/weather/jp/27/6200/27127.html",
    },
    Candidate {
        name: "広島市中区",
        url: "https://weather.yahoo.co.jp/weather/jp/34/6710/34101.html",
    },
    Candidate {
        name: "福岡市中央区",
        url: "https://weather.yahoo.co.jp/weather/jp/40/8210/40133.html",
    },
    Candidate {
        name: "那覇市",
        url: "https://weather.yahoo.co.jp/weather/jp/47/9110/47201.html",
    },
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
    if parts.next().is_some() || pref.is_empty() || !pref.chars().all(|c| c.is_ascii_alphanumeric())
    {
        return None;
    }
    let city = city.strip_suffix(".html")?;
    if !area.chars().all(|c| c.is_ascii_digit())
        || city.is_empty()
        || !city.chars().all(|c| c.is_ascii_digit())
    {
        return None;
    }
    Some(format!(
        "https://weather.yahoo.co.jp/weather/jp/{pref}/{area}/{city}.html"
    ))
}

/// The saved place as a URL, or as a query for Yahoo's search.
pub fn target_for(place: &str) -> Target {
    let place = place.trim();
    if let Some(url) = normalize_url(place) {
        return Target::Url(url);
    }
    let bare = place
        .strip_suffix(".html")
        .unwrap_or(place)
        .trim_matches('/');
    let mut parts = bare.split('/');
    if let (Some(pref), Some(area), Some(city), None) =
        (parts.next(), parts.next(), parts.next(), parts.next())
    {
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
    format!(
        "https://weather.yahoo.co.jp/weather/search/?p={}",
        url_encode(query)
    )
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

/// Numbers inside repeated tags, such as the current weekly page's two
/// `<font>` temperatures. Tag boundaries keep `10` and `6` apart even when
/// the page has no whitespace between them.
fn tagged_numbers(html_text: &str, tag: &str) -> Vec<f32> {
    let open = format!("<{tag}");
    let close = format!("</{tag}");
    let mut out = Vec::new();
    let mut rest = html_text;
    while let Some(i) = rest.find(&open) {
        let tail = &rest[i..];
        let Some(end) = tail.find('>') else {
            break;
        };
        let after = &tail[end + 1..];
        let Some(stop) = after.find(&close) else {
            break;
        };
        if let Some(n) = first_number(&html::text(&after[..stop])) {
            out.push(n);
        }
        rest = &after[stop + close.len()..];
    }
    out
}

fn resolve_date(month: u8, day: u8, today: Day) -> Option<Day> {
    if !(1..=12).contains(&month) || !(1..=31).contains(&day) {
        return None;
    }
    let mut date = Day {
        year: today.year,
        month,
        day,
    };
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
    // The current weekly table says "12月15日"; the older one said "15日(曜)".
    if let Some((month, day)) = month_day(text) {
        return resolve_date(month, day, today);
    }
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

/// Yahoo writes the compass direction as Japanese words, with the speed after
/// it: `北北東 2m/s`.
fn wind_direction(text: &str) -> String {
    let japanese: String = text
        .chars()
        .filter(|c| matches!(c, '東' | '西' | '南' | '北'))
        .collect();
    let point = match japanese.as_str() {
        "北" => "N",
        "北北東" => "NNE",
        "北東" => "NE",
        "東北東" => "ENE",
        "東" => "E",
        "東南東" => "ESE",
        "南東" => "SE",
        "南南東" => "SSE",
        "南" => "S",
        "南南西" => "SSW",
        "南西" => "SW",
        "西南西" => "WSW",
        "西" => "W",
        "西北西" => "WNW",
        "北西" => "NW",
        "北北西" => "NNW",
        _ => "",
    };
    point.to_string()
}

fn card(html_text: &str, class: &str, fallback: Day) -> Option<super::DayAhead> {
    let card = html::element(html_text, "div", "class", class)?;
    let day = html::element(card, "div", "class", "title")
        .and_then(|t| month_day(&html::text(t)))
        .and_then(|(m, d)| resolve_date(m, d, fallback))
        .unwrap_or(fallback);
    let sky_text = html::element(card, "p", "class", "telop")
        .map(html::text)
        .unwrap_or_default();
    let high =
        html::element(card, "p", "class", "high").and_then(|t| first_number(&html::text(t)))?;
    let low =
        html::element(card, "p", "class", "low").and_then(|t| first_number(&html::text(t)))?;
    let rain = html::element(card, "p", "class", "precip")
        .and_then(|t| first_number(&html::text(t)))
        .map(|n| n.clamp(0.0, 100.0) as u8);
    let (sky, words) = describe_text(&sky_text);
    Some(super::DayAhead {
        day,
        sky,
        words: words.to_string(),
        high,
        low,
        precipitation: rain,
    })
}

struct HourMark {
    day: Day,
    hour: u8,
}

fn hourly_marks(
    time_cells: &[html::Cell],
    first_day: Day,
    today: Day,
    tomorrow: Day,
) -> Vec<HourMark> {
    let mut marks = Vec::new();
    let mut day = first_day;
    for cell in time_cells {
        if cell.text.contains('今') {
            day = today;
        } else if cell.text.contains('明') {
            day = tomorrow;
        }
        let Some(hour) = first_number(&cell.text) else {
            continue;
        };
        if hour >= 0.0 && hour < 24.0 && hour.fract() == 0.0 {
            marks.push(HourMark {
                day,
                hour: hour as u8,
            });
        }
    }
    marks
}

fn cell_at(row: Option<&Vec<html::Cell>>, index: usize) -> Option<&html::Cell> {
    row.and_then(|r| r.get(index))
}

fn hourly_table(table: &str, first_day: Day, today: Day, tomorrow: Day) -> Vec<super::HourAhead> {
    let rows = html::rows(table);
    let Some(time_row) = rows
        .iter()
        .find(|r| r.first().is_some_and(|c| c.text.contains("時刻")))
    else {
        return Vec::new();
    };
    let marks = hourly_marks(&time_row[1..], first_day, today, tomorrow);
    let row_starting = |label: &str| {
        rows.iter()
            .find(|r| r.first().is_some_and(|c| c.text.starts_with(label)))
    };
    let weather = row_starting("天気");
    let temps = row_starting("気温");
    // The old table has a probability row called 降水; the current one has
    // 降水量（mm）. They must not be read as the same value.
    let rain_chance = rows.iter().find(|r| {
        r.first()
            .is_some_and(|c| c.text.starts_with("降水") && !c.text.contains('量'))
    });
    let rain_amount = row_starting("降水量");
    let humidity = row_starting("湿度");
    let wind = row_starting("風");
    let mut hours = Vec::new();
    for (i, mark) in marks.iter().enumerate() {
        let weather_cell = cell_at(weather, i + 1);
        let weather_text = weather_cell.map(|c| c.text.clone()).unwrap_or_default();
        let Some(temp) = cell_at(temps, i + 1).and_then(|c| first_number(&c.text)) else {
            continue;
        };
        let (sky, words) = describe_text(&weather_text);
        let wind_text = cell_at(wind, i + 1)
            .map(|c| c.text.as_str())
            .unwrap_or_default();
        hours.push(super::HourAhead {
            day: mark.day,
            hour: mark.hour,
            sky,
            temp,
            words: words.to_string(),
            precipitation: cell_at(rain_chance, i + 1)
                .and_then(|c| first_number(&c.text))
                .map(|n| n.clamp(0.0, 100.0) as u8),
            rain_mm: cell_at(rain_amount, i + 1)
                .and_then(|c| first_number(&c.text))
                .map(|n| n.max(0.0)),
            humidity: cell_at(humidity, i + 1)
                .and_then(|c| first_number(&c.text))
                .map(|n| n.clamp(0.0, 100.0) as u8),
            wind: cell_at(wind, i + 1)
                .and_then(|c| numbers(&c.text).last().copied())
                .unwrap_or(0.0),
            wind_dir: wind_direction(wind_text),
            is_day: weather_cell
                .map(|c| c.img.contains("_day"))
                .unwrap_or_else(|| (6..18).contains(&mark.hour)),
        });
    }
    hours
}

fn hourly(html_text: &str, today: Day, tomorrow: Day) -> Vec<super::HourAhead> {
    let mut hours = Vec::new();
    // The older page had one table for both days.
    if let Some(at) = html_text.find("pptWeather_hourList")
        && let Some(start) = html_text[..at].rfind("<table")
        && let Some(end) = html_text[at..].find("</table>")
    {
        let table = &html_text[start..at + end + "</table>".len()];
        hours.extend(hourly_table(table, today, today, tomorrow));
    }
    // The current page has one table for today and one for tomorrow.
    for (id, day) in [
        ("yjw_pinpoint_today", today),
        ("yjw_pinpoint_tomorrow", tomorrow),
    ] {
        let Some(root) = html::element(html_text, "div", "id", id) else {
            continue;
        };
        let Some(table) = html::table_after(root, "<table") else {
            continue;
        };
        hours.extend(hourly_table(table, day, today, tomorrow));
    }
    hours.sort_by_key(|h| (h.day.number(), h.hour));
    hours.dedup_by_key(|h| (h.day.number(), h.hour));
    hours
}

fn weekly(html_text: &str, today: Day) -> Vec<super::DayAhead> {
    let Some(root) = html::element(html_text, "div", "id", "yjw_week") else {
        return Vec::new();
    };
    let Some(table) = html::table_after(root, "<table") else {
        return Vec::new();
    };
    let rows = html::rows(table);
    let starting = |label: &str| {
        rows.iter()
            .find(|r| r.first().is_some_and(|c| c.text.starts_with(label)))
    };
    let (Some(dates), Some(weathers), Some(temps)) =
        (starting("日付"), starting("天気"), starting("気温"))
    else {
        return Vec::new();
    };
    let rain = starting("降水");
    let mut out = Vec::new();
    for (i, date_cell) in dates.iter().skip(1).enumerate() {
        let Some(day) = day_only(&date_cell.text, today) else {
            continue;
        };
        let weather = weathers
            .get(i + 1)
            .map(|c| c.text.clone())
            .unwrap_or_default();
        let (sky, words) = describe_text(&weather);
        let temp_cell = temps.get(i + 1);
        let font_temps = temp_cell
            .map(|c| tagged_numbers(&c.html, "font"))
            .unwrap_or_default();
        let high = temp_cell
            .and_then(|c| html::element(&c.html, "span", "class", "high"))
            .and_then(|h| html::element(h, "span", "class", "value"))
            .and_then(|v| first_number(&html::text(v)))
            .or_else(|| font_temps.first().copied())
            .or_else(|| temp_cell.and_then(|c| numbers(&c.text).first().copied()));
        let low = temp_cell
            .and_then(|c| html::element(&c.html, "span", "class", "low"))
            .and_then(|h| html::element(h, "span", "class", "value"))
            .and_then(|v| first_number(&html::text(v)))
            .or_else(|| font_temps.get(1).copied())
            .or_else(|| temp_cell.and_then(|c| numbers(&c.text).get(1).copied()));
        let (Some(high), Some(low)) = (high, low) else {
            continue;
        };
        out.push(super::DayAhead {
            day,
            sky,
            words: words.to_string(),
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
    if name.is_empty() {
        "Yahoo!天気".to_string()
    } else {
        name.to_string()
    }
}

/// A day's card from its hourly columns, for the current page that no longer
/// has the old today/tomorrow cards.
fn day_from_hours(hours: &[super::HourAhead], day: Day) -> Option<super::DayAhead> {
    let mut day_hours = hours.iter().filter(|h| h.day == day).peekable();
    day_hours.peek()?;
    let mut high = f32::MIN;
    let mut low = f32::MAX;
    let mut precipitation = None;
    for hour in day_hours {
        high = high.max(hour.temp);
        low = low.min(hour.temp);
        if let Some(rain) = hour.precipitation {
            precipitation = Some(precipitation.map_or(rain, |old: u8| old.max(rain)));
        }
    }
    let representative = hours
        .iter()
        .filter(|h| h.day == day)
        .find(|h| (9..18).contains(&h.hour))
        .or_else(|| hours.iter().find(|h| h.day == day))?;
    let words = if representative.words.is_empty() {
        super::sky_words(representative.sky).to_string()
    } else {
        representative.words.clone()
    };
    Some(super::DayAhead {
        day,
        sky: representative.sky,
        words,
        high,
        low,
        precipitation,
    })
}

/// Reads a pinpoint page. `today` and `now_hour` are the place's own date and
/// hour, so the hourly tables can be split at their 明日 marker and started at
/// the current hour.
pub fn parse(html_text: &str, today: Day, now_hour: u8, updated: &str) -> Option<Report> {
    let tomorrow = Day::from_number(today.number() + 1);
    let all_hours = hourly(html_text, today, tomorrow);
    let mut days = Vec::new();
    for (class, day) in [("today_weather", today), ("tomorrow_weather", tomorrow)] {
        if let Some(card) = card(html_text, class, day) {
            days.push(card);
        } else if let Some(day) = day_from_hours(&all_hours, day) {
            days.push(day);
        }
    }
    days.extend(weekly(html_text, today));
    days.sort_by_key(|d| d.day.number());
    days.dedup_by_key(|d| d.day);
    days.retain(|d| d.day.number() >= today.number());
    days.truncate(YAHOO_DAYS);

    // Start at the column nearest the current hour. Yahoo's columns are three
    // hours apart, so a plain "future only" cut can skip the last observation
    // just before now and call the next morning's weather current.
    let at = all_hours.partition_point(|h| (h.day.number(), h.hour) < (today.number(), now_hour));
    let start = if all_hours.is_empty() || at == 0 {
        0
    } else if at == all_hours.len() {
        all_hours.len() - 1
    } else {
        let now_abs = today.number() * 24 + now_hour as i64;
        let before = &all_hours[at - 1];
        let after = &all_hours[at];
        let before_abs = before.day.number() * 24 + before.hour as i64;
        let after_abs = after.day.number() * 24 + after.hour as i64;
        if now_abs - before_abs <= after_abs - now_abs {
            at - 1
        } else {
            at
        }
    };
    let hours: Vec<super::HourAhead> = all_hours.iter().skip(start).take(HOURS).cloned().collect();
    if hours.is_empty() && days.is_empty() {
        return None;
    }

    let now = hours
        .first()
        .map(|h| h.temp)
        .or_else(|| days.first().map(|d| d.high))
        .unwrap_or(0.0);
    let (sky, words) = if let Some(hour) = hours.first() {
        (
            hour.sky,
            if hour.words.is_empty() {
                super::sky_words(hour.sky)
            } else {
                hour.words.as_str()
            },
        )
    } else if let Some(day) = days.first() {
        (
            day.sky,
            if day.words.is_empty() {
                super::sky_words(day.sky)
            } else {
                day.words.as_str()
            },
        )
    } else {
        (Sky::Cloudy, super::sky_words(Sky::Cloudy))
    };
    let is_day = hours
        .first()
        .map(|h| h.is_day)
        .unwrap_or_else(|| (6..18).contains(&now_hour));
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
    const SECTIONS: &str = include_str!("fixtures/yahoo_pinpoint_sections.html");

    fn today() -> Day {
        Day {
            year: 2026,
            month: 12,
            day: 11,
        }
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
        assert_eq!(
            normalize_url("https://example.com/weather/jp/13/4410/13101.html"),
            None
        );
        assert_eq!(
            normalize_url("https://weather.yahoo.co.jp/weather/jp/leisure/baseball/"),
            None
        );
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
        assert_eq!(
            r.hours.first().map(|h| (h.day, h.hour, h.temp)),
            Some((today(), 22, 11.0))
        );
        assert_eq!(r.hours.len(), HOURS);
        assert!(
            r.hours
                .iter()
                .any(|h| h.day == Day::from_number(today().number() + 1) && h.hour == 0)
        );
        assert_eq!(
            r.days.first().map(|d| (d.day, d.high, d.low)),
            Some((today(), 14.0, 7.0))
        );
        assert_eq!(
            r.days.get(1).map(|d| (d.high, d.low, d.precipitation)),
            Some((16.0, 10.0, Some(20)))
        );
        assert_eq!(r.updated, "22:40");
        assert_eq!(r.words, key::WEATHER_CLOUDY);
        let first = r.hours.first().unwrap();
        assert_eq!(first.words, key::WEATHER_CLOUDY);
        assert_eq!(first.humidity, Some(70));
        assert_eq!((first.wind_dir.as_str(), first.wind), ("N", 1.0));
        assert_eq!(first.precipitation, Some(10));
        assert_eq!(first.rain_mm, None);
    }

    #[test]
    fn weekly_days_keep_their_high_low_and_rain() {
        let days = weekly(PAGE, today());
        assert!(days.iter().any(|d| d.day
            == (Day {
                year: 2026,
                month: 12,
                day: 13
            })
            && d.high == 13.0
            && d.low == 7.0));
        assert!(days.iter().any(|d| d.precipitation == Some(90)));
        assert_eq!(describe_text("晴のち雨").0, Sky::Rain);
        assert_eq!(describe_text("曇時々晴").0, Sky::Partly);
        assert_eq!(describe_text("雪").0, Sky::Snow);
    }

    #[test]
    fn reads_the_current_split_hourly_tables_and_weekly_dates() {
        let r = parse(SECTIONS, today(), 11, "11:20").unwrap();
        assert_eq!(r.hours.len(), 6);
        let first = r.hours.first().unwrap();
        assert_eq!((first.day, first.hour, first.temp), (today(), 12, 10.0));
        assert_eq!(first.words, key::WEATHER_CLOUDY);
        assert_eq!(first.precipitation, None);
        assert_eq!(first.rain_mm, Some(0.5));
        assert_eq!(first.humidity, Some(55));
        assert_eq!((first.wind_dir.as_str(), first.wind), ("SW", 3.0));

        // The current page has no today/tomorrow cards, so their high, low
        // and weather come from the hourly columns.
        assert_eq!(r.days.len(), YAHOO_DAYS);
        assert_eq!(r.days[0].day, today());
        assert_eq!((r.days[0].high, r.days[0].low), (10.0, 8.0));
        assert_eq!(r.days[1].day, Day::from_number(today().number() + 1));
        assert_eq!((r.days[1].high, r.days[1].low), (8.0, 6.0));

        let days = weekly(SECTIONS, today());
        let tomorrow = days.iter().find(|d| d.day.day == 12).unwrap();
        assert_eq!(
            (tomorrow.high, tomorrow.low, tomorrow.precipitation),
            (11.0, 4.0, Some(10))
        );
        assert_eq!(tomorrow.words, key::WEATHER_RAIN);
    }
}
