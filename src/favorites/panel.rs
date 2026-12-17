//! The Favourites tab: tabs on top, a folder tree on the left and the items
//! of the selected folder on the right. Editing, menus and drag & drop all
//! write back to the first generation's `FavoriteData\*.yaml`.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use windows::Win32::Foundation::HWND;
use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetKeyState, ReleaseCapture, VIRTUAL_KEY, VK_CONTROL, VK_ESCAPE, VK_LEFT, VK_RETURN,
    VK_RIGHT, VK_SPACE, VK_TAB,
};
use windows::Win32::UI::WindowsAndMessaging::{
    IDYES, MB_DEFBUTTON2, MB_ICONQUESTION, MB_SETFOREGROUND, MB_YESNO, MessageBoxW,
    SetForegroundWindow,
};
use windows::core::{HSTRING, PCWSTR, w};

use super::editor::{EditValue, Editor, FieldId, Outcome, RdpScreen, Subject};
use super::{
    DoubleClickKind, Favorite, Folder, Kind, News, Tab, TabOrigin, extract_url, kind_label,
    load_tabs, matching_items, new_id, picker,
};
use crate::config::{Config, Rgba, Theme, contrast_ratio};
use crate::events::{AppEvent, EventSender};
use crate::i18n::{self, key};
use crate::layout::RectF;
use crate::log;
use crate::panels::{Ctx, Panel, PanelId};
use crate::team_sync::{self, EditLock, Refresh};
use crate::ui::field::Field;
use crate::ui::hit::{Action, HitRegion};
use crate::ui::painter::{Align, Painter, TextStyle, tab_chip_width_for};
use crate::ui::tooltip::{IconTips, LinesTip, MeasuredTooltip, Tooltip, measure_label};

const TAB_H: f32 = 26.0;
const TAB_GAP: f32 = 4.0;
const SEARCH_H: f32 = 28.0;
const ROW_H: f32 = 24.0;

/// Row height following the app-wide text size.
fn row_h() -> f32 {
    crate::ui::painter::scaled_row(ROW_H)
}
const ITEM_H: f32 = 28.0;
const ITEM_GAP: f32 = 2.0;

fn item_h() -> f32 {
    crate::ui::painter::scaled_row(ITEM_H)
}

/// The distance between the tops of two neighbouring item rows.
fn item_pitch(row_h: f32) -> f32 {
    row_h + ITEM_GAP
}

/// The height of `count` rows and the gaps between them.
fn items_height(count: usize, row_h: f32) -> f32 {
    if count == 0 {
        0.0
    } else {
        count as f32 * row_h + (count - 1) as f32 * ITEM_GAP
    }
}

/// The actual rectangle of item row `n`, without the gap below it.
fn item_row_rect(rows: RectF, n: usize, scroll: f32, row_h: f32) -> RectF {
    RectF {
        x: rows.x,
        y: rows.y + n as f32 * item_pitch(row_h) - scroll,
        w: rows.w,
        h: row_h,
    }
}

const GAP: f32 = 6.0;
const INDENT: f32 = 14.0;
const DOUBLE_CLICK: Duration = Duration::from_millis(450);
const DRAG_START: f32 = 4.0;
const TAB_PLUS_W: f32 = 26.0;
const ERROR: Rgba = Rgba(0xFF, 0x8A, 0x80, 0xFF);
const ERROR_ON_LIGHT: Rgba = Rgba(0xB0, 0x2A, 0x24, 0xFF);

pub(crate) fn error_color(theme: &Theme) -> Rgba {
    if theme.is_light() { ERROR_ON_LIGHT } else { ERROR }
}

/// A stored colour can be white or a pastel from the first generation.
/// Keep its hue, but darken it until it can be read on a light island.
pub(super) fn readable_color(color: Rgba, theme: &Theme) -> Rgba {
    if !theme.is_light() {
        return color;
    }
    let bg = Rgba(theme.tint.0, theme.tint.1, theme.tint.2, 0xFF);
    if contrast_ratio(color, bg) >= 4.5 {
        return color;
    }
    for step in 1..=20 {
        let scale = (20 - step) as f32 / 20.0;
        let channel = |v: u8| (f32::from(v) * scale).round() as u8;
        let darker = Rgba(channel(color.0), channel(color.1), channel(color.2), color.3);
        if contrast_ratio(darker, bg) >= 4.5 {
            return darker;
        }
    }
    theme.text
}

const GLYPH_SEARCH: char = '\u{E721}';
const GLYPH_RIGHT: char = '\u{E76C}';
const GLYPH_DOWN: char = '\u{E70D}';
const GLYPH_FOLDER: char = '\u{E8B7}';
const GLYPH_FILE: char = '\u{E7C3}';
const GLYPH_COMMAND: char = '\u{E756}';
const GLYPH_URL: char = '\u{E774}';
const GLYPH_RDP: char = '\u{E7F4}';
const GLYPH_ADD: char = '\u{E710}';
const GLYPH_EDIT: char = '\u{E70F}';
const GLYPH_SAVE: char = '\u{E74E}';
const GLYPH_SETTINGS: char = '\u{E713}';
const GLYPH_LOCK: char = '\u{E72E}';

#[derive(Clone, Debug, PartialEq)]
pub enum FavAction {
    SelectTab(usize),
    TabMenu(usize),
    AddTab,
    ToggleFolder(String),
    SelectFolder(String),
    SelectItem(usize),
    OpenItem(usize),
    FocusSearch,
    ClearSearch,
    AddFolder(Option<String>),
    AddItem,
    EditFolder(String),
    DeleteFolder(String),
    EditItem(usize),
    DuplicateItem(usize),
    DeleteItem(usize),
    OpenItemFolder(usize),
    CopyPath(usize),
    CopyFolderPath(usize),
    ReadOnlyItem(usize),
    CopyOpenItem(usize),
    Properties(usize),
    EditorBlock,
    EditorFocus(FieldId),
    EditorKind(Kind),
    EditorToggleColor,
    EditorIconAuto(bool),
    EditorDoubleOpen,
    EditorDouble(DoubleClickKind),
    EditorRdpScreenOpen,
    EditorRdpScreen(RdpScreen),
    EditorToggleExcel,
    EditorToggleMultimon,
    EditorColor(Option<Rgba>),
    EditorBrowsePath,
    EditorBrowseIcon,
    EditorSave,
    EditorCancel,
    LaunchBlock,
    LaunchCancel,
    LaunchRun,
    EditModeButton,
    TabSettings,
    /// Reload the shared tabs, discarding unsaved edits.
    ReloadTeam,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum LaunchFocus {
    Cancel,
    Run,
}

/// A team item waiting for its run confirmation. The plan is the exact one
/// that will run; cancelling drops it without touching the item.
struct PendingLaunch {
    name: String,
    confirmation: super::launch::TeamLaunchConfirmation,
    plan: super::launch::LaunchPlan,
    focus: LaunchFocus,
}

#[derive(Clone, Debug)]
struct TreeRow {
    rect: RectF,
    id: String,
    depth: usize,
    has_children: bool,
    expanded: bool,
}

#[derive(Clone, Debug)]
struct ItemRow {
    rect: RectF,
    index: usize,
}

#[derive(Clone, Debug, PartialEq)]
enum DropTarget {
    Folder(String),
    Root,
    Item(usize),
    ListEnd,
}

#[derive(Clone, Debug)]
enum DragKind {
    Item(usize),
    Folder(String),
}

#[derive(Clone, Debug)]
struct Drag {
    kind: DragKind,
    start: (f32, f32),
    moved: bool,
    target: Option<DropTarget>,
}

/// A favourites tab being dragged. `grab` keeps the point that was pressed
/// under the pointer; `to` is `None` while the pointer is outside the strip.
#[derive(Clone, Debug)]
struct TabDrag {
    from: usize,
    start: (f32, f32),
    grab: f32,
    width: f32,
    x: f32,
    moved: bool,
    to: Option<usize>,
}

#[derive(Clone, Debug)]
enum MenuAction {
    AddTab,
    EnterEditMode(usize),
    RenameTab(usize),
    DeleteTab(usize),
    MoveTab(usize, isize),
    AddRootFolder,
    AddChildFolder(String),
    RenameFolder(String),
    DeleteFolder(String),
    MoveFolder(String, isize),
    AddItem,
    OpenItem(usize),
    OpenFolder(usize),
    ReadOnly(usize),
    CopyOpen(usize),
    CopyPath(usize),
    CopyFolderPath(usize),
    EditItem(usize),
    DuplicateItem(usize),
    DeleteItem(usize),
    MoveItemTo(usize, String),
    Properties(usize),
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum FavTip {
    AddTab,
    Search,
    AddFolder,
    ReloadTeam,
    Color,
}

fn fav_tip_key(tip: FavTip) -> &'static str {
    match tip {
        FavTip::AddTab => key::FAV_ADD_TAB,
        FavTip::Search => key::TIP_SEARCH,
        FavTip::AddFolder => key::FAV_ADD_FOLDER,
        FavTip::ReloadTeam => key::TEAM_RELOAD,
        FavTip::Color => key::FAV_COLOR,
    }
}

pub struct FavoritesPanel {
    tabs: Vec<Tab>,
    selected: usize,
    selected_folder: Option<String>,
    selected_item: Option<usize>,
    search: Field,
    tree_scroll: f32,
    list_scroll: f32,
    tab_scroll: f32,
    area: RectF,
    tabs_rect: RectF,
    search_rect: RectF,
    search_pressed: bool,
    tree_rect: RectF,
    list_rect: RectF,
    /// Whole panes, including their headers, for menus and drops.
    tree_area: RectF,
    list_area: RectF,
    over_tree: bool,
    over_list: bool,
    over_tabs: bool,
    /// The item under the pointer, for its hover tooltip.
    hover_item: Option<usize>,
    /// Folder id -> expanded, over the value in the file for this session.
    expanded: HashMap<String, bool>,
    last_click: Option<(usize, Instant)>,
    editor: Option<Editor>,
    editor_pressed: bool,
    pending_launch: Option<PendingLaunch>,
    menu_open: bool,
    tree_rows: Vec<TreeRow>,
    item_rows: Vec<ItemRow>,
    tab_rects: Vec<(RectF, usize)>,
    tab_drag: Option<TabDrag>,
    tab_widths: Vec<f32>,
    tab_start: f32,
    drag: Option<Drag>,
    drop_hover: Option<DropTarget>,
    /// The one tab currently in edit mode, by stable tab key. Every tab is
    /// edit-locked by default, as in the first generation.
    editing_tab: Option<String>,
    /// A tab with changes not yet written by the Save button. Kept across
    /// pocket close if the close-time save fails.
    dirty_tab: Option<String>,
    status: String,
    /// Team tabs are present only while this is on. `team_root` is resolved
    /// once per open/config change, never while disabled.
    team_enabled: bool,
    team_root: Option<PathBuf>,
    team_display_name: String,
    /// Somebody else changed a shared tab while this side is editing.
    external_update: bool,
    team_setting_stamp: team_sync::RevisionStamp,
    /// The team edit lock for the tab in edit mode, as the first
    /// generation held one per favourite tab.
    edit_lock: Option<EditLock>,
    poll_generation: u64,
    poll_in_flight: bool,
    last_poll: Instant,
    tx: Option<EventSender>,
    open: bool,
    /// Stamps of the files the loaded tabs came from; reopening with
    /// the same signature keeps them instead of re-parsing every YAML.
    loaded_signature: Option<Vec<super::FileStamp>>,
    tips: IconTips<FavTip>,
}

impl FavoritesPanel {
    pub fn new() -> Self {
        FavoritesPanel {
            tabs: Vec::new(),
            selected: 0,
            selected_folder: None,
            selected_item: None,
            search: Field::default(),
            tree_scroll: 0.0,
            list_scroll: 0.0,
            tab_scroll: 0.0,
            area: RectF::default(),
            tabs_rect: RectF::default(),
            search_rect: RectF::default(),
            search_pressed: false,
            tree_rect: RectF::default(),
            list_rect: RectF::default(),
            tree_area: RectF::default(),
            list_area: RectF::default(),
            over_tree: false,
            over_list: false,
            over_tabs: false,
            hover_item: None,
            expanded: HashMap::new(),
            last_click: None,
            editor: None,
            editor_pressed: false,
            pending_launch: None,
            menu_open: false,
            tree_rows: Vec::new(),
            item_rows: Vec::new(),
            tab_rects: Vec::new(),
            tab_drag: None,
            tab_widths: Vec::new(),
            tab_start: 0.0,
            drag: None,
            drop_hover: None,
            editing_tab: None,
            dirty_tab: None,
            status: String::new(),
            team_enabled: false,
            team_root: None,
            team_display_name: String::new(),
            external_update: false,
            team_setting_stamp: team_sync::RevisionStamp::default(),
            edit_lock: None,
            poll_generation: 0,
            poll_in_flight: false,
            last_poll: Instant::now(),
            tx: None,
            open: false,
            loaded_signature: None,
            tips: IconTips::default(),
        }
    }

    fn signature(&self) -> Vec<super::FileStamp> {
        super::tabs_signature(
            self.team_enabled,
            self.team_root.as_deref(),
            &crate::config::data_dir(),
        )
    }

    /// After our own write, the in-memory tabs already match the
    /// files, so the next open need not re-read them.
    fn note_saved(&mut self) {
        // A poll that started before this save may hold pre-save
        // tabs; drop its answer instead of reloading over the save.
        self.poll_generation += 1;
        self.poll_in_flight = false;
        if self.loaded_signature.is_some() {
            self.loaded_signature = Some(self.signature());
        }
    }

    fn reload(&mut self) {
        self.release_edit_lock();
        if self.dirty_tab.is_some() && !self.tabs.is_empty() {
            // Unsaved edit-mode changes live only in memory until Save.
            // Never let a reopen/config reload discard them.
            self.editing_tab = None;
            self.pending_launch = None;
            self.tab_drag = None;
            return;
        }
        self.editing_tab = None;
        self.dirty_tab = None;
        self.pending_launch = None;
        self.tab_drag = None;
        let signature = self.signature();
        if self.loaded_signature.as_ref() == Some(&signature) {
            // Nothing on disk changed: keep the parsed tabs (and the
            // selection and scroll that go with them).
            return;
        }
        let was = self
            .tabs
            .get(self.selected)
            .map(|tab| tab.file_name.clone());
        self.tabs = load_tabs();
        if self.team_enabled {
            self.tabs.extend(super::load_team_tabs_from(
                self.team_root.as_deref(),
                &crate::config::data_dir(),
            ));
        }
        // Loading may itself write (secret migration, team cache
        // refresh), so stamp what is on disk now.
        self.loaded_signature = Some(self.signature());
        self.selected = was
            .and_then(|file| self.tabs.iter().position(|tab| tab.file_name == file))
            .unwrap_or(0)
            .min(self.tabs.len().saturating_sub(1));
        self.selected_item = None;
        self.selected_folder = self.tabs.get(self.selected).and_then(Tab::first_folder_id);
        self.tree_scroll = 0.0;
        self.list_scroll = 0.0;
        self.hover_item = None;
        self.tab_scroll = 0.0;
    }

    /// Team paths are resolved only on an enabled open or a config change.
    fn configure_team(&mut self, cfg: &Config) -> bool {
        let enabled = cfg.team.enabled;
        let root = if enabled {
            crate::team::active_root(&cfg.team)
        } else {
            None
        };
        let changed = self.team_enabled != enabled || self.team_root != root;
        self.team_enabled = enabled;
        self.team_display_name = team_sync::display_name(&cfg.team.display_name);
        if changed {
            self.poll_generation += 1;
            self.poll_in_flight = false;
            self.external_update = false;
            self.release_edit_lock();
        }
        self.team_root = root;
        changed
    }

    fn release_edit_lock(&mut self) {
        if let Some(lock) = self.edit_lock.take() {
            lock.release();
        }
    }

    /// The lock id of a team tab: its shared file's stem (the tab
    /// GUID in the first generation), else the tab id.
    fn team_lock_id(tab: &Tab) -> String {
        if let TabOrigin::Team { shared: Some(shared), .. } = &tab.origin
            && let Some(stem) = shared.file_stem().and_then(|stem| stem.to_str())
        {
            return stem.to_string();
        }
        tab.id.clone()
    }

    /// Takes the selected team tab's edit lock. Another editor means
    /// this tab stays read-only, with their name in the status line.
    fn acquire_edit_lock(&mut self) -> bool {
        let Some(tab) = self.tab() else {
            return true;
        };
        if !tab.is_team() || self.edit_lock.is_some() {
            return true;
        }
        let Some(root) = tab.team_root().map(Path::to_path_buf).or_else(|| self.team_root.clone())
        else {
            return true;
        };
        let id = Self::team_lock_id(tab);
        match EditLock::acquire(&root, "Favorite", &id, &self.team_display_name) {
            Ok(lock) => {
                self.edit_lock = Some(lock);
                true
            }
            Err(owner) => {
                self.status = team_sync::locked_text(&owner);
                false
            }
        }
    }

    fn team_busy(&self) -> bool {
        self.editing_tab.is_some()
            || self.dirty_tab.is_some()
            || self.editor.is_some()
            || self.drag.is_some()
            || self.tab_drag.is_some()
            || self.pending_launch.is_some()
    }

    /// Polls the tab files on a worker when due. The signature check
    /// and any reload happen there, so a slow share never stalls the
    /// island; the answer comes back as `TeamFavoritesRefresh`.
    fn poll_team_if_due(&mut self) {
        if !self.open
            || !self.team_enabled
            || self.team_root.is_none()
            || (self.poll_in_flight && self.last_poll.elapsed() < team_sync::POLL_TIMEOUT)
            || self.last_poll.elapsed() < team_sync::POLL
        {
            return;
        }
        self.last_poll = Instant::now();
        if let Some(lock) = self.edit_lock.as_mut()
            && !lock.refresh()
            && self.status.is_empty()
        {
            self.status = i18n::text(key::TEAM_LOCKED).to_string();
        }
        let Some(tx) = self.tx.clone() else {
            return;
        };
        self.poll_in_flight = true;
        self.poll_generation += 1;
        let generation = self.poll_generation;
        let root = self.team_root.clone();
        let known = if self.external_update && !self.team_busy() {
            None
        } else {
            self.loaded_signature.clone()
        };
        let spawned = std::thread::Builder::new()
            .name("team-favorites-poll".into())
            .spawn(move || {
                let data_root = crate::config::data_dir();
                let signature = super::tabs_signature(true, root.as_deref(), &data_root);
                let tabs = (known.as_ref() != Some(&signature)).then(|| {
                    let mut tabs = load_tabs();
                    tabs.extend(super::load_team_tabs_from(root.as_deref(), &data_root));
                    tabs
                });
                // Loading may itself write (secret migration, team
                // cache refresh), so stamp what is on disk now.
                let signature = super::tabs_signature(true, root.as_deref(), &data_root);
                let stamp = root
                    .as_deref()
                    .map(team_sync::favorite_setting_stamp)
                    .unwrap_or_default();
                tx.send(AppEvent::TeamFavoritesRefresh {
                    generation,
                    signature,
                    stamp,
                    tabs,
                });
            });
        if spawned.is_err() {
            self.poll_in_flight = false;
        }
    }

    fn team_refreshed(
        &mut self,
        generation: u64,
        signature: Vec<super::FileStamp>,
        stamp: team_sync::RevisionStamp,
        tabs: Option<Vec<Tab>>,
    ) -> bool {
        if generation != self.poll_generation {
            return false;
        }
        self.poll_in_flight = false;
        self.team_setting_stamp = stamp;
        let Some(tabs) = tabs else {
            self.loaded_signature = Some(signature);
            return false;
        };
        match team_sync::refresh_decision(true, self.team_busy()) {
            Refresh::Reload => {
                let was = self.tab().map(|tab| tab.file_name.clone());
                let folder = self.selected_folder.clone();
                self.tabs = tabs;
                self.loaded_signature = Some(signature);
                self.external_update = false;
                self.status.clear();
                self.selected = was
                    .and_then(|file| self.tabs.iter().position(|tab| tab.file_name == file))
                    .unwrap_or(0)
                    .min(self.tabs.len().saturating_sub(1));
                self.selected_item = None;
                self.selected_folder = folder
                    .filter(|id| self.tab().is_some_and(|tab| tab.folder(id).is_some()))
                    .or_else(|| self.tab().and_then(Tab::first_folder_id));
                self.hover_item = None;
                true
            }
            Refresh::MarkExternal => {
                if !self.external_update {
                    self.external_update = true;
                    if self.status.is_empty() {
                        self.status =
                            i18n::text(key::TEAM_EXTERNAL_UPDATE_EDITING).to_string();
                    }
                    return true;
                }
                false
            }
            Refresh::Nothing => false,
        }
    }

    fn tab(&self) -> Option<&Tab> {
        self.tabs.get(self.selected)
    }

    fn tab_mut(&mut self) -> Option<&mut Tab> {
        self.tabs.get_mut(self.selected)
    }

    fn tab_key(tab: &Tab) -> String {
        let origin = match &tab.origin {
            TabOrigin::Personal => "personal".to_string(),
            TabOrigin::Team { root, shared } => format!(
                "team|{}|{}",
                root.display(),
                shared.as_deref().map(|p| p.display().to_string()).unwrap_or_default()
            ),
        };
        format!(
            "{origin}|{}|{}|{}",
            tab.source.as_deref().map(|p| p.display().to_string()).unwrap_or_default(),
            tab.file_name,
            tab.id
        )
    }

    fn selected_key(&self) -> Option<String> {
        self.tab().map(Self::tab_key)
    }

    fn is_editing_selected(&self) -> bool {
        self.selected_key().is_some_and(|key| self.editing_tab.as_deref() == Some(key.as_str()))
    }

    fn is_editing_index(&self, index: usize) -> bool {
        self.tabs
            .get(index)
            .map(Self::tab_key)
            .is_some_and(|key| self.editing_tab.as_deref() == Some(key.as_str()))
    }

    /// Reloads every tab from disk, discarding unsaved edits after
    /// asking. The way out of a conflict or a held-back update.
    fn reload_team(&mut self, hwnd: HWND) {
        if self.team_busy() && !team_sync::confirm_reload_discard(hwnd) {
            return;
        }
        self.close_editor();
        self.dirty_tab = None;
        self.editing_tab = None;
        self.release_edit_lock();
        self.external_update = false;
        self.status.clear();
        self.loaded_signature = None;
        self.reload();
        if let Some(root) = &self.team_root {
            self.team_setting_stamp = team_sync::favorite_setting_stamp(root);
        }
    }

    fn require_editing(&mut self) -> bool {
        if self.is_editing_selected() {
            true
        } else {
            self.status = i18n::text(key::FAV_EDIT_REQUIRED).to_string();
            false
        }
    }

    fn enter_edit_mode(&mut self, index: usize) {
        if index >= self.tabs.len() {
            return;
        }
        if index != self.selected {
            self.select_tab(index);
            if self.selected != index {
                return;
            }
        }
        if !self.acquire_edit_lock() {
            return;
        }
        self.editing_tab = self.selected_key();
        self.status.clear();
    }

    /// Writes the dirty tab, if any. On success the tab is clean; edit mode
    /// itself is left by the caller when appropriate.
    fn persist_now(&mut self) -> bool {
        let Some(dirty) = self.dirty_tab.clone() else {
            return true;
        };
        let Some(index) = self.tabs.iter().position(|tab| Self::tab_key(tab) == dirty) else {
            self.dirty_tab = None;
            return true;
        };
        match self.tabs[index].save() {
            Ok(_) => {
                self.dirty_tab = None;
                self.status.clear();
                self.note_saved();
                true
            }
            Err(e) => {
                if self.tabs[index].is_team() {
                    let draft = super::save_team_conflict_draft(&self.tabs[index]);
                    self.status =
                        team_sync::save_failure_text(e.kind(), draft.as_deref(), None);
                } else {
                    self.status = format!("{}: {e}", i18n::text(key::FAV_ERROR_SAVE));
                }
                log::debug(&format!("favourites: save failed: {e}"));
                false
            }
        }
    }

    /// The Save button: write, then leave edit mode and lock again. A failed
    /// save stays in edit mode with the changes intact.
    fn save_and_lock(&mut self) -> bool {
        if !self.persist_now() {
            return false;
        }
        self.editing_tab = None;
        self.release_edit_lock();
        self.close_editor();
        self.drag = None;
        self.drop_hover = None;
        true
    }

    fn is_expanded(&self, folder: &Folder) -> bool {
        self.expanded
            .get(&folder.id)
            .copied()
            .unwrap_or(folder.expanded)
    }

    fn tab_title(&self, tab: &Tab) -> String {
        let name = if tab.name.trim().is_empty() {
            i18n::text(key::FAVORITES_UNTITLED).to_string()
        } else {
            tab.name.clone()
        };
        if tab.is_team() {
            format!("{}: {name}", i18n::text(key::TEAM_SCOPE))
        } else {
            name
        }
    }

    fn tab_drop_rect(&self) -> RectF {
        RectF {
            w: (self.tabs_rect.w - TAB_PLUS_W).max(0.0),
            ..self.tabs_rect
        }
    }

    fn tab_plus_rect(&self) -> RectF {
        RectF {
            x: self.tabs_rect.x + self.tabs_rect.w - TAB_PLUS_W,
            y: self.tabs_rect.y + 1.0,
            w: TAB_PLUS_W,
            h: (self.tabs_rect.h - 2.0).max(0.0),
        }
    }

    fn tab_chip_rect(&self, index: usize) -> Option<RectF> {
        let width = *self.tab_widths.get(index)?;
        let x =
            self.tab_start + self.tab_widths[..index].iter().sum::<f32>() + TAB_GAP * index as f32;
        Some(RectF {
            x,
            y: self.tabs_rect.y + 1.0,
            w: width,
            h: (self.tabs_rect.h - 2.0).max(0.0),
        })
    }

    fn tab_index_at(&self, x: f32, y: f32) -> Option<usize> {
        if !self.tab_drop_rect().contains(x, y) {
            return None;
        }
        self.tab_rects
            .iter()
            .find(|(rect, _)| rect.contains(x, y))
            .map(|(_, index)| *index)
    }

    fn tab_drop_at(&self, x: f32, y: f32) -> Option<usize> {
        tab_drop_target(&self.tab_rects, self.tab_drop_rect(), x, y)
    }

    fn select_tab(&mut self, index: usize) {
        if index >= self.tabs.len() || index == self.selected {
            return;
        }
        // Leaving a tab saves and re-locks it, as the Save button does. If
        // that fails, stay put in edit mode rather than losing changes.
        if self.editing_tab.is_some() || self.dirty_tab.is_some() {
            if !self.save_and_lock() {
                return;
            }
        }
        self.selected = index;
        self.selected_folder = self.tab().and_then(Tab::first_folder_id);
        self.selected_item = None;
        self.list_scroll = 0.0;
        self.tree_scroll = 0.0;
        self.search.text.clear();
        self.search.release();
    }

    fn move_tab_to(&mut self, from: usize, to: usize) {
        if !self.is_editing_index(from) {
            self.status = i18n::text(key::FAV_EDIT_REQUIRED).to_string();
            return;
        }
        if move_element(&mut self.tabs, from, to) {
            self.selected = selected_after_tab_move(self.selected, from, to, self.tabs.len());
            self.persist_order();
        }
    }

    fn target_folder(&self) -> Option<String> {
        let tab = self.tab()?;
        self.selected_folder
            .clone()
            .filter(|id| tab.folder(id).is_some())
            .or_else(|| tab.first_folder_id())
    }

    /// Edit-mode changes are staged in memory until the Save button, like
    /// the first generation. Every mutation path calls this instead of
    /// writing the file at once.
    fn persist(&mut self) {
        if self.is_editing_selected() {
            self.dirty_tab = self.selected_key();
            self.status.clear();
        }
    }

    fn persist_order(&mut self) {
        let personal_dir = crate::config::data_dir().join("FavoriteData");
        let personal: Vec<Tab> = self
            .tabs
            .iter()
            .filter(|tab| {
                !tab.is_team()
                    || tab.source.as_deref().and_then(Path::parent) == Some(personal_dir.as_path())
            })
            .cloned()
            .collect();
        if let Err(e) = super::save_order_to(&personal_dir, &personal) {
            log::debug(&format!("favourites: order save failed: {e}"));
        }
        let mut team_dirs: Vec<PathBuf> = self
            .tabs
            .iter()
            .filter(|tab| tab.is_team())
            .filter_map(|tab| tab.source.as_deref().and_then(Path::parent))
            .filter(|dir| *dir != personal_dir.as_path())
            .map(Path::to_path_buf)
            .collect();
        team_dirs.sort();
        team_dirs.dedup();
        for dir in team_dirs {
            let tabs: Vec<Tab> = self
                .tabs
                .iter()
                .filter(|tab| {
                    tab.is_team()
                        && tab.source.as_deref().and_then(Path::parent) == Some(dir.as_path())
                })
                .cloned()
                .collect();
            if let Err(e) = super::save_order_to(&dir, &tabs) {
                log::debug(&format!("favourites: team order save failed: {e}"));
            }
            // The first generation finds the team's tabs through
            // FavoriteSetting.yaml; keep its list and revision stamp
            // in step with the shared folder.
            if let Some(root) = &self.team_root
                && dir == crate::team::favorite_dir(root)
            {
                let ids: Vec<String> = tabs.iter().map(Self::team_lock_id).collect();
                if let Err(e) =
                    team_sync::save_favorite_setting(root, &ids, &self.team_display_name)
                {
                    self.status = team_sync::save_failure_text(e.kind(), None, None);
                    log::debug(&format!("favourites: team setting save failed: {e}"));
                }
            }
        }
        self.note_saved();
    }

    fn open_editor(&mut self, editor: Editor, hwnd: HWND) {
        if !self.require_editing() {
            return;
        }
        self.search.release();
        let mut editor = editor;
        editor.focus_first(hwnd);
        self.editor = Some(editor);
        self.hover_item = None;
    }

    fn close_editor(&mut self) {
        if let Some(editor) = &mut self.editor {
            editor.release();
        }
        self.editor = None;
    }

    fn commit_editor(&mut self) {
        if !self.is_editing_selected() {
            self.close_editor();
            self.status = i18n::text(key::FAV_EDIT_REQUIRED).to_string();
            return;
        }
        let Some(mut editor) = self.editor.take() else {
            return;
        };
        let value = match editor.commit() {
            Ok(value) => value,
            Err(e) => {
                editor.error = e;
                self.editor = Some(editor);
                return;
            }
        };
        editor.release();
        match value {
            EditValue::Item(item) => match editor.subject {
                Subject::NewItem { folder_id } => {
                    if let Some(tab) = self.tab_mut() {
                        if let Some(index) = tab.add_item(&folder_id, item) {
                            self.selected_folder = Some(folder_id);
                            self.selected_item = Some(index);
                        }
                    }
                }
                Subject::EditItem { index } => {
                    if let Some(tab) = self.tab_mut() {
                        tab.update_item(index, item);
                    }
                }
                _ => {}
            },
            EditValue::Folder { name, color, icon } => match editor.subject {
                Subject::NewFolder { parent } => {
                    if let Some(tab) = self.tab_mut() {
                        let id = tab.add_folder(parent.as_deref(), &name);
                        if let Some(folder) = tab.folder_mut(&id) {
                            folder.color = color;
                            if !icon.is_empty() {
                                folder.icon = icon;
                            }
                        }
                        self.selected_folder = Some(id);
                    }
                }
                Subject::RenameFolder { id } => {
                    if let Some(tab) = self.tab_mut() {
                        if let Some(folder) = tab.folder_mut(&id) {
                            folder.name = name;
                            folder.color = color;
                            if !icon.is_empty() {
                                folder.icon = icon;
                            }
                        }
                    }
                }
                _ => {}
            },
            EditValue::Tab { name } => {
                if let Some(tab) = self.tab_mut() {
                    tab.name = name;
                }
            }
        }
        self.persist();
    }

    fn add_tab(&mut self, hwnd: HWND) {
        if (self.editing_tab.is_some() || self.dirty_tab.is_some()) && !self.save_and_lock() {
            return;
        }
        let name = i18n::text(key::FAV_NEW_TAB).to_string();
        let team_target = self.tab().filter(|tab| tab.is_team()).map(|tab| {
            let source = tab.source.clone().unwrap_or_default();
            let root = tab
                .team_root()
                .map(Path::to_path_buf)
                .or_else(|| self.team_root.clone())
                .unwrap_or_default();
            let dir = source
                .parent()
                .map(Path::to_path_buf)
                .unwrap_or_else(|| crate::config::data_dir().join("FavoriteData"));
            let shared_dir = match &tab.origin {
                TabOrigin::Team {
                    shared: Some(shared),
                    ..
                } if *shared != source => shared.parent().map(Path::to_path_buf),
                TabOrigin::Team { shared: None, .. } if !root.as_os_str().is_empty() => {
                    Some(crate::team::favorite_dir(&root))
                }
                _ => None,
            };
            (dir, root, shared_dir)
        });
        let result = if let Some((dir, root, shared_dir)) = team_target {
            let secret_store = crate::config::data_dir()
                .join("FavoriteData")
                .join("team-rdp-secrets.json");
            super::create_team_tab_in(&dir, &root, shared_dir, secret_store, &name)
        } else {
            let dir = crate::config::data_dir().join("FavoriteData");
            super::create_tab_in(&dir, &name)
        };
        match result {
            Ok(tab) => {
                let file = tab.file_name.clone();
                self.reload();
                self.selected = self
                    .tabs
                    .iter()
                    .position(|t| t.file_name == file)
                    .unwrap_or(self.tabs.len().saturating_sub(1));
                self.selected_folder = self.tabs.get(self.selected).and_then(Tab::first_folder_id);
                self.selected_item = None;
                self.persist_order();
                // A brand-new tab starts in edit mode so it can be named;
                // saving locks it like every other tab.
                if self.acquire_edit_lock() {
                    self.editing_tab = self.selected_key();
                }
                if let Some(tab) = self.tab() {
                    let editor = Editor::edit_tab(self.selected, &tab.name);
                    self.open_editor(editor, hwnd);
                }
            }
            Err(e) => self.status = format!("{}: {e}", i18n::text(key::FAV_ERROR_SAVE)),
        }
    }

    fn rename_tab(&mut self, index: usize, hwnd: HWND) {
        if !self.is_editing_index(index) {
            self.status = i18n::text(key::FAV_EDIT_REQUIRED).to_string();
            return;
        }
        if let Some(tab) = self.tabs.get(index) {
            let editor = Editor::edit_tab(index, &tab.name);
            self.selected = index;
            self.selected_folder = self.tabs.get(self.selected).and_then(Tab::first_folder_id);
            self.open_editor(editor, hwnd);
        }
    }

    fn delete_tab(&mut self, index: usize, hwnd: HWND) {
        if index >= self.tabs.len() {
            return;
        }
        if !self.is_editing_index(index) {
            self.status = i18n::text(key::FAV_EDIT_REQUIRED).to_string();
            return;
        }
        if !confirm(hwnd, i18n::text(key::FAV_CONFIRM_DELETE_TAB)) {
            return;
        }
        if let Some(tab) = self.tabs.get(index).cloned() {
            if let Some(path) = &tab.source {
                if let Err(e) = super::delete_tab_file_for(path, tab.is_team()) {
                    self.status = format!("{}: {e}", i18n::text(key::FAV_ERROR_SAVE));
                    return;
                }
            }
            if let TabOrigin::Team {
                shared: Some(shared),
                ..
            } = &tab.origin
            {
                if tab.source.as_ref() != Some(shared) {
                    if let Err(e) = super::delete_tab_file_for(shared, true) {
                        self.status = format!("{}: {e}", i18n::text(key::FAV_ERROR_SAVE));
                        return;
                    }
                }
            }
            if let Err(e) = super::forget_team_secrets(&tab) {
                log::debug(&format!("favourites: cannot forget team secrets: {e}"));
            }
        }
        self.tabs.remove(index);
        self.editing_tab = None;
        self.release_edit_lock();
        self.dirty_tab = None;
        self.selected = self.selected.min(self.tabs.len().saturating_sub(1));
        self.selected_folder = self.tabs.get(self.selected).and_then(Tab::first_folder_id);
        self.selected_item = None;
        self.persist_order();
    }

    fn move_tab(&mut self, index: usize, delta: isize) {
        if index >= self.tabs.len() {
            return;
        }
        if !self.is_editing_index(index) {
            self.status = i18n::text(key::FAV_EDIT_REQUIRED).to_string();
            return;
        }
        let to = index as isize + delta;
        if to < 0 || to >= self.tabs.len() as isize {
            return;
        }
        self.tabs.swap(index, to as usize);
        if self.selected == index {
            self.selected = to as usize;
        } else if self.selected == to as usize {
            self.selected = index;
        }
        self.persist_order();
    }

    fn add_item(&mut self, folder_id: &str, item: Favorite) {
        if !self.require_editing() {
            return;
        }
        if let Some(tab) = self.tab_mut() {
            if let Some(index) = tab.add_item(folder_id, item) {
                self.selected_folder = Some(folder_id.to_string());
                self.selected_item = Some(index);
            }
        }
        self.persist();
    }

    fn open_item(&mut self, index: usize, ctx: &mut Ctx) {
        let Some(favorite) = self.tab().and_then(|tab| tab.items.get(index)).cloned() else {
            return;
        };
        let Some(plan) = accepted_plan(&favorite, ctx.hwnd) else {
            return;
        };
        log::debug(&format!(
            "favourites: open {} ({:?})",
            favorite.name, favorite.kind
        ));
        self.launch_or_confirm(&favorite, plan, ctx);
    }

    /// Team executables and argument-carrying items stop for one explicit
    /// confirmation; everything else runs at once, as before.
    fn launch_or_confirm(
        &mut self,
        favorite: &Favorite,
        plan: super::launch::LaunchPlan,
        ctx: &mut Ctx,
    ) {
        let is_team = self.tab().is_some_and(Tab::is_team);
        if let Some(confirmation) = super::launch::team_confirmation(is_team, favorite, &plan) {
            self.search.release();
            self.hover_item = None;
            self.drag = None;
            self.tab_drag = None;
            self.pending_launch = Some(PendingLaunch {
                name: favorite.name.clone(),
                confirmation,
                plan,
                // The safe button starts focused: Enter alone never runs it.
                focus: LaunchFocus::Cancel,
            });
            // The island is NOACTIVATE, so without this the modal's
            // Tab/Enter/Esc keys would go to whatever app was in front.
            unsafe {
                let _ = SetForegroundWindow(ctx.hwnd);
            }
            return;
        }
        super::launch::execute(plan);
        ctx.tx.send(AppEvent::CloseIsland);
    }

    fn confirm_pending_launch(&mut self, ctx: &mut Ctx) {
        if let Some(pending) = self.pending_launch.take() {
            super::launch::execute(pending.plan);
            ctx.tx.send(AppEvent::CloseIsland);
        }
    }

    fn open_with(&mut self, index: usize, double: DoubleClickKind, ctx: &mut Ctx) {
        let Some(favorite) = self.tab().and_then(|tab| tab.items.get(index)).cloned() else {
            return;
        };
        let mut favorite = favorite;
        favorite.double_click = double;
        let Some(plan) = accepted_plan(&favorite, ctx.hwnd) else {
            return;
        };
        self.launch_or_confirm(&favorite, plan, ctx);
    }

    fn select_or_open(&mut self, index: usize, ctx: &mut Ctx) {
        let now = Instant::now();
        let again = self
            .last_click
            .is_some_and(|(last, at)| last == index && now.duration_since(at) < DOUBLE_CLICK);
        self.selected_item = Some(index);
        if again {
            self.last_click = None;
            self.open_item(index, ctx);
        } else {
            self.last_click = Some((index, now));
        }
    }

    fn copy_text(&self, hwnd: HWND, text: &str) {
        if let Err(e) =
            crate::clipboard::watch::write(hwnd, crate::clipboard::watch::Payload::Text(text))
        {
            log::debug(&format!("favourites: copy failed: {e}"));
        }
    }

    fn open_containing(&self, index: usize) {
        let Some(favorite) = self.tab().and_then(|tab| tab.items.get(index)) else {
            return;
        };
        if favorite.full_path.is_empty() {
            return;
        }
        let _ = std::process::Command::new("explorer.exe")
            .arg(crate::shelf::explorer_select_arg(&favorite.full_path))
            .spawn();
    }

    fn properties(&self, index: usize) {
        let Some(favorite) = self.tab().and_then(|tab| tab.items.get(index)) else {
            return;
        };
        if favorite.full_path.is_empty() {
            return;
        }
        let file = HSTRING::from(&favorite.full_path);
        unsafe {
            windows::Win32::UI::Shell::ShellExecuteW(
                None,
                w!("properties"),
                &file,
                PCWSTR::null(),
                PCWSTR::null(),
                windows::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL,
            );
        }
    }

    fn duplicate_item(&mut self, index: usize) {
        if !self.require_editing() {
            return;
        }
        let Some(tab) = self.tab_mut() else {
            return;
        };
        let Some(source) = tab.items.get(index).cloned() else {
            return;
        };
        let mut copy = source.clone();
        copy.id = new_id();
        copy.key = copy.id.clone();
        copy.raw = None;
        let folder_id = source.folder_id.clone();
        let position = tab
            .folder(&folder_id)
            .and_then(|folder| folder.items.iter().position(|&i| i == index))
            .map(|p| p + 1);
        if let Some(new_index) = tab.add_item(&folder_id, copy) {
            if let Some(position) = position {
                if let Some(folder) = tab.folder_mut(&folder_id) {
                    if let Some(at) = folder.items.iter().position(|&i| i == new_index) {
                        folder.items.remove(at);
                        folder
                            .items
                            .insert(position.min(folder.items.len()), new_index);
                    }
                }
            }
            self.selected_item = Some(new_index);
        }
        self.persist();
    }

    fn delete_item(&mut self, index: usize, hwnd: HWND) {
        if !self.require_editing() {
            return;
        }
        if !confirm(hwnd, i18n::text(key::FAV_CONFIRM_DELETE_ITEM)) {
            return;
        }
        if let Some(tab) = self.tab_mut() {
            tab.remove_item(index);
        }
        self.selected_item = None;
        self.persist();
    }

    fn delete_folder(&mut self, id: &str, hwnd: HWND) {
        if !self.require_editing() {
            return;
        }
        if !confirm(hwnd, i18n::text(key::FAV_CONFIRM_DELETE_FOLDER)) {
            return;
        }
        if let Some(tab) = self.tab_mut() {
            tab.remove_folder(id);
        }
        if self.selected_folder.as_deref() == Some(id) {
            self.selected_folder = self.tab().and_then(Tab::first_folder_id);
        }
        self.selected_item = None;
        self.persist();
    }

    fn move_folder_relative(&mut self, id: &str, delta: isize) {
        if !self.require_editing() {
            return;
        }
        let Some(tab) = self.tab_mut() else {
            return;
        };
        fn locate(
            roots: &[Folder],
            id: &str,
            parent: Option<&str>,
        ) -> Option<(Option<String>, usize, usize)> {
            for (n, folder) in roots.iter().enumerate() {
                if folder.id == id {
                    return Some((parent.map(str::to_string), n, roots.len()));
                }
                if let Some(found) = locate(&folder.children, id, Some(&folder.id)) {
                    return Some(found);
                }
            }
            None
        }
        let Some((parent, index, len)) = locate(&tab.roots, id, None) else {
            return;
        };
        let to = index as isize + delta;
        if to < 0 || to >= len as isize {
            return;
        }
        tab.move_folder(id, parent.as_deref(), to as usize);
        self.persist();
    }

    fn all_folders(&self) -> Vec<(String, String)> {
        fn walk(folder: &Folder, depth: usize, out: &mut Vec<(String, String)>) {
            out.push((
                folder.id.clone(),
                format!("{}{}", "  ".repeat(depth), folder.name),
            ));
            for child in &folder.children {
                walk(child, depth + 1, out);
            }
        }
        let mut out = Vec::new();
        if let Some(tab) = self.tab() {
            for folder in &tab.roots {
                walk(folder, 0, &mut out);
            }
        }
        out
    }

    fn choose_menu(
        &mut self,
        ctx: &Ctx,
        entries: Vec<(String, MenuAction)>,
    ) -> Option<MenuAction> {
        if entries.is_empty() {
            return None;
        }
        let numbered: Vec<(u32, String)> = entries
            .iter()
            .enumerate()
            .map(|(i, (label, _))| (i as u32 + 1, label.clone()))
            .collect();
        let refs: Vec<(u32, &str)> = numbered
            .iter()
            .map(|(id, label)| (*id, label.as_str()))
            .collect();
        self.menu_open = true;
        let chosen =
            crate::shelf::context_menu(ctx.dev, ctx.cfg.active_theme(), ctx.hwnd, &refs);
        self.menu_open = false;
        chosen.and_then(|id| {
            entries
                .get(id as usize - 1)
                .map(|(_, action)| action.clone())
        })
    }

    fn run_menu(&mut self, action: MenuAction, ctx: &mut Ctx) {
        match action {
            MenuAction::AddTab => self.add_tab(ctx.hwnd),
            MenuAction::EnterEditMode(index) => self.enter_edit_mode(index),
            MenuAction::RenameTab(index) => self.rename_tab(index, ctx.hwnd),
            MenuAction::DeleteTab(index) => self.delete_tab(index, ctx.hwnd),
            MenuAction::MoveTab(index, delta) => self.move_tab(index, delta),
            MenuAction::AddRootFolder => {
                let editor = Editor::add_folder(None);
                self.open_editor(editor, ctx.hwnd);
            }
            MenuAction::AddChildFolder(parent) => {
                let editor = Editor::add_folder(Some(parent));
                self.open_editor(editor, ctx.hwnd);
            }
            MenuAction::RenameFolder(id) => {
                if let Some(folder) = self.tab().and_then(|tab| tab.folder(&id)) {
                    let editor =
                        Editor::rename_folder(&id, &folder.name, folder.color, &folder.icon);
                    self.open_editor(editor, ctx.hwnd);
                }
            }
            MenuAction::DeleteFolder(id) => self.delete_folder(&id, ctx.hwnd),
            MenuAction::MoveFolder(id, delta) => self.move_folder_relative(&id, delta),
            MenuAction::AddItem => self.add_new_item(ctx),
            MenuAction::OpenItem(index) => self.open_item(index, ctx),
            MenuAction::OpenFolder(index) => self.open_containing(index),
            MenuAction::ReadOnly(index) => {
                self.open_with(index, DoubleClickKind::ReadOnlyOpen, ctx)
            }
            MenuAction::CopyOpen(index) => self.open_with(index, DoubleClickKind::CopyOpen, ctx),
            MenuAction::CopyPath(index) => {
                if let Some(item) = self.tab().and_then(|tab| tab.items.get(index)) {
                    self.copy_text(ctx.hwnd, &item.full_path);
                }
            }
            MenuAction::CopyFolderPath(index) => {
                if let Some(item) = self.tab().and_then(|tab| tab.items.get(index)) {
                    self.copy_text(ctx.hwnd, &item.folder);
                }
            }
            MenuAction::EditItem(index) => {
                if let Some(item) = self.tab().and_then(|tab| tab.items.get(index)) {
                    let editor = Editor::edit_item(index, item);
                    self.open_editor(editor, ctx.hwnd);
                }
            }
            MenuAction::DuplicateItem(index) => self.duplicate_item(index),
            MenuAction::DeleteItem(index) => self.delete_item(index, ctx.hwnd),
            MenuAction::MoveItemTo(index, folder) => {
                if !self.require_editing() {
                    return;
                }
                if let Some(tab) = self.tab_mut() {
                    tab.move_item_to_folder(index, &folder, None);
                    self.selected_folder = Some(folder);
                    self.selected_item = Some(index);
                }
                self.persist();
            }
            MenuAction::Properties(index) => self.properties(index),
        }
    }

    fn add_new_item(&mut self, ctx: &mut Ctx) {
        if !self.require_editing() {
            return;
        }
        if let Some(folder) = self.target_folder() {
            let editor = Editor::add_item(&folder, Kind::File);
            self.open_editor(editor, ctx.hwnd);
        }
    }

    fn context_menu(&mut self, x: f32, y: f32, ctx: &mut Ctx) -> bool {
        if self.editor.is_some() {
            return true;
        }
        if self.tabs.is_empty() {
            let entries = vec![(i18n::text(key::FAV_ADD_TAB).to_string(), MenuAction::AddTab)];
            if let Some(action) = self.choose_menu(ctx, entries) {
                self.run_menu(action, ctx);
            }
            return true;
        }
        if self.tabs_rect.contains(x, y) {
            let index = self
                .tab_rects
                .iter()
                .find(|(rect, _)| rect.contains(x, y))
                .map(|(_, index)| *index);
            let entries = match index {
                Some(index) if self.is_editing_index(index) => vec![
                    (i18n::text(key::FAV_ADD_TAB).to_string(), MenuAction::AddTab),
                    (
                        i18n::text(key::FAV_RENAME_TAB).to_string(),
                        MenuAction::RenameTab(index),
                    ),
                    (
                        i18n::text(key::FAV_DELETE_TAB).to_string(),
                        MenuAction::DeleteTab(index),
                    ),
                    (
                        i18n::text(key::FAV_MOVE_LEFT).to_string(),
                        MenuAction::MoveTab(index, -1),
                    ),
                    (
                        i18n::text(key::FAV_MOVE_RIGHT).to_string(),
                        MenuAction::MoveTab(index, 1),
                    ),
                ],
                Some(index) => vec![
                    (
                        i18n::text(key::FAV_EDIT_MODE).to_string(),
                        MenuAction::EnterEditMode(index),
                    ),
                    (i18n::text(key::FAV_ADD_TAB).to_string(), MenuAction::AddTab),
                ],
                None => vec![(i18n::text(key::FAV_ADD_TAB).to_string(), MenuAction::AddTab)],
            };
            if let Some(action) = self.choose_menu(ctx, entries) {
                self.run_menu(action, ctx);
            }
            return true;
        }
        if self.tree_area.contains(x, y) {
            let row = self
                .tree_rows
                .iter()
                .find(|row| row.rect.contains(x, y))
                .cloned();
            let entries = if !self.is_editing_selected() {
                vec![(
                    i18n::text(key::FAV_EDIT_MODE).to_string(),
                    MenuAction::EnterEditMode(self.selected),
                )]
            } else {
                match row {
                    Some(row) => vec![
                        (
                            i18n::text(key::FAV_ADD_CHILD_FOLDER).to_string(),
                            MenuAction::AddChildFolder(row.id.clone()),
                        ),
                        (
                            i18n::text(key::FAV_ADD_FOLDER).to_string(),
                            MenuAction::AddRootFolder,
                        ),
                        (
                            i18n::text(key::FAV_RENAME_FOLDER).to_string(),
                            MenuAction::RenameFolder(row.id.clone()),
                        ),
                        (
                            i18n::text(key::FAV_MOVE_UP).to_string(),
                            MenuAction::MoveFolder(row.id.clone(), -1),
                        ),
                        (
                            i18n::text(key::FAV_MOVE_DOWN).to_string(),
                            MenuAction::MoveFolder(row.id.clone(), 1),
                        ),
                        (
                            i18n::text(key::FAV_DELETE_FOLDER).to_string(),
                            MenuAction::DeleteFolder(row.id),
                        ),
                    ],
                    None => vec![(
                        i18n::text(key::FAV_ADD_FOLDER).to_string(),
                        MenuAction::AddRootFolder,
                    )],
                }
            };
            if let Some(action) = self.choose_menu(ctx, entries) {
                self.run_menu(action, ctx);
            }
            return true;
        }
        if self.list_area.contains(x, y) {
            let row = self
                .item_rows
                .iter()
                .find(|row| row.rect.contains(x, y))
                .cloned();
            let mut entries: Vec<(String, MenuAction)> = Vec::new();
            if let Some(row) = row {
                let item = self.tab().and_then(|tab| tab.items.get(row.index)).cloned();
                entries.push((
                    i18n::text(key::FAV_OPEN).to_string(),
                    MenuAction::OpenItem(row.index),
                ));
                if let Some(item) = &item {
                    if item.kind.has_path() && !item.full_path.is_empty() {
                        entries.push((
                            i18n::text(key::FAV_OPEN_FOLDER).to_string(),
                            MenuAction::OpenFolder(row.index),
                        ));
                    }
                    if item.is_excel {
                        entries.push((
                            i18n::text(key::FAV_READ_ONLY).to_string(),
                            MenuAction::ReadOnly(row.index),
                        ));
                    }
                    if item.kind.has_path() {
                        entries.push((
                            i18n::text(key::FAV_COPY_OPEN).to_string(),
                            MenuAction::CopyOpen(row.index),
                        ));
                    }
                    entries.push((
                        i18n::text(key::FAV_COPY_PATH).to_string(),
                        MenuAction::CopyPath(row.index),
                    ));
                    if item.kind.has_path() {
                        entries.push((
                            i18n::text(key::FAV_COPY_FOLDER_PATH).to_string(),
                            MenuAction::CopyFolderPath(row.index),
                        ));
                    }
                }
                if self.is_editing_selected() {
                    entries.push((
                        i18n::text(key::FAV_EDIT).to_string(),
                        MenuAction::EditItem(row.index),
                    ));
                    entries.push((
                        i18n::text(key::FAV_DUPLICATE).to_string(),
                        MenuAction::DuplicateItem(row.index),
                    ));
                    let folders = self.all_folders();
                    for (folder_id, label) in folders {
                        entries.push((
                            format!("{}: {label}", i18n::text(key::FAV_MOVE_TO)),
                            MenuAction::MoveItemTo(row.index, folder_id),
                        ));
                    }
                    entries.push((
                        i18n::text(key::FAV_DELETE).to_string(),
                        MenuAction::DeleteItem(row.index),
                    ));
                }
                if item.is_some_and(|item| item.kind.has_path() && !item.full_path.is_empty()) {
                    entries.push((
                        i18n::text(key::FAV_PROPERTIES).to_string(),
                        MenuAction::Properties(row.index),
                    ));
                }
            }
            if self.is_editing_selected() {
                entries.push((i18n::text(key::FAV_ADD).to_string(), MenuAction::AddItem));
            } else {
                entries.push((
                    i18n::text(key::FAV_EDIT_MODE).to_string(),
                    MenuAction::EnterEditMode(self.selected),
                ));
            }
            if let Some(action) = self.choose_menu(ctx, entries) {
                self.run_menu(action, ctx);
            }
            return true;
        }
        false
    }

    fn drop_target_at(&self, x: f32, y: f32) -> Option<DropTarget> {
        if self.tree_area.contains(x, y) {
            if let Some(row) = self.tree_rows.iter().find(|row| row.rect.contains(x, y)) {
                return Some(DropTarget::Folder(row.id.clone()));
            }
            return Some(DropTarget::Root);
        }
        if self.list_area.contains(x, y) {
            if let Some(row) = self.item_rows.iter().find(|row| row.rect.contains(x, y)) {
                return Some(DropTarget::Item(row.index));
            }
            return Some(DropTarget::ListEnd);
        }
        None
    }

    fn drop_files(
        &mut self,
        files: &[String],
        url: Option<String>,
        x: f32,
        y: f32,
        hwnd: Option<HWND>,
    ) {
        if !self.is_editing_selected() {
            // The first generation asked before entering edit mode for a
            // drop; without a window (tests) it simply refuses.
            let Some(hwnd) = hwnd else {
                self.status = i18n::text(key::FAV_EDIT_REQUIRED).to_string();
                return;
            };
            if !confirm(hwnd, i18n::text(key::FAV_DROP_EDIT_CONFIRM)) {
                return;
            }
            self.enter_edit_mode(self.selected);
            if !self.is_editing_selected() {
                return;
            }
        }
        let target = self.drop_target_at(x, y);
        let mut folder_id = match &target {
            Some(DropTarget::Folder(id)) => Some(id.clone()),
            Some(DropTarget::Item(index)) => self
                .tab()
                .and_then(|tab| tab.items.get(*index))
                .map(|item| item.folder_id.clone()),
            _ => self.target_folder(),
        };
        if folder_id.is_none() {
            if let Some(tab) = self.tab_mut() {
                folder_id = Some(tab.add_folder(None, i18n::text(key::FAV_NEW_FOLDER)));
            }
        }
        let Some(folder_id) = folder_id else {
            return;
        };
        let mut added = Vec::new();
        if let Some(url) = url.as_deref().and_then(extract_url) {
            added.push(Favorite::from_url(&folder_id, &url));
        }
        for file in files {
            added.push(Favorite::from_path(&folder_id, file));
        }
        if added.is_empty() {
            return;
        }
        let mut last = None;
        for item in added {
            if let Some(tab) = self.tab_mut() {
                last = tab.add_item(&folder_id, item);
            }
        }
        self.selected_folder = Some(folder_id);
        self.selected_item = last;
        self.search.text.clear();
        self.search.release();
        self.persist();
    }

    fn drag_to_explorer(&mut self, index: usize) {
        let Some(item) = self.tab().and_then(|tab| tab.items.get(index)) else {
            return;
        };
        let result = if item.kind.has_path() && !item.full_path.is_empty() {
            crate::clipboard::dragout::drag(
                crate::clipboard::dragout::DragPayload::Files(&[item.full_path.clone()]),
                windows::Win32::System::Ole::DROPEFFECT_COPY,
            )
        } else if item.kind == Kind::Url && !item.full_path.is_empty() {
            crate::clipboard::dragout::drag(
                crate::clipboard::dragout::DragPayload::Text(&item.full_path),
                windows::Win32::System::Ole::DROPEFFECT_COPY,
            )
        } else {
            return;
        };
        if let Err(e) = result {
            log::debug(&format!("favourites: drag out failed: {e}"));
        }
    }

    fn draw_tabs(&mut self, p: &mut Painter, r: RectF, hits: &mut Vec<HitRegion>) {
        self.tab_rects.clear();
        if self.tabs.is_empty() {
            self.tab_widths.clear();
            return;
        }
        let theme = p.theme.clone();
        let style = TextStyle {
            size: 12.0,
            ..TextStyle::default()
        };
        let titles: Vec<String> = self.tabs.iter().map(|tab| self.tab_title(tab)).collect();
        let widths: Vec<f32> = titles
            .iter()
            .map(|title| tab_chip_width_for(p, title, &style, 11.0, 44.0))
            .collect();
        let content = RectF {
            w: (r.w - TAB_PLUS_W).max(0.0),
            ..r
        };
        let total: f32 =
            widths.iter().sum::<f32>() + TAB_GAP * self.tabs.len().saturating_sub(1) as f32;
        self.tab_scroll = self.tab_scroll.clamp(0.0, (total - content.w).max(0.0));
        let mut x = if total <= content.w {
            r.x + (content.w - total) / 2.0
        } else {
            r.x - self.tab_scroll
        };
        self.tab_start = x;

        p.push_clip(r);
        for (i, _tab) in self.tabs.iter().enumerate() {
            let chip = RectF {
                x,
                y: r.y + 1.0,
                w: widths[i],
                h: r.h - 2.0,
            };
            if let Some(seen) = clip_rect(chip, content) {
                let on = i == self.selected;
                let dragged = self
                    .tab_drag
                    .as_ref()
                    .is_some_and(|drag| drag.moved && drag.from == i);
                let bg = if dragged {
                    faint(theme.text, 0x08)
                } else if on {
                    faint(theme.accent, 0x38)
                } else {
                    faint(theme.text, 0x10)
                };
                p.round_rect(chip, chip.h / 2.0, bg);
                let mut color = if on { theme.text } else { theme.subtext };
                if dragged {
                    color = faint(color, 0x38);
                }
                p.text(
                    &titles[i],
                    RectF {
                        x: chip.x + 8.0,
                        w: chip.w - 16.0,
                        ..chip
                    },
                    &TextStyle {
                        size: 12.0,
                        weight: if on { 600 } else { 400 },
                        color,
                        align: Align::Center,
                        ..TextStyle::default()
                    },
                );
                hits.push(HitRegion {
                    rect: seen,
                    action: Action::Fav(FavAction::SelectTab(i)),
                    drag: false,
                });
                self.tab_rects.push((seen, i));
            }
            x += widths[i] + TAB_GAP;
        }
        self.tab_widths = widths;

        if let Some(drag) = self
            .tab_drag
            .as_ref()
            .filter(|drag| drag.moved && self.is_editing_index(drag.from))
        {
            p.push_clip(content);
            if let Some(to) = drag.to.filter(|to| *to != drag.from) {
                let boundary = tab_insertion_boundary(drag.from, to);
                let x = tab_boundary_x(&self.tab_widths, self.tab_start, boundary)
                    .clamp(content.x, content.x + content.w);
                draw_tab_insert_line(p, x, r.y + 1.0, r.h - 2.0, theme.accent);
            }
            if let Some(title) = titles.get(drag.from) {
                let ghost = RectF {
                    x: drag.x - drag.grab,
                    y: r.y + 1.0,
                    w: drag.width,
                    h: r.h - 2.0,
                };
                let on = drag.from == self.selected;
                let base = if on { theme.text } else { theme.subtext };
                p.round_rect(
                    ghost,
                    ghost.h / 2.0,
                    Rgba(theme.text.0, theme.text.1, theme.text.2, 0x18),
                );
                p.text(
                    title,
                    RectF {
                        x: ghost.x + 8.0,
                        w: ghost.w - 16.0,
                        ..ghost
                    },
                    &TextStyle {
                        size: 12.0,
                        weight: if on { 600 } else { 400 },
                        color: faint(base, 0xC0),
                        align: Align::Center,
                        ..TextStyle::default()
                    },
                );
            }
            p.pop_clip();
        }

        let plus = RectF {
            x: r.x + r.w - TAB_PLUS_W,
            y: r.y + 1.0,
            w: TAB_PLUS_W,
            h: r.h - 2.0,
        };
        p.round_rect(plus, plus.h / 2.0, faint(theme.text, 0x14));
        p.icon(GLYPH_ADD, plus, 11.0, theme.subtext);
        hits.push(HitRegion {
            rect: plus,
            action: Action::Fav(FavAction::AddTab),
            drag: false,
        });
        self.tips.push(plus, FavTip::AddTab);
        p.pop_clip();
    }

    fn draw_search_and_tools(&mut self, p: &mut Painter, r: RectF, hits: &mut Vec<HitRegion>) {
        let theme = p.theme.clone();
        // The Add button exists only in edit mode, as in the first
        // generation; search takes the whole row while locked.
        let available = if self.is_editing_selected() {
            let label = i18n::text(key::FAV_ADD);
            let add_w = (p.text_width(
                label,
                &TextStyle {
                    size: 10.5,
                    ..TextStyle::default()
                },
            ) + 16.0)
                .max(38.0)
                .min(r.w);
            let add = RectF {
                x: r.x + r.w - add_w,
                y: r.y,
                w: add_w,
                h: r.h,
            };
            p.round_rect(add, 7.0, faint(theme.text, 0x14));
            p.text(
                label,
                add,
                &TextStyle {
                    size: 10.5,
                    color: theme.subtext,
                    align: Align::Center,
                    ..TextStyle::default()
                },
            );
            hits.push(HitRegion {
                rect: add,
                action: Action::Fav(FavAction::AddItem),
                drag: false,
            });
            (add.x - r.x - 4.0 - GAP).max(0.0)
        } else {
            r.w
        };
        if available >= 80.0 {
            let search = RectF {
                x: r.x,
                y: r.y,
                w: available,
                h: r.h,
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
                    x: search.x + 8.0,
                    w: 18.0,
                    ..search
                },
                11.0,
                theme.subtext,
            );
            self.search.draw(
                p,
                RectF {
                    x: search.x + 30.0,
                    w: (search.w - 38.0).max(0.0),
                    ..search
                },
                i18n::text(key::FAVORITES_SEARCH),
                12.0,
            );
            if !self.search.text.is_empty() {
                let clear = RectF {
                    x: search.x + search.w - 24.0,
                    y: search.y,
                    w: 24.0,
                    h: search.h,
                };
                p.text(
                    "×",
                    clear,
                    &TextStyle {
                        size: 14.0,
                        color: theme.subtext,
                        align: Align::Center,
                        ..TextStyle::default()
                    },
                );
                hits.push(HitRegion {
                    rect: clear,
                    action: Action::Fav(FavAction::ClearSearch),
                    drag: false,
                });
            }
            hits.push(HitRegion {
                rect: search,
                action: Action::Fav(FavAction::FocusSearch),
                drag: false,
            });
        } else if available >= 28.0 {
            let search = RectF {
                x: r.x,
                y: r.y,
                w: available,
                h: r.h,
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
                    x: search.x + (search.w - 18.0) / 2.0,
                    w: 18.0,
                    ..search
                },
                11.0,
                theme.subtext,
            );
            hits.push(HitRegion {
                rect: search,
                action: Action::Fav(FavAction::FocusSearch),
                drag: false,
            });
            self.tips.push(search, FavTip::Search);
        } else {
            self.search_rect = RectF::default();
        }
    }

    fn draw_tree(&mut self, p: &mut Painter, r: RectF, hits: &mut Vec<HitRegion>) {
        self.tree_area = r;
        let theme = p.theme.clone();
        self.tree_rows.clear();
        p.round_rect(r, 8.0, faint(theme.text, 0x08));
        let header = RectF {
            x: r.x + 8.0,
            y: r.y + 4.0,
            w: r.w - 16.0,
            h: 20.0,
        };
        p.text(
            i18n::text(key::FAV_FOLDERS),
            header,
            &TextStyle {
                size: 10.5,
                weight: 600,
                color: theme.subtext,
                ..TextStyle::default()
            },
        );
        if self.is_editing_selected() {
            let add = RectF {
                x: r.x + r.w - 24.0,
                y: r.y + 2.0,
                w: 22.0,
                h: 22.0,
            };
            p.icon(GLYPH_ADD, add, 11.0, theme.subtext);
            hits.push(HitRegion {
                rect: add,
                action: Action::Fav(FavAction::AddFolder(None)),
                drag: false,
            });
            self.tips.push(add, FavTip::AddFolder);
        }
        let rows_rect = RectF {
            x: r.x + 2.0,
            y: r.y + 28.0,
            w: r.w - 4.0,
            h: (r.h - 30.0).max(0.0),
        };
        self.tree_rect = rows_rect;
        let roots = self.tab().map(|tab| tab.roots.clone()).unwrap_or_default();
        if roots.is_empty() {
            p.text(
                i18n::text(key::FAV_NO_FOLDERS),
                RectF {
                    x: rows_rect.x + 6.0,
                    y: rows_rect.y + 4.0,
                    w: rows_rect.w - 12.0,
                    h: 30.0,
                },
                &TextStyle {
                    size: 10.5,
                    color: theme.subtext,
                    ..TextStyle::default()
                },
            );
            return;
        }
        let mut flat = Vec::new();
        for folder in &roots {
            self.flatten_folder(folder, 0, &mut flat);
        }
        let all = flat.len() as f32 * row_h();
        self.tree_scroll = self.tree_scroll.clamp(0.0, (all - rows_rect.h).max(0.0));
        p.push_clip(rows_rect);
        for (n, (folder, depth)) in flat.iter().enumerate() {
            let y = rows_rect.y + n as f32 * row_h() - self.tree_scroll;
            if y + row_h() < rows_rect.y || y > rows_rect.y + rows_rect.h {
                continue;
            }
            let row = RectF {
                x: rows_rect.x,
                y,
                w: rows_rect.w,
                h: row_h(),
            };
            let selected = self.selected_folder.as_deref() == Some(folder.id.as_str());
            let drop = self.drop_hover == Some(DropTarget::Folder(folder.id.clone()));
            if selected || drop {
                p.round_rect(
                    row,
                    5.0,
                    faint(theme.accent, if drop { 0x55 } else { 0x28 }),
                );
            }
            let indent = *depth as f32 * INDENT;
            let expanded = self.is_expanded(folder);
            if !folder.children.is_empty() {
                let arrow = RectF {
                    x: row.x + 2.0 + indent,
                    w: 16.0,
                    ..row
                };
                p.icon(
                    if expanded { GLYPH_DOWN } else { GLYPH_RIGHT },
                    arrow,
                    9.0,
                    theme.subtext,
                );
                if let Some(seen) = clip_rect(arrow, rows_rect) {
                    hits.push(HitRegion {
                        rect: seen,
                        action: Action::Fav(FavAction::ToggleFolder(folder.id.clone())),
                        drag: false,
                    });
                }
            }
            p.icon(
                GLYPH_FOLDER,
                RectF {
                    x: row.x + 20.0 + indent,
                    w: 16.0,
                    ..row
                },
                12.0,
                folder.color.map_or(theme.text, |c| readable_color(c, &theme)),
            );
            let text_x = row.x + 40.0 + indent;
            p.text(
                &folder.name,
                RectF {
                    x: text_x,
                    w: (row.x + row.w - text_x - 4.0).max(0.0),
                    ..row
                },
                &TextStyle {
                    size: 13.0,
                    weight: if selected { 600 } else { 400 },
                    color: folder.color.map_or(theme.text, |c| readable_color(c, &theme)),
                    ..TextStyle::default()
                },
            );
            if let Some(seen) = clip_rect(row, rows_rect) {
                hits.push(HitRegion {
                    rect: seen,
                    action: Action::Fav(FavAction::SelectFolder(folder.id.clone())),
                    drag: false,
                });
                self.tree_rows.push(TreeRow {
                    rect: seen,
                    id: folder.id.clone(),
                    depth: *depth,
                    has_children: !folder.children.is_empty(),
                    expanded,
                });
            }
        }
        p.pop_clip();
    }

    fn flatten_folder<'a>(
        &self,
        folder: &'a Folder,
        depth: usize,
        out: &mut Vec<(&'a Folder, usize)>,
    ) {
        out.push((folder, depth));
        if self.is_expanded(folder) {
            for child in &folder.children {
                self.flatten_folder(child, depth + 1, out);
            }
        }
    }

    fn draw_items(&mut self, p: &mut Painter, r: RectF, hits: &mut Vec<HitRegion>) {
        self.list_area = r;
        let theme = p.theme.clone();
        self.item_rows.clear();
        p.round_rect(r, 8.0, faint(theme.text, 0x08));
        let query = self.search.text.trim().to_string();
        let title = if !query.is_empty() {
            i18n::text(key::FAV_SEARCH_RESULTS).to_string()
        } else {
            self.selected_folder
                .as_deref()
                .and_then(|id| self.tab().and_then(|tab| tab.folder(id)))
                .map(|folder| folder.name.clone())
                .unwrap_or_else(|| i18n::text(key::FAV_ITEMS).to_string())
        };
        p.text(
            &title,
            RectF {
                x: r.x + 8.0,
                y: r.y + 4.0,
                w: r.w - 16.0,
                h: 20.0,
            },
            &TextStyle {
                size: 10.5,
                weight: 600,
                color: theme.subtext,
                ..TextStyle::default()
            },
        );
        let rows_rect = RectF {
            x: r.x + 2.0,
            y: r.y + 28.0,
            w: r.w - 4.0,
            h: (r.h - 30.0).max(0.0),
        };
        self.list_rect = rows_rect;
        let Some(tab) = self.tab() else {
            self.hover_item = None;
            return;
        };
        let indices: Vec<usize> = if !query.is_empty() {
            matching_items(tab, &query)
        } else if let Some(folder) = self
            .selected_folder
            .as_deref()
            .and_then(|id| tab.folder(id))
        {
            folder.items.clone()
        } else {
            Vec::new()
        };
        let items = tab.items.clone();
        if self.hover_item.is_some_and(|index| !indices.contains(&index)) {
            self.hover_item = None;
        }
        if indices.is_empty() {
            self.hover_item = None;
            let message = if query.is_empty() {
                key::FAVORITES_NO_ITEMS
            } else {
                key::FAVORITES_NO_MATCH
            };
            p.text(
                i18n::text(message),
                RectF {
                    x: rows_rect.x + 6.0,
                    y: rows_rect.y + 4.0,
                    w: rows_rect.w - 12.0,
                    h: 30.0,
                },
                &TextStyle {
                    size: 10.5,
                    color: theme.subtext,
                    ..TextStyle::default()
                },
            );
            return;
        }
        let row_h = item_h();
        let all = items_height(indices.len(), row_h);
        self.list_scroll = self.list_scroll.clamp(0.0, (all - rows_rect.h).max(0.0));
        p.push_clip(rows_rect);
        for (n, index) in indices.iter().copied().enumerate() {
            let Some(item) = items.get(index) else {
                continue;
            };
            let row = item_row_rect(rows_rect, n, self.list_scroll, row_h);
            if row.y + row.h < rows_rect.y || row.y > rows_rect.y + rows_rect.h {
                continue;
            }
            let selected = self.selected_item == Some(index);
            let drop = self.drop_hover == Some(DropTarget::Item(index));
            if selected || drop {
                p.round_rect(
                    row,
                    5.0,
                    faint(theme.accent, if drop { 0x55 } else { 0x28 }),
                );
            }
            let base = item.font_color.map_or(theme.text, |c| readable_color(c, &theme));
            let color = if item.is_missing() { dim(base) } else { base };
            p.icon(
                kind_glyph(item.kind),
                RectF {
                    x: row.x + 6.0,
                    y: row.y + (row.h - 18.0) / 2.0,
                    w: 18.0,
                    h: 18.0,
                },
                12.0,
                color,
            );
            let text_x = row.x + 28.0;
            let name = if item.name.is_empty() {
                i18n::text(key::FAVORITES_UNTITLED)
            } else {
                &item.name
            };
            p.text(
                name,
                RectF {
                    x: text_x,
                    y: row.y,
                    w: (row.x + row.w - text_x - 6.0).max(0.0),
                    h: row.h,
                },
                &TextStyle {
                    size: 12.0,
                    color,
                    ..TextStyle::default()
                },
            );
            if let Some(seen) = clip_rect(row, rows_rect) {
                hits.push(HitRegion {
                    rect: seen,
                    action: Action::Fav(FavAction::SelectItem(index)),
                    drag: false,
                });
                self.item_rows.push(ItemRow { rect: seen, index });
            }
        }
        p.pop_clip();
    }
}

pub(crate) fn faint(c: Rgba, a: u8) -> Rgba {
    Rgba(c.0, c.1, c.2, a)
}

fn dim(c: Rgba) -> Rgba {
    Rgba(c.0, c.1, c.2, ((c.3 as u16 * 0x70) / 0xFF) as u8)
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

fn tooltip_path_label(kind: Kind) -> &'static str {
    match kind {
        Kind::Url => i18n::text(key::FAV_KIND_URL),
        Kind::RemoteDesktop => i18n::text(key::FAV_RDP_SERVER),
        _ => i18n::text(key::FAV_PATH),
    }
}

/// The hover card for one item: only what it has, in a fixed order.
fn item_tooltip(item: &Favorite) -> LinesTip {
    let title = if item.name.is_empty() {
        i18n::text(key::FAVORITES_UNTITLED).to_string()
    } else {
        item.name.clone()
    };
    let mut lines = vec![format!(
        "{}: {}",
        i18n::text(key::FAV_KIND),
        kind_label(item.kind)
    )];
    if !item.full_path.is_empty() {
        lines.push(format!(
            "{}: {}",
            tooltip_path_label(item.kind),
            item.full_path
        ));
    }
    if !item.folder_name.is_empty() {
        lines.push(format!(
            "{}: {}",
            i18n::text(key::FAV_FOLDER),
            item.folder_name
        ));
    }
    if !item.args.is_empty() {
        lines.push(format!("{}: {}", i18n::text(key::FAV_ARGS), item.args));
    }
    if !item.memo.is_empty() {
        lines.push(format!(
            "{}: {}",
            i18n::text(key::FAV_MEMO),
            item.memo.replace(['\r', '\n'], " ")
        ));
    }
    if item.is_missing() {
        lines.push(i18n::text(key::FAV_MISSING).to_string());
    }
    LinesTip { title, lines }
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

/// Moves one element to its final index, not a swap with a neighbour.
fn move_element<T>(items: &mut Vec<T>, from: usize, to: usize) -> bool {
    if from >= items.len() || to >= items.len() || from == to {
        return false;
    }
    let item = items.remove(from);
    items.insert(to, item);
    true
}

/// The selected index after `from` was removed and inserted at `to`, so the
/// same tab stays selected.
fn selected_after_tab_move(selected: usize, from: usize, to: usize, len: usize) -> usize {
    if len == 0 {
        return 0;
    }
    let selected = selected.min(len - 1);
    if from == to || from >= len || to >= len {
        return selected;
    }
    if selected == from {
        return to;
    }
    if from < to {
        if selected > from && selected <= to {
            return selected - 1;
        }
    } else if selected >= to && selected < from {
        return selected + 1;
    }
    selected
}

/// The tab whose left edge is nearest `x`, like the main tab strip's slot.
fn tab_drop_index(chips: &[(RectF, usize)], x: f32) -> Option<usize> {
    let mut best: Option<(usize, f32)> = None;
    for &(rect, index) in chips {
        let distance = (x - rect.x).abs();
        if best.is_none_or(|(_, best_distance)| distance <= best_distance) {
            best = Some((index, distance));
        }
    }
    best.map(|(index, _)| index)
}

fn tab_drop_target(chips: &[(RectF, usize)], strip: RectF, x: f32, y: f32) -> Option<usize> {
    if !strip.contains(x, y) {
        return None;
    }
    tab_drop_index(chips, x)
}

/// The gap a drop at `to` inserts into, in the order as it is now.
fn tab_insertion_boundary(from: usize, to: usize) -> usize {
    if to > from { to + 1 } else { to }
}

/// The x of the gap before `boundary` (0..=widths.len()).
fn tab_boundary_x(widths: &[f32], start: f32, boundary: usize) -> f32 {
    let boundary = boundary.min(widths.len());
    start + widths[..boundary].iter().sum::<f32>() + TAB_GAP * boundary as f32 - TAB_GAP / 2.0
}

fn draw_tab_insert_line(p: &mut Painter, x: f32, y: f32, h: f32, color: Rgba) {
    p.round_rect(
        RectF {
            x: x - 1.0,
            y: y - 2.0,
            w: 2.0,
            h: h + 4.0,
        },
        1.0,
        color,
    );
}
/// The confirmation card, centred in the island and always inside it.
fn launch_modal_rect(area: RectF) -> RectF {
    let w = (area.w - 32.0).clamp(280.0, 560.0).min(area.w.max(0.0));
    let h = (area.h - 32.0).clamp(220.0, 320.0).min(area.h.max(0.0));
    RectF {
        x: area.x + (area.w - w) / 2.0,
        y: area.y + (area.h - h) / 2.0,
        w,
        h,
    }
}

impl FavoritesPanel {
    /// Bottom bar, following the first generation: edit state on the left,
    /// tab settings and the Edit mode / Save button on the right.
    fn draw_edit_bar(&mut self, p: &mut Painter, r: RectF, hits: &mut Vec<HitRegion>) {
        let theme = p.theme.clone();
        let editing = self.is_editing_selected();
        let dirty = self.dirty_tab.is_some();
        let (glyph, status, status_color) = if !self.status.is_empty() {
            (GLYPH_LOCK, self.status.clone(), error_color(&theme))
        } else if self.external_update {
            (
                GLYPH_LOCK,
                i18n::text(key::TEAM_EXTERNAL_UPDATE_EDITING).to_string(),
                theme.accent,
            )
        } else if editing && dirty {
            (
                GLYPH_EDIT,
                format!(
                    "{} · {}",
                    i18n::text(key::FAV_EDITING_STATUS),
                    i18n::text(key::FAV_UNSAVED_STATUS)
                ),
                theme.accent,
            )
        } else if editing {
            (
                GLYPH_EDIT,
                i18n::text(key::FAV_EDITING_STATUS).to_string(),
                theme.accent,
            )
        } else if self.tab().is_some_and(|tab| tab.is_team())
            && self.team_setting_stamp.revision > 0
        {
            (
                GLYPH_LOCK,
                team_sync::status_text(&self.team_setting_stamp),
                theme.subtext,
            )
        } else {
            (
                GLYPH_LOCK,
                i18n::text(key::FAV_EDIT_LOCKED_STATUS).to_string(),
                theme.subtext,
            )
        };

        let button_h = 30.0_f32.min(r.h);
        let button_y = r.y + (r.h - button_h) / 2.0;
        let label_style = TextStyle {
            size: 12.0,
            weight: 600,
            ..TextStyle::default()
        };
        let main_label = if editing {
            i18n::text(key::FAV_SAVE)
        } else {
            i18n::text(key::FAV_EDIT_MODE)
        };
        let main_w = (p.text_width(main_label, &label_style) + 44.0).clamp(92.0, 170.0);
        let settings_label = i18n::text(key::FAV_TAB_SETTINGS);
        let settings_w = (p.text_width(settings_label, &label_style) + 40.0).clamp(84.0, 150.0);
        let main = RectF {
            x: r.x + r.w - main_w,
            y: button_y,
            w: main_w,
            h: button_h,
        };
        let settings = RectF {
            x: main.x - GAP - settings_w,
            y: button_y,
            w: settings_w,
            h: button_h,
        };
        let dirty_team = self.dirty_tab.as_ref().is_some_and(|dirty| {
            self.tabs
                .iter()
                .any(|tab| tab.is_team() && &Self::tab_key(tab) == dirty)
        });
        let reload = if self.external_update || dirty_team {
            let button = RectF {
                x: settings.x - GAP - 34.0,
                y: button_y,
                w: 34.0,
                h: button_h,
            };
            p.round_rect(button, 8.0, faint(theme.text, 0x14));
            p.icon('\u{E72C}', button, 13.0, theme.accent);
            hits.push(HitRegion {
                rect: button,
                action: Action::Fav(FavAction::ReloadTeam),
                drag: false,
            });
            self.tips.push(button, FavTip::ReloadTeam);
            button.x
        } else {
            settings.x
        };

        let status_w = (reload - r.x - 30.0).max(0.0);
        p.icon(
            glyph,
            RectF { x: r.x + 2.0, y: r.y, w: 20.0, h: r.h },
            12.0,
            status_color,
        );
        p.text(
            &status,
            RectF { x: r.x + 26.0, y: r.y, w: status_w, h: r.h },
            &TextStyle {
                size: 11.0,
                color: status_color,
                ..TextStyle::default()
            },
        );

        // Tab settings are a modification, so the button is disabled while
        // locked, exactly as the first generation greyed it out.
        p.round_rect(settings, 8.0, faint(theme.text, if editing { 0x14 } else { 0x08 }));
        p.icon(
            GLYPH_SETTINGS,
            RectF { x: settings.x + 8.0, y: settings.y, w: 20.0, h: settings.h },
            12.0,
            if editing { theme.text } else { faint(theme.subtext, 0x66) },
        );
        p.text(
            settings_label,
            RectF {
                x: settings.x + 28.0,
                y: settings.y,
                w: (settings.w - 34.0).max(0.0),
                h: settings.h,
            },
            &TextStyle {
                size: 12.0,
                weight: 600,
                color: if editing { theme.text } else { faint(theme.subtext, 0x66) },
                align: Align::Center,
                ..TextStyle::default()
            },
        );
        if editing {
            hits.push(HitRegion {
                rect: settings,
                action: Action::Fav(FavAction::TabSettings),
                drag: false,
            });
        }

        p.round_rect(main, 8.0, if editing { theme.accent } else { faint(theme.accent, 0x38) });
        p.icon(
            if editing { GLYPH_SAVE } else { GLYPH_EDIT },
            RectF { x: main.x + 10.0, y: main.y, w: 20.0, h: main.h },
            12.0,
            if editing { theme.on_accent() } else { theme.text },
        );
        p.text(
            main_label,
            RectF {
                x: main.x + 30.0,
                y: main.y,
                w: (main.w - 38.0).max(0.0),
                h: main.h,
            },
            &TextStyle {
                size: 12.0,
                weight: 700,
                color: if editing { theme.on_accent() } else { theme.text },
                align: Align::Center,
                ..TextStyle::default()
            },
        );
        hits.push(HitRegion {
            rect: main,
            action: Action::Fav(FavAction::EditModeButton),
            drag: false,
        });
    }

    fn draw_launch_confirmation(&self, p: &mut Painter, area: RectF, hits: &mut Vec<HitRegion>) {
        let Some(pending) = &self.pending_launch else {
            return;
        };
        let theme = p.theme.clone();
        p.round_rect(area, 0.0, Rgba(0, 0, 0, 0x99));
        hits.push(HitRegion {
            rect: area,
            action: Action::Fav(FavAction::LaunchBlock),
            drag: false,
        });
        let card = launch_modal_rect(area);
        let bg = Rgba(theme.tint.0, theme.tint.1, theme.tint.2, 0xFF);
        p.round_rect(card, 14.0, bg);
        p.round_rect(card, 14.0, faint(theme.text, 0x14));
        p.round_rect_stroke(card, 14.0, 1.0, faint(theme.text, 0x33));

        let pad = 20.0;
        let inner = RectF {
            x: card.x + pad,
            y: card.y + pad,
            w: (card.w - 2.0 * pad).max(0.0),
            h: (card.h - 2.0 * pad).max(0.0),
        };
        let button_h = 34.0;
        let buttons_y = inner.y + inner.h - button_h;
        let mut y = inner.y;
        // Title with the command glyph.
        let icon = RectF { x: inner.x, y, w: 26.0, h: 26.0 };
        p.round_rect(icon, 8.0, faint(theme.accent, 0x2E));
        p.icon(GLYPH_COMMAND, icon, 14.0, theme.accent);
        p.text(
            i18n::text(key::FAV_TEAM_LAUNCH_TITLE),
            RectF { x: inner.x + 34.0, y: y + 2.0, w: (inner.w - 34.0).max(0.0), h: 22.0 },
            &TextStyle { size: 15.0, weight: 700, color: theme.text, ..TextStyle::default() },
        );
        y += 30.0;
        p.text(
            &pending.name,
            RectF { x: inner.x, y, w: inner.w, h: 18.0 },
            &TextStyle { size: 13.0, weight: 600, color: theme.text, ..TextStyle::default() },
        );
        y += 20.0;
        let body_style = TextStyle {
            size: 11.5,
            color: theme.subtext,
            ellipsis: false,
            ..TextStyle::default()
        };
        let body = i18n::text(key::FAV_TEAM_LAUNCH_BODY);
        let body_h = p.wrapped_size(body, inner.w, &body_style).1.clamp(15.0, 32.0);
        p.text(body, RectF { x: inner.x, y, w: inner.w, h: body_h }, &body_style);
        y += body_h + 8.0;

        // Target and arguments, each in its own box so they can be read
        // exactly. Long values wrap inside the box; the buttons keep their
        // own row whatever the value length.
        let rows_top = y;
        let rows_room = (buttons_y - 12.0 - rows_top).max(0.0);
        let row_h = (rows_room / 2.0).clamp(0.0, 52.0);
        let args = if pending.confirmation.args.trim().is_empty() {
            i18n::text(key::FAV_TEAM_LAUNCH_NO_ARGS)
        } else {
            &pending.confirmation.args
        };
        for (index, (label, value)) in [
            (i18n::text(key::FAV_TEAM_LAUNCH_TARGET), pending.confirmation.target.as_str()),
            (i18n::text(key::FAV_TEAM_LAUNCH_ARGS), args),
        ]
        .into_iter()
        .enumerate()
        {
            let row = RectF {
                x: inner.x,
                y: rows_top + index as f32 * row_h,
                w: inner.w,
                h: (row_h - 6.0).max(0.0),
            };
            if row.h <= 0.0 {
                continue;
            }
            p.round_rect(row, 8.0, faint(theme.text, 0x12));
            let label_w = 64.0_f32.min(row.w * 0.3);
            p.text(
                label,
                RectF { x: row.x + 10.0, y: row.y, w: label_w, h: row.h },
                &TextStyle { size: 11.0, weight: 600, color: theme.subtext, ..TextStyle::default() },
            );
            p.text(
                value,
                RectF {
                    x: row.x + 10.0 + label_w,
                    y: row.y + 3.0,
                    w: (row.w - 20.0 - label_w).max(0.0),
                    h: (row.h - 6.0).max(0.0),
                },
                &TextStyle {
                    size: 11.5,
                    color: theme.text,
                    ellipsis: false,
                    ..TextStyle::default()
                },
            );
        }

        let cancel_label = i18n::text(key::FAV_CANCEL);
        let run_label = i18n::text(key::FAV_TEAM_LAUNCH_RUN);
        let btn_style = TextStyle { size: 12.5, weight: 600, ..TextStyle::default() };
        let cancel_w = (p.text_width(cancel_label, &btn_style) + 36.0).clamp(96.0, 180.0);
        let run_w = (p.text_width(run_label, &btn_style) + 36.0).clamp(96.0, 180.0);
        let run = RectF { x: inner.x + inner.w - run_w, y: buttons_y, w: run_w, h: button_h };
        let cancel = RectF { x: run.x - 10.0 - cancel_w, y: buttons_y, w: cancel_w, h: button_h };
        for (rect, label, action, focused, primary) in [
            (cancel, cancel_label, FavAction::LaunchCancel, pending.focus == LaunchFocus::Cancel, false),
            (run, run_label, FavAction::LaunchRun, pending.focus == LaunchFocus::Run, true),
        ] {
            let fill = if primary {
                theme.accent
            } else {
                faint(theme.text, 0x1C)
            };
            p.round_rect(rect, 9.0, fill);
            if focused {
                p.round_rect_stroke(rect.inset(-2.0), 11.0, 2.0, theme.accent);
            }
            p.text(
                label,
                rect,
                &TextStyle {
                    size: 12.5,
                    weight: 600,
                    color: if primary { theme.on_accent() } else { theme.text },
                    align: Align::Center,
                    ..TextStyle::default()
                },
            );
            hits.push(HitRegion { rect, action: Action::Fav(action), drag: false });
        }
    }
}

/// A plan that may be launched. A rejection tells the user and leaves the
/// island open; `Nothing` launches nothing.
fn accepted_plan(favorite: &Favorite, hwnd: HWND) -> Option<super::launch::LaunchPlan> {
    match super::launch::checked_plan(favorite) {
        Ok(plan) if plan == super::launch::LaunchPlan::Nothing => None,
        Ok(plan) => Some(plan),
        Err(rejection) => {
            log::debug(&format!("favourites: open refused ({rejection:?})"));
            super::launch::notify_rejected(hwnd, rejection);
            None
        }
    }
}

fn confirm(hwnd: HWND, text: &str) -> bool {
    let text = HSTRING::from(text);
    let caption = HSTRING::from("ScrollPocket");
    unsafe {
        MessageBoxW(
            Some(hwnd),
            PCWSTR(text.as_ptr()),
            PCWSTR(caption.as_ptr()),
            MB_YESNO | MB_ICONQUESTION | MB_DEFBUTTON2 | MB_SETFOREGROUND,
        ) == IDYES
    }
}

impl Panel for FavoritesPanel {
    fn id(&self) -> PanelId {
        PanelId::Favorites
    }

    fn on_open(&mut self, ctx: &mut Ctx) {
        self.open = true;
        self.tx = Some(ctx.tx.clone());
        self.last_poll = Instant::now() - team_sync::POLL;
        self.configure_team(ctx.cfg);
        self.reload();
    }

    fn on_close(&mut self, _ctx: &mut Ctx) {
        self.open = false;
        // Closing the pocket saves staged changes and locks again. If the
        // save fails, dirty_tab keeps the changes for the next open.
        let _ = self.persist_now();
        self.editing_tab = None;
        self.release_edit_lock();
        self.pending_launch = None;
        self.search.release();
        self.close_editor();
        self.drag = None;
        self.drop_hover = None;
        self.tab_drag = None;
        self.hover_item = None;
    }

    fn draw(&mut self, p: &mut Painter, area: RectF, hits: &mut Vec<HitRegion>) {
        self.tips.clear();
        self.area = area;
        if self.tabs.is_empty() {
            let theme = p.theme.clone();
            p.text(
                i18n::text(key::FAVORITES_EMPTY),
                RectF { h: 20.0, ..area },
                &TextStyle {
                    size: 12.0,
                    color: theme.subtext,
                    ..TextStyle::default()
                },
            );
            hits.push(HitRegion {
                rect: area,
                action: Action::Fav(FavAction::AddTab),
                drag: false,
            });
            return;
        }
        let tabs = RectF { h: TAB_H, ..area };
        self.tabs_rect = tabs;
        self.draw_tabs(p, tabs, hits);

        let tools = RectF {
            x: area.x,
            y: area.y + TAB_H + GAP,
            w: area.w,
            h: SEARCH_H,
        };
        self.draw_search_and_tools(p, tools, hits);

        let footer_h = 38.0;
        let body = RectF {
            x: area.x,
            y: tools.y + tools.h + GAP,
            w: area.w,
            h: (area.y + area.h - tools.y - tools.h - GAP - footer_h).max(0.0),
        };
        let tree_w = (body.w * 0.36).clamp(120.0, 230.0).min(body.w * 0.5);
        let tree = RectF { w: tree_w, ..body };
        let list = RectF {
            x: body.x + tree_w + GAP,
            w: (body.w - tree_w - GAP).max(0.0),
            ..body
        };
        self.draw_tree(p, tree, hits);
        self.draw_items(p, list, hits);
        self.draw_edit_bar(
            p,
            RectF {
                x: area.x,
                y: body.y + body.h,
                w: area.w,
                h: footer_h,
            },
            hits,
        );
        if let Some(editor) = &mut self.editor {
            editor.draw(p, area, hits, &mut self.tips);
        }
        self.draw_launch_confirmation(p, area, hits);
    }

    fn on_action(&mut self, action: &Action, ctx: &mut Ctx) -> bool {
        let Action::Fav(action) = action else {
            return false;
        };
        if self.pending_launch.is_some() {
            match action {
                FavAction::LaunchRun => self.confirm_pending_launch(ctx),
                FavAction::LaunchCancel => self.pending_launch = None,
                _ => {}
            }
            return true;
        }
        if matches!(action, FavAction::ReloadTeam) {
            self.reload_team(ctx.hwnd);
            return true;
        }
        if let Some(editor) = &mut self.editor {
            let outcome = editor.handle(action, ctx.hwnd);
            match outcome {
                Outcome::None => {}
                Outcome::Save => self.commit_editor(),
                Outcome::Cancel => self.close_editor(),
                Outcome::PickPath => {
                    let target = if editor.is_dir() {
                        super::PickTarget::EditorFolder
                    } else {
                        super::PickTarget::EditorPath
                    };
                    picker::pick(ctx.tx.clone(), ctx.hwnd, target);
                }
                Outcome::PickIcon => {
                    picker::pick(ctx.tx.clone(), ctx.hwnd, super::PickTarget::EditorIcon)
                }
            }
            return true;
        }
        match action {
            FavAction::SelectTab(index) => self.select_tab(*index),
            FavAction::AddTab => self.add_tab(ctx.hwnd),
            FavAction::ToggleFolder(id) => {
                let current = self
                    .tab()
                    .and_then(|tab| tab.folder(id))
                    .map(|folder| self.is_expanded(folder))
                    .unwrap_or(true);
                self.expanded.insert(id.clone(), !current);
            }
            FavAction::SelectFolder(id) => {
                self.selected_folder = Some(id.clone());
                self.selected_item = None;
                self.list_scroll = 0.0;
            }
            FavAction::SelectItem(index) => self.select_or_open(*index, ctx),
            FavAction::OpenItem(index) => self.open_item(*index, ctx),
            FavAction::FocusSearch => self.search.focus(ctx.hwnd),
            FavAction::ClearSearch => {
                self.search.text.clear();
                self.search.release();
            }
            FavAction::AddFolder(parent) => {
                let editor = Editor::add_folder(parent.clone());
                self.open_editor(editor, ctx.hwnd);
            }
            FavAction::AddItem => self.add_new_item(ctx),
            FavAction::EditFolder(id) => {
                if let Some(folder) = self.tab().and_then(|tab| tab.folder(id)) {
                    let editor =
                        Editor::rename_folder(id, &folder.name, folder.color, &folder.icon);
                    self.open_editor(editor, ctx.hwnd);
                }
            }
            FavAction::DeleteFolder(id) => self.delete_folder(id, ctx.hwnd),
            FavAction::EditItem(index) => {
                if let Some(item) = self.tab().and_then(|tab| tab.items.get(*index)) {
                    let editor = Editor::edit_item(*index, item);
                    self.open_editor(editor, ctx.hwnd);
                }
            }
            FavAction::DuplicateItem(index) => self.duplicate_item(*index),
            FavAction::DeleteItem(index) => self.delete_item(*index, ctx.hwnd),
            FavAction::OpenItemFolder(index) => self.open_containing(*index),
            FavAction::CopyPath(index) => {
                if let Some(item) = self.tab().and_then(|tab| tab.items.get(*index)) {
                    self.copy_text(ctx.hwnd, &item.full_path);
                }
            }
            FavAction::CopyFolderPath(index) => {
                if let Some(item) = self.tab().and_then(|tab| tab.items.get(*index)) {
                    self.copy_text(ctx.hwnd, &item.folder);
                }
            }
            FavAction::ReadOnlyItem(index) => {
                self.open_with(*index, DoubleClickKind::ReadOnlyOpen, ctx)
            }
            FavAction::CopyOpenItem(index) => {
                self.open_with(*index, DoubleClickKind::CopyOpen, ctx)
            }
            FavAction::Properties(index) => self.properties(*index),
            FavAction::EditModeButton => {
                if self.is_editing_selected() {
                    self.save_and_lock();
                } else {
                    self.enter_edit_mode(self.selected);
                }
            }
            FavAction::TabSettings => self.rename_tab(self.selected, ctx.hwnd),
            FavAction::EditorBlock => {}
            _ => return false,
        }
        true
    }

    fn on_event(&mut self, event: &AppEvent, ctx: &mut Ctx) -> bool {
        match event {
            AppEvent::TimerTick if self.open => {
                self.poll_team_if_due();
                false
            }
            AppEvent::TeamFavoritesRefresh {
                generation,
                signature,
                stamp,
                tabs,
            } => self.team_refreshed(*generation, signature.clone(), stamp.clone(), tabs.clone()),
            AppEvent::ConfigChanged => {
                if !self.open {
                    return false;
                }
                if self.configure_team(ctx.cfg) {
                    self.reload();
                    true
                } else {
                    false
                }
            }
            AppEvent::Favorite(News::Over { x, y }) if self.pending_launch.is_none() => {
                self.drop_hover = if self.is_editing_selected() {
                    self.drop_target_at(*x, *y)
                } else {
                    None
                };
                if let Some(DropTarget::Folder(id)) = &self.drop_hover {
                    self.expanded.insert(id.clone(), true);
                }
                true
            }
            AppEvent::Favorite(News::Left) => {
                self.drop_hover = None;
                true
            }
            AppEvent::Favorite(News::Dropped { files, url, x, y })
                if self.pending_launch.is_none() =>
            {
                self.drop_hover = None;
                self.drop_files(files, url.clone(), *x, *y, Some(ctx.hwnd));
                true
            }
            AppEvent::FavoritePick { target, paths } => {
                if let (Some(editor), Some(path)) = (&mut self.editor, paths.first()) {
                    match target {
                        super::PickTarget::EditorPath | super::PickTarget::EditorFolder => {
                            editor.set_path(path)
                        }
                        super::PickTarget::EditorIcon => editor.set_icon(path),
                    }
                }
                true
            }
            _ => false,
        }
    }

    fn on_char(&mut self, c: char, ctx: &mut Ctx) -> bool {
        if self.pending_launch.is_some() {
            return true;
        }
        if let Some(editor) = &mut self.editor {
            match editor.on_char(c, ctx.hwnd) {
                Outcome::None => {}
                Outcome::Save => self.commit_editor(),
                Outcome::Cancel => self.close_editor(),
                Outcome::PickPath => {
                    let target = if editor.is_dir() {
                        super::PickTarget::EditorFolder
                    } else {
                        super::PickTarget::EditorPath
                    };
                    picker::pick(ctx.tx.clone(), ctx.hwnd, target);
                }
                Outcome::PickIcon => {
                    picker::pick(ctx.tx.clone(), ctx.hwnd, super::PickTarget::EditorIcon)
                }
            }
            return true;
        }
        if !self.search.active() {
            return false;
        }
        match c {
            '\u{1b}' => {
                self.search.text.clear();
                self.search.release();
            }
            '\r' | '\n' => self.search.release(),
            _ => {
                self.search.on_char(c, ctx.hwnd);
                self.list_scroll = 0.0;
            }
        }
        true
    }

    fn on_key(&mut self, key: VIRTUAL_KEY, ctx: &mut Ctx) -> bool {
        if let Some(focus) = self.pending_launch.as_ref().map(|pending| pending.focus) {
            match key {
                VK_ESCAPE => self.pending_launch = None,
                VK_TAB | VK_LEFT | VK_RIGHT => {
                    if let Some(pending) = &mut self.pending_launch {
                        pending.focus = match focus {
                            LaunchFocus::Cancel => LaunchFocus::Run,
                            LaunchFocus::Run => LaunchFocus::Cancel,
                        };
                    }
                }
                VK_RETURN | VK_SPACE => {
                    if focus == LaunchFocus::Run {
                        self.confirm_pending_launch(ctx);
                    } else {
                        self.pending_launch = None;
                    }
                }
                _ => {}
            }
            return true;
        }
        if let Some(editor) = &mut self.editor {
            if key == VK_TAB {
                editor.cycle_focus(ctx.hwnd);
            } else {
                editor.on_key(key);
            }
            return true;
        }
        if key == VK_ESCAPE && self.tab_drag.is_some() {
            self.tab_drag = None;
            return true;
        }
        // Ctrl+E enters edit mode; Ctrl+S saves and locks again.
        if unsafe { GetKeyState(VK_CONTROL.0.into()) < 0 } {
            match key.0 {
                0x45 => {
                    self.enter_edit_mode(self.selected);
                    return true;
                }
                0x53 if self.is_editing_selected() => {
                    self.save_and_lock();
                    return true;
                }
                _ => {}
            }
        }
        if self.search.active() {
            if self.search.on_key(key) {
                return true;
            }
            if key == VK_ESCAPE {
                self.search.text.clear();
                self.search.release();
                return true;
            }
        }
        false
    }

    fn on_context_menu(&mut self, x: f32, y: f32, ctx: &mut Ctx) -> bool {
        if self.pending_launch.is_some() {
            return true;
        }
        self.context_menu(x, y, ctx)
    }

    fn on_press(&mut self, x: f32, y: f32, ctx: &mut Ctx) -> bool {
        if self.pending_launch.is_some() {
            return false;
        }
        if let Some(editor) = &mut self.editor {
            let Some(id) = editor.field_at(x, y) else {
                self.editor_pressed = false;
                return false;
            };
            editor.focus_field(id, ctx.hwnd);
            editor.press(x, y);
            self.editor_pressed = true;
            return true;
        }
        if let Some(index) = self.tab_index_at(x, y) {
            if let Some(chip) = self.tab_chip_rect(index) {
                self.tab_drag = Some(TabDrag {
                    from: index,
                    start: (x, y),
                    grab: x - chip.x,
                    width: chip.w,
                    x,
                    moved: false,
                    to: Some(index),
                });
                return true;
            }
        }
        if self.search_rect.contains(x, y) {
            self.search.focus(ctx.hwnd);
            self.search.press(x, y);
            self.search_pressed = true;
            return true;
        }
        self.search_pressed = false;
        if self.tree_rect.contains(x, y) {
            if let Some(row) = self
                .tree_rows
                .iter()
                .find(|row| row.rect.contains(x, y))
                .cloned()
            {
                self.selected_folder = Some(row.id.clone());
                self.selected_item = None;
                self.drag = Some(Drag {
                    kind: DragKind::Folder(row.id),
                    start: (x, y),
                    moved: false,
                    target: None,
                });
                return true;
            }
            return false;
        }
        if self.list_rect.contains(x, y) {
            if let Some(row) = self
                .item_rows
                .iter()
                .find(|row| row.rect.contains(x, y))
                .cloned()
            {
                self.selected_item = Some(row.index);
                self.drag = Some(Drag {
                    kind: DragKind::Item(row.index),
                    start: (x, y),
                    moved: false,
                    target: None,
                });
                return true;
            }
        }
        false
    }

    fn on_press_move(&mut self, x: f32, y: f32) {
        if self.pending_launch.is_some() {
            return;
        }
        if let Some(drag) = self.tab_drag.as_ref() {
            if !drag.moved && (x - drag.start.0).hypot(y - drag.start.1) < DRAG_START {
                return;
            }
            let to = if self.is_editing_index(drag.from) {
                self.tab_drop_at(x, y)
            } else {
                None
            };
            if let Some(drag) = self.tab_drag.as_mut() {
                drag.moved = true;
                drag.x = x;
                drag.to = to;
            }
            return;
        }
        if let Some(editor) = &mut self.editor {
            if self.editor_pressed {
                editor.drag(x, y);
            }
            return;
        }
        if self.search_pressed {
            self.search.drag(x, y);
            return;
        }
        let Some(drag) = self.drag.as_ref() else {
            return;
        };
        let kind = drag.kind.clone();
        let moved = drag.moved || (x - drag.start.0).hypot(y - drag.start.1) >= DRAG_START;
        if !moved {
            return;
        }
        let target = if self.is_editing_selected() {
            self.drop_target_at(x, y)
        } else {
            None
        };
        if let Some(drag) = &mut self.drag {
            drag.moved = true;
            drag.target = target;
        }
        if let DragKind::Item(index) = kind {
            if !self.area.contains(x, y) {
                self.drag = None;
                unsafe {
                    let _ = ReleaseCapture();
                }
                self.drag_to_explorer(index);
            }
        }
    }

    fn on_press_end(&mut self, x: f32, y: f32, ctx: &mut Ctx) -> bool {
        if self.pending_launch.is_some() {
            self.drag = None;
            self.tab_drag = None;
            return true;
        }
        if let Some(drag) = self.tab_drag.take() {
            if !drag.moved {
                if let Some(index) = self.tab_index_at(x, y) {
                    self.select_tab(index);
                } else if self.tab_plus_rect().contains(x, y) {
                    self.add_tab(ctx.hwnd);
                }
                return true;
            }
            if let Some(to) = self.tab_drop_at(x, y) {
                self.move_tab_to(drag.from, to);
            }
            return true;
        }
        let Some(drag) = self.drag.take() else {
            return false;
        };
        if !drag.moved {
            match drag.kind {
                DragKind::Item(index) => self.select_or_open(index, ctx),
                DragKind::Folder(id) => {
                    self.selected_folder = Some(id);
                    self.selected_item = None;
                }
            }
            return true;
        }
        if !self.is_editing_selected() {
            self.status = i18n::text(key::FAV_EDIT_REQUIRED).to_string();
            return true;
        }
        let target = self.drop_target_at(x, y);
        match drag.kind {
            DragKind::Item(index) => match target {
                Some(DropTarget::Folder(folder)) => {
                    if let Some(tab) = self.tab_mut() {
                        tab.move_item_to_folder(index, &folder, None);
                        self.selected_folder = Some(folder);
                    }
                    self.persist();
                }
                Some(DropTarget::Item(target_index)) => {
                    let query = self.search.text.trim().to_string();
                    if query.is_empty() {
                        let folder_id = self
                            .tab()
                            .and_then(|tab| tab.items.get(index))
                            .map(|item| item.folder_id.clone());
                        if let Some(folder_id) = folder_id {
                            let positions =
                                self.tab()
                                    .and_then(|tab| tab.folder(&folder_id))
                                    .map(|folder| {
                                        let from = folder.items.iter().position(|&i| i == index);
                                        let to =
                                            folder.items.iter().position(|&i| i == target_index);
                                        (from, to)
                                    });
                            if let Some((Some(from), Some(to))) = positions {
                                if let Some(tab) = self.tab_mut() {
                                    tab.reorder_item(&folder_id, from, to);
                                }
                                self.persist();
                            }
                        }
                    }
                }
                Some(DropTarget::ListEnd) => {
                    let query = self.search.text.trim().to_string();
                    if query.is_empty() {
                        let folder_id = self
                            .tab()
                            .and_then(|tab| tab.items.get(index))
                            .map(|item| item.folder_id.clone());
                        if let Some(folder_id) = folder_id {
                            let from = self
                                .tab()
                                .and_then(|tab| tab.folder(&folder_id))
                                .and_then(|folder| folder.items.iter().position(|&i| i == index));
                            let last = self
                                .tab()
                                .and_then(|tab| tab.folder(&folder_id))
                                .map(|folder| folder.items.len().saturating_sub(1));
                            if let (Some(from), Some(to)) = (from, last) {
                                if let Some(tab) = self.tab_mut() {
                                    tab.reorder_item(&folder_id, from, to);
                                }
                                self.persist();
                            }
                        }
                    }
                }
                _ => {}
            },
            DragKind::Folder(id) => {
                let (above, below) = match &target {
                    Some(DropTarget::Folder(target_id)) => {
                        let row = self.tree_rows.iter().find(|row| &row.id == target_id);
                        (
                            row.is_some_and(|row| y < row.rect.y + row.rect.h / 3.0),
                            row.is_some_and(|row| y > row.rect.y + row.rect.h * 2.0 / 3.0),
                        )
                    }
                    _ => (false, false),
                };
                let Some(tab) = self.tab_mut() else {
                    return true;
                };
                match target {
                    Some(DropTarget::Folder(target_id)) if target_id != id => {
                        let (parent, index, len) = folder_location(&tab.roots, &target_id);
                        if above || below {
                            let at = if above { index } else { index + 1 };
                            tab.move_folder(&id, parent.as_deref(), at.min(len));
                        } else {
                            tab.move_folder(&id, Some(&target_id), usize::MAX);
                        }
                        self.persist();
                    }
                    Some(DropTarget::Root) => {
                        tab.move_folder(&id, None, usize::MAX);
                        self.persist();
                    }
                    _ => {}
                }
            }
        }
        true
    }

    fn on_hover(&mut self, x: f32, y: f32, _ctx: &mut Ctx) -> bool {
        if self.pending_launch.is_some() {
            self.over_tree = false;
            self.over_list = false;
            self.over_tabs = false;
            let tip = self.tips.hover(x, y);
            return self.hover_item.take().is_some() || tip;
        }
        if self.tab_drag.is_some() {
            let tip = self.tips.hover(x, y);
            return self.hover_item.take().is_some() || tip;
        }
        self.over_tree = self.tree_area.contains(x, y);
        self.over_list = self.list_area.contains(x, y);
        self.over_tabs = self.tabs_rect.contains(x, y);
        let now = if self.editor.is_some() || self.drag.is_some() {
            None
        } else {
            self.item_rows
                .iter()
                .find(|row| row.rect.contains(x, y))
                .map(|row| row.index)
        };
        let tips = self.tips.hover(x, y);
        if now == self.hover_item {
            return tips;
        }
        self.hover_item = now;
        true
    }

    fn hover_tooltip(&self, p: &Painter, max_w: f32) -> Option<MeasuredTooltip> {
        if self.pending_launch.is_some() || self.drag.is_some() || self.tab_drag.is_some() {
            return None;
        }
        if let Some(tip) = self.tips.current() {
            return measure_label(p, i18n::text(fav_tip_key(tip)), max_w);
        }
        if self.editor.is_some() {
            return None;
        }
        let item = self.tab()?.items.get(self.hover_item?)?;
        Some(Tooltip::Lines(item_tooltip(item)).measure(p, max_w))
    }

    fn on_leave(&mut self) -> bool {
        self.over_tree = false;
        self.over_list = false;
        self.over_tabs = false;
        let tip = self.tips.leave();
        self.hover_item.take().is_some() || tip
    }

    fn caret_rect(&self) -> Option<RectF> {
        if self.pending_launch.is_some() {
            None
        } else if let Some(editor) = &self.editor {
            editor.caret_rect()
        } else {
            self.search.caret_rect()
        }
    }

    fn background_tick_ms(&self) -> Option<u32> {
        (self.open && self.team_enabled && self.team_root.is_some())
            .then_some(team_sync::POLL.as_millis() as u32)
    }

    fn holds_open(&self) -> bool {
        self.pending_launch.is_some()
            || self.menu_open
            || self.editor.is_some()
            || self.search.has_keyboard()
            || self.drag.is_some()
            || self.tab_drag.is_some()
    }

    fn on_wheel(&mut self, delta: i32) -> bool {
        if self.pending_launch.is_some() {
            return true;
        }
        if self.tab_drag.is_some() {
            return false;
        }
        if let Some(editor) = &mut self.editor {
            editor.on_wheel(delta);
        } else if self.over_tabs {
            self.tab_scroll -= delta as f32 / 120.0 * 80.0;
        } else if self.over_tree {
            self.tree_scroll -= delta as f32 / 120.0 * (3.0 * row_h());
        } else if self.over_list {
            self.list_scroll -= delta as f32 / 120.0 * (3.0 * item_pitch(item_h()));
            self.hover_item = None;
        } else {
            return false;
        }
        true
    }
}

fn folder_location(roots: &[Folder], id: &str) -> (Option<String>, usize, usize) {
    fn walk(
        roots: &[Folder],
        id: &str,
        parent: Option<&str>,
    ) -> Option<(Option<String>, usize, usize)> {
        for (index, folder) in roots.iter().enumerate() {
            if folder.id == id {
                return Some((parent.map(str::to_string), index, roots.len()));
            }
            if let Some(found) = walk(&folder.children, id, Some(&folder.id)) {
                return Some(found);
            }
        }
        None
    }
    walk(roots, id, None).unwrap_or((None, 0, roots.len()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_icon_button_tip_has_words_in_japanese_english_and_korean() {
        for tip in [
            FavTip::AddTab,
            FavTip::Search,
            FavTip::AddFolder,
            FavTip::ReloadTeam,
            FavTip::Color,
        ] {
            let label = fav_tip_key(tip);
            assert!(!label.is_empty(), "{tip:?}");
            for language in [i18n::Language::Ja, i18n::Language::En, i18n::Language::Ko] {
                let text = i18n::text_in(language, label);
                assert!(!text.is_empty(), "{tip:?} {language:?}");
                assert_ne!(text, label, "{tip:?} {language:?}");
            }
        }
    }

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
        let tab =
            crate::favorites::parse_tab(PICTURE_YAML, "22222222-2222-2222-2222-222222222222.yaml")
                .unwrap();
        let mut panel = FavoritesPanel::new();
        panel.tabs = vec![tab];
        panel.selected_folder = panel.tabs[0].first_folder_id();
        crate::ui::painter::shot::tab(PanelId::Favorites, |p, area, hits| {
            panel.draw(p, area, hits)
        });
    }

    #[test]
    fn dropping_a_url_uses_the_selected_folder() {
        let mut panel = FavoritesPanel::new();
        let tab = crate::favorites::parse_tab(PICTURE_YAML, "t.yaml").unwrap();
        panel.tabs = vec![tab];
        panel.selected_folder = Some("play".into());
        panel.enter_edit_mode(0);
        panel.drop_files(&[], Some("https://example.com/x".into()), -10.0, -10.0, None);
        let item = panel.tabs[0].items.last().unwrap();
        assert_eq!(item.kind, Kind::Url);
        assert_eq!(item.folder_id, "play");
    }

    #[test]
    fn tabs_start_locked_and_save_relocks() {
        let dir = std::env::temp_dir().join(format!(
            "scrollpocket2-favourites-edit-mode-{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("t.yaml");
        std::fs::write(&path, PICTURE_YAML).unwrap();

        let mut panel = FavoritesPanel::new();
        let mut tab = crate::favorites::parse_tab(PICTURE_YAML, "t.yaml").unwrap();
        tab.source = Some(path.clone());
        panel.tabs = vec![tab];
        panel.selected_folder = Some("work".into());
        let before = panel.tabs[0].items.len();

        assert!(!panel.is_editing_selected());
        panel.duplicate_item(1);
        panel.drop_files(&[], Some("https://example.com/x".into()), -10.0, -10.0, None);
        assert_eq!(panel.tabs[0].items.len(), before);

        panel.enter_edit_mode(0);
        assert!(panel.is_editing_selected());
        panel.duplicate_item(1);
        assert_eq!(panel.tabs[0].items.len(), before + 1);
        assert!(panel.dirty_tab.is_some());
        assert_eq!(std::fs::read_to_string(&path).unwrap(), PICTURE_YAML);

        assert!(panel.save_and_lock());
        assert!(!panel.is_editing_selected());
        assert!(panel.dirty_tab.is_none());
        assert_ne!(std::fs::read_to_string(&path).unwrap(), PICTURE_YAML);
        let _ = std::fs::remove_dir_all(&dir);
    }

    fn chip(x: f32, w: f32, index: usize) -> (RectF, usize) {
        (
            RectF {
                x,
                y: 0.0,
                w,
                h: TAB_H,
            },
            index,
        )
    }

    #[test]
    fn a_dropped_tab_is_inserted_instead_of_swapped() {
        let mut tabs = vec![0, 1, 2, 3, 4];
        assert!(move_element(&mut tabs, 0, 3));
        assert_eq!(tabs, [1, 2, 3, 0, 4]);
        assert!(move_element(&mut tabs, 4, 1));
        assert_eq!(tabs, [1, 4, 2, 3, 0]);
        assert!(!move_element(&mut tabs, 1, 1));
        assert_eq!(tabs, [1, 4, 2, 3, 0]);
        assert!(!move_element(&mut tabs, 8, 1));
        assert_eq!(tabs, [1, 4, 2, 3, 0]);
    }

    #[test]
    fn moving_a_tab_keeps_the_same_tab_selected() {
        for len in 1..=7 {
            for from in 0..len {
                for to in 0..len {
                    for selected in 0..len {
                        let mut tabs: Vec<usize> = (0..len).collect();
                        let selected_id = tabs[selected];
                        move_element(&mut tabs, from, to);
                        let now = selected_after_tab_move(selected, from, to, len);
                        assert_eq!(
                            tabs[now], selected_id,
                            "len {len}, {from} -> {to}, selected {selected}"
                        );
                    }
                }
            }
        }
    }

    #[test]
    fn the_drop_slot_follows_variable_width_chips() {
        let chips = vec![
            chip(100.0, 44.0, 2),
            chip(148.0, 100.0, 3),
            chip(252.0, 60.0, 4),
        ];
        assert_eq!(tab_drop_index(&chips, 90.0), Some(2));
        assert_eq!(tab_drop_index(&chips, 123.9), Some(2));
        assert_eq!(tab_drop_index(&chips, 124.0), Some(3));
        assert_eq!(tab_drop_index(&chips, 199.9), Some(3));
        assert_eq!(tab_drop_index(&chips, 200.0), Some(4));
        assert_eq!(tab_drop_index(&chips, 400.0), Some(4));
        assert_eq!(tab_drop_index(&[], 100.0), None);
    }

    #[test]
    fn a_drop_outside_the_strip_cancels() {
        let chips = vec![chip(100.0, 44.0, 2), chip(148.0, 100.0, 3)];
        let strip = RectF {
            x: 100.0,
            y: 0.0,
            w: 200.0,
            h: TAB_H,
        };
        assert_eq!(tab_drop_target(&chips, strip, 150.0, 10.0), Some(3));
        assert_eq!(tab_drop_target(&chips, strip, 150.0, TAB_H + 1.0), None);
        assert_eq!(tab_drop_target(&chips, strip, 50.0, 10.0), None);
    }

    #[test]
    fn the_insert_line_sits_in_the_gap_before_the_final_slot() {
        let widths = [44.0, 100.0, 60.0];
        assert_eq!(tab_insertion_boundary(0, 2), 3);
        assert_eq!(tab_insertion_boundary(2, 0), 0);
        assert_eq!(tab_insertion_boundary(1, 1), 1);
        assert_eq!(tab_boundary_x(&widths, 100.0, 0), 98.0);
        assert_eq!(tab_boundary_x(&widths, 100.0, 1), 146.0);
        assert_eq!(tab_boundary_x(&widths, 100.0, 2), 250.0);
        assert_eq!(tab_boundary_x(&widths, 100.0, 3), 314.0);
    }

    #[test]
    fn item_rows_are_28_high_with_a_2_dip_gap() {
        assert_eq!(item_pitch(28.0), 30.0);
        assert_eq!(items_height(0, 28.0), 0.0);
        assert_eq!(items_height(1, 28.0), 28.0);
        assert_eq!(items_height(3, 28.0), 88.0);
        let rows = RectF {
            x: 10.0,
            y: 50.0,
            w: 200.0,
            h: 200.0,
        };
        assert_eq!(
            item_row_rect(rows, 0, 0.0, 28.0),
            RectF {
                x: 10.0,
                y: 50.0,
                w: 200.0,
                h: 28.0,
            }
        );
        assert_eq!(item_row_rect(rows, 1, 0.0, 28.0).y, 80.0);
        assert_eq!(item_row_rect(rows, 1, 12.0, 28.0).y, 68.0);
    }

    fn tip_item(kind: Kind) -> Favorite {
        let mut item = Favorite::new_in("folder", kind);
        item.name = "Report".into();
        item
    }

    #[test]
    fn a_tooltip_lists_only_what_the_item_has() {
        let mut item = tip_item(Kind::File);
        item.full_path = "C:\\Work\\report.xlsx".into();
        item.folder_name = "Work".into();
        item.args = "/read-only".into();
        item.memo = "first line\nsecond line".into();
        let tip = item_tooltip(&item);
        assert_eq!(tip.title, "Report");
        assert_eq!(
            tip.lines,
            vec![
                format!(
                    "{}: {}",
                    i18n::text(key::FAV_KIND),
                    i18n::text(key::FAV_KIND_FILE)
                ),
                format!("{}: C:\\Work\\report.xlsx", i18n::text(key::FAV_PATH)),
                format!("{}: Work", i18n::text(key::FAV_FOLDER)),
                format!("{}: /read-only", i18n::text(key::FAV_ARGS)),
                format!("{}: first line second line", i18n::text(key::FAV_MEMO)),
            ]
        );

        let bare = item_tooltip(&tip_item(Kind::Dir));
        assert_eq!(
            bare.lines,
            vec![
                format!(
                    "{}: {}",
                    i18n::text(key::FAV_KIND),
                    i18n::text(key::FAV_KIND_DIR)
                ),
                i18n::text(key::FAV_MISSING).to_string(),
            ]
        );
    }

    #[test]
    fn the_launch_confirmation_card_stays_inside_the_island() {
        for area in [
            RectF { x: 0.0, y: 0.0, w: 1100.0, h: 640.0 },
            RectF { x: 12.0, y: 8.0, w: 520.0, h: 240.0 },
            RectF { x: 0.0, y: 0.0, w: 300.0, h: 200.0 },
        ] {
            let card = launch_modal_rect(area);
            assert!(card.x >= area.x && card.y >= area.y, "{card:?} in {area:?}");
            assert!(card.x + card.w <= area.x + area.w, "{card:?} in {area:?}");
            assert!(card.y + card.h <= area.y + area.h, "{card:?} in {area:?}");
            assert!(card.w > 0.0 && card.h > 0.0);
        }
        let big = launch_modal_rect(RectF { x: 0.0, y: 0.0, w: 1100.0, h: 640.0 });
        assert_eq!((big.w, big.h), (560.0, 320.0));
    }

    #[test]
    fn a_tooltip_labels_urls_and_remote_desktops_in_their_own_terms() {
        let mut url = tip_item(Kind::Url);
        url.full_path = "https://example.com/".into();
        let tip = item_tooltip(&url);
        assert_eq!(
            tip.lines[1],
            format!("{}: https://example.com/", i18n::text(key::FAV_KIND_URL))
        );

        let mut rdp = tip_item(Kind::RemoteDesktop);
        rdp.full_path = "server.example.com".into();
        let tip = item_tooltip(&rdp);
        assert_eq!(
            tip.lines[1],
            format!("{}: server.example.com", i18n::text(key::FAV_RDP_SERVER))
        );
    }
}
