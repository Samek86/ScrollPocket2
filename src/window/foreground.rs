//! Watches the windows so the island can hide (fullscreen) or go slim
//! (maximized window underneath).
//!
//! Out-of-context WinEvent hooks, delivered on the UI thread:
//! - `EVENT_SYSTEM_FOREGROUND`, system-wide;
//! - top-level windows being shown, hidden or reordered, system-wide: a
//!   fullscreen app often raises its own window to the top of the topmost
//!   band after it has already become the foreground window (video and
//!   borderless-game transitions do this), which no foreground event
//!   reports;
//! - windows being minimised or brought back, system-wide: a game left with
//!   Alt+Tab goes a moment after another window has come to the front;
//! - `EVENT_OBJECT_LOCATIONCHANGE`, scoped to the foreground window's
//!   process only (a system-wide one would fire on every mouse move).
//!
//! Each relevant event posts `WM_APP_FOREGROUND`; the app re-evaluates then.
//! Foreground and minimise changes carry wParam 1 (look at once); location
//! changes carry 0, so the app can coalesce a drag's flood into a few looks
//! plus one final settle instead of enumerating windows per event.

use std::cell::Cell;

use windows::Win32::Foundation::{HWND, LPARAM, RECT, WPARAM};
use windows::Win32::Graphics::Dwm::{DWMWA_CLOAKED, DwmGetWindowAttribute};
use windows::Win32::Graphics::Gdi::{HMONITOR, MONITOR_DEFAULTTONEAREST, MonitorFromRect, MonitorFromWindow};
use windows::Win32::UI::Accessibility::{HWINEVENTHOOK, SetWinEventHook, UnhookWinEvent};
use windows::Win32::System::Threading::GetCurrentProcessId;
use windows::Win32::UI::WindowsAndMessaging::{
    EVENT_OBJECT_HIDE, EVENT_OBJECT_LOCATIONCHANGE, EVENT_OBJECT_REORDER, EVENT_OBJECT_SHOW, EVENT_SYSTEM_FOREGROUND,
    EVENT_SYSTEM_MINIMIZEEND, EVENT_SYSTEM_MINIMIZESTART, EnumWindows, GA_ROOT, GetAncestor, GetClassNameW, GetForegroundWindow, GetPropW,
    GetWindow, GetWindowLongPtrW, GetWindowRect, GetWindowThreadProcessId, GW_OWNER, GWL_EXSTYLE, GWL_STYLE, IsIconic, IsWindowVisible,
    IsZoomed, OBJID_WINDOW, PostMessageW, WINEVENT_OUTOFCONTEXT, WINEVENT_SKIPOWNPROCESS, WS_CAPTION, WS_EX_APPWINDOW, WS_EX_NOACTIVATE,
    WS_EX_TOOLWINDOW, WS_EX_TRANSPARENT, WS_THICKFRAME,
};
use windows::core::{BOOL, w};

use crate::events::WM_APP_FOREGROUND;
use crate::layout::RectI;
use crate::monitors::{is_desktop, is_fullscreen};

thread_local! {
    static TARGET: Cell<isize> = const { Cell::new(0) };
    static FG_HOOK: Cell<isize> = const { Cell::new(0) };
    static MIN_HOOK: Cell<isize> = const { Cell::new(0) };
    static ORDER_HOOK: Cell<isize> = const { Cell::new(0) };
    static LOC_HOOK: Cell<isize> = const { Cell::new(0) };
    static LOC_PID: Cell<u32> = const { Cell::new(0) };
}

/// Shell surfaces and our own windows are never app windows.
const IGNORED_CLASSES: [&str; 10] = [
    "Shell_TrayWnd",
    "Shell_SecondaryTrayWnd",
    "Progman",
    "WorkerW",
    "Windows.UI.Core.CoreWindow",
    "ScrollPocket2Bar",
    "ScrollPocket2Flyout",
    "ScrollPocket2Tip",
    "ScrollPocket2Peek",
    "ScrollPocket2Overlay",
];

#[derive(Default)]
struct WindowFacts {
    visible: bool,
    cloaked: bool,
    owned: bool,
    tool: bool,
    app_window: bool,
    no_activate: bool,
    framed: bool,
    deleted: bool,
    class: String,
}

fn class_of(hwnd: HWND) -> String {
    let mut buf = [0u16; 256];
    let n = unsafe { GetClassNameW(hwnd, &mut buf) };
    String::from_utf16_lossy(&buf[..n.max(0) as usize])
}

fn facts(hwnd: HWND) -> WindowFacts {
    unsafe {
        let mut cloaked = 0u32;
        let cloaked_ok = DwmGetWindowAttribute(hwnd, DWMWA_CLOAKED, (&mut cloaked as *mut u32).cast(), size_of::<u32>() as u32);
        let ex = GetWindowLongPtrW(hwnd, GWL_EXSTYLE) as u32;
        let style = GetWindowLongPtrW(hwnd, GWL_STYLE) as u32;
        WindowFacts {
            visible: IsWindowVisible(hwnd).as_bool(),
            cloaked: cloaked_ok.is_ok() && cloaked != 0,
            owned: GetWindow(hwnd, GW_OWNER).is_ok_and(|o| !o.is_invalid()),
            tool: ex & WS_EX_TOOLWINDOW.0 != 0,
            app_window: ex & WS_EX_APPWINDOW.0 != 0,
            no_activate: ex & WS_EX_NOACTIVATE.0 != 0,
            framed: style & (WS_CAPTION.0 | WS_THICKFRAME.0) != 0,
            deleted: !GetPropW(hwnd, w!("ITaskList_Deleted")).is_invalid(),
            class: class_of(hwnd),
        }
    }
}

/// The same visible, top-level app windows Windows shows as applications.
fn counts_as_app_window(f: &WindowFacts) -> bool {
    f.visible
        && !f.cloaked
        && !f.deleted
        && !IGNORED_CLASSES.contains(&f.class.as_str())
        && (f.app_window || (!f.owned && !f.tool && !f.no_activate))
}

/// An app's window on the island's screen.
#[derive(Clone, Debug, PartialEq)]
pub struct AppWindow {
    pub rect: RectI,
    pub class: String,
    pub zoomed: bool,
    /// Has a caption or resize frame: a normal app window, even when a
    /// borderless/maximised state makes it cover the whole monitor.
    pub framed: bool,
}

/// (fullscreen, maximized) for a screen showing `windows`, front one first.
/// Only apps count: Start, Windows' key popups, menus and our own windows
/// come and go over a maximised window without uncovering it.
pub fn screen_state(windows: &[AppWindow], screen: RectI) -> (bool, bool) {
    // A maximized window can cover the whole monitor when no shell bar
    // reserves any of it; that is "maximized", not "fullscreen". The same
    // holds for a framed window covering the monitor without IsZoomed
    // (seen with Windows 10 maximised/borderless apps): only an unframed
    // window covering the monitor counts as fullscreen.
    let covers = |w: &AppWindow| is_fullscreen(w.rect, screen, &w.class);
    let fills = |w: &AppWindow| !w.zoomed && !w.framed && covers(w);
    // What is behind the desktop can't be seen.
    let windows = windows.split(|w| is_desktop(&w.class)).next().unwrap_or_default();
    (windows.first().is_some_and(fills), windows.iter().any(|w| w.zoomed || covers(w)))
}

/// The app windows on the screen at `screen` that can matter to
/// `screen_state`: the front one, every one covering the screen, and the
/// desktop.
pub fn app_windows(screen: RectI) -> Vec<AppWindow> {
    struct Walk {
        monitor: HMONITOR,
        screen: RectI,
        found: Vec<AppWindow>,
    }
    unsafe extern "system" fn each(hwnd: HWND, lp: LPARAM) -> BOOL {
        // SAFETY: lp is the &mut Walk passed below, alive for the call.
        let walk = unsafe { &mut *(lp.0 as *mut Walk) };
        unsafe {
            if !IsWindowVisible(hwnd).as_bool() || IsIconic(hwnd).as_bool() {
                return BOOL(1);
            }
            // The desktop is one window over all screens.
            if MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST) != walk.monitor && !is_desktop(&class_of(hwnd)) {
                return BOOL(1);
            }
            let mut r = RECT::default();
            if GetWindowRect(hwnd, &mut r).is_err() {
                return BOOL(1);
            }
            let rect = RectI { left: r.left, top: r.top, right: r.right, bottom: r.bottom };
            let zoomed = IsZoomed(hwnd).as_bool();
            if !walk.found.is_empty() && !zoomed && !is_fullscreen(rect, walk.screen, "") {
                return BOOL(1);
            }
            let f = facts(hwnd);
            let desktop = is_desktop(&f.class) && is_fullscreen(rect, walk.screen, "");
            if desktop || counts_as_app_window(&f) {
                walk.found.push(AppWindow { rect, class: f.class, zoomed, framed: f.framed });
            }
        }
        BOOL(1)
    }
    let r = RECT { left: screen.left, top: screen.top, right: screen.right, bottom: screen.bottom };
    let mut walk = Walk { monitor: unsafe { MonitorFromRect(&r, MONITOR_DEFAULTTONEAREST) }, screen, found: Vec::new() };
    unsafe {
        let _ = EnumWindows(Some(each), LPARAM(&mut walk as *mut Walk as isize));
    }
    walk.found
}

/// Shell and transient surfaces that may sit over the island without the
/// island fighting them: Start and the other shell popups, menus and
/// tooltips. The taskbar is not here: docked at the top it would cover
/// the slim line for good, so the island raises itself over it.
const NEVER_COVERS: [&str; 6] = [
    "Progman",
    "WorkerW",
    "Windows.UI.Core.CoreWindow",
    "Shell_SecondaryTrayWnd",
    "#32768",
    "tooltips_class32",
];

/// Whether a window in front of the island hides it: visible, not cloaked,
/// not one of ours, not a shell/transient surface, not click-through, and
/// overlapping the island's drawn rectangle.
pub fn covers_island(
    rect: RectI,
    island: RectI,
    class: &str,
    own_process: bool,
    visible: bool,
    cloaked: bool,
    click_through: bool,
) -> bool {
    visible
        && !cloaked
        && !own_process
        && !click_through
        && !NEVER_COVERS.contains(&class)
        && rect.left < island.right
        && rect.right > island.left
        && rect.top < island.bottom
        && rect.bottom > island.top
}

/// Whether some other window is currently in front of the island and
/// overlapping it. `EnumWindows` walks front to back, so the walk stops
/// at the island itself; while the island is on top this is a handful of
/// windows, which is what makes a once-a-second check affordable.
pub fn island_covered(island_hwnd: HWND, island: RectI) -> bool {
    struct Walk {
        island_hwnd: HWND,
        island: RectI,
        own_pid: u32,
        covered: bool,
    }
    unsafe extern "system" fn each(hwnd: HWND, lp: LPARAM) -> BOOL {
        // SAFETY: lp is the &mut Walk passed below, alive for the call.
        let walk = unsafe { &mut *(lp.0 as *mut Walk) };
        if hwnd == walk.island_hwnd {
            return BOOL(0);
        }
        unsafe {
            if !IsWindowVisible(hwnd).as_bool() || IsIconic(hwnd).as_bool() {
                return BOOL(1);
            }
            let mut r = RECT::default();
            if GetWindowRect(hwnd, &mut r).is_err() {
                return BOOL(1);
            }
            let rect = RectI { left: r.left, top: r.top, right: r.right, bottom: r.bottom };
            // Cheap overlap test before the class/pid/cloak lookups.
            if rect.left >= walk.island.right
                || rect.right <= walk.island.left
                || rect.top >= walk.island.bottom
                || rect.bottom <= walk.island.top
            {
                return BOOL(1);
            }
            let mut pid = 0u32;
            GetWindowThreadProcessId(hwnd, Some(&mut pid));
            let f = facts(hwnd);
            let ex = GetWindowLongPtrW(hwnd, GWL_EXSTYLE) as u32;
            if covers_island(
                rect,
                walk.island,
                &f.class,
                pid == walk.own_pid,
                f.visible,
                f.cloaked,
                ex & WS_EX_TRANSPARENT.0 != 0,
            ) {
                walk.covered = true;
                return BOOL(0);
            }
        }
        BOOL(1)
    }
    let mut walk = Walk {
        island_hwnd,
        island,
        own_pid: unsafe { GetCurrentProcessId() },
        covered: false,
    };
    unsafe {
        let _ = EnumWindows(Some(each), LPARAM(&mut walk as *mut Walk as isize));
    }
    walk.covered
}

fn post(immediate: bool) {
    let h = TARGET.with(|t| t.get());
    if h != 0 {
        unsafe {
            let _ = PostMessageW(Some(HWND(h as *mut _)), WM_APP_FOREGROUND, WPARAM(immediate as usize), LPARAM(0));
        }
    }
}

/// Re-scopes the location hook to the current foreground window's process.
fn rehook_location() {
    unsafe {
        let mut pid = 0u32;
        GetWindowThreadProcessId(GetForegroundWindow(), Some(&mut pid));
        if pid == LOC_PID.with(|p| p.get()) && LOC_HOOK.with(|h| h.get()) != 0 {
            return;
        }
        let old = LOC_HOOK.with(|h| h.replace(0));
        if old != 0 {
            let _ = UnhookWinEvent(HWINEVENTHOOK(old as *mut _));
        }
        LOC_PID.with(|p| p.set(pid));
        if pid == 0 {
            return;
        }
        let h = SetWinEventHook(
            EVENT_OBJECT_LOCATIONCHANGE,
            EVENT_OBJECT_LOCATIONCHANGE,
            None,
            Some(on_event),
            pid,
            0,
            WINEVENT_OUTOFCONTEXT | WINEVENT_SKIPOWNPROCESS,
        );
        LOC_HOOK.with(|c| c.set(h.0 as isize));
    }
}

unsafe extern "system" fn on_event(
    _hook: HWINEVENTHOOK,
    event: u32,
    hwnd: HWND,
    id_object: i32,
    id_child: i32,
    _thread: u32,
    _time: u32,
) {
    if event == EVENT_SYSTEM_FOREGROUND {
        rehook_location();
        post(true);
        return;
    }
    if event == EVENT_SYSTEM_MINIMIZESTART || event == EVENT_SYSTEM_MINIMIZEEND {
        post(true);
        return;
    }
    // A top-level window shown, hidden or moved in the z-order: a
    // fullscreen transition raising itself over the island lands here
    // even when the foreground window never changed. Coalesced like a
    // location change, so a burst costs a few looks, not one per event.
    if (event == EVENT_OBJECT_SHOW || event == EVENT_OBJECT_HIDE || event == EVENT_OBJECT_REORDER)
        && id_object == OBJID_WINDOW.0
        && id_child == 0
        && unsafe { GetAncestor(hwnd, GA_ROOT) } == hwnd
    {
        post(false);
        return;
    }
    // Location: only the foreground window itself, not carets/cursors/children.
    if id_object == OBJID_WINDOW.0 && id_child == 0 && hwnd == unsafe { GetForegroundWindow() } {
        post(false);
    }
}

/// Starts watching; events go to `hwnd` as `WM_APP_FOREGROUND`.
pub fn start(hwnd: HWND) {
    TARGET.with(|t| t.set(hwnd.0 as isize));
    if FG_HOOK.with(|h| h.get()) != 0 {
        return;
    }
    unsafe {
        let h = SetWinEventHook(
            EVENT_SYSTEM_FOREGROUND,
            EVENT_SYSTEM_FOREGROUND,
            None,
            Some(on_event),
            0,
            0,
            WINEVENT_OUTOFCONTEXT | WINEVENT_SKIPOWNPROCESS,
        );
        FG_HOOK.with(|c| c.set(h.0 as isize));
        let h = SetWinEventHook(EVENT_SYSTEM_MINIMIZESTART, EVENT_SYSTEM_MINIMIZEEND, None, Some(on_event), 0, 0, WINEVENT_OUTOFCONTEXT | WINEVENT_SKIPOWNPROCESS);
        MIN_HOOK.with(|c| c.set(h.0 as isize));
        // SHOW..REORDER are contiguous (0x8002..=0x8004).
        let h = SetWinEventHook(EVENT_OBJECT_SHOW, EVENT_OBJECT_REORDER, None, Some(on_event), 0, 0, WINEVENT_OUTOFCONTEXT | WINEVENT_SKIPOWNPROCESS);
        ORDER_HOOK.with(|c| c.set(h.0 as isize));
    }
    rehook_location();
}

/// Stops watching (hide_in_fullscreen and dodge both off, or shutdown).
pub fn stop() {
    for hook in [&FG_HOOK, &MIN_HOOK, &ORDER_HOOK, &LOC_HOOK] {
        let old = hook.with(|h| h.replace(0));
        if old != 0 {
            unsafe {
                let _ = UnhookWinEvent(HWINEVENTHOOK(old as *mut _));
            }
        }
    }
    LOC_PID.with(|p| p.set(0));
}

#[cfg(test)]
mod tests {
    use super::*;

    const SCREEN: RectI = RectI { left: 0, top: 0, right: 1920, bottom: 1080 };

    fn app(rect: RectI, zoomed: bool) -> AppWindow {
        AppWindow { rect, class: "App".into(), zoomed, framed: false }
    }

    #[test]
    fn a_small_window_in_front_does_not_uncover_a_maximised_one() {
        let max = app(RectI { left: -8, top: -8, right: 1928, bottom: 1088 }, true);
        let small = app(RectI { left: 400, top: 200, right: 900, bottom: 600 }, false);
        assert_eq!(screen_state(&[max.clone()], SCREEN), (false, true));
        assert_eq!(screen_state(&[small.clone(), max], SCREEN), (false, true));
        assert_eq!(screen_state(&[small], SCREEN), (false, false));
        assert_eq!(screen_state(&[], SCREEN), (false, false));
    }

    #[test]
    fn a_framed_window_covering_the_monitor_is_maximised_not_fullscreen() {
        // Windows 10: a maximised/borderless framed app can cover the
        // whole monitor without IsZoomed reporting it.
        let framed = AppWindow { framed: true, ..app(SCREEN, false) };
        assert_eq!(screen_state(&[framed], SCREEN), (false, true));
        // The same on a negative-coordinate secondary monitor.
        let left = RectI { left: -1920, top: 0, right: 0, bottom: 1080 };
        let framed_left = AppWindow { framed: true, ..app(left, false) };
        assert_eq!(screen_state(&[framed_left], left), (false, true));
        let full_left = app(left, false);
        assert_eq!(screen_state(&[full_left], left), (true, true));
    }

    #[test]
    fn only_the_app_in_front_is_fullscreen() {
        let full = app(SCREEN, false);
        let small = app(RectI { left: 400, top: 200, right: 900, bottom: 600 }, false);
        assert_eq!(screen_state(&[full.clone(), small.clone()], SCREEN), (true, true));
        assert_eq!(screen_state(&[small, full], SCREEN), (false, true));
    }

    #[test]
    fn a_fullscreen_window_over_the_slim_line_covers_it() {
        let slim = RectI { left: 900, top: 0, right: 1020, bottom: 6 };
        let full = RectI { left: 0, top: 0, right: 1920, bottom: 1080 };
        assert!(covers_island(full, slim, "Chrome_WidgetWin_1", false, true, false, false));
        // Beside or below the line: no cover.
        let below = RectI { left: 0, top: 40, right: 1920, bottom: 1080 };
        assert!(!covers_island(below, slim, "Chrome_WidgetWin_1", false, true, false, false));
        let beside = RectI { left: 1100, top: 0, right: 1920, bottom: 1080 };
        assert!(!covers_island(beside, slim, "Chrome_WidgetWin_1", false, true, false, false));
    }

    #[test]
    fn shell_menus_and_our_own_windows_never_cover() {
        let slim = RectI { left: 900, top: 0, right: 1020, bottom: 6 };
        let full = RectI { left: 0, top: 0, right: 1920, bottom: 1080 };
        for class in ["Progman", "WorkerW", "Windows.UI.Core.CoreWindow", "#32768", "tooltips_class32"] {
            assert!(!covers_island(full, slim, class, false, true, false, false), "{class}");
        }
        // Our own sticky/alert windows, hidden, cloaked and click-through
        // overlays do not count either.
        assert!(!covers_island(full, slim, "ScrollPocket2Sticky", true, true, false, false));
        assert!(!covers_island(full, slim, "App", false, false, false, false));
        assert!(!covers_island(full, slim, "App", false, true, true, false));
        assert!(!covers_island(full, slim, "App", false, true, false, true));
        // A taskbar docked at the top does cover the line.
        let bar = RectI { left: 0, top: 0, right: 1920, bottom: 40 };
        assert!(covers_island(bar, slim, "Shell_TrayWnd", false, true, false, false));
    }

    #[test]
    fn nothing_behind_the_lifted_desktop_counts() {
        // "Show desktop": a game isn't minimised, the desktop comes before it.
        let desktop = AppWindow { class: "Progman".into(), ..app(SCREEN, false) };
        let full = app(SCREEN, false);
        let max = app(SCREEN, true);
        assert_eq!(screen_state(&[desktop.clone(), full.clone(), max.clone()], SCREEN), (false, false));
        assert_eq!(screen_state(&[full, desktop.clone()], SCREEN), (true, true));
        assert_eq!(screen_state(&[max, desktop], SCREEN), (false, true));
    }
}
