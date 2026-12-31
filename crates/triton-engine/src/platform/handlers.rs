//! The Wayland protocol handlers: SCTK's traits and the `Dispatch2` impls for
//! the globals SCTK does not cover. Each turns an event into runtime state.

use std::io::Write as _;
use std::time::Instant;

use smithay_client_toolkit::activation::{ActivationHandler, RequestData};
use smithay_client_toolkit::background_effect::{BackgroundEffectHandler, BackgroundEffectState};
use smithay_client_toolkit::compositor::CompositorHandler;
use smithay_client_toolkit::data_device_manager::WritePipe;
use smithay_client_toolkit::data_device_manager::data_device::DataDeviceHandler;
use smithay_client_toolkit::data_device_manager::data_offer::{DataOfferHandler, DragOffer};
use smithay_client_toolkit::data_device_manager::data_source::DataSourceHandler;
use smithay_client_toolkit::dispatch2::Dispatch2;
use smithay_client_toolkit::globals::GlobalData;
use smithay_client_toolkit::output::{OutputHandler, OutputState};
use smithay_client_toolkit::primary_selection::device::PrimarySelectionDeviceHandler;
use smithay_client_toolkit::primary_selection::selection::PrimarySelectionSourceHandler;
use smithay_client_toolkit::reexports::client::protocol::{
    wl_data_device, wl_data_device_manager::DndAction, wl_data_source, wl_keyboard, wl_output,
    wl_pointer, wl_seat, wl_surface, wl_touch,
};
use smithay_client_toolkit::reexports::client::{Connection, Proxy as _, QueueHandle};
use smithay_client_toolkit::reexports::protocols::ext::background_effect::v1::client::ext_background_effect_manager_v1;
use smithay_client_toolkit::reexports::protocols::wp::fractional_scale::v1::client::{
    wp_fractional_scale_manager_v1, wp_fractional_scale_v1,
};
use smithay_client_toolkit::reexports::protocols::wp::idle_inhibit::zv1::client::{
    zwp_idle_inhibit_manager_v1::{self, ZwpIdleInhibitManagerV1},
    zwp_idle_inhibitor_v1::{self, ZwpIdleInhibitorV1},
};
use smithay_client_toolkit::reexports::protocols::wp::keyboard_shortcuts_inhibit::zv1::client::{
    zwp_keyboard_shortcuts_inhibit_manager_v1::{self, ZwpKeyboardShortcutsInhibitManagerV1},
    zwp_keyboard_shortcuts_inhibitor_v1::{self, ZwpKeyboardShortcutsInhibitorV1},
};
use smithay_client_toolkit::reexports::protocols::wp::pointer_constraints::zv1::client::{
    zwp_locked_pointer_v1::{self, ZwpLockedPointerV1},
    zwp_pointer_constraints_v1::{self, ZwpPointerConstraintsV1},
};
use smithay_client_toolkit::reexports::protocols::wp::primary_selection::zv1::client::{
    zwp_primary_selection_device_v1::ZwpPrimarySelectionDeviceV1,
    zwp_primary_selection_source_v1::ZwpPrimarySelectionSourceV1,
};
use smithay_client_toolkit::reexports::protocols::wp::relative_pointer::zv1::client::{
    zwp_relative_pointer_manager_v1::{self, ZwpRelativePointerManagerV1},
    zwp_relative_pointer_v1::{self, ZwpRelativePointerV1},
};
use smithay_client_toolkit::reexports::protocols::wp::text_input::zv3::client::{
    zwp_text_input_manager_v3::{self, ZwpTextInputManagerV3},
    zwp_text_input_v3::{self, ZwpTextInputV3},
};
use smithay_client_toolkit::reexports::protocols::wp::viewporter::client::{
    wp_viewport, wp_viewporter,
};
use smithay_client_toolkit::reexports::protocols::xdg::foreign::zv2::client::{
    zxdg_exported_v2::{self, ZxdgExportedV2},
    zxdg_exporter_v2::{self, ZxdgExporterV2},
};
use smithay_client_toolkit::reexports::protocols::xdg::toplevel_icon::v1::client::{
    xdg_toplevel_icon_manager_v1::{self, XdgToplevelIconManagerV1},
    xdg_toplevel_icon_v1::{self, XdgToplevelIconV1},
};
use smithay_client_toolkit::registry::{ProvidesRegistryState, RegistryState};
use smithay_client_toolkit::seat::keyboard::{
    KeyEvent, KeyboardHandler, Keymap, Keysym, Modifiers as XkbModifiers, RawModifiers,
};
use smithay_client_toolkit::seat::pointer::{
    AxisScroll, PointerEvent, PointerEventKind, PointerHandler,
};
use smithay_client_toolkit::seat::touch::TouchHandler;
use smithay_client_toolkit::seat::{Capability, SeatHandler, SeatState};
use smithay_client_toolkit::shell::WaylandSurface;
use smithay_client_toolkit::shell::wlr_layer::{
    LayerShellHandler, LayerSurface, LayerSurfaceConfigure,
};
use smithay_client_toolkit::shell::xdg::popup::{Popup, PopupConfigure, PopupHandler};
use smithay_client_toolkit::shell::xdg::window::{Window, WindowConfigure, WindowHandler};
use smithay_client_toolkit::{delegate_registry, registry_handlers};
use xkbcommon::xkb;

use crate::ui::{Chord, InputEvent, RawInputEvent};

use super::dnd::{self, URI_LIST_MIME};
use super::keys::map_keysym;
use super::{
    FileDropEvent, Role, Runtime, ShellApp, SurfaceKind, SurfaceTag, TouchPoint, queue_frame,
    read_pipe_bounded, redraw, to_modifiers,
};

// ── SCTK Handler Implementations ─────────────────────────────────────────────

impl<A: ShellApp> CompositorHandler for Runtime<A> {
    fn scale_factor_changed(
        &mut self,
        _conn: &Connection,
        qh: &QueueHandle<Self>,
        surface: &wl_surface::WlSurface,
        new_factor: i32,
    ) {
        // Fallback when wp_fractional_scale_v1 is absent.
        if self.fs_manager.is_none()
            && let Some(id) = self.surface_id_for_wl(surface)
            && self.rescale_host(id, u32::try_from(new_factor.max(1)).unwrap_or(1) * 120)
            && let Some(host) = self.hosts.get_mut(&id)
        {
            queue_frame(host, qh);
        }
    }

    fn transform_changed(
        &mut self,
        _conn: &Connection,
        _qh: &QueueHandle<Self>,
        _surface: &wl_surface::WlSurface,
        _new_transform: wl_output::Transform,
    ) {
    }

    fn frame(
        &mut self,
        _conn: &Connection,
        qh: &QueueHandle<Self>,
        surface: &wl_surface::WlSurface,
        _time: u32,
    ) {
        let Some(id) = self.surface_id_for_wl(surface) else {
            return;
        };
        let now = Instant::now();
        let should_present = {
            let Some(host) = self.hosts.get_mut(&id) else {
                return;
            };
            host.frame_pending = false;
            let should_present = host.needs_redraw
                || host.animator.is_animating()
                || host.interaction.is_scroll_animating()
                || self.app.is_animating(id, now);
            if should_present {
                if let Some(last) = host.last_frame {
                    host.intervals
                        .push(now.saturating_duration_since(last).as_secs_f64() * 1000.0);
                }
                host.last_frame = Some(now);
            } else {
                host.last_frame = None;
            }
            should_present
        };
        if should_present {
            self.present(id, qh);
        }
    }

    fn surface_enter(
        &mut self,
        _conn: &Connection,
        _qh: &QueueHandle<Self>,
        _surface: &wl_surface::WlSurface,
        _output: &wl_output::WlOutput,
    ) {
    }

    fn surface_leave(
        &mut self,
        _conn: &Connection,
        _qh: &QueueHandle<Self>,
        _surface: &wl_surface::WlSurface,
        _output: &wl_output::WlOutput,
    ) {
    }
}

impl<A: ShellApp> OutputHandler for Runtime<A> {
    fn output_state(&mut self) -> &mut OutputState {
        &mut self.output_state
    }
    fn new_output(&mut self, _: &Connection, qh: &QueueHandle<Self>, _: wl_output::WlOutput) {
        if self.started {
            self.notify_outputs(qh, false, None);
        }
    }
    fn update_output(&mut self, _: &Connection, qh: &QueueHandle<Self>, _: wl_output::WlOutput) {
        if self.started {
            self.notify_outputs(qh, false, None);
        }
    }
    fn output_destroyed(
        &mut self,
        _: &Connection,
        qh: &QueueHandle<Self>,
        output: wl_output::WlOutput,
    ) {
        if self.started {
            // SCTK still lists the output while it reports it destroyed.
            self.notify_outputs(qh, false, Some(&output));
        }
        // A lock surface gets no `closed`: one still on the output (not named
        // after it, or lingering) goes with it, so another output can have it.
        let locks: Vec<A::SurfaceId> = self
            .hosts
            .iter()
            .filter(|(_, h)| matches!(&h.role, Role::Lock(_, on) if *on == output))
            .map(|(id, _)| *id)
            .collect();
        if !locks.is_empty() {
            for id in locks {
                self.remove_surface(id, qh);
            }
            if let Err(e) = self.sync_surfaces(qh) {
                tracing::error!(%e, "sync_surfaces failed");
            }
        }
    }
}

impl<A: ShellApp> LayerShellHandler for Runtime<A> {
    fn closed(&mut self, _conn: &Connection, qh: &QueueHandle<Self>, layer: &LayerSurface) {
        if let Some(id) = self.surface_id_for_wl(layer.wl_surface()) {
            self.remove_surface(id, qh);
        }
    }

    fn configure(
        &mut self,
        _conn: &Connection,
        qh: &QueueHandle<Self>,
        layer: &LayerSurface,
        configure: LayerSurfaceConfigure,
        _serial: u32,
    ) {
        let Some(id) = self.surface_id_for_wl(layer.wl_surface()) else {
            return;
        };
        let (cw, ch) = configure.new_size;
        let cur = self.hosts.get(&id).map_or((1, 1), |h| h.logical);
        let w = if cw == 0 { cur.0 } else { cw };
        let h = if ch == 0 { cur.1 } else { ch };
        self.resize_host(id, w, h);
        self.present(id, qh);
    }
}

impl<A: ShellApp> SeatHandler for Runtime<A> {
    fn seat_state(&mut self) -> &mut SeatState {
        &mut self.seat_state
    }
    fn new_seat(&mut self, _: &Connection, qh: &QueueHandle<Self>, seat: wl_seat::WlSeat) {
        if self.seat.is_none() {
            self.seat = Some(seat.clone());
        }
        if let Some(mgr) = &self.data_device_manager
            && !self.data_devices.iter().any(|(s, _)| s == &seat)
        {
            let dd = mgr.get_data_device(qh, &seat);
            self.data_devices.push((seat.clone(), dd));
        }
        if let Some(mgr) = &self.primary_selection_manager
            && !self.primary_devices.iter().any(|(s, _)| s == &seat)
        {
            let pd = mgr.get_selection_device(qh, &seat);
            self.primary_devices.push((seat, pd));
        }
    }

    fn new_capability(
        &mut self,
        _conn: &Connection,
        qh: &QueueHandle<Self>,
        seat: wl_seat::WlSeat,
        capability: Capability,
    ) {
        if let Some(mgr) = &self.data_device_manager
            && !self.data_devices.iter().any(|(s, _)| s == &seat)
        {
            let dd = mgr.get_data_device(qh, &seat);
            self.data_devices.push((seat.clone(), dd));
        }
        if let Some(mgr) = &self.primary_selection_manager
            && !self.primary_devices.iter().any(|(s, _)| s == &seat)
        {
            let pd = mgr.get_selection_device(qh, &seat);
            self.primary_devices.push((seat.clone(), pd));
        }
        match capability {
            Capability::Keyboard if self.keyboard.is_none() => {
                self.seat = Some(seat.clone());
                if let Some(manager) = &self.text_input_manager {
                    self.text_input = Some(manager.get_text_input(&seat, qh, GlobalData));
                }
                if let Ok(kb) = self.seat_state.get_keyboard_with_repeat(
                    qh,
                    &seat,
                    None,
                    self.loop_handle.clone(),
                    Box::new(|rt: &mut Self, _kbd, event| {
                        let qh = rt.qh.clone();
                        rt.handle_key_event(event, true, &qh);
                    }),
                ) {
                    self.keyboard = Some(kb);
                }
            }
            Capability::Pointer if self.pointer.is_none() => {
                if self.seat.is_none() {
                    self.seat = Some(seat.clone());
                }
                if let Ok(ptr) = self.seat_state.get_pointer(qh, &seat) {
                    if let Some(mgr) = &self.cursor_shape_manager {
                        self.cursor_shape_device = Some(mgr.get_pointer(&ptr, qh, GlobalData));
                    }
                    self.pointer = Some(ptr);
                }
            }
            Capability::Touch if self.touch.is_none() => {
                if self.seat.is_none() {
                    self.seat = Some(seat.clone());
                }
                if let Ok(touch) = self.seat_state.get_touch(qh, &seat) {
                    self.touch = Some(touch);
                }
            }
            _ => {}
        }
    }

    fn remove_capability(
        &mut self,
        _conn: &Connection,
        qh: &QueueHandle<Self>,
        _seat: wl_seat::WlSeat,
        capability: Capability,
    ) {
        // A proxy sends nothing when dropped: release the devices (version
        // 3 and up), and forget what the keyboard was doing.
        match capability {
            Capability::Keyboard => {
                if let Some((_, Some(inhibitor))) = self.recording.take() {
                    inhibitor.destroy();
                }
                if let Some(grab) = self.input_grab.take() {
                    let surface_id = grab.surface;
                    grab.destroy();
                    let cmds = self.app.on_raw_input(
                        surface_id,
                        RawInputEvent::InputGrabLost,
                        Instant::now(),
                    );
                    self.flush_app_commands(cmds, qh, "input grab lost (keyboard removed)");
                }
                if let Some(keyboard) = self.keyboard.take()
                    && keyboard.version() >= 3
                {
                    keyboard.release();
                }
                if let Some(input) = self.text_input.take() {
                    input.destroy();
                }
                self.ime_commit = None;
                self.ime_preedit = None;
                self.ime_delete_surrounding = None;
                self.ime_entered = false;
                self.ime_caret = None;
                self.ime_sensitive = false;
                self.keyboard_surface = None;
                self.report_modifiers_on_enter = false;
                self.modifiers = XkbModifiers::default();
            }
            Capability::Pointer => {
                if let Some(grab) = &mut self.input_grab {
                    let was_locked = grab.pointer_locked || grab.locked_pointer.is_some();
                    grab.pointer_locked = false;
                    if let Some(rel) = grab.relative_pointer.take() {
                        rel.destroy();
                    }
                    if let Some(lock) = grab.locked_pointer.take() {
                        lock.destroy();
                    }
                    if was_locked {
                        let surface_id = grab.surface;
                        let cmds = self.app.on_raw_input(
                            surface_id,
                            RawInputEvent::PointerLockChanged { locked: false },
                            Instant::now(),
                        );
                        self.flush_app_commands(cmds, qh, "pointer lock lost (pointer removed)");
                    }
                }
                if let Some(dev) = self.cursor_shape_device.take() {
                    dev.destroy();
                }
                self.pointer_enter_serial = None;
                if let Some(pointer) = self.pointer.take()
                    && pointer.version() >= 3
                {
                    pointer.release();
                }
            }
            Capability::Touch => {
                self.touch_points.clear();
                if let Some(touch) = self.touch.take()
                    && touch.version() >= 3
                {
                    touch.release();
                }
            }
            _ => {}
        }
    }

    fn remove_seat(&mut self, _: &Connection, qh: &QueueHandle<Self>, seat: wl_seat::WlSeat) {
        if let Some(pos) = self.primary_devices.iter().position(|(s, _)| s == &seat) {
            self.primary_devices.swap_remove(pos);
        }
        if let Some(pos) = self.data_devices.iter().position(|(s, _)| s == &seat) {
            let (_, dd) = self.data_devices.swap_remove(pos);
            let dd_id = dd.inner().id();
            if self
                .dnd_active
                .as_ref()
                .is_some_and(|(active_dd, _, _)| *active_dd == dd_id)
                && let Some((_, id, _)) = self.dnd_active.take()
            {
                let cmds = self
                    .app
                    .on_file_drop(id, FileDropEvent::Left, Instant::now());
                self.flush_app_commands(cmds, qh, "file drag seat removed");
            }
            if dd.inner().version() >= 2 {
                dd.inner().release();
            }
        }
        if self.seat.as_ref() == Some(&seat) {
            if let Some((_, Some(inhibitor))) = self.recording.take() {
                inhibitor.destroy();
            }
            self.seat = None;
        }
    }
}

impl<A: ShellApp> KeyboardHandler for Runtime<A> {
    fn enter(
        &mut self,
        _: &Connection,
        qh: &QueueHandle<Self>,
        _: &wl_keyboard::WlKeyboard,
        surface: &wl_surface::WlSurface,
        _: u32,
        _: &[u32],
        _: &[Keysym],
    ) {
        // The modifiers held now arrive in the `modifiers` event the protocol
        // sends right after `enter`; until then `self.modifiers` is stale.
        self.keyboard_surface = self.surface_id_for_wl(surface);
        self.report_modifiers_on_enter = self.keyboard_surface.is_some();
        if let Some(id) = self.keyboard_surface
            && let Some(host) = self.hosts.get_mut(&id)
            && !host.window_focused
        {
            host.window_focused = true;
            host.needs_redraw = true;
            queue_frame(host, qh);
        }
        self.sync_text_input();
    }

    fn leave(
        &mut self,
        _: &Connection,
        qh: &QueueHandle<Self>,
        _: &wl_keyboard::WlKeyboard,
        surface: &wl_surface::WlSurface,
        _: u32,
    ) {
        let left_id = self.surface_id_for_wl(surface);
        if let Some(id) = left_id
            && self.input_grab.as_ref().is_some_and(|g| g.surface == id)
            && let Some(grab) = self.input_grab.take()
        {
            grab.destroy();
            let cmds = self
                .app
                .on_raw_input(id, RawInputEvent::InputGrabLost, Instant::now());
            self.flush_app_commands(cmds, qh, "input grab lost (keyboard leave)");
        }
        if self.keyboard_surface == left_id {
            self.keyboard_surface = None;
            self.report_modifiers_on_enter = false;
            self.sync_text_input();
        }
        if let Some(id) = left_id
            && let Some(host) = self.hosts.get_mut(&id)
            && host.window_focused
            && !matches!(host.role, Role::Window(_))
        {
            host.window_focused = false;
            host.needs_redraw = true;
            queue_frame(host, qh);
        }
    }

    fn press_key(
        &mut self,
        _: &Connection,
        qh: &QueueHandle<Self>,
        _: &wl_keyboard::WlKeyboard,
        serial: u32,
        event: KeyEvent,
    ) {
        let focused = self.keyboard_surface.and_then(|id| self.hosts.get(&id));
        if let Some(surface) = focused.map(|host| host.wl_surface().clone()) {
            self.last_input = Some((serial, surface));
        }
        self.handle_key_event(event, false, qh);
    }

    fn repeat_key(
        &mut self,
        _: &Connection,
        qh: &QueueHandle<Self>,
        _: &wl_keyboard::WlKeyboard,
        _: u32,
        event: KeyEvent,
    ) {
        self.handle_key_event(event, true, qh);
    }

    fn release_key(
        &mut self,
        _: &Connection,
        qh: &QueueHandle<Self>,
        _: &wl_keyboard::WlKeyboard,
        _: u32,
        event: KeyEvent,
    ) {
        let Some(id) = self.keyboard_surface else {
            return;
        };
        let raw_cmds = self.app.on_raw_input(
            id,
            RawInputEvent::KeyRelease {
                raw_code: event.raw_code,
            },
            Instant::now(),
        );
        self.flush_app_commands(raw_cmds, qh, "raw key release");
        if self.input_grab.as_ref().is_some_and(|g| g.surface == id) {
            return;
        }
        let ev = InputEvent::KeyUp {
            key: map_keysym(event.keysym, event.utf8.as_deref()),
            modifiers: to_modifiers(self.modifiers),
        };
        self.dispatch_ui_event(id, &ev, qh);
    }

    fn update_keymap(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &wl_keyboard::WlKeyboard,
        keymap: Keymap<'_>,
    ) {
        let context = xkb::Context::new(xkb::CONTEXT_NO_FLAGS);
        self.keymap = xkb::Keymap::new_from_string(
            &context,
            keymap.as_string(),
            xkb::KEYMAP_FORMAT_TEXT_V1,
            xkb::KEYMAP_COMPILE_NO_FLAGS,
        );
    }

    fn update_modifiers(
        &mut self,
        _: &Connection,
        qh: &QueueHandle<Self>,
        _: &wl_keyboard::WlKeyboard,
        _: u32,
        modifiers: XkbModifiers,
        _: RawModifiers,
        layout: u32,
    ) {
        self.layout = layout;
        let caps_changed = modifiers.caps_lock != self.modifiers.caps_lock;
        let changed = to_modifiers(modifiers) != to_modifiers(self.modifiers);
        self.modifiers = modifiers;
        let mods = to_modifiers(modifiers);
        for host in self.hosts.values_mut() {
            host.interaction.modifiers = mods;
            if caps_changed {
                host.interaction.caps_lock = modifiers.caps_lock;
                redraw(host, qh);
            }
        }
        let entered = std::mem::take(&mut self.report_modifiers_on_enter);
        if (changed || entered)
            && let Some(id) = self.keyboard_surface
        {
            let cmds = self.app.on_modifiers(id, mods, Instant::now());
            self.flush_app_commands(cmds, qh, "modifiers");
        }
    }
}

impl<A: ShellApp> Runtime<A> {
    fn handle_key_event(&mut self, event: KeyEvent, repeat: bool, qh: &QueueHandle<Self>) {
        let Some(id) = self.keyboard_surface else {
            return;
        };
        if self.recording.as_ref().is_some_and(|(r, _)| *r == id) {
            if !event.keysym.is_modifier_key() {
                let chord = Chord {
                    key: self.base_key_name(&event),
                    modifiers: to_modifiers(self.modifiers),
                };
                let cmds = self.app.on_chord(id, &chord, Instant::now());
                self.flush_app_commands(cmds, qh, "chord");
            }
            return;
        }
        let raw_cmds = self.app.on_raw_input(
            id,
            RawInputEvent::KeyPress {
                raw_code: event.raw_code,
                repeat,
            },
            Instant::now(),
        );
        self.flush_app_commands(raw_cmds, qh, "raw key press");
        if self.input_grab.as_ref().is_some_and(|g| g.surface == id) {
            return;
        }
        let key = map_keysym(event.keysym, event.utf8.as_deref());
        let ev = InputEvent::KeyDown {
            key,
            utf8: event.utf8,
            modifiers: to_modifiers(self.modifiers),
        };
        self.dispatch_ui_event(id, &ev, qh);
    }
}

impl<A: ShellApp> PointerHandler for Runtime<A> {
    fn pointer_frame(
        &mut self,
        _conn: &Connection,
        qh: &QueueHandle<Self>,
        _pointer: &wl_pointer::WlPointer,
        events: &[PointerEvent],
    ) {
        // Coalesce all pointer events (motion + high-rate scroll axes) in this
        // Wayland frame before presenting once per dirty surface.
        let mut dirty_surfaces: Vec<A::SurfaceId> = Vec::new();
        for event in events {
            let Some(id) = self.surface_id_for_wl(&event.surface) else {
                continue;
            };
            let (x, y) = (event.position.0 as f32, event.position.1 as f32);
            let dirty = match event.kind {
                PointerEventKind::Enter { serial } => {
                    self.pointer_enter_serial = Some((id, serial));
                    self.last_cursor_shape = None;
                    let cmds = self.app.on_pointer_enter(id, (x, y), Instant::now());
                    self.flush_app_commands(cmds, qh, "pointer enter");
                    let dirty =
                        self.dispatch_ui_event_deferred(id, &InputEvent::PointerMove { x, y }, qh);
                    self.sync_cursor_visibility();
                    dirty
                }
                PointerEventKind::Motion { .. } => {
                    if self.input_grab.as_ref().is_some_and(|g| g.surface == id) {
                        let cmds = self.app.on_raw_input(
                            id,
                            RawInputEvent::PointerMotion { x, y },
                            Instant::now(),
                        );
                        self.flush_app_commands(cmds, qh, "raw pointer motion");
                    }
                    let dirty =
                        self.dispatch_ui_event_deferred(id, &InputEvent::PointerMove { x, y }, qh);
                    self.sync_cursor_visibility();
                    dirty
                }
                PointerEventKind::Leave { .. } => {
                    if self.pointer_enter_serial.is_some_and(|(s, _)| s == id) {
                        self.pointer_enter_serial = None;
                        self.last_cursor_shape = None;
                    }
                    let ui_dirty =
                        self.dispatch_ui_event_deferred(id, &InputEvent::PointerLeave, qh);
                    let cmds = self.app.on_pointer_leave(id, Instant::now());
                    self.flush_app_commands(cmds, qh, "pointer leave");
                    ui_dirty
                }
                PointerEventKind::Press { button, serial, .. } => {
                    self.last_input = Some((serial, event.surface.clone()));
                    let locked_here = self
                        .input_grab
                        .as_ref()
                        .is_some_and(|g| g.surface == id && g.pointer_locked);
                    if self.input_grab.as_ref().is_some_and(|g| g.surface == id) {
                        let cmds = self.app.on_raw_input(
                            id,
                            RawInputEvent::PointerButton {
                                x,
                                y,
                                button,
                                pressed: true,
                            },
                            Instant::now(),
                        );
                        self.flush_app_commands(cmds, qh, "raw pointer press");
                    }
                    if locked_here {
                        false
                    } else {
                        let dirty = self.dispatch_ui_event_deferred(
                            id,
                            &InputEvent::PointerDown { x, y, button },
                            qh,
                        );
                        // Middle-click (Linux `BTN_MIDDLE` = 0x112) pastes from
                        // Wayland primary selection when a text field is focused.
                        if button == 0x112
                            && self.hosts.get(&id).is_some_and(|h| h.built.caret.is_some())
                        {
                            self.request_primary_paste(id);
                        }
                        dirty
                    }
                }
                PointerEventKind::Release { button, .. } => {
                    let locked_here = self
                        .input_grab
                        .as_ref()
                        .is_some_and(|g| g.surface == id && g.pointer_locked);
                    if self.input_grab.as_ref().is_some_and(|g| g.surface == id) {
                        let cmds = self.app.on_raw_input(
                            id,
                            RawInputEvent::PointerButton {
                                x,
                                y,
                                button,
                                pressed: false,
                            },
                            Instant::now(),
                        );
                        self.flush_app_commands(cmds, qh, "raw pointer release");
                    }
                    if locked_here {
                        false
                    } else {
                        self.dispatch_ui_event_deferred(
                            id,
                            &InputEvent::PointerUp { x, y, button },
                            qh,
                        )
                    }
                }
                PointerEventKind::Axis {
                    vertical,
                    horizontal,
                    source,
                    ..
                } => {
                    let v120 = if vertical.value120 != 0 {
                        vertical.value120
                    } else if vertical.discrete != 0 {
                        vertical.discrete.saturating_mul(120)
                    } else {
                        (vertical.absolute * (120.0 / 15.0)).round() as i32
                    };
                    let h120 = if horizontal.value120 != 0 {
                        horizontal.value120
                    } else if horizontal.discrete != 0 {
                        horizontal.discrete.saturating_mul(120)
                    } else {
                        (horizontal.absolute * (120.0 / 15.0)).round() as i32
                    };
                    let grabbed_here = self.input_grab.as_ref().is_some_and(|g| g.surface == id);
                    if v120 != 0 || h120 != 0 {
                        let cmds = self.app.on_raw_input(
                            id,
                            RawInputEvent::AxisValue120 {
                                x,
                                y,
                                horizontal_120: h120,
                                vertical_120: v120,
                            },
                            Instant::now(),
                        );
                        self.flush_app_commands(cmds, qh, "axis_value120");
                    }
                    if grabbed_here {
                        false
                    } else {
                        let dy = scroll_delta_px(vertical);
                        let dx = scroll_delta_px(horizontal);
                        let is_touchpad = matches!(
                            source,
                            Some(
                                wl_pointer::AxisSource::Finger | wl_pointer::AxisSource::Continuous
                            )
                        );
                        let mut dirty = false;
                        if is_touchpad {
                            if dy.abs() > 0.01 || dx.abs() > 0.01 {
                                dirty |= self.dispatch_ui_event_deferred(
                                    id,
                                    &InputEvent::TouchpadScroll {
                                        x,
                                        y,
                                        delta_x: dx,
                                        delta_y: dy,
                                    },
                                    qh,
                                );
                            }
                            if vertical.stop || horizontal.stop {
                                dirty |= self.dispatch_ui_event_deferred(
                                    id,
                                    &InputEvent::ScrollStop {
                                        x,
                                        y,
                                        horizontal: horizontal.stop,
                                        vertical: vertical.stop,
                                    },
                                    qh,
                                );
                            }
                        } else {
                            if dy.abs() > 0.01 {
                                dirty |= self.dispatch_ui_event_deferred(
                                    id,
                                    &InputEvent::Scroll { x, y, delta_y: dy },
                                    qh,
                                );
                            }
                            if dx.abs() > 0.01 {
                                dirty |= self.dispatch_ui_event_deferred(
                                    id,
                                    &InputEvent::ScrollX { x, y, delta_x: dx },
                                    qh,
                                );
                            }
                            if vertical.stop || horizontal.stop {
                                dirty |= self.dispatch_ui_event_deferred(
                                    id,
                                    &InputEvent::ScrollStop {
                                        x,
                                        y,
                                        horizontal: horizontal.stop,
                                        vertical: vertical.stop,
                                    },
                                    qh,
                                );
                            }
                        }
                        dirty
                    }
                }
            };
            if dirty && !dirty_surfaces.contains(&id) {
                dirty_surfaces.push(id);
            }
        }
        for id in dirty_surfaces {
            self.schedule_present(id, qh);
        }
    }
}

fn scroll_delta_px(axis: AxisScroll) -> f32 {
    if axis.absolute.abs() > 0.001 {
        axis.absolute as f32
    } else if axis.value120 != 0 {
        axis.value120 as f32 * (36.0 / 120.0)
    } else if axis.discrete != 0 {
        axis.discrete as f32 * 36.0
    } else {
        0.0
    }
}

impl<A: ShellApp> PopupHandler for Runtime<A> {
    fn configure(
        &mut self,
        _conn: &Connection,
        qh: &QueueHandle<Self>,
        popup: &Popup,
        config: PopupConfigure,
    ) {
        let Some(id) = self.surface_id_for_wl(popup.wl_surface()) else {
            return;
        };
        let cur = self.hosts.get(&id).map_or((1, 1), |h| h.logical);
        let w = u32::try_from(config.width)
            .ok()
            .filter(|&v| v > 0)
            .unwrap_or(cur.0);
        let h = u32::try_from(config.height)
            .ok()
            .filter(|&v| v > 0)
            .unwrap_or(cur.1);
        self.resize_host(id, w, h);
        self.present(id, qh);
    }

    fn done(&mut self, _conn: &Connection, qh: &QueueHandle<Self>, popup: &Popup) {
        if let Some(id) = self.surface_id_for_wl(popup.wl_surface()) {
            self.remove_surface(id, qh);
        }
    }
}

impl<A: ShellApp> WindowHandler for Runtime<A> {
    fn request_close(&mut self, _conn: &Connection, qh: &QueueHandle<Self>, window: &Window) {
        if let Some(id) = self.surface_id_for_wl(window.wl_surface()) {
            let cmds = self.app.on_close_requested(id, Instant::now());
            self.flush_app_commands(cmds, qh, "close request");
        }
    }

    fn configure(
        &mut self,
        _conn: &Connection,
        qh: &QueueHandle<Self>,
        window: &Window,
        configure: WindowConfigure,
        _serial: u32,
    ) {
        let Some(id) = self.surface_id_for_wl(window.wl_surface()) else {
            return;
        };
        let focused = configure.is_activated();
        // SCTK is_tiled() requires all four edges. Half-tiled windows may
        // omit an edge and still belong to the compositor's layout.
        let tiled = configure.is_tiled_top()
            || configure.is_tiled_bottom()
            || configure.is_tiled_left()
            || configure.is_tiled_right();
        let fullscreen = configure.is_fullscreen();
        let maximized = configure.is_maximized();
        let cur = self.hosts.get(&id).map_or((1, 1), |host| {
            let size = if !maximized
                && !fullscreen
                && !tiled
                && (host.window_maximized || host.window_fullscreen || host.window_tiled)
                && let Some(saved) = &host.saved_window
            {
                (saved.geometry.width, saved.geometry.height)
            } else {
                host.logical
            };
            let min = match &host.spec.kind {
                SurfaceKind::Window(w) => w.min_size,
                _ => None,
            };
            super::lifecycle::fit_window(size, configure.suggested_bounds, min)
        });
        let w = configure
            .new_size
            .0
            .map_or(cur.0, std::num::NonZeroU32::get);
        let h = configure
            .new_size
            .1
            .map_or(cur.1, std::num::NonZeroU32::get);
        if let Some(host) = self.hosts.get_mut(&id) {
            host.window_focused = focused;
            host.window_tiled = tiled;
            if let Some(saved) = &mut host.saved_window {
                if !tiled
                    && !fullscreen
                    && !maximized
                    && (configure.new_size == (None, None) || configure.is_resizing())
                {
                    saved.allow_client_size();
                }
                saved.configure((w, h), tiled, fullscreen, maximized);
            }
            use smithay_client_toolkit::{
                reexports::csd_frame::WindowManagerCapabilities as Caps,
                shell::xdg::window::DecorationMode,
            };
            host.widget_state.window_menu =
                Some(configure.capabilities.contains(Caps::WINDOW_MENU));
            host.widget_state.decoration = Some((
                configure.decoration_mode == DecorationMode::Client,
                configure.capabilities.contains(Caps::MINIMIZE),
                configure.capabilities.contains(Caps::MAXIMIZE),
            ));
            host.window_fullscreen = fullscreen;
            host.window_maximized = maximized;
            host.pending_fullscreen = None;
            host.pending_maximized = None;
        }
        self.resize_host(id, w, h);
        self.present(id, qh);
        // Activation must target a mapped toplevel, and a launch token is single-use.
        if let (Some(activation), Some(token)) = (&self.activation, self.startup_token.take()) {
            activation.activate::<Self>(window.wl_surface(), token);
        }
    }
}

impl<A: ShellApp> BackgroundEffectHandler for Runtime<A> {
    fn background_effect_state(&mut self) -> &mut BackgroundEffectState {
        &mut self.effect_state
    }

    fn update_capabilities(&mut self) {
        let caps = self.effect_state.capabilities();
        self.blur_supported =
            caps.is_none_or(|c| c.contains(ext_background_effect_manager_v1::Capability::Blur));
        tracing::debug!(
            caps = ?caps,
            blur_supported = self.blur_supported,
            "updated ext-background-effect-v1 capabilities"
        );
    }
}

impl<A: ShellApp> Dispatch2<ZwpIdleInhibitManagerV1, Runtime<A>> for GlobalData {
    fn event(
        &self,
        _: &mut Runtime<A>,
        _: &ZwpIdleInhibitManagerV1,
        _: zwp_idle_inhibit_manager_v1::Event,
        _: &Connection,
        _: &QueueHandle<Runtime<A>>,
    ) {
    }
}

impl<A: ShellApp> Dispatch2<ZwpIdleInhibitorV1, Runtime<A>> for GlobalData {
    fn event(
        &self,
        _: &mut Runtime<A>,
        _: &ZwpIdleInhibitorV1,
        _: zwp_idle_inhibitor_v1::Event,
        _: &Connection,
        _: &QueueHandle<Runtime<A>>,
    ) {
    }
}

impl<A: ShellApp> TouchHandler for Runtime<A> {
    fn down(
        &mut self,
        _conn: &Connection,
        qh: &QueueHandle<Self>,
        _touch: &wl_touch::WlTouch,
        serial: u32,
        _time: u32,
        surface: wl_surface::WlSurface,
        touch_id: i32,
        position: (f64, f64),
    ) {
        let Some(id) = self.surface_id_for_wl(&surface) else {
            return;
        };
        let pos = (position.0 as f32, position.1 as f32);
        let is_primary = self.touch_points.is_empty();
        if is_primary {
            self.last_input = Some((serial, surface));
        }
        self.touch_points.insert(
            touch_id,
            TouchPoint {
                primary: is_primary,
                surface: id,
                start: pos,
                last: pos,
                dragging: false,
            },
        );
        if is_primary {
            let mut dirty = self.dispatch_ui_event_deferred(
                id,
                &InputEvent::PointerMove { x: pos.0, y: pos.1 },
                qh,
            );
            dirty |= self.dispatch_ui_event_deferred(
                id,
                &InputEvent::PointerDown {
                    x: pos.0,
                    y: pos.1,
                    button: 0x110, // BTN_LEFT
                },
                qh,
            );
            if dirty {
                self.present(id, qh);
            }
        }
    }

    fn up(
        &mut self,
        _conn: &Connection,
        qh: &QueueHandle<Self>,
        _touch: &wl_touch::WlTouch,
        _serial: u32,
        _time: u32,
        touch_id: i32,
    ) {
        let Some(pt) = self.touch_points.remove(&touch_id) else {
            return;
        };
        if !pt.primary {
            return;
        }
        let dirty = if pt.dragging {
            self.dispatch_ui_event_deferred(
                pt.surface,
                &InputEvent::ScrollStop {
                    x: pt.last.0,
                    y: pt.last.1,
                    horizontal: true,
                    vertical: true,
                },
                qh,
            )
        } else {
            self.dispatch_ui_event_deferred(
                pt.surface,
                &InputEvent::PointerUp {
                    x: pt.last.0,
                    y: pt.last.1,
                    button: 0x110, // BTN_LEFT
                },
                qh,
            )
        };
        if dirty {
            self.present(pt.surface, qh);
        }
    }

    fn motion(
        &mut self,
        _conn: &Connection,
        qh: &QueueHandle<Self>,
        _touch: &wl_touch::WlTouch,
        _time: u32,
        touch_id: i32,
        position: (f64, f64),
    ) {
        const DRAG_THRESHOLD: f32 = 8.0;
        let pos = (position.0 as f32, position.1 as f32);
        let Some(pt) = self.touch_points.get_mut(&touch_id) else {
            return;
        };
        if !pt.primary {
            return;
        }
        let dx = pt.last.0 - pos.0;
        let dy = pt.last.1 - pos.1;
        let dist_sq = (pos.0 - pt.start.0).powi(2) + (pos.1 - pt.start.1).powi(2);
        let became_drag = !pt.dragging && dist_sq >= DRAG_THRESHOLD * DRAG_THRESHOLD;
        if became_drag {
            pt.dragging = true;
        }
        pt.last = pos;
        let surface = pt.surface;
        let dragging = pt.dragging;

        let mut dirty = false;
        if became_drag {
            // Cancel the initial synthetic press so dragging doesn't trigger a click.
            dirty |= self.dispatch_ui_event_deferred(surface, &InputEvent::PointerLeave, qh);
        }
        if dragging {
            dirty |= self.dispatch_ui_event_deferred(
                surface,
                &InputEvent::TouchpadScroll {
                    x: pos.0,
                    y: pos.1,
                    delta_x: dx,
                    delta_y: dy,
                },
                qh,
            );
        } else {
            dirty |= self.dispatch_ui_event_deferred(
                surface,
                &InputEvent::PointerMove { x: pos.0, y: pos.1 },
                qh,
            );
        }
        if dirty {
            self.present(surface, qh);
        }
    }

    fn shape(
        &mut self,
        _conn: &Connection,
        _qh: &QueueHandle<Self>,
        _touch: &wl_touch::WlTouch,
        _id: i32,
        _major: f64,
        _minor: f64,
    ) {
    }

    fn orientation(
        &mut self,
        _conn: &Connection,
        _qh: &QueueHandle<Self>,
        _touch: &wl_touch::WlTouch,
        _id: i32,
        _orientation: f64,
    ) {
    }

    fn cancel(&mut self, _conn: &Connection, qh: &QueueHandle<Self>, _touch: &wl_touch::WlTouch) {
        let surfaces: Vec<A::SurfaceId> = self
            .touch_points
            .drain()
            .filter(|(_, p)| p.primary)
            .map(|(_, p)| p.surface)
            .collect();
        for surface in surfaces {
            if self.dispatch_ui_event_deferred(surface, &InputEvent::PointerLeave, qh) {
                self.present(surface, qh);
            }
        }
    }
}

impl<A: ShellApp> PrimarySelectionDeviceHandler for Runtime<A> {
    fn selection(
        &mut self,
        _conn: &Connection,
        _qh: &QueueHandle<Self>,
        _primary_selection_device: &ZwpPrimarySelectionDeviceV1,
    ) {
    }
}

// A slow paste target must never stall the Wayland event loop.
fn write_selection(mut fd: WritePipe, text: String) {
    if let Err(err) = std::thread::Builder::new()
        .name("triton-selection-write".into())
        .spawn(move || {
            let _ = fd.write_all(text.as_bytes());
        })
    {
        tracing::warn!(%err, "failed to spawn selection writer");
    }
}

impl<A: ShellApp> PrimarySelectionSourceHandler for Runtime<A> {
    fn send_request(
        &mut self,
        _conn: &Connection,
        _qh: &QueueHandle<Self>,
        source: &ZwpPrimarySelectionSourceV1,
        _mime: String,
        fd: WritePipe,
    ) {
        let Some((active, text)) = &self.primary_source else {
            return;
        };
        if active.inner() != source {
            return;
        }
        write_selection(fd, text.clone());
    }

    fn cancelled(
        &mut self,
        _conn: &Connection,
        _qh: &QueueHandle<Self>,
        source: &ZwpPrimarySelectionSourceV1,
    ) {
        if self
            .primary_source
            .as_ref()
            .is_some_and(|(active, _)| active.inner() == source)
        {
            self.primary_source = None;
        }
    }
}

// ── Dispatch2 impls for Wayland globals/objects outside SCTK's built-in traits

impl<A: ShellApp> Dispatch2<wp_fractional_scale_manager_v1::WpFractionalScaleManagerV1, Runtime<A>>
    for GlobalData
{
    fn event(
        &self,
        _: &mut Runtime<A>,
        _: &wp_fractional_scale_manager_v1::WpFractionalScaleManagerV1,
        _: wp_fractional_scale_manager_v1::Event,
        _: &Connection,
        _: &QueueHandle<Runtime<A>>,
    ) {
    }
}

impl<A: ShellApp> Dispatch2<ZwpKeyboardShortcutsInhibitManagerV1, Runtime<A>> for GlobalData {
    fn event(
        &self,
        _: &mut Runtime<A>,
        _: &ZwpKeyboardShortcutsInhibitManagerV1,
        _: zwp_keyboard_shortcuts_inhibit_manager_v1::Event,
        _: &Connection,
        _: &QueueHandle<Runtime<A>>,
    ) {
    }
}

impl<A: ShellApp> Dispatch2<ZwpKeyboardShortcutsInhibitorV1, Runtime<A>> for GlobalData {
    fn event(
        &self,
        _: &mut Runtime<A>,
        _: &ZwpKeyboardShortcutsInhibitorV1,
        _: zwp_keyboard_shortcuts_inhibitor_v1::Event,
        _: &Connection,
        _: &QueueHandle<Runtime<A>>,
    ) {
    }
}

impl<A: ShellApp> Dispatch2<ZwpPointerConstraintsV1, Runtime<A>> for GlobalData {
    fn event(
        &self,
        _: &mut Runtime<A>,
        _: &ZwpPointerConstraintsV1,
        _: zwp_pointer_constraints_v1::Event,
        _: &Connection,
        _: &QueueHandle<Runtime<A>>,
    ) {
    }
}

impl<A: ShellApp> Dispatch2<ZwpLockedPointerV1, Runtime<A>> for SurfaceTag<A::SurfaceId> {
    fn event(
        &self,
        rt: &mut Runtime<A>,
        _: &ZwpLockedPointerV1,
        event: zwp_locked_pointer_v1::Event,
        _: &Connection,
        qh: &QueueHandle<Runtime<A>>,
    ) {
        let locked = match event {
            zwp_locked_pointer_v1::Event::Locked => true,
            zwp_locked_pointer_v1::Event::Unlocked => false,
            _ => return,
        };
        if let Some(grab) = &mut rt.input_grab
            && grab.surface == self.0
        {
            grab.pointer_locked = locked;
        }
        let cmds = rt.app.on_raw_input(
            self.0,
            RawInputEvent::PointerLockChanged { locked },
            Instant::now(),
        );
        rt.flush_app_commands(cmds, qh, "pointer lock changed");
    }
}

impl<A: ShellApp> Dispatch2<ZwpRelativePointerManagerV1, Runtime<A>> for GlobalData {
    fn event(
        &self,
        _: &mut Runtime<A>,
        _: &ZwpRelativePointerManagerV1,
        _: zwp_relative_pointer_manager_v1::Event,
        _: &Connection,
        _: &QueueHandle<Runtime<A>>,
    ) {
    }
}

impl<A: ShellApp> Dispatch2<ZwpRelativePointerV1, Runtime<A>> for SurfaceTag<A::SurfaceId> {
    fn event(
        &self,
        rt: &mut Runtime<A>,
        _: &ZwpRelativePointerV1,
        event: zwp_relative_pointer_v1::Event,
        _: &Connection,
        qh: &QueueHandle<Runtime<A>>,
    ) {
        if let zwp_relative_pointer_v1::Event::RelativeMotion {
            dx,
            dy,
            dx_unaccel,
            dy_unaccel,
            ..
        } = event
        {
            let cmds = rt.app.on_raw_input(
                self.0,
                RawInputEvent::RelativeMotion {
                    dx,
                    dy,
                    dx_unaccel,
                    dy_unaccel,
                },
                Instant::now(),
            );
            rt.flush_app_commands(cmds, qh, "relative pointer motion");
        }
    }
}

impl<A: ShellApp> Dispatch2<ZwpTextInputManagerV3, Runtime<A>> for GlobalData {
    fn event(
        &self,
        _: &mut Runtime<A>,
        _: &ZwpTextInputManagerV3,
        _: zwp_text_input_manager_v3::Event,
        _: &Connection,
        _: &QueueHandle<Runtime<A>>,
    ) {
    }
}

impl<A: ShellApp> Runtime<A> {
    /// Turn the input method on while the keyboard's surface shows a text
    /// field's caret, and tell it where the caret is so its popup opens
    /// there; off when no field has focus (the bar, the OSD).
    pub(super) fn sync_text_input(&mut self) {
        let Some(input) = self.text_input.as_ref().filter(|_| self.ime_entered) else {
            return;
        };
        let host = self.keyboard_surface.and_then(|id| self.hosts.get(&id));
        let sensitive = host.is_some_and(|h| matches!(h.spec.kind, SurfaceKind::Lock));
        let caret = host.and_then(|h| h.built.caret).map(|r| {
            [
                r.x.floor() as i32,
                r.y.floor() as i32,
                r.w.ceil().max(1.0) as i32,
                r.h.ceil().max(1.0) as i32,
            ]
        });
        if caret == self.ime_caret && sensitive == self.ime_sensitive {
            return;
        }
        match caret {
            Some([x, y, w, h]) => {
                if self.ime_caret.is_none() || sensitive != self.ime_sensitive {
                    if self.ime_caret.is_none() {
                        input.enable();
                    }
                    if sensitive {
                        input.set_content_type(
                            zwp_text_input_v3::ContentHint::SensitiveData,
                            zwp_text_input_v3::ContentPurpose::Password,
                        );
                    } else {
                        input.set_content_type(
                            zwp_text_input_v3::ContentHint::None,
                            zwp_text_input_v3::ContentPurpose::Normal,
                        );
                    }
                }
                input.set_cursor_rectangle(x, y, w, h);
            }
            None => input.disable(),
        }
        input.commit();
        self.ime_caret = caret;
        self.ime_sensitive = sensitive;
    }
}

/// An input method types into whichever surface has the keyboard, while a
/// text field there has focus: its committed text arrives as typed text.
impl<A: ShellApp> Dispatch2<ZwpTextInputV3, Runtime<A>> for GlobalData {
    fn event(
        &self,
        rt: &mut Runtime<A>,
        input: &ZwpTextInputV3,
        event: zwp_text_input_v3::Event,
        _: &Connection,
        qh: &QueueHandle<Runtime<A>>,
    ) {
        match event {
            zwp_text_input_v3::Event::Enter { .. } => {
                rt.ime_entered = true;
                rt.ime_caret = None;
                rt.ime_sensitive = false;
                rt.sync_text_input();
            }
            zwp_text_input_v3::Event::Leave { surface } => {
                if let Some(id) = rt.surface_id_for_wl(&surface)
                    && let Some(host) = rt.hosts.get_mut(&id)
                    && host.interaction.preedit.take().is_some()
                {
                    rt.present(id, qh);
                }
                if rt.ime_caret.take().is_some() {
                    input.disable();
                    input.commit();
                }
                rt.ime_entered = false;
                rt.ime_commit = None;
                rt.ime_preedit = None;
                rt.ime_delete_surrounding = None;
                rt.ime_sensitive = false;
            }
            zwp_text_input_v3::Event::PreeditString { text, .. } => {
                rt.ime_preedit = text.filter(|t| !t.is_empty());
            }
            zwp_text_input_v3::Event::CommitString { text } => rt.ime_commit = text,
            zwp_text_input_v3::Event::DeleteSurroundingText {
                before_length,
                after_length,
            } => {
                rt.ime_delete_surrounding = Some((before_length, after_length));
            }
            zwp_text_input_v3::Event::Done { .. } => {
                let Some(id) = rt.keyboard_surface else {
                    rt.ime_commit = None;
                    rt.ime_preedit = None;
                    rt.ime_delete_surrounding = None;
                    return;
                };
                let mods = crate::ui::Modifiers {
                    caps_lock: rt.modifiers.caps_lock,
                    ..crate::ui::Modifiers::default()
                };
                if let Some((before, after)) = rt.ime_delete_surrounding.take() {
                    rt.dispatch_ui_event(
                        id,
                        &InputEvent::KeyDown {
                            key: crate::ui::Key::DeleteSurrounding { before, after },
                            utf8: None,
                            modifiers: mods,
                        },
                        qh,
                    );
                }
                let pending = rt.ime_preedit.take();
                if let Some(host) = rt.hosts.get_mut(&id) {
                    let next = host.interaction.focused.zip(pending);
                    if host.interaction.preedit != next {
                        host.interaction.preedit = next;
                        rt.present(id, qh);
                    }
                }
                let Some(text) = rt.ime_commit.take().filter(|t| !t.is_empty()) else {
                    return;
                };
                let first = text.chars().next().unwrap_or(' ');
                let ev = InputEvent::KeyDown {
                    key: crate::ui::Key::Char(first),
                    utf8: Some(text),
                    // Typed through the input method: no shortcut is meant.
                    modifiers: mods,
                };
                rt.dispatch_ui_event(id, &ev, qh);
            }
            _ => {}
        }
    }
}

impl<A: ShellApp> Dispatch2<wp_viewporter::WpViewporter, Runtime<A>> for GlobalData {
    fn event(
        &self,
        _: &mut Runtime<A>,
        _: &wp_viewporter::WpViewporter,
        _: wp_viewporter::Event,
        _: &Connection,
        _: &QueueHandle<Runtime<A>>,
    ) {
    }
}

impl<A: ShellApp> Dispatch2<wp_fractional_scale_v1::WpFractionalScaleV1, Runtime<A>>
    for SurfaceTag<A::SurfaceId>
{
    fn event(
        &self,
        rt: &mut Runtime<A>,
        _: &wp_fractional_scale_v1::WpFractionalScaleV1,
        event: wp_fractional_scale_v1::Event,
        _: &Connection,
        qh: &QueueHandle<Runtime<A>>,
    ) {
        if let wp_fractional_scale_v1::Event::PreferredScale { scale } = event
            && rt.rescale_host(self.0, scale)
            && let Some(host) = rt.hosts.get_mut(&self.0)
            && host.configured
        {
            queue_frame(host, qh);
        }
    }
}

impl<A: ShellApp> Dispatch2<wp_viewport::WpViewport, Runtime<A>> for SurfaceTag<A::SurfaceId> {
    fn event(
        &self,
        _: &mut Runtime<A>,
        _: &wp_viewport::WpViewport,
        _: wp_viewport::Event,
        _: &Connection,
        _: &QueueHandle<Runtime<A>>,
    ) {
    }
}

impl<A: ShellApp> Dispatch2<XdgToplevelIconManagerV1, Runtime<A>> for GlobalData {
    fn event(
        &self,
        _: &mut Runtime<A>,
        _: &XdgToplevelIconManagerV1,
        _: xdg_toplevel_icon_manager_v1::Event,
        _: &Connection,
        _: &QueueHandle<Runtime<A>>,
    ) {
    }
}

impl<A: ShellApp> Dispatch2<XdgToplevelIconV1, Runtime<A>> for GlobalData {
    fn event(
        &self,
        _: &mut Runtime<A>,
        _: &XdgToplevelIconV1,
        _: xdg_toplevel_icon_v1::Event,
        _: &Connection,
        _: &QueueHandle<Runtime<A>>,
    ) {
    }
}

impl<A: ShellApp> Dispatch2<ZxdgExporterV2, Runtime<A>> for GlobalData {
    fn event(
        &self,
        _: &mut Runtime<A>,
        _: &ZxdgExporterV2,
        _: zxdg_exporter_v2::Event,
        _: &Connection,
        _: &QueueHandle<Runtime<A>>,
    ) {
    }
}

impl<A: ShellApp> Dispatch2<ZxdgExportedV2, Runtime<A>> for SurfaceTag<A::SurfaceId> {
    fn event(
        &self,
        rt: &mut Runtime<A>,
        export: &ZxdgExportedV2,
        event: zxdg_exported_v2::Event,
        _: &Connection,
        _: &QueueHandle<Runtime<A>>,
    ) {
        if let zxdg_exported_v2::Event::Handle { handle } = event
            && rt
                .hosts
                .get(&self.0)
                .and_then(|host| host.foreign_export.as_ref())
                == Some(export)
        {
            rt.app.on_portal_parent(self.0, format!("wayland:{handle}"));
        }
    }
}

impl<A: ShellApp> DataDeviceHandler for Runtime<A> {
    fn enter(
        &mut self,
        _conn: &Connection,
        qh: &QueueHandle<Self>,
        data_device: &wl_data_device::WlDataDevice,
        x: f64,
        y: f64,
        wl_surface: &wl_surface::WlSurface,
    ) {
        let Some(id) = self.surface_id_for_wl(wl_surface) else {
            return;
        };
        let Some((_, dd)) = self
            .data_devices
            .iter()
            .find(|(_, dd)| dd.inner() == data_device)
        else {
            return;
        };
        let Some(offer) = dd.data().drag_offer() else {
            return;
        };
        let has_uri_list = offer.with_mime_types(|mimes| mimes.iter().any(|m| m == URI_LIST_MIME));
        if has_uri_list {
            offer.accept_mime_type(offer.serial, Some(URI_LIST_MIME.to_owned()));
            offer.set_actions(DndAction::Copy, DndAction::Copy);
            let pos = (x as f32, y as f32);
            self.dnd_active = Some((data_device.id(), id, pos));
            let cmds = self
                .app
                .on_file_drop(id, FileDropEvent::Entered { pos }, Instant::now());
            self.flush_app_commands(cmds, qh, "file drag enter");
        } else {
            offer.accept_mime_type(offer.serial, None);
            offer.set_actions(DndAction::None, DndAction::None);
            if self
                .dnd_active
                .as_ref()
                .is_some_and(|(active_dd, _, _)| *active_dd == data_device.id())
            {
                self.dnd_active = None;
            }
        }
    }

    fn leave(
        &mut self,
        _conn: &Connection,
        qh: &QueueHandle<Self>,
        data_device: &wl_data_device::WlDataDevice,
    ) {
        if self
            .dnd_active
            .as_ref()
            .is_some_and(|(active_dd, _, _)| *active_dd == data_device.id())
            && let Some((_, id, _)) = self.dnd_active.take()
        {
            let cmds = self
                .app
                .on_file_drop(id, FileDropEvent::Left, Instant::now());
            self.flush_app_commands(cmds, qh, "file drag leave");
        }
    }

    fn motion(
        &mut self,
        _conn: &Connection,
        qh: &QueueHandle<Self>,
        data_device: &wl_data_device::WlDataDevice,
        x: f64,
        y: f64,
    ) {
        if let Some((ref active_dd, id, ref mut pos)) = self.dnd_active
            && *active_dd == data_device.id()
        {
            *pos = (x as f32, y as f32);
            let moved_pos = *pos;
            let cmds =
                self.app
                    .on_file_drop(id, FileDropEvent::Moved { pos: moved_pos }, Instant::now());
            self.flush_app_commands(cmds, qh, "file drag motion");
        }
    }

    fn selection(
        &mut self,
        _conn: &Connection,
        _qh: &QueueHandle<Self>,
        _data_device: &wl_data_device::WlDataDevice,
    ) {
    }

    fn drop_performed(
        &mut self,
        conn: &Connection,
        qh: &QueueHandle<Self>,
        data_device: &wl_data_device::WlDataDevice,
    ) {
        let Some((active_dd, id, pos)) = self.dnd_active.take() else {
            return;
        };
        if active_dd != data_device.id() {
            self.dnd_active = Some((active_dd, id, pos));
            return;
        }
        let Some((_, dd)) = self
            .data_devices
            .iter()
            .find(|(_, dd)| dd.inner() == data_device)
        else {
            let cmds = self
                .app
                .on_file_drop(id, FileDropEvent::Left, Instant::now());
            self.flush_app_commands(cmds, qh, "file drop missing data device");
            return;
        };
        let Some(offer) = dd.data().drag_offer() else {
            let cmds = self
                .app
                .on_file_drop(id, FileDropEvent::Left, Instant::now());
            self.flush_app_commands(cmds, qh, "file drop missing offer");
            return;
        };
        match offer.receive(URI_LIST_MIME.to_owned()) {
            Ok(pipe) => {
                // Flush the `wl_data_offer.receive` request immediately so the
                // source client writes to the pipe without waiting for the next frame.
                let _ = conn.flush();
                let transfer_id = self.next_dnd_transfer_id;
                self.next_dnd_transfer_id = self.next_dnd_transfer_id.wrapping_add(1).max(1);
                self.dnd_pending_offers.insert(transfer_id, offer);
                let tx = self.dnd_tx.clone();
                if let Err(err) = std::thread::Builder::new()
                    .name("triton-dnd-read".into())
                    .spawn(move || {
                        let result = read_pipe_bounded(
                            pipe,
                            dnd::MAX_DND_BYTES,
                            std::time::Duration::from_secs(5),
                        )
                        .map(|buf| dnd::parse_uri_list(&String::from_utf8_lossy(&buf)));
                        let _ = tx.send((transfer_id, id, pos, result));
                    })
                {
                    tracing::warn!(%err, "failed to spawn DnD reader thread");
                    if let Some(o) = self.dnd_pending_offers.remove(&transfer_id) {
                        o.destroy();
                    }
                    let cmds = self
                        .app
                        .on_file_drop(id, FileDropEvent::Left, Instant::now());
                    self.flush_app_commands(cmds, qh, "file drop spawn failed");
                }
            }
            Err(err) => {
                tracing::warn!(%err, "failed to receive text/uri-list drag offer");
                offer.destroy();
                let cmds = self
                    .app
                    .on_file_drop(id, FileDropEvent::Left, Instant::now());
                self.flush_app_commands(cmds, qh, "file drop receive failed");
            }
        }
    }
}

impl<A: ShellApp> DataOfferHandler for Runtime<A> {
    fn source_actions(
        &mut self,
        _conn: &Connection,
        _qh: &QueueHandle<Self>,
        _offer: &mut DragOffer,
        _actions: DndAction,
    ) {
    }

    fn selected_action(
        &mut self,
        _conn: &Connection,
        _qh: &QueueHandle<Self>,
        _offer: &mut DragOffer,
        _actions: DndAction,
    ) {
    }
}

impl<A: ShellApp> DataSourceHandler for Runtime<A> {
    fn accept_mime(
        &mut self,
        _conn: &Connection,
        _qh: &QueueHandle<Self>,
        _source: &wl_data_source::WlDataSource,
        _mime: Option<String>,
    ) {
    }

    fn send_request(
        &mut self,
        _conn: &Connection,
        _qh: &QueueHandle<Self>,
        source: &wl_data_source::WlDataSource,
        _mime: String,
        fd: WritePipe,
    ) {
        let Some((active, text)) = &self.clipboard_source else {
            return;
        };
        if active.inner() != source {
            return;
        }
        write_selection(fd, text.clone());
    }

    fn cancelled(
        &mut self,
        _conn: &Connection,
        _qh: &QueueHandle<Self>,
        source: &wl_data_source::WlDataSource,
    ) {
        if self
            .clipboard_source
            .as_ref()
            .is_some_and(|(active, _)| active.inner() == source)
        {
            self.clipboard_source = None;
        }
    }

    fn dnd_dropped(
        &mut self,
        _conn: &Connection,
        _qh: &QueueHandle<Self>,
        _source: &wl_data_source::WlDataSource,
    ) {
    }

    fn dnd_finished(
        &mut self,
        _conn: &Connection,
        _qh: &QueueHandle<Self>,
        _source: &wl_data_source::WlDataSource,
    ) {
    }

    fn action(
        &mut self,
        _conn: &Connection,
        _qh: &QueueHandle<Self>,
        _source: &wl_data_source::WlDataSource,
        _action: DndAction,
    ) {
    }
}

impl<A: ShellApp> ActivationHandler for Runtime<A> {
    type RequestUdata = u64;

    fn new_token(&mut self, token: String, data: &RequestData<u64>) {
        // Answered from the loop, which holds the queue handle.
        let request = data.udata;
        let qh = self.qh.clone();
        self.loop_handle.insert_idle(move |runtime| {
            runtime.deliver_token(request, Some(token), &qh);
        });
    }
}

impl<A: ShellApp> ProvidesRegistryState for Runtime<A> {
    fn registry(&mut self) -> &mut RegistryState {
        &mut self.registry_state
    }
    registry_handlers![OutputState, SeatState];
}

delegate_registry!(@<A: ShellApp> Runtime<A>);
smithay_client_toolkit::delegate_dispatch2!(@<A: ShellApp> Runtime<A>);
