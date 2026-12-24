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
/// A sticky note window's `sticky::desktop::WindowMsg`.
pub const WM_APP_STICKY: u32 = WM_APP + 12;
/// The desktop clock's `clock::window::WindowMsg`.
pub const WM_APP_CLOCK: u32 = WM_APP + 13;
/// A pinned capture window's `capture::desktop::WindowMsg`.
pub const WM_APP_CAPTURE: u32 = WM_APP + 14;
/// The centre alarm window: an action or mouse code in wParam.
pub const WM_APP_ALERT: u32 = WM_APP + 15;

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
    /// Ctrl+drag ended over a path in the focused app.
    PathDragged { x: i32, y: i32 },
    /// Master volume changed (0..=1).
    Volume { level: f32, muted: bool },
    MicMuted(bool),
    CapsLock(bool),
    Brightness(u8),
    BluetoothConnected { name: String, battery: Option<u8> },
    /// The default audio device changed; re-bind volume watchers.
    AudioDeviceChanged,
    /// The weather at `place` (as the user typed it), or why there is none.
    Weather { place: String, answer: Result<crate::weather::Report, crate::weather::Trouble> },
    /// Candidate places for the weather place being typed.
    WeatherPlaces {
        query: String,
        answer: Result<Vec<crate::weather::PlaceCandidate>, crate::weather::Trouble>,
    },
    /// One operator's train running information.
    Train {
        source: crate::config::TrainSource,
        answer: Result<crate::train::TrainReport, crate::train::TrainTrouble>,
    },
    /// The app's background tick for panels with something running.
    TimerTick,
    /// A reminder's time has come.
    ReminderDue,
    /// The followed calendars were fetched again.
    CalendarsChanged,
    /// An enabled country's holiday cache was refreshed.
    HolidaysUpdated,
    /// A calendar event starts soon (local minutes).
    EventSoon { what: String, at: i64 },
    /// A task manager sample (only while the task manager panel is open).
    TaskSample(crate::taskmgr::sampler::SystemSample),
    /// One visible task manager row's icon, extracted off the UI thread;
    /// `None` pixels mean the shell had none. `generation` drops answers
    /// asked for before the tab was last closed.
    TaskIcon { generation: u64, path: String, pixels: Option<(u32, u32, Vec<u8>)> },
    /// The Windows clipboard changed (read it on the UI thread).
    ClipboardChanged,
    /// A clipboard copy was encoded and stored by the capture worker;
    /// `None` means it was rejected (too large, unwritable) and is dropped.
    ClipboardCaptured(Option<Box<crate::clipboard::panel::ClipDone>>),
    /// Quick Controls state (only while that tab is open).
    Controls(crate::controls::service::ControlsState),
    /// The sound page's microphone meter (0..=100); None when unavailable.
    AudioMeter(Option<u8>),
    /// A microphone or speaker test finished.
    AudioTest(crate::controls::audio::detail::TestEvent),
    /// A command picked from the tray icon's menu.
    Run(crate::window::tray::TrayCommand),
    /// A file was loaded for the preview.
    Preview(crate::preview::News),
    /// For the Tools tab.
    Tool(crate::tools::News),
    Shelf(crate::shelf::News),
    /// A usable file drag from another app entered, left or dropped on
    /// the island. While it lasts the island must not auto-close.
    FileDrag(crate::presence::DragNews),
    /// A drag from Explorer or a browser over the favourites tab.
    Favorite(crate::favorites::News),
    /// The file/folder dialog finished.
    FavoritePick {
        target: crate::favorites::PickTarget,
        paths: Vec<String>,
    },
    /// The open tab is done (something was opened from it).
    CloseIsland,
    /// A capture was added, pinned, archived or removed.
    CaptureChanged,
    /// One visible capture card's thumbnail, decoded off the UI thread;
    /// `None` pixels mean neither file could be read. `generation` drops
    /// answers asked for before the tab was last closed or refreshed.
    CaptureThumb { generation: u64, id: String, pixels: Option<(u32, u32, Vec<u8>)> },
    /// Files in the open local memo Work folder changed on disk.
    MemoFilesChanged { root: std::path::PathBuf },
    /// A memo tree scan finished on a worker thread (the shared-folder
    /// poll and external changes never scan on the UI thread, where a
    /// slow share would freeze the island). `nodes` is `None` when the
    /// scan failed; `stamp` is the selected memo's file stamp then.
    MemoScanDone {
        root: std::path::PathBuf,
        generation: u64,
        nodes: Option<Vec<crate::notes::vault::MemoNode>>,
        stamp: Option<crate::notes::share::FileStamp>,
    },
    /// The memo Work folder dialog finished; `path` is None when the
    /// user closed it without choosing.
    MemoWorkFolderPick { shared: bool, path: Option<String> },
    /// A team Todo poll finished on a worker: the shared file's stamp
    /// and lock owner then, and the reloaded copy when it changed.
    TeamTodoRefresh {
        root: std::path::PathBuf,
        generation: u64,
        stamp: crate::team_sync::WatchStamp,
        lock_owner: Option<crate::team_sync::LockOwner>,
        loaded: Option<Box<crate::todo::TodoSetting>>,
    },
    /// A team Calendar poll finished on a worker.
    TeamCalendarRefresh {
        root: std::path::PathBuf,
        generation: u64,
        stamp: crate::team_sync::WatchStamp,
        lock_owner: Option<crate::team_sync::LockOwner>,
        loaded: Option<Box<crate::calendar::store::CalendarSetting>>,
    },
    /// A team favourites poll finished on a worker: every tab as
    /// reloaded, when the files' signature changed.
    TeamFavoritesRefresh {
        generation: u64,
        signature: Vec<crate::favorites::FileStamp>,
        stamp: crate::team_sync::RevisionStamp,
        tabs: Option<Vec<crate::favorites::Tab>>,
    },
    /// A team Todo save finished on a worker.
    TeamTodoSaved {
        root: std::path::PathBuf,
        generation: u64,
        stamp: crate::team_sync::WatchStamp,
        result: Result<Box<crate::todo::TodoSetting>, crate::team_sync::SaveFailure>,
    },
    /// A team Calendar save finished on a worker.
    TeamCalendarSaved {
        root: std::path::PathBuf,
        generation: u64,
        stamp: crate::team_sync::WatchStamp,
        result: Result<
            Box<crate::calendar::store::CalendarSetting>,
            crate::team_sync::SaveFailure,
        >,
    },
    /// Memo: make a Todo from the memo's title.
    AddTodoFromMemo { title: String },
    /// Memo: make an all-day event today from the memo's title and body.
    AddCalendarFromMemo { title: String, memo: String },
    /// A GitHub update check finished. `manual` checks always report.
    UpdateChecked { manual: bool, outcome: crate::update::CheckOutcome },
    /// The user approved installing this release (prompt or Settings).
    UpdateInstall(Box<crate::update::ReleaseInfo>),
    /// An approved update finished downloading and verifying.
    UpdateDownloaded {
        release: Box<crate::update::ReleaseInfo>,
        result: Result<std::path::PathBuf, String>,
    },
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
