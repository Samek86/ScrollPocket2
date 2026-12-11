//! The last good forecast of each saved place, on disk. A place is only a
//! file name's hash, so a town's spelling cannot escape the cache folder.
//!
//! Entries carry the time they were saved: a forecast older than a week is
//! not offered as the last good one.

use std::collections::hash_map::DefaultHasher;
use std::hash::{Hash, Hasher};
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use super::Report;

/// A saved forecast is useful for a week; older ones are not shown as the
/// last good answer.
pub const MAX_AGE_SECS: u64 = 7 * 24 * 60 * 60;

#[derive(Serialize, Deserialize)]
struct Entry {
    report: Report,
    #[serde(default)]
    saved_at: u64,
}

fn now_secs() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

/// Whether a forecast saved at `saved_at` is still worth showing at `now`.
pub fn fresh(saved_at: u64, now: u64) -> bool {
    now.saturating_sub(saved_at) <= MAX_AGE_SECS
}

pub fn file_for(place: &str) -> PathBuf {
    let mut hash = DefaultHasher::new();
    place.hash(&mut hash);
    crate::config::cache_dir()
        .join("weather")
        .join(format!("{:016x}.json", hash.finish()))
}

pub fn load_from_at(path: &Path, now: u64) -> Option<Report> {
    let entry: Option<Entry> = crate::kept::load(path);
    entry.filter(|e| fresh(e.saved_at, now)).map(|e| e.report)
}

pub fn load_from(path: &Path) -> Option<Report> {
    load_from_at(path, now_secs())
}

pub fn load(place: &str) -> Option<Report> {
    load_from(&file_for(place))
}

pub fn save_to_at(path: &Path, report: &Report, now: u64) {
    if let Some(dir) = path.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    let mut kept = report.clone();
    kept.cached = false;
    kept.auth_required = false;
    kept.auth_url.clear();
    let entry = Entry { report: kept, saved_at: now };
    if let Err(e) = crate::kept::save(path, &entry) {
        crate::log::debug(&format!("weather cache: {e}"));
    }
}

pub fn save_to(path: &Path, report: &Report) {
    save_to_at(path, report, now_secs());
}

pub fn save(place: &str, report: &Report) {
    save_to(&file_for(place), report);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::WeatherSource;
    use crate::weather::sky::Sky;

    fn report(place: &str) -> Report {
        Report {
            place: place.into(),
            country: "JP".into(),
            now: 12.0,
            feels: 11.0,
            sky: Sky::Clear,
            words: crate::i18n::key::WEATHER_CLEAR.into(),
            is_day: true,
            hours: Vec::new(),
            days: Vec::new(),
            updated: "10:00".into(),
            source: WeatherSource::Yahoo,
            cached: false,
            auth_required: false,
            auth_url: String::new(),
        }
    }

    #[test]
    fn the_last_good_report_comes_back_after_a_failure() {
        let path = std::env::temp_dir().join(format!("scrollpocket2-weather-cache-{}.json", std::process::id()));
        let mut fresh = report("千代田区");
        fresh.auth_required = true;
        fresh.auth_url = "https://login.example/".into();
        save_to(&path, &fresh);
        let loaded = load_from(&path).unwrap();
        assert_eq!(loaded.place, "千代田区");
        assert!(!loaded.cached, "the file holds the fresh report, not a stale marker");
        assert!(!loaded.auth_required && loaded.auth_url.is_empty());
        assert_eq!(load_from(Path::new("/nonexistent/weather.json")).map(|r| r.place), None);
        let _ = std::fs::remove_file(path);
    }

    #[test]
    fn a_saved_forecast_expires_after_a_week() {
        let path = std::env::temp_dir().join(format!("scrollpocket2-weather-expiry-{}.json", std::process::id()));
        save_to_at(&path, &report("大阪市北区"), 1_000);
        assert!(load_from_at(&path, 1_000 + MAX_AGE_SECS).is_some());
        assert!(load_from_at(&path, 1_000 + MAX_AGE_SECS + 1).is_none());
        assert!(fresh(0, 0));
        assert!(!fresh(0, MAX_AGE_SECS + 1));
        let _ = std::fs::remove_file(path);
    }

    #[test]
    fn cache_file_names_do_not_contain_the_place() {
        let a = file_for("大阪市北区");
        let b = file_for("大阪市北区");
        assert_eq!(a, b);
        assert!(!a.to_string_lossy().contains("大阪"));
        assert_ne!(a, file_for("京都市中京区"));
    }
}