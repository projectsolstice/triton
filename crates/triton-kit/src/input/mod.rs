//! Text entry: the [`TextInputState`] editing model, the [`text_input`] field,
//! the launcher [`search_field`] with its Wave disc, and the
//! [`password_field`] with masked dots, reveal toggle, submit disc, Caps Lock
//! warning, and a wrong-password shake.
//!
//! Every field follows the same focus grammar: a `2px` `primary` ring while
//! focused (`error` when an error is present), and a subtle `outline_variant`
//! hairline at rest.

mod password;
mod search;
mod state;

pub use password::{
    CapsHint, PasswordField, PasswordStatus, PasswordStyle, caps_lock_chip, password_field,
};
pub use search::{SearchField, SearchHeader, search_field, search_header};
pub use state::{SelectableTextState, TextInputAction, TextInputState};

use crate::{Theme, metric};
use std::sync::Arc;
use triton_design::icon::{Icon, IconStyle};
use triton_design::shape::{CORNER_SMOOTHING, RADII, SIZE};
use triton_design::typography::TypeStyle;
use triton_engine::ViewContext;
use triton_engine::style::{Edges, FontSpec, Rgba};
use triton_engine::ui::{
    ClickActionHandler, CursorShape, DragEvent, DragPhase, Element, InputEvent, InteractionState,
    Key, KeyHandler, NodeKey, OverlaySpec, PointerButton, PointerDownLocal, box_, col, icon, row,
    text,
};

// ── Shared field pieces ──────────────────────────────────────────────────────

/// Field body type (the `.t-field` query grammar).
pub(super) fn field_font() -> FontSpec {
    FontSpec::from(TypeStyle::LABEL_M)
}

/// The field border grammar: `2px` `primary` while focused, `error` whenever
/// an error is present, otherwise a subtle `outline_variant` hairline.
pub(super) fn field_border(focused: bool, has_error: bool, theme: &Theme) -> (f32, Rgba) {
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

/// Prepare a display-only value. Composition never changes the edit history
/// or emits an on-change notification before the input method commits.
fn composing<'a>(
    state: &'a TextInputState,
    interaction: &InteractionState,
    key: NodeKey,
) -> std::borrow::Cow<'a, TextInputState> {
    let Some((target, text)) = &interaction.preedit else {
        return std::borrow::Cow::Borrowed(state);
    };
    if *target != key || !interaction.is_focused(key) || state.sensitive {
        return std::borrow::Cow::Borrowed(state);
    }
    let mut display = TextInputState::new(state.value.clone());
    display.cursor = state.cursor;
    display.anchor = state.anchor;
    display.normalize_cursors();
    let range = display
        .selection_range()
        .unwrap_or(display.cursor..display.cursor);
    display.cursor = range.start + text.len();
    display.anchor = Some(range.start);
    display.value.replace_range(range, text);
    std::borrow::Cow::Owned(display)
}

/// The measured-caret text strip: placeholder ghost text when the value is
/// empty, otherwise the shown string, with a `2px` `primary` caret at the
/// measured cursor position while focused.
pub(super) fn field_text<M>(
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
pub(super) fn error_text<M>(message: &str, theme: &Theme) -> Element<M> {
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
    let state = &*composing(state, interaction, spec.key);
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
    pub on_change: Option<Arc<dyn Fn(String) -> M>>,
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
        self.min_height = h.max(40.0);
        self
    }

    #[must_use]
    pub fn max_height(mut self, h: f32) -> Self {
        self.max_height = Some(h);
        self
    }

    #[must_use]
    pub fn on_change(mut self, f: impl Fn(String) -> M + 'static) -> Self {
        self.on_change = Some(Arc::new(f));
        self
    }
}

/// Context menu panel for [`text_area`] using the same Glass concentric pill
/// geometry and tokens as [`crate::overlay::menu`], while binding
/// [`ClickActionHandler`] directly so actions can update widget-local state
/// and clipboard without round-tripping app messages.
fn text_area_context_menu<M: 'static>(
    key: NodeKey,
    theme: &Theme,
    on_change: Option<Arc<dyn Fn(String) -> M>>,
) -> Element<M> {
    use crate::overlay::{Menu, MenuEntry, MenuItem, menu};

    let menu_key = key.child("context-menu");
    let item = |label: &'static str,
                shortcut: &'static str,
                icon: Option<Icon>,
                action: ClickActionHandler<M>| {
        MenuEntry::Item(MenuItem {
            key: menu_key.child(label),
            icon,
            label: label.to_owned(),
            shortcut: Some(shortcut.to_owned()),
            on_click_action: Some(std::rc::Rc::new(move |cx| {
                let msg = action(cx);
                cx.state.set(key, TextAreaUiState { menu_pos: None });
                cx.set_focus(Some(key));
                cx.mark_dirty();
                msg
            })),
            ..MenuItem::default()
        })
    };

    menu(
        theme,
        Menu {
            key: menu_key,
            width: metric::menu::WIDTH,
            entries: vec![
                item(
                    "Cut",
                    "Ctrl+X",
                    None,
                    Box::new(move |cx| {
                        let (cut, new_val) = cx.state.update::<TextInputState, _>(key, |st| {
                            let s = st.selected_text().map(str::to_owned);
                            if s.is_some() {
                                st.delete_selection();
                                (s, Some(st.value.clone()))
                            } else {
                                (None, None)
                            }
                        });
                        if let Some(s) = cut {
                            cx.copy_clipboard(s);
                        }
                        new_val.and_then(|v| on_change.as_ref().map(|f| f(v)))
                    }),
                ),
                item(
                    "Copy",
                    "Ctrl+C",
                    Some(Icon::ContentCopy),
                    Box::new(move |cx| {
                        let copied = cx
                            .state
                            .peek::<TextInputState>(key)
                            .and_then(|st| st.selected_text().map(str::to_owned));
                        if let Some(s) = copied {
                            cx.copy_clipboard(s);
                        }
                        None
                    }),
                ),
                item(
                    "Paste",
                    "Ctrl+V",
                    Some(Icon::ContentPaste),
                    Box::new(move |cx| {
                        cx.set_focus(Some(key));
                        cx.request_paste();
                        None
                    }),
                ),
                MenuEntry::Separator,
                item(
                    "Select All",
                    "Ctrl+A",
                    None,
                    Box::new(move |cx| {
                        cx.state
                            .update::<TextInputState, _>(key, TextInputState::select_all);
                        None
                    }),
                ),
            ],
        },
    )
}

/// Self-contained multiline text editor backed by [`triton_engine::WidgetStateStore`],
/// supporting shaped pointer caret placement, double/triple-click & drag selection,
/// word jumps, undo/redo, clipboard copy/cut/paste, and a right-click context menu
/// via the engine's overlay portal.
pub fn text_area<M: 'static>(
    ctx: &mut ViewContext<'_>,
    theme: &Theme,
    initial: &str,
    spec: TextArea<M>,
) -> Element<M> {
    const PAD_X: f32 = 12.0;
    const PAD_Y: f32 = 10.0;

    let key = spec.key;
    let focused = ctx.interaction.is_focused(key);
    let interaction = ctx.interaction;
    let (value, cursor, selection, caret_visible) = {
        let st = ctx.state_or(key, || TextInputState::new_multiline(initial));
        st.multiline = true;
        st.normalize_cursors();
        let st = composing(st, interaction, key);
        (
            st.value.clone(),
            st.cursor,
            st.selection_range(),
            st.caret_visible,
        )
    };
    let menu_pos = ctx.state::<TextAreaUiState>(key).menu_pos;

    let font = field_font();
    let metrics = ctx.scroll_metrics(key);
    let wrap_width = if metrics.viewport_w > PAD_X * 2.0 + 1.0 {
        Some(metrics.viewport_w - PAD_X * 2.0)
    } else {
        None
    };
    let hit_map = Arc::new(ctx.text.hit_map(&value, &font, wrap_width));

    let (bw, bc) = field_border(focused, false, theme);
    let shown = if value.is_empty() {
        spec.placeholder.clone()
    } else {
        value.clone()
    };
    let text_color = if value.is_empty() {
        theme
            .scheme
            .on_surface_variant
            .with_alpha(metric::ink::PLACEHOLDER)
    } else {
        theme.scheme.on_surface
    };

    let mut content = box_()
        .w_full()
        .min_h(spec.min_height - PAD_Y * 2.0)
        .child(text(shown, font, text_color).wrap());
    if focused {
        if let Some(range) = selection {
            content = content.selection(range, theme.scheme.primary.with_alpha(0.28));
        }
        if caret_visible {
            content = content.caret(cursor, metric::field::CARET_HEIGHT, theme.scheme.primary);
        }
    }

    let on_change = spec.on_change;
    let key_on_change = on_change.clone();
    let down_hit_map = Arc::clone(&hit_map);
    let drag_hit_map = Arc::clone(&hit_map);

    let mut el = col()
        .id(key)
        .w_full()
        .min_h(spec.min_height)
        .p(Edges::xy(PAD_X, PAD_Y))
        .rounded(RADII.md)
        .bg(theme.scheme.surface_container_low)
        .border(bw, bc)
        .scroll_y()
        .focusable()
        .cursor(CursorShape::Text)
        .semantic_role("textbox")
        .on_pointer_down_local(move |ev: PointerDownLocal, cx| match ev.button {
            PointerButton::Secondary => {
                cx.set_focus(Some(key));
                cx.state.set(
                    key,
                    TextAreaUiState {
                        menu_pos: Some(ev.surface),
                    },
                );
                cx.mark_dirty();
            }
            PointerButton::Primary => {
                cx.state.set(key, TextAreaUiState { menu_pos: None });
                let scroll_y = cx.interaction.scroll_offset(key);
                let lx = (ev.local.0 - PAD_X).max(0.0);
                let ly = (ev.local.1 - PAD_Y + scroll_y).max(0.0);
                let byte = down_hit_map.hit_test(lx, ly);
                cx.state.update::<TextInputState, _>(key, |st| {
                    st.multiline = true;
                    match ev.click_count {
                        2 => st.select_word_at(byte),
                        3 => st.select_line_at(byte),
                        _ => st.set_cursor(byte, ev.modifiers.shift),
                    }
                });
                cx.mark_dirty();
            }
            _ => {}
        })
        .on_drag_local(move |ev: DragEvent, cx| {
            let scroll_y = cx.interaction.scroll_offset(key);
            let lx = (ev.pos.0 - ev.rect.x - PAD_X).max(0.0);
            let ly = (ev.pos.1 - ev.rect.y - PAD_Y + scroll_y).max(0.0);
            let byte = drag_hit_map.hit_test(lx, ly);
            match ev.phase {
                DragPhase::Move | DragPhase::End => {
                    cx.state.update::<TextInputState, _>(key, |st| {
                        st.multiline = true;
                        st.set_cursor(byte, true);
                    });
                    cx.mark_dirty();
                }
                DragPhase::Start | DragPhase::Cancel => {}
            }
        })
        .on_key_action(move |ev, cx| {
            let (action, changed_val) = cx.state.update::<TextInputState, _>(key, |st| {
                st.multiline = true;
                let before = st.value.clone();
                let act = st.apply_key(ev);
                let after = (st.value != before).then(|| st.value.clone());
                (act, after)
            });
            let msg = changed_val.and_then(|v| key_on_change.as_ref().map(|f| f(v)));
            match action {
                Some(TextInputAction::Copy(s)) => {
                    cx.copy_clipboard(s);
                    (true, None)
                }
                Some(TextInputAction::Cut(s)) => {
                    cx.copy_clipboard(s);
                    cx.mark_dirty();
                    (true, msg)
                }
                Some(TextInputAction::RequestPaste) => {
                    cx.request_paste();
                    (true, None)
                }
                Some(TextInputAction::Changed) => {
                    cx.mark_dirty();
                    (true, msg)
                }
                _ => (false, None),
            }
        })
        .child(content);

    if let Some(max_h) = spec.max_height {
        el = el.max_h(max_h);
    }

    if let Some(pos) = menu_pos {
        let menu = text_area_context_menu(key, theme, on_change);
        el = el.portal(
            OverlaySpec::context_menu(pos, menu).on_dismiss_local(move |cx| {
                cx.state.set(key, TextAreaUiState { menu_pos: None });
            }),
        );
    }

    el
}

// ── selectable_text (read-only selectable label) ─────────────────────────────

/// Read-only selectable label supporting `CursorShape::Text`, exact shaped-glyph
/// click/double-click/triple-click/drag selection, `Ctrl+A`, and `Ctrl+C`
/// clipboard copy without app-level state or messages.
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
    let hit_map = Arc::new(ctx.text.hit_map(&content, &font, None));

    let mut el = box_()
        .id(key)
        .semantic_role("selectable-text")
        .selectable()
        .child(text(content.clone(), font, color));

    if focused && let Some(range) = sel.range() {
        el = el.selection(range, theme.scheme.primary.with_alpha(0.28));
    }

    let copy_text = content.clone();
    let click_text = content.clone();
    let down_map = Arc::clone(&hit_map);
    let drag_map = Arc::clone(&hit_map);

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
        .on_pointer_down_local(move |ev: PointerDownLocal, cx| {
            if ev.button != PointerButton::Primary {
                return;
            }
            let pos = down_map.hit_test(ev.local.0, ev.local.1);
            match ev.click_count {
                2 => {
                    let start = state::word_boundary_left(&click_text, pos);
                    let end = state::word_boundary_right(&click_text, pos);
                    cx.state.set(
                        key,
                        SelectableTextState {
                            anchor: start,
                            cursor: end,
                        },
                    );
                }
                3 => {
                    let start = click_text[..pos].rfind('\n').map_or(0, |i| i + 1);
                    let end = click_text[pos..]
                        .find('\n')
                        .map_or(click_text.len(), |i| pos + i);
                    cx.state.set(
                        key,
                        SelectableTextState {
                            anchor: start,
                            cursor: end,
                        },
                    );
                }
                _ => {
                    if ev.modifiers.shift {
                        cx.state.update::<SelectableTextState, _>(key, |st| {
                            st.cursor = pos;
                        });
                    } else {
                        cx.state.set(
                            key,
                            SelectableTextState {
                                anchor: pos,
                                cursor: pos,
                            },
                        );
                    }
                }
            }
            cx.set_focus(Some(key));
        })
        .on_drag_local(move |ev: DragEvent, cx| {
            let pos = drag_map.hit_test(ev.pos.0 - ev.rect.x, ev.pos.1 - ev.rect.y);
            match ev.phase {
                DragPhase::Move | DragPhase::End => {
                    cx.state.update::<SelectableTextState, _>(key, |st| {
                        st.cursor = pos;
                    });
                    cx.mark_dirty();
                }
                DragPhase::Start | DragPhase::Cancel => {}
            }
        });

    el
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn preedit_is_visible_only_in_the_focused_non_sensitive_field() {
        let key = NodeKey::named("notes");
        let mut interaction = InteractionState {
            focused: Some(key),
            preedit: Some((key, "界".into())),
            ..Default::default()
        };
        let mut state = TextInputState::new("ab");
        state.set_cursor(1, false);
        let display = composing(&state, &interaction, key);
        assert_eq!(display.value, "a界b");
        assert_eq!(display.selected_text(), Some("界"));
        assert_eq!(state.value, "ab");
        interaction.focused = None;
        assert_eq!(composing(&state, &interaction, key).value, "ab");
        interaction.focused = Some(key);
        state.set_sensitive(true);
        assert_eq!(composing(&state, &interaction, key).value, "ab");
    }

    #[test]
    fn text_area_emits_on_change_for_typing_undo_redo_and_context_menu_cut() {
        let mut session = triton_engine::HeadlessSession::<String>::new((400.0, 260.0), 1.0);
        let theme = Theme::default();
        let key = NodeKey::named("notes");
        let view = |ctx: &mut ViewContext<'_>| {
            text_area(
                ctx,
                &theme,
                "hello",
                TextArea::new(key, "Notes").on_change(|v| v),
            )
        };

        session.render(view);
        session.interaction_mut().focused = Some(key);

        // Typing emits on_change with exact updated value.
        let msgs = session.dispatch(&InputEvent::KeyDown {
            key: Key::Char('!'),
            utf8: Some("!".into()),
            modifiers: triton_engine::Modifiers::default(),
        });
        assert_eq!(msgs, vec!["hello!".to_string()]);

        // Ctrl+Z (Undo) emits on_change with reverted value!
        let ctrl = triton_engine::Modifiers {
            ctrl: true,
            ..Default::default()
        };
        let msgs = session.dispatch(&InputEvent::KeyDown {
            key: Key::Char('z'),
            utf8: None,
            modifiers: ctrl,
        });
        assert_eq!(msgs, vec!["hello".to_string()]);

        // Ctrl+Y (Redo) emits on_change with redone value!
        let msgs = session.dispatch(&InputEvent::KeyDown {
            key: Key::Char('y'),
            utf8: None,
            modifiers: ctrl,
        });
        assert_eq!(msgs, vec!["hello!".to_string()]);

        // Select all, then secondary-click to open context menu and click Cut.
        session.dispatch(&InputEvent::KeyDown {
            key: Key::Char('a'),
            utf8: None,
            modifiers: ctrl,
        });
        let frame = session.render(view);
        let rect = frame.rect_of(key).unwrap();
        // Right-click (BTN_RIGHT = 273) opens context menu portal.
        session.dispatch(&InputEvent::PointerDown {
            x: rect.x + 20.0,
            y: rect.y + 20.0,
            button: 273,
        });
        session.dispatch(&InputEvent::PointerUp {
            x: rect.x + 20.0,
            y: rect.y + 20.0,
            button: 273,
        });
        let frame = session.render(view);
        assert_eq!(
            frame.overlays.len(),
            1,
            "right-click should open context menu"
        );

        // Click "Cut" item -> copies selection and emits on_change("").
        let cut_key = key.child("context-menu").child("Cut");
        let cut_rect = frame.rect_of(cut_key).expect("Cut menu item rect");
        session.dispatch(&InputEvent::PointerDown {
            x: cut_rect.x + 10.0,
            y: cut_rect.y + 10.0,
            button: 272,
        });
        let msgs = session.dispatch(&InputEvent::PointerUp {
            x: cut_rect.x + 10.0,
            y: cut_rect.y + 10.0,
            button: 272,
        });
        assert_eq!(msgs, vec!["".to_string()]);
        assert_eq!(session.clipboard(), Some("hello!"));
    }
}
