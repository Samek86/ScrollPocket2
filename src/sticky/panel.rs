//! Sticky notes tab: the list, a plain-text editor, colours, and the pin
//! that puts a note on the desktop.

use windows::Win32::Foundation::HWND;
use windows::Win32::UI::Input::KeyboardAndMouse::{VIRTUAL_KEY, VK_ESCAPE};

use super::data::StickyNote;
use super::palette;
use super::{desktop_is_open, hide_note, show_note, sync_note, with_store};
use crate::events::AppEvent;
use crate::i18n::{self, key};
use crate::layout::RectF;
use crate::panels::{Ctx, Panel, PanelId};
use crate::popups::PopupKind;
use crate::ui::field::Field;
use crate::ui::hit::{Action, HitRegion};
use crate::ui::painter::{Align, Painter, TextStyle, draw_label_button, label_button_width_for};
use crate::ui::reorder::{self, ReorderDrag};
use crate::ui::textbox::TextBox;
use crate::ui::tooltip::{IconTips, MeasuredTooltip, measure_label};

const LIST_W: f32 = 218.0;
const GAP: f32 = 10.0;
const TOOL_H: f32 = 30.0;
const ROW_H: f32 = 44.0;
const ROW_GAP: f32 = 4.0;
const PAD: f32 = 12.0;
const TITLE_H: f32 = 30.0;
const FOOT_H: f32 = 22.0;
const TEXT: f32 = 13.5;
const WHEEL_STEP: f32 = 46.0;
const SAVE_MS: u64 = 800;
const DELETE_AGAIN_MS: u128 = 3000;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StickyFilter {
    All,
    Trash,
}

#[derive(Clone, Debug, PartialEq)]
pub enum StickyAction {
    Select(String),
    New,
    TogglePin,
    Hide,
    Delete,
    Restore,
    Purge,
    SetColor(String),
    SetOpacity(f32),
    CycleOpacity,
    FocusTitle,
    FocusBody,
    Filter(StickyFilter),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Focus {
    None,
    Title,
    Body,
}

/// One of the six colour swatches. Unknown palette keys are not tipped.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ColorTip {
    Yellow,
    Blue,
    Green,
    Pink,
    Purple,
    White,
}

impl ColorTip {
    fn from_key(key: &str) -> Option<ColorTip> {
        if key.eq_ignore_ascii_case("yellow") {
            Some(ColorTip::Yellow)
        } else if key.eq_ignore_ascii_case("blue") {
            Some(ColorTip::Blue)
        } else if key.eq_ignore_ascii_case("green") {
            Some(ColorTip::Green)
        } else if key.eq_ignore_ascii_case("pink") {
            Some(ColorTip::Pink)
        } else if key.eq_ignore_ascii_case("purple") {
            Some(ColorTip::Purple)
        } else if key.eq_ignore_ascii_case("white") {
            Some(ColorTip::White)
        } else {
            None
        }
    }

    fn label_key(self) -> &'static str {
        match self {
            ColorTip::Yellow => key::STICKY_COLOR_YELLOW,
            ColorTip::Blue => key::STICKY_COLOR_BLUE,
            ColorTip::Green => key::STICKY_COLOR_GREEN,
            ColorTip::Pink => key::STICKY_COLOR_PINK,
            ColorTip::Purple => key::STICKY_COLOR_PURPLE,
            ColorTip::White => key::STICKY_COLOR_WHITE,
        }
    }
}

pub struct StickyPanel {
    loaded: bool,
    selected: Option<String>,
    filter: StickyFilter,
    title: Field,
    body: TextBox,
    /// The body as last read from or written to the store, so a desktop edit
    /// is adopted instead of being overwritten by a stale editor.
    body_loaded: String,
    scroll: f32,
    list: RectF,
    title_rect: RectF,
    body_rect: RectF,
    over_list: bool,
    /// Visible note rows by their index in `shown()`.
    list_rows: Vec<(usize, RectF)>,
    drag: Option<ReorderDrag>,
    over_body: bool,
    body_pressed: bool,
    title_pressed: bool,
    dirty: bool,
    saved_at: u64,
    popups: Vec<PopupKind>,
    said_reminders: std::collections::HashSet<String>,
    delete_armed: Option<std::time::Instant>,
    tips: IconTips<ColorTip>,
}

impl StickyPanel {
    pub fn new() -> Self {
        StickyPanel {
            loaded: false,
            selected: None,
            filter: StickyFilter::All,
            title: Field::default(),
            body: TextBox::default(),
            body_loaded: String::new(),
            scroll: 0.0,
            list: RectF::default(),
            title_rect: RectF::default(),
            body_rect: RectF::default(),
            over_list: false,
            list_rows: Vec::new(),
            drag: None,
            over_body: false,
            body_pressed: false,
            title_pressed: false,
            dirty: false,
            saved_at: 0,
            popups: Vec::new(),
            said_reminders: std::collections::HashSet::new(),
            delete_armed: None,
            tips: IconTips::default(),
        }
    }

    fn check_reminders(&mut self) -> bool {
        let now = chrono::Local::now().naive_local();
        let due = with_store(|store| {
            let due = store.take_due_reminders(now);
            if !due.is_empty() {
                // Marking them said is what stops a restart repeating
                // them; the session set below covers a failed save.
                let _ = store.save();
            }
            due
        });
        let mut changed = false;
        for item in due {
            if !self.said_reminders.insert(item.key) {
                continue;
            }
            let title = if item.title.trim().is_empty() {
                i18n::text(key::STICKY_UNTITLED).to_string()
            } else {
                item.title
            };
            self.popups.push(PopupKind::Sticky {
                title,
                when: item.at.format("%m/%d %H:%M").to_string(),
            });
            changed = true;
        }
        changed
    }

    fn ensure_loaded(&mut self) {
        if self.loaded {
            return;
        }
        self.loaded = true;
        self.select_first();
    }

    fn shown(&self) -> Vec<StickyNote> {
        with_store(|store| {
            store
                .notes_sorted()
                .into_iter()
                .filter(|note| match self.filter {
                    StickyFilter::All => !note.is_deleted,
                    StickyFilter::Trash => note.is_deleted,
                })
                .cloned()
                .collect()
        })
    }

    fn select_first(&mut self) {
        self.scroll = 0.0;
        let first = self.shown().first().map(|note| note.id.clone());
        self.select(first);
    }

    fn select(&mut self, id: Option<String>) {
        self.selected = id;
        self.delete_armed = None;
        let note = self
            .selected
            .as_deref()
            .and_then(|id| with_store(|store| store.note(id).cloned()));
        match note {
            Some(note) => {
                self.title.text = note.title;
                self.body.set(&note.plain_text);
                self.body_loaded = note.plain_text;
            }
            None => {
                self.title.text.clear();
                self.body.set("");
                self.body_loaded.clear();
            }
        }
    }

    fn sync_editor(&mut self) {
        let Some(id) = self.selected.clone() else {
            return;
        };
        let (title, body) = (self.title.text.clone(), self.body.text().to_string());
        let body_active = self.body.keys.active();
        let local_body = self.body_loaded.replace("\r\n", "\n").replace('\r', "\n");
        let mut wrote = false;
        let mut adopted = None;
        with_store(|store| {
            let Some(note) = store.note(&id) else { return };
            let title_changed = note.title != title;
            let old_body = note.plain_text.replace("\r\n", "\n").replace('\r', "\n");
            let body_changed = old_body.trim() != body.trim();
            if title_changed {
                store.set_note_title(&id, &title);
                wrote = true;
            }
            if body_changed {
                if !body_active && local_body.trim() == body.trim() {
                    // The desktop body changed under us; take it rather than
                    // writing the stale text back.
                    adopted = Some(old_body);
                } else {
                    store.set_note_text(&id, &title, &body);
                    wrote = true;
                }
            }
        });
        if let Some(text) = adopted {
            self.body.set(&text);
            self.body_loaded = text;
        }
        if wrote {
            self.body_loaded = body;
            self.dirty = true;
            if let Some(note) = with_store(|store| store.note(&id).cloned()) {
                if !note.is_title_custom {
                    self.title.text = note.title;
                }
            }
            if desktop_is_open(&id) {
                sync_note(&id);
            }
        }
    }

    fn save(&mut self, at_once: bool) {
        if !self.dirty {
            return;
        }
        let now = crate::clipboard::panel::tick_ms();
        if !at_once && now.saturating_sub(self.saved_at) < SAVE_MS {
            return;
        }
        self.saved_at = now;
        let result = with_store(|store| store.save());
        match result {
            Ok(()) => self.dirty = false,
            Err(e) => crate::log::debug(&format!("keeping the sticky notes failed: {e}")),
        }
    }

    fn focus_title(&mut self, hwnd: HWND) {
        self.body.keys.release();
        self.title.release();
        self.title.focus(hwnd);
    }

    fn focus_body(&mut self, hwnd: HWND) {
        self.title.release();
        self.body.keys.release();
        self.body.keys.focus(hwnd);
    }

    fn active_focus(&self) -> Focus {
        if self.body.keys.active() {
            Focus::Body
        } else if self.title.active() {
            Focus::Title
        } else {
            Focus::None
        }
    }

    fn new_note(&mut self, ctx: &mut Ctx) {
        self.sync_editor();
        self.save(true);
        let id = with_store(|store| {
            let id = store.create_note("");
            let _ = store.save();
            id
        });
        self.select(Some(id.clone()));
        self.filter = StickyFilter::All;
        self.scroll = 0.0;
        self.focus_body(ctx.hwnd);
        if desktop_is_open(&id) {
            sync_note(&id);
        }
    }

    fn delete_or_purge(&mut self, purge: bool) {
        let Some(id) = self.selected.clone() else {
            return;
        };
        if purge {
            let armed = self
                .delete_armed
                .is_some_and(|at| at.elapsed().as_millis() < DELETE_AGAIN_MS);
            if !armed {
                self.delete_armed = Some(std::time::Instant::now());
                return;
            }
        }
        self.delete_armed = None;
        with_store(|store| {
            if purge {
                store.purge_note(&id);
            } else {
                store.delete_note(&id);
            }
            let _ = store.save();
        });
        hide_note(&id);
        self.select_first();
        self.dirty = false;
    }

    fn draw_toolbar(&mut self, p: &mut Painter, area: RectF, hits: &mut Vec<HitRegion>) {
        let theme = p.theme.clone();
        let mut x = area.x;
        let mut button = |p: &mut Painter, label: &str, action: StickyAction, accent: bool| {
            let style = TextStyle {
                size: 11.5,
                weight: if accent { 600 } else { 400 },
                color: if accent { theme.accent } else { theme.text },
                align: Align::Center,
                ..TextStyle::default()
            };
            let w = label_button_width_for(p, label, &style, 8.0, false);
            let r = RectF {
                x,
                y: area.y,
                w,
                h: area.h,
            };
            p.round_rect(
                r,
                area.h / 2.0,
                crate::config::Rgba(
                    theme.text.0,
                    theme.text.1,
                    theme.text.2,
                    if accent { 0x26 } else { 0x12 },
                ),
            );
            draw_label_button(p, r, label, &style);
            hits.push(HitRegion {
                rect: r,
                action: Action::Sticky(action),
                drag: false,
            });
            x += w + 5.0;
        };
        button(p, i18n::text(key::STICKY_NEW), StickyAction::New, true);
        if self.filter == StickyFilter::Trash {
            button(
                p,
                i18n::text(key::STICKY_RESTORE),
                StickyAction::Restore,
                false,
            );
            button(p, i18n::text(key::STICKY_PURGE), StickyAction::Purge, false);
        } else {
            let open = self.selected.as_deref().is_some_and(desktop_is_open);
            button(
                p,
                i18n::text(if open {
                    key::STICKY_UNPIN
                } else {
                    key::STICKY_PIN
                }),
                StickyAction::TogglePin,
                false,
            );
            button(p, i18n::text(key::STICKY_HIDE), StickyAction::Hide, false);
            button(
                p,
                i18n::text(key::STICKY_DELETE),
                StickyAction::Delete,
                false,
            );
        }
        drop(button);
        let all_label = i18n::text(key::STICKY_ALL);
        let trash_label = i18n::text(key::STICKY_TRASH);
        let filter_style = |on: bool| TextStyle {
            size: 11.0,
            color: if on { theme.accent } else { theme.subtext },
            align: Align::Center,
            ..TextStyle::default()
        };
        let all_w = label_button_width_for(
            p,
            all_label,
            &filter_style(self.filter == StickyFilter::All),
            8.0,
            false,
        );
        let trash_w = label_button_width_for(
            p,
            trash_label,
            &filter_style(self.filter == StickyFilter::Trash),
            8.0,
            false,
        );
        let trash = RectF {
            x: area.x + area.w - trash_w,
            y: area.y,
            w: trash_w,
            h: area.h,
        };
        let all = RectF {
            x: trash.x - 4.0 - all_w,
            y: area.y,
            w: all_w,
            h: area.h,
        };
        for (r, label, filter) in [
            (all, all_label, StickyFilter::All),
            (trash, trash_label, StickyFilter::Trash),
        ] {
            let on = self.filter == filter;
            p.round_rect(
                r,
                r.h / 2.0,
                crate::config::Rgba(
                    theme.text.0,
                    theme.text.1,
                    theme.text.2,
                    if on { 0x26 } else { 0x10 },
                ),
            );
            draw_label_button(p, r, label, &filter_style(on));
            hits.push(HitRegion {
                rect: r,
                action: Action::Sticky(StickyAction::Filter(filter)),
                drag: false,
            });
        }
    }

    fn draw_list(&mut self, p: &mut Painter, r: RectF, hits: &mut Vec<HitRegion>) {
        self.list = r;
        self.list_rows.clear();
        let theme = p.theme.clone();
        let outline = crate::config::Rgba(theme.text.0, theme.text.1, theme.text.2, 0x30);
        let notes = self.shown();
        if notes.is_empty() {
            self.scroll = 0.0;
            p.text(
                i18n::text(if self.filter == StickyFilter::Trash {
                    key::STICKY_TRASH_EMPTY
                } else {
                    key::STICKY_EMPTY
                }),
                RectF { h: 20.0, ..r },
                &TextStyle {
                    size: 12.0,
                    color: theme.subtext,
                    ..TextStyle::default()
                },
            );
            return;
        }
        let all_h = notes.len() as f32 * (ROW_H + ROW_GAP) - ROW_GAP;
        self.scroll = self.scroll.clamp(0.0, (all_h - r.h).max(0.0));
        p.push_clip(r);
        for (i, note) in notes.iter().enumerate() {
            let row = RectF {
                y: r.y + i as f32 * (ROW_H + ROW_GAP) - self.scroll,
                h: ROW_H,
                ..r
            };
            if row.y + row.h <= r.y || row.y >= r.y + r.h {
                continue;
            }
            self.list_rows.push((i, row));
            let dragged = self
                .drag
                .is_some_and(|drag| drag.moved && drag.from == i);
            let on = self.selected.as_deref() == Some(note.id.as_str());
            if on {
                p.round_rect(
                    row,
                    8.0,
                    crate::config::Rgba(theme.text.0, theme.text.1, theme.text.2, 0x1C),
                );
            }
            if dragged {
                p.round_rect(
                    row,
                    8.0,
                    crate::config::Rgba(theme.text.0, theme.text.1, theme.text.2, 0x08),
                );
            }
            let color = palette::get(&note.color_key);
            let stripe = RectF {
                x: row.x + 5.0,
                y: row.y + 7.0,
                w: 5.0,
                h: row.h - 14.0,
            };
            p.round_rect(stripe, 2.5, color.background);
            if theme.is_light() {
                p.round_rect_stroke(stripe, 2.5, 1.0, outline);
            }
            let title = if note.title.trim().is_empty() {
                i18n::text(key::STICKY_UNTITLED)
            } else {
                note.title.as_str()
            };
            p.text(
                title,
                RectF {
                    x: row.x + 18.0,
                    y: row.y + 5.0,
                    w: row.w - 28.0,
                    h: 17.0,
                },
                &TextStyle {
                    size: 12.5,
                    weight: if on { 600 } else { 500 },
                    color: if dragged {
                        crate::config::Rgba(theme.text.0, theme.text.1, theme.text.2, 0x38)
                    } else if on {
                        theme.text
                    } else {
                        theme.subtext
                    },
                    ..TextStyle::default()
                },
            );
            let preview = note
                .plain_text
                .split_whitespace()
                .collect::<Vec<_>>()
                .join(" ");
            p.text(
                &preview,
                RectF {
                    x: row.x + 18.0,
                    y: row.y + 25.0,
                    w: row.w - 28.0,
                    h: 15.0,
                },
                &TextStyle {
                    size: 10.5,
                    color: theme.subtext,
                    ..TextStyle::default()
                },
            );
            if let Some(visible) = clip_rect(row, r) {
                hits.push(HitRegion {
                    rect: visible,
                    action: Action::Sticky(StickyAction::Select(note.id.clone())),
                    drag: false,
                });
            }
        }
        if let Some(drag) = self.drag.filter(|drag| drag.moved) {
            if let Some(to) = drag.to.filter(|to| *to != drag.from)
                && let Some((_, target)) = self
                    .list_rows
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
            if let Some(note) = notes.get(drag.from) {
                let ghost = RectF {
                    x: drag.x - drag.grab.0,
                    y: drag.y - drag.grab.1,
                    w: drag.size.0,
                    h: drag.size.1,
                };
                reorder::draw_ghost_box(p, ghost, 8.0, &theme);
                let color = palette::get(&note.color_key);
                let stripe = RectF {
                    x: ghost.x + 5.0,
                    y: ghost.y + 7.0,
                    w: 5.0,
                    h: ghost.h - 14.0,
                };
                p.round_rect(stripe, 2.5, color.background);
                if theme.is_light() {
                    p.round_rect_stroke(stripe, 2.5, 1.0, outline);
                }
                let title = if note.title.trim().is_empty() {
                    i18n::text(key::STICKY_UNTITLED)
                } else {
                    note.title.as_str()
                };
                p.text(
                    title,
                    RectF {
                        x: ghost.x + 18.0,
                        y: ghost.y + 5.0,
                        w: ghost.w - 28.0,
                        h: 17.0,
                    },
                    &TextStyle {
                        size: 12.5,
                        weight: 500,
                        color: crate::config::Rgba(
                            theme.text.0,
                            theme.text.1,
                            theme.text.2,
                            0xC0,
                        ),
                        ..TextStyle::default()
                    },
                );
            }
        }
        p.pop_clip();
    }

    fn draw_colors(
        &mut self,
        p: &mut Painter,
        r: RectF,
        selected: &str,
        compact: bool,
        hits: &mut Vec<HitRegion>,
    ) {
        let theme = p.theme.clone();
        let outline = crate::config::Rgba(theme.text.0, theme.text.1, theme.text.2, 0x30);
        let (side, step) = if compact { (20.0, 24.0) } else { (24.0, 30.0) };
        let mut x = r.x;
        for color in palette::COLORS {
            let swatch = RectF {
                x,
                y: r.y,
                w: side,
                h: side,
            };
            p.round_rect(swatch, 5.0, color.background);
            if color.key.eq_ignore_ascii_case(selected) {
                let border = theme.accent;
                p.round_rect(
                    RectF {
                        x: swatch.x - 2.0,
                        y: swatch.y - 2.0,
                        w: side + 4.0,
                        h: side + 4.0,
                    },
                    8.0,
                    border,
                );
                p.round_rect(swatch, 5.0, color.background);
            }
            if theme.is_light() {
                p.round_rect_stroke(swatch, 5.0, 1.0, outline);
            }
            let hit = RectF {
                x: swatch.x - 2.0,
                y: swatch.y - 2.0,
                w: side + 4.0,
                h: side + 4.0,
            };
            hits.push(HitRegion {
                rect: hit,
                action: Action::Sticky(StickyAction::SetColor(color.key.to_string())),
                drag: false,
            });
            if let Some(tip) = ColorTip::from_key(color.key) {
                self.tips.push(hit, tip);
            }
            x += step;
        }
    }

    fn draw_editor(&mut self, p: &mut Painter, r: RectF, hits: &mut Vec<HitRegion>) {
        let theme = p.theme.clone();
        p.round_rect(
            r,
            12.0,
            crate::config::Rgba(theme.text.0, theme.text.1, theme.text.2, 0x10),
        );
        self.title_rect = RectF::default();
        self.body_rect = RectF::default();
        let Some(id) = self.selected.clone() else {
            p.text(
                i18n::text(key::STICKY_SELECT_PROMPT),
                RectF {
                    x: r.x + PAD,
                    y: r.y + PAD,
                    w: r.w - 2.0 * PAD,
                    h: 20.0,
                },
                &TextStyle {
                    size: 12.0,
                    color: theme.subtext,
                    ..TextStyle::default()
                },
            );
            return;
        };
        let Some(note) = with_store(|store| store.note(&id).cloned()) else {
            return;
        };

        let compact = r.h < 190.0;
        let title_h = if compact { 26.0 } else { TITLE_H };
        let title = RectF {
            x: r.x + PAD,
            y: r.y + if compact { 6.0 } else { 10.0 },
            w: r.w - 2.0 * PAD,
            h: title_h,
        };
        self.title_rect = title;
        p.round_rect(
            title,
            8.0,
            crate::config::Rgba(
                theme.text.0,
                theme.text.1,
                theme.text.2,
                if self.title.active() { 0x1C } else { 0x12 },
            ),
        );
        self.title.draw(
            p,
            RectF {
                x: title.x + 10.0,
                w: title.w - 20.0,
                ..title
            },
            i18n::text(key::STICKY_TITLE_HINT),
            12.5,
        );
        hits.push(HitRegion {
            rect: title,
            action: Action::Sticky(StickyAction::FocusTitle),
            drag: false,
        });

        // Short islands put the colour and one opacity button on the bottom
        // row; the note body gets everything above it.
        let foot_y = if compact {
            r.y + r.h - 28.0
        } else {
            r.y + r.h - FOOT_H - 6.0
        };
        let two_rows = !compact && r.w < 390.0;
        let opacity_y = if compact { foot_y } else { foot_y - 32.0 };
        let color_y = if compact {
            foot_y
        } else if two_rows {
            opacity_y - 30.0
        } else {
            opacity_y
        };
        let body_box = RectF {
            x: r.x + PAD,
            y: title.y + title.h + 8.0,
            w: r.w - 2.0 * PAD,
            h: (color_y - title.y - title.h - 14.0).max(0.0),
        };
        p.round_rect(
            body_box,
            8.0,
            crate::config::Rgba(
                theme.text.0,
                theme.text.1,
                theme.text.2,
                if self.body.keys.active() { 0x1C } else { 0x10 },
            ),
        );
        let body_inner = RectF {
            x: body_box.x + 9.0,
            y: body_box.y + 7.0,
            w: (body_box.w - 18.0).max(0.0),
            h: (body_box.h - 14.0).max(0.0),
        };
        self.body_rect = body_inner;
        self.body
            .draw(p, body_inner, i18n::text(key::STICKY_BODY_HINT), TEXT);
        hits.push(HitRegion {
            rect: body_box,
            action: Action::Sticky(StickyAction::FocusBody),
            drag: false,
        });

        self.draw_colors(
            p,
            RectF {
                x: r.x + PAD,
                y: color_y,
                w: r.w - 2.0 * PAD,
                h: 24.0,
            },
            &note.color_key,
            compact,
            hits,
        );

        if compact {
            let label = format!("{}%", (note.opacity * 100.0).round() as i32);
            let style = TextStyle {
                size: 10.5,
                color: theme.subtext,
                align: Align::Center,
                ..TextStyle::default()
            };
            let w = label_button_width_for(p, &label, &style, 8.0, false);
            let or = RectF {
                x: r.x + r.w - PAD - w,
                y: foot_y,
                w,
                h: 24.0,
            };
            p.round_rect(
                or,
                7.0,
                crate::config::Rgba(theme.text.0, theme.text.1, theme.text.2, 0x10),
            );
            draw_label_button(p, or, &label, &style);
            hits.push(HitRegion {
                rect: or,
                action: Action::Sticky(StickyAction::CycleOpacity),
                drag: false,
            });
        } else {
            // Opacity choices, as the first generation stored them per note.
            let mut x = if two_rows {
                r.x + PAD
            } else {
                r.x + PAD + 6.0 * 30.0 + 8.0
            };
            for (label, opacity) in [("100%", 1.0f32), ("70%", 0.7), ("40%", 0.4)] {
                let on = (note.opacity as f32 - opacity).abs() < 0.05;
                let style = TextStyle {
                    size: 10.5,
                    color: if on { theme.accent } else { theme.subtext },
                    align: Align::Center,
                    ..TextStyle::default()
                };
                let w = label_button_width_for(p, label, &style, 8.0, false);
                let or = RectF {
                    x,
                    y: opacity_y,
                    w,
                    h: 24.0,
                };
                p.round_rect(
                    or,
                    7.0,
                    crate::config::Rgba(
                        theme.text.0,
                        theme.text.1,
                        theme.text.2,
                        if on { 0x26 } else { 0x10 },
                    ),
                );
                draw_label_button(p, or, label, &style);
                hits.push(HitRegion {
                    rect: or,
                    action: Action::Sticky(StickyAction::SetOpacity(opacity)),
                    drag: false,
                });
                x += w + 4.0;
            }
        }

        if !compact {
            let small = TextStyle {
                size: 10.5,
                color: theme.subtext,
                ..TextStyle::default()
            };
            let state = if note.is_deleted {
                i18n::text(key::STICKY_TRASH)
            } else if desktop_is_open(&id) {
                i18n::text(key::STICKY_VISIBLE)
            } else {
                i18n::text(key::STICKY_HIDDEN)
            };
            p.text(
                &format!(
                    "{} · {}",
                    state,
                    note.update_time.get(..16).unwrap_or("").replace('T', " ")
                ),
                RectF {
                    x: r.x + PAD,
                    y: foot_y,
                    w: r.w - 2.0 * PAD,
                    h: FOOT_H,
                },
                &small,
            );
        }
    }
}

fn clip_rect(r: RectF, clip: RectF) -> Option<RectF> {
    let left = r.x.max(clip.x);
    let right = (r.x + r.w).min(clip.x + clip.w);
    let top = r.y.max(clip.y);
    let bottom = (r.y + r.h).min(clip.y + clip.h);
    (right > left && bottom > top).then_some(RectF {
        x: left,
        y: top,
        w: right - left,
        h: bottom - top,
    })
}

/// The editor sits beside the list, below the toolbar, so the toolbar's
/// buttons never cover the title or the note.
fn editor_rect(area: RectF) -> RectF {
    RectF {
        x: area.x + LIST_W + GAP,
        y: area.y + TOOL_H + 6.0,
        w: (area.w - LIST_W - GAP).max(0.0),
        h: (area.h - TOOL_H - 6.0).max(0.0),
    }
}

impl StickyPanel {
    fn list_drop_index_at(&self, x: f32, y: f32) -> Option<usize> {
        if !self.list.contains(x, y) {
            return None;
        }
        let rects: Vec<RectF> = self.list_rows.iter().map(|(_, rect)| *rect).collect();
        let at = reorder::nearest_slot(&rects, x, y, false)?;
        self.list_rows.get(at).map(|(index, _)| *index)
    }
}

impl Panel for StickyPanel {
    fn id(&self) -> PanelId {
        PanelId::Sticky
    }

    fn on_open(&mut self, _ctx: &mut Ctx) {
        self.ensure_loaded();
        if self.selected.is_none() {
            self.select_first();
        }
    }

    fn on_close(&mut self, _ctx: &mut Ctx) {
        self.tips.leave();
        self.title.release();
        self.body.keys.release();
        self.body_pressed = false;
        self.sync_editor();
        self.save(true);
    }

    fn draw(&mut self, p: &mut Painter, area: RectF, hits: &mut Vec<HitRegion>) {
        self.tips.clear();
        self.ensure_loaded();
        self.delete_armed = self
            .delete_armed
            .filter(|at| at.elapsed().as_millis() < DELETE_AGAIN_MS);
        self.save(false);
        let toolbar = RectF { h: TOOL_H, ..area };
        self.draw_toolbar(p, toolbar, hits);
        let list = RectF {
            x: area.x,
            y: area.y + TOOL_H + 6.0,
            w: LIST_W,
            h: (area.h - TOOL_H - 6.0).max(0.0),
        };
        self.draw_list(p, list, hits);
        let editor = editor_rect(area);
        self.draw_editor(p, editor, hits);
    }

    fn on_action(&mut self, action: &Action, ctx: &mut Ctx) -> bool {
        let Action::Sticky(action) = action else {
            return false;
        };
        self.ensure_loaded();
        match action {
            StickyAction::Select(id) => {
                self.sync_editor();
                self.save(true);
                self.select(Some(id.clone()));
            }
            StickyAction::New => self.new_note(ctx),
            StickyAction::TogglePin => {
                self.sync_editor();
                self.save(true);
                if let Some(id) = self.selected.clone() {
                    if desktop_is_open(&id) {
                        hide_note(&id);
                    } else {
                        show_note(&id);
                    }
                }
            }
            StickyAction::Hide => {
                if let Some(id) = self.selected.clone() {
                    hide_note(&id);
                }
            }
            StickyAction::Delete => self.delete_or_purge(false),
            StickyAction::Purge => self.delete_or_purge(true),
            StickyAction::Restore => {
                if let Some(id) = self.selected.clone() {
                    with_store(|store| {
                        store.restore_note(&id);
                        let _ = store.save();
                    });
                    self.select(Some(id));
                }
            }
            StickyAction::SetColor(color) => {
                if let Some(id) = self.selected.clone() {
                    with_store(|store| {
                        store.set_note_color(&id, color);
                        let _ = store.save();
                    });
                    if desktop_is_open(&id) {
                        sync_note(&id);
                    }
                }
            }
            StickyAction::SetOpacity(opacity) => {
                if let Some(id) = self.selected.clone() {
                    with_store(|store| {
                        store.set_note_opacity(&id, *opacity as f64);
                        let _ = store.save();
                    });
                    if desktop_is_open(&id) {
                        sync_note(&id);
                    }
                }
            }
            StickyAction::CycleOpacity => {
                if let Some(id) = self.selected.clone() {
                    let current =
                        with_store(|store| store.note(&id).map(|note| note.opacity).unwrap_or(1.0));
                    let next = if current > 0.95 {
                        0.7
                    } else if current > 0.55 {
                        0.4
                    } else {
                        1.0
                    };
                    with_store(|store| {
                        store.set_note_opacity(&id, next);
                        let _ = store.save();
                    });
                    if desktop_is_open(&id) {
                        sync_note(&id);
                    }
                }
            }
            StickyAction::FocusTitle => self.focus_title(ctx.hwnd),
            StickyAction::FocusBody => self.focus_body(ctx.hwnd),
            StickyAction::Filter(filter) => {
                self.sync_editor();
                self.save(true);
                self.filter = *filter;
                self.select_first();
            }
        }
        true
    }

    fn on_event(&mut self, event: &AppEvent, _ctx: &mut Ctx) -> bool {
        matches!(event, AppEvent::TimerTick) && self.check_reminders()
    }

    fn background_tick_ms(&self) -> Option<u32> {
        // Sticky reminders must fire with the pocket closed too.
        Some(30_000)
    }

    fn take_popups(&mut self) -> Vec<PopupKind> {
        std::mem::take(&mut self.popups)
    }

    fn on_char(&mut self, c: char, ctx: &mut Ctx) -> bool {
        match self.active_focus() {
            Focus::None => false,
            Focus::Title => {
                match c {
                    '\u{1b}' => self.title.release(),
                    '\r' => self.focus_body(ctx.hwnd),
                    _ => {
                        self.title.on_char(c, ctx.hwnd);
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
        if key == VK_ESCAPE && self.drag.take().is_some() {
            return true;
        }
        match self.active_focus() {
            Focus::None => false,
            Focus::Title => {
                let handled = self.title.on_key(key);
                if handled {
                    self.sync_editor();
                }
                handled
            }
            Focus::Body => {
                let handled = self.body.on_key(key);
                if handled {
                    self.sync_editor();
                }
                handled
            }
        }
    }

    fn on_press(&mut self, x: f32, y: f32, ctx: &mut Ctx) -> bool {
        if self.filter == StickyFilter::All
            && self.list.contains(x, y)
            && let Some(&(index, rect)) = self
                .list_rows
                .iter()
                .find(|(_, rect)| rect.contains(x, y))
        {
            self.drag = Some(ReorderDrag::new(index, x, y, rect));
            return true;
        }
        if self.selected.is_some() && self.body.press(x, y) {
            self.body_pressed = true;
            self.focus_body(ctx.hwnd);
            return true;
        }
        self.body_pressed = false;
        if self.title_rect.contains(x, y) {
            self.focus_title(ctx.hwnd);
            self.title.press(x, y);
            self.title_pressed = true;
            return true;
        }
        self.title_pressed = false;
        false
    }

    fn on_press_move(&mut self, x: f32, y: f32) {
        if self.drag.is_some() {
            let to = self.list_drop_index_at(x, y);
            if let Some(drag) = self.drag.as_mut() {
                drag.follow(x, y, to);
            }
            return;
        }
        if self.body_pressed {
            self.body.drag(x, y);
        } else if self.title_pressed {
            self.title.drag(x, y);
        }
    }

    fn on_press_end(&mut self, x: f32, y: f32, _ctx: &mut Ctx) -> bool {
        let Some(drag) = self.drag.take() else {
            return false;
        };
        if !drag.moved {
            if let Some(&(index, _)) = self
                .list_rows
                .iter()
                .find(|(_, rect)| rect.contains(x, y))
            {
                let notes = self.shown();
                if let Some(note) = notes.get(index) {
                    self.sync_editor();
                    self.save(true);
                    self.select(Some(note.id.clone()));
                }
            }
            return true;
        }
        if let Some(to) = self.list_drop_index_at(x, y) {
            self.sync_editor();
            if with_store(|store| store.reorder_live(drag.from, to)) {
                self.dirty = true;
                self.save(true);
            }
        }
        true
    }

    fn on_hover(&mut self, x: f32, y: f32, _ctx: &mut Ctx) -> bool {
        self.over_list = self.list.contains(x, y);
        self.over_body = self.body_rect.contains(x, y);
        let mut changed = false;
        changed |= self.tips.hover(x, y);
        changed
    }

    fn on_leave(&mut self) -> bool {
        let mut changed = false;
        changed |= self.tips.leave();
        changed
    }

    fn hover_tooltip(&self, p: &Painter, max_w: f32) -> Option<MeasuredTooltip> {
        if self.drag.is_some() {
            return None;
        }
        let tip = self.tips.current()?;
        measure_label(p, i18n::text(tip.label_key()), max_w)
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

    fn caret_rect(&self) -> Option<RectF> {
        match self.active_focus() {
            Focus::None => None,
            Focus::Title => self.title.caret_rect(),
            Focus::Body => self.body.caret_rect(),
        }
    }

    fn holds_open(&self) -> bool {
        self.title.has_keyboard() || self.body.keys.has_keyboard() || self.drag.is_some()
    }

    fn tick_ms(&self) -> Option<u32> {
        (self.dirty || self.delete_armed.is_some()).then_some(100)
    }
}

impl Drop for StickyPanel {
    fn drop(&mut self) {
        self.sync_editor();
        self.save(true);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_color_swatch_tip_translates() {
        for tip in [
            ColorTip::Yellow,
            ColorTip::Blue,
            ColorTip::Green,
            ColorTip::Pink,
            ColorTip::Purple,
            ColorTip::White,
        ] {
            let key = tip.label_key();
            for language in [
                crate::i18n::Language::Ja,
                crate::i18n::Language::En,
                crate::i18n::Language::Ko,
            ] {
                let text = crate::i18n::text_in(language, key);
                assert!(!text.is_empty(), "{key} {language:?}");
                assert_ne!(text, key, "{key} {language:?}");
            }
        }
        assert_eq!(ColorTip::from_key("yellow"), Some(ColorTip::Yellow));
        assert_eq!(ColorTip::from_key("BLUE"), Some(ColorTip::Blue));
        assert!(ColorTip::from_key("orange").is_none());
    }

    #[test]
    fn a_new_panel_has_no_selection() {
        let panel = StickyPanel::new();
        assert!(panel.selected.is_none());
        assert_eq!(panel.filter, StickyFilter::All);
    }

    #[test]
    fn the_editor_starts_below_the_toolbar_at_default_and_minimum_sizes() {
        for (w, h) in [(900.0, 500.0), (520.0, 200.0)] {
            let area = RectF {
                x: 0.0,
                y: 0.0,
                w,
                h,
            };
            let editor = editor_rect(area);
            let toolbar = RectF { h: TOOL_H, ..area };
            assert!(editor.y >= toolbar.y + toolbar.h, "{w}x{h}");
            let title_y = editor.y + if editor.h < 190.0 { 6.0 } else { 10.0 };
            assert!(title_y >= toolbar.y + toolbar.h, "{w}x{h}");
            assert!(editor.x + editor.w <= area.x + area.w, "{w}x{h}");
            assert!(editor.y + editor.h <= area.y + area.h, "{w}x{h}");
        }
    }

    #[test]
    fn picture_sticky() {
        let store = crate::sticky::StickyStore::parse(
            "StickyNoteDataList:\n  note-1:\n    ID: note-1\n    Title: Shopping\n    PlainText: milk and eggs\n    ColorKey: Blue\n    IsVisible: true\n",
        )
        .unwrap();
        crate::sticky::use_test_store(store);
        let mut panel = StickyPanel::new();
        crate::ui::painter::shot::tab(PanelId::Sticky, |p, area, hits| panel.draw(p, area, hits));
    }
}
