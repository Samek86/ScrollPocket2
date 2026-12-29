//! The File shelf tab: what is on it, and where to drop while files are
//! dragged over the island.

use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::time::Duration;

use windows::Win32::Graphics::Direct2D::ID2D1Bitmap1;
use windows::Win32::System::Ole::{DROPEFFECT_COPY, DROPEFFECT_MOVE, DROPEFFECT_NONE};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetKeyState, ReleaseCapture, VIRTUAL_KEY, VK_A, VK_C, VK_CONTROL, VK_DELETE, VK_ESCAPE,
    VK_RETURN, VK_SHIFT,
};

use super::{
    Item, News, Notice, Selection, Shelf, add, all_selection, click_selection, context_menu, look, open, same,
    selected_label_in, show_in_folder, status_line_in, without_moved,
};
use crate::clipboard::dragout::{self, DragPayload};
use crate::clipboard::watch::{self, Payload};
use crate::config::{Rgba, data_dir};
use crate::events::{AppEvent, EventSender};
use crate::i18n::{self, key};
use crate::layout::RectF;
use crate::panels::{Ctx, Panel, PanelId};
use crate::render::image::upload_pbgra;
use crate::tools::panel::fitted;
use crate::ui::hit::{Action, HitRegion};
use crate::ui::painter::{
    Align, Painter, TextStyle, draw_icon_label_button, draw_label_button,
    label_button_width_for,
};
use crate::ui::reorder::{self, ReorderDrag};
use crate::ui::tooltip::{IconTips, MeasuredTooltip, measure_label};
use crate::{kept, log, tools};

const HEAD: f32 = 26.0;
const PICK_H: f32 = 28.0;
const STATUS_H: f32 = 22.0;
const TILE_H: f32 = 81.0;
/// Tiles are at least this wide; they share what is left.
const TILE_MIN: f32 = 80.0;
const GAP: f32 = 6.0;
const PICTURE: f32 = 44.0;
const SWITCH_W: f32 = 112.0;
const RADIUS: f32 = 14.0;
/// The × on a tile is drawn small; it is pressed in a bigger square.
const REMOVE_HIT: f32 = 28.0;

/// Where a tile's × can be pressed: the top-right corner, bigger than drawn.
fn remove_hit_rect(tile: RectF, compact: bool) -> RectF {
    if compact {
        RectF { x: tile.x + tile.w - REMOVE_HIT - 1.0, y: tile.y + (tile.h - REMOVE_HIT) / 2.0, w: REMOVE_HIT, h: REMOVE_HIT }
    } else {
        RectF { x: tile.x + tile.w - REMOVE_HIT, y: tile.y, w: REMOVE_HIT, h: REMOVE_HIT }
    }
}

/// How much of the width the shelf has while files that can be converted are
/// over the island.
const KEEP_PART: f32 = 0.6;
/// Explorer moves files after the drop.
const MOVED_AFTER: Duration = Duration::from_millis(1500);

const GLYPH_SHELF: char = '\u{E7B8}';
const GLYPH_CONVERT: char = '\u{E90F}';
const GLYPH_FILE: char = '\u{E7C3}';
const GLYPH_REMOVE: char = '\u{E711}';
const GLYPH_ALL: char = '\u{E7C2}';

const MENU_OPEN: u32 = 1;
const MENU_FOLDER: u32 = 2;
const MENU_COPY_FILE: u32 = 3;
const MENU_COPY_PATH: u32 = 4;
const MENU_REMOVE: u32 = 5;

#[derive(Clone, Debug, PartialEq)]
pub enum ShelfAction {
    /// A click selects it; without Ctrl/Shift it is shown in its folder.
    /// Held and moved, it is dragged out.
    Show(String),
    Drag(String),
    Remove(String),
    /// Held and moved, all of them are dragged out.
    All,
    DragAll,
    /// Held and moved, the selected ones are dragged out.
    Selected,
    DragSelected,
    OpenSelected,
    CopySelected,
    RemoveSelected,
    RemoveMissing,
    /// Move what is dragged out, or copy it.
    Moves(bool),
    Clear,
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum ShelfTip {
    Remove,
}

fn shelf_tip_key(tip: ShelfTip) -> &'static str {
    match tip {
        ShelfTip::Remove => key::SHELF_REMOVE,
    }
}

#[derive(Default)]
pub struct ShelfPanel {
    items: Vec<Item>,
    moves: bool,
    /// Where they are kept, once read.
    file: Option<PathBuf>,
    pictures: HashMap<String, ID2D1Bitmap1>,
    sizes: HashMap<String, u64>,
    gone: HashSet<String>,
    selection: Selection,
    /// Files are over the island (and can be converted).
    dragged: Option<bool>,
    /// Where the pointer is, and the tab as drawn last.
    at: (f32, f32),
    area: RectF,
    /// The visible item rectangles, for the context menu.
    tiles: Vec<(String, RectF)>,
    scroll: f32,
    note: Option<Notice>,
    menu_open: bool,
    /// Visible tiles by their index into `items`, for reordering.
    tile_rects: Vec<(usize, RectF)>,
    /// The visible × squares, by path: a press there removes, never shows.
    remove_rects: Vec<(String, RectF)>,
    /// A press that started on a ×, by path.
    remove_press: Option<String>,
    tile_area: RectF,
    reorder_drag: Option<ReorderDrag>,
    tx: Option<EventSender>,
    tips: IconTips<ShelfTip>,
}

fn held(key: VIRTUAL_KEY) -> bool {
    unsafe { GetKeyState(i32::from(key.0)) < 0 }
}

fn faint(c: Rgba, a: u8) -> Rgba {
    Rgba(c.0, c.1, c.2, a)
}

/// Where to drop to keep files, and to convert them.
fn zones(area: RectF, convert: bool) -> (RectF, Option<RectF>) {
    if !convert {
        return (area, None);
    }
    let w = (area.w - GAP) * KEEP_PART;
    (RectF { w, ..area }, Some(RectF { x: area.x + w + GAP, w: area.w - w - GAP, ..area }))
}

/// A glyph, a title and a line below it, in the middle of `r`.
fn sign(p: &mut Painter, r: RectF, glyph: char, color: Rgba, title: &str, detail: &str) {
    let theme = p.theme.clone();
    let mid = r.y + r.h / 2.0;
    p.icon(glyph, RectF { y: mid - 45.0, h: 33.0, ..r }, 27.0, color);
    let st = TextStyle { size: 14.0, weight: 600, color: theme.text, align: Align::Center, ..TextStyle::default() };
    p.text(title, RectF { y: mid - 4.0, h: 20.0, ..r }, &st);
    p.text(detail, RectF { y: mid + 17.0, h: 18.0, ..r }, &TextStyle { size: 12.0, weight: 400, color: theme.subtext, ..st });
}

impl ShelfPanel {
    pub fn new() -> Self {
        Self::default()
    }

    fn load(&mut self, file: PathBuf) {
        if self.file.is_none() {
            Shelf { items: self.items, moves: self.moves } = kept::load(&file);
            self.file = Some(file);
        }
    }

    fn set(&mut self, items: Vec<Item>) {
        if items == self.items {
            return;
        }
        self.items = items;
        self.pictures.retain(|p, _| self.items.iter().any(|i| i.path == *p));
        self.sizes.retain(|p, _| self.items.iter().any(|i| i.path == *p));
        self.gone.retain(|p| self.items.iter().any(|i| same(&i.path, p)));
        self.selection.paths.retain(|p| self.items.iter().any(|i| same(&i.path, p)));
        if self.selection.anchor.as_ref().is_some_and(|p| !self.selection.paths.contains(p)) {
            self.selection.anchor = None;
        }
        self.save();
    }

    fn save(&self) {
        let Some(file) = &self.file else { return };
        if let Err(e) = kept::save(file, &Shelf { items: self.items.clone(), moves: self.moves }) {
            log::debug(&format!("keeping the shelf failed: {e}"));
        }
    }

    fn look(&self, wait: Duration, tx: &EventSender) {
        if self.items.is_empty() {
            return;
        }
        let all: Vec<String> = self.items.iter().map(|i| i.path.clone()).collect();
        let bare = all.iter().filter(|p| !self.pictures.contains_key(*p)).cloned().collect();
        look(all, bare, wait, tx.clone());
    }

    fn paths(&self) -> Vec<String> {
        self.items.iter().map(|i| i.path.clone()).collect()
    }

    /// Selected paths in shelf order, so dragging and copying are stable.
    fn selected_paths(&self) -> Vec<String> {
        self.items.iter().filter(|i| self.selection.contains(&i.path)).map(|i| i.path.clone()).collect()
    }

    fn missing_count(&self) -> usize {
        self.items.iter().filter(|i| self.gone.contains(&i.path)).count()
    }

    fn total_size(&self) -> u64 {
        self.items.iter().fold(0u64, |sum, i| sum.saturating_add(self.sizes.get(&i.path).copied().unwrap_or(0)))
    }

    /// The pointer is where files are converted, not kept.
    fn for_tools(&self, convert: bool) -> bool {
        zones(self.area, convert).1.is_some_and(|z| z.contains(self.at.0, self.at.1))
    }

    fn take(&mut self, files: &[String]) {
        let added = add(&self.items, files);
        self.note = Some(if added.full && added.added == 0 && added.duplicates == 0 {
            Notice::Full
        } else {
            Notice::Dropped { added: added.added, duplicates: added.duplicates, full: added.full }
        });
        self.gone.retain(|g| !files.iter().any(|f| same(f, g)));
        self.set(added.items);
    }

    fn open_paths(&mut self, paths: &[String]) {
        if paths.is_empty() {
            return;
        }
        let (mut opened, mut missing, mut failed) = (0, 0, 0);
        for path in paths {
            if self.gone.contains(path) {
                missing += 1;
            } else if open(path) {
                opened += 1;
            } else {
                failed += 1;
                log::debug(&format!("opening a shelf item failed: {path}"));
            }
        }
        self.note = Some(match (opened, missing, failed) {
            (0, 0, _) => Notice::OpenFailed,
            _ => Notice::Opened { opened, missing, failed },
        });
    }

    fn remove_paths(&mut self, paths: &[String]) -> usize {
        if paths.is_empty() {
            return 0;
        }
        let before = self.items.len();
        let items = self.items.iter().filter(|i| !paths.iter().any(|p| same(p, &i.path))).cloned().collect();
        self.selection.paths.retain(|p| !paths.iter().any(|gone| same(gone, p)));
        if self.selection.anchor.as_ref().is_some_and(|p| paths.iter().any(|gone| same(gone, p))) {
            self.selection.anchor = None;
        }
        self.set(items);
        before - self.items.len()
    }

    fn remove_selected(&mut self) {
        let paths = self.selected_paths();
        let removed = self.remove_paths(&paths);
        if removed > 0 {
            self.note = Some(Notice::Removed(removed));
        }
    }

    fn remove_missing(&mut self) {
        let missing: Vec<String> = self.items.iter().filter(|i| self.gone.contains(&i.path)).map(|i| i.path.clone()).collect();
        let removed = self.remove_paths(&missing);
        if removed > 0 {
            self.note = Some(Notice::RemovedMissing(removed));
        }
    }

    fn copy_files(&mut self, paths: &[String], ctx: &Ctx) {
        if paths.is_empty() {
            return;
        }
        let missing = paths.iter().filter(|p| self.gone.contains(*p)).count();
        let files: Vec<String> = paths.iter().filter(|p| !self.gone.contains(*p)).cloned().collect();
        if files.is_empty() {
            self.note = Some(Notice::Missing(missing));
            return;
        }
        self.note = Some(match watch::write(ctx.hwnd, Payload::Files(&files)) {
            Ok(()) => Notice::Copied { files: files.len(), missing },
            Err(e) => {
                log::debug(&format!("copying shelf files failed: {e}"));
                Notice::CopyFailed
            }
        });
    }

    fn copy_path(&mut self, path: &str, ctx: &Ctx) {
        self.note = Some(match watch::write(ctx.hwnd, Payload::Text(path)) {
            Ok(()) => Notice::CopiedPath,
            Err(e) => {
                log::debug(&format!("copying a shelf path failed: {e}"));
                Notice::CopyFailed
            }
        });
    }

    /// Drags files out. Copied ones stay for the next place; moved ones leave
    /// the shelf when the drop target reports a move.
    fn drag(&mut self, files: Vec<String>, tx: &EventSender) {
        let files: Vec<String> = files
            .into_iter()
            .filter(|f| !self.gone.iter().any(|gone| same(gone, f)))
            .collect();
        if files.is_empty() {
            self.note = Some(Notice::NothingToDrag);
            return;
        }
        self.note = None;
        let ours = |i: &Item| files.iter().any(|f| same(f, &i.path));
        match dragout::drag(DragPayload::Files(&files), if self.moves { dragout::MOVE } else { DROPEFFECT_COPY }) {
            // Also when Explorer moves them itself: then they are gone soon.
            Ok(Some(DROPEFFECT_NONE)) => {
                let items = self.items.iter().map(|i| Item { out: i.out || ours(i), ..i.clone() }).collect();
                self.set(items);
                self.look(MOVED_AFTER, tx);
            }
            Ok(Some(effect)) if effect.0 & DROPEFFECT_MOVE.0 != 0 => {
                let before = self.items.len();
                let items = self.items.iter().filter(|i| !ours(i)).cloned().collect();
                self.set(items);
                let moved = before - self.items.len();
                if moved > 0 {
                    self.note = Some(Notice::Moved(moved));
                }
            }
            Ok(_) => {}
            Err(e) => log::debug(&format!("drag out of the shelf failed: {e}")),
        }
    }

    fn draw_zones(&self, p: &mut Painter, area: RectF, convert: bool) {
        let theme = p.theme.clone();
        let (keep, to_tools) = zones(area, convert);
        let for_tools = self.for_tools(convert);
        let mut zone = |r: RectF, glyph, title: &str, detail: &str, on: bool| {
            p.round_rect(r, RADIUS, if on { faint(theme.accent, 0x3A) } else { faint(theme.text, 0x12) });
            sign(p, r, glyph, if on { theme.accent } else { theme.subtext }, title, detail);
        };
        zone(
            keep,
            GLYPH_SHELF,
            i18n::text(key::SHELF_KEEP_TITLE),
            i18n::text(key::SHELF_KEEP_DETAIL),
            !for_tools,
        );
        if let Some(r) = to_tools {
            zone(
                r,
                GLYPH_CONVERT,
                i18n::text(key::SHELF_CONVERT_TITLE),
                i18n::text(key::SHELF_CONVERT_DETAIL),
                for_tools,
            );
        }
    }

    fn draw_head(&self, p: &mut Painter, r: RectF, hits: &mut Vec<HitRegion>) {
        let theme = p.theme.clone();
        let st = TextStyle { size: 12.5, weight: 600, color: theme.text, ..TextStyle::default() };
        let mut right = r.x + r.w;
        let mut pill = |p: &mut Painter, glyph: Option<char>, label: &str, a: ShelfAction| {
            let mid = TextStyle { size: 12.0, align: Align::Center, ..st };
            let w = label_button_width_for(p, label, &mid, 12.0, glyph.is_some());
            let b = RectF { x: right - w, w, ..r };
            p.round_rect(b, b.h / 2.0, faint(theme.text, 0x1C));
            if let Some(g) = glyph {
                draw_icon_label_button(p, b, g, label, &mid, 12.0, theme.accent);
            } else {
                draw_label_button(p, b, label, &mid);
            }
            hits.push(HitRegion { rect: b, action: Action::Shelf(a), drag: false });
            right = b.x - GAP;
        };
        pill(p, None, i18n::text(key::SHELF_CLEAR_ALL), ShelfAction::Clear);
        if self.selection.is_empty() {
            if self.items.len() > 1 {
                pill(p, Some(GLYPH_ALL), i18n::text(key::SHELF_DRAG_ALL), ShelfAction::All);
            }
        } else {
            pill(p, Some(GLYPH_ALL), i18n::text(key::SHELF_DRAG_SELECTED), ShelfAction::Selected);
        }
        let room = (right - r.x).max(SWITCH_W);
        self.draw_switch(p, RectF { w: room, ..r }, hits);
    }

    /// Copy or Move, at the right end of `r`.
    fn draw_switch(&self, p: &mut Painter, r: RectF, hits: &mut Vec<HitRegion>) {
        let theme = p.theme.clone();
        let whole = RectF { x: r.x + r.w - SWITCH_W, w: SWITCH_W, ..r };
        p.round_rect(whole, whole.h / 2.0, faint(theme.text, 0x12));
        let w = SWITCH_W / 2.0;
        for (i, (label, moves)) in [(i18n::text(key::SHELF_COPY), false), (i18n::text(key::SHELF_MOVE), true)].into_iter().enumerate() {
            let half = RectF { x: whole.x + i as f32 * w, w, ..whole };
            let on = self.moves == moves;
            if on {
                p.round_rect(half.inset(2.0), half.h / 2.0 - 2.0, faint(theme.accent, 0x40));
            }
            let color = if on { theme.text } else { theme.subtext };
            p.text(label, half, &TextStyle { size: 12.0, weight: 600, color, align: Align::Center, ..TextStyle::default() });
            hits.push(HitRegion { rect: half, action: Action::Shelf(ShelfAction::Moves(moves)), drag: false });
        }
    }

    /// Batch actions for the selected files.
    fn draw_pick(&self, p: &mut Painter, r: RectF, hits: &mut Vec<HitRegion>) {
        let theme = p.theme.clone();
        p.round_rect(r, r.h / 2.0, faint(theme.text, 0x10));
        let st = TextStyle { size: 11.5, weight: 600, color: theme.text, ..TextStyle::default() };
        let mut x = r.x + 4.0;
        let mut button = |p: &mut Painter, label: &str, a: ShelfAction| {
            let w = label_button_width_for(p, label, &st, 10.0, false);
            let b = RectF { x, w, ..r };
            p.round_rect(b, b.h / 2.0, faint(theme.text, 0x1C));
            draw_label_button(p, b, label, &st);
            hits.push(HitRegion { rect: b, action: Action::Shelf(a), drag: false });
            x = b.x + b.w + GAP;
        };
        button(p, i18n::text(key::SHELF_OPEN_SELECTED), ShelfAction::OpenSelected);
        button(p, i18n::text(key::SHELF_COPY_SELECTED), ShelfAction::CopySelected);
        button(p, i18n::text(key::SHELF_REMOVE_SELECTED), ShelfAction::RemoveSelected);
        let label = selected_label_in(i18n::language(), self.selection.len());
        p.text(&label, RectF { x, w: (r.x + r.w - x - 10.0).max(0.0), ..r }, &TextStyle { color: theme.subtext, ..st });
    }

    fn draw_status(&self, p: &mut Painter, r: RectF, hits: &mut Vec<HitRegion>) {
        let theme = p.theme.clone();
        let language = i18n::language();
        let base = status_line_in(language, self.items.len(), self.total_size());
        let text = match &self.note {
            Some(note) => {
                let message = note.text_in(language);
                if message.is_empty() { base } else { format!("{base} · {message}") }
            }
            None if self.items.is_empty() => base,
            None => format!("{base} · {}", i18n::text(key::SHELF_MENU_HINT)),
        };
        let missing = self.missing_count();
        let mut right = r.x + r.w;
        if missing > 0 {
            let st = TextStyle { size: 11.0, weight: 600, color: theme.text, ..TextStyle::default() };
            let label = format!("{} ({missing})", i18n::text(key::SHELF_REMOVE_MISSING));
            let w = label_button_width_for(p, &label, &st, 10.0, false);
            let b = RectF { x: right - w, w, ..r };
            p.round_rect(b, b.h / 2.0, faint(theme.text, 0x1C));
            draw_label_button(p, b, &label, &st);
            hits.push(HitRegion { rect: b, action: Action::Shelf(ShelfAction::RemoveMissing), drag: false });
            right = b.x - GAP;
        }
        let st = TextStyle { size: 11.5, color: theme.subtext, ..TextStyle::default() };
        p.text(&text, RectF { x: r.x + 2.0, w: (right - r.x - 4.0).max(0.0), ..r }, &st);
    }

    fn draw_tile(&mut self, p: &mut Painter, r: RectF, n: usize, hits: &mut Vec<HitRegion>) {
        let theme = p.theme.clone();
        let path = self.items[n].path.clone();
        let name = self.items[n].name();
        let gone = self.gone.contains(&path);
        let selected = self.selection.contains(&path);
        let bg = if selected { faint(theme.accent, 0x38) } else { faint(theme.text, if gone { 0x08 } else { 0x12 }) };
        p.round_rect(r, 10.0, bg);
        if selected {
            p.round_rect(RectF { x: r.x + 8.0, y: r.y + 2.0, w: r.w - 16.0, h: 3.0 }, 1.5, theme.accent);
        }
        let place = RectF { x: r.x + (r.w - PICTURE) / 2.0, y: r.y + 9.0, w: PICTURE, h: PICTURE };
        match self.pictures.get(&path).filter(|_| !gone) {
            Some(b) => {
                let px = unsafe { b.GetPixelSize() };
                p.image(b, fitted((px.width, px.height), place), 4.0);
            }
            None => p.icon(GLYPH_FILE, place, 26.0, theme.subtext),
        }
        let st = TextStyle { size: 11.0, color: if gone { theme.subtext } else { theme.text }, align: Align::Center, ..TextStyle::default() };
        let words = if gone { i18n::text(key::SHELF_NOT_THERE).to_string() } else { name };
        p.text(&words, RectF { x: r.x + 6.0, y: r.y + r.h - 24.0, w: r.w - 12.0, h: 18.0 }, &st);
        hits.push(HitRegion { rect: r, action: Action::Shelf(ShelfAction::Show(path.clone())), drag: false });
        let x = RectF { x: r.x + r.w - 21.0, y: r.y + 1.0, w: 20.0, h: 20.0 };
        p.icon(GLYPH_REMOVE, x, 10.0, theme.subtext);
        let hit = remove_hit_rect(r, false);
        hits.push(HitRegion { rect: hit, action: Action::Shelf(ShelfAction::Remove(path)), drag: false });
        self.tips.push(hit, ShelfTip::Remove);
    }
    fn draw_tile_compact(&mut self, p: &mut Painter, r: RectF, n: usize, hits: &mut Vec<HitRegion>) {
        let theme = p.theme.clone();
        let path = self.items[n].path.clone();
        let name = self.items[n].name();
        let gone = self.gone.contains(&path);
        let selected = self.selection.contains(&path);
        p.round_rect(
            r,
            8.0,
            faint(theme.text, if selected { 0x30 } else { 0x12 }),
        );
        let side = (r.h - 8.0).max(16.0);
        let icon = RectF {
            x: r.x + 4.0,
            y: r.y + 4.0,
            w: side,
            h: side,
        };
        match self.pictures.get(&path).filter(|_| !gone) {
            Some(b) => {
                let px = unsafe { b.GetPixelSize() };
                p.image(b, fitted((px.width, px.height), icon), 3.0);
            }
            None => p.icon(GLYPH_FILE, icon, 18.0, theme.subtext),
        }
        let words = if gone {
            i18n::text(key::SHELF_NOT_THERE).to_string()
        } else {
            name
        };
        p.text(
            &words,
            RectF {
                x: icon.x + icon.w + 8.0,
                y: r.y + 4.0,
                w: (r.x + r.w - icon.x - icon.w - 36.0).max(0.0),
                h: 16.0,
            },
            &TextStyle {
                size: 11.0,
                color: if gone { theme.subtext } else { theme.text },
                ellipsis: true,
                ..TextStyle::default()
            },
        );
        hits.push(HitRegion {
            rect: r,
            action: Action::Shelf(ShelfAction::Show(path.clone())),
            drag: false,
        });
        let x = RectF {
            x: r.x + r.w - 22.0,
            y: r.y + (r.h - 20.0) / 2.0,
            w: 20.0,
            h: 20.0,
        };
        p.icon(GLYPH_REMOVE, x, 10.0, theme.subtext);
        let hit = remove_hit_rect(r, true);
        hits.push(HitRegion {
            rect: hit,
            action: Action::Shelf(ShelfAction::Remove(path)),
            drag: false,
        });
        self.tips.push(hit, ShelfTip::Remove);
    }

    fn draw_tiles(&mut self, p: &mut Painter, r: RectF, hits: &mut Vec<HitRegion>) {
        self.tile_rects.clear();
        self.tile_area = r;
        let theme = p.theme.clone();
        let compact = r.h < 70.0;
        let tile_h = if compact { 44.0 } else { TILE_H };
        let across = if compact {
            1
        } else {
            (((r.w + GAP) / (TILE_MIN + GAP)) as usize).max(1)
        };
        let w = (r.w + GAP) / across as f32 - GAP;
        let rows = self.items.len().div_ceil(across) as f32;
        self.scroll = self
            .scroll
            .min(rows * (tile_h + GAP) - GAP - r.h)
            .max(0.0);
        p.push_clip(r);
        let mut mine = Vec::new();
        for n in 0..self.items.len() {
            let (col, row) = ((n % across) as f32, (n / across) as f32);
            let t = RectF {
                x: r.x + col * (w + GAP),
                y: r.y + row * (tile_h + GAP) - self.scroll,
                w,
                h: tile_h,
            };
            if t.y + t.h > r.y && t.y < r.y + r.h {
                if compact {
                    self.draw_tile_compact(p, t, n, &mut mine);
                } else {
                    self.draw_tile(p, t, n, &mut mine);
                }
                self.tile_rects.push((n, t));
                if self
                    .reorder_drag
                    .is_some_and(|drag| drag.moved && drag.from == n)
                {
                    p.round_rect(
                        t,
                        if compact { 8.0 } else { 10.0 },
                        faint(theme.text, 0x08),
                    );
                }
            }
        }
        p.pop_clip();
        if let Some(drag) = self.reorder_drag.filter(|drag| drag.moved) {
            if let Some(to) = drag.to.filter(|to| *to != drag.from)
                && let Some((_, target)) = self
                    .tile_rects
                    .iter()
                    .find(|(index, _)| *index == to)
            {
                let y = if to > drag.from {
                    target.y + target.h + 1.0
                } else {
                    target.y - 1.0
                };
                reorder::draw_insert_line_h(p, target.x, y, target.w, theme.accent);
            }
            if let Some(item) = self.items.get(drag.from) {
                let ghost = RectF {
                    x: drag.x - drag.grab.0,
                    y: drag.y - drag.grab.1,
                    w: drag.size.0,
                    h: drag.size.1,
                };
                reorder::draw_ghost_box(p, ghost, if compact { 8.0 } else { 10.0 }, &theme);
                p.text(
                    &item.name(),
                    RectF {
                        x: ghost.x + 6.0,
                        y: ghost.y + ghost.h - 24.0,
                        w: (ghost.w - 12.0).max(0.0),
                        h: 18.0,
                    },
                    &TextStyle {
                        size: 11.0,
                        color: Rgba(theme.text.0, theme.text.1, theme.text.2, 0xC0),
                        align: Align::Center,
                        ..TextStyle::default()
                    },
                );
            }
        }
        // Only what can be seen can be clicked.
        let visible: Vec<HitRegion> = mine
            .into_iter()
            .filter_map(|h| {
                let top = h.rect.y.max(r.y);
                let low = (h.rect.y + h.rect.h).min(r.y + r.h);
                (low > top).then_some(HitRegion {
                    rect: RectF {
                        y: top,
                        h: low - top,
                        ..h.rect
                    },
                    ..h
                })
            })
            .collect();
        self.tiles = visible
            .iter()
            .filter_map(|h| match &h.action {
                Action::Shelf(ShelfAction::Show(path)) => Some((path.clone(), h.rect)),
                _ => None,
            })
            .collect();
        self.remove_rects = visible
            .iter()
            .filter_map(|h| match &h.action {
                Action::Shelf(ShelfAction::Remove(path)) => Some((path.clone(), h.rect)),
                _ => None,
            })
            .collect();
        hits.extend(visible);
    }
}

impl ShelfPanel {
    /// The path whose × is at a point, if any.
    fn remove_at(&self, x: f32, y: f32) -> Option<String> {
        self.remove_rects.iter().find(|(_, r)| r.contains(x, y)).map(|(p, _)| p.clone())
    }

    fn tile_drop_index_at(&self, x: f32, y: f32) -> Option<usize> {
        if !self.tile_area.contains(x, y) {
            return None;
        }
        let rects: Vec<RectF> = self.tile_rects.iter().map(|(_, rect)| *rect).collect();
        let at = reorder::nearest_slot_2d(&rects, x, y)?;
        self.tile_rects.get(at).map(|(index, _)| *index)
    }
}

impl Panel for ShelfPanel {
    fn id(&self) -> PanelId {
        PanelId::Shelf
    }

    fn on_open(&mut self, ctx: &mut Ctx) {
        self.tx = Some(ctx.tx.clone());
        self.load(data_dir().join("shelf.json"));
        self.look(Duration::ZERO, ctx.tx);
    }

    fn on_close(&mut self, _ctx: &mut Ctx) {
        self.dragged = None;
        self.note = None;
        self.scroll = 0.0;
        self.menu_open = false;
        self.reorder_drag = None;
        self.remove_press = None;
        self.tx = None;
    }

    fn draw(&mut self, p: &mut Painter, area: RectF, hits: &mut Vec<HitRegion>) {
        self.tips.clear();
        self.area = area;
        if let Some(convert) = self.dragged {
            self.tiles.clear();
            self.remove_rects.clear();
            self.draw_zones(p, area, convert);
            return;
        }
        let status = RectF { y: area.y + area.h - STATUS_H, h: STATUS_H, ..area };
        if self.items.is_empty() {
            self.tiles.clear();
            self.remove_rects.clear();
            let theme = p.theme.clone();
            let body = RectF { h: area.h - STATUS_H - 4.0, ..area };
            p.round_rect(body, RADIUS, faint(theme.text, 0x0C));
            sign(
                p,
                body,
                GLYPH_SHELF,
                theme.subtext,
                i18n::text(key::SHELF_DROP_TITLE),
                i18n::text(key::SHELF_DROP_DETAIL),
            );
            self.draw_status(p, status, hits);
            return;
        }
        self.draw_head(p, RectF { h: HEAD, ..area }, hits);
        let mut top = area.y + HEAD + GAP;
        if !self.selection.is_empty() {
            self.draw_pick(p, RectF { y: top, h: PICK_H, ..area }, hits);
            top += PICK_H + GAP;
        }
        let bottom = (status.y - GAP).max(top);
        self.draw_tiles(p, RectF { y: top, h: bottom - top, ..area }, hits);
        self.draw_status(p, status, hits);
    }

    fn on_action(&mut self, a: &Action, ctx: &mut Ctx) -> bool {
        let Action::Shelf(a) = a else { return false };
        match a {
            ShelfAction::Show(path) => {
                let (ctrl, shift) = (held(VK_CONTROL), held(VK_SHIFT));
                let paths = self.paths();
                self.selection = click_selection(&paths, &self.selection, path, ctrl, shift);
                if !ctrl && !shift && !self.gone.contains(path) {
                    show_in_folder(path);
                }
            }
            ShelfAction::Drag(path) => {
                let files = if self.selection.contains(path) { self.selected_paths() } else { vec![path.clone()] };
                self.drag(files, ctx.tx);
            }
            ShelfAction::DragAll => self.drag(self.paths(), ctx.tx),
            ShelfAction::DragSelected => self.drag(self.selected_paths(), ctx.tx),
            ShelfAction::OpenSelected => {
                let paths = self.selected_paths();
                self.open_paths(&paths);
            }
            ShelfAction::CopySelected => {
                let paths = self.selected_paths();
                self.copy_files(&paths, ctx);
            }
            ShelfAction::RemoveSelected => self.remove_selected(),
            ShelfAction::RemoveMissing => self.remove_missing(),
            ShelfAction::Remove(path) => {
                if self.remove_paths(std::slice::from_ref(path)) > 0 {
                    self.note = Some(Notice::Removed(1));
                }
            }
            ShelfAction::Moves(on) => {
                self.moves = *on;
                self.note = None;
                self.save();
            }
            ShelfAction::All | ShelfAction::Selected => self.note = Some(Notice::HoldToDrag),
            ShelfAction::Clear => {
                let count = self.items.len();
                self.selection.clear();
                self.set(Vec::new());
                self.note = Some(Notice::Cleared(count));
            }
        }
        true
    }

    fn on_event(&mut self, e: &AppEvent, ctx: &mut Ctx) -> bool {
        let AppEvent::Shelf(news) = e else { return false };
        match news {
            News::Over { convert, .. } => self.dragged = Some(*convert),
            News::Left => return self.dragged.take().is_some(),
            News::Dropped { files, convert, .. } => {
                self.dragged = None;
                if self.for_tools(*convert) {
                    ctx.tx.send(AppEvent::Tool(tools::News::Files(files.clone())));
                    return true;
                }
                self.load(data_dir().join("shelf.json"));
                self.take(files);
                self.look(Duration::ZERO, ctx.tx);
            }
            News::Looked(looked) => {
                for (path, there) in &looked.there {
                    if *there {
                        self.gone.remove(path);
                    } else {
                        self.gone.insert(path.clone());
                    }
                }
                for (path, size) in &looked.sizes {
                    self.sizes.insert(path.clone(), *size);
                }
                self.gone.retain(|p| self.items.iter().any(|i| same(&i.path, p)));
                self.sizes.retain(|p, _| self.items.iter().any(|i| i.path == *p));
                let items = without_moved(&self.items, &looked.there);
                self.set(items);
            }
            News::Picture { of, size, pixels } => match upload_pbgra(ctx.dev, size.0, size.1, pixels) {
                Ok(b) => {
                    self.pictures.insert(of.clone(), b);
                }
                Err(e) => log::debug(&format!("shelf picture failed: {e}")),
            },
        }
        true
    }

    fn on_press(&mut self, x: f32, y: f32, _ctx: &mut Ctx) -> bool {
        if self.dragged.is_some() {
            return false;
        }
        // A press on the × is a removal, not the start of a reorder drag:
        // claiming it here keeps the release from showing the file instead.
        if let Some(path) = self.remove_at(x, y) {
            self.remove_press = Some(path);
            return true;
        }
        if let Some(&(index, rect)) = self
            .tile_rects
            .iter()
            .find(|(_, rect)| rect.contains(x, y))
        {
            self.reorder_drag = Some(ReorderDrag::new(index, x, y, rect));
            return true;
        }
        false
    }

    fn on_press_move(&mut self, x: f32, y: f32) {
        if self.remove_press.is_some() || self.reorder_drag.is_none() {
            return;
        }
        let to = self.tile_drop_index_at(x, y);
        let mut drag_out = None;
        if let Some(drag) = self.reorder_drag.as_mut() {
            drag.follow(x, y, to);
            if drag.moved && !self.area.contains(x, y) {
                drag_out = Some(drag.from);
            }
        }
        if let Some(from) = drag_out {
            let files = self.items.get(from).map(|item| {
                if self.selection.contains(&item.path) {
                    self.selected_paths()
                } else {
                    vec![item.path.clone()]
                }
            });
            self.reorder_drag = None;
            if let (Some(files), Some(tx)) = (files, self.tx.clone()) {
                self.drag(files, &tx);
            }
            unsafe {
                let _ = ReleaseCapture();
            }
        }
    }

    fn on_press_end(&mut self, x: f32, y: f32, ctx: &mut Ctx) -> bool {
        if let Some(path) = self.remove_press.take() {
            // Released on the same ×: remove it. Slid off: nothing happens,
            // and in particular the file is not shown in its folder.
            if self.remove_at(x, y).as_deref() == Some(path.as_str())
                && self.remove_paths(std::slice::from_ref(&path)) > 0
            {
                self.note = Some(Notice::Removed(1));
            }
            return true;
        }
        let Some(drag) = self.reorder_drag.take() else {
            return false;
        };
        if !drag.moved {
            if let Some(&(index, _)) = self
                .tile_rects
                .iter()
                .find(|(_, rect)| rect.contains(x, y))
                && let Some(item) = self.items.get(index)
            {
                let action = Action::Shelf(ShelfAction::Show(item.path.clone()));
                self.on_action(&action, ctx);
            }
            return true;
        }
        if let Some(to) = self.tile_drop_index_at(x, y)
            && reorder::move_element(&mut self.items, drag.from, to)
        {
            self.save();
        }
        true
    }

    fn on_key(&mut self, key: VIRTUAL_KEY, ctx: &mut Ctx) -> bool {
        if key == VK_ESCAPE && (self.reorder_drag.take().is_some() || self.remove_press.take().is_some()) {
            return true;
        }
        let ctrl = held(VK_CONTROL);
        match key {
            VK_DELETE => self.remove_selected(),
            VK_RETURN if !self.selection.is_empty() => {
                let paths = self.selected_paths();
                self.open_paths(&paths);
            }
            _ if ctrl && key == VK_A => self.selection = all_selection(&self.paths()),
            _ if ctrl && key == VK_C && !self.selection.is_empty() => {
                let paths = self.selected_paths();
                self.copy_files(&paths, ctx);
            }
            _ => return false,
        }
        true
    }

    fn on_context_menu(&mut self, x: f32, y: f32, ctx: &mut Ctx) -> bool {
        let Some(path) = self.tiles.iter().find(|(_, r)| r.contains(x, y)).map(|(p, _)| p.clone()) else {
            return false;
        };
        if !self.selection.contains(&path) {
            let paths = self.paths();
            self.selection = click_selection(&paths, &self.selection, &path, false, false);
        }
        let entries = [
            (MENU_OPEN, i18n::text(key::SHELF_OPEN)),
            (MENU_FOLDER, i18n::text(key::SHELF_OPEN_FOLDER)),
            (MENU_COPY_FILE, i18n::text(key::SHELF_COPY_FILE)),
            (MENU_COPY_PATH, i18n::text(key::SHELF_COPY_PATH)),
            (MENU_REMOVE, i18n::text(key::SHELF_REMOVE)),
        ];
        self.menu_open = true;
        let chosen = context_menu(ctx.dev, ctx.cfg.active_theme(), ctx.hwnd, &entries);
        self.menu_open = false;
        match chosen {
            Some(MENU_OPEN) => self.open_paths(std::slice::from_ref(&path)),
            Some(MENU_FOLDER) => {
                if self.gone.contains(&path) {
                    self.note = Some(Notice::Missing(1));
                } else {
                    show_in_folder(&path);
                }
            }
            Some(MENU_COPY_FILE) => self.copy_files(std::slice::from_ref(&path), ctx),
            Some(MENU_COPY_PATH) => self.copy_path(&path, ctx),
            Some(MENU_REMOVE) => {
                if self.remove_paths(std::slice::from_ref(&path)) > 0 {
                    self.note = Some(Notice::Removed(1));
                }
            }
            _ => {}
        }
        true
    }

    fn on_hover(&mut self, x: f32, y: f32, _ctx: &mut Ctx) -> bool {
        self.at = (x, y);
        self.tips.hover(x, y)
    }

    fn hover_tooltip(&self, p: &Painter, max_w: f32) -> Option<MeasuredTooltip> {
        if self.reorder_drag.is_some() || self.remove_press.is_some() || self.dragged.is_some() {
            return None;
        }
        measure_label(p, i18n::text(shelf_tip_key(self.tips.current()?)), max_w)
    }

    fn on_leave(&mut self) -> bool {
        self.tips.leave()
    }

    fn on_wheel(&mut self, delta: i32) -> bool {
        self.scroll -= delta as f32 / 120.0 * (TILE_H + GAP);
        true
    }

    fn holds_open(&self) -> bool {
        self.menu_open || self.reorder_drag.is_some() || self.remove_press.is_some()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui::painter::shot;

    #[test]
    fn what_is_dropped_is_there_again_next_time() {
        let file = kept::test_file("shelf");
        let mut s = ShelfPanel::new();
        s.load(file.clone());
        assert!(!s.moves, "files are only moved once that was chosen");
        s.moves = true;
        s.take(&["D:/a.txt".into(), "D:/b".into()]);
        let mut again = ShelfPanel::new();
        again.load(file.clone());
        assert_eq!(again.items, s.items);
        assert_eq!((again.items.len(), again.moves), (2, true));
        std::fs::remove_file(file).unwrap();
    }

    #[test]
    fn where_it_is_dropped_says_what_for() {
        let mut s = ShelfPanel { area: RectF { x: 0.0, y: 40.0, w: 500.0, h: 200.0 }, ..ShelfPanel::default() };
        s.at = (450.0, 100.0);
        assert!(s.for_tools(true) && !s.for_tools(false));
        s.at = (100.0, 100.0);
        assert!(!s.for_tools(true));
    }

    fn filled(p: &mut Painter) -> ShelfPanel {
        let mut s = ShelfPanel::new();
        let names = ["Holiday photo.jpg", "Report 2026.docx", "Budget.xlsx", "Song.mp3", "Sunset.png", "Trip plan.pdf", "Project", "A very long name of a file.txt"];
        s.items = names.iter().map(|n| Item { path: format!("D:/{n}"), out: false }).collect();
        let looks = [
            (1, '\u{E8A5}', Rgba(0x2B, 0x7C, 0xD3, 0xFF)),
            (2, '\u{E80A}', Rgba(0x21, 0x8C, 0x5A, 0xFF)),
            (3, '\u{E8D6}', Rgba(0xE0, 0x5A, 0x8A, 0xFF)),
            (5, '\u{EA90}', Rgba(0xD2, 0x3B, 0x3B, 0xFF)),
            (6, '\u{E8B7}', Rgba(0xE8, 0xA8, 0x38, 0xFF)),
            (7, '\u{E8A5}', Rgba(0x6C, 0x74, 0x80, 0xFF)),
        ];
        for (i, glyph, c) in looks {
            let icon = shot::app_icon(p, 88, glyph, c);
            s.pictures.insert(s.items[i].path.clone(), icon);
        }
        for (i, kind) in [(0, 1), (4, 3)] {
            let photo = shot::landscape(p, 112, 76, kind);
            s.pictures.insert(s.items[i].path.clone(), photo);
        }
        s
    }

    #[test]
    #[ignore = "a picture for the README"]
    fn picture_shelf() {
        shot::tab(PanelId::Shelf, |p, area, hits| filled(p).draw(p, area, hits));
    }

    /// A file over the island, and then on the shelf.
    #[test]
    #[ignore = "for scripts/film.py"]
    fn film_shelf() {
        let mut over = ShelfPanel { dragged: Some(true), at: (150.0, 130.0), ..ShelfPanel::default() };
        shot::tab_as("film-shelf-000", PanelId::Shelf, |p, area, hits| over.draw(p, area, hits));
        shot::tab_as("film-shelf-001", PanelId::Shelf, |p, area, hits| {
            let mut s = filled(p);
            s.items.truncate(1);
            s.draw(p, area, hits);
        });
    }

    /// Its other looks: empty at the small width, files over it at the usual.
    #[test]
    #[ignore = "pictures to look at"]
    fn look_shelf() {
        let small = std::env::var("NP_WIDTH").is_ok_and(|w| w == "520");
        let mut s = ShelfPanel { dragged: (!small).then_some(true), at: (450.0, 100.0), ..ShelfPanel::default() };
        shot::tab(PanelId::Shelf, |p, area, hits| s.draw(p, area, hits));
    }

    #[test]
    fn the_remove_cross_is_pressed_in_a_bigger_square_than_drawn() {
        // Drawn 20x20 at the tile's top right; pressed in 28x28 there, so a
        // press a little left of or below the glyph still removes the file
        // instead of showing it in its folder.
        let tile = RectF { x: 100.0, y: 50.0, w: 90.0, h: TILE_H };
        let hit = remove_hit_rect(tile, false);
        assert_eq!((hit.w, hit.h), (REMOVE_HIT, REMOVE_HIT));
        assert!(hit.contains(tile.x + tile.w - 11.0, tile.y + 11.0), "the glyph itself");
        assert!(hit.contains(tile.x + tile.w - 26.0, tile.y + 26.0), "left and below the glyph");
        assert!(!hit.contains(tile.x + tile.w - 30.0, tile.y + 11.0), "the tile body still shows");
        let row = RectF { x: 0.0, y: 0.0, w: 400.0, h: 44.0 };
        let hit = remove_hit_rect(row, true);
        assert_eq!((hit.w, hit.h), (REMOVE_HIT, REMOVE_HIT));
        assert!(hit.contains(row.x + row.w - 12.0, row.y + row.h / 2.0));
        // And a press there is classified as a removal.
        let mut s = ShelfPanel::default();
        s.remove_rects = vec![("D:/a.txt".into(), remove_hit_rect(tile, false))];
        assert_eq!(s.remove_at(tile.x + tile.w - 11.0, tile.y + 11.0).as_deref(), Some("D:/a.txt"));
        assert_eq!(s.remove_at(tile.x + 10.0, tile.y + 40.0), None);
    }

    #[test]
    fn every_shelf_icon_tip_has_a_translation() {
        let key = shelf_tip_key(ShelfTip::Remove);
        assert!(!key.is_empty());
        for language in [i18n::Language::Ja, i18n::Language::En, i18n::Language::Ko] {
            let text = i18n::text_in(language, key);
            assert!(!text.is_empty(), "{language:?} {key}");
            assert_ne!(text, key, "{language:?} {key}");
        }
    }
}
