//! Pure island geometry: where the island sits on a monitor and its size per state.

use crate::config::{IslandCfg, Shape, clamp_position, DEFAULT_ISLAND_POSITION};

pub use crate::config::{
    OPEN_HEIGHT_MAX, OPEN_HEIGHT_MIN, OPEN_WIDTH_MAX, OPEN_WIDTH_MIN, clamp_open_size,
};

/// Integer rectangle in physical pixels (screen coordinates). Right/bottom exclusive.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub struct RectI {
    pub left: i32,
    pub top: i32,
    pub right: i32,
    pub bottom: i32,
}

impl RectI {
    pub fn width(&self) -> i32 {
        self.right - self.left
    }
    pub fn height(&self) -> i32 {
        self.bottom - self.top
    }
    pub fn contains(&self, x: i32, y: i32) -> bool {
        x >= self.left && x < self.right && y >= self.top && y < self.bottom
    }
    pub fn union(&self, o: &RectI) -> RectI {
        RectI {
            left: self.left.min(o.left),
            top: self.top.min(o.top),
            right: self.right.max(o.right),
            bottom: self.bottom.max(o.bottom),
        }
    }
}

/// Float rectangle in DIPs, relative to the island content. Used by UI and panels.
#[derive(Clone, Copy, PartialEq, Debug, Default)]
pub struct RectF {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}

impl RectF {
    pub fn contains(&self, x: f32, y: f32) -> bool {
        x >= self.x && x < self.x + self.w && y >= self.y && y < self.y + self.h
    }
    pub fn inset(&self, d: f32) -> RectF {
        RectF { x: self.x + d, y: self.y + d, w: (self.w - 2.0 * d).max(0.0), h: (self.h - 2.0 * d).max(0.0) }
    }
    /// A `px_w`×`px_h` bitmap at its own pixel size (at `scale`), centred
    /// in this rect and moved onto whole device pixels: drawn there, it
    /// maps 1:1, its pixels untouched.
    pub fn centred_pixels(&self, px_w: u32, px_h: u32, scale: f32) -> RectF {
        let (w, h) = (px_w as f32 / scale, px_h as f32 / scale);
        let snap = |v: f32| (v * scale).round() / scale;
        RectF { x: snap(self.x + (self.w - w) / 2.0), y: snap(self.y + (self.h - h) / 2.0), w, h }
    }
}

/// Which size the island is showing.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum SizeClass {
    /// A thin line at the very top edge (a maximized window is underneath).
    Slim,
    /// Closed with nothing going on: just the time and the day.
    Idle,
    Collapsed,
    /// A brief small popup: an icon with a level or one word.
    Level,
    /// A brief popup with two lines of text (a notification).
    Popup,
    Expanded,
}

impl SizeClass {
    pub const ALL: [SizeClass; 6] = [SizeClass::Slim, SizeClass::Idle, SizeClass::Collapsed, SizeClass::Level, SizeClass::Popup, SizeClass::Expanded];

    pub fn is_popup(self) -> bool {
        matches!(self, SizeClass::Level | SizeClass::Popup)
    }
}

/// Popup sizes, never wider than the open island.
const LEVEL_SIZE: (f32, f32) = (230.0, 38.0);
const POPUP_SIZE: (f32, f32) = (380.0, 60.0);
/// The idle island's body, without shoulders.
const IDLE_WIDTH: f32 = 176.0;
const IDLE_HEIGHT: f32 = 30.0;
/// Island size in DIPs for a state.
pub fn island_size_dip(cfg: &IslandCfg, size: SizeClass) -> (f32, f32) {
    match size {
        SizeClass::Slim => (cfg.slim_w, cfg.slim_h),
        SizeClass::Idle => ((IDLE_WIDTH + 2.0 * shoulder_dip(cfg, size)).min(cfg.collapsed_w), IDLE_HEIGHT.min(cfg.collapsed_h)),
        SizeClass::Collapsed => (cfg.collapsed_w, cfg.collapsed_h),
        SizeClass::Level | SizeClass::Popup => {
            let (w, h) = if size == SizeClass::Level { LEVEL_SIZE } else { POPUP_SIZE };
            ((w + 2.0 * shoulder_dip(cfg, size)).min(cfg.expanded_size().0), h)
        }
        SizeClass::Expanded => cfg.expanded_size(),
    }
}

/// Side of the square at the open island's bottom-right corner that starts
/// a resize drag (DIPs). The rest of the island stays clickable.
pub const RESIZE_GRIP_HIT_DIP: f32 = 22.0;

/// The open island's resize grip, in DIPs from the island's top-left.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ResizeGrip {
    /// The small press target at the bottom-right corner.
    pub hit: RectF,
    /// Centre of the corner's curvature.
    pub center: (f32, f32),
    /// Two concentric arcs, outer first.
    pub radii: [f32; 2],
    pub from_deg: f32,
    pub to_deg: f32,
}

/// The grip of the open island. A hanging notch's shoulders are outside the
/// body, so the corner is the body's bottom-right one. Other states have none.
pub fn resize_grip(cfg: &IslandCfg, size: SizeClass) -> Option<ResizeGrip> {
    if size != SizeClass::Expanded {
        return None;
    }
    let (w, h) = island_size_dip(cfg, size);
    let right = w - shoulder_dip(cfg, size);
    let bottom = h;
    let r = corner_radius(cfg, size, 1.0).max(0.0);
    let hit = RectF {
        x: right - RESIZE_GRIP_HIT_DIP,
        y: bottom - RESIZE_GRIP_HIT_DIP,
        w: RESIZE_GRIP_HIT_DIP,
        h: RESIZE_GRIP_HIT_DIP,
    };
    Some(ResizeGrip {
        hit,
        center: (right - r, bottom - r),
        radii: [(r - 3.0).max(1.0), (r - 6.0).max(0.5)],
        from_deg: 35.0,
        to_deg: 55.0,
    })
}

/// Open size after dragging the bottom-right grip by `(dx, dy)` DIPs. The
/// island stays centred on its anchor, so its right edge moves half as far
/// as its width; the top edge stays where it is.
pub fn dragged_open_size(start_w: f32, start_h: f32, dx: f32, dy: f32) -> (f32, f32) {
    clamp_open_size(start_w + 2.0 * dx, start_h + dy)
}

/// Left edge for an island `width` physical pixels wide whose requested
/// centre is `position` of the way across the monitor. The centre is clamped
/// so the island stays fully on the monitor.
pub fn anchored_left(monitor: RectI, width: i32, position: f32) -> i32 {
    let width = width.max(0);
    if monitor.width() <= 0 {
        return monitor.left;
    }
    let rightmost = (monitor.right - width).max(monitor.left);
    // At the default 0.5 this is exactly the old integer-centred layout.
    let centred = monitor.left + (monitor.width() - width) / 2;
    let from_centre = (clamp_position(position) - DEFAULT_ISLAND_POSITION) * monitor.width() as f32;
    ((centred as f32 + from_centre).round() as i32).clamp(monitor.left, rightmost)
}

/// The position fraction for an island centre at physical screen x `center`.
/// Values outside the monitor are clamped to 0.0 or 1.0.
pub fn position_from_center(monitor: RectI, center: f32) -> f32 {
    if monitor.width() <= 0 {
        return DEFAULT_ISLAND_POSITION;
    }
    clamp_position((center - monitor.left as f32) / monitor.width() as f32)
}

/// The position fraction that puts an island of `width` physical pixels
/// back under a centre at `center`. Unlike `position_from_center`, this is
/// the exact inverse of `anchored_left` (up to whole-pixel rounding), which
/// keeps a dragged pill from creeping by a pixel per mouse message.
pub fn position_for_island(monitor: RectI, center: f32, width: i32) -> f32 {
    if monitor.width() <= 0 {
        return DEFAULT_ISLAND_POSITION;
    }
    let width = width.max(0);
    let centred = monitor.left + (monitor.width() - width) / 2;
    let left = center - width as f32 / 2.0;
    clamp_position(DEFAULT_ISLAND_POSITION + (left - centred as f32) / monitor.width() as f32)
}

/// A physical screen point as DIPs from the island's top-left. Mouse input
/// arrives either in screen coordinates or in window coordinates; both end
/// up here, so a resized island and its drawn content use the same origin.
pub fn screen_to_island_dip(screen: (i32, i32), target: RectI, scale: f32) -> (f32, f32) {
    (
        (screen.0 - target.left) as f32 / scale,
        (screen.1 - target.top) as f32 / scale,
    )
}

/// The island's screen rectangle at its configured horizontal position, at
/// the top of the monitor.
pub fn island_rect(monitor: RectI, scale: f32, cfg: &IslandCfg, size: SizeClass) -> RectI {
    let (w_dip, h_dip) = island_size_dip(cfg, size);
    let w = (w_dip * scale).round() as i32;
    let h = (h_dip * scale).round() as i32;
    let top = match (cfg.shape, size) {
        (_, SizeClass::Slim) | (Shape::Hanging, _) => monitor.top,
        (Shape::Floating | Shape::None, _) => monitor.top + (cfg.top_offset * scale).round() as i32,
    };
    let left = anchored_left(monitor, w, cfg.position);
    RectI { left, top, right: left + w, bottom: top + h }
}

/// The island's window: room for it at every size, so the window never
/// moves while the island grows or shrinks. (A moved window and the island's
/// new place inside it reach the screen a frame apart: the island jumped.)
/// Closed, the window lets clicks through; open, it is about the open island.
pub fn frame_rect(monitor: RectI, scale: f32, cfg: &IslandCfg) -> RectI {
    SizeClass::ALL.iter().map(|s| island_rect(monitor, scale, cfg, *s)).reduce(|a, b| a.union(&b)).unwrap_or_default()
}

/// Width of the curved "shoulders" where a hanging notch meets the top edge.
pub const SHOULDER_DIP: f32 = 12.0;

/// Shoulder width (DIPs) for a state: only a hanging notch has them, and not
/// as the slim line (too thin to carry a curve).
pub fn shoulder_dip(cfg: &IslandCfg, size: SizeClass) -> f32 {
    match (cfg.shape, size) {
        (Shape::Hanging, SizeClass::Slim) | (Shape::Floating, _) | (Shape::None, _) => 0.0,
        (Shape::Hanging, _) => SHOULDER_DIP,
    }
}

/// Corner radius in physical pixels, never more than half the island height.
pub fn corner_radius(cfg: &IslandCfg, size: SizeClass, scale: f32) -> f32 {
    let (_, h) = island_size_dip(cfg, size);
    let r = match size {
        SizeClass::Slim | SizeClass::Idle | SizeClass::Collapsed => cfg.radius_collapsed,
        SizeClass::Level | SizeClass::Popup | SizeClass::Expanded => cfg.radius_expanded,
    };
    r.min(h / 2.0) * scale
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::{IslandCfg, Shape};

    #[test]
    fn the_window_has_room_for_the_island_at_every_size() {
        let monitor = RectI { left: -1920, top: 0, right: 0, bottom: 1080 };
        for shape in [Shape::Hanging, Shape::Floating, Shape::None] {
            let cfg = IslandCfg { shape, ..IslandCfg::default() };
            for scale in [1.0, 1.25, 1.5] {
                let frame = frame_rect(monitor, scale, &cfg);
                for size in SizeClass::ALL {
                    let r = island_rect(monitor, scale, &cfg, size);
                    assert_eq!(frame.union(&r), frame, "{shape:?} {scale} {size:?}");
                }
                let open = island_rect(monitor, scale, &cfg, SizeClass::Expanded);
                // No more than that: open, it catches the clicks on all of it.
                assert_eq!((frame.left, frame.right, frame.bottom), (open.left, open.right, open.bottom), "{shape:?} {scale}");
                assert_eq!(frame.top, monitor.top, "the slim line is at the very top");
            }
        }
    }

    #[test]
    fn a_bitmap_sits_centred_at_its_own_pixel_size_on_whole_pixels() {
        // A 24 px icon in a 20 DIP slot at 125%: 19.2 DIP, centred, snapped.
        let r = RectF { x: 108.0, y: 12.0, w: 20.0, h: 20.0 }.centred_pixels(24, 24, 1.25);
        assert_eq!(((r.w * 1.25).round(), (r.h * 1.25).round()), (24.0, 24.0));
        for v in [r.x, r.y] {
            let px = v * 1.25;
            assert!((px - px.round()).abs() < 1e-3, "{v} is {px} px");
        }
        // Its centre stays within half a pixel of the slot's.
        assert!(((r.x + r.w / 2.0) - 118.0).abs() <= 0.5 / 1.25 + 1e-4);
    }

    #[test]
    fn the_idle_island_is_never_larger_than_the_closed_one() {
        let floating = IslandCfg { shape: Shape::Floating, ..IslandCfg::default() };
        assert_eq!(island_size_dip(&floating, SizeClass::Idle), (176.0, 30.0));
        assert_eq!(island_size_dip(&IslandCfg::default(), SizeClass::Idle), (200.0, 30.0));
        let small = IslandCfg { collapsed_w: 140.0, collapsed_h: 26.0, ..floating };
        assert_eq!(island_size_dip(&small, SizeClass::Idle), (140.0, 26.0));
    }

    #[test]
    fn slim_hugs_top_edge_even_when_floating() {
        let m = RectI { left: 0, top: 0, right: 1920, bottom: 1080 };
        let cfg = IslandCfg::default();
        let r = island_rect(m, 1.25, &cfg, SizeClass::Slim);
        assert_eq!((r.width(), r.height(), r.top), (150, 8, 0));
        assert_eq!(corner_radius(&cfg, SizeClass::Slim, 1.25), 3.75);
    }

    #[test]
    fn collapsed_floating_is_centred_with_offset_at_150pct() {
        let m = RectI { left: 0, top: 0, right: 2560, bottom: 1600 };
        let cfg = IslandCfg { shape: Shape::Floating, ..Default::default() };
        let r = island_rect(m, 1.5, &cfg, SizeClass::Collapsed);
        assert_eq!((r.width(), r.height(), r.top), (300, 51, 12));
        assert_eq!(r.left, (2560 - 300) / 2);
    }

    #[test]
    fn hanging_touches_top_on_secondary_monitor() {
        let m = RectI { left: -1920, top: -200, right: 0, bottom: 880 };
        let cfg = IslandCfg { shape: Shape::Hanging, ..Default::default() };
        let r = island_rect(m, 1.0, &cfg, SizeClass::Expanded);
        assert_eq!(r.top, -200);
        assert_eq!(r.left, -1920 + (1920 - 900) / 2);
    }

    #[test]
    fn popups_are_smaller_than_the_open_island_and_a_level_smallest() {
        let cfg = IslandCfg { shape: Shape::Floating, ..IslandCfg::default() };
        assert_eq!(island_size_dip(&cfg, SizeClass::Level), (230.0, 38.0));
        assert_eq!(island_size_dip(&cfg, SizeClass::Popup), (380.0, 60.0));
        // A hanging notch's shoulders come on top.
        assert_eq!(island_size_dip(&IslandCfg::default(), SizeClass::Level).0, 254.0);
    }

    #[test]
    fn radius_scales_and_never_exceeds_half_height() {
        let cfg = IslandCfg::default();
        assert_eq!(corner_radius(&cfg, SizeClass::Collapsed, 2.0), 34.0);
        assert_eq!(corner_radius(&cfg, SizeClass::Popup, 1.0), 28.0);
        let tall = IslandCfg { radius_collapsed: 99.0, ..Default::default() };
        assert_eq!(corner_radius(&tall, SizeClass::Collapsed, 1.0), 17.0);
    }

    #[test]
    fn rect_union_and_contains() {
        let a = RectI { left: 0, top: 0, right: 10, bottom: 10 };
        let b = RectI { left: 5, top: -5, right: 20, bottom: 8 };
        assert_eq!(a.union(&b), RectI { left: 0, top: -5, right: 20, bottom: 10 });
        assert!(a.contains(0, 0) && !a.contains(10, 10));
        let f = RectF { x: 1.0, y: 1.0, w: 4.0, h: 4.0 };
        assert!(f.contains(1.0, 4.9) && !f.contains(5.0, 2.0));
        assert_eq!(f.inset(1.0), RectF { x: 2.0, y: 2.0, w: 2.0, h: 2.0 });
    }

    #[test]
    fn shoulders_only_on_a_hanging_notch_that_is_not_slim() {
        let hang = IslandCfg { shape: Shape::Hanging, ..Default::default() };
        let float = IslandCfg { shape: Shape::Floating, ..Default::default() };
        let none = IslandCfg { shape: Shape::None, ..Default::default() };
        assert_eq!(shoulder_dip(&hang, SizeClass::Collapsed), SHOULDER_DIP);
        assert_eq!(shoulder_dip(&hang, SizeClass::Expanded), SHOULDER_DIP);
        assert_eq!(shoulder_dip(&hang, SizeClass::Slim), 0.0);
        assert_eq!(shoulder_dip(&float, SizeClass::Expanded), 0.0);
        assert_eq!(shoulder_dip(&none, SizeClass::Collapsed), 0.0);
        assert_eq!(shoulder_dip(&none, SizeClass::Expanded), 0.0);
    }

    #[test]
    fn none_has_no_closed_body_and_opens_like_floating() {
        let cfg = IslandCfg { shape: Shape::None, ..IslandCfg::default() };
        assert!(!cfg.draws_closed_pill());
        assert_eq!(island_size_dip(&cfg, SizeClass::Collapsed), (200.0, 34.0));
        let m = RectI { left: 0, top: 0, right: 2560, bottom: 1600 };
        let open = island_rect(m, 1.5, &cfg, SizeClass::Expanded);
        assert_eq!((open.width(), open.height(), open.top), (1350, 750, 12));
    }

    #[test]
    fn the_default_open_size_is_large_and_clamped() {
        assert_eq!(IslandCfg::default().expanded_size(), (900.0, 500.0));
        let size = |w: f32, h: f32| IslandCfg { expanded_w: w, expanded_h: h, ..IslandCfg::default() }.expanded_size();
        assert_eq!(size(100.0, 100.0), (OPEN_WIDTH_MIN, OPEN_HEIGHT_MIN));
        assert_eq!(size(2000.0, 1200.0), (OPEN_WIDTH_MAX, OPEN_HEIGHT_MAX));
        assert_eq!(size(700.0, 350.0), (700.0, 350.0));
    }

    #[test]
    fn default_shape_is_the_hanging_notch() {
        assert_eq!(IslandCfg::default().shape, Shape::Hanging);
    }

    #[test]
    fn the_open_island_is_never_too_narrow_for_its_tabs() {
        let size = |w, h| island_size_dip(&IslandCfg { expanded_w: w, expanded_h: h, ..IslandCfg::default() }, SizeClass::Expanded);
        assert_eq!(size(440.0, 260.0), (OPEN_WIDTH_MIN, 260.0));
        assert_eq!(size(560.0, 500.0), (560.0, 500.0));
        assert_eq!(size(800.0, 500.0), (800.0, 500.0));
        assert_eq!(size(5000.0, 5000.0), (OPEN_WIDTH_MAX, OPEN_HEIGHT_MAX));
    }

    #[test]
    fn the_position_is_a_fraction_of_the_monitor_width_and_clamped() {
        let m = RectI { left: 0, top: 0, right: 2000, bottom: 1000 };
        assert_eq!(anchored_left(m, 200, 0.5), 900);
        assert_eq!(anchored_left(m, 200, 0.25), 400);
        assert_eq!(anchored_left(m, 200, 0.0), 0);
        assert_eq!(anchored_left(m, 200, 1.0), 1800);
        // Out-of-range positions are the same as the nearest edge.
        assert_eq!(anchored_left(m, 200, -3.0), 0);
        assert_eq!(anchored_left(m, 200, 3.0), 1800);
    }

    #[test]
    fn every_size_stays_on_its_monitor_at_every_position() {
        let m = RectI { left: -1920, top: -200, right: 0, bottom: 880 };
        for shape in [Shape::Hanging, Shape::Floating, Shape::None] {
            for position in [0.0, 0.1, 0.5, 0.9, 1.0] {
                let cfg = IslandCfg { shape, position, ..IslandCfg::default() };
                for scale in [1.0, 1.25, 1.5] {
                    let frame = frame_rect(m, scale, &cfg);
                    for size in SizeClass::ALL {
                        let r = island_rect(m, scale, &cfg, size);
                        assert!(r.left >= m.left && r.right <= m.right, "{shape:?} {position} {scale} {size:?}: {r:?}");
                        assert!(r.top >= m.top, "{shape:?} {position} {scale} {size:?}: {r:?}");
                        assert_eq!(frame.union(&r), frame, "{shape:?} {position} {scale} {size:?}");
                    }
                }
            }
        }
    }

    #[test]
    fn the_open_island_centres_on_the_pill_position() {
        let m = RectI { left: 0, top: 0, right: 2560, bottom: 1600 };
        let cfg = IslandCfg { position: 0.75, ..IslandCfg::default() };
        let pill = island_rect(m, 1.0, &cfg, SizeClass::Collapsed);
        let open = island_rect(m, 1.0, &cfg, SizeClass::Expanded);
        let centre = |r: RectI| r.left + r.width() / 2;
        assert_eq!(centre(pill), 1920);
        assert_eq!(centre(open), centre(pill));
        assert_eq!(centre(pill), m.left + (m.width() as f32 * 0.75) as i32);
    }

    #[test]
    fn a_dragged_centre_becomes_a_monitor_fraction() {
        let m = RectI { left: -1920, top: -200, right: 0, bottom: 880 };
        assert_eq!(position_from_center(m, -1920.0), 0.0);
        assert_eq!(position_from_center(m, -960.0), 0.5);
        assert_eq!(position_from_center(m, 0.0), 1.0);
        assert_eq!(position_from_center(m, -4000.0), 0.0);
        assert_eq!(position_from_center(m, 100.0), 1.0);
        // Reading the centre back and placing the same size is stable, even
        // when the clamp moved the requested centre inwards or the width is
        // an odd number of physical pixels.
        for scale in [1.0, 1.25, 1.5] {
            for size in SizeClass::ALL {
                for position in [0.0, 0.2, 0.5, 0.8, 1.0] {
                    let cfg = IslandCfg { position, ..IslandCfg::default() };
                    let r = island_rect(m, scale, &cfg, size);
                    let centre = r.left as f32 + r.width() as f32 / 2.0;
                    let p = position_for_island(m, centre, r.width());
                    let again = island_rect(m, scale, &IslandCfg { position: p, ..cfg }, size);
                    assert_eq!(again, r, "{scale} {size:?} {position} became {p}");
                }
            }
        }
    }

    #[test]
    fn the_resize_grip_is_only_on_the_open_bottom_right_corner() {
        let cfg = IslandCfg::default();
        for size in SizeClass::ALL {
            assert_eq!(resize_grip(&cfg, size).is_some(), size == SizeClass::Expanded);
        }
        let g = resize_grip(&cfg, SizeClass::Expanded).unwrap();
        // The hanging body starts below the shoulders: 900 - 12 = 888.
        assert_eq!(g.hit, RectF { x: 866.0, y: 478.0, w: 22.0, h: 22.0 });
        assert_eq!(g.center, (860.0, 472.0));
        assert_eq!(g.radii, [25.0, 22.0]);
        for radius in g.radii {
            for deg in [g.from_deg, g.to_deg] {
                let a = deg.to_radians();
                let x = g.center.0 + radius * a.cos();
                let y = g.center.1 + radius * a.sin();
                assert!(g.hit.contains(x, y), "arc point ({x}, {y}) left the hit area");
            }
        }
    }

    #[test]
    fn the_resize_grip_follows_the_corner_radius_and_stays_in_its_hit_area() {
        for shape in [Shape::Hanging, Shape::Floating, Shape::None] {
            for radius in [12.0, 28.0, 40.0] {
                let cfg = IslandCfg { shape, radius_expanded: radius, ..IslandCfg::default() };
                let g = resize_grip(&cfg, SizeClass::Expanded).unwrap();
                let (w, h) = island_size_dip(&cfg, SizeClass::Expanded);
                let right = w - shoulder_dip(&cfg, SizeClass::Expanded);
                assert_eq!(g.center, (right - radius, h - radius));
                assert_eq!(g.hit, RectF { x: right - 22.0, y: h - 22.0, w: 22.0, h: 22.0 });
                for r in g.radii {
                    assert!(r > 0.0 && r < radius);
                    for deg in [g.from_deg, g.to_deg] {
                        let a = deg.to_radians();
                        let x = g.center.0 + r * a.cos();
                        let y = g.center.1 + r * a.sin();
                        assert!(g.hit.contains(x, y), "{shape:?} r={radius} arc r={r} at {deg}: ({x}, {y})");
                    }
                }
            }
        }
    }

    #[test]
    fn dragging_the_grip_clamps_like_expanded_size() {
        assert_eq!(dragged_open_size(900.0, 500.0, 0.0, 0.0), (900.0, 500.0));
        // The island is centred, so the right edge moves half the width.
        assert_eq!(dragged_open_size(900.0, 500.0, 100.0, 50.0), (1100.0, 550.0));
        assert_eq!(dragged_open_size(900.0, 500.0, -1000.0, -1000.0), (OPEN_WIDTH_MIN, OPEN_HEIGHT_MIN));
        assert_eq!(dragged_open_size(900.0, 500.0, 5000.0, 5000.0), (OPEN_WIDTH_MAX, OPEN_HEIGHT_MAX));
        let cfg = IslandCfg { expanded_w: 100.0, expanded_h: 5000.0, ..IslandCfg::default() };
        assert_eq!(cfg.expanded_size(), clamp_open_size(100.0, 5000.0));
    }

    #[test]
    fn a_point_on_the_open_island_keeps_its_dip_after_a_resize() {
        let monitor = RectI { left: -1600, top: 0, right: 0, bottom: 1000 };
        for shape in [Shape::Hanging, Shape::Floating, Shape::None] {
            for scale in [1.0, 1.25, 1.5] {
                let mut cfg = IslandCfg { shape, ..IslandCfg::default() };
                for (w, h) in [(900.0, 500.0), (700.0, 350.0), (1100.0, 650.0), (520.0, 200.0)] {
                    cfg.expanded_w = w;
                    cfg.expanded_h = h;
                    let target = island_rect(monitor, scale, &cfg, SizeClass::Expanded);
                    let frame = frame_rect(monitor, scale, &cfg);
                    let (cw, ch) = island_size_dip(&cfg, SizeClass::Expanded);
                    let sh = shoulder_dip(&cfg, SizeClass::Expanded);
                    let body = RectF { x: sh, y: 0.0, w: cw - 2.0 * sh, h: ch };
                    // A tab-row point, and the resize grip's corner.
                    for dip in [
                        (body.x + body.w * 0.25, 20.0),
                        (body.x + body.w - 4.0, body.h - 4.0),
                    ] {
                        let screen = (
                            target.left + (dip.0 * scale).round() as i32,
                            target.top + (dip.1 * scale).round() as i32,
                        );
                        assert!(
                            frame.contains(screen.0, screen.1),
                            "{shape:?} {scale} {w}x{h}"
                        );
                        let back = screen_to_island_dip(screen, target, scale);
                        assert!(
                            (back.0 - dip.0).abs() <= 0.5 / scale + 1e-4,
                            "{shape:?} {scale} {w}x{h}: {back:?} vs {dip:?}"
                        );
                        assert!(
                            (back.1 - dip.1).abs() <= 0.5 / scale + 1e-4,
                            "{shape:?} {scale} {w}x{h}: {back:?} vs {dip:?}"
                        );
                    }
                }
            }
        }
    }
}
