//! Sticky notes pinned to the desktop as small always-on-top windows.
//!
//! Each window is a composition visual with a solid paper colour. Its
//! non-client area is the header: dragging it moves the note, the edges
//! resize it, and `WM_EXITSIZEMOVE` writes the geometry back to the first
//! generation's `StickyNoteSetting.yaml`. Messages go to the island's
//! window, so the manager is never borrowed from inside a window procedure.

use std::cell::RefCell;
use std::collections::HashMap;
use std::mem;
use std::sync::Once;

use windows::Foundation::Numerics::Vector2;
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows::Win32::Graphics::DirectWrite::IDWriteTextLayout;
use windows::Win32::Graphics::Gdi::{
    ClientToScreen, MONITOR_DEFAULTTONEAREST, MonitorFromPoint, ScreenToClient,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::HiDpi::GetDpiForWindow;
use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetKeyState, ReleaseCapture, SetCapture, SetFocus, TME_LEAVE, TRACKMOUSEEVENT, TrackMouseEvent,
    VIRTUAL_KEY, VK_A, VK_B, VK_BACK, VK_C, VK_CONTROL, VK_DELETE, VK_DOWN, VK_END, VK_ESCAPE,
    VK_HOME, VK_I, VK_LEFT, VK_NEXT, VK_PRIOR, VK_RETURN, VK_RIGHT, VK_SHIFT, VK_TAB, VK_U, VK_UP,
    VK_V, VK_X, VK_Y, VK_Z,
};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, GWLP_USERDATA, GetClientRect, GetCursorPos,
    GetWindowLongPtrW, GetWindowRect, HTBOTTOM, HTBOTTOMLEFT, HTBOTTOMRIGHT, HTCAPTION, HTCLIENT,
    HTLEFT, HTRIGHT, HTTOP, HTTOPLEFT, HTTOPRIGHT, HWND_NOTOPMOST, HWND_TOPMOST, IDC_ARROW, IDYES,
    KillTimer, LWA_ALPHA, LoadCursorW, MB_ICONQUESTION, MB_YESNO, MINMAXINFO, MessageBoxW,
    PostMessageW, RegisterClassExW, SIZE_MINIMIZED, SW_SHOWNOACTIVATE, SWP_NOACTIVATE, SWP_NOMOVE,
    SWP_NOSIZE, SWP_SHOWWINDOW, SetForegroundWindow, SetLayeredWindowAttributes, SetTimer,
    SetWindowLongPtrW, SetWindowPos, ShowWindow, WM_CHAR, WM_CLOSE, WM_DPICHANGED, WM_EXITSIZEMOVE,
    WM_GETMINMAXINFO, WM_IME_COMPOSITION, WM_IME_ENDCOMPOSITION, WM_IME_STARTCOMPOSITION,
    WM_KEYDOWN, WM_KILLFOCUS, WM_LBUTTONDBLCLK, WM_LBUTTONDOWN, WM_LBUTTONUP,
    WM_MOUSEMOVE, WM_MOUSEWHEEL, WM_NCCALCSIZE, WM_NCHITTEST, WM_NCLBUTTONDBLCLK, WM_NCLBUTTONDOWN,
    WM_NCRBUTTONUP, WM_RBUTTONUP, WM_SETCURSOR, WM_SETFOCUS, WM_SIZE, WM_TIMER, WNDCLASSEXW,
    WS_EX_LAYERED, WS_EX_NOREDIRECTIONBITMAP, WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_POPUP,
    WS_THICKFRAME,
};
use windows::core::{PCWSTR, Result, w};

use super::data::{
    DEFAULT_FONT_SIZE, MAX_FONT_SIZE, MIN_FONT_SIZE, MIN_HEIGHT, MIN_WIDTH, StickyNote, StickyStore,
};
use super::edit::{Editor, FormatFlags, Pos};
use super::menu::{self, ActionItem, FormatPanel, MenuColor, MenuItem};
use super::palette::{self, ink, ink_soft};
use super::rich::{Align as DocAlign, Document, ListKind};
use crate::clipboard::watch::{self, Payload};
use crate::config::{Backdrop, MAIN_COLOR_DEEP, Rgba, Theme};
use crate::events::WM_APP_STICKY;
use crate::i18n::{self, key};
use crate::layout::RectF;
use crate::log;
use crate::render::device::RenderDevice;
use crate::render::island::IslandVisual;
use crate::ui::cursor::CursorKind;
use crate::ui::tooltip::{ANCHOR_GAP, MeasuredTooltip, Tooltip, place_anchored};
use crate::window::tooltip::TooltipWindow;
use crate::ui::painter::{
    Align as PaintAlign, Painter, RichRun, TextCache, TextStyle, draw_on, layout_caret_rect,
    layout_hit_test, layout_metrics, layout_range_rects,
};

const CLASS: PCWSTR = w!("ScrollPocket2StickyNote");
const HEADER_H: f32 = 28.0;
const HEADER_MENU_COL_W: f32 = 28.0;
const HEADER_TOGGLE_COL_W: f32 = 26.0;
const HEADER_SIDE_COL_W: f32 = 28.0;
const HEADER_BUTTON: f32 = 26.0;
const HEADER_TOGGLE: f32 = 24.0;
const BODY_PAD: f32 = 7.0;
const RESIZE_BORDER: f32 = 6.0;
const RADIUS: f32 = 8.0;
const NOTE_BORDER: Rgba = Rgba(0x00, 0x00, 0x00, 0x55);
const HEADER_HOVER: Rgba = Rgba(0x00, 0x00, 0x00, 0x22);
const HEADER_PRESSED: Rgba = Rgba(0x00, 0x00, 0x00, 0x33);

/// From Win32_UI_Controls; defined here to avoid pulling in that feature.
const WM_MOUSELEAVE: u32 = 0x02A3;

const COLOR_KEYS: [&str; 6] = [
    crate::i18n::key::STICKY_COLOR_YELLOW,
    crate::i18n::key::STICKY_COLOR_BLUE,
    crate::i18n::key::STICKY_COLOR_GREEN,
    crate::i18n::key::STICKY_COLOR_PINK,
    crate::i18n::key::STICKY_COLOR_PURPLE,
    crate::i18n::key::STICKY_COLOR_WHITE,
];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum MenuKind {
    Note,
    Body,
}

#[derive(Clone, Debug)]
struct PendingMenu {
    id: String,
    kind: MenuKind,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum FormatOp {
    Bold,
    Italic,
    Underline,
    Strike,
    Bullets,
    Numbering,
    AlignLeft,
    AlignCenter,
    AlignRight,
    ClearFormat,
}

#[derive(Clone, Debug)]
enum BodyAction {
    Undo,
    Cut,
    Copy,
    Paste,
    PastePlain,
    Delete,
    SelectAll,
    Format(FormatOp),
    InsertDate,
    InsertTime,
    Color(usize),
}

thread_local! {
    /// Notes whose menu opens once the store borrow has been released.
    static PENDING_MENUS: RefCell<Vec<PendingMenu>> = const { RefCell::new(Vec::new()) };
}

const TIMER_CARET: usize = 1;
const CARET_BLINK_MS: u32 = 530;
const LIST_INDENT: f32 = 22.0;
const WHEEL_STEP: f32 = 48.0;

#[derive(Clone, Debug)]
struct ParaGeom {
    top: f32,
    height: f32,
    text_x: f32,
    width: f32,
    text: String,
    layout: Option<IDWriteTextLayout>,
}

#[derive(Clone, Debug, Default)]
struct BodyGeometry {
    body: RectF,
    content_height: f32,
    paragraphs: Vec<ParaGeom>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum HeaderButton {
    Menu,
    KeepVisible,
    Pin,
    Collapse,
    Close,
}

#[derive(Clone, Copy, Debug)]
struct HeaderButtons {
    menu: RectF,
    keep: RectF,
    pin: RectF,
    collapse: RectF,
    close: RectF,
}

impl HeaderButtons {
    fn new(w: f32) -> HeaderButtons {
        // StickyNoteWindow.xaml's header columns: 28, *, 26, 26, 28, 28.
        let menu = RectF {
            x: (HEADER_MENU_COL_W - HEADER_BUTTON) / 2.0,
            y: 1.0,
            w: HEADER_BUTTON,
            h: HEADER_BUTTON,
        };
        let close_col = w - HEADER_SIDE_COL_W;
        let close = RectF {
            x: close_col + (HEADER_SIDE_COL_W - HEADER_BUTTON) / 2.0,
            y: 1.0,
            w: HEADER_BUTTON,
            h: HEADER_BUTTON,
        };
        let collapse_col = close_col - HEADER_SIDE_COL_W;
        let collapse = RectF {
            x: collapse_col + (HEADER_SIDE_COL_W - HEADER_BUTTON) / 2.0,
            y: 1.0,
            w: HEADER_BUTTON,
            h: HEADER_BUTTON,
        };
        let pin = RectF {
            x: collapse_col - HEADER_TOGGLE_COL_W,
            y: 2.0,
            w: HEADER_TOGGLE,
            h: HEADER_TOGGLE,
        };
        let keep = RectF {
            x: pin.x - HEADER_TOGGLE_COL_W,
            y: 2.0,
            w: HEADER_TOGGLE,
            h: HEADER_TOGGLE,
        };
        HeaderButtons {
            menu,
            keep,
            pin,
            collapse,
            close,
        }
    }

    fn at(&self, x: f32, y: f32) -> Option<HeaderButton> {
        if self.menu.contains(x, y) {
            Some(HeaderButton::Menu)
        } else if self.keep.contains(x, y) {
            Some(HeaderButton::KeepVisible)
        } else if self.pin.contains(x, y) {
            Some(HeaderButton::Pin)
        } else if self.collapse.contains(x, y) {
            Some(HeaderButton::Collapse)
        } else if self.close.contains(x, y) {
            Some(HeaderButton::Close)
        } else {
            None
        }
    }

    fn anchor(self, button: HeaderButton) -> RectF {
        match button {
            HeaderButton::Menu => self.menu,
            HeaderButton::KeepVisible => self.keep,
            HeaderButton::Pin => self.pin,
            HeaderButton::Collapse => self.collapse,
            HeaderButton::Close => self.close,
        }
    }

    fn title_rect(&self) -> RectF {
        let x = HEADER_MENU_COL_W + 2.0;
        RectF {
            x,
            y: 0.0,
            w: (self.keep.x - 4.0 - x).max(0.0),
            h: HEADER_H,
        }
    }

    fn title_input_rect(&self) -> RectF {
        let title = self.title_rect();
        RectF {
            x: title.x,
            y: 3.0,
            w: title.w,
            h: 22.0,
        }
    }
}

fn body_rect(w: f32, h: f32) -> RectF {
    RectF {
        x: BODY_PAD,
        y: HEADER_H + BODY_PAD,
        w: (w - 2.0 * BODY_PAD).max(0.0),
        h: (h - HEADER_H - 2.0 * BODY_PAD).max(0.0),
    }
}

fn line_height(font_size: f32) -> f32 {
    14.0f32.max(font_size * 1.25)
}

fn note_font_size(note: &StickyNote) -> f32 {
    if note.font_size > 0.0 {
        note.font_size as f32
    } else {
        DEFAULT_FONT_SIZE as f32
    }
}

fn mouse_xy(lp: LPARAM) -> (f32, f32) {
    (
        ((lp.0 & 0xFFFF) as i16) as f32,
        (((lp.0 >> 16) & 0xFFFF) as i16) as f32,
    )
}

fn track_mouse_leave(hwnd: HWND, tracking: &mut bool) {
    if *tracking {
        return;
    }
    let mut tme = TRACKMOUSEEVENT {
        cbSize: size_of::<TRACKMOUSEEVENT>() as u32,
        dwFlags: TME_LEAVE,
        hwndTrack: hwnd,
        dwHoverTime: 0,
    };
    *tracking = unsafe { TrackMouseEvent(&mut tme).is_ok() };
}

fn header_button_at(w: f32, x: f32, y: f32) -> Option<HeaderButton> {
    (y < HEADER_H)
        .then(|| HeaderButtons::new(w).at(x, y))
        .flatten()
}

fn header_tip_key(button: HeaderButton, minimized: bool) -> &'static str {
    match button {
        HeaderButton::Menu => key::TIP_STICKY_MENU,
        HeaderButton::KeepVisible => key::STICKY_MENU_KEEP_VISIBLE,
        HeaderButton::Pin => key::STICKY_MENU_TOPMOST,
        HeaderButton::Collapse => {
            if minimized {
                key::STICKY_MENU_EXPAND
            } else {
                key::STICKY_MENU_COLLAPSE
            }
        }
        HeaderButton::Close => key::STICKY_HIDE,
    }
}

/// The header button's tip. `topmost` and `keep_visible` are the toggles
/// the button reflects; the tip names the command either way.
fn header_tip_text(
    button: HeaderButton,
    minimized: bool,
    _topmost: bool,
    _keep_visible: bool,
) -> &'static str {
    i18n::text(header_tip_key(button, minimized))
}

/// The click's repaint runs after the button is released, which would
/// show the tip again before a menu opens. Hide now; the pointer moving
/// clears the hold.
fn suppress_header_tip(hwnd: HWND) {
    if let Some(shared) = unsafe { shared_mut(hwnd) } {
        shared.tip_hold = true;
    }
    hide_header_tip_now(hwnd);
}

fn hide_header_tip_now(hwnd: HWND) {
    let _ = super::STATE.try_with(|cell| {
        let Ok(mut state) = cell.try_borrow_mut() else {
            return;
        };
        let Some(desktop) = state.desktop.as_mut() else {
            return;
        };
        if let Some(window) = desktop
            .windows
            .values_mut()
            .find(|window| window.hwnd == hwnd)
        {
            window.hide_header_tip();
        }
    });
}

fn header_button_bg(button: HeaderButton, toggled: bool, shared: &Shared) -> Option<Rgba> {
    if toggled {
        Some(MAIN_COLOR_DEEP)
    } else if shared.pressed_button == Some(button) {
        Some(HEADER_PRESSED)
    } else if shared.hover_button == Some(button) {
        Some(HEADER_HOVER)
    } else {
        None
    }
}

#[derive(Default)]
struct InputResult {
    handled: bool,
    changed: bool,
    redraw: bool,
    flush: bool,
    stop_caret: bool,
}

/// What the window procedure needs without borrowing the store.
struct Shared {
    island: HWND,
    /// The title is being renamed (the body is not editable then).
    editing: bool,
    minimized: bool,
    title_edit: String,
    title_fallback: String,
    pending_surrogate: Option<u16>,
    editor: Editor,
    font_size: f32,
    body_focused: bool,
    caret_on: bool,
    /// The IME is composing: its keys must not reach the note.
    ime_composing: bool,
    /// Where the body or title caret was last drawn, in client DIPs.
    caret_rect: Option<RectF>,
    /// Last IME target placed, so a caret blink doesn't move it again.
    ime_placed: Option<(i32, i32, i32)>,
    dragging: bool,
    hover_button: Option<HeaderButton>,
    pressed_button: Option<HeaderButton>,
    /// A header click: stay hidden until the pointer moves.
    tip_hold: bool,
    tracking_mouse: bool,
    scroll: f32,
    follow_caret: bool,
    dirty: bool,
    geometry: BodyGeometry,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum MenuCommand {
    New,
    Rename,
    ToggleMinimized,
    Hide,
    Delete,
    Color(usize),
    Reminder(super::data::ReminderPreset),
    ToggleTopmost,
    ToggleKeepVisible,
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
    BodyChanged = 8,
    BodyBlur = 9,
    BodyMenu = 10,
    ToggleMinimized = 11,
    ToggleTopmost = 12,
    ToggleKeepVisible = 13,
    FontBigger = 14,
    FontSmaller = 15,
    Repaint = 16,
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
            8 => Some(WindowMsg::BodyChanged),
            9 => Some(WindowMsg::BodyBlur),
            10 => Some(WindowMsg::BodyMenu),
            11 => Some(WindowMsg::ToggleMinimized),
            12 => Some(WindowMsg::ToggleTopmost),
            13 => Some(WindowMsg::ToggleKeepVisible),
            14 => Some(WindowMsg::FontBigger),
            15 => Some(WindowMsg::FontSmaller),
            16 => Some(WindowMsg::Repaint),
            _ => None,
        }
    }
}

fn register_class() {
    static ONCE: Once = Once::new();
    ONCE.call_once(|| unsafe {
        let Ok(instance) = GetModuleHandleW(None) else {
            return;
        };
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
    let Some(shared) = (unsafe { shared_ref(hwnd) }) else {
        return;
    };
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
        let Some(high) = shared.pending_surrogate.take() else {
            return false;
        };
        0x10000 + (((high as u32 - 0xD800) << 10) | (code - 0xDC00))
    } else {
        shared.pending_surrogate = None;
        code
    };
    let Some(ch) = char::from_u32(scalar) else {
        return false;
    };
    if ch.is_control() {
        return false;
    }
    shared.title_edit.push(ch);
    true
}

fn scale_of(hwnd: HWND) -> f32 {
    unsafe { GetDpiForWindow(hwnd).max(96) as f32 / 96.0 }
}

/// The body's caret rectangle in client DIPs, from the layout's caret
/// rectangle and the paragraph's place in the scrolled body.
fn body_caret_rect(
    body: RectF,
    paragraph_top: f32,
    text_x: f32,
    scroll: f32,
    caret: RectF,
) -> RectF {
    RectF {
        x: (text_x + caret.x).min(body.x + body.w - 1.0),
        y: body.y + paragraph_top - scroll + caret.y,
        w: 1.0,
        h: caret.h,
    }
}

/// The title edit's caret rectangle in client DIPs, kept inside the input.
fn title_caret_rect(input: RectF, text_width: f32) -> RectF {
    let caret_h = 16.0;
    let max_x = (input.x + input.w - 2.0).max(input.x);
    RectF {
        x: (input.x + 3.0 + text_width).min(max_x),
        y: input.y + (input.h - caret_h) / 2.0,
        w: 1.0,
        h: caret_h,
    }
}

/// Client pixels for `ime::place`: DIPs to physical pixels of the window.
fn ime_client_px(rect: RectF, scale: f32) -> (i32, i32, i32) {
    (
        (rect.x * scale).round() as i32,
        (rect.y * scale).round() as i32,
        (rect.h * scale).round() as i32,
    )
}

/// Puts the IME's composition and candidate windows at the caret of the
/// body or of the title being edited, in this window's client pixels.
fn place_ime(hwnd: HWND, shared: &mut Shared, force: bool) {
    if !shared.editing && !(shared.body_focused && !shared.minimized) {
        return;
    }
    let Some(rect) = shared.caret_rect else {
        return;
    };
    let target = ime_client_px(rect, scale_of(hwnd));
    if !force && shared.ime_placed == Some(target) {
        return;
    }
    shared.ime_placed = Some(target);
    crate::ui::ime::place(hwnd, target.0, target.1, target.2);
}

fn client_size(hwnd: HWND) -> (f32, f32) {
    let mut rc = RECT::default();
    unsafe { GetClientRect(hwnd, &mut rc).ok() };
    let s = scale_of(hwnd);
    (
        (rc.right - rc.left) as f32 / s,
        (rc.bottom - rc.top) as f32 / s,
    )
}

/// The mouse in this window's client DIPs.
fn cursor_dip(hwnd: HWND) -> (f32, f32) {
    let mut at = POINT::default();
    if unsafe { GetCursorPos(&mut at) }.is_err() {
        return (-1.0, -1.0);
    }
    let mut client = at;
    if !unsafe { ScreenToClient(hwnd, &mut client) }.as_bool() {
        return (-1.0, -1.0);
    }
    let s = scale_of(hwnd);
    (client.x as f32 / s, client.y as f32 / s)
}

fn key_down(key: VIRTUAL_KEY) -> bool {
    unsafe { GetKeyState(key.0 as i32) < 0 }
}

/// Appends one UTF-16 code unit from `WM_CHAR` to the body; returns whether
/// the document changed.
fn push_body_char(shared: &mut Shared, code: u32) -> bool {
    if (0xD800..=0xDBFF).contains(&code) {
        shared.pending_surrogate = Some(code as u16);
        return false;
    }
    let scalar = if (0xDC00..=0xDFFF).contains(&code) {
        let Some(high) = shared.pending_surrogate.take() else {
            return false;
        };
        0x10000 + (((high as u32 - 0xD800) << 10) | (code - 0xDC00))
    } else {
        shared.pending_surrogate = None;
        code
    };
    let Some(ch) = char::from_u32(scalar) else {
        return false;
    };
    if ch.is_control() {
        return false;
    }
    let mut buf = [0u8; 4];
    shared.editor.insert_text(ch.encode_utf8(&mut buf));
    shared.follow_caret = true;
    shared.caret_on = true;
    true
}

fn utf16_to_byte(text: &str, units: u32) -> usize {
    let mut count = 0u32;
    for (index, ch) in text.char_indices() {
        if count >= units {
            return index;
        }
        count += ch.len_utf16() as u32;
        if count > units {
            return index;
        }
    }
    text.len()
}

fn byte_to_utf16(text: &str, offset: usize) -> u32 {
    let offset = offset.min(text.len());
    let mut safe = offset;
    while safe > 0 && !text.is_char_boundary(safe) {
        safe -= 1;
    }
    text[..safe].encode_utf16().count() as u32
}

/// The caret position nearest a client point of the body, or `None` when the
/// point is outside it.
fn hit_position(shared: &Shared, x: f32, y: f32, w: f32, h: f32) -> Option<Pos> {
    let geometry = &shared.geometry;
    let body = if geometry.body.w > 0.0 || geometry.body.h > 0.0 {
        geometry.body
    } else {
        body_rect(w, h)
    };
    if !body.contains(x, y) {
        return None;
    }
    if geometry.paragraphs.is_empty() {
        return Some(Pos::default());
    }
    let doc_y = y - body.y + shared.scroll;
    let mut index = 0;
    for (i, paragraph) in geometry.paragraphs.iter().enumerate() {
        if doc_y >= paragraph.top {
            index = i;
        } else {
            break;
        }
    }
    let paragraph = &geometry.paragraphs[index];
    if paragraph.text.is_empty() {
        return Some(Pos {
            paragraph: index,
            offset: 0,
        });
    }
    let local_x = (x - paragraph.text_x).clamp(0.0, paragraph.width.max(1.0));
    let local_y = (doc_y - paragraph.top).clamp(0.0, (paragraph.height - 0.01).max(0.0));
    let layout = paragraph.layout.as_ref()?;
    let units = layout_hit_test(layout, local_x, local_y)?;
    Some(Pos {
        paragraph: index,
        offset: utf16_to_byte(&paragraph.text, units),
    })
}

fn selection_contains(shared: &Shared, pos: Pos) -> bool {
    let Some((start, end)) = shared.editor.selection() else {
        return false;
    };
    (start.paragraph, start.offset) <= (pos.paragraph, pos.offset)
        && (pos.paragraph, pos.offset) <= (end.paragraph, end.offset)
}

fn focus_body(hwnd: HWND, shared: &mut Shared) {
    if shared.minimized {
        return;
    }
    shared.body_focused = true;
    shared.caret_on = true;
    unsafe {
        let _ = SetForegroundWindow(hwnd);
        let _ = SetFocus(Some(hwnd));
        SetTimer(Some(hwnd), TIMER_CARET, CARET_BLINK_MS, None);
    }
}

fn copy_selection(hwnd: HWND, shared: &Shared) -> bool {
    let text = shared.editor.selection_text();
    if text.is_empty() {
        return false;
    }
    let text = text.replace('\n', "\r\n");
    if let Some(document) = shared.editor.selection_document() {
        let xaml = super::rich::write_xaml_package(&document);
        if watch::write(
            hwnd,
            Payload::Rich {
                text: &text,
                xaml_package: &xaml,
            },
        )
        .is_ok()
        {
            return true;
        }
    }
    watch::write(hwnd, Payload::Text(&text)).is_ok()
}

fn paste_text(hwnd: HWND, shared: &mut Shared) -> bool {
    if let Some(document) =
        watch::read_xaml_package(hwnd).and_then(|bytes| super::rich::parse_xaml_package(&bytes))
    {
        if !document.plain_text().is_empty() {
            shared.editor.replace_selection_document(&document);
            shared.follow_caret = true;
            shared.caret_on = true;
            return true;
        }
    }
    paste_plain_text(hwnd, shared)
}

fn paste_plain_text(hwnd: HWND, shared: &mut Shared) -> bool {
    let Some(text) = watch::read_text(hwnd) else {
        return false;
    };
    if text.is_empty() {
        return false;
    }
    shared.editor.replace_selection_plain(&text);
    shared.follow_caret = true;
    shared.caret_on = true;
    true
}

fn page_lines(shared: &Shared) -> usize {
    ((shared.geometry.body.h / line_height(shared.font_size)).floor() as usize).max(1)
}

fn handle_body_key(
    hwnd: HWND,
    shared: &mut Shared,
    key: u32,
    ctrl: bool,
    shift: bool,
) -> InputResult {
    let mut result = InputResult::default();
    if ctrl {
        match key {
            key if key == VK_A.0 as u32 => {
                shared.editor.select_all();
                result.handled = true;
                result.redraw = true;
                return result;
            }
            key if key == VK_C.0 as u32 => {
                copy_selection(hwnd, shared);
                result.handled = true;
                return result;
            }
            key if key == VK_X.0 as u32 => {
                if copy_selection(hwnd, shared) {
                    shared.editor.delete_selection();
                    result.changed = true;
                    result.redraw = true;
                }
                result.handled = true;
                return result;
            }
            key if key == VK_V.0 as u32 => {
                result.changed = paste_text(hwnd, shared);
                result.redraw = result.changed;
                result.handled = true;
                return result;
            }
            key if key == VK_Z.0 as u32 => {
                result.changed = shared.editor.undo();
                result.redraw = result.changed;
                result.handled = true;
                return result;
            }
            key if key == VK_Y.0 as u32 => {
                result.changed = shared.editor.redo();
                result.redraw = result.changed;
                result.handled = true;
                return result;
            }
            key if key == VK_B.0 as u32 => {
                result.changed = shared.editor.toggle_bold();
                result.redraw = true;
                result.handled = true;
                return result;
            }
            key if key == VK_I.0 as u32 => {
                result.changed = shared.editor.toggle_italic();
                result.redraw = true;
                result.handled = true;
                return result;
            }
            key if key == VK_U.0 as u32 => {
                result.changed = shared.editor.toggle_underline();
                result.redraw = true;
                result.handled = true;
                return result;
            }
            _ => {}
        }
    }
    match key {
        key if key == VK_BACK.0 as u32 => {
            shared.editor.backspace();
            result.changed = true;
        }
        key if key == VK_DELETE.0 as u32 => {
            shared.editor.delete();
            result.changed = true;
        }
        key if key == VK_LEFT.0 as u32 => shared.editor.move_left(ctrl, shift),
        key if key == VK_RIGHT.0 as u32 => shared.editor.move_right(ctrl, shift),
        key if key == VK_UP.0 as u32 => shared.editor.move_up(shift),
        key if key == VK_DOWN.0 as u32 => shared.editor.move_down(shift),
        key if key == VK_HOME.0 as u32 => shared.editor.move_home(shift),
        key if key == VK_END.0 as u32 => shared.editor.move_end(shift),
        key if key == VK_PRIOR.0 as u32 => {
            for _ in 0..page_lines(shared) {
                shared.editor.move_up(shift);
            }
        }
        key if key == VK_NEXT.0 as u32 => {
            for _ in 0..page_lines(shared) {
                shared.editor.move_down(shift);
            }
        }
        key if key == VK_RETURN.0 as u32 => {
            shared.editor.insert_text(
                "
",
            );
            result.changed = true;
        }
        key if key == VK_TAB.0 as u32 => {
            shared.editor.insert_text("	");
            result.changed = true;
        }
        key if key == VK_ESCAPE.0 as u32 => {
            shared.body_focused = false;
            shared.caret_on = false;
            shared.pending_surrogate = None;
            result.flush = true;
            result.stop_caret = true;
        }
        _ => return result,
    }
    shared.follow_caret = true;
    shared.caret_on = true;
    result.handled = true;
    result.redraw = true;
    result
}

unsafe extern "system" fn wndproc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    unsafe {
        match msg {
            // The whole window is client area; the header is our title bar.
            WM_NCCALCSIZE if wp.0 != 0 => LRESULT(0),
            WM_SETCURSOR => {
                if (lp.0 & 0xFFFF) as u32 != HTCLIENT {
                    return DefWindowProcW(hwnd, msg, wp, lp);
                }
                let (x, y) = cursor_dip(hwnd);
                let (w, h) = client_size(hwnd);
                let (editing, minimized) = shared_ref(hwnd)
                    .map(|shared| (shared.editing, shared.minimized))
                    .unwrap_or((false, false));
                let kind = if header_button_at(w, x, y).is_some() {
                    CursorKind::Hand
                } else if editing && HeaderButtons::new(w).title_rect().contains(x, y) {
                    CursorKind::Text
                } else if !minimized && y >= HEADER_H && body_rect(w, h).contains(x, y) {
                    CursorKind::Text
                } else {
                    CursorKind::Arrow
                };
                kind.apply();
                LRESULT(1)
            }
            WM_NCHITTEST => {
                let (sx, sy) = (
                    (lp.0 & 0xFFFF) as i16 as i32,
                    ((lp.0 >> 16) & 0xFFFF) as i16 as i32,
                );
                let mut rc = RECT::default();
                let _ = GetClientRect(hwnd, &mut rc);
                let mut origin = POINT::default();
                let _ = ClientToScreen(hwnd, &mut origin);
                let s = scale_of(hwnd);
                let (x, y) = ((sx - origin.x) as f32 / s, (sy - origin.y) as f32 / s);
                let (w, h) = (
                    (rc.right - rc.left) as f32 / s,
                    (rc.bottom - rc.top) as f32 / s,
                );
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
                        let buttons = HeaderButtons::new(w);
                        let editing = shared_ref(hwnd).is_some_and(|shared| shared.editing);
                        if y < HEADER_H && buttons.at(x, y).is_none() && !editing {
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
                    let min_h = if minimized {
                        HEADER_H
                    } else {
                        MIN_HEIGHT as f32
                    };
                    (*info).ptMinTrackSize.x = (MIN_WIDTH as f32 * s).round() as i32;
                    (*info).ptMinTrackSize.y = (min_h * s).round() as i32;
                }
                LRESULT(0)
            }
            WM_LBUTTONDOWN => {
                let (x, y) = mouse_xy(lp);
                let s = scale_of(hwnd);
                let (x, y) = (x / s, y / s);
                let (w, h) = client_size(hwnd);
                let on_body = y >= HEADER_H
                    && !shared_ref(hwnd).is_some_and(|shared| shared.minimized)
                    && body_rect(w, h).contains(x, y);
                if !on_body {
                    let button = header_button_at(w, x, y);
                    let mut commit_title = false;
                    let mut redraw = false;
                    if let Some(shared) = shared_mut(hwnd) {
                        commit_title = shared.editing;
                        if let Some(button) = button {
                            shared.hover_button = Some(button);
                            shared.pressed_button = Some(button);
                            shared.tip_hold = true;
                            redraw = true;
                        }
                    }
                    if button.is_some() {
                        hide_header_tip_now(hwnd);
                    }
                    if commit_title {
                        post(hwnd, WindowMsg::TitleCommit);
                    }
                    if redraw {
                        post(hwnd, WindowMsg::Repaint);
                    }
                    return DefWindowProcW(hwnd, msg, wp, lp);
                }
                let mut commit_title = false;
                {
                    let Some(shared) = shared_mut(hwnd) else {
                        return DefWindowProcW(hwnd, msg, wp, lp);
                    };
                    if shared.editing {
                        commit_title = true;
                    }
                    shared.body_focused = true;
                    shared.caret_on = true;
                    shared.follow_caret = true;
                    let select = key_down(VK_SHIFT);
                    if let Some(pos) = hit_position(shared, x, y, w, h) {
                        shared.editor.set_caret_pos(pos, select);
                    }
                    shared.dragging = true;
                    shared.tip_hold = true;
                }
                hide_header_tip_now(hwnd);
                if commit_title {
                    post(hwnd, WindowMsg::TitleCommit);
                }
                if let Some(shared) = shared_mut(hwnd) {
                    focus_body(hwnd, shared);
                }
                let _ = SetCapture(hwnd);
                post(hwnd, WindowMsg::Repaint);
                LRESULT(0)
            }
            WM_LBUTTONDBLCLK => {
                let (x, y) = mouse_xy(lp);
                let s = scale_of(hwnd);
                let (x, y) = (x / s, y / s);
                let (w, h) = client_size(hwnd);
                if y >= HEADER_H
                    && !shared_ref(hwnd).is_some_and(|shared| shared.minimized)
                    && body_rect(w, h).contains(x, y)
                {
                    let mut commit_title = false;
                    {
                        let Some(shared) = shared_mut(hwnd) else {
                            return DefWindowProcW(hwnd, msg, wp, lp);
                        };
                        if shared.editing {
                            commit_title = true;
                        }
                        shared.body_focused = true;
                        shared.caret_on = true;
                        shared.follow_caret = true;
                        if let Some(pos) = hit_position(shared, x, y, w, h) {
                            shared.editor.select_word_at(pos);
                        }
                    }
                    if commit_title {
                        post(hwnd, WindowMsg::TitleCommit);
                    }
                    if let Some(shared) = shared_mut(hwnd) {
                        focus_body(hwnd, shared);
                    }
                    post(hwnd, WindowMsg::Repaint);
                    return LRESULT(0);
                }
                DefWindowProcW(hwnd, msg, wp, lp)
            }
            WM_NCLBUTTONDOWN => {
                suppress_header_tip(hwnd);
                if shared_ref(hwnd).is_some_and(|shared| shared.editing) {
                    post(hwnd, WindowMsg::TitleCommit);
                }
                DefWindowProcW(hwnd, msg, wp, lp)
            }
            WM_NCLBUTTONDBLCLK => {
                if wp.0 == HTCAPTION as usize {
                    post(hwnd, WindowMsg::ToggleMinimized);
                    return LRESULT(0);
                }
                DefWindowProcW(hwnd, msg, wp, lp)
            }
            WM_LBUTTONUP => {
                let was_dragging = shared_ref(hwnd).is_some_and(|shared| shared.dragging);
                if was_dragging {
                    if let Some(shared) = shared_mut(hwnd) {
                        shared.dragging = false;
                    }
                    let _ = ReleaseCapture();
                    return LRESULT(0);
                }
                let (x, y) = mouse_xy(lp);
                let s = scale_of(hwnd);
                let (x, y) = (x / s, y / s);
                let (w, _) = client_size(hwnd);
                let button = header_button_at(w, x, y);
                let mut redraw = false;
                if let Some(shared) = shared_mut(hwnd) {
                    redraw |= shared.pressed_button.take().is_some();
                    if let Some(button) = button {
                        if shared.hover_button != Some(button) {
                            shared.hover_button = Some(button);
                            redraw = true;
                        }
                    }
                }
                if let Some(button) = button {
                    let msg = match button {
                        HeaderButton::Menu => Some(WindowMsg::Menu),
                        HeaderButton::KeepVisible => Some(WindowMsg::ToggleKeepVisible),
                        HeaderButton::Pin => Some(WindowMsg::ToggleTopmost),
                        HeaderButton::Collapse => Some(WindowMsg::ToggleMinimized),
                        HeaderButton::Close => Some(WindowMsg::Hide),
                    };
                    if let Some(msg) = msg {
                        suppress_header_tip(hwnd);
                        post(hwnd, msg);
                    }
                    if redraw {
                        post(hwnd, WindowMsg::Repaint);
                    }
                    return LRESULT(0);
                }
                if redraw {
                    post(hwnd, WindowMsg::Repaint);
                }
                DefWindowProcW(hwnd, msg, wp, lp)
            }
            WM_MOUSEMOVE => {
                let (x, y) = mouse_xy(lp);
                let s = scale_of(hwnd);
                let (x, y) = (x / s, y / s);
                let (w, h) = client_size(hwnd);
                let dragging = shared_ref(hwnd).is_some_and(|shared| shared.dragging);
                let mut redraw = false;
                if let Some(shared) = shared_mut(hwnd) {
                    track_mouse_leave(hwnd, &mut shared.tracking_mouse);
                    if !dragging {
                        let hover = header_button_at(w, x, y);
                        if shared.hover_button != hover {
                            shared.hover_button = hover;
                            if wp.0 & 0x0001 == 0 {
                                shared.tip_hold = false;
                            }
                            redraw = true;
                        }
                        if wp.0 & 0x0001 == 0 {
                            redraw |= shared.pressed_button.take().is_some();
                        } else if shared.pressed_button.is_some() && shared.pressed_button != hover
                        {
                            shared.pressed_button = None;
                            redraw = true;
                        }
                    }
                }
                if dragging {
                    if wp.0 & 0x0001 == 0 {
                        if let Some(shared) = shared_mut(hwnd) {
                            shared.dragging = false;
                        }
                        let _ = ReleaseCapture();
                        return LRESULT(0);
                    }
                    if let Some(shared) = shared_mut(hwnd) {
                        if let Some(pos) = hit_position(shared, x, y, w, h) {
                            shared.editor.set_caret_pos(pos, true);
                            shared.follow_caret = true;
                            shared.caret_on = true;
                            redraw = true;
                        }
                    }
                }
                if redraw {
                    post(hwnd, WindowMsg::Repaint);
                }
                LRESULT(0)
            }
            WM_MOUSELEAVE => {
                let mut redraw = false;
                if let Some(shared) = shared_mut(hwnd) {
                    shared.tracking_mouse = false;
                    redraw |= shared.hover_button.take().is_some();
                    redraw |= shared.pressed_button.take().is_some();
                    shared.tip_hold = false;
                }
                hide_header_tip_now(hwnd);
                if redraw {
                    post(hwnd, WindowMsg::Repaint);
                }
                LRESULT(0)
            }
            WM_MOUSEWHEEL => {
                let delta = ((wp.0 >> 16) & 0xFFFF) as i16 as f32 / 120.0;
                let minimized = shared_ref(hwnd).is_some_and(|shared| shared.minimized);
                if minimized {
                    return DefWindowProcW(hwnd, msg, wp, lp);
                }
                if key_down(VK_CONTROL) {
                    if delta > 0.0 {
                        post(hwnd, WindowMsg::FontBigger);
                    } else if delta < 0.0 {
                        post(hwnd, WindowMsg::FontSmaller);
                    }
                    return LRESULT(0);
                }
                let mut redraw = false;
                if let Some(shared) = shared_mut(hwnd) {
                    if !shared.minimized {
                        let max =
                            (shared.geometry.content_height - shared.geometry.body.h).max(0.0);
                        shared.scroll = (shared.scroll - delta * WHEEL_STEP).clamp(0.0, max);
                        shared.follow_caret = false;
                        redraw = true;
                    }
                }
                if redraw {
                    post(hwnd, WindowMsg::Repaint);
                }
                LRESULT(0)
            }
            WM_RBUTTONUP | WM_NCRBUTTONUP => {
                if msg == WM_NCRBUTTONUP {
                    suppress_header_tip(hwnd);
                    post(hwnd, WindowMsg::Menu);
                    return LRESULT(0);
                }
                let (x, y) = mouse_xy(lp);
                let s = scale_of(hwnd);
                let (x, y) = (x / s, y / s);
                let minimized = shared_ref(hwnd).is_some_and(|shared| shared.minimized);
                if y < HEADER_H || minimized {
                    suppress_header_tip(hwnd);
                    post(hwnd, WindowMsg::Menu);
                    return LRESULT(0);
                }
                let (w, h) = client_size(hwnd);
                let mut commit_title = false;
                {
                    let Some(shared) = shared_mut(hwnd) else {
                        return DefWindowProcW(hwnd, msg, wp, lp);
                    };
                    if shared.editing {
                        commit_title = true;
                    }
                    if let Some(pos) = hit_position(shared, x, y, w, h) {
                        if !selection_contains(shared, pos) {
                            shared.editor.set_caret_pos(pos, false);
                        }
                    }
                    shared.follow_caret = true;
                    shared.caret_on = true;
                }
                if commit_title {
                    post(hwnd, WindowMsg::TitleCommit);
                }
                if let Some(shared) = shared_mut(hwnd) {
                    focus_body(hwnd, shared);
                }
                post(hwnd, WindowMsg::Repaint);
                // Stage 3 replaces this with the body's own menu; the caret
                // and selection have already been recorded above.
                suppress_header_tip(hwnd);
                post(hwnd, WindowMsg::BodyMenu);
                LRESULT(0)
            }
            WM_IME_STARTCOMPOSITION => {
                if let Some(shared) = shared_mut(hwnd) {
                    shared.ime_composing = true;
                    place_ime(hwnd, shared, true);
                }
                DefWindowProcW(hwnd, msg, wp, lp)
            }
            WM_IME_ENDCOMPOSITION => {
                if let Some(shared) = shared_mut(hwnd) {
                    shared.ime_composing = false;
                    shared.ime_placed = None;
                }
                DefWindowProcW(hwnd, msg, wp, lp)
            }
            WM_IME_COMPOSITION => {
                if let Some(shared) = shared_mut(hwnd) {
                    place_ime(hwnd, shared, true);
                }
                DefWindowProcW(hwnd, msg, wp, lp)
            }
            WM_CHAR => {
                let mut title_changed = false;
                let mut body_changed = false;
                {
                    let Some(shared) = shared_mut(hwnd) else {
                        return DefWindowProcW(hwnd, msg, wp, lp);
                    };
                    if shared.editing {
                        title_changed = push_title_char(shared, wp.0 as u32);
                    } else if shared.body_focused && !shared.minimized {
                        body_changed = push_body_char(shared, wp.0 as u32);
                    } else {
                        return DefWindowProcW(hwnd, msg, wp, lp);
                    }
                }
                if body_changed {
                    post(hwnd, WindowMsg::BodyChanged);
                }
                if body_changed {
                    post(hwnd, WindowMsg::Repaint);
                } else if title_changed {
                    post(hwnd, WindowMsg::Redraw);
                }
                LRESULT(0)
            }
            WM_KEYDOWN => {
                // The IME owns the keys while it composes.
                if shared_ref(hwnd).is_some_and(|shared| shared.ime_composing) {
                    return LRESULT(0);
                }
                let ctrl = key_down(VK_CONTROL);
                let shift = key_down(VK_SHIFT);
                let body_focused =
                    shared_ref(hwnd).is_some_and(|shared| shared.body_focused && !shared.minimized);
                if body_focused {
                    let result = {
                        let Some(shared) = shared_mut(hwnd) else {
                            return DefWindowProcW(hwnd, msg, wp, lp);
                        };
                        handle_body_key(hwnd, shared, wp.0 as u32, ctrl, shift)
                    };
                    if result.changed {
                        post(hwnd, WindowMsg::BodyChanged);
                    }
                    if result.flush {
                        post(hwnd, WindowMsg::BodyBlur);
                    }
                    if result.stop_caret {
                        let _ = KillTimer(Some(hwnd), TIMER_CARET);
                    }
                    if result.redraw {
                        post(hwnd, WindowMsg::Repaint);
                    }
                    if result.handled {
                        return LRESULT(0);
                    }
                    return DefWindowProcW(hwnd, msg, wp, lp);
                }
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
            WM_SETFOCUS => {
                let mut redraw = false;
                if let Some(shared) = shared_mut(hwnd) {
                    if shared.body_focused {
                        shared.caret_on = true;
                        SetTimer(Some(hwnd), TIMER_CARET, CARET_BLINK_MS, None);
                        redraw = true;
                    }
                }
                if redraw {
                    post(hwnd, WindowMsg::Repaint);
                }
                LRESULT(0)
            }
            WM_KILLFOCUS => {
                let mut title = false;
                let mut body = false;
                if let Some(shared) = shared_mut(hwnd) {
                    shared.ime_composing = false;
                    shared.ime_placed = None;
                    if shared.editing {
                        title = true;
                    }
                    if shared.body_focused {
                        shared.body_focused = false;
                        shared.caret_on = false;
                        shared.dragging = false;
                        body = true;
                    }
                }
                let _ = KillTimer(Some(hwnd), TIMER_CARET);
                if title {
                    post(hwnd, WindowMsg::TitleCommit);
                }
                if body {
                    post(hwnd, WindowMsg::BodyBlur);
                    post(hwnd, WindowMsg::Repaint);
                }
                LRESULT(0)
            }
            WM_TIMER => {
                if wp.0 != TIMER_CARET {
                    return DefWindowProcW(hwnd, msg, wp, lp);
                }
                let mut redraw = false;
                if let Some(shared) = shared_mut(hwnd) {
                    if shared.body_focused {
                        shared.caret_on = !shared.caret_on;
                        redraw = true;
                    } else {
                        let _ = KillTimer(Some(hwnd), TIMER_CARET);
                    }
                }
                if redraw {
                    post(hwnd, WindowMsg::Repaint);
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
    pending: HashMap<String, Document>,
    save_timer_on: bool,
}

impl Desktop {
    pub fn new(dev: RenderDevice, theme: Theme, island: HWND) -> Desktop {
        Desktop {
            dev,
            theme,
            island,
            windows: HashMap::new(),
            pending: HashMap::new(),
            save_timer_on: false,
        }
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
        let Some(window) = self.windows.get_mut(id) else {
            return;
        };
        let Some(note) = store.note(id) else { return };
        window.update_note(note);
    }

    pub(crate) fn id_for(&self, hwnd: HWND) -> Option<String> {
        self.windows
            .iter()
            .find(|(_, window)| window.hwnd == hwnd)
            .map(|(id, _)| id.clone())
    }

    pub fn on_message(&mut self, store: &mut StickyStore, raw: usize, hwnd: isize) {
        let Some(msg) = WindowMsg::from_raw(raw) else {
            return;
        };
        let hwnd = HWND(hwnd as *mut _);
        let Some(id) = self.id_for(hwnd) else { return };
        if !matches!(
            msg,
            WindowMsg::BodyChanged | WindowMsg::Redraw | WindowMsg::Repaint
        ) {
            self.flush_saves(store);
        }
        match msg {
            WindowMsg::Redraw => {
                if let Some(window) = self.windows.get_mut(&id) {
                    window.refresh();
                }
            }
            WindowMsg::Repaint => {
                if let Some(window) = self.windows.get_mut(&id) {
                    let _ = window.draw();
                }
            }
            WindowMsg::BodyChanged => {
                let document = self
                    .windows
                    .get(&id)
                    .map(|window| window.shared.editor.document().clone());
                if let Some(document) = document {
                    self.pending.insert(id.clone(), document);
                    if let Some(window) = self.windows.get_mut(&id) {
                        window.shared.dirty = true;
                    }
                    self.arm_save_timer();
                }
            }
            WindowMsg::BodyBlur => {}
            WindowMsg::BodyMenu => self.request_menu(id, MenuKind::Body),
            WindowMsg::ToggleMinimized => self.run_menu(store, &id, MenuCommand::ToggleMinimized),
            WindowMsg::ToggleTopmost => self.run_menu(store, &id, MenuCommand::ToggleTopmost),
            WindowMsg::ToggleKeepVisible => {
                self.run_menu(store, &id, MenuCommand::ToggleKeepVisible)
            }
            WindowMsg::FontBigger => self.change_font(store, &id, 1.0),
            WindowMsg::FontSmaller => self.change_font(store, &id, -1.0),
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
                let next = store
                    .note(&id)
                    .map(|note| palette::next(&note.color_key).to_string());
                if let Some(next) = next {
                    store.set_note_color(&id, &next);
                    let _ = store.save();
                    self.sync(store, &id);
                }
            }
            WindowMsg::Menu => self.request_menu(id, MenuKind::Note),
            WindowMsg::TitleCommit => self.commit_title(store, &id),
            WindowMsg::TitleCancel => self.cancel_title(&id),
        }
    }

    fn arm_save_timer(&mut self) {
        unsafe {
            if self.save_timer_on {
                let _ = KillTimer(Some(self.island), super::SAVE_TIMER_ID);
            }
            SetTimer(Some(self.island), super::SAVE_TIMER_ID, 600, None);
        }
        self.save_timer_on = true;
    }

    /// Writes pending body edits. Called by the island's timer, on focus loss,
    /// and before the window closes or the app ends.
    pub fn flush_saves(&mut self, store: &mut StickyStore) {
        if self.save_timer_on {
            unsafe {
                let _ = KillTimer(Some(self.island), super::SAVE_TIMER_ID);
            }
            self.save_timer_on = false;
        }
        if self.pending.is_empty() {
            return;
        }
        let pending = mem::take(&mut self.pending);
        let ids: Vec<String> = pending.keys().cloned().collect();
        for (id, document) in pending {
            store.set_note_document(&id, document);
        }
        let _ = store.save();
        for id in ids {
            if let Some(note) = store.note(&id).cloned() {
                if let Some(window) = self.windows.get_mut(&id) {
                    window.saved(note);
                }
            }
        }
    }

    fn change_font(&mut self, store: &mut StickyStore, id: &str, delta: f64) {
        let Some(note) = store.note(id) else { return };
        let current = if note.font_size > 0.0 {
            note.font_size
        } else {
            DEFAULT_FONT_SIZE
        };
        let next = (current + delta).clamp(MIN_FONT_SIZE, MAX_FONT_SIZE);
        if note.font_size > 0.0 && (next - current).abs() < f64::EPSILON {
            return;
        }
        if let Some(note) = store.note_mut(id) {
            note.font_size = next;
        }
        let _ = store.save();
        self.sync(store, id);
    }

    fn hide_note(&mut self, store: &mut StickyStore, id: &str) {
        self.flush_saves(store);
        store.set_note_visible(id, false);
        store.set_note_keep_visible_when_folded(id, false);
        let _ = store.save();
        self.windows.remove(id);
    }

    fn start_title_edit(&mut self, store: &mut StickyStore, id: &str, clear: bool) {
        self.flush_saves(store);
        let Some(window) = self.windows.get_mut(id) else {
            return;
        };
        window.shared.editing = true;
        window.shared.body_focused = false;
        window.shared.caret_on = false;
        unsafe {
            let _ = KillTimer(Some(window.hwnd), TIMER_CARET);
        }
        window.shared.pending_surrogate = None;
        window.shared.title_fallback = if clear {
            window.note.title.clone()
        } else {
            String::new()
        };
        window.shared.title_edit = if clear {
            String::new()
        } else {
            window.note.title.clone()
        };
        unsafe {
            let _ = SetForegroundWindow(window.hwnd);
            let _ = SetFocus(Some(window.hwnd));
        }
        let _ = window.draw();
    }

    fn commit_title(&mut self, store: &mut StickyStore, id: &str) {
        let (title, fallback) = {
            let Some(window) = self.windows.get_mut(id) else {
                return;
            };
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
        let title = if title.is_empty() && !fallback.is_empty() {
            fallback
        } else {
            title
        };
        store.set_note_title(id, &title);
        let _ = store.save();
        self.sync(store, id);
    }

    fn cancel_title(&mut self, id: &str) {
        let Some(window) = self.windows.get_mut(id) else {
            return;
        };
        if !window.shared.editing {
            return;
        }
        window.shared.editing = false;
        window.shared.pending_surrogate = None;
        window.shared.title_edit.clear();
        window.shared.title_fallback.clear();
        window.refresh();
    }

    fn request_menu(&self, id: String, kind: MenuKind) {
        PENDING_MENUS.with(|pending| {
            let mut pending = pending.borrow_mut();
            if !pending
                .iter()
                .any(|request| request.id == id && request.kind == kind)
            {
                pending.push(PendingMenu { id, kind });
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
                self.start_title_edit(store, &new_id, true);
            }
            MenuCommand::Rename => self.start_title_edit(store, id, false),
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
            MenuCommand::Reminder(preset) => {
                store.set_note_reminder(id, preset, chrono::Local::now().naive_local());
                let _ = store.save();
                self.sync(store, id);
            }
            MenuCommand::ToggleTopmost => {
                let topmost = store.note(id).is_some_and(|note| note.is_topmost);
                store.set_note_topmost(id, !topmost);
                let _ = store.save();
                self.sync(store, id);
            }
            MenuCommand::ToggleKeepVisible => {
                let keep = store
                    .note(id)
                    .is_some_and(|note| note.keep_visible_when_folded);
                store.set_note_keep_visible_when_folded(id, !keep);
                let _ = store.save();
                self.sync(store, id);
            }
        }
    }

    fn apply_note_format(&mut self, _store: &mut StickyStore, id: &str, op: FormatOp) {
        if self
            .windows
            .get(id)
            .is_some_and(|window| window.shared.minimized)
        {
            return;
        }
        if let Some(window) = self.windows.get_mut(id) {
            apply_format_op(&mut window.shared.editor, op);
        }
        self.finish_body_action(id, true);
    }

    fn run_body_action(&mut self, store: &mut StickyStore, id: &str, action: &str) {
        let Some(action) = body_action(action) else {
            return;
        };
        match action {
            BodyAction::Undo => {
                let changed = self
                    .windows
                    .get_mut(id)
                    .is_some_and(|window| window.shared.editor.undo());
                self.finish_body_action(id, changed);
            }
            BodyAction::Cut => {
                let mut changed = false;
                if let Some(window) = self.windows.get_mut(id) {
                    if copy_selection(window.hwnd, &window.shared) {
                        window.shared.editor.delete_selection();
                        changed = true;
                    }
                }
                self.finish_body_action(id, changed);
            }
            BodyAction::Copy => {
                if let Some(window) = self.windows.get(id) {
                    copy_selection(window.hwnd, &window.shared);
                }
                self.finish_body_action(id, false);
            }
            BodyAction::Paste => {
                let mut changed = false;
                if let Some(window) = self.windows.get_mut(id) {
                    changed = paste_text(window.hwnd, &mut window.shared);
                }
                self.finish_body_action(id, changed);
            }
            BodyAction::PastePlain => {
                let mut changed = false;
                if let Some(window) = self.windows.get_mut(id) {
                    changed = paste_plain_text(window.hwnd, &mut window.shared);
                }
                self.finish_body_action(id, changed);
            }
            BodyAction::Delete => {
                if let Some(window) = self.windows.get_mut(id) {
                    window.shared.editor.delete_selection();
                }
                self.finish_body_action(id, true);
            }
            BodyAction::SelectAll => {
                if let Some(window) = self.windows.get_mut(id) {
                    window.shared.editor.select_all();
                }
                self.finish_body_action(id, false);
            }
            BodyAction::Format(op) => {
                if let Some(window) = self.windows.get_mut(id) {
                    apply_format_op(&mut window.shared.editor, op);
                }
                self.finish_body_action(id, true);
            }
            BodyAction::InsertDate => {
                let text = chrono::Local::now().format("%Y/%m/%d").to_string();
                if let Some(window) = self.windows.get_mut(id) {
                    window.shared.editor.insert_text(&text);
                }
                self.finish_body_action(id, true);
            }
            BodyAction::InsertTime => {
                let text = chrono::Local::now().format("%H:%M").to_string();
                if let Some(window) = self.windows.get_mut(id) {
                    window.shared.editor.insert_text(&text);
                }
                self.finish_body_action(id, true);
            }
            BodyAction::Color(index) => {
                if let Some(color) = palette::COLORS.get(index) {
                    store.set_note_color(id, color.key);
                    let _ = store.save();
                    self.sync(store, id);
                }
                self.finish_body_action(id, false);
            }
        }
    }

    /// Puts focus back in the body and, when the document changed, queues
    /// the save debounce the keyboard path uses.
    fn finish_body_action(&mut self, id: &str, changed: bool) {
        let mut document = None;
        if let Some(window) = self.windows.get_mut(id) {
            focus_body(window.hwnd, &mut window.shared);
            if changed {
                window.shared.dirty = true;
                document = Some(window.shared.editor.document().clone());
            }
            let _ = window.draw();
        }
        if let Some(document) = document {
            self.pending.insert(id.to_string(), document);
            self.arm_save_timer();
        }
    }
}
fn apply_format_op(editor: &mut Editor, op: FormatOp) {
    match op {
        FormatOp::Bold => {
            editor.toggle_bold();
        }
        FormatOp::Italic => {
            editor.toggle_italic();
        }
        FormatOp::Underline => {
            editor.toggle_underline();
        }
        FormatOp::Strike => {
            editor.toggle_strikethrough();
        }
        FormatOp::Bullets => editor.toggle_list(ListKind::Bullets),
        FormatOp::Numbering => editor.toggle_list(ListKind::Numbering),
        FormatOp::AlignLeft => editor.set_align(DocAlign::Left),
        FormatOp::AlignCenter => editor.set_align(DocAlign::Center),
        FormatOp::AlignRight => editor.set_align(DocAlign::Right),
        FormatOp::ClearFormat => editor.clear_format(),
    }
}

unsafe extern "system" fn menu_timer(_hwnd: HWND, _msg: u32, timer: usize, _time: u32) {
    unsafe {
        let _ = KillTimer(None, timer);
    }
    let pending: Vec<PendingMenu> =
        PENDING_MENUS.with(|pending| pending.borrow_mut().drain(..).collect());
    for request in pending {
        show_menu_for(request);
    }
}

struct NoteMenuSnapshot {
    dev: RenderDevice,
    theme: Theme,
    island: HWND,
    minimized: bool,
    topmost: bool,
    keep_visible: bool,
    color_key: String,
    reminder_time: Option<String>,
    reminder_repeat_kind: String,
    ask: bool,
}

struct BodyMenuSnapshot {
    dev: RenderDevice,
    theme: Theme,
    note_hwnd: HWND,
    font_size: f64,
    color_key: String,
    has_selection: bool,
    can_undo: bool,
    clipboard_text: bool,
    format: FormatFlags,
    list: ListKind,
    align: DocAlign,
}

#[derive(Clone, Debug)]
struct NoteMenuState {
    minimized: bool,
    topmost: bool,
    keep_visible: bool,
    color_key: String,
    reminder_time: Option<String>,
    reminder_repeat_kind: String,
}

#[derive(Clone, Debug)]
struct BodyMenuState {
    font_size: f64,
    color_key: String,
    has_selection: bool,
    can_undo: bool,
    clipboard_text: bool,
    format: FormatFlags,
    list: ListKind,
    align: DocAlign,
}

fn action(
    id: &str,
    label: String,
    gesture: &str,
    icon: Option<char>,
    checked: bool,
    enabled: bool,
) -> MenuItem {
    MenuItem::Action(ActionItem {
        id: id.to_string(),
        label,
        gesture: gesture.to_string(),
        icon,
        swatch: None,
        checked,
        enabled,
    })
}

fn note_menu_items(state: &NoteMenuState) -> Vec<MenuItem> {
    let label = |key| crate::i18n::text(key).to_string();
    let format_enabled = !state.minimized;
    let colors = palette::COLORS
        .iter()
        .enumerate()
        .map(|(index, color)| {
            MenuItem::Action(ActionItem {
                id: menu::note_color_id(index),
                label: label(COLOR_KEYS[index]),
                gesture: String::new(),
                icon: None,
                swatch: Some(color.background),
                checked: color.key.eq_ignore_ascii_case(&state.color_key),
                enabled: true,
            })
        })
        .collect();
    vec![
        action(
            menu::NOTE_NEW,
            label(crate::i18n::key::STICKY_MENU_NEW),
            "",
            None,
            false,
            true,
        ),
        action(
            menu::NOTE_RENAME,
            label(crate::i18n::key::STICKY_MENU_RENAME),
            "",
            None,
            false,
            true,
        ),
        action(
            menu::NOTE_COLLAPSE,
            label(if state.minimized {
                crate::i18n::key::STICKY_MENU_EXPAND
            } else {
                crate::i18n::key::STICKY_MENU_COLLAPSE
            }),
            "",
            None,
            false,
            true,
        ),
        action(
            menu::NOTE_HIDE,
            label(crate::i18n::key::STICKY_HIDE),
            "",
            None,
            false,
            true,
        ),
        MenuItem::Separator,
        action(
            menu::NOTE_DELETE,
            label(crate::i18n::key::STICKY_DELETE),
            "",
            None,
            false,
            true,
        ),
        MenuItem::Separator,
        MenuItem::Submenu {
            id: "note.color".into(),
            label: label(crate::i18n::key::STICKY_MENU_COLOR),
            icon: None,
            enabled: true,
            items: colors,
        },
        action(
            menu::NOTE_TOPMOST,
            label(crate::i18n::key::STICKY_MENU_TOPMOST),
            "",
            None,
            state.topmost,
            true,
        ),
        action(
            menu::NOTE_KEEP_VISIBLE,
            label(crate::i18n::key::STICKY_MENU_KEEP_VISIBLE),
            "",
            None,
            state.keep_visible,
            true,
        ),
        MenuItem::Submenu {
            id: "note.reminder".into(),
            label: label(crate::i18n::key::STICKY_MENU_REMINDER),
            icon: None,
            enabled: true,
            items: vec![
                action(
                    menu::NOTE_REMINDER_OFF,
                    label(crate::i18n::key::STICKY_REMINDER_OFF),
                    "",
                    None,
                    state.reminder_time.is_none(),
                    true,
                ),
                action(
                    menu::NOTE_REMINDER_10M,
                    label(crate::i18n::key::STICKY_REMINDER_10M),
                    "",
                    None,
                    false,
                    true,
                ),
                action(
                    menu::NOTE_REMINDER_1H,
                    label(crate::i18n::key::STICKY_REMINDER_1H),
                    "",
                    None,
                    false,
                    true,
                ),
                action(
                    menu::NOTE_REMINDER_TOMORROW,
                    label(crate::i18n::key::STICKY_REMINDER_TOMORROW),
                    "",
                    None,
                    false,
                    true,
                ),
                action(
                    menu::NOTE_REMINDER_DAILY,
                    label(crate::i18n::key::STICKY_REMINDER_DAILY),
                    "",
                    None,
                    state.reminder_repeat_kind.eq_ignore_ascii_case("daily"),
                    true,
                ),
                action(
                    menu::NOTE_REMINDER_WEEKLY,
                    label(crate::i18n::key::STICKY_REMINDER_WEEKLY),
                    "",
                    None,
                    state.reminder_repeat_kind.eq_ignore_ascii_case("weekly"),
                    true,
                ),
            ],
        },
        MenuItem::Separator,
        MenuItem::Submenu {
            id: "note.format".into(),
            label: label(crate::i18n::key::STICKY_MENU_FORMAT),
            icon: None,
            enabled: true,
            items: vec![
                action(
                    menu::NOTE_FORMAT_BOLD,
                    label(crate::i18n::key::STICKY_MENU_BOLD),
                    "Ctrl+B",
                    None,
                    false,
                    format_enabled,
                ),
                action(
                    menu::NOTE_FORMAT_ITALIC,
                    label(crate::i18n::key::STICKY_MENU_ITALIC),
                    "Ctrl+I",
                    None,
                    false,
                    format_enabled,
                ),
                action(
                    menu::NOTE_FORMAT_UNDERLINE,
                    label(crate::i18n::key::STICKY_MENU_UNDERLINE),
                    "Ctrl+U",
                    None,
                    false,
                    format_enabled,
                ),
                MenuItem::Separator,
                action(
                    menu::NOTE_FORMAT_BULLETS,
                    label(crate::i18n::key::STICKY_MENU_BULLETS),
                    "",
                    None,
                    false,
                    format_enabled,
                ),
            ],
        },
    ]
}

fn body_menu_items(state: &BodyMenuState) -> Vec<MenuItem> {
    let label = |key| crate::i18n::text(key).to_string();
    let enabled = menu::body_enabled(state.has_selection, state.can_undo, state.clipboard_text);
    let colors = palette::COLORS
        .iter()
        .enumerate()
        .map(|(index, color)| MenuColor {
            key: color.key.to_string(),
            name: label(COLOR_KEYS[index]),
            color: color.background,
        })
        .collect();
    vec![
        MenuItem::FormatPanel(FormatPanel {
            font_size: state.font_size,
            bold: state.format.bold,
            italic: state.format.italic,
            underline: state.format.underline,
            strikethrough: state.format.strikethrough,
            bullets: state.list == ListKind::Bullets,
            numbering: state.list == ListKind::Numbering,
            align_left: state.align == DocAlign::Left,
            align_center: state.align == DocAlign::Center,
            align_right: state.align == DocAlign::Right,
            color_key: state.color_key.clone(),
            colors,
        }),
        MenuItem::Separator,
        action(
            menu::BODY_UNDO,
            label(crate::i18n::key::STICKY_MENU_UNDO),
            "Ctrl+Z",
            Some('\u{E7A7}'),
            false,
            enabled.undo,
        ),
        MenuItem::Separator,
        action(
            menu::BODY_CUT,
            label(crate::i18n::key::STICKY_MENU_CUT),
            "Ctrl+X",
            Some('\u{E8C6}'),
            false,
            enabled.cut,
        ),
        action(
            menu::BODY_COPY,
            label(crate::i18n::key::STICKY_MENU_COPY),
            "Ctrl+C",
            Some('\u{E8C8}'),
            false,
            enabled.copy,
        ),
        action(
            menu::BODY_PASTE,
            label(crate::i18n::key::STICKY_MENU_PASTE),
            "Ctrl+V",
            Some('\u{E77F}'),
            false,
            enabled.paste,
        ),
        action(
            menu::BODY_PASTE_PLAIN,
            label(crate::i18n::key::STICKY_MENU_PASTE_PLAIN),
            "Shift+Ctrl+V",
            Some('\u{F0E3}'),
            false,
            enabled.paste_plain,
        ),
        action(
            menu::BODY_DELETE,
            label(crate::i18n::key::STICKY_MENU_DELETE_SELECTION),
            "Del",
            Some('\u{E74D}'),
            false,
            enabled.delete,
        ),
        MenuItem::Separator,
        action(
            menu::BODY_SELECT_ALL,
            label(crate::i18n::key::STICKY_MENU_SELECT_ALL),
            "Ctrl+A",
            Some('\u{E8B3}'),
            false,
            enabled.select_all,
        ),
        MenuItem::Separator,
        action(
            menu::BODY_CLEAR_FORMAT,
            label(crate::i18n::key::STICKY_MENU_CLEAR_FORMAT),
            "",
            Some('\u{E75C}'),
            false,
            enabled.clear_format,
        ),
    ]
}

fn show_menu_for(request: PendingMenu) {
    match request.kind {
        MenuKind::Note => show_note_menu(request.id),
        MenuKind::Body => show_body_menu(request.id),
    }
}

fn show_note_menu(id: String) {
    let Some(snapshot) = super::with_desktop(|store, desktop| {
        if !desktop.is_open(&id) {
            return None;
        }
        let note = store.note(&id)?;
        Some(NoteMenuSnapshot {
            dev: desktop.dev.clone(),
            theme: desktop.theme.clone(),
            island: desktop.island,
            minimized: note.is_minimized,
            topmost: note.is_topmost,
            keep_visible: note.keep_visible_when_folded,
            color_key: note.color_key.clone(),
            reminder_time: note.reminder_time.clone(),
            reminder_repeat_kind: note.reminder_repeat_kind.clone(),
            ask: store.settings().ask_before_delete,
        })
    })
    .flatten() else {
        return;
    };
    let state = NoteMenuState {
        minimized: snapshot.minimized,
        topmost: snapshot.topmost,
        keep_visible: snapshot.keep_visible,
        color_key: snapshot.color_key.clone(),
        reminder_time: snapshot.reminder_time.clone(),
        reminder_repeat_kind: snapshot.reminder_repeat_kind.clone(),
    };
    let items = note_menu_items(&state);
    let Some(chosen) = menu::show(
        &snapshot.dev,
        &snapshot.theme,
        snapshot.island,
        items,
        |_| {},
    ) else {
        return;
    };
    if chosen == menu::NOTE_DELETE && snapshot.ask && !confirm_delete(snapshot.island) {
        return;
    }
    let _ = super::with_desktop(|store, desktop| {
        if let Some(command) = note_command(&chosen) {
            desktop.run_menu(store, &id, command);
        } else if let Some(op) = note_format_op(&chosen) {
            desktop.apply_note_format(store, &id, op);
        }
    });
}

fn show_body_menu(id: String) {
    let Some(snapshot) = super::with_desktop(|store, desktop| {
        if !desktop.is_open(&id) {
            return None;
        }
        let note = store.note(&id)?;
        let window = desktop.windows.get(&id)?;
        let clipboard_text = watch::has_text(desktop.island);
        Some(BodyMenuSnapshot {
            dev: desktop.dev.clone(),
            theme: desktop.theme.clone(),
            note_hwnd: window.hwnd,
            font_size: note_font_size(note) as f64,
            color_key: note.color_key.clone(),
            has_selection: window.shared.editor.has_selection(),
            can_undo: window.shared.editor.can_undo(),
            clipboard_text,
            format: window.shared.editor.format_at_selection(),
            list: window.shared.editor.list_at_caret(),
            align: window.shared.editor.align_at_caret(),
        })
    })
    .flatten() else {
        return;
    };
    let state = BodyMenuState {
        font_size: snapshot.font_size,
        color_key: snapshot.color_key.clone(),
        has_selection: snapshot.has_selection,
        can_undo: snapshot.can_undo,
        clipboard_text: snapshot.clipboard_text,
        format: snapshot.format,
        list: snapshot.list,
        align: snapshot.align,
    };
    let items = body_menu_items(&state);
    let live_id = id.clone();
    let chosen = menu::show(
        &snapshot.dev,
        &snapshot.theme,
        snapshot.note_hwnd,
        items,
        move |live| {
            let menu::LiveAction::FontSizeDelta(delta) = live;
            let id = live_id.clone();
            let _ = super::with_desktop(|store, desktop| desktop.change_font(store, &id, delta));
        },
    );
    if let Some(chosen) = chosen {
        let _ = super::with_desktop(|store, desktop| desktop.run_body_action(store, &id, &chosen));
    }
}

fn note_command(id: &str) -> Option<MenuCommand> {
    match id {
        menu::NOTE_NEW => Some(MenuCommand::New),
        menu::NOTE_RENAME => Some(MenuCommand::Rename),
        menu::NOTE_COLLAPSE => Some(MenuCommand::ToggleMinimized),
        menu::NOTE_HIDE => Some(MenuCommand::Hide),
        menu::NOTE_DELETE => Some(MenuCommand::Delete),
        menu::NOTE_TOPMOST => Some(MenuCommand::ToggleTopmost),
        menu::NOTE_KEEP_VISIBLE => Some(MenuCommand::ToggleKeepVisible),
        menu::NOTE_REMINDER_OFF => Some(MenuCommand::Reminder(super::data::ReminderPreset::Off)),
        menu::NOTE_REMINDER_10M => {
            Some(MenuCommand::Reminder(super::data::ReminderPreset::In10Minutes))
        }
        menu::NOTE_REMINDER_1H => {
            Some(MenuCommand::Reminder(super::data::ReminderPreset::In1Hour))
        }
        menu::NOTE_REMINDER_TOMORROW => {
            Some(MenuCommand::Reminder(super::data::ReminderPreset::Tomorrow9))
        }
        menu::NOTE_REMINDER_DAILY => {
            Some(MenuCommand::Reminder(super::data::ReminderPreset::Daily9))
        }
        menu::NOTE_REMINDER_WEEKLY => {
            Some(MenuCommand::Reminder(super::data::ReminderPreset::Weekly9))
        }
        _ => menu::note_color_index(id)
            .filter(|index| *index < palette::COLORS.len())
            .map(MenuCommand::Color),
    }
}

fn note_format_op(id: &str) -> Option<FormatOp> {
    match id {
        menu::NOTE_FORMAT_BOLD => Some(FormatOp::Bold),
        menu::NOTE_FORMAT_ITALIC => Some(FormatOp::Italic),
        menu::NOTE_FORMAT_UNDERLINE => Some(FormatOp::Underline),
        menu::NOTE_FORMAT_BULLETS => Some(FormatOp::Bullets),
        _ => None,
    }
}

fn body_action(id: &str) -> Option<BodyAction> {
    match id {
        menu::BODY_UNDO => Some(BodyAction::Undo),
        menu::BODY_CUT => Some(BodyAction::Cut),
        menu::BODY_COPY => Some(BodyAction::Copy),
        menu::BODY_PASTE => Some(BodyAction::Paste),
        menu::BODY_PASTE_PLAIN => Some(BodyAction::PastePlain),
        menu::BODY_DELETE => Some(BodyAction::Delete),
        menu::BODY_SELECT_ALL => Some(BodyAction::SelectAll),
        menu::FMT_BOLD => Some(BodyAction::Format(FormatOp::Bold)),
        menu::FMT_ITALIC => Some(BodyAction::Format(FormatOp::Italic)),
        menu::FMT_UNDERLINE => Some(BodyAction::Format(FormatOp::Underline)),
        menu::FMT_STRIKE => Some(BodyAction::Format(FormatOp::Strike)),
        menu::FMT_BULLETS => Some(BodyAction::Format(FormatOp::Bullets)),
        menu::FMT_NUMBERING => Some(BodyAction::Format(FormatOp::Numbering)),
        menu::FMT_ALIGN_LEFT => Some(BodyAction::Format(FormatOp::AlignLeft)),
        menu::FMT_ALIGN_CENTER => Some(BodyAction::Format(FormatOp::AlignCenter)),
        menu::FMT_ALIGN_RIGHT => Some(BodyAction::Format(FormatOp::AlignRight)),
        menu::FMT_DATE => Some(BodyAction::InsertDate),
        menu::FMT_TIME => Some(BodyAction::InsertTime),
        menu::BODY_CLEAR_FORMAT => Some(BodyAction::Format(FormatOp::ClearFormat)),
        _ => menu::fmt_color_index(id).map(BodyAction::Color),
    }
}

fn confirm_delete(owner: HWND) -> bool {
    let text =
        windows::core::HSTRING::from(crate::i18n::text(crate::i18n::key::STICKY_DELETE_CONFIRM));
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
    tooltip: Option<TooltipWindow>,
}

impl StickyWindow {
    fn new(dev: &RenderDevice, theme: &Theme, island: HWND, note: &StickyNote) -> Result<Self> {
        register_class();
        let scale = monitor_scale_for_note(note);
        let minimized = note.is_minimized;
        let size = (
            note.width.max(MIN_WIDTH) as f32,
            if minimized {
                HEADER_H
            } else {
                note.height.max(MIN_HEIGHT) as f32
            },
        );
        let base = WS_EX_TOOLWINDOW | WS_EX_NOREDIRECTIONBITMAP | WS_EX_LAYERED;
        let ex = if note.is_topmost {
            base | WS_EX_TOPMOST
        } else {
            base
        };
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
            editor: Editor::new(note.document.clone()),
            font_size: note_font_size(note),
            body_focused: false,
            caret_on: false,
            ime_composing: false,
            caret_rect: None,
            ime_placed: None,
            dragging: false,
            hover_button: None,
            pressed_button: None,
            tip_hold: false,
            tracking_mouse: false,
            scroll: 0.0,
            follow_caret: false,
            dirty: false,
            geometry: BodyGeometry::default(),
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
            tooltip: None,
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
        let (w, h) = (
            (self.size.0 * self.scale).round(),
            (self.size.1 * self.scale).round(),
        );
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
        let after = if self.note.is_topmost {
            HWND_TOPMOST
        } else {
            HWND_NOTOPMOST
        };
        unsafe {
            let _ = SetWindowPos(
                self.hwnd,
                Some(after),
                0,
                0,
                0,
                0,
                SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
            );
        }
    }

    fn apply_opacity(&self) {
        let alpha = (self.note.opacity.clamp(0.25, 1.0) * 255.0).round() as u8;
        unsafe {
            let _ = SetLayeredWindowAttributes(
                self.hwnd,
                windows::Win32::Foundation::COLORREF(0),
                alpha,
                LWA_ALPHA,
            );
        }
    }

    fn update_note(&mut self, note: &StickyNote) {
        let target = (
            note.width.max(MIN_WIDTH) as f32,
            if note.is_minimized {
                HEADER_H
            } else {
                note.height.max(MIN_HEIGHT) as f32
            },
        );
        let resized = (self.size.0 - target.0).abs() > 0.5 || (self.size.1 - target.1).abs() > 0.5;
        self.note = note.clone();
        self.shared.minimized = note.is_minimized;
        self.shared.font_size = note_font_size(note);
        if note.is_minimized && self.shared.body_focused {
            self.shared.body_focused = false;
            self.shared.caret_on = false;
            unsafe {
                let _ = KillTimer(Some(self.hwnd), TIMER_CARET);
            }
        }
        if !self.shared.body_focused
            && !self.shared.dirty
            && self.shared.editor.document() != &note.document
        {
            self.shared.editor = Editor::new(note.document.clone());
        }
        self.size = target;
        if resized {
            let _ = self.apply_visual(true);
        } else {
            let _ = self.apply_visual(false);
        }
    }

    /// The store has the document we sent it; refresh the title and anything
    /// else derived from it without disturbing a focused editor.
    fn saved(&mut self, note: StickyNote) {
        self.shared.dirty = false;
        self.update_note(&note);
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

    fn draw(&mut self) -> Result<()> {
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
        let font_size = note_font_size(&note);
        let accent = self.theme.accent;
        let hover_button = self.shared.hover_button;
        let show_tip = hover_button.is_some()
            && self.shared.pressed_button.is_none()
            && !self.shared.dragging
            && !self.shared.tip_hold;
        let shared = &mut self.shared;
        let mut measured_tip = None;
        let drawn = draw_on(
            self.visual.content_surface(),
            &self.dev.dwrite,
            &self.text,
            &theme,
            self.scale,
            |p| {
                draw_note(
                    p,
                    w,
                    h,
                    &note,
                    color.header,
                    accent,
                    font_size,
                    editing_title.as_deref(),
                    shared,
                );
                if let Some(button) = hover_button.filter(|_| show_tip) {
                    let text = header_tip_text(
                        button,
                        note.is_minimized,
                        note.is_topmost,
                        note.keep_visible_when_folded,
                    );
                    if !text.is_empty() {
                        let mut tip = Tooltip::Label(text.to_string()).measure(p, 720.0);
                        tip.anchor = Some(HeaderButtons::new(w).anchor(button));
                        measured_tip = Some(tip);
                    }
                }
            },
        );
        // The caret may have moved since the last IME message.
        if self.shared.ime_composing {
            place_ime(self.hwnd, &mut self.shared, false);
        }
        self.sync_header_tip(&theme, measured_tip);
        drawn
    }

    /// An anchored label under the hovered header button, or hidden while
    /// the button is pressed, the note is dragging, or the pointer left.
    fn sync_header_tip(&mut self, theme: &Theme, tip: Option<MeasuredTooltip>) {
        let button = self.shared.hover_button.filter(|_| {
            self.shared.pressed_button.is_none() && !self.shared.dragging && !self.shared.tip_hold
        });
        let Some((button, tip)) = button.zip(tip) else {
            self.hide_header_tip();
            return;
        };
        if self.tooltip.is_none() {
            self.tooltip = TooltipWindow::new(&self.dev)
                .inspect_err(|e| log::debug(&format!("sticky note tooltip window failed: {e}")))
                .ok();
        }
        let mut origin = POINT::default();
        if !unsafe { ClientToScreen(self.hwnd, &mut origin) }.as_bool() {
            self.hide_header_tip();
            return;
        }
        let rect = HeaderButtons::new(self.size.0).anchor(button);
        let scale = self.scale;
        let screen = (
            origin.x as f32 + rect.x * scale,
            origin.y as f32 + rect.y * scale,
            rect.w * scale,
            rect.h * scale,
        );
        let width = (tip.w * scale).round().max(1.0) as i32;
        let at = place_anchored(screen, width, ANCHOR_GAP * scale);
        let shown = match self.tooltip.as_mut() {
            Some(tooltip) => tooltip.show(&self.dev, theme, scale, at, &tip),
            None => return,
        };
        if let Err(e) = shown {
            log::debug(&format!("sticky note tooltip failed: {e}"));
            self.hide_header_tip();
        }
    }

    fn hide_header_tip(&mut self) {
        if let Some(tooltip) = self.tooltip.as_mut() {
            tooltip.hide();
        }
    }
}

fn monitor_scale_for_note(note: &StickyNote) -> f32 {
    // The saved geometry is in DIPs; the monitor under its top-left corner
    // gives a close scale for the first creation. Once the window exists,
    // GetDpiForWindow is exact (and WM_DPICHANGED keeps it so).
    let at = POINT {
        x: note.left.round() as i32,
        y: note.top.round() as i32,
    };
    let monitor = unsafe { MonitorFromPoint(at, MONITOR_DEFAULTTONEAREST) };
    crate::monitors::info_for(monitor)
        .or_else(crate::monitors::cursor_monitor)
        .or_else(|| crate::monitors::enumerate().into_iter().find(|m| m.primary))
        .map(|m| m.scale)
        .unwrap_or(1.0)
}

fn paint_align(align: DocAlign) -> PaintAlign {
    match align {
        DocAlign::Left => PaintAlign::Left,
        DocAlign::Center => PaintAlign::Center,
        DocAlign::Right => PaintAlign::Right,
    }
}

/// Lays the document out for `body`, scrolling the caret into view when asked.
fn build_geometry(
    p: &mut Painter,
    body: RectF,
    document: &Document,
    font_size: f32,
    scroll: f32,
    follow_caret: bool,
    caret: Pos,
) -> (BodyGeometry, f32) {
    let line_h = line_height(font_size);
    let mut paragraphs = Vec::new();
    let mut top = 0.0;
    for paragraph in &document.paragraphs {
        let text: String = paragraph.runs.iter().map(|run| run.text.as_str()).collect();
        let indent = if paragraph.list == ListKind::None {
            0.0
        } else {
            LIST_INDENT
        };
        let width = (body.w - indent).max(1.0);
        let style = TextStyle {
            size: font_size,
            color: ink(),
            align: paint_align(paragraph.align),
            ellipsis: false,
            unscaled: true,
            ..TextStyle::default()
        };
        let runs: Vec<RichRun> = paragraph
            .runs
            .iter()
            .map(|run| RichRun {
                text: run.text.clone(),
                bold: run.bold,
                italic: run.italic,
                underline: run.underline,
                strikethrough: run.strikethrough,
            })
            .collect();
        let layout_runs = if text.is_empty() {
            vec![RichRun::new("\u{200b}")]
        } else {
            runs
        };
        let layout = p.rich_layout(&layout_runs, width, &style);
        let height = layout
            .as_ref()
            .map(|layout| layout_metrics(layout).1.max(line_h))
            .unwrap_or(line_h);
        paragraphs.push(ParaGeom {
            top,
            height,
            text_x: body.x + indent,
            width,
            text,
            layout,
        });
        top += height;
    }
    let content_height = top;
    let max_scroll = (content_height - body.h).max(0.0);
    let mut scroll = scroll.clamp(0.0, max_scroll);
    if follow_caret {
        if let Some(paragraph) = paragraphs.get(caret.paragraph) {
            if let Some(layout) = paragraph.layout.as_ref() {
                let local = byte_to_utf16(&paragraph.text, caret.offset);
                if let Some(caret_rect) = layout_caret_rect(layout, local) {
                    let top = paragraph.top + caret_rect.y;
                    let bottom = top + caret_rect.h;
                    if top - scroll < 0.0 {
                        scroll = top;
                    } else if bottom - scroll > body.h {
                        scroll = bottom - body.h;
                    }
                    scroll = scroll.clamp(0.0, max_scroll);
                }
            }
        }
    }
    (
        BodyGeometry {
            body,
            content_height,
            paragraphs,
        },
        scroll,
    )
}

fn selection_in_paragraph(
    selection: Option<(Pos, Pos)>,
    index: usize,
    len: usize,
) -> Option<(usize, usize)> {
    let (start, end) = selection?;
    if index < start.paragraph || index > end.paragraph {
        return None;
    }
    let from = if index == start.paragraph {
        start.offset
    } else {
        0
    };
    let to = if index == end.paragraph {
        end.offset
    } else {
        len
    };
    (from < to).then_some((from, to))
}

fn draw_body(
    p: &mut Painter,
    w: f32,
    h: f32,
    note: &StickyNote,
    font_size: f32,
    accent: Rgba,
    shared: &mut Shared,
) {
    let body = body_rect(w, h);
    if note.is_minimized {
        shared.geometry = BodyGeometry::default();
        return;
    }
    let caret = shared.editor.caret();
    let selection = shared.editor.selection();
    let (geometry, scroll) = build_geometry(
        p,
        body,
        shared.editor.document(),
        font_size,
        shared.scroll,
        shared.follow_caret,
        caret,
    );
    shared.scroll = scroll;
    shared.follow_caret = false;
    shared.geometry = geometry;

    let body = shared.geometry.body;
    let document = shared.editor.document();
    let geometry = &shared.geometry;
    p.push_clip(body);
    let mut number = 0;
    let mut numbering = false;
    for (index, paragraph) in geometry.paragraphs.iter().enumerate() {
        let source = &document.paragraphs[index];
        let y = body.y + paragraph.top - shared.scroll;
        let marker = match source.list {
            ListKind::None => {
                numbering = false;
                None
            }
            ListKind::Bullets => {
                numbering = false;
                Some("\u{2022}".to_string())
            }
            ListKind::Numbering => {
                if numbering {
                    number += 1;
                } else {
                    number = 1;
                    numbering = true;
                }
                Some(format!("{number}."))
            }
        };
        if let Some(marker) = marker {
            let marker_style = TextStyle {
                size: font_size,
                color: ink(),
                align: PaintAlign::Right,
                ellipsis: false,
                ..TextStyle::default()
            };
            p.text(
                &marker,
                RectF {
                    x: body.x,
                    y,
                    w: (LIST_INDENT - 4.0).max(0.0),
                    h: line_height(font_size),
                },
                &marker_style,
            );
        }
        if let Some((from, to)) = selection_in_paragraph(selection, index, paragraph.text.len()) {
            let from = byte_to_utf16(&paragraph.text, from);
            let to = byte_to_utf16(&paragraph.text, to);
            if let Some(layout) = paragraph.layout.as_ref() {
                for rect in layout_range_rects(layout, from, to) {
                    p.round_rect(
                        RectF {
                            x: paragraph.text_x + rect.x,
                            y: y + rect.y,
                            w: rect.w,
                            h: rect.h,
                        },
                        1.5,
                        Rgba(accent.0, accent.1, accent.2, 70),
                    );
                }
            }
        }
        if let Some(layout) = paragraph.layout.as_ref() {
            p.draw_lines(layout, paragraph.text_x, y, ink());
        }
        if shared.body_focused && caret.paragraph == index {
            if let Some(layout) = paragraph.layout.as_ref() {
                let local = byte_to_utf16(&paragraph.text, caret.offset);
                if let Some(caret_rect) = layout_caret_rect(layout, local) {
                    let rect = body_caret_rect(
                        body,
                        paragraph.top,
                        paragraph.text_x,
                        shared.scroll,
                        caret_rect,
                    );
                    shared.caret_rect = Some(rect);
                    if shared.caret_on {
                        p.round_rect(rect, 0.5, ink());
                    }
                }
            }
        }
    }
    p.pop_clip();

    if geometry.content_height > body.h + 0.5 && body.h > 0.0 {
        let track = RectF {
            x: body.x + body.w - 4.0 - 1.0,
            y: body.y + 2.0,
            w: 4.0,
            h: (body.h - 4.0).max(0.0),
        };
        let max_scroll = (geometry.content_height - body.h).max(0.0);
        let thumb_h = (track.h * body.h / geometry.content_height).max(20.0);
        let ratio = if max_scroll <= 0.0 {
            0.0
        } else {
            shared.scroll / max_scroll
        };
        let thumb_y = track.y + (track.h - thumb_h).max(0.0) * ratio;
        p.round_rect(
            RectF {
                x: track.x,
                y: thumb_y,
                w: track.w,
                h: thumb_h,
            },
            2.0,
            Rgba(35, 35, 35, 70),
        );
    }
}

fn draw_note(
    p: &mut Painter,
    w: f32,
    h: f32,
    note: &StickyNote,
    header: Rgba,
    accent: Rgba,
    font_size: f32,
    editing_title: Option<&str>,
    shared: &mut Shared,
) {
    // The body or the title below sets it when it has the caret.
    shared.caret_rect = None;
    let paper = palette::get(&note.color_key).background;
    p.round_rect(
        RectF {
            x: 0.0,
            y: 0.0,
            w,
            h,
        },
        RADIUS,
        paper,
    );
    p.round_rect(
        RectF {
            x: 0.0,
            y: 0.0,
            w,
            h: HEADER_H,
        },
        RADIUS,
        header,
    );
    // Square off the lower corners of the header strip.
    p.round_rect(
        RectF {
            x: 0.0,
            y: HEADER_H - RADIUS,
            w,
            h: RADIUS,
        },
        0.0,
        header,
    );

    let buttons = HeaderButtons::new(w);
    for (button, rect, toggled) in [
        (HeaderButton::Menu, buttons.menu, false),
        (
            HeaderButton::KeepVisible,
            buttons.keep,
            note.keep_visible_when_folded,
        ),
        (HeaderButton::Pin, buttons.pin, note.is_topmost),
        (HeaderButton::Collapse, buttons.collapse, false),
        (HeaderButton::Close, buttons.close, false),
    ] {
        if let Some(color) = header_button_bg(button, toggled, shared) {
            p.round_rect(rect, 4.0, color);
        }
    }

    p.icon('\u{E700}', buttons.menu, 13.0, ink());
    let white = Rgba(255, 255, 255, 255);
    if note.keep_visible_when_folded {
        p.icon('\u{E890}', buttons.keep, 13.0, white);
    } else {
        p.icon('\u{E890}', buttons.keep, 13.0, ink());
    }
    if note.is_topmost {
        p.icon('\u{E718}', buttons.pin, 13.0, white);
    } else {
        p.icon('\u{E718}', buttons.pin, 13.0, ink());
    }
    p.icon(
        if note.is_minimized {
            '\u{E923}'
        } else {
            '\u{E921}'
        },
        buttons.collapse,
        13.0,
        ink(),
    );
    p.icon('\u{E711}', buttons.close, 13.0, ink());

    let title_rect = buttons.title_rect();
    let title_style = TextStyle {
        size: 12.0,
        weight: 600,
        color: ink(),
        ..TextStyle::default()
    };
    if let Some(edit) = editing_title {
        let input = buttons.title_input_rect();
        p.round_rect(input, 4.0, Rgba(255, 255, 255, 80));
        p.round_rect_stroke(input, 4.0, 1.0, NOTE_BORDER);
        let text_rect = RectF {
            x: input.x + 2.0,
            w: (input.w - 4.0).max(0.0),
            ..title_rect
        };
        p.text(
            if edit.is_empty() { " " } else { edit },
            text_rect,
            &title_style,
        );
        let caret = title_caret_rect(input, p.text_width(edit, &title_style));
        p.round_rect(caret, 0.5, ink());
        shared.caret_rect = Some(caret);
    } else {
        let title = if note.title.trim().is_empty() {
            " "
        } else {
            note.title.as_str()
        };
        p.text(title, title_rect, &title_style);
    }

    draw_body(p, w, h, note, font_size, accent, shared);
    p.round_rect_stroke(
        RectF {
            x: 0.0,
            y: 0.0,
            w,
            h,
        },
        RADIUS,
        1.0,
        NOTE_BORDER,
    );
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

    fn menu_ids(items: &[MenuItem]) -> Vec<String> {
        items
            .iter()
            .map(|item| match item {
                MenuItem::Action(action) => action.id.clone(),
                MenuItem::Separator => "|".into(),
                MenuItem::Submenu { id, .. } => id.clone(),
                MenuItem::FormatPanel(_) => "format".into(),
            })
            .collect()
    }

    fn action_item<'a>(items: &'a [MenuItem], id: &str) -> &'a ActionItem {
        items
            .iter()
            .find_map(|item| match item {
                MenuItem::Action(action) if action.id == id => Some(action),
                _ => None,
            })
            .expect("menu action")
    }

    fn note_state(minimized: bool) -> NoteMenuState {
        NoteMenuState {
            minimized,
            topmost: true,
            keep_visible: false,
            color_key: "Blue".into(),
            reminder_time: None,
            reminder_repeat_kind: "None".into(),
        }
    }

    fn body_state() -> BodyMenuState {
        BodyMenuState {
            font_size: 15.0,
            color_key: "Yellow".into(),
            has_selection: false,
            can_undo: false,
            clipboard_text: false,
            format: FormatFlags::default(),
            list: ListKind::None,
            align: DocAlign::Left,
        }
    }

    #[test]
    fn note_menu_model_matches_the_original_order() {
        let items = note_menu_items(&note_state(false));
        assert_eq!(
            menu_ids(&items),
            [
                "note.new",
                "note.rename",
                "note.collapse",
                "note.hide",
                "|",
                "note.delete",
                "|",
                "note.color",
                "note.topmost",
                "note.keep_visible",
                "note.reminder",
                "|",
                "note.format",
            ]
        );
        assert!(action_item(&items, menu::NOTE_TOPMOST).checked);
        assert!(!action_item(&items, menu::NOTE_KEEP_VISIBLE).checked);
        let MenuItem::Submenu { items: colors, .. } = &items[7] else {
            panic!("colour submenu")
        };
        assert_eq!(colors.len(), palette::COLORS.len());
        assert!(matches!(&colors[1], MenuItem::Action(a) if a.checked && a.swatch.is_some()));
        let MenuItem::Submenu { items: format, .. } = &items[12] else {
            panic!("format submenu")
        };
        assert_eq!(
            menu_ids(format),
            [
                menu::NOTE_FORMAT_BOLD,
                menu::NOTE_FORMAT_ITALIC,
                menu::NOTE_FORMAT_UNDERLINE,
                "|",
                menu::NOTE_FORMAT_BULLETS,
            ]
        );
        assert!(
            format
                .iter()
                .all(|item| !matches!(item, MenuItem::Action(a) if !a.enabled))
        );
    }

    #[test]
    fn minimized_note_disables_format_and_offers_expand() {
        let items = note_menu_items(&note_state(true));
        assert_eq!(
            action_item(&items, menu::NOTE_COLLAPSE).label,
            crate::i18n::text(crate::i18n::key::STICKY_MENU_EXPAND)
        );
        let MenuItem::Submenu { items: format, .. } = &items[12] else {
            panic!("format submenu")
        };
        assert!(format.iter().all(|item| match item {
            MenuItem::Action(action) => !action.enabled,
            MenuItem::Separator => true,
            _ => false,
        }));
    }

    #[test]
    fn body_menu_model_matches_the_original_order_and_enablement() {
        let mut state = body_state();
        let items = body_menu_items(&state);
        assert_eq!(
            menu_ids(&items),
            [
                "format",
                "|",
                "body.undo",
                "|",
                "body.cut",
                "body.copy",
                "body.paste",
                "body.paste_plain",
                "body.delete",
                "|",
                "body.select_all",
                "|",
                "body.clear_format",
            ]
        );
        assert!(!action_item(&items, menu::BODY_UNDO).enabled);
        assert!(!action_item(&items, menu::BODY_CUT).enabled);
        assert!(!action_item(&items, menu::BODY_PASTE).enabled);
        assert!(!action_item(&items, menu::BODY_DELETE).enabled);
        assert!(!action_item(&items, menu::BODY_CLEAR_FORMAT).enabled);
        assert!(action_item(&items, menu::BODY_SELECT_ALL).enabled);

        state.has_selection = true;
        state.can_undo = true;
        state.clipboard_text = true;
        let items = body_menu_items(&state);
        for id in [
            menu::BODY_UNDO,
            menu::BODY_CUT,
            menu::BODY_COPY,
            menu::BODY_PASTE,
            menu::BODY_PASTE_PLAIN,
            menu::BODY_DELETE,
            menu::BODY_CLEAR_FORMAT,
        ] {
            assert!(action_item(&items, id).enabled, "{id}");
        }
    }

    #[test]
    fn menu_action_ids_map_back_to_note_and_body_operations() {
        assert_eq!(note_command(menu::NOTE_NEW), Some(MenuCommand::New));
        assert_eq!(note_command(menu::NOTE_RENAME), Some(MenuCommand::Rename));
        assert_eq!(
            note_command(menu::NOTE_COLLAPSE),
            Some(MenuCommand::ToggleMinimized)
        );
        assert_eq!(note_command(menu::NOTE_HIDE), Some(MenuCommand::Hide));
        assert_eq!(note_command(menu::NOTE_DELETE), Some(MenuCommand::Delete));
        assert_eq!(
            note_command(menu::NOTE_TOPMOST),
            Some(MenuCommand::ToggleTopmost)
        );
        assert_eq!(
            note_command(menu::NOTE_KEEP_VISIBLE),
            Some(MenuCommand::ToggleKeepVisible)
        );
        assert_eq!(
            note_command(&menu::note_color_id(3)),
            Some(MenuCommand::Color(3))
        );
        assert_eq!(note_command("other"), None);
        assert_eq!(note_format_op(menu::NOTE_FORMAT_BOLD), Some(FormatOp::Bold));
        assert_eq!(
            note_format_op(menu::NOTE_FORMAT_BULLETS),
            Some(FormatOp::Bullets)
        );
        assert!(matches!(
            body_action(menu::FMT_STRIKE),
            Some(BodyAction::Format(FormatOp::Strike))
        ));
        assert!(matches!(
            body_action(menu::FMT_ALIGN_RIGHT),
            Some(BodyAction::Format(FormatOp::AlignRight))
        ));
        assert!(matches!(
            body_action("fmt.color.2"),
            Some(BodyAction::Color(2))
        ));
        assert!(body_action("unknown").is_none());
    }

    #[test]
    fn header_button_anchors_are_the_button_rects() {
        let buttons = HeaderButtons::new(260.0);
        assert_eq!(buttons.anchor(HeaderButton::Menu), buttons.menu);
        assert_eq!(buttons.anchor(HeaderButton::KeepVisible), buttons.keep);
        assert_eq!(buttons.anchor(HeaderButton::Pin), buttons.pin);
        assert_eq!(buttons.anchor(HeaderButton::Collapse), buttons.collapse);
        assert_eq!(buttons.anchor(HeaderButton::Close), buttons.close);
    }

    #[test]
    fn header_tips_translate() {
        let cases = [
            (HeaderButton::Menu, false, crate::i18n::key::TIP_STICKY_MENU),
            (
                HeaderButton::KeepVisible,
                false,
                crate::i18n::key::STICKY_MENU_KEEP_VISIBLE,
            ),
            (
                HeaderButton::Pin,
                false,
                crate::i18n::key::STICKY_MENU_TOPMOST,
            ),
            (
                HeaderButton::Collapse,
                false,
                crate::i18n::key::STICKY_MENU_COLLAPSE,
            ),
            (
                HeaderButton::Collapse,
                true,
                crate::i18n::key::STICKY_MENU_EXPAND,
            ),
            (HeaderButton::Close, false, crate::i18n::key::STICKY_HIDE),
        ];
        for (button, minimized, tip_key) in cases {
            assert_eq!(header_tip_key(button, minimized), tip_key);
            for language in [
                crate::i18n::Language::Ja,
                crate::i18n::Language::En,
                crate::i18n::Language::Ko,
            ] {
                let text = crate::i18n::text_in(language, tip_key);
                assert!(!text.is_empty(), "{tip_key} {language:?}");
                assert_ne!(text, tip_key, "{tip_key} {language:?}");
            }
        }
    }

    #[test]
    fn header_buttons_follow_the_original_columns() {
        let buttons = HeaderButtons::new(260.0);
        assert_eq!(
            buttons.menu,
            RectF {
                x: 1.0,
                y: 1.0,
                w: 26.0,
                h: 26.0
            }
        );
        assert_eq!(
            buttons.keep,
            RectF {
                x: 152.0,
                y: 2.0,
                w: 24.0,
                h: 24.0
            }
        );
        assert_eq!(
            buttons.pin,
            RectF {
                x: 178.0,
                y: 2.0,
                w: 24.0,
                h: 24.0
            }
        );
        assert_eq!(
            buttons.collapse,
            RectF {
                x: 205.0,
                y: 1.0,
                w: 26.0,
                h: 26.0
            }
        );
        assert_eq!(
            buttons.close,
            RectF {
                x: 233.0,
                y: 1.0,
                w: 26.0,
                h: 26.0
            }
        );
        assert_eq!(
            buttons.title_rect(),
            RectF {
                x: 30.0,
                y: 0.0,
                w: 118.0,
                h: 28.0
            }
        );
        assert_eq!(
            buttons.title_input_rect(),
            RectF {
                x: 30.0,
                y: 3.0,
                w: 118.0,
                h: 22.0
            }
        );
    }

    #[test]
    fn body_rect_has_seven_dip_margins_on_every_side() {
        let body = body_rect(260.0, 200.0);
        assert_eq!(
            body,
            RectF {
                x: 7.0,
                y: 35.0,
                w: 246.0,
                h: 158.0
            }
        );
        assert_eq!(260.0 - (body.x + body.w), 7.0);
        assert_eq!(200.0 - (body.y + body.h), 7.0);
    }

    #[test]
    fn body_line_height_matches_the_original_minimum() {
        assert_eq!(line_height(10.0), 14.0);
        assert_eq!(line_height(12.0), 15.0);
        assert_eq!(line_height(20.0), 25.0);
    }

    #[test]
    fn title_caret_stays_inside_the_input() {
        let input = RectF {
            x: 30.0,
            y: 3.0,
            w: 118.0,
            h: 22.0,
        };
        assert_eq!(
            title_caret_rect(input, 20.0),
            RectF {
                x: 53.0,
                y: 6.0,
                w: 1.0,
                h: 16.0
            }
        );
        // Long titles stop at the input's right edge.
        let caret = title_caret_rect(input, 500.0);
        assert_eq!(caret.x, 146.0);
        assert_eq!(caret.y, 6.0);
    }

    #[test]
    fn body_caret_follows_the_paragraph_and_scroll() {
        let body = RectF {
            x: 7.0,
            y: 35.0,
            w: 246.0,
            h: 158.0,
        };
        let layout_caret = RectF {
            x: 20.0,
            y: 2.0,
            w: 1.5,
            h: 18.0,
        };
        assert_eq!(
            body_caret_rect(body, 10.0, 7.0, 4.0, layout_caret),
            RectF {
                x: 27.0,
                y: 43.0,
                w: 1.0,
                h: 18.0
            }
        );
        // A caret past the right edge stops at the last column.
        let wide = RectF {
            x: 500.0,
            ..layout_caret
        };
        assert_eq!(body_caret_rect(body, 0.0, 7.0, 0.0, wide).x, 252.0);
    }

    #[test]
    fn ime_client_pixels_include_the_dpi_scale() {
        let rect = RectF {
            x: 10.0,
            y: 20.0,
            w: 1.0,
            h: 16.0,
        };
        assert_eq!(ime_client_px(rect, 1.0), (10, 20, 16));
        assert_eq!(ime_client_px(rect, 1.5), (15, 30, 24));
        assert_eq!(ime_client_px(rect, 2.0), (20, 40, 32));
        let rect = RectF {
            x: 10.4,
            y: 20.4,
            ..rect
        };
        assert_eq!(ime_client_px(rect, 1.5), (16, 31, 24));
    }
}
