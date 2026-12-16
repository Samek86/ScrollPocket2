//! Keeps Windows' own volume and brightness popup away while the notch
//! shows the same thing.
//!
//! Most volume keys never reach Windows (see `volume_keys`), but a headset,
//! a touchpad gesture or the brightness keys still bring up its popup: a
//! small Explorer window near the bottom of the screen. It is hidden as it
//! comes, and only while the notch shows a level itself, so every other use
//! of that window (aeroplane mode, for one) stays.

use std::cell::Cell;
use std::sync::atomic::{AtomicU64, Ordering};

use windows::Win32::Foundation::{HWND, RECT};
use windows::Win32::System::SystemInformation::GetTickCount64;
use windows::Win32::UI::Accessibility::{HWINEVENTHOOK, SetWinEventHook, UnhookWinEvent};
use windows::Win32::UI::HiDpi::GetDpiForWindow;
use windows::Win32::UI::WindowsAndMessaging::{
    EVENT_OBJECT_SHOW, FindWindowExW, FindWindowW, GetClassNameW, GetWindowRect, GetWindowThreadProcessId, IsWindowVisible, OBJID_WINDOW, SW_HIDE,
    ShowWindowAsync, WINEVENT_OUTOFCONTEXT,
};
use windows::core::{PCWSTR, w};

const CLASS: PCWSTR = w!("XamlExplorerHostIslandWindow");
/// Windows' popup is smaller than this (DIP). The same class also carries
/// Alt+Tab and Task View, which are far larger.
const MAX_W: i32 = 420;
const MAX_H: i32 = 130;

/// Until when (ms) the notch shows a level.
static UNTIL: AtomicU64 = AtomicU64::new(0);

thread_local! {
    static HOOK: Cell<Option<HWINEVENTHOOK>> = const { Cell::new(None) };
    /// The Explorer process the hook is on, so repeated level popups
    /// keep the one hook instead of reinstalling it per key press.
    static HOOKED_PID: Cell<u32> = const { Cell::new(0) };
}

/// Whether a window of that class and size (px) is the popup.
fn is_popup_size(w: i32, h: i32, dpi: u32) -> bool {
    let dip = |v: i32| v * 96 / dpi.max(96) as i32;
    w > 0 && h > 0 && dip(w) <= MAX_W && dip(h) <= MAX_H
}

fn shell_process() -> u32 {
    let mut pid = 0;
    unsafe {
        if let Ok(tray) = FindWindowW(w!("Shell_TrayWnd"), None) {
            GetWindowThreadProcessId(tray, Some(&mut pid));
        }
    }
    pid
}

/// Hooks Explorer's show events. Only while a level is on the notch:
/// the rest of the time every tooltip and menu Explorer shows would
/// otherwise be delivered to the UI thread just to be ignored.
fn watch() {
    let pid = shell_process();
    if pid != 0 && HOOK.get().is_some() && HOOKED_PID.get() == pid {
        return;
    }
    stop();
    if pid == 0 {
        return;
    }
    let hook = unsafe { SetWinEventHook(EVENT_OBJECT_SHOW, EVENT_OBJECT_SHOW, None, Some(on_show), pid, 0, WINEVENT_OUTOFCONTEXT) };
    if !hook.is_invalid() {
        HOOK.set(Some(hook));
        HOOKED_PID.set(pid);
    }
}

pub fn stop() {
    HOOKED_PID.set(0);
    if let Some(h) = HOOK.take() {
        unsafe {
            let _ = UnhookWinEvent(h);
        }
    }
}

/// Whether the notch is still showing a level at `now` (ms).
fn showing(now: u64, until: u64) -> bool {
    now < until
}

/// Explorer restarted: re-hook it only if a level is still showing.
pub fn shell_restarted() {
    if showing(unsafe { GetTickCount64() }, UNTIL.load(Ordering::Relaxed)) {
        stop();
        watch();
    } else {
        stop();
    }
}

/// The level window has passed (the app's timer): take the hook down.
/// A later level popup may have extended it, so check first.
pub fn expire() {
    if !showing(unsafe { GetTickCount64() }, UNTIL.load(Ordering::Relaxed)) {
        stop();
    }
}

/// The notch shows a level for the next `ms`: Windows' popup goes, and
/// the hook goes up for exactly that window.
pub fn keep_away(ms: u64) {
    UNTIL.store(unsafe { GetTickCount64() } + ms, Ordering::Relaxed);
    watch();
    let pid = shell_process();
    let mut at = None;
    // Explorer has a handful of these; the bound only guards against a loop.
    for _ in 0..64 {
        let Ok(h) = (unsafe { FindWindowExW(None, at, CLASS, None) }) else { break };
        hide_if_popup(h, pid);
        at = Some(h);
    }
}

fn hide_if_popup(h: HWND, pid: u32) {
    let (mut r, mut owner) = (RECT::default(), 0);
    unsafe {
        GetWindowThreadProcessId(h, Some(&mut owner));
        if owner != pid || !IsWindowVisible(h).as_bool() || GetWindowRect(h, &mut r).is_err() {
            return;
        }
        if is_popup_size(r.right - r.left, r.bottom - r.top, GetDpiForWindow(h)) {
            let _ = ShowWindowAsync(h, SW_HIDE);
        }
    }
}

unsafe extern "system" fn on_show(_hook: HWINEVENTHOOK, _event: u32, hwnd: HWND, object: i32, child: i32, _thread: u32, _time: u32) {
    if object != OBJID_WINDOW.0 || child != 0 || unsafe { GetTickCount64() } >= UNTIL.load(Ordering::Relaxed) {
        return;
    }
    let mut buf = [0u16; 64];
    let n = unsafe { GetClassNameW(hwnd, &mut buf) } as usize;
    // SAFETY: CLASS is a static string literal.
    if buf[..n.min(buf.len())] == *unsafe { CLASS.as_wide() } {
        hide_if_popup(hwnd, shell_process());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_hook_lives_only_while_a_level_shows() {
        assert!(showing(1_000, 3_500));
        assert!(!showing(3_500, 3_500));
        assert!(!showing(4_000, 3_500));
        assert!(!showing(1_000, 0), "never shown, never hooked");
    }

    #[test]
    fn only_the_small_popup_is_hidden_never_alt_tab() {
        // As measured at 125%.
        assert!(is_popup_size(211, 76, 120));
        assert!(!is_popup_size(1920, 1080, 120));
        assert!(!is_popup_size(0, 0, 120));
        assert!(is_popup_size(800, 240, 192) && !is_popup_size(800, 300, 192));
    }
}
