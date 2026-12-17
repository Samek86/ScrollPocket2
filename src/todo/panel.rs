//! Todo タブ。グループを選び、追加・完了・削除・名前変更を行う。

use std::time::{Duration, Instant};

use chrono::{Datelike, Local, NaiveDateTime};
use windows::Win32::UI::Input::KeyboardAndMouse::{VIRTUAL_KEY, VK_ESCAPE};

use super::{Priority, TodoSetting};
use crate::events::EventSender;
use crate::i18n::{self, key};
use crate::layout::RectF;
use crate::log;
use crate::panels::{Ctx, Panel, PanelId};
use crate::popups::PopupKind;
use crate::team_sync::{self, EditLock, LockOwner, Pack, Refresh, WatchStamp};
use crate::ui::field::Field;
use crate::ui::hit::{Action, HitRegion};
use crate::ui::painter::{
    Align, Painter, TextStyle, draw_label_button, inline_icon_x, tab_chip_width_for,
    tab_chip_width_for_text,
};
use crate::ui::reorder::{self, ReorderDrag};
use crate::ui::tooltip::{IconTips, MeasuredTooltip, measure_label};

const GROUP_H: f32 = 26.0;
const SCOPE_H: f32 = 26.0;
const FIELD_H: f32 = 30.0;
const ROW_H: f32 = 28.0;
const TITLE_TEXT_SIZE: f32 = 12.0;
const META_TEXT_SIZE: f32 = 10.5;
/// Breathing room between the title or its actions and the metadata.
const META_GAP: f32 = 8.0;

/// Row height at one app-wide text size, matching the clipboard list.
fn row_h_for(scale: f32) -> f32 {
    ROW_H * scale
}

fn row_h() -> f32 {
    crate::ui::painter::scaled_row(ROW_H)
}

fn chip_width_for_text(text_width: f32) -> f32 {
    tab_chip_width_for_text(text_width, CHIP_PAD_X, CHIP_MIN_W)
}

fn chip_width_for(p: &Painter, label: &str, style: &TextStyle) -> f32 {
    tab_chip_width_for(p, label, style, CHIP_PAD_X, CHIP_MIN_W)
}

/// The part of a chip its label may use; a truncated label keeps both pads.
fn chip_label_rect(chip: RectF) -> RectF {
    RectF {
        x: chip.x + CHIP_PAD_X,
        w: (chip.w - 2.0 * CHIP_PAD_X).max(0.0),
        ..chip
    }
}

const ROW_GAP: f32 = 2.0;
const GAP: f32 = 6.0;
/// Space between the group chips and the first row.
const LIST_TOP_GAP: f32 = 10.0;
const WHEEL_STEP: f32 = 63.0;
const GROUP_ARROW: f32 = 22.0;
const GROUP_ARROW_ICON: f32 = 11.0;
const GROUP_BUTTON: f32 = 26.0;
const GROUP_BUTTON_ICON: f32 = 13.0;
const SHOW_DONE_CHECK_W: f32 = 20.0;
const SHOW_DONE_CHECK_ICON: f32 = 12.0;
/// Room on each side of the measured label in the completed-visibility button.
const SHOW_DONE_TEXT_MARGIN: f32 = 8.0;

#[derive(Clone, Copy, Debug, PartialEq)]
struct GroupActions {
    arrow_w: f32,
    arrow_icon: f32,
    button_w: f32,
    button_icon: f32,
    done_check_w: f32,
    done_icon: f32,
    done_text_margin: f32,
}

/// The group row's action sizes at one app-wide text size.
fn group_actions_for(scale: f32) -> GroupActions {
    GroupActions {
        arrow_w: GROUP_ARROW * scale,
        arrow_icon: GROUP_ARROW_ICON * scale,
        button_w: GROUP_BUTTON * scale,
        button_icon: GROUP_BUTTON_ICON * scale,
        done_check_w: SHOW_DONE_CHECK_W * scale,
        done_icon: SHOW_DONE_CHECK_ICON * scale,
        done_text_margin: SHOW_DONE_TEXT_MARGIN * scale,
    }
}

fn group_h_for(scale: f32) -> f32 {
    GROUP_H * scale
}

/// The completed-visibility button: its check column, measured label and margins.
fn show_done_width_for_text(text_width: f32, scale: f32) -> f32 {
    let actions = group_actions_for(scale);
    actions.done_check_w + text_width.max(0.0).ceil() + 2.0 * actions.done_text_margin
}

/// Padding on each side of a group or scope chip.
const CHIP_PAD_X: f32 = 12.0;
const CHIP_MIN_W: f32 = 34.0;
/// Width of one inline row action icon.
const ACTION_W: f32 = 22.0;
/// Distance from the edit icon to the delete icon.
const ACTION_STEP: f32 = 24.0;
/// Space between the title and the first action icon.
const ACTION_GAP: f32 = 6.0;
/// Both action icons, side by side.
const ACTIONS_W: f32 = ACTION_STEP + ACTION_W;
/// Glyph size inside an inline action button.
const ACTION_ICON: f32 = 12.0;
/// Breathing room at the right edge of a row.
const ROW_RIGHT_PAD: f32 = 2.0;
const DELETE_AGAIN: Duration = Duration::from_secs(3);

const GLYPH_ADD: char = '\u{E710}';
const GLYPH_EDIT: char = '\u{E70F}';
const GLYPH_DELETE: char = '\u{E74D}';
const GLYPH_BACK: char = '\u{E76B}';
const GLYPH_FORWARD: char = '\u{E76C}';
const GLYPH_BOX: char = '\u{E739}';
const GLYPH_CHECKED: char = '\u{E73A}';
const GLYPH_DONE: char = '\u{E73E}';

const OVERDUE: crate::config::Rgba = crate::config::Rgba(0xFF, 0x8A, 0x80, 0xFF);
const HIGH: crate::config::Rgba = crate::config::Rgba(0xE6, 0xC8, 0x5C, 0xFF);
const OVERDUE_ON_LIGHT: crate::config::Rgba = crate::config::Rgba(0xB3, 0x26, 0x1E, 0xFF);
const HIGH_ON_LIGHT: crate::config::Rgba = crate::config::Rgba(0x7A, 0x5A, 0x00, 0xFF);

fn overdue_color(theme: &crate::config::Theme) -> crate::config::Rgba {
    if theme.is_light() { OVERDUE_ON_LIGHT } else { OVERDUE }
}

fn high_color(theme: &crate::config::Theme) -> crate::config::Rgba {
    if theme.is_light() { HIGH_ON_LIGHT } else { HIGH }
}

#[derive(Clone, Debug, PartialEq)]
pub enum TodoAction {
    SelectGroup(String),
    GroupStep(i32),
    ToggleDoneVisible,
    AddGroup,
    RenameGroup,
    DeleteGroup,
    Write,
    Submit,
    Toggle(String),
    Edit(String),
    Delete(String),
    /// Personal list or the team's shared Todo.yaml.
    SetTeamScope(bool),
    /// Reload the shared copy, discarding unsaved team edits.
    ReloadTeam,
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum EditMode {
    AddItem,
    RenameItem(String),
    AddGroup,
    RenameGroup,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum PressEnd {
    Nothing,
    Handled,
    SelectGroup(usize),
    EditItem(usize),
    Changed,
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum TodoTip {
    ReloadTeam,
    PreviousGroup,
    NextGroup,
    DeleteGroup,
    RenameGroup,
    AddGroup,
    AddTask,
    Done,
    MarkDone,
    MarkNotDone,
    Rename,
    Delete,
}

fn todo_tip_key(tip: TodoTip) -> &'static str {
    match tip {
        TodoTip::ReloadTeam => key::TEAM_RELOAD,
        TodoTip::PreviousGroup => key::TIP_PREVIOUS_GROUP,
        TodoTip::NextGroup => key::TIP_NEXT_GROUP,
        TodoTip::DeleteGroup => key::MEMO_DELETE_GROUP,
        TodoTip::RenameGroup => key::MEMO_RENAME_GROUP,
        TodoTip::AddGroup => key::MEMO_NEW_GROUP,
        TodoTip::AddTask => key::TIP_ADD_TASK,
        TodoTip::Done => key::TODO_DONE_SHORT,
        TodoTip::MarkDone => key::TIP_MARK_DONE,
        TodoTip::MarkNotDone => key::TIP_MARK_NOT_DONE,
        TodoTip::Rename => key::MEMO_RENAME,
        TodoTip::Delete => key::MEMO_DELETE,
    }
}

pub struct TodoPanel {
    store: TodoSetting,
    personal: TodoSetting,
    team_store: Option<TodoSetting>,
    team_scope: bool,
    team_enabled: bool,
    team_root: Option<std::path::PathBuf>,
    team_display_name: String,
    /// Stamp of the shared file as last loaded or saved here; the
    /// poll worker compares against it off the UI thread.
    team_stamp_seen: Option<WatchStamp>,
    external_update: bool,
    status: String,
    /// Team edits not yet saved (a save is running, or one failed).
    pending_save: bool,
    save_in_flight: bool,
    save_again: bool,
    save_generation: u64,
    poll_generation: u64,
    poll_save_generation: u64,
    reload_after_save: bool,
    poll_in_flight: bool,
    last_poll: Instant,
    edit_lock: Option<EditLock>,
    foreign_lock: Option<LockOwner>,
    tx: Option<EventSender>,
    open: bool,
    loaded: bool,
    field: Field,
    field_rect: RectF,
    field_pressed: bool,
    mode: EditMode,
    scroll: f32,
    group_first: usize,
    list: RectF,
    over_list: bool,
    /// The row under the pointer, by item id.
    hovered: Option<String>,
    delete_group_armed: Option<Instant>,
    /// Group chips by their index in `ordered_groups()`.
    group_rects: Vec<(usize, RectF)>,
    group_area: RectF,
    group_drag: Option<ReorderDrag>,
    /// Rows by their index in `shown_items()`.
    item_rects: Vec<(usize, RectF)>,
    item_area: RectF,
    item_drag: Option<ReorderDrag>,
    /// Checkbox and inline action rectangles, where a press stays a click.
    row_icon_rects: Vec<RectF>,
    /// Due alarms waiting for the app to say them.
    popups: Vec<PopupKind>,
    /// Alarm keys already said this session (personal save failures
    /// and team alarms, whose said-state is local, not shared).
    fired_alarms: std::collections::HashSet<String>,
    last_alarm_check: Option<Instant>,
    tips: IconTips<TodoTip>,
}

impl TodoPanel {
    fn move_field(&mut self, x: f32, y: f32) {
        if self.field_pressed {
            self.field.drag(x, y);
            return;
        }
        if self.group_drag.is_some() {
            let to = self.group_drop_index_at(x, y);
            if let Some(drag) = self.group_drag.as_mut() {
                drag.follow(x, y, to);
            }
            return;
        }
        if let Some(from) = self.item_drag.map(|drag| drag.from) {
            let to = self.item_drop_index_at(from, x, y);
            if let Some(drag) = self.item_drag.as_mut() {
                drag.follow(x, y, to);
            }
        }
    }

    fn press_field(&mut self, x: f32, y: f32, ctx: &mut Ctx) -> bool {
        if !self.field_rect.contains(x, y) {
            self.field_pressed = false;
            return false;
        }
        self.field.focus(ctx.hwnd);
        self.field.press(x, y);
        self.field_pressed = true;
        true
    }
    /// A press outside the input: starts a group or item drag, and drops any
    /// field drag left over from an earlier press.
    fn start_reorder(&mut self, x: f32, y: f32) -> bool {
        self.field_pressed = false;
        if let Some(&(index, rect)) = self
            .group_rects
            .iter()
            .find(|(_, rect)| rect.contains(x, y))
        {
            self.group_drag = Some(ReorderDrag::new(index, x, y, rect));
            return true;
        }
        if !self.item_area.contains(x, y)
            || self
                .row_icon_rects
                .iter()
                .any(|rect| rect.contains(x, y))
        {
            return false;
        }
        let Some(index) = self.item_row_at(x, y) else {
            return false;
        };
        let Some((_, rect)) = self
            .item_rects
            .iter()
            .find(|(at, _)| *at == index)
            .copied()
        else {
            return false;
        };
        self.item_drag = Some(ReorderDrag::new(index, x, y, rect));
        true
    }

    /// Finishes a press without needing the UI context. The caller saves a
    /// `Changed` result and performs a click result.
    fn end_press(&mut self, x: f32, y: f32) -> PressEnd {
        self.field_pressed = false;
        if let Some(drag) = self.group_drag.take() {
            if !drag.moved {
                return self
                    .group_rects
                    .iter()
                    .find(|(_, rect)| rect.contains(x, y))
                    .map_or(PressEnd::Handled, |&(index, _)| {
                        PressEnd::SelectGroup(index)
                    });
            }
            if let Some(to) = self.group_drop_index_at(x, y)
                && self.store.reorder_groups(drag.from, to)
            {
                return PressEnd::Changed;
            }
            return PressEnd::Handled;
        }
        if let Some(drag) = self.item_drag.take() {
            if !drag.moved {
                return self
                    .item_row_at(x, y)
                    .map_or(PressEnd::Handled, PressEnd::EditItem);
            }
            let group = self.store.selected_group().to_owned();
            let show_completed = self.store.show_completed();
            if let Some(to) = self.item_drop_index_at(drag.from, x, y)
                && self
                    .store
                    .reorder_items(&group, show_completed, drag.from, to)
            {
                return PressEnd::Changed;
            }
            return PressEnd::Handled;
        }
        PressEnd::Nothing
    }

    pub fn new() -> Self {
        TodoPanel {
            store: TodoSetting::default(),
            personal: TodoSetting::default(),
            team_store: None,
            team_scope: false,
            team_enabled: false,
            team_root: None,
            team_display_name: String::new(),
            team_stamp_seen: None,
            external_update: false,
            status: String::new(),
            pending_save: false,
            save_in_flight: false,
            save_again: false,
            save_generation: 0,
            poll_generation: 0,
            poll_save_generation: 0,
            reload_after_save: false,
            poll_in_flight: false,
            last_poll: Instant::now(),
            edit_lock: None,
            foreign_lock: None,
            tx: None,
            open: false,
            loaded: false,
            field: Field::default(),
            field_rect: RectF::default(),
            field_pressed: false,
            mode: EditMode::AddItem,
            scroll: 0.0,
            group_first: 0,
            list: RectF::default(),
            over_list: false,
            hovered: None,
            group_rects: Vec::new(),
            group_area: RectF::default(),
            group_drag: None,
            item_rects: Vec::new(),
            item_area: RectF::default(),
            item_drag: None,
            row_icon_rects: Vec::new(),
            delete_group_armed: None,
            popups: Vec::new(),
            fired_alarms: load_team_alarm_state(),
            last_alarm_check: None,
            tips: IconTips::default(),
        }
    }

    fn ensure_loaded(&mut self) {
        if !self.loaded {
            self.personal = TodoSetting::load(TodoSetting::file_path());
            self.store = self.personal.clone();
            self.loaded = true;
            self.mode = EditMode::AddItem;
        }
    }

    /// Notes the team configuration without the open-tab reset, so
    /// team Todo alarms also fire while the tab is closed.
    fn note_team_config(&mut self, cfg: &crate::config::Config) {
        let enabled = cfg.team.enabled;
        let root = if enabled {
            crate::team::active_root(&cfg.team)
        } else {
            None
        };
        self.team_display_name = team_sync::display_name(&cfg.team.display_name);
        if self.team_enabled == enabled && self.team_root == root {
            return;
        }
        if self.pending_save || self.save_in_flight {
            return;
        }
        self.team_enabled = enabled;
        self.team_root = root.clone();
        let display_name = self.team_display_name.clone();
        self.team_store = root.map(|root| {
            TodoSetting::load_team(crate::team::existing_todo_file(&root), display_name)
        });
        if !self.team_enabled || self.team_store.is_none() {
            self.team_scope = false;
            if self.loaded {
                self.store = self.personal.clone();
            }
        }
    }

    /// Says due Todo alarms once, personal and team, like the first
    /// generation's 30-second reminder service.
    fn check_alarms(&mut self, cfg: &crate::config::Config) -> bool {
        self.ensure_loaded();
        self.note_team_config(cfg);
        let now = Local::now().naive_local();
        let mut said = false;
        let personal_due: Vec<_> = self
            .personal
            .due_alarms(now)
            .into_iter()
            .filter(|a| !self.fired_alarms.contains(&format!("personal:{}", a.key)))
            .collect();
        if !personal_due.is_empty() {
            let mut personal = self.personal.clone();
            for alarm in &personal_due {
                personal.mark_alarm_said(&alarm.id, &alarm.key);
                self.fired_alarms.insert(format!("personal:{}", alarm.key));
            }
            match personal.save() {
                Ok(()) => {
                    self.personal = personal;
                    if !self.team_scope {
                        self.store = self.personal.clone();
                    }
                }
                Err(e) => {
                    log::debug(&format!("keeping the Todo alarm key failed: {e}"));
                }
            }
            for alarm in personal_due {
                self.popups.push(PopupKind::Todo {
                    title: alarm.title,
                    when: format!(
                        "{} {}",
                        i18n::text(key::TODO_DUE),
                        due_text(alarm.due, true, now)
                    ),
                });
                said = true;
            }
        }
        if self.team_enabled
            && let Some(root) = self.team_root.clone()
            && !self.pending_save
            && !self.save_in_flight
        {
            let team = TodoSetting::load_team(
                crate::team::existing_todo_file(&root),
                self.team_display_name.clone(),
            );
            let team_due: Vec<_> = team
                .due_alarms(now)
                .into_iter()
                .filter(|a| !self.fired_alarms.contains(&format!("team:{}", a.key)))
                .collect();
            if !team_due.is_empty() {
                for alarm in &team_due {
                    self.fired_alarms.insert(format!("team:{}", alarm.key));
                }
                save_team_alarm_state(&self.fired_alarms);
                for alarm in team_due {
                    self.popups.push(PopupKind::Todo {
                        title: alarm.title,
                        when: format!(
                            "{} {}",
                            i18n::text(key::TODO_DUE),
                            due_text(alarm.due, true, now)
                        ),
                    });
                    said = true;
                }
            }
            if self.team_store.is_none() {
                self.team_store = Some(team);
            }
        }
        if said {
            unsafe {
                let _ = windows::Win32::System::Diagnostics::Debug::MessageBeep(
                    windows::Win32::UI::WindowsAndMessaging::MB_ICONINFORMATION,
                );
            }
        }
        said
    }

    fn save(&mut self) {
        if self.team_scope && self.team_root.is_some() {
            self.save_team();
            self.sync_active();
            return;
        }
        if let Err(e) = self.store.save() {
            log::debug(&format!("keeping the todos failed: {e}"));
        }
        // Sync after saving so the stored clone carries the new baseline;
        // on failure it still carries the unsaved edits.
        self.sync_active();
    }

    /// Saves the shared Todo.yaml on a worker: an SMB share must not
    /// stall the island, and edits made while a save runs are saved
    /// by one more pass after it. The store clone carries the
    /// baseline, so the guarded, revision-stamped write on the worker
    /// refuses a shared copy somebody else changed.
    fn save_team(&mut self) {
        if self.save_in_flight {
            // Even a change back to the loaded state must be saved
            // after the running save, which writes the state between.
            self.pending_save = true;
            self.save_again = true;
            return;
        }
        if self.store.is_clean() {
            self.pending_save = false;
            if !self.external_update {
                self.status.clear();
            }
            self.release_edit_lock_if_idle();
            return;
        }
        self.pending_save = true;
        let (Some(root), Some(tx)) = (self.team_root.clone(), self.tx.clone()) else {
            // No event route (not open): save here, as before.
            match self.store.save() {
                Ok(()) => {
                    self.pending_save = false;
                    self.status.clear();
                }
                Err(e) => self.note_save_failure(&e, None, None),
            }
            return;
        };
        self.save_in_flight = true;
        self.save_generation += 1;
        let generation = self.save_generation;
        let mut store = self.store.clone();
        let own_lock = self.edit_lock.as_ref().map(|lock| lock.owner().lock_id.clone());
        let spawned = std::thread::Builder::new()
            .name("team-todo-save".into())
            .spawn(move || {
                let result = save_team_store(&root, &mut store, own_lock.as_deref());
                let stamp = team_sync::watch_stamp(store.file());
                tx.send(crate::events::AppEvent::TeamTodoSaved {
                    root,
                    generation,
                    stamp,
                    result: result.map(Box::new),
                });
            });
        if spawned.is_err() {
            self.save_in_flight = false;
            self.status = i18n::text(key::TEAM_SAVE_FAILED).to_string();
        }
    }

    fn note_save_failure(
        &mut self,
        error: &std::io::Error,
        draft: Option<&std::path::Path>,
        lock_owner: Option<&LockOwner>,
    ) {
        self.pending_save = true;
        self.status = save_failure_text(error.kind(), draft, lock_owner);
        log::debug(&format!("keeping the team todos failed: {error}"));
    }

    /// A worker save answered. Returns whether to redraw.
    fn team_saved(
        &mut self,
        root: &std::path::Path,
        generation: u64,
        stamp: WatchStamp,
        result: Result<Box<TodoSetting>, team_sync::SaveFailure>,
    ) -> bool {
        if generation != self.save_generation || self.team_root.as_deref() != Some(root) {
            return false;
        }
        self.save_in_flight = false;
        match result {
            Ok(saved) => {
                self.team_stamp_seen = Some(stamp);
                self.external_update = false;
                if self.team_scope {
                    self.store.adopt_saved(&saved);
                }
                if let Some(team_store) = self.team_store.as_mut() {
                    team_store.adopt_saved(&saved);
                }
                if self.save_again {
                    self.save_again = false;
                    self.save_team();
                } else {
                    self.pending_save = false;
                    self.status.clear();
                }
                self.sync_active();
                self.release_edit_lock_if_idle();
                if self.reload_after_save && !self.save_in_flight {
                    self.reload_after_save = false;
                    self.reload_team_confirmed();
                }
                true
            }
            Err(failure) => {
                // Edits made while the save ran are not in the
                // worker's draft; draft the current team store so
                // they survive a reload too.
                let draft = if self.save_again {
                    self.team_store
                        .as_ref()
                        .and_then(|store| store.to_yaml().ok())
                        .and_then(|yaml| {
                            team_sync::save_conflict_draft(
                                Pack::Todo,
                                self.team_root.as_deref(),
                                &yaml,
                            )
                        })
                        .or(failure.draft.clone())
                } else {
                    failure.draft.clone()
                };
                self.save_again = false;
                let error = std::io::Error::new(failure.kind, failure.message.clone());
                self.note_save_failure(&error, draft.as_deref(), failure.lock_owner.as_ref());
                self.sync_active();
                if self.reload_after_save {
                    self.reload_after_save = false;
                    self.reload_team_confirmed();
                }
                true
            }
        }
    }

    /// Local work an auto-refresh must not overwrite.
    fn team_busy(&self) -> bool {
        self.pending_save
            || self.save_in_flight
            || self.mode != EditMode::AddItem
            || !self.field.text.is_empty()
            || self.group_drag.is_some()
            || self.item_drag.is_some()
    }

    /// Polls the shared file on a worker when due; the answer comes
    /// back as `TeamTodoRefresh`.
    fn poll_team_if_due(&mut self) {
        if !self.open
            || !self.team_enabled
            || self.team_root.is_none()
            || (self.poll_in_flight && self.last_poll.elapsed() < team_sync::POLL_TIMEOUT)
            || self.save_in_flight
            || self.last_poll.elapsed() < team_sync::POLL
        {
            return;
        }
        self.last_poll = Instant::now();
        if let Some(lock) = self.edit_lock.as_mut()
            && !lock.refresh()
            && self.status.is_empty()
        {
            // Keep the lock object: dropping it would delete the
            // file while editing continues. The save's foreign-lock
            // and baseline checks still protect the shared copy.
            self.status = i18n::text(key::TEAM_LOCKED).to_string();
        }
        let (Some(root), Some(tx)) = (self.team_root.clone(), self.tx.clone()) else {
            return;
        };
        self.poll_in_flight = true;
        self.poll_generation += 1;
        self.poll_save_generation = self.save_generation;
        let generation = self.poll_generation;
        // An external update held back while editing is reloaded as
        // soon as the editing ends, so force that check.
        let known = if self.external_update && !self.team_busy() {
            None
        } else {
            self.team_stamp_seen
        };
        let display_name = self.team_display_name.clone();
        let own_lock = self.edit_lock.as_ref().map(|lock| lock.owner().lock_id.clone());
        let spawned = std::thread::Builder::new()
            .name("team-todo-poll".into())
            .spawn(move || {
                let file = crate::team::existing_todo_file(&root);
                let stamp = team_sync::watch_stamp(&file);
                let lock_owner =
                    team_sync::foreign_lock_owner(&root, "Todo", "Todo", own_lock.as_deref());
                // A vanished shared file (deleted, or briefly missing
                // during a replace) is not an empty pack: keep the
                // last copy, like the first generation's watcher
                // ignoring deletions. A later save conflicts safely.
                let vanished =
                    stamp == WatchStamp::Missing && known != Some(WatchStamp::Missing);
                let stamp = if vanished { known.unwrap_or(stamp) } else { stamp };
                let loaded = (!vanished
                    && known != Some(stamp)
                    && stamp != WatchStamp::Unreadable)
                    .then(|| Box::new(TodoSetting::load_team(file, display_name)));
                tx.send(crate::events::AppEvent::TeamTodoRefresh {
                    root,
                    generation,
                    stamp,
                    lock_owner,
                    loaded,
                });
            });
        if spawned.is_err() {
            self.poll_in_flight = false;
        }
    }

    /// A poll answered. Returns whether to redraw.
    fn team_refreshed(
        &mut self,
        root: &std::path::Path,
        generation: u64,
        stamp: WatchStamp,
        lock_owner: Option<LockOwner>,
        loaded: Option<Box<TodoSetting>>,
    ) -> bool {
        if generation != self.poll_generation || self.team_root.as_deref() != Some(root) {
            return false;
        }
        self.poll_in_flight = false;
        if self.poll_save_generation != self.save_generation {
            // A save started after this poll; its stamp may predate
            // our own write and must not rewind the seen stamp.
            return false;
        }
        let lock_changed = self.foreign_lock != lock_owner;
        self.foreign_lock = lock_owner;
        let Some(loaded) = loaded else {
            if stamp != WatchStamp::Unreadable {
                self.team_stamp_seen = Some(stamp);
            }
            if stamp == WatchStamp::Missing {
                self.external_update = false;
            }
            // The editor who blocked our save finished: retry it.
            if lock_changed
                && self.foreign_lock.is_none()
                && self.pending_save
                && !self.save_in_flight
                && self.mode == EditMode::AddItem
            {
                self.save_team();
                self.sync_active();
                return true;
            }
            return lock_changed;
        };
        match team_sync::refresh_decision(true, self.team_busy()) {
            Refresh::Reload => {
                self.team_stamp_seen = Some(stamp);
                self.external_update = false;
                self.status.clear();
                let selected = self.store.selected_group().to_string();
                self.team_store = Some((*loaded).clone());
                if self.team_scope {
                    self.store = *loaded;
                    // Keep looking at the same group when it still exists.
                    self.store.select_group(&selected);
                    self.hovered = None;
                }
                true
            }
            Refresh::MarkExternal => {
                if !self.external_update {
                    self.external_update = true;
                    self.status =
                        i18n::text(key::TEAM_EXTERNAL_UPDATE_EDITING).to_string();
                    return true;
                }
                lock_changed
            }
            Refresh::Nothing => lock_changed,
        }
    }

    /// Takes the team edit lock before a rename-style edit, like the
    /// first generation's favourite tab lock. Another editor means
    /// read-only here, with their name in the status line.
    fn acquire_edit_lock(&mut self) -> bool {
        if !self.team_scope || self.edit_lock.is_some() {
            return true;
        }
        let Some(root) = self.team_root.clone() else {
            return true;
        };
        match EditLock::acquire(&root, "Todo", "Todo", &self.team_display_name) {
            Ok(lock) => {
                self.edit_lock = Some(lock);
                self.foreign_lock = None;
                true
            }
            Err(owner) => {
                self.status = locked_text(&owner);
                self.foreign_lock = Some(owner);
                false
            }
        }
    }

    fn release_edit_lock_if_idle(&mut self) {
        if self.mode == EditMode::AddItem && !self.pending_save && !self.save_in_flight {
            if let Some(lock) = self.edit_lock.take() {
                lock.release();
            }
        }
    }

    /// The status line at the right of the scope row.
    fn team_status_text(&self) -> String {
        if !self.status.is_empty() {
            return self.status.clone();
        }
        if self.external_update {
            return i18n::text(key::TEAM_EXTERNAL_UPDATE).to_string();
        }
        if let Some(owner) = &self.foreign_lock {
            return locked_text(owner);
        }
        if self.team_scope {
            return team_sync::status_text(&self.store.stamp());
        }
        String::new()
    }

    /// Reloads the shared copy, discarding unsaved team edits after
    /// asking. This is the way out of a conflict or a held-back
    /// external update.
    fn reload_team(&mut self, hwnd: windows::Win32::Foundation::HWND) {
        if self.team_root.is_none() {
            return;
        };
        if (self.pending_save || self.team_busy())
            && !team_sync::confirm_reload_discard(hwnd)
        {
            return;
        }
        if self.save_in_flight {
            // The worker would still write the edits being discarded;
            // reload once it answers instead.
            self.reload_after_save = true;
            return;
        }
        self.reload_team_confirmed();
    }

    fn reload_team_confirmed(&mut self) {
        let Some(root) = self.team_root.clone() else {
            return;
        };
        self.release_edit_lock_force();
        self.pending_save = false;
        self.save_again = false;
        self.external_update = false;
        self.status.clear();
        self.mode = EditMode::AddItem;
        self.field.text.clear();
        self.team_store = Some(TodoSetting::load_team(
            crate::team::existing_todo_file(&root),
            self.team_display_name.clone(),
        ));
        self.team_stamp_seen = self
            .team_store
            .as_ref()
            .map(|store| team_sync::watch_stamp(store.file()));
        if self.team_scope {
            self.store = self.team_store.clone().unwrap_or_default();
            self.hovered = None;
        }
    }

    fn release_edit_lock_force(&mut self) {
        if let Some(lock) = self.edit_lock.take() {
            lock.release();
        }
    }

    fn sync_active(&mut self) {
        if self.team_scope {
            if self.team_store.is_some() {
                self.team_store = Some(self.store.clone());
            }
        } else {
            self.personal = self.store.clone();
        }
    }
    /// The item under a point of the list, if the point is on a row.
    fn item_at(&self, x: f32, y: f32) -> Option<String> {
        if !self.list.contains(x, y) {
            return None;
        }
        let pitch = row_h() + ROW_GAP;
        let into = y - self.list.y + self.scroll;
        if into < 0.0 {
            return None;
        }
        let at = (into / pitch).floor() as usize;
        if into - at as f32 * pitch > row_h() {
            return None;
        }
        let items = self
            .store
            .shown_items(self.store.selected_group(), self.store.show_completed());
        items.get(at).map(|item| item.id().to_string())
    }

    /// Reads the shared file only while team mode is on.
    fn configure_team(&mut self, cfg: &crate::config::Config) -> bool {
        let enabled = cfg.team.enabled;
        let root = if enabled { crate::team::active_root(&cfg.team) } else { None };
        let changed = self.team_enabled != enabled || self.team_root != root;
        self.team_enabled = enabled;
        self.team_display_name = team_sync::display_name(&cfg.team.display_name);
        if changed {
            if self.pending_save {
                // Unsaved edits for the old root are dropped below;
                // keep them as a conflict draft first.
                self.sync_active();
                if let Some(yaml) = self.team_store.as_ref().and_then(|s| s.to_yaml().ok()) {
                    team_sync::save_conflict_draft(Pack::Todo, self.team_root.as_deref(), &yaml);
                }
            }
            self.reload_after_save = false;
            // In-flight polls and saves belong to the old root.
            self.poll_generation += 1;
            self.poll_in_flight = false;
            self.save_generation += 1;
            self.save_in_flight = false;
            self.pending_save = false;
            self.external_update = false;
            self.status.clear();
            self.foreign_lock = None;
            if let Some(lock) = self.edit_lock.take() {
                lock.release();
            }
        }
        self.team_root = root.clone();
        if !self.loaded {
            return changed;
        }
        self.sync_active();
        // Unsaved team edits live in the cached store; reopening must
        // not reload over them. The poll marks external changes.
        let keep = !changed
            && (self.pending_save || self.save_in_flight)
            && self.team_store.is_some();
        if !keep {
            let display_name = self.team_display_name.clone();
            self.team_store = root.map(|root| {
                TodoSetting::load_team(crate::team::existing_todo_file(&root), display_name)
            });
            self.team_stamp_seen = self
                .team_store
                .as_ref()
                .map(|store| team_sync::watch_stamp(store.file()));
            self.external_update = false;
        }
        if !self.team_enabled || self.team_store.is_none() {
            self.team_scope = false;
        }
        self.store = if self.team_scope {
            self.team_store.clone().unwrap_or_default()
        } else {
            self.personal.clone()
        };
        self.mode = EditMode::AddItem;
        self.field.text.clear();
        self.scroll = 0.0;
        self.group_first = 0;
        changed
    }

    fn draw_scope(&mut self, p: &mut Painter, r: RectF, hits: &mut Vec<HitRegion>) {
        let theme = p.theme.clone();
        let mut x = r.x;
        for (team, label) in [
            (false, i18n::text(key::PERSONAL)),
            (true, i18n::text(key::TEAM_SCOPE)),
        ] {
            let enabled = !team || self.team_store.is_some();
            let on = self.team_scope == team;
            let style = TextStyle {
                size: 11.0,
                weight: if on { 600 } else { 400 },
                color: if !enabled {
                    crate::config::Rgba(theme.subtext.0, theme.subtext.1, theme.subtext.2, 0x66)
                } else if on {
                    theme.text
                } else {
                    theme.subtext
                },
                align: Align::Center,
                ..TextStyle::default()
            };
            let w = chip_width_for(p, label, &style);
            let chip = RectF {
                x,
                y: r.y,
                w,
                h: r.h,
            };
            p.round_rect(
                chip,
                chip.h / 2.0,
                crate::config::Rgba(
                    theme.text.0,
                    theme.text.1,
                    theme.text.2,
                    if on { 0x28 } else { 0x10 },
                ),
            );
            draw_label_button(p, chip_label_rect(chip), label, &style);
            if enabled {
                hits.push(HitRegion {
                    rect: chip,
                    action: Action::Todo(TodoAction::SetTeamScope(team)),
                    drag: false,
                });
            }
            x += w + 6.0;
        }
        let mut status_right = r.x + r.w;
        if self.external_update || self.pending_save || self.foreign_lock.is_some() {
            let button = RectF {
                x: r.x + r.w - r.h,
                y: r.y,
                w: r.h,
                h: r.h,
            };
            p.icon('\u{E72C}', button, 12.0, theme.accent);
            hits.push(HitRegion {
                rect: button,
                action: Action::Todo(TodoAction::ReloadTeam),
                drag: false,
            });
            self.tips.push(button, TodoTip::ReloadTeam);
            status_right = button.x;
        }
        let status = self.team_status_text();
        if !status.is_empty() && status_right > x + 8.0 {
            let color = if self.external_update || !self.status.is_empty() {
                theme.accent
            } else {
                theme.subtext
            };
            p.text(
                &status,
                RectF {
                    x: x + 8.0,
                    y: r.y,
                    w: status_right - x - 8.0,
                    h: r.h,
                },
                &TextStyle {
                    size: 10.5,
                    color,
                    align: Align::Right,
                    ellipsis: true,
                    ..TextStyle::default()
                },
            );
        }
    }

    fn group_title(&self) -> String {
        self.store
            .groups()
            .into_iter()
            .find(|g| g.id() == self.store.selected_group())
            .map(|g| g.title().to_string())
            .unwrap_or_default()
    }

    fn start_add_task(&mut self) {
        self.mode = EditMode::AddItem;
        self.field.text.clear();
        self.release_edit_lock_if_idle();
    }

    fn submit(&mut self) {
        let text = self.field.text.clone();
        if text.trim().is_empty() {
            return;
        }
        match self.mode.clone() {
            EditMode::AddItem => {
                let group = self.store.selected_group().to_string();
                if let Some(id) = self.store.add_item(&text, &group) {
                    self.field.text.clear();
                    let shown = self.store.shown_items(&group, self.store.show_completed());
                    let at = shown.iter().position(|item| item.id() == id.as_str()).unwrap_or(0);
                    self.scroll = at as f32 * (row_h() + ROW_GAP);
                    self.save();
                }
            }
            EditMode::RenameItem(id) => {
                if self.store.rename_item(&id, &text) {
                    self.mode = EditMode::AddItem;
                    self.field.text.clear();
                    self.save();
                }
            }
            EditMode::AddGroup => {
                if let Some(id) = self.store.add_group(&text) {
                    self.mode = EditMode::AddItem;
                    self.field.text.clear();
                    self.group_first = self.store.ordered_groups().iter().position(|g| g.id() == id).unwrap_or(0);
                    self.scroll = 0.0;
                    self.save();
                }
            }
            EditMode::RenameGroup => {
                let group = self.store.selected_group().to_string();
                if self.store.rename_group(&group, &text) {
                    self.mode = EditMode::AddItem;
                    self.field.text.clear();
                    self.save();
                }
            }
        }
    }

    fn step_group(&mut self, delta: i32) {
        let groups = self.store.ordered_groups();
        if groups.is_empty() {
            return;
        }
        let at = groups.iter().position(|g| g.id() == self.store.selected_group()).unwrap_or(0) as i32;
        let next = (at + delta).rem_euclid(groups.len() as i32) as usize;
        if self.store.select_group(groups[next].id()) {
            self.group_first = next;
            self.scroll = 0.0;
            self.hovered = None;
            self.start_add_task();
            self.save();
        }
    }

    fn delete_group(&mut self) {
        if self.store.groups().len() <= 1 {
            return;
        }
        let armed = self.delete_group_armed.is_some_and(|at| at.elapsed() < DELETE_AGAIN);
        if !armed {
            self.delete_group_armed = Some(Instant::now());
            return;
        }
        self.delete_group_armed = None;
        let selected = self.store.selected_group().to_string();
        if self.store.delete_group(&selected).is_some() {
            self.start_add_task();
            self.group_first = 0;
            self.hovered = None;
            self.scroll = 0.0;
            self.save();
        }
    }

    fn draw_groups(&mut self, p: &mut Painter, r: RectF, hits: &mut Vec<HitRegion>) {
        self.group_rects.clear();
        self.group_area = r;
        let theme = p.theme.clone();
        let groups = self.store.ordered_groups();
        if groups.is_empty() {
            return;
        }
        let selected = groups.iter().position(|g| g.id() == self.store.selected_group()).unwrap_or(0);
        self.group_first = self.group_first.min(selected);

        let scale = crate::ui::painter::text_scale();
        let sizes = group_actions_for(scale);
        let done_label = i18n::text(key::TODO_DONE_SHORT);
        let done_style = TextStyle { size: 10.5, color: theme.subtext, ..TextStyle::default() };
        let done_w = show_done_width_for_text(p.text_width(done_label, &done_style), scale);
        let actions_w = done_w + 3.0 * sizes.button_w;
        let room = (r.w - actions_w - 2.0 * sizes.arrow_w - 2.0).max(0.0);
        let label = TextStyle { size: 11.0, color: theme.text, align: Align::Center, ..TextStyle::default() };
        let widths: Vec<f32> = groups
            .iter()
            .map(|g| chip_width_for(p, g.title(), &label))
            .collect();
        let mut count = fit_count(&widths, self.group_first, room);
        if selected >= self.group_first + count {
            self.group_first = selected;
            count = fit_count(&widths, self.group_first, room);
        }
        if count == 0 {
            self.group_first = selected;
            count = 1;
        }
        self.group_first = self.group_first.min(groups.len() - 1);

        let arrow = |at: f32, glyph: char, on: bool, p: &mut Painter| {
            let cell = RectF {
                x: at,
                y: r.y,
                w: sizes.arrow_w,
                h: r.h,
            };
            p.icon(
                glyph,
                cell,
                sizes.arrow_icon,
                if on {
                    theme.text
                } else {
                    crate::config::Rgba(theme.subtext.0, theme.subtext.1, theme.subtext.2, 0x55)
                },
            );
            cell
        };
        if groups.len() > 1 {
            let left = arrow(r.x, GLYPH_BACK, selected > 0, p);
            if selected > 0 {
                hits.push(HitRegion {
                    rect: left,
                    action: Action::Todo(TodoAction::GroupStep(-1)),
                    drag: false,
                });
                self.tips.push(left, TodoTip::PreviousGroup);
            }
            let right = arrow(
                r.x + sizes.arrow_w + room + 2.0,
                GLYPH_FORWARD,
                selected + 1 < groups.len(),
                p,
            );
            if selected + 1 < groups.len() {
                hits.push(HitRegion {
                    rect: right,
                    action: Action::Todo(TodoAction::GroupStep(1)),
                    drag: false,
                });
                self.tips.push(right, TodoTip::NextGroup);
            }
        }

        let mut x = r.x + sizes.arrow_w;
        for (i, group) in groups.iter().enumerate().skip(self.group_first).take(count) {
            let chip = RectF {
                x,
                y: r.y + 1.0,
                w: widths[i],
                h: r.h - 2.0,
            };
            let on = i == selected;
            let dragged = self
                .group_drag
                .is_some_and(|drag| drag.moved && drag.from == i);
            let base = if on { theme.text } else { theme.subtext };
            p.round_rect(
                chip,
                chip.h / 2.0,
                crate::config::Rgba(
                    theme.text.0,
                    theme.text.1,
                    theme.text.2,
                    if dragged { 0x08 } else if on { 0x24 } else { 0x10 },
                ),
            );
            let color = if dragged {
                crate::config::Rgba(base.0, base.1, base.2, 0x38)
            } else {
                base
            };
            draw_label_button(
                p,
                chip_label_rect(chip),
                group.title(),
                &TextStyle {
                    color,
                    weight: if on { 600 } else { 400 },
                    ..label
                },
            );
            hits.push(HitRegion {
                rect: chip,
                action: Action::Todo(TodoAction::SelectGroup(group.id().to_string())),
                drag: false,
            });
            self.group_rects.push((i, chip));
            x += chip.w + 3.0;
        }
        if let Some(drag) = self.group_drag.filter(|drag| drag.moved) {
            if let Some(to) = drag.to.filter(|to| *to != drag.from)
                && let Some((_, target)) = self
                    .group_rects
                    .iter()
                    .find(|(index, _)| *index == to)
            {
                let x = if to > drag.from {
                    target.x + target.w + 2.0
                } else {
                    target.x - 2.0
                };
                reorder::draw_insert_line_v(p, x, target.y, target.h, theme.accent);
            }
            if let Some(group) = groups.get(drag.from) {
                let ghost = RectF {
                    x: drag.x - drag.grab.0,
                    y: drag.y - drag.grab.1,
                    w: drag.size.0,
                    h: drag.size.1,
                };
                reorder::draw_ghost_box(p, ghost, ghost.h / 2.0, &theme);
                draw_label_button(
                    p,
                    chip_label_rect(ghost),
                    group.title(),
                    &TextStyle {
                        color: crate::config::Rgba(theme.text.0, theme.text.1, theme.text.2, 0xC0),
                        weight: 600,
                        ..label
                    },
                );
            }
        }

        let mut x = r.x + r.w;
        let done = RectF {
            x: x - done_w,
            y: r.y,
            w: done_w,
            h: r.h,
        };
        let check = RectF {
            x: done.x,
            w: sizes.done_check_w,
            ..done
        };
        p.icon(
            if self.store.show_completed() { GLYPH_CHECKED } else { GLYPH_BOX },
            check,
            sizes.done_icon,
            theme.subtext,
        );
        let done_text_x = check.x + check.w + sizes.done_text_margin;
        p.text(
            done_label,
            RectF { x: done_text_x, w: (done.x + done.w - done_text_x).max(0.0), ..done },
            &done_style,
        );
        hits.push(HitRegion {
            rect: done,
            action: Action::Todo(TodoAction::ToggleDoneVisible),
            drag: false,
        });
        x -= done_w;

        let buttons = [
            (GLYPH_DELETE, TodoAction::DeleteGroup, TodoTip::DeleteGroup),
            (GLYPH_EDIT, TodoAction::RenameGroup, TodoTip::RenameGroup),
            (GLYPH_ADD, TodoAction::AddGroup, TodoTip::AddGroup),
        ];
        for (glyph, action, tip) in buttons {
            x -= sizes.button_w;
            let cell = RectF {
                x,
                y: r.y,
                w: sizes.button_w,
                h: r.h,
            };
            let dangerous = action == TodoAction::DeleteGroup && self.delete_group_armed.is_some();
            let danger = overdue_color(&theme);
            if dangerous {
                p.round_rect(
                    RectF { y: cell.y + 2.0, h: cell.h - 4.0, ..cell },
                    7.0,
                    crate::config::Rgba(danger.0, danger.1, danger.2, 0x30),
                );
            }
            let enabled = action != TodoAction::DeleteGroup || groups.len() > 1;
            let color = if dangerous {
                danger
            } else if enabled {
                theme.subtext
            } else {
                crate::config::Rgba(theme.subtext.0, theme.subtext.1, theme.subtext.2, 0x55)
            };
            p.icon(glyph, cell, sizes.button_icon, color);
            if enabled {
                hits.push(HitRegion {
                    rect: cell,
                    action: Action::Todo(action),
                    drag: false,
                });
                self.tips.push(cell, tip);
            }
        }
    }

    fn draw_field(&mut self, p: &mut Painter, r: RectF, hits: &mut Vec<HitRegion>) {
        let theme = p.theme.clone();
        self.field_rect = RectF { x: r.x, w: r.w - 36.0, ..r };
        p.round_rect(
            r,
            r.h / 2.0,
            crate::config::Rgba(
                theme.text.0,
                theme.text.1,
                theme.text.2,
                if self.field.active() { 0x22 } else { 0x12 },
            ),
        );
        p.icon(
            if self.mode == EditMode::AddItem { GLYPH_ADD } else { GLYPH_EDIT },
            RectF { x: r.x + 7.0, w: 18.0, ..r },
            11.0,
            theme.accent,
        );
        let hint = match &self.mode {
            EditMode::AddItem => key::TODO_ADD_HINT,
            EditMode::RenameItem(_) => key::TODO_RENAME_HINT,
            EditMode::AddGroup => key::TODO_ADD_GROUP_HINT,
            EditMode::RenameGroup => key::TODO_RENAME_GROUP_HINT,
        };
        self.field.draw(
            p,
            RectF {
                x: r.x + 30.0,
                w: r.w - 66.0,
                ..r
            },
            i18n::text(hint),
            12.0,
        );
        hits.push(HitRegion {
            rect: RectF { x: r.x, w: r.w - 36.0, ..r },
            action: Action::Todo(TodoAction::Write),
            drag: false,
        });
        let submit = RectF {
            x: r.x + r.w - 32.0,
            w: 26.0,
            ..r
        };
        p.icon(
            if self.mode == EditMode::AddItem {
                GLYPH_ADD
            } else {
                GLYPH_DONE
            },
            submit,
            12.0,
            theme.accent,
        );
        hits.push(HitRegion {
            rect: submit,
            action: Action::Todo(TodoAction::Submit),
            drag: false,
        });
        self.tips.push(
            submit,
            if self.mode == EditMode::AddItem {
                TodoTip::AddTask
            } else {
                TodoTip::Done
            },
        );
    }

    fn draw_list(
        &mut self,
        p: &mut Painter,
        r: RectF,
        hits: &mut Vec<HitRegion>,
        now: NaiveDateTime,
    ) {
        self.item_rects.clear();
        self.row_icon_rects.clear();
        self.item_area = r;
        self.list = r;
        let theme = p.theme.clone();
        let overdue_tint = overdue_color(&theme);
        let high_tint = high_color(&theme);
        let items = self.store.shown_items(self.store.selected_group(), self.store.show_completed());
        if items.is_empty() {
            self.scroll = 0.0;
            p.text(
                i18n::text(key::TODO_EMPTY),
                RectF { h: 20.0, ..r },
                &TextStyle { size: 12.0, color: theme.subtext, ..TextStyle::default() },
            );
            return;
        }
        let all = items.len() as f32 * (row_h() + ROW_GAP) - ROW_GAP;
        self.scroll = self.scroll.min((all - r.h).max(0.0)).max(0.0);
        p.push_clip(r);
        for (i, item) in items.iter().enumerate() {
            let row = RectF { y: r.y + i as f32 * (row_h() + ROW_GAP) - self.scroll, h: row_h(), ..r };
            if row.y + row.h <= r.y || row.y >= r.y + r.h {
                continue;
            }
            self.item_rects.push((i, row));
            let dragged = self
                .item_drag
                .is_some_and(|drag| drag.moved && drag.from == i);
            let overdue = item.is_overdue_at(now);
            let editing = matches!(&self.mode, EditMode::RenameItem(id) if id == item.id());
            if overdue {
                p.round_rect(
                    row,
                    7.0,
                    crate::config::Rgba(overdue_tint.0, overdue_tint.1, overdue_tint.2, 0x12),
                );
            } else if editing {
                p.round_rect(
                    row,
                    7.0,
                    crate::config::Rgba(theme.accent.0, theme.accent.1, theme.accent.2, 0x18),
                );
            }
            if dragged {
                p.round_rect(
                    row,
                    7.0,
                    crate::config::Rgba(theme.text.0, theme.text.1, theme.text.2, 0x08),
                );
            }
            let done = item.status();
            let mut title_color = if done { theme.subtext } else { theme.text };
            if dragged {
                title_color = crate::config::Rgba(title_color.0, title_color.1, title_color.2, 0x38);
            }
            let hovered = self.hovered.as_deref() == Some(item.id());
            let title_style = TextStyle {
                size: TITLE_TEXT_SIZE,
                weight: if done { 400 } else { 500 },
                color: title_color,
                ..TextStyle::default()
            };
            // Metadata shares the title's line, against the right edge.
            let mut parts = Vec::new();
            match item.priority() {
                Priority::High => parts.push(i18n::text(key::TODO_PRIORITY_HIGH).to_string()),
                Priority::Low => parts.push(i18n::text(key::TODO_PRIORITY_LOW).to_string()),
                Priority::Normal => {}
            }
            if let Some(due) = item.due() {
                let mut text = format!("{} {}", i18n::text(key::TODO_DUE), due_text(due, item.has_due_time(), now));
                if overdue {
                    text.push_str(" · ");
                    text.push_str(i18n::text(key::TODO_OVERDUE));
                }
                parts.push(text);
            }
            let meta_text = parts.join(" · ");
            let meta_color = if overdue {
                overdue_tint
            } else {
                match item.priority() {
                    Priority::High => high_tint,
                    Priority::Low => theme.subtext,
                    Priority::Normal => theme.subtext,
                }
            };
            let meta_style = TextStyle { size: META_TEXT_SIZE, color: meta_color, ..TextStyle::default() };
            let meta_measured = if meta_text.is_empty() {
                0.0
            } else {
                p.text_width(&meta_text, &meta_style)
            };
            let full = title_line(row);
            let available = title_room_with_meta_for(row.w, meta_measured, hovered);
            let title = RectF { w: available, ..full };
            let measured = if done || hovered {
                p.text_width(item.title(), &title_style)
            } else {
                0.0
            };
            // The checkbox shares the row's vertical centre.
            let box_rect = checkbox_rect(row);
            p.icon(
                if done { GLYPH_CHECKED } else { GLYPH_BOX },
                box_rect,
                13.0,
                if done { theme.accent } else { theme.subtext },
            );
            if let Some(visible) = clip_rect(box_rect, r) {
                self.row_icon_rects.push(visible);
                hits.push(HitRegion {
                    rect: visible,
                    action: Action::Todo(TodoAction::Toggle(item.id().to_string())),
                    drag: false,
                });
                self.tips.push(
                    visible,
                    if done {
                        TodoTip::MarkNotDone
                    } else {
                        TodoTip::MarkDone
                    },
                );
            }

            p.text(item.title(), title, &title_style);
            if done
                && let Some(line) = strikethrough_rect(title, measured)
            {
                p.round_rect(line, 0.5, title_color);
            }

            // The row edits on click, but never through the inline icons.
            let icons_x = if hovered {
                Some(inline_icon_x(title.x, measured, available, ACTION_GAP))
            } else {
                None
            };
            let left_end = icons_x.unwrap_or(row.x + row.w);
            if let Some(visible) = clip_rect(
                RectF { x: row.x + 28.0, w: (left_end - (row.x + 28.0)).max(0.0), ..row },
                r,
            ) {
                hits.push(HitRegion {
                    rect: visible,
                    action: Action::Todo(TodoAction::Edit(item.id().to_string())),
                    drag: false,
                });
            }
            if let Some(x) = icons_x {
                let right = x + ACTIONS_W;
                if let Some(visible) = clip_rect(
                    RectF { x: right, w: (row.x + row.w - right).max(0.0), ..row },
                    r,
                ) {
                    hits.push(HitRegion {
                        rect: visible,
                        action: Action::Todo(TodoAction::Edit(item.id().to_string())),
                        drag: false,
                    });
                }
            }

            if !meta_text.is_empty() {
                p.text(
                    &meta_text,
                    meta_line(row, meta_measured, hovered),
                    &meta_style,
                );
            }

            if let Some(x) = icons_x {
                let edit = action_face(row, x);
                let delete = action_face(row, x + ACTION_STEP);
                p.round_rect(
                    edit,
                    6.0,
                    crate::config::Rgba(theme.text.0, theme.text.1, theme.text.2, 0x10),
                );
                p.round_rect(
                    delete,
                    6.0,
                    crate::config::Rgba(theme.text.0, theme.text.1, theme.text.2, 0x10),
                );
                p.icon(GLYPH_EDIT, edit, ACTION_ICON, theme.subtext);
                p.icon(GLYPH_DELETE, delete, ACTION_ICON, theme.subtext);
                if let Some(visible) = clip_rect(edit, r) {
                    self.row_icon_rects.push(visible);
                    hits.push(HitRegion {
                        rect: visible,
                        action: Action::Todo(TodoAction::Edit(item.id().to_string())),
                        drag: false,
                    });
                    self.tips.push(visible, TodoTip::Rename);
                }
                if let Some(visible) = clip_rect(delete, r) {
                    self.row_icon_rects.push(visible);
                    hits.push(HitRegion {
                        rect: visible,
                        action: Action::Todo(TodoAction::Delete(item.id().to_string())),
                        drag: false,
                    });
                    self.tips.push(visible, TodoTip::Delete);
                }
            }
        }
        if let Some(drag) = self.item_drag.filter(|drag| drag.moved) {
            if let Some(to) = drag.to.filter(|to| *to != drag.from)
                && let Some((_, target)) = self
                    .item_rects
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
            if let Some(item) = items.get(drag.from) {
                let ghost = RectF {
                    x: drag.x - drag.grab.0,
                    y: drag.y - drag.grab.1,
                    w: drag.size.0,
                    h: drag.size.1,
                };
                reorder::draw_ghost_box(p, ghost, 7.0, &theme);
                let title = title_line(ghost);
                let base = if item.status() { theme.subtext } else { theme.text };
                let style = TextStyle {
                    size: TITLE_TEXT_SIZE,
                    weight: if item.status() { 400 } else { 500 },
                    color: crate::config::Rgba(base.0, base.1, base.2, 0xC0),
                    ..TextStyle::default()
                };
                p.text(item.title(), title, &style);
                if item.status()
                    && let Some(line) = strikethrough_rect(title, p.text_width(item.title(), &style))
                {
                    p.round_rect(line, 0.5, style.color);
                }
            }
        }
        p.pop_clip();
    }
    fn group_drop_index_at(&self, x: f32, y: f32) -> Option<usize> {
        if !self.group_area.contains(x, y) {
            return None;
        }
        let rects: Vec<RectF> = self.group_rects.iter().map(|(_, rect)| *rect).collect();
        let at = reorder::nearest_slot(&rects, x, y, true)?;
        self.group_rects.get(at).map(|(index, _)| *index)
    }

    /// The drop slot for the item dragged from `from`. The caller passes
    /// `from` because on release the drag has already been taken out.
    fn item_drop_index_at(&self, from: usize, x: f32, y: f32) -> Option<usize> {
        if !self.item_area.contains(x, y) {
            return None;
        }
        let items = self
            .store
            .shown_items(self.store.selected_group(), self.store.show_completed());
        let status = items.get(from)?.status();
        let rects: Vec<RectF> = self.item_rects.iter().map(|(_, rect)| *rect).collect();
        let at = reorder::nearest_slot(&rects, x, y, false)?;
        let target = self.item_rects.get(at).map(|(index, _)| *index)?;
        (items.get(target)?.status() == status).then_some(target)
    }

    fn item_row_at(&self, x: f32, y: f32) -> Option<usize> {
        if !self.item_area.contains(x, y) {
            return None;
        }
        self.item_rects
            .iter()
            .find(|(_, rect)| rect.contains(x, y))
            .map(|(index, _)| *index)
    }

    fn select_group_at(&mut self, index: usize) {
        let groups = self.store.ordered_groups();
        let Some(group) = groups.get(index) else {
            return;
        };
        if self.store.select_group(group.id()) {
            self.scroll = 0.0;
            self.hovered = None;
            self.start_add_task();
            self.save();
        }
    }

    fn edit_item_at(&mut self, index: usize, ctx: &mut Ctx) {
        let items = self
            .store
            .shown_items(self.store.selected_group(), self.store.show_completed());
        let Some(item) = items.get(index) else {
            return;
        };
        let (id, title) = (item.id().to_string(), item.title().to_string());
        if !self.acquire_edit_lock() {
            return;
        }
        self.mode = EditMode::RenameItem(id);
        self.field.text = title;
        self.field.focus(ctx.hwnd);
    }
}

fn fit_count(widths: &[f32], first: usize, room: f32) -> usize {
    let mut used = 0.0;
    let mut count = 0;
    for width in widths.iter().skip(first) {
        let next = if count == 0 { *width } else { used + 3.0 + *width };
        if next > room {
            break;
        }
        used = next;
        count += 1;
    }
    count
}

/// The title's width on a row: everything right of the checkbox.
fn title_room(row_w: f32) -> f32 {
    (row_w - 30.0 - ROW_RIGHT_PAD).max(0.0)
}

/// The metadata width that fits beside the title. On a hovered row the
/// actions are reserved first, so a long metadata line is truncated rather
/// than allowed to run under the action buttons.
fn meta_width_for(row_w: f32, measured: f32, hovered: bool) -> f32 {
    let room = title_room(row_w);
    let measured = measured.max(0.0).min(room);
    if !hovered || measured == 0.0 {
        return measured;
    }
    let action_room = META_GAP + ACTION_GAP + ACTIONS_W;
    measured.min((room - action_room).max(0.0))
}

/// The title's width after the measured metadata and, on a hovered row, the
/// two action buttons have taken their place on the right.
fn title_room_with_meta_for(row_w: f32, meta_measured: f32, hovered: bool) -> f32 {
    let meta = meta_width_for(row_w, meta_measured, hovered);
    let meta_room = if meta > 0.0 { meta + META_GAP } else { 0.0 };
    let room = (title_room(row_w) - meta_room).max(0.0);
    if hovered {
        (room - ACTION_GAP - ACTIONS_W).max(0.0)
    } else {
        room
    }
}

/// The title's width on the hovered row, leaving room for both icons.
fn title_room_with_actions_for(row_w: f32, meta_measured: f32) -> f32 {
    title_room_with_meta_for(row_w, meta_measured, true)
}

fn title_line_for(row: RectF, scale: f32) -> RectF {
    RectF {
        x: row.x + 30.0,
        y: row.y,
        w: title_room(row.w),
        h: row_h_for(scale),
    }
}

/// The title line narrowed for the metadata and, while hovered, the icons.
fn title_line_fitted_for(row: RectF, scale: f32, meta_measured: f32, hovered: bool) -> RectF {
    RectF {
        w: title_room_with_meta_for(row.w, meta_measured, hovered),
        ..title_line_for(row, scale)
    }
}

fn title_line(row: RectF) -> RectF {
    title_line_for(row, crate::ui::painter::text_scale())
}

/// Metadata shares the title's line and sits against the right edge, like
/// the clipboard's time column.
fn meta_line_for(row: RectF, scale: f32, meta_measured: f32, hovered: bool) -> RectF {
    let title = title_line_for(row, scale);
    let w = meta_width_for(row.w, meta_measured, hovered);
    RectF {
        x: title.x + title_room(row.w) - w,
        y: title.y,
        w,
        h: title.h,
    }
}

fn meta_line(row: RectF, meta_measured: f32, hovered: bool) -> RectF {
    meta_line_for(
        row,
        crate::ui::painter::text_scale(),
        meta_measured,
        hovered,
    )
}

/// A one-DIP line through the vertical centre of `title`, no wider than the
/// text that is actually visible.
fn strikethrough_rect(title: RectF, measured: f32) -> Option<RectF> {
    let w = measured.min(title.w).max(0.0);
    (w > 0.0).then_some(RectF {
        x: title.x,
        y: title.y + (title.h - 1.0) / 2.0,
        w,
        h: 1.0,
    })
}

/// An inline action button, vertically centred like the clipboard's.
fn action_face_for(row: RectF, x: f32, scale: f32) -> RectF {
    let line = title_line_for(row, scale);
    let h = (line.h - 6.0).max(0.0);
    RectF {
        x,
        y: line.y + (line.h - h) / 2.0,
        w: ACTION_W,
        h,
    }
}

fn action_face(row: RectF, x: f32) -> RectF {
    action_face_for(row, x, crate::ui::painter::text_scale())
}

fn checkbox_rect_for(row: RectF, scale: f32) -> RectF {
    RectF { x: row.x + 1.0, w: 26.0, ..title_line_for(row, scale) }
}

fn checkbox_rect(row: RectF) -> RectF {
    checkbox_rect_for(row, crate::ui::painter::text_scale())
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

fn due_text(due: NaiveDateTime, has_time: bool, now: NaiveDateTime) -> String {
    let date = if due.year() == now.year() {
        due.format("%m/%d").to_string()
    } else {
        due.format("%Y/%m/%d").to_string()
    };
    if has_time {
        format!("{date} {}", due.format("%H:%M"))
    } else {
        date
    }
}

/// The worker half of a team Todo save.
fn save_team_store(
    root: &std::path::Path,
    store: &mut TodoSetting,
    own_lock: Option<&str>,
) -> Result<TodoSetting, team_sync::SaveFailure> {
    let yaml = store.to_yaml().ok();
    team_sync::save_with_lock_check(root, Pack::Todo, "Todo", own_lock, yaml, || store.save())?;
    Ok(store.clone())
}

fn locked_text(owner: &LockOwner) -> String {
    team_sync::locked_text(owner)
}

fn save_failure_text(
    kind: std::io::ErrorKind,
    draft: Option<&std::path::Path>,
    lock_owner: Option<&LockOwner>,
) -> String {
    team_sync::save_failure_text(kind, draft, lock_owner)
}

impl Panel for TodoPanel {
    fn id(&self) -> PanelId {
        PanelId::Todo
    }

    fn on_open(&mut self, ctx: &mut Ctx) {
        self.open = true;
        self.tx = Some(ctx.tx.clone());
        self.last_poll = Instant::now() - team_sync::POLL;
        if !self.loaded {
            self.personal = TodoSetting::load(TodoSetting::file_path());
            self.store = self.personal.clone();
            self.loaded = true;
            self.mode = EditMode::AddItem;
        }
        self.configure_team(ctx.cfg);
    }

    fn on_close(&mut self, _ctx: &mut Ctx) {
        self.open = false;
        // Polling stops while closed, so the heartbeat would too;
        // never leak the lock. Pending edits stay in memory and the
        // save checks still protect them.
        self.release_edit_lock_force();
        self.field.release();
        self.field.text.clear();
        self.mode = EditMode::AddItem;
        self.delete_group_armed = None;
        self.hovered = None;
        self.over_list = false;
    }

    fn draw(&mut self, p: &mut Painter, area: RectF, hits: &mut Vec<HitRegion>) {
        self.tips.clear();
        if self.delete_group_armed.is_some_and(|at| at.elapsed() >= DELETE_AGAIN) {
            self.delete_group_armed = None;
        }
        let now = Local::now().naive_local();
        let area = if self.team_enabled {
            self.draw_scope(p, RectF { h: SCOPE_H, ..area }, hits);
            RectF {
                y: area.y + SCOPE_H + GAP,
                h: (area.h - SCOPE_H - GAP).max(0.0),
                ..area
            }
        } else {
            area
        };
        let group_h = group_h_for(crate::ui::painter::text_scale());
        let groups = RectF { h: group_h, ..area };
        let field = RectF { y: area.y + area.h - FIELD_H, h: FIELD_H, ..area };
        let list = RectF {
            y: area.y + group_h + LIST_TOP_GAP,
            h: (area.h - group_h - FIELD_H - LIST_TOP_GAP - GAP).max(0.0),
            ..area
        };
        self.draw_groups(p, groups, hits);
        self.draw_list(p, list, hits, now);
        self.draw_field(p, field, hits);
    }

    fn on_press(&mut self, x: f32, y: f32, ctx: &mut Ctx) -> bool {
        if self.field_rect.contains(x, y) {
            return self.press_field(x, y, ctx);
        }
        self.start_reorder(x, y)
    }

    fn on_press_end(&mut self, x: f32, y: f32, ctx: &mut Ctx) -> bool {
        self.field_pressed = false;
        match self.end_press(x, y) {
            PressEnd::Nothing => false,
            PressEnd::Handled => true,
            PressEnd::SelectGroup(index) => {
                self.select_group_at(index);
                true
            }
            PressEnd::EditItem(index) => {
                self.edit_item_at(index, ctx);
                true
            }
            PressEnd::Changed => {
                self.save();
                true
            }
        }
    }

    fn on_action(&mut self, action: &Action, ctx: &mut Ctx) -> bool {
        let Action::Todo(action) = action else {
            return false;
        };
        match action {
            TodoAction::SelectGroup(id) => {
                if self.store.select_group(id) {
                    self.scroll = 0.0;
                    self.hovered = None;
                    self.start_add_task();
                    self.save();
                }
            }
            TodoAction::GroupStep(delta) => self.step_group(*delta),
            TodoAction::ToggleDoneVisible => {
                self.store.set_show_completed(!self.store.show_completed());
                self.scroll = 0.0;
                self.hovered = None;
                self.save();
            }
            TodoAction::AddGroup => {
                if !self.acquire_edit_lock() {
                    return true;
                }
                self.mode = EditMode::AddGroup;
                self.field.text.clear();
                self.field.focus(ctx.hwnd);
            }
            TodoAction::RenameGroup => {
                if !self.acquire_edit_lock() {
                    return true;
                }
                self.mode = EditMode::RenameGroup;
                self.field.text = self.group_title();
                self.field.focus(ctx.hwnd);
            }
            TodoAction::DeleteGroup => self.delete_group(),
            TodoAction::Write => self.field.focus(ctx.hwnd),
            TodoAction::Submit => self.submit(),
            TodoAction::Toggle(id) => {
                if self.store.toggle_item(id) {
                    self.save();
                }
            }
            TodoAction::Edit(id) => {
                if !self.acquire_edit_lock() {
                    return true;
                }
                if let Some(title) = self.store.item(id).map(|item| item.title().to_string()) {
                    self.mode = EditMode::RenameItem(id.clone());
                    self.field.text = title;
                    self.field.focus(ctx.hwnd);
                }
            }
            TodoAction::Delete(id) => {
                if self.store.delete_item(id) {
                    if self.hovered.as_deref() == Some(id.as_str()) {
                        self.hovered = None;
                    }
                    if matches!(&self.mode, EditMode::RenameItem(editing) if editing == id) {
                        self.start_add_task();
                    }
                    self.save();
                }
            }
            TodoAction::ReloadTeam => self.reload_team(ctx.hwnd),
            TodoAction::SetTeamScope(team) => {
                if *team && self.team_store.is_none() {
                    return true;
                }
                self.sync_active();
                self.release_edit_lock_force();
                self.mode = EditMode::AddItem;
                self.team_scope = *team;
                self.store = if self.team_scope {
                    self.team_store.clone().unwrap_or_default()
                } else {
                    self.personal.clone()
                };
                self.hovered = None;
                self.mode = EditMode::AddItem;
                self.field.text.clear();
                self.scroll = 0.0;
                self.group_first = 0;
            }
        }
        true
    }

    fn on_event(&mut self, event: &crate::events::AppEvent, ctx: &mut Ctx) -> bool {
        match event {
            crate::events::AppEvent::TimerTick => {
                if self.open {
                self.poll_team_if_due();
                }
                let now = Instant::now();
                if self
                    .last_alarm_check
                    .is_some_and(|at| now.duration_since(at) < Duration::from_secs(30))
                {
                    return false;
                }
                self.last_alarm_check = Some(now);
                self.check_alarms(ctx.cfg)
            }
            crate::events::AppEvent::TeamTodoRefresh {
                root,
                generation,
                stamp,
                lock_owner,
                loaded,
            } => self.team_refreshed(
                root,
                *generation,
                *stamp,
                lock_owner.clone(),
                loaded.clone(),
            ),
            crate::events::AppEvent::TeamTodoSaved {
                root,
                generation,
                stamp,
                result,
            } => self.team_saved(root, *generation, *stamp, result.clone()),
            crate::events::AppEvent::ConfigChanged if self.open => self.configure_team(ctx.cfg),
            crate::events::AppEvent::AddTodoFromMemo { title } => {
                if !self.loaded {
                    self.personal = TodoSetting::load(TodoSetting::file_path());
                    self.store = self.personal.clone();
                    self.loaded = true;
                    self.mode = EditMode::AddItem;
                }
                let title = title.trim();
                if title.is_empty() {
                    return false;
                }
                let group = self.store.selected_group().to_string();
                let Some(id) = self.store.add_item(title, &group) else {
                    return false;
                };
                let shown = self.store.shown_items(&group, self.store.show_completed());
                let at = shown.iter().position(|item| item.id() == id).unwrap_or(0);
                self.scroll = at as f32 * (row_h() + ROW_GAP);
                self.save();
                true
            }
            _ => false,
        }
    }

    fn on_char(&mut self, c: char, ctx: &mut Ctx) -> bool {
        if !self.field.active() {
            return false;
        }
        match c {
            '\r' => self.submit(),
            '\u{1b}' => {
                if !self.field.text.is_empty() || self.mode != EditMode::AddItem {
                    self.start_add_task();
                } else {
                    self.field.release();
                }
            }
            c => self.field.on_char(c, ctx.hwnd),
        }
        true
    }

    fn on_key(&mut self, key: VIRTUAL_KEY, _ctx: &mut Ctx) -> bool {
        if key == VK_ESCAPE {
            let had_drag = self.group_drag.take().is_some() | self.item_drag.take().is_some();
            if had_drag {
                return true;
            }
        }
        self.field.active() && self.field.on_key(key)
    }

    fn on_press_move(&mut self, x: f32, y: f32) {
        self.move_field(x, y);
    }

    fn hover_tooltip(&self, p: &Painter, max_w: f32) -> Option<MeasuredTooltip> {
        measure_label(p, i18n::text(todo_tip_key(self.tips.current()?)), max_w)
    }

    fn on_hover(&mut self, x: f32, y: f32, _ctx: &mut Ctx) -> bool {
        self.over_list = self.list.contains(x, y);
        let hovered = self.item_at(x, y);
        let tips = self.tips.hover(x, y);
        if hovered == self.hovered {
            return tips;
        }
        self.hovered = hovered;
        true
    }

    fn on_leave(&mut self) -> bool {
        self.over_list = false;
        let tip = self.tips.leave();
        self.hovered.take().is_some() || tip
    }

    fn on_wheel(&mut self, delta: i32) -> bool {
        if !self.over_list {
            return false;
        }
        self.scroll -= delta as f32 / 120.0 * WHEEL_STEP;
        true
    }

    fn caret_rect(&self) -> Option<RectF> {
        self.field.caret_rect()
    }

    fn holds_open(&self) -> bool {
        self.group_drag.is_some() || self.item_drag.is_some() || self.field.has_keyboard()
    }

    fn tick_ms(&self) -> Option<u32> {
        if self.delete_group_armed.is_some() {
            Some(250)
        } else {
            Some(60_000)
        }
    }

    fn background_tick_ms(&self) -> Option<u32> {
        // The shared-file poll while open in team mode, and the
        // 30-second Todo alarm check (the first generation's
        // interval) whether the tab is open or not.
        let poll = (self.open && self.team_enabled && self.team_root.is_some())
            .then_some(team_sync::POLL.as_millis() as u32);
        match poll {
            Some(ms) => Some(ms.min(30_000)),
            None => Some(30_000),
        }
    }

    fn take_popups(&mut self) -> Vec<PopupKind> {
        std::mem::take(&mut self.popups)
    }
}

/// Local said-state for team Todo alarms. The shared file never
/// carries it; this is one user's "already told me".
fn team_alarm_state_file() -> std::path::PathBuf {
    crate::config::data_dir()
        .join("Config")
        .join("TodoAlarmState.json")
}

fn load_team_alarm_state() -> std::collections::HashSet<String> {
    let keys: Vec<String> = crate::kept::load(&team_alarm_state_file());
    keys.into_iter().collect()
}

fn save_team_alarm_state(fired: &std::collections::HashSet<String>) {
    let mut keys: Vec<String> = fired
        .iter()
        .filter(|k| k.starts_with("team:"))
        .cloned()
        .collect();
    keys.sort();
    if keys.len() > 200 {
        keys.drain(..keys.len() - 200);
    }
    if let Err(e) = crate::kept::save(&team_alarm_state_file(), &keys) {
        log::debug(&format!("keeping the team Todo alarm state failed: {e}"));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_icon_button_tip_has_words_in_japanese_english_and_korean() {
        for tip in [
            TodoTip::ReloadTeam,
            TodoTip::PreviousGroup,
            TodoTip::NextGroup,
            TodoTip::DeleteGroup,
            TodoTip::RenameGroup,
            TodoTip::AddGroup,
            TodoTip::AddTask,
            TodoTip::Done,
            TodoTip::MarkDone,
            TodoTip::MarkNotDone,
            TodoTip::Rename,
            TodoTip::Delete,
        ] {
            let label = todo_tip_key(tip);
            assert!(!label.is_empty(), "{tip:?}");
            for language in [i18n::Language::Ja, i18n::Language::En, i18n::Language::Ko] {
                let text = i18n::text_in(language, label);
                assert!(!text.is_empty(), "{tip:?} {language:?}");
                assert_ne!(text, label, "{tip:?} {language:?}");
            }
        }
    }

    #[test]
    fn checkbox_and_item_text_have_the_same_vertical_centre() {
        for scale in [0.9, 1.0, 1.3] {
            for y in [0.0, 33.0, 100.5] {
                let row = RectF {
                    x: 10.0,
                    y,
                    w: 500.0,
                    h: row_h_for(scale),
                };
                let title = title_line_for(row, scale);
                let checkbox = checkbox_rect_for(row, scale);
                let action = action_face_for(row, 200.0, scale);
                assert_eq!(title.y, checkbox.y);
                assert_eq!(title.h, checkbox.h);
                assert_eq!(title.y + title.h / 2.0, checkbox.y + checkbox.h / 2.0);
                assert_eq!(action.h, title.h - 6.0);
                assert_eq!(title.y + title.h / 2.0, action.y + action.h / 2.0);
            }
        }
    }

    #[test]
    fn row_density_matches_the_clipboard_list() {
        // Clipboard: 28 DIP rows following the text size, 2 DIP apart,
        // 12 DIP text with 10.5 DIP metadata.
        assert_eq!(ROW_H, 28.0);
        assert_eq!(ROW_GAP, 2.0);
        assert_eq!(TITLE_TEXT_SIZE, 12.0);
        assert_eq!(META_TEXT_SIZE, 10.5);
        for scale in [0.9, 1.0, 1.3] {
            assert!((row_h_for(scale) - 28.0 * scale).abs() < 0.001);
        }
    }

    #[test]
    fn title_and_meta_share_one_line_without_overlapping() {
        for scale in [0.9, 1.0, 1.3] {
            let row = RectF {
                x: 10.0,
                y: 20.0,
                w: 500.0,
                h: row_h_for(scale),
            };
            let meta = meta_line_for(row, scale, 80.0, false);
            let title = title_line_fitted_for(row, scale, 80.0, false);
            assert_eq!(title.y, row.y);
            assert_eq!(title.h, row.h);
            assert_eq!(meta.y, title.y);
            assert_eq!(meta.h, title.h);
            assert_eq!(meta.x + meta.w, row.x + row.w - ROW_RIGHT_PAD);
            assert!(title.x + title.w + META_GAP <= meta.x + 0.001);
            // Hovered: the actions fit between the title and the metadata.
            let hovered_title = title_line_fitted_for(row, scale, 80.0, true);
            let actions_end = hovered_title.x + hovered_title.w + ACTION_GAP + ACTIONS_W;
            assert!(actions_end + META_GAP <= meta.x + 0.001);
        }
    }

    #[test]
    fn chip_labels_keep_their_padding_when_the_width_is_capped() {
        assert_eq!(chip_width_for_text(20.0), 46.0);
        let wide = chip_width_for_text(1_000.0);
        assert_eq!(wide, crate::ui::painter::TAB_CHIP_MAX_W);
        let chip = RectF {
            x: 5.0,
            y: 0.0,
            w: wide,
            h: GROUP_H,
        };
        let label = chip_label_rect(chip);
        assert_eq!(label.x - chip.x, CHIP_PAD_X);
        assert!((chip.x + chip.w - label.x - label.w - CHIP_PAD_X).abs() < 0.001);
    }

    #[test]
    fn group_actions_have_roomier_base_sizes() {
        let actions = group_actions_for(1.0);
        assert_eq!(actions.arrow_w, 22.0);
        assert_eq!(actions.arrow_icon, 11.0);
        assert_eq!(actions.button_w, 26.0);
        assert_eq!(actions.button_icon, 13.0);
        assert_eq!(actions.done_check_w, 20.0);
        assert_eq!(actions.done_icon, 12.0);
        assert_eq!(group_h_for(1.0), 26.0);
    }

    #[test]
    fn group_action_cells_icons_and_rows_follow_text_scale() {
        let base = group_actions_for(1.0);
        for scale in [0.9, 1.3] {
            let actions = group_actions_for(scale);
            assert!((actions.arrow_w - base.arrow_w * scale).abs() < 0.001);
            assert!((actions.arrow_icon - base.arrow_icon * scale).abs() < 0.001);
            assert!((actions.button_w - base.button_w * scale).abs() < 0.001);
            assert!((actions.button_icon - base.button_icon * scale).abs() < 0.001);
            assert!((actions.done_check_w - base.done_check_w * scale).abs() < 0.001);
            assert!((actions.done_icon - base.done_icon * scale).abs() < 0.001);
            assert!((group_h_for(scale) - GROUP_H * scale).abs() < 0.001);
        }
    }

    #[test]
    fn completed_button_width_follows_measured_label_width() {
        let short = show_done_width_for_text(20.0, 1.0);
        let long = show_done_width_for_text(80.0, 1.0);
        assert_eq!(short, SHOW_DONE_CHECK_W + 20.0 + 2.0 * SHOW_DONE_TEXT_MARGIN);
        assert_eq!(long - short, 60.0);
        assert!(show_done_width_for_text(20.0, 1.3) > short);
        assert!(show_done_width_for_text(20.0, 0.9) < short);
    }

    #[test]
    fn a_completed_title_strike_stops_at_the_visible_text_width() {
        let title = RectF {
            x: 30.0,
            y: 1.0,
            w: 80.0,
            h: 18.0,
        };
        let line = strikethrough_rect(title, 500.0).unwrap();
        assert_eq!(line.x, title.x);
        assert_eq!(line.w, title.w);
        assert_eq!(line.h, 1.0);
        assert_eq!(line.y + line.h / 2.0, title.y + title.h / 2.0);
        assert!(strikethrough_rect(title, 0.0).is_none());
    }

    #[test]
    fn inline_actions_follow_a_short_title_and_cap_at_the_row_edge() {
        let row = RectF {
            x: 10.0,
            y: 0.0,
            w: 400.0,
            h: row_h(),
        };
        let title = title_line(row);
        let available = title_room_with_actions_for(row.w, 0.0);
        let short = inline_icon_x(title.x, 70.0, available, ACTION_GAP);
        assert_eq!(short, title.x + 70.0 + ACTION_GAP);
        let long = inline_icon_x(title.x, 5_000.0, available, ACTION_GAP);
        assert_eq!(long, title.x + available + ACTION_GAP);
        assert_eq!(long + ACTIONS_W, row.x + row.w - ROW_RIGHT_PAD);
        assert!(available < title.w, "the hovered row reserves room for the icons");
    }

    fn drag_rect(x: f32, y: f32) -> RectF {
        RectF {
            x,
            y,
            w: 40.0,
            h: GROUP_H,
        }
    }

    fn centre(rect: RectF) -> (f32, f32) {
        (rect.x + rect.w / 2.0, rect.y + rect.h / 2.0)
    }

    fn group_ids(panel: &TodoPanel) -> Vec<String> {
        panel
            .store
            .ordered_groups()
            .iter()
            .map(|group| group.id().to_owned())
            .collect()
    }

    #[test]
    fn a_group_drag_reorders_groups_after_the_field_was_pressed() {
        let mut panel = TodoPanel::new();
        let first = panel.store.selected_group().to_owned();
        let second = panel.store.add_group("Work").unwrap();
        let third = panel.store.add_group("Later").unwrap();
        panel.group_rects = vec![
            (0, drag_rect(0.0, 0.0)),
            (1, drag_rect(50.0, 0.0)),
            (2, drag_rect(100.0, 0.0)),
        ];
        panel.group_area = RectF {
            x: 0.0,
            y: 0.0,
            w: 140.0,
            h: GROUP_H,
        };

        // Releasing the input must clear the old field press.
        panel.field_pressed = true;
        assert_eq!(panel.end_press(0.0, 0.0), PressEnd::Nothing);
        assert!(!panel.field_pressed);

        panel.field_pressed = true;
        let (x, y) = centre(panel.group_rects[0].1);
        assert!(panel.start_reorder(x, y));
        assert!(!panel.field_pressed);

        let (x, y) = centre(panel.group_rects[2].1);
        panel.on_press_move(x, y);
        let drag = panel.group_drag.unwrap();
        assert!(drag.moved);
        assert_eq!(drag.to, Some(2));
        assert_eq!(panel.end_press(x, y), PressEnd::Changed);
        assert_eq!(group_ids(&panel), vec![second, third, first]);
    }

    #[test]
    fn an_item_drag_reorders_items_after_the_field_was_pressed() {
        let mut panel = TodoPanel::new();
        let group = panel.store.selected_group().to_owned();
        for title in ["first", "second", "third"] {
            assert!(panel.store.add_item(title, &group).is_some());
        }
        let rows = [
            RectF {
                x: 0.0,
                y: 0.0,
                w: 300.0,
                h: row_h(),
            },
            RectF {
                x: 0.0,
                y: 40.0,
                w: 300.0,
                h: row_h(),
            },
            RectF {
                x: 0.0,
                y: 80.0,
                w: 300.0,
                h: row_h(),
            },
        ];
        panel.item_rects = vec![(0, rows[0]), (1, rows[1]), (2, rows[2])];
        panel.item_area = RectF {
            x: 0.0,
            y: 0.0,
            w: 300.0,
            h: 120.0,
        };

        panel.field_pressed = true;
        let (x, y) = centre(rows[0]);
        assert!(panel.start_reorder(x, y));
        assert!(!panel.field_pressed);

        let (x, y) = centre(rows[2]);
        panel.on_press_move(x, y);
        let drag = panel.item_drag.unwrap();
        assert!(drag.moved);
        assert_eq!(drag.to, Some(2));
        assert_eq!(panel.end_press(x, y), PressEnd::Changed);

        let titles: Vec<&str> = panel
            .store
            .shown_items(&group, true)
            .iter()
            .map(|item| item.title())
            .collect();
        assert_eq!(titles, vec!["second", "third", "first"]);
    }

    #[test]
    fn moving_with_a_pressed_field_does_not_recurse_into_group_dragging() {
        let mut panel = TodoPanel::new();
        let rect = drag_rect(0.0, 0.0);
        panel.group_rects = vec![(0, rect)];
        panel.group_area = rect;
        panel.group_drag = Some(ReorderDrag::new(0, 20.0, 13.0, rect));
        let before = panel.group_drag;

        panel.field_pressed = true;
        panel.on_press_move(120.0, 13.0);

        assert_eq!(panel.group_drag, before);
    }
}