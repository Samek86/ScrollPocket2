//! Tooltips for icon-only buttons.
//!
//! A tooltip is drawn at once while the pointer is over its button, below it
//! when there is room and above it otherwise, clamped to the pocket. It adds
//! no hit region, so it never takes a click.

use crate::config::Rgba;
use crate::layout::RectF;
use crate::ui::painter::{Align, Painter, TextStyle};

const PAD_X: f32 = 10.0;
const HEIGHT: f32 = 26.0;
const GAP: f32 = 6.0;
const MARGIN: f32 = 6.0;
const RADIUS: f32 = 8.0;
const TEXT_SIZE: f32 = 11.0;
const ACCENT_W: f32 = 16.0;
const ACCENT_H: f32 = 2.0;
const BG: Rgba = Rgba(0x12, 0x16, 0x1A, 0xF2);
const FG: Rgba = Rgba(0xFF, 0xFF, 0xFF, 0xFF);

fn text_style() -> TextStyle {
    TextStyle {
        size: TEXT_SIZE,
        weight: 500,
        color: FG,
        align: Align::Center,
        ..TextStyle::default()
    }
}

/// The size of a tooltip for `label`, no wider than `bounds`.
pub fn size(p: &Painter, label: &str, bounds: RectF) -> (f32, f32) {
    let max_w = (bounds.w - 2.0 * MARGIN).max(0.0);
    let w = (p.text_width(label, &text_style()) + 2.0 * PAD_X).min(max_w);
    (w, HEIGHT)
}

/// Places a tooltip of `size` below `anchor`, or above it when the bottom has
/// no room, keeping it inside `bounds`.
pub fn place(anchor: RectF, size: (f32, f32), bounds: RectF) -> RectF {
    let w = size.0.min((bounds.w - 2.0 * MARGIN).max(0.0));
    let h = size.1.min((bounds.h - 2.0 * MARGIN).max(0.0));
    let min_x = bounds.x + MARGIN;
    let max_x = (bounds.x + bounds.w - w - MARGIN).max(min_x);
    let x = (anchor.x + (anchor.w - w) / 2.0).clamp(min_x, max_x);

    let below = anchor.y + anchor.h + GAP;
    let above = anchor.y - GAP - h;
    let min_y = bounds.y + MARGIN;
    let max_y = (bounds.y + bounds.h - h - MARGIN).max(min_y);
    let y = if below <= max_y {
        below
    } else if above >= min_y {
        above
    } else {
        below.clamp(min_y, max_y)
    };
    RectF { x, y, w, h }
}

/// Draws `label` as a small dark rounded label next to `anchor`.
pub fn draw(p: &mut Painter, bounds: RectF, anchor: RectF, label: &str) {
    if label.is_empty() {
        return;
    }
    let (w, h) = size(p, label, bounds);
    if w <= 0.0 || h <= 0.0 {
        return;
    }
    let r = place(anchor, (w, h), bounds);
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
    p.text(label, r, &text_style());
}

#[cfg(test)]
mod tests {
    use super::*;

    fn bounds() -> RectF {
        RectF {
            x: 0.0,
            y: 0.0,
            w: 520.0,
            h: 400.0,
        }
    }

    fn button(x: f32, y: f32) -> RectF {
        RectF {
            x,
            y,
            w: 32.0,
            h: 32.0,
        }
    }

    #[test]
    fn a_tooltip_sits_centred_below_its_button() {
        let r = place(button(100.0, 4.0), (80.0, 26.0), bounds());
        assert_eq!((r.x, r.y, r.w, r.h), (76.0, 42.0, 80.0, 26.0));
    }

    #[test]
    fn a_tooltip_flips_above_when_the_bottom_has_no_room() {
        let r = place(button(100.0, 360.0), (80.0, 26.0), bounds());
        assert_eq!(r.y, 328.0);
    }

    #[test]
    fn a_tooltip_clamps_to_the_pocket_sides() {
        let left = place(button(0.0, 4.0), (80.0, 26.0), bounds());
        assert_eq!(left.x, 6.0);
        let right = place(button(500.0, 4.0), (80.0, 26.0), bounds());
        assert_eq!(right.x, 434.0);
    }

    #[test]
    fn a_tooltip_stays_inside_when_neither_side_fits() {
        let tight = RectF {
            x: 0.0,
            y: 0.0,
            w: 100.0,
            h: 60.0,
        };
        let r = place(button(30.0, 20.0), (80.0, 26.0), tight);
        assert!(r.x >= tight.x + MARGIN);
        assert!(r.x + r.w <= tight.x + tight.w - MARGIN);
        assert!(r.y >= tight.y + MARGIN);
        assert!(r.y + r.h <= tight.y + tight.h - MARGIN);
    }
}