//! Centre-screen alarm window.
//!
//! Calendar reminders, Todo due alarms and timer alarms are too easy to
//! miss in the notch, so they get their own topmost window in the middle
//! of the work area. It is shown without activating (the user's typing
//! stays where it was); clicking it activates it, after which Esc/Enter
//! and the button keys work. Nothing auto-dismisses: an alarm stays
//! until the user dismisses, opens its tab, or snoozes it.

use std::collections::VecDeque;
use std::sync::Once;

use windows::Foundation::Numerics::Vector2;
use windows::Win32::Foundation::{COLORREF, HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Input::KeyboardAndMouse::{VK_ESCAPE, VK_RETURN};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, GWLP_USERDATA, GetWindowLongPtrW, HWND_TOPMOST,
    IDC_HAND, LWA_ALPHA, LoadCursorW, PostMessageW, RegisterClassExW, SW_HIDE, SW_SHOWNOACTIVATE,
    SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE, SWP_SHOWWINDOW, SetLayeredWindowAttributes,
    SetWindowLongPtrW, SetWindowPos, ShowWindow, WM_CLOSE, WM_KEYDOWN, WM_LBUTTONUP, WM_MOUSEMOVE,
    WNDCLASSEXW, WS_EX_LAYERED, WS_EX_NOREDIRECTIONBITMAP, WS_EX_TOOLWINDOW, WS_EX_TOPMOST,
    WS_POPUP,
};
use windows::core::{PCWSTR, Result, w};

use crate::config::{Backdrop, Rgba, Theme};
use crate::events::WM_APP_ALERT;
use crate::i18n::{self, key};
use crate::layout::{RectF, RectI};
use crate::panels::PanelId;
use crate::render::device::RenderDevice;
use crate::render::island::IslandVisual;
use crate::ui::painter::{Align, Painter, TextCache, TextStyle, draw_on, text_scale};

const CLASS: PCWSTR = w!("ScrollPocket2Alert");
const WM_MOUSELEAVE: u32 = 0x02A3;
/// Transparent room around the card for its shadow (DIP).
const MARGIN: f32 = 28.0;
const CARD_W: f32 = 540.0;
const RADIUS: f32 = 22.0;
/// How long the snooze button puts an alarm off for.
pub const SNOOZE_MS: u64 = 10 * 60 * 1000;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AlertKind {
    Calendar,
    Todo,
    Timer,
    Sticky,
    Train,
    Tools,
}

impl AlertKind {
    pub fn glyph(self) -> char {
        match self {
            AlertKind::Calendar => '\u{E787}',
            AlertKind::Todo => '\u{E73A}',
            AlertKind::Timer => '\u{E916}',
            AlertKind::Sticky => '\u{E8C3}',
            AlertKind::Train => '\u{E7C0}',
            AlertKind::Tools => '\u{E90F}',
        }
    }

    pub fn panel(self) -> PanelId {
        match self {
            AlertKind::Calendar => PanelId::Calendar,
            AlertKind::Todo => PanelId::Todo,
            AlertKind::Timer => PanelId::Timer,
            AlertKind::Sticky => PanelId::Sticky,
            AlertKind::Train => PanelId::Train,
            AlertKind::Tools => PanelId::Tools,
        }
    }

    fn label(self) -> &'static str {
        match self {
            AlertKind::Calendar => i18n::text(key::ALERT_CALENDAR),
            AlertKind::Todo => i18n::text(key::ALERT_TODO),
            AlertKind::Timer => i18n::text(key::ALERT_TIMER),
            AlertKind::Sticky => i18n::text(key::ALERT_STICKY),
            AlertKind::Train => i18n::text(key::ALERT_TRAIN),
            AlertKind::Tools => i18n::text(key::ALERT_TOOLS),
        }
    }

    /// Kind colour, kept readable on the theme's surface.
    fn accent(self, theme: &Theme) -> Rgba {
        match (self, theme.is_light()) {
            (AlertKind::Calendar, _) => theme.accent,
            (AlertKind::Todo, true) => Rgba(0xB3, 0x26, 0x1E, 0xFF),
            (AlertKind::Todo, false) => Rgba(0xFF, 0x9E, 0x7A, 0xFF),
            (AlertKind::Timer, true) => Rgba(0x7A, 0x5A, 0x00, 0xFF),
            (AlertKind::Timer, false) => Rgba(0xFF, 0xD1, 0x66, 0xFF),
            (AlertKind::Sticky, true) => Rgba(0x7A, 0x5A, 0x00, 0xFF),
            (AlertKind::Sticky, false) => Rgba(0xFF, 0xD1, 0x66, 0xFF),
            (AlertKind::Train, true) => Rgba(0xB3, 0x26, 0x1E, 0xFF),
            (AlertKind::Train, false) => Rgba(0xFF, 0x9E, 0x7A, 0xFF),
            (AlertKind::Tools, true) => Rgba(0xB3, 0x26, 0x1E, 0xFF),
            (AlertKind::Tools, false) => Rgba(0xFF, 0x9E, 0x7A, 0xFF),
        }
    }
}

/// One alarm to say in the middle of the screen.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Alert {
    pub kind: AlertKind,
    pub title: String,
    /// The time or due moment, already worded for the language.
    pub when: String,
    /// Extra line (label, reminder kind); may be empty.
    pub detail: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AlertAction {
    Dismiss,
    Open,
    Snooze,
}

impl AlertAction {
    pub fn from_raw(raw: usize) -> Option<AlertAction> {
        match raw {
            1 => Some(AlertAction::Dismiss),
            2 => Some(AlertAction::Open),
            3 => Some(AlertAction::Snooze),
            _ => None,
        }
    }

    fn raw(self) -> usize {
        match self {
            AlertAction::Dismiss => 1,
            AlertAction::Open => 2,
            AlertAction::Snooze => 3,
        }
    }
}

/// Alarms waiting their turn. One shows at a time; the rest queue in
/// order and none is dropped. Snoozed alarms come back when due.
#[derive(Default)]
pub struct AlertQueue {
    current: Option<Alert>,
    waiting: VecDeque<Alert>,
    snoozed: Vec<(u64, Alert)>,
}

impl AlertQueue {
    pub fn push(&mut self, alert: Alert) {
        if self.current.as_ref() == Some(&alert)
            || self.waiting.contains(&alert)
            || self.snoozed.iter().any(|(_, a)| a == &alert)
        {
            return;
        }
        if self.current.is_none() {
            self.current = Some(alert);
        } else {
            self.waiting.push_back(alert);
        }
    }

    pub fn current(&self) -> Option<&Alert> {
        self.current.as_ref()
    }

    pub fn waiting_count(&self) -> usize {
        self.waiting.len()
    }

    /// The showing alarm is dealt with; the next one takes its place.
    pub fn advance(&mut self) -> Option<Alert> {
        let done = self.current.take();
        self.current = self.waiting.pop_front();
        done
    }

    /// Puts the showing alarm off until `now_ms + SNOOZE_MS`.
    pub fn snooze_current(&mut self, now_ms: u64) {
        if let Some(alert) = self.current.take() {
            self.snoozed.push((now_ms + SNOOZE_MS, alert));
            self.current = self.waiting.pop_front();
        }
    }

    /// Brings back snoozed alarms whose time has come. True when the
    /// showing alarm changed.
    pub fn promote_due(&mut self, now_ms: u64) -> bool {
        let before = self.current.clone();
        let mut due: Vec<Alert> = Vec::new();
        self.snoozed.retain(|(at, alert)| {
            if *at <= now_ms {
                due.push(alert.clone());
                false
            } else {
                true
            }
        });
        for alert in due {
            if self.current.is_none() {
                self.current = Some(alert);
            } else if self.current.as_ref() != Some(&alert) && !self.waiting.contains(&alert) {
                self.waiting.push_back(alert);
            }
        }
        self.current != before
    }

    /// When the next snoozed alarm returns, for arming a timer.
    pub fn next_snooze_ms(&self) -> Option<u64> {
        self.snoozed.iter().map(|(at, _)| *at).min()
    }
}

/// Rough line count for `text` at `size` in `width`, counting wide
/// glyphs double. Only sizes the card; the painter wraps for real.
fn est_lines(text: &str, size: f32, width: f32) -> usize {
    if text.trim().is_empty() {
        return 0;
    }
    let mut lines = 1usize;
    let mut used = 0.0f32;
    for ch in text.chars() {
        if ch == '\n' {
            lines += 1;
            used = 0.0;
            continue;
        }
        let w = if (ch as u32) >= 0x1100 {
            size
        } else {
            size * 0.52
        };
        if used + w > width && used > 0.0 {
            lines += 1;
            used = w;
        } else {
            used += w;
        }
    }
    lines
}

/// Card size (DIP) for an alert at the app-wide text size. Long titles
/// wrap to at most three lines and details to two, so the card never
/// grows past a readable size.
pub fn card_size(alert: &Alert, scale: f32) -> (f32, f32) {
    let text_w = CARD_W - 48.0 - 76.0;
    let title_lines = est_lines(&alert.title, 23.0 * scale, text_w).clamp(1, 3);
    let detail_lines = est_lines(&alert.detail, 13.5 * scale, text_w).min(2);
    let h = 34.0
        + 20.0 * scale
        + 10.0
        + title_lines as f32 * 30.0 * scale
        + 8.0
        + 22.0 * scale
        + if detail_lines > 0 {
            6.0 + detail_lines as f32 * 19.0 * scale
        } else {
            0.0
        }
        + 22.0
        + 42.0 * scale.max(1.0)
        + 26.0;
    (CARD_W, h.clamp(216.0, 380.0))
}

/// Top-left (physical px) centring a `w`×`h` window in `work`.
pub fn centred_in(work: RectI, w: i32, h: i32) -> (i32, i32) {
    (
        work.left + (work.width() - w) / 2,
        work.top + (work.height() - h) / 2,
    )
}

struct Layout {
    card: RectF,
    buttons: [(AlertAction, RectF); 3],
}

fn layout(alert: &Alert, scale: f32) -> Layout {
    let (w, h) = card_size(alert, scale);
    let card = RectF {
        x: MARGIN,
        y: MARGIN,
        w,
        h,
    };
    let button_h = 42.0 * scale.max(1.0);
    let y = card.y + card.h - 26.0 - button_h;
    let gap = 10.0;
    let total_w = card.w - 48.0;
    // Snooze and Open share the left; Dismiss is the wide primary.
    let dismiss_w = (total_w * 0.34).max(128.0);
    let other_w = (total_w - dismiss_w - 2.0 * gap) / 2.0;
    let mut x = card.x + 24.0;
    let mut rect = |width: f32| {
        let r = RectF {
            x,
            y,
            w: width,
            h: button_h,
        };
        x += width + gap;
        r
    };
    Layout {
        card,
        buttons: [
            (AlertAction::Snooze, rect(other_w)),
            (AlertAction::Open, rect(other_w)),
            (AlertAction::Dismiss, rect(dismiss_w)),
        ],
    }
}

fn faint(c: Rgba, a: u8) -> Rgba {
    Rgba(c.0, c.1, c.2, a)
}

/// The card background: the theme tint, made opaque enough to stand
/// out over any window behind it. Light stays exactly #EEEEEE.
fn card_bg(theme: &Theme) -> Rgba {
    if theme.is_light() {
        Rgba(0xEE, 0xEE, 0xEE, 0xFF)
    } else {
        Rgba(
            theme.tint.0,
            theme.tint.1,
            theme.tint.2,
            theme.tint.3.max(0xF4),
        )
    }
}

fn button_label(action: AlertAction) -> String {
    match action {
        AlertAction::Dismiss => i18n::text(key::ALERT_DISMISS).to_string(),
        AlertAction::Open => i18n::text(key::ALERT_OPEN).to_string(),
        AlertAction::Snooze => i18n::fill(key::ALERT_SNOOZE, &[("minutes", "10")]),
    }
}

fn draw(p: &mut Painter, alert: &Alert, waiting: usize, hover: Option<AlertAction>) {
    let theme = p.theme.clone();
    let scale = text_scale();
    let lay = layout(alert, scale);
    let card = lay.card;
    let accent = alert.kind.accent(&theme);

    // Shadow, then the card, then a kind-coloured edge along the top.
    for (dy, alpha) in [(10.0, 0x38), (5.0, 0x30), (2.0, 0x28)] {
        p.round_rect(
            RectF {
                y: card.y + dy,
                ..card
            },
            RADIUS,
            Rgba(0, 0, 0, alpha),
        );
    }
    p.round_rect(card, RADIUS, card_bg(&theme));
    p.round_rect_stroke(card, RADIUS, 1.0, faint(accent, 0x8C));
    p.round_rect(
        RectF {
            x: card.x + 24.0,
            y: card.y + 12.0,
            w: card.w - 48.0,
            h: 5.0,
        },
        2.5,
        accent,
    );

    let pad = 24.0;
    let tile = RectF {
        x: card.x + pad,
        y: card.y + 30.0,
        w: 56.0,
        h: 56.0,
    };
    p.round_rect(tile, 16.0, faint(accent, 0x2E));
    p.icon(alert.kind.glyph(), tile, 28.0, accent);

    let text_x = tile.x + tile.w + 20.0;
    let text_w = card.x + card.w - pad - text_x;
    let mut y = card.y + 30.0;
    // Kind label, with the queue count at the right when more wait.
    p.text(
        alert.kind.label(),
        RectF {
            x: text_x,
            y,
            w: text_w,
            h: 20.0 * scale,
        },
        &TextStyle {
            size: 12.5,
            weight: 700,
            color: accent,
            ..TextStyle::default()
        },
    );
    if waiting > 0 {
        p.text(
            &i18n::fill(key::ALERT_WAITING, &[("count", &waiting.to_string())]),
            RectF {
                x: text_x,
                y,
                w: text_w,
                h: 20.0 * scale,
            },
            &TextStyle {
                size: 12.0,
                weight: 600,
                color: theme.subtext,
                align: Align::Right,
                ..TextStyle::default()
            },
        );
    }
    y += 20.0 * scale + 6.0;
    let title_lines = est_lines(&alert.title, 23.0 * scale, text_w).clamp(1, 3);
    p.text(
        &alert.title,
        RectF {
            x: text_x,
            y,
            w: text_w,
            h: title_lines as f32 * 30.0 * scale,
        },
        &TextStyle {
            size: 23.0,
            weight: 700,
            color: theme.text,
            ellipsis: false,
            ..TextStyle::default()
        },
    );
    y += title_lines as f32 * 30.0 * scale + 6.0;
    p.text(
        &alert.when,
        RectF {
            x: text_x,
            y,
            w: text_w,
            h: 22.0 * scale,
        },
        &TextStyle {
            size: 15.0,
            weight: 600,
            color: theme.text,
            ..TextStyle::default()
        },
    );
    y += 22.0 * scale;
    if !alert.detail.trim().is_empty() {
        let detail_lines = est_lines(&alert.detail, 13.5 * scale, text_w).min(2);
        p.text(
            &alert.detail,
            RectF {
                x: text_x,
                y: y + 4.0,
                w: text_w,
                h: detail_lines as f32 * 19.0 * scale,
            },
            &TextStyle {
                size: 13.5,
                weight: 400,
                color: theme.subtext,
                ellipsis: false,
                ..TextStyle::default()
            },
        );
    }

    for (action, rect) in lay.buttons {
        let primary = action == AlertAction::Dismiss;
        let hovered = hover == Some(action);
        let fill = if primary {
            if hovered { accent } else { faint(accent, 0xE6) }
        } else if hovered {
            faint(theme.text, 0x30)
        } else {
            faint(theme.text, 0x1C)
        };
        p.round_rect(rect, 11.0, fill);
        if !primary {
            p.round_rect_stroke(rect, 11.0, 1.0, faint(theme.text, 0x2A));
        }
        p.text(
            &button_label(action),
            rect,
            &TextStyle {
                size: 13.5,
                weight: 600,
                color: if primary {
                    crate::config::ink_on(accent)
                } else {
                    theme.text
                },
                align: Align::Center,
                ..TextStyle::default()
            },
        );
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
            hCursor: LoadCursorW(None, IDC_HAND).unwrap_or_default(),
            lpszClassName: CLASS,
            ..Default::default()
        };
        RegisterClassExW(&wc);
    });
}

fn post(hwnd: HWND, action: AlertAction) {
    let island = HWND(unsafe { GetWindowLongPtrW(hwnd, GWLP_USERDATA) } as *mut _);
    if !island.0.is_null() {
        unsafe {
            let _ = PostMessageW(Some(island), WM_APP_ALERT, WPARAM(action.raw()), LPARAM(0));
        }
    }
}

/// Mouse and keys are forwarded to the island window, which owns the
/// queue. Coordinates ride in lParam as client pixels; hover uses the
/// reserved action value 0.
unsafe extern "system" fn wndproc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    unsafe {
        match msg {
            WM_LBUTTONUP | WM_MOUSEMOVE => {
                let island = HWND(GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *mut _);
                if !island.0.is_null() {
                    let code = if msg == WM_LBUTTONUP { 10 } else { 11 };
                    let _ = PostMessageW(Some(island), WM_APP_ALERT, WPARAM(code), lp);
                }
                LRESULT(0)
            }
            WM_MOUSELEAVE => {
                let island = HWND(GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *mut _);
                if !island.0.is_null() {
                    let _ = PostMessageW(Some(island), WM_APP_ALERT, WPARAM(11), LPARAM(-1));
                }
                LRESULT(0)
            }
            WM_KEYDOWN => {
                let action = match wp.0 as u16 {
                    k if k == VK_ESCAPE.0 || k == VK_RETURN.0 => Some(AlertAction::Dismiss),
                    0x4F => Some(AlertAction::Open),   // O
                    0x53 => Some(AlertAction::Snooze), // S
                    _ => None,
                };
                if let Some(action) = action {
                    post(hwnd, action);
                    LRESULT(0)
                } else {
                    DefWindowProcW(hwnd, msg, wp, lp)
                }
            }
            WM_CLOSE => {
                post(hwnd, AlertAction::Dismiss);
                LRESULT(0)
            }
            _ => DefWindowProcW(hwnd, msg, wp, lp),
        }
    }
}

pub struct AlertWindow {
    hwnd: HWND,
    visual: IslandVisual,
    text: TextCache,
    shown: Option<(Alert, usize)>,
    hover: Option<AlertAction>,
    scale: f32,
    size_dip: (f32, f32),
}

impl AlertWindow {
    pub fn new(dev: &RenderDevice, island: HWND) -> Result<AlertWindow> {
        register_class();
        let ex = WS_EX_TOOLWINDOW | WS_EX_TOPMOST | WS_EX_NOREDIRECTIONBITMAP | WS_EX_LAYERED;
        let hwnd = unsafe {
            CreateWindowExW(
                ex,
                CLASS,
                w!("ScrollPocket2 alarm"),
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
            SetWindowLongPtrW(hwnd, GWLP_USERDATA, island.0 as isize);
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
        Ok(AlertWindow {
            hwnd,
            visual,
            text: TextCache::default(),
            shown: None,
            hover: None,
            scale: 1.0,
            size_dip: (0.0, 0.0),
        })
    }

    pub fn is_shown(&self) -> bool {
        self.shown.is_some()
    }

    /// Shows `alert` centred in `work` (physical px) at `scale`, on top
    /// of everything and without taking focus.
    pub fn show(
        &mut self,
        dev: &RenderDevice,
        theme: &Theme,
        work: RectI,
        scale: f32,
        alert: &Alert,
        waiting: usize,
    ) -> Result<()> {
        let (card_w, card_h) = card_size(alert, text_scale());
        let size_dip = (card_w + 2.0 * MARGIN, card_h + 2.0 * MARGIN);
        let w = (size_dip.0 * scale).round().max(1.0) as i32;
        let h = (size_dip.1 * scale).round().max(1.0) as i32;
        let (x, y) = centred_in(work, w, h);
        self.scale = scale;
        self.size_dip = size_dip;
        self.shown = Some((alert.clone(), waiting));
        self.hover = None;
        self.redraw(dev, theme)?;
        unsafe {
            SetWindowPos(
                self.hwnd,
                Some(HWND_TOPMOST),
                x,
                y,
                w,
                h,
                SWP_NOACTIVATE | SWP_SHOWWINDOW,
            )?;
            let _ = ShowWindow(self.hwnd, SW_SHOWNOACTIVATE);
        }
        Ok(())
    }

    fn redraw(&mut self, dev: &RenderDevice, theme: &Theme) -> Result<()> {
        let Some((alert, waiting)) = self.shown.clone() else {
            return Ok(());
        };
        let (w, h) = (self.size_dip.0 * self.scale, self.size_dip.1 * self.scale);
        self.visual.set_shape(
            Vector2 { x: w, y: h },
            Vector2 { x: 0.0, y: 0.0 },
            0.0,
            None,
            0.0,
            false,
        )?;
        self.visual.resize_content(dev, w, h)?;
        let hover = self.hover;
        draw_on(
            self.visual.content_surface(),
            &dev.dwrite,
            &self.text,
            theme,
            self.scale,
            |p| draw(p, &alert, waiting, hover),
        )
    }

    /// Hover from client pixels; redraws only when the button changes.
    pub fn hover_at(&mut self, dev: &RenderDevice, theme: &Theme, px: i32, py: i32) {
        let Some((alert, _)) = self.shown.clone() else {
            return;
        };
        let (x, y) = (px as f32 / self.scale, py as f32 / self.scale);
        let lay = layout(&alert, text_scale());
        let hover = lay
            .buttons
            .iter()
            .find(|(_, r)| r.contains(x, y))
            .map(|(a, _)| *a);
        if hover != self.hover {
            self.hover = hover;
            let _ = self.redraw(dev, theme);
        }
    }

    pub fn clear_hover(&mut self, dev: &RenderDevice, theme: &Theme) {
        if self.hover.take().is_some() {
            let _ = self.redraw(dev, theme);
        }
    }

    /// The button at client pixels, if any.
    pub fn action_at(&self, px: i32, py: i32) -> Option<AlertAction> {
        let (alert, _) = self.shown.as_ref()?;
        let (x, y) = (px as f32 / self.scale, py as f32 / self.scale);
        layout(alert, text_scale())
            .buttons
            .iter()
            .find(|(_, r)| r.contains(x, y))
            .map(|(a, _)| *a)
    }

    /// Back on top after another window came forward, without focus.
    pub fn reassert_topmost(&self) {
        if self.shown.is_some() {
            unsafe {
                let _ = SetWindowPos(
                    self.hwnd,
                    Some(HWND_TOPMOST),
                    0,
                    0,
                    0,
                    0,
                    SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_SHOWWINDOW,
                );
            }
        }
    }

    pub fn hide(&mut self) {
        if self.shown.take().is_some() {
            self.hover = None;
            unsafe {
                let _ = ShowWindow(self.hwnd, SW_HIDE);
            }
        }
    }
}

impl Drop for AlertWindow {
    fn drop(&mut self) {
        unsafe {
            let _ = DestroyWindow(self.hwnd);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn alert(title: &str) -> Alert {
        Alert {
            kind: AlertKind::Calendar,
            title: title.into(),
            when: "12/17 09:00".into(),
            detail: String::new(),
        }
    }

    #[test]
    fn queue_shows_one_and_keeps_the_rest_in_order() {
        let mut q = AlertQueue::default();
        q.push(alert("a"));
        q.push(alert("b"));
        q.push(alert("c"));
        q.push(alert("b")); // duplicate: not queued twice
        assert_eq!(q.current().unwrap().title, "a");
        assert_eq!(q.waiting_count(), 2);
        q.advance();
        assert_eq!(q.current().unwrap().title, "b");
        q.advance();
        assert_eq!(q.current().unwrap().title, "c");
        q.advance();
        assert!(q.current().is_none());
    }

    #[test]
    fn snoozed_alarm_returns_and_is_not_lost() {
        let mut q = AlertQueue::default();
        q.push(alert("a"));
        q.push(alert("b"));
        q.snooze_current(1_000);
        assert_eq!(q.current().unwrap().title, "b");
        assert_eq!(q.next_snooze_ms(), Some(1_000 + SNOOZE_MS));
        assert!(!q.promote_due(1_000 + SNOOZE_MS - 1));
        q.advance();
        assert!(q.promote_due(1_000 + SNOOZE_MS));
        assert_eq!(q.current().unwrap().title, "a");
    }

    #[test]
    fn centred_in_work_area_with_negative_coordinates() {
        let work = RectI {
            left: -1920,
            top: 0,
            right: 0,
            bottom: 1040,
        };
        assert_eq!(centred_in(work, 600, 300), (-1260, 370));
        let work = RectI {
            left: 0,
            top: 0,
            right: 2560,
            bottom: 1400,
        };
        assert_eq!(centred_in(work, 596, 300), (982, 550));
    }

    #[test]
    fn long_titles_grow_the_card_but_stay_bounded() {
        let short = card_size(&alert("회의"), 1.15);
        let long = card_size(&alert("아주 긴 제목입니다 ".repeat(12).as_str()), 1.3);
        assert!(long.1 > short.1);
        assert!(long.1 <= 380.0);
        assert_eq!(long.0, CARD_W);
    }

    #[test]
    fn buttons_fit_inside_the_card() {
        let a = alert("회의");
        for scale in [1.0, 1.15, 1.3] {
            let lay = layout(&a, scale);
            for (_, r) in lay.buttons {
                assert!(r.x >= lay.card.x + 24.0);
                assert!(r.x + r.w <= lay.card.x + lay.card.w - 24.0 + 0.01);
                assert!(r.y + r.h <= lay.card.y + lay.card.h - 26.0 + 0.01);
            }
        }
    }

    #[test]
    fn kind_accents_read_on_light_and_dark() {
        let light = Theme {
            tint: Rgba(0xEE, 0xEE, 0xEE, 0xFF),
            accent: crate::config::MAIN_COLOR_LIGHT,
            ..Theme::default()
        };
        let dark = Theme {
            tint: Rgba(0x2B, 0x2B, 0x2E, 0xFF),
            ..Theme::default()
        };
        for kind in [AlertKind::Calendar, AlertKind::Todo, AlertKind::Timer] {
            assert!(
                crate::config::contrast_ratio(kind.accent(&light), card_bg(&light)) >= 3.0,
                "{kind:?} on light"
            );
            assert!(
                crate::config::contrast_ratio(kind.accent(&dark), card_bg(&dark)) >= 3.0,
                "{kind:?} on dark"
            );
        }
        assert_eq!(card_bg(&light), Rgba(0xEE, 0xEE, 0xEE, 0xFF));
    }
}
