//! Text entry: the [`TextInputState`] editing model, the [`text_input`] field,
//! the launcher [`search_field`] with its Wave disc, and the
//! [`password_field`] with masked dots, reveal toggle, submit disc, Caps Lock
//! warning, and a wrong-password shake.
//!
//!
//! Every field follows the same focus grammar: a `2px` `primary` ring while
//! focused (`error` when an error is present), and a subtle `outline_variant`
//! hairline at rest.

use crate::metric;
use crate::{MaterialExt, Theme};
use std::time::Duration;
use triton_design::icon::{Icon, IconStyle};
use triton_design::material::{Material, ShadowToken};
use triton_design::motion::Easing;
use triton_design::shape::{CORNER_SMOOTHING, RADII, SIZE};
use triton_design::typography::TypeStyle;
use triton_engine::Keyframes;

use triton_engine::ViewContext;
use triton_engine::anim::Animator;
use triton_engine::style::{Edges, FontSpec, Rgba, SubtreeTransform};
use triton_engine::ui::{
    ClickHandler, CursorShape, DragEvent, DragPhase, Element, InputEvent, InteractionState, Key,
    KeyHandler, NodeKey, OverlaySpec, box_, col, icon, row, text,
};

use crate::button::{ButtonSize, ButtonTone, IconButton, icon_button};
use crate::chrome::keycap;

// ── TextInputState ───────────────────────────────────────────────────────────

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
/// like typing; what it is still composing is not shown.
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
            caret_visible: true,
            history: None,
        }
    }

    /// Create a multiline [`TextInputState`] (for [`text_area`]).
    pub fn new_multiline(initial: impl Into<String>) -> Self {
        let mut s = Self::new(initial);
        s.multiline = true;
        s
    }

    /// Active selection byte range, if non-empty.
    pub fn selection_range(&self) -> Option<std::ops::Range<usize>> {
        let a = self.anchor?;
        if a == self.cursor {
            return None;
        }
        let lo = a.min(self.cursor).min(self.value.len());
        let hi = a.max(self.cursor).min(self.value.len());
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
        let next = word_boundary_left(&self.value, self.cursor);
        self.set_cursor(next, extend);
    }

    pub fn move_word_right(&mut self, extend: bool) {
        let next = word_boundary_right(&self.value, self.cursor);
        self.set_cursor(next, extend);
    }

    pub fn move_home(&mut self) {
        self.move_home_ext(false);
    }

    pub fn move_home_ext(&mut self, extend: bool) {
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
        if !self.value.is_empty() {
            self.push_undo();
        }
        self.value.clear();
        self.cursor = 0;
        self.anchor = None;
        self.caret_visible = true;
    }

    /// Apply a keyboard or paste [`InputEvent`], returning what happened if handled.
    pub fn apply_key(&mut self, event: &InputEvent) -> Option<TextInputAction> {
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
                    if let Some(sel) = self.selected_text() {
                        return Some(TextInputAction::Copy(sel.to_owned()));
                    }
                    return None;
                }
                Key::Char('x' | 'X') => {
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

fn word_boundary_left(s: &str, idx: usize) -> usize {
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

fn word_boundary_right(s: &str, idx: usize) -> usize {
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

// ── Shared field pieces ──────────────────────────────────────────────────────

/// Field body type (the `.t-field` query grammar).
fn field_font() -> FontSpec {
    FontSpec::from(TypeStyle::LABEL_M)
}

/// The field border grammar: `2px` `primary` while focused, `error` whenever
/// an error is present, otherwise a subtle `outline_variant` hairline.
fn field_border(focused: bool, has_error: bool, theme: &Theme) -> (f32, Rgba) {
    let s = &theme.scheme;
    if has_error {
        (if focused { 2.0 } else { 1.0 }, s.error)
    } else if focused {
        (2.0, s.primary)
    } else {
        (
            1.0,
            s.outline_variant.with_alpha(metric::ink::FIELD_OUTLINE),
        )
    }
}

/// The measured-caret text strip: placeholder ghost text when the value is
/// empty, otherwise the shown string, with a `2px` `primary` caret at the
/// measured cursor position while focused.
fn field_text<M>(
    state: &TextInputState,
    shown: &str,
    font: FontSpec,
    focused: bool,
    theme: &Theme,
) -> Element<M> {
    let text_color = if state.value.is_empty() {
        theme
            .scheme
            .on_surface_variant
            .with_alpha(metric::ink::PLACEHOLDER)
    } else {
        theme.scheme.on_surface
    };

    // A placeholder longer than the field ends in an ellipsis; a typed value
    // scrolls under the clip instead, so its caret stays measurable.
    let line_height = font.line_height;
    let shown_text = text(shown.to_owned(), font, text_color);
    let shown_text = if state.value.is_empty() {
        shown_text.min_w(0.0).truncate()
    } else {
        shown_text
    };
    let mut strip = box_()
        .flex_1()
        .min_w(0.0)
        .h(line_height)
        .items_center()
        .clip()
        .child(shown_text);

    if focused {
        if let Some(range) = state.selection_range() {
            strip = strip.selection(range, theme.scheme.primary.with_alpha(0.28));
        }
        if state.caret_visible {
            strip = strip.caret(
                state.cursor,
                metric::field::CARET_HEIGHT,
                theme.scheme.primary,
            );
        }
    }
    strip
}

/// Supporting line under a field (`scheme.error` for errors).
fn error_text<M>(message: &str, theme: &Theme) -> Element<M> {
    text(message.to_owned(), TypeStyle::LABEL_XS, theme.scheme.error)
}

// ── text_input ───────────────────────────────────────────────────────────────

/// Content and behavior of a [`text_input`] field.
pub struct TextInput<M> {
    /// Hit-test, focus, and key-routing key.
    pub key: NodeKey,
    /// Ghost text shown while the value is empty.
    pub placeholder: String,
    /// Optional leading glyph, tinted `primary` while focused.
    pub lead_icon: Option<Icon>,
    /// Corner radius in logical px. `RADII.full` (the default) renders the
    /// `.t-field` pill; pass a smaller concentric radius when the field
    /// sits inside a rounded panel.
    pub radius: f32,
    /// Inline error text below the field; also swaps the border to `error`.
    pub error: Option<String>,
    /// Keyboard events routed while the field is focused — feed them to
    /// [`TextInputState::apply_key`] in `update`.
    pub on_event: Option<KeyHandler<M>>,
}
impl<M> TextInput<M> {
    pub fn new(key: impl Into<NodeKey>, placeholder: impl Into<String>) -> Self {
        Self {
            key: key.into(),
            placeholder: placeholder.into(),
            ..Self::default()
        }
    }
    pub fn on_event(mut self, handler: impl Fn(&InputEvent) -> Option<M> + 'static) -> Self {
        self.on_event = Some(Box::new(handler));
        self
    }
    pub fn lead_icon(mut self, value: Icon) -> Self {
        self.lead_icon = Some(value);
        self
    }
    pub fn radius(mut self, value: f32) -> Self {
        self.radius = value;
        self
    }
    pub fn error(mut self, value: impl Into<String>) -> Self {
        self.error = Some(value.into());
        self
    }
}

impl<M> Default for TextInput<M> {
    fn default() -> Self {
        Self {
            key: crate::unkeyed(),
            placeholder: String::new(),
            lead_icon: None,
            radius: RADII.full,
            error: None,
            on_event: None,
        }
    }
}

impl<M> std::fmt::Debug for TextInput<M> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("TextInput")
            .field("key", &self.key)
            .field("placeholder", &self.placeholder)
            .field("lead_icon", &self.lead_icon)
            .field("radius", &self.radius)
            .field("error", &self.error)
            .field("on_event", &self.on_event.is_some())
            .finish()
    }
}

/// `.t-field` single-line text input: a veil pill with a `2px`
/// `primary` focus ring (`error` when [`TextInput::error`] is set), optional
/// leading icon, live measured caret, and optional inline error text below.
///
/// The field only *routes* [`InputEvent`]s through [`TextInput::on_event`];
/// the caller applies them to its [`TextInputState`] (via
/// [`TextInputState::apply_key`]) in `update`, keeping all editing state in
/// app-land.
pub fn text_input<M: 'static>(
    theme: &Theme,
    interaction: &InteractionState,
    state: &TextInputState,
    spec: TextInput<M>,
) -> Element<M> {
    crate::require_key(spec.key, "text_input");
    let focused = interaction.is_focused(spec.key);
    let (border_w, border_col) = field_border(focused, spec.error.is_some(), theme);

    // Pills take true semicircle endcaps (smoothing 0); smaller radii keep the
    // squircle smoothing that matches surrounding panels.
    let smoothing = if spec.radius >= metric::field::HEIGHT * 0.5 {
        0.0
    } else {
        CORNER_SMOOTHING
    };

    let shown = if state.value.is_empty() {
        spec.placeholder.clone()
    } else {
        state.value.clone()
    };

    let mut field = row()
        .id(spec.key)
        .semantic_role("textbox")
        .semantic_label(spec.placeholder.clone())
        .w_full()
        .h(metric::field::HEIGHT)
        .px(metric::field::PAD)
        .gap(metric::field::GAP)
        .items_center()
        .rounded(spec.radius)
        .smoothing(smoothing)
        .bg(theme.veil())
        .hover_bg(theme.veil_hi())
        .border(border_w, border_col)
        .focusable()
        .cursor(CursorShape::Text)
        .child_opt(spec.lead_icon.map(|ic| {
            icon(
                ic,
                IconStyle::Outlined,
                SIZE.icon_m,
                if focused {
                    theme.scheme.primary
                } else {
                    theme.scheme.on_surface_variant
                },
            )
        }))
        .child(field_text(state, &shown, field_font(), focused, theme));

    if let Some(on_event) = spec.on_event {
        field = field.on_key(on_event);
    }

    col()
        .w_full()
        .gap(metric::field::SUPPORT_GAP)
        .child(field)
        .child_opt(
            spec.error
                .map(|e| error_text(&e, theme).px(metric::field::PAD)),
        )
}

// ── search_field ─────────────────────────────────────────────────────────────

/// Content and behavior of a [`search_field`].
pub struct SearchField<M> {
    /// Hit-test, focus, and key-routing key.
    pub key: NodeKey,
    /// Ghost text shown while the value is empty.
    pub placeholder: String,

    /// Right-aligned [`keycap`] hint label (e.g. `"Tab"`).
    pub keycap_hint: Option<String>,
    /// Clear affordance shown only while the value is non-empty.
    pub on_clear: Option<ClickHandler<M>>,
    /// Keyboard events routed while the field is focused — feed them to
    /// [`TextInputState::apply_key`] in `update`.
    pub on_event: Option<KeyHandler<M>>,
}

impl<M> Default for SearchField<M> {
    fn default() -> Self {
        Self {
            key: crate::unkeyed(),
            placeholder: String::new(),

            keycap_hint: None,
            on_clear: None,
            on_event: None,
        }
    }
}

impl<M> std::fmt::Debug for SearchField<M> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SearchField")
            .field("key", &self.key)
            .field("placeholder", &self.placeholder)
            .field("keycap_hint", &self.keycap_hint)
            .field("on_clear", &self.on_clear.is_some())
            .field("on_event", &self.on_event.is_some())
            .finish()
    }
}

/// The launcher search pill: Wave icon disc (the
/// `.hx` grammar — 9-lobe SDF, never a circle), veil background, `primary`
/// focus ring, live caret, optional trailing clear button and [`keycap`] hint.
pub fn search_field<M: 'static>(
    theme: &Theme,
    interaction: &InteractionState,
    state: &TextInputState,
    spec: SearchField<M>,
) -> Element<M> {
    crate::require_key(spec.key, "search_field");
    let focused = interaction.is_focused(spec.key);
    let (border_w, border_col) = field_border(focused, false, theme);
    let disc_bg = theme.scheme.primary_container;
    let disc_fg = theme.scheme.on_primary_container;

    let disc = box_()
        .size(metric::search::DISC, metric::search::DISC)
        .items_center()
        .justify_center()
        .wave()
        .bg(disc_bg)
        .child(icon(
            Icon::Search,
            IconStyle::Outlined,
            SIZE.icon_m,
            disc_fg,
        ));

    let shown = if state.value.is_empty() {
        spec.placeholder.clone()
    } else {
        state.value.clone()
    };

    let mut field = row()
        .id(spec.key)
        .semantic_role("searchbox")
        .semantic_label(spec.placeholder.clone())
        .w_full()
        .h(SIZE.search_field)
        .p(Edges::new(
            0.0,
            metric::field::SEARCH_END,
            0.0,
            metric::field::INSET_DISC,
        ))
        .gap(metric::field::GAP)
        .items_center()
        .rounded(RADII.full)
        .smoothing(0.0)
        .bg(theme.veil())
        .hover_bg(theme.veil_hi())
        .border(border_w, border_col)
        .focusable()
        .cursor(CursorShape::Text)
        .child(disc)
        .child(field_text(state, &shown, field_font(), focused, theme));

    if !state.value.is_empty()
        && let Some(on_clear) = spec.on_clear
    {
        let fg = theme.scheme.on_surface_variant;
        field = field.child(crate::button::close_button(
            spec.key.child("search clear"),
            metric::search::CLEAR,
            fg,
            fg,
            on_clear,
        ));
    }
    if let Some(hint) = spec.keycap_hint {
        field = field.child(keycap(hint, theme));
    }
    if let Some(on_event) = spec.on_event {
        field = field.on_key(on_event);
    }
    field
}

// ── search_header ────────────────────────────────────────────────────────────

/// Content of a [`search_header`].
#[derive(Debug, Clone)]
pub struct SearchHeader {
    /// Focus and key-routing key.
    pub key: NodeKey,
    pub placeholder: String,
    /// Glyph in the Wave badge.
    pub glyph: Icon,
    /// A warm badge marks a mode other than searching.
    pub warm: bool,
    /// Header height; the field itself has no chrome.
    pub height: f32,
}

impl Default for SearchHeader {
    fn default() -> Self {
        Self {
            key: crate::unkeyed(),
            placeholder: String::new(),
            glyph: Icon::Search,
            warm: false,
            height: SIZE.search_field,
        }
    }
}
/// The top of a keyboard-driven picker: a Wave badge, a bare search field and
/// whatever filters it carries, right aligned.
pub fn search_header<M: 'static>(
    theme: &Theme,
    interaction: &InteractionState,
    state: &TextInputState,
    spec: SearchHeader,
    filters: impl IntoIterator<Item = Element<M>>,
) -> Element<M> {
    let s = &theme.scheme;
    crate::require_key(spec.key, "search_header");
    let (badge, on_badge) = if spec.warm {
        (s.tertiary, s.on_tertiary)
    } else {
        (s.primary, s.on_primary)
    };
    let disc = box_()
        .size(metric::search::DISC, metric::search::DISC)
        .flex_shrink(0.0)
        .items_center()
        .justify_center()
        .wave()
        .bg(badge)
        .child(icon(spec.glyph, IconStyle::Outlined, SIZE.icon_l, on_badge));

    let shown = if state.value.is_empty() {
        &spec.placeholder
    } else {
        &state.value
    };
    let field = field_text(
        state,
        shown,
        FontSpec::from(TypeStyle::TITLE_L),
        interaction.is_focused(spec.key),
        theme,
    );
    row()
        .id(spec.key)
        .focusable()
        .cursor(CursorShape::Text)
        .w_full()
        .h(spec.height)
        .flex_shrink(0.0)
        .px(metric::picker::PAD_END)
        .gap(metric::picker::GAP)
        .items_center()
        .child(disc)
        .child(field)
        .children(filters)
}

// ── password_field ───────────────────────────────────────────────────────────

/// How a [`password_field`] is drawn.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub enum PasswordStyle {
    /// A veil field that fills its row, for dialogs and forms.
    #[default]
    Field,
    /// The lock screen's free-standing Glass pill, `width` wide: no hairline
    /// at rest, a ring only once there is something to say, and the eye
    /// only once there is text.
    Pill { width: f32 },
}

/// What the last attempt said, shown by the ring and the leading glyph.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum PasswordStatus {
    #[default]
    Idle,
    /// The password was refused: `error`.
    Wrong,
    /// A finger was not recognised: `tertiary`.
    Unrecognised,
}

/// Where a [`password_field`] says Caps Lock is on.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum CapsHint {
    /// A [`caps_lock_chip`] under the field.
    #[default]
    Below,
    /// Nowhere: the caller says it itself (with [`caps_lock_chip`]).
    Hidden,
}

/// Content and behavior of a [`password_field`].
pub struct PasswordField<M> {
    /// Hit-test, focus, key-routing, and shake key.
    pub key: NodeKey,
    /// Increment once per rejected password. Zero keeps the field still.
    pub shake_trigger: u64,
    pub style: PasswordStyle,
    pub status: PasswordStatus,
    /// The answer is being checked: what was sent is dimmed, the eye goes and
    /// the submit disc becomes a turning [`crate::wavy_ring`].
    pub busy: bool,
    /// A glyph before the text (a lock, a fingerprint), toned by `status`.
    pub lead_icon: Option<Icon>,
    pub caps_lock: CapsHint,
    /// Ghost text shown while the value is empty.
    pub placeholder: String,
    /// `true` reveals the plaintext; `false` (default) draws a dot for every
    /// character, with the caret between the dots.
    pub revealed: bool,
    /// Inline error text below the field; also swaps the border to `error`.
    pub error: Option<String>,
    /// Overrides [`InteractionState::caps_lock`] for the Caps Lock chip (e.g.
    /// when the warning should be forced in tests or simulated sessions).
    pub caps_lock_override: Option<bool>,
    /// Eye icon-button emitting the reveal toggle — the caller flips
    /// [`PasswordField::revealed`] in `update`.
    pub on_toggle_reveal: Option<ClickHandler<M>>,
    /// `arrow_forward` submit disc: enabled only while the password is
    /// non-empty (disabled paints M3 disabled alphas and emits nothing).
    pub on_submit: Option<ClickHandler<M>>,
    /// Keyboard events routed while the field is focused — feed them to
    /// [`TextInputState::apply_key`] in `update`.
    pub on_event: Option<KeyHandler<M>>,
}

impl<M> Default for PasswordField<M> {
    fn default() -> Self {
        Self {
            key: crate::unkeyed(),
            shake_trigger: 0,
            style: PasswordStyle::Field,
            status: PasswordStatus::Idle,
            busy: false,
            lead_icon: None,
            caps_lock: CapsHint::Below,
            placeholder: String::new(),
            revealed: false,
            error: None,
            caps_lock_override: None,
            on_toggle_reveal: None,
            on_submit: None,
            on_event: None,
        }
    }
}

impl<M> std::fmt::Debug for PasswordField<M> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("PasswordField")
            .field("key", &self.key)
            .field("style", &self.style)
            .field("status", &self.status)
            .field("shake_trigger", &self.shake_trigger)
            .field("busy", &self.busy)
            .field("lead_icon", &self.lead_icon)
            .field("caps_lock", &self.caps_lock)
            .field("placeholder", &self.placeholder)
            .field("revealed", &self.revealed)
            .field("error", &self.error)
            .field("caps_lock_override", &self.caps_lock_override)
            .field("on_toggle_reveal", &self.on_toggle_reveal.is_some())
            .field("on_submit", &self.on_submit.is_some())
            .field("on_event", &self.on_event.is_some())
            .finish()
    }
}

fn password_shake(anim: &mut Animator, key: NodeKey, failures: u64) -> f32 {
    if failures == 0 {
        return 0.0;
    }
    let a = metric::shake::AMPLITUDE;
    let ms = metric::shake::MS as u64;
    let frames = Keyframes::new(Duration::from_millis(ms), 0.0_f32)
        .at(0.2, -a, Easing::OUT_STRONG)
        .at(0.45, a, Easing::OUT_STRONG)
        .at(0.7, -a * 0.5, Easing::OUT_STRONG)
        .at(1.0, 0.0, Easing::OUT_STRONG);
    anim.keyframes_with_trigger(key.child("shake"), &frames, failures)
}

/// A masked password: one round dot per character, with the caret between
/// the dots at the cursor while focused. Nothing of the text's shape shows.
fn masked_dots<M>(state: &TextInputState, focused: bool, theme: &Theme) -> Element<M> {
    let ink = theme.scheme.on_surface;
    let dot = || {
        box_()
            .size(metric::field::DOT, metric::field::DOT)
            .flex_shrink(0.0)
            .rounded(metric::field::DOT / 2.0)
            .smoothing(0.0)
            .bg(ink)
    };
    let cursor = state.cursor.min(state.value.len());
    let before = state
        .value
        .get(..cursor)
        .map_or(0, |head| head.chars().count());
    let after = state.value.chars().count() - before;
    let caret = (focused && state.caret_visible).then(|| {
        box_()
            .size(metric::field::CARET, metric::field::CARET_HEIGHT)
            .flex_shrink(0.0)
            .bg(theme.scheme.primary)
    });
    box_()
        .flex_1()
        .h(metric::field::CARET_HEIGHT)
        .items_center()
        .clip()
        .child(
            row()
                .gap(metric::field::DOT_GAP)
                .items_center()
                .children((0..before).map(|_| dot()))
                .child_opt(caret)
                .children((0..after).map(|_| dot())),
        )
}

/// Trailing controls for [`password_field`]: the eye reveal toggle (depicts
/// the action — `visibility` while masked, `visibility_off` once revealed)
/// and the `arrow_forward` submit disc, disabled at M3 alphas while the
/// password is empty.
fn password_trailing<M: 'static>(
    spec: &mut PasswordField<M>,
    masked: bool,
    empty: bool,
    theme: &Theme,
    interaction: &InteractionState,
    anim: &mut Animator,
) -> (Option<Element<M>>, Option<Element<M>>) {
    let key = spec.key;
    let eye = spec.on_toggle_reveal.take().map(|on_click| {
        icon_button(
            theme,
            triton_engine::WidgetContext { interaction, anim },
            IconButton {
                key: key.child("eye"),
                icon: if masked {
                    Icon::Visibility
                } else {
                    Icon::VisibilityOff
                },
                tone: ButtonTone::Text,
                size: ButtonSize::M,
                on_click: Some(on_click),
                ..Default::default()
            },
        )
    });
    let submit = spec.on_submit.take().map(|on_click| {
        icon_button(
            theme,
            triton_engine::WidgetContext { interaction, anim },
            IconButton {
                key: key.child("submit"),
                icon: Icon::ArrowForward,
                tone: ButtonTone::Filled,
                size: ButtonSize::M,
                disabled: empty,
                on_click: Some(on_click),
                ..Default::default()
            },
        )
    });
    (eye, submit)
}

/// The warm "Caps Lock" status chip a [`password_field`] shows under itself,
/// for callers that say it elsewhere.
pub fn caps_lock_chip<M: 'static>(key: impl Into<NodeKey>, theme: &Theme) -> Element<M> {
    crate::tag(
        "Caps Lock",
        Some(Icon::KeyboardCapslock),
        crate::PillStatus::Attention,
        crate::TagSize::M,
        theme,
    )
    .id(key.into())
}

/// A password field: `•`-masked text with a live caret, an optional leading
/// glyph, the eye reveal toggle and the `arrow_forward` submit disc (a
/// turning ring while `busy`), a Caps Lock [`caps_lock_chip`], optional inline
/// error text, and the wrong-password shake driven through `anim` (see
/// [`PasswordField::shake_trigger`]). [`PasswordStyle::Field`] is a veil field with
/// the focus ring grammar; [`PasswordStyle::Pill`] is the lock screen's Glass
/// pill, ringed only by what there is to say.
pub fn password_field<M: 'static>(
    theme: &Theme,
    ctx: triton_engine::WidgetContext<'_>,
    state: &TextInputState,
    mut spec: PasswordField<M>,
) -> Element<M> {
    let triton_engine::WidgetContext { interaction, anim } = ctx;
    crate::require_key(spec.key, "password_field");
    let s = &theme.scheme;
    let focused = interaction.is_focused(spec.key);
    let empty = state.value.is_empty();
    let pill = match spec.style {
        PasswordStyle::Pill { width } => Some(width),
        PasswordStyle::Field => None,
    };
    let status = if spec.error.is_some() && spec.status == PasswordStatus::Idle {
        PasswordStatus::Wrong
    } else {
        spec.status
    };

    let masked = !spec.revealed;

    let shake = password_shake(anim, spec.key, spec.shake_trigger);
    // The eye stands for what is typed; a pill has none until there is text.
    if spec.busy || (pill.is_some() && empty) {
        spec.on_toggle_reveal = None;
    }
    if spec.busy {
        spec.on_submit = None;
    }
    let (eye, submit) = password_trailing(&mut spec, masked, empty, theme, interaction, anim);
    let submit = if spec.busy {
        Some(
            box_()
                .size(SIZE.control_m, SIZE.control_m)
                .items_center()
                .justify_center()
                .child(crate::progress::turning_ring(
                    metric::field::BUSY_RING,
                    theme,
                    anim,
                )),
        )
    } else {
        submit
    };

    let lead = spec.lead_icon.map(|glyph| {
        let (style, tone) = match status {
            PasswordStatus::Unrecognised => (IconStyle::Filled, s.tertiary),
            PasswordStatus::Wrong if !spec.busy => (IconStyle::Outlined, s.error),
            _ if !empty && !spec.busy => (IconStyle::Outlined, s.primary),
            _ => (IconStyle::Outlined, s.on_surface_variant),
        };
        icon(glyph, style, SIZE.icon_l, tone)
    });

    let caret = focused && !spec.busy;
    let mut text_strip = if empty {
        field_text(state, &spec.placeholder, field_font(), caret, theme)
    } else if masked {
        masked_dots(state, caret, theme)
    } else {
        field_text(state, &state.value, field_font(), caret, theme)
    };
    if spec.busy {
        text_strip = text_strip.opacity(metric::field::BUSY_TEXT);
    }

    let mut field = row()
        .id(spec.key)
        .semantic_role("textbox")
        .semantic_label(spec.placeholder.clone())
        .h(SIZE.control_xl)
        .p(Edges::new(
            0.0,
            metric::field::INSET_DISC,
            0.0,
            metric::field::INSET,
        ))
        .gap(metric::field::GAP)
        .items_center()
        .rounded(RADII.full)
        .smoothing(0.0);
    field = match pill {
        Some(width) => {
            // A child, because the glass keeps its own highlight where a
            // border goes.
            let ring = match status {
                PasswordStatus::Unrecognised => Some(s.tertiary),
                _ if spec.busy => None,
                PasswordStatus::Wrong => Some(s.error),
                PasswordStatus::Idle => (!empty).then_some(s.primary),
            };
            field
                .w(width)
                .material(Material::Glass, theme)
                .shadow(ShadowToken::FLOATING)
                .child_opt(ring.map(|tone| {
                    box_()
                        .overlay()
                        .rounded(RADII.full)
                        .smoothing(0.0)
                        .border(metric::field::RING, tone)
                }))
        }
        None => {
            let (border_w, border_col) =
                field_border(focused, status != PasswordStatus::Idle, theme);
            let border_col = if status == PasswordStatus::Unrecognised {
                s.tertiary
            } else {
                border_col
            };
            field
                .w_full()
                .bg(theme.veil())
                .hover_bg(theme.veil_hi())
                .border(border_w, border_col)
        }
    };
    let mut field = field
        .transform(SubtreeTransform {
            translate_x: shake,
            ..SubtreeTransform::IDENTITY
        })
        .focusable()
        .cursor(CursorShape::Text)
        .child_opt(lead)
        .child(text_strip)
        .child_opt(eye)
        .child_opt(submit);

    if let Some(on_event) = spec.on_event {
        field = field.on_key(on_event);
    }

    // Under-field row: Caps Lock chip (warm status) and/or inline error text.
    let caps_on = spec.caps_lock == CapsHint::Below
        && spec
            .caps_lock_override
            .unwrap_or_else(|| interaction.caps_lock());
    let chip_el = caps_on.then(|| caps_lock_chip(spec.key.child("caps"), theme));
    let error_el = spec.error.map(|e| error_text(&e, theme));

    if chip_el.is_none() && error_el.is_none() && pill.is_some() {
        return field;
    }
    let mut root = col().gap(metric::field::SUPPORT_GAP).child(field);
    if pill.is_none() {
        root = root.w_full();
    }
    if chip_el.is_some() || error_el.is_some() {
        root = root.child(
            row()
                .px(metric::field::INSET)
                .gap(metric::field::GAP)
                .items_center()
                .child_opt(chip_el)
                .child_opt(error_el),
        );
    }
    root
}

// ── text_area (multiline editor) ─────────────────────────────────────────────

/// Internal UI state stored in [`triton_engine::WidgetStateStore`] for
/// [`text_area`] (including right-click context menu state).
#[derive(Debug, Clone, Default)]
struct TextAreaUiState {
    menu_pos: Option<(f32, f32)>,
}

/// Configuration for a multiline [`text_area`] editor.
pub struct TextArea<M> {
    pub key: NodeKey,
    pub placeholder: String,
    pub min_height: f32,
    pub max_height: Option<f32>,
    pub on_change: Option<Box<dyn Fn(String) -> M>>,
}

impl<M> TextArea<M> {
    pub fn new(key: impl Into<NodeKey>, placeholder: impl Into<String>) -> Self {
        Self {
            key: key.into(),
            placeholder: placeholder.into(),
            min_height: 96.0,
            max_height: None,
            on_change: None,
        }
    }

    #[must_use]
    pub fn min_height(mut self, h: f32) -> Self {
        self.min_height = h;
        self
    }

    #[must_use]
    pub fn max_height(mut self, h: f32) -> Self {
        self.max_height = Some(h);
        self
    }

    #[must_use]
    pub fn on_change(mut self, f: impl Fn(String) -> M + 'static) -> Self {
        self.on_change = Some(Box::new(f));
        self
    }
}

/// Self-contained multiline text editor backed by [`triton_engine::WidgetStateStore`],
/// supporting full selection, word jumps, undo/redo, clipboard copy/cut/paste,
/// and a right-click context menu via the engine's overlay portal.
pub fn text_area<M: 'static>(
    ctx: &mut ViewContext<'_>,
    theme: &Theme,
    initial: &str,
    spec: TextArea<M>,
) -> Element<M> {
    let key = spec.key;
    let menu_key = key.child("context-menu");
    let focused = ctx.interaction.is_focused(key);
    let state = ctx
        .state_or(key, || TextInputState::new_multiline(initial))
        .clone();
    let menu_pos = ctx.state::<TextAreaUiState>(menu_key).menu_pos;

    let font = field_font();
    let (bw, bc) = field_border(focused, false, theme);
    let shown = if state.value.is_empty() {
        spec.placeholder.clone()
    } else {
        state.value.clone()
    };
    let text_color = if state.value.is_empty() {
        theme
            .scheme
            .on_surface_variant
            .with_alpha(metric::ink::PLACEHOLDER)
    } else {
        theme.scheme.on_surface
    };

    let mut content = box_()
        .w_full()
        .min_h(spec.min_height - 20.0)
        .child(text(shown, font, text_color).wrap());
    if focused {
        if let Some(range) = state.selection_range() {
            content = content.selection(range, theme.scheme.primary.with_alpha(0.28));
        }
        if state.caret_visible {
            content = content.caret(
                state.cursor,
                metric::field::CARET_HEIGHT,
                theme.scheme.primary,
            );
        }
    }

    let mut el = col()
        .id(key)
        .w_full()
        .min_h(spec.min_height)
        .p(Edges::xy(12.0, 10.0))
        .rounded(RADII.md)
        .bg(theme.scheme.surface_container_low)
        .border(bw, bc)
        .scroll_y()
        .focusable()
        .cursor(CursorShape::Text)
        .semantic_role("textbox")
        .on_key_local(move |ev, cx| {
            let mut action = None;
            cx.state.update::<TextInputState, _>(key, |st| {
                st.multiline = true;
                action = st.apply_key(ev);
            });
            match action {
                Some(TextInputAction::Copy(s)) => {
                    cx.copy_clipboard(s);
                    true
                }
                Some(TextInputAction::Cut(s)) => {
                    cx.copy_clipboard(s);
                    cx.mark_dirty();
                    true
                }
                Some(TextInputAction::RequestPaste) => {
                    cx.request_paste();
                    true
                }
                Some(TextInputAction::Changed) => {
                    cx.mark_dirty();
                    true
                }
                _ => false,
            }
        })
        .child(content);

    if let Some(max_h) = spec.max_height {
        el = el.max_h(max_h);
    }

    // Optional domain on_change emitter when state changed via key/paste.
    if let Some(on_change) = spec.on_change {
        let prev_val = state.value.clone();
        el = el.on_key(move |ev| {
            let mut copy = TextInputState::new_multiline(&prev_val);
            copy.cursor = state.cursor;
            copy.anchor = state.anchor;
            if matches!(
                copy.apply_key(ev),
                Some(TextInputAction::Changed | TextInputAction::Cut(_))
            ) && copy.value != prev_val
            {
                Some(on_change(copy.value))
            } else {
                None
            }
        });
    }

    // Right-click opens Cut / Copy / Paste / Select All context menu via overlay portal.
    if let Some(pos) = menu_pos {
        let menu_item =
            |label: &'static str, action: Box<dyn Fn(&mut triton_engine::LocalEventCtx<'_>)>| {
                row()
                    .id(menu_key.child(label))
                    .w(140.0)
                    .h(32.0)
                    .px(10.0)
                    .items_center()
                    .rounded(RADII.sm)
                    .hover_bg(theme.scheme.on_surface.with_alpha(0.08))
                    .cursor(CursorShape::Pointer)
                    .on_click_local(move |cx| {
                        action(cx);
                        cx.state.set(menu_key, TextAreaUiState { menu_pos: None });
                        cx.mark_dirty();
                    })
                    .child(text(label, TypeStyle::LABEL_M, theme.scheme.on_surface))
            };
        let menu = col()
            .p(6.0)
            .gap(2.0)
            .rounded(RADII.md)
            .material(Material::Glass, theme)
            .child(menu_item(
                "Cut",
                Box::new(move |cx| {
                    let cut = cx.state.update::<TextInputState, _>(key, |st| {
                        let s = st.selected_text().map(str::to_owned);
                        if s.is_some() {
                            st.delete_selection();
                        }
                        s
                    });
                    if let Some(s) = cut {
                        cx.copy_clipboard(s);
                    }
                }),
            ))
            .child(menu_item(
                "Copy",
                Box::new(move |cx| {
                    let copied = cx
                        .state
                        .peek::<TextInputState>(key)
                        .and_then(|st| st.selected_text().map(str::to_owned));
                    if let Some(s) = copied {
                        cx.copy_clipboard(s);
                    }
                }),
            ))
            .child(menu_item("Paste", Box::new(|cx| cx.request_paste())))
            .child(menu_item(
                "Select All",
                Box::new(move |cx| {
                    cx.state
                        .update::<TextInputState, _>(key, TextInputState::select_all);
                }),
            ));
        el = el.portal(
            OverlaySpec::context_menu(pos, menu).on_dismiss_local(move |cx| {
                cx.state.set(menu_key, TextAreaUiState { menu_pos: None });
            }),
        );
    }

    el
}

// ── selectable_text (read-only selectable label) ─────────────────────────────

/// Widget-local selection state for [`selectable_text`].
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

/// Read-only selectable label supporting `CursorShape::Text`, drag-select,
/// `Ctrl+A`, and `Ctrl+C` clipboard copy without app-level state or messages.
pub fn selectable_text<M: 'static>(
    ctx: &mut ViewContext<'_>,
    theme: &Theme,
    key: impl Into<NodeKey>,
    content: impl Into<String>,
    font: impl Into<FontSpec>,
    color: Rgba,
) -> Element<M> {
    let key = key.into();
    let content = content.into();
    let font = font.into();
    let focused = ctx.interaction.is_focused(key);
    let sel = ctx.state::<SelectableTextState>(key).clone();
    let len = content.len();

    let mut el = box_()
        .id(key)
        .focusable()
        .cursor(CursorShape::Text)
        .child(text(content.clone(), font, color));

    if focused && let Some(range) = sel.range() {
        el = el.selection(range, theme.scheme.primary.with_alpha(0.28));
    }

    let copy_text = content.clone();
    el = el
        .on_key_local(move |ev, cx| {
            let InputEvent::KeyDown {
                key: k, modifiers, ..
            } = ev
            else {
                return false;
            };
            if modifiers.ctrl && matches!(k, Key::Char('a' | 'A')) {
                cx.state.set(
                    key,
                    SelectableTextState {
                        anchor: 0,
                        cursor: len,
                    },
                );
                cx.mark_dirty();
                return true;
            }
            if modifiers.ctrl
                && matches!(k, Key::Char('c' | 'C'))
                && let Some(st) = cx.state.peek::<SelectableTextState>(key)
                && let Some(r) = st.range()
                && let Some(slice) = copy_text.get(r)
            {
                cx.copy_clipboard(slice);
                return true;
            }
            false
        })
        .on_drag_local(move |ev: DragEvent, cx| {
            let frac = |px: f32| -> usize {
                if ev.rect.w <= 1.0 || content.is_empty() {
                    return 0;
                }
                let t = ((px - ev.rect.x) / ev.rect.w).clamp(0.0, 1.0);
                let raw = (t * content.len() as f32).round() as usize;
                clamp_char_boundary(&content, raw)
            };
            match ev.phase {
                DragPhase::Start => {
                    let pos = frac(ev.pos.0);
                    cx.state.set(
                        key,
                        SelectableTextState {
                            anchor: pos,
                            cursor: pos,
                        },
                    );
                    cx.set_focus(Some(key));
                }
                DragPhase::Move | DragPhase::End => {
                    let pos = frac(ev.pos.0);
                    cx.state.update::<SelectableTextState, _>(key, |st| {
                        st.cursor = pos;
                    });
                    cx.mark_dirty();
                }
                DragPhase::Cancel => {}
            }
        });

    el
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
}
