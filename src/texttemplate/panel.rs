//! Text templates: search, categories, a small editor and copy/insert.
//!
//! General templates have a body; mail templates add To/CC/BCC/subject.
//! `{TODAY:...}` and friends are expanded when copying or inserting, and the
//! number of tags that could not be expanded is shown.

use std::time::{Duration, Instant};

use windows::Win32::Foundation::HWND;
use windows::Win32::UI::Input::KeyboardAndMouse::{VIRTUAL_KEY, VK_ESCAPE};

use super::{TemplateKind, TextTemplateStore};
use crate::clipboard::panel::tick_ms;
use crate::clipboard::watch::{self, Payload};
use crate::config::Rgba;
use crate::events::AppEvent;
use crate::i18n::{self, key};
use crate::layout::RectF;
use crate::log;
use crate::panels::{Ctx, Panel, PanelId};
use crate::ui::field::Field;
use crate::ui::hit::{Action, HitRegion};
use crate::ui::painter::{Align, Painter, TextStyle, draw_label_button, label_button_width_for};
use crate::ui::textbox::TextBox;
use crate::ui::reorder::{self, ReorderDrag};
use crate::ui::tooltip::{IconTips, MeasuredTooltip, measure_label};

const LIST_W: f32 = 200.0;
const GAP: f32 = 10.0;
const SEARCH_H: f32 = 30.0;
const FILTER_H: f32 = 24.0;
const ROW_H: f32 = 44.0;
const ROW_GAP: f32 = 4.0;
const PAD: f32 = 10.0;
const NAME_H: f32 = 28.0;
const FIELD_H: f32 = 26.0;
const FOOT_H: f32 = 26.0;
const TEXT: f32 = 13.0;
const SAVE_MS: u64 = 800;
const COPIED_MS: u64 = 1800;
const DELETE_AGAIN: Duration = Duration::from_secs(3);

const DANGER: Rgba = Rgba(0xFF, 0x6B, 0x62, 0xFF);
const DANGER_ON_LIGHT: Rgba = Rgba(0xB3, 0x26, 0x1E, 0xFF);

fn danger_color(theme: &crate::config::Theme) -> Rgba {
    if theme.is_light() { DANGER_ON_LIGHT } else { DANGER }
}
const GLYPH_ADD: char = '\u{E710}';
const GLYPH_SEARCH: char = '\u{E721}';

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Slot {
    To,
    Cc,
    Bcc,
    Subject,
    Body,
}

impl Slot {
    fn key(self) -> &'static str {
        match self {
            Slot::To => super::FIELD_TO,
            Slot::Cc => super::FIELD_CC,
            Slot::Bcc => super::FIELD_BCC,
            Slot::Subject => super::FIELD_SUBJECT,
            Slot::Body => super::FIELD_BODY,
        }
    }

    fn label(self) -> &'static str {
        match self {
            Slot::To => i18n::text(key::TEXT_TEMPLATE_TO),
            Slot::Cc => i18n::text(key::TEXT_TEMPLATE_CC),
            Slot::Bcc => i18n::text(key::TEXT_TEMPLATE_BCC),
            Slot::Subject => i18n::text(key::TEXT_TEMPLATE_SUBJECT),
            Slot::Body => i18n::text(key::TEXT_TEMPLATE_BODY),
        }
    }

    /// The fixed header the first generation puts in a full mail copy.
    fn mail_header(self) -> &'static str {
        match self {
            Slot::To => "To",
            Slot::Cc => "CC",
            Slot::Bcc => "BCC",
            Slot::Subject => "Subject",
            Slot::Body => "",
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum TextTemplateAction {
    Open(String),
    NewGeneral,
    NewMail,
    Delete,
    FocusSearch,
    FocusName,
    FocusTags,
    Focus(Slot),
    SetKind(TemplateKind),
    SetCategory(Option<TemplateKind>),
    CopyField(Slot),
    CopyFull,
    Insert,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Focus {
    None,
    Search,
    Name,
    Tags,
    To,
    Cc,
    Bcc,
    Subject,
    Body,
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum TemplateTip {
    New,
}

fn template_tip_key(tip: TemplateTip) -> &'static str {
    match tip {
        TemplateTip::New => key::TEXT_TEMPLATE_NEW,
    }
}

pub struct TextTemplatePanel {
    store: TextTemplateStore,
    loaded: bool,
    selected: Option<String>,
    kind: TemplateKind,
    category: Option<TemplateKind>,
    search: Field,
    name: Field,
    tags: Field,
    to: Field,
    cc: Field,
    bcc: Field,
    subject: Field,
    body: TextBox,
    body_pressed: bool,
    field_pressed: bool,
    scroll: f32,
    list: RectF,
    search_rect: RectF,
    name_rect: RectF,
    tags_rect: RectF,
    to_rect: RectF,
    cc_rect: RectF,
    bcc_rect: RectF,
    subject_rect: RectF,
    body_rect: RectF,
    copy_body_rect: RectF,
    over_list: bool,
    /// Visible template rows by their index in `shown()`.
    list_rows: Vec<(usize, RectF)>,
    drag: Option<ReorderDrag>,
    over_body: bool,
    fields_scroll: f32,
    fields_max: f32,
    fields_area: RectF,
    over_fields: bool,
    dirty: bool,
    saved_at: u64,
    copied_at: Option<u64>,
    copied_ok: bool,
    status: String,
    delete_armed: Option<Instant>,
    /// Icon buttons drawn this frame, for tooltips.
    tips: IconTips<TemplateTip>,
}

impl TextTemplatePanel {
    pub fn new() -> Self {
        TextTemplatePanel {
            store: TextTemplateStore::default(),
            loaded: false,
            selected: None,
            kind: TemplateKind::General,
            category: None,
            search: Field::default().with_max(200),
            name: Field::default().with_max(160),
            tags: Field::default().with_max(300),
            to: Field::default().with_max(600),
            cc: Field::default().with_max(600),
            bcc: Field::default().with_max(600),
            subject: Field::default().with_max(300),
            body: TextBox::default(),
            body_pressed: false,
            field_pressed: false,
            scroll: 0.0,
            list: RectF::default(),
            search_rect: RectF::default(),
            name_rect: RectF::default(),
            tags_rect: RectF::default(),
            to_rect: RectF::default(),
            cc_rect: RectF::default(),
            bcc_rect: RectF::default(),
            subject_rect: RectF::default(),
            body_rect: RectF::default(),
            copy_body_rect: RectF::default(),
            over_list: false,
            list_rows: Vec::new(),
            drag: None,
            over_body: false,
            fields_scroll: 0.0,
            fields_max: 0.0,
            fields_area: RectF::default(),
            over_fields: false,
            dirty: false,
            saved_at: 0,
            copied_at: None,
            copied_ok: false,
            status: String::new(),
            delete_armed: None,
            tips: IconTips::default(),
        }
    }

    fn load(&mut self) {
        self.store = TextTemplateStore::load(TextTemplateStore::file_path());
        self.loaded = true;
        self.migrate_snippets();
        let first = self.store.templates().first().map(|t| t.id().to_string());
        self.select(first);
    }

    fn migrate_snippets(&mut self) -> bool {
        self.store
            .migrate_snippets(&TextTemplateStore::snippet_file_path())
    }

    /// An import can put Config\SnippetSetting.yaml in place while the app
    /// is running, after this panel was first opened.
    fn recheck_snippets(&mut self) {
        if self.migrate_snippets() && self.selected.is_none() {
            let first = self.store.templates().first().map(|t| t.id().to_string());
            self.select(first);
        }
    }

    fn select(&mut self, id: Option<String>) {
        self.selected = id;
        self.delete_armed = None;
        self.fields_scroll = 0.0;
        let Some(template) = self
            .selected
            .as_deref()
            .and_then(|id| self.store.template(id))
        else {
            self.kind = TemplateKind::General;
            self.name.text.clear();
            self.tags.text.clear();
            self.to.text.clear();
            self.cc.text.clear();
            self.bcc.text.clear();
            self.subject.text.clear();
            self.body.set("");
            return;
        };
        self.kind = template.kind();
        self.name.text = template.name().to_string();
        self.tags.text = template.tags().join(", ");
        self.to.text = template.field_value(super::FIELD_TO);
        self.cc.text = template.field_value(super::FIELD_CC);
        self.bcc.text = template.field_value(super::FIELD_BCC);
        self.subject.text = template.field_value(super::FIELD_SUBJECT);
        self.body.set(&template.field_value(super::FIELD_BODY));
    }

    fn sync_editor(&mut self) {
        let Some(id) = self.selected.clone() else {
            return;
        };
        let Some(template) = self.store.template_mut(&id) else {
            return;
        };
        let mut changed = template.name() != self.name.text.trim();
        template.set_name(self.name.text.trim());
        let tags = super::parse_tags(&self.tags.text);
        if template.tags() != tags {
            changed = true;
            template.set_tags(&tags);
        }
        if template.kind() != self.kind {
            changed = true;
            template.set_kind(self.kind);
        }
        for (key, value) in [
            (super::FIELD_TO, self.to.text.as_str()),
            (super::FIELD_CC, self.cc.text.as_str()),
            (super::FIELD_BCC, self.bcc.text.as_str()),
            (super::FIELD_SUBJECT, self.subject.text.as_str()),
            (super::FIELD_BODY, self.body.text()),
        ] {
            if template.field_value(key) != value {
                changed = true;
                template.set_field_value(key, value);
            }
        }
        if changed {
            template.touch();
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
            Err(e) => log::debug(&format!("keeping the text templates failed: {e}")),
        }
    }

    fn release_all(&mut self) {
        self.search.release();
        self.name.release();
        self.tags.release();
        self.to.release();
        self.cc.release();
        self.bcc.release();
        self.subject.release();
        self.body.keys.release();
    }

    fn focus(&mut self, which: Focus, hwnd: HWND) {
        self.release_all();
        match which {
            Focus::Search => self.search.focus(hwnd),
            Focus::Name => self.name.focus(hwnd),
            Focus::Tags => self.tags.focus(hwnd),
            Focus::To => self.to.focus(hwnd),
            Focus::Cc => self.cc.focus(hwnd),
            Focus::Bcc => self.bcc.focus(hwnd),
            Focus::Subject => self.subject.focus(hwnd),
            Focus::Body => self.body.keys.focus(hwnd),
            Focus::None => {}
        }
    }

    fn active_focus(&self) -> Focus {
        if self.body.keys.active() {
            Focus::Body
        } else if self.subject.active() {
            Focus::Subject
        } else if self.bcc.active() {
            Focus::Bcc
        } else if self.cc.active() {
            Focus::Cc
        } else if self.to.active() {
            Focus::To
        } else if self.tags.active() {
            Focus::Tags
        } else if self.name.active() {
            Focus::Name
        } else if self.search.active() {
            Focus::Search
        } else {
            Focus::None
        }
    }

    fn field_mut(&mut self, which: Focus) -> Option<&mut Field> {
        match which {
            Focus::Search => Some(&mut self.search),
            Focus::Name => Some(&mut self.name),
            Focus::Tags => Some(&mut self.tags),
            Focus::To => Some(&mut self.to),
            Focus::Cc => Some(&mut self.cc),
            Focus::Bcc => Some(&mut self.bcc),
            Focus::Subject => Some(&mut self.subject),
            Focus::None | Focus::Body => None,
        }
    }

    fn new_template(&mut self, kind: TemplateKind, ctx: &mut Ctx) {
        self.sync_editor();
        let name = match kind {
            TemplateKind::General => i18n::text(key::TEXT_TEMPLATE_DEFAULT_NAME),
            TemplateKind::Mail => i18n::text(key::TEXT_TEMPLATE_DEFAULT_MAIL),
        };
        let id = self.store.add(kind, name);
        self.dirty = true;
        self.save(true);
        self.select(Some(id));
        self.focus(Focus::Name, ctx.hwnd);
        self.scroll = 0.0;
    }

    fn delete_selected(&mut self) {
        let Some(id) = self.selected.clone() else {
            return;
        };
        if self
            .delete_armed
            .is_some_and(|at| at.elapsed() < DELETE_AGAIN)
        {
            self.delete_armed = None;
            self.store.remove(&id);
            self.dirty = true;
            self.save(true);
            let first = self.store.templates().first().map(|t| t.id().to_string());
            self.select(first);
        } else {
            self.delete_armed = Some(Instant::now());
        }
    }

    fn copy_text(&mut self, text: String, unresolved: usize, ctx: &mut Ctx) -> bool {
        // Windows' paste targets like CRLF best.
        let text = text.replace("\r\n", "\n").replace('\n', "\r\n");
        self.copied_at = Some(tick_ms());
        match watch::write(ctx.hwnd, Payload::Text(&text)) {
            Ok(()) => {
                self.copied_ok = true;
                self.status = if unresolved > 0 {
                    format!(
                        "{} ({} {})",
                        i18n::text(key::TEXT_TEMPLATE_COPIED),
                        unresolved,
                        i18n::text(key::TEXT_TEMPLATE_UNRESOLVED)
                    )
                } else {
                    i18n::text(key::TEXT_TEMPLATE_COPIED).to_string()
                };
                true
            }
            Err(e) => {
                self.copied_ok = false;
                self.status = i18n::text(key::TEXT_TEMPLATE_COPY_FAILED).to_string();
                log::debug(&format!("copying a text template failed: {e}"));
                false
            }
        }
    }

    fn copy_field(&mut self, slot: Slot, ctx: &mut Ctx) {
        self.sync_editor();
        let Some(template) = self
            .selected
            .as_deref()
            .and_then(|id| self.store.template(id))
        else {
            return;
        };
        let raw = template.field_value(slot.key());
        let expanded = super::expand_now(&raw);
        let field = template
            .fields()
            .into_iter()
            .find(|field| field.key().eq_ignore_ascii_case(slot.key()));
        let text = if field.is_some_and(|field| field.is_list()) {
            super::format_list(&expanded.text)
        } else {
            expanded.text
        };
        self.copy_text(text, expanded.unresolved, ctx);
    }

    fn full_text(&mut self) -> Option<(String, usize)> {
        self.sync_editor();
        let template = self
            .selected
            .as_deref()
            .and_then(|id| self.store.template(id))?;
        if template.kind() == TemplateKind::Mail {
            let mut text = String::new();
            let mut unresolved = 0;
            for slot in [Slot::To, Slot::Cc, Slot::Bcc, Slot::Subject] {
                let expanded = super::expand_now(&template.field_value(slot.key()));
                unresolved += expanded.unresolved;
                text.push_str(slot.mail_header());
                text.push_str(": ");
                if slot == Slot::Subject {
                    text.push_str(&expanded.text);
                } else {
                    text.push_str(&super::format_list(&expanded.text));
                }
                text.push_str("\r\n");
            }
            let body = super::expand_now(&template.field_value(super::FIELD_BODY));
            unresolved += body.unresolved;
            text.push_str("\r\n");
            text.push_str(&body.text);
            Some((text, unresolved))
        } else {
            let body = super::expand_now(&template.field_value(super::FIELD_BODY));
            Some((body.text, body.unresolved))
        }
    }

    fn copy_full(&mut self, ctx: &mut Ctx) -> bool {
        let Some((text, unresolved)) = self.full_text() else {
            return false;
        };
        self.copy_text(text, unresolved, ctx)
    }

    fn insert(&mut self, ctx: &mut Ctx) {
        let Some((text, unresolved)) = self.full_text() else {
            return;
        };
        if !self.copy_text(text, unresolved, ctx) {
            return;
        }
        self.status = i18n::text(key::TEXT_TEMPLATE_INSERTED).to_string();
        ctx.tx.send(AppEvent::CloseIsland);
        std::thread::spawn(|| {
            std::thread::sleep(std::time::Duration::from_millis(180));
            crate::clipboard::watch::send_paste();
        });
    }

    fn shown(&self) -> Vec<(String, String, String)> {
        self.store
            .shown(&self.search.text, self.category)
            .into_iter()
            .map(|template| {
                let name = if template.name().trim().is_empty() {
                    i18n::text(key::TEXT_TEMPLATE_UNTITLED).to_string()
                } else {
                    template.name().to_string()
                };
                let mut detail = template.kind().label().to_string();
                let tags = template.tags();
                if !tags.is_empty() {
                    detail.push_str("  ");
                    detail.push_str(&tags.join(", "));
                }
                (template.id().to_string(), name, detail)
            })
            .collect()
    }

    fn draw_search(&mut self, p: &mut Painter, area: RectF, hits: &mut Vec<HitRegion>) {
        let theme = p.theme.clone();
        let add_w = 30.0;
        let mail_label = i18n::text(key::TEXT_TEMPLATE_KIND_MAIL);
        let mail_style = TextStyle {
            size: 10.0,
            color: theme.accent,
            align: Align::Center,
            ..TextStyle::default()
        };
        let mail_w = label_button_width_for(p, mail_label, &mail_style, 8.0, false);
        let search = RectF {
            x: area.x,
            y: area.y,
            w: (area.w - add_w - mail_w - 8.0).max(40.0),
            h: SEARCH_H,
        };
        self.search_rect = search;
        p.round_rect(
            search,
            search.h / 2.0,
            faint(theme.text, if self.search.active() { 0x22 } else { 0x12 }),
        );
        p.icon(
            GLYPH_SEARCH,
            RectF {
                x: search.x + 7.0,
                w: 18.0,
                ..search
            },
            11.0,
            theme.subtext,
        );
        self.search.draw(
            p,
            RectF {
                x: search.x + 28.0,
                w: search.w - 36.0,
                ..search
            },
            i18n::text(key::TEXT_TEMPLATE_SEARCH),
            12.0,
        );
        hits.push(HitRegion {
            rect: search,
            action: Action::TextTemplate(TextTemplateAction::FocusSearch),
            drag: false,
        });
        let add = RectF {
            x: search.x + search.w + 4.0,
            y: area.y,
            w: add_w,
            h: SEARCH_H,
        };
        p.round_rect(add, add.h / 2.0, faint(theme.text, 0x1C));
        p.icon(GLYPH_ADD, add, 12.0, theme.accent);
        hits.push(HitRegion {
            rect: add,
            action: Action::TextTemplate(TextTemplateAction::NewGeneral),
            drag: false,
        });
        self.tips.push(add, TemplateTip::New);
        let mail = RectF {
            x: add.x + add.w + 4.0,
            y: area.y,
            w: mail_w,
            h: SEARCH_H,
        };
        p.round_rect(mail, mail.h / 2.0, faint(theme.text, 0x1C));
        draw_label_button(p, mail, mail_label, &mail_style);
        hits.push(HitRegion {
            rect: mail,
            action: Action::TextTemplate(TextTemplateAction::NewMail),
            drag: false,
        });

        let y = area.y + SEARCH_H + 6.0;
        let mut x = area.x;
        for (category, label) in [
            (None, key::TEXT_TEMPLATE_CATEGORY_ALL),
            (Some(TemplateKind::General), key::TEXT_TEMPLATE_KIND_GENERAL),
            (Some(TemplateKind::Mail), key::TEXT_TEMPLATE_KIND_MAIL),
        ] {
            let on = self.category == category;
            let style = TextStyle {
                size: 10.5,
                weight: if on { 600 } else { 400 },
                color: if on { theme.accent } else { theme.subtext },
                align: Align::Center,
                ..TextStyle::default()
            };
            let label = i18n::text(label);
            let w = label_button_width_for(p, label, &style, 8.0, false);
            let rect = RectF {
                x,
                y,
                w,
                h: FILTER_H,
            };
            p.round_rect(
                rect,
                rect.h / 2.0,
                faint(theme.text, if on { 0x2A } else { 0x10 }),
            );
            draw_label_button(p, rect, label, &style);
            hits.push(HitRegion {
                rect,
                action: Action::TextTemplate(TextTemplateAction::SetCategory(category)),
                drag: false,
            });
            x += w + 4.0;
        }
    }

    fn list_drop_index_at(&self, x: f32, y: f32) -> Option<usize> {
        if !self.list.contains(x, y) {
            return None;
        }
        let rects: Vec<RectF> = self.list_rows.iter().map(|(_, rect)| *rect).collect();
        let at = reorder::nearest_slot(&rects, x, y, false)?;
        self.list_rows.get(at).map(|(index, _)| *index)
    }

    fn draw_list(&mut self, p: &mut Painter, area: RectF, hits: &mut Vec<HitRegion>) {
        self.list = area;
        self.list_rows.clear();
        let theme = p.theme.clone();
        let items = self.shown();
        if items.is_empty() {
            self.scroll = 0.0;
            let message = if self.store.is_empty() {
                key::TEXT_TEMPLATE_EMPTY
            } else {
                key::TEXT_TEMPLATE_NO_MATCH
            };
            p.text(
                i18n::text(message),
                RectF { h: 20.0, ..area },
                &TextStyle {
                    size: 11.5,
                    color: theme.subtext,
                    ..TextStyle::default()
                },
            );
            return;
        }
        let all_h = items.len() as f32 * (ROW_H + ROW_GAP) - ROW_GAP;
        self.scroll = self.scroll.clamp(0.0, (all_h - area.h).max(0.0));
        p.push_clip(area);
        for (i, (id, name, detail)) in items.iter().enumerate() {
            let row = RectF {
                y: area.y + i as f32 * (ROW_H + ROW_GAP) - self.scroll,
                h: ROW_H,
                ..area
            };
            if row.y + row.h <= area.y || row.y >= area.y + area.h {
                continue;
            }
            self.list_rows.push((i, row));
            let dragged = self
                .drag
                .is_some_and(|drag| drag.moved && drag.from == i);
            let on = self.selected.as_deref() == Some(id.as_str());
            if on {
                p.round_rect(row, 8.0, faint(theme.text, 0x1C));
            }
            if dragged {
                p.round_rect(row, 8.0, faint(theme.text, 0x08));
            }
            p.text(
                name,
                RectF {
                    x: row.x + 9.0,
                    y: row.y + 5.0,
                    w: row.w - 18.0,
                    h: 17.0,
                },
                &TextStyle {
                    size: 12.0,
                    weight: if on { 600 } else { 500 },
                    color: if dragged {
                        faint(if on { theme.text } else { theme.subtext }, 0x38)
                    } else if on {
                        theme.text
                    } else {
                        theme.subtext
                    },
                    ..TextStyle::default()
                },
            );
            p.text(
                detail,
                RectF {
                    x: row.x + 9.0,
                    y: row.y + 24.0,
                    w: row.w - 18.0,
                    h: 15.0,
                },
                &TextStyle {
                    size: 10.0,
                    color: if dragged {
                        faint(theme.subtext, 0x38)
                    } else {
                        theme.subtext
                    },
                    ..TextStyle::default()
                },
            );
            if let Some(visible) = clip_rect(row, area) {
                hits.push(HitRegion {
                    rect: visible,
                    action: Action::TextTemplate(TextTemplateAction::Open(id.clone())),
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
            if let Some((_, name, detail)) = items.get(drag.from) {
                let ghost = RectF {
                    x: drag.x - drag.grab.0,
                    y: drag.y - drag.grab.1,
                    w: drag.size.0,
                    h: drag.size.1,
                };
                reorder::draw_ghost_box(p, ghost, 8.0, &theme);
                p.text(
                    name,
                    RectF {
                        x: ghost.x + 9.0,
                        y: ghost.y + 5.0,
                        w: ghost.w - 18.0,
                        h: 17.0,
                    },
                    &TextStyle {
                        size: 12.0,
                        weight: 500,
                        color: faint(theme.text, 0xC0),
                        ..TextStyle::default()
                    },
                );
                p.text(
                    detail,
                    RectF {
                        x: ghost.x + 9.0,
                        y: ghost.y + 24.0,
                        w: ghost.w - 18.0,
                        h: 15.0,
                    },
                    &TextStyle {
                        size: 10.0,
                        color: faint(theme.subtext, 0xC0),
                        ..TextStyle::default()
                    },
                );
            }
        }
        p.pop_clip();
    }

    fn draw_editor(&mut self, p: &mut Painter, area: RectF, hits: &mut Vec<HitRegion>) {
        let theme = p.theme.clone();
        p.round_rect(area, 12.0, faint(theme.text, 0x10));
        self.name_rect = RectF::default();
        self.tags_rect = RectF::default();
        self.to_rect = RectF::default();
        self.cc_rect = RectF::default();
        self.bcc_rect = RectF::default();
        self.subject_rect = RectF::default();
        self.body_rect = RectF::default();
        self.copy_body_rect = RectF::default();
        let Some(id) = self.selected.clone() else {
            p.text(
                i18n::text(key::TEXT_TEMPLATE_EMPTY),
                RectF {
                    x: area.x + PAD,
                    y: area.y + PAD,
                    w: area.w - 2.0 * PAD,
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
        if self.store.template(&id).is_none() {
            return;
        }
        let name = RectF {
            x: area.x + PAD,
            y: area.y + 8.0,
            w: area.w - 2.0 * PAD,
            h: NAME_H,
        };
        self.name_rect = name;
        p.round_rect(
            name,
            8.0,
            faint(theme.text, if self.name.active() { 0x1C } else { 0x12 }),
        );
        self.name.draw(
            p,
            RectF {
                x: name.x + 9.0,
                w: name.w - 18.0,
                ..name
            },
            i18n::text(key::TEXT_TEMPLATE_NAME_HINT),
            12.5,
        );
        hits.push(HitRegion {
            rect: name,
            action: Action::TextTemplate(TextTemplateAction::FocusName),
            drag: false,
        });

        let kind_y = name.y + name.h + 6.0;
        let mut kx = area.x + PAD;
        for (kind, label) in [
            (TemplateKind::General, key::TEXT_TEMPLATE_KIND_GENERAL),
            (TemplateKind::Mail, key::TEXT_TEMPLATE_KIND_MAIL),
        ] {
            let on = self.kind == kind;
            let style = TextStyle {
                size: 10.5,
                weight: if on { 600 } else { 400 },
                color: if on { theme.accent } else { theme.subtext },
                align: Align::Center,
                ..TextStyle::default()
            };
            let label = i18n::text(label);
            let w = label_button_width_for(p, label, &style, 8.0, false);
            let rect = RectF {
                x: kx,
                y: kind_y,
                w,
                h: FILTER_H,
            };
            p.round_rect(
                rect,
                rect.h / 2.0,
                faint(theme.text, if on { 0x2A } else { 0x10 }),
            );
            draw_label_button(p, rect, label, &style);
            hits.push(HitRegion {
                rect,
                action: Action::TextTemplate(TextTemplateAction::SetKind(kind)),
                drag: false,
            });
            kx += w + 4.0;
        }
        let tags = RectF {
            x: kx + 4.0,
            y: kind_y,
            w: (area.x + area.w - PAD - kx - 4.0).max(40.0),
            h: FILTER_H,
        };
        self.tags_rect = tags;
        p.round_rect(
            tags,
            8.0,
            faint(theme.text, if self.tags.active() { 0x1C } else { 0x12 }),
        );
        self.tags.draw(
            p,
            RectF {
                x: tags.x + 8.0,
                w: tags.w - 16.0,
                ..tags
            },
            i18n::text(key::TEXT_TEMPLATE_TAGS_HINT),
            11.0,
        );
        hits.push(HitRegion {
            rect: tags,
            action: Action::TextTemplate(TextTemplateAction::FocusTags),
            drag: false,
        });

        let foot_y = area.y + area.h - FOOT_H - 6.0;
        let compact = area.h < 230.0;
        let middle_top = kind_y + FILTER_H + 8.0;
        let middle_bottom = foot_y - 6.0;
        let middle_h = (middle_bottom - middle_top).max(0.0);
        self.fields_area = RectF {
            x: area.x + PAD,
            y: middle_top,
            w: area.w - 2.0 * PAD,
            h: middle_h,
        };
        let mail = self.kind == TemplateKind::Mail;
        let mail_h = 4.0 * (FIELD_H + 5.0);
        let body_h = if mail {
            if compact {
                80.0
            } else {
                (middle_bottom - middle_top - mail_h).max(30.0)
            }
        } else {
            middle_h.max(20.0)
        };
        let total_h = if mail { mail_h + body_h } else { middle_h };
        self.fields_max = if mail {
            (total_h - middle_h).max(0.0)
        } else {
            0.0
        };
        if !mail {
            self.fields_scroll = 0.0;
        }
        self.fields_scroll = self.fields_scroll.clamp(0.0, self.fields_max);
        let scroll = if mail { self.fields_scroll } else { 0.0 };
        if mail {
            p.push_clip(self.fields_area);
        }
        let mut y = middle_top - scroll;
        if mail {
            for (slot, rect_field) in [
                (Slot::To, &mut self.to_rect),
                (Slot::Cc, &mut self.cc_rect),
                (Slot::Bcc, &mut self.bcc_rect),
                (Slot::Subject, &mut self.subject_rect),
            ] {
                let row = RectF {
                    x: area.x + PAD,
                    y,
                    w: area.w - 2.0 * PAD,
                    h: FIELD_H,
                };
                let copy_label = i18n::text(key::TEXT_TEMPLATE_COPY);
                let copy_style = TextStyle {
                    size: 10.0,
                    color: theme.text,
                    align: Align::Center,
                    ..TextStyle::default()
                };
                let copy_w = label_button_width_for(p, copy_label, &copy_style, 6.0, false);
                let label_w = 52.0;
                let input = RectF {
                    x: row.x + label_w,
                    y,
                    w: (row.w - label_w - copy_w - 6.0).max(30.0),
                    h: row.h,
                };
                *rect_field = input;
                p.text(
                    slot.label(),
                    RectF {
                        x: row.x,
                        y,
                        w: label_w - 4.0,
                        h: row.h,
                    },
                    &TextStyle {
                        size: 11.0,
                        color: theme.subtext,
                        ..TextStyle::default()
                    },
                );
                p.round_rect(input, 7.0, faint(theme.text, 0x12));
                match slot {
                    Slot::To => self.to.draw(
                        p,
                        RectF {
                            x: input.x + 7.0,
                            w: (input.w - 14.0).max(0.0),
                            ..input
                        },
                        "",
                        11.5,
                    ),
                    Slot::Cc => self.cc.draw(
                        p,
                        RectF {
                            x: input.x + 7.0,
                            w: (input.w - 14.0).max(0.0),
                            ..input
                        },
                        "",
                        11.5,
                    ),
                    Slot::Bcc => self.bcc.draw(
                        p,
                        RectF {
                            x: input.x + 7.0,
                            w: (input.w - 14.0).max(0.0),
                            ..input
                        },
                        "",
                        11.5,
                    ),
                    Slot::Subject => self.subject.draw(
                        p,
                        RectF {
                            x: input.x + 7.0,
                            w: (input.w - 14.0).max(0.0),
                            ..input
                        },
                        "",
                        11.5,
                    ),
                    Slot::Body => {}
                }
                if let Some(rect) = clip_rect(input, self.fields_area) {
                    hits.push(HitRegion {
                        rect,
                        action: Action::TextTemplate(TextTemplateAction::Focus(slot)),
                        drag: false,
                    });
                }
                let copy = RectF {
                    x: input.x + input.w + 6.0,
                    y,
                    w: copy_w,
                    h: row.h,
                };
                p.round_rect(copy, copy.h / 2.0, faint(theme.text, 0x12));
                draw_label_button(p, copy, copy_label, &copy_style);
                if let Some(rect) = clip_rect(copy, self.fields_area) {
                    hits.push(HitRegion {
                        rect,
                        action: Action::TextTemplate(TextTemplateAction::CopyField(slot)),
                        drag: false,
                    });
                }
                y += FIELD_H + 5.0;
            }
        }
        let body = RectF {
            x: area.x + PAD,
            y,
            w: area.w - 2.0 * PAD,
            h: body_h,
        };
        self.body_rect = clip_rect(body, self.fields_area).unwrap_or_default();
        p.round_rect(
            body,
            9.0,
            faint(
                theme.text,
                if self.body.keys.active() { 0x1C } else { 0x10 },
            ),
        );
        let copy_label = i18n::text(key::TEXT_TEMPLATE_COPY);
        let copy_style = TextStyle {
            size: 10.0,
            color: theme.text,
            align: Align::Center,
            ..TextStyle::default()
        };
        let copy_w = label_button_width_for(p, copy_label, &copy_style, 6.0, false);
        let inner = RectF {
            x: body.x + 8.0,
            y: body.y + 6.0,
            w: (body.w - copy_w - 24.0).max(0.0),
            h: (body.h - 12.0).max(0.0),
        };
        self.body
            .draw(p, inner, i18n::text(key::TEXT_TEMPLATE_BODY), TEXT);
        if let Some(rect) = clip_rect(body, self.fields_area) {
            hits.push(HitRegion {
                rect,
                action: Action::TextTemplate(TextTemplateAction::Focus(Slot::Body)),
                drag: false,
            });
        }
        let copy_body = RectF {
            x: body.x + body.w - 8.0 - copy_w,
            y: body.y + 5.0,
            w: copy_w,
            h: 22.0,
        };
        self.copy_body_rect = clip_rect(copy_body, self.fields_area).unwrap_or_default();
        small_button(p, copy_body, copy_label);
        if let Some(rect) = clip_rect(copy_body, self.fields_area) {
            hits.push(HitRegion {
                rect,
                action: Action::TextTemplate(TextTemplateAction::CopyField(Slot::Body)),
                drag: false,
            });
        }
        if mail {
            p.pop_clip();
        }
        let copied = self
            .copied_at
            .is_some_and(|at| tick_ms().saturating_sub(at) < COPIED_MS);
        let status = if copied && !self.status.is_empty() {
            self.status.clone()
        } else if let Some(template) = self.store.template(&id) {
            template
                .update_time()
                .map(|t| {
                    format!(
                        "{} {}",
                        i18n::text(key::TEXT_TEMPLATE_UPDATED),
                        t.format("%Y/%m/%d %H:%M")
                    )
                })
                .unwrap_or_default()
        } else {
            String::new()
        };
        p.text(
            &status,
            RectF {
                x: area.x + PAD,
                y: foot_y,
                w: (area.w - 2.0 * PAD - 230.0).max(0.0),
                h: FOOT_H,
            },
            &TextStyle {
                size: 10.5,
                color: if copied && !self.copied_ok {
                    danger_color(&theme)
                } else {
                    theme.subtext
                },
                ..TextStyle::default()
            },
        );
        let mut right = area.x + area.w - PAD;
        let specs = [
            (key::TEXT_TEMPLATE_DELETE, TextTemplateAction::Delete),
            (key::TEXT_TEMPLATE_INSERT, TextTemplateAction::Insert),
            (key::TEXT_TEMPLATE_COPY_FULL, TextTemplateAction::CopyFull),
        ];
        let widths: Vec<f32> = specs
            .iter()
            .map(|(label, action)| {
                let armed = *action == TextTemplateAction::Delete
                    && self
                        .delete_armed
                        .is_some_and(|at| at.elapsed() < DELETE_AGAIN);
                let label = if armed {
                    i18n::text(key::TEXT_TEMPLATE_DELETE_SURE)
                } else {
                    i18n::text(*label)
                };
                let style = TextStyle {
                    size: 10.5,
                    weight: if armed { 600 } else { 500 },
                    color: if armed { danger_color(&theme) } else { theme.text },
                    align: Align::Center,
                    ..TextStyle::default()
                };
                label_button_width_for(p, label, &style, 8.0, false)
            })
            .collect();
        for ((label, action), w) in specs.into_iter().zip(widths) {
            right -= w;
            let rect = RectF {
                x: right,
                y: foot_y,
                w,
                h: FOOT_H,
            };
            let armed = action == TextTemplateAction::Delete
                && self
                    .delete_armed
                    .is_some_and(|at| at.elapsed() < DELETE_AGAIN);
            if armed {
                p.round_rect(rect, rect.h / 2.0, faint(danger_color(&theme), 0x33));
            }
            let style = TextStyle {
                size: 10.5,
                weight: if armed { 600 } else { 500 },
                color: if armed { danger_color(&theme) } else { theme.text },
                align: Align::Center,
                ..TextStyle::default()
            };
            draw_label_button(
                p,
                rect,
                if armed {
                    i18n::text(key::TEXT_TEMPLATE_DELETE_SURE)
                } else {
                    i18n::text(label)
                },
                &style,
            );
            hits.push(HitRegion {
                rect,
                action: Action::TextTemplate(action),
                drag: false,
            });
            right -= 6.0;
        }
    }
}

fn small_button(p: &mut Painter, rect: RectF, label: &str) {
    let theme = p.theme.clone();
    p.round_rect(rect, rect.h / 2.0, faint(theme.text, 0x12));
    draw_label_button(
        p,
        rect,
        label,
        &TextStyle {
            size: 10.0,
            color: theme.text,
            align: Align::Center,
            ..TextStyle::default()
        },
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
    (right > left && bottom > top).then_some(RectF {
        x: left,
        y: top,
        w: right - left,
        h: bottom - top,
    })
}

impl Panel for TextTemplatePanel {
    fn id(&self) -> PanelId {
        PanelId::TextTemplate
    }

    fn on_open(&mut self, _ctx: &mut Ctx) {
        if !self.loaded {
            self.load();
        } else {
            self.recheck_snippets();
        }
    }

    fn on_close(&mut self, _ctx: &mut Ctx) {
        self.release_all();
        self.body_pressed = false;
        self.sync_editor();
        self.save(true);
    }

    fn draw(&mut self, p: &mut Painter, area: RectF, hits: &mut Vec<HitRegion>) {
        self.tips.clear();
        self.save(false);
        self.delete_armed = self.delete_armed.filter(|at| at.elapsed() < DELETE_AGAIN);
        self.draw_search(
            p,
            RectF {
                x: area.x,
                y: area.y,
                w: LIST_W,
                h: SEARCH_H + 6.0 + FILTER_H,
            },
            hits,
        );
        let list_top = area.y + SEARCH_H + 6.0 + FILTER_H + 6.0;
        let list = RectF {
            x: area.x,
            y: list_top,
            w: LIST_W,
            h: (area.y + area.h - list_top).max(0.0),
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

    fn on_action(&mut self, action: &Action, ctx: &mut Ctx) -> bool {
        let Action::TextTemplate(action) = action else {
            return false;
        };
        match action {
            TextTemplateAction::Open(id) => {
                self.sync_editor();
                self.select(Some(id.clone()));
            }
            TextTemplateAction::NewGeneral => self.new_template(TemplateKind::General, ctx),
            TextTemplateAction::NewMail => self.new_template(TemplateKind::Mail, ctx),
            TextTemplateAction::Delete => self.delete_selected(),
            TextTemplateAction::FocusSearch => {
                self.focus(Focus::Search, ctx.hwnd);
            }
            TextTemplateAction::FocusName => {
                self.focus(Focus::Name, ctx.hwnd);
            }
            TextTemplateAction::FocusTags => {
                self.focus(Focus::Tags, ctx.hwnd);
            }
            TextTemplateAction::Focus(slot) => {
                let focus = match slot {
                    Slot::To => Focus::To,
                    Slot::Cc => Focus::Cc,
                    Slot::Bcc => Focus::Bcc,
                    Slot::Subject => Focus::Subject,
                    Slot::Body => Focus::Body,
                };
                self.focus(focus, ctx.hwnd);
            }
            TextTemplateAction::SetKind(kind) => {
                self.sync_editor();
                self.kind = *kind;
                if let Some(template) = self
                    .selected
                    .as_deref()
                    .and_then(|id| self.store.template_mut(id))
                {
                    template.set_kind(*kind);
                    template.touch();
                    self.dirty = true;
                }
                self.sync_editor();
                self.save(true);
            }
            TextTemplateAction::SetCategory(category) => {
                self.category = *category;
                self.scroll = 0.0;
            }
            TextTemplateAction::CopyField(slot) => self.copy_field(*slot, ctx),
            TextTemplateAction::CopyFull => {
                self.copy_full(ctx);
            }
            TextTemplateAction::Insert => self.insert(ctx),
        }
        true
    }

    fn on_event(&mut self, _event: &AppEvent, _ctx: &mut Ctx) -> bool {
        false
    }

    fn on_char(&mut self, c: char, ctx: &mut Ctx) -> bool {
        match self.active_focus() {
            Focus::None => false,
            Focus::Search => {
                match c {
                    '\u{1b}' | '\r' => self.search.release(),
                    _ => {
                        self.search.on_char(c, ctx.hwnd);
                        self.scroll = 0.0;
                    }
                }
                true
            }
            Focus::Name => {
                match c {
                    '\u{1b}' => self.name.release(),
                    '\r' => self.focus(Focus::Tags, ctx.hwnd),
                    _ => {
                        self.name.on_char(c, ctx.hwnd);
                        self.sync_editor();
                    }
                }
                true
            }
            Focus::Tags => {
                match c {
                    '\u{1b}' => self.tags.release(),
                    '\r' => self.focus(
                        if self.kind == TemplateKind::Mail {
                            Focus::To
                        } else {
                            Focus::Body
                        },
                        ctx.hwnd,
                    ),
                    _ => {
                        self.tags.on_char(c, ctx.hwnd);
                        self.sync_editor();
                    }
                }
                true
            }
            Focus::To | Focus::Cc | Focus::Bcc | Focus::Subject => {
                if c == '\u{1b}' {
                    self.release_all();
                } else if c == '\r' {
                    let next = match self.active_focus() {
                        Focus::To => Focus::Cc,
                        Focus::Cc => Focus::Bcc,
                        Focus::Bcc => Focus::Subject,
                        _ => Focus::Body,
                    };
                    self.focus(next, ctx.hwnd);
                } else {
                    let which = self.active_focus();
                    if let Some(field) = self.field_mut(which) {
                        field.on_char(c, ctx.hwnd);
                    }
                    self.sync_editor();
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
        let which = self.active_focus();
        if which == Focus::None {
            return false;
        }
        if which == Focus::Body {
            let handled = self.body.on_key(key);
            if handled {
                self.sync_editor();
            }
            return handled;
        }
        let handled = self.field_mut(which).is_some_and(|field| field.on_key(key));
        if handled && which != Focus::Search {
            self.sync_editor();
        }
        handled
    }

    fn on_press(&mut self, x: f32, y: f32, ctx: &mut Ctx) -> bool {
        if self.list.contains(x, y)
            && let Some(&(index, rect)) = self
                .list_rows
                .iter()
                .find(|(_, rect)| rect.contains(x, y))
        {
            self.drag = Some(ReorderDrag::new(index, x, y, rect));
            return true;
        }
        if self.copy_body_rect.contains(x, y) {
            self.body_pressed = false;
            return false;
        }
        if self.selected.is_some() && self.body_rect.contains(x, y) && self.body.press(x, y) {
            self.body_pressed = true;
            self.focus(Focus::Body, ctx.hwnd);
            return true;
        }
        self.body_pressed = false;
        self.field_pressed = false;
        for (rect, focus) in [
            (self.name_rect, Focus::Name),
            (self.tags_rect, Focus::Tags),
            (self.to_rect, Focus::To),
            (self.cc_rect, Focus::Cc),
            (self.bcc_rect, Focus::Bcc),
            (self.subject_rect, Focus::Subject),
            (self.search_rect, Focus::Search),
        ] {
            if rect.contains(x, y) {
                self.focus(focus, ctx.hwnd);
                if let Some(field) = self.field_mut(focus) {
                    field.press(x, y);
                    self.field_pressed = true;
                }
                return true;
            }
        }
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
        } else if self.field_pressed {
            let which = self.active_focus();
            if let Some(field) = self.field_mut(which) {
                field.drag(x, y);
            }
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
                let items = self.shown();
                if let Some((id, _, _)) = items.get(index) {
                    self.sync_editor();
                    self.select(Some(id.clone()));
                }
            }
            return true;
        }
        if let Some(to) = self.list_drop_index_at(x, y) {
            let query = self.search.text.clone();
            let category = self.category;
            self.sync_editor();
            if self.store.reorder_shown(&query, category, drag.from, to) {
                self.dirty = true;
                self.save(true);
            }
        }
        true
    }

    fn on_hover(&mut self, x: f32, y: f32, _ctx: &mut Ctx) -> bool {
        self.over_list = self.list.contains(x, y);
        self.over_body = self.body_rect.contains(x, y);
        self.over_fields = self.kind == TemplateKind::Mail && self.fields_area.contains(x, y);
        self.tips.hover(x, y)
    }

    fn hover_tooltip(&self, p: &Painter, max_w: f32) -> Option<MeasuredTooltip> {
        if self.drag.is_some() {
            return None;
        }
        measure_label(p, i18n::text(template_tip_key(self.tips.current()?)), max_w)
    }

    fn on_leave(&mut self) -> bool {
        self.tips.leave()
    }

    fn on_wheel(&mut self, delta: i32) -> bool {
        if self.over_list {
            self.scroll -= delta as f32 / 120.0 * (ROW_H + ROW_GAP);
        } else if self.over_fields && self.fields_max > 0.0 {
            self.fields_scroll = (self.fields_scroll - delta as f32 / 120.0 * (FIELD_H + 5.0))
                .clamp(0.0, self.fields_max);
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
            Focus::Search => self.search.caret_rect(),
            Focus::Name => self.name.caret_rect(),
            Focus::Tags => self.tags.caret_rect(),
            Focus::To => self.to.caret_rect(),
            Focus::Cc => self.cc.caret_rect(),
            Focus::Bcc => self.bcc.caret_rect(),
            Focus::Subject => self.subject.caret_rect(),
            Focus::Body => self.body.caret_rect(),
        }
    }

    fn holds_open(&self) -> bool {
        self.search.has_keyboard()
            || self.name.has_keyboard()
            || self.tags.has_keyboard()
            || self.to.has_keyboard()
            || self.cc.has_keyboard()
            || self.bcc.has_keyboard()
            || self.subject.has_keyboard()
            || self.body.keys.has_keyboard()
            || self.drag.is_some()
    }

    fn tick_ms(&self) -> Option<u32> {
        let copied = self
            .copied_at
            .is_some_and(|at| tick_ms().saturating_sub(at) < COPIED_MS);
        (self.dirty || copied || self.delete_armed.is_some()).then_some(100)
    }
}

impl Drop for TextTemplatePanel {
    fn drop(&mut self) {
        self.sync_editor();
        self.save(true);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_icon_tooltip_is_a_translated_phrase() {
        for tip in [TemplateTip::New] {
            let key = template_tip_key(tip);
            assert!(!key.is_empty());
            for language in [i18n::Language::Ja, i18n::Language::En, i18n::Language::Ko] {
                let shown = i18n::text_in(language, key);
                assert!(!shown.is_empty());
                assert_ne!(shown, key);
            }
        }
    }

    #[test]
    fn categories_and_slots_are_stable() {
        assert_eq!(Slot::To.key(), super::super::FIELD_TO);
        assert_eq!(Slot::Body.key(), super::super::FIELD_BODY);
        assert_ne!(TemplateKind::General, TemplateKind::Mail);
    }
}
