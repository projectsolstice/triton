//! The Date & Time page.

use super::system::{searched, service};
use crate::settings::SystemField as Field;
use crate::settings::blocks::{Elements, Setting, choice, group, switch_row};
use crate::settings::{SettingsMsg, State};
use crate::state::ShellState;
use triton_engine::ViewContext;
use triton_services::Command;

pub(super) fn body(settings: &State, state: &ShellState, ctx: &mut ViewContext<'_>) -> Elements {
    let mut rows = Vec::new();
    if let Some(time) = &state.system.time {
        let auto = state.prefs.auto_zone;
        if time.can_ntp {
            rows.push(switch_row(
                "settings-ntp",
                "Set time automatically",
                Some("From the network"),
                time.ntp,
                service(Command::SetNtp(!time.ntp)),
                state,
                ctx,
            ));
        }
        rows.push(switch_row(
            "settings-auto-zone",
            "Set time zone automatically",
            Some("From your location"),
            auto,
            SettingsMsg::AutoZone(!auto),
            state,
            ctx,
        ));
        let held = time.zone.replace('_', " ");
        if auto {
            rows.push(Setting::new("Time zone").subtitle(held).build(state));
        } else {
            let all = state
                .catalog
                .zones
                .iter()
                .map(|zone| (zone.as_str(), zone.replace('_', " ")));
            rows.push(searched(
                Field::Zone,
                "Time zone",
                held,
                all,
                |zone| service(Command::SetTimezone(zone.to_owned())),
                (settings, state),
                ctx,
            ));
        }
    }
    let twelve = state.prefs.twelve_hour;
    let options = [(false, "24-hour"), (true, "AM / PM")].map(|(value, label)| {
        (
            label.to_owned(),
            value == twelve,
            SettingsMsg::TwelveHour(value),
        )
    });
    let format = Setting::new("Time format")
        .below(choice("settings-time-format", options, state))
        .build(state);
    rows.push(format);
    vec![group("", rows, state)]
}
