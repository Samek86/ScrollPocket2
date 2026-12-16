//! Moving the first generation's `MemoDataList` into Markdown files.
//!
//! The old list lives in `Config\MemoSetting.yaml`. Once every entry is a
//! file, `MemoStorageVersion` becomes 2 and the old setting file is copied
//! to `Backups\BeforeMemoMarkdownMigration_<time>` first, exactly as the
//! first generation does.

use std::collections::HashSet;
use std::fs;
use std::io;
use std::path::Path;

use chrono::{DateTime, Local};

use super::settings::MemoSettings;
use super::vault;

pub const STORAGE_VERSION: u32 = 2;
const BACKUP_PREFIX: &str = "BeforeMemoMarkdownMigration_";

fn title_from_memo(memo: &str) -> String {
    memo.lines()
        .map(str::trim)
        .find(|line| !line.is_empty())
        .unwrap_or("New Memo")
        .to_string()
}

fn backup_settings(settings_file: &Path, data_root: &Path, now: DateTime<Local>) -> io::Result<()> {
    if !settings_file.is_file() {
        return Ok(());
    }
    let folder = data_root
        .join("Backups")
        .join(format!("{BACKUP_PREFIX}{}", now.format("%Y%m%d_%H%M%S")));
    fs::create_dir_all(&folder)?;
    fs::copy(settings_file, folder.join(super::settings::FILE_NAME))?;
    Ok(())
}

/// The name of a root memo file that already holds exactly `memo` under
/// this title (`Ideas.md`, `Ideas (2).md`, ...), and that no earlier entry
/// of this run has claimed. Such a file is what an interrupted earlier run
/// left behind, so the entry is done. A same-named file with other text is
/// somebody else's memo and is left alone; a same-named file that cannot be
/// read stops the migration rather than risking a duplicate.
fn already_migrated(
    root: &Path,
    title: &str,
    memo: &str,
    claimed: &HashSet<String>,
) -> io::Result<Option<String>> {
    let base = vault::memo_base_name(title).to_lowercase();
    let mut candidates: Vec<String> = Vec::new();
    for entry in fs::read_dir(root)? {
        let entry = entry?;
        if !entry.file_type().is_ok_and(|kind| kind.is_file()) {
            continue;
        }
        let name = entry.file_name().to_string_lossy().to_string();
        let lower = name.to_lowercase();
        let Some(stem) = lower.strip_suffix(".md") else {
            continue;
        };
        let numbered = stem
            .strip_prefix(&base)
            .and_then(|rest| rest.strip_prefix(" ("))
            .and_then(|rest| rest.strip_suffix(')'))
            .is_some_and(|n| n.parse::<usize>().is_ok_and(|n| n >= 2));
        if (stem == base || numbered) && !claimed.contains(&lower) {
            candidates.push(name);
        }
    }
    // The plain name first, then the uniquifiers in order, so claiming is
    // deterministic across runs.
    candidates.sort_by_key(|name| {
        let lower = name.to_lowercase();
        if lower == format!("{base}.md") {
            1usize
        } else {
            lower
                .strip_suffix(".md")
                .and_then(|stem| stem.rsplit(" (").next())
                .and_then(|n| n.strip_suffix(')'))
                .and_then(|n| n.parse::<usize>().ok())
                .unwrap_or(usize::MAX)
        }
    });
    for name in candidates {
        if fs::read(root.join(&name))? == memo.as_bytes() {
            return Ok(Some(name));
        }
    }
    Ok(None)
}

/// Migrates when `MemoStorageVersion` is below 2. Returns how many memos were
/// written by this run; entries an interrupted earlier run already wrote
/// are recognised and skipped, so re-running never duplicates them.
/// `settings_file` is where the settings are read from and saved to.
pub fn migrate_at(
    settings: &mut MemoSettings,
    data_root: &Path,
    settings_file: &Path,
    now: DateTime<Local>,
) -> io::Result<usize> {
    if settings.load_failed() {
        return Err(io::Error::other(
            "refusing to migrate memo settings because the file could not be read",
        ));
    }
    if settings.memo_storage_version >= STORAGE_VERSION {
        return Ok(0);
    }
    if !settings.has_legacy_memo_data() {
        settings.memo_storage_version = STORAGE_VERSION;
        settings.save_to(settings_file)?;
        return Ok(0);
    }

    backup_settings(settings_file, data_root, now)?;
    let root = settings.resolve_vault_path_for(data_root);
    vault::ensure_vault(&root)?;
    let memos = settings.legacy_memos();
    let mut written = 0usize;
    // Files this run has accounted for, by lower-case name. A run that was
    // interrupted (or whose final settings save failed) leaves the version
    // below 2, so the next run sees the same list again: an entry whose
    // file is already there with exactly its text is claimed and skipped
    // instead of duplicated as `Ideas (2).md`, `Ideas (3).md`, ...
    let mut claimed: HashSet<String> = HashSet::new();
    for legacy in memos {
        let title = if legacy.title.trim().is_empty() {
            title_from_memo(&legacy.memo)
        } else {
            legacy.title.trim().to_string()
        };
        if let Some(existing) = already_migrated(&root, &title, &legacy.memo, &claimed)? {
            claimed.insert(existing.to_lowercase());
            continue;
        }
        // Write the finished file in one atomic step under a fresh name,
        // rather than create-empty-then-write: an interruption then leaves
        // either no file or the complete memo, never an empty placeholder
        // the next run would have to work around.
        let name = vault::unique_file_name(&root, vault::memo_base_name(&title).as_str(), ".md");
        vault::write_memo(&root, &name, &legacy.memo)?;
        claimed.insert(name.to_lowercase());
        written += 1;
    }
    settings.memo_storage_version = STORAGE_VERSION;
    settings.set_memo_vault_path(&root.to_string_lossy());
    if !settings.has_memo_tree_width {
        let width = settings.memo_list_width;
        settings.set_tree_width(width);
    }
    settings.save_to(settings_file)?;
    Ok(written)
}

pub fn migrate(settings: &mut MemoSettings, data_root: &Path, settings_file: &Path) -> io::Result<usize> {
    migrate_at(settings, data_root, settings_file, Local::now())
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::TimeZone;

    struct TempDir(std::path::PathBuf);

    impl TempDir {
        fn new(name: &str) -> TempDir {
            let path = std::env::temp_dir().join(format!(
                "scrollpocket2-migration-{name}-{}",
                std::process::id()
            ));
            let _ = fs::remove_dir_all(&path);
            fs::create_dir_all(&path).unwrap();
            TempDir(path)
        }

        fn path(&self) -> &Path {
            &self.0
        }
    }

    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    fn at() -> DateTime<Local> {
        Local.with_ymd_and_hms(2026, 12, 12, 9, 8, 7).unwrap()
    }

    #[test]
    fn legacy_memos_become_markdown_files_and_the_settings_are_backed_up() {
        let temp = TempDir::new("moves");
        let data = temp.path();
        let file = data.join("Config").join("MemoSetting.yaml");
        fs::create_dir_all(file.parent().unwrap()).unwrap();
        let mut settings = MemoSettings::parse(
            r#"MemoStorageVersion: 1
MemoListWidth: 177
MemoDataList:
  first:
    Title: Ideas
    Memo: |-
      one
      two
  second:
    Title: ""
    Memo: |-
      First line
      Second line
  third:
    Title: Ideas
    Memo: again
"#,
        )
        .unwrap();
        settings.save_to(&file).unwrap();

        let written = migrate_at(&mut settings, data, &file, at()).unwrap();
        assert_eq!(written, 3);
        assert_eq!(settings.memo_storage_version, 2);
        assert_eq!(settings.tree_width, 177.0, "list width becomes tree width");
        let root = data.join("MemoVault");
        assert_eq!(fs::read_to_string(root.join("Ideas.md")).unwrap(), "one\ntwo");
        assert_eq!(
            fs::read_to_string(root.join("First line.md")).unwrap(),
            "First line\nSecond line"
        );
        assert_eq!(fs::read_to_string(root.join("Ideas (2).md")).unwrap(), "again");
        assert_eq!(settings.memo_vault_path, root.to_string_lossy().to_string());
        let backup = data
            .join("Backups")
            .join("BeforeMemoMarkdownMigration_20261212_090807")
            .join("MemoSetting.yaml");
        assert!(backup.is_file());
        let reparsed = MemoSettings::parse(&fs::read_to_string(&file).unwrap()).unwrap();
        assert_eq!(reparsed.memo_storage_version, 2);
        assert!(reparsed.has_legacy_memo_data(), "old entries stay in the file");
    }

    fn legacy_settings() -> MemoSettings {
        MemoSettings::parse(
            r#"MemoStorageVersion: 1
MemoDataList:
  first:
    Title: Ideas
    Memo: one
  second:
    Title: Ideas
    Memo: again
  third:
    Title: Notes
    Memo: three
"#,
        )
        .unwrap()
    }

    fn vault_names(root: &Path) -> Vec<String> {
        let mut names: Vec<String> = fs::read_dir(root)
            .unwrap()
            .flatten()
            .map(|entry| entry.file_name().to_string_lossy().to_string())
            .filter(|name| name.ends_with(".md"))
            .collect();
        names.sort();
        names
    }

    #[test]
    fn an_interrupted_migration_resumes_without_duplicates() {
        let temp = TempDir::new("resume");
        let data = temp.path();
        let file = data.join("Config").join("MemoSetting.yaml");
        fs::create_dir_all(file.parent().unwrap()).unwrap();
        let mut settings = legacy_settings();
        settings.save_to(&file).unwrap();
        // An earlier run wrote the first entry, then died before the
        // version was saved.
        let root = data.join("MemoVault");
        fs::create_dir_all(&root).unwrap();
        fs::write(root.join("Ideas.md"), "one").unwrap();

        let written = migrate_at(&mut settings, data, &file, at()).unwrap();
        assert_eq!(written, 2, "only the entries not yet written");
        assert_eq!(settings.memo_storage_version, 2);
        assert_eq!(vault_names(&root), ["Ideas (2).md", "Ideas.md", "Notes.md"]);
        assert_eq!(fs::read_to_string(root.join("Ideas.md")).unwrap(), "one");
        assert_eq!(fs::read_to_string(root.join("Ideas (2).md")).unwrap(), "again");

        // Even if the version save is lost and the whole list runs again,
        // nothing new is created.
        let mut again = legacy_settings();
        assert_eq!(migrate_at(&mut again, data, &file, at()).unwrap(), 0);
        assert_eq!(vault_names(&root), ["Ideas (2).md", "Ideas.md", "Notes.md"]);
    }

    #[test]
    fn identical_legacy_entries_each_get_their_own_file() {
        let temp = TempDir::new("identical");
        let data = temp.path();
        let file = data.join("Config").join("MemoSetting.yaml");
        fs::create_dir_all(file.parent().unwrap()).unwrap();
        let mut settings = MemoSettings::parse(
            "MemoStorageVersion: 1\nMemoDataList:\n  a:\n    Title: Same\n    Memo: body\n  b:\n    Title: Same\n    Memo: body\n",
        )
        .unwrap();
        settings.save_to(&file).unwrap();
        let root = data.join("MemoVault");
        fs::create_dir_all(&root).unwrap();
        fs::write(root.join("Same.md"), "body").unwrap();

        // One file already there covers one entry; the twin still needs its own.
        assert_eq!(migrate_at(&mut settings, data, &file, at()).unwrap(), 1);
        assert_eq!(vault_names(&root), ["Same (2).md", "Same.md"]);
    }

    #[test]
    fn a_same_named_memo_with_other_text_is_left_alone() {
        let temp = TempDir::new("other-text");
        let data = temp.path();
        let file = data.join("Config").join("MemoSetting.yaml");
        fs::create_dir_all(file.parent().unwrap()).unwrap();
        let mut settings = legacy_settings();
        settings.save_to(&file).unwrap();
        let root = data.join("MemoVault");
        fs::create_dir_all(&root).unwrap();
        fs::write(root.join("Ideas.md"), "the user's own memo").unwrap();

        migrate_at(&mut settings, data, &file, at()).unwrap();
        assert_eq!(
            fs::read_to_string(root.join("Ideas.md")).unwrap(),
            "the user's own memo"
        );
        assert_eq!(
            vault_names(&root),
            ["Ideas (2).md", "Ideas (3).md", "Ideas.md", "Notes.md"]
        );
    }

    #[test]
    fn a_resumed_migration_recognises_sanitised_titles() {
        let temp = TempDir::new("sanitised");
        let data = temp.path();
        let file = data.join("Config").join("MemoSetting.yaml");
        fs::create_dir_all(file.parent().unwrap()).unwrap();
        let mut settings = MemoSettings::parse(
            "MemoStorageVersion: 1\nMemoDataList:\n  a:\n    Title: \"a/b.md\"\n    Memo: body\n",
        )
        .unwrap();
        settings.save_to(&file).unwrap();
        // What create_memo made of that title in the interrupted run:
        // the .md tail stripped, the separator sanitised.
        let root = data.join("MemoVault");
        fs::create_dir_all(&root).unwrap();
        fs::write(root.join("a_b.md"), "body").unwrap();

        assert_eq!(migrate_at(&mut settings, data, &file, at()).unwrap(), 0);
        assert_eq!(vault_names(&root), ["a_b.md"]);
    }

    #[test]
    fn version_two_is_not_migrated_again() {
        let temp = TempDir::new("version");
        let data = temp.path();
        let file = data.join("Config").join("MemoSetting.yaml");
        fs::create_dir_all(file.parent().unwrap()).unwrap();
        let mut settings = MemoSettings::parse(
            "MemoStorageVersion: 2\nMemoDataList:\n  one:\n    Title: Keep\n    Memo: old\n",
        )
        .unwrap();
        settings.save_to(&file).unwrap();
        assert_eq!(migrate_at(&mut settings, data, &file, at()).unwrap(), 0);
        assert!(!data.join("MemoVault").join("Keep.md").exists());
    }

    #[test]
    fn no_legacy_list_just_marks_the_storage_version() {
        let temp = TempDir::new("empty");
        let data = temp.path();
        let file = data.join("Config").join("MemoSetting.yaml");
        let mut settings = MemoSettings::default();
        migrate_at(&mut settings, data, &file, at()).unwrap();
        assert_eq!(settings.memo_storage_version, 2);
        assert!(file.is_file());
        assert!(!data.join("Backups").exists(), "nothing to back up");
    }

    #[test]
    fn a_failed_load_does_not_migrate() {
        let temp = TempDir::new("unreadable");
        let data = temp.path();
        let file = data.join("Config").join("MemoSetting.yaml");
        fs::create_dir_all(file.parent().unwrap()).unwrap();
        let original = b"MemoStorageVersion: 1\nMemoDataList:\n  one:\n    Title: Keep\n    Memo: old\n";
        fs::write(&file, original).unwrap();

        let blocked = data.join("unreadable.yaml");
        fs::create_dir(&blocked).unwrap();
        let mut settings = MemoSettings::load(blocked);
        assert!(settings.load_failed());
        let version = settings.memo_storage_version;
        let err = migrate_at(&mut settings, data, &file, at()).unwrap_err();
        assert!(err.to_string().contains("could not be read"), "{err}");
        assert_eq!(settings.memo_storage_version, version);
        assert_eq!(fs::read(&file).unwrap(), original);
        assert!(!data.join("MemoVault").exists());
        assert!(!data.join("Backups").exists());
    }
}