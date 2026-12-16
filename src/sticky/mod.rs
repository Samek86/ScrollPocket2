//! Sticky notes: the first generation's notes and their desktop windows.

pub mod data;
pub mod desktop;
pub mod edit;
pub mod menu;
pub mod palette;
pub mod panel;
pub mod rich;

use std::cell::RefCell;

use windows::Win32::Foundation::HWND;
use windows::Win32::UI::WindowsAndMessaging::GetForegroundWindow;

#[allow(unused_imports)]
pub use data::{
    StickyNote, StickyNoteData, StickyNoteSettings, StickyNoteSettingData, StickyNoteVault,
    StickyStore, DueStickyReminder, ReminderPreset, DEFAULT_NOTEBOOK_ID, FILE_NAME as STICKY_NOTE_FILE,
};
pub use panel::StickyPanel;

use crate::config::Theme;
use crate::render::device::RenderDevice;

/// Island timer that writes desktop body edits after a short pause.
pub const SAVE_TIMER_ID: usize = 0x5354;

struct State {
    store: Option<StickyStore>,
    desktop: Option<desktop::Desktop>,
}

thread_local! {
    static STATE: RefCell<State> = const { RefCell::new(State { store: None, desktop: None }) };
}

/// Loads the notes once and brings back the ones that were pinned.
pub fn init(dev: &RenderDevice, theme: &Theme, island: HWND) {
    STATE.with(|cell| {
        let mut state = cell.borrow_mut();
        if state.store.is_none() {
            state.store = Some(StickyStore::load_default());
        }
        if state.desktop.is_none() {
            state.desktop = Some(desktop::Desktop::new(dev.clone(), theme.clone(), island));
        }
        let State { store, desktop } = &mut *state;
        if let (Some(store), Some(desktop)) = (store.as_mut(), desktop.as_mut()) {
            desktop.restore(store);
        }
    });
}

pub fn set_theme(theme: &Theme) {
    STATE.with(|cell| {
        if let Some(desktop) = cell.borrow_mut().desktop.as_mut() {
            desktop.set_theme(theme);
        }
    });
}

pub fn with_store<R>(f: impl FnOnce(&mut StickyStore) -> R) -> R {
    STATE.with(|cell| {
        let mut state = cell.borrow_mut();
        if state.store.is_none() {
            state.store = Some(StickyStore::load_default());
        }
        f(state.store.as_mut().expect("sticky store"))
    })
}

fn with_desktop<R>(f: impl FnOnce(&mut StickyStore, &mut desktop::Desktop) -> R) -> Option<R> {
    STATE.with(|cell| {
        let mut state = cell.borrow_mut();
        if state.store.is_none() {
            state.store = Some(StickyStore::load_default());
        }
        let State { store, desktop } = &mut *state;
        match (store.as_mut(), desktop.as_mut()) {
            (Some(store), Some(desktop)) => Some(f(store, desktop)),
            _ => None,
        }
    })
}

pub fn desktop_is_open(id: &str) -> bool {
    STATE.with(|cell| {
        cell.borrow()
            .desktop
            .as_ref()
            .is_some_and(|desktop| desktop.is_open(id))
    })
}

/// Pins the note: visible on the desktop and topmost, now and next start.
pub fn show_note(id: &str) {
    with_store(|store| {
        if let Some(note) = store.note_mut(id) {
            note.is_visible = true;
            note.is_deleted = false;
            note.deleted_at = None;
            note.is_topmost = true;
            note.keep_visible_when_folded = true;
        }
        let _ = store.save();
    });
    with_desktop(|store, desktop| desktop.open(store, id));
}

/// Hides a note's desktop window without deleting it.
pub fn hide_note(id: &str) {
    with_store(|store| {
        store.set_note_visible(id, false);
        if let Some(note) = store.note_mut(id) {
            note.keep_visible_when_folded = false;
        }
        let _ = store.save();
    });
    with_desktop(|store, desktop| {
        desktop.flush_saves(store);
        desktop.close(id);
    });
}
/// Alt+N: a new note, pinned on the desktop.
pub fn create_note_global() {
    let id = with_store(|store| {
        let id = store.create_note("");
        let _ = store.save();
        id
    });
    show_note(&id);
}

/// The note window in front, if any.
fn active_note_id() -> Option<String> {
    let hwnd = unsafe { GetForegroundWindow() };
    if hwnd.0.is_null() {
        return None;
    }
    with_desktop(|_, desktop| desktop.id_for(hwnd)).flatten()
}

/// Alt+H: hides the note in front.
pub fn hide_active_note() {
    if let Some(id) = active_note_id() {
        hide_note(&id);
    }
}

/// Alt+Delete: moves the note in front to the trash.
pub fn delete_active_note() {
    let Some(id) = active_note_id() else { return };
    with_store(|store| {
        store.delete_note(&id);
        let _ = store.save();
    });
    with_desktop(|store, desktop| {
        desktop.flush_saves(store);
        desktop.close(&id);
    });
}

/// Alt+S: every note that is not in the trash, on the desktop.
pub fn show_all_notes() {
    let ids = with_store(|store| {
        let ids: Vec<String> = store
            .notes()
            .iter()
            .filter(|note| !note.is_deleted)
            .map(|note| note.id.clone())
            .collect();
        for id in &ids {
            if let Some(note) = store.note_mut(id) {
                note.is_visible = true;
                note.is_topmost = true;
                note.keep_visible_when_folded = true;
            }
        }
        let _ = store.save();
        ids
    });
    with_desktop(|store, desktop| {
        for id in &ids {
            desktop.open(store, id);
        }
    });
}

/// Every note on the desktop, hidden at once.
pub fn hide_all_notes() {
    let ids = with_store(|store| {
        let ids: Vec<String> = store
            .notes()
            .iter()
            .filter(|note| !note.is_deleted && note.is_visible)
            .map(|note| note.id.clone())
            .collect();
        for id in &ids {
            if let Some(note) = store.note_mut(id) {
                note.is_visible = false;
                note.keep_visible_when_folded = false;
            }
        }
        let _ = store.save();
        ids
    });
    with_desktop(|store, desktop| {
        desktop.flush_saves(store);
        for id in &ids {
            desktop.close(id);
        }
    });
}
pub fn sync_note(id: &str) {
    with_desktop(|store, desktop| desktop.sync(store, id));
}

pub fn on_window_message(raw: usize, hwnd: isize) {
    with_desktop(|store, desktop| desktop.on_message(store, raw, hwnd));
}

/// Writes desktop body edits whose debounce timer has fired.
pub fn flush_saves() {
    with_desktop(|store, desktop| desktop.flush_saves(store));
}

/// Gives a test a known store instead of the user's notes.
#[cfg(test)]
pub fn use_test_store(store: StickyStore) {
    STATE.with(|cell| {
        let mut state = cell.borrow_mut();
        state.store = Some(store);
        state.desktop = None;
    });
}

/// Saves and closes the desktop windows when the app ends.
pub fn shutdown() {
    STATE.with(|cell| {
        let mut state = cell.borrow_mut();
        let State { store, desktop } = &mut *state;
        if let (Some(store), Some(desktop)) = (store.as_mut(), desktop.as_mut()) {
            desktop.flush_saves(store);
        }
        if let Some(store) = store.as_ref() {
            let _ = store.save();
        }
        state.desktop = None;
    });
}