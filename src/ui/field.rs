//! A one-line text field in the island: what is typed, the selection and
//! the keyboard, which it takes when clicked and hands back when done.

use windows::Win32::Foundation::HWND;
use windows::Win32::Graphics::DirectWrite::{DWRITE_HIT_TEST_METRICS, IDWriteTextLayout};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetDoubleClickTime, GetKeyState, VIRTUAL_KEY, VK_BACK, VK_CONTROL, VK_DELETE,
    VK_END, VK_HOME, VK_LEFT, VK_RIGHT, VK_SHIFT,
};
use windows::Win32::UI::WindowsAndMessaging::{
    GetForegroundWindow, GetMessageTime, GetSystemMetrics, SetForegroundWindow, SM_CXDOUBLECLK,
    SM_CYDOUBLECLK,
};
use windows::core::BOOL;

use super::edit::{Text, from_utf16, to_utf16};
use crate::clipboard::watch::{self, Payload};
use crate::config::Rgba;
use crate::layout::RectF;
use crate::log;
use crate::ui::painter::{Painter, TextStyle, effective_text_scale, layout_metrics, text_scale};

/// The character a `WM_CHAR` completes: some (emoji, rare kanji in a
/// folder path) arrive as a surrogate pair, two messages. `half` keeps
/// the first unit until the second completes it; a unit that completes
/// nothing is dropped, so a stray half never leaks into the text.
pub fn joined_char(half: &mut Option<u16>, unit: u16) -> Option<char> {
    let first = half.take();
    if (0xD800..0xDC00).contains(&unit) {
        *half = Some(unit);
        return None;
    }
    char::decode_utf16(first.into_iter().chain([unit]))
        .last()?
        .ok()
}

pub const MAX_TEXT: usize = 64;
const CARET_H: f32 = 14.0;
const CARET_W: f32 = 1.5;

/// Grows `r` to at least `h` high, keeping its horizontal middle line, so
/// a line taller than its box (large text size) is not clipped top/bottom.
fn fit_height(r: RectF, h: f32) -> RectF {
    if r.h >= h {
        r
    } else {
        RectF { y: r.y + (r.h - h) / 2.0, h, ..r }
    }
}

/// The height of one line of `size` text as the painter scales it.
fn line_height(size: f32) -> f32 {
    size * effective_text_scale(size, text_scale()) * 1.4
}

/// What Ctrl and a letter arrive as.
const CTRL_A: char = '\u{1}';
const CTRL_C: char = '\u{3}';
const CTRL_V: char = '\u{16}';
const CTRL_X: char = '\u{18}';
const CTRL_Y: char = '\u{19}';
const CTRL_Z: char = '\u{1a}';
const CTRL_BACKSPACE: char = '\u{7f}';

/// The keyboard while something in the island is typed into.
#[derive(Default, Clone)]
pub struct Keyboard {
    active: bool,
    /// The window that had the keyboard before, and the island's own.
    prev: Option<isize>,
    own: isize,
}

impl Keyboard {
    pub fn active(&self) -> bool {
        self.active
    }

    /// Takes the keyboard for the island's window.
    pub fn focus(&mut self, hwnd: HWND) {
        if self.has_keyboard() {
            return;
        }
        self.active = true;
        self.own = hwnd.0 as isize;
        let prev = unsafe { GetForegroundWindow() };
        if prev != hwnd {
            self.prev = Some(prev.0 as isize);
        }
        unsafe {
            let _ = SetForegroundWindow(hwnd);
        }
    }

    /// Whether what is typed comes here: the user may have clicked into
    /// another window since.
    pub fn has_keyboard(&self) -> bool {
        self.active && unsafe { GetForegroundWindow() }.0 as isize == self.own
    }

    /// Done, with the keyboard about to go elsewhere by itself.
    pub fn let_go(&mut self) {
        self.active = false;
        self.prev = None;
    }

    /// Gives the keyboard back to the window that had it, unless the user
    /// has already moved on to another.
    pub fn release(&mut self) {
        let ours = self.has_keyboard();
        self.active = false;
        if let Some(h) = self.prev.take().filter(|_| ours) {
            unsafe {
                let _ = SetForegroundWindow(HWND(h as *mut _));
            }
        }
    }
}

#[derive(Clone)]
pub struct Field {
    /// Kept in step with `edit`, so callers may still read and assign it.
    pub text: String,
    edit: Text,
    keys: Keyboard,
    /// Most characters this field takes (paths are longer than searches).
    pub max_chars: usize,
    /// As drawn last: where, the line, and how far it is scrolled.
    area: RectF,
    layout: Option<IDWriteTextLayout>,
    scroll: f32,
    top: f32,
    follow: bool,
    secret: bool,
    hint: bool,
    /// Ink for the text, when a caller previews a colour.
    ink: Option<Rgba>,
    /// Start at the top of a tall box instead of centring one line.
    top_aligned: bool,
    /// The caret as drawn last, in the panel's DIP coordinates.
    caret: Option<RectF>,
    last_click: Option<(i32, f32, f32)>,
    /// `on_key` took a Backspace whose `WM_CHAR` is still on its way.
    skip_backspace: bool,
}

impl Default for Field {
    fn default() -> Self {
        let mut edit = Text::default();
        edit.set_limit(MAX_TEXT);
        Field {
            text: String::new(),
            edit,
            keys: Keyboard::default(),
            max_chars: MAX_TEXT,
            area: RectF::default(),
            layout: None,
            scroll: 0.0,
            top: 0.0,
            follow: false,
            secret: false,
            hint: false,
            ink: None,
            top_aligned: false,
            caret: None,
            last_click: None,
            skip_backspace: false,
        }
    }
}

fn held(key: VIRTUAL_KEY) -> bool {
    unsafe { GetKeyState(key.0.into()) < 0 }
}

/// How far to scroll so that `left..right` shows in a view `w` wide.
fn into_view(scroll: f32, left: f32, right: f32, w: f32) -> f32 {
    scroll.max(right - w).min(left).max(0.0)
}

impl Field {
    /// Being typed into, for a picture: without a window.
    #[cfg(test)]
    pub fn typed(text: &str) -> Field {
        let mut field = Field {
            text: text.into(),
            keys: Keyboard { active: true, ..Keyboard::default() },
            ..Field::default()
        };
        field.edit = Text::new(text);
        field.edit.set_limit(field.max_chars);
        field
    }

    pub fn with_max(mut self, max_chars: usize) -> Field {
        self.max_chars = max_chars;
        self.edit.set_limit(max_chars);
        self
    }
    /// Sets (or clears) the colour the text is drawn in.
    pub fn set_ink(&mut self, color: Option<Rgba>) {
        self.ink = color;
    }

    /// Puts the line at the top of its box; used by the large editor fields.
    pub fn set_top_aligned(&mut self, top: bool) {
        self.top_aligned = top;
    }

    pub fn active(&self) -> bool {
        self.keys.active()
    }

    /// Where the caret was drawn, for the IME's composition window.
    /// `None` while inactive or showing the hint.
    pub fn caret_rect(&self) -> Option<RectF> {
        if self.hint || !self.active() { None } else { self.caret }
    }

    pub fn focus(&mut self, hwnd: HWND) {
        self.follow = true;
        self.keys.focus(hwnd);
    }

    pub fn has_keyboard(&self) -> bool {
        self.keys.has_keyboard()
    }

    pub fn let_go(&mut self) {
        self.keys.let_go()
    }

    pub fn release(&mut self) {
        self.keys.release();
    }

    /// Takes in a `text` changed from outside, caret at its end.
    fn sync(&mut self) {
        if self.edit.as_str() != self.text.as_str() {
            self.edit = Text::new(&self.text);
            self.edit.set_limit(self.max_chars);
            self.scroll = 0.0;
            self.follow = true;
            self.layout = None;
        }
    }

    /// Gives the edited text back to the public string.
    fn commit(&mut self) {
        if self.edit.as_str() != self.text.as_str() {
            self.text.clear();
            self.text.push_str(self.edit.as_str());
            self.layout = None;
        }
    }

    /// Whether the key meant something here. Enter, Esc and Tab are left to
    /// the caller, as are the keys of a text of several lines.
    pub fn on_key(&mut self, key: VIRTUAL_KEY) -> bool {
        self.sync();
        if key != VK_BACK {
            self.skip_backspace = false;
        }
        let (word, select) = (held(VK_CONTROL), held(VK_SHIFT));
        match key {
            VK_LEFT => self.edit.left(word, select),
            VK_RIGHT => self.edit.right(word, select),
            VK_HOME => self.edit.go_to(0, select),
            VK_END => self.edit.go_to(self.edit.as_str().len(), select),
            VK_DELETE => self.edit.delete(word),
            VK_BACK => {
                self.edit.backspace(word);
                self.skip_backspace = true;
            }
            _ => return false,
        }
        self.follow = true;
        self.commit();
        true
    }

    /// A typed character, or Ctrl and a letter. Enter, Esc and Tab are not
    /// taken: the caller decides what they do.
    pub fn on_char(&mut self, c: char, hwnd: HWND) {
        self.sync();
        if self.skip_backspace {
            self.skip_backspace = false;
            if matches!(c, '\u{8}' | CTRL_BACKSPACE) {
                return;
            }
        }
        match c {
            '\u{8}' => self.edit.backspace(false),
            CTRL_BACKSPACE => self.edit.backspace(true),
            CTRL_A => self.edit.select_all(),
            CTRL_C => {
                self.copy_to(hwnd);
                return;
            }
            CTRL_X => {
                if self.secret || !self.copy_to(hwnd) {
                    return;
                }
                self.edit.backspace(false);
            }
            CTRL_V => {
                if let Some(text) = watch::read_text(hwnd) {
                    self.paste_text(&text);
                }
                return;
            }
            CTRL_Z => {
                self.edit.undo();
            }
            CTRL_Y => {
                self.edit.redo();
            }
            c if c.is_control() => return,
            c => self.edit.type_char(c),
        }
        self.follow = true;
        self.commit();
    }

    /// Pasted text on one line, cut to what the field still takes.
    pub fn paste_text(&mut self, text: &str) {
        self.sync();
        let line: String = text.chars().map(|c| if c.is_control() { ' ' } else { c }).collect();
        self.edit.insert(&line);
        self.follow = true;
        self.commit();
    }

    /// The selection to copy, unless this is a password or there is none.
    fn copy_text(&self) -> Option<String> {
        if self.secret || self.edit.selection().is_empty() {
            return None;
        }
        Some(self.edit.selected().to_string())
    }

    fn copy_to(&self, hwnd: HWND) -> bool {
        let Some(text) = self.copy_text() else {
            return false;
        };
        if let Err(e) = watch::write(hwnd, Payload::Text(&text.replace('\n', "\r\n"))) {
            log::debug(&format!("copying from a field failed: {e}"));
        }
        true
    }

    /// The text (or `hint` while empty and unused) in `r`, with a caret.
    pub fn draw(&mut self, p: &mut Painter, r: RectF, hint: &str, size: f32) {
        self.paint(p, r, hint, size, false);
    }

    /// The same, with the characters hidden (a password).
    pub fn draw_secret(&mut self, p: &mut Painter, r: RectF, hint: &str, size: f32) {
        self.paint(p, r, hint, size, true);
    }

    fn paint(&mut self, p: &mut Painter, r: RectF, hint: &str, size: f32, secret: bool) {
        self.sync();
        self.secret = secret;
        self.area = r;
        self.caret = None;
        let theme = p.theme.clone();
        let scaled = size * effective_text_scale(size, text_scale());
        let line_h = line_height(size);
        if self.text.is_empty() && !self.active() {
            self.hint = true;
            self.layout = None;
            self.scroll = 0.0;
            let st = TextStyle { size, color: theme.subtext, ..TextStyle::default() };
            let hint_rect = if self.top_aligned {
                RectF { h: line_h, ..r }
            } else {
                fit_height(r, line_h)
            };
            p.text(hint, hint_rect, &st);
            return;
        }
        self.hint = false;
        let hidden;
        let shown = if secret {
            hidden = "•".repeat(self.text.chars().count());
            hidden.as_str()
        } else {
            self.text.as_str()
        };
        let ink = self.ink.unwrap_or(theme.text);
        let st = TextStyle { size, color: ink, ..TextStyle::default() };
        let Some(layout) = p.line(shown, &st) else {
            self.layout = None;
            let text_rect = if self.top_aligned {
                RectF { h: line_h, ..r }
            } else {
                fit_height(r, line_h)
            };
            p.text(shown, text_rect, &st);
            return;
        };
        let (wide, high) = layout_metrics(&layout);
        self.top = if self.top_aligned { 0.0 } else { (r.h - high) / 2.0 };
        let caret = p.caret_rect(&layout, self.shown_pos(self.edit.caret()));
        if self.follow {
            if let Some(c) = &caret {
                self.scroll = into_view(self.scroll, c.x, c.x + CARET_W, r.w);
            }
            self.follow = false;
        }
        self.scroll = self.scroll.clamp(0.0, (wide - r.w).max(0.0));
        p.push_clip(fit_height(r, high));
        if self.active() {
            let selection = self.edit.selection();
            if !selection.is_empty() {
                let from = self.shown_pos(selection.start);
                let to = self.shown_pos(selection.end);
                let color = Rgba(theme.accent.0, theme.accent.1, theme.accent.2, 0x55);
                for rect in p.selection_rects(&layout, from, to) {
                    let y = r.y + self.top + rect.y;
                    p.round_rect(RectF { x: r.x - self.scroll + rect.x, y, ..rect }, 2.0, color);
                }
            }
        }
        p.draw_lines(&layout, r.x - self.scroll, r.y + self.top, ink);
        if self.active() {
            let x = caret.map_or(r.x, |c| r.x - self.scroll + c.x).min(r.x + r.w - CARET_W);
            let caret_h = CARET_H.max(high * 0.8).max(scaled);
            let y = if self.top_aligned {
                r.y
            } else {
                r.y + (r.h - caret_h) / 2.0
            };
            let rect = RectF { x, y, w: CARET_W, h: caret_h };
            self.caret = Some(rect);
            p.round_rect(rect, CARET_W / 2.0, ink);
        }
        p.pop_clip();
        self.layout = Some(layout);
    }

    /// A byte place in the text as a place in what is drawn.
    fn shown_pos(&self, at: usize) -> u32 {
        if self.secret {
            self.text[..at].chars().count() as u32
        } else {
            to_utf16(&self.text, at)
        }
    }

    /// A place in what is drawn back in the text.
    fn text_pos(&self, at: u32) -> usize {
        if self.secret {
            self.text
                .char_indices()
                .nth(at as usize)
                .map_or(self.text.len(), |(i, _)| i)
        } else {
            from_utf16(&self.text, at)
        }
    }

    /// Where a point of the island is in the line: the caret place and the
    /// character under it.
    fn hit(&self, x: f32, y: f32) -> Option<(usize, usize)> {
        let layout = self.layout.as_ref()?;
        let (mut after, mut inside, mut m) =
            (BOOL(0), BOOL(0), DWRITE_HIT_TEST_METRICS::default());
        let lx = x - self.area.x + self.scroll;
        let ly = y - self.area.y - self.top;
        unsafe { layout.HitTestPoint(lx, ly, &mut after, &mut inside, &mut m).ok()? };
        let caret = m.textPosition + if after.as_bool() { m.length } else { 0 };
        Some((self.text_pos(caret), self.text_pos(m.textPosition)))
    }

    fn place(&mut self, x: f32, y: f32, select: bool) {
        if self.text.is_empty() {
            self.edit.go_to(0, select);
            self.follow = true;
            return;
        }
        if let Some((caret, _)) = self.hit(x, y) {
            self.edit.go_to(caret, select);
            self.follow = true;
        }
    }

    /// The button went down at a point of the island; whether it was in here.
    pub fn press(&mut self, x: f32, y: f32) -> bool {
        self.sync();
        if !self.area.contains(x, y) {
            return false;
        }
        let now = unsafe { GetMessageTime() };
        let again = now > 0
            && self.last_click.is_some_and(|(then, lx, ly)| {
                now.wrapping_sub(then) as u32 <= unsafe { GetDoubleClickTime() }
                    && (x - lx).abs() <= unsafe { GetSystemMetrics(SM_CXDOUBLECLK) } as f32
                    && (y - ly).abs() <= unsafe { GetSystemMetrics(SM_CYDOUBLECLK) } as f32
            });
        self.last_click = Some((now, x, y));
        if again {
            self.double_click(x, y);
        } else {
            self.place(x, y, false);
        }
        true
    }

    /// It is still down and has moved: select up to there.
    pub fn drag(&mut self, x: f32, y: f32) {
        self.sync();
        self.place(x, y, true);
    }

    /// The second press in the same place: the word under it.
    pub fn double_click(&mut self, x: f32, y: f32) {
        self.sync();
        if !self.area.contains(x, y) {
            return;
        }
        if self.text.is_empty() {
            self.edit.go_to(0, false);
            return;
        }
        if let Some((_, at)) = self.hit(x, y) {
            self.edit.select_word(at);
            self.follow = true;
            self.commit();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows::Win32::UI::Input::KeyboardAndMouse::{VK_ESCAPE, VK_RETURN, VK_TAB};

    #[test]
    fn characters_that_come_in_two_are_put_together() {
        let mut half = None;
        assert_eq!(joined_char(&mut half, u16::from(b'a')), Some('a'));
        // U+1F44D and a kanji outside the BMP (U+20BB7), as WM_CHAR pairs.
        assert_eq!(joined_char(&mut half, 0xD83D), None);
        assert_eq!(joined_char(&mut half, 0xDC4D), Some('👍'));
        assert_eq!(joined_char(&mut half, 0xD842), None);
        assert_eq!(joined_char(&mut half, 0xDFB7), Some('\u{20BB7}'));
        // A high half followed by plain text drops the half, keeps the text.
        assert_eq!(joined_char(&mut half, 0xD83D), None);
        assert_eq!(joined_char(&mut half, u16::from(b'b')), Some('b'));
        // A lone low half completes nothing.
        assert_eq!(joined_char(&mut half, 0xDC4D), None);
        assert_eq!(half, None);
    }

    #[test]
    fn fit_height_grows_a_short_box_around_its_middle() {
        let r = RectF { x: 8.0, y: 100.0, w: 200.0, h: 11.0 };
        assert_eq!(fit_height(r, 11.0), r);
        assert_eq!(fit_height(r, 8.0), r);
        let grown = fit_height(r, 23.0);
        assert_eq!(grown, RectF { y: 94.0, h: 23.0, ..r });
        assert_eq!(grown.y + grown.h / 2.0, r.y + r.h / 2.0);
    }

    fn field_with(text: &str) -> Field {
        let mut field = Field::default();
        field.text = text.into();
        field.sync();
        field
    }

    #[test]
    fn scrolling_shows_the_caret_and_no_more_than_needed() {
        assert_eq!(into_view(0.0, 0.0, 2.0, 80.0), 0.0);
        assert_eq!(into_view(0.0, 100.0, 102.0, 80.0), 22.0);
        assert_eq!(into_view(50.0, 10.0, 12.0, 80.0), 10.0);
    }

    #[test]
    fn typing_goes_in_at_the_caret_and_over_a_selection() {
        let mut field = Field::typed("helo");
        field.edit.left(false, false);
        field.on_char('l', HWND::default());
        assert_eq!(field.text, "hello");
        field.edit.go_to(0, false);
        field.edit.go_to(4, true);
        assert_eq!(field.edit.selected(), "hell");
        field.on_char('J', HWND::default());
        assert_eq!((field.text.as_str(), field.edit.caret()), ("Jo", 1));
    }

    #[test]
    fn backspace_and_delete_take_characters_and_words() {
        let mut field = field_with("one two  three");
        field.on_char('\u{8}', HWND::default());
        assert_eq!(field.text, "one two  thre");
        field.on_char(CTRL_BACKSPACE, HWND::default());
        assert_eq!(field.text, "one two  ");
        field.edit.go_to(0, false);
        field.edit.delete(false);
        assert_eq!(field.edit.as_str(), "ne two  ");
        field.edit.delete(true);
        assert_eq!(field.edit.as_str(), " two  ");
    }

    #[test]
    fn escape_enter_and_tab_are_left_to_the_caller() {
        let mut field = Field::typed("abc");
        field.on_char('\u{1b}', HWND::default());
        field.on_char('\r', HWND::default());
        field.on_char('\t', HWND::default());
        assert_eq!(field.text, "abc");
        assert!(!field.on_key(VK_ESCAPE));
        assert!(!field.on_key(VK_RETURN));
        assert!(!field.on_key(VK_TAB));
    }

    #[test]
    fn a_password_never_copies_or_cuts() {
        let mut field = Field::typed("hunter2");
        field.edit.select_all();
        assert_eq!(field.copy_text().as_deref(), Some("hunter2"));
        field.secret = true;
        assert_eq!(field.copy_text(), None);
        field.on_char(CTRL_X, HWND::default());
        assert_eq!(field.text, "hunter2");
    }

    #[test]
    fn pasted_text_is_one_line_and_cut_at_the_limit() {
        let mut field = Field::default().with_max(5);
        field.text = "abc".into();
        field.sync();
        field.paste_text("12\r\n3456789");
        assert_eq!(field.text, "abc12");
        field.edit.select_all();
        field.paste_text("xy\tz");
        assert_eq!(field.text, "xy z");
    }

    #[test]
    fn text_changed_from_outside_is_picked_up() {
        let mut field = Field::default();
        field.text = "hello".into();
        field.sync();
        assert_eq!(field.edit.as_str(), "hello");
        assert_eq!(field.edit.caret(), 5);
        field.edit.go_to(0, false);
        field.on_char('H', HWND::default());
        assert_eq!(field.text, "Hhello");
    }

    #[test]
    fn undo_and_redo_are_on_the_keys() {
        let mut field = Field::typed("");
        field.on_char('a', HWND::default());
        field.on_char(' ', HWND::default());
        field.on_char('b', HWND::default());
        field.on_char(CTRL_Z, HWND::default());
        assert_eq!(field.text, "a ");
        field.on_char(CTRL_Y, HWND::default());
        assert_eq!(field.text, "a b");
    }
}