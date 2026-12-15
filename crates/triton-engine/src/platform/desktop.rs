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

    /// Called once right before the event loop exits, with window frame metrics.
    fn on_exit(&mut self, _metrics: Option<&SurfaceMetrics>) {}
}

/// Adapts a [`DesktopApp`] into a [`ShellApp`] so it can be run on the Wayland
/// runtime or driven deterministically in [`crate::HeadlessSession`].
#[derive(Debug)]
pub struct DesktopShell<A>(pub A);

impl<A: DesktopApp> DesktopShell<A> {
    /// Borrow the inner [`DesktopApp`].
    pub fn inner(&self) -> &A {
        &self.0
    }

    /// Mutably borrow the inner [`DesktopApp`].
    pub fn inner_mut(&mut self) -> &mut A {
        &mut self.0
    }

    /// Consume the adapter and return the inner [`DesktopApp`].
    pub fn into_inner(self) -> A {
        self.0
    }
}

impl<A: DesktopApp> ShellApp for DesktopShell<A> {
    type SurfaceId = DesktopWindow;
    type Message = A::Message;
    type Timer = A::Timer;

    fn surfaces(&self) -> Vec<(DesktopWindow, SurfaceSpec)> {
        let (spec, size) = self.0.window();
        vec![(DesktopWindow, SurfaceSpec::window(spec, size))]
    }

    fn view(&self, _id: DesktopWindow, ctx: &mut ViewContext<'_>) -> Element<Self::Message> {
        self.0.view(ctx)
    }

    fn update(
        &mut self,
        _id: DesktopWindow,
        msg: Self::Message,
        now: Instant,
    ) -> Vec<AppCommand<DesktopWindow, Self::Timer>> {
        self.0.update(msg, now)
    }

    fn is_animating(&self, _id: DesktopWindow, now: Instant) -> bool {
        self.0.is_animating(now)
    }

    fn on_start(&mut self, now: Instant) -> Vec<AppCommand<DesktopWindow, Self::Timer>> {
        self.0.on_start(now)
    }

    fn on_timer(
        &mut self,
        tag: Self::Timer,
        now: Instant,
    ) -> Vec<AppCommand<DesktopWindow, Self::Timer>> {
        self.0.on_timer(tag, now)
    }

    fn on_close_requested(
        &mut self,
        _id: DesktopWindow,
        now: Instant,
    ) -> Vec<AppCommand<DesktopWindow, Self::Timer>> {
        self.0.on_close_requested(now)
    }

    fn on_file_drop(
        &mut self,
        _id: DesktopWindow,
        event: FileDropEvent,
        now: Instant,
    ) -> Vec<AppCommand<DesktopWindow, Self::Timer>> {
        self.0.on_file_drop(event, now)
    }

    fn on_pointer_enter(
        &mut self,
        _id: DesktopWindow,
        pos: (f32, f32),
        now: Instant,
    ) -> Vec<AppCommand<DesktopWindow, Self::Timer>> {
        self.0.on_pointer_enter(pos, now)
    }

    fn on_pointer_leave(
        &mut self,
        _id: DesktopWindow,
        now: Instant,
    ) -> Vec<AppCommand<DesktopWindow, Self::Timer>> {
        self.0.on_pointer_leave(now)
    }

    fn on_modifiers(
        &mut self,
        _id: DesktopWindow,
        modifiers: Modifiers,
        now: Instant,
    ) -> Vec<AppCommand<DesktopWindow, Self::Timer>> {
        self.0.on_modifiers(modifiers, now)
    }

    fn on_activation_token(
        &mut self,
        request: u64,
        token: Option<String>,
        now: Instant,
    ) -> Vec<AppCommand<DesktopWindow, Self::Timer>> {
        self.0.on_activation_token(request, token, now)
    }

    fn on_chord(
        &mut self,
        _id: DesktopWindow,
        chord: &Chord,
        now: Instant,
    ) -> Vec<AppCommand<DesktopWindow, Self::Timer>> {
        self.0.on_chord(chord, now)
    }

    fn on_raw_input(
        &mut self,
        _id: DesktopWindow,
        event: RawInputEvent,
        now: Instant,
    ) -> Vec<AppCommand<DesktopWindow, Self::Timer>> {
        self.0.on_raw_input(event, now)
    }

    fn on_layout(
        &mut self,
        _id: DesktopWindow,
        frame: &BuiltFrame<Self::Message>,
        scale: f32,
        now: Instant,
    ) {
        self.0.on_layout(frame, scale, now);
    }

    fn sync_images(&mut self, images: &mut ImageStore) {
        self.0.sync_images(images);
    }

    fn on_exit(&mut self, metrics: &HashMap<DesktopWindow, SurfaceMetrics>) {
        self.0.on_exit(metrics.get(&DesktopWindow));
    }
}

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
}
