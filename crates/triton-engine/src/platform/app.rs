//! What an app declares to the runtime: its surfaces, the commands it returns,
//! and the [`ShellApp`] trait itself.

use std::collections::HashMap;
use std::fmt;
use std::hash::Hash;
use std::time::{Duration, Instant};

use smithay_client_toolkit::reexports::calloop::channel as calloop_channel;
use smithay_client_toolkit::shell::wlr_layer::{Anchor, KeyboardInteractivity, Layer};

use crate::anim::Animator;
use crate::error::EngineError;
use crate::image::ImageStore;
use crate::text::TextEngine;
use crate::ui::{
    BuiltFrame, Chord, Element, InteractionState, Modifiers, NodeKey, OverlayPlacement,
    RawInputEvent, ScrollMetrics, WidgetStateStore,
};

/// Surface sizing policy.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SurfaceSize {
    /// Automatically size the Wayland layer surface to match the rendered UI tree's
    /// natural Taffy dimensions (measured on the first frame and every subsequent frame).
    FitContent {
        /// Optional maximum logical bounds (width, height).
        max_w: Option<u32>,
        max_h: Option<u32>,
    },
    /// Fixed logical size `(width, height)`.
    Fixed(u32, u32),
    /// Stretch to fill the anchored edges (e.g., `TOP | BOTTOM | LEFT | RIGHT` for overlays).
    Stretch,
    /// Fixed maximum extent allocated once for spring-morphing surfaces:
    /// `layer.set_size` and the `wl_egl_window` are created at `(width, height)`
    /// and never resized during shape morphs, keeping `EGL_BUFFER_AGE_KHR` warm.
    /// Pair with `shaped_input` so input regions track the actual painted shape.
    StableExtent {
        /// Maximum logical width in px.
        width: u32,
        /// Maximum logical height in px.
        height: u32,
    },
}

impl SurfaceSize {
    /// The room a layer surface's content is laid out in, given the surface's
    /// current logical size: open where it fits its content, fixed elsewhere.
    pub(crate) fn avail(self, current: (f32, f32)) -> (Option<f32>, Option<f32>) {
        match self {
            Self::FitContent { max_w, max_h } => (max_w.map(|v| v as f32), max_h.map(|v| v as f32)),
            Self::Fixed(..) | Self::Stretch => (Some(current.0), Some(current.1)),
            Self::StableExtent { width, height } => (Some(width as f32), Some(height as f32)),
        }
    }
}

/// Metadata describing a connected display output.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OutputInfo {
    /// Compositor-assigned output name (e.g. `"eDP-1"`, `"DP-1"`).
    pub name: String,
    /// Logical dimensions `(width, height)` in compositor coordinates, if known.
    pub logical_size: Option<(u32, u32)>,
    /// Oriented physical dimensions `(width, height)` in pixels from the active
    /// `wl_output` mode, if known.
    pub physical_size: Option<(u32, u32)>,
    /// Logical position `(x, y)` in compositor coordinates, if known.
    pub logical_position: Option<(i32, i32)>,
    /// Integer scale factor reported by `wl_output` (at least `1`).
    pub scale_factor: i32,
}

impl OutputInfo {
    /// Construct an [`OutputInfo`] with a name and logical size at origin `(0, 0)` and scale `1`.
    pub fn new(name: impl Into<String>, logical_size: (u32, u32)) -> Self {
        Self {
            name: name.into(),
            logical_size: Some(logical_size),
            physical_size: None,
            logical_position: Some((0, 0)),
            scale_factor: 1,
        }
    }
}

/// What kind of Wayland surface a [`SurfaceSpec`] asks for.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub enum SurfaceKind {
    /// A `zwlr_layer_shell_v1` surface (bars, panels, OSDs). Every layout
    /// field of the spec applies.
    #[default]
    Layer,
    /// An `ext-session-lock-v1` lock surface covering one output: the lock
    /// screen or greeter. Declaring any lock surface locks the session; the
    /// session unlocks once the last one is gone from [`ShellApp::surfaces`]
    /// (after its linger, see [`SurfaceSpec::linger`]). The surface goes on
    /// [`SurfaceSpec::output`] (or the first output) and the compositor sizes
    /// it; `layer`, `anchor`, `margin`, `keyboard`, `exclusive_zone` and
    /// `sizing` are ignored. The outcome arrives in [`ShellApp::on_session_lock`].
    Lock,
    /// A plain `xdg_toplevel` window (the Settings app). `sizing` gives the
    /// initial size (`Fixed`; anything else starts at 960 × 640) and the
    /// compositor may resize it; the layer-only fields are ignored. A close
    /// request arrives in [`ShellApp::on_close_requested`].
    Window(WindowSpec),
    /// A Wayland `xdg_popup` anchored to a parent `xdg_toplevel` or
    /// `zwlr_layer_shell_v1` surface (Phase 5 · #118). Lets overflowing menus,
    /// popovers, and tooltips extend cleanly outside window/bar bounds while
    /// keeping `Material::Glass` blur, spring animations, and compositor
    /// flip/slide/resize constraint adjustments.
    Popup(PopupSpec),
}

/// Which live parent surface an [`SurfaceKind::Popup`] attaches to.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub enum PopupParent {
    /// Attach to the currently focused (or first live) `Window` or `Layer` surface.
    #[default]
    Focused,
    /// Attach to the live `Window` or `Layer` surface matching `namespace`
    /// (for windows, `WindowSpec::app_id`; for layer surfaces, `SurfaceSpec::namespace`).
    Namespace(String),
}

/// Anchor and constraint specification for a Wayland `xdg_popup` surface
/// (`SurfaceKind::Popup`, Phase 5 · #118).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PopupSpec {
    /// Parent `xdg_toplevel` or `zwlr_layer_shell_v1` surface.
    pub parent: PopupParent,
    /// Logical anchor rectangle `(x, y, w, h)` relative to the parent surface.
    pub anchor_rect: (i32, i32, i32, i32),
    /// Preferred logical popup size `(width, height)`.
    pub size: (u32, u32),
    /// Preferred placement relative to `anchor_rect` (translated to
    /// `xdg_positioner` anchor + gravity with automatic flip/slide/resize).
    pub placement: OverlayPlacement,
    /// Logical `(dx, dy)` offset from the anchor edge.
    pub offset: (i32, i32),
    /// Request an explicit `xdg_popup::grab` for interactive menus/popovers
    /// (`false` for non-interactive hover tooltips).
    pub grab: bool,
    /// Request reactive repositioning on `xdg_positioner` v3+.
    pub reactive: bool,
}

impl Default for PopupSpec {
    fn default() -> Self {
        Self {
            parent: PopupParent::Focused,
            anchor_rect: (0, 0, 1, 1),
            size: (200, 120),
            placement: OverlayPlacement::BottomStart,
            offset: (0, 6),
            grab: true,
            reactive: true,
        }
    }
}

/// Title, app id and size limits of a [`SurfaceKind::Window`].
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct WindowSpec {
    pub title: String,
    /// Desktop-file id (`xdg_toplevel.set_app_id`).
    pub app_id: String,
    /// Smallest logical size the window accepts.
    pub min_size: Option<(u32, u32)>,
}

/// State of the session lock, reported to [`ShellApp::on_session_lock`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SessionLockEvent {
    /// The compositor locked the session. The lock surfaces already exist:
    /// they are created as soon as the lock is requested.
    Locked,
    /// The compositor refused the lock (another locker holds it, or the
    /// protocol is missing), or ended a lock it had granted. The lock
    /// surfaces are not shown. The engine asks again only after the app has
    /// dropped every lock surface from `surfaces()`.
    Denied,
    /// The session was unlocked after the last lock surface went away.
    Unlocked,
}

/// Wayland file drag-and-drop event (`wl_data_device` / `text/uri-list`),
/// delivered to [`ShellApp::on_file_drop`] and [`super::DesktopApp::on_file_drop`].
#[derive(Debug, Clone, PartialEq)]
pub enum FileDropEvent {
    /// A drag carrying file URIs (`text/uri-list`) entered the surface at logical `pos`.
    Entered { pos: (f32, f32) },
    /// The dragged files moved to logical `pos` over the surface.
    Moved { pos: (f32, f32) },
    /// The drag left the surface without dropping.
    Left,
    /// Local files were dropped onto the surface at logical `pos`.
    Dropped {
        pos: (f32, f32),
        paths: Vec<std::path::PathBuf>,
    },
}

/// Space kept between a layer surface and the edges it is anchored to, in
/// logical px.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct SurfaceMargin {
    pub top: i32,
    pub right: i32,
    pub bottom: i32,
    pub left: i32,
}

/// Declarative specification of one surface: a layer surface by default, or
/// a lock surface or window (see [`SurfaceKind`]).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SurfaceSpec {
    pub namespace: String,
    pub layer: Layer,
    pub anchor: Anchor,
    pub margin: SurfaceMargin,
    pub keyboard: KeyboardInteractivity,
    pub exclusive_zone: i32,
    pub sizing: SurfaceSize,
    /// If true, pointer events outside painted input rects pass through to windows below.
    pub shaped_input: bool,
    /// The output to put this surface on, by name. `None` lets the
    /// compositor choose (for a lock surface: the first output without one).
    /// A named output that is not there is never swapped for another: the
    /// surface is made when that output appears.
    pub output: Option<String>,
    /// Layer surface, lock surface or window.
    pub kind: SurfaceKind,
    /// Keep the surface after it leaves [`ShellApp::surfaces`] until every
    /// [`crate::Animator::presence`] in its view has finished exiting, so the
    /// app can drop a surface the moment it is dismissed and its exit still
    /// plays. While lingering the surface takes no pointer or keyboard input,
    /// `view` keeps being called for it, and listing it again revives it
    /// where it stands. Capped at 3 s; [`ShellApp::on_surface_removed`] fires
    /// when it is finally destroyed.
    pub linger: bool,
}

impl Default for SurfaceSpec {
    /// A top-layer, content-sized, shaped-input layer surface with an empty
    /// namespace, no anchor and no margins.
    fn default() -> Self {
        Self {
            namespace: String::new(),
            layer: Layer::Top,
            anchor: Anchor::empty(),
            margin: SurfaceMargin::default(),
            keyboard: KeyboardInteractivity::None,
            exclusive_zone: 0,
            sizing: SurfaceSize::FitContent {
                max_w: None,
                max_h: None,
            },
            shaped_input: true,
            output: None,
            kind: SurfaceKind::Layer,
            linger: false,
        }
    }
}

impl SurfaceSpec {
    /// Cover one output, including space reserved by panels.
    pub fn fullscreen_overlay(namespace: impl Into<String>, output: impl Into<String>) -> Self {
        Self {
            namespace: namespace.into(),
            output: Some(output.into()),
            layer: Layer::Overlay,
            anchor: Anchor::TOP | Anchor::BOTTOM | Anchor::LEFT | Anchor::RIGHT,
            sizing: SurfaceSize::Stretch,
            exclusive_zone: -1,
            keyboard: KeyboardInteractivity::Exclusive,
            shaped_input: false,
            ..Self::default()
        }
    }

    /// A session-lock surface on `output` (`None` = the first output). See
    /// [`SurfaceKind::Lock`].
    pub fn lock(namespace: impl Into<String>, output: Option<String>) -> Self {
        Self {
            namespace: namespace.into(),
            layer: Layer::Overlay,
            keyboard: KeyboardInteractivity::Exclusive,
            sizing: SurfaceSize::Stretch,
            shaped_input: false,
            output,
            kind: SurfaceKind::Lock,
            ..Self::default()
        }
    }

    /// An `xdg_toplevel` window starting at `size` logical px. See
    /// [`SurfaceKind::Window`].
    pub fn window(window: WindowSpec, size: (u32, u32)) -> Self {
        Self {
            namespace: window.app_id.clone(),
            keyboard: KeyboardInteractivity::OnDemand,
            sizing: SurfaceSize::Fixed(size.0, size.1),
            shaped_input: false,
            kind: SurfaceKind::Window(window),
            ..Self::default()
        }
    }

    /// A Wayland `xdg_popup` anchored to a parent window or layer surface.
    /// See [`SurfaceKind::Popup`].
    pub fn popup(popup: PopupSpec) -> Self {
        let size = (popup.size.0.max(1), popup.size.1.max(1));
        Self {
            namespace: "triton-popup".into(),
            keyboard: if popup.grab {
                KeyboardInteractivity::OnDemand
            } else {
                KeyboardInteractivity::None
            },
            sizing: SurfaceSize::Fixed(size.0, size.1),
            shaped_input: false,
            kind: SurfaceKind::Popup(popup),
            ..Self::default()
        }
    }

    /// Target a specific Wayland output by name (e.g. `"eDP-1"`).
    #[must_use]
    pub fn on_output(mut self, output: impl Into<String>) -> Self {
        self.output = Some(output.into());
        self
    }

    /// Linger after removal until the view's presences finish exiting (see
    /// [`Self::linger`]).
    #[must_use]
    pub fn lingering(mut self) -> Self {
        self.linger = true;
        self
    }
}

/// Per-surface frame timing summary collected by the runtime.
#[derive(Debug, Clone)]
pub struct SurfaceMetrics {
    pub frames: u64,
    pub logical_size: (u32, u32),
    pub buffer_size: (u32, u32),
    pub scale: f32,
    pub interval_ms_mean: f64,
    pub interval_ms_p50: f64,
    pub interval_ms_p95: f64,
    pub interval_ms_max: f64,
}

/// Responsive horizontal window size class (Libadwaita / M3 breakpoints).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum SizeClass {
    /// Narrow / mobile / single-column tiled (`< 600` logical px).
    Compact,
    /// Medium / half-tiled (`600..960` logical px).
    Medium,
    /// Wide / desktop (`>= 960` logical px).
    Expanded,
}

impl SizeClass {
    /// Classify a logical window width in px into [`SizeClass`].
    pub fn from_width(width: u32) -> Self {
        if width < 600 {
            Self::Compact
        } else if width < 960 {
            Self::Medium
        } else {
            Self::Expanded
        }
    }
}

/// Context passed into [`ShellApp::view`].
pub struct ViewContext<'a> {
    pub now: Instant,
    pub logical_size: (u32, u32),
    pub scale: f32,
    /// Whether this window/surface currently has focus (activated toplevel or
    /// keyboard focus). Used for Mica focus-settling and active chrome state.
    pub window_focused: bool,
    /// Whether this window is tiled by the compositor (`xdg_toplevel` tiled
    /// state). Used by CSD chrome to adapt corner radii and window controls.
    pub window_tiled: bool,
    /// Whether this window is fullscreen (`xdg_toplevel` fullscreen state).
    pub window_fullscreen: bool,
    /// Whether this window is maximized (`xdg_toplevel` maximized state).
    pub window_maximized: bool,
    pub interaction: &'a InteractionState,
    /// Per-surface keyed widget-local ephemeral state store (GC'd on unmount).
    pub state: &'a mut WidgetStateStore,
    /// Current hierarchical scope prefix for [`Self::scope`] / [`Self::key`].
    pub scope: Option<NodeKey>,
    pub text: &'a mut TextEngine,
    pub anim: &'a mut Animator,
    /// CPU-side image registry; views can inspect [`ImageStore::dimensions`]
    /// to size elements from source pixel dimensions.
    pub images: &'a ImageStore,
}

impl ViewContext<'_> {
    pub fn desktop_preferences(&self) -> crate::DesktopPreferences {
        self.state.preferences.clone()
    }

    pub fn can_maximize(&self) -> bool {
        self.state
            .decoration
            .is_none_or(|(_, _, maximize)| maximize)
    }

    /// None when the compositor owns the frame, or a tiled/fullscreen window
    /// has no chrome. Otherwise returns support for minimize and maximize.
    pub fn client_window_controls(&self) -> Option<(bool, bool)> {
        let (client, minimize, maximize) = self.state.decoration.unwrap_or((true, true, true));
        (client && !self.window_tiled && !self.window_fullscreen).then_some((minimize, maximize))
    }
}

/// The interaction and animation state borrowed by interactive widgets.
pub struct WidgetContext<'a> {
    pub interaction: &'a InteractionState,
    pub anim: &'a mut Animator,
}

impl ViewContext<'_> {
    pub fn widgets(&mut self) -> WidgetContext<'_> {
        WidgetContext {
            interaction: self.interaction,
            anim: self.anim,
        }
    }

    /// Push a hierarchical key scope for the duration of `f` so nested widgets
    /// derive collision-free [`NodeKey`]s via [`Self::key`] without threading
    /// manual string prefixes.
    pub fn scope<R>(&mut self, segment: impl Hash, f: impl FnOnce(&mut Self) -> R) -> R {
        let prev = self.scope;
        self.scope = Some(match prev {
            Some(parent) => parent.child(segment),
            None => NodeKey::from_hash(segment),
        });
        let out = f(self);
        self.scope = prev;
        out
    }

    /// Derive a [`NodeKey`] scoped under the current [`Self::scope`] stack.
    pub fn key(&self, part: impl Hash) -> NodeKey {
        match self.scope {
            Some(parent) => parent.child(part),
            None => NodeKey::from_hash(part),
        }
    }

    /// Access (and default-initialize) typed widget-local state for `key`.
    pub fn state<T: Default + 'static>(&mut self, key: impl Into<NodeKey>) -> &mut T {
        self.state.get_or_default(key.into())
    }

    /// Access (and initialize with `init`) typed widget-local state for `key`.
    pub fn state_or<T: 'static>(
        &mut self,
        key: impl Into<NodeKey>,
        init: impl FnOnce() -> T,
    ) -> &mut T {
        self.state.get_or_insert_with(key.into(), init)
    }

    /// Access typed widget-local state for a key derived from the current
    /// [`Self::scope`] and `part`.
    pub fn scoped_state<T: Default + 'static>(&mut self, part: impl Hash) -> &mut T {
        let key = self.key(part);
        self.state.get_or_default(key)
    }

    /// Access typed widget-local state for a scoped key with a custom initializer.
    pub fn scoped_state_or<T: 'static>(
        &mut self,
        part: impl Hash,
        init: impl FnOnce() -> T,
    ) -> &mut T {
        let key = self.key(part);
        self.state.get_or_insert_with(key, init)
    }

    /// Responsive horizontal [`SizeClass`] derived from `self.logical_size.0`.
    pub fn size_class(&self) -> SizeClass {
        SizeClass::from_width(self.logical_size.0)
    }

    /// Current vertical scroll offset of scroll container `key`.
    pub fn scroll_offset(&self, key: impl Into<NodeKey>) -> f32 {
        self.interaction.scroll_offset(key.into())
    }

    /// Live scroll geometry and edge flags for scroll container `key`.
    pub fn scroll_metrics(&self, key: impl Into<NodeKey>) -> ScrollMetrics {
        self.interaction.scroll_metrics(key.into())
    }

    /// Whether scroll container `key` is at the top edge.
    pub fn is_scrolled_top(&self, key: impl Into<NodeKey>) -> bool {
        self.interaction.is_scrolled_top(key.into())
    }

    /// Whether scroll container `key` is at the bottom edge.
    pub fn is_scrolled_bottom(&self, key: impl Into<NodeKey>) -> bool {
        self.interaction.is_scrolled_bottom(key.into())
    }

    /// Schedule a one-shot redraw at `deadline` (for idle-safe widget timers
    /// like tooltip hover delays or toast expiry without spinning vsync).
    pub fn schedule_redraw_at(&mut self, deadline: Instant) {
        self.state.schedule_redraw_at(deadline);
    }

    /// Schedule a one-shot redraw `delay` from `self.now`.
    pub fn schedule_redraw_in(&mut self, delay: Duration) {
        self.state.schedule_redraw_at(self.now + delay);
    }
}

impl fmt::Debug for ViewContext<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ViewContext")
            .field("logical_size", &self.logical_size)
            .field("scale", &self.scale)
            .field("window_focused", &self.window_focused)
            .field("window_tiled", &self.window_tiled)
            .field("window_fullscreen", &self.window_fullscreen)
            .field("window_maximized", &self.window_maximized)
            .finish()
    }
}

/// Input capture configuration for [`AppCommand::SetInputGrab`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct InputGrab {
    /// Lock the pointer to the surface (`zwp_pointer_constraints_v1`) and stream
    /// unaccelerated relative deltas (`zwp_relative_pointer_v1`) to `on_raw_input`.
    pub lock_pointer: bool,
    /// Inhibit compositor keyboard shortcuts (`zwp_keyboard_shortcuts_inhibit_v1`)
    /// so keys like `Super` and `Alt+Tab` reach `on_raw_input`.
    pub inhibit_shortcuts: bool,
}

/// Commands an app may return from [`ShellApp::update`] or [`ShellApp::on_timer`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AppCommand<Id, Timer> {
    /// Request a redraw on a specific surface.
    Redraw(Id),
    /// Request a redraw on all live surfaces.
    RedrawAll,
    /// Focus a widget key on a specific surface.
    Focus(Id, crate::ui::NodeKey),
    /// Scroll every scroll container around the element keyed `NodeKey` on
    /// surface `Id` just enough to show it, on the next frame (see
    /// [`InteractionState::request_scroll_into_view`]).
    ScrollIntoView(Id, crate::ui::NodeKey),
    /// [`Self::ScrollIntoView`] with a choice of where the element lands, e.g.
    /// [`crate::ui::ScrollAlign::Center`] to keep a selection centred (see
    /// [`InteractionState::request_scroll_into_view_aligned`]).
    ScrollIntoViewAligned(Id, crate::ui::NodeKey, crate::ui::ScrollAlign),
    /// Schedule a one-shot timer callback after `delay` with caller-defined `tag`.
    /// Re-scheduling an already-active `tag` refreshes its deadline.
    ScheduleTimer { tag: Timer, delay: Duration },
    /// Cancel the timer scheduled for `tag` (no-op if absent).
    CancelTimer(Timer),
    /// Pause the timer for `tag`, freezing its remaining duration (e.g. hover).
    PauseTimer(Timer),
    /// Resume a paused timer for `tag` at `now + remaining`.
    ResumeTimer(Timer),
    /// Toggle global reduced-motion mode (swaps springs for 120 ms fades and disables shakes).
    SetReduceMotion(bool),
    /// Record a keyboard shortcut on this surface: the compositor is asked to
    /// leave its own shortcuts alone while the surface has the keyboard, and
    /// each key pressed with what is held goes to [`ShellApp::on_chord`]
    /// rather than to the UI. `None` ends it.
    RecordShortcut(Option<Id>),
    /// Ask the compositor for an xdg-activation token, on the strength of the
    /// latest click or key, so another application may raise itself. The
    /// answer goes to [`ShellApp::on_activation_token`] with the same number.
    /// Issue it before removing the surface that was clicked.
    RequestActivation(u64),
    /// Focus/raise surface `id` using an `xdg-activation-v1` token (e.g. a
    /// token forwarded from a secondary launch via [`super::SingleInstance`]).
    ActivateSurface { id: Id, token: String },
    /// Copy plain UTF-8 text to the Wayland clipboard (`wl_data_device` selection).
    CopyClipboard(String),
    /// Read UTF-8 text from the Wayland clipboard (`wl_data_device` selection
    /// offer) without blocking the event loop and deliver [`crate::InputEvent::Paste`]
    /// to the focused element on surface `Id`.
    RequestClipboardPaste(Id),
    /// Publish plain UTF-8 text to the Wayland primary selection
    /// (`zwp_primary_selection_v1`) for middle-click paste.
    SetPrimarySelection(String),
    /// Read UTF-8 text from the Wayland primary selection
    /// (`zwp_primary_selection_v1`) without blocking and deliver
    /// [`crate::InputEvent::Paste`] to the focused element on surface `Id`.
    RequestPrimaryPaste(Id),
    /// Hold or release a Wayland compositor idle inhibitor
    /// (`zwp_idle_inhibit_manager_v1`) so compositor idle timers (such as
    /// `ext-idle-notify-v1`) stay paused while active.
    SetIdleInhibit(bool),
    /// Capture raw keyboard and/or pointer input on a surface for an embedded
    /// VM viewport or game (`zwp_pointer_constraints_v1`, `zwp_relative_pointer_v1`,
    /// `zwp_keyboard_shortcuts_inhibit_v1`). While active on a surface, keyboard
    /// events route exclusively to [`ShellApp::on_raw_input`] instead of UI widgets.
    /// Pass `None` to release the grab.
    SetInputGrab(Option<(Id, InputGrab)>),
    /// Toggle fullscreen on a desktop window (`xdg_toplevel::set_fullscreen` / `unset_fullscreen`).
    /// No-op on layer-shell or lock surfaces.
    SetFullscreen(Id, bool),
    /// Toggle maximized state on a desktop window (`xdg_toplevel::set_maximized` / `unset_maximized`).
    /// No-op on layer-shell or lock surfaces.
    SetMaximized(Id, bool),
    /// Minimize a desktop window (`xdg_toplevel::set_minimized`).
    /// No-op on layer-shell or lock surfaces.
    MinimizeWindow(Id),
    /// Begin an interactive CSD drag-to-move on a desktop window (`xdg_toplevel::move_`).
    /// Uses the latest pointer/touch serial; no-op on layer-shell or lock surfaces.
    StartWindowMove(Id),
    /// Exit the event loop cleanly.
    Quit,
}

/// Application trait implemented by Triton shell surfaces in 100% safe Rust.
pub trait ShellApp: 'static {
    /// Desktop adapters opt into startup activation and the Settings portal.
    const DESKTOP_APP: bool = false;

    /// Stable storage key for a persistent toplevel. Shell surfaces are transient.
    fn window_state_key(&self, _id: Self::SurfaceId) -> Option<&'static str> {
        None
    }
    type SurfaceId: Copy + Eq + Hash + Send + Sync + fmt::Debug + 'static;
    type Message: fmt::Debug + 'static;
    /// Names the app's timers (see [`AppCommand::ScheduleTimer`]).
    type Timer: Copy + Eq + Hash + fmt::Debug + 'static;

    /// Declare all surfaces that should currently exist. Adding an ID creates the
    /// layer surface; removing an ID tears it down cleanly.
    fn surfaces(&self) -> Vec<(Self::SurfaceId, SurfaceSpec)>;

    /// Build the declarative UI tree for `id`.
    fn view(&self, id: Self::SurfaceId, ctx: &mut ViewContext<'_>) -> Element<Self::Message>;

    /// Handle a message emitted by UI interaction on `id`.
    fn update(
        &mut self,
        id: Self::SurfaceId,
        msg: Self::Message,
        now: Instant,
    ) -> Vec<AppCommand<Self::SurfaceId, Self::Timer>>;

    /// Return `true` while `id` has an active spring/animation requiring vsync frames.
    /// When `false`, the engine stops requesting `wl_surface.frame` callbacks (0% idle CPU).
    fn is_animating(&self, id: Self::SurfaceId, now: Instant) -> bool;

    /// Optional initial commands executed right after the event loop starts.
    fn on_start(&mut self, _now: Instant) -> Vec<AppCommand<Self::SurfaceId, Self::Timer>> {
        Vec::new()
    }

    /// Optional callback invoked on startup with the initial output inventory
    /// and whenever Wayland outputs are added, updated, or removed.
    fn on_outputs_changed(
        &mut self,
        _outputs: &[OutputInfo],
        _now: Instant,
    ) -> Vec<AppCommand<Self::SurfaceId, Self::Timer>> {
        Vec::new()
    }

    /// Optional callback invoked when the pointer enters surface `id` at
    /// logical surface coordinates `pos`.
    fn on_pointer_enter(
        &mut self,
        _id: Self::SurfaceId,
        _pos: (f32, f32),
        _now: Instant,
    ) -> Vec<AppCommand<Self::SurfaceId, Self::Timer>> {
        Vec::new()
    }

    /// Optional callback invoked when the pointer leaves surface `id`.
    fn on_pointer_leave(
        &mut self,
        _id: Self::SurfaceId,
        _now: Instant,
    ) -> Vec<AppCommand<Self::SurfaceId, Self::Timer>> {
        Vec::new()
    }

    /// The keyboard modifiers changed while surface `id` has keyboard focus,
    /// and once when it takes the keyboard, with the modifiers held at that
    /// moment (e.g. `Alt` still down from the `Alt+Tab` that opened a
    /// switcher). That call comes from the `wl_keyboard.modifiers` event that
    /// follows `enter`, so it is never stale, and it is made even when
    /// nothing differs from what the engine last saw.
    /// [`crate::ui::InputEvent::KeyUp`] reports the releases themselves.
    fn on_modifiers(
        &mut self,
        _id: Self::SurfaceId,
        _modifiers: Modifiers,
        _now: Instant,
    ) -> Vec<AppCommand<Self::SurfaceId, Self::Timer>> {
        Vec::new()
    }

    /// A toplevel can now parent portal dialogs. Use this handle with
    /// `FileDialogRequest::parent_window` or `SaveFileRequest::parent_window`
    /// until this surface is removed.
    fn on_portal_parent(&mut self, _id: Self::SurfaceId, _handle: String) {}

    /// The answer to [`AppCommand::RequestActivation`]. `None` when the
    /// compositor hands out no tokens or nothing was clicked or typed yet.
    fn on_activation_token(
        &mut self,
        _request: u64,
        _token: Option<String>,
        _now: Instant,
    ) -> Vec<AppCommand<Self::SurfaceId, Self::Timer>> {
        Vec::new()
    }

    /// A key was pressed while recording a shortcut (see
    /// [`AppCommand::RecordShortcut`]). Modifiers pressed alone are not
    /// reported.
    fn on_chord(
        &mut self,
        _id: Self::SurfaceId,
        _chord: &Chord,
        _now: Instant,
    ) -> Vec<AppCommand<Self::SurfaceId, Self::Timer>> {
        Vec::new()
    }

    /// The session lock changed state (see [`SurfaceKind::Lock`]).
    fn on_session_lock(
        &mut self,
        _event: SessionLockEvent,
        _now: Instant,
    ) -> Vec<AppCommand<Self::SurfaceId, Self::Timer>> {
        Vec::new()
    }

    /// The compositor asked window `id` to close (see [`SurfaceKind::Window`]).
    /// Nothing happens unless the app drops it from `surfaces()`.
    fn on_close_requested(
        &mut self,
        _id: Self::SurfaceId,
        _now: Instant,
    ) -> Vec<AppCommand<Self::SurfaceId, Self::Timer>> {
        Vec::new()
    }

    /// File drag-and-drop (`wl_data_device` / `text/uri-list`) over surface `id`.
    fn on_file_drop(
        &mut self,
        _id: Self::SurfaceId,
        _event: FileDropEvent,
        _now: Instant,
    ) -> Vec<AppCommand<Self::SurfaceId, Self::Timer>> {
        Vec::new()
    }

    /// Low-level Wayland input event (raw evdev scancodes, `zwp_relative_pointer_v1`
    /// deltas, `zwp_pointer_constraints_v1` lock state, and `axis_value120` smooth
    /// scrolling) on surface `id`.
    fn on_raw_input(
        &mut self,
        _id: Self::SurfaceId,
        _event: RawInputEvent,
        _now: Instant,
    ) -> Vec<AppCommand<Self::SurfaceId, Self::Timer>> {
        Vec::new()
    }

    /// Surface `id` was destroyed after leaving `surfaces()` (once its linger,
    /// if any, ended), or the compositor closed it.
    fn on_surface_removed(
        &mut self,
        _id: Self::SurfaceId,
        _now: Instant,
    ) -> Vec<AppCommand<Self::SurfaceId, Self::Timer>> {
        Vec::new()
    }

    /// Optional callback for timers scheduled via [`AppCommand::ScheduleTimer`].
    fn on_timer(
        &mut self,
        _tag: Self::Timer,
        _now: Instant,
    ) -> Vec<AppCommand<Self::SurfaceId, Self::Timer>> {
        Vec::new()
    }

    /// Optional callback invoked right after layout completes for surface `id`,
    /// providing the resolved frame geometry and current HiDPI scale factor.
    fn on_layout(
        &mut self,
        _id: Self::SurfaceId,
        _frame: &BuiltFrame<Self::Message>,
        _scale: f32,
        _now: Instant,
    ) {
    }

    /// Optional hook to insert, update, or remove images in the engine's
    /// [`ImageStore`] (wallpapers, album art, avatars, screencopy frames).
    ///
    /// Called after `on_start`, after `update`, after `on_timer`, and before
    /// every `view`, giving apps `&mut self` + `&mut ImageStore` without
    /// `RefCell`. Queued uploads/deletions are drained to the GPU on the next
    /// rendered frame.
    fn sync_images(&mut self, _images: &mut ImageStore) {}

    /// Consume the latest streaming images immediately before building a
    /// surface. Unlike sync_images, this never runs just to process input.
    fn sync_frame_images(&mut self, _images: &mut ImageStore) {}

    /// Called once right before the event loop exits, with per-surface metrics.
    fn on_exit(&mut self, _metrics: &HashMap<Self::SurfaceId, SurfaceMetrics>) {}
}

/// Thread-safe sender for pushing typed external events into a running
/// [`ShellApp`] event loop (or a [`crate::HeadlessSession`]) without polling.
pub struct EventSender<E> {
    tx: calloop_channel::SyncSender<E>,
}

impl<E> Clone for EventSender<E> {
    fn clone(&self) -> Self {
        Self {
            tx: self.tx.clone(),
        }
    }
}

impl<E> fmt::Debug for EventSender<E> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("EventSender").finish_non_exhaustive()
    }
}

impl<E> EventSender<E> {
    /// Enqueue `event` and immediately wake the receiving `calloop` event loop.
    ///
    /// Waits while a few thousand events are already queued: a stalled loop
    /// slows its senders down instead of growing without end.
    pub fn send(&self, event: E) -> Result<(), EngineError> {
        self.tx
            .send(event)
            .map_err(|e| EngineError::EventLoop(format!("external event send failed: {e}")))
    }
}

/// Receiving end of a `calloop`-backed external event channel created by [`event_channel`].
///
/// Pass to [`super::run_with_events`] for live Wayland execution, or drain
/// deterministically inside [`crate::HeadlessSession::drain_events`].
pub struct EventReceiver<E> {
    pub(crate) rx: calloop_channel::Channel<E>,
}

impl<E> fmt::Debug for EventReceiver<E> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("EventReceiver").finish_non_exhaustive()
    }
}

impl<E> EventReceiver<E> {
    /// Non-blocking receive of the next queued external event, if any.
    pub fn try_recv(&self) -> Option<E> {
        self.rx.try_recv().ok()
    }

    /// Drain all currently queued external events in FIFO order without blocking.
    pub fn drain(&self) -> Vec<E> {
        let mut out = Vec::new();
        while let Some(ev) = self.try_recv() {
            out.push(ev);
        }
        out
    }
}

/// External events that may wait for the loop before a sender is made to wait.
const EVENT_BACKLOG: usize = 4096;

/// Create a `calloop`-backed external event channel `(EventSender, EventReceiver)`.
///
/// Background threads (IPC streams, Unix socket servers, async image decoders)
/// clone [`EventSender`] to wake the shell's `calloop` event loop with 0% idle CPU.
pub fn event_channel<E: Send + 'static>() -> (EventSender<E>, EventReceiver<E>) {
    let (tx, rx) = calloop_channel::sync_channel(EVENT_BACKLOG);
    (EventSender { tx }, EventReceiver { rx })
}
