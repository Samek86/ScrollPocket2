//! The Settings window: a normal app window with an opaque dark background,
//! a sidebar of pages and switch / choice / slider rows. Every change is
//! written straight into config.toml, which the island already watches, so
//! it applies live.

use std::cell::{Cell, RefCell};
use std::path::PathBuf;
use std::sync::mpsc::{Receiver, Sender, channel};

use windows::Foundation::Numerics::Vector2;
use windows::UI::Composition::Desktop::DesktopWindowTarget;
use windows::UI::Composition::{CompositionDrawingSurface, CompositionStretch, SpriteVisual};
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows::Win32::Graphics::Direct2D::ID2D1SvgDocument;
use windows::Win32::Graphics::Gdi::{
    GetMonitorInfoW, MONITOR_DEFAULTTONEAREST, MONITORINFO, MonitorFromWindow, ScreenToClient,
};
use windows::Win32::Graphics::Dwm::{DWMWA_USE_IMMERSIVE_DARK_MODE, DwmSetWindowAttribute};
use windows::Win32::System::Com::{
    CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED, CoCreateInstance, CoInitializeEx, CoTaskMemFree,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::WinRT::Composition::ICompositorDesktopInterop;
use windows::Win32::UI::HiDpi::{GetDpiForMonitor, GetDpiForWindow, MDT_EFFECTIVE_DPI};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    ReleaseCapture, SetCapture, TME_LEAVE, TRACKMOUSEEVENT, TrackMouseEvent, VIRTUAL_KEY, VK_BACK,
    VK_DELETE, VK_ESCAPE,
};
use windows::Win32::UI::Shell::{
    Common::COMDLG_FILTERSPEC, FOS_FILEMUSTEXIST, FOS_FORCEFILESYSTEM, FOS_PATHMUSTEXIST,
    FOS_PICKFOLDERS, FileOpenDialog, IFileOpenDialog, SIGDN_FILESYSPATH, ShellExecuteW,
};
use windows::Win32::UI::WindowsAndMessaging::{
    CS_HREDRAW, CS_VREDRAW, HTCLIENT, KillTimer, PostMessageW, SetTimer, WM_APP, WM_TIMER,
    HWND_NOTOPMOST, HWND_TOPMOST, SWP_NOMOVE, SWP_NOSIZE, CW_USEDEFAULT, CreateWindowExW,
    DefWindowProcW, DestroyWindow, GWLP_USERDATA, GetClientRect, GetCursorPos, GetSystemMetrics,
    GetWindowLongPtrW, HICON, IDC_ARROW, IMAGE_ICON, IsIconic, LR_DEFAULTCOLOR, LoadCursorW,
    LoadIconW, LoadImageW, IsZoomed, MINMAXINFO, SM_CXSMICON, SM_CYSMICON, RegisterClassExW, SW_RESTORE,
    SW_SHOWNORMAL, SWP_NOACTIVATE, SWP_NOZORDER, GetWindowRect, SetForegroundWindow,
    SetWindowLongPtrW,
    SetWindowPos, ShowWindow, WM_ACTIVATE, WM_CHAR, WM_CLOSE, WM_DPICHANGED, WM_GETMINMAXINFO,
    WM_IME_COMPOSITION, WM_IME_ENDCOMPOSITION, WM_IME_STARTCOMPOSITION, WM_KEYDOWN,
    WM_LBUTTONDOWN, WM_MOUSEWHEEL, WM_NCDESTROY, WM_SETCURSOR, WM_SIZE, WM_SYSKEYDOWN,
    WNDCLASSEXW, WS_EX_NOREDIRECTIONBITMAP, WS_OVERLAPPEDWINDOW, WM_LBUTTONUP, WM_MOUSEMOVE,
};
use windows::core::{BOOL, HSTRING, Interface, PCWSTR, Result, w};

use super::calendars::{self, CalHit, PROVIDERS};
use super::edit::{toml_array, toml_string};
use crate::calendar::feeds::{self, Check};
use super::model::{
    Control, Page, PageId, Row, move_tab, pages_for, shortcut_conflicts, shortcut_label_key,
    slider_toml, slider_value, toggle_panel,
};
use super::palette::Palette;
use crate::window::hotkeys::{self, Hotkey, Job};
use crate::config::{self, Config, Rgba, Theme, DEFAULT_ISLAND_POSITION};
use crate::i18n::{self, key};
use crate::import::{ImportReport, SourceKind};
use crate::layout::{RectF, RectI};
use crate::log;
use crate::render::device::RenderDevice;
use crate::ui::painter::{
    Align, Painter, TextCache, TextStyle, draw_label_button, draw_on,
    label_button_width_for,
};
use crate::events::{AppEvent, EventSender};
use crate::team::{self, Connection};
use crate::ui::field::{Field, joined_char};
use crate::ui::cursor::CursorKind;
use crate::ui::tooltip::{MeasuredTooltip, Tooltip, place_at_cursor};
use crate::window::tooltip::TooltipWindow;

const CLASS: PCWSTR = w!("ScrollPocket2Settings");
const WM_MOUSELEAVE: u32 = 0x02A3;
const START_W: f32 = 940.0;
const START_H: f32 = 660.0;
const MIN_W: f32 = 780.0;
const MIN_H: f32 = 520.0;
const SIDEBAR_W: f32 = 232.0;
const PAD: f32 = 28.0;
const TOP: f32 = 78.0;
const ROW_GAP: f32 = 8.0;
const WHEEL_STEP: f32 = 60.0;
const LOGO_SVG: &str = include_str!("../../res/scrollpocket2.svg");

fn faint(text: Rgba, a: u8) -> Rgba {
    Rgba(text.0, text.1, text.2, a)
}

/// Secondary text: `faint` with the alpha floored on a light background
/// so descriptions stay at WCAG AA (see `palette::secondary_alpha`).
fn secondary(p: &Painter, a: u8) -> Rgba {
    faint(p.theme.text, super::palette::secondary_alpha(p.theme.is_light(), a))
}

thread_local! {
    /// The open window, so the tray brings it forward instead of opening a second.
    static OPEN: Cell<isize> = const { Cell::new(0) };
    /// The island's event channel, for handing an approved update to the
    /// app (it owns closing panels and quitting).
    static EVENT_TX: RefCell<Option<EventSender>> = const { RefCell::new(None) };
}

/// Called once by the app so Settings can hand work back to it.
pub fn set_event_sender(tx: EventSender) {
    EVENT_TX.with(|slot| *slot.borrow_mut() = Some(tx));
}

#[derive(Clone, Debug)]
enum Hit {
    Nav(usize),
    Toggle(&'static str, &'static str, bool),
    Choice(&'static str, &'static str, &'static str),
    Slider(usize, RectF),
    Panel(&'static str, bool),
    ResetPosition,
    MoveTab(&'static str, isize),
    Theme(String),
    OpenData,
    OpenConfig,
    ImportBackup(ImportPick),
    Cal(CalHit),
    TeamRootFocus,
    TeamRootBrowse,
    TeamRootApply,
    Shortcut(Job),
    ResetShortcut(Job),
    UpdateCheck,
    BridgeCopy,
    BridgeRegenerate,
    UpdateInstall,
    UpdateSkip,
    UpdateNotes,
}

/// 取り込み元の選び方。
#[derive(Clone, Copy, Debug)]
enum ImportPick {
    Folder,
    Zip,
}

/// Looks again while a calendar link is being checked.
const TIMER_CHECK: usize = 1;
const CHECK_MS: u32 = 250;
/// 取り込みスレッドが終わった合図（この設定ウィンドウ宛て）。
const WM_IMPORT_DONE: u32 = WM_APP + 20;
/// The team folder check finished (the path may be on a file server).
const WM_TEAM_STATUS: u32 = WM_APP + 21;
/// A manual update check finished.
const WM_UPDATE_DONE: u32 = WM_APP + 22;

struct Win {
    hwnd: HWND,
    dev: RenderDevice,
    _target: DesktopWindowTarget,
    content: SpriteVisual,
    surface: CompositionDrawingSurface,
    text: TextCache,
    /// The sidebar logo; the inner `None` means it could not be loaded.
    logo: Cell<Option<Option<ID2D1SvgDocument>>>,
    pages: Vec<Page>,
    page: usize,
    cfg: Config,
    hits: Vec<(RectF, Hit)>,
    scroll: f32,
    /// Slider being dragged: (row index, track, value shown).
    drag: Option<(usize, RectF, f32)>,
    /// Whose steps "Your calendars" shows.
    provider: usize,
    /// 初代バックアップ取り込みの結果を待つ。
    import_tx: Sender<ImportOutcome>,
    import_rx: Receiver<ImportOutcome>,
    import_running: bool,
    import_status: Option<String>,
    /// Root path being typed; committed with Apply or Enter.
    team_root: Field,
    /// First half of a surrogate pair typed into the team folder field.
    team_half_char: Option<u16>,
    team_drag: bool,
    /// The IME is composing: its keys must not reach the field.
    ime_composing: bool,
    team_status: Connection,
    team_checking: bool,
    team_status_key: Option<(bool, String)>,
    team_generation: u64,
    team_tx: Sender<(u64, Connection)>,
    team_rx: Receiver<(u64, Connection)>,
    update_checking: bool,
    bridge_copied: bool,
    update_status: Option<String>,
    update_release: Option<crate::update::ReleaseInfo>,
    update_tx: Sender<crate::update::CheckOutcome>,
    update_rx: Receiver<crate::update::CheckOutcome>,
    /// Shortcut row waiting for a key combination.
    capturing: Option<Job>,
    /// What the last assignment did, shown above the rows.
    shortcut_notice: Option<String>,
    /// Truncated row descriptions from the last draw: hovering one shows
    /// the full text in a tooltip. Short descriptions are not recorded.
    desc_tips: Vec<(RectF, String)>,
    tooltip: Option<TooltipWindow>,
    /// The description the tooltip is currently showing, if any.
    hover_desc: Option<String>,
    /// Pointer position in client DIPs and screen pixels.
    cursor: Option<(f32, f32)>,
    cursor_screen: (i32, i32),
    /// Set by scrolling / page changes so a tooltip does not reappear
    /// under a stationary pointer; the next mouse move clears it.
    tooltip_suppressed: bool,
    scale: f32,
    size: (f32, f32),
}

/// 取り込みスレッドから設定ウィンドウへ渡す結果。
enum ImportOutcome {
    Finished(std::result::Result<ImportReport, String>),
    Cancelled,
}

/// Opens the Settings window, or brings it forward if it is already open.
/// This is the tray / hotkey / second-instance path; it does not move an
/// already-open window.
pub fn open(dev: &RenderDevice) {
    open_inner(dev, None);
}

/// Opens Settings from the pocket's own settings button: the window is
/// centred on the monitor the pocket window is on (never the cursor or
/// the primary monitor), and an already-open window moves there too.
pub fn open_on_pocket_monitor(dev: &RenderDevice, pocket: HWND) {
    open_inner(dev, monitor_work_area(pocket));
}

fn open_inner(dev: &RenderDevice, place: Option<(RectI, f32)>) {
    let open = OPEN.with(|o| o.get());
    if open != 0 {
        let h = HWND(open as *mut _);
        unsafe {
            if IsIconic(h).as_bool() || (place.is_some() && IsZoomed(h).as_bool()) {
                let _ = ShowWindow(h, SW_RESTORE);
            }
            if let Some((work, scale)) = place {
                centre_existing(h, work, scale);
            }
            raise(h);
            // Crossing to a monitor with another DPI makes Windows suggest
            // its own rectangle (WM_DPICHANGED); centre once more so the
            // final position is the pocket monitor's centre.
            if let Some((work, scale)) = place {
                centre_existing(h, work, scale);
            }
        }
        return;
    }
    if let Err(e) = create(dev, place) {
        log::debug(&format!("settings window failed: {e}"));
    }
}

/// The work area and DPI scale of the monitor `hwnd` is on.
fn monitor_work_area(hwnd: HWND) -> Option<(RectI, f32)> {
    unsafe {
        let monitor = MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST);
        let mut info = MONITORINFO {
            cbSize: size_of::<MONITORINFO>() as u32,
            ..Default::default()
        };
        if !GetMonitorInfoW(monitor, &mut info).as_bool() {
            return None;
        }
        let (mut dpi_x, mut dpi_y) = (96u32, 96u32);
        let _ = GetDpiForMonitor(monitor, MDT_EFFECTIVE_DPI, &mut dpi_x, &mut dpi_y);
        let work = info.rcWork;
        Some((
            RectI {
                left: work.left,
                top: work.top,
                right: work.right,
                bottom: work.bottom,
            },
            dpi_x.max(1) as f32 / 96.0,
        ))
    }
}

/// A `width_dip`×`height_dip` window centred in `work` at `scale`, clamped
/// so it never leaves the work area. Negative monitor coordinates are
/// ordinary values here.
fn centred_window_rect(work: RectI, width_dip: f32, height_dip: f32, scale: f32) -> RectI {
    let scale = if scale.is_finite() && scale > 0.0 { scale } else { 1.0 };
    let work_w = work.width().max(0);
    let work_h = work.height().max(0);
    let w = ((width_dip.max(0.0) * scale).round() as i32).clamp(0, work_w);
    let h = ((height_dip.max(0.0) * scale).round() as i32).clamp(0, work_h);
    let left = work.left + (work_w - w) / 2;
    let top = work.top + (work_h - h) / 2;
    RectI {
        left,
        top,
        right: left + w,
        bottom: top + h,
    }
}

/// Moves an already-open Settings window to the centre of `work`, keeping
/// its size in DIPs across a DPI change.
fn centre_existing(hwnd: HWND, work: RectI, scale: f32) {
    unsafe {
        let mut rect = RECT::default();
        if GetWindowRect(hwnd, &mut rect).is_err() {
            return;
        }
        let old_scale = (GetDpiForWindow(hwnd).max(1) as f32 / 96.0).max(0.01);
        let width_dip = (rect.right - rect.left) as f32 / old_scale;
        let height_dip = (rect.bottom - rect.top) as f32 / old_scale;
        let placed = centred_window_rect(work, width_dip, height_dip, scale);
        let _ = SetWindowPos(
            hwnd,
            None,
            placed.left,
            placed.top,
            placed.width(),
            placed.height(),
            SWP_NOZORDER | SWP_NOACTIVATE,
        );
    }
}

/// Something it shows has changed elsewhere.
pub fn refresh() {
    if let Some(w) = state(HWND(OPEN.get() as *mut _)) {
        w.redraw();
    }
}

/// The settings themselves mean something else now.
pub fn reread() {
    if let Some(w) = state(HWND(OPEN.get() as *mut _)) {
        w.cfg = read_config();
        w.pages = pages_for(&w.cfg);
        w.apply_titlebar();
        w.redraw();
    }
}

fn create(dev: &RenderDevice, place: Option<(RectI, f32)>) -> Result<()> {
    unsafe {
        let instance = GetModuleHandleW(None)?;
        let wc = WNDCLASSEXW {
            cbSize: size_of::<WNDCLASSEXW>() as u32,
            style: CS_HREDRAW | CS_VREDRAW,
            lpfnWndProc: Some(wndproc),
            hInstance: instance.into(),
            hCursor: LoadCursorW(None, IDC_ARROW)?,
            // The app icon (resource 1) on the title bar and window switcher.
            hIcon: LoadIconW(Some(instance.into()), PCWSTR(1 as _)).unwrap_or_default(),
            hIconSm: LoadImageW(Some(instance.into()), PCWSTR(1 as _), IMAGE_ICON, GetSystemMetrics(SM_CXSMICON), GetSystemMetrics(SM_CYSMICON), LR_DEFAULTCOLOR)
                .map(|h| HICON(h.0))
                .unwrap_or_default(),
            lpszClassName: CLASS,
            ..Default::default()
        };
        RegisterClassExW(&wc);
        let hwnd = CreateWindowExW(
            WS_EX_NOREDIRECTIONBITMAP,
            CLASS,
            w!("ScrollPocket2 Settings"),
            WS_OVERLAPPEDWINDOW,
            CW_USEDEFAULT,
            CW_USEDEFAULT,
            START_W as i32,
            START_H as i32,
            None,
            None,
            Some(instance.into()),
            None,
        )?;
        // From the pocket button, centre on the pocket's monitor before
        // the window is shown, so it never flashes on another monitor.
        let scale = match place {
            Some((work, scale)) => {
                let placed = centred_window_rect(work, START_W, START_H, scale);
                let _ = SetWindowPos(
                    hwnd,
                    None,
                    placed.left,
                    placed.top,
                    placed.width(),
                    placed.height(),
                    SWP_NOZORDER | SWP_NOACTIVATE,
                );
                scale
            }
            None => {
                let scale = GetDpiForWindow(hwnd) as f32 / 96.0;
                let _ = SetWindowPos(hwnd, None, 0, 0, (START_W * scale) as i32, (START_H * scale) as i32, SWP_NOZORDER | SWP_NOACTIVATE | SWP_NOMOVE);
                scale
            }
        };
        let win = Win::new(hwnd, dev.clone(), scale)?;
        win.apply_titlebar();
        SetWindowLongPtrW(hwnd, GWLP_USERDATA, Box::into_raw(Box::new(win)) as isize);
        OPEN.with(|o| o.set(hwnd.0 as isize));
        let _ = ShowWindow(hwnd, SW_SHOWNORMAL);
        raise(hwnd);
        if let Some(w) = state(hwnd) {
            w.layout();
        }
    }
    Ok(())
}

/// Brings the window to the front. Windows may refuse focus to a process
/// the user isn't using, so it is also lifted in the z-order directly.
pub fn raise(h: HWND) {
    unsafe {
        let _ = SetWindowPos(h, Some(HWND_TOPMOST), 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE);
        let _ = SetWindowPos(h, Some(HWND_NOTOPMOST), 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE);
        let _ = SetForegroundWindow(h);
    }
}

/// Dark title bar for dark themes, light for light ones. The window paints
/// its own opaque background.
pub fn glass(hwnd: HWND, light: bool) {
    unsafe {
        let dark = BOOL(if light { 0 } else { 1 });
        let _ = DwmSetWindowAttribute(hwnd, DWMWA_USE_IMMERSIVE_DARK_MODE, (&dark as *const BOOL).cast(), size_of::<BOOL>() as u32);
    }
}

fn state(hwnd: HWND) -> Option<&'static mut Win> {
    let p = unsafe { GetWindowLongPtrW(hwnd, GWLP_USERDATA) } as *mut Win;
    // SAFETY: set from Box::into_raw in `create`, cleared in WM_NCDESTROY; only
    // this window's procedure (one UI thread) touches it.
    unsafe { p.as_mut() }
}

extern "system" fn wndproc(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    if msg == WM_NCDESTROY {
        let p = unsafe { SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0) } as *mut Win;
        if !p.is_null() {
            drop(unsafe { Box::from_raw(p) });
        }
        OPEN.with(|o| o.set(0));
        return unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) };
    }
    if msg == WM_GETMINMAXINFO {
        let scale = unsafe { GetDpiForWindow(hwnd) } as f32 / 96.0;
        let info = unsafe { &mut *(lparam.0 as *mut MINMAXINFO) };
        info.ptMinTrackSize.x = (MIN_W * scale) as i32;
        info.ptMinTrackSize.y = (MIN_H * scale) as i32;
        return LRESULT(0);
    }
    match state(hwnd) {
        Some(w) => w.handle(msg, wparam, lparam).unwrap_or_else(|| unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }),
        None => unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) },
    }
}

impl Win {
    fn new(hwnd: HWND, dev: RenderDevice, scale: f32) -> Result<Win> {
        let c = &dev.compositor;
        let interop: ICompositorDesktopInterop = c.cast()?;
        let target = unsafe { interop.CreateDesktopWindowTarget(hwnd, false)? };
        let root = c.CreateContainerVisual()?;
        root.SetRelativeSizeAdjustment(Vector2 { x: 1.0, y: 1.0 })?;
        target.SetRoot(&root)?;
        let content = c.CreateSpriteVisual()?;
        root.Children()?.InsertAtTop(&content)?;
        let surface = dev.create_surface(1.0, 1.0)?;
        let cfg = read_config();
        let (import_tx, import_rx) = channel();
        let (team_tx, team_rx) = channel();
        let (update_tx, update_rx) = channel();
        let mut win = Win {
            hwnd,
            dev,
            _target: target,
            content,
            surface,
            text: TextCache::default(),
            logo: Cell::new(None),
            pages: pages_for(&cfg),
            page: 0,
            cfg,
            hits: Vec::new(),
            scroll: 0.0,
            drag: None,
            provider: 0,
            import_tx,
            import_rx,
            import_running: false,
            import_status: None,
            team_root: Field::default().with_max(512),
            team_half_char: None,
            team_drag: false,
            ime_composing: false,
            team_status: Connection::Disabled,
            team_checking: false,
            team_status_key: None,
            team_generation: 0,
            team_tx,
            team_rx,
            update_checking: false,
            bridge_copied: false,
            update_status: None,
            update_release: None,
            update_tx,
            update_rx,
            capturing: None,
            shortcut_notice: None,
            desc_tips: Vec::new(),
            tooltip: None,
            hover_desc: None,
            cursor: None,
            cursor_screen: (0, 0),
            tooltip_suppressed: false,
            scale,
            size: (0.0, 0.0),
        };
        win.team_root.text = win.cfg.team.root_path.clone();
        win.refresh_team_status(true);
        Ok(win)
    }

    fn handle(&mut self, msg: u32, wparam: WPARAM, lparam: LPARAM) -> Option<LRESULT> {
        match msg {
            WM_SETCURSOR => return self.on_set_cursor(lparam),
            WM_SIZE => self.layout(),
            WM_DPICHANGED => {
                self.scale = (wparam.0 & 0xFFFF) as f32 / 96.0;
                let r = unsafe { &*(lparam.0 as *const RECT) };
                unsafe {
                    let _ = SetWindowPos(self.hwnd, None, r.left, r.top, r.right - r.left, r.bottom - r.top, SWP_NOZORDER | SWP_NOACTIVATE);
                }
                self.layout();
            }
            WM_ACTIVATE => {
                // Pick up edits made in the file or the island meanwhile.
                self.tooltip_suppressed = true;
                self.hide_desc_tooltip();
                self.capturing = None;
                self.team_half_char = None;
                self.cfg = read_config();
                self.pages = pages_for(&self.cfg);
                self.apply_titlebar();
                if !self.team_root.active() {
                    self.team_root.text = self.cfg.team.root_path.clone();
                }
                self.refresh_team_status(false);
                self.redraw();
                return None;
            }
            WM_IME_STARTCOMPOSITION => {
                self.ime_composing = true;
                self.place_ime();
                return None;
            }
            WM_IME_ENDCOMPOSITION => {
                self.ime_composing = false;
                return None;
            }
            WM_IME_COMPOSITION => {
                if self.team_root.active() {
                    self.place_ime();
                    self.redraw();
                }
                return None;
            }
            WM_KEYDOWN | WM_SYSKEYDOWN if self.capturing.is_some() => {
                if !self.ime_composing {
                    self.on_capture_key(wparam.0 as u16);
                }
                return Some(LRESULT(0));
            }
            WM_CHAR if self.capturing.is_some() => return Some(LRESULT(0)),
            WM_KEYDOWN if self.team_root.active() => {
                if self.ime_composing {
                    return Some(LRESULT(0));
                }
                let key = VIRTUAL_KEY(wparam.0 as u16);
                if self.team_root.on_key(key) {
                    self.redraw();
                    return Some(LRESULT(0));
                }
            }
            WM_CHAR if self.team_root.active() => {
                // A character outside the BMP (a rare kanji in the path)
                // arrives as two WM_CHARs; join them like the island does
                // instead of dropping both halves.
                match joined_char(&mut self.team_half_char, wparam.0 as u16) {
                    Some('\r') => self.apply_team_root(),
                    Some('\u{1b}') => {
                        self.team_root.text = self.cfg.team.root_path.clone();
                        self.team_root.release();
                    }
                    Some(c) => self.team_root.on_char(c, self.hwnd),
                    None => {}
                }
                self.redraw();
            }
            WM_LBUTTONDOWN => self.on_down(self.dip(lparam)),
            WM_MOUSEMOVE if self.team_drag => {
                let (x, y) = self.dip(lparam);
                self.team_root.drag(x, y);
                self.redraw();
            }
            WM_MOUSEMOVE if self.drag.is_some() => self.on_drag(self.dip(lparam).0),
            WM_MOUSEMOVE => self.on_hover(lparam),
            WM_MOUSELEAVE => {
                self.cursor = None;
                self.hide_desc_tooltip();
            }
            WM_LBUTTONUP if self.team_drag => {
                self.team_drag = false;
                unsafe {
                    let _ = ReleaseCapture();
                }
                self.redraw();
            }
            WM_LBUTTONUP if self.drag.is_some() => self.on_drag_end(),
            WM_MOUSEWHEEL => {
                let delta = ((wparam.0 >> 16) & 0xFFFF) as i16 as f32;
                self.scroll -= delta / 120.0 * WHEEL_STEP;
                self.tooltip_suppressed = true;
                self.hide_desc_tooltip();
                self.redraw();
            }
            WM_TIMER if wparam.0 == TIMER_CHECK => {
                if feeds::check() != Check::Checking {
                    unsafe {
                        let _ = KillTimer(Some(self.hwnd), TIMER_CHECK);
                    }
                }
                self.redraw();
            }
            WM_IMPORT_DONE => self.finish_import(),
            WM_UPDATE_DONE => self.finish_update_check(),
            WM_TEAM_STATUS => {
                while let Ok((generation, status)) = self.team_rx.try_recv() {
                    if generation == self.team_generation {
                        self.team_status = status;
                        self.team_checking = false;
                    }
                }
                self.redraw();
            }
            WM_CLOSE => {
                self.hide_desc_tooltip();
                unsafe {
                    let _ = DestroyWindow(self.hwnd);
                }
            }
            _ => return None,
        }
        Some(LRESULT(0))
    }

    /// The pointer's shape: an I-beam over the team folder field, a hand over
    /// everything else clickable, and the arrow elsewhere. Non-client areas
    /// keep the resize cursors Windows gives them.
    fn on_set_cursor(&mut self, lparam: LPARAM) -> Option<LRESULT> {
        if (lparam.0 & 0xFFFF) as u32 != HTCLIENT {
            return None;
        }
        let kind = if self.team_drag {
            CursorKind::Text
        } else if self.drag.is_some() {
            CursorKind::Hand
        } else {
            let mut at = POINT::default();
            let ok = unsafe { GetCursorPos(&mut at) }.is_ok();
            let mut client = at;
            let ok = ok && unsafe { ScreenToClient(self.hwnd, &mut client) }.as_bool();
            let (x, y) = if ok {
                (client.x as f32 / self.scale, client.y as f32 / self.scale)
            } else {
                (-1.0, -1.0)
            };
            match self.hits.iter().rev().find(|(r, _)| r.contains(x, y)) {
                Some((_, Hit::TeamRootFocus)) => CursorKind::Text,
                Some(_) => CursorKind::Hand,
                None => CursorKind::Arrow,
            }
        };
        kind.apply();
        Some(LRESULT(1))
    }

    /// Tracks the pointer. A remove-calendar button tips before a truncated
    /// description; moving within the same tip just moves it, leaving hides it.
    fn on_hover(&mut self, lparam: LPARAM) {
        self.tooltip_suppressed = false;
        let (x, y) = self.dip(lparam);
        self.cursor = Some((x, y));
        let mut at = POINT::default();
        if unsafe { GetCursorPos(&mut at) }.is_ok() {
            self.cursor_screen = (at.x, at.y);
        }
        let mut track = TRACKMOUSEEVENT {
            cbSize: size_of::<TRACKMOUSEEVENT>() as u32,
            dwFlags: TME_LEAVE,
            hwndTrack: self.hwnd,
            dwHoverTime: 0,
        };
        unsafe {
            let _ = TrackMouseEvent(&mut track);
        }
        if let Some(text) = self.remove_button_tip(x, y) {
            if self.hover_desc.as_deref() == Some(text.as_str()) {
                if let Some(tooltip) = self.tooltip.as_mut() {
                    tooltip.move_to(self.cursor_screen);
                }
            } else {
                self.redraw();
            }
            return;
        }
        let hovered = self
            .desc_tips
            .iter()
            .rev()
            .find(|(r, _)| r.contains(x, y))
            .map(|(_, text)| text.clone());
        match hovered {
            Some(text) if self.hover_desc.as_deref() == Some(text.as_str()) => {
                if let Some(tooltip) = self.tooltip.as_mut() {
                    tooltip.move_to(self.cursor_screen);
                }
            }
            Some(_) => self.redraw(),
            None => self.hide_desc_tooltip(),
        }
    }

    /// The remove-calendar button under the pointer, if it is the topmost
    /// hit. Later rects win, the same way a click does.
    fn remove_button_tip(&self, x: f32, y: f32) -> Option<String> {
        match self.hits.iter().rev().find(|(r, _)| r.contains(x, y)) {
            Some((_, Hit::Cal(CalHit::Remove(_)))) => {
                Some(i18n::text(key::TIP_REMOVE_CALENDAR).to_string())
            }
            _ => None,
        }
    }

    fn hide_desc_tooltip(&mut self) {
        self.hover_desc = None;
        if let Some(tooltip) = self.tooltip.as_mut() {
            tooltip.hide();
        }
    }

    fn dip(&self, lparam: LPARAM) -> (f32, f32) {
        let x = (lparam.0 & 0xFFFF) as i16 as f32;
        let y = ((lparam.0 >> 16) & 0xFFFF) as i16 as f32;
        (x / self.scale, y / self.scale)
    }

    /// Puts the IME's composition and candidate windows at the team folder
    /// field's caret. Settings draws in DIPs, so scale to client pixels.
    fn place_ime(&self) {
        if !self.team_root.active() {
            return;
        }
        let Some(caret) = self.team_root.caret_rect() else {
            return;
        };
        let scale = unsafe { GetDpiForWindow(self.hwnd) } as f32 / 96.0;
        crate::ui::ime::place(
            self.hwnd,
            (caret.x * scale).round() as i32,
            (caret.y * scale).round() as i32,
            (caret.h * scale).round() as i32,
        );
    }

    /// Matches the drawing surface to the client area and redraws.
    fn layout(&mut self) {
        let mut r = RECT::default();
        unsafe {
            let _ = GetClientRect(self.hwnd, &mut r);
        }
        let (pw, ph) = ((r.right - r.left).max(1) as f32, (r.bottom - r.top).max(1) as f32);
        if (pw, ph) != (self.size.0 * self.scale, self.size.1 * self.scale) || self.size.0 == 0.0 {
            if let Err(e) = self.resize(pw, ph) {
                log::debug(&format!("settings resize failed: {e}"));
                return;
            }
            self.size = (pw / self.scale, ph / self.scale);
        }
        self.redraw();
    }

    fn resize(&mut self, pw: f32, ph: f32) -> Result<()> {
        self.surface = self.dev.create_surface(pw, ph)?;
        let brush = self.dev.compositor.CreateSurfaceBrushWithSurface(&self.surface)?;
        brush.SetStretch(CompositionStretch::None)?;
        brush.SetHorizontalAlignmentRatio(0.0)?;
        brush.SetVerticalAlignmentRatio(0.0)?;
        self.content.SetBrush(&brush)?;
        self.content.SetSize(Vector2 { x: pw, y: ph })
    }

    fn redraw(&mut self) {
        let active = self.cfg.active_theme();
        let palette = Palette::from_theme(active);
        let theme = Theme {
            backdrop: active.backdrop,
            tint: palette.bg,
            text: palette.text,
            subtext: palette.subtext,
            accent: palette.accent,
        };
        let (w, h) = self.size;
        let hits = std::rc::Rc::new(std::cell::RefCell::new(Vec::new()));
        let desc_tips = std::rc::Rc::new(std::cell::RefCell::new(Vec::new()));
        let measured_tip: std::rc::Rc<std::cell::RefCell<Option<MeasuredTooltip>>> =
            std::rc::Rc::new(std::cell::RefCell::new(None));
        let surface = self.surface.clone();
        let dwrite = self.dev.dwrite.clone();
        self.clamp_scroll();
        let text = std::mem::take(&mut self.text);
        let scale = self.scale;
        let cursor = if self.tooltip_suppressed || self.drag.is_some() || self.team_drag {
            None
        } else {
            self.cursor
        };
        let res = draw_on(&surface, &dwrite, &text, &theme, scale, |p| {
            background(p, w, h);
            self.draw_sidebar(p, h, &mut hits.borrow_mut());
            self.draw_page(
                p,
                RectF { x: SIDEBAR_W, y: 0.0, w: w - SIDEBAR_W, h },
                &mut hits.borrow_mut(),
                &mut desc_tips.borrow_mut(),
            );
            if let Some((x, y)) = cursor {
                let max_w = (w - 32.0).clamp(160.0, 420.0);
                let on_remove = {
                    let drawn = hits.borrow();
                    matches!(
                        drawn.iter().rev().find(|(r, _)| r.contains(x, y)),
                        Some((_, Hit::Cal(CalHit::Remove(_))))
                    )
                };
                if on_remove {
                    let text = i18n::text(key::TIP_REMOVE_CALENDAR);
                    *measured_tip.borrow_mut() =
                        Some(Tooltip::Label(text.to_string()).measure(p, max_w));
                } else {
                    let hovered = desc_tips
                        .borrow()
                        .iter()
                        .rev()
                        .find(|(r, _)| r.contains(x, y))
                        .map(|(_, text)| text.clone());
                    if let Some(text) = hovered {
                        *measured_tip.borrow_mut() =
                            Some(Tooltip::Wrapped(text).measure(p, max_w));
                    }
                }
            }
        });
        self.text = text;
        if let Err(e) = res {
            log::debug(&format!("settings draw failed: {e}"));
        }
        self.hits = hits.take();
        self.desc_tips = desc_tips.take();
        self.sync_desc_tooltip(&theme, measured_tip.take());
    }

    /// Shows the measured description tooltip at the cursor, or hides it.
    fn sync_desc_tooltip(&mut self, theme: &Theme, tip: Option<MeasuredTooltip>) {
        let Some(tip) = tip else {
            self.hide_desc_tooltip();
            return;
        };
        if self.tooltip.is_none() {
            self.tooltip = TooltipWindow::new(&self.dev)
                .inspect_err(|e| log::debug(&format!("settings tooltip window failed: {e}")))
                .ok();
        }
        let at = place_at_cursor(self.cursor_screen, self.scale);
        let shown = match self.tooltip.as_mut() {
            Some(tooltip) => tooltip.show(&self.dev, theme, self.scale, at, &tip),
            None => return,
        };
        match shown {
            Ok(()) => match &tip.content {
                Tooltip::Wrapped(text) | Tooltip::Label(text) => {
                    self.hover_desc = Some(text.clone());
                }
                _ => {}
            },
            Err(e) => {
                log::debug(&format!("settings tooltip failed: {e}"));
                self.hide_desc_tooltip();
            }
        }
    }

    fn draw_sidebar(&self, p: &mut Painter, h: f32, hits: &mut Vec<(RectF, Hit)>) {
        let accent = p.theme.accent;
        p.round_rect(RectF { x: 0.0, y: 0.0, w: SIDEBAR_W, h }, 0.0, faint(p.theme.text, 0x0A));
        let logo_rect = RectF { x: 22.0, y: 24.0, w: 34.0, h: 34.0 };
        let mut logo = self.logo.take();
        if logo.is_none() {
            logo = Some(
                p.load_svg(LOGO_SVG)
                    .inspect_err(|e| log::debug(&format!("settings logo: {e}")))
                    .ok(),
            );
        }
        match logo.as_ref().and_then(|doc| doc.as_ref()) {
            Some(doc) => p.svg(doc, logo_rect),
            // The old pill, if the SVG cannot be read.
            None => {
                let pill = RectF { x: 22.0, y: logo_rect.y + (logo_rect.h - 13.0) / 2.0, w: 34.0, h: 13.0 };
                p.round_rect(pill, 6.5, Rgba(0, 0, 0, 0xFF));
                p.circle(49.0, logo_rect.y + logo_rect.h / 2.0, 2.6, accent);
            }
        }
        self.logo.set(logo);
        let title = TextStyle { size: 17.0, weight: 700, color: p.theme.text, ..TextStyle::default() };
        p.text("ScrollPocket2", RectF { x: 66.0, y: 22.0, w: 150.0, h: 24.0 }, &title);
        let sub = TextStyle { size: 11.5, color: secondary(p, 0x88), ..TextStyle::default() };
        p.text(i18n::text_in(self.cfg.language, key::SETTINGS_TITLE), RectF { x: 66.0, y: 44.0, w: 150.0, h: 16.0 }, &sub);
        // 13 pages at the usual 40 DIP step need 604 DIP; shrink the step
        // (never below a tappable 28) so every page stays reachable at the
        // minimum window height instead of running off the bottom.
        let step = ((h - 84.0 - 12.0) / self.pages.len() as f32).clamp(28.0, 40.0);
        for (i, page) in self.pages.iter().enumerate() {
            let r = RectF { x: 12.0, y: 84.0 + i as f32 * step, w: SIDEBAR_W - 24.0, h: step - 4.0 };
            let on = i == self.page;
            if on {
                p.round_rect(r, 9.0, faint(p.theme.text, 0x16));
                p.round_rect(RectF { x: r.x, y: r.y + (r.h - 16.0) / 2.0, w: 3.0, h: 16.0 }, 1.5, accent);
            }
            p.icon(page.glyph, RectF { x: r.x + 10.0, w: 24.0, ..r }, 14.0, if on { p.theme.text } else { faint(p.theme.text, 0xB0) });
            let st = TextStyle { size: 13.0, weight: if on { 600 } else { 400 }, color: if on { p.theme.text } else { faint(p.theme.text, 0xC8) }, ..TextStyle::default() };
            p.text(page.title, RectF { x: r.x + 42.0, w: r.w - 48.0, ..r }, &st);
            hits.push((r, Hit::Nav(i)));
        }
    }

    fn row_height(&self, r: &Row) -> f32 {
        row_height(r, self.size.0 - SIDEBAR_W - 2.0 * PAD, self.cfg.themes.len())
    }

    /// Keeps the page's scroll within its content.
    fn clamp_scroll(&mut self) {
        let page = &self.pages[self.page];
        let preview = if page.id == PageId::Appearance { 130.0 } else { 0.0 };
        let total: f32 = page.rows.iter().map(|r| self.row_height(r) + ROW_GAP).sum::<f32>() + preview;
        let view_h = self.size.1 - TOP;
        self.scroll = self.scroll.clamp(0.0, (total - view_h + 20.0).max(0.0));
    }

    fn draw_page(
        &mut self,
        p: &mut Painter,
        area: RectF,
        hits: &mut Vec<(RectF, Hit)>,
        desc_tips: &mut Vec<(RectF, String)>,
    ) {
        let page = self.pages[self.page].clone();
        let title = TextStyle { size: 26.0, weight: 700, color: p.theme.text, ..TextStyle::default() };
        p.text(page.title, RectF { x: area.x + PAD, y: 22.0, w: area.w - 2.0 * PAD, h: 36.0 }, &title);
        if page.id == PageId::Shortcuts {
            let hint = self
                .shortcut_notice
                .clone()
                .unwrap_or_else(|| i18n::text_in(self.cfg.language, key::SHORTCUT_HINT).to_string());
            let st = TextStyle { size: 11.5, color: secondary(p, 0x96), ..TextStyle::default() };
            p.text(
                &hint,
                RectF { x: area.x + PAD, y: 56.0, w: area.w - 2.0 * PAD, h: 18.0 },
                &st,
            );
        }
        let view = RectF { x: area.x, y: TOP, w: area.w, h: area.h - TOP };
        let x = area.x + PAD;
        let w = area.w - 2.0 * PAD;
        let preview = page.id == PageId::Appearance;
        p.push_clip(view);
        let mut y = TOP - self.scroll;
        if preview {
            self.draw_preview(p, RectF { x, y, w, h: 122.0 });
            y += 130.0;
        }
        for (i, row) in page.rows.iter().enumerate() {
            let r = RectF { x, y, w, h: self.row_height(row) };
            if r.y + r.h > view.y && r.y < view.y + view.h {
                self.draw_row(p, r, i, row, hits, desc_tips);
            }
            y += r.h + ROW_GAP;
        }
        p.pop_clip();
        hits.retain(|(r, h)| matches!(h, Hit::Nav(_)) || (r.y + r.h > view.y && r.y < view.y + view.h));
        desc_tips.retain(|(r, _)| r.y + r.h > view.y && r.y < view.y + view.h);
    }

    /// The island as it will look: closed and open, in the current theme.
    fn draw_preview(&self, p: &mut Painter, r: RectF) {
        p.round_rect(r, 14.0, faint(p.theme.text, 0x0A));
        let theme = self.cfg.active_theme();
        let isl = &self.cfg.island;
        let fill = Rgba(theme.tint.0, theme.tint.1, theme.tint.2, theme.tint.3.max(0xC0));
        if isl.draws_closed_pill() {
            let cw = isl.collapsed_w.min(r.w / 2.0 - 40.0);
            let closed = RectF { x: r.x + r.w * 0.25 - cw / 2.0, y: r.y + r.h / 2.0 - isl.collapsed_h / 2.0, w: cw, h: isl.collapsed_h };
            p.round_rect(closed, isl.radius_collapsed.min(closed.h / 2.0), fill);
            p.circle(closed.x + closed.w - 18.0, closed.y + closed.h / 2.0, 3.5, theme.accent);
        }
        let (ew, eh) = isl.expanded_size();
        let k = ((r.h - 24.0) / eh).min((r.w * 0.55) / ew);
        let open = RectF { w: ew * k, h: eh * k, x: r.x + r.w * 0.72 - ew * k / 2.0, y: r.y + 12.0 };
        p.round_rect(open, isl.radius_expanded * k, fill);
        let st = TextStyle { size: 11.0, align: Align::Center, ..TextStyle::default() };
        let content = preview_content_rect(open);
        p.text("Calendar · Tasks · Clipboard", RectF { y: open.y + 8.0, h: 16.0, ..content }, &TextStyle { color: theme.text, ..st });
        p.progress(RectF { y: open.y + open.h - 22.0, h: 4.0, ..content }, 0.4, theme.accent);
    }

    /// Where the row's right-hand control starts, so the label and
    /// description can stop before it instead of running underneath.
    /// Controls drawn below the description return the row's right inset.
    fn control_left(&self, p: &Painter, r: RectF, row: &Row) -> f32 {
        let right = r.x + r.w - 18.0;
        match &row.control {
            Control::Toggle { .. } => right - 42.0,
            Control::Panel(_) => {
                let up_w = button_width(p, i18n::text_in(self.cfg.language, key::UP));
                let down_w = button_width(p, i18n::text_in(self.cfg.language, key::DOWN));
                right - 42.0 - 8.0 - down_w - 8.0 - up_w
            }
            Control::Choice { options, .. } => {
                right - options.iter().map(|(_, l)| seg_w(p, l)).sum::<f32>() - 9.0
            }
            // The value text sits left of the track.
            Control::Slider { .. } => right - 230.0 - 92.0,
            Control::ResetPosition => {
                right - button_width(p, i18n::text_in(self.cfg.language, key::RESET_POSITION_BUTTON))
            }
            Control::AppVersion => right - 160.0,
            Control::TeamRoot | Control::TeamStatus => r.x + r.w * 0.56,
            Control::Shortcut(job) => {
                let language = self.cfg.language;
                let current = self.cfg.shortcut(*job);
                let key_label = if self.capturing == Some(*job) {
                    i18n::text_in(language, key::SHORTCUT_PRESS_KEYS).to_string()
                } else if current.is_on() {
                    current.to_string()
                } else {
                    i18n::text_in(language, key::SHORTCUT_OFF).to_string()
                };
                let key_w = button_width(p, &key_label).max(118.0);
                let reset_w = button_width(p, i18n::text_in(language, key::SHORTCUT_RESET));
                right - key_w - 8.0 - reset_w
            }
            Control::Themes
            | Control::DataFolder
            | Control::ImportBackup
            | Control::UpdateCheck
            | Control::BridgeToken
            | Control::Calendars => right,
        }
    }

    fn draw_row(
        &mut self,
        p: &mut Painter,
        r: RectF,
        i: usize,
        row: &Row,
        hits: &mut Vec<(RectF, Hit)>,
        desc_tips: &mut Vec<(RectF, String)>,
    ) {
        p.round_rect(r, 12.0, faint(p.theme.text, 0x0C));
        let label = TextStyle { size: 13.5, weight: 600, color: p.theme.text, ..TextStyle::default() };
        let has_desc = !row.desc.is_empty();
        let text_w = desc_width(r, self.control_left(p, r, row));
        let ly = if has_desc { r.y + 12.0 } else { r.y + (TOP_ROW_H - 20.0) / 2.0 };
        p.text(row.label, RectF { x: r.x + 18.0, y: ly, w: text_w, h: 20.0 }, &label);
        if has_desc {
            let d = TextStyle {
                size: 11.5,
                color: secondary(p, 0x96),
                ellipsis: true,
                ..TextStyle::default()
            };
            let desc_rect = RectF { x: r.x + 18.0, y: r.y + 33.0, w: text_w, h: 18.0 };
            p.text(row.desc, desc_rect, &d);
            if desc_is_truncated(p.text_width(row.desc, &d), text_w) {
                desc_tips.push((desc_rect, row.desc.to_string()));
            }
        }
        let cy = r.y + if has_desc { 32.0 } else { TOP_ROW_H / 2.0 };
        let right = r.x + r.w - 18.0;
        match &row.control {
            Control::Toggle { table, key, get } => {
                let on = get(&self.cfg);
                let t = switch(p, right, cy, on);
                hits.push((t, Hit::Toggle(table, key, !on)));
            }
            Control::Panel(name) => {
                let at = self.cfg.tabs.iter().position(|p| p == name);
                let on = at.is_some();
                let t = switch(p, right, cy, on);
                hits.push((t, Hit::Panel(name, !on)));

                // 並べ替えは表示中のタブだけ。非表示タブはまず表示に戻す。
                let last = self.cfg.tabs.len().saturating_sub(1);
                let can_up = at.is_some_and(|i| i > 0);
                let can_down = at.is_some_and(|i| i < last);
                let up_label = i18n::text_in(self.cfg.language, key::UP);
                let down_label = i18n::text_in(self.cfg.language, key::DOWN);
                let down_w = button_width(p, down_label);
                let up_w = button_width(p, up_label);
                let down_x = right - 42.0 - 8.0 - down_w;
                let up_x = down_x - 8.0 - up_w;
                let up = order_button(p, up_x, cy, up_w, up_label, can_up);
                let down = order_button(p, down_x, cy, down_w, down_label, can_down);
                if can_up {
                    hits.push((up, Hit::MoveTab(name, -1)));
                }
                if can_down {
                    hits.push((down, Hit::MoveTab(name, 1)));
                }
            }
            Control::Choice { table, key, options, get } => {
                let cur = get(&self.cfg);
                let mut x = right
                    - options
                        .iter()
                        .map(|(_, l)| seg_w(p, l))
                        .sum::<f32>()
                    - 6.0;
                let bg = RectF { x: x - 3.0, y: cy - 16.0, w: right - x + 3.0, h: 32.0 };
                p.round_rect(bg, 16.0, faint(p.theme.text, 0x10));
                for (v, l) in options.iter() {
                    let s = RectF { x, y: cy - 13.0, w: seg_w(p, l), h: 26.0 };
                    let on = *v == cur;
                    if on {
                        p.round_rect(s, 13.0, faint(p.theme.text, 0x2A));
                    }
                    let st = TextStyle { size: 12.0, weight: if on { 600 } else { 400 }, color: if on { p.theme.text } else { secondary(p, 0xA8) }, align: Align::Center, ..TextStyle::default() };
                    draw_label_button(p, s, l, &st);
                    hits.push((s, Hit::Choice(table, key, v)));
                    x += s.w;
                }
            }
            Control::Slider { min, max, step, unit, get, .. } => {
                let v = match self.drag {
                    Some((di, _, dv)) if di == i => dv,
                    _ => get(&self.cfg),
                };
                let track = RectF { x: right - 230.0, y: cy - 10.0, w: 230.0, h: 20.0 };
                p.slider(track, (v - min) / (max - min), p.theme.accent);
                let st = TextStyle { size: 12.0, color: faint(p.theme.text, 0xC8), align: Align::Right, mono: true, ..TextStyle::default() };
                p.text(&format!("{}{unit}", slider_toml(v, *step)), RectF { x: track.x - 92.0, y: cy - 9.0, w: 80.0, h: 18.0 }, &st);
                hits.push((RectF { x: track.x - 8.0, w: track.w + 16.0, ..track }, Hit::Slider(i, track)));
            }
            Control::ResetPosition => {
                let label = i18n::text_in(self.cfg.language, key::RESET_POSITION_BUTTON);
                let b = button(p, right - button_width(p, label), cy - 15.0, label);
                hits.push((b, Hit::ResetPosition));
            }
            Control::Themes => self.draw_themes(p, r, hits),
            Control::AppVersion => {
                let st = TextStyle { size: 13.0, weight: 600, color: p.theme.text, align: Align::Right, mono: true, ..TextStyle::default() };
                p.text(
                    concat!("v", env!("CARGO_PKG_VERSION")),
                    RectF { x: right - 160.0, y: cy - 9.0, w: 160.0, h: 18.0 },
                    &st,
                );
            }
            Control::DataFolder => draw_data(p, r, hits),
            Control::UpdateCheck => self.draw_update_check(p, r, hits),
            Control::BridgeToken => self.draw_bridge_token(p, r, hits),
            Control::ImportBackup => self.draw_import_backup(p, r, hits),
            Control::Calendars => {
                let mut cal = Vec::new();
                calendars::draw(p, r, self.cfg.language, self.provider, &mut cal, &mut button);
                hits.extend(cal.into_iter().map(|(r, h)| (r, Hit::Cal(h))));
            }
            Control::TeamRoot => {
                let x = r.x + r.w * 0.56;
                let field = RectF { x, y: r.y + 25.0, w: right - x, h: 30.0 };
                p.round_rect(field, 8.0, faint(p.theme.text, 0x18));
                self.team_root.draw(
                    p,
                    RectF { x: field.x + 8.0, w: field.w - 16.0, ..field },
                    i18n::text_in(self.cfg.language, key::TEAM_ROOT_HINT),
                    12.0,
                );
                hits.push((field, Hit::TeamRootFocus));
                let browse_label = i18n::text_in(self.cfg.language, key::TEAM_BROWSE);
                let apply_label = i18n::text_in(self.cfg.language, key::TEAM_APPLY);
                let browse = button(p, x, r.y + 64.0, browse_label);
                let apply = button(p, browse.x + browse.w + 8.0, r.y + 64.0, apply_label);
                hits.push((browse, Hit::TeamRootBrowse));
                hits.push((apply, Hit::TeamRootApply));
            }
            Control::TeamStatus => {
                let language = self.cfg.language;
                let light = p.theme.is_light();
                let (text, color) = if self.team_checking {
                    (i18n::text_in(language, key::TEAM_STATUS_CHECKING), faint(p.theme.text, 0xC8))
                } else {
                    match self.team_status {
                        Connection::Disabled => (i18n::text_in(language, key::TEAM_STATUS_DISABLED), secondary(p, 0x96)),
                        Connection::NotSet => (i18n::text_in(language, key::TEAM_STATUS_NOT_SET), faint(p.theme.text, 0xC8)),
                        Connection::Reachable => (
                            i18n::text_in(language, key::TEAM_STATUS_REACHABLE),
                            if light { Rgba(0x1F, 0x7A, 0x3D, 0xFF) } else { Rgba(0x7C, 0xE3, 0x9A, 0xFF) },
                        ),
                        Connection::Unreachable => (
                            i18n::text_in(language, key::TEAM_STATUS_UNREACHABLE),
                            if light { Rgba(0xB3, 0x26, 0x1E, 0xFF) } else { Rgba(0xFF, 0x8A, 0x80, 0xFF) },
                        ),
                    }
                };
                p.text(
                    text,
                    RectF { x: r.x + r.w * 0.56, w: r.w * 0.44 - 18.0, ..r },
                    &TextStyle { size: 12.0, color, align: Align::Right, ..TextStyle::default() },
                );
            }
            Control::Shortcut(job) => {
                let language = self.cfg.language;
                let capturing = self.capturing == Some(*job);
                let current = self.cfg.shortcut(*job);
                let key_label = if capturing {
                    i18n::text_in(language, key::SHORTCUT_PRESS_KEYS).to_string()
                } else if current.is_on() {
                    current.to_string()
                } else {
                    i18n::text_in(language, key::SHORTCUT_OFF).to_string()
                };
                let reset_label = i18n::text_in(language, key::SHORTCUT_RESET);
                let reset_w = button_width(p, reset_label);
                let key_w = button_width(p, &key_label).max(118.0);
                let key_rect = RectF { x: right - key_w, y: cy - 15.0, w: key_w, h: 30.0 };
                if capturing {
                    p.round_rect(
                        RectF {
                            x: key_rect.x - 2.0,
                            y: key_rect.y - 2.0,
                            w: key_rect.w + 4.0,
                            h: key_rect.h + 4.0,
                        },
                        17.0,
                        p.theme.accent,
                    );
                }
                p.round_rect(
                    key_rect,
                    15.0,
                    faint(p.theme.text, if capturing { 0x30 } else { 0x1C }),
                );
                let st = TextStyle {
                    size: 12.0,
                    weight: 600,
                    color: p.theme.text,
                    align: Align::Center,
                    ..TextStyle::default()
                };
                draw_label_button(p, key_rect, &key_label, &st);
                hits.push((key_rect, Hit::Shortcut(*job)));
                let reset = button(p, key_rect.x - 8.0 - reset_w, cy - 15.0, reset_label);
                hits.push((reset, Hit::ResetShortcut(*job)));
            }
        }
    }

    fn draw_themes(&self, p: &mut Painter, r: RectF, hits: &mut Vec<(RectF, Hit)>) {
        let in_row = themes_in_row(r.w);
        for (i, name) in self.cfg.theme_names().into_iter().enumerate() {
            let Some(t) = self.cfg.themes.get(name) else { continue };
            let x = r.x + 18.0 + (i % in_row) as f32 * (CARD_W + CARD_GAP);
            let card = RectF { x, y: r.y + 60.0 + (i / in_row) as f32 * CARD_STEP, w: CARD_W, h: 62.0 };
            if *name == self.cfg.theme {
                p.round_rect(RectF { x: card.x - 2.5, y: card.y - 2.5, w: card.w + 5.0, h: card.h + 5.0 }, 13.0, p.theme.accent);
            }
            let fill = Rgba(t.tint.0, t.tint.1, t.tint.2, t.tint.3.max(0xD0));
            p.round_rect(card, 11.0, fill);
            p.round_rect(RectF { x: card.x + 14.0, y: card.y + 14.0, w: 44.0, h: 10.0 }, 5.0, Rgba(t.text.0, t.text.1, t.text.2, 0xE0));
            p.circle(card.x + card.w - 18.0, card.y + 19.0, 5.0, t.accent);
            let st = TextStyle { size: 12.0, weight: 600, color: t.text, ..TextStyle::default() };
            p.text(&capitalise(name), RectF { x: card.x + 14.0, y: card.y + 34.0, w: card.w - 28.0, h: 18.0 }, &st);
            hits.push((card, Hit::Theme(name.to_string())));
        }
    }


    fn draw_import_backup(&self, p: &mut Painter, r: RectF, hits: &mut Vec<(RectF, Hit)>) {
        let folder_label = i18n::text_in(self.cfg.language, key::IMPORT_BACKUP_BUTTON);
        let zip_label = i18n::text_in(self.cfg.language, key::IMPORT_BACKUP_ZIP_BUTTON);
        let folder = button(p, r.x + 18.0, r.y + 58.0, folder_label);
        let zip = button(p, folder.x + folder.w + 10.0, r.y + 58.0, zip_label);
        if !self.import_running {
            hits.push((folder, Hit::ImportBackup(ImportPick::Folder)));
            hits.push((zip, Hit::ImportBackup(ImportPick::Zip)));
        }
        let st = TextStyle { size: 11.5, color: secondary(p, 0xB0), ..TextStyle::default() };
        if self.import_running {
            p.text(
                i18n::text_in(self.cfg.language, key::IMPORT_BACKUP_RUNNING),
                RectF { x: r.x + 18.0, y: r.y + 98.0, w: r.w - 36.0, h: 18.0 },
                &st,
            );
            return;
        }
        let status = self
            .import_status
            .as_deref()
            .unwrap_or_else(|| i18n::text_in(self.cfg.language, key::IMPORT_BACKUP_HINT));
        for (i, line) in status.lines().enumerate() {
            p.text(
                line,
                RectF {
                    x: r.x + 18.0,
                    y: r.y + 94.0 + i as f32 * 18.0,
                    w: r.w - 36.0,
                    h: 18.0,
                },
                &st,
            );
        }
    }

    fn draw_update_check(&self, p: &mut Painter, r: RectF, hits: &mut Vec<(RectF, Hit)>) {
        let language = self.cfg.language;
        let check_label = i18n::text_in(language, key::UPDATE_CHECK_NOW);
        let check = button(p, r.x + 18.0, r.y + 58.0, check_label);
        if !self.update_checking {
            hits.push((check, Hit::UpdateCheck));
        }
        let mut x = check.x + check.w + 10.0;
        if self.update_release.is_some() && !self.update_checking {
            for (label_key, hit) in [
                (key::UPDATE_NOW, Hit::UpdateInstall),
                (key::UPDATE_SKIP_VERSION, Hit::UpdateSkip),
                (key::UPDATE_RELEASE_NOTES, Hit::UpdateNotes),
            ] {
                let b = button(p, x, r.y + 58.0, i18n::text_in(language, label_key));
                hits.push((b, hit));
                x += b.w + 10.0;
            }
        }
        let status = if self.update_checking {
            i18n::text_in(language, key::UPDATE_CHECKING).to_string()
        } else {
            self.update_status
                .clone()
                .unwrap_or_else(|| format!("v{}", crate::update::CURRENT_VERSION))
        };
        let st = TextStyle {
            size: 11.5,
            color: secondary(p, 0xB0),
            ..TextStyle::default()
        };
        p.text(
            &status,
            RectF {
                x: r.x + 18.0,
                y: r.y + 96.0,
                w: r.w - 36.0,
                h: 18.0,
            },
            &st,
        );
    }

    fn draw_bridge_token(&self, p: &mut Painter, r: RectF, hits: &mut Vec<(RectF, Hit)>) {
        let language = self.cfg.language;
        let token = crate::bridge::current_token().unwrap_or_default();
        let masked = if token.len() > 8 {
            format!("{}••••••••••••{}", &token[..4], &token[token.len() - 4..])
        } else {
            "••••".to_string()
        };
        let st = TextStyle {
            size: 12.0,
            color: secondary(p, 0xB0),
            mono: true,
            ..TextStyle::default()
        };
        p.text(
            &masked,
            RectF { x: r.x + 18.0, y: r.y + 62.0, w: r.w - 36.0, h: 18.0 },
            &st,
        );
        let copy_label = if self.bridge_copied {
            i18n::text_in(language, key::BRIDGE_COPIED)
        } else {
            i18n::text_in(language, key::BRIDGE_COPY)
        };
        let copy = button(p, r.x + 18.0, r.y + 88.0, copy_label);
        hits.push((copy, Hit::BridgeCopy));
        let regen = button(
            p,
            copy.x + copy.w + 10.0,
            r.y + 88.0,
            i18n::text_in(language, key::BRIDGE_REGENERATE),
        );
        hits.push((regen, Hit::BridgeRegenerate));
    }

    /// Manual check: always reports, even a skipped version.
    fn start_update_check(&mut self) {
        if self.update_checking {
            return;
        }
        self.update_checking = true;
        self.update_status = None;
        self.redraw();
        let tx = self.update_tx.clone();
        let hwnd = self.hwnd.0 as isize;
        crate::net::spawn("update-check-manual", move || {
            let outcome = crate::update::check_latest();
            if tx.send(outcome).is_ok() {
                unsafe {
                    let _ = PostMessageW(
                        Some(HWND(hwnd as *mut _)),
                        WM_UPDATE_DONE,
                        WPARAM(0),
                        LPARAM(0),
                    );
                }
            }
        });
    }

    fn finish_update_check(&mut self) {
        use crate::update::CheckOutcome;
        while let Ok(outcome) = self.update_rx.try_recv() {
            self.update_checking = false;
            let language = self.cfg.language;
            match outcome {
                CheckOutcome::Failed => {
                    self.update_release = None;
                    self.update_status =
                        Some(i18n::text_in(language, key::UPDATE_CHECK_FAILED).to_string());
                }
                CheckOutcome::UpToDate { latest } => {
                    self.record_update_check();
                    self.update_release = None;
                    self.update_status = Some(i18n::fill_in(
                        language,
                        key::UPDATE_UP_TO_DATE,
                        &[("version", &latest.to_string())],
                    ));
                }
                CheckOutcome::Available(release) => {
                    self.record_update_check();
                    self.update_status = Some(i18n::fill_in(
                        language,
                        key::UPDATE_AVAILABLE_TITLE,
                        &[("version", &release.version.to_string())],
                    ));
                    self.update_release = Some(*release);
                }
            }
        }
        self.redraw();
    }

    fn record_update_check(&mut self) {
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_secs().to_string())
            .unwrap_or_default();
        self.write("update", "last_check_utc", &toml_string(&now));
    }

    fn install_update(&mut self) {
        let Some(release) = self.update_release.clone() else {
            return;
        };
        self.update_status = Some(i18n::fill_in(
            self.cfg.language,
            key::UPDATE_DOWNLOADING,
            &[("version", &release.version.to_string())],
        ));
        EVENT_TX.with(|slot| {
            if let Some(tx) = slot.borrow().as_ref() {
                tx.send(AppEvent::UpdateInstall(Box::new(release)));
            }
        });
    }

    fn skip_update(&mut self) {
        let Some(release) = self.update_release.take() else {
            return;
        };
        self.write(
            "update",
            "skipped_version",
            &toml_string(&release.version.to_string()),
        );
        self.update_status = Some(i18n::fill_in(
            self.cfg.language,
            key::UPDATE_SKIPPED,
            &[("version", &release.version.to_string())],
        ));
    }

    /// ファイル選択とコピーは別スレッド。終わったら WM_IMPORT_DONE で知らせる。
    fn start_import(&mut self, pick: ImportPick) {
        if self.import_running {
            return;
        }
        self.import_running = true;
        self.import_status = None;
        self.redraw();
        let tx = self.import_tx.clone();
        let hwnd = self.hwnd.0 as isize;
        let data_root = config::data_dir();
        let title = i18n::text_in(self.cfg.language, key::IMPORT_BACKUP).to_owned();
        let spawned = std::thread::Builder::new().name("import-backup".into()).spawn(move || {
            unsafe {
                let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
            }
            let selected = match pick {
                ImportPick::Folder => pick_import_folder(&title),
                ImportPick::Zip => pick_import_zip(&title),
            };
            let outcome = match (pick, selected) {
                (_, None) => ImportOutcome::Cancelled,
                (ImportPick::Folder, Some(path)) => {
                    ImportOutcome::Finished(crate::import::import_backup(&path, &data_root))
                }
                (ImportPick::Zip, Some(path)) => {
                    ImportOutcome::Finished(crate::import::import_backup_zip(&path, &data_root))
                }
            };
            if tx.send(outcome).is_ok() {
                unsafe {
                    let _ = PostMessageW(
                        Some(HWND(hwnd as *mut _)),
                        WM_IMPORT_DONE,
                        WPARAM(0),
                        LPARAM(0),
                    );
                }
            }
        });
        if let Err(e) = spawned {
            self.import_running = false;
            self.import_status = Some(format!("取り込みを開始できませんでした: {e}"));
            self.redraw();
        }
    }

    fn finish_import(&mut self) {
        while let Ok(outcome) = self.import_rx.try_recv() {
            self.import_running = false;
            self.import_status = Some(match outcome {
                ImportOutcome::Finished(Ok(report)) => import_summary(&report),
                ImportOutcome::Finished(Err(e)) => format!("取り込めませんでした: {e}"),
                ImportOutcome::Cancelled => "選択をキャンセルしました".to_string(),
            });
        }
        self.redraw();
    }

    fn on_down(&mut self, (x, y): (f32, f32)) {
        self.tooltip_suppressed = true;
        self.hide_desc_tooltip();
        let Some((_, hit)) = self.hits.iter().rev().find(|(r, _)| x >= r.x && x <= r.x + r.w && y >= r.y && y <= r.y + r.h).cloned() else {
            return;
        };
        if !matches!(hit, Hit::TeamRootFocus) {
            self.team_root.release();
            self.team_drag = false;
        }
        let capturing = self.capturing.take();
        match hit {
            Hit::Nav(i) => {
                self.page = i;
                self.scroll = 0.0;
                self.shortcut_notice = None;
                self.tooltip_suppressed = true;
                self.hide_desc_tooltip();
            }
            Hit::Toggle(t, k, on) => self.write(t, k, &on.to_string()),
            Hit::Choice(t, k, v) if t.is_empty() && k == "language" => self.change_language(v),
            Hit::Choice(t, k, v) if t.is_empty() && k == "text_size" => self.change_text_size(v),
            Hit::Choice(t, k, v) => self.write(t, k, &toml_string(v)),
            Hit::Panel(name, on) => {
                let list = toggle_panel(&self.cfg.tabs, name, on);
                if list.is_empty() {
                    return; // 最後の1枚は残す。
                }
                self.write_all("", &[("tabs", &toml_array(&list))]);
            }
            Hit::MoveTab(name, delta) => {
                let list = move_tab(&self.cfg.tabs, name, delta);
                if list != self.cfg.tabs {
                    self.write_all("", &[("tabs", &toml_array(&list))]);
                }
            }
            Hit::Theme(name) => self.write("", "theme", &toml_string(&name)),
            Hit::ResetPosition => self.write("island", "position", &slider_toml(DEFAULT_ISLAND_POSITION, 0.01)),
            Hit::OpenData => shell_open(&config::data_dir().to_string_lossy()),
            Hit::OpenConfig => shell_open(&config::config_path().to_string_lossy()),
            Hit::ImportBackup(pick) => self.start_import(pick),
            Hit::UpdateCheck => self.start_update_check(),
            Hit::BridgeCopy => {
                if let Some(token) = crate::bridge::current_token() {
                    self.bridge_copied = crate::clipboard::watch::write(
                        self.hwnd,
                        crate::clipboard::watch::Payload::Text(&token),
                    )
                    .is_ok();
                }
            }
            Hit::BridgeRegenerate => {
                self.bridge_copied = false;
                let _ = crate::bridge::regenerate_token();
            }
            Hit::UpdateInstall => self.install_update(),
            Hit::UpdateSkip => self.skip_update(),
            Hit::UpdateNotes => {
                if let Some(release) = &self.update_release {
                    if release
                        .html_url
                        .starts_with("https://github.com/Samek86/ScrollPocket2/releases/")
                    {
                        shell_open(&release.html_url);
                    }
                }
            }
            Hit::Slider(i, track) => {
                self.hide_desc_tooltip();
                unsafe {
                    SetCapture(self.hwnd);
                }
                self.drag = Some((i, track, 0.0));
                self.on_drag(x);
                return;
            }
            Hit::Cal(h) => self.on_calendar(h),
            Hit::TeamRootFocus => {
                self.team_root.focus(self.hwnd);
                self.team_root.press(x, y);
                self.team_drag = true;
                unsafe {
                    SetCapture(self.hwnd);
                }
            }
            Hit::TeamRootBrowse => {
                self.team_root.release();
                let title = i18n::text_in(self.cfg.language, key::TEAM_ROOT).to_owned();
                if let Some(path) = pick_import_folder(&title) {
                    self.team_root.text = path.to_string_lossy().into_owned();
                    self.apply_team_root();
                }
            }
            Hit::TeamRootApply => self.apply_team_root(),
            Hit::Shortcut(job) => {
                if capturing != Some(job) {
                    self.capturing = Some(job);
                    self.shortcut_notice = None;
                }
            }
            Hit::ResetShortcut(job) => self.assign_shortcut(job, job.default_hotkey()),
        }
        self.redraw();
    }

    /// Saves the key and, when it was used elsewhere, turns that other one
    /// off. The whole table is written in one go.
    fn assign_shortcut(&mut self, job: Job, key: Hotkey) {
        let language = self.cfg.language;
        let mut writes: Vec<(&str, String)> = vec![(job.config_key(), key.config_string())];
        let mut names = Vec::new();
        for other in shortcut_conflicts(&self.cfg, job, key) {
            writes.push((other.config_key(), "off".to_string()));
            names.push(i18n::text_in(language, shortcut_label_key(other)));
        }
        let refs: Vec<(&str, &str)> = writes.iter().map(|(k, v)| (*k, v.as_str())).collect();
        self.write_all("shortcuts", &refs);
        self.shortcut_notice = (!names.is_empty()).then(|| {
            format!(
                "{} ({})",
                i18n::text_in(language, key::SHORTCUT_CONFLICT),
                names.join(", ")
            )
        });
    }

    /// The next key combination for the row being edited. Esc cancels,
    /// Delete/Backspace turn it off, and a modifier is required.
    fn on_capture_key(&mut self, vk: u16) {
        let Some(job) = self.capturing else { return };
        if vk == VK_ESCAPE.0 {
            self.capturing = None;
            self.redraw();
            return;
        }
        if hotkeys::is_modifier_key(vk) {
            return;
        }
        if vk == VK_DELETE.0 || vk == VK_BACK.0 {
            self.capturing = None;
            self.assign_shortcut(job, Hotkey::default());
            self.redraw();
            return;
        }
        let Some(key) = Hotkey::from_parts(hotkeys::pressed_modifiers(), vk) else {
            self.shortcut_notice = Some(
                i18n::text_in(self.cfg.language, key::SHORTCUT_NEED_MODIFIER).to_string(),
            );
            self.redraw();
            return;
        };
        self.capturing = None;
        self.assign_shortcut(job, key);
        self.redraw();
    }

    fn on_calendar(&mut self, h: CalHit) {
        match h {
            CalHit::Provider(i) => self.provider = i,
            CalHit::Open(i) => shell_open(PROVIDERS[i.min(PROVIDERS.len() - 1)].page),
            CalHit::Paste => {
                // Only on a press: the clipboard is read once and not kept.
                let text = crate::clipboard::watch::read_text(self.hwnd).unwrap_or_default();
                feeds::add(&text);
                unsafe {
                    SetTimer(Some(self.hwnd), TIMER_CHECK, CHECK_MS, None);
                }
            }
            CalHit::Remove(i) => feeds::remove(i),
        }
    }

    fn slider_of(&self, i: usize) -> Option<(&'static str, &'static str, f32, f32, f32)> {
        match self.pages[self.page].rows.get(i)?.control {
            Control::Slider { table, key, min, max, step, .. } => Some((table, key, min, max, step)),
            _ => None,
        }
    }

    fn on_drag(&mut self, x: f32) {
        let Some((i, track, _)) = self.drag else { return };
        let Some((_, _, min, max, step)) = self.slider_of(i) else { return };
        let v = slider_value((x - track.x) / track.w, min, max, step);
        self.drag = Some((i, track, v));
        self.redraw();
    }

    fn on_drag_end(&mut self) {
        unsafe {
            let _ = ReleaseCapture();
        }
        let Some((i, _, v)) = self.drag.take() else { return };
        if let Some((t, k, _, _, step)) = self.slider_of(i) {
            self.write(t, k, &slider_toml(v, step));
        }
        self.redraw();
    }
    fn apply_team_root(&mut self) {
        let path = self.team_root.text.trim().to_string();
        self.team_root.release();
        self.write("team", "root_path", &toml_string(&path));
        self.team_root.text = self.cfg.team.root_path.clone();
    }

    /// Checks the configured root off the UI thread. A disabled team is never
    /// looked at, and only a change of the switch or path starts a check.
    fn refresh_team_status(&mut self, force: bool) {
        let key = (self.cfg.team.enabled, self.cfg.team.root_path.clone());
        if !force && self.team_status_key.as_ref() == Some(&key) {
            return;
        }
        self.team_status_key = Some(key);
        self.team_generation = self.team_generation.wrapping_add(1);
        let generation = self.team_generation;
        if !self.cfg.team.enabled {
            self.team_status = Connection::Disabled;
            self.team_checking = false;
            return;
        }
        self.team_checking = true;
        self.team_status = Connection::NotSet;
        let cfg = self.cfg.team.clone();
        let tx = self.team_tx.clone();
        let hwnd = self.hwnd.0 as isize;
        let spawned = std::thread::Builder::new()
            .name("team-status".into())
            .spawn(move || {
                let status = team::connection(&cfg);
                if tx.send((generation, status)).is_ok() {
                    unsafe {
                        let _ = PostMessageW(
                            Some(HWND(hwnd as *mut _)),
                            WM_TEAM_STATUS,
                            WPARAM(0),
                            LPARAM(0),
                        );
                    }
                }
            });
        if let Err(e) = spawned {
            log::debug(&format!("team status check failed to start: {e}"));
            self.team_checking = false;
            self.team_status = Connection::NotSet;
        }
    }

    /// The title bar follows the selected theme, also while the window is open.
    fn apply_titlebar(&self) {
        glass(self.hwnd, self.cfg.active_theme().is_light());
    }

    /// Sets one key in config.toml (the island reloads it by itself).
    fn write(&mut self, table: &str, key: &str, value: &str) {
        self.write_all(table, &[(key, value)]);
    }

    /// A language change also selects that language's holiday country, once.
    /// Picking the language that is already active changes nothing.
    fn change_language(&mut self, code: &str) {
        let language = i18n::Language::from_code(code);
        if language == self.cfg.language {
            return;
        }
        match super::edit::save_language_and_holidays(language) {
            Ok(c) => self.apply_saved(c),
            Err(e) => log::debug(&format!("settings: {e}")),
        }
    }

    /// Text-size codes changed meaning in version 2, so save the version too.
    fn change_text_size(&mut self, code: &str) {
        match super::edit::save_text_size(code) {
            Ok(c) => self.apply_saved(c),
            Err(e) => log::debug(&format!("settings: {e}")),
        }
    }

    fn write_all(&mut self, table: &str, keys: &[(&str, &str)]) {
        match super::edit::save_keys(table, keys) {
            Ok(c) => {
                self.apply_saved(c);
                if table == "team" {
                    self.team_root.text = self.cfg.team.root_path.clone();
                    self.refresh_team_status(true);
                }
            }
            Err(e) => log::debug(&format!("settings: {e}")),
        }
    }

    fn apply_saved(&mut self, cfg: Config) {
        self.cfg = cfg;
        i18n::set_language(self.cfg.language);
        i18n::set_clock_format(self.cfg.clock_format);
        crate::ui::painter::set_text_scale(self.cfg.text_size.scale());
        self.pages = pages_for(&self.cfg);
        self.apply_titlebar();
    }
}

/// The top part of a row (where label and control sit) for rows without a description.
const TOP_ROW_H: f32 = 52.0;


/// Side padding inside the appearance preview's open-island card. The
/// sample text and progress bar share this inset so neither touches the
/// card edge and the ellipsis stays inside it.
const PREVIEW_INSET: f32 = 16.0;

/// Gap kept between a row's description and its right-hand control.
const DESC_CONTROL_GAP: f32 = 12.0;

/// Width available to a row's label/description: from the row's left inset
/// to just before the control, never past the row's right inset and never
/// negative in a narrow window.
fn desc_width(row: RectF, control_left: f32) -> f32 {
    let left = row.x + 18.0;
    let right_limit = row.x + row.w - 18.0;
    (control_left.min(right_limit) - DESC_CONTROL_GAP - left).clamp(0.0, (row.w - 36.0).max(0.0))
}

/// Whether a description measured at `measured` DIPs is ellipsised in
/// `available` DIPs (and so needs a hover tooltip with the full text).
fn desc_is_truncated(measured: f32, available: f32) -> bool {
    measured > available + 0.5
}

fn preview_content_rect(open: RectF) -> RectF {
    RectF {
        x: open.x + PREVIEW_INSET,
        w: (open.w - 2.0 * PREVIEW_INSET).max(0.0),
        ..open
    }
}

/// Theme cards.
const CARD_W: f32 = 104.0;
const CARD_GAP: f32 = 14.0;
const CARD_STEP: f32 = 76.0;

/// How many fit side by side in a row this wide.
fn themes_in_row(w: f32) -> usize {
    ((w - 36.0 + CARD_GAP) / (CARD_W + CARD_GAP)).max(1.0) as usize
}

fn row_height(r: &Row, w: f32, themes: usize) -> f32 {
    match r.control {
        Control::Themes => 62.0 + themes.div_ceil(themes_in_row(w)) as f32 * CARD_STEP,
        Control::DataFolder => 150.0,
        Control::ImportBackup => 180.0,
        Control::UpdateCheck => 124.0,
        Control::BridgeToken => 124.0,
        Control::TeamRoot => 100.0,
        Control::Calendars => calendars::height(feeds::feeds().len()),
        _ if r.desc.is_empty() => TOP_ROW_H,
        _ => 64.0,
    }
}

fn seg_w(p: &Painter, label: &str) -> f32 {
    let style = TextStyle {
        size: 12.0,
        weight: 600,
        ..TextStyle::default()
    };
    label_button_width_for(p, label, &style, 10.0, false)
}

/// An on/off switch with its right edge at `right`; returns its rect.
pub fn switch(p: &mut Painter, right: f32, cy: f32, on: bool) -> RectF {
    let t = RectF { x: right - 42.0, y: cy - 11.0, w: 42.0, h: 22.0 };
    p.round_rect(t, 11.0, if on { p.theme.accent } else { faint(p.theme.text, 0x30) });
    let kx = if on { t.x + t.w - 11.0 } else { t.x + 11.0 };
    p.circle(kx, cy, 8.0, if on { p.theme.on_accent() } else { faint(p.theme.text, 0xE0) });
    t
}

/// Paints the window's opaque background.
fn background(p: &mut Painter, w: f32, h: f32) {
    p.round_rect(RectF { x: 0.0, y: 0.0, w, h }, 0.0, p.theme.tint);
}

/// 初代バックアップのフォルダーを選ぶ。閉じられたら None。
fn pick_import_folder(title: &str) -> Option<PathBuf> {
    unsafe {
        let dialog: IFileOpenDialog =
            CoCreateInstance(&FileOpenDialog, None, CLSCTX_INPROC_SERVER).ok()?;
        dialog
            .SetOptions(dialog.GetOptions().ok()? | FOS_PICKFOLDERS | FOS_FORCEFILESYSTEM)
            .ok()?;
        let title = HSTRING::from(title);
        dialog.SetTitle(&title).ok()?;
        // 閉じただけならここが失敗する。
        dialog.Show(None).ok()?;
        let item = dialog.GetResult().ok()?;
        let p = item.GetDisplayName(SIGDN_FILESYSPATH).ok()?;
        let path = PathBuf::from(p.to_string().unwrap_or_default());
        CoTaskMemFree(Some(p.0 as *const _));
        if path.as_os_str().is_empty() { None } else { Some(path) }
    }
}

/// 初代バックアップの zip を選ぶ。閉じられたら None。
fn pick_import_zip(title: &str) -> Option<PathBuf> {
    unsafe {
        let dialog: IFileOpenDialog =
            CoCreateInstance(&FileOpenDialog, None, CLSCTX_INPROC_SERVER).ok()?;
        dialog
            .SetOptions(
                dialog.GetOptions().ok()? | FOS_FORCEFILESYSTEM | FOS_FILEMUSTEXIST | FOS_PATHMUSTEXIST,
            )
            .ok()?;
        let filter = [COMDLG_FILTERSPEC { pszName: w!("Zip"), pszSpec: w!("*.zip") }];
        dialog.SetFileTypes(&filter).ok()?;
        let title = HSTRING::from(title);
        dialog.SetTitle(&title).ok()?;
        // 閉じただけならここが失敗する。
        dialog.Show(None).ok()?;
        let item = dialog.GetResult().ok()?;
        let p = item.GetDisplayName(SIGDN_FILESYSPATH).ok()?;
        let path = PathBuf::from(p.to_string().unwrap_or_default());
        CoTaskMemFree(Some(p.0 as *const _));
        if path.as_os_str().is_empty() { None } else { Some(path) }
    }
}

/// 取り込み結果を日本語で一行にする。
fn import_summary(report: &ImportReport) -> String {
    let what = match report.source {
        SourceKind::Backup => "バックアップ",
        SourceKind::LiveData => "初代の実データ",
    };
    let counts = format!(
        "Config {}件 / FavoriteData {}件\nMemoVault {}件 / StickyNoteVault {}件 / Capture {}件",
        report.config_files,
        report.favorite_files,
        report.memo_files,
        report.sticky_files,
        report.capture_files
    );
    let backup = report
        .backup_dir
        .file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_default();
    let mut last = format!("計{}ファイル", report.total_files);
    if report.setting_yaml {
        last.push_str("（ScrollPocketSetting.yaml を含む）");
    }
    last.push_str(&format!("。退避: {backup}"));
    format!("{what}を取り込みました\n{counts}\n{last}")
}

fn draw_data(p: &mut Painter, r: RectF, hits: &mut Vec<(RectF, Hit)>) {
    let mono = TextStyle { size: 12.0, color: faint(p.theme.text, 0xD8), mono: true, ..TextStyle::default() };
    let dir = config::data_dir();
    p.text(&dir.to_string_lossy(), RectF { x: r.x + 18.0, y: r.y + 58.0, w: r.w - 36.0, h: 18.0 }, &mono);
    draw_buttons(p, r.x + 18.0, r.y + 86.0, [("Open data folder", Hit::OpenData), ("Open config file", Hit::OpenConfig)], hits);
}

fn draw_buttons<const N: usize>(p: &mut Painter, mut x: f32, y: f32, all: [(&str, Hit); N], hits: &mut Vec<(RectF, Hit)>) {
    for (label, hit) in all {
        let b = button(p, x, y, label);
        hits.push((b, hit));
        x += b.w + 10.0;
    }
}

/// The width `button` needs for `label`.
fn button_width(p: &Painter, label: &str) -> f32 {
    let style = TextStyle {
        size: 12.0,
        weight: 600,
        ..TextStyle::default()
    };
    label_button_width_for(p, label, &style, 13.0, false)
}

/// A pill button at (`x`, `y`); returns where it is.
fn button(p: &mut Painter, x: f32, y: f32, label: &str) -> RectF {
    let b = RectF { x, y, w: button_width(p, label), h: 30.0 };
    p.round_rect(b, 15.0, faint(p.theme.text, 0x1C));
    let st = TextStyle { size: 12.0, weight: 600, color: p.theme.text, align: Align::Center, ..TextStyle::default() };
    draw_label_button(p, b, label, &st);
    b
}

/// タブの上下移動ボタン。押せないときは色を落とす。
fn order_button(p: &mut Painter, x: f32, cy: f32, w: f32, label: &str, enabled: bool) -> RectF {
    let b = RectF { x, y: cy - 15.0, w, h: 30.0 };
    p.round_rect(b, 15.0, if enabled { faint(p.theme.text, 0x1C) } else { faint(p.theme.text, 0x0A) });
    let color = if enabled { p.theme.text } else { faint(p.theme.text, 0x50) };
    let st = TextStyle { size: 12.0, weight: 600, color, align: Align::Center, ..TextStyle::default() };
    draw_label_button(p, b, label, &st);
    b
}


fn capitalise(s: &str) -> String {
    let mut c = s.chars();
    c.next().map(|f| f.to_uppercase().chain(c).collect()).unwrap_or_default()
}

fn read_config() -> Config {
    let text = std::fs::read_to_string(config::config_path()).unwrap_or_default();
    let cfg = config::parse(&text).unwrap_or_default();
    i18n::set_language(cfg.language);
    i18n::set_clock_format(cfg.clock_format);
    cfg
}

fn shell_open(path: &str) {
    unsafe {
        ShellExecuteW(None, w!("open"), &HSTRING::from(path), None, None, SW_SHOWNORMAL);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn work(left: i32, top: i32, right: i32, bottom: i32) -> RectI {
        RectI { left, top, right, bottom }
    }

    #[test]
    fn description_stops_before_the_control() {
        let row = RectF { x: 100.0, y: 0.0, w: 652.0, h: 64.0 };
        // A slider's value starts 322 DIPs from the row's right inset.
        let control_left = row.x + row.w - 18.0 - 322.0;
        let w = desc_width(row, control_left);
        assert_eq!(row.x + 18.0 + w + DESC_CONTROL_GAP, control_left);
        // A control below the description leaves almost the whole row.
        assert_eq!(desc_width(row, row.x + row.w - 18.0), row.w - 48.0);
        // A narrow row never yields a negative width.
        let narrow = RectF { w: 120.0, ..row };
        assert_eq!(desc_width(narrow, narrow.x + 20.0), 0.0);
    }

    #[test]
    fn only_truncated_descriptions_get_a_tooltip() {
        assert!(!desc_is_truncated(100.0, 200.0));
        assert!(!desc_is_truncated(200.4, 200.0));
        assert!(desc_is_truncated(260.0, 200.0));
    }

    #[test]
    fn appearance_preview_content_keeps_side_padding() {
        let open = RectF { x: 100.0, y: 20.0, w: 220.0, h: 98.0 };
        let content = preview_content_rect(open);
        assert_eq!(content.x - open.x, PREVIEW_INSET);
        assert_eq!(open.x + open.w - (content.x + content.w), PREVIEW_INSET);
    }

    #[test]
    fn settings_centres_on_the_primary_work_area() {
        // 1920x1040 work area (taskbar excluded), 940x660 at 100%.
        let placed = centred_window_rect(work(0, 0, 1920, 1040), START_W, START_H, 1.0);
        assert_eq!(placed, work(490, 190, 1430, 850));
    }

    #[test]
    fn settings_centres_on_a_negative_coordinate_monitor() {
        // A 2560x1400 work area entirely left of the primary monitor.
        let placed = centred_window_rect(work(-2560, 0, 0, 1400), START_W, START_H, 1.0);
        assert_eq!(placed, work(-1750, 370, -810, 1030));
        assert!(placed.right <= 0);
    }

    #[test]
    fn settings_size_follows_the_target_monitor_dpi() {
        // Same DIP size on a 150% monitor: 1410x990 physical pixels.
        let placed = centred_window_rect(work(1920, 0, 4480, 1400), START_W, START_H, 1.5);
        assert_eq!((placed.width(), placed.height()), (1410, 990));
        assert_eq!(placed, work(2495, 205, 3905, 1195));
        // A 125% monitor above the primary (negative top).
        let placed = centred_window_rect(work(0, -1440, 2560, -40), START_W, START_H, 1.25);
        assert_eq!((placed.width(), placed.height()), (1175, 825));
        assert!(placed.top >= -1440 && placed.bottom <= -40);
    }

    #[test]
    fn settings_never_leaves_a_small_work_area() {
        // Work area smaller than the window at this DPI: clamp the size to
        // the work area instead of spilling onto the next monitor.
        let placed = centred_window_rect(work(-1280, 0, 0, 680), START_W, START_H, 1.5);
        assert_eq!(placed, work(-1280, 0, 0, 680));
        // A narrow but tall work area clamps only the width.
        let placed = centred_window_rect(work(0, 0, 800, 1400), START_W, START_H, 1.0);
        assert_eq!(placed, work(0, 370, 800, 1030));
    }
}
