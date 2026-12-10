//! Notification-area (tray) icon and its right-click menu.

use windows::Win32::Foundation::{HWND, POINT};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Shell::{NIF_ICON, NIF_MESSAGE, NIF_TIP, NIM_ADD, NIM_DELETE, NOTIFYICONDATAW, Shell_NotifyIconW};
use windows::Win32::UI::WindowsAndMessaging::{
    AppendMenuW, CreatePopupMenu, DestroyMenu, GetCursorPos, LoadIconW, MF_SEPARATOR, MF_STRING, SetForegroundWindow,
    TPM_BOTTOMALIGN, TPM_NONOTIFY, TPM_RETURNCMD, TPM_RIGHTBUTTON, TrackPopupMenu,
};
use windows::core::{HSTRING, PCWSTR};

use crate::events::WM_APP_TRAY;
use crate::i18n::{self, Language, key};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum TrayCommand {
    OpenSettings,
    TogglePause,
    Restart,
    Quit,
    /// Put the fetched update in place.
    Update,
}

const ID_SETTINGS: u32 = 1;
const ID_PAUSE: u32 = 2;
const ID_RESTART: u32 = 3;
const ID_QUIT: u32 = 4;
const ID_UPDATE: u32 = 6;
/// A separator line in `menu_items`.
const SEPARATOR: u32 = 0;

/// 現在の言語でのメニュー項目。
pub fn menu_items(paused: bool, update: bool) -> Vec<(u32, &'static str)> {
    menu_items_for(i18n::language(), paused, update)
}

/// `language` でのメニュー項目。id 0 は区切り線。
pub fn menu_items_for(language: Language, paused: bool, update: bool) -> Vec<(u32, &'static str)> {
    let label = |key| i18n::text_in(language, key);
    let mut items = if update { vec![(ID_UPDATE, label(key::TRAY_INSTALL_UPDATE)), (SEPARATOR, "")] } else { Vec::new() };
    items.extend([
        (ID_SETTINGS, label(key::TRAY_SETTINGS)),
        (ID_PAUSE, label(if paused { key::TRAY_SHOW_NOTCH } else { key::TRAY_PAUSE_NOTCH })),
    ]);
    items.extend([
        (SEPARATOR, ""),
        (ID_RESTART, label(key::TRAY_RESTART)),
        (ID_QUIT, label(key::TRAY_QUIT)),
    ]);
    items
}

pub struct Tray {
    hwnd: HWND,
}

impl Tray {
    /// Adds the icon. Call again after Explorer restarts.
    pub fn add(hwnd: HWND) -> Tray {
        let tray = Tray { hwnd };
        tray.readd();
        tray
    }

    pub fn readd(&self) {
        unsafe {
            let mut nid = self.data();
            nid.uFlags = NIF_ICON | NIF_MESSAGE | NIF_TIP;
            nid.uCallbackMessage = WM_APP_TRAY;
            // Icon resource 1 from res/app.rc.
            if let Ok(inst) = GetModuleHandleW(None) {
                nid.hIcon = LoadIconW(Some(inst.into()), PCWSTR(1 as _)).unwrap_or_default();
            }
            let tip: Vec<u16> = "ScrollPocket2".encode_utf16().collect();
            nid.szTip[..tip.len()].copy_from_slice(&tip);
            let _ = Shell_NotifyIconW(NIM_ADD, &nid);
        }
    }

    fn data(&self) -> NOTIFYICONDATAW {
        NOTIFYICONDATAW { cbSize: size_of::<NOTIFYICONDATAW>() as u32, hWnd: self.hwnd, uID: 1, ..Default::default() }
    }

    /// Shows the menu at the cursor and returns the chosen command.
    /// `update`: one can be installed.
    pub fn show_menu(&self, paused: bool, update: bool) -> Option<TrayCommand> {
        unsafe {
            let menu = CreatePopupMenu().ok()?;
            for (id, label) in menu_items(paused, update) {
                if id == SEPARATOR {
                    let _ = AppendMenuW(menu, MF_SEPARATOR, 0, None);
                } else {
                    let _ = AppendMenuW(menu, MF_STRING, id as usize, &HSTRING::from(label));
                }
            }

            let mut pt = POINT::default();
            let _ = GetCursorPos(&mut pt);
            // Required so the menu closes when clicking elsewhere (documented quirk).
            let _ = SetForegroundWindow(self.hwnd);
            let cmd = TrackPopupMenu(
                menu,
                TPM_RETURNCMD | TPM_NONOTIFY | TPM_RIGHTBUTTON | TPM_BOTTOMALIGN,
                pt.x,
                pt.y,
                None,
                self.hwnd,
                None,
            );
            let _ = DestroyMenu(menu);
            match cmd.0 as u32 {
                ID_SETTINGS => Some(TrayCommand::OpenSettings),
                ID_PAUSE => Some(TrayCommand::TogglePause),
                ID_RESTART => Some(TrayCommand::Restart),
                ID_QUIT => Some(TrayCommand::Quit),
                ID_UPDATE => Some(TrayCommand::Update),
                _ => None,
            }
        }
    }
}

impl Drop for Tray {
    fn drop(&mut self) {
        unsafe {
            let _ = Shell_NotifyIconW(NIM_DELETE, &self.data());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn app_menu_has_the_notch_and_update_entries() {
        let en = menu_items_for(Language::En, true, false);
        assert!(en.iter().any(|(_, s)| *s == "Show notch"));
        let has = |items: &[(u32, &'static str)]| items.iter().any(|(_, s)| *s == "Install update");
        assert!(has(&menu_items_for(Language::En, false, true)));
        assert!(!has(&menu_items_for(Language::En, false, false)));
    }

    #[test]
    fn the_menu_is_translated() {
        assert!(menu_items_for(Language::Ja, false, false).iter().any(|(_, s)| *s == "設定"));
        assert!(menu_items_for(Language::Ko, true, false).iter().any(|(_, s)| *s == "노치 표시"));
    }
}
