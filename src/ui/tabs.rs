//! The row of panel tabs at the top of the expanded island.
//!
//! A few tabs sit centred with room around them. When there are too many for
//! the island, the row becomes a scrolling strip with arrows at both ends.

use crate::i18n::{self, key};
use crate::layout::RectF;
use crate::panels::PanelId;
use crate::ui::hit::{Action, HitRegion};
use crate::ui::painter::Painter;
use crate::ui::tooltip::{self, MeasuredTooltip};

pub const TAB_ROW_HEIGHT: f32 = 40.0;
const TAB_SIZE: f32 = 32.0;
const TAB_GAP: f32 = 4.0;
/// Below this, the row scrolls instead of squeezing further.
const MIN_TAB: f32 = 28.0;

/// Kept free on both sides of the tabs.
const SIDE: f32 = 44.0;
/// The scrolling row also leaves room for the settings button at its end.
const SCROLL_RIGHT: f32 = 84.0;

/// The gear that opens Settings from the pocket.
pub const SETTINGS_GLYPH: char = '\u{E713}';

/// The settings button at the end of the tab strip.
pub fn settings_rect(full: RectF) -> RectF {
    let y = full.y + (TAB_ROW_HEIGHT - TAB_SIZE) / 2.0 + 4.0;
    RectF {
        x: full.x + full.w - SIDE + (SIDE - TAB_SIZE) / 2.0,
        y,
        w: TAB_SIZE,
        h: TAB_SIZE,
    }
}

/// The scrolling strip's viewport and arrows. The settings button stays
/// outside them so it never scrolls away.
fn scroll_geometry(full: RectF) -> (RectF, RectF, RectF) {
    let y = full.y + (TAB_ROW_HEIGHT - TAB_SIZE) / 2.0 + 4.0;
    let viewport = RectF {
        x: full.x + SIDE,
        y: full.y,
        w: (full.w - SIDE - SCROLL_RIGHT).max(0.0),
        h: TAB_ROW_HEIGHT,
    };
    let left = RectF {
        x: full.x + 4.0,
        y,
        w: SIDE - 10.0,
        h: TAB_SIZE,
    };
    let right = RectF {
        x: full.x + full.w - SCROLL_RIGHT + 6.0,
        y,
        w: SIDE - 10.0,
        h: TAB_SIZE,
    };
    (viewport, left, right)
}
/// A tab being dragged. `grab` is where the pointer took hold of it, so the
/// picture keeps that point under the pointer; `to` is `None` while the
/// pointer is outside the strip, which means the drop cancels.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TabDrag {
    pub id: PanelId,
    pub from: usize,
    pub x: f32,
    pub grab: f32,
    pub to: Option<usize>,
}

/// Where the tabs of one draw are, so pressing, drawing and dropping agree.
#[derive(Clone, Copy, Debug)]
pub struct StripLayout {
    pub scrolling: bool,
    /// Where a release counts as a drop: the scrolling viewport, or the
    /// middle of the row between the reserved sides.
    pub rect: RectF,
    pub start: f32,
    pub step: f32,
    pub tab_w: f32,
    pub y: f32,
}

impl StripLayout {
    pub fn new(full: RectF, count: usize, bar: &TabBar) -> Self {
        let y = full.y + (TAB_ROW_HEIGHT - TAB_SIZE) / 2.0 + 4.0;
        let (x, step) = row(full, count);
        if step >= MIN_TAB || count == 0 {
            StripLayout {
                scrolling: false,
                rect: RectF {
                    x: full.x + SIDE,
                    y: full.y,
                    w: (full.w - 2.0 * SIDE).max(0.0),
                    h: TAB_ROW_HEIGHT,
                },
                start: x,
                step,
                tab_w: step,
                y,
            }
        } else {
            let (viewport, _, _) = scroll_geometry(full);
            StripLayout {
                scrolling: true,
                rect: viewport,
                start: viewport.x - bar.offset,
                step: TAB_SIZE + TAB_GAP,
                tab_w: TAB_SIZE,
                y,
            }
        }
    }

    pub fn tab_rect(&self, index: usize) -> RectF {
        RectF {
            x: self.start + index as f32 * self.step,
            y: self.y,
            w: self.tab_w,
            h: TAB_SIZE,
        }
    }

    /// The slot nearest to `x`, in the order as it is now.
    pub fn slot_at(&self, x: f32, count: usize) -> usize {
        if count == 0 {
            return 0;
        }
        let slot = ((x - self.start) / self.step).round() as isize;
        slot.clamp(0, count as isize - 1) as usize
    }

    /// The x of the gap before slot `boundary` (0..=count).
    pub fn boundary_x(&self, boundary: usize) -> f32 {
        self.start + boundary as f32 * self.step - (self.step - self.tab_w) / 2.0
    }
}

/// `order` with the tab at `from` moved to `to`; anything else unchanged.
pub fn reorder_tab(order: &[PanelId], from: usize, to: usize) -> Vec<PanelId> {
    if from >= order.len() || to >= order.len() || from == to {
        return order.to_vec();
    }
    let mut out = order.to_vec();
    let id = out.remove(from);
    out.insert(to, id);
    out
}

/// `visible` reordered within `full`: tabs that aren't visible keep their
/// slots, so their relative order can't be lost.
pub fn reorder_visible(
    full: &[PanelId],
    visible: &[PanelId],
    from: usize,
    to: usize,
) -> Vec<PanelId> {
    let mut moved = reorder_tab(visible, from, to).into_iter();
    full.iter()
        .map(|id| {
            if visible.contains(id) {
                moved.next().unwrap_or(*id)
            } else {
                *id
            }
        })
        .collect()
}

/// The gap a drop at `to` inserts into, in the order as it is now.
fn insertion_boundary(from: usize, to: usize) -> usize {
    if to > from { to + 1 } else { to }
}

fn draw_settings_button(p: &mut Painter, full: RectF, hovered: bool, hits: &mut Vec<HitRegion>) {
    let r = settings_rect(full);
    let theme = p.theme.clone();
    if hovered {
        p.round_rect(
            r,
            8.0,
            crate::config::Rgba(theme.text.0, theme.text.1, theme.text.2, 0x18),
        );
    }
    p.icon(
        SETTINGS_GLYPH,
        RectF {
            h: TAB_SIZE - 6.0,
            ..r
        },
        15.0,
        if hovered { theme.text } else { theme.subtext },
    );
    hits.push(HitRegion {
        rect: r,
        action: Action::OpenSettings,
        drag: false,
    });
}

/// The tab-strip button under the pointer, for its tooltip.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StripHover {
    Tab(PanelId),
    Scroll(i32),
    Settings,
}

/// The scroll state of the tab strip, kept by `App`.
#[derive(Clone, Copy, Debug)]
pub struct TabBar {
    pub offset: f32,
    pub max: f32,
    /// Bring the active tab into view on the next draw (after Ctrl+Tab or a
    /// click). Set again when the order changes.
    pub ensure_active: bool,
    /// The strip button under the pointer, if any.
    pub hover: Option<StripHover>,
    /// Where that button was drawn, set by `draw_tabs` for the tooltip.
    pub hover_rect: Option<RectF>,
    /// The tab being dragged, if any.
    pub drag: Option<TabDrag>,
}

impl Default for TabBar {
    fn default() -> Self {
        TabBar {
            offset: 0.0,
            max: 0.0,
            ensure_active: true,
            hover: None,
            hover_rect: None,
            drag: None,
        }
    }
}

/// The label of the tab-strip button under the pointer, measured for the
/// tooltip window.
pub fn hover_tooltip(p: &Painter, bar: &TabBar, max_w: f32) -> Option<MeasuredTooltip> {
    if bar.drag.is_some() || bar.hover_rect.is_none() {
        return None;
    }
    let label = match bar.hover {
        Some(StripHover::Tab(id)) => id.title(),
        Some(StripHover::Scroll(dir)) if dir < 0 => i18n::text(key::TABS_SCROLL_LEFT),
        Some(StripHover::Scroll(_)) => i18n::text(key::TABS_SCROLL_RIGHT),
        Some(StripHover::Settings) => i18n::text(key::SETTINGS_OPEN),
        None => return None,
    };
    if label.is_empty() {
        return None;
    }
    let mut tip = tooltip::Tooltip::Label(label.to_string()).measure(p, max_w);
    // The strip's tooltips belong to their button, not to the pointer.
    tip.anchor = bar.hover_rect;
    Some(tip)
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
fn draw_tab_icon(
    p: &mut Painter,
    id: PanelId,
    r: RectF,
    color: crate::config::Rgba,
    selected: bool,
) {
    p.icon(
        id.glyph(),
        RectF {
            h: TAB_SIZE - 6.0,
            ..r
        },
        15.0,
        color,
    );
    if selected {
        p.round_rect(
            RectF {
                x: r.x + r.w / 2.0 - 2.0,
                y: r.y + TAB_SIZE - 6.0,
                w: 4.0,
                h: 4.0,
            },
            1.0,
            color,
        );
    }
}

fn draw_insert_line(p: &mut Painter, x: f32, y: f32, color: crate::config::Rgba) {
    p.round_rect(
        RectF {
            x: x - 1.0,
            y: y - 2.0,
            w: 2.0,
            h: TAB_SIZE + 4.0,
        },
        1.0,
        color,
    );
}

fn draw_drag_ghost(
    p: &mut Painter,
    drag: TabDrag,
    layout: &StripLayout,
    active: PanelId,
    theme: &crate::config::Theme,
) {
    let r = RectF {
        x: drag.x - drag.grab,
        y: layout.y,
        w: layout.tab_w,
        h: TAB_SIZE,
    };
    p.round_rect(
        r,
        8.0,
        crate::config::Rgba(theme.text.0, theme.text.1, theme.text.2, 0x18),
    );
    let selected = drag.id == active;
    let base = if selected { theme.text } else { theme.subtext };
    draw_tab_icon(
        p,
        drag.id,
        r,
        crate::config::Rgba(base.0, base.1, base.2, 0xC0),
        selected,
    );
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
    bar.hover_rect = match bar.hover {
        Some(StripHover::Settings) => Some(settings_rect(full)),
        _ => None,
    };
    let mut layout = StripLayout::new(full, order.len(), bar);
    let theme = p.theme.clone();
    let light = theme.is_light();
    let drag = bar.drag;
    if !layout.scrolling {
        bar.max = 0.0;
        bar.offset = 0.0;
        for (i, &id) in order.iter().enumerate() {
            let r = layout.tab_rect(i);
            if bar.hover == Some(StripHover::Tab(id)) {
                bar.hover_rect = Some(r);
            }
            let selected = id == active;
            let hovered = bar.hover == Some(StripHover::Tab(id));
            if hovered && light {
                p.round_rect(
                    r,
                    8.0,
                    crate::config::Rgba(theme.text.0, theme.text.1, theme.text.2, 0x10),
                );
            }
            let base = if selected || (hovered && light) { theme.text } else { theme.subtext };
            let dragged = drag.is_some_and(|d| d.id == id);
            let color = if dragged {
                crate::config::Rgba(base.0, base.1, base.2, 0x38)
            } else {
                base
            };
            draw_tab_icon(p, id, r, color, selected);
            hits.push(HitRegion {
                rect: r,
                action: Action::SelectTab(id),
                drag: false,
            });
        }
        if let Some(drag) = drag {
            if let Some(to) = drag.to
                && to != drag.from
            {
                draw_insert_line(
                    p,
                    layout.boundary_x(insertion_boundary(drag.from, to)),
                    layout.y,
                    theme.accent,
                );
            }
            draw_drag_ghost(p, drag, &layout, active, &theme);
        }
        draw_settings_button(p, full, bar.hover == Some(StripHover::Settings), hits);
        return content_area(full);
    }

    let (viewport, left, right) = scroll_geometry(full);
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
    layout = StripLayout::new(full, order.len(), bar);

    let arrow = |p: &mut Painter, r: RectF, glyph: char| {
        p.round_rect(
            r,
            r.h / 2.0,
            crate::config::Rgba(theme.text.0, theme.text.1, theme.text.2, 0x10),
        );
        p.icon(glyph, r, 12.0, theme.subtext);
    };
    arrow(p, left, '\u{E76B}');
    arrow(p, right, '\u{E76C}');
    if bar.hover == Some(StripHover::Scroll(-1)) {
        bar.hover_rect = Some(left);
    }
    if bar.hover == Some(StripHover::Scroll(1)) {
        bar.hover_rect = Some(right);
    }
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
    draw_settings_button(p, full, bar.hover == Some(StripHover::Settings), hits);

    p.push_clip(viewport);
    for (i, &id) in order.iter().enumerate() {
        let r = layout.tab_rect(i);
        let Some(hit) = visible_part(r, viewport) else {
            continue;
        };
        if bar.hover == Some(StripHover::Tab(id)) {
            bar.hover_rect = Some(hit);
        }
        let selected = id == active;
        let hovered = bar.hover == Some(StripHover::Tab(id));
        if hovered && light {
            p.round_rect(
                r,
                8.0,
                crate::config::Rgba(theme.text.0, theme.text.1, theme.text.2, 0x10),
            );
        }
        let base = if selected || (hovered && light) { theme.text } else { theme.subtext };
        let dragged = drag.is_some_and(|d| d.id == id);
        let color = if dragged {
            crate::config::Rgba(base.0, base.1, base.2, 0x38)
        } else {
            base
        };
        draw_tab_icon(p, id, r, color, selected);
        hits.push(HitRegion {
            rect: hit,
            action: Action::SelectTab(id),
            drag: false,
        });
    }
    if let Some(drag) = drag {
        if let Some(to) = drag.to
            && to != drag.from
        {
            draw_insert_line(
                p,
                layout.boundary_x(insertion_boundary(drag.from, to)),
                layout.y,
                theme.accent,
            );
        }
        draw_drag_ghost(p, drag, &layout, active, &theme);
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

    #[test]
    fn settings_stays_clear_of_tabs_and_scroll_arrows_at_both_sizes() {
        for w in [520.0, 900.0] {
            let full = RectF {
                x: 0.0,
                y: 0.0,
                w,
                h: 500.0,
            };
            let gear = settings_rect(full);
            assert!(gear.x >= full.x && gear.x + gear.w <= full.x + full.w);

            let (viewport, left, right) = scroll_geometry(full);
            assert!(left.x + left.w <= viewport.x);
            assert!(viewport.x + viewport.w <= right.x);
            assert!(right.x + right.w <= gear.x);
            assert!(gear.x + gear.w <= full.x + full.w);

            // The fitted row is centred inside the reserved sides, so the
            // gear cannot cover the last tab.
            for count in [4, 14, 20] {
                let (x, step) = row(full, count);
                if step >= MIN_TAB {
                    let end = x + count as f32 * step;
                    assert!(end <= gear.x, "{count} tabs at {w}: {end} > {}", gear.x);
                }
            }
        }
    }
    #[test]
    fn reordering_tabs_keeps_every_tab_exactly_once() {
        let order = [
            PanelId::Calendar,
            PanelId::Notes,
            PanelId::Clipboard,
            PanelId::Weather,
        ];
        assert_eq!(
            reorder_tab(&order, 0, 2),
            [
                PanelId::Notes,
                PanelId::Clipboard,
                PanelId::Calendar,
                PanelId::Weather,
            ]
        );
        assert_eq!(
            reorder_tab(&order, 3, 1),
            [
                PanelId::Calendar,
                PanelId::Weather,
                PanelId::Notes,
                PanelId::Clipboard,
            ]
        );
        assert_eq!(reorder_tab(&order, 1, 1), order.to_vec());
        assert_eq!(reorder_tab(&order, 8, 1), order.to_vec());
        assert_eq!(reorder_tab(&order, 0, 8), order.to_vec());
    }

    #[test]
    fn reordering_visible_tabs_leaves_hidden_tabs_in_their_slots() {
        let full = [
            PanelId::Calendar,
            PanelId::Notes,
            PanelId::Clipboard,
            PanelId::Weather,
            PanelId::Tools,
        ];
        let visible = [PanelId::Calendar, PanelId::Clipboard, PanelId::Tools];
        assert_eq!(
            reorder_visible(&full, &visible, 0, 2),
            [
                PanelId::Clipboard,
                PanelId::Notes,
                PanelId::Tools,
                PanelId::Weather,
                PanelId::Calendar,
            ]
        );
        assert_eq!(
            reorder_visible(&full, &visible, 2, 0),
            [
                PanelId::Tools,
                PanelId::Notes,
                PanelId::Calendar,
                PanelId::Weather,
                PanelId::Clipboard,
            ]
        );
    }

    #[test]
    fn the_drop_slot_and_line_follow_the_scrolled_strip() {
        let full = RectF {
            x: 0.0,
            y: 0.0,
            w: 520.0,
            h: 500.0,
        };
        let mut bar = TabBar::default();
        bar.offset = 72.0;
        let layout = StripLayout::new(full, 17, &bar);
        assert!(layout.scrolling);
        assert_eq!(layout.tab_rect(0).x, layout.rect.x - 72.0);
        assert_eq!(layout.slot_at(layout.start, 17), 0);
        assert_eq!(layout.slot_at(layout.start + 3.0 * 36.0, 17), 3);
        assert_eq!(layout.boundary_x(1), layout.start + 36.0 - 2.0);

        let fitted = StripLayout::new(full, 4, &bar);
        assert!(!fitted.scrolling);
        assert_eq!(fitted.tab_rect(2).x, fitted.start + 2.0 * 36.0);
        assert_eq!(fitted.slot_at(fitted.start + 3.0 * 36.0, 4), 3);
    }
}
