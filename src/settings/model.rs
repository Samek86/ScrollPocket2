//! What the Settings window shows: pages of rows, each bound to one config
//! key. Pure data plus the small maths the window needs.

use crate::config::{Backdrop, Config, Dodge, FollowMode, Idle, Language, Shape, SortBy, with_panel};
use crate::i18n::{self, key};
use crate::layout::{OPEN_HEIGHT_MAX, OPEN_HEIGHT_MIN, OPEN_WIDTH_MAX, OPEN_WIDTH_MIN};
use crate::panels::PanelId;
use crate::window::hotkeys::{Hotkey, Job, JOBS};

#[derive(Clone)]
pub enum Control {
    Toggle { table: &'static str, key: &'static str, get: fn(&Config) -> bool },
    Choice {
        table: &'static str,
        key: &'static str,
        options: Vec<(&'static str, &'static str)>,
        get: fn(&Config) -> &'static str,
    },
    Slider { table: &'static str, key: &'static str, min: f32, max: f32, step: f32, unit: &'static str, get: fn(&Config) -> f32 },
    /// Restores the island's horizontal position to the centre of the monitor.
    ResetPosition,
    Panel(&'static str),
    /// Theme cards with colour swatches (top-level `theme`).
    Themes,
    /// The app version, shown as plain text.
    AppVersion,
    /// Manual update check button and its status line.
    UpdateCheck,
    /// Bridge token text with copy / regenerate buttons.
    BridgeToken,
    /// Data folder path and buttons.
    DataFolder,
    /// 初代バックアップの取り込み。
    ImportBackup,
    /// Calendars followed by their link, and how to add one.
    Calendars,
    /// The file-server team root typed in the Settings window.
    TeamRoot,
    /// Whether that root answers.
    TeamStatus,
    /// グローバルショートカット1件。
    Shortcut(Job),
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum PageId {
    General,
    Team,
    Appearance,
    Behaviour,
    Shortcuts,
    Popups,
    Tabs,
    Calendar,
    Weather,
    Train,
    Clipboard,
    TaskMgr,
    DataAbout,
}


#[derive(Clone)]
pub struct Row {
    pub label: &'static str,
    pub desc: &'static str,
    pub control: Control,
}

#[derive(Clone)]
pub struct Page {
    pub id: PageId,
    pub title: &'static str,
    pub glyph: char,
    pub rows: Vec<Row>,
}

fn row(label: &'static str, desc: &'static str, control: Control) -> Row {
    Row { label, desc, control }
}

fn toggle(table: &'static str, key: &'static str, get: fn(&Config) -> bool) -> Control {
    Control::Toggle { table, key, get }
}

#[allow(clippy::too_many_arguments)]
fn slider(table: &'static str, key: &'static str, min: f32, max: f32, step: f32, unit: &'static str, get: fn(&Config) -> f32) -> Control {
    Control::Slider { table, key, min, max, step, unit, get }
}

/// 選択肢の値と、現在言語の表示名を組にする。
fn localized_options(language: Language, options: &[(&'static str, &'static str)]) -> Vec<(&'static str, &'static str)> {
    options.iter().map(|(value, key)| (*value, i18n::text_in(language, key))).collect()
}

/// 設定の `tabs` を先頭に、非表示タブを既定順で後に並べた行。
fn tab_rows(cfg: &Config) -> Vec<Row> {
    let mut names: Vec<&'static str> = crate::panels::tab_order(&cfg.tabs)
        .into_iter()
        .map(|id| id.config_name())
        .collect();
    for id in crate::panels::ALL {
        let name = id.config_name();
        if !names.contains(&name) {
            names.push(name);
        }
    }
    names
        .into_iter()
        .filter_map(|name| {
            PanelId::from_config_name(name).map(|id| {
                let desc = match id {
                    PanelId::Weather => i18n::text_in(cfg.language, key::DESC_WEATHER_PLACES),
                    PanelId::Train => i18n::text_in(cfg.language, key::DESC_TRAIN_LINES),
                    _ => i18n::text_in(cfg.language, key::DESC_TAB_TOGGLE),
                };
                row(id.title_in(cfg.language), desc, Control::Panel(id.config_name()))
            })
        })
        .collect()
}
pub fn shortcut_label_key(job: Job) -> &'static str {
    match job {
        Job::ToggleIsland => key::SHORTCUT_TOGGLE_ISLAND,
        Job::StickyNoteCreate => key::SHORTCUT_STICKY_CREATE,
        Job::StickyNoteHide => key::SHORTCUT_STICKY_HIDE,
        Job::StickyNoteDelete => key::SHORTCUT_STICKY_DELETE,
        Job::StickyNoteShowAllHidden => key::SHORTCUT_STICKY_SHOW_ALL,
        Job::StickyNoteHideAll => key::SHORTCUT_STICKY_HIDE_ALL,
        Job::CaptureStartSelection => key::SHORTCUT_CAPTURE_REGION,
        Job::CaptureOpenImageFile => key::SHORTCUT_CAPTURE_IMAGE_FILE,
        Job::CaptureOpenClipboardImage => key::SHORTCUT_CAPTURE_CLIPBOARD_IMAGE,
        Job::CaptureBringAllToFront => key::SHORTCUT_CAPTURE_BRING_ALL,
        Job::CaptureOpenClipboardPath => key::SHORTCUT_CAPTURE_CLIPBOARD_PATH,
        Job::CaptureToggleDesktopIcons => key::SHORTCUT_CAPTURE_DESKTOP_ICONS,
        Job::ClockToggleDesktop => key::SHORTCUT_CLOCK_DESKTOP,
        Job::SettingsOpen => key::SHORTCUT_SETTINGS_OPEN,
        Job::ExplorerNewFile => key::SHORTCUT_EXPLORER_NEW_FILE,
    }
}

pub fn shortcut_desc_key(job: Job) -> &'static str {
    match job {
        Job::ToggleIsland => key::SHORTCUT_TOGGLE_ISLAND_DESC,
        Job::StickyNoteCreate => key::SHORTCUT_STICKY_CREATE_DESC,
        Job::StickyNoteHide => key::SHORTCUT_STICKY_HIDE_DESC,
        Job::StickyNoteDelete => key::SHORTCUT_STICKY_DELETE_DESC,
        Job::StickyNoteShowAllHidden => key::SHORTCUT_STICKY_SHOW_ALL_DESC,
        Job::StickyNoteHideAll => key::SHORTCUT_STICKY_HIDE_ALL_DESC,
        Job::CaptureStartSelection => key::SHORTCUT_CAPTURE_REGION_DESC,
        Job::CaptureOpenImageFile => key::SHORTCUT_CAPTURE_IMAGE_FILE_DESC,
        Job::CaptureOpenClipboardImage => key::SHORTCUT_CAPTURE_CLIPBOARD_IMAGE_DESC,
        Job::CaptureBringAllToFront => key::SHORTCUT_CAPTURE_BRING_ALL_DESC,
        Job::CaptureOpenClipboardPath => key::SHORTCUT_CAPTURE_CLIPBOARD_PATH_DESC,
        Job::CaptureToggleDesktopIcons => key::SHORTCUT_CAPTURE_DESKTOP_ICONS_DESC,
        Job::ClockToggleDesktop => key::SHORTCUT_CLOCK_DESKTOP_DESC,
        Job::SettingsOpen => key::SHORTCUT_SETTINGS_OPEN_DESC,
        Job::ExplorerNewFile => key::SHORTCUT_EXPLORER_NEW_FILE_DESC,
    }
}

fn shortcut_rows(language: Language) -> Vec<Row> {
    JOBS.into_iter()
        .map(|job| {
            row(
                i18n::text_in(language, shortcut_label_key(job)),
                i18n::text_in(language, shortcut_desc_key(job)),
                Control::Shortcut(job),
            )
        })
        .collect()
}

/// `job` 以外で `key` を使っているアクション。Off 同士は重複としない。
pub fn shortcut_conflicts(cfg: &Config, job: Job, key: Hotkey) -> Vec<Job> {
    if !key.is_on() {
        return Vec::new();
    }
    JOBS.into_iter()
        .filter(|&other| other != job && cfg.shortcut(other) == key)
        .collect()
}
pub fn pages() -> Vec<Page> {
    pages_for(&Config::default())
}

/// `cfg` のタブ構成と言語を反映した設定ページ。
pub fn pages_for(cfg: &Config) -> Vec<Page> {
    let language = cfg.language;
    let t = |key| i18n::text_in(language, key);
    vec![
        Page {
            id: PageId::General,
            title: t(key::PAGE_GENERAL),
            glyph: '\u{E713}',
            rows: vec![
                row(
                    t(key::START_WITH_WINDOWS),
                    t(key::DESC_START_WITH_WINDOWS),
                    toggle("general", "start_with_windows", |c| c.general.start_with_windows),
                ),
                row(
                    t(key::LANGUAGE_LABEL),
                    t(key::LANGUAGE_DESC),
                    Control::Choice {
                        table: "",
                        key: "language",
                        options: localized_options(
                            language,
                            &[
                                ("ja", key::LANGUAGE_JA),
                                ("en", key::LANGUAGE_EN),
                                ("ko", key::LANGUAGE_KO),
                            ],
                        ),
                        get: |c| c.language.code(),
                    },
                ),
                row(
                    t(key::CLOCK_FORMAT),
                    t(key::DESC_CLOCK_FORMAT),
                    Control::Choice {
                        table: "",
                        key: "clock_format",
                        options: localized_options(
                            language,
                            &[("24h", key::OPT_24H), ("12h", key::OPT_12H)],
                        ),
                        get: |c| {
                            c.clock_format
                                .unwrap_or_else(|| {
                                    crate::i18n::ClockFormat::default_for(c.language)
                                })
                                .code()
                        },
                    },
                ),
                row(
                    t(key::TEXT_SIZE_LABEL),
                    t(key::TEXT_SIZE_DESC),
                    Control::Choice {
                        table: "",
                        key: "text_size",
                        options: localized_options(
                            language,
                            &[
                                ("small", key::TEXT_SIZE_SMALL),
                                ("normal", key::TEXT_SIZE_NORMAL),
                                ("large", key::TEXT_SIZE_LARGE),
                            ],
                        ),
                        get: |c| c.text_size.code(),
                    },
                ),
                row(
                    t(key::SCREEN),
                    t(key::DESC_SCREEN),
                    Control::Choice {
                        table: "general",
                        key: "follow",
                        options: localized_options(
                            language,
                            &[("follow", key::OPT_FOLLOW_MOUSE), ("primary", key::OPT_MAIN_SCREEN)],
                        ),
                        get: |c| match c.general.follow {
                            FollowMode::Primary => "primary",
                            _ => "follow",
                        },
                    },
                ),
                row(
                    t(key::HIDE_IN_FULLSCREEN),
                    t(key::DESC_HIDE_IN_FULLSCREEN),
                    toggle("island", "hide_in_fullscreen", |c| c.island.hide_in_fullscreen),
                ),
                row(
                    t(key::SHOW_PILL),
                    t(key::DESC_SHOW_PILL),
                    toggle("island", "show_pill", |c| c.island.show_pill),
                ),
                row(
                    t(key::OVER_MAXIMISED),
                    t(key::DESC_OVER_MAXIMISED),
                    Control::Choice {
                        table: "island",
                        key: "dodge",
                        options: localized_options(
                            language,
                            &[("slim", key::OPT_THIN_LINE), ("off", key::OPT_KEEP_PILL)],
                        ),
                        get: |c| if c.island.dodge == Dodge::Slim { "slim" } else { "off" },
                    },
                ),
                row(
                    t(key::WHEN_NOTHING_PLAYING),
                    t(key::DESC_WHEN_NOTHING_PLAYING),
                    Control::Choice {
                        table: "island",
                        key: "idle",
                        options: localized_options(
                            language,
                            &[
                                ("clock", key::OPT_CLOCK),
                                ("line", key::OPT_THIN_LINE),
                                ("pill", key::OPT_EMPTY_PILL),
                            ],
                        ),
                        get: |c| match c.island.idle {
                            Idle::Clock => "clock",
                            Idle::Line => "line",
                            Idle::Pill => "pill",
                        },
                    },
                ),
            ],
        },
        Page {
            id: PageId::Team,
            title: t(key::PAGE_TEAM),
            glyph: '\u{E716}',
            rows: vec![
                row(
                    t(key::TEAM_MODE),
                    t(key::DESC_TEAM_MODE),
                    toggle("team", "enabled", |c| c.team.enabled),
                ),
                row(t(key::TEAM_ROOT), t(key::DESC_TEAM_ROOT), Control::TeamRoot),
                row(t(key::TEAM_STATUS), "", Control::TeamStatus),
            ],
        },
        Page {
            id: PageId::Appearance,
            title: t(key::PAGE_APPEARANCE),
            glyph: '\u{E790}',
            rows: vec![
                row(t(key::THEME), t(key::DESC_THEME), Control::Themes),
                row(
                    t(key::SHAPE),
                    t(key::DESC_SHAPE),
                    Control::Choice {
                        table: "island",
                        key: "shape",
                        options: localized_options(
                            language,
                            &[
                                ("hanging", key::OPT_HANGING),
                                ("floating", key::OPT_FLOATING),
                                ("none", key::OPT_NONE),
                            ],
                        ),
                        get: |c| match c.island.shape {
                            Shape::Hanging => "hanging",
                            Shape::Floating => "floating",
                            Shape::None => "none",
                        },
                    },
                ),
                row(
                    t(key::POSITION),
                    t(key::DESC_POSITION),
                    slider("island", "position", 0.0, 1.0, 0.01, "", |c| c.island.position),
                ),
                row(
                    t(key::RESET_POSITION),
                    t(key::DESC_RESET_POSITION),
                    Control::ResetPosition,
                ),
                row(t(key::CLOSED_WIDTH), "", slider("island", "collapsed_w", 140.0, 320.0, 2.0, "", |c| c.island.collapsed_w)),
                row(t(key::CLOSED_HEIGHT), "", slider("island", "collapsed_h", 26.0, 44.0, 1.0, "", |c| c.island.collapsed_h)),
                row(t(key::OPEN_WIDTH), "", slider("island", "expanded_w", OPEN_WIDTH_MIN, OPEN_WIDTH_MAX, 10.0, "", |c| c.island.expanded_w)),
                row(t(key::OPEN_HEIGHT), "", slider("island", "expanded_h", OPEN_HEIGHT_MIN, OPEN_HEIGHT_MAX, 10.0, "", |c| c.island.expanded_h)),
                row(t(key::CLOSED_CORNERS), "", slider("island", "radius_collapsed", 4.0, 22.0, 1.0, "", |c| c.island.radius_collapsed)),
                row(t(key::OPEN_CORNERS), "", slider("island", "radius_expanded", 12.0, 40.0, 1.0, "", |c| c.island.radius_expanded)),
                row(
                    t(key::GAP_FROM_TOP),
                    t(key::DESC_GAP_FROM_TOP),
                    slider("island", "top_offset", 0.0, 24.0, 1.0, "", |c| c.island.top_offset),
                ),
            ],
        },
        Page {
            id: PageId::Behaviour,
            title: t(key::PAGE_BEHAVIOUR),
            glyph: '\u{E916}',
            rows: vec![
                row(
                    t(key::OPEN_ON_HOVER),
                    t(key::DESC_OPEN_ON_HOVER),
                    toggle("island", "open_on_hover", |c| c.island.open_on_hover),
                ),
                row(
                    t(key::OPEN_AFTER_HOVERING),
                    t(key::DESC_OPEN_AFTER_HOVERING),
                    slider("island", "hover_delay_ms", 0.0, 1000.0, 50.0, " ms", |c| c.island.hover_delay_ms as f32),
                ),
                row(
                    t(key::CLOSE_AFTER_LEAVING),
                    "",
                    slider("island", "collapse_delay_ms", 100.0, 1500.0, 50.0, " ms", |c| c.island.collapse_delay_ms as f32),
                ),
                row(
                    t(key::POPUP_TIME),
                    t(key::DESC_POPUP_TIME),
                    slider("popups", "duration_ms", 800.0, 5000.0, 100.0, " ms", |c| c.popups.duration_ms as f32),
                ),
                row(
                    t(key::PREVIEW_FILES),
                    t(key::DESC_PREVIEW_FILES),
                    toggle("preview", "enabled", |c| c.preview.enabled),
                ),
            ],
        },
        Page {
            id: PageId::Shortcuts,
            title: t(key::PAGE_SHORTCUTS),
            glyph: '\u{E765}',
            rows: shortcut_rows(language),
        },
        Page {
            id: PageId::Popups,
            title: t(key::PAGE_POPUPS),
            glyph: '\u{E7E7}',
            rows: vec![
                row(
                    t(key::CENTER_ALERTS),
                    t(key::DESC_CENTER_ALERTS),
                    toggle("popups", "center_alerts", |c| c.popups.center_alerts),
                ),
                row(t(key::VOLUME), t(key::DESC_POPUP_TOGGLE), toggle("popups", "volume", |c| c.popups.volume)),
                row(t(key::MICROPHONE_MUTE), t(key::DESC_POPUP_TOGGLE), toggle("popups", "mic", |c| c.popups.mic)),
                row(t(key::CAPS_LOCK), t(key::DESC_POPUP_TOGGLE), toggle("popups", "caps_lock", |c| c.popups.caps_lock)),
                row(t(key::BRIGHTNESS), t(key::DESC_POPUP_TOGGLE), toggle("popups", "brightness", |c| c.popups.brightness)),
                row(t(key::BLUETOOTH_DEVICES), t(key::DESC_POPUP_TOGGLE), toggle("popups", "bluetooth", |c| c.popups.bluetooth)),
            ],
        },
        Page {
            id: PageId::Tabs,
            title: t(key::PAGE_TABS),
            glyph: '\u{E8A9}',
            rows: tab_rows(cfg),
        },
        Page {
            id: PageId::Calendar,
            title: t(key::TAB_CALENDAR),
            glyph: '\u{E787}',
            rows: vec![
                row(t(key::YOUR_CALENDARS), t(key::DESC_YOUR_CALENDARS), Control::Calendars),
                row(
                    t(key::CALENDAR_SYNC_INTERVAL),
                    t(key::DESC_CALENDAR_SYNC_INTERVAL),
                    Control::Choice {
                        table: "calendar",
                        key: "sync_minutes",
                        options: localized_options(
                            language,
                            &[
                                ("5", key::CALENDAR_SYNC_5),
                                ("15", key::CALENDAR_SYNC_15),
                                ("30", key::CALENDAR_SYNC_30),
                                ("60", key::CALENDAR_SYNC_60),
                                ("180", key::CALENDAR_SYNC_180),
                                ("360", key::CALENDAR_SYNC_360),
                                ("720", key::CALENDAR_SYNC_720),
                                ("1440", key::CALENDAR_SYNC_1440),
                            ],
                        ),
                        get: |c| match c.calendar.sync_minutes {
                            0..=10 => "5",
                            11..=22 => "15",
                            23..=45 => "30",
                            46..=120 => "60",
                            121..=270 => "180",
                            271..=540 => "360",
                            541..=1080 => "720",
                            _ => "1440",
                        },
                    },
                ),
                row(
                    t(key::HOLIDAYS_JAPAN),
                    t(key::DESC_HOLIDAYS_JAPAN),
                    toggle("calendar", "holidays_japan", |c| c.calendar.holidays_japan),
                ),
                row(
                    t(key::HOLIDAYS_KOREA),
                    t(key::DESC_HOLIDAYS_KOREA),
                    toggle("calendar", "holidays_korea", |c| c.calendar.holidays_korea),
                ),
                row(
                    t(key::HOLIDAYS_USA),
                    t(key::DESC_HOLIDAYS_USA),
                    toggle("calendar", "holidays_usa", |c| c.calendar.holidays_usa),
                ),
                row(
                    t(key::NOTE_BEFORE_EVENTS),
                    t(key::DESC_NOTE_BEFORE_EVENTS),
                    toggle("calendar", "notes", |c| c.calendar.notes),
                ),
            ],
        },
        Page {
            id: PageId::Weather,
            title: PanelId::Weather.title_in(language),
            glyph: PanelId::Weather.glyph(),
            rows: vec![
                row(
                    t(key::TEMPERATURE),
                    t(key::DESC_TEMPERATURE),
                    Control::Choice {
                        table: "weather",
                        key: "units",
                        options: localized_options(
                            language,
                            &[("auto", key::OPT_AUTO), ("celsius", "°C"), ("fahrenheit", "°F")],
                        ),
                        get: |c| c.weather.units.name(),
                    },
                ),
                row(
                    t(key::WEATHER_INTERVAL),
                    t(key::DESC_WEATHER_INTERVAL),
                    Control::Choice {
                        table: "weather",
                        key: "interval",
                        options: localized_options(
                            language,
                            &[("1", key::WEATHER_INTERVAL_1H), ("3", key::WEATHER_INTERVAL_3H)],
                        ),
                        get: |c| c.weather.interval_name(),
                    },
                ),
                row(
                    t(key::WEATHER_SOURCE),
                    t(key::DESC_WEATHER_SOURCE),
                    Control::Choice {
                        table: "weather",
                        key: "source",
                        options: localized_options(
                            language,
                            &[
                                ("yahoo", key::WEATHER_SOURCE_YAHOO),
                                ("openmeteo", key::WEATHER_SOURCE_OPENMETEO),
                                ("jma", key::WEATHER_SOURCE_JMA),
                            ],
                        ),
                        get: |c| c.weather.source.name(),
                    },
                ),
            ],
        },
        Page {
            id: PageId::Train,
            title: PanelId::Train.title_in(language),
            glyph: PanelId::Train.glyph(),
            rows: vec![
                row(
                    t(key::TRAIN_REFRESH_INTERVAL),
                    t(key::DESC_TRAIN_REFRESH_INTERVAL),
                    Control::Choice {
                        table: "train",
                        key: "refresh_minutes",
                        options: localized_options(
                            language,
                            &[
                                ("5", key::TRAIN_REFRESH_5),
                                ("10", key::TRAIN_REFRESH_10),
                                ("30", key::TRAIN_REFRESH_30),
                            ],
                        ),
                        get: |c| c.train.refresh_name(),
                    },
                ),
                row(
                    t(key::TRAIN_SHOW_NORMAL),
                    t(key::DESC_TRAIN_SHOW_NORMAL),
                    toggle("train", "show_normal", |c| c.train.show_normal),
                ),
                row(
                    t(key::TRAIN_SHOW_OFFICIAL_IMAGE),
                    t(key::DESC_TRAIN_SHOW_OFFICIAL_IMAGE),
                    toggle("train", "show_official_image", |c| c.train.show_official_image),
                ),
                row(
                    t(key::TRAIN_ALERT_ABNORMAL),
                    t(key::DESC_TRAIN_ALERT_ABNORMAL),
                    toggle("train", "alert_abnormal", |c| c.train.alert_abnormal),
                ),
                row(
                    t(key::TRAIN_ALERT_REPEAT),
                    t(key::DESC_TRAIN_ALERT_REPEAT),
                    Control::Choice {
                        table: "train",
                        key: "alert_repeat_hours",
                        options: localized_options(
                            language,
                            &[
                                ("0", key::TRAIN_ALERT_REPEAT_NEVER),
                                ("1", key::TRAIN_ALERT_REPEAT_1),
                                ("3", key::TRAIN_ALERT_REPEAT_3),
                                ("6", key::TRAIN_ALERT_REPEAT_6),
                                ("12", key::TRAIN_ALERT_REPEAT_12),
                                ("24", key::TRAIN_ALERT_REPEAT_24),
                            ],
                        ),
                        get: |c| c.train.repeat_name(),
                    },
                ),
            ],
        },
        Page {
            id: PageId::Clipboard,
            title: t(key::TAB_CLIPBOARD),
            glyph: '\u{E77F}',
            rows: vec![
                row(
                    t(key::CLIPBOARD_HISTORY),
                    t(key::DESC_CLIPBOARD_HISTORY),
                    toggle("clipboard", "enabled", |c| c.clipboard.enabled),
                ),
                row(
                    t(key::PASTE_ON_CLICK),
                    t(key::DESC_PASTE_ON_CLICK),
                    toggle("clipboard", "paste_on_click", |c| c.clipboard.paste_on_click),
                ),
                row(
                    t(key::ITEMS_TO_KEEP),
                    t(key::DESC_ITEMS_TO_KEEP),
                    slider("clipboard", "max_items", 20.0, 500.0, 10.0, "", |c| c.clipboard.max_items as f32),
                ),
            ],
        },
        Page {
            id: PageId::TaskMgr,
            title: PanelId::TaskMgr.title_in(language),
            glyph: PanelId::TaskMgr.glyph(),
            rows: vec![
                row(
                    t(key::TASK_MANAGER_ROWS),
                    t(key::DESC_TASK_MANAGER_ROWS),
                    slider("taskmgr", "rows", 4.0, 12.0, 1.0, "", |c| c.taskmgr.rows as f32),
                ),
                row(
                    t(key::TASK_MANAGER_ORDER),
                    "",
                    Control::Choice {
                        table: "taskmgr",
                        key: "sort",
                        options: localized_options(
                            language,
                            &[("cpu", key::OPT_CPU), ("memory", key::OPT_MEMORY), ("name", key::TASK_NAME)],
                        ),
                        get: |c| match c.taskmgr.sort {
                            SortBy::Memory => "memory",
                            SortBy::Name => "name",
                            SortBy::Cpu => "cpu",
                        },
                    },
                ),
            ],
        },
        Page {
            id: PageId::DataAbout,
            title: t(key::PAGE_DATA_ABOUT),
            glyph: '\u{E946}',
            rows: vec![
                row(t(key::APP_VERSION), t(key::DESC_APP_VERSION), Control::AppVersion),
                row(
                    t(key::UPDATE_CHECK_ON_STARTUP),
                    t(key::DESC_UPDATE_CHECK_ON_STARTUP),
                    toggle("update", "check_on_startup", |c| c.update.check_on_startup),
                ),
                row(t(key::UPDATE_CHECK_NOW), t(key::DESC_UPDATE_CHECK_NOW), Control::UpdateCheck),
                row(
                    t(key::BRIDGE_ENABLED),
                    t(key::DESC_BRIDGE_ENABLED),
                    toggle("bridge", "enabled", |c| c.bridge.enabled),
                ),
                row(
                    t(key::BRIDGE_SCHEDULE),
                    t(key::DESC_BRIDGE_SCHEDULE),
                    toggle("bridge", "schedule", |c| c.bridge.schedule),
                ),
                row(
                    t(key::BRIDGE_TODO),
                    t(key::DESC_BRIDGE_TODO),
                    toggle("bridge", "todo", |c| c.bridge.todo),
                ),
                row(
                    t(key::BRIDGE_WEATHER),
                    t(key::DESC_BRIDGE_WEATHER),
                    toggle("bridge", "weather", |c| c.bridge.weather),
                ),
                row(t(key::BRIDGE_TOKEN), t(key::DESC_BRIDGE_TOKEN), Control::BridgeToken),
                row(t(key::DATA_FOLDER), t(key::DESC_DATA_FOLDER), Control::DataFolder),
                row(
                    t(key::IMPORT_BACKUP),
                    t(key::DESC_IMPORT_BACKUP),
                    Control::ImportBackup,
                ),
            ],
        },
    ]
}

/// `tabs` のリストで `name` をオン／オフする。オンに戻すときは
/// 既定順での前後のタブを目印に、以前の場所へ入れる。
pub fn toggle_panel(current: &[String], name: &str, on: bool) -> Vec<String> {
    if on { with_panel(current, name) } else { current.iter().filter(|p| p.as_str() != name).cloned().collect() }
}

/// `tabs` の並びで `name` を `delta` だけ上下へ動かす。端では変えない。
pub fn move_tab(current: &[String], name: &str, delta: isize) -> Vec<String> {
    let mut out = current.to_vec();
    let Some(from) = out.iter().position(|tab| tab == name) else {
        return out;
    };
    let to = from as isize + delta;
    if to < 0 || to >= out.len() as isize {
        return out;
    }
    out.swap(from, to as usize);
    out
}

/// The slider value under `frac` (0..=1 along the track), snapped to `step`.
pub fn slider_value(frac: f32, min: f32, max: f32, step: f32) -> f32 {
    let v = min + frac.clamp(0.0, 1.0) * (max - min);
    ((v - min) / step).round() * step + min
}

/// A slider value as TOML: whole numbers without a decimal point where the
/// config field is an integer.
pub fn slider_toml(v: f32, step: f32) -> String {
    if step >= 1.0 && v.fract() == 0.0 {
        format!("{}", v as i64)
    } else {
        let decimals = if step >= 0.1 { 1 } else if step >= 0.01 { 2 } else { 3 };
        format!("{v:.decimals$}")
    }
}

/// Is this theme a glass (see-through) one, for its preview card.
pub fn is_glass(b: Backdrop) -> bool {
    b == Backdrop::Glass
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::PANELS;
    use crate::settings::edit::{set_value, toml_string};

    #[test]
    fn every_row_writes_a_key_the_config_accepts() {
        let c = Config::default();
        for page in pages() {
            for r in page.rows {
                let (table, key, value) = match r.control {
                    Control::Toggle { table, key, get } => (table, key, get(&c).to_string()),
                    Control::Choice { table, key, get, .. } => (table, key, toml_string(get(&c))),
                    Control::Slider { table, key, step, get, .. } => (table, key, slider_toml(get(&c), step)),
                    _ => continue,
                };
                let mut text = set_value("", table, key, &value);
                if key == "text_size" {
                    // Saving a text size also writes its version (save_text_size).
                    text = set_value(&text, "", "text_size_version", &crate::config::TEXT_SIZE_VERSION.to_string());
                }
                let parsed = crate::config::parse(&text);
                assert!(parsed.is_ok(), "{table}.{key} = {value}: {:?}", parsed.err());
                let mut expected = c.clone();
                if key == "clock_format" {
                    // Unset means the language default; writing the row's
                    // shown value makes that choice explicit.
                    expected.clock_format =
                        Some(crate::i18n::ClockFormat::default_for(c.language));
                }
                assert_eq!(parsed.unwrap(), expected, "{table}.{key} default must round-trip");
            }
        }
    }


    #[test]
    fn every_toggle_row_explains_itself_in_every_language() {
        // A toggle whose label is a noun ("Volume", "Japanese holidays")
        // or a negation ("Hide in fullscreen") must say what ON does;
        // an empty or untranslated description is how label and
        // description ended up contradicting each other.
        for language in [Language::Ja, Language::En, Language::Ko] {
            let mut c = Config::default();
            c.language = language;
            for page in pages_for(&c) {
                for r in page.rows {
                    if matches!(r.control, Control::Toggle { .. } | Control::Panel(_)) {
                        assert!(!r.desc.is_empty(), "{language:?} {} has no description", r.label);
                        assert!(!r.desc.starts_with("settings."), "{language:?} {} description is an untranslated key", r.label);
                    }
                }
            }
        }
    }

    #[test]
    fn choice_options_are_valid_values() {
        for page in pages() {
            for r in page.rows {
                if let Control::Choice { table, key, options, .. } = r.control {
                    for (v, _) in options {
                        assert!(crate::config::parse(&set_value("", table, key, &toml_string(v))).is_ok(), "{table}.{key} = {v}");
                    }
                }
            }
        }
    }

    #[test]
    fn language_row_uses_the_configured_language() {
        let mut c = Config::default();
        let label = |c: &Config| {
            pages_for(c)
                .into_iter()
                .find(|p| p.id == PageId::General)
                .unwrap()
                .rows
                .into_iter()
                .find(|r| matches!(r.control, Control::Choice { key: "language", .. }))
                .unwrap()
                .label
        };
        assert_eq!(label(&c), "言語");
        c.language = Language::En;
        assert_eq!(label(&c), "Language");
        c.language = Language::Ko;
        assert_eq!(label(&c), "언어");
    }

    #[test]
    fn text_size_row_reports_the_configured_size() {
        let mut c = Config::default();
        let get = |c: &Config| {
            pages_for(c)
                .into_iter()
                .find(|p| p.id == PageId::General)
                .unwrap()
                .rows
                .into_iter()
                .find_map(|r| match r.control {
                    Control::Choice { key: "text_size", get, .. } => Some(get(c)),
                    _ => None,
                })
                .unwrap()
        };
        assert_eq!(get(&c), "normal");
        c.text_size = crate::config::TextSize::Small;
        assert_eq!(get(&c), "small");
        c.text_size = crate::config::TextSize::Large;
        assert_eq!(get(&c), "large");
    }

    #[test]
    fn tabs_page_uses_configured_order_then_hidden_tabs() {
        let mut c = Config::default();
        c.tabs = ["clipboard", "calendar"].map(String::from).to_vec();
        let pages = pages_for(&c);
        let tabs = pages.iter().find(|p| p.id == PageId::Tabs).unwrap();
        let names: Vec<&str> = tabs
            .rows
            .iter()
            .take(PANELS.len())
            .map(|r| match &r.control {
                Control::Panel(name) => *name,
                _ => panic!("tab row expected"),
            })
            .collect();
        assert_eq!(
            names,
            ["clipboard", "calendar", "notes", "sticky", "texttemplate", "todo", "timer", "clock", "weather", "train", "tools", "shelf", "taskmgr", "capture", "controls", "favorites"]
        );
        assert_eq!(tabs.rows[0].label, "クリップボード");
    }

    #[test]
    fn tab_specific_settings_have_their_own_pages() {
        // The Tabs page used to mix panel show/order with weather, train,
        // task-manager and preview rows (27 in one scroll). Each group now
        // has its own sidebar page, like Calendar and Clipboard already did;
        // no row is lost or duplicated in the move.
        let pages = pages();
        let ids: Vec<PageId> = pages.iter().map(|p| p.id).collect();
        assert_eq!(
            ids,
            [
                PageId::General, PageId::Team, PageId::Appearance, PageId::Behaviour,
                PageId::Shortcuts, PageId::Popups, PageId::Tabs, PageId::Calendar,
                PageId::Weather, PageId::Train, PageId::Clipboard, PageId::TaskMgr,
                PageId::DataAbout,
            ]
        );
        let keys = |id: PageId| -> Vec<(&'static str, &'static str)> {
            pages.iter().find(|p| p.id == id).unwrap().rows.iter().filter_map(|r| match &r.control {
                Control::Toggle { table, key, .. }
                | Control::Choice { table, key, .. }
                | Control::Slider { table, key, .. } => Some((*table, *key)),
                _ => None,
            }).collect()
        };
        let tabs = pages.iter().find(|p| p.id == PageId::Tabs).unwrap();
        assert_eq!(tabs.rows.len(), PANELS.len());
        assert!(tabs.rows.iter().all(|r| matches!(r.control, Control::Panel(_))));
        assert_eq!(keys(PageId::Weather), [("weather", "units"), ("weather", "interval"), ("weather", "source")]);
        assert_eq!(
            keys(PageId::Train),
            [
                ("train", "refresh_minutes"), ("train", "show_normal"),
                ("train", "show_official_image"), ("train", "alert_abnormal"),
                ("train", "alert_repeat_hours"),
            ]
        );
        assert_eq!(keys(PageId::TaskMgr), [("taskmgr", "rows"), ("taskmgr", "sort")]);
        assert!(keys(PageId::Behaviour).contains(&("preview", "enabled")));
    }

    #[test]
    fn tabs_move_up_and_down_without_leaving_the_list() {
        let cur = ["calendar", "notes", "clipboard"].map(String::from);
        assert_eq!(move_tab(&cur, "notes", -1), ["notes", "calendar", "clipboard"]);
        assert_eq!(move_tab(&cur, "notes", 1), ["calendar", "clipboard", "notes"]);
        assert_eq!(move_tab(&cur, "calendar", -1), cur);
        assert_eq!(move_tab(&cur, "clipboard", 1), cur);
        assert_eq!(move_tab(&cur, "bogus", 1), cur);
    }

    #[test]
    fn panels_switch_back_on_in_their_usual_place() {
        let cur = ["calendar", "clipboard"].map(String::from);
        assert_eq!(toggle_panel(&cur, "taskmgr", true), ["calendar", "taskmgr", "clipboard"]);
        assert_eq!(toggle_panel(&cur, "calendar", false), ["clipboard"]);
        assert_eq!(toggle_panel(&cur, "calendar", true), ["calendar", "clipboard"]);
    }

    #[test]
    fn slider_snaps_to_its_step() {
        assert_eq!(slider_value(0.0, 0.0, 1000.0, 50.0), 0.0);
        assert_eq!(slider_value(0.26, 0.0, 1000.0, 50.0), 250.0);
        assert_eq!(slider_value(2.0, 4.0, 12.0, 1.0), 12.0);
        assert_eq!(slider_toml(250.0, 50.0), "250");
        assert_eq!(slider_toml(0.5, 0.01), "0.50");
        assert_eq!(slider_toml(0.25, 0.01), "0.25");
    }
    #[test]
    fn open_size_sliders_cover_the_default_and_the_supported_limits() {
        let appearance = pages().into_iter().find(|p| p.id == PageId::Appearance).unwrap();
        let mut seen = Vec::new();
        for row in appearance.rows {
            if let Control::Slider { key, min, max, .. } = row.control {
                match key {
                    "expanded_w" => {
                        assert_eq!((min, max), (OPEN_WIDTH_MIN, OPEN_WIDTH_MAX));
                        assert!((min..=max).contains(&900.0));
                        seen.push(key);
                    }
                    "expanded_h" => {
                        assert_eq!((min, max), (OPEN_HEIGHT_MIN, OPEN_HEIGHT_MAX));
                        assert!((min..=max).contains(&500.0));
                        seen.push(key);
                    }
                    _ => {}
                }
            }
        }
        assert_eq!(seen, ["expanded_w", "expanded_h"]);
    }

    #[test]
    fn the_shortcuts_page_lists_every_job_and_finds_duplicates() {
        let pages = pages();
        let page = pages.iter().find(|p| p.id == PageId::Shortcuts).unwrap();
        assert_eq!(page.rows.len(), JOBS.len());
        assert!(page.rows.iter().all(|r| matches!(&r.control, Control::Shortcut(_))));

        let c = crate::config::parse("[shortcuts]\ncapture_start_selection = \"alt+n\"\n").unwrap();
        let alt_n = Hotkey::parse("alt+n").unwrap();
        assert_eq!(
            shortcut_conflicts(&c, Job::StickyNoteCreate, alt_n),
            [Job::CaptureStartSelection]
        );
        assert!(shortcut_conflicts(&c, Job::StickyNoteCreate, Hotkey::default()).is_empty());
    }
}
