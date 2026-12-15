//! Analog clock: the tab, the hand angles, and a desktop clock window.
//!
//! The first generation's clock had one local time zone only, so this one
//! does too. The desktop clock is a round, topmost widget: drag it to move,
//! right-click or close it to put it away; its place is remembered.

pub mod face;
pub mod panel;
pub mod window;

use std::cell::RefCell;
use std::io;

use chrono::{Datelike, Local, Timelike};
use serde::{Deserialize, Serialize};

pub use panel::ClockPanel;

use crate::config::Theme;
use crate::render::device::RenderDevice;

pub const MIN_DESKTOP_OPACITY: f32 = 0.2;

/// The desktop clock's own theme, independent of the app theme.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum DesktopClockTheme {
    #[default]
    Dark,
    Light,
}

/// Keeps the desktop clock visible even at the lowest setting.
pub fn clamp_desktop_opacity(opacity: f32) -> f32 {
    if opacity.is_nan() {
        1.0
    } else {
        opacity.clamp(MIN_DESKTOP_OPACITY, 1.0)
    }
}

fn default_desktop_opacity() -> f32 {
    1.0
}

fn deserialize_desktop_opacity<'de, D: serde::Deserializer<'de>>(d: D) -> Result<f32, D::Error> {
    Ok(clamp_desktop_opacity(f32::deserialize(d)?))
}

pub const SETTINGS_FILE: &str = "clock.json";

/// Degrees clockwise from 12 o'clock for the three hands.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ClockAngles {
    pub hour: f32,
    pub minute: f32,
    pub second: f32,
}

impl ClockAngles {
    /// The first generation's formulas: hour and minute hands move with the
    /// minutes and seconds, the second hand jumps once a second.
    pub fn at(hour: u32, minute: u32, second: u32) -> ClockAngles {
        Self::at_precise(hour, minute, second, 0)
    }

    /// With milliseconds for a smooth second hand.
    pub fn at_precise(hour: u32, minute: u32, second: u32, millis: u32) -> ClockAngles {
        let (h, m, s) = (
            (hour % 12) as f32,
            (minute % 60) as f32,
            (second % 60) as f32,
        );
        let ms = (millis % 1000) as f32;
        ClockAngles {
            hour: h * 30.0 + m * 0.5 + s / 120.0 + ms / 120_000.0,
            minute: m * 6.0 + s * 0.1 + ms / 10_000.0,
            second: s * 6.0 + ms * 0.006,
        }
    }
}

pub fn hand_angles(hour: u32, minute: u32, second: u32) -> ClockAngles {
    ClockAngles::at(hour, minute, second)
}

pub fn hand_angles_precise(hour: u32, minute: u32, second: u32, millis: u32) -> ClockAngles {
    ClockAngles::at_precise(hour, minute, second, millis)
}

pub fn hour_angle(hour: u32, minute: u32, second: u32) -> f32 {
    ClockAngles::at(hour, minute, second).hour
}

pub fn minute_angle(hour: u32, minute: u32, second: u32) -> f32 {
    let _ = hour;
    ClockAngles::at(0, minute, second).minute
}

pub fn second_angle(second: u32) -> f32 {
    ClockAngles::at(0, 0, second).second
}

pub fn digital_time(now: &chrono::DateTime<Local>) -> String {
    format!("{:02}:{:02}:{:02}", now.hour(), now.minute(), now.second())
}

pub fn digital_date(now: &chrono::DateTime<Local>) -> String {
    let day = crate::calendar::dates::Day {
        year: now.year(),
        month: now.month() as u8,
        day: now.day() as u8,
    };
    crate::calendar::text::date_long(day)
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ClockSettings {
    pub desktop_open: bool,
    pub x: i32,
    pub y: i32,
    pub has_position: bool,
    pub second_hand: bool,
    pub smooth: bool,
    pub numbers: bool,
    pub date: bool,
    pub desktop_theme: DesktopClockTheme,
    #[serde(
        default = "default_desktop_opacity",
        deserialize_with = "deserialize_desktop_opacity"
    )]
    pub desktop_opacity: f32,
}

impl Default for ClockSettings {
    fn default() -> Self {
        ClockSettings {
            desktop_open: false,
            x: 0,
            y: 0,
            has_position: false,
            second_hand: true,
            smooth: true,
            numbers: true,
            date: true,
            desktop_theme: DesktopClockTheme::Dark,
            desktop_opacity: 1.0,
        }
    }
}

impl ClockSettings {
    pub fn file() -> std::path::PathBuf {
        crate::config::data_dir().join(SETTINGS_FILE)
    }

    pub fn load() -> ClockSettings {
        crate::kept::load::<ClockSettings>(&Self::file()).sanitized()
    }

    fn sanitized(mut self) -> ClockSettings {
        self.desktop_opacity = clamp_desktop_opacity(self.desktop_opacity);
        self
    }

    pub fn save(&self) -> io::Result<()> {
        crate::kept::save(&Self::file(), self)
    }
}

struct State {
    settings: Option<ClockSettings>,
    dev: Option<RenderDevice>,
    theme: Theme,
    island: Option<windows::Win32::Foundation::HWND>,
    desktop: Option<window::ClockWindow>,
}

impl State {
    fn new() -> State {
        State {
            settings: None,
            dev: None,
            theme: Theme::default(),
            island: None,
            desktop: None,
        }
    }

    fn settings(&mut self) -> &ClockSettings {
        if self.settings.is_none() {
            self.settings = Some(ClockSettings::load());
        }
        self.settings.as_ref().expect("clock settings")
    }

    fn settings_mut(&mut self) -> &mut ClockSettings {
        if self.settings.is_none() {
            self.settings = Some(ClockSettings::load());
        }
        self.settings.as_mut().expect("clock settings")
    }
}

thread_local! {
    static STATE: RefCell<State> = RefCell::new(State::new());
}

pub fn init(dev: &RenderDevice, theme: &Theme, island: windows::Win32::Foundation::HWND) {
    STATE.with(|cell| {
        let mut state = cell.borrow_mut();
        state.dev = Some(dev.clone());
        state.theme = theme.clone();
        state.island = Some(island);
        let settings = state.settings().clone();
        if settings.desktop_open && state.desktop.is_none() {
            state.desktop = window::ClockWindow::open(dev, theme, island, &settings);
        }
    });
}

pub fn set_theme(theme: &Theme) {
    STATE.with(|cell| {
        let mut state = cell.borrow_mut();
        state.theme = theme.clone();
        if let Some(desktop) = state.desktop.as_mut() {
            desktop.set_theme(theme);
        }
    });
}

pub fn settings_snapshot() -> ClockSettings {
    STATE.with(|cell| cell.borrow_mut().settings().clone())
}

pub fn update_settings(f: impl FnOnce(&mut ClockSettings)) {
    STATE.with(|cell| {
        let mut state = cell.borrow_mut();
        let mut settings = state.settings().clone();
        f(&mut settings);
        settings = settings.sanitized();
        *state.settings_mut() = settings.clone();
        let _ = settings.save();
        if let Some(desktop) = state.desktop.as_mut() {
            desktop.apply_settings(&settings);
        }
    });
}

/// Changes the desktop opacity at once; `save` is false while dragging.
pub fn set_desktop_opacity(opacity: f32, save: bool) {
    STATE.with(|cell| {
        let mut state = cell.borrow_mut();
        let mut settings = state.settings().clone();
        settings.desktop_opacity = clamp_desktop_opacity(opacity);
        *state.settings_mut() = settings.clone();
        if save {
            let _ = settings.save();
        }
        if let Some(desktop) = state.desktop.as_mut() {
            desktop.apply_settings(&settings);
        }
    });
}

pub fn desktop_is_open() -> bool {
    STATE.with(|cell| cell.borrow().desktop.is_some())
}

pub fn toggle_desktop() {
    STATE.with(|cell| {
        let mut state = cell.borrow_mut();
        if state.desktop.take().is_some() {
            state.settings_mut().desktop_open = false;
            let _ = state.settings().save();
            return;
        }
        let settings = state.settings().clone();
        let (Some(dev), Some(island), theme) =
            (state.dev.clone(), state.island, state.theme.clone())
        else {
            return;
        };
        match window::ClockWindow::open(&dev, &theme, island, &settings) {
            Some(window) => {
                state.desktop = Some(window);
                state.settings_mut().desktop_open = true;
                let _ = state.settings().save();
            }
            None => {
                state.settings_mut().desktop_open = false;
                let _ = state.settings().save();
            }
        }
    });
}

/// The open desktop clock moves; the app's background timer drives it.
pub fn background_tick_ms() -> Option<u32> {
    STATE.with(|cell| {
        let mut state = cell.borrow_mut();
        let settings = state.settings();
        let fast = settings.smooth && settings.second_hand;
        state.desktop.as_ref().map(|_| if fast { 50 } else { 200 })
    })
}

pub fn tick() {
    STATE.with(|cell| {
        if let Some(desktop) = cell.borrow_mut().desktop.as_ref() {
            desktop.draw();
        }
    });
}

pub fn on_window_message(raw: usize, hwnd: isize) {
    STATE.with(|cell| {
        let mut state = cell.borrow_mut();
        let Some(msg) = window::WindowMsg::from_raw(raw) else {
            return;
        };
        let hwnd = windows::Win32::Foundation::HWND(hwnd as *mut _);
        if state
            .desktop
            .as_ref()
            .is_none_or(|desktop| desktop.hwnd() != hwnd)
        {
            return;
        }
        match msg {
            window::WindowMsg::Moved => {
                if let Some(desktop) = state.desktop.as_ref() {
                    let (x, y) = desktop.position();
                    let settings = state.settings_mut();
                    settings.x = x;
                    settings.y = y;
                    settings.has_position = true;
                    let _ = settings.save();
                }
            }
            window::WindowMsg::Dpi => {
                if let Some(desktop) = state.desktop.as_mut() {
                    desktop.refresh_dpi();
                }
            }
            window::WindowMsg::Hide => {
                state.desktop = None;
                state.settings_mut().desktop_open = false;
                let _ = state.settings().save();
            }
        }
    });
}

pub fn shutdown() {
    STATE.with(|cell| {
        let mut state = cell.borrow_mut();
        let settings = state.settings().clone();
        let _ = settings.save();
        state.desktop = None;
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn old_clock_json_keeps_the_dark_desktop_look() {
        let old = r#"{
            "desktop_open": true,
            "x": 12,
            "y": 34,
            "has_position": true,
            "second_hand": false,
            "smooth": false,
            "numbers": false,
            "date": false
        }"#;
        let settings: ClockSettings = serde_json::from_str(old).unwrap();
        assert_eq!(settings.desktop_theme, DesktopClockTheme::Dark);
        assert_eq!(settings.desktop_opacity, 1.0);
        assert!(settings.desktop_open);
        assert!(!settings.second_hand);
    }

    #[test]
    fn desktop_opacity_is_clamped_when_settings_are_read_or_changed() {
        assert_eq!(clamp_desktop_opacity(0.0), MIN_DESKTOP_OPACITY);
        assert_eq!(clamp_desktop_opacity(0.7), 0.7);
        assert_eq!(clamp_desktop_opacity(1.5), 1.0);
        assert_eq!(clamp_desktop_opacity(f32::NAN), 1.0);

        let direct: ClockSettings = serde_json::from_str(r#"{"desktop_opacity": 0.05}"#).unwrap();
        assert_eq!(direct.desktop_opacity, MIN_DESKTOP_OPACITY);
        let direct: ClockSettings = serde_json::from_str(r#"{"desktop_opacity": 9.0}"#).unwrap();
        assert_eq!(direct.desktop_opacity, 1.0);

        let low = ClockSettings {
            desktop_opacity: 0.1,
            ..ClockSettings::default()
        }
        .sanitized();
        assert_eq!(low.desktop_opacity, MIN_DESKTOP_OPACITY);
        let high = ClockSettings {
            desktop_opacity: 4.0,
            ..ClockSettings::default()
        }
        .sanitized();
        assert_eq!(high.desktop_opacity, 1.0);
    }

    #[test]
    fn the_desktop_theme_is_stored_as_lowercase_json() {
        assert_eq!(
            serde_json::to_string(&DesktopClockTheme::Dark).unwrap(),
            r#""dark""#
        );
        assert_eq!(
            serde_json::to_string(&DesktopClockTheme::Light).unwrap(),
            r#""light""#
        );
    }

    #[test]
    fn hands_are_twelve_degrees_per_hour_and_sixty_per_minute() {
        let a = hand_angles(0, 0, 0);
        assert_eq!(
            a,
            ClockAngles {
                hour: 0.0,
                minute: 0.0,
                second: 0.0
            }
        );
        let a = hand_angles(3, 0, 0);
        assert_eq!(a.hour, 90.0);
        assert_eq!(a.minute, 0.0);
        let a = hand_angles(6, 30, 0);
        assert_eq!(a.hour, 195.0);
        assert_eq!(a.minute, 180.0);
        let a = hand_angles(9, 15, 30);
        assert_eq!(a.hour, 277.75);
        assert_eq!(a.minute, 93.0);
        assert_eq!(a.second, 180.0);
    }

    #[test]
    fn the_hour_hand_wraps_and_minutes_move_it() {
        assert_eq!(hour_angle(12, 0, 0), 0.0);
        assert!((hour_angle(23, 59, 59) - 359.991_666).abs() < 0.001);
        assert_eq!(minute_angle(12, 10, 0), 60.0);
        assert_eq!(second_angle(15), 90.0);
        assert_eq!(second_angle(60), 0.0);
    }

    #[test]
    fn a_smooth_second_hand_uses_milliseconds() {
        let a = hand_angles_precise(12, 0, 0, 500);
        assert_eq!(a.second, 3.0);
        assert_eq!(a.minute, 0.05);
        assert!((a.hour - 500.0 / 120_000.0).abs() < 0.000_001);
    }
}
