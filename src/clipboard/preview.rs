//! Pure row text and hover-preview geometry for the clipboard panel.

use crate::layout::RectF;

/// Longest row preview kept before the painter's own ellipsis.
pub const ROW_PREVIEW_CHARS: usize = 240;
/// Space between the preview's edge and its text.
pub const TOOLTIP_PAD: f32 = 12.0;
/// Text wraps at this width; longer text scrolls at `TOOLTIP_TEXT_HEIGHT`.
pub const TOOLTIP_TEXT_WIDTH: f32 = 400.0;
pub const TOOLTIP_TEXT_HEIGHT: f32 = 320.0;
/// Pictures fit inside this box, without being enlarged.
pub const TOOLTIP_IMAGE_WIDTH: f32 = 480.0;
pub const TOOLTIP_IMAGE_HEIGHT: f32 = 360.0;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ImageInfo {
    pub width: u32,
    pub height: u32,
    pub bytes: u64,
}

/// The part before the first line break.
pub fn first_line(s: &str) -> &str {
    s.split(['\r', '\n']).next().unwrap_or("")
}

/// One line without runs of whitespace.
pub fn one_line(s: &str) -> String {
    first_line(s).split_whitespace().collect::<Vec<_>>().join(" ")
}

/// At most `max` characters, with the last one an ellipsis when cut.
pub fn ellipsize(s: &str, max: usize) -> String {
    if s.chars().count() <= max {
        return s.to_string();
    }
    if max == 0 {
        return String::new();
    }
    let mut out: String = s.chars().take(max - 1).collect();
    out.truncate(out.trim_end().len());
    out.push('…');
    out
}

/// Text for a row: its first line, made single-line and shortened.
pub fn text_preview(s: &str, max: usize) -> String {
    ellipsize(&one_line(s), max)
}

/// File names for a row, in clipboard order.
pub fn file_preview(files: &[String], max: usize) -> String {
    let names = files
        .iter()
        .map(|f| f.rsplit(['\\', '/']).next().unwrap_or(f))
        .collect::<Vec<_>>()
        .join(", ");
    ellipsize(&names, max)
}

/// `1920 × 1080 · 1.2 MB` for a picture row.
pub fn image_preview(info: ImageInfo) -> String {
    if info.width == 0 || info.height == 0 {
        return format_bytes(info.bytes);
    }
    format!("{} × {} · {}", info.width, info.height, format_bytes(info.bytes))
}

/// A short, human file size.
pub fn format_bytes(bytes: u64) -> String {
    const UNITS: [&str; 4] = ["B", "KB", "MB", "GB"];
    let mut value = bytes as f64;
    let mut unit = 0;
    while value >= 1024.0 && unit < UNITS.len() - 1 {
        value /= 1024.0;
        unit += 1;
    }
    let mut shown = (value * 10.0).round() / 10.0;
    if shown >= 1024.0 && unit < UNITS.len() - 1 {
        shown = (shown / 1024.0 * 10.0).round() / 10.0;
        unit += 1;
    }
    if unit == 0 {
        format!("{} B", bytes)
    } else if shown.fract() == 0.0 {
        format!("{shown:.0} {}", UNITS[unit])
    } else {
        format!("{shown:.1} {}", UNITS[unit])
    }
}

/// A picture inside `max_w`×`max_h`, aspect kept and never enlarged.
pub fn fit_image(width: u32, height: u32, max_w: f32, max_h: f32) -> (f32, f32) {
    if width == 0 || height == 0 || max_w <= 0.0 || max_h <= 0.0 {
        return (0.0, 0.0);
    }
    let scale = (max_w / width as f32).min(max_h / height as f32).min(1.0);
    ((width as f32 * scale).max(1.0), (height as f32 * scale).max(1.0))
}

/// Width available to wrapped tooltip text inside `area`.
pub fn text_content_width(area: RectF) -> f32 {
    TOOLTIP_TEXT_WIDTH.min((area.w - 2.0 * TOOLTIP_PAD).max(0.0))
}

/// Height a text tooltip shows before it starts scrolling.
pub fn text_view_height(area: RectF) -> f32 {
    TOOLTIP_TEXT_HEIGHT.min((area.h - 2.0 * TOOLTIP_PAD).max(0.0))
}

/// Outer size of a text tooltip for `text_height` of wrapped text.
pub fn text_tooltip_size(area: RectF, text_height: f32) -> (f32, f32) {
    let h = text_height.min(text_view_height(area));
    (text_content_width(area) + 2.0 * TOOLTIP_PAD, h + 2.0 * TOOLTIP_PAD)
}

/// Outer size of a picture tooltip; the picture is never cropped.
pub fn image_tooltip_size(area: RectF, width: u32, height: u32) -> (f32, f32) {
    let max_w = TOOLTIP_IMAGE_WIDTH.min((area.w - 2.0 * TOOLTIP_PAD).max(0.0));
    let max_h = TOOLTIP_IMAGE_HEIGHT.min((area.h - 2.0 * TOOLTIP_PAD).max(0.0));
    let (w, h) = fit_image(width, height, max_w, max_h);
    (w + 2.0 * TOOLTIP_PAD, h + 2.0 * TOOLTIP_PAD)
}

/// Places a tooltip of `size` beside `anchor`, flipping at the edges and
/// keeping it inside `area`.
pub fn place_tooltip(area: RectF, anchor: (f32, f32), size: (f32, f32)) -> RectF {
    let w = size.0.min(area.w.max(0.0));
    let h = size.1.min(area.h.max(0.0));
    let max_x = area.x + (area.w - w).max(0.0);
    let max_y = area.y + (area.h - h).max(0.0);
    let mut x = anchor.0 + 12.0;
    if x + w > area.x + area.w {
        x = anchor.0 - w - 12.0;
    }
    let mut y = anchor.1 + 16.0;
    if y + h > area.y + area.h {
        y = anchor.1 - h - 12.0;
    }
    RectF { x: x.clamp(area.x, max_x), y: y.clamp(area.y, max_y), w, h }
}

/// The next selected row. `current` is an index in `0..len`.
pub fn next_selected(len: usize, current: Option<usize>, forward: bool) -> Option<usize> {
    if len == 0 {
        return None;
    }
    Some(match current {
        Some(i) if i < len => {
            if forward {
                (i + 1).min(len - 1)
            } else {
                i.saturating_sub(1)
            }
        }
        _ if forward => 0,
        _ => len - 1,
    })
}

/// Scroll just far enough to show row `index`.
pub fn reveal_scroll(scroll: f32, index: usize, row_h: f32, gap: f32, view_h: f32, count: usize) -> f32 {
    let top = index as f32 * (row_h + gap);
    let bottom = top + row_h;
    let mut next = scroll;
    if top < next {
        next = top;
    } else if bottom > next + view_h {
        next = bottom - view_h;
    }
    let content = count as f32 * (row_h + gap) - gap;
    next.clamp(0.0, (content - view_h).max(0.0))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn area() -> RectF {
        RectF { x: 10.0, y: 20.0, w: 520.0, h: 400.0 }
    }

    #[test]
    fn row_previews_take_one_line_and_shorten_with_an_ellipsis() {
        assert_eq!(one_line("  first\tline \r\nsecond line"), "first line");
        assert_eq!(text_preview("first line\nsecond line", 80), "first line");
        assert_eq!(ellipsize("abcdef", 4), "abc…");
        assert_eq!(ellipsize("abc", 4), "abc");
        assert_eq!(ellipsize("abc", 0), "");
        assert_eq!(ellipsize("abcdef", 1), "…");
    }

    #[test]
    fn file_and_image_rows_name_their_contents() {
        let files = vec!["D:\\work\\report.docx".into(), "/tmp/photo.png".into()];
        assert_eq!(file_preview(&files, 80), "report.docx, photo.png");
        assert_eq!(file_preview(&files, 15), "report.docx, p…");
        let info = ImageInfo { width: 1920, height: 1080, bytes: 1536 };
        assert_eq!(image_preview(info), "1920 × 1080 · 1.5 KB");
        assert_eq!(format_bytes(1024), "1 KB");
        assert_eq!(format_bytes(5 * 1024 * 1024), "5 MB");
    }

    #[test]
    fn pictures_keep_their_aspect_inside_the_tooltip_limits() {
        assert_eq!(fit_image(960, 540, 480.0, 360.0), (480.0, 270.0));
        assert_eq!(fit_image(540, 960, 480.0, 360.0), (202.5, 360.0));
        assert_eq!(fit_image(200, 100, 480.0, 360.0), (200.0, 100.0), "not enlarged");
        let (w, h) = image_tooltip_size(area(), 1920, 1080);
        assert_eq!((w, h), (480.0 + 2.0 * TOOLTIP_PAD, 270.0 + 2.0 * TOOLTIP_PAD));
        assert!(image_tooltip_size(area(), 1920, 1080).0 <= 480.0 + 2.0 * TOOLTIP_PAD);
    }

    #[test]
    fn long_text_scrolls_at_the_height_limit() {
        assert_eq!(text_tooltip_size(area(), 100.0), (424.0, 124.0));
        assert_eq!(text_tooltip_size(area(), 1000.0), (424.0, TOOLTIP_TEXT_HEIGHT + 2.0 * TOOLTIP_PAD));
        let small = RectF { w: 300.0, h: 200.0, ..area() };
        assert_eq!(text_content_width(small), 276.0);
        assert_eq!(text_view_height(small), 176.0);
    }

    #[test]
    fn tooltips_flip_at_the_edges_and_stay_in_the_area() {
        let a = area();
        let near = place_tooltip(a, (100.0, 100.0), (200.0, 100.0));
        assert_eq!((near.x, near.y), (112.0, 116.0));
        let right = place_tooltip(a, (470.0, 100.0), (200.0, 100.0));
        assert_eq!(right.x, 258.0);
        let bottom = place_tooltip(a, (100.0, 390.0), (200.0, 100.0));
        assert_eq!(bottom.y, 278.0);
        for anchor in [(0.0, 0.0), (1000.0, 1000.0), (250.0, 200.0)] {
            let r = place_tooltip(a, anchor, (200.0, 100.0));
            assert!(r.x >= a.x && r.x + r.w <= a.x + a.w);
            assert!(r.y >= a.y && r.y + r.h <= a.y + a.h);
        }
    }

    #[test]
    fn keyboard_selection_moves_and_reveals_the_row() {
        assert_eq!(next_selected(0, None, true), None);
        assert_eq!(next_selected(5, None, true), Some(0));
        assert_eq!(next_selected(5, None, false), Some(4));
        assert_eq!(next_selected(5, Some(1), true), Some(2));
        assert_eq!(next_selected(5, Some(0), false), Some(0));
        assert_eq!(next_selected(5, Some(4), true), Some(4));
        assert_eq!(reveal_scroll(0.0, 0, 42.0, 4.0, 100.0, 10), 0.0);
        assert_eq!(reveal_scroll(0.0, 5, 42.0, 4.0, 100.0, 10), 172.0);
        assert_eq!(reveal_scroll(130.0, 1, 42.0, 4.0, 100.0, 10), 46.0);
    }
}