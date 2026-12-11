//! The Favourites tab: chips for the first generation's favourite files, the
//! folder tree below them, and a search box. Read-only for now.

use std::collections::HashMap;
use std::time::{Duration, Instant};

use windows::Win32::UI::Input::KeyboardAndMouse::VIRTUAL_KEY;

use super::{Folder, Kind, Tab, load_tabs, matching_items};
use crate::config::Rgba;
use crate::events::AppEvent;
use crate::i18n::{self, key};
use crate::layout::RectF;
use crate::log;
use crate::panels::{Ctx, Panel, PanelId};
use crate::ui::field::Field;
use crate::ui::hit::{Action, HitRegion};
use crate::ui::painter::{Align, Painter, TextStyle};

const TAB_H: f32 = 26.0;
const TAB_GAP: f32 = 4.0;
const SEARCH_H: f32 = 28.0;
const ROW_H: f32 = 26.0;
const GAP: f32 = 6.0;
const INDENT: f32 = 14.0;
const WHEEL_STEP: f32 = 3.0 * ROW_H;
/// A second click of a double-click must not open the item twice.
const AGAIN: Duration = Duration::from_millis(700);

const GLYPH_SEARCH: char = '\u{E721}';
const GLYPH_RIGHT: char = '\u{E76C}';
const GLYPH_DOWN: char = '\u{E70D}';
const GLYPH_FOLDER: char = '\u{E8B7}';
const GLYPH_FILE: char = '\u{E7C3}';
const GLYPH_COMMAND: char = '\u{E756}';
const GLYPH_URL: char = '\u{E774}';
const GLYPH_RDP: char = '\u{E7F4}';

#[derive(Clone, Debug, PartialEq)]
pub enum FavAction {
    SelectTab(usize),
    ToggleFolder(String),
    Open(usize),
    FocusSearch,
}

#[derive(Clone, Debug)]
enum Row {
    Folder {
        depth: usize,
        id: String,
        name: String,
        color: Option<Rgba>,
        expanded: bool,
        has_children: bool,
    },
    Item { depth: usize, index: usize },
}

pub struct FavoritesPanel {
    tabs: Vec<Tab>,
    selected: usize,
    search: Field,
    scroll: f32,
    tab_scroll: f32,
    list: RectF,
    tabs_rect: RectF,
    search_rect: RectF,
    over_list: bool,
    over_tabs: bool,
    /// Folder id -> expanded, over the value in the file for this session.
    expanded: HashMap<String, bool>,
    last_launch: Option<(usize, usize, Instant)>,
}

impl FavoritesPanel {
    pub fn new() -> Self {
        FavoritesPanel {
            tabs: Vec::new(),
            selected: 0,
            search: Field::default(),
            scroll: 0.0,
            tab_scroll: 0.0,
            list: RectF::default(),
            tabs_rect: RectF::default(),
            search_rect: RectF::default(),
            over_list: false,
            over_tabs: false,
            expanded: HashMap::new(),
            last_launch: None,
        }
    }

    fn reload(&mut self) {
        let was = self.tabs.get(self.selected).map(|tab| tab.file_name.clone());
        self.tabs = load_tabs();
        self.selected = was
            .and_then(|file| self.tabs.iter().position(|tab| tab.file_name == file))
            .unwrap_or(0)
            .min(self.tabs.len().saturating_sub(1));
        self.scroll = 0.0;
        self.tab_scroll = 0.0;
    }

    fn is_expanded(&self, folder: &Folder) -> bool {
        self.expanded.get(&folder.id).copied().unwrap_or(folder.expanded)
    }

    fn tab_title(&self, tab: &Tab) -> String {
        if tab.name.trim().is_empty() {
            i18n::text(key::FAVORITES_UNTITLED).to_string()
        } else {
            tab.name.clone()
        }
    }

    fn open_item(&mut self, index: usize, ctx: &mut Ctx) {
        let Some(favorite) = self.tabs.get(self.selected).and_then(|tab| tab.items.get(index)) else {
            return;
        };
        let plan = favorite.launch_plan();
        if plan == super::launch::LaunchPlan::Nothing {
            return;
        }
        let now = Instant::now();
        if let Some((tab, item, at)) = self.last_launch {
            if tab == self.selected && item == index && now.duration_since(at) < AGAIN {
                return;
            }
        }
        self.last_launch = Some((self.selected, index, now));
        log::debug(&format!("favourites: open {} ({:?})", favorite.name, favorite.kind));
        super::launch::execute(plan);
        ctx.tx.send(AppEvent::CloseIsland);
    }

    fn draw_tabs(&mut self, p: &mut Painter, r: RectF, hits: &mut Vec<HitRegion>) {
        if self.tabs.is_empty() {
            return;
        }
        let theme = p.theme.clone();
        let style = TextStyle { size: 12.0, ..TextStyle::default() };
        let titles: Vec<String> = self.tabs.iter().map(|tab| self.tab_title(tab)).collect();
        let widths: Vec<f32> = titles
            .iter()
            .map(|title| (p.text_width(title, &style) + 22.0).clamp(44.0, 140.0))
            .collect();
        let total: f32 = widths.iter().sum::<f32>() + TAB_GAP * (self.tabs.len().saturating_sub(1)) as f32;
        self.tab_scroll = self.tab_scroll.clamp(0.0, (total - r.w).max(0.0));
        let mut x = if total <= r.w { r.x + (r.w - total) / 2.0 } else { r.x - self.tab_scroll };

        p.push_clip(r);
        for (i, _tab) in self.tabs.iter().enumerate() {
            let chip = RectF { x, y: r.y + 1.0, w: widths[i], h: r.h - 2.0 };
            if chip.x + chip.w >= r.x && chip.x <= r.x + r.w {
                let on = i == self.selected;
                let bg = if on { faint(theme.accent, 0x38) } else { faint(theme.text, 0x10) };
                p.round_rect(chip, chip.h / 2.0, bg);
                let color = if on { theme.text } else { theme.subtext };
                p.text(
                    &titles[i],
                    RectF { x: chip.x + 8.0, w: chip.w - 16.0, ..chip },
                    &TextStyle {
                        size: 12.0,
                        weight: if on { 600 } else { 400 },
                        color,
                        align: Align::Center,
                        ..TextStyle::default()
                    },
                );
                if let Some(seen) = clip_rect(chip, r) {
                    hits.push(HitRegion { rect: seen, action: Action::Fav(FavAction::SelectTab(i)), drag: false });
                }
            }
            x += widths[i] + TAB_GAP;
        }
        p.pop_clip();
    }

    fn draw_search(&mut self, p: &mut Painter, r: RectF, hits: &mut Vec<HitRegion>) {
        let theme = p.theme.clone();
        p.round_rect(r, r.h / 2.0, faint(theme.text, if self.search.active() { 0x22 } else { 0x12 }));
        p.icon(GLYPH_SEARCH, RectF { x: r.x + 8.0, w: 18.0, ..r }, 11.0, theme.subtext);
        self.search.draw(
            p,
            RectF { x: r.x + 30.0, w: r.w - 38.0, ..r },
            i18n::text(key::FAVORITES_SEARCH),
            12.0,
        );
        hits.push(HitRegion { rect: r, action: Action::Fav(FavAction::FocusSearch), drag: false });
    }

    fn rows(&self, tab: &Tab, query: &str) -> Vec<Row> {
        let mut rows = Vec::new();
        if !query.is_empty() {
            for index in matching_items(tab, query) {
                rows.push(Row::Item { depth: 0, index });
            }
        } else if tab.roots.is_empty() {
            // Some old files only have DataDic; show them rather than nothing.
            for index in 0..tab.items.len() {
                rows.push(Row::Item { depth: 0, index });
            }
        } else {
            for root in &tab.roots {
                flatten(root, 0, &self.expanded, &mut rows);
            }
        }
        rows
    }

    fn draw_list(&mut self, p: &mut Painter, r: RectF, hits: &mut Vec<HitRegion>) {
        let theme = p.theme.clone();
        let Some(tab) = self.tabs.get(self.selected) else { return };
        let query = self.search.text.trim().to_string();
        let rows = self.rows(tab, &query);
        if rows.is_empty() {
            let message = if query.is_empty() { key::FAVORITES_NO_ITEMS } else { key::FAVORITES_NO_MATCH };
            p.text(
                i18n::text(message),
                RectF { h: 20.0, ..r },
                &TextStyle { size: 12.0, color: theme.subtext, ..TextStyle::default() },
            );
            return;
        }

        let all = rows.len() as f32 * ROW_H;
        self.scroll = self.scroll.clamp(0.0, (all - r.h).max(0.0));
        p.push_clip(r);
        for (n, row) in rows.iter().enumerate() {
            let y = r.y + n as f32 * ROW_H - self.scroll;
            if y + ROW_H <= r.y || y >= r.y + r.h {
                continue;
            }
            let line = RectF { x: r.x, y, w: r.w, h: ROW_H };
            match row {
                Row::Folder { depth, id, name, color, expanded, has_children } => {
                    let indent = *depth as f32 * INDENT;
                    if *has_children {
                        p.icon(
                            if *expanded { GLYPH_DOWN } else { GLYPH_RIGHT },
                            RectF { x: line.x + 2.0 + indent, w: 14.0, ..line },
                            9.0,
                            theme.subtext,
                        );
                    }
                    p.icon(
                        GLYPH_FOLDER,
                        RectF { x: line.x + 18.0 + indent, w: 16.0, ..line },
                        12.0,
                        color.unwrap_or(theme.text),
                    );
                    let text_x = line.x + 38.0 + indent;
                    let title = if name.trim().is_empty() { i18n::text(key::FAVORITES_UNTITLED) } else { name };
                    p.text(
                        title,
                        RectF { x: text_x, w: (line.x + line.w - text_x - 6.0).max(0.0), ..line },
                        &TextStyle {
                            size: 12.0,
                            weight: 600,
                            color: color.unwrap_or(theme.text),
                            ..TextStyle::default()
                        },
                    );
                    if let Some(seen) = clip_rect(line, r) {
                        hits.push(HitRegion {
                            rect: seen,
                            action: Action::Fav(FavAction::ToggleFolder(id.clone())),
                            drag: false,
                        });
                    }
                }
                Row::Item { depth, index } => {
                    let Some(favorite) = tab.items.get(*index) else { continue };
                    let indent = *depth as f32 * INDENT;
                    let missing = favorite.is_missing();
                    let base = favorite.font_color.unwrap_or(theme.text);
                    let color = if missing { dim(base) } else { base };
                    p.icon(
                        kind_glyph(favorite.kind),
                        RectF { x: line.x + 18.0 + indent, w: 16.0, ..line },
                        12.0,
                        color,
                    );
                    let text_x = line.x + 38.0 + indent;
                    let mut name_w = (line.x + line.w - text_x - 6.0).max(0.0);
                    if !query.is_empty() {
                        let hint = if !favorite.folder_name.is_empty() {
                            favorite.folder_name.as_str()
                        } else {
                            favorite.folder.as_str()
                        };
                        if !hint.is_empty() {
                            let style = TextStyle { size: 10.5, color: theme.subtext, ..TextStyle::default() };
                            let w = (p.text_width(hint, &style) + 8.0).min(line.w * 0.35);
                            p.text(
                                hint,
                                RectF { x: line.x + line.w - w - 4.0, w, ..line },
                                &style,
                            );
                            name_w = (name_w - w - 4.0).max(0.0);
                        }
                    }
                    p.text(
                        &favorite.name,
                        RectF { x: text_x, w: name_w, ..line },
                        &TextStyle { size: 12.0, color, ..TextStyle::default() },
                    );
                    if let Some(seen) = clip_rect(line, r) {
                        hits.push(HitRegion {
                            rect: seen,
                            action: Action::Fav(FavAction::Open(*index)),
                            drag: false,
                        });
                    }
                }
            }
        }
        p.pop_clip();
    }
}

fn flatten(folder: &Folder, depth: usize, expanded: &HashMap<String, bool>, rows: &mut Vec<Row>) {
    let is_expanded = expanded.get(&folder.id).copied().unwrap_or(folder.expanded);
    rows.push(Row::Folder {
        depth,
        id: folder.id.clone(),
        name: folder.name.clone(),
        color: folder.color,
        expanded: is_expanded,
        has_children: !folder.children.is_empty() || !folder.items.is_empty(),
    });
    if !is_expanded {
        return;
    }
    for child in &folder.children {
        flatten(child, depth + 1, expanded, rows);
    }
    for &index in &folder.items {
        rows.push(Row::Item { depth: depth + 1, index });
    }
}

fn kind_glyph(kind: Kind) -> char {
    match kind {
        Kind::Dir => GLYPH_FOLDER,
        Kind::File | Kind::Null => GLYPH_FILE,
        Kind::Command => GLYPH_COMMAND,
        Kind::Url => GLYPH_URL,
        Kind::RemoteDesktop => GLYPH_RDP,
    }
}

fn faint(c: Rgba, a: u8) -> Rgba {
    Rgba(c.0, c.1, c.2, a)
}

fn dim(c: Rgba) -> Rgba {
    Rgba(c.0, c.1, c.2, ((c.3 as u16 * 0x70) / 0xFF) as u8)
}

fn clip_rect(r: RectF, clip: RectF) -> Option<RectF> {
    let left = r.x.max(clip.x);
    let right = (r.x + r.w).min(clip.x + clip.w);
    let top = r.y.max(clip.y);
    let bottom = (r.y + r.h).min(clip.y + clip.h);
    (right > left && bottom > top).then_some(RectF { x: left, y: top, w: right - left, h: bottom - top })
}

impl Panel for FavoritesPanel {
    fn id(&self) -> PanelId {
        PanelId::Favorites
    }

    fn on_open(&mut self, _ctx: &mut Ctx) {
        // Read-only: pick up what the first generation has saved since.
        self.reload();
    }

    fn on_close(&mut self, _ctx: &mut Ctx) {
        self.search.release();
    }

    fn draw(&mut self, p: &mut Painter, area: RectF, hits: &mut Vec<HitRegion>) {
        if self.tabs.is_empty() {
            let theme = p.theme.clone();
            p.text(
                i18n::text(key::FAVORITES_EMPTY),
                RectF { h: 20.0, ..area },
                &TextStyle { size: 12.0, color: theme.subtext, ..TextStyle::default() },
            );
            return;
        }
        let tabs = RectF { h: TAB_H, ..area };
        self.tabs_rect = tabs;
        self.draw_tabs(p, tabs, hits);

        let search = RectF { x: area.x, y: area.y + TAB_H + GAP, w: area.w, h: SEARCH_H };
        self.search_rect = search;
        self.draw_search(p, search, hits);

        let list = RectF {
            x: area.x,
            y: search.y + search.h + GAP,
            w: area.w,
            h: (area.y + area.h - search.y - search.h - GAP).max(0.0),
        };
        self.list = list;
        self.draw_list(p, list, hits);
    }

    fn on_action(&mut self, action: &Action, ctx: &mut Ctx) -> bool {
        let Action::Fav(action) = action else { return false };
        match action {
            FavAction::SelectTab(index) => {
                if *index < self.tabs.len() {
                    self.selected = *index;
                    self.scroll = 0.0;
                    self.search.text.clear();
                    self.search.release();
                }
            }
            FavAction::ToggleFolder(id) => {
                let current = self
                    .tabs
                    .get(self.selected)
                    .and_then(|tab| find_folder(&tab.roots, id))
                    .map(|folder| self.is_expanded(folder))
                    .unwrap_or(true);
                self.expanded.insert(id.clone(), !current);
            }
            FavAction::Open(index) => self.open_item(*index, ctx),
            FavAction::FocusSearch => self.search.focus(ctx.hwnd),
        }
        true
    }

    fn on_event(&mut self, _event: &AppEvent, _ctx: &mut Ctx) -> bool {
        false
    }

    fn on_char(&mut self, c: char, _ctx: &mut Ctx) -> bool {
        if !self.search.active() {
            return false;
        }
        match c {
            '\u{1b}' | '\r' => self.search.release(),
            _ => {
                self.search.type_char(c);
                self.scroll = 0.0;
            }
        }
        true
    }

    fn on_key(&mut self, _key: VIRTUAL_KEY, _ctx: &mut Ctx) -> bool {
        false
    }

    fn on_press(&mut self, x: f32, y: f32, ctx: &mut Ctx) -> bool {
        if self.search_rect.contains(x, y) {
            self.search.focus(ctx.hwnd);
            return true;
        }
        false
    }

    fn on_hover(&mut self, x: f32, y: f32, _ctx: &mut Ctx) -> bool {
        self.over_list = self.list.contains(x, y);
        self.over_tabs = self.tabs_rect.contains(x, y);
        false
    }

    fn on_wheel(&mut self, delta: i32) -> bool {
        if self.over_tabs {
            self.tab_scroll -= delta as f32 / 120.0 * 80.0;
        } else if self.over_list {
            self.scroll -= delta as f32 / 120.0 * WHEEL_STEP;
        } else {
            return false;
        }
        true
    }

    fn holds_open(&self) -> bool {
        self.search.has_keyboard()
    }
}

fn find_folder<'a>(roots: &'a [Folder], id: &str) -> Option<&'a Folder> {
    for folder in roots {
        if folder.id == id {
            return Some(folder);
        }
        if let Some(found) = find_folder(&folder.children, id) {
            return Some(found);
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    const PICTURE_YAML: &str = r#"ID: 22222222-2222-2222-2222-222222222222
TabName: Links
TreeList:
  work:
    ID: work
    Name: Work
    IsExpanded: true
    Children: {}
  play:
    ID: play
    Name: Play
    IsExpanded: false
    Children: {}
DataDic:
  work:
    a:
      ID: a
      Name: Projects
      FullPath: C:\Work
      Kind: Dir
      Exists: true
    b:
      ID: b
      Name: Site
      FullPath: https://example.com/
      Kind: Url
      Exists: true
  play:
    c:
      ID: c
      Name: Desktop
      Kind: RemoteDesktop
      RemoteDesktopServer: server.example.com
      Exists: true
"#;

    #[test]
    #[ignore = "a picture for the README"]
    fn picture_favorites() {
        let tab = crate::favorites::parse_tab(PICTURE_YAML, "22222222-2222-2222-2222-222222222222.yaml").unwrap();
        let mut panel = FavoritesPanel::new();
        panel.tabs = vec![tab];
        crate::ui::painter::shot::tab(PanelId::Favorites, |p, area, hits| panel.draw(p, area, hits));
    }
}