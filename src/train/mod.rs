//! Train running information from the operators' public pages/JSON, fetched
//! directly (no WebView). JR西日本's 近畿 area and 阪急's three lines.

pub mod panel;

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::calendar::dates::Day;
use crate::config::{TrainCfg, TrainSource};
use crate::events::{AppEvent, EventSender};
use crate::net::{Expect, FetchError, Net};

pub const JR_PAGE: &str = "https://trafficinfo.westjr.co.jp/kinki.html";
pub const JR_JSON: &str = "https://trafficinfo.westjr.co.jp/api/v1/trafficinfo.json";
pub const HANKYU_PAGE: &str = "https://www.hankyu.co.jp/railinfo/";
pub const HANKYU_INCLUDE: &str = "https://www.hankyu.co.jp/railinfo/include/page_railinfo.html";

/// The first generation's order for the 近畿 lines.
pub const JR_LINES: [&str; 31] = [
    "北陸線",
    "琵琶湖線",
    "ＪＲ京都線",
    "ＪＲ神戸線",
    "山陽線",
    "赤穂線",
    "和田岬線",
    "湖西線",
    "草津線",
    "奈良線",
    "嵯峨野線",
    "おおさか東線",
    "ＪＲ宝塚線",
    "ＪＲ東西線",
    "学研都市線",
    "加古川線",
    "姫新線",
    "大阪環状線",
    "ＪＲゆめ咲線",
    "大和路線",
    "阪和線",
    "関西空港線",
    "羽衣線",
    "和歌山線",
    "万葉まほろば線",
    "関西線",
    "きのくに線",
    "紀勢線（和歌山市方面）",
    "山陰線",
    "福知山線",
    "播但線",
];
pub const HANKYU_LINES: [&str; 3] = ["神戸線", "宝塚線", "京都線"];

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Category {
    Normal,
    Delay,
    Suspended,
    Notice,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct LineStatus {
    pub line: String,
    /// What the operator says, in its own words; empty for a normal line.
    pub status: String,
    pub detail: String,
    pub category: Category,
    pub normal: bool,
    pub sort: usize,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct TrainReport {
    pub source: TrainSource,
    pub source_name: String,
    pub source_url: String,
    /// Local time the answer arrived, "21:04".
    pub updated: String,
    /// What the page itself says, when it says anything.
    #[serde(default)]
    pub page_updated: String,
    /// JR West's official route map for the selected lines; empty for 阪急.
    #[serde(default)]
    pub image_url: String,
    pub lines: Vec<LineStatus>,
    #[serde(default)]
    pub cached: bool,
    #[serde(default)]
    pub auth_required: bool,
    #[serde(default)]
    pub auth_url: String,
}

impl TrainReport {
    pub fn abnormal(&self) -> usize {
        self.lines.iter().filter(|l| !l.normal).count()
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TrainTrouble {
    Offline,
    AuthRequired,
}

fn now_text() -> String {
    chrono::Local::now().format("%H:%M").to_string()
}

fn today() -> Day {
    use chrono::Datelike;
    let now = chrono::Utc::now().with_timezone(&chrono_tz::Asia::Tokyo);
    Day { year: now.year(), month: now.month() as u8, day: now.day() as u8 }
}

fn absence_only(text: &str) -> bool {
    let has_absence = text.contains("情報なし")
        || text.contains("ありません")
        || text.contains("ございません")
        || text.contains("平常運転です");
    if !has_absence {
        return false;
    }
    let mut stripped = text.to_string();
    for phrase in [
        "遅延情報なし",
        "遅れの情報はありません",
        "遅延はありません",
        "遅れはありません",
        "遅れはございません",
        "遅延はございません",
        "お知らせはありません",
        "お知らせはございません",
        "運行情報はありません",
        "平常運転または遅延情報なし",
        "平常運転です",
    ] {
        stripped = stripped.replace(phrase, "");
    }
    !["見合わせ", "運休", "取り止め", "遅れ", "遅延", "ダイヤ乱れ"]
        .iter()
        .any(|w| stripped.contains(w))
}

pub fn classify(text: &str) -> Category {
    if absence_only(text) {
        return Category::Normal;
    }
    if ["運転見合わせ", "見合わせ", "運休", "取り止め"].iter().any(|w| text.contains(w)) {
        return Category::Suspended;
    }
    if ["遅れ", "遅延", "ダイヤ乱れ"].iter().any(|w| text.contains(w)) {
        return Category::Delay;
    }
    if ["お知らせ", "振替", "運転変更", "運転再開"].iter().any(|w| text.contains(w)) {
        return Category::Notice;
    }
    if ["平常", "通常", "情報はありません"].iter().any(|w| text.contains(w)) {
        return Category::Normal;
    }
    Category::Notice
}

fn short(text: &str, max: usize) -> String {
    let text = text.trim();
    if text.chars().count() <= max {
        text.to_string()
    } else {
        text.chars().take(max).collect::<String>() + "..."
    }
}

fn line_status(line: &str, status: String, detail: String, sort: usize) -> LineStatus {
    if status.trim().is_empty() && detail.trim().is_empty() {
        return normal_line(line, sort);
    }
    let category = classify(&format!("{status} {detail}"));
    LineStatus { line: line.to_string(), status, detail, category, normal: category == Category::Normal, sort }
}

fn normal_line(line: &str, sort: usize) -> LineStatus {
    LineStatus {
        line: line.to_string(),
        status: String::new(),
        detail: String::new(),
        category: Category::Normal,
        normal: true,
        sort,
    }
}

fn worse(a: Category, b: Category) -> Category {
    use Category::*;
    match (a, b) {
        (Suspended, _) | (_, Suspended) => Suspended,
        (Delay, _) | (_, Delay) => Delay,
        (Notice, _) | (_, Notice) => Notice,
        _ => Normal,
    }
}

const JR_AREA_ID: i64 = 2;
const JR_DEFAULT_PLACE: i64 = 1;
const JR_IMAGE_BASE: &str = "https://trafficinfo.westjr.co.jp";

/// The place whose route map belongs to the selected JR lines. A line that
/// is in several places counts for the first of them; lines in different
/// places, or none that is known, mean the whole 近畿 map (place 1).
fn jr_place_for(root: &Value, selected: &[String]) -> i64 {
    let area = root
        .get("masterData")
        .and_then(|m| m.get("areas"))
        .and_then(Value::as_array)
        .and_then(|areas| areas.iter().find(|a| a.get("id").and_then(Value::as_i64) == Some(JR_AREA_ID)));
    let Some(area) = area else {
        return JR_DEFAULT_PLACE;
    };
    let places = area.get("places").and_then(Value::as_array);
    let mut found: Option<i64> = None;
    for name in selected {
        let place = places
            .into_iter()
            .flatten()
            .find(|place| {
                place
                    .get("lines")
                    .and_then(Value::as_array)
                    .into_iter()
                    .flatten()
                    .any(|line| line.get("name").and_then(Value::as_str) == Some(name.as_str()))
            });
        let Some(id) = place.and_then(|place| place.get("id").and_then(Value::as_i64)) else {
            continue;
        };
        if found.is_some_and(|other| other != id) {
            return JR_DEFAULT_PLACE;
        }
        found = Some(id);
    }
    found.unwrap_or(JR_DEFAULT_PLACE)
}

fn absolute_jr_url(url: &str) -> String {
    let url = url.trim();
    if url.starts_with("https://") || url.starts_with("http://") {
        return url.to_string();
    }
    if let Some(rest) = url.strip_prefix("//") {
        return format!("https://{rest}");
    }
    if url.starts_with('/') {
        format!("{JR_IMAGE_BASE}{url}")
    } else {
        format!("{JR_IMAGE_BASE}/{url}")
    }
}

/// The route map of `place_id` in one day's traffic info. `detail` is the
/// full map; `overview` is the smaller one some days only have.
fn route_map_url(day: &Value, place_id: i64) -> String {
    let place = day
        .get("placeTrafficInfos")
        .and_then(Value::as_array)
        .and_then(|places| places.iter().find(|p| p.get("id").and_then(Value::as_i64) == Some(place_id)));
    let Some(urls) = place.and_then(|place| place.get("routeMapUrl")) else {
        return String::new();
    };
    let url = urls
        .get("detail")
        .and_then(Value::as_str)
        .filter(|url| !url.trim().is_empty())
        .or_else(|| urls.get("overview").and_then(Value::as_str))
        .unwrap_or_default();
    if url.trim().is_empty() {
        String::new()
    } else {
        absolute_jr_url(url)
    }
}

/// Reads the public trafficinfo.json behind the 近畿 page.
pub fn parse_jr(root: &Value, today: Day, updated: &str, selected_jr: &[String]) -> Option<TrainReport> {
    let areas = root.get("areaTrafficInfos")?.as_array()?;
    let area = areas.iter().find(|a| a.get("id").and_then(Value::as_i64) == Some(2))?;
    let daily = area.get("dailyData")?.as_array()?;
    let today_text = format!("{:04}-{:02}-{:02}", today.year, today.month, today.day);
    let day = daily
        .iter()
        .find(|d| d.get("date").and_then(Value::as_str) == Some(today_text.as_str()))
        .or_else(|| daily.first())?;
    let image_url = route_map_url(day, jr_place_for(root, selected_jr));
    let mut found: Vec<LineStatus> = Vec::new();
    for place in day.get("placeTrafficInfos")?.as_array()? {
        for line in place
            .get("conventionalLineTrafficInfos")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
        {
            let Some(name) = line.get("lineName").and_then(Value::as_str) else {
                continue;
            };
            let mut status = line.get("conditionName").and_then(Value::as_str).unwrap_or_default().to_string();
            let mut detail = String::new();
            if let Some(d) = line
                .get("conventionalLineTrafficInfoDetails")
                .and_then(Value::as_array)
                .and_then(|a| a.first())
            {
                if status.is_empty() {
                    status = d.get("conditionName").and_then(Value::as_str).unwrap_or_default().to_string();
                }
                let title = d
                    .get("versionDetail")
                    .and_then(Value::as_array)
                    .and_then(|a| a.first())
                    .and_then(|v| v.get("title"))
                    .and_then(Value::as_str)
                    .unwrap_or_default();
                let cause = d.get("cause").and_then(Value::as_str).unwrap_or_default();
                detail = short(if title.is_empty() { cause } else { title }, 180);
            }
            let candidate = line_status(name, status, detail, 0);
            if let Some(existing) = found.iter_mut().find(|l| l.line == *name) {
                if worse(candidate.category, existing.category) == candidate.category && candidate.category != existing.category {
                    *existing = candidate;
                }
            } else {
                found.push(candidate);
            }
        }
    }
    let mut lines = Vec::new();
    for (sort, name) in JR_LINES.iter().enumerate() {
        let mut line = found
            .iter()
            .find(|l| l.line == *name)
            .cloned()
            .unwrap_or_else(|| normal_line(name, sort));
        line.sort = sort;
        lines.push(line);
    }
    let page_updated = root
        .get("createdAt")
        .and_then(Value::as_str)
        .and_then(|t| t.get(11..16))
        .unwrap_or_default()
        .to_string();
    Some(TrainReport {
        source: TrainSource::Jr,
        source_name: "JR西日本公式".into(),
        source_url: JR_PAGE.into(),
        updated: updated.to_string(),
        page_updated,
        image_url,
        lines,
        cached: false,
        auth_required: false,
        auth_url: String::new(),
    })
}

fn first_tag<'a>(html_text: &'a str, tag: &str) -> Option<(&'a str, String)> {
    let start = html_text.find(&format!("<{tag}"))?;
    let tail = &html_text[start..];
    let end = tail.find('>')?;
    let attrs = tail[1 + tag.len()..end].to_string();
    let close = format!("</{tag}");
    let stop = tail[end + 1..].find(&close)? + end + 1;
    Some((&tail[..stop], attrs))
}

fn blocks_with_class<'a>(html_text: &'a str, tag: &str, class: &str) -> Vec<&'a str> {
    let mut out = Vec::new();
    let mut rest = html_text;
    let open = format!("<{tag}");
    while let Some(i) = rest.find(&open) {
        let tail = &rest[i..];
        let Some(end) = tail.find('>') else {
            break;
        };
        let attrs = &tail[..end];
        let has = crate::html::attr(attrs, "class")
            .is_some_and(|c| c.split_whitespace().any(|part| part == class));
        if has {
            if let Some(block) = crate::html::element(tail, tag, "class", class) {
                out.push(block);
                rest = &tail[block.len()..];
                continue;
            }
        }
        rest = &tail[end + 1..];
    }
    out
}

fn hankyu_category(text: &str, class: &str) -> Category {
    if class.contains("miawase") || text.contains("見合わせ") || text.contains("運休") {
        return Category::Suspended;
    }
    if class.contains("chien") || text.contains("遅延") || (text.contains("遅れ") && !text.contains("ございません")) {
        return Category::Delay;
    }
    if text.contains("平常") || text.contains("通常") || text.trim().is_empty() {
        return Category::Normal;
    }
    Category::Notice
}

/// UTF-8 that was decoded as Windows-1252 or Latin-1, put back when the
/// result is valid UTF-8 and contains Japanese. Anything else is returned
/// unchanged, including real Japanese and ASCII.
///
/// Windows-1252's printable bytes in 0x80–0x9F (ž, ˆ, š, …) map to the
/// same bytes as Latin-1's C1 controls, so both mis-decodes repair.
fn repair_mojibake(text: &str) -> std::borrow::Cow<'_, str> {
    use std::borrow::Cow;
    let Some(repaired) = mojibake_as_utf8(text) else {
        return Cow::Borrowed(text);
    };
    Cow::Owned(repaired)
}

fn mojibake_as_utf8(text: &str) -> Option<String> {
    if text.is_empty() {
        return None;
    }
    let mut bytes = Vec::with_capacity(text.len());
    for c in text.chars() {
        bytes.push(western_byte(c)?);
    }
    let repaired = std::str::from_utf8(&bytes).ok()?;
    if repaired == text || !contains_japanese(repaired) {
        return None;
    }
    Some(repaired.to_string())
}

/// The byte a Windows-1252 or Latin-1 decode would have produced `c` from.
fn western_byte(c: char) -> Option<u8> {
    let n = u32::from(c);
    if n <= 0xFF {
        return Some(n as u8);
    }
    Some(match c {
        '\u{20AC}' => 0x80, // €
        '\u{201A}' => 0x82, // ‚
        '\u{0192}' => 0x83, // ƒ
        '\u{201E}' => 0x84, // „
        '\u{2026}' => 0x85, // …
        '\u{2020}' => 0x86, // †
        '\u{2021}' => 0x87, // ‡
        '\u{02C6}' => 0x88, // ˆ
        '\u{2030}' => 0x89, // ‰
        '\u{0160}' => 0x8A, // Š
        '\u{2039}' => 0x8B, // ‹
        '\u{0152}' => 0x8C, // Œ
        '\u{017D}' => 0x8E, // Ž
        '\u{2018}' => 0x91, // ‘
        '\u{2019}' => 0x92, // ’
        '\u{201C}' => 0x93, // “
        '\u{201D}' => 0x94, // ”
        '\u{2022}' => 0x95, // •
        '\u{2013}' => 0x96, // –
        '\u{2014}' => 0x97, // —
        '\u{02DC}' => 0x98, // ˜
        '\u{2122}' => 0x99, // ™
        '\u{0161}' => 0x9A, // š
        '\u{203A}' => 0x9B, // ›
        '\u{0153}' => 0x9C, // œ
        '\u{017E}' => 0x9E, // ž
        '\u{0178}' => 0x9F, // Ÿ
        _ => return None,
    })
}

fn contains_japanese(text: &str) -> bool {
    text.chars().any(|c| {
        matches!(
            c,
            '\u{3040}'..='\u{30FF}'
                | '\u{31F0}'..='\u{31FF}'
                | '\u{3400}'..='\u{4DBF}'
                | '\u{4E00}'..='\u{9FFF}'
                | '\u{F900}'..='\u{FAFF}'
                | '\u{FF01}'..='\u{FF60}'
                | '\u{FF66}'..='\u{FF9D}'
        )
    })
}

fn repair_in_place(slot: &mut String) {
    if let std::borrow::Cow::Owned(fixed) = repair_mojibake(slot) {
        *slot = fixed;
    }
}

fn repair_report(report: &mut TrainReport) {
    repair_in_place(&mut report.source_name);
    for line in &mut report.lines {
        repair_in_place(&mut line.line);
        repair_in_place(&mut line.status);
        repair_in_place(&mut line.detail);
    }
    let mut kept = Vec::with_capacity(report.lines.len());
    for line in std::mem::take(&mut report.lines) {
        if let Some(existing) = kept.iter_mut().find(|other: &&mut LineStatus| other.line == line.line) {
            if line.category != existing.category && worse(line.category, existing.category) == line.category {
                let sort = existing.sort;
                *existing = line;
                existing.sort = sort;
            }
        } else {
            kept.push(line);
        }
    }
    report.lines = kept;
}

/// Reads the include file that the 阪急 page itself loads.
pub fn parse_hankyu(html_text: &str, updated: &str) -> Option<TrainReport> {
    // The whole page, when it was read as Latin-1 / Windows-1252. Field
    // repair below still runs: a page that also contains a real Japanese
    // character cannot be repaired in one piece.
    let html_text = repair_mojibake(html_text);
    let html_text = html_text.as_ref();
    let mut lines = Vec::new();
    for (sort, card) in blocks_with_class(html_text, "div", "sec02_inner_cnt_line").into_iter().enumerate() {
        let name = first_tag(card, "h3")
            .map(|(h, _)| crate::html::text(h))
            .unwrap_or_default();
        let name = repair_mojibake(name.trim()).into_owned();
        if name.is_empty() {
            continue;
        }
        let Some((p, attrs)) = first_tag(card, "p") else {
            continue;
        };
        let status = repair_mojibake(&crate::html::text(p)).into_owned();
        let class = crate::html::attr(&attrs, "class").unwrap_or_default();
        let category = hankyu_category(&status, &class);
        lines.push(LineStatus {
            line: name,
            status: if category == Category::Normal { String::new() } else { status },
            detail: String::new(),
            category,
            normal: category == Category::Normal,
            sort,
        });
    }
    if lines.is_empty() {
        return None;
    }
    // Notices below the line cards. One that names a line belongs to it.
    let mut shared = Vec::new();
    for block in blocks_with_class(html_text, "div", "sec03_inner_cnt") {
        let text = repair_mojibake(&crate::html::text(block)).into_owned();
        if text.is_empty() || text.contains("遅れはございません") || text.contains("遅延はございません") {
            continue;
        }
        let mut used = false;
        for line in lines.iter_mut().filter(|l| !l.normal) {
            if !line.line.is_empty() && text.contains(&line.line) {
                line.detail = short(&text, 220);
                used = true;
            }
        }
        if !used {
            shared.push(text);
        }
    }
    if !shared.is_empty() {
        let shared = short(&shared.join(" / "), 220);
        for line in lines.iter_mut().filter(|l| !l.normal && l.detail.is_empty()) {
            line.detail = shared.clone();
        }
    }
    Some(TrainReport {
        source: TrainSource::Hankyu,
        source_name: "阪急電鉄公式".into(),
        source_url: HANKYU_PAGE.into(),
        updated: updated.to_string(),
        page_updated: String::new(),
        image_url: String::new(),
        lines,
        cached: false,
        auth_required: false,
        auth_url: String::new(),
    })
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct TrainCache {
    #[serde(default)]
    pub jr: Option<TrainReport>,
    #[serde(default)]
    pub hankyu: Option<TrainReport>,
}

impl TrainCache {
    pub fn get(&self, source: TrainSource) -> Option<&TrainReport> {
        match source {
            TrainSource::Jr => self.jr.as_ref(),
            TrainSource::Hankyu => self.hankyu.as_ref(),
        }
    }

    pub fn set(&mut self, report: TrainReport) {
        match report.source {
            TrainSource::Jr => self.jr = Some(report),
            TrainSource::Hankyu => self.hankyu = Some(report),
        }
    }
}

pub fn cache_file() -> std::path::PathBuf {
    crate::config::cache_dir().join("train.json")
}

pub fn load_cache_from(path: &std::path::Path) -> TrainCache {
    let mut cache: TrainCache = crate::kept::load(path);
    // Names fetched before the charset fix may already be Latin-1 mojibake.
    for report in [&mut cache.jr, &mut cache.hankyu].into_iter().flatten() {
        repair_report(report);
    }
    cache
}

pub fn load_cache() -> TrainCache {
    load_cache_from(&cache_file())
}

pub fn save_cache_to(path: &std::path::Path, cache: &TrainCache) {
    let mut clean = cache.clone();
    for report in [&mut clean.jr, &mut clean.hankyu].into_iter().flatten() {
        report.cached = false;
        report.auth_required = false;
        report.auth_url.clear();
    }
    if let Err(e) = crate::kept::save(path, &clean) {
        crate::log::debug(&format!("train cache: {e}"));
    }
}

pub fn save_cache(cache: &TrainCache) {
    save_cache_to(&cache_file(), cache);
}

/// Where the route map of `url` is kept. The file name is the URL's hash, so
/// a new map is a new file and an old one is still there offline.
pub fn official_image_file(url: &str) -> std::path::PathBuf {
    use std::collections::hash_map::DefaultHasher;
    use std::hash::{Hash, Hasher};
    let mut hash = DefaultHasher::new();
    url.hash(&mut hash);
    crate::config::cache_dir()
        .join("train")
        .join(format!("official-{:016x}.img", hash.finish()))
}

fn is_supported_image(bytes: &[u8]) -> bool {
    bytes.starts_with(b"GIF87a")
        || bytes.starts_with(b"GIF89a")
        || bytes.starts_with(b"\x89PNG\r\n\x1a\n")
        || bytes.starts_with(b"\xFF\xD8\xFF")
}

/// The cached bytes of `url`, when it was fetched whole and is a picture.
pub fn cached_official_image(url: &str) -> Option<Vec<u8>> {
    if url.is_empty() {
        return None;
    }
    let bytes = std::fs::read(official_image_file(url)).ok()?;
    is_supported_image(&bytes).then_some(bytes)
}

/// Fetches the route map once per URL. Failure leaves any older file alone,
/// so the panel can keep showing it offline.
fn cache_official_image(net: &Net, url: &str) {
    if url.is_empty() || cached_official_image(url).is_some() {
        return;
    }
    let bytes = match net.fetch_bytes(url, "westjr.co.jp") {
        Ok(bytes) => bytes,
        Err(e) => {
            crate::log::debug(&format!("train route map failed: {e:?}"));
            return;
        }
    };
    if !is_supported_image(&bytes) {
        crate::log::debug("train route map was not a GIF, PNG or JPEG");
        return;
    }
    let path = official_image_file(url);
    if let Some(dir) = path.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    if let Err(e) = crate::kept::write(&path, bytes) {
        crate::log::debug(&format!("train route map cache: {e}"));
    }
}

fn fetch_one(source: TrainSource, selected_jr: &[String]) -> Result<TrainReport, TrainTrouble> {
    let net = Net::new().map_err(|_| TrainTrouble::Offline)?;
    match source {
        TrainSource::Jr => {
            let answer = net
                .fetch(JR_JSON, "westjr.co.jp", Expect::Json)
                .map_err(|e| match e {
                    FetchError::Auth { .. } => TrainTrouble::AuthRequired,
                    _ => TrainTrouble::Offline,
                })?;
            let value: Value = serde_json::from_str(&answer.body).map_err(|_| TrainTrouble::Offline)?;
            let report = parse_jr(&value, today(), &now_text(), selected_jr).ok_or(TrainTrouble::Offline)?;
            cache_official_image(&net, &report.image_url);
            Ok(report)
        }
        TrainSource::Hankyu => {
            // Bytes, then our own decode. ReadAsStringAsync follows the
            // Content-Type charset, and this include is `text/html` with
            // none, so that path reads the UTF-8 body as Latin-1.
            let answer = net
                .fetch_text_decoded(
                    HANKYU_INCLUDE,
                    "hankyu.co.jp",
                    Expect::Html(&["sec02_inner_cnt_line", "railinfo"]),
                )
                .map_err(|e| match e {
                    FetchError::Auth { .. } => TrainTrouble::AuthRequired,
                    _ => TrainTrouble::Offline,
                })?;
            parse_hankyu(&answer.body, &now_text()).ok_or(TrainTrouble::Offline)
        }
    }
}

pub fn after_failure(source: TrainSource, trouble: TrainTrouble, cached: Option<TrainReport>) -> Result<TrainReport, TrainTrouble> {
    match cached {
        Some(mut report) => {
            report.cached = true;
            if trouble == TrainTrouble::AuthRequired {
                report.auth_required = true;
                report.auth_url = source_url(source).to_string();
            }
            Ok(report)
        }
        None => Err(trouble),
    }
}

pub fn source_url(source: TrainSource) -> &'static str {
    match source {
        TrainSource::Jr => JR_PAGE,
        TrainSource::Hankyu => HANKYU_PAGE,
    }
}

pub fn source_label(source: TrainSource) -> &'static str {
    match source {
        TrainSource::Jr => "JR西日本",
        TrainSource::Hankyu => "阪急電鉄",
    }
}
/// One line in the subtab strip, with the operator it belongs to.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LineEntry {
    pub source: TrainSource,
    pub line: String,
}

impl LineEntry {
    pub fn parse(text: &str, plain_source: TrainSource) -> Option<Self> {
        parse_line_entry(text, plain_source)
    }

    /// The config spelling: `jr:<name>` or `hankyu:<name>`.
    pub fn prefixed(&self) -> String {
        format!("{}:{}", self.source.name(), self.line)
    }
}

/// Reads one `train.lines` entry. Plain names belong to `plain_source`, the
/// operator chosen in the file; a prefix naming an unknown operator is
/// ignored rather than shown under the wrong operator. A name saved while
/// the 阪急 list was mojibake is put back, so the selection follows the
/// repaired line.
pub fn parse_line_entry(text: &str, plain_source: TrainSource) -> Option<LineEntry> {
    let text = text.trim();
    if text.is_empty() {
        return None;
    }
    let (source, line) = match text.split_once(':') {
        Some((operator, line)) => {
            let source = match operator {
                "jr" => TrainSource::Jr,
                "hankyu" => TrainSource::Hankyu,
                _ => return None,
            };
            (source, line.trim())
        }
        None => (plain_source, text),
    };
    let line = repair_mojibake(line).into_owned();
    if line.is_empty() {
        return None;
    }
    Some(LineEntry { source, line })
}

/// Entries in config form, with plain names moved under `source`. Unknown
/// operators are dropped. The same line after mojibake repair is kept once.
pub fn migrate_lines(lines: &[String], source: TrainSource) -> Vec<String> {
    unique_entries(lines, source)
        .into_iter()
        .map(|entry| entry.prefixed())
        .collect()
}

/// The designated lines of a config, plain names read under its operator.
pub fn line_entries(cfg: &TrainCfg) -> Vec<LineEntry> {
    unique_entries(&cfg.lines, cfg.source)
}

fn unique_entries(lines: &[String], plain_source: TrainSource) -> Vec<LineEntry> {
    let mut out = Vec::new();
    for entry in lines.iter().filter_map(|entry| parse_line_entry(entry, plain_source)) {
        if !out.contains(&entry) {
            out.push(entry);
        }
    }
    out
}

/// Fetches both operators in one background job, so their cache writes cannot
/// race. An answer is sent for each. `selected_jr` picks the route map.
pub fn fetch_all(tx: EventSender, selected_jr: Vec<String>) {
    crate::net::spawn("train", move || {
        let mut cache = load_cache();
        for source in [TrainSource::Jr, TrainSource::Hankyu] {
            let answer = match fetch_one(source, &selected_jr) {
                Ok(report) => {
                    cache.set(report.clone());
                    save_cache(&cache);
                    Ok(report)
                }
                Err(trouble) => {
                    crate::log::debug(&format!("train {source:?} failed: {trouble:?}"));
                    after_failure(source, trouble, cache.get(source).cloned())
                }
            };
            tx.send(AppEvent::Train { source, answer });
        }
    });
}

#[derive(Debug, Deserialize)]
struct LegacyTrainSetting {
    #[serde(rename = "TrainInfoTabs", default)]
    tabs: Vec<LegacyTrainTab>,
}

#[derive(Debug, Deserialize)]
struct LegacyTrainTab {
    #[serde(rename = "SourceKind", default)]
    source_kind: String,
    #[serde(rename = "LineNameFilters", default)]
    line_name_filters: Vec<String>,
}

/// The first tab of the first generation's `Config/TrainInfoSetting.yaml`, if
/// one was imported. The new tab can then start with the same operator/lines.
pub fn legacy_settings_from(text: &str) -> Option<(TrainSource, Vec<String>)> {
    let setting: LegacyTrainSetting = serde_yaml::from_str(text).ok()?;
    let tab = setting.tabs.first()?;
    let source = if tab.source_kind.eq_ignore_ascii_case("Hankyu") {
        TrainSource::Hankyu
    } else {
        TrainSource::Jr
    };
    let lines = tab
        .line_name_filters
        .iter()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .collect();
    Some((source, lines))
}

pub fn legacy_settings() -> Option<(TrainSource, Vec<String>)> {
    let path = crate::config::data_dir().join("Config").join("TrainInfoSetting.yaml");
    legacy_settings_from(&std::fs::read_to_string(path).ok()?)
}

/// Config with plain line names moved under its operator, and with a
/// first-generation file only filling in a tab that is still at its defaults.
pub fn effective_config(cfg: &TrainCfg) -> TrainCfg {
    let mut out = cfg.clone();
    if !out.present
        && out.source == TrainSource::Jr
        && out.lines.is_empty()
        && let Some((source, lines)) = legacy_settings()
    {
        out.source = source;
        out.lines = lines;
    }
    out.lines = migrate_lines(&out.lines, out.source);
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::i18n::key;

    const JR: &str = include_str!("fixtures/jr_trafficinfo.json");
    const HANKYU: &str = include_str!("fixtures/hankyu_railinfo.html");

    fn today() -> Day {
        Day { year: 2026, month: 12, day: 11 }
    }

    #[test]
    fn reads_the_jr_west_kinki_json() {
        let report = parse_jr(&serde_json::from_str(JR).unwrap(), today(), "22:45", &[]).unwrap();
        assert_eq!(report.source, TrainSource::Jr);
        assert_eq!(report.lines.len(), JR_LINES.len());
        let sanin = report.lines.iter().find(|l| l.line == "山陰線").unwrap();
        assert_eq!(sanin.category, Category::Delay);
        assert!(!sanin.normal);
        assert!(sanin.detail.contains("動物"));
        assert!(report.lines.iter().any(|l| l.line == "ＪＲ京都線" && l.normal));
        assert_eq!(report.page_updated, "22:42");
        assert_eq!(report.updated, "22:45");
    }

    fn selected(names: &[&str]) -> Vec<String> {
        names.iter().map(|name| (*name).to_string()).collect()
    }

    #[test]
    fn the_route_map_follows_the_selected_lines_place() {
        let root: Value = serde_json::from_str(JR).unwrap();
        assert_eq!(jr_place_for(&root, &selected(&["ＪＲ京都線"])), 1);
        assert_eq!(jr_place_for(&root, &selected(&["山陰線"])), 4);
        assert_eq!(jr_place_for(&root, &selected(&["ＪＲ京都線", "山陰線"])), 1);
        assert_eq!(jr_place_for(&root, &selected(&["知らない線"])), 1);
        assert_eq!(jr_place_for(&root, &[]), 1);

        let url = |names: &[&str]| {
            parse_jr(&root, today(), "22:45", &selected(names))
                .unwrap()
                .image_url
        };
        assert_eq!(
            url(&["山陰線"]),
            "https://trafficinfo.westjr.co.jp/routemap/detail4.gif"
        );
        assert_eq!(
            url(&["ＪＲ京都線"]),
            "https://trafficinfo.westjr.co.jp/routemap/detail1.gif"
        );
        assert_eq!(
            url(&["ＪＲ京都線", "山陰線"]),
            "https://trafficinfo.westjr.co.jp/routemap/detail1.gif"
        );
    }

    #[test]
    fn the_route_map_falls_back_to_the_overview() {
        let root = serde_json::json!({
            "createdAt": "2026-12-11T22:42:11+09:00",
            "masterData": {"areas": [{"id": 2, "places": [
                {"id": 4, "lines": [{"name": "山陰線"}]}
            ]}]},
            "areaTrafficInfos": [{"id": 2, "dailyData": [{
                "date": "2026-12-11",
                "placeTrafficInfos": [{
                    "id": 4,
                    "routeMapUrl": {"overview": "/overview.gif"},
                    "conventionalLineTrafficInfos": []
                }]
            }]}]
        });
        let report = parse_jr(&root, today(), "22:45", &selected(&["山陰線"])).unwrap();
        assert_eq!(report.image_url, "https://trafficinfo.westjr.co.jp/overview.gif");
    }

    #[test]
    fn reads_the_hankyu_line_cards_and_notices() {
        let report = parse_hankyu(HANKYU, "08:05").unwrap();
        assert_eq!(report.source, TrainSource::Hankyu);
        assert_eq!(report.lines.len(), 3);
        assert!(report.lines.iter().all(|l| l.line != "神戸線" || l.normal));
        let delay = report.lines.iter().find(|l| l.line == "宝塚線").unwrap();
        assert_eq!(delay.category, Category::Delay);
        assert!(delay.detail.contains("人身"));
        assert_eq!(report.updated, "08:05");
    }

    #[test]
    fn absence_phrases_are_normal_but_real_trouble_is_not() {
        assert_eq!(classify("遅れはございません"), Category::Normal);
        assert_eq!(classify("ただいま遅延情報なし"), Category::Normal);
        assert_eq!(classify("人身事故による遅れ"), Category::Delay);
        assert_eq!(classify("運転見合わせ"), Category::Suspended);
        assert_eq!(classify("振替輸送を実施"), Category::Notice);
    }

    #[test]
    fn a_failed_fetch_uses_the_cached_report() {
        let report = TrainReport {
            source: TrainSource::Hankyu,
            source_name: "阪急電鉄公式".into(),
            source_url: HANKYU_PAGE.into(),
            updated: "08:00".into(),
            page_updated: String::new(),
            image_url: String::new(),
            lines: vec![normal_line("神戸線", 0)],
            cached: false,
            auth_required: false,
            auth_url: String::new(),
        };
        let got = after_failure(TrainSource::Hankyu, TrainTrouble::AuthRequired, Some(report)).unwrap();
        assert!(got.cached && got.auth_required);
        assert_eq!(got.auth_url, HANKYU_PAGE);
        assert_eq!(
            after_failure(TrainSource::Jr, TrainTrouble::Offline, None),
            Err(TrainTrouble::Offline)
        );
    }

    #[test]
    fn the_cache_round_trips_both_sources() {
        let path = std::env::temp_dir().join(format!("scrollpocket2-train-cache-{}.json", std::process::id()));
        let mut cache = TrainCache::default();
        cache.set(TrainReport {
            source: TrainSource::Jr,
            source_name: "JR西日本公式".into(),
            source_url: JR_PAGE.into(),
            updated: "07:00".into(),
            page_updated: String::new(),
            image_url: String::new(),
            lines: vec![normal_line("北陸線", 0)],
            cached: false,
            auth_required: false,
            auth_url: String::new(),
        });
        save_cache_to(&path, &cache);
        let loaded = load_cache_from(&path);
        assert_eq!(loaded.get(TrainSource::Jr).unwrap().lines[0].line, "北陸線");
        assert!(loaded.get(TrainSource::Hankyu).is_none());
        let _ = std::fs::remove_file(path);
    }

    #[test]
    fn an_old_cached_report_without_a_route_map_still_loads() {
        let json = r#"{"source":"jr","source_name":"JR西日本公式","source_url":"https://example.test/","updated":"07:00","lines":[]}"#;
        let report: TrainReport = serde_json::from_str(json).unwrap();
        assert_eq!(report.image_url, "");
        assert!(report.lines.is_empty());
    }

    #[test]
    fn a_first_gen_train_setting_can_supply_source_and_lines() {
        let yaml = "TrainInfoTabs:\n  - SourceKind: Hankyu\n    LineNameFilters:\n      - 神戸線\n      - 京都線\n";
        let (source, lines) = legacy_settings_from(yaml).unwrap();
        assert_eq!(source, TrainSource::Hankyu);
        assert_eq!(lines, ["神戸線", "京都線"]);
    }

    #[test]
    fn line_entries_keep_their_operator_and_migrate_plain_names() {
        assert_eq!(
            parse_line_entry("神戸線", TrainSource::Hankyu),
            Some(LineEntry {
                source: TrainSource::Hankyu,
                line: "神戸線".into()
            })
        );
        assert_eq!(
            parse_line_entry("jr:大阪環状線", TrainSource::Hankyu),
            Some(LineEntry {
                source: TrainSource::Jr,
                line: "大阪環状線".into()
            })
        );
        assert_eq!(
            parse_line_entry("hankyu:神戸線", TrainSource::Jr),
            Some(LineEntry {
                source: TrainSource::Hankyu,
                line: "神戸線".into()
            })
        );
        assert_eq!(parse_line_entry("toei:浅草線", TrainSource::Jr), None);
        let entry = LineEntry {
            source: TrainSource::Jr,
            line: "ＪＲ京都線".into(),
        };
        assert_eq!(parse_line_entry(&entry.prefixed(), TrainSource::Hankyu), Some(entry));
    }

    #[test]
    fn plain_lines_are_saved_under_the_configured_operator() {
        let lines = vec![
            "神戸線".to_string(),
            "jr:大阪環状線".to_string(),
            "unknown:line".to_string(),
        ];
        assert_eq!(
            migrate_lines(&lines, TrainSource::Hankyu),
            ["hankyu:神戸線", "jr:大阪環状線"]
        );
        let cfg = TrainCfg {
            source: TrainSource::Hankyu,
            lines: vec!["神戸線".into()],
            ..TrainCfg::default()
        };
        assert_eq!(effective_config(&cfg).lines, ["hankyu:神戸線"]);
    }

    #[test]
    fn labels_are_translated() {
        for language in [crate::i18n::Language::Ja, crate::i18n::Language::En, crate::i18n::Language::Ko] {
            for key in [
                key::TAB_TRAIN,
                key::TRAIN_TITLE,
                key::TRAIN_JR,
                key::TRAIN_HANKYU,
                key::TRAIN_REFRESH,
                key::TRAIN_OPEN_PAGE,
                key::TRAIN_UPDATED,
                key::TRAIN_NO_DATA,
                key::TRAIN_OFFLINE,
                key::TRAIN_NORMAL,
                key::TRAIN_DELAY,
                key::TRAIN_SUSPENDED,
                key::TRAIN_NOTICE,
                key::TRAIN_SHOW_NORMAL,
                key::DESC_TRAIN_SHOW_NORMAL,
                key::TRAIN_SHOW_OFFICIAL_IMAGE,
                key::DESC_TRAIN_SHOW_OFFICIAL_IMAGE,
                key::TRAIN_REFRESH_INTERVAL,
                key::DESC_TRAIN_REFRESH_INTERVAL,
                key::TRAIN_REFRESH_5,
                key::TRAIN_REFRESH_10,
                key::TRAIN_REFRESH_30,
                key::AUTH_REQUIRED,
                key::AUTH_OPEN_SITE,
                key::AUTH_RETRYING,
            ] {
                let text = crate::i18n::text_in(language, key);
                assert_ne!(text, key, "{language:?} {key}");
                assert!(!text.is_empty(), "{language:?} {key}");
            }
        }
    }

    fn hankyu_names(report: &TrainReport) -> Vec<&str> {
        report.lines.iter().map(|line| line.line.as_str()).collect()
    }

    /// Windows-1252, with the five undefined bytes kept as the C1 control
    /// of the same value (what `MultiByteToWideChar` does for code page 1252).
    fn cp1252_char(byte: u8) -> char {
        match byte {
            0x80 => '\u{20AC}',
            0x82 => '\u{201A}',
            0x83 => '\u{0192}',
            0x84 => '\u{201E}',
            0x85 => '\u{2026}',
            0x86 => '\u{2020}',
            0x87 => '\u{2021}',
            0x88 => '\u{02C6}',
            0x89 => '\u{2030}',
            0x8A => '\u{0160}',
            0x8B => '\u{2039}',
            0x8C => '\u{0152}',
            0x8E => '\u{017D}',
            0x91 => '\u{2018}',
            0x92 => '\u{2019}',
            0x93 => '\u{201C}',
            0x94 => '\u{201D}',
            0x95 => '\u{2022}',
            0x96 => '\u{2013}',
            0x97 => '\u{2014}',
            0x98 => '\u{02DC}',
            0x99 => '\u{2122}',
            0x9A => '\u{0161}',
            0x9B => '\u{203A}',
            0x9C => '\u{0153}',
            0x9E => '\u{017E}',
            0x9F => '\u{0178}',
            _ => char::from(byte),
        }
    }

    fn garble_cp1252(text: &str) -> String {
        text.bytes().map(cp1252_char).collect()
    }

    fn garble_latin1(text: &str) -> String {
        text.bytes().map(char::from).collect()
    }

    #[test]
    fn hankyu_utf8_bytes_decode_to_the_three_line_names() {
        let text = crate::net::decode_html_bytes(HANKYU.as_bytes());
        let report = parse_hankyu(&text, "08:05").unwrap();
        assert_eq!(hankyu_names(&report), ["神戸線", "宝塚線", "京都線"]);
    }

    #[test]
    fn hankyu_shift_jis_bytes_fall_back_to_the_three_line_names() {
        // No charset label, and not valid UTF-8. Code page 932 for the three names.
        let mut page = Vec::new();
        for name in [
            &b"\x90_\x8c\xcb\x90\xfc"[..],
            &b"\x95\xf3\x92\xcb\x90\xfc"[..],
            &b"\x8b\x9e\x93s\x90\xfc"[..],
        ] {
            page.extend_from_slice(br#"<div class="sec02_inner_cnt_line"><h3><span>"#);
            page.extend_from_slice(name);
            page.extend_from_slice(br#"</span></h3><p class="">x</p></div>"#);
        }
        let text = crate::net::decode_html_bytes(&page);
        let report = parse_hankyu(&text, "08:05").unwrap();
        assert_eq!(hankyu_names(&report), ["神戸線", "宝塚線", "京都線"]);
    }

    #[test]
    fn mojibake_of_the_hankyu_line_names_repairs() {
        for name in ["神戸線", "宝塚線", "京都線"] {
            assert_ne!(garble_cp1252(name), name);
            assert_eq!(repair_mojibake(&garble_cp1252(name)), name);
            assert_eq!(repair_mojibake(&garble_latin1(name)), name);
        }
        let report = parse_hankyu(&garble_cp1252(HANKYU), "08:05").unwrap();
        assert_eq!(hankyu_names(&report), ["神戸線", "宝塚線", "京都線"]);
        let delay = report.lines.iter().find(|line| line.line == "宝塚線").unwrap();
        assert_eq!(delay.category, Category::Delay);
        assert!(delay.detail.contains("人身"));
    }

    #[test]
    fn repair_leaves_real_japanese_and_ascii_alone() {
        for text in [
            "",
            "delay",
            "¥100",
            "café",
            "—",
            "神戸線",
            "宝塚線",
            "京都線",
            "ＪＲ京都線",
            "北陸線",
            "10分程度の遅れ",
            "阪急電鉄公式",
        ] {
            assert_eq!(repair_mojibake(text), text, "{text}");
        }
    }

    #[test]
    fn the_cache_repairs_garbled_hankyu_names() {
        let path = std::env::temp_dir().join(format!(
            "scrollpocket2-train-mojibake-{}.json",
            std::process::id()
        ));
        let mut cache = TrainCache::default();
        cache.set(TrainReport {
            source: TrainSource::Hankyu,
            source_name: garble_cp1252("阪急電鉄公式"),
            source_url: HANKYU_PAGE.into(),
            updated: "08:00".into(),
            page_updated: String::new(),
            image_url: String::new(),
            lines: vec![
                LineStatus {
                    line: garble_cp1252("神戸線"),
                    status: garble_cp1252("遅延"),
                    detail: garble_latin1("人身事故"),
                    category: Category::Delay,
                    normal: false,
                    sort: 0,
                },
                LineStatus {
                    line: garble_cp1252("宝塚線"),
                    status: String::new(),
                    detail: String::new(),
                    category: Category::Normal,
                    normal: true,
                    sort: 1,
                },
                LineStatus {
                    line: garble_latin1("京都線"),
                    status: String::new(),
                    detail: String::new(),
                    category: Category::Normal,
                    normal: true,
                    sort: 2,
                },
            ],
            cached: false,
            auth_required: false,
            auth_url: String::new(),
        });
        cache.set(TrainReport {
            source: TrainSource::Jr,
            source_name: "JR西日本公式".into(),
            source_url: JR_PAGE.into(),
            updated: "07:00".into(),
            page_updated: String::new(),
            image_url: String::new(),
            lines: vec![normal_line("北陸線", 0)],
            cached: false,
            auth_required: false,
            auth_url: String::new(),
        });
        save_cache_to(&path, &cache);
        let raw = std::fs::read_to_string(&path).unwrap();
        assert!(raw.contains(&garble_cp1252("神戸線")));
        assert!(!raw.contains("神戸線"));
        let loaded = load_cache_from(&path);
        let _ = std::fs::remove_file(&path);
        let hankyu = loaded.get(TrainSource::Hankyu).unwrap();
        assert_eq!(hankyu.source_name, "阪急電鉄公式");
        assert_eq!(hankyu_names(hankyu), ["神戸線", "宝塚線", "京都線"]);
        assert_eq!(hankyu.lines[0].status, "遅延");
        assert_eq!(hankyu.lines[0].detail, "人身事故");
        assert_eq!(loaded.get(TrainSource::Jr).unwrap().lines[0].line, "北陸線");
        assert_eq!(loaded.get(TrainSource::Jr).unwrap().source_name, "JR西日本公式");
    }

    #[test]
    fn a_garbled_config_line_repairs_to_the_hankyu_name() {
        let entry = format!("hankyu:{}", garble_cp1252("神戸線"));
        assert_eq!(
            parse_line_entry(&entry, TrainSource::Jr),
            Some(LineEntry {
                source: TrainSource::Hankyu,
                line: "神戸線".into(),
            })
        );
        assert_eq!(migrate_lines(&[entry.clone()], TrainSource::Jr), ["hankyu:神戸線"]);
        assert_eq!(
            migrate_lines(
                &[entry, format!("hankyu:{}", garble_latin1("神戸線")), "hankyu:神戸線".into()],
                TrainSource::Jr
            ),
            ["hankyu:神戸線"]
        );
        let cfg = TrainCfg {
            source: TrainSource::Jr,
            lines: vec![format!("hankyu:{}", garble_cp1252("宝塚線"))],
            ..TrainCfg::default()
        };
        assert_eq!(
            line_entries(&cfg),
            [LineEntry {
                source: TrainSource::Hankyu,
                line: "宝塚線".into(),
            }]
        );
    }
}
