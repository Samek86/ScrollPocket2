//! Sticky notes pinned to the desktop as small always-on-top windows.
//!
//! Each window is a composition visual with a solid paper colour. Its
//! non-client area is the header: dragging it moves the note, the edges
//! resize it, and `WM_EXITSIZEMOVE` writes the geometry back to the first
//! generation's `StickyNoteSetting.yaml`. Messages go to the island's
//! window, so the manager is never borrowed from inside a window procedure.

use std::cell::RefCell;
use std::collections::HashMap;
use std::sync::Once;

use windows::Foundation::Numerics::Vector2;
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows::Win32::Graphics::Gdi::{ClientToScreen, MONITOR_DEFAULTTONEAREST, MonitorFromPoint};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::HiDpi::GetDpiForWindow;
use windows::Win32::UI::Input::KeyboardAndMouse::{SetFocus, VK_BACK, VK_ESCAPE, VK_RETURN};
use windows::Win32::UI::WindowsAndMessaging::{
    AppendMenuW, CreatePopupMenu, CreateWindowExW, DefWindowProcW, DestroyMenu, DestroyWindow,
    GetClientRect, GetCursorPos, GetWindowLongPtrW, GetWindowRect, SetForegroundWindow,
    GWLP_USERDATA, HTBOTTOM, HTBOTTOMLEFT, HTBOTTOMRIGHT, HTCAPTION, HTCLIENT, HTLEFT, HTRIGHT,
    HTTOP, HTTOPLEFT, HTTOPRIGHT, HWND_NOTOPMOST, HWND_TOPMOST, IDC_ARROW, IDYES, LWA_ALPHA,
    LoadCursorW, MB_ICONQUESTION, MB_YESNO, MF_CHECKED, MF_POPUP, MF_SEPARATOR, MF_STRING,
    MF_UNCHECKED, MINMAXINFO, MessageBoxW, PostMessageW, RegisterClassExW, SWP_NOACTIVATE,
    SWP_NOMOVE, SWP_NOSIZE, SWP_SHOWWINDOW, SetLayeredWindowAttributes, SetWindowLongPtrW,
    SetWindowPos, ShowWindow, SW_SHOWNOACTIVATE, TPM_RETURNCMD, TPM_RIGHTBUTTON, TrackPopupMenu,
    WM_CHAR, WM_CLOSE, WM_DPICHANGED, WM_EXITSIZEMOVE, WM_GETMINMAXINFO, WM_KEYDOWN,
    WM_KILLFOCUS, WM_LBUTTONDOWN, WM_LBUTTONUP, WM_NCHITTEST, WM_NCCALCSIZE, WM_NCLBUTTONDOWN,
    WM_NCRBUTTONUP, WM_RBUTTONUP, WM_SIZE, WNDCLASSEXW, WS_EX_LAYERED, WS_EX_NOREDIRECTIONBITMAP,
    WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_POPUP, WS_THICKFRAME, SIZE_MINIMIZED, KillTimer, SetTimer,
};
use windows::core::{PCWSTR, Result, w};

use super::data::{StickyNote, StickyStore, MIN_HEIGHT, MIN_WIDTH};
use super::palette::{self, ink, ink_soft};
use crate::config::{Backdrop, Rgba, Theme};
use crate::events::WM_APP_STICKY;
use crate::layout::RectF;
use crate::log;
use crate::render::device::RenderDevice;
use crate::render::island::IslandVisual;
use crate::ui::painter::{Painter, TextCache, TextStyle, draw_on};

const CLASS: PCWSTR = w!("ScrollPocket2StickyNote");
const HEADER_H: f32 = 34.0;
const BUTTON: f32 = 24.0;
const PAD: f32 = 7.0;
const RESIZE_BORDER: f32 = 6.0;
const RADIUS: f32 = 9.0;

// The note menu's commands. Colours have a range of their own.
const CMD_NEW: usize = 0x1101;
const CMD_RENAME: usize = 0x1102;
const CMD_COLLAPSE: usize = 0x1103;
const CMD_HIDE: usize = 0x1104;
const CMD_DELETE: usize = 0x1105;
const CMD_TOPMOST: usize = 0x1106;
const CMD_KEEP_VISIBLE: usize = 0x1107;
const CMD_COLOR_BASE: usize = 0x1200;

const COLOR_KEYS: [&str; 6] = [
    crate::i18n::key::STICKY_COLOR_YELLOW,
    crate::i18n::key::STICKY_COLOR_BLUE,
    crate::i18n::key::STICKY_COLOR_GREEN,
    crate::i18n::key::STICKY_COLOR_PINK,
    crate::i18n::key::STICKY_COLOR_PURPLE,
    crate::i18n::key::STICKY_COLOR_WHITE,
];

thread_local! {
    /// Notes whose menu opens once the store borrow has been released.
    static PENDING_MENUS: RefCell<Vec<String>> = const { RefCell::new(Vec::new()) };
}

/// What the window procedure needs without borrowing the store.
struct Shared {
    island: HWND,
    editing: bool,
    minimized: bool,
    title_edit: String,
    title_fallback: String,
    pending_surrogate: Option<u16>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum MenuCommand {
    New,
    Rename,
    ToggleMinimized,
    Hide,
    Delete,
    Color(usize),
    ToggleTopmost,
    ToggleKeepVisible,
}

fn menu_command(raw: usize) -> Option<MenuCommand> {
    match raw {
        CMD_NEW => Some(MenuCommand::New),
        CMD_RENAME => Some(MenuCommand::Rename),
        CMD_COLLAPSE => Some(MenuCommand::ToggleMinimized),
        CMD_HIDE => Some(MenuCommand::Hide),
        CMD_DELETE => Some(MenuCommand::Delete),
        CMD_TOPMOST => Some(MenuCommand::ToggleTopmost),
        CMD_KEEP_VISIBLE => Some(MenuCommand::ToggleKeepVisible),
        _ => match raw.checked_sub(CMD_COLOR_BASE) {
            Some(index) if index < palette::COLORS.len() => Some(MenuCommand::Color(index)),
            _ => None,
        },
    }
}

/// What a note window tells the island's window.
#[repr(usize)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WindowMsg {
    Geometry = 1,
    Redraw = 2,
    Hide = 3,
    CycleColor = 4,
    Menu = 5,
    TitleCommit = 6,
    TitleCancel = 7,
}

impl WindowMsg {
    fn from_raw(raw: usize) -> Option<WindowMsg> {
        match raw {
            1 => Some(WindowMsg::Geometry),
            2 => Some(WindowMsg::Redraw),
            3 => Some(WindowMsg::Hide),
            4 => Some(WindowMsg::CycleColor),
            5 => Some(WindowMsg::Menu),
            6 => Some(WindowMsg::TitleCommit),
            7 => Some(WindowMsg::TitleCancel),
            _ => None,
        }
    }
}

fn register_class() {
    static ONCE: Once = Once::new();
    ONCE.call_once(|| unsafe {
        let Ok(instance) = GetModuleHandleW(None) else { return };
        let wc = WNDCLASSEXW {
            cbSize: size_of::<WNDCLASSEXW>() as u32,
            lpfnWndProc: Some(wndproc),
            hInstance: instance.into(),
            hCursor: LoadCursorW(None, IDC_ARROW).unwrap_or_default(),
            lpszClassName: CLASS,
            ..Default::default()
        };
        RegisterClassExW(&wc);
    });
}

unsafe fn shared_ref<'a>(hwnd: HWND) -> Option<&'a Shared> {
    let ptr = unsafe { GetWindowLongPtrW(hwnd, GWLP_USERDATA) } as *const Shared;
    unsafe { ptr.as_ref() }
}

unsafe fn shared_mut<'a>(hwnd: HWND) -> Option<&'a mut Shared> {
    let ptr = unsafe { GetWindowLongPtrW(hwnd, GWLP_USERDATA) } as *mut Shared;
    unsafe { ptr.as_mut() }
}

fn post(hwnd: HWND, msg: WindowMsg) {
    let Some(shared) = (unsafe { shared_ref(hwnd) }) else { return };
    let island = shared.island;
    if !island.0.is_null() {
        unsafe {
            let _ = PostMessageW(
                Some(island),
                WM_APP_STICKY,
                WPARAM(msg as usize),
                LPARAM(hwnd.0 as isize),
            );
        }
    }
}

/// Appends one UTF-16 code unit from `WM_CHAR`; returns whether the text grew.
fn push_title_char(shared: &mut Shared, code: u32) -> bool {
    if (0xD800..=0xDBFF).contains(&code) {
        shared.pending_surrogate = Some(code as u16);
        return false;
    }
    let scalar = if (0xDC00..=0xDFFF).contains(&code) {
        let Some(high) = shared.pending_surrogate.take() else { return false };
        0x10000 + (((high as u32 - 0xD800) << 10) | (code - 0xDC00))
    } else {
        shared.pending_surrogate = None;
        code
    };
    let Some(ch) = char::from_u32(scalar) else { return false };
    if ch.is_control() {
        return false;
    }
    shared.title_edit.push(ch);
    true
}

fn scale_of(hwnd: HWND) -> f32 {
    unsafe { GetDpiForWindow(hwnd).max(96) as f32 / 96.0 }
}

/// DIP rectangles of the header's menu, colour and close buttons.
fn buttons(w: f32) -> (RectF, RectF, RectF) {
    let close = RectF { x: w - PAD - BUTTON, y: (HEADER_H - BUTTON) / 2.0, w: BUTTON, h: BUTTON };
    let color = RectF { x: close.x - BUTTON - 2.0, ..close };
    let menu = RectF { x: color.x - BUTTON - 2.0, ..close };
    (menu, color, close)
}

fn client_size(hwnd: HWND) -> (f32, f32) {
    let mut rc = RECT::default();
    unsafe { GetClientRect(hwnd, &mut rc).ok() };
    let s = scale_of(hwnd);
    ((rc.right - rc.left) as f32 / s, (rc.bottom - rc.top) as f32 / s)
}

unsafe extern "system" fn wndproc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    unsafe {
        match msg {
            // The whole window is client area; the header is our title bar.
            WM_NCCALCSIZE if wp.0 != 0 => LRESULT(0),
            WM_NCHITTEST => {
                let (sx, sy) = ((lp.0 & 0xFFFF) as i16 as i32, ((lp.0 >> 16) & 0xFFFF) as i16 as i32);
                let mut rc = RECT::default();
                let _ = GetClientRect(hwnd, &mut rc);
                let mut origin = POINT::default();
                let _ = ClientToScreen(hwnd, &mut origin);
                let s = scale_of(hwnd);
                let (x, y) = ((sx - origin.x) as f32 / s, (sy - origin.y) as f32 / s);
                let (w, h) = ((rc.right - rc.left) as f32 / s, (rc.bottom - rc.top) as f32 / s);
                let edge = RESIZE_BORDER;
                let (left, right) = (x < edge, x >= w - edge);
                let (top, bottom) = (y < edge, y >= h - edge);
                let hit = match (left, right, top, bottom) {
                    (true, _, true, _) => HTTOPLEFT,
                    (_, true, true, _) => HTTOPRIGHT,
                    (true, _, _, true) => HTBOTTOMLEFT,
                    (_, true, _, true) => HTBOTTOMRIGHT,
                    (true, _, _, _) => HTLEFT,
                    (_, true, _, _) => HTRIGHT,
                    (_, _, true, _) => HTTOP,
                    (_, _, _, true) => HTBOTTOM,
                    _ => {
                        let (menu, color, close) = buttons(w);
                        let on_button =
                            menu.contains(x, y) || color.contains(x, y) || close.contains(x, y);
                        let editing = shared_ref(hwnd).is_some_and(|shared| shared.editing);
                        if y < HEADER_H && !on_button && !editing {
                            HTCAPTION
                        } else {
                            HTCLIENT
                        }
                    }
                };
                LRESULT(hit as isize)
            }
            WM_GETMINMAXINFO => {
                let info = lp.0 as *mut MINMAXINFO;
                if !info.is_null() {
                    let s = scale_of(hwnd);
                    let minimized = shared_ref(hwnd).is_some_and(|shared| shared.minimized);
                    let min_h = if minimized { HEADER_H } else { MIN_HEIGHT as f32 };
                    (*info).ptMinTrackSize.x = (MIN_WIDTH as f32 * s).round() as i32;
                    (*info).ptMinTrackSize.y = (min_h * s).round() as i32;
                }
                LRESULT(0)
            }
            WM_LBUTTONDOWN => {
                if shared_ref(hwnd).is_some_and(|shared| shared.editing) {
                    post(hwnd, WindowMsg::TitleCommit);
                }
                DefWindowProcW(hwnd, msg, wp, lp)
            }
            WM_NCLBUTTONDOWN => {
                if shared_ref(hwnd).is_some_and(|shared| shared.editing) {
                    post(hwnd, WindowMsg::TitleCommit);
                }
                DefWindowProcW(hwnd, msg, wp, lp)
            }
            WM_LBUTTONUP => {
                let (w, _) = client_size(hwnd);
                let (menu, color, close) = buttons(w);
                let s = scale_of(hwnd);
                let (x, y) = (((lp.0 & 0xFFFF) as i16) as f32 / s, (((lp.0 >> 16) & 0xFFFF) as i16) as f32 / s);
                if close.contains(x, y) {
                    post(hwnd, WindowMsg::Hide);
                    return LRESULT(0);
                }
                if color.contains(x, y) {
                    post(hwnd, WindowMsg::CycleColor);
                    return LRESULT(0);
                }
                if menu.contains(x, y) {
                    post(hwnd, WindowMsg::Menu);
                    return LRESULT(0);
                }
                DefWindowProcW(hwnd, msg, wp, lp)
            }
            WM_RBUTTONUP | WM_NCRBUTTONUP => {
                post(hwnd, WindowMsg::Menu);
                LRESULT(0)
            }
            WM_CHAR => {
                let changed = {
                    let Some(shared) = shared_mut(hwnd) else {
                        return DefWindowProcW(hwnd, msg, wp, lp);
                    };
                    if !shared.editing {
                        return DefWindowProcW(hwnd, msg, wp, lp);
                    }
                    push_title_char(shared, wp.0 as u32)
                };
                if changed {
                    post(hwnd, WindowMsg::Redraw);
                }
                LRESULT(0)
            }
            WM_KEYDOWN => {
                let action = {
                    let Some(shared) = shared_mut(hwnd) else {
                        return DefWindowProcW(hwnd, msg, wp, lp);
                    };
                    if !shared.editing {
                        return DefWindowProcW(hwnd, msg, wp, lp);
                    }
                    match wp.0 as u32 {
                        key if key == VK_BACK.0 as u32 => {
                            shared.pending_surrogate = None;
                            shared.title_edit.pop().map(|_| WindowMsg::Redraw)
                        }
                        key if key == VK_RETURN.0 as u32 => Some(WindowMsg::TitleCommit),
                        key if key == VK_ESCAPE.0 as u32 => Some(WindowMsg::TitleCancel),
                        _ => return DefWindowProcW(hwnd, msg, wp, lp),
                    }
                };
                if let Some(msg) = action {
                    post(hwnd, msg);
                }
                LRESULT(0)
            }
            WM_KILLFOCUS => {
                if shared_ref(hwnd).is_some_and(|shared| shared.editing) {
                    post(hwnd, WindowMsg::TitleCommit);
                }
                LRESULT(0)
            }
            WM_SIZE if wp.0 != SIZE_MINIMIZED as usize => {
                post(hwnd, WindowMsg::Redraw);
                LRESULT(0)
            }
            WM_EXITSIZEMOVE => {
                post(hwnd, WindowMsg::Geometry);
                LRESULT(0)
            }
            WM_DPICHANGED => {
                let suggested = lp.0 as *const RECT;
                if !suggested.is_null() {
                    let r = &*suggested;
                    let _ = SetWindowPos(
                        hwnd,
                        None,
                        r.left,
                        r.top,
                        r.right - r.left,
                        r.bottom - r.top,
                        SWP_NOACTIVATE | SWP_SHOWWINDOW,
                    );
                }
                post(hwnd, WindowMsg::Geometry);
                post(hwnd, WindowMsg::Redraw);
                LRESULT(0)
            }
            WM_CLOSE => {
                post(hwnd, WindowMsg::Hide);
                LRESULT(0)
            }
            _ => DefWindowProcW(hwnd, msg, wp, lp),
        }
    }
}

pub struct Desktop {
    dev: RenderDevice,
    theme: Theme,
    island: HWND,
    windows: HashMap<String, StickyWindow>,
}

impl Desktop {
    pub fn new(dev: RenderDevice, theme: Theme, island: HWND) -> Desktop {
        Desktop { dev, theme, island, windows: HashMap::new() }
    }

    pub fn set_theme(&mut self, theme: &Theme) {
        self.theme = theme.clone();
        for window in self.windows.values_mut() {
            window.theme = theme.clone();
            let _ = window.draw();
        }
    }

    pub fn is_open(&self, id: &str) -> bool {
        self.windows.contains_key(id)
    }

    /// Notes pinned before the app ended.
    pub fn restore(&mut self, store: &StickyStore) {
        let ids: Vec<String> = store
            .notes()
            .iter()
            .filter(|note| note.is_visible && !note.is_deleted && note.keep_visible_when_folded)
            .map(|note| note.id.clone())
            .collect();
        for id in ids {
            self.open(store, &id);
        }
    }

    pub fn open(&mut self, store: &StickyStore, id: &str) {
        if self.windows.contains_key(id) {
            self.sync(store, id);
            return;
        }
        let Some(note) = store.note(id) else { return };
        match StickyWindow::new(&self.dev, &self.theme, self.island, note) {
            Ok(window) => {
                self.windows.insert(id.to_string(), window);
            }
            Err(e) => log::debug(&format!("sticky note window failed: {e}")),
        }
    }

    pub fn close(&mut self, id: &str) {
        self.windows.remove(id);
    }

    pub fn sync(&mut self, store: &StickyStore, id: &str) {
        let Some(window) = self.windows.get_mut(id) else { return };
        let Some(note) = store.note(id) else { return };
        window.update_note(note);
    }

    fn id_for(&self, hwnd: HWND) -> Option<String> {
        self.windows
            .iter()
            .find(|(_, window)| window.hwnd == hwnd)
            .map(|(id, _)| id.clone())
    }

    pub fn on_message(&mut self, store: &mut StickyStore, raw: usize, hwnd: isize) {
        let Some(msg) = WindowMsg::from_raw(raw) else { return };
        let hwnd = HWND(hwnd as *mut _);
        let Some(id) = self.id_for(hwnd) else { return };
        match msg {
            WindowMsg::Redraw => {
                if let Some(window) = self.windows.get_mut(&id) {
                    window.refresh();
                }
            }
            WindowMsg::Geometry => {
                let mut rc = RECT::default();
                if unsafe { GetWindowRect(hwnd, &mut rc) }.is_err() {
                    return;
                }
                let scale = scale_of(hwnd) as f64;
                let (left, top) = (rc.left as f64 / scale, rc.top as f64 / scale);
                let (width, height) = (
                    (rc.right - rc.left) as f64 / scale,
                    (rc.bottom - rc.top) as f64 / scale,
                );
                let (minimized, stored_height) = store
                    .note(&id)
                    .map(|note| (note.is_minimized, note.height))
                    .unwrap_or((false, height));
                let height = if minimized { stored_height } else { height };
                store.set_note_geometry(&id, left, top, width, height);
                let _ = store.save();
                if let Some(window) = self.windows.get_mut(&id) {
                    window.refresh();
                }
            }
            WindowMsg::Hide => self.hide_note(store, &id),
            WindowMsg::CycleColor => {
                let next = store.note(&id).map(|note| palette::next(&note.color_key).to_string());
                if let Some(next) = next {
                    store.set_note_color(&id, &next);
                    let _ = store.save();
                    self.sync(store, &id);
                }
            }
            WindowMsg::Menu => self.request_menu(id),
            WindowMsg::TitleCommit => self.commit_title(store, &id),
            WindowMsg::TitleCancel => self.cancel_title(&id),
        }
    }

    fn hide_note(&mut self, store: &mut StickyStore, id: &str) {
        store.set_note_visible(id, false);
        store.set_note_keep_visible_when_folded(id, false);
        let _ = store.save();
        self.windows.remove(id);
    }

    fn start_title_edit(&mut self, id: &str, clear: bool) {
        let Some(window) = self.windows.get_mut(id) else { return };
        window.shared.editing = true;
        window.shared.pending_surrogate = None;
        window.shared.title_fallback = if clear { window.note.title.clone() } else { String::new() };
        window.shared.title_edit = if clear { String::new() } else { window.note.title.clone() };
        unsafe {
            let _ = SetForegroundWindow(window.hwnd);
            let _ = SetFocus(Some(window.hwnd));
        }
        let _ = window.draw();
    }

    fn commit_title(&mut self, store: &mut StickyStore, id: &str) {
        let (title, fallback) = {
            let Some(window) = self.windows.get_mut(id) else { return };
            if !window.shared.editing {
                return;
            }
            window.shared.editing = false;
            window.shared.pending_surrogate = None;
            (
                std::mem::take(&mut window.shared.title_edit),
                std::mem::take(&mut window.shared.title_fallback),
            )
        };
        let title = if title.is_empty() && !fallback.is_empty() { fallback } else { title };
        store.set_note_title(id, &title);
        let _ = store.save();
        self.sync(store, id);
    }

    fn cancel_title(&mut self, id: &str) {
        let Some(window) = self.windows.get_mut(id) else { return };
        if !window.shared.editing {
            return;
        }
        window.shared.editing = false;
        window.shared.pending_surrogate = None;
        window.shared.title_edit.clear();
        window.shared.title_fallback.clear();
        window.refresh();
    }

    fn request_menu(&self, id: String) {
        PENDING_MENUS.with(|pending| {
            let mut pending = pending.borrow_mut();
            if !pending.contains(&id) {
                pending.push(id);
            }
        });
        unsafe {
            if SetTimer(None, 0, 1, Some(menu_timer)) == 0 {
                PENDING_MENUS.with(|pending| pending.borrow_mut().clear());
            }
        }
    }

    fn run_menu(&mut self, store: &mut StickyStore, id: &str, command: MenuCommand) {
        match command {
            MenuCommand::New => {
                let (left, top) = store
                    .note(id)
                    .map(|note| (note.left, note.top))
                    .unwrap_or((100.0, 100.0));
                let new_id = store.create_note("");
                if let Some(note) = store.note_mut(&new_id) {
                    note.left = left + 28.0;
                    note.top = top + 28.0;
                    note.is_visible = true;
                    note.keep_visible_when_folded = true;
                }
                let _ = store.save();
                self.open(store, &new_id);
                self.start_title_edit(&new_id, true);
            }
            MenuCommand::Rename => self.start_title_edit(id, false),
            MenuCommand::ToggleMinimized => {
                let minimized = store.note(id).is_some_and(|note| note.is_minimized);
                store.set_note_minimized(id, !minimized);
                let _ = store.save();
                self.sync(store, id);
            }
            MenuCommand::Hide => self.hide_note(store, id),
            MenuCommand::Delete => {
                store.delete_note(id);
                let _ = store.save();
                self.windows.remove(id);
            }
            MenuCommand::Color(index) => {
                if let Some(color) = palette::COLORS.get(index) {
                    store.set_note_color(id, color.key);
                    let _ = store.save();
                    self.sync(store, id);
                }
            }
            MenuCommand::ToggleTopmost => {
                let topmost = store.note(id).is_some_and(|note| note.is_topmost);
                store.set_note_topmost(id, !topmost);
                let _ = store.save();
                self.sync(store, id);
            }
            MenuCommand::ToggleKeepVisible => {
                let keep = store.note(id).is_some_and(|note| note.keep_visible_when_folded);
                store.set_note_keep_visible_when_folded(id, !keep);
                let _ = store.save();
                self.sync(store, id);
            }
        }
    }
}

unsafe extern "system" fn menu_timer(_hwnd: HWND, _msg: u32, timer: usize, _time: u32) {
    unsafe {
        let _ = KillTimer(None, timer);
    }
    let pending: Vec<String> = PENDING_MENUS.with(|pending| pending.borrow_mut().drain(..).collect());
    for id in pending {
        show_menu_for(id);
    }
}

/// The note's right-click menu, shown without the store borrowed:
/// `TrackPopupMenu` runs its own message loop.
fn show_menu_for(id: String) {
    let Some((island, minimized, topmost, keep_visible, current_color, ask)) =
        super::with_desktop(|store, desktop| {
            if !desktop.is_open(&id) {
                return None;
            }
            let note = store.note(&id)?;
            Some((
                desktop.island,
                note.is_minimized,
                note.is_topmost,
                note.keep_visible_when_folded,
                note.color_key.clone(),
                store.settings().ask_before_delete,
            ))
        })
        .flatten()
    else {
        return;
    };
    let mut cursor = POINT::default();
    unsafe {
        let _ = GetCursorPos(&mut cursor);
    }
    let Ok(menu) = (unsafe { CreatePopupMenu() }) else { return };
    let Ok(colors) = (unsafe { CreatePopupMenu() }) else {
        unsafe {
            let _ = DestroyMenu(menu);
        }
        return;
    };
    unsafe {
        for (command, key) in [
            (CMD_NEW, crate::i18n::key::STICKY_MENU_NEW),
            (CMD_RENAME, crate::i18n::key::STICKY_MENU_RENAME),
            (
                CMD_COLLAPSE,
                if minimized {
                    crate::i18n::key::STICKY_MENU_EXPAND
                } else {
                    crate::i18n::key::STICKY_MENU_COLLAPSE
                },
            ),
            (CMD_HIDE, crate::i18n::key::STICKY_HIDE),
        ] {
            let text = windows::core::HSTRING::from(crate::i18n::text(key));
            let _ = AppendMenuW(menu, MF_STRING, command, PCWSTR(text.as_ptr()));
        }
        let _ = AppendMenuW(menu, MF_SEPARATOR, 0, PCWSTR::null());
        let text = windows::core::HSTRING::from(crate::i18n::text(crate::i18n::key::STICKY_DELETE));
        let _ = AppendMenuW(menu, MF_STRING, CMD_DELETE, PCWSTR(text.as_ptr()));
        let _ = AppendMenuW(menu, MF_SEPARATOR, 0, PCWSTR::null());
        for (index, color) in palette::COLORS.iter().enumerate() {
            let text = windows::core::HSTRING::from(crate::i18n::text(COLOR_KEYS[index]));
            let flags = if color.key.eq_ignore_ascii_case(&current_color) {
                MF_STRING | MF_CHECKED
            } else {
                MF_STRING | MF_UNCHECKED
            };
            let _ = AppendMenuW(colors, flags, CMD_COLOR_BASE + index, PCWSTR(text.as_ptr()));
        }
        let text = windows::core::HSTRING::from(crate::i18n::text(crate::i18n::key::STICKY_MENU_COLOR));
        let _ = AppendMenuW(menu, MF_POPUP, colors.0 as usize, PCWSTR(text.as_ptr()));
        let text =
            windows::core::HSTRING::from(crate::i18n::text(crate::i18n::key::STICKY_MENU_TOPMOST));
        let flags = if topmost { MF_STRING | MF_CHECKED } else { MF_STRING | MF_UNCHECKED };
        let _ = AppendMenuW(menu, flags, CMD_TOPMOST, PCWSTR(text.as_ptr()));
        let text = windows::core::HSTRING::from(
            crate::i18n::text(crate::i18n::key::STICKY_MENU_KEEP_VISIBLE),
        );
        let flags = if keep_visible { MF_STRING | MF_CHECKED } else { MF_STRING | MF_UNCHECKED };
        let _ = AppendMenuW(menu, flags, CMD_KEEP_VISIBLE, PCWSTR(text.as_ptr()));
        let _ = SetForegroundWindow(island);
        let command = TrackPopupMenu(
            menu,
            TPM_RETURNCMD | TPM_RIGHTBUTTON,
            cursor.x,
            cursor.y,
            None,
            island,
            None,
        );
        let _ = DestroyMenu(menu);
        if command.as_bool() {
            if let Some(command) = menu_command(command.0 as usize) {
                if command == MenuCommand::Delete && ask && !confirm_delete(island) {
                    return;
                }
                super::with_desktop(|store, desktop| {
                    desktop.run_menu(store, &id, command);
                });
            }
        }
    }
}

fn confirm_delete(owner: HWND) -> bool {
    let text = windows::core::HSTRING::from(crate::i18n::text(crate::i18n::key::STICKY_DELETE_CONFIRM));
    let caption = windows::core::HSTRING::from(crate::i18n::text(crate::i18n::key::STICKY_DELETE));
    unsafe { MessageBoxW(Some(owner), &text, &caption, MB_YESNO | MB_ICONQUESTION) == IDYES }
}

struct StickyWindow {
    hwnd: HWND,
    visual: IslandVisual,
    dev: RenderDevice,
    text: TextCache,
    theme: Theme,
    note: StickyNote,
    scale: f32,
    size: (f32, f32),
    shared: Box<Shared>,
}

impl StickyWindow {
    fn new(dev: &RenderDevice, theme: &Theme, island: HWND, note: &StickyNote) -> Result<Self> {
        register_class();
        let scale = monitor_scale_for_note(note);
        let minimized = note.is_minimized;
        let size = (
            note.width.max(MIN_WIDTH) as f32,
            if minimized { HEADER_H } else { note.height.max(MIN_HEIGHT) as f32 },
        );
        let base = WS_EX_TOOLWINDOW | WS_EX_NOREDIRECTIONBITMAP | WS_EX_LAYERED;
        let ex = if note.is_topmost { base | WS_EX_TOPMOST } else { base };
        let hwnd = unsafe {
            CreateWindowExW(
                ex,
                CLASS,
                w!("ScrollPocket2 sticky note"),
                WS_POPUP | WS_THICKFRAME,
                (note.left as f32 * scale).round() as i32,
                (note.top as f32 * scale).round() as i32,
                (size.0 * scale).round() as i32,
                (size.1 * scale).round() as i32,
                None,
                None,
                Some(GetModuleHandleW(None)?.into()),
                None,
            )?
        };
        let visual = match IslandVisual::new(dev, hwnd) {
            Ok(visual) => visual,
            Err(e) => {
                unsafe { DestroyWindow(hwnd).ok() };
                return Err(e);
            }
        };
        let shared = Box::new(Shared {
            island,
            editing: false,
            minimized,
            title_edit: String::new(),
            title_fallback: String::new(),
            pending_surrogate: None,
        });
        let shared_ptr = (&*shared as *const Shared) as isize;
        let mut window = StickyWindow {
            hwnd,
            visual,
            dev: dev.clone(),
            text: TextCache::default(),
            theme: theme.clone(),
            note: note.clone(),
            scale,
            size,
            shared,
        };
        unsafe {
            SetWindowLongPtrW(hwnd, GWLP_USERDATA, shared_ptr);
        }
        window.apply_visual(true)?;
        unsafe {
            let _ = ShowWindow(hwnd, SW_SHOWNOACTIVATE);
        }
        Ok(window)
    }

    fn apply_visual(&mut self, place: bool) -> Result<()> {
        let color = palette::get(&self.note.color_key);
        let theme = Theme {
            backdrop: Backdrop::Solid,
            tint: color.background,
            text: ink(),
            subtext: ink_soft(),
            accent: color.header,
        };
        self.visual.set_theme(&theme)?;
        let (w, h) = ((self.size.0 * self.scale).round(), (self.size.1 * self.scale).round());
        self.visual.set_shape(
            Vector2 { x: w, y: h },
            Vector2 { x: 0.0, y: 0.0 },
            RADIUS * self.scale,
            None,
            0.0,
            false,
        )?;
        self.visual.resize_content(&self.dev, w, h)?;
        self.apply_topmost();
        self.apply_opacity();
        self.draw()?;
        if place {
            unsafe {
                SetWindowPos(
                    self.hwnd,
                    None,
                    0,
                    0,
                    w as i32,
                    h as i32,
                    SWP_NOMOVE | SWP_NOACTIVATE | SWP_SHOWWINDOW,
                )?;
            }
        }
        Ok(())
    }

    fn apply_topmost(&self) {
        let after = if self.note.is_topmost { HWND_TOPMOST } else { HWND_NOTOPMOST };
        unsafe {
            let _ = SetWindowPos(self.hwnd, Some(after), 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE);
        }
    }

    fn apply_opacity(&self) {
        let alpha = (self.note.opacity.clamp(0.25, 1.0) * 255.0).round() as u8;
        unsafe {
            let _ = SetLayeredWindowAttributes(self.hwnd, windows::Win32::Foundation::COLORREF(0), alpha, LWA_ALPHA);
        }
    }

    fn update_note(&mut self, note: &StickyNote) {
        let target = (
            note.width.max(MIN_WIDTH) as f32,
            if note.is_minimized { HEADER_H } else { note.height.max(MIN_HEIGHT) as f32 },
        );
        let resized = (self.size.0 - target.0).abs() > 0.5 || (self.size.1 - target.1).abs() > 0.5;
        self.note = note.clone();
        self.shared.minimized = note.is_minimized;
        self.size = target;
        if resized {
            let _ = self.apply_visual(true);
        } else {
            let _ = self.apply_visual(false);
        }
    }

    fn refresh(&mut self) {
        let (w, h) = client_size(self.hwnd);
        if w <= 0.0 || h <= 0.0 {
            return;
        }
        self.scale = scale_of(self.hwnd);
        if self.note.is_minimized {
            self.size = (w, HEADER_H);
            if (h - HEADER_H).abs() > 0.5 {
                let _ = self.apply_visual(true);
            } else {
                let _ = self.apply_visual(false);
            }
        } else {
            self.size = (w, h);
            let _ = self.apply_visual(false);
        }
    }

    fn draw(&self) -> Result<()> {
        let color = palette::get(&self.note.color_key);
        let theme = Theme {
            backdrop: Backdrop::Solid,
            tint: color.background,
            text: ink(),
            subtext: ink_soft(),
            accent: color.header,
        };
        let (w, h) = self.size;
        let note = self.note.clone();
        let editing_title = self.shared.editing.then(|| self.shared.title_edit.clone());
        let font_size = if note.font_size > 0.0 { note.font_size as f32 } else { 15.0 };
        draw_on(self.visual.content_surface(), &self.dev.dwrite, &self.text, &theme, self.scale, |p| {
            draw_note(p, w, h, &note, color.header, font_size, editing_title.as_deref());
        })
    }
}

fn monitor_scale_for_note(note: &StickyNote) -> f32 {
    // The saved geometry is in DIPs; the monitor under its top-left corner
    // gives a close scale for the first creation. Once the window exists,
    // GetDpiForWindow is exact (and WM_DPICHANGED keeps it so).
    let at = POINT { x: note.left.round() as i32, y: note.top.round() as i32 };
    let monitor = unsafe { MonitorFromPoint(at, MONITOR_DEFAULTTONEAREST) };
    crate::monitors::info_for(monitor)
        .or_else(crate::monitors::cursor_monitor)
        .or_else(|| crate::monitors::enumerate().into_iter().find(|m| m.primary))
        .map(|m| m.scale)
        .unwrap_or(1.0)
}

fn draw_note(
    p: &mut Painter,
    w: f32,
    h: f32,
    note: &StickyNote,
    header: Rgba,
    font_size: f32,
    editing_title: Option<&str>,
) {
    let paper = palette::get(&note.color_key).background;
    p.round_rect(RectF { x: 0.0, y: 0.0, w, h }, RADIUS, paper);
    p.round_rect(RectF { x: 0.0, y: 0.0, w, h: HEADER_H }, RADIUS, header);
    // Square off the lower corners of the header strip.
    p.round_rect(RectF { x: 0.0, y: HEADER_H - RADIUS, w, h: RADIUS }, 0.0, header);

    let (menu, color, close) = buttons(w);
    p.icon('\u{E700}', menu, 12.0, ink());
    p.circle(color.x + color.w / 2.0, color.y + color.h / 2.0, 7.0, ink_soft());
    p.circle(color.x + color.w / 2.0, color.y + color.h / 2.0, 5.0, paper);
    p.icon('\u{E711}', close, 12.0, ink());

    let title_rect =
        RectF { x: PAD + 2.0, y: 0.0, w: (menu.x - PAD - 8.0).max(0.0), h: HEADER_H };
    let title_style = TextStyle { size: 12.5, weight: 600, color: ink(), ..TextStyle::default() };
    if let Some(edit) = editing_title {
        let input = RectF {
            x: title_rect.x - 3.0,
            y: 5.0,
            w: (title_rect.w + 3.0).max(0.0),
            h: HEADER_H - 10.0,
        };
        p.round_rect(input, 4.0, Rgba(255, 255, 255, 80));
        p.text(if edit.is_empty() { " " } else { edit }, title_rect, &title_style);
        let max_x = (title_rect.x + title_rect.w - 2.0).max(title_rect.x);
        let caret_x = (title_rect.x + p.text_width(edit, &title_style) + 1.0).min(max_x);
        p.round_rect(RectF { x: caret_x, y: 9.0, w: 1.0, h: HEADER_H - 18.0 }, 0.5, ink());
    } else {
        let title = if note.title.trim().is_empty() { " " } else { note.title.as_str() };
        p.text(title, title_rect, &title_style);
    }

    let body = RectF {
        x: PAD + 3.0,
        y: HEADER_H + 8.0,
        w: (w - 2.0 * (PAD + 3.0)).max(0.0),
        h: (h - HEADER_H - 14.0).max(0.0),
    };
    if !note.is_minimized && !note.plain_text.is_empty() {
        let style = TextStyle {
            size: font_size,
            color: ink(),
            ellipsis: false,
            ..TextStyle::default()
        };
        p.push_clip(body);
        if let Some(lines) = p.lines(&note.plain_text, body.w, &style) {
            p.draw_lines(&lines, body.x, body.y, ink());
        }
        p.pop_clip();
    }
}

impl Drop for StickyWindow {
    fn drop(&mut self) {
        unsafe {
            let _ = DestroyWindow(self.hwnd);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn menu_commands_map_to_actions_and_colours_keep_their_own_range() {
        assert_eq!(menu_command(CMD_NEW), Some(MenuCommand::New));
        assert_eq!(menu_command(CMD_RENAME), Some(MenuCommand::Rename));
        assert_eq!(menu_command(CMD_COLLAPSE), Some(MenuCommand::ToggleMinimized));
        assert_eq!(menu_command(CMD_HIDE), Some(MenuCommand::Hide));
        assert_eq!(menu_command(CMD_DELETE), Some(MenuCommand::Delete));
        assert_eq!(menu_command(CMD_TOPMOST), Some(MenuCommand::ToggleTopmost));
        assert_eq!(menu_command(CMD_KEEP_VISIBLE), Some(MenuCommand::ToggleKeepVisible));
        assert_eq!(menu_command(CMD_COLOR_BASE), Some(MenuCommand::Color(0)));
        assert_eq!(
            menu_command(CMD_COLOR_BASE + palette::COLORS.len() - 1),
            Some(MenuCommand::Color(palette::COLORS.len() - 1))
        );
        assert_eq!(menu_command(CMD_COLOR_BASE + palette::COLORS.len()), None);
        assert_eq!(menu_command(0), None);

        let commands = [
            CMD_NEW,
            CMD_RENAME,
            CMD_COLLAPSE,
            CMD_HIDE,
            CMD_DELETE,
            CMD_TOPMOST,
            CMD_KEEP_VISIBLE,
        ];
        for (at, command) in commands.iter().enumerate() {
            assert!(!commands[at + 1..].contains(command));
            assert!(*command < CMD_COLOR_BASE);
        }
    }
}
