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

use std::fmt;
use std::fs;
use std::hash::Hash;
use std::path::PathBuf;
use std::time::{Duration, Instant, SystemTime};

use crate::Theme;
use crate::feedback::{AlertDialog, ToastQueue, with_alert_dialog, with_toast_overlay};
use triton_design::color::STATE_LAYER;
use triton_design::shape::{CORNER_SMOOTHING, RADII};
use triton_engine::ui::{ClickHandler, Element, Key, NodeKey, Shortcut, col};
use triton_engine::{
    AppCommand, DesktopApp, DesktopWindow, EngineError, FileDropEvent, ImageStore, Modifiers,
    RawInputEvent, SurfaceMetrics, ViewContext, WindowSpec, run_desktop,
};

const THEME_POLL_INTERVAL: Duration = Duration::from_secs(2);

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

    let mut root = col()
        .id(key)
        .w_full()
        .h_full()
        .bg(s.surface)
        .rounded(radius)
        .smoothing(if flat_edges { 0.0 } else { CORNER_SMOOTHING })
        .clip()
        .child(spec.content);

    if !flat_edges {
        let rim = s.on_surface.with_alpha(STATE_LAYER.disabled_container);
        root = root.border(1.0, rim);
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

// ── LiveThemeWatcher ─────────────────────────────────────────────────────────

/// Lightweight mtime-based live watcher for Triton's system `palette.json`
/// (wallpaper-derived Dark/Light [`Theme`] + optional `reduce_motion` flag).
#[derive(Debug, Clone)]
pub struct LiveThemeWatcher {
    path: Option<PathBuf>,
    last_stamp: Option<(Option<SystemTime>, u64)>,
    theme: Theme,
    reduce_motion: bool,
}

impl Default for LiveThemeWatcher {
    fn default() -> Self {
        Self::new()
    }
}

impl LiveThemeWatcher {
    /// Load the initial Triton system theme from [`Theme::palette_path()`].
    pub fn new() -> Self {
        let path = Theme::palette_path();
        let mut watcher = Self {
            path,
            last_stamp: None,
            theme: Theme::dark(),
            reduce_motion: false,
        };
        let _ = watcher.poll();
        watcher
    }

    /// Construct a watcher pointed at an explicit `palette.json` path (for tests).
    pub fn from_path(path: PathBuf) -> Self {
        let mut watcher = Self {
            path: Some(path),
            last_stamp: None,
            theme: Theme::dark(),
            reduce_motion: false,
        };
        let _ = watcher.poll();
        watcher
    }

    pub fn theme(&self) -> &Theme {
        &self.theme
    }

    pub fn reduce_motion(&self) -> bool {
        self.reduce_motion
    }

    /// Check the palette file's modification time and reload if it changed.
    /// Returns `true` when either the theme or `reduce_motion` changed.
    pub fn poll(&mut self) -> bool {
        let Some(path) = &self.path else {
            return false;
        };
        let Ok(meta) = fs::metadata(path) else {
            return false;
        };
        let stamp = (meta.modified().ok(), meta.len());
        if self.last_stamp == Some(stamp) {
            return false;
        }
        let Ok(raw) = fs::read_to_string(path) else {
            return false;
        };
        self.last_stamp = Some(stamp);

        let mut changed = false;
        if let Some(next) = Theme::from_palette_json(&raw)
            && next != self.theme
        {
            self.theme = next;
            changed = true;
        }
        if let Ok(json) = serde_json::from_str::<serde_json::Value>(&raw)
            && let Some(rm) = json
                .get("reduce_motion")
                .and_then(serde_json::Value::as_bool)
            && rm != self.reduce_motion
        {
            self.reduce_motion = rm;
            changed = true;
        }
        changed
    }
}

// ── TritonApp & ApplicationHost ──────────────────────────────────────────────

/// Timer tag wrapper used by [`ApplicationHost`] to multiplex its internal live
/// theme watcher alongside the app's own timers.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum HostTimer<T> {
    ThemePoll,
    App(T),
}

/// High-level desktop application trait that automatically receives the live
/// Triton system [`Theme`] and `reduce_motion` updates via [`ApplicationHost`].
pub trait TritonApp: 'static {
    type Message: fmt::Debug + 'static;
    type Timer: Copy + Eq + Hash + fmt::Debug + 'static;

    fn window(&self) -> (WindowSpec, (u32, u32));

    fn view(&self, theme: &Theme, ctx: &mut ViewContext<'_>) -> Element<Self::Message>;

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
}

fn map_cmd<T>(cmd: AppCommand<DesktopWindow, T>) -> AppCommand<DesktopWindow, HostTimer<T>> {
    match cmd {
        AppCommand::Redraw(id) => AppCommand::Redraw(id),
        AppCommand::RedrawAll => AppCommand::RedrawAll,
        AppCommand::Focus(id, key) => AppCommand::Focus(id, key),
        AppCommand::ScrollIntoView(id, key) => AppCommand::ScrollIntoView(id, key),
        AppCommand::ScrollIntoViewAligned(id, key, align) => {
            AppCommand::ScrollIntoViewAligned(id, key, align)
        }
        AppCommand::ScheduleTimer { tag, delay } => AppCommand::ScheduleTimer {
            tag: HostTimer::App(tag),
            delay,
        },
        AppCommand::CancelTimer(tag) => AppCommand::CancelTimer(HostTimer::App(tag)),
        AppCommand::PauseTimer(tag) => AppCommand::PauseTimer(HostTimer::App(tag)),
        AppCommand::ResumeTimer(tag) => AppCommand::ResumeTimer(HostTimer::App(tag)),
        AppCommand::SetReduceMotion(rm) => AppCommand::SetReduceMotion(rm),
        AppCommand::RecordShortcut(id) => AppCommand::RecordShortcut(id),
        AppCommand::RequestActivation(req) => AppCommand::RequestActivation(req),
        AppCommand::CopyClipboard(text) => AppCommand::CopyClipboard(text),
        AppCommand::RequestClipboardPaste(id) => AppCommand::RequestClipboardPaste(id),
        AppCommand::SetInputGrab(grab) => AppCommand::SetInputGrab(grab),
        AppCommand::SetFullscreen(id, fs) => AppCommand::SetFullscreen(id, fs),
        AppCommand::SetMaximized(id, max) => AppCommand::SetMaximized(id, max),
        AppCommand::MinimizeWindow(id) => AppCommand::MinimizeWindow(id),
        AppCommand::StartWindowMove(id) => AppCommand::StartWindowMove(id),
        AppCommand::Quit => AppCommand::Quit,
    }
}

impl<A: TritonApp> DesktopApp for ApplicationHost<A> {
    type Message = A::Message;
    type Timer = HostTimer<A::Timer>;

    fn window(&self) -> (WindowSpec, (u32, u32)) {
        self.app.window()
    }

    fn view(&self, ctx: &mut ViewContext<'_>) -> Element<Self::Message> {
        self.app.view(self.theme_watcher.theme(), ctx)
    }

    fn update(
        &mut self,
        msg: Self::Message,
        now: Instant,
    ) -> Vec<AppCommand<DesktopWindow, Self::Timer>> {
        self.app.update(msg, now).into_iter().map(map_cmd).collect()
    }

    fn is_animating(&self, now: Instant) -> bool {
        self.app.is_animating(now)
    }

    fn on_start(&mut self, now: Instant) -> Vec<AppCommand<DesktopWindow, Self::Timer>> {
        let mut cmds = vec![
            AppCommand::SetReduceMotion(self.theme_watcher.reduce_motion()),
            AppCommand::ScheduleTimer {
                tag: HostTimer::ThemePoll,
                delay: THEME_POLL_INTERVAL,
            },
        ];
        cmds.extend(self.app.on_start(now).into_iter().map(map_cmd));
        cmds
    }

    fn on_timer(
        &mut self,
        tag: Self::Timer,
        now: Instant,
    ) -> Vec<AppCommand<DesktopWindow, Self::Timer>> {
        match tag {
            HostTimer::ThemePoll => {
                let mut cmds = vec![AppCommand::ScheduleTimer {
                    tag: HostTimer::ThemePoll,
                    delay: THEME_POLL_INTERVAL,
                }];
                if self.theme_watcher.poll() {
                    cmds.push(AppCommand::SetReduceMotion(
                        self.theme_watcher.reduce_motion(),
                    ));
                    cmds.push(AppCommand::Redraw(DesktopWindow));
                }
                cmds
            }
            HostTimer::App(app_tag) => self
                .app
                .on_timer(app_tag, now)
                .into_iter()
                .map(map_cmd)
                .collect(),
        }
    }

    fn on_close_requested(&mut self, now: Instant) -> Vec<AppCommand<DesktopWindow, Self::Timer>> {
        self.app
            .on_close_requested(now)
            .into_iter()
            .map(map_cmd)
            .collect()
    }

    fn on_file_drop(
        &mut self,
        event: FileDropEvent,
        now: Instant,
    ) -> Vec<AppCommand<DesktopWindow, Self::Timer>> {
        self.app
            .on_file_drop(event, now)
            .into_iter()
            .map(map_cmd)
            .collect()
    }

    fn on_modifiers(
        &mut self,
        modifiers: Modifiers,
        now: Instant,
    ) -> Vec<AppCommand<DesktopWindow, Self::Timer>> {
        self.app
            .on_modifiers(modifiers, now)
            .into_iter()
            .map(map_cmd)
            .collect()
    }

    fn on_raw_input(
        &mut self,
        event: RawInputEvent,
        now: Instant,
    ) -> Vec<AppCommand<DesktopWindow, Self::Timer>> {
        self.app
            .on_raw_input(event, now)
            .into_iter()
            .map(map_cmd)
            .collect()
    }

    fn sync_images(&mut self, images: &mut ImageStore) {
        self.app.sync_images(images);
    }

    fn on_exit(&mut self, metrics: Option<&SurfaceMetrics>) {
        self.app.on_exit(metrics);
    }
}

/// Run a standalone [`TritonApp`] with batteries-included live system theme
/// watching and `reduce_motion` synchronization.
pub fn run_triton_app<A: TritonApp>(app: A) -> Result<(), EngineError> {
    run_desktop(ApplicationHost::new(app))
}
