//! ファイルシェルフ。島にドロップされたファイルをここに置き、後で開く・
//! ドラッグアウト・忘れることができる。保存するのはデータルートの
//! `shelf.json` に記録した場所だけで、ファイル自体は動かさない。

pub mod drop;
pub mod panel;

use std::collections::HashSet;
use std::io::ErrorKind;
use std::path::Path;
use std::time::Duration;

use serde::{Deserialize, Serialize};
use windows::Win32::Foundation::HWND;
use windows::Win32::System::Com::{COINIT_APARTMENTTHREADED, CoInitializeEx, CoTaskMemFree};
use windows::Win32::UI::Shell::{
    IShellItem, SHCreateItemFromParsingName, SHGetIDListFromObject, SHOpenFolderAndSelectItems, ShellExecuteW,
};
use windows::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;
use windows::core::{HSTRING, Result, w};

use crate::config::Theme;
use crate::events::{AppEvent, EventSender};
use crate::i18n::{self, Language, key};
use crate::log;
use crate::render::image::{icon_pixels, thumbnail_pixels};
use crate::render::device::RenderDevice;
use crate::sticky::menu::{self, MenuItem};

pub const MOST: usize = 60;
/// Pictures are kept at this size (px) and drawn smaller.
const PICTURE_PX: i32 = 112;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Item {
    pub path: String,
    /// It was dragged out: when it is gone, it was moved.
    #[serde(default)]
    pub out: bool,
}

impl Item {
    pub fn name(&self) -> String {
        // A whole drive has no name of its own.
        Path::new(&self.path).file_name().map_or_else(|| self.path.clone(), |n| n.to_string_lossy().into_owned())
    }
}

/// What is kept.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Shelf {
    pub items: Vec<Item>,
    /// Dragged out, files are moved as with cut and paste; otherwise they are
    /// copied, and stay here for the next place.
    pub moves: bool,
}

/// What the background found about the files, and their sizes in bytes.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Looked {
    pub there: Vec<(String, bool)>,
    pub sizes: Vec<(String, u64)>,
}

/// News from a drag over the island, and from the background.
#[derive(Debug)]
pub enum News {
    /// Files are over the island, at a point of the screen. `convert`: some
    /// of them can be converted.
    Over { x: i32, y: i32, convert: bool },
    Left,
    Dropped { files: Vec<String>, x: i32, y: i32, convert: bool },
    /// Those looked for, whether they are still there, and their sizes.
    Looked(Looked),
    Picture { of: String, size: (u32, u32), pixels: Vec<u8> },
}

pub fn same(a: &str, b: &str) -> bool {
    a.to_lowercase() == b.to_lowercase()
}

/// The result of adding dropped paths.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Added {
    pub items: Vec<Item>,
    pub added: usize,
    pub duplicates: usize,
    pub full: bool,
}

/// Adds paths once, case-insensitively. Duplicates are skipped; a path that
/// was on the shelf already is wanted again after being dragged out.
pub fn add(list: &[Item], files: &[String]) -> Added {
    let mut out = Added { items: list.to_vec(), ..Added::default() };
    for f in files {
        if f.trim().is_empty() {
            continue;
        }
        if let Some(i) = out.items.iter_mut().find(|i| same(&i.path, f)) {
            i.out = false;
            out.duplicates += 1;
        } else if out.items.len() < MOST {
            out.items.push(Item { path: f.clone(), out: false });
            out.added += 1;
        } else {
            out.full = true;
            break;
        }
    }
    out
}

/// The list with `files` at its end, without doubles; false: not all fit.
pub fn with(list: &[Item], files: &[String]) -> (Vec<Item>, bool) {
    let added = add(list, files);
    (added.items, !added.full)
}

/// The selected paths, and the anchor a Shift+click extends from.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Selection {
    pub paths: HashSet<String>,
    pub anchor: Option<String>,
}

impl Selection {
    pub fn contains(&self, path: &str) -> bool {
        self.paths.contains(path)
    }

    pub fn len(&self) -> usize {
        self.paths.len()
    }

    pub fn is_empty(&self) -> bool {
        self.paths.is_empty()
    }

    pub fn clear(&mut self) {
        self.paths.clear();
        self.anchor = None;
    }
}

/// A click on `clicked`: plain selects one, Ctrl toggles, Shift selects the
/// range from the anchor, and Ctrl+Shift adds that range.
pub fn click_selection(paths: &[String], current: &Selection, clicked: &str, ctrl: bool, shift: bool) -> Selection {
    let Some(at) = paths.iter().position(|p| p == clicked) else { return current.clone() };
    if shift {
        let anchor_at = current.anchor.as_ref().and_then(|a| paths.iter().position(|p| p == a)).unwrap_or(at);
        let anchor = paths[anchor_at].clone();
        let (from, to) = if anchor_at <= at { (anchor_at, at) } else { (at, anchor_at) };
        let mut next = if ctrl { current.clone() } else { Selection::default() };
        next.paths.extend(paths[from..=to].iter().cloned());
        next.anchor = Some(anchor);
        return next;
    }
    if ctrl {
        let mut next = current.clone();
        if !next.paths.remove(clicked) {
            next.paths.insert(clicked.to_string());
        }
        next.anchor = Some(clicked.to_string());
        return next;
    }
    Selection { paths: [clicked.to_string()].into_iter().collect(), anchor: Some(clicked.to_string()) }
}

/// Everything selected, with the first path as the anchor.
pub fn all_selection(paths: &[String]) -> Selection {
    Selection { paths: paths.iter().cloned().collect(), anchor: paths.first().cloned() }
}

/// A short size: bytes below 1 KiB, then binary KB, MB, GB…
pub fn size_text(bytes: u64) -> String {
    crate::clipboard::preview::format_bytes(bytes)
}

/// "3 items · 12 MB" (or the Japanese / Korean form).
pub fn status_line_in(language: Language, count: usize, bytes: u64) -> String {
    let size = size_text(bytes);
    match language {
        Language::Ja => format!("{count} 件 · {size}"),
        Language::Ko => format!("{count}개 · {size}"),
        Language::En if count == 1 => format!("1 item · {size}"),
        Language::En => format!("{count} items · {size}"),
    }
}

/// How many are selected, in the shelf's own words.
pub fn selected_label_in(language: Language, count: usize) -> String {
    match language {
        Language::Ja => format!("{count} 件選択"),
        Language::Ko => format!("{count}개 선택"),
        Language::En => format!("{count} selected"),
    }
}

/// What just happened, shown before the count and size in the status line.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Notice {
    Dropped { added: usize, duplicates: usize, full: bool },
    Copied { files: usize, missing: usize },
    CopiedPath,
    Removed(usize),
    RemovedMissing(usize),
    Cleared(usize),
    Moved(usize),
    Opened { opened: usize, missing: usize, failed: usize },
    Missing(usize),
    Full,
    HoldToDrag,
    NothingToDrag,
    CopyFailed,
    OpenFailed,
}

impl Notice {
    pub fn text_in(&self, language: Language) -> String {
        let tr = |k| i18n::text_in(language, k);
        let missing_text = |n: usize| match language {
            Language::Ja => format!("{n} 件が見つかりません"),
            Language::Ko => format!("{n}개 없음"),
            Language::En => format!("{n} missing"),
        };
        match *self {
            Notice::Dropped { added, duplicates, full } => {
                if full && added == 0 && duplicates == 0 {
                    return tr(key::SHELF_FULL).to_string();
                }
                let mut text = match language {
                    Language::Ja => match (added, duplicates) {
                        (0, 0) => tr(key::SHELF_NOTHING_TO_ADD).to_string(),
                        (a, 0) => format!("{a} 件追加"),
                        (0, d) => format!("重複 {d} 件をスキップしました"),
                        (a, d) => format!("{a} 件追加 / 重複 {d} 件をスキップしました"),
                    },
                    Language::Ko => match (added, duplicates) {
                        (0, 0) => tr(key::SHELF_NOTHING_TO_ADD).to_string(),
                        (a, 0) => format!("{a}개 추가"),
                        (0, d) => format!("중복 {d}개 건너뜀"),
                        (a, d) => format!("{a}개 추가 / 중복 {d}개 건너뜀"),
                    },
                    Language::En => match (added, duplicates) {
                        (0, 0) => tr(key::SHELF_NOTHING_TO_ADD).to_string(),
                        (a, 0) => format!("Added {a}"),
                        (0, 1) => "1 duplicate skipped".to_string(),
                        (0, d) => format!("{d} duplicates skipped"),
                        (a, 1) => format!("Added {a}, 1 duplicate skipped"),
                        (a, d) => format!("Added {a}, {d} duplicates skipped"),
                    },
                };
                if full {
                    text.push_str(" · ");
                    text.push_str(tr(key::SHELF_FULL));
                }
                text
            }
            Notice::Copied { files: 0, missing } => missing_text(missing),
            Notice::Copied { files, missing } => {
                let mut text = match language {
                    Language::Ja => format!("{files} 件コピーしました"),
                    Language::Ko => format!("{files}개 복사됨"),
                    Language::En if files == 1 => "Copied 1 file".to_string(),
                    Language::En => format!("Copied {files} files"),
                };
                if missing > 0 {
                    text.push_str(" · ");
                    text.push_str(&missing_text(missing));
                }
                text
            }
            Notice::CopiedPath => tr(key::SHELF_PATHS_COPIED).to_string(),
            Notice::Removed(0) | Notice::RemovedMissing(0) => String::new(),
            Notice::Removed(n) => match language {
                Language::Ja => format!("{n} 件削除しました"),
                Language::Ko => format!("{n}개 제거됨"),
                Language::En if n == 1 => "Removed 1 item".to_string(),
                Language::En => format!("Removed {n} items"),
            },
            Notice::RemovedMissing(n) => match language {
                Language::Ja => format!("見つからない {n} 件を削除しました"),
                Language::Ko => format!("없는 항목 {n}개 제거됨"),
                Language::En if n == 1 => "Removed 1 missing item".to_string(),
                Language::En => format!("Removed {n} missing items"),
            },
            Notice::Cleared(n) => match language {
                Language::Ja => format!("{n} 件クリアしました"),
                Language::Ko => format!("{n}개 지움"),
                Language::En if n == 1 => "Cleared 1 item".to_string(),
                Language::En => format!("Cleared {n} items"),
            },
            Notice::Moved(n) => match language {
                Language::Ja => format!("{n} 件移動しました"),
                Language::Ko => format!("{n}개 이동됨"),
                Language::En if n == 1 => "Moved 1 item".to_string(),
                Language::En => format!("Moved {n} items"),
            },
            Notice::Opened { opened: 0, missing, failed } => {
                if failed > 0 { tr(key::SHELF_OPEN_FAILED).to_string() } else { missing_text(missing) }
            }
            Notice::Opened { opened, missing, failed } => {
                let mut text = match language {
                    Language::Ja => format!("{opened} 件開きました"),
                    Language::Ko => format!("{opened}개 열림"),
                    Language::En if opened == 1 => "Opened 1 item".to_string(),
                    Language::En => format!("Opened {opened} items"),
                };
                if missing > 0 {
                    text.push_str(" · ");
                    text.push_str(&missing_text(missing));
                }
                if failed > 0 {
                    text.push_str(" · ");
                    text.push_str(tr(key::SHELF_OPEN_FAILED));
                }
                text
            }
            Notice::Missing(n) => missing_text(n),
            Notice::Full => tr(key::SHELF_FULL).to_string(),
            Notice::HoldToDrag => tr(key::SHELF_HOLD_TO_DRAG).to_string(),
            Notice::NothingToDrag => tr(key::SHELF_NOTHING_TO_DRAG).to_string(),
            Notice::CopyFailed => tr(key::SHELF_COPY_FAILED).to_string(),
            Notice::OpenFailed => tr(key::SHELF_OPEN_FAILED).to_string(),
        }
    }
}

/// Those that were dragged out and aren't there any more were moved.
pub fn without_moved(list: &[Item], looked: &[(String, bool)]) -> Vec<Item> {
    let gone = |i: &Item| looked.iter().any(|(p, there)| !there && same(p, &i.path));
    list.iter().filter(|i| !(i.out && gone(i))).cloned().collect()
}

fn is_there(path: &str) -> bool {
    !matches!(std::fs::symlink_metadata(path), Err(e) if e.kind() == ErrorKind::NotFound)
}

/// Looks in the background (after `wait`) whether files are still there, how
/// large they are, and for pictures of those in `bare`.
fn look(all: Vec<String>, bare: Vec<String>, wait: Duration, tx: EventSender) {
    let spawned = std::thread::Builder::new().name("shelf".into()).spawn(move || {
        unsafe {
            let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        }
        std::thread::sleep(wait);
        let mut looked = Looked::default();
        for path in all {
            let there = is_there(&path);
            let size = std::fs::metadata(&path).ok().filter(|m| m.is_file()).map_or(0, |m| m.len());
            looked.there.push((path.clone(), there));
            looked.sizes.push((path, size));
        }
        tx.send(AppEvent::Shelf(News::Looked(looked)));
        for of in bare {
            match thumbnail_pixels(&of, PICTURE_PX).or_else(|_| icon_pixels(&of, PICTURE_PX)) {
                Ok((w, h, pixels)) => tx.send(AppEvent::Shelf(News::Picture { of, size: (w, h), pixels })),
                Err(e) => log::debug(&format!("shelf: no picture: {e}")),
            }
        }
    });
    if let Err(e) = spawned {
        log::debug(&format!("shelf thread failed: {e}"));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn s(v: &[&str]) -> Vec<String> {
        v.iter().map(|x| x.to_string()).collect()
    }

    fn paths(l: &[Item]) -> Vec<&str> {
        l.iter().map(|i| i.path.as_str()).collect()
    }

    #[test]
    fn context_menu_entries_keep_zero_as_a_real_id() {
        let items = context_menu_items(&[(0, "root"), (7, "open")]);
        assert_eq!(
            items,
            vec![MenuItem::action("0", "root"), MenuItem::action("7", "open")]
        );
        assert!(items.iter().all(|item| !matches!(item, MenuItem::Separator)));
    }

    #[test]
    fn files_are_there_once_and_not_more_than_fit() {
        let (a, all) = with(&[], &s(&["D:/a.txt", "D:/b.txt", "d:/A.TXT"]));
        assert_eq!((paths(&a), all), (vec!["D:/a.txt", "D:/b.txt"], true));
        let many: Vec<String> = (0..MOST + 1).map(|i| format!("{i}")).collect();
        let (b, all) = with(&[], &many);
        assert_eq!((b.len(), all), (MOST, false));
        // One that is there already still counts as taken.
        assert!(with(&b, &s(&["3"])).1);
    }

    #[test]
    fn only_those_dragged_out_leave_when_they_are_gone() {
        let item = |p: &str, out| Item { path: p.into(), out };
        let list = [item("moved", true), item("copied", true), item("on a stick", false)];
        let looked = [("moved".to_string(), false), ("copied".into(), true), ("on a stick".into(), false)];
        assert_eq!(paths(&without_moved(&list, &looked)), ["copied", "on a stick"]);
        // Dropped on the shelf again before it was looked for.
        let (again, _) = with(&list, &s(&["moved"]));
        assert_eq!(without_moved(&again, &looked).len(), 3);
    }

    #[test]
    fn files_are_found_or_not() {
        assert!(is_there(&std::env::temp_dir().to_string_lossy()));
        assert!(!is_there(&kept_name()));
    }

    fn kept_name() -> String {
        crate::kept::test_file("shelf-none").to_string_lossy().into_owned()
    }

    #[test]
    fn names_are_the_last_part() {
        let name = |p: &str| Item { path: p.into(), out: false }.name();
        assert_eq!((name("D:/x/holiday.png").as_str(), name("D:/").as_str()), ("holiday.png", "D:/"));
    }
    #[test]
    fn duplicate_drops_are_counted_and_do_not_move_the_item() {
        let list = [Item { path: "D:/a.txt".into(), out: true }];
        let again = add(&list, &s(&["d:/A.TXT"]));
        assert_eq!((again.added, again.duplicates, again.full), (0, 1, false));
        assert_eq!(again.items, [Item { path: "D:/a.txt".into(), out: false }]);

        let mixed = add(&[], &s(&["D:/a.txt", "d:/A.TXT", "D:/b.txt"]));
        assert_eq!((mixed.added, mixed.duplicates), (2, 1));
        assert_eq!(paths(&mixed.items), ["D:/a.txt", "D:/b.txt"]);
    }

    #[test]
    fn plain_ctrl_and_shift_clicks_select_like_a_file_list() {
        let paths = s(&["a", "b", "c", "d"]);
        let picked = |current, path, ctrl, shift| click_selection(&paths, current, path, ctrl, shift);
        let none = Selection::default();
        let b = picked(&none, "b", false, false);
        assert_eq!((b.paths.len(), b.contains("b"), b.anchor.as_deref()), (1, true, Some("b")));

        let bd = picked(&b, "d", true, false);
        assert_eq!(bd.paths, ["b".to_string(), "d".to_string()].into_iter().collect());
        let cd = picked(&bd, "c", false, true);
        assert_eq!(cd.paths, ["c".to_string(), "d".to_string()].into_iter().collect());
        assert_eq!(cd.anchor.as_deref(), Some("d"));

        let all = picked(&cd, "a", true, true);
        assert_eq!(all.paths, paths.iter().cloned().collect());
        assert_eq!(all.anchor.as_deref(), Some("d"));

        let only_a = picked(&all, "a", false, false);
        assert_eq!(only_a.paths, ["a".to_string()].into_iter().collect());
        let toggled = picked(&only_a, "a", true, false);
        assert!(toggled.paths.is_empty());
    }

    #[test]
    fn selecting_everything_has_an_anchor() {
        let paths = s(&["first", "second"]);
        let all = all_selection(&paths);
        assert_eq!(all.paths, paths.iter().cloned().collect());
        assert_eq!(all.anchor.as_deref(), Some("first"));
        assert!(all_selection(&[]).paths.is_empty());
    }

    #[test]
    fn sizes_are_short_binary_units() {
        assert_eq!(size_text(0), "0 B");
        assert_eq!(size_text(1023), "1023 B");
        assert_eq!(size_text(1024), "1 KB");
        assert_eq!(size_text(1536), "1.5 KB");
        assert_eq!(size_text(10 * 1024), "10 KB");
        assert_eq!(size_text(5 * 1024 * 1024), "5 MB");
        assert_eq!(size_text(3 * 1024 * 1024 * 1024), "3 GB");
    }

    #[test]
    fn the_status_line_has_the_count_and_total_size_in_each_language() {
        assert_eq!(status_line_in(Language::En, 1, 1024), "1 item · 1 KB");
        assert_eq!(status_line_in(Language::En, 3, 1536), "3 items · 1.5 KB");
        assert_eq!(status_line_in(Language::Ja, 3, 1536), "3 件 · 1.5 KB");
        assert_eq!(status_line_in(Language::Ko, 3, 1536), "3개 · 1.5 KB");
        assert_eq!(selected_label_in(Language::En, 2), "2 selected");
        assert_eq!(selected_label_in(Language::Ja, 2), "2 件選択");
        assert_eq!(selected_label_in(Language::Ko, 2), "2개 선택");
    }

    #[test]
    fn duplicate_feedback_is_localized() {
        let note = Notice::Dropped { added: 2, duplicates: 1, full: false };
        assert_eq!(note.text_in(Language::En), "Added 2, 1 duplicate skipped");
        assert_eq!(note.text_in(Language::Ja), "2 件追加 / 重複 1 件をスキップしました");
        assert_eq!(note.text_in(Language::Ko), "2개 추가 / 중복 1개 건너뜀");
        assert_eq!(Notice::Full.text_in(Language::En), "The shelf is full");
        assert_eq!(Notice::Full.text_in(Language::Ja), "シェルフがいっぱいです");
    }

    #[test]
    fn explorer_select_keeps_a_spaced_path_in_one_token() {
        let path = r"C:\Program Files\Scroll Pocket\note.txt";
        let arg = explorer_select_arg(path);
        assert_eq!(arg, format!("/select,{path}"));
        assert!(arg.starts_with("/select,"));
        assert_eq!(arg.matches(' ').count(), path.matches(' ').count());
        assert!(!arg.contains('"'));
    }
}

/// One Explorer switch: the path stays in the same token as `/select,`.
/// A second argument is quoted on its own, which Explorer does not select.
pub fn explorer_select_arg(path: &str) -> String {
    format!("/select,{path}")
}

/// Opens the folder `path` is in, with it selected.
pub fn show_in_folder(path: &str) {
    let shown = || -> Result<()> {
        unsafe {
            let item: IShellItem = SHCreateItemFromParsingName(&HSTRING::from(path), None)?;
            let list = SHGetIDListFromObject(&item)?;
            let done = SHOpenFolderAndSelectItems(list, None, 0);
            CoTaskMemFree(Some(list as *const _));
            done
        }
    };
    if let Err(e) = shown() {
        log::debug(&format!("showing a file in its folder failed: {e}"));
    }
}

/// Opens a file or folder with its usual program.
pub fn open(path: &str) -> bool {
    if path.chars().any(char::is_control) {
        return false;
    }
    let opened = unsafe { ShellExecuteW(None, w!("open"), &HSTRING::from(path), None, None, SW_SHOWNORMAL) };
    opened.0 as isize > 32
}

/// The entries as the app's own menu items. Ids stay strings so `0` is a
/// real choice too; the shelf's entries have no separator marker.
pub fn context_menu_items(entries: &[(u32, &str)]) -> Vec<MenuItem> {
    entries
        .iter()
        .map(|(id, label)| MenuItem::action(id.to_string(), *label))
        .collect()
}

/// A small context menu at the pointer. Returns the chosen entry's id.
pub fn context_menu(
    dev: &RenderDevice,
    theme: &Theme,
    hwnd: HWND,
    entries: &[(u32, &str)],
) -> Option<u32> {
    let chosen = menu::show(dev, theme, hwnd, context_menu_items(entries), |_| {})?;
    let id = chosen.parse::<u32>().ok()?;
    entries.iter().any(|(entry, _)| *entry == id).then_some(id)
}
