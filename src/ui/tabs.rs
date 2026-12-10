//! The row of panel tabs at the top of the expanded island.

use crate::layout::RectF;
use crate::panels::PanelId;
use crate::ui::hit::{Action, HitRegion};
use crate::config::Rgba;
use crate::ui::painter::{Align, Painter, TextStyle};

pub const TAB_ROW_HEIGHT: f32 = 40.0;
const TAB_SIZE: f32 = 32.0;
const TAB_GAP: f32 = 4.0;

/// Kept free on both sides of the tabs: an arrow to update with fits there.
const SIDE: f32 = 44.0;

const UPDATE_W: f32 = 64.0;
const ARROW_W: f32 = 24.0;
const INK: Rgba = Rgba(0x10, 0x10, 0x12, 0xFF);

/// Where `tabs` tabs go: the first one's left edge, and how far it is from
/// one to the next. Many move closer together.
fn row(full: RectF, tabs: usize) -> (f32, f32) {
    let n = tabs.max(1) as f32;
    let step = ((full.w - 2.0 * SIDE) / n).min(TAB_SIZE + TAB_GAP);
    (full.x + (full.w - n * step) / 2.0, step)
}

/// The update button's place right of `tabs` tabs: a word, or only an arrow
/// where there is little room.
fn update_place(full: RectF, tabs: usize) -> RectF {
    let free = row(full, tabs).0 - full.x - 14.0;
    let w = if free >= UPDATE_W + 4.0 { UPDATE_W } else { ARROW_W };
    RectF { x: full.x + full.w - 14.0 - w, y: full.y + 11.0, w, h: 24.0 }
}

/// A new version can be put in place.
pub fn draw_update(p: &mut Painter, full: RectF, tabs: usize, hits: &mut Vec<HitRegion>) {
    let r = update_place(full, tabs);
    let accent = p.theme.accent;
    p.round_rect(r, r.h / 2.0, accent);
    if r.w < UPDATE_W {
        p.icon('\u{E896}', r, 11.0, INK);
    } else {
        p.text("Update", r, &TextStyle { size: 11.5, weight: 700, color: INK, align: Align::Center, ..TextStyle::default() });
    }
    hits.push(HitRegion { rect: r, action: Action::Update, drag: false });
}

/// Draws tab icons centred in the top row (the active one bright with a dot
/// under it) and returns the remaining area.
pub fn draw_tabs(p: &mut Painter, full: RectF, order: &[PanelId], active: PanelId, hits: &mut Vec<HitRegion>) -> RectF {
    let (mut x, step) = row(full, order.len());
    let y = full.y + (TAB_ROW_HEIGHT - TAB_SIZE) / 2.0 + 4.0;
    let theme = p.theme.clone();
    for &id in order {
        let r = RectF { x, y, w: step, h: TAB_SIZE };
        let selected = id == active;
        let color = if selected { theme.text } else { theme.subtext };
        p.icon(id.glyph(), RectF { h: TAB_SIZE - 6.0, ..r }, 15.0, color);
        if selected {
            p.round_rect(RectF { x: r.x + step / 2.0 - 2.0, y: r.y + TAB_SIZE - 6.0, w: 4.0, h: 4.0 }, 1.0, theme.text);
        }
        hits.push(HitRegion { rect: r, action: Action::SelectTab(id), drag: false });
        x += step;
    }
    RectF { x: full.x + 16.0, y: full.y + TAB_ROW_HEIGHT + 6.0, w: full.w - 32.0, h: full.h - TAB_ROW_HEIGHT - 18.0 }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_update_button_stays_clear_of_the_tabs() {
        let full = |w| RectF { x: 0.0, y: 0.0, w, h: 260.0 };
        for (w, n) in [(560.0, 14), (520.0, 14), (800.0, 14), (520.0, 6), (520.0, 1)] {
            let (x, step) = row(full(w), n);
            let r = update_place(full(w), n);
            assert!(r.x >= x + n as f32 * step && r.x + r.w <= w, "{w} {n}");
        }
        assert_eq!(update_place(full(560.0), 6).w, UPDATE_W);
    }

    #[test]
    fn many_tabs_move_together_and_few_dont_spread() {
        let full = RectF { x: 10.0, y: 0.0, w: 520.0, h: 260.0 };
        let (x, step) = row(full, 14);
        assert!(step > 28.0 && step < TAB_SIZE && x >= 10.0 + SIDE);
        assert_eq!(row(full, 4).1, TAB_SIZE + TAB_GAP);
    }
}
