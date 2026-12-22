//! Automatic updates, in the shape the first PoitoMark used: GitHub
//! Releases `latest`, an exe asset plus a mandatory SHA-256 sidecar,
//! a check at every startup and then once per interval while
//! running, a skipped version that is not offered again, and a
//! temporary batch file that replaces the running exe and relaunches it. Nothing downloads before the user
//! approves, and a release without the checksum asset is never offered.

use std::fmt;
use std::path::{Path, PathBuf};

use windows::Win32::Storage::FileSystem::{
    GetFileVersionInfoSizeW, GetFileVersionInfoW, VerQueryValueW,
};
use windows::core::{HSTRING, w};

use crate::log;
use crate::net::{Expect, Net};

pub const CURRENT_VERSION: &str = env!("CARGO_PKG_VERSION");
const LATEST_API: &str = "https://api.github.com/repos/Samek86/ScrollPocket2/releases/latest";
const EXE_ASSET: &str = "ScrollPocket2.exe";
const CHECKSUM_ASSET: &str = "ScrollPocket2.exe.sha256";

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct Version {
    pub major: u64,
    pub minor: u64,
    pub patch: u64,
}

impl Version {
    /// `v1.2.3`, `1.2.3`, or a file version `1.2.3.0`. Prerelease and
    /// build suffixes are refused: only stable releases update.
    pub fn parse(text: &str) -> Option<Version> {
        let text = text.trim();
        let text = text.strip_prefix(['v', 'V']).unwrap_or(text);
        if text.contains(['-', '+']) {
            return None;
        }
        let mut parts = text.split('.');
        let major = parts.next()?.parse().ok()?;
        let minor = parts.next()?.parse().ok()?;
        let patch = parts.next()?.parse().ok()?;
        match parts.next() {
            None => {}
            Some(fourth) if fourth.parse::<u64>().ok() == Some(0) && parts.next().is_none() => {}
            _ => return None,
        }
        Some(Version {
            major,
            minor,
            patch,
        })
    }

    pub fn current() -> Version {
        Version::parse(CURRENT_VERSION).unwrap_or(Version {
            major: 0,
            minor: 0,
            patch: 0,
        })
    }
}

impl fmt::Display for Version {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}.{}.{}", self.major, self.minor, self.patch)
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ReleaseInfo {
    pub version: Version,
    pub tag: String,
    pub name: String,
    pub notes: String,
    pub html_url: String,
    pub exe_url: String,
    pub exe_size: u64,
    pub checksum_url: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum CheckOutcome {
    UpToDate {
        latest: Version,
    },
    Available(Box<ReleaseInfo>),
    /// Offline, proxy sign-in, rate limit, or an answer that is not a
    /// usable stable release. Automatic checks stay silent.
    Failed,
}

/// A skipped version is not offered again automatically; a manual
/// check always reports, and a newer version is offered at once.
pub fn should_notify(release: &ReleaseInfo, skipped_version: &str, manual: bool) -> bool {
    if manual {
        return true;
    }
    Version::parse(skipped_version) != Some(release.version)
}

/// The latest stable release from GitHub. Uses the system proxy and
/// certificate store through `Net`; every failure is `Failed`.
pub fn check_latest() -> CheckOutcome {
    let Ok(net) = Net::new() else {
        return CheckOutcome::Failed;
    };
    match net.fetch(LATEST_API, "api.github.com", Expect::Json) {
        Ok(answer) => parse_latest_release(&answer.body, Version::current()),
        Err(e) => {
            log::debug(&format!("update check: {e:?}"));
            CheckOutcome::Failed
        }
    }
}

/// Parses a GitHub `releases/latest` answer. Both assets must exist
/// with allowed URLs, or the release is not offered at all.
pub fn parse_latest_release(body: &str, current: Version) -> CheckOutcome {
    let Ok(value) = serde_json::from_str::<serde_json::Value>(body) else {
        return CheckOutcome::Failed;
    };
    if value["draft"].as_bool() == Some(true) || value["prerelease"].as_bool() == Some(true) {
        return CheckOutcome::Failed;
    }
    let Some(tag) = value["tag_name"].as_str() else {
        return CheckOutcome::Failed;
    };
    let Some(version) = Version::parse(tag) else {
        return CheckOutcome::Failed;
    };
    if version <= current {
        return CheckOutcome::UpToDate { latest: version };
    }
    let html_url = value["html_url"].as_str().unwrap_or_default();
    if !html_url.starts_with("https://github.com/Samek86/ScrollPocket2/releases/") {
        return CheckOutcome::Failed;
    }
    let assets = value["assets"].as_array().cloned().unwrap_or_default();
    let asset = |name: &str| {
        assets
            .iter()
            .find(|a| a["name"].as_str() == Some(name))
            .and_then(|a| {
                let url = a["browser_download_url"].as_str()?;
                allowed_asset_url(url).then(|| (url.to_string(), a["size"].as_u64().unwrap_or(0)))
            })
    };
    let (Some((exe_url, exe_size)), Some((checksum_url, _))) =
        (asset(EXE_ASSET), asset(CHECKSUM_ASSET))
    else {
        return CheckOutcome::Failed;
    };
    CheckOutcome::Available(Box::new(ReleaseInfo {
        version,
        tag: tag.to_string(),
        name: value["name"].as_str().unwrap_or_default().to_string(),
        notes: value["body"].as_str().unwrap_or_default().to_string(),
        html_url: html_url.to_string(),
        exe_url,
        exe_size,
        checksum_url,
    }))
}

/// The first download URL must be this repository's release asset on
/// github.com. Redirect targets are checked by content instead: size,
/// MZ header, SHA-256 and the exe's own version must all agree.
fn allowed_asset_url(url: &str) -> bool {
    url.starts_with("https://github.com/Samek86/ScrollPocket2/releases/download/")
}

/// PoitoMark's host rule for download URLs.
fn allowed_github_host(url: &str) -> bool {
    let Some(rest) = url.strip_prefix("https://") else {
        return false;
    };
    let host = rest.split(['/', '?', '#']).next().unwrap_or_default();
    let host = host.rsplit('@').next().unwrap_or_default();
    let host = host
        .split(':')
        .next()
        .unwrap_or_default()
        .to_ascii_lowercase();
    host == "github.com"
        || host.ends_with(".github.com")
        || host == "objects.githubusercontent.com"
        || host.ends_with(".githubusercontent.com")
}

/// A checksum sidecar: 64 hex digits, optionally followed by the exe
/// name (`"<hex>  ScrollPocket2.exe"`, as the release workflow writes).
pub fn parse_checksum(text: &str) -> Option<String> {
    let mut parts = text.split_whitespace();
    let hex = parts.next()?;
    if hex.len() != 64 || !hex.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    match parts.next() {
        None => {}
        Some(name) if name.trim_start_matches('*') == EXE_ASSET && parts.next().is_none() => {}
        _ => return None,
    }
    Some(hex.to_ascii_lowercase())
}

pub fn sha256_hex(bytes: &[u8]) -> String {
    sha256(bytes).iter().map(|b| format!("{b:02x}")).collect()
}

/// Everything that can be checked before the file lands on disk.
pub fn verify_download(
    bytes: &[u8],
    release: &ReleaseInfo,
    checksum_text: Option<&str>,
) -> Result<(), String> {
    if bytes.is_empty() {
        return Err("downloaded file is empty".into());
    }
    if !bytes.starts_with(b"MZ") {
        return Err("downloaded file is not an exe".into());
    }
    if release.exe_size != 0 && bytes.len() as u64 != release.exe_size {
        return Err("downloaded file size does not match the release".into());
    }
    let Some(checksum_text) = checksum_text else {
        return Err("release has no SHA-256 checksum".into());
    };
    let Some(expected) = parse_checksum(checksum_text) else {
        return Err("SHA-256 checksum could not be read".into());
    };
    if sha256_hex(bytes) != expected {
        return Err("SHA-256 checksum does not match".into());
    }
    Ok(())
}

/// Downloads the exe and its checksum, verifies both, writes the exe
/// to `target`, and checks its FileVersion/ProductVersion. The target
/// is removed again on any failure.
pub fn download_and_verify(release: &ReleaseInfo, target: &Path) -> Result<(), String> {
    if !allowed_asset_url(&release.exe_url) || !allowed_asset_url(&release.checksum_url) {
        return Err("download URL is not allowed".into());
    }
    let net = Net::new().map_err(|e| format!("network unavailable: {e}"))?;
    let checksum_bytes = net
        .bytes(&release.checksum_url)
        .map_err(|e| format!("checksum download failed: {e}"))?
        .ok_or("checksum download failed")?;
    let checksum_text = String::from_utf8_lossy(&checksum_bytes).into_owned();
    // GitHub redirects asset downloads to its storage hosts, so the
    // plain byte fetch is used and the content checks decide.
    let bytes = net
        .bytes(&release.exe_url)
        .map_err(|e| format!("download failed: {e}"))?
        .ok_or("download failed")?;
    verify_download(&bytes, release, Some(&checksum_text))?;
    if let Some(parent) = target.parent() {
        std::fs::create_dir_all(parent).map_err(|e| format!("cannot write update: {e}"))?;
    }
    let temp = target.with_extension("exe.downloading");
    let write = std::fs::write(&temp, &bytes).and_then(|()| {
        std::fs::rename(&temp, target).or_else(|_| std::fs::copy(&temp, target).map(|_| ()))
    });
    if let Err(e) = write {
        let _ = std::fs::remove_file(&temp);
        return Err(format!("cannot write update: {e}"));
    }
    let _ = std::fs::remove_file(&temp);
    if let Err(e) = verify_exe_version(target, release.version) {
        let _ = std::fs::remove_file(target);
        return Err(e);
    }
    Ok(())
}

/// The exe's FileVersion and ProductVersion must both be `expected`.
pub fn verify_exe_version(path: &Path, expected: Version) -> Result<(), String> {
    for name in ["FileVersion", "ProductVersion"] {
        match exe_version_string(path, name).and_then(|s| Version::parse(&s)) {
            Some(version) if version == expected => {}
            _ => return Err(format!("downloaded exe {name} is not {expected}")),
        }
    }
    Ok(())
}

fn exe_version_string(path: &Path, name: &str) -> Option<String> {
    let p = HSTRING::from(path.as_os_str());
    let size = unsafe { GetFileVersionInfoSizeW(&p, None) };
    if size == 0 {
        return None;
    }
    let mut data = vec![0u8; size as usize];
    unsafe { GetFileVersionInfoW(&p, None, size, data.as_mut_ptr().cast()) }.ok()?;
    let block = data.as_ptr() as *const std::ffi::c_void;
    let mut ptr: *mut std::ffi::c_void = std::ptr::null_mut();
    let mut len = 0u32;
    let lang =
        if unsafe { VerQueryValueW(block, w!("\\VarFileInfo\\Translation"), &mut ptr, &mut len) }
            .as_bool()
            && len >= 4
        {
            let pair = unsafe { std::slice::from_raw_parts(ptr as *const u16, 2) };
            format!("{:04x}{:04x}", pair[0], pair[1])
        } else {
            "040904b0".to_string()
        };
    let sub = HSTRING::from(format!("\\StringFileInfo\\{lang}\\{name}"));
    if !unsafe { VerQueryValueW(block, &sub, &mut ptr, &mut len) }.as_bool() || len == 0 {
        return None;
    }
    let text = unsafe { std::slice::from_raw_parts(ptr as *const u16, len as usize) };
    let s = String::from_utf16_lossy(text.split(|c| *c == 0).next()?)
        .trim()
        .to_string();
    (!s.is_empty()).then_some(s)
}

/// Whether the folder the running exe lives in can be written to
/// (PoitoMark's probe file). Returns that folder.
pub fn can_write_to_install_dir() -> Result<PathBuf, String> {
    let exe = std::env::current_exe().map_err(|e| format!("current exe unknown: {e}"))?;
    let dir = exe
        .parent()
        .map(Path::to_path_buf)
        .ok_or("current exe has no folder")?;
    let probe = dir.join(format!(".scrollpocket2_write_probe_{}", std::process::id()));
    let result = std::fs::write(&probe, b"ok");
    let _ = std::fs::remove_file(&probe);
    result.map_err(|e| format!("install folder is not writable: {e}"))?;
    Ok(dir)
}

/// Starts the replace batch and returns; the caller quits the app so
/// the batch can copy over the exe and relaunch it.
pub fn start_replace_and_relaunch(downloaded: &Path) -> Result<(), String> {
    if !downloaded.is_file() {
        return Err("downloaded update is missing".into());
    }
    let current = std::env::current_exe().map_err(|e| format!("current exe unknown: {e}"))?;
    let dir = can_write_to_install_dir()?;
    let dest = dir.join(EXE_ASSET);
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis())
        .unwrap_or(0);
    let bat = std::env::temp_dir().join(format!(
        "ScrollPocket2_Update_{}_{}.bat",
        std::process::id(),
        stamp
    ));
    let text = build_replace_bat(&current, &dest, downloaded, &bat);
    std::fs::write(&bat, text).map_err(|e| format!("cannot write update script: {e}"))?;
    std::process::Command::new("cmd")
        .args(["/C", &bat.to_string_lossy()])
        .spawn()
        .map_err(|e| format!("cannot start update script: {e}"))?;
    Ok(())
}

/// The replace batch: wait for this process to end, copy the new exe
/// into place, and only then relaunch. A failed copy relaunches the
/// old exe instead. When the running exe has another name, the old
/// file is deleted after a successful copy (PoitoMark's rule). A
/// name that differs only in case is renamed, because copying over
/// it would keep the old capitalisation on disk.
pub fn build_replace_bat(
    current_exe: &Path,
    dest_exe: &Path,
    downloaded: &Path,
    bat_path: &Path,
) -> String {
    let q = |p: &Path| escape_bat_path(&p.to_string_lossy());
    let (current, dest, downloaded, bat) =
        (q(current_exe), q(dest_exe), q(downloaded), q(bat_path));
    let current_name = current_exe.file_name().map(|name| name.to_string_lossy());
    let same_dest = current_name
        .as_deref()
        .is_some_and(|name| name.eq_ignore_ascii_case(EXE_ASSET));
    let case_only = same_dest && current_name.as_deref() != Some(EXE_ASSET);
    let mut text = String::new();
    text.push_str("@ECHO OFF\r\n");
    text.push_str("chcp 65001 > nul\r\n");
    // Give the app time to quit and release the exe.
    text.push_str("ping -n 6 127.0.0.1 > nul\r\n");
    text.push_str(&format!("copy /Y \"{downloaded}\" \"{dest}\" > nul\r\n"));
    text.push_str("if errorlevel 1 (\r\n");
    text.push_str(&format!("  start \"\" \"{current}\"\r\n"));
    text.push_str(&format!("  del \"{bat}\"\r\n"));
    text.push_str("  exit /b 1\r\n");
    text.push_str(")\r\n");
    if case_only {
        // Windows keeps the existing name's case on copy; a case-only
        // rename is what fixes the displayed name. If it fails, the
        // exe still launches under the old case.
        text.push_str(&format!("ren \"{dest}\" \"{EXE_ASSET}\" > nul 2>&1\r\n"));
    } else if !same_dest {
        text.push_str(&format!("if exist \"{current}\" del /F \"{current}\"\r\n"));
    }
    text.push_str(&format!("start \"\" \"{dest}\"\r\n"));
    text.push_str(&format!("del \"{bat}\"\r\n"));
    text
}

/// A path inside a quoted batch string: `%` would start a variable.
fn escape_bat_path(path: &str) -> String {
    path.replace('%', "%%").replace('"', "")
}

/// SHA-256 (FIPS 180-4), so no new dependency is needed for one hash.
fn sha256(input: &[u8]) -> [u8; 32] {
    const K: [u32; 64] = [
        0x428a2f98, 0x71374491, 0xb5c0fbcf, 0xe9b5dba5, 0x3956c25b, 0x59f111f1, 0x923f82a4,
        0xab1c5ed5, 0xd807aa98, 0x12835b01, 0x243185be, 0x550c7dc3, 0x72be5d74, 0x80deb1fe,
        0x9bdc06a7, 0xc19bf174, 0xe49b69c1, 0xefbe4786, 0x0fc19dc6, 0x240ca1cc, 0x2de92c6f,
        0x4a7484aa, 0x5cb0a9dc, 0x76f988da, 0x983e5152, 0xa831c66d, 0xb00327c8, 0xbf597fc7,
        0xc6e00bf3, 0xd5a79147, 0x06ca6351, 0x14292967, 0x27b70a85, 0x2e1b2138, 0x4d2c6dfc,
        0x53380d13, 0x650a7354, 0x766a0abb, 0x81c2c92e, 0x92722c85, 0xa2bfe8a1, 0xa81a664b,
        0xc24b8b70, 0xc76c51a3, 0xd192e819, 0xd6990624, 0xf40e3585, 0x106aa070, 0x19a4c116,
        0x1e376c08, 0x2748774c, 0x34b0bcb5, 0x391c0cb3, 0x4ed8aa4a, 0x5b9cca4f, 0x682e6ff3,
        0x748f82ee, 0x78a5636f, 0x84c87814, 0x8cc70208, 0x90befffa, 0xa4506ceb, 0xbef9a3f7,
        0xc67178f2,
    ];
    let mut h: [u32; 8] = [
        0x6a09e667, 0xbb67ae85, 0x3c6ef372, 0xa54ff53a, 0x510e527f, 0x9b05688c, 0x1f83d9ab,
        0x5be0cd19,
    ];
    let bit_len = (input.len() as u64).wrapping_mul(8);
    let mut msg = input.to_vec();
    msg.push(0x80);
    while msg.len() % 64 != 56 {
        msg.push(0);
    }
    msg.extend_from_slice(&bit_len.to_be_bytes());
    for chunk in msg.chunks_exact(64) {
        let mut w = [0u32; 64];
        for i in 0..16 {
            w[i] = u32::from_be_bytes([
                chunk[i * 4],
                chunk[i * 4 + 1],
                chunk[i * 4 + 2],
                chunk[i * 4 + 3],
            ]);
        }
        for i in 16..64 {
            let s0 = w[i - 15].rotate_right(7) ^ w[i - 15].rotate_right(18) ^ (w[i - 15] >> 3);
            let s1 = w[i - 2].rotate_right(17) ^ w[i - 2].rotate_right(19) ^ (w[i - 2] >> 10);
            w[i] = w[i - 16]
                .wrapping_add(s0)
                .wrapping_add(w[i - 7])
                .wrapping_add(s1);
        }
        let (mut a, mut b, mut c, mut d, mut e, mut f, mut g, mut hh) =
            (h[0], h[1], h[2], h[3], h[4], h[5], h[6], h[7]);
        for i in 0..64 {
            let s1 = e.rotate_right(6) ^ e.rotate_right(11) ^ e.rotate_right(25);
            let ch = (e & f) ^ ((!e) & g);
            let t1 = hh
                .wrapping_add(s1)
                .wrapping_add(ch)
                .wrapping_add(K[i])
                .wrapping_add(w[i]);
            let s0 = a.rotate_right(2) ^ a.rotate_right(13) ^ a.rotate_right(22);
            let maj = (a & b) ^ (a & c) ^ (b & c);
            let t2 = s0.wrapping_add(maj);
            hh = g;
            g = f;
            f = e;
            e = d.wrapping_add(t1);
            d = c;
            c = b;
            b = a;
            a = t1.wrapping_add(t2);
        }
        for (slot, value) in h.iter_mut().zip([a, b, c, d, e, f, g, hh]) {
            *slot = slot.wrapping_add(value);
        }
    }
    let mut out = [0u8; 32];
    for (i, value) in h.iter().enumerate() {
        out[i * 4..i * 4 + 4].copy_from_slice(&value.to_be_bytes());
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn release() -> ReleaseInfo {
        ReleaseInfo {
            version: Version::parse("0.2.0").unwrap(),
            tag: "v0.2.0".into(),
            name: "ScrollPocket2 v0.2.0".into(),
            notes: "notes".into(),
            html_url: "https://github.com/Samek86/ScrollPocket2/releases/tag/v0.2.0".into(),
            exe_url:
                "https://github.com/Samek86/ScrollPocket2/releases/download/v0.2.0/ScrollPocket2.exe"
                    .into(),
            exe_size: 4,
            checksum_url:
                "https://github.com/Samek86/ScrollPocket2/releases/download/v0.2.0/ScrollPocket2.exe.sha256"
                    .into(),
        }
    }

    fn latest_json(tag: &str, assets: &str, extra: &str) -> String {
        format!(
            r#"{{"tag_name":"{tag}","name":"ScrollPocket2 {tag}","body":"notes","html_url":"https://github.com/Samek86/ScrollPocket2/releases/tag/{tag}","draft":false,"prerelease":false{extra},"assets":[{assets}]}}"#
        )
    }

    const ASSETS: &str = r#"{"name":"ScrollPocket2.exe","browser_download_url":"https://github.com/Samek86/ScrollPocket2/releases/download/v0.2.0/ScrollPocket2.exe","size":123},{"name":"ScrollPocket2.exe.sha256","browser_download_url":"https://github.com/Samek86/ScrollPocket2/releases/download/v0.2.0/ScrollPocket2.exe.sha256","size":85}"#;

    #[test]
    fn versions_parse_and_compare() {
        assert_eq!(Version::parse("v0.1.1"), Version::parse("0.1.1.0"));
        assert!(Version::parse("0.2.0").unwrap() > Version::parse("0.1.9").unwrap());
        assert_eq!(Version::parse("v0.2.0-beta.1"), None);
        assert_eq!(Version::parse("0.2"), None);
        assert_eq!(Version::parse("0.2.0.1"), None);
        assert_eq!(Version::current().to_string(), CURRENT_VERSION);
    }

    #[test]
    fn latest_release_needs_both_assets() {
        let current = Version::parse("0.1.1").unwrap();
        match parse_latest_release(&latest_json("v0.2.0", ASSETS, ""), current) {
            CheckOutcome::Available(release) => {
                assert_eq!(release.version.to_string(), "0.2.0");
                assert_eq!(release.exe_size, 123);
                assert!(release.checksum_url.ends_with(".sha256"));
            }
            other => panic!("expected Available, got {other:?}"),
        }
        // No checksum sidecar: never offered (PoitoMark's rule).
        let exe_only = r#"{"name":"ScrollPocket2.exe","browser_download_url":"https://github.com/Samek86/ScrollPocket2/releases/download/v0.2.0/ScrollPocket2.exe","size":123}"#;
        assert_eq!(
            parse_latest_release(&latest_json("v0.2.0", exe_only, ""), current),
            CheckOutcome::Failed
        );
        // A foreign download URL is refused.
        let foreign = ASSETS.replace("github.com/Samek86", "evil.example/Samek86");
        assert_eq!(
            parse_latest_release(&latest_json("v0.2.0", &foreign, ""), current),
            CheckOutcome::Failed
        );
        // Same or older version, prerelease and draft are not offered.
        assert_eq!(
            parse_latest_release(&latest_json("v0.1.1", ASSETS, ""), current),
            CheckOutcome::UpToDate { latest: current }
        );
        let pre = latest_json("v0.2.0", ASSETS, "")
            .replace("\"prerelease\":false", "\"prerelease\":true");
        assert_eq!(parse_latest_release(&pre, current), CheckOutcome::Failed);
        assert_eq!(
            parse_latest_release("not json", current),
            CheckOutcome::Failed
        );
    }

    #[test]
    fn skipped_version_is_not_offered_again() {
        let release = release();
        assert!(!should_notify(&release, "0.2.0", false));
        assert!(
            should_notify(&release, "0.2.0", true),
            "manual always reports"
        );
        assert!(
            should_notify(&release, "0.1.9", false),
            "a newer version is offered"
        );
        assert!(should_notify(&release, "", false));
    }

    #[test]
    fn sha256_matches_known_vectors() {
        assert_eq!(
            sha256_hex(b""),
            "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855"
        );
        assert_eq!(
            sha256_hex(b"abc"),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
        assert_eq!(
            sha256_hex(&vec![b'a'; 1_000_000]),
            "cdc76e5c9914fb9281a1c7e284d73e67f1809a48a497200e046d39ccc7112cd0"
        );
    }

    #[test]
    fn downloads_must_be_a_verified_exe() {
        let release = release();
        let bytes = b"MZ\x90\x00";
        let good = format!("{}  ScrollPocket2.exe", sha256_hex(bytes));
        assert!(verify_download(bytes, &release, Some(&good)).is_ok());
        assert!(verify_download(b"", &release, Some(&good)).is_err());
        assert!(verify_download(b"<html>sign in</html>", &release, Some(&good)).is_err());
        assert!(
            verify_download(bytes, &release, None).is_err(),
            "checksum is mandatory"
        );
        let wrong = format!("{}  ScrollPocket2.exe", sha256_hex(b"MZxx"));
        assert!(verify_download(bytes, &release, Some(&wrong)).is_err());
        let mut sized = release.clone();
        sized.exe_size = 99;
        assert!(verify_download(bytes, &sized, Some(&good)).is_err());
        assert_eq!(parse_checksum(&good), Some(sha256_hex(bytes)));
        assert_eq!(
            parse_checksum(&format!("{}  other.exe", sha256_hex(bytes))),
            None
        );
        assert_eq!(parse_checksum("xyz"), None);
    }

    #[test]
    fn github_hosts_follow_poitomarks_rule() {
        assert!(allowed_github_host("https://github.com/a/b"));
        assert!(allowed_github_host(
            "https://objects.githubusercontent.com/a"
        ));
        assert!(!allowed_github_host("https://github.com.evil.example/a"));
        assert!(!allowed_github_host("http://github.com/a"));
    }

    #[test]
    fn replace_batch_copies_then_relaunches() {
        let bat = build_replace_bat(
            Path::new(r"C:\Apps\ScrollPocket2.exe"),
            Path::new(r"C:\Apps\ScrollPocket2.exe"),
            Path::new(r"C:\Cache\updates\ScrollPocket2_0.2.0.exe"),
            Path::new(r"C:\Temp\ScrollPocket2_Update_1_2.bat"),
        );
        assert!(bat.contains("copy /Y"));
        assert!(bat.contains("if errorlevel 1"));
        assert!(bat.contains("start \"\" \"C:\\Apps\\ScrollPocket2.exe\""));
        assert!(!bat.contains("del /F"), "same name keeps the old file path");
        // A differently named exe is deleted only after a good copy.
        let renamed = build_replace_bat(
            Path::new(r"C:\Apps\old-name.exe"),
            Path::new(r"C:\Apps\ScrollPocket2.exe"),
            Path::new(r"D:\100%\new.exe"),
            Path::new(r"C:\Temp\u.bat"),
        );
        assert!(renamed.contains("del /F \"C:\\Apps\\old-name.exe\""));
        assert!(renamed.contains(r"D:\100%%\new.exe"), "% is escaped");
        assert!(
            renamed.find("copy /Y").unwrap() < renamed.find("del /F").unwrap(),
            "delete happens after the copy"
        );
        // A lowercase exe is the same file on Windows, so it is not
        // deleted; a case-only rename fixes the displayed name.
        let lowercase = build_replace_bat(
            Path::new(r"C:\Apps\scrollpocket2.exe"),
            Path::new(r"C:\Apps\ScrollPocket2.exe"),
            Path::new(r"C:\Cache\updates\ScrollPocket2_0.2.0.exe"),
            Path::new(r"C:\Temp\u.bat"),
        );
        assert!(lowercase.contains("ren \"C:\\Apps\\ScrollPocket2.exe\" \"ScrollPocket2.exe\""));
        assert!(
            !lowercase.contains("del /F"),
            "same file, only the case changes"
        );
    }
}
