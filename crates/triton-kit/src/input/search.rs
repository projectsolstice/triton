//! Launcher search pill and picker search header.

use super::state::TextInputState;
use super::{field_border, field_font, field_text};
use crate::chrome::keycap;
use crate::{Theme, metric};
use triton_design::icon::{Icon, IconStyle};
use triton_design::shape::{RADII, SIZE};
use triton_design::typography::TypeStyle;
use triton_engine::style::{Edges, FontSpec};
use triton_engine::ui::{
    ClickHandler, CursorShape, Element, InteractionState, KeyHandler, NodeKey, box_, icon, row,
};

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
    let state = &*super::composing(state, interaction, spec.key);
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
    let state = &*super::composing(state, interaction, spec.key);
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
