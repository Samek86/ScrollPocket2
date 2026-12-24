//! Whether the island should be hidden, slim or normal, and hover dwell.
//! Pure logic; the Win32 side lives in `app.rs`.

use crate::config::{Dodge, Idle, IslandCfg};
use crate::layout::{RectI, SizeClass};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Presence {
    /// Not shown at all (fullscreen app, with `hide_in_fullscreen`).
    Hidden,
    /// A thin line at the top edge (a maximized window is under the island).
    Slim,
    Normal,
}

/// Decides how the island shows given what is on its monitor.
pub fn presence(fullscreen: bool, maximized: bool, cfg: &IslandCfg) -> Presence {
    if fullscreen && cfg.hide_in_fullscreen {
        return Presence::Hidden;
    }
    if (fullscreen || maximized) && cfg.dodge == Dodge::Slim {
        return Presence::Slim;
    }
    Presence::Normal
}

/// Whether the island window should be put back in the topmost band.
///
/// Maximising another app (notably on Windows 10) can leave a topmost
/// window behind the newly maximised one even though its extended style
/// still says topmost, so foreground changes re-assert it. A paused or
/// fullscreen-hidden island, and a closed pill the user chose not to
/// draw, stay out of the way.
pub fn should_reassert_topmost(paused: bool, presence: Presence, pill_hidden: bool) -> bool {
    !paused && presence != Presence::Hidden && !pill_hidden
}

/// The size the island takes while closed; `live` is whether something
/// (music) is going on.
pub fn rest_size(presence: Presence, live: bool, idle: Idle) -> SizeClass {
    match (presence, live, idle) {
        (Presence::Slim, _, _) | (_, false, Idle::Line) => SizeClass::Slim,
        (_, false, Idle::Clock) => SizeClass::Idle,
        _ => SizeClass::Collapsed,
    }
}

/// Tracks how long the pointer has rested on the closed island.
#[derive(Default)]
pub struct HoverDwell {
    since: Option<u64>,
    fired: bool,
    /// Set after the island closes: the pointer must leave before it can
    /// open again (otherwise a pointer resting on the closed island would
    /// reopen it straight away, over and over).
    blocked: bool,
}

impl HoverDwell {
    /// Feed the pointer state at `now_ms`; returns true once per stay, when
    /// the pointer has been inside for at least `delay_ms`.
    pub fn update(&mut self, inside: bool, now_ms: u64, delay_ms: u32) -> bool {
        if !inside {
            *self = Self::default();
            return false;
        }
        if self.blocked {
            return false;
        }
        let since = *self.since.get_or_insert(now_ms);
        if !self.fired && now_ms - since >= delay_ms as u64 {
            self.fired = true;
            return true;
        }
        false
    }

    pub fn block_until_leave(&mut self) {
        self.blocked = true;
    }
}

/// Auto-close on mouse leave for one opening of the island.
///
/// It starts disarmed: the pointer may be on its way from anywhere (the top
/// edge, another screen), and leaving the window before it has ever been
/// inside must not close the island. The first time the pointer is inside
/// arms it; after that, leaving closes as usual. Opening again disarms it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct LeaveGuard {
    armed: bool,
}

impl LeaveGuard {
    /// The island has just opened.
    pub fn opened(&mut self) {
        self.armed = false;
    }

    /// The pointer is inside the island's window.
    pub fn entered(&mut self) {
        self.armed = true;
    }

    /// Whether a mouse leave closes the island now.
    pub fn closes_on_leave(self) -> bool {
        self.armed
    }
}

/// What a file drag from another app just did at the island.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DragNews {
    Entered,
    Left,
    Dropped,
}

/// How long a file drag that has left the island may still hold it open
/// while the button stays down. A safety bound only: the button coming up
/// ends the hold long before this in normal use.
pub const DRAG_LEFT_HOLD_MS: u64 = 30_000;
/// How long a drag last seen over the island holds it open with no
/// button reading: `GetAsyncKeyState` can read "up" for a drag from a
/// process at another integrity level, so the over state must not be
/// keyed off the button alone. DragOver refreshes this while aiming.
pub const DRAG_OVER_HOLD_MS: u64 = 5_000;

/// A file drag from another app (Explorer) over the island.
///
/// While the drag is over the island the island must not auto-close: the
/// pointer is aiming at a drop target, and OLE drags deliver no
/// `WM_MOUSEMOVE` to cancel a pending collapse with. Leaving the island
/// mid-drag (overshooting the shelf, say) must not close it either, or
/// the drop target is gone and the drag can only re-enter through the
/// closed pill. So the hold lasts until the button comes up, bounded by
/// `DRAG_LEFT_HOLD_MS` after the drag left.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct DragHold {
    over: bool,
    seen_at: u64,
    left_at: Option<u64>,
}

impl DragHold {
    /// The drag entered (or is still over) the island.
    pub fn entered(&mut self, now_ms: u64) {
        self.over = true;
        self.seen_at = now_ms;
        self.left_at = None;
    }

    /// The drag left the island without dropping.
    pub fn left(&mut self, now_ms: u64) {
        self.over = false;
        self.left_at = Some(now_ms);
    }

    /// The drag ended on the island; the drop's own hold takes over.
    pub fn dropped(&mut self) {
        self.over = false;
        self.left_at = None;
    }

    /// The button came up: a drag that had left is over. One still over
    /// the island is not cleared here (the button can read up falsely);
    /// its leave/drop, or `DRAG_OVER_HOLD_MS` of silence, ends it.
    pub fn button_up(&mut self) {
        self.left_at = None;
    }

    /// Whether auto-close must wait for this drag now.
    pub fn holds(self, now_ms: u64, button_down: bool) -> bool {
        (self.over
            && (button_down || now_ms.saturating_sub(self.seen_at) < DRAG_OVER_HOLD_MS))
            || self
                .left_at
                .is_some_and(|t| button_down && now_ms.saturating_sub(t) < DRAG_LEFT_HOLD_MS)
    }
}

/// The area that counts as "on the island" while it is open: its window
/// plus the strip above it up to the monitor's top edge (where the slim line
/// and the screen edge are), so resting there doesn't close it.
pub fn hover_zone(window: RectI, monitor_top: i32) -> RectI {
    RectI { top: monitor_top.min(window.top), ..window }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cfg(hide: bool, dodge: Dodge) -> IslandCfg {
        IslandCfg { hide_in_fullscreen: hide, dodge, ..IslandCfg::default() }
    }

    #[test]
    fn fullscreen_shows_by_default() {
        assert_ne!(
            presence(true, false, &IslandCfg::default()),
            Presence::Hidden
        );
    }

    #[test]
    fn fullscreen_hides_when_enabled() {
        assert_eq!(presence(true, false, &cfg(true, Dodge::Slim)), Presence::Hidden);
    }

    #[test]
    fn fullscreen_without_hide_falls_back_to_dodge() {
        assert_eq!(presence(true, false, &cfg(false, Dodge::Slim)), Presence::Slim);
        assert_eq!(presence(true, false, &cfg(false, Dodge::Off)), Presence::Normal);
    }

    #[test]
    fn with_nothing_going_on_the_empty_pill_goes() {
        assert_eq!(rest_size(Presence::Normal, false, Idle::Clock), SizeClass::Idle);
        assert_eq!(rest_size(Presence::Normal, false, Idle::Line), SizeClass::Slim);
        assert_eq!(rest_size(Presence::Normal, false, Idle::Pill), SizeClass::Collapsed);
        assert_eq!(rest_size(Presence::Normal, true, Idle::Line), SizeClass::Collapsed);
        assert_eq!(rest_size(Presence::Slim, true, Idle::Clock), SizeClass::Slim);
    }

    #[test]
    fn maximized_goes_slim_unless_dodge_off() {
        assert_eq!(presence(false, true, &cfg(true, Dodge::Slim)), Presence::Slim);
        assert_eq!(presence(false, true, &cfg(true, Dodge::Off)), Presence::Normal);
        assert_eq!(presence(false, false, &cfg(true, Dodge::Slim)), Presence::Normal);
    }

    #[test]
    fn topmost_is_reasserted_only_for_a_visible_island() {
        assert!(should_reassert_topmost(false, Presence::Normal, false));
        assert!(should_reassert_topmost(false, Presence::Slim, false));
        assert!(!should_reassert_topmost(true, Presence::Normal, false));
        assert!(!should_reassert_topmost(false, Presence::Hidden, false));
        assert!(!should_reassert_topmost(false, Presence::Normal, true));
    }

    #[test]
    fn dwell_fires_once_after_delay_and_resets_on_leave() {
        let mut d = HoverDwell::default();
        assert!(!d.update(true, 1000, 250));
        assert!(!d.update(true, 1200, 250));
        assert!(d.update(true, 1250, 250));
        assert!(!d.update(true, 1400, 250), "fires once per stay");
        assert!(!d.update(false, 1500, 250));
        assert!(!d.update(true, 1600, 250));
        assert!(d.update(true, 1850, 250));
    }

    #[test]
    fn blocked_dwell_needs_a_leave_before_firing_again() {
        let mut d = HoverDwell::default();
        d.block_until_leave();
        assert!(!d.update(true, 0, 0));
        assert!(!d.update(true, 1000, 250), "still blocked while the pointer never left");
        assert!(!d.update(false, 1100, 250));
        assert!(!d.update(true, 1200, 250));
        assert!(d.update(true, 1450, 250));
    }

    #[test]
    fn hover_zone_reaches_the_monitor_top() {
        let w = RectI { left: 600, top: 10, right: 1300, bottom: 335 };
        let z = hover_zone(w, 0);
        assert_eq!(z, RectI { left: 600, top: 0, right: 1300, bottom: 335 });
        assert!(z.contains(900, 3), "pointer on the slim line counts as inside the open island");
    }

    #[test]
    fn zero_delay_fires_immediately() {
        let mut d = HoverDwell::default();
        assert!(d.update(true, 5, 0));
    }

    #[test]
    fn a_leave_before_the_pointer_has_been_inside_does_not_close() {
        let mut g = LeaveGuard::default();
        g.opened();
        assert!(!g.closes_on_leave());
    }

    #[test]
    fn a_leave_after_the_pointer_has_been_inside_closes() {
        let mut g = LeaveGuard::default();
        g.opened();
        g.entered();
        assert!(g.closes_on_leave());
    }

    #[test]
    fn reopening_disarms_until_the_pointer_comes_back() {
        let mut g = LeaveGuard::default();
        g.opened();
        g.entered();
        assert!(g.closes_on_leave());
        g.opened();
        assert!(!g.closes_on_leave());
        g.entered();
        assert!(g.closes_on_leave());
    }

    #[test]
    fn entering_again_keeps_it_armed() {
        let mut g = LeaveGuard::default();
        g.opened();
        g.entered();
        g.entered();
        assert!(g.closes_on_leave());
    }

    #[test]
    fn a_drag_over_the_island_holds_it_open() {
        let mut d = DragHold::default();
        assert!(!d.holds(0, true));
        d.entered(0);
        assert!(d.holds(0, true));
        assert!(d.holds(60_000, true), "aiming at the shelf takes as long as it takes");
        assert!(d.holds(4_000, false), "the button can read up across integrity levels");
        assert!(!d.holds(DRAG_OVER_HOLD_MS, false), "but silence with no button ends a stale over");
    }

    #[test]
    fn a_drag_that_left_holds_until_the_button_comes_up() {
        let mut d = DragHold::default();
        d.entered(0);
        d.left(1_000);
        assert!(d.holds(2_000, true), "overshooting the shelf must not lose the drop target");
        assert!(!d.holds(2_000, false), "dropped or cancelled elsewhere: close as usual");
        d.button_up();
        assert!(!d.holds(3_000, true), "a later press is not that drag");
    }

    #[test]
    fn a_left_drag_hold_is_bounded() {
        let mut d = DragHold::default();
        d.entered(0);
        d.left(1_000);
        assert!(d.holds(1_000 + DRAG_LEFT_HOLD_MS - 1, true));
        assert!(!d.holds(1_000 + DRAG_LEFT_HOLD_MS, true));
    }

    #[test]
    fn dropping_or_reentering_ends_the_left_hold() {
        let mut d = DragHold::default();
        d.entered(0);
        d.dropped();
        assert!(!d.holds(0, true));
        d.entered(0);
        d.left(1_000);
        d.entered(0);
        assert!(d.holds(1_000 + DRAG_LEFT_HOLD_MS, true), "back over the island");
    }
}
