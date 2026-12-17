//! Paging over the clipboard's filtered list.
//!
//! The list is already ordered (pinned grouped first, then newest). A page
//! is a window of [`PAGE_SIZE`] items in that order. Nothing here looks at
//! the items themselves, so a long history stays a couple of index sums.

/// How many history rows one page holds.
pub const PAGE_SIZE: usize = 100;

/// One page of a list of `len` items. `index` is 0-based.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Page {
    pub index: usize,
    pub count: usize,
    pub start: usize,
    pub end: usize,
}

/// Pages needed for `len` items. An empty list is still one blank page.
pub fn page_count(len: usize) -> usize {
    if len == 0 {
        1
    } else {
        len.div_ceil(PAGE_SIZE)
    }
}

/// `index` pulled back onto a page that exists for `len` items.
pub fn clamp_page(index: usize, len: usize) -> usize {
    index.min(page_count(len) - 1)
}

/// The page `index` names, clamped, and the half-open range of items on it.
pub fn page_of(index: usize, len: usize) -> Page {
    let count = page_count(len);
    let index = index.min(count - 1);
    let start = index * PAGE_SIZE;
    let end = (start + PAGE_SIZE).min(len);
    Page { index, count, start, end }
}

/// A search or a kind filter changed: the reader goes back to the first page.
pub fn page_after_query_change() -> usize {
    0
}

/// A new copy was inserted at the front.
///
/// The page number stays. The new row is on page 1; someone reading a later
/// page is not pulled back, and that page's items shift by one.
pub fn page_after_new_item(index: usize) -> usize {
    index
}

/// After a delete, pin, or unpin. An emptied page past the first steps back.
pub fn page_after_list_change(index: usize, len: usize) -> usize {
    clamp_page(index, len)
}

/// `履歴 1 / 12`. `word` is the translated "history" label. The total is
/// always shown: one extra number, and the label does not change shape
/// when a second page appears.
pub fn format_pager(word: &str, index: usize, len: usize) -> String {
    let page = page_of(index, len);
    format!("{word} {} / {}", page.index + 1, page.count)
}

/// The scrollbar thumb. `None` when the page fits, so no track is drawn.
/// Height is the visible fraction of `content_h`; `y` is how far `scroll`
/// is through the part that does not fit.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ScrollThumb {
    pub y: f32,
    pub h: f32,
}

pub fn scroll_thumb(track_y: f32, track_h: f32, view_h: f32, content_h: f32, scroll: f32) -> Option<ScrollThumb> {
    if track_h <= 0.0 || view_h <= 0.0 || content_h <= view_h {
        return None;
    }
    let max = content_h - view_h;
    let thumb_h = (track_h * (view_h / content_h)).clamp(18.0, track_h);
    let at = (scroll / max).clamp(0.0, 1.0);
    let y = track_y + (track_h - thumb_h) * at;
    Some(ScrollThumb { y, h: thumb_h })
}

/// Pixel height of `count` rows with a gap between them and none after the last.
pub fn content_height(count: usize, row: f32, gap: f32) -> f32 {
    if count == 0 {
        0.0
    } else {
        count as f32 * (row + gap) - gap
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn page_count_and_slices_cover_the_list_once() {
        assert_eq!(page_count(0), 1);
        assert_eq!(page_count(1), 1);
        assert_eq!(page_count(PAGE_SIZE), 1);
        assert_eq!(page_count(PAGE_SIZE + 1), 2);
        assert_eq!(page_count(250), 3);

        let full = page_of(0, 250);
        assert_eq!((full.index, full.start, full.end), (0, 0, PAGE_SIZE));
        let mid = page_of(1, 250);
        assert_eq!((mid.start, mid.end), (100, 200));
        assert_eq!(mid.end - mid.start, PAGE_SIZE);

        let mut seen = Vec::new();
        for index in 0..page_count(250) {
            let page = page_of(index, 250);
            assert!(page.end - page.start <= PAGE_SIZE);
            assert_eq!(page.start, index * PAGE_SIZE);
            seen.extend(page.start..page.end);
        }
        assert_eq!(seen, (0..250).collect::<Vec<_>>());
    }

    #[test]
    fn the_last_page_is_short() {
        let last = page_of(2, 250);
        assert_eq!(last.count, 3);
        assert_eq!((last.start, last.end), (200, 250));
        assert_eq!(last.end - last.start, 50);

        let one = page_of(2, 201);
        assert_eq!((one.start, one.end), (200, 201));
    }

    #[test]
    fn deletion_clamps_an_emptied_page_and_leaves_a_live_one() {
        assert_eq!(page_after_list_change(2, 201), 2);
        // The single row on the last page went away: 200 items, two pages.
        assert_eq!(page_after_list_change(2, 200), 1);
        let back = page_of(page_after_list_change(2, 200), 200);
        assert_eq!((back.index, back.start, back.end), (1, 100, 200));
        assert_eq!(page_after_list_change(5, 0), 0);
        assert_eq!(page_after_list_change(0, 50), 0);
        assert_eq!(page_of(99, 250).index, 2, "a page past the end clamps");
    }

    #[test]
    fn a_search_or_filter_change_resets_to_the_first_page() {
        assert_eq!(page_after_query_change(), 0);
        let page = page_of(page_after_query_change(), 500);
        assert_eq!((page.index, page.start), (0, 0));
    }

    #[test]
    fn a_new_item_keeps_the_page_and_lands_on_the_first() {
        // Reader is on page 3 (index 2) of 250. One new row at the front.
        let page = page_after_new_item(2);
        assert_eq!(page, 2, "the page number does not change");
        let view = page_of(page, 251);
        assert_eq!((view.start, view.end), (200, 251));
        let first = page_of(0, 251);
        assert_eq!(first.start, 0, "the new row is on page 1");
        // Same page index still names the next hundred slots, so the
        // rows that were just off the previous page slide into view.
        assert_eq!(page_of(page_after_new_item(1), 201).start, page_of(1, 200).start);
    }

    #[test]
    fn the_pager_label_is_one_based_and_names_the_total() {
        assert_eq!(format_pager("履歴", 0, 0), "履歴 1 / 1");
        assert_eq!(format_pager("History", 0, 100), "History 1 / 1");
        assert_eq!(format_pager("기록", 0, 250), "기록 1 / 3");
        assert_eq!(format_pager("履歴", 2, 250), "履歴 3 / 3");
        assert_eq!(format_pager("履歴", 9, 250), "履歴 3 / 3", "clamped");
    }

    #[test]
    fn the_thumb_shows_length_and_position_and_hides_when_the_page_fits() {
        assert!(scroll_thumb(0.0, 200.0, 200.0, 100.0, 0.0).is_none());
        assert!(scroll_thumb(0.0, 200.0, 100.0, 100.0, 0.0).is_none());
        let top = scroll_thumb(10.0, 200.0, 100.0, 400.0, 0.0).unwrap();
        assert_eq!(top.y, 10.0);
        assert!((top.h - 50.0).abs() < 0.01, "visible fraction {}", top.h);
        let mid = scroll_thumb(10.0, 200.0, 100.0, 400.0, 150.0).unwrap();
        assert!((mid.y - (10.0 + 75.0)).abs() < 0.01, "{}", mid.y);
        let bot = scroll_thumb(10.0, 200.0, 100.0, 400.0, 300.0).unwrap();
        assert!((bot.y + bot.h - 210.0).abs() < 0.01, "thumb ends on the track");
        let tiny = scroll_thumb(0.0, 200.0, 10.0, 10_000.0, 0.0).unwrap();
        assert_eq!(tiny.h, 18.0, "a very long page still shows a thumb");
    }

    #[test]
    fn content_height_matches_the_rows_the_page_lays_out() {
        assert_eq!(content_height(0, 28.0, 2.0), 0.0);
        assert_eq!(content_height(1, 28.0, 2.0), 28.0);
        assert_eq!(content_height(3, 28.0, 2.0), 28.0 * 3.0 + 2.0 * 2.0);
    }
}
