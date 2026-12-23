//! Libadwaita-class preferences and form rows in Material 3 Futura (Phase 2 · #107):
//! - [`PreferencesPage`] / [`preferences_page`]
//! - [`PreferencesGroup`] / [`preferences_group`] (`16px` outer / `4px` inner
//!   connected squircles, `2px` gap, 1px directional top specular rim)
//! - Typed self-contained rows backed by engine widget state (`#101`) and
//!   anchored overlays (`#102`):
//!   - [`ActionRow`] / [`action_row`]
//!   - [`SwitchRow`] / [`switch_row`]
//!   - [`ComboRow`] / [`combo_row`]
//!   - [`SpinRow`] / [`spin_row`]
//!   - [`EntryRow`] / [`entry_row`] & [`PasswordRow`] / [`password_row`]
//!   - [`ExpanderRow`] / [`expander_row`]

use std::rc::Rc;

use crate::input::{TextInput, TextInputState, text_input};
use crate::surface::{ListFill, ScrollArea, ScrollAreaOptions, ScrollExtent, panel, scroll_area};
use crate::theme::StateLayerExt;
use crate::toolbar::{CLAMP_DEFAULT_WIDTH, Clamp};
use crate::{ButtonSize, ButtonTone, IconButton, Switch, Theme, icon_button, switch};
use triton_design::color::{Color, STATE_LAYER};
use triton_design::icon::{Icon, IconStyle};
use triton_design::material::{self, Material};
use triton_design::motion::{PRESS_SCALE, Spring};
use triton_design::shape::{CORNER_SMOOTHING, Density, RADII, SIZE, SPACE, list_corners};
use triton_design::typography::TypeStyle;
use triton_engine::ViewContext;
use triton_engine::style::{Corners, Edges, FontSpec, SubtreeTransform};
use triton_engine::ui::{
    ClickHandler, CursorShape, Element, InputEvent, Key, NodeKey, OverlayPlacement, OverlaySpec,
    box_, col, icon, row, text,
};

const GROUP_GAP_PX: f32 = 2.0;

// ── PreferencesPage ──────────────────────────────────────────────────────────

/// Scrollable, `Clamp`-centered preferences page holding one or more
/// [`PreferencesGroup`]s.
pub struct PreferencesPage<M> {
    pub key: NodeKey,
    pub density: Density,
    pub max_width: f32,
    pub groups: Vec<Element<M>>,
}

impl<M> PreferencesPage<M> {
    pub fn new(key: impl Into<NodeKey>) -> Self {
        Self {
            key: key.into(),
            density: Density::Default,
            max_width: CLAMP_DEFAULT_WIDTH,
            groups: Vec::new(),
        }
    }

    #[must_use]
    pub fn density(mut self, density: Density) -> Self {
        self.density = density;
        self
    }

    #[must_use]
    pub fn max_width(mut self, max_width: f32) -> Self {
        self.max_width = max_width;
        self
    }

    #[must_use]
    pub fn group(mut self, group: Element<M>) -> Self {
        self.groups.push(group);
        self
    }

    #[must_use]
    pub fn groups(mut self, groups: Vec<Element<M>>) -> Self {
        self.groups = groups;
        self
    }
}

/// Build a scrollable [`PreferencesPage`] with `Clamp` reading width.
pub fn preferences_page<M: 'static>(
    theme: &Theme,
    ctx: &mut ViewContext<'_>,
    spec: PreferencesPage<M>,
) -> Element<M> {
    crate::require_key(spec.key, "preferences_page");
    let content = Clamp::new(
        col()
            .w_full()
            .py(SPACE[3])
            .gap(spec.density.group_gap())
            .children(spec.groups),
    )
    .max_width(spec.max_width)
    .build();

    scroll_area(
        ScrollArea {
            key: spec.key,
            extent: ScrollExtent::Fill,
            options: ScrollAreaOptions::default(),
        },
        theme,
        ctx.widgets(),
        vec![content],
    )
}

// ── PreferencesGroup ─────────────────────────────────────────────────────────

/// Titled connected squircle card group (`16px` outer / `4px` inner, `2px` gap,
/// 1px directional top specular rim, no wireframe borders).
pub struct PreferencesGroup<M> {
    pub title: Option<String>,
    pub description: Option<String>,
    pub header_suffix: Option<Element<M>>,
    pub density: Density,
    pub fill: ListFill,
    pub rows: Vec<Element<M>>,
}

impl<M> Default for PreferencesGroup<M> {
    fn default() -> Self {
        Self {
            title: None,
            description: None,
            header_suffix: None,
            density: Density::Default,
            fill: ListFill::Container,
            rows: Vec::new(),
        }
    }
}

impl<M> PreferencesGroup<M> {
    pub fn new() -> Self {
        Self::default()
    }

    #[must_use]
    pub fn title(mut self, title: impl Into<String>) -> Self {
        self.title = Some(title.into());
        self
    }

    #[must_use]
    pub fn description(mut self, description: impl Into<String>) -> Self {
        self.description = Some(description.into());
        self
    }

    #[must_use]
    pub fn header_suffix(mut self, suffix: Element<M>) -> Self {
        self.header_suffix = Some(suffix);
        self
    }

    #[must_use]
    pub fn density(mut self, density: Density) -> Self {
        self.density = density;
        self
    }

    /// Surface fill tier for rows in this group. Use [`ListFill::Veil`] when
    /// placing a `PreferencesGroup` inside a `Material::Glass` or
    /// `Material::Thick` dialog card.
    #[must_use]
    pub fn fill(mut self, fill: ListFill) -> Self {
        self.fill = fill;
        self
    }

    #[must_use]
    pub fn row(mut self, row_el: Element<M>) -> Self {
        self.rows.push(row_el);
        self
    }

    #[must_use]
    pub fn rows(mut self, rows: Vec<Element<M>>) -> Self {
        self.rows = rows;
        self
    }
}

/// Build a [`PreferencesGroup`], automatically assigning `16px / 4px` connected
/// squircle radii, `surface_container` fill, and a 1px directional top specular rim.
pub fn preferences_group<M>(theme: &Theme, spec: PreferencesGroup<M>) -> Element<M> {
    let s = &theme.scheme;
    let pad_x = spec.density.pad_x();
    let count = spec.rows.len();
    let fill = match spec.fill {
        ListFill::Container => s.surface_container,
        ListFill::Raised => s.surface_container_high,
        ListFill::Veil => theme.veil(),
    };
    let rim = material::surface_rim(theme.variant);

    let header =
        (spec.title.is_some() || spec.description.is_some() || spec.header_suffix.is_some()).then(
            || {
                row()
                    .w_full()
                    .px(pad_x)
                    .items_end()
                    .justify_between()
                    .gap(SPACE[2])
                    .child(
                        col()
                            .flex_1()
                            .min_w(0.0)
                            .gap(2.0)
                            .child_opt(
                                spec.title
                                    .map(|t| text(t, TypeStyle::LABEL_L, s.on_surface).truncate()),
                            )
                            .child_opt(spec.description.map(|d| {
                                text(d, TypeStyle::BODY_S, s.on_surface_variant).text_wrap()
                            })),
                    )
                    .child_opt(spec.header_suffix)
            },
        );

    let styled_rows = spec.rows.into_iter().enumerate().map(|(i, mut r)| {
        r.visual.radii = Corners(list_corners(i, count));
        r = r.smoothing(CORNER_SMOOTHING);
        if r.visual.fill.is_none() {
            r.visual.fill = Some(fill);
            let has_click = r.handlers.on_click.is_some()
                || r.handlers.on_click_local.is_some()
                || r.handlers.on_click_action.is_some();
            if has_click && r.visual.hover_fill.is_none() {
                r = r.state_layers(fill, s.on_surface);
            }
        }
        if r.visual.top_highlight.is_none() {
            r.visual.top_highlight = Some(rim);
        }
        r
    });

    col().w_full().gap(SPACE[1]).child_opt(header).child(
        col()
            .w_full()
            .rounded(RADII.list_outer)
            .smoothing(CORNER_SMOOTHING)
            .shadow(material::card_shadow(theme.variant))
            .gap(GROUP_GAP_PX)
            .children(styled_rows),
    )
}

// ── Shared row text block helper ─────────────────────────────────────────────

fn row_title_block<M>(
    title: String,
    subtitle: Option<String>,
    disabled: bool,
    theme: &Theme,
) -> Element<M> {
    let s = &theme.scheme;
    let (title_ink, sub_ink) = if disabled {
        (
            s.on_surface.with_alpha(STATE_LAYER.disabled_content),
            s.on_surface_variant
                .with_alpha(STATE_LAYER.disabled_content),
        )
    } else {
        (s.on_surface, s.on_surface_variant)
    };
    col()
        .flex_1()
        .min_w(0.0)
        .gap(1.0)
        .child(text(title, TypeStyle::BODY_L, title_ink).truncate())
        .child_opt(subtitle.map(|sub| text(sub, TypeStyle::BODY_S, sub_ink).truncate()))
}

fn leading_icon<M>(glyph: Option<Icon>, disabled: bool, theme: &Theme) -> Option<Element<M>> {
    let ink = if disabled {
        theme
            .scheme
            .on_surface_variant
            .with_alpha(STATE_LAYER.disabled_content)
    } else {
        theme.scheme.on_surface_variant
    };
    glyph.map(|g| icon(g, IconStyle::Outlined, SIZE.icon_l, ink))
}

// ── ActionRow ────────────────────────────────────────────────────────────────

/// Standard clickable / informational row with title, subtitle, optional leading
/// icon, trailing widget, optional chevron, and hover-revealed secondary actions.
pub struct ActionRow<M> {
    pub key: NodeKey,
    pub title: String,
    pub subtitle: Option<String>,
    pub icon: Option<Icon>,
    pub trailing: Option<Element<M>>,
    /// Secondary actions revealed cleanly on row hover or keyboard focus (HIG §3).
    pub hover_actions: Vec<Element<M>>,
    /// Show a trailing navigation chevron (`Icon::ChevronRight`).
    pub activatable: bool,
    pub disabled: bool,
    pub density: Density,
    pub on_click: Option<ClickHandler<M>>,
}

impl<M> ActionRow<M> {
    pub fn new(key: impl Into<NodeKey>, title: impl Into<String>) -> Self {
        Self {
            key: key.into(),
            title: title.into(),
            subtitle: None,
            icon: None,
            trailing: None,
            hover_actions: Vec::new(),
            activatable: false,
            disabled: false,
            density: Density::Default,
            on_click: None,
        }
    }

    #[must_use]
    pub fn subtitle(mut self, subtitle: impl Into<String>) -> Self {
        self.subtitle = Some(subtitle.into());
        self
    }

    #[must_use]
    pub fn icon(mut self, glyph: Icon) -> Self {
        self.icon = Some(glyph);
        self
    }

    #[must_use]
    pub fn trailing(mut self, el: Element<M>) -> Self {
        self.trailing = Some(el);
        self
    }

    #[must_use]
    pub fn hover_action(mut self, action: Element<M>) -> Self {
        self.hover_actions.push(action);
        self
    }

    #[must_use]
    pub fn activatable(mut self, yes: bool) -> Self {
        self.activatable = yes;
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

    #[must_use]
    pub fn on_click(mut self, handler: impl Into<ClickHandler<M>>) -> Self {
        self.on_click = Some(handler.into());
        self
    }
}

/// Build an [`ActionRow`].
pub fn action_row<M: 'static>(
    theme: &Theme,
    ctx: &ViewContext<'_>,
    spec: ActionRow<M>,
) -> Element<M> {
    crate::require_key(spec.key, "action_row");
    let s = &theme.scheme;
    let show_hover_actions = !spec.hover_actions.is_empty()
        && (ctx.interaction.is_hovered_within(spec.key)
            || ctx.interaction.is_focused_within(spec.key));

    let mut el = row()
        .id(spec.key)
        .w_full()
        .min_h(spec.density.row_min())
        .px(spec.density.pad_x())
        .py(6.0)
        .gap(SPACE[2])
        .items_center()
        .child_opt(leading_icon(spec.icon, spec.disabled, theme))
        .child(row_title_block(
            spec.title,
            spec.subtitle,
            spec.disabled,
            theme,
        ))
        .child_opt(show_hover_actions.then(|| {
            row()
                .items_center()
                .gap(SPACE[0])
                .children(spec.hover_actions)
        }))
        .child_opt(spec.trailing)
        .child_opt(spec.activatable.then(|| {
            icon(
                Icon::ChevronRight,
                IconStyle::Outlined,
                SIZE.icon_m,
                s.on_surface_variant,
            )
        }));

    if spec.disabled {
        el = el.cursor(CursorShape::NotAllowed);
    } else if let Some(click) = spec.on_click {
        let on_key_click = click.clone();
        el = el
            .cursor(CursorShape::Pointer)
            .focusable()
            .focus_ring(2.0, s.primary)
            .on_click(click)
            .on_key(move |ev| match ev {
                InputEvent::KeyDown {
                    key: Key::Enter | Key::Space,
                    ..
                } => Some(on_key_click.call()),
                _ => None,
            });
    }
    el
}

// ── SwitchRow ────────────────────────────────────────────────────────────────

/// Whole-row instant boolean toggle with an M3E checkmark [`switch`].
pub struct SwitchRow<M> {
    pub key: NodeKey,
    pub title: String,
    pub subtitle: Option<String>,
    pub icon: Option<Icon>,
    pub checked: bool,
    pub disabled: bool,
    pub density: Density,
    pub on_toggle: ClickHandler<M>,
}

impl<M> SwitchRow<M> {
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
            icon: None,
            checked,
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
    pub fn icon(mut self, glyph: Icon) -> Self {
        self.icon = Some(glyph);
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

/// Build a whole-row clickable [`SwitchRow`].
pub fn switch_row<M: 'static>(
    theme: &Theme,
    ctx: &mut ViewContext<'_>,
    spec: SwitchRow<M>,
) -> Element<M> {
    crate::require_key(spec.key, "switch_row");
    let s = &theme.scheme;
    let sw_toggle = spec.on_toggle.clone();
    let sw = switch(
        Switch {
            key: spec.key.child("switch"),
            checked: spec.checked,
            disabled: spec.disabled,
        },
        theme,
        ctx.widgets(),
        move || sw_toggle.call(),
    );

    let mut el = row()
        .id(spec.key)
        .w_full()
        .min_h(spec.density.row_min())
        .px(spec.density.pad_x())
        .py(6.0)
        .gap(SPACE[2])
        .items_center()
        .child_opt(leading_icon(spec.icon, spec.disabled, theme))
        .child(row_title_block(
            spec.title,
            spec.subtitle,
            spec.disabled,
            theme,
        ))
        .child(sw);

    if spec.disabled {
        el = el.cursor(CursorShape::NotAllowed);
    } else {
        let on_key_toggle = spec.on_toggle.clone();
        el = el
            .cursor(CursorShape::Pointer)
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

// ── ComboRow ─────────────────────────────────────────────────────────────────

#[derive(Debug, Default)]
struct ComboRowState {
    open: bool,
    highlighted: usize,
}

/// Self-contained inline dropdown row backed by [`triton_engine::WidgetStateStore`]
/// and an engine-anchored `Material::Glass` popover with checkmark selection
/// and keyboard Arrow / Enter / Esc navigation.
pub struct ComboRow<M> {
    pub key: NodeKey,
    pub title: String,
    pub subtitle: Option<String>,
    pub icon: Option<Icon>,
    pub options: Vec<String>,
    pub selected: usize,
    pub disabled: bool,
    pub density: Density,
    pub on_select: Rc<dyn Fn(usize) -> M>,
}

impl<M> ComboRow<M> {
    pub fn new(
        key: impl Into<NodeKey>,
        title: impl Into<String>,
        options: Vec<String>,
        selected: usize,
        on_select: impl Fn(usize) -> M + 'static,
    ) -> Self {
        Self {
            key: key.into(),
            title: title.into(),
            subtitle: None,
            icon: None,
            options,
            selected,
            disabled: false,
            density: Density::Default,
            on_select: Rc::new(on_select),
        }
    }

    #[must_use]
    pub fn subtitle(mut self, subtitle: impl Into<String>) -> Self {
        self.subtitle = Some(subtitle.into());
        self
    }

    #[must_use]
    pub fn icon(mut self, glyph: Icon) -> Self {
        self.icon = Some(glyph);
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

/// Build a [`ComboRow`] with zero popover state required in the app's model.
pub fn combo_row<M: 'static>(
    theme: &Theme,
    ctx: &mut ViewContext<'_>,
    spec: ComboRow<M>,
) -> Element<M> {
    crate::require_key(spec.key, "combo_row");
    let key = spec.key;
    let s = &theme.scheme;
    let option_count = spec.options.len();
    let selected = spec.selected.min(option_count.saturating_sub(1));

    let (open, highlighted) = {
        let st = ctx.state::<ComboRowState>(key);
        if option_count == 0 || spec.disabled {
            st.open = false;
            st.highlighted = 0;
        } else if st.highlighted >= option_count {
            st.highlighted = selected;
        }
        (st.open, st.highlighted)
    };

    let current_label = spec.options.get(selected).cloned().unwrap_or_default();

    let trigger = row()
        .items_center()
        .gap(SPACE[0])
        .px(10.0)
        .h(spec.density.control())
        .rounded(RADII.full)
        .bg(s.surface_container_high)
        .child(text(current_label, TypeStyle::LABEL_M, s.on_surface).truncate())
        .child(icon(
            if open {
                Icon::ExpandLess
            } else {
                Icon::ExpandMore
            },
            IconStyle::Outlined,
            SIZE.icon_m,
            s.on_surface_variant,
        ));

    let mut el = row()
        .id(key)
        .w_full()
        .min_h(spec.density.row_min())
        .px(spec.density.pad_x())
        .py(6.0)
        .gap(SPACE[2])
        .items_center()
        .child_opt(leading_icon(spec.icon, spec.disabled, theme))
        .child(row_title_block(
            spec.title,
            spec.subtitle,
            spec.disabled,
            theme,
        ))
        .child(trigger);

    if spec.disabled || option_count == 0 {
        return el.cursor(CursorShape::NotAllowed);
    }

    let on_select_key = Rc::clone(&spec.on_select);
    el = el
        .cursor(CursorShape::Pointer)
        .focusable()
        .focus_ring(2.0, s.primary)
        .on_click_local(move |cx| {
            let st = cx.state.get_or_default::<ComboRowState>(key);
            st.open = !st.open;
            if st.open {
                st.highlighted = selected;
            }
            cx.mark_dirty();
        })
        .on_key_action(move |ev, cx| {
            let InputEvent::KeyDown { key: k, .. } = ev else {
                return (false, None);
            };
            let st = cx.state.get_or_default::<ComboRowState>(key);
            match k {
                Key::Enter | Key::Space => {
                    if st.open && option_count > 0 {
                        let pick = st.highlighted.min(option_count.saturating_sub(1));
                        st.open = false;
                        cx.mark_dirty();
                        (true, Some(on_select_key(pick)))
                    } else if option_count > 0 {
                        st.open = true;
                        st.highlighted = selected;
                        cx.mark_dirty();
                        (true, None)
                    } else {
                        st.open = false;
                        (false, None)
                    }
                }
                Key::Down if st.open && option_count > 0 => {
                    st.highlighted = (st.highlighted + 1) % option_count;
                    cx.mark_dirty();
                    (true, None)
                }
                Key::Up if st.open && option_count > 0 => {
                    st.highlighted = (st.highlighted + option_count - 1) % option_count;
                    cx.mark_dirty();
                    (true, None)
                }
                Key::Escape if st.open => {
                    st.open = false;
                    cx.mark_dirty();
                    (true, None)
                }
                _ => (false, None),
            }
        });

    if open {
        let on_select_list = Rc::clone(&spec.on_select);
        let items: Vec<Element<M>> = spec
            .options
            .into_iter()
            .enumerate()
            .map(|(idx, label)| {
                let is_selected = idx == selected;
                let is_hi = idx == highlighted;
                let hover_bg = s.primary.with_alpha(0.16);
                let on_pick = Rc::clone(&on_select_list);
                let on_pick_key = Rc::clone(&on_select_list);
                let mut item_el = row()
                    .id(key.child(("opt", idx)))
                    .w_full()
                    .h(32.0)
                    .px(10.0)
                    .gap(SPACE[1])
                    .items_center()
                    .rounded(RADII.full)
                    .smoothing(0.0)
                    .cursor(CursorShape::Pointer)
                    .focusable()
                    .focus_ring(2.0, s.primary)
                    .hover_bg(hover_bg)
                    .press_bg(s.primary.with_alpha(0.24))
                    .on_click_action(move |cx| {
                        cx.state.get_or_default::<ComboRowState>(key).open = false;
                        cx.mark_dirty();
                        Some(on_pick(idx))
                    })
                    .on_key_action(move |ev, cx| match ev {
                        InputEvent::KeyDown {
                            key: Key::Enter | Key::Space,
                            ..
                        } => {
                            cx.state.get_or_default::<ComboRowState>(key).open = false;
                            cx.mark_dirty();
                            (true, Some(on_pick_key(idx)))
                        }
                        InputEvent::KeyDown { key: Key::Down, .. } => {
                            let next = (idx + 1) % option_count;
                            cx.state.get_or_default::<ComboRowState>(key).highlighted = next;
                            cx.set_focus(Some(key.child(("opt", next))));
                            (true, None)
                        }
                        InputEvent::KeyDown { key: Key::Up, .. } => {
                            let next = (idx + option_count - 1) % option_count;
                            cx.state.get_or_default::<ComboRowState>(key).highlighted = next;
                            cx.set_focus(Some(key.child(("opt", next))));
                            (true, None)
                        }
                        _ => (false, None),
                    })
                    .child(
                        row()
                            .flex_1()
                            .min_w(0.0)
                            .child(text(label, TypeStyle::LABEL_M, s.on_surface).truncate()),
                    )
                    .child_opt(
                        is_selected
                            .then(|| icon(Icon::Check, IconStyle::Filled, SIZE.icon_m, s.primary)),
                    );
                if is_hi {
                    item_el = item_el.bg(hover_bg);
                }
                item_el
            })
            .collect();

        let pop = panel(Material::Glass, RADII.lg, theme)
            .id(key.child("popover"))
            .min_w(200.0)
            .p(Edges::all(SPACE[0]))
            .gap(2.0)
            .input_opaque()
            .children(items);

        let overlay =
            OverlaySpec::popover(OverlayPlacement::BottomEnd, pop).on_dismiss_local(move |cx| {
                cx.state.get_or_default::<ComboRowState>(key).open = false;
            });
        el = el.portal(overlay);
    }

    el
}

// ── SpinRow ──────────────────────────────────────────────────────────────────

/// Bounded numeric stepper row with `Google Sans Flex` `.tabular()` readout
/// (zero monospace!) and Up/Down keyboard stepping.
pub struct SpinRow<M> {
    pub key: NodeKey,
    pub title: String,
    pub subtitle: Option<String>,
    pub icon: Option<Icon>,
    pub value: f64,
    pub min: f64,
    pub max: f64,
    pub step: f64,
    pub decimals: usize,
    pub suffix: Option<String>,
    pub disabled: bool,
    pub density: Density,
    pub on_change: Rc<dyn Fn(f64) -> M>,
}

impl<M> SpinRow<M> {
    pub fn new(
        key: impl Into<NodeKey>,
        title: impl Into<String>,
        value: f64,
        min: f64,
        max: f64,
        on_change: impl Fn(f64) -> M + 'static,
    ) -> Self {
        Self {
            key: key.into(),
            title: title.into(),
            subtitle: None,
            icon: None,
            value,
            min,
            max,
            step: 1.0,
            decimals: 0,
            suffix: None,
            disabled: false,
            density: Density::Default,
            on_change: Rc::new(on_change),
        }
    }

    #[must_use]
    pub fn subtitle(mut self, subtitle: impl Into<String>) -> Self {
        self.subtitle = Some(subtitle.into());
        self
    }

    #[must_use]
    pub fn icon(mut self, glyph: Icon) -> Self {
        self.icon = Some(glyph);
        self
    }

    #[must_use]
    pub fn step(mut self, step: f64) -> Self {
        self.step = step.abs().max(1e-6);
        self
    }

    #[must_use]
    pub fn decimals(mut self, decimals: usize) -> Self {
        self.decimals = decimals;
        self
    }

    #[must_use]
    pub fn suffix(mut self, suffix: impl Into<String>) -> Self {
        self.suffix = Some(suffix.into());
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

/// Build a [`SpinRow`] numeric stepper.
pub fn spin_row<M: 'static>(
    theme: &Theme,
    ctx: &mut ViewContext<'_>,
    spec: SpinRow<M>,
) -> Element<M> {
    crate::require_key(spec.key, "spin_row");
    let key = spec.key;
    let s = &theme.scheme;
    let value = if spec.value.is_finite() {
        spec.value
    } else {
        0.0
    };
    let raw_min = if spec.min.is_finite() {
        spec.min
    } else {
        value
    };
    let raw_max = if spec.max.is_finite() {
        spec.max
    } else {
        value
    };
    let (min_bound, max_bound) = if raw_min <= raw_max {
        (raw_min, raw_max)
    } else {
        (raw_max, raw_min)
    };
    let step = if spec.step.is_finite() && spec.step > 0.0 {
        spec.step
    } else {
        1.0
    };
    let clamped = value.clamp(min_bound, max_bound);
    let can_dec = !spec.disabled && clamped > min_bound + 1e-9;
    let can_inc = !spec.disabled && clamped < max_bound - 1e-9;

    let formatted = match &spec.suffix {
        Some(sfx) => format!("{:.prec$}{sfx}", clamped, prec = spec.decimals),
        None => format!("{:.prec$}", clamped, prec = spec.decimals),
    };

    let dec_val = (clamped - step).clamp(min_bound, max_bound);
    let inc_val = (clamped + step).clamp(min_bound, max_bound);
    let on_dec = Rc::clone(&spec.on_change);
    let on_inc = Rc::clone(&spec.on_change);
    let on_key = Rc::clone(&spec.on_change);

    let dec_btn = icon_button(
        theme,
        ctx.widgets(),
        IconButton {
            key: key.child("dec"),
            icon: Icon::Remove,
            size: ButtonSize::S,
            tone: ButtonTone::Text,
            disabled: !can_dec,
            on_click: can_dec.then(|| ClickHandler::new(move || on_dec(dec_val))),
            ..IconButton::default()
        },
    );
    let inc_btn = icon_button(
        theme,
        ctx.widgets(),
        IconButton {
            key: key.child("inc"),
            icon: Icon::Add,
            size: ButtonSize::S,
            tone: ButtonTone::Text,
            disabled: !can_inc,
            on_click: can_inc.then(|| ClickHandler::new(move || on_inc(inc_val))),
            ..IconButton::default()
        },
    );

    let stepper = row()
        .h(spec.density.control())
        .px(2.0)
        .gap(SPACE[0])
        .items_center()
        .rounded(RADII.full)
        .bg(s.surface_container_high)
        .child(dec_btn)
        .child(
            box_()
                .min_w(44.0)
                .px(SPACE[0])
                .items_center()
                .justify_center()
                .child(text(
                    formatted,
                    FontSpec::from(TypeStyle::LABEL_M).tabular(),
                    s.on_surface,
                )),
        )
        .child(inc_btn);

    let mut el = row()
        .id(key)
        .w_full()
        .min_h(spec.density.row_min())
        .px(spec.density.pad_x())
        .py(6.0)
        .gap(SPACE[2])
        .items_center()
        .child_opt(leading_icon(spec.icon, spec.disabled, theme))
        .child(row_title_block(
            spec.title,
            spec.subtitle,
            spec.disabled,
            theme,
        ))
        .child(stepper);

    if !spec.disabled {
        el = el
            .focusable()
            .focus_ring(2.0, s.primary)
            .on_key(move |ev| match ev {
                InputEvent::KeyDown {
                    key: Key::Up | Key::Right,
                    ..
                } if can_inc => Some(on_key(inc_val)),
                InputEvent::KeyDown {
                    key: Key::Down | Key::Left,
                    ..
                } if can_dec => Some(on_key(dec_val)),
                _ => None,
            });
    }
    el
}

// ── EntryRow & PasswordRow ───────────────────────────────────────────────────

/// Shared event handler type for [`EntryRow`] and [`PasswordRow`].
pub type RowEventHandler<M> = Rc<dyn Fn(&InputEvent) -> Option<M>>;

/// Inline text-editing preferences row backed by [`TextInputState`], supporting
/// full selection, clipboard paste/copy, undo/redo, and `:focus-visible` ring.
pub struct EntryRow<'a, M> {
    pub key: NodeKey,
    pub title: String,
    pub placeholder: String,
    pub icon: Option<Icon>,
    pub state: &'a TextInputState,
    pub error: Option<String>,
    pub density: Density,
    pub on_event: RowEventHandler<M>,
}

impl<'a, M> EntryRow<'a, M> {
    pub fn new(
        key: impl Into<NodeKey>,
        title: impl Into<String>,
        state: &'a TextInputState,
        on_event: impl Fn(&InputEvent) -> Option<M> + 'static,
    ) -> Self {
        Self {
            key: key.into(),
            title: title.into(),
            placeholder: String::new(),
            icon: None,
            state,
            error: None,
            density: Density::Default,
            on_event: Rc::new(on_event),
        }
    }

    #[must_use]
    pub fn placeholder(mut self, placeholder: impl Into<String>) -> Self {
        self.placeholder = placeholder.into();
        self
    }

    #[must_use]
    pub fn icon(mut self, glyph: Icon) -> Self {
        self.icon = Some(glyph);
        self
    }

    #[must_use]
    pub fn error(mut self, error: impl Into<String>) -> Self {
        self.error = Some(error.into());
        self
    }

    #[must_use]
    pub fn density(mut self, density: Density) -> Self {
        self.density = density;
        self
    }
}

/// Build an inline [`EntryRow`].
pub fn entry_row<M: 'static>(
    theme: &Theme,
    ctx: &mut ViewContext<'_>,
    spec: EntryRow<'_, M>,
) -> Element<M> {
    crate::require_key(spec.key, "entry_row");
    let key = spec.key;
    let on_event = Rc::clone(&spec.on_event);
    let mut input_spec =
        TextInput::new(key.child("input"), spec.placeholder).on_event(move |ev| on_event(ev));
    if let Some(err) = spec.error {
        input_spec = input_spec.error(err);
    }
    let field = text_input(theme, ctx.interaction, spec.state, input_spec);

    row()
        .id(key)
        .w_full()
        .min_h(spec.density.row_min())
        .px(spec.density.pad_x())
        .py(8.0)
        .gap(SPACE[2])
        .items_center()
        .child_opt(leading_icon(spec.icon, false, theme))
        .child(
            col()
                .flex_1()
                .min_w(0.0)
                .gap(4.0)
                .child(text(
                    spec.title,
                    TypeStyle::LABEL_M,
                    theme.scheme.on_surface_variant,
                ))
                .child(field),
        )
}

#[derive(Debug, Default)]
struct PasswordRevealState {
    revealed: bool,
}

/// Inline secret-editing preferences row with a built-in reveal toggle backed
/// by [`triton_engine::WidgetStateStore`].
pub struct PasswordRow<'a, M> {
    pub key: NodeKey,
    pub title: String,
    pub placeholder: String,
    pub icon: Option<Icon>,
    pub state: &'a TextInputState,
    pub error: Option<String>,
    pub density: Density,
    pub on_event: RowEventHandler<M>,
}

impl<'a, M> PasswordRow<'a, M> {
    pub fn new(
        key: impl Into<NodeKey>,
        title: impl Into<String>,
        state: &'a TextInputState,
        on_event: impl Fn(&InputEvent) -> Option<M> + 'static,
    ) -> Self {
        Self {
            key: key.into(),
            title: title.into(),
            placeholder: String::new(),
            icon: None,
            state,
            error: None,
            density: Density::Default,
            on_event: Rc::new(on_event),
        }
    }

    #[must_use]
    pub fn placeholder(mut self, placeholder: impl Into<String>) -> Self {
        self.placeholder = placeholder.into();
        self
    }

    #[must_use]
    pub fn icon(mut self, glyph: Icon) -> Self {
        self.icon = Some(glyph);
        self
    }

    #[must_use]
    pub fn error(mut self, error: impl Into<String>) -> Self {
        self.error = Some(error.into());
        self
    }

    #[must_use]
    pub fn density(mut self, density: Density) -> Self {
        self.density = density;
        self
    }
}

/// Build an inline [`PasswordRow`] with a widget-local reveal toggle.
pub fn password_row<M: 'static>(
    theme: &Theme,
    ctx: &mut ViewContext<'_>,
    spec: PasswordRow<'_, M>,
) -> Element<M> {
    crate::require_key(spec.key, "password_row");
    let key = spec.key;
    let revealed = ctx.state::<PasswordRevealState>(key).revealed;
    let on_event = Rc::clone(&spec.on_event);

    let reveal_btn = icon_button(
        theme,
        ctx.widgets(),
        IconButton {
            key: key.child("reveal"),
            icon: if revealed {
                Icon::VisibilityOff
            } else {
                Icon::Visibility
            },
            size: ButtonSize::S,
            tone: ButtonTone::Text,
            ..IconButton::default()
        },
    )
    .on_click_local(move |cx| {
        let st = cx.state.get_or_default::<PasswordRevealState>(key);
        st.revealed = !st.revealed;
        cx.mark_dirty();
    });

    // When masked, mirror the exact cursor, selection anchor, and caret blink
    // state onto a dot string so arrow keys and selection remain visible.
    let masked_state = (!revealed).then(|| {
        let dot_len = '•'.len_utf8();
        let val = &spec.state.value;
        let char_count = val.chars().count();
        let cursor_chars = val[..spec.state.cursor.min(val.len())].chars().count();
        let anchor_chars = spec
            .state
            .anchor
            .map(|a| val[..a.min(val.len())].chars().count());
        let mut s = TextInputState::new("•".repeat(char_count));
        s.cursor = cursor_chars * dot_len;
        s.anchor = anchor_chars.map(|c| c * dot_len);
        s.caret_visible = spec.state.caret_visible;
        s.set_sensitive(true);
        s
    });
    let display_state = masked_state.as_ref().unwrap_or(spec.state);

    let mut input_spec =
        TextInput::new(key.child("input"), spec.placeholder).on_event(move |ev| on_event(ev));
    if let Some(err) = spec.error {
        input_spec = input_spec.error(err);
    }
    let field = text_input(theme, ctx.interaction, display_state, input_spec);

    row()
        .id(key)
        .w_full()
        .min_h(spec.density.row_min())
        .px(spec.density.pad_x())
        .py(8.0)
        .gap(SPACE[2])
        .items_center()
        .child_opt(leading_icon(spec.icon.or(Some(Icon::Lock)), false, theme))
        .child(
            col()
                .flex_1()
                .min_w(0.0)
                .gap(4.0)
                .child(text(
                    spec.title,
                    TypeStyle::LABEL_M,
                    theme.scheme.on_surface_variant,
                ))
                .child(
                    row()
                        .w_full()
                        .items_center()
                        .gap(SPACE[0])
                        .child(col().flex_1().min_w(0.0).child(field))
                        .child(reveal_btn),
                ),
        )
}

// ── ExpanderRow ──────────────────────────────────────────────────────────────

#[derive(Debug)]
struct ExpanderState {
    expanded: bool,
}

/// Self-contained inline disclosure row backed by [`triton_engine::WidgetStateStore`],
/// with an animated rotating chevron and indented `surface_container_low` nested
/// child rows.
pub struct ExpanderRow<M> {
    pub key: NodeKey,
    pub title: String,
    pub subtitle: Option<String>,
    pub icon: Option<Icon>,
    pub default_expanded: bool,
    pub disabled: bool,
    pub density: Density,
    pub children: Vec<Element<M>>,
    pub nested_fill: Option<ListFill>,
}

impl<M> ExpanderRow<M> {
    pub fn new(key: impl Into<NodeKey>, title: impl Into<String>) -> Self {
        Self {
            key: key.into(),
            title: title.into(),
            subtitle: None,
            icon: None,
            default_expanded: false,
            disabled: false,
            density: Density::Default,
            children: Vec::new(),
            nested_fill: None,
        }
    }

    #[must_use]
    pub fn subtitle(mut self, subtitle: impl Into<String>) -> Self {
        self.subtitle = Some(subtitle.into());
        self
    }

    #[must_use]
    pub fn icon(mut self, glyph: Icon) -> Self {
        self.icon = Some(glyph);
        self
    }

    #[must_use]
    pub fn default_expanded(mut self, expanded: bool) -> Self {
        self.default_expanded = expanded;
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

    #[must_use]
    pub fn child(mut self, row_el: Element<M>) -> Self {
        self.children.push(row_el);
        self
    }

    #[must_use]
    pub fn children(mut self, rows: Vec<Element<M>>) -> Self {
        self.children = rows;
        self
    }

    #[must_use]
    pub fn fill(mut self, fill: ListFill) -> Self {
        self.nested_fill = Some(fill);
        self
    }
}

/// Build an [`ExpanderRow`] whose open/close state lives entirely in engine
/// widget-local state (`WidgetStateStore`).
pub fn expander_row<M: 'static>(
    theme: &Theme,
    ctx: &mut ViewContext<'_>,
    spec: ExpanderRow<M>,
) -> Element<M> {
    crate::require_key(spec.key, "expander_row");
    let key = spec.key;
    let s = &theme.scheme;
    let default_open = spec.default_expanded;
    let expanded = ctx
        .state_or(key, || ExpanderState {
            expanded: default_open,
        })
        .expanded;

    let chevron_angle = ctx.anim.spring(
        key.child("chevron"),
        if expanded { std::f32::consts::PI } else { 0.0 },
        Spring::SPATIAL_FAST,
    );

    let chevron = box_()
        .size(SIZE.icon_l, SIZE.icon_l)
        .items_center()
        .justify_center()
        .transform(SubtreeTransform::rotation(chevron_angle))
        .child(icon(
            Icon::ExpandMore,
            IconStyle::Outlined,
            SIZE.icon_m,
            s.on_surface_variant,
        ));

    let mut header = row()
        .id(key.child("header"))
        .w_full()
        .min_h(spec.density.row_min())
        .px(spec.density.pad_x())
        .py(6.0)
        .gap(SPACE[2])
        .items_center()
        .semantic_role("button")
        .semantic_expanded(expanded)
        .child_opt(leading_icon(spec.icon, spec.disabled, theme))
        .child(row_title_block(
            spec.title,
            spec.subtitle,
            spec.disabled,
            theme,
        ))
        .child(chevron);

    if spec.disabled {
        header = header.cursor(CursorShape::NotAllowed);
    } else {
        header = header
            .cursor(CursorShape::Pointer)
            .state_layers(Color::TRANSPARENT, s.on_surface)
            .focusable()
            .focus_ring(2.0, s.primary)
            .press_scale(PRESS_SCALE)
            .on_click_local(move |cx| {
                let st = cx.state.get_or_insert_with(key, || ExpanderState {
                    expanded: default_open,
                });
                st.expanded = !st.expanded;
                cx.mark_dirty();
            })
            .on_key_local(move |ev, cx| {
                if matches!(
                    ev,
                    InputEvent::KeyDown {
                        key: Key::Enter | Key::Space,
                        ..
                    }
                ) {
                    let st = cx.state.get_or_insert_with(key, || ExpanderState {
                        expanded: default_open,
                    });
                    st.expanded = !st.expanded;
                    cx.mark_dirty();
                    true
                } else {
                    false
                }
            });
    }

    let disclosure = ctx.anim.presence(
        key.child("disclosure"),
        expanded && !spec.children.is_empty(),
        Spring::SPATIAL_FAST,
        Spring::SPATIAL_FAST,
    );

    let nested_row_fill = match spec.nested_fill {
        Some(ListFill::Veil) => theme.veil(),
        Some(ListFill::Raised) => s.surface_container_high,
        Some(ListFill::Container) | None => s.surface_container_low,
    };

    let nested = (disclosure.mounted && !spec.children.is_empty()).then(|| {
        let count = spec.children.len();
        let nested_rows = spec.children.into_iter().enumerate().map(|(i, mut r)| {
            r.visual.radii = Corners(list_corners(i, count));
            r = r.smoothing(CORNER_SMOOTHING);
            if r.visual.fill.is_none() {
                r.visual.fill = Some(nested_row_fill);
            }
            r
        });
        let p = disclosure.progress.clamp(0.0, 1.0);
        let slide_y = if ctx.anim.reduce_motion() {
            0.0
        } else {
            (1.0 - p) * -8.0
        };
        col()
            .id(key.child("disclosure"))
            .w_full()
            .clip()
            .transform(SubtreeTransform::translation(0.0, slide_y).with_opacity(p.max(0.02)))
            .p(Edges::new(
                0.0,
                spec.density.pad_x(),
                SPACE[2],
                spec.density.pad_x() + SPACE[3],
            ))
            .gap(GROUP_GAP_PX)
            .children(nested_rows)
    });

    col().id(key).w_full().child(header).child_opt(nested)
}
