//! Clipboard history: newest first, pinned items kept, unpinned capped,
//! saved as JSON in the data folder (atomic temp-then-rename).

use std::io;
use std::path::Path;

use serde::{Deserialize, Serialize};

use crate::kept;

pub const MAX_TEXT_BYTES: usize = 1 << 20;
pub const MAX_IMAGE_BYTES: usize = 25 << 20;
pub const MAX_IMAGE_DIR_BYTES: u64 = 200 << 20;
/// All kept text together; keeps the history file small.
pub const MAX_TOTAL_TEXT_BYTES: usize = 20 << 20;
/// Pinned items are exempt from the history cap, so they have their
/// own: without one, pinning grows the in-memory history (and the
/// file read at startup) without bound. Items pinned before these
/// caps existed are kept as they are; only new pins are refused
/// until the pinned set is back under them.
pub const MAX_PINNED_ITEMS: usize = 500;
/// Text and file paths of pinned items together.
pub const MAX_PINNED_TEXT_BYTES: usize = 10 << 20;
/// Image files of pinned items together (half the image folder cap).
pub const MAX_PINNED_IMAGE_BYTES: u64 = 100 << 20;
/// A history file larger than this is not read into memory at all;
/// it is left untouched and never overwritten this session.
pub const MAX_HISTORY_BYTES: u64 = 256 << 20;

/// What a pin change did.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PinOutcome {
    /// Image files pruning dropped, for the caller to delete.
    pub dropped: Vec<String>,
    /// False when a new pin was refused by the pinned caps.
    pub accepted: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum ClipKind {
    Text,
    Link,
    Image,
    Files,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ClipItem {
    pub id: u64,
    pub kind: ClipKind,
    pub text: Option<String>,
    pub files: Vec<String>,
    pub image_file: Option<String>,
    /// ピン留め。古い履歴には無いので、読めない場合は false とする。
    #[serde(default)]
    pub pinned: bool,
    pub at_ms: i64,
    /// Copied from a password manager or an app that asked to stay out of
    /// history: shown and searched like any other item, but kept
    /// encrypted on disk.
    #[serde(default)]
    pub private: bool,
}

#[derive(Debug, Default)]
pub struct ClipStore {
    /// Newest first.
    pub items: Vec<ClipItem>,
    max_unpinned: usize,
    /// The history file was too large to read; saving would destroy
    /// what could not be loaded, so it is refused.
    load_failed: bool,
}

impl ClipStore {
    pub fn new(max_unpinned: usize) -> Self {
        ClipStore { items: Vec::new(), max_unpinned, load_failed: false }
    }

    /// Pinned count and pinned text/path bytes, for the pin caps and
    /// for refusing an edit that would grow a pinned item past them.
    pub fn pinned_totals(&self) -> (usize, usize) {
        let mut count = 0;
        let mut bytes = 0;
        for item in self.items.iter().filter(|i| i.pinned) {
            count += 1;
            bytes += item_bytes(item);
        }
        (count, bytes)
    }

    /// Adds `item` as the newest. Copying the same thing again bumps the
    /// newest item instead of duplicating it. Returns image files that
    /// pruning dropped, for the caller to delete.
    pub fn add(&mut self, item: ClipItem) -> Vec<String> {
        if let Some(top) = self.items.first_mut() {
            if same_content(top, &item) {
                top.at_ms = item.at_ms;
                return Vec::new();
            }
        }
        self.items.insert(0, item);
        self.prune()
    }

    fn prune(&mut self) -> Vec<String> {
        let mut unpinned = 0;
        let mut dropped = Vec::new();
        self.items.retain(|i| {
            if i.pinned {
                return true;
            }
            unpinned += 1;
            if unpinned <= self.max_unpinned {
                return true;
            }
            dropped.extend(i.image_file.clone());
            false
        });
        self.cap_text();
        dropped
    }

    /// Drops the oldest unpinned text items until all text fits the budget.
    fn cap_text(&mut self) {
        let len = |i: &ClipItem| i.text.as_ref().map_or(0, |t| t.len());
        let mut total: usize = self.items.iter().map(len).sum();
        while total > MAX_TOTAL_TEXT_BYTES {
            let Some(at) = self.items.iter().skip(1).rposition(|i| !i.pinned && len(i) > 0).map(|p| p + 1) else { break };
            total -= len(&self.items[at]);
            self.items.remove(at);
        }
    }

    /// Changes the cap on unpinned items; returns pruned image files.
    pub fn set_max(&mut self, max_unpinned: usize) -> Vec<String> {
        self.max_unpinned = max_unpinned;
        self.prune()
    }

    /// ピン留めを切り替える。解除して上限を超えた分は削除対象として返す。
    /// `image_bytes` is the item's image file size (0 for text), and
    /// `pinned_image_bytes` the pinned images' total, both measured by
    /// the caller who knows the folder. A new pin past the pinned caps
    /// is refused and the item stays unpinned; unpinning always works,
    /// and pins made before the caps are never removed here.
    pub fn pin(
        &mut self,
        id: u64,
        on: bool,
        image_bytes: u64,
        pinned_image_bytes: u64,
    ) -> PinOutcome {
        let Some(at) = self.items.iter().position(|i| i.id == id) else {
            return PinOutcome { dropped: Vec::new(), accepted: false };
        };
        if self.items[at].pinned == on {
            return PinOutcome { dropped: Vec::new(), accepted: true };
        }
        if on {
            let (count, bytes) = self.pinned_totals();
            let fits = count < MAX_PINNED_ITEMS
                && bytes + item_bytes(&self.items[at]) <= MAX_PINNED_TEXT_BYTES
                && pinned_image_bytes + image_bytes <= MAX_PINNED_IMAGE_BYTES;
            if !fits {
                return PinOutcome { dropped: Vec::new(), accepted: false };
            }
        }
        self.items[at].pinned = on;
        PinOutcome {
            dropped: if on { Vec::new() } else { self.prune() },
            accepted: true,
        }
    }

    /// Removes an item; returns its image file, if any, for deletion.
    pub fn remove(&mut self, id: u64) -> Option<String> {
        let at = self.items.iter().position(|i| i.id == id)?;
        self.items.remove(at).image_file
    }

    pub fn clear_unpinned(&mut self) -> Vec<String> {
        let mut dropped = Vec::new();
        self.items.retain(|i| {
            if !i.pinned {
                dropped.extend(i.image_file.clone());
            }
            i.pinned
        });
        dropped
    }

    /// Items whose text or file names contain `q` (any case), in `tab`.
    /// ピン留めを先頭へまとめ、それぞれの並び順（新しい順）は保つ。
    /// Reorders pinned items within the filtered view; unpinned items and
    /// pinned items hidden by search/kind keep their slots.
    pub fn reorder_pinned(&mut self, visible: &[u64], from: usize, to: usize) -> bool {
        let all: Vec<u64> = self
            .items
            .iter()
            .filter(|item| item.pinned)
            .map(|item| item.id)
            .collect();
        let Some(order) = crate::ui::reorder::reorder_subset(&all, visible, from, to) else {
            return false;
        };
        let mut ordered: Vec<ClipItem> = order
            .iter()
            .filter_map(|id| self.items.iter().find(|item| item.id == *id).cloned())
            .collect();
        if ordered.len() != all.len() {
            return false;
        }
        let mut ordered = ordered.drain(..);
        for item in self.items.iter_mut().filter(|item| item.pinned) {
            if let Some(next) = ordered.next() {
                *item = next;
            }
        }
        true
    }

    /// Items whose text or file names contain `q` (any case), in `tab`.
    /// ピン留めを先頭へまとめ、それぞれの並び順（新しい順）は保つ。
    pub fn search(&self, q: &str, tab: Option<ClipKind>) -> Vec<&ClipItem> {
        let q = q.trim().to_lowercase();
        let mut found: Vec<&ClipItem> = self
            .items
            .iter()
            .filter(|i| tab.is_none_or(|t| i.kind == t))
            .filter(|i| {
                q.is_empty()
                    || i.text.as_ref().is_some_and(|t| t.to_lowercase().contains(&q))
                    || i.files.iter().any(|f| f.to_lowercase().contains(&q))
            })
            .collect();
        found.sort_by_key(|i| !i.pinned);
        found
    }

    /// Writes `<path>.tmp`, then renames it over `path`.
    /// Private text is sealed (DPAPI) first; if sealing fails the text is
    /// left out rather than written in the clear.
    pub fn save(&self, path: &Path) -> io::Result<()> {
        if self.load_failed {
            return Err(io::Error::other(
                "refusing to overwrite a history file that was not read",
            ));
        }
        let items: Vec<ClipItem> = self
            .items
            .iter()
            .map(|i| match (&i.text, i.private) {
                (Some(t), true) => ClipItem { text: super::secret::seal(t), ..i.clone() },
                _ => i.clone(),
            })
            .collect();
        let json = serde_json::to_vec(&items).map_err(io::Error::other)?;
        kept::write(path, json)
    }

    /// A missing or unreadable file gives an empty history. A file
    /// past `MAX_HISTORY_BYTES` is not read into memory; it stays on
    /// disk untouched and `save` refuses to replace it.
    pub fn load(path: &Path, max: usize) -> ClipStore {
        if std::fs::metadata(path).is_ok_and(|m| m.len() > MAX_HISTORY_BYTES) {
            crate::log::debug(&format!(
                "clipboard history {} is over {} bytes; leaving it unread",
                path.display(),
                MAX_HISTORY_BYTES
            ));
            return ClipStore { items: Vec::new(), max_unpinned: max, load_failed: true };
        }
        let items = kept::read(path)
            .ok()
            .and_then(|b| serde_json::from_slice::<Vec<ClipItem>>(&b).ok())
            .unwrap_or_default()
            .into_iter()
            .filter_map(|i| match (&i.text, i.private) {
                // Unreadable sealed text (another account) is dropped.
                (Some(t), true) => super::secret::unseal(t).map(|t| ClipItem { text: Some(t), ..i }),
                _ => Some(i),
            })
            .collect();
        let mut s = ClipStore { items, max_unpinned: max, load_failed: false };
        s.prune();
        s
    }
}

/// Bytes an item holds in memory as text and file paths.
fn item_bytes(item: &ClipItem) -> usize {
    item.text.as_ref().map_or(0, |t| t.len())
        + item.files.iter().map(|f| f.len()).sum::<usize>()
}

fn same_content(a: &ClipItem, b: &ClipItem) -> bool {
    a.kind == b.kind && a.text == b.text && a.files == b.files && a.kind != ClipKind::Image
}

/// `Link` for a lone http(s) URL, otherwise `Text`.
pub fn classify_text(s: &str) -> ClipKind {
    let t = s.trim();
    let url = (t.starts_with("https://") || t.starts_with("http://")) && !t.contains(char::is_whitespace);
    if url { ClipKind::Link } else { ClipKind::Text }
}

pub fn accept_text(s: &str) -> bool {
    !s.trim().is_empty() && s.len() <= MAX_TEXT_BYTES
}

/// The text a clipboard item can be pasted as. Files become one path per
/// line; pictures have no text form.
pub fn plain_text(item: &ClipItem) -> Option<String> {
    match item.kind {
        ClipKind::Text | ClipKind::Link => item
            .text
            .clone()
            .filter(|text| !text.is_empty()),
        ClipKind::Files if !item.files.is_empty() => Some(item.files.join("\r\n")),
        ClipKind::Files | ClipKind::Image => None,
    }
}

/// Image files to delete, oldest unpinned first, until the rest fit `cap`.
/// Each entry is (file, bytes, pinned, copied at).
pub fn prune_images(sizes: &[(String, u64, bool, i64)], cap: u64) -> Vec<String> {
    let mut total: u64 = sizes.iter().map(|s| s.1).sum();
    let mut old: Vec<_> = sizes.iter().filter(|s| !s.2).collect();
    old.sort_by_key(|s| s.3);
    let mut out = Vec::new();
    for (file, bytes, _, _) in old {
        if total <= cap {
            break;
        }
        total -= bytes;
        out.push(file.clone());
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn text(id: u64, s: &str) -> ClipItem {
        ClipItem { id, kind: classify_text(s), text: Some(s.into()), files: vec![], image_file: None, pinned: false, at_ms: id as i64, private: false }
    }

    fn image(id: u64, file: &str) -> ClipItem {
        ClipItem { id, kind: ClipKind::Image, text: None, files: vec![], image_file: Some(file.into()), pinned: false, at_ms: id as i64, private: false }
    }

    fn secret(id: u64, s: &str) -> ClipItem {
        ClipItem { private: true, ..text(id, s) }
    }

    #[test]
    fn private_text_is_never_saved_as_plain_text() {
        let d = temp_dir("private");
        let path = d.join("clipboard.json");
        let mut s = ClipStore::new(10);
        s.add(secret(1, "hunter2-secret"));
        s.save(&path).unwrap();
        let raw = String::from_utf8_lossy(&std::fs::read(&path).unwrap()).into_owned();
        assert!(!raw.contains("hunter2"), "{raw}");
        let back = ClipStore::load(&path, 10);
        assert_eq!(back.items[0].text.as_deref(), Some("hunter2-secret"));
        assert!(back.items[0].private);
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn search_matches_private_text_like_any_other_item() {
        let mut s = ClipStore::new(10);
        s.add(secret(1, "hunter2"));
        assert_eq!(s.search("hunter", None).len(), 1);
        assert_eq!(s.search("", None).len(), 1, "still listed");
    }

    #[test]
    fn total_text_is_capped_oldest_unpinned_first() {
        let mut s = ClipStore::new(100);
        let big = "a".repeat(MAX_TEXT_BYTES);
        let n = (MAX_TOTAL_TEXT_BYTES / MAX_TEXT_BYTES) + 3;
        s.add(text(0, &format!("pinned{big}")));
        let _ = s.pin(0, true, 0, 0);
        for i in 1..=n {
            s.add(text(i as u64, &format!("{i}{big}")));
        }
        let total: usize = s.items.iter().filter_map(|i| i.text.as_ref()).map(|t| t.len()).sum();
        assert!(total <= MAX_TOTAL_TEXT_BYTES + MAX_TEXT_BYTES + 8, "{total}");
        assert!(s.items.iter().any(|i| i.id == 0), "pinned kept");
        assert!(!s.items.iter().any(|i| i.id == 1), "oldest unpinned dropped");
        assert!(s.items.iter().any(|i| i.id == n as u64), "newest kept");
    }

    #[test]
    fn lowering_the_cap_prunes_and_returns_images() {
        let mut s = ClipStore::new(5);
        s.add(image(1, "a.png"));
        s.add(text(2, "b"));
        s.add(text(3, "c"));
        assert_eq!(s.set_max(2), vec!["a.png".to_string()]);
        assert_eq!(s.items.len(), 2);
    }

    #[test]
    fn add_dedupes_against_newest() {
        let mut s = ClipStore::new(10);
        s.add(text(1, "a"));
        s.add(text(2, "b"));
        s.add(text(3, "b"));
        assert_eq!(s.items.len(), 2);
        assert_eq!(s.items[0].text.as_deref(), Some("b"));
        assert_eq!(s.items[0].at_ms, 3, "bumped to the newest time");
        s.add(text(4, "a"));
        assert_eq!(s.items.len(), 3, "only the newest item is compared");
    }

    #[test]
    fn prune_keeps_pinned_and_caps_unpinned_at_max() {
        let mut s = ClipStore::new(3);
        s.add(text(1, "one"));
        let _ = s.pin(1, true, 0, 0);
        for (i, t) in ["two", "three", "four", "five"].iter().enumerate() {
            s.add(text(i as u64 + 2, t));
        }
        assert_eq!(s.items.len(), 4);
        assert!(s.items.iter().any(|i| i.id == 1 && i.pinned));
        assert!(!s.items.iter().any(|i| i.id == 2), "oldest unpinned pruned");
    }

    #[test]
    fn pruned_images_are_returned_for_deletion() {
        let mut s = ClipStore::new(1);
        s.add(image(1, "a.png"));
        assert_eq!(s.add(text(2, "x")), vec!["a.png".to_string()]);
    }

    #[test]
    fn remove_and_clear_return_image_files() {
        let mut s = ClipStore::new(10);
        s.add(image(1, "a.png"));
        s.add(image(2, "b.png"));
        s.add(text(3, "keep"));
        let _ = s.pin(3, true, 0, 0);
        assert_eq!(s.remove(1), Some("a.png".into()));
        assert_eq!(s.clear_unpinned(), vec!["b.png".to_string()]);
        assert_eq!(s.items.len(), 1);
    }

    #[test]
    fn pinned_items_come_first_in_search_and_keep_their_order() {
        let mut s = ClipStore::new(10);
        s.add(text(1, "one"));
        s.add(text(2, "two"));
        s.add(text(3, "three"));
        let _ = s.pin(1, true, 0, 0);
        let ids: Vec<u64> = s.search("", None).iter().map(|i| i.id).collect();
        assert_eq!(ids, [1, 3, 2], "pinned first, then newest first");
        let _ = s.pin(2, true, 0, 0);
        let ids: Vec<u64> = s.search("", None).iter().map(|i| i.id).collect();
        assert_eq!(ids, [2, 1, 3], "pinned keep their relative order");
    }

    #[test]
    fn clear_removes_only_unpinned_items() {
        let mut s = ClipStore::new(10);
        s.add(image(1, "pinned.png"));
        let _ = s.pin(1, true, 0, 0);
        s.add(image(2, "old.png"));
        s.add(text(3, "note"));
        assert_eq!(s.clear_unpinned(), vec!["old.png".to_string()]);
        assert_eq!(s.items.len(), 1);
        assert!(s.items[0].pinned);
        assert_eq!(s.items[0].id, 1);
    }

    #[test]
    fn pinned_items_do_not_count_toward_the_cap() {
        let mut s = ClipStore::new(2);
        for id in 1..=3 {
            s.add(text(id, &format!("pinned{id}")));
            let _ = s.pin(id, true, 0, 0);
        }
        for id in 4..=6 {
            s.add(text(id, &format!("new{id}")));
        }
        assert_eq!(s.items.len(), 5, "three pinned plus two unpinned");
        assert_eq!(s.items.iter().filter(|i| i.pinned).count(), 3);
        assert!(s.items.iter().any(|i| i.id == 5));
        assert!(s.items.iter().any(|i| i.id == 6));
        assert!(!s.items.iter().any(|i| i.id == 4), "oldest unpinned pruned");
        assert_eq!(s.set_max(1), Vec::<String>::new());
        assert_eq!(s.items.len(), 4, "three pinned plus one unpinned");
    }

    #[test]
    fn unpinning_makes_an_item_subject_to_the_cap_again() {
        let mut s = ClipStore::new(1);
        s.add(image(1, "pinned.png"));
        let _ = s.pin(1, true, 0, 0);
        s.add(text(2, "two"));
        s.add(text(3, "three"));
        assert_eq!(s.pin(1, false, 0, 0).dropped, vec!["pinned.png".to_string()]);
        assert_eq!(s.items.len(), 1);
        assert_eq!(s.items[0].id, 3);
    }

    #[test]
    fn new_pins_stop_at_the_pinned_caps() {
        // Count cap.
        let mut s = ClipStore::new(MAX_PINNED_ITEMS + 10);
        for id in 1..=(MAX_PINNED_ITEMS as u64 + 1) {
            s.add(text(id, &format!("item{id}")));
        }
        for id in 1..=MAX_PINNED_ITEMS as u64 {
            assert!(s.pin(id, true, 0, 0).accepted, "pin {id}");
        }
        let refused = s.pin(MAX_PINNED_ITEMS as u64 + 1, true, 0, 0);
        assert!(!refused.accepted);
        assert!(!s.items.iter().find(|i| i.id == MAX_PINNED_ITEMS as u64 + 1).unwrap().pinned);
        // Unpinning always works, then a new pin fits again.
        assert!(s.pin(1, false, 0, 0).accepted);
        assert!(s.pin(MAX_PINNED_ITEMS as u64 + 1, true, 0, 0).accepted);

        // Text byte cap: ten 1 MiB pins fit, the eleventh does not.
        let mut s = ClipStore::new(100);
        let big = "a".repeat(MAX_TEXT_BYTES);
        for id in 1..=11u64 {
            s.add(text(id, &format!("{id}{big}")));
        }
        for id in 1..=10u64 {
            // Each is a byte over 1 MiB, so allow the first nine only
            // if the budget says so; count what was accepted.
            let _ = s.pin(id, true, 0, 0);
        }
        let (count, bytes) = s.pinned_totals();
        assert!(bytes <= MAX_PINNED_TEXT_BYTES, "{bytes}");
        assert!(count < 11);
        assert!(!s.pin(11, true, 0, 0).accepted);

        // Image byte cap, measured by the caller.
        let mut s = ClipStore::new(10);
        s.add(image(1, "big.png"));
        assert!(!s.pin(1, true, MAX_PINNED_IMAGE_BYTES + 1, 0).accepted);
        assert!(s.pin(1, true, MAX_PINNED_IMAGE_BYTES, 0).accepted);
    }

    #[test]
    fn pins_over_the_caps_from_before_are_kept_not_deleted() {
        let mut s = ClipStore::new(10);
        for id in 1..=(MAX_PINNED_ITEMS as u64 + 5) {
            let mut item = text(id, &format!("old{id}"));
            item.pinned = true;
            s.items.push(item);
        }
        s.add(text(9999, "new"));
        assert_eq!(
            s.items.iter().filter(|i| i.pinned).count(),
            MAX_PINNED_ITEMS + 5,
            "existing pins survive pruning"
        );
        assert!(!s.pin(9999, true, 0, 0).accepted, "but no new pin joins them");
    }

    #[test]
    fn an_unread_history_is_never_overwritten() {
        let d = temp_dir("unread");
        let path = d.join("clipboard.json");
        std::fs::write(&path, "the original").unwrap();
        let mut s = ClipStore::new(10);
        s.load_failed = true;
        s.add(text(1, "new"));
        assert!(s.save(&path).is_err());
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "the original");
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn old_history_without_pin_fields_still_loads() {
        let d = temp_dir("old-pin");
        let path = d.join("clipboard.json");
        std::fs::write(
            &path,
            r#"[{"id":1,"kind":"Text","text":"old","files":[],"image_file":null,"at_ms":1}]"#,
        )
        .unwrap();
        let back = ClipStore::load(&path, 10);
        assert_eq!(back.items.len(), 1);
        assert!(!back.items[0].pinned);
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn pinned_state_survives_save_and_load() {
        let d = temp_dir("pin-roundtrip");
        let path = d.join("clipboard.json");
        let mut s = ClipStore::new(10);
        s.add(text(1, "one"));
        s.add(text(2, "two"));
        let _ = s.pin(1, true, 0, 0);
        s.save(&path).unwrap();
        let back = ClipStore::load(&path, 10);
        assert!(back.items.iter().find(|i| i.id == 1).is_some_and(|i| i.pinned));
        assert_eq!(back.search("", None).first().map(|i| i.id), Some(1));
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn plain_text_keeps_text_and_turns_files_into_paths() {
        assert_eq!(plain_text(&text(1, "hello")).as_deref(), Some("hello"));
        assert_eq!(plain_text(&text(2, "  spaced  ")).as_deref(), Some("  spaced  "));
        let files = ClipItem {
            id: 3,
            kind: ClipKind::Files,
            text: None,
            files: vec![r"C:\Work\a.txt".into(), r"D:\b.txt".into()],
            image_file: None,
            pinned: false,
            at_ms: 3,
            private: false,
        };
        assert_eq!(plain_text(&files).as_deref(), Some("C:\\Work\\a.txt\r\nD:\\b.txt"));
        assert_eq!(plain_text(&image(4, "x.png")), None);
    }

    #[test]
    fn classify_link_vs_text() {
        assert_eq!(classify_text("https://x.y/z"), ClipKind::Link);
        assert_eq!(classify_text("  http://x.y  "), ClipKind::Link);
        assert_eq!(classify_text("see https://x.y"), ClipKind::Text);
        assert_eq!(classify_text("ftp://x.y"), ClipKind::Text);
    }

    #[test]
    fn rejects_text_over_1mib() {
        assert!(accept_text("hi"));
        assert!(!accept_text(""));
        assert!(!accept_text(" \n\t "));
        assert!(!accept_text(&"a".repeat(MAX_TEXT_BYTES + 1)));
        assert!(accept_text(&"a".repeat(MAX_TEXT_BYTES)));
    }

    #[test]
    fn search_is_case_insensitive_and_filters_tab() {
        let mut s = ClipStore::new(10);
        s.add(text(1, "Hello World"));
        s.add(text(2, "https://hello.example"));
        s.add(ClipItem { id: 3, kind: ClipKind::Files, text: None, files: vec![r"C:\x\HELLO.txt".into()], image_file: None, pinned: false, at_ms: 3, private: false });
        assert_eq!(s.search("hello", None).len(), 3);
        let links = s.search("HELLO", Some(ClipKind::Link));
        assert_eq!(links.len(), 1);
        assert_eq!(links[0].id, 2);
        assert_eq!(s.search("", Some(ClipKind::Text)).len(), 1);
    }

    #[test]
    fn prune_images_removes_oldest_unpinned_until_under_cap() {
        let sizes = vec![
            ("old.png".to_string(), 50, false, 1),
            ("pinned.png".to_string(), 50, true, 0),
            ("mid.png".to_string(), 50, false, 2),
            ("new.png".to_string(), 50, false, 3),
        ];
        assert_eq!(prune_images(&sizes, 120), vec!["old.png".to_string(), "mid.png".to_string()]);
        assert!(prune_images(&sizes, 500).is_empty());
    }

    fn temp_dir(name: &str) -> std::path::PathBuf {
        let d = std::env::temp_dir().join(format!("np-clip-{name}-{}", std::process::id()));
        let _ = std::fs::create_dir_all(&d);
        d
    }

    #[test]
    fn save_is_atomic_temp_then_rename() {
        let d = temp_dir("save");
        let path = d.join("clipboard.json");
        let mut s = ClipStore::new(10);
        s.add(text(1, "a"));
        s.add(image(2, "b.png"));
        s.save(&path).unwrap();
        assert!(!d.join("clipboard.json.tmp").exists());
        let back = ClipStore::load(&path, 10);
        assert_eq!(back.items, s.items);
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn corrupt_file_loads_empty() {
        let d = temp_dir("corrupt");
        let path = d.join("clipboard.json");
        std::fs::write(&path, "{not json").unwrap();
        assert!(ClipStore::load(&path, 10).items.is_empty());
        assert!(ClipStore::load(&d.join("missing.json"), 10).items.is_empty());
        let _ = std::fs::remove_dir_all(&d);
    }
}
