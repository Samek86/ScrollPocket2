//! 設定・ユーザーデータ・キャッシュの保存先を一箇所で決める。
//!
//! 通常は `%APPDATA%\ScrollPocket2` と `%LOCALAPPDATA%\ScrollPocket2` を
//! 使う。exe の隣に `portable.txt` がある場合だけ、従来どおり exe の隣の
//! `data` を使う。将来の初代 ScrollPocket 互換フォルダも、このルートの
//! 下に置けるようにする。

use std::ffi::OsString;
use std::io;
use std::path::{Path, PathBuf};

use crate::log;

/// Roaming / Local の両方で使うアプリ名。
pub const APP_FOLDER: &str = "ScrollPocket2";
/// これが exe の隣にある時だけポータブルモードになる。
pub const PORTABLE_MARKER: &str = "portable.txt";
const LEGACY_DATA: &str = "data";
const CACHE_IN_PORTABLE: &str = "cache";

/// 実際に使う保存先一式。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StorageRoots {
    pub data: PathBuf,
    pub cache: PathBuf,
    pub portable: bool,
}

fn env_value(name: &str) -> Option<OsString> {
    std::env::var_os(name).filter(|value| !value.is_empty())
}

fn env_path(env: &impl Fn(&str) -> Option<OsString>, name: &str) -> Option<PathBuf> {
    env(name).filter(|value| !value.is_empty()).map(PathBuf::from)
}

fn home_from(env: &impl Fn(&str) -> Option<OsString>) -> Option<PathBuf> {
    env_path(env, "USERPROFILE").or_else(|| env_path(env, "HOME"))
}

fn app_folder(base: Option<PathBuf>) -> Option<PathBuf> {
    base.map(|dir| dir.join(APP_FOLDER))
}

/// 環境変数と exe の場所から保存先を決める。副作用はない。
fn resolve_from(exe_dir: &Path, env: impl Fn(&str) -> Option<OsString>) -> StorageRoots {
    if exe_dir.join(PORTABLE_MARKER).exists() {
        let data = exe_dir.join(LEGACY_DATA);
        return StorageRoots { cache: data.join(CACHE_IN_PORTABLE), data, portable: true };
    }

    let home = home_from(&env);
    let roaming = app_folder(env_path(&env, "APPDATA").or_else(|| {
        home.as_ref().map(|h| h.join("AppData").join("Roaming"))
    }));
    let local = app_folder(env_path(&env, "LOCALAPPDATA").or_else(|| {
        home.as_ref().map(|h| h.join("AppData").join("Local"))
    }));

    let data = roaming.unwrap_or_else(|| exe_dir.join(LEGACY_DATA));
    let cache = local.unwrap_or_else(|| exe_dir.join(LEGACY_DATA).join(CACHE_IN_PORTABLE));
    StorageRoots { data, cache, portable: false }
}

fn current_exe_dir() -> PathBuf {
    std::env::current_exe()
        .ok()
        .and_then(|exe| exe.parent().map(Path::to_path_buf))
        .unwrap_or_else(|| PathBuf::from("."))
}

/// 実行中の exe に対応する保存先。
pub fn roots() -> StorageRoots {
    resolve_from(&current_exe_dir(), env_value)
}

/// アンインストールなど、実行中ではない exe の保存先を求めたい時に使う。
pub fn roots_for_exe_dir(exe_dir: &Path) -> StorageRoots {
    resolve_from(exe_dir, env_value)
}

fn made(dir: PathBuf) -> PathBuf {
    let _ = std::fs::create_dir_all(&dir);
    dir
}

/// 設定とユーザーデータのルート。無ければ作る。
pub fn data_dir() -> PathBuf {
    made(roots().data)
}

/// 再生成できるもののルート。無ければ作る。
pub fn cache_dir() -> PathBuf {
    made(roots().cache)
}

pub fn config_path() -> PathBuf {
    data_dir().join("config.toml")
}

fn has_entries(dir: &Path) -> io::Result<bool> {
    match std::fs::read_dir(dir) {
        Ok(mut entries) => Ok(entries.next().is_some()),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(false),
        Err(e) => Err(e),
    }
}

fn is_empty_or_missing(dir: &Path) -> io::Result<bool> {
    match std::fs::read_dir(dir) {
        Ok(mut entries) => Ok(entries.next().is_none()),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(true),
        Err(e) => Err(e),
    }
}

fn copy_contents(from: &Path, to: &Path) -> io::Result<usize> {
    std::fs::create_dir_all(to)?;
    let mut copied = 0;
    for entry in std::fs::read_dir(from)? {
        let entry = entry?;
        let source = entry.path();
        let dest = to.join(entry.file_name());
        let kind = entry.file_type()?;
        if kind.is_dir() {
            copied += copy_contents(&source, &dest)?;
        } else if kind.is_file() {
            std::fs::copy(&source, &dest)?;
            copied += 1;
        } else {
            // ジャンクションやシンボリックリンクをたどると、外のデータを
            // 巻き込んだり循環したりする。通常のファイルだけを移す。
            log::debug(&format!("data migration: skipped {}", source.display()));
        }
    }
    Ok(copied)
}

/// AppData 側が空で、旧 `data` に中身がある時だけコピーする。
/// 返り値はコピーしたファイル数。元フォルダは消さない。
fn migrate_if_needed(legacy: &Path, app_data: &Path) -> io::Result<usize> {
    if !has_entries(legacy)? || !is_empty_or_missing(app_data)? {
        return Ok(0);
    }
    copy_contents(legacy, app_data)
}

/// 起動時に一度だけ呼ぶ。ポータブルモードでは何もしない。
pub fn migrate_legacy_data() {
    let exe_dir = current_exe_dir();
    let roots = resolve_from(&exe_dir, env_value);
    if roots.portable {
        log::debug("data migration: portable mode; skipped");
        return;
    }

    let legacy = exe_dir.join(LEGACY_DATA);
    match migrate_if_needed(&legacy, &roots.data) {
        Ok(0) => {}
        Ok(files) => log::debug(&format!(
            "data migration: copied {files} files from {} to {}",
            legacy.display(),
            roots.data.display()
        )),
        Err(e) => log::debug(&format!(
            "data migration: {} to {} failed: {e}",
            legacy.display(),
            roots.data.display()
        )),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_dir(label: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "scrollpocket2-storage-{label}-{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn env<'a>(pairs: &'a [(&'a str, &'a str)]) -> impl Fn(&str) -> Option<OsString> + 'a {
        move |name| {
            pairs
                .iter()
                .find(|(key, _)| *key == name)
                .map(|(_, value)| OsString::from(value))
        }
    }

    #[test]
    fn roaming_and_local_appdata_hold_data_and_cache() {
        let exe = Path::new(r"D:\Apps\ScrollPocket2");
        let roots = resolve_from(
            exe,
            env(&[
                ("APPDATA", r"C:\Users\me\AppData\Roaming"),
                ("LOCALAPPDATA", r"C:\Users\me\AppData\Local"),
            ]),
        );
        assert!(!roots.portable);
        assert_eq!(
            roots.data,
            Path::new(r"C:\Users\me\AppData\Roaming").join(APP_FOLDER)
        );
        assert_eq!(
            roots.cache,
            Path::new(r"C:\Users\me\AppData\Local").join(APP_FOLDER)
        );
    }

    #[test]
    fn portable_marker_keeps_everything_beside_the_exe() {
        let dir = temp_dir("portable");
        std::fs::write(dir.join(PORTABLE_MARKER), "").unwrap();
        let roots = resolve_from(
            &dir,
            env(&[
                ("APPDATA", r"C:\Users\me\AppData\Roaming"),
                ("LOCALAPPDATA", r"C:\Users\me\AppData\Local"),
            ]),
        );
        assert!(roots.portable);
        assert_eq!(roots.data, dir.join("data"));
        assert_eq!(roots.cache, dir.join("data").join("cache"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn missing_appdata_falls_back_to_the_user_profile() {
        let exe = Path::new(r"D:\Apps\ScrollPocket2");
        let roots = resolve_from(exe, env(&[("USERPROFILE", r"C:\Users\me")]));
        let home = Path::new(r"C:\Users\me");
        assert_eq!(
            roots.data,
            home.join("AppData").join("Roaming").join(APP_FOLDER)
        );
        assert_eq!(
            roots.cache,
            home.join("AppData").join("Local").join(APP_FOLDER)
        );
    }

    #[test]
    fn missing_environment_falls_back_to_the_exe_folder() {
        let exe = Path::new(r"D:\Apps\ScrollPocket2");
        let roots = resolve_from(exe, env(&[]));
        assert_eq!(roots.data, exe.join("data"));
        assert_eq!(roots.cache, exe.join("data").join("cache"));
    }

    #[test]
    fn empty_appdata_variables_are_treated_as_missing() {
        let exe = Path::new(r"D:\Apps\ScrollPocket2");
        let roots = resolve_from(
            exe,
            env(&[
                ("APPDATA", ""),
                ("LOCALAPPDATA", ""),
                ("USERPROFILE", r"C:\Users\me"),
            ]),
        );
        let home = Path::new(r"C:\Users\me");
        assert_eq!(
            roots.data,
            home.join("AppData").join("Roaming").join(APP_FOLDER)
        );
        assert_eq!(
            roots.cache,
            home.join("AppData").join("Local").join(APP_FOLDER)
        );
    }

    #[test]
    fn migration_copies_old_data_once_and_keeps_the_original() {
        let base = temp_dir("migrate");
        let legacy = base.join("data");
        let app_data = base.join("roaming").join(APP_FOLDER);
        std::fs::create_dir_all(legacy.join("clipboard").join("images")).unwrap();
        std::fs::write(legacy.join("config.toml"), "theme = \"glass\"").unwrap();
        std::fs::write(legacy.join("clipboard").join("images").join("1.png"), b"png").unwrap();

        assert_eq!(migrate_if_needed(&legacy, &app_data).unwrap(), 2);
        assert_eq!(
            std::fs::read_to_string(app_data.join("config.toml")).unwrap(),
            "theme = \"glass\""
        );
        assert_eq!(
            std::fs::read(app_data.join("clipboard").join("images").join("1.png")).unwrap(),
            b"png"
        );
        assert!(legacy.join("config.toml").is_file());

        std::fs::write(app_data.join("config.toml"), "changed").unwrap();
        assert_eq!(migrate_if_needed(&legacy, &app_data).unwrap(), 0);
        assert_eq!(
            std::fs::read_to_string(app_data.join("config.toml")).unwrap(),
            "changed"
        );
        let _ = std::fs::remove_dir_all(&base);
    }
}