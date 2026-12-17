//! Weather for the places the user has added. Yahoo!天気 is the default and
//! is read from its public pinpoint page; the Japan Meteorological Agency's
//! public JSON can be chosen instead. Open-Meteo is the fallback for Yahoo
//! (and can be chosen on its own). Only the place, its area code or its
//! position is sent. Answers are kept on disk so a proxy sign-in page can
//! show the last good forecast with a way to sign in.

pub mod cache;
pub mod jma;
pub mod panel;
pub mod sky;
pub mod yahoo;

use serde::{Deserialize, Serialize};
use serde_json::Value;

use self::sky::Sky;
use crate::calendar::dates::Day;
use crate::config::{TempUnit, WeatherSource};
use crate::events::{AppEvent, EventSender};
use crate::i18n::key;
use crate::log;
use crate::net::{Net, url_encode};

/// Days shown, today first.
pub const DAYS: usize = 5;
/// Yahoo's weekly page has two more days than the other sources.
pub const YAHOO_DAYS: usize = 7;
/// Hours shown from the current one.
pub const HOURS: usize = 24;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct HourAhead {
    pub day: Day,
    /// 0..=23, in the place's own time.
    pub hour: u8,
    pub sky: Sky,
    pub temp: f32,
    /// An i18n key for the weather words.
    #[serde(default)]
    pub words: String,
    /// Probability of precipitation, when the source gives one.
    pub precipitation: Option<u8>,
    /// Millimetres of rain in the hour, when the source gives it.
    #[serde(default)]
    pub rain_mm: Option<f32>,
    #[serde(default)]
    pub humidity: Option<u8>,
    /// Metres per second.
    pub wind: f32,
    /// A compass point such as `NNE`, when the source gives a direction.
    #[serde(default)]
    pub wind_dir: String,
    pub is_day: bool,
}

impl HourAhead {
    /// "14:00".
    pub fn time(&self) -> String {
        format!("{:02}:00", self.hour)
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct DayAhead {
    pub day: Day,
    pub sky: Sky,
    /// An i18n key for the weather words.
    #[serde(default)]
    pub words: String,
    pub high: f32,
    pub low: f32,
    pub precipitation: Option<u8>,
}

/// Temperatures are in °C.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Report {
    /// The place's own name, as the service spells it.
    pub place: String,
    /// Its country's two letters.
    pub country: String,
    pub now: f32,
    pub feels: f32,
    pub sky: Sky,
    /// An i18n key for the weather words.
    pub words: String,
    pub is_day: bool,
    /// The current hour, then the next `HOURS - 1`.
    pub hours: Vec<HourAhead>,
    /// Today, then the days the source provides (Yahoo has `YAHOO_DAYS`).
    pub days: Vec<DayAhead>,
    /// Local time the answer arrived, "21:04".
    pub updated: String,
    pub source: WeatherSource,
    /// The answer is the last good one, kept while the service is unreachable.
    #[serde(default)]
    pub cached: bool,
    /// The service sent a sign-in page instead (the company proxy).
    #[serde(default)]
    pub auth_required: bool,
    /// Where the sign-in page was, for the button that opens it.
    #[serde(default)]
    pub auth_url: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Trouble {
    NoSuchPlace,
    Offline,
    AuthRequired,
}

/// A WMO weather code's picture and words (an i18n key).
pub fn describe(code: i64) -> (Sky, &'static str) {
    match code {
        0 => (Sky::Clear, key::WEATHER_CLEAR),
        1 => (Sky::Clear, key::WEATHER_MOSTLY_CLEAR),
        2 => (Sky::Partly, key::WEATHER_PARTLY_CLOUDY),
        3 => (Sky::Cloudy, key::WEATHER_CLOUDY),
        45 | 48 => (Sky::Fog, key::WEATHER_FOG),
        51..=57 => (Sky::Rain, key::WEATHER_DRIZZLE),
        61 | 63 | 66 => (Sky::Rain, key::WEATHER_RAIN),
        65 | 67 => (Sky::Rain, key::WEATHER_HEAVY_RAIN),
        80..=82 => (Sky::Rain, key::WEATHER_SHOWERS),
        71..=77 | 85 | 86 => (Sky::Snow, key::WEATHER_SNOW),
        95..=99 => (Sky::Storm, key::WEATHER_THUNDERSTORM),
        _ => (Sky::Cloudy, key::WEATHER_CLOUDY),
    }
}

/// The generic words for a sky picture, for old cached entries that have no
/// words of their own.
pub fn sky_words(sky: Sky) -> &'static str {
    match sky {
        Sky::Clear => key::WEATHER_CLEAR,
        Sky::Partly => key::WEATHER_PARTLY_CLOUDY,
        Sky::Rain => key::WEATHER_RAIN,
        Sky::Snow => key::WEATHER_SNOW,
        Sky::Storm => key::WEATHER_THUNDERSTORM,
        Sky::Fog => key::WEATHER_FOG,
        Sky::Cloudy => key::WEATHER_CLOUDY,
    }
}

/// `0` is north, `90` east: the sixteen compass points used for wind.
pub fn compass(degrees: f64) -> &'static str {
    const POINTS: [&str; 16] = [
        "N", "NNE", "NE", "ENE", "E", "ESE", "SE", "SSE", "S", "SSW", "SW", "WSW", "W", "WNW",
        "NW", "NNW",
    ];
    let i = ((degrees.rem_euclid(360.0) + 11.25) / 22.5) as usize % 16;
    POINTS[i]
}

/// "12°", in the user's unit.
pub fn degrees(celsius: f32, fahrenheit: bool) -> String {
    let t = if fahrenheit {
        celsius * 9.0 / 5.0 + 32.0
    } else {
        celsius
    };
    // Never "-0°".
    format!("{}°", t.round() as i32)
}

/// "12°C": for the one that stands alone.
pub fn degrees_unit(celsius: f32, fahrenheit: bool) -> String {
    format!(
        "{}{}",
        degrees(celsius, fahrenheit),
        if fahrenheit { 'F' } else { 'C' }
    )
}

/// Where people read temperatures in °F.
const FAHRENHEIT: [&str; 12] = [
    "US", "PR", "GU", "VI", "AS", "MP", "BS", "KY", "LR", "PW", "FM", "MH",
];

/// Whether to show °F: as chosen, or as they do in the place's country.
/// (Windows' region says little: many keep it American elsewhere.)
pub fn fahrenheit(unit: TempUnit, country: &str) -> bool {
    match unit {
        TempUnit::Celsius => false,
        TempUnit::Fahrenheit => true,
        TempUnit::Auto => FAHRENHEIT.contains(&country),
    }
}

/// One place the geocoder found, for the candidate list.
#[derive(Clone, Debug, PartialEq)]
pub struct PlaceCandidate {
    pub name: String,
    pub admin1: String,
    pub country: String,
    pub country_code: String,
    pub at: (f64, f64),
}

impl PlaceCandidate {
    /// "Tokyo, Tokyo, Japan", without repeating the same name twice.
    pub fn label(&self) -> String {
        let mut parts = vec![self.name.clone()];
        if !self.admin1.is_empty() && self.admin1 != self.name {
            parts.push(self.admin1.clone());
        }
        if !self.country.is_empty() {
            parts.push(self.country.clone());
        }
        parts.join(", ")
    }
}

#[derive(Clone, Debug, PartialEq)]
struct Place {
    name: String,
    country: String,
    at: (f64, f64),
}

fn parse_candidates(v: &Value) -> Vec<PlaceCandidate> {
    v.get("results")
        .and_then(Value::as_array)
        .map(|results| {
            results
                .iter()
                .filter_map(|hit| {
                    let text = |key: &str| {
                        hit.get(key)
                            .and_then(Value::as_str)
                            .unwrap_or_default()
                            .to_string()
                    };
                    Some(PlaceCandidate {
                        name: hit.get("name")?.as_str()?.to_string(),
                        admin1: text("admin1"),
                        country: text("country"),
                        country_code: text("country_code"),
                        at: (
                            hit.get("latitude")?.as_f64()?,
                            hit.get("longitude")?.as_f64()?,
                        ),
                    })
                })
                .collect()
        })
        .unwrap_or_default()
}

/// The best match.
fn parse_place(v: &Value) -> Option<Place> {
    let first = parse_candidates(v).into_iter().next()?;
    Some(Place {
        name: first.name,
        country: first.country_code,
        at: first.at,
    })
}

/// "2026-12-07"
fn parse_day(s: &str) -> Option<Day> {
    let mut it = s.split('-');
    let day = Day {
        year: it.next()?.parse().ok()?,
        month: it.next()?.parse().ok()?,
        day: it.next()?.parse().ok()?,
    };
    ((1..=12).contains(&day.month) && (1..=31).contains(&day.day)).then_some(day)
}

/// "2026-12-07T14:00" in the place's own time.
fn parse_hour(s: &str) -> Option<(Day, u8)> {
    let (date, time) = s.split_once('T')?;
    let hour = time.get(..2)?.parse().ok()?;
    ((0..24).contains(&hour)).then_some((parse_day(date)?, hour))
}

fn parse_report(place: Place, v: &Value) -> Option<Report> {
    let now = v.get("current")?;
    let num = |v: &Value, key: &str| v.get(key)?.as_f64().map(|n| n as f32);
    let (sky, words) = describe(now.get("weather_code")?.as_i64()?);
    let daily = v.get("daily")?;
    let col = |key: &str| daily.get(key).and_then(Value::as_array);
    let (dates, codes) = (col("time")?, col("weather_code")?);
    let (highs, lows) = (col("temperature_2m_max")?, col("temperature_2m_min")?);
    let rain = col("precipitation_probability_max");
    let days = (0..dates.len())
        .filter_map(|i| {
            let (sky, words) = describe(codes.get(i)?.as_i64()?);
            Some(DayAhead {
                day: parse_day(dates[i].as_str()?)?,
                sky,
                words: words.to_string(),
                high: highs.get(i)?.as_f64()? as f32,
                low: lows.get(i)?.as_f64()? as f32,
                precipitation: rain
                    .and_then(|r| r.get(i))
                    .and_then(Value::as_u64)
                    .map(|n| n.min(100) as u8),
            })
        })
        .take(DAYS)
        .collect();

    // The current time is in the place's own zone, as are the hourly stamps.
    let current_hour = now.get("time").and_then(Value::as_str).and_then(parse_hour);
    let hours = v
        .get("hourly")
        .and_then(|h| {
            let col = |key: &str| h.get(key).and_then(Value::as_array);
            let times = col("time")?;
            let codes = col("weather_code")?;
            let temps = col("temperature_2m")?;
            let rain = col("precipitation_probability");
            let amounts = col("precipitation");
            let humidity = col("relative_humidity_2m");
            let winds = col("wind_speed_10m");
            let directions = col("wind_direction_10m");
            let daylight = col("is_day");
            let hours: Vec<HourAhead> = (0..times.len())
                .filter_map(|i| {
                    let (day, hour) = parse_hour(times[i].as_str()?)?;
                    if current_hour.is_some_and(|now| (day, hour) < now) {
                        return None;
                    }
                    let (sky, words) = describe(codes.get(i)?.as_i64()?);
                    Some(HourAhead {
                        day,
                        hour,
                        sky,
                        temp: temps.get(i)?.as_f64()? as f32,
                        words: words.to_string(),
                        precipitation: rain
                            .and_then(|r| r.get(i))
                            .and_then(Value::as_u64)
                            .map(|n| n.min(100) as u8),
                        rain_mm: amounts
                            .and_then(|r| r.get(i))
                            .and_then(Value::as_f64)
                            .map(|n| n.max(0.0) as f32),
                        humidity: humidity
                            .and_then(|r| r.get(i))
                            .and_then(Value::as_u64)
                            .map(|n| n.min(100) as u8),
                        wind: winds
                            .and_then(|w| w.get(i))
                            .and_then(Value::as_f64)
                            .unwrap_or(0.0) as f32,
                        wind_dir: directions
                            .and_then(|d| d.get(i))
                            .and_then(Value::as_f64)
                            .map(compass)
                            .unwrap_or_default()
                            .to_string(),
                        is_day: daylight
                            .and_then(|d| d.get(i))
                            .and_then(Value::as_i64)
                            .is_none_or(|d| d != 0),
                    })
                })
                .take(HOURS)
                .collect();
            Some(hours)
        })
        .unwrap_or_default();

    let is_day = now.get("is_day").and_then(Value::as_i64) != Some(0);
    Some(Report {
        place: place.name,
        country: place.country,
        now: num(now, "temperature_2m")?,
        feels: num(now, "apparent_temperature")?,
        sky,
        words: words.to_string(),
        is_day,
        hours,
        days,
        updated: chrono::Local::now().format("%H:%M").to_string(),
        source: WeatherSource::OpenMeteo,
        cached: false,
        auth_required: false,
        auth_url: String::new(),
    })
}

fn now_parts() -> (Day, u8, String) {
    use chrono::{Datelike, Timelike};
    // The Japanese pages' "today" and hourly columns are Japan time.
    let now = chrono::Utc::now().with_timezone(&chrono_tz::Asia::Tokyo);
    (
        Day {
            year: now.year(),
            month: now.month() as u8,
            day: now.day() as u8,
        },
        now.hour() as u8,
        chrono::Local::now().format("%H:%M").to_string(),
    )
}

fn get_json(url: &str, expected_host: &str) -> Result<Value, Trouble> {
    let net = Net::new().map_err(|_| Trouble::Offline)?;
    match net.fetch(url, expected_host, crate::net::Expect::Json) {
        Ok(answer) => serde_json::from_str(&answer.body).map_err(|_| Trouble::Offline),
        Err(crate::net::FetchError::Auth { .. }) => Err(Trouble::AuthRequired),
        Err(_) => Err(Trouble::Offline),
    }
}

fn look_up(asked: &str) -> Result<Report, Trouble> {
    // The geocoder only matches a place name written in the requested
    // language, and it answers with the name in that language too.
    let language = crate::i18n::language().code();
    let find = format!(
        "https://geocoding-api.open-meteo.com/v1/search?name={}&count=1&language={language}&format=json",
        url_encode(asked)
    );
    let found = get_json(&find, "open-meteo.com")?;
    let Some(place) = parse_place(&found) else {
        return Err(Trouble::NoSuchPlace);
    };
    let (lat, lon) = place.at;
    let url = format!(
        "https://api.open-meteo.com/v1/forecast?latitude={lat:.2}&longitude={lon:.2}\
         &current=temperature_2m,apparent_temperature,weather_code,is_day\
         &hourly=temperature_2m,precipitation_probability,precipitation,relative_humidity_2m,weather_code,is_day,wind_speed_10m,wind_direction_10m\
         &daily=weather_code,temperature_2m_max,temperature_2m_min,precipitation_probability_max\
         &timezone=auto&wind_speed_unit=ms&forecast_days={DAYS}"
    );
    let value = get_json(&url, "open-meteo.com")?;
    parse_report(place, &value).ok_or(Trouble::Offline)
}

/// Looks up candidate places in the background; `AppEvent::WeatherPlaces`
/// brings them back for the place being typed.
pub fn geocode(query: String, tx: EventSender) {
    crate::net::spawn("weather-geocode", move || {
        let language = crate::i18n::language().code();
        let url = format!(
            "https://geocoding-api.open-meteo.com/v1/search?name={}&count=8&language={language}&format=json",
            url_encode(&query)
        );
        let answer = get_json(&url, "open-meteo.com").map(|v| parse_candidates(&v));
        tx.send(AppEvent::WeatherPlaces { query, answer });
    });
}

/// The page to open when the company proxy asks for a sign-in.
pub fn auth_url_for(source: WeatherSource, place: &str) -> String {
    match source {
        WeatherSource::Yahoo => match yahoo::target_for(place) {
            yahoo::Target::Url(url) => url,
            yahoo::Target::Search(_) => "https://weather.yahoo.co.jp/weather/".to_string(),
        },
        WeatherSource::OpenMeteo => "https://open-meteo.com/".to_string(),
        WeatherSource::Jma => "https://www.jma.go.jp/bosai/forecast/".to_string(),
    }
}

fn yahoo_report(place: &str) -> Result<Report, Trouble> {
    let url = match yahoo::target_for(place) {
        yahoo::Target::Url(url) => url,
        yahoo::Target::Search(query) => {
            let net = Net::new().map_err(|_| Trouble::Offline)?;
            let answer = net
                .fetch(
                    &yahoo::search_url(&query),
                    "weather.yahoo.co.jp",
                    crate::net::Expect::Html(&["検索結果"]),
                )
                .map_err(|e| match e {
                    crate::net::FetchError::Auth { .. } => Trouble::AuthRequired,
                    _ => Trouble::Offline,
                })?;
            yahoo::parse_search_result(&answer.body).ok_or(Trouble::NoSuchPlace)?
        }
    };
    let net = Net::new().map_err(|_| Trouble::Offline)?;
    let answer = net
        .fetch(
            &url,
            "weather.yahoo.co.jp",
            crate::net::Expect::Html(&["yjw_pinpoint", "週間天気"]),
        )
        .map_err(|e| match e {
            crate::net::FetchError::Auth { .. } => Trouble::AuthRequired,
            _ => Trouble::Offline,
        })?;
    let (today, hour, updated) = now_parts();
    yahoo::parse(&answer.body, today, hour, &updated).ok_or(Trouble::Offline)
}

fn jma_report(place: &str) -> Result<Report, Trouble> {
    let Some(code) = jma::area_for(place) else {
        return Err(Trouble::NoSuchPlace);
    };
    let value = get_json(&jma::url_for(&code), "jma.go.jp")?;
    let (today, hour, updated) = now_parts();
    jma::parse(&value, &code, place, today, hour, &updated).ok_or(Trouble::Offline)
}

/// The chosen source, with Open-Meteo behind Yahoo when it fails.
fn resolve(place: &str, source: WeatherSource) -> Result<Report, Trouble> {
    match source {
        WeatherSource::Yahoo => match yahoo_report(place) {
            Ok(report) => Ok(report),
            Err(primary) => match look_up(place) {
                Ok(mut report) => {
                    if primary == Trouble::AuthRequired {
                        report.auth_required = true;
                        report.auth_url = auth_url_for(source, place);
                    }
                    Ok(report)
                }
                Err(secondary) => Err(match (primary, secondary) {
                    (Trouble::AuthRequired, _) | (_, Trouble::AuthRequired) => {
                        Trouble::AuthRequired
                    }
                    (Trouble::NoSuchPlace, Trouble::NoSuchPlace) => Trouble::NoSuchPlace,
                    _ => Trouble::Offline,
                }),
            },
        },
        WeatherSource::OpenMeteo => look_up(place),
        WeatherSource::Jma => jma_report(place),
    }
}

fn after_failure(
    place: &str,
    source: WeatherSource,
    trouble: Trouble,
    cached: Option<Report>,
) -> Result<Report, Trouble> {
    match cached {
        Some(mut report) => {
            report.cached = true;
            if trouble == Trouble::AuthRequired {
                report.auth_required = true;
                report.auth_url = auth_url_for(source, place);
            }
            Ok(report)
        }
        None => Err(trouble),
    }
}

/// Asks in the background; `AppEvent::Weather` brings the answer.
pub fn fetch(place: String, source: WeatherSource, tx: EventSender) {
    crate::net::spawn("weather", move || {
        let answer = match resolve(&place, source) {
            Ok(mut report) => {
                cache::save(&place, &report);
                if report.auth_required {
                    report.auth_url = auth_url_for(source, &place);
                }
                Ok(report)
            }
            Err(trouble) => {
                log::debug(&format!("weather failed: {trouble:?}"));
                after_failure(&place, source, trouble, cache::load(&place))
            }
        };
        tx.send(AppEvent::Weather { place, answer });
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    const ANSWER: &str = r#"{"current":{"time":"2026-12-06T21:00","temperature_2m":9.0,"apparent_temperature":7.1,"weather_code":3,"is_day":0},
        "hourly":{"time":["2026-12-06T21:00","2026-12-06T22:00","2026-12-07T00:00"],
                  "weather_code":[3,61,0],"temperature_2m":[9.0,8.0,6.0],
                  "precipitation_probability":[10,80,0],"wind_speed_10m":[3.2,4.0,2.0],"is_day":[0,0,0]},
        "daily":{"time":["2026-12-06","2026-12-07"],"weather_code":[3,61],
                  "temperature_2m_max":[9.4,8.9],"temperature_2m_min":[8.7,-7.4],
                  "precipitation_probability_max":[40,90]}}"#;

    fn london() -> Place {
        Place {
            name: "London".into(),
            country: "GB".into(),
            at: (51.5, -0.12),
        }
    }

    #[test]
    fn the_unit_is_the_places_own_unless_chosen() {
        assert!(
            !fahrenheit(TempUnit::Auto, "IN")
                && fahrenheit(TempUnit::Auto, "US")
                && !fahrenheit(TempUnit::Auto, "")
        );
        assert!(fahrenheit(TempUnit::Fahrenheit, "IN") && !fahrenheit(TempUnit::Celsius, "US"));
        assert_eq!(
            (degrees_unit(19.4, false), degrees_unit(19.4, true)),
            ("19°C".into(), "67°F".into())
        );
    }

    #[test]
    fn reads_the_services_answer() {
        let r = parse_report(london(), &serde_json::from_str(ANSWER).unwrap()).unwrap();
        assert_eq!((r.place.as_str(), r.country.as_str()), ("London", "GB"));
        assert_eq!(
            (r.now, r.feels, r.words.as_str(), r.is_day),
            (9.0, 7.1, key::WEATHER_CLOUDY, false)
        );
        assert_eq!(
            r.hours[0],
            HourAhead {
                day: Day {
                    year: 2026,
                    month: 12,
                    day: 6
                },
                hour: 21,
                sky: Sky::Cloudy,
                temp: 9.0,
                words: key::WEATHER_CLOUDY.to_string(),
                precipitation: Some(10),
                rain_mm: None,
                humidity: None,
                wind: 3.2,
                wind_dir: String::new(),
                is_day: false,
            }
        );
        assert_eq!(
            r.days[1],
            DayAhead {
                day: Day {
                    year: 2026,
                    month: 12,
                    day: 7
                },
                sky: Sky::Rain,
                words: key::WEATHER_RAIN.to_string(),
                high: 8.9,
                low: -7.4,
                precipitation: Some(90),
            }
        );
        assert!(r.updated.len() == 5);
    }

    #[test]
    fn hourly_starts_at_the_current_hour_and_can_be_filtered() {
        let r = parse_report(london(), &serde_json::from_str(ANSWER).unwrap()).unwrap();
        assert_eq!(
            r.hours.iter().map(|h| h.hour).collect::<Vec<_>>(),
            [21, 22, 0]
        );
        assert_eq!(r.hours.iter().filter(|h| h.hour % 3 == 0).count(), 2);
    }

    #[test]
    fn an_answer_without_a_place_or_weather_is_no_answer() {
        assert_eq!(
            parse_place(&serde_json::json!({ "generationtime_ms": 0.1 })),
            None
        );
        assert_eq!(
            parse_report(london(), &serde_json::json!({ "error": true })),
            None
        );
        let hit = serde_json::json!({ "results": [{ "name": "London", "country_code": "GB", "latitude": 51.5, "longitude": -0.12 }] });
        assert_eq!(parse_place(&hit), Some(london()));
    }

    #[test]
    fn geocoding_gives_candidates_with_a_readable_label() {
        let found = serde_json::json!({ "results": [
            { "name": "London", "admin1": "England", "country": "United Kingdom", "country_code": "GB", "latitude": 51.5, "longitude": -0.12 },
            { "name": "London", "admin1": "Ontario", "country": "Canada", "country_code": "CA", "latitude": 42.98, "longitude": -81.25 }
        ] });
        let candidates = parse_candidates(&found);
        assert_eq!(candidates.len(), 2);
        assert_eq!(candidates[0].label(), "London, England, United Kingdom");
        assert_eq!(candidates[1].label(), "London, Ontario, Canada");
        assert!(parse_candidates(&serde_json::json!({})).is_empty());
    }

    #[test]
    fn degrees_round_in_either_unit() {
        assert_eq!(degrees(9.4, false), "9°");
        assert_eq!(degrees(-0.4, false), "0°");
        assert_eq!(degrees(0.0, true), "32°");
        assert_eq!(degrees(37.0, true), "99°");
    }

    #[test]
    fn unknown_codes_still_have_a_picture() {
        assert_eq!(describe(95).0, Sky::Storm);
        assert_eq!(describe(1234).0, Sky::Cloudy);
    }
    #[test]
    fn a_failure_falls_back_to_the_last_good_report() {
        let cached = Report {
            place: "千代田区".into(),
            country: "JP".into(),
            now: 10.0,
            feels: 9.0,
            sky: Sky::Clear,
            words: key::WEATHER_CLEAR.into(),
            is_day: true,
            hours: Vec::new(),
            days: Vec::new(),
            updated: "09:00".into(),
            source: WeatherSource::Yahoo,
            cached: false,
            auth_required: false,
            auth_url: String::new(),
        };
        let got = after_failure(
            "千代田区",
            WeatherSource::Yahoo,
            Trouble::AuthRequired,
            Some(cached.clone()),
        )
        .unwrap();
        assert!(got.cached && got.auth_required);
        assert_eq!(
            got.auth_url,
            "https://weather.yahoo.co.jp/weather/jp/13/4410/13101.html"
        );
        let offline = after_failure(
            "千代田区",
            WeatherSource::Yahoo,
            Trouble::Offline,
            Some(cached),
        )
        .unwrap();
        assert!(offline.cached && !offline.auth_required);
        assert_eq!(
            after_failure(
                "千代田区",
                WeatherSource::Yahoo,
                Trouble::AuthRequired,
                None
            ),
            Err(Trouble::AuthRequired)
        );
    }

    /// Network check, run by hand: `cargo test weather_for_a_big_city -- --ignored`.
    #[test]
    #[ignore]
    fn weather_for_a_big_city() {
        unsafe {
            let _ = windows::Win32::System::Com::CoInitializeEx(
                None,
                windows::Win32::System::Com::COINIT_MULTITHREADED,
            );
        }
        let r = look_up("London").unwrap();
        assert_eq!(
            (r.place.as_str(), r.country.as_str(), r.days.len()),
            ("London", "GB", DAYS)
        );
        assert_eq!(r.hours.len(), HOURS);
        assert_eq!(look_up("Qqzzxxyyvv"), Err(Trouble::NoSuchPlace));
    }
}
