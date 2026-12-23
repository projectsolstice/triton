//! The Power page: compact GNOME-style `ComboRow` dropdowns for idle/suspend
//! and button actions instead of walls of stacked segmented controls.

use crate::niri::input::PowerKey;
use crate::prefs::{BLANK_CHOICES, DIM_CHOICES, LOCKED_OFF_CHOICES, SUSPEND_CHOICES, SuspendAfter};
use crate::settings::SettingsMsg;
use crate::settings::blocks::{Elements, Setting, choice, group, send, toggle};
use crate::shell::ShellMessage;
use crate::state::ShellState;
use triton_design::icon::Icon;
use triton_engine::{Element, NodeKey, ViewContext};
use triton_kit::{ComboRow, combo_row};
use triton_services::PowerProfile;

type Message = Element<ShellMessage>;

pub(super) fn body(state: &ShellState, ctx: &mut ViewContext<'_>) -> Elements {
    let power = &state.system.power;
    let mut page = Elements::new();
    if let Some(battery) = &power.battery {
        let mut charge = format!("{}%", battery.percent);
        if battery.charging {
            charge.push_str(" · charging");
        }
        if let Some(minutes) = battery.seconds_left.map(|s| s.div_ceil(60)) {
            let (hours, minutes) = (minutes / 60, minutes % 60);
            let until = if battery.charging {
                "until full"
            } else {
                "left"
            };
            charge.push_str(&format!(" · {hours} h {minutes:02} min {until}"));
        }
        let row = Setting::new("Battery")
            .glyph(Icon::BatteryFull)
            .subtitle(charge)
            .build(state);
        let mut rows = vec![row];
        if let Some(held) = power.charge_limit {
            rows.push(charge_limit(held, state));
        }
        if let Some(action) = power.critical_action.as_deref() {
            rows.push(critical_action(action, state));
        }
        page.push(group("", rows, state));
    }
    let mut rows: Elements = power
        .profiles
        .iter()
        .map(|&profile| profile_row(profile, power.active_profile == Some(profile), state))
        .collect();
    if power.battery.is_some() && power.profiles.contains(&PowerProfile::PowerSaver) {
        rows.push(low_battery_saver(state, ctx));
    }
    if !rows.is_empty() {
        page.push(group("Power mode", rows, state));
    }
    if !state.system.kept_awake.is_empty() {
        page.push(kept_awake(state));
    }
    page.push(screen_idle(state, ctx));
    page.push(suspend(state, ctx));
    page.push(buttons(state, ctx));
    page
}

fn combo_options<T: Copy + PartialEq + 'static>(
    key: &str,
    title: &str,
    options: Vec<(String, T)>,
    held: T,
    to_msg: impl Fn(T) -> SettingsMsg + 'static,
    state: &ShellState,
    ctx: &mut ViewContext<'_>,
) -> Message {
    let selected = options.iter().position(|(_, v)| *v == held).unwrap_or(0);
    let labels: Vec<String> = options.iter().map(|(l, _)| l.clone()).collect();
    let values: Vec<T> = options.into_iter().map(|(_, v)| v).collect();
    combo_row(
        &state.theme,
        ctx,
        ComboRow::new(key, title, labels, selected, move |idx| {
            match values.get(idx) {
                Some(&v) => ShellMessage::Settings(to_msg(v)),
                None => ShellMessage::None,
            }
        }),
    )
}

fn low_battery_saver(state: &ShellState, ctx: &mut ViewContext<'_>) -> Message {
    let on = state.prefs.low_battery_saver;
    let mut row = Setting::new("Automatic power saver").control(toggle(
        "settings-low-battery-saver",
        on,
        send(SettingsMsg::LowBatterySaver(!on)),
        state,
        ctx,
    ));
    if state.system.power.saver_held {
        row = row.subtitle("Active on low battery");
    }
    row.build(state)
}

fn critical_action(action: &str, state: &ShellState) -> Message {
    let does = match action {
        "PowerOff" => "Power off",
        "Hibernate" => "Hibernate",
        "HybridSleep" => "Hybrid sleep",
        "Suspend" => "Suspend",
        other => other,
    };
    Setting::new("When the battery is nearly empty")
        .subtitle(does)
        .build(state)
}

fn kept_awake(state: &ShellState) -> Message {
    let rows: Elements = state
        .system
        .kept_awake
        .iter()
        .map(|inhibitor| {
            Setting::new(inhibitor.who.as_str())
                .subtitle(inhibitor.why.as_str())
                .build(state)
        })
        .collect();
    group("Kept awake by", rows, state)
}

fn charge_limit(held: u8, state: &ShellState) -> Message {
    let options = [80, 90, 100].map(|percent| {
        let label = if percent == 100 {
            "Full".to_owned()
        } else {
            format!("{percent}%")
        };
        let msg = SettingsMsg::ChargeLimit(percent);
        (label, percent == held, msg)
    });
    Setting::new("Charge limit")
        .below(choice("settings-charge-limit", options, state))
        .build(state)
}

fn profile_row(profile: PowerProfile, active: bool, state: &ShellState) -> Message {
    let title = match profile {
        PowerProfile::PowerSaver => "Power saver",
        PowerProfile::Balanced => "Balanced",
        PowerProfile::Performance => "Performance",
    };
    let glyph = if active {
        Icon::CheckCircle
    } else {
        Icon::Bolt
    };
    Setting::new(title)
        .glyph(glyph)
        .selected(active)
        .on_click(
            NodeKey::named(&format!("settings-profile-{title}")),
            SettingsMsg::PowerProfile(profile),
        )
        .build(state)
}

fn minutes_label(minutes: u32) -> String {
    match minutes {
        0 => "Never".to_owned(),
        60 => "1 hour".to_owned(),
        m => format!("{m} min"),
    }
}

fn screen_idle(state: &ShellState, ctx: &mut ViewContext<'_>) -> Message {
    let (dim, blank) = (state.prefs.dim_after, state.prefs.blank_after);
    let mut rows = Elements::new();
    if state.system.brightness.is_some() {
        let opts = DIM_CHOICES
            .into_iter()
            .map(|m| (minutes_label(m), m))
            .collect();
        rows.push(combo_options(
            "settings-dim",
            "Dim screen",
            opts,
            dim,
            move |m| SettingsMsg::Idle(m, blank),
            state,
            ctx,
        ));
    }
    let blank_opts = BLANK_CHOICES
        .into_iter()
        .map(|m| (minutes_label(m), m))
        .collect();
    rows.push(combo_options(
        "settings-blank",
        "Turn off screen",
        blank_opts,
        blank,
        move |m| SettingsMsg::Idle(dim, m),
        state,
        ctx,
    ));

    let held = state.prefs.locked_off;
    let soon = |minutes: u32| match minutes {
        0 => "As usual".to_owned(),
        m => format!("{m} min"),
    };
    if state.system.power.battery.is_some() {
        let opts = LOCKED_OFF_CHOICES
            .into_iter()
            .map(|m| (soon(m), m))
            .collect();
        rows.push(combo_options(
            "settings-locked-off-battery",
            "Screen off once locked, on battery",
            opts,
            held.battery,
            move |battery| SettingsMsg::LockedOff(SuspendAfter { battery, ..held }),
            state,
            ctx,
        ));
    }
    let opts = LOCKED_OFF_CHOICES
        .into_iter()
        .map(|m| (soon(m), m))
        .collect();
    let title = if state.system.power.battery.is_some() {
        "Screen off once locked, plugged in"
    } else {
        "Screen off once locked"
    };
    rows.push(combo_options(
        "settings-locked-off-mains",
        title,
        opts,
        held.mains,
        move |mains| SettingsMsg::LockedOff(SuspendAfter { mains, ..held }),
        state,
        ctx,
    ));
    group("When idle", rows, state)
}

fn suspend(state: &ShellState, ctx: &mut ViewContext<'_>) -> Message {
    let held = state.prefs.suspend;
    let mut rows = Vec::new();
    if state.system.power.battery.is_some() {
        let opts = SUSPEND_CHOICES
            .into_iter()
            .map(|m| (minutes_label(m), m))
            .collect();
        rows.push(combo_options(
            "settings-suspend-battery",
            "On battery",
            opts,
            held.battery,
            move |battery| SettingsMsg::SuspendAfter(SuspendAfter { battery, ..held }),
            state,
            ctx,
        ));
    }
    let opts = SUSPEND_CHOICES
        .into_iter()
        .map(|m| (minutes_label(m), m))
        .collect();
    rows.push(combo_options(
        "settings-suspend-mains",
        "Plugged in",
        opts,
        held.mains,
        move |mains| SettingsMsg::SuspendAfter(SuspendAfter { mains, ..held }),
        state,
        ctx,
    ));
    group("Suspend when idle", rows, state)
}

fn buttons(state: &ShellState, ctx: &mut ViewContext<'_>) -> Message {
    let mut rows = Elements::new();
    if state.system.power.battery.is_some() {
        let held = state.prefs.lid_suspends;
        rows.push(combo_options(
            "settings-lid",
            "Lid close",
            vec![
                ("Suspend".to_owned(), true),
                ("Do nothing".to_owned(), false),
            ],
            held,
            SettingsMsg::LidSuspends,
            state,
            ctx,
        ));
    }
    let held = state.input.power_key;
    rows.push(combo_options(
        "settings-power-key",
        "Power button",
        vec![
            ("Suspend".to_owned(), PowerKey::Suspend),
            ("Power menu".to_owned(), PowerKey::Menu),
            ("Do nothing".to_owned(), PowerKey::Nothing),
        ],
        held,
        SettingsMsg::PowerKey,
        state,
        ctx,
    ));
    group("Buttons", rows, state)
}
