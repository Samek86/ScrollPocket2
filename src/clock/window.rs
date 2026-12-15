//! The round desktop clock. It has no taskbar button or Alt-Tab entry;
//! dragging anywhere moves it, a right click opens its menu.

use std::sync::Once;

use chrono::Local;
use windows::Foundation::Numerics::Vector2;
use windows::Win32::Foundation::{COLORREF, HWND, LPARAM, LRESULT, RECT, WPARAM};
use windows::Win32::Graphics::Dwm::{DWMWA_USE_HOSTBACKDROPBRUSH, DwmSetWindowAttribute};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::HiDpi::GetDpiForWindow;
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, GWLP_USERDATA, GetWindowLongPtrW,
    GetWindowRect, HTCAPTION, HWND_TOPMOST, IDC_ARROW, LWA_ALPHA, LoadCursorW, PostMessageW,
    RegisterClassExW, SW_HIDE, SW_SHOWNOACTIVATE, SWP_NOACTIVATE, SWP_SHOWWINDOW,
    SetLayeredWindowAttributes, SetWindowLongPtrW, SetWindowPos, ShowWindow, WM_CLOSE,
    WM_DPICHANGED, WM_EXITSIZEMOVE, WM_NCCALCSIZE, WM_NCHITTEST, WM_NCRBUTTONUP, WM_RBUTTONUP,
    WNDCLASSEXW, WS_EX_LAYERED, WS_EX_NOREDIRECTIONBITMAP, WS_EX_TOOLWINDOW, WS_EX_TOPMOST,
    WS_POPUP,
};
use windows::core::{BOOL, PCWSTR, w};

use super::ClockSettings;
use super::face::{self, FaceColors, FaceOptions};
use crate::config::{Backdrop, Theme};
use crate::events::WM_APP_CLOCK;
use crate::layout::RectF;
use crate::log;
use crate::render::device::RenderDevice;
use crate::render::island::IslandVisual;
use crate::ui::painter::{TextCache, draw_on};

const CLASS: PCWSTR = w!("ScrollPocket2DesktopClock");
const SIDE: f32 = 220.0;

#[repr(usize)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WindowMsg {
    Moved = 1,
    Dpi = 2,
    Hide = 3,
    Menu = 4,
}

impl WindowMsg {
    pub fn from_raw(raw: usize) -> Option<WindowMsg> {
        match raw {
            1 => Some(WindowMsg::Moved),
            2 => Some(WindowMsg::Dpi),
            3 => Some(WindowMsg::Hide),
            4 => Some(WindowMsg::Menu),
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

fn post(hwnd: HWND, msg: WindowMsg) {
    let island = HWND(unsafe { GetWindowLongPtrW(hwnd, GWLP_USERDATA) } as *mut _);
    if !island.0.is_null() {
        unsafe {
            let _ = PostMessageW(
                Some(island),
                WM_APP_CLOCK,
                WPARAM(msg as usize),
                LPARAM(hwnd.0 as isize),
            );
        }
    }
}

unsafe extern "system" fn wndproc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    unsafe {
        match msg {
            WM_NCCALCSIZE if wp.0 != 0 => LRESULT(0),
            WM_NCHITTEST => LRESULT(HTCAPTION as isize),
            WM_RBUTTONUP | WM_NCRBUTTONUP => {
                post(hwnd, WindowMsg::Menu);
                LRESULT(0)
            }
            WM_EXITSIZEMOVE => {
                post(hwnd, WindowMsg::Moved);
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
                post(hwnd, WindowMsg::Dpi);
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

pub struct ClockWindow {
    hwnd: HWND,
    visual: IslandVisual,
    dev: RenderDevice,
    text: TextCache,
    theme: Theme,
    settings: ClockSettings,
    scale: f32,
}

impl ClockWindow {
    pub fn open(
        dev: &RenderDevice,
        theme: &Theme,
        island: HWND,
        settings: &ClockSettings,
    ) -> Option<ClockWindow> {
        register_class();
        let monitor = crate::monitors::cursor_monitor()
            .or_else(|| crate::monitors::enumerate().into_iter().find(|m| m.primary));
        let scale = monitor.as_ref().map(|m| m.scale).unwrap_or(1.0);
        let side = (SIDE * scale).round() as i32;
        let (x, y) = if settings.has_position {
            (settings.x, settings.y)
        } else if let Some(m) = monitor {
            (
                m.rect.left + (m.rect.width() - side) / 2,
                m.rect.top + (m.rect.height() - side) / 2,
            )
        } else {
            (100, 100)
        };
        let hwnd = unsafe {
            CreateWindowExW(
                WS_EX_TOOLWINDOW | WS_EX_TOPMOST | WS_EX_NOREDIRECTIONBITMAP | WS_EX_LAYERED,
                CLASS,
                w!("ScrollPocket2 clock"),
                WS_POPUP,
                x,
                y,
                side,
                side,
                None,
                None,
                Some(GetModuleHandleW(None).ok()?.into()),
                None,
            )
            .inspect_err(|e| log::debug(&format!("desktop clock window failed: {e}")))
            .ok()?
        };
        let visual = match IslandVisual::new(dev, hwnd) {
            Ok(visual) => visual,
            Err(e) => {
                log::debug(&format!("desktop clock visual failed: {e}"));
                unsafe { DestroyWindow(hwnd).ok() };
                return None;
            }
        };
        unsafe {
            SetWindowLongPtrW(hwnd, GWLP_USERDATA, island.0 as isize);
            let on = BOOL(1);
            let _ = DwmSetWindowAttribute(
                hwnd,
                DWMWA_USE_HOSTBACKDROPBRUSH,
                (&on as *const BOOL).cast(),
                size_of::<BOOL>() as u32,
            );
            // Opacity is applied to the face colours, not here as well.
            let _ = SetLayeredWindowAttributes(hwnd, COLORREF(0), 255, LWA_ALPHA);
        }
        let mut window = ClockWindow {
            hwnd,
            visual,
            dev: dev.clone(),
            text: TextCache::default(),
            theme: theme.clone(),
            settings: settings.clone(),
            scale,
        };
        window.apply_visual();
        unsafe {
            let _ = ShowWindow(hwnd, SW_SHOWNOACTIVATE);
        }
        Some(window)
    }

    pub fn hwnd(&self) -> HWND {
        self.hwnd
    }

    pub fn set_theme(&mut self, theme: &Theme) {
        self.theme = theme.clone();
        self.apply_visual();
    }

    pub fn apply_settings(&mut self, settings: &ClockSettings) {
        self.settings = settings.clone();
        self.draw();
    }

    pub fn position(&self) -> (i32, i32) {
        let mut rc = RECT::default();
        unsafe { GetWindowRect(self.hwnd, &mut rc).ok() };
        (rc.left, rc.top)
    }

    pub fn refresh_dpi(&mut self) {
        self.scale = unsafe { GetDpiForWindow(self.hwnd).max(96) as f32 / 96.0 };
        let side = (SIDE * self.scale).round() as i32;
        let (x, y) = self.position();
        unsafe {
            let _ = SetWindowPos(
                self.hwnd,
                Some(HWND_TOPMOST),
                x,
                y,
                side,
                side,
                SWP_NOACTIVATE | SWP_SHOWWINDOW,
            );
        }
        self.apply_visual();
    }

    fn apply_visual(&mut self) {
        let theme = Theme {
            backdrop: Backdrop::Solid,
            tint: crate::config::Rgba(0, 0, 0, 0),
            ..self.theme.clone()
        };
        let _ = self.visual.set_theme(&theme);
        let side = SIDE * self.scale;
        let _ = self.visual.set_shape(
            Vector2 { x: side, y: side },
            Vector2 { x: 0.0, y: 0.0 },
            side / 2.0,
            None,
            0.0,
            false,
        );
        let _ = self.visual.resize_content(&self.dev, side, side);
        self.draw();
    }

    pub fn draw(&self) {
        let now = Local::now();
        let theme = Theme {
            backdrop: Backdrop::Solid,
            tint: crate::config::Rgba(0, 0, 0, 0),
            ..self.theme.clone()
        };
        let options = FaceOptions {
            numbers: self.settings.numbers,
            date: self.settings.date,
            second_hand: self.settings.second_hand,
            smooth: self.settings.smooth,
        };
        let colors = FaceColors::desktop(self.settings.desktop_theme)
            .with_opacity(self.settings.desktop_opacity);
        let _ = draw_on(
            self.visual.content_surface(),
            &self.dev.dwrite,
            &self.text,
            &theme,
            self.scale,
            |p| {
                face::draw_face(
                    p,
                    RectF {
                        x: 0.0,
                        y: 0.0,
                        w: SIDE,
                        h: SIDE,
                    },
                    &now,
                    options,
                    &colors,
                );
            },
        );
    }
}

impl Drop for ClockWindow {
    fn drop(&mut self) {
        unsafe {
            let _ = ShowWindow(self.hwnd, SW_HIDE);
            let _ = DestroyWindow(self.hwnd);
        }
    }
}
