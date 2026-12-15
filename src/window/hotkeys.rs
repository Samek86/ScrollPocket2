//! The keys that work in every app, registered with Windows for the
//! island's window. The `[shortcuts]` table of the config decides them.

use std::fmt;

use serde::{Deserialize, Deserializer, Serialize, Serializer};
use windows::Win32::Foundation::HWND;
use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetKeyState, HOT_KEY_MODIFIERS, MOD_ALT, MOD_CONTROL, MOD_NOREPEAT, MOD_SHIFT, MOD_WIN,
    RegisterHotKey, UnregisterHotKey, VK_BACK, VK_CAPITAL, VK_CONTROL, VK_DELETE,
    VK_DOWN, VK_END, VK_F1, VK_HOME, VK_INSERT, VK_LCONTROL, VK_LEFT, VK_LMENU,
    VK_LSHIFT, VK_LWIN, VK_MENU, VK_NEXT, VK_OEM_1, VK_OEM_2, VK_OEM_3, VK_OEM_4, VK_OEM_5,
    VK_OEM_6, VK_OEM_7, VK_OEM_COMMA, VK_OEM_MINUS, VK_OEM_PERIOD, VK_OEM_PLUS, VK_PAUSE,
    VK_PRIOR, VK_RETURN, VK_RIGHT, VK_RCONTROL, VK_RMENU, VK_RSHIFT, VK_RWIN, VK_SCROLL,
    VK_SHIFT, VK_SNAPSHOT, VK_SPACE, VK_TAB, VK_UP,
};

/// What a key does; its number with Windows.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum Job {
    /// ピルの表示に関係なく、ポケットを開閉する。
    ToggleIsland = 1,
    StickyNoteCreate,
    StickyNoteHide,
    StickyNoteDelete,
    StickyNoteShowAllHidden,
    StickyNoteHideAll,
    CaptureStartSelection,
    CaptureOpenImageFile,
    CaptureOpenClipboardImage,
    CaptureBringAllToFront,
    CaptureOpenClipboardPath,
    CaptureToggleDesktopIcons,
    ClockToggleDesktop,
    SettingsOpen,
    ExplorerNewFile,
}

pub const JOBS: [Job; 15] = [
    Job::ToggleIsland,
    Job::StickyNoteCreate,
    Job::StickyNoteHide,
    Job::StickyNoteDelete,
    Job::StickyNoteShowAllHidden,
    Job::StickyNoteHideAll,
    Job::CaptureStartSelection,
    Job::CaptureOpenImageFile,
    Job::CaptureOpenClipboardImage,
    Job::CaptureBringAllToFront,
    Job::CaptureOpenClipboardPath,
    Job::CaptureToggleDesktopIcons,
    Job::ClockToggleDesktop,
    Job::SettingsOpen,
    Job::ExplorerNewFile,
];

impl Job {
    pub fn from_id(id: usize) -> Option<Job> {
        JOBS.into_iter().find(|j| *j as usize == id)
    }

    /// `[shortcuts]` のキー。TOML の裸のキーにできる名前だけを使う。
    pub const fn config_key(self) -> &'static str {
        match self {
            Job::ToggleIsland => "main_window_toggle",
            Job::StickyNoteCreate => "sticky_note_create",
            Job::StickyNoteHide => "sticky_note_hide",
            Job::StickyNoteDelete => "sticky_note_delete",
            Job::StickyNoteShowAllHidden => "sticky_note_show_all_hidden",
            Job::StickyNoteHideAll => "sticky_note_hide_all",
            Job::CaptureStartSelection => "capture_start_selection",
            Job::CaptureOpenImageFile => "capture_open_image_file",
            Job::CaptureOpenClipboardImage => "capture_open_clipboard_image",
            Job::CaptureBringAllToFront => "capture_bring_all_to_front",
            Job::CaptureOpenClipboardPath => "capture_open_clipboard_path",
            Job::CaptureToggleDesktopIcons => "capture_toggle_desktop_icons",
            Job::ClockToggleDesktop => "clock_toggle_desktop",
            Job::SettingsOpen => "settings_open",
            Job::ExplorerNewFile => "explorer_new_file",
        }
    }

    /// 初代で無効だったものと、既定を持たないものは `off`。
    pub const fn default_shortcut(self) -> &'static str {
        match self {
            Job::ToggleIsland => "ctrl+alt+s",
            Job::StickyNoteCreate => "alt+n",
            Job::StickyNoteHide => "alt+h",
            Job::StickyNoteDelete => "alt+delete",
            Job::StickyNoteShowAllHidden => "alt+s",
            Job::StickyNoteHideAll => "off",
            Job::CaptureStartSelection => "ctrl+alt+c",
            Job::CaptureOpenImageFile => "off",
            Job::CaptureOpenClipboardImage => "off",
            Job::CaptureBringAllToFront => "off",
            Job::CaptureOpenClipboardPath => "off",
            Job::CaptureToggleDesktopIcons => "alt+pause",
            Job::ClockToggleDesktop => "ctrl+alt+k",
            Job::SettingsOpen => "ctrl+alt+,",
            Job::ExplorerNewFile => "off",
        }
    }

    pub fn default_hotkey(self) -> Hotkey {
        Hotkey::parse(self.default_shortcut()).unwrap_or_default()
    }

    pub fn from_key(key: &str) -> Option<Job> {
        JOBS.into_iter().find(|j| j.config_key() == key)
    }
}

/// A key with at least one of Ctrl, Alt, Shift and Win; or none at all.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub struct Hotkey(Option<(u32, u16)>);

const MODS: [(&str, HOT_KEY_MODIFIERS); 4] = [
    ("ctrl", MOD_CONTROL),
    ("alt", MOD_ALT),
    ("shift", MOD_SHIFT),
    ("win", MOD_WIN),
];

fn key_code(name: &str) -> Option<u16> {
    let vk = match name {
        "space" => VK_SPACE.0,
        "tab" => VK_TAB.0,
        "enter" | "return" => VK_RETURN.0,
        "backspace" | "back" => VK_BACK.0,
        "insert" | "ins" => VK_INSERT.0,
        "delete" | "del" => VK_DELETE.0,
        "home" => VK_HOME.0,
        "end" => VK_END.0,
        "pageup" | "pgup" => VK_PRIOR.0,
        "pagedown" | "pgdn" => VK_NEXT.0,
        "left" => VK_LEFT.0,
        "right" => VK_RIGHT.0,
        "up" => VK_UP.0,
        "down" => VK_DOWN.0,
        "pause" => VK_PAUSE.0,
        "capslock" => VK_CAPITAL.0,
        "printscreen" => VK_SNAPSHOT.0,
        "scrolllock" => VK_SCROLL.0,
        "`" => VK_OEM_3.0,
        ";" => VK_OEM_1.0,
        "/" => VK_OEM_2.0,
        "[" => VK_OEM_4.0,
        "\\" => VK_OEM_5.0,
        "]" => VK_OEM_6.0,
        "'" => VK_OEM_7.0,
        "," => VK_OEM_COMMA.0,
        "." => VK_OEM_PERIOD.0,
        "-" => VK_OEM_MINUS.0,
        "=" | "plus" => VK_OEM_PLUS.0,
        _ => {
            if let Some(n) = name.strip_prefix('f').and_then(|n| n.parse::<u16>().ok()) {
                return (1..=24).contains(&n).then(|| VK_F1.0 + n - 1);
            }
            let one = name.as_bytes();
            return (one.len() == 1 && one[0].is_ascii_alphanumeric())
                .then(|| u16::from(one[0].to_ascii_uppercase()));
        }
    };
    Some(vk)
}

fn key_name(vk: u16) -> Option<String> {
    let name = match vk {
        k if k == VK_SPACE.0 => "Space".into(),
        k if k == VK_TAB.0 => "Tab".into(),
        k if k == VK_RETURN.0 => "Enter".into(),
        k if k == VK_BACK.0 => "Backspace".into(),
        k if k == VK_INSERT.0 => "Insert".into(),
        k if k == VK_DELETE.0 => "Delete".into(),
        k if k == VK_HOME.0 => "Home".into(),
        k if k == VK_END.0 => "End".into(),
        k if k == VK_PRIOR.0 => "PageUp".into(),
        k if k == VK_NEXT.0 => "PageDown".into(),
        k if k == VK_LEFT.0 => "Left".into(),
        k if k == VK_RIGHT.0 => "Right".into(),
        k if k == VK_UP.0 => "Up".into(),
        k if k == VK_DOWN.0 => "Down".into(),
        k if k == VK_PAUSE.0 => "Pause".into(),
        k if k == VK_CAPITAL.0 => "CapsLock".into(),
        k if k == VK_SNAPSHOT.0 => "PrintScreen".into(),
        k if k == VK_SCROLL.0 => "ScrollLock".into(),
        k if k == VK_OEM_3.0 => "`".into(),
        k if k == VK_OEM_1.0 => ";".into(),
        k if k == VK_OEM_2.0 => "/".into(),
        k if k == VK_OEM_4.0 => "[".into(),
        k if k == VK_OEM_5.0 => "\\".into(),
        k if k == VK_OEM_6.0 => "]".into(),
        k if k == VK_OEM_7.0 => "'".into(),
        k if k == VK_OEM_COMMA.0 => ",".into(),
        k if k == VK_OEM_PERIOD.0 => ".".into(),
        k if k == VK_OEM_MINUS.0 => "-".into(),
        k if k == VK_OEM_PLUS.0 => "=".into(),
        k if (VK_F1.0..VK_F1.0 + 24).contains(&k) => format!("F{}", k - VK_F1.0 + 1),
        k if k < 128 && char::from(k as u8).is_ascii_alphanumeric() => {
            char::from(k as u8).to_string()
        }
        _ => return None,
    };
    Some(name)
}

impl Hotkey {
    /// `"ctrl+shift+x"`, or `"off"`. A letter alone (or with Shift only)
    /// would be lost for typing, so it is refused.
    pub fn parse(s: &str) -> Option<Hotkey> {
        let s = s.trim().to_ascii_lowercase();
        if s == "off" {
            return Some(Hotkey(None));
        }
        let mut parts: Vec<&str> = s.split('+').map(str::trim).collect();
        let vk = key_code(parts.pop()?)?;
        let mut mods = 0;
        for p in parts {
            mods |= MODS.iter().find(|(n, _)| *n == p)?.1.0;
        }
        let wanted = MOD_CONTROL.0 | MOD_ALT.0 | MOD_WIN.0;
        (mods & wanted != 0).then_some(Hotkey(Some((mods, vk))))
    }

    /// The key captured by the Settings page, with the modifiers down now.
    pub fn from_parts(mods: u32, vk: u16) -> Option<Hotkey> {
        let mods = mods & (MOD_CONTROL.0 | MOD_ALT.0 | MOD_SHIFT.0 | MOD_WIN.0);
        let wanted = MOD_CONTROL.0 | MOD_ALT.0 | MOD_WIN.0;
        if mods & wanted == 0 {
            return None;
        }
        key_name(vk)?;
        Some(Hotkey(Some((mods, vk))))
    }

    pub fn is_on(self) -> bool {
        self.0.is_some()
    }

    /// `"ctrl+alt+c"`, or `"off"`, as written in config.toml.
    pub fn config_string(self) -> String {
        match self.0 {
            None => "off".into(),
            Some(_) => self.to_string().to_ascii_lowercase(),
        }
    }
}

/// The modifiers held down at this moment, for the Settings key capture.
pub fn pressed_modifiers() -> u32 {
    let mut mods = 0;
    unsafe {
        if GetKeyState(i32::from(VK_CONTROL.0)) < 0 {
            mods |= MOD_CONTROL.0;
        }
        if GetKeyState(i32::from(VK_MENU.0)) < 0 {
            mods |= MOD_ALT.0;
        }
        if GetKeyState(i32::from(VK_SHIFT.0)) < 0 {
            mods |= MOD_SHIFT.0;
        }
        if GetKeyState(i32::from(VK_LWIN.0)) < 0 || GetKeyState(i32::from(VK_RWIN.0)) < 0 {
            mods |= MOD_WIN.0;
        }
    }
    mods
}

/// A modifier on its own: the Settings page waits for the real key.
pub fn is_modifier_key(vk: u16) -> bool {
    [
        VK_CONTROL.0,
        VK_LCONTROL.0,
        VK_RCONTROL.0,
        VK_MENU.0,
        VK_LMENU.0,
        VK_RMENU.0,
        VK_SHIFT.0,
        VK_LSHIFT.0,
        VK_RSHIFT.0,
        VK_LWIN.0,
        VK_RWIN.0,
    ]
    .contains(&vk)
}

/// "Alt+Space", as people write it.
impl fmt::Display for Hotkey {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let Some((mods, vk)) = self.0 else { return f.write_str("Off") };
        for (name, m) in MODS {
            if mods & m.0 != 0 {
                write!(f, "{}{}+", name[..1].to_uppercase(), &name[1..])?;
            }
        }
        match key_name(vk) {
            Some(name) => f.write_str(&name),
            None => write!(f, "VK{vk}"),
        }
    }
}

impl Serialize for Hotkey {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(&self.config_string())
    }
}

impl<'de> Deserialize<'de> for Hotkey {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let s = String::deserialize(d)?;
        Hotkey::parse(&s).ok_or_else(|| {
            serde::de::Error::custom(format!(
                "unknown keys {s:?}, expected something like \"alt+space\" or \"off\""
            ))
        })
    }
}

/// The keys registered now, one per job.
#[derive(Default)]
pub struct Hotkeys([Hotkey; JOBS.len()]);

impl Hotkeys {
    /// Registers `key` for `job` in place of its old one; false when
    /// another program has it.
    pub fn set(&mut self, hwnd: HWND, job: Job, key: Hotkey) -> bool {
        let slot = &mut self.0[job as usize - 1];
        if *slot == key {
            return true;
        }
        unsafe {
            if slot.0.is_some() {
                let _ = UnregisterHotKey(Some(hwnd), job as i32);
            }
            let ours = match key.0 {
                Some((mods, vk)) => RegisterHotKey(
                    Some(hwnd),
                    job as i32,
                    HOT_KEY_MODIFIERS(mods) | MOD_NOREPEAT,
                    u32::from(vk),
                )
                .is_ok(),
                None => true,
            };
            // Refused: the next call tries again.
            *slot = if ours { key } else { Hotkey::default() };
            ours
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keys_are_read_as_people_write_them() {
        assert_eq!(Hotkey::parse("alt+space").unwrap().to_string(), "Alt+Space");
        assert_eq!(Hotkey::parse(" Ctrl + Shift + x ").unwrap().to_string(), "Ctrl+Shift+X");
        assert_eq!(Hotkey::parse("ctrl+alt+s").unwrap().to_string(), "Ctrl+Alt+S");
        assert_eq!(Hotkey::parse("win+f12").unwrap().to_string(), "Win+F12");
        assert_eq!(Hotkey::parse("alt+delete").unwrap().to_string(), "Alt+Delete");
        assert_eq!(Hotkey::parse("alt+pause").unwrap().to_string(), "Alt+Pause");
        assert_eq!(Hotkey::parse("alt+;").unwrap().to_string(), "Alt+;");
        assert_eq!(Hotkey::parse("ctrl+alt+,").unwrap().to_string(), "Ctrl+Alt+,");
        assert_eq!(Hotkey::parse("ctrl+alt+left").unwrap().to_string(), "Ctrl+Alt+Left");
        assert_eq!(Hotkey::parse("off").unwrap(), Hotkey::default());
    }

    #[test]
    fn keys_needed_for_typing_are_refused() {
        for s in [
            "a",
            "space",
            "shift+a",
            "shift+f1",
            "ctrl+",
            "ctrl+nonsense",
            "foo+a",
            "",
            "alt+f25",
            "alt+unknown",
        ] {
            assert_eq!(Hotkey::parse(s), None, "{s:?}");
        }
    }

    #[test]
    fn keys_round_trip_through_display_config_and_serde() {
        for job in JOBS {
            let key = job.default_hotkey();
            assert_eq!(key, Hotkey::parse(job.default_shortcut()).unwrap(), "{job:?}");
            let config = key.config_string();
            assert_eq!(Hotkey::parse(&config).unwrap(), key, "{config}");
            let json = serde_json::to_string(&key).unwrap();
            assert_eq!(serde_json::from_str::<Hotkey>(&json).unwrap(), key, "{json}");
        }
        for text in [
            "ctrl+shift+f24",
            "alt+pageup",
            "win+.",
            "ctrl+alt+/",
            "ctrl+alt+[",
            "ctrl+alt+\\",
            "ctrl+alt+=",
        ] {
            let key = Hotkey::parse(text).unwrap();
            assert_eq!(Hotkey::parse(&key.to_string()).unwrap(), key, "{text}");
            assert_eq!(Hotkey::parse(&key.config_string()).unwrap(), key, "{text}");
        }
    }

    #[test]
    fn every_job_has_one_default_and_a_config_key() {
        let mut keys: Vec<&str> = JOBS.iter().map(|j| j.config_key()).collect();
        keys.sort_unstable();
        keys.dedup();
        assert_eq!(keys.len(), JOBS.len());
        assert_eq!(JOBS.len(), 15);
        assert_eq!(Job::from_key("capture_start_selection"), Some(Job::CaptureStartSelection));
        assert_eq!(Job::from_key("no_such_action"), None);
        assert_eq!(Job::ToggleIsland.default_shortcut(), "ctrl+alt+s");
        assert_eq!(Job::CaptureStartSelection.default_shortcut(), "ctrl+alt+c");
        assert_eq!(Job::ClockToggleDesktop.default_shortcut(), "ctrl+alt+k");
        assert_eq!(Job::SettingsOpen.default_shortcut(), "ctrl+alt+,");
        for job in [
            Job::StickyNoteHideAll,
            Job::CaptureOpenImageFile,
            Job::CaptureOpenClipboardImage,
            Job::CaptureBringAllToFront,
            Job::CaptureOpenClipboardPath,
            Job::ExplorerNewFile,
        ] {
            assert_eq!(job.default_shortcut(), "off", "{job:?}");
            assert!(!job.default_hotkey().is_on(), "{job:?}");
        }
    }

    #[test]
    fn jobs_come_back_from_their_numbers() {
        for j in JOBS {
            assert_eq!(Job::from_id(j as usize), Some(j));
        }
        assert_eq!(Job::from_id(0), None);
        assert_eq!(Job::from_id(JOBS.len() + 1), None);
    }
}