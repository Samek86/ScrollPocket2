//! The Capture tab: capture buttons, filter and the history of pictures.

use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::time::{Duration, Instant};

use windows::Win32::Foundation::HWND;
use windows::Win32::Graphics::Direct2D::ID2D1Bitmap1;
use windows::Win32::System::Com::{COINIT_MULTITHREADED, CoInitializeEx};
use windows::Win32::UI::WindowsAndMessaging::{SW_HIDE, SW_SHOWNOACTIVATE, ShowWindow};

use super::grab::{self, Mode};
use super::{CaptureStatus, with_store};
use crate::config::Rgba;
use crate::events::{AppEvent, EventSender};
use crate::i18n::{self, key};
use crate::layout::RectF;
use crate::panels::{Ctx, Panel, PanelId};
use crate::render::image::{decode_pixels, upload_pbgra};
use crate::ui::hit::{Action, HitRegion};
use crate::ui::painter::{
    Align, Painter, TextStyle, draw_label_button, label_button_width_for,
};
use crate::ui::tooltip::{IconTips, MeasuredTooltip, measure_label};

const GAP: f32 = 8.0;
const HEADER_H: f32 = 30.0;
const FILTER_H: f32 = 26.0;
const FOOT_H: f32 = 20.0;
const CARD_W: f32 = 156.0;
const CARD_H: f32 = 184.0;
const CARD_GAP: f32 = 8.0;
const DELETE_AGAIN: Duration = Duration::from_secs(3);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CaptureFilter {
    All,
    Active,
    Archived,
}

#[derive(Clone, Debug, PartialEq)]
pub enum CaptureAction {
    Region,
    Window,
    Fullscreen,
    OpenImage,
    ClipboardImage,
    OpenPath,
    BringAll,
    Compare,
    Refresh,
    OpenFolder,
    SetFilter(CaptureFilter),
    ToggleOnlyClipboard,
    TogglePathQuickMenu,
    Pin(String),
    Archive(String),
    Copy(String),
    Delete(String),
}

#[derive(Clone)]
struct Row {
    id: String,
    name: String,
    size: String,
    updated: String,
    status: CaptureStatus,
    pixel_w: u32,
    pixel_h: u32,
    /// Where its picture can be read from, thumbnail first. The bitmap
    /// itself lives in the panel's cache, loaded only while visible.
    thumb_path: PathBuf,
    image_path: PathBuf,
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum CaptureTip {
    OnlyClipboard,
    PathQuickMenu,
}

fn capture_tip_key(tip: CaptureTip) -> &'static str {
    match tip {
        CaptureTip::OnlyClipboard => key::CAPTURE_ONLY_CLIPBOARD,
        CaptureTip::PathQuickMenu => key::CAPTURE_PATH_QUICK_MENU,
    }
}

pub struct CapturePanel {
    loaded: bool,
    filter: CaptureFilter,
    only_clipboard: bool,
    path_quick_menu: bool,
    rows: Vec<Row>,
    /// Decoded thumbnails of cards that have been on screen; `None` is a
    /// file that could not be read. Cleared when the tab closes, so a long
    /// history costs no bitmaps while the tab is shut.
    thumbs: HashMap<String, Option<ID2D1Bitmap1>>,
    /// Cards a worker is already decoding, so redraws don't ask again.
    pending: HashSet<String>,
    /// Bumped on close/refresh; worker answers from before are dropped.
    generation: u64,
    tx: Option<EventSender>,
    total_active: usize,
    total_archived: usize,
    status: String,
    scroll: f32,
    list: RectF,
    over_list: bool,
    delete_armed: Option<(String, Instant)>,
    /// Icon buttons drawn this frame, for tooltips.
    tips: IconTips<CaptureTip>,
}

impl CapturePanel {
    pub fn new() -> Self {
        CapturePanel {
            loaded: false,
            filter: CaptureFilter::All,
            only_clipboard: false,
            path_quick_menu: false,
            rows: Vec::new(),
            thumbs: HashMap::new(),
            pending: HashSet::new(),
            generation: 0,
            tx: None,
            total_active: 0,
            total_archived: 0,
            status: String::new(),
            scroll: 0.0,
            list: RectF::default(),
            over_list: false,
            delete_armed: None,
            tips: IconTips::default(),
        }
    }

    fn reload(&mut self) {
        let (items, only_clipboard, path_quick_menu) = with_store(|store| {
            let items: Vec<super::CaptureItem> = store.items().into_iter().cloned().collect();
            (items, store.only_clipboard(), store.path_quick_menu())
        });
        self.only_clipboard = only_clipboard;
        self.path_quick_menu = path_quick_menu;
        self.total_active = items.iter().filter(|item| item.status() == CaptureStatus::Active).count();
        self.total_archived = items.len() - self.total_active;
        self.thumbs.retain(|id, _| items.iter().any(|item| item.id() == id));
        self.pending.retain(|id| items.iter().any(|item| item.id() == id));
        let mut rows = Vec::new();
        for item in items {
            if !self.matches(item.status()) {
                continue;
            }
            let id = item.id().to_string();
            let name = item.file_name();
            let name = if name.is_empty() {
                i18n::text(key::CAPTURE_UNTITLED).to_string()
            } else {
                name
            };
            let (pw, ph) = (item.pixel_width(), item.pixel_height());
            rows.push(Row {
                id: id.clone(),
                name,
                size: if pw > 0 && ph > 0 { format!("{pw} × {ph}") } else { String::new() },
                updated: item
                    .update_time()
                    .map(|t| t.format("%Y/%m/%d %H:%M").to_string())
                    .unwrap_or_default(),
                status: item.status(),
                pixel_w: pw,
                pixel_h: ph,
                thumb_path: super::item_thumbnail(&item),
                image_path: super::item_image(&item),
            });
        }
        self.rows = rows;
        self.loaded = true;
    }

    /// A visible card's bitmap, queueing its decode when it has none yet.
    fn thumb_bitmap<'a>(&'a self, row: &Row, requests: &mut Vec<(String, PathBuf, PathBuf)>) -> Option<&'a ID2D1Bitmap1> {
        match self.thumbs.get(&row.id) {
            Some(bitmap) => bitmap.as_ref(),
            None => {
                if !self.pending.contains(&row.id) {
                    requests.push((row.id.clone(), row.thumb_path.clone(), row.image_path.clone()));
                }
                None
            }
        }
    }

    /// Decodes the thumbnails of cards that just came on screen, off the UI
    /// thread: a history of hundreds must not decode (or keep) them all.
    /// One worker per batch; answers arrive as `CaptureThumb` events.
    fn request_thumbs(&mut self, requests: Vec<(String, PathBuf, PathBuf)>) {
        let Some(tx) = self.tx.clone() else { return };
        let requests: Vec<_> = requests.into_iter().filter(|(id, _, _)| !self.thumbs.contains_key(id) && !self.pending.contains(id)).collect();
        if requests.is_empty() {
            return;
        }
        let ids: Vec<String> = requests.iter().map(|(id, _, _)| id.clone()).collect();
        let generation = self.generation;
        let spawned = std::thread::Builder::new().name("capture-thumbs".into()).spawn(move || {
            unsafe {
                let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
            }
            for (id, thumb, image) in requests {
                // The stored thumbnail first; the original only when there
                // is none. `None` is sent too, so a missing file is not
                // retried on every redraw.
                let pixels = [thumb, image]
                    .into_iter()
                    .filter(|path| !path.as_os_str().is_empty())
                    .find_map(|path| std::fs::read(path).ok().and_then(|bytes| decode_pixels(&bytes, 256).ok()));
                tx.send(AppEvent::CaptureThumb { generation, id, pixels });
            }
        });
        match spawned {
            Ok(_) => self.pending.extend(ids),
            Err(e) => crate::log::debug(&format!("capture thumbnail thread failed: {e}")),
        }
    }

    fn matches(&self, status: CaptureStatus) -> bool {
        match self.filter {
            CaptureFilter::All => true,
            CaptureFilter::Active => status == CaptureStatus::Active,
            CaptureFilter::Archived => status == CaptureStatus::Archived,
        }
    }

    fn capture(&mut self, mode: Mode, ctx: &mut Ctx) {
        let only_clipboard = with_store(|store| store.only_clipboard());
        // The island must not be in the picture.
        unsafe {
            let _ = ShowWindow(ctx.hwnd, SW_HIDE);
        }
        // Let the window manager take it away before the pixels are read.
        std::thread::sleep(Duration::from_millis(160));
        let shot = match mode {
            Mode::Region => grab::select(Mode::Region),
            Mode::Window => grab::select(Mode::Window),
        };
        super::note_capture_finished();
        unsafe {
            let _ = ShowWindow(ctx.hwnd, SW_SHOWNOACTIVATE);
        }
        let Some(shot) = shot else {
            self.status = i18n::text(key::CAPTURE_FAILED).to_string();
            return;
        };
        if only_clipboard {
            self.status = if super::copy_bgra(ctx.hwnd, shot.width, shot.height, &shot.bgra) {
                i18n::text(key::CAPTURE_COPIED).to_string()
            } else {
                i18n::text(key::CAPTURE_COPY_FAILED).to_string()
            };
            return;
        }
        let kind = match mode {
            Mode::Region => "Screen",
            Mode::Window => "Window",
        };
        let place = Some(shot.rect);
        if super::add_shot(shot, kind, "", place).is_some() {
            self.status = i18n::text(key::CAPTURE_SAVED).to_string();
        } else {
            self.status = i18n::text(key::CAPTURE_FAILED).to_string();
        }
        self.reload();
    }

    fn fullscreen(&mut self, ctx: &mut Ctx) {
        let only_clipboard = with_store(|store| store.only_clipboard());
        unsafe {
            let _ = ShowWindow(ctx.hwnd, SW_HIDE);
        }
        std::thread::sleep(Duration::from_millis(160));
        let shot = grab::fullscreen();
        super::note_capture_finished();
        unsafe {
            let _ = ShowWindow(ctx.hwnd, SW_SHOWNOACTIVATE);
        }
        let Some(shot) = shot else {
            self.status = i18n::text(key::CAPTURE_FAILED).to_string();
            return;
        };
        if only_clipboard {
            self.status = if super::copy_bgra(ctx.hwnd, shot.width, shot.height, &shot.bgra) {
                i18n::text(key::CAPTURE_COPIED).to_string()
            } else {
                i18n::text(key::CAPTURE_COPY_FAILED).to_string()
            };
            return;
        }
        if super::add_shot(shot, "Screen", "", None).is_some() {
            self.status = i18n::text(key::CAPTURE_SAVED).to_string();
        } else {
            self.status = i18n::text(key::CAPTURE_FAILED).to_string();
        }
        self.reload();
    }

    fn open_image(&mut self, ctx: &mut Ctx) {
        let Some(path) = pick_image(ctx.hwnd) else {
            return;
        };
        let Ok(bytes) = std::fs::read(&path) else {
            self.status = i18n::text(key::CAPTURE_FAILED).to_string();
            return;
        };
        self.status = if super::add_image_bytes(&bytes, "File", &path).is_some() {
            i18n::text(key::CAPTURE_SAVED).to_string()
        } else {
            i18n::text(key::CAPTURE_FAILED).to_string()
        };
        self.reload();
    }

    fn clipboard_image(&mut self, ctx: &mut Ctx) {
        let Some(bytes) = crate::clipboard::watch::read_image(ctx.hwnd) else {
            self.status = i18n::text(key::CAPTURE_NO_IMAGE).to_string();
            return;
        };
        self.status = if super::add_image_bytes(&bytes, "Clipboard", "").is_some() {
            i18n::text(key::CAPTURE_SAVED).to_string()
        } else {
            i18n::text(key::CAPTURE_FAILED).to_string()
        };
        self.reload();
    }

    fn delete(&mut self, id: &str) {
        let armed = self
            .delete_armed
            .as_ref()
            .is_some_and(|(armed_id, at)| armed_id == id && at.elapsed() < DELETE_AGAIN);
        if !armed {
            self.delete_armed = Some((id.to_string(), Instant::now()));
            self.status = i18n::text(key::CAPTURE_DELETE_SURE).to_string();
            return;
        }
        self.delete_armed = None;
        if super::delete_item(id) {
            self.thumbs.remove(id);
            self.pending.remove(id);
            self.status = i18n::text(key::CAPTURE_DELETE).to_string();
        }
    }

    fn draw_header(&mut self, p: &mut Painter, area: RectF, hits: &mut Vec<HitRegion>) -> f32 {
        let short = area.h < 200.0;
        let hh = if short { 24.0 } else { HEADER_H };
        let fh = if short { 22.0 } else { FILTER_H };
        let gap = if short { 4.0 } else { 6.0 };
        let specs = [
            (key::CAPTURE_REGION, CaptureAction::Region),
            (key::CAPTURE_WINDOW, CaptureAction::Window),
            (key::CAPTURE_FULLSCREEN, CaptureAction::Fullscreen),
            (key::CAPTURE_IMAGE_FILE, CaptureAction::OpenImage),
            (key::CAPTURE_CLIPBOARD_IMAGE, CaptureAction::ClipboardImage),
            (key::CAPTURE_OPEN_PATH, CaptureAction::OpenPath),
            (key::CAPTURE_BRING_ALL, CaptureAction::BringAll),
        ];
        let mut x = area.x;
        let mut y = area.y;
        for (label, action) in specs {
            let label = i18n::text(label);
            let w = button_width(p, label, false);
            if x > area.x && x + w > area.x + area.w {
                x = area.x;
                y += hh + gap;
            }
            let rect = RectF { x, y, w, h: hh };
            draw_button(p, rect, label, false);
            hits.push(HitRegion {
                rect,
                action: Action::Capture(action),
                drag: false,
            });
            x += w + gap;
        }

        let filter_y = y + hh + gap;
        let mut x = area.x;
        for (filter, label) in [
            (CaptureFilter::All, key::CAPTURE_FILTER_ALL),
            (CaptureFilter::Active, key::CAPTURE_FILTER_ACTIVE),
            (CaptureFilter::Archived, key::CAPTURE_FILTER_ARCHIVED),
        ] {
            let label = i18n::text(label);
            let w = button_width(p, label, self.filter == filter);
            let rect = RectF {
                x,
                y: filter_y,
                w,
                h: fh,
            };
            draw_button(p, rect, label, self.filter == filter);
            hits.push(HitRegion {
                rect,
                action: Action::Capture(CaptureAction::SetFilter(filter)),
                drag: false,
            });
            x += w + gap;
        }
        let only = RectF {
            x: x + 6.0,
            y: filter_y,
            w: if short { 26.0 } else { 230.0 },
            h: fh,
        };
        draw_checkbox(
            p,
            only,
            self.only_clipboard,
            if short {
                ""
            } else {
                i18n::text(key::CAPTURE_ONLY_CLIPBOARD)
            },
        );
        hits.push(HitRegion {
            rect: only,
            action: Action::Capture(CaptureAction::ToggleOnlyClipboard),
            drag: false,
        });
        if short {
            self.tips.push(only, CaptureTip::OnlyClipboard);
        }
        let path_menu = RectF {
            x: only.x + only.w + 6.0,
            y: filter_y,
            w: if short { 26.0 } else { 180.0 },
            h: fh,
        };
        draw_checkbox(
            p,
            path_menu,
            self.path_quick_menu,
            if short {
                ""
            } else {
                i18n::text(key::CAPTURE_PATH_QUICK_MENU)
            },
        );
        hits.push(HitRegion {
            rect: path_menu,
            action: Action::Capture(CaptureAction::TogglePathQuickMenu),
            drag: false,
        });
        if short {
            self.tips.push(path_menu, CaptureTip::PathQuickMenu);
        }
        let actions = vec![
            (key::CAPTURE_OPEN_FOLDER, CaptureAction::OpenFolder),
            (key::CAPTURE_COMPARE, CaptureAction::Compare),
            (key::CAPTURE_REFRESH, CaptureAction::Refresh),
        ];
        let widths: Vec<f32> = actions
            .iter()
            .map(|(label, _)| button_width(p, i18n::text(*label), false))
            .collect();
        let right_w = widths.iter().sum::<f32>() + 2.0 * 6.0;
        let wrapped = path_menu.x + path_menu.w + 6.0 + right_w > area.x + area.w;
        let (mut right, right_y) = if wrapped {
            (area.x + area.w, filter_y + fh + 4.0)
        } else {
            (area.x + area.w, filter_y)
        };
        for ((label, action), w) in actions.into_iter().zip(widths) {
            right -= w;
            let rect = RectF {
                x: right,
                y: right_y,
                w,
                h: fh,
            };
            draw_button(p, rect, i18n::text(label), false);
            hits.push(HitRegion {
                rect,
                action: Action::Capture(action),
                drag: false,
            });
            right -= 6.0;
        }
        if wrapped {
            right_y + fh
        } else {
            filter_y + fh
        }
    }

    fn draw_list_compact(&mut self, p: &mut Painter, area: RectF, hits: &mut Vec<HitRegion>) {
        self.list = area;
        let theme = p.theme.clone();
        if self.rows.is_empty() {
            let message = if self.loaded && self.filter == CaptureFilter::All {
                key::CAPTURE_EMPTY
            } else {
                key::CAPTURE_NO_MATCH
            };
            p.text(
                i18n::text(message),
                RectF { h: 20.0, ..area },
                &TextStyle {
                    size: 12.0,
                    color: theme.subtext,
                    ..TextStyle::default()
                },
            );
            return;
        }
        let row_h = 44.0;
        let gap = 4.0;
        let total = self.rows.len() as f32 * (row_h + gap) - gap;
        self.scroll = self
            .scroll
            .clamp(0.0, (total - area.h).max(0.0));
        let mut requests = Vec::new();
        p.push_clip(area);
        for (index, row) in self.rows.iter().enumerate() {
            let y = area.y + index as f32 * (row_h + gap) - self.scroll;
            if y + row_h <= area.y || y >= area.y + area.h {
                continue;
            }
            let card = RectF {
                x: area.x,
                y,
                w: area.w,
                h: row_h,
            };
            p.round_rect(card, 8.0, faint(theme.text, 0x10));
            let thumb = RectF {
                x: card.x + 4.0,
                y: card.y + 4.0,
                w: 36.0,
                h: 36.0,
            };
            p.round_rect(thumb, 5.0, Rgba(0, 0, 0, 0x66));
            if let Some(bitmap) = self.thumb_bitmap(row, &mut requests) {
                p.scaled_image(bitmap, fit_rect(thumb, row.pixel_w, row.pixel_h));
            }
            let labels = [
                (
                    if row.status == CaptureStatus::Active {
                        key::CAPTURE_PIN
                    } else {
                        key::CAPTURE_SHOW
                    },
                    CaptureAction::Pin(row.id.clone()),
                ),
                (key::CAPTURE_COPY, CaptureAction::Copy(row.id.clone())),
                (key::CAPTURE_ARCHIVE, CaptureAction::Archive(row.id.clone())),
                (key::CAPTURE_DELETE, CaptureAction::Delete(row.id.clone())),
            ];
            let widths: Vec<f32> = labels
                .iter()
                .map(|(label, _)| button_width(p, i18n::text(*label), false))
                .collect();
            let buttons_w = widths.iter().sum::<f32>() + 3.0 * 4.0;
            p.text(
                &row.name,
                RectF {
                    x: thumb.x + thumb.w + 8.0,
                    y: card.y + 4.0,
                    w: (card.w - thumb.w - buttons_w - 24.0).max(0.0),
                    h: 16.0,
                },
                &TextStyle {
                    size: 11.0,
                    color: theme.text,
                    ellipsis: true,
                    ..TextStyle::default()
                },
            );
            p.text(
                &format!("{}  {}", row.updated, row.size),
                RectF {
                    x: thumb.x + thumb.w + 8.0,
                    y: card.y + 22.0,
                    w: (card.w - thumb.w - buttons_w - 24.0).max(0.0),
                    h: 14.0,
                },
                &TextStyle {
                    size: 9.5,
                    color: theme.subtext,
                    ellipsis: true,
                    ..TextStyle::default()
                },
            );
            let mut x = card.x + card.w - buttons_w;
            for ((label, action), w) in labels.into_iter().zip(widths) {
                let rect = RectF {
                    x,
                    y: card.y + 11.0,
                    w,
                    h: 22.0,
                };
                draw_button(p, rect, i18n::text(label), false);
                if let Some(visible) = clip_rect(rect, area) {
                    hits.push(HitRegion {
                        rect: visible,
                        action: Action::Capture(action),
                        drag: false,
                    });
                }
                x += w + 4.0;
            }
        }
        p.pop_clip();
        self.request_thumbs(requests);
    }

    fn draw_list(&mut self, p: &mut Painter, area: RectF, hits: &mut Vec<HitRegion>) {
        self.list = area;
        if area.h < 150.0 {
            self.draw_list_compact(p, area, hits);
            return;
        }
        let theme = p.theme.clone();
        if self.rows.is_empty() {
            let message = if self.loaded && self.filter == CaptureFilter::All {
                key::CAPTURE_EMPTY
            } else {
                key::CAPTURE_NO_MATCH
            };
            p.text(
                i18n::text(message),
                RectF { h: 20.0, ..area },
                &TextStyle { size: 12.0, color: theme.subtext, ..TextStyle::default() },
            );
            return;
        }
        let cols = (((area.w + CARD_GAP) / (CARD_W + CARD_GAP)).floor() as usize).max(1);
        let rows = self.rows.len().div_ceil(cols);
        let all_h = rows as f32 * (CARD_H + CARD_GAP) - CARD_GAP;
        self.scroll = self.scroll.clamp(0.0, (all_h - area.h).max(0.0));
        let mut requests = Vec::new();
        p.push_clip(area);
        for (index, row) in self.rows.iter().enumerate() {
            let col = index % cols;
            let line = index / cols;
            let card = RectF {
                x: area.x + col as f32 * (CARD_W + CARD_GAP),
                y: area.y + line as f32 * (CARD_H + CARD_GAP) - self.scroll,
                w: CARD_W,
                h: CARD_H,
            };
            if card.y + card.h <= area.y || card.y >= area.y + area.h {
                continue;
            }
            p.round_rect(card, 10.0, faint(theme.text, 0x10));
            let thumb = RectF { x: card.x + 8.0, y: card.y + 8.0, w: card.w - 16.0, h: 92.0 };
            p.round_rect(thumb, 6.0, Rgba(0, 0, 0, 0x66));
            if let Some(bitmap) = self.thumb_bitmap(row, &mut requests) {
                p.scaled_image(bitmap, fit_rect(thumb, row.pixel_w, row.pixel_h));
            }
            p.text(
                &row.name,
                RectF { x: card.x + 8.0, y: thumb.y + thumb.h + 5.0, w: card.w - 16.0, h: 16.0 },
                &TextStyle { size: 11.0, color: theme.text, ..TextStyle::default() },
            );
            p.text(
                &format!("{}  {}", row.updated, row.size),
                RectF { x: card.x + 8.0, y: thumb.y + thumb.h + 23.0, w: card.w - 16.0, h: 15.0 },
                &TextStyle { size: 9.5, color: theme.subtext, ..TextStyle::default() },
            );
            let status = match row.status {
                CaptureStatus::Active => key::CAPTURE_ACTIVE,
                CaptureStatus::Archived => key::CAPTURE_ARCHIVED,
            };
            p.text(
                i18n::text(status),
                RectF { x: card.x + 8.0, y: card.y + card.h - 48.0, w: card.w - 16.0, h: 14.0 },
                &TextStyle {
                    size: 9.5,
                    color: if row.status == CaptureStatus::Active { theme.accent } else { theme.subtext },
                    ..TextStyle::default()
                },
            );
            let labels = [
                (
                    if row.status == CaptureStatus::Active { key::CAPTURE_PIN } else { key::CAPTURE_SHOW },
                    CaptureAction::Pin(row.id.clone()),
                ),
                (key::CAPTURE_COPY, CaptureAction::Copy(row.id.clone())),
                (key::CAPTURE_ARCHIVE, CaptureAction::Archive(row.id.clone())),
                (key::CAPTURE_DELETE, CaptureAction::Delete(row.id.clone())),
            ];
            let bw = (card.w - 16.0 - 3.0 * 4.0) / 4.0;
            for (i, (label, action)) in labels.into_iter().enumerate() {
                let rect = RectF {
                    x: card.x + 8.0 + i as f32 * (bw + 4.0),
                    y: card.y + card.h - 30.0,
                    w: bw,
                    h: 22.0,
                };
                draw_button(p, rect, i18n::text(label), false);
                if let Some(visible) = clip_rect(rect, area) {
                    hits.push(HitRegion { rect: visible, action: Action::Capture(action), drag: false });
                }
            }
            if let Some(visible) = clip_rect(thumb, area) {
                hits.push(HitRegion {
                    rect: visible,
                    action: Action::Capture(CaptureAction::Pin(row.id.clone())),
                    drag: false,
                });
            }
        }
        p.pop_clip();
        self.request_thumbs(requests);
    }
}

fn fit_rect(outer: RectF, width: u32, height: u32) -> RectF {
    if width == 0 || height == 0 {
        return outer;
    }
    let scale = (outer.w / width as f32).min(outer.h / height as f32);
    let (w, h) = (width as f32 * scale, height as f32 * scale);
    RectF { x: outer.x + (outer.w - w) / 2.0, y: outer.y + (outer.h - h) / 2.0, w, h }
}

fn button_style(active: bool) -> TextStyle {
    TextStyle {
        size: 11.0,
        weight: if active { 600 } else { 500 },
        align: Align::Center,
        ..TextStyle::default()
    }
}

fn button_width(p: &Painter, label: &str, active: bool) -> f32 {
    label_button_width_for(p, label, &button_style(active), 8.0, false)
}

fn draw_button(p: &mut Painter, rect: RectF, label: &str, active: bool) {
    let theme = p.theme.clone();
    let bg = if active { faint(theme.accent, 0x33) } else { faint(theme.text, 0x12) };
    p.round_rect(rect, rect.h / 2.0, bg);
    let mut style = button_style(active);
    style.color = if active { theme.accent } else { theme.text };
    draw_label_button(p, rect, label, &style);
}

fn draw_checkbox(p: &mut Painter, rect: RectF, on: bool, label: &str) {
    let theme = p.theme.clone();
    let box_rect = RectF { x: rect.x, y: rect.y + (rect.h - 16.0) / 2.0, w: 16.0, h: 16.0 };
    p.round_rect(box_rect, 3.0, if on { faint(theme.accent, 0x55) } else { faint(theme.text, 0x12) });
    if on {
        p.icon('\u{E73E}', box_rect, 10.0, theme.accent);
    }
    p.text(
        label,
        RectF { x: box_rect.x + 22.0, y: rect.y, w: rect.w - 22.0, h: rect.h },
        &TextStyle { size: 11.0, color: theme.subtext, ..TextStyle::default() },
    );
}

fn faint(c: Rgba, a: u8) -> Rgba {
    Rgba(c.0, c.1, c.2, a)
}

fn clip_rect(r: RectF, clip: RectF) -> Option<RectF> {
    let left = r.x.max(clip.x);
    let right = (r.x + r.w).min(clip.x + clip.w);
    let top = r.y.max(clip.y);
    let bottom = (r.y + r.h).min(clip.y + clip.h);
    (right > left && bottom > top).then_some(RectF { x: left, y: top, w: right - left, h: bottom - top })
}

pub(crate) fn pick_image(hwnd: HWND) -> Option<String> {
    use windows::Win32::System::Com::{CLSCTX_INPROC_SERVER, CoCreateInstance, CoTaskMemFree};
    use windows::Win32::UI::Shell::Common::COMDLG_FILTERSPEC;
    use windows::Win32::UI::Shell::{
        FOS_FILEMUSTEXIST, FOS_FORCEFILESYSTEM, FOS_PATHMUSTEXIST, FileOpenDialog, IFileOpenDialog,
        SIGDN_FILESYSPATH,
    };
    use windows::core::{HSTRING, PCWSTR, w};
    unsafe {
        let dialog: IFileOpenDialog = CoCreateInstance(&FileOpenDialog, None, CLSCTX_INPROC_SERVER).ok()?;
        dialog
            .SetOptions(dialog.GetOptions().ok()? | FOS_FILEMUSTEXIST | FOS_PATHMUSTEXIST | FOS_FORCEFILESYSTEM)
            .ok()?;
        let pattern = HSTRING::from("*.png;*.jpg;*.jpeg;*.bmp;*.gif");
        dialog
            .SetFileTypes(&[COMDLG_FILTERSPEC { pszName: w!("Images"), pszSpec: PCWSTR(pattern.as_ptr()) }])
            .ok()?;
        dialog.Show(Some(hwnd)).ok()?;
        let item = dialog.GetResult().ok()?;
        let path = item.GetDisplayName(SIGDN_FILESYSPATH).ok()?;
        let text = path.to_string().unwrap_or_default();
        CoTaskMemFree(Some(path.0 as *const _));
        (!text.is_empty()).then_some(text)
    }
}

impl Panel for CapturePanel {
    fn id(&self) -> PanelId {
        PanelId::Capture
    }

    fn on_open(&mut self, ctx: &mut Ctx) {
        self.tx = Some(ctx.tx.clone());
        if !self.loaded {
            self.reload();
        }
    }

    fn on_close(&mut self, _ctx: &mut Ctx) {
        self.delete_armed = None;
        // Bitmaps are re-decoded for the visible cards on the next open;
        // keeping them would hold the whole history in GPU memory.
        self.thumbs.clear();
        self.pending.clear();
        self.generation = self.generation.wrapping_add(1);
    }

    fn draw(&mut self, p: &mut Painter, area: RectF, hits: &mut Vec<HitRegion>) {
        self.tips.clear();
        self.delete_armed = self
            .delete_armed
            .take()
            .filter(|(_, at)| at.elapsed() < DELETE_AGAIN);
        let header_bottom = self.draw_header(p, area, hits);
        let top = header_bottom + 8.0;
        let short = area.h < 200.0;
        let footer_h = if short { 0.0 } else { FOOT_H };
        let list = RectF {
            x: area.x,
            y: top,
            w: area.w,
            h: (area.y + area.h - top - footer_h).max(0.0),
        };
        self.draw_list(p, list, hits);
        if !short {
            let theme = p.theme.clone();
            let active = self.total_active;
            let archived = self.total_archived;
            let status = if self.status.is_empty() {
                format!(
                    "{} {} / {} {} / {} {}",
                    i18n::text(key::CAPTURE_FILTER_ACTIVE),
                    active,
                    i18n::text(key::CAPTURE_FILTER_ARCHIVED),
                    archived,
                    i18n::text(key::CAPTURE_FILTER_ALL),
                    self.rows.len()
                )
            } else {
                self.status.clone()
            };
            p.text(
                &status,
                RectF {
                    x: area.x,
                    y: area.y + area.h - FOOT_H,
                    w: area.w,
                    h: FOOT_H,
                },
                &TextStyle {
                    size: 10.5,
                    color: theme.subtext,
                    ..TextStyle::default()
                },
            );
        }
    }

    fn on_action(&mut self, action: &Action, ctx: &mut Ctx) -> bool {
        let Action::Capture(action) = action else {
            return false;
        };
        match action {
            CaptureAction::Region => self.capture(Mode::Region, ctx),
            CaptureAction::Window => self.capture(Mode::Window, ctx),
            CaptureAction::Fullscreen => self.fullscreen(ctx),
            CaptureAction::OpenImage => self.open_image(ctx),
            CaptureAction::ClipboardImage => self.clipboard_image(ctx),
            CaptureAction::OpenPath => {
                self.status = if super::open_clipboard_path(ctx.hwnd) {
                    i18n::text(key::CAPTURE_PATH_OPENED).to_string()
                } else {
                    i18n::text(key::CAPTURE_PATH_FAILED).to_string()
                };
            }
            CaptureAction::BringAll => super::bring_all(),
            CaptureAction::Compare => {
                if super::compare() {
                    ctx.tx.send(AppEvent::CloseIsland);
                } else {
                    self.status = i18n::text(key::CAPTURE_COMPARE_NEED_TWO).to_string();
                }
            }
            CaptureAction::Refresh => {
                self.thumbs.clear();
                self.pending.clear();
                self.generation = self.generation.wrapping_add(1);
                self.reload();
            }
            CaptureAction::OpenFolder => super::open_capture_folder(),
            CaptureAction::SetFilter(filter) => {
                self.filter = *filter;
                self.scroll = 0.0;
                self.reload();
            }
            CaptureAction::ToggleOnlyClipboard => {
                self.only_clipboard = !self.only_clipboard;
                with_store(|store| {
                    store.set_only_clipboard(self.only_clipboard);
                    let _ = store.save();
                });
            }
            CaptureAction::TogglePathQuickMenu => {
                self.path_quick_menu = !self.path_quick_menu;
                with_store(|store| {
                    store.set_path_quick_menu(self.path_quick_menu);
                    let _ = store.save();
                });
            }
            CaptureAction::Pin(id) => {
                if super::pin(id) {
                    ctx.tx.send(AppEvent::CloseIsland);
                }
            }
            CaptureAction::Archive(id) => {
                super::archive(id);
                self.reload();
            }
            CaptureAction::Copy(id) => {
                self.status = if super::copy_item(ctx.hwnd, id) {
                    i18n::text(key::CAPTURE_COPIED).to_string()
                } else {
                    i18n::text(key::CAPTURE_COPY_FAILED).to_string()
                };
            }
            CaptureAction::Delete(id) => {
                self.delete(id);
                self.reload();
            }
        }
        true
    }

    fn on_event(&mut self, event: &AppEvent, ctx: &mut Ctx) -> bool {
        match event {
            AppEvent::CaptureChanged => {
                self.tx = Some(ctx.tx.clone());
                self.reload();
                true
            }
            AppEvent::CaptureThumb { generation, id, pixels } => {
                if *generation != self.generation {
                    return false;
                }
                self.pending.remove(id);
                if !self.rows.iter().any(|row| row.id == *id) {
                    return false;
                }
                let bitmap = pixels.as_ref().and_then(|(w, h, px)| upload_pbgra(ctx.dev, *w, *h, px).ok());
                self.thumbs.insert(id.clone(), bitmap);
                true
            }
            _ => false,
        }
    }

    fn on_hover(&mut self, x: f32, y: f32, _ctx: &mut Ctx) -> bool {
        self.over_list = self.list.contains(x, y);
        self.tips.hover(x, y)
    }

    fn hover_tooltip(&self, p: &Painter, max_w: f32) -> Option<MeasuredTooltip> {
        measure_label(p, i18n::text(capture_tip_key(self.tips.current()?)), max_w)
    }

    fn on_leave(&mut self) -> bool {
        self.tips.leave()
    }

    fn on_wheel(&mut self, delta: i32) -> bool {
        if !self.over_list {
            return false;
        }
        self.scroll -= delta as f32 / 120.0 * (CARD_H + CARD_GAP);
        true
    }

    fn tick_ms(&self) -> Option<u32> {
        self.delete_armed.is_some().then_some(100)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_icon_tooltip_is_a_translated_phrase() {
        for tip in [CaptureTip::OnlyClipboard, CaptureTip::PathQuickMenu] {
            let key = capture_tip_key(tip);
            assert!(!key.is_empty());
            for language in [i18n::Language::Ja, i18n::Language::En, i18n::Language::Ko] {
                let shown = i18n::text_in(language, key);
                assert!(!shown.is_empty());
                assert_ne!(shown, key);
            }
        }
    }

    #[test]
    fn fitting_keeps_the_shape_inside_the_thumbnail() {
        let outer = RectF { x: 0.0, y: 0.0, w: 140.0, h: 92.0 };
        let wide = fit_rect(outer, 1920, 1080);
        assert!((wide.w - 140.0).abs() < 0.01);
        assert!(wide.h <= 92.0);
        let tall = fit_rect(outer, 100, 1000);
        assert!((tall.h - 92.0).abs() < 0.01);
        assert!(tall.w <= 140.0);
    }

    #[test]
    fn clipping_only_keeps_the_visible_part() {
        let clip = RectF { x: 0.0, y: 0.0, w: 100.0, h: 100.0 };
        let inside = RectF { x: 20.0, y: 20.0, w: 10.0, h: 10.0 };
        assert_eq!(clip_rect(inside, clip), Some(inside));
        let half = RectF { x: 95.0, y: 20.0, w: 10.0, h: 10.0 };
        assert_eq!(clip_rect(half, clip), Some(RectF { x: 95.0, y: 20.0, w: 5.0, h: 10.0 }));
        assert!(clip_rect(RectF { x: 200.0, ..inside }, clip).is_none());
    }
}