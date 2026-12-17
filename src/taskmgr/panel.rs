//! The task manager panel: machine totals with sparklines, an app or process
//! list with search and sort, and End task (polite close first, force only
//! when offered). A third view lists startup apps and can enable/disable the
//! per-user ones.

use std::collections::{HashMap, HashSet, VecDeque};

use windows::Win32::Graphics::Direct2D::ID2D1Bitmap1;
use windows::Win32::System::Com::{COINIT_APARTMENTTHREADED, CoInitializeEx};
use windows::Win32::System::SystemInformation::GetTickCount64;
use windows::Win32::UI::Input::KeyboardAndMouse::{VK_ESCAPE, VK_RETURN, VIRTUAL_KEY};

use super::calc::{AppRow, ProcId, filter_rows};
use super::endtask::{self, EndEvent, EndState, FORCE_AFTER_MS, end_step};
use super::sampler::{Sampler, SystemSample};
use super::startup::{self, StartupEntry};
use crate::config::{Rgba, SortBy, TaskMgrCfg, Theme};
use crate::events::{AppEvent, EventSender};
use crate::i18n::{self, key};
use crate::layout::RectF;
use crate::panels::{Ctx, Panel, PanelId};
use crate::render::image::{exe_icon_pixels, upload_pbgra};
use crate::ui::field::Field;
use crate::ui::hit::{Action, HitRegion};
use crate::ui::painter::{
    Align, Painter, TextStyle, draw_label_button, label_button_width_for, tab_chip_width_for,
};
use crate::ui::tooltip::{IconTips, MeasuredTooltip, measure_label};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TaskView {
    Apps,
    Processes,
    Startup,
}

#[derive(Clone, Debug, PartialEq)]
pub enum TaskAction {
    SortBy(SortBy),
    SetView(TaskView),
    Search,
    End(String),
    ConfirmEnd,
    ForceEnd,
    Cancel,
    OpenTaskManager,
    OpenPath(String),
    ToggleStartup(usize),
}

pub const MIB: u64 = 1024 * 1024;
const HISTORY: usize = 60;
const TILE_H: f32 = 58.0;
const GAP: f32 = 6.0;
const TOOLBAR_H: f32 = 24.0;
const LIST_HEAD_H: f32 = 18.0;
const ROW_H: f32 = 21.0;
const ICON: f32 = 16.0;
/// Rates below this scale as if they were this (keeps idle sparklines flat).
const RATE_FLOOR: f32 = 256.0 * 1024.0;

const C_MEM: Rgba = Rgba(0xB3, 0x8C, 0xFF, 0xFF);
const C_GPU: Rgba = Rgba(0x5C, 0xE0, 0x8A, 0xFF);
const C_DISK: Rgba = Rgba(0xFF, 0xB8, 0x4D, 0xFF);
const C_NET: Rgba = Rgba(0x4D, 0xA6, 0xFF, 0xFF);
const C_HOT: Rgba = Rgba(0xFF, 0xB8, 0x4D, 0xFF);
const C_DANGER: Rgba = Rgba(0xFF, 0x45, 0x3A, 0xFF);
const C_MEM_ON_LIGHT: Rgba = Rgba(0x6B, 0x3F, 0xA0, 0xFF);
const C_GPU_ON_LIGHT: Rgba = Rgba(0x1F, 0x7A, 0x3D, 0xFF);
const C_DISK_ON_LIGHT: Rgba = Rgba(0x8A, 0x5A, 0x00, 0xFF);
const C_NET_ON_LIGHT: Rgba = Rgba(0x14, 0x63, 0xB8, 0xFF);
const C_HOT_ON_LIGHT: Rgba = Rgba(0x8A, 0x5A, 0x00, 0xFF);
const C_DANGER_ON_LIGHT: Rgba = Rgba(0xC4, 0x2B, 0x23, 0xFF);
const TILE_VALUE: f32 = 12.0;
const GLYPH_CLOSE: char = '\u{E711}';
const GLYPH_OPEN: char = '\u{E8A7}';
const GLYPH_APP: char = '\u{ECAA}';
const GLYPH_FOLDER: char = '\u{E8B7}';

pub fn fmt_mem(bytes: u64) -> String {
    if bytes < 1024 * MIB {
        format!("{} MB", bytes / MIB)
    } else {
        format!("{:.1} GB", bytes as f64 / (1024 * MIB) as f64)
    }
}

pub fn fmt_rate(bps: u64) -> String {
    if bps < MIB {
        format!("{} KB/s", bps / 1024)
    } else if bps < 1024 * MIB {
        format!("{:.1} MB/s", bps as f64 / MIB as f64)
    } else {
        format!("{:.1} GB/s", bps as f64 / (1024 * MIB) as f64)
    }
}

/// The last 60 readings of one metric, for a sparkline.
#[derive(Default)]
pub struct History(VecDeque<f32>);

impl History {
    /// Adds a reading. The first one fills the whole history, so the graph
    /// spans its tile from the moment the panel opens.
    pub fn push(&mut self, v: f32) {
        if self.0.is_empty() {
            self.0.extend(std::iter::repeat_n(v, HISTORY - 1));
        }
        if self.0.len() == HISTORY {
            self.0.pop_front();
        }
        self.0.push_back(v);
    }

    /// Points in 0..=1, scaled to the larger of the peak and `floor`.
    pub fn points(&self, floor: f32) -> Vec<f32> {
        let peak = self.0.iter().copied().fold(floor, f32::max);
        self.0.iter().map(|v| v / peak).collect()
    }
}

pub fn rows_that_fit(height: f32, cap: usize) -> usize {
    ((height / ROW_H).floor().max(0.0) as usize).min(cap)
}

fn now_ms() -> u64 {
    unsafe { GetTickCount64() }
}

fn open_path(path: &str) {
    if path.is_empty() {
        return;
    }
    if let Err(e) = std::process::Command::new("explorer.exe")
        .arg(crate::shelf::explorer_select_arg(path))
        .spawn()
    {
        crate::log::debug(&format!("open file location failed: {e}"));
    }
}

#[derive(Default)]
struct Histories {
    cpu: History,
    mem: History,
    gpu: History,
    disk: History,
    net: History,
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum TaskTip {
    Open,
    Explorer,
    End,
}

fn task_tip_key(tip: TaskTip) -> &'static str {
    match tip {
        TaskTip::Open => key::TIP_OPEN_TASKMGR,
        TaskTip::Explorer => key::MEMO_SHOW_IN_EXPLORER,
        TaskTip::End => key::TIP_END_TASK,
    }
}

pub struct TaskPanel {
    sampler: Option<Sampler>,
    sample: Option<SystemSample>,
    hist: Histories,
    sort: Option<SortBy>,
    /// Icons of rows that have been on screen; `None` is a path the shell
    /// had no icon for. Cleared with the sample when the tab closes.
    icons: HashMap<String, Option<ID2D1Bitmap1>>,
    /// Paths a worker is already extracting, so redraws don't ask again.
    pending: HashSet<String>,
    /// Bumped on close; worker answers from before are dropped.
    generation: u64,
    tx: Option<EventSender>,
    end: EndState,
    end_procs: Vec<ProcId>,
    search: Field,
    search_rect: RectF,
    search_pressed: bool,
    view: TaskView,
    rows: usize,
    startup: Vec<StartupEntry>,
    scroll: f32,
    scroll_max: usize,
    list: RectF,
    over_list: bool,
    /// Icon buttons drawn this frame, for tooltips.
    tips: IconTips<TaskTip>,
}

impl TaskPanel {
    pub fn new() -> TaskPanel {
        TaskPanel {
            sampler: None,
            sample: None,
            hist: Histories::default(),
            sort: None,
            icons: HashMap::new(),
            pending: HashSet::new(),
            generation: 0,
            tx: None,
            end: EndState::Idle,
            end_procs: Vec::new(),
            search: Field::default(),
            search_rect: RectF::default(),
            search_pressed: false,
            view: TaskView::Apps,
            rows: TaskMgrCfg::default().rows,
            startup: Vec::new(),
            scroll: 0.0,
            scroll_max: 0,
            list: RectF::default(),
            over_list: false,
            tips: IconTips::default(),
        }
    }

    fn take_sample(&mut self, s: &SystemSample) {
        self.hist.cpu.push(s.cpu);
        let mem = if s.mem_total > 0 { s.mem_used as f32 * 100.0 / s.mem_total as f32 } else { 0.0 };
        self.hist.mem.push(mem);
        self.hist.gpu.push(s.gpu.unwrap_or(0.0));
        self.hist.disk.push(s.disk_bps as f32);
        self.hist.net.push(s.net_bps as f32);
        // Icons are not extracted here: every process path through the
        // shell on the UI thread froze the island on the first sample.
        // Visible rows ask for theirs in `draw`, off-thread.
        self.sample = Some(s.clone());
        self.advance_end();
    }

    /// Queues a visible row's icon when it has none yet.
    fn want_icon(&self, row: &AppRow, requests: &mut Vec<String>) {
        if let Some(path) = &row.exe_path {
            if !self.icons.contains_key(path) && !self.pending.contains(path) && !requests.contains(path) {
                requests.push(path.clone());
            }
        }
    }

    /// Extracts the queued icons off the UI thread (a network or missing
    /// exe can stall a shell call); answers arrive as `TaskIcon` events.
    fn request_icons(&mut self, requests: Vec<String>) {
        let Some(tx) = self.tx.clone() else { return };
        if requests.is_empty() {
            return;
        }
        let generation = self.generation;
        let paths = requests.clone();
        let spawned = std::thread::Builder::new().name("taskmgr-icons".into()).spawn(move || {
            unsafe {
                let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
            }
            for path in requests {
                let pixels = exe_icon_pixels(&path).ok();
                tx.send(AppEvent::TaskIcon { generation, path, pixels });
            }
        });
        match spawned {
            Ok(_) => self.pending.extend(paths),
            Err(e) => crate::log::debug(&format!("task manager icon thread failed: {e}")),
        }
    }

    /// Moves End task along once per sample: finished, or time to offer force.
    fn advance_end(&mut self) {
        let ev = match &self.end {
            EndState::Closing { .. } | EndState::OfferForce { .. } if !endtask::any_alive(&self.end_procs) => {
                EndEvent::AllExited
            }
            _ => EndEvent::Tick,
        };
        self.end = end_step(&self.end, ev, now_ms());
    }

    fn row(&self, key: &str) -> Option<&AppRow> {
        let s = self.sample.as_ref()?;
        s.apps.iter().chain(s.processes.iter()).find(|r| r.key == key)
    }

    fn reload_startup(&mut self) {
        self.startup = startup::list();
    }

    fn act(&mut self, a: &TaskAction, ctx: &mut Ctx) {
        let now = now_ms();
        match a {
            TaskAction::SortBy(s) => {
                self.sort = Some(*s);
                if let Some(smp) = &self.sampler {
                    smp.set_sort(*s);
                }
            }
            TaskAction::SetView(view) => {
                self.view = *view;
                self.scroll = 0.0;
                if *view == TaskView::Startup {
                    self.reload_startup();
                }
            }
            TaskAction::Search => self.search.focus(ctx.hwnd),
            TaskAction::End(key) => {
                self.end_procs = self.row(key).map(|r| r.procs.clone()).unwrap_or_default();
                self.end = end_step(&self.end, EndEvent::Request(key.clone()), now);
            }
            TaskAction::ConfirmEnd => {
                self.end = end_step(&self.end, EndEvent::Confirm, now);
                if endtask::polite_close(&self.end_procs) == 0 {
                    // No window to ask: offer Force end straight away.
                    self.end = end_step(&self.end, EndEvent::Tick, now + FORCE_AFTER_MS);
                }
            }
            TaskAction::ForceEnd => {
                endtask::force_end(&self.end_procs);
                self.end = end_step(&self.end, EndEvent::Force, now);
            }
            TaskAction::Cancel => self.end = end_step(&self.end, EndEvent::Cancel, now),
            TaskAction::OpenTaskManager => endtask::open_task_manager(),
            TaskAction::OpenPath(path) => open_path(path),
            TaskAction::ToggleStartup(i) => {
                let Some(entry) = self.startup.get(*i) else { return };
                if entry.can_toggle() && startup::set_enabled(entry, !entry.enabled) {
                    self.reload_startup();
                }
            }
        }
    }
}

struct Tile<'a> {
    label: &'a str,
    value: String,
    points: Vec<f32>,
    color: Rgba,
}

fn faint(c: Rgba, a: u8) -> Rgba {
    Rgba(c.0, c.1, c.2, a)
}
fn danger(theme: &Theme) -> Rgba {
    if theme.is_light() { C_DANGER_ON_LIGHT } else { C_DANGER }
}

fn chart_colors(theme: &Theme) -> (Rgba, Rgba, Rgba, Rgba, Rgba) {
    if theme.is_light() {
        (C_MEM_ON_LIGHT, C_GPU_ON_LIGHT, C_DISK_ON_LIGHT, C_NET_ON_LIGHT, C_HOT_ON_LIGHT)
    } else {
        (C_MEM, C_GPU, C_DISK, C_NET, C_HOT)
    }
}

/// The text size for a value `w` wide at `TILE_VALUE`, to fit into `room`.
fn value_size(w: f32, room: f32) -> f32 {
    if w <= room { TILE_VALUE } else { TILE_VALUE * room / w }
}

fn draw_tile(p: &mut Painter, r: RectF, t: &Tile) {
    let theme = p.theme.clone();
    p.round_rect(r, 10.0, faint(theme.text, 0x12));
    let line = RectF { x: r.x + 9.0, y: r.y + 4.0, w: r.w - 18.0, h: 16.0 };
    let label = TextStyle { size: 10.0, weight: 600, color: theme.subtext, ..TextStyle::default() };
    p.text(t.label, line, &label);
    let value = TextStyle { size: TILE_VALUE, weight: 600, color: theme.text, align: Align::Right, ..TextStyle::default() };
    let room = line.w - p.text_width(t.label, &label) - 5.0;
    let size = value_size(p.text_width(&t.value, &value), room);
    p.text(&t.value, line, &TextStyle { size, ..value });
    let spark = RectF { x: r.x + 7.0, y: r.y + 24.0, w: r.w - 14.0, h: r.h - 29.0 };
    p.area_chart(&t.points, HISTORY, spark, t.color);
}

impl TaskPanel {
    fn tiles(&self, s: &SystemSample, theme: &Theme) -> [Tile<'static>; 5] {
        let h = &self.hist;
        let (mem, gpu_color, disk, net, _) = chart_colors(theme);
        let gpu = match (s.gpu, s.gpu_temp_c) {
            (Some(g), Some(t)) => format!("{g:.0}% {t}°"),
            (Some(g), None) => format!("{g:.0}%"),
            (None, _) => "—".into(),
        };
        let mem_pct = if s.mem_total > 0 { s.mem_used * 100 / s.mem_total } else { 0 };
        [
            Tile { label: "CPU", value: format!("{:.0}%", s.cpu), points: h.cpu.points(100.0), color: theme.accent },
            Tile { label: "RAM", value: format!("{mem_pct}%"), points: h.mem.points(100.0), color: mem },
            Tile { label: "GPU", value: gpu, points: h.gpu.points(100.0), color: gpu_color },
            Tile { label: "DISK", value: fmt_rate(s.disk_bps), points: h.disk.points(RATE_FLOOR), color: disk },
            Tile { label: "NET", value: fmt_rate(s.net_bps), points: h.net.points(RATE_FLOOR), color: net },
        ]
    }

    fn draw_toolbar(&mut self, p: &mut Painter, r: RectF, hits: &mut Vec<HitRegion>) {
        let theme = p.theme.clone();
        let st = TextStyle { size: 10.5, weight: 600, color: theme.text, ..TextStyle::default() };
        let mut x = r.x + r.w;
        for (view, k) in [
            (TaskView::Apps, key::TASK_APPS),
            (TaskView::Processes, key::TASK_PROCESSES),
            (TaskView::Startup, key::TASK_STARTUP),
        ]
        .into_iter()
        .rev()
        {
            let label = i18n::text(k);
            let w = tab_chip_width_for(p, label, &st, 8.0, 38.0);
            x -= w;
            let b = RectF { x, y: r.y, w, h: r.h };
            let on = self.view == view;
            p.round_rect(b, r.h / 2.0, faint(if on { theme.accent } else { theme.text }, if on { 0x33 } else { 0x10 }));
            let c = if on { theme.accent } else { theme.subtext };
            p.text(label, b, &TextStyle { color: c, align: Align::Center, ..st });
            hits.push(HitRegion { rect: b, action: Action::Task(TaskAction::SetView(view)), drag: false });
            x -= 4.0;
        }
        let search = RectF { x: r.x, y: r.y, w: (x - r.x).max(60.0), h: r.h };
        self.search_rect = search;
        p.round_rect(search, 8.0, faint(theme.text, 0x10));
        let inner = RectF { x: search.x + 8.0, w: (search.w - 16.0).max(0.0), ..search };
        self.search.draw(p, inner, i18n::text(key::TASK_SEARCH), 11.5);
        hits.push(HitRegion { rect: search, action: Action::Task(TaskAction::Search), drag: false });
    }

    fn draw_list_head(&mut self, p: &mut Painter, r: RectF, s: &SystemSample, hits: &mut Vec<HitRegion>) {
        let theme = p.theme.clone();
        let st = TextStyle { size: 11.0, weight: 600, color: theme.subtext, ..TextStyle::default() };
        let (label, count) = match self.view {
            TaskView::Apps => (i18n::text(key::TASK_APPS), s.apps.len()),
            TaskView::Processes => (i18n::text(key::TASK_PROCESSES), s.processes.len()),
            TaskView::Startup => (i18n::text(key::TASK_STARTUP), self.startup.len()),
        };
        let title = format!("{label} ({count})");
        p.text(&title, RectF { w: (r.w * 0.45).max(80.0), ..r }, &st);
        let open = RectF { x: r.x + r.w - 24.0, y: r.y, w: 24.0, h: r.h };
        p.icon(GLYPH_OPEN, open, 12.0, theme.subtext);
        hits.push(HitRegion { rect: open, action: Action::Task(TaskAction::OpenTaskManager), drag: false });
        self.tips.push(open, TaskTip::Open);
        if self.view == TaskView::Startup {
            return;
        }
        let sort = self.sort.unwrap_or_default();
        let mut x = open.x - 6.0;
        for (label, by) in [
            (i18n::text(key::TASK_NAME), SortBy::Name),
            (i18n::text(key::OPT_MEMORY), SortBy::Memory),
            (i18n::text(key::OPT_CPU), SortBy::Cpu),
        ] {
            let w = tab_chip_width_for(p, label, &st, 6.0, 30.0);
            x -= w;
            let pill = RectF { x, y: r.y, w, h: r.h };
            let on = sort == by;
            if on {
                p.round_rect(pill, r.h / 2.0, faint(theme.accent, 0x33));
            }
            let c = if on { theme.accent } else { theme.subtext };
            let st = TextStyle { size: 10.0, weight: 600, color: c, align: Align::Center, ..TextStyle::default() };
            p.text(label, pill, &st);
            hits.push(HitRegion { rect: pill, action: Action::Task(TaskAction::SortBy(by)), drag: false });
            x -= 4.0;
        }
    }

    fn draw_row(&mut self, p: &mut Painter, r: RectF, row: &AppRow, hits: &mut Vec<HitRegion>) {
        let theme = p.theme.clone();
        let ending = endtask::target(&self.end) == Some(row.key.as_str());
        if ending {
            p.round_rect(r, 7.0, faint(danger(&theme), 0x26));
        }
        let icon = RectF { x: r.x + 4.0, y: r.y + (r.h - ICON) / 2.0, w: ICON, h: ICON };
        match row.exe_path.as_ref().and_then(|p| self.icons.get(p)).and_then(Option::as_ref) {
            Some(bmp) => p.image(bmp, icon, 3.0),
            None => p.icon(GLYPH_APP, icon, 12.0, theme.subtext),
        }
        let right = r.x + r.w;
        let name = RectF { x: r.x + 28.0, y: r.y, w: (r.w - 28.0 - 184.0).max(20.0), h: r.h };
        let st = TextStyle { size: 12.5, color: theme.text, ..TextStyle::default() };
        let label = match row.pid {
            Some(pid) => format!("{}  ·  {pid}", row.display),
            None => row.display.clone(),
        };
        p.text(&label, name, &st);
        if ending {
            let w = end_controls_width(p, &self.end).min(r.w);
            self.draw_end_controls(p, RectF { x: right - w, w, ..r }, hits);
            return;
        }
        let cpu_c = if row.cpu >= 50.0 {
            if theme.is_light() { C_HOT_ON_LIGHT } else { C_HOT }
        } else {
            theme.text
        };
        let num = TextStyle { size: 12.0, color: cpu_c, align: Align::Right, ..TextStyle::default() };
        p.text(&format!("{:.1}%", row.cpu), RectF { x: right - 176.0, w: 46.0, ..r }, &num);
        let mem = TextStyle { color: theme.subtext, ..num };
        p.text(&fmt_mem(row.mem), RectF { x: right - 128.0, w: 62.0, ..r }, &mem);
        if let Some(path) = &row.exe_path {
            let open = RectF { x: right - 62.0, y: r.y + 1.0, w: 26.0, h: r.h - 2.0 };
            p.icon(GLYPH_FOLDER, open, 11.0, theme.subtext);
            hits.push(HitRegion {
                rect: open,
                action: Action::Task(TaskAction::OpenPath(path.clone())),
                drag: false,
            });
            self.tips.push(open, TaskTip::Explorer);
        }
        let end = RectF { x: right - 34.0, y: r.y + 1.0, w: 30.0, h: r.h - 2.0 };
        if row.admin {
            let st = TextStyle { size: 9.5, weight: 600, color: theme.subtext, align: Align::Center, ..TextStyle::default() };
            p.text(i18n::text(key::TASK_ADMIN), end, &st);
        } else if !row.protected {
            p.round_rect(end, 7.0, faint(theme.text, 0x10));
            p.icon(GLYPH_CLOSE, end, 9.0, theme.subtext);
            hits.push(HitRegion { rect: end, action: Action::Task(TaskAction::End(row.key.clone())), drag: false });
            self.tips.push(end, TaskTip::End);
        }
    }

    fn draw_startup_row(&mut self, p: &mut Painter, r: RectF, entry: &StartupEntry, index: usize, hits: &mut Vec<HitRegion>) {
        let theme = p.theme.clone();
        let right = r.x + r.w;
        let name = RectF { x: r.x + 8.0, y: r.y, w: r.w * 0.45, h: r.h };
        let st = TextStyle { size: 12.0, color: theme.text, ..TextStyle::default() };
        p.text(&entry.name, name, &st);
        let source = match entry.kind {
            startup::StartupKind::RunUser => i18n::text(key::TASK_SOURCE_USER),
            startup::StartupKind::RunMachine => i18n::text(key::TASK_SOURCE_ALL_USERS),
            startup::StartupKind::Folder => i18n::text(key::TASK_SOURCE_FOLDER),
        };
        let sub = TextStyle { size: 10.5, color: theme.subtext, ..TextStyle::default() };
        p.text(source, RectF { x: r.x + r.w * 0.48, y: r.y, w: r.w * 0.24, h: r.h }, &sub);
        if entry.can_toggle() {
            let on = entry.enabled;
            let label = if on { i18n::text(key::TASK_ON) } else { i18n::text(key::TASK_OFF) };
            let st = TextStyle { size: 10.5, weight: 600, color: if on { theme.accent } else { theme.subtext }, align: Align::Center, ..TextStyle::default() };
            let w = label_button_width_for(p, label, &st, 8.0, false);
            let toggle = RectF { x: right - 38.0 - w, y: r.y + 1.0, w, h: r.h - 2.0 };
            p.round_rect(toggle, toggle.h / 2.0, faint(if on { theme.accent } else { theme.text }, if on { 0x33 } else { 0x10 }));
            draw_label_button(p, toggle, label, &st);
            hits.push(HitRegion {
                rect: toggle,
                action: Action::Task(TaskAction::ToggleStartup(index)),
                drag: false,
            });
        } else {
            let label = i18n::text(key::TASK_ADMIN);
            let st = TextStyle { size: 9.5, weight: 600, color: theme.subtext, align: Align::Center, ..TextStyle::default() };
            let w = label_button_width_for(p, label, &st, 8.0, false);
            let toggle = RectF { x: right - 38.0 - w, y: r.y + 1.0, w, h: r.h - 2.0 };
            draw_label_button(p, toggle, label, &st);
        }
        if let Some(path) = &entry.path {
            let open = RectF { x: right - 34.0, y: r.y + 1.0, w: 30.0, h: r.h - 2.0 };
            p.icon(GLYPH_FOLDER, open, 11.0, theme.subtext);
            hits.push(HitRegion {
                rect: open,
                action: Action::Task(TaskAction::OpenPath(path.clone())),
                drag: false,
            });
            self.tips.push(open, TaskTip::Explorer);
        }
    }

    /// Confirm / Closing… / Force end, and Cancel, right-aligned in `r`.
    fn draw_end_controls(&self, p: &mut Painter, r: RectF, hits: &mut Vec<HitRegion>) {
        let theme = p.theme.clone();
        let cancel_w = end_button_width(p, "Cancel");
        let cancel = RectF { x: r.x + r.w - cancel_w, y: r.y + 1.0, w: cancel_w, h: r.h - 2.0 };
        let pill = |p: &mut Painter, rect: RectF, label: &str, bg: Rgba, fg: Rgba| {
            p.round_rect(rect, rect.h / 2.0, bg);
            let st = TextStyle { size: 11.0, weight: 600, color: fg, align: Align::Center, ..TextStyle::default() };
            draw_label_button(p, rect, label, &st);
        };
        pill(p, cancel, "Cancel", faint(theme.text, 0x1A), theme.text);
        hits.push(HitRegion { rect: cancel, action: Action::Task(TaskAction::Cancel), drag: false });
        match &self.end {
            EndState::Confirm { .. } => {
                let w = end_button_width(p, "End");
                let b = RectF { x: cancel.x - 6.0 - w, w, ..cancel };
                pill(p, b, "End", danger(&theme), Rgba(0xFF, 0xFF, 0xFF, 0xFF));
                hits.push(HitRegion { rect: b, action: Action::Task(TaskAction::ConfirmEnd), drag: false });
            }
            EndState::OfferForce { .. } => {
                let w = end_button_width(p, "Force end");
                let b = RectF { x: cancel.x - 6.0 - w, w, ..cancel };
                pill(p, b, "Force end", danger(&theme), Rgba(0xFF, 0xFF, 0xFF, 0xFF));
                hits.push(HitRegion { rect: b, action: Action::Task(TaskAction::ForceEnd), drag: false });
            }
            _ => {
                let w = end_button_width(p, "Closing…");
                let st = TextStyle { size: 11.0, color: theme.subtext, align: Align::Right, ..TextStyle::default() };
                p.text("Closing…", RectF { x: cancel.x - 6.0 - w, w, ..cancel }, &st);
            }
        }
    }
}

fn end_button_width(p: &Painter, label: &str) -> f32 {
    let style = TextStyle {
        size: 11.0,
        weight: 600,
        ..TextStyle::default()
    };
    label_button_width_for(p, label, &style, 8.0, false)
}

fn end_controls_width(p: &Painter, end: &EndState) -> f32 {
    let main = match end {
        EndState::Confirm { .. } => "End",
        EndState::OfferForce { .. } => "Force end",
        _ => "Closing…",
    };
    end_button_width(p, "Cancel") + 6.0 + end_button_width(p, main)
}

impl Panel for TaskPanel {
    fn id(&self) -> PanelId {
        PanelId::TaskMgr
    }

    fn on_open(&mut self, ctx: &mut Ctx) {
        self.tx = Some(ctx.tx.clone());
        let cfg = &ctx.cfg.taskmgr;
        self.rows = cfg.rows.max(1);
        let sort = *self.sort.get_or_insert(cfg.sort);
        if self.sampler.is_none() {
            self.sampler = Some(Sampler::start(ctx.tx.clone(), sort));
        }
        self.reload_startup();
    }

    fn on_close(&mut self, _ctx: &mut Ctx) {
        if let Some(s) = self.sampler.take() {
            s.stop();
        }
        // Nothing of the last look stays in idle memory: icons and the
        // whole process list are rebuilt on the next open.
        self.icons.clear();
        self.pending.clear();
        self.sample = None;
        self.generation = self.generation.wrapping_add(1);
        self.search.release();
        if !matches!(self.end, EndState::Closing { .. }) {
            self.end = EndState::Idle;
        }
    }

    fn draw(&mut self, p: &mut Painter, area: RectF, hits: &mut Vec<HitRegion>) {
        self.tips.clear();
        let theme = p.theme.clone();
        let Some(s) = self.sample.clone() else {
            let st = TextStyle { size: 13.0, color: theme.subtext, align: Align::Center, ..TextStyle::default() };
            p.text("Measuring…", area, &st);
            return;
        };
        let tiles = self.tiles(&s, &theme);
        let tw = (area.w - GAP * 4.0) / 5.0;
        for (i, t) in tiles.iter().enumerate() {
            let r = RectF { x: area.x + i as f32 * (tw + GAP), y: area.y, w: tw, h: TILE_H };
            draw_tile(p, r, t);
        }
        let toolbar = RectF { x: area.x, y: area.y + TILE_H + GAP, w: area.w, h: TOOLBAR_H };
        self.draw_toolbar(p, toolbar, hits);
        let head = RectF { x: area.x, y: toolbar.y + TOOLBAR_H + 2.0, w: area.w, h: LIST_HEAD_H };
        self.draw_list_head(p, head, &s, hits);
        let top = head.y + LIST_HEAD_H + 2.0;
        let height = area.y + area.h - top;
        self.list = RectF {
            x: area.x,
            y: top,
            w: area.w,
            h: height.max(0.0),
        };
        let mut icon_requests = Vec::new();
        let empty = match self.view {
            TaskView::Apps => {
                let filtered = filter_rows(&s.apps, &self.search.text);
                let total = filtered.len().min(self.rows);
                let n = rows_that_fit(height, total);
                self.scroll_max = total.saturating_sub(n);
                self.scroll = self.scroll.clamp(0.0, self.scroll_max as f32);
                let skip = self.scroll.round() as usize;
                for (i, row) in filtered.into_iter().skip(skip).take(n).enumerate() {
                    let r = RectF { x: area.x - 4.0, y: top + i as f32 * ROW_H, w: area.w + 8.0, h: ROW_H };
                    self.want_icon(row, &mut icon_requests);
                    self.draw_row(p, r, row, hits);
                }
                n == 0
            }
            TaskView::Processes => {
                let filtered = filter_rows(&s.processes, &self.search.text);
                let n = rows_that_fit(height, filtered.len());
                self.scroll_max = filtered.len().saturating_sub(n);
                self.scroll = self.scroll.clamp(0.0, self.scroll_max as f32);
                let skip = self.scroll.round() as usize;
                for (i, row) in filtered.into_iter().skip(skip).take(n).enumerate() {
                    let r = RectF { x: area.x - 4.0, y: top + i as f32 * ROW_H, w: area.w + 8.0, h: ROW_H };
                    self.want_icon(row, &mut icon_requests);
                    self.draw_row(p, r, row, hits);
                }
                n == 0
            }
            TaskView::Startup => {
                let q = self.search.text.trim().to_lowercase();
                let filtered: Vec<(usize, StartupEntry)> = self
                    .startup
                    .iter()
                    .enumerate()
                    .filter(|(_, e)| {
                        q.is_empty()
                            || e.name.to_lowercase().contains(&q)
                            || e.command.to_lowercase().contains(&q)
                    })
                    .map(|(i, entry)| (i, entry.clone()))
                    .collect();
                let n = rows_that_fit(height, filtered.len());
                self.scroll_max = filtered.len().saturating_sub(n);
                self.scroll = self.scroll.clamp(0.0, self.scroll_max as f32);
                let skip = self.scroll.round() as usize;
                for (row_i, (i, entry)) in filtered.into_iter().skip(skip).take(n).enumerate() {
                    let r = RectF { x: area.x - 4.0, y: top + row_i as f32 * ROW_H, w: area.w + 8.0, h: ROW_H };
                    self.draw_startup_row(p, r, &entry, i, hits);
                }
                n == 0
            }
        };
        self.request_icons(icon_requests);
        if empty {
            let st = TextStyle { size: 12.0, color: theme.subtext, align: Align::Center, ..TextStyle::default() };
            let msg = if self.search.text.trim().is_empty() {
                match self.view {
                    TaskView::Startup => i18n::text(key::TASK_NO_STARTUP),
                    _ => i18n::text(key::TASK_NO_MATCH),
                }
            } else {
                i18n::text(key::TASK_NO_MATCH)
            };
            p.text(msg, RectF { y: top, h: 24.0, ..area }, &st);
        }
    }

    fn on_action(&mut self, a: &Action, ctx: &mut Ctx) -> bool {
        match a {
            Action::Task(t) => {
                self.act(t, ctx);
                true
            }
            _ => false,
        }
    }

    fn on_event(&mut self, e: &AppEvent, ctx: &mut Ctx) -> bool {
        match e {
            AppEvent::TaskSample(s) if self.sampler.is_some() => {
                self.take_sample(s);
                true
            }
            AppEvent::TaskIcon { generation, path, pixels } => {
                if *generation != self.generation {
                    return false;
                }
                self.pending.remove(path);
                let bitmap = pixels.as_ref().and_then(|(w, h, px)| upload_pbgra(ctx.dev, *w, *h, px).ok());
                self.icons.insert(path.clone(), bitmap);
                true
            }
            AppEvent::ConfigChanged => {
                self.rows = ctx.cfg.taskmgr.rows.max(1);
                true
            }
            _ => false,
        }
    }

    fn on_char(&mut self, c: char, ctx: &mut Ctx) -> bool {
        if !self.search.active() {
            return false;
        }
        match c {
            '\r' => self.search.release(),
            '\u{1b}' => {
                self.search.text.clear();
                self.search.release();
            }
            c => self.search.on_char(c, ctx.hwnd),
        }
        true
    }

    fn on_key(&mut self, key: VIRTUAL_KEY, _ctx: &mut Ctx) -> bool {
        if !self.search.active() {
            return false;
        }
        if self.search.on_key(key) {
            return true;
        }
        match key {
            VK_RETURN => self.search.release(),
            VK_ESCAPE => {
                self.search.text.clear();
                self.search.release();
            }
            _ => return false,
        }
        true
    }

    fn on_press(&mut self, x: f32, y: f32, ctx: &mut Ctx) -> bool {
        if !self.search_rect.contains(x, y) {
            self.search_pressed = false;
            return false;
        }
        self.search.focus(ctx.hwnd);
        self.search.press(x, y);
        self.search_pressed = true;
        true
    }

    fn on_press_move(&mut self, x: f32, y: f32) {
        if self.search_pressed {
            self.search.drag(x, y);
        }
    }

    fn on_hover(&mut self, x: f32, y: f32, _ctx: &mut Ctx) -> bool {
        self.over_list = self.list.contains(x, y);
        self.tips.hover(x, y)
    }

    fn hover_tooltip(&self, p: &Painter, max_w: f32) -> Option<MeasuredTooltip> {
        measure_label(p, i18n::text(task_tip_key(self.tips.current()?)), max_w)
    }

    fn on_leave(&mut self) -> bool {
        self.tips.leave()
    }

    fn on_wheel(&mut self, delta: i32) -> bool {
        if !self.over_list || self.scroll_max == 0 {
            return false;
        }
        let old = self.scroll;
        self.scroll = (self.scroll - delta as f32 / 120.0 * 3.0)
            .clamp(0.0, self.scroll_max as f32);
        self.scroll != old
    }

    fn caret_rect(&self) -> Option<RectF> {
        self.search.caret_rect()
    }

    fn holds_open(&self) -> bool {
        self.search.has_keyboard()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn memory_reads_like_task_manager() {
        assert_eq!(fmt_mem(0), "0 MB");
        assert_eq!(fmt_mem(350 * MIB), "350 MB");
        assert_eq!(fmt_mem(1536 * MIB), "1.5 GB");
    }

    #[test]
    fn rates_pick_a_unit() {
        assert_eq!(fmt_rate(0), "0 KB/s");
        assert_eq!(fmt_rate(500 * 1024), "500 KB/s");
        assert_eq!(fmt_rate(12 * MIB + MIB / 2), "12.5 MB/s");
    }

    #[test]
    fn a_long_value_gets_smaller_instead_of_running_into_its_label() {
        assert_eq!(value_size(40.0, 50.0), TILE_VALUE);
        assert_eq!(value_size(60.0, 50.0), TILE_VALUE * 50.0 / 60.0);
        assert_eq!(value_size(0.0, 50.0), TILE_VALUE);
    }

    #[test]
    fn history_keeps_sixty_points() {
        let mut h = History::default();
        for i in 0..70 {
            h.push(i as f32);
        }
        let pts = h.points(100.0);
        assert_eq!(pts.len(), 60);
        assert_eq!(pts[0], 0.10);
        assert_eq!(pts[59], 0.69);
    }

    #[test]
    fn first_reading_fills_the_whole_graph() {
        let mut h = History::default();
        h.push(42.0);
        let pts = h.points(100.0);
        assert_eq!(pts.len(), 60);
        assert!(pts.iter().all(|&p| p == 0.42));
    }

    #[test]
    fn rate_history_scales_to_its_peak_with_a_floor() {
        let mut h = History::default();
        h.push(0.0);
        h.push(10.0);
        assert_eq!(h.points(100.0)[58..], [0.0, 0.1], "peak below the floor uses the floor");
        h.push(400.0);
        assert_eq!(h.points(100.0)[57..], [0.0, 0.025, 1.0]);
    }

    #[test]
    fn every_icon_tooltip_is_a_translated_phrase() {
        for tip in [TaskTip::Open, TaskTip::Explorer, TaskTip::End] {
            let key = task_tip_key(tip);
            assert!(!key.is_empty());
            for language in [i18n::Language::Ja, i18n::Language::En, i18n::Language::Ko] {
                let shown = i18n::text_in(language, key);
                assert!(!shown.is_empty());
                assert_ne!(shown, key);
            }
        }
    }

    #[test]
    fn rows_fit_the_space_and_respect_the_cap() {
        assert_eq!(rows_that_fit(126.0, 8), 6);
        assert_eq!(rows_that_fit(126.0, 3), 3);
        assert_eq!(rows_that_fit(10.0, 8), 0);
    }

    #[test]
    #[ignore = "a picture for the README"]
    fn picture_tasks() {
        use crate::ui::painter::shot;
        let row = |i: u32, name: &str, cpu, mem: u64| AppRow {
            key: name.to_lowercase(),
            display: name.into(),
            search: name.to_lowercase(),
            exe_path: Some(name.into()),
            procs: vec![ProcId { pid: i, create_time: 0 }],
            cpu,
            mem: mem * MIB,
            protected: false,
            admin: false,
            pid: None,
        };
        let apps = vec![row(1, "Browser", 6.2, 1240), row(2, "Photo editor", 3.8, 910), row(3, "Music", 0.9, 310), row(4, "Mail", 0.4, 220), row(5, "Notes", 0.1, 84)];
        let mut t = TaskPanel::new();
        for i in 0..60 {
            let w = |k: f32, base: f32, swing: f32| base + swing * ((i as f32 * k).sin() + (i as f32 * k * 2.3).sin());
            t.hist.cpu.push(w(0.31, 22.0, 8.0));
            t.hist.mem.push(w(0.05, 46.0, 1.5));
            t.hist.gpu.push(w(0.22, 18.0, 7.0));
            t.hist.disk.push(w(0.9, 3.0e6, 1.4e6));
            t.hist.net.push(w(0.6, 2.0e6, 0.9e6));
        }
        t.sample = Some(SystemSample { cpu: 23.0, mem_used: 7500 * MIB, mem_total: 16384 * MIB, gpu: Some(17.0), gpu_temp_c: Some(51), disk_bps: 3 * MIB, net_bps: 2 * MIB, apps, processes: Vec::new() });
        shot::tab(PanelId::TaskMgr, |p, area, hits| {
            for (name, glyph, c) in [
                ("Browser", '\u{E774}', Rgba(0x3B, 0x82, 0xF6, 0xFF)),
                ("Photo editor", '\u{E91B}', Rgba(0xA8, 0x55, 0xF7, 0xFF)),
                ("Music", '\u{E8D6}', Rgba(0xF9, 0x73, 0x55, 0xFF)),
                ("Mail", '\u{E715}', Rgba(0x0E, 0xA5, 0xA5, 0xFF)),
                ("Notes", '\u{E70B}', Rgba(0xEA, 0xB3, 0x08, 0xFF)),
            ] {
                t.icons.insert(name.into(), Some(shot::app_icon(p, 40, glyph, c)));
            }
            t.draw(p, area, hits);
        });
    }
}