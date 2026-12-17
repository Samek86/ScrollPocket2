//! The clipboard panel: a paged list of copies, with search, filters, pin,
//! delete, copy back, drag out and a hover preview. Each page holds 100
//! rows and scrolls on its own. A click copies; paste-on-click is a mode.

use std::collections::HashMap;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{Sender, channel};
use std::time::{SystemTime, UNIX_EPOCH};

use chrono::{DateTime, Datelike, Local, Timelike, Utc};

use windows::Win32::Foundation::HWND;
use windows::Win32::Graphics::Direct2D::ID2D1Bitmap1;
use windows::Win32::System::Com::{COINIT_MULTITHREADED, CoInitializeEx};
use windows::Win32::System::Ole::DROPEFFECT_COPY;
use windows::Win32::System::SystemInformation::GetTickCount64;
use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetKeyState, ReleaseCapture, VIRTUAL_KEY, VK_CONTROL, VK_DELETE, VK_DOWN, VK_END, VK_ESCAPE,
    VK_F2, VK_HOME, VK_LEFT, VK_NEXT, VK_PRIOR, VK_RETURN, VK_RIGHT, VK_SPACE, VK_UP,
};

use super::dragout::{self, DragPayload};
use super::imaging;
use super::page;
use super::preview::{self, ImageInfo};
use super::secret;
use super::store::{
    ClipItem, ClipKind, ClipStore, MAX_IMAGE_BYTES, MAX_IMAGE_DIR_BYTES, MAX_PINNED_TEXT_BYTES,
    accept_text, classify_text, plain_text, prune_images,
};
use super::watch::{self, Captured, Payload};
use crate::config::Rgba;
use crate::events::{AppEvent, EventSender};
use crate::i18n::{self, key};
use crate::layout::RectF;
use crate::log;
use crate::panels::{Ctx, Panel, PanelId};
use crate::render::device::RenderDevice;
use crate::render::image::{decode_art, decode_pixels, upload_pbgra};
use crate::ui::field::Field;
use crate::ui::hit::{Action, HitRegion};
use crate::ui::painter::{
    Align, Painter, TextStyle, draw_label_button, inline_icon_x, label_button_width_for,
    tab_chip_width_for,
};
use crate::ui::reorder::{self, ReorderDrag};
use crate::ui::textbox::TextBox;
use crate::ui::tooltip::{MeasuredTooltip, Tooltip};

const HEAD_H: f32 = 26.0;
/// The pager sits under the rows. It is always there, so the row area
/// does not grow and shrink as pages come and go.
const FOOT_H: f32 = 26.0;
const FOOT_GAP: f32 = 4.0;
const ROW_H: f32 = 28.0;

/// Row height following the app-wide text size.
fn row_h() -> f32 {
    crate::ui::painter::scaled_row(ROW_H)
}
const ROW_GAP: f32 = 2.0;
const ROW_R: f32 = 7.0;
const SEARCH_W: f32 = 150.0;
const THUMB_PX: u32 = 512;
const MAX_THUMBS: usize = 24;
const SAVE_EVERY_MS: u64 = 1000;
/// How long the pointer must stay on a row before its preview opens.
const PREVIEW_DELAY_MS: u64 = 400;
/// The saved-at line under a hover preview.
const PREVIEW_META_H: f32 = 22.0;
/// How long the bin waits for the confirming second click.
const CLEAR_CONFIRM_MS: u64 = 3000;
const DANGER: Rgba = Rgba(0xFF, 0x45, 0x3A, 0xFF);
const DANGER_ON_LIGHT: Rgba = Rgba(0xB3, 0x26, 0x1E, 0xFF);

fn danger_color(theme: &crate::config::Theme) -> Rgba {
    if theme.is_light() { DANGER_ON_LIGHT } else { DANGER }
}
/// How long "Copied" stays in the footer.
const COPIED_MS: u64 = 1600;
const WHEEL_STEP: f32 = 60.0;
const PREVIEW_WHEEL_STEP: f32 = 48.0;
/// Width of one inline row action icon.
const ACTION_W: f32 = 22.0;
/// Distance from the pin icon to the delete icon.
const ACTION_STEP: f32 = 24.0;
/// Both action icons, side by side.
const ACTIONS_W: f32 = ACTION_STEP + ACTION_W;
/// Space between the preview and the first action icon.
const ACTION_GAP: f32 = 6.0;
const TIME_W: f32 = 38.0;
const PIN_W: f32 = 20.0;
const ROW_RIGHT: f32 = 8.0;

const GLYPH_TEXT: char = '\u{E8A5}';
const GLYPH_LINK: char = '\u{E71B}';
const GLYPH_IMAGE: char = '\u{EB9F}';
const GLYPH_FILES: char = '\u{E8B7}';
const GLYPH_DELETE: char = '\u{E74D}';
const GLYPH_SEARCH: char = '\u{E721}';
const GLYPH_PAUSE: char = '\u{E769}';
const GLYPH_RECORD: char = '\u{E768}';
const GLYPH_EMPTY: char = '\u{E77F}';
const GLYPH_LOCK: char = '\u{E72E}';
const GLYPH_PIN: char = '\u{E718}';
const GLYPH_COPY: char = '\u{E8C8}';
const GLYPH_PASTE: char = '\u{E77F}';
const GLYPH_CHEVRON_LEFT: char = '\u{E76B}';
const GLYPH_CHEVRON_RIGHT: char = '\u{E76C}';

const TABS: [(&str, Option<ClipKind>); 5] = [
    (key::CLIP_TAB_ALL, None),
    (key::CLIP_TAB_TEXT, Some(ClipKind::Text)),
    (key::CLIP_TAB_LINKS, Some(ClipKind::Link)),
    (key::CLIP_TAB_IMAGES, Some(ClipKind::Image)),
    (key::CLIP_TAB_FILES, Some(ClipKind::Files)),
];

#[derive(Clone, Debug, PartialEq)]
pub enum ClipAction {
    Tab(Option<ClipKind>),
    FocusSearch,
    Copy(u64),
    PastePlain(u64),
    Edit(u64),
    EditSave,
    EditCancel,
    EditFocus,
    Pin(u64, bool),
    Delete(u64),
    ClearUnpinned,
    TogglePause,
    DragStart(u64),
    DismissPreview,
    /// The edit overlay is open; clicks outside it stop here.
    Block,
    /// -1 previous page, +1 next page.
    Page(i32),
    /// Copy-only versus paste-on-click.
    ToggleClickMode,
}

/// Which icon-only button the pointer is over, for its tooltip.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum IconTip {
    Mode,
    Pause,
    Resume,
    Clear,
    Pin,
    Unpin,
    Delete,
    PagePrev,
    PageNext,
}

struct ClipEdit {
    id: u64,
    text: TextBox,
    field_rect: RectF,
    ok_rect: RectF,
    cancel_rect: RectF,
}

/// Short "how long ago" for a row.
pub fn relative_time(now_ms: i64, at_ms: i64) -> String {
    let s = (now_ms - at_ms).max(0) / 1000;
    match s {
        0..60 => i18n::text(key::CLIP_NOW).into(),
        60..3600 => format!("{}m", s / 60),
        3600..86_400 => format!("{}h", s / 3600),
        _ => format!("{}d", s / 86_400),
    }
}

/// `Saved: 2026-12-11 16:25`, in the language's date order.
pub fn saved_at_text(at_ms: i64, language: i18n::Language) -> String {
    let label = i18n::text_in(language, key::CLIP_SAVED_AT);
    let Some(local) = DateTime::<Utc>::from_timestamp_millis(at_ms).map(|t| t.with_timezone(&Local)) else {
        return format!("{label}: —");
    };
    let (year, month, day) = (local.year(), local.month(), local.day());
    let (hour, minute) = (local.hour(), local.minute());
    let stamp = match language {
        i18n::Language::Ja => format!("{year}/{month:02}/{day:02} {hour:02}:{minute:02}"),
        i18n::Language::En => format!("{year}-{month:02}-{day:02} {hour:02}:{minute:02}"),
        i18n::Language::Ko => format!("{year}. {month:02}. {day:02}. {hour:02}:{minute:02}"),
    };
    format!("{label}: {stamp}")
}

/// Keeps the list's scroll offset between the first and last row.
pub fn clamp_scroll(offset: f32, count: usize, row: f32, gap: f32, view: f32) -> f32 {
    let content = count as f32 * (row + gap) - gap;
    offset.clamp(0.0, (content - view).max(0.0))
}

fn text_x(r: RectF) -> f32 {
    r.x + 34.0
}

fn time_rect(r: RectF) -> RectF {
    RectF { x: r.x + r.w - ROW_RIGHT - TIME_W, y: r.y, w: TIME_W, h: r.h }
}

fn pin_slot_rect(r: RectF) -> RectF {
    let time = time_rect(r);
    RectF { x: time.x - 4.0 - PIN_W, y: r.y, w: PIN_W, h: r.h }
}

/// Room for the preview when no action icons are shown. A pinned row keeps
/// its pin indicator; the old 60px action zone is gone.
fn idle_text_room(r: RectF, pinned: bool) -> f32 {
    let right = if pinned { pin_slot_rect(r).x - 6.0 } else { time_rect(r).x - 8.0 };
    (right - text_x(r)).max(0.0)
}

/// Room for the preview on the hovered row, leaving the action icons before
/// the time column.
fn hover_text_room(r: RectF) -> f32 {
    (time_rect(r).x - 8.0 - ACTIONS_W - ACTION_GAP - text_x(r)).max(0.0)
}

fn actions_x(r: RectF, measured: f32) -> f32 {
    inline_icon_x(text_x(r), measured, hover_text_room(r), ACTION_GAP)
}

/// The bin clears only on a second click made soon after the first.
pub fn clear_confirmed(armed_at: Option<u64>, now: u64) -> bool {
    armed_at.is_some_and(|t| now.saturating_sub(t) <= CLEAR_CONFIRM_MS)
}

pub fn now_unix_ms() -> i64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_millis() as i64)
}

pub fn tick_ms() -> u64 {
    unsafe { GetTickCount64() }
}

fn key_held(key: VIRTUAL_KEY) -> bool {
    unsafe { GetKeyState(i32::from(key.0)) < 0 }
}

fn faint(c: Rgba, a: u8) -> Rgba {
    Rgba(c.0, c.1, c.2, a)
}

fn dir() -> PathBuf {
    let d = crate::config::data_dir().join("clipboard");
    let _ = std::fs::create_dir_all(d.join("images"));
    d
}

fn file_name(path: &str) -> &str {
    path.rsplit(['\\', '/']).next().unwrap_or(path)
}

/// A copy the capture worker has finished with: the item to store, plus
/// what the worker already learned about its picture.
#[derive(Debug)]
pub struct ClipDone {
    pub item: ClipItem,
    pub image_info: Option<ImageInfo>,
    /// Thumbnail pixels (premultiplied BGRA) for the UI to upload.
    pub thumb: Option<(u32, u32, Vec<u8>)>,
}

/// One copy on its way to the capture worker. The id and time are decided
/// on the UI thread when the copy is seen, so the queue keeps copy order
/// even while a large image is still encoding.
struct Job {
    id: u64,
    private: bool,
    at_ms: i64,
    captured: Captured,
}

pub struct ClipPanel {
    store: ClipStore,
    next_id: u64,
    /// The serial capture worker, spawned on the first copy. Every kind
    /// goes through it, so a text copy cannot jump ahead of an image that
    /// is still encoding. Dropping the panel ends the thread.
    jobs: Option<Sender<Job>>,
    tab: Option<ClipKind>,
    search: Field,
    search_rect: RectF,
    search_pressed: bool,
    paused: bool,
    scroll: f32,
    thumbs: HashMap<u64, ID2D1Bitmap1>,
    /// Pixel sizes and file lengths of stored pictures, loaded once.
    image_info: HashMap<u64, Option<ImageInfo>>,
    dirty: bool,
    last_save: u64,
    max_items: usize,
    /// When the bin was clicked once; a second click soon after clears.
    clear_armed: Option<u64>,
    /// Keyboard selection and the row under the pointer.
    selected: Option<u64>,
    hovered: Option<u64>,
    hover_since: u64,
    hover_at: (f32, f32),
    pointer: (f32, f32),
    row_rects: Vec<(u64, RectF)>,
    list_rect: RectF,
    /// Pinned rows in the current filtered view, by pinned index.
    pin_order: Vec<u64>,
    pin_rects: Vec<(usize, RectF)>,
    pin_drag: Option<ReorderDrag>,
    preview_rect: Option<RectF>,
    preview_for: Option<u64>,
    preview_scroll: f32,
    preview_scroll_max: f32,
    preview_suppressed: bool,
    edit: Option<ClipEdit>,
    edit_pressed: bool,
    /// 0-based page of the filtered list.
    page: usize,
    /// Search text and kind filter last drawn. A change returns to page 1.
    seen_filter: Option<(String, Option<ClipKind>)>,
    /// Mirrors `clipboard.paste_on_click`. False until the panel is opened
    /// onto a config that explicitly chose paste.
    paste_on_click: bool,
    /// When a copy-only click succeeded, for the footer note.
    copied_at: Option<u64>,
    /// Icon buttons drawn this frame, for tooltips.
    tips: Vec<(RectF, IconTip)>,
    hover_tip: Option<IconTip>,
    pointer_inside: bool,
}

/// A private picture is stored sealed (DPAPI) under this suffix, never
/// as a plain PNG.
const SEALED_SUFFIX: &str = ".png.dpapi";

/// Clipboard pictures are stored as `{digits}.png` (or, when private,
/// `{digits}.png.dpapi`) and nothing else.
fn valid_clipboard_image_name(name: &str) -> bool {
    let stem = name
        .strip_suffix(SEALED_SUFFIX)
        .or_else(|| name.strip_suffix(".png"));
    stem.is_some_and(|stem| !stem.is_empty() && stem.bytes().all(|b| b.is_ascii_digit()))
}

fn is_sealed_image_name(name: &str) -> bool {
    name.ends_with(SEALED_SUFFIX) && valid_clipboard_image_name(name)
}

/// The PNG bytes of a stored picture, unsealing a private one. `None`
/// when the file is missing, the name is not one this app writes, or a
/// sealed picture cannot be opened by this account.
fn read_image_png(images: &Path, name: &str) -> Option<Vec<u8>> {
    let bytes = std::fs::read(image_path_under(images, name)?).ok()?;
    if is_sealed_image_name(name) {
        secret::unseal_bytes(&bytes)
    } else {
        Some(bytes)
    }
}

/// Overwrites a plain private picture before removing it, so a failed
/// removal does not leave the picture readable under its old name.
fn erase_plain(path: &Path, len: u64) {
    if let Ok(mut file) = std::fs::OpenOptions::new().write(true).open(path) {
        let zeros = [0_u8; 8192];
        let mut left = len;
        while left > 0 {
            let n = left.min(zeros.len() as u64) as usize;
            if file.write_all(&zeros[..n]).is_err() {
                break;
            }
            left -= n as u64;
        }
        let _ = file.sync_all();
    }
    let _ = std::fs::remove_file(path);
}

/// Seals private pictures an older version stored as plain PNGs, in
/// place. One that cannot be sealed is deleted with its item rather
/// than left in the clear. Returns whether the history changed.
fn migrate_private_images(store: &mut ClipStore, images: &Path) -> bool {
    migrate_private_images_with(store, images, secret::seal_bytes)
}

fn migrate_private_images_with(
    store: &mut ClipStore,
    images: &Path,
    seal: impl Fn(&[u8]) -> Option<Vec<u8>>,
) -> bool {
    let mut changed = false;
    store.items.retain_mut(|item| {
        if !item.private || item.kind != ClipKind::Image {
            return true;
        }
        let Some(name) = item.image_file.clone() else {
            return true;
        };
        if is_sealed_image_name(&name) || !valid_clipboard_image_name(&name) {
            return true;
        }
        let Some(plain) = image_path_under(images, &name) else {
            return true;
        };
        let png = match std::fs::read(&plain) {
            Ok(png) => png,
            // Nothing on disk to protect; the item stays as it was.
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return true,
            Err(_) => {
                changed = true;
                let len = std::fs::metadata(&plain).map(|m| m.len()).unwrap_or(0);
                erase_plain(&plain, len);
                return false;
            }
        };
        let sealed_name = format!("{name}.dpapi");
        let sealed = seal(&png).and_then(|bytes| {
            crate::kept::write(&images.join(&sealed_name), bytes).ok()
        });
        changed = true;
        // The plain copy goes either way: sealed, it is replaced; not
        // sealed, it must not stay readable.
        erase_plain(&plain, png.len() as u64);
        match sealed {
            Some(()) => {
                item.image_file = Some(sealed_name);
                true
            }
            None => {
                log::debug("clipboard: a private picture could not be sealed and was removed");
                false
            }
        }
    });
    changed
}

/// A picture path under `images` for a name this app would have written.
fn image_path_under(images: &Path, name: &str) -> Option<PathBuf> {
    if !valid_clipboard_image_name(name) {
        log::debug(&format!("clipboard: skipping image name {name:?}"));
        return None;
    }
    Some(images.join(name))
}

impl ClipPanel {
    pub fn new() -> Self {
        Self::with_max(crate::config::ClipboardCfg::default().max_items)
    }

    pub fn with_max(max: usize) -> Self {
        let mut store = ClipStore::load(&dir().join("history.json"), max);
        if migrate_private_images(&mut store, &dir().join("images")) {
            let _ = store.save(&dir().join("history.json"));
        }
        let next_id = store.items.iter().map(|i| i.id).max().unwrap_or(0) + 1;
        ClipPanel {
            store,
            next_id,
            jobs: None,
            tab: None,
            search: Field::default(),
            search_rect: RectF::default(),
            search_pressed: false,
            paused: false,
            scroll: 0.0,
            thumbs: HashMap::new(),
            image_info: HashMap::new(),
            dirty: false,
            last_save: 0,
            max_items: max,
            clear_armed: None,
            selected: None,
            hovered: None,
            hover_since: 0,
            hover_at: (0.0, 0.0),
            pointer: (0.0, 0.0),
            row_rects: Vec::new(),
            list_rect: RectF::default(),
            pin_order: Vec::new(),
            pin_rects: Vec::new(),
            pin_drag: None,
            preview_rect: None,
            preview_for: None,
            preview_scroll: 0.0,
            preview_scroll_max: 0.0,
            preview_suppressed: false,
            edit: None,
            edit_pressed: false,
            page: 0,
            seen_filter: None,
            paste_on_click: false,
            copied_at: None,
            tips: Vec::new(),
            hover_tip: None,
            pointer_inside: false,
        }
    }

    fn save(&mut self, force: bool) {
        if !self.dirty || (!force && tick_ms().saturating_sub(self.last_save) < SAVE_EVERY_MS) {
            return;
        }
        if let Err(e) = self.store.save(&dir().join("history.json")) {
            log::debug(&format!("clipboard save failed: {e}"));
            return;
        }
        self.dirty = false;
        self.last_save = tick_ms();
    }

    fn delete_files(&mut self, files: Vec<String>) {
        let images = dir().join("images");
        for name in files {
            let Some(path) = image_path_under(&images, &name) else {
                continue;
            };
            let _ = std::fs::remove_file(path);
        }
    }

    /// Keeps the picture folder under its size cap.
    fn prune_image_dir(&mut self) {
        let images = dir().join("images");
        let sizes: Vec<(String, u64, bool, i64)> = self
            .store
            .items
            .iter()
            .filter_map(|i| {
                let name = i.image_file.clone()?;
                let path = image_path_under(&images, &name)?;
                let len = std::fs::metadata(&path).map(|m| m.len()).unwrap_or(0);
                Some((name, len, i.pinned, i.at_ms))
            })
            .collect();
        for name in prune_images(&sizes, MAX_IMAGE_DIR_BYTES) {
            if let Some(i) = self
                .store
                .items
                .iter()
                .find(|i| i.image_file.as_deref() == Some(name.as_str()))
            {
                let id = i.id;
                self.store.remove(id);
                self.image_info.remove(&id);
                self.thumbs.remove(&id);
            }
            if let Some(path) = image_path_under(&images, &name) {
                let _ = std::fs::remove_file(path);
            }
        }
    }

    fn item_for(id: u64, kind: ClipKind, at_ms: i64, private: bool) -> ClipItem {
        ClipItem { id, kind, text: None, files: vec![], image_file: None, pinned: false, at_ms, private }
    }

    /// Hands a copy to the capture worker. Only the bytes were detached on
    /// this thread (in `watch::read`); PNG encoding, the file write and the
    /// thumbnail decode happen there, so a large screenshot no longer
    /// freezes the island. The finished item comes back as
    /// `ClipboardCaptured` and is stored then, in copy order.
    fn capture(&mut self, c: Captured, private: bool, ctx: &Ctx) {
        // Rejected text consumes no id, as before.
        if matches!(&c, Captured::Text(t) if !accept_text(t)) {
            return;
        }
        let id = self.next_id;
        self.next_id += 1;
        let job = Job { id, private, at_ms: now_unix_ms(), captured: c };
        if !self.ensure_worker(ctx.tx.clone()) {
            self.capture_inline(job, ctx.dev);
            return;
        }
        let Some(worker) = self.jobs.take() else {
            self.capture_inline(job, ctx.dev);
            return;
        };
        match worker.send(job) {
            Ok(()) => self.jobs = Some(worker),
            Err(e) => {
                // The worker is gone; never lose the copy over it.
                log::debug("clipboard capture worker stopped; capturing inline");
                self.capture_inline(e.0, ctx.dev);
            }
        }
    }

    fn ensure_worker(&mut self, tx: EventSender) -> bool {
        if self.jobs.is_some() {
            return true;
        }
        let (jobs, rx) = channel::<Job>();
        let spawned = std::thread::Builder::new().name("clipboard-capture".into()).spawn(move || {
            unsafe {
                let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
            }
            while let Ok(job) = rx.recv() {
                let done = Self::process_job(job);
                tx.send(AppEvent::ClipboardCaptured(done.map(Box::new)));
            }
        });
        match spawned {
            Ok(_) => {
                self.jobs = Some(jobs);
                true
            }
            Err(e) => {
                log::debug(&format!("clipboard capture thread failed: {e}"));
                false
            }
        }
    }

    /// The worker's half of a capture: encode and store the picture, or
    /// just build the item. `None` is a copy that is dropped (an image
    /// over the size cap, or one that could not be encoded or written);
    /// its id is skipped, which only leaves a gap in the file names.
    fn process_job(job: Job) -> Option<ClipDone> {
        let Job { id, private, at_ms, captured } = job;
        match captured {
            Captured::Files(files) => Some(ClipDone {
                item: ClipItem { files, ..Self::item_for(id, ClipKind::Files, at_ms, private) },
                image_info: None,
                thumb: None,
            }),
            Captured::Text(t) if accept_text(&t) => Some(ClipDone {
                item: ClipItem { kind: classify_text(&t), text: Some(t), ..Self::item_for(id, ClipKind::Text, at_ms, private) },
                image_info: None,
                thumb: None,
            }),
            Captured::Text(_) => None,
            Captured::Image(bytes) => {
                let png = match imaging::to_png(&bytes) {
                    Ok(p) if p.len() <= MAX_IMAGE_BYTES => p,
                    Ok(_) => return None,
                    Err(e) => {
                        log::debug(&format!("clipboard image skipped: {e}"));
                        return None;
                    }
                };
                // A private picture is sealed before it touches the
                // disk; if sealing fails it is dropped, never written
                // in the clear.
                let (name, stored) = if private {
                    match secret::seal_bytes(&png) {
                        Some(sealed) => (format!("{id}{SEALED_SUFFIX}"), sealed),
                        None => {
                            log::debug("clipboard: a private picture could not be sealed and was dropped");
                            return None;
                        }
                    }
                } else {
                    (format!("{id}.png"), png.clone())
                };
                if let Err(e) = crate::kept::write(&dir().join("images").join(&name), stored) {
                    log::debug(&format!("clipboard image save failed: {e}"));
                    return None;
                }
                let image_info = imaging::png_size(&png).map(|(width, height)| ImageInfo { width, height, bytes: png.len() as u64 });
                let thumb = decode_pixels(&png, THUMB_PX).ok();
                Some(ClipDone {
                    item: ClipItem { image_file: Some(name), ..Self::item_for(id, ClipKind::Image, at_ms, private) },
                    image_info,
                    thumb,
                })
            }
        }
    }

    fn capture_inline(&mut self, job: Job, dev: &RenderDevice) {
        if let Some(done) = Self::process_job(job) {
            self.apply_capture(&done, dev);
        }
    }

    /// Stores a finished capture: the same tail the old synchronous
    /// capture ran — dedup and the caps (pinned items exempt) in
    /// `store.add`, the picture-folder cap, then the thumbnail upload.
    fn apply_capture(&mut self, done: &ClipDone, dev: &RenderDevice) -> bool {
        let id = done.item.id;
        if let Some(info) = done.image_info {
            self.image_info.insert(id, Some(info));
        }
        let dropped = self.store.add(done.item.clone());
        self.delete_files(dropped);
        self.prune_image_dir();
        // The folder cap may have just pruned this very item back out.
        if self.store.items.iter().any(|i| i.id == id) && let Some((w, h, px)) = &done.thumb {
            match upload_pbgra(dev, *w, *h, px) {
                Ok(bitmap) => self.insert_thumb(id, bitmap),
                Err(e) => log::debug(&format!("clipboard thumbnail upload failed: {e}")),
            }
        }
        // A new row lands on page 1. Keep the page number so a reader on a
        // later page is not pulled back; on page 1, show the top.
        self.page = page::page_after_new_item(self.page);
        if self.page == 0 {
            self.scroll = 0.0;
        }
        self.dirty = true;
        self.save(false);
        true
    }

    fn load_thumb(&mut self, id: u64, dev: &RenderDevice) {
        if self.thumbs.contains_key(&id) {
            return;
        }
        let Some(item) = self.store.items.iter().find(|i| i.id == id) else { return };
        if item.kind != ClipKind::Image {
            return;
        }
        let bmp = item
            .image_file
            .as_ref()
            .and_then(|f| read_image_png(&dir().join("images"), f))
            .and_then(|b| decode_art(dev, &b, THUMB_PX).ok())
            .map(|a| a.bitmap);
        if let Some(b) = bmp {
            self.insert_thumb(id, b);
        }
    }

    fn insert_thumb(&mut self, id: u64, bitmap: ID2D1Bitmap1) {
        if self.thumbs.len() >= MAX_THUMBS {
            let keep: Vec<u64> = self.store.search("", None).into_iter().take(MAX_THUMBS / 2).map(|i| i.id).collect();
            self.thumbs.retain(|k, _| keep.contains(k));
        }
        self.thumbs.insert(id, bitmap);
    }

    /// Picture dimensions and file length, read once from its PNG header.
    fn image_info(&mut self, id: u64) -> Option<ImageInfo> {
        if !self.image_info.contains_key(&id) {
            let info = self
                .store
                .items
                .iter()
                .find(|i| i.id == id)
                .and_then(|i| i.image_file.as_ref())
                .and_then(|f| read_image_info(&dir().join("images"), f));
            self.image_info.insert(id, info);
        }
        self.image_info.get(&id).copied().flatten()
    }

    fn row_preview(&mut self, item: &ClipItem) -> String {
        if item.private {
            return "\u{2022}".repeat(8);
        }
        match item.kind {
            ClipKind::Text | ClipKind::Link => preview::text_preview(item.text.as_deref().unwrap_or(""), preview::ROW_PREVIEW_CHARS),
            ClipKind::Files => preview::file_preview(&item.files, preview::ROW_PREVIEW_CHARS),
            ClipKind::Image => self
                .image_info(item.id)
                .map(preview::image_preview)
                .unwrap_or_else(|| i18n::text(key::CLIP_IMAGE).to_string()),
        }
    }

    /// Puts an item back on the clipboard; true when it worked.
    fn copy_back(&mut self, id: u64, hwnd: HWND) -> bool {
        let Some(item) = self.store.items.iter().find(|i| i.id == id).cloned() else { return false };
        let res = match item.kind {
            ClipKind::Text | ClipKind::Link => watch::write(hwnd, Payload::Text(item.text.as_deref().unwrap_or(""))),
            ClipKind::Files => watch::write(hwnd, Payload::Files(&item.files)),
            ClipKind::Image => {
                let Some(f) = &item.image_file else { return false };
                match read_image_png(&dir().join("images"), f) {
                    Some(png) => match imaging::png_to_dib(&png) {
                        Ok(dib) => watch::write(hwnd, Payload::Image { png: &png, dib: &dib }),
                        Err(e) => Err(e),
                    },
                    None => {
                        log::debug("clipboard image missing or unreadable");
                        return false;
                    }
                }
            }
        };
        if let Err(e) = res {
            log::debug(&format!("copy back failed: {e}"));
            return false;
        }
        // Bump to the top.
        if let Some(pos) = self.store.items.iter().position(|i| i.id == id) {
            let mut it = self.store.items.remove(pos);
            it.at_ms = now_unix_ms();
            self.store.items.insert(0, it);
            self.dirty = true;
            self.save(false);
        }
        true
    }

    fn set_pin(&mut self, id: u64, on: bool) {
        // Pinned images have their own byte cap; measure the files.
        let images = dir().join("images");
        let size_of = |item: &ClipItem| {
            item.image_file
                .as_deref()
                .and_then(|name| image_path_under(&images, name))
                .and_then(|path| std::fs::metadata(path).ok())
                .map_or(0, |m| m.len())
        };
        let image_bytes = self
            .store
            .items
            .iter()
            .find(|i| i.id == id)
            .map_or(0, size_of);
        let pinned_image_bytes: u64 = if on {
            self.store
                .items
                .iter()
                .filter(|i| i.pinned)
                .map(size_of)
                .sum()
        } else {
            0
        };
        let outcome = self.store.pin(id, on, image_bytes, pinned_image_bytes);
        if !outcome.accepted {
            // Past the pinned caps: the item simply stays unpinned.
            log::debug("clipboard: pin refused, pinned cap reached");
            return;
        }
        self.delete_files(outcome.dropped);
        self.thumbs
            .retain(|tid, _| self.store.items.iter().any(|i| i.id == *tid));
        self.image_info
            .retain(|iid, _| self.store.items.iter().any(|i| i.id == *iid));
        self.dirty = true;
        self.save(false);
    }

    fn open_edit(&mut self, id: u64, hwnd: HWND) {
        let Some(item) = self.store.items.iter().find(|i| i.id == id) else {
            return;
        };
        if !matches!(item.kind, ClipKind::Text | ClipKind::Link) {
            return;
        }
        let mut text = TextBox::default();
        text.set(item.text.as_deref().unwrap_or(""));
        text.keys.focus(hwnd);
        self.search.release();
        self.dismiss_preview();
        self.edit = Some(ClipEdit {
            id,
            text,
            field_rect: RectF::default(),
            ok_rect: RectF::default(),
            cancel_rect: RectF::default(),
        });
        self.edit_pressed = false;
    }

    fn save_edit(&mut self) {
        let Some(mut edit) = self.edit.take() else {
            return;
        };
        edit.text.keys.release();
        let text = edit.text.text().to_string();
        // An edit must not grow a pinned item past the pinned byte
        // cap; the old text stays instead.
        let pinned_bytes = self.store.pinned_totals().1;
        if let Some(item) = self.store.items.iter_mut().find(|i| i.id == edit.id) {
            if matches!(item.kind, ClipKind::Text | ClipKind::Link) {
                let old = item.text.as_ref().map_or(0, |t| t.len());
                if item.pinned
                    && pinned_bytes - old + text.len() > MAX_PINNED_TEXT_BYTES
                    && text.len() > old
                {
                    log::debug("clipboard: edit refused, pinned cap reached");
                } else {
                    item.kind = classify_text(&text);
                    item.text = Some(text);
                    self.dirty = true;
                }
            }
        }
        if self.dirty {
            let dropped = self.store.set_max(self.max_items);
            self.delete_files(dropped);
        }
        self.save(true);
    }

    fn cancel_edit(&mut self) {
        if let Some(mut edit) = self.edit.take() {
            edit.text.keys.release();
        }
        self.edit_pressed = false;
    }

    fn paste_plain(&mut self, id: u64, ctx: &mut Ctx) {
        let Some(item) = self.store.items.iter().find(|i| i.id == id).cloned() else {
            return;
        };
        let Some(text) = plain_text(&item) else {
            log::debug("clipboard item has no plain text");
            return;
        };
        self.selected = Some(id);
        self.search.release();
        self.dismiss_preview();
        if let Err(e) = watch::write(ctx.hwnd, Payload::Text(&text)) {
            log::debug(&format!("plain text copy failed: {e}"));
            return;
        }
        let (fg, class) = watch::foreground();
        if watch::should_paste(true, class.as_deref(), fg == ctx.hwnd) {
            watch::send_paste();
        }
    }

    fn drag_out(&mut self, id: u64) {
        let Some(item) = self.store.items.iter().find(|i| i.id == id).cloned() else { return };
        // A private picture has no plain file to hand over. Dragging it
        // out is the user exporting it on purpose, so the PNG goes to a
        // temporary file for the length of the drag and is deleted after.
        let mut temp_export: Option<PathBuf> = None;
        let image_path: Vec<String> = match (&item.image_file, item.private) {
            (Some(f), true) => match read_image_png(&dir().join("images"), f) {
                Some(png) => {
                    let path = std::env::temp_dir()
                        .join(format!("scrollpocket2-clip-{}-{id}.png", std::process::id()));
                    match crate::kept::write(&path, png) {
                        Ok(()) => {
                            let shown = path.to_string_lossy().into_owned();
                            temp_export = Some(path);
                            vec![shown]
                        }
                        Err(_) => Vec::new(),
                    }
                }
                None => Vec::new(),
            },
            (Some(f), false) => image_path_under(&dir().join("images"), f)
                .map(|path| vec![path.to_string_lossy().into_owned()])
                .unwrap_or_default(),
            (None, _) => Vec::new(),
        };
        if item.kind == ClipKind::Image && image_path.is_empty() {
            return;
        }
        let res = match item.kind {
            ClipKind::Text | ClipKind::Link => dragout::drag(DragPayload::Text(item.text.as_deref().unwrap_or("")), DROPEFFECT_COPY),
            ClipKind::Files => dragout::drag(DragPayload::Files(&item.files), DROPEFFECT_COPY),
            ClipKind::Image => dragout::drag(DragPayload::Files(&image_path), DROPEFFECT_COPY),
        };
        if let Some(path) = temp_export {
            let _ = std::fs::remove_file(path);
        }
        if let Err(e) = res {
            log::debug(&format!("drag out failed: {e}"));
        }
    }

    fn draw_head(&mut self, p: &mut Painter, r: RectF, hits: &mut Vec<HitRegion>) {
        let theme = p.theme.clone();
        let mut x = r.x;
        for (label_key, kind) in TABS {
            let label = i18n::text(label_key);
            let on = self.tab == kind;
            let st = TextStyle {
                size: 11.5,
                weight: 600,
                color: if on { theme.text } else { theme.subtext },
                align: Align::Center,
                ..TextStyle::default()
            };
            let w = tab_chip_width_for(p, label, &st, 8.0, 0.0);
            let pill = RectF { x, y: r.y, w, h: r.h };
            if on {
                p.round_rect(pill, r.h / 2.0, faint(theme.text, 0x1F));
            }
            draw_label_button(p, pill, label, &st);
            hits.push(HitRegion { rect: pill, action: Action::Clip(ClipAction::Tab(kind)), drag: false });
            x += w + 2.0;
        }
        // Right side: clear, pause, click mode, search.
        let right = r.x + r.w;
        let armed = clear_confirmed(self.clear_armed, tick_ms());
        let clear = if armed {
            let st = TextStyle { size: 10.0, weight: 600, color: danger_color(&theme), align: Align::Center, ..TextStyle::default() };
            let label = i18n::text(key::CLIP_CLEAR_UNPINNED);
            let w = label_button_width_for(p, label, &st, 10.0, false);
            let c = RectF { x: right - w, y: r.y, w, h: r.h };
            p.round_rect(c, r.h / 2.0, faint(danger_color(&theme), 0x33));
            draw_label_button(p, c, label, &st);
            c
        } else {
            let c = RectF { x: right - 24.0, y: r.y, w: 24.0, h: r.h };
            p.icon(GLYPH_DELETE, c, 12.0, theme.subtext);
            c
        };
        hits.push(HitRegion { rect: clear, action: Action::Clip(ClipAction::ClearUnpinned), drag: false });
        if !armed {
            self.tips.push((clear, IconTip::Clear));
        }
        let pause = RectF { x: clear.x - 26.0, w: 24.0, ..clear };
        let (g, c) = if self.paused { (GLYPH_RECORD, theme.accent) } else { (GLYPH_PAUSE, theme.subtext) };
        p.icon(g, pause, 12.0, c);
        hits.push(HitRegion { rect: pause, action: Action::Clip(ClipAction::TogglePause), drag: false });
        self.tips.push((pause, if self.paused { IconTip::Resume } else { IconTip::Pause }));
        let mode = RectF { x: pause.x - 26.0, w: 24.0, ..pause };
        self.draw_mode_button(p, mode, hits);
        let available = (mode.x - x - 12.0).max(0.0);
        let search_w = SEARCH_W.min(available);
        self.search_rect = RectF::default();
        if search_w >= 40.0 {
            let search = RectF {
                x: mode.x - 6.0 - search_w,
                y: r.y,
                w: search_w,
                h: r.h,
            };
            self.search_rect = search;
            p.round_rect(search, r.h / 2.0, faint(theme.text, if self.search.active() { 0x24 } else { 0x14 }));
            p.icon(GLYPH_SEARCH, RectF { x: search.x + 6.0, w: 18.0, ..search }, 11.0, theme.subtext);
            let field = RectF { x: search.x + 26.0, w: (search.w - 32.0).max(0.0), ..search };
            self.search.draw(p, field, i18n::text(key::CLIP_SEARCH), 12.0);
            hits.push(HitRegion { rect: search, action: Action::Clip(ClipAction::FocusSearch), drag: false });
            if self.paused {
                let note = RectF { x: x + 6.0, w: (search.x - x - 12.0).max(0.0), ..r };
                p.text(i18n::text(key::CLIP_PAUSED), note, &TextStyle { size: 11.0, weight: 600, color: theme.accent, ..TextStyle::default() });
            }
        }
    }

    fn draw_row(
        &mut self,
        p: &mut Painter,
        r: RectF,
        it: &ClipItem,
        now: i64,
        hovered: bool,
        selected: bool,
        dragged: bool,
        clip: RectF,
        hits: &mut Vec<HitRegion>,
    ) {
        let theme = p.theme.clone();
        let bg = if dragged {
            faint(theme.text, 0x08)
        } else if selected {
            faint(theme.accent, 0x28)
        } else if hovered {
            faint(theme.text, 0x18)
        } else {
            faint(theme.text, 0x09)
        };
        p.round_rect(r, ROW_R, bg);
        if selected {
            p.round_rect(RectF { x: r.x, y: r.y + 6.0, w: 3.0, h: r.h - 12.0 }, 1.5, theme.accent);
        }

        let icon = RectF { x: r.x + 8.0, y: r.y + (r.h - 20.0) / 2.0, w: 20.0, h: 20.0 };
        let glyph = if it.private {
            GLYPH_LOCK
        } else {
            match it.kind {
                ClipKind::Text => GLYPH_TEXT,
                ClipKind::Link => GLYPH_LINK,
                ClipKind::Image => GLYPH_IMAGE,
                ClipKind::Files => GLYPH_FILES,
            }
        };
        p.icon(glyph, icon, 13.0, if it.private { theme.accent } else { theme.subtext });

        let time = time_rect(r);
        let pin_slot = pin_slot_rect(r);
        let tx = text_x(r);
        let room = if hovered { hover_text_room(r) } else { idle_text_room(r, it.pinned) };
        let text = RectF { x: tx, y: r.y, w: room, h: r.h };
        let preview = self.row_preview(it);
        let st = TextStyle {
            size: if it.private { 13.0 } else { 12.0 },
            weight: if it.private { 700 } else { 400 },
            color: if dragged {
                Rgba(theme.text.0, theme.text.1, theme.text.2, 0x38)
            } else {
                theme.text
            },
            ..TextStyle::default()
        };
        let measured = if hovered { p.text_width(&preview, &st) } else { 0.0 };
        p.text(&preview, text, &st);

        let age = TextStyle { size: 10.5, weight: 600, color: theme.subtext, align: Align::Right, mono: true, ..TextStyle::default() };
        p.text(&relative_time(now, it.at_ms), time, &age);
        if it.pinned && !hovered {
            p.icon(GLYPH_PIN, pin_slot, 11.0, theme.accent);
        }

        if let Some(hit) = clip_rect(r, clip) {
            hits.push(HitRegion { rect: hit, action: Action::Clip(ClipAction::Copy(it.id)), drag: false });
        }
        if hovered {
            let pin = RectF { x: actions_x(r, measured), y: r.y + 3.0, w: ACTION_W, h: r.h - 6.0 };
            let del = RectF { x: pin.x + ACTION_STEP, ..pin };
            p.round_rect(pin, 6.0, faint(theme.text, 0x10));
            p.round_rect(del, 6.0, faint(theme.text, 0x10));
            p.icon(GLYPH_PIN, pin, 12.0, if it.pinned { theme.accent } else { theme.subtext });
            p.icon(GLYPH_DELETE, del, 12.0, theme.subtext);
            if let Some(hit) = clip_rect(pin, clip) {
                hits.push(HitRegion { rect: hit, action: Action::Clip(ClipAction::Pin(it.id, !it.pinned)), drag: false });
                self.tips.push((hit, if it.pinned { IconTip::Unpin } else { IconTip::Pin }));
            }
            if let Some(hit) = clip_rect(del, clip) {
                hits.push(HitRegion { rect: hit, action: Action::Clip(ClipAction::Delete(it.id)), drag: false });
                self.tips.push((hit, IconTip::Delete));
            }
        }
    }

    /// Copy-only (quiet accent) or paste-immediately (stronger accent).
    fn draw_mode_button(&mut self, p: &mut Painter, r: RectF, hits: &mut Vec<HitRegion>) {
        let theme = p.theme.clone();
        let (glyph, fill) = if self.paste_on_click {
            (GLYPH_PASTE, faint(theme.accent, 0x44))
        } else {
            (GLYPH_COPY, faint(theme.accent, 0x18))
        };
        p.round_rect(r, r.h / 2.0, fill);
        p.icon(glyph, r, 12.0, theme.accent);
        hits.push(HitRegion { rect: r, action: Action::Clip(ClipAction::ToggleClickMode), drag: false });
        self.tips.push((r, IconTip::Mode));
    }

    fn reset_preview(&mut self) {
        self.preview_rect = None;
        self.preview_for = None;
        self.preview_scroll_max = 0.0;
    }

    fn dismiss_preview(&mut self) {
        self.reset_preview();
        self.preview_scroll = 0.0;
        self.preview_suppressed = true;
    }

    fn draw_preview(&mut self, p: &mut Painter, area: RectF, shown: &[ClipItem], hits: &mut Vec<HitRegion>) {
        self.reset_preview();
        if self.preview_suppressed {
            return;
        }
        let Some(id) = self.hovered else { return };
        if tick_ms().saturating_sub(self.hover_since) < PREVIEW_DELAY_MS {
            return;
        }
        let Some(item) = shown.iter().find(|i| i.id == id).cloned() else { return };
        if item.private {
            let hint = i18n::text(key::CLIP_PRIVATE_HINT).to_string();
            self.draw_text_preview(p, area, &item, hint, true, hits);
            return;
        }
        match item.kind {
            ClipKind::Text | ClipKind::Link => {
                let text = item.text.as_deref().unwrap_or("").trim().to_string();
                self.draw_text_preview(p, area, &item, text, false, hits);
            }
            ClipKind::Files => {
                let text = item.files.iter().map(|f| file_name(f)).collect::<Vec<_>>().join("\n");
                self.draw_text_preview(p, area, &item, text, false, hits);
            }
            ClipKind::Image => self.draw_image_preview(p, area, &item, hits),
        }
    }

    fn draw_text_preview(&mut self, p: &mut Painter, area: RectF, item: &ClipItem, text: String, private: bool, hits: &mut Vec<HitRegion>) {
        let theme = p.theme.clone();
        let style = TextStyle { size: 12.5, color: theme.text, ellipsis: false, ..TextStyle::default() };
        let content_w = preview::text_content_width(area);
        let (_, measured) = p.wrapped_size(&text, content_w, &style);
        let full_h = measured.max(style.size * 1.5);
        let (w, body_h) = preview::text_tooltip_size(area, full_h);
        let h = (body_h + PREVIEW_META_H).min(area.h);
        let view_h = (h - PREVIEW_META_H - 2.0 * preview::TOOLTIP_PAD).max(0.0);
        let rect = preview::place_tooltip(area, self.hover_at, (w, h));
        self.preview_scroll_max = (full_h - view_h).max(0.0);
        self.preview_scroll = self.preview_scroll.clamp(0.0, self.preview_scroll_max);
        self.preview_rect = Some(rect);
        self.preview_for = Some(item.id);
        draw_preview_box(p, rect);

        let inner = RectF {
            x: rect.x + preview::TOOLTIP_PAD,
            y: rect.y + preview::TOOLTIP_PAD,
            w: (rect.w - 2.0 * preview::TOOLTIP_PAD).max(0.0),
            h: view_h,
        };
        p.push_clip(inner);
        if let Some(lines) = p.lines(&text, inner.w, &style) {
            p.draw_lines(&lines, inner.x, inner.y - self.preview_scroll, theme.text);
        }
        p.pop_clip();
        let body = RectF { h: (h - PREVIEW_META_H).max(0.0), ..rect };
        draw_preview_scrollbar(p, body, view_h, full_h, self.preview_scroll, self.preview_scroll_max);
        draw_saved_at(p, rect, item.at_ms);
        if private {
            let lock = RectF { x: rect.x + rect.w - 28.0, y: rect.y + 10.0, w: 16.0, h: 16.0 };
            p.icon(GLYPH_LOCK, lock, 11.0, theme.accent);
        }
        hits.push(HitRegion { rect, action: Action::Clip(ClipAction::DismissPreview), drag: false });
    }

    fn draw_image_preview(&mut self, p: &mut Painter, area: RectF, item: &ClipItem, hits: &mut Vec<HitRegion>) {
        let Some(info) = self.image_info(item.id) else {
            let text = i18n::text(key::CLIP_IMAGE).to_string();
            self.draw_text_preview(p, area, item, text, false, hits);
            return;
        };
        let image_area = RectF { h: (area.h - PREVIEW_META_H).max(0.0), ..area };
        let (w, body_h) = preview::image_tooltip_size(image_area, info.width, info.height);
        let h = body_h + PREVIEW_META_H;
        let rect = preview::place_tooltip(area, self.hover_at, (w, h));
        self.preview_rect = Some(rect);
        self.preview_for = Some(item.id);
        self.preview_scroll_max = 0.0;
        self.preview_scroll = 0.0;
        draw_preview_box(p, rect);
        let inner = RectF {
            x: rect.x + preview::TOOLTIP_PAD,
            y: rect.y + preview::TOOLTIP_PAD,
            w: (rect.w - 2.0 * preview::TOOLTIP_PAD).max(0.0),
            h: (h - PREVIEW_META_H - 2.0 * preview::TOOLTIP_PAD).max(0.0),
        };
        match self.thumbs.get(&item.id) {
            Some(bmp) => p.scaled_image(bmp, inner),
            None => {
                let theme = p.theme.clone();
                p.icon(GLYPH_IMAGE, inner, 28.0, theme.subtext);
            }
        }
        draw_saved_at(p, rect, item.at_ms);
        hits.push(HitRegion { rect, action: Action::Clip(ClipAction::DismissPreview), drag: false });
    }

    fn draw_edit(&mut self, p: &mut Painter, area: RectF, hits: &mut Vec<HitRegion>) {
        let Some(edit) = &mut self.edit else {
            return;
        };
        let theme = p.theme.clone();
        hits.push(HitRegion {
            rect: area,
            action: Action::Clip(ClipAction::Block),
            drag: false,
        });
        p.round_rect(area, 0.0, Rgba(0x00, 0x00, 0x00, 0x99));
        let w = 560.0f32.min(area.w - 24.0).max(260.0);
        let h = 340.0f32.min((area.h - 8.0).max(120.0)).min(area.h);
        let r = RectF {
            x: area.x + (area.w - w) / 2.0,
            y: area.y + (area.h - h) / 2.0,
            w,
            h,
        };
        p.round_rect(r, 14.0, theme.tint);
        p.round_rect(r, 14.0, faint(theme.text, 0x12));
        p.text(
            i18n::text(key::CLIP_EDIT_TITLE),
            RectF {
                x: r.x + 14.0,
                y: r.y + 10.0,
                w: r.w - 28.0,
                h: 22.0,
            },
            &TextStyle {
                size: 13.0,
                weight: 600,
                color: theme.text,
                ..TextStyle::default()
            },
        );
        let field = RectF {
            x: r.x + 14.0,
            y: r.y + 40.0,
            w: r.w - 28.0,
            h: (r.h - 96.0).max(24.0),
        };
        edit.field_rect = field;
        p.round_rect(field, 8.0, faint(theme.text, 0x1C));
        edit.text.draw(
            p,
            RectF {
                x: field.x + 9.0,
                y: field.y + 6.0,
                w: field.w - 18.0,
                h: field.h - 12.0,
            },
            "",
            12.5,
        );
        hits.push(HitRegion {
            rect: field,
            action: Action::Clip(ClipAction::EditFocus),
            drag: false,
        });
        let cancel_label = i18n::text(key::MEMO_CANCEL);
        let ok_label = i18n::text(key::CALENDAR_SAVE);
        let cancel_style = TextStyle {
            size: 11.5,
            color: theme.subtext,
            ..TextStyle::default()
        };
        let ok_style = TextStyle {
            size: 11.5,
            weight: 600,
            color: theme.text,
            ..TextStyle::default()
        };
        let cancel_w = label_button_width_for(p, cancel_label, &cancel_style, 12.0, false);
        let ok_w = label_button_width_for(p, ok_label, &ok_style, 12.0, false);
        let cancel = RectF {
            x: r.x + r.w - 14.0 - cancel_w,
            y: r.y + r.h - 40.0,
            w: cancel_w,
            h: 26.0,
        };
        let ok = RectF {
            x: cancel.x - 8.0 - ok_w,
            y: cancel.y,
            w: ok_w,
            h: 26.0,
        };
        edit.ok_rect = ok;
        edit.cancel_rect = cancel;
        p.round_rect(ok, 8.0, faint(theme.accent, 0x33));
        p.round_rect(cancel, 8.0, faint(theme.text, 0x18));
        draw_label_button(p, ok, ok_label, &ok_style);
        draw_label_button(p, cancel, cancel_label, &cancel_style);
        p.text(
            i18n::text(key::CLIP_EDIT_HINT),
            RectF {
                x: r.x + 14.0,
                y: r.y + r.h - 36.0,
                w: (ok.x - r.x - 22.0).max(0.0),
                h: 18.0,
            },
            &TextStyle {
                size: 10.0,
                color: theme.subtext,
                ellipsis: true,
                ..TextStyle::default()
            },
        );
        hits.push(HitRegion {
            rect: ok,
            action: Action::Clip(ClipAction::EditSave),
            drag: false,
        });
        hits.push(HitRegion {
            rect: cancel,
            action: Action::Clip(ClipAction::EditCancel),
            drag: false,
        });
    }

    fn draw_empty(&self, p: &mut Painter, r: RectF) {
        let theme = p.theme.clone();
        let mid = r.y + r.h / 2.0;
        p.icon(GLYPH_EMPTY, RectF { y: mid - 46.0, h: 30.0, ..r }, 22.0, theme.subtext);
        let (title, sub) = if self.search.text.is_empty() {
            (i18n::text(key::CLIP_EMPTY_TITLE), i18n::text(key::CLIP_EMPTY_SUB))
        } else {
            (i18n::text(key::CLIP_NO_MATCH_TITLE), i18n::text(key::CLIP_NO_MATCH_SUB))
        };
        let t = TextStyle { size: 14.0, weight: 700, color: theme.text, align: Align::Center, ..TextStyle::default() };
        p.text(title, RectF { y: mid - 10.0, h: 20.0, ..r }, &t);
        let s = TextStyle { size: 12.0, color: theme.subtext, align: Align::Center, ..TextStyle::default() };
        p.text(sub, RectF { y: mid + 12.0, h: 18.0, ..r }, &s);
    }

    /// Indicator only, matching the train list: no drag. Hidden when the
    /// page fits in the strip.
    fn draw_page_scroll(&self, p: &mut Painter, strip: RectF, content_h: f32) {
        let track = RectF {
            x: strip.x + strip.w - 4.0,
            y: strip.y + 4.0,
            w: 3.0,
            h: (strip.h - 8.0).max(0.0),
        };
        let Some(thumb) = page::scroll_thumb(track.y, track.h, strip.h, content_h, self.scroll) else {
            return;
        };
        let theme = p.theme.clone();
        p.round_rect(track, 1.5, faint(theme.text, 0x10));
        p.round_rect(RectF { y: thumb.y, h: thumb.h, ..track }, 1.5, faint(theme.text, 0x40));
    }

    /// `◀ 履歴 1 / 12 ▶`, always reserved so the row strip keeps its height.
    fn draw_footer(&mut self, p: &mut Painter, r: RectF, len: usize, hits: &mut Vec<HitRegion>) {
        let theme = p.theme.clone();
        let label = page::format_pager(i18n::text(key::CLIP_PAGE), self.page, len);
        let st = TextStyle { size: 11.0, weight: 600, color: theme.subtext, align: Align::Center, ..TextStyle::default() };
        let label_w = p.text_width(&label, &st);
        let btn = 22.0;
        let gap = 4.0;
        let group_w = btn + gap + label_w + gap + btn;
        let group_x = r.x + ((r.w - group_w) / 2.0).max(0.0);
        let y = r.y + (r.h - btn) / 2.0;
        let prev = RectF { x: group_x, y, w: btn, h: btn };
        let next = RectF { x: group_x + btn + gap + label_w + gap, y, w: btn, h: btn };
        let label_r = RectF { x: prev.x + btn + gap, y: r.y, w: label_w, h: r.h };
        let page = page::page_of(self.page, len);
        self.draw_page_arrow(p, prev, GLYPH_CHEVRON_LEFT, page.index > 0, -1, IconTip::PagePrev, hits);
        p.text(&label, label_r, &st);
        self.draw_page_arrow(p, next, GLYPH_CHEVRON_RIGHT, page.index + 1 < page.count, 1, IconTip::PageNext, hits);
        if self.copied_notice() {
            let room = (group_x - r.x - 8.0).max(0.0);
            if room >= 24.0 {
                p.text(
                    i18n::text(key::CLIP_COPIED),
                    RectF { x: r.x + 4.0, y: r.y, w: room - 4.0, h: r.h },
                    &TextStyle { size: 11.0, weight: 600, color: theme.accent, ellipsis: true, ..TextStyle::default() },
                );
            }
        }
    }

    fn draw_page_arrow(
        &mut self,
        p: &mut Painter,
        r: RectF,
        glyph: char,
        enabled: bool,
        delta: i32,
        tip: IconTip,
        hits: &mut Vec<HitRegion>,
    ) {
        let theme = p.theme.clone();
        if enabled {
            p.round_rect(r, r.h / 2.0, faint(theme.text, 0x14));
            p.icon(glyph, r, 12.0, theme.text);
            hits.push(HitRegion { rect: r, action: Action::Clip(ClipAction::Page(delta)), drag: false });
            self.tips.push((r, tip));
        } else {
            p.icon(glyph, r, 12.0, faint(theme.subtext, 0x50));
        }
    }
}

impl ClipPanel {
    /// Search text or kind filter changed since the last draw: back to page 1.
    /// The first draw only records the filter, so opening the tab does not
    /// clear a preview that has not been shown yet.
    fn note_filter(&mut self) {
        let key = (self.search.text.clone(), self.tab);
        if self.seen_filter.as_ref() == Some(&key) {
            return;
        }
        let first = self.seen_filter.is_none();
        self.seen_filter = Some(key);
        if !first {
            self.page = page::page_after_query_change();
            self.scroll = 0.0;
        }
    }

    /// One search, then only the current page's items. `ids` is the whole
    /// filtered list, so the pager knows the total without a second pass.
    fn page_window(&mut self) -> (Vec<u64>, Vec<ClipItem>) {
        let (ids, items, page) = {
            let refs = self.store.search(&self.search.text, self.tab);
            let len = refs.len();
            let page = page::page_after_list_change(self.page, len);
            let view = page::page_of(page, len);
            let ids: Vec<u64> = refs.iter().map(|i| i.id).collect();
            let items: Vec<ClipItem> = refs[view.start..view.end].iter().map(|item| (*item).clone()).collect();
            (ids, items, page)
        };
        if page != self.page {
            self.scroll = 0.0;
        }
        self.page = page;
        (ids, items)
    }

    /// Moves by one page. The selection follows when it is not already on
    /// the page that opens, so the next Up or Down does not jump back.
    fn change_page(&mut self, delta: i32) -> bool {
        let ids = self.shown_ids();
        let last = page::page_count(ids.len()).saturating_sub(1);
        let next = (self.page as i32 + delta).clamp(0, last as i32) as usize;
        if next == self.page {
            return false;
        }
        self.page = next;
        self.scroll = 0.0;
        let _ = self.clear_hover();
        let view = page::page_of(next, ids.len());
        if !self.selected.is_some_and(|id| ids[view.start..view.end].contains(&id)) {
            self.selected = ids.get(view.start).copied();
        }
        true
    }

    fn toggle_click_mode(&mut self) {
        let next = !self.paste_on_click;
        let value = if next { "true" } else { "false" };
        match crate::settings::edit::save_key("clipboard", "paste_on_click", value) {
            Ok(_) => self.paste_on_click = next,
            Err(e) => log::debug(&format!("clipboard click mode save failed: {e}")),
        }
    }

    fn copied_notice(&self) -> bool {
        self.copied_at.is_some_and(|at| tick_ms().saturating_sub(at) < COPIED_MS)
    }

    fn tip_at(&self, x: f32, y: f32) -> Option<IconTip> {
        self.tips.iter().rev().find(|(r, _)| r.contains(x, y)).map(|(_, tip)| *tip)
    }

    fn shown_ids(&self) -> Vec<u64> {
        self.store.search(&self.search.text, self.tab).into_iter().map(|i| i.id).collect()
    }

    fn keep_selection_visible(&mut self) {
        let ids = self.shown_ids();
        let Some(at) = self.selected.and_then(|id| ids.iter().position(|i| *i == id)) else { return };
        let view = page::page_of(at / page::PAGE_SIZE, ids.len());
        if view.index != self.page {
            self.page = view.index;
            self.scroll = 0.0;
        }
        let within = at - view.start;
        let count = view.end.saturating_sub(view.start);
        self.scroll = preview::reveal_scroll(self.scroll, within, row_h(), ROW_GAP, self.list_rect.h, count);
    }

    fn move_selection(&mut self, forward: bool) {
        let ids = self.shown_ids();
        let current = self.selected.and_then(|id| ids.iter().position(|i| *i == id));
        self.selected = preview::next_selected(ids.len(), current, forward).and_then(|at| ids.get(at).copied());
        self.dismiss_preview();
        self.keep_selection_visible();
    }

    fn copy_entry(&mut self, id: u64, ctx: &mut Ctx) {
        self.selected = Some(id);
        self.search.release();
        self.dismiss_preview();
        if self.copy_back(id, ctx.hwnd) {
            let (fg, class) = watch::foreground();
            if self.paste_on_click && watch::should_paste(true, class.as_deref(), fg == ctx.hwnd) {
                watch::send_paste();
            } else if !self.paste_on_click {
                self.copied_at = Some(tick_ms());
            }
        }
    }

    /// Enter: put the item on the clipboard and paste it into the app that
    /// had the keyboard, even when a click only copies.
    fn paste_entry(&mut self, id: u64, ctx: &mut Ctx) {
        self.selected = Some(id);
        self.search.release();
        self.dismiss_preview();
        if self.copy_back(id, ctx.hwnd) {
            let (fg, class) = watch::foreground();
            if watch::should_paste(true, class.as_deref(), fg == ctx.hwnd) {
                watch::send_paste();
            }
        }
    }

    fn remove_entry(&mut self, id: u64) {
        let old = self.shown_ids().iter().position(|i| *i == id);
        let file = self.store.remove(id);
        self.delete_files(file.into_iter().collect());
        self.thumbs.remove(&id);
        self.image_info.remove(&id);
        if self.selected == Some(id) {
            let ids = self.shown_ids();
            self.selected = old
                .and_then(|at| ids.get(at.min(ids.len().saturating_sub(1))).copied())
                .or_else(|| ids.first().copied());
        }
        if self.hovered == Some(id) {
            self.hovered = None;
            self.reset_preview();
        }
        self.keep_selection_visible();
        self.dirty = true;
        self.save(false);
    }

    fn clear_hover(&mut self) -> bool {
        let had = self.hovered.is_some() || self.preview_rect.is_some();
        self.hovered = None;
        self.hover_since = 0;
        self.preview_scroll = 0.0;
        self.preview_suppressed = false;
        self.reset_preview();
        had
    }
}

impl ClipPanel {
    fn pin_drop_index_at(&self, x: f32, y: f32) -> Option<usize> {
        if !self.list_rect.contains(x, y) {
            return None;
        }
        let rects: Vec<RectF> = self.pin_rects.iter().map(|(_, rect)| *rect).collect();
        let at = reorder::nearest_slot(&rects, x, y, false)?;
        self.pin_rects.get(at).map(|(index, _)| *index)
    }
}

impl Panel for ClipPanel {
    fn id(&self) -> PanelId {
        PanelId::Clipboard
    }

    fn on_open(&mut self, ctx: &mut Ctx) {
        self.paste_on_click = ctx.cfg.clipboard.paste_on_click;
        self.clear_hover();
    }

    fn on_close(&mut self, _ctx: &mut Ctx) {
        self.search.release();
        self.cancel_edit();
        self.clear_armed = None;
        self.pointer_inside = false;
        self.hover_tip = None;
        self.clear_hover();
        self.save(true);
    }

    fn draw(&mut self, p: &mut Painter, area: RectF, hits: &mut Vec<HitRegion>) {
        self.tips.clear();
        let head = RectF { h: HEAD_H, ..area };
        self.draw_head(p, head, hits);
        let foot = RectF { y: area.y + area.h - FOOT_H, h: FOOT_H, ..area };
        let top = area.y + HEAD_H + 8.0;
        let strip = RectF { y: top, h: (foot.y - FOOT_GAP - top).max(0.0), ..area };
        self.list_rect = strip;
        self.row_rects.clear();
        self.note_filter();
        let (ids, shown) = self.page_window();
        if self.selected.is_some_and(|id| !ids.contains(&id)) {
            self.selected = None;
        }
        if self.hovered.is_some_and(|id| !shown.iter().any(|i| i.id == id)) {
            self.clear_hover();
        }
        let height = row_h();
        self.scroll = clamp_scroll(self.scroll, shown.len(), height, ROW_GAP, strip.h);
        if shown.is_empty() {
            self.reset_preview();
            self.draw_empty(p, strip);
        } else {
            let now = now_unix_ms();
            let theme = p.theme.clone();
            self.pin_order.clear();
            self.pin_rects.clear();
            let mut pin_index = 0usize;
            p.push_clip(strip);
            for (i, it) in shown.iter().enumerate() {
                let row = RectF { y: strip.y + i as f32 * (height + ROW_GAP) - self.scroll, h: height, ..strip };
                let Some(visible) = clip_rect(row, strip) else { continue };
                self.row_rects.push((it.id, visible));
                let dragged = if it.pinned {
                    let index = pin_index;
                    pin_index += 1;
                    self.pin_order.push(it.id);
                    self.pin_rects.push((index, visible));
                    self.pin_drag.is_some_and(|drag| drag.moved && drag.from == index)
                } else {
                    false
                };
                self.draw_row(p, row, it, now, self.hovered == Some(it.id), self.selected == Some(it.id), dragged, strip, hits);
            }
            if let Some(drag) = self.pin_drag.filter(|drag| drag.moved) {
                if let Some(to) = drag.to.filter(|to| *to != drag.from)
                    && let Some((_, target)) = self.pin_rects.iter().find(|(index, _)| *index == to)
                {
                    let y = if to > drag.from { target.y + target.h + 1.0 } else { target.y - 1.0 };
                    reorder::draw_insert_line_h(p, target.x, y, target.w, theme.accent);
                }
                let ghost_id = self.pin_order.get(drag.from).copied();
                if let Some(item) = ghost_id.and_then(|id| shown.iter().find(|item| item.id == id)) {
                    let ghost = RectF { x: drag.x - drag.grab.0, y: drag.y - drag.grab.1, w: drag.size.0, h: drag.size.1 };
                    reorder::draw_ghost_box(p, ghost, ROW_R, &theme);
                    let preview = self.row_preview(item);
                    p.text(
                        &preview,
                        RectF { x: ghost.x + 8.0, y: ghost.y, w: (ghost.w - 16.0).max(0.0), h: ghost.h },
                        &TextStyle { size: 12.0, color: Rgba(theme.text.0, theme.text.1, theme.text.2, 0xC0), ..TextStyle::default() },
                    );
                }
            }
            p.pop_clip();
            self.draw_page_scroll(p, strip, page::content_height(shown.len(), height, ROW_GAP));
            p.push_clip(strip);
            self.draw_preview(p, strip, &shown, hits);
            p.pop_clip();
        }
        self.draw_footer(p, foot, ids.len(), hits);
        self.draw_edit(p, area, hits);
    }

    fn on_action(&mut self, a: &Action, ctx: &mut Ctx) -> bool {
        let Action::Clip(a) = a else { return false };
        match a {
            ClipAction::Tab(k) => {
                self.tab = *k;
                self.clear_hover();
            }
            ClipAction::Page(delta) => return self.change_page(*delta),
            ClipAction::ToggleClickMode => self.toggle_click_mode(),
            ClipAction::FocusSearch => {
                self.dismiss_preview();
                self.search.focus(ctx.hwnd);
            }
            ClipAction::Copy(id) => self.copy_entry(*id, ctx),
            ClipAction::PastePlain(id) => self.paste_plain(*id, ctx),
            ClipAction::Edit(id) => self.open_edit(*id, ctx.hwnd),
            ClipAction::EditSave => self.save_edit(),
            ClipAction::EditCancel => self.cancel_edit(),
            ClipAction::EditFocus => {
                if let Some(edit) = &mut self.edit {
                    edit.text.keys.focus(ctx.hwnd);
                    self.edit_pressed = true;
                }
            }
            ClipAction::Pin(id, on) => {
                self.dismiss_preview();
                self.set_pin(*id, *on);
            }
            ClipAction::Delete(id) => self.remove_entry(*id),
            ClipAction::ClearUnpinned => {
                self.dismiss_preview();
                if !clear_confirmed(self.clear_armed, tick_ms()) {
                    self.clear_armed = Some(tick_ms());
                    return true;
                }
                self.clear_armed = None;
                let files = self.store.clear_unpinned();
                self.delete_files(files);
                self.thumbs.retain(|id, _| self.store.items.iter().any(|i| i.id == *id));
                self.image_info.retain(|id, _| self.store.items.iter().any(|i| i.id == *id));
                if self.selected.is_some_and(|id| !self.store.items.iter().any(|i| i.id == id)) {
                    self.selected = self.store.items.first().map(|i| i.id);
                }
                self.keep_selection_visible();
                self.dirty = true;
                self.save(true);
            }
            ClipAction::TogglePause => {
                self.dismiss_preview();
                self.paused = !self.paused;
            }
            ClipAction::DragStart(id) => {
                self.dismiss_preview();
                self.drag_out(*id);
            }
            ClipAction::DismissPreview => self.dismiss_preview(),
            ClipAction::Block => {}
        }
        true
    }

    fn on_event(&mut self, e: &AppEvent, ctx: &mut Ctx) -> bool {
        match e {
            AppEvent::ConfigChanged => {
                let mode_changed = self.paste_on_click != ctx.cfg.clipboard.paste_on_click;
                self.paste_on_click = ctx.cfg.clipboard.paste_on_click;
                let max = ctx.cfg.clipboard.max_items;
                if self.max_items == max {
                    return mode_changed;
                }
                self.max_items = max;
                let dropped = self.store.set_max(max);
                self.delete_files(dropped);
                self.thumbs
                    .retain(|id, _| self.store.items.iter().any(|i| i.id == *id));
                self.image_info
                    .retain(|id, _| self.store.items.iter().any(|i| i.id == *id));
                if self.selected.is_some_and(|id| !self.store.items.iter().any(|i| i.id == id)) {
                    self.selected = self.store.items.first().map(|i| i.id);
                }
                self.keep_selection_visible();
                self.dirty = true;
                self.save(true);
                true
            }
            AppEvent::ClipboardChanged if ctx.cfg.clipboard.enabled => {
                if self.max_items != ctx.cfg.clipboard.max_items {
                    self.max_items = ctx.cfg.clipboard.max_items;
                    let dropped = self.store.set_max(self.max_items);
                    self.delete_files(dropped);
                }
                match watch::read(ctx.hwnd, self.paused, ctx.cfg.clipboard.capture_private) {
                    Some((c, private)) => {
                        self.capture(c, private, ctx);
                        true
                    }
                    None => {
                        self.save(false);
                        false
                    }
                }
            }
            AppEvent::ClipboardCaptured(done) => match done {
                Some(done) => self.apply_capture(done, ctx.dev),
                None => false,
            },
            _ => false,
        }
    }

    fn on_key(&mut self, key: VIRTUAL_KEY, ctx: &mut Ctx) -> bool {
        if key == VK_ESCAPE && self.pin_drag.take().is_some() {
            return true;
        }
        if self.edit.is_some() {
            if key == VK_ESCAPE {
                self.cancel_edit();
                return true;
            }
            if key == VK_RETURN && key_held(VK_CONTROL) {
                self.save_edit();
                return true;
            }
            return self
                .edit
                .as_mut()
                .is_some_and(|edit| edit.text.on_key(key));
        }
        let typing = self.search.has_keyboard();
        if self.search.active() && self.search.on_key(key) {
            return true;
        }
        match key {
            VK_PRIOR => return self.change_page(-1),
            VK_NEXT => return self.change_page(1),
            VK_UP => self.move_selection(false),
            VK_DOWN => self.move_selection(true),
            VK_LEFT if !typing => return self.change_page(-1),
            VK_RIGHT if !typing => return self.change_page(1),
            VK_HOME if !typing => {
                self.selected = self.shown_ids().first().copied();
                self.keep_selection_visible();
            }
            VK_END if !typing => {
                self.selected = self.shown_ids().last().copied();
                self.keep_selection_visible();
            }
            VK_RETURN => {
                if let Some(id) = self.selected {
                    if key_held(VK_CONTROL) {
                        self.paste_plain(id, ctx);
                    } else {
                        self.paste_entry(id, ctx);
                    }
                }
            }
            VK_DELETE => {
                if let Some(id) = self.selected {
                    self.remove_entry(id);
                }
            }
            VK_SPACE if !typing => {
                self.dismiss_preview();
                if let Some(id) = self.selected {
                    let on = self
                        .store
                        .items
                        .iter()
                        .find(|item| item.id == id)
                        .is_some_and(|item| !item.pinned);
                    self.set_pin(id, on);
                }
            }
            VK_F2 => {
                if let Some(id) = self.selected {
                    self.open_edit(id, ctx.hwnd);
                }
            }
            _ => return false,
        }
        true
    }

    fn on_char(&mut self, c: char, ctx: &mut Ctx) -> bool {
        if self.edit.is_some() {
            if c == '\u{1b}' {
                self.cancel_edit();
                return true;
            }
            if let Some(edit) = &mut self.edit {
                edit.text.on_char(c, ctx.hwnd);
            }
            return true;
        }
        if !self.search.active() {
            return false;
        }
        if c == '\u{1b}' {
            if self.search.text.is_empty() {
                self.search.release();
            } else {
                self.search.text.clear();
                self.page = page::page_after_query_change();
                self.scroll = 0.0;
                self.dismiss_preview();
            }
            return true;
        }
        self.search.on_char(c, ctx.hwnd);
        self.page = page::page_after_query_change();
        self.scroll = 0.0;
        self.dismiss_preview();
        true
    }

    fn on_press(&mut self, x: f32, y: f32, ctx: &mut Ctx) -> bool {
        if self.edit.is_none()
            && let Some(&(index, rect)) = self
                .pin_rects
                .iter()
                .find(|(_, rect)| rect.contains(x, y))
        {
            self.pin_drag = Some(ReorderDrag::new(index, x, y, rect));
            return true;
        }
        if let Some(edit) = &mut self.edit {
            if edit.field_rect.contains(x, y) {
                edit.text.keys.focus(ctx.hwnd);
                self.edit_pressed = edit.text.press(x, y);
                return true;
            }
            self.edit_pressed = false;
            return false;
        }
        if self.search_rect.contains(x, y) {
            self.search.focus(ctx.hwnd);
            self.search.press(x, y);
            self.search_pressed = true;
            return true;
        }
        self.search_pressed = false;
        false
    }

    fn on_press_move(&mut self, x: f32, y: f32) {
        if self.pin_drag.is_some() {
            let to = self.pin_drop_index_at(x, y);
            let mut drag_out = None;
            if let Some(drag) = self.pin_drag.as_mut() {
                drag.follow(x, y, to);
                if drag.moved && !self.list_rect.contains(x, y) {
                    drag_out = self.pin_order.get(drag.from).copied();
                }
            }
            if let Some(id) = drag_out {
                self.pin_drag = None;
                self.drag_out(id);
                unsafe {
                    let _ = ReleaseCapture();
                }
            }
            return;
        }
        if let Some(edit) = &mut self.edit {
            if self.edit_pressed {
                edit.text.drag(x, y);
            }
            return;
        }
        if self.search_pressed {
            self.search.drag(x, y);
        }
    }

    fn on_press_end(&mut self, x: f32, y: f32, ctx: &mut Ctx) -> bool {
        let Some(drag) = self.pin_drag.take() else {
            return false;
        };
        if !drag.moved {
            if let Some(&(index, _)) = self
                .pin_rects
                .iter()
                .find(|(_, rect)| rect.contains(x, y))
                && let Some(id) = self.pin_order.get(index).copied()
            {
                self.copy_entry(id, ctx);
            }
            return true;
        }
        if let Some(to) = self.pin_drop_index_at(x, y) {
            let visible = self.pin_order.clone();
            if self.store.reorder_pinned(&visible, drag.from, to) {
                self.dirty = true;
                self.save(true);
            }
        }
        true
    }

    fn on_context_menu(&mut self, x: f32, y: f32, ctx: &mut Ctx) -> bool {
        if self.edit.is_some() {
            return false;
        }
        let Some(id) = self
            .row_rects
            .iter()
            .find(|(_, rect)| rect.contains(x, y))
            .map(|(id, _)| *id)
        else {
            return false;
        };
        let Some(item) = self.store.items.iter().find(|item| item.id == id) else {
            return false;
        };
        let mut entries = vec![(1, i18n::text(key::CLIP_PASTE).to_string())];
        if plain_text(item).is_some() {
            entries.push((2, i18n::text(key::CLIP_PASTE_PLAIN).to_string()));
        }
        if matches!(item.kind, ClipKind::Text | ClipKind::Link) {
            entries.push((3, i18n::text(key::CLIP_EDIT).to_string()));
        }
        entries.push((
            4,
            i18n::text(if item.pinned {
                key::CLIP_UNPIN
            } else {
                key::CLIP_PIN
            })
            .to_string(),
        ));
        entries.push((5, i18n::text(key::MEMO_DELETE).to_string()));
        let refs: Vec<(u32, &str)> = entries
            .iter()
            .map(|(id, label)| (*id, label.as_str()))
            .collect();
        match crate::shelf::context_menu(ctx.dev, ctx.cfg.active_theme(), ctx.hwnd, &refs) {
            Some(1) => self.paste_entry(id, ctx),
            Some(2) => self.paste_plain(id, ctx),
            Some(3) => self.open_edit(id, ctx.hwnd),
            Some(4) => {
                let on = self
                    .store
                    .items
                    .iter()
                    .find(|item| item.id == id)
                    .is_some_and(|item| !item.pinned);
                self.set_pin(id, on);
            }
            Some(5) => self.remove_entry(id),
            _ => {}
        }
        true
    }

    fn on_hover(&mut self, x: f32, y: f32, ctx: &mut Ctx) -> bool {
        self.pointer = (x, y);
        self.pointer_inside = true;
        let next_tip = if self.edit.is_some() { None } else { self.tip_at(x, y) };
        let tip_changed = next_tip != self.hover_tip;
        self.hover_tip = next_tip;
        if self.edit.is_some() {
            return tip_changed;
        }
        if self.hovered.is_some() && self.preview_rect.is_some_and(|r| r.contains(x, y)) {
            return tip_changed;
        }
        let hit = self.row_rects.iter().find(|(_, r)| r.contains(x, y)).map(|(id, _)| *id);
        if let Some(id) = hit {
            if self.store.items.iter().find(|i| i.id == id).is_some_and(|i| i.kind == ClipKind::Image) {
                self.load_thumb(id, ctx.dev);
                let _ = self.image_info(id);
            }
        }
        if hit == self.hovered {
            return tip_changed;
        }
        self.hovered = hit;
        self.hover_since = tick_ms();
        self.hover_at = (x, y);
        self.preview_scroll = 0.0;
        self.preview_suppressed = false;
        self.reset_preview();
        true
    }

    fn hover_tooltip(&self, p: &Painter, max_w: f32) -> Option<MeasuredTooltip> {
        if self.edit.is_some() || !self.pointer_inside {
            return None;
        }
        let key = match self.tip_at(self.pointer.0, self.pointer.1)? {
            IconTip::Mode => {
                if self.paste_on_click { key::CLIP_MODE_PASTE_TIP } else { key::CLIP_MODE_COPY_TIP }
            }
            IconTip::Pause => key::CLIP_PAUSE_TIP,
            IconTip::Resume => key::CLIP_RESUME_TIP,
            IconTip::Clear => key::CLIP_CLEAR_TIP,
            IconTip::Pin => key::CLIP_PIN,
            IconTip::Unpin => key::CLIP_UNPIN,
            IconTip::Delete => key::CLIP_DELETE_TIP,
            IconTip::PagePrev => key::CLIP_PAGE_PREV,
            IconTip::PageNext => key::CLIP_PAGE_NEXT,
        };
        Some(Tooltip::Label(i18n::text(key).to_string()).measure(p, max_w))
    }

    fn on_leave(&mut self) -> bool {
        self.pointer_inside = false;
        let tip = self.hover_tip.take().is_some();
        self.clear_hover() || tip
    }

    fn caret_rect(&self) -> Option<RectF> {
        if let Some(edit) = &self.edit {
            edit.text.caret_rect()
        } else {
            self.search.caret_rect()
        }
    }

    fn holds_open(&self) -> bool {
        self.search.has_keyboard()
            || self
                .edit
                .as_ref()
                .is_some_and(|edit| edit.text.keys.has_keyboard())
            || self.pin_drag.is_some()
    }

    fn tick_ms(&self) -> Option<u32> {
        if self.hovered.is_some() && !self.preview_suppressed && self.preview_for.is_none() {
            Some(40)
        } else if self.copied_notice() {
            Some(200)
        } else {
            None
        }
    }

    fn on_wheel(&mut self, delta: i32) -> bool {
        if let Some(edit) = &mut self.edit {
            if edit.field_rect.contains(self.pointer.0, self.pointer.1) {
                edit.text.on_wheel(delta);
            }
            return true;
        }
        if self.preview_rect.is_some_and(|r| r.contains(self.pointer.0, self.pointer.1)) {
            if self.preview_scroll_max > 0.0 {
                self.preview_scroll = (self.preview_scroll - delta as f32 / 120.0 * PREVIEW_WHEEL_STEP).clamp(0.0, self.preview_scroll_max);
            } else {
                self.dismiss_preview();
            }
            return true;
        }
        if self.preview_rect.is_some() {
            self.dismiss_preview();
        }
        self.scroll -= delta as f32 / 120.0 * WHEEL_STEP;
        true
    }
}

impl Drop for ClipPanel {
    fn drop(&mut self) {
        self.save(true);
    }
}

fn clip_rect(r: RectF, clip: RectF) -> Option<RectF> {
    let left = r.x.max(clip.x);
    let right = (r.x + r.w).min(clip.x + clip.w);
    let top = r.y.max(clip.y);
    let bottom = (r.y + r.h).min(clip.y + clip.h);
    (right > left && bottom > top).then_some(RectF { x: left, y: top, w: right - left, h: bottom - top })
}

fn read_image_info(images: &Path, name: &str) -> Option<ImageInfo> {
    if is_sealed_image_name(name) {
        let png = read_image_png(images, name)?;
        let (width, height) = imaging::png_size(&png)?;
        return Some(ImageInfo { width, height, bytes: png.len() as u64 });
    }
    let mut file = std::fs::File::open(image_path_under(images, name)?).ok()?;
    let mut head = [0u8; 24];
    file.read_exact(&mut head).ok()?;
    let (width, height) = imaging::png_size(&head)?;
    let bytes = file.metadata().ok()?.len();
    Some(ImageInfo { width, height, bytes })
}

fn draw_preview_box(p: &mut Painter, r: RectF) {
    let theme = p.theme.clone();
    p.round_rect(r, 13.0, faint(theme.text, 0x28));
    let inner = RectF { x: r.x + 1.0, y: r.y + 1.0, w: (r.w - 2.0).max(0.0), h: (r.h - 2.0).max(0.0) };
    let tint = theme.tint;
    p.round_rect(inner, 12.0, Rgba(tint.0, tint.1, tint.2, tint.3.max(0xF2)));
}

fn draw_saved_at(p: &mut Painter, r: RectF, at_ms: i64) {
    if r.h < PREVIEW_META_H {
        return;
    }
    let theme = p.theme.clone();
    let y = r.y + r.h - PREVIEW_META_H;
    p.round_rect(
        RectF {
            x: r.x + preview::TOOLTIP_PAD,
            y: y - 1.0,
            w: (r.w - 2.0 * preview::TOOLTIP_PAD).max(0.0),
            h: 1.0,
        },
        0.5,
        faint(theme.text, 0x18),
    );
    let line = RectF {
        x: r.x + preview::TOOLTIP_PAD,
        y,
        w: (r.w - 2.0 * preview::TOOLTIP_PAD).max(0.0),
        h: PREVIEW_META_H,
    };
    let style = TextStyle { size: 10.5, color: theme.subtext, ..TextStyle::default() };
    p.text(&saved_at_text(at_ms, i18n::language()), line, &style);
}

fn draw_preview_scrollbar(p: &mut Painter, r: RectF, view_h: f32, full_h: f32, scroll: f32, max: f32) {
    if max <= 0.0 || full_h <= 0.0 {
        return;
    }
    let theme = p.theme.clone();
    let track = RectF { x: r.x + r.w - 6.0, y: r.y + 8.0, w: 3.0, h: (r.h - 16.0).max(0.0) };
    let thumb_h = (track.h * (view_h / full_h).clamp(0.0, 1.0)).max(18.0).min(track.h);
    let at = if max <= 0.0 { 0.0 } else { (scroll / max).clamp(0.0, 1.0) };
    let thumb = RectF { y: track.y + (track.h - thumb_h) * at, h: thumb_h, ..track };
    p.round_rect(track, 1.5, faint(theme.text, 0x18));
    p.round_rect(thumb, 1.5, faint(theme.accent, 0xAA));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn relative_times_read_naturally() {
        let now = 10_000_000;
        assert_eq!(relative_time(now, now - 5_000), i18n::text(key::CLIP_NOW));
        assert_eq!(relative_time(now, now - 3 * 60_000), "3m");
        assert_eq!(relative_time(now, now - 5 * 3_600_000), "5h");
        assert_eq!(relative_time(now + 3 * 86_400_000, now), "3d");
        assert_eq!(relative_time(now, now + 1_000), i18n::text(key::CLIP_NOW), "clock skew");
    }

    #[test]
    fn hover_tooltips_show_the_saved_day_and_time() {
        use chrono::TimeZone;
        let local = chrono::Local.with_ymd_and_hms(2026, 12, 11, 16, 25, 0).single().unwrap();
        let at = local.timestamp_millis();
        assert_eq!(saved_at_text(at, i18n::Language::En), "Saved: 2026-12-11 16:25");
        assert_eq!(saved_at_text(at, i18n::Language::Ja), "保存日時: 2026/12/11 16:25");
        assert_eq!(saved_at_text(at, i18n::Language::Ko), "저장 시각: 2026. 12. 11. 16:25");
    }

    #[test]
    fn scroll_stays_within_the_strip() {
        // 5 cards of 100 + 10 gap = 540 wide content; 300 view.
        assert_eq!(clamp_scroll(-50.0, 5, 100.0, 10.0, 300.0), 0.0);
        assert_eq!(clamp_scroll(1000.0, 5, 100.0, 10.0, 300.0), 240.0);
        assert_eq!(clamp_scroll(100.0, 5, 100.0, 10.0, 300.0), 100.0);
        assert_eq!(clamp_scroll(100.0, 2, 100.0, 10.0, 300.0), 0.0, "fits: no scroll");
    }

    #[test]
    fn clear_needs_a_second_click_soon_after_the_first() {
        assert!(!clear_confirmed(None, 5_000));
        assert!(clear_confirmed(Some(5_000), 6_000));
        assert!(!clear_confirmed(Some(5_000), 5_000 + CLEAR_CONFIRM_MS + 1));
    }

    #[test]
    fn inline_actions_follow_a_short_preview_and_cap_before_the_time() {
        let r = RectF { x: 0.0, y: 0.0, w: 500.0, h: row_h() };
        let room = hover_text_room(r);
        let short = actions_x(r, 60.0);
        assert_eq!(short, text_x(r) + 60.0 + ACTION_GAP);
        let long = actions_x(r, 5_000.0);
        assert_eq!(long, text_x(r) + room + ACTION_GAP);
        assert_eq!(long + ACTIONS_W, time_rect(r).x - 8.0);
    }

    #[test]
    fn idle_rows_use_the_space_the_action_zone_used_to_reserve() {
        let r = RectF { x: 0.0, y: 0.0, w: 500.0, h: row_h() };
        assert_eq!(idle_text_room(r, false), time_rect(r).x - 8.0 - text_x(r));
        assert_eq!(idle_text_room(r, true), pin_slot_rect(r).x - 6.0 - text_x(r));
        assert!(idle_text_room(r, false) > hover_text_room(r));
    }

    #[test]
    fn clipboard_image_deletes_accept_only_digit_png_names() {
        assert!(valid_clipboard_image_name("1.png"));
        assert!(valid_clipboard_image_name("42.png"));
        assert!(valid_clipboard_image_name("42.png.dpapi"));
        assert!(is_sealed_image_name("42.png.dpapi"));
        assert!(!is_sealed_image_name("42.png"));
        let images = Path::new("images");
        for rejected in [
            "a.png",
            "1.PNG",
            "",
            "1.png ",
            "../1.png",
            r"..\1.png",
            "/tmp/1.png",
            r"C:\1.png",
            "..",
            ".png",
            "1.png/2.png",
            "a.png.dpapi",
            "1.dpapi",
            "../1.png.dpapi",
        ] {
            assert!(!valid_clipboard_image_name(rejected), "{rejected}");
            assert!(image_path_under(images, rejected).is_none(), "{rejected}");
        }
        assert_eq!(
            image_path_under(images, "7.png"),
            Some(images.join("7.png"))
        );
    }

    #[test]
    fn a_plain_private_picture_is_sealed_on_load_and_a_public_one_is_left() {
        let images = std::env::temp_dir().join(format!("np-clip-migrate-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&images);
        std::fs::create_dir_all(&images).unwrap();
        let png = b"\x89PNG\r\n\x1a\nprivate-picture";
        std::fs::write(images.join("1.png"), png).unwrap();
        std::fs::write(images.join("2.png"), png).unwrap();
        let item = |id: u64, private: bool| ClipItem {
            id,
            kind: ClipKind::Image,
            text: None,
            files: Vec::new(),
            image_file: Some(format!("{id}.png")),
            pinned: false,
            at_ms: id as i64,
            private,
        };
        let mut store = ClipStore::new(10);
        store.items = vec![item(1, true), item(2, false)];
        assert!(migrate_private_images(&mut store, &images));
        assert_eq!(store.items[0].image_file.as_deref(), Some("1.png.dpapi"));
        assert!(!images.join("1.png").exists(), "the plain copy is gone");
        let sealed = std::fs::read(images.join("1.png.dpapi")).unwrap();
        assert!(!sealed.windows(7).any(|w| w == b"private".as_slice()));
        assert_eq!(read_image_png(&images, "1.png.dpapi").as_deref(), Some(&png[..]));
        assert_eq!(store.items[1].image_file.as_deref(), Some("2.png"));
        assert!(images.join("2.png").exists());
        assert!(!migrate_private_images(&mut store, &images), "already sealed: nothing to do");
        let _ = std::fs::remove_dir_all(&images);
    }

    #[test]
    fn a_private_picture_that_cannot_be_sealed_is_deleted_not_left_plain() {
        let images = std::env::temp_dir().join(format!("np-clip-migrate-fail-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&images);
        std::fs::create_dir_all(&images).unwrap();
        std::fs::write(images.join("1.png"), b"plain").unwrap();
        let mut store = ClipStore::new(10);
        store.items = vec![ClipItem {
            id: 1,
            kind: ClipKind::Image,
            text: None,
            files: Vec::new(),
            image_file: Some("1.png".into()),
            pinned: false,
            at_ms: 1,
            private: true,
        }];
        assert!(migrate_private_images_with(&mut store, &images, |_| None));
        assert!(store.items.is_empty());
        assert!(!images.join("1.png").exists());
        let _ = std::fs::remove_dir_all(&images);
    }

    #[test]
    #[ignore = "a picture for the README"]
    fn picture_clipboard() {
        use crate::ui::painter::shot;
        let now = now_unix_ms();
        let item = |id: u64, kind, text: &str, ago: i64, pinned| ClipItem { id, kind, text: Some(text.into()), files: Vec::new(), image_file: None, pinned, at_ms: now - ago * 60_000, private: false };
        let mut c = ClipPanel::new();
        c.store = ClipStore::new(50);
        c.store.items = vec![
            item(1, ClipKind::Text, "Bread, olive oil, tomatoes and two lemons for Friday", 1, false),
            ClipItem { text: None, image_file: Some("x".into()), ..item(2, ClipKind::Image, "", 6, false) },
            item(3, ClipKind::Link, "https://github.com/Samek86/ScrollPocket2", 14, true),
            ClipItem { text: None, files: vec!["D:\\Trip\\Plan.pdf".into()], ..item(4, ClipKind::Files, "", 50, false) },
            item(5, ClipKind::Text, "The train leaves at 9:42 from platform 3", 200, false),
        ];
        shot::tab(PanelId::Clipboard, |p, area, hits| {
            c.thumbs.insert(2, shot::landscape(p, 320, 200, 1));
            c.draw(p, area, hits);
        });
    }
}
