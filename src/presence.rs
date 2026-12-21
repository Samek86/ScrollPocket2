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
///
/// Fullscreen is governed only by `hide_in_fullscreen`: off keeps the
/// normal pill, on hides it. The dodge setting is for maximised windows
/// (where the pill would cover tabs), so it must not shrink the island
/// over a fullscreen app the user chose to show it on. A fullscreen
/// window also counts as covering/maximised in `screen_state`, hence
/// the fullscreen branch comes first and returns either way.
pub fn presence(fullscreen: bool, maximized: bool, cfg: &IslandCfg) -> Presence {
    if fullscreen {
        return if cfg.hide_in_fullscreen {
            Presence::Hidden
        } else {
            Presence::Normal
        };
    }
    if maximized && cfg.dodge == Dodge::Slim {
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
    fn fullscreen_without_hide_keeps_the_pill() {
        // Dodge is for maximised windows only; a fullscreen window also
        // reports maximised, and must still keep the normal pill.
        assert_eq!(presence(true, false, &cfg(false, Dodge::Slim)), Presence::Normal);
        assert_eq!(presence(true, true, &cfg(false, Dodge::Slim)), Presence::Normal);
        assert_eq!(presence(true, true, &cfg(false, Dodge::Off)), Presence::Normal);
        assert_eq!(presence(true, true, &cfg(true, Dodge::Slim)), Presence::Hidden);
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
}
