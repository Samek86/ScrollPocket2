//! Notification-area (tray) icon and its right-click menu.

use windows::Win32::Foundation::HWND;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Shell::{
    NIF_ICON, NIF_MESSAGE, NIF_TIP, NIM_ADD, NIM_DELETE, NOTIFYICONDATAW, Shell_NotifyIconW,
};
use windows::Win32::UI::WindowsAndMessaging::LoadIconW;
use windows::core::PCWSTR;

use crate::config::Theme;
use crate::events::WM_APP_TRAY;
use crate::i18n::{self, Language, key};
use crate::render::device::RenderDevice;
use crate::sticky::menu::{self, MenuItem};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum TrayCommand {
    OpenSettings,
    TogglePause,
    Restart,
    Quit,
}

const ID_SETTINGS: u32 = 1;
const ID_PAUSE: u32 = 2;
const ID_RESTART: u32 = 3;
const ID_QUIT: u32 = 4;
/// A separator line in `menu_items`.
const SEPARATOR: u32 = 0;

/// 現在の言語でのメニュー項目。
pub fn menu_items(paused: bool) -> Vec<(u32, &'static str)> {
    menu_items_for(i18n::language(), paused)
}

/// `language` でのメニュー項目。id 0 は区切り線。
pub fn menu_items_for(language: Language, paused: bool) -> Vec<(u32, &'static str)> {
    let label = |key| i18n::text_in(language, key);
    let mut items = Vec::new();
    items.extend([
        (ID_SETTINGS, label(key::TRAY_SETTINGS)),
        (
            ID_PAUSE,
            label(if paused {
                key::TRAY_SHOW_NOTCH
            } else {
                key::TRAY_PAUSE_NOTCH
            }),
        ),
    ]);
    items.extend([
        (SEPARATOR, ""),
        (ID_RESTART, label(key::TRAY_RESTART)),
        (ID_QUIT, label(key::TRAY_QUIT)),
    ]);
    items
}

/// The same entries for the custom menu: id 0 becomes a real separator.
fn custom_menu_items(language: Language, paused: bool) -> Vec<MenuItem> {
    menu_items_for(language, paused)
        .into_iter()
        .map(|(id, label)| {
            if id == SEPARATOR {
                MenuItem::Separator
            } else {
                MenuItem::action(id.to_string(), label)
            }
        })
        .collect()
}

fn command(id: u32) -> Option<TrayCommand> {
    match id {
        ID_SETTINGS => Some(TrayCommand::OpenSettings),
        ID_PAUSE => Some(TrayCommand::TogglePause),
        ID_RESTART => Some(TrayCommand::Restart),
        ID_QUIT => Some(TrayCommand::Quit),
        _ => None,
    }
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
        NOTIFYICONDATAW {
            cbSize: size_of::<NOTIFYICONDATAW>() as u32,
            hWnd: self.hwnd,
            uID: 1,
            ..Default::default()
        }
    }

    /// Takes the icon away at once (quitting): the `Drop` delete that
    /// follows is harmless, and the user sees the app go even if a save
    /// on the way out is slow.
    pub fn remove(&self) {
        unsafe {
            let _ = Shell_NotifyIconW(NIM_DELETE, &self.data());
        }
    }

    /// Shows the menu at the cursor and returns the chosen command.
    pub fn show_menu(
        &self,
        dev: &RenderDevice,
        theme: &Theme,
        paused: bool,
    ) -> Option<TrayCommand> {
        let items = custom_menu_items(i18n::language(), paused);
        let chosen = menu::show(dev, theme, self.hwnd, items, |_| {})?;
        command(chosen.parse().ok()?)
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
    fn app_menu_has_the_notch_entries() {
        let en = menu_items_for(Language::En, true);
        assert!(en.iter().any(|(_, s)| *s == "Show notch"));
    }

    #[test]
    fn the_menu_is_translated() {
        assert!(
            menu_items_for(Language::Ja, false)
                .iter()
                .any(|(_, s)| *s == "設定")
        );
        assert!(
            menu_items_for(Language::Ko, true)
                .iter()
                .any(|(_, s)| *s == "노치 표시")
        );
    }

    #[test]
    fn custom_menu_maps_zero_to_a_separator() {
        let items = custom_menu_items(Language::En, true);
        assert!(items.iter().any(|item| matches!(item, MenuItem::Separator)));
        assert!(items.iter().any(|item| matches!(
            item,
            MenuItem::Action(action) if action.id == "1" && action.label == "Settings"
        )));
        assert_eq!(command(0), None);
        assert_eq!(command(ID_SETTINGS), Some(TrayCommand::OpenSettings));
        assert_eq!(command(ID_QUIT), Some(TrayCommand::Quit));
        assert_eq!(command(99), None);
    }
}
