//! Anchored overlay portal: popovers, context menus, tooltips, modals, and toasts.
//!
//! Any [`Element`] anywhere in the tree can attach one or more [`OverlaySpec`]s
//! (`.popover(...)`, `.tooltip_overlay(...)`, `.overlay(...)`). During Pass 1
//! the engine resolves each trigger element's laid-out [`Rect`]; in Pass 2 it
//! measures each overlay's real Taffy size, flips & clamps it inside the
//! viewport, paints it on top of the main tree with full backdrop blur / shadow
//! / `HitEntry` support, and wires automatic click-outside & `Escape` dismissal.

use super::{ClickHandler, Element, LocalClickHandler, LocalEventCtx, NodeKey};
use crate::style::{Rect, Rgba};

/// Stacking layer for portal overlays (painted in ascending order).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Default)]
pub enum OverlayLayer {
    /// Menus, dropdowns, combo popovers.
    #[default]
    Popover = 0,
    /// Dialogs / alert sheets with optional backdrop scrim and focus trap.
    Modal = 1,
    /// Non-blocking toast notifications.
    Toast = 2,
    /// Hover/focus tooltips (always topmost).
    Tooltip = 3,
}

/// Preferred placement of an overlay relative to its trigger [`Rect`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum OverlayPlacement {
    #[default]
    BottomStart,
    BottomCenter,
    BottomEnd,
    TopStart,
    TopCenter,
    TopEnd,
    RightStart,
    RightCenter,
    LeftStart,
    LeftCenter,
}

/// Viewport alignment for non-trigger-anchored overlays (toasts, banners).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum OverlayAlign {
    Start,
    #[default]
    Center,
    End,
}

/// How an overlay is positioned in Pass 2.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum OverlayAnchor {
    /// Anchored to the host element's resolved [`Rect`] with automatic flip & clamp.
    Trigger {
        placement: OverlayPlacement,
        /// Gap between trigger edge and overlay edge in logical px.
        offset: f32,
        /// Minimum clearance from viewport edges in logical px.
        viewport_margin: f32,
    },
    /// Centered in the viewport (e.g. Modal dialog).
    ViewportCenter { viewport_margin: f32 },
    /// Positioned against viewport edges (e.g. Toast overlay).
    Viewport {
        align_x: OverlayAlign,
        align_y: OverlayAlign,
        margin: f32,
    },
    /// Anchored at a specific logical surface point (e.g. right-click context menu).
    Point {
        x: f32,
        y: f32,
        viewport_margin: f32,
    },
}

/// Dismissal policy and callbacks for a portal overlay.
pub struct OverlayDismiss<M> {
    /// Dismiss when `PointerDown` lands outside the overlay rect.
    pub outside_click: bool,
    /// Dismiss when `Key::Escape` is pressed.
    pub escape: bool,
    /// Optional app message emitted on dismiss.
    pub on_dismiss: Option<ClickHandler<M>>,
    /// Optional widget-local state mutation run on dismiss.
    pub on_dismiss_local: Option<LocalClickHandler>,
}

impl<M> Default for OverlayDismiss<M> {
    fn default() -> Self {
        Self {
            outside_click: false,
            escape: false,
            on_dismiss: None,
            on_dismiss_local: None,
        }
    }
}

impl<M> std::fmt::Debug for OverlayDismiss<M> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("OverlayDismiss")
            .field("outside_click", &self.outside_click)
            .field("escape", &self.escape)
            .field("on_dismiss", &self.on_dismiss.is_some())
            .field("on_dismiss_local", &self.on_dismiss_local.is_some())
            .finish()
    }
}

impl<M> OverlayDismiss<M> {
    pub(crate) fn fire(&self, cx: &mut LocalEventCtx<'_>, msgs: &mut Vec<M>) {
        if let Some(local) = &self.on_dismiss_local {
            local(cx);
            cx.dirty = true;
        }
        if let Some(msg_fn) = &self.on_dismiss {
            msgs.push(msg_fn.call());
            cx.dirty = true;
        }
    }
}

/// Declarative specification of a portal overlay attached to an [`Element`].
#[derive(Debug)]
pub struct OverlaySpec<M> {
    pub layer: OverlayLayer,
    pub anchor: OverlayAnchor,
    pub content: Element<M>,
    /// Optional full-viewport scrim painted behind the overlay (blocks input below).
    pub backdrop: Option<Rgba>,
    /// Trap keyboard Tab focus inside this overlay and restore focus to the
    /// trigger element on dismiss.
    pub focus_trap: bool,
    /// When `true` and this anchored overlay would overflow or be clipped by
    /// the parent surface viewport, [`super::BuiltFrame::overflowing_popups`]
    /// emits a [`PopupPromotion`] descriptor so the host can transparently
    /// promote it to a Wayland `xdg_popup` surface (Phase 5 · #118).
    pub allow_popup_overflow: bool,
    pub dismiss: OverlayDismiss<M>,
}

impl<M> OverlaySpec<M> {
    /// A popover anchored to its host element, auto-flipped and clamped to the
    /// viewport, with click-outside and `Esc` dismissal and focus trapping enabled.
    pub fn popover(placement: OverlayPlacement, content: Element<M>) -> Self {
        Self {
            layer: OverlayLayer::Popover,
            anchor: OverlayAnchor::Trigger {
                placement,
                offset: 6.0,
                viewport_margin: 8.0,
            },
            content: content.input_opaque(),
            backdrop: None,
            focus_trap: true,
            allow_popup_overflow: true,
            dismiss: OverlayDismiss {
                outside_click: true,
                escape: true,
                on_dismiss: None,
                on_dismiss_local: None,
            },
        }
    }

    /// A context menu anchored at a logical surface point `(x, y)`.
    pub fn context_menu(pos: (f32, f32), content: Element<M>) -> Self {
        Self {
            layer: OverlayLayer::Popover,
            anchor: OverlayAnchor::Point {
                x: pos.0,
                y: pos.1,
                viewport_margin: 8.0,
            },
            content: content.input_opaque(),
            backdrop: None,
            focus_trap: true,
            allow_popup_overflow: true,
            dismiss: OverlayDismiss {
                outside_click: true,
                escape: true,
                on_dismiss: None,
                on_dismiss_local: None,
            },
        }
    }

    /// A non-interactive tooltip anchored above its host element.
    pub fn tooltip(content: Element<M>) -> Self {
        Self {
            layer: OverlayLayer::Tooltip,
            anchor: OverlayAnchor::Trigger {
                placement: OverlayPlacement::TopCenter,
                offset: 6.0,
                viewport_margin: 8.0,
            },
            content: content.input_transparent(),
            backdrop: None,
            focus_trap: false,
            allow_popup_overflow: true,
            dismiss: OverlayDismiss::default(),
        }
    }

    /// A centered modal dialog with a translucent scrim, focus trap, and `Esc` dismissal.
    pub fn modal(content: Element<M>) -> Self {
        Self {
            layer: OverlayLayer::Modal,
            anchor: OverlayAnchor::ViewportCenter {
                viewport_margin: 24.0,
            },
            content: content.input_opaque(),
            backdrop: Some(Rgba::BLACK.with_alpha(0.45)),
            focus_trap: true,
            allow_popup_overflow: false,
            dismiss: OverlayDismiss {
                outside_click: true,
                escape: true,
                on_dismiss: None,
                on_dismiss_local: None,
            },
        }
    }

    /// A non-blocking toast anchored to a viewport edge/corner.
    pub fn toast(align_x: OverlayAlign, align_y: OverlayAlign, content: Element<M>) -> Self {
        Self {
            layer: OverlayLayer::Toast,
            anchor: OverlayAnchor::Viewport {
                align_x,
                align_y,
                margin: 16.0,
            },
            content,
            backdrop: None,
            focus_trap: false,
            allow_popup_overflow: false,
            dismiss: OverlayDismiss::default(),
        }
    }

    #[must_use]
    pub fn offset(mut self, offset: f32) -> Self {
        if let OverlayAnchor::Trigger {
            offset: ref mut o, ..
        } = self.anchor
        {
            *o = offset;
        }
        self
    }

    #[must_use]
    pub fn backdrop(mut self, color: Option<Rgba>) -> Self {
        self.backdrop = color;
        self
    }

    #[must_use]
    pub fn focus_trap(mut self, trap: bool) -> Self {
        self.focus_trap = trap;
        self
    }

    #[must_use]
    pub fn allow_popup_overflow(mut self, allow: bool) -> Self {
        self.allow_popup_overflow = allow;
        self
    }

    #[must_use]
    pub fn dismiss_on_outside_click(mut self, yes: bool) -> Self {
        self.dismiss.outside_click = yes;
        self
    }

    #[must_use]
    pub fn dismiss_on_escape(mut self, yes: bool) -> Self {
        self.dismiss.escape = yes;
        self
    }

    #[must_use]
    pub fn on_dismiss(mut self, f: impl Into<ClickHandler<M>>) -> Self {
        self.dismiss.on_dismiss = Some(f.into());
        self
    }

    /// Wrap the overlay's content in a standard floating glass/surface frame
    /// (translucent fill, subtle specular rim, backdrop blur, rounded corners,
    /// floating shadow, and overflow clip).
    #[must_use]
    pub fn floating_surface(mut self, bg: Rgba, rim: Rgba, radius: f32) -> Self {
        let inner = std::mem::replace(&mut self.content, super::box_());
        self.content = super::box_()
            .bg(bg)
            .blur_behind()
            .border(1.0, rim)
            .rounded(radius)
            .shadow(crate::style::DropShadow {
                offset_x: 0.0,
                offset_y: 10.0,
                blur: 28.0,
                spread: 0.0,
                color: Rgba::BLACK.with_alpha(0.32),
            })
            .clip()
            .input_opaque()
            .child(inner);
        self
    }

    #[must_use]
    pub fn on_dismiss_local(mut self, f: impl Fn(&mut LocalEventCtx<'_>) + 'static) -> Self {
        self.dismiss.on_dismiss_local = Some(Box::new(f));
        self
    }
}

/// Overlay recorded during Pass 1, waiting for Pass 2 measurement & placement.
pub(crate) struct PendingOverlay<M> {
    pub trigger_rect: Rect,
    pub trigger_key: Option<NodeKey>,
    pub spec: OverlaySpec<M>,
}

/// Laid-out overlay kept on [`super::BuiltFrame`] for click-outside / `Esc`
/// dismissal and focus-trap bookkeeping.
#[derive(Debug)]
pub struct ActiveOverlay<M> {
    pub rect: Rect,
    pub trigger_rect: Rect,
    pub trigger_key: Option<NodeKey>,
    pub layer: OverlayLayer,
    pub focus_trap: bool,
    pub dismiss: OverlayDismiss<M>,
}

/// Geometry emitted on [`super::BuiltFrame::overflowing_popups`] when an
/// anchored overlay with [`OverlaySpec::allow_popup_overflow`] would be clipped
/// by the parent surface bounds and can be promoted to a real Wayland
/// `xdg_popup` surface (Phase 5 · #118).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PopupPromotion {
    pub trigger_key: Option<NodeKey>,
    pub anchor_rect: Rect,
    pub preferred_size: (f32, f32),
    pub placement: OverlayPlacement,
    pub offset: f32,
    pub layer: OverlayLayer,
    pub grab: bool,
}

impl PopupPromotion {
    /// Convert this overflow descriptor into a [`crate::PopupSpec`] for
    /// [`crate::SurfaceSpec::popup`].
    pub fn to_popup_spec(&self, parent: crate::PopupParent) -> crate::PopupSpec {
        let offset = match self.placement {
            OverlayPlacement::BottomStart
            | OverlayPlacement::BottomCenter
            | OverlayPlacement::BottomEnd => (0, self.offset.round() as i32),
            OverlayPlacement::TopStart | OverlayPlacement::TopCenter | OverlayPlacement::TopEnd => {
                (0, -(self.offset.round() as i32))
            }
            OverlayPlacement::RightStart | OverlayPlacement::RightCenter => {
                (self.offset.round() as i32, 0)
            }
            OverlayPlacement::LeftStart | OverlayPlacement::LeftCenter => {
                (-(self.offset.round() as i32), 0)
            }
        };
        crate::PopupSpec {
            parent,
            anchor_rect: (
                self.anchor_rect.x.round() as i32,
                self.anchor_rect.y.round() as i32,
                self.anchor_rect.w.round().max(1.0) as i32,
                self.anchor_rect.h.round().max(1.0) as i32,
            ),
            size: (
                self.preferred_size.0.ceil().max(1.0) as u32,
                self.preferred_size.1.ceil().max(1.0) as u32,
            ),
            placement: self.placement,
            offset,
            grab: self.grab,
            reactive: true,
        }
    }
}

/// Detect whether an overlay of natural size `natural_size` anchored with
/// `anchor` overflows `viewport` (meaning it would be clipped or forced onto
/// the trigger if kept inside the parent surface).
pub fn detect_popup_overflow(
    anchor: OverlayAnchor,
    trigger: Rect,
    natural_size: (f32, f32),
    viewport: Rect,
    layer: OverlayLayer,
    trigger_key: Option<NodeKey>,
) -> Option<PopupPromotion> {
    let (w, h) = natural_size;
    match anchor {
        OverlayAnchor::Trigger {
            placement,
            offset,
            viewport_margin,
        } => {
            let max_w = (viewport.w - viewport_margin * 2.0).max(1.0);
            let max_h = (viewport.h - viewport_margin * 2.0).max(1.0);
            let placed = place_overlay(anchor, trigger, (w.min(max_w), h.min(max_h)), viewport);
            let clipped = w > max_w + 0.5 || h > max_h + 0.5;
            let overlaps_trigger = placed.x < trigger.x + trigger.w - 0.5
                && placed.x + placed.w > trigger.x + 0.5
                && placed.y < trigger.y + trigger.h - 0.5
                && placed.y + placed.h > trigger.y + 0.5;
            if clipped || overlaps_trigger {
                Some(PopupPromotion {
                    trigger_key,
                    anchor_rect: trigger,
                    preferred_size: natural_size,
                    placement,
                    offset,
                    layer,
                    grab: layer != OverlayLayer::Tooltip,
                })
            } else {
                None
            }
        }
        OverlayAnchor::Point {
            x,
            y,
            viewport_margin,
        } => {
            let max_w = (viewport.w - viewport_margin * 2.0).max(1.0);
            let max_h = (viewport.h - viewport_margin * 2.0).max(1.0);
            if w > max_w + 0.5
                || h > max_h + 0.5
                || (x + w > viewport.x + viewport.w && x - w < viewport.x)
                || (y + h > viewport.y + viewport.h && y - h < viewport.y)
            {
                Some(PopupPromotion {
                    trigger_key,
                    anchor_rect: Rect::new(x, y, 1.0, 1.0),
                    preferred_size: natural_size,
                    placement: OverlayPlacement::BottomStart,
                    offset: 0.0,
                    layer,
                    grab: layer != OverlayLayer::Tooltip,
                })
            } else {
                None
            }
        }
        OverlayAnchor::ViewportCenter { .. } | OverlayAnchor::Viewport { .. } => None,
    }
}

/// Compute the final logical [`Rect`] for an overlay of measured size `(w, h)`
/// inside `viewport`, automatically flipping when clipped and clamping to
/// viewport margins.
pub fn place_overlay(
    anchor: OverlayAnchor,
    trigger: Rect,
    (w, h): (f32, f32),
    viewport: Rect,
) -> Rect {
    match anchor {
        OverlayAnchor::ViewportCenter { viewport_margin } => {
            let max_w = (viewport.w - viewport_margin * 2.0).max(1.0);
            let max_h = (viewport.h - viewport_margin * 2.0).max(1.0);
            let cw = w.min(max_w);
            let ch = h.min(max_h);
            let x = viewport.x + (viewport.w - cw) * 0.5;
            let y = viewport.y + (viewport.h - ch) * 0.5;
            clamp_rect(Rect::new(x, y, cw, ch), viewport, viewport_margin)
        }
        OverlayAnchor::Viewport {
            align_x,
            align_y,
            margin,
        } => {
            let x = match align_x {
                OverlayAlign::Start => viewport.x + margin,
                OverlayAlign::Center => viewport.x + (viewport.w - w) * 0.5,
                OverlayAlign::End => viewport.x + viewport.w - w - margin,
            };
            let y = match align_y {
                OverlayAlign::Start => viewport.y + margin,
                OverlayAlign::Center => viewport.y + (viewport.h - h) * 0.5,
                OverlayAlign::End => viewport.y + viewport.h - h - margin,
            };
            clamp_rect(Rect::new(x, y, w, h), viewport, margin)
        }
        OverlayAnchor::Point {
            x,
            y,
            viewport_margin,
        } => {
            let mut px = x;
            let mut py = y;
            if px + w > viewport.x + viewport.w - viewport_margin
                && x - w >= viewport.x + viewport_margin
            {
                px = x - w;
            }
            if py + h > viewport.y + viewport.h - viewport_margin
                && y - h >= viewport.y + viewport_margin
            {
                py = y - h;
            }
            clamp_rect(Rect::new(px, py, w, h), viewport, viewport_margin)
        }
        OverlayAnchor::Trigger {
            placement,
            offset,
            viewport_margin,
        } => {
            let candidate = |p: OverlayPlacement| -> (f32, f32) {
                match p {
                    OverlayPlacement::BottomStart => (trigger.x, trigger.y + trigger.h + offset),
                    OverlayPlacement::BottomCenter => (
                        trigger.x + (trigger.w - w) * 0.5,
                        trigger.y + trigger.h + offset,
                    ),
                    OverlayPlacement::BottomEnd => {
                        (trigger.x + trigger.w - w, trigger.y + trigger.h + offset)
                    }
                    OverlayPlacement::TopStart => (trigger.x, trigger.y - h - offset),
                    OverlayPlacement::TopCenter => {
                        (trigger.x + (trigger.w - w) * 0.5, trigger.y - h - offset)
                    }
                    OverlayPlacement::TopEnd => (trigger.x + trigger.w - w, trigger.y - h - offset),
                    OverlayPlacement::RightStart => (trigger.x + trigger.w + offset, trigger.y),
                    OverlayPlacement::RightCenter => (
                        trigger.x + trigger.w + offset,
                        trigger.y + (trigger.h - h) * 0.5,
                    ),
                    OverlayPlacement::LeftStart => (trigger.x - w - offset, trigger.y),
                    OverlayPlacement::LeftCenter => {
                        (trigger.x - w - offset, trigger.y + (trigger.h - h) * 0.5)
                    }
                }
            };

            let flipped = match placement {
                OverlayPlacement::BottomStart => OverlayPlacement::TopStart,
                OverlayPlacement::BottomCenter => OverlayPlacement::TopCenter,
                OverlayPlacement::BottomEnd => OverlayPlacement::TopEnd,
                OverlayPlacement::TopStart => OverlayPlacement::BottomStart,
                OverlayPlacement::TopCenter => OverlayPlacement::BottomCenter,
                OverlayPlacement::TopEnd => OverlayPlacement::BottomEnd,
                OverlayPlacement::RightStart => OverlayPlacement::LeftStart,
                OverlayPlacement::RightCenter => OverlayPlacement::LeftCenter,
                OverlayPlacement::LeftStart => OverlayPlacement::RightStart,
                OverlayPlacement::LeftCenter => OverlayPlacement::RightCenter,
            };

            let (mut x, mut y) = candidate(placement);
            let fits_y = y >= viewport.y + viewport_margin
                && y + h <= viewport.y + viewport.h - viewport_margin;
            let fits_x = x >= viewport.x + viewport_margin
                && x + w <= viewport.x + viewport.w - viewport_margin;

            let is_vertical = matches!(
                placement,
                OverlayPlacement::BottomStart
                    | OverlayPlacement::BottomCenter
                    | OverlayPlacement::BottomEnd
                    | OverlayPlacement::TopStart
                    | OverlayPlacement::TopCenter
                    | OverlayPlacement::TopEnd
            );

            if (is_vertical && !fits_y) || (!is_vertical && !fits_x) {
                let (fx, fy) = candidate(flipped);
                let flip_fits = if is_vertical {
                    fy >= viewport.y + viewport_margin
                        && fy + h <= viewport.y + viewport.h - viewport_margin
                } else {
                    fx >= viewport.x + viewport_margin
                        && fx + w <= viewport.x + viewport.w - viewport_margin
                };
                if flip_fits {
                    x = fx;
                    y = fy;
                }
            }

            clamp_rect(Rect::new(x, y, w, h), viewport, viewport_margin)
        }
    }
}

fn clamp_rect(r: Rect, viewport: Rect, margin: f32) -> Rect {
    let max_w = (viewport.w - margin * 2.0).max(1.0);
    let max_h = (viewport.h - margin * 2.0).max(1.0);
    let w = r.w.min(max_w);
    let h = r.h.min(max_h);
    let min_x = viewport.x + margin;
    let max_x = (viewport.x + viewport.w - w - margin).max(min_x);
    let min_y = viewport.y + margin;
    let max_y = (viewport.y + viewport.h - h - margin).max(min_y);
    Rect::new(r.x.clamp(min_x, max_x), r.y.clamp(min_y, max_y), w, h)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn detect_popup_overflow_flags_clipped_menu_and_builds_popup_spec() {
        let viewport = Rect::new(0.0, 0.0, 1280.0, 44.0);
        let trigger = Rect::new(100.0, 6.0, 80.0, 32.0);
        let anchor = OverlayAnchor::Trigger {
            placement: OverlayPlacement::BottomStart,
            offset: 6.0,
            viewport_margin: 8.0,
        };
        let promo = detect_popup_overflow(
            anchor,
            trigger,
            (220.0, 180.0),
            viewport,
            OverlayLayer::Popover,
            Some(NodeKey::named("bar-menu")),
        )
        .expect("menu overflowing bar must request xdg_popup promotion");

        let spec = promo.to_popup_spec(crate::PopupParent::Namespace("triton-bar".into()));
        assert_eq!(spec.size, (220, 180));
        assert_eq!(spec.anchor_rect, (100, 6, 80, 32));
        assert_eq!(spec.offset, (0, 6));
        assert!(spec.grab);

        let tall_viewport = Rect::new(0.0, 0.0, 1280.0, 800.0);
        assert!(
            detect_popup_overflow(
                anchor,
                trigger,
                (220.0, 180.0),
                tall_viewport,
                OverlayLayer::Popover,
                None,
            )
            .is_none()
        );
    }
}
