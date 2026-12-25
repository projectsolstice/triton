//! Batteries-included desktop application root (Phase 2 · #113):
//! - [`ApplicationWindow`] / [`application_window`]: declarative root element
//!   giving any desktop app native fullscreen (`F11`), `0px` tiled/fullscreen
//!   corners, standard shortcuts (`Ctrl+Q`, `Ctrl+W`, `Alt+Left`, `Ctrl+,`),
//!   managed [`ToastQueue`] and [`AlertDialog`] overlays, and focus/tiling
//!   awareness with zero per-app boilerplate.
//! - [`LiveThemeWatcher`]: lightweight, zero-dependency live watcher for
//!   Triton's `$XDG_STATE_HOME/triton/palette.json` (wallpaper-derived Dark/Light
//!   scheme + optional `reduce_motion` flag).
//! - [`TritonApp`] & [`ApplicationHost`] / [`run_triton_app`]: batteries-included
//!   [`DesktopApp`] adapter that automatically loads and live-reloads the Triton
//!   system [`Theme`] and `reduce_motion` setting.

use std::ffi::{OsStr, OsString};
use std::fmt;
use std::fs;
use std::hash::Hash;
use std::mem::MaybeUninit;
use std::os::unix::ffi::OsStrExt as _;
use std::path::PathBuf;
use std::time::{Instant, SystemTime};

use crate::Theme;
use crate::feedback::{AlertDialog, ToastQueue, with_alert_dialog, with_toast_overlay};
use rustix::fs::inotify::{self, CreateFlags, WatchFlags};
use triton_design::material::{self, ShadowToken};
use triton_design::shape::{CORNER_SMOOTHING, RADII};
use triton_engine::ui::{
    ClickHandler, CursorShape, Element, Key, NodeKey, ResizeEdge, Shortcut, box_, col, row,
};
use triton_engine::{
    AppCommand, DesktopApp, DesktopWindow, EngineError, FileDropEvent, ImageStore, Modifiers,
    RawInputEvent, SurfaceMetrics, ViewContext, WindowSpec, event_channel, run_desktop_with_events,
};

/// Thickness (logical px) of floating CSD edge resize hit strips.
const RESIZE_EDGE_PX: f32 = 6.0;
/// Size (logical px) of floating CSD corner resize hit targets.
const RESIZE_CORNER_PX: f32 = 10.0;

// ── ApplicationWindow ────────────────────────────────────────────────────────

/// Standard desktop shortcut policy for [`ApplicationWindow`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct WindowShortcuts {
    /// Toggle Wayland fullscreen on `F11` (set `false` for VM viewports / games
    /// that capture function keys).
    pub fullscreen_f11: bool,
    /// Close / quit window on `Ctrl+Q`.
    pub quit_ctrl_q: bool,
    /// Close window on `Ctrl+W`.
    pub close_ctrl_w: bool,
}

impl Default for WindowShortcuts {
    fn default() -> Self {
        Self {
            fullscreen_f11: true,
            quit_ctrl_q: true,
            close_ctrl_w: true,
        }
    }
}

/// Batteries-included Libadwaita-class `AdwApplicationWindow` root wrapper.
///
/// Handles:
/// - `0px` outer corner radius when tiled, maximized, or fullscreen (`20px` when floating).
/// - Standard desktop shortcuts (`F11` fullscreen, `Ctrl+Q` quit, `Ctrl+W` close,
///   optional `Alt+Left` back, optional `Ctrl+,` preferences).
/// - Managed overlay host for [`ToastQueue`] and [`AlertDialog`] (plus any
///   nested `Popover`, `ComboRow`, or `Tooltip` portals).
pub struct ApplicationWindow<'a, M> {
    pub key: NodeKey,
    pub content: Element<M>,
    pub shortcuts: WindowShortcuts,
    /// Mount 6px/10px CSD edge/corner resize strips when floating (default `true`).
    /// Set `false` for compositor-resized windows (e.g. shell-hosted Settings/Monitor).
    pub resize_handles: bool,
    /// Optional custom handler for `Ctrl+Q` (defaults to `EngineAction::CloseWindow`).
    pub on_quit: Option<ClickHandler<M>>,
    /// Optional custom handler for `Ctrl+W` (defaults to `EngineAction::CloseWindow`).
    pub on_close: Option<ClickHandler<M>>,
    /// Optional handler for `Alt+Left` back navigation.
    pub on_back: Option<ClickHandler<M>>,
    /// Optional handler for `Ctrl+,` preferences dialog/page.
    pub on_preferences: Option<ClickHandler<M>>,
    /// Managed non-blocking toast queue rendered on `OverlayLayer::Toast`.
    pub toasts: Option<&'a ToastQueue<M>>,
    /// Optional message emitted when the user clicks a toast's close button.
    pub on_toast_dismiss: Option<ClickHandler<M>>,
    /// Optional active blocking [`AlertDialog`] rendered on `OverlayLayer::Modal`.
    pub alert: Option<AlertDialog<M>>,
}

impl<'a, M> ApplicationWindow<'a, M> {
    pub fn new(key: impl Into<NodeKey>, content: Element<M>) -> Self {
        Self {
            key: key.into(),
            content,
            shortcuts: WindowShortcuts::default(),
            resize_handles: true,
            on_quit: None,
            on_close: None,
            on_back: None,
            on_preferences: None,
            toasts: None,
            on_toast_dismiss: None,
            alert: None,
        }
    }

    #[must_use]
    pub fn shortcuts(mut self, shortcuts: WindowShortcuts) -> Self {
        self.shortcuts = shortcuts;
        self
    }

    #[must_use]
    pub fn allow_fullscreen_shortcut(mut self, allow: bool) -> Self {
        self.shortcuts.fullscreen_f11 = allow;
        self
    }

    #[must_use]
    pub fn resize_handles(mut self, enabled: bool) -> Self {
        self.resize_handles = enabled;
        self
    }

    #[must_use]
    pub fn on_quit(mut self, handler: impl Into<ClickHandler<M>>) -> Self {
        self.on_quit = Some(handler.into());
        self
    }

    #[must_use]
    pub fn on_close(mut self, handler: impl Into<ClickHandler<M>>) -> Self {
        self.on_close = Some(handler.into());
        self
    }

    #[must_use]
    pub fn on_back(mut self, handler: impl Into<ClickHandler<M>>) -> Self {
        self.on_back = Some(handler.into());
        self
    }

    #[must_use]
    pub fn on_preferences(mut self, handler: impl Into<ClickHandler<M>>) -> Self {
        self.on_preferences = Some(handler.into());
        self
    }

    #[must_use]
    pub fn toasts(mut self, queue: &'a ToastQueue<M>) -> Self {
        self.toasts = Some(queue);
        self
    }

    #[must_use]
    pub fn on_toast_dismiss(mut self, handler: impl Into<ClickHandler<M>>) -> Self {
        self.on_toast_dismiss = Some(handler.into());
        self
    }

    #[must_use]
    pub fn alert(mut self, dialog: AlertDialog<M>) -> Self {
        self.alert = Some(dialog);
        self
    }
}

/// Build an [`ApplicationWindow`] root element.
pub fn application_window<M: 'static>(
    theme: &Theme,
    ctx: &mut ViewContext<'_>,
    spec: ApplicationWindow<'_, M>,
) -> Element<M> {
    crate::require_key(spec.key, "application_window");
    let key = spec.key;
    let s = &theme.scheme;

    let flat_edges = ctx.window_tiled || ctx.window_fullscreen || ctx.window_maximized;
    let radius = if flat_edges { RADII.tiled } else { RADII.lg };

    let mut surface = col()
        .w_full()
        .h_full()
        .bg(s.surface)
        .rounded(radius)
        .smoothing(if flat_edges { 0.0 } else { CORNER_SMOOTHING })
        .clip()
        .child(spec.content);

    if !flat_edges {
        let rim = material::border(theme.variant);
        let shadow = if ctx.window_focused {
            ShadowToken::FLOATING_LARGE
        } else {
            ShadowToken::RAISED
        };
        surface = surface
            .top_highlight(material::surface_rim(theme.variant))
            .border(1.0, rim)
            .shadow(shadow);
    }

    let mut root = box_().id(key).w_full().h_full().child(surface);

    // Interactive floating resize edges & corners (disabled when tiled,
    // maximized, or fullscreen).
    if !flat_edges && spec.resize_handles {
        root = attach_resize_handles(root, key);
    }

    // Standard desktop shortcuts.
    if spec.shortcuts.fullscreen_f11 {
        root = root.shortcut_local(Shortcut::plain(Key::F11), |cx| {
            cx.toggle_fullscreen();
        });
    }
    if spec.shortcuts.quit_ctrl_q {
        if let Some(on_quit) = spec.on_quit {
            root = root.shortcut(Shortcut::ctrl(Key::Char('q')), on_quit);
        } else {
            root = root.shortcut_local(Shortcut::ctrl(Key::Char('q')), |cx| {
                cx.close_window();
            });
        }
    }
    if spec.shortcuts.close_ctrl_w {
        if let Some(on_close) = spec.on_close {
            root = root.shortcut(Shortcut::ctrl(Key::Char('w')), on_close);
        } else {
            root = root.shortcut_local(Shortcut::ctrl(Key::Char('w')), |cx| {
                cx.close_window();
            });
        }
    }
    if let Some(on_back) = spec.on_back {
        root = root.shortcut(Shortcut::alt(Key::Left), on_back);
    }
    if let Some(on_prefs) = spec.on_preferences {
        root = root.shortcut(Shortcut::ctrl(Key::Char(',')), on_prefs);
    }

    // Managed ToastOverlay.
    if let Some(queue) = spec.toasts {
        root = with_toast_overlay(
            root,
            key.child("toasts"),
            queue,
            spec.on_toast_dismiss,
            theme,
            ctx,
        );
    }

    // Managed AlertDialog.
    if let Some(dialog) = spec.alert {
        root = with_alert_dialog(root, true, dialog, theme, ctx);
    }

    root
}

fn attach_resize_handles<M: 'static>(root: Element<M>, key: NodeKey) -> Element<M> {
    let edge_handle = |name: &'static str, edge: ResizeEdge, cursor: CursorShape| {
        box_()
            .id(key.child(name))
            .semantic_role("resize-handle")
            .cursor(cursor)
            .input_opaque()
            .on_pointer_down_local(move |_, cx| {
                cx.start_window_resize(edge);
            })
    };

    let top_row = row()
        .w_full()
        .h(RESIZE_EDGE_PX)
        .child(
            edge_handle("resize-tl", ResizeEdge::TopLeft, CursorShape::NwseResize)
                .size(RESIZE_CORNER_PX, RESIZE_EDGE_PX),
        )
        .child(
            edge_handle("resize-top", ResizeEdge::Top, CursorShape::NsResize)
                .flex_1()
                .h_full(),
        )
        .child(
            edge_handle("resize-tr", ResizeEdge::TopRight, CursorShape::NeswResize)
                .size(RESIZE_CORNER_PX, RESIZE_EDGE_PX),
        );

    let middle_row = row()
        .w_full()
        .flex_1()
        .child(
            edge_handle("resize-left", ResizeEdge::Left, CursorShape::EwResize)
                .w(RESIZE_EDGE_PX)
                .h_full(),
        )
        .child(box_().flex_1().h_full())
        .child(
            edge_handle("resize-right", ResizeEdge::Right, CursorShape::EwResize)
                .w(RESIZE_EDGE_PX)
                .h_full(),
        );

    let bottom_row = row()
        .w_full()
        .h(RESIZE_EDGE_PX)
        .child(
            edge_handle("resize-bl", ResizeEdge::BottomLeft, CursorShape::NeswResize)
                .size(RESIZE_CORNER_PX, RESIZE_EDGE_PX),
        )
        .child(
            edge_handle("resize-bottom", ResizeEdge::Bottom, CursorShape::NsResize)
                .flex_1()
                .h_full(),
        )
        .child(
            edge_handle(
                "resize-br",
                ResizeEdge::BottomRight,
                CursorShape::NwseResize,
            )
            .size(RESIZE_CORNER_PX, RESIZE_EDGE_PX),
        );

    let overlay = col()
        .id(key.child("resize-handles"))
        .absolute()
        .inset_all(0.0)
        .w_full()
        .h_full()
        .child(top_row)
        .child(middle_row)
        .child(bottom_row);

    root.child(overlay)
}

// ── LiveThemeWatcher ─────────────────────────────────────────────────────────

/// Default path to Triton's persisted preferences JSON (`$XDG_CONFIG_HOME/triton/config.json`).
fn default_config_path() -> Option<PathBuf> {
    let base = std::env::var_os("XDG_CONFIG_HOME")
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".config")))?;
    Some(base.join("triton").join("config.json"))
}

/// Live watcher for Triton's system `palette.json` (wallpaper-derived
/// Dark/Light [`Theme`]) and `config.json` (`appearance.reduce_motion`).
#[derive(Debug, Clone)]
pub struct LiveThemeWatcher {
    palette_path: Option<PathBuf>,
    config_path: Option<PathBuf>,
    palette_stamp: Option<(Option<SystemTime>, u64)>,
    config_stamp: Option<(Option<SystemTime>, u64)>,
    theme: Theme,
    reduce_motion: bool,
}

impl Default for LiveThemeWatcher {
    fn default() -> Self {
        Self::new()
    }
}

impl LiveThemeWatcher {
    /// Load the initial Triton system theme from [`Theme::palette_path()`] and
    /// `reduce_motion` from `$XDG_CONFIG_HOME/triton/config.json`.
    pub fn new() -> Self {
        Self::from_paths(Theme::palette_path(), default_config_path())
    }

    /// Construct a watcher pointed at an explicit `palette.json` path (for tests).
    pub fn from_path(path: PathBuf) -> Self {
        Self::from_paths(Some(path), None)
    }

    /// Construct a watcher pointed at explicit `palette.json` and `config.json`
    /// paths (for tests and custom environments).
    pub fn from_paths(palette_path: Option<PathBuf>, config_path: Option<PathBuf>) -> Self {
        let mut watcher = Self {
            palette_path,
            config_path,
            palette_stamp: None,
            config_stamp: None,
            theme: Theme::dark(),
            reduce_motion: false,
        };
        let _ = watcher.poll();
        watcher
    }

    /// Construct a deterministic watcher pinned to a fixed [`Theme`] and
    /// `reduce_motion` setting (reads no host files; ideal for headless tests
    /// and [`crate::verify`]).
    pub fn fixed(theme: Theme, reduce_motion: bool) -> Self {
        Self {
            palette_path: None,
            config_path: None,
            palette_stamp: None,
            config_stamp: None,
            theme,
            reduce_motion,
        }
    }

    pub fn theme(&self) -> &Theme {
        &self.theme
    }

    pub fn reduce_motion(&self) -> bool {
        self.reduce_motion
    }

    /// Files watched by this instance (for inotify registration).
    pub fn watched_paths(&self) -> Vec<PathBuf> {
        self.palette_path
            .iter()
            .chain(self.config_path.iter())
            .cloned()
            .collect()
    }

    /// Check `palette.json` and `config.json` and reload whichever changed.
    /// Returns `true` when either the theme or `reduce_motion` changed.
    pub fn poll(&mut self) -> bool {
        let mut changed = false;

        if let Some(path) = &self.palette_path
            && let Ok(meta) = fs::metadata(path)
        {
            let stamp = (meta.modified().ok(), meta.len());
            if self.palette_stamp != Some(stamp)
                && let Ok(raw) = fs::read_to_string(path)
            {
                self.palette_stamp = Some(stamp);
                if let Some(next) = Theme::from_palette_json(&raw)
                    && next != self.theme
                {
                    self.theme = next;
                    changed = true;
                }
                // Fallback: if no config.json is configured, honor a top-level
                // `reduce_motion` field inside palette.json.
                if self.config_path.is_none()
                    && let Ok(json) = serde_json::from_str::<serde_json::Value>(&raw)
                    && let Some(rm) = json
                        .get("reduce_motion")
                        .and_then(serde_json::Value::as_bool)
                    && rm != self.reduce_motion
                {
                    self.reduce_motion = rm;
                    changed = true;
                }
            }
        }

        if let Some(path) = &self.config_path
            && let Ok(meta) = fs::metadata(path)
        {
            let stamp = (meta.modified().ok(), meta.len());
            if self.config_stamp != Some(stamp)
                && let Ok(raw) = fs::read_to_string(path)
            {
                self.config_stamp = Some(stamp);
                if let Ok(json) = serde_json::from_str::<serde_json::Value>(&raw)
                    && let Some(rm) = json
                        .get("appearance")
                        .and_then(|a| a.get("reduce_motion"))
                        .and_then(serde_json::Value::as_bool)
                    && rm != self.reduce_motion
                {
                    self.reduce_motion = rm;
                    changed = true;
                }
            }
        }

        changed
    }
}

// ── TritonApp & ApplicationHost ──────────────────────────────────────────────

/// High-level desktop application trait that automatically receives the live
/// Triton system [`Theme`], `reduce_motion` updates, and [`ApplicationWindow`]
/// desktop defaults via [`ApplicationHost`].
pub trait TritonApp: 'static {
    type Message: fmt::Debug + 'static;
    type Timer: Copy + Eq + Hash + fmt::Debug + 'static;

    fn window(&self) -> (WindowSpec, (u32, u32));

    fn view(&self, theme: &Theme, ctx: &mut ViewContext<'_>) -> Element<Self::Message>;

    /// Whether [`ApplicationHost`] should automatically wrap [`Self::view`] in
    /// [`ApplicationWindow`] (rounded/tiled corners, floating resize handles,
    /// unfocused shadow settling, and standard `F11`/`Ctrl+Q`/`Ctrl+W` shortcuts).
    ///
    /// Return `false` if your `view()` constructs its own [`ApplicationWindow`]
    /// (e.g. to attach a `ToastQueue` or `AlertDialog`).
    fn wrap_window(&self) -> bool {
        true
    }

    /// Shortcut policy applied when [`Self::wrap_window`] is `true`.
    fn shortcuts(&self) -> WindowShortcuts {
        WindowShortcuts::default()
    }

    fn update(
        &mut self,
        msg: Self::Message,
        now: Instant,
    ) -> Vec<AppCommand<DesktopWindow, Self::Timer>>;

    fn is_animating(&self, _now: Instant) -> bool {
        false
    }

    fn on_start(&mut self, _now: Instant) -> Vec<AppCommand<DesktopWindow, Self::Timer>> {
        Vec::new()
    }

    fn on_timer(
        &mut self,
        _tag: Self::Timer,
        _now: Instant,
    ) -> Vec<AppCommand<DesktopWindow, Self::Timer>> {
        Vec::new()
    }

    fn on_close_requested(&mut self, _now: Instant) -> Vec<AppCommand<DesktopWindow, Self::Timer>> {
        vec![AppCommand::Quit]
    }

    fn on_file_drop(
        &mut self,
        _event: FileDropEvent,
        _now: Instant,
    ) -> Vec<AppCommand<DesktopWindow, Self::Timer>> {
        Vec::new()
    }

    fn on_modifiers(
        &mut self,
        _modifiers: Modifiers,
        _now: Instant,
    ) -> Vec<AppCommand<DesktopWindow, Self::Timer>> {
        Vec::new()
    }

    fn on_raw_input(
        &mut self,
        _event: RawInputEvent,
        _now: Instant,
    ) -> Vec<AppCommand<DesktopWindow, Self::Timer>> {
        Vec::new()
    }

    fn sync_images(&mut self, _images: &mut ImageStore) {}

    fn on_exit(&mut self, _metrics: Option<&SurfaceMetrics>) {}
}

/// Adapts a [`TritonApp`] into a [`DesktopApp`] with automatic live system
/// [`Theme`] & `reduce_motion` subscription.
#[derive(Debug)]
pub struct ApplicationHost<A> {
    app: A,
    theme_watcher: LiveThemeWatcher,
}

impl<A> ApplicationHost<A> {
    pub fn new(app: A) -> Self {
        Self {
            app,
            theme_watcher: LiveThemeWatcher::new(),
        }
    }

    pub fn with_watcher(app: A, theme_watcher: LiveThemeWatcher) -> Self {
        Self { app, theme_watcher }
    }

    pub fn inner(&self) -> &A {
        &self.app
    }

    pub fn inner_mut(&mut self) -> &mut A {
        &mut self.app
    }

    pub fn theme(&self) -> &Theme {
        self.theme_watcher.theme()
    }

    /// Reload theme and `reduce_motion` from disk (invoked by the inotify
    /// watcher in [`run_triton_app`] or manually in tests).
    pub fn reload_theme(&mut self) -> Vec<AppCommand<DesktopWindow, A::Timer>>
    where
        A: TritonApp,
    {
        if self.theme_watcher.poll() {
            vec![
                AppCommand::SetReduceMotion(self.theme_watcher.reduce_motion()),
                AppCommand::Redraw(DesktopWindow),
            ]
        } else {
            Vec::new()
        }
    }
}

impl<A: TritonApp> DesktopApp for ApplicationHost<A> {
    type Message = A::Message;
    type Timer = A::Timer;

    fn window(&self) -> (WindowSpec, (u32, u32)) {
        self.app.window()
    }

    fn view(&self, ctx: &mut ViewContext<'_>) -> Element<Self::Message> {
        let theme = self.theme_watcher.theme();
        let inner = self.app.view(theme, ctx);
        if self.app.wrap_window() {
            let win = ApplicationWindow::new(NodeKey::named("triton-app-window"), inner)
                .shortcuts(self.app.shortcuts());
            application_window(theme, ctx, win)
        } else {
            inner
        }
    }

    fn update(
        &mut self,
        msg: Self::Message,
        now: Instant,
    ) -> Vec<AppCommand<DesktopWindow, Self::Timer>> {
        self.app.update(msg, now)
    }

    fn is_animating(&self, now: Instant) -> bool {
        self.app.is_animating(now)
    }

    fn on_start(&mut self, now: Instant) -> Vec<AppCommand<DesktopWindow, Self::Timer>> {
        let mut cmds = vec![AppCommand::SetReduceMotion(
            self.theme_watcher.reduce_motion(),
        )];
        cmds.extend(self.app.on_start(now));
        cmds
    }

    fn on_timer(
        &mut self,
        tag: Self::Timer,
        now: Instant,
    ) -> Vec<AppCommand<DesktopWindow, Self::Timer>> {
        self.app.on_timer(tag, now)
    }

    fn on_close_requested(&mut self, now: Instant) -> Vec<AppCommand<DesktopWindow, Self::Timer>> {
        self.app.on_close_requested(now)
    }

    fn on_file_drop(
        &mut self,
        event: FileDropEvent,
        now: Instant,
    ) -> Vec<AppCommand<DesktopWindow, Self::Timer>> {
        self.app.on_file_drop(event, now)
    }

    fn on_modifiers(
        &mut self,
        modifiers: Modifiers,
        now: Instant,
    ) -> Vec<AppCommand<DesktopWindow, Self::Timer>> {
        self.app.on_modifiers(modifiers, now)
    }

    fn on_raw_input(
        &mut self,
        event: RawInputEvent,
        now: Instant,
    ) -> Vec<AppCommand<DesktopWindow, Self::Timer>> {
        self.app.on_raw_input(event, now)
    }

    fn sync_images(&mut self, images: &mut ImageStore) {
        self.app.sync_images(images);
    }

    fn on_exit(&mut self, metrics: Option<&SurfaceMetrics>) {
        self.app.on_exit(metrics);
    }
}

// ── TritonMultiWindowApp & MultiWindowHost ───────────────────────────────────

/// High-level multi-window desktop application trait receiving live Triton
/// system [`Theme`] & `reduce_motion` updates across every `xdg_toplevel`
/// window managed by [`triton_engine::MultiWindowApp`].
pub trait TritonMultiWindowApp: 'static {
    type Message: fmt::Debug + 'static;
    type Timer: Copy + Eq + Hash + fmt::Debug + 'static;

    fn windows(&self) -> Vec<(triton_engine::WindowId, WindowSpec, (u32, u32))>;

    fn view(
        &self,
        id: triton_engine::WindowId,
        theme: &Theme,
        ctx: &mut ViewContext<'_>,
    ) -> Element<Self::Message>;

    fn wrap_window(&self, _id: triton_engine::WindowId) -> bool {
        true
    }

    fn shortcuts(&self, _id: triton_engine::WindowId) -> WindowShortcuts {
        WindowShortcuts::default()
    }

    fn update(
        &mut self,
        id: triton_engine::WindowId,
        msg: Self::Message,
        now: Instant,
    ) -> Vec<AppCommand<triton_engine::WindowId, Self::Timer>>;

    fn is_animating(&self, _id: triton_engine::WindowId, _now: Instant) -> bool {
        false
    }

    fn on_start(&mut self, _now: Instant) -> Vec<AppCommand<triton_engine::WindowId, Self::Timer>> {
        Vec::new()
    }

    fn on_timer(
        &mut self,
        _tag: Self::Timer,
        _now: Instant,
    ) -> Vec<AppCommand<triton_engine::WindowId, Self::Timer>> {
        Vec::new()
    }

    fn on_close_requested(
        &mut self,
        _id: triton_engine::WindowId,
        _now: Instant,
    ) -> Vec<AppCommand<triton_engine::WindowId, Self::Timer>> {
        if self.windows().len() <= 1 {
            vec![AppCommand::Quit]
        } else {
            Vec::new()
        }
    }

    fn on_window_closed(
        &mut self,
        _id: triton_engine::WindowId,
        _now: Instant,
    ) -> Vec<AppCommand<triton_engine::WindowId, Self::Timer>> {
        Vec::new()
    }

    fn on_file_drop(
        &mut self,
        _id: triton_engine::WindowId,
        _event: FileDropEvent,
        _now: Instant,
    ) -> Vec<AppCommand<triton_engine::WindowId, Self::Timer>> {
        Vec::new()
    }

    fn on_modifiers(
        &mut self,
        _id: triton_engine::WindowId,
        _modifiers: Modifiers,
        _now: Instant,
    ) -> Vec<AppCommand<triton_engine::WindowId, Self::Timer>> {
        Vec::new()
    }

    fn on_raw_input(
        &mut self,
        _id: triton_engine::WindowId,
        _event: RawInputEvent,
        _now: Instant,
    ) -> Vec<AppCommand<triton_engine::WindowId, Self::Timer>> {
        Vec::new()
    }

    fn sync_images(&mut self, _images: &mut ImageStore) {}

    fn on_exit(
        &mut self,
        _metrics: &std::collections::HashMap<triton_engine::WindowId, SurfaceMetrics>,
    ) {
    }
}

/// Adapts a [`TritonMultiWindowApp`] into a [`triton_engine::MultiWindowApp`]
/// with automatic live system [`Theme`] & `reduce_motion` subscription.
#[derive(Debug)]
pub struct MultiWindowHost<A> {
    app: A,
    theme_watcher: LiveThemeWatcher,
}

impl<A> MultiWindowHost<A> {
    pub fn new(app: A) -> Self {
        Self {
            app,
            theme_watcher: LiveThemeWatcher::new(),
        }
    }

    pub fn with_watcher(app: A, theme_watcher: LiveThemeWatcher) -> Self {
        Self { app, theme_watcher }
    }

    pub fn inner(&self) -> &A {
        &self.app
    }

    pub fn inner_mut(&mut self) -> &mut A {
        &mut self.app
    }

    pub fn theme(&self) -> &Theme {
        self.theme_watcher.theme()
    }

    pub fn reload_theme(&mut self) -> Vec<AppCommand<triton_engine::WindowId, A::Timer>>
    where
        A: TritonMultiWindowApp,
    {
        if self.theme_watcher.poll() {
            vec![
                AppCommand::SetReduceMotion(self.theme_watcher.reduce_motion()),
                AppCommand::RedrawAll,
            ]
        } else {
            Vec::new()
        }
    }
}

impl<A: TritonMultiWindowApp> triton_engine::MultiWindowApp for MultiWindowHost<A> {
    type Message = A::Message;
    type Timer = A::Timer;

    fn windows(&self) -> Vec<(triton_engine::WindowId, WindowSpec, (u32, u32))> {
        self.app.windows()
    }

    fn view(
        &self,
        id: triton_engine::WindowId,
        ctx: &mut ViewContext<'_>,
    ) -> Element<Self::Message> {
        let theme = self.theme_watcher.theme();
        let inner = self.app.view(id, theme, ctx);
        if self.app.wrap_window(id) {
            let key = NodeKey::named("triton-app-window").child(id.raw());
            let win = ApplicationWindow::new(key, inner).shortcuts(self.app.shortcuts(id));
            application_window(theme, ctx, win)
        } else {
            inner
        }
    }

    fn update(
        &mut self,
        id: triton_engine::WindowId,
        msg: Self::Message,
        now: Instant,
    ) -> Vec<AppCommand<triton_engine::WindowId, Self::Timer>> {
        self.app.update(id, msg, now)
    }

    fn is_animating(&self, id: triton_engine::WindowId, now: Instant) -> bool {
        self.app.is_animating(id, now)
    }

    fn on_start(&mut self, now: Instant) -> Vec<AppCommand<triton_engine::WindowId, Self::Timer>> {
        let mut cmds = vec![AppCommand::SetReduceMotion(
            self.theme_watcher.reduce_motion(),
        )];
        cmds.extend(self.app.on_start(now));
        cmds
    }

    fn on_timer(
        &mut self,
        tag: Self::Timer,
        now: Instant,
    ) -> Vec<AppCommand<triton_engine::WindowId, Self::Timer>> {
        self.app.on_timer(tag, now)
    }

    fn on_close_requested(
        &mut self,
        id: triton_engine::WindowId,
        now: Instant,
    ) -> Vec<AppCommand<triton_engine::WindowId, Self::Timer>> {
        self.app.on_close_requested(id, now)
    }

    fn on_window_closed(
        &mut self,
        id: triton_engine::WindowId,
        now: Instant,
    ) -> Vec<AppCommand<triton_engine::WindowId, Self::Timer>> {
        self.app.on_window_closed(id, now)
    }

    fn on_file_drop(
        &mut self,
        id: triton_engine::WindowId,
        event: FileDropEvent,
        now: Instant,
    ) -> Vec<AppCommand<triton_engine::WindowId, Self::Timer>> {
        self.app.on_file_drop(id, event, now)
    }

    fn on_modifiers(
        &mut self,
        id: triton_engine::WindowId,
        modifiers: Modifiers,
        now: Instant,
    ) -> Vec<AppCommand<triton_engine::WindowId, Self::Timer>> {
        self.app.on_modifiers(id, modifiers, now)
    }

    fn on_raw_input(
        &mut self,
        id: triton_engine::WindowId,
        event: RawInputEvent,
        now: Instant,
    ) -> Vec<AppCommand<triton_engine::WindowId, Self::Timer>> {
        self.app.on_raw_input(id, event, now)
    }

    fn sync_images(&mut self, images: &mut ImageStore) {
        self.app.sync_images(images);
    }

    fn on_exit(
        &mut self,
        metrics: &std::collections::HashMap<triton_engine::WindowId, SurfaceMetrics>,
    ) {
        self.app.on_exit(metrics);
    }
}

fn spawn_theme_inotify(
    paths: Vec<PathBuf>,
    tx: triton_engine::EventSender<()>,
) -> std::io::Result<()> {
    let queue = inotify::init(CreateFlags::CLOEXEC)?;
    let mut wanted: Vec<(i32, OsString)> = Vec::new();
    for file in &paths {
        let (Some(dir), Some(name)) = (file.parent(), file.file_name()) else {
            continue;
        };
        if !dir.is_dir() {
            continue;
        }
        let flags = WatchFlags::CLOSE_WRITE | WatchFlags::MOVED_TO;
        if let Ok(watch) = inotify::add_watch(&queue, dir, flags) {
            wanted.push((watch, name.to_owned()));
        }
    }
    if wanted.is_empty() {
        return Ok(());
    }
    std::thread::Builder::new()
        .name("triton-theme-watch".to_owned())
        .spawn(move || {
            let mut buffer = [MaybeUninit::uninit(); 4096];
            let mut events = inotify::Reader::new(queue, &mut buffer);
            loop {
                let event = match events.next() {
                    Ok(ev) => ev,
                    Err(rustix::io::Errno::INTR) => continue,
                    Err(_) => return,
                };
                let Some(name) = event.file_name() else {
                    continue;
                };
                let name = OsStr::from_bytes(name.to_bytes());
                if wanted.iter().any(|(wd, w)| *wd == event.wd() && w == name)
                    && tx.send(()).is_err()
                {
                    return;
                }
            }
        })?;
    Ok(())
}

/// Run a standalone [`TritonApp`] with batteries-included, zero-idle-CPU
/// inotify live system theme & `reduce_motion` watching.
pub fn run_triton_app<A: TritonApp>(app: A) -> Result<(), EngineError> {
    let host = ApplicationHost::new(app);
    let (tx, rx) = event_channel::<()>();
    let _ = spawn_theme_inotify(host.theme_watcher.watched_paths(), tx);
    run_desktop_with_events(host, rx, |host, (), _now| host.reload_theme())
}

/// Run a multi-window [`TritonMultiWindowApp`] with batteries-included,
/// zero-idle-CPU inotify live system theme & `reduce_motion` watching.
pub fn run_triton_multi_window<A: TritonMultiWindowApp>(app: A) -> Result<(), EngineError> {
    let host = MultiWindowHost::new(app);
    let (tx, rx) = event_channel::<()>();
    let _ = spawn_theme_inotify(host.theme_watcher.watched_paths(), tx);
    triton_engine::run_multi_window_with_events(host, rx, |host, (), _now| host.reload_theme())
}
