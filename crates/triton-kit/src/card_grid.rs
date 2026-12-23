//! Responsive collection cards with concentric radii, 1px directional top
//! specular rim lighting, subtle inset media outlines, and progressive
//! disclosure on hover (Phase 2/3 Balanced Futura Desktop).
//!
//! Designed for VM galleries, wallpaper pickers, file collections, and
//! studio showcases: calm at rest, revealing a frosted `Material::Glass`
//! quick-action pill only when hovered or keyboard-focused.

use crate::Theme;
use crate::surface::panel;
use crate::theme::StateLayerExt;
use triton_design::color::Color;
use triton_design::icon::{Icon, IconStyle};
use triton_design::material::{self, Material};
use triton_design::motion::PRESS_SCALE;
use triton_design::shape::{CORNER_SMOOTHING, RADII, SIZE, SPACE, nested};
use triton_design::typography::TypeStyle;
use triton_engine::style::{Edges, FontSpec};
use triton_engine::ui::{
    ClickHandler, CursorShape, Element, InputEvent, Key, NodeKey, box_, col, icon, row, text,
};
use triton_engine::{SizeClass, ViewContext};

/// Inset padding around a card's preview frame (`outer 16px - inset 6px = 10px`
/// concentric inner preview radius).
const PREVIEW_INSET_PX: f32 = 6.0;
const DEFAULT_PREVIEW_HEIGHT: f32 = 112.0;

/// One item in a [`CardGrid`].
pub struct CollectionCard<M> {
    pub key: NodeKey,
    pub title: String,
    pub subtitle: Option<String>,
    /// Optional concise tabular metadata shown on the footer row (e.g. `"4 vCPU · 8 GB"`).
    pub meta: Option<String>,
    /// Optional status pill or badge placed on the footer trailing edge.
    pub badge: Option<Element<M>>,
    /// Custom preview artwork inside the concentric inset media frame.
    /// When `None`, renders a calm tonal emblem plate using `preview_icon`.
    pub preview: Option<Element<M>>,
    pub preview_icon: Option<Icon>,
    /// Optional accent tint for the emblem plate (defaults to `surface_container_low`).
    pub preview_tint: Option<Color>,
    pub preview_height: f32,
    /// Quick action buttons revealed in a frosted `Material::Glass` pill on
    /// card hover or keyboard focus (progressive disclosure — quiet at rest).
    pub hover_actions: Vec<Element<M>>,
    /// Keep `hover_actions` visible even when not hovered (e.g. while an
    /// anchored popover menu inside the pill is open).
    pub keep_actions_visible: bool,
    pub selected: bool,
    pub on_click: Option<ClickHandler<M>>,
}

impl<M> CollectionCard<M> {
    pub fn new(key: impl Into<NodeKey>, title: impl Into<String>) -> Self {
        Self {
            key: key.into(),
            title: title.into(),
            subtitle: None,
            meta: None,
            badge: None,
            preview: None,
            preview_icon: None,
            preview_tint: None,
            preview_height: DEFAULT_PREVIEW_HEIGHT,
            hover_actions: Vec::new(),
            keep_actions_visible: false,
            selected: false,
            on_click: None,
        }
    }

    #[must_use]
    pub fn subtitle(mut self, subtitle: impl Into<String>) -> Self {
        self.subtitle = Some(subtitle.into());
        self
    }

    #[must_use]
    pub fn meta(mut self, meta: impl Into<String>) -> Self {
        self.meta = Some(meta.into());
        self
    }

    #[must_use]
    pub fn badge(mut self, badge: Element<M>) -> Self {
        self.badge = Some(badge);
        self
    }

    #[must_use]
    pub fn preview(mut self, preview: Element<M>) -> Self {
        self.preview = Some(preview);
        self
    }

    #[must_use]
    pub fn preview_icon(mut self, glyph: Icon) -> Self {
        self.preview_icon = Some(glyph);
        self
    }

    #[must_use]
    pub fn preview_tint(mut self, tint: Color) -> Self {
        self.preview_tint = Some(tint);
        self
    }

    #[must_use]
    pub fn preview_height(mut self, height: f32) -> Self {
        self.preview_height = height.max(64.0);
        self
    }

    #[must_use]
    pub fn hover_action(mut self, action: Element<M>) -> Self {
        self.hover_actions.push(action);
        self
    }

    #[must_use]
    pub fn keep_actions_visible(mut self, keep: bool) -> Self {
        self.keep_actions_visible = keep;
        self
    }

    #[must_use]
    pub fn selected(mut self, selected: bool) -> Self {
        self.selected = selected;
        self
    }

    #[must_use]
    pub fn on_click(mut self, handler: impl Into<ClickHandler<M>>) -> Self {
        self.on_click = Some(handler.into());
        self
    }
}

/// Build one [`CollectionCard`] with concentric radii, 1px top specular rim,
/// inset media outline, and hover-revealed frosted `Glass` quick-action pill.
pub fn collection_card<M: 'static>(
    theme: &Theme,
    ctx: &ViewContext<'_>,
    spec: CollectionCard<M>,
) -> Element<M> {
    crate::require_key(spec.key, "collection_card");
    let s = &theme.scheme;
    let outer_r = RADII.md;
    let inner_r = nested(outer_r, PREVIEW_INSET_PX);
    let fill = if spec.selected {
        s.secondary_container
    } else {
        s.surface_container
    };
    let title_ink = if spec.selected {
        s.on_secondary_container
    } else {
        s.on_surface
    };
    let sub_ink = if spec.selected {
        s.on_secondary_container.with_alpha(0.76)
    } else {
        s.on_surface_variant
    };

    let revealed = !spec.hover_actions.is_empty()
        && (spec.keep_actions_visible
            || ctx.interaction.is_hovered_within(spec.key)
            || ctx.interaction.is_focused_within(spec.key));

    let preview_plate = if let Some(custom) = spec.preview {
        custom
    } else {
        let plate_bg = spec.preview_tint.unwrap_or(s.surface_container_low);
        let glyph = spec.preview_icon.unwrap_or(Icon::GridView);
        let glyph_ink = if spec.selected {
            s.primary
        } else {
            s.on_surface_variant
        };
        box_()
            .w_full()
            .h_full()
            .bg(plate_bg)
            .items_center()
            .justify_center()
            .child(icon(glyph, IconStyle::Outlined, SIZE.icon_xl, glyph_ink))
    };

    let mut preview_box = box_()
        .w_full()
        .h(spec.preview_height)
        .rounded(inner_r)
        .smoothing(CORNER_SMOOTHING)
        .border(1.0, material::border(theme.variant))
        .clip()
        .child(preview_plate);

    if revealed {
        let pill = panel(Material::Glass, RADII.full, theme)
            .id(spec.key.child("quick-actions"))
            .p(Edges::xy(SPACE[0], 2.0))
            .child(row().items_center().gap(2.0).children(spec.hover_actions));
        preview_box = preview_box.child(
            row()
                .absolute()
                .inset_all(0.0)
                .p(Edges::all(SPACE[1]))
                .justify_end()
                .items_start()
                .child(pill),
        );
    }

    let footer =
        (spec.meta.is_some() || spec.badge.is_some()).then(|| {
            row()
                .w_full()
                .items_center()
                .justify_between()
                .gap(SPACE[1])
                .child(row().flex_1().min_w(0.0).child_opt(spec.meta.map(|m| {
                    text(m, FontSpec::from(TypeStyle::BODY_S).tabular(), sub_ink).truncate()
                })))
                .child_opt(spec.badge)
        });

    let body = col()
        .w_full()
        .p(Edges::new(SPACE[1], SPACE[2], SPACE[2], SPACE[2]))
        .gap(SPACE[0])
        .child(text(spec.title.clone(), TypeStyle::LABEL_L, title_ink).truncate())
        .child_opt(
            spec.subtitle
                .map(|sub| text(sub, TypeStyle::BODY_S, sub_ink).truncate()),
        )
        .child_opt(footer);

    let mut card_el = col()
        .id(spec.key)
        .semantic_role("group")
        .semantic_label(spec.title)
        .w_full()
        .min_w(0.0)
        .rounded(outer_r)
        .smoothing(CORNER_SMOOTHING)
        .bg(fill)
        .top_highlight(material::surface_rim(theme.variant))
        .shadow(material::card_shadow(theme.variant))
        .p(Edges::new(
            PREVIEW_INSET_PX,
            PREVIEW_INSET_PX,
            0.0,
            PREVIEW_INSET_PX,
        ))
        .child(preview_box)
        .child(body);

    if spec.selected {
        card_el = card_el.border(1.0, s.primary.with_alpha(0.45));
    }

    if let Some(click) = spec.on_click {
        let on_key = click.clone();
        card_el = card_el
            .state_layers(fill, title_ink)
            .press_scale(PRESS_SCALE)
            .cursor(CursorShape::Pointer)
            .focusable()
            .focus_ring(2.0, s.primary)
            .on_click(click)
            .on_key(move |ev| match ev {
                InputEvent::KeyDown {
                    key: Key::Enter | Key::Space,
                    ..
                } => Some(on_key.call()),
                _ => None,
            });
    }

    card_el
}

// ── CardGrid ─────────────────────────────────────────────────────────────────

/// Responsive multi-column grid of [`CollectionCard`]s.
///
/// Automatically adapts column count to [`SizeClass`] (`1` on `Compact`, `2` on
/// `Medium`, `3` on `Expanded`) unless overridden via [`CardGrid::columns`].
pub struct CardGrid<M> {
    pub key: NodeKey,
    pub cards: Vec<CollectionCard<M>>,
    /// Explicit column override (`None` = responsive 1 / 2 / 3 by `SizeClass`).
    pub columns: Option<usize>,
    pub gap: f32,
}

impl<M> CardGrid<M> {
    pub fn new(key: impl Into<NodeKey>, cards: Vec<CollectionCard<M>>) -> Self {
        Self {
            key: key.into(),
            cards,
            columns: None,
            gap: SPACE[2], // 12px
        }
    }

    #[must_use]
    pub fn columns(mut self, columns: usize) -> Self {
        self.columns = Some(columns.max(1));
        self
    }

    #[must_use]
    pub fn gap(mut self, gap: f32) -> Self {
        self.gap = gap;
        self
    }
}

/// Build a responsive [`CardGrid`].
pub fn card_grid<M: 'static>(
    theme: &Theme,
    ctx: &ViewContext<'_>,
    spec: CardGrid<M>,
) -> Element<M> {
    crate::require_key(spec.key, "card_grid");
    let cols = spec
        .columns
        .unwrap_or(match ctx.size_class() {
            SizeClass::Compact => 1,
            SizeClass::Medium => 2,
            SizeClass::Expanded => 3,
        })
        .max(1);

    let mut rows_out = Vec::new();
    let mut iter = spec.cards.into_iter().peekable();
    while iter.peek().is_some() {
        let mut line = row().w_full().gap(spec.gap).items_stretch();
        let mut count = 0usize;
        for _ in 0..cols {
            if let Some(card) = iter.next() {
                line = line.child(
                    col()
                        .flex_1()
                        .min_w(0.0)
                        .child(collection_card(theme, ctx, card)),
                );
                count += 1;
            }
        }
        // Keep trailing incomplete rows aligned to the exact same column width.
        for _ in count..cols {
            line = line.child(box_().flex_1().min_w(0.0));
        }
        rows_out.push(line);
    }

    col().id(spec.key).w_full().gap(spec.gap).children(rows_out)
}
