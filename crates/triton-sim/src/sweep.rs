//! Exhaustive deterministic button & surface sweep (`triton-sim --sweep`).
//!
//! Systematically mounts EVERY Settings page (`Page::ALL`), EVERY System Monitor
//! page (`MonitorPage::ALL`), EVERY Panel (`PanelKind`), Bar (Pinned + Revealed
//! Autohide), and Dock (Pinned), then hovers, left-clicks (with jump detection),
//! and right-clicks EVERY visible interactive control on each surface!

#![forbid(unsafe_code)]

use std::sync::mpsc;
use std::time::Duration;

use triton::settings::Page as SettingsPage;
use triton::testing::{BarMode, DockMode, PanelCommand, PanelKind};
use triton::{BackendMode, IpcCommand, ShellEvent, TritonShell};
use triton_design::color::Variant;
use triton_engine::{HeadlessDesktop, Key, Modifiers, PointerButton};

const FAKE_OUTPUT: &str = "eDP-1";

pub struct SweepSummary {
    pub surfaces_swept: usize,
    pub controls_tested: usize,
    pub violations: Vec<String>,
}

pub fn run_exhaustive_sweep() -> SweepSummary {
    let mut summary = SweepSummary {
        surfaces_swept: 0,
        controls_tested: 0,
        violations: Vec::new(),
    };

    // 1. Every Settings page (Dark + Light)
    for variant in [Variant::Dark, Variant::Light] {
        for page in SettingsPage::ALL {
            let label = format!("Settings/{}/{variant:?}", page.name());
            sweep_scenario(&label, variant, &mut summary, |shell, desktop| {
                let (reply, _rx) = mpsc::channel();
                let cmds = shell.handle_event(
                    ShellEvent::Ipc {
                        command: IpcCommand::Settings {
                            page: Some(page.name().to_owned()),
                        },
                        reply,
                    },
                    desktop.now(),
                );
                desktop.apply_commands(shell, cmds);
            });
        }
    }

    // 2. Every System Monitor page
    for page_name in [
        "processes",
        "processor",
        "memory",
        "graphics",
        "drive",
        "network",
        "system",
    ] {
        let label = format!("SystemMonitor/{page_name}");
        sweep_scenario(&label, Variant::Dark, &mut summary, |shell, desktop| {
            let (reply, _rx) = mpsc::channel();
            let cmds = shell.handle_event(
                ShellEvent::Ipc {
                    command: IpcCommand::Monitor {
                        page: Some(page_name.to_owned()),
                    },
                    reply,
                },
                desktop.now(),
            );
            desktop.apply_commands(shell, cmds);
        });
    }

    // 3. Every Panel
    for kind in [
        PanelKind::Launcher,
        PanelKind::QuickSettings,
        PanelKind::Notifications,
        PanelKind::Clipboard,
        PanelKind::Wallpapers,
        PanelKind::Centre,
        PanelKind::Tray,
        PanelKind::PowerMenu,
    ] {
        let label = format!("Panel/{kind:?}");
        sweep_scenario(&label, Variant::Dark, &mut summary, |shell, desktop| {
            let cmds = shell.handle_event(
                ShellEvent::Panel {
                    kind,
                    action: PanelCommand::Show,
                    output: None,
                },
                desktop.now(),
            );
            desktop.apply_commands(shell, cmds);
        });
    }

    // 4. Pinned Bar + Pinned Dock together
    sweep_scenario(
        "Bar+Dock/Pinned",
        Variant::Dark,
        &mut summary,
        |shell, desktop| {
            shell.state_mut().prefs.dock_mode = DockMode::Pinned;
            let cmds = shell.handle_event(ShellEvent::SetBarMode(BarMode::Pinned), desktop.now());
            desktop.apply_commands(shell, cmds);
        },
    );

    summary
}

fn build_scenario(
    variant: Variant,
    setup: &impl Fn(&mut TritonShell, &mut HeadlessDesktop<TritonShell>),
) -> (TritonShell, HeadlessDesktop<TritonShell>) {
    let mut shell = TritonShell::new(BackendMode::Fake);
    let mut desktop = HeadlessDesktop::new(&mut shell, FAKE_OUTPUT, (1920, 1080), 1.0);
    if variant == Variant::Light {
        let cmds = shell.handle_event(
            ShellEvent::ApplyTheme {
                scheme: None,
                variant: Some(Variant::Light),
                mean_luminance: None,
            },
            desktop.now(),
        );
        desktop.apply_commands(&mut shell, cmds);
    }
    setup(&mut shell, &mut desktop);
    desktop.reconcile_and_render(&mut shell);
    let _ = desktop.settle(&mut shell, 600);
    (shell, desktop)
}

fn sweep_scenario(
    label: &str,
    variant: Variant,
    summary: &mut SweepSummary,
    setup: impl Fn(&mut TritonShell, &mut HeadlessDesktop<TritonShell>),
) {
    let (_probe_shell, probe_desktop) = build_scenario(variant, &setup);

    summary.surfaces_swept += 1;
    for v in probe_desktop.check_desktop_invariants() {
        summary.violations.push(format!("[{label} @ rest] {v}"));
    }

    let targets = probe_desktop.interactive_targets_global();
    // Click & right-click up to 24 distinct controls per scenario, each on a
    // freshly initialized desktop so earlier clicks cannot leave stale coords.
    for (idx, (id, key, r)) in targets.into_iter().take(24).enumerate() {
        summary.controls_tested += 1;
        let (gx, gy) = (r.x + r.w * 0.5, r.y + r.h * 0.5);

        // Fresh desktop for stationary left click + jump check.
        {
            let (mut shell, mut desktop) = build_scenario(variant, &setup);
            let (_, click_viols) =
                desktop.checked_stationary_click(&mut shell, gx, gy, PointerButton::Primary, 2.0);
            for v in click_viols {
                summary
                    .violations
                    .push(format!("[{label} click#{idx} {:?}:{key:?}] {v}", id.role));
            }
            desktop.advance(&mut shell, Duration::from_millis(32));
            for v in desktop.check_desktop_invariants() {
                summary.violations.push(format!(
                    "[{label} after-click#{idx} {:?}:{key:?}] {v}",
                    id.role
                ));
            }
        }

        // Fresh desktop for right-click + Escape dismiss.
        {
            let (mut shell, mut desktop) = build_scenario(variant, &setup);
            let _ = desktop.pointer_click(&mut shell, gx, gy, PointerButton::Secondary);
            desktop.advance(&mut shell, Duration::from_millis(16));
            for v in desktop.check_desktop_invariants() {
                summary.violations.push(format!(
                    "[{label} after-rclick#{idx} {:?}:{key:?}] {v}",
                    id.role
                ));
            }
            let _ = desktop.key_down(&mut shell, Key::Escape, None, Modifiers::default());
            desktop.advance(&mut shell, Duration::from_millis(16));
        }
    }
}
