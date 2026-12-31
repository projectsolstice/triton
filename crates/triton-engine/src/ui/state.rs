//! Keyed widget-local ephemeral state store (`WidgetStateStore`), internal
//! widget event context (`LocalEventCtx`), and engine-handled widget actions.
//!
//! Widgets (popovers, expanders, text fields, selectable labels, tooltips) can
//! store their own UI micro-state keyed by [`NodeKey`] without forcing the
//! application to define `State` fields or `Msg` variants. Keys that leave the
//! laid-out tree are garbage-collected automatically on [`WidgetStateStore::end_frame`].

use std::any::{Any, TypeId};
use std::collections::{HashMap, HashSet};
use std::fmt;
use std::time::{Duration, Instant};

use super::{InteractionState, NodeKey};

/// Window edge or corner for an interactive compositor resize
/// (`xdg_toplevel::resize`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ResizeEdge {
    Top,
    Bottom,
    Left,
    Right,
    TopLeft,
    TopRight,
    BottomLeft,
    BottomRight,
}

/// Engine-level side effect requested by an internal widget handler without
/// routing through `App::Message`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum EngineAction {
    /// Copy UTF-8 text to the Wayland clipboard (`wl_data_device` selection).
    CopyClipboard(String),
    /// Request an asynchronous clipboard paste (`wl_data_device` selection offer)
    /// to be delivered as [`crate::InputEvent::Paste`] to the focused element.
    RequestPaste,
    /// Move keyboard focus to a specific keyed element (or clear focus).
    SetFocus(Option<NodeKey>),
    /// Scroll enclosing scroll containers to bring `NodeKey` into view.
    ScrollIntoView(NodeKey),
    /// Begin an interactive compositor window move (`xdg_toplevel::move_`).
    StartWindowMove,
    /// Ask the compositor for its native menu at surface-local coordinates.
    ShowWindowMenu(i32, i32),
    /// Begin an interactive compositor window resize (`xdg_toplevel::resize`).
    StartWindowResize(ResizeEdge),
    /// Toggle maximized state on the current desktop window.
    ToggleMaximized,
    /// Toggle fullscreen state on the current desktop window.
    ToggleFullscreen,
    /// Minimize the current desktop window (`xdg_toplevel::set_minimized`).
    MinimizeWindow,
    /// Request closing the current desktop window (routes through `on_close_requested`).
    CloseWindow,
    /// Schedule a one-shot redraw after `Duration` without spinning vsync frames.
    ScheduleRedraw(Duration),
}

/// Typed, per-[`NodeKey`] ephemeral widget state store owned by each surface.
///
/// Mirrors [`crate::Animator`]: `begin_frame()` clears the live-key set,
/// every access during `view()` marks its key as seen, and `end_frame()`
/// drops entries for widgets that left the tree.
#[derive(Default)]
pub struct WidgetStateStore {
    pub(crate) preferences: crate::DesktopPreferences,
    pub(crate) window_menu: Option<bool>,
    pub(crate) decoration: Option<(bool, bool, bool)>,
    entries: HashMap<(NodeKey, TypeId), Box<dyn Any>>,
    seen: HashSet<NodeKey>,
    next_redraw_at: Option<Instant>,
}

impl fmt::Debug for WidgetStateStore {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("WidgetStateStore")
            .field("entries", &self.entries.len())
            .field("seen", &self.seen.len())
            .finish()
    }
}

impl WidgetStateStore {
    pub fn new() -> Self {
        Self::default()
    }

    /// Start a new frame; keys not touched before [`Self::end_frame`] will be
    /// garbage-collected.
    pub fn begin_frame(&mut self) {
        self.seen.clear();
    }

    /// Garbage-collect state belonging to widgets that were not seen this frame.
    pub fn end_frame(&mut self) {
        self.entries.retain(|(k, _), _| self.seen.contains(k));
    }

    /// Garbage-collect state based on the set of keys actually mounted in the
    /// laid-out tree (including portal overlays).
    ///
    /// - A mounted widget retains its state even if `view()` skipped reading it
    ///   for one frame.
    /// - A key read during `view()` that was never mounted on any element is
    ///   collected immediately.
    pub fn end_frame_with_mounted(&mut self, mounted: &HashSet<NodeKey>) {
        self.entries.retain(|(k, _), _| mounted.contains(k));
    }

    /// Mark `key` as alive for the current frame without reading or writing it.
    pub fn touch(&mut self, key: NodeKey) {
        self.seen.insert(key);
    }

    /// Read-only access to state of type `T` for `key`, marking `key` as seen.
    pub fn get<T: 'static>(&mut self, key: NodeKey) -> Option<&T> {
        self.seen.insert(key);
        self.entries
            .get(&(key, TypeId::of::<T>()))
            .and_then(|b| b.downcast_ref::<T>())
    }

    /// Read-only access without touching `seen` (for event handlers and tests).
    pub fn peek<T: 'static>(&self, key: NodeKey) -> Option<&T> {
        self.entries
            .get(&(key, TypeId::of::<T>()))
            .and_then(|b| b.downcast_ref::<T>())
    }

    /// Mutable access to state of type `T` for `key`, inserting `T::default()`
    /// on first access and marking `key` as seen.
    pub fn get_or_default<T: Default + 'static>(&mut self, key: NodeKey) -> &mut T {
        self.get_or_insert_with(key, T::default)
    }

    /// Mutable access to state of type `T` for `key`, inserting `init()` on
    /// first access and marking `key` as seen.
    pub fn get_or_insert_with<T: 'static>(
        &mut self,
        key: NodeKey,
        init: impl FnOnce() -> T,
    ) -> &mut T {
        self.seen.insert(key);
        let entry = self
            .entries
            .entry((key, TypeId::of::<T>()))
            .or_insert_with(|| Box::new(init()));
        entry
            .downcast_mut::<T>()
            .expect("WidgetStateStore TypeId key guarantees exact type")
    }

    /// Store `value` under `(key, TypeId::of::<T>())` and mark `key` as seen.
    pub fn set<T: 'static>(&mut self, key: NodeKey, value: T) {
        self.seen.insert(key);
        self.entries
            .insert((key, TypeId::of::<T>()), Box::new(value));
    }

    /// Mutate state of type `T` for `key` (default-initializing if absent).
    pub fn update<T: Default + 'static, R>(
        &mut self,
        key: NodeKey,
        f: impl FnOnce(&mut T) -> R,
    ) -> R {
        let val = self.get_or_default::<T>(key);
        f(val)
    }

    /// Remove state of type `T` for `key`, returning it if present.
    pub fn remove<T: 'static>(&mut self, key: NodeKey) -> Option<T> {
        self.entries
            .remove(&(key, TypeId::of::<T>()))
            .and_then(|b| b.downcast::<T>().ok())
            .map(|b| *b)
    }

    /// Number of stored `(NodeKey, TypeId)` entries.
    pub fn len(&self) -> usize {
        self.entries.len()
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    pub fn clear(&mut self) {
        self.entries.clear();
        self.seen.clear();
        self.next_redraw_at = None;
    }

    /// Record a one-shot redraw deadline (earliest deadline wins).
    pub fn schedule_redraw_at(&mut self, at: Instant) {
        self.next_redraw_at = Some(match self.next_redraw_at {
            Some(prev) => prev.min(at),
            None => at,
        });
    }

    /// Take and clear any one-shot redraw deadline requested during `view()`.
    pub fn take_scheduled_redraw(&mut self) -> Option<Instant> {
        self.next_redraw_at.take()
    }

    /// Inspect any pending one-shot redraw deadline without clearing it.
    pub fn peek_scheduled_redraw(&self) -> Option<Instant> {
        self.next_redraw_at
    }
}

/// Mutable context passed to internal widget event handlers (`on_click_local`,
/// `on_click_action`, `on_key_local`, `on_drag_local`, `on_hover_local`).
pub struct LocalEventCtx<'a> {
    pub state: &'a mut WidgetStateStore,
    pub interaction: &'a mut InteractionState,
    pub actions: &'a mut Vec<EngineAction>,
    pub dirty: bool,
    pub now: Instant,
}

impl LocalEventCtx<'_> {
    /// Timestamp of the event currently being dispatched.
    pub fn now(&self) -> Instant {
        self.now
    }

    /// Request a redraw on the current surface.
    pub fn mark_dirty(&mut self) {
        self.dirty = true;
    }

    /// Schedule a one-shot redraw after `delay` (0% idle CPU in between).
    pub fn schedule_redraw(&mut self, delay: Duration) {
        self.actions.push(EngineAction::ScheduleRedraw(delay));
    }

    /// Copy UTF-8 text to the Wayland clipboard.
    pub fn copy_clipboard(&mut self, text: impl Into<String>) {
        self.actions.push(EngineAction::CopyClipboard(text.into()));
    }

    /// Request clipboard paste (`InputEvent::Paste`) into the focused element.
    pub fn request_paste(&mut self) {
        self.actions.push(EngineAction::RequestPaste);
    }

    /// Move focus to `key` (or clear focus with `None`).
    pub fn set_focus(&mut self, key: Option<NodeKey>) {
        self.interaction.focused = key;
        self.actions.push(EngineAction::SetFocus(key));
        self.dirty = true;
    }

    /// Request enclosing scroll containers to bring `key` into view.
    pub fn scroll_into_view(&mut self, key: NodeKey) {
        self.interaction.request_scroll_into_view(key);
        self.actions.push(EngineAction::ScrollIntoView(key));
        self.dirty = true;
    }

    /// Begin an interactive CSD window drag-to-move on the current toplevel.
    pub fn start_window_move(&mut self) {
        self.actions.push(EngineAction::StartWindowMove);
    }

    /// Invoke the compositor menu during the triggering pointer press.
    pub fn show_window_menu(&mut self, (x, y): (f32, f32)) {
        if self.state.window_menu != Some(false) {
            self.actions.push(EngineAction::ShowWindowMenu(
                x.round() as i32,
                y.round() as i32,
            ));
        }
    }

    /// Begin an interactive CSD window resize from `edge` on the current toplevel.
    pub fn start_window_resize(&mut self, edge: ResizeEdge) {
        self.actions.push(EngineAction::StartWindowResize(edge));
    }

    /// Toggle maximized state on the current toplevel window.
    pub fn toggle_maximized(&mut self) {
        self.actions.push(EngineAction::ToggleMaximized);
        self.dirty = true;
    }

    /// Toggle fullscreen state on the current toplevel window.
    pub fn toggle_fullscreen(&mut self) {
        self.actions.push(EngineAction::ToggleFullscreen);
        self.dirty = true;
    }

    /// Minimize the current toplevel window.
    pub fn minimize_window(&mut self) {
        self.actions.push(EngineAction::MinimizeWindow);
    }

    /// Request closing the current toplevel window.
    pub fn close_window(&mut self) {
        self.actions.push(EngineAction::CloseWindow);
        self.dirty = true;
    }
}

/// Outcome of dispatching an [`crate::InputEvent`] with widget-local state.
#[derive(Debug)]
pub struct DispatchResult<M> {
    pub messages: Vec<M>,
    pub dirty: bool,
    pub actions: Vec<EngineAction>,
}

impl<M> Default for DispatchResult<M> {
    fn default() -> Self {
        Self {
            messages: Vec::new(),
            dirty: false,
            actions: Vec::new(),
        }
    }
}
