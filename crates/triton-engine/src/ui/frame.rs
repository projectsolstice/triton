//! Laid-out frame: hit targets, semantic node snapshot, and input dispatch.

use std::collections::HashSet;
use std::time::{Duration, Instant};

use super::{
    ActiveOverlay, BlurRect, ClickActionHandler, ClickHandler, CursorShape, DispatchResult,
    DragEvent, DragGestureHandler, DragPhase, EngineAction, FocusNode, HoverHandler, InputEvent,
    InteractionState, Key, KeyActionHandler, KeyHandler, LocalClickHandler, LocalDragHandler,
    LocalEventCtx, LocalHoverHandler, LocalKeyHandler, LocalPointerDownHandler,
    LocalSecondaryClickHandler, NodeKey, OverlayLayer, PointerButton, PointerDownLocal,
    PopupPromotion, ScrollDelta, ScrollHandler, ScrollMetrics, ScrollbarStyle, ShortcutBinding,
    WidgetStateStore,
};
use crate::style::Rect;

/// A release this close (logical px) to its press still counts as a click on
/// an element with both [`super::Element::on_drag_gesture`] and `on_click`.
const CLICK_SLOP: f32 = 4.0;

// ── laid-out tree & hit testing ──────────────────────────────────────────────

/// One interactive hit target extracted automatically during layout/paint.
pub struct HitEntry<M> {
    pub key: Option<NodeKey>,
    /// Unrotated placed rectangle (logical surface px); see [`Self::rotation`].
    pub rect: Rect,
    /// Clockwise rotation (radians) of `rect` about its center.
    pub rotation: f32,
    pub clip: Option<Rect>,
    /// `false` inside an [`super::Element::input_transparent`] subtree: the
    /// entry keeps its key handlers but the pointer never hits it.
    pub pointer_events: bool,
    pub scrollable: bool,
    pub scrollable_x: bool,
    pub scrollbar: ScrollbarStyle,
    /// Enclosing scrollable container key when this element is painted inside a
    /// `scroll_y()` subtree, so `input_opaque` descendants inside a scroll area
    /// still route wheel scrolling and `scroll_hovered` to their own scroller.
    pub scroll_ancestor: Option<NodeKey>,
    /// Element is opaque to hit-testing: interactive entries painted beneath
    /// it (earlier in the hit list) cannot receive pointer events.
    pub input_opaque: bool,
    /// Layout size before presentation transforms, in the same units as content.
    pub viewport_size: (f32, f32),
    pub content_height: f32,
    pub content_width: f32,
    pub focusable: bool,
    pub focus_scope: Option<NodeKey>,
    pub focus_trap: Option<NodeKey>,
    pub hoverable: bool,
    pub track_pointer: bool,
    pub cursor: Option<CursorShape>,
    pub on_click: Option<ClickHandler<M>>,
    pub on_click_local: Option<LocalClickHandler>,
    pub on_click_action: Option<ClickActionHandler<M>>,
    pub on_pointer_down_local: Option<LocalPointerDownHandler>,
    pub on_secondary_click: Option<ClickHandler<M>>,
    pub on_secondary_click_local: Option<LocalSecondaryClickHandler>,
    pub on_middle_click: Option<ClickHandler<M>>,
    pub on_back_click: Option<ClickHandler<M>>,
    pub on_drag_gesture: Option<DragGestureHandler<M>>,
    pub on_drag_local: Option<LocalDragHandler>,
    pub on_key: Option<KeyHandler<M>>,
    pub on_key_local: Option<LocalKeyHandler>,
    pub on_key_action: Option<KeyActionHandler<M>>,
    pub on_surface_key: Option<KeyHandler<M>>,
    pub on_hover: Option<HoverHandler<M>>,
    pub on_hover_local: Option<LocalHoverHandler>,
    pub on_scroll: Option<ScrollHandler<M>>,
}

impl<M> HitEntry<M> {
    /// Whether `(x, y)` lies inside this entry's (possibly rotated) rect and
    /// its clip.
    pub fn contains(&self, x: f32, y: f32) -> bool {
        if !self.pointer_events {
            return false;
        }
        if self.clip.is_some_and(|c| !c.contains(x, y)) {
            return false;
        }
        if self.rotation.abs() <= 1e-6 {
            return self.rect.contains(x, y);
        }
        let (cx, cy) = (
            self.rect.x + self.rect.w * 0.5,
            self.rect.y + self.rect.h * 0.5,
        );
        let (s, c) = (-self.rotation).sin_cos();
        let (dx, dy) = (x - cx, y - cy);
        self.rect
            .contains(cx + c * dx - s * dy, cy + s * dx + c * dy)
    }
}

impl<M> HitEntry<M> {
    fn is_draggable(&self) -> bool {
        self.on_drag_gesture.is_some() || self.on_drag_local.is_some()
    }

    /// Takes part in the primary-button press / hover / focus hit test.
    fn is_interactive(&self) -> bool {
        self.on_click.is_some()
            || self.on_click_local.is_some()
            || self.on_click_action.is_some()
            || self.on_pointer_down_local.is_some()
            || self.on_secondary_click.is_some()
            || self.on_secondary_click_local.is_some()
            || self.on_middle_click.is_some()
            || self.on_back_click.is_some()
            || self.is_draggable()
            || self.focusable
            || self.input_opaque
    }

    fn handles(&self, button: PointerButton) -> bool {
        if self.on_pointer_down_local.is_some() {
            return true;
        }
        match button {
            PointerButton::Primary => {
                self.on_click.is_some()
                    || self.on_click_local.is_some()
                    || self.on_click_action.is_some()
                    || self.is_draggable()
            }
            PointerButton::Secondary => {
                self.on_secondary_click.is_some() || self.on_secondary_click_local.is_some()
            }
            PointerButton::Middle => self.on_middle_click.is_some(),
            PointerButton::Back => self.on_back_click.is_some(),
            PointerButton::Forward | PointerButton::Other(_) => false,
        }
    }

    fn click_handler(&self, button: PointerButton) -> Option<&ClickHandler<M>> {
        match button {
            PointerButton::Primary => self.on_click.as_ref(),
            PointerButton::Secondary => self.on_secondary_click.as_ref(),
            PointerButton::Middle => self.on_middle_click.as_ref(),
            PointerButton::Back => self.on_back_click.as_ref(),
            PointerButton::Forward | PointerButton::Other(_) => None,
        }
    }

    fn max_scroll_y(&self) -> f32 {
        (self.content_height - self.viewport_size.1).max(0.0)
    }

    fn max_scroll_x(&self) -> f32 {
        (self.content_width - self.viewport_size.0).max(0.0)
    }
}

/// A scroll offset the paint pass changed (see
/// [`InteractionState::request_scroll_into_view`]).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ScrollUpdate {
    /// The scroll container.
    pub container: NodeKey,
    /// `true` for a `scroll_x()` offset.
    pub horizontal: bool,
    pub offset: f32,
}

impl<M> std::fmt::Debug for HitEntry<M> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("HitEntry")
            .field("key", &self.key)
            .field("rect", &self.rect)
            .field("scrollable", &self.scrollable)
            .finish_non_exhaustive()
    }
}

/// Content kind recorded for a laid-out node in [`BuiltFrame::nodes`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum NodeKind {
    Container,
    Text(String),
    Image,
    /// Vector [`crate::Path`] leaf.
    Path,
    Polyline,
}

/// Capability and visual flags recorded for a laid-out node in [`BuiltFrame::nodes`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct NodeFlags {
    pub scrollable: bool,
    pub scrollable_x: bool,
    pub focusable: bool,
    pub hoverable: bool,
    pub input_opaque: bool,
    pub blur: bool,
    pub captures_input: bool,
    pub has_shadow: bool,
    pub text_truncated: bool,
}

/// Semantic snapshot of one laid-out element, recorded during [`super::LayoutTree::layout_and_paint`].
#[derive(Debug, Clone, PartialEq)]
pub struct NodeInfo {
    pub key: Option<NodeKey>,
    /// Key path from the outermost keyed ancestor down to this node (inclusive if keyed).
    pub path: Vec<NodeKey>,
    /// Post-transform axis-aligned bounds in logical surface coordinates.
    pub rect: Rect,
    /// Compounded clockwise rotation (radians) of the node.
    pub rotation: f32,
    /// Active clip rectangle in logical surface coordinates, if clipped by an ancestor.
    pub clip: Option<Rect>,
    pub kind: NodeKind,
    /// Compounded [`crate::SubtreeTransform`] opacity (`0.0..=1.0`).
    pub opacity: f32,
    /// Optional widget-supplied semantic role (e.g. `"chip-tag"`, `"button"`, `"switch"`).
    pub role: Option<&'static str>,
    /// Optional widget-supplied semantic/accessible label.
    pub label: Option<String>,
    /// Optional checked/toggled state for switches, checkboxes, and toggle controls.
    pub checked: Option<bool>,
    /// Optional expanded/collapsed state for disclosures and `ExpanderRow`s.
    pub expanded: Option<bool>,
    pub flags: NodeFlags,
}

/// Result of laying out and painting a surface's declarative element tree.
#[derive(Debug)]
pub struct BuiltFrame<M> {
    /// Computed root size in logical px (used for dynamic content-driven surface sizing).
    pub content_size: (f32, f32),
    /// Blur regions requested by `Glass`/`Thick`/`Mica` elements (logical surface px).
    pub blur_rects: Vec<BlurRect>,
    /// Input-capturing regions in logical surface px (for `wl_surface.set_input_region`).
    pub input_rects: Vec<BlurRect>,
    /// Ordered hit targets (back-to-front; hit-testing iterates in reverse).
    pub hits: Vec<HitEntry<M>>,
    /// Semantic snapshot of every laid-out element (back-to-front paint order).
    pub nodes: Vec<NodeInfo>,
    /// Scroll offsets this paint moved to bring requested elements into view.
    /// Already used for this frame; [`Self::commit_scroll`] stores them.
    pub scroll_updates: Vec<ScrollUpdate>,
    /// Requested elements inside a fully transparent subtree, which was not
    /// painted: their requests wait for a frame that shows them.
    pub scroll_deferred: Vec<NodeKey>,
    /// Live scroll metrics for every keyed scroll container painted this frame.
    pub scroll_metrics: Vec<(NodeKey, ScrollMetrics)>,
    /// Where a text field's caret was drawn (logical surface px): a field
    /// has focus and takes typing, so an input method may pop up there.
    pub caret: Option<Rect>,
    /// Portal overlays laid out in Pass 2 (bottom-to-top stacking order).
    pub overlays: Vec<ActiveOverlay<M>>,
    /// Anchored overlays that overflowed this surface's viewport and can be
    /// promoted to Wayland `xdg_popup` surfaces (Phase 5 · #118).
    pub overflowing_popups: Vec<PopupPromotion>,
    /// Focusable keyed elements in visual/tree order (for Tab / Shift+Tab).
    pub focus_order: Vec<FocusNode>,
    /// Active focus traps in stacking order (topmost trap is `last()`).
    pub focus_traps: Vec<NodeKey>,
    /// Optional trigger key recorded for each active focus trap (for restoration).
    pub trap_triggers: Vec<(NodeKey, Option<NodeKey>)>,
    /// Declarative shortcut bindings collected across the tree.
    pub shortcuts: Vec<ShortcutBinding<M>>,
    /// Keys of every mounted element in the main tree and portal overlays
    /// (used for mount-based [`WidgetStateStore`] garbage collection).
    pub mounted_keys: HashSet<NodeKey>,
}

impl<M> Default for BuiltFrame<M> {
    fn default() -> Self {
        Self {
            content_size: (0.0, 0.0),
            blur_rects: Vec::new(),
            input_rects: Vec::new(),
            hits: Vec::new(),
            nodes: Vec::new(),
            scroll_updates: Vec::new(),
            scroll_deferred: Vec::new(),
            scroll_metrics: Vec::new(),
            caret: None,
            overlays: Vec::new(),
            overflowing_popups: Vec::new(),
            focus_order: Vec::new(),
            focus_traps: Vec::new(),
            trap_triggers: Vec::new(),
            shortcuts: Vec::new(),
            mounted_keys: HashSet::new(),
        }
    }
}

impl<M> BuiltFrame<M> {
    /// Resolved logical rectangle of the topmost laid-out element keyed `key`.
    pub fn rect_of(&self, key: NodeKey) -> Option<Rect> {
        self.hits
            .iter()
            .rev()
            .find(|hit| hit.key == Some(key))
            .map(|hit| hit.rect)
            .or_else(|| {
                self.nodes
                    .iter()
                    .rev()
                    .find(|n| n.key == Some(key))
                    .map(|n| n.rect)
            })
    }

    /// Anchor to the topmost matching trigger in this surface.
    pub fn popover(&self, trigger: NodeKey, size: (f32, f32), viewport: Rect) -> Option<Rect> {
        self.hits
            .iter()
            .rev()
            .find(|hit| hit.key == Some(trigger))
            .map(|hit| hit.rect.popover(size, viewport))
    }

    /// Store the offsets this paint resolved for
    /// [`InteractionState::request_scroll_into_view`] and clear the requests,
    /// except those in [`Self::scroll_deferred`].
    /// Returns whether any offset changed.
    pub fn commit_scroll(&self, interaction: &mut InteractionState) -> bool {
        interaction
            .scroll_into_view
            .retain(|(key, _)| self.scroll_deferred.contains(key));
        let mut changed = false;
        for u in &self.scroll_updates {
            let cur = if u.horizontal {
                interaction.scroll_offset_x(u.container)
            } else {
                interaction.scroll_offset(u.container)
            };
            if (cur - u.offset).abs() > 0.01 {
                changed = true;
            }
            if u.horizontal {
                interaction.set_scroll_offset_x(u.container, u.offset);
            } else {
                interaction.set_scroll_offset(u.container, u.offset);
            }
        }
        // Prune scroll metrics for containers that unmounted this frame.
        interaction
            .scroll_metrics
            .retain(|k, _| self.scroll_metrics.iter().any(|(sk, _)| sk == k));
        for &(key, metrics) in &self.scroll_metrics {
            let prev = interaction.scroll_metrics.insert(key, metrics);
            let metrics_changed = match prev {
                None => metrics.can_scroll_y() || metrics.can_scroll_x(),
                Some(old) => {
                    old.is_scrolled_top() != metrics.is_scrolled_top()
                        || old.is_scrolled_bottom() != metrics.is_scrolled_bottom()
                        || (old.viewport_h - metrics.viewport_h).abs() > 0.5
                        || (old.max_scroll_y - metrics.max_scroll_y).abs() > 0.5
                }
            };
            if metrics_changed {
                changed = true;
            }
        }
        changed
    }

    /// Synchronize modal/popover focus traps with `interaction`:
    /// - When a new focus trap opens, save the previous focus target (or
    ///   trigger key) and move focus into the trap if it is currently outside.
    /// - If an active trap has no focusable children, clear external focus so
    ///   background elements cannot receive keyboard input.
    /// - When a focus trap closes, restore focus to the saved trigger node.
    ///
    /// Returns `true` if `interaction.focused` changed (caller should schedule
    /// a follow-up frame so focus visuals update immediately).
    pub fn sync_focus(&self, interaction: &mut InteractionState) -> bool {
        let before = interaction.focused;
        // Pop any closed traps from the top of the restore stack and restore focus.
        while let Some(&(trap_key, saved)) = interaction.focus_restore_stack.last() {
            if self.focus_traps.contains(&trap_key) {
                break;
            }
            interaction.focus_restore_stack.pop();
            interaction.focused = saved;
        }
        // Also prune any non-topmost traps that vanished.
        interaction
            .focus_restore_stack
            .retain(|(k, _)| self.focus_traps.contains(k));

        // Push any newly opened traps and move focus into the topmost active trap.
        for &trap_key in &self.focus_traps {
            if !interaction
                .focus_restore_stack
                .iter()
                .any(|(k, _)| *k == trap_key)
            {
                let trigger = self
                    .trap_triggers
                    .iter()
                    .find(|(k, _)| *k == trap_key)
                    .and_then(|(_, trig)| *trig);
                // A widget can nominate an initial option before the trap mounts.
                // Restore its trigger instead of saving that transient option.
                let saved = interaction
                    .focused
                    .filter(|focused| {
                        !self
                            .focus_order
                            .iter()
                            .any(|node| node.key == *focused && node.trap == Some(trap_key))
                    })
                    .or(trigger);
                interaction.focus_restore_stack.push((trap_key, saved));
            }
        }
        if let Some(&active_trap) = self.focus_traps.last() {
            let focused_in_trap = interaction.focused.is_some_and(|fk| {
                self.focus_order
                    .iter()
                    .any(|n| n.key == fk && n.trap == Some(active_trap))
            });
            if !focused_in_trap {
                interaction.focused = self
                    .focus_order
                    .iter()
                    .find(|n| n.trap == Some(active_trap))
                    .map(|first| first.key);
            }
        }
        if let Some(fk) = interaction.focused
            && !self.mounted_keys.contains(&fk)
        {
            interaction.focused = None;
        }
        self.sync_focused_path(interaction);
        interaction.focused != before
    }

    /// Synchronize [`InteractionState::focused_keys`] with the ancestor key
    /// chain of [`InteractionState::focused`] in this frame.
    pub fn sync_focused_path(&self, interaction: &mut InteractionState) {
        interaction.focused_keys = interaction
            .focused
            .and_then(|fk| self.nodes.iter().find(|n| n.key == Some(fk)))
            .map(|n| n.path.clone())
            .unwrap_or_default();
    }

    /// Advance keyboard focus forward (`reverse = false`) or backward
    /// (`reverse = true`) through [`Self::focus_order`], constrained to the
    /// topmost active focus trap if one exists.
    pub fn traverse_focus(&self, reverse: bool, interaction: &mut InteractionState) -> bool {
        let active_trap = self.focus_traps.last().copied();
        let candidates: Vec<NodeKey> = self
            .focus_order
            .iter()
            .filter(|n| active_trap.is_none_or(|t| n.trap == Some(t)))
            .map(|n| n.key)
            .collect();
        if candidates.is_empty() {
            return false;
        }
        let next = match interaction
            .focused
            .and_then(|fk| candidates.iter().position(|&k| k == fk))
        {
            Some(idx) => {
                if reverse {
                    if idx == 0 {
                        candidates[candidates.len() - 1]
                    } else {
                        candidates[idx - 1]
                    }
                } else {
                    candidates[(idx + 1) % candidates.len()]
                }
            }
            None => {
                if reverse {
                    candidates[candidates.len() - 1]
                } else {
                    candidates[0]
                }
            }
        };
        interaction.focused = Some(next);
        interaction.last_input_was_keyboard = true;
        interaction.request_scroll_into_view(next);
        self.sync_focused_path(interaction);
        true
    }

    /// Cursor shape requested by the topmost hit entry at `(x, y)`, stopping at
    /// any `input_opaque` barrier.
    pub fn cursor_at(&self, x: f32, y: f32) -> CursorShape {
        for e in self.hits.iter().rev() {
            if !e.contains(x, y) {
                continue;
            }
            if let Some(shape) = e.cursor {
                return shape;
            }
            if e.input_opaque {
                break;
            }
        }
        CursorShape::Default
    }

    /// Find the topmost laid-out node matching `key`.
    pub fn node_by_key(&self, key: NodeKey) -> Option<&NodeInfo> {
        self.nodes.iter().rev().find(|n| n.key == Some(key))
    }

    /// Find the topmost laid-out node whose key path ends with `path`.
    ///
    /// A single-element `path` behaves like [`Self::node_by_key`]; multi-element
    /// paths match ancestor→descendant key chains (e.g. `slider/knob`), ignoring
    /// unkeyed containers in between.
    pub fn node_by_path(&self, path: &[NodeKey]) -> Option<&NodeInfo> {
        if path.is_empty() {
            return None;
        }
        self.nodes.iter().rev().find(|n| {
            n.key == path.last().copied()
                && n.path.len() >= path.len()
                && n.path[n.path.len() - path.len()..] == *path
        })
    }

    /// Serialize the laid-out element tree, blur regions, input regions, and
    /// `content_size` to pretty-printed JSON for agent inspection and assertions.
    pub fn tree_json(&self) -> String {
        let fmt_key = |k: NodeKey| format!("0x{:016x}", k.0);
        let rect_val = |r: Rect| {
            serde_json::json!({
                "x": r.x,
                "y": r.y,
                "w": r.w,
                "h": r.h,
            })
        };
        let blur_val = |b: &BlurRect| {
            serde_json::json!({
                "x": b.rect.x,
                "y": b.rect.y,
                "w": b.rect.w,
                "h": b.rect.h,
                "radii": b.radii,
            })
        };
        let nodes: Vec<serde_json::Value> = self
            .nodes
            .iter()
            .map(|n| {
                let kind = match &n.kind {
                    NodeKind::Container => serde_json::json!("container"),
                    NodeKind::Text(s) => serde_json::json!({ "text": s }),
                    NodeKind::Image => serde_json::json!("image"),
                    NodeKind::Polyline => serde_json::json!("polyline"),
                    NodeKind::Path => serde_json::json!("path"),
                };
                serde_json::json!({
                    "key": n.key.map(fmt_key),
                    "path": n.path.iter().copied().map(fmt_key).collect::<Vec<_>>(),
                    "rect": rect_val(n.rect),
                    "clip": n.clip.map(rect_val),
                    "kind": kind,
                    "opacity": n.opacity,
                    "rotation": n.rotation,
                    "role": n.role,
                    "label": n.label,
                    "checked": n.checked,
                    "flags": {
                        "scrollable": n.flags.scrollable,
                        "scrollable_x": n.flags.scrollable_x,
                        "focusable": n.flags.focusable,
                        "hoverable": n.flags.hoverable,
                        "input_opaque": n.flags.input_opaque,
                        "blur": n.flags.blur,
                        "captures_input": n.flags.captures_input,
                        "has_shadow": n.flags.has_shadow,
                    }
                })
            })
            .collect();

        let doc = serde_json::json!({
            "content_size": [self.content_size.0, self.content_size.1],
            "blur_rects": self.blur_rects.iter().map(blur_val).collect::<Vec<_>>(),
            "input_rects": self.input_rects.iter().map(blur_val).collect::<Vec<_>>(),
            "nodes": nodes,
        });
        serde_json::to_string_pretty(&doc).unwrap_or_else(|_| "{}".to_owned())
    }

    /// Dispatch an [`InputEvent`] against the laid-out hit tree without a
    /// persistent [`WidgetStateStore`]. Prefer [`Self::dispatch_event_with_state`]
    /// when widgets may mutate local state.
    pub fn dispatch_event(
        &self,
        event: &InputEvent,
        interaction: &mut InteractionState,
    ) -> (Vec<M>, bool) {
        let mut scratch = WidgetStateStore::new();
        let res = self.dispatch_event_with_state(event, interaction, &mut scratch);
        (res.messages, res.dirty)
    }

    /// Dispatch an [`InputEvent`] against the laid-out hit tree, updating
    /// `interaction` and `state` and returning any emitted app messages,
    /// dirty flag, and engine actions.
    pub fn dispatch_event_with_state(
        &self,
        event: &InputEvent,
        interaction: &mut InteractionState,
        state: &mut WidgetStateStore,
    ) -> DispatchResult<M> {
        self.dispatch_event_with_state_at(event, interaction, state, Instant::now())
    }

    /// Dispatch an [`InputEvent`] at an explicit event timestamp `now` (used by
    /// the Wayland runtime and headless deterministic clock).
    pub fn dispatch_event_with_state_at(
        &self,
        event: &InputEvent,
        interaction: &mut InteractionState,
        state: &mut WidgetStateStore,
        now: Instant,
    ) -> DispatchResult<M> {
        let mut msgs = Vec::new();
        let mut actions: Vec<EngineAction> = Vec::new();
        let mut dirty = false;

        match *event {
            InputEvent::PointerMove { x, y } => {
                interaction.pointer_pos = Some((x, y));
                if let Some(sb_key) = interaction.scrollbar_dragging {
                    if let Some(entry) = self
                        .hits
                        .iter()
                        .rev()
                        .find(|e| e.key == Some(sb_key) && e.scrollable)
                    {
                        let next =
                            scrollbar_offset_for_y(entry, y, interaction.scrollbar_grab_offset);
                        if (next - interaction.scroll_offset(sb_key)).abs() > 0.1 {
                            interaction.set_scroll_offset(sb_key, next);
                            dirty = true;
                        }
                    }
                    return DispatchResult {
                        messages: msgs,
                        dirty,
                        actions,
                    };
                }
                if let Some(drag_key) = interaction.dragging {
                    if let Some(entry) = self.drag_entry(drag_key) {
                        let ev = DragEvent {
                            phase: DragPhase::Move,
                            origin: interaction.drag_origin.unwrap_or((x, y)),
                            pos: (x, y),
                            rect: entry.rect,
                        };
                        if let Some(on_local) = &entry.on_drag_local {
                            let mut cx = LocalEventCtx {
                                state,
                                interaction,
                                actions: &mut actions,
                                dirty: false,
                                now,
                            };
                            on_local(ev, &mut cx);
                        }
                        if let Some(on_gesture) = &entry.on_drag_gesture
                            && let Some(m) = on_gesture(ev)
                        {
                            msgs.push(m);
                        }
                        dirty = true;
                    }
                    return DispatchResult {
                        messages: msgs,
                        dirty,
                        actions,
                    };
                }
                let new_hover = self.top_interactive_at(x, y).and_then(|e| e.key);
                if new_hover != interaction.hovered {
                    interaction.hovered = new_hover;
                    dirty = true;
                }
                let new_hovered_keys = self.hovered_keys_at(x, y);
                if new_hovered_keys != interaction.hovered_keys {
                    let old_keys =
                        std::mem::replace(&mut interaction.hovered_keys, new_hovered_keys);
                    let mut cx = LocalEventCtx {
                        state,
                        interaction,
                        actions: &mut actions,
                        dirty: false,
                        now,
                    };
                    self.emit_hover_changes(
                        &old_keys,
                        &cx.interaction.hovered_keys.clone(),
                        &mut msgs,
                        &mut cx,
                    );
                    dirty |= cx.dirty || true;
                }
                let new_scroll_hover = self.top_scrollable_at(x, y).and_then(|e| e.key);
                if new_scroll_hover != interaction.scroll_hovered {
                    interaction.scroll_hovered = new_scroll_hover;
                    dirty = true;
                }
                interaction.cursor = self.cursor_at(x, y);
                if !dirty
                    && self
                        .hits
                        .iter()
                        .any(|e| e.track_pointer && e.contains(x, y))
                {
                    dirty = true;
                }
            }
            InputEvent::PointerLeave => {
                let last = interaction.pointer_pos.take();
                dirty |= interaction.pressed.take().is_some();
                interaction.pressed_button = None;
                if interaction.scrollbar_dragging.take().is_some() {
                    dirty = true;
                }
                if let Some(drag_key) = interaction.dragging.take() {
                    let origin = interaction.drag_origin.take();
                    if let Some(entry) = self.drag_entry(drag_key) {
                        let origin = origin.or(last).unwrap_or_default();
                        let ev = DragEvent {
                            phase: DragPhase::Cancel,
                            origin,
                            pos: last.unwrap_or(origin),
                            rect: entry.rect,
                        };
                        if let Some(on_local) = &entry.on_drag_local {
                            let mut cx = LocalEventCtx {
                                state,
                                interaction,
                                actions: &mut actions,
                                dirty: false,
                                now,
                            };
                            on_local(ev, &mut cx);
                        }
                        if let Some(on_gesture) = &entry.on_drag_gesture
                            && let Some(m) = on_gesture(ev)
                        {
                            msgs.push(m);
                        }
                    }
                    dirty = true;
                }
                if interaction.hovered.is_some() {
                    interaction.hovered = None;
                    dirty = true;
                }
                if !interaction.hovered_keys.is_empty() {
                    let old_keys = std::mem::take(&mut interaction.hovered_keys);
                    let mut cx = LocalEventCtx {
                        state,
                        interaction,
                        actions: &mut actions,
                        dirty: false,
                        now,
                    };
                    self.emit_hover_changes(&old_keys, &[], &mut msgs, &mut cx);
                    dirty = true;
                }
                if interaction.scroll_hovered.is_some() {
                    interaction.scroll_hovered = None;
                    dirty = true;
                }
                interaction.cursor = CursorShape::Default;
            }
            InputEvent::PointerDown { x, y, button } => {
                let button = PointerButton::from_code(button);
                interaction.pointer_pos = Some((x, y));
                if interaction.last_input_was_keyboard {
                    interaction.last_input_was_keyboard = false;
                    dirty = true;
                }
                // Dismiss topmost dismissible portal overlay if pointer lands outside it.
                if let Some(ov) = self
                    .overlays
                    .iter()
                    .rev()
                    .find(|ov| ov.dismiss.outside_click)
                    && !ov.rect.contains(x, y)
                {
                    let mut cx = LocalEventCtx {
                        state,
                        interaction,
                        actions: &mut actions,
                        dirty: false,
                        now,
                    };
                    ov.dismiss.fire(&mut cx, &mut msgs);
                    dirty |= cx.dirty;
                    // For a Popover (e.g. context menu), a secondary click outside
                    // dismisses the current menu AND falls through so right-clicking
                    // another item switches context menus in one click.
                    let switch_context_menu =
                        ov.layer == OverlayLayer::Popover && button == PointerButton::Secondary;
                    if (ov.layer == OverlayLayer::Modal || ov.focus_trap) && !switch_context_menu {
                        return DispatchResult {
                            messages: msgs,
                            dirty,
                            actions,
                        };
                    }
                }
                if button == PointerButton::Primary
                    && let Some((key, grab_offset, initial_scroll)) =
                        self.scrollbar_hit_at(x, y, interaction)
                {
                    interaction.scrollbar_dragging = Some(key);
                    interaction.scrollbar_grab_offset = grab_offset;
                    interaction.set_scroll_offset(key, initial_scroll);
                    interaction.pressed_button = Some(button);
                    dirty = true;
                    return DispatchResult {
                        messages: msgs,
                        dirty,
                        actions,
                    };
                }
                let top = self.top_interactive_at(x, y);
                if let Some(entry) = top {
                    if entry.focusable && interaction.focused != entry.key {
                        interaction.focused = entry.key;
                        self.sync_focused_path(interaction);
                        dirty = true;
                    }
                } else if interaction.focused.is_some() {
                    interaction.focused = None;
                    interaction.focused_keys.clear();
                    dirty = true;
                }
                let Some(entry) = self.top_handler_at(x, y, button) else {
                    return DispatchResult {
                        messages: msgs,
                        dirty,
                        actions,
                    };
                };
                // Track multi-click count (single/double/triple within 400ms & 6px).
                let click_count = if button == PointerButton::Primary {
                    let now = Instant::now();
                    let same_spot = interaction
                        .last_click_pos
                        .is_some_and(|(lx, ly)| (lx - x).hypot(ly - y) <= 6.0);
                    let within_time = interaction
                        .last_click_time
                        .is_some_and(|t| now.duration_since(t) <= Duration::from_millis(400));
                    let next = if same_spot && within_time {
                        (interaction.click_count % 3) + 1
                    } else {
                        1
                    };
                    interaction.last_click_pos = Some((x, y));
                    interaction.last_click_time = Some(now);
                    interaction.click_count = next;
                    next
                } else {
                    interaction.click_count = 1;
                    1
                };
                if button == PointerButton::Secondary
                    && let Some(on_sec) = &entry.on_secondary_click_local
                {
                    let mut cx = LocalEventCtx {
                        state,
                        interaction,
                        actions: &mut actions,
                        dirty: false,
                        now,
                    };
                    on_sec((x, y), &mut cx);
                }
                if let Some(on_down) = &entry.on_pointer_down_local {
                    let modifiers = interaction.modifiers;
                    let mut cx = LocalEventCtx {
                        state,
                        interaction,
                        actions: &mut actions,
                        dirty: false,
                        now,
                    };
                    on_down(
                        PointerDownLocal {
                            local: (x - entry.rect.x, y - entry.rect.y),
                            surface: (x, y),
                            button,
                            modifiers,
                            click_count,
                        },
                        &mut cx,
                    );
                }
                interaction.pressed_button = Some(button);
                if button == PointerButton::Primary && entry.is_draggable() {
                    interaction.dragging = entry.key;
                    interaction.pressed = entry.key;
                    interaction.drag_origin = Some((x, y));
                    let ev = DragEvent {
                        phase: DragPhase::Start,
                        origin: (x, y),
                        pos: (x, y),
                        rect: entry.rect,
                    };
                    if let Some(on_local) = &entry.on_drag_local {
                        let mut cx = LocalEventCtx {
                            state,
                            interaction,
                            actions: &mut actions,
                            dirty: false,
                            now,
                        };
                        on_local(ev, &mut cx);
                    }
                    if let Some(on_gesture) = &entry.on_drag_gesture
                        && let Some(m) = on_gesture(ev)
                    {
                        msgs.push(m);
                    }
                    dirty = true;
                } else {
                    // `input_opaque` with no handlers still records the press
                    // so a release over a lower interactive element cannot
                    // fire it (scrim-safe modal surfaces).
                    interaction.pressed = entry.key;
                    dirty = true;
                }
            }
            InputEvent::PointerUp { x, y, button } => {
                let button = PointerButton::from_code(button);
                let pressed_button = interaction.pressed_button.take();
                if pressed_button != Some(button) {
                    // Only the button that acquired a press can complete it.
                    // A dismissing press may already have removed its overlay.
                    interaction.pressed_button = pressed_button;
                    return DispatchResult {
                        messages: msgs,
                        dirty,
                        actions,
                    };
                }
                let was_sb_dragging = interaction.scrollbar_dragging.take();
                let was_dragging = interaction.dragging.take();
                let was_pressed = interaction.pressed.take();
                let origin = interaction.drag_origin.take();
                if was_sb_dragging.is_some() || was_dragging.is_some() || was_pressed.is_some() {
                    dirty = true;
                }
                if was_sb_dragging.is_some() {
                    return DispatchResult {
                        messages: msgs,
                        dirty,
                        actions,
                    };
                }
                if let Some(drag_key) = was_dragging {
                    if let Some(entry) = self.drag_entry(drag_key) {
                        let origin = origin.unwrap_or((x, y));
                        let ev = DragEvent {
                            phase: DragPhase::End,
                            origin,
                            pos: (x, y),
                            rect: entry.rect,
                        };
                        if let Some(on_local) = &entry.on_drag_local {
                            let mut cx = LocalEventCtx {
                                state,
                                interaction,
                                actions: &mut actions,
                                dirty: false,
                                now,
                            };
                            on_local(ev, &mut cx);
                        }
                        if let Some(on_gesture) = &entry.on_drag_gesture
                            && let Some(m) = on_gesture(ev)
                        {
                            msgs.push(m);
                        }
                        let moved = (x - origin.0).hypot(y - origin.1);
                        if moved <= CLICK_SLOP && entry.contains(x, y) {
                            let mut cx = LocalEventCtx {
                                state,
                                interaction,
                                actions: &mut actions,
                                dirty: false,
                                now,
                            };
                            fire_primary_click(entry, &mut cx, &mut msgs);
                            dirty |= cx.dirty;
                        }
                    }
                    return DispatchResult {
                        messages: msgs,
                        dirty,
                        actions,
                    };
                }
                if let Some(entry) = self.top_handler_at(x, y, button)
                    && entry.key == was_pressed
                {
                    if button == PointerButton::Primary {
                        let mut cx = LocalEventCtx {
                            state,
                            interaction,
                            actions: &mut actions,
                            dirty: false,
                            now,
                        };
                        fire_primary_click(entry, &mut cx, &mut msgs);
                        dirty |= cx.dirty;
                    } else if let Some(on_click) = entry.click_handler(button) {
                        msgs.push(on_click.call());
                    }
                }
            }
            InputEvent::Scroll { x, y, delta_y } => {
                let (m, d) = self.route_scroll(
                    x,
                    y,
                    ScrollDelta {
                        dx: 0.0,
                        dy: delta_y,
                    },
                    interaction,
                );
                return DispatchResult {
                    messages: m,
                    dirty: d,
                    actions,
                };
            }
            InputEvent::ScrollX { x, y, delta_x } => {
                let (m, d) = self.route_scroll(
                    x,
                    y,
                    ScrollDelta {
                        dx: delta_x,
                        dy: 0.0,
                    },
                    interaction,
                );
                return DispatchResult {
                    messages: m,
                    dirty: d,
                    actions,
                };
            }
            InputEvent::TouchpadScroll {
                x,
                y,
                delta_x,
                delta_y,
            } => {
                let (m, d) = self.route_touchpad_scroll(
                    x,
                    y,
                    ScrollDelta {
                        dx: delta_x,
                        dy: delta_y,
                    },
                    interaction,
                    now,
                );
                return DispatchResult {
                    messages: m,
                    dirty: d,
                    actions,
                };
            }
            InputEvent::ScrollStop {
                horizontal,
                vertical,
                ..
            } => {
                let mut d = interaction.stop_touchpad_scroll(horizontal, vertical, now);
                if horizontal {
                    let (committed_target, swipe_dirty) = interaction.swipe_back.finish(now);
                    d |= swipe_dirty;
                    if let Some(target_key) = committed_target
                        && let Some(entry) = self
                            .hits
                            .iter()
                            .rev()
                            .find(|e| e.key == Some(target_key) && e.on_back_click.is_some())
                        && let Some(on_back) = &entry.on_back_click
                    {
                        msgs.push(on_back.call());
                        d = true;
                    }
                }
                return DispatchResult {
                    messages: msgs,
                    dirty: d,
                    actions,
                };
            }
            InputEvent::KeyDown { key, modifiers, .. } => {
                if interaction.caps_lock != modifiers.caps_lock {
                    interaction.caps_lock = modifiers.caps_lock;
                    dirty = true;
                }
                if !interaction.last_input_was_keyboard {
                    interaction.last_input_was_keyboard = true;
                    dirty = true;
                }
                interaction.modifiers = modifiers;
                // Escape dismisses the topmost escape-dismissible portal overlay first.
                if key == Key::Escape
                    && let Some(ov) = self.overlays.iter().rev().find(|ov| ov.dismiss.escape)
                {
                    let mut cx = LocalEventCtx {
                        state,
                        interaction,
                        actions: &mut actions,
                        dirty: false,
                        now,
                    };
                    ov.dismiss.fire(&mut cx, &mut msgs);
                    dirty |= cx.dirty;
                    return DispatchResult {
                        messages: msgs,
                        dirty,
                        actions,
                    };
                }
                let mut cx = LocalEventCtx {
                    state,
                    interaction,
                    actions: &mut actions,
                    dirty: false,
                    now,
                };
                if let Some(m) = self.route_focused_key(event, &mut cx) {
                    msgs.push(m);
                    dirty = true;
                } else if cx.dirty {
                    dirty = true;
                } else if let Some(binding) = self.match_shortcut(key, modifiers, cx.interaction) {
                    binding.fire(&mut cx, &mut msgs);
                    dirty |= cx.dirty;
                } else if let Some(m) = self.route_surface_key(event) {
                    msgs.push(m);
                    dirty = true;
                } else if key == Key::Tab
                    && !modifiers.ctrl
                    && !modifiers.alt
                    && !modifiers.logo
                    && self.traverse_focus(modifiers.shift, cx.interaction)
                {
                    dirty = true;
                } else if let Some(m) = self.route_remaining_keys(event, &mut cx) {
                    msgs.push(m);
                    dirty = true;
                }
                dirty |= cx.dirty;
            }
            InputEvent::KeyUp { modifiers, .. } => {
                interaction.modifiers = modifiers;
                let mut cx = LocalEventCtx {
                    state,
                    interaction,
                    actions: &mut actions,
                    dirty: false,
                    now,
                };
                if let Some(m) = self.route_key(event, &mut cx) {
                    msgs.push(m);
                    dirty = true;
                }
                dirty |= cx.dirty;
            }
            InputEvent::Paste(_) => {
                let mut cx = LocalEventCtx {
                    state,
                    interaction,
                    actions: &mut actions,
                    dirty: false,
                    now,
                };
                if let Some(m) = self.route_focused_key(event, &mut cx) {
                    msgs.push(m);
                    dirty = true;
                }
                dirty |= cx.dirty;
            }
        }

        DispatchResult {
            messages: msgs,
            dirty,
            actions,
        }
    }

    fn match_shortcut(
        &self,
        key: Key,
        modifiers: super::Modifiers,
        interaction: &InteractionState,
    ) -> Option<&ShortcutBinding<M>> {
        let active_trap = self.focus_traps.last().copied();
        let active_scope = interaction.focused.and_then(|fk| {
            self.focus_order
                .iter()
                .find(|n| n.key == fk)
                .and_then(|n| n.scope)
        });
        // First prefer shortcuts inside the active focus scope (and trap).
        if let Some(scope) = active_scope
            && let Some(b) = self.shortcuts.iter().rev().find(|b| {
                active_trap.is_none_or(|t| b.trap == Some(t))
                    && b.scope == Some(scope)
                    && b.shortcut.matches(key, modifiers)
            })
        {
            return Some(b);
        }
        // Then unscoped shortcuts within the active trap (or global when no trap).
        self.shortcuts.iter().rev().find(|b| {
            active_trap.is_none_or(|t| b.trap == Some(t))
                && b.scope.is_none()
                && b.shortcut.matches(key, modifiers)
        })
    }

    fn route_focused_key(&self, event: &InputEvent, cx: &mut LocalEventCtx<'_>) -> Option<M> {
        let active_trap = self.focus_traps.last().copied();
        let focused = cx.interaction.focused.and_then(|focused| {
            self.hits.iter().rev().find(|e| {
                e.key == Some(focused)
                    && active_trap.is_none_or(|t| e.focus_trap == Some(t))
                    && (e.on_key.is_some() || e.on_key_local.is_some() || e.on_key_action.is_some())
            })
        })?;
        if let Some(on_action) = &focused.on_key_action {
            let (handled, msg) = on_action(event, cx);
            if handled {
                cx.dirty = true;
                return msg;
            }
        }
        if let Some(on_local) = &focused.on_key_local
            && on_local(event, cx)
        {
            cx.dirty = true;
            if let Some(on_key) = &focused.on_key {
                return on_key(event);
            }
            return None;
        }
        if let Some(on_key) = &focused.on_key {
            return on_key(event);
        }
        None
    }

    fn route_surface_key(&self, event: &InputEvent) -> Option<M> {
        let active_trap = self.focus_traps.last().copied();
        for entry in self.hits.iter().rev() {
            if active_trap.is_some_and(|t| entry.focus_trap != Some(t)) {
                continue;
            }
            if let Some(on_key) = &entry.on_surface_key
                && let Some(m) = on_key(event)
            {
                return Some(m);
            }
        }
        None
    }

    fn route_remaining_keys(&self, event: &InputEvent, cx: &mut LocalEventCtx<'_>) -> Option<M> {
        let active_trap = self.focus_traps.last().copied();
        let focused = cx.interaction.focused.and_then(|focused| {
            self.hits.iter().rev().find(|e| {
                e.key == Some(focused)
                    && (e.on_key.is_some() || e.on_key_local.is_some() || e.on_key_action.is_some())
            })
        });
        for entry in self.hits.iter().rev() {
            if focused.is_some_and(|f| std::ptr::eq(f, entry)) {
                continue;
            }
            if active_trap.is_some_and(|t| entry.focus_trap != Some(t)) {
                continue;
            }
            // Widget-local key handlers (`on_key_local` / `on_key_action`) only
            // fire on the focused element so unfocused editors never steal typing.
            if let Some(on_key) = &entry.on_key
                && let Some(m) = on_key(event)
            {
                return Some(m);
            }
        }
        None
    }

    fn route_unfocused_key(&self, event: &InputEvent, cx: &mut LocalEventCtx<'_>) -> Option<M> {
        self.route_surface_key(event)
            .or_else(|| self.route_remaining_keys(event, cx))
    }

    /// Focused `on_key` / `on_key_local`, then the topmost `on_surface_key`
    /// handlers, then the remaining `on_key` / `on_key_local` handlers from
    /// the top of the paint order.
    fn route_key(&self, event: &InputEvent, cx: &mut LocalEventCtx<'_>) -> Option<M> {
        if let Some(m) = self.route_focused_key(event, cx) {
            return Some(m);
        }
        if cx.dirty {
            return None;
        }
        self.route_unfocused_key(event, cx)
    }

    /// Offer a wheel step to the topmost `on_scroll` handler or scroll
    /// container under the pointer that wants it.
    fn route_scroll(
        &self,
        x: f32,
        y: f32,
        delta: ScrollDelta,
        interaction: &mut InteractionState,
    ) -> (Vec<M>, bool) {
        let mut barrier_scroller: Option<NodeKey> = None;
        for e in self.hits.iter().rev() {
            if !e.contains(x, y) {
                continue;
            }
            if let Some(anc) = barrier_scroller {
                // Below an `input_opaque` overlay only its own scroller is reachable.
                if e.key != Some(anc) || !(e.scrollable || e.scrollable_x) {
                    continue;
                }
            }
            if let Some(on_scroll) = &e.on_scroll
                && let Some(m) = on_scroll(delta)
            {
                return (vec![m], true);
            }
            if let Some(key) = e.key
                && ((e.scrollable && e.max_scroll_y() > 0.5)
                    || (e.scrollable_x && e.max_scroll_x() > 0.5))
            {
                return (Vec::new(), scroll_container(e, key, delta, interaction));
            }
            if e.input_opaque && barrier_scroller.is_none() {
                match e.scroll_ancestor {
                    Some(anc) => barrier_scroller = Some(anc),
                    None => break,
                }
            }
        }
        (Vec::new(), false)
    }

    fn route_touchpad_scroll(
        &self,
        x: f32,
        y: f32,
        delta: ScrollDelta,
        interaction: &mut InteractionState,
        now: Instant,
    ) -> (Vec<M>, bool) {
        let mut barrier_scroller: Option<NodeKey> = None;
        let mut consumed_x = false;
        let mut dirty = false;

        for e in self.hits.iter().rev() {
            if !e.contains(x, y) {
                continue;
            }
            if let Some(anc) = barrier_scroller
                && (e.key != Some(anc) || !(e.scrollable || e.scrollable_x))
            {
                continue;
            }
            if let Some(on_scroll) = &e.on_scroll
                && let Some(m) = on_scroll(delta)
            {
                return (vec![m], true);
            }
            let can_x = e.scrollable_x && e.max_scroll_x() > 0.5;
            let can_y = e.scrollable && e.max_scroll_y() > 0.5;
            if let Some(key) = e.key
                && (can_x || can_y)
            {
                consumed_x = can_x;
                dirty |= interaction.apply_touchpad_scroll(
                    key,
                    (delta.dx, delta.dy),
                    (e.max_scroll_x(), e.max_scroll_y()),
                    (can_x, can_y),
                    now,
                );
                break;
            }
            if e.input_opaque && barrier_scroller.is_none() {
                match e.scroll_ancestor {
                    Some(anc) => barrier_scroller = Some(anc),
                    None => break,
                }
            }
        }

        // If no horizontal scroll container consumed a dominant horizontal
        // touchpad gesture, drive 1:1 swipe-back on the owning `on_back_click`
        // target (e.g. the specific `NavigationView` where the swipe started).
        let target_key = interaction.swipe_back.target.or_else(|| {
            self.hits
                .iter()
                .rev()
                .find(|e| e.on_back_click.is_some() && e.contains(x, y))
                .and_then(|e| e.key)
        });
        if !consumed_x
            && let Some(target) = target_key
            && delta.dx.abs() > 0.01
            && (interaction.swipe_back.active || delta.dx.abs() > delta.dy.abs() * 1.15)
        {
            dirty |= interaction.swipe_back.sample(target, delta.dx, now);
        }

        (Vec::new(), dirty)
    }

    /// Hover enter/leave messages and local callbacks for keyed `on_hover` elements.
    fn emit_hover_changes(
        &self,
        old: &[NodeKey],
        new: &[NodeKey],
        msgs: &mut Vec<M>,
        cx: &mut LocalEventCtx<'_>,
    ) {
        let entry_for = |key: NodeKey| {
            self.hits.iter().rev().find(|e| {
                e.key == Some(key) && (e.on_hover.is_some() || e.on_hover_local.is_some())
            })
        };
        for &k in old.iter().filter(|k| !new.contains(k)) {
            if let Some(e) = entry_for(k) {
                if let Some(f) = &e.on_hover_local {
                    f(false, cx);
                }
                if let Some(f) = &e.on_hover {
                    msgs.push(f(false));
                }
            }
        }
        for &k in new.iter().filter(|k| !old.contains(k)) {
            if let Some(e) = entry_for(k) {
                if let Some(f) = &e.on_hover_local {
                    f(true, cx);
                }
                if let Some(f) = &e.on_hover {
                    msgs.push(f(true));
                }
            }
        }
    }

    fn drag_entry(&self, key: NodeKey) -> Option<&HitEntry<M>> {
        self.hits
            .iter()
            .rev()
            .find(|e| e.key == Some(key) && e.is_draggable())
    }

    fn top_interactive_at(&self, x: f32, y: f32) -> Option<&HitEntry<M>> {
        self.hits
            .iter()
            .rev()
            .find(|e| e.is_interactive() && e.contains(x, y))
    }

    /// Topmost entry under `(x, y)` that handles `button`, stopping at an
    /// `input_opaque` barrier (which itself counts, so a press on a modal card
    /// is recorded and cannot release onto the scrim below) and, for the
    /// primary button, at a focusable element such as a text field.
    fn top_handler_at(&self, x: f32, y: f32, button: PointerButton) -> Option<&HitEntry<M>> {
        self.hits
            .iter()
            .rev()
            .find(|e| {
                (e.handles(button)
                    || e.input_opaque
                    || (button == PointerButton::Primary && e.focusable))
                    && e.contains(x, y)
            })
            .filter(|e| e.handles(button) || e.input_opaque)
    }

    /// Topmost scrollable entry under `(x, y)`; an `input_opaque` overlay painted
    /// outside a scroll container blocks wheel events from reaching lower scroll
    /// containers, while `input_opaque` descendants inside a scroll container
    /// still route to their enclosing scroller.
    fn top_scrollable_at(&self, x: f32, y: f32) -> Option<&HitEntry<M>> {
        for e in self.hits.iter().rev() {
            if !e.contains(x, y) {
                continue;
            }
            if e.scrollable || e.scrollable_x {
                return Some(e);
            }
            if e.input_opaque {
                let anc = e.scroll_ancestor?;
                return self.hits.iter().rev().find(|h| {
                    (h.scrollable || h.scrollable_x) && h.key == Some(anc) && h.contains(x, y)
                });
            }
        }
        None
    }

    /// All keyed hit entries under `(x, y)` from topmost down, stopping after
    /// the first `input_opaque` entry so modal overlays shield lower layers.
    fn hovered_keys_at(&self, x: f32, y: f32) -> Vec<NodeKey> {
        let mut keys = Vec::new();
        for e in self.hits.iter().rev() {
            if !e.contains(x, y) {
                continue;
            }
            if let Some(k) = e.key
                && !keys.contains(&k)
            {
                keys.push(k);
            }
            if e.input_opaque {
                break;
            }
        }
        keys
    }

    /// Hit-test the scrollbar strip of the topmost overflowing scroll container
    /// at `(x, y)`, returning `(key, grab_offset, initial_scroll)`.
    fn scrollbar_hit_at(
        &self,
        x: f32,
        y: f32,
        interaction: &InteractionState,
    ) -> Option<(NodeKey, f32, f32)> {
        let entry = self.top_scrollable_at(x, y)?;
        if !entry.scrollable {
            return None;
        }
        let key = entry.key?;
        let sb = entry.scrollbar;
        if entry.max_scroll_y() <= 0.5 || sb.width <= 0.0 || sb.color.a <= 0.0 {
            return None;
        }
        let hit_w = sb.width.max(12.0) + sb.margin + 2.0;
        if x < entry.rect.x + entry.rect.w - hit_w {
            return None;
        }
        let (track_h, thumb_h, max_scroll) =
            compute_scrollbar_geometry(entry.viewport_size.1, entry.content_height, sb);
        let cur = interaction.scroll_offset(key);
        let progress = (cur / max_scroll).clamp(0.0, 1.0);
        let local_y = (y - entry.rect.y) * entry.viewport_size.1 / entry.rect.h.max(0.001);
        let thumb_y = sb.track_inset + progress * (track_h - thumb_h);
        let (grab_offset, initial_scroll) = if local_y >= thumb_y && local_y <= thumb_y + thumb_h {
            (local_y - thumb_y, cur)
        } else {
            let grab = thumb_h * 0.5;
            (grab, scrollbar_offset_for_y(entry, y, grab))
        };
        Some((key, grab_offset, initial_scroll))
    }
}

/// Fire all primary-button click callbacks (`on_click_local`, `on_click_action`, `on_click`).
fn fire_primary_click<M>(entry: &HitEntry<M>, cx: &mut LocalEventCtx<'_>, msgs: &mut Vec<M>) {
    if let Some(on_local) = &entry.on_click_local {
        on_local(cx);
        cx.dirty = true;
    }
    if let Some(on_action) = &entry.on_click_action {
        if let Some(m) = on_action(cx) {
            msgs.push(m);
        }
        cx.dirty = true;
    }
    if let Some(on_click) = &entry.on_click {
        msgs.push(on_click.call());
    }
}

/// Apply `delta` to scroll container `e`. A vertical wheel step moves a
/// horizontal-only container sideways. Returns whether the offset changed.
fn scroll_container<M>(
    e: &HitEntry<M>,
    key: NodeKey,
    delta: ScrollDelta,
    interaction: &mut InteractionState,
) -> bool {
    let (dx, dy) = if e.scrollable {
        (delta.dx, delta.dy)
    } else {
        (delta.dx + delta.dy, 0.0)
    };
    let mut changed = false;
    if e.scrollable && dy != 0.0 {
        let cur = interaction.scroll_offset(key);
        let next = (cur + dy).clamp(0.0, e.max_scroll_y());
        if (next - cur).abs() > 0.01 {
            interaction.set_scroll_offset(key, next);
            changed = true;
        }
    }
    if e.scrollable_x && dx != 0.0 {
        let cur = interaction.scroll_offset_x(key);
        let next = (cur + dx).clamp(0.0, e.max_scroll_x());
        if (next - cur).abs() > 0.01 {
            interaction.set_scroll_offset_x(key, next);
            changed = true;
        }
    }
    changed
}

pub(super) fn compute_scrollbar_geometry(
    viewport_h: f32,
    content_h: f32,
    sb: ScrollbarStyle,
) -> (f32, f32, f32) {
    let track_h = (viewport_h - sb.track_inset * 2.0).max(8.0);
    let thumb_h = ((viewport_h / content_h) * track_h).clamp(sb.min_thumb.min(track_h), track_h);
    let max_scroll = (content_h - viewport_h).max(1.0);
    (track_h, thumb_h, max_scroll)
}

fn scrollbar_offset_for_y<M>(entry: &HitEntry<M>, y: f32, grab_offset: f32) -> f32 {
    let (track_h, thumb_h, max_scroll) =
        compute_scrollbar_geometry(entry.viewport_size.1, entry.content_height, entry.scrollbar);
    let travel = (track_h - thumb_h).max(1.0);
    let local_y = (y - entry.rect.y) * entry.viewport_size.1 / entry.rect.h.max(0.001);
    let thumb_top = local_y - entry.scrollbar.track_inset - grab_offset;
    ((thumb_top / travel).clamp(0.0, 1.0)) * max_scroll
}
