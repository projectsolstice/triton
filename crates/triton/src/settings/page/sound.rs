//! The Sound page: GNOME-structured Output, Input, Applications, and Sounds
//! groups with `ComboRow` device/alert pickers and a drill-in System Sounds sub-page.

use crate::metric::settings as m;
use crate::settings::blocks::{
    Elements, Setting, chevron, group, level, placeholder, send, toggle,
};
use crate::settings::{SettingsMsg, State, Subpage};
use crate::shell::ShellMessage;
use crate::sounds::Sounds;
use crate::state::ShellState;
use crate::surfaces::panel::quick_settings::QsMessage;
use triton_design::icon::Icon;
use triton_engine::{Element, NodeKey, Spring, ViewContext, box_, row};
use triton_kit::{Button, ButtonSize, ButtonTone, ComboRow, button, combo_row, slider, switch};
use triton_services::{Audio, AudioDevice, AudioStream, Command};

type Message = Element<ShellMessage>;

pub(super) fn body(
    settings: &State,
    state: &ShellState,
    width: f32,
    ctx: &mut ViewContext<'_>,
) -> Elements {
    let audio = &state.system.audio;
    if !audio.available {
        return placeholder(Icon::VolumeOff, "No sound system", state);
    }
    let inner = width - 2.0 * m::ROW_PAD;
    let mut page = Elements::new();

    // ── Output ───────────────────────────────────────────────────────────────
    let mut output_rows = Elements::new();
    if let Some(picker) = device_combo(
        "settings-output-device",
        "Output device",
        &audio.outputs,
        QsMessage::SelectOutput,
        state,
        ctx,
    ) {
        output_rows.push(picker);
    }
    if let Some(output) = audio.outputs.iter().find(|d| d.is_default) {
        if let Some(port) = port_combo("settings-output-port", output, false, state, ctx) {
            output_rows.push(port);
        }
        if let Some(profile) = profile_combo(audio, output, state, ctx) {
            output_rows.push(profile);
        }
    }
    let volume = if audio.muted { 0 } else { audio.volume };
    let volume_level = level(
        "settings-volume",
        (volume, state.max_volume()),
        QsMessage::SetVolume,
        inner,
        state,
        ctx,
    );
    let mute = || ShellMessage::QuickSettings(QsMessage::ToggleMute);
    output_rows.push(
        Setting::new("Volume")
            .glyph(Icon::VolumeUp)
            .subtitle_tabular(if audio.muted {
                "Muted".to_owned()
            } else {
                format!("{volume}%")
            })
            .control(toggle("settings-sound", !audio.muted, mute, state, ctx))
            .below(volume_level)
            .build(state),
    );
    let amplify = state.prefs.over_amplify;
    output_rows.push(
        Setting::new("Over-amplification")
            .control(toggle(
                "settings-over-amplify",
                amplify,
                send(SettingsMsg::OverAmplify(!amplify)),
                state,
                ctx,
            ))
            .build(state),
    );
    output_rows.extend(speakers(audio, inner, state, ctx));
    page.push(group("Output", output_rows, state));

    // ── Input ────────────────────────────────────────────────────────────────
    if !audio.inputs.is_empty() {
        let mut input_rows = Elements::new();
        if let Some(picker) = device_combo(
            "settings-input-device",
            "Input device",
            &audio.inputs,
            QsMessage::SelectInput,
            state,
            ctx,
        ) {
            input_rows.push(picker);
        }
        if let Some(input) = audio.inputs.iter().find(|d| d.is_default)
            && let Some(port) = port_combo("settings-input-port", input, true, state, ctx)
        {
            input_rows.push(port);
        }
        let mic_vol = if audio.mic_muted { 0 } else { audio.mic_volume };
        let mic_slider = level(
            "settings-mic-volume",
            (mic_vol, 100),
            QsMessage::SetMicVolume,
            inner,
            state,
            ctx,
        );
        let mic_mute = || ShellMessage::QuickSettings(QsMessage::ToggleMicMute);
        input_rows.push(
            Setting::new("Input volume")
                .glyph(Icon::Mic)
                .subtitle_tabular(if audio.mic_muted {
                    "Muted".to_owned()
                } else {
                    format!("{mic_vol}%")
                })
                .control(toggle(
                    "settings-mic-mute",
                    !audio.mic_muted,
                    mic_mute,
                    state,
                    ctx,
                ))
                .below(mic_slider)
                .build(state),
        );
        if let Some(level) = settings.mic_level {
            input_rows.push(
                Setting::new("Input level")
                    .below(meter(level, inner, state, ctx))
                    .build(state),
            );
        }
        page.push(group("Input", input_rows, state));
    }

    // ── Applications ─────────────────────────────────────────────────────────
    if !audio.streams.is_empty() {
        let rows: Elements = audio
            .streams
            .iter()
            .map(|stream| app_volume(stream, width, state, ctx))
            .collect();
        page.push(group("Applications", rows, state));
    }

    // ── Sounds (Alerts + Event sounds drill-in) ──────────────────────────────
    let mut alerts = Elements::new();
    if !state.catalog.alerts.is_empty() {
        let held = state.alert.as_ref();
        let mut labels = vec!["None".to_owned()];
        let mut paths: Vec<Option<std::path::PathBuf>> = vec![None];
        let mut selected = 0usize;
        for (name, path) in &state.catalog.alerts {
            if held == Some(path) {
                selected = labels.len();
            }
            labels.push(name.clone());
            paths.push(Some(path.clone()));
        }
        alerts.push(combo_row(
            &state.theme,
            ctx,
            ComboRow::new(
                "settings-alert-sound",
                "Alert sound",
                labels,
                selected,
                move |idx| match paths.get(idx) {
                    Some(path) => ShellMessage::Settings(SettingsMsg::Alert(path.clone())),
                    None => ShellMessage::None,
                },
            ),
        ));
    }
    let alert_volume = audio.alert_volume.min(100);
    let alert_level = slider(
        triton_kit::Slider::new(
            NodeKey::named("settings-alert-volume"),
            f32::from(alert_volume) / 100.0,
            inner,
        ),
        &state.theme,
        ctx.widgets(),
        |v| {
            let percent = (v.clamp(0.0, 1.0) * 100.0).round() as u8;
            ShellMessage::Settings(SettingsMsg::Service(Command::SetAlertVolume(percent)))
        },
    );
    alerts.push(
        Setting::new("Alert volume")
            .subtitle_tabular(format!("{alert_volume}%"))
            .below(alert_level)
            .build(state),
    );
    let enabled_events = event_sounds_count(state);
    let events_sub = if enabled_events == 0 {
        "Off".to_owned()
    } else {
        format!("{enabled_events} enabled")
    };
    alerts.push(
        Setting::new("Event sounds")
            .subtitle(events_sub)
            .control(chevron(state))
            .on_click(
                NodeKey::named("settings-event-sounds"),
                SettingsMsg::OpenSubpage(Subpage::EventSounds),
            )
            .build(state),
    );
    page.push(group("Alerts", alerts, state));
    page
}

fn device_combo(
    key: &str,
    title: &str,
    devices: &[AudioDevice],
    select: fn(String) -> QsMessage,
    state: &ShellState,
    ctx: &mut ViewContext<'_>,
) -> Option<Message> {
    if devices.is_empty() {
        return None;
    }
    let selected = devices.iter().position(|d| d.is_default).unwrap_or(0);
    let labels: Vec<String> = devices.iter().map(|d| d.label.clone()).collect();
    let ids: Vec<String> = devices.iter().map(|d| d.id.clone()).collect();
    Some(combo_row(
        &state.theme,
        ctx,
        ComboRow::new(key, title, labels, selected, move |idx| {
            match ids.get(idx) {
                Some(id) => ShellMessage::QuickSettings(select(id.clone())),
                None => ShellMessage::None,
            }
        }),
    ))
}

fn port_combo(
    key: &str,
    device: &AudioDevice,
    input: bool,
    state: &ShellState,
    ctx: &mut ViewContext<'_>,
) -> Option<Message> {
    if device.ports.len() < 2 {
        return None;
    }
    let selected = device
        .ports
        .iter()
        .position(|p| Some(&p.name) == device.port.as_ref())
        .unwrap_or(0);
    let labels: Vec<String> = device.ports.iter().map(|p| p.label.clone()).collect();
    let names: Vec<String> = device.ports.iter().map(|p| p.name.clone()).collect();
    let device_id = device.id.clone();
    Some(combo_row(
        &state.theme,
        ctx,
        ComboRow::new(key, "Port", labels, selected, move |idx| {
            match names.get(idx) {
                Some(port) => ShellMessage::QuickSettings(QsMessage::SetPort(
                    input,
                    device_id.clone(),
                    port.clone(),
                )),
                None => ShellMessage::None,
            }
        }),
    ))
}

fn profile_combo(
    audio: &Audio,
    output: &AudioDevice,
    state: &ShellState,
    ctx: &mut ViewContext<'_>,
) -> Option<Message> {
    let card = audio.card_of(output).filter(|c| c.profiles.len() > 1)?;
    let selected = card
        .profiles
        .iter()
        .position(|p| p.name == card.active)
        .unwrap_or(0);
    let labels: Vec<String> = card
        .profiles
        .iter()
        .map(|p| {
            if p.name.starts_with("a2dp") {
                "Music (A2DP)".to_owned()
            } else if p.name.starts_with("headset") {
                "Calls (Headset)".to_owned()
            } else {
                p.label.clone()
            }
        })
        .collect();
    let names: Vec<String> = card.profiles.iter().map(|p| p.name.clone()).collect();
    let card_name = card.name.clone();
    Some(combo_row(
        &state.theme,
        ctx,
        ComboRow::new(
            "settings-output-profile",
            "Profile",
            labels,
            selected,
            move |idx| match names.get(idx) {
                Some(profile) => ShellMessage::QuickSettings(QsMessage::SetCardProfile(
                    card_name.clone(),
                    profile.clone(),
                )),
                None => ShellMessage::None,
            },
        ),
    ))
}

fn event_sounds_count(state: &ShellState) -> usize {
    let s = state.prefs.sounds;
    let has_battery = state.system.power.battery.is_some();
    usize::from(s.notifications)
        + usize::from(s.volume)
        + usize::from(has_battery && s.charger)
        + usize::from(has_battery && s.low_battery)
}

/// System Sounds sub-page: which of the shell's own sounds play.
pub(super) fn event_sounds_body(state: &ShellState, ctx: &mut ViewContext<'_>) -> Elements {
    let held = state.prefs.sounds;
    type Flip = fn(&mut Sounds) -> &mut bool;
    let mut rows: Vec<(&'static str, &'static str, Flip)> = vec![
        ("settings-sound-notifications", "New notification", |s| {
            &mut s.notifications
        }),
        ("settings-sound-volume", "Volume changed", |s| &mut s.volume),
    ];
    if state.system.power.battery.is_some() {
        rows.push(("settings-sound-charger", "Charger connected", |s| {
            &mut s.charger
        }));
        rows.push(("settings-sound-battery", "Low battery", |s| {
            &mut s.low_battery
        }));
    }
    let items: Elements = rows
        .into_iter()
        .map(|(key, title, flip)| {
            let mut next = held;
            let on = *flip(&mut next);
            *flip(&mut next) = !on;
            Setting::new(title)
                .control(toggle(key, on, send(SettingsMsg::Sounds(next)), state, ctx))
                .build(state)
        })
        .collect();
    vec![group("", items, state)]
}

/// Balance and a test of each speaker of the default output.
fn speakers(audio: &Audio, width: f32, state: &ShellState, ctx: &mut ViewContext<'_>) -> Elements {
    let mut rows = Elements::new();
    let sides = |side: &str| audio.channels.iter().any(|c| c.contains(side));
    if sides("left") && sides("right") {
        let balance = audio.balance;
        let about = match balance {
            0 => "Centered".to_owned(),
            b if b < 0 => format!("{}% left", b.unsigned_abs()),
            b => format!("{b}% right"),
        };
        let level = slider(
            triton_kit::Slider::new(
                NodeKey::named("settings-balance"),
                (f32::from(balance) + 100.0) / 200.0,
                width,
            ),
            &state.theme,
            ctx.widgets(),
            |v| {
                let balance = (v.clamp(0.0, 1.0) * 200.0 - 100.0).round() as i8;
                let balance = if balance.abs() < 4 { 0 } else { balance };
                ShellMessage::Settings(SettingsMsg::Service(Command::SetBalance(balance)))
            },
        );
        rows.push(
            Setting::new("Balance")
                .subtitle_tabular(about)
                .below(level)
                .build(state),
        );
    }
    if !audio.channels.is_empty() {
        let tests = audio.channels.iter().map(|position| {
            button(
                &state.theme,
                ctx.widgets(),
                Button::new(format!("settings-test-{position}"), speaker_name(position))
                    .tone(ButtonTone::Tonal)
                    .size(ButtonSize::S)
                    .on_click(send(SettingsMsg::Service(Command::TestSpeaker(
                        position.clone(),
                    )))),
            )
        });
        let buttons = row().w(width).wrap().gap(m::ROW_GAP).children(tests);
        rows.push(Setting::new("Test").below(buttons).build(state));
    }
    rows
}

fn speaker_name(position: &str) -> String {
    let named = match position {
        "mono" => "Mono",
        "front-left" => "Left",
        "front-right" => "Right",
        "front-center" => "Center",
        "lfe" => "Subwoofer",
        "rear-left" => "Rear left",
        "rear-right" => "Rear right",
        "rear-center" => "Rear center",
        "side-left" => "Side left",
        "side-right" => "Side right",
        other => {
            let mut name = other.replace('-', " ");
            if let Some(first) = name.get_mut(..1) {
                first.make_ascii_uppercase();
            }
            return name;
        }
    };
    named.to_owned()
}

fn meter(level: u8, width: f32, state: &ShellState, ctx: &mut ViewContext<'_>) -> Message {
    let scheme = &state.theme.scheme;
    let height = 8.0;
    let target = width * f32::from(level.min(100)) / 100.0;
    let fill = ctx
        .anim
        .spring_px("settings-mic-meter", target, Spring::EFFECTS);
    box_()
        .w(width)
        .h(height)
        .pill(height)
        .clip()
        .bg(scheme.secondary_container)
        .child(
            box_()
                .w(fill.clamp(0.0, width))
                .h(height)
                .pill(height)
                .bg(scheme.primary),
        )
}

fn app_volume(
    stream: &AudioStream,
    width: f32,
    state: &ShellState,
    ctx: &mut ViewContext<'_>,
) -> Message {
    let (index, muted) = (stream.index, stream.muted);
    let volume = if muted { 0 } else { stream.volume.min(100) };
    let level = slider(
        triton_kit::Slider::new(
            NodeKey::named(&format!("settings-stream-{index}")),
            f32::from(volume) / 100.0,
            width - 2.0 * m::ROW_PAD,
        ),
        &state.theme,
        ctx.widgets(),
        move |v| {
            let percent = (v.clamp(0.0, 1.0) * 100.0).round() as u8;
            let command = Command::SetStreamVolume(index, percent);
            ShellMessage::Settings(SettingsMsg::Service(command))
        },
    );
    let mute = switch(
        triton_kit::Switch {
            key: NodeKey::named(&format!("settings-stream-mute-{index}")),
            checked: !muted,
            disabled: false,
        },
        &state.theme,
        ctx.widgets(),
        send(SettingsMsg::Service(Command::SetStreamMuted(index, !muted))),
    );
    let about = if muted {
        "Muted".to_owned()
    } else {
        format!("{volume}%")
    };
    Setting::new(stream.app.clone())
        .subtitle_tabular(about)
        .control(mute)
        .below(level)
        .build(state)
}
