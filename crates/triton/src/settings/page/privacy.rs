//! The Privacy & Security page.

use crate::housekeeping::PURGE_DAYS;
use crate::prefs::LOCK_DELAYS;
use crate::settings::SettingsMsg;
use crate::settings::blocks::{Elements, group, send, switch_row};
use crate::shell::{Privacy, ShellMessage};
use crate::state::ShellState;
use triton_design::icon::Icon;
use triton_engine::{Element, ViewContext};
use triton_kit::{ComboRow, SwitchRow, combo_row};

pub(super) fn body(state: &ShellState, ctx: &mut ViewContext<'_>) -> Elements {
    let set = SettingsMsg::Privacy;
    let mut lock = vec![triton_kit::switch_row(
        &state.theme,
        ctx,
        SwitchRow::new(
            "settings-auto-lock",
            "Automatic screen lock",
            state.prefs.auto_lock,
            send(set(Privacy::AutoLock(!state.prefs.auto_lock))),
        )
        .icon(Icon::Lock),
    )];
    if state.prefs.auto_lock {
        let selected = LOCK_DELAYS
            .iter()
            .position(|&s| s == state.prefs.lock_delay)
            .unwrap_or(0);
        let labels: Vec<String> = LOCK_DELAYS
            .into_iter()
            .map(|seconds| match seconds {
                0 => "Instant".to_owned(),
                s if s < 60 => format!("{s} s"),
                s => format!("{} min", s / 60),
            })
            .collect();
        lock.push(combo_row(
            &state.theme,
            ctx,
            ComboRow::new(
                "settings-lock-delay",
                "Lock delay",
                labels,
                selected,
                |idx| match LOCK_DELAYS.get(idx) {
                    Some(&seconds) => {
                        ShellMessage::Settings(SettingsMsg::Privacy(Privacy::LockDelay(seconds)))
                    }
                    None => ShellMessage::None,
                },
            ),
        ));
    }
    lock.push(switch_row(
        "settings-lock-suspend",
        "Lock on suspend",
        None,
        state.prefs.lock_on_suspend,
        set(Privacy::LockOnSuspend(!state.prefs.lock_on_suspend)),
        state,
        ctx,
    ));
    vec![group("Screen lock", lock, state), purge(state, ctx)]
}

fn purge(state: &ShellState, ctx: &mut ViewContext<'_>) -> Element<ShellMessage> {
    let set = SettingsMsg::Privacy;
    let held = state.prefs.purge;
    let mut rows = vec![
        triton_kit::switch_row(
            &state.theme,
            ctx,
            SwitchRow::new(
                "settings-purge-trash",
                "Empty trash automatically",
                held.trash,
                send(set(Privacy::EmptyTrash(!held.trash))),
            )
            .icon(Icon::DeleteSweep),
        ),
        switch_row(
            "settings-purge-temp",
            "Delete temporary files automatically",
            None,
            held.temp,
            set(Privacy::DeleteTempFiles(!held.temp)),
            state,
            ctx,
        ),
    ];
    if held.trash || held.temp {
        let selected = PURGE_DAYS
            .iter()
            .position(|&d| d == held.after_days)
            .unwrap_or(0);
        let labels: Vec<String> = PURGE_DAYS
            .into_iter()
            .map(|days| match days {
                0 => "1 hour".to_owned(),
                1 => "1 day".to_owned(),
                d => format!("{d} days"),
            })
            .collect();
        rows.push(combo_row(
            &state.theme,
            ctx,
            ComboRow::new(
                "settings-purge-after",
                "Delete after",
                labels,
                selected,
                |idx| match PURGE_DAYS.get(idx) {
                    Some(&days) => {
                        ShellMessage::Settings(SettingsMsg::Privacy(Privacy::DeleteAfter(days)))
                    }
                    None => ShellMessage::None,
                },
            ),
        ));
    }
    group("Trash & temporary files", rows, state)
}
