//! Ergonomic [`DesktopApp`] adapter over [`ShellApp`] for standalone
//! `xdg_toplevel` desktop applications.
//!
//! Apps that only own a single window (e.g. Crucible) implement [`DesktopApp`]
//! instead of dealing with layer-shell specs, multi-surface IDs, outputs, or
//! session-lock hooks. [`DesktopShell`] adapts any [`DesktopApp`] into a
//! [`ShellApp`] so it runs on both [`run_desktop`] / [`run_desktop_with_events`]
//! and [`crate::HeadlessSession`].

use std::collections::HashMap;
use std::fmt;
use std::hash::Hash;
use std::time::Instant;

use crate::error::EngineError;
use crate::image::ImageStore;
use crate::ui::{BuiltFrame, Chord, Element, Modifiers, RawInputEvent};

use super::app::{
    AppCommand, EventReceiver, FileDropEvent, ShellApp, SurfaceMetrics, SurfaceSpec, ViewContext,
    WindowSpec,
};
use super::{run, run_with_events};

/// Surface identifier for a [`DesktopApp`]'s single `xdg_toplevel` window.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct DesktopWindow;

/// Standalone single-window desktop application trait.
pub trait DesktopApp: 'static {
    type Message: fmt::Debug + 'static;
    /// Names the app's timers (see [`AppCommand::ScheduleTimer`]).
    type Timer: Copy + Eq + Hash + fmt::Debug + 'static;

    /// Window metadata (`title`, `app_id`, `min_size`) and initial logical `(width, height)`.
    fn window(&self) -> (WindowSpec, (u32, u32));

    /// Use None for temporary or fixed-size windows.
    fn window_state_key(&self) -> Option<&'static str> {
        Some("main")
    }

    /// Build the declarative UI tree for the window.
    fn view(&self, ctx: &mut ViewContext<'_>) -> Element<Self::Message>;

    /// Handle a message emitted by UI interaction.
    fn update(
        &mut self,
        msg: Self::Message,
        now: Instant,
    ) -> Vec<AppCommand<DesktopWindow, Self::Timer>>;

    /// Return `true` while an active spring/animation requires vsync frames.
    /// Defaults to `false` (0% idle CPU when settled).
    fn is_animating(&self, _now: Instant) -> bool {
        false
    }

    /// Optional initial commands executed right after the event loop starts.
    fn on_start(&mut self, _now: Instant) -> Vec<AppCommand<DesktopWindow, Self::Timer>> {
        Vec::new()
    }

    /// Optional callback for timers scheduled via [`AppCommand::ScheduleTimer`].
    fn on_timer(
        &mut self,
        _tag: Self::Timer,
        _now: Instant,
    ) -> Vec<AppCommand<DesktopWindow, Self::Timer>> {
        Vec::new()
    }

    /// Called when the compositor requests closing the window.
    /// Defaults to [`AppCommand::Quit`].
    fn on_close_requested(&mut self, _now: Instant) -> Vec<AppCommand<DesktopWindow, Self::Timer>> {
        vec![AppCommand::Quit]
    }

    /// Optional callback for Wayland file drag-and-drop (`text/uri-list`).
    fn on_file_drop(
        &mut self,
        _event: FileDropEvent,
        _now: Instant,
    ) -> Vec<AppCommand<DesktopWindow, Self::Timer>> {
        Vec::new()
    }

    /// Optional callback invoked when the pointer enters the window.
    fn on_pointer_enter(
        &mut self,
        _pos: (f32, f32),
        _now: Instant,
    ) -> Vec<AppCommand<DesktopWindow, Self::Timer>> {
        Vec::new()
    }

    /// Optional callback invoked when the pointer leaves the window.
    fn on_pointer_leave(&mut self, _now: Instant) -> Vec<AppCommand<DesktopWindow, Self::Timer>> {
        Vec::new()
    }

    /// Optional callback invoked when keyboard modifiers change while focused.
    fn on_modifiers(
        &mut self,
        _modifiers: Modifiers,
        _now: Instant,
    ) -> Vec<AppCommand<DesktopWindow, Self::Timer>> {
        Vec::new()
    }

    /// Use the exported Wayland handle as the parent for portal dialogs.
    fn on_portal_parent(&mut self, _id: DesktopWindow, _handle: String) {}

    /// Optional callback for [`AppCommand::RequestActivation`] replies.
    fn on_activation_token(
        &mut self,
        _request: u64,
        _token: Option<String>,
        _now: Instant,
    ) -> Vec<AppCommand<DesktopWindow, Self::Timer>> {
        Vec::new()
    }

    /// Optional callback for [`AppCommand::RecordShortcut`] key chords.
    fn on_chord(
        &mut self,
        _chord: &Chord,
        _now: Instant,
    ) -> Vec<AppCommand<DesktopWindow, Self::Timer>> {
        Vec::new()
    }

    /// Optional callback for low-level Wayland input events (raw evdev scancodes,
    /// `zwp_relative_pointer_v1`, `zwp_pointer_constraints_v1`, `axis_value120`).
    fn on_raw_input(
        &mut self,
        _event: RawInputEvent,
        _now: Instant,
    ) -> Vec<AppCommand<DesktopWindow, Self::Timer>> {
        Vec::new()
    }

    /// Optional callback invoked right after layout completes for the window,
    /// providing the resolved frame geometry and current HiDPI scale factor.
    fn on_layout(&mut self, _frame: &BuiltFrame<Self::Message>, _scale: f32, _now: Instant) {}

    /// Optional hook to sync images in the engine's [`ImageStore`].
    fn sync_images(&mut self, _images: &mut ImageStore) {}

    /// Consume the latest streaming images immediately before building a
    /// surface. Unlike sync_images, this never runs just to process input.
    fn sync_frame_images(&mut self, _images: &mut ImageStore) {}

    /// Called once right before the event loop exits, with window frame metrics.
    fn on_exit(&mut self, _metrics: Option<&SurfaceMetrics>) {}
}

/// Shared boilerplate for `DesktopShell` and `MultiWindowShell`.
macro_rules! impl_shell_wrapper {
    (
        $wrapper:ident,
        $trait_bound:ident,
        $surface_id:ty,
        surfaces($self_s:ident) => $surfaces:expr,
        on_surface_removed($self_sr:ident, $id_sr:ident, $now_sr:ident) => $on_sr:expr,
        on_exit($self_ex:ident, $metrics_ex:ident) => $on_ex:expr,
        pass_id: $pass_id:tt
    ) => {
        impl<A: $trait_bound> $wrapper<A> {
            /// Borrow the inner application.
            pub fn inner(&self) -> &A {
                &self.0
            }

            /// Mutably borrow the inner application.
            pub fn inner_mut(&mut self) -> &mut A {
                &mut self.0
            }

            /// Consume the adapter and return the inner application.
            pub fn into_inner(self) -> A {
                self.0
            }
        }

        impl<A: $trait_bound> ShellApp for $wrapper<A> {
            const DESKTOP_APP: bool = true;
            type SurfaceId = $surface_id;
            type Message = A::Message;
            type Timer = A::Timer;

            fn surfaces(&$self_s) -> Vec<($surface_id, SurfaceSpec)> {
                $surfaces
            }

            impl_shell_wrapper!(@per_surface $pass_id, $surface_id);

            fn on_start(&mut self, now: Instant) -> Vec<AppCommand<$surface_id, Self::Timer>> {
                self.0.on_start(now)
            }

            fn on_timer(
                &mut self,
                tag: Self::Timer,
                now: Instant,
            ) -> Vec<AppCommand<$surface_id, Self::Timer>> {
                self.0.on_timer(tag, now)
            }

            fn on_surface_removed(
                &mut $self_sr,
                $id_sr: $surface_id,
                $now_sr: Instant,
            ) -> Vec<AppCommand<$surface_id, Self::Timer>> {
                $on_sr
            }

            fn on_portal_parent(&mut self, id: $surface_id, handle: String) {
                self.0.on_portal_parent(id, handle);
            }

            fn on_activation_token(
                &mut self,
                request: u64,
                token: Option<String>,
                now: Instant,
            ) -> Vec<AppCommand<$surface_id, Self::Timer>> {
                self.0.on_activation_token(request, token, now)
            }

            fn sync_images(&mut self, images: &mut ImageStore) {
                self.0.sync_images(images);
            }

            fn sync_frame_images(&mut self, images: &mut ImageStore) {
                self.0.sync_frame_images(images);
            }

            fn on_exit(&mut $self_ex, $metrics_ex: &HashMap<$surface_id, SurfaceMetrics>) {
                $on_ex
            }
        }
    };

    (@per_surface false, $surface_id:ty) => {
        fn window_state_key(&self, _id: $surface_id) -> Option<&'static str> {
            self.0.window_state_key()
        }
        fn view(&self, _id: $surface_id, ctx: &mut ViewContext<'_>) -> Element<Self::Message> {
            self.0.view(ctx)
        }
        fn update(&mut self, _id: $surface_id, msg: Self::Message, now: Instant) -> Vec<AppCommand<$surface_id, Self::Timer>> {
            self.0.update(msg, now)
        }
        fn is_animating(&self, _id: $surface_id, now: Instant) -> bool {
            self.0.is_animating(now)
        }
        fn on_close_requested(&mut self, _id: $surface_id, now: Instant) -> Vec<AppCommand<$surface_id, Self::Timer>> {
            self.0.on_close_requested(now)
        }
        fn on_file_drop(&mut self, _id: $surface_id, event: FileDropEvent, now: Instant) -> Vec<AppCommand<$surface_id, Self::Timer>> {
            self.0.on_file_drop(event, now)
        }
        fn on_pointer_enter(&mut self, _id: $surface_id, pos: (f32, f32), now: Instant) -> Vec<AppCommand<$surface_id, Self::Timer>> {
            self.0.on_pointer_enter(pos, now)
        }
        fn on_pointer_leave(&mut self, _id: $surface_id, now: Instant) -> Vec<AppCommand<$surface_id, Self::Timer>> {
            self.0.on_pointer_leave(now)
        }
        fn on_modifiers(&mut self, _id: $surface_id, modifiers: Modifiers, now: Instant) -> Vec<AppCommand<$surface_id, Self::Timer>> {
            self.0.on_modifiers(modifiers, now)
        }
        fn on_chord(&mut self, _id: $surface_id, chord: &Chord, now: Instant) -> Vec<AppCommand<$surface_id, Self::Timer>> {
            self.0.on_chord(chord, now)
        }
        fn on_raw_input(&mut self, _id: $surface_id, event: RawInputEvent, now: Instant) -> Vec<AppCommand<$surface_id, Self::Timer>> {
            self.0.on_raw_input(event, now)
        }
        fn on_layout(&mut self, _id: $surface_id, frame: &BuiltFrame<Self::Message>, scale: f32, now: Instant) {
            self.0.on_layout(frame, scale, now);
        }
    };

    (@per_surface true, $surface_id:ty) => {
        fn window_state_key(&self, id: $surface_id) -> Option<&'static str> {
            self.0.window_state_key(id)
        }
        fn view(&self, id: $surface_id, ctx: &mut ViewContext<'_>) -> Element<Self::Message> {
            self.0.view(id, ctx)
        }
        fn update(&mut self, id: $surface_id, msg: Self::Message, now: Instant) -> Vec<AppCommand<$surface_id, Self::Timer>> {
            self.0.update(id, msg, now)
        }
        fn is_animating(&self, id: $surface_id, now: Instant) -> bool {
            self.0.is_animating(id, now)
        }
        fn on_close_requested(&mut self, id: $surface_id, now: Instant) -> Vec<AppCommand<$surface_id, Self::Timer>> {
            self.0.on_close_requested(id, now)
        }
        fn on_file_drop(&mut self, id: $surface_id, event: FileDropEvent, now: Instant) -> Vec<AppCommand<$surface_id, Self::Timer>> {
            self.0.on_file_drop(id, event, now)
        }
        fn on_pointer_enter(&mut self, id: $surface_id, pos: (f32, f32), now: Instant) -> Vec<AppCommand<$surface_id, Self::Timer>> {
            self.0.on_pointer_enter(id, pos, now)
        }
        fn on_pointer_leave(&mut self, id: $surface_id, now: Instant) -> Vec<AppCommand<$surface_id, Self::Timer>> {
            self.0.on_pointer_leave(id, now)
        }
        fn on_modifiers(&mut self, id: $surface_id, modifiers: Modifiers, now: Instant) -> Vec<AppCommand<$surface_id, Self::Timer>> {
            self.0.on_modifiers(id, modifiers, now)
        }
        fn on_chord(&mut self, id: $surface_id, chord: &Chord, now: Instant) -> Vec<AppCommand<$surface_id, Self::Timer>> {
            self.0.on_chord(id, chord, now)
        }
        fn on_raw_input(&mut self, id: $surface_id, event: RawInputEvent, now: Instant) -> Vec<AppCommand<$surface_id, Self::Timer>> {
            self.0.on_raw_input(id, event, now)
        }
        fn on_layout(&mut self, id: $surface_id, frame: &BuiltFrame<Self::Message>, scale: f32, now: Instant) {
            self.0.on_layout(id, frame, scale, now);
        }
    };
}

/// Adapts a [`DesktopApp`] into a [`ShellApp`] so it can be run on the Wayland
/// runtime or driven deterministically in [`crate::HeadlessSession`].
#[derive(Debug)]
pub struct DesktopShell<A>(pub A);

impl_shell_wrapper!(
    DesktopShell,
    DesktopApp,
    DesktopWindow,
    surfaces(self) => {
        let (spec, size) = self.0.window();
        vec![(DesktopWindow, SurfaceSpec::window(spec, size))]
    },
    on_surface_removed(self, _id, _now) => Vec::new(),
    on_exit(self, metrics) => self.0.on_exit(metrics.get(&DesktopWindow)),
    pass_id: false
);

/// Run a standalone [`DesktopApp`] on the Wayland + calloop + EGL/GLES3 runtime.
pub fn run_desktop<A: DesktopApp>(app: A) -> Result<(), EngineError> {
    run(DesktopShell(app))
}

/// Run a standalone [`DesktopApp`] with a `calloop`-backed [`EventReceiver`]
/// delivering typed events from background threads.
pub fn run_desktop_with_events<A, E, F>(
    app: A,
    events: EventReceiver<E>,
    mut on_event: F,
) -> Result<(), EngineError>
where
    A: DesktopApp,
    E: Send + 'static,
    F: FnMut(&mut A, E, Instant) -> Vec<AppCommand<DesktopWindow, A::Timer>> + 'static,
{
    run_with_events(DesktopShell(app), events, move |shell, ev, now| {
        on_event(&mut shell.0, ev, now)
    })
}

// ── Multi-window DesktopApp host (Phase 5 · #117) ────────────────────────────

/// Stable identifier for one `xdg_toplevel` window owned by a [`MultiWindowApp`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct WindowId(pub u64);

impl WindowId {
    /// Conventional identifier for an application's primary window.
    pub const PRIMARY: Self = Self(0);

    /// Construct a [`WindowId`] from a caller-chosen numeric ID.
    pub const fn new(id: u64) -> Self {
        Self(id)
    }

    /// Raw numeric value of this window ID.
    pub const fn raw(self) -> u64 {
        self.0
    }
}

/// Multi-window desktop application trait (Phase 5 · #117).
///
/// Allows standalone desktop apps to spawn and manage multiple `xdg_toplevel`
/// windows (e.g. side-by-side VM displays, tear-off tabs, or secondary
/// Preferences/Inspector windows) without dealing with layer-shell specs or
/// session-lock hooks.
pub trait MultiWindowApp: 'static {
    type Message: fmt::Debug + 'static;
    /// Names the app's timers (see [`AppCommand::ScheduleTimer`]).
    type Timer: Copy + Eq + Hash + fmt::Debug + 'static;

    /// Declare every `xdg_toplevel` window that should currently exist along
    /// with its [`WindowSpec`] and initial logical `(width, height)`.
    /// Adding an ID creates a new window; removing an ID closes it cleanly.
    fn windows(&self) -> Vec<(WindowId, WindowSpec, (u32, u32))>;

    /// Assign stable names to additional persistent windows. Transient IDs
    /// should never become state file entries.
    fn window_state_key(&self, id: WindowId) -> Option<&'static str> {
        (id == WindowId::PRIMARY).then_some("main")
    }

    /// Build the declarative UI tree for window `id`.
    fn view(&self, id: WindowId, ctx: &mut ViewContext<'_>) -> Element<Self::Message>;

    /// Handle a message emitted by UI interaction on window `id`.
    fn update(
        &mut self,
        id: WindowId,
        msg: Self::Message,
        now: Instant,
    ) -> Vec<AppCommand<WindowId, Self::Timer>>;

    /// Return `true` while window `id` has an active animation requiring vsync.
    fn is_animating(&self, _id: WindowId, _now: Instant) -> bool {
        false
    }

    /// Optional initial commands executed right after the event loop starts.
    fn on_start(&mut self, _now: Instant) -> Vec<AppCommand<WindowId, Self::Timer>> {
        Vec::new()
    }

    /// Optional callback for timers scheduled via [`AppCommand::ScheduleTimer`].
    fn on_timer(
        &mut self,
        _tag: Self::Timer,
        _now: Instant,
    ) -> Vec<AppCommand<WindowId, Self::Timer>> {
        Vec::new()
    }

    /// Called when the compositor asks window `id` to close.
    /// Defaults to [`AppCommand::Quit`] when only one window remains, or a
    /// no-op otherwise (the app removes `id` from [`Self::windows`] to close it).
    fn on_close_requested(
        &mut self,
        _id: WindowId,
        _now: Instant,
    ) -> Vec<AppCommand<WindowId, Self::Timer>> {
        if self.windows().len() <= 1 {
            vec![AppCommand::Quit]
        } else {
            Vec::new()
        }
    }

    /// Called after window `id` has been destroyed.
    fn on_window_closed(
        &mut self,
        _id: WindowId,
        _now: Instant,
    ) -> Vec<AppCommand<WindowId, Self::Timer>> {
        Vec::new()
    }

    /// Optional callback for Wayland file drag-and-drop (`text/uri-list`).
    fn on_file_drop(
        &mut self,
        _id: WindowId,
        _event: FileDropEvent,
        _now: Instant,
    ) -> Vec<AppCommand<WindowId, Self::Timer>> {
        Vec::new()
    }

    /// Optional callback invoked when the pointer enters window `id`.
    fn on_pointer_enter(
        &mut self,
        _id: WindowId,
        _pos: (f32, f32),
        _now: Instant,
    ) -> Vec<AppCommand<WindowId, Self::Timer>> {
        Vec::new()
    }

    /// Optional callback invoked when the pointer leaves window `id`.
    fn on_pointer_leave(
        &mut self,
        _id: WindowId,
        _now: Instant,
    ) -> Vec<AppCommand<WindowId, Self::Timer>> {
        Vec::new()
    }

    /// Optional callback invoked when keyboard modifiers change while focused.
    fn on_modifiers(
        &mut self,
        _id: WindowId,
        _modifiers: Modifiers,
        _now: Instant,
    ) -> Vec<AppCommand<WindowId, Self::Timer>> {
        Vec::new()
    }

    /// Use the exported Wayland handle as the parent for portal dialogs.
    fn on_portal_parent(&mut self, _id: WindowId, _handle: String) {}

    /// Optional callback for [`AppCommand::RequestActivation`] replies.
    fn on_activation_token(
        &mut self,
        _request: u64,
        _token: Option<String>,
        _now: Instant,
    ) -> Vec<AppCommand<WindowId, Self::Timer>> {
        Vec::new()
    }

    /// Optional callback for [`AppCommand::RecordShortcut`] key chords.
    fn on_chord(
        &mut self,
        _id: WindowId,
        _chord: &Chord,
        _now: Instant,
    ) -> Vec<AppCommand<WindowId, Self::Timer>> {
        Vec::new()
    }

    /// Optional callback for low-level Wayland input events on window `id`.
    fn on_raw_input(
        &mut self,
        _id: WindowId,
        _event: RawInputEvent,
        _now: Instant,
    ) -> Vec<AppCommand<WindowId, Self::Timer>> {
        Vec::new()
    }

    /// Optional callback invoked right after layout completes for window `id`.
    fn on_layout(
        &mut self,
        _id: WindowId,
        _frame: &BuiltFrame<Self::Message>,
        _scale: f32,
        _now: Instant,
    ) {
    }

    /// Optional hook to sync images in the engine's [`ImageStore`].
    fn sync_images(&mut self, _images: &mut ImageStore) {}

    /// Consume the latest streaming images immediately before building a
    /// surface. Unlike sync_images, this never runs just to process input.
    fn sync_frame_images(&mut self, _images: &mut ImageStore) {}

    /// Called once right before the event loop exits, with per-window metrics.
    fn on_exit(&mut self, _metrics: &HashMap<WindowId, SurfaceMetrics>) {}
}

/// Adapts a [`MultiWindowApp`] into a [`ShellApp`] so it runs on the Wayland
/// runtime or in [`crate::HeadlessSession`].
#[derive(Debug)]
pub struct MultiWindowShell<A>(pub A);

impl_shell_wrapper!(
    MultiWindowShell,
    MultiWindowApp,
    WindowId,
    surfaces(self) => self
        .0
        .windows()
        .into_iter()
        .map(|(id, spec, size)| (id, SurfaceSpec::window(spec, size)))
        .collect(),
    on_surface_removed(self, id, now) => self.0.on_window_closed(id, now),
    on_exit(self, metrics) => self.0.on_exit(metrics),
    pass_id: true
);

/// Run a [`MultiWindowApp`] on the Wayland + calloop + EGL/GLES3 runtime.
pub fn run_multi_window<A: MultiWindowApp>(app: A) -> Result<(), EngineError> {
    run(MultiWindowShell(app))
}

/// Run a [`MultiWindowApp`] with a `calloop`-backed [`EventReceiver`]
/// delivering typed events from background threads.
pub fn run_multi_window_with_events<A, E, F>(
    app: A,
    events: EventReceiver<E>,
    mut on_event: F,
) -> Result<(), EngineError>
where
    A: MultiWindowApp,
    E: Send + 'static,
    F: FnMut(&mut A, E, Instant) -> Vec<AppCommand<WindowId, A::Timer>> + 'static,
{
    run_with_events(MultiWindowShell(app), events, move |shell, ev, now| {
        on_event(&mut shell.0, ev, now)
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui::box_;

    struct DummyApp {
        closed: bool,
        dropped: usize,
    }

    impl DesktopApp for DummyApp {
        type Message = ();
        type Timer = ();

        fn window(&self) -> (WindowSpec, (u32, u32)) {
            (
                WindowSpec {
                    title: "Dummy".into(),
                    app_id: "org.example.dummy".into(),
                    min_size: Some((640, 480)),
                },
                (800, 600),
            )
        }

        fn view(&self, _ctx: &mut ViewContext<'_>) -> Element<()> {
            box_()
        }

        fn update(&mut self, _msg: (), _now: Instant) -> Vec<AppCommand<DesktopWindow, ()>> {
            Vec::new()
        }

        fn on_close_requested(&mut self, _now: Instant) -> Vec<AppCommand<DesktopWindow, ()>> {
            self.closed = true;
            vec![AppCommand::Quit]
        }

        fn on_file_drop(
            &mut self,
            event: FileDropEvent,
            _now: Instant,
        ) -> Vec<AppCommand<DesktopWindow, ()>> {
            if let FileDropEvent::Dropped { paths, .. } = event {
                self.dropped += paths.len();
            }
            Vec::new()
        }
    }

    #[test]
    fn desktop_shell_declares_single_window_and_forwards_events() {
        let mut shell = DesktopShell(DummyApp {
            closed: false,
            dropped: 0,
        });
        let surfaces = shell.surfaces();
        assert_eq!(surfaces.len(), 1);
        assert_eq!(surfaces[0].0, DesktopWindow);
        assert_eq!(surfaces[0].1.namespace, "org.example.dummy");

        let now = Instant::now();
        let _ = shell.on_file_drop(
            DesktopWindow,
            FileDropEvent::Dropped {
                pos: (10.0, 20.0),
                paths: vec!["/tmp/a.iso".into(), "/tmp/b.img".into()],
            },
            now,
        );
        assert_eq!(shell.inner().dropped, 2);

        let cmds = shell.on_close_requested(DesktopWindow, now);
        assert_eq!(cmds, vec![AppCommand::Quit]);
        assert!(shell.inner().closed);
    }

    struct MultiDummy {
        ids: Vec<WindowId>,
    }

    impl MultiWindowApp for MultiDummy {
        type Message = ();
        type Timer = ();

        fn windows(&self) -> Vec<(WindowId, WindowSpec, (u32, u32))> {
            self.ids
                .iter()
                .map(|&id| {
                    (
                        id,
                        WindowSpec {
                            title: format!("Win {}", id.raw()),
                            app_id: "org.example.multi".into(),
                            min_size: Some((400, 300)),
                        },
                        (800, 600),
                    )
                })
                .collect()
        }

        fn view(&self, _id: WindowId, _ctx: &mut ViewContext<'_>) -> Element<()> {
            box_()
        }

        fn update(
            &mut self,
            _id: WindowId,
            _msg: (),
            _now: Instant,
        ) -> Vec<AppCommand<WindowId, ()>> {
            Vec::new()
        }
    }

    #[test]
    fn multi_window_shell_declares_multiple_windows_and_default_close_behavior() {
        let mut shell = MultiWindowShell(MultiDummy {
            ids: vec![WindowId::PRIMARY, WindowId::new(1)],
        });
        assert_eq!(shell.surfaces().len(), 2);
        let now = Instant::now();
        // With 2 windows open, default on_close_requested does not quit the app.
        assert!(shell.on_close_requested(WindowId::new(1), now).is_empty());

        // Dropping down to 1 window causes default on_close_requested to quit.
        shell.inner_mut().ids.pop();
        assert_eq!(shell.surfaces().len(), 1);
        assert_eq!(
            shell.on_close_requested(WindowId::PRIMARY, now),
            vec![AppCommand::Quit]
        );
    }
}
