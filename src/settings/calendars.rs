//! Settings' "Your calendars": following a calendar by its secret link, with
//! the steps to find that link at Google Calendar, Outlook and Todoist.

use crate::calendar::feeds::{self, Check, Feed};
use crate::config::Rgba;
use crate::i18n::{self, key};
use crate::layout::RectF;
use crate::ui::painter::{
    Align, Painter, TextStyle, draw_label_button, label_button_width_for,
};

/// Where the link is found: the name, the settings page, and the steps.
pub struct Provider {
    pub name: &'static str,
    pub page: &'static str,
    pub steps: [&'static str; 3], // i18n keys
}

pub const PROVIDERS: [Provider; 3] = [
    Provider {
        name: "Google",
        page: "https://calendar.google.com/calendar/r/settings",
        steps: [
            key::CALSUB_GOOGLE_1,
            key::CALSUB_GOOGLE_2,
            key::CALSUB_GOOGLE_3,
        ],
    },
    Provider {
        name: "Outlook",
        page: "https://outlook.live.com/calendar/0/options/calendar/SharedCalendars",
        steps: [
            key::CALSUB_OUTLOOK_1,
            key::CALSUB_OUTLOOK_2,
            key::CALSUB_OUTLOOK_3,
        ],
    },
    Provider {
        name: "Todoist",
        page: "https://app.todoist.com/app/settings/integrations",
        steps: [
            key::CALSUB_TODOIST_1,
            key::CALSUB_TODOIST_2,
            key::CALSUB_TODOIST_3,
        ],
    },
];

const GOOD: Rgba = Rgba(0x5E, 0xD6, 0x7E, 0xFF);
const TROUBLE: Rgba = Rgba(0xFF, 0xC4, 0x4D, 0xFF);
const LINE_H: f32 = 20.0;
const FEED_H: f32 = 30.0;
/// From the row's top to the provider choice.
const FIRST: f32 = 58.0;
/// The part above the list of calendars.
const ABOVE_LIST: f32 = 236.0;

/// What a press does here.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum CalHit {
    Provider(usize),
    Open(usize),
    Paste,
    Remove(usize),
}

/// The row's height with `feeds` calendars followed.
pub fn height(feeds: usize) -> f32 {
    ABOVE_LIST + feeds as f32 * FEED_H + 12.0
}

/// What the last link added came to, and in what colour.
pub fn words(language: i18n::Language, c: &Check) -> (String, Option<Rgba>) {
    match c {
        Check::Idle => (i18n::text_in(language, key::CALSUB_IDLE).into(), None),
        Check::Checking => (i18n::text_in(language, key::CALSUB_CHECKING).into(), None),
        Check::Found { name, events } => (
            i18n::fill_in(
                language,
                key::CALSUB_FOUND,
                &[
                    ("name", name),
                    ("n", &events.to_string()),
                    ("unit", i18n::text_in(language, if *events == 1 { key::CALSUB_EVENT_ONE } else { key::CALSUB_EVENT_MANY })),
                ],
            ),
            Some(GOOD),
        ),
        Check::NotALink => (i18n::text_in(language, key::CALSUB_NOT_A_LINK).into(), Some(TROUBLE)),
        Check::NotCalendar => (i18n::text_in(language, key::CALSUB_NOT_CALENDAR).into(), Some(TROUBLE)),
        Check::NoAnswer => (i18n::text_in(language, key::CALSUB_NO_ANSWER).into(), Some(TROUBLE)),
        Check::Already => (i18n::text_in(language, key::CALSUB_ALREADY).into(), None),
        Check::TooMany => (
            i18n::fill_in(language, key::CALSUB_TOO_MANY, &[("n", &feeds::MOST_FEEDS.to_string())]),
            Some(TROUBLE),
        ),
    }
}

/// How a followed calendar is doing.
fn state_of(language: i18n::Language, f: &Feed) -> String {
    match f.count {
        Some(n) => i18n::fill_in(
            language,
            key::CALSUB_EVENTS,
            &[
                ("n", &n.to_string()),
                ("unit", i18n::text_in(language, if n == 1 { key::CALSUB_EVENT_ONE } else { key::CALSUB_EVENT_MANY })),
            ],
        ),
        None => i18n::text_in(language, key::CALSUB_NOT_READ).into(),
    }
}

fn faint(text: Rgba, a: u8) -> Rgba {
    Rgba(text.0, text.1, text.2, a)
}

/// Secondary text with the light-background alpha floor (WCAG AA).
fn secondary(p: &Painter, a: u8) -> Rgba {
    faint(p.theme.text, super::palette::secondary_alpha(p.theme.is_light(), a))
}

/// The state colours are bright for a dark window; on the light one they
/// need a darker shade to stay readable.
fn on_light(c: Rgba) -> Rgba {
    if c == GOOD {
        Rgba(0x1F, 0x7A, 0x3D, 0xFF)
    } else if c == TROUBLE {
        Rgba(0x8A, 0x5A, 0x00, 0xFF)
    } else {
        c
    }
}

/// Draws the part below the row's label; `chosen` is the provider shown.
pub fn draw(p: &mut Painter, r: RectF, language: i18n::Language, chosen: usize, hits: &mut Vec<(RectF, CalHit)>, button: &mut dyn FnMut(&mut Painter, f32, f32, &str) -> RectF) {
    let x0 = r.x + 18.0;
    let mut x = x0;
    let y = r.y + FIRST;
    for (i, pr) in PROVIDERS.iter().enumerate() {
        let on = i == chosen;
        let st = TextStyle { size: 12.0, weight: if on { 600 } else { 400 }, color: if on { p.theme.text } else { secondary(p, 0xA8) }, align: Align::Center, ..TextStyle::default() };
        let w = label_button_width_for(p, pr.name, &st, 13.0, false);
        let s = RectF { x, y, w, h: 28.0 };
        p.round_rect(s, 14.0, faint(p.theme.text, if on { 0x2A } else { 0x10 }));
        draw_label_button(p, s, pr.name, &st);
        hits.push((s, CalHit::Provider(i)));
        x += s.w + 6.0;
    }
    let pr = &PROVIDERS[chosen.min(PROVIDERS.len() - 1)];
    let step = TextStyle { size: 12.0, color: faint(p.theme.text, 0xD8), ..TextStyle::default() };
    for (k, s) in pr.steps.iter().enumerate() {
        p.text(&format!("{}.  {}", k + 1, i18n::text_in(language, s)), RectF { x: x0, y: y + 40.0 + k as f32 * LINE_H, w: r.w - 36.0, h: LINE_H }, &step);
    }
    let by = y + 40.0 + 3.0 * LINE_H + 8.0;
    let open = button(p, x0, by, &i18n::fill_in(language, key::CALSUB_OPEN, &[("name", pr.name)]));
    hits.push((open, CalHit::Open(chosen)));
    let paste = button(p, open.x + open.w + 10.0, by, i18n::text_in(language, key::CALSUB_PASTE));
    hits.push((paste, CalHit::Paste));
    let (said, colour) = words(language, &feeds::check());
    let colour = colour.map(|c| if p.theme.is_light() { on_light(c) } else { c });
    let st = TextStyle { size: 12.0, weight: if colour.is_some() { 600 } else { 400 }, color: colour.unwrap_or_else(|| secondary(p, 0x88)), ..TextStyle::default() };
    p.text(&said, RectF { x: x0, y: by + 40.0, w: r.w - 36.0, h: LINE_H }, &st);
    let mut fy = r.y + ABOVE_LIST;
    for (i, f) in feeds::feeds().iter().enumerate() {
        let line = RectF { x: x0, y: fy, w: r.w - 36.0, h: FEED_H };
        p.circle(line.x + 5.0, line.y + FEED_H / 2.0, 4.0, f.colour);
        let name = TextStyle { size: 12.5, weight: 600, color: faint(p.theme.text, 0xFF), ellipsis: true, ..TextStyle::default() };
        p.text(&f.name, RectF { x: line.x + 18.0, w: line.w * 0.5, ..line }, &name);
        let soft = TextStyle { size: 12.0, color: secondary(p, 0x88), align: Align::Right, ..TextStyle::default() };
        p.text(&state_of(language, f), RectF { x: line.x + line.w * 0.5, w: line.w * 0.5 - 36.0, ..line }, &soft);
        let x = RectF { x: line.x + line.w - 28.0, w: 28.0, ..line };
        p.icon('\u{E711}', x, 10.0, faint(p.theme.text, 0xA8));
        hits.push((x, CalHit::Remove(i)));
        fy += FEED_H;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    #[ignore = "pictures to look at"]
    fn look_calendars() {
        let ev = |start: i64| crate::calendar::ics::Event { title: String::new(), start, end: start, all_day: false };
        feeds::pretend(&["Work", "Todoist"], vec![(0, ev(0)), (0, ev(1)), (1, ev(2))]);
        crate::ui::painter::shot::take("settings-calendars", 640, height(2) as u32, |p| {
            let mut hits = Vec::new();
            let mut button = |p: &mut Painter, x: f32, y: f32, label: &str| {
                let style = TextStyle { size: 12.0, weight: 600, color: faint(p.theme.text, 0xFF), align: Align::Center, ..TextStyle::default() };
                let b = RectF {
                    x,
                    y,
                    w: label_button_width_for(p, label, &style, 13.0, false),
                    h: 30.0,
                };
                p.round_rect(b, 15.0, faint(p.theme.text, 0x1C));
                draw_label_button(p, b, label, &style);
                b
            };
            draw(p, RectF { x: 0.0, y: 0.0, w: 640.0, h: height(2) }, i18n::Language::Ja, 0, &mut hits, &mut button);
        });
    }

    #[test]
    fn each_provider_opens_its_own_settings_over_https() {
        for p in &PROVIDERS {
            assert!(p.page.starts_with("https://"), "{}", p.name);
            assert!(p.steps.iter().all(|s| !s.is_empty()));
        }
        assert!(i18n::text_in(i18n::Language::En, PROVIDERS[2].steps[1]).contains("Calendar Subscription URL"));
    }

    #[test]
    fn what_a_link_came_to_is_said_plainly() {
        assert_eq!(
            words(i18n::Language::Ja, &Check::Found { name: "Work".into(), events: 12 }).0,
            i18n::fill_in(i18n::Language::Ja, key::CALSUB_FOUND, &[("name", "Work"), ("n", "12"), ("unit", i18n::text_in(i18n::Language::Ja, key::CALSUB_EVENT_MANY))])
        );
        assert!(words(i18n::Language::Ja, &Check::Found { name: "W".into(), events: 1 }).0.contains('1'));
        assert_eq!(words(i18n::Language::Ja, &Check::NotCalendar).1, Some(TROUBLE));
        assert_eq!(words(i18n::Language::Ja, &Check::Idle).1, None);
        assert_eq!(height(0) + 2.0 * FEED_H, height(2));
    }
}
