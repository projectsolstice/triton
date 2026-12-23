//! Password field with masked dots, reveal toggle, submit disc, Caps Lock
//! chip, and wrong-password shake animation.

use super::state::TextInputState;
use super::{error_text, field_border, field_font, field_text};
use crate::button::{ButtonSize, ButtonTone, IconButton, icon_button};
use crate::{MaterialExt, Theme, metric};
use std::time::Duration;
use triton_design::icon::{Icon, IconStyle};
use triton_design::material::{Material, ShadowToken};
use triton_design::motion::Easing;
use triton_design::shape::{RADII, SIZE};
use triton_engine::Keyframes;
use triton_engine::anim::Animator;
use triton_engine::style::{Edges, SubtreeTransform};
use triton_engine::ui::{
    ClickHandler, CursorShape, Element, InteractionState, KeyHandler, NodeKey, box_, col, icon, row,
};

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
