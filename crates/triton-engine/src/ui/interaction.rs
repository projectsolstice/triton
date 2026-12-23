//! The per-surface interaction state the runtime keeps between frames.

use std::collections::HashMap;
use std::time::Instant;

use super::{CursorShape, Modifiers, NodeKey, PointerButton};

/// Live scroll geometry and edge flags recorded for a scroll container during
/// the most recent paint pass (and kept in sync as the user scrolls).
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct ScrollMetrics {
    pub offset_y: f32,
    pub max_scroll_y: f32,
    pub viewport_h: f32,
    pub content_h: f32,
    pub offset_x: f32,
    pub max_scroll_x: f32,
    pub viewport_w: f32,
    pub content_w: f32,
}

impl ScrollMetrics {
    /// Whether the vertical scroll position is at (or within 0.5 px of) the top edge.
    pub fn is_scrolled_top(&self) -> bool {
        self.offset_y <= 0.5
    }

    /// Whether the vertical scroll position is at (or within 0.5 px of) the bottom edge.
    pub fn is_scrolled_bottom(&self) -> bool {
        self.offset_y >= (self.max_scroll_y - 0.5).max(0.0)
    }

    /// Whether the horizontal scroll position is at (or within 0.5 px of) the left edge.
    pub fn is_scrolled_left(&self) -> bool {
        self.offset_x <= 0.5
    }

    /// Whether the horizontal scroll position is at (or within 0.5 px of) the right edge.
    pub fn is_scrolled_right(&self) -> bool {
        self.offset_x >= (self.max_scroll_x - 0.5).max(0.0)
    }

    /// Whether vertical content overflows the viewport.
    pub fn can_scroll_y(&self) -> bool {
        self.max_scroll_y > 0.5
    }

    /// Whether horizontal content overflows the viewport.
    pub fn can_scroll_x(&self) -> bool {
        self.max_scroll_x > 0.5
    }

    /// Normalized vertical scroll progress in `0.0..=1.0`.
    pub fn progress_y(&self) -> f32 {
        if self.max_scroll_y > 0.5 {
            (self.offset_y / self.max_scroll_y).clamp(0.0, 1.0)
        } else {
            0.0
        }
    }
}

/// Where a scroll container puts an element it brings into view (see
/// [`InteractionState::request_scroll_into_view_aligned`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ScrollAlign {
    /// Move by the least amount that shows the element, padding included;
    /// no motion when it is already visible.
    #[default]
    Nearest,
    /// Put the element's centre at the viewport's centre, as far as the
    /// content allows.
    Center,
}

/// Persistent per-surface interaction state owned by the engine runtime.
#[derive(Debug, Default)]
pub struct InteractionState {
    pub hovered: Option<NodeKey>,
    /// Keyed elements under the pointer from topmost downward, stopping at any
    /// `input_opaque` barrier. Lets containers (e.g. hover-pausing toasts or
    /// menus) detect pointer presence even over interactive children.
    pub hovered_keys: Vec<NodeKey>,
    pub pressed: Option<NodeKey>,
    pub dragging: Option<NodeKey>,
    /// Active scrollbar thumb drag target, if the user is dragging a scroll
    /// container's scrollbar directly.
    pub scrollbar_dragging: Option<NodeKey>,
    pub scrollbar_grab_offset: f32,
    pub focused: Option<NodeKey>,
    /// Ancestor key chain down to [`Self::focused`] (for `is_focused_within`).
    pub focused_keys: Vec<NodeKey>,
    /// `true` when the most recent user input was a keyboard event (drives
    /// `:focus-visible` so keyboard navigation paints crisp focus rings while
    /// pointer clicks do not).
    pub last_input_was_keyboard: bool,
    /// Saved focus targets for active focus traps `(trap_key, previous_focus)`
    /// so dismissing a modal/popover restores focus to the trigger element.
    pub focus_restore_stack: Vec<(NodeKey, Option<NodeKey>)>,
    /// The topmost scroll container under the pointer, if any. Unlike
    /// [`Self::hovered`] this also tracks non-interactive children, so it is
    /// always set while the pointer is anywhere over a scroll viewport.
    pub scroll_hovered: Option<NodeKey>,
    pub scroll_offsets: HashMap<NodeKey, f32>,
    /// Horizontal offsets of `scroll_x()` containers.
    pub scroll_offsets_x: HashMap<NodeKey, f32>,
    /// Last painted geometry and edge state for each keyed scroll container.
    pub scroll_metrics: HashMap<NodeKey, ScrollMetrics>,
    /// Active pointer cursor shape requested by the topmost hovered element.
    pub cursor: CursorShape,
    pub pointer_pos: Option<(f32, f32)>,
    /// Live keyboard Caps Lock latch state (synced from Wayland modifiers and
    /// [`InputEvent::KeyDown`]).
    pub caps_lock: bool,
    /// Modifiers held right now, kept live from the seat (including the state
    /// when the surface took the keyboard).
    pub modifiers: Modifiers,
    /// Button of the press in progress, if any.
    pub pressed_button: Option<PointerButton>,
    /// Multi-click tracking (for double-click word select and triple-click line select).
    pub last_click_pos: Option<(f32, f32)>,
    pub last_click_time: Option<Instant>,
    pub click_count: u8,
    /// Where the drag in progress began (see [`DragEvent::origin`]).
    pub drag_origin: Option<(f32, f32)>,
    /// Elements to bring into view on the next paint (see
    /// [`InteractionState::request_scroll_into_view`]). Cleared once resolved.
    pub scroll_into_view: Vec<(NodeKey, ScrollAlign)>,
}

impl InteractionState {
    pub fn is_hovered(&self, key: NodeKey) -> bool {
        self.hovered == Some(key)
    }

    /// Whether the pointer is anywhere within `key` (including over interactive
    /// descendants), respecting `input_opaque` barriers above it.
    pub fn is_hovered_within(&self, key: NodeKey) -> bool {
        self.hovered_keys.contains(&key)
    }

    /// Whether the pointer is anywhere over the scroll viewport of `key`,
    /// including over interactive children inside it.
    pub fn is_scroll_hovered(&self, key: NodeKey) -> bool {
        self.scroll_hovered == Some(key)
    }

    pub fn is_pressed(&self, key: NodeKey) -> bool {
        self.pressed == Some(key)
    }

    pub fn is_dragging(&self, key: NodeKey) -> bool {
        self.dragging == Some(key)
    }

    pub fn is_scrollbar_dragging(&self, key: NodeKey) -> bool {
        self.scrollbar_dragging == Some(key)
    }

    pub fn is_focused(&self, key: NodeKey) -> bool {
        self.focused == Some(key)
    }

    /// Whether `key` or any of its descendants currently holds keyboard focus.
    pub fn is_focused_within(&self, key: NodeKey) -> bool {
        self.focused == Some(key) || self.focused_keys.contains(&key)
    }

    /// Whether `key` is focused AND the user is navigating via keyboard
    /// (`:focus-visible`).
    pub fn is_focus_visible(&self, key: NodeKey) -> bool {
        self.focused == Some(key) && self.last_input_was_keyboard
    }

    pub fn caps_lock(&self) -> bool {
        self.caps_lock
    }

    pub fn scroll_offset(&self, key: NodeKey) -> f32 {
        self.scroll_offsets.get(&key).copied().unwrap_or(0.0)
    }

    pub fn set_scroll_offset(&mut self, key: NodeKey, offset: f32) {
        let clamped = offset.max(0.0);
        self.scroll_offsets.insert(key, clamped);
        if let Some(m) = self.scroll_metrics.get_mut(&key) {
            m.offset_y = clamped;
        }
    }

    pub fn scroll_offset_x(&self, key: NodeKey) -> f32 {
        self.scroll_offsets_x.get(&key).copied().unwrap_or(0.0)
    }

    pub fn set_scroll_offset_x(&mut self, key: NodeKey, offset: f32) {
        let clamped = offset.max(0.0);
        self.scroll_offsets_x.insert(key, clamped);
        if let Some(m) = self.scroll_metrics.get_mut(&key) {
            m.offset_x = clamped;
        }
    }

    /// Live scroll metrics for `key` from the most recent paint pass.
    pub fn scroll_metrics(&self, key: NodeKey) -> ScrollMetrics {
        self.scroll_metrics.get(&key).copied().unwrap_or_default()
    }

    /// Whether scroll container `key` is at the top edge (`offset_y <= 0.5`).
    pub fn is_scrolled_top(&self, key: NodeKey) -> bool {
        self.scroll_metrics(key).is_scrolled_top()
    }

    /// Whether scroll container `key` is at the bottom edge.
    pub fn is_scrolled_bottom(&self, key: NodeKey) -> bool {
        self.scroll_metrics(key).is_scrolled_bottom()
    }

    /// Current pointer cursor shape resolved from hovered elements.
    pub fn cursor(&self) -> CursorShape {
        self.cursor
    }

    /// Ask the next paint to scroll every scroll container enclosing the
    /// element keyed `key` just far enough that it is fully visible (nearest
    /// edge; no motion when it already is). Requests for keys not in the next
    /// frame are dropped.
    pub fn request_scroll_into_view(&mut self, key: NodeKey) {
        self.request_scroll_into_view_aligned(key, ScrollAlign::Nearest);
    }

    /// Like [`Self::request_scroll_into_view`], with a choice of where the
    /// element lands. [`ScrollAlign::Center`] moves even when the element is
    /// already visible. A later request for the same key replaces its alignment.
    pub fn request_scroll_into_view_aligned(&mut self, key: NodeKey, align: ScrollAlign) {
        if let Some(entry) = self.scroll_into_view.iter_mut().find(|(k, _)| *k == key) {
            entry.1 = align;
        } else {
            self.scroll_into_view.push((key, align));
        }
    }

    /// Modifiers held right now.
    pub fn modifiers(&self) -> Modifiers {
        self.modifiers
    }
}
