//! The analog face, shared by the tab and the desktop clock.

use chrono::{DateTime, Datelike, Local, Timelike};
use windows::Foundation::Numerics::Vector2;

use super::{ClockAngles, digital_date, digital_time};
use crate::config::{Rgba, Theme};
use crate::layout::RectF;
use crate::ui::painter::{Align, Painter, TextStyle};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FaceOptions {
    pub numbers: bool,
    pub date: bool,
    pub second_hand: bool,
    pub smooth: bool,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FaceColors {
    pub face: Rgba,
    pub ring: Rgba,
    pub ticks: Rgba,
    pub hour: Rgba,
    pub minute: Rgba,
    pub second: Rgba,
    pub text: Rgba,
    pub date_bg: Rgba,
}

impl FaceColors {
    pub fn from_theme(theme: &Theme) -> FaceColors {
        let text = theme.text;
        FaceColors {
            face: Rgba(text.0, text.1, text.2, 0x10),
            ring: Rgba(text.0, text.1, text.2, 0x38),
            ticks: Rgba(text.0, text.1, text.2, 0xB0),
            hour: text,
            minute: text,
            second: theme.accent,
            text,
            date_bg: Rgba(text.0, text.1, text.2, 0x18),
        }
    }

    pub fn desktop() -> FaceColors {
        FaceColors {
            face: Rgba(24, 26, 30, 225),
            ring: Rgba(255, 255, 255, 70),
            ticks: Rgba(255, 255, 255, 190),
            hour: Rgba(255, 255, 255, 255),
            minute: Rgba(225, 225, 225, 255),
            second: Rgba(64, 156, 255, 255),
            text: Rgba(255, 255, 255, 255),
            date_bg: Rgba(0, 0, 0, 90),
        }
    }
}

fn point(cx: f32, cy: f32, angle: f32, radius: f32) -> Vector2 {
    let a = angle.to_radians();
    Vector2 { x: cx + a.sin() * radius, y: cy - a.cos() * radius }
}

fn hand(p: &mut Painter, cx: f32, cy: f32, angle: f32, length: f32, tail: f32, width: f32, color: Rgba) {
    let a = angle.to_radians();
    let (dx, dy) = (a.sin(), -a.cos());
    p.stroke(
        &[
            Vector2 { x: cx - dx * tail, y: cy - dy * tail },
            Vector2 { x: cx + dx * length, y: cy + dy * length },
        ],
        width,
        color,
    );
}

/// Draws the face into `rect` (a square is expected; the smaller side wins).
pub fn draw_face(
    p: &mut Painter,
    rect: RectF,
    now: &DateTime<Local>,
    options: FaceOptions,
    colors: &FaceColors,
) {
    let radius = (rect.w.min(rect.h) / 2.0 - 2.0).max(4.0);
    let (cx, cy) = (rect.x + rect.w / 2.0, rect.y + rect.h / 2.0);
    p.circle(cx, cy, radius, colors.ring);
    p.circle(cx, cy, (radius - 2.0).max(1.0), colors.face);

    for tick in 0..60 {
        let major = tick % 5 == 0;
        let angle = tick as f32 * 6.0;
        let outer = radius - 5.0;
        let inner = outer - if major { radius * 0.10 } else { radius * 0.045 };
        p.stroke(
            &[point(cx, cy, angle, inner), point(cx, cy, angle, outer)],
            if major { 1.6 } else { 0.8 },
            colors.ticks,
        );
    }

    if options.numbers {
        for number in 1..=12 {
            let angle = number as f32 * 30.0;
            let at = point(cx, cy, angle, radius * 0.70);
            let size = (radius * 0.17).clamp(8.0, 21.0);
            let box_w = size * 1.8;
            p.text(
                &number.to_string(),
                RectF { x: at.x - box_w / 2.0, y: at.y - size * 0.72, w: box_w, h: size * 1.45 },
                &TextStyle {
                    size,
                    weight: if number % 3 == 0 { 600 } else { 400 },
                    color: colors.text,
                    align: Align::Center,
                    ..TextStyle::default()
                },
            );
        }
    }

    if options.date {
        let label = format!("{}/{}", now.month(), now.day());
        let w = radius * 0.62;
        let h = (radius * 0.22).clamp(14.0, 23.0);
        let r = RectF { x: cx - w / 2.0, y: cy + radius * 0.40, w, h };
        p.round_rect(r, 3.0, colors.date_bg);
        p.text(
            &label,
            r,
            &TextStyle {
                size: (h * 0.62).clamp(8.0, 13.0),
                weight: 600,
                color: colors.text,
                align: Align::Center,
                ..TextStyle::default()
            },
        );
    }

    let millis = if options.smooth { now.timestamp_subsec_millis() } else { 0 };
    let angles = ClockAngles::at_precise(now.hour(), now.minute(), now.second(), millis);
    hand(p, cx, cy, angles.hour, radius * 0.48, radius * 0.10, (radius * 0.055).clamp(2.5, 6.0), colors.hour);
    hand(p, cx, cy, angles.minute, radius * 0.68, radius * 0.12, (radius * 0.035).clamp(1.8, 4.0), colors.minute);
    if options.second_hand {
        hand(p, cx, cy, angles.second, radius * 0.78, radius * 0.18, 1.3, colors.second);
        p.circle(cx, cy, (radius * 0.035).clamp(2.0, 4.0), colors.second);
    } else {
        p.circle(cx, cy, (radius * 0.035).clamp(2.0, 4.0), colors.hour);
    }
}

/// The digital line under the face, for the tab and the desktop clock.
pub fn draw_digital(p: &mut Painter, rect: RectF, now: &DateTime<Local>, color: Rgba, size: f32) {
    p.text(
        &digital_time(now),
        RectF { h: size * 1.35, ..rect },
        &TextStyle {
            size,
            weight: 600,
            color,
            align: Align::Center,
            mono: true,
            ..TextStyle::default()
        },
    );
    p.text(
        &digital_date(now),
        RectF { y: rect.y + size * 1.45, h: size * 0.95, ..rect },
        &TextStyle {
            size: (size * 0.44).max(10.0),
            color,
            align: Align::Center,
            ..TextStyle::default()
        },
    );
}