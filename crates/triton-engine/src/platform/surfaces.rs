//! The surface lifecycle: the outputs there are, and creating, syncing,
//! resizing and destroying each surface the app lists.

use smithay_client_toolkit::shell::xdg::XdgSurface as _;

use super::outputs::{MAX_LINGER, Placement, lingers, place};
use super::*;

/// The shell role object behind a host's `wl_surface`.
pub(super) enum Role {
    Layer(LayerSurface),
    /// A lock surface and the output it covers.
    Lock(SessionLockSurface, wl_output::WlOutput),
    Window(Window),
    Popup(Popup, wl_surface::WlSurface),
}

impl Role {
    pub(super) fn wl_surface(&self) -> &wl_surface::WlSurface {
        match self {
            Self::Layer(l) => l.wl_surface(),
            Self::Lock(l, _) => l.wl_surface(),
            Self::Window(w) => w.wl_surface(),
            Self::Popup(p, _) => p.wl_surface(),
        }
    }

    pub(super) fn layer(&self) -> Option<&LayerSurface> {
        match self {
            Self::Layer(l) => Some(l),
            _ => None,
        }
    }
}

impl<A: ShellApp> Runtime<A> {
    /// The outputs there are, leaving out `gone`: SCTK reports a destroyed
    /// output before it drops it from its list.
    pub(super) fn collect_outputs(&self, gone: Option<&wl_output::WlOutput>) -> Vec<OutputInfo> {
        self.output_state
            .outputs()
            .filter(|wl_out| Some(wl_out) != gone)
            .filter_map(|wl_out| {
                let info = self.output_state.info(&wl_out)?;
                let scale_factor = info.scale_factor.max(1);
                let name = output_name(&info);
                let physical_size = output_physical_size(&info);
                let logical_size = output_logical_size(&info, physical_size, scale_factor);
                Some(OutputInfo {
                    name,
                    logical_size,
                    physical_size,
                    logical_position: info.logical_position,
                    scale_factor,
                })
            })
            .collect()
    }

    /// The outputs the app was last told about, with their names. One being
    /// destroyed is left out even while SCTK still lists it.
    pub(super) fn live_outputs(&self) -> impl Iterator<Item = (String, wl_output::WlOutput)> + '_ {
        self.output_state.outputs().filter_map(|wl_out| {
            let name = output_name(&self.output_state.info(&wl_out)?);
            self.last_outputs.contains(&name).then_some((name, wl_out))
        })
    }

    /// Tell the app the outputs there are now, without `gone` (one being
    /// destroyed), if they changed.
    pub(super) fn notify_outputs(
        &mut self,
        qh: &QueueHandle<Self>,
        force: bool,
        gone: Option<&wl_output::WlOutput>,
    ) {
        let changed = self.last_outputs.replace(self.collect_outputs(gone));
        if !force && !changed {
            return;
        }
        self.unplaced.clear();
        let cmds = self
            .app
            .on_outputs_changed(self.last_outputs.list(), Instant::now());
        self.flush_app_commands(cmds, qh, "output change");
    }

    pub(super) fn destroy_surface(&mut self, id: A::SurfaceId) {
        if self.recording.as_ref().is_some_and(|(r, _)| *r == id)
            && let Some((_, Some(inhibitor))) = self.recording.take()
        {
            inhibitor.destroy();
        }
        if self.input_grab.as_ref().is_some_and(|g| g.surface == id)
            && let Some(grab) = self.input_grab.take()
        {
            grab.destroy();
        }
        if self.idle_inhibitor.as_ref().is_some_and(|(s, _)| *s == id)
            && let Some((_, inhibitor)) = self.idle_inhibitor.take()
        {
            inhibitor.destroy();
        }
        if let Some(host) = self.hosts.remove(&id) {
            if let Some(saved) = &host.saved_window
                && let Err(err) = saved.save()
            {
                tracing::warn!(%err,"could not save window state");
            }
            if let Some(plane) = &host.scanout {
                plane.remove_images(&mut self.images);
            }
            if let Some(export) = &host.foreign_export {
                export.destroy();
            }
            let _ = self.egl.make_current(None);
            self.egl.destroy_surface(host.egl_surface);
            drop(host);
            let surface_key = crate::ui::NodeKey::from_hash(id).0;
            let _ = self.a11y.remove_surface(surface_key);
        }
        if self.keyboard_surface == Some(id) {
            self.keyboard_surface = None;
            self.report_modifiers_on_enter = false;
            self.sync_text_input();
        }
    }

    /// Destroy `id` and tell the app.
    pub(super) fn remove_surface(&mut self, id: A::SurfaceId, qh: &QueueHandle<Self>) {
        self.destroy_surface(id);
        self.sync_idle_inhibit(qh);
        let cmds = self.app.on_surface_removed(id, Instant::now());
        self.apply_commands(cmds, qh);
    }

    pub(super) fn sync_surfaces(&mut self, qh: &QueueHandle<Self>) -> Result<(), EngineError> {
        let desired = self.app.surfaces();
        let desired_ids: Vec<A::SurfaceId> = desired.iter().map(|(id, _)| *id).collect();
        let now = Instant::now();

        // Removed surfaces: linger while their exit plays, else tear down
        // (destroy EGLSurface before EglWindow).
        let gone: Vec<A::SurfaceId> = self
            .hosts
            .keys()
            .copied()
            .filter(|id| !desired_ids.contains(id))
            .collect();
        for id in gone {
            let Some(host) = self.hosts.get_mut(&id) else {
                continue;
            };
            let since = *host.retiring.get_or_insert(now);
            let exiting = lingers(
                &host.spec,
                host.configured,
                host.animator.has_mounted_presence(),
                since,
                now,
            );
            if exiting {
                if since == now {
                    // First sync after removal: let go of input and redraw so
                    // the view runs its exit.
                    if let Some(layer) = host.role.layer() {
                        layer.set_keyboard_interactivity(KeyboardInteractivity::None);
                    }
                    host.interaction.hovered = None;
                    host.interaction.hovered_keys.clear();
                    host.interaction.pressed = None;
                    host.interaction.dragging = None;
                    host.interaction.focused = None;
                    host.last_input = None;
                    redraw(host, qh);
                    if self.keyboard_surface == Some(id) {
                        self.keyboard_surface = None;
                        self.report_modifiers_on_enter = false;
                        self.sync_text_input();
                    }
                }
                continue;
            }
            self.remove_surface(id, qh);
        }

        // Ask for the lock before creating lock surfaces, so they are made on
        // the pending lock rather than after `locked` (which the compositor
        // only sends once every output has one, or after its own deadline).
        let mut want_lock = desired
            .iter()
            .any(|(_, spec)| spec.kind == SurfaceKind::Lock);
        if want_lock {
            self.sync_lock(true, qh);
        }

        // Sync non-popup surfaces before popups so that if a parent window or
        // layer surface is recreated in this pass, any child popup immediately
        // sees the parent's new `wl_surface` identity and recreates cleanly.
        let (non_popups, popups): (Vec<_>, Vec<_>) = desired
            .into_iter()
            .partition(|(_, spec)| !matches!(spec.kind, SurfaceKind::Popup(_)));

        // Create missing surfaces or update changed specs.
        for (id, spec) in non_popups.into_iter().chain(popups) {
            let popup_parent_changed = match &spec.kind {
                SurfaceKind::Popup(new_p) => self.hosts.get(&id).is_some_and(|host| {
                    let desired_parent = self
                        .resolve_popup_parent(&new_p.parent)
                        .and_then(|pid| self.hosts.get(&pid))
                        .map(|h| h.wl_surface());
                    match &host.role {
                        Role::Popup(_, attached_parent) => desired_parent != Some(attached_parent),
                        _ => true,
                    }
                }),
                _ => false,
            };
            let needs_recreate = self.hosts.get(&id).is_some_and(|host| {
                host.spec.output != spec.output
                    || host.spec.layer != spec.layer
                    || host.spec.namespace != spec.namespace
                    || std::mem::discriminant(&host.spec.kind) != std::mem::discriminant(&spec.kind)
                    || popup_parent_changed
            });
            if needs_recreate {
                self.destroy_surface(id);
            }
            if let Some(host) = self.hosts.get_mut(&id) {
                let revived = host.retiring.take().is_some();
                if host.spec != spec || revived {
                    let sizing_changed = host.spec.sizing != spec.sizing;
                    match &host.role {
                        Role::Layer(layer) => {
                            layer.set_anchor(spec.anchor);
                            set_margin(layer, spec.margin);
                            layer.set_keyboard_interactivity(spec.keyboard);
                            layer.set_exclusive_zone(spec.exclusive_zone);
                            if sizing_changed {
                                apply_layer_size(layer, spec.sizing, host.logical);
                            }
                        }
                        Role::Window(window) => {
                            if let SurfaceKind::Window(w) = &spec.kind {
                                window.set_title(w.title.clone());
                                window.set_min_size(w.min_size);
                            }
                        }
                        Role::Popup(popup, _) => {
                            if let SurfaceKind::Popup(p) = &spec.kind
                                && let Some(xdg) = &self.xdg_shell
                                && let Ok(positioner) = XdgPositioner::new(xdg)
                            {
                                configure_positioner(&positioner, p);
                                let token = self.next_popup_reposition_token;
                                self.next_popup_reposition_token = token.wrapping_add(1).max(1);
                                popup.reposition(&positioner, token);
                            }
                        }
                        Role::Lock(..) => {}
                    }
                    if host.spec.shaped_input != spec.shaped_input || revived {
                        host.last_input = None;
                        if !spec.shaped_input {
                            // Back to the default infinite input region.
                            host.wl_surface().set_input_region(None);
                        }
                    }
                    host.spec = spec;
                    host.damage.mark_full();
                    redraw(host, qh);
                }
            } else {
                self.create_surface(id, spec, qh)?;
            }
        }
        // Lock surfaces still on screen (lingering) keep the session locked.
        want_lock |= self
            .hosts
            .values()
            .any(|h| h.spec.kind == SurfaceKind::Lock);
        self.sync_lock(want_lock, qh);
        self.rearm_linger(qh);
        Ok(())
    }

    /// Keep one timer at the end of the oldest linger, so a lingering surface
    /// whose view stopped animating without exiting is still reaped. Revived
    /// or removed surfaces move or cancel it.
    pub(super) fn rearm_linger(&mut self, qh: &QueueHandle<Self>) {
        let due = self
            .hosts
            .values()
            .filter_map(|h| h.retiring)
            .min()
            .map(|since| since + MAX_LINGER);
        if self.linger_timer.as_ref().map(|(at, _)| *at) == due {
            return;
        }
        if let Some((_, token)) = self.linger_timer.take() {
            self.loop_handle.remove(token);
        }
        let Some(due) = due else {
            return;
        };
        let qh = qh.clone();
        let inserted = self.loop_handle.insert_source(
            Timer::from_deadline(due),
            move |_, (), rt: &mut Runtime<A>| {
                rt.linger_timer = None;
                if let Err(e) = rt.sync_surfaces(&qh) {
                    tracing::error!(%e, "sync_surfaces failed");
                }
                TimeoutAction::Drop
            },
        );
        match inserted {
            Ok(token) => self.linger_timer = Some((due, token)),
            Err(e) => tracing::error!(?e, "insert linger timer failed"),
        }
    }

    pub(super) fn create_surface(
        &mut self,
        id: A::SurfaceId,
        spec: SurfaceSpec,
        qh: &QueueHandle<Self>,
    ) -> Result<(), EngineError> {
        // A lock surface goes on the lock once it is asked for.
        let lock = self.lock.session_lock().cloned();
        if spec.kind == SurfaceKind::Lock && lock.is_none() {
            // No lock requested (or it was refused): nothing to put it on.
            return Ok(());
        }
        let outputs: Vec<(String, wl_output::WlOutput)> = self.live_outputs().collect();
        let target_output = match place(&spec, &outputs, |o| self.has_lock_surface(o)) {
            Placement::Anywhere => None,
            Placement::On(output) => Some(output),
            Placement::Waits => {
                if self.unplaced.insert(id) {
                    tracing::warn!(?id, output = ?spec.output, "no output for the surface; it waits");
                }
                return Ok(());
            }
        };
        let lock_on = lock
            .filter(|_| spec.kind == SurfaceKind::Lock)
            .zip(target_output.clone());
        if matches!(spec.kind, SurfaceKind::Window(_) | SurfaceKind::Popup(_))
            && self.xdg_shell.is_none()
        {
            tracing::warn!(?id, "xdg_wm_base unavailable; window/popup not created");
            return Ok(());
        }
        // Resolve popup parent before creating wl_surface so we never leak an
        // unassigned surface if the parent does not exist yet.
        let popup_parent_id = if let SurfaceKind::Popup(p) = &spec.kind {
            let parent = self.resolve_popup_parent(&p.parent);
            if parent.is_none() {
                tracing::warn!(?id, parent = ?p.parent, "popup parent surface not live; popup waits");
                return Ok(());
            }
            parent
        } else {
            None
        };
        let initial_scale = self.initial_scale_for(target_output.as_ref());
        let initial_logical = self.compute_initial_size(&spec, target_output.as_ref());
        let saved_window = match &spec.kind {
            SurfaceKind::Window(w) => self.app.window_state_key(id).and_then(|key| {
                lifecycle::SavedWindow::open(&w.app_id, key, initial_logical, w.min_size)
            }),
            _ => None,
        };
        let initial_logical = saved_window
            .as_ref()
            .map_or(initial_logical, |s| (s.geometry.width, s.geometry.height));
        let wl = self.compositor.create_surface(qh);
        let role = match &spec.kind {
            SurfaceKind::Layer => {
                let Some(layer_shell) = self.layer_shell.as_ref() else {
                    return Err(EngineError::Wayland(
                        "zwlr_layer_shell_v1 unavailable; cannot create layer surface".into(),
                    ));
                };
                let layer = layer_shell.create_layer_surface(
                    qh,
                    wl,
                    spec.layer,
                    Some(spec.namespace.clone()),
                    target_output.as_ref(),
                );
                layer.set_anchor(spec.anchor);
                set_margin(&layer, spec.margin);
                layer.set_keyboard_interactivity(spec.keyboard);
                layer.set_exclusive_zone(spec.exclusive_zone);
                apply_layer_size(&layer, spec.sizing, initial_logical);
                Role::Layer(layer)
            }
            SurfaceKind::Lock => {
                let (lock, output) = lock_on.expect("checked before the wl_surface was made");
                let surface = lock.create_lock_surface(wl, &output, qh);
                Role::Lock(surface, output)
            }
            SurfaceKind::Window(w) => {
                let xdg = self
                    .xdg_shell
                    .as_ref()
                    .expect("checked before the wl_surface was made");
                let window = xdg.create_window(wl, WindowDecorations::RequestServer, qh);
                window.set_title(w.title.clone());
                window.set_app_id(w.app_id.clone());
                window.set_min_size(w.min_size);
                if saved_window.as_ref().is_some_and(|s| s.geometry.maximized) {
                    window.set_maximized();
                }
                if !w.app_id.is_empty()
                    && let Some(mgr) = &self.toplevel_icon_manager
                {
                    let icon = mgr.create_icon(qh, GlobalData);
                    icon.set_name(w.app_id.clone());
                    mgr.set_icon(window.xdg_toplevel(), Some(&icon));
                    icon.destroy();
                }
                if !self
                    .hosts
                    .values()
                    .any(|h| matches!(h.role, Role::Window(_)))
                {
                    let a11y_name = if !w.app_id.is_empty() {
                        &w.app_id
                    } else {
                        &w.title
                    };
                    self.a11y.set_app_name(a11y_name);
                }
                Role::Window(window)
            }
            SurfaceKind::Popup(p) => {
                let xdg = self
                    .xdg_shell
                    .as_ref()
                    .expect("checked before the wl_surface was made");
                let positioner = XdgPositioner::new(xdg).map_err(|e| {
                    EngineError::Wayland(format!("xdg_positioner creation failed: {e}"))
                })?;
                configure_positioner(&positioner, p);
                let parent_id = popup_parent_id.expect("checked before the wl_surface was made");
                let parent_host = self
                    .hosts
                    .get(&parent_id)
                    .expect("popup parent verified live");
                let parent_wl = parent_host.wl_surface().clone();
                let popup = match &parent_host.role {
                    Role::Window(w) => {
                        Popup::from_surface(Some(w.xdg_surface()), &positioner, qh, wl, xdg)
                            .map_err(|e| {
                                EngineError::Wayland(format!("xdg_popup from window: {e}"))
                            })?
                    }
                    Role::Layer(l) => {
                        let popup =
                            Popup::from_surface(None, &positioner, qh, wl, xdg).map_err(|e| {
                                EngineError::Wayland(format!("xdg_popup from layer: {e}"))
                            })?;
                        l.get_popup(popup.xdg_popup());
                        popup
                    }
                    Role::Popup(parent_popup, _) => Popup::from_surface(
                        Some(parent_popup.xdg_surface()),
                        &positioner,
                        qh,
                        wl,
                        xdg,
                    )
                    .map_err(|e| EngineError::Wayland(format!("nested xdg_popup: {e}")))?,
                    Role::Lock(..) => {
                        return Err(EngineError::Wayland(
                            "cannot parent xdg_popup to a session lock surface".into(),
                        ));
                    }
                };
                if p.grab
                    && let (Some(seat), Some((serial, _))) = (&self.seat, &self.last_input)
                {
                    popup.xdg_popup().grab(seat, *serial);
                }
                Role::Popup(popup, parent_wl)
            }
        };

        let initial_buffer = buffer_size(initial_logical, initial_scale);
        let surface = role.wl_surface().clone();
        let window = self
            .wl_egl
            .create_window(&surface, initial_buffer.0, initial_buffer.1)?;
        let egl_surface = self.egl.create_surface(&window)?;
        let tag = SurfaceTag(id);
        let fractional = self
            .fs_manager
            .as_ref()
            .map(|m| m.get_fractional_scale(&surface, qh, tag));
        let viewport = self
            .viewporter
            .as_ref()
            .map(|v| v.get_viewport(&surface, qh, tag));
        if let Some(vp) = &viewport {
            vp.set_destination(
                i32::try_from(initial_logical.0).unwrap_or(1),
                i32::try_from(initial_logical.1).unwrap_or(1),
            );
        }
        let effect = self.effect_state.get_background_effect(&surface, qh).ok();
        let foreign_export = if matches!(role, Role::Window(_)) {
            self.xdg_exporter
                .as_ref()
                .map(|exporter| exporter.export_toplevel(&surface, qh, tag))
        } else {
            None
        };

        // Initialize the shared GLES3 renderer on the dummy/surfaceless context
        // so Mesa does not prematurely allocate a backbuffer for `egl_surface`
        // at the pre-configure size before the first `xdg_toplevel::configure`.
        if self.gpu.is_none() {
            let init_gpu = self.egl.make_current(None).and_then(|()| {
                let mut gpu = Gpu::new(self.egl.glow())?;
                gpu.set_dmabuf_importer(self.egl.dmabuf_importer());
                Ok(gpu)
            });
            match init_gpu {
                Ok(gpu) => self.gpu = Some(gpu),
                Err(e) => {
                    let _ = self.egl.make_current(None);
                    self.egl.destroy_surface(egl_surface);
                    return Err(e);
                }
            }
        }

        // Lock surfaces must not commit before their first configure.
        if !matches!(role, Role::Lock(..)) {
            surface.commit();
        }

        self.hosts.insert(
            id,
            SurfaceHost {
                scanout: None,
                spec,
                role,
                window,
                egl_surface,
                viewport,
                fractional,
                effect,
                foreign_export,
                logical: initial_logical,
                buffer: initial_buffer,
                scale: initial_scale,
                configured: false,
                window_focused: true,
                saved_window,
                window_tiled: false,
                window_fullscreen: false,
                window_maximized: false,
                pending_fullscreen: None,
                pending_maximized: None,
                redraw_deadline: None,
                frame_pending: false,
                needs_redraw: true,
                interaction: InteractionState {
                    caps_lock: self.modifiers.caps_lock,
                    modifiers: to_modifiers(self.modifiers),
                    ..InteractionState::default()
                },
                widget_state: WidgetStateStore::new(),
                layout: LayoutTree::new().without_node_records(),
                animator: Animator::new(),
                built: BuiltFrame::default(),
                last_blur: Vec::new(),
                last_input: None,
                intervals: FrameIntervals::default(),
                last_frame: None,
                frames: 0,
                damage: {
                    let mut d = DamageTracker::new();
                    d.mark_full();
                    d
                },
                prev_draw_list: DrawList::default(),
                last_atlas_reuse_gen: 0,
                commit_owed: false,
                retiring: None,
            },
        );
        self.sync_idle_inhibit(qh);
        Ok(())
    }

    fn initial_scale_for(&self, target_output: Option<&wl_output::WlOutput>) -> f32 {
        let scale_for = |output: &wl_output::WlOutput| {
            self.output_state.info(output).map(|info| {
                let name = output_name(&info);
                self.output_scales
                    .get(&name)
                    .copied()
                    .unwrap_or_else(|| inferred_output_scale(&info))
            })
        };
        target_output
            .and_then(scale_for)
            .or_else(|| self.live_outputs().find_map(|(_, out)| scale_for(&out)))
            .unwrap_or(1.0)
    }

    /// A content-sized layer uses the smallest legal initial configure.
    /// The first real layout resizes its buffer before the first swap.
    fn compute_initial_size(
        &self,
        spec: &SurfaceSpec,
        target_output: Option<&wl_output::WlOutput>,
    ) -> (u32, u32) {
        let output_logical = || {
            target_output
                .and_then(|o| self.output_state.info(o))
                .and_then(|info| {
                    let phys = output_physical_size(&info);
                    output_logical_size(&info, phys, info.scale_factor.max(1))
                })
                .unwrap_or((640, 480))
        };
        match &spec.kind {
            SurfaceKind::Layer => {}
            SurfaceKind::Lock => return output_logical(),
            SurfaceKind::Window(_) => {
                return match spec.sizing {
                    SurfaceSize::Fixed(w, h) => (w.max(1), h.max(1)),
                    _ => (960, 640),
                };
            }
            SurfaceKind::Popup(p) => {
                return (p.size.0.max(1), p.size.1.max(1));
            }
        }
        match spec.sizing {
            SurfaceSize::Fixed(w, h)
            | SurfaceSize::StableExtent {
                width: w,
                height: h,
            } => (w.max(1), h.max(1)),
            SurfaceSize::Stretch => output_logical(),
            SurfaceSize::FitContent { .. } => (1, 1),
        }
    }

    pub(super) fn resize_host(&mut self, id: A::SurfaceId, lw: u32, lh: u32) {
        let mut needs_unmake = false;
        if let Some(host) = self.hosts.get_mut(&id) {
            let logical = (lw.max(1), lh.max(1));
            host.configured = true;
            host.needs_redraw = true;
            // A configure that repeats the size keeps the buffer and what
            // it shows; it only owes the compositor a commit.
            if host.logical == logical && host.buffer == buffer_size(logical, host.scale) {
                host.commit_owed = true;
                return;
            }
            host.logical = logical;
            host.damage.mark_full();
            needs_unmake = true;
        }
        if needs_unmake {
            let _ = self.egl.make_current(None);
            if let Some(host) = self.hosts.get_mut(&id) {
                rebuffer_host(host);
            }
        }
    }

    /// Update a host's fractional scale, returning `true` if the scale changed
    /// and a re-render is needed.
    pub(super) fn rescale_host(&mut self, id: A::SurfaceId, scale_120: u32) -> bool {
        let scale = (scale_120 as f32 / 120.0).max(0.5);
        let output_for_scale = self.hosts.get(&id).and_then(|host| {
            host.spec.output.clone().or_else(|| match &host.role {
                Role::Lock(_, output) => self
                    .output_state
                    .info(output)
                    .map(|info| output_name(&info)),
                _ => None,
            })
        });
        if let Some(name) = output_for_scale {
            self.output_scales.insert(name, scale);
        }
        let changed = self
            .hosts
            .get(&id)
            .is_some_and(|host| (host.scale - scale).abs() >= 0.001);
        if changed {
            let _ = self.egl.make_current(None);
            if let Some(host) = self.hosts.get_mut(&id) {
                host.scale = scale;
                rebuffer_host(host);
                host.damage.mark_full();
                host.needs_redraw = true;
                return true;
            }
        }
        false
    }

    pub(super) fn surface_id_for_wl(
        &self,
        surface: &wl_surface::WlSurface,
    ) -> Option<A::SurfaceId> {
        self.hosts
            .iter()
            .find(|(_, h)| h.wl_surface() == surface)
            .map(|(id, _)| *id)
    }

    pub(super) fn destroy_all_surfaces(&mut self) {
        let ids: Vec<A::SurfaceId> = self.hosts.keys().copied().collect();
        for id in ids {
            self.destroy_surface(id);
        }
    }

    fn resolve_popup_parent(&self, parent: &PopupParent) -> Option<A::SurfaceId> {
        let is_valid_parent = |h: &SurfaceHost<A>| !matches!(h.role, Role::Lock(..));
        match parent {
            PopupParent::Namespace(ns) => self
                .hosts
                .iter()
                .find(|(_, h)| is_valid_parent(h) && h.spec.namespace == *ns)
                .map(|(id, _)| *id),
            PopupParent::Focused => self
                .keyboard_surface
                .filter(|id| self.hosts.get(id).is_some_and(is_valid_parent))
                .or_else(|| {
                    self.pointer_enter_serial
                        .map(|(id, _)| id)
                        .filter(|id| self.hosts.get(id).is_some_and(is_valid_parent))
                })
                .or_else(|| {
                    self.hosts
                        .iter()
                        .find(|(_, h)| is_valid_parent(h))
                        .map(|(id, _)| *id)
                }),
        }
    }
}

/// Configure an `xdg_positioner` from a [`PopupSpec`] with automatic
/// compositor flip, slide, and resize constraint adjustments.
pub(super) fn configure_positioner(positioner: &XdgPositioner, spec: &PopupSpec) {
    use smithay_client_toolkit::reexports::protocols::xdg::shell::client::xdg_positioner::ConstraintAdjustment;
    let (ax, ay, aw, ah) = spec.anchor_rect;
    positioner.set_anchor_rect(ax, ay, aw.max(1), ah.max(1));
    positioner.set_size(
        i32::try_from(spec.size.0.max(1)).unwrap_or(1),
        i32::try_from(spec.size.1.max(1)).unwrap_or(1),
    );
    positioner.set_offset(spec.offset.0, spec.offset.1);
    let (anchor, gravity) = placement_to_xdg_positioner(spec.placement);
    positioner.set_anchor(anchor);
    positioner.set_gravity(gravity);
    positioner.set_constraint_adjustment(
        ConstraintAdjustment::FlipX
            | ConstraintAdjustment::FlipY
            | ConstraintAdjustment::SlideX
            | ConstraintAdjustment::SlideY
            | ConstraintAdjustment::ResizeX
            | ConstraintAdjustment::ResizeY,
    );
    if spec.reactive && positioner.version() >= 3 {
        positioner.set_reactive();
    }
}

pub(super) fn placement_to_xdg_positioner(
    placement: crate::ui::OverlayPlacement,
) -> (
    smithay_client_toolkit::reexports::protocols::xdg::shell::client::xdg_positioner::Anchor,
    smithay_client_toolkit::reexports::protocols::xdg::shell::client::xdg_positioner::Gravity,
) {
    use crate::ui::OverlayPlacement;
    use smithay_client_toolkit::reexports::protocols::xdg::shell::client::xdg_positioner::{
        Anchor as PosAnchor, Gravity,
    };
    match placement {
        OverlayPlacement::BottomStart => (PosAnchor::BottomLeft, Gravity::BottomRight),
        OverlayPlacement::BottomCenter => (PosAnchor::Bottom, Gravity::Bottom),
        OverlayPlacement::BottomEnd => (PosAnchor::BottomRight, Gravity::BottomLeft),
        OverlayPlacement::TopStart => (PosAnchor::TopLeft, Gravity::TopRight),
        OverlayPlacement::TopCenter => (PosAnchor::Top, Gravity::Top),
        OverlayPlacement::TopEnd => (PosAnchor::TopRight, Gravity::TopLeft),
        OverlayPlacement::RightStart => (PosAnchor::TopRight, Gravity::BottomRight),
        OverlayPlacement::RightCenter => (PosAnchor::Right, Gravity::Right),
        OverlayPlacement::LeftStart => (PosAnchor::TopLeft, Gravity::BottomLeft),
        OverlayPlacement::LeftCenter => (PosAnchor::Left, Gravity::Left),
    }
}

pub(super) fn rebuffer_host<A: ShellApp>(host: &mut SurfaceHost<A>) {
    let (lw, lh) = host.logical;
    let (bw, bh) = buffer_size(host.logical, host.scale);
    host.buffer = (bw, bh);
    host.window.resize(bw, bh);
    if let Some(vp) = &host.viewport {
        vp.set_destination(
            i32::try_from(lw).unwrap_or(1),
            i32::try_from(lh).unwrap_or(1),
        );
    } else {
        let int_scale = host.scale.round().max(1.0) as i32;
        host.wl_surface().set_buffer_scale(int_scale);
    }
}

/// The buffer, in physical pixels, behind a `logical` surface at `scale`.
fn buffer_size((lw, lh): (u32, u32), scale: f32) -> (u32, u32) {
    (
        (lw as f32 * scale).round().max(1.0) as u32,
        (lh as f32 * scale).round().max(1.0) as u32,
    )
}

/// What an output is called: its `wl_output` name, or one made from its id.
pub(super) fn output_name(info: &smithay_client_toolkit::output::OutputInfo) -> String {
    info.name
        .clone()
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| format!("output-{}", info.id))
}

/// Active mode dimensions oriented to match `logical_size` (swapped for 90°/270° transforms).
fn output_physical_size(info: &smithay_client_toolkit::output::OutputInfo) -> Option<(u32, u32)> {
    let mode = info.modes.iter().find(|m| m.current)?;
    let (mw, mh) = mode.dimensions;
    if mw <= 0 || mh <= 0 {
        return None;
    }
    let (w, h) = (u32::try_from(mw).ok()?, u32::try_from(mh).ok()?);
    let swapped = matches!(
        info.transform,
        wl_output::Transform::_90
            | wl_output::Transform::_270
            | wl_output::Transform::Flipped90
            | wl_output::Transform::Flipped270
    );
    Some(if swapped { (h, w) } else { (w, h) })
}

fn output_logical_size(
    info: &smithay_client_toolkit::output::OutputInfo,
    physical_size: Option<(u32, u32)>,
    scale_factor: i32,
) -> Option<(u32, u32)> {
    info.logical_size
        .and_then(|(w, h)| {
            (w > 0 && h > 0)
                .then_some((u32::try_from(w).unwrap_or(1), u32::try_from(h).unwrap_or(1)))
        })
        .or_else(|| {
            let (pw, ph) = physical_size?;
            let sf = u32::try_from(scale_factor.max(1)).unwrap_or(1);
            Some(((pw / sf).max(1), (ph / sf).max(1)))
        })
}

/// Infer the output's exact Wayland fractional scale (in 1/120th increments)
/// from its oriented physical mode and `xdg_output` logical size before any
/// surface receives `wp_fractional_scale_v1::PreferredScale`.
fn inferred_output_scale(info: &smithay_client_toolkit::output::OutputInfo) -> f32 {
    let physical = output_physical_size(info);
    let logical = info.logical_size.and_then(|(w, h)| {
        (w > 0 && h > 0).then_some((u32::try_from(w).unwrap_or(1), u32::try_from(h).unwrap_or(1)))
    });
    infer_fractional_scale(physical, logical, info.scale_factor)
}

fn infer_fractional_scale(
    physical: Option<(u32, u32)>,
    logical: Option<(u32, u32)>,
    scale_factor: i32,
) -> f32 {
    if let (Some((pw, ph)), Some((lw, lh))) = (physical, logical)
        && lw > 0
        && lh > 0
    {
        let sx = (u64::from(pw) * 120 + u64::from(lw) / 2) / u64::from(lw);
        let sy = (u64::from(ph) * 120 + u64::from(lh) / 2) / u64::from(lh);
        if sx >= 60 && sx.abs_diff(sy) <= 2 {
            let scale_120 = ((sx + sy) / 2).max(60);
            return (scale_120 as f32 / 120.0).max(0.5);
        }
    }
    (scale_factor.max(1)) as f32
}

pub(super) fn set_margin(layer: &LayerSurface, m: SurfaceMargin) {
    layer.set_margin(m.top, m.right, m.bottom, m.left);
}

fn apply_layer_size(layer: &LayerSurface, sizing: SurfaceSize, fallback: (u32, u32)) {
    match sizing {
        SurfaceSize::Stretch => {
            // Anchored edges determine size; 0 tells the compositor to fill.
            layer.set_size(0, 0);
        }
        SurfaceSize::Fixed(w, h) => {
            layer.set_size(w.max(1), h.max(1));
        }
        SurfaceSize::FitContent { .. } => {
            layer.set_size(fallback.0.max(1), fallback.1.max(1));
        }
        SurfaceSize::StableExtent { width, height } => {
            // Allocated once: morph animations never resize the EGL buffer.
            layer.set_size(width.max(1), height.max(1));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::infer_fractional_scale;

    #[test]
    fn infers_exact_fractional_scales_from_physical_and_logical_sizes() {
        assert!(
            (infer_fractional_scale(Some((2880, 1800)), Some((1646, 1029)), 2) - 1.75).abs() < 1e-4
        );
        assert!(
            (infer_fractional_scale(Some((2880, 1800)), Some((1920, 1200)), 2) - 1.5).abs() < 1e-4
        );
        assert!(
            (infer_fractional_scale(Some((2880, 1800)), Some((2304, 1440)), 2) - 1.25).abs() < 1e-4
        );
        assert!(
            (infer_fractional_scale(Some((2880, 1800)), Some((1440, 900)), 2) - 2.0).abs() < 1e-4
        );
        assert!(
            (infer_fractional_scale(Some((1920, 1080)), Some((1920, 1080)), 1) - 1.0).abs() < 1e-4
        );
        assert!((infer_fractional_scale(None, Some((1646, 1029)), 2) - 2.0).abs() < 1e-4);
    }
}
