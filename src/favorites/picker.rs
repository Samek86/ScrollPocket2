//! Windows' own file and folder dialogs for the favourite editor.
//!
//! The dialog runs on a thread of its own: the island stays live and the
//! answer comes back as an `AppEvent::FavoritePick`.

use std::sync::atomic::{AtomicBool, Ordering};

use windows::Win32::Foundation::HWND;
use windows::Win32::System::Com::{
    CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED, CoCreateInstance, CoInitializeEx, CoTaskMemFree,
};
use windows::Win32::UI::Shell::Common::COMDLG_FILTERSPEC;
use windows::Win32::UI::Shell::{
    FOS_FILEMUSTEXIST, FOS_FORCEFILESYSTEM, FOS_PATHMUSTEXIST, FOS_PICKFOLDERS, FileOpenDialog,
    IFileOpenDialog, SIGDN_FILESYSPATH,
};
use windows::core::{HSTRING, PCWSTR, w};

use super::PickTarget;
use crate::events::{AppEvent, EventSender};
use crate::log;

static OPEN: AtomicBool = AtomicBool::new(false);

pub fn pick(tx: EventSender, hwnd: HWND, target: PickTarget) {
    if OPEN.swap(true, Ordering::Relaxed) {
        return;
    }
    let hwnd = hwnd.0 as isize;
    let spawned = std::thread::Builder::new()
        .name("favourite-picker".into())
        .spawn(move || {
            let _ = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) };
            let paths = match pick_paths(HWND(hwnd as *mut _), target) {
                Ok(paths) => paths,
                Err(e) => {
                    // Closing the dialog without a choice is not an error.
                    log::debug(&format!("favourites: file dialog: {e}"));
                    Vec::new()
                }
            };
            tx.send(AppEvent::FavoritePick { target, paths });
            OPEN.store(false, Ordering::Relaxed);
        });
    if let Err(e) = spawned {
        OPEN.store(false, Ordering::Relaxed);
        log::debug(&format!("favourites: file dialog thread failed: {e}"));
    }
}

fn pick_paths(hwnd: HWND, target: PickTarget) -> windows::core::Result<Vec<String>> {
    unsafe {
        let dialog: IFileOpenDialog =
            CoCreateInstance(&FileOpenDialog, None, CLSCTX_INPROC_SERVER)?;
        let mut options = dialog.GetOptions()? | FOS_FORCEFILESYSTEM;
        if matches!(target, PickTarget::NewFolder | PickTarget::EditorFolder) {
            options |= FOS_PICKFOLDERS;
        } else {
            options |= FOS_FILEMUSTEXIST | FOS_PATHMUSTEXIST;
        }
        dialog.SetOptions(options)?;
        let title = HSTRING::from(match target {
            PickTarget::NewFile => "Add a file to favorites",
            PickTarget::NewFolder => "Add a folder to favorites",
            PickTarget::EditorPath => "Choose the target",
            PickTarget::EditorFolder => "Choose a folder",
            PickTarget::EditorIcon => "Choose an icon",
        });
        dialog.SetTitle(&title)?;
        if target == PickTarget::EditorIcon {
            let pattern = HSTRING::from("*.ico;*.png;*.exe;*.dll;*.icl");
            dialog.SetFileTypes(&[COMDLG_FILTERSPEC {
                pszName: w!("Icons"),
                pszSpec: PCWSTR(pattern.as_ptr()),
            }])?;
        }
        dialog.Show(Some(hwnd))?;
        let item = dialog.GetResult()?;
        let path = item.GetDisplayName(SIGDN_FILESYSPATH)?;
        let text = path.to_string().unwrap_or_default();
        CoTaskMemFree(Some(path.0 as *const _));
        Ok(if text.is_empty() { Vec::new() } else { vec![text] })
    }
}