//! Snippet タブ。題名と本文を編集し、クリックで日付タグを展開してコピーする。

use std::time::{Duration, Instant};

use windows::Win32::Foundation::HWND;
use windows::Win32::UI::Input::KeyboardAndMouse::VIRTUAL_KEY;

use super::{SnippetSetting, expand_now};
use crate::clipboard::panel::tick_ms;
use crate::clipboard::watch::{Payload, write};
use crate::config::Rgba;
use crate::events::AppEvent;
use crate::i18n::{self, key};
use crate::layout::RectF;
use crate::log;
use crate::panels::{Ctx, Panel, PanelId};
use crate::ui::field::Field;
use crate::ui::hit::{Action, HitRegion};
use crate::ui::painter::{
    Align, Painter, TextStyle, draw_label_button, label_button_width_for,
};
use crate::ui::textbox::TextBox;

const LIST_W: f32 = 176.0;
const GAP: f32 = 10.0;
const SEARCH_H: f32 = 30.0;
const ROW_H: f32 = 46.0;
const ROW_GAP: f32 = 4.0;
const RADIUS: f32 = 14.0;
const PAD: f32 = 12.0;
const TITLE_H: f32 = 30.0;
const FOOT_H: f32 = 22.0;
const TEXT: f32 = 13.5;
const WHEEL_STEP: f32 = 46.0;
/// What was written is kept this long after at the latest.
const SAVE_MS: u64 = 1000;
const COPIED_MS: u64 = 1500;
const DELETE_AGAIN: Duration = Duration::from_secs(3);

const DANGER: Rgba = Rgba(0xFF, 0x6B, 0x62, 0xFF);
const GLYPH_ADD: char = '\u{E710}';
const GLYPH_SEARCH: char = '\u{E721}';

#[derive(Clone, Debug, PartialEq)]
pub enum SnippetAction {
    /// Copies the snippet, and shows it in the editor.
    Open(String),
    New,
    Delete,
    FocusSearch,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Focus {
    None,
    Search,
    Title,
    Body,
}

pub struct SnippetPanel {
    store: SnippetSetting,
    loaded: bool,
    selected: Option<String>,
    search: Field,
    title: Field,
    body: TextBox,
    scroll: f32,
    list: RectF,
    search_rect: RectF,
    title_rect: RectF,
    body_rect: RectF,
    over_list: bool,
    over_body: bool,
    body_pressed: bool,
    dirty: bool,
    saved_at: u64,
    copied_at: Option<u64>,
    copied_ok: bool,
    delete_armed: Option<Instant>,
}

impl SnippetPanel {
    pub fn new() -> Self {
        SnippetPanel {
            store: SnippetSetting::default(),
            loaded: false,
            selected: None,
            search: Field::default(),
            title: Field::default(),
            body: TextBox::default(),
            scroll: 0.0,
            list: RectF::default(),
            search_rect: RectF::default(),
            title_rect: RectF::default(),
            body_rect: RectF::default(),
            over_list: false,
            over_body: false,
            body_pressed: false,
            dirty: false,
            saved_at: 0,
            copied_at: None,
            copied_ok: false,
            delete_armed: None,
        }
    }

    fn load(&mut self) {
        self.store = SnippetSetting::load(SnippetSetting::file_path());
        self.loaded = true;
        let first = self.store.snippets().first().map(|s| s.id().to_string());
        self.select(first);
    }

    fn select(&mut self, id: Option<String>) {
        self.selected = id;
        self.delete_armed = None;
        let text = self
            .selected
            .as_deref()
            .and_then(|id| self.store.snippet(id))
            .map(|s| (s.title().to_string(), s.body().to_string()));
        match text {
            Some((title, body)) => {
                self.title.text = title;
                self.body.set(&body);
            }
            None => {
                self.title.text.clear();
                self.body.set("");
            }
        }
    }

    /// Takes what is in the editor over into the selected snippet.
    fn sync_editor(&mut self) {
        let Some(id) = self.selected.clone() else { return };
        if self.store.update(&id, &self.title.text, self.body.text()) {
            self.dirty = true;
        }
    }

    fn save(&mut self, at_once: bool) {
        if !self.dirty || (!at_once && tick_ms().saturating_sub(self.saved_at) < SAVE_MS) {
            return;
        }
        self.saved_at = tick_ms();
        match self.store.save() {
            Ok(()) => self.dirty = false,
            Err(e) => log::debug(&format!("keeping the snippets failed: {e}")),
        }
    }

    fn focus_search(&mut self, hwnd: HWND) {
        if self.search.has_keyboard() {
            return;
        }
        self.title.release();
        self.body.keys.release();
        self.search.release();
        self.search.focus(hwnd);
    }

    fn focus_title(&mut self, hwnd: HWND) {
        if self.title.has_keyboard() {
            return;
        }
        self.search.release();
        self.body.keys.release();
        self.title.release();
        self.title.focus(hwnd);
    }

    fn focus_body(&mut self, hwnd: HWND) {
        if self.body.keys.has_keyboard() {
            return;
        }
        self.search.release();
        self.title.release();
        self.body.keys.release();
        self.body.keys.focus(hwnd);
    }

    fn active_focus(&self) -> Focus {
        if self.body.keys.active() {
            Focus::Body
        } else if self.title.active() {
            Focus::Title
        } else if self.search.active() {
            Focus::Search
        } else {
            Focus::None
        }
    }

    fn new_snippet(&mut self, ctx: &mut Ctx) {
        self.sync_editor();
        let id = self.store.add(i18n::text(key::SNIPPET_NEW), "");
        self.dirty = true;
        self.select(Some(id));
        self.save(true);
        self.focus_title(ctx.hwnd);
    }

    fn delete_selected(&mut self) {
        let Some(id) = self.selected.clone() else { return };
        let armed = self.delete_armed.is_some_and(|at| at.elapsed() < DELETE_AGAIN);
        if !armed {
            self.delete_armed = Some(Instant::now());
            return;
        }
        self.delete_armed = None;
        if self.store.delete(&id) {
            self.dirty = true;
            let first = self.store.snippets().first().map(|s| s.id().to_string());
            self.select(first);
            self.save(true);
        }
    }

    fn copy_selected(&mut self, ctx: &mut Ctx) {
        let Some(snippet) = self.selected.as_deref().and_then(|id| self.store.snippet(id)) else { return };
        let expanded = expand_now(snippet.body());
        // Windows の貼り付け先では CRLF が一番扱いやすい。
        let text = expanded.replace("\r\n", "\n").replace('\n', "\r\n");
        self.copied_at = Some(tick_ms());
        match write(ctx.hwnd, Payload::Text(&text)) {
            Ok(()) => self.copied_ok = true,
            Err(e) => {
                self.copied_ok = false;
                log::debug(&format!("copying a snippet failed: {e}"));
            }
        }
    }

    fn shown(&self) -> Vec<(String, String, String)> {
        self.store
            .shown(&self.search.text)
            .into_iter()
            .map(|s| (s.id().to_string(), s.title().to_string(), preview(s.body())))
            .collect()
    }

    fn draw_search(&mut self, p: &mut Painter, r: RectF, add: RectF, hits: &mut Vec<HitRegion>) {
        let theme = p.theme.clone();
        p.round_rect(r, r.h / 2.0, faint(theme.text, if self.search.active() { 0x22 } else { 0x12 }));
        p.icon(GLYPH_SEARCH, RectF { x: r.x + 7.0, w: 18.0, ..r }, 11.0, theme.subtext);
        self.search.draw(
            p,
            RectF { x: r.x + 28.0, w: r.w - 36.0, ..r },
            i18n::text(key::SNIPPET_SEARCH),
            12.0,
        );
        hits.push(HitRegion { rect: r, action: Action::Snippet(SnippetAction::FocusSearch), drag: false });

        p.round_rect(add, add.h / 2.0, faint(theme.text, 0x1C));
        p.icon(GLYPH_ADD, add, 12.0, theme.accent);
        hits.push(HitRegion { rect: add, action: Action::Snippet(SnippetAction::New), drag: false });
    }

    fn draw_list(&mut self, p: &mut Painter, r: RectF, hits: &mut Vec<HitRegion>) {
        self.list = r;
        let theme = p.theme.clone();
        let items = self.shown();
        if items.is_empty() {
            self.scroll = 0.0;
            let message = if self.store.is_empty() { key::SNIPPET_EMPTY } else { key::SNIPPET_NO_MATCH };
            p.text(
                i18n::text(message),
                RectF { h: 20.0, ..r },
                &TextStyle { size: 12.0, color: theme.subtext, ..TextStyle::default() },
            );
            return;
        }
        let all = items.len() as f32 * (ROW_H + ROW_GAP) - ROW_GAP;
        self.scroll = self.scroll.min((all - r.h).max(0.0)).max(0.0);
        p.push_clip(r);
        for (i, (id, title, preview)) in items.iter().enumerate() {
            let row = RectF { y: r.y + i as f32 * (ROW_H + ROW_GAP) - self.scroll, h: ROW_H, ..r };
            if row.y + row.h <= r.y || row.y >= r.y + r.h {
                continue;
            }
            let on = self.selected.as_deref() == Some(id.as_str());
            if on {
                p.round_rect(row, 9.0, faint(theme.text, 0x1C));
            }
            let title = if title.trim().is_empty() { i18n::text(key::SNIPPET_UNTITLED) } else { title.as_str() };
            p.text(
                title,
                RectF { x: row.x + 10.0, y: row.y + 5.0, w: row.w - 20.0, h: 17.0 },
                &TextStyle {
                    size: 12.5,
                    weight: if on { 600 } else { 500 },
                    color: if on { theme.text } else { theme.subtext },
                    ..TextStyle::default()
                },
            );
            p.text(
                preview,
                RectF { x: row.x + 10.0, y: row.y + 25.0, w: row.w - 20.0, h: 15.0 },
                &TextStyle { size: 10.5, color: theme.subtext, ..TextStyle::default() },
            );
            if let Some(visible) = clip_rect(row, r) {
                hits.push(HitRegion {
                    rect: visible,
                    action: Action::Snippet(SnippetAction::Open(id.clone())),
                    drag: false,
                });
            }
        }
        p.pop_clip();
    }

    fn draw_editor(&mut self, p: &mut Painter, r: RectF, hits: &mut Vec<HitRegion>) {
        let theme = p.theme.clone();
        p.round_rect(r, RADIUS, faint(theme.text, 0x10));
        self.title_rect = RectF::default();
        self.body_rect = RectF::default();
        let Some(id) = self.selected.clone() else {
            p.text(
                i18n::text(key::SNIPPET_EMPTY),
                RectF { x: r.x + PAD, y: r.y + PAD, w: r.w - 2.0 * PAD, h: 20.0 },
                &TextStyle { size: 12.0, color: theme.subtext, ..TextStyle::default() },
            );
            return;
        };
        if self.store.snippet(&id).is_none() {
            return;
        }

        let title = RectF { x: r.x + PAD, y: r.y + 10.0, w: r.w - 2.0 * PAD, h: TITLE_H };
        self.title_rect = title;
        p.round_rect(title, 8.0, faint(theme.text, if self.title.active() { 0x1C } else { 0x12 }));
        self.title.draw(
            p,
            RectF { x: title.x + 10.0, w: title.w - 20.0, ..title },
            i18n::text(key::SNIPPET_TITLE_HINT),
            12.5,
        );

        let foot = RectF { x: r.x + PAD, y: r.y + r.h - FOOT_H - 6.0, w: r.w - 2.0 * PAD, h: FOOT_H };
        let body_box = RectF {
            x: r.x + PAD,
            y: title.y + title.h + 8.0,
            w: r.w - 2.0 * PAD,
            h: (foot.y - title.y - title.h - 14.0).max(0.0),
        };
        p.round_rect(body_box, 10.0, faint(theme.text, if self.body.keys.active() { 0x1C } else { 0x10 }));
        let body_inner = RectF {
            x: body_box.x + 9.0,
            y: body_box.y + 7.0,
            w: (body_box.w - 18.0).max(0.0),
            h: (body_box.h - 14.0).max(0.0),
        };
        self.body_rect = body_inner;
        self.body.draw(p, body_inner, i18n::text(key::SNIPPET_BODY_HINT), TEXT);

        let small = TextStyle { size: 11.0, color: theme.subtext, ..TextStyle::default() };
        let armed = self.delete_armed.is_some_and(|at| at.elapsed() < DELETE_AGAIN);
        let delete_label =
            i18n::text(if armed { key::SNIPPET_DELETE_SURE } else { key::SNIPPET_DELETE });
        let delete_style = TextStyle {
            size: 11.0,
            weight: if armed { 600 } else { 400 },
            color: if armed { DANGER } else { theme.subtext },
            align: Align::Center,
            ..TextStyle::default()
        };
        let delete_w = label_button_width_for(p, delete_label, &delete_style, 8.0, false);
        let delete = RectF {
            x: foot.x + foot.w - delete_w,
            w: delete_w,
            ..foot
        };
        let copied = self.copied_at.is_some_and(|at| tick_ms().saturating_sub(at) < COPIED_MS);
        if copied {
            let (message, color) = if self.copied_ok {
                (key::SNIPPET_COPIED, theme.accent)
            } else {
                (key::SNIPPET_COPY_FAILED, DANGER)
            };
            p.text(
                i18n::text(message),
                RectF { w: (foot.w - delete_w - 8.0).max(0.0), ..foot },
                &TextStyle { color, weight: 600, ..small },
            );
        } else if let Some(snippet) = self.store.snippet(&id) {
            let updated = snippet.update_time().map(|t| t.format("%Y/%m/%d %H:%M").to_string()).unwrap_or_default();
            if !updated.is_empty() {
                p.text(
                    &format!("{} {updated}", i18n::text(key::SNIPPET_UPDATED)),
                    RectF { w: (foot.w - delete_w - 8.0).max(0.0), ..foot },
                    &small,
                );
            }
        }

        if armed {
            p.round_rect(delete, delete.h / 2.0, faint(DANGER, 0x33));
        }
        draw_label_button(p, delete, delete_label, &delete_style);
        hits.push(HitRegion { rect: delete, action: Action::Snippet(SnippetAction::Delete), drag: false });
    }
}

fn faint(c: Rgba, a: u8) -> Rgba {
    Rgba(c.0, c.1, c.2, a)
}

fn preview(body: &str) -> String {
    body.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn clip_rect(r: RectF, clip: RectF) -> Option<RectF> {
    let left = r.x.max(clip.x);
    let right = (r.x + r.w).min(clip.x + clip.w);
    let top = r.y.max(clip.y);
    let bottom = (r.y + r.h).min(clip.y + clip.h);
    (right > left && bottom > top).then_some(RectF { x: left, y: top, w: right - left, h: bottom - top })
}

impl Panel for SnippetPanel {
    fn id(&self) -> PanelId {
        PanelId::Snippet
    }

    fn on_open(&mut self, _ctx: &mut Ctx) {
        if !self.loaded {
            self.load();
        }
    }

    fn on_close(&mut self, _ctx: &mut Ctx) {
        self.search.release();
        self.title.release();
        self.body.keys.release();
        self.body_pressed = false;
        self.sync_editor();
        self.save(true);
    }

    fn draw(&mut self, p: &mut Painter, area: RectF, hits: &mut Vec<HitRegion>) {
        self.save(false);
        self.delete_armed = self.delete_armed.filter(|at| at.elapsed() < DELETE_AGAIN);
        let add = RectF { x: area.x + LIST_W - 26.0, y: area.y, w: 26.0, h: SEARCH_H };
        let search = RectF { x: area.x, y: area.y, w: LIST_W - 32.0, h: SEARCH_H };
        self.search_rect = search;
        self.draw_search(p, search, add, hits);
        let list = RectF {
            x: area.x,
            y: area.y + SEARCH_H + 6.0,
            w: LIST_W,
            h: (area.h - SEARCH_H - 6.0).max(0.0),
        };
        self.draw_list(p, list, hits);
        let editor = RectF {
            x: area.x + LIST_W + GAP,
            y: area.y,
            w: (area.w - LIST_W - GAP).max(0.0),
            h: area.h,
        };
        self.draw_editor(p, editor, hits);
    }

    fn on_action(&mut self, a: &Action, ctx: &mut Ctx) -> bool {
        let Action::Snippet(action) = a else { return false };
        match action {
            SnippetAction::Open(id) => {
                self.sync_editor();
                self.select(Some(id.clone()));
                self.copy_selected(ctx);
            }
            SnippetAction::New => self.new_snippet(ctx),
            SnippetAction::Delete => self.delete_selected(),
            SnippetAction::FocusSearch => self.focus_search(ctx.hwnd),
        }
        true
    }

    fn on_event(&mut self, _e: &AppEvent, _ctx: &mut Ctx) -> bool {
        false
    }

    fn on_char(&mut self, c: char, ctx: &mut Ctx) -> bool {
        match self.active_focus() {
            Focus::None => false,
            Focus::Search => {
                match c {
                    '\u{1b}' | '\r' => self.search.release(),
                    _ => {
                        self.search.type_char(c);
                        self.scroll = 0.0;
                    }
                }
                true
            }
            Focus::Title => {
                match c {
                    '\u{1b}' => self.title.release(),
                    '\r' => self.focus_body(ctx.hwnd),
                    _ => {
                        self.title.type_char(c);
                        self.sync_editor();
                    }
                }
                true
            }
            Focus::Body => {
                if c == '\u{1b}' {
                    self.body.keys.release();
                } else {
                    self.body.on_char(c, ctx.hwnd);
                    self.sync_editor();
                }
                true
            }
        }
    }

    fn on_key(&mut self, key: VIRTUAL_KEY, _ctx: &mut Ctx) -> bool {
        if self.active_focus() != Focus::Body {
            return false;
        }
        let handled = self.body.on_key(key);
        if handled {
            self.sync_editor();
        }
        handled
    }

    fn on_press(&mut self, x: f32, y: f32, ctx: &mut Ctx) -> bool {
        if self.selected.is_some() && self.body.press(x, y) {
            self.body_pressed = true;
            self.focus_body(ctx.hwnd);
            return true;
        }
        self.body_pressed = false;
        if self.title_rect.contains(x, y) {
            self.focus_title(ctx.hwnd);
            return true;
        }
        if self.search_rect.contains(x, y) {
            self.focus_search(ctx.hwnd);
            return true;
        }
        false
    }

    fn on_press_move(&mut self, x: f32, y: f32) {
        if self.body_pressed {
            self.body.drag(x, y);
        }
    }

    fn on_hover(&mut self, x: f32, y: f32, _ctx: &mut Ctx) -> bool {
        self.over_list = self.list.contains(x, y);
        self.over_body = self.body_rect.contains(x, y);
        false
    }

    fn on_wheel(&mut self, delta: i32) -> bool {
        if self.over_list {
            self.scroll -= delta as f32 / 120.0 * WHEEL_STEP;
        } else if self.over_body {
            self.body.on_wheel(delta);
        } else {
            return false;
        }
        true
    }

    fn holds_open(&self) -> bool {
        self.search.has_keyboard() || self.title.has_keyboard() || self.body.keys.has_keyboard()
    }

    fn tick_ms(&self) -> Option<u32> {
        let copied = self.copied_at.is_some_and(|at| tick_ms().saturating_sub(at) < COPIED_MS);
        (self.dirty || copied || self.delete_armed.is_some()).then_some(100)
    }
}

impl Drop for SnippetPanel {
    fn drop(&mut self) {
        self.sync_editor();
        self.save(true);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_preview_is_one_line() {
        assert_eq!(preview("first line\nsecond\tline"), "first line second line");
        assert_eq!(preview("  spaced   out  "), "spaced out");
        assert_eq!(preview(""), "");
    }
}