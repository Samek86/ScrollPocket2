//! Cross-thread events delivered to the UI thread.
//!
//! Background threads and WinRT callbacks call `EventSender::send`. The event
//! goes into a channel and the overlay window gets `WM_APP_EVENT`, so the UI
//! thread drains the channel inside its normal message loop (no polling).

use std::sync::mpsc::{Receiver, Sender, channel};

use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
use windows::Win32::UI::WindowsAndMessaging::{PostMessageW, WM_APP};

use crate::window::mousehook::WheelDir;

/// Posted to the overlay window when events are waiting in the channel.
pub const WM_APP_EVENT: u32 = WM_APP + 1;
/// Posted by a second instance to ask the running one to show itself.
pub const WM_APP_SHOW: u32 = WM_APP + 2;
/// Tray icon callback message.
pub const WM_APP_TRAY: u32 = WM_APP + 3;
/// Posted when a compositor shrink animation finishes.
pub const WM_APP_ANIM_DONE: u32 = WM_APP + 4;
/// Posted by the WinEvent hook when the foreground window changes or moves.
pub const WM_APP_FOREGROUND: u32 = WM_APP + 5;
/// For the file preview: a `preview::Signal` in wParam.
pub const WM_APP_PREVIEW: u32 = WM_APP + 9;

/// From the screenshot picker: a `tools::picker::Signal` in wParam.
pub const WM_APP_PICKER: u32 = WM_APP + 10;

/// End the app (once nothing of it is running any more).
pub const WM_APP_QUIT: u32 = WM_APP + 11;

#[derive(Debug)]
pub enum AppEvent {
    ConfigChanged,
    ShowRequested,
    /// config.toml failed to parse; the last good config stays active.
    ConfigError(crate::config::ConfigError),
    /// 上端でのホイール。ピルを隠していても開閉に使う。
    TopEdgeWheel(WheelDir),
    /// Master volume changed (0..=1).
    Volume { level: f32, muted: bool },
    MicMuted(bool),
    CapsLock(bool),
    Brightness(u8),
    BluetoothConnected { name: String, battery: Option<u8> },
    /// The default audio device changed; re-bind volume watchers.
    AudioDeviceChanged,
    /// The weather at `place` (as the user typed it), or why there is none.
    Weather { place: String, answer: Result<crate::widgets::weather::Report, crate::widgets::weather::Trouble> },
    /// The wait for this run of the timer is over.
    TimerEnded(u64),
    /// A reminder's time has come.
    ReminderDue,
    /// The followed calendars were fetched again.
    CalendarsChanged,
    /// A calendar event starts soon (local minutes).
    EventSoon { what: String, at: i64 },
    /// A task manager sample (only while the task manager panel is open).
    TaskSample(crate::taskmgr::sampler::SystemSample),
    /// The Windows clipboard changed (read it on the UI thread).
    ClipboardChanged,
    /// Every notification Windows currently holds.
    Notifications(Vec<crate::notifications::store::NotifItem>),
    /// Whether Windows allowed reading notifications.
    NotificationAccess(bool),
    /// Quick Controls state (only while that tab is open).
    Controls(crate::controls::service::ControlsState),
    /// A command picked from the tray icon's menu.
    Run(crate::window::tray::TrayCommand),
    /// A file was loaded for the preview.
    Preview(crate::preview::News),
    /// For the Tools tab.
    Tool(crate::tools::News),
    Shelf(crate::shelf::News),
    /// Take a screenshot once the island is out of the way: of the whole
    /// screen, or of what is picked.
    Screenshot { whole: bool },
    /// The open tab is done (something was opened from it).
    CloseIsland,
    /// What looking for an update has found.
    Update(crate::update::Status),
    /// Notifications were set up from their tab, or not.
    Identity(crate::setup::identity::Outcome),
}

/// Cloneable, thread-safe handle for sending events to the UI thread.
#[derive(Clone)]
pub struct EventSender {
    tx: Sender<AppEvent>,
    /// Raw HWND value; HWND itself isn't `Send`.
    hwnd: isize,
}

impl EventSender {
    pub fn new(hwnd: HWND) -> (EventSender, Receiver<AppEvent>) {
        let (tx, rx) = channel();
        (EventSender { tx, hwnd: hwnd.0 as isize }, rx)
    }

    pub fn hwnd(&self) -> HWND {
        HWND(self.hwnd as *mut _)
    }

    pub fn send(&self, e: AppEvent) {
        if self.tx.send(e).is_ok() {
            // If posting fails the window is gone and the app is shutting down.
            unsafe {
                let _ = PostMessageW(Some(self.hwnd()), WM_APP_EVENT, WPARAM(0), LPARAM(0));
            }
        }
    }
}
