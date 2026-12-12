//! The Japan Meteorological Agency's public forecast JSON. Only a place
//! with an area code (a built-in city or `jma:270000`) can use it.

use serde_json::Value;

use super::{DAYS, HOURS, Report, Sky, key};
use crate::calendar::dates::Day;
use crate::config::WeatherSource;

pub struct Candidate {
    pub name: &'static str,
    pub code: &'static str,
}

pub const CANDIDATES: &[Candidate] = &[
    Candidate {
        name: "札幌",
        code: "016000",
    },
    Candidate {
        name: "札幌市中央区",
        code: "016000",
    },
    Candidate {
        name: "仙台",
        code: "040000",
    },
    Candidate {
        name: "仙台市青葉区",
        code: "040000",
    },
    Candidate {
        name: "東京",
        code: "130000",
    },
    Candidate {
        name: "千代田区",
        code: "130000",
    },
    Candidate {
        name: "横浜",
        code: "140000",
    },
    Candidate {
        name: "名古屋",
        code: "230000",
    },
    Candidate {
        name: "名古屋市中区",
        code: "230000",
    },
    Candidate {
        name: "津",
        code: "240000",
    },
    Candidate {
        name: "大津",
        code: "250000",
    },
    Candidate {
        name: "大津市",
        code: "250000",
    },
    Candidate {
        name: "京都",
        code: "260000",
    },
    Candidate {
        name: "京都市中京区",
        code: "260000",
    },
    Candidate {
        name: "大阪",
        code: "270000",
    },
    Candidate {
        name: "大阪市北区",
        code: "270000",
    },
    Candidate {
        name: "神戸",
        code: "280000",
    },
    Candidate {
        name: "奈良",
        code: "290000",
    },
    Candidate {
        name: "和歌山",
        code: "300000",
    },
    Candidate {
        name: "広島",
        code: "340000",
    },
    Candidate {
        name: "広島市中区",
        code: "340000",
    },
    Candidate {
        name: "福岡",
        code: "400000",
    },
    Candidate {
        name: "福岡市中央区",
        code: "400000",
    },
    Candidate {
        name: "那覇",
        code: "471000",
    },
    Candidate {
        name: "那覇市",
        code: "471000",
    },
];

pub fn area_for(place: &str) -> Option<String> {
    let place = place.trim();
    let code = place.strip_prefix("jma:").unwrap_or(place);
    if code.len() == 6 && code.chars().all(|c| c.is_ascii_digit()) {
        return Some(code.to_string());
    }
    CANDIDATES
        .iter()
        .find(|c| c.name == place)
        .map(|c| c.code.to_string())
}

pub fn url_for(code: &str) -> String {
    format!("https://www.jma.go.jp/bosai/forecast/data/forecast/{code}.json")
}

fn describe_code(code: &str) -> (Sky, &'static str) {
    match code.chars().next() {
        Some('1') => (Sky::Clear, key::WEATHER_CLEAR),
        Some('2') => (Sky::Cloudy, key::WEATHER_CLOUDY),
        Some('3') => (Sky::Rain, key::WEATHER_RAIN),
        Some('4') => (Sky::Snow, key::WEATHER_SNOW),
        _ => (Sky::Cloudy, key::WEATHER_CLOUDY),
    }
}

fn describe_text(text: &str, code: &str) -> (Sky, &'static str) {
    if text.contains('雷') {
        return (Sky::Storm, key::WEATHER_THUNDERSTORM);
    }
    if text.contains('雪') {
        return (Sky::Snow, key::WEATHER_SNOW);
    }
    if text.contains('雨') {
        return (Sky::Rain, key::WEATHER_RAIN);
    }
    if text.contains("くもり") || text.contains('曇') {
        if text.contains('晴') {
            return (Sky::Partly, key::WEATHER_PARTLY_CLOUDY);
        }
        return (Sky::Cloudy, key::WEATHER_CLOUDY);
    }
    if text.contains('晴') {
        return (Sky::Clear, key::WEATHER_CLEAR);
    }
    describe_code(code)
}

/// `2026-12-11T17:00:00+09:00` in the place's own (Japanese) time.
fn parse_time(text: &str) -> Option<(Day, u8)> {
    let date = text.get(..10)?;
    let mut parts = date.split('-');
    let day = Day {
        year: parts.next()?.parse().ok()?,
        month: parts.next()?.parse().ok()?,
        day: parts.next()?.parse().ok()?,
    };
    let hour = text.get(11..13)?.parse().ok()?;
    (hour < 24).then_some((day, hour))
}

fn area<'a>(series: &'a Value, code: &str) -> Option<&'a Value> {
    let areas = series.get("areas")?.as_array()?;
    areas
        .iter()
        .find(|a| {
            a.get("area")
                .and_then(|a| a.get("code"))
                .and_then(Value::as_str)
                == Some(code)
        })
        .or_else(|| areas.first())
}

fn values(area: &Value, key: &str) -> Vec<String> {
    area.get(key)
        .and_then(Value::as_array)
        .map(|a| {
            a.iter()
                .map(|v| v.as_str().unwrap_or_default().trim().to_string())
                .collect()
        })
        .unwrap_or_default()
}

fn number(values: &[String], i: usize) -> Option<f32> {
    let text = values.get(i)?.trim();
    if text.is_empty() {
        return None;
    }
    text.parse().ok()
}

#[derive(Default, Clone)]
struct Slot {
    code: String,
    text: String,
    rain: Option<u8>,
    temp: Option<f32>,
}

/// Builds a report from the JMA forecast array.
pub fn parse(
    root: &Value,
    code: &str,
    place: &str,
    today: Day,
    now_hour: u8,
    updated: &str,
) -> Option<Report> {
    let blocks = root.as_array()?;
    let mut slots: std::collections::BTreeMap<(i64, u8), Slot> = std::collections::BTreeMap::new();
    // Today's hours: weather, rain and temperature come in different series.
    for block in blocks {
        for series in block.get("timeSeries")?.as_array()? {
            let Some(times) = series.get("timeDefines").and_then(Value::as_array) else {
                continue;
            };
            let Some(area) = area(series, code) else {
                continue;
            };
            let codes = values(area, "weatherCodes");
            let weathers = values(area, "weathers");
            let pops = values(area, "pops");
            let temps = values(area, "temps");
            for (i, time) in times.iter().enumerate() {
                let Some((day, hour)) = time.as_str().and_then(parse_time) else {
                    continue;
                };
                if day != today {
                    continue;
                }
                let slot = slots.entry((day.number(), hour)).or_default();
                if let Some(c) = codes.get(i).filter(|c| !c.is_empty()) {
                    slot.code = c.clone();
                }
                if let Some(w) = weathers.get(i).filter(|w| !w.is_empty()) {
                    slot.text = w.replace('\u{3000}', " ");
                }
                if let Some(p) = number(&pops, i) {
                    slot.rain = Some(p.clamp(0.0, 100.0) as u8);
                }
                if let Some(t) = number(&temps, i) {
                    slot.temp = Some(t);
                }
            }
        }
    }
    let mut hours: Vec<super::HourAhead> = slots
        .into_iter()
        .filter_map(|((day, hour), slot)| {
            let (sky, words) = describe_text(&slot.text, &slot.code);
            Some(super::HourAhead {
                day: Day::from_number(day),
                hour,
                sky,
                temp: slot.temp?,
                words: words.to_string(),
                precipitation: slot.rain,
                rain_mm: None,
                humidity: None,
                wind: 0.0,
                wind_dir: String::new(),
                is_day: (6..18).contains(&hour),
            })
        })
        .collect();
    hours.sort_by_key(|h| (h.day.number(), h.hour));
    let split = hours.partition_point(|h| h.hour < now_hour);
    let now_from_hours = hours[..split]
        .last()
        .or_else(|| hours.get(split))
        .map(|h| h.temp);
    hours = hours.split_off(split);
    hours.truncate(HOURS);

    // Daily: the first block has today, the second the coming week. The
    // `temps` series only stands in for a real high/low until the weekly
    // series arrives (it may come in a later block).
    let mut days: Vec<(super::DayAhead, bool, bool)> = Vec::new();
    for block in blocks {
        for series in block
            .get("timeSeries")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
        {
            let Some(times) = series.get("timeDefines").and_then(Value::as_array) else {
                continue;
            };
            let Some(area) = area(series, code) else {
                continue;
            };
            let codes = values(area, "weatherCodes");
            let weathers = values(area, "weathers");
            let pops = values(area, "pops");
            let maxes = values(area, "tempsMax");
            let mins = values(area, "tempsMin");
            let temps = values(area, "temps");
            for (i, time) in times.iter().enumerate() {
                let Some((day, _)) = time.as_str().and_then(parse_time) else {
                    continue;
                };
                let max = number(&maxes, i);
                let min = number(&mins, i);
                let temp = number(&temps, i);
                let Some(high) = max.or(temp) else {
                    continue;
                };
                let weather_code = codes.get(i).cloned().unwrap_or_default();
                let weather_text = weathers.get(i).cloned().unwrap_or_default();
                let (sky, words) = describe_text(&weather_text, &weather_code);
                if let Some((existing, real_max, real_min)) =
                    days.iter_mut().find(|(d, _, _)| d.day == day)
                {
                    if existing.words.is_empty() {
                        existing.words = words.to_string();
                    }
                    if let Some(max) = max {
                        existing.high = max;
                        *real_max = true;
                    } else if !*real_max && temp.is_some() {
                        existing.high = temp.unwrap();
                    }
                    if let Some(min) = min {
                        existing.low = min;
                        *real_min = true;
                    } else if !*real_min && temp.is_some() {
                        existing.low = temp.unwrap();
                    }
                    if existing.precipitation.is_none() {
                        existing.precipitation =
                            number(&pops, i).map(|p| p.clamp(0.0, 100.0) as u8);
                    }
                    continue;
                }
                days.push((
                    super::DayAhead {
                        day,
                        sky,
                        words: words.to_string(),
                        high,
                        low: min.or(temp).unwrap_or(high),
                        precipitation: number(&pops, i).map(|p| p.clamp(0.0, 100.0) as u8),
                    },
                    max.is_some(),
                    min.is_some(),
                ));
            }
        }
    }
    let mut days: Vec<super::DayAhead> = days.into_iter().map(|(day, _, _)| day).collect();
    days.sort_by_key(|d| d.day.number());
    days.retain(|d| d.day.number() >= today.number());
    days.truncate(DAYS);
    if hours.is_empty() && days.is_empty() {
        return None;
    }
    let now = now_from_hours
        .or_else(|| hours.first().map(|h| h.temp))
        .or_else(|| days.first().map(|d| d.high))
        .unwrap_or(0.0);
    let sky = hours
        .first()
        .map(|h| h.sky)
        .or_else(|| days.first().map(|d| d.sky))
        .unwrap_or(Sky::Cloudy);
    let words = hours
        .first()
        .map(|h| h.words.as_str())
        .filter(|w| !w.is_empty())
        .unwrap_or_else(|| super::sky_words(sky));
    Some(Report {
        place: place.to_string(),
        country: "JP".into(),
        now,
        feels: now,
        sky,
        words: words.to_string(),
        is_day: (6..18).contains(&now_hour),
        hours,
        days,
        updated: updated.to_string(),
        source: WeatherSource::Jma,
        cached: false,
        auth_required: false,
        auth_url: String::new(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const JSON: &str = include_str!("fixtures/jma_forecast.json");

    fn today() -> Day {
        Day {
            year: 2026,
            month: 12,
            day: 11,
        }
    }

    #[test]
    fn area_codes_can_be_chosen_by_name_or_number() {
        assert_eq!(area_for("大阪").as_deref(), Some("270000"));
        assert_eq!(area_for("jma:260000").as_deref(), Some("260000"));
        assert_eq!(area_for("270000").as_deref(), Some("270000"));
        assert_eq!(area_for("Atlantis"), None);
    }

    #[test]
    fn reads_the_offices_forecast_for_the_area() {
        let root: Value = serde_json::from_str(JSON).unwrap();
        let r = parse(&root, "270000", "大阪", today(), 17, "17:05").unwrap();
        assert_eq!((r.place.as_str(), r.source), ("大阪", WeatherSource::Jma));
        assert!(!r.hours.is_empty());
        assert_eq!(r.hours.first().map(|h| h.hour), Some(17));
        assert_eq!(r.days.first().map(|d| d.day), Some(today()));
        assert!(r.days.iter().any(|d| d.high == 16.0 && d.low == 9.0));
        assert_eq!(r.updated, "17:05");
    }
}
