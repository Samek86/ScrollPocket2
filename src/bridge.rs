//! Local bridge API for other apps on this PC (the desktop pet).
//!
//! Off by default. When enabled in Settings it listens on 127.0.0.1 only,
//! requires a bearer token (DPAPI-sealed on disk, never in config.toml or
//! the discovery file), and each scope gates one read endpoint:
//! schedule, todos, weather. Read-only; there is no write endpoint.
//! Contract: docs/bridge-api.md.

use std::collections::HashSet;
use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

use chrono::{Local, NaiveDate, NaiveDateTime, NaiveTime};
use serde_json::{Value, json};

use crate::config::{BridgeCfg, Config};

const MAX_HEAD: usize = 16 * 1024;
const RATE_LIMIT: u64 = 240; // requests per minute, all clients together

#[derive(Clone)]
struct Shared {
    cfg: BridgeCfg,
    weather_places: Vec<String>,
    token: String,
    stop: Arc<AtomicBool>,
}

struct Running {
    port: u16,
    shared: Shared,
}

#[derive(Default)]
struct State {
    running: Option<Running>,
    /// Last config seen by `sync`, so a token regeneration can restart.
    last: Option<(BridgeCfg, Vec<String>)>,
    token: Option<String>,
}

fn state() -> &'static Mutex<State> {
    static STATE: OnceLock<Mutex<State>> = OnceLock::new();
    STATE.get_or_init(|| Mutex::new(State::default()))
}

/// Starts, stops or restarts the server to match `cfg`. Idempotent;
/// called at startup, on every config reload, and (with a disabled copy)
/// on quit so the discovery file does not outlive the process.
pub fn sync(cfg: &Config) {
    let places = weather_places(cfg);
    let mut st = state().lock().unwrap();
    st.last = Some((cfg.bridge.clone(), places.clone()));
    if !cfg.bridge.enabled {
        stop_locked(&mut st);
        return;
    }
    let Some(token) = token_locked(&mut st) else {
        crate::log::debug("bridge: token unavailable, not starting");
        stop_locked(&mut st);
        return;
    };
    if let Some(r) = &st.running {
        if r.shared.cfg == cfg.bridge
            && r.shared.weather_places == places
            && r.shared.token == token
        {
            return;
        }
    }
    stop_locked(&mut st);
    start_locked(&mut st, cfg.bridge.clone(), places, token);
}

pub fn running_port() -> Option<u16> {
    state().lock().unwrap().running.as_ref().map(|r| r.port)
}

/// The stored token, generating and storing one if none exists yet, so
/// Settings can show it before the bridge is enabled.
pub fn current_token() -> Option<String> {
    token_locked(&mut state().lock().unwrap())
}

/// Replaces the token; the old one stops working at once. Restarts the
/// server if it is running.
pub fn regenerate_token() -> Option<String> {
    let token = generate_token()?;
    if !store_token(&token) {
        return None;
    }
    let mut st = state().lock().unwrap();
    st.token = Some(token.clone());
    if st.running.is_some() {
        if let Some((cfg, places)) = st.last.clone() {
            stop_locked(&mut st);
            start_locked(&mut st, cfg, places, token.clone());
        }
    }
    Some(token)
}

fn weather_places(cfg: &Config) -> Vec<String> {
    let mut places = Vec::new();
    if !cfg.weather.place.is_empty() {
        places.push(cfg.weather.place.clone());
    }
    for p in &cfg.weather.places {
        if !p.is_empty() && !places.contains(p) {
            places.push(p.clone());
        }
    }
    places
}

fn token_path() -> std::path::PathBuf {
    crate::config::data_dir().join("bridge-token.txt")
}

fn token_locked(st: &mut State) -> Option<String> {
    if let Some(t) = &st.token {
        return Some(t.clone());
    }
    let stored = std::fs::read_to_string(token_path())
        .ok()
        .and_then(|s| crate::clipboard::secret::unseal(s.trim()))
        .filter(|t| t.starts_with("sp2_"));
    let token = match stored {
        Some(t) => t,
        None => {
            let t = generate_token()?;
            if !store_token(&t) {
                return None;
            }
            t
        }
    };
    st.token = Some(token.clone());
    Some(token)
}

fn store_token(token: &str) -> bool {
    // Never write the plain token: if DPAPI refuses, store nothing.
    let Some(sealed) = crate::clipboard::secret::seal(token) else {
        crate::log::debug("bridge: DPAPI sealing failed, token not stored");
        return false;
    };
    std::fs::write(token_path(), sealed).is_ok()
}

fn generate_token() -> Option<String> {
    let mut bytes = [0u8; 32];
    random_bytes(&mut bytes)?;
    Some(format!(
        "sp2_{}",
        bytes.iter().map(|b| format!("{b:02x}")).collect::<String>()
    ))
}

fn random_bytes(bytes: &mut [u8]) -> Option<()> {
    use windows::Win32::Security::Cryptography::{
        BCRYPT_USE_SYSTEM_PREFERRED_RNG, BCryptGenRandom,
    };
    let status = unsafe {
        BCryptGenRandom(None, bytes, BCRYPT_USE_SYSTEM_PREFERRED_RNG)
    };
    status.is_ok().then_some(())
}

fn discovery_path() -> std::path::PathBuf {
    crate::config::cache_dir().join("bridge.json")
}

fn start_locked(st: &mut State, cfg: BridgeCfg, places: Vec<String>, token: String) {
    let listener = match TcpListener::bind(("127.0.0.1", 0)) {
        Ok(l) => l,
        Err(e) => {
            crate::log::debug(&format!("bridge: bind failed: {e}"));
            return;
        }
    };
    let Ok(addr) = listener.local_addr() else { return };
    let port = addr.port();
    let shared = Shared {
        cfg,
        weather_places: places,
        token,
        stop: Arc::new(AtomicBool::new(false)),
    };
    // Discovery: port only, never the token.
    let discovery = json!({
        "port": port,
        "host": "127.0.0.1",
        "version": env!("CARGO_PKG_VERSION"),
        "pid": std::process::id(),
    });
    let path = discovery_path();
    let tmp = path.with_extension("json.tmp");
    if std::fs::write(&tmp, discovery.to_string()).is_ok() {
        let _ = std::fs::rename(&tmp, &path);
    }
    crate::log::debug(&format!("bridge: listening on 127.0.0.1:{port}"));
    let accept_shared = shared.clone();
    let _ = std::thread::Builder::new()
        .name("bridge-accept".into())
        .spawn(move || accept_loop(listener, accept_shared));
    st.running = Some(Running { port, shared });
}

fn stop_locked(st: &mut State) {
    if let Some(r) = st.running.take() {
        r.shared.stop.store(true, Ordering::Relaxed);
        // Wake the accept loop so it can see the flag and exit.
        let _ = TcpStream::connect(("127.0.0.1", r.port));
        let _ = std::fs::remove_file(discovery_path());
        crate::log::debug("bridge: stopped");
    }
}

fn accept_loop(listener: TcpListener, shared: Shared) {
    for stream in listener.incoming() {
        if shared.stop.load(Ordering::Relaxed) {
            return;
        }
        let Ok(stream) = stream else { continue };
        let shared = shared.clone();
        let _ = std::thread::Builder::new()
            .name("bridge-conn".into())
            .spawn(move || handle(stream, shared));
    }
}

fn rate_ok() -> bool {
    static WINDOW: AtomicU64 = AtomicU64::new(0);
    static COUNT: AtomicU64 = AtomicU64::new(0);
    let minute = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs() / 60)
        .unwrap_or(0);
    if WINDOW.swap(minute, Ordering::Relaxed) != minute {
        COUNT.store(0, Ordering::Relaxed);
    }
    COUNT.fetch_add(1, Ordering::Relaxed) < RATE_LIMIT
}

struct Request {
    method: String,
    path: String,
    query: String,
    host: String,
    auth: String,
}

fn read_request(stream: &mut TcpStream) -> Option<Request> {
    let _ = stream.set_read_timeout(Some(Duration::from_secs(5)));
    let mut buf = Vec::new();
    let mut chunk = [0u8; 4096];
    loop {
        if buf.windows(4).any(|w| w == b"\r\n\r\n") || buf.len() > MAX_HEAD {
            break;
        }
        match stream.read(&mut chunk) {
            Ok(0) => break,
            Ok(n) => buf.extend_from_slice(&chunk[..n]),
            Err(_) => return None,
        }
    }
    if buf.len() > MAX_HEAD {
        return None;
    }
    let head = String::from_utf8_lossy(&buf);
    let mut lines = head.lines();
    let first = lines.next()?;
    let mut parts = first.split_whitespace();
    let method = parts.next()?.to_string();
    let target = parts.next()?.to_string();
    let (path, query) = match target.split_once('?') {
        Some((p, q)) => (p.to_string(), q.to_string()),
        None => (target, String::new()),
    };
    let (mut host, mut auth) = (String::new(), String::new());
    for line in lines {
        if let Some((name, value)) = line.split_once(':') {
            match name.trim().to_ascii_lowercase().as_str() {
                "host" => host = value.trim().to_string(),
                "authorization" => auth = value.trim().to_string(),
                _ => {}
            }
        }
    }
    Some(Request { method, path, query, host, auth })
}

fn host_is_loopback(host: &str) -> bool {
    let h = host.trim().to_ascii_lowercase();
    let name = if let Some(rest) = h.strip_prefix('[') {
        rest.split(']').next().unwrap_or("")
    } else {
        h.split(':').next().unwrap_or("")
    };
    matches!(name, "127.0.0.1" | "localhost" | "::1")
}

fn ct_eq(a: &[u8], b: &[u8]) -> bool {
    if a.len() != b.len() {
        return false;
    }
    a.iter().zip(b).fold(0u8, |acc, (x, y)| acc | (x ^ y)) == 0
}

fn query_get<'a>(query: &'a str, key: &str) -> Option<&'a str> {
    query.split('&').find_map(|pair| {
        let (k, v) = pair.split_once('=')?;
        (k == key).then_some(v)
    })
}

fn respond(stream: &mut TcpStream, status: u16, body: &Value) {
    let text = body.to_string();
    let reason = match status {
        200 => "OK",
        401 => "Unauthorized",
        403 => "Forbidden",
        404 => "Not Found",
        405 => "Method Not Allowed",
        429 => "Too Many Requests",
        503 => "Service Unavailable",
        _ => "Error",
    };
    let _ = write!(
        stream,
        "HTTP/1.1 {status} {reason}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{text}",
        text.len()
    );
}

fn handle(mut stream: TcpStream, shared: Shared) {
    let Some(req) = read_request(&mut stream) else { return };
    if !host_is_loopback(&req.host) {
        respond(&mut stream, 403, &json!({"error": "forbidden host"}));
        return;
    }
    if !rate_ok() {
        respond(&mut stream, 429, &json!({"error": "rate limited"}));
        return;
    }
    if req.path == "/v1/health" {
        if req.method != "GET" {
            respond(&mut stream, 405, &json!({"error": "method not allowed"}));
            return;
        }
        respond(
            &mut stream,
            200,
            &json!({"ok": true, "app": "ScrollPocket2", "version": env!("CARGO_PKG_VERSION")}),
        );
        return;
    }
    let bearer = req.auth.strip_prefix("Bearer ").unwrap_or("");
    if !ct_eq(bearer.as_bytes(), shared.token.as_bytes()) {
        respond(&mut stream, 401, &json!({"error": "unauthorized"}));
        return;
    }
    if req.method != "GET" {
        respond(&mut stream, 405, &json!({"error": "method not allowed"}));
        return;
    }
    match req.path.as_str() {
        "/v1/schedule/upcoming" => {
            if !shared.cfg.schedule {
                return respond(&mut stream, 403, &json!({"error": "scope disabled"}));
            }
            let hours = query_get(&req.query, "hours")
                .and_then(|v| v.parse::<i64>().ok())
                .unwrap_or(24)
                .clamp(1, 168);
            respond(&mut stream, 200, &json!({"items": schedule_items(hours)}));
        }
        "/v1/todos" => {
            if !shared.cfg.todo {
                return respond(&mut stream, 403, &json!({"error": "scope disabled"}));
            }
            let status = query_get(&req.query, "status").unwrap_or("open");
            respond(&mut stream, 200, &json!({"todos": todo_items(status)}));
        }
        "/v1/weather" => {
            if !shared.cfg.weather {
                return respond(&mut stream, 403, &json!({"error": "scope disabled"}));
            }
            match weather_item(&shared.weather_places) {
                Some(item) => respond(&mut stream, 200, &json!({"items": [item]})),
                None => respond(&mut stream, 503, &json!({"error": "weather unavailable"})),
            }
        }
        "/v1/events" => {
            if !(shared.cfg.schedule || shared.cfg.todo || shared.cfg.weather) {
                return respond(&mut stream, 403, &json!({"error": "scope disabled"}));
            }
            events(&mut stream, &shared);
        }
        _ => respond(&mut stream, 404, &json!({"error": "not found"})),
    }
}

fn events(stream: &mut TcpStream, shared: &Shared) {
    let _ = stream.set_read_timeout(None);
    if write!(
        stream,
        "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nCache-Control: no-cache\r\nConnection: close\r\n\r\n: heartbeat\n\nevent: ready\ndata: {{\"app\":\"ScrollPocket2\"}}\n\n"
    )
    .is_err()
    {
        return;
    }
    let _ = stream.flush();
    let mut last = Instant::now();
    while !shared.stop.load(Ordering::Relaxed) {
        std::thread::sleep(Duration::from_secs(1));
        if last.elapsed() >= Duration::from_secs(25) {
            if stream.write_all(b": heartbeat\n\n").is_err() {
                return;
            }
            let _ = stream.flush();
            last = Instant::now();
        }
    }
}

fn day_date(day: crate::calendar::dates::Day) -> Option<NaiveDate> {
    NaiveDate::from_ymd_opt(day.year, u32::from(day.month), u32::from(day.day))
}

fn schedule_items(hours: i64) -> Vec<Value> {
    let now = Local::now().naive_local();
    let until = now + chrono::Duration::hours(hours);
    let Ok(text) = std::fs::read_to_string(crate::calendar::store::CalendarSetting::file_path())
    else {
        return Vec::new();
    };
    let Ok(setting) = crate::calendar::store::CalendarSetting::parse(&text) else {
        return Vec::new();
    };
    let mut items: Vec<(NaiveDateTime, Value)> = Vec::new();
    for ev in setting.events() {
        let Some(date) = day_date(ev.date) else { continue };
        if ev.is_all_day {
            if date < now.date() || date > until.date() {
                continue;
            }
            let at = date.and_hms_opt(0, 0, 0).unwrap();
            items.push((
                at,
                json!({
                    "id": ev.id,
                    "title": ev.title,
                    "summary": ev.title,
                    "start": date.format("%Y-%m-%d").to_string(),
                    "end": Value::Null,
                    "all_day": true,
                    "category": ev.category,
                    "memo": ev.memo,
                }),
            ));
        } else {
            let Some((h, m)) = crate::calendar::store::parse_hhmm(&ev.start_time) else {
                continue;
            };
            let Some(start) = NaiveTime::from_hms_opt(h, m, 0).map(|t| date.and_time(t)) else {
                continue;
            };
            if start < now || start > until {
                continue;
            }
            let end = crate::calendar::store::parse_hhmm(&ev.end_time)
                .and_then(|(h, m)| NaiveTime::from_hms_opt(h, m, 0))
                .map(|t| date.and_time(t).format("%Y-%m-%dT%H:%M:%S").to_string());
            let title = format!("{:02}:{:02} {}", h, m, ev.title);
            items.push((
                start,
                json!({
                    "id": ev.id,
                    "title": title,
                    "summary": title,
                    "start": start.format("%Y-%m-%dT%H:%M:%S").to_string(),
                    "end": end,
                    "all_day": false,
                    "category": ev.category,
                    "memo": ev.memo,
                }),
            ));
        }
    }
    items.sort_by_key(|(at, _)| *at);
    items.into_iter().take(50).map(|(_, v)| v).collect()
}

fn todo_items(status: &str) -> Vec<Value> {
    let Ok(text) = std::fs::read_to_string(crate::todo::TodoSetting::file_path()) else {
        return Vec::new();
    };
    let Ok(setting) = crate::todo::TodoSetting::parse(&text) else {
        return Vec::new();
    };
    let mut seen = HashSet::new();
    let mut rows: Vec<(bool, Option<NaiveDateTime>, Value)> = Vec::new();
    for group in setting.groups() {
        for item in setting.shown_items(group.id(), true) {
            if !seen.insert(item.id().to_string()) {
                continue;
            }
            let done = item.status();
            let keep = match status {
                "done" => done,
                "all" => true,
                _ => !done,
            };
            if !keep {
                continue;
            }
            rows.push((
                done,
                item.due(),
                json!({
                    "id": item.id(),
                    "title": item.title(),
                    "status": if done { "done" } else { "open" },
                    "group": group.title(),
                    "due": item.due().map(|d| d.format("%Y-%m-%dT%H:%M:%S").to_string()),
                    "priority": format!("{:?}", item.priority()).to_lowercase(),
                }),
            ));
        }
    }
    rows.sort_by(|a, b| {
        a.0.cmp(&b.0).then(match (a.1, b.1) {
            (Some(x), Some(y)) => x.cmp(&y),
            (Some(_), None) => std::cmp::Ordering::Less,
            (None, Some(_)) => std::cmp::Ordering::Greater,
            (None, None) => std::cmp::Ordering::Equal,
        })
    });
    rows.into_iter().take(100).map(|(_, _, v)| v).collect()
}

fn weather_item(places: &[String]) -> Option<Value> {
    let report = places.iter().find_map(|p| crate::weather::cache::load(p))?;
    let words = if report.words.is_empty() {
        format!("{:?}", report.sky)
    } else {
        crate::i18n::text(&report.words).to_string()
    };
    let today = report.days.first();
    Some(json!({
        "id": "weather",
        "condition": format!("{} {}°", words, report.now.round() as i64),
        "place": report.place,
        "country": report.country,
        "temp_c": report.now,
        "feels_c": report.feels,
        "high_c": today.map(|d| d.high),
        "low_c": today.map(|d| d.low),
        "precipitation": today.and_then(|d| d.precipitation),
        "updated": report.updated,
        "cached": report.cached,
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn host_check() {
        assert!(host_is_loopback("127.0.0.1:1234"));
        assert!(host_is_loopback("localhost"));
        assert!(host_is_loopback("[::1]:1234"));
        assert!(!host_is_loopback("evil.example"));
        assert!(!host_is_loopback("127.0.0.1.evil.example"));
        assert!(!host_is_loopback(""));
    }

    #[test]
    fn token_compare_and_query() {
        assert!(ct_eq(b"sp2_abc", b"sp2_abc"));
        assert!(!ct_eq(b"sp2_abc", b"sp2_abd"));
        assert!(!ct_eq(b"sp2_abc", b"sp2_ab"));
        assert_eq!(query_get("hours=24&x=1", "hours"), Some("24"));
        assert_eq!(query_get("status=open", "hours"), None);
    }
}
