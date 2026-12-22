//! 上端ホイール用の低レベルマウスフック。
//!
//! keyhook.rs と同じく、専用のスレッドでフックしてメッセージループを回す。
//! フックではイベントを握り潰さず、必ず次のフックへ渡す。
//! 上端でのホイールだけを `AppEvent::TopEdgeWheel` として UI スレッドへ送る。

use std::cell::{Cell, OnceCell};
use std::sync::mpsc::Sender;
use std::thread::JoinHandle;

use windows::Win32::Foundation::{LPARAM, LRESULT, POINT, WPARAM};
use windows::Win32::Graphics::Gdi::{GetMonitorInfoW, MONITOR_DEFAULTTONEAREST, MONITORINFO, MonitorFromPoint};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Threading::GetCurrentThreadId;
use windows::Win32::UI::Input::KeyboardAndMouse::{GetAsyncKeyState, VK_CONTROL};
use windows::Win32::UI::WindowsAndMessaging::{
    CallNextHookEx, GetMessageW, HC_ACTION, MSG, MSLLHOOKSTRUCT, PM_NOREMOVE, PeekMessageW,
    PostThreadMessageW, SetWindowsHookExW, UnhookWindowsHookEx, WH_MOUSE_LL, WM_LBUTTONDOWN,
    WM_LBUTTONUP, WM_MOUSEWHEEL, WM_QUIT,
};

use crate::events::{AppEvent, EventSender};
use crate::layout::RectI;

/// モニター上辺からこの px 以内を「上端」とみなす（物理 px）。
/// 元の ScrollPocket と同じ 30px。たたまれたピルは約 34 DIP なので、
/// ピルに重なったカーソルでも上端ホイールとして扱う。
pub const TOP_EDGE_BAND_PX: i32 = 30;

/// ホイールの向き。上 = 奥へ回す、下 = 手前へ回す。
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum WheelDir {
    Up,
    Down,
}

thread_local! {
    /// フック手続きはフックを入れたスレッドで呼ばれるので、そこに sender を置く。
    static SENDER: OnceCell<EventSender> = const { OnceCell::new() };
}
#[derive(Clone, Copy)]
struct PathDrag {
    down: bool,
    candidate: bool,
    start: POINT,
}

thread_local! {
    /// A Ctrl+left drag that may end as a path quick menu.
    static PATH_DRAG: Cell<PathDrag> = const {
        Cell::new(PathDrag {
            down: false,
            candidate: false,
            start: POINT { x: 0, y: 0 },
        })
    };
}

fn control_down() -> bool {
    unsafe { GetAsyncKeyState(VK_CONTROL.0 as i32) < 0 }
}

/// フックとそのスレッド。drop すると両方を終える。
pub struct MouseHook {
    thread_id: u32,
    handle: Option<JoinHandle<()>>,
}

impl MouseHook {
    pub fn start(name: &str, tx: EventSender) -> Result<MouseHook, String> {
        let (ready_tx, ready_rx) = std::sync::mpsc::channel();
        let handle = std::thread::Builder::new()
            .name(name.into())
            .spawn(move || run(tx, &ready_tx))
            .map_err(|e| format!("{name}: {e}"))?;
        match ready_rx.recv() {
            Ok(Ok(thread_id)) => Ok(MouseHook { thread_id, handle: Some(handle) }),
            Ok(Err(e)) => Err(format!("{name}: {e}")),
            Err(_) => Err(format!("{name} ended early")),
        }
    }
}

impl Drop for MouseHook {
    fn drop(&mut self) {
        unsafe {
            let _ = PostThreadMessageW(self.thread_id, WM_QUIT, WPARAM(0), LPARAM(0));
        }
        // Join off this thread: a hook thread stuck in its procedure must
        // not freeze the UI (or the quit) waiting for it.
        if let Some(h) = self.handle.take() {
            let _ = std::thread::Builder::new()
                .name("mouse-hook-join".into())
                .spawn(move || {
                    let _ = h.join();
                });
        }
    }
}

fn run(tx: EventSender, ready: &Sender<windows::core::Result<u32>>) {
    let mut msg = MSG::default();
    let id = unsafe {
        // 自分宛に post する前にメッセージキューを作っておく。
        let _ = PeekMessageW(&mut msg, None, 0, 0, PM_NOREMOVE);
        GetCurrentThreadId()
    };
    SENDER.with(|sender| {
        let _ = sender.set(tx);
    });
    let hook = unsafe { GetModuleHandleW(None).and_then(|m| SetWindowsHookExW(WH_MOUSE_LL, Some(hook_proc), Some(m.into()), 0)) };
    let hook = match hook {
        Ok(h) => h,
        Err(e) => {
            let _ = ready.send(Err(e));
            return;
        }
    };
    let _ = ready.send(Ok(id));
    while unsafe { GetMessageW(&mut msg, None, 0, 0) }.0 > 0 {}
    unsafe {
        let _ = UnhookWindowsHookEx(hook);
    }
}

/// ホイールの移動量（120 が 1 ノッチ）から向きを返す。
pub fn wheel_direction(delta: i16) -> Option<WheelDir> {
    match delta {
        d if d > 0 => Some(WheelDir::Up),
        d if d < 0 => Some(WheelDir::Down),
        _ => None,
    }
}

/// `MSLLHOOKSTRUCT::mouseData` の上位ワードから向きを返す。
pub fn wheel_from_mouse_data(mouse_data: u32) -> Option<WheelDir> {
    wheel_direction((mouse_data >> 16) as u16 as i16)
}

/// `y` がモニター上辺 `monitor_top` から `TOP_EDGE_BAND_PX` 以内か。
/// 上辺より上（別モニター側）は含めない。
pub fn at_top_edge(y: i32, monitor_top: i32) -> bool {
    (0..=TOP_EDGE_BAND_PX).contains(&(y - monitor_top))
}

/// モニター矩形 `monitor` の上辺上（左右の範囲内）にあるか。
pub fn on_monitor_top_edge(x: i32, y: i32, monitor: RectI) -> bool {
    x >= monitor.left && x < monitor.right && at_top_edge(y, monitor.top)
}

/// カーソルのあるモニターの上辺にいるか。
fn at_cursor_monitor_top(pt: POINT) -> bool {
    unsafe {
        let monitor = MonitorFromPoint(pt, MONITOR_DEFAULTTONEAREST);
        if monitor.is_invalid() {
            return false;
        }
        let mut info = MONITORINFO { cbSize: size_of::<MONITORINFO>() as u32, ..Default::default() };
        if !GetMonitorInfoW(monitor, &mut info).as_bool() {
            return false;
        }
        let r = info.rcMonitor;
        let rect = RectI { left: r.left, top: r.top, right: r.right, bottom: r.bottom };
        on_monitor_top_edge(pt.x, pt.y, rect)
    }
}

unsafe extern "system" fn hook_proc(code: i32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    if code == HC_ACTION as i32 {
        // SAFETY: HC_ACTION's lParam points at the mouse hook struct.
        let info = unsafe { &*(lparam.0 as *const MSLLHOOKSTRUCT) };
        match wparam.0 as u32 {
            WM_MOUSEWHEEL => {
                if let Some(dir) = wheel_from_mouse_data(info.mouseData) {
                    if at_cursor_monitor_top(info.pt) {
                        SENDER.with(|sender| {
                            if let Some(tx) = sender.get() {
                                tx.send(AppEvent::TopEdgeWheel(dir));
                            }
                        });
                    }
                }
            }
            WM_LBUTTONDOWN => {
                let candidate = control_down();
                PATH_DRAG.with(|drag| {
                    drag.set(PathDrag {
                        down: true,
                        candidate,
                        start: info.pt,
                    });
                });
            }
            WM_LBUTTONUP => {
                let drag = PATH_DRAG.with(|drag| drag.replace(PathDrag {
                    down: false,
                    candidate: false,
                    start: POINT { x: 0, y: 0 },
                }));
                let far = (info.pt.x - drag.start.x).abs() >= 12
                    || (info.pt.y - drag.start.y).abs() >= 12;
                if drag.down && drag.candidate && far && control_down() {
                    SENDER.with(|sender| {
                        if let Some(tx) = sender.get() {
                            tx.send(AppEvent::PathDragged {
                                x: info.pt.x,
                                y: info.pt.y,
                            });
                        }
                    });
                }
            }
            _ => {}
        }
    }
    // スクロールはそのまま下のウィンドウへ流す。
    unsafe { CallNextHookEx(None, code, wparam, lparam) }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wheel_direction_follows_the_sign_of_the_delta() {
        assert_eq!(wheel_direction(120), Some(WheelDir::Up));
        assert_eq!(wheel_direction(1), Some(WheelDir::Up));
        assert_eq!(wheel_direction(-120), Some(WheelDir::Down));
        assert_eq!(wheel_direction(-1), Some(WheelDir::Down));
        assert_eq!(wheel_direction(0), None);
    }

    #[test]
    fn mouse_data_uses_its_signed_high_word() {
        assert_eq!(wheel_from_mouse_data(120u32 << 16), Some(WheelDir::Up));
        assert_eq!(wheel_from_mouse_data(((-120i16) as u16 as u32) << 16), Some(WheelDir::Down));
        assert_eq!(wheel_from_mouse_data(0), None);
    }

    #[test]
    fn the_top_edge_band_is_thirty_physical_pixels() {
        assert!(at_top_edge(100, 100));
        assert!(at_top_edge(100 + TOP_EDGE_BAND_PX, 100));
        assert!(!at_top_edge(100 + TOP_EDGE_BAND_PX + 1, 100));
        assert!(!at_top_edge(99, 100));
    }

    #[test]
    fn the_edge_is_checked_on_the_monitor_under_the_cursor() {
        let left = RectI { left: 0, top: 0, right: 1920, bottom: 1080 };
        let right = RectI { left: 1920, top: -200, right: 3840, bottom: 880 };
        assert!(on_monitor_top_edge(500, 2, left));
        assert!(on_monitor_top_edge(500, 20, left));
        assert!(on_monitor_top_edge(500, 30, left));
        assert!(!on_monitor_top_edge(500, 31, left));
        // 右のモニターは上辺が高いので、そこでは y = 2 は上端ではない。
        assert!(!on_monitor_top_edge(2500, 2, right));
        assert!(on_monitor_top_edge(2500, -198, right));
        assert!(on_monitor_top_edge(2500, -170, right));
        assert!(!on_monitor_top_edge(2500, -169, right));
        // モニターの左右のはみ出しは上端に含めない。
        assert!(!on_monitor_top_edge(1920, 0, left));
    }
}