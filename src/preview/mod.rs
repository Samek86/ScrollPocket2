//! A look at the file selected in Explorer or on the desktop: Space opens
//! it, the arrow keys go on to the next file, Space or Esc closes it.
//! Explorer keeps the keyboard all the while.

pub mod content;
pub mod keys;
pub mod selection;
pub mod window;

use std::sync::mpsc::{Sender, channel};

use windows::Win32::Foundation::{HWND, LPARAM};
use windows::Win32::System::Com::{COINIT_APARTMENTTHREADED, CoInitializeEx, CoTaskMemFree};
use windows::Win32::UI::Shell::{
    IShellItem, SEE_MASK_FLAG_NO_UI, SEE_MASK_INVOKEIDLIST, SHCreateItemFromParsingName, SHELLEXECUTEINFOW, SHGetIDListFromObject, ShellExecuteExW,
};
use windows::Win32::UI::WindowsAndMessaging::{GetForegroundWindow, KillTimer, SetTimer, SW_SHOWNORMAL};
use windows::core::HSTRING;

use crate::config::Theme;
use crate::events::{AppEvent, EventSender};
use crate::log;
use crate::render::device::RenderDevice;
use crate::ui::painter::TextCache;
use content::Loaded;
use keys::Keys;
use window::PreviewWindow;

/// How often the selection is looked at while a preview is up.
const FOLLOW_MS: u32 = 150;

#[derive(Debug)]
pub struct News {
    /// Which opening it answers.
    session: u64,
    /// The file to show; `None`: still the same one, or none is selected.
    file: Option<Box<Loaded>>,
}

struct Ask {
    session: u64,
    explorer: isize,
    /// The file on view, not worth loading again.
    shown: Option<String>,
}

/// Switched off: nothing of it stays.
impl Drop for Preview {
    fn drop(&mut self) {
        self.close();
    }
}

/// What reaches the island's window from the keys and the preview's window.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Signal {
    Toggle = 1,
    Close = 2,
    Open = 3,
    /// The wheel, with its turn.
    Wheel = 4,
}

impl Signal {
    pub fn from_id(id: usize) -> Option<Signal> {
        [Signal::Toggle, Signal::Close, Signal::Open, Signal::Wheel].into_iter().find(|s| *s as usize == id)
    }
}

pub struct Preview {
    tx: EventSender,
    timer: usize,
    ask: Sender<Ask>,
    _keys: Option<Keys>,
    /// The Explorer window looked at, while a preview is up or on its way.
    explorer: Option<isize>,
    session: u64,
    waiting: bool,
    window: Option<PreviewWindow>,
    text: TextCache,
}

/// Opens a file through its shell item, never through a command line.
fn open_path(path: &str) -> bool {
    if path.chars().any(char::is_control) {
        return false;
    }
    unsafe {
        let item: IShellItem = match SHCreateItemFromParsingName(&HSTRING::from(path), None) {
            Ok(item) => item,
            Err(_) => return false,
        };
        let Ok(pidl) = SHGetIDListFromObject(&item) else { return false };
        let mut info = SHELLEXECUTEINFOW {
            cbSize: size_of::<SHELLEXECUTEINFOW>() as u32,
            fMask: SEE_MASK_INVOKEIDLIST | SEE_MASK_FLAG_NO_UI,
            lpIDList: pidl.cast(),
            nShow: SW_SHOWNORMAL.0,
            ..Default::default()
        };
        let ok = ShellExecuteExW(&mut info).is_ok();
        CoTaskMemFree(Some(pidl as *const _));
        ok
    }
}

impl Preview {
    pub fn start(tx: EventSender, timer: usize) -> Preview {
        let (ask, asked) = channel::<Ask>();
        let answer = tx.clone();
        let spawned = std::thread::Builder::new().name("preview".into()).spawn(move || {
            unsafe {
                let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
            }
            while let Ok(mut a) = asked.recv() {
                while let Ok(newer) = asked.try_recv() {
                    a = newer;
                }
                let path = selection::selected(HWND(a.explorer as *mut _));
                let file = path.filter(|p| a.shown.as_ref() != Some(p)).map(|p| Box::new(content::load(&p)));
                answer.send(AppEvent::Preview(News { session: a.session, file }));
            }
        });
        if let Err(e) = spawned {
            log::debug(&format!("preview thread failed: {e}"));
        }
        let keys = Keys::start(tx.hwnd()).inspect_err(|e| log::debug(e)).ok();
        Preview { tx, timer, ask, _keys: keys, explorer: None, session: 0, waiting: false, window: None, text: TextCache::default() }
    }

    pub fn on_signal(&mut self, s: Signal, lp: LPARAM, dev: &RenderDevice, theme: &Theme) {
        match s {
            Signal::Toggle if self.explorer.is_some() => self.close(),
            Signal::Toggle => self.open(),
            Signal::Close => self.close(),
            Signal::Open => {
                let path = self.window.as_ref().map(|w| w.file().path.clone());
                self.close();
                if let Some(p) = path {
                    if !open_path(&p) {
                        log::debug("preview: the file couldn't be opened");
                    }
                }
            }
            Signal::Wheel => {
                if let Some(w) = &mut self.window {
                    w.scroll(lp.0 as i32, dev, &self.text, theme);
                }
            }
        }
    }

    fn open(&mut self) {
        let explorer = unsafe { GetForegroundWindow() };
        if !keys::shows_files(explorer) {
            return;
        }
        self.explorer = Some(explorer.0 as isize);
        self.session += 1;
        self.look();
        unsafe {
            SetTimer(Some(self.tx.hwnd()), self.timer, FOLLOW_MS, None);
        }
    }

    fn look(&mut self) {
        let Some(explorer) = self.explorer else { return };
        self.waiting = true;
        let shown = self.window.as_ref().map(|w| w.file().path.clone());
        if self.ask.send(Ask { session: self.session, explorer, shown }).is_err() {
            self.close();
        }
    }

    fn close(&mut self) {
        keys::set_open(false);
        self.window = None;
        self.explorer = None;
        self.waiting = false;
        self.session += 1;
        unsafe {
            let _ = KillTimer(Some(self.tx.hwnd()), self.timer);
        }
    }

    /// Follows the selection; another window in front ends the preview.
    pub fn on_timer(&mut self) {
        if self.explorer != Some(unsafe { GetForegroundWindow() }.0 as isize) {
            self.close();
        } else if !self.waiting {
            self.look();
        }
    }

    pub fn on_news(&mut self, n: News, dev: &RenderDevice, theme: &Theme) {
        if n.session != self.session || self.explorer.is_none() {
            return;
        }
        self.waiting = false;
        let Some(file) = n.file else {
            // Space with nothing selected.
            if self.window.is_none() {
                self.close();
            }
            return;
        };
        let explorer = HWND(self.explorer.unwrap_or_default() as *mut _);
        let shown = match &mut self.window {
            Some(w) => w.show(*file, explorer, dev, &self.text, theme),
            None => PreviewWindow::open(*file, explorer, self.tx.hwnd(), dev, &self.text, theme).map(|w| self.window = Some(w)),
        };
        match shown {
            Ok(()) => keys::set_open(true),
            Err(e) => {
                log::debug(&format!("preview failed: {e}"));
                self.close();
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn signals_come_back_from_their_numbers() {
        for s in [Signal::Toggle, Signal::Close, Signal::Open, Signal::Wheel] {
            assert_eq!(Signal::from_id(s as usize), Some(s));
        }
        assert_eq!(Signal::from_id(0), None);
    }
}
