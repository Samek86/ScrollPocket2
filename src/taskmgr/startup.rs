//! Startup apps: the Run keys and the user's Startup folder. Reading is
//! cheap and happens when the task manager opens; enable/disable uses the
//! same StartupApproved values as Task Manager (per-user entries only).

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use windows::Win32::System::Registry::{
    HKEY, HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE, KEY_READ, KEY_SET_VALUE, REG_BINARY, REG_EXPAND_SZ, REG_SZ,
    REG_VALUE_TYPE, RegCloseKey, RegEnumValueW, RegOpenKeyExW, RegSetValueExW,
};
use windows::core::{PCWSTR, PWSTR, w};

const RUN: PCWSTR = w!("Software\\Microsoft\\Windows\\CurrentVersion\\Run");
const RUN_WOW: PCWSTR = w!("Software\\WOW6432Node\\Microsoft\\Windows\\CurrentVersion\\Run");
const APPROVED_RUN: PCWSTR = w!("Software\\Microsoft\\Windows\\CurrentVersion\\Explorer\\StartupApproved\\Run");
const APPROVED_FOLDER: PCWSTR =
    w!("Software\\Microsoft\\Windows\\CurrentVersion\\Explorer\\StartupApproved\\StartupFolder");

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StartupKind {
    RunUser,
    RunMachine,
    Folder,
}

#[derive(Clone, Debug, PartialEq)]
pub struct StartupEntry {
    pub name: String,
    pub command: String,
    pub kind: StartupKind,
    pub enabled: bool,
    /// The exe for a Run entry, or the shortcut/file in the Startup folder.
    pub path: Option<String>,
    /// Value name (Run) or file name (Startup folder) StartupApproved uses.
    target: String,
}

impl StartupEntry {
    /// Machine-wide Run entries need administrator rights to change.
    pub fn can_toggle(&self) -> bool {
        self.kind != StartupKind::RunMachine
    }
}

struct RawValue {
    name: String,
    kind: REG_VALUE_TYPE,
    data: Vec<u8>,
}

fn enum_values(root: HKEY, subkey: PCWSTR) -> Vec<RawValue> {
    let mut key = HKEY::default();
    if unsafe { RegOpenKeyExW(root, subkey, None, KEY_READ, &mut key) }.is_err() {
        return Vec::new();
    }
    let mut out = Vec::new();
    let mut index = 0u32;
    loop {
        let mut name = [0u16; 512];
        let mut name_len = name.len() as u32;
        let mut kind = 0u32;
        let mut data = vec![0u8; 4096];
        let mut data_len = data.len() as u32;
        let r = unsafe {
            RegEnumValueW(
                key,
                index,
                Some(PWSTR(name.as_mut_ptr())),
                &mut name_len,
                None,
                Some(&mut kind),
                Some(data.as_mut_ptr()),
                Some(&mut data_len),
            )
        };
        if r.is_err() {
            break;
        }
        data.truncate(data_len as usize);
        out.push(RawValue {
            name: String::from_utf16_lossy(&name[..name_len as usize]),
            kind: REG_VALUE_TYPE(kind),
            data,
        });
        index += 1;
    }
    unsafe {
        let _ = RegCloseKey(key);
    }
    out
}

fn utf16z(data: &[u8]) -> String {
    let units: Vec<u16> = data
        .chunks_exact(2)
        .map(|c| u16::from_le_bytes([c[0], c[1]]))
        .take_while(|&u| u != 0)
        .collect();
    String::from_utf16_lossy(&units)
}

/// Task Manager's StartupApproved value: missing or 2 means on, 3 means off.
fn approved_enabled(data: &[u8]) -> bool {
    data.first().is_none_or(|&b| b != 3)
}

fn approved_values(root: HKEY, subkey: PCWSTR) -> HashMap<String, bool> {
    enum_values(root, subkey)
        .into_iter()
        .map(|v| (v.name, approved_enabled(&v.data)))
        .collect()
}

/// The exe a Run command starts: quoted path, or up to a `.exe`.
pub fn command_exe(command: &str) -> Option<String> {
    let s = command.trim();
    if let Some(rest) = s.strip_prefix('"') {
        let end = rest.find('"')?;
        return Some(rest[..end].to_string());
    }
    let lower = s.to_lowercase();
    if let Some(i) = lower.find(".exe") {
        return Some(s[..i + 4].to_string());
    }
    let first = s.split_whitespace().next()?;
    (!first.is_empty()).then(|| first.to_string())
}

/// 12 bytes: 2 = enabled, 3 = disabled, as Task Manager writes.
fn approved_bytes(enabled: bool) -> [u8; 12] {
    let mut data = [0u8; 12];
    data[0] = if enabled { 2 } else { 3 };
    data
}

fn startup_dir() -> Option<PathBuf> {
    let appdata = std::env::var_os("APPDATA")?;
    Some(Path::new(&appdata).join("Microsoft\\Windows\\Start Menu\\Programs\\Startup"))
}

fn run_entries(root: HKEY, subkey: PCWSTR, kind: StartupKind, out: &mut Vec<StartupEntry>) {
    let approved = approved_values(root, APPROVED_RUN);
    for v in enum_values(root, subkey) {
        if v.kind != REG_SZ && v.kind != REG_EXPAND_SZ {
            continue;
        }
        let command = utf16z(&v.data);
        if command.trim().is_empty() {
            continue;
        }
        let enabled = approved.get(&v.name).copied().unwrap_or(true);
        out.push(StartupEntry {
            name: v.name.clone(),
            path: command_exe(&command),
            command,
            kind,
            enabled,
            target: v.name,
        });
    }
}

/// Every startup app we can see, sorted by name.
pub fn list() -> Vec<StartupEntry> {
    let mut out = Vec::new();
    run_entries(HKEY_CURRENT_USER, RUN, StartupKind::RunUser, &mut out);
    run_entries(HKEY_LOCAL_MACHINE, RUN, StartupKind::RunMachine, &mut out);
    run_entries(HKEY_LOCAL_MACHINE, RUN_WOW, StartupKind::RunMachine, &mut out);
    if let Some(dir) = startup_dir() {
        let approved = approved_values(HKEY_CURRENT_USER, APPROVED_FOLDER);
        if let Ok(entries) = std::fs::read_dir(&dir) {
            for entry in entries.flatten() {
                let path = entry.path();
                if !path.is_file() {
                    continue;
                }
                let Some(file_name) = path.file_name().and_then(|n| n.to_str()).map(str::to_string) else {
                    continue;
                };
                let name = path
                    .file_stem()
                    .and_then(|n| n.to_str())
                    .unwrap_or(&file_name)
                    .to_string();
                let enabled = approved.get(&file_name).copied().unwrap_or(true);
                out.push(StartupEntry {
                    name,
                    command: path.to_string_lossy().into_owned(),
                    kind: StartupKind::Folder,
                    enabled,
                    path: Some(path.to_string_lossy().into_owned()),
                    target: file_name,
                });
            }
        }
    }
    out.sort_by_cached_key(|e| e.name.to_lowercase());
    out
}

/// Writes the StartupApproved value. Returns whether it was written.
pub fn set_enabled(entry: &StartupEntry, enabled: bool) -> bool {
    let (root, subkey) = match entry.kind {
        StartupKind::RunUser => (HKEY_CURRENT_USER, APPROVED_RUN),
        StartupKind::RunMachine => (HKEY_LOCAL_MACHINE, APPROVED_RUN),
        StartupKind::Folder => (HKEY_CURRENT_USER, APPROVED_FOLDER),
    };
    let mut key = HKEY::default();
    if unsafe { RegOpenKeyExW(root, subkey, None, KEY_SET_VALUE, &mut key) }.is_err() {
        return false;
    }
    let name: Vec<u16> = entry.target.encode_utf16().chain([0]).collect();
    let data = approved_bytes(enabled);
    let r = unsafe { RegSetValueExW(key, PCWSTR(name.as_ptr()), None, REG_BINARY, Some(&data)) };
    unsafe {
        let _ = RegCloseKey(key);
    }
    r.is_ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_run_command_gives_its_exe() {
        assert_eq!(command_exe(r#""C:\Program Files\App\app.exe" --silent"#).as_deref(), Some(r"C:\Program Files\App\app.exe"));
        assert_eq!(command_exe(r"C:\Tools\app.exe -x").as_deref(), Some(r"C:\Tools\app.exe"));
        assert_eq!(command_exe("  "), None);
    }

    #[test]
    fn startup_approved_values_mean_on_unless_three() {
        assert!(approved_enabled(&[]));
        assert!(approved_enabled(&approved_bytes(true)));
        assert!(!approved_enabled(&approved_bytes(false)));
        assert_eq!(approved_bytes(false)[0], 3);
        assert_eq!(approved_bytes(true).len(), 12);
    }

    #[test]
    fn utf16_values_end_at_the_first_zero() {
        let data: Vec<u8> = "Hi".encode_utf16().chain([0, 65]).flat_map(u16::to_le_bytes).collect();
        assert_eq!(utf16z(&data), "Hi");
    }
}