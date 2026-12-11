//! The row of panel tabs at the top of the expanded island.

use crate::layout::RectF;
use crate::panels::PanelId;
use crate::ui::hit::{Action, HitRegion};
use crate::ui::painter::Painter;

pub const TAB_ROW_HEIGHT: f32 = 40.0;
const TAB_SIZE: f32 = 32.0;
const TAB_GAP: f32 = 4.0;

/// Kept free on both sides of the tabs.
const SIDE: f32 = 44.0;

/// Where `tabs` tabs go: the first one's left edge, and how far it is from
/// one to the next. Many move closer together.
fn row(full: RectF, tabs: usize) -> (f32, f32) {
    let n = tabs.max(1) as f32;
    let step = ((full.w - 2.0 * SIDE) / n).min(TAB_SIZE + TAB_GAP);
    (full.x + (full.w - n * step) / 2.0, step)
}

/// The panel area below the tab row.
pub fn content_area(full: RectF) -> RectF {
    RectF { x: full.x + 16.0, y: full.y + TAB_ROW_HEIGHT + 6.0, w: full.w - 32.0, h: full.h - TAB_ROW_HEIGHT - 18.0 }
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
    content_area(full)
}

#[cfg(test)]
mod tests {
    use super::*;


    #[test]
    fn many_tabs_move_together_and_few_dont_spread() {
        let full = RectF { x: 10.0, y: 0.0, w: 520.0, h: 260.0 };
        let (x, step) = row(full, 14);
        assert!(step > 28.0 && step < TAB_SIZE && x >= 10.0 + SIDE);
        assert_eq!(row(full, 4).1, TAB_SIZE + TAB_GAP);
    }

    #[test]
    fn large_islands_give_their_panels_the_extra_room() {
        for (w, h) in [(900.0, 500.0), (1200.0, 800.0)] {
            let area = content_area(RectF { x: 0.0, y: 0.0, w, h });
            assert_eq!((area.x, area.y, area.w, area.h), (16.0, 46.0, w - 32.0, h - 58.0));
            assert!(area.h >= 442.0);
        }
    }
}
