//! The editable body of a sticky note, with no Windows in it.
//!
//! A caret is a paragraph index and a byte offset into that paragraph's
//! plain text. `anchor` is the other end of the selection; when both are
//! equal there is no selection. Every operation that changes the document
//! leaves it normalized, so callers never have to merge runs by hand.

use super::rich::{Align, Document, ListKind, Paragraph, Run};

const UNDO_CAP: usize = 100;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Pos {
    pub paragraph: usize,
    /// Byte offset into the paragraph's plain text.
    pub offset: usize,
}

pub type Position = Pos;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct FormatFlags {
    pub bold: bool,
    pub italic: bool,
    pub underline: bool,
    pub strikethrough: bool,
}

impl FormatFlags {
    fn of(run: &Run) -> FormatFlags {
        FormatFlags {
            bold: run.bold,
            italic: run.italic,
            underline: run.underline,
            strikethrough: run.strikethrough,
        }
    }

    /// What is true for every run of a selection. A mixed property is false,
    /// like `GetPropertyValue` returning an unset value.
    fn intersection(self, other: FormatFlags) -> FormatFlags {
        FormatFlags {
            bold: self.bold && other.bold,
            italic: self.italic && other.italic,
            underline: self.underline && other.underline,
            strikethrough: self.strikethrough && other.strikethrough,
        }
    }
}

#[derive(Clone, Debug)]
struct Snapshot {
    document: Document,
    caret: Pos,
    anchor: Pos,
}

#[derive(Clone, Debug)]
pub struct Editor {
    document: Document,
    caret: Pos,
    anchor: Pos,
    pending: Option<FormatFlags>,
    undo_stack: Vec<Snapshot>,
    redo_stack: Vec<Snapshot>,
}

impl Default for Editor {
    fn default() -> Editor {
        Editor::new(Document::default())
    }
}

impl Editor {
    pub fn new(document: Document) -> Editor {
        let mut editor = Editor {
            document,
            caret: Pos::default(),
            anchor: Pos::default(),
            pending: None,
            undo_stack: Vec::new(),
            redo_stack: Vec::new(),
        };
        editor.document.normalize();
        editor
    }

    pub fn from_plain_text(text: &str) -> Editor {
        Editor::new(Document::from_plain_text(text))
    }

    pub fn document(&self) -> &Document {
        &self.document
    }

    pub fn caret(&self) -> Pos {
        self.caret
    }

    pub fn anchor(&self) -> Pos {
        self.anchor
    }

    pub fn pending_format(&self) -> Option<FormatFlags> {
        self.pending
    }

    pub fn can_undo(&self) -> bool {
        !self.undo_stack.is_empty()
    }

    pub fn can_redo(&self) -> bool {
        !self.redo_stack.is_empty()
    }

    pub fn has_selection(&self) -> bool {
        self.caret != self.anchor
    }

    /// Ordered ends of the selection, or `None` when it is collapsed.
    pub fn selection(&self) -> Option<(Pos, Pos)> {
        if !self.has_selection() {
            return None;
        }
        Some(if self.before(self.anchor, self.caret) {
            (self.anchor, self.caret)
        } else {
            (self.caret, self.anchor)
        })
    }

    pub fn selection_text(&self) -> String {
        let Some((start, end)) = self.selection() else {
            return String::new();
        };
        if start.paragraph == end.paragraph {
            let text = paragraph_text(&self.document.paragraphs[start.paragraph]);
            return text[start.offset..end.offset].to_string();
        }
        let mut out = String::new();
        let first = paragraph_text(&self.document.paragraphs[start.paragraph]);
        out.push_str(&first[start.offset..]);
        for index in start.paragraph + 1..end.paragraph {
            out.push('\n');
            out.push_str(&paragraph_text(&self.document.paragraphs[index]));
        }
        out.push('\n');
        let last = paragraph_text(&self.document.paragraphs[end.paragraph]);
        out.push_str(&last[..end.offset]);
        out
    }

    /// The selected content as a document, with its runs and paragraph
    /// properties, for a rich clipboard copy. `None` without a selection.
    pub fn selection_document(&self) -> Option<Document> {
        let (start, end) = self.selection()?;
        let mut paragraphs = Vec::new();
        for index in start.paragraph..=end.paragraph {
            let paragraph = &self.document.paragraphs[index];
            let len = paragraph_len(paragraph);
            let from = if index == start.paragraph { start.offset } else { 0 };
            let to = if index == end.paragraph { end.offset } else { len };
            if from >= to {
                continue;
            }
            let mut runs = Vec::new();
            let mut at = 0;
            for run in &paragraph.runs {
                let run_end = at + run.text.len();
                if run_end > from && at < to {
                    let a = from.max(at) - at;
                    let b = to.min(run_end) - at;
                    let mut piece = run.clone();
                    piece.text = run.text[a..b].to_string();
                    if !piece.text.is_empty() {
                        runs.push(piece);
                    }
                }
                at = run_end;
            }
            if !runs.is_empty() {
                paragraphs.push(Paragraph {
                    runs,
                    align: paragraph.align,
                    list: paragraph.list,
                });
            }
        }
        if paragraphs.is_empty() {
            None
        } else {
            Some(Document { paragraphs })
        }
    }

    pub fn set_caret(&mut self, pos: Pos) {
        self.set_caret_inner(pos, false);
    }

    pub fn set_caret_pos(&mut self, pos: Pos, select: bool) {
        self.set_caret_inner(pos, select);
    }

    pub fn set_selection(&mut self, anchor: Pos, caret: Pos) {
        self.anchor = self.clamp(anchor);
        self.caret = self.clamp(caret);
        self.pending = None;
    }

    pub fn select_all(&mut self) {
        self.anchor = Pos::default();
        let last = self.document.paragraphs.len() - 1;
        self.caret = Pos {
            paragraph: last,
            offset: paragraph_len(&self.document.paragraphs[last]),
        };
        self.pending = None;
    }

    pub fn select_word_at(&mut self, pos: Pos) {
        let pos = self.clamp(pos);
        let text = paragraph_text(&self.document.paragraphs[pos.paragraph]);
        let (from, to) = word_bounds(&text, pos.offset);
        self.anchor = Pos { paragraph: pos.paragraph, offset: from };
        self.caret = Pos { paragraph: pos.paragraph, offset: to };
        self.pending = None;
    }

    // --- Editing ----------------------------------------------------------

    /// Inserts text at the caret, replacing the selection. A newline starts a
    /// new paragraph, which keeps the old paragraph's alignment and list kind.
    pub fn insert_text(&mut self, text: &str) {
        if text.is_empty() {
            if self.has_selection() {
                self.checkpoint();
                self.delete_selection_inner();
                self.after_edit();
            }
            return;
        }
        let flags = self.pending.unwrap_or_else(|| self.format_at_caret());
        self.checkpoint();
        self.delete_selection_inner();
        self.pending = Some(flags);
        let lines = split_lines(text);
        let at = self.caret;
        let paragraph = self.document.paragraphs[at.paragraph].clone();
        let (left, right) = split_runs(&paragraph.runs, at.offset);

        if lines.len() == 1 {
            let mut runs = left;
            push_run(&mut runs, lines[0], flags);
            runs.extend(right);
            self.document.paragraphs[at.paragraph].runs = runs;
            self.caret = Pos {
                paragraph: at.paragraph,
                offset: at.offset + lines[0].len(),
            };
        } else {
            let mut first = left;
            push_run(&mut first, lines[0], flags);
            self.document.paragraphs[at.paragraph].runs = first;
            let mut inserted = Vec::new();
            for line in &lines[1..lines.len() - 1] {
                let mut runs = Vec::new();
                push_run(&mut runs, line, flags);
                inserted.push(Paragraph {
                    runs,
                    align: paragraph.align,
                    list: paragraph.list,
                });
            }
            let last_text = lines[lines.len() - 1];
            let mut last = Vec::new();
            push_run(&mut last, last_text, flags);
            last.extend(right);
            inserted.push(Paragraph {
                runs: last,
                align: paragraph.align,
                list: paragraph.list,
            });
            let last_index = at.paragraph + inserted.len();
            self.document
                .paragraphs
                .splice(at.paragraph + 1..at.paragraph + 1, inserted);
            self.caret = Pos {
                paragraph: last_index,
                offset: last_text.len(),
            };
        }
        self.anchor = self.caret;
        self.after_edit();
    }

    /// Plain paste. The inserted text takes the pending/caret formatting.
    pub fn replace_selection_plain(&mut self, text: &str) {
        self.insert_text(text);
    }

    /// Rich paste: replaces the selection with `document`, keeping the
    /// inserted runs. The first and last inserted paragraphs continue the
    /// paragraph the caret is in, so the surrounding text keeps its own
    /// alignment and list kind.
    pub fn replace_selection_document(&mut self, document: &Document) {
        if document.paragraphs.is_empty() {
            return;
        }
        let mut source = document.clone();
        source.normalize();
        if source.paragraphs.iter().all(|paragraph| paragraph.runs.is_empty()) {
            if self.has_selection() {
                self.checkpoint();
                self.delete_selection_inner();
                self.after_edit();
            }
            return;
        }
        self.checkpoint();
        self.delete_selection_inner();
        let at = self.caret;
        let current = self.document.paragraphs[at.paragraph].clone();
        let (left, right) = split_runs(&current.runs, at.offset);
        let count = source.paragraphs.len();
        let mut inserted = Vec::with_capacity(count);
        for (index, paragraph) in source.paragraphs.into_iter().enumerate() {
            let Paragraph { mut runs, align, list } = paragraph;
            if index == 0 {
                let mut first = left.clone();
                first.extend(runs);
                runs = first;
            }
            if index + 1 == count {
                runs.extend(right.clone());
            }
            let (align, list) = if count == 1 || index == 0 || index + 1 == count {
                (current.align, current.list)
            } else {
                (align, list)
            };
            inserted.push(Paragraph { runs, align, list });
        }
        let right_len: usize = right.iter().map(|run| run.text.len()).sum();
        let caret_offset = inserted
            .last()
            .map(|paragraph| paragraph.runs.iter().map(|run| run.text.len()).sum::<usize>() - right_len)
            .unwrap_or(at.offset);
        self.document.paragraphs.splice(at.paragraph..=at.paragraph, inserted);
        self.caret = Pos { paragraph: at.paragraph + count - 1, offset: caret_offset };
        self.anchor = self.caret;
        self.pending = None;
        self.after_edit();
    }

    pub fn backspace(&mut self) {
        if self.has_selection() {
            self.checkpoint();
            self.delete_selection_inner();
            self.after_edit();
            return;
        }
        let at = self.caret;
        if at.offset == 0 {
            // Like WPF: the first Backspace on a list item removes the list.
            if self.document.paragraphs[at.paragraph].list != ListKind::None {
                self.checkpoint();
                self.document.paragraphs[at.paragraph].list = ListKind::None;
                self.after_edit();
                return;
            }
            if at.paragraph == 0 {
                return;
            }
            self.checkpoint();
            let current = self.document.paragraphs.remove(at.paragraph);
            let previous = &mut self.document.paragraphs[at.paragraph - 1];
            let previous_len = paragraph_len(previous);
            previous.runs.extend(current.runs);
            self.caret = Pos {
                paragraph: at.paragraph - 1,
                offset: previous_len,
            };
            self.anchor = self.caret;
            self.pending = None;
            self.after_edit();
            return;
        }
        self.checkpoint();
        let text = paragraph_text(&self.document.paragraphs[at.paragraph]);
        let from = previous_char_boundary(&text, at.offset);
        let runs = &self.document.paragraphs[at.paragraph].runs;
        let (left, rest) = split_runs(runs, from);
        let (_, right) = split_runs(&rest, at.offset - from);
        let mut runs = left;
        runs.extend(right);
        self.document.paragraphs[at.paragraph].runs = runs;
        self.caret.offset = from;
        self.anchor = self.caret;
        self.after_edit();
    }

    pub fn delete(&mut self) {
        if self.has_selection() {
            self.checkpoint();
            self.delete_selection_inner();
            self.after_edit();
            return;
        }
        let at = self.caret;
        let len = paragraph_len(&self.document.paragraphs[at.paragraph]);
        if at.offset < len {
            self.checkpoint();
            let text = paragraph_text(&self.document.paragraphs[at.paragraph]);
            let to = next_char_boundary(&text, at.offset);
            let runs = &self.document.paragraphs[at.paragraph].runs;
            let (left, rest) = split_runs(runs, at.offset);
            let (_, right) = split_runs(&rest, to - at.offset);
            let mut runs = left;
            runs.extend(right);
            self.document.paragraphs[at.paragraph].runs = runs;
            self.anchor = self.caret;
            self.after_edit();
            return;
        }
        if at.paragraph + 1 >= self.document.paragraphs.len() {
            return;
        }
        self.checkpoint();
        let next = self.document.paragraphs.remove(at.paragraph + 1);
        self.document.paragraphs[at.paragraph].runs.extend(next.runs);
        self.anchor = self.caret;
        self.pending = None;
        self.after_edit();
    }

    pub fn delete_selection(&mut self) {
        if !self.has_selection() {
            return;
        }
        self.checkpoint();
        self.delete_selection_inner();
        self.after_edit();
    }

    // --- Moving -----------------------------------------------------------

    pub fn move_left(&mut self, word: bool, select: bool) {
        if !select && self.has_selection() {
            let (start, _) = self.selection().expect("selection");
            self.set_caret_inner(start, false);
            return;
        }
        let at = self.caret;
        let next = if word {
            self.word_left_from(at)
        } else if at.offset > 0 {
            let text = paragraph_text(&self.document.paragraphs[at.paragraph]);
            Pos {
                paragraph: at.paragraph,
                offset: previous_char_boundary(&text, at.offset),
            }
        } else if at.paragraph > 0 {
            let paragraph = at.paragraph - 1;
            Pos {
                paragraph,
                offset: paragraph_len(&self.document.paragraphs[paragraph]),
            }
        } else {
            at
        };
        self.set_caret_inner(next, select);
    }

    pub fn move_right(&mut self, word: bool, select: bool) {
        if !select && self.has_selection() {
            let (_, end) = self.selection().expect("selection");
            self.set_caret_inner(end, false);
            return;
        }
        let at = self.caret;
        let len = paragraph_len(&self.document.paragraphs[at.paragraph]);
        let next = if word {
            self.word_right_from(at)
        } else if at.offset < len {
            let text = paragraph_text(&self.document.paragraphs[at.paragraph]);
            Pos {
                paragraph: at.paragraph,
                offset: next_char_boundary(&text, at.offset),
            }
        } else if at.paragraph + 1 < self.document.paragraphs.len() {
            Pos {
                paragraph: at.paragraph + 1,
                offset: 0,
            }
        } else {
            at
        };
        self.set_caret_inner(next, select);
    }

    pub fn move_home(&mut self, select: bool) {
        let at = self.caret;
        self.set_caret_inner(Pos { paragraph: at.paragraph, offset: 0 }, select);
    }

    pub fn move_end(&mut self, select: bool) {
        let at = self.caret;
        let len = paragraph_len(&self.document.paragraphs[at.paragraph]);
        self.set_caret_inner(Pos { paragraph: at.paragraph, offset: len }, select);
    }

    pub fn move_up(&mut self, select: bool) {
        let at = self.caret;
        if at.paragraph == 0 {
            self.set_caret_inner(Pos { paragraph: 0, offset: 0 }, select);
            return;
        }
        let paragraph = at.paragraph - 1;
        let len = paragraph_len(&self.document.paragraphs[paragraph]);
        self.set_caret_inner(
            Pos {
                paragraph,
                offset: at.offset.min(len),
            },
            select,
        );
    }

    pub fn move_down(&mut self, select: bool) {
        let at = self.caret;
        if at.paragraph + 1 >= self.document.paragraphs.len() {
            let len = paragraph_len(&self.document.paragraphs[at.paragraph]);
            self.set_caret_inner(Pos { paragraph: at.paragraph, offset: len }, select);
            return;
        }
        let paragraph = at.paragraph + 1;
        let len = paragraph_len(&self.document.paragraphs[paragraph]);
        self.set_caret_inner(
            Pos {
                paragraph,
                offset: at.offset.min(len),
            },
            select,
        );
    }

    // Short names for callers that think in arrow keys.
    pub fn left(&mut self, select: bool) {
        self.move_left(false, select);
    }
    pub fn right(&mut self, select: bool) {
        self.move_right(false, select);
    }
    pub fn word_left(&mut self, select: bool) {
        self.move_left(true, select);
    }
    pub fn word_right(&mut self, select: bool) {
        self.move_right(true, select);
    }
    pub fn home(&mut self, select: bool) {
        self.move_home(select);
    }
    pub fn end(&mut self, select: bool) {
        self.move_end(select);
    }
    pub fn up(&mut self, select: bool) {
        self.move_up(select);
    }
    pub fn down(&mut self, select: bool) {
        self.move_down(select);
    }

    fn word_left_from(&self, at: Pos) -> Pos {
        if at.offset > 0 {
            let text = paragraph_text(&self.document.paragraphs[at.paragraph]);
            return Pos {
                paragraph: at.paragraph,
                offset: word_left_in(&text, at.offset),
            };
        }
        if at.paragraph == 0 {
            return at;
        }
        let paragraph = at.paragraph - 1;
        let text = paragraph_text(&self.document.paragraphs[paragraph]);
        Pos {
            paragraph,
            offset: word_left_in(&text, text.len()),
        }
    }

    fn word_right_from(&self, at: Pos) -> Pos {
        let text = paragraph_text(&self.document.paragraphs[at.paragraph]);
        if at.offset < text.len() {
            return Pos {
                paragraph: at.paragraph,
                offset: word_right_in(&text, at.offset),
            };
        }
        if at.paragraph + 1 < self.document.paragraphs.len() {
            return Pos {
                paragraph: at.paragraph + 1,
                offset: 0,
            };
        }
        at
    }

    // --- Formatting -------------------------------------------------------

    pub fn format_at_caret(&self) -> FormatFlags {
        if let Some(pending) = self.pending {
            return pending;
        }
        let at = self.caret;
        let Some(paragraph) = self.document.paragraphs.get(at.paragraph) else {
            return FormatFlags::default();
        };
        if paragraph.runs.is_empty() {
            return FormatFlags::default();
        }
        let mut start = 0;
        let last = paragraph.runs.len() - 1;
        for (index, run) in paragraph.runs.iter().enumerate() {
            let end = start + run.text.len();
            if at.offset < end || (at.offset == end && index == last) {
                return FormatFlags::of(run);
            }
            if at.offset == end {
                // At a boundary the left run is what typing continues.
                return FormatFlags::of(run);
            }
            start = end;
        }
        FormatFlags::default()
    }

    pub fn format_at_selection(&self) -> FormatFlags {
        let Some((start, end)) = self.selection() else {
            return self.format_at_caret();
        };
        let mut found: Option<FormatFlags> = None;
        for index in start.paragraph..=end.paragraph {
            let paragraph = &self.document.paragraphs[index];
            let len = paragraph_len(paragraph);
            let from = if index == start.paragraph { start.offset } else { 0 };
            let to = if index == end.paragraph { end.offset } else { len };
            if from >= to {
                continue;
            }
            let mut at = 0;
            for run in &paragraph.runs {
                let run_end = at + run.text.len();
                if run_end > from && at < to {
                    let flags = FormatFlags::of(run);
                    found = Some(match found {
                        None => flags,
                        Some(previous) => previous.intersection(flags),
                    });
                }
                at = run_end;
            }
        }
        found.unwrap_or_default()
    }

    pub fn selection_format(&self) -> FormatFlags {
        self.format_at_selection()
    }

    pub fn toggle_bold(&mut self) -> bool {
        self.toggle_flag(
            |flags| flags.bold,
            |flags, value| flags.bold = value,
            |run, value| run.bold = value,
        )
    }

    pub fn toggle_italic(&mut self) -> bool {
        self.toggle_flag(
            |flags| flags.italic,
            |flags, value| flags.italic = value,
            |run, value| run.italic = value,
        )
    }

    pub fn toggle_underline(&mut self) -> bool {
        self.toggle_flag(
            |flags| flags.underline,
            |flags, value| flags.underline = value,
            |run, value| run.underline = value,
        )
    }

    pub fn toggle_strikethrough(&mut self) -> bool {
        self.toggle_flag(
            |flags| flags.strikethrough,
            |flags, value| flags.strikethrough = value,
            |run, value| run.strikethrough = value,
        )
    }

    fn toggle_flag(
        &mut self,
        get: impl Fn(FormatFlags) -> bool,
        set_flags: impl Fn(&mut FormatFlags, bool),
        set_run: impl Fn(&mut Run, bool),
    ) -> bool {
        if !self.has_selection() {
            let mut flags = self.format_at_caret();
            let value = !get(flags);
            set_flags(&mut flags, value);
            self.pending = Some(flags);
            return false;
        }
        let value = !get(self.format_at_selection());
        self.checkpoint();
        self.map_selected_runs(&mut |run| set_run(run, value));
        self.after_edit();
        true
    }

    pub fn set_align(&mut self, align: Align) {
        let paragraphs = self.touched_paragraphs();
        if paragraphs
            .iter()
            .all(|index| self.document.paragraphs[*index].align == align)
        {
            return;
        }
        self.checkpoint();
        for index in paragraphs {
            self.document.paragraphs[index].align = align;
        }
        self.after_edit();
    }

    pub fn align_at_caret(&self) -> Align {
        self.document
            .paragraphs
            .get(self.caret.paragraph)
            .map(|paragraph| paragraph.align)
            .unwrap_or_default()
    }

    pub fn toggle_list(&mut self, kind: ListKind) {
        let paragraphs = self.touched_paragraphs();
        let all = paragraphs
            .iter()
            .all(|index| self.document.paragraphs[*index].list == kind);
        let target = if all { ListKind::None } else { kind };
        self.checkpoint();
        for index in paragraphs {
            self.document.paragraphs[index].list = target;
        }
        self.after_edit();
    }

    pub fn list_at_caret(&self) -> ListKind {
        self.document
            .paragraphs
            .get(self.caret.paragraph)
            .map(|paragraph| paragraph.list)
            .unwrap_or_default()
    }

    /// Clears run formatting to plain, and paragraph properties to left/no
    /// list, like `TextSelection.ClearAllProperties`.
    pub fn clear_format(&mut self) {
        let paragraphs = self.touched_paragraphs();
        let selection = self.selection();
        self.checkpoint();
        if selection.is_some() {
            self.map_selected_runs(&mut |run| {
                run.bold = false;
                run.italic = false;
                run.underline = false;
                run.strikethrough = false;
            });
        } else {
            self.pending = Some(FormatFlags::default());
        }
        for index in paragraphs {
            self.document.paragraphs[index].align = Align::Left;
            self.document.paragraphs[index].list = ListKind::None;
        }
        self.after_edit();
    }

    // --- Undo -------------------------------------------------------------

    pub fn undo(&mut self) -> bool {
        let Some(snapshot) = self.undo_stack.pop() else {
            return false;
        };
        self.redo_stack.push(self.snapshot());
        self.restore(snapshot);
        true
    }

    pub fn redo(&mut self) -> bool {
        let Some(snapshot) = self.redo_stack.pop() else {
            return false;
        };
        self.undo_stack.push(self.snapshot());
        self.restore(snapshot);
        true
    }

    fn snapshot(&self) -> Snapshot {
        Snapshot {
            document: self.document.clone(),
            caret: self.caret,
            anchor: self.anchor,
        }
    }

    fn restore(&mut self, snapshot: Snapshot) {
        self.document = snapshot.document;
        self.caret = snapshot.caret;
        self.anchor = snapshot.anchor;
        self.pending = None;
        self.document.normalize();
    }

    fn checkpoint(&mut self) {
        if self.undo_stack.len() == UNDO_CAP {
            self.undo_stack.remove(0);
        }
        self.undo_stack.push(self.snapshot());
        self.redo_stack.clear();
    }

    // --- Internals --------------------------------------------------------

    fn before(&self, a: Pos, b: Pos) -> bool {
        (a.paragraph, a.offset) <= (b.paragraph, b.offset)
    }

    fn clamp(&self, pos: Pos) -> Pos {
        let paragraph = pos.paragraph.min(self.document.paragraphs.len() - 1);
        let text = paragraph_text(&self.document.paragraphs[paragraph]);
        let mut offset = pos.offset.min(text.len());
        while offset > 0 && !text.is_char_boundary(offset) {
            offset -= 1;
        }
        Pos { paragraph, offset }
    }

    fn set_caret_inner(&mut self, pos: Pos, select: bool) {
        let pos = self.clamp(pos);
        if !select {
            self.anchor = pos;
        }
        self.caret = pos;
        self.pending = None;
    }

    fn after_edit(&mut self) {
        self.document.normalize();
        self.caret = self.clamp(self.caret);
        self.anchor = self.clamp(self.anchor);
    }

    fn delete_selection_inner(&mut self) -> bool {
        let Some((start, end)) = self.selection() else {
            return false;
        };
        let start_runs = &self.document.paragraphs[start.paragraph].runs;
        let (left, _) = split_runs(start_runs, start.offset);
        let end_runs = &self.document.paragraphs[end.paragraph].runs;
        let (_, right) = split_runs(end_runs, end.offset);
        let mut runs = left;
        runs.extend(right);
        let mut paragraph = self.document.paragraphs[start.paragraph].clone();
        paragraph.runs = runs;
        self.document.paragraphs[start.paragraph] = paragraph;
        if end.paragraph > start.paragraph {
            self.document
                .paragraphs
                .drain(start.paragraph + 1..=end.paragraph);
        }
        self.caret = start;
        self.anchor = start;
        true
    }

    fn touched_paragraphs(&self) -> Vec<usize> {
        let Some((start, end)) = self.selection() else {
            return vec![self.caret.paragraph];
        };
        let mut last = end.paragraph;
        if end.offset == 0 && last > start.paragraph {
            last -= 1;
        }
        (start.paragraph..=last).collect()
    }

    fn map_selected_runs(&mut self, f: &mut impl FnMut(&mut Run)) {
        let Some((start, end)) = self.selection() else {
            return;
        };
        for index in start.paragraph..=end.paragraph {
            let paragraph = &mut self.document.paragraphs[index];
            let len = paragraph_len(paragraph);
            let from = if index == start.paragraph { start.offset } else { 0 };
            let to = if index == end.paragraph { end.offset } else { len };
            if from >= to {
                continue;
            }
            paragraph.runs = map_runs(&paragraph.runs, from, to, f);
        }
    }
}

fn paragraph_text(paragraph: &Paragraph) -> String {
    paragraph.runs.iter().map(|run| run.text.as_str()).collect()
}

fn paragraph_len(paragraph: &Paragraph) -> usize {
    paragraph.runs.iter().map(|run| run.text.len()).sum()
}

fn previous_char_boundary(text: &str, offset: usize) -> usize {
    text[..offset]
        .char_indices()
        .next_back()
        .map(|(index, _)| index)
        .unwrap_or(0)
}

fn next_char_boundary(text: &str, offset: usize) -> usize {
    text[offset..]
        .chars()
        .next()
        .map(|ch| offset + ch.len_utf8())
        .unwrap_or(offset)
}

fn push_run(runs: &mut Vec<Run>, text: &str, flags: FormatFlags) {
    if text.is_empty() {
        return;
    }
    runs.push(Run {
        text: text.to_string(),
        bold: flags.bold,
        italic: flags.italic,
        underline: flags.underline,
        strikethrough: flags.strikethrough,
    });
}

/// Splits at a byte offset, keeping formatting on both sides.
fn split_runs(runs: &[Run], offset: usize) -> (Vec<Run>, Vec<Run>) {
    let mut left = Vec::new();
    let mut right = Vec::new();
    let mut at = 0;
    for run in runs {
        let end = at + run.text.len();
        if offset <= at {
            right.push(run.clone());
        } else if offset >= end {
            left.push(run.clone());
        } else {
            let cut = offset - at;
            left.push(Run {
                text: run.text[..cut].to_string(),
                ..run.clone()
            });
            right.push(Run {
                text: run.text[cut..].to_string(),
                ..run.clone()
            });
        }
        at = end;
    }
    (left, right)
}

fn map_runs(runs: &[Run], from: usize, to: usize, f: &mut impl FnMut(&mut Run)) -> Vec<Run> {
    let mut out = Vec::new();
    let mut at = 0;
    for run in runs {
        let end = at + run.text.len();
        if end <= from || at >= to {
            out.push(run.clone());
        } else {
            if at < from {
                out.push(Run {
                    text: run.text[..from - at].to_string(),
                    ..run.clone()
                });
            }
            let start = from.max(at);
            let stop = to.min(end);
            let mut middle = Run {
                text: run.text[start - at..stop - at].to_string(),
                ..run.clone()
            };
            f(&mut middle);
            out.push(middle);
            if end > to {
                out.push(Run {
                    text: run.text[to - at..].to_string(),
                    ..run.clone()
                });
            }
        }
        at = end;
    }
    out
}

fn split_lines(text: &str) -> Vec<&str> {
    let bytes = text.as_bytes();
    let mut lines = Vec::new();
    let mut start = 0;
    let mut i = 0;
    while i < bytes.len() {
        match bytes[i] {
            b'\n' => {
                lines.push(&text[start..i]);
                i += 1;
                start = i;
            }
            b'\r' => {
                lines.push(&text[start..i]);
                i += 1;
                if i < bytes.len() && bytes[i] == b'\n' {
                    i += 1;
                }
                start = i;
            }
            _ => i += 1,
        }
    }
    lines.push(&text[start..]);
    lines
}

fn is_word(ch: char) -> bool {
    ch.is_alphanumeric() || ch == '_'
}

fn word_left_in(text: &str, offset: usize) -> usize {
    let mut at = offset;
    while at > 0 {
        let (index, ch) = text[..at].char_indices().next_back().expect("char");
        if !ch.is_whitespace() {
            break;
        }
        at = index;
    }
    let Some((_, last)) = text[..at].char_indices().next_back() else {
        return 0;
    };
    let word = is_word(last);
    while at > 0 {
        let (index, ch) = text[..at].char_indices().next_back().expect("char");
        if ch.is_whitespace() || is_word(ch) != word {
            break;
        }
        at = index;
    }
    at
}

fn word_right_in(text: &str, offset: usize) -> usize {
    let mut at = offset;
    while at < text.len() {
        let ch = text[at..].chars().next().expect("char");
        if !ch.is_whitespace() {
            break;
        }
        at += ch.len_utf8();
    }
    let Some(first) = text[at..].chars().next() else {
        return at;
    };
    let word = is_word(first);
    while at < text.len() {
        let ch = text[at..].chars().next().expect("char");
        if ch.is_whitespace() || is_word(ch) != word {
            break;
        }
        at += ch.len_utf8();
    }
    at
}

/// The word around `offset` (or the whitespace/punctuation run), for a
/// double-click. Returns a caret position when the text is empty.
pub fn word_bounds(text: &str, offset: usize) -> (usize, usize) {
    if text.is_empty() {
        return (0, 0);
    }
    let mut at = offset.min(text.len());
    while at > 0 && !text.is_char_boundary(at) {
        at -= 1;
    }
    if at == text.len() {
        at = previous_char_boundary(text, at);
    }
    let ch = text[at..].chars().next().unwrap_or(' ');
    if ch.is_whitespace() {
        let mut from = at;
        while from > 0 {
            let (index, previous) = text[..from].char_indices().next_back().expect("char");
            if !previous.is_whitespace() {
                break;
            }
            from = index;
        }
        let mut to = at;
        while to < text.len() {
            let next = text[to..].chars().next().expect("char");
            if !next.is_whitespace() {
                break;
            }
            to += next.len_utf8();
        }
        return (from, to);
    }
    let word = is_word(ch);
    let mut from = at;
    while from > 0 {
        let (index, previous) = text[..from].char_indices().next_back().expect("char");
        if previous.is_whitespace() || is_word(previous) != word {
            break;
        }
        from = index;
    }
    let mut to = at;
    while to < text.len() {
        let next = text[to..].chars().next().expect("char");
        if next.is_whitespace() || is_word(next) != word {
            break;
        }
        to += next.len_utf8();
    }
    (from, to)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn editor(text: &str) -> Editor {
        Editor::from_plain_text(text)
    }

    fn at(paragraph: usize, offset: usize) -> Pos {
        Pos { paragraph, offset }
    }

    #[test]
    fn inserting_text_and_newlines_keeps_the_caret_after_it() {
        let mut e = editor("");
        e.insert_text("hello");
        assert_eq!(e.document().plain_text(), "hello");
        assert_eq!(e.caret(), at(0, 5));
        e.insert_text("\nworld");
        assert_eq!(e.document().plain_text(), "hello\nworld");
        assert_eq!(e.caret(), at(1, 5));
        e.insert_text("\r\n!");
        assert_eq!(e.document().plain_text(), "hello\nworld\n!");
        assert_eq!(e.caret(), at(2, 1));
    }

    #[test]
    fn backspace_and_delete_join_paragraphs() {
        let mut e = editor("one\ntwo");
        e.set_caret(at(1, 0));
        e.backspace();
        assert_eq!(e.document().plain_text(), "onetwo");
        assert_eq!(e.caret(), at(0, 3));
        e.delete();
        assert_eq!(e.document().plain_text(), "onewo");
        e.set_caret(at(0, 3));
        e.delete();
        assert_eq!(e.document().plain_text(), "oneo");
    }

    #[test]
    fn the_first_backspace_on_a_list_item_only_removes_the_list() {
        let mut e = editor("one\ntwo");
        e.set_caret(at(1, 0));
        e.toggle_list(ListKind::Bullets);
        e.backspace();
        assert_eq!(e.document().paragraphs[1].list, ListKind::None);
        assert_eq!(e.document().plain_text(), "one\ntwo");
        e.backspace();
        assert_eq!(e.document().plain_text(), "onetwo");
    }

    #[test]
    fn a_selection_is_replaced_by_typing_and_delete() {
        let mut e = editor("hello world");
        e.set_selection(at(0, 0), at(0, 5));
        e.insert_text("goodbye");
        assert_eq!(e.document().plain_text(), "goodbye world");
        assert_eq!(e.caret(), at(0, 7));
        e.set_selection(at(0, 0), at(0, 7));
        e.delete_selection();
        assert_eq!(e.document().plain_text(), " world");
        assert!(!e.has_selection());
    }

    #[test]
    fn a_selection_across_paragraphs_is_one_piece() {
        let mut e = editor("first\nsecond\nthird");
        e.set_selection(at(0, 2), at(2, 2));
        assert_eq!(e.selection_text(), "rst\nsecond\nth");
        e.insert_text("X");
        assert_eq!(e.document().plain_text(), "fiXird");
        assert_eq!(e.caret(), at(0, 3));
    }

    #[test]
    fn toggling_bold_splits_runs_at_the_selection() {
        let mut e = editor("hello world");
        e.set_selection(at(0, 0), at(0, 5));
        assert!(e.toggle_bold());
        let runs = &e.document().paragraphs[0].runs;
        assert_eq!(runs.len(), 2);
        assert_eq!(runs[0].text, "hello");
        assert!(runs[0].bold);
        assert_eq!(runs[1].text, " world");
        assert!(!runs[1].bold);
        assert!(e.format_at_selection().bold);
        e.toggle_italic();
        assert!(e.format_at_selection().bold);
        assert!(e.format_at_selection().italic);
    }

    #[test]
    fn a_mixed_selection_reports_false_and_toggles_everything_on() {
        let mut e = editor("hello world");
        e.set_selection(at(0, 0), at(0, 5));
        e.toggle_bold();
        e.set_selection(at(0, 0), at(0, 8));
        assert!(!e.format_at_selection().bold);
        e.toggle_italic();
        assert!(e.format_at_selection().italic);
        assert_eq!(e.document().plain_text(), "hello world");
    }

    #[test]
    fn a_toggle_without_a_selection_is_pending_for_typing() {
        let mut e = editor("abc");
        e.set_caret(at(0, 3));
        e.toggle_bold();
        assert_eq!(e.pending_format(), Some(FormatFlags { bold: true, ..Default::default() }));
        e.insert_text("d");
        let runs = &e.document().paragraphs[0].runs;
        assert_eq!(runs.len(), 2);
        assert_eq!(runs[0].text, "abc");
        assert!(!runs[0].bold);
        assert_eq!(runs[1].text, "d");
        assert!(runs[1].bold);
        e.move_left(false, false);
        assert_eq!(e.pending_format(), None);
    }

    #[test]
    fn a_newline_in_a_list_carries_the_list_and_alignment() {
        let mut e = editor("one");
        e.set_align(Align::Center);
        e.toggle_list(ListKind::Bullets);
        e.set_caret(at(0, 3));
        e.insert_text("\ntwo");
        assert_eq!(e.document().plain_text(), "one\ntwo");
        assert_eq!(e.caret(), at(1, 3));
        for paragraph in &e.document().paragraphs {
            assert_eq!(paragraph.list, ListKind::Bullets);
            assert_eq!(paragraph.align, Align::Center);
        }
    }

    #[test]
    fn lists_toggle_whole_paragraphs_and_keep_plain_text() {
        let mut e = editor("one\ntwo\nthree");
        e.set_selection(at(0, 1), at(1, 1));
        e.toggle_list(ListKind::Numbering);
        assert_eq!(e.document().paragraphs[0].list, ListKind::Numbering);
        assert_eq!(e.document().paragraphs[1].list, ListKind::Numbering);
        assert_eq!(e.document().paragraphs[2].list, ListKind::None);
        assert_eq!(e.document().plain_text(), "one\ntwo\nthree");
        e.toggle_list(ListKind::Numbering);
        assert_eq!(e.document().paragraphs[0].list, ListKind::None);
        assert_eq!(e.document().paragraphs[1].list, ListKind::None);
    }

    #[test]
    fn alignment_and_clear_format_touch_the_same_paragraphs() {
        let mut e = editor("one\ntwo\nthree");
        e.set_selection(at(0, 0), at(1, 3));
        e.set_align(Align::Center);
        assert_eq!(e.align_at_caret(), Align::Center);
        assert_eq!(e.document().paragraphs[2].align, Align::Left);
        e.set_caret(at(0, 1));
        e.toggle_bold();
        e.set_caret(at(1, 2));
        e.toggle_italic();
        e.set_selection(at(0, 0), at(1, 3));
        e.clear_format();
        assert_eq!(e.document().paragraphs[0].align, Align::Left);
        assert_eq!(e.document().paragraphs[0].list, ListKind::None);
        assert_eq!(e.document().paragraphs[1].align, Align::Left);
        for run in &e.document().paragraphs[0].runs {
            assert!(!run.bold && !run.italic && !run.underline && !run.strikethrough);
        }
        assert_eq!(e.document().plain_text(), "one\ntwo\nthree");
    }

    #[test]
    fn undo_and_redo_restore_the_document_and_caret() {
        let mut e = editor("abc");
        e.set_caret(at(0, 3));
        e.insert_text("d");
        e.insert_text("e");
        assert_eq!(e.document().plain_text(), "abcde");
        assert!(e.undo());
        assert_eq!(e.document().plain_text(), "abcd");
        assert_eq!(e.caret(), at(0, 4));
        assert!(e.undo());
        assert_eq!(e.document().plain_text(), "abc");
        assert!(e.redo());
        assert_eq!(e.document().plain_text(), "abcd");
        assert!(e.can_redo());
    }

    #[test]
    fn word_movement_and_selection_work_on_plain_words() {
        let mut e = editor("hello world");
        e.set_caret(at(0, 11));
        e.move_left(true, false);
        assert_eq!(e.caret(), at(0, 6));
        e.move_left(true, true);
        assert_eq!(e.caret(), at(0, 0));
        assert_eq!(e.selection_text(), "hello ");
        e.move_right(true, false);
        assert_eq!(e.caret(), at(0, 6));
        e.move_end(false);
        assert_eq!(e.caret(), at(0, 11));
        e.move_home(true);
        assert_eq!(e.selection_text(), "hello world");
    }

    #[test]
    fn select_all_covers_every_paragraph() {
        let mut e = editor("a\nbc");
        e.select_all();
        assert_eq!(e.selection_text(), "a\nbc");
        e.insert_text("z");
        assert_eq!(e.document().plain_text(), "z");
        assert_eq!(e.caret(), at(0, 1));
    }

    #[test]
    fn select_word_at_handles_punctuation_and_space() {
        let mut e = editor("hello, world");
        e.select_word_at(at(0, 2));
        assert_eq!(e.selection_text(), "hello");
        e.select_word_at(at(0, 5));
        assert_eq!(e.selection_text(), ",");
        e.select_word_at(at(0, 6));
        assert_eq!(e.selection_text(), " ");
    }

    #[test]
    fn movement_clamps_to_the_shorter_paragraph() {
        let mut e = editor("long line\nx");
        e.set_caret(at(0, 8));
        e.move_down(false);
        assert_eq!(e.caret(), at(1, 1));
        e.move_up(false);
        assert_eq!(e.caret(), at(0, 1));
    }

    #[test]
    fn selection_document_keeps_runs_and_paragraph_properties() {
        let mut e = editor("hello world");
        e.set_selection(at(0, 0), at(0, 5));
        e.toggle_bold();
        e.set_selection(at(0, 2), at(0, 8));
        let document = e.selection_document().expect("selected document");
        assert_eq!(document.plain_text(), "llo wo");
        let runs = &document.paragraphs[0].runs;
        assert!(runs.iter().any(|run| run.bold && run.text == "llo"));
        assert!(runs.iter().any(|run| !run.bold && run.text == " wo"));
        e.set_caret(at(0, 1));
        assert!(e.selection_document().is_none());
    }

    #[test]
    fn rich_paste_merges_runs_and_keeps_the_caret_before_the_tail() {
        let mut e = editor("hello world");
        e.set_caret(at(0, 5));
        let source = Document {
            paragraphs: vec![
                Paragraph {
                    runs: vec![Run { text: " brave".into(), bold: true, ..Run::default() }],
                    align: Align::Center,
                    list: ListKind::None,
                },
                Paragraph {
                    runs: vec![Run { text: "new".into(), italic: true, ..Run::default() }],
                    align: Align::Right,
                    list: ListKind::Bullets,
                },
            ],
        };
        e.replace_selection_document(&source);
        assert_eq!(e.document().plain_text(), "hello brave\nnew world");
        assert_eq!(e.caret(), at(1, 3));
        let first = &e.document().paragraphs[0];
        assert_eq!(first.align, Align::Left);
        assert!(first.runs.iter().any(|run| run.bold && run.text == " brave"));
        let last = &e.document().paragraphs[1];
        assert_eq!(last.align, Align::Left);
        assert!(last.runs.iter().any(|run| run.italic && run.text == "new"));
        assert!(last.runs.iter().any(|run| run.text == " world"));
    }

    #[test]
    fn rich_paste_replaces_the_selection() {
        let mut e = editor("hello world");
        e.set_selection(at(0, 5), at(0, 11));
        let source = Document {
            paragraphs: vec![Paragraph {
                runs: vec![Run { text: " there".into(), underline: true, ..Run::default() }],
                align: Align::Left,
                list: ListKind::None,
            }],
        };
        e.replace_selection_document(&source);
        assert_eq!(e.document().plain_text(), "hello there");
        assert_eq!(e.caret(), at(0, 11));
        assert!(e.document().paragraphs[0].runs.iter().any(|run| run.underline && run.text == " there"));
    }
}
