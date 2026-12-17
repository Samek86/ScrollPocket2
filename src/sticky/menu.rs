//! The app's own menus: a small custom-drawn popup instead of the Windows
//! menu, so it can look like the first generation's WPF menus.
//!
//! The menu runs a modal message loop while no store is borrowed. It is
//! given a snapshot of what it shows, and returns the chosen action id.
//! Font-size buttons are the one action that keeps the menu open; they are
//! reported live so the caller can write the note while the menu stays up.

use std::cell::Cell;
use std::mem;
use std::sync::Once;

use windows::Foundation::Numerics::Vector2;
use windows::Win32::Foundation::{COLORREF, HWND, LPARAM, LRESULT, POINT, WPARAM};
use windows::Win32::Graphics::Gdi::{
    GetMonitorInfoW, MONITOR_DEFAULTTONEAREST, MONITORINFO, MonitorFromPoint,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetCapture, ReleaseCapture, SetCapture, SetFocus, VIRTUAL_KEY, VK_DOWN, VK_ESCAPE, VK_LEFT,
    VK_RETURN, VK_RIGHT, VK_UP,
};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, GWLP_USERDATA, GetCursorPos,
    GetMessageW, GetWindowLongPtrW, HWND_TOPMOST, IDC_HAND, IsWindow, LWA_ALPHA, LoadCursorW,
    MA_NOACTIVATE, MSG, PostQuitMessage, RegisterClassExW, SW_HIDE, SW_SHOWNOACTIVATE,
    SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE, SetForegroundWindow, SetLayeredWindowAttributes,
    SetWindowLongPtrW, SetWindowPos, ShowWindow, TranslateMessage, WM_CLOSE, WM_DPICHANGED,
    WM_KEYDOWN, WM_KILLFOCUS, WM_LBUTTONDOWN, WM_LBUTTONUP, WM_MBUTTONDOWN, WM_MOUSEACTIVATE,
    WM_MOUSEMOVE, WM_RBUTTONDOWN, WM_RBUTTONUP, WNDCLASSEXW, WS_EX_LAYERED,
    WS_EX_NOREDIRECTIONBITMAP, WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_POPUP,
};
use windows::core::{PCWSTR, w};

use super::palette;
use crate::config::{Backdrop, Rgba, Theme};
use crate::i18n::{self, key};
use crate::layout::{RectF, RectI};
use crate::log;
use crate::render::device::RenderDevice;
use crate::render::island::IslandVisual;
use crate::settings::palette::Palette;
use crate::ui::painter::{Align, Painter, TextCache, TextStyle, draw_on};
use crate::ui::tooltip::{MeasuredTooltip, Tooltip, place_at_cursor};
use crate::window::tooltip::TooltipWindow;

const CLASS: PCWSTR = w!("ScrollPocket2StickyMenu");

// The original's ContextMenuStyle.xaml, with the app's rounder shape.
const BORDER: f32 = 1.0;
const RADIUS: f32 = 10.0;
const PAD_Y: f32 = 5.0;
const PAD_X: f32 = 14.0;
const ITEM_H: f32 = 28.0;
const SEPARATOR_H: f32 = 7.0;
const ICON_COL: f32 = 32.0;
const ARROW_COL: f32 = 14.0;
const GESTURE_PAD: f32 = 16.0;
const FONT_SIZE: f32 = 12.5;
const GESTURE_SIZE: f32 = 11.0;
const HOVER_INSET: f32 = 4.0;
const HOVER_RADIUS: f32 = 6.0;
const SHADOW: f32 = 12.0;
const SHADOW_LAYERS: usize = 7;

// The format panel: StickyNoteWindow.xaml's Grid, 58px label column and all.
const FP_LABEL_W: f32 = 58.0;
const FP_PAD_X: f32 = 8.0;
const FP_PAD_Y: f32 = 6.0;
const FP_GROUP_H: f32 = 30.0;
const FP_BTN_W: f32 = 30.0;
const FP_BTN_H: f32 = 28.0;
const FP_SWATCH_W: f32 = 26.0;
const FP_ROW_STEP: f32 = 34.0;
const FP_COLOR_EXTRA: f32 = 4.0;
const FP_GROUP_W: [f32; 5] = [100.0, 122.0, 152.0, 62.0, 158.0];
const FP_WIDTH: f32 = FP_PAD_X * 2.0 + FP_LABEL_W + 158.0;
const FP_HEIGHT: f32 = FP_PAD_Y * 2.0 + FP_GROUP_H * 5.0 + 4.0 * 4.0 + FP_COLOR_EXTRA;

pub const NOTE_NEW: &str = "note.new";
pub const NOTE_RENAME: &str = "note.rename";
pub const NOTE_COLLAPSE: &str = "note.collapse";
pub const NOTE_HIDE: &str = "note.hide";
pub const NOTE_DELETE: &str = "note.delete";
pub const NOTE_TOPMOST: &str = "note.topmost";
pub const NOTE_KEEP_VISIBLE: &str = "note.keep_visible";
pub const NOTE_REMINDER_OFF: &str = "note.reminder.off";
pub const NOTE_REMINDER_10M: &str = "note.reminder.10m";
pub const NOTE_REMINDER_1H: &str = "note.reminder.1h";
pub const NOTE_REMINDER_TOMORROW: &str = "note.reminder.tomorrow";
pub const NOTE_REMINDER_DAILY: &str = "note.reminder.daily";
pub const NOTE_REMINDER_WEEKLY: &str = "note.reminder.weekly";
pub const NOTE_FORMAT_BOLD: &str = "note.format.bold";
pub const NOTE_FORMAT_ITALIC: &str = "note.format.italic";
pub const NOTE_FORMAT_UNDERLINE: &str = "note.format.underline";
pub const NOTE_FORMAT_BULLETS: &str = "note.format.bullets";
const NOTE_COLOR_PREFIX: &str = "note.color.";

pub const BODY_UNDO: &str = "body.undo";
pub const BODY_CUT: &str = "body.cut";
pub const BODY_COPY: &str = "body.copy";
pub const BODY_PASTE: &str = "body.paste";
pub const BODY_PASTE_PLAIN: &str = "body.paste_plain";
pub const BODY_DELETE: &str = "body.delete";
pub const BODY_SELECT_ALL: &str = "body.select_all";
pub const BODY_CLEAR_FORMAT: &str = "body.clear_format";

pub const FMT_BOLD: &str = "fmt.bold";
pub const FMT_ITALIC: &str = "fmt.italic";
pub const FMT_UNDERLINE: &str = "fmt.underline";
pub const FMT_STRIKE: &str = "fmt.strike";
pub const FMT_BULLETS: &str = "fmt.bullets";
pub const FMT_NUMBERING: &str = "fmt.numbering";
pub const FMT_ALIGN_LEFT: &str = "fmt.align_left";
pub const FMT_ALIGN_CENTER: &str = "fmt.align_center";
pub const FMT_ALIGN_RIGHT: &str = "fmt.align_right";
pub const FMT_DATE: &str = "fmt.date";
pub const FMT_TIME: &str = "fmt.time";
const FMT_COLOR_PREFIX: &str = "fmt.color.";

thread_local! {
    static OPEN: Cell<bool> = const { Cell::new(false) };
}

struct OpenGuard;

impl OpenGuard {
    fn new() -> Option<OpenGuard> {
        OPEN.with(|open| {
            if open.get() {
                None
            } else {
                open.set(true);
                Some(OpenGuard)
            }
        })
    }
}

impl Drop for OpenGuard {
    fn drop(&mut self) {
        OPEN.with(|open| open.set(false));
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct ActionItem {
    pub id: String,
    pub label: String,
    pub gesture: String,
    pub icon: Option<char>,
    pub swatch: Option<Rgba>,
    pub checked: bool,
    pub enabled: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub struct MenuColor {
    pub key: String,
    pub name: String,
    pub color: Rgba,
}

#[derive(Clone, Debug, PartialEq)]
pub struct FormatPanel {
    pub font_size: f64,
    pub bold: bool,
    pub italic: bool,
    pub underline: bool,
    pub strikethrough: bool,
    pub bullets: bool,
    pub numbering: bool,
    pub align_left: bool,
    pub align_center: bool,
    pub align_right: bool,
    pub color_key: String,
    pub colors: Vec<MenuColor>,
}

#[derive(Clone, Debug, PartialEq)]
pub enum MenuItem {
    Action(ActionItem),
    Separator,
    Submenu {
        id: String,
        label: String,
        icon: Option<char>,
        enabled: bool,
        items: Vec<MenuItem>,
    },
    FormatPanel(FormatPanel),
}
impl ActionItem {
    pub fn new(id: impl Into<String>, label: impl Into<String>) -> ActionItem {
        ActionItem {
            id: id.into(),
            label: label.into(),
            gesture: String::new(),
            icon: None,
            swatch: None,
            checked: false,
            enabled: true,
        }
    }
}

impl MenuItem {
    pub fn action(id: impl Into<String>, label: impl Into<String>) -> MenuItem {
        MenuItem::Action(ActionItem::new(id, label))
    }
}

/// Something the open menu must tell its caller at once. Only font size
/// keeps the menu open; every other action is returned when it closes.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum LiveAction {
    FontSizeDelta(f64),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FormatHitId {
    FontMinus,
    FontPlus,
    Bold,
    Italic,
    Underline,
    Strike,
    Bullets,
    Numbering,
    AlignLeft,
    AlignCenter,
    AlignRight,
    InsertDate,
    InsertTime,
    Color(usize),
}

/// The one-line tip for an icon-only format button. Colour swatches use
/// the panel's own colour name instead.
fn format_tip_key(id: FormatHitId) -> Option<&'static str> {
    Some(match id {
        FormatHitId::FontMinus => key::MEMO_FONT_SMALLER,
        FormatHitId::FontPlus => key::MEMO_FONT_LARGER,
        FormatHitId::Bold => key::STICKY_MENU_BOLD,
        FormatHitId::Italic => key::STICKY_MENU_ITALIC,
        FormatHitId::Underline => key::STICKY_MENU_UNDERLINE,
        FormatHitId::Strike => key::TIP_STRIKE,
        FormatHitId::Bullets => key::STICKY_MENU_BULLETS,
        FormatHitId::Numbering => key::TIP_NUMBERING,
        FormatHitId::AlignLeft => key::TIP_ALIGN_LEFT,
        FormatHitId::AlignCenter => key::TIP_ALIGN_CENTER,
        FormatHitId::AlignRight => key::TIP_ALIGN_RIGHT,
        FormatHitId::InsertDate => key::TIP_INSERT_DATE,
        FormatHitId::InsertTime => key::TIP_INSERT_TIME,
        FormatHitId::Color(_) => return None,
    })
}

impl FormatHitId {
    /// The action a click returns, or `None` for the font buttons, which
    /// stay in the menu and report a [`LiveAction`] instead.
    pub fn action(self) -> Option<String> {
        Some(match self {
            FormatHitId::FontMinus | FormatHitId::FontPlus => return None,
            FormatHitId::Bold => FMT_BOLD.into(),
            FormatHitId::Italic => FMT_ITALIC.into(),
            FormatHitId::Underline => FMT_UNDERLINE.into(),
            FormatHitId::Strike => FMT_STRIKE.into(),
            FormatHitId::Bullets => FMT_BULLETS.into(),
            FormatHitId::Numbering => FMT_NUMBERING.into(),
            FormatHitId::AlignLeft => FMT_ALIGN_LEFT.into(),
            FormatHitId::AlignCenter => FMT_ALIGN_CENTER.into(),
            FormatHitId::AlignRight => FMT_ALIGN_RIGHT.into(),
            FormatHitId::InsertDate => FMT_DATE.into(),
            FormatHitId::InsertTime => FMT_TIME.into(),
            FormatHitId::Color(index) => format!("{FMT_COLOR_PREFIX}{index}"),
        })
    }
}

pub fn fmt_color_index(id: &str) -> Option<usize> {
    id.strip_prefix(FMT_COLOR_PREFIX)?.parse().ok()
}

pub fn note_color_id(index: usize) -> String {
    format!("{NOTE_COLOR_PREFIX}{index}")
}

pub fn note_color_index(id: &str) -> Option<usize> {
    id.strip_prefix(NOTE_COLOR_PREFIX)?.parse().ok()
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct MenuColors {
    bg: Rgba,
    border: Rgba,
    text: Rgba,
    help: Rgba,
    disabled: Rgba,
    hover: Rgba,
    hover_text: Rgba,
    main: Rgba,
    shadow: Rgba,
}

impl MenuColors {
    fn for_theme(theme: &Theme) -> MenuColors {
        // The Settings palette already knows the opaque surface colour and
        // keeps subtext readable on it, so menus share those rules.
        let palette = Palette::from_theme(theme);
        // Half the original strength (light 0x28, dark 0x40); the spread
        // and offset in `draw_menu` are unchanged. Every context menu in
        // the app goes through this one engine, so all of them match.
        let shadow_alpha = if palette.light { 0x14 } else { 0x20 };
            MenuColors {
            bg: palette.bg,
            border: palette.faint(0x33),
            text: theme.text,
            help: palette.subtext,
            disabled: palette.subtext,
            hover: palette.accent,
            hover_text: theme.on_accent(),
            main: palette.accent,
            shadow: Rgba(0x00, 0x00, 0x00, shadow_alpha),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum RowKind {
    Action,
    Separator,
    Submenu,
    Format,
}

#[derive(Clone, Copy, Debug)]
struct Row {
    kind: RowKind,
    rect: RectF,
}

#[derive(Clone, Debug)]
struct Layout {
    width: f32,
    height: f32,
    rows: Vec<Row>,
    gesture_w: f32,
    has_gesture: bool,
}

#[derive(Clone, Copy, Debug)]
struct FormatHit {
    id: FormatHitId,
    rect: RectF,
}

#[derive(Clone, Debug)]
struct FormatLayout {
    labels: [RectF; 5],
    groups: [RectF; 5],
    value: RectF,
    hits: Vec<FormatHit>,
}

fn format_layout(rect: RectF) -> FormatLayout {
    let x = rect.x + FP_PAD_X;
    let group_x = x + FP_LABEL_W;
    let y0 = rect.y + FP_PAD_Y;
    let ys = [
        y0,
        y0 + FP_ROW_STEP,
        y0 + FP_ROW_STEP * 2.0,
        y0 + FP_ROW_STEP * 3.0,
        y0 + FP_ROW_STEP * 4.0 + FP_COLOR_EXTRA,
    ];
    let mut labels = [RectF::default(); 5];
    let mut groups = [RectF::default(); 5];
    for i in 0..5 {
        labels[i] = RectF {
            x,
            y: ys[i],
            w: FP_LABEL_W,
            h: FP_GROUP_H,
        };
        groups[i] = RectF {
            x: group_x,
            y: ys[i],
            w: FP_GROUP_W[i],
            h: FP_GROUP_H,
        };
    }
    let mut hits = Vec::new();
    let mut button = |id, bx: f32, by: f32, w: f32| {
        hits.push(FormatHit {
            id,
            rect: RectF {
                x: bx,
                y: by,
                w,
                h: FP_BTN_H,
            },
        });
    };
    // Size: [-] value [+].
    button(FormatHitId::FontMinus, group_x + 1.0, ys[0] + 1.0, FP_BTN_W);
    let value = RectF {
        x: group_x + 1.0 + FP_BTN_W,
        y: ys[0],
        w: 38.0,
        h: FP_GROUP_H,
    };
    button(
        FormatHitId::FontPlus,
        value.x + value.w,
        ys[0] + 1.0,
        FP_BTN_W,
    );
    // Style.
    for (i, id) in [
        FormatHitId::Bold,
        FormatHitId::Italic,
        FormatHitId::Underline,
        FormatHitId::Strike,
    ]
    .into_iter()
    .enumerate()
    {
        button(
            id,
            group_x + 1.0 + i as f32 * FP_BTN_W,
            ys[1] + 1.0,
            FP_BTN_W,
        );
    }
    // Paragraph.
    for (i, id) in [
        FormatHitId::Bullets,
        FormatHitId::Numbering,
        FormatHitId::AlignLeft,
        FormatHitId::AlignCenter,
        FormatHitId::AlignRight,
    ]
    .into_iter()
    .enumerate()
    {
        button(
            id,
            group_x + 1.0 + i as f32 * FP_BTN_W,
            ys[2] + 1.0,
            FP_BTN_W,
        );
    }
    // Insert.
    for (i, id) in [FormatHitId::InsertDate, FormatHitId::InsertTime]
        .into_iter()
        .enumerate()
    {
        button(
            id,
            group_x + 1.0 + i as f32 * FP_BTN_W,
            ys[3] + 1.0,
            FP_BTN_W,
        );
    }
    // Colours.
    for i in 0..palette::COLORS.len() {
        button(
            FormatHitId::Color(i),
            group_x + 1.0 + i as f32 * FP_SWATCH_W,
            ys[4] + 1.0,
            FP_SWATCH_W,
        );
    }
    FormatLayout {
        labels,
        groups,
        value,
        hits,
    }
}

/// Pure width math: the text columns plus the fixed icon, gesture and
/// right-padding columns, checked without DirectWrite.
pub fn level_width(label_w: f32, gesture_w: f32, has_gesture: bool, format_w: f32) -> f32 {
    let row = ICON_COL
        + label_w.max(0.0).ceil()
        + if has_gesture {
            gesture_w.max(0.0).ceil() + GESTURE_PAD
        } else {
            0.0
        }
        + PAD_X;
    row.max(format_w) + BORDER * 2.0
}

fn build_layout(items: &[MenuItem], label_w: f32, gesture_w: f32) -> Layout {
    let has_gesture = items.iter().any(|item| match item {
        MenuItem::Action(a) => !a.gesture.is_empty(),
        MenuItem::Submenu { .. } => false,
        _ => false,
    });
    let has_format = items
        .iter()
        .any(|item| matches!(item, MenuItem::FormatPanel(_)));
    let width = level_width(
        label_w,
        gesture_w,
        has_gesture,
        if has_format { FP_WIDTH } else { 0.0 },
    );
    let mut rows = Vec::new();
    let mut y = BORDER + PAD_Y;
    for item in items {
        let (kind, h) = match item {
            MenuItem::Action(_) => (RowKind::Action, ITEM_H),
            MenuItem::Separator => (RowKind::Separator, SEPARATOR_H),
            MenuItem::Submenu { .. } => (RowKind::Submenu, ITEM_H),
            MenuItem::FormatPanel(_) => (RowKind::Format, FP_HEIGHT),
        };
        rows.push(Row {
            kind,
            rect: RectF {
                x: BORDER,
                y,
                w: width - BORDER * 2.0,
                h,
            },
        });
        y += h;
    }
    let height = y + PAD_Y + BORDER;
    Layout {
        width,
        height,
        rows,
        gesture_w,
        has_gesture,
    }
}

/// The hover pill leaves a little of the menu background at both sides.
fn hover_background(row: RectF) -> RectF {
    RectF {
        x: row.x + HOVER_INSET,
        w: (row.w - HOVER_INSET * 2.0).max(0.0),
        ..row
    }
}

/// Places the menu's top-left at the cursor, flipping to the other side of
/// it near the work area's right/bottom edge, then keeps it on screen.
pub fn place_root(cursor: POINT, size: (i32, i32), work: RectI) -> (i32, i32) {
    let mut x = cursor.x;
    let mut y = cursor.y;
    if x + size.0 > work.right {
        x = cursor.x - size.0;
    }
    if y + size.1 > work.bottom {
        y = cursor.y - size.1;
    }
    let max_x = (work.right - size.0).max(work.left);
    let max_y = (work.bottom - size.1).max(work.top);
    (x.clamp(work.left, max_x), y.clamp(work.top, max_y))
}

/// A submenu opens to the right of its row, overlapping the parent by one
/// DIP; near the edge it flips to the left, and upwards when needed.
fn place_submenu(
    parent: RectI,
    item: RectI,
    size: (i32, i32),
    work: RectI,
    scale: f32,
) -> (i32, i32) {
    let overlap = (1.0 * scale).round() as i32;
    let drop = (3.0 * scale).round() as i32;
    let mut x = parent.right - overlap;
    let mut y = item.top - drop;
    if x + size.0 > work.right {
        x = parent.left - size.0 + overlap;
    }
    if y + size.1 > work.bottom {
        y = item.bottom - size.1 + drop;
    }
    let max_x = (work.right - size.0).max(work.left);
    let max_y = (work.bottom - size.1).max(work.top);
    (x.clamp(work.left, max_x), y.clamp(work.top, max_y))
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Hit {
    Item(usize),
    Format(FormatHitId),
    FormatPanel,
    None,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum HoverKey {
    Item(usize, usize),
    Format(usize, FormatHitId),
    Blank(usize),
    Outside,
}

struct Level {
    hwnd: HWND,
    visual: IslandVisual,
    items: Vec<MenuItem>,
    layout: Layout,
    origin: (i32, i32),
    scale: f32,
    selected: Option<usize>,
    hover_format: Option<FormatHitId>,
}

impl Level {
    /// The menu itself (without the transparent shadow margin), in screen
    /// pixels.
    fn menu_rect(&self) -> RectI {
        let shadow = (SHADOW * self.scale).round() as i32;
        let w = (self.layout.width * self.scale).round() as i32;
        let h = (self.layout.height * self.scale).round() as i32;
        RectI {
            left: self.origin.0 + shadow,
            top: self.origin.1 + shadow,
            right: self.origin.0 + shadow + w,
            bottom: self.origin.1 + shadow + h,
        }
    }
}

struct Session {
    dev: RenderDevice,
    text: TextCache,
    paint_theme: Theme,
    colors: MenuColors,
    owner: HWND,
    restore_owner: bool,
    anchor: POINT,
    scale: f32,
    work: RectI,
    levels: Vec<Level>,
    open_path: Vec<usize>,
    active: usize,
    hover_key: Option<HoverKey>,
    pressed: bool,
    done: bool,
    outcome: Option<String>,
    pending_live: Vec<LiveAction>,
    root_items: Vec<MenuItem>,
    tooltip: Option<TooltipWindow>,
    tip_cache: Option<(String, MeasuredTooltip)>,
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
            hCursor: LoadCursorW(None, IDC_HAND).unwrap_or_default(),
            lpszClassName: CLASS,
            ..Default::default()
        };
        RegisterClassExW(&wc);
    });
}

fn work_area_at(point: POINT) -> RectI {
    unsafe {
        let monitor = MonitorFromPoint(point, MONITOR_DEFAULTTONEAREST);
        let mut info = MONITORINFO {
            cbSize: size_of::<MONITORINFO>() as u32,
            ..Default::default()
        };
        if GetMonitorInfoW(monitor, &mut info).as_bool() {
            let r = info.rcWork;
            RectI {
                left: r.left,
                top: r.top,
                right: r.right,
                bottom: r.bottom,
            }
        } else {
            RectI {
                left: 0,
                top: 0,
                right: 1920,
                bottom: 1080,
            }
        }
    }
}

fn scale_at(point: POINT) -> f32 {
    let monitor = unsafe { MonitorFromPoint(point, MONITOR_DEFAULTTONEAREST) };
    crate::monitors::info_for(monitor)
        .map(|m| m.scale)
        .unwrap_or(1.0)
}

impl Session {
    fn new(
        dev: &RenderDevice,
        theme: &Theme,
        owner: HWND,
        anchor: POINT,
        items: Vec<MenuItem>,
    ) -> Option<Session> {
        let colors = MenuColors::for_theme(theme);
        let paint_theme = Theme {
            backdrop: Backdrop::Solid,
            tint: Rgba(0, 0, 0, 0),
            text: colors.text,
            subtext: colors.help,
            accent: colors.main,
        };
        Some(Session {
            dev: dev.clone(),
            text: TextCache::default(),
            paint_theme,
            colors,
            owner,
            restore_owner: true,
            anchor,
            scale: scale_at(anchor),
            work: work_area_at(anchor),
            levels: Vec::new(),
            open_path: Vec::new(),
            active: 0,
            hover_key: None,
            pressed: false,
            done: false,
            outcome: None,
            pending_live: Vec::new(),
            root_items: items,
            tooltip: None,
            tip_cache: None,
        })
    }

    fn attach(&mut self) -> bool {
        register_class();
        let items = mem::take(&mut self.root_items);
        let layout = self.layout_for(&items);
        let size = self.menu_size(&layout);
        let (x, y) = place_root(self.anchor, size, self.work);
        let Some(level) = self.create_level(items, layout, x, y) else {
            return false;
        };
        self.levels.push(level);
        self.redraw(0);
        let hwnd = self.levels[0].hwnd;
        unsafe {
            let _ = ShowWindow(hwnd, SW_SHOWNOACTIVATE);
            // The note itself is topmost too; re-raise so the menu is never
            // drawn underneath the note it belongs to.
            let _ = SetWindowPos(
                hwnd,
                Some(HWND_TOPMOST),
                0,
                0,
                0,
                0,
                SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
            );
            let _ = SetForegroundWindow(hwnd);
            let _ = SetFocus(Some(hwnd));
            SetCapture(hwnd);
        }
        true
    }

    fn menu_size(&self, layout: &Layout) -> (i32, i32) {
        (
            (layout.width * self.scale).round() as i32,
            (layout.height * self.scale).round() as i32,
        )
    }

    fn layout_for(&self, items: &[MenuItem]) -> Layout {
        let mut label_w: f32 = 0.0;
        let mut gesture_w: f32 = 0.0;
        if let Ok(surface) = self.dev.create_surface(1.0, 1.0) {
            let label_style = TextStyle {
                size: FONT_SIZE,
                ..TextStyle::default()
            };
            let gesture_style = TextStyle {
                size: GESTURE_SIZE,
                ..TextStyle::default()
            };
            let _ = draw_on(
                &surface,
                &self.dev.dwrite,
                &self.text,
                &self.paint_theme,
                1.0,
                |p| {
                    for item in items {
                        match item {
                            MenuItem::Action(a) => {
                                label_w = label_w.max(p.text_width(&a.label, &label_style));
                                if !a.gesture.is_empty() {
                                    gesture_w =
                                        gesture_w.max(p.text_width(&a.gesture, &gesture_style));
                                }
                            }
                            MenuItem::Submenu { label, .. } => {
                                label_w =
                                    label_w.max(p.text_width(label, &label_style) + ARROW_COL);
                            }
                            _ => {}
                        }
                    }
                },
            );
        }
        build_layout(items, label_w.ceil(), gesture_w.ceil())
    }

    fn create_level(
        &mut self,
        items: Vec<MenuItem>,
        layout: Layout,
        x: i32,
        y: i32,
    ) -> Option<Level> {
        let scale = self.scale;
        let shadow = (SHADOW * scale).round() as i32;
        let (mw, mh) = self.menu_size(&layout);
        let (w, h) = (mw + shadow * 2, mh + shadow * 2);
        let origin = (x - shadow, y - shadow);
        register_class();
        let ex = WS_EX_TOOLWINDOW | WS_EX_TOPMOST | WS_EX_NOREDIRECTIONBITMAP | WS_EX_LAYERED;
        let hwnd = unsafe {
            CreateWindowExW(
                ex,
                CLASS,
                w!("ScrollPocket2 sticky menu"),
                WS_POPUP,
                origin.0,
                origin.1,
                w,
                h,
                None,
                None,
                Some(GetModuleHandleW(None).ok()?.into()),
                None,
            )
        };
        let hwnd = match hwnd {
            Ok(hwnd) => hwnd,
            Err(e) => {
                log::debug(&format!("sticky menu window failed: {e}"));
                return None;
            }
        };
        unsafe {
            let _ = SetLayeredWindowAttributes(hwnd, COLORREF(0), 255, LWA_ALPHA);
        }
        let mut visual = match IslandVisual::new(&self.dev, hwnd) {
            Ok(visual) => visual,
            Err(e) => {
                log::debug(&format!("sticky menu visual failed: {e}"));
                unsafe {
                    let _ = DestroyWindow(hwnd);
                }
                return None;
            }
        };
        let transparent = Theme {
            backdrop: Backdrop::Solid,
            tint: Rgba(0, 0, 0, 0),
            ..self.paint_theme.clone()
        };
        let full = Vector2 {
            x: w as f32,
            y: h as f32,
        };
        let placed = visual
            .set_theme(&transparent)
            .and_then(|_| visual.set_shape(full, Vector2 { x: 0.0, y: 0.0 }, 0.0, None, 0.0, false))
            .and_then(|_| visual.resize_content(&self.dev, w as f32, h as f32));
        if let Err(e) = placed {
            log::debug(&format!("sticky menu surface failed: {e}"));
            unsafe {
                let _ = DestroyWindow(hwnd);
            }
            return None;
        }
        let level = Level {
            hwnd,
            visual,
            items,
            layout,
            origin,
            scale,
            selected: None,
            hover_format: None,
        };
        unsafe {
            SetWindowLongPtrW(hwnd, GWLP_USERDATA, self as *mut Session as isize);
        }
        Some(level)
    }

    fn redraw(&mut self, depth: usize) {
        let Some(level) = self.levels.get(depth) else {
            return;
        };
        let theme = self.paint_theme.clone();
        let colors = self.colors;
        let scale = level.scale;
        let _ = draw_on(
            level.visual.content_surface(),
            &self.dev.dwrite,
            &self.text,
            &theme,
            scale,
            |p| {
                draw_menu(
                    p,
                    &level.items,
                    &level.layout,
                    level.selected,
                    level.hover_format,
                    &colors,
                );
            },
        );
    }

    fn redraw_all(&mut self) {
        for depth in 0..self.levels.len() {
            self.redraw(depth);
        }
    }

    fn close_submenus_from(&mut self, depth: usize) {
        if self.levels.len() <= depth + 1 {
            return;
        }
        for level in self.levels.drain(depth + 1..) {
            unsafe {
                let _ = DestroyWindow(level.hwnd);
            }
        }
        self.open_path.truncate(depth);
        self.active = self.active.min(depth);
    }

    fn open_submenu(&mut self, depth: usize, index: usize) {
        let Some(MenuItem::Submenu {
            items,
            enabled: true,
            ..
        }) = self.levels.get(depth).and_then(|l| l.items.get(index))
        else {
            return;
        };
        if self.open_path.get(depth) == Some(&index) && self.levels.len() > depth + 1 {
            self.active = depth + 1;
            return;
        }
        let child_items = items.clone();
        self.close_submenus_from(depth);
        let parent = &self.levels[depth];
        let parent_rect = parent.menu_rect();
        let row = parent.layout.rows[index].rect;
        let s = parent.scale;
        let item_rect = RectI {
            left: parent_rect.left + (row.x * s).round() as i32,
            top: parent_rect.top + (row.y * s).round() as i32,
            right: parent_rect.left + ((row.x + row.w) * s).round() as i32,
            bottom: parent_rect.top + ((row.y + row.h) * s).round() as i32,
        };
        let layout = self.layout_for(&child_items);
        let size = self.menu_size(&layout);
        let (x, y) = place_submenu(parent_rect, item_rect, size, self.work, s);
        let Some(level) = self.create_level(child_items, layout, x, y) else {
            return;
        };
        self.levels.push(level);
        self.open_path.truncate(depth);
        self.open_path.push(index);
        self.active = depth + 1;
        let child_depth = self.levels.len() - 1;
        self.redraw(child_depth);
        if let Some(level) = self.levels.get(child_depth) {
            unsafe {
                let _ = ShowWindow(level.hwnd, SW_SHOWNOACTIVATE);
                let _ = SetWindowPos(
                    level.hwnd,
                    Some(HWND_TOPMOST),
                    0,
                    0,
                    0,
                    0,
                    SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
                );
            }
        }
    }

    fn select(&mut self, depth: usize, index: Option<usize>) -> bool {
        let Some(level) = self.levels.get_mut(depth) else {
            return false;
        };
        if level.selected == index {
            return false;
        }
        level.selected = index;
        true
    }

    fn set_hover_format(&mut self, depth: usize, id: Option<FormatHitId>) -> bool {
        let Some(level) = self.levels.get_mut(depth) else {
            return false;
        };
        if level.hover_format == id {
            return false;
        }
        level.hover_format = id;
        true
    }

    fn hit_at_cursor(&self) -> Option<(usize, Hit)> {
        let mut point = POINT::default();
        unsafe { GetCursorPos(&mut point) }.ok()?;
        for depth in (0..self.levels.len()).rev() {
            let level = &self.levels[depth];
            let rect = level.menu_rect();
            if rect.contains(point.x, point.y) {
                let x = (point.x - rect.left) as f32 / level.scale;
                let y = (point.y - rect.top) as f32 / level.scale;
                return Some((depth, hit_test(&level.layout, x, y)));
            }
        }
        None
    }

    fn on_mouse_move(&mut self) {
        let key = match self.hit_at_cursor() {
            Some((depth, Hit::Item(index))) => HoverKey::Item(depth, index),
            Some((depth, Hit::Format(id))) => HoverKey::Format(depth, id),
            Some((depth, Hit::FormatPanel | Hit::None)) => HoverKey::Blank(depth),
            None => HoverKey::Outside,
        };
        if self.hover_key != Some(key) {
            self.hover_key = Some(key);
            self.apply_hover(key);
        }
        self.sync_format_tip();
    }

    fn apply_hover(&mut self, key: HoverKey) {
        match key {
            HoverKey::Item(depth, index) => {
                self.close_submenus_from(depth);
                self.active = depth;
                let mut redraw = self.select(depth, Some(index));
                redraw |= self.set_hover_format(depth, None);
                let opens = matches!(
                    self.levels.get(depth).and_then(|l| l.items.get(index)),
                    Some(MenuItem::Submenu { enabled: true, .. })
                );
                if opens {
                    self.open_submenu(depth, index);
                } else if redraw {
                    self.redraw(depth);
                }
            }
            HoverKey::Format(depth, id) => {
                self.close_submenus_from(depth);
                self.active = depth;
                let mut redraw = self.select(depth, None);
                redraw |= self.set_hover_format(depth, Some(id));
                if redraw {
                    self.redraw(depth);
                }
            }
            HoverKey::Blank(depth) => {
                self.close_submenus_from(depth);
                self.active = depth;
                let mut redraw = self.select(depth, None);
                redraw |= self.set_hover_format(depth, None);
                if redraw {
                    self.redraw(depth);
                }
            }
            HoverKey::Outside => {
                self.close_submenus_from(0);
                self.active = 0;
                let mut redraw = false;
                for depth in 0..self.levels.len() {
                    redraw |= self.select(depth, None);
                    redraw |= self.set_hover_format(depth, None);
                }
                if redraw {
                    self.redraw_all();
                }
            }
        }
    }

    fn on_left_down(&mut self) {
        if self.hit_at_cursor().is_some() {
            self.pressed = true;
        } else {
            self.restore_owner = false;
            self.done = true;
        }
        self.sync_format_tip();
    }

    fn sync_format_tip(&mut self) {
        if self.pressed || self.done {
            self.hide_format_tip();
            return;
        }
        let Some(HoverKey::Format(depth, id)) = self.hover_key else {
            self.hide_format_tip();
            return;
        };
        let Some(text) = self.format_tip_label(depth, id) else {
            self.hide_format_tip();
            return;
        };
        let scale = self
            .levels
            .get(depth)
            .map(|level| level.scale)
            .unwrap_or(self.scale);
        let mut cursor = POINT::default();
        if unsafe { GetCursorPos(&mut cursor) }.is_err() {
            self.hide_format_tip();
            return;
        }
        let Some(measured) = self.measured_label(&text) else {
            self.hide_format_tip();
            return;
        };
        if self.tooltip.is_none() {
            self.tooltip = TooltipWindow::new(&self.dev)
                .inspect_err(|e| log::debug(&format!("sticky menu tooltip window failed: {e}")))
                .ok();
        }
        let at = place_at_cursor((cursor.x, cursor.y), scale);
        let theme = self.paint_theme.clone();
        let shown = match self.tooltip.as_mut() {
            Some(tooltip) => tooltip.show(&self.dev, &theme, scale, at, &measured),
            None => return,
        };
        if let Err(e) = shown {
            log::debug(&format!("sticky menu tooltip failed: {e}"));
            self.hide_format_tip();
        }
    }

    fn format_tip_label(&self, depth: usize, id: FormatHitId) -> Option<String> {
        if let Some(tip_key) = format_tip_key(id) {
            let text = i18n::text(tip_key);
            return (!text.is_empty()).then(|| text.to_string());
        }
        let FormatHitId::Color(index) = id else {
            return None;
        };
        let name = self.levels.get(depth).and_then(|level| {
            level.items.iter().find_map(|item| match item {
                MenuItem::FormatPanel(panel) => panel.colors.get(index).map(|color| color.name.as_str()),
                _ => None,
            })
        })?;
        (!name.is_empty()).then(|| name.to_string())
    }

    fn measured_label(&mut self, text: &str) -> Option<MeasuredTooltip> {
        if let Some((cached, tip)) = &self.tip_cache {
            if cached == text {
                return Some(tip.clone());
            }
        }
        let surface = self.dev.create_surface(1.0, 1.0).ok()?;
        let mut measured = None;
        let theme = self.paint_theme.clone();
        let drawn = draw_on(
            &surface,
            &self.dev.dwrite,
            &self.text,
            &theme,
            1.0,
            |p| {
                measured = Some(Tooltip::Label(text.to_string()).measure(p, 720.0));
            },
        );
        drawn.ok()?;
        let measured = measured?;
        self.tip_cache = Some((text.to_string(), measured.clone()));
        Some(measured)
    }

    fn hide_format_tip(&mut self) {
        if let Some(tooltip) = self.tooltip.as_mut() {
            tooltip.hide();
        }
    }

    fn on_left_up(&mut self) {
        if !self.pressed {
            return;
        }
        self.pressed = false;
        match self.hit_at_cursor() {
            Some((depth, Hit::Item(index))) => self.activate_item(depth, index),
            Some((depth, Hit::Format(id))) => self.activate_format(depth, id),
            Some(_) => {}
            None => {
                self.restore_owner = false;
                self.done = true;
            }
        }
    }

    fn activate_item(&mut self, depth: usize, index: usize) {
        let Some(item) = self
            .levels
            .get(depth)
            .and_then(|l| l.items.get(index))
            .cloned()
        else {
            return;
        };
        match item {
            MenuItem::Action(action) if action.enabled => {
                self.outcome = Some(action.id);
                self.done = true;
            }
            MenuItem::Submenu { enabled: true, .. } => {
                self.select(depth, Some(index));
                self.open_submenu(depth, index);
                self.redraw(depth);
            }
            _ => {}
        }
    }

    fn activate_format(&mut self, depth: usize, id: FormatHitId) {
        match id {
            FormatHitId::FontMinus => self.change_font(depth, -1.0),
            FormatHitId::FontPlus => self.change_font(depth, 1.0),
            _ => {
                if let Some(action) = id.action() {
                    self.outcome = Some(action);
                    self.done = true;
                }
            }
        }
    }

    fn change_font(&mut self, depth: usize, delta: f64) {
        let Some(panel) = self.levels.get_mut(depth).and_then(|level| {
            level.items.iter_mut().find_map(|item| match item {
                MenuItem::FormatPanel(panel) => Some(panel),
                _ => None,
            })
        }) else {
            return;
        };
        let current = if panel.font_size > 0.0 {
            panel.font_size
        } else {
            15.0
        };
        let next = (current + delta).clamp(10.0, 50.0);
        if (next - current).abs() < f64::EPSILON {
            return;
        }
        panel.font_size = next;
        self.pending_live.push(LiveAction::FontSizeDelta(delta));
        self.redraw(depth);
    }

    fn move_selection(&mut self, delta: isize) {
        self.hover_key = None;
        self.hide_format_tip();
        let depth = self.active;
        let Some(level) = self.levels.get(depth) else {
            return;
        };
        let enabled: Vec<usize> = level
            .items
            .iter()
            .enumerate()
            .filter(|(_, item)| match item {
                MenuItem::Action(a) => a.enabled,
                MenuItem::Submenu { enabled, .. } => *enabled,
                _ => false,
            })
            .map(|(index, _)| index)
            .collect();
        if enabled.is_empty() {
            return;
        }
        let next = match level
            .selected
            .and_then(|selected| enabled.iter().position(|&i| i == selected))
        {
            Some(at) => enabled[(at as isize + delta).rem_euclid(enabled.len() as isize) as usize],
            None if delta > 0 => enabled[0],
            None => enabled[enabled.len() - 1],
        };
        self.close_submenus_from(depth);
        self.active = depth;
        self.select(depth, Some(next));
        self.set_hover_format(depth, None);
        self.redraw(depth);
    }

    fn open_selected_submenu(&mut self) {
        self.hover_key = None;
        self.hide_format_tip();
        let depth = self.active;
        let Some(index) = self.levels.get(depth).and_then(|level| level.selected) else {
            return;
        };
        if !matches!(
            self.levels
                .get(depth)
                .and_then(|level| level.items.get(index)),
            Some(MenuItem::Submenu { enabled: true, .. })
        ) {
            return;
        }
        self.open_submenu(depth, index);
        if self.levels.len() > depth + 1 {
            self.active = depth + 1;
            if let Some(first) = self.levels[depth + 1]
                .items
                .iter()
                .position(|item| matches!(item, MenuItem::Action(a) if a.enabled))
            {
                self.select(depth + 1, Some(first));
            }
            self.redraw(depth + 1);
        }
    }

    fn close_submenu(&mut self) {
        self.hover_key = None;
        self.hide_format_tip();
        if self.active == 0 {
            return;
        }
        let parent = self.active - 1;
        self.close_submenus_from(parent);
        self.active = parent;
        self.redraw(parent);
    }

    fn activate_selected(&mut self) {
        let Some(index) = self
            .levels
            .get(self.active)
            .and_then(|level| level.selected)
        else {
            return;
        };
        self.activate_item(self.active, index);
    }

    fn on_key(&mut self, key: VIRTUAL_KEY) {
        match key {
            VK_ESCAPE => self.done = true,
            VK_DOWN => self.move_selection(1),
            VK_UP => self.move_selection(-1),
            VK_RIGHT => self.open_selected_submenu(),
            VK_LEFT => self.close_submenu(),
            VK_RETURN => self.activate_selected(),
            _ => {}
        }
    }

    fn on_message(&mut self, hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
        let Some(depth) = self.levels.iter().position(|level| level.hwnd == hwnd) else {
            return unsafe { DefWindowProcW(hwnd, msg, wp, lp) };
        };
        if depth > 0 {
            return match msg {
                WM_MOUSEACTIVATE => LRESULT(MA_NOACTIVATE as isize),
                _ => unsafe { DefWindowProcW(hwnd, msg, wp, lp) },
            };
        }
        match msg {
            WM_MOUSEACTIVATE => LRESULT(MA_NOACTIVATE as isize),
            WM_MOUSEMOVE => {
                self.on_mouse_move();
                LRESULT(0)
            }
            WM_LBUTTONDOWN => {
                self.on_left_down();
                LRESULT(0)
            }
            WM_LBUTTONUP => {
                self.on_left_up();
                LRESULT(0)
            }
            WM_RBUTTONDOWN | WM_MBUTTONDOWN => {
                if self.hit_at_cursor().is_none() {
                    self.restore_owner = false;
                    self.done = true;
                }
                LRESULT(0)
            }
            WM_RBUTTONUP => LRESULT(0),
            WM_KEYDOWN => {
                self.on_key(VIRTUAL_KEY(wp.0 as u16));
                LRESULT(0)
            }
            WM_KILLFOCUS | WM_DPICHANGED | WM_CLOSE => {
                self.restore_owner = false;
                self.done = true;
                LRESULT(0)
            }
            _ => unsafe { DefWindowProcW(hwnd, msg, wp, lp) },
        }
    }

    fn close(&mut self) {
        self.hide_format_tip();
        let root = self.levels.first().map(|level| level.hwnd);
        if let Some(root) = root {
            unsafe {
                if GetCapture() == root {
                    let _ = ReleaseCapture();
                }
                let _ = ShowWindow(root, SW_HIDE);
            }
        }
        for level in self.levels.drain(..).rev() {
            unsafe {
                let _ = DestroyWindow(level.hwnd);
            }
        }
        if self.restore_owner
            && !self.owner.0.is_null()
            && unsafe { IsWindow(Some(self.owner)) }.as_bool()
        {
            unsafe {
                let _ = SetForegroundWindow(self.owner);
            }
        }
    }

    fn run(&mut self, live: &mut impl FnMut(LiveAction)) -> Option<String> {
        let mut msg = MSG::default();
        loop {
            for action in self.pending_live.drain(..) {
                live(action);
            }
            if self.done {
                break;
            }
            let got = unsafe { GetMessageW(&mut msg, None, 0, 0) };
            if got.0 == -1 {
                break;
            }
            if got.0 == 0 {
                // Let the app's own loop see the quit it was posted.
                unsafe { PostQuitMessage(msg.wParam.0 as i32) };
                break;
            }
            unsafe {
                let _ = TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
        }
        for action in self.pending_live.drain(..) {
            live(action);
        }
        self.close();
        self.outcome.take()
    }
}

fn hit_test(layout: &Layout, x: f32, y: f32) -> Hit {
    for (index, row) in layout.rows.iter().enumerate() {
        if !row.rect.contains(x, y) {
            continue;
        }
        return match row.kind {
            RowKind::Action | RowKind::Submenu => Hit::Item(index),
            RowKind::Separator => Hit::None,
            RowKind::Format => {
                let format = format_layout(row.rect);
                format
                    .hits
                    .iter()
                    .find(|hit| hit.rect.contains(x, y))
                    .map(|hit| Hit::Format(hit.id))
                    .unwrap_or(Hit::FormatPanel)
            }
        };
    }
    Hit::None
}

unsafe extern "system" fn wndproc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    let ptr = unsafe { GetWindowLongPtrW(hwnd, GWLP_USERDATA) } as *mut Session;
    if ptr.is_null() {
        return unsafe { DefWindowProcW(hwnd, msg, wp, lp) };
    }
    unsafe { (&mut *ptr).on_message(hwnd, msg, wp, lp) }
}

fn draw_menu(
    p: &mut Painter,
    items: &[MenuItem],
    layout: &Layout,
    selected: Option<usize>,
    hover_format: Option<FormatHitId>,
    colors: &MenuColors,
) {
    let menu = RectF {
        x: SHADOW,
        y: SHADOW,
        w: layout.width,
        h: layout.height,
    };
    // A soft shadow built from a few translucent rounded rectangles. The
    // window has a transparent margin for it, so nothing is clipped.
    for i in (1..=SHADOW_LAYERS).rev() {
        let spread = i as f32;
        let alpha =
            (colors.shadow.3 as u16 * (SHADOW_LAYERS - i + 1) as u16 / SHADOW_LAYERS as u16) as u8;
        p.round_rect(
            RectF {
                x: menu.x - spread + 1.0,
                y: menu.y - spread + 2.0,
                w: menu.w + spread * 2.0,
                h: menu.h + spread * 2.0,
            },
            RADIUS + spread,
            Rgba(colors.shadow.0, colors.shadow.1, colors.shadow.2, alpha),
        );
    }
    p.round_rect(menu, RADIUS, colors.bg);
    p.round_rect_stroke(menu, RADIUS, BORDER, colors.border);

    for (index, row) in layout.rows.iter().enumerate() {
        // Rows are laid out in menu space; the window adds a transparent
        // shadow margin around the menu, so drawing shifts by SHADOW.
        let row = &Row {
            kind: row.kind,
            rect: RectF {
                x: row.rect.x + SHADOW,
                y: row.rect.y + SHADOW,
                ..row.rect
            },
        };
        let item = &items[index];
        match item {
            MenuItem::Separator => {
                p.round_rect(
                    RectF {
                        x: row.rect.x + 6.0,
                        y: row.rect.y + 3.0,
                        w: row.rect.w - 12.0,
                        h: 1.0,
                    },
                    0.0,
                    colors.border,
                );
            }
            MenuItem::FormatPanel(panel) => {
                let format = format_layout(row.rect);
                draw_format_panel(p, &format, panel, hover_format, colors);
            }
            MenuItem::Action(action) => {
                let hovered = selected == Some(index);
                let fg = if !action.enabled {
                    colors.disabled
                } else if hovered {
                    colors.hover_text
                } else {
                    colors.text
                };
                if hovered {
                    p.round_rect(hover_background(row.rect), HOVER_RADIUS, colors.hover);
                }
                draw_item_icon(
                    p,
                    row.rect,
                    action.icon,
                    action.swatch,
                    action.checked,
                    fg,
                    colors,
                );
                draw_item_text(
                    p,
                    row.rect,
                    &action.label,
                    &action.gesture,
                    fg,
                    layout,
                    false,
                );
            }
            MenuItem::Submenu {
                label,
                icon,
                enabled,
                ..
            } => {
                let hovered = selected == Some(index);
                let fg = if !enabled {
                    colors.disabled
                } else if hovered {
                    colors.hover_text
                } else {
                    colors.text
                };
                if hovered {
                    p.round_rect(hover_background(row.rect), HOVER_RADIUS, colors.hover);
                }
                draw_item_icon(p, row.rect, *icon, None, false, fg, colors);
                draw_item_text(p, row.rect, label, "", fg, layout, true);
                let ax = row.rect.x + row.rect.w - PAD_X - 4.0;
                let ay = row.rect.y + row.rect.h / 2.0;
                p.fill_polygon(
                    &[
                        Vector2 { x: ax, y: ay - 4.0 },
                        Vector2 { x: ax, y: ay + 4.0 },
                        Vector2 { x: ax + 4.0, y: ay },
                    ],
                    fg,
                );
            }
        }
    }
}

fn draw_item_icon(
    p: &mut Painter,
    row: RectF,
    icon: Option<char>,
    swatch: Option<Rgba>,
    checked: bool,
    fg: Rgba,
    colors: &MenuColors,
) {
    if let Some(color) = swatch {
        let swatch_rect = RectF {
            x: row.x + 7.0,
            y: row.y + (row.h - 12.0) / 2.0,
            w: 12.0,
            h: 12.0,
        };
        p.round_rect(swatch_rect, 2.0, color);
        p.round_rect_stroke(swatch_rect, 2.0, 1.0, colors.border);
        if checked {
            p.icon(
                '\u{E73E}',
                RectF {
                    x: row.x + 20.0,
                    y: row.y,
                    w: 10.0,
                    h: row.h,
                },
                9.0,
                fg,
            );
        }
        return;
    }
    if checked {
        p.icon(
            '\u{E73E}',
            RectF {
                x: row.x,
                y: row.y,
                w: ICON_COL,
                h: row.h,
            },
            11.0,
            fg,
        );
        return;
    }
    if let Some(glyph) = icon {
        p.icon(
            glyph,
            RectF {
                x: row.x,
                y: row.y,
                w: ICON_COL,
                h: row.h,
            },
            14.0,
            fg,
        );
    }
}

fn draw_item_text(
    p: &mut Painter,
    row: RectF,
    label: &str,
    gesture: &str,
    fg: Rgba,
    layout: &Layout,
    submenu: bool,
) {
    let arrow_col = if submenu { ARROW_COL } else { 0.0 };
    let gesture_col = if layout.has_gesture {
        layout.gesture_w + GESTURE_PAD
    } else {
        0.0
    };
    let label_w = (row.w - ICON_COL - gesture_col - arrow_col - PAD_X).max(0.0);
    p.text(
        label,
        RectF {
            x: row.x + ICON_COL,
            y: row.y,
            w: label_w,
            h: row.h,
        },
        &TextStyle {
            size: FONT_SIZE,
            color: fg,
            ellipsis: true,
            ..TextStyle::default()
        },
    );
    if !gesture.is_empty() && layout.has_gesture {
        let right = row.x + row.w - arrow_col - PAD_X;
        p.text(
            gesture,
            RectF {
                x: right - layout.gesture_w,
                y: row.y,
                w: layout.gesture_w,
                h: row.h,
            },
            &TextStyle {
                size: GESTURE_SIZE,
                color: fg,
                align: Align::Right,
                ..TextStyle::default()
            },
        );
    }
}

fn draw_format_panel(
    p: &mut Painter,
    layout: &FormatLayout,
    panel: &FormatPanel,
    hover: Option<FormatHitId>,
    colors: &MenuColors,
) {
    let label_keys = [
        key::STICKY_FORMAT_SIZE,
        key::STICKY_FORMAT_STYLE,
        key::STICKY_FORMAT_PARAGRAPH,
        key::STICKY_FORMAT_INSERT,
        key::STICKY_MENU_COLOR,
    ];
    for (i, label_key) in label_keys.into_iter().enumerate() {
        p.text(
            i18n::text(label_key),
            layout.labels[i],
            &TextStyle {
                size: 12.0,
                color: colors.help,
                ..TextStyle::default()
            },
        );
        p.round_rect_stroke(layout.groups[i], RADIUS, 1.0, colors.border);
    }
    for hit in &layout.hits {
        let on = match hit.id {
            FormatHitId::Bold => panel.bold,
            FormatHitId::Italic => panel.italic,
            FormatHitId::Underline => panel.underline,
            FormatHitId::Strike => panel.strikethrough,
            FormatHitId::Bullets => panel.bullets,
            FormatHitId::Numbering => panel.numbering,
            FormatHitId::AlignLeft => panel.align_left,
            FormatHitId::AlignCenter => panel.align_center,
            FormatHitId::AlignRight => panel.align_right,
            FormatHitId::Color(index) => panel
                .colors
                .get(index)
                .is_some_and(|color| color.key.eq_ignore_ascii_case(&panel.color_key)),
            FormatHitId::FontMinus | FormatHitId::FontPlus => false,
            FormatHitId::InsertDate | FormatHitId::InsertTime => false,
        };
        let hovered = hover == Some(hit.id);
        // The colour swatches are plain buttons in the original: their
        // selected state is the ring, not a filled button behind them.
        if !matches!(hit.id, FormatHitId::Color(_)) && (on || hovered) {
            p.round_rect(
                hit.rect.inset(1.0),
                3.0,
                if on { colors.main } else { colors.border },
            );
        }
        let fg = if on { colors.hover_text } else { colors.text };
        draw_format_glyph(p, hit.id, hit.rect, fg, panel, colors);
    }
    p.text(
        &format_font_size(panel.font_size),
        layout.value,
        &TextStyle {
            size: 12.0,
            color: colors.text,
            align: Align::Center,
            ..TextStyle::default()
        },
    );
}

fn format_font_size(size: f64) -> String {
    let size = if size > 0.0 { size } else { 15.0 };
    let text = format!("{size:.1}");
    text.trim_end_matches('0').trim_end_matches('.').to_string()
}

fn draw_format_glyph(
    p: &mut Painter,
    id: FormatHitId,
    rect: RectF,
    fg: Rgba,
    panel: &FormatPanel,
    colors: &MenuColors,
) {
    let text = |p: &mut Painter, s: &str, weight: u16| {
        p.text(
            s,
            rect,
            &TextStyle {
                size: 13.0,
                weight,
                color: fg,
                align: Align::Center,
                ..TextStyle::default()
            },
        );
    };
    match id {
        FormatHitId::FontMinus => {
            let y = rect.y + rect.h / 2.0;
            p.round_rect(
                RectF {
                    x: rect.x + 9.0,
                    y: y - 1.0,
                    w: rect.w - 18.0,
                    h: 2.0,
                },
                1.0,
                fg,
            );
        }
        FormatHitId::FontPlus => {
            let cx = rect.x + rect.w / 2.0;
            let cy = rect.y + rect.h / 2.0;
            p.round_rect(
                RectF {
                    x: cx - 6.0,
                    y: cy - 1.0,
                    w: 12.0,
                    h: 2.0,
                },
                1.0,
                fg,
            );
            p.round_rect(
                RectF {
                    x: cx - 1.0,
                    y: cy - 6.0,
                    w: 2.0,
                    h: 12.0,
                },
                1.0,
                fg,
            );
        }
        FormatHitId::Bold => text(p, "B", 700),
        FormatHitId::Italic => text(p, "I", 400),
        FormatHitId::Underline => {
            text(p, "U", 400);
            p.round_rect(
                RectF {
                    x: rect.x + 9.0,
                    y: rect.y + rect.h - 7.0,
                    w: rect.w - 18.0,
                    h: 1.5,
                },
                0.0,
                fg,
            );
        }
        FormatHitId::Strike => {
            text(p, "S", 400);
            p.round_rect(
                RectF {
                    x: rect.x + 7.0,
                    y: rect.y + rect.h / 2.0 - 0.75,
                    w: rect.w - 14.0,
                    h: 1.5,
                },
                0.0,
                fg,
            );
        }
        FormatHitId::Bullets => draw_list_icon(p, rect, fg, false),
        FormatHitId::Numbering => draw_list_icon(p, rect, fg, true),
        FormatHitId::AlignLeft => draw_align_icon(p, rect, fg, Align::Left),
        FormatHitId::AlignCenter => draw_align_icon(p, rect, fg, Align::Center),
        FormatHitId::AlignRight => draw_align_icon(p, rect, fg, Align::Right),
        FormatHitId::InsertDate => p.icon('\u{E787}', rect, 14.0, fg),
        FormatHitId::InsertTime => p.icon('\u{E823}', rect, 14.0, fg),
        FormatHitId::Color(index) => {
            let Some(color) = panel.colors.get(index) else {
                return;
            };
            let selected = color.key.eq_ignore_ascii_case(&panel.color_key);
            let cx = rect.x + rect.w / 2.0;
            let cy = rect.y + rect.h / 2.0;
            p.circle(
                cx,
                cy,
                7.5,
                if selected { colors.main } else { colors.help },
            );
            p.circle(cx, cy, if selected { 6.5 } else { 7.0 }, color.color);
        }
    }
}

fn draw_list_icon(p: &mut Painter, rect: RectF, fg: Rgba, numbered: bool) {
    let left = rect.x + 7.0;
    let right = rect.x + rect.w - 7.0;
    for row in 0..3 {
        let y = rect.y + 7.0 + row as f32 * 6.0;
        if numbered {
            p.text(
                &format!("{}", row + 1),
                RectF {
                    x: left,
                    y: y - 4.0,
                    w: 6.0,
                    h: 8.0,
                },
                &TextStyle {
                    size: 7.0,
                    color: fg,
                    align: Align::Center,
                    ..TextStyle::default()
                },
            );
        } else {
            p.circle(left + 2.0, y, 1.4, fg);
        }
        p.round_rect(
            RectF {
                x: left + 8.0,
                y: y - 0.75,
                w: right - left - 8.0,
                h: 1.5,
            },
            0.75,
            fg,
        );
    }
}

fn draw_align_icon(p: &mut Painter, rect: RectF, fg: Rgba, align: Align) {
    let widths = [14.0, 10.0, 12.0];
    for (row, width) in widths.into_iter().enumerate() {
        let x = match align {
            Align::Left => rect.x + 7.0,
            Align::Center => rect.x + (rect.w - width) / 2.0,
            Align::Right => rect.x + rect.w - 7.0 - width,
        };
        let y = rect.y + 7.0 + row as f32 * 6.0;
        p.round_rect(
            RectF {
                x,
                y: y - 0.75,
                w: width,
                h: 1.5,
            },
            0.75,
            fg,
        );
    }
}

/// Shows the menu at the cursor and returns the chosen action id, or `None`
/// when it was dismissed. `live` is called for the actions that keep the
/// menu open (font size).
pub fn show(
    dev: &RenderDevice,
    theme: &Theme,
    owner: HWND,
    items: Vec<MenuItem>,
    live: impl FnMut(LiveAction),
) -> Option<String> {
    show_inner(dev, theme, owner, None, items, live)
}

/// [`show`] at a point other than the current cursor position.
pub fn show_at(
    dev: &RenderDevice,
    theme: &Theme,
    owner: HWND,
    at: POINT,
    items: Vec<MenuItem>,
    live: impl FnMut(LiveAction),
) -> Option<String> {
    show_inner(dev, theme, owner, Some(at), items, live)
}

fn show_inner(
    dev: &RenderDevice,
    theme: &Theme,
    owner: HWND,
    at: Option<POINT>,
    items: Vec<MenuItem>,
    mut live: impl FnMut(LiveAction),
) -> Option<String> {
    let at = match at {
        Some(at) => at,
        None => {
            let mut cursor = POINT::default();
            unsafe { GetCursorPos(&mut cursor) }.ok()?;
            cursor
        }
    };
    let _guard = OpenGuard::new()?;
    let mut session = Box::new(Session::new(dev, theme, owner, at, items)?);
    if !session.attach() {
        session.close();
        return None;
    }
    session.run(&mut live)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn action(id: &str, label: &str) -> MenuItem {
        MenuItem::Action(ActionItem {
            id: id.into(),
            label: label.into(),
            gesture: String::new(),
            icon: None,
            swatch: None,
            checked: false,
            enabled: true,
        })
    }

    fn ids(items: &[MenuItem]) -> Vec<String> {
        items
            .iter()
            .map(|item| match item {
                MenuItem::Action(a) => a.id.clone(),
                MenuItem::Separator => "|".into(),
                MenuItem::Submenu { id, .. } => id.clone(),
                MenuItem::FormatPanel(_) => "format".into(),
            })
            .collect()
    }

    fn note_items(minimized: bool, color: &str) -> Vec<MenuItem> {
        let color_items = palette::COLORS
            .iter()
            .enumerate()
            .map(|(index, c)| {
                MenuItem::Action(ActionItem {
                    id: note_color_id(index),
                    label: c.key.into(),
                    gesture: String::new(),
                    icon: None,
                    swatch: Some(c.background),
                    checked: c.key.eq_ignore_ascii_case(color),
                    enabled: true,
                })
            })
            .collect();
        vec![
            action(NOTE_NEW, "new"),
            action(NOTE_RENAME, "rename"),
            action(NOTE_COLLAPSE, if minimized { "expand" } else { "collapse" }),
            action(NOTE_HIDE, "hide"),
            MenuItem::Separator,
            action(NOTE_DELETE, "delete"),
            MenuItem::Separator,
            MenuItem::Submenu {
                id: "note.color".into(),
                label: "color".into(),
                icon: None,
                enabled: true,
                items: color_items,
            },
            MenuItem::Action(ActionItem {
                checked: true,
                ..match action(NOTE_TOPMOST, "topmost") {
                    MenuItem::Action(a) => a,
                    _ => unreachable!(),
                }
            }),
            MenuItem::Action(ActionItem {
                checked: true,
                ..match action(NOTE_KEEP_VISIBLE, "keep") {
                    MenuItem::Action(a) => a,
                    _ => unreachable!(),
                }
            }),
            MenuItem::Separator,
            MenuItem::Submenu {
                id: "note.format".into(),
                label: "format".into(),
                icon: None,
                enabled: true,
                items: vec![
                    MenuItem::Action(ActionItem {
                        enabled: !minimized,
                        ..match action(NOTE_FORMAT_BOLD, "bold") {
                            MenuItem::Action(a) => a,
                            _ => unreachable!(),
                        }
                    }),
                    MenuItem::Action(ActionItem {
                        enabled: !minimized,
                        ..match action(NOTE_FORMAT_ITALIC, "italic") {
                            MenuItem::Action(a) => a,
                            _ => unreachable!(),
                        }
                    }),
                    MenuItem::Action(ActionItem {
                        enabled: !minimized,
                        ..match action(NOTE_FORMAT_UNDERLINE, "underline") {
                            MenuItem::Action(a) => a,
                            _ => unreachable!(),
                        }
                    }),
                    MenuItem::Separator,
                    MenuItem::Action(ActionItem {
                        enabled: !minimized,
                        ..match action(NOTE_FORMAT_BULLETS, "bullets") {
                            MenuItem::Action(a) => a,
                            _ => unreachable!(),
                        }
                    }),
                ],
            },
        ]
    }

    #[test]
    fn menu_colors_follow_the_theme_palette() {
        use crate::config::Config;

        let cfg = Config::default();
        let glass = MenuColors::for_theme(&cfg.themes["glass"]);
        assert_eq!(glass.bg, Rgba(0x0E, 0x0E, 0x0F, 0xFF));

        let light = MenuColors::for_theme(&cfg.themes["light"]);
        assert_eq!(light.bg, Rgba(0xEE, 0xEE, 0xEE, 0xFF));
        assert_eq!(light.hover, Rgba(0x0F, 0x71, 0xC4, 0xFF));
        assert_eq!(light.main, Rgba(0x0F, 0x71, 0xC4, 0xFF));

        let ocean = MenuColors::for_theme(&cfg.themes["ocean"]);
        assert_eq!(ocean.hover, cfg.themes["ocean"].accent);

        // Shadow strength is half the original alpha on both kinds.
        assert_eq!(light.shadow, Rgba(0x00, 0x00, 0x00, 0x14));
        let graphite = MenuColors::for_theme(&cfg.themes["graphite"]);
        assert_eq!(graphite.shadow, Rgba(0x00, 0x00, 0x00, 0x20));
    }

    #[test]
    fn every_builtin_menu_has_readable_text_and_hover_ink() {
        use crate::config::{Config, contrast_ratio};
        use crate::settings::palette::MIN_CONTRAST;

        let cfg = Config::default();
        for name in cfg.theme_names() {
            let theme = &cfg.themes[name];
            let colors = MenuColors::for_theme(theme);
            let palette = Palette::from_theme(theme);
            assert_eq!(colors.bg, palette.bg, "{name}");
            assert_eq!(colors.text, theme.text, "{name}");
            assert_eq!(colors.help, palette.subtext, "{name}");
            assert_eq!(colors.disabled, palette.subtext, "{name}");
            assert_eq!(colors.hover, palette.accent, "{name}");
            assert_eq!(colors.hover_text, theme.on_accent(), "{name}");
            assert_eq!(colors.main, palette.accent, "{name}");
            assert!(
                contrast_ratio(colors.text, colors.bg) >= MIN_CONTRAST,
                "{name}: text {:?} on {:?}",
                colors.text,
                colors.bg
            );
            assert!(
                contrast_ratio(colors.hover_text, colors.hover) >= MIN_CONTRAST,
                "{name}: hover text {:?} on {:?}",
                colors.hover_text,
                colors.hover
            );
        }
    }

    #[test]
    fn hover_background_is_a_rounded_pill_inside_the_row() {
        let row = RectF {
            x: 10.0,
            y: 20.0,
            w: 200.0,
            h: ITEM_H,
        };
        let pill = hover_background(row);
        assert_eq!(pill.x, 14.0);
        assert_eq!(pill.w, 192.0);
        assert_eq!(pill.y, row.y);
        assert_eq!(pill.h, row.h);
        assert_eq!(HOVER_RADIUS, 6.0);
    }

    #[test]
    fn note_menu_keeps_the_original_order() {
        let items = note_items(false, "Blue");
        assert_eq!(
            ids(&items),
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
                "|",
                "note.format",
            ]
        );
        let MenuItem::Submenu { items: colors, .. } = &items[7] else {
            panic!("colour submenu")
        };
        assert_eq!(colors.len(), palette::COLORS.len());
        assert!(matches!(&colors[1], MenuItem::Action(a) if a.checked && a.swatch.is_some()));
        let MenuItem::Submenu { items: format, .. } = &items[11] else {
            panic!("format submenu")
        };
        assert_eq!(
            ids(format),
            [
                NOTE_FORMAT_BOLD,
                NOTE_FORMAT_ITALIC,
                NOTE_FORMAT_UNDERLINE,
                "|",
                NOTE_FORMAT_BULLETS
            ]
        );
    }

    #[test]
    fn minimized_notes_disable_every_format_item() {
        let items = note_items(true, "Blue");
        let MenuItem::Submenu { items: format, .. } = &items[11] else {
            panic!("format submenu")
        };
        assert!(format.iter().all(|item| match item {
            MenuItem::Action(a) => !a.enabled,
            MenuItem::Separator => true,
            _ => false,
        }));
        assert!(
            matches!(&items[2], MenuItem::Action(a) if a.id == NOTE_COLLAPSE && a.label == "expand")
        );
        assert!(note_items(false, "Blue").iter().any(|item| matches!(item, MenuItem::Submenu { items, .. } if items.iter().all(|i| match i { MenuItem::Action(a) => a.enabled, _ => true }))));
    }

    #[test]
    fn body_menu_order_matches_the_original_richtextbox_menu() {
        let panel = FormatPanel {
            font_size: 15.0,
            bold: false,
            italic: false,
            underline: false,
            strikethrough: false,
            bullets: false,
            numbering: false,
            align_left: true,
            align_center: false,
            align_right: false,
            color_key: "Yellow".into(),
            colors: Vec::new(),
        };
        let items = vec![
            MenuItem::FormatPanel(panel),
            MenuItem::Separator,
            action(BODY_UNDO, "undo"),
            MenuItem::Separator,
            action(BODY_CUT, "cut"),
            action(BODY_COPY, "copy"),
            action(BODY_PASTE, "paste"),
            action(BODY_PASTE_PLAIN, "plain"),
            action(BODY_DELETE, "delete"),
            MenuItem::Separator,
            action(BODY_SELECT_ALL, "all"),
            MenuItem::Separator,
            action(BODY_CLEAR_FORMAT, "clear"),
        ];
        assert_eq!(
            ids(&items),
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
    }

    #[test]
    fn body_enablement_follows_selection_undo_and_clipboard() {
        let none = body_enabled(false, false, false);
        assert!(!none.undo && !none.cut && !none.copy && !none.paste && !none.paste_plain);
        assert!(!none.delete && !none.clear_format && none.select_all);
        let selected = body_enabled(true, true, true);
        assert!(
            selected.undo
                && selected.cut
                && selected.copy
                && selected.paste
                && selected.paste_plain
        );
        assert!(selected.delete && selected.clear_format && selected.select_all);
        let clipboard = body_enabled(false, false, true);
        assert!(clipboard.paste && clipboard.paste_plain);
        assert!(!clipboard.cut && !clipboard.delete);
    }

    #[test]
    fn width_fits_the_measured_text_without_fixed_excess() {
        assert_eq!(
            level_width(100.0, 0.0, false, 0.0),
            2.0 + ICON_COL + 100.0 + PAD_X
        );
        assert_eq!(
            level_width(100.0, 50.0, true, 0.0),
            2.0 + ICON_COL + 100.0 + 50.0 + GESTURE_PAD + PAD_X
        );
        assert_eq!(level_width(10.0, 0.0, false, FP_WIDTH), FP_WIDTH + 2.0);
        assert_eq!(
            level_width(10.2, 0.0, false, 0.0),
            2.0 + ICON_COL + 11.0 + PAD_X
        );
    }

    #[test]
    fn format_panel_has_all_rows_and_buttons() {
        let layout = format_layout(RectF {
            x: 1.0,
            y: 4.0,
            w: FP_WIDTH,
            h: FP_HEIGHT,
        });
        assert_eq!(layout.labels.len(), 5);
        assert_eq!(layout.groups[0].w, 100.0);
        assert_eq!(layout.groups[2].w, 152.0);
        assert_eq!(layout.hits.len(), 2 + 4 + 5 + 2 + palette::COLORS.len());
        assert!(
            layout
                .hits
                .iter()
                .any(|hit| hit.id == FormatHitId::FontMinus)
        );
        assert!(
            layout
                .hits
                .iter()
                .any(|hit| hit.id == FormatHitId::FontPlus)
        );
        assert!(
            layout
                .hits
                .iter()
                .any(|hit| hit.id == FormatHitId::Color(5))
        );
        assert_eq!(FormatHitId::FontMinus.action(), None);
        assert_eq!(FormatHitId::Bold.action().as_deref(), Some(FMT_BOLD));
        assert_eq!(
            FormatHitId::Color(2).action().as_deref(),
            Some("fmt.color.2")
        );
        assert_eq!(fmt_color_index("fmt.color.2"), Some(2));
        assert_eq!(note_color_index(&note_color_id(4)), Some(4));
    }

    #[test]
    fn format_button_tips_translate() {
        let ids = [
            FormatHitId::FontMinus,
            FormatHitId::FontPlus,
            FormatHitId::Bold,
            FormatHitId::Italic,
            FormatHitId::Underline,
            FormatHitId::Strike,
            FormatHitId::Bullets,
            FormatHitId::Numbering,
            FormatHitId::AlignLeft,
            FormatHitId::AlignCenter,
            FormatHitId::AlignRight,
            FormatHitId::InsertDate,
            FormatHitId::InsertTime,
        ];
        for id in ids {
            let tip_key = format_tip_key(id).expect("icon button");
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
        assert!(format_tip_key(FormatHitId::Color(0)).is_none());
    }

    #[test]
    fn placement_flips_at_the_edges_and_stays_in_the_work_area() {
        let work = RectI {
            left: 0,
            top: 0,
            right: 800,
            bottom: 600,
        };
        assert_eq!(
            place_root(POINT { x: 100, y: 100 }, (200, 200), work),
            (100, 100)
        );
        assert_eq!(
            place_root(POINT { x: 700, y: 500 }, (200, 200), work),
            (500, 300)
        );
        assert_eq!(
            place_root(POINT { x: 790, y: 590 }, (200, 200), work),
            (590, 390)
        );
        assert_eq!(
            place_root(POINT { x: 10, y: 10 }, (1000, 700), work),
            (0, 0)
        );
    }

    #[test]
    fn font_size_text_matches_the_original_format() {
        assert_eq!(format_font_size(15.0), "15");
        assert_eq!(format_font_size(14.5), "14.5");
        assert_eq!(format_font_size(0.0), "15");
    }
}

// Kept here so the desktop can build the enablement snapshot without
// duplicating the original's rules.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct BodyEnabled {
    pub undo: bool,
    pub cut: bool,
    pub copy: bool,
    pub paste: bool,
    pub paste_plain: bool,
    pub delete: bool,
    pub select_all: bool,
    pub clear_format: bool,
}

pub fn body_enabled(has_selection: bool, can_undo: bool, clipboard_has_text: bool) -> BodyEnabled {
    BodyEnabled {
        undo: can_undo,
        cut: has_selection,
        copy: has_selection,
        paste: clipboard_has_text,
        paste_plain: clipboard_has_text,
        delete: has_selection,
        select_all: true,
        clear_format: has_selection,
    }
}
