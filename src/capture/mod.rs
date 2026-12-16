//! Capture: the first generation's capture pack.
//!
//! Region, window and fullscreen pictures are written to `Capture\Images`
//! with a thumbnail, kept in `Config\CaptureSetting.yaml`, and pinned to the
//! desktop as small always-on-top windows. Several pins can be compared side
//! by side.

pub mod data;
mod desktop_icons;
pub mod desktop;
pub mod grab;
pub mod ink;
pub mod panel;
pub mod path;

use std::cell::RefCell;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use windows::Win32::Foundation::HWND;
use windows::Win32::UI::Shell::ShellExecuteW;
use windows::Win32::UI::WindowsAndMessaging::{SW_HIDE, SW_SHOWNOACTIVATE, ShowWindow};
use windows::core::{HSTRING, w};

use crate::config::Theme;
use crate::events::{AppEvent, EventSender};
use crate::render::device::RenderDevice;

static LAST_CAPTURE_END_MS: AtomicU64 = AtomicU64::new(0);

/// Called when the selection overlay closes, so a Ctrl-drag inside it does
/// not open a path menu afterwards.
pub fn note_capture_finished() {
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as u64;
    LAST_CAPTURE_END_MS.store(now, Ordering::Relaxed);
}

pub fn captured_recently(ms: u64) -> bool {
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as u64;
    now.saturating_sub(LAST_CAPTURE_END_MS.load(Ordering::Relaxed)) < ms
}
pub use data::{CaptureItem, CaptureStatus, CaptureStore};
pub use panel::CapturePanel;

struct State {
    store: Option<CaptureStore>,
    desktop: Option<desktop::Desktop>,
    dev: Option<RenderDevice>,
    theme: Theme,
    island: HWND,
    tx: Option<EventSender>,
}

thread_local! {
    static STATE: RefCell<State> = const {
        RefCell::new(State {
            store: None,
            desktop: None,
            dev: None,
            theme: Theme {
                backdrop: crate::config::Backdrop::Solid,
                tint: crate::config::Rgba(0, 0, 0, 0xFF),
                text: crate::config::Rgba(0xFF, 0xFF, 0xFF, 0xFF),
                subtext: crate::config::Rgba(0xFF, 0xFF, 0xFF, 0x99),
                accent: crate::config::MAIN_COLOR,
            },
            island: HWND(std::ptr::null_mut()),
            tx: None,
        })
    };
}

/// Loads the history once and brings back the pins from last time.
pub fn init(dev: &RenderDevice, theme: &Theme, island: HWND, tx: EventSender) {
    STATE.with(|cell| {
        let mut state = cell.borrow_mut();
        state.dev = Some(dev.clone());
        state.theme = theme.clone();
        state.island = island;
        state.tx = Some(tx.clone());
        if state.store.is_none() {
            state.store = Some(CaptureStore::load(CaptureStore::file_path()));
        }
        if state.desktop.is_none() {
            state.desktop = Some(desktop::Desktop::new(dev.clone(), theme.clone(), island, tx));
        }
        let State { store, desktop, .. } = &mut *state;
        if let (Some(store), Some(desktop)) = (store.as_mut(), desktop.as_mut()) {
            desktop.restore(store);
        }
    });
}

pub fn set_theme(theme: &Theme) {
    STATE.with(|cell| {
        let mut state = cell.borrow_mut();
        state.theme = theme.clone();
        if let Some(desktop) = state.desktop.as_mut() {
            desktop.set_theme(theme);
        }
    });
}

pub fn with_store<R>(f: impl FnOnce(&mut CaptureStore) -> R) -> R {
    STATE.with(|cell| {
        let mut state = cell.borrow_mut();
        if state.store.is_none() {
            state.store = Some(CaptureStore::load(CaptureStore::file_path()));
        }
        f(state.store.as_mut().expect("capture store"))
    })
}

fn with_desktop<R>(f: impl FnOnce(&mut CaptureStore, &mut desktop::Desktop) -> R) -> Option<R> {
    STATE.with(|cell| {
        let mut state = cell.borrow_mut();
        if state.store.is_none() {
            state.store = Some(CaptureStore::load(CaptureStore::file_path()));
        }
        let State { store, desktop, .. } = &mut *state;
        match (store.as_mut(), desktop.as_mut()) {
            (Some(store), Some(desktop)) => Some(f(store, desktop)),
            _ => None,
        }
    })
}

pub fn on_window_message(raw: usize, hwnd: isize) {
    if raw == desktop::WindowMsg::Menu as usize {
        let hwnd = HWND(hwnd as *mut _);
        if let Some(id) = with_desktop(|_, desktop| desktop.id_for(hwnd)).flatten() {
            desktop::show_menu_for(id);
        }
        return;
    }
    with_desktop(|store, desktop| {
        desktop.on_message(store, raw, hwnd);
    });
}

/// Saves and closes the pinned windows when the app ends.
pub fn shutdown() {
    STATE.with(|cell| {
        let mut state = cell.borrow_mut();
        let State { store, desktop, .. } = &mut *state;
        if let (Some(store), Some(desktop)) = (store.as_mut(), desktop.as_mut()) {
            desktop.bake_all(store);
        }
        if let Some(store) = store.as_ref() {
            let _ = store.save();
        }
        state.desktop = None;
    });
}

/// Shows a history item on the desktop, pinned and topmost.
pub fn pin(id: &str) -> bool {
    with_desktop(|store, desktop| {
        let Some(item) = store.item_mut(id) else {
            return false;
        };
        item.set_status(CaptureStatus::Active);
        item.set_topmost(true);
        item.touch();
        let _ = store.save();
        desktop.open(store, id);
        true
    })
    .unwrap_or(false)
}

/// Hides a pin and marks it archived.
pub fn archive(id: &str) -> bool {
    with_desktop(|store, desktop| {
        desktop.bake_ink(store, id);
        let Some(item) = store.item_mut(id) else {
            return false;
        };
        item.set_status(CaptureStatus::Archived);
        item.touch();
        let _ = store.save();
        desktop.close(id);
        true
    })
    .unwrap_or(false)
}

pub fn bring_all() {
    with_desktop(|store, desktop| desktop.bring_all(store));
}
/// Ctrl+Alt+C: choose a region and pin it, or copy it when the capture
/// setting says clipboard only.
pub fn start_region_selection(hwnd: HWND) {
    let only_clipboard = with_store(|store| store.only_clipboard());
    // The island must not be in the picture.
    unsafe {
        let _ = ShowWindow(hwnd, SW_HIDE);
    }
    std::thread::sleep(Duration::from_millis(160));
    let shot = grab::select(grab::Mode::Region);
    note_capture_finished();
    unsafe {
        let _ = ShowWindow(hwnd, SW_SHOWNOACTIVATE);
    }
    let Some(shot) = shot else { return };
    if only_clipboard {
        copy_bgra(hwnd, shot.width, shot.height, &shot.bgra);
        return;
    }
    let place = Some(shot.rect);
    if add_shot(shot, "Screen", "", place).is_some() {
        notify_changed();
    }
}

/// The image file picker, also usable while the Capture tab is closed.
pub fn open_image_file(hwnd: HWND) {
    let Some(path) = panel::pick_image(hwnd) else { return };
    let Ok(bytes) = std::fs::read(&path) else { return };
    if add_image_bytes(&bytes, "File", &path).is_some() {
        notify_changed();
    }
}

/// The clipboard image as a new pinned capture, without opening the tab.
pub fn open_clipboard_image(hwnd: HWND) {
    let Some(bytes) = crate::clipboard::watch::read_image(hwnd) else { return };
    if add_image_bytes(&bytes, "Clipboard", "").is_some() {
        notify_changed();
    }
}

pub fn toggle_desktop_icons() -> bool {
    desktop_icons::toggle()
}

fn notify_changed() {
    STATE.with(|cell| {
        if let Some(tx) = &cell.borrow().tx {
            tx.send(AppEvent::CaptureChanged);
        }
    });
}

/// Pins all active captures in a grid on the island's monitor.
pub fn compare() -> bool {
    with_desktop(|store, desktop| desktop.compare(store)).unwrap_or(false)
}

pub fn toggle_topmost(id: &str) -> bool {
    with_desktop(|store, desktop| {
        let Some(item) = store.item_mut(id) else {
            return false;
        };
        let topmost = !item.is_topmost();
        item.set_topmost(topmost);
        item.touch();
        let _ = store.save();
        desktop.sync(store, id);
        true
    })
    .unwrap_or(false)
}

pub fn toggle_opacity(id: &str) -> bool {
    with_desktop(|store, desktop| {
        let Some(item) = store.item_mut(id) else {
            return false;
        };
        let opacity = if item.opacity() < 0.95 { 1.0 } else { 0.65 };
        item.set_opacity(opacity);
        item.touch();
        let _ = store.save();
        desktop.sync(store, id);
        true
    })
    .unwrap_or(false)
}

/// Removes the history entry and its files.
pub fn delete_item(id: &str) -> bool {
    with_desktop(|store, desktop| {
        desktop.bake_ink(store, id);
        let Some(item) = store.remove(id) else {
            return false;
        };
        let _ = store.save();
        desktop.close(id);
        for path in [item_image(&item), item_thumbnail(&item)] {
            remove_file(&path);
        }
        true
    })
    .unwrap_or(false)
}

pub fn item_image(item: &CaptureItem) -> PathBuf {
    if item.image_path().trim().is_empty() {
        return PathBuf::new();
    }
    data::resolve_path(item.image_path(), "")
}

pub fn item_thumbnail(item: &CaptureItem) -> PathBuf {
    if item.thumbnail_path().trim().is_empty() {
        return PathBuf::new();
    }
    data::resolve_path(item.thumbnail_path(), "")
}

/// Only a real file strictly inside the data folder is removed. Both paths are
/// canonicalized, so `..`, a path outside the folder, or a path that does not
/// exist cannot delete anything.
fn remove_file(path: &Path) {
    remove_file_under(&crate::config::data_dir(), path);
}

fn remove_file_under(root: &Path, path: &Path) {
    if path.as_os_str().is_empty() {
        return;
    }
    let Ok(root) = std::fs::canonicalize(root) else {
        crate::log::debug(&format!(
            "capture: not deleting {}; the data folder could not be resolved",
            path.display()
        ));
        return;
    };
    let Ok(target) = std::fs::canonicalize(path) else {
        return;
    };
    if target == root || !target.starts_with(&root) {
        crate::log::debug(&format!(
            "capture: not deleting {} outside the data folder",
            target.display()
        ));
        return;
    }
    if let Err(e) = std::fs::remove_file(&target) {
        if e.kind() != std::io::ErrorKind::NotFound {
            crate::log::debug(&format!("deleting {} failed: {e}", target.display()));
        }
    }
}

pub fn open_capture_folder() {
    let dir = with_store(|store| store.image_dir());
    open_folder_at(dir);
}

pub(crate) fn open_folder_at(dir: PathBuf) {
    let _ = std::fs::create_dir_all(&dir);
    let path = HSTRING::from(dir.as_os_str());
    unsafe {
        ShellExecuteW(
            None,
            w!("open"),
            &path,
            windows::core::PCWSTR::null(),
            windows::core::PCWSTR::null(),
            windows::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL,
        );
    }
}

/// A clipboard line that is one path, without its surrounding quotes.
pub fn clipboard_path(text: &str) -> Option<String> {
    let normalized = text.replace("\r\n", "\n").replace('\r', "\n");
    let lines: Vec<&str> = normalized
        .split('\n')
        .map(str::trim)
        .filter(|line| !line.is_empty())
        .collect();
    if lines.len() != 1 {
        return None;
    }
    let mut path = lines[0].trim().to_string();
    if path.len() >= 2 && path.starts_with('"') && path.ends_with('"') {
        path = path[1..path.len() - 1].trim().to_string();
    }
    (!path.is_empty()).then_some(path)
}

/// Opens a path or URL from the clipboard, the first generation's button.
pub fn open_clipboard_path(hwnd: HWND) -> bool {
    let Some(text) = crate::clipboard::watch::read_text(hwnd) else {
        return false;
    };
    let Some(path) = clipboard_path(&text) else {
        return false;
    };
    let is_url = path.to_ascii_lowercase().starts_with("http://") || path.to_ascii_lowercase().starts_with("https://");
    if !is_url && !Path::new(&path).exists() {
        return false;
    }
    let path = HSTRING::from(path);
    unsafe {
        ShellExecuteW(
            None,
            w!("open"),
            &path,
            windows::core::PCWSTR::null(),
            windows::core::PCWSTR::null(),
            windows::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL,
        )
        .0 as isize
            > 32
    }
}

pub fn copy_item(hwnd: HWND, id: &str) -> bool {
    let Some(item) = with_store(|store| store.item(id).cloned()) else {
        return false;
    };
    copy_item_data(hwnd, &item)
}

pub(crate) fn copy_item_data(hwnd: HWND, item: &CaptureItem) -> bool {
    let path = item_image(item);
    let Ok(png) = std::fs::read(&path) else {
        return false;
    };
    let Ok(dib) = crate::clipboard::imaging::png_to_dib(&png) else {
        return false;
    };
    crate::clipboard::watch::write(hwnd, crate::clipboard::watch::Payload::Image { png: &png, dib: &dib }).is_ok()
}

/// Copies raw BGRA pixels (a fresh capture before it is saved).
pub fn copy_bgra(hwnd: HWND, width: u32, height: u32, bgra: &[u8]) -> bool {
    let Some(png) = encode_png(width, height, bgra) else {
        return false;
    };
    let dib = crate::clipboard::watch::dib_from_bgra(width, height, bgra);
    crate::clipboard::watch::write(hwnd, crate::clipboard::watch::Payload::Image { png: &png, dib: &dib }).is_ok()
}

fn encode_png(width: u32, height: u32, bgra: &[u8]) -> Option<Vec<u8>> {
    use windows::Win32::Graphics::Imaging::{CLSID_WICImagingFactory, IWICImagingFactory};
    use windows::Win32::System::Com::{CLSCTX_INPROC_SERVER, CoCreateInstance};
    if width == 0 || height == 0 || bgra.len() < (width as usize * height as usize * 4) {
        return None;
    }
    unsafe {
        let wic: IWICImagingFactory = CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER).ok()?;
        crate::render::picture::encode(&wic, width, height, bgra, crate::render::picture::Format::Png).ok()
    }
}

/// Adds an image file or clipboard image to history and pins it.
pub fn add_image_bytes(bytes: &[u8], kind: &str, source: &str) -> Option<String> {
    let (width, height, bgra) = crate::render::image::decode_pixels(bytes, u32::MAX).ok()?;
    add_shot(
        grab::Shot { width, height, bgra, rect: crate::layout::RectI::default() },
        kind,
        source,
        None,
    )
}

/// Writes a capture and its thumbnail, records it, and pins it.
pub fn add_shot(shot: grab::Shot, kind: &str, source: &str, place: Option<crate::layout::RectI>) -> Option<String> {
    if shot.width == 0 || shot.height == 0 {
        return None;
    }
    let id = crate::sticky::data::new_id();
    let (image_dir, thumb_dir, thumb_size, opacity) = with_store(|store| {
        (store.image_dir(), store.thumbnail_dir(), store.thumbnail_size().clamp(80, 360), store.default_opacity())
    });
    std::fs::create_dir_all(&image_dir).ok()?;
    std::fs::create_dir_all(&thumb_dir).ok()?;
    let base = format!("{}_{}", chrono::Local::now().format("%Y%m%d_%H%M%S_%3f"), id.replace('-', ""));
    let image_file = image_dir.join(format!("{base}.png"));
    let thumb_file = thumb_dir.join(format!("{base}.png"));
    let png = encode_png(shot.width, shot.height, &shot.bgra)?;
    std::fs::write(&image_file, &png).ok()?;
    if let Ok((tw, th, pixels)) = crate::render::image::decode_pixels(&png, thumb_size) {
        if let Some(thumb) = encode_png(tw, th, &pixels) {
            let _ = std::fs::write(&thumb_file, thumb);
        }
    }

    let mut item = CaptureItem::new(&id);
    item.set_image_path(&data::portable_path(&image_file));
    item.set_thumbnail_path(&data::portable_path(&thumb_file));
    item.set_source(kind, source);
    item.set_pixel_size(shot.width, shot.height);
    item.set_opacity(opacity);
    if let Some(rect) = place.filter(|r| r.width() >= 2 && r.height() >= 2) {
        let scale = scale_at(rect.left, rect.top);
        let (left, top) = (rect.left as f64 / scale as f64, rect.top as f64 / scale as f64);
        let (w, h) = (rect.width() as f64 / scale as f64, rect.height() as f64 / scale as f64);
        item.set_geometry(left, top, w.max(24.0), h.max(44.0));
        item.set_original_size(w.max(24.0), h.max(44.0));
    } else {
        let w = (shot.width as f64).clamp(48.0, 720.0);
        let h = (shot.height as f64).clamp(48.0, 520.0);
        let (left, top) = default_position(w, h);
        item.set_geometry(left, top, w, h);
        item.set_original_size(w, h);
    }
    item.touch();
    with_store(|store| {
        store.add(item);
        for (image, thumb) in store.trim_history() {
            remove_file(&image);
            remove_file(&thumb);
        }
        let _ = store.save();
    });
    pin(&id);
    Some(id)
}

fn scale_at(x: i32, y: i32) -> f32 {
    use windows::Win32::Foundation::POINT;
    use windows::Win32::Graphics::Gdi::{MONITOR_DEFAULTTONEAREST, MonitorFromPoint};
    let monitor = unsafe { MonitorFromPoint(POINT { x, y }, MONITOR_DEFAULTTONEAREST) };
    crate::monitors::info_for(monitor).map(|m| m.scale).unwrap_or(1.0).max(0.5)
}

fn default_position(w: f64, h: f64) -> (f64, f64) {
    use windows::Win32::Foundation::POINT;
    use windows::Win32::Graphics::Gdi::{MONITOR_DEFAULTTONEAREST, MonitorFromPoint};
    let mut cursor = POINT::default();
    unsafe {
        let _ = windows::Win32::UI::WindowsAndMessaging::GetCursorPos(&mut cursor);
    }
    let monitor = unsafe { MonitorFromPoint(cursor, MONITOR_DEFAULTTONEAREST) };
    let rect = crate::monitors::info_for(monitor)
        .map(|m| m.rect)
        .unwrap_or(crate::layout::RectI { left: 0, top: 0, right: 1920, bottom: 1080 });
    let count = with_store(|store| store.len());
    let offset = (count % 8) as f64 * 24.0;
    let scale = scale_at(cursor.x, cursor.y) as f64;
    let origin_left = rect.left as f64 / scale;
    let origin_top = rect.top as f64 / scale;
    let left = origin_left + 80.0 + offset;
    let top = origin_top + 80.0 + offset;
    let max_left = (rect.right as f64 / scale - w - 24.0).max(origin_left);
    let max_top = (rect.bottom as f64 / scale - h - 24.0).max(origin_top);
    (left.min(max_left), top.min(max_top))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_clipboard_path_is_one_unquoted_line() {
        assert_eq!(clipboard_path("  \"C:\\Temp\\a.png\" \r\n"), Some("C:\\Temp\\a.png".to_string()));
        assert_eq!(clipboard_path("one\ntwo"), None);
        assert_eq!(clipboard_path("   "), None);
    }

    #[test]
    fn deletes_stay_inside_the_canonical_data_root() {
        let root = std::env::temp_dir().join(format!(
            "scrollpocket2-capture-root-{}",
            std::process::id()
        ));
        let outside = std::env::temp_dir().join(format!(
            "scrollpocket2-capture-outside-{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&root);
        let _ = std::fs::remove_file(&outside);
        std::fs::create_dir_all(root.join("images")).unwrap();
        let inside = root.join("images").join("shot.png");
        std::fs::write(&inside, b"inside").unwrap();
        std::fs::write(&outside, b"keep").unwrap();

        remove_file_under(&root, &root.join("images").join("missing.png"));
        assert!(inside.is_file());
        remove_file_under(&root, &inside);
        assert!(!inside.exists());

        let escaped = root.join("..").join(outside.file_name().unwrap());
        assert!(escaped.components().any(|part| part == std::path::Component::ParentDir));
        remove_file_under(&root, &escaped);
        assert_eq!(std::fs::read(&outside).unwrap(), b"keep");

        remove_file_under(&root, &outside);
        assert_eq!(std::fs::read(&outside).unwrap(), b"keep");
        remove_file_under(&root, &root);
        assert!(root.is_dir());

        let _ = std::fs::remove_dir_all(&root);
        let _ = std::fs::remove_file(&outside);
    }
}