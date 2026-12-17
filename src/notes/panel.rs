//! Memo tab: the vault's groups and memos on the left, the open memo's
//! Markdown editor (or preview) on the right.

use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::mpsc::{Receiver, TryRecvError, channel};
use std::time::{Duration, Instant};

use windows::Win32::Foundation::HWND;
use windows::Win32::Storage::FileSystem::GetDriveTypeW;
use windows::Win32::System::Com::{
    CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED, CoCreateInstance, CoInitializeEx, CoTaskMemFree,
};
use windows::Win32::UI::Input::KeyboardAndMouse::{GetDoubleClickTime, VIRTUAL_KEY, VK_ESCAPE};
use windows::Win32::UI::Shell::{
    FOS_FORCEFILESYSTEM, FOS_PICKFOLDERS, FileOpenDialog, IFileOpenDialog, SIGDN_FILESYSPATH,
};
use windows::Win32::UI::WindowsAndMessaging::{
    GetMessageTime, GetSystemMetrics, IDYES, MB_DEFBUTTON2, MB_ICONQUESTION,
    MB_SETFOREGROUND, MB_YESNO, MessageBoxW, SM_CXDOUBLECLK, SM_CYDOUBLECLK,
};
use windows::core::{HSTRING, PCWSTR};

use super::markdown::{self, Block};
use super::settings::MemoSettings;
use super::share::{self, FileStamp, MemoLock};
use super::vault::{self, MemoNode, SearchHit};
use super::watch::Watcher;
use super::workfolder::{self, AddWorkFolderError, WorkFolder};
use crate::i18n::{self, key};
use crate::layout::RectF;
use crate::log;
use crate::panels::{Ctx, Panel, PanelId};
use crate::ui::field::{Field, Keyboard};
use crate::ui::hit::{Action, HitRegion};
use crate::ui::painter::{
    Align, Painter, TextStyle, draw_icon_label_button, draw_label_button, label_button_width_for,
    tab_chip_width_for,
};
use crate::ui::tooltip::{IconTips, MeasuredTooltip, measure_label};
use crate::ui::textbox::TextBox;
use crate::ui::reorder;

const GAP: f32 = 10.0;
const SEARCH_H: f32 = 30.0;
const ROW_H: f32 = 27.0;
const SEARCH_ROW_H: f32 = 38.0;
const ROW_GAP: f32 = 2.0;
const PAD: f32 = 12.0;
const FOOT_H: f32 = 22.0;
const WHEEL_STEP: f32 = 54.0;
const SCOPE_H: f32 = 26.0;
const SEARCH_DEBOUNCE: Duration = Duration::from_millis(180);
const MIN_TREE_W: f32 = 132.0;
/// How often the shared Work folder is polled for other editors.
const SHARED_POLL: Duration = Duration::from_secs(45);
/// A watcher event this soon after our own save is that save echoing
/// back (the watcher debounces 350 ms); the tree is not re-read for
/// it. A deferred scan still runs later, so an external change that
/// happened to land in the same moment is picked up then.
const OWN_SAVE_ECHO: Duration = Duration::from_millis(1500);
const DEFERRED_SCAN_AFTER: Duration = Duration::from_secs(10);

/// The redraw tick while a save is pending: sleep until it is due
/// instead of redrawing the whole island every 100 ms. No tick when
/// nothing will retry (a failed save with no edit time).
fn save_tick_ms(dirty: bool, edited_elapsed_ms: Option<u64>, save_delay_ms: u32) -> Option<u32> {
    if !dirty {
        return None;
    }
    let elapsed = edited_elapsed_ms?;
    Some(
        u64::from(save_delay_ms)
            .saturating_sub(elapsed)
            .clamp(1, u64::from(u32::MAX)) as u32,
    )
}

/// Milliseconds until a periodic job is due, for the background tick.
fn due_in_ms(period: Duration, elapsed: Duration) -> u32 {
    period
        .saturating_sub(elapsed)
        .as_millis()
        .clamp(50, u128::from(u32::MAX)) as u32
}

const GLYPH_NEW: char = '\u{E710}';
const GLYPH_SEARCH: char = '\u{E721}';
const GLYPH_CLEAR: char = '\u{E894}';
const GLYPH_FOLDER: char = '\u{E8B7}';
const GLYPH_FILE: char = '\u{E7C3}';
const GLYPH_CHEVRON_DOWN: char = '\u{E70D}';
const GLYPH_CHEVRON_RIGHT: char = '\u{E76C}';
const GLYPH_PREVIEW: char = '\u{E890}';
const GLYPH_EDIT: char = '\u{E70F}';

const DANGER: crate::config::Rgba = crate::config::Rgba(0xFF, 0x6B, 0x62, 0xFF);
const DANGER_ON_LIGHT: crate::config::Rgba = crate::config::Rgba(0xB3, 0x26, 0x1E, 0xFF);

fn danger_color(theme: &crate::config::Theme) -> crate::config::Rgba {
    if theme.is_light() { DANGER_ON_LIGHT } else { DANGER }
}

/// Actions the memo tree and its prompts can perform.
#[derive(Clone, Debug, PartialEq)]
pub enum NoteAction {
    FocusSearch,
    ClearSearch,
    ToggleGroup(String),
    OpenMemo(String),
    NewMemoAt(String),
    NewGroupAt(String),
    StartRename(String),
    DeletePath(String),
    DuplicateMemo(String),
    MoveToGroup(String),
    FocusEditor,
    TogglePreview,
    FocusPrompt,
    PromptOk,
    PromptCancel,
    FontSmaller,
    FontLarger,
    SaveNow,
    /// Choose the personal vault or the team's shared Work folder.
    SetTeamScope(bool),
    /// Choose one of the Work folders.
    SelectWorkFolder(usize),
    /// Reorder the Work folder tabs.
    MoveWorkFolder { from: usize, delta: i32 },
    /// Pick a Work folder that did not fit on the tab bar.
    WorkFolderMenu,
    /// Add a Work folder (local or shared) to the list.
    AddWorkFolder,
    /// Show a memo or folder in Explorer.
    OpenExplorer(String),
    /// Make a Todo / Calendar event from a memo.
    SendToTodo(String),
    SendToCalendar(String),
    /// A modal prompt is open; clicks outside its controls stop here.
    Block,
}

pub type MemoAction = NoteAction;

/// The same panel under the name used by the reworked memo UI.
pub type MemoPanel = NotesPanel;

#[derive(Clone, Debug)]
enum PromptKind {
    NewMemo { parent: String },
    NewGroup { parent: String },
    Rename { path: String, is_folder: bool },
}

struct Prompt {
    kind: PromptKind,
    field: Field,
    field_rect: RectF,
    ok_rect: RectF,
    cancel_rect: RectF,
}

#[derive(Clone, Debug)]
struct GroupDrop {
    from: usize,
    to: usize,
    line_y: f32,
    title: String,
    depth: usize,
    count: usize,
    parent: String,
}

#[derive(Clone, Debug)]
struct TreeDrag {
    path: String,
    is_folder: bool,
    start: (f32, f32),
    dragging: bool,
    /// The group a drop would move into; empty is the vault root.
    over: Option<String>,
    x: f32,
    y: f32,
    grab_y: f32,
    grab_x: f32,
    /// 兄弟グループ行の上では、ドロップで並べ替える。
    reorder: Option<GroupDrop>,
}

#[derive(Clone, Debug)]
enum Row {
    Group {
        path: String,
        title: String,
        depth: usize,
        count: usize,
        expanded: bool,
    },
    Memo {
        path: String,
        title: String,
        depth: usize,
    },
    Search {
        path: String,
        title: String,
        detail: String,
    },
    Message(String),
}

impl Row {
    fn height(&self) -> f32 {
        match self {
            Row::Search { .. } => SEARCH_ROW_H,
            _ => ROW_H,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum NoteTip {
    AddWorkFolder,
    More,
    ClearSearch,
    NewMemo,
    NewGroup,
}

fn note_tip_key(tip: NoteTip) -> &'static str {
    match tip {
        NoteTip::AddWorkFolder => key::MEMO_WORK_FOLDER_ADD,
        NoteTip::More => key::TIP_MORE,
        NoteTip::ClearSearch => key::TIP_CLEAR_SEARCH,
        NoteTip::NewMemo => key::MEMO_NEW_MEMO,
        NoteTip::NewGroup => key::MEMO_NEW_GROUP,
    }
}

/// The memo panel. Kept under its old name so existing config and callers
/// keep working; `MemoPanel` is the preferred name.
pub struct NotesPanel {
    settings: MemoSettings,
    vault_root: PathBuf,
    team_enabled: bool,
    team_display_name: String,
    team_vault_root: Option<PathBuf>,
    work_folders: Vec<WorkFolder>,
    work_index: usize,
    work_read_only: bool,
    work_status: String,
    lock: Option<MemoLock>,
    lock_blocked: bool,
    lock_message: String,
    loaded_stamp: Option<FileStamp>,
    /// The open shared memo changed elsewhere while editing here.
    external_update: bool,
    status_note: Option<String>,
    last_shared_refresh: Instant,
    last_edit_input: Option<Instant>,
    /// When this panel last wrote the open memo itself.
    own_save_at: Option<Instant>,
    /// A scan deferred past an own-save echo (see `OWN_SAVE_ECHO`).
    deferred_scan_at: Option<Instant>,
    /// Worker tree scans: the current request, whether one is running,
    /// and whether another was asked for while it ran.
    scan_generation: u64,
    scan_in_flight: bool,
    scan_again: bool,
    watcher: Option<Watcher>,
    tx: Option<crate::events::EventSender>,
    work_selections: HashMap<PathBuf, String>,
    scope_rect: RectF,
    scope_rects: Vec<(usize, RectF)>,
    tree_drag: Option<TreeDrag>,
    open: bool,
    nodes: Vec<MemoNode>,
    expanded: HashSet<String>,
    expanded_started: bool,
    selected: Option<String>,
    current_group: Option<String>,
    text: TextBox,
    saved_text: String,
    loaded: bool,
    dirty: bool,
    edited_at: Option<Instant>,
    saved_at: Option<Instant>,
    save_failed: bool,
    /// The open memo was not valid UTF-8, so an edit must not be written back.
    selected_lossy_utf8: bool,
    preview: bool,
    preview_blocks: Vec<Block>,
    preview_dirty: bool,
    preview_scroll: f32,
    preview_height: f32,
    /// Preview selection: the plain text, drawn segments for hit
    /// testing, and the (anchor, focus) byte offsets.
    preview_plain: String,
    preview_segments: Vec<markdown::PreviewSegment>,
    preview_sel: Option<(usize, usize)>,
    preview_pressed: bool,
    preview_keys: Keyboard,
    preview_last_click: Option<(i32, f32, f32)>,
    search: Field,
    search_dirty: bool,
    search_due: Option<Instant>,
    search_rx: Option<Receiver<Vec<SearchHit>>>,
    search_hits: Vec<SearchHit>,
    searching: bool,
    list: RectF,
    tree_rect: RectF,
    search_rect: RectF,
    clear_search_rect: RectF,
    editor_rect: RectF,
    body_rect: RectF,
    drawn_rows: Vec<(RectF, Row)>,
    scroll: f32,
    over_tree: bool,
    over_editor: bool,
    editor_pressed: bool,
    search_pressed: bool,
    prompt_pressed: bool,
    prompt: Option<Prompt>,
    menu_open: bool,
    /// The Work folder picker dialog is up; the island stays open.
    picking_work_folder: bool,
    tips: IconTips<NoteTip>,
}

impl Default for NotesPanel {
    fn default() -> Self {
        NotesPanel {
            settings: MemoSettings::default(),
            vault_root: PathBuf::new(),
            team_enabled: false,
            team_display_name: String::new(),
            team_vault_root: None,
            work_folders: Vec::new(),
            work_index: 0,
            work_read_only: false,
            work_status: String::new(),
            lock: None,
            lock_blocked: false,
            lock_message: String::new(),
            loaded_stamp: None,
            external_update: false,
            status_note: None,
            last_shared_refresh: Instant::now(),
            last_edit_input: None,
            own_save_at: None,
            deferred_scan_at: None,
            scan_generation: 0,
            scan_in_flight: false,
            scan_again: false,
            watcher: None,
            tx: None,
            work_selections: HashMap::new(),
            scope_rect: RectF::default(),
            scope_rects: Vec::new(),
            tree_drag: None,
            open: false,
            nodes: Vec::new(),
            expanded: HashSet::new(),
            expanded_started: false,
            selected: None,
            current_group: None,
            text: TextBox::default(),
            saved_text: String::new(),
            loaded: false,
            dirty: false,
            edited_at: None,
            saved_at: None,
            save_failed: false,
            selected_lossy_utf8: false,
            preview: false,
            preview_blocks: Vec::new(),
            preview_dirty: false,
            preview_scroll: 0.0,
            preview_height: 0.0,
            preview_plain: String::new(),
            preview_segments: Vec::new(),
            preview_sel: None,
            preview_pressed: false,
            preview_keys: Keyboard::default(),
            preview_last_click: None,
            search: Field::default(),
            search_dirty: false,
            search_due: None,
            search_rx: None,
            search_hits: Vec::new(),
            searching: false,
            list: RectF::default(),
            tree_rect: RectF::default(),
            search_rect: RectF::default(),
            clear_search_rect: RectF::default(),
            editor_rect: RectF::default(),
            body_rect: RectF::default(),
            drawn_rows: Vec::new(),
            scroll: 0.0,
            over_tree: false,
            over_editor: false,
            editor_pressed: false,
            search_pressed: false,
            prompt_pressed: false,
            prompt: None,
            menu_open: false,
            picking_work_folder: false,
            tips: IconTips::default(),
        }
    }
}

impl NotesPanel {
    pub fn new() -> Self {
        Self::default()
    }

    /// Saves the settings; false (with the failure shown) when the file
    /// could not be written, e.g. it could not be read at load.
    fn save_settings(&mut self) -> bool {
        match self.settings.save() {
            Ok(()) => true,
            Err(e) => {
                log::debug(&format!("saving MemoSetting.yaml failed: {e}"));
                self.status_note = Some(i18n::text(key::MEMO_SAVE_FAILED).to_string());
                false
            }
        }
    }

    fn expanded_setting_key(&self) -> String {
        self.vault_root.to_string_lossy().to_string()
    }

    /// Copies the open groups into the settings, sorted so the file stays
    /// stable. Returns whether the setting changed.
    fn sync_expanded_setting(&mut self) -> bool {
        if self.vault_root.as_os_str().is_empty() {
            return false;
        }
        let key = self.expanded_setting_key();
        let mut paths: Vec<String> = self.expanded.iter().cloned().collect();
        paths.sort();
        if self.settings.memo_expanded_groups_by_work_folder.get(&key) == Some(&paths) {
            return false;
        }
        self.settings
            .memo_expanded_groups_by_work_folder
            .insert(key, paths);
        true
    }

    fn save_expanded_setting(&mut self) {
        if self.sync_expanded_setting() {
            self.save_settings();
        }
    }

    fn ensure_loaded(&mut self) {
        if self.loaded {
            return;
        }
        self.settings = MemoSettings::load_default();
        let data = crate::config::data_dir();
        if let Err(e) = super::migration::migrate(&mut self.settings, &data, &MemoSettings::file_path()) {
            log::debug(&format!("migrating the first generation's memos failed: {e}"));
        }
        self.work_folders = workfolder::build(&self.settings, &data, None);
        self.work_index = self.initial_work_index();
        self.use_scope_root();
        self.loaded = true;
    }

    fn initial_work_index(&self) -> usize {
        let stored = &self.settings.selected_work_folder_path;
        if stored.trim().is_empty() {
            return 0;
        }
        let wanted = workfolder::resolve_path_from(&crate::config::data_dir(), stored);
        self.work_folders
            .iter()
            .position(|folder| workfolder::same_work_path(&folder.path, &wanted))
            .unwrap_or(0)
    }

    fn current_folder(&self) -> Option<&WorkFolder> {
        self.work_folders.get(self.work_index)
    }

    fn is_team(&self) -> bool {
        self.current_folder().is_some_and(WorkFolder::is_team)
    }

    fn is_shared(&self) -> bool {
        self.current_folder().is_some_and(WorkFolder::is_shared)
    }

    fn is_primary_work_folder(&self) -> bool {
        self.current_folder().is_some_and(|folder| folder.primary)
    }

    fn can_write_folder(&self) -> bool {
        !self.work_read_only && self.current_folder().is_some_and(|folder| folder.connected)
    }

    fn can_edit_memo(&self) -> bool {
        self.can_write_folder() && !self.lock_blocked && !self.selected_lossy_utf8
    }

    fn rebuild_work_folders(&mut self) {
        let current = self.current_folder().map(|folder| folder.path.clone());
        let team = if self.team_enabled {
            self.team_vault_root
                .clone()
                .map(|path| (path, String::new()))
        } else {
            None
        };
        self.work_folders =
            workfolder::build(&self.settings, &crate::config::data_dir(), team);
        let wanted = current.or_else(|| {
            let stored = &self.settings.selected_work_folder_path;
            (!stored.trim().is_empty()).then(|| {
                workfolder::resolve_path_from(&crate::config::data_dir(), stored)
            })
        });
        self.work_index = wanted
            .and_then(|wanted| {
                self.work_folders
                    .iter()
                    .position(|folder| workfolder::same_work_path(&folder.path, &wanted))
            })
            .unwrap_or(0);
    }

    /// Resolves the team work folder only while team mode is enabled.
    fn configure_team(&mut self, cfg: &crate::config::Config) -> bool {
        let enabled = cfg.team.enabled;
        let root = if enabled {
            crate::team::active_root(&cfg.team).map(|root| crate::team::memo_vault(&root))
        } else {
            None
        };
        let changed = self.team_enabled != enabled || self.team_vault_root != root;
        self.team_enabled = enabled;
        self.team_display_name = crate::team_sync::display_name(&cfg.team.display_name);
        self.team_vault_root = root;
        if !self.loaded {
            return changed;
        }
        // Save while the old Work folder is still selected.
        self.flush_save();
        if self.dirty {
            return changed;
        }
        let old_path = self.current_folder().map(|folder| folder.path.clone());
        let old_index = self.work_index;
        self.rebuild_work_folders();
        let new_path = self.current_folder().map(|folder| folder.path.clone());
        if new_path != old_path || self.work_index != old_index {
            self.use_scope_root();
        }
        self.sync_watcher();
        changed
    }

    fn use_scope_root(&mut self) {
        if self.dirty {
            return;
        }
        self.invalidate_scan();
        self.release_lock();
        if !self.vault_root.as_os_str().is_empty()
            && let Some(selected) = self.selected.clone()
        {
            self.work_selections
                .insert(self.vault_root.clone(), selected);
        }
        let Some(folder) = self.current_folder().cloned() else {
            return;
        };
        self.vault_root = folder.path.clone();
        self.work_read_only = false;
        self.work_status.clear();
        self.prepare_work_folder();
        self.expanded.clear();
        let expanded_key = self.expanded_setting_key();
        match self
            .settings
            .memo_expanded_groups_by_work_folder
            .get(&expanded_key)
        {
            Some(paths) => {
                self.expanded.extend(paths.iter().cloned());
                // A saved list, even an empty one, is the user's choice.
                self.expanded_started = true;
            }
            None => self.expanded_started = false,
        }
        self.selected = None;
        self.current_group = None;
        self.text.set("");
        self.saved_text.clear();
        self.dirty = false;
        self.save_failed = false;
        self.selected_lossy_utf8 = false;
        self.lock_blocked = false;
        self.lock_message.clear();
        self.loaded_stamp = None;
        self.status_note = None;
        self.search.text.clear();
        self.search_hits.clear();
        self.searching = false;
        self.search_dirty = false;
        self.search_due = None;
        self.reload_tree();
        let remembered = self
            .work_selections
            .get(&self.vault_root)
            .cloned()
            .or_else(|| {
                (folder.primary && !self.settings.selected_memo_relative_path.is_empty())
                    .then(|| self.settings.selected_memo_relative_path.clone())
            });
        let wanted = remembered
            .and_then(|path| self.canonical_memo_path(&path))
            .or_else(|| self.first_memo());
        if let Some(wanted) = wanted {
            self.load_selected_without_expanding(wanted);
        }
        self.preview_dirty = true;
        self.last_shared_refresh = Instant::now();
        self.sync_watcher();
    }

    fn prepare_work_folder(&mut self) {
        self.work_read_only = false;
        self.work_status.clear();
        let Some(folder) = self.current_folder().cloned() else {
            self.work_read_only = true;
            return;
        };
        if folder.is_shared() {
            if !folder.path.is_dir() {
                self.work_read_only = true;
                self.work_status = i18n::text(key::MEMO_DISCONNECTED).to_string();
                return;
            }
            if let Err(e) = share::ensure_shared_dirs(&folder.path) {
                log::debug(&format!("shared memo folder is read-only: {e}"));
                self.work_read_only = true;
                self.work_status = i18n::text(key::MEMO_READ_ONLY).to_string();
            }
        } else if let Err(e) = vault::ensure_vault(&folder.path) {
            log::debug(&format!("making the memo vault failed: {e}"));
            self.work_read_only = true;
            self.work_status = i18n::text(key::MEMO_READ_ONLY).to_string();
        }
        if let Some(folder) = self.work_folders.get_mut(self.work_index) {
            folder.connected = folder.path.is_dir();
        }
    }

    fn sync_watcher(&mut self) {
        if !self.open || self.is_shared() {
            self.watcher = None;
            return;
        }
        if self
            .watcher
            .as_ref()
            .is_some_and(|watcher| watcher.root() == self.vault_root)
        {
            return;
        }
        self.watcher = self
            .tx
            .clone()
            .and_then(|tx| Watcher::start(self.vault_root.clone(), tx));
    }

    fn release_lock(&mut self) {
        if let Some(lock) = self.lock.take() {
            lock.release();
        }
    }

    fn reload_tree(&mut self) {
        let scanned = if self.is_shared() {
            vault::scan_existing(&self.vault_root)
        } else {
            vault::scan_vault(&self.vault_root)
        };
        self.apply_scanned(scanned.ok());
    }

    /// Takes in a scanned tree (`None` when the scan failed), from
    /// `reload_tree` or from a worker scan. Returns whether anything
    /// the user sees changed, so an unchanged external scan redraws
    /// nothing.
    fn apply_scanned(&mut self, scanned: Option<Vec<MemoNode>>) -> bool {
        let scanned_ok = scanned.is_some();
        let mut changed;
        match scanned {
            Some(mut nodes) => {
                apply_group_order(&mut nodes, &self.settings.memo_group_order);
                changed = nodes != self.nodes;
                if changed {
                    self.nodes = nodes;
                }
            }
            None => {
                // A failed scan (unreachable share) keeps the last
                // tree, selection and lock; only a successful scan
                // may say the vault is empty.
                log::debug("reading the memo vault failed");
                return false;
            }
        }
        if scanned_ok {
            // A failed scan (or a briefly unreachable share) must not wipe
            // the saved open groups.
            let groups: HashSet<String> = self.all_group_paths().into_iter().collect();
            let expanded_before = self.expanded.len();
            self.expanded.retain(|path| groups.contains(path));
            if self.expanded.len() != expanded_before {
                self.save_expanded_setting();
            }
        }
        if !self.expanded_started {
            for node in &self.nodes {
                if node.is_folder {
                    self.expanded.insert(node.relative_path.clone());
                }
            }
            self.expanded_started = true;
        }
        if let Some(selected) = self.selected.clone() {
            if let Some(found) = self.canonical_memo_path(&selected) {
                self.selected = Some(found.clone());
            } else {
                // Keep an unsaved editor when a scan fails or a share is
                // briefly unreachable; the next refresh can recover it.
                if self.dirty {
                    return changed;
                }
                changed = true;
                self.selected = None;
                self.current_group = None;
                self.text.set("");
                self.saved_text.clear();
                self.dirty = false;
                self.selected_lossy_utf8 = false;
                self.loaded_stamp = None;
                self.release_lock();
                self.lock_blocked = false;
                if self.is_primary_work_folder() {
                    self.settings.set_selected_memo_relative_path("");
                }
            }
        }
        if changed && !self.search.text.trim().is_empty() {
            self.search_hits.clear();
            self.searching = true;
            self.search_dirty = true;
            self.search_due = Some(Instant::now() + SEARCH_DEBOUNCE);
        }
        changed
    }

    /// Drops any worker scan still running (scope change, close): its
    /// answer no longer describes what is on screen.
    fn invalidate_scan(&mut self) {
        self.scan_generation += 1;
        self.scan_in_flight = false;
        self.scan_again = false;
        self.deferred_scan_at = None;
    }

    fn load_selected(&mut self, path: String) {
        self.load_selected_with_lock(path, true, true);
    }

    fn load_selected_without_expanding(&mut self, path: String) {
        self.load_selected_with_lock(path, true, false);
    }

    fn load_selected_with_lock(&mut self, path: String, manage_lock: bool, expand: bool) {
        if manage_lock {
            self.release_lock();
            self.lock_blocked = false;
            self.lock_message.clear();
        }
        self.selected = Some(path.clone());
        self.work_selections
            .insert(self.vault_root.clone(), path.clone());
        self.current_group = parent_of(&path);
        let (body, lossy) = match vault::read_memo_checked(&self.vault_root, &path) {
            Ok(read) => read,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => (String::new(), false),
            // Unreadable is not empty: read-only, so a later edit
            // cannot overwrite the shared memo unchecked.
            Err(_) => (String::new(), true),
        };
        self.selected_lossy_utf8 = lossy;
        self.saved_text = body.clone();
        self.text.set(&body);
        self.dirty = false;
        self.external_update = false;
        self.edited_at = None;
        self.save_failed = false;
        self.saved_at = None;
        self.status_note = if lossy {
            Some(i18n::text(key::MEMO_READ_ONLY).to_string())
        } else {
            None
        };
        self.loaded_stamp = share::file_stamp(
            &vault::resolve_path(&self.vault_root, &path).unwrap_or_default(),
        );
        self.preview_dirty = true;
        self.preview_scroll = 0.0;
        if expand {
            self.expand_ancestors(&path);
        }
        if manage_lock && self.is_shared() {
            self.acquire_lock();
        }
    }

    fn acquire_lock(&mut self) {
        if !self.is_shared() {
            return;
        }
        let Some(path) = self.selected.clone() else {
            return;
        };
        if self.work_read_only || self.selected_lossy_utf8 {
            self.lock_blocked = true;
            self.lock_message = i18n::text(key::MEMO_READ_ONLY).to_string();
            return;
        }
        match MemoLock::acquire_named(&self.vault_root, &path, &self.team_display_name) {
            Ok(lock) => {
                self.lock = Some(lock);
                self.lock_blocked = false;
                self.lock_message.clear();
            }
            Err(owner) => {
                let name = share::owner_name(&owner);
                self.lock_blocked = true;
                self.lock_message = if name.is_empty() {
                    i18n::text(key::MEMO_LOCKED).to_string()
                } else {
                    format!("{}: {name}", i18n::text(key::MEMO_LOCKED))
                };
                self.text.keys.release();
            }
        }
    }

    fn ensure_lock(&mut self) -> bool {
        if !self.is_shared() {
            return true;
        }
        // The file merely existing is not enough: after a long sleep it may
        // name another editor who took the stale lock over. Only a lock
        // still owned by this machine and process counts as held; dropping
        // ours here must not delete their file, so no release().
        if self.lock.as_ref().is_some_and(|lock| lock.is_ours()) {
            return true;
        }
        self.lock = None;
        self.acquire_lock();
        self.lock.is_some()
    }

    fn open_memo(&mut self, path: String, focus: bool, ctx: &mut Ctx) {
        self.flush_save();
        if self.dirty {
            return;
        }
        self.load_selected(path.clone());
        let expanded_changed = self.sync_expanded_setting();
        if self.is_primary_work_folder() {
            self.settings.set_selected_memo_relative_path(&path);
        }
        if self.is_primary_work_folder() || expanded_changed {
            self.save_settings();
        }
        if focus {
            self.focus_editor(ctx.hwnd);
        }
    }

    fn first_memo(&self) -> Option<String> {
        fn walk(nodes: &[MemoNode]) -> Option<String> {
            for node in nodes {
                if node.is_folder {
                    if let Some(found) = walk(&node.children) {
                        return Some(found);
                    }
                } else {
                    return Some(node.relative_path.clone());
                }
            }
            None
        }
        walk(&self.nodes)
    }

    fn find_node<'a>(nodes: &'a [MemoNode], path: &str) -> Option<&'a MemoNode> {
        for node in nodes {
            if node.relative_path == path {
                return Some(node);
            }
            if let Some(found) = Self::find_node(&node.children, path) {
                return Some(found);
            }
        }
        None
    }

    fn canonical_memo_path(&self, path: &str) -> Option<String> {
        let wanted = vault::normalize_relative_path(path)?.to_lowercase();
        if wanted.is_empty() {
            return None;
        }
        fn walk(nodes: &[MemoNode], wanted: &str) -> Option<String> {
            for node in nodes {
                if node.is_folder {
                    if let Some(found) = walk(&node.children, wanted) {
                        return Some(found);
                    }
                } else if node.relative_path.to_lowercase() == wanted {
                    return Some(node.relative_path.clone());
                }
            }
            None
        }
        walk(&self.nodes, &wanted)
    }

    fn memo_exists(&self, path: &str) -> bool {
        self.canonical_memo_path(path).is_some()
    }

    fn group_exists(&self, path: &str) -> bool {
        Self::find_node(&self.nodes, path).is_some_and(|n| n.is_folder)
    }

    fn expand_ancestors(&mut self, path: &str) {
        let mut parts: Vec<&str> = path.split('/').collect();
        parts.pop();
        let mut at = String::new();
        for part in parts {
            if !at.is_empty() {
                at.push('/');
            }
            at.push_str(part);
            if self.group_exists(&at) {
                self.expanded.insert(at.clone());
            }
        }
    }

    fn all_group_paths(&self) -> Vec<String> {
        fn walk(nodes: &[MemoNode], out: &mut Vec<String>) {
            for node in nodes {
                if node.is_folder {
                    out.push(node.relative_path.clone());
                    walk(&node.children, out);
                }
            }
        }
        let mut out = Vec::new();
        walk(&self.nodes, &mut out);
        out
    }

    fn group_siblings(&self, parent: &str) -> Vec<MemoNode> {
        let children = if parent.is_empty() {
            Some(self.nodes.as_slice())
        } else {
            Self::find_node(&self.nodes, parent).map(|node| node.children.as_slice())
        };
        children
            .unwrap_or_default()
            .iter()
            .filter(|node| node.is_folder)
            .cloned()
            .collect()
    }

    /// 兄弟グループ行では上半分を「前へ」、下半分を「後ろへ」の
    /// 並べ替えとして扱う。行の中央に落としても並べ替えになる。
    fn group_reorder_at(&self, x: f32, y: f32, drag: &TreeDrag) -> Option<GroupDrop> {
        if !drag.is_folder || !self.tree_rect.contains(x, y) {
            return None;
        }
        let parent = parent_of(&drag.path).unwrap_or_default();
        let siblings = self.group_siblings(&parent);
        if siblings.len() < 2 {
            return None;
        }
        let from = siblings
            .iter()
            .position(|node| node.relative_path == drag.path)?;
        let (rect, row) = self
            .drawn_rows
            .iter()
            .find(|(rect, _)| rect.contains(x, y))?;
        let Row::Group {
            path,
            title,
            depth,
            count,
            ..
        } = row
        else {
            return None;
        };
        if path == &drag.path || parent_of(path).unwrap_or_default() != parent {
            return None;
        }
        let target = siblings
            .iter()
            .position(|node| &node.relative_path == path)?;
        let at = (y - rect.y) / rect.h;
        let (to, boundary) = if at < 0.5 {
            (
                if target > from { target - 1 } else { target },
                target,
            )
        } else {
            (
                if target > from { target } else { target + 1 },
                target + 1,
            )
        };
        if to >= siblings.len() {
            return None;
        }
        let row_for = |path: &str| {
            self.drawn_rows
                .iter()
                .find(|(_, row)| matches!(row, Row::Group { path: p, .. } if p == path))
                .map(|(rect, _)| *rect)
        };
        // 上半分は対象行の上端、下半分は次の兄弟行の上端に線を出す。
        // 次の兄弟が画面外なら、対象行の下端に出す。
        let line_y = if boundary == target {
            rect.y
        } else if let Some(next) = siblings.get(boundary)
            && let Some(next_rect) = row_for(&next.relative_path)
        {
            next_rect.y
        } else {
            rect.y + rect.h
        };
        Some(GroupDrop {
            from,
            to,
            line_y,
            title: title.clone(),
            depth: *depth,
            count: *count,
            parent,
        })
    }

    fn reorder_group(&mut self, drop: GroupDrop) {
        if !move_group_nodes(&mut self.nodes, &drop.parent, drop.from, drop.to) {
            return;
        }
        let order = self.all_group_paths();
        self.settings.set_memo_group_order(order);
        self.save_settings();
    }

    fn drop_target_at(&self, x: f32, y: f32) -> Option<String> {
        if !self.tree_rect.contains(x, y) {
            return None;
        }
        let Some((_, row)) = self
            .drawn_rows
            .iter()
            .find(|(rect, _)| rect.contains(x, y))
        else {
            return Some(String::new());
        };
        match row {
            Row::Group { path, .. } => Some(path.clone()),
            Row::Memo { path, .. } => Some(parent_of(path).unwrap_or_default()),
            Row::Search { .. } => None,
            Row::Message(_) => Some(String::new()),
        }
    }

    fn can_drop(&self, source: &str, is_folder: bool, target: &str) -> bool {
        if !self.can_write_folder() || !self.search.text.trim().is_empty() {
            return false;
        }
        let parent = parent_of(source).unwrap_or_default();
        if parent == target {
            return false;
        }
        if is_folder
            && (target == source
                || target
                    .strip_prefix(source)
                    .is_some_and(|rest| rest.starts_with('/')))
        {
            return false;
        }
        true
    }

    fn drag_target_at(&self, x: f32, y: f32) -> Option<String> {
        let drag = self.tree_drag.as_ref()?;
        let target = self.drop_target_at(x, y)?;
        self.can_drop(&drag.path, drag.is_folder, &target)
            .then_some(target)
    }

    fn flush_save(&mut self) {
        if !self.dirty {
            return;
        }
        let Some(path) = self.selected.clone() else {
            self.dirty = false;
            return;
        };
        if self.selected_lossy_utf8 {
            self.save_failed = true;
            self.status_note = Some(i18n::text(key::MEMO_READ_ONLY).to_string());
            self.edited_at = None;
            return;
        }
        if !self.can_write_folder() {
            self.save_failed = true;
            self.status_note = Some(
                if self.work_status.is_empty() {
                    i18n::text(key::MEMO_READ_ONLY).to_string()
                } else {
                    self.work_status.clone()
                },
            );
            self.edited_at = None;
            return;
        }
        if self.is_shared() {
            self.flush_shared_save(&path);
            return;
        }
        let exists = vault::resolve_path(&self.vault_root, &path).is_ok_and(|path| path.is_file());
        if !exists {
            self.dirty = false;
            self.save_failed = true;
            self.status_note = Some(i18n::text(key::MEMO_TARGET_MISSING).to_string());
            return;
        }
        match vault::write_memo(&self.vault_root, &path, self.text.text()) {
            Ok(()) => {
                self.saved_text = self.text.text().to_string();
                self.dirty = false;
                self.save_failed = false;
                self.status_note = None;
                self.saved_at = Some(Instant::now());
                self.own_save_at = Some(Instant::now());
                self.loaded_stamp = share::file_stamp(
                    &vault::resolve_path(&self.vault_root, &path).unwrap_or_default(),
                );
            }
            Err(e) => {
                log::debug(&format!("saving memo {path} failed: {e}"));
                self.save_failed = true;
                self.edited_at = Some(Instant::now());
            }
        }
    }

    fn flush_shared_save(&mut self, path: &str) {
        if self.selected_lossy_utf8 {
            self.save_failed = true;
            self.status_note = Some(i18n::text(key::MEMO_READ_ONLY).to_string());
            self.edited_at = None;
            return;
        }
        if !self.ensure_lock() {
            self.save_failed = true;
            self.status_note = Some(if self.lock_message.is_empty() {
                i18n::text(key::MEMO_LOCKED).to_string()
            } else {
                self.lock_message.clone()
            });
            // The other editor may close it; try again with the next save.
            self.edited_at = Some(Instant::now());
            return;
        }
        let text = self.text.text().to_string();
        let machine = share::machine_name();
        match share::save_shared(
            &self.vault_root,
            path,
            &text,
            self.loaded_stamp.as_ref(),
            &machine,
            chrono::Local::now(),
        ) {
            Ok(share::SharedSave::Saved) => {
                self.saved_text = text;
                self.external_update = false;
                self.dirty = false;
                self.save_failed = false;
                self.status_note = None;
                self.saved_at = Some(Instant::now());
                self.own_save_at = Some(Instant::now());
                self.loaded_stamp = share::file_stamp(
                    &vault::resolve_path(&self.vault_root, path).unwrap_or_default(),
                );
                if self.lock.as_mut().is_some_and(|lock| !lock.refresh()) {
                    self.lock = None;
                    self.lock_blocked = true;
                    self.lock_message = i18n::text(key::MEMO_LOCKED).to_string();
                }
            }
            Ok(share::SharedSave::Conflict(conflict)) => {
                let name = conflict
                    .file_name()
                    .map(|name| name.to_string_lossy().to_string())
                    .unwrap_or_default();
                let relative = vault::relative_path(&self.vault_root, &conflict)
                    .unwrap_or_else(|_| name.clone());
                self.reload_tree();
                self.load_selected_without_expanding(relative);
                self.dirty = false;
                self.save_failed = false;
                self.status_note = Some(format!(
                    "{}: {name}",
                    i18n::text(key::MEMO_CONFLICT_SAVED)
                ));
            }
            Ok(share::SharedSave::Missing) => {
                self.save_failed = true;
                self.status_note = Some(i18n::text(key::MEMO_TARGET_MISSING).to_string());
                self.edited_at = None;
            }
            Err(e) => {
                log::debug(&format!("saving shared memo {path} failed: {e}"));
                self.save_failed = true;
                self.edited_at = Some(Instant::now());
            }
        }
    }

    fn save_if_due(&mut self) {
        if !self.dirty {
            return;
        }
        let due = self.edited_at.is_some_and(|at| {
            at.elapsed() >= Duration::from_millis(self.settings.save_delay_ms as u64)
        });
        if due {
            self.flush_save();
        }
    }

    fn mark_edited(&mut self) {
        if self.text.text() != self.saved_text {
            self.dirty = true;
            self.edited_at = Some(Instant::now());
            self.last_edit_input = Some(Instant::now());
            self.save_failed = false;
            self.status_note = None;
            self.preview_dirty = true;
        } else {
            self.dirty = false;
        }
    }

    fn focus_search(&mut self, hwnd: HWND) {
        if self.search.has_keyboard() {
            return;
        }
        self.text.keys.release();
        if let Some(prompt) = &mut self.prompt {
            prompt.field.release();
        }
        self.search.release();
        self.search.focus(hwnd);
    }

    fn focus_editor(&mut self, hwnd: HWND) {
        // Even a read-only memo takes the keyboard so its text can be
        // selected and copied; editing keys are gated in on_char/on_key.
        if self.text.keys.has_keyboard() {
            return;
        }
        self.search.release();
        if let Some(prompt) = &mut self.prompt {
            prompt.field.release();
        }
        self.text.keys.release();
        self.text.keys.focus(hwnd);
    }

    fn focus_prompt(&mut self, hwnd: HWND) {
        self.search.release();
        self.text.keys.release();
        if let Some(prompt) = &mut self.prompt {
            if prompt.field.has_keyboard() {
                return;
            }
            prompt.field.release();
            prompt.field.focus(hwnd);
        }
    }

    fn open_prompt(&mut self, kind: PromptKind, hwnd: HWND) {
        if !self.can_write_folder() {
            self.status_note = Some(i18n::text(key::MEMO_READ_ONLY).to_string());
            return;
        }
        self.search.release();
        self.text.keys.release();
        let mut field = Field::default();
        match &kind {
            PromptKind::NewMemo { .. } => {
                field.text = i18n::text(key::MEMO_DEFAULT_NAME).to_string()
            }
            PromptKind::NewGroup { .. } => {
                field.text = i18n::text(key::MEMO_DEFAULT_GROUP).to_string()
            }
            PromptKind::Rename { path, .. } => {
                field.text = Self::find_node(&self.nodes, path)
                    .map(|n| n.title.clone())
                    .unwrap_or_default();
            }
        }
        field.focus(hwnd);
        self.prompt = Some(Prompt {
            kind,
            field,
            field_rect: RectF::default(),
            ok_rect: RectF::default(),
            cancel_rect: RectF::default(),
        });
    }

    fn commit_prompt(&mut self, hwnd: HWND) {
        if !self.can_write_folder() {
            if let Some(prompt) = &mut self.prompt {
                prompt.field.release();
            }
            self.prompt = None;
            self.status_note = Some(i18n::text(key::MEMO_READ_ONLY).to_string());
            return;
        }
        let Some(mut prompt) = self.prompt.take() else {
            return;
        };
        prompt.field.release();
        let name = prompt.field.text.trim().to_string();
        self.flush_save();
        if self.dirty {
            // The open memo could not be kept; don't move or replace it.
            self.save_failed = true;
            return;
        }
        let result = match &prompt.kind {
            PromptKind::NewMemo { parent } => {
                vault::create_memo(&self.vault_root, parent, &name).map(|path| (path, false))
            }
            PromptKind::NewGroup { parent } => {
                vault::create_group(&self.vault_root, parent, &name).map(|path| (path, true))
            }
            PromptKind::Rename { path, is_folder } => {
                vault::rename(&self.vault_root, path, &name).map(|new_path| (new_path, *is_folder))
            }
        };
        match result {
            Ok((new_path, is_folder)) => {
                let old_selected = self.selected.clone();
                if let PromptKind::Rename { path, .. } = &prompt.kind {
                    self.remap_after_rename(path, &new_path);
                }
                self.reload_tree();
                if is_folder {
                    self.expanded.insert(new_path.clone());
                    self.current_group = Some(new_path);
                    if self.selected != old_selected {
                        if let Some(selected) = self.selected.clone() {
                            self.load_selected(selected);
                        }
                    }
                } else {
                    self.load_selected(new_path.clone());
                    if self.is_primary_work_folder() {
                        self.settings.set_selected_memo_relative_path(&new_path);
                    }
                    self.focus_editor(hwnd);
                }
                let expanded_changed = self.sync_expanded_setting();
                if self.is_primary_work_folder() || expanded_changed {
                    self.save_settings();
                }
            }
            Err(e) => {
                log::debug(&format!("memo name change failed: {e}"));
                self.save_failed = true;
            }
        }
    }

    fn remap_after_rename(&mut self, old: &str, new: &str) {
        let mut expanded = HashSet::new();
        for path in self.expanded.drain() {
            expanded.insert(replace_prefix(&path, old, new));
        }
        self.expanded = expanded;
        let order = std::mem::take(&mut self.settings.memo_group_order);
        self.settings.memo_group_order = order
            .into_iter()
            .map(|path| replace_prefix(&path, old, new))
            .collect();
        if let Some(selected) = self.selected.clone() {
            let moved = replace_prefix(&selected, old, new);
            if moved != selected {
                self.selected = Some(moved.clone());
                if self.is_primary_work_folder() {
                    self.settings.set_selected_memo_relative_path(&moved);
                }
            }
        }
        if let Some(group) = self.current_group.clone() {
            self.current_group = Some(replace_prefix(&group, old, new));
        }
    }

    fn delete_path(&mut self, path: &str) {
        if !self.can_write_folder() {
            self.status_note = Some(i18n::text(key::MEMO_READ_ONLY).to_string());
            return;
        }
        self.flush_save();
        if self.dirty {
            return;
        }
        let is_folder = Self::find_node(&self.nodes, path).is_some_and(|n| n.is_folder);
        let result = if self.is_shared() {
            share::move_to_trash(&self.vault_root, path)
        } else {
            vault::move_to_trash(&self.vault_root, path)
        };
        if let Err(e) = result {
            log::debug(&format!("moving memo to trash failed: {e}"));
            self.save_failed = true;
            return;
        }
        if is_folder {
            self.expanded
                .retain(|p| p != path && !p.starts_with(&format!("{path}/")));
        }
        if is_folder {
            self.settings
                .memo_group_order
                .retain(|p| p != path && !p.starts_with(&format!("{path}/")));
        }
        let selected_inside = self
            .selected
            .as_deref()
            .is_some_and(|s| s == path || (is_folder && s.starts_with(&format!("{path}/"))));
        if selected_inside {
            self.selected = None;
            self.text.set("");
            self.saved_text.clear();
            self.dirty = false;
            self.selected_lossy_utf8 = false;
            self.loaded_stamp = None;
            self.release_lock();
            self.lock_blocked = false;
            self.lock_message.clear();
            if self.is_primary_work_folder() {
                self.settings.set_selected_memo_relative_path("");
            }
        }
        self.reload_tree();
        let expanded_changed = self.sync_expanded_setting();
        if self.is_primary_work_folder() || expanded_changed {
            self.save_settings();
        }
    }

    fn duplicate(&mut self, path: &str) {
        if !self.can_write_folder() {
            self.status_note = Some(i18n::text(key::MEMO_READ_ONLY).to_string());
            return;
        }
        self.flush_save();
        if self.dirty {
            return;
        }
        match vault::duplicate_memo(&self.vault_root, path) {
            Ok(new_path) => {
                self.reload_tree();
                self.load_selected(new_path.clone());
                let expanded_changed = self.sync_expanded_setting();
                if self.is_primary_work_folder() {
                    self.settings.set_selected_memo_relative_path(&new_path);
                }
                if self.is_primary_work_folder() || expanded_changed {
                    self.save_settings();
                }
            }
            Err(e) => {
                log::debug(&format!("duplicating memo failed: {e}"));
                self.save_failed = true;
            }
        }
    }

    fn move_to_group(&mut self, path: &str, target_group: &str) {
        if !self.can_write_folder() {
            self.status_note = Some(i18n::text(key::MEMO_READ_ONLY).to_string());
            return;
        }
        self.flush_save();
        if self.dirty {
            return;
        }
        match vault::move_to_group(&self.vault_root, path, target_group) {
            Ok(new_path) => {
                let old_selected = self.selected.clone();
                self.remap_after_rename(path, &new_path);
                self.expand_ancestors(&new_path);
                self.reload_tree();
                if self.selected != old_selected {
                    if let Some(selected) = self.selected.clone() {
                        self.load_selected(selected);
                    }
                }
                let expanded_changed = self.sync_expanded_setting();
                if self.is_primary_work_folder() || expanded_changed {
                    self.save_settings();
                }
            }
            Err(e) => {
                log::debug(&format!("moving memo failed: {e}"));
                self.save_failed = true;
            }
        }
    }

    fn select_work_folder(&mut self, index: usize) {
        if index >= self.work_folders.len() || index == self.work_index {
            return;
        }
        self.flush_save();
        if self.dirty {
            return;
        }
        self.work_index = index;
        let selected = self
            .current_folder()
            .map(|folder| folder.path.to_string_lossy().to_string());
        if let Some(path) = selected {
            self.settings.set_selected_work_folder_path(&path);
            self.save_settings();
        }
        self.use_scope_root();
    }

    fn move_work_folder(&mut self, from: usize, delta: i32) {
        if from >= self.work_folders.len() {
            return;
        }
        let to = from as i32 + delta;
        if to < 0 || to as usize >= self.work_folders.len() {
            return;
        }
        let to = to as usize;
        self.work_folders.swap(from, to);
        if self.work_index == from {
            self.work_index = to;
        } else if self.work_index == to {
            self.work_index = from;
        }
        self.settings
            .set_work_folder_order_paths(workfolder::order_paths(&self.work_folders));
        self.save_settings();
    }

    /// The + chip: choose local or shared, then pick the folder. The
    /// dialog runs on its own thread (like the favourites picker) and
    /// answers with `AppEvent::MemoWorkFolderPick`.
    fn add_work_folder_menu(&mut self, ctx: &Ctx) {
        if self.picking_work_folder {
            return;
        }
        self.flush_save();
        if self.dirty {
            self.status_note = Some(i18n::text(key::MEMO_SAVE_FAILED).to_string());
            return;
        }
        let entries = [
            (1, i18n::text(key::MEMO_WORK_FOLDER_ADD_LOCAL).to_string()),
            (2, i18n::text(key::MEMO_WORK_FOLDER_ADD_SHARED).to_string()),
        ];
        self.menu_open = true;
        let chosen = show_menu(ctx, &entries);
        self.menu_open = false;
        let shared = match chosen {
            Some(1) => false,
            Some(2) => true,
            _ => return,
        };
        let Some(tx) = self.tx.clone() else {
            return;
        };
        self.picking_work_folder = true;
        let hwnd = ctx.hwnd.0 as isize;
        let spawned = std::thread::Builder::new()
            .name("memo-work-folder-picker".into())
            .spawn(move || {
                let path = pick_work_folder(HWND(hwnd as *mut _));
                tx.send(crate::events::AppEvent::MemoWorkFolderPick { shared, path });
            });
        if let Err(e) = spawned {
            log::debug(&format!("memo work folder picker thread failed: {e}"));
            self.picking_work_folder = false;
        }
    }

    /// Registers a picked folder and switches to it (the original did).
    /// On any refusal nothing changes: not the settings, not the folder.
    fn add_work_folder(&mut self, shared: bool, picked: Option<String>) {
        self.picking_work_folder = false;
        let Some(picked) = picked else {
            return;
        };
        self.ensure_loaded();
        self.flush_save();
        if self.dirty {
            self.status_note = Some(i18n::text(key::MEMO_SAVE_FAILED).to_string());
            return;
        }
        let path = PathBuf::from(picked.trim());
        let network = workfolder::is_network_path(&path) || is_network_drive(&path);
        if let Err(error) = workfolder::validate_add(&self.work_folders, &path, shared, network) {
            self.status_note = Some(
                i18n::text(match error {
                    AddWorkFolderError::Duplicate => key::MEMO_WORK_FOLDER_DUPLICATE,
                    AddWorkFolderError::Missing => key::MEMO_WORK_FOLDER_MISSING,
                    AddWorkFolderError::NotReadable => key::MEMO_WORK_FOLDER_UNREADABLE,
                    AddWorkFolderError::NetworkAsLocal => {
                        key::MEMO_WORK_FOLDER_NETWORK_AS_LOCAL
                    }
                    AddWorkFolderError::LocalAsShared => key::MEMO_WORK_FOLDER_LOCAL_AS_SHARED,
                })
                .to_string(),
            );
            return;
        }
        workfolder::register_work_folder(
            &mut self.settings,
            &crate::config::data_dir(),
            &path,
            shared,
            &self.work_folders,
        );
        self.settings
            .set_selected_work_folder_path(&path.to_string_lossy());
        let saved = self.save_settings();
        self.rebuild_work_folders();
        if let Some(index) = self
            .work_folders
            .iter()
            .position(|folder| workfolder::same_work_path(&folder.path, &path))
        {
            self.work_index = index;
        }
        self.use_scope_root();
        self.status_note = Some(
            i18n::text(if saved {
                key::MEMO_WORK_FOLDER_ADDED
            } else {
                key::MEMO_SAVE_FAILED
            })
            .to_string(),
        );
    }

    /// Takes a folder out of the list after confirmation. The folder
    /// and its memos are never deleted; removing the shown folder
    /// switches to the next one (or the previous).
    fn remove_work_folder(&mut self, index: usize, hwnd: HWND) {
        let Some(folder) = self.work_folders.get(index).cloned() else {
            return;
        };
        if folder.primary {
            self.status_note =
                Some(i18n::text(key::MEMO_WORK_FOLDER_PRIMARY_KEEP).to_string());
            return;
        }
        if folder.is_team() {
            self.status_note = Some(i18n::text(key::MEMO_WORK_FOLDER_TEAM_KEEP).to_string());
            return;
        }
        let text = format!(
            "{}\n{}",
            i18n::text(key::MEMO_WORK_FOLDER_REMOVE_CONFIRM),
            folder.path.display()
        );
        if !confirm_remove(hwnd, &text) {
            return;
        }
        self.flush_save();
        if self.dirty {
            self.status_note = Some(i18n::text(key::MEMO_SAVE_FAILED).to_string());
            return;
        }
        let was_current = self
            .current_folder()
            .is_some_and(|current| workfolder::same_work_path(&current.path, &folder.path));
        let next = workfolder::next_after_removal(&self.work_folders, &folder.path);
        workfolder::unregister_work_folder(
            &mut self.settings,
            &crate::config::data_dir(),
            &folder.path,
        );
        if was_current {
            self.settings.set_selected_work_folder_path(
                next.as_deref()
                    .map(|path| path.to_string_lossy())
                    .as_deref()
                    .unwrap_or_default(),
            );
        }
        let saved = self.save_settings();
        self.rebuild_work_folders();
        if was_current {
            if let Some(next) = &next
                && let Some(index) = self
                    .work_folders
                    .iter()
                    .position(|folder| workfolder::same_work_path(&folder.path, next))
            {
                self.work_index = index;
            }
            self.use_scope_root();
        }
        self.status_note = Some(
            i18n::text(if saved {
                key::MEMO_WORK_FOLDER_REMOVED
            } else {
                key::MEMO_SAVE_FAILED
            })
            .to_string(),
        );
    }

    fn open_in_explorer(&mut self, relative: &str) {
        let Ok(path) = vault::resolve_path(&self.vault_root, relative) else {
            return;
        };
        if !path.exists() {
            self.status_note = Some(i18n::text(key::MEMO_TARGET_MISSING).to_string());
            return;
        }
        let mut command = std::process::Command::new("explorer.exe");
        if path.is_dir() {
            command.arg(&path);
        } else {
            command.arg(crate::shelf::explorer_select_arg(&path.to_string_lossy()));
        }
        if let Err(e) = command.spawn() {
            log::debug(&format!("opening Explorer for the memo failed: {e}"));
        }
    }

    fn transfer_payload(&mut self, path: &str) -> Option<(String, String)> {
        let node = Self::find_node(&self.nodes, path)?.clone();
        if node.is_folder {
            return None;
        }
        if self.selected.as_deref() == Some(path) {
            self.flush_save();
        }
        let title = if node.title.trim().is_empty() {
            i18n::text(key::MEMO_UNTITLED).to_string()
        } else {
            node.title.trim().to_string()
        };
        let body = if self.selected.as_deref() == Some(path) {
            self.text.text().to_string()
        } else {
            vault::read_memo(&self.vault_root, path).unwrap_or_default()
        };
        let shown_path = if path.is_empty() {
            self.vault_root.to_string_lossy().to_string()
        } else {
            path.to_string()
        };
        let mut memo = format!(
            "{}: {}",
            i18n::text(key::MEMO_TRANSFER_FROM),
            shown_path
        );
        let body = body.trim();
        if !body.is_empty() {
            let mut limited: String = body.chars().take(500).collect();
            if body.chars().count() > 500 {
                limited.push_str("...");
            }
            memo.push_str("\n\n");
            memo.push_str(&limited);
        }
        Some((title, memo))
    }

    fn send_to_todo(&mut self, path: &str, ctx: &mut Ctx) {
        let Some((title, _)) = self.transfer_payload(path) else {
            self.status_note = Some(i18n::text(key::MEMO_SEND_FAILED).to_string());
            return;
        };
        ctx.tx.send(crate::events::AppEvent::AddTodoFromMemo { title });
        self.status_note = Some(i18n::text(key::MEMO_SENT_TODO).to_string());
    }

    fn send_to_calendar(&mut self, path: &str, ctx: &mut Ctx) {
        let Some((title, memo)) = self.transfer_payload(path) else {
            self.status_note = Some(i18n::text(key::MEMO_SEND_FAILED).to_string());
            return;
        };
        ctx.tx
            .send(crate::events::AppEvent::AddCalendarFromMemo { title, memo });
        self.status_note = Some(i18n::text(key::MEMO_SENT_CALENDAR).to_string());
    }

    /// Re-reads the tree for an external change, on a worker thread:
    /// a slow or dropped share must not freeze the island while
    /// `read_dir` waits. The answer comes back as `MemoScanDone` and
    /// redraws only if something actually changed. Requests while a
    /// scan runs coalesce into one more scan after it.
    fn external_refresh(&mut self) {
        if self.scan_in_flight {
            self.scan_again = true;
            return;
        }
        let Some(tx) = self.tx.clone() else {
            // No event route (not open): scan here, as before.
            self.reload_tree();
            self.reload_selected_if_changed(None);
            return;
        };
        self.scan_generation += 1;
        let generation = self.scan_generation;
        self.scan_in_flight = true;
        let root = self.vault_root.clone();
        let shared = self.is_shared();
        let selected = self.selected.clone();
        let spawned = std::thread::Builder::new()
            .name("memo-scan".into())
            .spawn(move || {
                let nodes = if shared {
                    vault::scan_existing(&root)
                } else {
                    vault::scan_vault(&root)
                }
                .ok();
                let stamp = selected.as_deref().and_then(|path| {
                    share::file_stamp(
                        &vault::resolve_path(&root, path).unwrap_or_default(),
                    )
                });
                tx.send(crate::events::AppEvent::MemoScanDone {
                    root,
                    generation,
                    nodes,
                    stamp,
                });
            });
        if spawned.is_err() {
            self.scan_in_flight = false;
            self.reload_tree();
            self.reload_selected_if_changed(None);
        }
    }

    /// Reloads the open memo when its file changed under us. `stamp`
    /// is the worker's reading; `None` reads it here (local fallback).
    fn reload_selected_if_changed(&mut self, stamp: Option<FileStamp>) -> bool {
        let Some(path) = self.selected.clone() else {
            return false;
        };
        let Some(found) = self.canonical_memo_path(&path) else {
            return false;
        };
        let stamp = stamp.or_else(|| {
            share::file_stamp(
                &vault::resolve_path(&self.vault_root, &found).unwrap_or_default(),
            )
        });
        if self.dirty || self.text.keys.has_keyboard() {
            // Never reload over local edits; say the shared copy
            // moved on, like the other team packs. The save then
            // keeps both versions as a conflict file.
            if self.is_shared() && stamp != self.loaded_stamp && !self.external_update {
                self.external_update = true;
                self.status_note =
                    Some(i18n::text(key::TEAM_EXTERNAL_UPDATE_EDITING).to_string());
                return true;
            }
            return false;
        }
        if stamp != self.loaded_stamp {
            self.load_selected_with_lock(found, self.lock.is_none(), false);
            return true;
        }
        false
    }

    /// A worker scan answered. Returns whether to redraw.
    fn scan_done(
        &mut self,
        root: &std::path::Path,
        generation: u64,
        nodes: Option<Vec<MemoNode>>,
        stamp: Option<FileStamp>,
    ) -> bool {
        if generation != self.scan_generation
            || !super::workfolder::same_work_path(root, &self.vault_root)
        {
            return false;
        }
        self.scan_in_flight = false;
        let mut changed = self.apply_scanned(nodes);
        changed |= self.reload_selected_if_changed(stamp);
        if self.scan_again {
            self.scan_again = false;
            self.external_refresh();
        }
        changed
    }

    /// Polls the shared folder when due; the tree scan itself runs on
    /// the worker. Returns whether the status line changed.
    fn poll_shared_if_due(&mut self) -> bool {
        if !self.is_shared() || self.last_shared_refresh.elapsed() < SHARED_POLL {
            return false;
        }
        self.last_shared_refresh = Instant::now();
        let before = (self.work_read_only, self.work_status.clone());
        if self.lock.as_mut().is_some_and(|lock| !lock.refresh()) {
            // Taken over (or gone): stop claiming it. The file is not
            // deleted; acquire_lock below re-takes it if it is free, or
            // reports the new owner.
            self.lock = None;
            self.lock_blocked = true;
            self.lock_message = i18n::text(key::MEMO_LOCKED).to_string();
        }
        if self.work_read_only {
            self.prepare_work_folder();
        }
        let editing = self.dirty
            || self.text.keys.has_keyboard()
            || self.preview_keys.has_keyboard()
            || self
                .last_edit_input
                .is_some_and(|at| at.elapsed() < Duration::from_secs(2));
        if editing {
            // Still scan on the worker: the tree stays current and
            // an external change to the open memo is marked, never
            // loaded over the edits.
            self.external_refresh();
            return before != (self.work_read_only, self.work_status.clone());
        }
        if self.lock.is_none() && !self.work_read_only {
            self.acquire_lock();
        }
        self.external_refresh();
        before != (self.work_read_only, self.work_status.clone())
    }

    fn choose_group_menu(&mut self, ctx: &Ctx, path: &str) {
        let groups = self.all_group_paths();
        let mut entries: Vec<(u32, String)> = Vec::with_capacity(groups.len() + 1);
        entries.push((0, i18n::text(key::MEMO_ROOT_GROUP).to_string()));
        entries.extend(
            groups
                .iter()
                .enumerate()
                .map(|(i, group)| (i as u32 + 1, group.clone())),
        );
        self.menu_open = true;
        let chosen = show_menu(ctx, &entries);
        self.menu_open = false;
        match chosen {
            Some(0) => self.move_to_group(path, ""),
            Some(id) if (id as usize) <= groups.len() => {
                self.move_to_group(path, &groups[id as usize - 1]);
            }
            _ => {}
        }
    }

    fn empty_area_menu(&mut self, ctx: &Ctx) {
        let entries = [
            (1, i18n::text(key::MEMO_NEW_MEMO).to_string()),
            (2, i18n::text(key::MEMO_NEW_GROUP).to_string()),
        ];
        self.menu_open = true;
        let chosen = show_menu(ctx, &entries);
        self.menu_open = false;
        match chosen {
            Some(1) => self.open_prompt(
                PromptKind::NewMemo {
                    parent: String::new(),
                },
                ctx.hwnd,
            ),
            Some(2) => self.open_prompt(
                PromptKind::NewGroup {
                    parent: String::new(),
                },
                ctx.hwnd,
            ),
            _ => {}
        }
    }

    fn work_folder_menu(&mut self, index: usize, ctx: &mut Ctx) -> bool {
        if index >= self.work_folders.len() {
            return false;
        }
        let entries = [
            (1, i18n::text(key::MEMO_MOVE_LEFT).to_string()),
            (2, i18n::text(key::MEMO_MOVE_RIGHT).to_string()),
            (3, i18n::text(key::MEMO_WORK_FOLDER_OPEN).to_string()),
            (4, i18n::text(key::MEMO_WORK_FOLDER_REMOVE).to_string()),
        ];
        self.menu_open = true;
        let chosen = show_menu(ctx, &entries);
        self.menu_open = false;
        match chosen {
            Some(1) => self.move_work_folder(index, -1),
            Some(2) => self.move_work_folder(index, 1),
            Some(3) => {
                self.select_work_folder(index);
                self.open_in_explorer("");
            }
            Some(4) => self.remove_work_folder(index, ctx.hwnd),
            _ => {}
        }
        true
    }

    fn choose_work_folder_menu(&mut self, ctx: &Ctx) {
        let labels: Vec<String> = self
            .work_folders
            .iter()
            .map(|folder| self.work_folder_label(folder))
            .collect();
        // 1..=n selects; 1001.. removes that folder from the list, so a
        // folder hidden in the overflow can still be taken out.
        let mut entries: Vec<(u32, String)> = labels
            .iter()
            .enumerate()
            .map(|(index, label)| (index as u32 + 1, label.clone()))
            .collect();
        for (index, folder) in self.work_folders.iter().enumerate() {
            if workfolder::removable(folder) {
                entries.push((
                    1001 + index as u32,
                    format!(
                        "{}: {}",
                        i18n::text(key::MEMO_WORK_FOLDER_REMOVE),
                        labels[index]
                    ),
                ));
            }
        }
        self.menu_open = true;
        let chosen = show_menu(ctx, &entries);
        self.menu_open = false;
        match chosen {
            Some(id) if id > 1000 && (id as usize - 1001) < self.work_folders.len() => {
                self.remove_work_folder(id as usize - 1001, ctx.hwnd);
            }
            Some(id) if id > 0 && (id as usize) <= self.work_folders.len() => {
                self.select_work_folder(id as usize - 1);
            }
            _ => {}
        }
    }

    fn search_changed(&mut self) {
        self.search_dirty = true;
        self.search_due = Some(Instant::now() + SEARCH_DEBOUNCE);
        self.scroll = 0.0;
        if self.search.text.trim().is_empty() {
            self.search_rx = None;
            self.search_hits.clear();
            self.searching = false;
            self.search_dirty = false;
            self.search_due = None;
        } else {
            self.search_hits.clear();
            self.searching = true;
        }
    }

    fn start_search(&mut self) {
        self.search_dirty = false;
        self.search_due = None;
        let query = self.search.text.trim().to_string();
        if query.is_empty() {
            self.search_rx = None;
            self.search_hits.clear();
            self.searching = false;
            return;
        }
        let root = self.vault_root.clone();
        let (tx, rx) = channel();
        self.search_rx = Some(rx);
        self.searching = true;
        let spawned = std::thread::Builder::new()
            .name("memo-search".into())
            .spawn(move || {
                let _ = tx.send(vault::search(&root, &query).unwrap_or_default());
            });
        if let Err(e) = spawned {
            log::debug(&format!("memo search thread failed: {e}"));
            self.search_rx = None;
            self.searching = false;
        }
    }

    fn poll_search(&mut self) {
        if self.search_dirty && self.search_due.is_some_and(|due| Instant::now() >= due) {
            self.start_search();
        }
        let Some(rx) = &self.search_rx else {
            return;
        };
        match rx.try_recv() {
            Ok(hits) => {
                self.search_hits = hits;
                self.search_rx = None;
                self.searching = false;
                self.scroll = 0.0;
            }
            Err(TryRecvError::Disconnected) => {
                self.search_rx = None;
                self.searching = false;
            }
            Err(TryRecvError::Empty) => {}
        }
    }

    fn rows(&self) -> Vec<Row> {
        if !self.search.text.trim().is_empty() {
            if self.searching && self.search_hits.is_empty() {
                return vec![Row::Message(i18n::text(key::MEMO_SEARCHING).to_string())];
            }
            if self.search_hits.is_empty() {
                return vec![Row::Message(i18n::text(key::MEMO_NO_MATCH).to_string())];
            }
            return self
                .search_hits
                .iter()
                .map(|hit| Row::Search {
                    path: hit.relative_path.clone(),
                    title: hit.title.clone(),
                    detail: if hit.snippet.trim().is_empty() {
                        hit.relative_path.clone()
                    } else {
                        hit.snippet.clone()
                    },
                })
                .collect();
        }
        let mut out = Vec::new();
        flatten_rows(&self.nodes, &self.expanded, 0, &mut out);
        if out.is_empty() {
            out.push(Row::Message(i18n::text(key::MEMO_EMPTY).to_string()));
        }
        out
    }

    fn work_folder_label(&self, folder: &WorkFolder) -> String {
        if folder.primary {
            i18n::text(key::PERSONAL).to_string()
        } else if folder.is_team() {
            i18n::text(key::TEAM_WORK_FOLDER).to_string()
        } else if folder.is_shared() {
            format!("{} · {}", folder.name, i18n::text(key::MEMO_SHARED))
        } else {
            folder.name.clone()
        }
    }

    fn draw_scope(&mut self, p: &mut Painter, r: RectF, hits: &mut Vec<HitRegion>) {
        let theme = p.theme.clone();
        self.scope_rect = r;
        self.scope_rects.clear();
        let mut x = r.x;
        let mut overflow = false;
        for (index, folder) in self.work_folders.iter().enumerate() {
            let label = self.work_folder_label(folder);
            let on = self.work_index == index;
            let style = TextStyle {
                size: 11.0,
                weight: if on { 600 } else { 400 },
                color: if !folder.connected {
                    faint(theme.subtext, 0x66)
                } else if on {
                    theme.text
                } else {
                    theme.subtext
                },
                ellipsis: true,
                ..TextStyle::default()
            };
            let w = tab_chip_width_for(p, &label, &style, 10.0, 0.0);
            // Room for the + chip, and for the … chip when more folders
            // follow this one.
            let reserve = 34.0
                + if index + 1 < self.work_folders.len() {
                    34.0
                } else {
                    0.0
                };
            if x + w + reserve > r.x + r.w {
                overflow = true;
                break;
            }
            let chip = RectF { x, y: r.y, w, h: r.h };
            p.round_rect(
                chip,
                chip.h / 2.0,
                faint(theme.text, if on { 0x28 } else { 0x10 }),
            );
            p.text(
                &label,
                RectF {
                    x: chip.x + 8.0,
                    w: (chip.w - 16.0).max(0.0),
                    ..chip
                },
                &TextStyle {
                    align: Align::Center,
                    ..style
                },
            );
            hits.push(HitRegion {
                rect: chip,
                action: Action::Note(NoteAction::SelectWorkFolder(index)),
                drag: false,
            });
            self.scope_rects.push((index, chip));
            x += w + 6.0;
        }
        if overflow && x + 28.0 + 34.0 <= r.x + r.w {
            let more = RectF {
                x,
                y: r.y,
                w: 28.0,
                h: r.h,
            };
            p.round_rect(more, more.h / 2.0, faint(theme.text, 0x10));
            p.text(
                "…",
                more,
                &TextStyle {
                    size: 12.0,
                    color: theme.subtext,
                    align: Align::Center,
                    ..TextStyle::default()
                },
            );
            hits.push(HitRegion {
                rect: more,
                action: Action::Note(NoteAction::WorkFolderMenu),
                drag: false,
            });
            self.tips.push(more, NoteTip::More);
            x += 34.0;
        }
        if x + 28.0 <= r.x + r.w {
            let add = RectF {
                x,
                y: r.y,
                w: 28.0,
                h: r.h,
            };
            p.round_rect(add, add.h / 2.0, faint(theme.text, 0x10));
            p.icon(GLYPH_NEW, add, 11.0, theme.accent);
            hits.push(HitRegion {
                rect: add,
                action: Action::Note(NoteAction::AddWorkFolder),
                drag: false,
            });
            self.tips.push(add, NoteTip::AddWorkFolder);
            x += 34.0;
        }
        let status = if !self.work_status.is_empty() {
            self.work_status.clone()
        } else if self.is_shared() {
            self.current_folder()
                .map(|folder| folder.path.to_string_lossy().to_string())
                .unwrap_or_default()
        } else {
            String::new()
        };
        if !status.is_empty() && x < r.x + r.w {
            p.text(
                &status,
                RectF {
                    x: x + 4.0,
                    w: (r.x + r.w - x - 4.0).max(0.0),
                    ..r
                },
                &TextStyle {
                    size: 10.0,
                    color: if self.work_read_only {
                        danger_color(&theme)
                    } else {
                        theme.subtext
                    },
                    ellipsis: true,
                    ..TextStyle::default()
                },
            );
        }
    }

    fn draw_tree(&mut self, p: &mut Painter, r: RectF, hits: &mut Vec<HitRegion>) {
        let theme = p.theme.clone();
        self.list = r;
        self.drawn_rows.clear();
        let rows = self.rows();
        let all: f32 = rows.iter().map(|row| row.height() + ROW_GAP).sum::<f32>() - ROW_GAP;
        self.scroll = self.scroll.min((all - r.h).max(0.0)).max(0.0);
        p.push_clip(r);
        let mut y = r.y - self.scroll;
        for row in rows {
            let h = row.height();
            if y + h > r.y && y < r.y + r.h {
                let rect = RectF {
                    x: r.x,
                    y,
                    w: r.w,
                    h,
                };
                let visible = clip_rect(rect, r);
                if let Some(drag) = &self.tree_drag
                    && drag.dragging
                    && drag.over.as_ref().is_some_and(|over| match &row {
                        Row::Group { path, .. } => path == over,
                        Row::Memo { path, .. } => {
                            parent_of(path).unwrap_or_default() == *over
                        }
                        _ => false,
                    })
                {
                    p.round_rect(rect, 8.0, faint(theme.accent, 0x26));
                }
                match &row {
                    Row::Group {
                        path,
                        title,
                        depth,
                        count,
                        expanded,
                    } => {
                        let on = self.current_group.as_deref() == Some(path.as_str());
                        if on {
                            p.round_rect(rect, 8.0, faint(theme.text, 0x18));
                        }
                        let indent = *depth as f32 * 14.0;
                        let arrow = RectF {
                            x: rect.x + 4.0 + indent,
                            y: rect.y,
                            w: 16.0,
                            h: rect.h,
                        };
                        if let Some(drag) = &self.tree_drag
                            && drag.dragging
                            && drag.is_folder
                            && drag.path == *path
                        {
                            p.round_rect(rect, 8.0, faint(theme.text, 0x08));
                        }
                        p.icon(
                            if *expanded {
                                GLYPH_CHEVRON_DOWN
                            } else {
                                GLYPH_CHEVRON_RIGHT
                            },
                            arrow,
                            8.0,
                            theme.subtext,
                        );
                        let icon = RectF {
                            x: arrow.x + arrow.w + 1.0,
                            y: rect.y,
                            w: 17.0,
                            h: rect.h,
                        };
                        p.icon(GLYPH_FOLDER, icon, 11.0, theme.accent);
                        let count_text = count.to_string();
                        let count_w = p.text_width(
                            &count_text,
                            &TextStyle {
                                size: 10.5,
                                ..TextStyle::default()
                            },
                        ) + 10.0;
                        let title_rect = RectF {
                            x: icon.x + icon.w + 5.0,
                            y: rect.y,
                            w: (rect.x + rect.w - icon.x - icon.w - count_w - 10.0).max(0.0),
                            h: rect.h,
                        };
                        p.text(
                            title,
                            title_rect,
                            &TextStyle {
                                size: 12.5,
                                weight: 600,
                                color: if on { theme.text } else { theme.subtext },
                                ..TextStyle::default()
                            },
                        );
                        p.text(
                            &count_text,
                            RectF {
                                x: rect.x + rect.w - count_w - 4.0,
                                y: rect.y,
                                w: count_w,
                                h: rect.h,
                            },
                            &TextStyle {
                                size: 10.5,
                                color: theme.subtext,
                                align: Align::Right,
                                ..TextStyle::default()
                            },
                        );
                        if let Some(seen) = visible {
                            hits.push(HitRegion {
                                rect: seen,
                                action: Action::Note(NoteAction::ToggleGroup(path.clone())),
                                drag: false,
                            });
                        }
                    }
                    Row::Memo { path, title, depth } => {
                        let on = self.selected.as_deref() == Some(path.as_str());
                        if on {
                            p.round_rect(rect, 8.0, faint(theme.text, 0x24));
                        }
                        let indent = *depth as f32 * 14.0;
                        let icon = RectF {
                            x: rect.x + 24.0 + indent,
                            y: rect.y,
                            w: 16.0,
                            h: rect.h,
                        };
                        p.icon(
                            GLYPH_FILE,
                            icon,
                            10.0,
                            if on { theme.accent } else { theme.subtext },
                        );
                        p.text(
                            title,
                            RectF {
                                x: icon.x + icon.w + 5.0,
                                y: rect.y,
                                w: (rect.x + rect.w - icon.x - icon.w - 10.0).max(0.0),
                                h: rect.h,
                            },
                            &TextStyle {
                                size: 12.0,
                                weight: if on { 600 } else { 400 },
                                color: if on { theme.text } else { theme.subtext },
                                ..TextStyle::default()
                            },
                        );
                        if let Some(seen) = visible {
                            hits.push(HitRegion {
                                rect: seen,
                                action: Action::Note(NoteAction::OpenMemo(path.clone())),
                                drag: false,
                            });
                        }
                    }
                    Row::Search {
                        path,
                        title,
                        detail,
                    } => {
                        let on = self.selected.as_deref() == Some(path.as_str());
                        if on {
                            p.round_rect(rect, 8.0, faint(theme.text, 0x24));
                        }
                        p.text(
                            title,
                            RectF {
                                x: rect.x + 10.0,
                                y: rect.y + 2.0,
                                w: rect.w - 20.0,
                                h: 17.0,
                            },
                            &TextStyle {
                                size: 12.0,
                                weight: if on { 600 } else { 500 },
                                color: if on { theme.text } else { theme.subtext },
                                ..TextStyle::default()
                            },
                        );
                        p.text(
                            detail,
                            RectF {
                                x: rect.x + 10.0,
                                y: rect.y + 20.0,
                                w: rect.w - 20.0,
                                h: 15.0,
                            },
                            &TextStyle {
                                size: 10.0,
                                color: theme.subtext,
                                ..TextStyle::default()
                            },
                        );
                        if let Some(seen) = visible {
                            hits.push(HitRegion {
                                rect: seen,
                                action: Action::Note(NoteAction::OpenMemo(path.clone())),
                                drag: false,
                            });
                        }
                    }
                    Row::Message(message) => {
                        p.text(
                            message,
                            RectF {
                                x: rect.x + 8.0,
                                y: rect.y,
                                w: rect.w - 16.0,
                                h: rect.h,
                            },
                            &TextStyle {
                                size: 11.5,
                                color: theme.subtext,
                                ..TextStyle::default()
                            },
                        );
                    }
                }
                self.drawn_rows.push((rect, row));
            }
            y += h + ROW_GAP;
        }
        if let Some(drag) = self.tree_drag.as_ref().filter(|drag| drag.dragging)
            && let Some(drop) = &drag.reorder
        {
            reorder::draw_insert_line_h(p, r.x, drop.line_y, r.w, theme.accent);
            let ghost = RectF {
                x: drag.x - drag.grab_x,
                y: drag.y - drag.grab_y,
                w: r.w,
                h: ROW_H,
            };
            reorder::draw_ghost_box(p, ghost, 8.0, &theme);
            let indent = drop.depth as f32 * 14.0;
            p.icon(
                GLYPH_FOLDER,
                RectF {
                    x: ghost.x + 4.0 + indent,
                    y: ghost.y,
                    w: 17.0,
                    h: ghost.h,
                },
                11.0,
                theme.accent,
            );
            p.text(
                &drop.title,
                RectF {
                    x: ghost.x + 26.0 + indent,
                    y: ghost.y,
                    w: (ghost.w - 70.0 - indent).max(0.0),
                    h: ghost.h,
                },
                &TextStyle {
                    size: 12.5,
                    weight: 600,
                    color: crate::config::Rgba(theme.text.0, theme.text.1, theme.text.2, 0xC0),
                    ..TextStyle::default()
                },
            );
            p.text(
                &drop.count.to_string(),
                RectF {
                    x: ghost.x + ghost.w - 48.0,
                    y: ghost.y,
                    w: 40.0,
                    h: ghost.h,
                },
                &TextStyle {
                    size: 10.5,
                    color: crate::config::Rgba(
                        theme.subtext.0,
                        theme.subtext.1,
                        theme.subtext.2,
                        0xC0,
                    ),
                    ..TextStyle::default()
                },
            );
        }
        p.pop_clip();
    }

    fn draw_editor(&mut self, p: &mut Painter, r: RectF, hits: &mut Vec<HitRegion>) {
        let theme = p.theme.clone();
        self.editor_rect = r;
        p.round_rect(r, 14.0, faint(theme.text, 0x10));
        let header = RectF {
            x: r.x + PAD,
            y: r.y + 8.0,
            w: r.w - 2.0 * PAD,
            h: 28.0,
        };
        let toggle_label = i18n::text(if self.preview {
            key::MEMO_EDIT
        } else {
            key::MEMO_PREVIEW
        });
        let toggle_style = TextStyle {
            size: 11.5,
            color: theme.text,
            ..TextStyle::default()
        };
        let toggle_w =
            label_button_width_for(p, toggle_label, &toggle_style, 12.0, true);
        let toggle = RectF {
            x: header.x + header.w - toggle_w,
            y: header.y,
            w: toggle_w,
            h: header.h,
        };
        if self.selected.is_some() {
            let title = self
                .selected
                .as_deref()
                .and_then(|path| Self::find_node(&self.nodes, path))
                .map(|node| node.title.clone())
                .unwrap_or_else(|| i18n::text(key::MEMO_UNTITLED).to_string());
            p.text(
                &title,
                RectF {
                    x: header.x,
                    y: header.y,
                    w: (header.w - toggle_w - 8.0).max(0.0),
                    h: header.h,
                },
                &TextStyle {
                    size: 14.0,
                    weight: 600,
                    color: theme.text,
                    ..TextStyle::default()
                },
            );
            p.round_rect(toggle, toggle.h / 2.0, faint(theme.text, 0x1C));
            draw_icon_label_button(
                p,
                toggle,
                if self.preview {
                    GLYPH_EDIT
                } else {
                    GLYPH_PREVIEW
                },
                toggle_label,
                &toggle_style,
                11.0,
                theme.accent,
            );
            hits.push(HitRegion {
                rect: toggle,
                action: Action::Note(NoteAction::TogglePreview),
                drag: false,
            });
        }

        let foot = RectF {
            x: r.x + PAD,
            y: r.y + r.h - FOOT_H - 6.0,
            w: r.w - 2.0 * PAD,
            h: FOOT_H,
        };
        let body = RectF {
            x: r.x + PAD,
            y: header.y + header.h + 8.0,
            w: r.w - 2.0 * PAD,
            h: (foot.y - header.y - header.h - 14.0).max(20.0),
        };
        self.body_rect = body;
        p.round_rect(
            body,
            10.0,
            faint(
                theme.text,
                if self.text.keys.active() { 0x18 } else { 0x10 },
            ),
        );
        let inner = body.inset(9.0);
        if self.selected.is_some() {
            if self.preview {
                if self.preview_dirty {
                    self.preview_blocks = markdown::parse(self.text.text());
                    self.preview_plain = markdown::plain_text(&self.preview_blocks);
                    self.preview_sel = None;
                    self.preview_dirty = false;
                }
                p.push_clip(inner);
                let blocks = std::mem::take(&mut self.preview_blocks);
                let selection = self
                    .preview_sel
                    .map(|(a, b)| (a.min(b), a.max(b)))
                    .filter(|(a, b)| a < b);
                let mut segments = std::mem::take(&mut self.preview_segments);
                self.preview_height = markdown::draw(
                    p,
                    inner,
                    &blocks,
                    self.settings.font_size,
                    self.preview_scroll,
                    selection,
                    &mut segments,
                );
                self.preview_segments = segments;
                self.preview_blocks = blocks;
                p.pop_clip();
                self.preview_scroll = self
                    .preview_scroll
                    .min((self.preview_height - inner.h).max(0.0))
                    .max(0.0);
            } else {
                self.text.unscaled = true;
                self.text.draw(p, inner, "", self.settings.font_size);
                if self.can_edit_memo() {
                    hits.push(HitRegion {
                        rect: inner,
                        action: Action::Note(NoteAction::FocusEditor),
                        drag: false,
                    });
                }
            }
        } else {
            p.text(
                i18n::text(key::MEMO_SELECT_PROMPT),
                RectF {
                    x: inner.x,
                    y: inner.y + inner.h / 2.0 - 20.0,
                    w: inner.w,
                    h: 40.0,
                },
                &TextStyle {
                    size: 12.0,
                    color: theme.subtext,
                    align: Align::Center,
                    ..TextStyle::default()
                },
            );
        }

        let small = TextStyle {
            size: 10.5,
            color: theme.subtext,
            ..TextStyle::default()
        };
        let font_button_style = TextStyle {
            size: 10.5,
            color: theme.subtext,
            ..TextStyle::default()
        };
        let small_w = label_button_width_for(p, "A-", &font_button_style, 6.0, false);
        let large_w = label_button_width_for(p, "A+", &font_button_style, 6.0, false);
        let font_large = RectF {
            x: foot.x + foot.w - 2.0 - large_w,
            y: foot.y,
            w: large_w,
            h: foot.h,
        };
        let font_value = RectF {
            x: font_large.x - 2.0 - 38.0,
            y: foot.y,
            w: 38.0,
            h: foot.h,
        };
        let font_small = RectF {
            x: font_value.x - 2.0 - small_w,
            y: foot.y,
            w: small_w,
            h: foot.h,
        };
        if self.selected.is_some() {
            let (status, color) = if let Some(note) = &self.status_note {
                (
                    note.as_str(),
                    if self.save_failed {
                        danger_color(&theme)
                    } else if self.external_update {
                        theme.accent
                    } else {
                        theme.subtext
                    },
                )
            } else if self.save_failed {
                (i18n::text(key::MEMO_SAVE_FAILED), danger_color(&theme))
            } else if self.dirty {
                (i18n::text(key::MEMO_UNSAVED), theme.subtext)
            } else if !self.lock_message.is_empty() {
                (self.lock_message.as_str(), danger_color(&theme))
            } else if self.work_read_only {
                (i18n::text(key::MEMO_READ_ONLY), danger_color(&theme))
            } else if self.saved_at.is_some() {
                (i18n::text(key::MEMO_SAVED), theme.accent)
            } else {
                ("", theme.subtext)
            };
            p.text(
                status,
                RectF {
                    x: foot.x,
                    y: foot.y,
                    w: (font_small.x - foot.x - 8.0).max(0.0),
                    h: foot.h,
                },
                &TextStyle {
                    color,
                    ellipsis: true,
                    ..small
                },
            );
        }
        p.round_rect(font_small, 7.0, faint(theme.text, 0x12));
        p.round_rect(font_large, 7.0, faint(theme.text, 0x12));
        draw_label_button(p, font_small, "A-", &font_button_style);
        p.text(
            &format!("{:.0}", self.settings.font_size),
            font_value,
            &TextStyle {
                size: 10.5,
                color: theme.text,
                align: Align::Center,
                ..TextStyle::default()
            },
        );
        draw_label_button(p, font_large, "A+", &font_button_style);
        hits.push(HitRegion {
            rect: font_small,
            action: Action::Note(NoteAction::FontSmaller),
            drag: false,
        });
        hits.push(HitRegion {
            rect: font_large,
            action: Action::Note(NoteAction::FontLarger),
            drag: false,
        });
    }

    fn draw_prompt(&mut self, p: &mut Painter, area: RectF, hits: &mut Vec<HitRegion>) {
        let Some(prompt) = &mut self.prompt else {
            return;
        };
        let theme = p.theme.clone();
        // Above the tree and editor, below this prompt's own controls.
        hits.push(HitRegion {
            rect: area,
            action: Action::Note(NoteAction::Block),
            drag: false,
        });
        let shade = crate::config::Rgba(0x00, 0x00, 0x00, 0x99);
        p.round_rect(area, 0.0, shade);
        let w = 320.0f32.min(area.w - 24.0).max(200.0);
        let h = 132.0;
        let r = RectF {
            x: area.x + (area.w - w) / 2.0,
            y: area.y + (area.h - h) / 2.0,
            w,
            h,
        };
        p.round_rect(r, 14.0, theme.tint);
        p.round_rect(r, 14.0, faint(theme.text, 0x12));
        let title_key = match prompt.kind {
            PromptKind::NewMemo { .. } => key::MEMO_NEW_MEMO_TITLE,
            PromptKind::NewGroup { .. } => key::MEMO_NEW_GROUP_TITLE,
            PromptKind::Rename {
                is_folder: true, ..
            } => key::MEMO_RENAME_GROUP,
            PromptKind::Rename {
                is_folder: false, ..
            } => key::MEMO_RENAME_MEMO,
        };
        p.text(
            i18n::text(title_key),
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
        let field_rect = RectF {
            x: r.x + 14.0,
            y: r.y + 42.0,
            w: r.w - 28.0,
            h: 30.0,
        };
        prompt.field_rect = field_rect;
        p.round_rect(field_rect, 8.0, faint(theme.text, 0x1C));
        prompt.field.draw(
            p,
            RectF {
                x: field_rect.x + 9.0,
                y: field_rect.y,
                w: field_rect.w - 18.0,
                h: field_rect.h,
            },
            i18n::text(key::MEMO_NAME),
            12.5,
        );
        hits.push(HitRegion {
            rect: field_rect,
            action: Action::Note(NoteAction::FocusPrompt),
            drag: false,
        });
        let cancel_label = i18n::text(key::MEMO_CANCEL);
        let ok_label = i18n::text(key::MEMO_OK);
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
            x: cancel.x - 6.0 - ok_w,
            y: cancel.y,
            w: ok_w,
            h: 26.0,
        };
        prompt.ok_rect = ok;
        prompt.cancel_rect = cancel;
        p.round_rect(ok, 8.0, faint(theme.accent, 0x33));
        p.round_rect(cancel, 8.0, faint(theme.text, 0x18));
        draw_label_button(p, ok, ok_label, &ok_style);
        draw_label_button(p, cancel, cancel_label, &cancel_style);
        hits.push(HitRegion {
            rect: ok,
            action: Action::Note(NoteAction::PromptOk),
            drag: false,
        });
        hits.push(HitRegion {
            rect: cancel,
            action: Action::Note(NoteAction::PromptCancel),
            drag: false,
        });
    }
}

fn faint(c: crate::config::Rgba, a: u8) -> crate::config::Rgba {
    crate::config::Rgba(c.0, c.1, c.2, a)
}

fn parent_of(path: &str) -> Option<String> {
    path.rsplit_once('/')
        .map(|(parent, _)| parent.to_string())
        .filter(|p| !p.is_empty())
}

fn replace_prefix(path: &str, old: &str, new: &str) -> String {
    if old.is_empty() || path == old {
        return if path == old {
            new.to_string()
        } else {
            path.to_string()
        };
    }
    match path.strip_prefix(old).filter(|rest| rest.starts_with('/')) {
        Some(rest) => format!("{new}{rest}"),
        None => path.to_string(),
    }
}

/// Sorts each group's sub-groups by the saved order. Groups that aren't in
/// it keep their alphabetical order after the known ones; memos stay after
/// the groups as the scan left them.
fn apply_group_order(nodes: &mut [MemoNode], order: &[String]) {
    let rank = |path: &str| {
        order
            .iter()
            .position(|known| known == path)
            .unwrap_or(usize::MAX)
    };
    let groups = nodes.iter().take_while(|node| node.is_folder).count();
    nodes[..groups].sort_by_key(|node| rank(&node.relative_path));
    for node in &mut nodes[..groups] {
        apply_group_order(&mut node.children, order);
    }
}

/// Moves one group among its siblings in `parent` (empty is the vault root).
fn move_group_nodes(nodes: &mut Vec<MemoNode>, parent: &str, from: usize, to: usize) -> bool {
    if !parent.is_empty() {
        for node in nodes.iter_mut().filter(|node| node.is_folder) {
            if node.relative_path == parent {
                return move_group_nodes(&mut node.children, "", from, to);
            }
            if move_group_nodes(&mut node.children, parent, from, to) {
                return true;
            }
        }
        return false;
    }
    let groups = nodes.iter().take_while(|node| node.is_folder).count();
    if from >= groups || to >= groups || from == to {
        return false;
    }
    let mut folders: Vec<MemoNode> = nodes.drain(..groups).collect();
    let moved = folders.remove(from);
    folders.insert(to, moved);
    for (at, folder) in folders.into_iter().enumerate() {
        nodes.insert(at, folder);
    }
    true
}

fn flatten_rows(nodes: &[MemoNode], expanded: &HashSet<String>, depth: usize, out: &mut Vec<Row>) {
    for node in nodes {
        if node.is_folder {
            let open = expanded.contains(&node.relative_path);
            out.push(Row::Group {
                path: node.relative_path.clone(),
                title: node.title.clone(),
                depth,
                count: node.count,
                expanded: open,
            });
            if open {
                flatten_rows(&node.children, expanded, depth + 1, out);
            }
        } else {
            out.push(Row::Memo {
                path: node.relative_path.clone(),
                title: node.title.clone(),
                depth,
            });
        }
    }
}

fn clip_rect(r: RectF, clip: RectF) -> Option<RectF> {
    let x = r.x.max(clip.x);
    let y = r.y.max(clip.y);
    let right = (r.x + r.w).min(clip.x + clip.w);
    let bottom = (r.y + r.h).min(clip.y + clip.h);
    (right > x && bottom > y).then_some(RectF {
        x,
        y,
        w: right - x,
        h: bottom - y,
    })
}

/// Whether `path` sits on a mapped network drive (`Z:\...`).
fn is_network_drive(path: &std::path::Path) -> bool {
    let text = path.to_string_lossy();
    let bytes = text.as_bytes();
    if bytes.len() < 2 || !bytes[0].is_ascii_alphabetic() || bytes[1] != b':' {
        return false;
    }
    let root = HSTRING::from(format!("{}:\\", bytes[0] as char));
    // DRIVE_REMOTE, which lives in a feature this crate does not enable.
    unsafe { GetDriveTypeW(PCWSTR(root.as_ptr())) == 4 }
}

/// Windows' folder dialog, on the picker's own thread. None when the
/// user closes it without choosing.
fn pick_work_folder(owner: HWND) -> Option<String> {
    unsafe {
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        let dialog: IFileOpenDialog =
            CoCreateInstance(&FileOpenDialog, None, CLSCTX_INPROC_SERVER).ok()?;
        dialog
            .SetOptions(dialog.GetOptions().ok()? | FOS_PICKFOLDERS | FOS_FORCEFILESYSTEM)
            .ok()?;
        let title = HSTRING::from(i18n::text(key::MEMO_WORK_FOLDER_ADD));
        dialog.SetTitle(&title).ok()?;
        dialog.Show(Some(owner)).ok()?;
        let item = dialog.GetResult().ok()?;
        let path = item.GetDisplayName(SIGDN_FILESYSPATH).ok()?;
        let text = path.to_string().unwrap_or_default();
        CoTaskMemFree(Some(path.0 as *const _));
        (!text.is_empty()).then_some(text)
    }
}

fn confirm_remove(hwnd: HWND, text: &str) -> bool {
    let text = HSTRING::from(text);
    let caption = HSTRING::from("ScrollPocket2");
    unsafe {
        MessageBoxW(
            Some(hwnd),
            PCWSTR(text.as_ptr()),
            PCWSTR(caption.as_ptr()),
            MB_YESNO | MB_ICONQUESTION | MB_DEFBUTTON2 | MB_SETFOREGROUND,
        ) == IDYES
    }
}

fn show_menu(ctx: &Ctx, entries: &[(u32, String)]) -> Option<u32> {
    let refs: Vec<(u32, &str)> = entries
        .iter()
        .map(|(id, label)| (*id, label.as_str()))
        .collect();
    crate::shelf::context_menu(ctx.dev, ctx.cfg.active_theme(), ctx.hwnd, &refs)
}

impl Panel for NotesPanel {
    fn id(&self) -> PanelId {
        PanelId::Notes
    }

    fn on_open(&mut self, ctx: &mut Ctx) {
        self.open = true;
        self.tx = Some(ctx.tx.clone());
        self.ensure_loaded();
        self.configure_team(ctx.cfg);
        self.reload_tree();
        if !self.dirty {
            let current = self.selected.clone().unwrap_or_default();
            if let Some(selected) = self.canonical_memo_path(&current) {
                self.load_selected_without_expanding(selected);
            } else if let Some(first) = self.first_memo() {
                self.load_selected_without_expanding(first);
            }
        }
        if self.settings.force_edit_mode_on_activate {
            self.preview = false;
        }
        self.sync_watcher();
    }

    fn on_close(&mut self, _ctx: &mut Ctx) {
        self.open = false;
        self.invalidate_scan();
        self.flush_save();
        self.save_settings();
        self.release_lock();
        self.watcher = None;
        self.tx = None;
        self.text.keys.release();
        self.preview_keys.release();
        self.preview_pressed = false;
        self.search.release();
        if let Some(prompt) = &mut self.prompt {
            prompt.field.release();
        }
        self.prompt = None;
        self.editor_pressed = false;
        self.menu_open = false;
        self.tree_drag = None;
    }

    fn draw(&mut self, p: &mut Painter, area: RectF, hits: &mut Vec<HitRegion>) {
        self.tips.clear();
        self.poll_search();
        self.save_if_due();
        self.poll_shared_if_due();
        let full_area = area;
        // The Work folder row is always there, even with only the
        // primary folder: its + chip is how another folder is added.
        let area = if !self.work_folders.is_empty() && area.h >= 180.0 {
            self.draw_scope(
                p,
                RectF {
                    h: SCOPE_H,
                    ..area
                },
                hits,
            );
            RectF {
                y: area.y + SCOPE_H + 6.0,
                h: (area.h - SCOPE_H - 6.0).max(0.0),
                ..area
            }
        } else {
            self.scope_rect = RectF::default();
            self.scope_rects.clear();
            area
        };
        let tree_w = self
            .settings
            .tree_width
            .clamp(MIN_TREE_W, (area.w * 0.45).max(MIN_TREE_W));
        let search_box = RectF {
            x: area.x,
            y: area.y,
            w: (tree_w - 58.0).max(60.0),
            h: SEARCH_H,
        };
        self.search_rect = search_box;
        let theme = p.theme.clone();
        p.round_rect(
            search_box,
            SEARCH_H / 2.0,
            faint(theme.text, if self.search.active() { 0x22 } else { 0x12 }),
        );
        p.icon(
            GLYPH_SEARCH,
            RectF {
                x: search_box.x + 7.0,
                y: search_box.y,
                w: 18.0,
                h: search_box.h,
            },
            11.0,
            theme.subtext,
        );
        self.search.draw(
            p,
            RectF {
                x: search_box.x + 28.0,
                y: search_box.y,
                w: search_box.w - 36.0,
                h: search_box.h,
            },
            i18n::text(key::MEMO_SEARCH),
            12.0,
        );
        hits.push(HitRegion {
            rect: search_box,
            action: Action::Note(NoteAction::FocusSearch),
            drag: false,
        });
        self.clear_search_rect = RectF::default();
        if !self.search.text.is_empty() {
            let clear = RectF {
                x: search_box.x + search_box.w - 26.0,
                y: search_box.y + 5.0,
                w: 20.0,
                h: 20.0,
            };
            self.clear_search_rect = clear;
            p.icon(GLYPH_CLEAR, clear, 9.0, theme.subtext);
            hits.push(HitRegion {
                rect: clear,
                action: Action::Note(NoteAction::ClearSearch),
                drag: false,
            });
            self.tips.push(clear, NoteTip::ClearSearch);
        }
        let new_memo = RectF {
            x: area.x + tree_w - 54.0,
            y: area.y,
            w: 26.0,
            h: SEARCH_H,
        };
        let new_group = RectF {
            x: area.x + tree_w - 26.0,
            y: area.y,
            w: 26.0,
            h: SEARCH_H,
        };
        p.round_rect(new_memo, SEARCH_H / 2.0, faint(theme.text, 0x1C));
        p.round_rect(new_group, SEARCH_H / 2.0, faint(theme.text, 0x1C));
        p.icon(GLYPH_NEW, new_memo, 11.0, theme.accent);
        p.icon(GLYPH_FOLDER, new_group, 11.0, theme.accent);
        hits.push(HitRegion {
            rect: new_memo,
            action: Action::Note(NoteAction::NewMemoAt(String::new())),
            drag: false,
        });
        self.tips.push(new_memo, NoteTip::NewMemo);
        hits.push(HitRegion {
            rect: new_group,
            action: Action::Note(NoteAction::NewGroupAt(String::new())),
            drag: false,
        });
        self.tips.push(new_group, NoteTip::NewGroup);

        let tree = RectF {
            x: area.x,
            y: area.y + SEARCH_H + 6.0,
            w: tree_w,
            h: (area.h - SEARCH_H - 6.0).max(0.0),
        };
        self.tree_rect = tree;
        self.draw_tree(p, tree, hits);
        let editor = RectF {
            x: area.x + tree_w + GAP,
            y: area.y,
            w: (area.w - tree_w - GAP).max(0.0),
            h: area.h,
        };
        self.draw_editor(p, editor, hits);
        self.draw_prompt(p, full_area, hits);
    }

    fn on_action(&mut self, action: &Action, ctx: &mut Ctx) -> bool {
        let Action::Note(action) = action else {
            return false;
        };
        match action {
            NoteAction::FocusSearch => self.focus_search(ctx.hwnd),
            NoteAction::ClearSearch => {
                self.search.text.clear();
                self.search_changed();
            }
            NoteAction::ToggleGroup(path) => {
                if !self.expanded.remove(path) {
                    self.expanded.insert(path.clone());
                }
                self.current_group = Some(path.clone());
                self.scroll = self.scroll.max(0.0);
                self.save_expanded_setting();
            }
            NoteAction::OpenMemo(path) => self.open_memo(path.clone(), true, ctx),
            NoteAction::NewMemoAt(parent) => {
                self.open_prompt(
                    PromptKind::NewMemo {
                        parent: parent.clone(),
                    },
                    ctx.hwnd,
                );
            }
            NoteAction::NewGroupAt(parent) => {
                self.open_prompt(
                    PromptKind::NewGroup {
                        parent: parent.clone(),
                    },
                    ctx.hwnd,
                );
            }
            NoteAction::StartRename(path) => {
                let is_folder = Self::find_node(&self.nodes, path).is_some_and(|n| n.is_folder);
                self.open_prompt(
                    PromptKind::Rename {
                        path: path.clone(),
                        is_folder,
                    },
                    ctx.hwnd,
                );
            }
            NoteAction::DeletePath(path) => self.delete_path(path),
            NoteAction::DuplicateMemo(path) => self.duplicate(path),
            NoteAction::MoveToGroup(path) => self.choose_group_menu(ctx, path),
            NoteAction::FocusEditor => self.focus_editor(ctx.hwnd),
            NoteAction::TogglePreview => {
                self.flush_save();
                self.preview = !self.preview;
                self.preview_scroll = 0.0;
                if self.preview {
                    self.preview_dirty = true;
                    self.text.keys.release();
                } else {
                    self.focus_editor(ctx.hwnd);
                }
            }
            NoteAction::FocusPrompt => self.focus_prompt(ctx.hwnd),
            NoteAction::PromptOk => self.commit_prompt(ctx.hwnd),
            NoteAction::PromptCancel => {
                if let Some(prompt) = &mut self.prompt {
                    prompt.field.release();
                }
                self.prompt = None;
            }
            NoteAction::FontSmaller => {
                self.settings.set_font_size(self.settings.font_size - 1.0);
                self.preview_dirty = true;
                self.save_settings();
            }
            NoteAction::FontLarger => {
                self.settings.set_font_size(self.settings.font_size + 1.0);
                self.preview_dirty = true;
                self.save_settings();
            }
            NoteAction::SetTeamScope(team) => {
                let target = if *team {
                    self.work_folders.iter().position(WorkFolder::is_team)
                } else {
                    self.work_folders.iter().position(|folder| folder.primary)
                };
                if let Some(index) = target {
                    self.select_work_folder(index);
                }
            }
            NoteAction::SelectWorkFolder(index) => self.select_work_folder(*index),
            NoteAction::MoveWorkFolder { from, delta } => {
                self.move_work_folder(*from, *delta)
            }
            NoteAction::WorkFolderMenu => self.choose_work_folder_menu(ctx),
            NoteAction::AddWorkFolder => self.add_work_folder_menu(ctx),
            NoteAction::OpenExplorer(path) => self.open_in_explorer(path),
            NoteAction::SendToTodo(path) => self.send_to_todo(path, ctx),
            NoteAction::SendToCalendar(path) => self.send_to_calendar(path, ctx),
            NoteAction::SaveNow => self.flush_save(),
            NoteAction::Block => {}
        }
        true
    }

    fn on_event(&mut self, event: &crate::events::AppEvent, ctx: &mut Ctx) -> bool {
        match event {
            crate::events::AppEvent::ConfigChanged if self.open => self.configure_team(ctx.cfg),
            crate::events::AppEvent::MemoFilesChanged { root }
                if self.open
                    && !self.is_shared()
                    && super::workfolder::same_work_path(root, &self.vault_root) =>
            {
                // Our own save echoes back through the watcher; the
                // tree already matches it. Defer one scan instead, so
                // a coincident external change is still picked up.
                let own_echo = self
                    .own_save_at
                    .is_some_and(|at| at.elapsed() < OWN_SAVE_ECHO)
                    && self.selected.as_deref().is_some_and(|path| {
                        share::file_stamp(
                            &vault::resolve_path(&self.vault_root, path).unwrap_or_default(),
                        ) == self.loaded_stamp
                    });
                if own_echo {
                    self.deferred_scan_at = Some(Instant::now() + DEFERRED_SCAN_AFTER);
                } else {
                    self.external_refresh();
                }
                false
            }
            crate::events::AppEvent::MemoScanDone { root, generation, nodes, stamp }
                if self.open =>
            {
                self.scan_done(root, *generation, nodes.clone(), stamp.clone())
            }
            crate::events::AppEvent::MemoWorkFolderPick { shared, path } => {
                self.add_work_folder(*shared, path.clone());
                true
            }
            crate::events::AppEvent::TimerTick if self.open => {
                let mut changed = false;
                if self
                    .deferred_scan_at
                    .is_some_and(|at| Instant::now() >= at)
                {
                    self.deferred_scan_at = None;
                    self.external_refresh();
                }
                changed |= self.poll_shared_if_due();
                changed
            }
            _ => false,
        }
    }

    fn tick_ms(&self) -> Option<u32> {
        if self.search_dirty || self.search_rx.is_some() {
            return Some(50);
        }
        // Sleep until the pending save is due; the shared-folder poll
        // runs on the background tick, not a 5-second redraw.
        save_tick_ms(
            self.dirty,
            self.edited_at.map(|at| at.elapsed().as_millis() as u64),
            self.settings.save_delay_ms,
        )
    }

    fn background_tick_ms(&self) -> Option<u32> {
        if !self.open {
            return None;
        }
        let mut ms: Option<u32> = None;
        if let Some(at) = self.deferred_scan_at {
            ms = Some(due_in_ms(
                at.saturating_duration_since(Instant::now()),
                Duration::ZERO,
            ));
        }
        if self.is_shared() {
            let poll = due_in_ms(SHARED_POLL, self.last_shared_refresh.elapsed());
            ms = Some(ms.map_or(poll, |ms| ms.min(poll)));
        }
        ms
    }

    fn on_char(&mut self, c: char, ctx: &mut Ctx) -> bool {
        if self.prompt.is_some() {
            match c {
                '\u{1b}' => {
                    if let Some(prompt) = &mut self.prompt {
                        prompt.field.release();
                    }
                    self.prompt = None;
                }
                '\r' | '\n' => self.commit_prompt(ctx.hwnd),
                _ => {
                    if let Some(prompt) = &mut self.prompt {
                        prompt.field.on_char(c, ctx.hwnd);
                    }
                }
            }
            return true;
        }
        if self.search.active() {
            match c {
                '\u{1b}' => {
                    self.search.text.clear();
                    self.search.release();
                    self.search_changed();
                }
                '\r' | '\n' => self.search.release(),
                _ => {
                    self.search.on_char(c, ctx.hwnd);
                    self.search_changed();
                }
            }
            return true;
        }
        if self.preview && self.preview_keys.active() {
            match c {
                '\u{1}' => self.preview_sel = Some((0, self.preview_plain.len())),
                '\u{3}' => {
                    if let Some((a, b)) = self.preview_sel {
                        let (a, b) = (a.min(b), a.max(b));
                        if a < b {
                            let text = self.preview_plain[a..b].replace('\n', "\r\n");
                            let _ = crate::clipboard::watch::write(
                                ctx.hwnd,
                                crate::clipboard::watch::Payload::Text(&text),
                            );
                        }
                    }
                }
                '\u{1b}' => {
                    self.preview_sel = None;
                    self.preview_keys.release();
                }
                _ => {}
            }
            return true;
        }
        if !self.text.keys.active() {
            return false;
        }
        if !self.can_edit_memo() && !matches!(c, '\u{1}' | '\u{3}' | '\u{1b}') {
            return true;
        }
        if c == '\u{1b}' {
            self.text.keys.release();
            return true;
        }
        self.text.on_char(c, ctx.hwnd);
        self.mark_edited();
        true
    }

    fn on_key(&mut self, key: VIRTUAL_KEY, _ctx: &mut Ctx) -> bool {
        if key == VK_ESCAPE && self.tree_drag.take().is_some() {
            return true;
        }
        if let Some(prompt) = &mut self.prompt {
            prompt.field.on_key(key);
            return true;
        }
        if self.search.active() {
            return self.search.on_key(key);
        }
        if !self.text.keys.active() {
            return false;
        }
        if !self.can_edit_memo()
            && !matches!(
                key,
                windows::Win32::UI::Input::KeyboardAndMouse::VK_LEFT
                    | windows::Win32::UI::Input::KeyboardAndMouse::VK_RIGHT
                    | windows::Win32::UI::Input::KeyboardAndMouse::VK_UP
                    | windows::Win32::UI::Input::KeyboardAndMouse::VK_DOWN
                    | windows::Win32::UI::Input::KeyboardAndMouse::VK_HOME
                    | windows::Win32::UI::Input::KeyboardAndMouse::VK_END
            )
        {
            return true;
        }
        let handled = self.text.on_key(key);
        if handled {
            self.mark_edited();
        }
        handled
    }

    fn on_context_menu(&mut self, x: f32, y: f32, ctx: &mut Ctx) -> bool {
        if self.prompt.is_some() {
            return false;
        }
        if self.scope_rect.contains(x, y) {
            let hit = self
                .scope_rects
                .iter()
                .find(|(_, rect)| rect.contains(x, y))
                .map(|(index, _)| *index);
            return match hit {
                Some(index) => self.work_folder_menu(index, ctx),
                None => false,
            };
        }
        if !self.tree_rect.contains(x, y) {
            return false;
        }
        let row = self
            .drawn_rows
            .iter()
            .find(|(rect, _)| rect.contains(x, y))
            .map(|(_, row)| row.clone());
        let Some(row) = row else {
            self.empty_area_menu(ctx);
            return true;
        };
        match row {
            Row::Group { path, .. } => {
                self.current_group = Some(path.clone());
                let entries = [
                    (1, i18n::text(key::MEMO_NEW_MEMO).to_string()),
                    (2, i18n::text(key::MEMO_NEW_SUBGROUP).to_string()),
                    (3, i18n::text(key::MEMO_RENAME).to_string()),
                    (4, i18n::text(key::MEMO_DELETE_GROUP).to_string()),
                    (5, i18n::text(key::MEMO_SHOW_IN_EXPLORER).to_string()),
                ];
                self.menu_open = true;
                let chosen = show_menu(ctx, &entries);
                self.menu_open = false;
                match chosen {
                    Some(1) => self.open_prompt(PromptKind::NewMemo { parent: path }, ctx.hwnd),
                    Some(2) => self.open_prompt(PromptKind::NewGroup { parent: path }, ctx.hwnd),
                    Some(3) => self.open_prompt(
                        PromptKind::Rename {
                            path,
                            is_folder: true,
                        },
                        ctx.hwnd,
                    ),
                    Some(4) => self.delete_path(&path),
                    Some(5) => self.open_in_explorer(&path),
                    _ => {}
                }
                true
            }
            Row::Memo { path, .. } | Row::Search { path, .. } => {
                let entries = [
                    (1, i18n::text(key::MEMO_OPEN).to_string()),
                    (2, i18n::text(key::MEMO_RENAME).to_string()),
                    (3, i18n::text(key::MEMO_DUPLICATE).to_string()),
                    (4, i18n::text(key::MEMO_MOVE_TO_GROUP).to_string()),
                    (5, i18n::text(key::MEMO_DELETE_TO_TRASH).to_string()),
                    (6, i18n::text(key::MEMO_SHOW_IN_EXPLORER).to_string()),
                    (7, i18n::text(key::MEMO_SEND_TODO).to_string()),
                    (8, i18n::text(key::MEMO_SEND_CALENDAR).to_string()),
                ];
                self.menu_open = true;
                let chosen = show_menu(ctx, &entries);
                self.menu_open = false;
                match chosen {
                    Some(1) => self.open_memo(path, true, ctx),
                    Some(2) => self.open_prompt(
                        PromptKind::Rename {
                            path,
                            is_folder: false,
                        },
                        ctx.hwnd,
                    ),
                    Some(3) => self.duplicate(&path),
                    Some(4) => self.choose_group_menu(ctx, &path),
                    Some(5) => self.delete_path(&path),
                    Some(6) => self.open_in_explorer(&path),
                    Some(7) => self.send_to_todo(&path, ctx),
                    Some(8) => self.send_to_calendar(&path, ctx),
                    _ => {}
                }
                true
            }
            Row::Message(_) => {
                self.empty_area_menu(ctx);
                true
            }
        }
    }

    fn on_press(&mut self, x: f32, y: f32, ctx: &mut Ctx) -> bool {
        if self.prompt.is_some() {
            let in_field = self
                .prompt
                .as_ref()
                .is_some_and(|prompt| prompt.field_rect.contains(x, y));
            if in_field {
                self.focus_prompt(ctx.hwnd);
                if let Some(prompt) = &mut self.prompt {
                    prompt.field.press(x, y);
                }
                self.prompt_pressed = true;
                return true;
            }
            self.prompt_pressed = false;
            return false;
        }
        if self.clear_search_rect.contains(x, y) {
            return false;
        }
        if self.tree_drag.is_none()
            && self.can_write_folder()
            && self.search.text.trim().is_empty()
            && self.tree_rect.contains(x, y)
            && let Some((rect, row)) = self
                .drawn_rows
                .iter()
                .find(|(rect, _)| rect.contains(x, y))
                .map(|(rect, row)| (*rect, row.clone()))
        {
            let (path, is_folder) = match &row {
                Row::Group { path, .. } => (path.clone(), true),
                Row::Memo { path, .. } => (path.clone(), false),
                _ => (String::new(), false),
            };
            if !path.is_empty() {
                self.tree_drag = Some(TreeDrag {
                    path,
                    is_folder,
                    start: (x, y),
                    dragging: false,
                    over: None,
                    x,
                    y,
                    grab_y: y - rect.y,
                    grab_x: x - rect.x,
                    reorder: None,
                });
                return true;
            }
        }
        if self.search_rect.contains(x, y) {
            self.focus_search(ctx.hwnd);
            self.search.press(x, y);
            self.search_pressed = true;
            return true;
        }
        self.search_pressed = false;
        if self.selected.is_some() && self.preview && self.body_rect.contains(x, y) {
            if let Some(at) =
                markdown::preview_hit(&self.preview_segments, x, y + self.preview_scroll)
            {
                let now = unsafe { GetMessageTime() };
                let again = now > 0
                    && self.preview_last_click.is_some_and(|(then, lx, ly)| {
                        now.wrapping_sub(then) as u32 <= unsafe { GetDoubleClickTime() }
                            && (x - lx).abs() <= unsafe { GetSystemMetrics(SM_CXDOUBLECLK) } as f32
                            && (y - ly).abs() <= unsafe { GetSystemMetrics(SM_CYDOUBLECLK) } as f32
                    });
                self.preview_last_click = Some((now, x, y));
                self.preview_sel = Some(if again {
                    markdown::word_range(&self.preview_plain, at)
                } else {
                    (at, at)
                });
                self.preview_pressed = true;
                self.search.release();
                self.text.keys.release();
                self.preview_keys.focus(ctx.hwnd);
                return true;
            }
        }
        self.preview_pressed = false;
        if self.selected.is_some() && !self.preview && self.body_rect.contains(x, y) {
            if self.text.press(x, y) {
                self.editor_pressed = true;
                self.focus_editor(ctx.hwnd);
                return true;
            }
        }
        self.editor_pressed = false;
        false
    }

    fn on_press_move(&mut self, x: f32, y: f32) {
        if let Some(mut drag) = self.tree_drag.take() {
            drag.x = x;
            drag.y = y;
            if !drag.dragging {
                let dx = x - drag.start.0;
                let dy = y - drag.start.1;
                if dx * dx + dy * dy >= 25.0 {
                    drag.dragging = true;
                }
            }
            if drag.dragging {
                drag.reorder = if drag.is_folder {
                    self.group_reorder_at(x, y, &drag)
                } else {
                    None
                };
                drag.over = if drag.reorder.is_some() {
                    None
                } else {
                    self.drop_target_at(x, y)
                        .filter(|target| self.can_drop(&drag.path, drag.is_folder, target))
                };
            }
            self.tree_drag = Some(drag);
            return;
        }
        if self.prompt_pressed {
            if let Some(prompt) = &mut self.prompt {
                prompt.field.drag(x, y);
            }
            return;
        }
        if self.search_pressed {
            self.search.drag(x, y);
            return;
        }
        if self.preview_pressed {
            if let (Some((anchor, _)), Some(at)) = (
                self.preview_sel,
                markdown::preview_hit(&self.preview_segments, x, y + self.preview_scroll),
            ) {
                self.preview_sel = Some((anchor, at));
            }
            return;
        }
        if self.editor_pressed {
            self.text.drag(x, y);
        }
    }

    fn on_press_end(&mut self, x: f32, y: f32, ctx: &mut Ctx) -> bool {
        let Some(drag) = self.tree_drag.take() else {
            return false;
        };
        if drag.dragging {
            // 最後の move から指が動いていることがあるので、離した位置で判定し直す。
            let drop = if drag.is_folder {
                self.group_reorder_at(x, y, &drag)
            } else {
                None
            };
            if let Some(drop) = drop {
                self.reorder_group(drop);
                return true;
            }
            if let Some(target) = self.drop_target_at(x, y)
                && self.can_drop(&drag.path, drag.is_folder, &target)
            {
                self.move_to_group(&drag.path, &target);
            }
            return true;
        }
        if self.tree_rect.contains(x, y) {
            if drag.is_folder {
                if !self.expanded.remove(&drag.path) {
                    self.expanded.insert(drag.path.clone());
                }
                self.current_group = Some(drag.path);
                self.save_expanded_setting();
            } else {
                self.open_memo(drag.path, true, ctx);
            }
        }
        true
    }

    fn on_hover(&mut self, x: f32, y: f32, _ctx: &mut Ctx) -> bool {
        self.over_tree = self.tree_rect.contains(x, y);
        self.over_editor = self.editor_rect.contains(x, y);
        self.tips.hover(x, y)
    }

    fn hover_tooltip(&self, p: &Painter, max_w: f32) -> Option<MeasuredTooltip> {
        measure_label(p, i18n::text(note_tip_key(self.tips.current()?)), max_w)
    }

    fn on_leave(&mut self) -> bool {
        self.tips.leave()
    }

    fn caret_rect(&self) -> Option<RectF> {
        if let Some(rect) = self.prompt.as_ref().and_then(|prompt| prompt.field.caret_rect()) {
            return Some(rect);
        }
        if let Some(rect) = self.search.caret_rect() {
            return Some(rect);
        }
        self.text.caret_rect()
    }

    fn holds_open(&self) -> bool {
        self.menu_open
            || self.picking_work_folder
            || self.prompt.is_some()
            || self.text.keys.has_keyboard()
            || self.preview_keys.has_keyboard()
            || self.search.has_keyboard()
            || self.tree_drag.is_some()
    }

    fn on_wheel(&mut self, delta: i32) -> bool {
        if self.over_tree {
            self.scroll -= delta as f32 / 120.0 * WHEEL_STEP;
        } else if self.over_editor {
            if self.preview {
                self.preview_scroll =
                    (self.preview_scroll - delta as f32 / 120.0 * WHEEL_STEP).max(0.0);
            } else {
                self.text.on_wheel(delta);
            }
        } else {
            return false;
        }
        true
    }
}

impl Drop for NotesPanel {
    fn drop(&mut self) {
        self.flush_save();
        self.release_lock();
        if self.loaded {
            self.save_settings();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_icon_button_tip_has_words_in_japanese_english_and_korean() {
        for tip in [
            NoteTip::AddWorkFolder,
            NoteTip::More,
            NoteTip::ClearSearch,
            NoteTip::NewMemo,
            NoteTip::NewGroup,
        ] {
            let label = note_tip_key(tip);
            assert!(!label.is_empty(), "{tip:?}");
            for language in [i18n::Language::Ja, i18n::Language::En, i18n::Language::Ko] {
                let text = i18n::text_in(language, label);
                assert!(!text.is_empty(), "{tip:?} {language:?}");
                assert_ne!(text, label, "{tip:?} {language:?}");
            }
        }
    }

    #[test]
    fn a_pending_save_sleeps_until_it_is_due() {
        // 800 ms save delay: one wake at the due time, not eight
        // 100 ms whole-island redraws.
        assert_eq!(save_tick_ms(true, Some(0), 800), Some(800));
        assert_eq!(save_tick_ms(true, Some(300), 800), Some(500));
        assert_eq!(save_tick_ms(true, Some(900), 800), Some(1), "overdue saves now");
        assert_eq!(save_tick_ms(false, Some(0), 800), None);
        assert_eq!(save_tick_ms(true, None, 800), None, "nothing will retry");
        // The shared poll wakes on the background tick at 45 s, not
        // with a redraw every 5 s.
        assert_eq!(due_in_ms(SHARED_POLL, Duration::ZERO), 45_000);
        assert_eq!(due_in_ms(SHARED_POLL, Duration::from_secs(44)), 1_000);
        assert_eq!(due_in_ms(SHARED_POLL, Duration::from_secs(90)), 50);
    }

    #[test]
    fn replacing_a_renamed_group_prefix_keeps_children_inside() {
        assert_eq!(replace_prefix("A/B/note.md", "A/B", "A/C"), "A/C/note.md");
        assert_eq!(replace_prefix("A/B", "A/B", "A/C"), "A/C");
        assert_eq!(replace_prefix("A/B2/note.md", "A/B", "A/C"), "A/B2/note.md");
        assert_eq!(replace_prefix("note.md", "", "A/C"), "note.md");
    }

    #[test]
    fn parents_and_ancestors_use_portable_separators() {
        assert_eq!(parent_of("A/B/note.md").as_deref(), Some("A/B"));
        assert_eq!(parent_of("note.md"), None);
        let mut p = NotesPanel::default();
        p.nodes = vec![MemoNode {
            title: "A".into(),
            name: "A".into(),
            relative_path: "A".into(),
            kind: super::super::vault::NodeKind::Group,
            is_folder: true,
            children: vec![MemoNode {
                title: "B".into(),
                name: "B".into(),
                relative_path: "A/B".into(),
                kind: super::super::vault::NodeKind::Group,
                is_folder: true,
                children: vec![],
                count: 0,
            }],
            count: 0,
        }];
        p.expand_ancestors("A/B/note.md");
        assert!(p.expanded.contains("A") && p.expanded.contains("A/B"));
    }

    fn group_node(path: &str) -> MemoNode {
        let name = path.rsplit('/').next().unwrap_or(path);
        MemoNode {
            title: name.into(),
            name: name.into(),
            relative_path: path.into(),
            kind: super::super::vault::NodeKind::Group,
            is_folder: true,
            children: vec![],
            count: 0,
        }
    }

    fn group_row(path: &str, y: f32) -> (RectF, Row) {
        (
            RectF {
                x: 0.0,
                y,
                w: 180.0,
                h: ROW_H,
            },
            Row::Group {
                path: path.into(),
                title: path.into(),
                depth: 0,
                count: 0,
                expanded: false,
            },
        )
    }

    fn folder_drag(path: &str, y: f32) -> TreeDrag {
        TreeDrag {
            path: path.into(),
            is_folder: true,
            start: (10.0, y),
            dragging: true,
            over: None,
            x: 10.0,
            y,
            grab_y: 0.0,
            grab_x: 10.0,
            reorder: None,
        }
    }

    #[test]
    fn a_group_dropped_on_the_middle_of_a_sibling_reorders() {
        let mut p = NotesPanel::default();
        p.nodes = vec![group_node("A"), group_node("B"), group_node("C")];
        p.tree_rect = RectF {
            x: 0.0,
            y: 0.0,
            w: 200.0,
            h: 200.0,
        };
        p.drawn_rows = vec![
            group_row("A", 0.0),
            group_row("B", ROW_H + ROW_GAP),
            group_row("C", 2.0 * (ROW_H + ROW_GAP)),
        ];
        let y = ROW_H + ROW_GAP + ROW_H / 2.0;
        let drag = folder_drag("A", y);
        let drop = p
            .group_reorder_at(10.0, y, &drag)
            .expect("the middle of a sibling must reorder");
        assert_eq!((drop.from, drop.to), (0, 1));
        assert_eq!(drop.line_y, 2.0 * (ROW_H + ROW_GAP));
        assert!(move_group_nodes(
            &mut p.nodes,
            &drop.parent,
            drop.from,
            drop.to
        ));
        let order: Vec<&str> = p
            .nodes
            .iter()
            .map(|node| node.relative_path.as_str())
            .collect();
        assert_eq!(order, ["B", "A", "C"]);
    }

    #[test]
    fn a_group_dropped_on_the_upper_half_of_a_sibling_goes_before_it() {
        let mut p = NotesPanel::default();
        p.nodes = vec![group_node("A"), group_node("B"), group_node("C")];
        p.tree_rect = RectF {
            x: 0.0,
            y: 0.0,
            w: 200.0,
            h: 200.0,
        };
        p.drawn_rows = vec![
            group_row("A", 0.0),
            group_row("B", ROW_H + ROW_GAP),
            group_row("C", 2.0 * (ROW_H + ROW_GAP)),
        ];
        let y = ROW_H / 4.0;
        let drag = folder_drag("C", y);
        let drop = p
            .group_reorder_at(10.0, y, &drag)
            .expect("the upper half of a sibling must reorder");
        assert_eq!((drop.from, drop.to), (2, 0));
        assert_eq!(drop.line_y, 0.0);
        assert!(move_group_nodes(
            &mut p.nodes,
            &drop.parent,
            drop.from,
            drop.to
        ));
        let order: Vec<&str> = p
            .nodes
            .iter()
            .map(|node| node.relative_path.as_str())
            .collect();
        assert_eq!(order, ["C", "A", "B"]);
    }

    #[test]
    #[ignore = "a picture for the README"]
    fn picture_notes() {
        let root =
            std::env::temp_dir().join(format!("scrollpocket2-picture-memo-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let group = vault::create_group(&root, "", "Trips").unwrap();
        let memo = vault::create_memo(&root, &group, "Hills").unwrap();
        vault::write_memo(
            &root,
            &memo,
            "# Trip to the hills\n\n- [x] Coach B, seats 14 and 15\n- [ ] Ask Mira about the guest house\n\n**Take**: torch, rain jacket, charger\n\n> The café Wi-Fi is slow before noon.\n",
        )
        .unwrap();
        let mut panel = NotesPanel::default();
        panel.settings = MemoSettings::default();
        panel.vault_root = root.clone();
        panel.reload_tree();
        panel.load_selected(memo);
        panel.preview = true;
        panel.preview_dirty = true;
        crate::ui::painter::shot::tab(PanelId::Notes, |p, area, hits| panel.draw(p, area, hits));
        let _ = std::fs::remove_dir_all(&root);
    }

    fn test_root(label: &str) -> PathBuf {
        let root = std::env::temp_dir().join(format!(
            "scrollpocket2-panel-{label}-{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        root
    }

    fn panel_with_vault(root: &std::path::Path, saved: Option<Vec<String>>) -> NotesPanel {
        let mut panel = NotesPanel::default();
        panel.settings = MemoSettings::load(root.join("Config").join("MemoSetting.yaml"));
        panel.work_folders = vec![WorkFolder {
            name: "Vault".into(),
            path: root.to_path_buf(),
            kind: super::super::workfolder::WorkFolderKind::Local,
            primary: true,
            connected: true,
        }];
        panel.work_index = 0;
        if let Some(paths) = saved {
            panel
                .settings
                .memo_expanded_groups_by_work_folder
                .insert(root.to_string_lossy().to_string(), paths);
        }
        panel
    }

    fn make_nested_memo(root: &std::path::Path) -> String {
        let group = vault::create_group(root, "", "A").unwrap();
        let nested = vault::create_group(root, &group, "B").unwrap();
        vault::create_memo(root, &nested, "Note").unwrap()
    }

    #[test]
    fn a_saved_empty_group_list_keeps_every_folder_collapsed() {
        let root = test_root("collapsed");
        let memo = make_nested_memo(&root);
        let mut panel = panel_with_vault(&root, Some(Vec::new()));
        panel.use_scope_root();
        assert_eq!(panel.selected.as_deref(), Some(memo.as_str()));
        assert!(panel.expanded.is_empty());
        assert!(panel.expanded_started);
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn restored_groups_are_not_reopened_by_the_initial_selection() {
        let root = test_root("restored");
        let memo = make_nested_memo(&root);
        let mut panel = panel_with_vault(&root, Some(vec!["A".into()]));
        panel.use_scope_root();
        assert_eq!(panel.selected.as_deref(), Some(memo.as_str()));
        assert!(panel.expanded.contains("A"));
        assert!(!panel.expanded.contains("A/B"));
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn a_work_folder_without_saved_groups_keeps_the_top_level_default() {
        let root = test_root("default");
        make_nested_memo(&root);
        let mut panel = panel_with_vault(&root, None);
        panel.use_scope_root();
        assert!(panel.expanded.contains("A"));
        assert!(!panel.expanded.contains("A/B"));
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn expanded_groups_are_saved_sorted_and_an_empty_list_is_kept() {
        let root = test_root("save");
        let mut panel = panel_with_vault(&root, None);
        panel.vault_root = root.clone();
        panel.expanded = ["B".to_string(), "A".to_string()].into_iter().collect();
        panel.save_expanded_setting();

        let key = root.to_string_lossy().to_string();
        let loaded = MemoSettings::load(root.join("Config").join("MemoSetting.yaml"));
        assert_eq!(
            loaded.memo_expanded_groups_by_work_folder.get(&key),
            Some(&vec!["A".to_string(), "B".to_string()])
        );

        panel.expanded.clear();
        panel.save_expanded_setting();
        let loaded = MemoSettings::load(root.join("Config").join("MemoSetting.yaml"));
        assert_eq!(
            loaded.memo_expanded_groups_by_work_folder.get(&key),
            Some(&Vec::new())
        );
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn groups_that_disappeared_are_dropped_from_the_saved_list() {
        let root = test_root("vanished");
        make_nested_memo(&root);
        let key = root.to_string_lossy().to_string();
        let mut panel = panel_with_vault(&root, Some(vec!["A".into(), "Gone".into()]));
        panel.use_scope_root();
        assert!(!panel.expanded.contains("Gone"));
        let loaded = MemoSettings::load(root.join("Config").join("MemoSetting.yaml"));
        assert_eq!(
            loaded.memo_expanded_groups_by_work_folder.get(&key),
            Some(&vec!["A".to_string()])
        );
        let _ = std::fs::remove_dir_all(&root);
    }
}
