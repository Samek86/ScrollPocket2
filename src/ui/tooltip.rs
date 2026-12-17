//! Hover tooltips.
//!
//! The text and size are worked out here; the tooltip's own window
//! (`window::tooltip`) draws them above the pocket. Tab-strip tooltips stay
//! centred under their button; panel tooltips sit at the cursor. Tooltips
//! never take a click and never move to stay inside the pocket.

use crate::config::Rgba;
use crate::layout::RectF;
use crate::ui::painter::{Align, Painter, TextStyle};

/// Space between the text and the left/right edge.
pub const PAD_X: f32 = 10.0;
/// The top-left of a cursor-following tooltip from the cursor (DIP).
pub const CURSOR_OFFSET: (f32, f32) = (14.0, 18.0);
/// Space between a tab-strip button and its anchored tooltip (DIP).
pub const ANCHOR_GAP: f32 = 4.0;
const HEIGHT: f32 = 26.0;
const RADIUS: f32 = 8.0;
const TEXT_SIZE: f32 = 11.0;
const ACCENT_W: f32 = 16.0;
const ACCENT_H: f32 = 2.0;
/// Where an event's colour dot and text start.
const DOT_X: f32 = 14.0;
const EVENT_X: f32 = 22.0;
const BG: Rgba = Rgba(0x12, 0x16, 0x1A, 0xF2);
const FG: Rgba = Rgba(0xFF, 0xFF, 0xFF, 0xFF);

fn label_style() -> TextStyle {
    TextStyle {
        size: TEXT_SIZE,
        weight: 500,
        color: FG,
        align: Align::Center,
        ..TextStyle::default()
    }
}

fn wrapped_style() -> TextStyle {
    TextStyle {
        size: 11.5,
        ellipsis: false,
        ..TextStyle::default()
    }
}

/// The text width a wrapped tooltip uses: its natural one-line width,
/// capped so the whole card (text plus padding) stays within `max_w`.
fn wrapped_text_width(natural: f32, max_w: f32) -> f32 {
    natural
        .max(0.0)
        .min((max_w.max(0.0) - 2.0 * PAD_X).max(1.0))
}

/// The kind of line in a calendar tooltip, for measuring it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RowKind {
    Title,
    Holiday,
    Event,
    More,
}

impl RowKind {
    fn size(self) -> f32 {
        match self {
            RowKind::Title => 11.5,
            RowKind::Holiday | RowKind::Event => 10.5,
            RowKind::More => 9.5,
        }
    }

    fn weight(self) -> u16 {
        match self {
            RowKind::Title => 600,
            _ => 400,
        }
    }

    fn style(self) -> TextStyle {
        TextStyle {
            size: self.size(),
            weight: self.weight(),
            ..TextStyle::default()
        }
    }
}

/// The calendar's hover card: a date, its holidays, up to five events and
/// how many more there are.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct CalendarTip {
    pub title: String,
    pub holidays: Vec<String>,
    pub events: Vec<(Rgba, String)>,
    pub more: Option<String>,
}

impl CalendarTip {
    pub fn is_empty(&self) -> bool {
        self.title.is_empty()
            && self.holidays.is_empty()
            && self.events.is_empty()
            && self.more.is_none()
    }

    /// The width of the longest line plus its padding, capped by `max_w`.
    /// `measure` returns the width of one line's text.
    pub fn width_with(
        &self,
        mut measure: impl FnMut(&str, RowKind) -> f32,
        max_w: f32,
    ) -> f32 {
        let mut w: f32 = 0.0;
        if !self.title.is_empty() {
            w = w.max(PAD_X + measure(&self.title, RowKind::Title) + PAD_X);
        }
        for holiday in &self.holidays {
            w = w.max(PAD_X + measure(holiday, RowKind::Holiday) + PAD_X);
        }
        for (_, event) in &self.events {
            w = w.max(EVENT_X + measure(event, RowKind::Event) + PAD_X);
        }
        if let Some(more) = &self.more {
            w = w.max(EVENT_X + measure(more, RowKind::More) + PAD_X);
        }
        w.min(max_w.max(0.0))
    }

    pub fn height(&self) -> f32 {
        let rows = self.events.len() + usize::from(self.more.is_some());
        34.0 + self.holidays.len() as f32 * 16.0 + rows as f32 * 18.0
    }

    fn measure(&self, p: &Painter, max_w: f32) -> (f32, f32) {
        (
            self.width_with(|s, kind| p.text_width(s, &kind.style()), max_w),
            self.height(),
        )
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum LineKind {
    Title,
    Text,
}

impl LineKind {
    fn style(self) -> TextStyle {
        match self {
            LineKind::Title => TextStyle {
                size: 11.5,
                weight: 600,
                ..TextStyle::default()
            },
            LineKind::Text => TextStyle {
                size: 10.5,
                ..TextStyle::default()
            },
        }
    }
}

/// A plain hover card: a title and lines of detail.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct LinesTip {
    pub title: String,
    pub lines: Vec<String>,
}

impl LinesTip {
    pub fn is_empty(&self) -> bool {
        self.title.is_empty() && self.lines.is_empty()
    }

    /// The width of the longest line plus its padding, capped by `max_w`.
    fn width_with(
        &self,
        mut measure: impl FnMut(&str, LineKind) -> f32,
        max_w: f32,
    ) -> f32 {
        let mut w: f32 = 0.0;
        if !self.title.is_empty() {
            w = w.max(PAD_X + measure(&self.title, LineKind::Title) + PAD_X);
        }
        for line in &self.lines {
            w = w.max(PAD_X + measure(line, LineKind::Text) + PAD_X);
        }
        w.min(max_w.max(0.0))
    }

    pub fn height(&self) -> f32 {
        let title = if self.title.is_empty() { 0.0 } else { 18.0 };
        7.0 + title + self.lines.len() as f32 * 16.0 + 7.0
    }

    fn measure(&self, p: &Painter, max_w: f32) -> (f32, f32) {
        (
            self.width_with(|s, kind| p.text_width(s, &kind.style()), max_w),
            self.height(),
        )
    }
}

/// What a hover tooltip says.
#[derive(Clone, Debug, PartialEq)]
pub enum Tooltip {
    Label(String),
    Calendar(CalendarTip),
    Lines(LinesTip),
    /// A paragraph that wraps instead of ellipsising: the full text of a
    /// settings description that was truncated in its row.
    Wrapped(String),
}

impl Tooltip {
    pub fn is_empty(&self) -> bool {
        match self {
            Tooltip::Label(label) => label.is_empty(),
            Tooltip::Calendar(tip) => tip.is_empty(),
            Tooltip::Lines(tip) => tip.is_empty(),
            Tooltip::Wrapped(text) => text.is_empty(),
        }
    }

    /// Measures the tooltip, no wider than `max_w` (the screen).
    pub fn measure(&self, p: &Painter, max_w: f32) -> MeasuredTooltip {
        let max_w = max_w.max(0.0);
        let (w, h) = match self {
            Tooltip::Label(label) => (
                (p.text_width(label, &label_style()) + 2.0 * PAD_X).min(max_w),
                HEIGHT,
            ),
            Tooltip::Calendar(tip) => tip.measure(p, max_w),
            Tooltip::Lines(tip) => tip.measure(p, max_w),
            Tooltip::Wrapped(text) => {
                let style = wrapped_style();
                let wrap_w = wrapped_text_width(p.text_width(text, &style), max_w);
                let (text_w, text_h) = p.wrapped_size(text, wrap_w, &style);
                (
                    (text_w.ceil() + 2.0 * PAD_X).min(max_w),
                    text_h.ceil() + 14.0,
                )
            }
        };
        MeasuredTooltip {
            content: self.clone(),
            w,
            h,
            anchor: None,
        }
    }
}

/// A tooltip whose size is known, ready to draw in its own window.
#[derive(Clone, Debug, PartialEq)]
pub struct MeasuredTooltip {
    pub content: Tooltip,
    pub w: f32,
    pub h: f32,
    /// The tab-strip button it belongs to, in island DIPs. Anchored tooltips
    /// stay centred under that button instead of following the cursor.
    pub anchor: Option<RectF>,
}

impl MeasuredTooltip {
    pub fn draw(&self, p: &mut Painter) {
        match &self.content {
            Tooltip::Label(label) => self.draw_label(p, label),
            Tooltip::Calendar(tip) => self.draw_calendar(p, tip),
            Tooltip::Lines(tip) => self.draw_lines(p, tip),
            Tooltip::Wrapped(text) => self.draw_wrapped(p, text),
        }
    }

    fn draw_label(&self, p: &mut Painter, label: &str) {
        let r = RectF {
            x: 0.0,
            y: 0.0,
            w: self.w,
            h: self.h,
        };
        p.round_rect(r, RADIUS, BG);
        let accent = p.theme.accent;
        let accent_w = ACCENT_W.min(r.w);
        p.round_rect(
            RectF {
                x: r.x + (r.w - accent_w) / 2.0,
                y: r.y + 1.0,
                w: accent_w,
                h: ACCENT_H,
            },
            ACCENT_H / 2.0,
            Rgba(accent.0, accent.1, accent.2, 0xCC),
        );
        p.text(label, r, &label_style());
    }

    fn draw_wrapped(&self, p: &mut Painter, text: &str) {
        let theme = p.theme.clone();
        let r = RectF {
            x: 0.0,
            y: 0.0,
            w: self.w,
            h: self.h,
        };
        p.round_rect(
            r,
            RADIUS,
            Rgba(theme.tint.0, theme.tint.1, theme.tint.2, 0xF4),
        );
        p.round_rect(
            RectF { h: 1.0, ..r },
            0.5,
            Rgba(theme.text.0, theme.text.1, theme.text.2, 0x28),
        );
        let mut style = wrapped_style();
        style.color = theme.text;
        p.text(
            text,
            RectF {
                x: r.x + PAD_X,
                y: r.y + 7.0,
                w: (r.w - 2.0 * PAD_X).max(0.0),
                h: (r.h - 14.0).max(0.0),
            },
            &style,
        );
    }

    fn draw_lines(&self, p: &mut Painter, tip: &LinesTip) {
        let theme = p.theme.clone();
        let r = RectF {
            x: 0.0,
            y: 0.0,
            w: self.w,
            h: self.h,
        };
        p.round_rect(
            r,
            RADIUS,
            Rgba(theme.tint.0, theme.tint.1, theme.tint.2, 0xF4),
        );
        p.round_rect(
            RectF { h: 1.0, ..r },
            0.5,
            Rgba(theme.text.0, theme.text.1, theme.text.2, 0x28),
        );
        let text_w = (r.w - 2.0 * PAD_X).max(0.0);
        let mut ty = r.y + 7.0;
        if !tip.title.is_empty() {
            let mut style = LineKind::Title.style();
            style.color = theme.text;
            style.ellipsis = true;
            p.text(
                &tip.title,
                RectF {
                    x: r.x + PAD_X,
                    y: ty,
                    w: text_w,
                    h: 17.0,
                },
                &style,
            );
            ty += 18.0;
        }
        let mut style = LineKind::Text.style();
        style.color = theme.text;
        style.ellipsis = true;
        for line in &tip.lines {
            p.text(
                line,
                RectF {
                    x: r.x + PAD_X,
                    y: ty,
                    w: text_w,
                    h: 15.0,
                },
                &style,
            );
            ty += 16.0;
        }
    }

    fn draw_calendar(&self, p: &mut Painter, tip: &CalendarTip) {
        let theme = p.theme.clone();
        let r = RectF {
            x: 0.0,
            y: 0.0,
            w: self.w,
            h: self.h,
        };
        p.round_rect(
            r,
            RADIUS,
            Rgba(theme.tint.0, theme.tint.1, theme.tint.2, 0xF4),
        );
        p.round_rect(
            RectF { h: 1.0, ..r },
            0.5,
            Rgba(theme.text.0, theme.text.1, theme.text.2, 0x28),
        );
        let text_w = (r.w - 2.0 * PAD_X).max(0.0);
        let mut ty = r.y + 7.0;
        p.text(
            &tip.title,
            RectF {
                x: r.x + PAD_X,
                y: ty,
                w: text_w,
                h: 17.0,
            },
            &TextStyle {
                size: RowKind::Title.size(),
                weight: RowKind::Title.weight(),
                color: theme.text,
                ellipsis: true,
                ..TextStyle::default()
            },
        );
        ty += 18.0;
        for holiday in &tip.holidays {
            p.text(
                holiday,
                RectF {
                    x: r.x + PAD_X,
                    y: ty,
                    w: text_w,
                    h: 15.0,
                },
                &TextStyle {
                    size: RowKind::Holiday.size(),
                    color: Rgba(0xFF, 0x8B, 0x85, 0xFF),
                    ellipsis: true,
                    ..TextStyle::default()
                },
            );
            ty += 16.0;
        }
        for (colour, line) in &tip.events {
            p.circle(r.x + DOT_X, ty + 7.0, 2.5, *colour);
            p.text(
                line,
                RectF {
                    x: r.x + EVENT_X,
                    y: ty,
                    w: (r.w - EVENT_X - PAD_X).max(0.0),
                    h: 17.0,
                },
                &TextStyle {
                    size: RowKind::Event.size(),
                    color: theme.text,
                    ellipsis: true,
                    ..TextStyle::default()
                },
            );
            ty += 18.0;
        }
        if let Some(more) = &tip.more {
            p.text(
                more,
                RectF {
                    x: r.x + EVENT_X,
                    y: ty,
                    w: (r.w - EVENT_X - PAD_X).max(0.0),
                    h: 15.0,
                },
                &TextStyle {
                    size: RowKind::More.size(),
                    color: theme.subtext,
                    ..TextStyle::default()
                },
            );
        }
    }
}

/// The top-left of a tooltip for `cursor` (screen pixels). Never clamped:
/// the tooltip may leave the pocket or the screen.
pub fn place_at(cursor: (i32, i32), offset: (i32, i32)) -> (i32, i32) {
    (cursor.0 + offset.0, cursor.1 + offset.1)
}

/// The top-left of a cursor-following tooltip at `scale`. Never clamped.
pub fn place_at_cursor(cursor: (i32, i32), scale: f32) -> (i32, i32) {
    place_at(
        cursor,
        (
            (CURSOR_OFFSET.0 * scale).round() as i32,
            (CURSOR_OFFSET.1 * scale).round() as i32,
        ),
    )
}

/// The top-left of a tooltip `w` pixels wide, centred below `anchor` (a
/// screen rectangle `(x, y, w, h)` in pixels) with `gap` pixels between.
/// Never clamped: the tooltip may leave the pocket or the screen.
pub fn place_anchored(anchor: (f32, f32, f32, f32), w: i32, gap: f32) -> (i32, i32) {
    let x = anchor.0 + (anchor.2 - w as f32) / 2.0;
    let y = anchor.1 + anchor.3 + gap;
    (x.round() as i32, y.round() as i32)
}

/// Icon-button rects recorded while drawing. The pointer is remembered
/// across frames; `clear` only drops the rects from the last draw.
#[derive(Clone, Debug)]
pub struct IconTips<T> {
    rects: Vec<(RectF, T)>,
    pointer: (f32, f32),
    inside: bool,
}

impl<T> Default for IconTips<T> {
    fn default() -> Self {
        Self {
            rects: Vec::new(),
            pointer: (0.0, 0.0),
            inside: false,
        }
    }
}

impl<T: Copy + PartialEq> IconTips<T> {
    pub fn clear(&mut self) {
        self.rects.clear();
    }

    pub fn push(&mut self, rect: RectF, tip: T) {
        self.rects.push((rect, tip));
    }

    /// True when the tip under the pointer changed.
    pub fn hover(&mut self, x: f32, y: f32) -> bool {
        let before = self.current();
        self.pointer = (x, y);
        self.inside = true;
        self.current() != before
    }

    /// True when a tip was showing.
    pub fn leave(&mut self) -> bool {
        let had = self.current().is_some();
        self.inside = false;
        had
    }

    /// The topmost icon under the pointer. Later rects win, matching hits.
    pub fn current(&self) -> Option<T> {
        if !self.inside {
            return None;
        }
        self.rects
            .iter()
            .rev()
            .find(|(rect, _)| rect.contains(self.pointer.0, self.pointer.1))
            .map(|(_, tip)| *tip)
    }
}

/// A one-line tooltip, or nothing when `text` is empty.
pub fn measure_label(p: &Painter, text: &str, max_w: f32) -> Option<MeasuredTooltip> {
    if text.is_empty() {
        None
    } else {
        Some(Tooltip::Label(text.to_string()).measure(p, max_w))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_calendars_width_is_its_longest_measured_line_plus_padding() {
        let event = "a long event line";
        let more = "+3 more";
        let tip = CalendarTip {
            title: "date".into(),
            holidays: vec!["holiday".into()],
            events: vec![(Rgba(1, 2, 3, 0xFF), event.into())],
            more: Some(more.into()),
        };
        let w = tip.width_with(|s, _| s.chars().count() as f32, 1000.0);
        let expected = (PAD_X + "date".len() as f32 + PAD_X)
            .max(PAD_X + "holiday".len() as f32 + PAD_X)
            .max(EVENT_X + event.len() as f32 + PAD_X)
            .max(EVENT_X + more.len() as f32 + PAD_X);
        assert_eq!(w, expected);
    }

    #[test]
    fn a_calendars_width_is_capped_by_the_screen() {
        let tip = CalendarTip {
            title: "a very long date title".into(),
            ..CalendarTip::default()
        };
        assert_eq!(tip.width_with(|s, _| s.chars().count() as f32, 30.0), 30.0);
    }

    #[test]
    fn an_empty_calendar_tip_has_nothing_to_show() {
        assert!(CalendarTip::default().is_empty());
        assert!(Tooltip::Label(String::new()).is_empty());
    }

    #[test]
    fn a_tooltip_sits_below_and_right_of_the_cursor_without_clamping() {
        assert_eq!(place_at((100, 200), (14, 18)), (114, 218));
        assert_eq!(place_at((1910, 1070), (14, 18)), (1924, 1088));
        assert_eq!(place_at((-20, 5), (14, 18)), (-6, 23));
        assert_eq!(place_at_cursor((100, 200), 1.0), (114, 218));
        assert_eq!(place_at_cursor((100, 200), 2.0), (128, 236));
    }

    #[test]
    fn an_anchored_tooltip_is_centred_under_its_button_and_below_it() {
        assert_eq!(
            place_anchored((200.0, 40.0, 100.0, 30.0), 80, 4.0),
            (210, 74)
        );
        // An odd pixel left over rounds to the nearest one.
        assert_eq!(place_anchored((0.0, 0.0, 31.0, 20.0), 10, 4.0), (11, 24));
    }

    #[test]
    fn an_anchored_tooltip_is_never_clamped_to_the_screen() {
        assert_eq!(
            place_anchored((-50.0, 1000.0, 20.0, 30.0), 100, 4.0),
            (-90, 1034)
        );
    }

    #[test]
    fn a_lines_tooltip_is_as_wide_as_its_longest_line_and_capped() {
        let tip = LinesTip {
            title: "title".into(),
            lines: vec!["a longer line".into(), "x".into()],
        };
        let w = tip.width_with(|s, _| s.chars().count() as f32, 1000.0);
        assert_eq!(w, PAD_X + "a longer line".len() as f32 + PAD_X);
        assert_eq!(tip.width_with(|s, _| s.chars().count() as f32, 20.0), 20.0);
        assert_eq!(tip.height(), 7.0 + 18.0 + 2.0 * 16.0 + 7.0);
        assert!(Tooltip::Lines(LinesTip::default()).is_empty());
    }

    #[test]
    fn a_wrapped_tooltip_caps_its_text_width_inside_the_card() {
        assert_eq!(wrapped_text_width(120.0, 420.0), 120.0);
        assert_eq!(wrapped_text_width(900.0, 420.0), 420.0 - 2.0 * PAD_X);
        assert_eq!(wrapped_text_width(900.0, 10.0), 1.0);
        assert!(Tooltip::Wrapped(String::new()).is_empty());
    }

    fn rect(x: f32, y: f32) -> RectF {
        RectF { x, y, w: 10.0, h: 10.0 }
    }

    #[test]
    fn the_later_icon_rect_wins_when_they_overlap() {
        let mut tips = IconTips::default();
        tips.push(rect(0.0, 0.0), "first");
        tips.push(rect(5.0, 5.0), "second");
        assert!(tips.hover(6.0, 6.0));
        assert_eq!(tips.current(), Some("second"));
    }

    #[test]
    fn a_pointer_outside_every_icon_has_no_tip() {
        let mut tips = IconTips::default();
        tips.push(rect(0.0, 0.0), "only");
        assert!(!tips.hover(40.0, 40.0));
        assert_eq!(tips.current(), None);
        assert!(tips.hover(2.0, 2.0));
        assert!(tips.hover(40.0, 40.0));
        assert_eq!(tips.current(), None);
    }

    #[test]
    fn hovering_the_same_icon_again_does_not_ask_for_a_redraw() {
        let mut tips = IconTips::default();
        tips.push(rect(0.0, 0.0), "only");
        assert!(tips.hover(2.0, 2.0));
        assert!(!tips.hover(3.0, 3.0));
    }

    #[test]
    fn leaving_an_icon_asks_for_a_redraw_only_when_a_tip_was_showing() {
        let mut tips = IconTips::default();
        tips.push(rect(0.0, 0.0), "only");
        assert!(!tips.leave());
        tips.hover(2.0, 2.0);
        assert!(tips.leave());
        assert_eq!(tips.current(), None);
    }

    #[test]
    fn a_new_rect_replaces_the_tip_under_a_pointer_that_stayed_put() {
        let mut tips = IconTips::default();
        tips.push(rect(0.0, 0.0), "old");
        tips.hover(2.0, 2.0);
        tips.clear();
        tips.push(rect(0.0, 0.0), "new");
        assert_eq!(tips.current(), Some("new"));
    }
}
