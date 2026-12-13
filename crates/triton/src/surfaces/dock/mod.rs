//! Triton bottom Dock controller, smart-autohide state machine, and
//! `triton-kit` view composition.
//!
//! Supports three display modes matching the Bar:
//! - **Autohide (default):** Visible when the active workspace is clear (or in
//!   overview), retracts when windows occupy the workspace, and reveals when
//!   the pointer touches the bottom 2 px edge (or dwells in the bottom 8 px
//!   zone).
//! - **Pinned:** Always visible at the bottom of each output, reserving its
//!   own exclusive zone.
//! - **Hidden:** Cleanly unmounts dock surfaces.

pub mod model;
mod view;

use std::collections::{HashMap, HashSet};
use std::time::{Duration, Instant};

use triton_design::motion::Motion;
use triton_engine::anim::PresenceTrack;
use triton_engine::{
    AppCommand, OutputInfo, SurfaceAnchor, SurfaceKeyboard, SurfaceLayer, SurfaceSize, SurfaceSpec,
};

use crate::metric::dock as m;
use crate::shell::SurfaceId;
use crate::state::{DockMode, OutputKey, ShellState, SurfaceRole};
use crate::timer::TimerTag;

/// Default logical width used when an output has not reported its logical size.
const DEFAULT_OUTPUT_WIDTH: u32 = 1920;

/// How long the pointer rests in the bottom zone short of the very edge.
pub const DOCK_REVEAL_DWELL: Duration = Duration::from_millis(120);
/// Default hover delay before revealing on a normal desktop.
pub const DOCK_REVEAL_DELAY_DEFAULT: Duration = Duration::from_millis(120);
/// Extended hover delay when the output has a fullscreen window.
pub const DOCK_REVEAL_DELAY_FULLSCREEN: Duration = Duration::from_millis(300);
/// Leave delay before retracting a revealed Autohide dock.
pub const DOCK_HIDE_DELAY: Duration = Duration::from_millis(250);

/// Interactions emitted by the Dock surface.
#[derive(Debug, Clone, PartialEq)]
pub enum DockMsg {
    /// Pointer reached the very bottom 2 px edge of `output`.
    Edge(OutputKey),
    /// Left-click an app: launch if not running, focus if 1 window, cycle if 2+.
    Activate(String),
    /// Middle-click or menu "New Window": launch a fresh instance.
    LaunchNew(String),
    /// Focus a specific window from the right-click context menu.
    FocusWindow(u64),
    /// Close all open windows of an app.
    CloseAll(String),
    /// Pin an app to the Dock.
    Pin(String),
    /// Remove an app from the Dock's pinned list.
    Unpin(String),
    /// Reorder a pinned app from `from` to `to`.
    MovePin { from: usize, to: usize },
    /// Right-click: open the context menu above an app icon.
    OpenMenu(DockContextMenu),
    /// Dismiss the open context menu.
    CloseMenu,
    /// Begin dragging a pinned app icon from its original pin index.
    DragStart { app_id: String, origin_index: usize },
    /// Move the actively dragged pin to the target index computed from its
    /// original index + total pointer displacement.
    DragMove(usize),
    /// End dragging a pinned app icon.
    DragEnd,
}

/// The Dock's own timers, one of each per output (`TimerTag::Dock`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum DockTimer {
    Reveal,
    Hide,
}

/// Configurable Autohide timing parameters.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DockConfig {
    pub reveal_delay: Duration,
    pub fullscreen_reveal_delay: Duration,
    pub hide_delay: Duration,
}

impl Default for DockConfig {
    fn default() -> Self {
        Self {
            reveal_delay: DOCK_REVEAL_DELAY_DEFAULT,
            fullscreen_reveal_delay: DOCK_REVEAL_DELAY_FULLSCREEN,
            hide_delay: DOCK_HIDE_DELAY,
        }
    }
}

/// Open right-click context menu anchored above a dock icon.
#[derive(Debug, Clone, PartialEq)]
pub struct DockContextMenu {
    pub output: String,
    pub app_id: String,
    pub anchor_x: f32,
}

/// Active pinned-app drag-to-reorder state.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DockDrag {
    pub app_id: String,
    pub origin_index: usize,
}

#[derive(Debug, Clone)]
struct OutputDockState {
    pointer_inside: bool,
    revealed: bool,
    /// Context menu is open on this output: stay revealed.
    held: bool,
    /// Active workspace has no windows (or overview is open): stay revealed.
    clear: bool,
    reveal_anim: PresenceTrack,
}

impl OutputDockState {
    fn new(reduce_motion: bool, now: Instant) -> Self {
        Self {
            pointer_inside: false,
            revealed: false,
            held: false,
            clear: false,
            reveal_anim: PresenceTrack::new(false, Motion::ENTER.or_reduced(reduce_motion), now),
        }
    }

    fn set_revealed(&mut self, show: bool, reduce_motion: bool, now: Instant) {
        self.revealed = show;
        let motion = if show { Motion::ENTER } else { Motion::EXIT };
        self.reveal_anim
            .set_motion(motion.or_reduced(reduce_motion), now);
        self.reveal_anim.set_visible(show, now);
    }
}

/// Per-output Dock state machine and view builder.
#[derive(Debug, Default)]
pub struct DockController {
    config: DockConfig,
    reduce_motion: bool,
    outputs: HashMap<OutputKey, OutputDockState>,
    pub(super) menu: Option<DockContextMenu>,
    pub(super) dragging: Option<DockDrag>,
}

impl DockController {
    pub fn set_reveal_delay(&mut self, delay: Duration) {
        self.config.reveal_delay = delay;
    }

    pub fn open_menu(&mut self, menu: DockContextMenu) {
        self.menu = Some(menu);
    }

    pub fn close_menu(&mut self) -> bool {
        self.menu.take().is_some()
    }

    pub fn menu(&self) -> Option<&DockContextMenu> {
        self.menu.as_ref()
    }

    pub fn menu_output(&self) -> Option<&str> {
        self.menu.as_ref().map(|m| m.output.as_str())
    }

    pub fn start_drag(&mut self, app_id: String, origin_index: usize) {
        self.dragging = Some(DockDrag {
            app_id,
            origin_index,
        });
    }

    pub fn drag(&self) -> Option<&DockDrag> {
        self.dragging.as_ref()
    }

    pub fn end_drag(&mut self) {
        self.dragging = None;
    }

    pub fn is_revealed(&self, output: OutputKey) -> bool {
        self.outputs.get(&output).is_some_and(|out| out.revealed)
    }

    /// Reconcile per-output dock state when outputs are added or removed.
    pub fn sync_outputs(
        &mut self,
        active_keys: &HashSet<OutputKey>,
        reduce_motion: bool,
        now: Instant,
    ) -> Vec<AppCommand<SurfaceId, TimerTag>> {
        let mut cmds = Vec::new();
        let removed: Vec<OutputKey> = self
            .outputs
            .keys()
            .copied()
            .filter(|k| !active_keys.contains(k))
            .collect();
        for key in removed {
            self.outputs.remove(&key);
            cmds.push(AppCommand::CancelTimer(TimerTag::Dock(
                DockTimer::Reveal,
                key,
            )));
            cmds.push(AppCommand::CancelTimer(TimerTag::Dock(
                DockTimer::Hide,
                key,
            )));
        }
        for &key in active_keys {
            self.outputs
                .entry(key)
                .or_insert_with(|| OutputDockState::new(reduce_motion, now));
        }
        cmds
    }

    /// Reset transient Autohide timers/state when switching away from Autohide.
    pub fn on_mode_changed(
        &mut self,
        mode: DockMode,
        now: Instant,
    ) -> Vec<AppCommand<SurfaceId, TimerTag>> {
        self.menu = None;
        self.dragging = None;
        if mode == DockMode::Autohide {
            return Vec::new();
        }
        let mut cmds = Vec::new();
        for (&key, out) in &mut self.outputs {
            out.pointer_inside = false;
            out.revealed = false;
            out.held = false;
            out.clear = false;
            out.reveal_anim.snap(false, now);
            cmds.push(AppCommand::CancelTimer(TimerTag::Dock(
                DockTimer::Reveal,
                key,
            )));
            cmds.push(AppCommand::CancelTimer(TimerTag::Dock(
                DockTimer::Hide,
                key,
            )));
        }
        cmds
    }

    pub fn set_reduce_motion(&mut self, enabled: bool, now: Instant) {
        self.reduce_motion = enabled;
        for out in self.outputs.values_mut() {
            let motion = if out.revealed {
                Motion::ENTER
            } else {
                Motion::EXIT
            };
            out.reveal_anim.set_motion(motion.or_reduced(enabled), now);
        }
    }

    /// Keep the Autohide dock revealed while its context menu is open.
    pub fn set_held(
        &mut self,
        output: OutputKey,
        held: bool,
        now: Instant,
    ) -> Vec<AppCommand<SurfaceId, TimerTag>> {
        let rm = self.reduce_motion;
        let Some(out) = self.outputs.get_mut(&output) else {
            return Vec::new();
        };
        out.held = held;
        if held {
            out.set_revealed(true, rm, now);
            vec![
                AppCommand::CancelTimer(TimerTag::Dock(DockTimer::Reveal, output)),
                AppCommand::CancelTimer(TimerTag::Dock(DockTimer::Hide, output)),
            ]
        } else if out.pointer_inside || out.clear {
            Vec::new()
        } else {
            vec![AppCommand::ScheduleTimer {
                tag: TimerTag::Dock(DockTimer::Hide, output),
                delay: self.config.hide_delay,
            }]
        }
    }

    /// Smart autohide clearance: stay visible when no window occupies the
    /// active workspace (or in overview), retract when a window does.
    pub fn set_clear(
        &mut self,
        output: OutputKey,
        clear: bool,
        now: Instant,
    ) -> Vec<AppCommand<SurfaceId, TimerTag>> {
        let rm = self.reduce_motion;
        let Some(out) = self.outputs.get_mut(&output) else {
            return Vec::new();
        };
        if out.clear == clear {
            return Vec::new();
        }
        out.clear = clear;
        let show = clear || out.held || out.pointer_inside;
        out.set_revealed(show, rm, now);
        vec![
            AppCommand::CancelTimer(TimerTag::Dock(DockTimer::Reveal, output)),
            AppCommand::CancelTimer(TimerTag::Dock(DockTimer::Hide, output)),
            AppCommand::Redraw(SurfaceId {
                role: SurfaceRole::Dock,
                output,
            }),
        ]
    }

    /// Pointer touched the very bottom edge: use the shorter reveal delay.
    pub fn on_edge(
        &mut self,
        output: OutputKey,
        state: &ShellState,
        output_name: &str,
    ) -> Vec<AppCommand<SurfaceId, TimerTag>> {
        let waiting = self
            .outputs
            .get(&output)
            .is_some_and(|out| out.pointer_inside && !out.revealed);
        if state.prefs.dock_mode != DockMode::Autohide
            || !waiting
            || output_has_fullscreen(state, output_name)
        {
            return Vec::new();
        }
        vec![AppCommand::ScheduleTimer {
            tag: TimerTag::Dock(DockTimer::Reveal, output),
            delay: self.config.reveal_delay,
        }]
    }

    pub fn on_pointer_enter(
        &mut self,
        id: SurfaceId,
        y: f32,
        state: &ShellState,
        output_name: &str,
        now: Instant,
    ) -> Vec<AppCommand<SurfaceId, TimerTag>> {
        if id.role != SurfaceRole::Dock || state.prefs.dock_mode != DockMode::Autohide {
            return Vec::new();
        }
        let out = self
            .outputs
            .entry(id.output)
            .or_insert_with(|| OutputDockState::new(state.prefs.reduce_motion, now));
        out.pointer_inside = true;

        let mut cmds = vec![AppCommand::CancelTimer(TimerTag::Dock(
            DockTimer::Hide,
            id.output,
        ))];
        if out.revealed {
            out.reveal_anim.set_visible(true, now);
            cmds.push(AppCommand::Redraw(id));
        } else {
            let from_bottom = (m::EXTENT_H as f32 - y).max(0.0);
            let delay = if output_has_fullscreen(state, output_name) {
                self.config.fullscreen_reveal_delay
            } else if from_bottom <= m::REVEAL_EDGE {
                self.config.reveal_delay
            } else {
                self.config.reveal_delay.max(DOCK_REVEAL_DWELL)
            };
            cmds.push(AppCommand::ScheduleTimer {
                tag: TimerTag::Dock(DockTimer::Reveal, id.output),
                delay,
            });
        }
        cmds
    }

    pub fn on_pointer_leave(
        &mut self,
        id: SurfaceId,
        state: &ShellState,
        now: Instant,
    ) -> Vec<AppCommand<SurfaceId, TimerTag>> {
        if id.role != SurfaceRole::Dock {
            return Vec::new();
        }
        if state.prefs.dock_mode != DockMode::Autohide {
            return Vec::new();
        }
        let out = self
            .outputs
            .entry(id.output)
            .or_insert_with(|| OutputDockState::new(state.prefs.reduce_motion, now));
        out.pointer_inside = false;

        let mut cmds = vec![AppCommand::CancelTimer(TimerTag::Dock(
            DockTimer::Reveal,
            id.output,
        ))];
        if out.revealed && !out.held && !out.clear {
            cmds.push(AppCommand::ScheduleTimer {
                tag: TimerTag::Dock(DockTimer::Hide, id.output),
                delay: self.config.hide_delay,
            });
        }
        cmds
    }

    pub fn on_timer(
        &mut self,
        timer: DockTimer,
        output: OutputKey,
        state: &ShellState,
        now: Instant,
    ) -> Vec<AppCommand<SurfaceId, TimerTag>> {
        let rm = state.prefs.reduce_motion;
        self.reduce_motion = rm;
        let Some(out) = self.outputs.get_mut(&output) else {
            return Vec::new();
        };
        let reveal = match timer {
            DockTimer::Reveal
                if state.prefs.dock_mode == DockMode::Autohide && out.pointer_inside =>
            {
                true
            }
            DockTimer::Hide
                if state.prefs.dock_mode == DockMode::Autohide
                    && !out.pointer_inside
                    && !out.held
                    && !out.clear =>
            {
                false
            }
            DockTimer::Reveal | DockTimer::Hide => return Vec::new(),
        };
        out.set_revealed(reveal, rm, now);
        vec![AppCommand::Redraw(SurfaceId {
            role: SurfaceRole::Dock,
            output,
        })]
    }

    pub fn is_animating(&self, output: OutputKey, mode: DockMode, now: Instant) -> bool {
        if mode != DockMode::Autohide {
            return false;
        }
        self.outputs
            .get(&output)
            .is_some_and(|out| !out.reveal_anim.is_settled(now))
    }

    /// Declarative [`SurfaceSpec`] for `output` in `mode`, or `None` when Hidden.
    pub fn surface_spec(mode: DockMode, output: &OutputInfo) -> Option<SurfaceSpec> {
        let width = output.logical_size.map_or(DEFAULT_OUTPUT_WIDTH, |(w, _)| w);
        let exclusive_zone = match mode {
            DockMode::Hidden => return None,
            DockMode::Autohide => 0,
            DockMode::Pinned => m::PINNED_EXCLUSIVE,
        };
        Some(SurfaceSpec {
            namespace: SurfaceRole::Dock.namespace().to_owned(),
            layer: SurfaceLayer::Top,
            anchor: SurfaceAnchor::BOTTOM | SurfaceAnchor::LEFT | SurfaceAnchor::RIGHT,
            keyboard: SurfaceKeyboard::None,
            exclusive_zone,
            sizing: SurfaceSize::StableExtent {
                width,
                height: m::EXTENT_H,
            },
            shaped_input: true,
            output: Some(output.name.clone()),
            ..SurfaceSpec::default()
        })
    }
}

fn output_has_fullscreen(state: &ShellState, output_name: &str) -> bool {
    state
        .focused_window
        .as_ref()
        .is_some_and(|w| w.output.as_deref() == Some(output_name) && w.fills(&state.outputs))
}
