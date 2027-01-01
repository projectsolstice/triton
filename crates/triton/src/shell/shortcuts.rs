//! Changing keyboard shortcuts, kept directly in `triton/binds.kdl`.

use std::path::PathBuf;

use triton_engine::{AppCommand, Chord};

use super::settings::WINDOW;
use super::writes::Target;
use super::{SurfaceId, TritonShell};
use crate::TimerTag;
use crate::niri::owned;
use crate::niri::shortcuts::Bind;
use crate::settings::ShortcutMsg;
use crate::state::BackendMode;

type Commands = Vec<AppCommand<SurfaceId, TimerTag>>;

impl TritonShell {
    /// Where the niri config is, when it is the shell's to read and write.
    pub(super) fn niri_dir(&self) -> Option<PathBuf> {
        if self.state.backend != BackendMode::RealServices {
            return None;
        }
        let sync = self.theme_sync.as_ref()?;
        Some(sync.config_root.join("niri"))
    }

    fn keep_shortcuts(&mut self, binds: Vec<Bind>, fallback: Option<Vec<Bind>>) -> Commands {
        self.state.triton_binds = binds.clone();
        let write = move |dir: PathBuf| match fallback.as_deref() {
            Some(base) => owned::write_binds_with_fallback(&dir, &binds, base),
            None => owned::write_binds(&dir, &binds),
        };
        let failed = "Could not save the keyboard shortcut";
        self.write_niri(Target::Niri, "binds.kdl", failed, write);
        Vec::new()
    }

    fn recording(&self) -> bool {
        self.state
            .settings
            .as_ref()
            .is_some_and(|s| s.shortcuts.recording.is_some())
    }

    /// Let the compositor have its shortcuts back.
    pub(super) fn stop_recording(&mut self) -> Commands {
        if !self.recording() {
            return Vec::new();
        }
        if let Some(open) = &mut self.state.settings {
            open.shortcuts.recording = None;
        }
        vec![AppCommand::RecordShortcut(None)]
    }

    pub(super) fn update_shortcuts(
        &mut self,
        msg: ShortcutMsg,
        now: std::time::Instant,
    ) -> Commands {
        let was = self.recording();
        let caps = self.state.niri_caps;
        let baseline_fallback = if caps.has_26_12_kdl() {
            match &msg {
                ShortcutMsg::ConfirmResetAll => Some(crate::niri::binds::default_binds()),
                ShortcutMsg::Reset(key) => {
                    let mut base = self.state.triton_binds.clone();
                    if let Some(def) = crate::niri::binds::default_binds()
                        .into_iter()
                        .find(|b| b.at(key))
                    {
                        crate::niri::shortcuts::set_bind(&mut base, def, Some(key));
                    } else {
                        crate::niri::shortcuts::remove_bind(&mut base, key);
                    }
                    Some(base)
                }
                _ => None,
            }
        } else {
            None
        };
        let Some(open) = self.state.settings.as_mut() else {
            return Vec::new();
        };
        let (next, service) =
            open.shortcuts
                .update_for(msg, &self.state.niri_binds, &self.state.triton_binds, caps);
        let mut cmds = self.shortcuts_changed(was, next, baseline_fallback);
        if let Some(command) = service {
            cmds.extend(self.send(command, now));
        }
        cmds
    }

    pub(super) fn shortcut_chord(&mut self, chord: &Chord, now: std::time::Instant) -> Commands {
        let was = self.recording();
        let apps = &self.state.apps;
        let app_name = |id: &str| {
            triton_services::apps::find_by_app_id(apps, id)
                .map(|a| a.name.clone())
                .unwrap_or_else(|| {
                    let tail = id.rsplit('.').next().unwrap_or(id);
                    let mut chars = tail.chars();
                    match chars.next() {
                        Some(first) => first.to_uppercase().collect::<String>() + chars.as_str(),
                        None => id.to_owned(),
                    }
                })
        };
        let Some(open) = self.state.settings.as_mut() else {
            return Vec::new();
        };
        let (next, service) = open.shortcuts.chord(
            chord,
            &self.state.niri_binds,
            &self.state.triton_binds,
            &self.state.system.global_shortcuts.apps,
            app_name,
        );
        let mut cmds = self.shortcuts_changed(was, next, None);
        if let Some(command) = service {
            cmds.extend(self.send(command, now));
        }
        cmds.push(AppCommand::RedrawAll);
        cmds
    }

    fn shortcuts_changed(
        &mut self,
        was_recording: bool,
        next: Option<Vec<Bind>>,
        fallback: Option<Vec<Bind>>,
    ) -> Commands {
        let mut cmds = match next {
            Some(binds) => self.keep_shortcuts(binds, fallback),
            None => Vec::new(),
        };
        let recording = self.recording();
        if recording && !was_recording {
            // Release any GlobalShortcuts panel recorder so only one surface owns the inhibitor.
            if let Some(crate::surfaces::panel::Panel {
                view: crate::surfaces::panel::PanelView::GlobalShortcuts(view),
                ..
            }) = self.state.panel.as_mut()
            {
                view.recording = None;
            }
        }
        if recording != was_recording {
            cmds.push(AppCommand::RecordShortcut(recording.then_some(WINDOW)));
        }
        cmds
    }
}
