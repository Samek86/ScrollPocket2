//! Watches a local memo Work folder and tells the panel that something
//! changed. A thread waits on Windows' directory notification handle; the
//! UI thread is never blocked. Changes are debounced like the config watch.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use windows::Win32::Foundation::WAIT_OBJECT_0;
use windows::Win32::Storage::FileSystem::{
    FILE_NOTIFY_CHANGE_DIR_NAME, FILE_NOTIFY_CHANGE_FILE_NAME, FILE_NOTIFY_CHANGE_LAST_WRITE,
    FILE_NOTIFY_CHANGE_SIZE, FindCloseChangeNotification, FindFirstChangeNotificationW,
    FindNextChangeNotification,
};
use windows::Win32::System::Threading::WaitForSingleObject;
use windows::core::HSTRING;

use crate::events::{AppEvent, EventSender};
use crate::log;

const WAIT_MS: u32 = 500;
const DEBOUNCE: Duration = Duration::from_millis(350);

pub struct Watcher {
    root: PathBuf,
    stop: Arc<AtomicBool>,
}

impl Watcher {
    pub fn root(&self) -> &Path {
        &self.root
    }

    /// Starts watching `root` recursively. `None` when the folder cannot be
    /// watched; the caller simply refreshes on open instead.
    pub fn start(root: PathBuf, tx: EventSender) -> Option<Watcher> {
        if !root.is_dir() {
            return None;
        }
        let stop = Arc::new(AtomicBool::new(false));
        let thread_stop = Arc::clone(&stop);
        let thread_root = root.clone();
        let spawned = std::thread::Builder::new()
            .name("memo-watch".into())
            .spawn(move || unsafe {
                let handle = match FindFirstChangeNotificationW(
                    &HSTRING::from(thread_root.as_os_str()),
                    true,
                    FILE_NOTIFY_CHANGE_FILE_NAME
                        | FILE_NOTIFY_CHANGE_DIR_NAME
                        | FILE_NOTIFY_CHANGE_LAST_WRITE
                        | FILE_NOTIFY_CHANGE_SIZE,
                ) {
                    Ok(handle) => handle,
                    Err(e) => {
                        log::debug(&format!("memo watch unavailable: {e}"));
                        return;
                    }
                };
                while !thread_stop.load(Ordering::Relaxed) {
                    if WaitForSingleObject(handle, WAIT_MS) == WAIT_OBJECT_0 {
                        std::thread::sleep(DEBOUNCE);
                        if thread_stop.load(Ordering::Relaxed) {
                            break;
                        }
                        tx.send(AppEvent::MemoFilesChanged {
                            root: thread_root.clone(),
                        });
                        if FindNextChangeNotification(handle).is_err() {
                            break;
                        }
                    }
                }
                let _ = FindCloseChangeNotification(handle);
            });
        match spawned {
            Ok(_) => Some(Watcher { root, stop }),
            Err(e) => {
                log::debug(&format!("memo watch thread failed: {e}"));
                None
            }
        }
    }
}

impl Drop for Watcher {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
    }
}