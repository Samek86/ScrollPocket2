//! Detailed sound settings: every playback and recording device, the
//! default device for each role, per-app endpoints, microphone privacy and
//! level, test sounds, and a diagnostics pass over all of it.
//!
//! The pure parts (role/flow mapping and the warning rules) are at the top;
//! the WASAPI, policy-config and registry calls are below them.

#![allow(non_snake_case)]
#![allow(non_upper_case_globals)]

use std::collections::HashMap;
use std::time::{Duration, Instant};

use windows::Win32::Foundation::{ERROR_NO_MORE_ITEMS, ERROR_SUCCESS};
use windows::Win32::Media::Audio::Endpoints::{IAudioEndpointVolume, IAudioMeterInformation};
use windows::Win32::Media::Audio::{
    AUDCLNT_BUFFERFLAGS_SILENT, AUDCLNT_SHAREMODE_SHARED, DEVICE_STATE, DEVICE_STATE_ACTIVE,
    DEVICE_STATE_DISABLED, DEVICE_STATE_NOTPRESENT, DEVICE_STATE_UNPLUGGED, DEVICE_STATEMASK_ALL,
    ERole, EDataFlow, IAudioCaptureClient, IAudioClient, IAudioRenderClient, IAudioSessionControl,
    IAudioSessionControl2, IAudioSessionManager2, IMMDeviceEnumerator, WAVEFORMATEX,
    WAVEFORMATEXTENSIBLE, eCapture, eCommunications, eConsole, eMultimedia, eRender,
};
use windows::Win32::System::Com::{CLSCTX_ALL, CoTaskMemFree};
use windows::Win32::UI::Shell::SHLoadIndirectString;
use windows::Win32::System::Registry::{
    HKEY, HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE, KEY_READ, RRF_RT_REG_DWORD, RRF_RT_REG_SZ,
    RegCloseKey, RegEnumKeyExW, RegGetValueW, RegOpenKeyExW,
};
use windows::core::{GUID, HSTRING, Interface, PCWSTR, PWSTR, w};

use super::Audio;
use crate::i18n::{self, key};
use crate::support::{Support, guard};
use crate::taskmgr::sys::ProcReader;

/// Which way sound goes.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Flow {
    Render,
    Capture,
}

impl Flow {
    pub const ALL: [Flow; 2] = [Flow::Render, Flow::Capture];

    pub fn raw(self) -> EDataFlow {
        match self {
            Flow::Render => eRender,
            Flow::Capture => eCapture,
        }
    }

    pub fn from_raw(raw: EDataFlow) -> Option<Flow> {
        match raw {
            eRender => Some(Flow::Render),
            eCapture => Some(Flow::Capture),
            _ => None,
        }
    }
}

/// Windows' three default-device roles.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Role {
    Console,
    Multimedia,
    Communications,
}

impl Role {
    pub const ALL: [Role; 3] = [Role::Console, Role::Multimedia, Role::Communications];

    pub fn raw(self) -> ERole {
        match self {
            Role::Console => eConsole,
            Role::Multimedia => eMultimedia,
            Role::Communications => eCommunications,
        }
    }

    pub fn from_raw(raw: ERole) -> Option<Role> {
        match raw {
            eConsole => Some(Role::Console),
            eMultimedia => Some(Role::Multimedia),
            eCommunications => Some(Role::Communications),
            _ => None,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EndpointState {
    Active,
    Disabled,
    Unplugged,
    NotPresent,
    Unknown,
}

impl EndpointState {
    fn from_raw(raw: DEVICE_STATE) -> EndpointState {
        if raw.0 & DEVICE_STATE_ACTIVE.0 != 0 {
            EndpointState::Active
        } else if raw.0 & DEVICE_STATE_DISABLED.0 != 0 {
            EndpointState::Disabled
        } else if raw.0 & DEVICE_STATE_UNPLUGGED.0 != 0 {
            EndpointState::Unplugged
        } else if raw.0 & DEVICE_STATE_NOTPRESENT.0 != 0 {
            EndpointState::NotPresent
        } else {
            EndpointState::Unknown
        }
    }

    /// Order on the sound page: usable devices, then disabled or unplugged
    /// ones, and endpoints Windows no longer sees last.
    fn sort_rank(self) -> u8 {
        match self {
            EndpointState::Active => 0,
            EndpointState::Disabled | EndpointState::Unplugged | EndpointState::Unknown => 1,
            EndpointState::NotPresent => 2,
        }
    }

    /// Whether Windows still sees the device. Not-present endpoints are kept
    /// for diagnostics, but aren't offered for playback or roles.
    pub fn present(self) -> bool {
        self != EndpointState::NotPresent
    }

    pub fn usable(self) -> bool {
        self == EndpointState::Active
    }
 }

/// Puts usable devices first and not-present ones last, each group by name.
/// Stable, so endpoints that compare equal keep Windows' order.
pub fn sort_endpoints(endpoints: &mut [Endpoint]) {
    endpoints.sort_by(|a, b| {
        a.state
            .sort_rank()
            .cmp(&b.state.sort_rank())
            .then_with(|| a.name.cmp(&b.name))
    });
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct EndpointRef {
    pub id: String,
    pub name: String,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Endpoint {
    pub id: String,
    pub name: String,
    pub flow: Flow,
    pub state: EndpointState,
    pub muted: Option<bool>,
    /// Roles this endpoint is the default for.
    pub defaults: Vec<Role>,
}

impl Endpoint {
    pub fn default_for(&self, role: Role) -> bool {
        self.defaults.contains(&role)
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct RoleDefaults {
    pub console: Option<EndpointRef>,
    pub multimedia: Option<EndpointRef>,
    pub communications: Option<EndpointRef>,
}

impl RoleDefaults {
    pub fn get(&self, role: Role) -> Option<&EndpointRef> {
        match role {
            Role::Console => self.console.as_ref(),
            Role::Multimedia => self.multimedia.as_ref(),
            Role::Communications => self.communications.as_ref(),
        }
    }

    fn set(&mut self, role: Role, value: Option<EndpointRef>) {
        match role {
            Role::Console => self.console = value,
            Role::Multimedia => self.multimedia = value,
            Role::Communications => self.communications = value,
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct DefaultDevices {
    pub render: RoleDefaults,
    pub capture: RoleDefaults,
}

impl DefaultDevices {
    pub fn for_flow(&self, flow: Flow) -> &RoleDefaults {
        match flow {
            Flow::Render => &self.render,
            Flow::Capture => &self.capture,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SessionState {
    Active,
    Inactive,
    Expired,
}

#[derive(Clone, Debug, PartialEq)]
pub struct AppSession {
    pub pid: u32,
    pub name: String,
    pub flow: Flow,
    /// The endpoint the session is on now.
    pub endpoint_id: String,
    /// The endpoint Windows will use for this app, when it has one.
    pub assigned_id: Option<String>,
    pub state: SessionState,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MicAppAccess {
    /// The last part of the app's path, or its package family name.
    pub name: String,
    pub path: String,
    pub allowed: bool,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct MicPrivacy {
    /// The consent store could be read.
    pub supported: bool,
    /// Windows' "Microphone access" switch; None when it isn't there.
    pub allowed: Option<bool>,
    pub apps: Vec<MicAppAccess>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum AudioWarning {
    NoDefault { flow: Flow, role: Role },
    CommunicationDefaultDiffers { flow: Flow },
    CommunicationAppElsewhere {
        app: String,
        flow: Flow,
        actual: String,
        expected: String,
    },
    Muted { flow: Flow, name: String },
    Disabled { flow: Flow, name: String },
}

#[derive(Clone, Debug)]
pub enum TestEvent {
    Mic(Result<f32, String>),
    Speaker(Result<(), String>),
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct AudioDetails {
    /// The Windows audio service could be opened.
    pub supported: bool,
    /// The undocumented per-app endpoint API exists.
    pub per_app_supported: bool,
    pub endpoints: Vec<Endpoint>,
    pub defaults: DefaultDevices,
    pub sessions: Vec<AppSession>,
    pub privacy: MicPrivacy,
    pub warnings: Vec<AudioWarning>,
    /// A list could not be read.
    pub error: Option<String>,
}

impl AudioDetails {
    pub fn endpoint(&self, id: &str) -> Option<&Endpoint> {
        self.endpoints.iter().find(|e| e.id == id)
    }

    pub fn endpoint_name(&self, id: &str) -> String {
        self.endpoint(id)
            .map(|e| e.name.clone())
            .unwrap_or_else(|| i18n::text(key::AUDIO_UNKNOWN_DEVICE).to_string())
    }

    pub fn for_flow(&self, flow: Flow) -> impl Iterator<Item = &Endpoint> {
        self.endpoints.iter().filter(move |e| e.flow == flow)
    }

    /// Endpoints Windows still sees, for the device lists.
    pub fn present(&self, flow: Flow) -> impl Iterator<Item = &Endpoint> {
        self.for_flow(flow).filter(|e| e.state.present())
    }

    /// Endpoints that are gone; kept for diagnostics and shown on request.
    pub fn not_present(&self, flow: Flow) -> impl Iterator<Item = &Endpoint> {
        self.for_flow(flow).filter(|e| !e.state.present())
    }
}

/// Apps that use the communications endpoint. A mismatch matters most for
/// these: Teams can play a call on another device than Windows' default.
pub fn is_communication_app(name: &str) -> bool {
    let n = name.to_ascii_lowercase();
    let stem = n.strip_suffix(".exe").unwrap_or(&n);
    [
        "teams",
        "ms-teams",
        "msteams",
        "zoom",
        "discord",
        "skype",
        "slack",
        "webex",
        "meet",
        "gotomeeting",
        "bluejeans",
        "teamspeak",
        "mumble",
        "element",
        "signal",
    ]
    .iter()
    .any(|app| stem == *app || stem.ends_with(&format!("-{app}")) || stem.ends_with(&format!(" {app}")))
}

/// What is worth telling the user about the current devices.
pub fn warning_rules(
    defaults: &DefaultDevices,
    endpoints: &[Endpoint],
    sessions: &[AppSession],
) -> Vec<AudioWarning> {
    let mut out = Vec::new();
    for flow in Flow::ALL {
        let d = defaults.for_flow(flow);
        let any_device = endpoints.iter().any(|e| e.flow == flow && e.state.usable());
        for role in Role::ALL {
            if any_device && d.get(role).is_none() {
                out.push(AudioWarning::NoDefault { flow, role });
            }
        }
        if let Some(communications) = &d.communications {
            let differs = [&d.console, &d.multimedia]
                .into_iter()
                .flatten()
                .any(|other| other.id != communications.id);
            if differs {
                out.push(AudioWarning::CommunicationDefaultDiffers { flow });
            }
        }
        if let Some(expected) = &d.communications {
            for s in sessions.iter().filter(|s| s.flow == flow && is_communication_app(&s.name)) {
                let actual_id = s.assigned_id.as_deref().unwrap_or(&s.endpoint_id);
                if actual_id != expected.id {
                    let actual = endpoints
                        .iter()
                        .find(|e| e.id == actual_id)
                        .map(|e| e.name.clone())
                        .unwrap_or_else(|| i18n::text(key::AUDIO_UNKNOWN_DEVICE).to_string());
                    out.push(AudioWarning::CommunicationAppElsewhere {
                        app: s.name.clone(),
                        flow,
                        actual,
                        expected: expected.name.clone(),
                    });
                }
            }
        }
    }
    for e in endpoints {
        if e.state.usable() && e.muted == Some(true) {
            out.push(AudioWarning::Muted { flow: e.flow, name: e.name.clone() });
        }
        if !e.state.usable() {
            out.push(AudioWarning::Disabled { flow: e.flow, name: e.name.clone() });
        }
    }
    out
}

/// Reads everything the audio page shows. Missing pieces are empty, not
/// errors: a PC without a microphone still has playback devices.
pub fn read_details(audio: Option<&Audio>, procs: &mut ProcReader) -> AudioDetails {
    let Some(audio) = audio else {
        return AudioDetails::default();
    };
    let enumerator = audio.enumerator();
    let mut error = None;
    let mut endpoints = Vec::new();
    for flow in Flow::ALL {
        match enumerate(enumerator, flow) {
            Ok(mut list) => endpoints.append(&mut list),
            Err(e) => error = Some(e),
        }
    }
    let defaults = read_defaults(enumerator);
    mark_defaults(&mut endpoints, &defaults);
    sort_endpoints(&mut endpoints);
    let per_app_supported = app_policy::supported();
    let sessions = list_sessions(enumerator, &endpoints, procs, per_app_supported);
    let privacy = mic_privacy();
    let warnings = warning_rules(&defaults, &endpoints, &sessions);
    AudioDetails {
        supported: true,
        per_app_supported,
        endpoints,
        defaults,
        sessions,
        privacy,
        warnings,
        error,
    }
}

fn enumerate(enumerator: &IMMDeviceEnumerator, flow: Flow) -> Result<Vec<Endpoint>, String> {
    let all = unsafe { enumerator.EnumAudioEndpoints(flow.raw(), DEVICE_STATE(DEVICE_STATEMASK_ALL)) }
        .map_err(|e| e.message().to_string())?;
    let count = unsafe { all.GetCount() }.unwrap_or(0);
    let mut out = Vec::new();
    for i in 0..count {
        let Ok(device) = (unsafe { all.Item(i) }) else { continue };
        let Some(id) = super::device_id(&device) else { continue };
        let name = super::friendly_name(&device).unwrap_or_else(|| match flow {
            Flow::Render => i18n::text(key::AUDIO_SPEAKER).to_string(),
            Flow::Capture => i18n::text(key::CTL_MICROPHONE).to_string(),
        });
        let state = EndpointState::from_raw(unsafe { device.GetState() }.unwrap_or(DEVICE_STATE(0)));
        let muted = if state.usable() {
            unsafe { device.Activate::<IAudioEndpointVolume>(CLSCTX_ALL, None) }
                .ok()
                .and_then(|v| unsafe { v.GetMute() }.ok())
                .map(|m| m.as_bool())
        } else {
            None
        };
        out.push(Endpoint { id, name, flow, state, muted, defaults: Vec::new() });
    }
    Ok(out)
}

fn read_defaults(enumerator: &IMMDeviceEnumerator) -> DefaultDevices {
    let mut out = DefaultDevices::default();
    for flow in Flow::ALL {
        for role in Role::ALL {
            let value = unsafe { enumerator.GetDefaultAudioEndpoint(flow.raw(), role.raw()) }
                .ok()
                .and_then(|d| {
                    let id = super::device_id(&d)?;
                    let name = super::friendly_name(&d).unwrap_or_else(|| id.clone());
                    Some(EndpointRef { id, name })
                });
            match flow {
                Flow::Render => out.render.set(role, value),
                Flow::Capture => out.capture.set(role, value),
            }
        }
    }
    out
}

fn mark_defaults(endpoints: &mut [Endpoint], defaults: &DefaultDevices) {
    for e in endpoints {
        let roles = defaults.for_flow(e.flow);
        e.defaults = Role::ALL.into_iter().filter(|r| roles.get(*r).is_some_and(|d| d.id == e.id)).collect();
    }
}

fn list_sessions(
    enumerator: &IMMDeviceEnumerator,
    endpoints: &[Endpoint],
    procs: &mut ProcReader,
    per_app_supported: bool,
) -> Vec<AppSession> {
    let names: HashMap<u32, String> = procs.read().into_iter().map(|p| (p.id.pid, p.image)).collect();
    let mut found: HashMap<(u32, Flow), AppSession> = HashMap::new();
    for endpoint in endpoints.iter().filter(|e| e.state.usable()) {
        let Ok(device) = (unsafe { enumerator.GetDevice(PCWSTR(wide(&endpoint.id).as_ptr())) }) else {
            continue;
        };
        let Ok(manager) = (unsafe { device.Activate::<IAudioSessionManager2>(CLSCTX_ALL, None) }) else {
            continue;
        };
        let Ok(list) = (unsafe { manager.GetSessionEnumerator() }) else {
            continue;
        };
        let count = unsafe { list.GetCount() }.unwrap_or(0);
        for i in 0..count {
            let Ok(control) = (unsafe { list.GetSession(i) }) else {
                continue;
            };
            let Ok(control2) = control.cast::<IAudioSessionControl2>() else {
                continue;
            };
            let pid = unsafe { control2.GetProcessId() }.unwrap_or(0);
            // S_FALSE (1) means "not system sounds" and is still a success HRESULT.
            let system = unsafe { control2.IsSystemSoundsSession() }.0 == 0;
            let state = match unsafe { control.GetState() } {
                Ok(s) if s == windows::Win32::Media::Audio::AudioSessionStateActive => SessionState::Active,
                Ok(s) if s == windows::Win32::Media::Audio::AudioSessionStateInactive => SessionState::Inactive,
                _ => SessionState::Expired,
            };
            if state == SessionState::Expired {
                continue;
            }
            let name = if system {
                String::new()
            } else {
                names.get(&pid).cloned().unwrap_or_else(|| session_name(&control))
            };
            let assigned = per_app_supported
                .then(|| app_policy::get(pid, endpoint.flow, Role::Console))
                .flatten()
                .filter(|id| !id.is_empty());
            let key = (pid, endpoint.flow);
            let replace = found.get(&key).is_none_or(|old| old.state != SessionState::Active && state == SessionState::Active);
            if replace {
                found.insert(
                    key,
                    AppSession {
                        pid,
                        name,
                        flow: endpoint.flow,
                        endpoint_id: endpoint.id.clone(),
                        assigned_id: assigned,
                        state,
                    },
                );
            }
        }
    }
    let mut sessions: Vec<AppSession> = found.into_values().collect();
    sessions.sort_by(|a, b| {
        a.name
            .to_ascii_lowercase()
            .cmp(&b.name.to_ascii_lowercase())
            .then(a.pid.cmp(&b.pid))
            .then(a.flow.raw().0.cmp(&b.flow.raw().0))
    });
    sessions
}

fn session_name(control: &IAudioSessionControl) -> String {
    unsafe {
        let Ok(p) = control.GetDisplayName() else { return String::new() };
        let name = p.to_string().unwrap_or_default();
        CoTaskMemFree(Some(p.0 as _));
        if name.starts_with('@') {
            let source = wide(&name);
            let mut buf = [0u16; 512];
            if SHLoadIndirectString(PCWSTR(source.as_ptr()), &mut buf, None).is_ok() {
                let len = buf.iter().position(|c| *c == 0).unwrap_or(buf.len());
                return String::from_utf16_lossy(&buf[..len]);
            }
        }
        name
    }
}

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain([0]).collect()
}

/// Sets one role's default. IPolicyConfig works for both render and capture
/// endpoints; the endpoint id decides the direction.
pub fn set_default_for_role(role: Role, id: &str) -> Support<()> {
    let wide = wide(id);
    guard(|| policy::set_default(PCWSTR(wide.as_ptr()), role.raw()))
}

/// Sets every role of one direction; the volume card's output picker.
pub fn set_default_for_all_roles(id: &str) -> Support<()> {
    let wide = wide(id);
    guard(|| policy::set_all(PCWSTR(wide.as_ptr()), &Role::ALL.map(Role::raw)))
}

mod policy {
    use windows::Win32::Media::Audio::ERole;
    use windows::Win32::System::Com::{CLSCTX_ALL, CoCreateInstance};
    use windows::core::{GUID, HRESULT, IUnknown, PCWSTR, Result, interface};

    pub const CLSID_POLICY_CONFIG: GUID = GUID::from_u128(0x870af99c_171d_4f9e_af0d_e63df40c2bc9);

    pub fn set_default(id: PCWSTR, role: ERole) -> Result<()> {
        unsafe {
            let pc: IPolicyConfig = CoCreateInstance(&CLSID_POLICY_CONFIG, None, CLSCTX_ALL)?;
            pc.SetDefaultEndpoint(id, role).ok()
        }
    }

    pub fn set_all(id: PCWSTR, roles: &[ERole]) -> Result<()> {
        unsafe {
            let pc: IPolicyConfig = CoCreateInstance(&CLSID_POLICY_CONFIG, None, CLSCTX_ALL)?;
            for role in roles {
                pc.SetDefaultEndpoint(id, *role).ok()?;
            }
        }
        Ok(())
    }

    /// Undocumented; only `SetDefaultEndpoint` is called. The earlier slots
    /// keep the vtable layout and are never used.
    #[interface("f8679f50-850a-41cf-9c72-430f290290c8")]
    pub unsafe trait IPolicyConfig: IUnknown {
        fn GetMixFormat(&self) -> HRESULT;
        fn GetDeviceFormat(&self) -> HRESULT;
        fn ResetDeviceFormat(&self) -> HRESULT;
        fn SetDeviceFormat(&self) -> HRESULT;
        fn GetProcessingPeriod(&self) -> HRESULT;
        fn SetProcessingPeriod(&self) -> HRESULT;
        fn GetShareMode(&self) -> HRESULT;
        fn SetShareMode(&self) -> HRESULT;
        fn GetPropertyValue(&self) -> HRESULT;
        fn SetPropertyValue(&self) -> HRESULT;
        fn SetDefaultEndpoint(&self, id: PCWSTR, role: ERole) -> HRESULT;
    }
}

/// Windows 10's per-application endpoint store. Undocumented, and absent on
/// some builds; callers get `None` and the page says so.
mod app_policy {
    use windows::Win32::Media::Audio::{ERole, EDataFlow};
    use windows::Win32::System::Com::{CLSCTX_ALL, CoCreateInstance};
    use windows::core::{GUID, HRESULT, HSTRING, IUnknown, Result, interface};

    const CLSID_AUDIO_POLICY_CONFIG_FACTORY: GUID =
        GUID::from_u128(0x294935ce_f637_4e7c_a41b_ab255460b862);

    #[interface("c3b284d4-6d39-4359-b369-1e3ce9e938a7")]
    unsafe trait IAudioPolicyConfigFactory: IUnknown {
        fn SetPersistedDefaultAudioEndpoint(
            &self,
            process_id: u32,
            flow: EDataFlow,
            role: ERole,
            device_id: HSTRING,
        ) -> HRESULT;
        fn GetPersistedDefaultAudioEndpoint(
            &self,
            process_id: u32,
            flow: EDataFlow,
            role: ERole,
            device_id: *mut HSTRING,
        ) -> HRESULT;
        fn ClearAllPersistedApplicationDefaultEndpoints(&self) -> HRESULT;
    }

    fn factory() -> Result<IAudioPolicyConfigFactory> {
        unsafe { CoCreateInstance(&CLSID_AUDIO_POLICY_CONFIG_FACTORY, None, CLSCTX_ALL) }
    }

    pub fn supported() -> bool {
        factory().is_ok()
    }

    pub fn get(pid: u32, flow: super::Flow, role: super::Role) -> Option<String> {
        let factory = factory().ok()?;
        let mut id = HSTRING::new();
        let hr = unsafe { factory.GetPersistedDefaultAudioEndpoint(pid, flow.raw(), role.raw(), &mut id) };
        if hr.is_err() {
            return None;
        }
        let text = id.to_string_lossy();
        (!text.is_empty()).then_some(text)
    }

    pub fn set(pid: u32, flow: super::Flow, role: super::Role, id: &str) -> Result<()> {
        let factory = factory()?;
        let id = HSTRING::from(id);
        unsafe { factory.SetPersistedDefaultAudioEndpoint(pid, flow.raw(), role.raw(), id) }.ok()
    }

    pub fn clear(pid: u32, flow: super::Flow, role: super::Role) -> Result<()> {
        let factory = factory()?;
        let id = HSTRING::new();
        unsafe { factory.SetPersistedDefaultAudioEndpoint(pid, flow.raw(), role.raw(), id) }.ok()
    }
}

pub fn assign_app(pid: u32, flow: Flow, id: &str) -> Support<()> {
    guard(|| {
        for role in Role::ALL {
            app_policy::set(pid, flow, role, id)?;
        }
        Ok(())
    })
}

pub fn reset_app(pid: u32, flow: Flow) -> Support<()> {
    guard(|| {
        for role in Role::ALL {
            app_policy::clear(pid, flow, role)?;
        }
        Ok(())
    })
}

const MIC_CONSENT: &str = "Software\\Microsoft\\Windows\\CurrentVersion\\CapabilityAccessManager\\ConsentStore\\microphone";
const APP_PRIVACY_POLICY: &str = "Software\\Policies\\Microsoft\\Windows\\AppPrivacy";

/// 1 forces apps on, 2 forces them off, 0 leaves it to the user.
fn microphone_policy() -> Option<u32> {
    let path = HSTRING::from(APP_PRIVACY_POLICY);
    let mut value = 0u32;
    let mut len = size_of::<u32>() as u32;
    let r = unsafe {
        RegGetValueW(
            HKEY_LOCAL_MACHINE,
            PCWSTR(path.as_ptr()),
            w!("LetAppsAccessMicrophone"),
            RRF_RT_REG_DWORD,
            None,
            Some((&mut value as *mut u32).cast()),
            Some(&mut len),
        )
    };
    (r == ERROR_SUCCESS).then_some(value)
}

/// Reads Windows' microphone consent store. Desktop app paths use `#` in
/// place of `\`. Read-only; no administrator rights needed.
pub fn mic_privacy() -> MicPrivacy {
    let mut root = HKEY::default();
    let path = HSTRING::from(MIC_CONSENT);
    let opened = unsafe { RegOpenKeyExW(HKEY_CURRENT_USER, PCWSTR(path.as_ptr()), Some(0), KEY_READ, &mut root) };
    if opened != ERROR_SUCCESS {
        return MicPrivacy::default();
    }
    let consent = reg_string(root, None, w!("Value")).map(|v| v.eq_ignore_ascii_case("Allow"));
    let allowed = match microphone_policy() {
        Some(2) => Some(false),
        Some(1) => Some(true),
        _ => consent,
    };
    let mut apps = Vec::new();
    for child in subkeys(root) {
        if child == "NonPackaged" {
            let mut key = HKEY::default();
            let child_wide = HSTRING::from(&child);
            if unsafe { RegOpenKeyExW(root, PCWSTR(child_wide.as_ptr()), Some(0), KEY_READ, &mut key) }
                == ERROR_SUCCESS
            {
                for app in subkeys(key) {
                    let allow = reg_string(key, Some(&app), w!("Value"))
                        .is_some_and(|v| v.eq_ignore_ascii_case("Allow"));
                    let path = app.replace('#', "\\");
                    let name = path
                        .rsplit(['\\', '/'])
                        .next()
                        .filter(|s| !s.is_empty())
                        .unwrap_or(&app)
                        .to_string();
                    apps.push(MicAppAccess { name, path, allowed: allow });
                }
                let _ = unsafe { RegCloseKey(key) };
            }
        } else {
            let allow = reg_string(root, Some(&child), w!("Value"))
                .is_some_and(|v| v.eq_ignore_ascii_case("Allow"));
            apps.push(MicAppAccess { name: child.clone(), path: child, allowed: allow });
        }
    }
    let _ = unsafe { RegCloseKey(root) };
    apps.sort_by(|a, b| a.name.to_ascii_lowercase().cmp(&b.name.to_ascii_lowercase()));
    MicPrivacy { supported: true, allowed, apps }
}

fn reg_string(key: HKEY, subkey: Option<&str>, value: PCWSTR) -> Option<String> {
    let sub = subkey.map(HSTRING::from);
    let sub = sub.as_ref().map_or(PCWSTR::null(), |s| PCWSTR(s.as_ptr()));
    let mut buf = [0u16; 512];
    let mut len = (buf.len() * 2) as u32;
    let r = unsafe {
        RegGetValueW(
            key,
            sub,
            value,
            RRF_RT_REG_SZ,
            None,
            Some(buf.as_mut_ptr().cast()),
            Some(&mut len),
        )
    };
    if r != ERROR_SUCCESS {
        return None;
    }
    let chars = (len as usize / 2).saturating_sub(1);
    Some(String::from_utf16_lossy(&buf[..chars.min(buf.len())]))
}

fn subkeys(key: HKEY) -> Vec<String> {
    let mut out = Vec::new();
    let mut index = 0;
    loop {
        let mut buf = [0u16; 256];
        let mut len = buf.len() as u32;
        let r = unsafe {
            RegEnumKeyExW(
                key,
                index,
                Some(PWSTR(buf.as_mut_ptr())),
                &mut len,
                None,
                None,
                None,
                None,
            )
        };
        if r == ERROR_NO_MORE_ITEMS {
            break;
        }
        if r != ERROR_SUCCESS {
            break;
        }
        out.push(String::from_utf16_lossy(&buf[..len as usize]));
        index += 1;
    }
    out
}

/// Peak of the default microphone over `duration`, for the meter.
pub fn mic_level(audio: &Audio) -> Option<f32> {
    let device = unsafe { audio.enumerator().GetDefaultAudioEndpoint(eCapture, eConsole) }.ok()?;
    let meter: IAudioMeterInformation = unsafe { device.Activate(CLSCTX_ALL, None) }.ok()?;
    unsafe { meter.GetPeakValue() }.ok().map(|v| v.clamp(0.0, 1.0))
}

/// Captures the default microphone for a few seconds and returns its peak.
/// This proves the device really delivers samples, not just that it exists.
pub fn mic_test(duration: Duration) -> Result<f32, String> {
    let audio = Audio::new().map_err(|e| e.message().to_string())?;
    let device = unsafe { audio.enumerator().GetDefaultAudioEndpoint(eCapture, eConsole) }
        .map_err(|_| i18n::text(key::AUDIO_ERR_NO_MIC).to_string())?;
    let client: IAudioClient = unsafe { device.Activate(CLSCTX_ALL, None) }
        .map_err(|e| e.message().to_string())?;
    unsafe { capture_peak(&client, duration) }
}

struct MixFormat(*mut WAVEFORMATEX);

impl Drop for MixFormat {
    fn drop(&mut self) {
        unsafe { CoTaskMemFree(Some(self.0.cast())) };
    }
}

unsafe fn capture_peak(client: &IAudioClient, duration: Duration) -> Result<f32, String> {
    let format = MixFormat(unsafe { client.GetMixFormat() }.map_err(|e| e.message().to_string())?);
    let info = SampleFormat::from_format(format.0)
        .ok_or_else(|| i18n::text(key::AUDIO_ERR_FORMAT).to_string())?;
    unsafe { client.Initialize(AUDCLNT_SHAREMODE_SHARED, 0, 0, 0, format.0, None) }
        .map_err(|e| e.message().to_string())?;
    let capture: IAudioCaptureClient =
        unsafe { client.GetService() }.map_err(|e| e.message().to_string())?;
    unsafe { client.Start() }.map_err(|e| e.message().to_string())?;
    let end = Instant::now() + duration;
    let mut peak = 0.0f32;
    while Instant::now() < end {
        let mut packet = unsafe { capture.GetNextPacketSize() }.unwrap_or(0);
        while packet > 0 {
            let mut data = std::ptr::null_mut();
            let mut frames = 0u32;
            let mut flags = 0u32;
            if unsafe { capture.GetBuffer(&mut data, &mut frames, &mut flags, None, None) }.is_err() {
                break;
            }
            if flags & AUDCLNT_BUFFERFLAGS_SILENT.0 as u32 == 0 && !data.is_null() {
                peak = peak.max(info.peak(data, frames));
            }
            let _ = unsafe { capture.ReleaseBuffer(frames) };
            packet = unsafe { capture.GetNextPacketSize() }.unwrap_or(0);
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    let _ = unsafe { client.Stop() };
    Ok(peak)
}

/// Plays a short 440 Hz tone on the default speakers.
pub fn speaker_test() -> Result<(), String> {
    let audio = Audio::new().map_err(|e| e.message().to_string())?;
    let device = unsafe { audio.enumerator().GetDefaultAudioEndpoint(eRender, eConsole) }
        .map_err(|_| i18n::text(key::AUDIO_ERR_NO_SPEAKERS).to_string())?;
    let volume: IAudioEndpointVolume = unsafe { device.Activate(CLSCTX_ALL, None) }
        .map_err(|e| e.message().to_string())?;
    if unsafe { volume.GetMute() }.map(|m| m.as_bool()).unwrap_or(false) {
        return Err(i18n::text(key::AUDIO_ERR_MUTED).to_string());
    }
    let client: IAudioClient = unsafe { device.Activate(CLSCTX_ALL, None) }
        .map_err(|e| e.message().to_string())?;
    unsafe { play_tone(&client) }
}

unsafe fn play_tone(client: &IAudioClient) -> Result<(), String> {
    let format = MixFormat(unsafe { client.GetMixFormat() }.map_err(|e| e.message().to_string())?);
    let info = SampleFormat::from_format(format.0)
        .ok_or_else(|| i18n::text(key::AUDIO_ERR_FORMAT).to_string())?;
    let sample_rate = unsafe { (*format.0).nSamplesPerSec };
    unsafe { client.Initialize(AUDCLNT_SHAREMODE_SHARED, 0, 0, 0, format.0, None) }
        .map_err(|e| e.message().to_string())?;
    let buffer_frames = unsafe { client.GetBufferSize() }.map_err(|e| e.message().to_string())?;
    if buffer_frames == 0 {
        return Err(i18n::text(key::AUDIO_ERR_FORMAT).to_string());
    }
    let render: IAudioRenderClient =
        unsafe { client.GetService() }.map_err(|e| e.message().to_string())?;
    unsafe { client.Start() }.map_err(|e| e.message().to_string())?;
    let total = sample_rate / 10 * 8;
    let mut written = 0u32;
    while written < total {
        let padding = unsafe { client.GetCurrentPadding() }.map_err(|e| e.message().to_string())?;
        let available = buffer_frames.saturating_sub(padding);
        if available == 0 {
            std::thread::sleep(Duration::from_millis(2));
            continue;
        }
        let frames = available.min(total - written);
        let data = unsafe { render.GetBuffer(frames) }.map_err(|e| e.message().to_string())?;
        info.tone(data, frames, written, total, sample_rate);
        unsafe { render.ReleaseBuffer(frames, 0) }.map_err(|e| e.message().to_string())?;
        written += frames;
    }
    std::thread::sleep(Duration::from_millis(120));
    let _ = unsafe { client.Stop() };
    Ok(())
}

#[derive(Clone, Copy)]
struct SampleFormat {
    kind: SampleKind,
    channels: usize,
    block_align: usize,
}

#[derive(Clone, Copy)]
enum SampleKind {
    F32,
    I16,
    I24,
    I32,
}

const KSDATAFORMAT_SUBTYPE_PCM_GUID: GUID = GUID::from_u128(0x00000001_0000_0010_8000_00aa00389b71);
const KSDATAFORMAT_SUBTYPE_IEEE_FLOAT_GUID: GUID =
    GUID::from_u128(0x00000003_0000_0010_8000_00aa00389b71);
const WAVE_FORMAT_PCM_TAG: u32 = 1;
const WAVE_FORMAT_IEEE_FLOAT_TAG: u32 = 3;
const WAVE_FORMAT_EXTENSIBLE_TAG: u32 = 0xFFFE;

impl SampleFormat {
    fn from_format(format: *const WAVEFORMATEX) -> Option<SampleFormat> {
        if format.is_null() {
            return None;
        }
        let (tag, channels, bits, block_align, cb) = unsafe {
            let f = &*format;
            (f.wFormatTag as u32, f.nChannels as usize, f.wBitsPerSample, f.nBlockAlign as usize, f.cbSize)
        };
        let mut tag = tag;
        if tag == WAVE_FORMAT_EXTENSIBLE_TAG && cb >= 22 {
            let ext = unsafe { &*(format as *const WAVEFORMATEXTENSIBLE) };
            let sub = ext.SubFormat;
            tag = if sub == KSDATAFORMAT_SUBTYPE_PCM_GUID {
                WAVE_FORMAT_PCM_TAG
            } else if sub == KSDATAFORMAT_SUBTYPE_IEEE_FLOAT_GUID {
                WAVE_FORMAT_IEEE_FLOAT_TAG
            } else {
                return None;
            };
        }
        let kind = match (tag, bits) {
            (WAVE_FORMAT_IEEE_FLOAT_TAG, 32) => SampleKind::F32,
            (WAVE_FORMAT_PCM_TAG, 16) => SampleKind::I16,
            (WAVE_FORMAT_PCM_TAG, 24) => SampleKind::I24,
            (WAVE_FORMAT_PCM_TAG, 32) => SampleKind::I32,
            _ => return None,
        };
        (channels > 0 && block_align > 0).then_some(SampleFormat { kind, channels, block_align })
    }

    fn peak(&self, data: *mut u8, frames: u32) -> f32 {
        let samples = frames as usize * self.channels;
        let mut peak = 0.0f32;
        unsafe {
            match self.kind {
                SampleKind::F32 => {
                    let values = std::slice::from_raw_parts(data.cast::<f32>(), samples);
                    for v in values {
                        peak = peak.max(v.abs());
                    }
                }
                SampleKind::I16 => {
                    let values = std::slice::from_raw_parts(data.cast::<i16>(), samples);
                    for v in values {
                        peak = peak.max((*v as f32).abs() / 32768.0);
                    }
                }
                SampleKind::I24 => {
                    for i in 0..samples {
                        let b = data.add(i * 3);
                        let v = ((*b as i32) | ((*b.add(1) as i32) << 8) | ((*b.add(2) as i32) << 16) << 8) >> 8;
                        peak = peak.max((v as f32).abs() / 8_388_608.0);
                    }
                }
                SampleKind::I32 => {
                    let values = std::slice::from_raw_parts(data.cast::<i32>(), samples);
                    for v in values {
                        peak = peak.max((*v as f32).abs() / 2_147_483_648.0);
                    }
                }
            }
        }
        peak.min(1.0)
    }

    fn tone(
        &self,
        data: *mut u8,
        frames: u32,
        first_frame: u32,
        total_frames: u32,
        sample_rate: u32,
    ) {
        let channels = self.channels;
        let fade = (sample_rate / 100).max(1);
        for frame in 0..frames as usize {
            let at = first_frame + frame as u32;
            let phase = std::f32::consts::TAU * 440.0 * at as f32 / sample_rate as f32;
            let mut amplitude = 0.15 * phase.sin();
            let edge = at.min(total_frames.saturating_sub(at));
            if edge < fade {
                amplitude *= edge as f32 / fade as f32;
            }
            for channel in 0..channels {
                let index = frame * channels + channel;
                unsafe { self.write_sample(data, index, amplitude) };
            }
        }
    }

    unsafe fn write_sample(&self, data: *mut u8, index: usize, value: f32) {
        unsafe {
            match self.kind {
                SampleKind::F32 => data.cast::<f32>().add(index).write(value),
                SampleKind::I16 => data.cast::<i16>().add(index).write((value * 32767.0) as i16),
                SampleKind::I24 => {
                    let v = (value * 8_388_607.0) as i32;
                    let b = data.add(index * 3);
                    b.write(v as u8);
                    b.add(1).write((v >> 8) as u8);
                    b.add(2).write((v >> 16) as u8);
                }
                SampleKind::I32 => data.cast::<i32>().add(index).write((value * 2_147_483_647.0) as i32),
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn endpoint(id: &str, name: &str, flow: Flow, state: EndpointState, muted: Option<bool>) -> Endpoint {
        Endpoint { id: id.into(), name: name.into(), flow, state, muted, defaults: Vec::new() }
    }

    fn defaults() -> DefaultDevices {
        let r = |id: &str, name: &str| Some(EndpointRef { id: id.into(), name: name.into() });
        DefaultDevices {
            render: RoleDefaults {
                console: r("speakers", "Speakers"),
                multimedia: r("speakers", "Speakers"),
                communications: r("speakers", "Speakers"),
            },
            capture: RoleDefaults {
                console: r("mic", "Microphone"),
                multimedia: r("mic", "Microphone"),
                communications: r("mic", "Microphone"),
            },
        }
    }

    #[test]
    fn roles_map_to_windows_and_back() {
        for (role, raw) in [
            (Role::Console, eConsole),
            (Role::Multimedia, eMultimedia),
            (Role::Communications, eCommunications),
        ] {
            assert_eq!(role.raw(), raw);
            assert_eq!(Role::from_raw(raw), Some(role));
        }
        assert_eq!(Role::from_raw(ERole(99)), None);
    }

    #[test]
    fn flows_map_to_windows_and_back() {
        assert_eq!(Flow::Render.raw(), eRender);
        assert_eq!(Flow::Capture.raw(), eCapture);
        assert_eq!(Flow::from_raw(eRender), Some(Flow::Render));
        assert_eq!(Flow::from_raw(eCapture), Some(Flow::Capture));
        assert_eq!(Flow::from_raw(EDataFlow(99)), None);
    }

    #[test]
    fn endpoint_states_are_read_from_windows_flags() {
        assert_eq!(EndpointState::from_raw(DEVICE_STATE_ACTIVE), EndpointState::Active);
        assert_eq!(EndpointState::from_raw(DEVICE_STATE_DISABLED), EndpointState::Disabled);
        assert_eq!(EndpointState::from_raw(DEVICE_STATE_UNPLUGGED), EndpointState::Unplugged);
        assert_eq!(EndpointState::from_raw(DEVICE_STATE_NOTPRESENT), EndpointState::NotPresent);
        assert_eq!(EndpointState::from_raw(DEVICE_STATE(0)), EndpointState::Unknown);
        assert!(EndpointState::Active.usable());
        assert!(!EndpointState::Disabled.usable());
    }

    #[test]
    fn communication_apps_are_recognised_by_executable_name() {
        for name in ["Teams.exe", "ms-teams.exe", "Zoom.exe", "Discord.exe", "slack.exe"] {
            assert!(is_communication_app(name), "{name}");
        }
        for name in ["chrome.exe", "spotify.exe", "explorer.exe"] {
            assert!(!is_communication_app(name), "{name}");
        }
    }

    #[test]
    fn the_same_device_for_every_role_gives_no_warning() {
        let mut endpoints = vec![
            endpoint("speakers", "Speakers", Flow::Render, EndpointState::Active, Some(false)),
            endpoint("mic", "Microphone", Flow::Capture, EndpointState::Active, Some(false)),
        ];
        mark_defaults(&mut endpoints, &defaults());
        let warnings = warning_rules(&defaults(), &endpoints, &[]);
        assert_eq!(warnings, Vec::new());
    }

    #[test]
    fn a_different_communications_device_is_reported() {
        let mut d = defaults();
        d.render.communications = Some(EndpointRef { id: "headset".into(), name: "Headset".into() });
        let mut endpoints = vec![
            endpoint("speakers", "Speakers", Flow::Render, EndpointState::Active, Some(false)),
            endpoint("headset", "Headset", Flow::Render, EndpointState::Active, Some(false)),
            endpoint("mic", "Microphone", Flow::Capture, EndpointState::Active, Some(false)),
        ];
        mark_defaults(&mut endpoints, &d);
        let warnings = warning_rules(&d, &endpoints, &[]);
        assert!(warnings.contains(&AudioWarning::CommunicationDefaultDiffers { flow: Flow::Render }));
        // Capture is untouched.
        assert!(!warnings.contains(&AudioWarning::CommunicationDefaultDiffers { flow: Flow::Capture }));
    }

    #[test]
    fn teams_on_another_device_than_the_communications_default_is_reported() {
        let d = defaults();
        let mut endpoints = vec![
            endpoint("speakers", "Speakers", Flow::Render, EndpointState::Active, Some(false)),
            endpoint("headset", "Headset", Flow::Render, EndpointState::Active, Some(false)),
            endpoint("mic", "Microphone", Flow::Capture, EndpointState::Active, Some(false)),
        ];
        mark_defaults(&mut endpoints, &d);
        let session = AppSession {
            pid: 42,
            name: "ms-teams.exe".into(),
            flow: Flow::Render,
            endpoint_id: "headset".into(),
            assigned_id: Some("headset".into()),
            state: SessionState::Active,
        };
        let warnings = warning_rules(&d, &endpoints, &[session]);
        assert!(warnings.contains(&AudioWarning::CommunicationAppElsewhere {
            app: "ms-teams.exe".into(),
            flow: Flow::Render,
            actual: "Headset".into(),
            expected: "Speakers".into(),
        }));
    }

    #[test]
    fn an_ordinary_music_app_on_another_device_is_not_a_communications_warning() {
        let mut d = defaults();
        d.render.communications = Some(EndpointRef { id: "headset".into(), name: "Headset".into() });
        let mut endpoints = vec![
            endpoint("speakers", "Speakers", Flow::Render, EndpointState::Active, Some(false)),
            endpoint("headset", "Headset", Flow::Render, EndpointState::Active, Some(false)),
            endpoint("mic", "Microphone", Flow::Capture, EndpointState::Active, Some(false)),
        ];
        mark_defaults(&mut endpoints, &d);
        let session = AppSession {
            pid: 7,
            name: "spotify.exe".into(),
            flow: Flow::Render,
            endpoint_id: "speakers".into(),
            assigned_id: Some("speakers".into()),
            state: SessionState::Active,
        };
        let warnings = warning_rules(&d, &endpoints, &[session]);
        assert!(!warnings.iter().any(|w| matches!(w, AudioWarning::CommunicationAppElsewhere { .. })));
    }

    #[test]
    fn a_direction_with_only_a_disabled_device_does_not_also_miss_defaults() {
        let mut d = defaults();
        d.capture.console = None;
        d.capture.multimedia = None;
        d.capture.communications = None;
        let endpoints = vec![endpoint("mic", "Microphone", Flow::Capture, EndpointState::Disabled, None)];
        let warnings = warning_rules(&d, &endpoints, &[]);
        assert!(!warnings.iter().any(|w| matches!(w, AudioWarning::NoDefault { flow: Flow::Capture, .. })));
        assert!(warnings.contains(&AudioWarning::Disabled { flow: Flow::Capture, name: "Microphone".into() }));
    }

    #[test]
    fn muted_and_disabled_devices_are_reported() {
        let mut endpoints = vec![
            endpoint("speakers", "Speakers", Flow::Render, EndpointState::Active, Some(true)),
            endpoint("usb", "USB speakers", Flow::Render, EndpointState::Active, Some(true)),
            endpoint("old", "Old headset", Flow::Render, EndpointState::Unplugged, None),
            endpoint("mic", "Microphone", Flow::Capture, EndpointState::Active, Some(false)),
        ];
        mark_defaults(&mut endpoints, &defaults());
        let warnings = warning_rules(&defaults(), &endpoints, &[]);
        assert!(warnings.contains(&AudioWarning::Muted { flow: Flow::Render, name: "Speakers".into() }));
        assert!(warnings.contains(&AudioWarning::Muted { flow: Flow::Render, name: "USB speakers".into() }));
        assert!(warnings.contains(&AudioWarning::Disabled { flow: Flow::Render, name: "Old headset".into() }));
        assert!(!warnings.iter().any(|w| matches!(w, AudioWarning::Muted { flow: Flow::Capture, .. })));
    }

    #[test]
    fn a_missing_default_is_reported_only_when_there_are_devices() {
        let mut d = defaults();
        d.capture.console = None;
        let endpoints = vec![endpoint("mic", "Microphone", Flow::Capture, EndpointState::Active, Some(false))];
        let warnings = warning_rules(&d, &endpoints, &[]);
        assert!(warnings.contains(&AudioWarning::NoDefault { flow: Flow::Capture, role: Role::Console }));
        let no_mics: Vec<Endpoint> = Vec::new();
        let warnings = warning_rules(&d, &no_mics, &[]);
        assert!(!warnings.iter().any(|w| matches!(w, AudioWarning::NoDefault { flow: Flow::Capture, .. })));
    }

    #[test]
    fn defaults_are_marked_on_their_endpoints() {
        let mut endpoints = vec![
            endpoint("speakers", "Speakers", Flow::Render, EndpointState::Active, Some(false)),
            endpoint("headset", "Headset", Flow::Render, EndpointState::Active, Some(false)),
        ];
        let mut d = defaults();
        d.render.communications = Some(EndpointRef { id: "headset".into(), name: "Headset".into() });
        mark_defaults(&mut endpoints, &d);
        assert_eq!(endpoints[0].defaults, [Role::Console, Role::Multimedia]);
        assert_eq!(endpoints[1].defaults, [Role::Communications]);
    }
    #[test]
    fn endpoints_are_sorted_usable_first_then_disabled_then_not_present_by_name() {
        let mut endpoints = vec![
            endpoint("old-b", "Old B", Flow::Render, EndpointState::NotPresent, None),
            endpoint("unplugged", "Unplugged", Flow::Render, EndpointState::Unplugged, None),
            endpoint("zeta", "Zeta", Flow::Render, EndpointState::Active, Some(false)),
            endpoint("old-a", "Old A", Flow::Render, EndpointState::NotPresent, None),
            endpoint("disabled", "Disabled", Flow::Render, EndpointState::Disabled, None),
            endpoint("alpha", "Alpha", Flow::Render, EndpointState::Active, Some(false)),
        ];
        sort_endpoints(&mut endpoints);
        let ids: Vec<&str> = endpoints.iter().map(|e| e.id.as_str()).collect();
        assert_eq!(ids, ["alpha", "zeta", "disabled", "unplugged", "old-a", "old-b"]);
    }

    #[test]
    fn sorting_is_stable_for_endpoints_with_the_same_state_and_name() {
        let mut endpoints = vec![
            endpoint("first", "Same", Flow::Render, EndpointState::NotPresent, None),
            endpoint("second", "Same", Flow::Render, EndpointState::NotPresent, None),
        ];
        sort_endpoints(&mut endpoints);
        let ids: Vec<&str> = endpoints.iter().map(|e| e.id.as_str()).collect();
        assert_eq!(ids, ["first", "second"]);
    }

    #[test]
    fn not_present_endpoints_are_grouped_apart_for_the_device_lists() {
        let audio = AudioDetails {
            endpoints: vec![
                endpoint("speakers", "Speakers", Flow::Render, EndpointState::Active, Some(false)),
                endpoint("old", "Old headset", Flow::Render, EndpointState::NotPresent, None),
            ],
            ..AudioDetails::default()
        };
        let present: Vec<&str> = audio.present(Flow::Render).map(|e| e.id.as_str()).collect();
        let missing: Vec<&str> = audio.not_present(Flow::Render).map(|e| e.id.as_str()).collect();
        assert_eq!(present, ["speakers"]);
        assert_eq!(missing, ["old"]);
    }

    #[test]
    fn sorting_keeps_default_marks_on_their_endpoints() {
        let mut endpoints = vec![
            endpoint("headset", "Headset", Flow::Render, EndpointState::Active, Some(false)),
            endpoint("speakers", "Speakers", Flow::Render, EndpointState::Active, Some(false)),
        ];
        let mut d = defaults();
        d.render.communications = Some(EndpointRef { id: "headset".into(), name: "Headset".into() });
        mark_defaults(&mut endpoints, &d);
        sort_endpoints(&mut endpoints);
        let headset = endpoints.iter().find(|e| e.id == "headset").unwrap();
        assert_eq!(headset.defaults, [Role::Communications]);
    }
}