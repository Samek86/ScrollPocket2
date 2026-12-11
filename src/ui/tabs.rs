//! The row of panel tabs at the top of the expanded island.
//!
//! A few tabs sit centred with room around them. When there are too many for
//! the island, the row becomes a scrolling strip with arrows at both ends.

use crate::layout::RectF;
use crate::panels::PanelId;
use crate::ui::hit::{Action, HitRegion};
use crate::ui::painter::Painter;

pub const TAB_ROW_HEIGHT: f32 = 40.0;
const TAB_SIZE: f32 = 32.0;
const TAB_GAP: f32 = 4.0;
/// Below this, the row scrolls instead of squeezing further.
const MIN_TAB: f32 = 28.0;

/// Kept free on both sides of the tabs.
const SIDE: f32 = 44.0;

/// The scroll state of the tab strip, kept by `App`.
#[derive(Clone, Copy, Debug)]
pub struct TabBar {
    pub offset: f32,
    pub max: f32,
    /// Bring the active tab into view on the next draw (after Ctrl+Tab or a
    /// click). Set again when the order changes.
    pub ensure_active: bool,
}

impl Default for TabBar {
    fn default() -> Self {
        TabBar {
            offset: 0.0,
            max: 0.0,
            ensure_active: true,
        }
    }
}

/// Where `tabs` tabs go when they fit: the first one's left edge, and how far
/// it is from one to the next. Many move closer together.
fn row(full: RectF, tabs: usize) -> (f32, f32) {
    let n = tabs.max(1) as f32;
    let step = ((full.w - 2.0 * SIDE) / n).min(TAB_SIZE + TAB_GAP);
    (full.x + (full.w - n * step) / 2.0, step)
}

/// The panel area below the tab row.
pub fn content_area(full: RectF) -> RectF {
    RectF {
        x: full.x + 16.0,
        y: full.y + TAB_ROW_HEIGHT + 6.0,
        w: full.w - 32.0,
        h: full.h - TAB_ROW_HEIGHT - 18.0,
    }
}

fn visible_part(r: RectF, clip: RectF) -> Option<RectF> {
    let left = r.x.max(clip.x);
    let right = (r.x + r.w).min(clip.x + clip.w);
    (right > left).then_some(RectF {
        x: left,
        w: right - left,
        ..r
    })
}

/// Draws tab icons centred in the top row (the active one bright with a dot
/// under it) and returns the remaining area.
pub fn draw_tabs(
    p: &mut Painter,
    full: RectF,
    order: &[PanelId],
    active: PanelId,
    bar: &mut TabBar,
    hits: &mut Vec<HitRegion>,
) -> RectF {
    let (mut x, step) = row(full, order.len());
    let y = full.y + (TAB_ROW_HEIGHT - TAB_SIZE) / 2.0 + 4.0;
    let theme = p.theme.clone();
    if step >= MIN_TAB || order.is_empty() {
        bar.max = 0.0;
        bar.offset = 0.0;
        for &id in order {
            let r = RectF {
                x,
                y,
                w: step,
                h: TAB_SIZE,
            };
            let selected = id == active;
            let color = if selected { theme.text } else { theme.subtext };
            p.icon(id.glyph(), RectF { h: TAB_SIZE - 6.0, ..r }, 15.0, color);
            if selected {
                p.round_rect(
                    RectF {
                        x: r.x + step / 2.0 - 2.0,
                        y: r.y + TAB_SIZE - 6.0,
                        w: 4.0,
                        h: 4.0,
                    },
                    1.0,
                    theme.text,
                );
            }
            hits.push(HitRegion {
                rect: r,
                action: Action::SelectTab(id),
                drag: false,
            });
            x += step;
        }
        return content_area(full);
    }

    let viewport = RectF {
        x: full.x + SIDE,
        y: full.y,
        w: (full.w - 2.0 * SIDE).max(0.0),
        h: TAB_ROW_HEIGHT,
    };
    let tab_step = TAB_SIZE + TAB_GAP;
    let content_w = order.len() as f32 * tab_step - TAB_GAP;
    bar.max = (content_w - viewport.w).max(0.0);
    if bar.ensure_active {
        if let Some(index) = order.iter().position(|id| *id == active) {
            let left = index as f32 * tab_step;
            let right = left + TAB_SIZE;
            if left < bar.offset {
                bar.offset = left;
            }
            if right > bar.offset + viewport.w {
                bar.offset = right - viewport.w;
            }
        }
        bar.ensure_active = false;
    }
    bar.offset = bar.offset.clamp(0.0, bar.max);

    let arrow = |p: &mut Painter, r: RectF, glyph: char| {
        p.round_rect(
            r,
            r.h / 2.0,
            crate::config::Rgba(theme.text.0, theme.text.1, theme.text.2, 0x10),
        );
        p.icon(glyph, r, 12.0, theme.subtext);
    };
    let left = RectF {
        x: full.x + 4.0,
        y,
        w: SIDE - 10.0,
        h: TAB_SIZE,
    };
    let right = RectF {
        x: full.x + full.w - SIDE + 6.0,
        y,
        w: SIDE - 10.0,
        h: TAB_SIZE,
    };
    arrow(p, left, '\u{E76B}');
    arrow(p, right, '\u{E76C}');
    hits.push(HitRegion {
        rect: left,
        action: Action::ScrollTabs(-1),
        drag: false,
    });
    hits.push(HitRegion {
        rect: right,
        action: Action::ScrollTabs(1),
        drag: false,
    });

    p.push_clip(viewport);
    for (i, &id) in order.iter().enumerate() {
        let r = RectF {
            x: viewport.x + i as f32 * tab_step - bar.offset,
            y,
            w: TAB_SIZE,
            h: TAB_SIZE,
        };
        let Some(hit) = visible_part(r, viewport) else {
            continue;
        };
        let selected = id == active;
        let color = if selected { theme.text } else { theme.subtext };
        p.icon(id.glyph(), RectF { h: TAB_SIZE - 6.0, ..r }, 15.0, color);
        if selected {
            p.round_rect(
                RectF {
                    x: r.x + TAB_SIZE / 2.0 - 2.0,
                    y: r.y + TAB_SIZE - 6.0,
                    w: 4.0,
                    h: 4.0,
                },
                1.0,
                theme.text,
            );
        }
        hits.push(HitRegion {
            rect: hit,
            action: Action::SelectTab(id),
            drag: false,
        });
    }
    p.pop_clip();
    content_area(full)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn many_tabs_move_together_and_few_dont_spread() {
        let full = RectF {
            x: 10.0,
            y: 0.0,
            w: 520.0,
            h: 260.0,
        };
        let (x, step) = row(full, 14);
        assert!(step > 28.0 && step < TAB_SIZE && x >= 10.0 + SIDE);
        assert_eq!(row(full, 4).1, TAB_SIZE + TAB_GAP);
        // Seventeen at the minimum width scroll rather than shrink to nothing.
        assert!(row(full, 17).1 < MIN_TAB);
    }

    #[test]
    fn large_islands_give_their_panels_the_extra_room() {
        for (w, h) in [(900.0, 500.0), (1200.0, 800.0)] {
            let area = content_area(RectF {
                x: 0.0,
                y: 0.0,
                w,
                h,
            });
            assert_eq!(
                (area.x, area.y, area.w, area.h),
                (16.0, 46.0, w - 32.0, h - 58.0)
            );
            assert!(area.h >= 442.0);
        }
    }
}