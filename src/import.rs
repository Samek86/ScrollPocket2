//! 初代 ScrollPocket のバックアップフォルダー・zip・実データを取り込む。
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
/// 初代のキャプチャが入るフォルダー。
pub const CAPTURE_DIR: &str = "Capture";
/// Config がない場合に設定の代わりとなるファイル。
pub const SETTING_FILE: &str = "ScrollPocketSetting.yaml";
/// バックアップフォルダーの印。
pub const MANIFEST_FILE: &str = "manifest.txt";
/// 退避先の親フォルダー名。
pub const BACKUP_DIR: &str = "Backups";
/// 退避フォルダー名の頭。
pub const BEFORE_IMPORT_PREFIX: &str = "BeforeImport_";
/// `%APPDATA%` の下にある初代の実データフォルダー。
pub const FIRST_GEN_DIR: &str = "ScrollPocket";
/// 自動検出を断ったことを config.toml に残すキー。
pub const FIRST_GEN_DECLINED_KEY: &str = "first_gen_import_declined";

const PART_DIRS: [&str; 5] = [CONFIG_DIR, FAVORITE_DIR, MEMO_DIR, STICKY_DIR, CAPTURE_DIR];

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
    pub capture: ElementInfo,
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
    pub capture_files: usize,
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

/// `%APPDATA%` の下にある初代の実データフォルダー。
pub fn first_gen_source(appdata: &Path) -> PathBuf {
    appdata.join(FIRST_GEN_DIR)
}

/// すでに初代のデータを取り込んだ形跡があるか。
///
/// 取り込みには FavoriteData と Config（または ScrollPocketSetting.yaml）が
/// 必要なので、その一式がそろっている時だけ取り込み済みとみなす。
pub fn has_imported_first_gen_data(data_root: &Path) -> bool {
    let has_config =
        data_root.join(SETTING_FILE).is_file() || element(&data_root.join(CONFIG_DIR)).files > 0;
    if has_config && data_root.join(FAVORITE_DIR).is_dir() {
        return true;
    }
    let Ok(entries) = fs::read_dir(data_root.join(BACKUP_DIR)) else {
        return false;
    };
    entries.flatten().any(|entry| {
        entry.file_name().to_string_lossy().starts_with(BEFORE_IMPORT_PREFIX) && entry.path().is_dir()
    })
}

/// 初回の確認を出すか。断った印があれば出さず、取り込み済みなら出さない。
pub fn should_offer_first_gen_import(data_root: &Path, source: &Path, declined: bool) -> bool {
    !declined && !has_imported_first_gen_data(data_root) && validate_live_data(source).is_ok()
}

/// `%APPDATA%\ScrollPocket` を指定して自動検出の判定をする。
pub fn should_auto_import(data_root: &Path, appdata: &Path, declined: bool) -> bool {
    should_offer_first_gen_import(data_root, &first_gen_source(appdata), declined)
}

/// 確認を出すべき初代データがあれば、そのフォルダーを返す。
pub fn first_gen_import_candidate(
    data_root: &Path,
    appdata: &Path,
    declined: bool,
) -> Option<PathBuf> {
    let source = first_gen_source(appdata);
    should_offer_first_gen_import(data_root, &source, declined).then_some(source)
}

/// 実際の `%APPDATA%` を使う自動検出。
pub fn detect_first_gen_import(data_root: &Path, declined: bool) -> Option<PathBuf> {
    let appdata = std::env::var_os("APPDATA").filter(|value| !value.is_empty())?;
    first_gen_import_candidate(data_root, Path::new(&appdata), declined)
}

/// zip のバックアップとして検証する。中身は一時フォルダーへ安全に展開する。
pub fn validate_backup_zip(path: impl AsRef<Path>) -> Result<BackupInfo, String> {
    let path = path.as_ref();
    let temp = ScratchDir::new()?;
    extract_backup_zip(path, temp.path())?;
    let mut info = validate_backup(temp.path())?;
    info.root = path.to_path_buf();
    Ok(info)
}

/// `validate_backup_zip` の短い別名。
pub fn validate_zip(path: impl AsRef<Path>) -> Result<BackupInfo, String> {
    validate_backup_zip(path)
}

/// zip のバックアップを一時フォルダーへ展開し、通常の取り込みへ渡す。
///
/// zip は manifest.txt を必須とする（`validate_backup` と同じ）。
pub fn import_backup_zip(
    path: impl AsRef<Path>,
    data_root: impl AsRef<Path>,
) -> Result<ImportReport, String> {
    let temp = ScratchDir::new()?;
    extract_backup_zip(path, temp.path())?;
    // `import_backup` は manifest.txt のないフォルダーも実データとして受けるが、
    // zip は配布されたバックアップなので、先に manifest.txt を必須で検証する。
    validate_backup(temp.path())?;
    import_backup(temp.path(), data_root)
}

/// `import_backup_zip` の短い別名。
pub fn import_zip(
    path: impl AsRef<Path>,
    data_root: impl AsRef<Path>,
) -> Result<ImportReport, String> {
    import_backup_zip(path, data_root)
}

/// zip の中身を `dest` へ展開する。絶対パスと `..` を含む項目は拒否する。
pub fn extract_backup_zip(path: impl AsRef<Path>, dest: impl AsRef<Path>) -> Result<(), String> {
    let path = path.as_ref();
    let dest = dest.as_ref();
    let file = fs::File::open(path).map_err(|e| io_error("zip を開く", path, e))?;
    let mut archive =
        zip::ZipArchive::new(io::BufReader::new(file)).map_err(|e| format!("zip を読めません: {} ({e})", path.display()))?;

    // 先に全項目を検査する。不正な項目があっても展開を始めない。
    let mut entries = Vec::with_capacity(archive.len());
    for i in 0..archive.len() {
        let entry = archive
            .by_index(i)
            .map_err(|e| format!("zip の項目を読めません: {} ({e})", path.display()))?;
        if entry.is_symlink() {
            return Err(format!("zip 内のシンボリックリンクは展開できません: {}", entry.name()));
        }
        let name = entry.name();
        entries.push((safe_zip_entry_path(name)?, entry.is_dir() || name.ends_with('\\')));
    }

    fs::create_dir_all(dest).map_err(|e| io_error("展開先フォルダーの作成", dest, e))?;
    for (i, (relative, is_dir)) in entries.into_iter().enumerate() {
        if relative.as_os_str().is_empty() {
            continue;
        }
        let out = dest.join(relative);
        if is_dir {
            fs::create_dir_all(&out).map_err(|e| io_error("フォルダーの作成", &out, e))?;
            continue;
        }
        if let Some(parent) = out.parent() {
            fs::create_dir_all(parent).map_err(|e| io_error("フォルダーの作成", parent, e))?;
        }
        let mut entry = archive
            .by_index(i)
            .map_err(|e| format!("zip の項目を読めません: {} ({e})", path.display()))?;
        let mut out_file = fs::File::create(&out).map_err(|e| io_error("ファイルの作成", &out, e))?;
        io::copy(&mut entry, &mut out_file).map_err(|e| io_error("ファイルの展開", &out, e))?;
    }
    Ok(())
}

/// zip 内の名前を相対パスへ直す。Windows でも `/` と `\\` の両方を区切りとみなす。
fn safe_zip_entry_path(name: &str) -> Result<PathBuf, String> {
    let invalid = || format!("zip 内のパスが不正です: {name}");
    if name.as_bytes().contains(&0) || name.starts_with(['/', '\\']) {
        return Err(invalid());
    }
    let mut relative = PathBuf::new();
    for part in name.split(['/', '\\']) {
        match part {
            "" | "." => {}
            ".." => return Err(invalid()),
            // ドライブ名、ドライブ相対パス、代替ストリームを Windows に渡さない。
            _ if part.contains(':') => return Err(invalid()),
            _ => relative.push(part),
        }
    }
    Ok(relative)
}

/// 展開だけに使う一時フォルダー。 drop で消える。
struct ScratchDir(PathBuf);

impl ScratchDir {
    fn new() -> Result<Self, String> {
        let parent = std::env::temp_dir();
        fs::create_dir_all(&parent).map_err(|e| io_error("一時フォルダーの作成", &parent, e))?;
        let path = unique_new_dir(
            &parent,
            &format!("scrollpocket2-zip-{}-{}", timestamp(), std::process::id()),
        )
        .map_err(|e| io_error("一時フォルダーの作成", &parent, e))?;
        Ok(Self(path))
    }

    fn path(&self) -> &Path {
        &self.0
    }
}

impl Drop for ScratchDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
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
    let capture = element(&path.join(CAPTURE_DIR));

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
        capture,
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
    let mut capture_files = 0;
    for name in PART_DIRS {
        let part = match name {
            CONFIG_DIR => &info.config,
            FAVORITE_DIR => &info.favorite_data,
            MEMO_DIR => &info.memo_vault,
            STICKY_DIR => &info.sticky_note_vault,
            CAPTURE_DIR => &info.capture,
            _ => unreachable!(),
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
            STICKY_DIR => sticky_files = copied,
            CAPTURE_DIR => capture_files = copied,
            _ => unreachable!(),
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

    // 4. 置き換える。既存の木は消さずに一時フォルダーへ退避してから置く。
    //    失敗したら apply が元へ戻し、戻し切れない時だけ退避から復元する。
    let report = ImportReport {
        source: info.source,
        has_manifest: info.has_manifest,
        backup_dir: backup_dir.clone(),
        config_files,
        favorite_files,
        memo_files,
        sticky_files,
        capture_files,
        setting_yaml: info.has_setting_yaml,
        total_files: config_files
            + favorite_files
            + memo_files
            + sticky_files
            + capture_files
            + usize::from(info.has_setting_yaml),
    };
    if let Err(failure) = apply(data_root, &incoming, &work.join("replaced"), info) {
        let e = &failure.error;
        if failure.rolled_back {
            // apply が元の木をすべて戻し終えた。restore() で生きている
            // フォルダーをもう一度消して写し直すことはしない。
            let _ = fs::remove_dir_all(work);
            return Err(format!(
                "置き換えに失敗したため元に戻しました（退避: {}）: {e}",
                backup_dir.display()
            ));
        }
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

/// apply の失敗。`rolled_back` なら元のフォルダーはすべて元の場所へ戻っている。
#[derive(Debug)]
struct ApplyFailure {
    error: io::Error,
    rolled_back: bool,
}

/// 一時フォルダーの内容を data_root へ移す。
///
/// 既存のフォルダーは先に消さない。新しい木は `incoming` に用意済みで、
/// 既存の木は `replaced`（一時フォルダーの中）へ退避してから新しい木を
/// 置く。途中でプロセスが死んでも、元の木は `replaced` の下か
/// `BeforeImport_*` の退避にそのまま残り、手で戻せる。エラーで戻る場合は
/// 置き換え済みの分も含めて元へ戻し、戻し切れたかどうかを伝える。
/// 成功時は退避した元の木が `replaced` に残るので、呼び出し側が
/// 一時フォルダーごと消す（確定した退避は `BeforeImport_*` の方）。
fn apply(
    data_root: &Path,
    incoming: &Path,
    replaced: &Path,
    info: &BackupInfo,
) -> Result<(), ApplyFailure> {
    let mut names: Vec<&str> = PART_DIRS
        .into_iter()
        .filter(|name| incoming.join(name).exists())
        .collect();
    if info.has_setting_yaml {
        names.push(SETTING_FILE);
    }
    if let Err(e) = fs::create_dir_all(replaced) {
        return Err(ApplyFailure { error: e, rolled_back: true });
    }
    // (対象, 退避先) のうち、すでに置き換えた分。
    let mut swapped: Vec<(PathBuf, Option<PathBuf>)> = Vec::new();
    for name in names {
        let staged = incoming.join(name);
        let target = data_root.join(name);
        let aside = replaced.join(name);
        match swap_in(&staged, &target, &aside) {
            Ok(had_original) => {
                swapped.push((target, had_original.then_some(aside)));
            }
            Err(failure) => {
                // 置き換え済みの分は常に戻す。失敗した分そのものの元の木が
                // 戻っていない時は、退避 (replaced) を消してよいとは言えない。
                let previous = rollback(&swapped);
                return Err(ApplyFailure {
                    error: failure.error,
                    rolled_back: failure.original_in_place && previous,
                });
            }
        }
    }
    Ok(())
}

/// swap_in の失敗。`original_in_place` なら対象は元のまま（元が無ければ
/// 無いまま）で、退避先を消しても元の木は失われない。false なら元の木は
/// `aside` にしか無いかもしれず、呼び出し側は作業フォルダーを消す前に
/// `BeforeImport_*` から復元しなければならない。
struct SwapFailure {
    error: io::Error,
    original_in_place: bool,
}

/// 1 つ分を置き換える。元の木があったら true。
///
/// 元の木を `aside` へ移してから新しい木を置く。置くのに失敗したら、
/// 中途半端な新しい木を取り除いて元の木を戻す。戻し切れたかどうかを
/// 必ず伝える。戻せていないのに「戻した」と言うと、呼び出し側が
/// `aside` の元の木ごと作業フォルダーを消してしまう。
fn swap_in(staged: &Path, target: &Path, aside: &Path) -> Result<bool, SwapFailure> {
    let untouched = |error: io::Error| SwapFailure {
        error,
        original_in_place: true,
    };
    // 退避先は空のはず。何かあれば、対象に触る前に止める。
    match fs::symlink_metadata(aside) {
        Ok(_) => {
            return Err(untouched(io::Error::new(
                io::ErrorKind::AlreadyExists,
                format!("退避先が既にあります: {}", aside.display()),
            )));
        }
        Err(e) if e.kind() == io::ErrorKind::NotFound => {}
        Err(e) => return Err(untouched(e)),
    }
    let had_original = match fs::symlink_metadata(target) {
        Ok(_) => true,
        Err(e) if e.kind() == io::ErrorKind::NotFound => false,
        Err(e) => return Err(untouched(e)),
    };
    if had_original {
        if let Err(e) = move_path(target, aside) {
            // コピーへのフォールバックが途中で失敗すると、元の木は対象と
            // 退避先の両方に分かれているかもしれない。退避先に何か
            // できていたら「元のまま」とは言わない。
            return Err(SwapFailure {
                error: e,
                original_in_place: fs::symlink_metadata(aside).is_err(),
            });
        }
    }
    if let Err(e) = move_path(staged, target) {
        if remove_any(target).is_err() {
            // 中途半端な新しい木が残り、元の木は aside にある。
            return Err(SwapFailure {
                error: e,
                original_in_place: false,
            });
        }
        if had_original {
            if let Err(back) = move_path(aside, target) {
                return Err(SwapFailure {
                    error: io::Error::new(
                        back.kind(),
                        format!("{e}; 元のフォルダーを戻せませんでした: {back}"),
                    ),
                    original_in_place: false,
                });
            }
        }
        return Err(untouched(e));
    }
    Ok(had_original)
}

/// 置き換え済みの分を元へ戻す。すべて戻せたら true。
fn rollback(swapped: &[(PathBuf, Option<PathBuf>)]) -> bool {
    let mut all = true;
    for (target, aside) in swapped.iter().rev() {
        if remove_any(target).is_err() {
            all = false;
            continue;
        }
        if let Some(aside) = aside {
            if move_path(aside, target).is_err() {
                all = false;
            }
        }
    }
    all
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
/// ウイルス対策ソフトなどが一瞬だけ掴んでいることがあるので、
/// rename は短く数回だけ試し直す。
fn move_path(from: &Path, to: &Path) -> io::Result<()> {
    let mut last = None;
    for attempt in 0..5 {
        match fs::rename(from, to) {
            Ok(()) => return Ok(()),
            Err(e) => {
                last = Some(e);
                if attempt < 4 {
                    std::thread::sleep(std::time::Duration::from_millis(50));
                }
            }
        }
    }
    let _ = last;
    let meta = fs::symlink_metadata(from)?;
    if meta.is_dir() {
        copy_tree_except(from, to, None)?;
        fs::remove_dir_all(from)
    } else {
        fs::copy(from, to)?;
        fs::remove_file(from)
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
    use std::io::Write;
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
        write(&root.join("Capture/Images/cap.png"), "image\n");
        write(&root.join("Capture/Thumbnails/cap.jpg"), "thumbnail\n");
    }

    fn live_fixture(root: &Path) {
        write(&root.join("Config/AppSetting.yaml"), "app: 1\n");
        write(&root.join("FavoriteData/fav.json"), "{}\n");
        write(&root.join("Capture/Images/cap.png"), "image\n");
    }

    fn zip_fixture(path: &Path, entries: &[(&str, &str)]) {
        let file = fs::File::create(path).unwrap();
        let mut zip = zip::ZipWriter::new(file);
        let options = zip::write::SimpleFileOptions::default()
            .compression_method(zip::CompressionMethod::Deflated);
        for (name, text) in entries {
            if name.ends_with('/') {
                zip.add_directory(*name, options).unwrap();
            } else {
                zip.start_file(*name, options).unwrap();
                zip.write_all(text.as_bytes()).unwrap();
            }
        }
        zip.finish().unwrap();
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
        assert_eq!(info.capture, ElementInfo { present: true, files: 2 });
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
        assert_eq!(report.capture_files, 2);
        assert!(!report.setting_yaml);
        assert_eq!(report.total_files, 7);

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
            fs::read_to_string(data.join("Capture/Images/cap.png")).unwrap(),
            "image\n"
        );
        assert_eq!(
            fs::read_to_string(data.join("Capture/Thumbnails/cap.jpg")).unwrap(),
            "thumbnail\n"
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

    fn apply_info() -> BackupInfo {
        BackupInfo {
            root: PathBuf::new(),
            source: SourceKind::Backup,
            has_manifest: true,
            has_setting_yaml: false,
            config: ElementInfo::default(),
            favorite_data: ElementInfo::default(),
            memo_vault: ElementInfo::default(),
            sticky_note_vault: ElementInfo::default(),
            capture: ElementInfo::default(),
        }
    }

    #[test]
    fn apply_swaps_trees_without_deleting_the_original_first() {
        let temp = Temp::new("apply-swap");
        let data = temp.path().join("data");
        let incoming = temp.path().join("incoming");
        let replaced = temp.path().join("replaced");
        write(&data.join("MemoVault/old.md"), "old\n");
        write(&incoming.join("MemoVault/new.md"), "new\n");

        apply(&data, &incoming, &replaced, &apply_info()).unwrap();
        assert_eq!(fs::read_to_string(data.join("MemoVault/new.md")).unwrap(), "new\n");
        assert!(!data.join("MemoVault/old.md").exists());
        // The original tree itself survives in the work folder until the
        // caller cleans it up, so an interruption never leaves a hole.
        assert_eq!(
            fs::read_to_string(replaced.join("MemoVault/old.md")).unwrap(),
            "old\n"
        );
    }

    #[test]
    fn a_failed_apply_puts_every_original_back() {
        let temp = Temp::new("apply-fail");
        let data = temp.path().join("data");
        let incoming = temp.path().join("incoming");
        let replaced = temp.path().join("replaced");
        write(&data.join("Config/old.yaml"), "old config\n");
        write(&data.join("FavoriteData/old.fav"), "old fav\n");
        write(&incoming.join("Config/new.yaml"), "new config\n");
        write(&incoming.join("FavoriteData/new.fav"), "new fav\n");
        // Block the second part's aside slot with a file, so moving the
        // original FavoriteData there fails after Config already swapped.
        write(&replaced.join("FavoriteData"), "in the way\n");

        let failure = apply(&data, &incoming, &replaced, &apply_info()).unwrap_err();
        assert!(failure.rolled_back, "{}", failure.error);
        assert_eq!(
            fs::read_to_string(data.join("Config/old.yaml")).unwrap(),
            "old config\n"
        );
        assert!(!data.join("Config/new.yaml").exists());
        assert_eq!(
            fs::read_to_string(data.join("FavoriteData/old.fav")).unwrap(),
            "old fav\n"
        );
        assert!(!data.join("FavoriteData/new.fav").exists());
    }

    #[test]
    fn a_swap_that_cannot_place_the_new_tree_restores_the_original() {
        let temp = Temp::new("swap-restore");
        let data = temp.path().join("data");
        let incoming = temp.path().join("incoming");
        let replaced = temp.path().join("replaced");
        write(&data.join("MemoVault/old.md"), "old\n");
        fs::create_dir_all(&replaced).unwrap();

        // The staged tree is missing, so placing it fails after the
        // original was moved aside; the original must come back.
        let failure = swap_in(
            &incoming.join("MemoVault"),
            &data.join("MemoVault"),
            &replaced.join("MemoVault"),
        )
        .unwrap_err();
        assert!(failure.original_in_place, "{}", failure.error);
        assert_eq!(
            fs::read_to_string(data.join("MemoVault/old.md")).unwrap(),
            "old\n"
        );
        assert!(!replaced.join("MemoVault").exists());
    }

    #[test]
    fn a_blocked_aside_slot_leaves_the_original_untouched() {
        let temp = Temp::new("swap-blocked");
        let data = temp.path().join("data");
        let incoming = temp.path().join("incoming");
        let replaced = temp.path().join("replaced");
        write(&data.join("MemoVault/old.md"), "old\n");
        write(&incoming.join("MemoVault/new.md"), "new\n");
        write(&replaced.join("MemoVault"), "in the way\n");

        let failure = swap_in(
            &incoming.join("MemoVault"),
            &data.join("MemoVault"),
            &replaced.join("MemoVault"),
        )
        .unwrap_err();
        assert!(failure.original_in_place, "{}", failure.error);
        assert_eq!(
            fs::read_to_string(data.join("MemoVault/old.md")).unwrap(),
            "old\n"
        );
        assert_eq!(
            fs::read_to_string(incoming.join("MemoVault/new.md")).unwrap(),
            "new\n"
        );
        assert_eq!(
            fs::read_to_string(replaced.join("MemoVault")).unwrap(),
            "in the way\n"
        );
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

    #[test]
    fn a_zip_backup_is_validated_extracted_and_imported() {
        let temp = Temp::new("zip");
        let archive = temp.path().join("ScrollPocketBackup.zip");
        let data = temp.path().join("data");
        zip_fixture(
            &archive,
            &[
                ("manifest.txt", "ScrollPocket backup manifest\n"),
                ("Config/AppSetting.yaml", "app: 1\n"),
                ("Config/AppSetting.yaml.lastgood", "app: 0\n"),
                ("FavoriteData/fav.json", "{}\n"),
                ("MemoVault/memo.md", "# memo\n"),
                ("StickyNoteVault/note.txt", "note\n"),
                ("Capture/Images/cap.png", "image\n"),
                ("Capture/Thumbnails/cap.jpg", "thumbnail\n"),
            ],
        );

        let info = validate_backup_zip(&archive).unwrap();
        assert_eq!(info.root, archive);
        assert_eq!(info.source, SourceKind::Backup);
        assert!(info.has_manifest);
        assert_eq!(info.config, ElementInfo { present: true, files: 2 });
        assert_eq!(info.favorite_data, ElementInfo { present: true, files: 1 });
        assert_eq!(info.memo_vault, ElementInfo { present: true, files: 1 });
        assert_eq!(info.sticky_note_vault, ElementInfo { present: true, files: 1 });
        assert_eq!(info.capture, ElementInfo { present: true, files: 2 });

        write(&data.join("Config/old.yaml"), "old: 1\n");
        write(&data.join("config.toml"), "language = \"ja\"\n");
        let report = import_backup_zip(&archive, &data).unwrap();
        assert_eq!(report.source, SourceKind::Backup);
        assert!(report.has_manifest);
        assert_eq!(report.config_files, 2);
        assert_eq!(report.favorite_files, 1);
        assert_eq!(report.memo_files, 1);
        assert_eq!(report.sticky_files, 1);
        assert_eq!(report.capture_files, 2);
        assert_eq!(report.total_files, 7);

        assert_eq!(
            fs::read_to_string(data.join("Config/AppSetting.yaml")).unwrap(),
            "app: 1\n"
        );
        assert_eq!(
            fs::read_to_string(data.join("Config/AppSetting.yaml.lastgood")).unwrap(),
            "app: 0\n"
        );
        assert!(!data.join("Config/old.yaml").exists());
        assert_eq!(
            fs::read_to_string(data.join("Capture/Images/cap.png")).unwrap(),
            "image\n"
        );
        assert_eq!(
            fs::read_to_string(data.join("Capture/Thumbnails/cap.jpg")).unwrap(),
            "thumbnail\n"
        );
        assert_eq!(
            fs::read_to_string(report.backup_dir.join("Config/old.yaml")).unwrap(),
            "old: 1\n"
        );
        assert_eq!(
            fs::read_to_string(report.backup_dir.join("config.toml")).unwrap(),
            "language = \"ja\"\n"
        );
    }

    #[test]
    fn a_zip_backup_needs_a_manifest_even_though_live_folders_do_not() {
        let temp = Temp::new("zip-manifest");
        let archive = temp.path().join("backup.zip");
        let data = temp.path().join("data");
        zip_fixture(
            &archive,
            &[
                ("Config/AppSetting.yaml", "app: 1\n"),
                ("FavoriteData/fav.json", "{}\n"),
            ],
        );

        assert!(validate_backup_zip(&archive).unwrap_err().contains("manifest.txt"));
        assert!(import_backup_zip(&archive, &data).unwrap_err().contains("manifest.txt"));
        assert!(!data.join("FavoriteData").exists());
    }

    #[test]
    fn a_zip_can_use_the_legacy_setting_yaml_instead_of_config() {
        let temp = Temp::new("zip-setting");
        let archive = temp.path().join("backup.zip");
        let data = temp.path().join("data");
        zip_fixture(
            &archive,
            &[
                ("manifest.txt", "backup\n"),
                ("ScrollPocketSetting.yaml", "setting: 1\n"),
                ("FavoriteData/fav.json", "{}\n"),
                ("FavoriteData/nested/keep.txt", "keep\n"),
            ],
        );

        let info = validate_backup_zip(&archive).unwrap();
        assert!(info.has_setting_yaml);
        assert!(!info.config.present);
        assert_eq!(info.favorite_data.files, 2);

        let report = import_backup_zip(&archive, &data).unwrap();
        assert!(report.setting_yaml);
        assert_eq!(report.config_files, 0);
        assert_eq!(report.total_files, 3);
        assert_eq!(
            fs::read_to_string(data.join("ScrollPocketSetting.yaml")).unwrap(),
            "setting: 1\n"
        );
    }

    #[test]
    fn zip_entries_with_absolute_paths_or_parent_parts_are_refused() {
        let temp = Temp::new("zip-traversal");
        for (i, name) in [
            "../escaped.txt",
            "..\\escaped.txt",
            "/absolute.txt",
            "\\absolute.txt",
            "C:\\absolute.txt",
            "C:relative.txt",
            "\\\\server\\share\\x.txt",
        ]
        .into_iter()
        .enumerate()
        {
            let archive = temp.path().join(format!("bad{i}.zip"));
            let dest = temp.path().join(format!("out{i}"));
            zip_fixture(
                &archive,
                &[
                    ("manifest.txt", "backup\n"),
                    ("Config/app.yaml", "app: 1\n"),
                    ("FavoriteData/fav.json", "{}\n"),
                    (name, "bad\n"),
                ],
            );

            let error = extract_backup_zip(&archive, &dest).unwrap_err();
            assert!(error.contains("不正"), "{name}: {error}");
            assert!(!dest.exists(), "{name} made an extraction folder");
            assert!(!temp.path().join("escaped.txt").exists(), "{name}");
        }
    }

    #[test]
    fn first_gen_auto_detection_needs_valid_live_data_and_no_import_yet() {
        let temp = Temp::new("auto-detect");
        let data = temp.path().join("ScrollPocket2");
        let appdata = temp.path().join("appdata");
        fs::create_dir_all(&appdata).unwrap();
        let source = first_gen_source(&appdata);

        assert_eq!(first_gen_import_candidate(&data, &appdata, false), None);

        live_fixture(&source);
        assert_eq!(
            first_gen_import_candidate(&data, &appdata, false),
            Some(source.clone())
        );
        assert!(should_auto_import(&data, &appdata, false));
        assert_eq!(first_gen_import_candidate(&data, &appdata, true), None);

        let bad_appdata = temp.path().join("bad-appdata");
        write(&bad_appdata.join(FIRST_GEN_DIR).join("Config/AppSetting.yaml"), "app: 1\n");
        assert_eq!(first_gen_import_candidate(&data, &bad_appdata, false), None);

        let no_config = temp.path().join("no-config");
        write(&no_config.join(FIRST_GEN_DIR).join("FavoriteData/fav.json"), "{}\n");
        assert_eq!(first_gen_import_candidate(&data, &no_config, false), None);

        import_backup(&source, &data).unwrap();
        assert!(has_imported_first_gen_data(&data));
        assert_eq!(first_gen_import_candidate(&data, &appdata, false), None);
    }

    #[test]
    fn imported_elements_or_a_before_import_backup_stop_the_first_gen_prompt() {
        let temp = Temp::new("already-imported");
        let data = temp.path().join("ScrollPocket2");
        assert!(!has_imported_first_gen_data(&data));

        for name in PART_DIRS {
            fs::create_dir_all(data.join(name)).unwrap();
            assert!(!has_imported_first_gen_data(&data), "only {name}");
            fs::remove_dir_all(&data).unwrap();
        }

        write(&data.join("Config/AppSetting.yaml"), "app: 1\n");
        assert!(!has_imported_first_gen_data(&data));
        fs::create_dir_all(data.join(FAVORITE_DIR)).unwrap();
        assert!(has_imported_first_gen_data(&data));
        fs::remove_dir_all(&data).unwrap();

        write(&data.join(SETTING_FILE), "setting: 1\n");
        assert!(!has_imported_first_gen_data(&data));
        fs::create_dir_all(data.join(FAVORITE_DIR)).unwrap();
        assert!(has_imported_first_gen_data(&data));
        fs::remove_dir_all(&data).unwrap();

        fs::create_dir_all(data.join(BACKUP_DIR).join("BeforeImport_20260101_010101")).unwrap();
        assert!(has_imported_first_gen_data(&data));
    }
}
