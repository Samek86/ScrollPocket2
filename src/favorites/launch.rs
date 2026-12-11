//! What opening a favourite means, as pure values, and the Win32 part.
//!
//! `plan` is pure so the launch behaviour can be tested without starting
//! anything. `execute` performs it. Remote desktop follows the first
//! generation: cmdkey hands the stored credential to Windows, mstsc starts,
//! and the credential is deleted again after the stored wait.

use std::fmt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use windows::core::{HSTRING, PCWSTR, w};
use windows::Win32::UI::Shell::ShellExecuteW;
use windows::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;

use super::{DoubleClickKind, Favorite, Kind};
use crate::log;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ShellLaunch {
    pub target: String,
    pub args: String,
    /// The shell has no read-only verb. Stage 1 still opens through the
    /// shell; the first generation's Excel COM path is not reproduced.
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
    /// Kept only in memory. `Debug` prints it masked.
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

    pub fn wait_seconds(&self) -> u64 {
        if self.credential_delete_wait_seconds <= 0 {
            10
        } else {
            self.credential_delete_wait_seconds as u64
        }
    }

    /// `mstsc /v:server`, with the stored screen settings.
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

    /// `cmdkey /generic:TERMSRV/server /user:user /pass:password`, or None
    /// when the first generation would not have registered a credential.
    pub fn cmdkey_add_args(&self) -> Option<Vec<String>> {
        self.has_credential().then(|| {
            vec![
                format!("/generic:TERMSRV/{}", self.server),
                format!("/user:{}", self.user),
                format!("/pass:{}", self.password),
            ]
        })
    }

    pub fn cmdkey_delete_args(&self) -> Option<Vec<String>> {
        self.has_credential().then(|| vec![format!("/delete:TERMSRV/{}", self.server)])
    }
}

impl fmt::Debug for RdpLaunch {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("RdpLaunch")
            .field("server", &self.server)
            .field("user", &self.user)
            .field("password", &if self.password.is_empty() { "" } else { "***" })
            .field("width", &self.width)
            .field("height", &self.height)
            .field("multimon", &self.multimon)
            .field("credential_delete_wait_seconds", &self.credential_delete_wait_seconds)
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

/// Decides what a click on `favorite` does. Pure: no process, no disk.
pub fn plan(favorite: &Favorite) -> LaunchPlan {
    if favorite.kind == Kind::RemoteDesktop {
        // The first generation opens RDP before looking at DoubleClickKind.
        if favorite.rdp.server.trim().is_empty() {
            return LaunchPlan::Nothing;
        }
        let rdp = &favorite.rdp;
        return LaunchPlan::Rdp(RdpLaunch {
            server: rdp.server.clone(),
            user: rdp.user.clone(),
            password: rdp.password().to_string(),
            width: rdp.width,
            height: rdp.height,
            multimon: rdp.multimon,
            credential_delete_wait_seconds: rdp.credential_delete_wait_seconds,
        });
    }

    if favorite.double_click == DoubleClickKind::Null {
        return LaunchPlan::Nothing;
    }

    if favorite.kind == Kind::Url {
        return if favorite.full_path.trim().is_empty() {
            LaunchPlan::Nothing
        } else {
            LaunchPlan::Browser { url: favorite.full_path.clone() }
        };
    }

    if favorite.full_path.trim().is_empty() {
        return LaunchPlan::Nothing;
    }

    match favorite.double_click {
        DoubleClickKind::Open => LaunchPlan::Shell(ShellLaunch {
            target: favorite.full_path.clone(),
            args: favorite.args.clone(),
            read_only: false,
        }),
        DoubleClickKind::ReadOnlyOpen => LaunchPlan::Shell(ShellLaunch {
            target: favorite.full_path.clone(),
            args: favorite.args.clone(),
            read_only: true,
        }),
        DoubleClickKind::CopyOpen => LaunchPlan::Copy(CopyLaunch {
            source: favorite.full_path.clone(),
            args: favorite.args.clone(),
        }),
        DoubleClickKind::Null => LaunchPlan::Nothing,
    }
}

/// Performs a plan. Shell opens are quick; copying and the cmdkey hand-off
/// run on their own thread so the UI never waits for them.
pub fn execute(plan: LaunchPlan) {
    match plan {
        LaunchPlan::Nothing => {}
        LaunchPlan::Shell(shell) => {
            if shell.read_only {
                // The first generation opens Excel read-only through COM.
                // The shell has no read-only verb, so stage 1 opens normally.
                log::debug("favourites: read-only open falls back to the shell");
            }
            shell_open(&shell.target, &shell.args);
        }
        LaunchPlan::Browser { url } => shell_open(&url, ""),
        LaunchPlan::Copy(copy) => crate::net::spawn("favourites-copy-open", move || copy_and_open(copy)),
        LaunchPlan::Rdp(rdp) => crate::net::spawn("favourites-rdp", move || connect(rdp)),
    }
}

fn shell_open(target: &str, args: &str) {
    if target.is_empty() {
        return;
    }
    let file = HSTRING::from(target);
    let parameters = HSTRING::from(args);
    let parameters = if args.is_empty() { PCWSTR::null() } else { PCWSTR(parameters.as_ptr()) };
    unsafe {
        ShellExecuteW(None, w!("open"), &file, parameters, PCWSTR::null(), SW_SHOWNORMAL);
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
        Err(e) => log::debug(&format!("favourites: copying {} failed: {e}", source.display())),
    }
}

/// A fresh name in the cache: never overwrite an earlier copy.
fn unique_copy_path(dir: &Path, source: &Path) -> PathBuf {
    let stem = source.file_stem().unwrap_or_default().to_string_lossy();
    let extension = source.extension().unwrap_or_default().to_string_lossy();
    let stamp = SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().as_millis();
    let name = |n: u32| {
        let suffix = if n == 0 { String::new() } else { format!("-{n}") };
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

fn connect(rdp: RdpLaunch) {
    let has_credential = rdp.has_credential();
    if let Some(args) = rdp.cmdkey_add_args() {
        run_hidden("cmdkey.exe", &args);
    }

    let args = rdp.mstsc_args();
    if let Err(e) = Command::new("mstsc.exe").args(&args).spawn() {
        log::debug(&format!("favourites: mstsc for {} failed: {e}", rdp.server));
    }

    if has_credential {
        std::thread::sleep(Duration::from_secs(rdp.wait_seconds()));
        if let Some(args) = rdp.cmdkey_delete_args() {
            run_hidden("cmdkey.exe", &args);
        }
    }
}

/// Runs a console helper without a window. Arguments are deliberately not
/// logged: cmdkey's include the stored password.
fn run_hidden(program: &str, args: &[String]) {
    use std::os::windows::process::CommandExt;
    use windows::Win32::System::Threading::CREATE_NO_WINDOW;

    let status = Command::new(program)
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .creation_flags(CREATE_NO_WINDOW.0)
        .status();
    match status {
        Ok(status) if !status.success() => log::debug(&format!("favourites: {program} exited with {status}")),
        Ok(_) => {}
        Err(e) => log::debug(&format!("favourites: {program} failed: {e}")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::favorites::Rdp;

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
        assert_eq!(
            favorite(Kind::Dir, DoubleClickKind::ReadOnlyOpen).launch_plan(),
            LaunchPlan::Shell(ShellLaunch {
                target: r"C:\Work\file.txt".into(),
                args: "/flag".into(),
                read_only: true,
            })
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
            LaunchPlan::Copy(CopyLaunch { source: r"C:\Work\file.txt".into(), args: "/flag".into() })
        );
        assert_eq!(favorite(Kind::File, DoubleClickKind::Null).launch_plan(), LaunchPlan::Nothing);
        assert_eq!(
            Favorite { full_path: String::new(), ..favorite(Kind::Dir, DoubleClickKind::Open) }.launch_plan(),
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
            LaunchPlan::Browser { url: "https://example.com/a?b=c".into() }
        );
    }

    #[test]
    fn remote_desktop_builds_mstsc_and_cmdkey_commands() {
        let rdp = Favorite {
            kind: Kind::RemoteDesktop,
            double_click: DoubleClickKind::Open,
            rdp: Rdp {
                server: "server.example.com".into(),
                user: "user".into(),
                password: "synthetic-password".into(),
                width: 1280,
                height: 720,
                multimon: false,
                credential_delete_wait_seconds: 3,
            },
            ..Favorite::default()
        };
        let LaunchPlan::Rdp(launch) = rdp.launch_plan() else { panic!("expected RDP") };
        assert_eq!(launch.mstsc_args(), ["/v:server.example.com", "/w:1280", "/h:720"]);
        assert_eq!(launch.wait_seconds(), 3);
        assert_eq!(
            launch.cmdkey_add_args().unwrap(),
            [
                "/generic:TERMSRV/server.example.com",
                "/user:user",
                "/pass:synthetic-password",
            ]
        );
        assert_eq!(
            launch.cmdkey_delete_args().unwrap(),
            ["/delete:TERMSRV/server.example.com"]
        );

        let multimon = RdpLaunch { multimon: true, ..launch.clone() };
        assert_eq!(multimon.mstsc_args(), ["/v:server.example.com", "/multimon"]);

        // RDP is opened before DoubleClickKind, as in the first generation.
        let rdp_null = Favorite { double_click: DoubleClickKind::Null, ..rdp };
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
        assert_eq!(rdp.cmdkey_add_args(), None);
        assert_eq!(rdp.cmdkey_delete_args(), None);
        assert_eq!(rdp.wait_seconds(), 10);
        assert_eq!(rdp.mstsc_args(), ["/v:server"]);
    }
}