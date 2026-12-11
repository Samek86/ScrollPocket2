//! Screen capture: region or window selection on a frozen virtual screen,
//! and the whole screen at once.
//!
//! The selection window is a plain GDI layered-free popup so it works on
//! every Windows 11 PC without the compositor. It shows the picture taken
//! before it appeared, so the island is never in the capture.

use std::cell::RefCell;
use std::rc::Rc;

use windows::Win32::Foundation::{COLORREF, HINSTANCE, HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows::Win32::Graphics::Gdi::{
    BI_RGB, BITMAPINFO, BITMAPINFOHEADER, BeginPaint, BitBlt, CAPTUREBLT, CreateCompatibleDC,
    CreateDIBSection, CreateSolidBrush, DIB_RGB_COLORS, DeleteDC, DeleteObject, DrawTextW, EndPaint,
    FrameRect, GdiFlush, GetDC, HBITMAP, HDC, HGDIOBJ, PAINTSTRUCT, ReleaseDC, SRCCOPY,
    SelectObject, SetBkMode, SetTextColor, TRANSPARENT, DT_CENTER, DT_SINGLELINE, DT_TOP,
};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, GWLP_USERDATA, GetClassNameW,
    GetSystemMetrics, GetTopWindow, GetWindow, GetWindowLongPtrW, GetWindowRect, IsWindowVisible,
    MSG, PM_REMOVE, PeekMessageW, PostMessageW, RegisterClassExW, SM_CXVIRTUALSCREEN,
    SM_CYVIRTUALSCREEN, SM_XVIRTUALSCREEN, SM_YVIRTUALSCREEN, SW_SHOW, SetWindowLongPtrW,
    ShowWindow, TranslateMessage, WM_CLOSE, WM_DESTROY, WM_KEYDOWN, WM_LBUTTONDOWN, WM_LBUTTONUP,
    WM_MOUSEMOVE, WM_NULL, WM_PAINT, WM_SETCURSOR, WNDCLASSEXW, WS_EX_TOOLWINDOW, WS_EX_TOPMOST,
    WS_POPUP, GW_HWNDNEXT,
};
use windows::core::w;

use crate::layout::RectI;

const CLASS: windows::core::PCWSTR = w!("ScrollPocket2CaptureSelect");
const WM_MOUSELEAVE: u32 = 0x02A3;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mode {
    Region,
    Window,
}

#[derive(Clone, Debug)]
pub struct Shot {
    pub width: u32,
    pub height: u32,
    /// Top-down BGRA, opaque.
    pub bgra: Vec<u8>,
    /// Where on the virtual screen the pixels came from.
    pub rect: RectI,
}

struct Dib {
    dc: HDC,
    bmp: HBITMAP,
    old: HGDIOBJ,
}

struct SelectState {
    mode: Mode,
    screen: RectI,
    frozen: Shot,
    dim: Dib,
    normal: Dib,
    selection: Option<RectI>,
    start: Option<(i32, i32)>,
    done: bool,
    result: Option<RectI>,
    hover: bool,
}

fn virtual_screen() -> RectI {
    unsafe {
        let left = GetSystemMetrics(SM_XVIRTUALSCREEN);
        let top = GetSystemMetrics(SM_YVIRTUALSCREEN);
        RectI {
            left,
            top,
            right: left + GetSystemMetrics(SM_CXVIRTUALSCREEN),
            bottom: top + GetSystemMetrics(SM_CYVIRTUALSCREEN),
        }
    }
}

/// The whole virtual screen.
pub fn fullscreen() -> Option<Shot> {
    capture_rect(virtual_screen())
}

fn capture_rect(rect: RectI) -> Option<Shot> {
    let (w, h) = (rect.width(), rect.height());
    if w <= 0 || h <= 0 {
        return None;
    }
    unsafe {
        let info = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: w,
                biHeight: -h,
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB.0,
                ..Default::default()
            },
            ..Default::default()
        };
        let screen = GetDC(None);
        let dc = CreateCompatibleDC(Some(screen));
        let mut bits = std::ptr::null_mut();
        let bmp = CreateDIBSection(Some(dc), &info, DIB_RGB_COLORS, &mut bits, None, 0).ok()?;
        let old = SelectObject(dc, bmp.into());
        let ok = BitBlt(dc, 0, 0, w, h, Some(screen), rect.left, rect.top, SRCCOPY | CAPTUREBLT).is_ok();
        let _ = GdiFlush();
        let mut bgra = if ok && !bits.is_null() {
            std::slice::from_raw_parts(bits.cast::<u8>(), w as usize * h as usize * 4).to_vec()
        } else {
            Vec::new()
        };
        SelectObject(dc, old);
        let _ = DeleteObject(bmp.into());
        let _ = DeleteDC(dc);
        ReleaseDC(None, screen);
        if !ok || bgra.is_empty() {
            return None;
        }
        for px in bgra.chunks_exact_mut(4) {
            px[3] = 0xFF;
        }
        Some(Shot { width: w as u32, height: h as u32, bgra, rect })
    }
}

fn make_dib(width: i32, height: i32, pixels: &[u8]) -> Option<Dib> {
    unsafe {
        let screen = GetDC(None);
        let dc = CreateCompatibleDC(Some(screen));
        let info = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: width,
                biHeight: -height,
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB.0,
                ..Default::default()
            },
            ..Default::default()
        };
        let mut bits = std::ptr::null_mut();
        let bmp = CreateDIBSection(Some(dc), &info, DIB_RGB_COLORS, &mut bits, None, 0).ok()?;
        if bits.is_null() {
            let _ = DeleteObject(bmp.into());
            let _ = DeleteDC(dc);
            ReleaseDC(None, screen);
            return None;
        }
        std::ptr::copy_nonoverlapping(pixels.as_ptr(), bits.cast::<u8>(), pixels.len());
        let old = SelectObject(dc, bmp.into());
        ReleaseDC(None, screen);
        Some(Dib { dc, bmp, old })
    }
}

fn dimmed(shot: &Shot) -> Vec<u8> {
    let mut out = shot.bgra.clone();
    for px in out.chunks_exact_mut(4) {
        px[0] = (px[0] as u32 * 45 / 100) as u8;
        px[1] = (px[1] as u32 * 45 / 100) as u8;
        px[2] = (px[2] as u32 * 45 / 100) as u8;
    }
    out
}

fn register_class() {
    use std::sync::Once;
    static ONCE: Once = Once::new();
    ONCE.call_once(|| unsafe {
        let Ok(instance) = windows::Win32::System::LibraryLoader::GetModuleHandleW(None) else {
            return;
        };
        let class = WNDCLASSEXW {
            cbSize: size_of::<WNDCLASSEXW>() as u32,
            lpfnWndProc: Some(wndproc),
            hInstance: instance.into(),
            hCursor: windows::Win32::UI::WindowsAndMessaging::LoadCursorW(
                None,
                windows::Win32::UI::WindowsAndMessaging::IDC_CROSS,
            )
            .unwrap_or_default(),
            lpszClassName: CLASS,
            ..Default::default()
        };
        RegisterClassExW(&class);
    });
}

/// Asks for a region or a window. The island must be hidden by the caller.
pub fn select(mode: Mode) -> Option<Shot> {
    let screen = virtual_screen();
    let frozen = capture_rect(screen)?;
    let dim_pixels = dimmed(&frozen);
    let (w, h) = (screen.width(), screen.height());
    let dim = make_dib(w, h, &dim_pixels)?;
    let normal = make_dib(w, h, &frozen.bgra)?;
    register_class();

    let state = Rc::new(RefCell::new(SelectState {
        mode,
        screen,
        frozen,
        dim,
        normal,
        selection: None,
        start: None,
        done: false,
        result: None,
        hover: false,
    }));
    let instance: HINSTANCE = unsafe { windows::Win32::System::LibraryLoader::GetModuleHandleW(None).ok()?.into() };
    let hwnd = unsafe {
        CreateWindowExW(
            WS_EX_TOPMOST | WS_EX_TOOLWINDOW,
            CLASS,
            w!("ScrollPocket2 capture"),
            WS_POPUP,
            screen.left,
            screen.top,
            w,
            h,
            None,
            None,
            Some(instance),
            None,
        )
        .ok()?
    };
    unsafe {
        SetWindowLongPtrW(hwnd, GWLP_USERDATA, Rc::as_ptr(&state) as isize);
        let _ = ShowWindow(hwnd, SW_SHOW);
        let _ = windows::Win32::UI::WindowsAndMessaging::SetForegroundWindow(hwnd);
    }

    unsafe {
        let mut msg = MSG::default();
        while !state.borrow().done {
            while PeekMessageW(&mut msg, None, 0, 0, PM_REMOVE).as_bool() {
                let _ = TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
            if !state.borrow().done {
                let _ = windows::Win32::UI::WindowsAndMessaging::WaitMessage();
            }
        }
        SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0);
    }

    let (result, dim, normal) = {
        let mut state = state.borrow_mut();
        (state.result, std::mem::replace(&mut state.dim, dummy_dib()), std::mem::replace(&mut state.normal, dummy_dib()))
    };
    for dib in [dim, normal] {
        unsafe {
            SelectObject(dib.dc, dib.old);
            let _ = DeleteObject(dib.bmp.into());
            let _ = DeleteDC(dib.dc);
        }
    }
    let result = result?;
    let clipped = intersect(result, screen)?;
    Some(crop(&state.borrow().frozen, clipped))
}

fn dummy_dib() -> Dib {
    Dib { dc: HDC::default(), bmp: HBITMAP::default(), old: HGDIOBJ::default() }
}

fn intersect(a: RectI, b: RectI) -> Option<RectI> {
    let r = RectI {
        left: a.left.max(b.left),
        top: a.top.max(b.top),
        right: a.right.min(b.right),
        bottom: a.bottom.min(b.bottom),
    };
    (r.width() > 0 && r.height() > 0).then_some(r)
}

fn crop(shot: &Shot, rect: RectI) -> Shot {
    let x = (rect.left - shot.rect.left).max(0) as u32;
    let y = (rect.top - shot.rect.top).max(0) as u32;
    let w = (rect.width() as u32).min(shot.width.saturating_sub(x));
    let h = (rect.height() as u32).min(shot.height.saturating_sub(y));
    let mut bgra = Vec::with_capacity((w * h * 4) as usize);
    for row in 0..h {
        let start = ((y + row) * shot.width + x) as usize * 4;
        let end = start + w as usize * 4;
        bgra.extend_from_slice(&shot.bgra[start..end]);
    }
    Shot { width: w, height: h, bgra, rect }
}

fn screen_point(hwnd: HWND, lp: LPARAM) -> (i32, i32) {
    let x = (lp.0 & 0xFFFF) as i16 as i32;
    let y = ((lp.0 >> 16) & 0xFFFF) as i16 as i32;
    let mut origin = POINT::default();
    unsafe {
        let _ = windows::Win32::Graphics::Gdi::ClientToScreen(hwnd, &mut origin);
    }
    (origin.x + x, origin.y + y)
}

fn rect_from(a: (i32, i32), b: (i32, i32)) -> RectI {
    RectI {
        left: a.0.min(b.0),
        top: a.1.min(b.1),
        right: a.0.max(b.0),
        bottom: a.1.max(b.1),
    }
}

/// Topmost visible window under a screen point, skipping our own windows.
fn window_at(point: POINT, overlay: HWND) -> Option<RectI> {
    unsafe {
        let mut hwnd = GetTopWindow(None).ok()?;
        loop {
            if hwnd != overlay && IsWindowVisible(hwnd).as_bool() {
                let mut rect = RECT::default();
                if GetWindowRect(hwnd, &mut rect).is_ok()
                    && rect.left < rect.right
                    && rect.top < rect.bottom
                    && point.x >= rect.left
                    && point.x < rect.right
                    && point.y >= rect.top
                    && point.y < rect.bottom
                {
                    let mut class = [0u16; 128];
                    let n = GetClassNameW(hwnd, &mut class);
                    let class = String::from_utf16_lossy(&class[..n.max(0) as usize]);
                    if !class.starts_with("ScrollPocket2") {
                        return Some(RectI {
                            left: rect.left,
                            top: rect.top,
                            right: rect.right,
                            bottom: rect.bottom,
                        });
                    }
                }
            }
            hwnd = match GetWindow(hwnd, GW_HWNDNEXT) {
                Ok(next) => next,
                Err(_) => break,
            };
        }
    }
    None
}

fn paint(hwnd: HWND, state: &SelectState) {
    unsafe {
        let mut ps = PAINTSTRUCT::default();
        let hdc = BeginPaint(hwnd, &mut ps);
        let (w, h) = (state.screen.width(), state.screen.height());
        let _ = BitBlt(hdc, 0, 0, w, h, Some(state.dim.dc), 0, 0, SRCCOPY);
        if let Some(selection) = state.selection {
            if let Some(selection) = intersect(selection, state.screen) {
                let x = selection.left - state.screen.left;
                let y = selection.top - state.screen.top;
                let sw = selection.width();
                let sh = selection.height();
                let _ = BitBlt(hdc, x, y, sw, sh, Some(state.normal.dc), x, y, SRCCOPY);
                let brush = CreateSolidBrush(COLORREF(0x00FFDC00));
                let outer = RECT { left: x, top: y, right: x + sw, bottom: y + sh };
                FrameRect(hdc, &outer, brush);
                let inner = RECT { left: x + 1, top: y + 1, right: x + sw - 1, bottom: y + sh - 1 };
                if inner.right > inner.left && inner.bottom > inner.top {
                    FrameRect(hdc, &inner, brush);
                }
                let _ = DeleteObject(brush.into());
            }
        }
        let hint = match state.mode {
            Mode::Region => crate::i18n::text(crate::i18n::key::CAPTURE_REGION_HINT),
            Mode::Window => crate::i18n::text(crate::i18n::key::CAPTURE_WINDOW_HINT),
        };
        let mut text: Vec<u16> = hint.encode_utf16().collect();
        let mut area = RECT { left: 0, top: 20, right: w, bottom: 54 };
        SetBkMode(hdc, TRANSPARENT);
        SetTextColor(hdc, COLORREF(0x00FFFFFF));
        DrawTextW(hdc, &mut text, &mut area, DT_CENTER | DT_TOP | DT_SINGLELINE);
        let _ = EndPaint(hwnd, &ps);
    }
}

fn finish(hwnd: HWND, result: Option<RectI>) {
    let cell = unsafe { state_cell(hwnd) };
    let Some(cell) = cell else {
        return;
    };
    {
        let mut state = cell.borrow_mut();
        state.result = result;
        state.done = true;
    }
    unsafe {
        let _ = DestroyWindow(hwnd);
    }
}

unsafe fn state_cell(hwnd: HWND) -> Option<&'static RefCell<SelectState>> {
    let ptr = unsafe { GetWindowLongPtrW(hwnd, GWLP_USERDATA) };
    if ptr == 0 {
        None
    } else {
        Some(unsafe { &*(ptr as *const RefCell<SelectState>) })
    }
}

unsafe extern "system" fn wndproc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    unsafe {
        match msg {
            WM_PAINT => {
                if let Some(cell) = state_cell(hwnd) {
                    let state = cell.borrow();
                    paint(hwnd, &state);
                }
                LRESULT(0)
            }
            WM_SETCURSOR => {
                let _ = windows::Win32::UI::WindowsAndMessaging::SetCursor(Some(
                    windows::Win32::UI::WindowsAndMessaging::LoadCursorW(
                        None,
                        windows::Win32::UI::WindowsAndMessaging::IDC_CROSS,
                    )
                    .unwrap_or_default(),
                ));
                LRESULT(1)
            }
            WM_LBUTTONDOWN => {
                if let Some(cell) = state_cell(hwnd) {
                    let (x, y) = screen_point(hwnd, lp);
                    let mut state = cell.borrow_mut();
                    state.start = Some((x, y));
                    state.selection = Some(RectI { left: x, top: y, right: x, bottom: y });
                }
                let _ = windows::Win32::UI::Input::KeyboardAndMouse::SetCapture(hwnd);
                LRESULT(0)
            }
            WM_MOUSEMOVE => {
                if let Some(cell) = state_cell(hwnd) {
                    let (x, y) = screen_point(hwnd, lp);
                    let mut state = cell.borrow_mut();
                    match state.mode {
                        Mode::Region => {
                            if let Some(start) = state.start {
                                state.selection = Some(rect_from(start, (x, y)));
                            }
                        }
                        Mode::Window => {
                            state.selection = window_at(POINT { x, y }, hwnd);
                        }
                    }
                    drop(state);
                    let _ = windows::Win32::Graphics::Gdi::InvalidateRect(Some(hwnd), None, false);
                }
                LRESULT(0)
            }
            WM_LBUTTONUP => {
                let _ = windows::Win32::UI::Input::KeyboardAndMouse::ReleaseCapture();
                if let Some(cell) = state_cell(hwnd) {
                    let (x, y) = screen_point(hwnd, lp);
                    let mut selected = None;
                    {
                        let mut state = cell.borrow_mut();
                        match state.mode {
                            Mode::Region => {
                                if let Some(start) = state.start.take() {
                                    let rect = rect_from(start, (x, y));
                                    state.selection = Some(rect);
                                    if rect.width() >= 4 && rect.height() >= 4 {
                                        selected = Some(rect);
                                    }
                                }
                            }
                            Mode::Window => {
                                selected = window_at(POINT { x, y }, hwnd);
                                state.selection = selected;
                            }
                        }
                    }
                    finish(hwnd, selected);
                }
                LRESULT(0)
            }
            WM_KEYDOWN if wp.0 == 0x1B => {
                finish(hwnd, None);
                LRESULT(0)
            }
            WM_CLOSE => {
                let _ = DestroyWindow(hwnd);
                LRESULT(0)
            }
            WM_DESTROY => {
                if let Some(cell) = state_cell(hwnd) {
                    cell.borrow_mut().done = true;
                }
                let _ = PostMessageW(None, WM_NULL, WPARAM(0), LPARAM(0));
                LRESULT(0)
            }
            _ => DefWindowProcW(hwnd, msg, wp, lp),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn crop_takes_the_selected_part_and_clips_it() {
        let shot = Shot {
            width: 4,
            height: 2,
            bgra: (0..4 * 2 * 4).map(|v| v as u8).collect(),
            rect: RectI { left: 10, top: 20, right: 14, bottom: 22 },
        };
        let part = crop(&shot, RectI { left: 11, top: 20, right: 13, bottom: 21 });
        assert_eq!((part.width, part.height), (2, 1));
        assert_eq!(part.bgra, shot.bgra[4..12]);
        let edge = crop(&shot, RectI { left: 13, top: 21, right: 99, bottom: 99 });
        assert_eq!((edge.width, edge.height), (1, 1));
    }

    #[test]
    fn rect_from_normalizes_drag_direction() {
        assert_eq!(
            rect_from((10, 20), (5, 30)),
            RectI { left: 5, top: 20, right: 10, bottom: 30 }
        );
    }

    #[test]
    fn intersect_requires_a_real_area() {
        let a = RectI { left: 0, top: 0, right: 10, bottom: 10 };
        assert_eq!(intersect(a, RectI { left: 5, top: 5, right: 15, bottom: 15 }).unwrap().width(), 5);
        assert!(intersect(a, RectI { left: 20, top: 20, right: 30, bottom: 30 }).is_none());
    }

    #[test]
    fn dimming_keeps_alpha_and_darkens() {
        let shot = Shot { width: 1, height: 1, bgra: vec![100, 150, 200, 255], rect: RectI::default() };
        let dim = dimmed(&shot);
        assert_eq!(dim, vec![45, 67, 90, 255]);
    }
}