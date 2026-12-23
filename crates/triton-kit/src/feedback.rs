//! Feedback, overlays & boolean controls (Phase 2 · #108):
//! - [`Tooltip`] / [`with_tooltip`]: engine-anchored `Material::Glass` pill with
//!   delayed first hover, `0ms` instant handoff across adjacent controls, and
//!   optional `Google Sans Flex` shortcut badge.
//! - [`Checkbox`] / [`checkbox`] & [`CheckRow`] / [`check_row`]: multi-select
//!   and deferred-save boolean control with M3E check animation.
//! - [`StatusPage`] / [`status_page`]: standardized empty / welcome / error page.
//! - [`ToastQueue`] / [`Toast`] / [`toast_overlay`]: managed non-blocking
//!   `Material::Glass` toast queue with hover-pause, auto-dismiss, and inline action.
//! - [`AlertDialog`] / [`Dialog`] / [`with_alert_dialog`] / [`with_dialog`]:
//!   managed `Material::Thick` modals over the engine portal with focus trap,
//!   `Esc` dismissal, and enforced accent restraint.

use std::collections::{HashSet, VecDeque};
use std::time::{Duration, Instant};

use crate::surface::{DialogCard, dialog_card, panel};
use crate::theme::StateLayerExt;
use crate::{Button, ButtonSize, ButtonTone, IconButton, Theme, button, icon_button};
use triton_design::color::{Color, STATE_LAYER};
use triton_design::icon::{Icon, IconStyle};
use triton_design::material::Material;
use triton_design::motion::{PRESS_SCALE, Spring};
use triton_design::shape::{CORNER_SMOOTHING, Density, RADII, SIZE, SPACE};
use triton_design::typography::TypeStyle;
use triton_engine::style::Edges;
use triton_engine::ui::{
    ClickHandler, CursorShape, Element, InputEvent, Key, NodeKey, OverlayAlign, OverlayAnchor,
    OverlayPlacement, OverlaySpec, Shortcut, box_, col, icon, row, text,
};
use triton_engine::{ViewContext, WidgetContext};

// ── Tooltip ──────────────────────────────────────────────────────────────────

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
        let warm = clock.active_key.is_some_and(|k| k != key)
            || clock
                .last_closed
                .is_some_and(|t| now.saturating_duration_since(t) <= TOOLTIP_HANDOFF_WINDOW);
        (warm, clock.active_key)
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
        let clock = ctx.state::<TooltipGlobalClock>(clock_key);
        clock.last_closed = Some(now);
        if clock.active_key == Some(key) {
            clock.active_key = None;
        }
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
                let clock = cx.state.peek::<TooltipGlobalClock>(clock_key);
                let warm = clock.is_some_and(|c| {
                    c.active_key.is_some_and(|k| k != key)
                        || c.last_closed.is_some_and(|t| {
                            now.saturating_duration_since(t) <= TOOLTIP_HANDOFF_WINDOW
                        })
                });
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
                    let clock = cx.state.get_or_default::<TooltipGlobalClock>(clock_key);
                    clock.last_closed = Some(now);
                    if clock.active_key == Some(key) {
                        clock.active_key = None;
                    }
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

// ── Checkbox & CheckRow ──────────────────────────────────────────────────────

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

/// Material 3 Futura [`Checkbox`] (18×18px rounded squircle inside a 28×28px
/// hit target) with animated check/indeterminate mark, hover/press halo, and
/// keyboard focus + Enter/Space toggle.
pub fn checkbox<M: 'static>(
    spec: Checkbox,
    theme: &Theme,
    ctx: WidgetContext<'_>,
    on_toggle: impl Fn() -> M + Clone + 'static,
) -> Element<M> {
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

    let mut el = box_()
        .id(key)
        .size(SIZE.hit_min, SIZE.hit_min)
        .flex_shrink(0.0)
        .items_center()
        .justify_center()
        .child_opt(halo)
        .child(inner_box);

    if disabled {
        el = el.cursor(CursorShape::NotAllowed);
    } else {
        let on_key_toggle = on_toggle.clone();
        el = el
            .cursor(CursorShape::Pointer)
            .press_scale(PRESS_SCALE)
            .focusable()
            .focus_ring(2.0, s.primary)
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

    let cb_toggle = spec.on_toggle.clone();
    let cb = checkbox(
        Checkbox {
            key: spec.key.child("box"),
            state: spec.state,
            disabled: spec.disabled,
        },
        theme,
        ctx,
        move || cb_toggle.call(),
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

// ── StatusPage ───────────────────────────────────────────────────────────────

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

// ── ToastOverlay & ToastQueue ────────────────────────────────────────────────

/// Default auto-dismiss duration for a [`Toast`].
pub const TOAST_DEFAULT_TIMEOUT: Duration = Duration::from_secs(4);

/// One non-blocking toast notification in a [`ToastQueue`].
#[derive(Debug)]
pub struct Toast<M> {
    pub id: u64,
    pub message: String,
    pub icon: Option<Icon>,
    pub tone: StatusTone,
    pub action_label: Option<String>,
    pub on_action: Option<ClickHandler<M>>,
    pub timeout: Duration,
    created_at: Instant,
    remaining: Duration,
    paused: bool,
}

impl<M> Toast<M> {
    pub fn new(message: impl Into<String>, now: Instant) -> Self {
        Self {
            id: 0,
            message: message.into(),
            icon: None,
            tone: StatusTone::Accent,
            action_label: None,
            on_action: None,
            timeout: TOAST_DEFAULT_TIMEOUT,
            created_at: now,
            remaining: TOAST_DEFAULT_TIMEOUT,
            paused: false,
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
    pub fn action(
        mut self,
        label: impl Into<String>,
        on_action: impl Into<ClickHandler<M>>,
    ) -> Self {
        self.action_label = Some(label.into());
        self.on_action = Some(on_action.into());
        self
    }

    #[must_use]
    pub fn timeout(mut self, timeout: Duration) -> Self {
        self.timeout = timeout;
        self.remaining = timeout;
        self
    }
}

/// Managed FIFO toast queue with hover-pause and auto-dismiss.
#[derive(Debug)]
pub struct ToastQueue<M> {
    next_id: u64,
    items: VecDeque<Toast<M>>,
}

impl<M> Default for ToastQueue<M> {
    fn default() -> Self {
        Self::new()
    }
}

impl<M> ToastQueue<M> {
    pub fn new() -> Self {
        Self {
            next_id: 1,
            items: VecDeque::new(),
        }
    }

    /// Enqueue a toast and return its assigned ID, pruning any already-expired
    /// front toasts first so long-running sessions never accumulate stale items.
    pub fn push(&mut self, mut toast: Toast<M>) -> u64 {
        let now = toast.created_at;
        self.tick(now);
        let id = self.next_id;
        self.next_id += 1;
        toast.id = id;
        self.items.push_back(toast);
        id
    }

    /// Dismiss a specific toast by ID, initializing the successor's visible
    /// lifetime at `now` when the front toast is removed.
    pub fn dismiss_at(&mut self, id: u64, now: Instant) -> bool {
        if let Some(pos) = self.items.iter().position(|t| t.id == id) {
            self.items.remove(pos);
            if pos == 0
                && let Some(next) = self.items.front_mut()
            {
                next.created_at = now;
                next.paused = false;
            }
            true
        } else {
            false
        }
    }

    /// Dismiss a specific toast by ID.
    pub fn dismiss(&mut self, id: u64) -> bool {
        self.dismiss_at(id, Instant::now())
    }

    /// Dismiss the currently visible (front) toast, first draining any
    /// already-expired front toasts at `now` so manual dismissal always removes
    /// the visible toast rather than a stale expired entry.
    pub fn dismiss_current_at(&mut self, now: Instant) -> bool {
        self.tick(now);
        if self.items.pop_front().is_some() {
            if let Some(next) = self.items.front_mut() {
                next.created_at = now;
                next.paused = false;
            }
            true
        } else {
            false
        }
    }

    /// Dismiss the currently visible (front) toast.
    pub fn dismiss_current(&mut self) -> bool {
        self.dismiss_current_at(Instant::now())
    }

    /// Currently active (front) toast, if any.
    pub fn current(&self) -> Option<&Toast<M>> {
        self.items.front()
    }

    /// Iterate over queued toasts in FIFO order.
    pub fn iter(&self) -> impl Iterator<Item = &Toast<M>> {
        self.items.iter()
    }

    pub fn is_empty(&self) -> bool {
        self.items.is_empty()
    }

    pub fn len(&self) -> usize {
        self.items.len()
    }

    /// Pause or resume the active toast's auto-dismiss timer (e.g. on pointer hover).
    pub fn set_hovered(&mut self, hovered: bool, now: Instant) {
        if let Some(front) = self.items.front_mut() {
            if hovered && !front.paused {
                let elapsed = now.saturating_duration_since(front.created_at);
                front.remaining = front.remaining.saturating_sub(elapsed);
                front.paused = true;
            } else if !hovered && front.paused {
                front.created_at = now;
                front.paused = false;
            }
        }
    }

    /// Advance timers and drain all expired front toasts whose deadlines have
    /// passed. Returns `true` if at least one toast was removed.
    pub fn tick(&mut self, now: Instant) -> bool {
        let mut removed = false;
        while let Some(front) = self.items.front() {
            if front.paused {
                break;
            }
            let elapsed = now.saturating_duration_since(front.created_at);
            if elapsed < front.remaining {
                break;
            }
            let expire_at = front.created_at + front.remaining;
            self.items.pop_front();
            removed = true;
            if let Some(next) = self.items.front_mut() {
                next.created_at = expire_at;
                next.paused = false;
            }
        }
        removed
    }

    /// Remaining duration until the active toast expires (for scheduling an `AppCommand::ScheduleTimer`).
    pub fn next_deadline(&self, now: Instant) -> Option<Duration> {
        let front = self.items.front()?;
        if front.paused {
            return None;
        }
        let elapsed = now.saturating_duration_since(front.created_at);
        Some(front.remaining.saturating_sub(elapsed))
    }
}

#[derive(Debug, Default)]
struct ToastOverlayLocalState {
    dismissed_ids: HashSet<u64>,
    active_id: Option<u64>,
    shown_at: Option<Instant>,
    remaining: Duration,
    hovered: bool,
}

/// Attach a managed non-blocking `Material::Glass` [`ToastOverlay`] to `host`
/// via the engine's `OverlayLayer::Toast` portal (bottom-center, never steals focus).
///
/// Automatically manages per-toast expiry via one-shot redraw scheduling,
/// pauses the countdown while hovered, promotes the next queued toast
/// immediately on dismissal or expiry, and prunes dismissed IDs as the queue
/// drains.
pub fn with_toast_overlay<M: 'static>(
    host: Element<M>,
    key: impl Into<NodeKey>,
    queue: &ToastQueue<M>,
    on_dismiss: Option<ClickHandler<M>>,
    theme: &Theme,
    ctx: &mut ViewContext<'_>,
) -> Element<M> {
    let key = key.into();
    let now = ctx.now;

    // Prune stale dismissed IDs and locate the first live, non-expired toast,
    // advancing automatically to successors without blocking the queue.
    let active_toast = {
        let st = ctx.state::<ToastOverlayLocalState>(key);
        st.dismissed_ids
            .retain(|id| queue.items.iter().any(|t| t.id == *id));

        let mut picked: Option<&Toast<M>> = None;
        for candidate in queue.iter() {
            if st.dismissed_ids.contains(&candidate.id) {
                continue;
            }
            if st.active_id != Some(candidate.id) {
                st.active_id = Some(candidate.id);
                st.shown_at = Some(now);
                st.remaining = candidate.remaining;
                st.hovered = false;
            }
            let expired = !st.hovered
                && !candidate.paused
                && st
                    .shown_at
                    .is_some_and(|t0| now.saturating_duration_since(t0) >= st.remaining);
            if expired {
                st.dismissed_ids.insert(candidate.id);
                st.active_id = None;
                st.shown_at = None;
                continue;
            }
            picked = Some(candidate);
            break;
        }
        if picked.is_none() {
            st.active_id = None;
            st.shown_at = None;
            st.hovered = false;
        }
        let wake = picked.and_then(|t| {
            if st.hovered || t.paused {
                None
            } else {
                let start = st.shown_at.unwrap_or(now);
                Some(start + st.remaining)
            }
        });
        (picked, wake)
    };

    let host = box_().id(key).w_full().h_full().flex_1().child(host);

    let (Some(toast), wake_at) = active_toast else {
        return host;
    };
    if let Some(deadline) = wake_at {
        ctx.schedule_redraw_at(deadline);
    }

    let toast_id = toast.id;
    let s = &theme.scheme;
    let action_el = match (&toast.action_label, &toast.on_action) {
        (Some(label), Some(handler)) => {
            let h = handler.clone();
            Some(
                button(
                    theme,
                    ctx.widgets(),
                    Button {
                        key: key.child(("action", toast_id)),
                        label: label.clone(),
                        size: ButtonSize::S,
                        tone: ButtonTone::Text,
                        on_click: None,
                        ..Button::default()
                    },
                )
                .on_click_action(move |cx| {
                    let st = cx.state.get_or_default::<ToastOverlayLocalState>(key);
                    st.dismissed_ids.insert(toast_id);
                    st.active_id = None;
                    st.shown_at = None;
                    st.hovered = false;
                    cx.mark_dirty();
                    Some(h.call())
                }),
            )
        }
        _ => None,
    };

    let dismiss_handler = on_dismiss;
    let close_btn = icon_button(
        theme,
        ctx.widgets(),
        IconButton {
            key: key.child(("close", toast_id)),
            icon: Icon::Close,
            size: ButtonSize::S,
            tone: ButtonTone::Text,
            on_click: None,
            ..IconButton::default()
        },
    )
    .cursor(CursorShape::Pointer)
    .on_click_action(move |cx| {
        let st = cx.state.get_or_default::<ToastOverlayLocalState>(key);
        st.dismissed_ids.insert(toast_id);
        st.active_id = None;
        st.shown_at = None;
        st.hovered = false;
        cx.mark_dirty();
        dismiss_handler.as_ref().map(ClickHandler::call)
    });

    let pill = panel(Material::Glass, RADII.full, theme)
        .id(key.child(("pill", toast_id)))
        .px(14.0)
        .py(8.0)
        .input_opaque()
        .on_hover_local(move |hovered, cx| {
            let now = cx.now();
            let st = cx.state.get_or_default::<ToastOverlayLocalState>(key);
            if hovered && !st.hovered {
                if let Some(t0) = st.shown_at {
                    let elapsed = now.saturating_duration_since(t0);
                    st.remaining = st.remaining.saturating_sub(elapsed);
                }
                st.hovered = true;
                cx.mark_dirty();
            } else if !hovered && st.hovered {
                st.hovered = false;
                st.shown_at = Some(now);
                let rem = st.remaining;
                cx.schedule_redraw(rem);
                cx.mark_dirty();
            }
        })
        .child(
            row()
                .items_center()
                .gap(SPACE[2])
                .child_opt(toast.icon.map(|g| {
                    let ink = match toast.tone {
                        StatusTone::Accent => s.primary,
                        StatusTone::Error => s.error,
                        StatusTone::Neutral => s.on_surface_variant,
                    };
                    icon(g, IconStyle::Filled, SIZE.icon_m, ink)
                }))
                .child(text(toast.message.clone(), TypeStyle::BODY_M, s.on_surface))
                .child_opt(action_el)
                .child(close_btn),
        );

    host.portal(OverlaySpec::toast(
        OverlayAlign::Center,
        OverlayAlign::End,
        pill,
    ))
}

/// Query whether the pointer is currently hovering the [`with_toast_overlay`]
/// pill (so apps using a timer can pause auto-dismiss).
pub fn is_toast_hovered(ctx: &ViewContext<'_>, key: impl Into<NodeKey>) -> bool {
    ctx.state
        .peek::<ToastOverlayLocalState>(key.into())
        .is_some_and(|st| st.hovered)
}

// ── Managed Dialog & AlertDialog ─────────────────────────────────────────────

/// One action button in an [`AlertDialog`].
#[derive(Debug)]
pub struct AlertAction<M> {
    pub key: NodeKey,
    pub label: String,
    pub tone: ButtonTone,
    pub on_click: ClickHandler<M>,
}

impl<M> AlertAction<M> {
    pub fn cancel(
        key: impl Into<NodeKey>,
        label: impl Into<String>,
        on_click: impl Into<ClickHandler<M>>,
    ) -> Self {
        Self {
            key: key.into(),
            label: label.into(),
            tone: ButtonTone::Tonal,
            on_click: on_click.into(),
        }
    }

    pub fn primary(
        key: impl Into<NodeKey>,
        label: impl Into<String>,
        on_click: impl Into<ClickHandler<M>>,
    ) -> Self {
        Self {
            key: key.into(),
            label: label.into(),
            tone: ButtonTone::Filled,
            on_click: on_click.into(),
        }
    }

    pub fn destructive(
        key: impl Into<NodeKey>,
        label: impl Into<String>,
        on_click: impl Into<ClickHandler<M>>,
    ) -> Self {
        Self {
            key: key.into(),
            label: label.into(),
            tone: ButtonTone::Destructive,
            on_click: on_click.into(),
        }
    }
}

/// Libadwaita-class `AdwAlertDialog` rendered via the engine's `OverlayLayer::Modal`
/// portal (`Material::Thick` card, scrim, focus trap, `Esc` dismiss, and
/// enforced accent restraint).
#[derive(Debug)]
pub struct AlertDialog<M> {
    pub key: NodeKey,
    pub icon: Option<Icon>,
    pub title: String,
    pub body: Option<String>,
    pub content: Vec<Element<M>>,
    pub actions: Vec<AlertAction<M>>,
    pub width: Option<f32>,
    pub dismiss_on_outside_click: bool,
    pub on_dismiss: Option<ClickHandler<M>>,
}

impl<M> AlertDialog<M> {
    pub fn new(key: impl Into<NodeKey>, title: impl Into<String>) -> Self {
        Self {
            key: key.into(),
            icon: None,
            title: title.into(),
            body: None,
            content: Vec::new(),
            actions: Vec::new(),
            width: None,
            dismiss_on_outside_click: true,
            on_dismiss: None,
        }
    }

    #[must_use]
    pub fn icon(mut self, glyph: Icon) -> Self {
        self.icon = Some(glyph);
        self
    }

    #[must_use]
    pub fn body(mut self, body: impl Into<String>) -> Self {
        self.body = Some(body.into());
        self
    }

    #[must_use]
    pub fn content(mut self, el: Element<M>) -> Self {
        self.content.push(el);
        self
    }

    #[must_use]
    pub fn action(mut self, action: AlertAction<M>) -> Self {
        self.actions.push(action);
        self
    }

    #[must_use]
    pub fn width(mut self, width: f32) -> Self {
        self.width = Some(width);
        self
    }

    #[must_use]
    pub fn dismiss_on_outside_click(mut self, yes: bool) -> Self {
        self.dismiss_on_outside_click = yes;
        self
    }

    #[must_use]
    pub fn on_dismiss(mut self, handler: impl Into<ClickHandler<M>>) -> Self {
        self.on_dismiss = Some(handler.into());
        self
    }
}

/// Attach a managed [`AlertDialog`] to `host` via the engine's modal overlay
/// portal (`OverlaySpec::modal`: `Material::Thick`, scrim, focus trap, `Esc`
/// dismiss). Enforces at most one `ButtonTone::Filled` button per dialog.
pub fn with_alert_dialog<M: 'static>(
    host: Element<M>,
    open: bool,
    spec: AlertDialog<M>,
    theme: &Theme,
    ctx: &mut ViewContext<'_>,
) -> Element<M> {
    let dialog_key = spec.key;
    let host_key = host.key.unwrap_or_else(|| dialog_key.child("alert-host"));
    let state_key = host_key.child(dialog_key);
    if !open {
        ctx.state::<AlertDialogLocalState>(state_key).dismissed = false;
        return host;
    }
    crate::require_key(dialog_key, "alert_dialog");

    // Enforce HIG accent restraint: at most one Filled button per dialog.
    let mut seen_filled = false;
    let action_els: Vec<Element<M>> = spec
        .actions
        .into_iter()
        .map(|act| {
            let tone = if act.tone == ButtonTone::Filled {
                if seen_filled {
                    ButtonTone::Tonal
                } else {
                    seen_filled = true;
                    ButtonTone::Filled
                }
            } else {
                act.tone
            };
            button(
                theme,
                ctx.widgets(),
                Button {
                    key: act.key,
                    label: act.label,
                    tone,
                    on_click: Some(act.on_click),
                    ..Button::default()
                },
            )
        })
        .collect();

    let mut host = host;
    if host.key.is_none() {
        host = host.id(host_key);
    }
    let locally_dismissed =
        spec.on_dismiss.is_none() && ctx.state::<AlertDialogLocalState>(state_key).dismissed;
    if locally_dismissed {
        return host;
    }

    let card = dialog_card(
        theme,
        DialogCard {
            key: spec.key,
            icon: spec.icon,
            title: spec.title,
            body: spec.body,
            width: spec.width,
            content: spec.content,
            actions: action_els,
            ..DialogCard::default()
        },
    );

    let mut modal = OverlaySpec::modal(card)
        .dismiss_on_outside_click(spec.dismiss_on_outside_click)
        .dismiss_on_escape(true);
    if let Some(dismiss) = spec.on_dismiss {
        modal = modal.on_dismiss(dismiss);
    } else {
        modal = modal.on_dismiss_local(move |cx| {
            cx.state
                .get_or_default::<AlertDialogLocalState>(state_key)
                .dismissed = true;
            cx.mark_dirty();
        });
    }
    host.portal(modal)
}

#[derive(Debug, Default)]
struct AlertDialogLocalState {
    dismissed: bool,
}

/// Attach a custom modal [`Dialog`] card to `host` via the engine's modal
/// overlay portal (`OverlaySpec::modal` with focus trap and `Esc` dismiss).
pub fn with_dialog<M: 'static>(
    host: Element<M>,
    open: bool,
    content: Element<M>,
    on_dismiss: Option<ClickHandler<M>>,
) -> Element<M> {
    if !open {
        return host;
    }
    let mut modal = OverlaySpec::modal(content)
        .dismiss_on_outside_click(true)
        .dismiss_on_escape(true);
    if let Some(dismiss) = on_dismiss {
        modal = modal.on_dismiss(dismiss);
    }
    host.portal(modal)
}

#[cfg(test)]
mod tests {
    use super::*;
    use triton_engine::ui::{InteractionState, LayoutTree, WidgetStateStore};
    use triton_engine::{Animator, ImageStore, TextEngine};

    #[test]
    fn alert_dialog_reopens_after_local_dismiss_and_close() {
        let theme = Theme::dark();
        let mut text_engine = TextEngine::new();
        let mut anim = Animator::new();
        let mut state = WidgetStateStore::new();
        let interaction = InteractionState::default();
        let images = ImageStore::new();
        let mut layout = LayoutTree::new();
        let mut draw_list = triton_engine::draw::DrawList::default();
        let now = Instant::now();
        let host_key = NodeKey::named("test-host");
        let dialog_key = NodeKey::named("test-alert");

        let mut make_frame = |open: bool, state: &mut WidgetStateStore, layout: &mut LayoutTree| {
            let mut ctx = ViewContext {
                now,
                logical_size: (800, 600),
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
            let el = with_alert_dialog(
                box_().id(host_key).w_full().h_full(),
                open,
                AlertDialog::<()>::new(dialog_key, "Confirm action").body("Are you sure?"),
                &theme,
                &mut ctx,
            );
            layout.layout_and_paint(el, (Some(800.0), Some(600.0)), &mut ctx, &mut draw_list)
        };

        // 1. Open dialog: modal overlay is present.
        let frame = make_frame(true, &mut state, &mut layout);
        assert_eq!(frame.overlays.len(), 1);

        // 2. Simulate local dismiss (as triggered by Esc / outside click).
        let state_key = host_key.child(dialog_key);
        state
            .get_or_default::<AlertDialogLocalState>(state_key)
            .dismissed = true;
        let frame = make_frame(true, &mut state, &mut layout);
        assert_eq!(frame.overlays.len(), 0);

        // 3. Close dialog (`open = false`): clears local dismissed flag.
        let frame = make_frame(false, &mut state, &mut layout);
        assert_eq!(frame.overlays.len(), 0);
        assert!(
            !state
                .get_or_default::<AlertDialogLocalState>(state_key)
                .dismissed
        );

        // 4. Reopen dialog (`open = true`): modal overlay is present again.
        let frame = make_frame(true, &mut state, &mut layout);
        assert_eq!(frame.overlays.len(), 1);
    }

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
