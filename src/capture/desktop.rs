//! Captured pictures pinned to the desktop.
//!
//! Each pin is a small always-on-top window with a slim bar: drag it, resize
//! it, copy it, change its opacity, or close it again. "Compare" lays all
//! active pins out in a grid so two or more captures can be judged side by
//! side. Geometry and state go back to the first generation's
//! `CaptureSetting.yaml`.

use std::collections::HashMap;
use std::sync::Once;

use windows::Foundation::Numerics::Vector2;
use windows::Win32::Foundation::{COLORREF, HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows::Win32::Graphics::Gdi::{
    ClientToScreen, GetMonitorInfoW, MONITOR_DEFAULTTONEAREST, MONITORINFO, MonitorFromPoint,
    MonitorFromWindow,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::HiDpi::GetDpiForWindow;
use windows::Win32::UI::WindowsAndMessaging::{
    AppendMenuW, CreatePopupMenu, CreateWindowExW, DefWindowProcW, DestroyMenu, DestroyWindow,
    GetClientRect, GetCursorPos, GetWindowLongPtrW, GetWindowRect, GWLP_USERDATA,
    HTBOTTOM, HTBOTTOMLEFT, HTBOTTOMRIGHT, HTCAPTION, HTCLIENT, HTLEFT, HTRIGHT, HTTOP,
    HTTOPLEFT, HTTOPRIGHT, HWND_NOTOPMOST, HWND_TOPMOST, IDC_ARROW, LWA_ALPHA, LoadCursorW,
    MB_ICONQUESTION, MB_YESNO, MF_STRING, MINMAXINFO, PostMessageW, RegisterClassExW,
    SW_SHOWNOACTIVATE, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE, SWP_SHOWWINDOW, SetForegroundWindow,
    SetLayeredWindowAttributes, SetWindowLongPtrW, SetWindowPos, ShowWindow, TPM_RETURNCMD,
    TPM_RIGHTBUTTON, TrackPopupMenu, WM_CLOSE, WM_DPICHANGED, WM_EXITSIZEMOVE, WM_GETMINMAXINFO,
    WM_LBUTTONDOWN, WM_LBUTTONUP, WM_MOUSEMOVE, WM_NCHITTEST, WM_NCCALCSIZE, WM_NCRBUTTONUP,
    WM_RBUTTONUP, WM_SIZE, WNDCLASSEXW, WS_EX_LAYERED, WS_EX_NOREDIRECTIONBITMAP, WS_EX_TOOLWINDOW,
    WS_EX_TOPMOST, WS_POPUP, WS_THICKFRAME,
};
use windows::core::{PCWSTR, w};

use super::data::CaptureItem;
use super::ink;
use super::{CaptureStatus, CaptureStore};
use crate::config::{Backdrop, Rgba, Theme};
use crate::events::{EventSender, WM_APP_CAPTURE};
use crate::layout::{RectF, RectI};
use crate::log;
use crate::render::device::RenderDevice;
use crate::render::island::IslandVisual;
use crate::ui::painter::{Painter, TextCache, TextStyle, draw_on};

const CLASS: PCWSTR = w!("ScrollPocket2CapturePin");
const BAR_H: f32 = 30.0;
const BAR_Y: f32 = 6.0;
const BUTTON: f32 = 24.0;
const PAD: f32 = 8.0;
const EDGE: f32 = 6.0;
const MIN_W: f32 = 96.0;
const MIN_H: f32 = 72.0;

#[repr(usize)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WindowMsg {
    Geometry = 1,
    Redraw = 2,
    Archive = 3,
    Copy = 4,
    Topmost = 5,
    Opacity = 6,
    Compare = 7,
    Menu = 8,
    Pen = 9,
}

impl WindowMsg {
    fn from_raw(raw: usize) -> Option<WindowMsg> {
        match raw {
            1 => Some(WindowMsg::Geometry),
            2 => Some(WindowMsg::Redraw),
            3 => Some(WindowMsg::Archive),
            4 => Some(WindowMsg::Copy),
            5 => Some(WindowMsg::Topmost),
            6 => Some(WindowMsg::Opacity),
            7 => Some(WindowMsg::Compare),
            8 => Some(WindowMsg::Menu),
            9 => Some(WindowMsg::Pen),
            _ => None,
        }
    }

    fn command(self) -> u16 {
        self as u16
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
            let _ = PostMessageW(Some(island), WM_APP_CAPTURE, WPARAM(msg as usize), LPARAM(hwnd.0 as isize));
        }
    }
}

fn scale_of(hwnd: HWND) -> f32 {
    unsafe { GetDpiForWindow(hwnd).max(96) as f32 / 96.0 }
}

/// The bar's buttons, right to left, in DIPs.
fn buttons(w: f32) -> Vec<(WindowMsg, RectF)> {
    let mut x = w - PAD - BUTTON;
    let mut out = Vec::new();
    for msg in [
        WindowMsg::Archive,
        WindowMsg::Opacity,
        WindowMsg::Topmost,
        WindowMsg::Copy,
        WindowMsg::Compare,
        WindowMsg::Pen,
    ] {
        out.push((msg, RectF { x, y: BAR_Y + (BAR_H - BUTTON) / 2.0, w: BUTTON, h: BUTTON }));
        x -= BUTTON + 2.0;
    }
    out
}

fn button_at(w: f32, x: f32, y: f32) -> Option<WindowMsg> {
    buttons(w).into_iter().find(|(_, r)| r.contains(x, y)).map(|(msg, _)| msg)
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
                let (left, right) = (x < EDGE, x >= w - EDGE);
                let (top, bottom) = (y < EDGE, y >= h - EDGE);
                let hit = match (left, right, top, bottom) {
                    (true, _, true, _) => HTTOPLEFT,
                    (_, true, true, _) => HTTOPRIGHT,
                    (true, _, _, true) => HTBOTTOMLEFT,
                    (_, true, _, true) => HTBOTTOMRIGHT,
                    (true, _, _, _) => HTLEFT,
                    (_, true, _, _) => HTRIGHT,
                    (_, _, true, _) => HTTOP,
                    (_, _, _, true) => HTBOTTOM,
                    _ if y < BAR_Y + BAR_H && button_at(w, x, y).is_some() => HTCLIENT,
                    _ if ink::is_on(hwnd) && y >= BAR_Y + BAR_H => HTCLIENT,
                    _ => HTCAPTION,
                };
                LRESULT(hit as isize)
            }
            WM_GETMINMAXINFO => {
                let info = lp.0 as *mut MINMAXINFO;
                if !info.is_null() {
                    let s = scale_of(hwnd);
                    (*info).ptMinTrackSize.x = (MIN_W * s).round() as i32;
                    (*info).ptMinTrackSize.y = (MIN_H * s).round() as i32;
                }
                LRESULT(0)
            }
            WM_LBUTTONDOWN => {
                let s = scale_of(hwnd);
                let x = ((lp.0 & 0xFFFF) as i16) as f32 / s;
                let y = ((lp.0 >> 16) & 0xFFFF) as i16 as f32 / s;
                if ink::is_on(hwnd) && y >= BAR_Y + BAR_H {
                    if let Some(at) = ink::point_at(hwnd, x, y) {
                        ink::start(hwnd, at);
                        let _ = windows::Win32::UI::Input::KeyboardAndMouse::SetCapture(hwnd);
                        post(hwnd, WindowMsg::Redraw);
                    }
                    return LRESULT(0);
                }
                DefWindowProcW(hwnd, msg, wp, lp)
            }
            WM_MOUSEMOVE => {
                if ink::drawing(hwnd) {
                    let s = scale_of(hwnd);
                    let x = ((lp.0 & 0xFFFF) as i16) as f32 / s;
                    let y = ((lp.0 >> 16) & 0xFFFF) as i16 as f32 / s;
                    if let Some(at) = ink::point_at(hwnd, x, y) {
                        ink::push(hwnd, at);
                        post(hwnd, WindowMsg::Redraw);
                    }
                    return LRESULT(0);
                }
                DefWindowProcW(hwnd, msg, wp, lp)
            }
            WM_LBUTTONUP => {
                if ink::drawing(hwnd) {
                    ink::end(hwnd);
                    let _ = windows::Win32::UI::Input::KeyboardAndMouse::ReleaseCapture();
                    post(hwnd, WindowMsg::Redraw);
                    return LRESULT(0);
                }
                let s = scale_of(hwnd);
                let x = ((lp.0 & 0xFFFF) as i16) as f32 / s;
                let y = ((lp.0 >> 16) & 0xFFFF) as i16 as f32 / s;
                let (w, _) = client_size(hwnd);
                if let Some(msg) = button_at(w, x, y) {
                    post(hwnd, msg);
                    return LRESULT(0);
                }
                DefWindowProcW(hwnd, msg, wp, lp)
            }
            WM_RBUTTONUP | WM_NCRBUTTONUP => {
                post(hwnd, WindowMsg::Menu);
                LRESULT(0)
            }
            WM_SIZE => {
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
                post(hwnd, WindowMsg::Archive);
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
    tx: EventSender,
    windows: HashMap<String, PinWindow>,
}

impl Desktop {
    pub fn new(dev: RenderDevice, theme: Theme, island: HWND, tx: EventSender) -> Desktop {
        Desktop { dev, theme, island, tx, windows: HashMap::new() }
    }

    pub fn set_theme(&mut self, theme: &Theme) {
        self.theme = theme.clone();
        for window in self.windows.values_mut() {
            window.theme = theme.clone();
            let _ = window.draw();
        }
    }

    /// Pins that were showing when the app ended.
    pub fn restore(&mut self, store: &CaptureStore) {
        let ids: Vec<String> = store
            .items()
            .into_iter()
            .filter(|item| item.status() == CaptureStatus::Active)
            .map(|item| item.id().to_string())
            .collect();
        for id in ids {
            self.open(store, &id);
        }
    }

    pub fn open(&mut self, store: &CaptureStore, id: &str) {
        let Some(item) = store.item(id) else {
            return;
        };
        if let Some(window) = self.windows.get_mut(id) {
            window.update_item(item);
            return;
        }
        match PinWindow::new(&self.dev, &self.theme, self.island, item) {
            Ok(window) => {
                self.windows.insert(id.to_string(), window);
            }
            Err(e) => log::debug(&format!("capture pin failed: {e}")),
        }
    }

    pub fn close(&mut self, id: &str) {
        self.windows.remove(id);
    }

    pub fn sync(&mut self, store: &CaptureStore, id: &str) {
        if let (Some(window), Some(item)) = (self.windows.get_mut(id), store.item(id)) {
            window.update_item(item);
        }
    }

    pub(crate) fn id_for(&self, hwnd: HWND) -> Option<String> {
        self.windows
            .iter()
            .find(|(_, window)| window.hwnd == hwnd)
            .map(|(id, _)| id.clone())
    }

    pub fn bring_all(&mut self, store: &CaptureStore) {
        let ids: Vec<String> = store
            .items()
            .into_iter()
            .filter(|item| item.status() == CaptureStatus::Active)
            .map(|item| item.id().to_string())
            .collect();
        for id in &ids {
            self.open(store, id);
        }
        for window in self.windows.values() {
            let top = if window.item.is_topmost() { HWND_TOPMOST } else { HWND_NOTOPMOST };
            unsafe {
                let _ = ShowWindow(window.hwnd, SW_SHOWNOACTIVATE);
                let _ = SetWindowPos(window.hwnd, Some(top), 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_SHOWWINDOW);
            }
        }
    }

    /// Active pins in a grid on the island's monitor; false when fewer than
    /// two captures are pinned.
    pub fn compare(&mut self, store: &mut CaptureStore) -> bool {
        let ids: Vec<String> = store
            .items()
            .into_iter()
            .filter(|item| item.status() == CaptureStatus::Active)
            .map(|item| item.id().to_string())
            .collect();
        if ids.len() < 2 {
            return false;
        }
        let (work, scale) = self.work_area();
        let count = ids.len();
        let cols = (count as f32).sqrt().ceil() as usize;
        let rows = count.div_ceil(cols);
        let cell_w = (work.right - work.left) as f32 / scale / cols as f32;
        let cell_h = (work.bottom - work.top) as f32 / scale / rows as f32;
        let origin_x = work.left as f32 / scale;
        let origin_y = work.top as f32 / scale;
        for (index, id) in ids.iter().enumerate() {
            let (col, row) = (index % cols, index / cols);
            let max_w = (cell_w - 12.0).max(MIN_W);
            let max_h = (cell_h - 12.0).max(MIN_H);
            {
                let Some(item) = store.item_mut(id) else {
                    continue;
                };
                let (pw, ph) = (item.pixel_width().max(1) as f32, item.pixel_height().max(1) as f32);
                let fit = (max_w / pw).min(max_h / ph).min(1.0);
                let (w, h) = ((pw * fit).max(MIN_W), (ph * fit).max(MIN_H));
                let x = origin_x + col as f32 * cell_w + (cell_w - w) / 2.0;
                let y = origin_y + row as f32 * cell_h + (cell_h - h) / 2.0;
                item.set_geometry(x as f64, y as f64, w as f64, h as f64);
                item.touch();
            }
            self.open(store, id);
        }
        let _ = store.save();
        self.bring_all(store);
        true
    }

    fn work_area(&self) -> (RectI, f32) {
        unsafe {
            let monitor = MonitorFromWindow(self.island, MONITOR_DEFAULTTONEAREST);
            let mut info = MONITORINFO {
                cbSize: size_of::<MONITORINFO>() as u32,
                ..Default::default()
            };
            if GetMonitorInfoW(monitor, &mut info).as_bool() {
                let scale = crate::monitors::info_for(monitor).map(|m| m.scale).unwrap_or(1.0).max(0.5);
                let r = info.rcWork;
                return (RectI { left: r.left, top: r.top, right: r.right, bottom: r.bottom }, scale);
            }
        }
        (
            RectI { left: 0, top: 0, right: 1920, bottom: 1040 },
            1.0,
        )
    }

    pub fn on_message(&mut self, store: &mut CaptureStore, raw: usize, hwnd: isize) {
        let Some(msg) = WindowMsg::from_raw(raw) else {
            return;
        };
        let hwnd = HWND(hwnd as *mut _);
        let Some(id) = self.id_for(hwnd) else {
            return;
        };
        match msg {
            WindowMsg::Geometry => {
                self.save_geometry(store, &id, hwnd);
                let _ = store.save();
            }
            WindowMsg::Redraw => {
                if let Some(window) = self.windows.get_mut(&id) {
                    window.refresh();
                }
            }
            WindowMsg::Archive => {
                self.bake_ink(store, &id);
                if let Some(item) = store.item_mut(&id) {
                    item.set_status(CaptureStatus::Archived);
                    item.touch();
                    let _ = store.save();
                }
                self.windows.remove(&id);
            }
            WindowMsg::Copy => {
                if let Some(item) = store.item(&id) {
                    let _ = super::copy_item_data(self.island, item);
                }
            }
            WindowMsg::Topmost => {
                if let Some(item) = store.item_mut(&id) {
                    let topmost = !item.is_topmost();
                    item.set_topmost(topmost);
                    item.touch();
                    let _ = store.save();
                }
                self.sync(store, &id);
            }
            WindowMsg::Opacity => {
                if let Some(item) = store.item_mut(&id) {
                    item.set_opacity(if item.opacity() < 0.95 { 1.0 } else { 0.65 });
                    item.touch();
                    let _ = store.save();
                }
                self.sync(store, &id);
            }
            WindowMsg::Compare => {
                self.compare(store);
            }
            WindowMsg::Pen => self.toggle_pen(store, &id),
            WindowMsg::Menu => {}
        }
    }
    fn toggle_pen(&mut self, store: &mut CaptureStore, id: &str) {
        let Some(window) = self.windows.get(id) else {
            return;
        };
        let hwnd = window.hwnd;
        let on = !ink::is_on(hwnd);
        ink::set_on(hwnd, on);
        if !on {
            self.bake_ink(store, id);
        }
        if let Some(window) = self.windows.get_mut(id) {
            let _ = window.draw();
        }
    }

    /// Writes the strokes into the capture's PNG (and its thumbnail), as
    /// the first generation did when the pen was put down.
    pub(crate) fn bake_ink(&mut self, store: &mut CaptureStore, id: &str) {
        let Some(window) = self.windows.get(id) else {
            return;
        };
        let hwnd = window.hwnd;
        ink::end(hwnd);
        let strokes = ink::committed(hwnd);
        if strokes.is_empty() {
            ink::clear(hwnd);
            return;
        }
        let Some(item) = store.item(id).cloned() else {
            return;
        };
        let view = window.image_rect();
        if view.w < 1.0 || view.h < 1.0 {
            return;
        }
        let path = super::item_image(&item);
        let Ok(bytes) = std::fs::read(&path) else {
            return;
        };
        let Ok((w, h, mut pixels)) = crate::render::image::decode_pixels(&bytes, u32::MAX) else {
            return;
        };
        let stroke_width = (3.0 * w as f32 / view.w).clamp(1.0, 96.0);
        ink::rasterize(&mut pixels, w, h, &strokes, stroke_width, [0, 0, 255, 255]);
        let Some(png) = super::encode_png(w, h, &pixels) else {
            return;
        };
        if crate::kept::write(&path, png.clone()).is_err() {
            return;
        }
        let thumb = super::item_thumbnail(&item);
        if !thumb.as_os_str().is_empty() {
            if let Ok((tw, th, tpx)) =
                crate::render::image::decode_pixels(&png, store.thumbnail_size())
            {
                if let Some(encoded) = super::encode_png(tw, th, &tpx) {
                    let _ = crate::kept::write(&thumb, encoded);
                }
            }
        }
        ink::clear(hwnd);
        if let Some(item) = store.item_mut(id) {
            item.touch();
        }
        let _ = store.save();
        if let Some(window) = self.windows.get_mut(id) {
            window.bitmap = load_bitmap(&self.dev, &item);
            let _ = window.draw();
        }
    }

    pub fn bake_all(&mut self, store: &mut CaptureStore) {
        let ids: Vec<String> = self.windows.keys().cloned().collect();
        for id in ids {
            if self
                .windows
                .get(&id)
                .is_some_and(|window| ink::has_strokes(window.hwnd))
            {
                self.bake_ink(store, &id);
            }
        }
    }

    fn save_geometry(&mut self, store: &mut CaptureStore, id: &str, hwnd: HWND) {
        let mut rect = RECT::default();
        unsafe {
            if GetWindowRect(hwnd, &mut rect).is_err() {
                return;
            }
        }
        let scale = scale_of(hwnd) as f64;
        let (left, top) = (rect.left as f64 / scale, rect.top as f64 / scale);
        let (w, h) = ((rect.right - rect.left) as f64 / scale, (rect.bottom - rect.top) as f64 / scale);
        if let Some(item) = store.item_mut(id) {
            item.set_geometry(left, top, w, h);
            item.touch();
        }
        if let Some(window) = self.windows.get_mut(id) {
            window.scale = scale as f32;
            window.size = (w as f32, h as f32);
            let _ = window.apply(false);
        }
    }

    fn show_menu(&mut self, store: &mut CaptureStore, id: &str) {
        let Some(item) = store.item(id) else {
            return;
        };
        let topmost = item.is_topmost();
        let ask = store.ask_before_delete();
        let mut cursor = POINT::default();
        unsafe {
            let _ = GetCursorPos(&mut cursor);
        }
        let menu = unsafe { CreatePopupMenu() };
        let Ok(menu) = menu else {
            return;
        };
        let entries = [
            (1usize, crate::i18n::key::CAPTURE_COPY),
            (2, crate::i18n::key::CAPTURE_OPEN_FOLDER),
            (3, crate::i18n::key::CAPTURE_ORIGINAL_SIZE),
            (4, crate::i18n::key::CAPTURE_TOPMOST),
            (5, crate::i18n::key::CAPTURE_COMPARE),
            (6, crate::i18n::key::CAPTURE_ARCHIVE),
            (7, crate::i18n::key::CAPTURE_DELETE),
            (8, crate::i18n::key::CAPTURE_OPACITY),
            (9, crate::i18n::key::CAPTURE_INK),
        ];
        unsafe {
            for (id, key) in entries {
                let text = windows::core::HSTRING::from(crate::i18n::text(key));
                let _ = AppendMenuW(menu, MF_STRING, id, PCWSTR(text.as_ptr()));
            }
            let _ = SetForegroundWindow(self.island);
            let command = TrackPopupMenu(
                menu,
                TPM_RETURNCMD | TPM_RIGHTBUTTON,
                cursor.x,
                cursor.y,
                None,
                self.island,
                None,
            );
            let _ = DestroyMenu(menu);
            if command.as_bool() {
                self.run_menu(store, id, command.0 as usize, topmost, ask);
            }
        }
    }

    fn run_menu(&mut self, store: &mut CaptureStore, id: &str, command: usize, topmost: bool, ask: bool) {
        match command {
            1 => {
                if let Some(item) = store.item(id) {
                    let _ = super::copy_item_data(self.island, item);
                }
            }
            2 => super::open_folder_at(store.image_dir()),
            3 => {
                if let Some(item) = store.item_mut(id) {
                    let (w, h) = (item.original_window_width(), item.original_window_height());
                    item.set_geometry(item.window_left(), item.window_top(), w, h);
                    item.touch();
                    let _ = store.save();
                }
                self.sync(store, id);
            }
            4 => {
                if let Some(item) = store.item_mut(id) {
                    item.set_topmost(!topmost);
                    item.touch();
                    let _ = store.save();
                }
                self.sync(store, id);
            }
            5 => {
                self.compare(store);
            }
            6 => {
                self.bake_ink(store, id);
                if let Some(item) = store.item_mut(id) {
                    item.set_status(CaptureStatus::Archived);
                    item.touch();
                    let _ = store.save();
                }
                self.windows.remove(id);
            }
            7 => {
                if ask && !confirm_delete(self.island) {
                    return;
                }
                self.bake_ink(store, id);
                if let Some(item) = store.remove(id) {
                    let _ = store.save();
                    self.windows.remove(id);
                    for path in [super::item_image(&item), super::item_thumbnail(&item)] {
                        super::remove_file(&path);
                    }
                }
            }
            8 => {
                if let Some(item) = store.item_mut(id) {
                    item.set_opacity(if item.opacity() < 0.95 { 1.0 } else { 0.65 });
                    item.touch();
                    let _ = store.save();
                }
                self.sync(store, id);
            }
            9 => self.toggle_pen(store, id),
            _ => {}
        }
    }
}
/// The pin's right-click menu. It is built and shown without the capture
/// state borrowed: `TrackPopupMenu` runs its own message loop.
pub(crate) fn show_menu_for(id: String) {
    let Some((island, topmost, ask)) = super::with_desktop(|store, desktop| {
        let item = store.item(&id)?;
        Some((desktop.island, item.is_topmost(), store.ask_before_delete()))
    })
    .flatten()
    else {
        return;
    };
    let mut cursor = POINT::default();
    unsafe {
        let _ = GetCursorPos(&mut cursor);
    }
    let Ok(menu) = (unsafe { CreatePopupMenu() }) else {
        return;
    };
    let entries = [
        (1usize, crate::i18n::key::CAPTURE_COPY),
        (2, crate::i18n::key::CAPTURE_OPEN_FOLDER),
        (3, crate::i18n::key::CAPTURE_ORIGINAL_SIZE),
        (4, crate::i18n::key::CAPTURE_TOPMOST),
        (5, crate::i18n::key::CAPTURE_COMPARE),
        (6, crate::i18n::key::CAPTURE_ARCHIVE),
        (7, crate::i18n::key::CAPTURE_DELETE),
        (8, crate::i18n::key::CAPTURE_OPACITY),
        (9, crate::i18n::key::CAPTURE_INK),
    ];
    unsafe {
        for (id, key) in entries {
            let text = windows::core::HSTRING::from(crate::i18n::text(key));
            let _ = AppendMenuW(menu, MF_STRING, id, PCWSTR(text.as_ptr()));
        }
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
            let command = command.0 as usize;
            if command == 7 && ask && !confirm_delete(island) {
                return;
            }
            super::with_desktop(|store, desktop| {
                desktop.run_menu(store, &id, command, topmost, false);
            });
        }
    }
}

fn confirm_delete(owner: HWND) -> bool {
    let text = windows::core::HSTRING::from(crate::i18n::text(crate::i18n::key::CAPTURE_DELETE));
    let caption = windows::core::HSTRING::from(crate::i18n::text(crate::i18n::key::CAPTURE_UNTITLED));
    unsafe {
        windows::Win32::UI::WindowsAndMessaging::MessageBoxW(
            Some(owner),
            &text,
            &caption,
            MB_YESNO | MB_ICONQUESTION,
        ) == windows::Win32::UI::WindowsAndMessaging::IDYES
    }
}

struct PinWindow {
    hwnd: HWND,
    visual: IslandVisual,
    dev: RenderDevice,
    text: TextCache,
    theme: Theme,
    item: CaptureItem,
    bitmap: Option<windows::Win32::Graphics::Direct2D::ID2D1Bitmap1>,
    scale: f32,
    size: (f32, f32),
}

impl PinWindow {
    fn new(dev: &RenderDevice, theme: &Theme, island: HWND, item: &CaptureItem) -> windows::core::Result<Self> {
        register_class();
        let scale = monitor_scale_for(item);
        let size = (
            (item.window_width() as f32).max(MIN_W),
            (item.window_height() as f32).max(MIN_H),
        );
        let base = WS_EX_TOOLWINDOW | WS_EX_NOREDIRECTIONBITMAP | WS_EX_LAYERED;
        let ex = if item.is_topmost() { base | WS_EX_TOPMOST } else { base };
        let hwnd = unsafe {
            CreateWindowExW(
                ex,
                CLASS,
                w!("ScrollPocket2 capture"),
                WS_POPUP | WS_THICKFRAME,
                (item.window_left() as f32 * scale).round() as i32,
                (item.window_top() as f32 * scale).round() as i32,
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
        let bitmap = load_bitmap(dev, item);
        let mut window = PinWindow {
            hwnd,
            visual,
            dev: dev.clone(),
            text: TextCache::default(),
            theme: theme.clone(),
            item: item.clone(),
            bitmap,
            scale,
            size,
        };
        unsafe {
            SetWindowLongPtrW(hwnd, GWLP_USERDATA, island.0 as isize);
        }
        window.apply(true)?;
        unsafe {
            let _ = ShowWindow(hwnd, SW_SHOWNOACTIVATE);
        }
        Ok(window)
    }

    fn apply(&mut self, place: bool) -> windows::core::Result<()> {
        let theme = Theme {
            backdrop: Backdrop::Solid,
            tint: Rgba(0, 0, 0, 0xFF),
            text: Rgba(0xFF, 0xFF, 0xFF, 0xFF),
            subtext: Rgba(0xFF, 0xFF, 0xFF, 0x99),
            accent: self.theme.accent,
        };
        self.visual.set_theme(&theme)?;
        let (w, h) = ((self.size.0 * self.scale).round(), (self.size.1 * self.scale).round());
        self.visual.set_shape(
            Vector2 { x: w, y: h },
            Vector2 { x: 0.0, y: 0.0 },
            6.0 * self.scale,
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
        let after = if self.item.is_topmost() { HWND_TOPMOST } else { HWND_NOTOPMOST };
        unsafe {
            let _ = SetWindowPos(self.hwnd, Some(after), 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE);
        }
    }

    fn apply_opacity(&self) {
        let alpha = (self.item.opacity().clamp(0.25, 1.0) * 255.0).round() as u8;
        unsafe {
            let _ = SetLayeredWindowAttributes(self.hwnd, COLORREF(0), alpha, LWA_ALPHA);
        }
    }

    fn update_item(&mut self, item: &CaptureItem) {
        let old = self.item.clone();
        self.item = item.clone();
        let moved = (old.window_left() - item.window_left()).abs() > 0.5
            || (old.window_top() - item.window_top()).abs() > 0.5
            || (old.window_width() - item.window_width()).abs() > 0.5
            || (old.window_height() - item.window_height()).abs() > 0.5;
        if moved {
            self.size = (
                (item.window_width() as f32).max(MIN_W),
                (item.window_height() as f32).max(MIN_H),
            );
            let scale = self.scale;
            unsafe {
                let _ = SetWindowPos(
                    self.hwnd,
                    None,
                    (item.window_left() as f32 * scale).round() as i32,
                    (item.window_top() as f32 * scale).round() as i32,
                    (self.size.0 * scale).round() as i32,
                    (self.size.1 * scale).round() as i32,
                    SWP_NOACTIVATE | SWP_SHOWWINDOW,
                );
            }
        }
        if old.image_path() != item.image_path() {
            self.bitmap = load_bitmap(&self.dev, item);
        }
        let _ = self.apply(false);
    }

    fn refresh(&mut self) {
        let (w, h) = client_size(self.hwnd);
        if w <= 0.0 || h <= 0.0 {
            return;
        }
        self.scale = scale_of(self.hwnd);
        self.size = (w, h);
        let _ = self.apply(false);
    }

    fn image_rect(&self) -> RectF {
        let Some(bitmap) = &self.bitmap else {
            return RectF::default();
        };
        let size = unsafe { bitmap.GetPixelSize() };
        bitmap_rect(self.size.0, self.size.1, size.width, size.height)
    }

    fn draw(&self) -> windows::core::Result<()> {
        let theme = Theme {
            backdrop: Backdrop::Solid,
            tint: Rgba(0, 0, 0, 0xFF),
            text: Rgba(0xFF, 0xFF, 0xFF, 0xFF),
            subtext: Rgba(0xFF, 0xFF, 0xFF, 0x99),
            accent: self.theme.accent,
        };
        let (w, h) = self.size;
        let bitmap = self.bitmap.clone();
        let item = self.item.clone();
        let view = self.image_rect();
        let inking = ink::is_on(self.hwnd);
        let strokes = ink::strokes(self.hwnd);
        if let Some(bitmap) = &bitmap {
            let size = unsafe { bitmap.GetPixelSize() };
            ink::set_view(self.hwnd, view, (size.width, size.height));
        }
        draw_on(self.visual.content_surface(), &self.dev.dwrite, &self.text, &theme, self.scale, |p| {
            draw_pin(p, w, h, bitmap.as_ref(), &item, inking);
            draw_ink(p, view, &strokes);
        })
    }
}

fn bitmap_rect(w: f32, h: f32, pixels_w: u32, pixels_h: u32) -> RectF {
    let (bw, bh) = (pixels_w.max(1) as f32, pixels_h.max(1) as f32);
    let scale = (w / bw).min(h / bh);
    RectF {
        x: (w - bw * scale) / 2.0,
        y: (h - bh * scale) / 2.0,
        w: bw * scale,
        h: bh * scale,
    }
}

fn draw_ink(p: &mut Painter, view: RectF, strokes: &[ink::Stroke]) {
    let colour = Rgba(0xFF, 0x30, 0x30, 0xFF);
    for stroke in strokes {
        let points: Vec<Vector2> = stroke
            .points
            .iter()
            .map(|(u, v)| Vector2 {
                x: view.x + u * view.w,
                y: view.y + v * view.h,
            })
            .collect();
        match points.as_slice() {
            [] => {}
            [one] => p.circle(one.x, one.y, 1.5, colour),
            _ => p.stroke(&points, 3.0, colour),
        }
    }
}

fn load_bitmap(dev: &RenderDevice, item: &CaptureItem) -> Option<windows::Win32::Graphics::Direct2D::ID2D1Bitmap1> {
    let path = super::item_image(item);
    let bytes = std::fs::read(path).ok()?;
    crate::render::image::decode_art(dev, &bytes, 4096).ok().map(|art| art.bitmap)
}

fn draw_pin(
    p: &mut Painter,
    w: f32,
    h: f32,
    bitmap: Option<&windows::Win32::Graphics::Direct2D::ID2D1Bitmap1>,
    item: &CaptureItem,
    inking: bool,
) {
    p.round_rect(RectF { x: 0.0, y: 0.0, w, h }, 6.0, Rgba(0, 0, 0, 0xFF));
    if let Some(bitmap) = bitmap {
        let size = unsafe { bitmap.GetPixelSize() };
        let rect = bitmap_rect(w, h, size.width, size.height);
        p.scaled_image(bitmap, rect);
    } else {
        p.text(
            crate::i18n::text(crate::i18n::key::CAPTURE_FAILED),
            RectF { x: 8.0, y: BAR_Y + BAR_H + 8.0, w: w - 16.0, h: 20.0 },
            &TextStyle { size: 11.0, color: Rgba(0xFF, 0xFF, 0xFF, 0x99), ..TextStyle::default() },
        );
    }
    p.round_rect(
        RectF { x: PAD, y: BAR_Y, w: (w - 2.0 * PAD).max(0.0), h: BAR_H },
        7.0,
        Rgba(0, 0, 0, 0xB0),
    );
    let (pw, ph) = (item.pixel_width(), item.pixel_height());
    if pw > 0 && ph > 0 {
        p.text(
            &format!("{pw} × {ph}"),
            RectF { x: PAD + 8.0, y: BAR_Y, w: (w - 2.0 * PAD - 170.0).max(0.0), h: BAR_H },
            &TextStyle { size: 10.5, color: Rgba(0xFF, 0xFF, 0xFF, 0xCC), ..TextStyle::default() },
        );
    }
    for (msg, rect) in buttons(w) {
        let (glyph, color) = match msg {
            WindowMsg::Archive => ('\u{E711}', Rgba(0xFF, 0xFF, 0xFF, 0xFF)),
            WindowMsg::Opacity => ('\u{E7B3}', Rgba(0xFF, 0xFF, 0xFF, 0xFF)),
            WindowMsg::Topmost if item.is_topmost() => ('\u{E718}', Rgba(0x2B, 0xE4, 0xEA, 0xFF)),
            WindowMsg::Topmost => ('\u{E718}', Rgba(0xFF, 0xFF, 0xFF, 0x99)),
            WindowMsg::Copy => ('\u{E8C8}', Rgba(0xFF, 0xFF, 0xFF, 0xFF)),
            WindowMsg::Compare => ('\u{E7C5}', Rgba(0xFF, 0xFF, 0xFF, 0xFF)),
            WindowMsg::Pen if inking => ('\u{E70F}', Rgba(0x2B, 0xE4, 0xEA, 0xFF)),
            WindowMsg::Pen => ('\u{E70F}', Rgba(0xFF, 0xFF, 0xFF, 0xFF)),
            _ => ('\u{E712}', Rgba(0xFF, 0xFF, 0xFF, 0xFF)),
        };
        p.icon(glyph, rect, 12.0, color);
    }
}

fn monitor_scale_for(item: &CaptureItem) -> f32 {
    let at = POINT { x: item.window_left().round() as i32, y: item.window_top().round() as i32 };
    let monitor = unsafe { MonitorFromPoint(at, MONITOR_DEFAULTTONEAREST) };
    crate::monitors::info_for(monitor)
        .or_else(crate::monitors::cursor_monitor)
        .or_else(|| crate::monitors::enumerate().into_iter().find(|m| m.primary))
        .map(|m| m.scale)
        .unwrap_or(1.0)
        .max(0.5)
}

impl Drop for PinWindow {
    fn drop(&mut self) {
        ink::remove(self.hwnd);
        unsafe {
            let _ = DestroyWindow(self.hwnd);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn buttons_stay_inside_the_bar_from_the_right() {
        let buttons = buttons(400.0);
        assert_eq!(buttons.len(), 6);
        assert!(buttons.iter().all(|(_, r)| r.x >= 0.0 && r.x + r.w <= 400.0));
        assert!(buttons.windows(2).all(|pair| pair[0].1.x > pair[1].1.x));
    }

    #[test]
    fn a_point_hits_the_button_under_it() {
        let buttons = buttons(400.0);
        let (msg, rect) = buttons[0];
        assert_eq!(button_at(400.0, rect.x + 2.0, rect.y + 2.0), Some(msg));
        assert_eq!(button_at(400.0, 0.0, 0.0), None);
    }
}