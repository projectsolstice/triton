//! Standardized empty, welcome, and error [`StatusPage`].

use crate::Theme;
use triton_design::icon::{Icon, IconStyle};
use triton_design::shape::{CORNER_SMOOTHING, RADII, SIZE, SPACE};
use triton_design::typography::TypeStyle;
use triton_engine::style::Edges;
use triton_engine::ui::{Element, box_, col, icon, row, text};

/// Visual tone of a [`StatusPage`]'s icon badge.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum StatusTone {
    #[default]
    Neutral,
    Accent,
    Error,
}

/// Libadwaita-class `AdwStatusPage` for empty, welcome, and error pages.
#[derive(Debug)]
pub struct StatusPage<M> {
    pub icon: Option<Icon>,
    pub tone: StatusTone,
    pub title: String,
    pub description: Option<String>,
    pub actions: Vec<Element<M>>,
    pub compact: bool,
}

impl<M> StatusPage<M> {
    pub fn new(title: impl Into<String>) -> Self {
        Self {
            icon: None,
            tone: StatusTone::Neutral,
            title: title.into(),
            description: None,
            actions: Vec::new(),
            compact: false,
        }
    }

    #[must_use]
    pub fn icon(mut self, glyph: Icon) -> Self {
        self.icon = Some(glyph);
        self
    }

    #[must_use]
    pub fn tone(mut self, tone: StatusTone) -> Self {
        self.tone = tone;
        self
    }

    #[must_use]
    pub fn description(mut self, description: impl Into<String>) -> Self {
        self.description = Some(description.into());
        self
    }

    #[must_use]
    pub fn action(mut self, action: Element<M>) -> Self {
        self.actions.push(action);
        self
    }

    #[must_use]
    pub fn actions(mut self, actions: Vec<Element<M>>) -> Self {
        self.actions = actions;
        self
    }

    /// Use tighter spacing, smaller badge/icon, and compact typography suitable
    /// for popouts and constrained containers.
    #[must_use]
    pub fn compact(mut self, compact: bool) -> Self {
        self.compact = compact;
        self
    }
}

/// Build a centered [`StatusPage`] (icon container, `Jost` heading, concise
/// description, and optional primary/tonal actions).
pub fn status_page<M>(theme: &Theme, spec: StatusPage<M>) -> Element<M> {
    let s = &theme.scheme;
    let (badge_bg, badge_ink) = match spec.tone {
        StatusTone::Neutral => (s.surface_container_high, s.on_surface_variant),
        StatusTone::Accent => (s.primary_container, s.on_primary_container),
        StatusTone::Error => (s.error_container, s.on_error_container),
    };

    let (badge_size, badge_radius, icon_size, pad, gap, title_style, desc_style, desc_max_w) =
        if spec.compact {
            (
                40.0,
                RADII.md,
                SIZE.icon_m,
                SPACE[2],
                SPACE[1],
                TypeStyle::TITLE_M,
                TypeStyle::BODY_S,
                280.0,
            )
        } else {
            (
                56.0,
                RADII.lg,
                SIZE.icon_xl,
                SPACE[5],
                SPACE[2],
                TypeStyle::HEADLINE_M,
                TypeStyle::BODY_M,
                380.0,
            )
        };

    let icon_badge = spec.icon.map(|glyph| {
        box_()
            .size(badge_size, badge_size)
            .rounded(badge_radius)
            .smoothing(CORNER_SMOOTHING)
            .bg(badge_bg)
            .items_center()
            .justify_center()
            .child(icon(glyph, IconStyle::Outlined, icon_size, badge_ink))
    });

    let actions_row = (!spec.actions.is_empty()).then(|| {
        row()
            .p(Edges::new(SPACE[1], 0.0, 0.0, 0.0))
            .gap(SPACE[1])
            .items_center()
            .justify_center()
            .children(spec.actions)
    });

    col()
        .w_full()
        .flex_1()
        .p(Edges::all(pad))
        .items_center()
        .justify_center()
        .gap(gap)
        .child_opt(icon_badge)
        .child(
            text(spec.title, title_style, s.on_surface)
                .text_align(triton_engine::TextAlign::Center),
        )
        .child_opt(spec.description.map(|desc| {
            col().max_w(desc_max_w).items_center().child(
                text(desc, desc_style, s.on_surface_variant)
                    .text_wrap()
                    .text_align(triton_engine::TextAlign::Center),
            )
        }))
        .child_opt(actions_row)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Instant;
    use triton_engine::ui::{InteractionState, LayoutTree, WidgetStateStore};
    use triton_engine::{Animator, ImageStore, TextEngine, ViewContext};

    #[test]
    fn status_page_compact_uses_smaller_badge_and_spacing() {
        let theme = Theme::dark();
        let mut text_engine = TextEngine::new();
        let mut anim = Animator::new();
        let mut state = WidgetStateStore::new();
        let interaction = InteractionState::default();
        let images = ImageStore::new();
        let mut layout = LayoutTree::new();
        let mut draw_list = triton_engine::draw::DrawList::default();
        let now = Instant::now();

        let regular_spec = StatusPage::<()>::new("No notifications")
            .icon(Icon::Notifications)
            .description("You're all caught up.");
        let compact_spec = StatusPage::<()>::new("No notifications")
            .icon(Icon::Notifications)
            .description("You're all caught up.")
            .compact(true);
        assert!(!regular_spec.compact);
        assert!(compact_spec.compact);

        let mut measure = |spec: StatusPage<()>,
                           state: &mut WidgetStateStore,
                           layout: &mut LayoutTree| {
            let mut ctx = ViewContext {
                now,
                logical_size: (360, 400),
                scale: 1.0,
                window_focused: true,
                window_tiled: false,
                window_fullscreen: false,
                window_maximized: false,
                interaction: &interaction,
                state,
                scope: None,
                text: &mut text_engine,
                anim: &mut anim,
                images: &images,
            };
            let el = status_page(&theme, spec);
            draw_list = triton_engine::draw::DrawList::default();
            let frame = layout.layout_and_paint(el, (Some(360.0), None), &mut ctx, &mut draw_list);
            frame.content_size.1
        };

        let regular_h = measure(regular_spec, &mut state, &mut layout);
        let compact_h = measure(compact_spec, &mut state, &mut layout);
        assert!(
            compact_h < regular_h,
            "compact StatusPage ({compact_h}) should be shorter than regular ({regular_h})"
        );
    }
}
