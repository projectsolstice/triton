//! The Apps page: the applications that open things and start with the
//! session.

use std::path::PathBuf;
use std::time::Instant;

use tracing::warn;
use triton_engine::AppCommand;
use triton_services::defaults::{self, Kind};
use triton_services::xdg;

use super::{SurfaceId, TritonShell};
use crate::TimerTag;
use crate::state::BackendMode;

type Commands = Vec<AppCommand<SurfaceId, TimerTag>>;

/// One choice on the Apps page.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AppChoice {
    Default(Kind, String),
    Autostart(String, bool),
    AddAutostart(String),
    RemoveAutostart(String),
}

impl TritonShell {
    /// The user's configuration directory, only when this is the real session.
    fn app_config(&self) -> Option<PathBuf> {
        if self.state.backend != BackendMode::RealServices {
            return None;
        }
        Some(self.theme_sync.as_ref()?.config_root.clone())
    }

    pub(super) fn read_default_apps(&mut self) {
        let Some(config) = self.app_config() else {
            return;
        };
        self.read_settings_async("default-apps", move || read_apps_catalog(&config));
    }

    pub(super) fn choose_app(&mut self, choice: AppChoice, now: Instant) -> Commands {
        let Some(config) = self.app_config() else {
            return Vec::new();
        };
        let apps = self.state.apps.clone();
        let events = self.runtime.event_sender.clone();
        let key = config.join("mimeapps.list");
        let work = move || {
            let find = |id: &str| apps.iter().find(|app| app.id == id);
            let done = match &choice {
                AppChoice::Default(kind, id) => {
                    find(id).map(|app| defaults::choose(&config, *kind, app))
                }
                AppChoice::Autostart(id, on) => Some(defaults::set_autostart(&config, id, *on)),
                AppChoice::AddAutostart(id) => {
                    find(id).map(|app| defaults::add_autostart(&config, &xdg::data_dirs(), app))
                }
                AppChoice::RemoveAutostart(id) => Some(defaults::remove_autostart(&config, id)),
            };
            let catalog = read_apps_catalog(&config);
            if let Some(events) = events {
                let _ = events.send(crate::state::ShellEvent::SettingsLoaded(Box::new(catalog)));
            }
            match done {
                Some(Err(err)) => {
                    warn!(%err, ?choice, "could not change the applications");
                    Err(err.to_string())
                }
                _ => Ok(()),
            }
        };
        let had_events = self.runtime.event_sender.is_some();
        self.write(
            super::writes::Target::Other,
            key,
            "Could not save the app setting",
            work,
        );
        if !had_events {
            self.read_default_apps();
        }
        let _ = now;
        Vec::new()
    }
}

fn read_apps_catalog(config: &std::path::Path) -> crate::state::SettingsData {
    let lists = defaults::lists(config, &xdg::data_dirs());
    let default_apps = Kind::ALL
        .map(|kind| (kind, defaults::chosen(kind, &lists)))
        .to_vec();
    let autostart = defaults::autostart(config);
    crate::state::SettingsData::DefaultApps {
        default_apps,
        autostart,
    }
}
