//! Editing model and selection state for text inputs and selectable labels.

use triton_engine::ui::{InputEvent, Key};

/// Maximum undo/redo snapshots retained per text input.
const MAX_UNDO_HISTORY: usize = 64;

#[derive(Debug, Clone, PartialEq, Eq, Default)]
struct EditHistory {
    undo_stack: Vec<(String, usize)>,
    redo_stack: Vec<(String, usize)>,
}

/// Single- or multi-line text input state with byte-safe UTF-8 editing,
/// selection (`anchor..cursor`), word navigation/deletion, clipboard actions,
/// and bounded undo/redo history.
///
/// Text an input method commits arrives as a key press carrying the text,
/// like typing. Preedit text is displayed separately from the committed value.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TextInputState {
    pub value: String,
    /// Byte offset in `value` (always on a valid UTF-8 char boundary).
    pub cursor: usize,
    /// Selection anchor byte offset; when `Some(a)` and `a != cursor`, the
    /// active selection is `a.min(cursor)..a.max(cursor)`.
    pub anchor: Option<usize>,
    /// Allow newlines (`Enter` inserts `\n`, Up/Down navigate lines).
    pub multiline: bool,
    /// Sensitive/password mode: disables undo/redo plaintext history and blocks
    /// clipboard copy/cut extraction.
    pub sensitive: bool,
    pub caret_visible: bool,
    history: Option<Box<EditHistory>>,
}

impl Default for TextInputState {
    fn default() -> Self {
        Self::new("")
    }
}

/// Actions produced by [`TextInputState::apply_key`] keyboard handling.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TextInputAction {
    Changed,
    Submit,
    Escape,
    /// User pressed `Ctrl+C` with a non-empty selection.
    Copy(String),
    /// User pressed `Ctrl+X` with a non-empty selection (already removed).
    Cut(String),
    /// User pressed `Ctrl+V`; caller/engine should request clipboard paste.
    RequestPaste,
}

impl TextInputState {
    pub fn new(initial: impl Into<String>) -> Self {
        let value = initial.into();
        let cursor = value.len();
        Self {
            value,
            cursor,
            anchor: None,
            multiline: false,
            sensitive: false,
            caret_visible: true,
            history: None,
        }
    }

    /// Create a multiline [`TextInputState`] (for [`super::text_area`]).
    pub fn new_multiline(initial: impl Into<String>) -> Self {
        let mut s = Self::new(initial);
        s.multiline = true;
        s
    }

    /// Create a sensitive/password [`TextInputState`] that never records
    /// plaintext undo history and blocks `Ctrl+C`/`Ctrl+X` clipboard extraction.
    pub fn new_sensitive() -> Self {
        let mut s = Self::new("");
        s.sensitive = true;
        s
    }

    /// Enable or disable sensitive/password mode. Enabling immediately drops
    /// any accumulated undo/redo history.
    pub fn set_sensitive(&mut self, sensitive: bool) {
        self.sensitive = sensitive;
        if sensitive {
            self.history = None;
        }
    }

    /// Replace the buffer value safely, normalizing cursor and selection anchor
    /// to valid UTF-8 character boundaries.
    pub fn set_value(&mut self, value: impl Into<String>) {
        self.value = value.into();
        self.cursor = self.value.len();
        self.anchor = None;
    }

    /// Ensure `cursor` and `anchor` lie on valid UTF-8 character boundaries
    /// within `0..=self.value.len()`.
    pub fn normalize_cursors(&mut self) {
        self.cursor = clamp_char_boundary(&self.value, self.cursor);
        if let Some(a) = self.anchor {
            self.anchor = Some(clamp_char_boundary(&self.value, a));
        }
    }

    /// Active selection byte range, if non-empty.
    pub fn selection_range(&self) -> Option<std::ops::Range<usize>> {
        let a = clamp_char_boundary(&self.value, self.anchor?);
        let c = clamp_char_boundary(&self.value, self.cursor);
        if a == c {
            return None;
        }
        let lo = a.min(c);
        let hi = a.max(c);
        (lo < hi).then_some(lo..hi)
    }

    /// Currently selected substring, if any.
    pub fn selected_text(&self) -> Option<&str> {
        let r = self.selection_range()?;
        self.value.get(r)
    }

    /// Clear any active selection without moving the cursor.
    pub fn clear_selection(&mut self) {
        self.anchor = None;
    }

    /// Select the entire buffer.
    pub fn select_all(&mut self) {
        self.anchor = Some(0);
        self.cursor = self.value.len();
        self.caret_visible = true;
    }

    /// Select the word surrounding `byte` (for double-click selection).
    pub fn select_word_at(&mut self, byte: usize) {
        let idx = clamp_char_boundary(&self.value, byte);
        let start = word_boundary_left(&self.value, idx);
        let end = word_boundary_right(&self.value, idx);
        self.anchor = Some(start);
        self.cursor = end;
        self.caret_visible = true;
    }

    /// Select the full line containing `byte` (for triple-click selection).
    pub fn select_line_at(&mut self, byte: usize) {
        let idx = clamp_char_boundary(&self.value, byte);
        let start = self.value[..idx].rfind('\n').map_or(0, |i| i + 1);
        let end = self.value[idx..]
            .find('\n')
            .map_or(self.value.len(), |i| idx + i);
        self.anchor = Some(start);
        self.cursor = end;
        self.caret_visible = true;
    }

    /// Place cursor at `byte` (clamped to a valid char boundary), optionally
    /// extending the selection from the current anchor/cursor.
    pub fn set_cursor(&mut self, byte: usize, extend: bool) {
        let next = clamp_char_boundary(&self.value, byte);
        if extend {
            if self.anchor.is_none() {
                self.anchor = Some(self.cursor);
            }
        } else {
            self.anchor = None;
        }
        self.cursor = next;
        self.caret_visible = true;
    }

    fn push_undo(&mut self) {
        if self.sensitive {
            return;
        }
        let hist = self.history.get_or_insert_with(Box::default);
        if hist
            .undo_stack
            .last()
            .is_some_and(|(v, c)| *v == self.value && *c == self.cursor)
        {
            return;
        }
        if hist.undo_stack.len() >= MAX_UNDO_HISTORY {
            hist.undo_stack.remove(0);
        }
        hist.undo_stack.push((self.value.clone(), self.cursor));
        hist.redo_stack.clear();
    }

    /// Undo the last edit. Returns `true` if state changed.
    pub fn undo(&mut self) -> bool {
        let Some(hist) = self.history.as_deref_mut() else {
            return false;
        };
        let Some((prev_val, prev_cur)) = hist.undo_stack.pop() else {
            return false;
        };
        if hist.redo_stack.len() >= MAX_UNDO_HISTORY {
            hist.redo_stack.remove(0);
        }
        hist.redo_stack.push((self.value.clone(), self.cursor));
        self.value = prev_val;
        self.cursor = clamp_char_boundary(&self.value, prev_cur);
        self.anchor = None;
        self.caret_visible = true;
        true
    }

    /// Redo the last undone edit. Returns `true` if state changed.
    pub fn redo(&mut self) -> bool {
        let Some(hist) = self.history.as_deref_mut() else {
            return false;
        };
        let Some((next_val, next_cur)) = hist.redo_stack.pop() else {
            return false;
        };
        hist.undo_stack.push((self.value.clone(), self.cursor));
        self.value = next_val;
        self.cursor = clamp_char_boundary(&self.value, next_cur);
        self.anchor = None;
        self.caret_visible = true;
        true
    }

    /// Delete the active selection if non-empty. Returns `true` if deleted.
    pub fn delete_selection(&mut self) -> bool {
        self.normalize_cursors();
        let Some(range) = self.selection_range() else {
            return false;
        };
        self.push_undo();
        self.value.drain(range.clone());
        self.cursor = range.start;
        self.anchor = None;
        self.caret_visible = true;
        true
    }

    pub fn insert_str(&mut self, s: &str) {
        self.normalize_cursors();
        let filtered: String = if self.multiline {
            s.replace("\r\n", "\n")
                .chars()
                .filter(|c| !c.is_control() || *c == '\n' || *c == '\t')
                .collect()
        } else {
            s.chars().filter(|c| !c.is_control()).collect()
        };
        if filtered.is_empty() {
            return;
        }
        self.push_undo();
        if let Some(range) = self.selection_range() {
            self.value.drain(range.clone());
            self.cursor = range.start;
            self.anchor = None;
        }
        self.value.insert_str(self.cursor, &filtered);
        self.cursor += filtered.len();
        self.caret_visible = true;
    }

    /// Paste UTF-8 text at the cursor, replacing any active selection.
    pub fn paste(&mut self, s: &str) -> bool {
        self.normalize_cursors();
        let normalized = if self.multiline {
            s.replace("\r\n", "\n")
        } else {
            s.replace("\r\n", " ").replace(['\n', '\r'], " ")
        };
        let before = self.value.clone();
        self.insert_str(&normalized);
        self.value != before
    }

    pub fn backspace(&mut self) -> bool {
        self.normalize_cursors();
        if self.delete_selection() {
            return true;
        }
        if self.cursor == 0 {
            return false;
        }
        self.push_undo();
        let prev = prev_char_boundary(&self.value, self.cursor);
        self.value.drain(prev..self.cursor);
        self.cursor = prev;
        self.caret_visible = true;
        true
    }

    pub fn delete(&mut self) -> bool {
        self.normalize_cursors();
        if self.delete_selection() {
            return true;
        }
        if self.cursor >= self.value.len() {
            return false;
        }
        self.push_undo();
        let next = next_char_boundary(&self.value, self.cursor);
        self.value.drain(self.cursor..next);
        self.caret_visible = true;
        true
    }

    pub fn delete_word_backward(&mut self) -> bool {
        self.normalize_cursors();
        if self.delete_selection() {
            return true;
        }
        if self.cursor == 0 {
            return false;
        }
        self.push_undo();
        let start = word_boundary_left(&self.value, self.cursor);
        self.value.drain(start..self.cursor);
        self.cursor = start;
        self.caret_visible = true;
        true
    }

    pub fn delete_word_forward(&mut self) -> bool {
        self.normalize_cursors();
        if self.delete_selection() {
            return true;
        }
        if self.cursor >= self.value.len() {
            return false;
        }
        self.push_undo();
        let end = word_boundary_right(&self.value, self.cursor);
        self.value.drain(self.cursor..end);
        self.caret_visible = true;
        true
    }

    pub fn move_left(&mut self) {
        self.move_left_ext(false);
    }

    pub fn move_left_ext(&mut self, extend: bool) {
        self.normalize_cursors();
        if !extend && let Some(r) = self.selection_range() {
            self.cursor = r.start;
            self.anchor = None;
            self.caret_visible = true;
            return;
        }
        let next = prev_char_boundary(&self.value, self.cursor);
        self.set_cursor(next, extend);
    }

    pub fn move_right(&mut self) {
        self.move_right_ext(false);
    }

    pub fn move_right_ext(&mut self, extend: bool) {
        self.normalize_cursors();
        if !extend && let Some(r) = self.selection_range() {
            self.cursor = r.end;
            self.anchor = None;
            self.caret_visible = true;
            return;
        }
        let next = next_char_boundary(&self.value, self.cursor);
        self.set_cursor(next, extend);
    }

    pub fn move_word_left(&mut self, extend: bool) {
        self.normalize_cursors();
        let next = word_boundary_left(&self.value, self.cursor);
        self.set_cursor(next, extend);
    }

    pub fn move_word_right(&mut self, extend: bool) {
        self.normalize_cursors();
        let next = word_boundary_right(&self.value, self.cursor);
        self.set_cursor(next, extend);
    }

    pub fn move_home(&mut self) {
        self.move_home_ext(false);
    }

    pub fn move_home_ext(&mut self, extend: bool) {
        self.normalize_cursors();
        let next = if self.multiline {
            self.value[..self.cursor].rfind('\n').map_or(0, |i| i + 1)
        } else {
            0
        };
        self.set_cursor(next, extend);
    }

    pub fn move_end(&mut self) {
        self.move_end_ext(false);
    }

    pub fn move_end_ext(&mut self, extend: bool) {
        self.normalize_cursors();
        let next = if self.multiline {
            self.value[self.cursor..]
                .find('\n')
                .map_or(self.value.len(), |i| self.cursor + i)
        } else {
            self.value.len()
        };
        self.set_cursor(next, extend);
    }

    pub fn move_up(&mut self, extend: bool) {
        self.normalize_cursors();
        if !self.multiline {
            return;
        }
        let cur_line_start = self.value[..self.cursor].rfind('\n').map_or(0, |i| i + 1);
        if cur_line_start == 0 {
            self.set_cursor(0, extend);
            return;
        }
        let col_chars = self.value[cur_line_start..self.cursor].chars().count();
        let prev_line_end = cur_line_start - 1;
        let prev_line_start = self.value[..prev_line_end].rfind('\n').map_or(0, |i| i + 1);
        let next = nth_char_offset(&self.value[prev_line_start..prev_line_end], col_chars);
        self.set_cursor(prev_line_start + next, extend);
    }

    pub fn move_down(&mut self, extend: bool) {
        self.normalize_cursors();
        if !self.multiline {
            return;
        }
        let cur_line_start = self.value[..self.cursor].rfind('\n').map_or(0, |i| i + 1);
        let col_chars = self.value[cur_line_start..self.cursor].chars().count();
        let Some(rel_nl) = self.value[self.cursor..].find('\n') else {
            self.set_cursor(self.value.len(), extend);
            return;
        };
        let next_line_start = self.cursor + rel_nl + 1;
        let next_line_end = self.value[next_line_start..]
            .find('\n')
            .map_or(self.value.len(), |i| next_line_start + i);
        let next = nth_char_offset(&self.value[next_line_start..next_line_end], col_chars);
        self.set_cursor(next_line_start + next, extend);
    }

    pub fn clear(&mut self) {
        if self.sensitive {
            self.history = None;
        } else if !self.value.is_empty() {
            self.push_undo();
        }
        self.value.clear();
        self.cursor = 0;
        self.anchor = None;
        self.caret_visible = true;
    }

    /// Delete byte ranges adjacent to the selection as one undoable edit.
    /// Ignore stale offsets instead of rounding into unrelated characters.
    fn delete_surrounding(&mut self, before: usize, after: usize) -> Option<TextInputAction> {
        let selected = self.selection_range().unwrap_or(self.cursor..self.cursor);
        let start = selected.start.checked_sub(before)?;
        let end = selected.end.checked_add(after)?;
        if (before == 0 && after == 0)
            || !self.value.is_char_boundary(start)
            || !self.value.is_char_boundary(end)
        {
            return None;
        }
        self.push_undo();
        self.value.replace_range(selected.end..end, "");
        self.value.replace_range(start..selected.start, "");
        self.cursor -= before;
        self.anchor = self.anchor.map(|a| a - before);
        self.caret_visible = true;
        Some(TextInputAction::Changed)
    }

    /// Apply a keyboard or paste [`InputEvent`], returning what happened if handled.
    pub fn apply_key(&mut self, event: &InputEvent) -> Option<TextInputAction> {
        self.normalize_cursors();
        if let InputEvent::Paste(text) = event {
            return self.paste(text).then_some(TextInputAction::Changed);
        }
        let InputEvent::KeyDown {
            key,
            utf8,
            modifiers,
        } = event
        else {
            return None;
        };
        let ctrl = modifiers.ctrl;
        let shift = modifiers.shift;
        if ctrl {
            match key {
                Key::Char('a' | 'A') => {
                    self.select_all();
                    return Some(TextInputAction::Changed);
                }
                Key::Char('c' | 'C') => {
                    if self.sensitive {
                        return None;
                    }
                    if let Some(sel) = self.selected_text() {
                        return Some(TextInputAction::Copy(sel.to_owned()));
                    }
                    return None;
                }
                Key::Char('x' | 'X') => {
                    if self.sensitive {
                        return None;
                    }
                    if let Some(sel) = self.selected_text().map(str::to_owned) {
                        self.delete_selection();
                        return Some(TextInputAction::Cut(sel));
                    }
                    return None;
                }
                Key::Char('v' | 'V') => return Some(TextInputAction::RequestPaste),
                Key::Char('z' | 'Z') => {
                    let changed = if shift { self.redo() } else { self.undo() };
                    return changed.then_some(TextInputAction::Changed);
                }
                Key::Char('y' | 'Y') => {
                    return self.redo().then_some(TextInputAction::Changed);
                }
                Key::Left => {
                    self.move_word_left(shift);
                    return Some(TextInputAction::Changed);
                }
                Key::Right => {
                    self.move_word_right(shift);
                    return Some(TextInputAction::Changed);
                }
                Key::BackSpace => {
                    return self
                        .delete_word_backward()
                        .then_some(TextInputAction::Changed);
                }
                Key::Delete => {
                    return self
                        .delete_word_forward()
                        .then_some(TextInputAction::Changed);
                }
                _ => return None,
            }
        }
        match key {
            Key::Escape => Some(TextInputAction::Escape),
            Key::Enter => {
                if self.multiline {
                    self.insert_str("\n");
                    Some(TextInputAction::Changed)
                } else {
                    Some(TextInputAction::Submit)
                }
            }
            Key::DeleteSurrounding { before, after } => {
                self.delete_surrounding(*before as usize, *after as usize)
            }
            Key::BackSpace => self.backspace().then_some(TextInputAction::Changed),
            Key::Delete => self.delete().then_some(TextInputAction::Changed),
            Key::Left => {
                self.move_left_ext(shift);
                Some(TextInputAction::Changed)
            }
            Key::Right => {
                self.move_right_ext(shift);
                Some(TextInputAction::Changed)
            }
            Key::Up if self.multiline => {
                self.move_up(shift);
                Some(TextInputAction::Changed)
            }
            Key::Down if self.multiline => {
                self.move_down(shift);
                Some(TextInputAction::Changed)
            }
            Key::Home => {
                self.move_home_ext(shift);
                Some(TextInputAction::Changed)
            }
            Key::End => {
                self.move_end_ext(shift);
                Some(TextInputAction::Changed)
            }
            _ => {
                if let Some(text) = utf8
                    && !text.is_empty()
                {
                    let before = self.value.clone();
                    self.insert_str(text);
                    if self.value != before {
                        return Some(TextInputAction::Changed);
                    }
                }
                None
            }
        }
    }
}

/// Widget-local selection state for [`super::selectable_text`].
#[derive(Debug, Clone, Default)]
pub struct SelectableTextState {
    pub anchor: usize,
    pub cursor: usize,
}

impl SelectableTextState {
    pub fn range(&self) -> Option<std::ops::Range<usize>> {
        if self.anchor == self.cursor {
            None
        } else {
            Some(self.anchor.min(self.cursor)..self.anchor.max(self.cursor))
        }
    }
}

fn clamp_char_boundary(s: &str, mut idx: usize) -> usize {
    idx = idx.min(s.len());
    while idx > 0 && !s.is_char_boundary(idx) {
        idx -= 1;
    }
    idx
}

fn is_word_char(c: char) -> bool {
    c.is_alphanumeric() || c == '_'
}

pub(super) fn word_boundary_left(s: &str, idx: usize) -> usize {
    let idx = clamp_char_boundary(s, idx);
    let prefix = &s[..idx];
    let mut iter = prefix.char_indices().rev().peekable();
    while let Some(&(_, c)) = iter.peek() {
        if !is_word_char(c) {
            iter.next();
        } else {
            break;
        }
    }
    let mut start = idx;
    for (i, c) in iter {
        if is_word_char(c) {
            start = i;
        } else {
            break;
        }
    }
    start
}

pub(super) fn word_boundary_right(s: &str, idx: usize) -> usize {
    let idx = clamp_char_boundary(s, idx);
    let suffix = &s[idx..];
    let mut iter = suffix.char_indices().peekable();
    while let Some(&(_, c)) = iter.peek() {
        if !is_word_char(c) {
            iter.next();
        } else {
            break;
        }
    }
    let mut end = idx;
    for (i, c) in iter {
        if is_word_char(c) {
            end = idx + i + c.len_utf8();
        } else {
            break;
        }
    }
    end
}

fn nth_char_offset(s: &str, n: usize) -> usize {
    s.char_indices().nth(n).map_or(s.len(), |(i, _)| i)
}

fn prev_char_boundary(s: &str, mut idx: usize) -> usize {
    idx = idx.min(s.len());
    if idx == 0 {
        return 0;
    }
    idx -= 1;
    while idx > 0 && !s.is_char_boundary(idx) {
        idx -= 1;
    }
    idx
}

fn next_char_boundary(s: &str, mut idx: usize) -> usize {
    if idx >= s.len() {
        return s.len();
    }
    idx += 1;
    while idx < s.len() && !s.is_char_boundary(idx) {
        idx += 1;
    }
    idx
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn text_input_editing_and_cursor_movement() {
        let mut ti = TextInputState::new("hel");
        assert_eq!(ti.cursor, 3);
        ti.insert_str("lo");
        assert_eq!(ti.value, "hello");
        ti.move_left();
        ti.move_left();
        ti.insert_str("X");
        assert_eq!(ti.value, "helXlo");
        assert!(ti.backspace());
        assert_eq!(ti.value, "hello");
        ti.move_home();
        assert!(ti.delete());
        assert_eq!(ti.value, "ello");
        ti.move_end();
        ti.insert_str("!");
        assert_eq!(ti.value, "ello!");
    }

    #[test]
    fn ime_deletes_bytes_around_a_selection_without_splitting_characters() {
        let mut input = TextInputState::new("a界Xéz");
        input.set_cursor(4, false);
        input.set_cursor(5, true);
        let delete = |before| InputEvent::KeyDown {
            key: Key::DeleteSurrounding { before, after: 2 },
            utf8: None,
            modifiers: Default::default(),
        };
        assert_eq!(input.apply_key(&delete(1)), None);
        assert_eq!(input.apply_key(&delete(3)), Some(TextInputAction::Changed));
        assert_eq!(input.value, "aXz");
        assert_eq!(input.selected_text(), Some("X"));
        assert!(input.undo());
        assert_eq!(input.value, "a界Xéz");
    }

    #[test]
    fn text_input_handles_utf8_boundaries() {
        let mut ti = TextInputState::new("café");
        ti.move_left();
        assert!(ti.value.is_char_boundary(ti.cursor));
        ti.insert_str("e");
        assert_eq!(ti.value, "cafeé");
        assert!(ti.backspace());
        assert_eq!(ti.value, "café");
    }

    #[test]
    fn text_input_selection_word_ops_undo_redo_and_multiline() {
        let mut ti = TextInputState::new("hello world");
        ti.move_word_left(true);
        assert_eq!(ti.selected_text(), Some("world"));

        // Ctrl+C returns Copy, Ctrl+X returns Cut and removes selection.
        let copy = ti.apply_key(&InputEvent::KeyDown {
            key: Key::Char('c'),
            utf8: None,
            modifiers: triton_engine::Modifiers {
                ctrl: true,
                ..Default::default()
            },
        });
        assert_eq!(copy, Some(TextInputAction::Copy("world".into())));

        let cut = ti.apply_key(&InputEvent::KeyDown {
            key: Key::Char('x'),
            utf8: None,
            modifiers: triton_engine::Modifiers {
                ctrl: true,
                ..Default::default()
            },
        });
        assert_eq!(cut, Some(TextInputAction::Cut("world".into())));
        assert_eq!(ti.value, "hello ");

        // Paste replaces or inserts.
        assert_eq!(
            ti.apply_key(&InputEvent::Paste("triton".into())),
            Some(TextInputAction::Changed)
        );
        assert_eq!(ti.value, "hello triton");

        // Undo & Redo.
        assert!(ti.undo());
        assert_eq!(ti.value, "hello ");
        assert!(ti.undo());
        assert_eq!(ti.value, "hello world");
        assert!(ti.redo());
        assert_eq!(ti.value, "hello ");

        // Multiline navigation.
        let mut ml = TextInputState::new_multiline("first\nsecond");
        ml.move_up(false);
        assert_eq!(ml.cursor, 5);
        ml.move_down(false);
        assert_eq!(ml.cursor, 11);
    }

    #[test]
    fn sensitive_input_disables_undo_history_and_clipboard_extraction() {
        let mut pw = TextInputState::new_sensitive();
        pw.insert_str("s3cr3t");
        pw.select_all();
        // Ctrl+C and Ctrl+X must be blocked on sensitive inputs.
        let ctrl = triton_engine::Modifiers {
            ctrl: true,
            ..Default::default()
        };
        assert_eq!(
            pw.apply_key(&InputEvent::KeyDown {
                key: Key::Char('c'),
                utf8: None,
                modifiers: ctrl,
            }),
            None
        );
        assert_eq!(
            pw.apply_key(&InputEvent::KeyDown {
                key: Key::Char('x'),
                utf8: None,
                modifiers: ctrl,
            }),
            None
        );
        assert_eq!(pw.value, "s3cr3t");

        // Clearing must not retain plaintext for undo.
        pw.clear();
        assert_eq!(pw.value, "");
        assert!(!pw.undo());
        assert_eq!(pw.value, "");
    }

    #[test]
    fn utf8_boundary_normalization_prevents_panics_after_external_mutation() {
        let mut ti = TextInputState::new("héllo 世界");
        // Simulate external code mutating `value` while leaving `cursor`/`anchor` stale.
        ti.cursor = 2; // mid-char in 'é' (bytes 1..3)
        ti.anchor = Some(100); // past end
        ti.insert_str("!");
        assert!(ti.value.is_char_boundary(ti.cursor));
        assert!(ti.value.contains('!'));
    }
}
