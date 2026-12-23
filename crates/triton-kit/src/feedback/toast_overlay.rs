//! Managed non-blocking `Material::Glass` toast queue and overlay portal.

use std::collections::{HashSet, VecDeque};
use std::time::{Duration, Instant};

use super::status_page::StatusTone;
use crate::surface::panel;
use crate::{Button, ButtonSize, ButtonTone, IconButton, Theme, button, icon_button};
use triton_design::icon::{Icon, IconStyle};
use triton_design::material::Material;
use triton_design::shape::{RADII, SIZE, SPACE};
use triton_design::typography::TypeStyle;
use triton_engine::ViewContext;
use triton_engine::ui::{
    ClickHandler, CursorShape, Element, NodeKey, OverlayAlign, OverlaySpec, box_, icon, row, text,
};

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

    fn promote_front(&mut self, at: Instant) {
        if let Some(next) = self.items.front_mut() {
            next.created_at = at;
            next.paused = false;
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
            if pos == 0 {
                self.promote_front(now);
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
            self.promote_front(now);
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
            self.promote_front(expire_at);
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

impl ToastOverlayLocalState {
    fn clear_active(&mut self) {
        self.active_id = None;
        self.shown_at = None;
        self.hovered = false;
    }

    fn dismiss(&mut self, toast_id: u64) {
        self.dismissed_ids.insert(toast_id);
        self.clear_active();
    }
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
            st.clear_active();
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
                    cx.state
                        .get_or_default::<ToastOverlayLocalState>(key)
                        .dismiss(toast_id);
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
        cx.state
            .get_or_default::<ToastOverlayLocalState>(key)
            .dismiss(toast_id);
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
