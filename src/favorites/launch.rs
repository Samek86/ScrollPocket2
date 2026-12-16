//! What opening a favourite means, as pure values, and the Win32 part.
//!
//! `checked_plan` is pure so the launch behaviour can be tested without
//! starting anything. `plan` turns a rejection into `Nothing` for existing
//! callers. `execute` performs a plan and checks the same rules again.
//! Remote desktop stores the credential with `CredWriteW` — never on a
//! command line — starts mstsc, and deletes it after the stored wait. `quit`
//! deletes anything the wait has not removed yet.

use std::fmt;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::{Mutex, MutexGuard};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use windows::Win32::Foundation::HWND;
use windows::Win32::Security::Credentials::{
    CRED_PERSIST_LOCAL_MACHINE, CRED_TYPE_GENERIC, CREDENTIALW, CredDeleteW, CredWriteW,
};
use windows::Win32::System::Registry::{
    HKEY, HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE, RRF_RT_REG_EXPAND_SZ, RRF_RT_REG_SZ, RegGetValueW,
};
use windows::Win32::UI::Shell::ShellExecuteW;
use windows::Win32::UI::WindowsAndMessaging::{
    MB_ICONWARNING, MB_OK, MB_SETFOREGROUND, MessageBoxW, SW_SHOWNORMAL,
};
use windows::core::{HSTRING, PCWSTR, PWSTR, w};

use super::{DoubleClickKind, Favorite, Kind, normalize_url};
use crate::i18n::{self, key};
use crate::log;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ShellLaunch {
    pub target: String,
    pub args: String,
    /// Excel read-only (`excel.exe /r`). Arguments from the favourite are not
    /// forwarded. A read-only open of anything that is not Excel is a `Copy`.
    pub read_only: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CopyLaunch {
    pub source: String,
    pub args: String,
}

#[derive(Clone, PartialEq, Eq)]
pub struct RdpLaunch {
    pub server: String,
    pub user: String,
    /// Kept only in memory. `Debug` prints it masked, and it is never placed
    /// on a command line.
    pub password: String,
    pub width: i32,
    pub height: i32,
    pub multimon: bool,
    pub credential_delete_wait_seconds: i32,
}

impl RdpLaunch {
    pub fn password(&self) -> &str {
        &self.password
    }

    pub fn has_credential(&self) -> bool {
        !self.user.trim().is_empty() && !self.password.is_empty()
    }

    /// `TERMSRV/<server>`, the generic-credential target cmdkey used to pass.
    pub fn credential_target(&self) -> String {
        format!("TERMSRV/{}", self.server)
    }

    pub fn wait_seconds(&self) -> u64 {
        if self.credential_delete_wait_seconds <= 0 {
            10
        } else {
            self.credential_delete_wait_seconds as u64
        }
    }

    /// `mstsc /v:server`, with the stored screen settings. The password is
    /// not one of these arguments.
    pub fn mstsc_args(&self) -> Vec<String> {
        let mut args = vec![format!("/v:{}", self.server)];
        if self.multimon {
            args.push("/multimon".to_string());
        } else if self.width > 0 && self.height > 0 {
            args.push(format!("/w:{}", self.width));
            args.push(format!("/h:{}", self.height));
        }
        args
    }
}

impl fmt::Debug for RdpLaunch {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("RdpLaunch")
            .field("server", &self.server)
            .field("user", &self.user)
            .field(
                "password",
                &if self.password.is_empty() { "" } else { "***" },
            )
            .field("width", &self.width)
            .field("height", &self.height)
            .field("multimon", &self.multimon)
            .field(
                "credential_delete_wait_seconds",
                &self.credential_delete_wait_seconds,
            )
            .finish()
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum LaunchPlan {
    Nothing,
    Shell(ShellLaunch),
    Copy(CopyLaunch),
    Browser { url: String },
    Rdp(RdpLaunch),
}

/// Why a favourite must not be opened.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LaunchRejection {
    /// Not `http` or `https`, including a scheme hiding in a non-URL path.
    UrlScheme,
    /// A control character in a path, argument, or remote-desktop server/user.
    ControlChars,
}

impl LaunchRejection {
    pub fn message_key(self) -> &'static str {
        match self {
            LaunchRejection::UrlScheme => key::FAV_REJECT_SCHEME,
            LaunchRejection::ControlChars => key::FAV_REJECT_CONTROL,
        }
    }
}

/// `excel.exe /r <path>`. The favourite's own arguments are not included.
pub fn excel_read_only_args(path: &str) -> Vec<String> {
    vec!["/r".to_string(), path.to_string()]
}

/// Decides what a click on `favorite` does. Pure: no process, no disk.
/// A rejection becomes `Nothing`, so older callers keep compiling.
pub fn plan(favorite: &Favorite) -> LaunchPlan {
    checked_plan(favorite).unwrap_or(LaunchPlan::Nothing)
}

/// Same decision as `plan`, but a refused open is an error instead of `Nothing`.
pub fn checked_plan(favorite: &Favorite) -> Result<LaunchPlan, LaunchRejection> {
    if favorite.kind == Kind::RemoteDesktop {
        // The first generation opens RDP before looking at DoubleClickKind.
        // The password is not inspected: it never becomes a process argument.
        // Whitespace in the server would also split mstsc's /v: argument.
        if has_control(&favorite.rdp.server)
            || favorite.rdp.server.trim().chars().any(char::is_whitespace)
            || has_control(&favorite.rdp.user)
        {
            return Err(LaunchRejection::ControlChars);
        }
        if favorite.rdp.server.trim().is_empty() {
            return Ok(LaunchPlan::Nothing);
        }
        let rdp = &favorite.rdp;
        return Ok(LaunchPlan::Rdp(RdpLaunch {
            server: rdp.server.trim().to_string(),
            user: rdp.user.clone(),
            password: rdp.password().to_string(),
            width: rdp.width,
            height: rdp.height,
            multimon: rdp.multimon,
            credential_delete_wait_seconds: rdp.credential_delete_wait_seconds,
        }));
    }

    if favorite.double_click == DoubleClickKind::Null {
        return Ok(LaunchPlan::Nothing);
    }

    if favorite.kind == Kind::Url {
        if has_control(&favorite.full_path) || has_control(&favorite.args) {
            return Err(LaunchRejection::ControlChars);
        }
        if favorite.full_path.trim().is_empty() {
            return Ok(LaunchPlan::Nothing);
        }
        return match normalize_url(&favorite.full_path) {
            Some(url) => Ok(LaunchPlan::Browser { url }),
            None => Err(LaunchRejection::UrlScheme),
        };
    }

    if has_control(&favorite.full_path) || has_control(&favorite.args) {
        return Err(LaunchRejection::ControlChars);
    }
    if blocked_scheme(&favorite.full_path) {
        return Err(LaunchRejection::UrlScheme);
    }
    if favorite.full_path.trim().is_empty() {
        return Ok(LaunchPlan::Nothing);
    }

    Ok(match favorite.double_click {
        DoubleClickKind::Open => LaunchPlan::Shell(ShellLaunch {
            target: favorite.full_path.clone(),
            args: favorite.args.clone(),
            read_only: false,
        }),
        DoubleClickKind::ReadOnlyOpen if favorite.is_excel => LaunchPlan::Shell(ShellLaunch {
            target: favorite.full_path.clone(),
            args: String::new(),
            read_only: true,
        }),
        DoubleClickKind::ReadOnlyOpen | DoubleClickKind::CopyOpen => LaunchPlan::Copy(CopyLaunch {
            source: favorite.full_path.clone(),
            args: favorite.args.clone(),
        }),
        DoubleClickKind::Null => LaunchPlan::Nothing,
    })
}

/// What a team-item confirmation must show before anything runs.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TeamLaunchConfirmation {
    pub target: String,
    pub args: String,
}

/// Team items that can run something need one explicit confirmation showing
/// the exact target and arguments. Folders and URLs open immediately, as
/// before, and personal items are never confirmed. A folder with arguments
/// is confirmed because the arguments are the risky part.
pub fn team_confirmation(
    is_team: bool,
    favorite: &Favorite,
    plan: &LaunchPlan,
) -> Option<TeamLaunchConfirmation> {
    if !is_team {
        return None;
    }
    let (target, args) = match plan {
        LaunchPlan::Shell(shell) => (&shell.target, &shell.args),
        LaunchPlan::Copy(copy) => (&copy.source, &copy.args),
        LaunchPlan::Nothing | LaunchPlan::Browser { .. } | LaunchPlan::Rdp(_) => return None,
    };
    if args.trim().is_empty()
        && favorite.kind != Kind::Command
        && !executable_target(target, favorite.kind)
    {
        return None;
    }
    Some(TeamLaunchConfirmation {
        target: target.clone(),
        args: args.clone(),
    })
}

const EXECUTABLE_EXTENSIONS: &[&str] = &[
    "exe", "com", "bat", "cmd", "ps1", "msi", "msp", "scr", "cpl", "jar", "vbs", "vbe",
    "js", "jse", "wsf", "wsh", "hta", "lnk", "url", "reg", "inf", "pif", "application",
];

const COMMAND_NAMES: &[&str] = &[
    "cmd", "powershell", "pwsh", "rundll32", "mshta", "wscript", "cscript", "regsvr32",
    "msiexec", "explorer", "conhost", "wt",
];

fn executable_target(target: &str, kind: Kind) -> bool {
    let target = target.trim().trim_matches('"').trim();
    if target.is_empty() {
        return false;
    }
    // Check the whole target (a path with spaces) and its first token (a
    // command line stored in FullPath).
    let first = target.split_whitespace().next().unwrap_or(target);
    [target, first].into_iter().any(|candidate| {
        let candidate = candidate.trim_matches('"').trim_end_matches([' ', '.']);
        let base = candidate
            .rsplit(['\\', '/'])
            .next()
            .unwrap_or(candidate)
            .trim_end_matches([' ', '.']);
        // An alternate data stream can hide the real extension.
        let base = base.rsplit(':').next().unwrap_or(base);
        let lower = base.to_ascii_lowercase();
        if COMMAND_NAMES.contains(&lower.as_str()) {
            return true;
        }
        match lower.rsplit_once('.') {
            Some((_, ext)) => EXECUTABLE_EXTENSIONS.contains(&ext),
            // An extensionless file/command can still be resolved to an
            // executable by the shell; a folder cannot.
            None => matches!(kind, Kind::File | Kind::Null | Kind::Command),
        }
    })
}

/// Performs a plan. Shell opens are quick; copying, Excel, and the credential
/// hand-off run on their own thread so the UI never waits for them.
pub fn execute(plan: LaunchPlan) {
    match plan {
        LaunchPlan::Nothing => {}
        LaunchPlan::Shell(shell) => {
            if !shell_allowed(&shell.target, &shell.args) {
                log::debug("favourites: refused a shell open");
                return;
            }
            if shell.read_only {
                let path = shell.target;
                crate::net::spawn("favourites-excel-readonly", move || {
                    open_excel_readonly(path)
                });
            } else {
                shell_open(&shell.target, &shell.args);
            }
        }
        LaunchPlan::Browser { url } => match accepted_browser_url(&url) {
            Some(url) => shell_open(&url, ""),
            None => log::debug("favourites: refused a browser open"),
        },
        LaunchPlan::Copy(copy) => {
            if !shell_allowed(&copy.source, &copy.args) {
                log::debug("favourites: refused a copy open");
                return;
            }
            crate::net::spawn("favourites-copy-open", move || copy_and_open(copy));
        }
        LaunchPlan::Rdp(rdp) => {
            if has_control(&rdp.server)
                || rdp.server.chars().any(char::is_whitespace)
                || has_control(&rdp.user)
            {
                log::debug("favourites: refused a remote desktop open");
                return;
            }
            crate::net::spawn("favourites-rdp", move || connect(rdp));
        }
    }
}

/// Warning for a refused open. The island stays open; the caller decides that.
pub fn notify_rejected(hwnd: HWND, rejection: LaunchRejection) {
    warn_box(Some(hwnd), i18n::text(rejection.message_key()));
}

fn warn_box(owner: Option<HWND>, text: &str) {
    let text = HSTRING::from(text);
    let caption = HSTRING::from("ScrollPocket");
    unsafe {
        MessageBoxW(
            owner,
            PCWSTR(text.as_ptr()),
            PCWSTR(caption.as_ptr()),
            MB_OK | MB_ICONWARNING | MB_SETFOREGROUND,
        );
    }
}

fn has_control(value: &str) -> bool {
    value.chars().any(char::is_control)
}

fn shell_allowed(target: &str, args: &str) -> bool {
    !has_control(target) && !has_control(args) && !blocked_scheme(target)
}

fn accepted_browser_url(url: &str) -> Option<String> {
    if has_control(url) {
        return None;
    }
    normalize_url(url)
}

/// `^[A-Za-z][A-Za-z0-9+.-]*:` that is not a drive and not http(s).
/// Trimmed so padding cannot hide the scheme. `\\server\share` and relative
/// paths do not match.
fn blocked_scheme(path: &str) -> bool {
    let path = path.trim();
    if path.is_empty() || drive_path(path) || !scheme_shaped(path) {
        return false;
    }
    !http_scheme(path)
}

fn drive_path(path: &str) -> bool {
    let mut chars = path.chars();
    let Some(letter) = chars.next() else {
        return false;
    };
    letter.is_ascii_alphabetic()
        && chars.next() == Some(':')
        && matches!(chars.next(), Some('\\') | Some('/'))
}

fn scheme_shaped(path: &str) -> bool {
    let mut bytes = path.bytes();
    let Some(first) = bytes.next() else {
        return false;
    };
    if !first.is_ascii_alphabetic() {
        return false;
    }
    for byte in bytes {
        if byte.is_ascii_alphanumeric() || matches!(byte, b'+' | b'.' | b'-') {
            continue;
        }
        return byte == b':';
    }
    false
}

fn http_scheme(path: &str) -> bool {
    let Some((scheme, _)) = path.split_once(':') else {
        return false;
    };
    scheme.eq_ignore_ascii_case("http") || scheme.eq_ignore_ascii_case("https")
}

fn shell_open(target: &str, args: &str) {
    if target.is_empty() {
        return;
    }
    let file = HSTRING::from(target);
    let parameters = HSTRING::from(args);
    let parameters = if args.is_empty() {
        PCWSTR::null()
    } else {
        PCWSTR(parameters.as_ptr())
    };
    unsafe {
        ShellExecuteW(
            None,
            w!("open"),
            &file,
            parameters,
            PCWSTR::null(),
            SW_SHOWNORMAL,
        );
    }
}

fn copy_and_open(copy: CopyLaunch) {
    let source = PathBuf::from(&copy.source);
    if source.is_dir() {
        // The first generation only offers CopyOpen for files.
        shell_open(&copy.source, &copy.args);
        return;
    }
    let dir = crate::config::cache_dir().join("FavoriteOpen");
    if let Err(e) = std::fs::create_dir_all(&dir) {
        log::debug(&format!("favourites: cannot make {}: {e}", dir.display()));
        return;
    }
    let destination = unique_copy_path(&dir, &source);
    match std::fs::copy(&source, &destination) {
        Ok(_) => shell_open(&destination.to_string_lossy(), &copy.args),
        Err(e) => log::debug(&format!(
            "favourites: copying {} failed: {e}",
            source.display()
        )),
    }
}

/// A fresh name in the cache: never overwrite an earlier copy.
fn unique_copy_path(dir: &Path, source: &Path) -> PathBuf {
    let stem = source.file_stem().unwrap_or_default().to_string_lossy();
    let extension = source.extension().unwrap_or_default().to_string_lossy();
    let stamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis();
    let name = |n: u32| {
        let suffix = if n == 0 {
            String::new()
        } else {
            format!("-{n}")
        };
        if extension.is_empty() {
            format!("{stem}_{stamp}{suffix}")
        } else {
            format!("{stem}_{stamp}{suffix}.{extension}")
        }
    };
    let mut candidate = dir.join(name(0));
    let mut n = 1;
    while candidate.exists() {
        candidate = dir.join(name(n));
        n += 1;
    }
    candidate
}

/// The default value of App Paths. HKLM first, then HKCU. Not PATH.
fn excel_exe() -> Option<String> {
    registry_string(HKEY_LOCAL_MACHINE).or_else(|| registry_string(HKEY_CURRENT_USER))
}

fn registry_string(root: HKEY) -> Option<String> {
    let key = w!(r"SOFTWARE\Microsoft\Windows\CurrentVersion\App Paths\excel.exe");
    let mut buf = vec![0u16; 32768];
    let mut len = (buf.len() * 2) as u32;
    let status = unsafe {
        RegGetValueW(
            root,
            key,
            None,
            RRF_RT_REG_SZ | RRF_RT_REG_EXPAND_SZ,
            None,
            Some(buf.as_mut_ptr().cast()),
            Some(&mut len),
        )
    };
    if !status.is_ok() || len < 2 {
        return None;
    }
    let chars = (len as usize) / 2;
    let within = chars.min(buf.len());
    let end = buf[..within]
        .iter()
        .position(|unit| *unit == 0)
        .unwrap_or(within);
    // App Paths values are usually bare, but a quoted path shows up too.
    // Without RRF_NOEXPAND, RegGetValueW expands %VARIABLES% for us.
    let path = String::from_utf16_lossy(&buf[..end])
        .trim()
        .trim_matches('"')
        .trim()
        .to_string();
    (!path.is_empty()).then_some(path)
}

fn open_excel_readonly(path: String) {
    if path.is_empty() || !shell_allowed(&path, "") {
        log::debug("favourites: refused an excel read-only open");
        return;
    }
    let Some(excel) = excel_exe() else {
        log::debug("favourites: excel.exe is not registered under App Paths");
        warn_box(None, i18n::text(key::FAV_EXCEL_READONLY_FAILED));
        return;
    };
    // No shell fallback: a normal open would be editable.
    if let Err(e) = Command::new(excel)
        .args(excel_read_only_args(&path))
        .spawn()
    {
        log::debug(&format!("favourites: excel read-only failed: {e}"));
        warn_box(None, i18n::text(key::FAV_EXCEL_READONLY_FAILED));
    }
}

/// Targets (`TERMSRV/<server>`) this process stored. Duplicates are a
/// reference count: the first wait must not delete a credential a later
/// launch of the same server still needs.
static PENDING_CREDENTIALS: Mutex<Vec<String>> = Mutex::new(Vec::new());

fn pending_lock() -> MutexGuard<'static, Vec<String>> {
    PENDING_CREDENTIALS
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

/// Drops one reference. `true` when this caller should delete: it held the
/// last reference, or `quit` already cleared the list.
fn credential_release(pending: &mut Vec<String>, target: &str) -> bool {
    match pending.iter().position(|item| item == target) {
        Some(index) => {
            pending.remove(index);
            !pending.iter().any(|item| item == target)
        }
        None => true,
    }
}

fn delete_after_wait(target: &str, registered: bool) {
    if !registered {
        // The write failed, so nothing of ours is stored. A credential under
        // this target predates us (or belongs to another launch); leave it.
        return;
    }
    let mut pending = pending_lock();
    if credential_release(&mut pending, target) {
        log_delete(target);
    }
}

/// Deletes every credential this process still has registered. A later delete
/// from a wait thread fails and is only logged.
pub fn delete_pending_credentials() {
    let mut pending = pending_lock();
    let targets = std::mem::take(&mut *pending);
    let mut seen = Vec::new();
    for target in targets {
        if !seen.iter().any(|item| item == &target) {
            seen.push(target);
        }
    }
    for target in &seen {
        log_delete(target);
    }
}

fn log_delete(target: &str) {
    if let Err(e) = delete_credential(target) {
        log::debug(&format!(
            "favourites: credential delete for {target} failed: {e}"
        ));
    }
}

/// UTF-16LE bytes of the password, without a terminating NUL. That is the
/// blob cmdkey stored for a generic credential.
fn credential_blob(password: &str) -> Vec<u8> {
    password
        .encode_utf16()
        .flat_map(|unit| unit.to_le_bytes())
        .collect()
}

fn wide_nul(value: &str) -> Vec<u16> {
    value.encode_utf16().chain(std::iter::once(0)).collect()
}

fn store_credential(rdp: &RdpLaunch) -> windows::core::Result<()> {
    let mut target = wide_nul(&rdp.credential_target());
    let mut user = wide_nul(&rdp.user);
    let mut blob = credential_blob(rdp.password());
    let cred = CREDENTIALW {
        Type: CRED_TYPE_GENERIC,
        TargetName: PWSTR(target.as_mut_ptr()),
        CredentialBlobSize: blob.len() as u32,
        CredentialBlob: if blob.is_empty() {
            std::ptr::null_mut()
        } else {
            blob.as_mut_ptr()
        },
        Persist: CRED_PERSIST_LOCAL_MACHINE,
        UserName: PWSTR(user.as_mut_ptr()),
        ..CREDENTIALW::default()
    };
    unsafe { CredWriteW(&cred, 0) }
}

fn delete_credential(target: &str) -> windows::core::Result<()> {
    let target = HSTRING::from(target);
    unsafe { CredDeleteW(PCWSTR(target.as_ptr()), CRED_TYPE_GENERIC, Some(0)) }
}

fn connect(rdp: RdpLaunch) {
    let target = rdp.credential_target();
    let registered = if rdp.has_credential() {
        // Store and register under the pending lock: `quit` takes the same
        // lock, so it cannot run between the two and leave a stored
        // credential nobody deletes.
        let mut pending = pending_lock();
        match store_credential(&rdp) {
            Ok(()) => {
                pending.push(target.clone());
                true
            }
            Err(e) => {
                log::debug(&format!(
                    "favourites: credential for {} was not stored: {e}",
                    rdp.server
                ));
                false
            }
        }
    } else {
        false
    };

    let args = rdp.mstsc_args();
    if let Err(e) = Command::new("mstsc.exe").args(&args).spawn() {
        log::debug(&format!("favourites: mstsc for {} failed: {e}", rdp.server));
    }

    if !rdp.has_credential() {
        return;
    }
    std::thread::sleep(Duration::from_secs(rdp.wait_seconds()));
    delete_after_wait(&target, registered);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::favorites::Rdp;
    use crate::i18n::Language;

    fn favorite(kind: Kind, double_click: DoubleClickKind) -> Favorite {
        Favorite {
            name: "Example".into(),
            full_path: r"C:\Work\file.txt".into(),
            args: "/flag".into(),
            kind,
            double_click,
            ..Favorite::default()
        }
    }

    fn rdp_favorite() -> Favorite {
        Favorite {
            kind: Kind::RemoteDesktop,
            double_click: DoubleClickKind::Open,
            rdp: Rdp {
                server: "server.example.com".into(),
                user: "user".into(),
                // A stand-in. It must never show up in an argument vector.
                password: "stand-in-secret".into(),
                width: 1280,
                height: 720,
                multimon: false,
                credential_delete_wait_seconds: 3,
                ..Rdp::default()
            },
            ..Favorite::default()
        }
    }

    #[test]
    fn open_builds_a_shell_command_with_path_and_args() {
        let plan = favorite(Kind::File, DoubleClickKind::Open).launch_plan();
        assert_eq!(
            plan,
            LaunchPlan::Shell(ShellLaunch {
                target: r"C:\Work\file.txt".into(),
                args: "/flag".into(),
                read_only: false,
            })
        );
    }

    #[test]
    fn read_only_is_excel_or_a_copy() {
        assert_eq!(
            favorite(Kind::File, DoubleClickKind::ReadOnlyOpen).launch_plan(),
            LaunchPlan::Copy(CopyLaunch {
                source: r"C:\Work\file.txt".into(),
                args: "/flag".into()
            })
        );
        let mut excel = favorite(Kind::File, DoubleClickKind::ReadOnlyOpen);
        excel.is_excel = true;
        assert_eq!(
            excel.launch_plan(),
            LaunchPlan::Shell(ShellLaunch {
                target: r"C:\Work\file.txt".into(),
                args: String::new(),
                read_only: true,
            })
        );
        assert_eq!(
            excel_read_only_args(r"C:\Work\file.txt"),
            vec!["/r".to_string(), r"C:\Work\file.txt".to_string()]
        );
    }

    #[test]
    fn command_and_null_kinds_still_open_their_path() {
        assert_eq!(
            favorite(Kind::Command, DoubleClickKind::Open).launch_plan(),
            LaunchPlan::Shell(ShellLaunch {
                target: r"C:\Work\file.txt".into(),
                args: "/flag".into(),
                read_only: false,
            })
        );
        assert_eq!(
            favorite(Kind::Null, DoubleClickKind::Open).launch_plan(),
            LaunchPlan::Shell(ShellLaunch {
                target: r"C:\Work\file.txt".into(),
                args: "/flag".into(),
                read_only: false,
            })
        );
    }

    #[test]
    fn copy_open_plans_a_copy_and_null_does_nothing() {
        assert_eq!(
            favorite(Kind::File, DoubleClickKind::CopyOpen).launch_plan(),
            LaunchPlan::Copy(CopyLaunch {
                source: r"C:\Work\file.txt".into(),
                args: "/flag".into()
            })
        );
        assert_eq!(
            favorite(Kind::File, DoubleClickKind::Null).launch_plan(),
            LaunchPlan::Nothing
        );
        assert_eq!(
            Favorite {
                full_path: String::new(),
                ..favorite(Kind::Dir, DoubleClickKind::Open)
            }
            .launch_plan(),
            LaunchPlan::Nothing
        );
    }

    #[test]
    fn a_url_opens_in_the_browser() {
        let url = Favorite {
            full_path: "https://example.com/a?b=c".into(),
            kind: Kind::Url,
            ..Favorite::default()
        };
        assert_eq!(
            url.launch_plan(),
            LaunchPlan::Browser {
                url: "https://example.com/a?b=c".into()
            }
        );
    }

    #[test]
    fn remote_desktop_names_a_credential_without_a_password_argument() {
        let favorite = rdp_favorite();
        let LaunchPlan::Rdp(launch) = favorite.launch_plan() else {
            panic!("expected RDP")
        };
        assert_eq!(
            launch.mstsc_args(),
            ["/v:server.example.com", "/w:1280", "/h:720"]
        );
        assert_eq!(launch.wait_seconds(), 3);
        assert!(launch.has_credential());
        assert_eq!(launch.credential_target(), "TERMSRV/server.example.com");
        assert!(
            launch
                .mstsc_args()
                .iter()
                .all(|arg| !arg.contains("stand-in-secret"))
        );
        assert!(!launch.credential_target().contains("stand-in-secret"));

        let multimon = RdpLaunch {
            multimon: true,
            ..launch.clone()
        };
        assert_eq!(
            multimon.mstsc_args(),
            ["/v:server.example.com", "/multimon"]
        );

        // RDP is opened before DoubleClickKind, as in the first generation.
        let rdp_null = Favorite {
            double_click: DoubleClickKind::Null,
            ..favorite
        };
        assert!(matches!(rdp_null.launch_plan(), LaunchPlan::Rdp(_)));
    }

    #[test]
    fn remote_desktop_without_both_user_and_password_has_no_credential() {
        let rdp = RdpLaunch {
            server: "server".into(),
            user: "user".into(),
            password: String::new(),
            width: 0,
            height: 0,
            multimon: false,
            credential_delete_wait_seconds: 0,
        };
        assert!(!rdp.has_credential());
        assert_eq!(rdp.credential_target(), "TERMSRV/server");
        assert_eq!(rdp.wait_seconds(), 10);
        assert_eq!(rdp.mstsc_args(), ["/v:server"]);

        let no_user = RdpLaunch {
            user: String::new(),
            password: "stand-in-secret".into(),
            ..rdp
        };
        assert!(!no_user.has_credential());
    }

    #[test]
    fn credential_blob_is_utf16le_without_a_terminator() {
        assert_eq!(credential_blob(""), Vec::<u8>::new());
        assert_eq!(credential_blob("ab"), b"a\0b\0");
        assert!(!credential_blob("ab").ends_with(&[0, 0]));
    }

    #[test]
    fn shared_credential_targets_are_deleted_with_the_last_reference() {
        let target = "TERMSRV/server.example.com";
        let mut pending = vec![target.to_string(), target.to_string()];
        assert!(!credential_release(&mut pending, target));
        assert_eq!(pending, [target.to_string()]);
        assert!(credential_release(&mut pending, target));
        assert!(pending.is_empty());
        // Already cleared, as after quit: the caller still tries to delete.
        assert!(credential_release(&mut pending, target));
    }

    #[test]
    fn urls_that_are_not_http_are_refused_and_https_case_is_kept() {
        for raw in [
            "file:///C:/Windows/notepad.exe",
            "javascript:alert(1)",
            "ms-msdt:id",
        ] {
            let item = Favorite {
                full_path: raw.into(),
                kind: Kind::Url,
                ..Favorite::default()
            };
            assert_eq!(
                checked_plan(&item),
                Err(LaunchRejection::UrlScheme),
                "{raw}"
            );
            assert_eq!(item.launch_plan(), LaunchPlan::Nothing);
        }
        let https = Favorite {
            full_path: "HTTPS://example.com/A".into(),
            kind: Kind::Url,
            ..Favorite::default()
        };
        assert_eq!(
            checked_plan(&https),
            Ok(LaunchPlan::Browser {
                url: "HTTPS://example.com/A".into()
            })
        );
    }

    #[test]
    fn control_characters_refuse_paths_arguments_and_remote_desktop() {
        let mut path = favorite(Kind::File, DoubleClickKind::Open);
        path.full_path = "C:\\Work\\a\nb.txt".into();
        assert_eq!(checked_plan(&path), Err(LaunchRejection::ControlChars));

        let mut args = favorite(Kind::File, DoubleClickKind::Open);
        args.args = "/flag\u{0001}".into();
        assert_eq!(checked_plan(&args), Err(LaunchRejection::ControlChars));

        let mut server = rdp_favorite();
        server.rdp.server = "srv\n.example".into();
        assert_eq!(checked_plan(&server), Err(LaunchRejection::ControlChars));

        let mut spaced = rdp_favorite();
        spaced.rdp.server = "srv.example /admin".into();
        assert_eq!(checked_plan(&spaced), Err(LaunchRejection::ControlChars));

        let mut user = rdp_favorite();
        user.rdp.user = "user\r".into();
        assert_eq!(checked_plan(&user), Err(LaunchRejection::ControlChars));

        // The password is not a command-line argument, so it is not refused.
        let mut secret = rdp_favorite();
        secret.rdp.password = "a\nb".into();
        match checked_plan(&secret) {
            Ok(LaunchPlan::Rdp(launch)) => {
                assert!(launch.has_credential());
                assert_eq!(launch.server, "server.example.com");
            }
            other => panic!("a password must not refuse the launch: {other:?}"),
        }
    }

    #[test]
    fn scheme_shaped_paths_are_refused_unless_they_are_drives_unc_or_relative() {
        let scheme = Favorite {
            full_path: "ms-calculator:".into(),
            kind: Kind::File,
            double_click: DoubleClickKind::Open,
            ..Favorite::default()
        };
        assert_eq!(checked_plan(&scheme), Err(LaunchRejection::UrlScheme));

        let file_scheme = Favorite {
            full_path: "file:///C:/Windows/notepad.exe".into(),
            kind: Kind::Command,
            ..Favorite::default()
        };
        assert_eq!(checked_plan(&file_scheme), Err(LaunchRejection::UrlScheme));

        for path in [
            r"C:\Work\file.txt",
            "D:/data/file.txt",
            r"\\server\share\file.txt",
            r"docs\file.txt",
        ] {
            let item = Favorite {
                full_path: path.into(),
                kind: Kind::File,
                double_click: DoubleClickKind::Open,
                ..Favorite::default()
            };
            assert!(
                matches!(checked_plan(&item), Ok(LaunchPlan::Shell(_))),
                "{path}"
            );
        }
    }

    #[test]
    fn execute_rechecks_schemes_and_control_characters() {
        assert_eq!(
            accepted_browser_url("HTTPS://example.com/a").as_deref(),
            Some("HTTPS://example.com/a")
        );
        assert!(accepted_browser_url("javascript:alert(1)").is_none());
        assert!(accepted_browser_url("https://example.com/\n").is_none());
        assert!(!shell_allowed("ms-msdt:id", ""));
        assert!(!shell_allowed(r"C:\Work\a.txt", "ok\n"));
        assert!(shell_allowed(r"C:\Work\a.txt", "/flag"));
        assert!(shell_allowed(r"\\server\share\a.txt", ""));
        assert!(shell_allowed(r"docs\file.txt", ""));
    }

    #[test]
    fn team_executables_and_arguments_need_confirmation() {
        let confirm = |item: &Favorite| {
            let plan = item.launch_plan();
            team_confirmation(true, item, &plan)
        };
        // Executable, command kind, and arguments on a document.
        for (kind, path, args) in [
            (Kind::File, r"C:\Windows\System32\cmd.exe", "/c echo hi"),
            (Kind::File, r"C:\Tools\SETUP.EXE", ""),
            (Kind::Command, "powershell", "-File x.ps1"),
            (Kind::File, r"C:\Work\report.docx", "/flag"),
            (Kind::Dir, r"C:\Work", "/flag"),
            (Kind::File, r"\\server\share\tool.bat", ""),
            (Kind::File, "\"C:\\Program Files\\tool.exe\"", ""),
        ] {
            let item = Favorite {
                full_path: path.into(),
                args: args.into(),
                kind,
                double_click: DoubleClickKind::Open,
                ..Favorite::default()
            };
            let shown = confirm(&item).unwrap_or_else(|| panic!("{path} {args}"));
            assert_eq!(shown.target, path);
            assert_eq!(shown.args, args);
        }
        // Copy-open of an executable is confirmed too.
        let copy = Favorite {
            full_path: r"C:\Tools\tool.exe".into(),
            args: String::new(),
            kind: Kind::File,
            double_click: DoubleClickKind::CopyOpen,
            ..Favorite::default()
        };
        assert!(confirm(&copy).is_some());
    }

    #[test]
    fn team_folders_urls_documents_and_personal_items_open_immediately() {
        for (kind, path) in [
            (Kind::Dir, r"C:\Work"),
            (Kind::File, r"C:\Work\report.docx"),
            (Kind::Url, "https://example.com/"),
        ] {
            let item = Favorite {
                full_path: path.into(),
                args: String::new(),
                kind,
                double_click: DoubleClickKind::Open,
                ..Favorite::default()
            };
            let plan = item.launch_plan();
            assert_eq!(team_confirmation(true, &item, &plan), None, "{path}");
        }
        // The same executable in a personal tab is not confirmed.
        let personal = Favorite {
            full_path: r"C:\Tools\tool.exe".into(),
            args: "/flag".into(),
            kind: Kind::File,
            double_click: DoubleClickKind::Open,
            ..Favorite::default()
        };
        let plan = personal.launch_plan();
        assert_eq!(team_confirmation(false, &personal, &plan), None);
        // Read-only Excel (no forwarded arguments) is not confirmed.
        let mut excel = Favorite {
            full_path: r"C:\Work\book.xlsx".into(),
            args: "/flag".into(),
            kind: Kind::File,
            double_click: DoubleClickKind::ReadOnlyOpen,
            ..Favorite::default()
        };
        excel.is_excel = true;
        let plan = excel.launch_plan();
        assert_eq!(team_confirmation(true, &excel, &plan), None);
    }

    #[test]
    fn launch_warnings_are_translated() {
        for message in [
            key::FAV_REJECT_SCHEME,
            key::FAV_REJECT_CONTROL,
            key::FAV_EXCEL_READONLY_FAILED,
        ] {
            for language in [Language::Ja, Language::En, Language::Ko] {
                let text = crate::i18n::text_in(language, message);
                assert_ne!(text, message, "{language:?}");
                assert!(!text.is_empty(), "{language:?} {message}");
            }
        }
    }
}
