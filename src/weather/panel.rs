//! The Weather tab: the current sky, the next hours and the next days.
//!
//! Several places can be kept; the subtab strip shows them in saved order.
//! The first generation's location tabs, source choices and Yahoo/JMA providers are
//! not here; its hourly interval, daily forecast and refresh are.
use std::collections::{BTreeMap, HashMap};

use windows::Win32::Foundation::HWND;
use windows::Win32::UI::Input::KeyboardAndMouse::{
    VIRTUAL_KEY, VK_DOWN, VK_ESCAPE, VK_LEFT, VK_RETURN, VK_RIGHT, VK_UP,
};

use super::{
    DayAhead, HourAhead, PlaceCandidate, Report, Trouble, degrees, degrees_unit, fahrenheit,
};
use crate::config::{Rgba, TempUnit, Theme, WeatherSource};
use crate::events::AppEvent;
use crate::i18n::{self, key};
use crate::layout::RectF;
use crate::log;
use crate::panels::{Ctx, Panel, PanelId};
use crate::settings::edit::{save_key, save_keys, toml_array, toml_string};
use crate::timer::now_ms;
use crate::ui::cursor::CursorKind;
use crate::ui::field::Field;
use crate::ui::hit::{Action, HitRegion};
use crate::ui::painter::{
    Align, Painter, TextStyle, draw_label_button, label_button_width_for, tab_chip_width_for,
};
use crate::ui::reorder::{self, ReorderDrag};
use crate::ui::tooltip::{IconTips, MeasuredTooltip, measure_label};

const FRESH_MS: u64 = 30 * 60_000;
/// After a failure, opening the tab again tries once more.
const RETRY_MS: u64 = 20_000;
const TOP_H: f32 = 28.0;
const GAP: f32 = 8.0;
const CARD_W: f32 = 66.0;
const CARD_GAP: f32 = 6.0;
const TILE_ALPHA: u8 = 0x10;

const GLYPH_ADD: char = '\u{E710}';
const GLYPH_EDIT: char = '\u{E70F}';
const GLYPH_REMOVE: char = '\u{E74D}';
const GLYPH_REFRESH: char = '\u{E72C}';
const GLYPH_BACK: char = '\u{E76B}';
const GLYPH_FORWARD: char = '\u{E76C}';

/// What the top strip needs: place chips on the left, controls on the right.
#[derive(Default)]
struct TopLayout {
    height: f32,
    chips: Vec<(usize, RectF)>,
    add: RectF,
    edit: Option<RectF>,
    remove: Option<RectF>,
    unit: RectF,
    source: RectF,
    refresh: RectF,
    title: Option<RectF>,
}

/// Places chips left to right, wrapping to a full-width row when one does
/// not fit beside the controls.
struct Flow {
    x: f32,
    y: f32,
    right: f32,
    full_right: f32,
    row_h: f32,
}

impl Flow {
    fn new(right: f32, full_right: f32, row_h: f32) -> Self {
        Flow { x: 4.0, y: 0.0, right, full_right, row_h }
    }

    fn put(&mut self, wanted: f32, min: f32, h: f32) -> RectF {
        if self.right - self.x < min && (self.x > 4.0 || self.right < self.full_right) {
            self.x = 4.0;
            self.y += self.row_h;
            self.right = self.full_right;
        }
        let w = wanted.min((self.right - self.x).max(0.0));
        let r = RectF {
            x: self.x,
            y: self.y + (self.row_h - h) / 2.0,
            w,
            h,
        };
        self.x += w + 4.0;
        r
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Editing {
    New,
    Place(usize),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum PressEnd {
    Nothing,
    Handled,
    SelectPlace(usize),
    Changed,
}


#[derive(Clone, Debug, PartialEq)]
pub enum WeatherAction {
    /// The next/previous saved place.
    Step(isize),
    /// A subtab was clicked.
    SelectPlace(usize),
    AddPlace,
    EditPlace,
    RemovePlace,
    SwitchUnit,
    /// Use the next source for this place only.
    CycleSource,
    Refresh,
    SetInterval(u32),
    ScrollHours(i32),
    /// A geocoding candidate was chosen.
    PickCandidate(usize),
    /// Save the typed text as it is.
    UseTyped,
    /// The proxy's sign-in page, then a retry.
    OpenAuth,
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum WeatherTip {
    AddPlace,
    EditPlace,
    RemovePlace,
    Refresh,
    EarlierHours,
    LaterHours,
}

fn weather_tip_key(tip: WeatherTip) -> &'static str {
    match tip {
        WeatherTip::AddPlace => key::WEATHER_ADD_PLACE,
        WeatherTip::EditPlace => key::WEATHER_EDIT_PLACE,
        WeatherTip::RemovePlace => key::TIP_REMOVE_PLACE,
        WeatherTip::Refresh => key::TIP_REFRESH,
        WeatherTip::EarlierHours => key::TIP_EARLIER_HOURS,
        WeatherTip::LaterHours => key::TIP_LATER_HOURS,
    }
}

pub struct WeatherPanel {
    places: Vec<String>,
    selected: usize,
    units: TempUnit,
    interval: u32,
    field: Field,
    field_rect: RectF,
    field_pressed: bool,
    editing: Option<Editing>,
    reports: HashMap<String, Report>,
    troubles: HashMap<String, Trouble>,
    asked: HashMap<String, u64>,
    waiting: Option<String>,
    hour_scroll: f32,
    hour_max_scroll: f32,
    hour_row: RectF,
    over_hours: bool,
    source: WeatherSource,
    /// Per-place overrides of `source`.
    place_sources: BTreeMap<String, WeatherSource>,
    open: bool,
    /// When to try again after the sign-in page was opened.
    retry_at: Option<u64>,
    /// Geocoding candidates for the place being typed.
    candidates: Vec<PlaceCandidate>,
    candidate_sel: usize,
    searching: bool,
    /// The query the current candidates (or "no result") belong to.
    searched: String,
    search_error: Option<Trouble>,
    /// Last drawn place chips, with their index into `places`.
    chip_rects: Vec<(usize, RectF)>,
    /// The whole subtab strip, for accepting a drop.
    chip_area: RectF,
    drag: Option<ReorderDrag>,
    tips: IconTips<WeatherTip>,
}

impl Default for WeatherPanel {
    fn default() -> Self {
        WeatherPanel {
            places: Vec::new(),
            selected: 0,
            units: TempUnit::Auto,
            interval: 3,
            field: Field::default(),
            field_rect: RectF::default(),
            field_pressed: false,
            editing: None,
            reports: HashMap::new(),
            troubles: HashMap::new(),
            asked: HashMap::new(),
            waiting: None,
            hour_scroll: 0.0,
            hour_max_scroll: 0.0,
            hour_row: RectF::default(),
            over_hours: false,
            source: WeatherSource::Yahoo,
            place_sources: BTreeMap::new(),
            open: false,
            retry_at: None,
            candidates: Vec::new(),
            candidate_sel: 0,
            searching: false,
            searched: String::new(),
            chip_rects: Vec::new(),
            chip_area: RectF::default(),
            drag: None,
            search_error: None,
            tips: IconTips::default(),
        }
    }
}

fn faint(c: Rgba, a: u8) -> Rgba {
    Rgba(c.0, c.1, c.2, a)
}

fn open_url(url: &str) {
    use windows::Win32::UI::Shell::ShellExecuteW;
    use windows::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;
    use windows::core::{HSTRING, w};
    unsafe {
        ShellExecuteW(
            None,
            w!("open"),
            &HSTRING::from(url),
            None,
            None,
            SW_SHOWNORMAL,
        );
    }
}

fn style(size: f32, weight: u16, color: Rgba) -> TextStyle {
    TextStyle {
        size,
        weight,
        color,
        ..TextStyle::default()
    }
}

/// Whether to ask for the weather again on opening the tab.
fn stale(asked: Option<u64>, failed: bool, now: u64) -> bool {
    let keep = if failed { RETRY_MS } else { FRESH_MS };
    asked.is_none_or(|t| now.saturating_sub(t) >= keep)
}

/// The selected subtab after the list changed length.
fn clamp_selection(selected: usize, len: usize) -> usize {
    selected.min(len.saturating_sub(1))
}

fn icon_button(
    p: &mut Painter,
    r: RectF,
    glyph: char,
    action: WeatherAction,
    hits: &mut Vec<HitRegion>,
    tips: &mut IconTips<WeatherTip>,
    tip: WeatherTip,
) {
    let theme = p.theme.clone();
    p.round_rect(r, r.h.min(r.w) / 2.0, faint(theme.text, TILE_ALPHA));
    p.icon(glyph, r, 12.0, theme.subtext);
    hits.push(HitRegion {
        rect: r,
        action: Action::Weather(action),
        drag: false,
    });
    tips.push(r, tip);
}

fn weather_words(words: &str, sky: super::sky::Sky) -> &str {
    if words.is_empty() {
        super::sky_words(sky)
    } else {
        i18n::text(words)
    }
}

fn speed_text(speed: f32) -> String {
    if (speed.fract()).abs() < 0.05 {
        format!("{speed:.0}")
    } else {
        format!("{speed:.1}")
    }
}

fn rain_detail(hour: &HourAhead, source: WeatherSource) -> String {
    let label = i18n::text(key::WEATHER_RAIN_SHORT);
    // Yahoo shows an amount on its current page; the other sources show a
    // probability. Each also keeps whatever the other kind it does provide.
    let (first, second) = match source {
        WeatherSource::Yahoo => (
            hour.rain_mm.map(|mm| format!("{label} {mm:.1}mm")),
            hour.precipitation.map(|p| format!("{label} {p}%")),
        ),
        _ => (
            hour.precipitation.map(|p| format!("{label} {p}%")),
            hour.rain_mm.map(|mm| format!("{label} {mm:.1}mm")),
        ),
    };
    first.or(second).unwrap_or_default()
}

fn wind_detail(hour: &HourAhead) -> String {
    let label = i18n::text(key::WEATHER_WIND);
    match (hour.wind_dir.is_empty(), hour.wind > 0.0) {
        (false, true) => format!("{label} {} {}m/s", hour.wind_dir, speed_text(hour.wind)),
        (false, false) => format!("{label} {}", hour.wind_dir),
        (true, true) => format!("{label} {}m/s", speed_text(hour.wind)),
        (true, false) => String::new(),
    }
}

impl WeatherPanel {
    fn move_field(&mut self, x: f32, y: f32) {
        if self.field_pressed {
            self.field.drag(x, y);
            return;
        }
        let to = self.drop_index_at(x, y);
        if let Some(drag) = self.drag.as_mut() {
            drag.follow(x, y, to);
        }
    }

    fn press_field(&mut self, x: f32, y: f32, ctx: &mut Ctx) -> bool {
        if self.editing.is_none() || !self.field_rect.contains(x, y) {
            self.field_pressed = false;
            return false;
        }
        self.field.focus(ctx.hwnd);
        self.field.press(x, y);
        self.field_pressed = true;
        true
    }
    /// A press on the place strip: starts a drag and drops any field drag
    /// left over from an earlier press.
    fn start_reorder(&mut self, x: f32, y: f32) -> bool {
        self.field_pressed = false;
        let Some(&(index, rect)) = self
            .chip_rects
            .iter()
            .find(|(_, rect)| rect.contains(x, y))
        else {
            return false;
        };
        self.drag = Some(ReorderDrag::new(index, x, y, rect));
        true
    }

    /// Finishes a press without needing the UI context. The caller saves a
    /// `Changed` result and performs a click result.
    fn end_press(&mut self, x: f32, y: f32) -> PressEnd {
        self.field_pressed = false;
        let Some(drag) = self.drag.take() else {
            return PressEnd::Nothing;
        };
        if !drag.moved {
            return self
                .chip_rects
                .iter()
                .find(|(_, rect)| rect.contains(x, y))
                .map_or(PressEnd::Handled, |&(index, _)| PressEnd::SelectPlace(index));
        }
        if let Some(to) = self.drop_index_at(x, y)
            && reorder::move_element(&mut self.places, drag.from, to)
        {
            self.selected = reorder::selected_after_move(
                self.selected,
                drag.from,
                to,
                self.places.len(),
            );
            return PressEnd::Changed;
        }
        PressEnd::Handled
    }


    pub fn new() -> Self {
        Self::default()
    }

    fn current(&self) -> Option<&str> {
        self.places.get(self.selected).map(String::as_str)
    }

    fn report(&self) -> Option<&Report> {
        self.reports.get(self.current()?)
    }

    /// Follows the settings; another list of places may change the selection.
    fn follow(&mut self, ctx: &Ctx) {
        let w = &ctx.cfg.weather;
        if self.source != w.source {
            self.reports.clear();
            self.troubles.clear();
            self.asked.clear();
            self.waiting = None;
        }
        self.source = w.source;
        self.place_sources = w.place_sources.clone();
        self.units = w.units;
        self.interval = if w.interval == 1 { 1 } else { 3 };
        self.places = w.places.clone();
        if let Some(i) = self.places.iter().position(|p| p == &w.place) {
            self.selected = i;
        }
        self.selected = clamp_selection(self.selected, self.places.len());
    }

    fn current_source(&self) -> WeatherSource {
        self.current()
            .and_then(|place| self.place_sources.get(place))
            .copied()
            .unwrap_or(self.source)
    }

    fn ask(&mut self, ctx: &Ctx) {
        let Some(place) = self.current().map(str::to_string) else {
            return;
        };
        let failed = self.troubles.contains_key(&place);
        if !stale(self.asked.get(&place).copied(), failed, now_ms()) {
            return;
        }
        if self.waiting.as_deref() == Some(place.as_str()) {
            return;
        }
        self.asked.insert(place.clone(), now_ms());
        self.waiting = Some(place.clone());
        super::fetch(place, self.current_source(), ctx.tx.clone());
    }

    fn clear_candidates(&mut self) {
        self.candidates.clear();
        self.candidate_sel = 0;
        self.searching = false;
        self.searched.clear();
        self.search_error = None;
    }

    fn stop_editing(&mut self) {
        self.editing = None;
        self.field.release();
        self.clear_candidates();
    }

    fn start_editing(&mut self, editing: Editing, hwnd: HWND) {
        self.field.text = match editing {
            Editing::New => String::new(),
            Editing::Place(i) => self.places.get(i).cloned().unwrap_or_default(),
        };
        self.clear_candidates();
        self.editing = Some(editing);
        self.field.focus(hwnd);
    }

    fn save_places(&self) {
        let place = self.current().unwrap_or_default();
        let place_value = toml_string(place);
        let places_value = toml_array(&self.places);
        let keys = [
            ("place", place_value.as_str()),
            ("places", places_value.as_str()),
        ];
        if let Err(e) = save_keys("weather", &keys) {
            log::debug(&e);
        }
    }

    fn save_sources(&self) {
        let entries: Vec<String> = self
            .place_sources
            .iter()
            .map(|(place, source)| format!("{} = \"{}\"", toml_string(place), source.name()))
            .collect();
        let value = format!("{{ {} }}", entries.join(", "));
        if let Err(e) = save_key("weather", "place_sources", &value) {
            log::debug(&e);
        }
    }

    /// A URL or a Yahoo area code is saved as typed; anything else is looked
    /// up first so the user can choose the right town.
    fn is_direct(text: &str) -> bool {
        text.starts_with("http://")
            || text.starts_with("https://")
            || (text.contains('/')
                && text
                    .split('/')
                    .all(|p| !p.is_empty() && p.chars().all(|c| c.is_ascii_digit())))
    }

    fn start_search(&mut self, text: String, ctx: &Ctx) {
        self.searching = true;
        self.search_error = None;
        self.candidates.clear();
        self.candidate_sel = 0;
        self.searched = text.clone();
        super::geocode(text, ctx.tx.clone());
    }

    fn submit_edit(&mut self, ctx: &Ctx) {
        let text = self.field.text.trim().to_string();
        if text.is_empty() {
            return;
        }
        if Self::is_direct(&text) {
            self.save_edit(ctx);
            return;
        }
        if self.searching && self.searched == text {
            return;
        }
        if self.searched == text && !self.searching {
            if !self.candidates.is_empty() {
                self.pick_candidate(self.candidate_sel, ctx);
            } else if self.search_error.is_some() {
                self.start_search(text, ctx);
            } else {
                // Nothing found: a second Enter keeps the typed name.
                self.save_edit(ctx);
            }
            return;
        }
        self.start_search(text, ctx);
    }

    fn pick_candidate(&mut self, index: usize, ctx: &Ctx) {
        let Some(candidate) = self.candidates.get(index).cloned() else {
            return;
        };
        self.field.text = candidate.name;
        self.save_edit(ctx);
    }

    fn save_edit(&mut self, ctx: &Ctx) {
        let text = self.field.text.trim().to_string();
        let editing = self.editing;
        self.stop_editing();
        if text.is_empty() {
            return;
        }
        match editing {
            Some(Editing::New) => {
                if let Some(i) = self
                    .places
                    .iter()
                    .position(|p| p.eq_ignore_ascii_case(&text))
                {
                    self.selected = i;
                } else {
                    self.places.push(text);
                    self.selected = self.places.len() - 1;
                }
            }
            Some(Editing::Place(i)) if i < self.places.len() => {
                let old = std::mem::replace(&mut self.places[i], text);
                if old != self.places[i] {
                    self.reports.remove(&old);
                    self.troubles.remove(&old);
                    self.asked.remove(&old);
                    if let Some(source) = self.place_sources.remove(&old) {
                        self.place_sources.insert(self.places[i].clone(), source);
                    }
                    self.save_sources();
                }
                self.selected = i;
            }
            _ => return,
        }
        self.hour_scroll = 0.0;
        self.save_places();
        self.ask(ctx);
    }

    fn remove_selected(&mut self, ctx: &Ctx) {
        if self.selected >= self.places.len() {
            return;
        }
        let old = self.places.remove(self.selected);
        self.reports.remove(&old);
        self.troubles.remove(&old);
        self.asked.remove(&old);
        if self.place_sources.remove(&old).is_some() {
            self.save_sources();
        }
        self.selected = clamp_selection(self.selected, self.places.len());
        self.hour_scroll = 0.0;
        self.save_places();
        self.ask(ctx);
    }

    fn step(&mut self, delta: isize, ctx: &Ctx) {
        if self.places.len() < 2 {
            return;
        }
        let n = self.places.len() as isize;
        self.selected = (self.selected as isize + delta).rem_euclid(n) as usize;
        self.hour_scroll = 0.0;
        self.save_places();
        self.ask(ctx);
    }

    fn cycle_source(&mut self, ctx: &Ctx) {
        let Some(place) = self.current().map(str::to_string) else {
            return;
        };
        let next = match self.current_source() {
            WeatherSource::Yahoo => WeatherSource::OpenMeteo,
            WeatherSource::OpenMeteo => WeatherSource::Jma,
            WeatherSource::Jma => WeatherSource::Yahoo,
        };
        if next == self.source {
            self.place_sources.remove(&place);
        } else {
            self.place_sources.insert(place.clone(), next);
        }
        self.reports.remove(&place);
        self.troubles.remove(&place);
        self.asked.remove(&place);
        if self.waiting.as_deref() == Some(place.as_str()) {
            self.waiting = None;
        }
        self.save_sources();
        self.ask(ctx);
    }

    /// Places the subtab chips and the controls, wrapping chips onto full
    /// width rows when they meet the controls.
    fn top_layout(&self, p: &Painter, w: f32) -> TopLayout {
        let mut out = TopLayout {
            height: TOP_H,
            ..TopLayout::default()
        };
        if self.editing.is_some() {
            return out;
        }
        let theme = &p.theme;
        let unit = match self.units {
            TempUnit::Auto => i18n::text(key::OPT_AUTO),
            TempUnit::Celsius => "°C",
            TempUnit::Fahrenheit => "°F",
        };
        let unit_style = TextStyle {
            align: Align::Center,
            ..style(11.5, 600, theme.text)
        };
        let unit_w = label_button_width_for(p, unit, &unit_style, 8.0, false).max(40.0);
        let source = match self.current_source() {
            WeatherSource::Yahoo => "Yahoo",
            WeatherSource::OpenMeteo => "Meteo",
            WeatherSource::Jma => "JMA",
        };
        let source_style = TextStyle {
            align: Align::Center,
            ..style(11.0, 600, theme.accent)
        };
        let source_w = label_button_width_for(p, source, &source_style, 8.0, false).max(40.0);
        let mut right = w - 4.0;
        right -= unit_w;
        out.unit = RectF {
            x: right,
            y: 2.0,
            w: unit_w,
            h: TOP_H - 4.0,
        };
        right -= 4.0 + source_w;
        out.source = RectF {
            x: right,
            y: 2.0,
            w: source_w,
            h: TOP_H - 4.0,
        };
        right -= 4.0 + 26.0;
        out.refresh = RectF {
            x: right,
            y: 2.0,
            w: 26.0,
            h: TOP_H - 4.0,
        };
        let controls_left = (right - 8.0).max(40.0);
        if self.places.is_empty() {
            let add_x = (controls_left - 26.0).max(4.0);
            out.title = Some(RectF {
                x: 4.0,
                y: 0.0,
                w: (add_x - 8.0).max(0.0),
                h: TOP_H,
            });
            out.add = RectF {
                x: add_x,
                y: 2.0,
                w: 26.0,
                h: TOP_H - 4.0,
            };
            return out;
        }
        let chip_style = style(11.5, 600, theme.text);
        let mut flow = Flow::new(controls_left, (w - 4.0).max(controls_left), TOP_H);
        for (i, place) in self.places.iter().enumerate() {
            let shown = self.reports.get(place).map_or(place.as_str(), |r| r.place.as_str());
            let width = tab_chip_width_for(p, shown, &chip_style, 9.0, 34.0);
            out.chips.push((i, flow.put(width, 34.0, 24.0)));
        }
        out.add = flow.put(26.0, 26.0, 24.0);
        out.edit = Some(flow.put(26.0, 26.0, 24.0));
        out.remove = Some(flow.put(26.0, 26.0, 24.0));
        out.height = flow.y + TOP_H;
        out
    }

    /// The place index a drop at `(x, y)` would insert at, or `None` when
    /// the pointer is outside the subtab strip.
    fn drop_index_at(&self, x: f32, y: f32) -> Option<usize> {
        if !self.chip_area.contains(x, y) {
            return None;
        }
        let rects: Vec<RectF> = self.chip_rects.iter().map(|(_, rect)| *rect).collect();
        let at = reorder::nearest_slot_2d(&rects, x, y)?;
        self.chip_rects.get(at).map(|(index, _)| *index)
    }

    fn draw_locations(
        &mut self,
        p: &mut Painter,
        r: RectF,
        hits: &mut Vec<HitRegion>,
        layout: &TopLayout,
    ) {
        self.chip_rects.clear();
        self.chip_area = r;
        let theme = p.theme.clone();
        let at = |local: RectF| RectF {
            x: r.x + local.x,
            y: r.y + local.y,
            ..local
        };
        p.round_rect(r, 10.0, faint(theme.text, TILE_ALPHA));
        if self.editing.is_some() {
            self.field_rect = r;
            let inner = RectF {
                x: r.x + 12.0,
                w: (r.w - 24.0).max(0.0),
                ..r
            };
            self.field
                .draw(p, inner, i18n::text(key::WEATHER_PLACE_HINT), 12.5);
            return;
        }
        if let Some(title) = layout.title {
            let title = at(title);
            p.text(
                i18n::text(key::WEATHER_TITLE),
                title,
                &TextStyle {
                    size: 13.0,
                    weight: 600,
                    color: theme.text,
                    ellipsis: true,
                    ..TextStyle::default()
                },
            );
        }
        for (i, chip) in &layout.chips {
            let Some(place) = self.places.get(*i) else {
                continue;
            };
            let selected = *i == self.selected;
            let rect = at(*chip);
            let dragged = self
                .drag
                .is_some_and(|drag| drag.moved && drag.from == *i);
            let mut color = if selected { theme.accent } else { theme.text };
            if dragged {
                color = faint(color, 0x38);
            }
            let chip_style = TextStyle {
                size: 11.5,
                weight: 600,
                color,
                align: Align::Center,
                ..TextStyle::default()
            };
            p.round_rect(
                rect,
                rect.h / 2.0,
                faint(
                    if selected { theme.accent } else { theme.text },
                    if dragged {
                        0x08
                    } else if selected {
                        0x38
                    } else {
                        TILE_ALPHA
                    },
                ),
            );
            let shown = self.reports.get(place).map_or(place.as_str(), |r| r.place.as_str());
            draw_label_button(p, rect, shown, &chip_style);
            hits.push(HitRegion {
                rect,
                action: Action::Weather(WeatherAction::SelectPlace(*i)),
                drag: false,
            });
            self.chip_rects.push((*i, rect));
        }
        if let Some(drag) = self.drag.filter(|drag| drag.moved) {
            if let Some(to) = drag.to.filter(|to| *to != drag.from)
                && let Some((_, target)) = self
                    .chip_rects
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
            if let Some(place) = self.places.get(drag.from) {
                let ghost = RectF {
                    x: drag.x - drag.grab.0,
                    y: drag.y - drag.grab.1,
                    w: drag.size.0,
                    h: drag.size.1,
                };
                reorder::draw_ghost_box(p, ghost, ghost.h / 2.0, &theme);
                let shown = self
                    .reports
                    .get(place)
                    .map_or(place.as_str(), |r| r.place.as_str());
                draw_label_button(
                    p,
                    ghost,
                    shown,
                    &TextStyle {
                        size: 11.5,
                        weight: 600,
                        color: faint(theme.text, 0xC0),
                        align: Align::Center,
                        ..TextStyle::default()
                    },
                );
            }
        }
        icon_button(
            p,
            at(layout.add),
            GLYPH_ADD,
            WeatherAction::AddPlace,
            hits,
            &mut self.tips,
            WeatherTip::AddPlace,
        );
        if let Some(edit) = layout.edit {
            icon_button(
                p,
                at(edit),
                GLYPH_EDIT,
                WeatherAction::EditPlace,
                hits,
                &mut self.tips,
                WeatherTip::EditPlace,
            );
        }
        if let Some(remove) = layout.remove {
            icon_button(
                p,
                at(remove),
                GLYPH_REMOVE,
                WeatherAction::RemovePlace,
                hits,
                &mut self.tips,
                WeatherTip::RemovePlace,
            );
        }
        let unit = match self.units {
            TempUnit::Auto => i18n::text(key::OPT_AUTO),
            TempUnit::Celsius => "°C",
            TempUnit::Fahrenheit => "°F",
        };
        let unit_style = TextStyle {
            align: Align::Center,
            ..style(11.5, 600, theme.text)
        };
        let unit_rect = at(layout.unit);
        p.round_rect(unit_rect, unit_rect.h / 2.0, faint(theme.text, 0x18));
        draw_label_button(p, unit_rect, unit, &unit_style);
        hits.push(HitRegion {
            rect: unit_rect,
            action: Action::Weather(WeatherAction::SwitchUnit),
            drag: false,
        });
        let source = match self.current_source() {
            WeatherSource::Yahoo => "Yahoo",
            WeatherSource::OpenMeteo => "Meteo",
            WeatherSource::Jma => "JMA",
        };
        let source_style = TextStyle {
            align: Align::Center,
            ..style(11.0, 600, theme.accent)
        };
        let source_rect = at(layout.source);
        p.round_rect(source_rect, source_rect.h / 2.0, faint(theme.accent, 0x28));
        draw_label_button(p, source_rect, source, &source_style);
        hits.push(HitRegion {
            rect: source_rect,
            action: Action::Weather(WeatherAction::CycleSource),
            drag: false,
        });
        icon_button(
            p,
            at(layout.refresh),
            GLYPH_REFRESH,
            WeatherAction::Refresh,
            hits,
            &mut self.tips,
            WeatherTip::Refresh,
        );
    }

    fn draw_candidates(&self, p: &mut Painter, r: RectF, hits: &mut Vec<HitRegion>) {
        let theme = p.theme.clone();
        let (title, color) = if self.searching {
            (i18n::text(key::WEATHER_SEARCHING), theme.subtext)
        } else if let Some(trouble) = self.search_error {
            let k = match trouble {
                Trouble::NoSuchPlace => key::WEATHER_NO_PLACE,
                Trouble::Offline => key::WEATHER_OFFLINE,
                Trouble::AuthRequired => key::AUTH_REQUIRED,
            };
            (i18n::text(k), theme.subtext)
        } else if self.candidates.is_empty() {
            (i18n::text(key::WEATHER_NO_PLACE), theme.subtext)
        } else {
            (self.searched.as_str(), theme.text)
        };
        p.text(title, RectF { h: 20.0, ..r }, &style(12.0, 600, color));
        let footer_h = if !self.searching && !self.searched.is_empty() {
            34.0
        } else {
            0.0
        };
        let visible = (((r.h - 24.0 - footer_h) / 28.0).floor().max(0.0) as usize)
            .min(6)
            .max(usize::from(!self.candidates.is_empty()));
        let first = self.candidate_sel.saturating_add(1).saturating_sub(visible);
        let mut y = r.y + 24.0;
        for (i, candidate) in self.candidates.iter().enumerate().skip(first).take(visible) {
            let row = RectF {
                x: r.x,
                y,
                w: r.w,
                h: 26.0,
            };
            if i == self.candidate_sel {
                p.round_rect(row, 7.0, faint(theme.accent, 0x28));
            }
            let label = candidate.label();
            p.text(
                &label,
                RectF {
                    x: row.x + 8.0,
                    w: (row.w - 16.0).max(0.0),
                    ..row
                },
                &TextStyle {
                    size: 12.0,
                    color: theme.text,
                    ellipsis: true,
                    ..TextStyle::default()
                },
            );
            hits.push(HitRegion {
                rect: row,
                action: Action::Weather(WeatherAction::PickCandidate(i)),
                drag: false,
            });
            y += 28.0;
        }
        if !self.searching && !self.searched.is_empty() {
            let label = i18n::text(key::WEATHER_USE_TYPED);
            let label_style = TextStyle {
                size: 11.0,
                weight: 600,
                color: theme.text,
                align: Align::Center,
                ..TextStyle::default()
            };
            let w = label_button_width_for(p, label, &label_style, 10.0, false)
                .min(r.w);
            let button = RectF {
                x: r.x,
                y: r.y + r.h - 28.0,
                w,
                h: 26.0,
            };
            p.round_rect(button, button.h / 2.0, faint(theme.text, TILE_ALPHA));
            draw_label_button(p, button, label, &label_style);
            hits.push(HitRegion {
                rect: button,
                action: Action::Weather(WeatherAction::UseTyped),
                drag: false,
            });
        }
    }

    fn draw_welcome(&self, p: &mut Painter, r: RectF, hits: &mut Vec<HitRegion>) {
        let theme = p.theme.clone();
        let mid = |size, weight, color| TextStyle {
            align: Align::Center,
            ..style(size, weight, color)
        };
        let side = if r.h < 150.0 {
            0.0
        } else {
            84.0f32.min(r.h * 0.35)
        };
        if side > 0.0 {
            super::sky::draw(
                p,
                RectF {
                    x: r.x + (r.w - side) / 2.0,
                    y: r.y + 6.0,
                    w: side,
                    h: side,
                },
                super::sky::Sky::Partly,
                true,
            );
        }
        p.text(
            i18n::text(key::WEATHER_TITLE),
            RectF {
                y: r.y + side + 12.0,
                h: 24.0,
                ..r
            },
            &mid(17.0, 600, theme.text),
        );
        p.text(
            i18n::text(key::WEATHER_TYPE_PLACE),
            RectF {
                y: r.y + side + 40.0,
                h: 20.0,
                ..r
            },
            &mid(12.0, 400, theme.subtext),
        );
        let label = i18n::text(key::WEATHER_ADD_PLACE);
        let label_style = TextStyle {
            color: theme.accent,
            align: Align::Center,
            ..style(12.5, 600, theme.accent)
        };
        let w = label_button_width_for(p, label, &label_style, 14.0, false)
            .min((r.w - 32.0).max(0.0));
        let by = (r.y + side + 72.0).min((r.y + r.h - 36.0).max(r.y));
        let b = RectF {
            x: r.x + (r.w - w) / 2.0,
            y: by,
            w,
            h: 32.0,
        };
        p.round_rect(b, b.h / 2.0, faint(theme.accent, 0x38));
        draw_label_button(p, b, label, &label_style);
        hits.push(HitRegion {
            rect: b,
            action: Action::Weather(WeatherAction::AddPlace),
            drag: false,
        });
    }

    fn draw_status(&self, p: &mut Painter, r: RectF, place: &str, hits: &mut Vec<HitRegion>) {
        let theme = p.theme.clone();
        let mid = |size, weight, color| TextStyle {
            align: Align::Center,
            ..style(size, weight, color)
        };
        let loading = self.waiting.as_deref() == Some(place);
        let note = if loading {
            i18n::text(key::WEATHER_LOOKING)
        } else {
            match self.troubles.get(place) {
                Some(Trouble::NoSuchPlace) => i18n::text(key::WEATHER_NO_PLACE),
                Some(Trouble::Offline) => i18n::text(key::WEATHER_OFFLINE),
                Some(Trouble::AuthRequired) => i18n::text(key::AUTH_REQUIRED),
                None => i18n::text(key::WEATHER_TYPE_PLACE),
            }
        };
        let compact = r.h < 104.0;
        p.text(
            place,
            RectF {
                y: r.y + if compact { 4.0 } else { 12.0 },
                h: if compact { 18.0 } else { 22.0 },
                ..r
            },
            &mid(if compact { 13.0 } else { 15.0 }, 600, theme.text),
        );
        p.text(
            note,
            RectF {
                y: r.y + if compact { 24.0 } else { 42.0 },
                h: if compact { 16.0 } else { 20.0 },
                ..r
            },
            &mid(if compact { 11.0 } else { 12.0 }, 400, theme.subtext),
        );
        if !loading {
            let label = i18n::text(key::WEATHER_EDIT_PLACE);
            let label_style = TextStyle {
                align: Align::Center,
                ..style(12.0, 600, theme.text)
            };
            let w = label_button_width_for(p, label, &label_style, 12.0, false)
                .min((r.w - 16.0).max(0.0));
            let b = if compact {
                RectF {
                    x: r.x + (r.w - w) / 2.0,
                    y: r.y + r.h - 32.0,
                    w,
                    h: 28.0,
                }
            } else {
                RectF {
                    x: r.x + (r.w - w) / 2.0,
                    y: r.y + 74.0,
                    w,
                    h: 30.0,
                }
            };
            p.round_rect(b, b.h / 2.0, faint(theme.text, TILE_ALPHA));
            draw_label_button(p, b, label, &label_style);
            hits.push(HitRegion {
                rect: b,
                action: Action::Weather(WeatherAction::EditPlace),
                drag: false,
            });
        }
    }

    fn draw_current(&self, p: &mut Painter, r: RectF, w: &Report, theme: &Theme) {
        let f = fahrenheit(self.units, &w.country);
        let full = r.h >= 96.0;
        let tiny = r.h < 58.0;
        let left = RectF {
            w: (r.w - if full { 100.0 } else { 72.0 }).max(0.0),
            ..r
        };
        p.text(
            &w.place,
            RectF {
                h: if full {
                    18.0
                } else if tiny {
                    14.0
                } else {
                    15.0
                },
                ..left
            },
            &style(if full { 12.5 } else { 11.5 }, 600, theme.text),
        );
        p.text(
            &degrees_unit(w.now, f),
            RectF {
                y: r.y
                    + if full {
                        17.0
                    } else if tiny {
                        13.0
                    } else {
                        14.0
                    },
                h: if full {
                    48.0
                } else if tiny {
                    16.0
                } else {
                    28.0
                },
                ..left
            },
            &style(
                if full {
                    38.0
                } else if tiny {
                    18.0
                } else {
                    26.0
                },
                600,
                theme.text,
            ),
        );
        let words = format!(
            "{}, {} {}",
            i18n::text(&w.words),
            i18n::text(key::WEATHER_FEELS),
            degrees(w.feels, f)
        );
        if full {
            p.text(
                &words,
                RectF {
                    y: r.y + 64.0,
                    h: 16.0,
                    ..left
                },
                &style(11.5, 400, theme.text),
            );
            if let Some(today) = w.days.first() {
                let range = format!(
                    "{} {} – {}",
                    i18n::text(key::WEATHER_TODAY),
                    degrees(today.low, f),
                    degrees(today.high, f)
                );
                p.text(
                    &range,
                    RectF {
                        y: r.y + 80.0,
                        h: 16.0,
                        ..left
                    },
                    &style(11.5, 400, theme.subtext),
                );
            }
        } else if tiny {
            let mut line = words;
            if let Some(today) = w.days.first() {
                line = format!(
                    "{line} · {} – {}",
                    degrees(today.low, f),
                    degrees(today.high, f)
                );
            }
            p.text(
                &line,
                RectF {
                    y: r.y + r.h - 14.0,
                    h: 14.0,
                    ..left
                },
                &style(10.0, 400, theme.text),
            );
        } else {
            p.text(
                &words,
                RectF {
                    y: r.y + r.h - 16.0,
                    h: 14.0,
                    ..left
                },
                &style(10.5, 400, theme.text),
            );
        }
        let side = if full {
            88.0f32.min(r.h)
        } else if tiny {
            40.0f32.min(r.h)
        } else {
            56.0f32.min(r.h)
        };
        super::sky::draw(
            p,
            RectF {
                x: r.x + r.w - side,
                y: r.y + (r.h - side) / 2.0,
                w: side,
                h: side,
            },
            w.sky,
            w.is_day,
        );
    }

    fn draw_hourly(
        &mut self,
        p: &mut Painter,
        r: RectF,
        report: &Report,
        hits: &mut Vec<HitRegion>,
    ) {
        let theme = p.theme.clone();
        let head = RectF { h: 16.0, ..r };
        p.text(
            i18n::text(key::WEATHER_HOURLY),
            head,
            &style(11.5, 600, theme.subtext),
        );

        let yahoo = report.source == WeatherSource::Yahoo;
        let interval = if yahoo { 3 } else { self.interval.max(1) };
        let intervals: &[u32] = if yahoo { &[3] } else { &[3, 1] };
        let mut right = r.x + r.w;
        for &hours in intervals {
            let label = if hours == 1 { "1h" } else { "3h" };
            let selected = interval == hours;
            let label_style = TextStyle {
                color: if selected {
                    theme.accent
                } else {
                    theme.subtext
                },
                align: Align::Center,
                ..style(10.5, 600, theme.text)
            };
            let w = label_button_width_for(p, label, &label_style, 6.0, false);
            right -= w;
            let b = RectF {
                x: right,
                y: head.y,
                w,
                h: head.h,
            };
            p.round_rect(
                b,
                5.0,
                faint(theme.text, if selected { 0x28 } else { TILE_ALPHA }),
            );
            draw_label_button(p, b, label, &label_style);
            if !yahoo {
                hits.push(HitRegion {
                    rect: b,
                    action: Action::Weather(WeatherAction::SetInterval(hours)),
                    drag: false,
                });
            }
            right -= 4.0;
        }

        let hours: Vec<&HourAhead> = report
            .hours
            .iter()
            .enumerate()
            .filter(|(i, h)| *i == 0 || h.hour as u32 % interval == 0)
            .map(|(_, h)| h)
            .collect();
        let row = RectF {
            y: r.y + 22.0,
            h: (r.h - 22.0).max(0.0),
            ..r
        };
        self.hour_row = row;
        if hours.is_empty() || row.h < 30.0 {
            self.hour_max_scroll = 0.0;
            return;
        }
        let total = hours.len() as f32 * CARD_W + (hours.len().saturating_sub(1)) as f32 * CARD_GAP;
        self.hour_max_scroll = (total - row.w).max(0.0);
        self.hour_scroll = self.hour_scroll.clamp(0.0, self.hour_max_scroll);
        if self.hour_max_scroll > 0.0 {
            let arrow_y = RectF {
                y: head.y,
                w: 18.0,
                h: head.h,
                ..head
            };
            let left = RectF {
                x: right - 42.0,
                ..arrow_y
            };
            let right_a = RectF {
                x: right - 20.0,
                ..arrow_y
            };
            let on = self.hour_scroll > 0.5;
            p.icon(
                GLYPH_BACK,
                left,
                9.0,
                if on {
                    theme.text
                } else {
                    faint(theme.subtext, 0x55)
                },
            );
            if on {
                hits.push(HitRegion {
                    rect: left,
                    action: Action::Weather(WeatherAction::ScrollHours(-1)),
                    drag: false,
                });
                self.tips.push(left, WeatherTip::EarlierHours);
            }
            let on = self.hour_scroll < self.hour_max_scroll - 0.5;
            p.icon(
                GLYPH_FORWARD,
                right_a,
                9.0,
                if on {
                    theme.text
                } else {
                    faint(theme.subtext, 0x55)
                },
            );
            if on {
                hits.push(HitRegion {
                    rect: right_a,
                    action: Action::Weather(WeatherAction::ScrollHours(1)),
                    drag: false,
                });
                self.tips.push(right_a, WeatherTip::LaterHours);
            }
        }

        let small = |size, color| TextStyle {
            size,
            weight: 500,
            color,
            ..TextStyle::default()
        };
        let f = fahrenheit(self.units, &report.country);
        p.push_clip(row);
        for (i, h) in hours.iter().enumerate() {
            let x = row.x + i as f32 * (CARD_W + CARD_GAP) - self.hour_scroll;
            if x + CARD_W < row.x || x > row.x + row.w {
                continue;
            }
            let card = RectF {
                x,
                y: row.y,
                w: CARD_W,
                h: row.h,
            };
            let now = i == 0;
            p.round_rect(
                card,
                10.0,
                faint(
                    if now { theme.accent } else { theme.text },
                    if now { 0x28 } else { TILE_ALPHA },
                ),
            );
            let time = if now {
                i18n::text(key::WEATHER_NOW).to_string()
            } else {
                h.time()
            };
            p.text(
                &time,
                RectF {
                    x: card.x,
                    y: card.y + 5.0,
                    w: card.w,
                    h: 14.0,
                },
                &TextStyle {
                    align: Align::Center,
                    ..small(10.5, if now { theme.accent } else { theme.subtext })
                },
            );
            let roomy = card.h >= 108.0;
            let side = if roomy { 28.0 } else { 26.0 };
            let sky = RectF {
                x: card.x + (card.w - side) / 2.0,
                y: card.y + if roomy { 19.0 } else { 18.0 },
                w: side,
                h: side,
            };
            super::sky::draw(p, sky, h.sky, h.is_day);
            let temp_y = if roomy {
                card.y + 48.0
            } else {
                card.y + card.h - 20.0
            };
            p.text(
                &degrees(h.temp, f),
                RectF {
                    x: card.x,
                    y: temp_y,
                    w: card.w,
                    h: 17.0,
                },
                &TextStyle {
                    align: Align::Center,
                    ..style(13.0, 600, theme.text)
                },
            );
            if roomy {
                let words = weather_words(&h.words, h.sky);
                let rain = rain_detail(h, report.source);
                let humidity = h
                    .humidity
                    .map(|n| format!("{} {n}%", i18n::text(key::WEATHER_HUMIDITY)))
                    .unwrap_or_default();
                let wind = wind_detail(h);
                let mut y = card.y + 68.0;
                for line in [words, rain.as_str(), humidity.as_str(), wind.as_str()] {
                    if line.is_empty() {
                        continue;
                    }
                    p.text(
                        line,
                        RectF {
                            x: card.x + 1.0,
                            y,
                            w: card.w - 2.0,
                            h: 10.0,
                        },
                        &TextStyle {
                            align: Align::Center,
                            ..small(8.5, theme.subtext)
                        },
                    );
                    y += 11.0;
                }
            } else {
                let words = weather_words(&h.words, h.sky);
                p.text(
                    words,
                    RectF {
                        x: card.x + 1.0,
                        y: card.y + 44.0,
                        w: card.w - 2.0,
                        h: 10.0,
                    },
                    &TextStyle {
                        align: Align::Center,
                        ..small(8.5, theme.subtext)
                    },
                );
            }
        }
        p.pop_clip();
    }

    fn draw_daily(&self, p: &mut Painter, r: RectF, report: &Report) {
        let theme = p.theme.clone();
        let count = if report.source == WeatherSource::Yahoo {
            super::YAHOO_DAYS
        } else {
            super::DAYS
        };
        let days: Vec<&DayAhead> = report.days.iter().take(count).collect();
        if days.is_empty() {
            return;
        }
        let gap = 6.0;
        let w = ((r.w - gap * (days.len().saturating_sub(1)) as f32) / days.len() as f32).max(0.0);
        let f = fahrenheit(self.units, &report.country);
        for (i, d) in days.iter().enumerate() {
            let card = RectF {
                x: r.x + i as f32 * (w + gap),
                w,
                ..r
            };
            p.round_rect(card, 10.0, faint(theme.text, TILE_ALPHA));
            let roomy = card.h >= 118.0;
            let name = if i == 0 {
                i18n::text(key::WEATHER_TODAY).to_string()
            } else {
                d.day.text("ddd")
            };
            p.text(
                &name,
                RectF {
                    y: card.y + if roomy { 6.0 } else { 4.0 },
                    h: if roomy { 16.0 } else { 14.0 },
                    ..card
                },
                &TextStyle {
                    align: Align::Center,
                    ..style(11.0, 600, theme.text)
                },
            );
            if roomy {
                p.text(
                    &d.day.text("d MMM"),
                    RectF {
                        y: card.y + 22.0,
                        h: 14.0,
                        ..card
                    },
                    &TextStyle {
                        align: Align::Center,
                        ..style(9.5, 400, theme.subtext)
                    },
                );
            }
            let sky_h = if roomy {
                (card.h * 0.32).clamp(24.0, 44.0)
            } else {
                24.0
            };
            super::sky::draw(
                p,
                RectF {
                    x: card.x + (card.w - if roomy { 40.0 } else { 30.0 }) / 2.0,
                    y: card.y + if roomy { 38.0 } else { 20.0 },
                    w: if roomy { 40.0 } else { 30.0 },
                    h: sky_h,
                },
                d.sky,
                true,
            );
            if card.h >= 132.0 {
                p.text(
                    weather_words(&d.words, d.sky),
                    RectF {
                        y: card.y + card.h - 54.0,
                        h: 11.0,
                        ..card
                    },
                    &TextStyle {
                        align: Align::Center,
                        ..style(9.0, 400, theme.subtext)
                    },
                );
            }
            let range = format!("{} / {}", degrees(d.low, f), degrees(d.high, f));
            p.text(
                &range,
                RectF {
                    y: card.y + card.h - if roomy { 38.0 } else { 20.0 },
                    h: 16.0,
                    ..card
                },
                &TextStyle {
                    align: Align::Center,
                    ..style(11.5, 600, theme.text)
                },
            );
            if roomy && let Some(rain) = d.precipitation {
                let detail = format!("{} {rain}%", i18n::text(key::WEATHER_RAIN_SHORT));
                p.text(
                    &detail,
                    RectF {
                        y: card.y + card.h - 20.0,
                        h: 14.0,
                        ..card
                    },
                    &TextStyle {
                        align: Align::Center,
                        ..style(9.5, 400, theme.subtext)
                    },
                );
            }
        }
    }

    fn draw_auth_banner(&self, p: &mut Painter, r: RectF, hits: &mut Vec<HitRegion>) {
        let theme = p.theme.clone();
        p.round_rect(r, 8.0, faint(theme.accent, 0x30));
        p.text(
            i18n::text(key::AUTH_REQUIRED),
            RectF {
                x: r.x + 10.0,
                w: (r.w - 128.0).max(0.0),
                ..r
            },
            &TextStyle {
                size: 11.0,
                weight: 600,
                color: theme.text,
                ellipsis: true,
                ..TextStyle::default()
            },
        );
        let label = i18n::text(key::AUTH_OPEN_SITE);
        let style = TextStyle {
            size: 10.5,
            weight: 600,
            color: theme.text,
            align: Align::Center,
            ..TextStyle::default()
        };
        let w = label_button_width_for(p, label, &style, 8.0, false);
        let button = RectF {
            x: r.x + r.w - 8.0 - w,
            y: r.y + 3.0,
            w,
            h: (r.h - 6.0).max(0.0),
        };
        p.round_rect(button, button.h / 2.0, faint(theme.accent, 0x50));
        draw_label_button(p, button, label, &style);
        hits.push(HitRegion {
            rect: button,
            action: Action::Weather(WeatherAction::OpenAuth),
            drag: false,
        });
    }

    fn draw_report(
        &mut self,
        p: &mut Painter,
        r: RectF,
        report: &Report,
        hits: &mut Vec<HitRegion>,
    ) {
        let theme = p.theme.clone();
        let mut y = r.y;
        let current_h = if r.h >= 300.0 {
            96.0
        } else {
            (r.h * 0.30).clamp(44.0, 80.0)
        };
        self.draw_current(p, RectF { h: current_h, ..r }, report, &theme);
        y += current_h + GAP;

        let left = r.y + r.h - y;
        let summary = r.h < 175.0;
        let hourly_h = if summary {
            0.0
        } else if left >= 250.0 {
            136.0
        } else if left >= 175.0 {
            104.0
        } else {
            0.0
        };
        if hourly_h > 0.0 {
            self.draw_hourly(
                p,
                RectF {
                    y,
                    h: hourly_h,
                    ..r
                },
                report,
                hits,
            );
            y += hourly_h + GAP;
        }
        let footer_h = 16.0;
        let daily_h = if summary {
            0.0
        } else {
            (r.y + r.h - y - footer_h - 4.0).min(140.0)
        };
        if daily_h >= 70.0 {
            self.draw_daily(p, RectF { y, h: daily_h, ..r }, report);
        }

        let source = match report.source {
            WeatherSource::Yahoo => i18n::text(key::WEATHER_SOURCE_YAHOO),
            WeatherSource::OpenMeteo => i18n::text(key::WEATHER_SOURCE_OPENMETEO),
            WeatherSource::Jma => i18n::text(key::WEATHER_SOURCE_JMA),
        };
        let mut updated = format!(
            "{} · {} {}",
            source,
            i18n::text(key::WEATHER_UPDATED),
            report.updated
        );
        if report.cached {
            updated.push_str(&format!(" · {}", i18n::text(key::WEATHER_CACHED)));
        }
        p.text(
            &updated,
            RectF {
                y: r.y + r.h - footer_h,
                h: footer_h,
                ..r
            },
            &style(10.0, 400, theme.subtext),
        );
    }
}

impl Panel for WeatherPanel {
    fn id(&self) -> PanelId {
        PanelId::Weather
    }

    fn on_open(&mut self, ctx: &mut Ctx) {
        self.open = true;
        self.follow(ctx);
        self.ask(ctx);
    }

    fn on_close(&mut self, _ctx: &mut Ctx) {
        self.open = false;
        self.stop_editing();
    }

    fn draw(&mut self, p: &mut Painter, area: RectF, hits: &mut Vec<HitRegion>) {
        self.tips.clear();
        self.hour_row = RectF::default();
        self.hour_max_scroll = 0.0;
        let layout = self.top_layout(p, area.w);
        let top = RectF {
            h: layout.height,
            ..area
        };
        self.draw_locations(p, top, hits, &layout);
        let body = RectF {
            y: area.y + layout.height + GAP,
            h: (area.h - layout.height - GAP).max(0.0),
            ..area
        };
        if self.editing.is_some()
            && (self.searching || !self.candidates.is_empty() || !self.searched.is_empty())
        {
            self.draw_candidates(p, body, hits);
            return;
        }
        if self.places.is_empty() {
            self.draw_welcome(p, body, hits);
            return;
        }
        let Some(place) = self.current().map(str::to_string) else {
            return;
        };
        match self.reports.get(&place).cloned() {
            Some(report) => {
                let mut body = body;
                if report.auth_required {
                    let banner = RectF { h: 28.0, ..body };
                    self.draw_auth_banner(p, banner, hits);
                    body.y += 34.0;
                    body.h = (body.h - 34.0).max(0.0);
                }
                self.draw_report(p, body, &report, hits);
            }
            None => {
                if self.troubles.get(&place) == Some(&Trouble::AuthRequired) {
                    let banner = RectF { h: 28.0, ..body };
                    self.draw_auth_banner(p, banner, hits);
                    let rest = RectF {
                        y: body.y + 34.0,
                        h: (body.h - 34.0).max(0.0),
                        ..body
                    };
                    self.draw_status(p, rest, &place, hits);
                } else {
                    self.draw_status(p, body, &place, hits)
                }
            }
        }
    }

    fn on_press(&mut self, x: f32, y: f32, ctx: &mut Ctx) -> bool {
        if self.editing.is_some() {
            return self.press_field(x, y, ctx);
        }
        self.start_reorder(x, y)
    }
    fn cursor_at(&self, x: f32, y: f32) -> Option<CursorKind> {
        (self.editing.is_some() && self.field_rect.contains(x, y)).then_some(CursorKind::Text)
    }

    fn on_press_end(&mut self, x: f32, y: f32, ctx: &mut Ctx) -> bool {
        self.field_pressed = false;
        match self.end_press(x, y) {
            PressEnd::Nothing => false,
            PressEnd::Handled => true,
            PressEnd::SelectPlace(index) => {
                self.selected = index;
                self.hour_scroll = 0.0;
                self.save_places();
                self.ask(ctx);
                true
            }
            PressEnd::Changed => {
                self.save_places();
                true
            }
        }
    }

    fn on_action(&mut self, a: &Action, ctx: &mut Ctx) -> bool {
        let Action::Weather(a) = a else { return false };
        match *a {
            WeatherAction::Step(delta) => self.step(delta, ctx),
            WeatherAction::SelectPlace(i) => {
                if i < self.places.len() {
                    self.selected = i;
                    self.hour_scroll = 0.0;
                    self.save_places();
                    self.ask(ctx);
                }
            }
            WeatherAction::AddPlace => self.start_editing(Editing::New, ctx.hwnd),
            WeatherAction::EditPlace => {
                if self.selected < self.places.len() {
                    self.start_editing(Editing::Place(self.selected), ctx.hwnd);
                }
            }
            WeatherAction::RemovePlace => self.remove_selected(ctx),
            WeatherAction::CycleSource => self.cycle_source(ctx),
            WeatherAction::PickCandidate(i) => self.pick_candidate(i, ctx),
            WeatherAction::UseTyped => self.save_edit(ctx),
            WeatherAction::SwitchUnit => {
                let country = self.report().map_or("", |r| r.country.as_str());
                let to = if fahrenheit(self.units, country) {
                    TempUnit::Celsius
                } else {
                    TempUnit::Fahrenheit
                };
                match save_key("weather", "units", &toml_string(to.name())) {
                    Ok(_) => self.units = to,
                    Err(e) => log::debug(&e),
                }
            }
            WeatherAction::Refresh => {
                if let Some(place) = self.current().map(str::to_string) {
                    self.asked.remove(&place);
                    self.ask(ctx);
                }
            }
            WeatherAction::SetInterval(hours) => {
                self.interval = if hours == 1 { 1 } else { 3 };
                self.hour_scroll = 0.0;
                if let Err(e) = save_key("weather", "interval", &self.interval.to_string()) {
                    log::debug(&e);
                }
            }
            WeatherAction::ScrollHours(direction) => {
                self.hour_scroll = (self.hour_scroll
                    + direction as f32 * (CARD_W + CARD_GAP) * 3.0)
                    .clamp(0.0, self.hour_max_scroll);
            }
            WeatherAction::OpenAuth => {
                let place = self.current().unwrap_or_default().to_string();
                let url = self
                    .report()
                    .filter(|r| !r.auth_url.is_empty())
                    .map(|r| r.auth_url.clone())
                    .unwrap_or_else(|| super::auth_url_for(self.source, &place));
                open_url(&url);
                self.retry_at = Some(now_ms() + 5_000);
            }
        }
        true
    }

    fn on_event(&mut self, e: &AppEvent, ctx: &mut Ctx) -> bool {
        match e {
            AppEvent::Weather { place, answer } => {
                if self.waiting.as_deref() == Some(place.as_str()) {
                    self.waiting = None;
                }
                match answer {
                    Ok(report) => {
                        self.reports.insert(place.clone(), report.clone());
                        self.troubles.remove(place);
                    }
                    Err(trouble) => {
                        self.troubles.insert(place.clone(), *trouble);
                    }
                }
                self.current() == Some(place.as_str())
            }
            AppEvent::WeatherPlaces { query, answer } => {
                if self.editing.is_none() || self.searched != *query {
                    return false;
                }
                self.searching = false;
                match answer {
                    Ok(candidates) => {
                        self.candidates = candidates.clone();
                        self.candidate_sel = 0;
                        self.search_error = None;
                    }
                    Err(trouble) => {
                        self.candidates.clear();
                        self.search_error = Some(*trouble);
                    }
                }
                true
            }
            AppEvent::TimerTick => {
                let Some(at) = self.retry_at else {
                    return false;
                };
                if now_ms() < at {
                    return false;
                }
                self.retry_at = None;
                if let Some(place) = self.current().map(str::to_string) {
                    self.asked.remove(&place);
                    self.ask(ctx);
                }
                true
            }
            AppEvent::ConfigChanged => {
                self.follow(ctx);
                self.ask(ctx);
                true
            }
            _ => false,
        }
    }

    fn background_tick_ms(&self) -> Option<u32> {
        (self.open && self.retry_at.is_some()).then_some(1_000)
    }

    fn on_char(&mut self, c: char, ctx: &mut Ctx) -> bool {
        if self.editing.is_none() {
            return false;
        }
        match c {
            '\r' => self.submit_edit(ctx),
            '\u{1b}' => self.stop_editing(),
            c => {
                self.field.on_char(c, ctx.hwnd);
                self.clear_candidates();
            }
        }
        true
    }

    fn on_key(&mut self, key: VIRTUAL_KEY, ctx: &mut Ctx) -> bool {
        if key == VK_ESCAPE && self.drag.take().is_some() {
            return true;
        }
        if self.editing.is_none() {
            return match key {
                VK_LEFT => {
                    self.step(-1, ctx);
                    true
                }
                VK_RIGHT => {
                    self.step(1, ctx);
                    true
                }
                _ => false,
            };
        }
        if self.field.on_key(key) {
            return true;
        }
        match key {
            VK_RETURN => self.submit_edit(ctx),
            VK_ESCAPE => self.stop_editing(),
            VK_UP | VK_DOWN if !self.candidates.is_empty() => {
                let n = self.candidates.len();
                self.candidate_sel = if key == VK_UP {
                    (self.candidate_sel + n - 1) % n
                } else {
                    (self.candidate_sel + 1) % n
                };
            }
            _ => return false,
        }
        true
    }

    fn caret_rect(&self) -> Option<RectF> {
        if self.editing.is_some() {
            self.field.caret_rect()
        } else {
            None
        }
    }

    fn holds_open(&self) -> bool {
        self.drag.is_some() || (self.editing.is_some() && self.field.has_keyboard())
    }


    fn on_press_move(&mut self, x: f32, y: f32) {
        self.move_field(x, y);
    }

    fn on_hover(&mut self, x: f32, y: f32, _ctx: &mut Ctx) -> bool {
        self.over_hours = self.hour_row.contains(x, y);
        self.tips.hover(x, y)
    }

    fn hover_tooltip(&self, p: &Painter, max_w: f32) -> Option<MeasuredTooltip> {
        if self.drag.is_some() {
            return None;
        }
        measure_label(p, i18n::text(weather_tip_key(self.tips.current()?)), max_w)
    }

    fn on_leave(&mut self) -> bool {
        self.over_hours = false;
        self.tips.leave()
    }

    fn on_wheel(&mut self, delta: i32) -> bool {
        if !self.over_hours || self.hour_max_scroll <= 0.0 {
            return false;
        }
        self.hour_scroll = (self.hour_scroll - delta as f32 / 120.0 * (CARD_W + CARD_GAP) * 2.0)
            .clamp(0.0, self.hour_max_scroll);
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn subtab_selection_is_clamped_when_the_list_shrinks() {
        assert_eq!(clamp_selection(1, 3), 1);
        assert_eq!(clamp_selection(4, 3), 2);
        assert_eq!(clamp_selection(4, 0), 0);
    }

    #[test]
    fn weather_is_asked_again_after_half_an_hour_or_sooner_after_a_failure() {
        assert!(stale(None, false, 0));
        assert!(!stale(Some(0), false, FRESH_MS - 1));
        assert!(stale(Some(0), false, FRESH_MS));
        assert!(!stale(Some(0), true, RETRY_MS - 1));
        assert!(stale(Some(0), true, RETRY_MS));
    }

    #[test]
    fn weather_controls_stay_in_their_panel_and_tabs_keep_their_whole_hit_rect() {
        use crate::ui::hit::hit_test;
        use crate::ui::painter::shot;
        use crate::ui::tabs::{TabBar, draw_tabs};

        for w in [520.0, 700.0, 900.0] {
            let full = RectF {
                x: 0.0,
                y: 0.0,
                w,
                h: 500.0,
            };
            let mut panel = WeatherPanel::new();
            let mut bar = TabBar {
                offset: f32::MAX,
                ensure_active: false,
                ..TabBar::default()
            };
            let mut area = RectF::default();
            let mut hits = Vec::new();
            let _ = shot::drawn(
                &shot::device(),
                (w as u32, 500),
                1.0,
                (0, 0),
                Rgba(0, 0, 0, 0),
                |p| {
                    area = draw_tabs(
                        p,
                        full,
                        &crate::panels::ALL,
                        PanelId::Weather,
                        &mut bar,
                        &mut hits,
                    );
                    p.push_clip(area);
                    panel.draw(p, area, &mut hits);
                    p.pop_clip();
                },
            );

            let outside = hits
                .iter()
                .filter(|h| matches!(&h.action, Action::Weather(_)))
                .find(|h| {
                    h.rect.x < area.x
                        || h.rect.y < area.y
                        || h.rect.x + h.rect.w > area.x + area.w
                        || h.rect.y + h.rect.h > area.y + area.h
                });
            assert!(
                outside.is_none(),
                "weather hit outside its panel at width {w}: {:?}",
                outside.map(|h| (&h.action, h.rect))
            );

            for id in [PanelId::Capture, PanelId::Controls] {
                let rect = hits
                    .iter()
                    .find(|h| h.action == Action::SelectTab(id))
                    .unwrap_or_else(|| panic!("no {id:?} tab hit at width {w}"))
                    .rect;
                for y in (rect.y.ceil() as i32)..((rect.y + rect.h).floor() as i32) {
                    for x in (rect.x.ceil() as i32)..((rect.x + rect.w).floor() as i32) {
                        let hit = hit_test(&hits, x as f32, y as f32)
                            .unwrap_or_else(|| panic!("no hit at {x},{y} in {id:?} at width {w}"));
                        assert_eq!(
                            &hit.action,
                            &Action::SelectTab(id),
                            "{id:?} tab covered at {x},{y} at width {w}"
                        );
                    }
                }
            }
        }
    }

    #[test]
    #[ignore = "a picture for the README"]
    fn picture_weather() {
        let day = |n: u8, sky, high, low| DayAhead {
            day: crate::calendar::dates::Day {
                year: 2026,
                month: 12,
                day: n,
            },
            sky,
            words: crate::weather::sky_words(sky).to_string(),
            high,
            low,
            precipitation: Some(20),
        };
        let hour = |hour, sky, temp| HourAhead {
            day: crate::calendar::dates::Day {
                year: 2026,
                month: 12,
                day: 7,
            },
            hour,
            sky,
            temp,
            words: crate::weather::sky_words(sky).to_string(),
            precipitation: Some(10),
            rain_mm: Some(0.2),
            humidity: Some(60),
            wind: 3.0,
            wind_dir: "NW".into(),
            is_day: true,
        };
        let report = Report {
            place: "Lisbon".into(),
            country: "PT".into(),
            now: 17.0,
            feels: 16.0,
            sky: super::super::sky::Sky::Partly,
            words: key::WEATHER_PARTLY_CLOUDY.to_string(),
            is_day: true,
            hours: (0..24)
                .map(|h| hour(h, super::super::sky::Sky::Partly, 17.0 - h as f32 / 3.0))
                .collect(),
            days: vec![
                day(7, super::super::sky::Sky::Partly, 19.0, 12.0),
                day(8, super::super::sky::Sky::Clear, 21.0, 11.0),
                day(9, super::super::sky::Sky::Rain, 16.0, 13.0),
                day(10, super::super::sky::Sky::Cloudy, 17.0, 12.0),
                day(11, super::super::sky::Sky::Clear, 20.0, 10.0),
            ],
            updated: "12:00".into(),
            source: WeatherSource::OpenMeteo,
            cached: false,
            auth_required: false,
            auth_url: String::new(),
        };
        let mut panel = WeatherPanel::new();
        panel.places = vec!["Lisbon".into()];
        panel.reports.insert("Lisbon".into(), report);
        crate::ui::painter::shot::tab(PanelId::Weather, |p, area, hits| panel.draw(p, area, hits));
    }

    fn chip_rect(x: f32) -> RectF {
        RectF {
            x,
            y: 0.0,
            w: 40.0,
            h: 28.0,
        }
    }

    fn centre(rect: RectF) -> (f32, f32) {
        (rect.x + rect.w / 2.0, rect.y + rect.h / 2.0)
    }

    #[test]
    fn a_place_drag_reorders_places_after_the_field_was_pressed() {
        let mut panel = WeatherPanel::new();
        panel.places = vec!["Oslo".into(), "York".into(), "Nice".into()];
        panel.selected = 0;
        panel.chip_rects = vec![
            (0, chip_rect(0.0)),
            (1, chip_rect(50.0)),
            (2, chip_rect(100.0)),
        ];
        panel.chip_area = RectF {
            x: 0.0,
            y: 0.0,
            w: 140.0,
            h: 28.0,
        };

        // Releasing the input must clear the old field press.
        panel.field_pressed = true;
        assert_eq!(panel.end_press(0.0, 0.0), PressEnd::Nothing);
        assert!(!panel.field_pressed);

        panel.field_pressed = true;
        let (x, y) = centre(panel.chip_rects[0].1);
        assert!(panel.start_reorder(x, y));
        assert!(!panel.field_pressed);

        let (x, y) = centre(panel.chip_rects[2].1);
        panel.on_press_move(x, y);
        let drag = panel.drag.unwrap();
        assert!(drag.moved);
        assert_eq!(drag.to, Some(2));
        assert_eq!(panel.end_press(x, y), PressEnd::Changed);
        assert_eq!(
            panel.places,
            vec!["York".to_string(), "Nice".to_string(), "Oslo".to_string()]
        );
        assert_eq!(panel.selected, 2);
    }

    #[test]
    fn moving_with_a_pressed_field_does_not_recurse_into_place_dragging() {
        let mut panel = WeatherPanel::new();
        let rect = chip_rect(0.0);
        panel.chip_rects = vec![(0, rect)];
        panel.chip_area = rect;
        panel.drag = Some(ReorderDrag::new(0, 20.0, 14.0, rect));
        let before = panel.drag;

        panel.field_pressed = true;
        panel.on_press_move(120.0, 14.0);

        assert_eq!(panel.drag, before);
    }

    #[test]
    fn every_weather_icon_tip_has_a_translation() {
        for tip in [
            WeatherTip::AddPlace,
            WeatherTip::EditPlace,
            WeatherTip::RemovePlace,
            WeatherTip::Refresh,
            WeatherTip::EarlierHours,
            WeatherTip::LaterHours,
        ] {
            let key = weather_tip_key(tip);
            assert!(!key.is_empty());
            for language in [i18n::Language::Ja, i18n::Language::En, i18n::Language::Ko] {
                let text = i18n::text_in(language, key);
                assert!(!text.is_empty(), "{language:?} {key}");
                assert_ne!(text, key, "{language:?} {key}");
            }
        }
    }
}
