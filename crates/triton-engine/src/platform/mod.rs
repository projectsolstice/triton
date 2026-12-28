//! Wayland + SCTK 0.21 + calloop + EGL multi-surface layer-shell host.
//!
//! Shell applications implement [`ShellApp`] in 100% safe Rust and pass it to
//! [`run`]. This module manages:
//! - Multiple independent `LayerSurface`s (`Layer::Top`, `Layer::Overlay`, `Layer::Background`)
//! - Dynamic content-driven surface sizing (measuring the element tree before committing)
//!   with safe shadow-margin padding so islands and floating panels never clip!
//! - Fractional scaling (`wp_fractional_scale_v1` + `wp_viewport`)
//! - Shaped compositor blur (`ext-background-effect-v1` + `rounded_rect_bands`)
//! - Shaped Wayland input regions (`wl_surface.set_input_region`)
//! - Vsync-paced `wl_surface.frame` rendering with zero idle CPU when animations settle
//! - Optional scheduled timers for caret blinking, demo scripting, or clock ticks.
//!
//! This file holds `run`, the [`Runtime`] state and the app's commands;
//! `surfaces` the surface lifecycle, `present` drawing a frame, `lock` the
//! session lock, `keys` key naming, and `handlers` the protocol events.

mod app;
mod desktop;
mod dnd;
pub(crate) mod egl;
mod handlers;
mod keys;
mod lifecycle;
mod lock;
pub(crate) mod memory;
pub(crate) mod outputs;
mod present;
mod region;
mod surfaces;
pub(crate) mod wl_egl;

use keys::to_modifiers;
use lock::LockPhase;
use present::{FrameIntervals, queue_frame, redraw};
use surfaces::{Role, rebuffer_host};

pub use app::{
    AppCommand, EventReceiver, EventSender, FileDropEvent, InputGrab, OutputInfo, PopupParent,
    PopupSpec, SessionLockEvent, ShellApp, SizeClass, SurfaceKind, SurfaceMargin, SurfaceMetrics,
    SurfaceSize, SurfaceSpec, ViewContext, WidgetContext, WindowSpec, event_channel,
};
pub use desktop::{
    DesktopApp, DesktopShell, DesktopWindow, MultiWindowApp, MultiWindowShell, WindowId,
    run_desktop, run_desktop_with_events, run_multi_window, run_multi_window_with_events,
};
pub use dnd::parse_uri_list;
pub use lifecycle::{
    ActivationPayload, SingleInstance, SingleInstanceGuard, SingleInstanceOutcome, WindowGeometry,
    WindowStateStore,
};
pub use outputs::Placement;

use std::collections::{HashMap, HashSet};
use std::time::Instant;

use smithay_client_toolkit::background_effect::BackgroundEffectState;
use smithay_client_toolkit::compositor::{
    CompositorState, FrameCallbackData, Region,
};
use smithay_client_toolkit::activation::{ActivationState, RequestData};
use smithay_client_toolkit::data_device_manager::DataDeviceManagerState;
use smithay_client_toolkit::data_device_manager::data_device::DataDevice;
use smithay_client_toolkit::data_device_manager::data_offer::DragOffer;
use smithay_client_toolkit::data_device_manager::data_source::CopyPasteSource;
use smithay_client_toolkit::globals::GlobalData;
use smithay_client_toolkit::output::OutputState;
use smithay_client_toolkit::primary_selection::PrimarySelectionManagerState;
use smithay_client_toolkit::primary_selection::device::PrimarySelectionDevice;
use smithay_client_toolkit::primary_selection::selection::PrimarySelectionSource;
use smithay_client_toolkit::reexports::calloop::channel as calloop_channel;
use smithay_client_toolkit::reexports::calloop::timer::{TimeoutAction, Timer};
use smithay_client_toolkit::reexports::calloop::{
    EventLoop, LoopHandle, LoopSignal, RegistrationToken,
};
use smithay_client_toolkit::reexports::calloop_wayland_source::WaylandSource;
use smithay_client_toolkit::reexports::client::backend::ObjectId;
use smithay_client_toolkit::reexports::client::globals::registry_queue_init;
use smithay_client_toolkit::reexports::client::protocol::{
    wl_keyboard, wl_output, wl_pointer, wl_seat, wl_surface, wl_touch,
};
use smithay_client_toolkit::reexports::client::{Connection, Proxy as _, QueueHandle};
use smithay_client_toolkit::reexports::protocols::ext::background_effect::v1::client::ext_background_effect_surface_v1::ExtBackgroundEffectSurfaceV1;
use smithay_client_toolkit::reexports::protocols::wp::cursor_shape::v1::client::{
    wp_cursor_shape_device_v1, wp_cursor_shape_manager_v1,
};
use smithay_client_toolkit::reexports::protocols::wp::fractional_scale::v1::client::{
    wp_fractional_scale_manager_v1, wp_fractional_scale_v1,
};
use smithay_client_toolkit::reexports::protocols::wp::idle_inhibit::zv1::client::{
    zwp_idle_inhibit_manager_v1::ZwpIdleInhibitManagerV1,
    zwp_idle_inhibitor_v1::ZwpIdleInhibitorV1,
};
use smithay_client_toolkit::reexports::protocols::wp::keyboard_shortcuts_inhibit::zv1::client::{
    zwp_keyboard_shortcuts_inhibit_manager_v1::ZwpKeyboardShortcutsInhibitManagerV1,
    zwp_keyboard_shortcuts_inhibitor_v1::ZwpKeyboardShortcutsInhibitorV1,
};
use smithay_client_toolkit::reexports::protocols::wp::pointer_constraints::zv1::client::{
    zwp_locked_pointer_v1::ZwpLockedPointerV1,
    zwp_pointer_constraints_v1::{Lifetime as ConstraintLifetime, ZwpPointerConstraintsV1},
};
use smithay_client_toolkit::reexports::protocols::wp::relative_pointer::zv1::client::{
    zwp_relative_pointer_manager_v1::ZwpRelativePointerManagerV1,
    zwp_relative_pointer_v1::ZwpRelativePointerV1,
};
use smithay_client_toolkit::reexports::protocols::wp::viewporter::client::{
    wp_viewport, wp_viewporter,
};
use smithay_client_toolkit::reexports::protocols::xdg::foreign::zv2::client::{
    zxdg_exported_v2::ZxdgExportedV2, zxdg_exporter_v2::ZxdgExporterV2,
};
use smithay_client_toolkit::reexports::protocols::xdg::toplevel_icon::v1::client::xdg_toplevel_icon_manager_v1::XdgToplevelIconManagerV1;
use smithay_client_toolkit::registry::RegistryState;
use smithay_client_toolkit::seat::keyboard::{
    Keysym, Modifiers as XkbModifiers,
};
use smithay_client_toolkit::seat::SeatState;
use smithay_client_toolkit::session_lock::{
    SessionLock, SessionLockState, SessionLockSurface,
};
use smithay_client_toolkit::shell::WaylandSurface;
use smithay_client_toolkit::shell::wlr_layer::{
    KeyboardInteractivity, LayerShell, LayerSurface,
};
use smithay_client_toolkit::shell::xdg::popup::Popup;
use smithay_client_toolkit::shell::xdg::window::{Window, WindowDecorations};
use smithay_client_toolkit::shell::xdg::{XdgPositioner, XdgShell};
use region::rounded_rect_bands;
use xkbcommon::xkb;

use crate::anim::Animator;
use crate::damage::{DamageRect, DamageTracker};
use crate::error::EngineError;
use crate::gpu::{DrawList, Gpu};
use crate::image::ImageStore;
use crate::platform::egl::{Egl, EglSurface};
use crate::platform::wl_egl::{EglWindow, WlEgl};
use crate::text::TextEngine;
use crate::timer::TimerScheduler;
use crate::ui::{
    BlurRect, BuiltFrame, CursorShape, EngineAction, InputEvent, InteractionState, Key, LayoutTree,
    Modifiers, WidgetStateStore,
};

/// Re-exported layer-shell enums for safe consumer use without importing SCTK directly.
pub use smithay_client_toolkit::shell::wlr_layer::{
    Anchor as SurfaceAnchor, KeyboardInteractivity as SurfaceKeyboard, Layer as SurfaceLayer,
};

/// Run a [`ShellApp`] on the Wayland + calloop + EGL/GLES3 runtime.
pub fn run<A: ShellApp>(app: A) -> Result<(), EngineError> {
    run_inner(
        app,
        None::<(
            EventReceiver<()>,
            fn(&mut A, (), Instant) -> Vec<AppCommand<A::SurfaceId, A::Timer>>,
        )>,
    )
}

/// Run a [`ShellApp`] on the Wayland + calloop + EGL/GLES3 runtime with a
/// `calloop`-backed [`EventReceiver`] delivering typed events from background threads.
pub fn run_with_events<A, E, F>(
    app: A,
    events: EventReceiver<E>,
    on_event: F,
) -> Result<(), EngineError>
where
    A: ShellApp,
    E: Send + 'static,
    F: FnMut(&mut A, E, Instant) -> Vec<AppCommand<A::SurfaceId, A::Timer>> + 'static,
{
    run_inner(app, Some((events, on_event)))
}

fn run_inner<A, E, F>(
    app: A,
    external_events: Option<(EventReceiver<E>, F)>,
) -> Result<(), EngineError>
where
    A: ShellApp,
    E: Send + 'static,
    F: FnMut(&mut A, E, Instant) -> Vec<AppCommand<A::SurfaceId, A::Timer>> + 'static,
{
    let conn = Connection::connect_to_env()
        .map_err(|e| EngineError::Wayland(format!("connect_to_env: {e}")))?;
    let (globals, mut event_queue) = registry_queue_init::<Runtime<A>>(&conn)
        .map_err(|e| EngineError::Wayland(format!("registry_queue_init: {e}")))?;
    let qh = event_queue.handle();

    let mut event_loop: EventLoop<'_, Runtime<A>> = EventLoop::try_new()
        .map_err(|e| EngineError::EventLoop(format!("EventLoop::try_new: {e}")))?;
    let loop_handle = event_loop.handle();

    let mut runtime = Runtime::new(
        app,
        &conn,
        &globals,
        &qh,
        loop_handle.clone(),
        event_loop.get_signal(),
    )?;

    // Roundtrip to populate initial wl_output / xdg_output metadata before
    // announcing outputs and syncing initial surfaces.
    let _ = event_queue.roundtrip(&mut runtime);
    let _ = event_queue.roundtrip(&mut runtime);

    WaylandSource::new(conn.clone(), event_queue)
        .insert(loop_handle.clone())
        .map_err(|e| EngineError::EventLoop(format!("insert WaylandSource: {e}")))?;

    if let Some((events, mut on_event)) = external_events {
        let qh_ev = qh.clone();
        loop_handle
            .insert_source(events.rx, move |event, (), rt: &mut Runtime<A>| {
                if let calloop_channel::Event::Msg(ev) = event {
                    let cmds = on_event(&mut rt.app, ev, Instant::now());
                    rt.flush_app_commands(cmds, &qh_ev, "external event");
                }
            })
            .map_err(|e| EngineError::EventLoop(format!("insert EventReceiver: {e}")))?;
    }

    runtime.started = true;
    runtime.notify_outputs(&qh, true, None);

    let start_cmds = runtime.app.on_start(Instant::now());
    runtime.sync_app_images();
    runtime.sync_surfaces(&qh)?;
    runtime.apply_commands(start_cmds, &qh);

    event_loop
        .run(None, &mut runtime, |_| {})
        .map_err(|e| EngineError::EventLoop(format!("event_loop.run: {e}")))?;

    let metrics = runtime.collect_metrics();
    runtime.app.on_exit(&metrics);
    runtime.destroy_all_surfaces();
    // `Quit` stops the loop mid-dispatch: what was asked for last, an unlock
    // above all, must still reach the compositor.
    if let Err(err) = conn.roundtrip() {
        tracing::warn!(%err, "could not flush on exit");
    }
    runtime.fatal.take().map_or(Ok(()), Err)
}

// ── Internal multi-surface Wayland/EGL runtime ──────────────────────────────

struct SurfaceHost<A: ShellApp> {
    spec: SurfaceSpec,
    role: Role,
    window: EglWindow,
    egl_surface: EglSurface,
    viewport: Option<wp_viewport::WpViewport>,
    fractional: Option<wp_fractional_scale_v1::WpFractionalScaleV1>,
    effect: Option<ExtBackgroundEffectSurfaceV1>,
    /// `xdg-foreign-v2` export for toplevel windows (`parent_window` in XDG portals).
    foreign_export: Option<ZxdgExportedV2>,
    foreign_handle: Option<String>,
    logical: (u32, u32),
    buffer: (u32, u32),
    scale: f32,
    configured: bool,
    window_focused: bool,
    window_tiled: bool,
    window_fullscreen: bool,
    window_maximized: bool,
    pending_fullscreen: Option<bool>,
    pending_maximized: Option<bool>,
    redraw_deadline: Option<Instant>,
    frame_pending: bool,
    needs_redraw: bool,
    interaction: InteractionState,
    widget_state: WidgetStateStore,
    layout: LayoutTree,
    animator: Animator,
    built: BuiltFrame<A::Message>,
    last_blur: Vec<BlurRect>,
    /// Input region last sent; `None` forces the next frame to send it.
    last_input: Option<Vec<BlurRect>>,
    /// Intervals between the latest animation frames.
    intervals: FrameIntervals,
    last_frame: Option<Instant>,
    frames: u64,
    /// Buffer-age damage history for partial-damage swaps.
    damage: DamageTracker,
    /// Previous frame's draw list for `DrawList::diff_bounds` content diffs.
    prev_draw_list: DrawList,
    /// `TextEngine::atlas_reuse_gen()` at the time `prev_draw_list` was presented.
    last_atlas_reuse_gen: u64,
    /// A configure changed nothing the buffer shows, so the next frame
    /// commits even if it has nothing new to swap: the compositor waits on a
    /// commit after each configure it sends.
    commit_owed: bool,
    /// When the app dropped this lingering surface from `surfaces()`.
    retiring: Option<Instant>,
}

impl<A: ShellApp> SurfaceHost<A> {
    fn wl_surface(&self) -> &wl_surface::WlSurface {
        self.role.wl_surface()
    }
}

/// A proxy sends nothing when dropped: the objects added to the surface are
/// destroyed here, before the role takes the `wl_surface` with it, or each
/// surface opened and closed would leave them alive in the compositor.
impl<A: ShellApp> Drop for SurfaceHost<A> {
    fn drop(&mut self) {
        if let Some(effect) = self.effect.take() {
            effect.destroy();
        }
        if let Some(viewport) = self.viewport.take() {
            viewport.destroy();
        }
        if let Some(fractional) = self.fractional.take() {
            fractional.destroy();
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct SurfaceTag<Id>(Id);

struct ActiveInputGrab<Id> {
    surface: Id,
    pointer_locked: bool,
    inhibitor: Option<ZwpKeyboardShortcutsInhibitorV1>,
    locked_pointer: Option<ZwpLockedPointerV1>,
    relative_pointer: Option<ZwpRelativePointerV1>,
}

impl<Id> ActiveInputGrab<Id> {
    fn destroy(mut self) {
        if let Some(rel) = self.relative_pointer.take() {
            rel.destroy();
        }
        if let Some(lock) = self.locked_pointer.take() {
            lock.destroy();
        }
        if let Some(inh) = self.inhibitor.take() {
            inh.destroy();
        }
    }
}

type DndPayload<Id> = (u64, Id, (f32, f32), Result<Vec<std::path::PathBuf>, String>);

struct PasteDelivery<Id> {
    surface: Id,
    target: Option<crate::ui::NodeKey>,
    generation: u64,
    text: String,
}

pub(super) fn read_pipe_bounded(
    pipe: smithay_client_toolkit::data_device_manager::ReadPipe,
    max_bytes: usize,
    timeout: std::time::Duration,
) -> Result<Vec<u8>, String> {
    use smithay_client_toolkit::reexports::calloop::generic::Generic;
    use smithay_client_toolkit::reexports::calloop::timer::{TimeoutAction, Timer};
    use smithay_client_toolkit::reexports::calloop::{Interest, Mode, PostAction};
    use std::io::Read as _;

    struct ReadState {
        buf: Vec<u8>,
        done: bool,
        err: Option<String>,
    }

    let mut event_loop: EventLoop<'_, ReadState> =
        EventLoop::try_new().map_err(|e| format!("paste event loop: {e}"))?;
    let handle = event_loop.handle();
    handle
        .insert_source(
            Timer::from_duration(timeout),
            |_, _, state: &mut ReadState| {
                state.err = Some("timed out waiting for clipboard sender".into());
                state.done = true;
                TimeoutAction::Drop
            },
        )
        .map_err(|e| format!("paste timer: {e}"))?;

    let file = std::fs::File::from(std::os::fd::OwnedFd::from(pipe));
    handle
        .insert_source(
            Generic::new(file, Interest::READ, Mode::Level),
            move |_readiness, file, state: &mut ReadState| {
                let mut chunk = [0u8; 8192];
                match (&**file).read(&mut chunk) {
                    Ok(0) => {
                        state.done = true;
                        Ok(PostAction::Remove)
                    }
                    Ok(n) => {
                        if state.buf.len().saturating_add(n) > max_bytes {
                            state.err =
                                Some(format!("clipboard payload exceeded {max_bytes} byte limit"));
                            state.done = true;
                            return Ok(PostAction::Remove);
                        }
                        state.buf.extend_from_slice(&chunk[..n]);
                        Ok(PostAction::Continue)
                    }
                    Err(e) if e.kind() == std::io::ErrorKind::Interrupted => {
                        Ok(PostAction::Continue)
                    }
                    Err(e) => {
                        state.err = Some(format!("clipboard pipe read failed: {e}"));
                        state.done = true;
                        Ok(PostAction::Remove)
                    }
                }
            },
        )
        .map_err(|e| format!("paste pipe source: {e}"))?;

    let mut state = ReadState {
        buf: Vec::new(),
        done: false,
        err: None,
    };
    while !state.done {
        event_loop
            .dispatch(Some(timeout), &mut state)
            .map_err(|e| format!("paste dispatch: {e}"))?;
    }
    if let Some(err) = state.err {
        return Err(err);
    }
    Ok(state.buf)
}

/// Tracked state of a single active `wl_touch` contact point.
struct TouchPoint<Id> {
    surface: Id,
    start: (f32, f32),
    last: (f32, f32),
    dragging: bool,
}

struct Runtime<A: ShellApp> {
    app: A,
    registry_state: RegistryState,
    output_state: OutputState,
    seat_state: SeatState,
    compositor: CompositorState,
    layer_shell: Option<LayerShell>,
    xdg_shell: Option<XdgShell>,
    data_device_manager: Option<DataDeviceManagerState>,
    /// Per-seat `wl_data_device` instances.
    data_devices: Vec<(wl_seat::WlSeat, DataDevice)>,
    /// Active Wayland clipboard selection owned by this client (`AppCommand::CopyClipboard`).
    clipboard_source: Option<(CopyPasteSource, String)>,
    /// Primary selection manager (`zwp_primary_selection_v1`) for middle-click paste.
    primary_selection_manager: Option<PrimarySelectionManagerState>,
    /// Per-seat primary selection devices.
    primary_devices: Vec<(wl_seat::WlSeat, PrimarySelectionDevice)>,
    /// Active primary selection source owned by this client.
    primary_source: Option<(PrimarySelectionSource, String)>,
    /// Active file drag-and-drop `(data_device_id, surface_id, logical_pos)` accepting `text/uri-list`.
    dnd_active: Option<(ObjectId, A::SurfaceId, (f32, f32))>,
    /// In-flight drop offers keyed by transfer ID so overlapping drops never finish the wrong offer.
    dnd_pending_offers: HashMap<u64, DragOffer>,
    next_dnd_transfer_id: u64,
    next_popup_reposition_token: u32,
    /// Channel delivering parsed dropped file paths from the pipe-reader thread.
    dnd_tx: calloop_channel::SyncSender<DndPayload<A::SurfaceId>>,
    /// Channel delivering UTF-8 clipboard paste payloads from a non-blocking reader thread.
    paste_tx: calloop_channel::SyncSender<PasteDelivery<A::SurfaceId>>,
    /// Monotonic generation incremented on every paste request so stale
    /// asynchronous transfers are discarded.
    paste_generation: u64,
    /// Number of active background clipboard reader threads (bounded).
    paste_inflight: std::sync::Arc<std::sync::atomic::AtomicUsize>,
    /// Wayland connection handle for flushing clipboard receive pipes immediately.
    conn: Connection,
    lock_state: SessionLockState,
    lock: LockPhase,
    effect_state: BackgroundEffectState,
    /// Whether `ext-background-effect-v1` reports `Capability::Blur` (default
    /// `true` until the compositor explicitly advertises capabilities without it).
    blur_supported: bool,
    fs_manager: Option<wp_fractional_scale_manager_v1::WpFractionalScaleManagerV1>,
    inhibit_manager: Option<ZwpKeyboardShortcutsInhibitManagerV1>,
    idle_inhibit_manager: Option<ZwpIdleInhibitManagerV1>,
    /// Whether the app currently requests a Wayland idle inhibitor (e.g. Caffeinate).
    idle_inhibit_wanted: bool,
    /// Active compositor idle inhibitor and the surface it is attached to.
    idle_inhibitor: Option<(A::SurfaceId, ZwpIdleInhibitorV1)>,
    pointer_constraints: Option<ZwpPointerConstraintsV1>,
    relative_pointer_manager: Option<ZwpRelativePointerManagerV1>,
    cursor_shape_manager: Option<wp_cursor_shape_manager_v1::WpCursorShapeManagerV1>,
    cursor_shape_device: Option<wp_cursor_shape_device_v1::WpCursorShapeDeviceV1>,
    /// Last `wl_pointer::enter` `(surface_id, serial)` for hiding/restoring the host cursor.
    pointer_enter_serial: Option<(A::SurfaceId, u32)>,
    /// Last cursor shape sent to `wp_cursor_shape_device_v1` (avoid redundant requests).
    last_cursor_shape: Option<Option<CursorShape>>,
    /// Active raw input grab (VM viewport / game capture).
    input_grab: Option<ActiveInputGrab<A::SurfaceId>>,
    /// Typing through an input method (`text-input-v3`), where the
    /// compositor offers it.
    text_input_manager: Option<smithay_client_toolkit::reexports::protocols::wp::text_input::zv3::client::zwp_text_input_manager_v3::ZwpTextInputManagerV3>,
    text_input: Option<smithay_client_toolkit::reexports::protocols::wp::text_input::zv3::client::zwp_text_input_v3::ZwpTextInputV3>,
    /// Text the input method committed, applied at its `done`.
    ime_commit: Option<String>,
    /// Preedit composition string from the input method (pending commit).
    ime_preedit: Option<String>,
    /// Pending `(before_bytes, after_bytes)` surrounding-text deletion from IME.
    ime_delete_surrounding: Option<(u32, u32)>,
    /// The text-input object has entered one of our surfaces.
    ime_entered: bool,
    /// The caret last sent to the input method (surface px), `Some` while
    /// the object is enabled: only while a text field has focus.
    ime_caret: Option<[i32; 4]>,
    /// Last sensitivity flag sent to the input method (`Password` on lock screens).
    ime_sensitive: bool,
    seat: Option<wl_seat::WlSeat>,
    qh: QueueHandle<Runtime<A>>,
    activation: Option<ActivationState>,
    /// The serial of the latest click or key press, and where it was.
    last_input: Option<(u32, wl_surface::WlSurface)>,
    /// The surface recording a shortcut, and what holds the compositor off.
    recording: Option<(A::SurfaceId, Option<ZwpKeyboardShortcutsInhibitorV1>)>,
    /// To name a key by its unshifted symbol while recording.
    keymap: Option<xkb::Keymap>,
    layout: u32,
    viewporter: Option<wp_viewporter::WpViewporter>,
    toplevel_icon_manager: Option<XdgToplevelIconManagerV1>,
    xdg_exporter: Option<ZxdgExporterV2>,

    egl: Egl,
    wl_egl: WlEgl,
    gpu: Option<Gpu>,
    text: TextEngine,
    images: ImageStore,
    draw_list: DrawList,

    hosts: HashMap<A::SurfaceId, SurfaceHost<A>>,
    output_scales: HashMap<String, f32>,
    keyboard: Option<wl_keyboard::WlKeyboard>,
    pointer: Option<wl_pointer::WlPointer>,
    touch: Option<wl_touch::WlTouch>,
    /// Active touch points keyed by Wayland touch id for tap/scroll translation.
    touch_points: HashMap<i32, TouchPoint<A::SurfaceId>>,
    keyboard_surface: Option<A::SurfaceId>,
    /// The keyboard just entered a surface and `on_modifiers` waits for the
    /// `wl_keyboard.modifiers` that follows `enter` with what is held now.
    report_modifiers_on_enter: bool,
    modifiers: XkbModifiers,
    loop_handle: LoopHandle<'static, Runtime<A>>,
    signal: LoopSignal,
    /// Central deadline scheduler for `AppCommand::ScheduleTimer` tags.
    timers: TimerScheduler<A::Timer>,
    /// The single armed calloop timer (earliest deadline), if any.
    timer_token: Option<RegistrationToken>,
    /// The single armed calloop timer for widget-scheduled one-shot redraws.
    redraw_timer: Option<(Instant, RegistrationToken)>,
    /// The timer that reaps lingering surfaces, and when it fires.
    linger_timer: Option<(Instant, RegistrationToken)>,
    /// Global reduced-motion flag forwarded to every surface's `Animator`.
    reduce_motion: bool,
    a11y: crate::a11y::A11yBridge,
    /// True once initial startup roundtrips complete and `on_outputs_changed` can fire.
    started: bool,
    /// Last output inventory delivered to `app.on_outputs_changed`.
    last_outputs: outputs::Outputs,
    /// Surfaces waiting for the output they name, logged once each until
    /// the outputs next change.
    unplaced: HashSet<A::SurfaceId>,
    /// Why the loop stopped, when it cannot go on (the GPU was lost).
    fatal: Option<EngineError>,
}

/// Fields drop in declaration order, so `egl` and `wl_egl` (the loaded
/// libraries) would go before `hosts` and `gpu`, which call into them. This
/// tears the surfaces and GL objects down first, while the libraries are
/// still loaded.
impl<A: ShellApp> Drop for Runtime<A> {
    fn drop(&mut self) {
        if let Some(grab) = self.input_grab.take() {
            grab.destroy();
        }
        self.destroy_all_surfaces();
        let _ = self.egl.make_current(None);
        drop(self.gpu.take());
    }
}

impl<A: ShellApp> Runtime<A> {
    fn new(
        app: A,
        conn: &Connection,
        globals: &wayland_client::globals::GlobalList,
        qh: &QueueHandle<Runtime<A>>,
        loop_handle: LoopHandle<'static, Runtime<A>>,
        signal: LoopSignal,
    ) -> Result<Self, EngineError> {
        let compositor = CompositorState::bind(globals, qh)
            .map_err(|e| EngineError::Wayland(format!("wl_compositor: {e}")))?;
        let layer_shell = LayerShell::bind(globals, qh)
            .inspect_err(
                |e| tracing::info!(%e, "zwlr_layer_shell_v1 unavailable; layer surfaces disabled"),
            )
            .ok();
        let effect_state = BackgroundEffectState::new(globals, qh);
        let xdg_shell = XdgShell::bind(globals, qh)
            .inspect_err(|e| tracing::info!(%e, "xdg_wm_base unavailable; windows disabled"))
            .ok();
        let data_device_manager = DataDeviceManagerState::bind(globals, qh)
            .inspect_err(|e| tracing::info!(%e, "wl_data_device_manager unavailable; drag-and-drop disabled"))
            .ok();
        let primary_selection_manager = PrimarySelectionManagerState::bind(globals, qh)
            .inspect_err(|e| tracing::debug!(%e, "zwp_primary_selection_v1 unavailable"))
            .ok();
        let (dnd_tx, dnd_rx) = calloop_channel::sync_channel::<DndPayload<A::SurfaceId>>(64);
        let qh_dnd = qh.clone();
        loop_handle
            .insert_source(dnd_rx, move |event, (), rt: &mut Runtime<A>| {
                if let calloop_channel::Event::Msg((transfer_id, id, pos, result)) = event {
                    let offer = rt.dnd_pending_offers.remove(&transfer_id);
                    match result {
                        Ok(paths) if !paths.is_empty() => {
                            if let Some(offer) = offer {
                                offer.finish();
                                offer.destroy();
                            }
                            let cmds = rt.app.on_file_drop(
                                id,
                                FileDropEvent::Dropped { pos, paths },
                                Instant::now(),
                            );
                            rt.flush_app_commands(cmds, &qh_dnd, "file drop");
                        }
                        Ok(_) => {
                            if let Some(offer) = offer {
                                offer.destroy();
                            }
                            let cmds = rt.app.on_file_drop(id, FileDropEvent::Left, Instant::now());
                            rt.flush_app_commands(cmds, &qh_dnd, "file drop empty");
                        }
                        Err(err) => {
                            tracing::warn!(%err, "file drag-and-drop transfer failed");
                            if let Some(offer) = offer {
                                offer.destroy();
                            }
                            let cmds = rt.app.on_file_drop(id, FileDropEvent::Left, Instant::now());
                            rt.flush_app_commands(cmds, &qh_dnd, "file drop failed");
                        }
                    }
                }
            })
            .map_err(|e| EngineError::EventLoop(format!("insert dnd channel: {e}")))?;
        let (paste_tx, paste_rx) = calloop_channel::sync_channel::<PasteDelivery<A::SurfaceId>>(32);
        let qh_paste = qh.clone();
        loop_handle
            .insert_source(paste_rx, move |event, (), rt: &mut Runtime<A>| {
                if let calloop_channel::Event::Msg(delivery) = event {
                    if delivery.generation != rt.paste_generation {
                        tracing::debug!(
                            delivery_gen = delivery.generation,
                            current_gen = rt.paste_generation,
                            "discarding stale clipboard paste transfer"
                        );
                        return;
                    }
                    let focus_matches = rt
                        .hosts
                        .get(&delivery.surface)
                        .is_some_and(|h| h.interaction.focused == delivery.target);
                    if !focus_matches {
                        tracing::debug!(
                            "discarding clipboard paste because focus moved before EOF"
                        );
                        return;
                    }
                    rt.dispatch_ui_event(
                        delivery.surface,
                        &InputEvent::Paste(delivery.text),
                        &qh_paste,
                    );
                }
            })
            .map_err(|e| EngineError::EventLoop(format!("insert paste channel: {e}")))?;
        let lock_state = SessionLockState::new(globals, qh);
        let fs_manager = globals
            .bind::<wp_fractional_scale_manager_v1::WpFractionalScaleManagerV1, _, _>(
                qh,
                1..=1,
                GlobalData,
            )
            .ok();
        let inhibit_manager = globals
            .bind::<ZwpKeyboardShortcutsInhibitManagerV1, _, _>(qh, 1..=1, GlobalData)
            .ok();
        let idle_inhibit_manager = globals
            .bind::<ZwpIdleInhibitManagerV1, _, _>(qh, 1..=1, GlobalData)
            .ok();
        let pointer_constraints = globals
            .bind::<ZwpPointerConstraintsV1, _, _>(qh, 1..=1, GlobalData)
            .ok();
        let relative_pointer_manager = globals
            .bind::<ZwpRelativePointerManagerV1, _, _>(qh, 1..=1, GlobalData)
            .ok();
        let cursor_shape_manager = globals
            .bind::<wp_cursor_shape_manager_v1::WpCursorShapeManagerV1, _, _>(qh, 1..=1, GlobalData)
            .ok();
        let text_input_manager = globals
            .bind::<smithay_client_toolkit::reexports::protocols::wp::text_input::zv3::client::zwp_text_input_manager_v3::ZwpTextInputManagerV3, _, _>(
                qh,
                1..=1,
                GlobalData,
            )
            .ok();
        let viewporter = globals
            .bind::<wp_viewporter::WpViewporter, _, _>(qh, 1..=1, GlobalData)
            .ok();
        let toplevel_icon_manager = globals
            .bind::<XdgToplevelIconManagerV1, _, _>(qh, 1..=1, GlobalData)
            .ok();
        let xdg_exporter = globals
            .bind::<ZxdgExporterV2, _, _>(qh, 1..=1, GlobalData)
            .ok();

        tracing::info!(
            fractional_scale = fs_manager.is_some(),
            viewporter = viewporter.is_some(),
            bg_effect = effect_state.ext_background_effect_manager_v1().is_ok(),
            toplevel_icon = toplevel_icon_manager.is_some(),
            xdg_foreign = xdg_exporter.is_some(),
            "bound Wayland globals"
        );

        let egl = Egl::from_connection(conn)?;
        let wl_egl = WlEgl::load()?;
        let mut text = TextEngine::embedded_only();
        spawn_font_scan(&loop_handle, &mut text);

        let seat_state = SeatState::new(globals, qh);
        let mut data_devices = Vec::new();
        if let Some(mgr) = &data_device_manager {
            for seat in seat_state.seats() {
                let dd = mgr.get_data_device(qh, &seat);
                data_devices.push((seat, dd));
            }
        }
        let mut primary_devices = Vec::new();
        if let Some(mgr) = &primary_selection_manager {
            for seat in seat_state.seats() {
                let pd = mgr.get_selection_device(qh, &seat);
                primary_devices.push((seat, pd));
            }
        }

        Ok(Self {
            app,
            qh: qh.clone(),
            registry_state: RegistryState::new(globals),
            output_state: OutputState::new(globals, qh),
            seat_state,
            compositor,
            layer_shell,
            xdg_shell,
            data_device_manager,
            data_devices,
            clipboard_source: None,
            primary_selection_manager,
            primary_devices,
            primary_source: None,
            dnd_active: None,
            dnd_pending_offers: HashMap::new(),
            next_dnd_transfer_id: 1,
            next_popup_reposition_token: 1,
            dnd_tx,
            paste_tx,
            paste_generation: 0,
            paste_inflight: std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0)),
            conn: conn.clone(),
            lock_state,
            lock: LockPhase::Unlocked,
            effect_state,
            blur_supported: true,
            fs_manager,
            inhibit_manager,
            idle_inhibit_manager,
            idle_inhibit_wanted: false,
            idle_inhibitor: None,
            pointer_constraints,
            relative_pointer_manager,
            cursor_shape_manager,
            cursor_shape_device: None,
            pointer_enter_serial: None,
            last_cursor_shape: None,
            input_grab: None,
            text_input_manager,
            text_input: None,
            ime_commit: None,
            ime_preedit: None,
            ime_delete_surrounding: None,
            ime_entered: false,
            ime_caret: None,
            ime_sensitive: false,
            seat: None,
            activation: ActivationState::bind(globals, qh)
                .inspect_err(|e| tracing::info!(%e, "xdg_activation_v1 unavailable"))
                .ok(),
            last_input: None,
            recording: None,
            keymap: None,
            layout: 0,
            viewporter,
            toplevel_icon_manager,
            xdg_exporter,
            egl,
            wl_egl,
            gpu: None,
            text,
            images: ImageStore::new(),
            draw_list: DrawList::default(),
            hosts: HashMap::new(),
            output_scales: HashMap::new(),
            keyboard: None,
            pointer: None,
            touch: None,
            touch_points: HashMap::new(),
            keyboard_surface: None,
            report_modifiers_on_enter: false,
            modifiers: XkbModifiers::default(),
            loop_handle,
            signal,
            timers: TimerScheduler::new(),
            timer_token: None,
            redraw_timer: None,
            linger_timer: None,
            reduce_motion: false,
            a11y: crate::a11y::A11yBridge::new("Triton"),
            started: false,
            last_outputs: outputs::Outputs::default(),
            unplaced: HashSet::new(),
            fatal: None,
        })
    }

    pub(super) fn sync_cursor_visibility(&mut self) {
        let Some((surface_id, serial)) = self.pointer_enter_serial else {
            self.last_cursor_shape = None;
            return;
        };
        let Some(pointer) = &self.pointer else {
            return;
        };
        // Only hide/change the cursor when `wp_cursor_shape_v1` is available to
        // restore it cleanly on release; otherwise we could leave the cursor
        // permanently invisible on compositors without cursor-shape support.
        let Some(dev) = &self.cursor_shape_device else {
            return;
        };
        let desired = if self
            .input_grab
            .as_ref()
            .is_some_and(|g| g.surface == surface_id)
        {
            None
        } else {
            Some(
                self.hosts
                    .get(&surface_id)
                    .map_or(CursorShape::Default, |h| h.interaction.cursor),
            )
        };
        if self.last_cursor_shape == Some(desired) {
            return;
        }
        self.last_cursor_shape = Some(desired);
        match desired {
            None => pointer.set_cursor(serial, None, 0, 0),
            Some(shape) => dev.set_shape(serial, to_wayland_cursor_shape(shape)),
        }
    }
}

fn to_wayland_cursor_shape(shape: CursorShape) -> wp_cursor_shape_device_v1::Shape {
    use wp_cursor_shape_device_v1::Shape;
    match shape {
        CursorShape::Default => Shape::Default,
        CursorShape::Pointer => Shape::Pointer,
        CursorShape::Text => Shape::Text,
        CursorShape::Grab => Shape::Grab,
        CursorShape::Grabbing => Shape::Grabbing,
        CursorShape::EwResize => Shape::EwResize,
        CursorShape::NsResize => Shape::NsResize,
        CursorShape::NeswResize => Shape::NeswResize,
        CursorShape::NwseResize => Shape::NwseResize,
        CursorShape::NotAllowed => Shape::NotAllowed,
        CursorShape::Progress => Shape::Progress,
        CursorShape::Wait => Shape::Wait,
        CursorShape::Crosshair => Shape::Crosshair,
        CursorShape::Move => Shape::Move,
    }
}

impl<A: ShellApp> Runtime<A> {
    fn set_input_grab(&mut self, spec: Option<(A::SurfaceId, InputGrab)>, qh: &QueueHandle<Self>) {
        if let Some(prev) = self.input_grab.take() {
            prev.destroy();
        }
        let Some((id, grab)) = spec else {
            self.sync_cursor_visibility();
            return;
        };
        let Some(host) = self.hosts.get(&id) else {
            return;
        };
        let wl_surface = host.wl_surface();
        let inhibitor = if grab.inhibit_shortcuts {
            match (&self.inhibit_manager, &self.seat) {
                (Some(manager), Some(seat)) => {
                    Some(manager.inhibit_shortcuts(wl_surface, seat, qh, GlobalData))
                }
                _ => None,
            }
        } else {
            None
        };
        let (locked_pointer, relative_pointer) = if grab.lock_pointer {
            match (
                &self.pointer_constraints,
                &self.relative_pointer_manager,
                &self.pointer,
            ) {
                (Some(constraints), Some(mgr), Some(pointer)) => (
                    Some(constraints.lock_pointer(
                        wl_surface,
                        pointer,
                        None,
                        ConstraintLifetime::Persistent,
                        qh,
                        SurfaceTag(id),
                    )),
                    Some(mgr.get_relative_pointer(pointer, qh, SurfaceTag(id))),
                ),
                _ => {
                    tracing::warn!(
                        "pointer lock requested but zwp_pointer_constraints_v1 or zwp_relative_pointer_v1 unavailable"
                    );
                    let qh_idle = qh.clone();
                    self.loop_handle.insert_idle(move |rt| {
                        let cmds = rt.app.on_raw_input(
                            id,
                            crate::ui::RawInputEvent::PointerLockChanged { locked: false },
                            Instant::now(),
                        );
                        rt.flush_app_commands(cmds, &qh_idle, "pointer lock unavailable");
                    });
                    (None, None)
                }
            }
        } else {
            (None, None)
        };
        self.input_grab = Some(ActiveInputGrab {
            surface: id,
            pointer_locked: false,
            inhibitor,
            locked_pointer,
            relative_pointer,
        });
        self.sync_cursor_visibility();
    }

    fn record_shortcut(&mut self, id: Option<A::SurfaceId>, qh: &QueueHandle<Self>) {
        if let Some((_, Some(inhibitor))) = self.recording.take() {
            inhibitor.destroy();
        }
        let Some(id) = id else {
            return;
        };
        let inhibitor = match (&self.inhibit_manager, &self.seat, self.hosts.get(&id)) {
            (Some(manager), Some(seat), Some(host)) => {
                Some(manager.inhibit_shortcuts(host.wl_surface(), seat, qh, GlobalData))
            }
            _ => None,
        };
        self.recording = Some((id, inhibitor));
    }

    fn apply_commands(
        &mut self,
        cmds: Vec<AppCommand<A::SurfaceId, A::Timer>>,
        qh: &QueueHandle<Self>,
    ) {
        for cmd in cmds {
            match cmd {
                AppCommand::Redraw(id) => {
                    if let Some(host) = self.hosts.get_mut(&id) {
                        redraw(host, qh);
                    }
                }
                AppCommand::RedrawAll => {
                    for host in self.hosts.values_mut() {
                        redraw(host, qh);
                    }
                }
                AppCommand::Focus(id, key) => {
                    if let Some(host) = self.hosts.get_mut(&id) {
                        host.interaction.focused = Some(key);
                        redraw(host, qh);
                    }
                }
                AppCommand::ScrollIntoView(id, key) => {
                    if let Some(host) = self.hosts.get_mut(&id) {
                        host.interaction.request_scroll_into_view(key);
                        redraw(host, qh);
                    }
                }
                AppCommand::ScrollIntoViewAligned(id, key, align) => {
                    if let Some(host) = self.hosts.get_mut(&id) {
                        host.interaction
                            .request_scroll_into_view_aligned(key, align);
                        redraw(host, qh);
                    }
                }
                AppCommand::ScheduleTimer { tag, delay } => {
                    self.timers.schedule(tag, delay, Instant::now());
                    self.rearm_timer(qh);
                }
                AppCommand::CancelTimer(tag) => {
                    self.timers.cancel(tag);
                    self.rearm_timer(qh);
                }
                AppCommand::PauseTimer(tag) => {
                    self.timers.pause(tag, Instant::now());
                    self.rearm_timer(qh);
                }
                AppCommand::ResumeTimer(tag) => {
                    self.timers.resume(tag, Instant::now());
                    self.rearm_timer(qh);
                }
                AppCommand::RecordShortcut(id) => self.record_shortcut(id, qh),
                AppCommand::RequestActivation(request) => self.request_activation(request, qh),
                AppCommand::ActivateSurface { id, token } => {
                    if let (Some(activation), Some(host)) = (&self.activation, self.hosts.get(&id))
                    {
                        activation.activate::<Self>(host.wl_surface(), token);
                    }
                }
                AppCommand::CopyClipboard(text) => self.copy_to_clipboard(text, qh),
                AppCommand::RequestClipboardPaste(id) => self.request_clipboard_paste(id),
                AppCommand::SetPrimarySelection(text) => self.set_primary_selection(text, qh),
                AppCommand::RequestPrimaryPaste(id) => self.request_primary_paste(id),
                AppCommand::SetIdleInhibit(enabled) => {
                    self.idle_inhibit_wanted = enabled;
                    self.sync_idle_inhibit(qh);
                }
                AppCommand::SetInputGrab(spec) => self.set_input_grab(spec, qh),
                AppCommand::SetFullscreen(id, fullscreen) => {
                    if let Some(host) = self.hosts.get(&id)
                        && let Role::Window(window) = &host.role
                    {
                        if fullscreen {
                            window.set_fullscreen(None);
                        } else {
                            window.unset_fullscreen();
                        }
                    }
                }
                AppCommand::SetMaximized(id, maximized) => {
                    if let Some(host) = self.hosts.get(&id)
                        && let Role::Window(window) = &host.role
                    {
                        if maximized {
                            window.set_maximized();
                        } else {
                            window.unset_maximized();
                        }
                    }
                }
                AppCommand::MinimizeWindow(id) => {
                    if let Some(host) = self.hosts.get(&id)
                        && let Role::Window(window) = &host.role
                    {
                        window.set_minimized();
                    }
                }
                AppCommand::StartWindowMove(id) => {
                    if let (Some(seat), Some((serial, _))) = (&self.seat, &self.last_input)
                        && let Some(host) = self.hosts.get(&id)
                        && let Role::Window(window) = &host.role
                    {
                        window.move_(seat, *serial);
                    }
                }
                AppCommand::SetReduceMotion(enabled) => {
                    if self.reduce_motion != enabled {
                        self.reduce_motion = enabled;
                        for host in self.hosts.values_mut() {
                            redraw(host, qh);
                        }
                    }
                }
                AppCommand::Quit => {
                    self.signal.stop();
                }
            }
        }
    }

    /// Flush app state changes after a callback: stage image updates, reconcile
    /// surfaces, and execute returned [`AppCommand`]s.
    fn request_activation(&mut self, request: u64, qh: &QueueHandle<Self>) {
        if let (Some(activation), Some(seat), Some((serial, surface))) =
            (&self.activation, &self.seat, &self.last_input)
        {
            let app_id = self
                .surface_id_for_wl(surface)
                .and_then(|id| self.hosts.get(&id))
                .and_then(|host| match &host.spec.kind {
                    SurfaceKind::Window(w) if !w.app_id.is_empty() => Some(w.app_id.clone()),
                    _ => None,
                });
            activation.request_token(
                qh,
                RequestData {
                    app_id,
                    seat_and_serial: Some((seat.clone(), *serial)),
                    surface: surface.is_alive().then(|| surface.clone()),
                    udata: request,
                },
            );
            return;
        }
        // Answered from the loop: the app is still returning its commands.
        let qh = qh.clone();
        self.loop_handle.insert_idle(move |runtime| {
            runtime.deliver_token(request, None, &qh);
        });
    }

    fn deliver_token(&mut self, request: u64, token: Option<String>, qh: &QueueHandle<Self>) {
        let cmds = self.app.on_activation_token(request, token, Instant::now());
        self.flush_app_commands(cmds, qh, "activation token");
    }

    fn request_clipboard_paste(&mut self, id: A::SurfaceId) {
        use std::sync::atomic::Ordering;
        const MAX_PASTE_INFLIGHT: usize = 4;
        const MAX_PASTE_BYTES: usize = 4 * 1024 * 1024;
        const PASTE_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(2);

        let target = self.hosts.get(&id).and_then(|h| h.interaction.focused);
        let dd = self
            .seat
            .as_ref()
            .and_then(|active| {
                self.data_devices
                    .iter()
                    .find(|(s, _)| s == active)
                    .map(|(_, dd)| dd)
            })
            .or_else(|| self.data_devices.first().map(|(_, dd)| dd));
        let Some(dd) = dd else {
            return;
        };
        let Some(offer) = dd.data().selection_offer() else {
            return;
        };
        const TEXT_MIMES: &[&str] = &["text/plain;charset=utf-8", "UTF8_STRING", "text/plain"];
        let chosen = offer.with_mime_types(|mimes| {
            TEXT_MIMES
                .iter()
                .find(|want| mimes.iter().any(|m| m == **want))
                .map(|s| (*s).to_owned())
        });
        let Some(mime) = chosen else {
            return;
        };
        let prev = self.paste_inflight.fetch_add(1, Ordering::AcqRel);
        if prev >= MAX_PASTE_INFLIGHT {
            self.paste_inflight.fetch_sub(1, Ordering::AcqRel);
            tracing::warn!("dropping clipboard paste request: too many concurrent transfers");
            return;
        }
        let Ok(pipe) = offer.receive(mime) else {
            self.paste_inflight.fetch_sub(1, Ordering::AcqRel);
            return;
        };
        let _ = self.conn.flush();
        self.paste_generation = self.paste_generation.wrapping_add(1);
        let generation = self.paste_generation;
        let tx = self.paste_tx.clone();
        let inflight = std::sync::Arc::clone(&self.paste_inflight);
        if let Err(err) = std::thread::Builder::new()
            .name("triton-paste-read".into())
            .spawn(move || {
                struct Guard(std::sync::Arc<std::sync::atomic::AtomicUsize>);
                impl Drop for Guard {
                    fn drop(&mut self) {
                        self.0.fetch_sub(1, Ordering::AcqRel);
                    }
                }
                let _guard = Guard(inflight);
                match read_pipe_bounded(pipe, MAX_PASTE_BYTES, PASTE_TIMEOUT) {
                    Ok(buf) => match String::from_utf8(buf) {
                        Ok(text) if !text.is_empty() => {
                            let _ = tx.send(PasteDelivery {
                                surface: id,
                                target,
                                generation,
                                text,
                            });
                        }
                        Ok(_) => {}
                        Err(err) => {
                            tracing::warn!(%err, "clipboard paste payload was not valid UTF-8");
                        }
                    },
                    Err(err) => {
                        tracing::warn!(%err, "clipboard paste read aborted");
                    }
                }
            })
        {
            self.paste_inflight.fetch_sub(1, Ordering::AcqRel);
            tracing::warn!(%err, "failed to spawn clipboard paste reader thread");
        }
    }

    fn copy_to_clipboard(&mut self, text: String, qh: &QueueHandle<Self>) {
        let Some(mgr) = &self.data_device_manager else {
            tracing::warn!("wl_data_device_manager unavailable; cannot copy to clipboard");
            return;
        };
        let dd = self
            .seat
            .as_ref()
            .and_then(|active_seat| {
                self.data_devices
                    .iter()
                    .find(|(seat, _)| seat == active_seat)
                    .map(|(_, dd)| dd)
            })
            .or_else(|| self.data_devices.first().map(|(_, dd)| dd));
        let Some(dd) = dd else {
            tracing::warn!("no wl_data_device bound; cannot copy to clipboard");
            return;
        };
        let serial = self.last_input.as_ref().map(|(s, _)| *s).unwrap_or(0);
        let source = mgr.create_copy_paste_source(
            qh,
            ["text/plain;charset=utf-8", "text/plain", "UTF8_STRING"],
        );
        source.set_selection(dd, serial);
        self.clipboard_source = Some((source, text));
    }

    pub(super) fn request_primary_paste(&mut self, id: A::SurfaceId) {
        use std::sync::atomic::Ordering;
        const MAX_PASTE_INFLIGHT: usize = 4;
        const MAX_PASTE_BYTES: usize = 4 * 1024 * 1024;
        const PASTE_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(2);

        let target = self.hosts.get(&id).and_then(|h| h.interaction.focused);
        let pd = self
            .seat
            .as_ref()
            .and_then(|active| {
                self.primary_devices
                    .iter()
                    .find(|(s, _)| s == active)
                    .map(|(_, pd)| pd)
            })
            .or_else(|| self.primary_devices.first().map(|(_, pd)| pd));
        let Some(pd) = pd else {
            return;
        };
        let Some(offer) = pd.data().selection_offer() else {
            return;
        };
        const TEXT_MIMES: &[&str] = &["text/plain;charset=utf-8", "UTF8_STRING", "text/plain"];
        let chosen = offer.with_mime_types(|mimes| {
            TEXT_MIMES
                .iter()
                .find(|want| mimes.iter().any(|m| m == **want))
                .map(|s| (*s).to_owned())
        });
        let Some(mime) = chosen else {
            return;
        };
        let prev = self.paste_inflight.fetch_add(1, Ordering::AcqRel);
        if prev >= MAX_PASTE_INFLIGHT {
            self.paste_inflight.fetch_sub(1, Ordering::AcqRel);
            return;
        }
        let Ok(pipe) = offer.receive(mime) else {
            self.paste_inflight.fetch_sub(1, Ordering::AcqRel);
            return;
        };
        let _ = self.conn.flush();
        self.paste_generation = self.paste_generation.wrapping_add(1);
        let generation = self.paste_generation;
        let tx = self.paste_tx.clone();
        let inflight = std::sync::Arc::clone(&self.paste_inflight);
        if let Err(err) = std::thread::Builder::new()
            .name("triton-primary-paste-read".into())
            .spawn(move || {
                struct Guard(std::sync::Arc<std::sync::atomic::AtomicUsize>);
                impl Drop for Guard {
                    fn drop(&mut self) {
                        self.0.fetch_sub(1, Ordering::AcqRel);
                    }
                }
                let _guard = Guard(inflight);
                match read_pipe_bounded(pipe, MAX_PASTE_BYTES, PASTE_TIMEOUT) {
                    Ok(buf) => match String::from_utf8(buf) {
                        Ok(text) if !text.is_empty() => {
                            let _ = tx.send(PasteDelivery {
                                surface: id,
                                target,
                                generation,
                                text,
                            });
                        }
                        Ok(_) => {}
                        Err(err) => {
                            tracing::warn!(%err, "primary selection payload was not valid UTF-8");
                        }
                    },
                    Err(err) => {
                        tracing::warn!(%err, "primary selection paste read aborted");
                    }
                }
            })
        {
            self.paste_inflight.fetch_sub(1, Ordering::AcqRel);
            tracing::warn!(%err, "failed to spawn primary paste reader thread");
        }
    }

    fn set_primary_selection(&mut self, text: String, qh: &QueueHandle<Self>) {
        let Some(mgr) = &self.primary_selection_manager else {
            return;
        };
        let pd = self
            .seat
            .as_ref()
            .and_then(|active_seat| {
                self.primary_devices
                    .iter()
                    .find(|(seat, _)| seat == active_seat)
                    .map(|(_, pd)| pd)
            })
            .or_else(|| self.primary_devices.first().map(|(_, pd)| pd));
        let Some(pd) = pd else {
            return;
        };
        let serial = self.last_input.as_ref().map(|(s, _)| *s).unwrap_or(0);
        let source = mgr.create_selection_source(
            qh,
            ["text/plain;charset=utf-8", "text/plain", "UTF8_STRING"],
        );
        source.set_selection(pd, serial);
        self.primary_source = Some((source, text));
    }

    pub(super) fn sync_idle_inhibit(&mut self, qh: &QueueHandle<Self>) {
        if !self.idle_inhibit_wanted {
            if let Some((_, inhibitor)) = self.idle_inhibitor.take() {
                inhibitor.destroy();
            }
            return;
        }
        if let Some((surface_id, _)) = &self.idle_inhibitor
            && self.hosts.contains_key(surface_id)
        {
            return;
        }
        if let Some((_, old)) = self.idle_inhibitor.take() {
            old.destroy();
        }
        let Some(mgr) = &self.idle_inhibit_manager else {
            return;
        };
        let Some((&surface_id, host)) = self.hosts.iter().next() else {
            return;
        };
        let inhibitor = mgr.create_inhibitor(host.wl_surface(), qh, GlobalData);
        self.idle_inhibitor = Some((surface_id, inhibitor));
    }

    fn flush_app_commands(
        &mut self,
        cmds: Vec<AppCommand<A::SurfaceId, A::Timer>>,
        qh: &QueueHandle<Self>,
        context: &'static str,
    ) {
        self.sync_app_images();
        if let Err(e) = self.sync_surfaces(qh) {
            tracing::error!(%e, context, "sync_surfaces failed");
        }
        self.apply_commands(cmds, qh);
    }

    /// Stage any app image inserts/updates/removals. A surface that draws
    /// a changed image damages just where it is drawn: image batches carry
    /// [`ImageStore::revision`], so `DrawList::diff_bounds` sees new pixels
    /// under the same id (live screencopy frames).
    fn sync_app_images(&mut self) {
        self.app.sync_images(&mut self.images);
        self.drain_removed_images();
    }

    /// Delete the textures of removed images now (make current, delete, no
    /// render or swap): a surface that does not repaint would otherwise
    /// hold them in VRAM until it does.
    fn drain_removed_images(&mut self) {
        if !self.images.has_pending_removals() {
            return;
        }
        let Some(gpu) = &mut self.gpu else {
            return;
        };
        let Some(surface) = self.hosts.values().map(|h| h.egl_surface).next() else {
            return;
        };
        match self.egl.make_current(Some(surface)) {
            Ok(()) => gpu.drain_removed_images(&mut self.images),
            Err(e) => {
                tracing::warn!(%e, "eglMakeCurrent failed; image textures freed later");
                self.stop_if_lost(e);
            }
        }
    }

    /// The system fonts are in: shape with them, and lay out and draw every
    /// surface again. A surface whose pixels come out the same skips EGL.
    fn install_font_system(&mut self, font_system: cosmic_text::FontSystem) {
        self.text.install_font_system(font_system);
        let qh = self.qh.clone();
        for host in self.hosts.values_mut() {
            host.layout.invalidate();
            redraw(host, &qh);
        }
    }

    /// Re-arm the single calloop timer for the scheduler's earliest deadline.
    /// Called after every timer mutation and after each dispatch so refreshed,
    /// cancelled, paused, and newly-expired timers always re-align the OS timer.
    fn rearm_timer(&mut self, qh: &QueueHandle<Self>) {
        if let Some(tok) = self.timer_token.take() {
            self.loop_handle.remove(tok);
        }
        let Some(deadline) = self.timers.next_deadline() else {
            return;
        };
        let delay = deadline.saturating_duration_since(Instant::now());
        let qh_clone = qh.clone();
        let source = Timer::from_duration(delay);
        match self
            .loop_handle
            .insert_source(source, move |_, (), rt: &mut Runtime<A>| {
                rt.timer_token = None;
                let now = Instant::now();
                let expired = rt.timers.poll_expired(now);
                let mut cmds = Vec::new();
                for tag in expired {
                    cmds.extend(rt.app.on_timer(tag, now));
                }
                rt.flush_app_commands(cmds, &qh_clone, "timer");
                if rt.timer_token.is_none() {
                    rt.rearm_timer(&qh_clone);
                }
                TimeoutAction::Drop
            }) {
            Ok(tok) => self.timer_token = Some(tok),
            Err(e) => tracing::error!(?e, "insert timer source failed"),
        }
    }

    /// Re-arm the single calloop timer for the earliest widget-requested
    /// one-shot redraw deadline across all live surfaces.
    pub(super) fn rearm_redraw_timer(&mut self, qh: &QueueHandle<Self>) {
        let earliest = self.hosts.values().filter_map(|h| h.redraw_deadline).min();
        if self.redraw_timer.as_ref().map(|(at, _)| *at) == earliest {
            return;
        }
        if let Some((_, tok)) = self.redraw_timer.take() {
            self.loop_handle.remove(tok);
        }
        let Some(deadline) = earliest else {
            return;
        };
        let delay = deadline.saturating_duration_since(Instant::now());
        let qh_clone = qh.clone();
        let source = Timer::from_duration(delay);
        match self
            .loop_handle
            .insert_source(source, move |_, (), rt: &mut Runtime<A>| {
                rt.redraw_timer = None;
                let now = Instant::now();
                let due_ids: Vec<A::SurfaceId> = rt
                    .hosts
                    .iter_mut()
                    .filter_map(|(&id, host)| {
                        if host.redraw_deadline.is_some_and(|at| at <= now) {
                            host.redraw_deadline = None;
                            host.needs_redraw = true;
                            Some(id)
                        } else {
                            None
                        }
                    })
                    .collect();
                for id in due_ids {
                    rt.present(id, &qh_clone);
                }
                rt.rearm_redraw_timer(&qh_clone);
                TimeoutAction::Drop
            }) {
            Ok(tok) => self.redraw_timer = Some((deadline, tok)),
            Err(e) => tracing::error!(?e, "insert redraw timer source failed"),
        }
    }

    fn dispatch_ui_event_deferred(
        &mut self,
        id: A::SurfaceId,
        event: &InputEvent,
        qh: &QueueHandle<Self>,
    ) -> bool {
        let now = Instant::now();
        let result = {
            let Some(host) = self.hosts.get_mut(&id) else {
                return false;
            };
            host.built.dispatch_event_with_state_at(
                event,
                &mut host.interaction,
                &mut host.widget_state,
                now,
            )
        };
        let mut dirty = result.dirty;
        let mut redraw_timer_changed = false;
        for action in result.actions {
            match action {
                EngineAction::CopyClipboard(text) => self.copy_to_clipboard(text, qh),
                EngineAction::RequestPaste => self.request_clipboard_paste(id),
                EngineAction::SetFocus(key) => {
                    if let Some(host) = self.hosts.get_mut(&id) {
                        host.interaction.focused = key;
                        dirty = true;
                    }
                }
                EngineAction::ScrollIntoView(key) => {
                    if let Some(host) = self.hosts.get_mut(&id) {
                        host.interaction.request_scroll_into_view(key);
                        dirty = true;
                    }
                }
                EngineAction::StartWindowMove => {
                    if let (Some(seat), Some((serial, _))) = (&self.seat, &self.last_input)
                        && let Some(host) = self.hosts.get(&id)
                        && let Role::Window(window) = &host.role
                    {
                        window.move_(seat, *serial);
                    }
                }
                EngineAction::StartWindowResize(edge) => {
                    if let (Some(seat), Some((serial, _))) = (&self.seat, &self.last_input)
                        && let Some(host) = self.hosts.get(&id)
                        && let Role::Window(window) = &host.role
                    {
                        use smithay_client_toolkit::reexports::protocols::xdg::shell::client::xdg_toplevel::ResizeEdge as XdgEdge;
                        let xdg_edge = match edge {
                            crate::ui::ResizeEdge::Top => XdgEdge::Top,
                            crate::ui::ResizeEdge::Bottom => XdgEdge::Bottom,
                            crate::ui::ResizeEdge::Left => XdgEdge::Left,
                            crate::ui::ResizeEdge::Right => XdgEdge::Right,
                            crate::ui::ResizeEdge::TopLeft => XdgEdge::TopLeft,
                            crate::ui::ResizeEdge::TopRight => XdgEdge::TopRight,
                            crate::ui::ResizeEdge::BottomLeft => XdgEdge::BottomLeft,
                            crate::ui::ResizeEdge::BottomRight => XdgEdge::BottomRight,
                        };
                        window.xdg_toplevel().resize(seat, *serial, xdg_edge);
                    }
                }
                EngineAction::ToggleMaximized => {
                    if let Some(host) = self.hosts.get_mut(&id)
                        && let Role::Window(window) = &host.role
                    {
                        let next = !host.pending_maximized.unwrap_or(host.window_maximized);
                        host.pending_maximized = Some(next);
                        if next {
                            window.set_maximized();
                        } else {
                            window.unset_maximized();
                        }
                    }
                }
                EngineAction::ToggleFullscreen => {
                    if let Some(host) = self.hosts.get_mut(&id)
                        && let Role::Window(window) = &host.role
                    {
                        let next = !host.pending_fullscreen.unwrap_or(host.window_fullscreen);
                        host.pending_fullscreen = Some(next);
                        if next {
                            window.set_fullscreen(None);
                        } else {
                            window.unset_fullscreen();
                        }
                    }
                }
                EngineAction::MinimizeWindow => {
                    if let Some(host) = self.hosts.get(&id)
                        && let Role::Window(window) = &host.role
                    {
                        window.set_minimized();
                    }
                }
                EngineAction::CloseWindow => {
                    let cmds = self.app.on_close_requested(id, now);
                    self.flush_app_commands(cmds, qh, "close_action");
                    dirty = true;
                }
                EngineAction::ScheduleRedraw(delay) => {
                    if let Some(host) = self.hosts.get_mut(&id) {
                        let at = now + delay;
                        host.redraw_deadline = Some(match host.redraw_deadline {
                            Some(prev) => prev.min(at),
                            None => at,
                        });
                        redraw_timer_changed = true;
                    }
                }
            }
        }
        if redraw_timer_changed {
            self.rearm_redraw_timer(qh);
        }
        let msgs = result.messages;

        // Most events (pointer motion above all) send the app nothing; only
        // an update can have staged images, surfaces or commands.
        if !msgs.is_empty() {
            let mut all_cmds = Vec::new();
            for msg in msgs {
                all_cmds.extend(self.app.update(id, msg, now));
            }
            self.flush_app_commands(all_cmds, qh, "input");
        }

        if let Some(host) = self.hosts.get_mut(&id)
            && (dirty || host.animator.is_animating() || self.app.is_animating(id, now))
        {
            host.needs_redraw = true;
            return true;
        }
        false
    }

    fn dispatch_ui_event(&mut self, id: A::SurfaceId, event: &InputEvent, qh: &QueueHandle<Self>) {
        if self.dispatch_ui_event_deferred(id, event, qh) {
            self.schedule_present(id, qh);
        }
    }
}

/// Scan the system fonts on a `triton-fonts` thread and install them into
/// the runtime's [`TextEngine`] when done, so startup waits only on the
/// embedded fonts. Without a thread, scan here.
fn spawn_font_scan<A: ShellApp>(
    loop_handle: &LoopHandle<'static, Runtime<A>>,
    text: &mut TextEngine,
) {
    let (tx, rx) = calloop_channel::channel();
    let inserted = loop_handle.insert_source(rx, |event, (), rt: &mut Runtime<A>| {
        if let calloop_channel::Event::Msg(font_system) = event {
            rt.install_font_system(font_system);
        }
    });
    if let Err(e) = inserted {
        tracing::warn!(%e, "font channel unavailable; scanning system fonts now");
        text.install_font_system(TextEngine::build_full_font_system());
        return;
    }
    let spawned = std::thread::Builder::new()
        .name("triton-fonts".into())
        .spawn(move || {
            let start = Instant::now();
            let font_system = TextEngine::build_full_font_system();
            tracing::debug!(
                faces = font_system.db().len(),
                ms = start.elapsed().as_millis(),
                "system fonts scanned"
            );
            // The loop is gone when the shell quit before the scan ended.
            let _ = tx.send(font_system);
        });
    if let Err(e) = spawned {
        tracing::warn!(%e, "font thread failed to start; scanning system fonts now");
        text.install_font_system(TextEngine::build_full_font_system());
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    #[test]
    fn event_channel_wakes_calloop_event_loop_from_background_thread() {
        let (tx, rx) = event_channel::<&'static str>();
        let mut event_loop: EventLoop<'_, Vec<&'static str>> =
            EventLoop::try_new().expect("create calloop EventLoop");
        let signal = event_loop.get_signal();

        event_loop
            .handle()
            .insert_source(rx.rx, move |event, (), received: &mut Vec<&'static str>| {
                if let calloop_channel::Event::Msg(msg) = event {
                    received.push(msg);
                    if received.len() == 2 {
                        signal.stop();
                    }
                }
            })
            .expect("insert EventReceiver into calloop");

        let sender_thread = std::thread::Builder::new()
            .name("test-calloop-wakeup".into())
            .spawn(move || {
                tx.send("niri-workspace").unwrap();
                tx.send("triton-msg").unwrap();
            })
            .expect("spawn sender thread");

        let mut received = Vec::new();
        event_loop
            .run(Some(Duration::from_secs(2)), &mut received, |_| {})
            .expect("calloop event loop runs");
        sender_thread.join().expect("sender thread joins");

        assert_eq!(received, vec!["niri-workspace", "triton-msg"]);
    }
}
