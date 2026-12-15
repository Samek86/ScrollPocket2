//! The in-island editor for a favourite, a folder or a tab.
//!
//! The first generation used separate windows; here the same fields are a
//! modal drawn on the island, so it works at every island size. The data
//! itself is changed only when the panel commits an `EditValue`.

use windows::Win32::Foundation::HWND;
use windows::Win32::UI::Input::KeyboardAndMouse::VIRTUAL_KEY;
use super::{DoubleClickKind, Favorite, Kind, Rdp, normalize_url, url_name};
use crate::config::Rgba;
use crate::i18n::{self, key};
use crate::layout::RectF;
use crate::ui::field::Field;
use crate::ui::hit::{Action, HitRegion};
use crate::ui::painter::{
    Align, Painter, TextStyle, draw_label_button, label_button_width_for,
};

const ROW_H: f32 = 27.0;
const GAP: f32 = 6.0;
const LABEL_W: f32 = 94.0;
const BUTTON_H: f32 = 24.0;
const PALETTE: [Rgba; 10] = [
    Rgba(0xFF, 0xFF, 0xFF, 0xFF),
    Rgba(0xFF, 0x8A, 0x80, 0xFF),
    Rgba(0xFF, 0xB7, 0x4D, 0xFF),
    Rgba(0xFF, 0xD5, 0x4F, 0xFF),
    Rgba(0x81, 0xC7, 0x84, 0xFF),
    Rgba(0x4D, 0xD0, 0xE1, 0xFF),
    Rgba(0x64, 0xB5, 0xF6, 0xFF),
    Rgba(0x95, 0x75, 0xCD, 0xFF),
    Rgba(0xF0, 0x62, 0x92, 0xFF),
    Rgba(0xA1, 0x88, 0x7F, 0xFF),
];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FieldId {
    Name,
    Path,
    Icon,
    Args,
    Memo,
    Color,
    Server,
    User,
    Password,
    Width,
    Height,
    Wait,
    TabName,
    TabPassword,
}

#[derive(Clone, Debug)]
pub enum Subject {
    NewItem { folder_id: String },
    EditItem { index: usize },
    NewFolder { parent: Option<String> },
    RenameFolder { id: String },
    Tab { index: usize },
}

#[derive(Clone, Debug)]
pub enum Outcome {
    None,
    Save,
    Cancel,
    PickPath,
    PickIcon,
}

#[derive(Clone, Debug)]
pub enum EditValue {
    Item(Favorite),
    Folder { name: String, color: Option<Rgba>, icon: String },
    Tab { name: String, password: String },
}

struct Slot {
    id: FieldId,
    field: Field,
    secret: bool,
}

pub struct Editor {
    pub subject: Subject,
    item: Favorite,
    folder_name: String,
    folder_color: Option<Rgba>,
    folder_icon: String,
    tab_name: String,
    tab_password: String,
    kind: Kind,
    double: DoubleClickKind,
    is_excel: bool,
    multimon: bool,
    slots: Vec<Slot>,
    focus: usize,
    pub scroll: f32,
    pub error: String,
    pub content_h: f32,
    pub area: RectF,
    pub field_rects: Vec<(FieldId, RectF)>,
    pub controls: Vec<(RectF, super::panel::FavAction)>,
}

fn slot(id: FieldId, text: &str, secret: bool) -> Slot {
    let mut field = Field::default().with_max(2048);
    field.text = text.to_string();
    Slot { id, field, secret }
}

fn color_text(color: Option<Rgba>) -> String {
    match color {
        None => String::new(),
        Some(Rgba(r, g, b, a)) => format!("#{r:02X}{g:02X}{b:02X}{a:02X}"),
    }
}

fn kind_label(kind: Kind) -> &'static str {
    match kind {
        Kind::Dir => i18n::text(key::FAV_KIND_DIR),
        Kind::File => i18n::text(key::FAV_KIND_FILE),
        Kind::Command => i18n::text(key::FAV_KIND_COMMAND),
        Kind::Url => i18n::text(key::FAV_KIND_URL),
        Kind::RemoteDesktop => i18n::text(key::FAV_KIND_RDP),
        Kind::Null => i18n::text(key::FAV_KIND_NULL),
    }
}

fn double_label(kind: DoubleClickKind) -> &'static str {
    match kind {
        DoubleClickKind::Open => i18n::text(key::FAV_DOUBLE_OPEN),
        DoubleClickKind::ReadOnlyOpen => i18n::text(key::FAV_READ_ONLY),
        DoubleClickKind::CopyOpen => i18n::text(key::FAV_COPY_OPEN),
        DoubleClickKind::Null => i18n::text(key::FAV_DOUBLE_NULL),
    }
}

fn field_label(id: FieldId, kind: Kind) -> &'static str {
    match id {
        FieldId::Name => i18n::text(key::FAV_NAME),
        FieldId::Path if kind == Kind::Url => i18n::text(key::FAV_KIND_URL),
        FieldId::Path => i18n::text(key::FAV_PATH),
        FieldId::Icon => i18n::text(key::FAV_ICON),
        FieldId::Args => i18n::text(key::FAV_ARGS),
        FieldId::Memo => i18n::text(key::FAV_MEMO),
        FieldId::Color => i18n::text(key::FAV_COLOR),
        FieldId::Server => i18n::text(key::FAV_RDP_SERVER),
        FieldId::User => i18n::text(key::FAV_RDP_USER),
        FieldId::Password => i18n::text(key::FAV_RDP_PASSWORD),
        FieldId::Width => i18n::text(key::FAV_RDP_WIDTH),
        FieldId::Height => i18n::text(key::FAV_RDP_HEIGHT),
        FieldId::Wait => i18n::text(key::FAV_RDP_WAIT),
        FieldId::TabName => i18n::text(key::FAV_TAB_NAME),
        FieldId::TabPassword => i18n::text(key::FAV_TAB_PASSWORD),
    }
}

/// The rows of an item editor, in the order they are drawn and focused.
fn visible_fields(kind: Kind, multimon: bool) -> &'static [FieldId] {
    use FieldId::*;
    match kind {
        Kind::Dir => &[Name, Path, Icon, Memo, Color],
        Kind::File => &[Name, Path, Icon, Args, Memo, Color],
        Kind::Command => &[Name, Path, Args, Icon, Memo, Color],
        Kind::Url => &[Name, Path, Icon, Memo, Color],
        Kind::RemoteDesktop if multimon => &[Name, Server, User, Password, Wait, Icon, Memo, Color],
        Kind::RemoteDesktop => &[
            Name, Server, User, Password, Width, Height, Wait, Icon, Memo, Color,
        ],
        Kind::Null => &[Name, Memo, Color],
    }
}

fn next_field(fields: &[FieldId], current: FieldId) -> Option<FieldId> {
    if fields.is_empty() {
        return None;
    }
    let next = fields
        .iter()
        .position(|&id| id == current)
        .map(|index| fields[(index + 1) % fields.len()])
        .unwrap_or(fields[0]);
    Some(next)
}

impl Editor {
    pub fn add_item(folder_id: &str, kind: Kind) -> Editor {
        let mut item = Favorite::new_in(folder_id, kind);
        if kind == Kind::RemoteDesktop {
            item.rdp = Rdp::default();
        }
        Editor::for_item(Subject::NewItem { folder_id: folder_id.to_string() }, item)
    }

    pub fn edit_item(index: usize, item: &Favorite) -> Editor {
        Editor::for_item(Subject::EditItem { index }, item.clone())
    }

    fn for_item(subject: Subject, item: Favorite) -> Editor {
        let slots = vec![
            slot(FieldId::Name, &item.name, false),
            slot(FieldId::Path, &item.full_path, false),
            slot(FieldId::Icon, &item.icon_path, false),
            slot(FieldId::Args, &item.args, false),
            slot(FieldId::Memo, &item.memo, false),
            slot(FieldId::Color, &color_text(item.font_color), false),
            slot(FieldId::Server, &item.rdp.server, false),
            slot(FieldId::User, &item.rdp.user, false),
            slot(FieldId::Password, &item.rdp.password, true),
            slot(
                FieldId::Width,
                &if item.rdp.width > 0 { item.rdp.width.to_string() } else { String::new() },
                false,
            ),
            slot(
                FieldId::Height,
                &if item.rdp.height > 0 { item.rdp.height.to_string() } else { String::new() },
                false,
            ),
            slot(FieldId::Wait, &item.rdp.credential_delete_wait_seconds.to_string(), false),
        ];
        Editor {
            subject,
            kind: item.kind,
            double: item.double_click,
            is_excel: item.is_excel,
            multimon: item.rdp.multimon,
            item,
            folder_name: String::new(),
            folder_color: None,
            folder_icon: String::new(),
            tab_name: String::new(),
            tab_password: String::new(),
            slots,
            focus: 0,
            scroll: 0.0,
            error: String::new(),
            content_h: 0.0,
            area: RectF::default(),
            field_rects: Vec::new(),
            controls: Vec::new(),
        }
    }

    pub fn add_folder(parent: Option<String>) -> Editor {
        Editor {
            subject: Subject::NewFolder { parent },
            item: Favorite::default(),
            folder_name: i18n::text(key::FAV_NEW_FOLDER).to_string(),
            folder_color: Some(Rgba(255, 255, 255, 255)),
            folder_icon: "RegularFolder".to_string(),
            tab_name: String::new(),
            tab_password: String::new(),
            kind: Kind::Dir,
            double: DoubleClickKind::Open,
            is_excel: false,
            multimon: false,
            slots: vec![
                slot(FieldId::Name, i18n::text(key::FAV_NEW_FOLDER), false),
                slot(FieldId::Color, &color_text(Some(Rgba(255, 255, 255, 255))), false),
                slot(FieldId::Icon, "RegularFolder", false),
            ],
            focus: 0,
            scroll: 0.0,
            error: String::new(),
            content_h: 0.0,
            area: RectF::default(),
            field_rects: Vec::new(),
            controls: Vec::new(),
        }
    }

    pub fn rename_folder(id: &str, name: &str, color: Option<Rgba>, icon: &str) -> Editor {
        let mut editor = Editor::add_folder(None);
        editor.subject = Subject::RenameFolder { id: id.to_string() };
        editor.folder_name = name.to_string();
        editor.folder_color = color;
        editor.folder_icon = icon.to_string();
        editor.slots = vec![
            slot(FieldId::Name, name, false),
            slot(FieldId::Color, &color_text(color), false),
            slot(FieldId::Icon, icon, false),
        ];
        editor
    }

    pub fn edit_tab(index: usize, name: &str, password: &str) -> Editor {
        Editor {
            subject: Subject::Tab { index },
            item: Favorite::default(),
            folder_name: String::new(),
            folder_color: None,
            folder_icon: String::new(),
            tab_name: name.to_string(),
            tab_password: password.to_string(),
            kind: Kind::Dir,
            double: DoubleClickKind::Open,
            is_excel: false,
            multimon: false,
            slots: vec![
                slot(FieldId::TabName, name, false),
                slot(FieldId::TabPassword, password, true),
            ],
            focus: 0,
            scroll: 0.0,
            error: String::new(),
            content_h: 0.0,
            area: RectF::default(),
            field_rects: Vec::new(),
            controls: Vec::new(),
        }
    }

    pub fn focus_first(&mut self, hwnd: HWND) {
        self.focus = 0;
        self.focus_slot(hwnd);
    }

    fn focus_slot(&mut self, hwnd: HWND) {
        for (index, slot) in self.slots.iter_mut().enumerate() {
            if index != self.focus {
                slot.field.release();
            }
        }
        if let Some(slot) = self.slots.get_mut(self.focus) {
            slot.field.focus(hwnd);
        }
    }

    fn edits_item(&self) -> bool {
        matches!(
            &self.subject,
            Subject::NewItem { .. } | Subject::EditItem { .. }
        )
    }

    fn field_visible(&self, id: FieldId) -> bool {
        !self.edits_item() || visible_fields(self.kind, self.multimon).contains(&id)
    }

    fn ensure_focus_visible(&mut self, hwnd: HWND) {
        if !self.edits_item()
            || self
                .slots
                .get(self.focus)
                .is_some_and(|slot| self.field_visible(slot.id))
        {
            return;
        }
        let Some(first) = visible_fields(self.kind, self.multimon).first() else {
            return;
        };
        if let Some(index) = self.slots.iter().position(|slot| slot.id == *first) {
            self.focus = index;
            self.focus_slot(hwnd);
        }
    }

    pub fn focus_field(&mut self, id: FieldId, hwnd: HWND) {
        if !self.field_visible(id) {
            return;
        }
        if let Some(index) = self.slots.iter().position(|slot| slot.id == id) {
            self.focus = index;
            self.focus_slot(hwnd);
        }
    }

    /// The focused field's caret, for the IME's composition window.
    pub fn caret_rect(&self) -> Option<RectF> {
        self.slots.get(self.focus)?.field.caret_rect()
    }

    fn text(&self, id: FieldId) -> &str {
        self.slots
            .iter()
            .find(|slot| slot.id == id)
            .map(|slot| slot.field.text.as_str())
            .unwrap_or("")
    }

    fn set_text(&mut self, id: FieldId, text: String) {
        if let Some(slot) = self.slots.iter_mut().find(|slot| slot.id == id) {
            slot.field.text = text;
        }
    }

    pub fn is_dir(&self) -> bool {
        self.kind == Kind::Dir
    }

    pub fn set_path(&mut self, path: &str) {
        self.set_text(FieldId::Path, path.to_string());
        if self.text(FieldId::Name).trim().is_empty() {
            let name = std::path::Path::new(path)
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_default();
            self.set_text(FieldId::Name, name);
        }
        if self.kind == Kind::Dir || self.kind == Kind::File {
            let is_dir = std::path::Path::new(path).is_dir();
            self.kind = if is_dir { Kind::Dir } else { Kind::File };
            self.is_excel = !is_dir
                && std::path::Path::new(path)
                    .extension()
                    .is_some_and(|e| e.to_string_lossy().to_ascii_lowercase().starts_with("xls"));
        }
    }

    pub fn set_icon(&mut self, path: &str) {
        self.set_text(FieldId::Icon, path.to_string());
    }

    pub fn handle(&mut self, action: &super::panel::FavAction, hwnd: HWND) -> Outcome {
        use super::panel::FavAction;
        match action {
            FavAction::EditorFocus(id) => self.focus_field(*id, hwnd),
            FavAction::EditorKind(kind) => {
                self.kind = *kind;
                self.ensure_focus_visible(hwnd);
            }
            FavAction::EditorDouble(double) => self.double = *double,
            FavAction::EditorToggleExcel => self.is_excel = !self.is_excel,
            FavAction::EditorToggleMultimon => {
                self.multimon = !self.multimon;
                self.ensure_focus_visible(hwnd);
            }
            FavAction::EditorColor(color) => {
                self.folder_color = *color;
                self.set_text(FieldId::Color, color_text(*color));
            }
            FavAction::EditorBrowsePath => return Outcome::PickPath,
            FavAction::EditorBrowseIcon => return Outcome::PickIcon,
            FavAction::EditorSave => return Outcome::Save,
            FavAction::EditorCancel => return Outcome::Cancel,
            _ => {}
        }
        Outcome::None
    }

    pub fn on_char(&mut self, c: char, hwnd: HWND) -> Outcome {
        match c {
            '\u{1b}' => return Outcome::Cancel,
            '\r' | '\n' => return Outcome::Save,
            _ => {
                if let Some(slot) = self.slots.get_mut(self.focus) {
                    slot.field.on_char(c, hwnd);
                }
            }
        }
        Outcome::None
    }

    pub fn on_key(&mut self, key: VIRTUAL_KEY) -> bool {
        self.slots
            .get_mut(self.focus)
            .is_some_and(|slot| slot.field.on_key(key))
    }

    /// The field whose row was drawn at this point.
    pub fn field_at(&self, x: f32, y: f32) -> Option<FieldId> {
        self.field_rects
            .iter()
            .find(|(_, rect)| rect.contains(x, y))
            .map(|(id, _)| *id)
    }

    pub fn press(&mut self, x: f32, y: f32) -> bool {
        let Some(id) = self.field_at(x, y) else {
            return false;
        };
        self.slots
            .iter_mut()
            .find(|slot| slot.id == id)
            .is_some_and(|slot| slot.field.press(x, y))
    }

    pub fn drag(&mut self, x: f32, y: f32) {
        if let Some(slot) = self.slots.get_mut(self.focus) {
            slot.field.drag(x, y);
        }
    }

    /// Moves to the next field (Tab).
    pub fn cycle_focus(&mut self, hwnd: HWND) {
        if self.slots.is_empty() {
            return;
        }
        if self.edits_item() {
            let Some(current) = self.slots.get(self.focus).map(|slot| slot.id) else {
                return;
            };
            let Some(next) = next_field(visible_fields(self.kind, self.multimon), current) else {
                return;
            };
            let Some(index) = self.slots.iter().position(|slot| slot.id == next) else {
                return;
            };
            self.focus = index;
        } else {
            self.focus = (self.focus + 1) % self.slots.len();
        }
        self.focus_slot(hwnd);
    }

    pub fn release(&mut self) {
        for slot in &mut self.slots {
            slot.field.release();
        }
    }

    pub fn on_wheel(&mut self, delta: i32) {
        self.scroll = (self.scroll - delta as f32 / 120.0 * 3.0 * ROW_H).max(0.0);
    }

    pub fn commit(&mut self) -> Result<EditValue, String> {
        match self.subject.clone() {
            Subject::NewItem { .. } | Subject::EditItem { .. } => self.commit_item().map(EditValue::Item),
            Subject::NewFolder { .. } | Subject::RenameFolder { .. } => {
                let name = self.text(FieldId::Name).trim().to_string();
                if name.is_empty() {
                    return Err(i18n::text(key::FAV_ERROR_NAME).to_string());
                }
                let color = self.parse_color()?;
                Ok(EditValue::Folder {
                    name,
                    color,
                    icon: self.text(FieldId::Icon).trim().to_string(),
                })
            }
            Subject::Tab { .. } => {
                let name = self.text(FieldId::TabName).trim().to_string();
                if name.is_empty() {
                    return Err(i18n::text(key::FAV_ERROR_NAME).to_string());
                }
                Ok(EditValue::Tab {
                    name,
                    password: self.text(FieldId::TabPassword).to_string(),
                })
            }
        }
    }

    fn parse_color(&self) -> Result<Option<Rgba>, String> {
        let text = self.text(FieldId::Color).trim();
        if text.is_empty() {
            return Ok(None);
        }
        let mut text = text.to_string();
        if !text.starts_with('#') {
            text.insert(0, '#');
        }
        Rgba::parse(&text)
            .map(Some)
            .ok_or_else(|| i18n::text(key::FAV_ERROR_COLOR).to_string())
    }

    fn commit_item(&mut self) -> Result<Favorite, String> {
        let mut item = self.item.clone();
        item.kind = self.kind;
        item.double_click = self.double;
        item.is_excel = self.is_excel;
        item.font_color = self.parse_color()?;
        item.icon_path = self.text(FieldId::Icon).trim().to_string();
        item.args = self.text(FieldId::Args).to_string();
        item.memo = self.text(FieldId::Memo).to_string();
        item.rdp.server = self.text(FieldId::Server).trim().to_string();
        item.rdp.user = self.text(FieldId::User).to_string();
        item.rdp.password = self.text(FieldId::Password).to_string();
        item.rdp.multimon = self.multimon;

        let mut name = self.text(FieldId::Name).trim().to_string();
        let mut path = self.text(FieldId::Path).trim().to_string();

        match item.kind {
            Kind::Url => {
                let Some(url) = normalize_url(&path) else {
                    return Err(i18n::text(key::FAV_ERROR_URL).to_string());
                };
                if name.is_empty() {
                    name = url_name(&url);
                }
                path = url;
                item.exists = true;
                item.folder.clear();
            }
            Kind::RemoteDesktop => {
                if item.rdp.server.is_empty() {
                    return Err(i18n::text(key::FAV_ERROR_RDP).to_string());
                }
                let wait: i32 = self
                    .text(FieldId::Wait)
                    .trim()
                    .parse()
                    .ok()
                    .filter(|n| *n >= 1)
                    .ok_or_else(|| i18n::text(key::FAV_ERROR_NUMBER).to_string())?;
                item.rdp.credential_delete_wait_seconds = wait;
                if self.multimon {
                    item.rdp.width = 0;
                    item.rdp.height = 0;
                } else {
                    let width = self.text(FieldId::Width).trim();
                    let height = self.text(FieldId::Height).trim();
                    if width.is_empty() && height.is_empty() {
                        item.rdp.width = 0;
                        item.rdp.height = 0;
                    } else {
                        let w: i32 = width
                            .parse()
                            .ok()
                            .filter(|n| *n > 0)
                            .ok_or_else(|| i18n::text(key::FAV_ERROR_NUMBER).to_string())?;
                        let h: i32 = height
                            .parse()
                            .ok()
                            .filter(|n| *n > 0)
                            .ok_or_else(|| i18n::text(key::FAV_ERROR_NUMBER).to_string())?;
                        item.rdp.width = w;
                        item.rdp.height = h;
                    }
                }
                path = item.rdp.server.clone();
                item.exists = true;
            }
            _ => {
                if path.is_empty() && item.kind != Kind::Null {
                    return Err(i18n::text(key::FAV_ERROR_PATH).to_string());
                }
                if matches!(item.kind, Kind::Dir | Kind::File) {
                    item.exists = std::path::Path::new(&path).exists();
                    item.folder = std::path::Path::new(&path)
                        .parent()
                        .map(|p| p.to_string_lossy().into_owned())
                        .unwrap_or_default();
                } else {
                    item.exists = true;
                    item.folder.clear();
                }
            }
        }

        if name.is_empty() {
            return Err(i18n::text(key::FAV_ERROR_NAME).to_string());
        }
        item.name = name;
        item.full_path = path;
        Ok(item)
    }

    pub fn draw(&mut self, p: &mut Painter, area: RectF, hits: &mut Vec<HitRegion>) {
        self.area = area;
        self.field_rects.clear();
        self.controls.clear();
        let theme = p.theme.clone();
        // A click anywhere else must not reach the favourites behind.
        hits.push(HitRegion {
            rect: area,
            action: Action::Fav(super::panel::FavAction::EditorBlock),
            drag: false,
        });
        p.round_rect(area, 0.0, Rgba(0, 0, 0, 0x99));
        let w = (area.w - 16.0).clamp(120.0, 620.0);
        let h = (area.h - 16.0).clamp(120.0, 480.0);
        let r = RectF {
            x: area.x + (area.w - w) / 2.0,
            y: area.y + (area.h - h) / 2.0,
            w,
            h,
        };
        p.round_rect(r, 14.0, Rgba(theme.tint.0, theme.tint.1, theme.tint.2, 0xFF));
        p.round_rect(r, 14.0, crate::favorites::panel::faint(theme.text, 0x10));
        let title = match &self.subject {
            Subject::NewItem { .. } => i18n::text(key::FAV_NEW_ITEM),
            Subject::EditItem { .. } => i18n::text(key::FAV_EDIT_ITEM),
            Subject::NewFolder { .. } => i18n::text(key::FAV_NEW_FOLDER),
            Subject::RenameFolder { .. } => i18n::text(key::FAV_EDIT_FOLDER),
            Subject::Tab { .. } => i18n::text(key::FAV_TAB_SETTINGS),
        };
        p.text(
            title,
            RectF { x: r.x + 14.0, y: r.y + 8.0, w: r.w - 28.0, h: 24.0 },
            &TextStyle { size: 13.0, weight: 600, color: theme.text, ..TextStyle::default() },
        );
        let body = RectF {
            x: r.x + 12.0,
            y: r.y + 38.0,
            w: r.w - 24.0,
            h: (r.h - 38.0 - 50.0).max(20.0),
        };
        let footer_y = r.y + r.h - 38.0;
        let mut y = body.y - self.scroll;
        let label_w = LABEL_W.min(body.w * 0.32);

        p.push_clip(body);
        match self.subject.clone() {
            Subject::NewItem { .. } | Subject::EditItem { .. } => {
                // Kind: three choices per row.
                self.caption(p, body, &mut y, i18n::text(key::FAV_KIND));
                for (n, kind) in Kind::ALL.iter().copied().enumerate() {
                    let col = n % 3;
                    let row = n / 3;
                    let bw = (body.w - 2.0 * GAP) / 3.0;
                    let rect = RectF {
                        x: body.x + col as f32 * (bw + GAP),
                        y: y + row as f32 * (BUTTON_H + 4.0),
                        w: bw,
                        h: BUTTON_H,
                    };
                    self.button(p, body, hits, rect, kind_label(kind), self.kind == kind, super::panel::FavAction::EditorKind(kind));
                }
                y += 2.0 * (BUTTON_H + 4.0) + GAP;

                for &field in visible_fields(self.kind, self.multimon) {
                    match field {
                        FieldId::Name => {
                            self.field_row(p, body, hits, &mut y, FieldId::Name, label_w);
                        }
                        FieldId::Path => {
                            let browse = matches!(self.kind, Kind::Dir | Kind::File)
                                .then_some((i18n::text(key::FAV_BROWSE), super::panel::FavAction::EditorBrowsePath));
                            self.field_row_with_button(
                                p, body, hits, &mut y, FieldId::Path, label_w, browse,
                            );
                            if self.kind == Kind::File {
                                self.toggle_row(
                                    p,
                                    body,
                                    hits,
                                    &mut y,
                                    label_w,
                                    i18n::text(key::FAV_IS_EXCEL),
                                    self.is_excel,
                                    super::panel::FavAction::EditorToggleExcel,
                                );
                                self.caption(p, body, &mut y, i18n::text(key::FAV_DOUBLE_CLICK));
                                for (n, double) in DoubleClickKind::ALL.iter().copied().enumerate() {
                                    let col = n % 2;
                                    let row = n / 2;
                                    let bw = (body.w - GAP) / 2.0;
                                    let rect = RectF {
                                        x: body.x + col as f32 * (bw + GAP),
                                        y: y + row as f32 * (BUTTON_H + 4.0),
                                        w: bw,
                                        h: BUTTON_H,
                                    };
                                    self.button(
                                        p,
                                        body,
                                        hits,
                                        rect,
                                        double_label(double),
                                        self.double == double,
                                        super::panel::FavAction::EditorDouble(double),
                                    );
                                }
                                y += 2.0 * (BUTTON_H + 4.0) + GAP;
                            }
                        }
                        FieldId::Icon => {
                            self.field_row_with_button(
                                p,
                                body,
                                hits,
                                &mut y,
                                FieldId::Icon,
                                label_w,
                                Some((
                                    i18n::text(key::FAV_BROWSE),
                                    super::panel::FavAction::EditorBrowseIcon,
                                )),
                            );
                        }
                        FieldId::Args => {
                            self.field_row(p, body, hits, &mut y, FieldId::Args, label_w);
                        }
                        FieldId::Memo => {
                            self.field_row(p, body, hits, &mut y, FieldId::Memo, label_w);
                        }
                        FieldId::Color => {
                            self.color_row(p, body, hits, &mut y, label_w);
                        }
                        FieldId::Server => {
                            self.field_row(p, body, hits, &mut y, FieldId::Server, label_w);
                        }
                        FieldId::User => {
                            self.field_row(p, body, hits, &mut y, FieldId::User, label_w);
                        }
                        FieldId::Password => {
                            self.field_row(p, body, hits, &mut y, FieldId::Password, label_w);
                            self.toggle_row(
                                p,
                                body,
                                hits,
                                &mut y,
                                label_w,
                                i18n::text(key::FAV_RDP_MULTIMON),
                                self.multimon,
                                super::panel::FavAction::EditorToggleMultimon,
                            );
                        }
                        FieldId::Width => {
                            self.field_row(p, body, hits, &mut y, FieldId::Width, label_w);
                        }
                        FieldId::Height => {
                            self.field_row(p, body, hits, &mut y, FieldId::Height, label_w);
                        }
                        FieldId::Wait => {
                            self.field_row(p, body, hits, &mut y, FieldId::Wait, label_w);
                        }
                        FieldId::TabName | FieldId::TabPassword => {}
                    }
                }
            }
            Subject::NewFolder { .. } | Subject::RenameFolder { .. } => {
                self.field_row(p, body, hits, &mut y, FieldId::Name, label_w);
                self.field_row(p, body, hits, &mut y, FieldId::Icon, label_w);
                self.color_row(p, body, hits, &mut y, label_w);
            }
            Subject::Tab { .. } => {
                self.field_row(p, body, hits, &mut y, FieldId::TabName, label_w);
                self.field_row(p, body, hits, &mut y, FieldId::TabPassword, label_w);
                p.text(
                    i18n::text(key::FAV_PASSWORD_NOTE),
                    RectF { x: body.x, y, w: body.w, h: 30.0 },
                    &TextStyle { size: 10.5, color: theme.subtext, ..TextStyle::default() },
                );
                y += 30.0;
            }
        }
        p.pop_clip();
        self.content_h = (y + self.scroll - body.y).max(0.0);
        self.scroll = self.scroll.clamp(0.0, (self.content_h - body.h).max(0.0));

        // Footer: error line and buttons.
        if !self.error.is_empty() {
            p.text(
                &self.error,
                RectF { x: r.x + 14.0, y: footer_y - 18.0, w: r.w - 28.0, h: 16.0 },
                &TextStyle { size: 10.5, color: super::panel::error_color(&theme), ..TextStyle::default() },
            );
        }
        let save_label = i18n::text(key::FAV_SAVE);
        let cancel_label = i18n::text(key::FAV_CANCEL);
        let save_style = TextStyle {
            size: 10.5,
            weight: 600,
            ..TextStyle::default()
        };
        let cancel_style = TextStyle {
            size: 10.5,
            ..TextStyle::default()
        };
        let save_w = label_button_width_for(p, save_label, &save_style, 8.0, false);
        let cancel_w = label_button_width_for(p, cancel_label, &cancel_style, 8.0, false);
        let cancel = RectF {
            x: r.x + r.w - 14.0 - cancel_w,
            y: footer_y,
            w: cancel_w,
            h: 26.0,
        };
        let save = RectF {
            x: cancel.x - 6.0 - save_w,
            y: footer_y,
            w: save_w,
            h: 26.0,
        };
        self.button(p, r, hits, save, save_label, true, super::panel::FavAction::EditorSave);
        self.button(p, r, hits, cancel, cancel_label, false, super::panel::FavAction::EditorCancel);
    }

    fn caption(&self, p: &mut Painter, body: RectF, y: &mut f32, text: &str) {
        p.text(
            text,
            RectF { x: body.x, y: *y, w: body.w, h: 18.0 },
            &TextStyle { size: 10.5, color: p.theme.subtext, ..TextStyle::default() },
        );
        *y += 20.0;
    }

    #[allow(clippy::too_many_arguments)]
    fn field_row(
        &mut self,
        p: &mut Painter,
        body: RectF,
        hits: &mut Vec<HitRegion>,
        y: &mut f32,
        id: FieldId,
        label_w: f32,
    ) {
        self.field_row_with_button(p, body, hits, y, id, label_w, None);
    }

    #[allow(clippy::too_many_arguments)]
    fn field_row_with_button(
        &mut self,
        p: &mut Painter,
        body: RectF,
        hits: &mut Vec<HitRegion>,
        y: &mut f32,
        id: FieldId,
        label_w: f32,
        button: Option<(&str, super::panel::FavAction)>,
    ) {
        let row = RectF { x: body.x, y: *y, w: body.w, h: ROW_H };
        *y += ROW_H + 4.0;
        if row.y + row.h < body.y || row.y > body.y + body.h {
            return;
        }
        let theme = p.theme.clone();
        p.text(
            field_label(id, self.kind),
            RectF { x: row.x, y: row.y, w: label_w - 6.0, h: row.h },
            &TextStyle { size: 11.0, color: theme.subtext, ..TextStyle::default() },
        );
        let button_w = if let Some((label, _)) = button {
            let style = TextStyle {
                size: 10.5,
                ..TextStyle::default()
            };
            label_button_width_for(p, label, &style, 8.0, false)
        } else {
            0.0
        };
        let field_rect = RectF {
            x: row.x + label_w,
            y: row.y,
            w: (row.w - label_w - button_w - if button.is_some() { GAP } else { 0.0 }).max(30.0),
            h: row.h,
        };
        p.round_rect(field_rect, 6.0, crate::favorites::panel::faint(theme.text, 0x16));
        let Some(slot) = self.slots.iter_mut().find(|slot| slot.id == id) else {
            return;
        };
        let inner = RectF { x: field_rect.x + 7.0, w: field_rect.w - 14.0, ..field_rect };
        if slot.secret {
            slot.field.draw_secret(p, inner, "", 11.5);
        } else {
            slot.field.draw(p, inner, "", 11.5);
        }
        self.field_rects.push((id, field_rect));
        if let Some(seen) = clip(field_rect, body) {
            hits.push(HitRegion {
                rect: seen,
                action: Action::Fav(super::panel::FavAction::EditorFocus(id)),
                drag: false,
            });
        }
        if let Some((label, action)) = button {
            let rect = RectF {
                x: row.x + row.w - button_w,
                y: row.y,
                w: button_w,
                h: row.h,
            };
            self.button(p, body, hits, rect, label, false, action);
        }
    }

    fn color_row(
        &mut self,
        p: &mut Painter,
        body: RectF,
        hits: &mut Vec<HitRegion>,
        y: &mut f32,
        label_w: f32,
    ) {
        self.field_row(p, body, hits, y, FieldId::Color, label_w);
        let row_y = *y;
        *y += 22.0;
        if row_y > body.y + body.h || row_y + 22.0 < body.y {
            return;
        }
        let light = p.theme.is_light();
        let outline = Rgba(p.theme.text.0, p.theme.text.1, p.theme.text.2, 0x30);
        let mut x = body.x + label_w;
        for color in PALETTE {
            let rect = RectF { x, y: row_y + 2.0, w: 18.0, h: 18.0 };
            p.round_rect(rect, 4.0, color);
            if light {
                p.round_rect_stroke(rect, 4.0, 1.0, outline);
            }
            if let Some(seen) = clip(rect, body) {
                hits.push(HitRegion {
                    rect: seen,
                    action: Action::Fav(super::panel::FavAction::EditorColor(Some(color))),
                    drag: false,
                });
            }
            x += 22.0;
        }
        let label = i18n::text(key::FAV_DEFAULT_COLOR);
        let style = TextStyle {
            size: 10.5,
            ..TextStyle::default()
        };
        let w = label_button_width_for(p, label, &style, 8.0, false);
        let rect = RectF { x, y: row_y + 2.0, w, h: 18.0 };
        self.button(p, body, hits, rect, label, false, super::panel::FavAction::EditorColor(None));
    }

    #[allow(clippy::too_many_arguments)]
    fn toggle_row(
        &mut self,
        p: &mut Painter,
        body: RectF,
        hits: &mut Vec<HitRegion>,
        y: &mut f32,
        label_w: f32,
        label: &str,
        on: bool,
        action: super::panel::FavAction,
    ) {
        let row = RectF { x: body.x, y: *y, w: body.w, h: ROW_H };
        *y += ROW_H + 4.0;
        if row.y + row.h < body.y || row.y > body.y + body.h {
            return;
        }
        let theme = p.theme.clone();
        p.text(
            label,
            RectF { x: row.x, y: row.y, w: label_w + 80.0, h: row.h },
            &TextStyle { size: 11.0, color: theme.subtext, ..TextStyle::default() },
        );
        let rect = RectF { x: row.x + label_w, y: row.y, w: 64.0, h: row.h };
        self.button(p, body, hits, rect, if on { "ON" } else { "OFF" }, on, action);
    }

    #[allow(clippy::too_many_arguments)]
    fn button(
        &mut self,
        p: &mut Painter,
        clip_to: RectF,
        hits: &mut Vec<HitRegion>,
        rect: RectF,
        label: &str,
        on: bool,
        action: super::panel::FavAction,
    ) {
        let theme = p.theme.clone();
        if rect.y + rect.h >= clip_to.y && rect.y <= clip_to.y + clip_to.h {
            p.round_rect(
                rect,
                6.0,
                if on { crate::favorites::panel::faint(theme.accent, 0x44) } else { crate::favorites::panel::faint(theme.text, 0x18) },
            );
            draw_label_button(
                p,
                rect,
                label,
                &TextStyle {
                    size: 10.5,
                    weight: if on { 600 } else { 400 },
                    color: if on { theme.text } else { theme.subtext },
                    align: Align::Center,
                    ..TextStyle::default()
                },
            );
            if let Some(seen) = clip(rect, clip_to) {
                hits.push(HitRegion {
                    rect: seen,
                    action: Action::Fav(action.clone()),
                    drag: false,
                });
                self.controls.push((seen, action));
            }
        }
    }
}

fn clip(r: RectF, c: RectF) -> Option<RectF> {
    let left = r.x.max(c.x);
    let right = (r.x + r.w).min(c.x + c.w);
    let top = r.y.max(c.y);
    let bottom = (r.y + r.h).min(c.y + c.h);
    (right > left && bottom > top).then_some(RectF {
        x: left,
        y: top,
        w: right - left,
        h: bottom - top,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_kind_shows_only_its_fields() {
        use FieldId::*;
        assert_eq!(
            visible_fields(Kind::Dir, false),
            &[Name, Path, Icon, Memo, Color]
        );
        assert_eq!(
            visible_fields(Kind::File, false),
            &[Name, Path, Icon, Args, Memo, Color]
        );
        assert_eq!(
            visible_fields(Kind::Command, false),
            &[Name, Path, Args, Icon, Memo, Color]
        );
        assert_eq!(
            visible_fields(Kind::Url, false),
            &[Name, Path, Icon, Memo, Color]
        );
        assert_eq!(visible_fields(Kind::Null, false), &[Name, Memo, Color]);
    }

    #[test]
    fn remote_desktop_hides_the_size_for_all_monitors() {
        use FieldId::*;
        assert_eq!(
            visible_fields(Kind::RemoteDesktop, false),
            &[Name, Server, User, Password, Width, Height, Wait, Icon, Memo, Color]
        );
        assert_eq!(
            visible_fields(Kind::RemoteDesktop, true),
            &[Name, Server, User, Password, Wait, Icon, Memo, Color]
        );
    }

    #[test]
    fn tab_order_skips_fields_the_kind_does_not_show() {
        use FieldId::*;
        let fields = visible_fields(Kind::Command, false);
        assert_eq!(next_field(fields, Path), Some(Args));
        assert_eq!(next_field(fields, Color), Some(Name));
        assert_eq!(next_field(fields, Icon), Some(Memo));
        assert_eq!(next_field(&[], Name), None);
    }

    #[test]
    fn a_null_item_needs_only_a_name() {
        let mut editor = Editor::add_item("folder", Kind::Null);
        editor.set_text(FieldId::Name, "Separator".into());
        let EditValue::Item(item) = editor.commit().expect("a named null item is valid") else {
            panic!("an item was expected");
        };
        assert_eq!(item.kind, Kind::Null);
        assert_eq!(item.name, "Separator");
        assert!(item.full_path.is_empty());
    }

    #[test]
    fn changing_kind_keeps_values_typed_in_hidden_fields() {
        let mut editor = Editor::add_item("folder", Kind::File);
        editor.set_text(FieldId::Name, "Report".into());
        editor.set_text(FieldId::Path, "C:\\Work\\report.xlsx".into());
        editor.set_text(FieldId::Args, "/read-only".into());
        editor.kind = Kind::Null;
        editor.kind = Kind::File;
        assert_eq!(editor.text(FieldId::Name), "Report");
        assert_eq!(editor.text(FieldId::Path), "C:\\Work\\report.xlsx");
        assert_eq!(editor.text(FieldId::Args), "/read-only");
    }
}