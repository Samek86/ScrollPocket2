//! Analog clock: the tab, the hand angles, and a desktop clock window.
//!
//! The first generation's clock had one local time zone only, so this one
//! does too. The desktop clock is a round, topmost widget: drag it to move,
//! right-click for its options, close it to put it away; its place is remembered.

pub mod face;
pub mod panel;
pub mod window;

use std::cell::RefCell;
use std::io;

use chrono::{Datelike, Local, Timelike};
use serde::{Deserialize, Serialize};
use windows::Win32::Foundation::HWND;

pub use panel::ClockPanel;

use crate::config::Theme;
use crate::render::device::RenderDevice;
use crate::sticky::menu::{self, ActionItem, MenuItem};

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
    crate::calendar::text::time_of_day(now.hour(), now.minute(), Some(now.second()))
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
    /// This session could not read the settings file, so it must not be saved.
    #[serde(skip)]
    load_failed: bool,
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
            load_failed: false,
        }
    }
}

impl ClockSettings {
    pub fn file() -> std::path::PathBuf {
        crate::config::data_dir().join(SETTINGS_FILE)
    }

    pub fn load() -> ClockSettings {
        Self::load_from(&Self::file())
    }

    pub fn load_from(file: &std::path::Path) -> ClockSettings {
        let (mut settings, failed) = crate::kept::load_checked::<ClockSettings>(file);
        settings.load_failed = failed;
        settings.sanitized()
    }

    pub fn load_failed(&self) -> bool {
        self.load_failed
    }

    fn sanitized(mut self) -> ClockSettings {
        self.desktop_opacity = clamp_desktop_opacity(self.desktop_opacity);
        self
    }

    pub fn save(&self) -> io::Result<()> {
        self.save_to(&Self::file())
    }

    pub fn save_to(&self, file: &std::path::Path) -> io::Result<()> {
        if self.load_failed {
            crate::log::debug(&format!(
                "refusing to save {}; the file could not be read",
                file.display()
            ));
            return Err(io::Error::other(
                "refusing to save because the file could not be read",
            ));
        }
        crate::kept::save(file, self)
    }
}

// The right-click menu's command ids. `MENU_CLOSE` is the bottom entry.
const MENU_SECOND_HAND: usize = 1;
const MENU_SMOOTH: usize = 2;
const MENU_NUMBERS: usize = 3;
const MENU_DATE: usize = 4;
const MENU_THEME_DARK: usize = 5;
const MENU_THEME_LIGHT: usize = 6;
const MENU_OPACITY_100: usize = 7;
const MENU_OPACITY_80: usize = 8;
const MENU_OPACITY_60: usize = 9;
const MENU_OPACITY_40: usize = 10;
const MENU_CLOSE: usize = 11;

/// The opacity steps offered by the menu, from the fullest to the faintest.
const OPACITY_STEPS: [(usize, &str, f32); 4] = [
    (MENU_OPACITY_100, "100%", 1.0),
    (MENU_OPACITY_80, "80%", 0.8),
    (MENU_OPACITY_60, "60%", 0.6),
    (MENU_OPACITY_40, "40%", 0.4),
];

#[derive(Clone, Copy, Debug, PartialEq)]
enum MenuAction {
    SecondHand,
    Smooth,
    Numbers,
    Date,
    ThemeDark,
    ThemeLight,
    SetOpacity(f32),
    Close,
}

fn menu_action(command: usize) -> Option<MenuAction> {
    for &(id, _, opacity) in OPACITY_STEPS.iter() {
        if id == command {
            return Some(MenuAction::SetOpacity(opacity));
        }
    }
    Some(match command {
        MENU_SECOND_HAND => MenuAction::SecondHand,
        MENU_SMOOTH => MenuAction::Smooth,
        MENU_NUMBERS => MenuAction::Numbers,
        MENU_DATE => MenuAction::Date,
        MENU_THEME_DARK => MenuAction::ThemeDark,
        MENU_THEME_LIGHT => MenuAction::ThemeLight,
        MENU_CLOSE => MenuAction::Close,
        _ => return None,
    })
}

/// The `OPACITY_STEPS` entry closest to `opacity`; the first wins a tie.
fn nearest_opacity_step(opacity: f32) -> usize {
    let mut best = 0;
    let mut best_distance = f32::INFINITY;
    for (index, &(_, _, step)) in OPACITY_STEPS.iter().enumerate() {
        let distance = (opacity - step).abs();
        if distance < best_distance {
            best = index;
            best_distance = distance;
        }
    }
    best
}

fn close_desktop(state: &mut State) {
    state.desktop = None;
    state.settings_mut().desktop_open = false;
    let _ = state.settings().save();
}

fn menu_item(id: usize, label: &str, checked: bool) -> MenuItem {
    MenuItem::Action(ActionItem {
        checked,
        ..ActionItem::new(id.to_string(), label)
    })
}

fn desktop_menu_items(settings: &ClockSettings) -> Vec<MenuItem> {
    let nearest = nearest_opacity_step(settings.desktop_opacity);
    vec![
        menu_item(
            MENU_SECOND_HAND,
            crate::i18n::text(crate::i18n::key::CLOCK_SECOND),
            settings.second_hand,
        ),
        menu_item(
            MENU_SMOOTH,
            crate::i18n::text(crate::i18n::key::CLOCK_SMOOTH),
            settings.smooth,
        ),
        menu_item(
            MENU_NUMBERS,
            crate::i18n::text(crate::i18n::key::CLOCK_NUMBERS),
            settings.numbers,
        ),
        menu_item(
            MENU_DATE,
            crate::i18n::text(crate::i18n::key::CLOCK_DATE),
            settings.date,
        ),
        MenuItem::Separator,
        MenuItem::Submenu {
            id: "clock.desktop_theme".into(),
            label: crate::i18n::text(crate::i18n::key::CLOCK_DESKTOP_THEME).into(),
            icon: None,
            enabled: true,
            items: vec![
                menu_item(
                    MENU_THEME_DARK,
                    crate::i18n::text(crate::i18n::key::CLOCK_DARK),
                    settings.desktop_theme == DesktopClockTheme::Dark,
                ),
                menu_item(
                    MENU_THEME_LIGHT,
                    crate::i18n::text(crate::i18n::key::CLOCK_LIGHT),
                    settings.desktop_theme == DesktopClockTheme::Light,
                ),
            ],
        },
        MenuItem::Submenu {
            id: "clock.opacity".into(),
            label: crate::i18n::text(crate::i18n::key::CLOCK_OPACITY).into(),
            icon: None,
            enabled: true,
            items: OPACITY_STEPS
                .iter()
                .enumerate()
                .map(|(index, &(id, label, _))| menu_item(id, label, index == nearest))
                .collect(),
        },
        MenuItem::Separator,
        menu_item(
            MENU_CLOSE,
            crate::i18n::text(crate::i18n::key::CLOCK_DESKTOP_CLOSE),
            false,
        ),
    ]
}

/// The clock's right-click menu. The caller snapshots `State`, because the
/// custom menu runs its own message loop.
fn show_desktop_menu(
    dev: Option<&RenderDevice>,
    theme: &Theme,
    island: HWND,
    settings: &ClockSettings,
) -> Option<MenuAction> {
    let dev = dev?;
    let chosen = menu::show(dev, theme, island, desktop_menu_items(settings), |_| {})?;
    menu_action(chosen.parse().ok()?)
}

fn apply_menu_action(action: MenuAction) {
    match action {
        MenuAction::SecondHand => update_settings(|s| s.second_hand = !s.second_hand),
        MenuAction::Smooth => update_settings(|s| s.smooth = !s.smooth),
        MenuAction::Numbers => update_settings(|s| s.numbers = !s.numbers),
        MenuAction::Date => update_settings(|s| s.date = !s.date),
        MenuAction::ThemeDark => {
            update_settings(|s| s.desktop_theme = DesktopClockTheme::Dark)
        }
        MenuAction::ThemeLight => {
            update_settings(|s| s.desktop_theme = DesktopClockTheme::Light)
        }
        MenuAction::SetOpacity(opacity) => {
            update_settings(|s| s.desktop_opacity = opacity)
        }
        MenuAction::Close => STATE.with(|cell| close_desktop(&mut cell.borrow_mut())),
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

/// How often the open desktop clock redraws: a smooth second hand
/// needs 50 ms, a jumping one only has to land near each second, and
/// without a second hand the minute hand moves once a second.
fn desktop_tick_ms(second_hand: bool, smooth: bool) -> u32 {
    match (second_hand, smooth) {
        (true, true) => 50,
        (true, false) => 200,
        (false, _) => 1000,
    }
}

/// The open desktop clock moves; its own app timer drives it, so the
/// panels are not ticked along with the second hand.
pub fn background_tick_ms() -> Option<u32> {
    STATE.with(|cell| {
        let mut state = cell.borrow_mut();
        let settings = state.settings();
        let ms = desktop_tick_ms(settings.second_hand, settings.smooth);
        state.desktop.as_ref().map(|_| ms)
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
    let Some(msg) = window::WindowMsg::from_raw(raw) else {
        return;
    };
    let hwnd = HWND(hwnd as *mut _);
    if msg == window::WindowMsg::Menu {
        // Snapshot what the menu needs and end the borrow before the custom
        // menu runs its own message loop.
        let Some((dev, theme, island, settings)) = STATE.with(|cell| {
            let mut state = cell.borrow_mut();
            if state
                .desktop
                .as_ref()
                .is_none_or(|desktop| desktop.hwnd() != hwnd)
            {
                return None;
            }
            Some((
                state.dev.clone(),
                state.theme.clone(),
                state.island?,
                state.settings().clone(),
            ))
        }) else {
            return;
        };
        if let Some(action) = show_desktop_menu(dev.as_ref(), &theme, island, &settings) {
            apply_menu_action(action);
        }
        return;
    }
    STATE.with(|cell| {
        let mut state = cell.borrow_mut();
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
            window::WindowMsg::Hide => close_desktop(&mut state),
            window::WindowMsg::Menu => {}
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
    fn only_a_smooth_second_hand_redraws_twenty_times_a_second() {
        assert_eq!(desktop_tick_ms(true, true), 50);
        assert_eq!(desktop_tick_ms(true, false), 200);
        assert_eq!(desktop_tick_ms(false, true), 1000);
        assert_eq!(desktop_tick_ms(false, false), 1000);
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

    #[test]
    fn the_menu_commands_keep_close_at_the_bottom() {
        assert_eq!(
            menu_action(MENU_SECOND_HAND),
            Some(MenuAction::SecondHand)
        );
        assert_eq!(menu_action(MENU_SMOOTH), Some(MenuAction::Smooth));
        assert_eq!(menu_action(MENU_NUMBERS), Some(MenuAction::Numbers));
        assert_eq!(menu_action(MENU_DATE), Some(MenuAction::Date));
        assert_eq!(menu_action(MENU_THEME_DARK), Some(MenuAction::ThemeDark));
        assert_eq!(menu_action(MENU_THEME_LIGHT), Some(MenuAction::ThemeLight));
        assert_eq!(menu_action(MENU_CLOSE), Some(MenuAction::Close));

        let options = [
            MENU_SECOND_HAND,
            MENU_SMOOTH,
            MENU_NUMBERS,
            MENU_DATE,
            MENU_THEME_DARK,
            MENU_THEME_LIGHT,
            MENU_OPACITY_100,
            MENU_OPACITY_80,
            MENU_OPACITY_60,
            MENU_OPACITY_40,
        ];
        assert!(options.iter().all(|&id| id < MENU_CLOSE));
        assert_eq!(menu_action(0), None);
        assert_eq!(menu_action(MENU_CLOSE + 1), None);
    }

    #[test]
    fn the_opacity_menu_steps_stay_within_the_allowed_range() {
        for &(id, _, step) in OPACITY_STEPS.iter() {
            assert!(
                (MIN_DESKTOP_OPACITY..=1.0).contains(&step),
                "opacity step {step} is outside the allowed range"
            );
            assert_eq!(menu_action(id), Some(MenuAction::SetOpacity(step)));
        }
        assert_eq!(OPACITY_STEPS[nearest_opacity_step(1.0)].2, 1.0);
        assert_eq!(OPACITY_STEPS[nearest_opacity_step(0.71)].2, 0.8);
        assert_eq!(OPACITY_STEPS[nearest_opacity_step(0.51)].2, 0.6);
        assert_eq!(OPACITY_STEPS[nearest_opacity_step(0.0)].2, 0.4);
    }
    #[test]
    fn the_custom_menu_keeps_toggles_submenus_and_close() {
        let settings = ClockSettings {
            second_hand: true,
            smooth: false,
            numbers: true,
            date: false,
            desktop_theme: DesktopClockTheme::Light,
            desktop_opacity: 0.71,
            ..ClockSettings::default()
        };
        let items = desktop_menu_items(&settings);
        assert_eq!(items.len(), 9);
        assert!(matches!(&items[0], MenuItem::Action(a) if a.id == "1" && a.checked));
        assert!(matches!(&items[1], MenuItem::Action(a) if a.id == "2" && !a.checked));
        assert!(matches!(&items[4], MenuItem::Separator));
        let MenuItem::Submenu { items: theme, .. } = &items[5] else {
            panic!("theme submenu")
        };
        assert!(theme.iter().any(|item| matches!(
            item,
            MenuItem::Action(a) if a.id == MENU_THEME_LIGHT.to_string() && a.checked
        )));
        let MenuItem::Submenu { items: opacity, .. } = &items[6] else {
            panic!("opacity submenu")
        };
        assert!(opacity.iter().any(|item| matches!(
            item,
            MenuItem::Action(a) if a.id == MENU_OPACITY_80.to_string() && a.checked
        )));
        assert!(matches!(&items[7], MenuItem::Separator));
        assert!(matches!(&items[8], MenuItem::Action(a) if a.id == MENU_CLOSE.to_string()));
    }

    #[test]
    fn a_menu_without_the_render_device_is_not_shown() {
        assert_eq!(
            show_desktop_menu(
                None,
                &Theme::default(),
                HWND::default(),
                &ClockSettings::default()
            ),
            None
        );
    }

    fn clock_dir(label: &str) -> std::path::PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "scrollpocket2-clock-{label}-{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn an_unreadable_clock_file_is_not_saved_over() {
        let dir = clock_dir("readfail");
        let file = dir.join("clock.json");
        std::fs::create_dir(&file).unwrap();
        let settings = ClockSettings::load_from(&file);
        assert!(settings.load_failed());
        assert!(settings.clone().sanitized().load_failed());
        let err = settings.save_to(&file).unwrap_err();
        assert!(err.to_string().contains("could not be read"), "{err}");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_damaged_clock_file_is_kept_when_the_bad_rename_fails() {
        let dir = clock_dir("badrename");
        let file = dir.join("clock.json");
        let broken = b"{not json";
        std::fs::write(&file, broken).unwrap();
        let bad = file.with_extension("bad");
        std::fs::create_dir(&bad).unwrap();
        std::fs::write(bad.join("occupied"), b"keep").unwrap();
        let settings = ClockSettings::load_from(&file);
        assert!(settings.load_failed());
        assert!(settings.save_to(&file).unwrap_err().to_string().contains("could not be read"));
        assert_eq!(std::fs::read(&file).unwrap(), broken);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_missing_clock_file_can_be_saved() {
        let dir = clock_dir("missing");
        let file = dir.join("clock.json");
        let settings = ClockSettings::load_from(&file);
        assert!(!settings.load_failed());
        settings.save_to(&file).unwrap();
        assert!(file.is_file());
        let again = ClockSettings::load_from(&file);
        assert!(!again.load_failed());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
