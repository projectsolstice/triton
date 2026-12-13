//! Alt+Tab: stepping, committing on the release of Alt, and what can be done
//! to the selected window meanwhile.

use std::time::Instant;

use triton_engine::AppCommand;
use triton_services::Command;

use super::{SurfaceId, TritonShell};
use crate::TimerTag;
use crate::niri::ipc::NiriAction;
use crate::session::locker::LockState;
use crate::state::BackendMode;
use crate::surfaces::switcher::{
    KeyAction, Switcher, SwitcherMsg, SwitcherScope, SwitcherStep, key_action,
};

type Commands = Vec<AppCommand<SurfaceId, TimerTag>>;

impl TritonShell {
    /// For headless snapshots: a few more windows, with the panel up.
    pub(crate) fn sample_switcher(&mut self, now: Instant) -> Commands {
        let Some(first) = self.state.windows.first().cloned() else {
            return Vec::new();
        };
        for (step, (title, app)) in [
            ("Documents", "org.gnome.Nautilus"),
            ("~/triton", "com.mitchellh.ghostty"),
            ("shell.rs", "dev.zed.Zed"),
        ]
        .into_iter()
        .enumerate()
        {
            let mut window = first.clone();
            window.id += 100 + step as u64;
            title.clone_into(&mut window.title);
            window.app_id = Some(app.to_owned());
            window.is_focused = false;
            window.is_floating = step == 2;
            window.focused_at = 1;
            self.state.windows.push(window);
        }
        self.switcher_step(SwitcherStep::Next, now)
    }

    /// One Alt+Tab: open on the window before this one, or move on.
    pub(super) fn switcher_step(&mut self, step: SwitcherStep, now: Instant) -> Commands {
        let by = if step == SwitcherStep::Previous {
            -1
        } else {
            1
        };
        if let Some(switcher) = self.state.switcher.as_mut().filter(|s| s.open) {
            switcher.walk(by);
            self.capture_missing_previews();
            return vec![AppCommand::RedrawAll];
        }
        if self.locking.lock.state() != LockState::Unlocked {
            return Vec::new();
        }
        let Some(output) = self.resolve_output(None) else {
            return Vec::new();
        };
        let mut recent: Vec<_> = self.state.windows.iter().collect();
        match self.state.prefs.switcher_scope {
            SwitcherScope::All => {}
            SwitcherScope::Output => {
                recent.retain(|w| {
                    w.workspace_id.is_some_and(|ws_id| {
                        self.state
                            .workspaces
                            .iter()
                            .any(|ws| ws.id == ws_id && ws.output == output)
                    })
                });
            }
            SwitcherScope::Workspace => {
                let active_ws = self
                    .state
                    .workspaces
                    .iter()
                    .find(|ws| ws.output == output && ws.is_active)
                    .map(|ws| ws.id)
                    .or_else(|| {
                        self.state
                            .windows
                            .iter()
                            .find(|w| w.is_focused)
                            .and_then(|w| w.workspace_id)
                    });
                match active_ws {
                    Some(ws_id) => recent.retain(|w| w.workspace_id == Some(ws_id)),
                    None => recent.clear(),
                }
            }
        }
        recent.sort_by(|a, b| {
            b.is_focused
                .cmp(&a.is_focused)
                .then(b.focused_at.cmp(&a.focused_at))
        });
        if step == SwitcherStep::SameApp
            && let Some(app) = recent.first().map(|w| w.app_id.clone())
        {
            recent.retain(|w| w.app_id == app);
        }
        let windows: Vec<u64> = recent.iter().map(|w| w.id).collect();
        if windows.is_empty() {
            return Vec::new();
        }
        let index = match step {
            SwitcherStep::Previous => windows.len() - 1,
            _ => 1.min(windows.len() - 1),
        };
        let mut cmds = self.close_preview(now);
        cmds.extend(self.close_panel(now));
        self.state.switcher = Some(Switcher {
            output,
            windows,
            index,
            open: true,
        });
        self.refresh_pictures();
        self.capture_missing_previews();
        cmds.push(AppCommand::RedrawAll);
        cmds
    }

    /// The keyboard said whether Alt is down: on taking it, and on each change.
    pub(super) fn switcher_modifiers(&mut self, alt: bool, now: Instant) -> Commands {
        if alt {
            Vec::new()
        } else {
            self.commit_switcher(now)
        }
    }

    /// Go to the selected window.
    pub(super) fn commit_switcher(&mut self, now: Instant) -> Commands {
        let chosen = self
            .state
            .switcher
            .as_ref()
            .filter(|s| s.open)
            .and_then(Switcher::selected);
        if let Some(window) = chosen {
            self.niri_action(NiriAction::FocusWindow(window));
        }
        self.close_switcher(now)
    }

    /// Request one-shot previews for the visible cards around the selection that
    /// do not already have a thumbnail uploaded.
    fn capture_missing_previews(&mut self) {
        if self.state.backend != BackendMode::RealServices {
            return;
        }
        let Some(switcher) = self.state.switcher.as_ref().filter(|s| s.open) else {
            return;
        };
        let len = switcher.windows.len();
        if len == 0 {
            return;
        }
        // Prioritize the selected card and its immediate neighbors first.
        let mut order: Vec<usize> = (0..len).collect();
        order.sort_by_key(|&i| i.abs_diff(switcher.index));
        let missing: Vec<u64> = order
            .into_iter()
            .map(|i| switcher.windows[i])
            .filter(|&id| {
                self.state
                    .pictures
                    .get(&crate::pictures::PictureKey::WindowPreview(id))
                    .is_none()
            })
            .take(12)
            .collect();
        if !missing.is_empty() {
            self.tell(Command::CaptureWindows(missing));
        }
    }

    pub(super) fn close_switcher(&mut self, _now: Instant) -> Commands {
        let Some(switcher) = self.state.switcher.as_mut().filter(|s| s.open) else {
            return Vec::new();
        };
        switcher.open = false;
        if self.state.backend == BackendMode::RealServices {
            self.tell(Command::CaptureWindows(Vec::new()));
        }
        vec![AppCommand::RedrawAll]
    }

    /// Drop windows that have closed from the row.
    pub(super) fn prune_switcher(&mut self, now: Instant) -> Commands {
        let live = &self.state.windows;
        let Some(switcher) = self.state.switcher.as_mut().filter(|s| s.open) else {
            return Vec::new();
        };
        switcher
            .windows
            .retain(|id| live.iter().any(|w| w.id == *id));
        if switcher.windows.is_empty() {
            return self.close_switcher(now);
        }
        switcher.index = switcher.index.min(switcher.windows.len() - 1);
        Vec::new()
    }

    pub(super) fn update_switcher(&mut self, msg: SwitcherMsg, now: Instant) -> Commands {
        match msg {
            SwitcherMsg::Pick(window) => {
                let Some(switcher) = self.state.switcher.as_mut() else {
                    return Vec::new();
                };
                if let Some(index) = switcher.windows.iter().position(|&w| w == window) {
                    switcher.index = index;
                }
                self.commit_switcher(now)
            }
            SwitcherMsg::Cancel => self.close_switcher(now),
            SwitcherMsg::Key(press) => match key_action(&press) {
                Some(KeyAction::Walk(by)) => {
                    if let Some(switcher) = &mut self.state.switcher {
                        switcher.walk(by);
                    }
                    vec![AppCommand::RedrawAll]
                }
                Some(KeyAction::Commit) => self.commit_switcher(now),
                Some(KeyAction::Cancel) => self.close_switcher(now),
                Some(KeyAction::Close) => self.close_selected(now),
                Some(KeyAction::Float) => {
                    if let Some(window) = self.state.switcher.as_ref().and_then(Switcher::selected)
                    {
                        self.niri_action(NiriAction::ToggleWindowFloating(window));
                    }
                    Vec::new()
                }
                None => Vec::new(),
            },
        }
    }

    /// Close the selected window and drop it from the row at once.
    fn close_selected(&mut self, now: Instant) -> Commands {
        let Some(switcher) = &mut self.state.switcher else {
            return Vec::new();
        };
        let Some(window) = switcher.selected() else {
            return Vec::new();
        };
        switcher.windows.remove(switcher.index);
        let left = switcher.windows.len();
        switcher.index = switcher.index.min(left.saturating_sub(1));
        self.niri_action(NiriAction::CloseWindow(window));
        if left == 0 {
            return self.close_switcher(now);
        }
        vec![AppCommand::RedrawAll]
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::state::{WindowInfo, WorkspaceInfo};

    #[test]
    fn switcher_scope_filters_all_output_and_workspace() {
        let now = Instant::now();
        let mut shell = TritonShell::new(BackendMode::Fake);
        shell.state.focused_output = Some("eDP-1".to_owned());
        shell.state.workspaces = vec![
            WorkspaceInfo {
                id: 1,
                idx: 1,
                name: None,
                output: "eDP-1".to_owned(),
                is_active: true,
                is_focused: true,
                is_urgent: false,
                active_window_id: Some(10),
            },
            WorkspaceInfo {
                id: 2,
                idx: 2,
                name: None,
                output: "eDP-1".to_owned(),
                is_active: false,
                is_focused: false,
                is_urgent: false,
                active_window_id: None,
            },
            WorkspaceInfo {
                id: 3,
                idx: 1,
                name: None,
                output: "DP-1".to_owned(),
                is_active: true,
                is_focused: false,
                is_urgent: false,
                active_window_id: None,
            },
        ];
        let win = |id, ws, focused| WindowInfo {
            id,
            title: format!("W{id}"),
            app_id: Some("app".to_owned()),
            workspace_id: Some(ws),
            is_focused: focused,
            is_floating: false,
            is_urgent: false,
            focused_at: u128::from(id),
            covers_bar: false,
        };
        shell.state.windows = vec![win(10, 1, true), win(20, 2, false), win(30, 3, false)];

        shell.state.prefs.switcher_scope = SwitcherScope::All;
        shell.switcher_step(SwitcherStep::Next, now);
        assert_eq!(
            shell.state.switcher.as_ref().map(|s| s.windows.clone()),
            Some(vec![10, 30, 20])
        );
        shell.state.switcher = None;

        shell.state.prefs.switcher_scope = SwitcherScope::Output;
        shell.switcher_step(SwitcherStep::Next, now);
        assert_eq!(
            shell.state.switcher.as_ref().map(|s| s.windows.clone()),
            Some(vec![10, 20])
        );
        shell.state.switcher = None;

        shell.state.prefs.switcher_scope = SwitcherScope::Workspace;
        shell.switcher_step(SwitcherStep::Next, now);
        assert_eq!(
            shell.state.switcher.as_ref().map(|s| s.windows.clone()),
            Some(vec![10])
        );
    }
}
