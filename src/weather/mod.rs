//! Weather from Open-Meteo (free, no account). Asked only for places the
//! user has added; a place's name and position are all that is sent.
//!
//! The first generation's JMA and Yahoo sources, per-location source and
//! interval, location candidate search and disk cache are not carried over:
//! this uses Open-Meteo for every place, one interval for all of them, and
//! memory only. Saved places are walked with arrows instead of its tabs.
//! Hourly and five-day forecasts, several places and refresh are here.

pub mod panel;
pub mod sky;

use serde_json::Value;

use self::sky::Sky;
use crate::calendar::dates::Day;
use crate::config::TempUnit;
use crate::events::{AppEvent, EventSender};
use crate::i18n::key;
use crate::log;
use crate::net::{Net, url_encode};

/// Days shown, today first.
pub const DAYS: usize = 5;
/// Hours shown from the current one.
pub const HOURS: usize = 24;

#[derive(Clone, Debug, PartialEq)]
pub struct HourAhead {
    pub day: Day,
    /// 0..=23, in the place's own time.
    pub hour: u8,
    pub sky: Sky,
    pub temp: f32,
    pub precipitation: Option<u8>,
    /// Metres per second.
    pub wind: f32,
    pub is_day: bool,
}

impl HourAhead {
    /// "14:00".
    pub fn time(&self) -> String {
        format!("{:02}:00", self.hour)
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct DayAhead {
    pub day: Day,
    pub sky: Sky,
    pub high: f32,
    pub low: f32,
    pub precipitation: Option<u8>,
}

/// Temperatures are in °C.
#[derive(Clone, Debug, PartialEq)]
pub struct Report {
    /// The place's own name, as the service spells it.
    pub place: String,
    /// Its country's two letters.
    pub country: String,
    pub now: f32,
    pub feels: f32,
    pub sky: Sky,
    /// An i18n key for the WMO weather code's words.
    pub words: &'static str,
    pub is_day: bool,
    /// The current hour, then the next `HOURS - 1`.
    pub hours: Vec<HourAhead>,
    /// Today, then the next `DAYS - 1`.
    pub days: Vec<DayAhead>,
    /// Local time the answer arrived, "21:04".
    pub updated: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Trouble {
    NoSuchPlace,
    Offline,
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

/// "12°", in the user's unit.
pub fn degrees(celsius: f32, fahrenheit: bool) -> String {
    let t = if fahrenheit { celsius * 9.0 / 5.0 + 32.0 } else { celsius };
    // Never "-0°".
    format!("{}°", t.round() as i32)
}

/// "12°C": for the one that stands alone.
pub fn degrees_unit(celsius: f32, fahrenheit: bool) -> String {
    format!("{}{}", degrees(celsius, fahrenheit), if fahrenheit { 'F' } else { 'C' })
}

/// Where people read temperatures in °F.
const FAHRENHEIT: [&str; 12] = ["US", "PR", "GU", "VI", "AS", "MP", "BS", "KY", "LR", "PW", "FM", "MH"];

/// Whether to show °F: as chosen, or as they do in the place's country.
/// (Windows' region says little: many keep it American elsewhere.)
pub fn fahrenheit(unit: TempUnit, country: &str) -> bool {
    match unit {
        TempUnit::Celsius => false,
        TempUnit::Fahrenheit => true,
        TempUnit::Auto => FAHRENHEIT.contains(&country),
    }
}

#[derive(Clone, Debug, PartialEq)]
struct Place {
    name: String,
    country: String,
    at: (f64, f64),
}

/// The best match.
fn parse_place(v: &Value) -> Option<Place> {
    let hit = v.get("results")?.get(0)?;
    let text = |key| hit.get(key).and_then(Value::as_str).unwrap_or_default().to_string();
    Some(Place {
        name: hit.get("name")?.as_str()?.to_string(),
        country: text("country_code"),
        at: (hit.get("latitude")?.as_f64()?, hit.get("longitude")?.as_f64()?),
    })
}

/// "2026-12-07"
fn parse_day(s: &str) -> Option<Day> {
    let mut it = s.split('-');
    let day = Day { year: it.next()?.parse().ok()?, month: it.next()?.parse().ok()?, day: it.next()?.parse().ok()? };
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
            Some(DayAhead {
                day: parse_day(dates[i].as_str()?)?,
                sky: describe(codes.get(i)?.as_i64()?).0,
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
            let winds = col("wind_speed_10m");
            let daylight = col("is_day");
            let hours: Vec<HourAhead> = (0..times.len())
                .filter_map(|i| {
                    let (day, hour) = parse_hour(times[i].as_str()?)?;
                    if current_hour.is_some_and(|now| (day, hour) < now) {
                        return None;
                    }
                    Some(HourAhead {
                        day,
                        hour,
                        sky: describe(codes.get(i)?.as_i64()?).0,
                        temp: temps.get(i)?.as_f64()? as f32,
                        precipitation: rain
                            .and_then(|r| r.get(i))
                            .and_then(Value::as_u64)
                            .map(|n| n.min(100) as u8),
                        wind: winds.and_then(|w| w.get(i)).and_then(Value::as_f64).unwrap_or(0.0) as f32,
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
        words,
        is_day,
        hours,
        days,
        updated: chrono::Local::now().format("%H:%M").to_string(),
    })
}

fn look_up(asked: &str) -> windows::core::Result<Result<Report, Trouble>> {
    let net = Net::new()?;
    let find = format!(
        "https://geocoding-api.open-meteo.com/v1/search?name={}&count=1&language=en&format=json",
        url_encode(asked)
    );
    let Some(found) = net.json(&find)? else { return Ok(Err(Trouble::Offline)) };
    let Some(place) = parse_place(&found) else { return Ok(Err(Trouble::NoSuchPlace)) };
    let (lat, lon) = place.at;
    let url = format!(
        "https://api.open-meteo.com/v1/forecast?latitude={lat:.2}&longitude={lon:.2}\
         &current=temperature_2m,apparent_temperature,weather_code,is_day\
         &hourly=temperature_2m,precipitation_probability,weather_code,is_day,wind_speed_10m\
         &daily=weather_code,temperature_2m_max,temperature_2m_min,precipitation_probability_max\
         &timezone=auto&forecast_days={DAYS}"
    );
    Ok(net.json(&url)?.and_then(|v| parse_report(place, &v)).ok_or(Trouble::Offline))
}

/// Asks in the background; `AppEvent::Weather` brings the answer.
pub fn fetch(place: String, tx: EventSender) {
    crate::net::spawn("weather", move || {
        let answer = look_up(&place).unwrap_or_else(|e| {
            log::debug(&format!("weather failed: {:#010x}", e.code().0));
            Err(Trouble::Offline)
        });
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
        Place { name: "London".into(), country: "GB".into(), at: (51.5, -0.12) }
    }

    #[test]
    fn the_unit_is_the_places_own_unless_chosen() {
        assert!(!fahrenheit(TempUnit::Auto, "IN") && fahrenheit(TempUnit::Auto, "US") && !fahrenheit(TempUnit::Auto, ""));
        assert!(fahrenheit(TempUnit::Fahrenheit, "IN") && !fahrenheit(TempUnit::Celsius, "US"));
        assert_eq!((degrees_unit(19.4, false), degrees_unit(19.4, true)), ("19°C".into(), "67°F".into()));
    }

    #[test]
    fn reads_the_services_answer() {
        let r = parse_report(london(), &serde_json::from_str(ANSWER).unwrap()).unwrap();
        assert_eq!((r.place.as_str(), r.country.as_str()), ("London", "GB"));
        assert_eq!((r.now, r.feels, r.words, r.is_day), (9.0, 7.1, key::WEATHER_CLOUDY, false));
        assert_eq!(
            r.hours[0],
            HourAhead {
                day: Day { year: 2026, month: 12, day: 6 },
                hour: 21,
                sky: Sky::Cloudy,
                temp: 9.0,
                precipitation: Some(10),
                wind: 3.2,
                is_day: false,
            }
        );
        assert_eq!(
            r.days[1],
            DayAhead {
                day: Day { year: 2026, month: 12, day: 7 },
                sky: Sky::Rain,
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
        assert_eq!(r.hours.iter().map(|h| h.hour).collect::<Vec<_>>(), [21, 22, 0]);
        assert_eq!(r.hours.iter().filter(|h| h.hour % 3 == 0).count(), 2);
    }

    #[test]
    fn an_answer_without_a_place_or_weather_is_no_answer() {
        assert_eq!(parse_place(&serde_json::json!({ "generationtime_ms": 0.1 })), None);
        assert_eq!(parse_report(london(), &serde_json::json!({ "error": true })), None);
        let hit = serde_json::json!({ "results": [{ "name": "London", "country_code": "GB", "latitude": 51.5, "longitude": -0.12 }] });
        assert_eq!(parse_place(&hit), Some(london()));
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
        let r = look_up("London").unwrap().unwrap();
        assert_eq!((r.place.as_str(), r.country.as_str(), r.days.len()), ("London", "GB", DAYS));
        assert_eq!(r.hours.len(), HOURS);
        assert_eq!(look_up("Qqzzxxyyvv").unwrap(), Err(Trouble::NoSuchPlace));
    }
}