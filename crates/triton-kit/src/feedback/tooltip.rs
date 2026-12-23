//! Engine-anchored `Material::Glass` tooltip with delayed first hover and
//! instant `0ms` handoff across adjacent controls.

use std::time::{Duration, Instant};

use crate::Theme;
use crate::surface::panel;
use triton_design::material::Material;
use triton_design::shape::{RADII, SPACE};
use triton_design::typography::TypeStyle;
use triton_engine::ViewContext;
use triton_engine::ui::{Element, NodeKey, OverlayAnchor, OverlayPlacement, OverlaySpec, Shortcut};
use triton_engine::ui::{box_, row, text};

/// Delay before the first tooltip appears when entering a cold control.
pub const TOOLTIP_OPEN_DELAY: Duration = Duration::from_millis(450);
/// Window after leaving one tooltip where hovering another opens in `0ms`.
pub const TOOLTIP_HANDOFF_WINDOW: Duration = Duration::from_millis(300);

#[derive(Debug, Default)]
struct TooltipGlobalClock {
    /// Timestamp when the most recently visible tooltip closed.
    last_closed: Option<Instant>,
    /// Key of the currently active tooltip, if any.
    active_key: Option<NodeKey>,
}

impl TooltipGlobalClock {
    fn is_warm(&self, key: NodeKey, now: Instant) -> bool {
        self.active_key.is_some_and(|k| k != key)
            || self
                .last_closed
                .is_some_and(|t| now.saturating_duration_since(t) <= TOOLTIP_HANDOFF_WINDOW)
    }

    fn mark_closed(&mut self, key: NodeKey, now: Instant) {
        self.last_closed = Some(now);
        if self.active_key == Some(key) {
            self.active_key = None;
        }
    }
}

#[derive(Debug, Default)]
struct TooltipItemState {
    hover_since: Option<Instant>,
    open: bool,
}

fn tooltip_clock_key() -> NodeKey {
    NodeKey::named("triton-kit::tooltip-clock")
}

/// Content and placement of an engine-anchored [`Tooltip`].
#[derive(Debug, Clone)]
pub struct Tooltip {
    pub label: String,
    /// Optional keyboard shortcut hint rendered in `Google Sans Flex` (no monospace).
    pub shortcut: Option<String>,
    pub placement: OverlayPlacement,
}

impl Tooltip {
    pub fn new(label: impl Into<String>) -> Self {
        Self {
            label: label.into(),
            shortcut: None,
            placement: OverlayPlacement::TopCenter,
        }
    }

    #[must_use]
    pub fn shortcut(mut self, shortcut: impl Into<String>) -> Self {
        self.shortcut = Some(shortcut.into());
        self
    }

    #[must_use]
    pub fn shortcut_spec(mut self, shortcut: Shortcut) -> Self {
        self.shortcut = Some(shortcut.display_label());
        self
    }

    #[must_use]
    pub fn placement(mut self, placement: OverlayPlacement) -> Self {
        self.placement = placement;
        self
    }
}

/// Attach a `Material::Glass` [`Tooltip`] to `host` via the engine's anchored
/// overlay portal (`OverlayLayer::Tooltip`).
///
/// - First hover waits [`TOOLTIP_OPEN_DELAY`] (`450ms`) so incidental pointer
///   travel never flashes tooltips.
/// - Moving to another tooltipped control within [`TOOLTIP_HANDOFF_WINDOW`]
///   (`300ms`) opens immediately (`0ms` handoff).
/// - Keyboard `:focus-visible` opens immediately for discoverability.
pub fn with_tooltip<M: 'static>(
    host: Element<M>,
    key: impl Into<NodeKey>,
    spec: Tooltip,
    theme: &Theme,
    ctx: &mut ViewContext<'_>,
) -> Element<M> {
    let key = key.into();
    let now = ctx.now;
    let hovered = ctx.interaction.is_hovered(key);
    let focus_visible = ctx.interaction.is_focus_visible(key);

    let clock_key = tooltip_clock_key();
    let (warm_handoff, active_other) = {
        let clock = ctx.state::<TooltipGlobalClock>(clock_key);
        (clock.is_warm(key, now), clock.active_key)
    };

    let (open, just_closed, wake_at) = {
        let st = ctx.state::<TooltipItemState>(key);
        let mut closed_now = false;
        let mut next_wake = None;
        if focus_visible {
            st.open = true;
            st.hover_since = Some(now);
        } else if hovered {
            let start = *st.hover_since.get_or_insert(now);
            let elapsed = now.saturating_duration_since(start);
            if warm_handoff || elapsed >= TOOLTIP_OPEN_DELAY {
                st.open = true;
            } else {
                next_wake = Some(start + TOOLTIP_OPEN_DELAY);
            }
        } else {
            if st.open {
                st.open = false;
                closed_now = true;
            }
            st.hover_since = None;
        }
        (st.open, closed_now, next_wake)
    };

    if let Some(deadline) = wake_at {
        ctx.schedule_redraw_at(deadline);
    }

    if just_closed {
        ctx.state::<TooltipGlobalClock>(clock_key)
            .mark_closed(key, now);
    }

    if open && active_other != Some(key) {
        ctx.state::<TooltipGlobalClock>(clock_key).active_key = Some(key);
    }

    let mut host = host;
    if host.key.is_none() {
        host = host.id(key);
    }
    if host.handlers.on_hover_local.is_none() {
        host = host.on_hover_local(move |is_hovered, cx| {
            let now = cx.now();
            if is_hovered {
                let warm = cx
                    .state
                    .peek::<TooltipGlobalClock>(clock_key)
                    .is_some_and(|c| c.is_warm(key, now));
                let st = cx.state.get_or_default::<TooltipItemState>(key);
                st.hover_since = Some(now);
                if warm {
                    st.open = true;
                    cx.mark_dirty();
                } else {
                    cx.schedule_redraw(TOOLTIP_OPEN_DELAY);
                }
            } else {
                let was_open = {
                    let st = cx.state.get_or_default::<TooltipItemState>(key);
                    let open_prev = st.open;
                    st.open = false;
                    st.hover_since = None;
                    open_prev
                };
                if was_open {
                    cx.state
                        .get_or_default::<TooltipGlobalClock>(clock_key)
                        .mark_closed(key, now);
                    cx.mark_dirty();
                }
            }
        });
    }

    if !open {
        return host;
    }

    let s = &theme.scheme;
    let pill = panel(Material::Glass, RADII.full, theme)
        .px(12.0)
        .py(6.0)
        .child(
            row()
                .items_center()
                .gap(SPACE[1])
                .child(text(spec.label, TypeStyle::BODY_S, s.on_surface))
                .child_opt(spec.shortcut.map(|sc| {
                    box_()
                        .h(18.0)
                        .px(6.0)
                        .rounded(RADII.full)
                        .bg(theme.veil())
                        .items_center()
                        .justify_center()
                        .child(text(sc, TypeStyle::LABEL_S, s.on_surface_variant))
                })),
        );

    let mut overlay = OverlaySpec::tooltip(pill);
    overlay.anchor = OverlayAnchor::Trigger {
        placement: spec.placement,
        offset: 6.0,
        viewport_margin: 8.0,
    };
    host.portal(overlay)
}
