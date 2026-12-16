//! Empty text file in the front Explorer folder, then rename in place.
//!
//! Only CabinetWClass / ExploreWClass. Virtual folders and anything that
//! is not a real directory are left alone. The desktop is not a fallback.

use std::ffi::OsString;
use std::fs::OpenOptions;
use std::io::{self, ErrorKind};
use std::os::windows::ffi::OsStringExt;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread;
use std::time::Duration;

use windows::Win32::Foundation::{E_FAIL, HWND};
use windows::Win32::System::Com::{
    COINIT_APARTMENTTHREADED, CoInitializeEx, CoUninitialize, IBindCtx,
};
use windows::Win32::UI::Shell::{
    GPFIDL_DEFAULT, IFolderView, ILFree, IPersistFolder2, IShellBrowser, IShellFolder,
    SHCNE_CREATE, SHCNF_FLUSHNOWAIT, SHCNF_PATHW, SHChangeNotify, SHGetPathFromIDListEx,
    SVSI_DESELECTOTHERS, SVSI_EDIT, SVSI_ENSUREVISIBLE, SVSI_FOCUSED,
};
use windows::Win32::UI::WindowsAndMessaging::{
    GetClassNameW, GetForegroundWindow, SetForegroundWindow,
};
use windows::core::{Error, HSTRING, Interface, Result};

use crate::i18n::{self, key};
use crate::log;
use crate::preview::selection::explorer_browser;

/// SVSI_EDIT | SVSI_DESELECTOTHERS | SVSI_ENSUREVISIBLE | SVSI_FOCUSED.
const SELECT_EDIT: u32 =
    (SVSI_EDIT.0 | SVSI_DESELECTOTHERS.0 | SVSI_ENSUREVISIBLE.0 | SVSI_FOCUSED.0) as u32;

/// How long the shell is given to notice the new file before the one retry.
const RETRY_AFTER: Duration = Duration::from_millis(300);

/// Set for the whole create, and for the rename retry, so a second press
/// does not make another file while the first is still being named.
static BUSY: AtomicBool = AtomicBool::new(false);

struct BusyGuard {
    /// False once the retry thread is the one that must clear [`BUSY`].
    release: bool,
}

impl BusyGuard {
    fn try_enter() -> Option<Self> {
        BUSY.compare_exchange(false, true, Ordering::AcqRel, Ordering::Relaxed)
            .ok()?;
        Some(Self { release: true })
    }

    fn disarm(&mut self) {
        self.release = false;
    }
}

impl Drop for BusyGuard {
    fn drop(&mut self) {
        if self.release {
            BUSY.store(false, Ordering::Release);
        }
    }
}

struct RetryGuard;

impl Drop for RetryGuard {
    fn drop(&mut self) {
        BUSY.store(false, Ordering::Release);
    }
}

/// Creates the file when the foreground window is Explorer.
pub fn run() {
    let Some(mut busy) = BusyGuard::try_enter() else {
        return;
    };
    try_create(&mut busy);
}

fn try_create(busy: &mut BusyGuard) {
    let foreground = unsafe { GetForegroundWindow() };
    if !is_explorer_class(&window_class(foreground)) {
        return;
    }
    let browser = match explorer_browser(foreground) {
        Ok(browser) => browser,
        Err(e) => {
            log::debug(&format!("explorer new file: no active explorer tab: {e}"));
            return;
        }
    };
    let Some(folder) = folder_of(&browser) else {
        return;
    };
    let base = i18n::text(key::EXPLORER_NEW_FILE_NAME);
    let path = match create_empty_file(&folder, base) {
        Ok(path) => path,
        Err(e) => {
            log::debug(&format!(
                "explorer new file: could not create a file in {}: {e}",
                folder.display()
            ));
            return;
        }
    };
    log::debug(&format!("explorer new file: created {}", path.display()));
    notify_created(&path);
    let Some(name) = file_name(&path) else {
        log::debug(&format!(
            "explorer new file: {} has no file name",
            path.display()
        ));
        return;
    };
    let _ = unsafe { SetForegroundWindow(foreground) };
    if select_for_rename(&browser, &name) {
        return;
    }
    let bits = foreground.0 as isize;
    match thread::Builder::new()
        .name("explorer-new-file".into())
        .spawn(move || {
            let _clear = RetryGuard;
            thread::sleep(RETRY_AFTER);
            retry_rename(bits, name);
        }) {
        Ok(_) => busy.disarm(),
        Err(e) => log::debug(&format!("explorer new file: could not retry rename: {e}")),
    }
}

fn retry_rename(bits: isize, name: String) {
    let hr = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) };
    if hr.is_err() {
        log::debug(&format!(
            "explorer new file: COM init failed: {:#x}",
            hr.0 as u32
        ));
        return;
    }
    let _apartment = ComApartment;
    let hwnd = HWND(bits as *mut std::ffi::c_void);
    let _ = unsafe { SetForegroundWindow(hwnd) };
    match explorer_browser(hwnd) {
        Ok(browser) => {
            select_for_rename(&browser, &name);
        }
        Err(e) => log::debug(&format!(
            "explorer new file: retry lost the explorer window: {e}"
        )),
    }
}

struct ComApartment;

impl Drop for ComApartment {
    fn drop(&mut self) {
        unsafe { CoUninitialize() }
    }
}

fn window_class(hwnd: HWND) -> String {
    let mut buf = [0u16; 256];
    let n = unsafe { GetClassNameW(hwnd, &mut buf) }.max(0) as usize;
    String::from_utf16_lossy(&buf[..n])
}

fn is_explorer_class(class: &str) -> bool {
    matches!(class, "CabinetWClass" | "ExploreWClass")
}

fn folder_of(browser: &IShellBrowser) -> Option<PathBuf> {
    let path = match filesystem_folder(browser) {
        Ok(path) => path,
        Err(e) => {
            log::debug(&format!("explorer new file: folder path failed: {e}"));
            return None;
        }
    };
    if path.as_os_str().is_empty() || !path.is_dir() {
        log::debug(&format!(
            "explorer new file: not a file-system folder: {}",
            path.display()
        ));
        return None;
    }
    Some(path)
}

fn filesystem_folder(browser: &IShellBrowser) -> Result<PathBuf> {
    unsafe {
        let view = browser.QueryActiveShellView()?;
        let persist = view.cast::<IFolderView>()?.GetFolder::<IPersistFolder2>()?;
        let pidl = persist.GetCurFolder()?;
        if pidl.is_null() {
            return Err(Error::from_hresult(E_FAIL));
        }
        let mut buf = [0u16; 8192];
        let ok = SHGetPathFromIDListEx(pidl, &mut buf, GPFIDL_DEFAULT).as_bool();
        ILFree(Some(pidl as *const _));
        if !ok {
            return Err(Error::from_hresult(E_FAIL));
        }
        let len = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
        if len == 0 {
            return Err(Error::from_hresult(E_FAIL));
        }
        // OsString keeps a path the shell returned that is not valid UTF-8.
        Ok(PathBuf::from(OsString::from_wide(&buf[..len])))
    }
}

fn file_name(path: &Path) -> Option<String> {
    let name = path.file_name()?.to_string_lossy();
    if name.is_empty() {
        None
    } else {
        Some(name.into_owned())
    }
}

fn notify_created(path: &Path) {
    use std::os::windows::ffi::OsStrExt;
    let mut wide: Vec<u16> = path.as_os_str().encode_wide().collect();
    wide.push(0);
    unsafe {
        SHChangeNotify(
            SHCNE_CREATE,
            SHCNF_PATHW | SHCNF_FLUSHNOWAIT,
            Some(wide.as_ptr().cast()),
            None,
        );
    }
}

fn select_for_rename(browser: &IShellBrowser, name: &str) -> bool {
    match select_item(browser, name) {
        Ok(()) => true,
        Err(e) => {
            log::debug(&format!("explorer new file: could not start rename: {e}"));
            false
        }
    }
}

fn select_item(browser: &IShellBrowser, name: &str) -> Result<()> {
    unsafe {
        let view = browser.QueryActiveShellView()?;
        let folder = view.cast::<IFolderView>()?.GetFolder::<IShellFolder>()?;
        let wide = HSTRING::from(name);
        let mut pidl = std::ptr::null_mut();
        let parsed = folder.ParseDisplayName(
            HWND::default(),
            None::<&IBindCtx>,
            &wide,
            None,
            &mut pidl,
            std::ptr::null_mut(),
        );
        let selected = match parsed {
            Ok(()) => view.SelectItem(pidl, SELECT_EDIT),
            Err(e) => Err(e),
        };
        if !pidl.is_null() {
            ILFree(Some(pidl as *const _));
        }
        selected
    }
}

/// `1` is `{base}.txt`; every later index is `{base} ({n}).txt`.
fn candidate_name(base: &str, index: u32) -> String {
    if index == 1 {
        format!("{base}.txt")
    } else {
        format!("{base} ({index}).txt")
    }
}

/// First free name from `1` through `999`. `create_new` is the whole check,
/// so an existing file is never opened or truncated. A directory that already
/// uses the candidate name is skipped: Windows reports that as access denied,
/// not as "already exists".
fn create_empty_file(folder: &Path, base: &str) -> io::Result<PathBuf> {
    for index in 1u32..1000 {
        let path = folder.join(candidate_name(base, index));
        match OpenOptions::new().write(true).create_new(true).open(&path) {
            Ok(_) => return Ok(path),
            Err(e) if name_taken(&path, &e) => {}
            Err(e) => return Err(e),
        }
    }
    Err(io::Error::new(
        ErrorKind::AlreadyExists,
        "no free name for a new text file",
    ))
}

fn name_taken(path: &Path, err: &io::Error) -> bool {
    err.kind() == ErrorKind::AlreadyExists || err.kind() == ErrorKind::IsADirectory || path.is_dir()
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicU32, Ordering};

    use super::*;

    struct Scratch(PathBuf);

    impl Scratch {
        fn new() -> Self {
            static N: AtomicU32 = AtomicU32::new(0);
            let n = N.fetch_add(1, Ordering::Relaxed);
            let path = std::env::temp_dir()
                .join(format!("scrollpocket2-new-file-{}-{n}", std::process::id()));
            std::fs::create_dir_all(&path).unwrap();
            Self(path)
        }
    }

    impl Drop for Scratch {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn candidate_name_uses_plain_txt_then_a_number() {
        assert_eq!(candidate_name("新しいファイル", 1), "新しいファイル.txt");
        assert_eq!(candidate_name("New file", 1), "New file.txt");
        assert_eq!(candidate_name("New file", 2), "New file (2).txt");
        assert_eq!(candidate_name("새 파일", 3), "새 파일 (3).txt");
        assert_eq!(candidate_name("New file", 999), "New file (999).txt");
    }

    #[test]
    fn select_edit_flags_match_the_original() {
        assert_eq!(SELECT_EDIT, 3 | 4 | 8 | 16);
    }

    #[test]
    fn create_empty_file_writes_an_empty_text_file() {
        let dir = Scratch::new();
        let created = create_empty_file(&dir.0, "New file").unwrap();
        assert_eq!(
            created.file_name().and_then(|n| n.to_str()),
            Some("New file.txt")
        );
        assert_eq!(std::fs::read(&created).unwrap(), b"");
    }

    #[test]
    fn create_empty_file_skips_existing_files_and_keeps_their_contents() {
        let dir = Scratch::new();
        let first = dir.0.join("New file.txt");
        let second = dir.0.join("New file (2).txt");
        std::fs::write(&first, b"do not touch").unwrap();
        std::fs::write(&second, b"still here").unwrap();
        let created = create_empty_file(&dir.0, "New file").unwrap();
        assert_eq!(
            created.file_name().and_then(|n| n.to_str()),
            Some("New file (3).txt")
        );
        assert_eq!(std::fs::read(&first).unwrap(), b"do not touch");
        assert_eq!(std::fs::read(&second).unwrap(), b"still here");
        assert_eq!(std::fs::read(&created).unwrap(), b"");
    }

    #[test]
    fn create_empty_file_skips_a_directory_with_the_candidate_name() {
        let dir = Scratch::new();
        let taken = dir.0.join("New file.txt");
        std::fs::create_dir(&taken).unwrap();
        std::fs::write(dir.0.join("New file (2).txt"), b"keep").unwrap();
        let created = create_empty_file(&dir.0, "New file").unwrap();
        assert_eq!(
            created.file_name().and_then(|n| n.to_str()),
            Some("New file (3).txt")
        );
        assert!(taken.is_dir());
        assert_eq!(
            std::fs::read(dir.0.join("New file (2).txt")).unwrap(),
            b"keep"
        );
    }

    #[test]
    fn is_explorer_class_accepts_only_explorer_windows() {
        assert!(is_explorer_class("CabinetWClass"));
        assert!(is_explorer_class("ExploreWClass"));
        for class in [
            "",
            "cabinetwclass",
            "CabinetWClass ",
            "Progman",
            "WorkerW",
            "ShellTabWindowClass",
            "ExploreWClassExtra",
        ] {
            assert!(!is_explorer_class(class), "{class}");
        }
    }
}
