//! Material 3 Futura [`Checkbox`] and whole-row clickable [`CheckRow`].

use crate::Theme;
use crate::theme::StateLayerExt;
use triton_design::color::{Color, STATE_LAYER};
use triton_design::icon::{Icon, IconStyle};
use triton_design::motion::{PRESS_SCALE, Spring};
use triton_design::shape::{CORNER_SMOOTHING, Density, RADII, SIZE, SPACE};
use triton_design::typography::TypeStyle;
use triton_engine::WidgetContext;
use triton_engine::ui::{
    ClickHandler, CursorShape, Element, InputEvent, Key, NodeKey, box_, col, icon, row, text,
};

/// Tri-state value of a [`Checkbox`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum CheckState {
    #[default]
    Unchecked,
    Checked,
    Indeterminate,
}

impl CheckState {
    pub fn from_bool(checked: bool) -> Self {
        if checked {
            Self::Checked
        } else {
            Self::Unchecked
        }
    }

    pub fn is_checked(self) -> bool {
        matches!(self, Self::Checked)
    }

    pub fn is_active(self) -> bool {
        !matches!(self, Self::Unchecked)
    }
}

/// Content and state of a Material 3 [`checkbox`].
#[derive(Debug, Clone, Copy)]
pub struct Checkbox {
    pub key: NodeKey,
    pub state: CheckState,
    pub disabled: bool,
}

impl Default for Checkbox {
    fn default() -> Self {
        Self {
            key: crate::unkeyed(),
            state: CheckState::Unchecked,
            disabled: false,
        }
    }
}

fn checkbox_visual<M>(spec: Checkbox, theme: &Theme, ctx: WidgetContext<'_>) -> Element<M> {
    crate::require_key(spec.key, "checkbox");
    let WidgetContext { interaction, anim } = ctx;
    let Checkbox {
        key,
        state,
        disabled,
    } = spec;
    let s = &theme.scheme;

    let active = state.is_active();
    let t = anim
        .spring(
            key.child("checked"),
            f32::from(u8::from(active)),
            Spring::EFFECTS_FAST,
        )
        .clamp(0.0, 1.0);
    let halo_a = crate::control::state_layer_alpha(key, disabled, interaction, anim);

    let (box_bg, border_color, mark_color) = if disabled {
        let dim = s.on_surface.with_alpha(STATE_LAYER.disabled_container);
        let content = s.on_surface.with_alpha(STATE_LAYER.disabled_content);
        (if active { dim } else { Color::TRANSPARENT }, dim, content)
    } else {
        (
            Color::TRANSPARENT.lerp(s.primary, t),
            s.outline.lerp(s.primary, t),
            s.on_primary.with_alpha(t),
        )
    };

    let glyph = match state {
        CheckState::Unchecked => None,
        CheckState::Checked => Some(Icon::Check),
        CheckState::Indeterminate => Some(Icon::Remove),
    };

    let inner_box = box_()
        .size(18.0, 18.0)
        .rounded(RADII.list_inner)
        .smoothing(CORNER_SMOOTHING)
        .bg(box_bg)
        .border(if active { 0.0 } else { 2.0 }, border_color)
        .items_center()
        .justify_center()
        .child_opt(
            glyph
                .filter(|_| t > 0.05)
                .map(|g| icon(g, IconStyle::Filled, SIZE.icon_s, mark_color)),
        );

    let halo = (halo_a > 0.004).then(|| {
        let tint = if active { s.primary } else { s.on_surface };
        box_()
            .absolute()
            .inset_all(0.0)
            .size(SIZE.hit_min, SIZE.hit_min)
            .rounded(RADII.full)
            .bg(tint.with_alpha(halo_a))
    });

    box_()
        .id(key)
        .size(SIZE.hit_min, SIZE.hit_min)
        .flex_shrink(0.0)
        .items_center()
        .justify_center()
        .child_opt(halo)
        .child(inner_box)
}

/// Material 3 Futura [`Checkbox`] (18×18px rounded squircle inside a 28×28px
/// hit target) with animated check/indeterminate mark, hover/press halo, and
/// keyboard focus + Enter/Space toggle.
pub fn checkbox<M: 'static>(
    spec: Checkbox,
    theme: &Theme,
    ctx: WidgetContext<'_>,
    on_toggle: impl Fn() -> M + Clone + 'static,
) -> Element<M> {
    let mut el = checkbox_visual(spec, theme, ctx)
        .semantic_role("checkbox")
        .semantic_checked(spec.state.is_checked());

    if spec.disabled {
        el = el.cursor(CursorShape::NotAllowed);
    } else {
        let on_key_toggle = on_toggle.clone();
        el = el
            .cursor(CursorShape::Pointer)
            .press_scale(PRESS_SCALE)
            .focusable()
            .focus_ring(2.0, theme.scheme.primary)
            .on_click(on_toggle)
            .on_key(move |ev| match ev {
                InputEvent::KeyDown {
                    key: Key::Enter | Key::Space,
                    ..
                } => Some(on_key_toggle()),
                _ => None,
            });
    }
    el
}

/// Full-width checkable row combining [`checkbox`] + title + optional subtitle.
/// Use for multi-select lists or deferred-save forms (use `SwitchRow` for
/// instant toggles).
pub struct CheckRow<M> {
    pub key: NodeKey,
    pub title: String,
    pub subtitle: Option<String>,
    pub state: CheckState,
    pub disabled: bool,
    pub density: Density,
    pub on_toggle: ClickHandler<M>,
}

impl<M> CheckRow<M> {
    pub fn new(
        key: impl Into<NodeKey>,
        title: impl Into<String>,
        checked: bool,
        on_toggle: impl Into<ClickHandler<M>>,
    ) -> Self {
        Self {
            key: key.into(),
            title: title.into(),
            subtitle: None,
            state: CheckState::from_bool(checked),
            disabled: false,
            density: Density::Default,
            on_toggle: on_toggle.into(),
        }
    }

    #[must_use]
    pub fn subtitle(mut self, subtitle: impl Into<String>) -> Self {
        self.subtitle = Some(subtitle.into());
        self
    }

    #[must_use]
    pub fn state(mut self, state: CheckState) -> Self {
        self.state = state;
        self
    }

    #[must_use]
    pub fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }

    #[must_use]
    pub fn density(mut self, density: Density) -> Self {
        self.density = density;
        self
    }
}

/// Build a whole-row clickable [`CheckRow`].
pub fn check_row<M: 'static>(
    spec: CheckRow<M>,
    theme: &Theme,
    ctx: WidgetContext<'_>,
) -> Element<M> {
    crate::require_key(spec.key, "check_row");
    let s = &theme.scheme;
    let title_ink = if spec.disabled {
        s.on_surface.with_alpha(STATE_LAYER.disabled_content)
    } else {
        s.on_surface
    };
    let sub_ink = if spec.disabled {
        s.on_surface_variant
            .with_alpha(STATE_LAYER.disabled_content)
    } else {
        s.on_surface_variant
    };

    let cb = checkbox_visual(
        Checkbox {
            key: spec.key.child("box"),
            state: spec.state,
            disabled: spec.disabled,
        },
        theme,
        ctx,
    );

    let text_col = col()
        .flex_1()
        .min_w(0.0)
        .gap(1.0)
        .child(text(spec.title, TypeStyle::BODY_L, title_ink).truncate())
        .child_opt(
            spec.subtitle
                .map(|sub| text(sub, TypeStyle::BODY_S, sub_ink).truncate()),
        );

    let mut el = row()
        .id(spec.key)
        .semantic_role("checkbox")
        .semantic_checked(spec.state.is_checked())
        .w_full()
        .min_h(spec.density.row_min())
        .px(spec.density.pad_x())
        .py(6.0)
        .gap(SPACE[2])
        .items_center()
        .child(cb)
        .child(text_col);

    if spec.disabled {
        el = el.cursor(CursorShape::NotAllowed);
    } else {
        let on_key_toggle = spec.on_toggle.clone();
        el = el
            .cursor(CursorShape::Pointer)
            .state_layers(Color::TRANSPARENT, s.on_surface)
            .focusable()
            .focus_ring(2.0, s.primary)
            .on_click(spec.on_toggle)
            .on_key(move |ev| match ev {
                InputEvent::KeyDown {
                    key: Key::Enter | Key::Space,
                    ..
                } => Some(on_key_toggle.call()),
                _ => None,
            });
    }
    el
}
