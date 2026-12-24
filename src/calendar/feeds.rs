//! 秘密のリンクで購読するカレンダー（Google Calendar、Outlook、Todoist）。
//! 読み取り専用で、リンクはこの Windows ユーザー向けに密封してデータルートの
//! `calendars.json` へ保存する（`clipboard::secret` 参照）。予定は 30 分ごとに
//! 取得し、メモリ上にだけ保持する。

use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};

use super::dates::Day;
use super::ics::{self, Event};
use super::remind;
use super::words::DAY_MIN;
use crate::clipboard::secret;
use crate::config::{Rgba, data_dir};
use crate::events::{AppEvent, EventSender};
use crate::net::{self, Net};
use crate::{kept, log};

/// How often the events are fetched again by default.
const EVERY: Duration = Duration::from_secs(30 * 60);
/// The chosen interval in minutes (`[calendar] sync_minutes`), kept
/// between 5 minutes and 24 hours so a calendar is never hammered.
static SYNC_MINUTES: AtomicU64 = AtomicU64::new(30);

fn every() -> Duration {
    Duration::from_secs(SYNC_MINUTES.load(Ordering::Relaxed).clamp(5, 24 * 60) * 60)
}

/// Sets the fetch interval; a change fetches once straight away.
pub fn set_sync_minutes(minutes: u32) {
    let minutes = u64::from(minutes.clamp(5, 24 * 60));
    if SYNC_MINUTES.swap(minutes, Ordering::Relaxed) != minutes {
        wake(Wake::Fetch);
    }
}
/// The thread sleeps until the next fetch or the next note is due
/// (see `next_wait`); it used to wake every 20 seconds regardless,
/// even with no calendars followed at all.
/// The note comes this long before an event (minutes).
pub const NOTE_BEFORE: i64 = 10;
/// The days kept, around today.
const DAYS_BACK: i64 = 62;
const DAYS_ON: i64 = 400;
pub const MOST_FEEDS: usize = 8;
const LONGEST_LINK: usize = 2048;
/// A larger calendar file is refused.
const MOST_BYTES: u32 = 10 * 1024 * 1024;
/// One colour per calendar, in turn.
const COLOURS: [Rgba; 6] = [
    Rgba(0x4C, 0x9A, 0xFF, 0xFF),
    Rgba(0x34, 0xC7, 0x59, 0xFF),
    Rgba(0xFF, 0x9F, 0x0A, 0xFF),
    Rgba(0xFF, 0x5E, 0x8A, 0xFF),
    Rgba(0xB4, 0x7C, 0xFF, 0xFF),
    Rgba(0x30, 0xC8, 0xC8, 0xFF),
];

/// One calendar as kept on disk.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
struct Kept {
    name: String,
    /// The link, sealed.
    link: String,
    colour: usize,
    /// Shown on the calendar; files from before the toggles have no
    /// such field and mean shown.
    #[serde(default = "shown_by_default")]
    shown: bool,
}

fn shown_by_default() -> bool {
    true
}

/// One calendar followed.
#[derive(Clone, PartialEq)]
pub struct Feed {
    /// Its events are known by it, while the app runs.
    id: u64,
    pub name: String,
    link: String,
    pub colour: Rgba,
    colour_index: usize,
    /// Ticked on the calendar tab: its events are shown (and noted).
    pub shown: bool,
    /// Events found the last time it was read; `None` before.
    pub count: Option<usize>,
}

impl Feed {
    /// Google Calendar's secret address. The link itself stays hidden.
    pub fn google(&self) -> bool {
        link_is_google(&self.link)
    }
}

/// Without the link: it is secret.
impl std::fmt::Debug for Feed {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Feed")
            .field("id", &self.id)
            .field("name", &self.name)
            .field("colour_index", &self.colour_index)
            .field("shown", &self.shown)
            .field("count", &self.count)
            .finish()
    }
}

static NEXT_ID: AtomicU64 = AtomicU64::new(1);

fn new_id() -> u64 {
    NEXT_ID.fetch_add(1, Ordering::Relaxed)
}

/// Where adding a link stands, for Settings.
#[derive(Clone, Debug, PartialEq, Default)]
pub enum Check {
    #[default]
    Idle,
    Checking,
    Found {
        name: String,
        events: usize,
    },
    /// Not a web link that starts with https:// or webcal://.
    NotALink,
    /// The page answered, but with something else (often a sign-in page:
    /// the link is the calendar's public one, not its secret one).
    NotCalendar,
    NoAnswer,
    Already,
    TooMany,
}

#[derive(Default)]
struct State {
    /// The calendars were read from disk.
    loaded: bool,
    feeds: Vec<Feed>,
    /// Each with the id of the feed it came from.
    events: Vec<(u64, Event)>,
    check: Check,
}

static STATE: Mutex<State> = Mutex::new(State {
    loaded: false,
    feeds: Vec::new(),
    events: Vec::new(),
    check: Check::Idle,
});
/// Whether a note comes before events (`[calendar] notes`).
static NOTES: AtomicBool = AtomicBool::new(true);

pub fn set_notes(on: bool) {
    if NOTES.swap(on, Ordering::Relaxed) != on {
        // The thread may be sleeping until the next fetch; a note that
        // comes due sooner must not wait for it.
        wake(Wake::Recheck);
    }
}

/// Why the fetching thread was woken.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Wake {
    /// A calendar was added or removed: fetch now.
    Fetch,
    /// Only the note timing changed: look again, fetch nothing.
    Recheck,
}

/// Tells the fetching thread to fetch now.
static WAKE: OnceLock<Mutex<Sender<Wake>>> = OnceLock::new();

/// The calendars, read from disk the first time.
fn state() -> std::sync::MutexGuard<'static, State> {
    let mut s = STATE.lock().unwrap_or_else(|e| e.into_inner());
    if !s.loaded {
        s.feeds = load();
        s.loaded = true;
    }
    s
}

fn file() -> std::path::PathBuf {
    data_dir().join("calendars.json")
}

/// Loads the calendars and fetches their events now and every half hour,
/// with a note `NOTE_BEFORE` minutes before each (see `set_notes`).
pub fn start(tx: EventSender) {
    if WAKE.get().is_some() {
        return;
    }
    let (wake, woken) = mpsc::channel();
    if WAKE.set(Mutex::new(wake)).is_err() {
        return;
    }
    net::spawn("calendars", move || run(&tx, &woken));
}

fn load() -> Vec<Feed> {
    let kept: Vec<Kept> = kept::load(&file());
    kept.into_iter()
        .filter_map(|k| {
            let link = secret::unseal(&k.link)?;
            Some(Feed {
                id: new_id(),
                name: k.name,
                link,
                colour: COLOURS[k.colour % COLOURS.len()],
                colour_index: k.colour,
                shown: k.shown,
                count: None,
            })
        })
        .collect()
}

fn save(feeds: &[Feed]) {
    let kept: Vec<Kept> = feeds
        .iter()
        .filter_map(|f| {
            let link = secret::seal(&f.link);
            if link.is_none() {
                // Never the link itself.
                log::debug(&format!(
                    "sealing the link of calendar {} failed: it isn't kept",
                    f.id
                ));
            }
            Some(Kept {
                name: f.name.clone(),
                link: link?,
                colour: f.colour_index,
                shown: f.shown,
            })
        })
        .collect();
    if let Err(e) = kept::save(&file(), &kept) {
        log::debug(&format!("keeping the calendars failed: {e}"));
    }
}

fn wake(why: Wake) {
    if let Some(w) = WAKE.get() {
        let _ = w.lock().unwrap_or_else(|e| e.into_inner()).send(why);
    }
}

/// How long the thread may sleep: until the next fetch, or until the
/// next note comes due when that is sooner. With nothing followed, or
/// notes off, only the fetch matters (adding a calendar wakes it).
fn next_wait(fetch_in: Duration, has_feeds: bool, notes_on: bool, note_in: Option<Duration>) -> Duration {
    if !has_feeds {
        return every();
    }
    match (notes_on, note_in) {
        (true, Some(note_in)) => fetch_in.min(note_in),
        _ => fetch_in,
    }
}

/// Seconds from `second` into the current minute until the minute
/// `minutes` ahead begins.
fn seconds_to_minute(minutes: i64, second: u32) -> u64 {
    if minutes <= 0 {
        return 0;
    }
    ((minutes as u64 - 1) * 60 + u64::from(60 - second.min(59))).max(1)
}

fn run(tx: &EventSender, woken: &Receiver<Wake>) {
    let mut fetched: Option<Instant> = None;
    // Start minute -> titles already noted. Pruned as events pass, so
    // a long-running process does not accumulate them.
    let mut noted: HashMap<i64, HashSet<String>> = HashMap::new();
    loop {
        if fetched.is_none_or(|t| t.elapsed() >= every()) {
            if state().feeds.is_empty() {
                // Nothing followed: no fetch, no changed event. Adding
                // a calendar wakes the thread to fetch at once.
                fetched = Some(Instant::now());
            } else {
                fetch_all();
                fetched = Some(Instant::now());
                tx.send(AppEvent::CalendarsChanged);
            }
        }
        let now = remind::now();
        noted.retain(|start, _| *start > now);
        let notes_on = NOTES.load(Ordering::Relaxed);
        let (has_feeds, note_in, soon) = {
            let s = state();
            let (soon, next_note) = if notes_on {
                let shown = shown_ids(&s);
                due_and_next(
                    s.events
                        .iter()
                        .filter(|(id, _)| shown.contains(id))
                        .map(|(_, e)| e),
                    now,
                    &noted,
                )
            } else {
                (Vec::new(), None)
            };
            let note_in = next_note.map(|start| {
                use chrono::Timelike as _;
                let second = chrono::Local::now().second();
                Duration::from_secs(seconds_to_minute(start - NOTE_BEFORE - now, second))
            });
            (!s.feeds.is_empty(), note_in, soon)
        };
        for (start, title) in soon {
            noted.entry(start).or_default().insert(title.clone());
            tx.send(AppEvent::EventSoon { what: title, at: start });
        }
        let fetch_in = fetched.map_or_else(every, |t| every().saturating_sub(t.elapsed()));
        match woken.recv_timeout(next_wait(fetch_in, has_feeds, notes_on, note_in)) {
            Ok(Wake::Fetch) => fetched = None,
            Ok(Wake::Recheck) => {}
            Err(mpsc::RecvTimeoutError::Timeout) => {}
            Err(mpsc::RecvTimeoutError::Disconnected) => return,
        }
    }
}

/// Events due a note now (starting within `NOTE_BEFORE` minutes, not
/// noted yet, never all-day ones), and the start of the next event
/// that will come due after them.
fn due_and_next<'a>(
    events: impl Iterator<Item = &'a Event>,
    now: i64,
    noted: &HashMap<i64, HashSet<String>>,
) -> (Vec<(i64, String)>, Option<i64>) {
    let mut soon = Vec::new();
    let mut next: Option<i64> = None;
    for e in events {
        if e.all_day
            || e.start <= now
            || noted.get(&e.start).is_some_and(|t| t.contains(&e.title))
        {
            continue;
        }
        if e.start - now <= NOTE_BEFORE {
            soon.push((e.start, e.title.clone()));
        } else {
            next = Some(next.map_or(e.start, |n| n.min(e.start)));
        }
    }
    (soon, next)
}

/// The window of events kept: local minutes around today.
fn window() -> (i64, i64) {
    let today = Day::today().number();
    ((today - DAYS_BACK) * DAY_MIN, (today + DAYS_ON) * DAY_MIN)
}

fn local(t: chrono::DateTime<chrono::Utc>) -> chrono::NaiveDateTime {
    t.with_timezone(&chrono::Local).naive_local()
}

/// The calendar behind `link`: `Err` with why not.
fn fetch(link: &str) -> Result<(Option<String>, Vec<Event>), Check> {
    let net = Net::new().map_err(|_| Check::NoAnswer)?;
    let bytes = net
        .bytes_up_to(link, MOST_BYTES)
        .map_err(|_| Check::NoAnswer)?
        .ok_or(Check::NoAnswer)?;
    let text = String::from_utf8_lossy(&bytes);
    let (from, to) = window();
    let events = ics::read(&text, from, to, &local).ok_or(Check::NotCalendar)?;
    Ok((ics::name(&text), events))
}

fn fetch_all() {
    let feeds: Vec<(u64, String)> = state()
        .feeds
        .iter()
        .map(|f| (f.id, f.link.clone()))
        .collect();
    let fetched = feeds
        .into_iter()
        .map(|(id, link)| {
            let found = fetch(&link).map(|(_, list)| list);
            if found.is_err() {
                // The link is secret: never in the log.
                log::debug(&format!("calendar {id} couldn't be read"));
            }
            (id, found)
        })
        .collect();
    apply(&mut state(), fetched);
}

/// Takes in what was fetched: for calendars still followed only (one may
/// have been removed meanwhile), and one that couldn't be read keeps the
/// events it had.
fn apply(s: &mut State, fetched: Vec<(u64, Result<Vec<Event>, Check>)>) {
    for (id, found) in fetched {
        let Ok(list) = found else { continue };
        let Some(feed) = s.feeds.iter_mut().find(|f| f.id == id) else {
            continue;
        };
        feed.count = Some(list.len());
        s.events.retain(|(of, _)| *of != id);
        s.events.extend(list.into_iter().map(|e| (id, e)));
    }
}

/// Stops following calendar `i` and forgets its events, not the others'.
fn drop_feed(s: &mut State, i: usize) -> bool {
    if i >= s.feeds.len() {
        return false;
    }
    let id = s.feeds.remove(i).id;
    s.events.retain(|(of, _)| *of != id);
    true
}

/// Whether one more calendar, behind `link`, can be followed.
fn room_for(feeds: &[Feed], link: &str) -> Result<(), Check> {
    if feeds.iter().any(|f| f.link == link) {
        return Err(Check::Already);
    }
    if feeds.len() >= MOST_FEEDS {
        return Err(Check::TooMany);
    }
    Ok(())
}

/// The link as fetched: webcal:// is https://, and nothing else is taken.
pub fn normal_link(text: &str) -> Option<String> {
    let t = text.trim();
    if t.is_empty() || t.len() > LONGEST_LINK || t.chars().any(char::is_whitespace) {
        return None;
    }
    let lower = t.to_ascii_lowercase();
    let rest = ["https://", "webcal://", "webcals://"]
        .iter()
        .find_map(|p| lower.starts_with(p).then(|| &t[p.len()..]))?;
    (rest.contains('.') && !rest.starts_with('/')).then(|| format!("https://{rest}"))
}

/// Whether `link` is a Google Calendar address. The secret path is not kept.
pub fn link_is_google(link: &str) -> bool {
    let lower = link.trim().to_ascii_lowercase();
    let host = lower
        .trim_start_matches("https://")
        .trim_start_matches("webcal://")
        .trim_start_matches("webcals://")
        .split(['/', '?', '#'])
        .next()
        .unwrap_or("");
    host == "calendar.google.com"
        || host.ends_with(".calendar.google.com")
        || (host == "www.google.com" || host.ends_with(".google.com")) && lower.contains("/calendar")
}

/// A name for a calendar without one of its own, from where it comes.
pub fn name_from_link(link: &str) -> String {
    let host = link
        .trim_start_matches("https://")
        .split(['/', '?'])
        .next()
        .unwrap_or("")
        .to_ascii_lowercase();
    let name = if host.ends_with("google.com") {
        "Google Calendar"
    } else if host.contains("outlook")
        || host.ends_with("office365.com")
        || host.ends_with("live.com")
    {
        "Outlook"
    } else if host.ends_with("todoist.com") {
        "Todoist"
    } else {
        "Calendar"
    };
    name.into()
}

/// The first colour not taken yet (or the next in turn).
fn free_colour(feeds: &[Feed]) -> usize {
    (0..COLOURS.len())
        .find(|c| feeds.iter().all(|f| f.colour_index != *c))
        .unwrap_or(feeds.len() % COLOURS.len())
}

/// Follows the calendar behind the link on the clipboard: checked first,
/// in the background (see `check`).
pub fn add(text: &str) {
    let Some(link) = normal_link(text) else {
        state().check = Check::NotALink;
        return;
    };
    {
        let mut s = state();
        if s.check == Check::Checking {
            // One at a time.
            return;
        }
        s.check = match room_for(&s.feeds, &link) {
            Ok(()) => Check::Checking,
            Err(why) => why,
        };
        if s.check != Check::Checking {
            return;
        }
    }
    net::spawn("calendar check", move || {
        let found = fetch(&link);
        let mut s = state();
        // Asked again: the list may have changed while it was read.
        s.check = match found.and_then(|f| room_for(&s.feeds, &link).map(|()| f)) {
            Ok((name, events)) => {
                let name = name.unwrap_or_else(|| name_from_link(&link));
                let colour_index = free_colour(&s.feeds);
                let count = events.len();
                let id = new_id();
                s.feeds.push(Feed {
                    id,
                    name: name.clone(),
                    link,
                    colour: COLOURS[colour_index],
                    colour_index,
                    shown: true,
                    count: Some(count),
                });
                s.events.extend(events.into_iter().map(|e| (id, e)));
                save(&s.feeds);
                Check::Found {
                    name,
                    events: count,
                }
            }
            Err(why) => why,
        };
        drop(s);
        wake(Wake::Fetch);
    });
}

/// Stops following calendar `i`; its link is forgotten.
pub fn remove(i: usize) {
    let mut s = state();
    if !drop_feed(&mut s, i) {
        return;
    }
    save(&s.feeds);
    s.check = Check::Idle;
    drop(s);
    // So the calendar shows it gone.
    wake(Wake::Fetch);
}

/// Ticks calendar `i` on or off; the choice is kept with its link.
pub fn toggle(i: usize) {
    let mut s = state();
    if toggle_feed(&mut s, i) {
        save(&s.feeds);
    }
}

fn toggle_feed(s: &mut State, i: usize) -> bool {
    let Some(feed) = s.feeds.get_mut(i) else {
        return false;
    };
    feed.shown = !feed.shown;
    true
}

/// The ids of the ticked calendars: only theirs are shown and noted.
fn shown_ids(s: &State) -> HashSet<u64> {
    s.feeds.iter().filter(|f| f.shown).map(|f| f.id).collect()
}

pub fn feeds() -> Vec<Feed> {
    state().feeds.clone()
}

pub fn check() -> Check {
    state().check.clone()
}

/// Whether an event lasting from `start` to `end` is on day `d`.
fn touches(start: i64, end: i64, d: Day) -> bool {
    let day = d.number() * DAY_MIN;
    start < day + DAY_MIN && end.max(start + 1) > day
}

/// One followed event, with the calendar it came from. The colour is that
/// calendar's own colour (the month grid keeps using it).
#[derive(Clone, Debug, PartialEq)]
pub struct Placed {
    pub colour: Rgba,
    pub name: String,
    pub google: bool,
    pub event: Event,
}

fn place(feeds: &[Feed], id: u64, event: &Event) -> Placed {
    let feed = feeds.iter().find(|f| f.id == id);
    Placed {
        colour: feed.map(|f| f.colour).unwrap_or(COLOURS[0]),
        name: feed
            .map(|f| f.name.clone())
            .filter(|n| !n.trim().is_empty())
            .unwrap_or_else(|| "Calendar".into()),
        google: feed.is_some_and(|f| f.google()),
        event: event.clone(),
    }
}

fn collect(feeds: &[Feed], events: &[(u64, Event)], keep: impl Fn(&Event) -> bool) -> Vec<Placed> {
    let shown: HashSet<u64> = feeds.iter().filter(|f| f.shown).map(|f| f.id).collect();
    let mut out: Vec<Placed> = events
        .iter()
        .filter(|(id, e)| shown.contains(id) && keep(e))
        .map(|(id, e)| place(feeds, *id, e))
        .collect();
    out.sort_by_key(|p| (!p.event.all_day, p.event.start));
    out
}

/// The events on day `d`, in their calendar's colour: all-day ones first.
pub fn on(d: Day) -> Vec<Placed> {
    let s = state();
    collect(&s.feeds, &s.events, |e| touches(e.start, e.end, d))
}

/// The events touching any day from `from` through `to`, once each, for a
/// month grid that must not clone every event once per cell.
pub fn range(from: Day, to: Day) -> Vec<Placed> {
    let s = state();
    let start = from.number() * DAY_MIN;
    let end = (to.number() + 1) * DAY_MIN;
    collect(&s.feeds, &s.events, |e| {
        e.start < end && e.end.max(e.start + 1) > start
    })
}

/// The colours of the calendars with events on day `d`, once each.
pub fn colours_on(d: Day) -> Vec<Rgba> {
    let s = state();
    let seen: HashSet<u64> = s
        .events
        .iter()
        .filter(|(_, e)| touches(e.start, e.end, d))
        .map(|(id, _)| *id)
        .collect();
    s.feeds
        .iter()
        .filter(|f| f.shown && seen.contains(&f.id))
        .map(|f| f.colour)
        .collect()
}

/// Calendars and events as if fetched, for pictures.
#[cfg(test)]
pub fn pretend(names: &[&str], events: Vec<(usize, Event)>) {
    pretend_shown(names, &[], events);
}

/// As `pretend`, with which calendars are ticked (missing means ticked).
#[cfg(test)]
pub fn pretend_shown(names: &[&str], shown: &[bool], events: Vec<(usize, Event)>) {
    let mut s = STATE.lock().unwrap_or_else(|e| e.into_inner());
    s.loaded = true;
    s.feeds = names
        .iter()
        .enumerate()
        .map(|(i, n)| Feed {
            id: i as u64,
            name: (*n).into(),
            link: String::new(),
            colour: COLOURS[i],
            colour_index: i,
            shown: shown.get(i).copied().unwrap_or(true),
            count: Some(events.iter().filter(|(f, _)| *f == i).count()),
        })
        .collect();
    s.events = events.into_iter().map(|(i, e)| (i as u64, e)).collect();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    #[ignore = "fetches Google's public holiday calendar"]
    fn live_a_public_google_calendar_reads() {
        let link = normal_link("https://calendar.google.com/calendar/ical/en.usa%23holiday%40group.v.calendar.google.com/public/basic.ics").unwrap();
        let t = Instant::now();
        let (name, events) = fetch(&link).expect("read");
        println!(
            "name given: {}, events: {}, all day: {}, took {} ms",
            name.is_some(),
            events.len(),
            events.iter().filter(|e| e.all_day).count(),
            t.elapsed().as_millis()
        );
        assert!(!events.is_empty() && events.iter().all(|e| e.all_day && e.end > e.start));
        assert!(matches!(
            fetch("https://calendar.google.com/"),
            Err(Check::NotCalendar | Check::NoAnswer)
        ));
    }

    #[test]
    fn only_web_links_are_taken_and_webcal_is_https() {
        assert_eq!(
            normal_link("  webcal://p01.calendar.example.com/a.ics "),
            Some("https://p01.calendar.example.com/a.ics".into())
        );
        assert_eq!(
            normal_link("https://calendar.google.com/calendar/ical/x/private-y/basic.ics")
                .as_deref(),
            Some("https://calendar.google.com/calendar/ical/x/private-y/basic.ics")
        );
        assert_eq!(
            normal_link("HTTPS://Example.com/x").as_deref(),
            Some("https://Example.com/x")
        );
        for bad in [
            "",
            "http://example.com/a.ics",
            "file:///C:/x.ics",
            "https://",
            "https:///x",
            "call mum at 6",
            "https://a b.com",
            "javascript:alert(1)",
        ] {
            assert_eq!(normal_link(bad), None, "{bad}");
        }
        assert_eq!(
            normal_link(&format!("https://e.com/{}", "a".repeat(LONGEST_LINK))),
            None
        );
    }

    #[test]
    fn a_calendar_without_a_name_is_named_after_where_it_comes_from() {
        assert_eq!(
            name_from_link("https://calendar.google.com/calendar/ical/x/basic.ics"),
            "Google Calendar"
        );
        assert_eq!(
            name_from_link("https://outlook.live.com/owa/calendar/x/calendar.ics"),
            "Outlook"
        );
        assert_eq!(
            name_from_link("https://outlook.office365.com/owa/calendar/x/calendar.ics"),
            "Outlook"
        );
        assert_eq!(
            name_from_link("https://ext.todoist.com/export/ical/todoist?user_id=1"),
            "Todoist"
        );
        assert_eq!(name_from_link("https://example.org/cal.ics"), "Calendar");
    }

    #[test]
    fn a_google_link_is_told_from_the_others() {
        assert!(link_is_google(
            "https://calendar.google.com/calendar/ical/x/private-y/basic.ics"
        ));
        assert!(link_is_google(
            "https://www.google.com/calendar/ical/x/private/basic.ics"
        ));
        assert!(!link_is_google(
            "https://outlook.office365.com/owa/calendar/x/calendar.ics"
        ));
        assert!(!link_is_google("https://ext.todoist.com/export/ical/todoist"));
        assert!(!link_is_google("https://example.org/cal.ics"));
        assert!(!link_is_google(""));
    }

    #[test]
    fn a_placed_event_keeps_its_calendar_name_colour_and_whether_it_is_google() {
        let mut family = followed(0, "https://calendar.google.com/calendar/ical/family/basic.ics");
        family.name = "가족용".into();
        let mut work = followed(1, "https://outlook.office365.com/owa/calendar/x/calendar.ics");
        work.name = "会社".into();
        work.shown = false;
        let events = vec![(0, ev(30, false)), (1, ev(10, true)), (9, ev(5, false))];
        let placed = collect(&[family.clone(), work.clone()], &events, |_| true);
        assert_eq!(placed.len(), 1, "unticked and unknown calendars stay out");
        assert_eq!(placed[0].name, "가족용");
        assert!(placed[0].google);
        assert_eq!(placed[0].colour, family.colour);
        assert!(family.google());
        assert!(!work.google());
    }

    fn ev(start: i64, all_day: bool) -> Event {
        Event {
            title: format!("e{start}"),
            start,
            end: start + 30,
            all_day,
        }
    }

    #[test]
    fn the_note_comes_within_ten_minutes_of_the_start_and_only_once() {
        let events = [
            ev(1000, false),
            ev(1005, false),
            ev(1011, false),
            ev(990, false),
            ev(1003, true),
        ];
        let mut noted: HashMap<i64, HashSet<String>> = HashMap::new();
        let (first, next) = due_and_next(events.iter(), 1000, &noted);
        assert_eq!(
            first.iter().map(|(start, _)| *start).collect::<Vec<_>>(),
            [1005],
            "not one already begun, too far off or all day"
        );
        assert_eq!(next, Some(1011), "the next note after these");
        noted.entry(1005).or_default().insert("e1005".to_string());
        assert!(due_and_next(events.iter(), 1000, &noted).0.is_empty(), "noted once");
        let later = due_and_next(events.iter(), 1001, &noted).0;
        assert_eq!(
            later.iter().map(|(start, _)| *start).collect::<Vec<_>>(),
            [1011],
            "now 10 minutes away"
        );
    }

    #[test]
    fn the_thread_sleeps_until_the_next_fetch_or_note() {
        let fetch = Duration::from_secs(30 * 60);
        // Nothing followed: no 20-second wake-ups (adding wakes it).
        assert_eq!(next_wait(fetch, false, true, Some(Duration::from_secs(5))), EVERY);
        // Notes off or none coming: only the fetch.
        assert_eq!(next_wait(fetch, true, false, Some(Duration::from_secs(5))), fetch);
        assert_eq!(next_wait(fetch, true, true, None), fetch);
        // A note due sooner wins; a later one does not delay the fetch.
        assert_eq!(
            next_wait(fetch, true, true, Some(Duration::from_secs(600))),
            Duration::from_secs(600)
        );
        assert_eq!(
            next_wait(fetch, true, true, Some(Duration::from_secs(7200))),
            fetch
        );
        // The note wake lands at the start of its minute.
        assert_eq!(seconds_to_minute(1, 0), 60);
        assert_eq!(seconds_to_minute(1, 45), 15);
        assert_eq!(seconds_to_minute(11, 30), 630);
        assert_eq!(seconds_to_minute(0, 30), 0);
    }

    #[test]
    fn an_event_is_on_every_day_it_touches() {
        let d = Day {
            year: 2026,
            month: 12,
            day: 10,
        };
        let midnight = d.number() * DAY_MIN;
        assert!(touches(midnight + 600, midnight + 660, d));
        assert!(
            !touches(midnight + DAY_MIN, midnight + DAY_MIN + 60, d),
            "the next day's"
        );
        assert!(
            !touches(midnight - DAY_MIN, midnight, d),
            "yesterday's all-day event ends at midnight"
        );
        assert!(touches(midnight - 60, midnight + 60, d), "over midnight");
        assert!(touches(midnight, midnight, d), "no length at all");
    }

    fn followed(id: u64, link: &str) -> Feed {
        Feed {
            id,
            name: format!("f{id}"),
            link: link.into(),
            colour: COLOURS[id as usize % COLOURS.len()],
            colour_index: id as usize,
            shown: true,
            count: None,
        }
    }

    fn three() -> State {
        State {
            loaded: true,
            feeds: vec![
                followed(1, "https://a.com/1"),
                followed(2, "https://a.com/2"),
                followed(3, "https://a.com/3"),
            ],
            events: Vec::new(),
            check: Check::Idle,
        }
    }

    fn ids_of(s: &State) -> Vec<(u64, i64)> {
        s.events.iter().map(|(id, e)| (*id, e.start)).collect()
    }

    #[test]
    fn a_calendar_removed_while_fetching_takes_no_one_elses_events() {
        let mut s = three();
        let fetched = vec![
            (1, Ok(vec![ev(10, false)])),
            (2, Ok(vec![ev(20, false)])),
            (3, Ok(vec![ev(30, false)])),
        ];
        drop_feed(&mut s, 1);
        apply(&mut s, fetched);
        assert_eq!(ids_of(&s), [(1, 10), (3, 30)]);
        assert_eq!(
            s.feeds.iter().map(|f| f.count).collect::<Vec<_>>(),
            [Some(1), Some(1)]
        );
    }

    #[test]
    fn a_calendar_that_cant_be_read_keeps_its_last_events() {
        let mut s = three();
        apply(
            &mut s,
            vec![
                (1, Ok(vec![ev(10, false)])),
                (2, Ok(vec![ev(20, false), ev(21, false)])),
            ],
        );
        apply(
            &mut s,
            vec![(1, Err(Check::NoAnswer)), (2, Ok(vec![ev(22, false)]))],
        );
        assert_eq!(ids_of(&s), [(1, 10), (2, 22)]);
        assert_eq!(s.feeds[0].count, Some(1), "still the last count");
    }

    #[test]
    fn removing_a_calendar_leaves_the_others_events() {
        let mut s = three();
        apply(
            &mut s,
            vec![
                (1, Ok(vec![ev(10, false)])),
                (2, Ok(vec![ev(20, false)])),
                (3, Ok(vec![ev(30, false)])),
            ],
        );
        drop_feed(&mut s, 0);
        assert_eq!(ids_of(&s), [(2, 20), (3, 30)]);
        drop_feed(&mut s, 9);
        assert_eq!(s.feeds.len(), 2, "no such calendar: nothing happens");
    }

    #[test]
    fn the_same_link_twice_or_one_too_many_is_refused() {
        let s = three();
        assert_eq!(room_for(&s.feeds, "https://a.com/2"), Err(Check::Already));
        assert_eq!(room_for(&s.feeds, "https://a.com/4"), Ok(()));
        let full: Vec<Feed> = (0..MOST_FEEDS as u64)
            .map(|i| followed(i, &format!("https://b.com/{i}")))
            .collect();
        assert_eq!(room_for(&full, "https://a.com/4"), Err(Check::TooMany));
    }

    #[test]
    fn a_calendars_secret_link_is_never_printed() {
        let f = followed(1, "https://calendar.google.com/private-secret123/basic.ics");
        let shown = format!("{f:?}");
        assert!(
            !shown.contains("secret123") && shown.contains("f1"),
            "{shown}"
        );
    }

    #[test]
    fn each_calendar_gets_a_colour_of_its_own() {
        let feed = |c: usize| Feed {
            id: c as u64,
            name: String::new(),
            link: String::new(),
            colour: COLOURS[c],
            colour_index: c,
            shown: true,
            count: None,
        };
        assert_eq!(free_colour(&[]), 0);
        assert_eq!(free_colour(&[feed(0), feed(2)]), 1);
        let all: Vec<Feed> = (0..COLOURS.len()).map(feed).collect();
        assert_eq!(free_colour(&all), 0);
    }

    #[test]
    fn calendars_kept_before_the_toggles_are_shown() {
        let old: Kept =
            serde_json::from_str(r#"{"name":"Work","link":"sealed","colour":1}"#).unwrap();
        assert!(old.shown, "no field means ticked, as before");
        let off: Kept =
            serde_json::from_str(r#"{"name":"Work","link":"sealed","colour":1,"shown":false}"#)
                .unwrap();
        assert!(!off.shown);
    }

    #[test]
    fn unticking_a_calendar_hides_only_its_events() {
        let mut s = three();
        apply(
            &mut s,
            vec![
                (1, Ok(vec![ev(10, false)])),
                (2, Ok(vec![ev(20, false)])),
                (3, Ok(vec![ev(30, false)])),
            ],
        );
        assert!(toggle_feed(&mut s, 1));
        assert_eq!(shown_ids(&s), HashSet::from([1, 3]));
        let visible: Vec<i64> = s
            .events
            .iter()
            .filter(|(id, _)| shown_ids(&s).contains(id))
            .map(|(_, e)| e.start)
            .collect();
        assert_eq!(visible, [10, 30], "the others stay overlaid");
        assert!(toggle_feed(&mut s, 1), "ticking again brings it back");
        assert_eq!(shown_ids(&s), HashSet::from([1, 2, 3]));
        assert!(!toggle_feed(&mut s, 9), "no such calendar: nothing happens");
    }
}
