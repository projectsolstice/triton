//! Hardware keys arriving as `triton msg`.

use std::time::Instant;

use triton::{BackendMode, CliCommand, ShellEvent, TritonShell, parse_args};
use triton_services::{Command, SoundSource};

fn press(shell: &mut TritonShell, words: &[&str]) {
    press_at(shell, words, Instant::now());
}

fn press_at(shell: &mut TritonShell, words: &[&str], now: Instant) {
    let args = ["msg"].iter().chain(words).map(|w| (*w).to_owned());
    let Ok(CliCommand::Msg(msg)) = parse_args(args) else {
        panic!("{words:?} did not parse");
    };
    let (reply, _answer) = std::sync::mpsc::channel();
    let event = ShellEvent::Ipc {
        command: msg.command,
        reply,
    };
    let _ = shell.handle_event(event, now);
}

#[test]
fn volume_keys_step_unmute_and_show_the_level() {
    let mut shell = TritonShell::new(BackendMode::Fake);
    let start = shell.state().system.audio.volume;
    press(&mut shell, &["volume", "mute"]);
    press(&mut shell, &["volume", "up"]);
    assert_eq!(
        shell.sent_commands(),
        [
            Command::SetMuted(true),
            Command::SetMuted(false),
            Command::SetVolume(start + 5),
            Command::PlaySound {
                sound: SoundSource::Theme(vec!["audio-volume-change".to_owned()]),
                volume: 100,
            },
        ]
    );
    assert!(shell.state().osd.is_some());
}

#[test]
fn brightness_keys_never_reach_zero() {
    let mut shell = TritonShell::new(BackendMode::Fake);
    press(&mut shell, &["brightness", "0"]);
    assert_eq!(shell.sent_commands(), [Command::SetBrightness(1)]);
}

#[test]
fn brightness_down_holds_at_one_on_repeat_then_powers_off_on_fresh_press() {
    use std::time::Duration;
    use triton::testing::NiriAction;

    let mut shell = TritonShell::new(BackendMode::Fake);
    let mut now = Instant::now();
    // Ramp down to 1% with rapid key repeats (50 ms apart).
    for _ in 0..20 {
        press_at(&mut shell, &["brightness", "down"], now);
        now += Duration::from_millis(50);
    }
    // Simulate niri's default 600 ms initial key-repeat delay while still held.
    now += Duration::from_millis(600);
    press_at(&mut shell, &["brightness", "down"], now);
    assert_eq!(shell.state().system.brightness, Some(1));
    assert!(
        shell.sent_actions().is_empty(),
        "held key repeat (including 600 ms initial delay) must not flicker monitors off"
    );

    // Release and press Brightness Down deliberately after 900 ms -> monitors off.
    now += Duration::from_millis(900);
    press_at(&mut shell, &["brightness", "down"], now);
    assert_eq!(shell.sent_actions(), [NiriAction::PowerOffMonitors]);
    assert!(
        shell.state().osd.as_ref().is_none_or(|o| !o.visible),
        "OSD hides when powering off monitors"
    );
}

#[test]
fn do_not_disturb_survives_a_restart() {
    let dir = tempfile::tempdir().expect("tempdir");
    let file = dir.path().join("triton/dnd");
    let mut shell = TritonShell::new(BackendMode::Fake);
    shell.set_dnd_file(file.clone());
    press(&mut shell, &["dnd", "on"]);

    let mut next = TritonShell::new(BackendMode::Fake);
    next.set_dnd_file(file);
    assert!(next.state().inbox.dnd);
}

#[test]
fn idling_dims_then_blanks_and_input_restores() {
    use triton::testing::NiriAction;
    use triton_services::{Event, Idle};

    let mut shell = TritonShell::new(BackendMode::Fake);
    for step in [Idle::Waited(4), Idle::Waited(5), Idle::Active, Idle::Active] {
        let event = ShellEvent::Service(Event::Idle(step));
        let _ = shell.handle_event(event, Instant::now());
    }
    assert_eq!(
        shell.sent_commands(),
        [Command::SetBrightness(21), Command::SetBrightness(70)]
    );
    assert_eq!(shell.sent_actions(), [NiriAction::PowerOffMonitors]);
    assert!(shell.state().osd.is_none());
}
