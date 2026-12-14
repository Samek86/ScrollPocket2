//! The IME's own composition and candidate windows, placed at the caret.
//!
//! The IME draws them: `DefWindowProc` handles the messages. We only say
//! where they belong, in client pixels of the window that has the keyboard.

use windows::Win32::Foundation::{HWND, POINT};
use windows::Win32::UI::Input::Ime::{
    CANDIDATEFORM, COMPOSITIONFORM, CFS_CANDIDATEPOS, CFS_POINT, ImmGetContext, ImmReleaseContext,
    ImmSetCandidateWindow, ImmSetCompositionWindow,
};

/// Puts the composition window at (`x_px`, `y_px`) and the candidate window
/// just below a caret `h_px` high.
pub fn place(hwnd: HWND, x_px: i32, y_px: i32, h_px: i32) {
    unsafe {
        let context = ImmGetContext(hwnd);
        if context.is_invalid() {
            return;
        }
        let composition = COMPOSITIONFORM {
            dwStyle: CFS_POINT,
            ptCurrentPos: POINT { x: x_px, y: y_px },
            ..Default::default()
        };
        let _ = ImmSetCompositionWindow(context, &composition);
        let candidate = CANDIDATEFORM {
            dwIndex: 0,
            dwStyle: CFS_CANDIDATEPOS,
            ptCurrentPos: POINT {
                x: x_px,
                y: y_px + h_px,
            },
            ..Default::default()
        };
        let _ = ImmSetCandidateWindow(context, &candidate);
        let _ = ImmReleaseContext(hwnd, context);
    }
}