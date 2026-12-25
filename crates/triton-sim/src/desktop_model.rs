//! Full multi-surface adversarial desktop interaction model for `anomalyco/tear`.
//!
//! Drives the real [`TritonShell`] inside [`HeadlessDesktop`] (Bar, Dock, Panels,
//! Context Menus, Settings, System Monitor, OSD, Switcher, Notifications, and
//! simulated external app windows underneath) across arbitrary interleavings of
//! pointer moves, clicks, right-clicks, press-drag-releases, scrolls, keyboard
//! navigation, OS/niri window churn, output resizes, and mid-animation clock ticks.

#![forbid(unsafe_code)]

use std::sync::mpsc;
use std::time::Duration;

use serde::{Deserialize, Serialize};
use tear_host::{Choice, Failure, Host, HostCtx, Hosts, Test, TestInfo, World};
use triton::settings::Page as SettingsPage;
use triton::testing::{
    BarMode, DockMode, FocusedWindow, OsdPayload, PanelCommand, PanelKind, SurfaceRole, WindowInfo,
    WorkspaceInfo,
};
use triton::{BackendMode, IpcCommand, ShellEvent, TritonShell};
use triton_design::color::Variant;
use triton_engine::{HeadlessDesktop, Key, Modifiers, PointerButton};

const FAKE_OUTPUT: &str = "eDP-1";

/// Panel kinds toggled during fuzzing.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum SimPanel {
    Launcher,
    QuickSettings,
    Notifications,
    Clipboard,
    Wallpapers,
    Centre,
    Tray,
    Stats,
    Power,
}

impl SimPanel {
    fn kind(self) -> PanelKind {
        match self {
            Self::Launcher => PanelKind::Launcher,
            Self::QuickSettings => PanelKind::QuickSettings,
            Self::Notifications => PanelKind::Notifications,
            Self::Clipboard => PanelKind::Clipboard,
            Self::Wallpapers => PanelKind::Wallpapers,
            Self::Centre => PanelKind::Centre,
            Self::Tray => PanelKind::Tray,
            Self::Stats => PanelKind::Stats,
            Self::Power => PanelKind::PowerMenu,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum SimKey {
    Escape,
    Tab,
    ShiftTab,
    Up,
    Down,
    Left,
    Right,
    Enter,
    Space,
    Backspace,
    CharA,
    CharF,
    CharS,
    CharGt,
    Ctrl1,
    Ctrl2,
    Ctrl3,
}

/// Every user and OS action the virtual desktop simulator can take.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum DesktopAction {
    // ── Panels & windows ──
    TogglePanel(SimPanel),
    OpenSettings(usize),
    OpenSystemMonitor,
    ShowOsd(u8),
    ToggleBarMode(u8),
    SetDockMode(u8),
    ToggleTheme,
    ToggleReduceMotion,

    // ── Pointer actions (index into live interactive targets) ──
    HoverTarget(usize),
    /// Stationary left-click with jump-detection between PointerDown and PointerUp.
    ClickTarget(usize),
    /// Right-click (opens context menus on dock icons, launcher rows, clipboard, etc.).
    RightClickTarget(usize),
    /// Press on target `from`, drag to `(to_x, to_y)` (or desktop), then release.
    DragTargetToDesktop {
        target: usize,
        dx: i16,
        dy: i16,
    },
    /// Click on empty desktop / passthrough region.
    ClickDesktop {
        x: u16,
        y: u16,
        right: bool,
    },
    /// Scroll wheel at current pointer or over first interactive target.
    Scroll {
        target: usize,
        delta: i16,
    },
    /// Pointer leaves the monitor.
    PointerLeaveOutput,

    // ── Keyboard actions ──
    KeyPress(SimKey),

    // ── OS / Compositor / Timing events ──
    /// Advance virtual clock by `ms` (16..=1200ms) — interrupts springs mid-flight!
    AdvanceMs(u64),
    /// Simulate external app windows opening/closing/focusing.
    ChurnWindows(u8),
    /// Switch active workspace.
    SwitchWorkspace(u8),
    /// Resize output & scale factor.
    ResizeOutput(u8),
}

/// Compact observation of desktop state for Tear recordings and `tear view`.
#[derive(Clone, Debug, Default, Serialize)]
pub struct DesktopSnap {
    pub surfaces: Vec<String>,
    pub interactive_count: usize,
    pub pointer_surface: Option<String>,
    pub keyboard_focus: Option<String>,
    pub desktop_clicks: usize,
    pub output_w: u32,
    pub output_h: u32,
}

/// The live desktop instance owned by one Tear trial.
pub struct DesktopApp {
    pub shell: TritonShell,
    pub desktop: HeadlessDesktop<TritonShell>,
    pub dark: bool,
    pub next_win_id: u64,
    pub window_ids: Vec<u64>,
    pub last_click_violations: Vec<String>,
}

impl DesktopApp {
    pub fn new() -> Self {
        let mut shell = TritonShell::new(BackendMode::Fake);
        let mut desktop = HeadlessDesktop::new(&mut shell, FAKE_OUTPUT, (1920, 1080), 1.0);
        // Settle initial startup frame.
        let _ = desktop.settle(&mut shell, 400);
        Self {
            shell,
            desktop,
            dark: true,
            next_win_id: 100,
            window_ids: vec![1, 2],
            last_click_violations: Vec::new(),
        }
    }

    fn send_event(&mut self, event: ShellEvent) {
        let cmds = self.shell.handle_event(event, self.desktop.now());
        self.desktop.apply_commands(&mut self.shell, cmds);
        self.desktop.reconcile_and_render(&mut self.shell);
    }

    fn send_ipc(&mut self, command: IpcCommand) {
        let (reply, _rx) = mpsc::channel();
        self.send_event(ShellEvent::Ipc { command, reply });
    }

    pub fn snapshot(&self) -> DesktopSnap {
        let mut surfaces: Vec<String> = self
            .desktop
            .z_order_top_to_bottom()
            .into_iter()
            .map(|id| format!("{:?}", id.role))
            .collect();
        surfaces.sort();
        let (ow, oh) = self.desktop.output_size();
        DesktopSnap {
            surfaces,
            interactive_count: self.desktop.interactive_targets_global().len(),
            pointer_surface: self
                .desktop
                .pointer_surface()
                .map(|id| format!("{:?}", id.role)),
            keyboard_focus: self
                .desktop
                .keyboard_focus()
                .map(|id| format!("{:?}", id.role)),
            desktop_clicks: self.desktop.desktop_clicks().len(),
            output_w: ow as u32,
            output_h: oh as u32,
        }
    }

    pub fn apply(&mut self, action: DesktopAction) -> Result<String, Failure> {
        self.last_click_violations.clear();
        let summary = match action {
            DesktopAction::TogglePanel(p) => {
                self.send_event(ShellEvent::Panel {
                    kind: p.kind(),
                    action: PanelCommand::Toggle,
                    output: None,
                });
                format!("panel:{p:?}")
            }
            DesktopAction::OpenSettings(idx) => {
                let page = SettingsPage::ALL[idx % SettingsPage::ALL.len()];
                self.send_ipc(IpcCommand::Settings {
                    page: Some(page.name().to_owned()),
                });
                format!("settings:{}", page.name())
            }
            DesktopAction::OpenSystemMonitor => {
                self.send_ipc(IpcCommand::Monitor { page: None });
                "monitor".to_owned()
            }
            DesktopAction::ShowOsd(kind) => {
                let payload = match kind % 4 {
                    0 => OsdPayload::Volume {
                        level: 0.65,
                        muted: false,
                    },
                    1 => OsdPayload::Volume {
                        level: 0.0,
                        muted: true,
                    },
                    2 => OsdPayload::Brightness { level: 0.8 },
                    _ => OsdPayload::KeyboardLayout {
                        name: "US".to_owned(),
                    },
                };
                self.send_event(ShellEvent::ShowOsd {
                    payload,
                    output: None,
                });
                format!("osd:{kind}")
            }
            DesktopAction::ToggleBarMode(mode) => {
                let bar = match mode % 3 {
                    0 => BarMode::Pinned,
                    1 => BarMode::Autohide,
                    _ => BarMode::Hidden,
                };
                self.send_event(ShellEvent::SetBarMode(bar));
                format!("bar:{bar:?}")
            }
            DesktopAction::SetDockMode(mode) => {
                let dock = match mode % 3 {
                    0 => DockMode::Pinned,
                    1 => DockMode::Autohide,
                    _ => DockMode::Hidden,
                };
                self.shell.state_mut().prefs.dock_mode = dock;
                self.desktop.reconcile_and_render(&mut self.shell);
                format!("dock:{dock:?}")
            }
            DesktopAction::ToggleTheme => {
                self.dark = !self.dark;
                let variant = if self.dark {
                    Variant::Dark
                } else {
                    Variant::Light
                };
                self.send_event(ShellEvent::ApplyTheme {
                    scheme: None,
                    variant: Some(variant),
                    mean_luminance: None,
                });
                format!("theme:{variant:?}")
            }
            DesktopAction::ToggleReduceMotion => {
                let next = !self.desktop.reduce_motion();
                self.send_event(ShellEvent::SetReduceMotion(next));
                format!("reduce_motion:{next}")
            }
            DesktopAction::HoverTarget(idx) => {
                let targets = self.desktop.interactive_targets_global();
                if targets.is_empty() {
                    "hover:none".to_owned()
                } else {
                    let (id, key, r) = targets[idx % targets.len()];
                    let (gx, gy) = (r.x + r.w * 0.5, r.y + r.h * 0.5);
                    let _ = self.desktop.pointer_move(&mut self.shell, gx, gy);
                    format!("hover:{:?}:{key:?}@({gx:.0},{gy:.0})", id.role)
                }
            }
            DesktopAction::ClickTarget(idx) => {
                let targets = self.desktop.interactive_targets_global();
                if targets.is_empty() {
                    "click:none".to_owned()
                } else {
                    let (id, key, r) = targets[idx % targets.len()];
                    let (gx, gy) = (r.x + r.w * 0.5, r.y + r.h * 0.5);
                    let (_, violations) = self.desktop.checked_stationary_click(
                        &mut self.shell,
                        gx,
                        gy,
                        PointerButton::Primary,
                        2.0,
                    );
                    if !violations.is_empty() {
                        let msg = violations
                            .iter()
                            .map(ToString::to_string)
                            .collect::<Vec<_>>()
                            .join("; ");
                        self.last_click_violations.push(msg.clone());
                        return Err(Failure::assert("click-target-jumped", msg));
                    }
                    format!("click:{:?}:{key:?}@({gx:.0},{gy:.0})", id.role)
                }
            }
            DesktopAction::RightClickTarget(idx) => {
                let targets = self.desktop.interactive_targets_global();
                if targets.is_empty() {
                    "rclick:none".to_owned()
                } else {
                    let (id, key, r) = targets[idx % targets.len()];
                    let (gx, gy) = (r.x + r.w * 0.5, r.y + r.h * 0.5);
                    let _ = self.desktop.pointer_click(
                        &mut self.shell,
                        gx,
                        gy,
                        PointerButton::Secondary,
                    );
                    format!("rclick:{:?}:{key:?}@({gx:.0},{gy:.0})", id.role)
                }
            }
            DesktopAction::DragTargetToDesktop { target, dx, dy } => {
                let targets = self.desktop.interactive_targets_global();
                if targets.is_empty() {
                    "drag:none".to_owned()
                } else {
                    let (id, key, r) = targets[target % targets.len()];
                    let (sx, sy) = (r.x + r.w * 0.5, r.y + r.h * 0.5);
                    let (ow, oh) = self.desktop.output_size();
                    let ex = (sx + f32::from(dx)).clamp(4.0, ow - 4.0);
                    let ey = (sy + f32::from(dy)).clamp(4.0, oh - 4.0);
                    let _ = self.desktop.pointer_down(
                        &mut self.shell,
                        Some((sx, sy)),
                        PointerButton::Primary,
                    );
                    let _ = self.desktop.pointer_move(&mut self.shell, ex, ey);
                    let _ = self.desktop.pointer_up(
                        &mut self.shell,
                        Some((ex, ey)),
                        PointerButton::Primary,
                    );
                    format!(
                        "drag:{:?}:{key:?}({sx:.0},{sy:.0})->({ex:.0},{ey:.0})",
                        id.role
                    )
                }
            }
            DesktopAction::ClickDesktop { x, y, right } => {
                let (ow, oh) = self.desktop.output_size();
                let gx = f32::from(x).min(ow - 2.0);
                let gy = f32::from(y).min(oh - 2.0);
                let btn = if right {
                    PointerButton::Secondary
                } else {
                    PointerButton::Primary
                };
                let target = self.desktop.pointer_click(&mut self.shell, gx, gy, btn);
                format!("desktop_click:({gx:.0},{gy:.0}):{target:?}")
            }
            DesktopAction::Scroll { target, delta } => {
                let targets = self.desktop.interactive_targets_global();
                let pos = if targets.is_empty() {
                    None
                } else {
                    let (_, _, r) = targets[target % targets.len()];
                    Some((r.x + r.w * 0.5, r.y + r.h * 0.5))
                };
                let _ = self
                    .desktop
                    .pointer_scroll(&mut self.shell, pos, f32::from(delta));
                format!("scroll:{delta}")
            }
            DesktopAction::PointerLeaveOutput => {
                self.desktop.pointer_leave_output(&mut self.shell);
                "pointer_leave".to_owned()
            }
            DesktopAction::KeyPress(k) => {
                let (key, utf8, mods) = map_sim_key(k);
                let _ = self.desktop.key_down(&mut self.shell, key, utf8, mods);
                let _ = self
                    .desktop
                    .key_up(&mut self.shell, key, Modifiers::default());
                format!("key:{k:?}")
            }
            DesktopAction::AdvanceMs(ms) => {
                self.desktop
                    .advance(&mut self.shell, Duration::from_millis(ms));
                format!("advance:{ms}ms")
            }
            DesktopAction::ChurnWindows(op) => {
                match op % 3 {
                    0 => {
                        self.next_win_id += 1;
                        self.window_ids.push(self.next_win_id);
                    }
                    1 if self.window_ids.len() > 1 => {
                        self.window_ids.pop();
                    }
                    _ => {}
                }
                let windows: Vec<WindowInfo> = self
                    .window_ids
                    .iter()
                    .enumerate()
                    .map(|(i, &id)| WindowInfo {
                        id,
                        title: format!("App Window {id}"),
                        app_id: Some(
                            ["firefox", "foot", "org.gnome.Nautilus", "code"][i % 4].to_owned(),
                        ),
                        workspace_id: Some(1 + (i as u64 % 3)),
                        is_focused: i == 0,
                        is_floating: false,
                        is_urgent: false,
                        covers_bar: false,
                        focused_at: i as u128,
                    })
                    .collect();
                let focused = windows.first().map(|w| FocusedWindow {
                    id: w.id,
                    title: w.title.clone(),
                    app_id: w.app_id.clone(),
                    tile: (1280, 900),
                    output: Some(FAKE_OUTPUT.to_owned()),
                });
                self.send_event(ShellEvent::WindowsUpdated(windows));
                self.send_event(ShellEvent::FocusedWindowChanged(focused));
                format!("windows:{}", self.window_ids.len())
            }
            DesktopAction::SwitchWorkspace(ws) => {
                let active = u64::from((ws % 3) + 1);
                let workspaces = (1..=3)
                    .map(|id| WorkspaceInfo {
                        id,
                        idx: id as u8,
                        name: None,
                        output: FAKE_OUTPUT.to_owned(),
                        is_active: id == active,
                        is_focused: id == active,
                        is_urgent: false,
                        active_window_id: (id <= 2).then_some(id),
                    })
                    .collect();
                self.send_event(ShellEvent::WorkspacesUpdated(workspaces));
                format!("workspace:{active}")
            }
            DesktopAction::ResizeOutput(preset) => {
                let (size, scale) = match preset % 3 {
                    0 => ((1920, 1080), 1.0),
                    1 => ((1280, 800), 1.5),
                    _ => ((2560, 1440), 2.0),
                };
                self.desktop.resize_output(&mut self.shell, size, scale);
                format!("resize:{}x{}@{scale}", size.0, size.1)
            }
        };

        Ok(summary)
    }

    pub fn check_invariants(&self) -> Result<(), Failure> {
        let violations = self.desktop.check_desktop_invariants();
        if let Some(first) = violations.first() {
            let detail = violations
                .iter()
                .take(4)
                .map(ToString::to_string)
                .collect::<Vec<_>>()
                .join("\n  ");
            return Err(Failure::assert(first.rule, detail));
        }
        Ok(())
    }
}

fn map_sim_key(k: SimKey) -> (Key, Option<String>, Modifiers) {
    let none = Modifiers::default();
    let shift = Modifiers {
        shift: true,
        ..Modifiers::default()
    };
    let ctrl = Modifiers {
        ctrl: true,
        ..Modifiers::default()
    };
    match k {
        SimKey::Escape => (Key::Escape, None, none),
        SimKey::Tab => (Key::Tab, None, none),
        SimKey::ShiftTab => (Key::Tab, None, shift),
        SimKey::Up => (Key::Up, None, none),
        SimKey::Down => (Key::Down, None, none),
        SimKey::Left => (Key::Left, None, none),
        SimKey::Right => (Key::Right, None, none),
        SimKey::Enter => (Key::Enter, None, none),
        SimKey::Space => (Key::Char(' '), Some(" ".to_owned()), none),
        SimKey::Backspace => (Key::BackSpace, None, none),
        SimKey::CharA => (Key::Char('a'), Some("a".to_owned()), none),
        SimKey::CharF => (Key::Char('f'), Some("f".to_owned()), none),
        SimKey::CharS => (Key::Char('s'), Some("s".to_owned()), none),
        SimKey::CharGt => (Key::Char('>'), Some(">".to_owned()), none),
        SimKey::Ctrl1 => (Key::Char('1'), None, ctrl),
        SimKey::Ctrl2 => (Key::Char('2'), None, ctrl),
        SimKey::Ctrl3 => (Key::Char('3'), None, ctrl),
    }
}

/// Tear `Host` driving [`DesktopApp`].
pub struct DesktopSimHost;

impl Host for DesktopSimHost {
    type App = DesktopApp;
    type Action = DesktopAction;
    type Reply = String;
    type Snap = DesktopSnap;

    fn open(&self, _ctx: &HostCtx) -> Result<DesktopApp, Failure> {
        Ok(DesktopApp::new())
    }

    fn act(
        &self,
        app: &mut DesktopApp,
        action: DesktopAction,
        _ctx: &HostCtx,
    ) -> Result<String, Failure> {
        app.apply(action)
    }

    fn observe(&self, app: &DesktopApp, _ctx: &HostCtx) -> Option<DesktopSnap> {
        Some(app.snapshot())
    }
}

/// Tear `Test` orchestrating adversarial desktop interaction sequences.
pub struct DesktopSimTest;

impl Test for DesktopSimTest {
    type State = ();
    type Action = DesktopAction;

    fn info(&self) -> TestInfo {
        TestInfo {
            id: "desktop-interaction".to_owned(),
            description: Some(
                "Adversarial multi-surface Triton desktop shell interaction fuzzing".to_owned(),
            ),
            max_steps: Some(40),
            hosts: vec!["desktop".to_owned()],
            ..TestInfo::default()
        }
    }

    fn hosts(&self) -> Hosts {
        Hosts::new().host("desktop", DesktopSimHost)
    }

    fn state(&self) {}

    fn choices(&self, w: &World<'_, Self::State>) -> Vec<Choice<DesktopAction>> {
        let app = w.app::<DesktopApp>("desktop");
        let n_targets = app.desktop.interactive_targets_global().len().max(1);
        let step = w.step;

        let mut out = vec![
            // Panels & windows
            Choice::exact(DesktopAction::TogglePanel(SimPanel::Launcher)),
            Choice::exact(DesktopAction::TogglePanel(SimPanel::QuickSettings)),
            Choice::exact(DesktopAction::TogglePanel(SimPanel::Notifications)),
            Choice::exact(DesktopAction::TogglePanel(SimPanel::Clipboard)),
            Choice::exact(DesktopAction::TogglePanel(SimPanel::Wallpapers)),
            Choice::exact(DesktopAction::TogglePanel(SimPanel::Centre)),
            Choice::exact(DesktopAction::TogglePanel(SimPanel::Tray)),
            Choice::exact(DesktopAction::TogglePanel(SimPanel::Power)),
            Choice::exact(DesktopAction::OpenSettings(step)),
            Choice::exact(DesktopAction::OpenSystemMonitor),
            Choice::exact(DesktopAction::ShowOsd((step % 4) as u8)),
            Choice::exact(DesktopAction::ToggleBarMode((step % 3) as u8)),
            Choice::exact(DesktopAction::SetDockMode((step % 3) as u8)),
            Choice::exact(DesktopAction::ToggleTheme),
            Choice::exact(DesktopAction::ToggleReduceMotion),
            // Pointer interactions (heavily weighted to hammer real targets!)
            Choice::exact(DesktopAction::HoverTarget(step % n_targets)),
            Choice::exact(DesktopAction::ClickTarget(step % n_targets)),
            Choice::exact(DesktopAction::ClickTarget((step * 7 + 3) % n_targets)),
            Choice::exact(DesktopAction::RightClickTarget(step % n_targets)),
            Choice::exact(DesktopAction::RightClickTarget((step * 5 + 1) % n_targets)),
            Choice::exact(DesktopAction::DragTargetToDesktop {
                target: step % n_targets,
                dx: 120,
                dy: -160,
            }),
            Choice::exact(DesktopAction::ClickDesktop {
                x: 960,
                y: 540,
                right: false,
            }),
            Choice::exact(DesktopAction::ClickDesktop {
                x: 960,
                y: 540,
                right: true,
            }),
            Choice::exact(DesktopAction::Scroll {
                target: step % n_targets,
                delta: 3,
            }),
            Choice::exact(DesktopAction::Scroll {
                target: step % n_targets,
                delta: -3,
            }),
            Choice::exact(DesktopAction::PointerLeaveOutput),
            // Keyboard navigation
            Choice::exact(DesktopAction::KeyPress(SimKey::Escape)),
            Choice::exact(DesktopAction::KeyPress(SimKey::Tab)),
            Choice::exact(DesktopAction::KeyPress(SimKey::ShiftTab)),
            Choice::exact(DesktopAction::KeyPress(SimKey::Down)),
            Choice::exact(DesktopAction::KeyPress(SimKey::Up)),
            Choice::exact(DesktopAction::KeyPress(SimKey::Enter)),
            Choice::exact(DesktopAction::KeyPress(SimKey::CharA)),
            Choice::exact(DesktopAction::KeyPress(SimKey::Backspace)),
            Choice::exact(DesktopAction::KeyPress(SimKey::Ctrl1)),
            Choice::exact(DesktopAction::KeyPress(SimKey::Ctrl2)),
            Choice::exact(DesktopAction::KeyPress(SimKey::Ctrl3)),
            // Timing & OS churn
            Choice::exact(DesktopAction::AdvanceMs(16)),
            Choice::exact(DesktopAction::AdvanceMs(80)),
            Choice::exact(DesktopAction::AdvanceMs(300)),
            Choice::exact(DesktopAction::AdvanceMs(1000)),
            Choice::exact(DesktopAction::ChurnWindows((step % 3) as u8)),
            Choice::exact(DesktopAction::SwitchWorkspace((step % 3) as u8)),
            Choice::exact(DesktopAction::ResizeOutput((step % 3) as u8)),
        ];

        // If a dock surface is mounted, also specifically target dock icons to stress
        // dock hover lift, click stability, context menus, and passthrough!
        let has_dock = app
            .desktop
            .surfaces()
            .keys()
            .any(|id| id.role == SurfaceRole::Dock);
        if has_dock {
            out.push(Choice::exact(DesktopAction::ClickDesktop {
                x: 960,
                y: 1005,
                right: false,
            }));
        }
        out
    }

    fn act(&self, w: &mut World<'_, Self::State>, action: DesktopAction) -> Result<(), Failure> {
        w.send("desktop", action);
        Ok(())
    }

    fn check(&self, w: &World<'_, Self::State>) -> Result<(), Failure> {
        let app = w.app::<DesktopApp>("desktop");
        app.check_invariants()
    }
}
