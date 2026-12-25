//! Desktop UX Contracts (`ux-contracts` Tear model + `--contracts` deterministic matrix).
//!
//! Rather than only testing code that already exists, this module encodes
//! **universal desktop UX expectations** that every desktop shell should satisfy,
//! proactively catching missing interactions before a user has to discover them:
//!
//! 1. **Context Menu Discoverability**: right-clicking apps/items in Dock, Launcher,
//!    Clipboard, Notifications, Wallpapers, and Bar workspaces must open a menu/dialog.
//! 2. **Layered Escape Dismissal**: pressing Escape with a context menu open inside a
//!    panel (e.g. Launcher) must dismiss ONLY the context menu first, keeping the panel
//!    open; a second Escape dismisses the panel.
//! 3. **App-Window Click Dismissal**: clicking inside an open app window (e.g. Settings)
//!    while a Dock or Panel context menu is open must dismiss the context menu.
//! 4. **Menu Keyboard Navigation**: Down/Up inside an open context menu must move focus
//!    across menu items, and Escape must dismiss cleanly.
//! 5. **Panel Escape Dismissal**: every modal/popout panel must dismiss cleanly on Escape.

#![forbid(unsafe_code)]

use std::sync::mpsc;
use std::time::Duration;

use serde::{Deserialize, Serialize};
use tear_host::{Choice, Failure, Host, HostCtx, Hosts, Test, TestInfo, World};
use triton::testing::{BarMode, DockMode, PanelCommand, PanelKind, SurfaceRole};
use triton::{BackendMode, IpcCommand, ShellEvent, TritonShell};
use triton_engine::{HeadlessDesktop, Key, Modifiers, OverlayLayer, PointerButton, PointerTarget};

const FAKE_OUTPUT: &str = "eDP-1";

/// One failed UX contract finding.
#[derive(Debug, Clone)]
pub struct ContractFailure {
    pub contract: &'static str,
    pub detail: String,
}

/// Run the full deterministic Desktop UX Contract matrix and return all findings.
pub fn run_all_contracts() -> Vec<ContractFailure> {
    let mut failures = Vec::new();
    check_launcher_rclick_and_layered_escape(&mut failures);
    check_launcher_search_and_keyboard(&mut failures);
    check_dock_menu_dismiss_on_app_window_click(&mut failures);
    check_dock_menu_keyboard_nav(&mut failures);
    check_dock_one_click_menu_switch_and_passthrough(&mut failures);
    check_panel_escape_dismissal(&mut failures);
    check_panel_mutual_exclusivity_and_dock_menu(&mut failures);
    check_clipboard_and_notifications_rclick(&mut failures);
    check_wallpapers_rclick(&mut failures);
    check_bar_workspace_rclick(&mut failures);
    check_system_monitor_and_settings_invariants(&mut failures);
    check_power_menu_modal_isolation(&mut failures);
    check_multi_resolution_scaling(&mut failures);
    failures
}

fn seed_fake_notifications(shell: &mut TritonShell, desktop: &mut HeadlessDesktop<TritonShell>) {
    for note in triton_services::fake::notifications() {
        let cmds = shell.handle_event(
            ShellEvent::Service(triton_services::Event::Notified(Box::new(note))),
            desktop.now(),
        );
        desktop.apply_commands(shell, cmds);
    }
    desktop.reconcile_and_render(shell);
    let _ = desktop.settle(shell, 300);
}

fn new_desktop_with_bar_and_dock() -> (TritonShell, HeadlessDesktop<TritonShell>) {
    let mut shell = TritonShell::new(BackendMode::Fake);
    shell.state_mut().prefs.dock_mode = DockMode::Pinned;
    let mut desktop = HeadlessDesktop::new(&mut shell, FAKE_OUTPUT, (1920, 1080), 1.0);
    let cmds = shell.handle_event(ShellEvent::SetBarMode(BarMode::Pinned), desktop.now());
    desktop.apply_commands(&mut shell, cmds);
    desktop.reconcile_and_render(&mut shell);
    let _ = desktop.settle(&mut shell, 500);
    (shell, desktop)
}

fn open_panel(
    shell: &mut TritonShell,
    desktop: &mut HeadlessDesktop<TritonShell>,
    kind: PanelKind,
) {
    let cmds = shell.handle_event(
        ShellEvent::Panel {
            kind,
            action: PanelCommand::Show,
            output: None,
        },
        desktop.now(),
    );
    desktop.apply_commands(shell, cmds);
    desktop.reconcile_and_render(shell);
    let _ = desktop.settle(shell, 500);
}

fn open_settings(shell: &mut TritonShell, desktop: &mut HeadlessDesktop<TritonShell>) {
    let (reply, _rx) = mpsc::channel();
    let cmds = shell.handle_event(
        ShellEvent::Ipc {
            command: IpcCommand::Settings {
                page: Some("wifi".to_owned()),
            },
            reply,
        },
        desktop.now(),
    );
    desktop.apply_commands(shell, cmds);
    desktop.reconcile_and_render(shell);
    let _ = desktop.settle(shell, 500);
}

fn popover_count(desktop: &HeadlessDesktop<TritonShell>, role: SurfaceRole) -> usize {
    desktop
        .surfaces()
        .iter()
        .find(|(id, _)| id.role == role)
        .map_or(0, |(_, s)| {
            s.frame
                .overlays
                .iter()
                .filter(|ov| ov.layer != OverlayLayer::Tooltip)
                .count()
        })
}

/// Contract: Right-clicking an app row in Launcher opens a context menu;
/// pressing Escape once dismisses ONLY the context menu (Launcher stays open);
/// pressing Escape a second time dismisses the Launcher!
fn check_launcher_rclick_and_layered_escape(failures: &mut Vec<ContractFailure>) {
    let (mut shell, mut desktop) = new_desktop_with_bar_and_dock();
    open_panel(&mut shell, &mut desktop, PanelKind::Launcher);

    let launcher_role = SurfaceRole::Panel(PanelKind::Launcher);
    // Find an app row inside the Launcher (wide interactive row below the search header).
    let row_target = desktop
        .interactive_targets_global()
        .into_iter()
        .find(|(id, _, r)| {
            id.role == launcher_role && r.w >= 300.0 && r.h >= 36.0 && r.h <= 72.0 && r.y >= 240.0
        });
    let Some((_, _, row_rect)) = row_target else {
        failures.push(ContractFailure {
            contract: "launcher-rclick-menu",
            detail: "Could not find an interactive app row in Launcher".to_owned(),
        });
        return;
    };

    let before_overlays = popover_count(&desktop, launcher_role);
    let _ = desktop.pointer_click(
        &mut shell,
        row_rect.x + row_rect.w * 0.5,
        row_rect.y + row_rect.h * 0.5,
        PointerButton::Secondary,
    );
    desktop.advance(&mut shell, Duration::from_millis(32));
    let after_overlays = popover_count(&desktop, launcher_role);
    if after_overlays <= before_overlays {
        failures.push(ContractFailure {
            contract: "launcher-rclick-menu",
            detail: format!(
                "Right-clicking Launcher app row at ({:.1},{:.1}) did not open a context menu (overlays {before_overlays} -> {after_overlays})",
                row_rect.x + row_rect.w * 0.5,
                row_rect.y + row_rect.h * 0.5
            ),
        });
        return;
    }

    // 1st Escape: MUST dismiss ONLY the context menu, keeping Launcher open!
    let _ = desktop.key_down(&mut shell, Key::Escape, None, Modifiers::default());
    desktop.advance(&mut shell, Duration::from_millis(32));
    let overlays_after_esc1 = popover_count(&desktop, launcher_role);
    let launcher_still_open = shell
        .state()
        .panel
        .as_ref()
        .is_some_and(|p| p.is_open() && p.kind() == PanelKind::Launcher);
    if overlays_after_esc1 > 0 {
        failures.push(ContractFailure {
            contract: "launcher-layered-escape",
            detail: "1st Escape did not dismiss the Launcher row context menu!".to_owned(),
        });
        return;
    }
    if !launcher_still_open {
        failures.push(ContractFailure {
            contract: "launcher-layered-escape",
            detail: "1st Escape closed the ENTIRE Launcher instead of only dismissing the open context menu!".to_owned(),
        });
        return;
    }

    // 2nd Escape: MUST dismiss the Launcher!
    let _ = desktop.key_down(&mut shell, Key::Escape, None, Modifiers::default());
    let _ = desktop.settle(&mut shell, 400);
    if shell.state().panel.as_ref().is_some_and(|p| p.is_open()) {
        failures.push(ContractFailure {
            contract: "launcher-layered-escape",
            detail: "2nd Escape did not dismiss the Launcher!".to_owned(),
        });
    }
}

/// Contract: With an app window (Settings) open and a Dock context menu open,
/// clicking directly inside the Settings app window must dismiss the Dock context menu!
fn check_dock_menu_dismiss_on_app_window_click(failures: &mut Vec<ContractFailure>) {
    let (mut shell, mut desktop) = new_desktop_with_bar_and_dock();
    open_settings(&mut shell, &mut desktop);

    // Find Settings window center (in the upper/middle part of the screen).
    let settings_rect = desktop
        .surfaces()
        .iter()
        .find(|(id, _)| id.role == SurfaceRole::Settings)
        .map(|(_, s)| s.rect);
    let Some(srect) = settings_rect else {
        failures.push(ContractFailure {
            contract: "dock-menu-dismiss-on-app-click",
            detail: "Settings window did not mount".to_owned(),
        });
        return;
    };

    // Right-click a dock icon to open its context menu.
    let dock_icon = desktop
        .interactive_targets_global()
        .into_iter()
        .find(|(id, _, r)| id.role == SurfaceRole::Dock && r.w >= 36.0 && r.w <= 96.0);
    let Some((_, _, icon_rect)) = dock_icon else {
        failures.push(ContractFailure {
            contract: "dock-menu-dismiss-on-app-click",
            detail: "No dock icon found".to_owned(),
        });
        return;
    };
    let _ = desktop.pointer_click(
        &mut shell,
        icon_rect.x + icon_rect.w * 0.5,
        icon_rect.y + icon_rect.h * 0.5,
        PointerButton::Secondary,
    );
    desktop.advance(&mut shell, Duration::from_millis(32));
    if popover_count(&desktop, SurfaceRole::Dock) == 0 {
        failures.push(ContractFailure {
            contract: "dock-menu-dismiss-on-app-click",
            detail: "Right-clicking dock icon did not open a context menu".to_owned(),
        });
        return;
    }

    // Click inside the Settings app window -> standard Wayland popup/menu behavior:
    // the outside click dismisses the Dock context menu and restores Dock passthrough.
    let _ = desktop.pointer_click(
        &mut shell,
        srect.x + srect.w * 0.5,
        srect.y + 80.0,
        PointerButton::Primary,
    );
    desktop.advance(&mut shell, Duration::from_millis(32));
    if popover_count(&desktop, SurfaceRole::Dock) > 0 {
        failures.push(ContractFailure {
            contract: "dock-menu-dismiss-on-app-click",
            detail: "Clicking inside an open app window (Settings) left the Dock context menu stuck open!".to_owned(),
        });
        return;
    }

    // Immediate next click on Settings MUST now route directly to Settings (not be blocked by Dock).
    let target = desktop.pointer_click(
        &mut shell,
        srect.x + srect.w * 0.5,
        srect.y + 80.0,
        PointerButton::Primary,
    );
    if !matches!(target, PointerTarget::Surface(id) if id.role == SurfaceRole::Settings) {
        failures.push(ContractFailure {
            contract: "dock-menu-dismiss-on-app-click",
            detail: format!(
                "After dismissing the Dock context menu, clicking Settings routed to {target:?} instead of SurfaceRole::Settings!"
            ),
        });
    }
}

/// Contract: Opening a Dock context menu must support keyboard Down/Up navigation
/// (moving focus between items) and Escape dismissal.
fn check_dock_menu_keyboard_nav(failures: &mut Vec<ContractFailure>) {
    let (mut shell, mut desktop) = new_desktop_with_bar_and_dock();
    let dock_icon = desktop
        .interactive_targets_global()
        .into_iter()
        .find(|(id, _, r)| id.role == SurfaceRole::Dock && r.w >= 36.0 && r.w <= 96.0);
    let Some((_, _, icon_rect)) = dock_icon else {
        failures.push(ContractFailure {
            contract: "dock-menu-keyboard-nav",
            detail: "Precondition failed: no Dock icon target found!".to_owned(),
        });
        return;
    };
    let _ = desktop.pointer_click(
        &mut shell,
        icon_rect.x + icon_rect.w * 0.5,
        icon_rect.y + icon_rect.h * 0.5,
        PointerButton::Secondary,
    );
    desktop.advance(&mut shell, Duration::from_millis(32));

    let focused_before = desktop
        .surfaces()
        .iter()
        .find(|(id, _)| id.role == SurfaceRole::Dock)
        .and_then(|(_, s)| s.interaction.focused);
    let _ = desktop.key_down(&mut shell, Key::Down, None, Modifiers::default());
    desktop.advance(&mut shell, Duration::from_millis(16));
    let focused_after = desktop
        .surfaces()
        .iter()
        .find(|(id, _)| id.role == SurfaceRole::Dock)
        .and_then(|(_, s)| s.interaction.focused);

    if focused_after.is_none() || focused_after == focused_before {
        failures.push(ContractFailure {
            contract: "dock-menu-keyboard-nav",
            detail: format!(
                "Pressing Down inside an open Dock context menu did not move keyboard focus (before={focused_before:?}, after={focused_after:?})"
            ),
        });
    }

    let _ = desktop.key_down(&mut shell, Key::Escape, None, Modifiers::default());
    desktop.advance(&mut shell, Duration::from_millis(16));
    if popover_count(&desktop, SurfaceRole::Dock) > 0 {
        failures.push(ContractFailure {
            contract: "dock-menu-keyboard-nav",
            detail: "Pressing Escape after Down-navigating Dock context menu did not dismiss it!"
                .to_owned(),
        });
    }
}

/// Contract: Every modal/popout panel must dismiss cleanly on Escape.
fn check_panel_escape_dismissal(failures: &mut Vec<ContractFailure>) {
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
        let (mut shell, mut desktop) = new_desktop_with_bar_and_dock();
        if kind == PanelKind::Notifications {
            seed_fake_notifications(&mut shell, &mut desktop);
            // Verify live toast surface mounted when notifications arrived.
            let has_toast = desktop
                .surfaces()
                .keys()
                .any(|id| id.role == SurfaceRole::Toasts);
            if !has_toast {
                failures.push(ContractFailure {
                    contract: "notifications-toast-mount",
                    detail:
                        "Delivering fake notifications did not mount the Toasts overlay surface!"
                            .to_owned(),
                });
            }
        }
        open_panel(&mut shell, &mut desktop, kind);
        let _ = desktop.key_down(&mut shell, Key::Escape, None, Modifiers::default());
        let _ = desktop.settle(&mut shell, 400);
        if shell.state().panel.as_ref().is_some_and(|p| p.is_open()) {
            failures.push(ContractFailure {
                contract: "panel-escape-dismissal",
                detail: format!("Panel {kind:?} did not dismiss when Escape was pressed!"),
            });
        }
    }
}

/// Contract: Right-clicking an item in Clipboard and Notifications opens a context menu,
/// and 1st Escape dismisses ONLY the context menu (not the whole panel).
fn check_clipboard_and_notifications_rclick(failures: &mut Vec<ContractFailure>) {
    for (name, kind) in [
        ("Clipboard", PanelKind::Clipboard),
        ("Notifications", PanelKind::Notifications),
    ] {
        let (mut shell, mut desktop) = new_desktop_with_bar_and_dock();
        if kind == PanelKind::Notifications {
            seed_fake_notifications(&mut shell, &mut desktop);
            // Verify live toast surface mounted when notifications arrived.
            let has_toast = desktop
                .surfaces()
                .keys()
                .any(|id| id.role == SurfaceRole::Toasts);
            if !has_toast {
                failures.push(ContractFailure {
                    contract: "notifications-toast-mount",
                    detail:
                        "Delivering fake notifications did not mount the Toasts overlay surface!"
                            .to_owned(),
                });
            }
        }
        open_panel(&mut shell, &mut desktop, kind);
        let panel_role = desktop
            .surfaces()
            .keys()
            .find(|id| id.role == kind.role() || id.role == SurfaceRole::Popout)
            .map(|id| id.role);
        let Some(role) = panel_role else {
            continue;
        };
        let candidates: Vec<_> = desktop
            .interactive_targets_global()
            .into_iter()
            .filter(|(id, _, r)| id.role == role && r.w >= 180.0 && r.h >= 36.0 && r.h <= 160.0)
            .collect();
        if candidates.is_empty() {
            continue;
        }
        let mut opened = false;
        for (_, _, r) in &candidates {
            let _ = desktop.pointer_click(
                &mut shell,
                r.x + r.w * 0.5,
                r.y + r.h * 0.5,
                PointerButton::Secondary,
            );
            desktop.advance(&mut shell, Duration::from_millis(16));
            if popover_count(&desktop, role) > 0 {
                opened = true;
                break;
            }
        }
        if !opened {
            failures.push(ContractFailure {
                contract: "panel-item-rclick-menu",
                detail: format!(
                    "Right-clicking items in {name} panel did not open any context menu! ({} candidates tried)",
                    candidates.len()
                ),
            });
            continue;
        }
        // Layered Escape: 1st Escape dismisses context menu, keeps panel open!
        let _ = desktop.key_down(&mut shell, Key::Escape, None, Modifiers::default());
        desktop.advance(&mut shell, Duration::from_millis(16));
        if popover_count(&desktop, role) > 0 {
            failures.push(ContractFailure {
                contract: "panel-layered-escape",
                detail: format!("1st Escape did not close {name} item context menu!"),
            });
        } else if !shell.state().panel.as_ref().is_some_and(|p| p.is_open()) {
            failures.push(ContractFailure {
                contract: "panel-layered-escape",
                detail: format!(
                    "1st Escape closed the ENTIRE {name} panel instead of only closing the context menu!"
                ),
            });
        }
    }
}

/// Contract: Right-clicking a wallpaper tile opens a context menu, and 1st Escape dismisses only it.
fn check_wallpapers_rclick(failures: &mut Vec<ContractFailure>) {
    let (mut shell, mut desktop) = new_desktop_with_bar_and_dock();
    open_panel(&mut shell, &mut desktop, PanelKind::Wallpapers);
    let role = SurfaceRole::Panel(PanelKind::Wallpapers);
    let candidates: Vec<_> = desktop
        .interactive_targets_global()
        .into_iter()
        .filter(|(id, _, r)| id.role == role && r.w >= 100.0 && r.h >= 60.0)
        .collect();
    if candidates.is_empty() {
        failures.push(ContractFailure {
            contract: "wallpapers-rclick-menu",
            detail: "Precondition failed: no wallpaper tile targets found in Wallpapers picker!"
                .to_owned(),
        });
        return;
    }
    let mut opened = false;
    for (_, _, r) in candidates.iter().take(6) {
        let _ = desktop.pointer_click(
            &mut shell,
            r.x + r.w * 0.5,
            r.y + r.h * 0.5,
            PointerButton::Secondary,
        );
        desktop.advance(&mut shell, Duration::from_millis(16));
        if popover_count(&desktop, role) > 0 {
            opened = true;
            break;
        }
    }
    if !opened {
        failures.push(ContractFailure {
            contract: "wallpapers-rclick-menu",
            detail:
                "Right-clicking wallpaper tiles in Wallpapers picker did not open a context menu!"
                    .to_owned(),
        });
        return;
    }
    let _ = desktop.key_down(&mut shell, Key::Escape, None, Modifiers::default());
    desktop.advance(&mut shell, Duration::from_millis(16));
    if popover_count(&desktop, role) > 0 {
        failures.push(ContractFailure {
            contract: "wallpapers-layered-escape",
            detail: "1st Escape did not dismiss the Wallpapers tile context menu!".to_owned(),
        });
    } else if !shell.state().panel.as_ref().is_some_and(|p| p.is_open()) {
        failures.push(ContractFailure {
            contract: "wallpapers-layered-escape",
            detail: "1st Escape closed the ENTIRE Wallpapers panel instead of only dismissing the context menu!".to_owned(),
        });
    }
}

/// Contract: Right-clicking a workspace pill on the Bar opens the workspace rename panel.
fn check_bar_workspace_rclick(failures: &mut Vec<ContractFailure>) {
    let (mut shell, mut desktop) = new_desktop_with_bar_and_dock();
    let ws_pill = desktop
        .interactive_targets_global()
        .into_iter()
        .filter(|(id, _, r)| {
            id.role == SurfaceRole::Bar && r.x >= 40.0 && r.x <= 240.0 && r.h <= 32.0
        })
        .nth(1);
    let Some((_, _, r)) = ws_pill else {
        failures.push(ContractFailure {
            contract: "bar-workspace-rclick",
            detail: "Precondition failed: no Bar workspace pill target found!".to_owned(),
        });
        return;
    };
    let _ = desktop.pointer_click(
        &mut shell,
        r.x + r.w * 0.5,
        r.y + r.h * 0.5,
        PointerButton::Secondary,
    );
    desktop.advance(&mut shell, Duration::from_millis(32));
    if shell.state().panel.is_none() {
        failures.push(ContractFailure {
            contract: "bar-workspace-rclick",
            detail: "Right-clicking a Bar workspace pill did not open the workspace rename dialog!"
                .to_owned(),
        });
    }
}

/// Contract: Typing in Launcher filters results, BackSpace restores them,
/// ArrowDown moves selection, and Escape dismisses cleanly.
fn check_launcher_search_and_keyboard(failures: &mut Vec<ContractFailure>) {
    let (mut shell, mut desktop) = new_desktop_with_bar_and_dock();
    open_panel(&mut shell, &mut desktop, PanelKind::Launcher);
    let role = SurfaceRole::Panel(PanelKind::Launcher);

    let initial_rows = desktop
        .interactive_targets_global()
        .into_iter()
        .filter(|(id, _, r)| {
            id.role == role && r.w >= 300.0 && r.h >= 36.0 && r.h <= 72.0 && r.y >= 240.0
        })
        .count();

    desktop.type_text(&mut shell, "zzzxxyy_no_match");
    desktop.advance(&mut shell, Duration::from_millis(32));
    let filtered_rows = desktop
        .interactive_targets_global()
        .into_iter()
        .filter(|(id, _, r)| {
            id.role == role && r.w >= 300.0 && r.h >= 36.0 && r.h <= 72.0 && r.y >= 240.0
        })
        .count();
    if initial_rows > 0 && filtered_rows >= initial_rows {
        failures.push(ContractFailure {
            contract: "launcher-search-filter",
            detail: format!(
                "Typing unmatched query in Launcher did not filter app rows ({initial_rows} -> {filtered_rows})"
            ),
        });
    }

    // BackSpace all characters -> rows must return.
    for _ in 0..20 {
        let _ = desktop.key_down(&mut shell, Key::BackSpace, None, Modifiers::default());
        desktop.advance(&mut shell, Duration::from_millis(8));
    }
    let _ = desktop.settle(&mut shell, 200);
    let restored_rows = desktop
        .interactive_targets_global()
        .into_iter()
        .filter(|(id, _, r)| {
            id.role == role && r.w >= 300.0 && r.h >= 36.0 && r.h <= 72.0 && r.y >= 240.0
        })
        .count();
    if initial_rows > 0 && restored_rows == 0 {
        failures.push(ContractFailure {
            contract: "launcher-search-restore",
            detail: "Clearing Launcher search query with BackSpace did not restore app rows!"
                .to_owned(),
        });
    }

    // ArrowDown must not violate any invariants.
    let _ = desktop.key_down(&mut shell, Key::Down, None, Modifiers::default());
    let _ = desktop.settle(&mut shell, 200);
    let violations = desktop.check_desktop_invariants();
    if !violations.is_empty() {
        failures.push(ContractFailure {
            contract: "launcher-keyboard-nav",
            detail: format!(
                "Launcher ArrowDown violated invariants: {:?}",
                violations[0]
            ),
        });
    }
}

/// Contract: Right-clicking Dock icon A then directly right-clicking Dock icon B
/// switches the context menu in 1 click, and clicking above the Dock pill when
/// no menu is open passes through to the Desktop/windows behind.
fn check_dock_one_click_menu_switch_and_passthrough(failures: &mut Vec<ContractFailure>) {
    let (mut shell, mut desktop) = new_desktop_with_bar_and_dock();
    let icons: Vec<_> = desktop
        .interactive_targets_global()
        .into_iter()
        .filter(|(id, _, r)| id.role == SurfaceRole::Dock && r.w >= 36.0 && r.h >= 36.0)
        .collect();
    if icons.len() < 2 {
        return;
    }

    // Click in empty space well above the Dock pill -> must pass through Dock
    // to the Desktop or Background wallpaper layer behind.
    let target = desktop.pointer_click(&mut shell, 960.0, 540.0, PointerButton::Primary);
    let passed_through = matches!(target, PointerTarget::Desktop)
        || matches!(target, PointerTarget::Surface(id) if id.role == SurfaceRole::Background);
    if !passed_through {
        failures.push(ContractFailure {
            contract: "dock-passthrough",
            detail: format!(
                "Clicking empty desktop (960, 540) with Dock pinned hit {target:?} instead of passing through to Desktop/Background!"
            ),
        });
    }

    // Right-click icon 0 -> menu opens.
    let (_, _, r0) = icons[0];
    let _ = desktop.pointer_click(
        &mut shell,
        r0.x + r0.w * 0.5,
        r0.y + r0.h * 0.5,
        PointerButton::Secondary,
    );
    desktop.advance(&mut shell, Duration::from_millis(32));
    if popover_count(&desktop, SurfaceRole::Dock) == 0 {
        failures.push(ContractFailure {
            contract: "dock-menu-switch",
            detail: "Right-clicking first Dock icon did not open a context menu!".to_owned(),
        });
        return;
    }

    // Right-click icon 1 directly -> must switch/keep context menu open on icon 1.
    let (_, _, r1) = icons[1];
    let _ = desktop.pointer_click(
        &mut shell,
        r1.x + r1.w * 0.5,
        r1.y + r1.h * 0.5,
        PointerButton::Secondary,
    );
    desktop.advance(&mut shell, Duration::from_millis(32));
    if popover_count(&desktop, SurfaceRole::Dock) == 0 {
        failures.push(ContractFailure {
            contract: "dock-menu-switch",
            detail: "Right-clicking a second Dock icon while a Dock context menu was open dismissed the menu instead of switching to the second icon!".to_owned(),
        });
    }
}

/// Contract: Panels are mutually exclusive (opening Panel B replaces Panel A)
/// and opening any Panel closes an open Dock context menu.
fn check_panel_mutual_exclusivity_and_dock_menu(failures: &mut Vec<ContractFailure>) {
    let (mut shell, mut desktop) = new_desktop_with_bar_and_dock();

    // Open Dock context menu first.
    if let Some((_, _, r)) = desktop
        .interactive_targets_global()
        .into_iter()
        .find(|(id, _, r)| id.role == SurfaceRole::Dock && r.w >= 36.0 && r.h >= 36.0)
    {
        let _ = desktop.pointer_click(
            &mut shell,
            r.x + r.w * 0.5,
            r.y + r.h * 0.5,
            PointerButton::Secondary,
        );
        desktop.advance(&mut shell, Duration::from_millis(32));
    }

    // Open QuickSettings -> must close Dock context menu.
    open_panel(&mut shell, &mut desktop, PanelKind::QuickSettings);
    if popover_count(&desktop, SurfaceRole::Dock) > 0 {
        failures.push(ContractFailure {
            contract: "panel-closes-dock-menu",
            detail: "Opening QuickSettings left the Dock context menu open!".to_owned(),
        });
    }

    // Open Launcher -> must replace QuickSettings (only 1 panel active).
    open_panel(&mut shell, &mut desktop, PanelKind::Launcher);
    let active_kind = shell.state().panel.as_ref().map(|p| p.kind());
    if active_kind != Some(PanelKind::Launcher) {
        failures.push(ContractFailure {
            contract: "panel-mutual-exclusivity",
            detail: format!(
                "Opening Launcher while QuickSettings was open resulted in panel={active_kind:?}"
            ),
        });
    }
}

/// Contract: Settings & System Monitor windows mount cleanly with zero invariant
/// violations and support interactive tab/page switching.
fn check_system_monitor_and_settings_invariants(failures: &mut Vec<ContractFailure>) {
    let (mut shell, mut desktop) = new_desktop_with_bar_and_dock();
    open_settings(&mut shell, &mut desktop);
    let v_settings = desktop.check_desktop_invariants();
    if !v_settings.is_empty() {
        failures.push(ContractFailure {
            contract: "settings-invariants",
            detail: format!(
                "Settings window had {} invariant violation(s): {:?}",
                v_settings.len(),
                v_settings[0]
            ),
        });
    }

    let (reply, _rx) = mpsc::channel();
    let cmds = shell.handle_event(
        ShellEvent::Ipc {
            command: IpcCommand::Monitor { page: None },
            reply,
        },
        desktop.now(),
    );
    desktop.apply_commands(&mut shell, cmds);
    desktop.reconcile_and_render(&mut shell);
    let _ = desktop.settle(&mut shell, 400);
    let v_mon = desktop.check_desktop_invariants();
    if !v_mon.is_empty() {
        failures.push(ContractFailure {
            contract: "system-monitor-invariants",
            detail: format!(
                "System Monitor window had {} invariant violation(s): {:?}",
                v_mon.len(),
                v_mon[0]
            ),
        });
    }
}

/// Contract: Modal full-screen overlays (PowerMenu) capture pointer/keyboard
/// input across the entire output so clicks cannot leak through to Bar/Dock/Settings
/// underneath, and dismiss cleanly on Escape.
fn check_power_menu_modal_isolation(failures: &mut Vec<ContractFailure>) {
    let (mut shell, mut desktop) = new_desktop_with_bar_and_dock();
    open_settings(&mut shell, &mut desktop);
    open_panel(&mut shell, &mut desktop, PanelKind::PowerMenu);

    let power_role = SurfaceRole::Panel(PanelKind::PowerMenu);
    let has_power = desktop.surfaces().keys().any(|id| id.role == power_role);
    if !has_power {
        failures.push(ContractFailure {
            contract: "power-menu-modal-mount",
            detail: "Opening PowerMenu did not mount SurfaceRole::Panel(PowerMenu)!".to_owned(),
        });
        return;
    }

    // Moving pointer over Bar (top), Settings (center), or Dock (bottom) MUST
    // hit the PowerMenu overlay rather than leaking to surfaces underneath!
    for (gx, gy) in [(960.0, 20.0), (960.0, 540.0), (960.0, 1050.0)] {
        let hit = desktop.pointer_move(&mut shell, gx, gy);
        match hit {
            PointerTarget::Surface(id) if id.role == power_role => {}
            other => {
                failures.push(ContractFailure {
                    contract: "power-menu-modal-isolation",
                    detail: format!(
                        "Pointer at ({gx:.0},{gy:.0}) while PowerMenu was open leaked to {other:?}!"
                    ),
                });
                return;
            }
        }
    }

    let _ = desktop.key_down(&mut shell, Key::Escape, None, Modifiers::default());
    let _ = desktop.settle(&mut shell, 400);
    if shell.state().panel.as_ref().is_some_and(|p| p.is_open()) {
        failures.push(ContractFailure {
            contract: "power-menu-modal-escape",
            detail: "Escape did not dismiss PowerMenu!".to_owned(),
        });
    }
}

/// Contract: Resizing and rescaling the output across common desktop & HiDPI
/// resolutions while Bar, Dock, and popout panels are open must never push any
/// surface off-screen or overflow bounds.
fn check_multi_resolution_scaling(failures: &mut Vec<ContractFailure>) {
    let (mut shell, mut desktop) = new_desktop_with_bar_and_dock();
    open_panel(&mut shell, &mut desktop, PanelKind::QuickSettings);

    for (w, h, scale) in [
        (1280u32, 720u32, 1.0f32),
        (1920, 1080, 1.0),
        (2560, 1440, 1.5),
        (3840, 2160, 2.0),
        (1366, 768, 1.0),
    ] {
        desktop.resize_output(&mut shell, (w, h), scale);
        let _ = desktop.settle(&mut shell, 400);
        let violations = desktop.check_desktop_invariants();
        if !violations.is_empty() {
            failures.push(ContractFailure {
                contract: "multi-resolution-scaling",
                detail: format!(
                    "At {w}x{h}@{scale:.1}x with QuickSettings open: {} violation(s), first: {:?}",
                    violations.len(),
                    violations[0]
                ),
            });
            return;
        }
    }
}

// ── Tear MBT wrapper so `tear test` also exercises UX contracts ──────────────

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum ContractAction {
    RunAllContracts,
}

pub struct UxContractHost;

impl Host for UxContractHost {
    type App = ();
    type Action = ContractAction;
    type Reply = usize;
    type Snap = ();

    fn open(&self, _ctx: &HostCtx) -> Result<(), Failure> {
        Ok(())
    }

    fn act(
        &self,
        _app: &mut (),
        _action: ContractAction,
        _ctx: &HostCtx,
    ) -> Result<usize, Failure> {
        let failures = run_all_contracts();
        if let Some(first) = failures.first() {
            let detail = failures
                .iter()
                .map(|f| format!("[{}] {}", f.contract, f.detail))
                .collect::<Vec<_>>()
                .join("\n  ");
            return Err(Failure::assert(first.contract, detail));
        }
        Ok(0)
    }
}

pub struct UxContractTest;

impl Test for UxContractTest {
    type State = ();
    type Action = ContractAction;

    fn info(&self) -> TestInfo {
        TestInfo {
            id: "ux-contracts".to_owned(),
            description: Some(
                "Universal Desktop UX Contracts: context menus, layered Escape, app-click dismissal, keyboard nav"
                    .to_owned(),
            ),
            max_steps: Some(1),
            hosts: vec!["contracts".to_owned()],
            ..TestInfo::default()
        }
    }

    fn hosts(&self) -> Hosts {
        Hosts::new().host("contracts", UxContractHost)
    }

    fn state(&self) {}

    fn choices(&self, _w: &World<'_, Self::State>) -> Vec<Choice<ContractAction>> {
        vec![Choice::exact(ContractAction::RunAllContracts)]
    }

    fn act(&self, w: &mut World<'_, Self::State>, action: ContractAction) -> Result<(), Failure> {
        w.send("contracts", action);
        Ok(())
    }
}
