//! Sticky notes pinned to the desktop as small always-on-top windows.
//!
//! Each window is a composition visual with a solid paper colour. Its
//! non-client area is the header: dragging it moves the note, the edges
//! resize it, and `WM_EXITSIZEMOVE` writes the geometry back to the first
//! generation's `StickyNoteSetting.yaml`. Messages go to the island's
//! window, so the manager is never borrowed from inside a window procedure.

use std::collections::HashMap;
use std::sync::Once;

use windows::Foundation::Numerics::Vector2;
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows::Win32::Graphics::Gdi::{ClientToScreen, MONITOR_DEFAULTTONEAREST, MonitorFromPoint};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::HiDpi::GetDpiForWindow;
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, GWLP_USERDATA, GetClientRect, GetWindowLongPtrW,
    GetWindowRect, HTBOTTOM, HTBOTTOMLEFT, HTBOTTOMRIGHT, HTCAPTION, HTCLIENT, HTLEFT, HTRIGHT,
    HTTOP, HTTOPLEFT, HTTOPRIGHT, HWND_NOTOPMOST, HWND_TOPMOST, IDC_ARROW, LWA_ALPHA,
    LoadCursorW, MINMAXINFO, PostMessageW, RegisterClassExW, SWP_NOACTIVATE, SWP_NOMOVE,
    SWP_NOSIZE, SWP_SHOWWINDOW, SetLayeredWindowAttributes, SetWindowLongPtrW, SetWindowPos,
    ShowWindow, SW_SHOWNOACTIVATE, WM_CLOSE, WM_DPICHANGED, WM_EXITSIZEMOVE,
    WM_GETMINMAXINFO, WM_LBUTTONUP, WM_NCHITTEST, WM_NCCALCSIZE, WM_RBUTTONUP, WM_NCRBUTTONUP,
    WM_SIZE, WNDCLASSEXW, WS_EX_LAYERED, WS_EX_NOREDIRECTIONBITMAP, WS_EX_TOOLWINDOW,
    WS_EX_TOPMOST, WS_POPUP, WS_THICKFRAME, SIZE_MINIMIZED,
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

/// What a note window tells the island's window.
#[repr(usize)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WindowMsg {
    Geometry = 1,
    Redraw = 2,
    Hide = 3,
    CycleColor = 4,
}

impl WindowMsg {
    fn from_raw(raw: usize) -> Option<WindowMsg> {
        match raw {
            1 => Some(WindowMsg::Geometry),
            2 => Some(WindowMsg::Redraw),
            3 => Some(WindowMsg::Hide),
            4 => Some(WindowMsg::CycleColor),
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

fn post(hwnd: HWND, msg: WindowMsg) {
    let island = HWND(unsafe { GetWindowLongPtrW(hwnd, GWLP_USERDATA) } as *mut _);
    if !island.0.is_null() {
        unsafe {
            let _ = PostMessageW(Some(island), WM_APP_STICKY, WPARAM(msg as usize), LPARAM(hwnd.0 as isize));
        }
    }
}

fn scale_of(hwnd: HWND) -> f32 {
    unsafe { GetDpiForWindow(hwnd).max(96) as f32 / 96.0 }
}

/// DIP rectangle of the header's colour and close buttons.
fn buttons(w: f32) -> (RectF, RectF) {
    let close = RectF { x: w - PAD - BUTTON, y: (HEADER_H - BUTTON) / 2.0, w: BUTTON, h: BUTTON };
    let color = RectF { x: close.x - BUTTON - 2.0, ..close };
    (color, close)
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
                        let (color, close) = buttons(w);
                        if y < HEADER_H && !color.contains(x, y) && !close.contains(x, y) {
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
                    (*info).ptMinTrackSize.x = (MIN_WIDTH as f32 * s).round() as i32;
                    (*info).ptMinTrackSize.y = (MIN_HEIGHT as f32 * s).round() as i32;
                }
                LRESULT(0)
            }
            WM_LBUTTONUP => {
                let (w, _) = client_size(hwnd);
                let (color, close) = buttons(w);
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
                DefWindowProcW(hwnd, msg, wp, lp)
            }
            WM_RBUTTONUP | WM_NCRBUTTONUP => {
                post(hwnd, WindowMsg::CycleColor);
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
                store.set_note_geometry(&id, left, top, width, height);
                let _ = store.save();
                if let Some(window) = self.windows.get_mut(&id) {
                    window.refresh();
                }
            }
            WindowMsg::Hide => {
                store.set_note_visible(&id, false);
                if let Some(note) = store.note_mut(&id) {
                    note.keep_visible_when_folded = false;
                }
                let _ = store.save();
                self.windows.remove(&id);
            }
            WindowMsg::CycleColor => {
                let next = store.note(&id).map(|note| palette::next(&note.color_key).to_string());
                if let Some(next) = next {
                    store.set_note_color(&id, &next);
                    let _ = store.save();
                    self.sync(store, &id);
                }
            }
        }
    }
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
}

impl StickyWindow {
    fn new(dev: &RenderDevice, theme: &Theme, island: HWND, note: &StickyNote) -> Result<Self> {
        register_class();
        let scale = monitor_scale_for_note(note);
        let size = (note.width.max(MIN_WIDTH) as f32, note.height.max(MIN_HEIGHT) as f32);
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
        let mut window = StickyWindow {
            hwnd,
            visual,
            dev: dev.clone(),
            text: TextCache::default(),
            theme: theme.clone(),
            note: note.clone(),
            scale,
            size,
        };
        unsafe {
            SetWindowLongPtrW(hwnd, GWLP_USERDATA, island.0 as isize);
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
        let resized = (self.note.width - note.width).abs() > 0.5 || (self.note.height - note.height).abs() > 0.5;
        self.note = note.clone();
        self.size = (note.width.max(MIN_WIDTH) as f32, note.height.max(MIN_HEIGHT) as f32);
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
        self.size = (w, h);
        let _ = self.apply_visual(false);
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
        let font_size = if note.font_size > 0.0 { note.font_size as f32 } else { 15.0 };
        draw_on(self.visual.content_surface(), &self.dev.dwrite, &self.text, &theme, self.scale, |p| {
            draw_note(p, w, h, &note, color.header, font_size);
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

fn draw_note(p: &mut Painter, w: f32, h: f32, note: &StickyNote, header: Rgba, font_size: f32) {
    let paper = palette::get(&note.color_key).background;
    p.round_rect(RectF { x: 0.0, y: 0.0, w, h }, RADIUS, paper);
    p.round_rect(RectF { x: 0.0, y: 0.0, w, h: HEADER_H }, RADIUS, header);
    // Square off the lower corners of the header strip.
    p.round_rect(RectF { x: 0.0, y: HEADER_H - RADIUS, w, h: RADIUS }, 0.0, header);

    let (color, close) = buttons(w);
    p.circle(color.x + color.w / 2.0, color.y + color.h / 2.0, 7.0, ink_soft());
    p.circle(color.x + color.w / 2.0, color.y + color.h / 2.0, 5.0, paper);
    p.icon('\u{E711}', close, 12.0, ink());

    let title = if note.title.trim().is_empty() { " " } else { note.title.as_str() };
    p.text(
        title,
        RectF { x: PAD + 2.0, y: 0.0, w: (color.x - PAD - 8.0).max(0.0), h: HEADER_H },
        &TextStyle { size: 12.5, weight: 600, color: ink(), ..TextStyle::default() },
    );

    let body = RectF {
        x: PAD + 3.0,
        y: HEADER_H + 8.0,
        w: (w - 2.0 * (PAD + 3.0)).max(0.0),
        h: (h - HEADER_H - 14.0).max(0.0),
    };
    if !note.plain_text.is_empty() {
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