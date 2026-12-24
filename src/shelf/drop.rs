//! Files dragged onto the open island: for the shelf, the tools, or the
//! favourites tab.

use std::sync::atomic::{AtomicBool, AtomicI32, AtomicU64, Ordering};

use windows::Win32::Foundation::{HGLOBAL, HWND, POINTL};
use windows::Win32::System::Com::{DVASPECT_CONTENT, FORMATETC, IDataObject, TYMED_HGLOBAL};
use windows::Win32::System::DataExchange::RegisterClipboardFormatW;
use windows::Win32::System::Memory::{GlobalLock, GlobalSize, GlobalUnlock};
use windows::Win32::System::Ole::{
    CF_HDROP, CF_UNICODETEXT, DROPEFFECT, DROPEFFECT_COPY, DROPEFFECT_LINK, DROPEFFECT_NONE,
    IDropTarget, IDropTarget_Impl, RegisterDragDrop, ReleaseStgMedium,
};
use windows::Win32::System::SystemServices::MODIFIERKEYS_FLAGS;
use windows::Win32::UI::Shell::HDROP;
use windows::core::{Ref, Result, implement, w};

use super::News;
use crate::clipboard::dragout;
use crate::clipboard::watch::files_in;
use crate::events::{AppEvent, EventSender};
use crate::favorites::{self, News as FavoriteNews};
use crate::log;
use crate::presence::DragNews;
use crate::tools;
use crate::tools::convert::kind_of;

fn hdrop_format() -> FORMATETC {
    FORMATETC {
        cfFormat: CF_HDROP.0,
        ptd: std::ptr::null_mut(),
        dwAspect: DVASPECT_CONTENT.0,
        lindex: -1,
        tymed: TYMED_HGLOBAL.0 as u32,
    }
}

fn format(cf: u16) -> FORMATETC {
    FORMATETC {
        cfFormat: cf,
        ptd: std::ptr::null_mut(),
        dwAspect: DVASPECT_CONTENT.0,
        lindex: -1,
        tymed: TYMED_HGLOBAL.0 as u32,
    }
}

/// The files a shell drag carries.
fn dropped_files(data: &IDataObject) -> Vec<String> {
    unsafe {
        let Ok(mut m) = data.GetData(&hdrop_format()) else {
            return Vec::new();
        };
        let files = files_in(HDROP(m.u.hGlobal.0));
        ReleaseStgMedium(&mut m);
        files
    }
}

fn bytes_in(data: &IDataObject, cf: u16) -> Option<Vec<u8>> {
    unsafe {
        let mut m = data.GetData(&format(cf)).ok()?;
        let handle = HGLOBAL(m.u.hGlobal.0);
        let len = GlobalSize(handle);
        let ptr = GlobalLock(handle) as *const u8;
        let bytes = if ptr.is_null() || len == 0 {
            Vec::new()
        } else {
            std::slice::from_raw_parts(ptr, len).to_vec()
        };
        let _ = GlobalUnlock(handle);
        ReleaseStgMedium(&mut m);
        Some(bytes)
    }
}

fn wide(bytes: &[u8]) -> String {
    let units: Vec<u16> = bytes
        .chunks_exact(2)
        .map(|c| u16::from_le_bytes([c[0], c[1]]))
        .take_while(|&u| u != 0)
        .collect();
    String::from_utf16_lossy(&units)
}

fn text_bytes(bytes: &[u8]) -> String {
    let end = bytes.iter().position(|&b| b == 0).unwrap_or(bytes.len());
    String::from_utf8_lossy(&bytes[..end]).into_owned()
}

/// A browser drag carries its address as a URL or as text/HTML.
fn dropped_url(data: &IDataObject) -> Option<String> {
    unsafe {
        for (name, utf16) in [
            (w!("UniformResourceLocatorW"), true),
            (w!("UniformResourceLocator"), false),
            (w!("text/html"), false),
        ] {
            let cf = RegisterClipboardFormatW(name) as u16;
            if cf == 0 {
                continue;
            }
            if let Some(bytes) = bytes_in(data, cf) {
                let text = if utf16 { wide(&bytes) } else { text_bytes(&bytes) };
                if let Some(url) = favorites::extract_url(&text) {
                    return Some(url);
                }
            }
        }
    }
    if let Some(bytes) = bytes_in(data, CF_UNICODETEXT.0) {
        return favorites::extract_url(&wide(&bytes));
    }
    None
}

fn payload(data: &IDataObject) -> (Vec<String>, Option<String>) {
    (dropped_files(data), dropped_url(data))
}

/// Which of the tabs that take files there are.
static SHELF: AtomicBool = AtomicBool::new(false);
static TOOLS: AtomicBool = AtomicBool::new(false);
static FAVORITES: AtomicBool = AtomicBool::new(false);
static FAVORITES_ACTIVE: AtomicBool = AtomicBool::new(false);

pub fn set_tabs(shelf: bool, tools: bool) {
    SHELF.store(shelf, Ordering::Relaxed);
    TOOLS.store(tools, Ordering::Relaxed);
}

/// Whether a favourites tab exists, and whether it is the one being shown.
pub fn set_favorites(present: bool, active: bool) {
    FAVORITES.store(present, Ordering::Relaxed);
    FAVORITES_ACTIVE.store(active, Ordering::Relaxed);
}

#[implement(IDropTarget)]
struct Target {
    tx: EventSender,
    /// What is dragged can be used, and converted.
    good: AtomicBool,
    convert: AtomicBool,
    favorite: AtomicBool,
    /// Tick of the last Entered sent, so DragOver refreshes at most
    /// twice a second instead of flooding the UI thread.
    told_at: AtomicU64,
    x: AtomicI32,
    y: AtomicI32,
}

/// The files stay where they are: never a move.
fn taken(allowed: DROPEFFECT) -> DROPEFFECT {
    if allowed.0 & DROPEFFECT_COPY.0 != 0 {
        DROPEFFECT_COPY
    } else {
        DROPEFFECT(allowed.0 & DROPEFFECT_LINK.0)
    }
}

impl Target_Impl {
    fn set(&self, effect: *mut DROPEFFECT) {
        // SAFETY: OLE passes a valid effect for the call (checked anyway).
        if let Some(e) = unsafe { effect.as_mut() } {
            *e = if self.good.load(Ordering::Relaxed) {
                taken(*e)
            } else {
                DROPEFFECT_NONE
            };
        }
    }

    fn favorite(&self) -> bool {
        self.favorite.load(Ordering::Relaxed)
    }

    /// Says where it is, when it has moved (OLE asks all the time).
    fn over(&self, pt: &POINTL, first: bool) {
        let x = self.x.swap(pt.x, Ordering::Relaxed);
        let y = self.y.swap(pt.y, Ordering::Relaxed);
        let moved = first || (x, y) != (pt.x, pt.y);
        if !moved || !self.good.load(Ordering::Relaxed) {
            return;
        }
        if self.favorite() {
            self.tx.send(AppEvent::Favorite(FavoriteNews::Over { x: pt.x as f32, y: pt.y as f32 }));
        } else if SHELF.load(Ordering::Relaxed) {
            self.tx.send(AppEvent::Shelf(News::Over {
                x: pt.x,
                y: pt.y,
                convert: self.convert.load(Ordering::Relaxed),
            }));
        }
    }
}

impl IDropTarget_Impl for Target_Impl {
    fn DragEnter(
        &self,
        data: Ref<IDataObject>,
        _keys: MODIFIERKEYS_FLAGS,
        pt: &POINTL,
        effect: *mut DROPEFFECT,
    ) -> Result<()> {
        // Our own drags (a clipboard card, a file of the shelf) start over the island.
        let (files, url) = if dragout::running() {
            (Vec::new(), None)
        } else {
            data.as_ref().map(payload).unwrap_or_default()
        };
        let favorite = FAVORITES.load(Ordering::Relaxed) && FAVORITES_ACTIVE.load(Ordering::Relaxed);
        let convert = TOOLS.load(Ordering::Relaxed) && files.iter().any(|f| kind_of(f).is_some());
        let shelf = SHELF.load(Ordering::Relaxed);
        let for_favorite = favorite && (!files.is_empty() || url.is_some());
        self.favorite.store(for_favorite, Ordering::Relaxed);
        self.convert.store(convert, Ordering::Relaxed);
        self.good
            .store(for_favorite || convert || (shelf && !files.is_empty()), Ordering::Relaxed);
        if convert && !shelf && !for_favorite {
            self.tx.send(AppEvent::Tool(tools::News::DragIn));
        }
        if self.good.load(Ordering::Relaxed) {
            self.tx.send(AppEvent::FileDrag(DragNews::Entered));
        }
        self.over(pt, true);
        self.set(effect);
        Ok(())
    }

    fn DragOver(&self, _keys: MODIFIERKEYS_FLAGS, pt: &POINTL, effect: *mut DROPEFFECT) -> Result<()> {
        if self.good.load(Ordering::Relaxed) {
            let now = unsafe { windows::Win32::System::SystemInformation::GetTickCount64() };
            let last = self.told_at.load(Ordering::Relaxed);
            if now.saturating_sub(last) >= 500
                && self
                    .told_at
                    .compare_exchange(last, now, Ordering::Relaxed, Ordering::Relaxed)
                    .is_ok()
            {
                self.tx.send(AppEvent::FileDrag(DragNews::Entered));
            }
        }
        self.over(pt, false);
        self.set(effect);
        Ok(())
    }

    fn DragLeave(&self) -> Result<()> {
        if self.good.swap(false, Ordering::Relaxed) {
            self.tx.send(AppEvent::FileDrag(DragNews::Left));
        }
        self.tx.send(AppEvent::Shelf(News::Left));
        if self.favorite() {
            self.tx.send(AppEvent::Favorite(FavoriteNews::Left));
        }
        Ok(())
    }

    fn Drop(
        &self,
        data: Ref<IDataObject>,
        _keys: MODIFIERKEYS_FLAGS,
        pt: &POINTL,
        effect: *mut DROPEFFECT,
    ) -> Result<()> {
        self.set(effect);
        if !self.good.swap(false, Ordering::Relaxed) {
            return Ok(());
        }
        self.tx.send(AppEvent::FileDrag(DragNews::Dropped));
        let (files, url) = data.as_ref().map(payload).unwrap_or_default();
        self.tx.send(if self.favorite() {
            AppEvent::Favorite(FavoriteNews::Dropped {
                files,
                url,
                x: pt.x as f32,
                y: pt.y as f32,
            })
        } else if SHELF.load(Ordering::Relaxed) {
            AppEvent::Shelf(News::Dropped {
                files,
                x: pt.x,
                y: pt.y,
                convert: self.convert.load(Ordering::Relaxed),
            })
        } else {
            AppEvent::Tool(tools::News::Files(files))
        });
        Ok(())
    }
}

/// Lets the island take files.
pub fn accept(hwnd: HWND, tx: EventSender) {
    let (good, convert, favorite) = (
        AtomicBool::new(false),
        AtomicBool::new(false),
        AtomicBool::new(false),
    );
    let target: IDropTarget = Target {
        tx,
        good,
        convert,
        favorite,
        told_at: AtomicU64::new(0),
        x: AtomicI32::new(0),
        y: AtomicI32::new(0),
    }
    .into();
    if let Err(e) = unsafe { RegisterDragDrop(hwnd, &target) } {
        log::debug(&format!("island: no drops: {e}"));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows::Win32::System::Ole::DROPEFFECT_MOVE;

    #[test]
    fn a_dropped_file_is_never_moved() {
        assert_eq!(taken(DROPEFFECT_COPY | DROPEFFECT_MOVE | DROPEFFECT_LINK), DROPEFFECT_COPY);
        assert_eq!(taken(DROPEFFECT_MOVE | DROPEFFECT_LINK), DROPEFFECT_LINK);
        assert_eq!(taken(DROPEFFECT_MOVE), DROPEFFECT_NONE);
    }
}