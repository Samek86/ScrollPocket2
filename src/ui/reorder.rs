//! Drag-to-reorder mechanics shared by panel tab strips, lists and grids.
//!
//! A press becomes a drag only after a few DIPs, so a plain click still
//! selects. The panel keeps a `ReorderDrag`, draws the ghost and insertion
//! line, and applies the final index on release. The order itself lives in
//! the panel's own data; `move_element` / `reorder_subset` are the pure
//! operations the panels persist.

use crate::config::{Rgba, Theme};
use crate::layout::RectF;
use crate::ui::painter::Painter;

/// Movement before a press is a drag, in DIPs.
pub const DRAG_START: f32 = 4.0;

/// One item being dragged. `grab` is where the pointer took hold of it, so
/// the ghost keeps that point under the pointer; `to` is `None` while the
/// drop would be outside the list, which cancels it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ReorderDrag {
    pub from: usize,
    pub start: (f32, f32),
    pub grab: (f32, f32),
    pub size: (f32, f32),
    pub x: f32,
    pub y: f32,
    pub moved: bool,
    pub to: Option<usize>,
}

impl ReorderDrag {
    pub fn new(from: usize, x: f32, y: f32, rect: RectF) -> Self {
        ReorderDrag {
            from,
            start: (x, y),
            grab: (x - rect.x, y - rect.y),
            size: (rect.w, rect.h),
            x,
            y,
            moved: false,
            to: Some(from),
        }
    }

    /// Follows the pointer. Returns true when the drawing changed.
    pub fn follow(&mut self, x: f32, y: f32, to: Option<usize>) -> bool {
        if !self.moved {
            if (x - self.start.0).hypot(y - self.start.1) < DRAG_START {
                return false;
            }
            self.moved = true;
        }
        let changed = self.x != x || self.y != y || self.to != to;
        self.x = x;
        self.y = y;
        self.to = to;
        changed
    }

    /// The ghost rectangle at the pointer, given the fixed cross-axis
    /// rectangle the item would occupy.
    pub fn ghost(&self, across: RectF) -> RectF {
        RectF {
            x: self.x - self.grab.0,
            y: self.y - self.grab.1,
            ..across
        }
    }
}

/// `items` with the element at `from` inserted at `to` (its final index).
pub fn move_element<T>(items: &mut Vec<T>, from: usize, to: usize) -> bool {
    if from >= items.len() || to >= items.len() || from == to {
        return false;
    }
    let item = items.remove(from);
    items.insert(to, item);
    true
}

/// `items` with the element at `from` inserted at `to`.
pub fn moved<T: Clone>(items: &[T], from: usize, to: usize) -> Vec<T> {
    let mut out = items.to_vec();
    move_element(&mut out, from, to);
    out
}

/// The selected index after `from` was removed and inserted at `to`, so the
/// same item stays selected.
pub fn selected_after_move(selected: usize, from: usize, to: usize, len: usize) -> usize {
    if len == 0 {
        return 0;
    }
    let selected = selected.min(len - 1);
    if from == to || from >= len || to >= len {
        return selected;
    }
    if selected == from {
        return to;
    }
    if from < to {
        if selected > from && selected <= to {
            return selected - 1;
        }
    } else if selected >= to && selected < from {
        return selected + 1;
    }
    selected
}

/// The gap a drop at final index `to` inserts into, in the order as it is now.
pub fn insertion_boundary(from: usize, to: usize) -> usize {
    if to > from { to + 1 } else { to }
}

/// `full` with the `visible` items reordered: `from` and `to` index into
/// `visible`, and items that aren't visible keep their slots. This is what a
/// filtered list needs, so a drag never loses the hidden items' order.
pub fn reorder_subset<T: Clone + PartialEq>(
    full: &[T],
    visible: &[T],
    from: usize,
    to: usize,
) -> Option<Vec<T>> {
    if visible.is_empty() || from >= visible.len() || to >= visible.len() || from == to {
        return None;
    }
    let mut order = visible.to_vec();
    let item = order.remove(from);
    order.insert(to, item);
    let mut next = order.into_iter();
    Some(
        full.iter()
            .map(|item| {
                if visible.contains(item) {
                    next.next().unwrap_or_else(|| item.clone())
                } else {
                    item.clone()
                }
            })
            .collect(),
    )
}

/// The slot nearest to the pointer along one axis.
pub fn nearest_slot(rects: &[RectF], x: f32, y: f32, horizontal: bool) -> Option<usize> {
    rects
        .iter()
        .enumerate()
        .min_by(|(_, a), (_, b)| {
            let da = if horizontal {
                (x - (a.x + a.w / 2.0)).abs()
            } else {
                (y - (a.y + a.h / 2.0)).abs()
            };
            let db = if horizontal {
                (x - (b.x + b.w / 2.0)).abs()
            } else {
                (y - (b.y + b.h / 2.0)).abs()
            };
            da.partial_cmp(&db).unwrap_or(std::cmp::Ordering::Equal)
        })
        .map(|(index, _)| index)
}

/// The slot whose centre is nearest, for a grid.
pub fn nearest_slot_2d(rects: &[RectF], x: f32, y: f32) -> Option<usize> {
    rects
        .iter()
        .enumerate()
        .min_by(|(_, a), (_, b)| {
            let da = (x - (a.x + a.w / 2.0)).powi(2) + (y - (a.y + a.h / 2.0)).powi(2);
            let db = (x - (b.x + b.w / 2.0)).powi(2) + (y - (b.y + b.h / 2.0)).powi(2);
            da.partial_cmp(&db).unwrap_or(std::cmp::Ordering::Equal)
        })
        .map(|(index, _)| index)
}

/// A 2 px line in the gap before a row or chip.
pub fn draw_insert_line_v(p: &mut Painter, x: f32, y: f32, h: f32, color: Rgba) {
    p.round_rect(
        RectF {
            x: x - 1.0,
            y: y - 2.0,
            w: 2.0,
            h: h + 4.0,
        },
        1.0,
        color,
    );
}

/// A 2 px line across the gap above or below a row or tile.
pub fn draw_insert_line_h(p: &mut Painter, x: f32, y: f32, w: f32, color: Rgba) {
    p.round_rect(
        RectF {
            x: x - 2.0,
            y: y - 1.0,
            w: w + 4.0,
            h: 2.0,
        },
        1.0,
        color,
    );
}

/// The translucent body of a dragged item.
pub fn draw_ghost_box(p: &mut Painter, r: RectF, radius: f32, theme: &Theme) {
    p.round_rect(
        r,
        radius,
        Rgba(theme.text.0, theme.text.1, theme.text.2, 0x18),
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rect(x: f32, y: f32, w: f32, h: f32) -> RectF {
        RectF { x, y, w, h }
    }

    #[test]
    fn a_drag_starts_only_after_the_threshold() {
        let mut drag = ReorderDrag::new(1, 10.0, 10.0, rect(0.0, 0.0, 20.0, 20.0));
        assert!(!drag.follow(11.0, 10.0, Some(1)));
        assert!(!drag.moved);
        assert!(drag.follow(20.0, 10.0, Some(2)));
        assert!(drag.moved);
        assert_eq!(drag.to, Some(2));
    }

    #[test]
    fn moving_inserts_at_an_arbitrary_final_index() {
        let mut items = vec!["a", "b", "c", "d"];
        assert!(move_element(&mut items, 0, 2));
        assert_eq!(items, ["b", "c", "a", "d"]);
        assert!(move_element(&mut items, 3, 1));
        assert_eq!(items, ["b", "d", "c", "a"]);
        assert!(!move_element(&mut items, 1, 1));
        assert!(!move_element(&mut items, 9, 1));
    }

    #[test]
    fn selection_follows_the_moved_item_and_shifts_the_others() {
        assert_eq!(selected_after_move(0, 0, 2, 4), 2);
        assert_eq!(selected_after_move(1, 0, 2, 4), 0);
        assert_eq!(selected_after_move(2, 0, 2, 4), 1);
        assert_eq!(selected_after_move(3, 0, 2, 4), 3);
        assert_eq!(selected_after_move(2, 3, 0, 4), 3);
    }

    #[test]
    fn filtered_reorders_keep_hidden_items_in_their_slots() {
        let full = ["a", "b", "c", "d"];
        let visible = ["a", "c"];
        assert_eq!(
            reorder_subset(&full, &visible, 0, 1).unwrap(),
            ["c", "b", "a", "d"]
        );
        let visible = ["b", "d"];
        assert_eq!(
            reorder_subset(&full, &visible, 1, 0).unwrap(),
            ["a", "d", "c", "b"]
        );
        assert!(reorder_subset(&full, &visible, 0, 0).is_none());
    }

    #[test]
    fn insertion_boundaries_match_final_indices() {
        assert_eq!(insertion_boundary(0, 2), 3);
        assert_eq!(insertion_boundary(2, 0), 0);
        assert_eq!(insertion_boundary(1, 1), 1);
    }

    #[test]
    fn nearest_slots_follow_the_lists_axis() {
        let row = [rect(0.0, 0.0, 20.0, 20.0), rect(24.0, 0.0, 20.0, 20.0)];
        assert_eq!(nearest_slot(&row, 23.0, 4.0, true), Some(1));
        assert_eq!(nearest_slot(&row, 0.0, 100.0, true), Some(0));
        let column = [rect(0.0, 0.0, 20.0, 20.0), rect(0.0, 24.0, 20.0, 20.0)];
        assert_eq!(nearest_slot(&column, 100.0, 23.0, false), Some(1));
    }
}