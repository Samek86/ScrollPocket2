//! App: owns config, devices, the island visual, panels and the tray; reacts
//! to window messages and `AppEvent`s on the UI thread.
//!
//! The closed island (collapsed pill or slim line) is click-through: a 100 ms
//! poll watches the cursor and opens the island after it rests there for
//! `hover_delay_ms`. The open island takes mouse input normally. Auto-close
//! on mouse leave stays disarmed until the pointer has been inside it once,
//! so opening from the top edge and moving to it doesn't close it on the way.

use std::sync::mpsc::Receiver;

use windows::Foundation::Numerics::Vector2;
use windows::Win32::Foundation::{CloseHandle, HANDLE, HWND, LPARAM, LRESULT, POINT, WPARAM};
use windows::Win32::System::SystemInformation::GetTickCount64;
use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetAsyncKeyState, GetKeyState, ReleaseCapture, SetCapture, TME_LEAVE, TRACKMOUSEEVENT,
    TrackMouseEvent, VIRTUAL_KEY, VK_CONTROL, VK_ESCAPE, VK_LBUTTON, VK_RBUTTON, VK_SHIFT, VK_TAB,
};
use windows::Win32::UI::Shell::ShellExecuteW;
use windows::Win32::UI::WindowsAndMessaging::{
    GetCursorPos, HWND_TOPMOST, KillTimer, PostMessageW, PostQuitMessage, RegisterWindowMessageW,
    SW_HIDE, SW_SHOWNOACTIVATE, SW_SHOWNORMAL, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE, SetTimer,
    SetWindowPos, ShowWindow,
    WM_CAPTURECHANGED, WM_CHAR, WM_CLIPBOARDUPDATE, WM_CLOSE,
    WM_DISPLAYCHANGE, WM_DPICHANGED, WM_HOTKEY, WM_IME_COMPOSITION, WM_IME_ENDCOMPOSITION,
    WM_IME_STARTCOMPOSITION, WM_KEYDOWN, WM_LBUTTONDOWN, WM_LBUTTONUP, WM_MOUSEMOVE,
    WM_MOUSEWHEEL, WM_RBUTTONUP, WM_SETCURSOR, WM_SETTINGCHANGE, WM_SYSCHAR,
    WM_SYSKEYUP, WM_TIMER,
};
use windows::core::{HSTRING, Result, w};

use crate::config::{self, Config, ConfigHolder, FollowMode};
use crate::events::{
    AppEvent, EventSender, WM_APP_ALERT, WM_APP_ANIM_DONE, WM_APP_CAPTURE, WM_APP_CLOCK,
    WM_APP_EVENT, WM_APP_FOREGROUND, WM_APP_PREVIEW, WM_APP_QUIT, WM_APP_SHOW, WM_APP_STICKY,
    WM_APP_TRAY,
};
use crate::layout::{
    RectF, RectI, SizeClass, corner_radius, dragged_open_size, frame_rect, island_rect,
    island_size_dip, position_for_island, resize_grip, screen_to_island_dip,
};
use crate::log;
use crate::monitors::{self, MonitorInfo};

use crate::calendar::dates::{Day, delay_now, now_hm};
use crate::i18n::{self, key};
use crate::panels::{Ctx, Panel, PanelId, first_tab, step_tab, tab_order};
use crate::popups::sources::{self, AudioWatch, BluetoothWatch};
use crate::popups::volume_keys::{self, VolumeKeys};
use crate::popups::{self as popup, PopupKind, PopupQueue};
use crate::presence::{
    DragHold, DragNews, HoverDwell, LeaveGuard, Presence, hover_zone, presence, rest_size,
    should_reassert_topmost,
};
use crate::preview::{Preview, Signal};
use crate::render::device::RenderDevice;
use crate::render::island::IslandVisual;
use crate::tools::{self, News};
use crate::ui::cursor::{self, CursorKind};
use crate::ui::field::joined_char;
use crate::ui::hit::{Action, HitRegion, UpdateAction, clip_hits, drag_action, drag_out, hit_test};
use crate::ui::painter::{Align, Painter, TextCache, TextStyle, draw_on};
use crate::ui::tabs::{self, StripHover, draw_tabs};
use crate::ui::tooltip::{ANCHOR_GAP, MeasuredTooltip, place_anchored, place_at_cursor};
use crate::window::alert::{AlertAction, AlertQueue, AlertWindow};
use crate::window::hotkeys::{Hotkeys, JOBS, Job};
use crate::window::mousehook::{MouseHook, WheelDir};
use crate::window::tooltip::TooltipWindow;
use crate::window::tray::{Tray, TrayCommand};
use crate::window::{foreground, overlay};

const TIMER_COLLAPSE: usize = 1;
const TIMER_POLL: usize = 2;
const TIMER_POPUP: usize = 3;
/// Twice a second while the open panel shows something that moves (seek bar, lyrics).
const TIMER_TICK: usize = 4;
/// Panels with a running countdown, even while the island is closed.
const TIMER_BACKGROUND: usize = 12;
/// The desktop clock alone: its smooth second hand must not tick every
/// panel 20 times a second.
const TIMER_CLOCK: usize = 13;
/// Ends the Explorer OSD hook once the level popup is gone.
const TIMER_OSD: usize = 14;
/// A snoozed centre alarm comes back.
const TIMER_ALERT: usize = 15;
/// Four times a second while the island is meant to be visible: is
/// something still covering it? A fullscreen app can raise itself over
/// the island long after every event we watch (a slow video/game
/// transition), and then nothing would ever bring the island back.
/// The check stops at the island in the z-order walk, so it stays
/// cheap while on top; 250 ms keeps a covered notch from lingering.
const TIMER_TOPMOST: usize = 16;
const TOPMOST_CHECK_MS: u32 = 250;
/// The periodic automatic update check while the app keeps running.
const TIMER_UPDATE: usize = 17;
/// Waits after a clipboard change before reading it, so the copying app
/// can finish writing (reading at once makes its write fail).
const TIMER_CLIP: usize = 5;
const CLIP_SETTLE_MS: u32 = 150;
/// Windows' volume popup can come a little after ours.
const OSD_AWAY_MS: u64 = 2500;
/// The idle island's clock moves on.
const TIMER_IDLE: usize = 6;
/// The file preview follows the selection.
const TIMER_PREVIEW: usize = 8;
/// Windows have settled after another one came to the front.
const TIMER_SETTLE: usize = 11;
const SETTLE_MS: u32 = 400;
/// The idle island while a timer runs.
const COUNTDOWN_MS: u32 = 1000;
/// The idle island's text (DIP), and the gap between time and day.
const IDLE_TEXT: f32 = 12.5;
const IDLE_GAP: f32 = 8.0;
/// Pointer travel (DIP) with the button down that turns a click into a drag.
const DRAG_START_DIP: f32 = 6.0;

/// Pointer travel (DIP) before the closed pill starts moving. A shorter
/// press and release is still a click.
const PILL_DRAG_START_DIP: f32 = 4.0;
/// Live activity on the closed island: art at the left, bars at the right (DIP).
const LIVE_ART: f32 = 22.0;
const LIVE_BARS_W: f32 = 19.5;
const LIVE_BARS_H: f32 = 14.0;
const LIVE_PAD: f32 = 7.0;

/// A press on the closed pill: where it started and the position it has
/// been dragged to. Kept until the button comes up so a click is not a drag.
#[derive(Clone, Copy, Debug)]
struct PillDrag {
    start_x: i32,
    last_x: i32,
    position: f32,
    moved: bool,
}

/// A drag on the open island's bottom-right grip: where it started and the
/// open size then. The island is centred, so the width follows at twice the
/// horizontal pointer travel and the height at the vertical travel.
#[derive(Clone, Copy, Debug)]
struct ResizeDrag {
    start_x: i32,
    start_y: i32,
    start_w: f32,
    start_h: f32,
}

/// A press on a tab of the open island: a short one is a click, and moving
/// `DRAG_START_DIP` starts reordering.
#[derive(Clone, Copy, Debug)]
struct TabPress {
    id: PanelId,
    from: usize,
    start_x: f32,
    start_y: f32,
    grab: f32,
    dragging: bool,
    /// Escape (or a lost capture) cancelled it: the release must not click.
    cancelled: bool,
}
const WM_INPUT: u32 = 0x00FF;
const WM_POWERBROADCAST: u32 = 0x0218;
/// Cursor poll while the island is visible: hover dwell and monitor follow.
const POLL_MS: u32 = 100;
/// From Win32_UI_Controls; defined here to avoid pulling in that whole feature.
const WM_MOUSELEAVE: u32 = 0x02A3;
/// コンテンツのフェード。閉じるときは縮小に合わせ、開くときは形が育ってから。
const FADE_OUT_MS: i64 = 160;
const FADE_IN_MS: i64 = 160;
const FADE_IN_DELAY_MS: i64 = 90;
/// A top-edge wheel open/close starts a quiet period. Every wheel event that
/// arrives while it lasts is ignored and starts the quiet period again, so a
/// long burst cannot open or close the island a second time.
const WHEEL_QUIET_MS: u64 = 400;

/// The top-edge wheel gesture latch. It opens after `WHEEL_QUIET_MS` without a
/// wheel event; events ignored while latched push that moment back.
#[derive(Clone, Copy, Debug, Default)]
struct WheelLatch {
    until_ms: Option<u64>,
}

impl WheelLatch {
    /// Allows this wheel event, or ignores it and extends the quiet period.
    fn allows(&mut self, now_ms: u64) -> bool {
        if self.until_ms.is_some_and(|until| now_ms < until) {
            self.until_ms = Some(now_ms + WHEEL_QUIET_MS);
            return false;
        }
        true
    }

    fn start(&mut self, now_ms: u64) {
        self.until_ms = Some(now_ms + WHEEL_QUIET_MS);
    }
}

/// Whether the 100 ms cursor poll has anything to do. Closed, single
/// monitor and hover-open off is the common idle state: nothing there
/// needs the cursor, so the UI thread stays asleep.
fn poll_needed(
    visible: bool,
    expanded_or_popup: bool,
    hover_open: bool,
    pill_hidden: bool,
    follow_multi_monitor: bool,
    waiting_popup: bool,
) -> bool {
    visible
        && (expanded_or_popup
            || waiting_popup
            || (hover_open && !pill_hidden)
            || follow_multi_monitor)
}

/// Dragging the foreground window fires location changes far faster than the
/// island's presence can usefully change; enumerating every window for each
/// one keeps the UI thread busy even while the island is closed. Location
/// looks are throttled to this interval; the settle timer armed on every
/// event still runs one final look after the burst ends.
const FG_LOCATION_MIN_MS: u64 = 100;

/// When the foreground windows were last enumerated for a hook event.
#[derive(Clone, Copy, Debug, Default)]
struct ForegroundThrottle {
    last_ms: Option<u64>,
}

impl ForegroundThrottle {
    /// Foreground/minimise changes always look at once; location changes
    /// look at most once per `FG_LOCATION_MIN_MS`.
    fn allows(&mut self, now_ms: u64, immediate: bool) -> bool {
        if !immediate && self.last_ms.is_some_and(|last| now_ms.saturating_sub(last) < FG_LOCATION_MIN_MS) {
            return false;
        }
        self.last_ms = Some(now_ms);
        true
    }
}

/// キーが押されているか。Ctrl+Tab などのタブ切替に使う。
fn key_down(key: VIRTUAL_KEY) -> bool {
    unsafe { GetKeyState(i32::from(key.0)) < 0 }
}

/// A mouse button is physically down, whoever has the capture. During an
/// Explorer file drag that is Explorer, so `GetKeyState` (our queue's
/// view) cannot be trusted for it.
fn mouse_button_down() -> bool {
    unsafe {
        GetAsyncKeyState(i32::from(VK_LBUTTON.0)) < 0
            || GetAsyncKeyState(i32::from(VK_RBUTTON.0)) < 0
    }
}

pub struct App {
    pub cfg: ConfigHolder,
    config_text: String,
    tx: EventSender,
    rx: Receiver<AppEvent>,
    dev: RenderDevice,
    visual: IslandVisual,
    text: TextCache,
    monitor: MonitorInfo,
    monitor_count: usize,
    size: SizeClass,
    presence: Presence,
    dwell: HoverDwell,
    /// Auto-close on mouse leave; disarmed until the pointer has been inside
    /// the open island's window once.
    leave: LeaveGuard,
    /// Where the window currently is (physical px).
    window_rect: RectI,
    /// Where the island is heading (physical px).
    target_rect: RectI,
    paused: bool,
    polling: bool,
    /// The covered check (`TIMER_TOPMOST`) is armed.
    topmost_timer: bool,
    /// The interval of the background timer now set, if any.
    background_tick_ms: Option<u32>,
    /// The interval of the desktop-clock timer now set, if any.
    clock_tick_ms: Option<u32>,
    tracking_leave: bool,
    collapse_pending: bool,
    /// 閉じたサイズへ縮小している最中。ピル非表示でも縮み終わるまで見せる。
    shrinking: bool,
    panels: Vec<Box<dyn Panel>>,
    active: usize,
    tab_bar: crate::ui::tabs::TabBar,
    hits: Vec<HitRegion>,
    /// The seek bar being dragged (DIP rect), while the button is down.
    /// A slider or seek bar being dragged: its rect and its action.
    dragging: Option<(RectF, Action)>,
    /// Something that can be dragged out is pressed (DIP point): moving
    /// 6 DIP does this.
    press: Option<(f32, f32, Action)>,
    /// The active panel follows the pointer until the button is up.
    pressed_in: bool,
    /// A press on the closed pill, until the button comes up.
    pill_drag: Option<PillDrag>,
    /// A drag on the open island's resize grip, until the button comes up.
    resize_drag: Option<ResizeDrag>,
    /// A press on a tab until the button comes up.
    tab_press: Option<TabPress>,
    /// A tab press was cancelled after losing the mouse capture: swallow
    /// the next button-up so it cannot turn into a click.
    swallow_tab_click: bool,
    /// The first half of a character that comes in two.
    half_char: Option<u16>,
    /// The IME is composing: its keys must not reach the panel.
    ime_composing: bool,
    popups: PopupQueue,
    /// Alarm-like notifications in the centre-screen window.
    alerts: AlertQueue,
    alert_window: Option<AlertWindow>,
    /// Popups that wait until the island can show them.
    waiting: Vec<PopupKind>,
    audio: Option<AudioWatch>,
    bluetooth: Option<BluetoothWatch>,
    /// Holds the volume keys so only the notch shows the volume popup.
    volume_keys: Option<VolumeKeys>,
    /// Opened by a file drop: stays open until this tick (ms) or until the
    /// pointer arrives, as it starts far from the island.
    held_until: Option<u64>,
    /// A file drag from another app over (or just off) the island: while
    /// it lasts, auto-close waits, or the drop target vanishes mid-aim.
    file_drag: DragHold,
    brightness: Option<windows::Win32::System::Power::HPOWERNOTIFY>,
    /// The first brightness broadcast after registering is the current value.
    brightness_primed: bool,
    caps_registered: bool,
    hotkeys: Hotkeys,
    /// 上端ホイールで開閉する低レベルマウスフック。
    wheel_hook: Option<MouseHook>,
    /// Set by every actual open/close and read only by the top-edge wheel
    /// handler. Wheel events that arrive during the quiet period are ignored
    /// and extend it, so the tail of a long burst cannot undo what the user
    /// just did.
    wheel_latch: WheelLatch,
    /// Coalesces foreground location-change floods (see `ForegroundThrottle`).
    foreground_throttle: ForegroundThrottle,
    preview: Option<Preview>,
    /// The tab/calendar hover tooltip, in its own click-through window.
    tooltip: Option<TooltipWindow>,
    /// A click or right-click hides the tooltip until the button is up and
    /// the pointer moves. Drag branches leave this set.
    tooltip_hold: bool,
    tray: Tray,
    /// A newer release waiting for the user's choice, shown as a card
    /// over the open island. Nothing is downloaded before approval.
    update_prompt: Option<crate::update::ReleaseInfo>,
    /// An approved update is downloading/verifying.
    update_busy: bool,
    /// An automatic update check is in flight.
    update_checking: bool,
    shell_restart: u32,
    /// Single-instance mutex; released early on Restart.
    mutex: HANDLE,
}

/// Corner radius (px), whether the top is flush with the screen edge, and
/// shoulder width (px) for a state.
/// Whether an event that changed the panels needs the island redrawn. The slim
/// line only shows the live colour, so it redraws just when that changes.
fn needs_redraw(
    size: SizeClass,
    changed: bool,
    before: Option<crate::config::Rgba>,
    after: Option<crate::config::Rgba>,
) -> bool {
    changed && (size != SizeClass::Slim || before != after)
}

/// Whether Settings must read the configuration again and redraw. The scale
/// is process-wide, so this also notices edits made outside Settings.
fn settings_reread_needed(
    previous_language: crate::i18n::Language,
    language: crate::i18n::Language,
    previous_text_scale: f32,
    text_scale: f32,
) -> bool {
    previous_language != language || previous_text_scale != text_scale
}

fn shape_of(
    island: &crate::config::IslandCfg,
    size: SizeClass,
    scale: f32,
) -> (f32, Option<crate::render::shoulder::Edge>, f32) {
    let hang = island.shape == crate::config::Shape::Hanging || size == SizeClass::Slim;
    let edge = hang.then_some(crate::render::shoulder::Edge::Top);
    (
        corner_radius(island, size, scale),
        edge,
        crate::layout::shoulder_dip(island, size) * scale,
    )
}

/// The closed island with nothing going on: the time, the day (or what is
/// left of a running timer), and a dot for live activity.
fn draw_idle(
    p: &mut Painter,
    area: RectF,
    theme: &crate::config::Theme,
    dot: Option<crate::panels::StripIndicator>,
    countdown: Option<String>,
) {
    let (hour, minute) = now_hm();
    let time = crate::calendar::text::time_of_day(hour, minute, None);
    let soft_color = if countdown.is_some() {
        theme.accent
    } else {
        theme.subtext
    };
    let day = countdown.unwrap_or_else(|| crate::calendar::text::pill_date(Day::today()));
    let bold = TextStyle {
        size: IDLE_TEXT,
        weight: 600,
        color: theme.text,
        ..TextStyle::default()
    };
    let soft = TextStyle {
        size: IDLE_TEXT,
        color: soft_color,
        ..TextStyle::default()
    };
    let (tw, dw) = (
        p.text_width(&time, &bold).ceil() + 1.0,
        p.text_width(&day, &soft).ceil() + 1.0,
    );
    let mark = if dot.is_some() { 14.0 } else { 0.0 };
    let x = area.x + ((area.w - tw - IDLE_GAP - dw - mark) / 2.0).max(8.0);
    p.text(
        &day,
        RectF {
            x,
            y: area.y,
            w: dw,
            h: area.h,
        },
        &soft,
    );
    p.text(
        &time,
        RectF {
            x: x + dw + IDLE_GAP,
            y: area.y,
            w: tw,
            h: area.h,
        },
        &bold,
    );
    if let Some(d) = dot {
        p.icon(
            d.glyph,
            RectF {
                x: x + tw + IDLE_GAP + dw + 2.0,
                y: area.y,
                w: 12.0,
                h: area.h,
            },
            9.0,
            d.color,
        );
    }
}

/// The update card, centred in the island and always inside it. Its
/// height follows the text it holds, so short notes leave no empty card.
fn update_card_rect(area: RectF, content_h: f32) -> RectF {
    let w = (area.w - 32.0).clamp(0.0, 560.0);
    let h = content_h.clamp(0.0, (area.h - 32.0).clamp(0.0, 380.0));
    RectF {
        x: area.x + (area.w - w) / 2.0,
        y: area.y + (area.h - h) / 2.0,
        w,
        h,
    }
}

fn faint(c: crate::config::Rgba, a: u8) -> crate::config::Rgba {
    crate::config::Rgba(c.0, c.1, c.2, a)
}

/// New-version card in the island's own theme: version, release-note
/// summary, and Update / Later / Skip / Release notes choices. Nothing
/// downloads until Update is pressed.
fn draw_update_prompt(
    p: &mut Painter,
    area: RectF,
    release: &crate::update::ReleaseInfo,
    hits: &mut Vec<HitRegion>,
) {
    let theme = p.theme.clone();
    p.round_rect(area, 0.0, crate::config::Rgba(0, 0, 0, 0x99));
    // Swallow clicks outside the card so the panel behind stays untouched.
    hits.push(HitRegion {
        rect: area,
        action: Action::Update(UpdateAction::Block),
        drag: false,
    });
    let pad = 20.0;
    let button_h = 34.0;
    let card_w = (area.w - 32.0).clamp(0.0, 560.0);
    let inner_w = (card_w - 2.0 * pad).max(0.0);
    let body_style = TextStyle {
        size: 12.0,
        color: theme.subtext,
        ellipsis: false,
        ..TextStyle::default()
    };
    let body = i18n::fill(
        key::UPDATE_AVAILABLE_BODY,
        &[("current", crate::update::CURRENT_VERSION)],
    );
    let body_h = p
        .wrapped_size(&body, inner_w, &body_style)
        .1
        .clamp(16.0, 36.0);
    // Release-note summary, truncated like PoitoMark's dialog.
    let notes: String = release.notes.chars().take(800).collect();
    let notes = notes.trim().to_string();
    let notes_style = TextStyle {
        size: 11.5,
        color: theme.text,
        ellipsis: false,
        ..TextStyle::default()
    };
    let notes_h = if notes.is_empty() {
        0.0
    } else {
        p.wrapped_size(&notes, (inner_w - 20.0).max(0.0), &notes_style)
            .1
            .max(16.0)
    };
    let notes_block_h = if notes.is_empty() {
        0.0
    } else {
        notes_h + 12.0 + 14.0
    };
    let content_h = pad * 2.0 + 30.0 + body_h + 10.0 + notes_block_h + button_h;
    let card = update_card_rect(area, content_h);
    let bg = crate::config::Rgba(theme.tint.0, theme.tint.1, theme.tint.2, 0xFF);
    p.round_rect(card, 14.0, bg);
    p.round_rect(card, 14.0, faint(theme.text, 0x14));
    p.round_rect_stroke(card, 14.0, 1.0, faint(theme.text, 0x33));

    let inner = RectF {
        x: card.x + pad,
        y: card.y + pad,
        w: inner_w,
        h: (card.h - 2.0 * pad).max(0.0),
    };
    let buttons_y = inner.y + inner.h - button_h;
    let mut y = inner.y;
    let title = i18n::fill(
        key::UPDATE_AVAILABLE_TITLE,
        &[("version", &release.version.to_string())],
    );
    p.text(
        &title,
        RectF {
            x: inner.x,
            y,
            w: inner.w,
            h: 24.0,
        },
        &TextStyle {
            size: 16.0,
            weight: 700,
            color: theme.text,
            ..TextStyle::default()
        },
    );
    y += 30.0;
    p.text(
        &body,
        RectF {
            x: inner.x,
            y,
            w: inner.w,
            h: body_h,
        },
        &body_style,
    );
    y += body_h + 10.0;

    if !notes.is_empty() && buttons_y - 12.0 > y {
        let notes_h = notes_h.clamp(16.0, (buttons_y - 24.0 - y).max(16.0));
        let box_rect = RectF {
            x: inner.x,
            y,
            w: inner.w,
            h: notes_h + 12.0,
        };
        p.round_rect(box_rect, 8.0, faint(theme.text, 0x12));
        p.push_clip(box_rect);
        p.text(
            &notes,
            RectF {
                x: box_rect.x + 10.0,
                y: box_rect.y + 6.0,
                w: (box_rect.w - 20.0).max(0.0),
                h: notes_h,
            },
            &notes_style,
        );
        p.pop_clip();
    }

    let btn_style = TextStyle {
        size: 12.5,
        weight: 600,
        ..TextStyle::default()
    };
    let labels = [
        (
            i18n::text(key::UPDATE_RELEASE_NOTES),
            UpdateAction::ReleaseNotes,
            false,
        ),
        (
            i18n::text(key::UPDATE_SKIP_VERSION),
            UpdateAction::Skip,
            false,
        ),
        (i18n::text(key::UPDATE_LATER), UpdateAction::Later, false),
        (i18n::text(key::UPDATE_NOW), UpdateAction::Install, true),
    ];
    let widths: Vec<f32> = labels
        .iter()
        .map(|(label, _, _)| (p.text_width(label, &btn_style) + 28.0).clamp(72.0, 190.0))
        .collect();
    let total: f32 = widths.iter().sum::<f32>() + 8.0 * (labels.len() - 1) as f32;
    let mut x = inner.x + (inner.w - total).max(0.0);
    for ((label, action, primary), w) in labels.into_iter().zip(widths) {
        let rect = RectF {
            x,
            y: buttons_y,
            w,
            h: button_h,
        };
        let fill = if primary {
            theme.accent
        } else {
            faint(theme.text, 0x1C)
        };
        p.round_rect(rect, 9.0, fill);
        p.text(
            label,
            rect,
            &TextStyle {
                size: 12.5,
                weight: 600,
                color: if primary {
                    theme.on_accent()
                } else {
                    theme.text
                },
                align: Align::Center,
                ..TextStyle::default()
            },
        );
        hits.push(HitRegion {
            rect,
            action: Action::Update(action),
            drag: false,
        });
        x += w + 8.0;
    }
}

fn make_panel(id: PanelId, tx: &EventSender, clipboard_max: usize, train: &crate::config::TrainCfg) -> Box<dyn Panel> {
    match id {
        PanelId::Calendar => Box::new(crate::calendar::panel::CalendarPanel::new(tx)),
        PanelId::Notes => Box::new(crate::notes::panel::NotesPanel::new()),
        PanelId::Sticky => Box::new(crate::sticky::StickyPanel::new()),
        PanelId::TextTemplate => Box::new(crate::texttemplate::panel::TextTemplatePanel::new()),
        PanelId::Todo => Box::new(crate::todo::panel::TodoPanel::new()),
        PanelId::Timer => Box::new(crate::timer::panel::TimerPanel::new()),
        PanelId::Clock => Box::new(crate::clock::ClockPanel::new()),
        PanelId::Shelf => Box::new(crate::shelf::panel::ShelfPanel::new()),
        PanelId::Weather => Box::new(crate::weather::panel::WeatherPanel::new()),
        PanelId::Train => Box::new(crate::train::panel::TrainPanel::with_config(train)),
        PanelId::Tools => Box::new(tools::panel::ToolsPanel::new()),
        PanelId::TaskMgr => Box::new(crate::taskmgr::panel::TaskPanel::new()),
        PanelId::Clipboard => Box::new(crate::clipboard::panel::ClipPanel::with_max(clipboard_max)),
        PanelId::Capture => Box::new(crate::capture::CapturePanel::new()),
        PanelId::Controls => Box::new(crate::controls::panel::ControlsPanel::new()),
        PanelId::Favorites => Box::new(crate::favorites::panel::FavoritesPanel::new()),
    }
}

/// 設定の `tabs` を実際のパネル列にする。空なら全タブ。
fn panel_ids(cfg: &Config) -> Vec<PanelId> {
    tab_order(&cfg.tabs)
}

/// Builds panels in config order, reusing existing ones (they keep their
/// state and background services).
fn arrange_panels(
    ids: &[PanelId],
    mut old: Vec<Box<dyn Panel>>,
    tx: &EventSender,
    clipboard_max: usize,
    train: &crate::config::TrainCfg,
) -> Vec<Box<dyn Panel>> {
    ids.iter()
        .map(|id| match old.iter().position(|p| p.id() == *id) {
            Some(i) => old.swap_remove(i),
            None => make_panel(*id, tx, clipboard_max, train),
        })
        .collect()
}

fn read_config_text() -> String {
    std::fs::read_to_string(config::config_path()).unwrap_or_default()
}

impl App {
    pub fn new(
        cfg: Config,
        tx: EventSender,
        rx: Receiver<AppEvent>,
        mutex: HANDLE,
    ) -> Result<Self> {
        crate::i18n::set_language(cfg.language);
        crate::i18n::set_clock_format(cfg.clock_format);
        crate::ui::painter::set_text_scale(cfg.text_size.scale());
        let hwnd = tx.hwnd();
        let dev = RenderDevice::new()?;
        let mut visual = IslandVisual::new(&dev, hwnd)?;
        visual.content_from_island();
        visual.set_theme(cfg.active_theme())?;
        let monitor = choose_monitor(&cfg).unwrap_or(MonitorInfo {
            id: String::new(),
            rect: RectI {
                left: 0,
                top: 0,
                right: 1920,
                bottom: 1080,
            },
            work_rect: RectI {
                left: 0,
                top: 0,
                right: 1920,
                bottom: 1040,
            },
            scale: 1.0,
            primary: true,
        });
        let tray = Tray::add(hwnd);
        let shell_restart = unsafe { RegisterWindowMessageW(w!("TaskbarCreated")) };
        crate::calendar::feeds::set_notes(cfg.calendar.notes);
        crate::calendar::feeds::set_sync_minutes(cfg.calendar.sync_minutes);
        crate::calendar::holidays::start_at_launch(&cfg.calendar, &tx);
        let panels = arrange_panels(&panel_ids(&cfg), Vec::new(), &tx, cfg.clipboard.max_items, &cfg.train);
        config::watch::spawn(config::data_dir(), tx.clone());
        let wheel_hook = MouseHook::start("top-wheel", tx.clone())
            .inspect_err(|e| log::debug(e))
            .ok();
        let mut app = App {
            cfg: ConfigHolder { current: cfg },
            config_text: read_config_text(),
            tx,
            rx,
            dev,
            visual,
            text: TextCache::default(),
            monitor,
            monitor_count: monitors::enumerate().len(),
            size: SizeClass::Collapsed,
            presence: Presence::Normal,
            dwell: HoverDwell::default(),
            leave: LeaveGuard::default(),
            window_rect: RectI::default(),
            target_rect: RectI::default(),
            paused: false,
            polling: false,
            topmost_timer: false,
            background_tick_ms: None,
            clock_tick_ms: None,
            tracking_leave: false,
            collapse_pending: false,
            shrinking: false,
            panels,
            active: 0,
            tab_bar: crate::ui::tabs::TabBar::default(),
            hits: Vec::new(),
            dragging: None,
            press: None,
            pressed_in: false,
            pill_drag: None,
            resize_drag: None,
            tab_press: None,
            swallow_tab_click: false,
            half_char: None,
            ime_composing: false,
            popups: PopupQueue::default(),
            alerts: AlertQueue::default(),
            alert_window: None,
            waiting: Vec::new(),
            audio: None,
            bluetooth: None,
            volume_keys: None,
            held_until: None,
            file_drag: DragHold::default(),
            brightness: None,
            brightness_primed: false,
            caps_registered: false,
            hotkeys: Hotkeys::default(),
            wheel_hook,
            wheel_latch: WheelLatch::default(),
            foreground_throttle: ForegroundThrottle::default(),
            preview: None,
            tooltip: None,
            tooltip_hold: false,
            tray,
            update_prompt: None,
            update_busy: false,
            update_checking: false,
            shell_restart,
            mutex,
        };
        app.resize_content()?;
        overlay::set_click_through(hwnd, true);
        app.update_foreground_watch();
        app.presence = app.compute_presence();
        app.place(app.rest_size(), false)?;
        app.redraw();
        app.apply_visibility();
        app.update_sources();
        app.tell_tabs();
        let desktop_theme = app.cfg.current.active_theme().clone();
        crate::sticky::init(&app.dev, &desktop_theme, hwnd);
        crate::clock::init(&app.dev, &desktop_theme, hwnd);
        crate::capture::init(&app.dev, &desktop_theme, hwnd, app.tx.clone());
        app.update_tick();
        crate::shelf::drop::accept(hwnd, app.tx.clone());
        if let Err(e) = crate::clipboard::watch::listen(hwnd) {
            log::debug(&format!("clipboard listener failed: {e}"));
        }
        app.apply_autostart();
        crate::settings::window::set_event_sender(app.tx.clone());
        crate::bridge::sync(&app.cfg.current);
        app.schedule_startup_update_check();
        Ok(app)
    }

    /// Starts/stops popup sources to match `popups.*` flags.
    fn update_sources(&mut self) {
        let p = self.cfg.current.popups.clone();
        let hwnd = self.hwnd();
        if p.volume || p.mic {
            if self.audio.is_none() {
                self.audio = AudioWatch::new(self.tx.clone())
                    .inspect_err(|e| log::debug(&format!("audio watch failed: {e}")))
                    .ok();
            }
        } else {
            self.audio = None;
        }
        if p.caps_lock != self.caps_registered {
            if p.caps_lock {
                self.caps_registered = sources::register_caps_lock(hwnd).is_ok();
            } else {
                sources::unregister_caps_lock();
                self.caps_registered = false;
            }
        }
        if p.brightness && self.brightness.is_none() {
            self.brightness_primed = false;
            self.brightness = sources::register_brightness(hwnd);
        } else if !p.brightness {
            if let Some(h) = self.brightness.take() {
                sources::unregister_brightness(h);
            }
        }
        if p.bluetooth {
            if self.bluetooth.is_none() {
                self.bluetooth = BluetoothWatch::new(self.tx.clone())
                    .inspect_err(|e| log::debug(&format!("bluetooth watch failed: {e}")))
                    .ok();
            }
        } else {
            self.bluetooth = None;
        }
        if p.volume {
            if self.volume_keys.is_none() {
                self.volume_keys = VolumeKeys::start().inspect_err(|e| log::debug(e)).ok();
            }
        } else {
            self.volume_keys = None;
        }
        self.update_volume_keys();
        self.update_hotkeys();
        if !self.cfg.current.preview.enabled {
            self.preview = None;
        } else if self.preview.is_none() {
            self.preview = Some(Preview::start(self.tx.clone(), TIMER_PREVIEW));
        }
    }

    /// Registers every configured shortcut. A key another app owns is only
    /// logged; the rest keep working.
    fn update_hotkeys(&mut self) {
        for job in JOBS {
            let key = self.cfg.current.shortcut(job);
            if !self.hotkeys.set(self.hwnd(), job, key) {
                log::debug(&format!(
                    "shortcut {} ({key}) is taken by another app",
                    job.config_key()
                ));
            }
        }
    }

    fn run_shortcut(&mut self, job: Job) {
        match job {
            Job::ToggleIsland => self.toggle_island(),
            Job::StickyNoteCreate => crate::sticky::create_note_global(),
            Job::StickyNoteHide => crate::sticky::hide_active_note(),
            Job::StickyNoteDelete => crate::sticky::delete_active_note(),
            Job::StickyNoteShowAllHidden => crate::sticky::show_all_notes(),
            Job::StickyNoteHideAll => crate::sticky::hide_all_notes(),
            Job::CaptureStartSelection => {
                // ポケットを閉じてから範囲を選ぶ。
                self.collapse();
                crate::capture::start_region_selection(self.hwnd());
            }
            Job::CaptureOpenImageFile => crate::capture::open_image_file(self.hwnd()),
            Job::CaptureOpenClipboardImage => crate::capture::open_clipboard_image(self.hwnd()),
            Job::CaptureBringAllToFront => crate::capture::bring_all(),
            Job::CaptureOpenClipboardPath => {
                let _ = crate::capture::open_clipboard_path(self.hwnd());
            }
            Job::CaptureToggleDesktopIcons => {
                if !crate::capture::toggle_desktop_icons() {
                    log::debug("desktop icon list not found");
                }
            }
            Job::ClockToggleDesktop => crate::clock::toggle_desktop(),
            Job::SettingsOpen => self.open_settings(),
            Job::ExplorerNewFile => crate::window::explorer_new_file::run(),
        }
    }

    /// News for the Tools tab: what the island itself does about it.
    fn on_tool(&mut self, n: &News) {
        match n {
            News::DragIn => {
                self.select_tab(PanelId::Tools);
            }
            News::Files(_) => {
                if self.show_tab(PanelId::Tools) {
                    self.held_until = Some(Self::now_ms() + DROP_HOLD_MS);
                }
            }
            News::Progress { .. } | News::Converted { .. } => {}
        }
    }

    /// Files dragged over the island: the shelf shows where to drop them.
    fn on_shelf(&mut self, n: &crate::shelf::News) {
        use crate::shelf::News;
        let (News::Over { x, y, .. } | News::Dropped { x, y, .. }) = n else {
            return;
        };
        if !self.show_tab(PanelId::Shelf) {
            return;
        }
        if matches!(n, News::Dropped { .. }) {
            self.held_until = Some(Self::now_ms() + DROP_HOLD_MS);
        }
        let s = self.monitor.scale;
        let (x, y) = (
            (x - self.target_rect.left) as f32 / s,
            (y - self.target_rect.top) as f32 / s,
        );
        self.with_active(|p, ctx| p.on_hover(x, y, ctx));
    }

    /// Files or links dragged onto the favourites tab: open it, tell the
    /// panel where the pointer is, and where it was dropped.
    fn on_favorite(&mut self, n: crate::favorites::News) {
        use crate::favorites::News;
        if self.panels.iter().all(|p| p.id() != PanelId::Favorites) {
            return;
        }
        if matches!(&n, News::Left) {
            if self.panels.get(self.active).map(|p| p.id()) == Some(PanelId::Favorites) {
                self.route_to_panels(&AppEvent::Favorite(News::Left));
            }
            return;
        }
        if !self.show_tab(PanelId::Favorites) {
            return;
        }
        let s = self.monitor.scale;
        let at = |x: f32, y: f32| {
            (
                (x - self.target_rect.left as f32) / s,
                (y - self.target_rect.top as f32) / s,
            )
        };
        let event = match n {
            News::Over { x, y } => {
                let (x, y) = at(x, y);
                AppEvent::Favorite(News::Over { x, y })
            }
            News::Left => AppEvent::Favorite(News::Left),
            News::Dropped { files, url, x, y } => {
                self.held_until = Some(Self::now_ms() + DROP_HOLD_MS);
                let (x, y) = at(x, y);
                AppEvent::Favorite(News::Dropped { files, url, x, y })
            }
        };
        self.route_to_panels(&event);
    }

    /// Opens the island on a tab; false when it can't open now.
    fn show_tab(&mut self, id: PanelId) -> bool {
        if self.size == SizeClass::Expanded {
            self.select_tab(id);
        } else if let Some(idx) = self.panels.iter().position(|p| p.id() == id) {
            // Straight onto the tab (expanding opens it).
            self.active = idx;
            self.tell_tabs();
            self.expand();
        }
        self.size == SizeClass::Expanded && self.panels[self.active].id() == id
    }

    /// The volume keys are ours exactly while the notch would show their
    /// popup; otherwise Windows handles them and shows its own.
    fn update_volume_keys(&self) {
        let shows = self.cfg.current.popups.volume
            && !self.paused
            && self.presence != Presence::Hidden
            && self.size != SizeClass::Expanded;
        volume_keys::set_taking(shows && self.volume_keys.is_some());
    }

    fn now_ms() -> u64 {
        unsafe { GetTickCount64() }
    }

    /// Queues a popup and shows it unless the island is open, hidden or paused.
    fn push_popup(&mut self, k: PopupKind) {
        // Alarms go to the centre window, whatever the island is
        // doing (open, hidden, paused, pill off, fullscreen app).
        if self.cfg.current.popups.center_alerts
            && let Some(alert) = k.alert()
        {
            self.alerts.push(alert);
            self.show_alert();
            return;
        }
        if self.paused || self.presence == Presence::Hidden || self.size == SizeClass::Expanded {
            if k.can_wait() {
                self.waiting.push(k);
                self.update_polling();
            }
            return;
        }
        let dur = self.cfg.current.popups.duration_ms as u64;
        if k.doubles_windows() {
            // The Explorer hook lives only for this window; the timer
            // takes it down again (a later level popup re-arms both).
            let away = dur.max(OSD_AWAY_MS);
            popup::osd::keep_away(away);
            unsafe {
                SetTimer(
                    Some(self.hwnd()),
                    TIMER_OSD,
                    u32::try_from(away).unwrap_or(u32::MAX),
                    None,
                );
            }
        }
        self.popups.push(k, Self::now_ms(), dur);
        self.show_current_popup();
    }

    /// Shows the current centre alarm, or hides the window when the
    /// queue is empty. Arms the snooze timer either way.
    fn show_alert(&mut self) {
        self.arm_alert_timer();
        let Some(alert) = self.alerts.current().cloned() else {
            if let Some(window) = &mut self.alert_window {
                window.hide();
            }
            return;
        };
        if self.alert_window.is_none() {
            match AlertWindow::new(&self.dev, self.hwnd()) {
                Ok(window) => self.alert_window = Some(window),
                Err(e) => {
                    log::debug(&format!("centre alarm window failed: {e}"));
                    return;
                }
            }
        }
        // The monitor the user is looking at: cursor first, then the
        // island's own.
        let monitor = monitors::cursor_monitor().unwrap_or_else(|| self.monitor.clone());
        let theme = self.cfg.current.active_theme().clone();
        let waiting = self.alerts.waiting_count();
        if let Some(window) = &mut self.alert_window
            && let Err(e) = window.show(
                &self.dev,
                &theme,
                monitor.work_rect,
                monitor.scale,
                &alert,
                waiting,
            )
        {
            log::debug(&format!("centre alarm show failed: {e}"));
        }
    }

    fn arm_alert_timer(&self) {
        unsafe {
            match self.alerts.next_snooze_ms() {
                Some(at) => {
                    let wait = at.saturating_sub(Self::now_ms()).max(1);
                    SetTimer(
                        Some(self.hwnd()),
                        TIMER_ALERT,
                        u32::try_from(wait).unwrap_or(u32::MAX),
                        None,
                    );
                }
                None => {
                    let _ = KillTimer(Some(self.hwnd()), TIMER_ALERT);
                }
            }
        }
    }

    fn on_alert_action(&mut self, action: AlertAction) {
        let Some(alert) = self.alerts.current().cloned() else {
            return;
        };
        match action {
            AlertAction::Dismiss => {
                self.alerts.advance();
            }
            AlertAction::Snooze => {
                self.alerts.snooze_current(Self::now_ms());
            }
            AlertAction::Open => {
                self.alerts.advance();
                self.show_alert();
                if !self.show_tab(alert.kind.panel()) {
                    // The tab is switched off in settings; open the
                    // island as it is rather than doing nothing.
                    self.expand();
                }
                return;
            }
        }
        self.show_alert();
    }

    /// Mouse from the centre alarm window: code 10 is a click, 11 is
    /// hover (lParam -1 means the pointer left).
    fn on_alert_mouse(&mut self, code: usize, lparam: LPARAM) {
        let theme = self.cfg.current.active_theme().clone();
        if code == 11 {
            if lparam.0 == -1 {
                if let Some(window) = &mut self.alert_window {
                    window.clear_hover(&self.dev, &theme);
                }
            } else {
                let (x, y) = (
                    (lparam.0 & 0xFFFF) as i16 as i32,
                    ((lparam.0 >> 16) & 0xFFFF) as i16 as i32,
                );
                if let Some(window) = &mut self.alert_window {
                    window.hover_at(&self.dev, &theme, x, y);
                }
            }
            return;
        }
        let (x, y) = (
            (lparam.0 & 0xFFFF) as i16 as i32,
            ((lparam.0 >> 16) & 0xFFFF) as i16 as i32,
        );
        let action = self
            .alert_window
            .as_ref()
            .and_then(|window| window.action_at(x, y));
        if let Some(action) = action {
            self.on_alert_action(action);
        }
    }

    /// The island can be seen again, closed: what has waited for that.
    fn show_waiting(&mut self) {
        for k in std::mem::take(&mut self.waiting) {
            self.push_popup(k);
        }
    }

    /// Shows the current popup (growing into popup size if needed) or, when
    /// none is left, returns to the closed island (or opens it on hover).
    fn show_current_popup(&mut self) {
        let now = Self::now_ms();
        let showing = self.popups.current(now).map(PopupKind::size);
        let Some(size) = showing else {
            unsafe {
                let _ = KillTimer(Some(self.hwnd()), TIMER_POPUP);
            }
            if self.size.is_popup() {
                if self.cfg.current.island.open_on_hover && self.cursor_inside() {
                    self.expand();
                } else {
                    self.visual.set_pace(1.0);
                    let _ = self.visual.fade_content(0.0, FADE_OUT_MS, 0);
                    if let Err(e) = self.place(self.rest_size(), true) {
                        log::debug(&format!("popup close failed: {e}"));
                    }
                }
            }
            return;
        };
        if self.size != size {
            self.visual.set_pace(1.0);
            let _ = self.visual.set_content_opacity(0.0);
            let _ = self.visual.set_bars(None);
            if let Err(e) = self.place(size, true) {
                log::debug(&format!("popup place failed: {e}"));
                return;
            }
            self.redraw();
            let _ = self.visual.fade_content(1.0, FADE_IN_MS, FADE_IN_DELAY_MS);
        } else {
            self.redraw();
        }
        if let Some(deadline) = self.popups.deadline() {
            let wait = deadline.saturating_sub(now).max(1) as u32;
            unsafe {
                SetTimer(Some(self.hwnd()), TIMER_POPUP, wait, None);
            }
        }
    }

    fn hwnd(&self) -> HWND {
        self.tx.hwnd()
    }

    /// The size the island takes while closed.
    fn rest_size(&self) -> SizeClass {
        let live = self.panels.iter().any(|p| p.live().is_some());
        rest_size(self.presence, live, self.cfg.current.island.idle)
    }

    /// `show_pill = false` or `shape = "none"` while closed.
    fn pill_hidden(&self) -> bool {
        !self.cfg.current.island.draws_closed_pill()
            && matches!(
                self.size,
                SizeClass::Collapsed | SizeClass::Idle | SizeClass::Slim
            )
    }

    /// A visible closed pill on a usable monitor: a click target when hover
    /// opening is off, and always a place a horizontal drag can start.
    fn closed_pill_interactive(&self) -> bool {
        !self.paused
            && self.presence != Presence::Hidden
            && !self.pill_hidden()
            && matches!(
                self.size,
                SizeClass::Collapsed | SizeClass::Idle | SizeClass::Slim
            )
    }

    /// With hovering off, the visible closed pill is a click target. It is
    /// made clickable with a window region so the rest stays click-through.
    fn click_opens_pill(&self) -> bool {
        self.closed_pill_interactive() && !self.cfg.current.island.open_on_hover
    }

    /// The closed pill can be dragged along the top edge, even when hovering
    /// is what opens it. Shape None has nothing to drag.
    fn drag_moves_pill(&self) -> bool {
        self.closed_pill_interactive()
    }

    /// Matches mouse input to what is visible: the open island, the clickable
    /// closed pill, or nothing at all. The closed pill's region also clips
    /// the window's transparent pixels, so clicks outside it reach the app
    /// underneath.
    fn sync_window_input(&mut self) {
        let open = self.size == SizeClass::Expanded;
        let catch_pill = self.click_opens_pill() || self.drag_moves_pill();
        overlay::set_click_through(self.hwnd(), !(open || catch_pill));
        let region = if open || self.size.is_popup() {
            None
        } else if catch_pill {
            Some(RectI {
                left: self.target_rect.left - self.window_rect.left,
                top: self.target_rect.top - self.window_rect.top,
                right: self.target_rect.right - self.window_rect.left,
                bottom: self.target_rect.bottom - self.window_rect.top,
            })
        } else if self.pill_hidden() {
            Some(RectI::default())
        } else {
            None
        };
        overlay::set_input_region(self.hwnd(), region);
    }

    /// ピル非表示の設定を合成 visual に反映する。ウィンドウ自体は残し、
    /// ホイールフックとホットキー、マルチモニター追従は生かす。
    fn sync_visual_visibility(&mut self) {
        let hidden = self.pill_hidden();
        if hidden {
            self.hits.clear();
        }
        // 縮小中はピル非表示でも、縮み終わるまで visual を隠さない。
        let show = !self.paused && self.presence != Presence::Hidden && (!hidden || self.shrinking);
        if let Err(e) = self.visual.set_visible(show) {
            log::debug(&format!("island visibility failed: {e}"));
        }
    }

    /// Whether a live activity started or ended while closed, for another size.
    fn rest_changed(&self) -> bool {
        let closed = self.size != SizeClass::Expanded && !self.size.is_popup();
        closed && !self.paused && self.presence != Presence::Hidden && self.size != self.rest_size()
    }

    /// The closed island takes its new size.
    fn refresh_rest(&mut self) {
        if !self.rest_changed() {
            return;
        }
        self.visual.set_pace(1.0);
        let _ = self.visual.fade_content(0.0, FADE_OUT_MS, 0);
        let _ = self.visual.set_bars(None);
        if let Err(e) = self.place(self.rest_size(), true) {
            log::debug(&format!("rest size failed: {e}"));
        }
    }

    /// The content surface is always expanded-size; the island clip reveals part of it.
    fn resize_content(&mut self) -> Result<()> {
        let (w, h) = island_size_dip(&self.cfg.current.island, SizeClass::Expanded);
        let s = self.monitor.scale;
        self.visual
            .resize_content(&self.dev, (w * s).ceil(), (h * s).ceil())
    }

    /// Moves/resizes the island to `size` on the current monitor.
    ///
    /// The window stays where it is (`frame_rect`, room for every size) and
    /// the island springs to its new size and place inside it. The window
    /// moves only for another monitor or island settings.
    pub fn place(&mut self, size: SizeClass, animate: bool) -> Result<()> {
        let was_open = self.size == SizeClass::Expanded || self.size.is_popup();
        let island = &self.cfg.current.island;
        let scale = self.monitor.scale;
        let target = island_rect(self.monitor.rect, scale, island, size);
        let (radius, hang, shoulder) = shape_of(island, size, scale);
        let tsize = Vector2 {
            x: target.width() as f32,
            y: target.height() as f32,
        };
        let frame = frame_rect(self.monitor.rect, scale, island);
        let moved = self.window_rect != frame;
        if moved {
            self.move_window(frame)?;
        }
        let spring = animate && !moved;
        if !spring {
            // アニメーションなしの place では縮小中フラグを残さない。
            self.shrinking = false;
        }
        let offset = Vector2 {
            x: (target.left - frame.left) as f32,
            y: (target.top - frame.top) as f32,
        };
        self.visual
            .set_shape(tsize, offset, radius, hang, shoulder, spring)?;
        self.size = size;
        // 閉じた状態同士のサイズ変更では立てない。隠れたピルが一瞬見えるため。
        self.shrinking = spring
            && was_open
            && matches!(
                size,
                SizeClass::Collapsed | SizeClass::Idle | SizeClass::Slim
            );
        self.target_rect = target;
        self.update_volume_keys();
        self.sync_visual_visibility();
        if !spring || self.size == SizeClass::Expanded || self.size.is_popup() {
            self.sync_window_input();
        } else {
            // The shrink is still on screen; its clickable region follows
            // once the animation has settled.
            overlay::set_click_through(self.hwnd(), true);
        }
        self.update_topmost_timer();
        self.update_polling();
        Ok(())
    }

    fn move_window(&mut self, r: RectI) -> Result<()> {
        unsafe {
            SetWindowPos(
                self.hwnd(),
                Some(HWND_TOPMOST),
                r.left,
                r.top,
                r.width(),
                r.height(),
                SWP_NOACTIVATE,
            )?;
        }
        self.window_rect = r;
        Ok(())
    }

    /// 形状アニメーションの完了。ピル非表示なら隠し、そうでなければ
    /// 閉じた島のコンテンツをフェードインする。
    fn finish_shrink(&mut self) {
        self.shrinking = false;
        self.visual.set_pace(1.0);
        if let Err(e) = self.visual.settle_content() {
            log::debug(&format!("content settle failed: {e}"));
        }
        self.sync_visual_visibility();
        if self.size != SizeClass::Expanded && !self.pill_hidden() {
            self.redraw();
            let _ = self.visual.fade_content(1.0, FADE_IN_MS, 0);
        }
        self.update_bars();
        self.sync_window_input();
    }

    /// Where the island's top-left is in the window (pixels): the window has
    /// room for every size.
    fn island_origin(&self) -> (i32, i32) {
        (
            self.target_rect.left - self.window_rect.left,
            self.target_rect.top - self.window_rect.top,
        )
    }

    /// Puts the IME's composition and candidate windows at the active
    /// panel's caret (client pixels).
    fn place_ime(&self) {
        if self.size != SizeClass::Expanded {
            return;
        }
        let Some(caret) = self.panels[self.active].caret_rect() else {
            return;
        };
        let scale = self.monitor.scale;
        let (ox, oy) = self.island_origin();
        crate::ui::ime::place(
            self.hwnd(),
            ox + (caret.x * scale).round() as i32,
            oy + (caret.y * scale).round() as i32,
            (caret.h * scale).round() as i32,
        );
    }
    /// The island body in DIPs, without a hanging notch's shoulders.
    fn island_body(&self) -> RectF {
        let (cw, ch) = island_size_dip(&self.cfg.current.island, self.size);
        let sh = crate::layout::shoulder_dip(&self.cfg.current.island, self.size);
        RectF {
            x: sh,
            y: 0.0,
            w: cw - 2.0 * sh,
            h: ch,
        }
    }

    /// Redraws the content surface for the current state.
    fn redraw(&mut self) {
        if self.pill_hidden() {
            self.hits.clear();
            self.hide_tooltip();
            self.update_tick();
            return;
        }
        let theme = self.cfg.current.active_theme().clone();
        // Draw inside the body: a hanging notch's shoulders take the outer columns.
        let full = self.island_body();
        let size = self.size;
        let active = self.active;
        let order: Vec<PanelId> = self.panels.iter().map(|p| p.id()).collect();
        let popup_kind = self.popups.current(Self::now_ms()).cloned();
        let update_prompt = self.update_prompt.clone();
        let live = self.panels.iter().find_map(|p| p.live());
        let grip = resize_grip(&self.cfg.current.island, size);
        let tab_bar = &mut self.tab_bar;
        let panels = &mut self.panels;
        let mut hits = Vec::new();
        let mut tip: Option<MeasuredTooltip> = None;
        let max_tip_w = (self.monitor.rect.width() as f32 / self.monitor.scale).max(1.0);
        let res = draw_on(
            self.visual.content_surface(),
            &self.dev.dwrite,
            &self.text,
            &theme,
            self.monitor.scale,
            |p| {
                match size {
                    SizeClass::Expanded => {
                        let area = draw_tabs(p, full, &order, order[active], tab_bar, &mut hits);
                        p.push_clip(area);
                        let first_panel_hit = hits.len();
                        panels[active].draw(p, area, &mut hits);
                        clip_hits(&mut hits, first_panel_hit, area);
                        p.pop_clip();
                        if let Some(g) = grip {
                            for radius in g.radii {
                                p.arc(
                                    g.center.0,
                                    g.center.1,
                                    radius,
                                    g.from_deg,
                                    g.to_deg,
                                    1.2,
                                    theme.subtext,
                                );
                            }
                        }

                        if let Some(release) = &update_prompt {
                            draw_update_prompt(p, full, release, &mut hits);
                        }
                        tip = tabs::hover_tooltip(p, tab_bar, max_tip_w)
                            .or_else(|| panels[active].hover_tooltip(p, max_tip_w));
                    }

                    SizeClass::Slim => {
                        // No room for art here: the line glows in the live colour.
                        if let Some(l) = &live {
                            let c = l.color;
                            p.round_rect(
                                full,
                                full.h / 2.0,
                                crate::config::Rgba(c.0, c.1, c.2, 0xCC),
                            );
                        }
                    }
                    SizeClass::Idle => {
                        let dot = panels.iter().find_map(|p| p.strip_indicator(&theme));
                        draw_idle(
                            p,
                            full,
                            &theme,
                            dot,
                            panels.iter().find_map(|p| p.countdown()),
                        );
                    }
                    SizeClass::Level | SizeClass::Popup if popup_kind.is_some() => {
                        if let Some(k) = &popup_kind {
                            popup::draw(p, full, k);
                        }
                    }
                    SizeClass::Collapsed if live.is_some() => {
                        if let Some(l) = &live {
                            let r = RectF {
                                x: full.x + LIVE_PAD,
                                y: (full.h - LIVE_ART) / 2.0,
                                w: LIVE_ART,
                                h: LIVE_ART,
                            };
                            match &l.art {
                                Some(bmp) => p.image(bmp, r, 7.0),
                                None => p.icon('\u{E8D6}', r, 13.0, l.color),
                            }
                        }
                    }
                    // A popup on its way out has nothing left to show.
                    SizeClass::Level | SizeClass::Popup => {}
                    SizeClass::Collapsed => {
                        let indicators: Vec<_> =
                            panels.iter().filter_map(|p| p.strip_indicator(&theme)).collect();
                        let mut x = full.x + full.w - 14.0 - 16.0 * indicators.len() as f32;
                        for ind in indicators {
                            p.icon(
                                ind.glyph,
                                RectF {
                                    x,
                                    y: 0.0,
                                    w: 16.0,
                                    h: full.h,
                                },
                                11.0,
                                ind.color,
                            );
                            x += 16.0;
                        }
                    }
                }
            },
        );
        if let Err(e) = res {
            log::debug(&format!("redraw failed: {e}"));
        }
        self.hits = hits;
        self.sync_tooltip(tip);
        self.update_tick();
    }

    /// Shows the tooltip for the panel or tab under the pointer, or hides
    /// it when there is none, the pocket is closed, or the pointer left.
    fn sync_tooltip(&mut self, tip: Option<MeasuredTooltip>) {
        if self.tooltip_hold {
            if self.tooltip.as_ref().is_some_and(|tip| tip.is_shown()) {
                self.hide_tooltip();
            }
            return;
        }
        if self.size != SizeClass::Expanded || self.paused || self.presence == Presence::Hidden {
            self.hide_tooltip();
            return;
        }
        let Some(tip) = tip else {
            self.hide_tooltip();
            return;
        };
        let mut cursor = POINT::default();
        if unsafe { GetCursorPos(&mut cursor) }.is_err()
            || !self.window_rect.contains(cursor.x, cursor.y)
        {
            self.hide_tooltip();
            return;
        }
        let theme = self.cfg.current.active_theme().clone();
        if self.tooltip.is_none() {
            self.tooltip = TooltipWindow::new(&self.dev)
                .inspect_err(|e| log::debug(&format!("tooltip window failed: {e}")))
                .ok();
        }
        let scale = self.monitor.scale;
        // Island DIPs to screen pixels, the inverse of screen_to_island_dip.
        // Anchored tooltips stay under their tab; the rest follow the cursor.
        let at = match tip.anchor {
            Some(anchor) => {
                let screen = (
                    self.target_rect.left as f32 + anchor.x * scale,
                    self.target_rect.top as f32 + anchor.y * scale,
                    anchor.w * scale,
                    anchor.h * scale,
                );
                let w = (tip.w * scale).round().max(1.0) as i32;
                place_anchored(screen, w, ANCHOR_GAP * scale)
            }
            None => place_at_cursor((cursor.x, cursor.y), scale),
        };
        let shown = match self.tooltip.as_mut() {
            Some(tooltip) => tooltip.show(&self.dev, &theme, scale, at, &tip),
            None => return,
        };
        if let Err(e) = shown {
            log::debug(&format!("tooltip failed: {e}"));
            self.hide_tooltip();
        }
    }

    fn hide_tooltip(&mut self) {
        if let Some(tooltip) = self.tooltip.as_mut() {
            tooltip.hide();
        }
    }

    /// The cursor in physical screen coordinates.
    fn cursor_pos(&self) -> Option<(i32, i32)> {
        let mut cursor = POINT::default();
        unsafe { GetCursorPos(&mut cursor) }
            .is_ok()
            .then_some((cursor.x, cursor.y))
    }

    /// Moves the shown tooltip to `cursor` without redrawing its content.
    fn move_tooltip_to(&mut self, cursor: (i32, i32)) {
        let Some(tooltip) = self.tooltip.as_mut() else {
            return;
        };
        if !tooltip.is_shown() {
            return;
        }
        if !self.window_rect.contains(cursor.0, cursor.1) {
            tooltip.hide();
            return;
        }
        tooltip.move_to(cursor);
    }

    /// Keeps a shown tooltip under the pointer on mouse moves that do not
    /// need a redraw (moving within the same tab, for instance).
    fn move_tooltip(&mut self) {
        if !self.tooltip.as_ref().is_some_and(|t| t.is_shown()) {
            return;
        }
        if let Some(cursor) = self.cursor_pos() {
            self.move_tooltip_to(cursor);
        }
    }

    /// Re-reads what is under the pointer after the island's layout changed.
    /// A resize can move a tab under a pointer that did not move, leaving the
    /// old hover (and its tooltip) on the wrong tab.
    fn refresh_hover(&mut self) {
        if self.size != SizeClass::Expanded || self.paused || self.presence == Presence::Hidden {
            return;
        }
        let Some(cursor) = self.cursor_pos() else {
            return;
        };
        if !self.window_rect.contains(cursor.0, cursor.1) {
            // The pointer is elsewhere (Settings, another screen): the old
            // hover must not survive the new layout.
            let hover_changed = self.tab_bar.hover.take().is_some();
            let panel_changed = self.panels[self.active].on_leave();
            self.hide_tooltip();
            if hover_changed || panel_changed {
                self.redraw();
            }
            return;
        }
        let (x, y) = screen_to_island_dip(cursor, self.target_rect, self.monitor.scale);
        let hover = hit_test(&self.hits, x, y).and_then(|h| match &h.action {
            Action::SelectTab(id) => Some(StripHover::Tab(*id)),
            Action::ScrollTabs(dir) => Some(StripHover::Scroll(*dir)),
            Action::OpenSettings => Some(StripHover::Settings),
            _ => None,
        });
        let panel_changed = self.with_active(|p, ctx| p.on_hover(x, y, ctx));
        let hover_changed = hover != self.tab_bar.hover;
        if hover_changed {
            self.tab_bar.hover = hover;
        }
        if hover_changed || panel_changed {
            self.redraw();
        } else {
            self.move_tooltip_to(cursor);
        }
    }

    /// Runs the redraw timer only while the open panel needs it, at its rate,
    /// and the background timer while any panel has something running.
    fn update_tick(&mut self) {
        let want = if self.size == SizeClass::Expanded {
            self.panels[self.active].tick_ms()
        } else {
            None
        };
        unsafe {
            if let Some(ms) = want {
                SetTimer(Some(self.hwnd()), TIMER_TICK, ms, None);
            } else {
                let _ = KillTimer(Some(self.hwnd()), TIMER_TICK);
            }
        }
        self.update_background_tick();
        self.update_clock_tick();
        unsafe {
            if self.size == SizeClass::Idle && !self.pill_hidden() {
                let counting = self.panels.iter().any(|p| p.countdown().is_some());
                SetTimer(
                    Some(self.hwnd()),
                    TIMER_IDLE,
                    if counting { COUNTDOWN_MS } else { delay_now() },
                    None,
                );
            } else {
                let _ = KillTimer(Some(self.hwnd()), TIMER_IDLE);
            }
        }
    }

    /// Re-arms the panels' background timer at the soonest interval any
    /// panel asks for. Called after every background tick too: a panel
    /// sleeping until its alarm or reminder is near asks for a shorter
    /// interval as that moment approaches, and no redraw may happen in
    /// between to notice. Only touches the timer when the interval
    /// changes, so a steady interval is never postponed.
    fn update_background_tick(&mut self) {
        let background = self
            .panels
            .iter()
            .filter_map(|p| p.background_tick_ms())
            .min();
        if background == self.background_tick_ms {
            return;
        }
        self.background_tick_ms = background;
        unsafe {
            if let Some(ms) = background {
                SetTimer(Some(self.hwnd()), TIMER_BACKGROUND, ms, None);
            } else {
                let _ = KillTimer(Some(self.hwnd()), TIMER_BACKGROUND);
            }
        }
    }

    /// The desktop clock's own timer, apart from the panels': a smooth
    /// second hand redraws the clock face only.
    fn update_clock_tick(&mut self) {
        let clock = crate::clock::background_tick_ms();
        if clock == self.clock_tick_ms {
            return;
        }
        self.clock_tick_ms = clock;
        unsafe {
            if let Some(ms) = clock {
                SetTimer(Some(self.hwnd()), TIMER_CLOCK, ms, None);
            } else {
                let _ = KillTimer(Some(self.hwnd()), TIMER_CLOCK);
            }
        }
    }

    /// Runs the cursor poll only while something reads the cursor: the
    /// open island's leave watch, hover-open, following the pointer to
    /// another monitor, or a popup waiting to be shown.
    fn update_polling(&mut self) {
        let visible = !self.paused && self.presence != Presence::Hidden;
        let on = poll_needed(
            visible,
            self.size == SizeClass::Expanded || self.size.is_popup(),
            self.cfg.current.island.open_on_hover,
            self.pill_hidden(),
            self.cfg.current.general.follow == FollowMode::Follow && self.monitor_count > 1,
            !self.waiting.is_empty(),
        );
        self.set_polling(on);
    }

    /// Equaliser bars on the closed pill while something plays.
    fn update_bars(&mut self) {
        let live = self.panels.iter().find_map(|p| p.live());
        let show = self.size == SizeClass::Collapsed
            && !self.paused
            && self.presence != Presence::Hidden
            && self.cfg.current.island.draws_closed_pill();
        let place = match (show, live) {
            (true, Some(l)) => {
                let (w, h) = island_size_dip(&self.cfg.current.island, SizeClass::Collapsed);
                let sh =
                    crate::layout::shoulder_dip(&self.cfg.current.island, SizeClass::Collapsed);
                let s = self.monitor.scale;
                Some((
                    (w - sh - LIVE_PAD - 4.0 - LIVE_BARS_W) * s,
                    (h - LIVE_BARS_H) / 2.0 * s,
                    LIVE_BARS_H * s,
                    s,
                    l.color,
                ))
            }
            _ => None,
        };
        if let Err(e) = self.visual.set_bars(place) {
            log::debug(&format!("bars failed: {e}"));
        }
    }

    /// Gives an event to every panel; redraws if any of them changed.
    fn route_to_panels(&mut self, e: &AppEvent) {
        let hwnd = self.tx.hwnd();
        let before = self.panels.iter().find_map(|p| p.live()).map(|l| l.color);
        let mut changed = false;
        for p in self.panels.iter_mut() {
            let mut ctx = Ctx {
                cfg: &self.cfg.current,
                tx: &self.tx,
                hwnd,
                dev: &self.dev,
            };
            changed |= p.on_event(e, &mut ctx);
        }
        let after = self.panels.iter().find_map(|p| p.live()).map(|l| l.color);
        // About to change size: drawn again once it has.
        if !self.rest_changed() {
            if needs_redraw(self.size, changed, before, after) {
                self.redraw();
            }
            self.update_bars();
        }
        self.refresh_rest();
        let popups: Vec<PopupKind> = self
            .panels
            .iter_mut()
            .flat_map(|p| p.take_popups())
            .collect();
        for k in popups {
            self.push_popup(k);
        }
        // An event may have armed a panel's background work (a deferred
        // memo scan, say) without any redraw to notice it.
        self.update_background_tick();
    }

    /// 上端ホイール。開いていなければ下で開き、開いていれば上で閉じる。
    /// presence で隠れている間とポーズ中は開かない。
    fn on_top_edge_wheel(&mut self, dir: WheelDir) {
        if self.paused
            || self.presence == Presence::Hidden
            || self.resize_drag.is_some()
            || self.drag_holds_open()
        {
            return;
        }
        if !self.wheel_latch.allows(Self::now_ms()) {
            return;
        }
        log::debug(&format!("top edge wheel: dir={dir:?} size={:?}", self.size));
        match dir {
            WheelDir::Down if self.size != SizeClass::Expanded => self.expand(),
            WheelDir::Up if self.size == SizeClass::Expanded => self.collapse(),
            _ => {}
        }
    }

    /// Ctrl+Alt+S。ピルを隠していても開ける。
    fn toggle_island(&mut self) {
        if self.size == SizeClass::Expanded {
            self.collapse();
        } else {
            self.expand();
        }
    }
    fn expand(&mut self) {
        if self.paused || self.presence == Presence::Hidden || self.size == SizeClass::Expanded {
            return;
        }
        // 途中で開き直したら、縮小中フラグは残さない。
        self.shrinking = false;
        self.visual.set_pace(1.0);
        // The pointer may be on its way from anywhere: auto-close stays
        // disarmed until it has been inside the open island's window.
        self.leave.opened();
        self.collapse_pending = false;
        // Reminders behind the one showing come once it is closed again.
        self.waiting.extend(self.popups.clear());
        unsafe {
            let _ = KillTimer(Some(self.hwnd()), TIMER_COLLAPSE);
            let _ = KillTimer(Some(self.hwnd()), TIMER_POPUP);
        }
        overlay::set_click_through(self.hwnd(), false);
        let _ = self.visual.set_content_opacity(0.0);
        let _ = self.visual.set_bars(None);
        if let Err(e) = self.place(SizeClass::Expanded, true) {
            log::debug(&format!("expand failed: {e}"));
            return;
        }
        self.wheel_latch.start(Self::now_ms());
        self.with_active(|p, ctx| p.on_open(ctx));
        self.redraw();
        let _ = self.visual.fade_content(1.0, FADE_IN_MS, FADE_IN_DELAY_MS);
        self.refresh_hover();
    }

    fn collapse(&mut self) {
        self.collapse_pending = false;
        self.hide_tooltip();
        self.held_until = None;
        unsafe {
            let _ = KillTimer(Some(self.hwnd()), TIMER_COLLAPSE);
        }
        if self.size != SizeClass::Expanded {
            return;
        }
        if self.resize_drag.is_some() {
            self.finish_resize();
        }
        self.tab_bar.hover = None;
        overlay::set_click_through(self.hwnd(), true);
        self.dwell.block_until_leave();
        self.dragging = None;
        self.press = None;
        self.pressed_in = false;
        if let Some(press) = self.tab_press.as_mut() {
            press.cancelled = true;
            press.dragging = false;
        }
        self.tab_bar.drag = None;
        unsafe {
            let _ = KillTimer(Some(self.hwnd()), TIMER_TICK);
        }
        self.visual.set_pace(1.0);
        let _ = self.visual.fade_content(0.0, FADE_OUT_MS, 0);
        self.with_active(|p, ctx| p.on_close(ctx));
        if let Err(e) = self.place(self.rest_size(), true) {
            log::debug(&format!("collapse failed: {e}"));
            return;
        }
        self.wheel_latch.start(Self::now_ms());
    }

    /// Runs `f` on the active panel with a context.
    fn with_active<R>(&mut self, f: impl FnOnce(&mut dyn Panel, &mut Ctx) -> R) -> R {
        let hwnd = self.tx.hwnd();
        let mut ctx = Ctx {
            cfg: &self.cfg.current,
            tx: &self.tx,
            hwnd,
            dev: &self.dev,
        };
        f(self.panels[self.active].as_mut(), &mut ctx)
    }

    fn select_tab(&mut self, id: PanelId) {
        let Some(idx) = self.panels.iter().position(|p| p.id() == id) else {
            return;
        };
        self.tab_bar.ensure_active = true;
        if idx == self.active {
            return;
        }
        self.tab_bar.hover = None;
        self.with_active(|p, ctx| p.on_close(ctx));
        self.active = idx;
        self.tell_tabs();
        self.with_active(|p, ctx| p.on_open(ctx));
        self.redraw();
    }

    /// Ctrl+Tab / Ctrl+Shift+Tab で、設定後に残っているタブだけを巡る。
    fn switch_tab(&mut self, forward: bool) {
        let order: Vec<PanelId> = self.panels.iter().map(|p| p.id()).collect();
        let Some(current) = self.panels.get(self.active).map(|p| p.id()) else {
            return;
        };
        if let Some(id) = step_tab(&order, current, forward) {
            self.select_tab(id);
        }
    }

    /// A mouse message's point, from the island's top-left (pixels).
    fn island_px(&self, lparam: LPARAM) -> (i32, i32) {
        let (ox, oy) = self.island_origin();
        (
            (lparam.0 & 0xFFFF) as i16 as i32 - ox,
            ((lparam.0 >> 16) & 0xFFFF) as i16 as i32 - oy,
        )
    }

    fn dip_from_lparam(&self, lparam: LPARAM) -> (f32, f32) {
        screen_to_island_dip(self.screen_px(lparam), self.target_rect, self.monitor.scale)
    }

    /// A mouse message's point in physical screen coordinates.
    fn screen_px(&self, lparam: LPARAM) -> (i32, i32) {
        (
            (lparam.0 & 0xFFFF) as i16 as i32 + self.window_rect.left,
            ((lparam.0 >> 16) & 0xFFFF) as i16 as i32 + self.window_rect.top,
        )
    }

    /// Starts watching a press on the closed pill. Moving beyond
    /// `PILL_DRAG_START_DIP` makes it a drag; releasing before that is the
    /// usual click.
    fn begin_pill_drag(&mut self, lparam: LPARAM) {
        if !self.drag_moves_pill() {
            return;
        }
        let (x, _) = self.screen_px(lparam);
        unsafe {
            SetCapture(self.hwnd());
        }
        self.pill_drag = Some(PillDrag {
            start_x: x,
            last_x: x,
            position: self.cfg.current.island.position,
            moved: false,
        });
        self.collapse_pending = false;
        unsafe {
            let _ = KillTimer(Some(self.hwnd()), TIMER_COLLAPSE);
        }
    }

    /// Moves the closed pill with the pointer. It starts after a small
    /// threshold and follows incrementally, so pushing it against a monitor
    /// edge doesn't build up a dead zone when the pointer comes back.
    fn drag_pill_to(&mut self, x: i32) {
        let Some(mut drag) = self.pill_drag else {
            return;
        };
        let dx = x - drag.last_x;
        drag.last_x = x;
        let threshold = (PILL_DRAG_START_DIP * self.monitor.scale).round().max(1.0) as i32;
        if !drag.moved && (x - drag.start_x).abs() < threshold {
            self.pill_drag = Some(drag);
            return;
        }
        if dx == 0 {
            self.pill_drag = Some(drag);
            return;
        }
        drag.moved = true;
        let centre = self.target_rect.left as f32 + self.target_rect.width() as f32 / 2.0;
        drag.position = position_for_island(
            self.monitor.rect,
            centre + dx as f32,
            self.target_rect.width(),
        );
        self.pill_drag = Some(drag);
        if self.cfg.current.island.position != drag.position {
            self.cfg.current.island.position = drag.position;
            if let Err(e) = self.place(self.size, false) {
                log::debug(&format!("pill drag failed: {e}"));
            }
        }
    }

    /// Finishes a press on the closed pill. Returns true when it was a drag,
    /// in which case the click must not open the island.
    fn finish_pill_drag(&mut self) -> bool {
        let Some(drag) = self.pill_drag.take() else {
            return false;
        };
        unsafe {
            let _ = ReleaseCapture();
        }
        if !drag.moved {
            return false;
        }
        // The pointer is still on the pill: don't let hover open it now.
        self.dwell.block_until_leave();
        self.save_pill_position(drag.position);
        true
    }

    fn save_pill_position(&self, position: f32) {
        let value = format!("{:.4}", crate::config::clamp_position(position));
        if let Err(e) = crate::settings::edit::save_key("island", "position", &value) {
            log::debug(&format!("pill position not saved: {e}"));
        }
    }

    /// Whether a DIP point is on the open island's resize grip.
    fn over_resize_grip(&self, x: f32, y: f32) -> bool {
        self.size == SizeClass::Expanded
            && resize_grip(&self.cfg.current.island, self.size)
                .is_some_and(|g| g.hit.contains(x, y))
    }

    /// Starts resizing the open island from its bottom-right grip.
    fn begin_resize(&mut self, lparam: LPARAM) -> bool {
        if self.size != SizeClass::Expanded || self.resize_drag.is_some() {
            return false;
        }
        let (x, y) = self.dip_from_lparam(lparam);
        if !self.over_resize_grip(x, y) {
            return false;
        }
        let (start_x, start_y) = self.screen_px(lparam);
        let (start_w, start_h) = self.cfg.current.island.expanded_size();
        unsafe {
            SetCapture(self.hwnd());
        }
        self.resize_drag = Some(ResizeDrag {
            start_x,
            start_y,
            start_w,
            start_h,
        });
        self.collapse_pending = false;
        unsafe {
            let _ = KillTimer(Some(self.hwnd()), TIMER_COLLAPSE);
        }
        self.set_resize_cursor();
        self.refresh_hover();
        true
    }

    /// Resizes the open island with the pointer, keeping the grip under it.
    fn drag_resize_to(&mut self, lparam: LPARAM) {
        let Some(drag) = self.resize_drag else {
            return;
        };
        let (x, y) = self.screen_px(lparam);
        let s = self.monitor.scale;
        let (w, h) = dragged_open_size(
            drag.start_w,
            drag.start_h,
            (x - drag.start_x) as f32 / s,
            (y - drag.start_y) as f32 / s,
        );
        let (cw, ch) = self.cfg.current.island.expanded_size();
        if (w - cw).abs() < 0.01 && (h - ch).abs() < 0.01 {
            return;
        }
        self.cfg.current.island.expanded_w = w;
        self.cfg.current.island.expanded_h = h;
        if let Err(e) = self
            .resize_content()
            .and_then(|_| self.place(SizeClass::Expanded, false))
        {
            log::debug(&format!("resize failed: {e}"));
        }
        self.redraw();
        self.refresh_hover();
    }

    /// Ends a resize drag. Returns true when there was one.
    fn finish_resize(&mut self) -> bool {
        let Some(drag) = self.resize_drag.take() else {
            return false;
        };
        unsafe {
            let _ = ReleaseCapture();
        }
        self.save_open_size(drag);
        true
    }

    /// Writes the dragged open size once, through the same keys Settings uses.
    fn save_open_size(&self, drag: ResizeDrag) {
        let (w, h) = self.cfg.current.island.expanded_size();
        if (w, h) == (drag.start_w, drag.start_h) {
            return;
        }
        let w = crate::settings::model::slider_toml(w, 1.0);
        let h = crate::settings::model::slider_toml(h, 1.0);
        match crate::settings::edit::save_keys("island", &[("expanded_w", &w), ("expanded_h", &h)])
        {
            Ok(_) => crate::settings::window::reread(),
            Err(e) => log::debug(&format!("open size not saved: {e}")),
        }
    }

    /// The resize grip's press target in physical screen coordinates.
    fn resize_grip_screen_rect(&self) -> Option<RectI> {
        let g = resize_grip(&self.cfg.current.island, self.size)?;
        let s = self.monitor.scale;
        Some(RectI {
            left: self.target_rect.left + (g.hit.x * s).round() as i32,
            top: self.target_rect.top + (g.hit.y * s).round() as i32,
            right: self.target_rect.left + ((g.hit.x + g.hit.w) * s).round() as i32,
            bottom: self.target_rect.top + ((g.hit.y + g.hit.h) * s).round() as i32,
        })
    }

    fn cursor_over_resize_grip(&self) -> bool {
        let Some(r) = self.resize_grip_screen_rect() else {
            return false;
        };
        let mut pt = POINT::default();
        unsafe { GetCursorPos(&mut pt).is_ok() && r.contains(pt.x, pt.y) }
    }

    fn set_resize_cursor(&self) {
        CursorKind::ResizeNwSe.apply();
    }

    fn set_vertical_resize_cursor(&self) {
        CursorKind::ResizeNs.apply();
    }

    /// Starts a possible click/drag on a tab. The press only becomes a drag
    /// after `DRAG_START_DIP`; until then a release is the usual click.
    fn begin_tab_press(&mut self, x: f32, y: f32) {
        if self.size != SizeClass::Expanded
            || self.tab_press.is_some()
            || self.dragging.is_some()
            || self.press.is_some()
            || self.pressed_in
        {
            return;
        }
        let Some(id) = hit_test(&self.hits, x, y).and_then(|h| match &h.action {
            Action::SelectTab(id) => Some(*id),
            _ => None,
        }) else {
            return;
        };
        let order: Vec<PanelId> = self.panels.iter().map(|p| p.id()).collect();
        let Some(from) = order.iter().position(|tab| *tab == id) else {
            return;
        };
        let layout = tabs::StripLayout::new(self.island_body(), order.len(), &self.tab_bar);
        let grab = x - layout.tab_rect(from).x;
        self.tab_press = Some(TabPress {
            id,
            from,
            start_x: x,
            start_y: y,
            grab,
            dragging: false,
            cancelled: false,
        });
        unsafe {
            SetCapture(self.hwnd());
        }
    }

    fn start_tab_drag(&mut self, x: f32, y: f32) {
        let Some(press) = self.tab_press else {
            return;
        };
        if press.cancelled {
            return;
        }
        if let Some(p) = self.tab_press.as_mut() {
            p.dragging = true;
        }
        let order_len = self.panels.len();
        let layout = tabs::StripLayout::new(self.island_body(), order_len, &self.tab_bar);
        let to =
            (order_len > 0 && layout.rect.contains(x, y)).then(|| layout.slot_at(x, order_len));
        self.tab_bar.drag = Some(tabs::TabDrag {
            id: press.id,
            from: press.from,
            x,
            grab: press.grab,
            to,
        });
        self.tab_bar.hover = None;
        self.hide_tooltip();
        self.redraw();
    }

    fn drag_tab_to(&mut self, x: f32, y: f32) {
        let order_len = self.panels.len();
        let layout = tabs::StripLayout::new(self.island_body(), order_len, &self.tab_bar);
        let to =
            (order_len > 0 && layout.rect.contains(x, y)).then(|| layout.slot_at(x, order_len));
        let Some(drag) = self.tab_bar.drag.as_mut() else {
            return;
        };
        let changed = drag.x != x || drag.to != to;
        drag.x = x;
        drag.to = to;
        if changed {
            self.redraw();
        }
    }

    /// Finishes a press on a tab. Returns true when the press was on a tab.
    fn finish_tab_press(&mut self, lparam: LPARAM) -> bool {
        let Some(press) = self.tab_press.take() else {
            return false;
        };
        let drag = self.tab_bar.drag.take();
        unsafe {
            let _ = ReleaseCapture();
        }
        if press.cancelled {
            return true;
        }
        if press.dragging || drag.is_some() {
            let from = drag.map_or(press.from, |d| d.from);
            let (x, y) = self.dip_from_lparam(lparam);
            let order: Vec<PanelId> = self.panels.iter().map(|p| p.id()).collect();
            let layout = tabs::StripLayout::new(self.island_body(), order.len(), &self.tab_bar);
            let to = (order.len() > 0 && layout.rect.contains(x, y))
                .then(|| layout.slot_at(x, order.len()));
            match to {
                Some(to) if to != from => self.save_tab_order(&order, from, to),
                _ => self.redraw(),
            }
        } else {
            let (x, y) = self.island_px(lparam);
            self.on_click(x, y);
        }
        true
    }

    fn cancel_tab_press(&mut self) {
        let had_drag = self.tab_bar.drag.take().is_some();
        if let Some(press) = self.tab_press.as_mut() {
            press.dragging = false;
            press.cancelled = true;
        }
        if had_drag {
            self.redraw();
        }
    }

    fn save_tab_order(&mut self, order: &[PanelId], from: usize, to: usize) {
        let new_order = tabs::reorder_tab(order, from, to);
        if new_order == order {
            self.redraw();
            return;
        }
        // `tabs` holds only the visible tabs, so hidden ones stay hidden
        // and keep their relative order; a drag never writes them.
        let names: Vec<String> = new_order
            .iter()
            .map(|id| id.config_name().to_string())
            .collect();
        let value = crate::settings::edit::toml_array(&names);
        if let Err(e) = crate::settings::edit::save_key("", "tabs", &value) {
            log::debug(&format!("tab order not saved: {e}"));
            self.redraw();
            return;
        }
        // The config watcher will see it too; reloading here makes the new
        // order immediate.
        self.reload_config();
        self.redraw();
    }

    fn drag_to(&mut self, x: f32, done: bool) {
        let Some((r, base)) = &self.dragging else {
            return;
        };
        let f = ((x - r.x) / r.w).clamp(0.0, 1.0);
        let a = drag_action(base, f, done);
        self.panel_action(&a);
    }

    fn panel_action(&mut self, a: &Action) {
        if self.with_active(|p, ctx| p.on_action(a, ctx)) {
            self.redraw();
        }
    }

    fn on_click(&mut self, x_px: i32, y_px: i32) {
        let s = self.monitor.scale;
        let Some(hit) = hit_test(&self.hits, x_px as f32 / s, y_px as f32 / s).cloned() else {
            return;
        };
        let redraw = match &hit.action {
            Action::SelectTab(id) => {
                self.select_tab(*id);
                false
            }
            Action::ScrollTabs(dir) => {
                self.tab_bar.offset =
                    (self.tab_bar.offset + *dir as f32 * 72.0).clamp(0.0, self.tab_bar.max);
                true
            }
            Action::OpenSettings => {
                // The pocket's own button: centre Settings on the monitor
                // this pocket window is on. Tray/hotkey keep `open_settings`.
                crate::settings::window::open_on_pocket_monitor(&self.dev, self.hwnd());
                // Settings takes over from here; close the pocket behind it.
                self.collapse();
                false
            }
            Action::Update(action) => {
                self.on_update_action(*action);
                false
            }
            #[allow(unreachable_patterns)]
            a => self.with_active(|p, ctx| p.on_action(a, ctx)),
        };
        if redraw {
            self.redraw();
        }
    }

    pub fn on_event(&mut self, e: AppEvent) {
        // The Quick Controls tab shows these too.
        if matches!(
            e,
            AppEvent::Volume { .. } | AppEvent::MicMuted(_) | AppEvent::Brightness(_)
        ) {
            self.route_to_panels(&e);
        }
        match e {
            AppEvent::ConfigChanged => self.reload_config(),
            AppEvent::TopEdgeWheel(dir) => self.on_top_edge_wheel(dir),
            AppEvent::PathDragged { x, y } => {
                if !crate::capture::captured_recently(1500) {
                    let _ = crate::capture::path::from_selection(
                        &self.dev,
                        self.cfg.current.active_theme(),
                        self.hwnd(),
                        x,
                        y,
                    );
                }
            }
            AppEvent::Run(cmd) => self.run_tray(cmd),
            AppEvent::UpdateChecked { manual, outcome } => self.on_update_checked(manual, outcome),
            AppEvent::UpdateInstall(release) => self.start_update_install(*release),
            AppEvent::UpdateDownloaded { release, result } => {
                self.on_update_downloaded(*release, result)
            }
            AppEvent::CloseIsland => self.collapse(),
            AppEvent::Tool(n) => {
                self.on_tool(&n);
                self.route_to_panels(&AppEvent::Tool(n));
            }
            AppEvent::Shelf(n) => {
                self.on_shelf(&n);
                self.route_to_panels(&AppEvent::Shelf(n));
            }
            AppEvent::FileDrag(n) => self.on_file_drag(n),
            AppEvent::Favorite(n) => self.on_favorite(n),
            AppEvent::FavoritePick { .. } => self.route_to_panels(&e),
            AppEvent::MemoWorkFolderPick { .. } => self.route_to_panels(&e),
            AppEvent::Preview(n) => {
                if let Some(p) = &mut self.preview {
                    p.on_news(n, &self.dev, self.cfg.current.active_theme());
                }
            }
            AppEvent::ShowRequested => self.set_paused(false),
            AppEvent::ConfigError(e) => {
                log::debug(&format!("config.toml: {e}"));
                self.push_popup(PopupKind::Error(e.to_string()));
            }
            AppEvent::AudioDeviceChanged => {
                if let Some(a) = &mut self.audio {
                    a.rebind();
                }
            }
            AppEvent::Volume { level, muted } if self.cfg.current.popups.volume => {
                self.push_popup(PopupKind::Volume { level, muted });
            }
            AppEvent::MicMuted(m) if self.cfg.current.popups.mic => {
                self.push_popup(PopupKind::Mic(m))
            }
            AppEvent::CapsLock(on) if self.cfg.current.popups.caps_lock => {
                self.push_popup(PopupKind::Caps(on))
            }
            AppEvent::Brightness(b) if self.cfg.current.popups.brightness => {
                self.push_popup(PopupKind::Brightness(b));
            }
            AppEvent::BluetoothConnected { name, battery } if self.cfg.current.popups.bluetooth => {
                self.push_popup(PopupKind::Bluetooth { name, battery });
            }
            AppEvent::Weather { .. }
            | AppEvent::WeatherPlaces { .. }
            | AppEvent::Train { .. }
            | AppEvent::TimerTick
            | AppEvent::ReminderDue
            | AppEvent::CalendarsChanged
            | AppEvent::HolidaysUpdated
            | AppEvent::EventSoon { .. }
            | AppEvent::TaskSample(_)
            | AppEvent::TaskIcon { .. }
            | AppEvent::ClipboardChanged
            | AppEvent::ClipboardCaptured(_)
            | AppEvent::Controls(_)
            | AppEvent::AudioMeter(_)
            | AppEvent::AudioTest(_)
            | AppEvent::MemoFilesChanged { .. }
            | AppEvent::MemoScanDone { .. }
            | AppEvent::AddTodoFromMemo { .. }
            | AppEvent::AddCalendarFromMemo { .. }
            | AppEvent::TeamTodoRefresh { .. }
            | AppEvent::TeamCalendarRefresh { .. }
            | AppEvent::TeamFavoritesRefresh { .. }
            | AppEvent::TeamTodoSaved { .. }
            | AppEvent::TeamCalendarSaved { .. } => self.route_to_panels(&e),
            AppEvent::CaptureChanged | AppEvent::CaptureThumb { .. } => self.route_to_panels(&e),
            AppEvent::Volume { .. }
            | AppEvent::MicMuted(_)
            | AppEvent::CapsLock(_)
            | AppEvent::Brightness(_)
            | AppEvent::BluetoothConnected { .. } => {}
        }
    }

    /// Re-reads config.toml; on a parse error the last good config stays.
    fn reload_config(&mut self) {
        let text = read_config_text();
        if text == self.config_text {
            return;
        }
        self.config_text = text;
        let old_show_pill = self.cfg.current.island.show_pill;
        let old_team = self.cfg.current.team.clone();
        let old_train = self.cfg.current.train.clone();
        if let Err(e) = self.cfg.reload(&self.config_text) {
            self.on_event(AppEvent::ConfigError(e));
            return;
        }
        let show_pill_changed = old_show_pill != self.cfg.current.island.show_pill;
        let team_changed = old_team != self.cfg.current.team;
        self.apply_config();
        if team_changed || old_train != self.cfg.current.train {
            self.route_to_panels(&AppEvent::ConfigChanged);
        }
        if show_pill_changed {
            // ピルの表示切替では、ライブのバーも出し入れする。
            self.update_bars();
        }
        self.apply_autostart();
        crate::bridge::sync(&self.cfg.current);
    }

    fn apply_autostart(&self) {
        if let Err(e) = crate::autostart::apply(self.cfg.current.general.start_with_windows) {
            log::debug(&format!("start with windows failed: {e}"));
        }
    }

    /// The island's theme.
    fn island_theme(&self) -> crate::config::Theme {
        self.cfg.current.active_theme().clone()
    }

    fn set_island_theme(&mut self) {
        if let Err(e) = self.visual.set_theme(&self.island_theme()) {
            log::debug(&format!("theme failed: {e}"));
        }
    }

    fn apply_config(&mut self) {
        if self.tab_press.is_some() {
            self.cancel_tab_press();
        } else {
            self.tab_bar.drag = None;
        }
        let previous_language = crate::i18n::language();
        let previous_text_scale = crate::ui::painter::text_scale();
        let language = self.cfg.current.language;
        let text_scale = self.cfg.current.text_size.scale();
        crate::i18n::set_language(language);
        crate::i18n::set_clock_format(self.cfg.current.clock_format);
        crate::ui::painter::set_text_scale(text_scale);
        if settings_reread_needed(previous_language, language, previous_text_scale, text_scale) {
            // 設定画面が開いていれば、外部からの書き換えもすぐ表示へ反映する。
            crate::settings::window::reread();
        }
        self.set_island_theme();
        let desktop_theme = self.cfg.current.active_theme().clone();
        crate::sticky::set_theme(&desktop_theme);
        crate::clock::set_theme(&desktop_theme);
        crate::capture::set_theme(&desktop_theme);
        crate::calendar::feeds::set_notes(self.cfg.current.calendar.notes);
        crate::calendar::feeds::set_sync_minutes(self.cfg.current.calendar.sync_minutes);
        if crate::calendar::holidays::apply_config(&self.cfg.current.calendar, &self.tx) {
            self.route_to_panels(&AppEvent::HolidaysUpdated);
        }
        let cfg = &self.cfg.current;
        let new_order = panel_ids(cfg);
        let old_order: Vec<PanelId> = self.panels.iter().map(|p| p.id()).collect();
        if new_order != old_order {
            let active_id = old_order.get(self.active).copied();
            // 選択中のタブが設定から消えたら、新しい並びの先頭へ移す。
            let next_active = active_id
                .and_then(|id| new_order.iter().position(|p| *p == id))
                .or_else(|| {
                    first_tab(&new_order).and_then(|id| new_order.iter().position(|p| *p == id))
                })
                .unwrap_or(0);
            let next_id = new_order.get(next_active).copied();
            let active_changed = active_id != next_id;
            if active_changed && active_id.is_some() && self.size == SizeClass::Expanded {
                self.with_active(|p, ctx| p.on_close(ctx));
            }
            let old = std::mem::take(&mut self.panels);
            let clipboard_max = self.cfg.current.clipboard.max_items;
            let train = self.cfg.current.train.clone();
            self.panels = arrange_panels(&new_order, old, &self.tx, clipboard_max, &train);
            self.active = next_active;
            self.tab_bar.ensure_active = true;
            if active_changed && self.size == SizeClass::Expanded {
                self.with_active(|p, ctx| p.on_open(ctx));
            }
        }
        self.update_foreground_watch();
        self.tell_tabs();
        if self.alerts.current().is_some() {
            self.show_alert();
        }
        self.presence = self.compute_presence();
        if self.size != SizeClass::Expanded {
            self.size = self.rest_size();
        }
        self.refresh_monitor();
        self.apply_visibility();
        self.update_sources();
    }

    fn set_paused(&mut self, paused: bool) {
        self.paused = paused;
        if paused {
            self.collapse();
        }
        self.apply_visibility();
        self.refresh_rest();
    }

    /// Shows/hides the window for pause and fullscreen, and runs the poll only
    /// while the island is visible.
    fn apply_visibility(&mut self) {
        let show = !self.paused && self.presence != Presence::Hidden;
        if !show {
            self.tab_bar.hover = None;
            self.hide_tooltip();
        }
        self.update_volume_keys();
        self.sync_visual_visibility();
        self.sync_window_input();
        unsafe {
            let _ = ShowWindow(self.hwnd(), if show { SW_SHOWNOACTIVATE } else { SW_HIDE });
        }
        if show {
            self.reassert_topmost();
        }
        self.update_topmost_timer();
        self.update_polling();
        for p in self.panels.iter_mut() {
            p.on_visibility(show);
        }
    }

    fn set_polling(&mut self, on: bool) {
        if on == self.polling {
            return;
        }
        self.polling = on;
        unsafe {
            if on {
                SetTimer(Some(self.hwnd()), TIMER_POLL, POLL_MS, None);
            } else {
                let _ = KillTimer(Some(self.hwnd()), TIMER_POLL);
            }
        }
    }

    fn refresh_monitor(&mut self) {
        self.monitor_count = monitors::enumerate().len();
        if let Some(m) = choose_monitor(&self.cfg.current) {
            self.monitor = m;
        }
        if let Err(e) = self
            .resize_content()
            .and_then(|_| self.place(self.size, false))
        {
            log::debug(&format!("place failed: {e}"));
        }
        self.redraw();
        self.refresh_hover();
    }

    /// Dragged files go to the tabs there are.
    fn tell_tabs(&self) {
        let has = |id| self.panels.iter().any(|p| p.id() == id);
        crate::shelf::drop::set_tabs(has(PanelId::Shelf), has(PanelId::Tools));
        let active = self.panels.get(self.active).map(|p| p.id());
        crate::shelf::drop::set_favorites(
            has(PanelId::Favorites),
            active == Some(PanelId::Favorites),
        );
    }

    /// Puts the island back in the topmost band without activating it.
    ///
    /// The window is created topmost, but maximising another app can
    /// still leave it behind that app (notably on Windows 10), so every
    /// foreground change re-asserts the band while the island is meant
    /// to be visible.
    fn reassert_topmost(&self) {
        if !should_reassert_topmost(self.paused, self.presence, self.pill_hidden()) {
            return;
        }
        unsafe {
            let _ = SetWindowPos(
                self.hwnd(),
                Some(HWND_TOPMOST),
                0,
                0,
                0,
                0,
                SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
            );
        }
    }

    /// Arms the covered check while the island is meant to be visible.
    /// Paused, fullscreen-hidden (`hide_in_fullscreen` on) and a closed
    /// pill the user chose not to draw stay out of the way, exactly like
    /// `reassert_topmost`.
    fn update_topmost_timer(&mut self) {
        let on = should_reassert_topmost(self.paused, self.presence, self.pill_hidden());
        if on == self.topmost_timer {
            return;
        }
        self.topmost_timer = on;
        unsafe {
            if on {
                SetTimer(Some(self.hwnd()), TIMER_TOPMOST, TOPMOST_CHECK_MS, None);
            } else {
                let _ = KillTimer(Some(self.hwnd()), TIMER_TOPMOST);
            }
        }
    }

    /// The periodic look: if another window still covers the
    /// island, re-evaluate presence and put the island back on top.
    /// This is the backstop for a fullscreen app that raised itself
    /// after the last foreground/show/reorder event we saw.
    fn on_topmost_check(&mut self) {
        if !should_reassert_topmost(self.paused, self.presence, self.pill_hidden()) {
            self.update_topmost_timer();
            return;
        }
        if foreground::island_covered(self.hwnd(), self.target_rect) {
            self.on_foreground();
        }
    }

    /// Foreground hooks always run: besides fullscreen/dodge presence,
    /// they are what puts the island back on top after another app is
    /// maximised or brought to the front.
    fn update_foreground_watch(&self) {
        foreground::start(self.hwnd());
    }

    fn compute_presence(&self) -> Presence {
        let cfg = &self.cfg.current.island;
        let screen = self.monitor.rect;
        let (fullscreen, maximized) =
            foreground::screen_state(&foreground::app_windows(screen), screen);
        presence(fullscreen, maximized, cfg)
    }

    fn on_foreground(&mut self) {
        if let Some(window) = &self.alert_window {
            window.reassert_topmost();
        }
        let new = self.compute_presence();
        if new == self.presence {
            // Presence did not change, but the window that just came to
            // the front may still have covered the island.
            self.reassert_topmost();
            return;
        }
        let was_hidden = self.presence == Presence::Hidden;
        self.presence = new;
        if new == Presence::Hidden {
            self.collapse();
        } else if self.size != SizeClass::Expanded {
            let _ = self.visual.fade_content(0.0, FADE_OUT_MS, 0);
            // Coming back from hidden: jump, don't animate from a stale shape.
            if let Err(e) = self.place(self.rest_size(), !was_hidden) {
                log::debug(&format!("presence place failed: {e}"));
            }
            if was_hidden {
                self.redraw();
                let _ = self.visual.set_content_opacity(1.0);
            }
        }
        let _ = self.visual.set_bars(None);
        self.apply_visibility();
    }

    /// Cursor poll: hover dwell opens the island; follows the cursor across
    /// monitors while closed; collapses if the cursor left without a leave event.
    fn on_poll(&mut self) {
        let mut pt = POINT::default();
        if unsafe { GetCursorPos(&mut pt) }.is_err() {
            return;
        }
        if self.dragging.is_some()
            || self.pressed_in
            || self.pill_drag.is_some()
            || self.tab_press.is_some()
            || self.resize_drag.is_some()
        {
            return;
        }
        let pill_hidden = self.pill_hidden();
        let inside = !pill_hidden && self.hot_zone().contains(pt.x, pt.y);
        let now = unsafe { GetTickCount64() };
        let delay = self.cfg.current.island.hover_delay_ms;
        if self.size == SizeClass::Expanded {
            self.dwell.update(inside, now, delay);
            if self.window_rect.contains(pt.x, pt.y) {
                self.leave.entered();
            }
            if inside {
                self.held_until = None;
            }
            // A file drop keeps its own wait for the pointer; every other
            // opening stays open until the pointer has been inside.
            let may_close = self.leave.closes_on_leave() || self.held_until.is_some();
            if self.drag_holds_open() {
                // Aiming a file at the shelf (or just overshot it with
                // the button still down): no countdown may run.
                self.cancel_collapse();
            } else if may_close
                && !inside
                && !self.collapse_pending
                && !held_open(self.held_until, now)
                && !self.panels[self.active].holds_open()
            {
                self.schedule_collapse();
            }
            return;
        }
        let hover_open = self.cfg.current.island.open_on_hover;
        if hover_open && !pill_hidden && self.dwell.update(inside, now, delay) {
            self.expand();
            return;
        }
        if !hover_open || pill_hidden {
            // 隠れている間やホバーで開かない設定では滞留状態を残さない。
            let _ = self.dwell.update(false, now, delay);
        }
        if !self.waiting.is_empty() {
            self.show_waiting();
            self.update_polling();
        }
        let follow = self.cfg.current.general.follow == FollowMode::Follow;
        if follow && self.monitor_count > 1 && !inside {
            if let Some(m) = monitors::cursor_monitor() {
                if m.id != self.monitor.id {
                    self.refresh_monitor();
                    self.on_foreground();
                }
            }
        }
    }

    /// A drag is in progress, in or out: auto-close must not take the
    /// drop target (or the shelf being dragged from) away mid-aim.
    fn drag_holds_open(&mut self) -> bool {
        if !mouse_button_down() {
            self.file_drag.button_up();
        }
        self.file_drag.holds(Self::now_ms(), mouse_button_down())
            || crate::clipboard::dragout::running()
    }

    fn cancel_collapse(&mut self) {
        self.collapse_pending = false;
        unsafe {
            let _ = KillTimer(Some(self.hwnd()), TIMER_COLLAPSE);
        }
    }

    /// A file drag from another app entered, left or dropped here.
    fn on_file_drag(&mut self, n: DragNews) {
        match n {
            DragNews::Entered => {
                self.file_drag.entered(Self::now_ms());
                // Whatever leave was already counting down, the pointer
                // is aiming at the island now.
                self.cancel_collapse();
            }
            DragNews::Left => self.file_drag.left(Self::now_ms()),
            DragNews::Dropped => self.file_drag.dropped(),
        }
    }

    fn schedule_collapse(&mut self) {
        if self.resize_drag.is_some() || self.drag_holds_open() {
            return;
        }
        self.collapse_pending = true;
        let delay = self.cfg.current.island.collapse_delay_ms;
        unsafe {
            SetTimer(Some(self.hwnd()), TIMER_COLLAPSE, delay, None);
        }
    }

    fn open_settings(&self) {
        crate::settings::window::open(&self.dev);
    }

    /// Automatic update checks: always once at startup (the settings
    /// switch says "at startup", so a restart must not be silenced by
    /// yesterday's check), then again every interval while the app
    /// keeps running. A release published minutes after a check is
    /// otherwise not offered for a whole interval. Silent on failure.
    fn schedule_startup_update_check(&mut self) {
        let cfg = &self.cfg.current.update;
        if !cfg.check_on_startup {
            return;
        }
        let hours = cfg.interval_hours().clamp(1, 24 * 7);
        unsafe {
            SetTimer(
                Some(self.hwnd()),
                TIMER_UPDATE,
                hours * 3600 * 1000,
                None,
            );
        }
        self.start_update_check();
    }

    fn start_update_check(&mut self) {
        if self.update_checking || self.update_busy || self.update_prompt.is_some() {
            return;
        }
        self.update_checking = true;
        let tx = self.tx.clone();
        crate::net::spawn("update-check", move || {
            let outcome = crate::update::check_latest();
            tx.send(AppEvent::UpdateChecked {
                manual: false,
                outcome,
            });
        });
    }

    fn on_update_checked(&mut self, manual: bool, outcome: crate::update::CheckOutcome) {
        use crate::update::CheckOutcome;
        self.update_checking = false;
        match outcome {
            CheckOutcome::Failed => {
                // Automatic checks fail silently (offline, proxy sign-in,
                // rate limit); manual checks report in Settings itself.
                log::debug("update check failed");
            }
            CheckOutcome::UpToDate { .. } => self.record_update_check(),
            CheckOutcome::Available(release) => {
                self.record_update_check();
                if !crate::update::should_notify(
                    &release,
                    &self.cfg.current.update.skipped_version,
                    manual,
                ) {
                    return;
                }
                self.update_prompt = Some(*release);
                if self.size != SizeClass::Expanded {
                    self.expand();
                }
                self.redraw();
            }
        }
    }

    fn record_update_check(&mut self) {
        let now = unix_now().to_string();
        if let Err(e) = crate::settings::edit::save_key(
            "update",
            "last_check_utc",
            &crate::settings::edit::toml_string(&now),
        ) {
            log::debug(&format!("update check time was not saved: {e}"));
        }
    }

    fn on_update_action(&mut self, action: UpdateAction) {
        let Some(release) = self.update_prompt.clone() else {
            return;
        };
        match action {
            UpdateAction::Block => {}
            UpdateAction::ReleaseNotes => open_url(&release.html_url),
            UpdateAction::Later => {
                self.update_prompt = None;
                self.redraw();
            }
            UpdateAction::Skip => {
                let version = release.version.to_string();
                if let Err(e) = crate::settings::edit::save_key(
                    "update",
                    "skipped_version",
                    &crate::settings::edit::toml_string(&version),
                ) {
                    log::debug(&format!("skipped update version was not saved: {e}"));
                }
                self.update_prompt = None;
                self.redraw();
            }
            UpdateAction::Install => self.start_update_install(release),
        }
    }

    /// Approved: verify the install folder is writable, close the pocket
    /// through the normal path (panels save on close), then download and
    /// verify off the UI thread. The exe is replaced only after that.
    fn start_update_install(&mut self, release: crate::update::ReleaseInfo) {
        if self.update_busy {
            return;
        }
        if crate::update::can_write_to_install_dir().is_err() {
            self.push_popup(PopupKind::Note {
                glyph: '\u{E783}',
                title: i18n::text(key::UPDATE_CHECK_NOW).to_string(),
                detail: i18n::text(key::UPDATE_NOT_WRITABLE).to_string(),
            });
            open_url(&release.html_url);
            return;
        }
        // Explicitly choosing update clears any skipped version.
        if !self.cfg.current.update.skipped_version.is_empty() {
            let _ = crate::settings::edit::save_key(
                "update",
                "skipped_version",
                &crate::settings::edit::toml_string(""),
            );
        }
        self.update_busy = true;
        self.update_prompt = None;
        self.collapse();
        self.push_popup(PopupKind::Note {
            glyph: '\u{E895}',
            title: i18n::text(key::UPDATE_CHECK_NOW).to_string(),
            detail: i18n::fill(
                key::UPDATE_DOWNLOADING,
                &[("version", &release.version.to_string())],
            ),
        });
        let tx = self.tx.clone();
        crate::net::spawn("update-download", move || {
            let dir = crate::config::cache_dir().join("updates");
            let _ = std::fs::create_dir_all(&dir);
            let target = dir.join(format!("ScrollPocket2_{}.exe", release.version));
            let result = crate::update::download_and_verify(&release, &target).map(|()| target);
            tx.send(AppEvent::UpdateDownloaded {
                release: Box::new(release),
                result,
            });
        });
    }

    fn on_update_downloaded(
        &mut self,
        release: crate::update::ReleaseInfo,
        result: std::result::Result<std::path::PathBuf, String>,
    ) {
        self.update_busy = false;
        match result {
            Ok(path) => match crate::update::start_replace_and_relaunch(&path) {
                Ok(()) => self.quit(),
                Err(reason) => self.update_failed(&release, &reason),
            },
            Err(reason) => self.update_failed(&release, &reason),
        }
    }

    fn update_failed(&mut self, release: &crate::update::ReleaseInfo, reason: &str) {
        log::debug(&format!("update to {} failed: {reason}", release.version));
        self.push_popup(PopupKind::Note {
            glyph: '\u{E783}',
            title: i18n::text(key::UPDATE_CHECK_NOW).to_string(),
            detail: i18n::fill(key::UPDATE_FAILED, &[("reason", reason)]),
        });
    }

    fn run_tray(&mut self, cmd: TrayCommand) {
        match cmd {
            TrayCommand::OpenSettings => self.open_settings(),
            TrayCommand::TogglePause => self.set_paused(!self.paused),
            TrayCommand::Restart => unsafe {
                // Release the single-instance mutex so the new copy can start.
                let _ = CloseHandle(self.mutex);
                self.mutex = HANDLE::default();
                if let Ok(exe) = std::env::current_exe() {
                    let _ = std::process::Command::new(exe).spawn();
                }
                self.quit();
            },
            TrayCommand::Quit => self.quit(),
        }
    }

    /// Not at once: destroying the window frees what is running here.
    /// The icon and the island go away first, so quitting looks done even
    /// when a save on the way out (a team share, a hook thread) is slow;
    /// a watchdog ends the process if the orderly path has not finished
    /// within the grace period, so it never lingers as a zombie.
    fn quit(&self) {
        // Drop remote-desktop credentials before the wait threads are torn
        // down with the process. A late delete from those threads is harmless.
        crate::favorites::launch::delete_pending_credentials();
        // Stop the bridge so its discovery file does not outlive us.
        let mut off = self.cfg.current.clone();
        off.bridge.enabled = false;
        crate::bridge::sync(&off);
        self.tray.remove();
        unsafe {
            let _ = ShowWindow(self.hwnd(), SW_HIDE);
        }
        arm_quit_watchdog();
        unsafe {
            if PostMessageW(Some(self.hwnd()), WM_APP_QUIT, WPARAM(0), LPARAM(0)).is_err() {
                // The window is already gone: end the message loop directly.
                PostQuitMessage(0);
            }
        }
    }

    /// The tray icon's menu, at the cursor.
    fn show_app_menu(&mut self) {
        if let Some(cmd) =
            self.tray
                .show_menu(&self.dev, self.cfg.current.active_theme(), self.paused)
        {
            self.run_tray(cmd);
        }
    }

    fn track_leave(&mut self) {
        if self.tracking_leave {
            return;
        }
        let mut tme = TRACKMOUSEEVENT {
            cbSize: size_of::<TRACKMOUSEEVENT>() as u32,
            dwFlags: TME_LEAVE,
            hwndTrack: self.hwnd(),
            dwHoverTime: 0,
        };
        self.tracking_leave = unsafe { TrackMouseEvent(&mut tme).is_ok() };
    }
    /// Arms auto-close once the pointer has been inside the open island's
    /// window. Called for every mouse move, so a pointer that reaches the
    /// island is armed before it can leave again.
    fn note_pointer_inside(&mut self, lparam: LPARAM) {
        if self.size != SizeClass::Expanded || self.leave.closes_on_leave() {
            return;
        }
        let (x, y) = self.screen_px(lparam);
        if self.window_rect.contains(x, y) {
            self.leave.entered();
        }
    }

    /// The area that counts as "on the island" right now.
    fn hot_zone(&self) -> RectI {
        if self.size == SizeClass::Expanded {
            hover_zone(self.target_rect, self.monitor.rect.top)
        } else {
            self.target_rect
        }
    }

    fn cursor_inside(&self) -> bool {
        // ピルを隠している間は、見えない場所へポインターが来ても開かない。
        if self.pill_hidden() {
            return false;
        }
        let mut pt = POINT::default();
        unsafe { GetCursorPos(&mut pt).is_ok() && self.hot_zone().contains(pt.x, pt.y) }
    }

    /// Returns `Some` when the message was fully handled.
    pub fn handle_message(&mut self, msg: u32, wparam: WPARAM, lparam: LPARAM) -> Option<LRESULT> {
        if msg == WM_MOUSEMOVE {
            self.note_pointer_inside(lparam);
            self.move_tooltip();
        }
        match msg {
            WM_APP_EVENT => {
                while let Ok(e) = self.rx.try_recv() {
                    self.on_event(e);
                }
                Some(LRESULT(0))
            }
            WM_SETTINGCHANGE => {
                // Transparency effects switched on/off: glass or dense tint.
                self.set_island_theme();
                None
            }
            WM_APP_SHOW => {
                self.set_paused(false);
                if wparam.0 == 1 {
                    self.open_settings();
                }
                Some(LRESULT(0))
            }
            WM_APP_ANIM_DONE => {
                self.finish_shrink();
                Some(LRESULT(0))
            }
            WM_APP_FOREGROUND => {
                // Once more in a moment: some change after they have said so.
                // Arming it on every event also gives a throttled drag its
                // final look once the window stops moving.
                unsafe {
                    SetTimer(Some(self.hwnd()), TIMER_SETTLE, SETTLE_MS, None);
                }
                if self.foreground_throttle.allows(Self::now_ms(), wparam.0 == 1) {
                    self.on_foreground();
                }
                Some(LRESULT(0))
            }
            WM_SETCURSOR => {
                if self.resize_drag.is_some()
                    || (self.size == SizeClass::Expanded && self.cursor_over_resize_grip())
                {
                    self.set_resize_cursor();
                    return Some(LRESULT(1));
                }
                if self.size == SizeClass::Expanded
                    && self.panels[self.active].wants_vertical_resize_cursor()
                {
                    self.set_vertical_resize_cursor();
                    return Some(LRESULT(1));
                }
                if self.size == SizeClass::Expanded {
                    let kind = match self.cursor_pos() {
                        Some(at) => {
                            let (x, y) =
                                screen_to_island_dip(at, self.target_rect, self.monitor.scale);
                            match hit_test(&self.hits, x, y) {
                                Some(hit) => cursor::for_action(&hit.action),
                                None => self.panels[self.active]
                                    .cursor_at(x, y)
                                    .unwrap_or(CursorKind::Arrow),
                            }
                        }
                        None => CursorKind::Arrow,
                    };
                    kind.apply();
                    return Some(LRESULT(1));
                }
                if self.closed_pill_interactive() {
                    let kind = match self.cursor_pos() {
                        Some(at) if self.target_rect.contains(at.0, at.1) => CursorKind::Hand,
                        _ => CursorKind::Arrow,
                    };
                    kind.apply();
                    return Some(LRESULT(1));
                }
                None
            }
            WM_LBUTTONDOWN => {
                self.tooltip_hold = true;
                self.hide_tooltip();
                self.swallow_tab_click = false;
                self.begin_pill_drag(lparam);
                if self.begin_resize(lparam) {
                    return Some(LRESULT(0));
                }
                let (x, y) = self.dip_from_lparam(lparam);
                self.begin_tab_press(x, y);
                if let Some(h) = hit_test(&self.hits, x, y).filter(|h| h.drag).cloned() {
                    unsafe {
                        SetCapture(self.hwnd());
                    }
                    self.dragging = Some((h.rect, h.action.clone()));
                    self.drag_to(x, false);
                }
                self.press = hit_test(&self.hits, x, y)
                    .and_then(|h| drag_out(&h.action))
                    .map(|a| (x, y, a));
                if self.tab_press.is_none()
                    && self.dragging.is_none()
                    && self.size == SizeClass::Expanded
                    && self.with_active(|p, ctx| p.on_press(x, y, ctx))
                {
                    unsafe {
                        SetCapture(self.hwnd());
                    }
                    self.pressed_in = true;
                    self.redraw();
                }
                Some(LRESULT(0))
            }
            WM_CLIPBOARDUPDATE => {
                unsafe {
                    SetTimer(Some(self.hwnd()), TIMER_CLIP, CLIP_SETTLE_MS, None);
                }
                Some(LRESULT(0))
            }
            WM_TIMER if wparam.0 == TIMER_IDLE => {
                // The next minute (redrawing sets the timer again).
                self.redraw();
                Some(LRESULT(0))
            }
            WM_TIMER if wparam.0 == TIMER_SETTLE => {
                unsafe {
                    let _ = KillTimer(Some(self.hwnd()), TIMER_SETTLE);
                }
                self.on_foreground();
                Some(LRESULT(0))
            }
            WM_TIMER if wparam.0 == TIMER_TOPMOST => {
                self.on_topmost_check();
                Some(LRESULT(0))
            }
            WM_TIMER if wparam.0 == TIMER_CLIP => {
                unsafe {
                    let _ = KillTimer(Some(self.hwnd()), TIMER_CLIP);
                }
                self.route_to_panels(&AppEvent::ClipboardChanged);
                Some(LRESULT(0))
            }
            WM_TIMER if wparam.0 == crate::sticky::SAVE_TIMER_ID => {
                crate::sticky::flush_saves();
                Some(LRESULT(0))
            }
            WM_IME_STARTCOMPOSITION => {
                self.ime_composing = true;
                self.place_ime();
                None
            }
            WM_IME_ENDCOMPOSITION => {
                self.ime_composing = false;
                None
            }
            WM_IME_COMPOSITION => {
                self.place_ime();
                if self.size == SizeClass::Expanded {
                    self.redraw();
                }
                None
            }
            WM_CHAR if self.size == SizeClass::Expanded => {
                let c = joined_char(&mut self.half_char, wparam.0 as u16);
                if c.is_some_and(|c| self.with_active(|p, ctx| p.on_char(c, ctx))) {
                    self.redraw();
                }
                Some(LRESULT(0))
            }
            WM_APP_PREVIEW => {
                if let (Some(p), Some(s)) = (&mut self.preview, Signal::from_id(wparam.0)) {
                    p.on_signal(s, lparam, &self.dev, self.cfg.current.active_theme());
                }
                Some(LRESULT(0))
            }
            WM_CLOSE => {
                // Alt+F4 while typing in the island.
                self.collapse();
                Some(LRESULT(0))
            }
            WM_TIMER if wparam.0 == TIMER_PREVIEW => {
                if let Some(p) = &mut self.preview {
                    p.on_timer();
                }
                Some(LRESULT(0))
            }
            WM_HOTKEY => {
                if let Some(job) = Job::from_id(wparam.0) {
                    self.run_shortcut(job);
                }
                Some(LRESULT(0))
            }
            WM_KEYDOWN if self.size == SizeClass::Expanded => {
                if self.ime_composing {
                    return Some(LRESULT(0));
                }
                let key = VIRTUAL_KEY(wparam.0 as u16);
                // タブ切替は設定後の並びだけで行い、タブ内のキー操作より先に扱う。
                let ctrl = key_down(VK_CONTROL);
                let step = if ctrl && key == VK_TAB {
                    Some(!key_down(VK_SHIFT))
                } else {
                    None
                };
                if key == VK_ESCAPE && (self.tab_press.is_some() || self.tab_bar.drag.is_some()) {
                    self.cancel_tab_press();
                } else if let Some(forward) = step {
                    self.switch_tab(forward);
                } else if self.with_active(|p, ctx| p.on_key(key, ctx)) {
                    self.redraw();
                }
                Some(LRESULT(0))
            }
            // Alt let go after Alt+Space: no menu to go into.
            WM_SYSKEYUP | WM_SYSCHAR if self.size == SizeClass::Expanded => Some(LRESULT(0)),
            WM_MOUSEWHEEL if self.size == SizeClass::Expanded => {
                if self.resize_drag.is_some() {
                    return Some(LRESULT(0));
                }
                let delta = ((wparam.0 >> 16) & 0xFFFF) as i16 as i32;
                let (sx, sy) = (
                    (lparam.0 & 0xFFFF) as i16 as i32,
                    ((lparam.0 >> 16) & 0xFFFF) as i16 as i32,
                );
                // The hook opens and closes on the top edge; the same wheel
                // must not reach the tabs or the tab bar.
                if crate::window::mousehook::at_top_edge(sy, self.monitor.rect.top) {
                    return Some(LRESULT(0));
                }
                let s = self.monitor.scale;
                let (x, y) = (
                    (sx - self.target_rect.left) as f32 / s,
                    (sy - self.target_rect.top) as f32 / s,
                );
                if y >= 0.0 && y < crate::ui::tabs::TAB_ROW_HEIGHT && self.tab_bar.max > 0.0 {
                    self.tab_bar.offset = (self.tab_bar.offset - delta as f32 / 120.0 * 72.0)
                        .clamp(0.0, self.tab_bar.max);
                    self.redraw();
                    return Some(LRESULT(0));
                }
                let hover_changed = self.with_active(|p, ctx| p.on_hover(x, y, ctx));
                let wheel_changed = self.panels[self.active].on_wheel(delta);
                if hover_changed || wheel_changed {
                    self.redraw();
                }
                Some(LRESULT(0))
            }
            WM_MOUSEMOVE if self.resize_drag.is_some() => {
                self.drag_resize_to(lparam);
                self.set_resize_cursor();
                Some(LRESULT(0))
            }
            WM_MOUSEMOVE if self.pill_drag.is_some() => {
                let (x, _) = self.screen_px(lparam);
                self.drag_pill_to(x);
                Some(LRESULT(0))
            }
            WM_MOUSEMOVE if self.tab_press.is_some() => {
                let (x, y) = self.dip_from_lparam(lparam);
                let Some(press) = self.tab_press else {
                    return Some(LRESULT(0));
                };
                if press.cancelled {
                    return Some(LRESULT(0));
                }
                if !press.dragging {
                    if (x - press.start_x).hypot(y - press.start_y) < DRAG_START_DIP {
                        return Some(LRESULT(0));
                    }
                    self.start_tab_drag(x, y);
                } else {
                    self.drag_tab_to(x, y);
                }
                Some(LRESULT(0))
            }
            WM_MOUSEMOVE if self.press.is_some() && !self.pressed_in => {
                let (x, y) = self.dip_from_lparam(lparam);
                if let Some((_, _, a)) = self
                    .press
                    .take_if(|(px, py, _)| (x - *px).hypot(y - *py) >= DRAG_START_DIP)
                {
                    self.panel_action(&a);
                }
                Some(LRESULT(0))
            }
            // Taken away (another window came up): no button-up follows.
            WM_CAPTURECHANGED => {
                if let Some(drag) = self.resize_drag.take() {
                    self.save_open_size(drag);
                }
                self.pressed_in = false;
                if let Some(drag) = self.pill_drag.take().filter(|d| d.moved) {
                    self.save_pill_position(drag.position);
                }
                let had_tab_press = self.tab_press.take().is_some();
                let had_tab_drag = self.tab_bar.drag.take().is_some();
                if had_tab_press || had_tab_drag {
                    self.swallow_tab_click = true;
                    self.redraw();
                }
                None
            }
            WM_MOUSEMOVE if self.pressed_in => {
                let (x, y) = self.dip_from_lparam(lparam);
                self.panels[self.active].on_press_move(x, y);
                self.redraw();
                Some(LRESULT(0))
            }
            WM_MOUSEMOVE if self.dragging.is_some() => {
                let (x, _) = self.dip_from_lparam(lparam);
                self.drag_to(x, false);
                Some(LRESULT(0))
            }
            WM_MOUSEMOVE => {
                self.collapse_pending = false;
                unsafe {
                    let _ = KillTimer(Some(self.hwnd()), TIMER_COLLAPSE);
                }
                self.track_leave();
                let (x, y) = self.dip_from_lparam(lparam);
                let hover = hit_test(&self.hits, x, y).and_then(|h| match &h.action {
                    Action::SelectTab(id) => Some(StripHover::Tab(*id)),
                    Action::ScrollTabs(dir) => Some(StripHover::Scroll(*dir)),
                    Action::OpenSettings => Some(StripHover::Settings),
                    _ => None,
                });
                let button_down = key_down(VK_LBUTTON) || key_down(VK_RBUTTON);
                let resume = self.tooltip_hold && !button_down;
                if resume {
                    self.tooltip_hold = false;
                }
                let mut redraw = self.with_active(|p, ctx| p.on_hover(x, y, ctx));
                if hover != self.tab_bar.hover {
                    self.tab_bar.hover = hover;
                    redraw = true;
                }
                if redraw || resume {
                    self.redraw();
                }
                Some(LRESULT(0))
            }
            WM_MOUSELEAVE => {
                self.tooltip_hold = false;
                self.tracking_leave = false;
                let hover_changed = self.tab_bar.hover.take().is_some();
                let panel_changed = self.panels[self.active].on_leave();
                if panel_changed || hover_changed {
                    self.redraw();
                }
                if self.size == SizeClass::Expanded && self.leave.closes_on_leave() {
                    self.schedule_collapse();
                }
                Some(LRESULT(0))
            }
            WM_TIMER if wparam.0 == TIMER_COLLAPSE => {
                unsafe {
                    let _ = KillTimer(Some(self.hwnd()), TIMER_COLLAPSE);
                }
                self.collapse_pending = false;
                if self.resize_drag.is_none()
                    && !self.drag_holds_open()
                    && !self.cursor_inside()
                    && !self.panels[self.active].holds_open()
                {
                    self.collapse();
                }
                Some(LRESULT(0))
            }
            WM_TIMER if wparam.0 == TIMER_POLL => {
                self.on_poll();
                Some(LRESULT(0))
            }
            WM_TIMER if wparam.0 == TIMER_POPUP => {
                self.show_current_popup();
                Some(LRESULT(0))
            }
            WM_INPUT => {
                if let Some(on) = sources::caps_lock_from_raw_input(lparam) {
                    self.on_event(AppEvent::CapsLock(on));
                }
                // DefWindowProc must still run for WM_INPUT cleanup.
                None
            }
            WM_POWERBROADCAST => {
                if let Some(b) = sources::brightness_from_broadcast(wparam, lparam) {
                    if self.brightness_primed {
                        self.on_event(AppEvent::Brightness(b));
                    }
                    self.brightness_primed = true;
                }
                Some(LRESULT(1))
            }
            WM_LBUTTONUP => {
                if self.finish_resize() {
                    return Some(LRESULT(0));
                }
                if self.finish_pill_drag() {
                    return Some(LRESULT(0));
                }
                if self.finish_tab_press(lparam) {
                    return Some(LRESULT(0));
                }
                if std::mem::take(&mut self.swallow_tab_click) {
                    return Some(LRESULT(0));
                }
                if self.click_opens_pill() {
                    self.expand();
                    return Some(LRESULT(0));
                }
                if self.dragging.is_some() {
                    unsafe {
                        let _ = ReleaseCapture();
                    }
                    let (x, _) = self.dip_from_lparam(lparam);
                    self.drag_to(x, true);
                    self.dragging = None;
                    return Some(LRESULT(0));
                }
                self.press = None;
                if std::mem::take(&mut self.pressed_in) {
                    unsafe {
                        let _ = ReleaseCapture();
                    }
                    let (x, y) = self.dip_from_lparam(lparam);
                    if self.with_active(|p, ctx| p.on_press_end(x, y, ctx)) {
                        self.redraw();
                    }
                    return Some(LRESULT(0));
                }
                let (x, y) = self.island_px(lparam);
                self.on_click(x, y);
                Some(LRESULT(0))
            }
            WM_TIMER if wparam.0 == TIMER_BACKGROUND => {
                self.route_to_panels(&AppEvent::TimerTick);
                // A panel sleeping until its moment is near now asks for
                // a shorter interval; nothing else may redraw to notice.
                self.update_background_tick();
                Some(LRESULT(0))
            }
            WM_TIMER if wparam.0 == TIMER_CLOCK => {
                crate::clock::tick();
                Some(LRESULT(0))
            }
            WM_TIMER if wparam.0 == TIMER_UPDATE => {
                if self.cfg.current.update.check_on_startup {
                    self.start_update_check();
                }
                Some(LRESULT(0))
            }
            WM_TIMER if wparam.0 == TIMER_OSD => {
                unsafe {
                    let _ = KillTimer(Some(self.hwnd()), TIMER_OSD);
                }
                popup::osd::expire();
                Some(LRESULT(0))
            }
            WM_APP_STICKY => {
                crate::sticky::on_window_message(wparam.0, lparam.0 as isize);
                Some(LRESULT(0))
            }
            WM_APP_CLOCK => {
                crate::clock::on_window_message(wparam.0, lparam.0 as isize);
                self.update_tick();
                Some(LRESULT(0))
            }
            WM_APP_ALERT => {
                match wparam.0 {
                    10 | 11 => self.on_alert_mouse(wparam.0, lparam),
                    raw => {
                        if let Some(action) = AlertAction::from_raw(raw) {
                            self.on_alert_action(action);
                        }
                    }
                }
                Some(LRESULT(0))
            }
            WM_TIMER if wparam.0 == TIMER_ALERT => {
                self.alerts.promote_due(Self::now_ms());
                self.show_alert();
                Some(LRESULT(0))
            }
            WM_APP_CAPTURE => {
                crate::capture::on_window_message(wparam.0, lparam.0 as isize);
                self.route_to_panels(&AppEvent::CaptureChanged);
                Some(LRESULT(0))
            }
            WM_TIMER if wparam.0 == TIMER_TICK => {
                if self.size == SizeClass::Expanded {
                    self.redraw();
                }
                Some(LRESULT(0))
            }
            WM_RBUTTONUP if self.size == SizeClass::Expanded => {
                self.tooltip_hold = true;
                self.hide_tooltip();
                let (x, y) = self.dip_from_lparam(lparam);
                if self.with_active(|p, ctx| p.on_context_menu(x, y, ctx)) {
                    self.redraw();
                }
                Some(LRESULT(0))
            }
            WM_APP_TRAY => {
                let mouse = (lparam.0 as u32) & 0xFFFF;
                if mouse == WM_RBUTTONUP || mouse == WM_LBUTTONUP {
                    self.show_app_menu();
                }
                Some(LRESULT(0))
            }
            WM_DISPLAYCHANGE | WM_DPICHANGED => {
                self.refresh_monitor();
                self.on_foreground();
                Some(LRESULT(0))
            }
            m if m == self.shell_restart && m != 0 => {
                self.tray.readd();
                // Only re-hook Explorer if a level popup is still up.
                popup::osd::shell_restarted();
                Some(LRESULT(0))
            }
            _ => None,
        }
    }
}

/// How long the orderly quit (panel saves, hook threads joining) may
/// take before the process is ended anyway. Saves normally finish in
/// milliseconds; the conversion stop already waits up to 3 s of this.
const QUIT_GRACE: std::time::Duration = std::time::Duration::from_secs(5);

/// Ends the process if quitting has not finished within [`QUIT_GRACE`]:
/// a save stuck on a network share or a hook thread that never answers
/// must not leave a zombie behind. Armed once; a normal quit exits long
/// before this fires.
fn arm_quit_watchdog() {
    use std::sync::atomic::{AtomicBool, Ordering};
    static ARMED: AtomicBool = AtomicBool::new(false);
    if ARMED.swap(true, Ordering::Relaxed) {
        return;
    }
    let _ = std::thread::Builder::new()
        .name("quit-watchdog".into())
        .spawn(|| {
            std::thread::sleep(QUIT_GRACE);
            log::debug("quit did not finish in time; ending the process");
            std::process::exit(0);
        });
}

impl Drop for App {
    fn drop(&mut self) {
        crate::sticky::shutdown();
        crate::clock::shutdown();
        crate::capture::shutdown();
        tools::convert::end();
        foreground::stop();
        popup::osd::stop();
        if let Some(h) = self.brightness.take() {
            sources::unregister_brightness(h);
        }
        if !self.mutex.is_invalid() {
            unsafe {
                let _ = CloseHandle(self.mutex);
            }
        }
    }
}

fn choose_monitor(cfg: &Config) -> Option<MonitorInfo> {
    let list = monitors::enumerate();
    let cursor = monitors::cursor_monitor().map(|m| m.id);
    monitors::pick_monitor(
        cfg.general.follow,
        cfg.general.fixed_monitor.as_deref(),
        cursor.as_deref(),
        &list,
    )
    .cloned()
}

/// Opens config.toml in the default editor, creating an empty one if missing.
fn open_settings_file() {
    let path = config::config_path();
    if !path.exists() {
        let _ = std::fs::write(
            &path,
            "# ScrollPocket2 settings. Empty = all defaults. See README for every option.\n",
        );
    }
    unsafe {
        ShellExecuteW(
            None,
            w!("open"),
            &HSTRING::from(path.as_os_str()),
            None,
            None,
            SW_SHOWNORMAL,
        );
    }
}

fn unix_now() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

fn open_url(url: &str) {
    if !url.starts_with("https://github.com/Samek86/ScrollPocket2/releases/") {
        return;
    }
    unsafe {
        ShellExecuteW(
            None,
            w!("open"),
            &HSTRING::from(url),
            None,
            None,
            SW_SHOWNORMAL,
        );
    }
}

/// Loads config at startup; on error returns defaults plus the error.
pub fn load_startup_config() -> (Config, Option<config::ConfigError>) {
    match config::parse(&read_config_text()) {
        Ok(c) => (c, None),
        Err(e) => (Config::default(), Some(e)),
    }
}

/// How long the island opened by a file drop waits for the pointer.
const DROP_HOLD_MS: u64 = 5_000;

/// Whether an island opened by a file drop is still waiting for the pointer.
fn held_open(until: Option<u64>, now: u64) -> bool {
    until.is_some_and(|t| now < t)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::{Language, Rgba, TextSize};

    #[test]
    fn location_changes_are_coalesced_but_foreground_changes_are_not() {
        let mut throttle = ForegroundThrottle::default();
        let start = 10_000;
        assert!(throttle.allows(start, false), "the first look runs");
        assert!(!throttle.allows(start + FG_LOCATION_MIN_MS - 1, false), "a drag burst is coalesced");
        assert!(throttle.allows(start + FG_LOCATION_MIN_MS, false), "then it may look again");
        assert!(!throttle.allows(start + FG_LOCATION_MIN_MS + 1, false));
        assert!(throttle.allows(start + FG_LOCATION_MIN_MS + 1, true), "foreground changes look at once");
        assert!(!throttle.allows(start + FG_LOCATION_MIN_MS + 2, false), "and restart the window");
    }

    #[test]
    fn the_cursor_poll_runs_only_when_something_reads_the_cursor() {
        // Closed, hover-open off, one monitor: the idle default sleeps.
        assert!(!poll_needed(true, false, false, false, false, false));
        // Each real reader turns it on.
        assert!(poll_needed(true, true, false, false, false, false), "open leave watch");
        assert!(poll_needed(true, false, true, false, false, false), "hover-open");
        assert!(!poll_needed(true, false, true, true, false, false), "hidden pill cannot hover");
        assert!(poll_needed(true, false, false, true, true, false), "monitor follow");
        assert!(poll_needed(true, false, false, false, false, true), "waiting popup");
        // Paused or fullscreen-hidden never polls.
        assert!(!poll_needed(false, true, true, false, true, true));
    }

    #[test]
    fn settings_rereads_when_language_or_text_size_changes() {
        let normal = TextSize::Normal.scale();
        let large = TextSize::Large.scale();
        assert!(!settings_reread_needed(Language::Ja, Language::Ja, normal, normal));
        assert!(settings_reread_needed(Language::Ja, Language::En, normal, normal));
        assert!(settings_reread_needed(Language::Ja, Language::Ja, normal, large));
        assert!(settings_reread_needed(Language::Ja, Language::En, normal, large));
    }

    #[test]
    fn a_file_drop_keeps_the_island_open_for_the_pointer() {
        assert!(held_open(Some(6_000), 1_000));
        assert!(!held_open(Some(6_000), 6_000));
        assert!(!held_open(None, 1_000));
    }

    #[test]
    fn a_wheel_toggle_is_ignored_during_the_quiet_period() {
        let mut wheel = WheelLatch::default();
        let start = 10_000;
        assert!(wheel.allows(start));

        wheel.start(start);

        let mut at_start = wheel;
        assert!(!at_start.allows(start));
        let mut just_before = wheel;
        assert!(!just_before.allows(start + WHEEL_QUIET_MS - 1));
        assert!(wheel.allows(start + WHEEL_QUIET_MS));
    }

    #[test]
    fn ignored_wheel_events_extend_the_quiet_period() {
        let mut wheel = WheelLatch::default();
        let start = 10_000;
        wheel.start(start);

        for now in [start + 100, start + 200, start + 300] {
            assert!(!wheel.allows(now));
            assert_eq!(wheel.until_ms, Some(now + WHEEL_QUIET_MS));
        }

        assert!(wheel.allows(start + 300 + WHEEL_QUIET_MS));
    }

    #[test]
    fn a_long_wheel_burst_waits_for_a_quiet_period() {
        let mut wheel = WheelLatch::default();
        let start = 10_000;
        wheel.start(start);

        let mut last = start;
        for n in 1..=30 {
            last = start + n * 100;
            assert!(!wheel.allows(last), "wheel event at {} ms", n * 100);
        }

        let mut just_before = wheel;
        assert!(!just_before.allows(last + WHEEL_QUIET_MS - 1));
        assert!(wheel.allows(last + WHEEL_QUIET_MS));
    }

    #[test]
    fn slim_line_redraws_when_the_live_colour_changes() {
        let (a, b) = (Some(Rgba(1, 2, 3, 255)), Some(Rgba(9, 9, 9, 255)));
        assert!(needs_redraw(SizeClass::Slim, true, a, b));
        assert!(needs_redraw(SizeClass::Slim, true, None, a));
        assert!(!needs_redraw(SizeClass::Slim, true, a, a));
        assert!(needs_redraw(SizeClass::Collapsed, true, a, a));
        assert!(!needs_redraw(SizeClass::Expanded, false, a, b));
    }

    #[test]
    #[ignore = "a picture for the README"]
    fn picture_closed() {
        let theme = crate::config::Theme::default();
        crate::ui::painter::shot::clear("closed", 160, 30, |p| {
            draw_idle(
                p,
                RectF {
                    x: 0.0,
                    y: 0.0,
                    w: 160.0,
                    h: 30.0,
                },
                &theme,
                None,
                None,
            )
        });
    }
}
