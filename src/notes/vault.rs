//! The memo vault: folders are groups, `.md` files are memos.
//!
//! The layout is the first generation's: `MemoVault` with nested folders,
//! a `.trash` for what is deleted, and paths relative to the vault root.
//! Nothing in here knows about the panel; everything works on paths, which
//! keeps the file operations testable.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};

use chrono::{DateTime, Local};

pub const VAULT_DIR: &str = "MemoVault";
pub const TRASH_DIR: &str = ".trash";
const SYSTEM_DIR: &str = ".scrollpocket";
const DEFAULT_MEMO: &str = "New Memo";
const DEFAULT_GROUP: &str = "New Group";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NodeKind {
    Group,
    Memo,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MemoNode {
    /// Folder name, or file name without `.md`.
    pub title: String,
    /// Folder name, or file name including `.md`.
    pub name: String,
    /// `/`-separated path from the vault root.
    pub relative_path: String,
    pub kind: NodeKind,
    pub is_folder: bool,
    pub children: Vec<MemoNode>,
    /// Memo files below this group, recursively.
    pub count: usize,
}

impl MemoNode {
    pub fn is_group(&self) -> bool {
        self.is_folder
    }

    pub fn is_memo(&self) -> bool {
        !self.is_folder
    }

    pub fn memo_count(&self) -> usize {
        if self.is_folder { self.count } else { 1 }
    }
}

pub type Node = MemoNode;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SearchHit {
    pub relative_path: String,
    pub title: String,
    pub snippet: String,
    /// 1-based line of the first matching body line; 0 when the title matched.
    pub line: usize,
}

/// Creates the vault root and its trash folder.
pub fn ensure_vault(root: &Path) -> io::Result<()> {
    fs::create_dir_all(root)?;
    fs::create_dir_all(trash_path(root))?;
    Ok(())
}

pub fn trash_path(root: &Path) -> PathBuf {
    root.join(TRASH_DIR)
}

/// Reads the vault. Missing roots are made first, so the first open of an
/// empty vault is an empty tree rather than an error.
pub fn scan_vault(root: &Path) -> io::Result<Vec<MemoNode>> {
    ensure_vault(root)?;
    scan_dir(root, root)
}

pub fn scan(root: &Path) -> io::Result<Vec<MemoNode>> {
    scan_vault(root)
}

/// Reads an existing vault without creating it. Shared Work folders use
/// this: a missing share must stay disconnected, not be made locally.
pub fn scan_existing(root: &Path) -> io::Result<Vec<MemoNode>> {
    if !root.is_dir() {
        return Err(io::Error::new(
            io::ErrorKind::NotFound,
            "memo folder is not connected",
        ));
    }
    scan_dir(root, root)
}

fn scan_dir(root: &Path, dir: &Path) -> io::Result<Vec<MemoNode>> {
    let mut folders = Vec::new();
    let mut memos = Vec::new();
    for entry in fs::read_dir(dir)? {
        let entry = entry?;
        let kind = entry.file_type()?;
        if kind.is_symlink() {
            continue;
        }
        let name = entry.file_name().to_string_lossy().to_string();
        if kind.is_dir() {
            if name.eq_ignore_ascii_case(TRASH_DIR) || name.eq_ignore_ascii_case(SYSTEM_DIR) {
                continue;
            }
            let children = scan_dir(root, &entry.path())?;
            let count = children.iter().map(MemoNode::memo_count).sum();
            folders.push(MemoNode {
                title: name.clone(),
                name,
                relative_path: relative_path(root, &entry.path())?,
                kind: NodeKind::Group,
                is_folder: true,
                children,
                count,
            });
        } else if kind.is_file() && is_markdown(&name) {
            let title = Path::new(&name)
                .file_stem()
                .map(|s| s.to_string_lossy().to_string())
                .unwrap_or_else(|| name.clone());
            memos.push(MemoNode {
                title,
                name,
                relative_path: relative_path(root, &entry.path())?,
                kind: NodeKind::Memo,
                is_folder: false,
                children: Vec::new(),
                count: 0,
            });
        }
    }
    folders.sort_by(|a, b| {
        sort_key(&a.name)
            .cmp(&sort_key(&b.name))
            .then_with(|| a.name.cmp(&b.name))
    });
    memos.sort_by(|a, b| {
        sort_key(&a.name)
            .cmp(&sort_key(&b.name))
            .then_with(|| a.name.cmp(&b.name))
    });
    folders.extend(memos);
    Ok(folders)
}

fn sort_key(name: &str) -> String {
    name.to_lowercase()
}

fn is_markdown(name: &str) -> bool {
    Path::new(name)
        .extension()
        .is_some_and(|ext| ext.eq_ignore_ascii_case("md"))
}

pub fn count_memos(nodes: &[MemoNode]) -> usize {
    nodes.iter().map(MemoNode::memo_count).sum()
}

pub fn flatten_memos(nodes: &[MemoNode], out: &mut Vec<MemoNode>) {
    for node in nodes {
        if node.is_folder {
            flatten_memos(&node.children, out);
        } else {
            out.push(node.clone());
        }
    }
}

/// Normalizes a first-generation relative path to `/` separators. Empty is
/// allowed (the root group); absolute paths, drive prefixes and traversal are
/// rejected.
pub fn normalize_relative_path(path: &str) -> Option<String> {
    let path = path.trim().replace('\\', "/");
    if path.is_empty() {
        return Some(String::new());
    }
    if path.starts_with('/') || path.as_bytes().get(1) == Some(&b':') || path.contains('\0') {
        return None;
    }
    let mut parts = Vec::new();
    for part in path.split('/') {
        if part.is_empty() || part == "." {
            continue;
        }
        if part == ".." {
            return None;
        }
        parts.push(part);
    }
    Some(parts.join("/"))
}

/// A safe path below `root` for a relative path. Empty addresses the root.
pub fn resolve_path(root: &Path, relative: &str) -> io::Result<PathBuf> {
    let relative = normalize_relative_path(relative)
        .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "path leaves the memo vault"))?;
    let mut path = root.to_path_buf();
    for part in relative.split('/').filter(|part| !part.is_empty()) {
        path.push(part);
    }
    Ok(path)
}

pub fn relative_path(root: &Path, full: &Path) -> io::Result<String> {
    let rest = full.strip_prefix(root).map_err(|_| {
        io::Error::new(
            io::ErrorKind::InvalidInput,
            "path is outside the memo vault",
        )
    })?;
    Ok(rest
        .components()
        .map(|part| part.as_os_str().to_string_lossy())
        .collect::<Vec<_>>()
        .join("/"))
}

/// Safe, portable file/folder name: Windows-invalid characters become `_`,
/// whitespace is collapsed and names are at most 80 characters.
pub fn normalize_name(name: &str) -> String {
    let mut value: String = name
        .trim()
        .chars()
        .map(|c| {
            if c.is_control() || matches!(c, '<' | '>' | ':' | '"' | '/' | '\\' | '|' | '?' | '*') {
                '_'
            } else {
                c
            }
        })
        .collect();
    value = value.split_whitespace().collect::<Vec<_>>().join(" ");
    if value.chars().count() > 80 {
        value = value
            .chars()
            .take(80)
            .collect::<String>()
            .trim()
            .to_string();
    }
    value = value.trim_matches(|c| c == '.' || c == ' ').to_string();
    if is_reserved_device(&value) {
        value.push('_');
    }
    value
}

fn is_reserved_device(name: &str) -> bool {
    let stem = name.split('.').next().unwrap_or(name);
    let upper = stem.to_ascii_uppercase();
    matches!(upper.as_str(), "CON" | "PRN" | "AUX" | "NUL")
        || (upper.len() == 4
            && (upper.starts_with("COM") || upper.starts_with("LPT"))
            && upper.as_bytes()[3].is_ascii_digit()
            && upper.as_bytes()[3] != b'0')
}

fn name_or(name: &str, fallback: &str) -> String {
    let name = normalize_name(name);
    if name.is_empty() {
        fallback.to_string()
    } else {
        name
    }
}

fn strip_md_extension(name: &str) -> &str {
    let Some(start) = name.len().checked_sub(3) else {
        return name;
    };
    match name.get(start..) {
        Some(tail) if tail.eq_ignore_ascii_case(".md") => &name[..start],
        _ => name,
    }
}

fn name_in_use(parent: &Path, name: &str, ignore: Option<&Path>) -> bool {
    let wanted = name.to_lowercase();
    let Ok(entries) = fs::read_dir(parent) else {
        return false;
    };
    for entry in entries.flatten() {
        if ignore.is_some_and(|ignore| same_path(&entry.path(), ignore)) {
            continue;
        }
        if entry.file_name().to_string_lossy().to_lowercase() == wanted {
            return true;
        }
    }
    false
}

fn unique_file_name_except(
    parent: &Path,
    title: &str,
    extension: &str,
    ignore: Option<&Path>,
) -> String {
    let title = name_or(title, DEFAULT_MEMO);
    let extension = if extension.starts_with('.') {
        extension.to_string()
    } else {
        format!(".{extension}")
    };
    let mut name = format!("{title}{extension}");
    let mut n = 2usize;
    while name_in_use(parent, &name, ignore) {
        name = format!("{title} ({n}){extension}");
        n += 1;
    }
    name
}

fn unique_group_name_except(parent: &Path, title: &str, ignore: Option<&Path>) -> String {
    let title = name_or(title, DEFAULT_GROUP);
    let mut name = title.clone();
    let mut n = 2usize;
    while name_in_use(parent, &name, ignore) {
        name = format!("{title} ({n})");
        n += 1;
    }
    name
}

pub fn unique_file_name(parent: &Path, title: &str, extension: &str) -> String {
    unique_file_name_except(parent, title, extension, None)
}

/// The file-name stem a memo title gets before any ` (2)` uniquifier:
/// `create_memo` and the legacy migration must agree on it so a resumed
/// migration can recognise the files an earlier run already made.
pub(crate) fn memo_base_name(title: &str) -> String {
    name_or(strip_md_extension(title), DEFAULT_MEMO)
}

pub fn unique_group_name(parent: &Path, title: &str) -> String {
    unique_group_name_except(parent, title, None)
}

/// Paths that name the same place on a case-insensitive Windows volume.
pub fn same_path(left: &Path, right: &Path) -> bool {
    if left == right {
        return true;
    }
    if let (Ok(left), Ok(right)) = (fs::canonicalize(left), fs::canonicalize(right)) {
        if left == right {
            return true;
        }
    }
    let normalize = |path: &Path| {
        path.to_string_lossy()
            .replace('\\', "/")
            .trim_end_matches('/')
            .to_lowercase()
    };
    normalize(left) == normalize(right)
}

/// The vault root and its trash are not ordinary groups or memos.
fn is_vault_system_path(root: &Path, path: &Path) -> bool {
    same_path(path, root) || path.starts_with(trash_path(root))
}

pub fn create_memo(root: &Path, parent_relative: &str, title: &str) -> io::Result<String> {
    ensure_vault(root)?;
    let parent = resolve_path(root, parent_relative)?;
    if parent.starts_with(trash_path(root)) {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "memos cannot be made inside the trash",
        ));
    }
    fs::create_dir_all(&parent)?;
    if !parent.is_dir() {
        return Err(io::Error::new(
            io::ErrorKind::NotADirectory,
            "memo group is not a folder",
        ));
    }
    let name = unique_file_name(&parent, strip_md_extension(title), ".md");
    let path = parent.join(name);
    fs::write(&path, b"")?;
    relative_path(root, &path)
}

pub fn create_group(root: &Path, parent_relative: &str, title: &str) -> io::Result<String> {
    ensure_vault(root)?;
    let parent = resolve_path(root, parent_relative)?;
    if parent.starts_with(trash_path(root)) {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "groups cannot be made inside the trash",
        ));
    }
    fs::create_dir_all(&parent)?;
    if !parent.is_dir() {
        return Err(io::Error::new(
            io::ErrorKind::NotADirectory,
            "memo group is not a folder",
        ));
    }
    let name = unique_group_name(&parent, title);
    let path = parent.join(name);
    fs::create_dir(&path)?;
    relative_path(root, &path)
}

pub fn read_memo(root: &Path, relative: &str) -> io::Result<String> {
    Ok(read_memo_checked(root, relative)?.0)
}

/// The memo text and whether bytes that were not UTF-8 were replaced.
/// A leading BOM is removed either way; a file that is only a BOM is not lossy.
pub fn read_memo_checked(root: &Path, relative: &str) -> io::Result<(String, bool)> {
    let path = resolve_path(root, relative)?;
    let bytes = fs::read(path)?;
    let (text, lossy) = match String::from_utf8(bytes) {
        Ok(text) => (text, false),
        Err(err) => (String::from_utf8_lossy(err.as_bytes()).into_owned(), true),
    };
    Ok((
        text.strip_prefix('\u{feff}').unwrap_or(&text).to_string(),
        lossy,
    ))
}

pub fn write_memo(root: &Path, relative: &str, text: &str) -> io::Result<()> {
    let path = resolve_path(root, relative)?;
    if path.starts_with(trash_path(root)) {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "memos in the trash are read-only",
        ));
    }
    if path
        .extension()
        .is_none_or(|ext| !ext.eq_ignore_ascii_case("md"))
    {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "a memo must be a .md file",
        ));
    }
    if path.is_file() {
        let existing = fs::read(&path)?;
        if std::str::from_utf8(&existing).is_err() {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "refusing to overwrite a memo that is not valid UTF-8",
            ));
        }
    }
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    write_atomic(&path, text.as_bytes())
}

fn temp_name(path: &Path) -> PathBuf {
    let file = path.file_name().unwrap_or_default().to_string_lossy();
    path.with_file_name(format!(".{file}.{}.tmp", std::process::id()))
}

/// Writes `bytes` to a temporary file beside `path`, then renames it into place.
/// The temporary name is `.{file}.{pid}.tmp`, so a retry replaces the previous
/// attempt instead of leaving another file behind.
///
/// A failed rename leaves the destination untouched and keeps the finished
/// temporary file; its path is included in the error. A failure while writing
/// the temporary file removes that partial file.
pub fn write_atomic(path: &Path, bytes: &[u8]) -> io::Result<()> {
    let temp = temp_name(path);
    if let Err(e) = fs::write(&temp, bytes) {
        let _ = fs::remove_file(&temp);
        return Err(e);
    }
    if let Err(e) = fs::rename(&temp, path) {
        return Err(io::Error::new(
            e.kind(),
            format!("{e}; temporary file kept at {}", temp.display()),
        ));
    }
    Ok(())
}

pub fn rename(root: &Path, relative: &str, new_title: &str) -> io::Result<String> {
    let source = resolve_path(root, relative)?;
    if is_vault_system_path(root, &source) {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "the vault or trash cannot be renamed",
        ));
    }
    let metadata = fs::symlink_metadata(&source)?;
    if metadata.file_type().is_symlink() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "links are not memos",
        ));
    }
    let parent = source.parent().ok_or_else(|| {
        io::Error::new(
            io::ErrorKind::InvalidInput,
            "the vault itself cannot be renamed",
        )
    })?;
    let is_folder = metadata.is_dir();
    let title = if is_folder {
        new_title.to_string()
    } else {
        strip_md_extension(new_title).to_string()
    };
    let name = if is_folder {
        unique_group_name_except(parent, &title, Some(&source))
    } else {
        unique_file_name_except(parent, &title, ".md", Some(&source))
    };
    let destination = parent.join(name);
    if destination != source {
        fs::rename(&source, &destination)?;
    }
    relative_path(root, &destination)
}

pub fn move_to_group(
    root: &Path,
    source_relative: &str,
    target_group_relative: &str,
) -> io::Result<String> {
    let source = resolve_path(root, source_relative)?;
    let target = resolve_path(root, target_group_relative)?;
    let metadata = fs::symlink_metadata(&source)?;
    if is_vault_system_path(root, &source) || target.starts_with(trash_path(root)) {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "the vault or trash cannot be moved",
        ));
    }
    if metadata.file_type().is_symlink() || !target.is_dir() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "not a memo or group",
        ));
    }
    if !target.starts_with(root) {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "target leaves the memo vault",
        ));
    }
    if metadata.is_dir() {
        let source_lower = source.to_string_lossy().to_lowercase();
        let target_lower = target.to_string_lossy().to_lowercase();
        let base = source_lower.trim_end_matches(['/', '\\']).to_string();
        if target_lower == source_lower
            || target_lower.starts_with(&format!("{base}/"))
            || target_lower.starts_with(&format!("{base}\\"))
        {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "a group cannot move into itself",
            ));
        }
    }
    if source
        .parent()
        .is_some_and(|parent| same_path(parent, &target))
    {
        return relative_path(root, &source);
    }
    let file_name = source
        .file_name()
        .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "the vault itself cannot move"))?
        .to_string_lossy()
        .to_string();
    let destination = if metadata.is_dir() {
        target.join(unique_group_name(&target, &file_name))
    } else {
        let stem = Path::new(&file_name)
            .file_stem()
            .map(|s| s.to_string_lossy().to_string())
            .unwrap_or_else(|| file_name.clone());
        target.join(unique_file_name(&target, &stem, ".md"))
    };
    fs::rename(&source, &destination)?;
    relative_path(root, &destination)
}

pub fn duplicate_memo(root: &Path, relative: &str) -> io::Result<String> {
    let source = resolve_path(root, relative)?;
    if is_vault_system_path(root, &source)
        || !source.is_file()
        || !is_markdown(&source.file_name().unwrap_or_default().to_string_lossy())
    {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "only memos can be duplicated",
        ));
    }
    let parent = source
        .parent()
        .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "memo has no folder"))?;
    let stem = source
        .file_stem()
        .map(|s| s.to_string_lossy().to_string())
        .unwrap_or_else(|| DEFAULT_MEMO.to_string());
    let destination = parent.join(unique_file_name(parent, &stem, ".md"));
    fs::copy(&source, &destination)?;
    relative_path(root, &destination)
}

pub fn move_to_trash(root: &Path, relative: &str) -> io::Result<PathBuf> {
    move_to_trash_at(root, relative, Local::now())
}

pub fn move_to_trash_at(root: &Path, relative: &str, now: DateTime<Local>) -> io::Result<PathBuf> {
    ensure_vault(root)?;
    move_to_trash_into(root, relative, &trash_path(root), now)
}

/// Moves into a chosen trash folder. Shared Work folders keep theirs in
/// `.scrollpocket/trash`, local ones in `.trash`.
pub fn move_to_trash_into(
    root: &Path,
    relative: &str,
    trash: &Path,
    now: DateTime<Local>,
) -> io::Result<PathBuf> {
    fs::create_dir_all(trash)?;
    let source = resolve_path(root, relative)?;
    if same_path(&source, root) || source.starts_with(trash) {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "the vault or trash cannot be trashed",
        ));
    }
    let metadata = fs::symlink_metadata(&source)?;
    if metadata.file_type().is_symlink() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "links are not memos",
        ));
    }
    let is_folder = metadata.is_dir();
    let original = source
        .file_name()
        .map(|s| s.to_string_lossy().to_string())
        .unwrap_or_else(|| DEFAULT_GROUP.to_string());
    let mut safe = normalize_name(&original);
    if safe.is_empty() {
        safe = if is_folder {
            DEFAULT_GROUP.into()
        } else {
            DEFAULT_MEMO.into()
        };
    }
    if !is_folder && !safe.to_ascii_lowercase().ends_with(".md") {
        safe.push_str(".md");
    }
    let stamp = format!(
        "{}_{:03}",
        now.format("%Y%m%d_%H%M%S"),
        now.timestamp_subsec_millis()
    );
    let mut destination = trash.join(format!("{stamp}_{safe}"));
    let mut n = 2usize;
    while destination.exists() {
        let name = if is_folder {
            format!("{safe} ({n})")
        } else {
            let stem = Path::new(&safe)
                .file_stem()
                .map(|s| s.to_string_lossy().to_string())
                .unwrap_or_else(|| safe.clone());
            format!("{stem} ({n}).md")
        };
        destination = trash.join(format!("{stamp}_{name}"));
        n += 1;
    }
    fs::rename(&source, &destination)?;
    Ok(destination)
}

/// Searches titles and bodies. All whitespace-separated words must match;
/// a word can match the title while another matches the body.
pub fn search(root: &Path, query: &str) -> io::Result<Vec<SearchHit>> {
    ensure_vault(root)?;
    let terms: Vec<String> = query.split_whitespace().map(str::to_lowercase).collect();
    let mut nodes = Vec::new();
    flatten_memos(&scan_vault(root)?, &mut nodes);
    let mut hits = Vec::new();
    for node in nodes {
        let title = node.title.clone();
        let title_lower = title.to_lowercase();
        let text = read_memo(root, &node.relative_path).unwrap_or_default();
        let body_lower = text.to_lowercase();
        if !terms
            .iter()
            .all(|term| title_lower.contains(term) || body_lower.contains(term))
        {
            continue;
        }
        let mut snippet = String::new();
        let mut line_no = 0usize;
        if !terms.is_empty() {
            'lines: for (i, line) in text.lines().enumerate() {
                let lower = line.to_lowercase();
                if terms.iter().any(|term| lower.contains(term)) {
                    snippet = line.trim().chars().take(140).collect();
                    line_no = i + 1;
                    break 'lines;
                }
            }
        }
        if snippet.is_empty() && terms.iter().any(|term| title_lower.contains(term)) {
            line_no = 0;
        }
        hits.push(SearchHit {
            relative_path: node.relative_path,
            title,
            snippet,
            line: line_no,
        });
    }
    hits.sort_by(|a, b| {
        a.title
            .to_lowercase()
            .cmp(&b.title.to_lowercase())
            .then_with(|| {
                a.relative_path
                    .to_lowercase()
                    .cmp(&b.relative_path.to_lowercase())
            })
    });
    Ok(hits)
}

pub fn search_vault(root: &Path, query: &str) -> io::Result<Vec<SearchHit>> {
    search(root, query)
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::TimeZone;

    static NEXT_DIR: AtomicUsize = AtomicUsize::new(0);

    struct TempDir(PathBuf);

    impl TempDir {
        fn new(name: &str) -> TempDir {
            let dir = std::env::temp_dir().join(format!(
                "scrollpocket2-memo-{name}-{}-{}",
                std::process::id(),
                NEXT_DIR.fetch_add(1, Ordering::Relaxed)
            ));
            let _ = fs::remove_dir_all(&dir);
            fs::create_dir_all(&dir).unwrap();
            TempDir(dir)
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

    fn write(path: &Path, text: &str) {
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).unwrap();
        }
        fs::write(path, text).unwrap();
    }

    #[test]
    fn the_tree_has_groups_nested_memos_counts_and_ignores_system_folders() {
        let temp = TempDir::new("tree");
        let root = temp.path();
        write(&root.join("Zeta.md"), "z");
        write(&root.join("Alpha/one.md"), "1");
        write(&root.join("Alpha/Nested/two.MD"), "2");
        write(&root.join("Alpha/Nested/not.txt"), "no");
        write(&root.join("Beta/three.md"), "3");
        write(&root.join(".trash/old.md"), "old");
        write(&root.join(".scrollpocket/lock.md"), "lock");
        let tree = scan_vault(root).unwrap();
        let names: Vec<_> = tree.iter().map(|n| n.name.as_str()).collect();
        assert_eq!(names, ["Alpha", "Beta", "Zeta.md"]);
        assert_eq!(tree[0].count, 2);
        assert_eq!(tree[0].children[0].name, "Nested");
        assert_eq!(tree[0].children[0].count, 1);
        assert_eq!(tree[0].children[1].title, "one");
        assert_eq!(tree[2].title, "Zeta");
        assert!(trash_path(root).is_dir());
    }

    #[test]
    fn creating_memos_and_groups_uses_unique_safe_names() {
        let temp = TempDir::new("create");
        let root = temp.path();
        let first = create_memo(root, "", "Ideas").unwrap();
        let second = create_memo(root, "", "Ideas").unwrap();
        assert_eq!(first, "Ideas.md");
        assert_eq!(second, "Ideas (2).md");
        assert_eq!(fs::read_to_string(root.join(first)).unwrap(), "");
        let group = create_group(root, "", "A/B: *group*").unwrap();
        assert_eq!(group, "A_B_ _group_");
        let child = create_memo(root, &group, "Ideas").unwrap();
        assert_eq!(child, "A_B_ _group_/Ideas.md");
        assert!(root.join(child).is_file());
    }

    #[test]
    fn renaming_keeps_md_and_does_not_collide_with_itself_or_another_memo() {
        let temp = TempDir::new("rename");
        let root = temp.path();
        write(&root.join("Old.md"), "old");
        write(&root.join("Taken.md"), "taken");
        assert_eq!(rename(root, "Old.md", "New").unwrap(), "New.md");
        assert!(root.join("New.md").is_file());
        assert!(!root.join("Old.md").exists());
        assert_eq!(rename(root, "New.md", "New").unwrap(), "New.md");
        assert_eq!(rename(root, "New.md", "Taken").unwrap(), "Taken (2).md");
        assert_eq!(rename(root, "Taken (2).md", "CON").unwrap(), "CON_.md");
    }

    #[test]
    fn moving_a_memo_into_a_group_uses_unique_names_and_rejects_bad_targets() {
        let temp = TempDir::new("move");
        let root = temp.path();
        create_group(root, "", "A").unwrap();
        create_group(root, "", "B").unwrap();
        write(&root.join("A/note.md"), "one");
        write(&root.join("B/note.md"), "two");
        assert_eq!(
            move_to_group(root, "A/note.md", "B").unwrap(),
            "B/note (2).md"
        );
        assert_eq!(
            fs::read_to_string(root.join("B/note (2).md")).unwrap(),
            "one"
        );
        assert_eq!(
            move_to_group(root, "B/note (2).md", "").unwrap(),
            "note (2).md"
        );
        assert!(move_to_group(root, "A", "A/Nested").is_err());
        assert!(move_to_group(root, "A", "Missing").is_err());
    }

    #[test]
    fn duplicating_copies_the_bytes_and_picks_a_free_name() {
        let temp = TempDir::new("duplicate");
        let root = temp.path();
        write(&root.join("List.md"), "milk\nbread\n");
        assert_eq!(duplicate_memo(root, "List.md").unwrap(), "List (2).md");
        assert_eq!(
            fs::read_to_string(root.join("List (2).md")).unwrap(),
            "milk\nbread\n"
        );
        assert_eq!(duplicate_memo(root, "List.md").unwrap(), "List (3).md");
    }

    #[test]
    fn deleted_memos_and_groups_move_to_trash_with_a_timestamp_prefix() {
        let temp = TempDir::new("trash");
        let root = temp.path();
        write(&root.join("Folder/note.md"), "body");
        write(&root.join("loose.md"), "loose");
        let at = Local.with_ymd_and_hms(2026, 12, 11, 13, 14, 15).unwrap()
            + chrono::Duration::milliseconds(42);
        let trashed = move_to_trash_at(root, "loose.md", at).unwrap();
        assert_eq!(
            trashed.file_name().unwrap().to_string_lossy(),
            "20261211_131415_042_loose.md"
        );
        assert_eq!(fs::read_to_string(&trashed).unwrap(), "loose");
        assert!(!root.join("loose.md").exists());
        let folder = move_to_trash_at(root, "Folder", at).unwrap();
        assert_eq!(
            folder.file_name().unwrap().to_string_lossy(),
            "20261211_131415_042_Folder"
        );
        assert!(folder.join("note.md").is_file());
        assert!(move_to_trash_at(root, ".trash", at).is_err());
    }

    #[test]
    fn search_matches_title_and_body_with_all_words_and_skips_trash() {
        let temp = TempDir::new("search");
        let root = temp.path();
        write(&root.join("Projects/Trip.md"), "Book the night train\n");
        write(&root.join("Projects/Other.md"), "Train tickets and hotel\n");
        write(&root.join(".trash/Train.md"), "night train\n");
        let hits = search(root, "train").unwrap();
        assert_eq!(hits.len(), 2);
        assert_eq!(hits[0].title, "Other");
        assert_eq!(hits[1].title, "Trip");
        let both = search(root, "night train").unwrap();
        assert_eq!(both.len(), 1);
        assert_eq!(both[0].relative_path, "Projects/Trip.md");
        assert_eq!(both[0].line, 1);
        let all = search(root, "train tickets hotel").unwrap();
        assert!(all[0].snippet.contains("Train tickets"));
    }

    #[test]
    fn path_names_cannot_escape_the_vault() {
        let temp = TempDir::new("paths");
        let root = temp.path();
        assert!(resolve_path(root, "../outside").is_err());
        assert!(resolve_path(root, "C:/outside").is_err());
        assert!(resolve_path(root, "/outside").is_err());
        assert_eq!(
            resolve_path(root, "A\\B/note.md").unwrap(),
            root.join("A").join("B").join("note.md")
        );
        assert_eq!(
            normalize_relative_path("A\\B//note.md").as_deref(),
            Some("A/B/note.md")
        );
        assert_eq!(normalize_relative_path("").as_deref(), Some(""));
    }

    #[test]
    fn reserved_names_and_unusual_whitespace_are_made_safe() {
        assert_eq!(normalize_name("  a   b\t"), "a b");
        assert_eq!(normalize_name("a/b:c"), "a_b_c");
        assert_eq!(normalize_name("NUL"), "NUL_");
        assert_eq!(normalize_name("  ..  "), "");
        assert_eq!(normalize_name(".trash"), "trash");
    }

    #[test]
    fn system_paths_and_case_varied_extensions_are_handled() {
        let temp = TempDir::new("system");
        let root = temp.path();
        write(&root.join("A/old.MD"), "body");
        assert_eq!(rename(root, "A/old.MD", "new.Md").unwrap(), "A/new.md");
        assert!(root.join("A/new.md").is_file());
        assert!(rename(root, "", "elsewhere").is_err());
        assert!(rename(root, ".trash", "elsewhere").is_err());
        assert!(move_to_group(root, ".trash", "A").is_err());
        assert!(duplicate_memo(root, ".trash").is_err());
    }

    #[test]
    fn md_extension_is_stripped_only_on_a_char_boundary() {
        assert_eq!(strip_md_extension("メモ1"), "メモ1");
        assert_eq!(strip_md_extension("노트1"), "노트1");
        assert_eq!(strip_md_extension("あa"), "あa");
        assert_eq!(strip_md_extension("会議2"), "会議2");
        assert_eq!(strip_md_extension("note.md"), "note");
        assert_eq!(strip_md_extension("note.MD"), "note");
        assert_eq!(strip_md_extension("メモ.md"), "メモ");
        assert_eq!(strip_md_extension("md"), "md");

        let temp = TempDir::new("boundary");
        let root = temp.path();
        for title in ["メモ1", "노트1", "あa", "会議2"] {
            let relative = create_memo(root, "", title).unwrap();
            assert!(relative.starts_with(title), "{relative}");
        }
    }

    #[test]
    fn a_failed_rename_keeps_the_temporary_file_and_the_destination() {
        let temp = TempDir::new("atomic-fail");
        let dest = temp.path().join("note.md");
        fs::create_dir(&dest).unwrap();
        let kept = dest.join("keep.txt");
        fs::write(&kept, b"original").unwrap();
        let err = write_atomic(&dest, b"new bytes").unwrap_err();
        let tmp = temp
            .path()
            .join(format!(".note.md.{}.tmp", std::process::id()));
        assert!(err.to_string().contains(&tmp.display().to_string()), "{err}");
        assert_eq!(fs::read(&kept).unwrap(), b"original");
        assert_eq!(fs::read(&tmp).unwrap(), b"new bytes");
        assert!(write_atomic(&dest, b"second").is_err());
        assert_eq!(fs::read(&tmp).unwrap(), b"second");
        assert_eq!(fs::read(&kept).unwrap(), b"original");
    }

    #[test]
    fn write_atomic_replaces_a_file_and_leaves_no_temporary() {
        let temp = TempDir::new("atomic-ok");
        let path = temp.path().join("note.md");
        fs::write(&path, b"old").unwrap();
        write_atomic(&path, b"new").unwrap();
        assert_eq!(fs::read(&path).unwrap(), b"new");
        assert!(!temp
            .path()
            .join(format!(".note.md.{}.tmp", std::process::id()))
            .exists());
    }

    #[test]
    fn a_non_utf8_memo_is_shown_as_lossy_and_not_overwritten() {
        let temp = TempDir::new("lossy-memo");
        let root = temp.path();
        let rel = "legacy.md";
        let original = [0x82u8, 0xA0, 0x82, 0xA2];
        fs::write(root.join(rel), original).unwrap();
        let (text, lossy) = read_memo_checked(root, rel).unwrap();
        assert!(lossy);
        assert_eq!(read_memo(root, rel).unwrap(), text);
        let err = write_memo(root, rel, "新しい").unwrap_err();
        assert!(err.to_string().contains("not valid UTF-8"), "{err}");
        assert_eq!(fs::read(root.join(rel)).unwrap(), original);

        fs::write(root.join("bom.md"), "\u{feff}こんにちは").unwrap();
        let (text, lossy) = read_memo_checked(root, "bom.md").unwrap();
        assert!(!lossy);
        assert_eq!(text, "こんにちは");
        fs::write(root.join("bom-only.md"), "\u{feff}").unwrap();
        let (text, lossy) = read_memo_checked(root, "bom-only.md").unwrap();
        assert!(!lossy);
        assert!(text.is_empty());

        let rel = create_memo(root, "", "メモ").unwrap();
        write_memo(root, &rel, "日本語と한국어\u{FFFD}").unwrap();
        let (text, lossy) = read_memo_checked(root, &rel).unwrap();
        assert!(!lossy);
        assert_eq!(text, "日本語と한국어\u{FFFD}");
    }
}
