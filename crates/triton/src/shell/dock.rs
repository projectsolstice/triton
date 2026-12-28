//! Dock shell integration: activation, launching, pinning, reordering,
//! context-menu hold, and smart-autohide clearance.

use std::time::Instant;

use triton_engine::AppCommand;
use triton_services::apps;

use super::writes::Target;
use super::{SurfaceId, TritonShell};
use crate::niri::ipc::NiriAction;
use crate::state::{DockMode, SurfaceRole};
use crate::surfaces::dock::DockMsg;
use crate::surfaces::dock::model::{build_entries, next_window_to_focus};
use crate::timer::TimerTag;

type Commands = Vec<AppCommand<SurfaceId, TimerTag>>;

impl TritonShell {
    pub(super) fn update_dock(&mut self, id: SurfaceId, msg: DockMsg, now: Instant) -> Commands {
        match msg {
            DockMsg::Edge(output) => {
                let mut cmds = match self.output_name(output).map(str::to_owned) {
                    Some(name) => self.dock.on_edge(output, &self.state, &name),
                    None => Vec::new(),
                };
                if let Some(panel) = &self.state.panel
                    && let Some(panel_id) = self.surface_id(panel.kind().role(), &panel.output)
                {
                    cmds.push(AppCommand::Redraw(panel_id));
                }
                cmds
            }
            DockMsg::Activate(app_id) => {
                let (entries, _) = build_entries(&self.state);
                if let Some(entry) = entries.into_iter().find(|e| e.id == app_id) {
                    if let Some(win_id) = next_window_to_focus(&entry.windows) {
                        self.niri_action(NiriAction::FocusWindow(win_id));
                    } else if let Some(desktop_id) = entry.desktop_id {
                        self.spawn_desktop_app(&desktop_id);
                    }
                }
                self.finish_dock_action_and_close_panel(now)
            }
            DockMsg::LaunchNew(app_id) => {
                let (entries, _) = build_entries(&self.state);
                if let Some(desktop_id) = entries
                    .into_iter()
                    .find(|e| e.id == app_id)
                    .and_then(|e| e.desktop_id)
                {
                    self.spawn_desktop_app(&desktop_id);
                }
                self.finish_dock_action_and_close_panel(now)
            }
            DockMsg::FocusWindow(win_id) => {
                self.niri_action(NiriAction::FocusWindow(win_id));
                self.finish_dock_action_and_close_panel(now)
            }
            DockMsg::CloseAll(app_id) => {
                let (entries, _) = build_entries(&self.state);
                if let Some(entry) = entries.into_iter().find(|e| e.id == app_id) {
                    for win in entry.windows {
                        self.niri_action(NiriAction::CloseWindow(win.id));
                    }
                }
                self.finish_dock_action_and_close_panel(now)
            }
            DockMsg::Pin(app_id) => {
                if let Some(app) = apps::find_by_app_id(&self.state.apps, &app_id) {
                    let canonical = app.id.clone();
                    self.pin_dock_app(&canonical);
                }
                self.finish_dock_action(now)
            }
            DockMsg::Unpin(app_id) => {
                self.unpin_dock_app(&app_id);
                self.finish_dock_action(now)
            }
            DockMsg::MovePin { from, to } => {
                if self.state.dock_pins.move_pin(from, to) {
                    self.save_dock_pins();
                }
                self.finish_dock_action(now)
            }
            DockMsg::OpenMenu(menu) => {
                let mut cmds = self.close_panel(now);
                cmds.extend(self.close_dock_menu(now));
                self.dock.open_menu(menu);
                cmds.extend(self.dock.set_held(id.output, true, now));
                cmds.push(AppCommand::Redraw(id));
                cmds
            }
            DockMsg::CloseMenu => self.finish_dock_action(now),
            DockMsg::DragStart {
                app_id,
                origin_index,
            } => {
                let mut cmds = self.close_dock_menu(now);
                self.dock.start_drag(app_id, origin_index);
                cmds.extend(self.redraw_docks());
                cmds
            }
            DockMsg::DragMove(target) => {
                let Some(app_id) = self.dock.drag().map(|d| d.app_id.clone()) else {
                    return Vec::new();
                };
                let Some(current) = self.state.dock_pins.index_of(&app_id) else {
                    return Vec::new();
                };
                if current == target || !self.state.dock_pins.move_pin(current, target) {
                    return Vec::new();
                }
                self.save_dock_pins();
                self.redraw_docks()
            }
            DockMsg::DragEnd => {
                self.dock.end_drag();
                self.redraw_docks()
            }
        }
    }

    pub(super) fn pin_dock_app(&mut self, canonical_id: &str) -> bool {
        if self.state.dock_pins.pin(canonical_id) {
            self.save_dock_pins();
            self.refresh_pictures();
            true
        } else {
            false
        }
    }

    pub(super) fn unpin_dock_app(&mut self, app_id: &str) -> bool {
        if self.state.dock_pins.unpin(app_id) {
            self.save_dock_pins();
            self.refresh_pictures();
            true
        } else {
            false
        }
    }

    fn finish_dock_action_and_close_panel(&mut self, now: Instant) -> Commands {
        let mut cmds = self.close_panel(now);
        cmds.extend(self.finish_dock_action(now));
        cmds
    }

    fn finish_dock_action(&mut self, now: Instant) -> Commands {
        let mut cmds = self.close_dock_menu(now);
        cmds.extend(self.redraw_docks());
        cmds
    }

    pub(super) fn close_dock_menu(&mut self, now: Instant) -> Commands {
        let Some(output) = self.dock.menu_output().map(str::to_owned) else {
            return Vec::new();
        };
        self.dock.close_menu();
        let Some(&key) = self.registry.name_to_key.get(&output) else {
            return Vec::new();
        };
        self.dock.set_held(key, false, now)
    }

    /// Dismiss the dock context menu and release its autohide hold if the
    /// target app disappeared (e.g. an unpinned app's last window closed).
    pub(super) fn reconcile_dock_menu(&mut self, now: Instant) -> Commands {
        let Some(app_id) = self.dock.menu().map(|m| m.app_id.as_str()) else {
            return Vec::new();
        };
        let (entries, _) = build_entries(&self.state);
        if entries.iter().any(|e| e.id == app_id) {
            return Vec::new();
        }
        self.finish_dock_action(now)
    }

    fn spawn_desktop_app(&mut self, desktop_id: &str) {
        let Some(app) = self.state.apps.iter().find(|app| app.id == desktop_id) else {
            tracing::warn!(desktop_id, "cannot launch dock app: unknown desktop id");
            return;
        };
        if let Some(launch) = self.state.launch(app, None) {
            self.launch(launch);
            self.state.history.record(desktop_id);
        }
    }

    pub(super) fn launch(&mut self, launch: crate::state::Launch) {
        match launch {
            crate::state::Launch::Activate { id, action } => {
                self.tell(triton_services::Command::ActivateApp {
                    id,
                    action,
                    activation_token: None,
                })
            }
            crate::state::Launch::Spawn(command) => self.niri_action(NiriAction::Spawn(command)),
        }
    }

    pub(super) fn set_dock_mode(&mut self, mode: DockMode, now: Instant) -> Commands {
        if mode == self.state.prefs.dock_mode {
            return Vec::new();
        }
        self.state.prefs.dock_mode = mode;
        let mut cmds = self.dock.on_mode_changed(mode, now);
        cmds.push(AppCommand::RedrawAll);
        self.remember_prefs();
        self.refresh_pictures();
        cmds
    }

    pub(super) fn set_dock_magnification(&mut self, enabled: bool) -> Commands {
        if self.state.prefs.dock_magnification == enabled {
            return Vec::new();
        }
        self.state.prefs.dock_magnification = enabled;
        self.remember_prefs();
        self.redraw_docks()
    }

    /// Tell each Autohide dock whether its active workspace is clear (no
    /// windows, or overview is open).
    pub(super) fn sync_dock_clearance(&mut self, now: Instant) -> Commands {
        if self.state.prefs.dock_mode != DockMode::Autohide {
            return Vec::new();
        }
        let state = &self.state;
        let clear: Vec<_> = state
            .outputs
            .iter()
            .filter_map(|output| {
                let key = *self.registry.name_to_key.get(&output.name)?;
                let shown = state
                    .workspaces
                    .iter()
                    .find(|w| w.output == output.name && w.is_active)?
                    .id;
                let has_windows = state.windows.iter().any(|w| w.workspace_id == Some(shown));
                Some((key, !has_windows || state.overview_open))
            })
            .collect();
        clear
            .into_iter()
            .flat_map(|(key, clear)| self.dock.set_clear(key, clear, now))
            .collect()
    }

    pub(super) fn redraw_docks(&self) -> Commands {
        if self.state.prefs.dock_mode == DockMode::Hidden {
            return Vec::new();
        }
        self.state
            .outputs
            .iter()
            .filter_map(|o| self.registry.name_to_key.get(&o.name).copied())
            .map(|output| {
                AppCommand::Redraw(SurfaceId {
                    role: SurfaceRole::Dock,
                    output,
                })
            })
            .collect()
    }

    pub(super) fn save_dock_pins(&mut self) {
        let Some(file) = self
            .state
            .dock_pins
            .file()
            .map(std::path::Path::to_path_buf)
        else {
            return;
        };
        let pins = self.state.dock_pins.clone();
        let work = move || pins.save().map_err(|err| err.to_string());
        self.write(Target::Prefs, file, "Could not save pinned dock apps", work);
    }
}
