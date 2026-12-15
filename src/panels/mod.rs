//! Panels shown in the expanded island, and their order from config.

use windows::Win32::Foundation::HWND;
use windows::Win32::UI::Input::KeyboardAndMouse::VIRTUAL_KEY;

use crate::config::{Config, Rgba, Theme};
use crate::events::{AppEvent, EventSender};
use crate::i18n::{self, key};
use crate::layout::RectF;
use crate::render::device::RenderDevice;
use crate::ui::cursor::CursorKind;
use crate::ui::hit::{Action, HitRegion};
use crate::ui::painter::Painter;
use crate::ui::tooltip::MeasuredTooltip;

#[derive(Clone, Copy, PartialEq, Eq, Debug, Hash)]
pub enum PanelId {
    Calendar,
    Notes,
    Sticky,
    TextTemplate,
    Todo,
    Timer,
    Clock,
    Weather,
    Train,
    Tools,
    Shelf,
    TaskMgr,
    Clipboard,
    Capture,
    Controls,
    Favorites,
}

/// 設定で並び順を決めるときの基準。全タブを既定順で持つ。
pub const ALL: [PanelId; 16] = [
    PanelId::Calendar,
    PanelId::Notes,
    PanelId::Sticky,
    PanelId::TextTemplate,
    PanelId::Todo,
    PanelId::Timer,
    PanelId::Clock,
    PanelId::Weather,
    PanelId::Train,
    PanelId::Tools,
    PanelId::Shelf,
    PanelId::TaskMgr,
    PanelId::Clipboard,
    PanelId::Capture,
    PanelId::Controls,
    PanelId::Favorites,
];

/// 現在のタブを、設定順の次（または前）へ進める。非表示のタブは飛ばす。
pub fn step_tab(order: &[PanelId], current: PanelId, forward: bool) -> Option<PanelId> {
    if order.is_empty() {
        return None;
    }
    let at = order.iter().position(|id| *id == current);
    let next = match (at, forward) {
        (Some(i), true) => (i + 1) % order.len(),
        (Some(i), false) => (i + order.len() - 1) % order.len(),
        (None, true) => 0,
        (None, false) => order.len() - 1,
    };
    Some(order[next])
}

/// 設定後の先頭タブ。
pub fn first_tab(order: &[PanelId]) -> Option<PanelId> {
    order.first().copied()
}

impl PanelId {
    pub fn config_name(self) -> &'static str {
        match self {
            PanelId::Calendar => "calendar",
            PanelId::Notes => "notes",
            PanelId::Sticky => "sticky",
            PanelId::TextTemplate => "texttemplate",
            PanelId::Todo => "todo",
            PanelId::Timer => "timer",
            PanelId::Clock => "clock",
            PanelId::Weather => "weather",
            PanelId::Train => "train",
            PanelId::Tools => "tools",
            PanelId::Shelf => "shelf",
            PanelId::TaskMgr => "taskmgr",
            PanelId::Clipboard => "clipboard",
            PanelId::Capture => "capture",
            PanelId::Controls => "controls",
            PanelId::Favorites => "favorites",
        }
    }

    pub fn from_config_name(s: &str) -> Option<PanelId> {
        match s.to_ascii_lowercase().as_str() {
            "calendar" => Some(PanelId::Calendar),
            "notes" => Some(PanelId::Notes),
            "sticky" | "stickynote" | "sticky_note" => Some(PanelId::Sticky),
            "texttemplate" | "text_template" | "template" => Some(PanelId::TextTemplate),
            "todo" => Some(PanelId::Todo),
            "timer" => Some(PanelId::Timer),
            "clock" | "analogclock" | "analog_clock" => Some(PanelId::Clock),
            "weather" => Some(PanelId::Weather),
            "train" | "traininfo" => Some(PanelId::Train),
            "tools" => Some(PanelId::Tools),
            "shelf" => Some(PanelId::Shelf),
            "taskmgr" => Some(PanelId::TaskMgr),
            "clipboard" => Some(PanelId::Clipboard),
            "capture" | "screenshot" => Some(PanelId::Capture),
            "controls" => Some(PanelId::Controls),
            "favorites" | "favourites" => Some(PanelId::Favorites),
            _ => None,
        }
    }

    /// 現在の表示言語でのタブ名。
    pub fn title(self) -> &'static str {
        self.title_in(i18n::language())
    }

    /// 指定した言語でのタブ名。
    pub fn title_in(self, language: i18n::Language) -> &'static str {
        let key = match self {
            PanelId::Calendar => key::TAB_CALENDAR,
            PanelId::Notes => key::TAB_NOTES,
            PanelId::Sticky => key::TAB_STICKY,
            PanelId::TextTemplate => key::TAB_TEXT_TEMPLATE,
            PanelId::Todo => key::TAB_TODO,
            PanelId::Timer => key::TAB_TIMER,
            PanelId::Clock => key::TAB_CLOCK,
            PanelId::Weather => key::TAB_WEATHER,
            PanelId::Train => key::TAB_TRAIN,
            PanelId::Tools => key::TAB_TOOLS,
            PanelId::Shelf => key::TAB_SHELF,
            PanelId::TaskMgr => key::TAB_TASKMGR,
            PanelId::Clipboard => key::TAB_CLIPBOARD,
            PanelId::Capture => key::TAB_CAPTURE,
            PanelId::Controls => key::TAB_CONTROLS,
            PanelId::Favorites => key::TAB_FAVORITES,
        };
        i18n::text_in(language, key)
    }

    /// 日本語のタブ名。
    pub fn title_ja(self) -> &'static str {
        self.title_in(i18n::Language::Ja)
    }

    /// Segoe Fluent Icons glyph for the tab.
    pub fn glyph(self) -> char {
        match self {
            PanelId::Calendar => '\u{E787}',
            PanelId::Notes => '\u{E70B}',
            PanelId::Sticky => '\u{E8C3}',
            PanelId::TextTemplate => '\u{E8A5}',
            PanelId::Todo => '\u{E73A}',
            PanelId::Timer => '\u{E916}',
            PanelId::Clock => '\u{E823}',
            PanelId::Weather => '\u{E706}',
            PanelId::Train => '\u{E7C0}',
            PanelId::Tools => '\u{E90F}',
            PanelId::Shelf => '\u{E7B8}',
            PanelId::TaskMgr => '\u{E9D9}',
            PanelId::Clipboard => '\u{E77F}',
            PanelId::Capture => '\u{E722}',
            PanelId::Controls => '\u{E713}',
            PanelId::Favorites => '\u{E734}',
        }
    }
}

/// Panels in config order; unknown names and duplicates are dropped.
pub fn panel_order(names: &[String]) -> Vec<PanelId> {
    let mut out = Vec::new();
    for id in names.iter().filter_map(|n| PanelId::from_config_name(n)) {
        if !out.contains(&id) {
            out.push(id);
        }
    }
    out
}

/// `tabs` の設定順。未知の名前と重複を除き、空になったら全タブの既定順に戻す。
pub fn tab_order(names: &[String]) -> Vec<PanelId> {
    let order = panel_order(names);
    if order.is_empty() { ALL.to_vec() } else { order }
}

/// What a panel may use while handling input or events.
pub struct Ctx<'a> {
    pub cfg: &'a Config,
    pub tx: &'a EventSender,
    pub hwnd: HWND,
    pub dev: &'a RenderDevice,
}

/// A small live indicator shown on the collapsed strip (live activity, unread dot).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct StripIndicator {
    pub glyph: char,
    pub color: Rgba,
}

/// One tab of the expanded island. Bool returns mean "needs redraw".
pub trait Panel {
    fn id(&self) -> PanelId;
    fn on_open(&mut self, ctx: &mut Ctx);
    fn on_close(&mut self, ctx: &mut Ctx);
    fn draw(&mut self, p: &mut Painter, area: RectF, hits: &mut Vec<HitRegion>);
    fn on_action(&mut self, a: &Action, ctx: &mut Ctx) -> bool;
    fn on_event(&mut self, e: &AppEvent, ctx: &mut Ctx) -> bool;
    fn strip_indicator(&self, _theme: &Theme) -> Option<StripIndicator> {
        None
    }
    /// How often the open panel needs redrawing (e.g. a moving seek wave);
    /// `None` when it only changes on events.
    fn tick_ms(&self) -> Option<u32> {
        None
    }
    /// How often the app ticks this panel while the island is closed, for
    /// something that must finish on time (a countdown).
    fn background_tick_ms(&self) -> Option<u32> {
        None
    }
    /// A typed character while the panel has keyboard focus.
    fn on_char(&mut self, _c: char, _ctx: &mut Ctx) -> bool {
        false
    }
    /// A key that types nothing (arrows) while the panel has the keyboard.
    fn on_key(&mut self, _key: VIRTUAL_KEY, _ctx: &mut Ctx) -> bool {
        false
    }
    /// The active text input's caret (DIP, panel coordinates), for the
    /// IME's composition window.
    fn caret_rect(&self) -> Option<RectF> {
        None
    }
    /// The right mouse button was released at a point of the island.
    fn on_context_menu(&mut self, _x: f32, _y: f32, _ctx: &mut Ctx) -> bool {
        false
    }
    /// The mouse button went down at a point of the island; true: the panel
    /// wants to know where it goes (`on_press_move`) until it is up.
    fn on_press(&mut self, _x: f32, _y: f32, _ctx: &mut Ctx) -> bool {
        false
    }
    fn on_press_move(&mut self, _x: f32, _y: f32) {}
    /// The button came up after `on_press` claimed it.
    fn on_press_end(&mut self, _x: f32, _y: f32, _ctx: &mut Ctx) -> bool {
        false
    }
    /// Where the pointer is (before a wheel turn). True when the panel's
    /// drawing changed and needs a redraw.
    fn on_hover(&mut self, _x: f32, _y: f32, _ctx: &mut Ctx) -> bool {
        false
    }
    /// The pointer is over the panel: a tooltip to show at the cursor, if any.
    /// `max_w` is the screen width in DIPs.
    fn hover_tooltip(&self, _p: &Painter, _max_w: f32) -> Option<MeasuredTooltip> {
        None
    }
    /// The pointer left the island. True when the drawing changed.
    fn on_leave(&mut self) -> bool {
        false
    }
    /// The pointer is over a vertical resize handle, or dragging one.
    fn wants_vertical_resize_cursor(&self) -> bool {
        false
    }
    /// The cursor over content that has no hit region of its own, such as
    /// a text field. `None` leaves the decision to the hit regions.
    fn cursor_at(&self, _x: f32, _y: f32) -> Option<CursorKind> {
        None
    }
    /// In use though the pointer is elsewhere: the island stays open.
    fn holds_open(&self) -> bool {
        false
    }
    /// Mouse wheel over the open panel (120 per notch, positive = away).
    fn on_wheel(&mut self, _delta: i32) -> bool {
        false
    }
    /// The island was shown or hidden (fullscreen app, paused).
    fn on_visibility(&mut self, _visible: bool) {}
    /// Popups the panel wants shown (reminders, a timer, tool notes).
    fn take_popups(&mut self) -> Vec<crate::popups::PopupKind> {
        Vec::new()
    }
    /// A countdown to show on the closed island while nothing plays.
    fn countdown(&self) -> Option<String> {
        None
    }
    /// Something live to show on the closed island (a live activity).
    fn live(&self) -> Option<Live> {
        None
    }
}

/// What the closed island shows for a live activity.
pub struct Live {
    pub art: Option<windows::Win32::Graphics::Direct2D::ID2D1Bitmap1>,
    pub color: crate::config::Rgba,
    pub playing: bool,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn panel_order_keeps_config_order_drops_unknown_and_dupes() {
        let names = ["clipboard", "bogus", "calendar", "clipboard"].map(String::from);
        assert_eq!(panel_order(&names), [PanelId::Clipboard, PanelId::Calendar]);
    }

    #[test]
    fn tab_order_falls_back_to_every_tab_when_empty_or_unknown() {
        assert_eq!(tab_order(&[]), ALL);
        assert_eq!(tab_order(&["bogus".into()]), ALL);
        assert_eq!(tab_order(&["notes".into(), "bogus".into(), "notes".into()]), [PanelId::Notes]);
    }

    #[test]
    fn keyboard_tab_switching_skips_hidden_tabs() {
        let order = [PanelId::Clipboard, PanelId::Calendar];
        assert_eq!(step_tab(&order, PanelId::Clipboard, true), Some(PanelId::Calendar));
        assert_eq!(step_tab(&order, PanelId::Clipboard, false), Some(PanelId::Calendar));
        assert_eq!(step_tab(&order, PanelId::Notes, true), Some(PanelId::Clipboard));
        assert_eq!(step_tab(&order, PanelId::Notes, false), Some(PanelId::Calendar));
        assert_eq!(first_tab(&order), Some(PanelId::Clipboard));
    }

    #[test]
    fn config_names_round_trip() {
        let names = crate::config::Config::default().panels;
        let order = panel_order(&names);
        assert_eq!(order.len(), names.len());
        assert_eq!(order.iter().map(|id| id.config_name()).collect::<Vec<_>>(), names);
        assert_eq!(PanelId::from_config_name("CALENDAR"), Some(PanelId::Calendar));
    }
}
