//! The Ctrl-drag path quick menu: what is selected is copied for a moment,
//! the clipboard put back, and a small menu offers to open or copy the path.

use std::path::Path;
use std::time::Duration;

use windows::Win32::Foundation::HWND;
use windows::Win32::System::Ole::{OleGetClipboard, OleSetClipboard};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    INPUT, INPUT_0, INPUT_KEYBOARD, KEYBD_EVENT_FLAGS, KEYBDINPUT, KEYEVENTF_KEYUP, SendInput,
    VIRTUAL_KEY, VK_C, VK_CONTROL,
};
use windows::Win32::UI::WindowsAndMessaging::{
    AppendMenuW, CreatePopupMenu, DestroyMenu, MF_GRAYED, MF_SEPARATOR, MF_STRING, TPM_NONOTIFY,
    TPM_RETURNCMD, TPM_RIGHTBUTTON, TrackPopupMenu,
};
use windows::core::{HSTRING, PCWSTR};

use super::clipboard_path;
use crate::clipboard::watch;

const OPEN: usize = 1;
const COPY: usize = 2;

pub fn enabled() -> bool {
    super::with_store(|store| store.path_quick_menu())
}

/// Sends Ctrl+C to the focused app, reads the selection, then restores the
/// clipboard. Returns `None` when there was no selection or no clipboard to
/// restore.
pub fn selection_text(hwnd: HWND) -> Option<String> {
    let original = unsafe { OleGetClipboard().ok()? };
    let before = unsafe { windows::Win32::System::DataExchange::GetClipboardSequenceNumber() };
    watch::suppress_for(1_000);
    send_copy();
    std::thread::sleep(Duration::from_millis(80));
    let changed = unsafe { windows::Win32::System::DataExchange::GetClipboardSequenceNumber() }
        != before;
    let text = if changed {
        watch::read_text(hwnd)
    } else {
        None
    };
    unsafe {
        let _ = OleSetClipboard(&original);
    }
    text.filter(|text| !text.trim().is_empty())
}

fn send_copy() {
    let key = |vk: VIRTUAL_KEY, up: bool| INPUT {
        r#type: INPUT_KEYBOARD,
        Anonymous: INPUT_0 {
            ki: KEYBDINPUT {
                wVk: vk,
                dwFlags: if up {
                    KEYEVENTF_KEYUP
                } else {
                    KEYBD_EVENT_FLAGS(0)
                },
                ..Default::default()
            },
        },
    };
    let inputs = [
        key(VK_CONTROL, false),
        key(VK_C, false),
        key(VK_C, true),
        key(VK_CONTROL, true),
    ];
    unsafe {
        SendInput(&inputs, size_of::<INPUT>() as i32);
    }
}

pub fn openable(path: &str) -> bool {
    let path = path.trim();
    if path.is_empty() {
        return false;
    }
    let lower = path.to_ascii_lowercase();
    lower.starts_with("http://") || lower.starts_with("https://") || Path::new(path).exists()
}

/// The Ctrl-drag entry point: copy the selection, find a path in it, and
/// show the menu at the pointer.
pub fn from_selection(hwnd: HWND, x: i32, y: i32) -> bool {
    if !enabled() {
        return false;
    }
    let Some(text) = selection_text(hwnd) else {
        return false;
    };
    let Some(path) = clipboard_path(&text).filter(|path| openable(path)) else {
        return false;
    };
    quick_menu(hwnd, &path, x, y)
}

fn quick_menu(hwnd: HWND, path: &str, x: i32, y: i32) -> bool {
    let Ok(menu) = (unsafe { CreatePopupMenu() }) else {
        return false;
    };
    let shown = if path.chars().count() > 90 {
        let head: String = path.chars().take(87).collect();
        format!("{head}…")
    } else {
        path.to_string()
    };
    unsafe {
        let label = HSTRING::from(shown);
        let _ = AppendMenuW(menu, MF_STRING | MF_GRAYED, 0, PCWSTR(label.as_ptr()));
        let _ = AppendMenuW(menu, MF_SEPARATOR, 0, PCWSTR::null());
        for (id, text) in [
            (OPEN, crate::i18n::text(crate::i18n::key::CAPTURE_OPEN_PATH)),
            (COPY, crate::i18n::text(crate::i18n::key::CAPTURE_COPY_PATH)),
        ] {
            let text = HSTRING::from(text);
            let _ = AppendMenuW(menu, MF_STRING, id, PCWSTR(text.as_ptr()));
        }
        let _ = windows::Win32::UI::WindowsAndMessaging::SetForegroundWindow(hwnd);
        let command = TrackPopupMenu(
            menu,
            TPM_RETURNCMD | TPM_NONOTIFY | TPM_RIGHTBUTTON,
            x,
            y,
            None,
            hwnd,
            None,
        );
        let _ = DestroyMenu(menu);
        match command.0 as usize {
            OPEN => open_path(path),
            COPY => watch::write(hwnd, watch::Payload::Text(path)).is_ok(),
            _ => false,
        }
    }
}

pub fn open_path(path: &str) -> bool {
    if !openable(path) {
        return false;
    }
    let path = HSTRING::from(path);
    unsafe {
        windows::Win32::UI::Shell::ShellExecuteW(
            None,
            windows::core::w!("open"),
            &path,
            PCWSTR::null(),
            PCWSTR::null(),
            windows::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL,
        )
        .0 as isize
            > 32
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_one_path_or_url_is_openable() {
        assert!(!openable(""));
        assert!(!openable("   "));
        assert!(!openable("C:\\definitely-not-here-12345"));
        assert!(openable("https://example.test/a"));
        assert!(openable("HTTP://example.test"));
    }
}