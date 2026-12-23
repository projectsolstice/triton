//! Declarative UI node tree, Taffy layout solver, and automatic interaction/hit-testing.
//!
//! Shell authors build UI in 100% safe Rust using [`col`], [`row`], [`box_`],
//! [`text`], [`icon`], and widgets in `triton-kit`. No manual `HitRect`
//! tables, no raw coordinates, no GL calls.

use std::collections::hash_map::DefaultHasher;
use std::hash::{Hash, Hasher};

mod element;
mod focus;
mod frame;
mod input;
mod interaction;
mod layout;
mod overlay;
mod paint;
pub mod reorder;
mod state;
mod virtual_scroll;

pub use element::{
    BlurRect, ClickActionHandler, ClickHandler, CursorShape, DragGestureHandler, Element,
    ElementContent, Handlers, HoverHandler, KeyActionHandler, KeyHandler, LocalClickHandler,
    LocalDragHandler, LocalHoverHandler, LocalKeyHandler, LocalPointerDownHandler,
    LocalSecondaryClickHandler, PathContent, PointerDownLocal, ScrollHandler, ScrollbarStyle,
    TextAlign, TextOverflow, VisualStyle, box_, col, icon, image, path, polyline, row, text,
};
pub use focus::{FocusNode, Shortcut, ShortcutBinding};
pub use frame::{BuiltFrame, HitEntry, NodeFlags, NodeInfo, NodeKind, ScrollUpdate};
pub use input::{
    Chord, DragEvent, DragPhase, InputEvent, Key, Modifiers, PointerButton, RawInputEvent,
    ScrollDelta,
};
pub use interaction::{
    AxisPhysics, InteractionState, ScrollAlign, ScrollMetrics, ScrollPhysics, SwipeBackState,
};
pub use layout::{LayoutTree, layout_and_paint, measure_tree, measure_tree_keyed};
pub use overlay::{
    ActiveOverlay, OverlayAlign, OverlayAnchor, OverlayDismiss, OverlayLayer, OverlayPlacement,
    OverlaySpec, PopupPromotion, detect_popup_overflow, place_overlay,
};
pub use state::{DispatchResult, EngineAction, LocalEventCtx, ResizeEdge, WidgetStateStore};
pub use virtual_scroll::{
    VirtualGrid, VirtualList, VirtualScrollState, virtual_grid, virtual_list,
    virtual_list_variable, virtual_scroll_to_index,
};

/// Stable widget identity used for hover, press, drag, focus, and scroll state.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct NodeKey(pub u64);

impl NodeKey {
    pub fn named(s: &str) -> Self {
        Self::from_hash(s)
    }

    /// Hash any `Hash` value into a [`NodeKey`].
    pub fn from_hash(value: impl Hash) -> Self {
        let mut h = DefaultHasher::new();
        value.hash(&mut h);
        Self(h.finish())
    }

    pub fn from_pair(prefix: &str, index: usize) -> Self {
        let mut h = DefaultHasher::new();
        prefix.hash(&mut h);
        index.hash(&mut h);
        Self(h.finish())
    }

    /// A key for one part of this node, such as an animated value it owns.
    pub fn child(self, part: impl Hash) -> Self {
        let mut h = DefaultHasher::new();
        self.0.hash(&mut h);
        part.hash(&mut h);
        Self(h.finish())
    }
}

impl From<&str> for NodeKey {
    fn from(s: &str) -> Self {
        Self::named(s)
    }
}

impl From<&String> for NodeKey {
    fn from(s: &String) -> Self {
        Self::named(s)
    }
}

impl From<String> for NodeKey {
    fn from(s: String) -> Self {
        Self::named(&s)
    }
}

/// `("row", index)` keys an item of a list, same as [`NodeKey::from_pair`].
impl From<(&str, usize)> for NodeKey {
    fn from((prefix, index): (&str, usize)) -> Self {
        Self::from_pair(prefix, index)
    }
}

impl From<u64> for NodeKey {
    fn from(v: u64) -> Self {
        Self(v)
    }
}
