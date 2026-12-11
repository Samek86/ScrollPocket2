//! 初代 ScrollPocket のバックアップフォルダーと実データを取り込む。
//!
//! YAML の中身は解釈せず、ファイルとして `data_root` 配下へ引き継ぐ。
//! 取り込み前の `data_root` は `Backups\BeforeImport_<日時>` へ退避する。

use std::fs;
use std::io;
use std::path::{Path, PathBuf};

/// 初代の設定が入るフォルダー。
pub const CONFIG_DIR: &str = "Config";
/// 初代のお気に入りが入るフォルダー。
pub const FAVORITE_DIR: &str = "FavoriteData";
/// 初代のメモが入るフォルダー。
pub const MEMO_DIR: &str = "MemoVault";
/// 初代の付箋が入るフォルダー。
pub const STICKY_DIR: &str = "StickyNoteVault";
/// Config がない場合に設定の代わりとなるファイル。
pub const SETTING_FILE: &str = "ScrollPocketSetting.yaml";
/// バックアップフォルダーの印。
pub const MANIFEST_FILE: &str = "manifest.txt";
/// 退避先の親フォルダー名。
pub const BACKUP_DIR: &str = "Backups";
/// 退避フォルダー名の頭。
pub const BEFORE_IMPORT_PREFIX: &str = "BeforeImport_";

const PART_DIRS: [&str; 4] = [CONFIG_DIR, FAVORITE_DIR, MEMO_DIR, STICKY_DIR];

/// 取り込み元の種類。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SourceKind {
    /// manifest.txt を持つバックアップフォルダー。
    Backup,
    /// manifest.txt のない `%APPDATA%\ScrollPocket` などの実データ。
    LiveData,
}

/// フォルダー1つ分の有無とファイル数。
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ElementInfo {
    pub present: bool,
    pub files: usize,
}

/// 検証して分かった取り込み元の中身。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BackupInfo {
    pub root: PathBuf,
    pub source: SourceKind,
    pub has_manifest: bool,
    pub has_setting_yaml: bool,
    pub config: ElementInfo,
    pub favorite_data: ElementInfo,
    pub memo_vault: ElementInfo,
    pub sticky_note_vault: ElementInfo,
}

/// 検証の失敗理由。`validate_backup` の文字列とは別に、区別して扱える。
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum BackupError {
    NotFolder,
    MissingManifest,
    MissingConfig,
    MissingFavoriteData,
}

impl BackupError {
    /// ログやテスト用の短い識別子。
    pub const fn code(&self) -> &'static str {
        match self {
            BackupError::NotFolder => "not_folder",
            BackupError::MissingManifest => "missing_manifest",
            BackupError::MissingConfig => "missing_config",
            BackupError::MissingFavoriteData => "missing_favorite_data",
        }
    }

    pub const fn is_missing_manifest(&self) -> bool {
        matches!(self, BackupError::MissingManifest)
    }
}

impl std::fmt::Display for BackupError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            BackupError::NotFolder => "フォルダーが見つかりません",
            BackupError::MissingManifest => "manifest.txt がありません",
            BackupError::MissingConfig => {
                "Config フォルダーまたは ScrollPocketSetting.yaml がありません"
            }
            BackupError::MissingFavoriteData => "FavoriteData フォルダーがありません",
        })
    }
}

impl std::error::Error for BackupError {}

/// 取り込み結果。件数はコピーしたファイル数。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ImportReport {
    pub source: SourceKind,
    pub has_manifest: bool,
    /// 取り込み前の data_root を退避した場所。
    pub backup_dir: PathBuf,
    pub config_files: usize,
    pub favorite_files: usize,
    pub memo_files: usize,
    pub sticky_files: usize,
    pub setting_yaml: bool,
    pub total_files: usize,
}

/// バックアップフォルダーとして検証する。manifest.txt を必須とする。
pub fn validate_backup(path: impl AsRef<Path>) -> Result<BackupInfo, String> {
    validate_backup_detail(path).map_err(|e| e.to_string())
}

/// `validate_backup` と同じ判定を、区別できるエラーで行う。
pub fn validate_backup_detail(path: impl AsRef<Path>) -> Result<BackupInfo, BackupError> {
    inspect(path.as_ref(), false)
}

/// manifest.txt のない初代の実データとして検証する。
///
/// `%APPDATA%\ScrollPocket` は manifest.txt を持たないため、これを使う。
/// 他の条件（Config / FavoriteData）はバックアップと同じ。
pub fn validate_live_data(path: impl AsRef<Path>) -> Result<BackupInfo, String> {
    inspect(path.as_ref(), true).map_err(|e| e.to_string())
}

/// 取り込み元として検証する。manifest.txt がなければ実データとして扱う。
fn validate_source(path: &Path) -> Result<BackupInfo, BackupError> {
    match inspect(path, false) {
        Err(BackupError::MissingManifest) => inspect(path, true),
        other => other,
    }
}

fn inspect(path: &Path, allow_missing_manifest: bool) -> Result<BackupInfo, BackupError> {
    if !fs::metadata(path).map(|m| m.is_dir()).unwrap_or(false) {
        return Err(BackupError::NotFolder);
    }
    let has_manifest = path.join(MANIFEST_FILE).is_file();
    if !has_manifest && !allow_missing_manifest {
        return Err(BackupError::MissingManifest);
    }
    let has_setting_yaml = path.join(SETTING_FILE).is_file();
    let config = element(&path.join(CONFIG_DIR));
    let favorite_data = element(&path.join(FAVORITE_DIR));
    let memo_vault = element(&path.join(MEMO_DIR));
    let sticky_note_vault = element(&path.join(STICKY_DIR));

    // Config は中身のあるフォルダーを「一式」とみなす。
    if !has_setting_yaml && !(config.present && config.files > 0) {
        return Err(BackupError::MissingConfig);
    }
    if !favorite_data.present {
        return Err(BackupError::MissingFavoriteData);
    }

    Ok(BackupInfo {
        root: path.to_path_buf(),
        source: if has_manifest { SourceKind::Backup } else { SourceKind::LiveData },
        has_manifest,
        has_setting_yaml,
        config,
        favorite_data,
        memo_vault,
        sticky_note_vault,
    })
}

fn element(path: &Path) -> ElementInfo {
    let mut info = ElementInfo::default();
    if fs::metadata(path).map(|m| m.is_dir()).unwrap_or(false) {
        info.present = true;
        count_files(path, &mut info.files);
    }
    info
}

/// シンボリックリンクやジャンクションはたどらない。
fn count_files(dir: &Path, count: &mut usize) {
    let Ok(entries) = fs::read_dir(dir) else { return };
    for entry in entries.flatten() {
        let path = entry.path();
        let Ok(meta) = fs::symlink_metadata(&path) else { continue };
        let kind = meta.file_type();
        if kind.is_symlink() {
            continue;
        }
        if kind.is_dir() {
            count_files(&path, count);
        } else if kind.is_file() {
            *count += 1;
        }
    }
}

/// バックアップを取り込む。失敗時は data_root を退避時点へ戻す。
pub fn import_backup(
    path: impl AsRef<Path>,
    data_root: impl AsRef<Path>,
) -> Result<ImportReport, String> {
    let path = path.as_ref();
    let data_root = data_root.as_ref();
    let info = validate_source(path).map_err(|e| e.to_string())?;

    // data_root の中へ data_root 自身を写すと際限なく入れ子になる。
    if same_path(path, data_root) || data_root.starts_with(path) {
        return Err("取り込み元がデータフォルダーと同じか、その上位フォルダーです".into());
    }

    fs::create_dir_all(data_root).map_err(|e| io_error("データフォルダーの作成", data_root, e))?;
    let backups = data_root.join(BACKUP_DIR);
    fs::create_dir_all(&backups).map_err(|e| io_error("退避フォルダーの作成", &backups, e))?;

    // 一時フォルダーも Backups の下。退避の写しからは Backups ごと除外する。
    let work = unique_new_dir(&backups, &format!(".import-{}-{}", timestamp(), std::process::id()))
        .map_err(|e| io_error("一時フォルダーの作成", &backups, e))?;
    let result = stage_and_apply(path, data_root, &backups, &work, &info);
    if result.is_err() {
        let _ = fs::remove_dir_all(&work);
    }
    result
}

fn stage_and_apply(
    source: &Path,
    data_root: &Path,
    backups: &Path,
    work: &Path,
    info: &BackupInfo,
) -> Result<ImportReport, String> {
    // 1. 現状を一時フォルダーへ写す。
    let snapshot = work.join("before");
    copy_snapshot(data_root, &snapshot).map_err(|e| io_error("現状の退避", data_root, e))?;

    // 2. 取り込むものも一時フォルダーへ写し、件数を数える。
    let incoming = work.join("incoming");
    fs::create_dir_all(&incoming).map_err(|e| io_error("一時フォルダーの作成", &incoming, e))?;
    let mut config_files = 0;
    let mut favorite_files = 0;
    let mut memo_files = 0;
    let mut sticky_files = 0;
    for name in PART_DIRS {
        let part = match name {
            CONFIG_DIR => &info.config,
            FAVORITE_DIR => &info.favorite_data,
            MEMO_DIR => &info.memo_vault,
            _ => &info.sticky_note_vault,
        };
        if !part.present {
            continue;
        }
        let copied = copy_tree_except(&source.join(name), &incoming.join(name), Some(work))
            .map_err(|e| io_error("取り込みファイルのコピー", &source.join(name), e))?;
        match name {
            CONFIG_DIR => config_files = copied,
            FAVORITE_DIR => favorite_files = copied,
            MEMO_DIR => memo_files = copied,
            _ => sticky_files = copied,
        }
    }
    if info.has_setting_yaml {
        fs::copy(source.join(SETTING_FILE), incoming.join(SETTING_FILE))
            .map_err(|e| io_error("設定ファイルのコピー", &source.join(SETTING_FILE), e))?;
    }

    // 3. 写し終えてから退避フォルダーを確定させる。
    let backup_dir = unused_path(backups, &format!("{BEFORE_IMPORT_PREFIX}{}", timestamp()));
    if let Err(e) = move_path(&snapshot, &backup_dir) {
        // コピー途中の退避フォルダーを残さない。
        let _ = remove_any(&backup_dir);
        return Err(io_error("退避フォルダーの確定", &backup_dir, e));
    }

    // 4. 置き換える。途中で失敗したら退避から戻す。
    let report = ImportReport {
        source: info.source,
        has_manifest: info.has_manifest,
        backup_dir: backup_dir.clone(),
        config_files,
        favorite_files,
        memo_files,
        sticky_files,
        setting_yaml: info.has_setting_yaml,
        total_files: config_files
            + favorite_files
            + memo_files
            + sticky_files
            + usize::from(info.has_setting_yaml),
    };
    if let Err(e) = apply(data_root, &incoming, info) {
        let restored = restore(data_root, &backup_dir);
        let _ = fs::remove_dir_all(work);
        return Err(match restored {
            Ok(()) => format!(
                "置き換えに失敗したため元に戻しました（退避: {}）: {e}",
                backup_dir.display()
            ),
            Err(re) => format!(
                "置き換えに失敗し、復元もできませんでした（退避: {}）: {e} / {re}",
                backup_dir.display()
            ),
        });
    }
    let _ = fs::remove_dir_all(work);
    Ok(report)
}

/// 一時フォルダーの内容を data_root へ移す。
fn apply(data_root: &Path, incoming: &Path, info: &BackupInfo) -> io::Result<()> {
    for name in PART_DIRS {
        let staged = incoming.join(name);
        if !staged.exists() {
            continue;
        }
        let target = data_root.join(name);
        remove_any(&target)?;
        move_path(&staged, &target)?;
    }
    if info.has_setting_yaml {
        let target = data_root.join(SETTING_FILE);
        remove_any(&target)?;
        move_path(&incoming.join(SETTING_FILE), &target)?;
    }
    Ok(())
}

/// 退避した data_root の中身を書き戻す。
///
/// 1 箇所が消せなくても他を戻せるよう、最後まで試してから最初のエラーを返す。
fn restore(data_root: &Path, backup_dir: &Path) -> io::Result<()> {
    let mut first_error = None;
    let mut attempt = |result: io::Result<()>| {
        if result.is_err() && first_error.is_none() {
            first_error = result.err();
        }
    };
    for name in PART_DIRS {
        attempt(remove_any(&data_root.join(name)));
    }
    attempt(remove_any(&data_root.join(SETTING_FILE)));
    attempt(copy_tree_except(backup_dir, data_root, None).map(|_| ()));
    match first_error {
        Some(e) => Err(e),
        None => Ok(()),
    }
}

fn copy_snapshot(data_root: &Path, dest: &Path) -> io::Result<usize> {
    fs::create_dir_all(dest)?;
    let mut copied = 0;
    for entry in fs::read_dir(data_root)? {
        let entry = entry?;
        // Backups の中身（過去の退避や今回の一時フォルダー）は写さない。
        if entry
            .file_name()
            .to_string_lossy()
            .eq_ignore_ascii_case(BACKUP_DIR)
        {
            continue;
        }
        let from = entry.path();
        let to = dest.join(entry.file_name());
        let meta = fs::symlink_metadata(&from)?;
        let kind = meta.file_type();
        if kind.is_symlink() {
            continue;
        }
        if kind.is_dir() {
            copied += copy_tree_except(&from, &to, None)?;
        } else if kind.is_file() {
            fs::copy(&from, &to)?;
            copied += 1;
        }
    }
    Ok(copied)
}

/// フォルダーを写す。`skip` と同じパスがあれば飛ばす（一時フォルダーの再帰防止）。
fn copy_tree_except(source: &Path, dest: &Path, skip: Option<&Path>) -> io::Result<usize> {
    fs::create_dir_all(dest)?;
    let mut copied = 0;
    for entry in fs::read_dir(source)? {
        let entry = entry?;
        let from = entry.path();
        if skip == Some(from.as_path()) {
            continue;
        }
        let to = dest.join(entry.file_name());
        let meta = fs::symlink_metadata(&from)?;
        let kind = meta.file_type();
        if kind.is_symlink() {
            continue;
        }
        if kind.is_dir() {
            copied += copy_tree_except(&from, &to, skip)?;
        } else if kind.is_file() {
            fs::copy(&from, &to)?;
            copied += 1;
        }
    }
    Ok(copied)
}

fn remove_any(path: &Path) -> io::Result<()> {
    let meta = match fs::symlink_metadata(path) {
        Ok(meta) => meta,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(()),
        Err(e) => return Err(e),
    };
    if meta.file_type().is_dir() && !meta.file_type().is_symlink() {
        fs::remove_dir_all(path)
    } else {
        fs::remove_file(path)
    }
}

/// 同じボリュームなら rename、だめならコピーして消す。
fn move_path(from: &Path, to: &Path) -> io::Result<()> {
    match fs::rename(from, to) {
        Ok(()) => Ok(()),
        Err(_) => {
            let meta = fs::symlink_metadata(from)?;
            if meta.is_dir() {
                copy_tree_except(from, to, None)?;
                fs::remove_dir_all(from)
            } else {
                fs::copy(from, to)?;
                fs::remove_file(from)
            }
        }
    }
}

fn unique_new_dir(parent: &Path, stem: &str) -> io::Result<PathBuf> {
    for i in 0..1000u32 {
        let name = if i == 0 { stem.to_string() } else { format!("{stem}_{i}") };
        let candidate = parent.join(name);
        match fs::create_dir(&candidate) {
            Ok(()) => return Ok(candidate),
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(e),
        }
    }
    Err(io::Error::new(io::ErrorKind::AlreadyExists, "一時フォルダー名を決められません"))
}

fn unused_path(parent: &Path, stem: &str) -> PathBuf {
    let mut candidate = parent.join(stem);
    let mut i = 1u32;
    while candidate.exists() {
        candidate = parent.join(format!("{stem}_{i}"));
        i += 1;
    }
    candidate
}

fn same_path(a: &Path, b: &Path) -> bool {
    if a == b {
        return true;
    }
    matches!((fs::canonicalize(a), fs::canonicalize(b)), (Ok(a), Ok(b)) if a == b)
}

fn timestamp() -> String {
    chrono::Local::now().format("%Y%m%d_%H%M%S").to_string()
}

fn io_error(action: &str, path: &Path, e: io::Error) -> String {
    format!("{action}に失敗しました: {} ({e})", path.display())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicU32, Ordering};

    static NEXT_TEMP: AtomicU32 = AtomicU32::new(0);

    struct Temp(PathBuf);

    impl Temp {
        fn new(label: &str) -> Self {
            let seq = NEXT_TEMP.fetch_add(1, Ordering::Relaxed);
            let dir = std::env::temp_dir().join(format!(
                "scrollpocket2-import-{label}-{}-{seq}",
                std::process::id()
            ));
            let _ = fs::remove_dir_all(&dir);
            fs::create_dir_all(&dir).unwrap();
            Temp(dir)
        }

        fn path(&self) -> &Path {
            &self.0
        }
    }

    impl Drop for Temp {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    fn write(path: &Path, text: &str) {
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).unwrap();
        }
        fs::write(path, text).unwrap();
    }

    fn backup_fixture(root: &Path) {
        write(&root.join(MANIFEST_FILE), "ScrollPocket backup\n");
        write(&root.join("Config/app.yaml"), "app: 1\n");
        write(&root.join("Config/nested/pack.yaml"), "pack: 1\n");
        write(&root.join("FavoriteData/fav.json"), "{}\n");
        write(&root.join("MemoVault/memo.md"), "# memo\n");
        write(&root.join("StickyNoteVault/note.txt"), "note\n");
    }

    #[test]
    fn backup_elements_are_validated_and_counted() {
        let temp = Temp::new("validate");
        backup_fixture(temp.path());

        let info = validate_backup(temp.path()).unwrap();
        assert_eq!(info.source, SourceKind::Backup);
        assert!(info.has_manifest);
        assert!(!info.has_setting_yaml);
        assert_eq!(info.config, ElementInfo { present: true, files: 2 });
        assert_eq!(info.favorite_data, ElementInfo { present: true, files: 1 });
        assert_eq!(info.memo_vault, ElementInfo { present: true, files: 1 });
        assert_eq!(info.sticky_note_vault, ElementInfo { present: true, files: 1 });
    }

    #[test]
    fn optional_vaults_are_reported_when_absent() {
        let temp = Temp::new("optional");
        write(&temp.path().join(MANIFEST_FILE), "backup\n");
        write(&temp.path().join("Config/app.yaml"), "app: 1\n");
        fs::create_dir_all(temp.path().join(FAVORITE_DIR)).unwrap();

        let info = validate_backup(temp.path()).unwrap();
        assert_eq!(info.memo_vault, ElementInfo { present: false, files: 0 });
        assert_eq!(info.sticky_note_vault, ElementInfo { present: false, files: 0 });
    }

    #[test]
    fn missing_manifest_is_distinguished_from_live_data() {
        let temp = Temp::new("manifest");
        backup_fixture(temp.path());
        fs::remove_file(temp.path().join(MANIFEST_FILE)).unwrap();

        let error = validate_backup_detail(temp.path()).unwrap_err();
        assert_eq!(error, BackupError::MissingManifest);
        assert!(error.is_missing_manifest());
        assert_eq!(error.code(), "missing_manifest");
        assert!(validate_backup(temp.path()).unwrap_err().contains("manifest.txt"));

        let live = validate_live_data(temp.path()).unwrap();
        assert_eq!(live.source, SourceKind::LiveData);
        assert!(!live.has_manifest);
        assert_eq!(live.config.files, 2);
    }

    #[test]
    fn setting_yaml_can_replace_the_config_folder() {
        let temp = Temp::new("setting");
        write(&temp.path().join(MANIFEST_FILE), "backup\n");
        write(&temp.path().join(SETTING_FILE), "setting: 1\n");
        fs::create_dir_all(temp.path().join(FAVORITE_DIR)).unwrap();

        let info = validate_backup(temp.path()).unwrap();
        assert!(info.has_setting_yaml);
        assert!(!info.config.present);
        assert_eq!(info.config.files, 0);
    }

    #[test]
    fn config_and_favorites_are_required() {
        let temp = Temp::new("required");
        write(&temp.path().join(MANIFEST_FILE), "backup\n");
        assert_eq!(
            validate_backup_detail(temp.path()).unwrap_err(),
            BackupError::MissingConfig
        );

        fs::create_dir_all(temp.path().join(CONFIG_DIR)).unwrap();
        assert_eq!(
            validate_backup_detail(temp.path()).unwrap_err(),
            BackupError::MissingConfig
        );

        write(&temp.path().join("Config/app.yaml"), "app: 1\n");
        assert_eq!(
            validate_backup_detail(temp.path()).unwrap_err(),
            BackupError::MissingFavoriteData
        );
    }

    #[test]
    fn missing_folder_is_not_a_backup() {
        let temp = Temp::new("missing");
        let missing = temp.path().join("nowhere");
        assert_eq!(
            validate_backup_detail(&missing).unwrap_err(),
            BackupError::NotFolder
        );
    }

    #[test]
    fn import_copies_parts_and_keeps_a_backup() {
        let temp = Temp::new("import");
        let source = temp.path().join("ScrollPocketBackup_20260101");
        let data = temp.path().join("data");
        backup_fixture(&source);
        write(&data.join("Config/old.yaml"), "old: 1\n");
        write(&data.join("FavoriteData/old.fav"), "old\n");
        write(&data.join("MemoVault/old.md"), "old\n");
        write(&data.join("StickyNoteVault/old.txt"), "old\n");
        write(&data.join("config.toml"), "language = \"ja\"\n");
        write(&data.join("Backups/Old/keep.txt"), "keep\n");

        let report = import_backup(&source, &data).unwrap();
        assert_eq!(report.source, SourceKind::Backup);
        assert!(report.has_manifest);
        assert_eq!(report.config_files, 2);
        assert_eq!(report.favorite_files, 1);
        assert_eq!(report.memo_files, 1);
        assert_eq!(report.sticky_files, 1);
        assert!(!report.setting_yaml);
        assert_eq!(report.total_files, 5);

        assert_eq!(fs::read_to_string(data.join("Config/app.yaml")).unwrap(), "app: 1\n");
        assert_eq!(
            fs::read_to_string(data.join("Config/nested/pack.yaml")).unwrap(),
            "pack: 1\n"
        );
        assert!(!data.join("Config/old.yaml").exists());
        assert_eq!(fs::read_to_string(data.join("FavoriteData/fav.json")).unwrap(), "{}\n");
        assert!(!data.join("FavoriteData/old.fav").exists());
        assert_eq!(fs::read_to_string(data.join("MemoVault/memo.md")).unwrap(), "# memo\n");
        assert_eq!(
            fs::read_to_string(data.join("StickyNoteVault/note.txt")).unwrap(),
            "note\n"
        );
        assert_eq!(
            fs::read_to_string(data.join("config.toml")).unwrap(),
            "language = \"ja\"\n"
        );
        // 以前の退避はそのまま残る。
        assert_eq!(
            fs::read_to_string(data.join("Backups/Old/keep.txt")).unwrap(),
            "keep\n"
        );

        let backup = &report.backup_dir;
        assert!(backup.starts_with(data.join(BACKUP_DIR)));
        assert!(
            backup
                .file_name()
                .unwrap()
                .to_string_lossy()
                .starts_with(BEFORE_IMPORT_PREFIX)
        );
        assert_eq!(fs::read_to_string(backup.join("Config/old.yaml")).unwrap(), "old: 1\n");
        assert_eq!(
            fs::read_to_string(backup.join("config.toml")).unwrap(),
            "language = \"ja\"\n"
        );
        // Backups 自身は退避に含めない。
        assert!(!backup.join(BACKUP_DIR).exists());

        let leftovers: Vec<String> = fs::read_dir(data.join(BACKUP_DIR))
            .unwrap()
            .flatten()
            .map(|e| e.file_name().to_string_lossy().into_owned())
            .filter(|name| name.starts_with(".import-"))
            .collect();
        assert!(leftovers.is_empty(), "{leftovers:?}");
    }

    #[test]
    fn import_accepts_live_data_without_manifest() {
        let temp = Temp::new("live-import");
        let source = temp.path().join("ScrollPocket");
        let data = temp.path().join("data");
        write(&source.join(SETTING_FILE), "setting: 1\n");
        write(&source.join("Config/app.yaml"), "app: 1\n");
        write(&source.join("FavoriteData/fav.json"), "{}\n");

        let report = import_backup(&source, &data).unwrap();
        assert_eq!(report.source, SourceKind::LiveData);
        assert!(!report.has_manifest);
        assert!(report.setting_yaml);
        assert_eq!(report.config_files, 1);
        assert_eq!(report.favorite_files, 1);
        assert_eq!(report.total_files, 3);
        assert_eq!(
            fs::read_to_string(data.join(SETTING_FILE)).unwrap(),
            "setting: 1\n"
        );
        assert_eq!(fs::read_to_string(data.join("Config/app.yaml")).unwrap(), "app: 1\n");
    }

    #[test]
    fn restore_puts_back_the_saved_data() {
        let temp = Temp::new("restore");
        let data = temp.path().join("data");
        let backup = temp.path().join("backup");
        write(&backup.join("Config/old.yaml"), "old\n");
        write(&backup.join("FavoriteData/old.fav"), "old\n");
        write(&backup.join("config.toml"), "old\n");
        write(&data.join("Config/new.yaml"), "new\n");
        write(&data.join("MemoVault/new.md"), "new\n");
        write(&data.join("config.toml"), "new\n");

        restore(&data, &backup).unwrap();
        assert_eq!(fs::read_to_string(data.join("Config/old.yaml")).unwrap(), "old\n");
        assert!(!data.join("Config/new.yaml").exists());
        assert_eq!(
            fs::read_to_string(data.join("FavoriteData/old.fav")).unwrap(),
            "old\n"
        );
        assert!(!data.join("MemoVault").exists());
        assert_eq!(fs::read_to_string(data.join("config.toml")).unwrap(), "old\n");
    }

    #[test]
    fn importing_a_folder_onto_itself_is_refused() {
        let temp = Temp::new("same");
        let data = temp.path().join("data");
        backup_fixture(&data);
        let before = fs::read_to_string(data.join("Config/app.yaml")).unwrap();

        assert!(import_backup(&data, &data).is_err());
        assert_eq!(fs::read_to_string(data.join("Config/app.yaml")).unwrap(), before);
    }

    #[test]
    fn parent_of_data_root_is_refused() {
        let temp = Temp::new("parent");
        let data = temp.path().join("data");
        backup_fixture(temp.path());
        fs::create_dir_all(&data).unwrap();

        assert!(import_backup(temp.path(), &data).is_err());
    }
}
