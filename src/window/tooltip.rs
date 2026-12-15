//! The hover tooltip's own window.
//!
//! A tooltip is not drawn in the pocket: it is a small topmost popup that
//! never activates and lets every click through. Its content is drawn with
//! Direct2D on a composition surface, like the sticky menu's. Tab-strip
//! tooltips are put under their button, panel tooltips below and to the
//! right of the cursor, and neither is kept on screen.

use std::sync::Once;

use windows::Foundation::Numerics::Vector2;
use windows::Win32::Foundation::{COLORREF, HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, HTTRANSPARENT, HWND_TOPMOST, IDC_ARROW,
    LWA_ALPHA, LoadCursorW, MA_NOACTIVATE, RegisterClassExW, SW_HIDE, SWP_NOACTIVATE,
    SWP_SHOWWINDOW, SetLayeredWindowAttributes, SetWindowPos, ShowWindow, WM_MOUSEACTIVATE,
    WM_NCHITTEST, WNDCLASSEXW, WS_EX_LAYERED, WS_EX_NOACTIVATE, WS_EX_NOREDIRECTIONBITMAP,
    WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_EX_TRANSPARENT, WS_POPUP,
};
use windows::core::{PCWSTR, Result, w};

use crate::config::{Backdrop, Rgba, Theme};
use crate::render::device::RenderDevice;
use crate::render::island::IslandVisual;
use crate::ui::painter::{TextCache, draw_on};
use crate::ui::tooltip::{MeasuredTooltip, place_at_cursor};

const CLASS: PCWSTR = w!("ScrollPocket2Tooltip");
const RADIUS: f32 = 8.0;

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

/// Never takes the keyboard or a click.
unsafe extern "system" fn wndproc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    unsafe {
        match msg {
            WM_MOUSEACTIVATE => LRESULT(MA_NOACTIVATE as isize),
            WM_NCHITTEST => LRESULT(HTTRANSPARENT as isize),
            _ => DefWindowProcW(hwnd, msg, wp, lp),
        }
    }
}

pub struct TooltipWindow {
    hwnd: HWND,
    visual: IslandVisual,
    text: TextCache,
    shown_tip: Option<MeasuredTooltip>,
    theme: Option<Theme>,
    scale: f32,
    shown: bool,
    /// The shown tooltip belongs to a tab-strip button and stays under it.
    anchored: bool,
}

/// Width and height of `tip` in physical pixels.
fn size(tip: &MeasuredTooltip, scale: f32) -> (i32, i32) {
    (
        (tip.w * scale).round().max(1.0) as i32,
        (tip.h * scale).round().max(1.0) as i32,
    )
}

impl TooltipWindow {
    pub fn new(dev: &RenderDevice) -> Result<TooltipWindow> {
        register_class();
        let ex = WS_EX_TOOLWINDOW
            | WS_EX_TOPMOST
            | WS_EX_NOACTIVATE
            | WS_EX_NOREDIRECTIONBITMAP
            | WS_EX_LAYERED
            | WS_EX_TRANSPARENT;
        let hwnd = unsafe {
            CreateWindowExW(
                ex,
                CLASS,
                w!("ScrollPocket2 tooltip"),
                WS_POPUP,
                0,
                0,
                1,
                1,
                None,
                None,
                Some(GetModuleHandleW(None)?.into()),
                None,
            )?
        };
        unsafe {
            let _ = SetLayeredWindowAttributes(hwnd, COLORREF(0), 255, LWA_ALPHA);
        }
        let mut visual = match IslandVisual::new(dev, hwnd) {
            Ok(visual) => visual,
            Err(e) => {
                unsafe {
                    let _ = DestroyWindow(hwnd);
                }
                return Err(e);
            }
        };
        // The drawing is the tooltip itself; the window behind it is clear.
        let transparent = Theme {
            backdrop: Backdrop::Solid,
            tint: Rgba(0, 0, 0, 0),
            ..Theme::default()
        };
        if let Err(e) = visual.set_theme(&transparent) {
            unsafe {
                let _ = DestroyWindow(hwnd);
            }
            return Err(e);
        }
        Ok(TooltipWindow {
            hwnd,
            visual,
            text: TextCache::default(),
            shown_tip: None,
            theme: None,
            scale: 1.0,
            shown: false,
            anchored: false,
        })
    }

    /// Shows `tip` with its top-left at `at` (screen pixels). Redraws only
    /// when the content, theme or scale changed.
    pub fn show(
        &mut self,
        dev: &RenderDevice,
        theme: &Theme,
        scale: f32,
        at: (i32, i32),
        tip: &MeasuredTooltip,
    ) -> Result<()> {
        let (w, h) = size(tip, scale);
        let changed = !self.shown
            || self.shown_tip.as_ref() != Some(tip)
            || self.theme.as_ref() != Some(theme)
            || self.scale != scale;
        if changed {
            self.visual.set_shape(
                Vector2 {
                    x: w as f32,
                    y: h as f32,
                },
                Vector2 { x: 0.0, y: 0.0 },
                RADIUS * scale,
                None,
                0.0,
                false,
            )?;
            self.visual.resize_content(dev, w as f32, h as f32)?;
            draw_on(
                self.visual.content_surface(),
                &dev.dwrite,
                &self.text,
                theme,
                scale,
                |p| tip.draw(p),
            )?;
            self.shown_tip = Some(tip.clone());
            self.theme = Some(theme.clone());
            self.scale = scale;
        }
        unsafe {
            SetWindowPos(
                self.hwnd,
                Some(HWND_TOPMOST),
                at.0,
                at.1,
                w,
                h,
                SWP_NOACTIVATE | SWP_SHOWWINDOW,
            )?;
        }
        self.anchored = tip.anchor.is_some();
        self.shown = true;
        Ok(())
    }

    pub fn is_shown(&self) -> bool {
        self.shown
    }

    /// Moves the already drawn tooltip under `cursor` (screen pixels).
    /// Does not redraw: mouse moves within one tab only need this. A tooltip
    /// anchored under a tab-strip button stays where it is.
    pub fn move_to(&mut self, cursor: (i32, i32)) {
        if !self.shown || self.anchored {
            return;
        }
        let Some(tip) = self.shown_tip.as_ref() else {
            return;
        };
        let (w, h) = size(tip, self.scale);
        let (x, y) = place_at_cursor(cursor, self.scale);
        unsafe {
            let _ = SetWindowPos(
                self.hwnd,
                Some(HWND_TOPMOST),
                x,
                y,
                w,
                h,
                SWP_NOACTIVATE | SWP_SHOWWINDOW,
            );
        }
    }

    pub fn hide(&mut self) {
        if !self.shown {
            return;
        }
        unsafe {
            let _ = ShowWindow(self.hwnd, SW_HIDE);
        }
        self.shown = false;
    }
}

impl Drop for TooltipWindow {
    fn drop(&mut self) {
        unsafe {
            let _ = DestroyWindow(self.hwnd);
        }
    }
}
