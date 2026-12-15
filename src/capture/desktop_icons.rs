//! The desktop icon list, which the first generation's shortcut hides and
//! shows. It is a child of Progman, or of a WorkerW on some systems.

use windows::Win32::Foundation::{HWND, LPARAM};
use windows::Win32::UI::WindowsAndMessaging::{
    EnumWindows, FindWindowExW, FindWindowW, IsWindowVisible, ShowWindow, SW_HIDE, SW_SHOW,
};
use windows::core::{BOOL, w};


/// Shows the icons when they are hidden and hides them when they are shown.
/// False when the desktop list cannot be found.
pub fn toggle() -> bool {
    let view = shell_view();
    if view.0.is_null() {
        return false;
    }
    let list = unsafe { FindWindowExW(Some(view), None, w!("SysListView32"), w!("FolderView")) }
        .unwrap_or(view);
    let target = if list.0.is_null() { view } else { list };
    let visible = unsafe { IsWindowVisible(target) }.as_bool();
    unsafe {
        let _ = ShowWindow(target, if visible { SW_HIDE } else { SW_SHOW });
    }
    true
}

fn shell_view() -> HWND {
    unsafe {
        if let Ok(progman) = FindWindowW(w!("Progman"), None) {
            if let Ok(view) = FindWindowExW(Some(progman), None, w!("SHELLDLL_DefView"), None) {
                if !view.0.is_null() {
                    return view;
                }
            }
        }
        let mut found = HWND::default();
        let _ = EnumWindows(Some(each), LPARAM(&mut found as *mut HWND as isize));
        found
    }
}

unsafe extern "system" fn each(hwnd: HWND, lp: LPARAM) -> BOOL {
    let view = unsafe { FindWindowExW(Some(hwnd), None, w!("SHELLDLL_DefView"), None) };
    match view {
        Ok(view) if !view.0.is_null() => {
            // SAFETY: lp is the &mut HWND passed by `shell_view`, alive for the call.
            unsafe { *(lp.0 as *mut HWND) = view };
            BOOL(0)
        }
        _ => BOOL(1),
    }
}