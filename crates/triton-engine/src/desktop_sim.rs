//! Deterministic multi-surface virtual Wayland compositor (`HeadlessDesktop`).
//!
//! Unlike [`crate::HeadlessSession`] (which renders one surface in isolation),
//! [`HeadlessDesktop`] hosts an entire [`ShellApp`] with all of its concurrent
//! layer-shell, window, popup, and lock surfaces simultaneously:
//!
//! - Exact compositor z-order (`Lock > Popup > Overlay > Top > Window > Bottom > Background`)
//! - Wayland shaped input regions (`SurfaceSpec::shaped_input` + `BuiltFrame::input_rects`)
//!   with click passthrough to lower surfaces and simulated external desktop windows
//! - Wayland implicit pointer grabs across button press/drag/release and cross-surface
//!   `PointerLeave` / `PointerEnter` transitions
//! - Keyboard focus routing (`Exclusive` vs `OnDemand` vs `None`)
//! - Virtual `TimerScheduler` execution, `AppCommand` processing, and surface lingering
//! - Full-desktop composited PNG rendering with optional diagnostic overlays
//!   (surface bounds, input regions, interactive hit-boxes, cursor, and violations)

#![forbid(unsafe_code)]

use std::collections::{HashMap, HashSet};
use std::path::Path;
use std::time::{Duration, Instant};

use crate::anim::Animator;
use crate::audit::Violation;
use crate::error::EngineError;
use crate::gpu::DrawList;
use crate::headless::{
    CompositeLayer, HeadlessRenderer, composite_surfaces, place_surface, write_png,
};
use crate::image::ImageStore;
use crate::platform::outputs::{Outputs, lingers};
use crate::platform::{
    AppCommand, OutputInfo, PopupParent, SessionLockEvent, ShellApp, SurfaceKeyboard, SurfaceKind,
    SurfaceLayer, SurfaceSize, SurfaceSpec, ViewContext,
};
use crate::style::{Rect, Rgba};
use crate::text::TextEngine;
use crate::timer::TimerScheduler;
use crate::ui::{
    BuiltFrame, EngineAction, InputEvent, InteractionState, Key, LayoutTree, Modifiers, NodeKey,
    PointerButton, WidgetStateStore,
};

/// Result of routing a pointer event through the compositor stack.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PointerTarget<Id> {
    /// Delivered to a mounted Triton surface.
    Surface(Id),
    /// Passed through all Triton surfaces to the simulated desktop / external app window behind.
    Desktop,
}

/// Snapshot of one mounted surface inside [`HeadlessDesktop`].
pub struct SimSurface<A: ShellApp> {
    pub id: A::SurfaceId,
    pub spec: SurfaceSpec,
    order: usize,
    pub rect: Rect,
    pub interaction: InteractionState,
    pub widget_state: WidgetStateStore,
    layout: LayoutTree,
    anim: Animator,
    draw_list: DrawList,
    pub frame: BuiltFrame<A::Message>,
    pub retiring: Option<Instant>,
    pub window_focused: bool,
    pub window_fullscreen: bool,
    pub window_maximized: bool,
    scheduled_redraw: Option<Instant>,
    dirty: bool,
}

impl<A: ShellApp> SimSurface<A> {
    fn new(id: A::SurfaceId, spec: SurfaceSpec, order: usize, output_size: (f32, f32)) -> Self {
        let initial_size = match spec.sizing {
            SurfaceSize::Fixed(w, h)
            | SurfaceSize::StableExtent {
                width: w,
                height: h,
            } => (w.max(1) as f32, h.max(1) as f32),
            SurfaceSize::Stretch | SurfaceSize::FitContent { .. } => output_size,
        };
        Self {
            id,
            spec,
            order,
            rect: Rect::new(0.0, 0.0, initial_size.0, initial_size.1),
            interaction: InteractionState::default(),
            widget_state: WidgetStateStore::new(),
            layout: LayoutTree::new(),
            anim: Animator::new(),
            draw_list: DrawList::default(),
            frame: BuiltFrame::default(),
            retiring: None,
            window_focused: false,
            window_fullscreen: false,
            window_maximized: false,
            scheduled_redraw: None,
            dirty: true,
        }
    }

    /// True if `(lx, ly)` in surface-local coordinates hits this surface's input region.
    pub fn accepts_pointer_at(&self, lx: f32, ly: f32) -> bool {
        if self.retiring.is_some() {
            return false;
        }
        if lx < 0.0 || ly < 0.0 || lx > self.rect.w || ly > self.rect.h {
            return false;
        }
        if !self.spec.shaped_input {
            return true;
        }
        self.frame.input_rects.iter().any(|r| {
            lx >= r.rect.x
                && lx <= r.rect.x + r.rect.w
                && ly >= r.rect.y
                && ly <= r.rect.y + r.rect.h
        })
    }

    /// True if this surface is still animating (engine springs, scroll physics, or app anims).
    pub fn is_animating(&self, app: &A, now: Instant) -> bool {
        self.anim.is_animating()
            || self.interaction.is_scroll_animating()
            || app.is_animating(self.id, now)
    }

    /// True if any presence in this surface is still mounted/exiting.
    pub fn has_mounted_presence(&self) -> bool {
        self.anim.has_mounted_presence()
    }
}

/// What diagnostic overlays [`HeadlessDesktop::write_diagnostic_png`] draws on top of the frame.
#[derive(Debug, Clone, Copy)]
pub struct DiagnosticOverlay {
    /// Draw dim blue outlines around every mounted surface rect.
    pub surface_bounds: bool,
    /// Draw cyan outlines around every shaped `input_rects` region.
    pub input_regions: bool,
    /// Draw green outlines around interactive nodes (`hoverable` / `captures_input`).
    pub hit_targets: bool,
    /// Draw yellow outline around the focused node on the focused surface.
    pub focus_ring: bool,
    /// Draw magenta crosshair at the current global pointer position.
    pub pointer: bool,
}

impl Default for DiagnosticOverlay {
    fn default() -> Self {
        Self {
            surface_bounds: true,
            input_regions: true,
            hit_targets: true,
            focus_ring: true,
            pointer: true,
        }
    }
}

/// Optional violation box in global compositor coordinates for diagnostic PNGs.
#[derive(Debug, Clone)]
pub struct AnnotatedBox {
    pub rect: Rect,
    pub label: String,
}

/// Deterministic multi-surface virtual Wayland desktop for driving a real [`ShellApp`].
pub struct HeadlessDesktop<A: ShellApp> {
    output_name: String,
    output_size: (f32, f32),
    scale: f32,
    outputs: Outputs,
    now: Instant,
    reduce_motion: bool,
    text: TextEngine,
    images: ImageStore,
    timers: TimerScheduler<A::Timer>,
    surfaces: HashMap<A::SurfaceId, SimSurface<A>>,
    next_order: usize,
    clipboard: Option<String>,
    pointer_pos: Option<(f32, f32)>,
    pointer_surface: Option<A::SurfaceId>,
    /// Wayland implicit pointer grab: `(grabbed_surface, held_buttons)`.
    pointer_grab: Option<(A::SurfaceId, HashSet<u32>)>,
    keyboard_focus: Option<A::SurfaceId>,
    modifiers: Modifiers,
    locked: bool,
    desktop_clicks: Vec<(f32, f32, PointerButton)>,
    quit_requested: bool,
}

impl<A: ShellApp> HeadlessDesktop<A> {
    /// Create a new virtual desktop with a single output (`"eDP-1"` by default)
    /// and run `app.on_start()` + initial output notification + first render.
    pub fn new(app: &mut A, output_name: impl Into<String>, size: (u32, u32), scale: f32) -> Self {
        let output_name = output_name.into();
        let mut outputs = Outputs::default();
        outputs.replace(vec![OutputInfo::new(output_name.clone(), size)]);
        let mut desktop = Self {
            output_name,
            output_size: (size.0.max(1) as f32, size.1.max(1) as f32),
            scale: scale.max(0.5),
            outputs,
            now: Instant::now(),
            reduce_motion: false,
            text: TextEngine::new(),
            images: ImageStore::new(),
            timers: TimerScheduler::new(),
            surfaces: HashMap::new(),
            next_order: 0,
            clipboard: None,
            pointer_pos: None,
            pointer_surface: None,
            pointer_grab: None,
            keyboard_focus: None,
            modifiers: Modifiers::default(),
            locked: false,
            desktop_clicks: Vec::new(),
            quit_requested: false,
        };
        let cmds = app.on_start(desktop.now);
        desktop.apply_commands(app, cmds);
        let out_cmds = app.on_outputs_changed(desktop.outputs.list(), desktop.now);
        desktop.apply_commands(app, out_cmds);
        desktop.reconcile_and_render(app);
        desktop
    }

    pub fn now(&self) -> Instant {
        self.now
    }

    pub fn output_size(&self) -> (f32, f32) {
        self.output_size
    }

    pub fn scale(&self) -> f32 {
        self.scale
    }

    pub fn set_reduce_motion(&mut self, enabled: bool) {
        self.reduce_motion = enabled;
    }

    pub fn reduce_motion(&self) -> bool {
        self.reduce_motion
    }

    pub fn pointer_pos(&self) -> Option<(f32, f32)> {
        self.pointer_pos
    }

    pub fn pointer_surface(&self) -> Option<A::SurfaceId> {
        self.pointer_surface
    }

    pub fn pointer_grab_surface(&self) -> Option<A::SurfaceId> {
        self.pointer_grab.as_ref().map(|(id, _)| *id)
    }

    pub fn keyboard_focus(&self) -> Option<A::SurfaceId> {
        self.keyboard_focus
    }

    pub fn clipboard(&self) -> Option<&str> {
        self.clipboard.as_deref()
    }

    pub fn set_clipboard(&mut self, text: impl Into<String>) {
        self.clipboard = Some(text.into());
    }

    pub fn desktop_clicks(&self) -> &[(f32, f32, PointerButton)] {
        &self.desktop_clicks
    }

    pub fn clear_desktop_clicks(&mut self) {
        self.desktop_clicks.clear();
    }

    pub fn quit_requested(&self) -> bool {
        self.quit_requested
    }

    pub fn surface(&self, id: A::SurfaceId) -> Option<&SimSurface<A>> {
        self.surfaces.get(&id)
    }

    pub fn surfaces(&self) -> &HashMap<A::SurfaceId, SimSurface<A>> {
        &self.surfaces
    }

    pub fn images(&self) -> &ImageStore {
        &self.images
    }

    /// Resize the virtual output and notify `app.on_outputs_changed`.
    pub fn resize_output(&mut self, app: &mut A, size: (u32, u32), scale: f32) {
        self.output_size = (size.0.max(1) as f32, size.1.max(1) as f32);
        self.scale = scale.max(0.5);
        let mut info = OutputInfo::new(self.output_name.clone(), size);
        info.scale_factor = self.scale.ceil().max(1.0) as i32;
        if self.outputs.upsert(info) {
            let cmds = app.on_outputs_changed(self.outputs.list(), self.now);
            self.apply_commands(app, cmds);
        }
        for s in self.surfaces.values_mut() {
            s.dirty = true;
        }
        self.reconcile_and_render(app);
    }

    /// Mounted surface IDs ordered top-to-bottom in compositor stacking order.
    pub fn z_order_top_to_bottom(&self) -> Vec<A::SurfaceId> {
        let mut ids: Vec<(i32, usize, A::SurfaceId)> = self
            .surfaces
            .values()
            .map(|s| (stack_rank(&s.spec), s.order, s.id))
            .collect();
        ids.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| b.1.cmp(&a.1)));
        ids.into_iter().map(|(_, _, id)| id).collect()
    }

    /// Mounted surface IDs ordered bottom-to-top (painter's order for compositing).
    pub fn z_order_bottom_to_top(&self) -> Vec<A::SurfaceId> {
        let mut ids = self.z_order_top_to_bottom();
        ids.reverse();
        ids
    }

    /// Resolve which surface receives pointer input at global output coordinates `(gx, gy)`,
    /// returning `(surface_id, (local_x, local_y))`.
    pub fn surface_at(&self, gx: f32, gy: f32) -> Option<(A::SurfaceId, (f32, f32))> {
        for id in self.z_order_top_to_bottom() {
            let s = &self.surfaces[&id];
            let lx = gx - s.rect.x;
            let ly = gy - s.rect.y;
            if s.accepts_pointer_at(lx, ly) {
                return Some((id, (lx, ly)));
            }
        }
        None
    }

    /// Global center coordinates of a keyed node on `id`, if present in its last frame.
    pub fn node_center_global(&self, id: A::SurfaceId, key: NodeKey) -> Option<(f32, f32)> {
        let s = self.surfaces.get(&id)?;
        let node = s.frame.nodes.iter().find(|n| n.key == Some(key))?;
        if node.rect.w <= 0.0 || node.rect.h <= 0.0 {
            return None;
        }
        Some((
            s.rect.x + node.rect.x + node.rect.w * 0.5,
            s.rect.y + node.rect.y + node.rect.h * 0.5,
        ))
    }

    /// All visible interactive nodes across all non-retiring surfaces with their global rects.
    pub fn interactive_targets_global(&self) -> Vec<(A::SurfaceId, Option<NodeKey>, Rect)> {
        let mut out = Vec::new();
        for id in self.z_order_top_to_bottom() {
            let s = &self.surfaces[&id];
            if s.retiring.is_some() {
                continue;
            }
            for node in &s.frame.nodes {
                if (node.flags.hoverable || node.flags.captures_input)
                    && node.opacity > 0.0
                    && node.rect.w > 0.0
                    && node.rect.h > 0.0
                {
                    let r = node.rect;
                    let visible = match node.clip {
                        Some(c) => {
                            let ix = (r.x + r.w).min(c.x + c.w) - r.x.max(c.x);
                            let iy = (r.y + r.h).min(c.y + c.h) - r.y.max(c.y);
                            ix > 0.5 && iy > 0.5
                        }
                        None => true,
                    };
                    if visible {
                        out.push((
                            id,
                            node.key,
                            Rect::new(s.rect.x + r.x, s.rect.y + r.y, r.w, r.h),
                        ));
                    }
                }
            }
        }
        out
    }

    /// Move the pointer to global output coordinates `(gx, gy)`.
    pub fn pointer_move(&mut self, app: &mut A, gx: f32, gy: f32) -> PointerTarget<A::SurfaceId> {
        self.pointer_pos = Some((gx, gy));

        if let Some((grab_id, _)) = &self.pointer_grab {
            let grab_id = *grab_id;
            if let Some(s) = self.surfaces.get(&grab_id) {
                let (lx, ly) = (gx - s.rect.x, gy - s.rect.y);
                self.dispatch_to_surface(app, grab_id, &InputEvent::PointerMove { x: lx, y: ly });
                self.reconcile_and_render(app);
                return PointerTarget::Surface(grab_id);
            }
            self.pointer_grab = None;
        }

        let target = self.surface_at(gx, gy);
        let new_id = target.map(|(id, _)| id);

        if self.pointer_surface != new_id {
            if let Some(old_id) = self.pointer_surface.take()
                && self.surfaces.contains_key(&old_id)
            {
                self.dispatch_to_surface(app, old_id, &InputEvent::PointerLeave);
                let cmds = app.on_pointer_leave(old_id, self.now);
                self.apply_commands(app, cmds);
            }
            self.pointer_surface = new_id;
            if let Some((id, (lx, ly))) = target {
                let cmds = app.on_pointer_enter(id, (lx, ly), self.now);
                self.apply_commands(app, cmds);
                self.dispatch_to_surface(app, id, &InputEvent::PointerMove { x: lx, y: ly });
            }
        } else if let Some((id, (lx, ly))) = target {
            self.dispatch_to_surface(app, id, &InputEvent::PointerMove { x: lx, y: ly });
        }

        self.reconcile_and_render(app);
        match new_id {
            Some(id) => PointerTarget::Surface(id),
            None => PointerTarget::Desktop,
        }
    }

    /// Press a pointer button at the current pointer position (or move first if `pos` is given).
    pub fn pointer_down(
        &mut self,
        app: &mut A,
        pos: Option<(f32, f32)>,
        button: PointerButton,
    ) -> PointerTarget<A::SurfaceId> {
        if let Some((gx, gy)) = pos {
            self.pointer_move(app, gx, gy);
        }
        let Some((gx, gy)) = self.pointer_pos else {
            return PointerTarget::Desktop;
        };
        let code = button_code(button);

        let target = if let Some((grab_id, buttons)) = &mut self.pointer_grab {
            buttons.insert(code);
            let id = *grab_id;
            self.surfaces
                .get(&id)
                .map(|s| (id, (gx - s.rect.x, gy - s.rect.y)))
        } else if let Some((id, local)) = self.surface_at(gx, gy) {
            let mut buttons = HashSet::new();
            buttons.insert(code);
            self.pointer_grab = Some((id, buttons));
            self.maybe_focus_on_click(id);
            Some((id, local))
        } else {
            None
        };

        let out = match target {
            Some((id, (lx, ly))) => {
                self.dispatch_to_surface(
                    app,
                    id,
                    &InputEvent::PointerDown {
                        x: lx,
                        y: ly,
                        button: code,
                    },
                );
                PointerTarget::Surface(id)
            }
            None => PointerTarget::Desktop,
        };
        self.reconcile_and_render(app);
        out
    }

    /// Release a pointer button at the current pointer position (or move first if `pos` is given).
    pub fn pointer_up(
        &mut self,
        app: &mut A,
        pos: Option<(f32, f32)>,
        button: PointerButton,
    ) -> PointerTarget<A::SurfaceId> {
        if let Some((gx, gy)) = pos {
            self.pointer_move(app, gx, gy);
        }
        let Some((gx, gy)) = self.pointer_pos else {
            return PointerTarget::Desktop;
        };
        let code = button_code(button);

        let grab_info = self.pointer_grab.as_mut().map(|(id, buttons)| {
            buttons.remove(&code);
            (*id, buttons.is_empty())
        });

        if let Some((grab_id, empty)) = grab_info {
            if empty {
                self.pointer_grab = None;
            }
            if let Some(s) = self.surfaces.get(&grab_id) {
                let (lx, ly) = (gx - s.rect.x, gy - s.rect.y);
                self.dispatch_to_surface(
                    app,
                    grab_id,
                    &InputEvent::PointerUp {
                        x: lx,
                        y: ly,
                        button: code,
                    },
                );
            }
            self.reconcile_and_render(app);
            // After releasing the last held button, reconcile pointer enter/leave if
            // the pointer moved off the grabbed surface during the drag.
            if empty {
                let _ = self.pointer_move(app, gx, gy);
            }
            PointerTarget::Surface(grab_id)
        } else {
            self.desktop_clicks.push((gx, gy, button));
            PointerTarget::Desktop
        }
    }

    /// Move to `(gx, gy)`, press `button`, and release `button`.
    pub fn pointer_click(
        &mut self,
        app: &mut A,
        gx: f32,
        gy: f32,
        button: PointerButton,
    ) -> PointerTarget<A::SurfaceId> {
        let target = self.pointer_down(app, Some((gx, gy)), button);
        let _ = self.pointer_up(app, None, button);
        target
    }

    /// Scroll wheel vertically (`delta_y`: positive scrolls content up / down the list).
    pub fn pointer_scroll(
        &mut self,
        app: &mut A,
        pos: Option<(f32, f32)>,
        delta_y: f32,
    ) -> PointerTarget<A::SurfaceId> {
        if let Some((gx, gy)) = pos {
            self.pointer_move(app, gx, gy);
        }
        let Some((gx, gy)) = self.pointer_pos else {
            return PointerTarget::Desktop;
        };
        let target = self
            .pointer_grab
            .as_ref()
            .and_then(|(id, _)| {
                self.surfaces
                    .get(id)
                    .map(|s| (*id, (gx - s.rect.x, gy - s.rect.y)))
            })
            .or_else(|| self.surface_at(gx, gy));
        let out = match target {
            Some((id, (lx, ly))) => {
                self.dispatch_to_surface(
                    app,
                    id,
                    &InputEvent::Scroll {
                        x: lx,
                        y: ly,
                        delta_y,
                    },
                );
                PointerTarget::Surface(id)
            }
            None => PointerTarget::Desktop,
        };
        self.reconcile_and_render(app);
        out
    }

    /// Simulate the pointer leaving the entire output (e.g. moving to another monitor).
    pub fn pointer_leave_output(&mut self, app: &mut A) {
        self.pointer_pos = None;
        if let Some(old_id) = self.pointer_surface.take()
            && self.surfaces.contains_key(&old_id)
        {
            self.dispatch_to_surface(app, old_id, &InputEvent::PointerLeave);
            let cmds = app.on_pointer_leave(old_id, self.now);
            self.apply_commands(app, cmds);
        }
        self.reconcile_and_render(app);
    }

    /// Deliver a key press (`KeyDown`) to the currently keyboard-focused surface.
    pub fn key_down(
        &mut self,
        app: &mut A,
        key: Key,
        utf8: Option<String>,
        modifiers: Modifiers,
    ) -> Option<A::SurfaceId> {
        self.modifiers = modifiers;
        self.refresh_keyboard_focus();
        let target = self.keyboard_focus?;
        self.dispatch_to_surface(
            app,
            target,
            &InputEvent::KeyDown {
                key,
                utf8,
                modifiers,
            },
        );
        self.reconcile_and_render(app);
        Some(target)
    }

    /// Deliver a key release (`KeyUp`) to the currently keyboard-focused surface.
    pub fn key_up(&mut self, app: &mut A, key: Key, modifiers: Modifiers) -> Option<A::SurfaceId> {
        self.modifiers = modifiers;
        self.refresh_keyboard_focus();
        let target = self.keyboard_focus?;
        self.dispatch_to_surface(app, target, &InputEvent::KeyUp { key, modifiers });
        self.reconcile_and_render(app);
        Some(target)
    }

    /// Type a UTF-8 string into the currently keyboard-focused surface.
    pub fn type_text(&mut self, app: &mut A, text: &str) {
        for ch in text.chars() {
            let _ = self.key_down(
                app,
                Key::Char(ch),
                Some(ch.to_string()),
                Modifiers::default(),
            );
            let _ = self.key_up(app, Key::Char(ch), Modifiers::default());
        }
    }

    /// Advance the virtual clock by `dt`, firing timers at their deadlines and stepping animations.
    pub fn advance(&mut self, app: &mut A, dt: Duration) {
        let target = self.now + dt;
        let frame_step = Duration::from_millis(16);
        while self.now < target {
            let next_timer = self.timers.next_deadline();
            let next_tick = (self.now + frame_step).min(target);
            let step_to = match next_timer {
                Some(deadline) if deadline <= next_tick => deadline.max(self.now),
                _ => next_tick,
            };
            self.now = step_to;

            let expired = self.timers.poll_expired(self.now);
            for tag in expired {
                let cmds = app.on_timer(tag, self.now);
                self.apply_commands(app, cmds);
            }

            // Fire any widget-scheduled redraws whose deadline passed.
            for s in self.surfaces.values_mut() {
                if s.scheduled_redraw.is_some_and(|at| at <= self.now) {
                    s.scheduled_redraw = None;
                    s.dirty = true;
                }
            }

            self.reconcile_and_render(app);

            if step_to == target {
                break;
            }
        }
    }

    /// Step virtual time in 16ms increments until all animations settle or `max_ms` elapses.
    /// Returns `true` if every surface reached a calm (non-animating) state.
    pub fn settle(&mut self, app: &mut A, max_ms: u64) -> bool {
        let mut elapsed = 0u64;
        while elapsed < max_ms {
            let any_anim = self
                .surfaces
                .values()
                .any(|s| s.is_animating(app, self.now) || s.retiring.is_some());
            if !any_anim {
                return true;
            }
            self.advance(app, Duration::from_millis(16));
            elapsed += 16;
        }
        !self
            .surfaces
            .values()
            .any(|s| s.is_animating(app, self.now) || s.retiring.is_some())
    }

    /// Synchronize mounted surfaces with `app.surfaces()`, process linger/removals,
    /// refresh keyboard focus, and render all surfaces.
    pub fn reconcile_and_render(&mut self, app: &mut A) {
        app.sync_images(&mut self.images);
        let declared = app.surfaces();
        let wanted_ids: HashSet<A::SurfaceId> = declared.iter().map(|(id, _)| *id).collect();

        // Update or add declared surfaces.
        let mut has_lock = false;
        for (id, spec) in declared {
            if spec.kind == SurfaceKind::Lock {
                has_lock = true;
            }
            match self.surfaces.get_mut(&id) {
                Some(existing) => {
                    if existing.spec != spec || existing.retiring.is_some() {
                        existing.spec = spec;
                        existing.retiring = None;
                        existing.dirty = true;
                    }
                }
                None => {
                    let order = self.next_order;
                    self.next_order += 1;
                    let surface = SimSurface::new(id, spec, order, self.output_size);
                    self.surfaces.insert(id, surface);
                }
            }
        }

        // Session lock notification lifecycle.
        if has_lock && !self.locked {
            self.locked = true;
            let cmds = app.on_session_lock(SessionLockEvent::Locked, self.now);
            self.apply_commands(app, cmds);
        }

        // Handle removed surfaces (retire if lingering, else destroy) in
        // deterministic creation order so replay never depends on HashMap order.
        let mut existing_ids: Vec<(usize, A::SurfaceId)> =
            self.surfaces.values().map(|s| (s.order, s.id)).collect();
        existing_ids.sort_by_key(|(order, _)| *order);
        let mut destroyed = Vec::new();
        for (_, id) in existing_ids {
            if wanted_ids.contains(&id) {
                continue;
            }
            let should_destroy = {
                let Some(s) = self.surfaces.get_mut(&id) else {
                    continue;
                };
                let since = *s.retiring.get_or_insert(self.now);
                let exit_playing = s.has_mounted_presence() || s.is_animating(app, self.now);
                !lingers(&s.spec, true, exit_playing, since, self.now)
            };
            if should_destroy {
                destroyed.push(id);
            }
        }

        for id in destroyed {
            self.surfaces.remove(&id);
            if self.pointer_surface == Some(id) {
                self.pointer_surface = None;
            }
            if self
                .pointer_grab
                .as_ref()
                .is_some_and(|(gid, _)| *gid == id)
            {
                self.pointer_grab = None;
            }
            if self.keyboard_focus == Some(id) {
                self.keyboard_focus = None;
            }
            let cmds = app.on_surface_removed(id, self.now);
            self.apply_commands(app, cmds);
        }

        if self.locked
            && !self
                .surfaces
                .values()
                .any(|s| s.spec.kind == SurfaceKind::Lock)
        {
            self.locked = false;
            let cmds = app.on_session_lock(SessionLockEvent::Unlocked, self.now);
            self.apply_commands(app, cmds);
        }

        self.refresh_keyboard_focus();

        // Render all surfaces (order matters for Popup parent rects: non-popups first).
        let mut render_order: Vec<A::SurfaceId> = self.surfaces.keys().copied().collect();
        render_order.sort_by_key(|id| {
            let s = &self.surfaces[id];
            (matches!(s.spec.kind, SurfaceKind::Popup(_)), s.order)
        });

        for id in render_order {
            self.render_one(app, id);
        }
    }

    fn render_one(&mut self, app: &mut A, id: A::SurfaceId) {
        app.sync_images(&mut self.images);
        let parent_rect = self.surfaces.get(&id).and_then(|s| match &s.spec.kind {
            SurfaceKind::Popup(p) => self.resolve_popup_parent(&p.parent),
            _ => None,
        });

        let Some(s) = self.surfaces.get_mut(&id) else {
            return;
        };
        let current_size = match s.spec.sizing {
            SurfaceSize::Fixed(w, h)
            | SurfaceSize::StableExtent {
                width: w,
                height: h,
            } => {
                let mut sz = (w.max(1) as f32, h.max(1) as f32);
                if matches!(s.spec.kind, SurfaceKind::Window(_)) {
                    // Wayland compositors configure xdg_toplevel windows to fit
                    // within the output (e.g. tiled or constrained screens).
                    sz.0 = sz.0.min(self.output_size.0.max(1.0));
                    sz.1 = sz.1.min(self.output_size.1.max(1.0));
                }
                sz
            }
            SurfaceSize::Stretch | SurfaceSize::FitContent { .. } => self.output_size,
        };
        let avail = if matches!(s.spec.kind, SurfaceKind::Window(_)) {
            (Some(current_size.0), Some(current_size.1))
        } else {
            s.spec.sizing.avail(current_size)
        };
        let adopt_content_size = matches!(s.spec.sizing, SurfaceSize::FitContent { .. });

        self.text.begin_frame();
        s.anim.begin_frame(self.now, self.reduce_motion);
        let _ = s
            .interaction
            .step_scroll_physics(self.now, self.reduce_motion);
        s.widget_state.begin_frame();

        let logical_size = (
            avail.0.unwrap_or(current_size.0).round().max(1.0) as u32,
            avail.1.unwrap_or(current_size.1).round().max(1.0) as u32,
        );
        let window_focused = self.keyboard_focus == Some(id);
        s.window_focused = window_focused;

        let mut ctx = ViewContext {
            now: self.now,
            logical_size,
            scale: self.scale,
            window_focused,
            window_tiled: false,
            window_fullscreen: s.window_fullscreen,
            window_maximized: s.window_maximized,
            interaction: &s.interaction,
            state: &mut s.widget_state,
            scope: None,
            text: &mut self.text,
            anim: &mut s.anim,
            images: &self.images,
        };
        let elem = app.view(id, &mut ctx);
        s.frame = s
            .layout
            .layout_and_paint(elem, avail, &mut ctx, &mut s.draw_list);
        s.anim.end_frame();
        s.widget_state.end_frame_with_mounted(&s.frame.mounted_keys);
        if let Some(at) = s.widget_state.take_scheduled_redraw() {
            s.scheduled_redraw = Some(match s.scheduled_redraw {
                Some(prev) => prev.min(at),
                None => at,
            });
        }
        let _ = s.frame.commit_scroll(&mut s.interaction);
        let _ = s.frame.sync_focus(&mut s.interaction);
        if let Some((px, py)) = s.interaction.pointer_pos {
            s.interaction.cursor = s.frame.cursor_at(px, py);
        }

        let resolved_size = if adopt_content_size {
            (
                s.frame.content_size.0.ceil().max(1.0),
                s.frame.content_size.1.ceil().max(1.0),
            )
        } else {
            current_size
        };

        s.rect = match &s.spec.kind {
            SurfaceKind::Layer => place_surface(&s.spec, resolved_size, self.output_size),
            SurfaceKind::Lock => Rect::new(0.0, 0.0, self.output_size.0, self.output_size.1),
            SurfaceKind::Window(_) => Rect::new(
                ((self.output_size.0 - resolved_size.0) * 0.5).max(0.0),
                ((self.output_size.1 - resolved_size.1) * 0.5).max(0.0),
                resolved_size.0,
                resolved_size.1,
            ),
            SurfaceKind::Popup(popup) => {
                let base = parent_rect.unwrap_or(Rect::new(
                    0.0,
                    0.0,
                    self.output_size.0,
                    self.output_size.1,
                ));
                let ax = base.x + popup.anchor_rect.0 as f32 + popup.offset.0 as f32;
                let ay = base.y
                    + popup.anchor_rect.1 as f32
                    + popup.anchor_rect.3 as f32
                    + popup.offset.1 as f32;
                let x = ax.clamp(0.0, (self.output_size.0 - resolved_size.0).max(0.0));
                let y = ay.clamp(0.0, (self.output_size.1 - resolved_size.1).max(0.0));
                Rect::new(x, y, resolved_size.0, resolved_size.1)
            }
        };

        app.on_layout(id, &s.frame, self.scale, self.now);
        s.dirty = false;
    }

    fn resolve_popup_parent(&self, parent: &PopupParent) -> Option<Rect> {
        match parent {
            PopupParent::Focused => self
                .keyboard_focus
                .and_then(|id| self.surfaces.get(&id))
                .map(|s| s.rect),
            PopupParent::Namespace(ns) => self
                .surfaces
                .values()
                .find(|s| s.spec.namespace == *ns)
                .map(|s| s.rect),
        }
    }

    fn maybe_focus_on_click(&mut self, id: A::SurfaceId) {
        if let Some(s) = self.surfaces.get(&id)
            && matches!(
                s.spec.keyboard,
                SurfaceKeyboard::OnDemand | SurfaceKeyboard::Exclusive
            )
        {
            self.keyboard_focus = Some(id);
        }
    }

    fn refresh_keyboard_focus(&mut self) {
        // Exclusive surfaces (Lock, Overlay/Top with Exclusive keyboard) always take focus.
        let exclusive = self.z_order_top_to_bottom().into_iter().find(|id| {
            let s = &self.surfaces[id];
            s.retiring.is_none()
                && (s.spec.kind == SurfaceKind::Lock
                    || s.spec.keyboard == SurfaceKeyboard::Exclusive)
        });
        if let Some(id) = exclusive {
            self.keyboard_focus = Some(id);
            return;
        }
        // Keep current focus if still mounted, non-retiring, and accepts keyboard.
        if let Some(cur) = self.keyboard_focus
            && let Some(s) = self.surfaces.get(&cur)
            && s.retiring.is_none()
            && s.spec.keyboard != SurfaceKeyboard::None
        {
            return;
        }
        // Otherwise pick the topmost Window or OnDemand surface.
        self.keyboard_focus = self.z_order_top_to_bottom().into_iter().find(|id| {
            let s = &self.surfaces[id];
            s.retiring.is_none() && s.spec.keyboard == SurfaceKeyboard::OnDemand
        });
    }

    fn dispatch_to_surface(&mut self, app: &mut A, id: A::SurfaceId, event: &InputEvent) {
        let Some(s) = self.surfaces.get_mut(&id) else {
            return;
        };
        let res = s.frame.dispatch_event_with_state_at(
            event,
            &mut s.interaction,
            &mut s.widget_state,
            self.now,
        );
        let mut messages = res.messages;
        let mut requested_paste = false;
        let mut close_requested = false;
        for action in res.actions {
            match action {
                EngineAction::CopyClipboard(text) => {
                    self.clipboard = Some(text);
                }
                EngineAction::RequestPaste => {
                    requested_paste = true;
                }
                EngineAction::SetFocus(key) => {
                    s.interaction.focused = key;
                    s.frame.sync_focused_path(&mut s.interaction);
                }
                EngineAction::ScrollIntoView(key) => {
                    s.interaction.request_scroll_into_view(key);
                }
                EngineAction::ToggleMaximized => {
                    s.window_maximized = !s.window_maximized;
                }
                EngineAction::ToggleFullscreen => {
                    s.window_fullscreen = !s.window_fullscreen;
                }
                EngineAction::CloseWindow => {
                    close_requested = true;
                }
                EngineAction::ScheduleRedraw(delay) => {
                    let at = self.now + delay;
                    s.scheduled_redraw = Some(match s.scheduled_redraw {
                        Some(prev) => prev.min(at),
                        None => at,
                    });
                }
                EngineAction::ShowWindowMenu(..)
                | EngineAction::StartWindowMove
                | EngineAction::StartWindowResize(_)
                | EngineAction::MinimizeWindow => {}
            }
        }
        if requested_paste && let Some(clip) = self.clipboard.clone() {
            let paste_res = s.frame.dispatch_event_with_state_at(
                &InputEvent::Paste(clip),
                &mut s.interaction,
                &mut s.widget_state,
                self.now,
            );
            messages.extend(paste_res.messages);
        }
        s.dirty = true;

        for msg in messages {
            let cmds = app.update(id, msg, self.now);
            self.apply_commands(app, cmds);
        }
        if close_requested {
            let cmds = app.on_close_requested(id, self.now);
            self.apply_commands(app, cmds);
        }
    }

    /// Execute a batch of [`AppCommand`]s returned by `app`.
    pub fn apply_commands(&mut self, app: &mut A, cmds: Vec<AppCommand<A::SurfaceId, A::Timer>>) {
        for cmd in cmds {
            match cmd {
                AppCommand::Redraw(id) => {
                    if let Some(s) = self.surfaces.get_mut(&id) {
                        s.dirty = true;
                    }
                }
                AppCommand::RedrawAll => {
                    for s in self.surfaces.values_mut() {
                        s.dirty = true;
                    }
                }
                AppCommand::Focus(id, key) => {
                    if let Some(s) = self.surfaces.get_mut(&id) {
                        s.interaction.focused = Some(key);
                        s.frame.sync_focused_path(&mut s.interaction);
                        s.dirty = true;
                    }
                }
                AppCommand::ScrollIntoView(id, key) => {
                    if let Some(s) = self.surfaces.get_mut(&id) {
                        s.interaction.request_scroll_into_view(key);
                        s.dirty = true;
                    }
                }
                AppCommand::ScrollIntoViewAligned(id, key, align) => {
                    if let Some(s) = self.surfaces.get_mut(&id) {
                        s.interaction.request_scroll_into_view_aligned(key, align);
                        s.dirty = true;
                    }
                }
                AppCommand::ScheduleTimer { tag, delay } => {
                    self.timers.schedule(tag, delay, self.now);
                }
                AppCommand::CancelTimer(tag) => {
                    self.timers.cancel(tag);
                }
                AppCommand::PauseTimer(tag) => {
                    self.timers.pause(tag, self.now);
                }
                AppCommand::ResumeTimer(tag) => {
                    self.timers.resume(tag, self.now);
                }
                AppCommand::SetReduceMotion(enabled) => {
                    self.reduce_motion = enabled;
                }
                AppCommand::CopyClipboard(text) => {
                    self.clipboard = Some(text);
                }
                AppCommand::RequestClipboardPaste(id) => {
                    if let Some(clip) = self.clipboard.clone() {
                        self.dispatch_to_surface(app, id, &InputEvent::Paste(clip));
                    }
                }
                AppCommand::SetPrimarySelection(_)
                | AppCommand::RequestPrimaryPaste(_)
                | AppCommand::SetIdleInhibit(_) => {}
                AppCommand::RequestActivation(req) => {
                    let cmds =
                        app.on_activation_token(req, Some(format!("sim-token-{req}")), self.now);
                    self.apply_commands(app, cmds);
                }
                AppCommand::ActivateSurface { id, .. } => {
                    self.maybe_focus_on_click(id);
                }
                AppCommand::SetFullscreen(id, on) => {
                    if let Some(s) = self.surfaces.get_mut(&id) {
                        s.window_fullscreen = on;
                        s.dirty = true;
                    }
                }
                AppCommand::SetMaximized(id, on) => {
                    if let Some(s) = self.surfaces.get_mut(&id) {
                        s.window_maximized = on;
                        s.dirty = true;
                    }
                }
                AppCommand::Quit => {
                    self.quit_requested = true;
                }
                AppCommand::RecordShortcut(_)
                | AppCommand::SetInputGrab(_)
                | AppCommand::MinimizeWindow(_)
                | AppCommand::StartWindowMove(_) => {}
            }
        }
    }

    /// Render the entire composited desktop (all surfaces bottom-to-top) to straight RGBA8 pixels.
    pub fn render_composite_rgba(
        &mut self,
        renderer: &mut HeadlessRenderer,
        backdrop: Rgba,
    ) -> Result<(u32, u32, Vec<u8>), EngineError> {
        let order = self.z_order_bottom_to_top();
        struct RenderedSurface {
            at: (f32, f32),
            w: u32,
            h: u32,
            rgba: Vec<u8>,
        }
        let mut rendered: Vec<RenderedSurface> = Vec::with_capacity(order.len());
        for id in order {
            let s = &self.surfaces[&id];
            if s.rect.w < 1.0 || s.rect.h < 1.0 {
                continue;
            }
            let (w, h, rgba) = renderer.render_draw_list(
                (s.rect.w, s.rect.h),
                self.scale,
                &s.draw_list,
                &mut self.text,
                &mut self.images,
                Rgba::TRANSPARENT,
            )?;
            rendered.push(RenderedSurface {
                at: (s.rect.x, s.rect.y),
                w,
                h,
                rgba,
            });
        }
        let layers: Vec<CompositeLayer<'_>> = rendered
            .iter()
            .map(|r| CompositeLayer {
                at: r.at,
                size: (r.w, r.h),
                rgba: &r.rgba,
            })
            .collect();
        Ok(composite_surfaces(
            self.output_size,
            self.scale,
            backdrop,
            &layers,
        ))
    }

    /// Render the composited desktop with diagnostic overlays (surface bounds, input regions,
    /// hit targets, focus ring, pointer crosshair, and violation highlights) and write to PNG.
    pub fn write_diagnostic_png(
        &mut self,
        renderer: &mut HeadlessRenderer,
        path: impl AsRef<Path>,
        backdrop: Rgba,
        overlay: DiagnosticOverlay,
        annotations: &[AnnotatedBox],
    ) -> Result<(), EngineError> {
        let (w, h, mut rgba) = self.render_composite_rgba(renderer, backdrop)?;
        let scale = self.scale;

        if overlay.surface_bounds {
            for id in self.z_order_bottom_to_top() {
                let r = self.surfaces[&id].rect;
                draw_rect_outline(&mut rgba, w, h, r, scale, [80, 160, 255, 180], 1);
            }
        }
        if overlay.input_regions {
            for id in self.z_order_bottom_to_top() {
                let s = &self.surfaces[&id];
                if s.spec.shaped_input {
                    for ir in &s.frame.input_rects {
                        let g = Rect::new(
                            s.rect.x + ir.rect.x,
                            s.rect.y + ir.rect.y,
                            ir.rect.w,
                            ir.rect.h,
                        );
                        draw_rect_outline(&mut rgba, w, h, g, scale, [0, 235, 255, 200], 1);
                    }
                }
            }
        }
        if overlay.hit_targets {
            for (_, _, g) in self.interactive_targets_global() {
                draw_rect_outline(&mut rgba, w, h, g, scale, [60, 230, 120, 170], 1);
            }
        }
        if overlay.focus_ring
            && let Some(fid) = self.keyboard_focus
            && let Some(s) = self.surfaces.get(&fid)
            && let Some(fkey) = s.interaction.focused
            && let Some(node) = s.frame.nodes.iter().find(|n| n.key == Some(fkey))
        {
            let g = Rect::new(
                s.rect.x + node.rect.x,
                s.rect.y + node.rect.y,
                node.rect.w,
                node.rect.h,
            );
            draw_rect_outline(&mut rgba, w, h, g, scale, [255, 220, 40, 240], 2);
        }
        if overlay.pointer
            && let Some((px, py)) = self.pointer_pos
        {
            let held = self.pointer_grab.is_some();
            let color = if held {
                [255, 60, 200, 255]
            } else {
                [255, 120, 240, 235]
            };
            draw_crosshair(
                &mut rgba,
                w,
                h,
                px * scale,
                py * scale,
                color,
                if held { 10 } else { 7 },
            );
        }
        for ann in annotations {
            draw_rect_fill(&mut rgba, w, h, ann.rect, scale, [255, 40, 60, 55]);
            draw_rect_outline(&mut rgba, w, h, ann.rect, scale, [255, 40, 60, 255], 2);
        }

        write_png(path, w, h, &rgba)
    }

    /// Run universal desktop-wide behavioral & geometry invariants across all mounted surfaces.
    pub fn check_desktop_invariants(&self) -> Vec<Violation> {
        let mut out = Vec::new();
        for id in self.z_order_top_to_bottom() {
            let s = &self.surfaces[&id];
            if s.retiring.is_some() {
                continue;
            }
            // 1. Existing per-surface frame physics laws (bounds, hit targets, text overlap).
            //    Skip hit-target sizing while a surface is actively scaling in/out
            //    (`s.anim.is_animating()`) so transient enter-scale frames (e.g. 0.96×)
            //    don't masquerade as cramped controls.
            for mut v in crate::audit::check_bounds(&s.frame, s.rect.w) {
                v.message = format!("surface {:?} ({}): {}", id, s.spec.namespace, v.message);
                out.push(v);
            }
            if !s.anim.is_animating() {
                for mut v in crate::audit::check_text_overlap(&s.frame) {
                    v.message = format!("surface {:?} ({}): {}", id, s.spec.namespace, v.message);
                    out.push(v);
                }
                for mut v in crate::audit::check_hit_targets(&s.frame) {
                    v.message = format!("surface {:?} ({}): {}", id, s.spec.namespace, v.message);
                    out.push(v);
                }
            }

            // 2. Shaped-input reachability law: every visible interactive node on a shaped-input
            //    surface must have the center of its visible clipped rect inside `input_rects`,
            //    otherwise clicks on it pass straight through to windows underneath!
            if s.spec.shaped_input {
                for node in &s.frame.nodes {
                    if node.key.is_none()
                        || !(node.flags.hoverable || node.flags.captures_input)
                        || node.opacity <= 0.0
                        || node.rect.w < 2.0
                        || node.rect.h < 2.0
                    {
                        continue;
                    }
                    let r = node.rect;
                    let (vx0, vy0, vx1, vy1) = match node.clip {
                        Some(c) => (
                            r.x.max(c.x).max(0.0),
                            r.y.max(c.y).max(0.0),
                            (r.x + r.w).min(c.x + c.w).min(s.rect.w),
                            (r.y + r.h).min(c.y + c.h).min(s.rect.h),
                        ),
                        None => (
                            r.x.max(0.0),
                            r.y.max(0.0),
                            (r.x + r.w).min(s.rect.w),
                            (r.y + r.h).min(s.rect.h),
                        ),
                    };
                    if vx1 - vx0 <= 1.0 || vy1 - vy0 <= 1.0 {
                        continue;
                    }
                    let cx = (vx0 + vx1) * 0.5;
                    let cy = (vy0 + vy1) * 0.5;
                    if !s.accepts_pointer_at(cx, cy) {
                        out.push(Violation {
                            rule: "input-region-unreachable",
                            message: format!(
                                "surface {:?} ({}) interactive node {:?} visible center ({cx:.1},{cy:.1}) \
                                 lies outside shaped input_rects (clicks will pass through!)",
                                id, s.spec.namespace, node.key
                            ),
                        });
                    }
                }
            }

            // 3. Pointer hygiene: when no button is held (no grab), no surface may hold
            //    an orphaned `pressed`, `dragging`, or `scrollbar_dragging` key!
            if self.pointer_grab.is_none()
                && (s.interaction.pressed.is_some()
                    || s.interaction.dragging.is_some()
                    || s.interaction.scrollbar_dragging.is_some())
            {
                out.push(Violation {
                    rule: "orphaned-active-press",
                    message: format!(
                        "surface {:?} ({}) retains pressed={:?} dragging={:?} scrollbar_dragging={:?} \
                         while no pointer button is held",
                        id,
                        s.spec.namespace,
                        s.interaction.pressed,
                        s.interaction.dragging,
                        s.interaction.scrollbar_dragging
                    ),
                });
            }

            // 4. Hover hygiene: a surface that does not currently hold the pointer must not
            //    retain a stale `hovered` key!
            if self.pointer_surface != Some(id)
                && self.pointer_grab.as_ref().map(|(gid, _)| *gid) != Some(id)
                && s.interaction.hovered.is_some()
            {
                out.push(Violation {
                    rule: "stale-hover",
                    message: format!(
                        "surface {:?} ({}) retains hovered={:?} while pointer is on {:?}",
                        id, s.spec.namespace, s.interaction.hovered, self.pointer_surface
                    ),
                });
            }

            // 5. Focus hygiene: a focused key must remain mounted in the surface's frame
            //    (never stranded on an unmounted widget).
            if let Some(fkey) = s.interaction.focused
                && !s.frame.mounted_keys.contains(&fkey)
            {
                out.push(Violation {
                    rule: "stranded-focus",
                    message: format!(
                        "surface {:?} ({}) has focused={fkey:?} which is not mounted in the current frame",
                        id, s.spec.namespace
                    ),
                });
            }

            // 6. Surface viewport containment: every non-retiring surface rect must stay within
            //    the output viewport (with 2px tolerance for fractional rounding).
            let (ow, oh) = self.output_size;
            if s.rect.x < -2.0
                || s.rect.y < -2.0
                || s.rect.x + s.rect.w > ow + 2.0
                || s.rect.y + s.rect.h > oh + 2.0
            {
                out.push(Violation {
                    rule: "surface-offscreen",
                    message: format!(
                        "surface {:?} ({}) rect ({:.1},{:.1} {:.1}x{:.1}) extends outside output {ow:.0}x{oh:.0}",
                        id, s.spec.namespace, s.rect.x, s.rect.y, s.rect.w, s.rect.h
                    ),
                });
            }
        }
        out
    }

    /// Capture a snapshot of all keyed node global rects across mounted surfaces,
    /// used to detect unexpected element jumps across pointer press/release or menu open.
    pub fn layout_snapshot(&self) -> HashMap<(A::SurfaceId, NodeKey), Rect> {
        let mut snap = HashMap::new();
        for (&id, s) in &self.surfaces {
            if s.retiring.is_some() {
                continue;
            }
            for node in &s.frame.nodes {
                if let Some(key) = node.key
                    && node.rect.w > 0.0
                    && node.rect.h > 0.0
                {
                    snap.insert(
                        (id, key),
                        Rect::new(
                            s.rect.x + node.rect.x,
                            s.rect.y + node.rect.y,
                            node.rect.w,
                            node.rect.h,
                        ),
                    );
                }
            }
        }
        snap
    }

    /// Perform a stationary click `(pointer_move -> pointer_down -> pointer_up)` at `(gx, gy)`
    /// and check that the pressed interactive node neither shifted by more than `max_jump_px`
    /// between hover/press nor jumped out from under the cursor before release.
    pub fn checked_stationary_click(
        &mut self,
        app: &mut A,
        gx: f32,
        gy: f32,
        button: PointerButton,
        max_jump_px: f32,
    ) -> (PointerTarget<A::SurfaceId>, Vec<Violation>) {
        let mut violations = Vec::new();
        let before_snap = self.layout_snapshot();
        let _ = self.pointer_move(app, gx, gy);
        let target = self.pointer_down(app, Some((gx, gy)), button);

        if let PointerTarget::Surface(id) = target
            && let Some(s) = self.surfaces.get(&id)
            && let Some(pressed_key) = s.interaction.pressed
            && let Some(node) = s.frame.nodes.iter().find(|n| n.key == Some(pressed_key))
        {
            let g = Rect::new(
                s.rect.x + node.rect.x,
                s.rect.y + node.rect.y,
                node.rect.w,
                node.rect.h,
            );
            let still_under_cursor = gx >= g.x - 1.0
                && gx <= g.x + g.w + 1.0
                && gy >= g.y - 1.0
                && gy <= g.y + g.h + 1.0;
            if !still_under_cursor {
                violations.push(Violation {
                    rule: "click-target-jumped",
                    message: format!(
                        "pressed node {pressed_key:?} on surface {:?} ({}) jumped to \
                         ({:.1},{:.1} {:.1}x{:.1}) away from cursor ({gx:.1},{gy:.1}) before PointerUp!",
                        id, s.spec.namespace, g.x, g.y, g.w, g.h
                    ),
                });
            } else if let Some(prev) = before_snap.get(&(id, pressed_key)) {
                let dx = (g.x - prev.x).abs();
                let dy = (g.y - prev.y).abs();
                if dx > max_jump_px || dy > max_jump_px {
                    violations.push(Violation {
                        rule: "click-target-jumped",
                        message: format!(
                            "pressed node {pressed_key:?} on surface {:?} ({}) shifted by \
                             ({dx:.1},{dy:.1})px (limit {max_jump_px:.1}px) on hover/press!",
                            id, s.spec.namespace
                        ),
                    });
                }
            }
        }

        let _ = self.pointer_up(app, None, button);
        (target, violations)
    }
}

fn stack_rank(spec: &SurfaceSpec) -> i32 {
    match spec.kind {
        SurfaceKind::Lock => 5,
        SurfaceKind::Popup(_) => 4,
        SurfaceKind::Window(_) => 1,
        SurfaceKind::Layer => match spec.layer {
            SurfaceLayer::Overlay => 3,
            SurfaceLayer::Top => 2,
            SurfaceLayer::Bottom => 0,
            SurfaceLayer::Background => -1,
            _ => 2,
        },
    }
}

fn button_code(button: PointerButton) -> u32 {
    match button {
        PointerButton::Primary => PointerButton::BTN_LEFT,
        PointerButton::Secondary => PointerButton::BTN_RIGHT,
        PointerButton::Middle => PointerButton::BTN_MIDDLE,
        PointerButton::Back => PointerButton::BTN_SIDE,
        PointerButton::Forward => PointerButton::BTN_EXTRA,
        PointerButton::Other(code) => code,
    }
}

// ── Software RGBA diagnostic drawing primitives (zero deps, 100% safe) ───────

fn blend_pixel(rgba: &mut [u8], w: u32, h: u32, x: i32, y: i32, color: [u8; 4]) {
    if x < 0 || y < 0 || x >= w as i32 || y >= h as i32 {
        return;
    }
    let idx = ((y as u32 * w + x as u32) * 4) as usize;
    let sa = f32::from(color[3]) / 255.0;
    let inv = 1.0 - sa;
    for c in 0..3 {
        let out = f32::from(color[c]) * sa + f32::from(rgba[idx + c]) * inv;
        rgba[idx + c] = out.clamp(0.0, 255.0) as u8;
    }
    rgba[idx + 3] = 255;
}

fn draw_rect_outline(
    rgba: &mut [u8],
    w: u32,
    h: u32,
    rect: Rect,
    scale: f32,
    color: [u8; 4],
    thickness: i32,
) {
    let x0 = (rect.x * scale).round() as i32;
    let y0 = (rect.y * scale).round() as i32;
    let x1 = ((rect.x + rect.w) * scale).round() as i32;
    let y1 = ((rect.y + rect.h) * scale).round() as i32;
    for t in 0..thickness {
        for x in x0..=x1 {
            blend_pixel(rgba, w, h, x, y0 + t, color);
            blend_pixel(rgba, w, h, x, y1 - t, color);
        }
        for y in y0..=y1 {
            blend_pixel(rgba, w, h, x0 + t, y, color);
            blend_pixel(rgba, w, h, x1 - t, y, color);
        }
    }
}

fn draw_rect_fill(rgba: &mut [u8], w: u32, h: u32, rect: Rect, scale: f32, color: [u8; 4]) {
    let x0 = ((rect.x * scale).round() as i32).max(0);
    let y0 = ((rect.y * scale).round() as i32).max(0);
    let x1 = (((rect.x + rect.w) * scale).round() as i32).min(w as i32);
    let y1 = (((rect.y + rect.h) * scale).round() as i32).min(h as i32);
    for y in y0..y1 {
        for x in x0..x1 {
            blend_pixel(rgba, w, h, x, y, color);
        }
    }
}

fn draw_crosshair(rgba: &mut [u8], w: u32, h: u32, cx: f32, cy: f32, color: [u8; 4], radius: i32) {
    let ix = cx.round() as i32;
    let iy = cy.round() as i32;
    for d in -radius..=radius {
        blend_pixel(rgba, w, h, ix + d, iy, color);
        blend_pixel(rgba, w, h, ix, iy + d, color);
    }
    for dx in -2..=2 {
        for dy in -2..=2 {
            blend_pixel(rgba, w, h, ix + dx, iy + dy, color);
        }
    }
}
