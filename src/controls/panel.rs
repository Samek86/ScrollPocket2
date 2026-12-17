//! The Quick Controls tab, laid out like Windows' quick settings: volume
//! (with the output device) and brightness on the left, two pages of
//! tiles on the right, battery and a settings button underneath. The work
//! runs on a service thread that exists only while the tab is open.

use windows::Win32::System::SystemInformation::GetTickCount64;

use super::access::AccessItem;
use super::audio::detail::{AudioDetails, AudioWarning, Endpoint, EndpointState, Flow, Role, SessionState, TestEvent};
use super::project::{self, ProjectMode};
use super::service::{ControlAction, ControlsState, DetailKind, Service};
use super::system::KEYS_CAST;
use crate::config::{Rgba, Theme};
use crate::events::AppEvent;
use crate::i18n::{self, key};
use crate::layout::RectF;
use crate::panels::{Ctx, Panel, PanelId};
use crate::ui::hit::{Action, HitRegion};
use crate::ui::painter::{
    Align, Painter, TextStyle, draw_label_button, label_button_width_for,
};
use crate::ui::tooltip::{IconTips, MeasuredTooltip, measure_label};

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Slider {
    Volume,
    Brightness,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum TileId {
    Wifi,
    Bluetooth,
    Airplane,
    Accessibility,
    EnergySaver,
    LiveCaptions,
    NightLight,
    Hotspot,
    Nearby,
    Cast,
    Project,
    Mic,
}

#[derive(Clone, Debug, PartialEq)]
pub enum CtlAction {
    /// A slider's region; dragging it reports `Slide`.
    Slider(Slider),
    /// Dragged to a fraction; `true` when released.
    Slide(Slider, f32, bool),
    SpeakerMute,
    ShowOutputs,
    PickOutput(usize),
    /// The tile's switch.
    Toggle(TileId),
    /// The tile's › part, or a tile that opens something.
    More(TileId),
    Settings,
    /// Back from an in-island page to the tiles.
    Back,
    Rescan,
    /// The page's "More … settings" link.
    MoreSettings,
    /// The button under an empty page's text (see `detail_help`).
    Help,
    WifiRow(usize),
    BtRow(usize),
    AccessRow(AccessItem),
    ProjectRow(ProjectMode),
    CastRow,
    /// The volume card's sound-details button.
    OpenAudio,
    AudioToggleNotPresent(Flow),
    AudioSetDefault { flow: Flow, role: Role, id: String },
    AudioPickSession { pid: u32, flow: Flow },
    AudioAssign { pid: u32, flow: Flow, id: String },
    AudioResetSession { pid: u32, flow: Flow },
    AudioMicTest,
    AudioSpeakerTest,
    AudioPrivacy,
}

/// What sits at the right end of a page row.
#[derive(Clone, Debug, PartialEq)]
pub enum RowControl {
    None,
    Switch(bool),
    Button(&'static str),
}

/// One row of an in-island page (a network, a device, a switch).
#[derive(Clone, Debug, PartialEq)]
pub struct DetailRow {
    pub glyph: char,
    pub title: String,
    pub sub: Option<String>,
    /// Highlighted like Windows' connected or current row.
    pub selected: bool,
    pub control: RowControl,
    pub action: Option<CtlAction>,
}

const WIFI_BARS: [char; 5] = ['\u{E871}', '\u{E872}', '\u{E873}', '\u{E874}', '\u{E701}'];

fn row(glyph: char, title: &str, sub: Option<String>, selected: bool, control: RowControl, action: Option<CtlAction>) -> DetailRow {
    DetailRow { glyph, title: title.to_string(), sub, selected, control, action }
}

fn wifi_rows(st: &ControlsState, pending: Option<&str>) -> Vec<DetailRow> {
    st.networks
        .iter()
        .enumerate()
        .map(|(i, n)| {
            let sub = match (pending == Some(n.ssid.as_str()), n.connected, n.secure) {
                (true, _, _) => key::CTL_WORKING,
                (_, true, true) => key::CTL_CONNECTED_SECURED,
                (_, true, false) => key::CTL_CONNECTED,
                (_, false, true) => key::CTL_SECURED,
                (_, false, false) => key::CTL_OPEN_NETWORK,
            };
            let sub = i18n::text(sub);
            let button = i18n::text(if n.connected { key::CTL_DISCONNECT } else { key::CTL_CONNECT });
            let glyph = WIFI_BARS[usize::from(n.bars.min(4))];
            row(glyph, &n.ssid, Some(sub.into()), n.connected, RowControl::Button(button), Some(CtlAction::WifiRow(i)))
        })
        .collect()
}

fn bt_rows(st: &ControlsState, pending: Option<&str>) -> Vec<DetailRow> {
    st.bt_devices
        .iter()
        .enumerate()
        .map(|(i, d)| {
            let sub = i18n::text(if pending == Some(d.address.as_str()) {
                key::CTL_WORKING
            } else if d.connected {
                key::CTL_CONNECTED
            } else {
                key::CTL_PAIRED
            });
            let glyph = if d.audio { '\u{E7F6}' } else { '\u{E702}' };
            let (control, action) = if d.audio {
                (RowControl::Button(i18n::text(if d.connected { key::CTL_DISCONNECT } else { key::CTL_CONNECT })), Some(CtlAction::BtRow(i)))
            } else {
                (RowControl::None, None)
            };
            row(glyph, &d.name, Some(sub.into()), d.connected, control, action)
        })
        .collect()
}

fn access_rows(st: &ControlsState) -> Vec<DetailRow> {
    let a = &st.access;
    [
        (AccessItem::Magnifier, '\u{E71E}', i18n::text(key::CTL_MAGNIFIER), a.magnifier),
        (AccessItem::ColorFilters, '\u{E790}', i18n::text(key::CTL_COLOR_FILTERS), a.color_filters),
        (AccessItem::Narrator, '\u{ED1E}', i18n::text(key::CTL_NARRATOR), a.narrator),
        (AccessItem::MonoAudio, '\u{E767}', i18n::text(key::CTL_MONO_AUDIO), a.mono_audio),
        (AccessItem::LiveCaptions, '\u{ED1E}', i18n::text(key::CTL_LIVE_CAPTIONS), a.live_captions),
        (AccessItem::StickyKeys, '\u{E765}', i18n::text(key::CTL_STICKY_KEYS), a.sticky_keys),
        (AccessItem::VoiceAccess, '\u{E720}', i18n::text(key::CTL_VOICE_ACCESS), a.voice_access),
    ]
    .into_iter()
    .filter_map(|(item, glyph, title, on)| {
        let on = on?;
        Some(row(glyph, title, None, false, RowControl::Switch(on), Some(CtlAction::AccessRow(item))))
    })
    .collect()
}

fn project_rows(st: &ControlsState) -> Vec<DetailRow> {
    project::ALL
        .into_iter()
        .map(|m| {
            let glyph = match m {
                ProjectMode::PcOnly => '\u{E7F8}',
                ProjectMode::Duplicate => '\u{EBC6}',
                ProjectMode::Extend => '\u{E7F4}',
                ProjectMode::SecondOnly => '\u{E7F4}',
            };
            row(glyph, project::label(m), None, st.project == Some(m), RowControl::None, Some(CtlAction::ProjectRow(m)))
        })
        .collect()
}

fn cast_rows(st: &ControlsState) -> Vec<DetailRow> {
    st.cast_targets.iter().map(|n| row('\u{EC15}', n, None, false, RowControl::None, Some(CtlAction::CastRow))).collect()
}

/// The rows of an in-island page for the current state.
pub fn detail_rows(kind: DetailKind, st: &ControlsState, pending: Option<&str>) -> Vec<DetailRow> {
    match kind {
        DetailKind::Wifi => wifi_rows(st, pending),
        DetailKind::Bluetooth => bt_rows(st, pending),
        DetailKind::Accessibility => access_rows(st),
        DetailKind::Project => project_rows(st),
        DetailKind::Cast => cast_rows(st),
        DetailKind::Audio => Vec::new(),
    }
}

fn detail_title(kind: DetailKind) -> &'static str {
    match kind {
        DetailKind::Wifi => "Wi-Fi",
        DetailKind::Bluetooth => "Bluetooth",
        DetailKind::Accessibility => i18n::text(key::CTL_ACCESSIBILITY),
        DetailKind::Project => i18n::text(key::CTL_PROJECT),
        DetailKind::Cast => i18n::text(key::CTL_CAST),
        DetailKind::Audio => i18n::text(key::AUDIO_TITLE),
    }
}

/// (link text, Windows page) for the page's footer.
fn detail_link(kind: DetailKind) -> (&'static str, &'static str) {
    match kind {
        DetailKind::Wifi => (i18n::text(key::CTL_MORE_WIFI), "ms-settings:network-wifi"),
        DetailKind::Bluetooth => (i18n::text(key::CTL_MORE_BLUETOOTH), "ms-settings:bluetooth"),
        DetailKind::Accessibility => (i18n::text(key::CTL_MORE_ACCESSIBILITY), "ms-settings:easeofaccess"),
        DetailKind::Project | DetailKind::Cast => (i18n::text(key::CTL_MORE_DISPLAY), "ms-settings:display"),
        DetailKind::Audio => (i18n::text(key::AUDIO_MORE_SETTINGS), "ms-settings:sound"),
    }
}

/// What the page says when it has no rows.
fn detail_empty(kind: DetailKind, st: &ControlsState) -> &'static str {
    match kind {
        DetailKind::Bluetooth if !st.list_ready && st.list_slow => {
            i18n::text(key::CTL_BT_NOT_FOUND)
        }
        DetailKind::Wifi if !st.list_ready => i18n::text(key::CTL_LOOKING_WIFI),
        _ if !st.list_ready => i18n::text(key::CTL_LOOKING),
        DetailKind::Wifi if st.wifi == Some(false) => i18n::text(key::CTL_WIFI_OFF),
        DetailKind::Wifi => i18n::text(key::CTL_NO_NETWORKS),
        DetailKind::Bluetooth if st.bluetooth == Some(false) => i18n::text(key::CTL_BLUETOOTH_OFF),
        DetailKind::Bluetooth => i18n::text(key::CTL_NO_PAIRED),
        DetailKind::Cast => i18n::text(key::CTL_NO_CAST),
        DetailKind::Accessibility | DetailKind::Project => i18n::text(key::CTL_NOT_AVAILABLE),
        DetailKind::Audio => i18n::text(key::CTL_NOT_AVAILABLE),
    }
}

/// Windows' troubleshooters, offered when Windows itself is stuck.
const TROUBLESHOOT: &str = "ms-settings:troubleshoot";

/// A button under the empty page's text: (label, Windows page).
fn detail_help(kind: DetailKind, st: &ControlsState) -> Option<(&'static str, &'static str)> {
    (kind == DetailKind::Bluetooth && !st.list_ready && st.list_slow).then_some((i18n::text(key::CTL_TROUBLESHOOT), TROUBLESHOOT))
}

fn detail_kind_of(id: TileId) -> Option<DetailKind> {
    Some(match id {
        TileId::Wifi => DetailKind::Wifi,
        TileId::Bluetooth => DetailKind::Bluetooth,
        TileId::Accessibility => DetailKind::Accessibility,
        TileId::Project => DetailKind::Project,
        TileId::Cast => DetailKind::Cast,
        TileId::Mic => DetailKind::Audio,
        _ => return None,
    })
}

/// How a tile looks: on (accent), off, or not on this PC (greyed).
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum TileState {
    On,
    Off,
    Missing,
}

/// What clicking a tile does.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum TileKind {
    /// The whole tile switches.
    Switch,
    /// Left part switches, › opens more (Wi-Fi, Bluetooth).
    Split,
    /// Opens something; `true` draws a ›.
    Open(bool),
}

#[derive(Clone, Debug, PartialEq)]
pub struct TileSpec {
    pub id: TileId,
    pub glyph: char,
    pub label: String,
    pub state: TileState,
    pub kind: TileKind,
}

pub const TILE_COLUMNS: usize = 3;
/// Every quick-settings item has this height; rows scroll vertically.
pub const TILE_ITEM_H: f32 = 74.0;
/// Slider updates go out at most this often while dragging (~30 Hz).
const SEND_EVERY_MS: u64 = 33;
const GAP: f32 = 8.0;
// 10 top + 28 heading + 6 gap + 16 slider + 6 gap + 24 device chip + 10 bottom.
const VOLUME_CARD_H: f32 = 100.0;
// 10 top + 28 heading + 6 gap + 16 slider + 10 bottom.
const BRIGHTNESS_CARD_H: f32 = 70.0;
// The compact layouts still fit above these heights.
const VOLUME_CARD_MIN_H: f32 = 66.0;
const BRIGHTNESS_CARD_MIN_H: f32 = 44.0;
const CARD_RADIUS: f32 = 14.0;
const TILE_RADIUS: f32 = 12.0;
const LABEL_H: f32 = 20.0;
const FOOT_H: f32 = 22.0;
const HELP_H: f32 = 28.0;
const ROW_H: f32 = 28.0;
const DETAIL_ROW_H: f32 = 42.0;
const HEAD_H: f32 = 30.0;
const WHEEL_STEP: f32 = 42.0;
const DANGER: Rgba = Rgba(0xFF, 0x45, 0x3A, 0xFF);
const DANGER_ON_LIGHT: Rgba = Rgba(0xC4, 0x2B, 0x23, 0xFF);
const GLYPH_MUTE: char = '\u{E74F}';
const GLYPH_VOLUME: [char; 4] = ['\u{E992}', '\u{E993}', '\u{E994}', '\u{E995}'];
const GLYPH_SUN: char = '\u{E706}';
const GLYPH_SPEAKERS: char = '\u{E7F5}';
const GLYPH_CHEVRON: char = '\u{E76C}';
const GLYPH_BACK: char = '\u{E72B}';
const GLYPH_CHECK: char = '\u{E73E}';
const GLYPH_GEAR: char = '\u{E713}';
const GLYPH_REFRESH: char = '\u{E72C}';
const GLYPH_BATTERY_FULL: char = '\u{E83F}';
const GLYPH_BATTERY_0: u32 = 0xE850;
const GLYPH_CHARGING_0: u32 = 0xE85A;
const GLYPH_CHARGING_9: char = '\u{E83E}';
const GLYPH_CHARGING_FULL: char = '\u{EA93}';
/// A charging battery is green, as on a phone; darker on a light theme,
/// where the bright one would be faint.
const CHARGING: Rgba = Rgba(0x34, 0xC7, 0x59, 0xFF);
const CHARGING_ON_LIGHT: Rgba = Rgba(0x24, 0x8A, 0x3D, 0xFF);

/// The volume and brightness card heights for the room left above the footer.
/// Cards keep their content height when there is room, and share a shortage
/// in proportion to that height, down to their compact layouts when possible.
fn card_heights(available: f32) -> (f32, f32) {
    let room = (available - GAP).max(0.0);
    let desired = VOLUME_CARD_H + BRIGHTNESS_CARD_H;
    if room >= desired {
        return (VOLUME_CARD_H, BRIGHTNESS_CARD_H);
    }
    let scale = room / desired;
    let volume = VOLUME_CARD_H * scale;
    let brightness = BRIGHTNESS_CARD_H * scale;
    if available < VOLUME_CARD_MIN_H + BRIGHTNESS_CARD_MIN_H + GAP {
        return (volume, brightness);
    }
    // Volume reaches its compact minimum first; brightness takes the rest.
    let volume = volume.max(VOLUME_CARD_MIN_H);
    (volume, room - volume)
}

/// Whether a slider value goes out now: always on release, otherwise at
/// most every `SEND_EVERY_MS`.
pub fn should_send(last: Option<u64>, now: u64, done: bool) -> bool {
    done || last.is_none_or(|t| now.saturating_sub(t) >= SEND_EVERY_MS)
}

/// A fresh state from the service, keeping the value under the pointer so a
/// slider being dragged doesn't jump back.
pub fn merged(mut incoming: ControlsState, dragging: Option<(Slider, f32)>) -> ControlsState {
    match dragging {
        Some((Slider::Volume, v)) => incoming.volume = incoming.volume.map(|(_, m)| (v, m)),
        Some((Slider::Brightness, v)) => incoming.brightness = incoming.brightness.map(|_| v),
        None => {}
    }
    incoming
}

fn switch(v: Option<bool>) -> TileState {
    match v {
        Some(true) => TileState::On,
        Some(false) => TileState::Off,
        None => TileState::Missing,
    }
}

/// The tiles in Windows' order (Microphone last), as the state shows them.
pub fn tiles(st: &ControlsState) -> Vec<TileSpec> {
    let t = |id, glyph, label: &str, state, kind| TileSpec { id, glyph, label: label.to_string(), state, kind };
    let wifi_label = st.wifi_name.as_deref().filter(|_| st.wifi == Some(true)).unwrap_or("Wi-Fi");
    let mic = match st.mic_muted {
        Some(m) => switch(Some(!m)),
        None => TileState::Missing,
    };
    vec![
        t(TileId::Wifi, '\u{E701}', wifi_label, switch(st.wifi), TileKind::Split),
        t(TileId::Bluetooth, '\u{E702}', "Bluetooth", switch(st.bluetooth), TileKind::Split),
        t(TileId::Airplane, '\u{E709}', i18n::text(key::CTL_AIRPLANE), switch(st.airplane), TileKind::Switch),
        t(TileId::Accessibility, '\u{E776}', i18n::text(key::CTL_ACCESSIBILITY), TileState::Off, TileKind::Open(true)),
        t(TileId::EnergySaver, '\u{EC0A}', i18n::text(key::CTL_ENERGY_SAVER), switch(st.energy_saver), TileKind::Switch),
        t(TileId::LiveCaptions, '\u{ED1E}', i18n::text(key::CTL_LIVE_CAPTIONS), switch(Some(st.live_captions)), TileKind::Switch),
        t(TileId::NightLight, '\u{E708}', i18n::text(key::CTL_NIGHT_LIGHT), switch(st.night_light), TileKind::Switch),
        t(TileId::Hotspot, '\u{E704}', i18n::text(key::CTL_HOTSPOT), switch(st.hotspot), TileKind::Switch),
        t(TileId::Nearby, '\u{E72D}', i18n::text(key::CTL_NEARBY), switch(st.nearby), TileKind::Switch),
        t(TileId::Cast, '\u{EC15}', i18n::text(key::CTL_CAST), TileState::Off, TileKind::Open(true)),
        t(TileId::Project, '\u{EBC6}', i18n::text(key::CTL_PROJECT), TileState::Off, TileKind::Open(true)),
        t(
            TileId::Mic,
            if st.mic_muted == Some(true) { '\u{EC54}' } else { '\u{E720}' },
            i18n::text(key::CTL_MICROPHONE),
            mic,
            TileKind::Split,
        ),
    ]
}

/// What this PC doesn't have goes to the end; the rest keeps its order.
fn present_first(mut all: Vec<TileSpec>) -> Vec<TileSpec> {
    all.sort_by_key(|t| t.state == TileState::Missing);
    all
}

/// The service call for flipping a tile, and the new value to show.
fn flip(st: &mut ControlsState, id: TileId) -> Option<ControlAction> {
    fn toggle(v: &mut Option<bool>) -> Option<bool> {
        let on = !(*v)?;
        *v = Some(on);
        Some(on)
    }
    Some(match id {
        TileId::Wifi => ControlAction::Wifi(toggle(&mut st.wifi)?),
        TileId::Bluetooth => ControlAction::Bluetooth(toggle(&mut st.bluetooth)?),
        TileId::Airplane => ControlAction::Airplane(toggle(&mut st.airplane)?),
        TileId::NightLight => ControlAction::NightLight(toggle(&mut st.night_light)?),
        TileId::Hotspot => ControlAction::Hotspot(toggle(&mut st.hotspot)?),
        TileId::Nearby => ControlAction::Nearby(toggle(&mut st.nearby)?),
        TileId::EnergySaver => ControlAction::EnergySaver(toggle(&mut st.energy_saver)?),
        TileId::Mic => ControlAction::MicMute(toggle(&mut st.mic_muted)?),
        TileId::LiveCaptions => {
            st.live_captions = !st.live_captions;
            ControlAction::LiveCaptions(st.live_captions)
        }
        TileId::Accessibility | TileId::Cast | TileId::Project => return None,
    })
}

fn percent(v: f32) -> String {
    format!("{}%", (v.clamp(0.0, 1.0) * 100.0).round() as i32)
}

pub(crate) fn volume_glyph(level: f32, muted: bool) -> char {
    if muted || level <= 0.0 {
        return GLYPH_MUTE;
    }
    GLYPH_VOLUME[((level * 3.0).ceil() as usize).min(3)]
}

pub(crate) fn battery_glyph(pct: u8, charging: bool) -> char {
    let tenth = ((f32::from(pct) / 10.0).round() as u32).min(10);
    let pick = |base: u32| char::from_u32(base + tenth).unwrap_or(GLYPH_BATTERY_FULL);
    match (charging, tenth) {
        (false, 10) => GLYPH_BATTERY_FULL,
        (false, _) => pick(GLYPH_BATTERY_0),
        (true, 10) => GLYPH_CHARGING_FULL,
        (true, 9) => GLYPH_CHARGING_9,
        (true, _) => pick(GLYPH_CHARGING_0),
    }
}

/// The battery icon's colour: green while it charges, else the text's.
pub(crate) fn battery_color(charging: bool, theme: &Theme) -> Rgba {
    let Rgba(r, g, b, _) = theme.text;
    // Dark text means a light theme.
    let on_light = 0.299 * f32::from(r) + 0.587 * f32::from(g) + 0.114 * f32::from(b) < 128.0;
    match (charging, on_light) {
        (false, _) => theme.text,
        (true, false) => CHARGING,
        (true, true) => CHARGING_ON_LIGHT,
    }
}

fn tick_ms() -> u64 {
    unsafe { GetTickCount64() }
}

fn fade(c: Rgba, a: u8) -> Rgba {
    Rgba(c.0, c.1, c.2, a)
}
fn danger(theme: &Theme) -> Rgba {
    if theme.is_light() { DANGER_ON_LIGHT } else { DANGER }
}

pub fn tile_rows(count: usize, columns: usize) -> usize {
    count.div_ceil(columns.max(1))
}

/// Height of the scrolling grid, including gaps between rows.
pub fn tile_content_height(count: usize, columns: usize) -> f32 {
    let rows = tile_rows(count, columns);
    if rows == 0 { 0.0 } else { rows as f32 * TILE_ITEM_H + (rows - 1) as f32 * GAP }
}

pub fn tile_scroll_max(count: usize, columns: usize, view_h: f32) -> f32 {
    (tile_content_height(count, columns) - view_h).max(0.0)
}

fn flow_label(flow: Flow) -> &'static str {
    match flow {
        Flow::Render => i18n::text(key::AUDIO_FLOW_RENDER),
        Flow::Capture => i18n::text(key::AUDIO_FLOW_CAPTURE),
    }
}

fn role_label(role: Role, short: bool) -> &'static str {
    match (role, short) {
        (Role::Console, false) => i18n::text(key::AUDIO_ROLE_CONSOLE),
        (Role::Multimedia, false) => i18n::text(key::AUDIO_ROLE_MULTIMEDIA),
        (Role::Communications, false) => i18n::text(key::AUDIO_ROLE_COMMUNICATIONS),
        (Role::Console, true) => i18n::text(key::AUDIO_ROLE_CONSOLE_SHORT),
        (Role::Multimedia, true) => i18n::text(key::AUDIO_ROLE_MULTIMEDIA_SHORT),
        (Role::Communications, true) => i18n::text(key::AUDIO_ROLE_COMMUNICATIONS_SHORT),
    }
}

fn endpoint_state_label(state: EndpointState) -> &'static str {
    match state {
        EndpointState::Active => i18n::text(key::AUDIO_STATE_ACTIVE),
        EndpointState::Disabled => i18n::text(key::AUDIO_STATE_DISABLED),
        EndpointState::Unplugged => i18n::text(key::AUDIO_STATE_UNPLUGGED),
        EndpointState::NotPresent => i18n::text(key::AUDIO_STATE_NOT_PRESENT),
        EndpointState::Unknown => i18n::text(key::AUDIO_STATE_UNKNOWN),
    }
}

fn endpoint_subtitle(e: &Endpoint) -> String {
    let mut parts = vec![endpoint_state_label(e.state).to_string()];
    if e.muted == Some(true) {
        parts.push(i18n::text(key::AUDIO_MUTED).to_string());
    }
    if !e.defaults.is_empty() {
        let roles: Vec<&str> = Role::ALL
            .into_iter()
            .filter(|r| e.default_for(*r))
            .map(|r| role_label(r, true))
            .collect();
        parts.push(format!("{}: {}", i18n::text(key::AUDIO_DEFAULT_TAG), roles.join(" / ")));
    }
    parts.join(" · ")
}

fn warning_text(w: &AudioWarning) -> String {
    match w {
        AudioWarning::NoDefault { flow, role } => format!(
            "{} · {} · {}",
            i18n::text(key::AUDIO_WARN_NO_DEFAULT),
            flow_label(*flow),
            role_label(*role, false)
        ),
        AudioWarning::CommunicationDefaultDiffers { flow } => {
            format!("{} · {}", flow_label(*flow), i18n::text(key::AUDIO_WARN_COMM_DEFAULT))
        }
        AudioWarning::CommunicationAppElsewhere { app, flow, actual, expected } => format!(
            "{app} · {}: {actual} ({}: {expected})",
            flow_label(*flow),
            i18n::text(key::AUDIO_WARN_COMM_DEVICE)
        ),
        AudioWarning::Muted { flow, name } => {
            format!("{}: {name} ({})", i18n::text(key::AUDIO_WARN_MUTED), flow_label(*flow))
        }
        AudioWarning::Disabled { flow, name } => {
            format!("{}: {name} ({})", i18n::text(key::AUDIO_WARN_DISABLED), flow_label(*flow))
        }
    }
}

fn test_error(e: &str) -> String {
    format!("{}: {e}", i18n::text(key::AUDIO_TEST_FAILED))
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum CtlTip {
    Mute,
    Unmute,
    Audio,
    Back,
    Refresh,
    Settings,
}

fn ctl_tip_key(tip: CtlTip) -> &'static str {
    match tip {
        CtlTip::Mute => key::TIP_MUTE,
        CtlTip::Unmute => key::TIP_UNMUTE,
        CtlTip::Audio => key::AUDIO_TITLE,
        CtlTip::Back => key::TIP_BACK,
        CtlTip::Refresh => key::AUDIO_REFRESH,
        CtlTip::Settings => key::SETTINGS_OPEN,
    }
}

pub struct ControlsPanel {
    service: Option<Service>,
    state: Option<ControlsState>,
    dragging: Option<(Slider, f32)>,
    last_send: Option<u64>,
    outputs_open: bool,
    outputs_scroll: f32,
    outputs_scroll_max: f32,
    outputs_area: RectF,
    over_outputs: bool,
    tile_scroll: f32,
    tile_scroll_max: f32,
    tile_area: RectF,
    over_tiles: bool,
    detail: Option<DetailKind>,
    detail_scroll: f32,
    /// A network or device being connected (cleared by the next state).
    pending: Option<String>,
    /// The sound page: live microphone level and test results.
    audio_meter: Option<u8>,
    mic_test_running: bool,
    mic_test: Option<Result<f32, String>>,
    speaker_test_running: bool,
    speaker_test: Option<Result<(), String>>,
    audio_picker: Option<AudioPicker>,
    /// Not-present endpoints are collapsed per direction until asked for.
    audio_show_not_present: [bool; 2],
    /// Icon buttons drawn this frame, for tooltips.
    tips: IconTips<CtlTip>,
}

#[derive(Clone, Debug, PartialEq)]
struct AudioPicker {
    pid: u32,
    flow: Flow,
    app: String,
}

#[derive(Clone, Debug)]
enum AudioBlock {
    Section(String),
    Note(String),
    Device(String),
    NotPresent { flow: Flow, count: usize },
    Session { pid: u32, flow: Flow },
    Privacy,
    AppAccess(usize),
    Mic,
    Speaker,
    Defaults,
    Warning(usize),
}

fn flow_slot(flow: Flow) -> usize {
    match flow {
        Flow::Render => 0,
        Flow::Capture => 1,
    }
}

/// Devices of one direction, with not-present endpoints behind a toggle.
fn audio_device_blocks(audio: &AudioDetails, flow: Flow, show_not_present: bool) -> Vec<AudioBlock> {
    let mut blocks = Vec::new();
    let present: Vec<&Endpoint> = audio.present(flow).collect();
    if present.is_empty() {
        blocks.push(AudioBlock::Note(i18n::text(key::AUDIO_NO_DEVICES).to_string()));
    } else {
        blocks.extend(present.into_iter().map(|e| AudioBlock::Device(e.id.clone())));
    }
    let missing: Vec<&Endpoint> = audio.not_present(flow).collect();
    if !missing.is_empty() {
        blocks.push(AudioBlock::NotPresent { flow, count: missing.len() });
        if show_not_present {
            blocks.extend(missing.into_iter().map(|e| AudioBlock::Device(e.id.clone())));
        }
    }
    blocks
}

impl ControlsPanel {
    pub fn new() -> Self {
        ControlsPanel {
            service: None,
            state: None,
            dragging: None,
            last_send: None,
            outputs_open: false,
            outputs_scroll: 0.0,
            outputs_scroll_max: 0.0,
            outputs_area: RectF::default(),
            over_outputs: false,
            tile_scroll: 0.0,
            tile_scroll_max: 0.0,
            tile_area: RectF::default(),
            over_tiles: false,
            detail: None,
            detail_scroll: 0.0,
            pending: None,
            audio_meter: None,
            mic_test_running: false,
            mic_test: None,
            speaker_test_running: false,
            speaker_test: None,
            audio_picker: None,
            audio_show_not_present: [false; 2],
            tips: IconTips::default(),
        }
    }

    fn act(&self, a: ControlAction) {
        if let Some(s) = &self.service {
            s.act(a);
        }
    }

    fn slide(&mut self, s: Slider, f: f32, done: bool) -> bool {
        let Some(st) = &mut self.state else { return false };
        match s {
            Slider::Volume => match st.volume {
                Some((_, muted)) => st.volume = Some((f, muted && f <= 0.0)),
                None => return false,
            },
            Slider::Brightness if st.brightness.is_none() => return false,
            Slider::Brightness => st.brightness = Some(f),
        }
        self.dragging = (!done).then_some((s, f));
        let now = tick_ms();
        if should_send(self.last_send, now, done) {
            self.act(match s {
                Slider::Volume => ControlAction::Volume(f),
                Slider::Brightness => ControlAction::Brightness(f),
            });
            self.last_send = if done { None } else { Some(now) };
        }
        true
    }

    fn pick_output(&mut self, i: usize) -> bool {
        self.outputs_open = false;
        let Some(st) = &mut self.state else { return true };
        let Some(id) = st.outputs.get(i).map(|o| o.id.clone()) else { return true };
        for (n, o) in st.outputs.iter_mut().enumerate() {
            o.default = n == i;
        }
        self.act(ControlAction::OutputDevice(id));
        true
    }

    fn draw_volume(&mut self, p: &mut Painter, r: RectF, st: &ControlsState, hits: &mut Vec<HitRegion>) {
        let theme = p.theme.clone();
        card(p, r);
        let (level, muted) = st.volume.unwrap_or((0.0, false));
        let has = st.volume.is_some();
        let compact = r.h < 90.0;
        let btn = if compact {
            RectF {
                x: r.x + 8.0,
                y: r.y + 6.0,
                w: 24.0,
                h: 24.0,
            }
        } else {
            RectF {
                x: r.x + 10.0,
                y: r.y + 10.0,
                w: 28.0,
                h: 28.0,
            }
        };
        let (bg, fg) = if muted { (fade(danger(&theme), 0x38), danger(&theme)) } else { (fade(theme.text, 0x18), theme.text) };
        p.round_rect(btn, 14.0, bg);
        p.icon(volume_glyph(level, muted), btn, 13.0, fg);
        if has {
            hits.push(HitRegion { rect: btn, action: Action::Ctl(CtlAction::SpeakerMute), drag: false });
            self.tips.push(btn, if muted { CtlTip::Unmute } else { CtlTip::Mute });
        }
        heading(p, r, btn, i18n::text(key::VOLUME), has.then(|| percent(level)).as_deref());
        let bar = if compact {
            RectF {
                x: r.x + 10.0,
                y: btn.y + btn.h + 4.0,
                w: r.w - 20.0,
                h: 10.0,
            }
        } else {
            RectF {
                x: r.x + 14.0,
                y: btn.y + btn.h + 6.0,
                w: r.w - 28.0,
                h: 16.0,
            }
        };
        draw_slider(p, bar, level, has && !muted, Slider::Volume, has, hits);
        let chip = if compact {
            RectF {
                x: r.x + 8.0,
                y: r.y + r.h - 22.0,
                w: r.w - 52.0,
                h: 20.0,
            }
        } else {
            RectF {
                x: r.x + 10.0,
                y: bar.y + bar.h + 6.0,
                w: r.w - 58.0,
                h: 24.0,
            }
        };
        if chip.y + chip.h > r.y + r.h {
            return;
        }
        let name = st.outputs.iter().find(|o| o.default).map_or_else(|| i18n::text(key::CTL_NO_OUTPUT), |o| o.name.as_str());
        p.round_rect(chip, 12.0, fade(theme.text, 0x10));
        p.icon(GLYPH_SPEAKERS, RectF { w: 26.0, ..chip }, 11.0, theme.subtext);
        let t = TextStyle { size: 11.5, color: theme.subtext, ..TextStyle::default() };
        p.text(name, RectF { x: chip.x + 26.0, w: chip.w - 50.0, ..chip }, &t);
        if st.outputs.len() > 1 {
            p.icon(GLYPH_CHEVRON, RectF { x: chip.x + chip.w - 24.0, w: 20.0, ..chip }, 9.0, theme.subtext);
            hits.push(HitRegion { rect: chip, action: Action::Ctl(CtlAction::ShowOutputs), drag: false });
        } else {
            hits.push(HitRegion { rect: chip, action: Action::Ctl(CtlAction::OpenAudio), drag: false });
        }
        let details = RectF { x: r.x + r.w - 40.0, y: chip.y, w: 28.0, h: chip.h };
        p.round_rect(details, 12.0, fade(theme.text, 0x18));
        p.icon(GLYPH_GEAR, details, 11.0, theme.text);
        hits.push(HitRegion { rect: details, action: Action::Ctl(CtlAction::OpenAudio), drag: false });
        self.tips.push(details, CtlTip::Audio);
    }

    fn draw_brightness(&self, p: &mut Painter, r: RectF, st: &ControlsState, hits: &mut Vec<HitRegion>) {
        let theme = p.theme.clone();
        card(p, r);
        let has = st.brightness.is_some();
        let level = st.brightness.unwrap_or(0.0);
        let compact = r.h < 60.0;
        let ico = if compact {
            RectF {
                x: r.x + 8.0,
                y: r.y + 4.0,
                w: 22.0,
                h: 22.0,
            }
        } else {
            RectF {
                x: r.x + 10.0,
                y: r.y + 10.0,
                w: 28.0,
                h: 28.0,
            }
        };
        p.round_rect(ico, 14.0, fade(theme.text, 0x18));
        p.icon(GLYPH_SUN, ico, 13.0, if has { theme.text } else { theme.subtext });
        heading(p, r, ico, i18n::text(key::BRIGHTNESS), has.then(|| percent(level)).as_deref());
        let bar = if compact {
            RectF {
                x: r.x + 10.0,
                y: ico.y + ico.h + 2.0,
                w: r.w - 20.0,
                h: 8.0,
            }
        } else {
            RectF {
                x: r.x + 14.0,
                y: ico.y + ico.h + 6.0,
                w: r.w - 28.0,
                h: 16.0,
            }
        };
        if has {
            draw_slider(p, bar, level, true, Slider::Brightness, true, hits);
        } else {
            let t = TextStyle { size: 11.5, color: theme.subtext, ..TextStyle::default() };
            p.text(i18n::text(key::CTL_NOT_ADJUSTABLE), bar, &t);
        }
    }

    fn draw_outputs(&mut self, p: &mut Painter, r: RectF, st: &ControlsState, hits: &mut Vec<HitRegion>) {
        let theme = p.theme.clone();
        card(p, r);
        let head = RectF {
            x: r.x + 8.0,
            y: r.y + 6.0,
            w: r.w - 16.0,
            h: 26.0,
        };
        p.icon(GLYPH_BACK, RectF { w: 24.0, ..head }, 11.0, theme.text);
        let t = TextStyle {
            size: 12.5,
            weight: 700,
            color: theme.text,
            ..TextStyle::default()
        };
        p.text(
            i18n::text(key::CTL_SOUND_OUTPUT),
            RectF {
                x: head.x + 28.0,
                w: head.w - 28.0,
                ..head
            },
            &t,
        );
        hits.push(HitRegion {
            rect: head,
            action: Action::Ctl(CtlAction::ShowOutputs),
            drag: false,
        });
        let foot = RectF {
            x: r.x + 6.0,
            y: r.y + r.h - 28.0,
            w: r.w - 12.0,
            h: 24.0,
        };
        self.outputs_area = r;
        let viewport = RectF {
            x: r.x + 6.0,
            y: head.y + head.h + 4.0,
            w: r.w - 12.0,
            h: (foot.y - 4.0 - head.y - head.h - 4.0).max(0.0),
        };
        let total = st.outputs.len() as f32 * (ROW_H + 2.0);
        self.outputs_scroll_max = (total - viewport.h).max(0.0);
        self.outputs_scroll = self.outputs_scroll.clamp(0.0, self.outputs_scroll_max);
        p.push_clip(viewport);
        let mut y = viewport.y - self.outputs_scroll;
        for (i, o) in st.outputs.iter().enumerate() {
            let row = RectF {
                x: r.x + 6.0,
                y,
                w: r.w - 12.0,
                h: ROW_H,
            };
            if y + ROW_H > viewport.y && y < viewport.y + viewport.h {
                if o.default {
                    p.round_rect(row, 10.0, fade(theme.accent, 0x30));
                }
                let s = TextStyle {
                    size: 12.0,
                    weight: if o.default { 600 } else { 400 },
                    color: theme.text,
                    ..TextStyle::default()
                };
                p.text(
                    &o.name,
                    RectF {
                        x: row.x + 10.0,
                        w: row.w - 40.0,
                        ..row
                    },
                    &s,
                );
                if o.default {
                    p.icon(
                        GLYPH_CHECK,
                        RectF {
                            x: row.x + row.w - 28.0,
                            w: 24.0,
                            ..row
                        },
                        11.0,
                        theme.accent,
                    );
                }
                if let Some(visible) = intersect(row, viewport) {
                    hits.push(HitRegion {
                        rect: visible,
                        action: Action::Ctl(CtlAction::PickOutput(i)),
                        drag: false,
                    });
                }
            }
            y += ROW_H + 2.0;
        }
        p.pop_clip();
        if foot.y > head.y + head.h {
            p.icon(GLYPH_GEAR, RectF { w: 26.0, ..foot }, 11.0, theme.subtext);
            let t = TextStyle {
                size: 11.5,
                color: theme.text,
                ..TextStyle::default()
            };
            p.text(
                i18n::text(key::AUDIO_TITLE),
                RectF {
                    x: foot.x + 28.0,
                    w: foot.w - 28.0,
                    ..foot
                },
                &t,
            );
            hits.push(HitRegion {
                rect: foot,
                action: Action::Ctl(CtlAction::OpenAudio),
                drag: false,
            });
        }
    }
    fn draw_audio(&mut self, p: &mut Painter, area: RectF, st: &ControlsState, hits: &mut Vec<HitRegion>) {
        let theme = p.theme.clone();
        let head = RectF { h: HEAD_H, ..area };
        let back = RectF { w: 30.0, ..head };
        p.round_rect(back, 10.0, fade(theme.text, 0x10));
        p.icon(GLYPH_BACK, back, 11.0, theme.text);
        hits.push(HitRegion { rect: back, action: Action::Ctl(CtlAction::Back), drag: false });
        self.tips.push(back, CtlTip::Back);
        let title = match &self.audio_picker {
            Some(picker) => format!("{} · {}", i18n::text(key::AUDIO_CHOOSE_DEVICE), picker.app),
            None => i18n::text(key::AUDIO_TITLE).to_string(),
        };
        let t = TextStyle { size: 13.5, weight: 700, color: theme.text, ..TextStyle::default() };
        p.text(&title, RectF { x: head.x + 40.0, w: head.w - 50.0, ..head }, &t);

        let foot = RectF { y: area.y + area.h - FOOT_H, h: FOOT_H, ..area };
        if self.audio_picker.is_none() {
            let lt = TextStyle { size: 12.0, color: theme.text, ..TextStyle::default() };
            let label = i18n::text(key::AUDIO_MORE_SETTINGS);
            let w = label_button_width_for(p, label, &lt, 4.0, false);
            let lr = RectF { x: foot.x + 4.0, w, ..foot };
            p.text(label, lr, &lt);
            hits.push(HitRegion { rect: lr, action: Action::Ctl(CtlAction::MoreSettings), drag: false });
            let rr = RectF { x: foot.x + foot.w - 26.0, w: 26.0, ..foot };
            p.icon(GLYPH_REFRESH, rr, 12.0, theme.subtext);
            hits.push(HitRegion { rect: rr, action: Action::Ctl(CtlAction::Rescan), drag: false });
            self.tips.push(rr, CtlTip::Refresh);
        }
        if let Some(e) = st.error.as_ref().or(st.audio.error.as_ref()) {
            let et = TextStyle { size: 11.0, color: danger(&theme), align: Align::Right, ..TextStyle::default() };
            p.text(e, RectF { x: foot.x + 220.0, w: foot.w - 252.0, ..foot }, &et);
        }

        let list = RectF { y: head.y + head.h + 8.0, h: foot.y - head.y - head.h - 14.0, ..area };
        if self.audio_picker.is_some() {
            self.draw_audio_picker(p, list, st, hits);
        } else {
            self.draw_audio_main(p, list, st, hits);
        }
    }

    fn draw_audio_main(&mut self, p: &mut Painter, list: RectF, st: &ControlsState, hits: &mut Vec<HitRegion>) {
        let mut blocks = Vec::new();
        if !st.audio.supported {
            blocks.push(AudioBlock::Note(i18n::text(key::AUDIO_NOT_AVAILABLE).to_string()));
        } else {
            blocks.push(AudioBlock::Section(i18n::text(key::AUDIO_PLAYBACK_DEVICES).to_string()));
            blocks.extend(audio_device_blocks(
                &st.audio,
                Flow::Render,
                self.audio_show_not_present[flow_slot(Flow::Render)],
            ));
            blocks.push(AudioBlock::Section(i18n::text(key::AUDIO_RECORDING_DEVICES).to_string()));
            blocks.extend(audio_device_blocks(
                &st.audio,
                Flow::Capture,
                self.audio_show_not_present[flow_slot(Flow::Capture)],
            ));
            blocks.push(AudioBlock::Section(i18n::text(key::AUDIO_APP_AUDIO).to_string()));
            if !st.audio.per_app_supported {
                blocks.push(AudioBlock::Note(i18n::text(key::AUDIO_APP_ASSIGN_UNSUPPORTED).to_string()));
            } else if st.audio.sessions.is_empty() {
                blocks.push(AudioBlock::Note(i18n::text(key::AUDIO_NO_SESSIONS).to_string()));
            } else {
                blocks.extend(
                    st.audio
                        .sessions
                        .iter()
                        .map(|s| AudioBlock::Session { pid: s.pid, flow: s.flow }),
                );
            }
            blocks.push(AudioBlock::Section(i18n::text(key::AUDIO_MIC_PRIVACY).to_string()));
            if st.audio.privacy.supported {
                blocks.push(AudioBlock::Privacy);
                if st.audio.privacy.apps.is_empty() {
                    blocks.push(AudioBlock::Note(i18n::text(key::AUDIO_MIC_NO_APPS).to_string()));
                } else {
                    blocks.extend((0..st.audio.privacy.apps.len()).map(AudioBlock::AppAccess));
                }
            } else {
                blocks.push(AudioBlock::Note(i18n::text(key::AUDIO_MIC_UNKNOWN).to_string()));
            }
            blocks.push(AudioBlock::Mic);
            blocks.push(AudioBlock::Section(i18n::text(key::AUDIO_SPEAKER).to_string()));
            blocks.push(AudioBlock::Speaker);
            blocks.push(AudioBlock::Section(i18n::text(key::AUDIO_DIAGNOSTICS).to_string()));
            blocks.push(AudioBlock::Defaults);
            if st.audio.warnings.is_empty() {
                blocks.push(AudioBlock::Note(i18n::text(key::AUDIO_NO_WARNINGS).to_string()));
            } else {
                blocks.extend((0..st.audio.warnings.len()).map(AudioBlock::Warning));
            }
        }
        let heights: Vec<f32> = blocks.iter().map(|b| self.audio_block_height(b)).collect();
        let total: f32 = heights.iter().sum::<f32>() + 6.0 * heights.len().saturating_sub(1) as f32;
        self.detail_scroll = self.detail_scroll.clamp(0.0, (total - list.h).max(0.0));
        let first_hit = hits.len();
        p.push_clip(list);
        let mut y = list.y - self.detail_scroll;
        for (block, h) in blocks.iter().zip(&heights) {
            let r = RectF { x: list.x, y, w: list.w, h: *h };
            if r.y + r.h >= list.y && r.y <= list.y + list.h {
                self.draw_audio_block(p, r, block, st, hits);
            }
            y += h + 6.0;
        }
        p.pop_clip();
        let tail: Vec<HitRegion> = hits.split_off(first_hit);
        hits.extend(tail.into_iter().filter_map(|mut h| {
            h.rect = intersect(h.rect, list)?;
            Some(h)
        }));
    }

    fn audio_block_height(&self, block: &AudioBlock) -> f32 {
        match block {
            AudioBlock::Section(_) => 22.0,
            AudioBlock::Note(_) => 30.0,
            AudioBlock::Device(_) => 54.0,
            AudioBlock::NotPresent { .. } => 30.0,
            AudioBlock::Session { .. } => 48.0,
            AudioBlock::Privacy => 48.0,
            AudioBlock::AppAccess(_) => 36.0,
            AudioBlock::Mic => 88.0,
            AudioBlock::Speaker => 56.0,
            AudioBlock::Defaults => 8.0 + 20.0 + 6.0 * 20.0,
            AudioBlock::Warning(_) => 38.0,
        }
    }

    fn draw_audio_block(
        &self,
        p: &mut Painter,
        r: RectF,
        block: &AudioBlock,
        st: &ControlsState,
        hits: &mut Vec<HitRegion>,
    ) {
        let theme = p.theme.clone();
        match block {
            AudioBlock::Section(title) => {
                let t = TextStyle { size: 11.5, weight: 700, color: theme.subtext, ..TextStyle::default() };
                p.text(title, RectF { y: r.y + 2.0, h: 18.0, ..r }, &t);
            }
            AudioBlock::Note(text) => {
                let t = TextStyle { size: 11.5, color: theme.subtext, ellipsis: false, ..TextStyle::default() };
                p.text(text, RectF { x: r.x + 4.0, w: r.w - 8.0, ..r }, &t);
            }
            AudioBlock::NotPresent { flow, count } => {
                let open = self.audio_show_not_present[flow_slot(*flow)];
                p.round_rect(r, 8.0, fade(theme.text, 0x08));
                let label = format!("{} ({})", i18n::text(key::AUDIO_STATE_NOT_PRESENT), count);
                let t = TextStyle { size: 11.0, color: theme.subtext, ..TextStyle::default() };
                p.text(&label, RectF { x: r.x + 12.0, w: r.w - 40.0, ..r }, &t);
                let glyph = if open { '\u{E70D}' } else { GLYPH_CHEVRON };
                p.icon(glyph, RectF { x: r.x + r.w - 28.0, w: 20.0, ..r }, 9.0, theme.subtext);
                hits.push(HitRegion {
                    rect: r,
                    action: Action::Ctl(CtlAction::AudioToggleNotPresent(*flow)),
                    drag: false,
                });
            }
            AudioBlock::Device(id) => {
                let Some(e) = st.audio.endpoint(id) else { return };
                let usable = e.state.usable();
                p.round_rect(r, 10.0, fade(theme.text, if usable { 0x0C } else { 0x08 }));
                let compact = r.w < 640.0;
                let widths = Role::ALL.map(|role| {
                    let on = e.default_for(role);
                    let style = TextStyle {
                        size: if compact { 10.0 } else { 10.5 },
                        weight: if on { 700 } else { 500 },
                        ..TextStyle::default()
                    };
                    label_button_width_for(p, role_label(role, compact), &style, 8.0, false)
                });
                let total = if usable {
                    widths.iter().sum::<f32>() + 2.0 * 4.0
                } else {
                    0.0
                };
                let start = r.x + r.w - total - 8.0;
                let text_w = (start - r.x - 20.0).max(40.0);
                let name_color = if usable { theme.text } else { theme.subtext };
                let title = TextStyle { size: 12.5, weight: 600, color: name_color, ..TextStyle::default() };
                p.text(&e.name, RectF { x: r.x + 12.0, y: r.y + 5.0, w: text_w, h: 18.0 }, &title);
                let sub = endpoint_subtitle(e);
                let st_style = TextStyle { size: 10.5, color: theme.subtext, ..TextStyle::default() };
                p.text(&sub, RectF { x: r.x + 12.0, y: r.y + 27.0, w: text_w, h: 16.0 }, &st_style);
                if usable {
                    let mut x = start;
                    for (role, w) in Role::ALL.into_iter().zip(widths) {
                        let on = e.default_for(role);
                        let b = RectF { x, y: r.y + 13.0, w, h: 28.0 };
                        let (bg, fg) = if on { (theme.accent, theme.on_accent()) } else { (fade(theme.text, 0x14), theme.text) };
                        p.round_rect(b, 8.0, bg);
                        let label = role_label(role, compact);
                        let rt = TextStyle {
                            size: if compact { 10.0 } else { 10.5 },
                            weight: if on { 700 } else { 500 },
                            color: fg,
                            align: Align::Center,
                            ..TextStyle::default()
                        };
                        draw_label_button(p, b, label, &rt);
                        hits.push(HitRegion {
                            rect: b,
                            action: Action::Ctl(CtlAction::AudioSetDefault { flow: e.flow, role, id: e.id.clone() }),
                            drag: false,
                        });
                        x += w + 4.0;
                    }
                }
            }
            AudioBlock::Session { pid, flow } => {
                let Some(s) = st.audio.sessions.iter().find(|s| s.pid == *pid && s.flow == *flow) else {
                    return;
                };
                p.round_rect(r, 10.0, fade(theme.text, 0x0C));
                let glyph = if s.flow == Flow::Render { '\u{E767}' } else { '\u{E720}' };
                p.icon(glyph, RectF { x: r.x + 8.0, w: 30.0, ..r }, 14.0, theme.text);
                let name = if s.name.is_empty() {
                    i18n::text(key::AUDIO_SYSTEM_SOUNDS)
                } else {
                    s.name.as_str()
                };
                let title = TextStyle { size: 12.5, weight: 600, color: theme.text, ..TextStyle::default() };
                p.text(name, RectF { x: r.x + 44.0, y: r.y + 5.0, w: r.w - 150.0, h: 18.0 }, &title);
                let state = match s.state {
                    SessionState::Active => i18n::text(key::AUDIO_SESSION_PLAYING),
                    _ => i18n::text(key::AUDIO_SESSION_INACTIVE),
                };
                let mut sub = format!("{} · {state}", st.audio.endpoint_name(&s.endpoint_id));
                if let Some(assigned) = &s.assigned_id {
                    sub.push_str(&format!(" → {}", st.audio.endpoint_name(assigned)));
                }
                let ss = TextStyle { size: 10.5, color: theme.subtext, ..TextStyle::default() };
                p.text(&sub, RectF { x: r.x + 44.0, y: r.y + 26.0, w: r.w - 150.0, h: 16.0 }, &ss);
                let label = if s.assigned_id.is_some() {
                    i18n::text(key::AUDIO_CHANGE)
                } else {
                    i18n::text(key::AUDIO_ASSIGN)
                };
                let bt = TextStyle { size: 11.0, weight: 600, color: theme.text, align: Align::Center, ..TextStyle::default() };
                let w = label_button_width_for(p, label, &bt, 8.0, false);
                let b = RectF { x: r.x + r.w - 8.0 - w, y: r.y + 10.0, w, h: 28.0 };
                p.round_rect(b, 8.0, fade(theme.text, 0x1C));
                draw_label_button(p, b, label, &bt);
                hits.push(HitRegion {
                    rect: b,
                    action: Action::Ctl(CtlAction::AudioPickSession { pid: *pid, flow: *flow }),
                    drag: false,
                });
            }
            AudioBlock::Privacy => {
                p.round_rect(r, 10.0, fade(theme.text, 0x0C));
                let title = TextStyle { size: 12.0, weight: 600, color: theme.text, ..TextStyle::default() };
                p.text(
                    i18n::text(key::AUDIO_MIC_PRIVACY),
                    RectF { x: r.x + 12.0, y: r.y + 4.0, w: r.w - 130.0, h: 18.0 },
                    &title,
                );
                let (status, color) = match st.audio.privacy.allowed {
                    Some(true) => (i18n::text(key::AUDIO_MIC_ALLOWED), theme.subtext),
                    Some(false) => (i18n::text(key::AUDIO_MIC_BLOCKED), danger(&theme)),
                    None => (i18n::text(key::AUDIO_MIC_UNKNOWN), theme.subtext),
                };
                let ss = TextStyle { size: 10.5, color, ..TextStyle::default() };
                p.text(status, RectF { x: r.x + 12.0, y: r.y + 25.0, w: r.w - 130.0, h: 16.0 }, &ss);
                let label = i18n::text(key::SETTINGS_TITLE);
                let bt = TextStyle { size: 11.0, weight: 600, color: theme.text, align: Align::Center, ..TextStyle::default() };
                let w = label_button_width_for(p, label, &bt, 8.0, false);
                let b = RectF { x: r.x + r.w - 12.0 - w, y: r.y + 10.0, w, h: 28.0 };
                p.round_rect(b, 8.0, fade(theme.text, 0x1C));
                draw_label_button(p, b, label, &bt);
                hits.push(HitRegion { rect: b, action: Action::Ctl(CtlAction::AudioPrivacy), drag: false });
            }
            AudioBlock::AppAccess(i) => {
                let Some(app) = st.audio.privacy.apps.get(*i) else { return };
                p.round_rect(r, 8.0, fade(theme.text, 0x08));
                let title = TextStyle { size: 11.5, weight: 600, color: theme.text, ..TextStyle::default() };
                p.text(&app.name, RectF { x: r.x + 12.0, y: r.y + 2.0, w: r.w - 110.0, h: 16.0 }, &title);
                let path = TextStyle { size: 9.5, color: theme.subtext, ..TextStyle::default() };
                p.text(&app.path, RectF { x: r.x + 12.0, y: r.y + 18.0, w: r.w - 110.0, h: 14.0 }, &path);
                let (label, color) = if app.allowed {
                    (i18n::text(key::AUDIO_APP_ACCESS_ALLOWED), theme.subtext)
                } else {
                    (i18n::text(key::AUDIO_APP_ACCESS_DENIED), danger(&theme))
                };
                let at = TextStyle { size: 10.5, color, align: Align::Right, ..TextStyle::default() };
                p.text(label, RectF { x: r.x + r.w - 96.0, w: 84.0, ..r }, &at);
            }
            AudioBlock::Mic => {
                p.round_rect(r, 10.0, fade(theme.text, 0x0C));
                let title = TextStyle { size: 12.0, weight: 600, color: theme.text, ..TextStyle::default() };
                p.text(
                    i18n::text(key::AUDIO_MIC_LEVEL),
                    RectF { x: r.x + 12.0, y: r.y + 4.0, w: 160.0, h: 18.0 },
                    &title,
                );
                let value = self.audio_meter.map(|v| format!("{v}%")).unwrap_or_else(|| "—".to_string());
                let vt = TextStyle { size: 11.5, color: theme.subtext, align: Align::Right, ..TextStyle::default() };
                p.text(&value, RectF { x: r.x + r.w - 150.0, y: r.y + 4.0, w: 50.0, h: 18.0 }, &vt);
                let bar = RectF { x: r.x + 12.0, y: r.y + 28.0, w: (r.w - 160.0).max(60.0), h: 10.0 };
                p.round_rect(bar, 5.0, fade(theme.text, 0x18));
                let level = f32::from(self.audio_meter.unwrap_or(0)) / 100.0;
                if level > 0.0 {
                    p.round_rect(RectF { w: (bar.w * level).max(4.0), ..bar }, 5.0, theme.accent);
                }
                let label = if self.mic_test_running {
                    i18n::text(key::AUDIO_TESTING)
                } else {
                    i18n::text(key::AUDIO_MIC_TEST)
                };
                let bt = TextStyle { size: 10.5, weight: 600, color: theme.text, align: Align::Center, ..TextStyle::default() };
                let w = label_button_width_for(p, label, &bt, 8.0, false);
                let b = RectF { x: r.x + r.w - 12.0 - w, y: r.y + 20.0, w, h: 28.0 };
                p.round_rect(b, 8.0, fade(theme.text, 0x1C));
                draw_label_button(p, b, label, &bt);
                if !self.mic_test_running {
                    hits.push(HitRegion { rect: b, action: Action::Ctl(CtlAction::AudioMicTest), drag: false });
                }
                let status = if self.mic_test_running {
                    i18n::text(key::AUDIO_TESTING).to_string()
                } else {
                    match &self.mic_test {
                        None if self.audio_meter.is_none() => {
                            i18n::text(key::AUDIO_MIC_LEVEL_UNAVAILABLE).to_string()
                        }
                        None => String::new(),
                        Some(Ok(peak)) if *peak < 0.01 => i18n::text(key::AUDIO_TEST_NO_SIGNAL).to_string(),
                        Some(Ok(_)) => i18n::text(key::AUDIO_TEST_OK).to_string(),
                        Some(Err(e)) => test_error(e),
                    }
                };
                let st_style = TextStyle { size: 10.5, color: theme.subtext, ellipsis: false, ..TextStyle::default() };
                p.text(&status, RectF { x: r.x + 12.0, y: r.y + 52.0, w: r.w - 24.0, h: 30.0 }, &st_style);
            }
            AudioBlock::Speaker => {
                p.round_rect(r, 10.0, fade(theme.text, 0x0C));
                let title = TextStyle { size: 12.0, weight: 600, color: theme.text, ..TextStyle::default() };
                p.text(
                    i18n::text(key::AUDIO_SPEAKER),
                    RectF { x: r.x + 12.0, y: r.y + 4.0, w: r.w - 160.0, h: 18.0 },
                    &title,
                );
                let label = if self.speaker_test_running {
                    i18n::text(key::AUDIO_TESTING)
                } else {
                    i18n::text(key::AUDIO_SPEAKER_TEST)
                };
                let bt = TextStyle { size: 10.5, weight: 600, color: theme.text, align: Align::Center, ..TextStyle::default() };
                let w = label_button_width_for(p, label, &bt, 8.0, false);
                let b = RectF { x: r.x + r.w - 12.0 - w, y: r.y + 8.0, w, h: 28.0 };
                p.round_rect(b, 8.0, fade(theme.text, 0x1C));
                draw_label_button(p, b, label, &bt);
                if !self.speaker_test_running {
                    hits.push(HitRegion { rect: b, action: Action::Ctl(CtlAction::AudioSpeakerTest), drag: false });
                }
                let status = if self.speaker_test_running {
                    i18n::text(key::AUDIO_TESTING).to_string()
                } else {
                    match &self.speaker_test {
                        None => String::new(),
                        Some(Ok(())) => i18n::text(key::AUDIO_TEST_TONE_PLAYED).to_string(),
                        Some(Err(e)) => test_error(e),
                    }
                };
                let st_style = TextStyle { size: 10.5, color: theme.subtext, ellipsis: false, ..TextStyle::default() };
                p.text(&status, RectF { x: r.x + 12.0, y: r.y + 32.0, w: r.w - 24.0, h: 20.0 }, &st_style);
            }
            AudioBlock::Defaults => {
                let heading = TextStyle { size: 11.5, weight: 700, color: theme.subtext, ..TextStyle::default() };
                p.text(
                    i18n::text(key::AUDIO_DEFAULTS),
                    RectF { x: r.x + 12.0, y: r.y + 2.0, w: r.w - 24.0, h: 18.0 },
                    &heading,
                );
                let mut y = r.y + 24.0;
                for flow in Flow::ALL {
                    let defaults = st.audio.defaults.for_flow(flow);
                    for role in Role::ALL {
                        let value = defaults.get(role);
                        let name = value.map(|v| v.name.as_str()).unwrap_or_else(|| i18n::text(key::AUDIO_NONE));
                        let color = if value.is_some() { theme.text } else { danger(&theme) };
                        let t = TextStyle { size: 11.0, color, ..TextStyle::default() };
                        let line = format!("{} · {}: {name}", flow_label(flow), role_label(role, false));
                        p.text(&line, RectF { x: r.x + 12.0, y, w: r.w - 24.0, h: 18.0 }, &t);
                        y += 20.0;
                    }
                }
            }
            AudioBlock::Warning(i) => {
                let Some(w) = st.audio.warnings.get(*i) else { return };
                p.round_rect(r, 8.0, fade(danger(&theme), 0x20));
                p.icon('\u{E7BA}', RectF { x: r.x + 8.0, w: 26.0, ..r }, 13.0, danger(&theme));
                let t = TextStyle { size: 11.0, color: theme.text, ellipsis: false, ..TextStyle::default() };
                p.text(&warning_text(w), RectF { x: r.x + 38.0, w: r.w - 46.0, ..r }, &t);
            }
        }
    }

    fn draw_audio_picker(&mut self, p: &mut Painter, list: RectF, st: &ControlsState, hits: &mut Vec<HitRegion>) {
        let Some(picker) = self.audio_picker.clone() else { return };
        let theme = p.theme.clone();
        let endpoints: Vec<&Endpoint> = st.audio.present(picker.flow).collect();
        let assigned = st
            .audio
            .sessions
            .iter()
            .find(|s| s.pid == picker.pid && s.flow == picker.flow)
            .and_then(|s| s.assigned_id.clone());
        let row_h = 44.0;
        let count = 1 + endpoints.len();
        let total = count as f32 * (row_h + 4.0);
        self.detail_scroll = self.detail_scroll.clamp(0.0, (total - list.h).max(0.0));
        let first_hit = hits.len();
        p.push_clip(list);
        let mut y = list.y - self.detail_scroll;
        let draw_row = |p: &mut Painter, y: f32, title: &str, sub: &str, selected: bool| {
            let r = RectF { x: list.x, y, w: list.w, h: row_h };
            let bg = if selected { fade(theme.accent, 0x30) } else { fade(theme.text, 0x0C) };
            p.round_rect(r, 10.0, bg);
            let t = TextStyle { size: 12.5, weight: if selected { 700 } else { 600 }, color: theme.text, ..TextStyle::default() };
            p.text(title, RectF { x: r.x + 12.0, y: r.y + 4.0, w: r.w - 50.0, h: 18.0 }, &t);
            let ss = TextStyle { size: 10.5, color: theme.subtext, ..TextStyle::default() };
            p.text(sub, RectF { x: r.x + 12.0, y: r.y + 24.0, w: r.w - 50.0, h: 16.0 }, &ss);
            if selected {
                p.icon(GLYPH_CHECK, RectF { x: r.x + r.w - 32.0, w: 24.0, ..r }, 11.0, theme.accent);
            }
        };
        if y + row_h >= list.y && y <= list.y + list.h {
            draw_row(p, y, i18n::text(key::AUDIO_USE_DEFAULT), i18n::text(key::AUDIO_SESSION_DEFAULT), assigned.is_none());
            hits.push(HitRegion {
                rect: RectF { x: list.x, y, w: list.w, h: row_h },
                action: Action::Ctl(CtlAction::AudioResetSession { pid: picker.pid, flow: picker.flow }),
                drag: false,
            });
        }
        y += row_h + 4.0;
        for e in endpoints {
            if y + row_h >= list.y && y <= list.y + list.h {
                let selected = assigned.as_deref() == Some(e.id.as_str());
                let sub = endpoint_state_label(e.state);
                draw_row(p, y, &e.name, sub, selected);
                if e.state.usable() {
                    hits.push(HitRegion {
                        rect: RectF { x: list.x, y, w: list.w, h: row_h },
                        action: Action::Ctl(CtlAction::AudioAssign { pid: picker.pid, flow: picker.flow, id: e.id.clone() }),
                        drag: false,
                    });
                }
            }
            y += row_h + 4.0;
        }
        p.pop_clip();
        let tail: Vec<HitRegion> = hits.split_off(first_hit);
        hits.extend(tail.into_iter().filter_map(|mut h| {
            h.rect = intersect(h.rect, list)?;
            Some(h)
        }));
    }

    fn draw_footer(&mut self, p: &mut Painter, r: RectF, st: &ControlsState, hits: &mut Vec<HitRegion>) {
        let theme = p.theme.clone();
        let mut x = r.x + 4.0;
        if let Some((pct, charging)) = st.battery {
            p.icon(battery_glyph(pct, charging), RectF { x, w: 22.0, ..r }, 13.0, battery_color(charging, &theme));
            let t = TextStyle { size: 12.0, weight: 600, color: theme.text, mono: true, ..TextStyle::default() };
            p.text(&format!("{pct}%"), RectF { x: x + 26.0, w: 44.0, ..r }, &t);
            x += 74.0;
        }
        if let Some(e) = &st.error {
            let t = TextStyle { size: 11.0, color: danger(&theme), ..TextStyle::default() };
            p.text(e, RectF { x, w: r.x + r.w - x - 30.0, ..r }, &t);
        }
        let gear = RectF { x: r.x + r.w - 26.0, w: 26.0, ..r };
        p.icon(GLYPH_GEAR, gear, 13.0, theme.subtext);
        hits.push(HitRegion { rect: gear, action: Action::Ctl(CtlAction::Settings), drag: false });
        self.tips.push(gear, CtlTip::Settings);
    }

    fn open_detail(&mut self, kind: DetailKind) -> bool {
        self.detail = Some(kind);
        self.detail_scroll = 0.0;
        self.pending = None;
        self.audio_picker = None;
        if kind == DetailKind::Audio {
            self.audio_meter = None;
            self.audio_show_not_present = [false; 2];
        }
        self.act(ControlAction::Detail(Some(kind)));
        true
    }

    fn close_detail(&mut self) -> bool {
        self.detail = None;
        self.pending = None;
        self.audio_picker = None;
        self.audio_meter = None;
        self.audio_show_not_present = [false; 2];
        self.act(ControlAction::Detail(None));
        true
    }

    /// A row click on an in-island page.
    fn row_action(&mut self, a: &CtlAction) -> bool {
        let Some(st) = &mut self.state else { return false };
        let out = match a {
            CtlAction::WifiRow(i) => st.networks.get(*i).map(|n| {
                self.pending = Some(n.ssid.clone());
                if n.connected { ControlAction::WifiDisconnect } else { ControlAction::WifiConnect(n.clone()) }
            }),
            CtlAction::BtRow(i) => st.bt_devices.get(*i).filter(|d| d.audio).map(|d| {
                self.pending = Some(d.address.clone());
                ControlAction::BtConnect(d.address.clone(), !d.connected)
            }),
            CtlAction::AccessRow(item) => {
                let a = &mut st.access;
                let slot = match item {
                    AccessItem::Magnifier => &mut a.magnifier,
                    AccessItem::ColorFilters => &mut a.color_filters,
                    AccessItem::Narrator => &mut a.narrator,
                    AccessItem::MonoAudio => &mut a.mono_audio,
                    AccessItem::LiveCaptions => &mut a.live_captions,
                    AccessItem::StickyKeys => &mut a.sticky_keys,
                    AccessItem::VoiceAccess => &mut a.voice_access,
                };
                slot.map(|on| {
                    *slot = Some(!on);
                    ControlAction::Access(*item, !on)
                })
            }
            CtlAction::ProjectRow(m) => {
                st.project = Some(*m);
                Some(ControlAction::Project(*m))
            }
            CtlAction::CastRow => Some(ControlAction::Keys(KEYS_CAST)),
            _ => None,
        };
        match out {
            Some(c) => {
                self.act(c);
                true
            }
            None => false,
        }
    }

    fn draw_detail(&mut self, p: &mut Painter, area: RectF, kind: DetailKind, st: &ControlsState, hits: &mut Vec<HitRegion>) {
        if kind == DetailKind::Audio {
            return self.draw_audio(p, area, st, hits);
        }
        let theme = p.theme.clone();
        let head = RectF { h: HEAD_H, ..area };
        let back = RectF { w: 30.0, ..head };
        p.round_rect(back, 10.0, fade(theme.text, 0x10));
        p.icon(GLYPH_BACK, back, 11.0, theme.text);
        hits.push(HitRegion { rect: back, action: Action::Ctl(CtlAction::Back), drag: false });
        self.tips.push(back, CtlTip::Back);
        let t = TextStyle { size: 13.5, weight: 700, color: theme.text, ..TextStyle::default() };
        p.text(detail_title(kind), RectF { x: head.x + 40.0, w: 200.0, ..head }, &t);
        let radio = match kind {
            DetailKind::Wifi => Some((TileId::Wifi, st.wifi)),
            DetailKind::Bluetooth => Some((TileId::Bluetooth, st.bluetooth)),
            _ => None,
        };
        if let Some((id, Some(on))) = radio {
            let sw = RectF { x: head.x + head.w - 44.0, y: head.y + 5.0, w: 40.0, h: 20.0 };
            draw_switch(p, sw, on);
            hits.push(HitRegion { rect: sw, action: Action::Ctl(CtlAction::Toggle(id)), drag: false });
        }

        let foot = RectF { y: area.y + area.h - FOOT_H, h: FOOT_H, ..area };
        let (link, _) = detail_link(kind);
        let lt = TextStyle { size: 12.0, color: theme.text, ..TextStyle::default() };
        let w = label_button_width_for(p, link, &lt, 4.0, false);
        let lr = RectF { x: foot.x + 4.0, w, ..foot };
        p.text(link, lr, &lt);
        hits.push(HitRegion { rect: lr, action: Action::Ctl(CtlAction::MoreSettings), drag: false });
        if let Some(e) = &st.error {
            let et = TextStyle { size: 11.0, color: danger(&theme), align: Align::Right, ..TextStyle::default() };
            p.text(e, RectF { x: foot.x + 200.0, w: foot.w - 236.0, ..foot }, &et);
        }
        if matches!(kind, DetailKind::Wifi | DetailKind::Bluetooth | DetailKind::Cast) {
            let rr = RectF { x: foot.x + foot.w - 26.0, w: 26.0, ..foot };
            p.icon(GLYPH_REFRESH, rr, 12.0, theme.subtext);
            hits.push(HitRegion { rect: rr, action: Action::Ctl(CtlAction::Rescan), drag: false });
            self.tips.push(rr, CtlTip::Refresh);
        }

        let list = RectF { y: head.y + head.h + 8.0, h: foot.y - head.y - head.h - 14.0, ..area };
        let rows = detail_rows(kind, st, self.pending.as_deref());
        if rows.is_empty() {
            let et = TextStyle { size: 12.5, color: theme.subtext, align: Align::Center, ellipsis: false, ..TextStyle::default() };
            let Some((label, _)) = detail_help(kind, st) else { return p.text(detail_empty(kind, st), list, &et) };
            let words = RectF { x: list.x + 24.0, w: list.w - 48.0, h: list.h - HELP_H - 8.0, ..list };
            p.text(detail_empty(kind, st), words, &et);
            let help_style = TextStyle { size: 12.0, weight: 600, color: theme.text, align: Align::Center, ..TextStyle::default() };
            let w = label_button_width_for(p, label, &help_style, 12.0, false);
            let b = RectF { x: list.x + (list.w - w) / 2.0, y: words.y + words.h, w, h: HELP_H };
            p.round_rect(b, HELP_H / 2.0, fade(theme.text, 0x18));
            draw_label_button(p, b, label, &help_style);
            hits.push(HitRegion { rect: b, action: Action::Ctl(CtlAction::Help), drag: false });
            return;
        }
        let total = rows.len() as f32 * (DETAIL_ROW_H + 4.0);
        self.detail_scroll = self.detail_scroll.clamp(0.0, (total - list.h).max(0.0));
        let first_hit = hits.len();
        p.push_clip(list);
        let mut y = list.y - self.detail_scroll;
        for r in &rows {
            let rr = RectF { x: list.x, y, w: list.w, h: DETAIL_ROW_H };
            if rr.y + rr.h >= list.y && rr.y <= list.y + list.h {
                draw_row(p, rr, r, hits);
            }
            y += DETAIL_ROW_H + 4.0;
        }
        p.pop_clip();
        // Rows scrolled out of view must not take clicks.
        let tail: Vec<HitRegion> = hits.split_off(first_hit);
        hits.extend(tail.into_iter().filter_map(|mut h| {
            h.rect = intersect(h.rect, list)?;
            Some(h)
        }));
    }

    fn draw_tiles(&mut self, p: &mut Painter, r: RectF, st: &ControlsState, hits: &mut Vec<HitRegion>) {
        let all = present_first(tiles(st));
        self.tile_area = r;
        self.tile_scroll_max = tile_scroll_max(all.len(), TILE_COLUMNS, r.h);
        self.tile_scroll = self.tile_scroll.clamp(0.0, self.tile_scroll_max);

        let w = (r.w - (TILE_COLUMNS - 1) as f32 * GAP) / TILE_COLUMNS as f32;
        let first_hit = hits.len();
        p.push_clip(r);
        for (i, t) in all.iter().enumerate() {
            let col = i % TILE_COLUMNS;
            let row = i / TILE_COLUMNS;
            let cell = RectF {
                x: r.x + col as f32 * (w + GAP),
                y: r.y + row as f32 * (TILE_ITEM_H + GAP) - self.tile_scroll,
                w,
                h: TILE_ITEM_H,
            };
            draw_tile(p, cell, t, hits);
        }
        p.pop_clip();
        // Only the visible part of a scrolled item takes clicks.
        let tail: Vec<HitRegion> = hits.split_off(first_hit);
        hits.extend(tail.into_iter().filter_map(|mut h| {
            h.rect = intersect(h.rect, r)?;
            Some(h)
        }));
    }
}

fn intersect(a: RectF, b: RectF) -> Option<RectF> {
    let left = a.x.max(b.x);
    let top = a.y.max(b.y);
    let right = (a.x + a.w).min(b.x + b.w);
    let bottom = (a.y + a.h).min(b.y + b.h);
    (right > left && bottom > top).then_some(RectF { x: left, y: top, w: right - left, h: bottom - top })
}

/// An on/off switch like Windows' (accent pill with a contrasting knob when on).
fn draw_switch(p: &mut Painter, r: RectF, on: bool) {
    let theme = p.theme.clone();
    let knob_r = r.h / 2.0 - 4.0;
    if on {
        p.round_rect(r, r.h / 2.0, theme.accent);
        p.circle(r.x + r.w - r.h / 2.0, r.y + r.h / 2.0, knob_r, theme.on_accent());
    } else {
        p.round_rect(r, r.h / 2.0, fade(theme.text, 0x30));
        p.circle(r.x + r.h / 2.0, r.y + r.h / 2.0, knob_r, theme.text);
    }
}

fn draw_row(p: &mut Painter, r: RectF, row: &DetailRow, hits: &mut Vec<HitRegion>) {
    let theme = p.theme.clone();
    let bg = if row.selected { fade(theme.text, 0x18) } else { fade(theme.text, 0x0C) };
    p.round_rect(r, 10.0, bg);
    if row.selected {
        p.round_rect(RectF { x: r.x + 2.0, y: r.y + 8.0, w: 3.0, h: r.h - 16.0 }, 1.5, theme.accent);
    }
    p.icon(row.glyph, RectF { x: r.x + 8.0, w: 30.0, ..r }, 14.0, theme.text);
    let right_w = match row.control {
        RowControl::None => 0.0,
        RowControl::Switch(_) => 52.0,
        RowControl::Button(label) => {
            let bt = TextStyle { size: 11.5, weight: 600, ..TextStyle::default() };
            label_button_width_for(p, label, &bt, 8.0, false) + 8.0
        }
    };
    let text_x = r.x + 44.0;
    let text_w = r.w - 44.0 - right_w - 8.0;
    let title = TextStyle { size: 12.5, weight: if row.selected { 700 } else { 600 }, color: theme.text, ..TextStyle::default() };
    match &row.sub {
        Some(sub) => {
            p.text(&row.title, RectF { x: text_x, y: r.y + 4.0, w: text_w, h: 18.0 }, &title);
            let st = TextStyle { size: 11.0, color: theme.subtext, ..TextStyle::default() };
            p.text(sub, RectF { x: text_x, y: r.y + 21.0, w: text_w, h: 16.0 }, &st);
        }
        None => p.text(&row.title, RectF { x: text_x, w: text_w, ..r }, &title),
    }
    if row.selected && row.control == RowControl::None {
        p.icon(GLYPH_CHECK, RectF { x: r.x + r.w - 30.0, w: 24.0, ..r }, 11.0, theme.accent);
    }
    let Some(action) = &row.action else { return };
    let hit = match row.control {
        RowControl::None => r,
        RowControl::Switch(on) => {
            let sw = RectF { x: r.x + r.w - 50.0, y: r.y + r.h / 2.0 - 10.0, w: 40.0, h: 20.0 };
            draw_switch(p, sw, on);
            r
        }
        RowControl::Button(label) => {
            let bt = TextStyle { size: 11.5, weight: 600, color: theme.text, align: Align::Center, ..TextStyle::default() };
            let w = label_button_width_for(p, label, &bt, 8.0, false);
            let b = RectF { x: r.x + r.w - 8.0 - w, y: r.y + r.h / 2.0 - 13.0, w, h: 26.0 };
            p.round_rect(b, 8.0, fade(theme.text, 0x1C));
            draw_label_button(p, b, label, &bt);
            b
        }
    };
    hits.push(HitRegion { rect: hit, action: Action::Ctl(action.clone()), drag: false });
}

fn card(p: &mut Painter, r: RectF) {
    let c = p.theme.text;
    p.round_rect(r, CARD_RADIUS, fade(c, 0x12));
}

/// "Volume ............ 40%" beside a card's round icon.
fn heading(p: &mut Painter, card: RectF, icon: RectF, label: &str, value: Option<&str>) {
    let theme = p.theme.clone();
    let row = RectF { x: icon.x + icon.w + 8.0, w: card.x + card.w - icon.x - icon.w - 22.0, ..icon };
    let t = TextStyle { size: 12.5, weight: 700, color: theme.text, ..TextStyle::default() };
    p.text(label, row, &t);
    if let Some(v) = value {
        let s = TextStyle { size: 12.0, color: theme.subtext, align: Align::Right, mono: true, ..TextStyle::default() };
        p.text(v, row, &s);
    }
}

fn draw_slider(p: &mut Painter, bar: RectF, value: f32, live: bool, which: Slider, enabled: bool, hits: &mut Vec<HitRegion>) {
    let c = if live { p.theme.accent } else { p.theme.subtext };
    p.slider(bar, value, c);
    if enabled {
        // A taller grab area than the bar; x and width must match the bar.
        let grab = RectF { y: bar.y - 6.0, h: bar.h + 12.0, ..bar };
        hits.push(HitRegion { rect: grab, action: Action::Ctl(CtlAction::Slider(which)), drag: true });
    }
}

/// A Windows-style tile: a rounded button (split for Wi-Fi and Bluetooth)
/// with its label underneath.
fn draw_tile(p: &mut Painter, cell: RectF, t: &TileSpec, hits: &mut Vec<HitRegion>) {
    let theme = p.theme.clone();
    let btn = RectF { h: cell.h - LABEL_H, ..cell };
    let (bg, fg) = match t.state {
        TileState::On => (theme.accent, theme.on_accent()),
        TileState::Off => (fade(theme.text, 0x16), theme.text),
        TileState::Missing => (fade(theme.text, 0x08), fade(theme.subtext, 0x70)),
    };
    p.round_rect(btn, TILE_RADIUS, bg);
    let live = t.state != TileState::Missing;
    match t.kind {
        TileKind::Split => {
            let split_x = btn.x + (btn.w * 0.58).round();
            let left = RectF { w: split_x - btn.x, ..btn };
            let right = RectF { x: split_x, w: btn.x + btn.w - split_x, ..btn };
            p.icon(t.glyph, left, 25.2, fg);
            p.round_rect(RectF { x: split_x, y: btn.y + 14.4, w: 1.0, h: btn.h - 28.8 }, 0.5, fade(fg, 0x40));
            p.icon(GLYPH_CHEVRON, right, 18.0, fg);
            if live {
                hits.push(HitRegion { rect: left, action: Action::Ctl(CtlAction::Toggle(t.id)), drag: false });
                hits.push(HitRegion { rect: right, action: Action::Ctl(CtlAction::More(t.id)), drag: false });
            }
        }
        TileKind::Open(chevron) => {
            if chevron {
                p.icon(t.glyph, RectF { x: btn.x - 10.8, ..btn }, 25.2, fg);
                p.icon(GLYPH_CHEVRON, RectF { x: btn.x + 15.6, ..btn }, 16.8, fg);
            } else {
                p.icon(t.glyph, btn, 25.2, fg);
            }
            hits.push(HitRegion { rect: btn, action: Action::Ctl(CtlAction::More(t.id)), drag: false });
        }
        TileKind::Switch => {
            p.icon(t.glyph, btn, 25.2, fg);
            if live {
                hits.push(HitRegion { rect: btn, action: Action::Ctl(CtlAction::Toggle(t.id)), drag: false });
            }
        }
    }
    let label = TextStyle {
        size: 11.5,
        color: if live { theme.text } else { fade(theme.subtext, 0x90) },
        align: Align::Center,
        ..TextStyle::default()
    };
    p.text(&t.label, RectF { y: btn.y + btn.h + 2.0, h: LABEL_H - 2.0, ..cell }, &label);
}

impl Panel for ControlsPanel {
    fn id(&self) -> PanelId {
        PanelId::Controls
    }

    fn on_open(&mut self, ctx: &mut Ctx) {
        if self.service.is_none() {
            self.service = Some(Service::start(ctx.tx.clone()));
        }
    }

    fn on_close(&mut self, _ctx: &mut Ctx) {
        // Dropping the service ends its thread.
        self.service = None;
        self.dragging = None;
        self.last_send = None;
        self.outputs_open = false;
        self.detail = None;
        self.pending = None;
        self.audio_meter = None;
        self.mic_test_running = false;
        self.mic_test = None;
        self.speaker_test_running = false;
        self.speaker_test = None;
        self.audio_picker = None;
        self.tile_scroll = 0.0;
        self.over_tiles = false;
        self.tile_area = RectF::default();
    }

    fn draw(&mut self, p: &mut Painter, area: RectF, hits: &mut Vec<HitRegion>) {
        self.tips.clear();
        let Some(st) = self.state.clone() else {
            let t = TextStyle { size: 12.5, color: p.theme.subtext, align: Align::Center, ..TextStyle::default() };
            return p.text(i18n::text(key::CTL_LOADING), area, &t);
        };
        if let Some(kind) = self.detail {
            self.tile_area = RectF::default();
            self.over_tiles = false;
            return self.draw_detail(p, area, kind, &st, hits);
        }
        let left_w = (area.w * 0.42).floor();
        let left = RectF { w: left_w, h: area.h - FOOT_H - GAP, ..area };
        let right = RectF { x: area.x + left_w + GAP + 4.0, w: area.w - left_w - GAP - 4.0, ..area };
        if self.outputs_open {
            self.draw_outputs(p, left, &st, hits);
        } else {
            let (volume_h, brightness_h) = card_heights(left.h);
            self.draw_volume(p, RectF { h: volume_h, ..left }, &st, hits);
            self.draw_brightness(
                p,
                RectF { y: left.y + volume_h + GAP, h: brightness_h, ..left },
                &st,
                hits,
            );
        }
        self.draw_footer(p, RectF { y: area.y + area.h - FOOT_H, h: FOOT_H, ..RectF { w: left_w, ..area } }, &st, hits);
        self.draw_tiles(p, right, &st, hits);
    }

    fn on_action(&mut self, a: &Action, _ctx: &mut Ctx) -> bool {
        let Action::Ctl(a) = a else { return false };
        match a {
            CtlAction::Slider(_) => false,
            CtlAction::Slide(s, f, done) => self.slide(*s, *f, *done),
            CtlAction::ShowOutputs => {
                self.outputs_open = !self.outputs_open;
                self.outputs_scroll = 0.0;
                true
            }
            CtlAction::PickOutput(i) => self.pick_output(*i),
            CtlAction::SpeakerMute => {
                let Some(st) = &mut self.state else { return false };
                let Some(v) = st.volume.as_mut() else { return false };
                v.1 = !v.1;
                let a = ControlAction::SpeakerMute(v.1);
                self.act(a);
                true
            }
            CtlAction::Toggle(id) => {
                let Some(st) = &mut self.state else { return false };
                let Some(a) = flip(st, *id) else { return false };
                self.act(a);
                true
            }
            CtlAction::More(id) => {
                match detail_kind_of(*id) {
                    Some(kind) => self.open_detail(kind),
                    None => false,
                }
            }
            CtlAction::Back => {
                if self.audio_picker.is_some() {
                    self.audio_picker = None;
                    self.detail_scroll = 0.0;
                    true
                } else {
                    self.close_detail()
                }
            }
            CtlAction::Rescan => {
                self.act(ControlAction::Rescan);
                false
            }
            CtlAction::OpenAudio => {
                self.outputs_open = false;
                self.open_detail(DetailKind::Audio)
            }
            CtlAction::AudioToggleNotPresent(flow) => {
                let slot = flow_slot(*flow);
                self.audio_show_not_present[slot] = !self.audio_show_not_present[slot];
                true
            }
            CtlAction::AudioSetDefault { flow, role, id } => {
                if let Some(st) = &mut self.state {
                    for e in st.audio.endpoints.iter_mut().filter(|e| e.flow == *flow) {
                        e.defaults.retain(|r| r != role);
                        if e.id == *id && !e.defaults.contains(role) {
                            e.defaults.push(*role);
                        }
                    }
                }
                self.act(ControlAction::AudioSetDefault { flow: *flow, role: *role, id: id.clone() });
                true
            }
            CtlAction::AudioPickSession { pid, flow } => {
                let app = self.state.as_ref().and_then(|st| {
                    st.audio
                        .sessions
                        .iter()
                        .find(|s| s.pid == *pid && s.flow == *flow)
                        .map(|s| {
                            if s.name.is_empty() {
                                i18n::text(key::AUDIO_SYSTEM_SOUNDS).to_string()
                            } else {
                                s.name.clone()
                            }
                        })
                });
                match app {
                    Some(app) => {
                        self.audio_picker = Some(AudioPicker { pid: *pid, flow: *flow, app });
                        self.detail_scroll = 0.0;
                        true
                    }
                    None => false,
                }
            }
            CtlAction::AudioAssign { pid, flow, id } => {
                self.audio_picker = None;
                self.detail_scroll = 0.0;
                self.act(ControlAction::AudioAssign { pid: *pid, flow: *flow, id: id.clone() });
                true
            }
            CtlAction::AudioResetSession { pid, flow } => {
                self.audio_picker = None;
                self.detail_scroll = 0.0;
                self.act(ControlAction::AudioReset { pid: *pid, flow: *flow });
                true
            }
            CtlAction::AudioMicTest => {
                if !self.mic_test_running {
                    self.mic_test_running = true;
                    self.mic_test = None;
                    self.act(ControlAction::MicTest);
                }
                true
            }
            CtlAction::AudioSpeakerTest => {
                if !self.speaker_test_running {
                    self.speaker_test_running = true;
                    self.speaker_test = None;
                    self.act(ControlAction::SpeakerTest);
                }
                true
            }
            CtlAction::AudioPrivacy => {
                self.act(ControlAction::Open("ms-settings:privacy-microphone"));
                false
            }
            CtlAction::MoreSettings => {
                if let Some(kind) = self.detail {
                    self.act(ControlAction::Open(detail_link(kind).1));
                }
                false
            }
            CtlAction::Help => {
                let help = self.detail.zip(self.state.as_ref()).and_then(|(kind, st)| detail_help(kind, st));
                if let Some((_, page)) = help {
                    self.act(ControlAction::Open(page));
                }
                false
            }
            CtlAction::WifiRow(_) | CtlAction::BtRow(_) | CtlAction::AccessRow(_) | CtlAction::ProjectRow(_) | CtlAction::CastRow => {
                self.row_action(a)
            }
            CtlAction::Settings => {
                self.act(ControlAction::Open("ms-settings:"));
                false
            }
        }
    }

    fn on_hover(&mut self, x: f32, y: f32, _ctx: &mut Ctx) -> bool {
        self.over_tiles = self.tile_area.contains(x, y);
        self.over_outputs = self.outputs_area.contains(x, y);
        self.tips.hover(x, y)
    }

    fn hover_tooltip(&self, p: &Painter, max_w: f32) -> Option<MeasuredTooltip> {
        if self.dragging.is_some() {
            return None;
        }
        measure_label(p, i18n::text(ctl_tip_key(self.tips.current()?)), max_w)
    }

    fn on_leave(&mut self) -> bool {
        self.tips.leave()
    }

    fn on_wheel(&mut self, delta: i32) -> bool {
        if self.outputs_open && self.over_outputs {
            let old = self.outputs_scroll;
            self.outputs_scroll = (self.outputs_scroll - delta as f32 / 120.0 * ROW_H)
                .clamp(0.0, self.outputs_scroll_max);
            return self.outputs_scroll != old;
        }
        if self.detail.is_some() {
            self.detail_scroll = (self.detail_scroll - delta as f32 / 120.0 * WHEEL_STEP).max(0.0);
            return true;
        }
        if !self.over_tiles || self.tile_scroll_max <= 0.0 {
            return false;
        }
        let old = self.tile_scroll;
        self.tile_scroll = (self.tile_scroll - delta as f32 / 120.0 * TILE_ITEM_H)
            .clamp(0.0, self.tile_scroll_max);
        self.tile_scroll != old
    }

    fn on_event(&mut self, e: &AppEvent, _ctx: &mut Ctx) -> bool {
        match e {
            AppEvent::AudioMeter(level) => {
                if self.detail != Some(DetailKind::Audio) {
                    return false;
                }
                let changed = self.audio_meter != *level;
                self.audio_meter = *level;
                changed
            }
            AppEvent::AudioTest(event) => {
                match event {
                    TestEvent::Mic(result) => {
                        self.mic_test_running = false;
                        self.mic_test = Some(result.clone());
                    }
                    TestEvent::Speaker(result) => {
                        self.speaker_test_running = false;
                        self.speaker_test = Some(result.clone());
                    }
                }
                self.detail == Some(DetailKind::Audio)
            }
            AppEvent::Controls(s) => {
                if self.service.as_ref().is_some_and(|v| v.is_old(s)) {
                    return false;
                }
                self.pending = None;
                self.state = Some(merged(s.clone(), self.dragging));
                true
            }
            AppEvent::Volume { level, muted } => {
                let Some(st) = &mut self.state else { return false };
                if !matches!(self.dragging, Some((Slider::Volume, _))) {
                    st.volume = Some((*level, *muted));
                }
                true
            }
            AppEvent::MicMuted(m) => {
                let Some(st) = &mut self.state else { return false };
                st.mic_muted = Some(*m);
                true
            }
            AppEvent::Brightness(b) => {
                let Some(st) = &mut self.state else { return false };
                if !matches!(self.dragging, Some((Slider::Brightness, _))) {
                    st.brightness = Some(f32::from(*b) / 100.0);
                }
                true
            }
            _ => false,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cards_keep_their_content_height_when_the_column_has_room_to_spare() {
        assert_eq!(card_heights(400.0), (VOLUME_CARD_H, BRIGHTNESS_CARD_H));
    }

    #[test]
    fn cards_keep_their_content_height_when_they_exactly_fit() {
        let available = VOLUME_CARD_H + BRIGHTNESS_CARD_H + GAP;
        assert_eq!(card_heights(available), (VOLUME_CARD_H, BRIGHTNESS_CARD_H));
    }

    #[test]
    fn a_tight_column_shrinks_both_cards_in_proportion_and_keeps_the_gap() {
        let available = 127.5 + GAP;
        let (volume, brightness) = card_heights(available);
        assert_eq!((volume, brightness), (75.0, 52.5));
        assert_eq!(volume + brightness + GAP, available);
    }

    #[test]
    fn cards_stay_at_or_above_their_compact_minimums_when_they_can_fit() {
        let available = 119.0;
        let (volume, brightness) = card_heights(available);
        assert_eq!(volume, VOLUME_CARD_MIN_H);
        assert!(brightness >= BRIGHTNESS_CARD_MIN_H);
        assert_eq!(volume + brightness + GAP, available);
    }

    #[test]
    fn a_very_small_column_splits_proportionally_without_negative_heights() {
        let available = 85.0 + GAP;
        let (volume, brightness) = card_heights(available);
        assert!(volume >= 0.0);
        assert!(brightness >= 0.0);
        assert_eq!((volume, brightness), (50.0, 35.0));
        assert_eq!(volume + brightness + GAP, available);
    }

    #[test]
    fn a_bluetooth_list_windows_never_gives_offers_its_troubleshooter() {
        let asked = ControlsState { list_ready: false, ..state() };
        assert_eq!(detail_empty(DetailKind::Bluetooth, &asked), i18n::text(key::CTL_LOOKING));
        assert_eq!(detail_help(DetailKind::Bluetooth, &asked), None);
        let slow = ControlsState { list_slow: true, ..asked.clone() };
        assert_eq!(detail_empty(DetailKind::Bluetooth, &slow), i18n::text(key::CTL_BT_NOT_FOUND));
        assert_eq!(detail_help(DetailKind::Bluetooth, &slow), Some((i18n::text(key::CTL_TROUBLESHOOT), "ms-settings:troubleshoot")));
        // Wi-Fi waits for the location question instead.
        assert_eq!(detail_help(DetailKind::Wifi, &slow), None);
        // A late list replaces it.
        let late = ControlsState { list_ready: true, ..slow };
        assert_eq!(detail_help(DetailKind::Bluetooth, &late), None);
    }

    fn state() -> ControlsState {
        ControlsState {
            volume: Some((0.2, false)),
            mic_muted: Some(false),
            brightness: Some(0.5),
            wifi: Some(true),
            wifi_name: Some("Home".into()),
            bluetooth: Some(false),
            ..ControlsState::default()
        }
    }

    #[test]
    fn slider_values_go_out_at_most_every_33ms_but_always_on_release() {
        assert!(should_send(None, 1000, false));
        assert!(!should_send(Some(1000), 1020, false));
        assert!(should_send(Some(1000), 1033, false));
        assert!(should_send(Some(1000), 1001, true));
    }

    #[test]
    fn incoming_state_keeps_the_value_being_dragged() {
        let got = merged(state(), Some((Slider::Volume, 0.8)));
        assert_eq!(got.volume, Some((0.8, false)));
        assert_eq!(got.brightness, Some(0.5));
        let got = merged(state(), Some((Slider::Brightness, 0.1)));
        assert_eq!(got.brightness, Some(0.1));
        assert_eq!(merged(state(), None), state());
    }

    #[test]
    fn volume_icon_follows_level_and_mute() {
        assert_eq!(volume_glyph(0.5, true), GLYPH_MUTE);
        assert_eq!(volume_glyph(0.0, false), GLYPH_MUTE);
        assert_eq!(volume_glyph(0.1, false), GLYPH_VOLUME[1]);
        assert_eq!(volume_glyph(1.0, false), GLYPH_VOLUME[3]);
    }

    #[test]
    fn tiles_fill_one_vertically_scrolling_grid_without_power_mode() {
        let t = tiles(&state());
        let ids: Vec<TileId> = t.iter().map(|t| t.id).collect();
        assert_eq!(
            ids,
            [
                TileId::Wifi,
                TileId::Bluetooth,
                TileId::Airplane,
                TileId::Accessibility,
                TileId::EnergySaver,
                TileId::LiveCaptions,
                TileId::NightLight,
                TileId::Hotspot,
                TileId::Nearby,
                TileId::Cast,
                TileId::Project,
                TileId::Mic,
            ]
        );
        assert_eq!(tile_rows(t.len(), TILE_COLUMNS), 4);
        assert_eq!(tile_content_height(t.len(), TILE_COLUMNS), 320.0);
        assert_eq!(tile_scroll_max(t.len(), TILE_COLUMNS, 202.0), 118.0);
        assert_eq!(tile_scroll_max(t.len(), TILE_COLUMNS, 442.0), 0.0);
    }
    #[test]
    fn the_right_side_scrolls_by_fixed_rows_instead_of_flipping_pages() {
        let mut c = ControlsPanel::new();
        c.tile_area = RectF { x: 0.0, y: 0.0, w: 300.0, h: 100.0 };
        c.tile_scroll_max = tile_scroll_max(12, TILE_COLUMNS, 100.0);
        c.over_tiles = true;
        assert_eq!(
            c.tile_scroll_max,
            tile_content_height(12, TILE_COLUMNS) - 100.0
        );
        assert!(c.on_wheel(-120));
        assert_eq!(c.tile_scroll, TILE_ITEM_H);
        assert!(c.on_wheel(-120));
        assert_eq!(c.tile_scroll, 2.0 * TILE_ITEM_H);
        assert!(c.on_wheel(120));
        assert_eq!(c.tile_scroll, TILE_ITEM_H);
        c.over_tiles = false;
        assert!(!c.on_wheel(-120));
        assert_eq!(c.tile_scroll, TILE_ITEM_H);
    }

    #[test]
    fn wifi_tile_shows_the_network_name_only_while_on() {
        assert_eq!(tiles(&state())[0].label, "Home");
        let off = ControlsState { wifi: Some(false), ..state() };
        assert_eq!(tiles(&off)[0].label, "Wi-Fi");
        assert_eq!(tiles(&off)[0].state, TileState::Off);
    }

    #[test]
    fn missing_hardware_is_greyed_and_a_flip_does_nothing() {
        let mut st = state();
        assert_eq!(tiles(&st)[7].state, TileState::Missing);
        assert_eq!(flip(&mut st, TileId::Hotspot), None);
        assert_eq!(flip(&mut st, TileId::Bluetooth), Some(ControlAction::Bluetooth(true)));
        assert_eq!(st.bluetooth, Some(true));
        assert_eq!(flip(&mut st, TileId::Mic), Some(ControlAction::MicMute(true)));
    }

    #[test]
    fn wifi_page_puts_the_connected_network_first_with_disconnect() {
        use super::super::wifi::WifiNet;
        let st = ControlsState {
            networks: vec![
                WifiNet { ssid: "Home".into(), bars: 4, secure: true, connected: true },
                WifiNet { ssid: "Cafe".into(), bars: 2, secure: false, connected: false },
            ],
            ..state()
        };
        let rows = detail_rows(DetailKind::Wifi, &st, Some("Cafe"));
        assert_eq!(rows[0].control, RowControl::Button(i18n::text(key::CTL_DISCONNECT)));
        assert_eq!(rows[0].sub.as_deref(), Some(i18n::text(key::CTL_CONNECTED_SECURED)));
        assert!(rows[0].selected);
        assert_eq!(rows[1].control, RowControl::Button(i18n::text(key::CTL_CONNECT)));
        assert_eq!(rows[1].sub.as_deref(), Some(i18n::text(key::CTL_WORKING)));
        assert_eq!(rows[1].action, Some(CtlAction::WifiRow(1)));
    }

    #[test]
    fn project_page_lists_four_modes_and_marks_the_current_one() {
        let st = ControlsState { project: Some(ProjectMode::Extend), ..state() };
        let rows = detail_rows(DetailKind::Project, &st, None);
        assert_eq!(rows.len(), 4);
        assert_eq!(rows.iter().filter(|r| r.selected).map(|r| r.title.as_str()).collect::<Vec<_>>(), [i18n::text(key::CTL_PROJECT_EXTEND)]);
    }

    #[test]
    fn accessibility_page_has_switches_and_skips_missing_items() {
        let mut st = state();
        st.access.magnifier = Some(true);
        st.access.sticky_keys = Some(false);
        let rows = detail_rows(DetailKind::Accessibility, &st, None);
        let got: Vec<(&str, RowControl)> = rows.iter().map(|r| (r.title.as_str(), r.control.clone())).collect();
        assert_eq!(got, [(i18n::text(key::CTL_MAGNIFIER), RowControl::Switch(true)), (i18n::text(key::CTL_STICKY_KEYS), RowControl::Switch(false))]);
    }

    #[test]
    fn the_more_arrow_opens_a_page_for_wifi_bluetooth_accessibility_cast_project_and_sound() {
        for id in [
            TileId::Wifi,
            TileId::Bluetooth,
            TileId::Accessibility,
            TileId::Cast,
            TileId::Project,
            TileId::Mic,
        ] {
            assert!(detail_kind_of(id).is_some(), "{id:?}");
        }
        assert_eq!(detail_kind_of(TileId::Mic), Some(DetailKind::Audio));
        assert_eq!(detail_kind_of(TileId::EnergySaver), None);
    }

    #[test]
    fn energy_saver_is_a_switch_that_flips_in_place_not_a_settings_link() {
        let mut st = ControlsState { energy_saver: Some(false), ..state() };
        assert_eq!(tiles(&st)[4].kind, TileKind::Switch);
        assert_eq!(flip(&mut st, TileId::EnergySaver), Some(ControlAction::EnergySaver(true)));
        assert_eq!(st.energy_saver, Some(true));
    }

    #[test]
    fn battery_icon_tracks_level_and_charging() {
        assert_eq!(battery_glyph(100, false), GLYPH_BATTERY_FULL);
        assert_eq!(battery_glyph(83, true), char::from_u32(GLYPH_CHARGING_0 + 8).unwrap());
        assert_eq!(battery_glyph(4, false), char::from_u32(GLYPH_BATTERY_0).unwrap());
    }

    #[test]
    fn a_charging_battery_is_green_on_every_theme() {
        let cfg = crate::config::Config::default();
        for (name, theme) in &cfg.themes {
            assert_eq!(battery_color(false, theme), theme.text, "{name}");
            let want = if name == "light" { CHARGING_ON_LIGHT } else { CHARGING };
            assert_eq!(battery_color(true, theme), want, "{name}");
        }
    }

    #[test]
    #[ignore = "a picture for the README"]
    fn picture_controls() {
        let mut c = ControlsPanel::new();
        c.state = Some(ControlsState {
            volume: Some((0.62, false)),
            brightness: Some(0.8),
            bluetooth: Some(true),
            airplane: Some(false),
            energy_saver: Some(false),
            night_light: Some(true),
            hotspot: Some(false),
            nearby: Some(false),
            battery: Some((84, false)),
            outputs: vec![crate::controls::audio::Output { id: String::new(), name: "Speakers".into(), default: true }],
            ..state()
        });
        crate::ui::painter::shot::tab(PanelId::Controls, |p, area, hits| c.draw(p, area, hits));
    }

    /// A desktop PC on a cable: no radios, battery, microphone or brightness.
    #[test]
    fn a_pc_without_any_of_it_shows_grey_tiles_that_do_nothing() {
        let mut c = ControlsPanel::new();
        c.state = Some(ControlsState { volume: Some((0.4, false)), ..ControlsState::default() });
        let mut hits = Vec::new();
        crate::ui::painter::shot::take("controls-bare", 528, 400, |p| c.draw(p, RectF { x: 0.0, y: 0.0, w: 528.0, h: 400.0 }, &mut hits));
        let has = |a: CtlAction| hits.iter().any(|h| matches!(&h.action, Action::Ctl(b) if *b == a));
        for id in [TileId::Wifi, TileId::Bluetooth, TileId::Airplane, TileId::EnergySaver] {
            assert!(!has(CtlAction::Toggle(id)) && !has(CtlAction::More(id)), "{id:?}");
        }
        assert!(has(CtlAction::Toggle(TileId::LiveCaptions)));
        // What there is fills the first places.
        let order = present_first(tiles(c.state.as_ref().unwrap()));
        let ids: Vec<TileId> = order.iter().take(5).map(|t| t.id).collect();
        assert_eq!(ids, [TileId::Accessibility, TileId::LiveCaptions, TileId::Cast, TileId::Project, TileId::Wifi]);
    }

    #[test]
    fn not_present_devices_are_collapsed_until_expanded() {
        let audio = AudioDetails {
            endpoints: vec![
                Endpoint {
                    id: "speakers".into(),
                    name: "Speakers".into(),
                    flow: Flow::Render,
                    state: EndpointState::Active,
                    muted: Some(false),
                    defaults: vec![Role::Console],
                },
                Endpoint {
                    id: "old".into(),
                    name: "Old headset".into(),
                    flow: Flow::Render,
                    state: EndpointState::NotPresent,
                    muted: None,
                    defaults: Vec::new(),
                },
            ],
            ..AudioDetails::default()
        };
        let collapsed = audio_device_blocks(&audio, Flow::Render, false);
        assert_eq!(collapsed.len(), 2);
        assert!(matches!(&collapsed[0], AudioBlock::Device(id) if id == "speakers"));
        assert!(matches!(&collapsed[1], AudioBlock::NotPresent { flow: Flow::Render, count: 1 }));
        let expanded = audio_device_blocks(&audio, Flow::Render, true);
        assert_eq!(expanded.len(), 3);
        assert!(matches!(&expanded[2], AudioBlock::Device(id) if id == "old"));
    }

    #[test]
    fn only_usable_devices_get_role_buttons() {
        let audio = AudioDetails {
            supported: true,
            endpoints: vec![
                Endpoint {
                    id: "speakers".into(),
                    name: "Speakers".into(),
                    flow: Flow::Render,
                    state: EndpointState::Active,
                    muted: Some(false),
                    defaults: vec![Role::Console],
                },
                Endpoint {
                    id: "old".into(),
                    name: "Old headset".into(),
                    flow: Flow::Render,
                    state: EndpointState::NotPresent,
                    muted: None,
                    defaults: Vec::new(),
                },
            ],
            ..AudioDetails::default()
        };
        let st = ControlsState { audio, ..ControlsState::default() };
        let mut c = ControlsPanel::new();
        c.state = Some(st.clone());
        c.audio_show_not_present[flow_slot(Flow::Render)] = true;
        let mut hits = Vec::new();
        crate::ui::painter::shot::take("audio-device-roles", 640, 400, |p| {
            c.draw_audio_main(p, RectF { x: 0.0, y: 0.0, w: 640.0, h: 400.0 }, &st, &mut hits);
        });
        let role_ids: Vec<&str> = hits
            .iter()
            .filter_map(|h| match &h.action {
                Action::Ctl(CtlAction::AudioSetDefault { id, .. }) => Some(id.as_str()),
                _ => None,
            })
            .collect();
        assert_eq!(role_ids, ["speakers", "speakers", "speakers"]);
    }

    #[test]
    fn active_device_subtitle_names_its_default_roles() {
        let e = Endpoint {
            id: "speakers".into(),
            name: "Speakers".into(),
            flow: Flow::Render,
            state: EndpointState::Active,
            muted: Some(false),
            defaults: vec![Role::Console, Role::Multimedia],
        };
        let sub = endpoint_subtitle(&e);
        assert!(sub.contains(" / "), "{sub}");
        assert!(!sub.contains("Not present"), "{sub}");
    }

    #[test]
    fn every_icon_tooltip_is_a_translated_phrase() {
        for tip in [
            CtlTip::Mute,
            CtlTip::Unmute,
            CtlTip::Audio,
            CtlTip::Back,
            CtlTip::Refresh,
            CtlTip::Settings,
        ] {
            let key = ctl_tip_key(tip);
            assert!(!key.is_empty());
            for language in [i18n::Language::Ja, i18n::Language::En, i18n::Language::Ko] {
                let shown = i18n::text_in(language, key);
                assert!(!shown.is_empty());
                assert_ne!(shown, key);
            }
        }
    }
}
