//! Adversarial Scroll Physics, Touchpad Momentum, Overscroll, and Text-Input
//! model for `anomalyco/tear`.
//!
//! Exercises scrollable surfaces (Launcher with 60+ apps, Settings pages,
//! System Monitor, Notifications, Clipboard, Wallpapers) with wheel scrolls,
//! rapid reversal scrolls, keyboard navigation (Down/Up/PageDown/PageUp),
//! text search input/backspace/paste, and verifies:
//! - Scroll offsets stay finite and settle within `[0, max_scroll]` (never stuck overscrolled)
//! - Zero infinite scroll animation churn after settling
//! - Desktop layout & hit-target invariants hold at every scroll position!

#![forbid(unsafe_code)]

use std::sync::mpsc;
use std::time::Duration;

use serde::{Deserialize, Serialize};
use tear_host::{Choice, Failure, Host, HostCtx, Hosts, Test, TestInfo, World};
use triton::settings::Page as SettingsPage;
use triton::testing::{PanelCommand, PanelKind};
use triton::{BackendMode, IpcCommand, ShellEvent, TritonShell};
use triton_engine::{HeadlessDesktop, Key, Modifiers};
use triton_services::apps::App;

const FAKE_OUTPUT: &str = "eDP-1";

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum ScrollSurface {
    LauncherApps,
    Settings(usize),
    SystemMonitor,
    Notifications,
    Clipboard,
    Wallpapers,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum ScrollAction {
    OpenSurface(ScrollSurface),
    WheelScroll { delta: i16 },
    KeyNav(u8),
    TypeChar(char),
    Backspace,
    SettleAndCheckCalm,
    AdvanceMs(u64),
}

#[derive(Clone, Debug, Default, Serialize)]
pub struct ScrollSnap {
    pub active_surface: String,
    pub scroll_containers: usize,
    pub max_scroll_offset: f32,
}

pub struct ScrollSimApp {
    pub shell: TritonShell,
    pub desktop: HeadlessDesktop<TritonShell>,
    active_label: String,
}

impl ScrollSimApp {
    pub fn new() -> Self {
        let mut shell = TritonShell::new(BackendMode::Fake);
        let mut desktop = HeadlessDesktop::new(&mut shell, FAKE_OUTPUT, (1920, 1080), 1.0);
        // Seed 60 apps so Launcher "All Apps" has a deep scrollable list.
        let apps: Vec<App> = (0..60)
            .map(|i| App {
                id: format!("org.triton.ScrollApp{i:02}"),
                name: format!("Scrollable App {i:02}"),
                generic_name: Some("Utility".to_owned()),
                icon: Some(format!("scroll-app-{i:02}")),
                exec: vec!["true".to_owned()],
                ..App::default()
            })
            .collect();
        let cmds = shell.handle_event(
            ShellEvent::AppsScanned {
                apps,
                terminal: Some(vec!["foot".to_owned()]),
            },
            desktop.now(),
        );
        desktop.apply_commands(&mut shell, cmds);
        let _ = desktop.settle(&mut shell, 400);
        Self {
            shell,
            desktop,
            active_label: "idle".to_owned(),
        }
    }

    fn send_event(&mut self, event: ShellEvent) {
        let cmds = self.shell.handle_event(event, self.desktop.now());
        self.desktop.apply_commands(&mut self.shell, cmds);
        self.desktop.reconcile_and_render(&mut self.shell);
    }

    fn scroll_point(&self) -> (f32, f32) {
        if let Some(fid) = self.desktop.keyboard_focus()
            && let Some(s) = self.desktop.surface(fid)
        {
            return (s.rect.x + s.rect.w * 0.55, s.rect.y + s.rect.h * 0.55);
        }
        (960.0, 540.0)
    }

    pub fn apply(&mut self, action: ScrollAction) -> Result<String, Failure> {
        match action {
            ScrollAction::OpenSurface(surf) => {
                match surf {
                    ScrollSurface::LauncherApps => {
                        self.send_event(ShellEvent::Panel {
                            kind: PanelKind::Launcher,
                            action: PanelCommand::Show,
                            output: None,
                        });
                        let ctrl = Modifiers {
                            ctrl: true,
                            ..Modifiers::default()
                        };
                        let _ = self
                            .desktop
                            .key_down(&mut self.shell, Key::Char('2'), None, ctrl);
                        self.active_label = "launcher-apps".to_owned();
                    }
                    ScrollSurface::Settings(idx) => {
                        let page = SettingsPage::ALL[idx % SettingsPage::ALL.len()];
                        let (reply, _rx) = mpsc::channel();
                        self.send_event(ShellEvent::Ipc {
                            command: IpcCommand::Settings {
                                page: Some(page.name().to_owned()),
                            },
                            reply,
                        });
                        self.active_label = format!("settings-{}", page.name());
                    }
                    ScrollSurface::SystemMonitor => {
                        let (reply, _rx) = mpsc::channel();
                        self.send_event(ShellEvent::Ipc {
                            command: IpcCommand::Monitor { page: None },
                            reply,
                        });
                        self.active_label = "system-monitor".to_owned();
                    }
                    ScrollSurface::Notifications => {
                        self.send_event(ShellEvent::Panel {
                            kind: PanelKind::Notifications,
                            action: PanelCommand::Show,
                            output: None,
                        });
                        self.active_label = "notifications".to_owned();
                    }
                    ScrollSurface::Clipboard => {
                        self.send_event(ShellEvent::Panel {
                            kind: PanelKind::Clipboard,
                            action: PanelCommand::Show,
                            output: None,
                        });
                        self.active_label = "clipboard".to_owned();
                    }
                    ScrollSurface::Wallpapers => {
                        self.send_event(ShellEvent::Panel {
                            kind: PanelKind::Wallpapers,
                            action: PanelCommand::Show,
                            output: None,
                        });
                        self.active_label = "wallpapers".to_owned();
                    }
                }
                self.desktop
                    .advance(&mut self.shell, Duration::from_millis(240));
                Ok(format!("open:{}", self.active_label))
            }
            ScrollAction::WheelScroll { delta } => {
                let pos = self.scroll_point();
                let _ = self
                    .desktop
                    .pointer_scroll(&mut self.shell, Some(pos), f32::from(delta));
                Ok(format!("wheel:{delta}"))
            }
            ScrollAction::KeyNav(which) => {
                let key = match which % 4 {
                    0 => Key::Down,
                    1 => Key::Up,
                    2 => Key::PageDown,
                    _ => Key::PageUp,
                };
                let _ = self
                    .desktop
                    .key_down(&mut self.shell, key, None, Modifiers::default());
                Ok(format!("key:{key:?}"))
            }
            ScrollAction::TypeChar(ch) => {
                let _ = self.desktop.key_down(
                    &mut self.shell,
                    Key::Char(ch),
                    Some(ch.to_string()),
                    Modifiers::default(),
                );
                Ok(format!("type:{ch}"))
            }
            ScrollAction::Backspace => {
                let _ = self.desktop.key_down(
                    &mut self.shell,
                    Key::BackSpace,
                    None,
                    Modifiers::default(),
                );
                Ok("backspace".to_owned())
            }
            ScrollAction::AdvanceMs(ms) => {
                self.desktop
                    .advance(&mut self.shell, Duration::from_millis(ms));
                Ok(format!("advance:{ms}ms"))
            }
            ScrollAction::SettleAndCheckCalm => {
                let _ = self.desktop.settle(&mut self.shell, 1500);
                for (id, s) in self.desktop.surfaces() {
                    if s.interaction.is_scroll_animating() {
                        return Err(Failure::assert(
                            "scroll-never-settled",
                            format!(
                                "surface {:?} ({}) still has active scroll animation after 1500ms settle!",
                                id, s.spec.namespace
                            ),
                        ));
                    }
                }
                Ok("settled".to_owned())
            }
        }
    }

    pub fn snapshot(&self) -> ScrollSnap {
        let mut count = 0usize;
        let mut max_off = 0.0f32;
        for s in self.desktop.surfaces().values() {
            for &off in s.interaction.scroll_offsets.values() {
                count += 1;
                max_off = max_off.max(off);
            }
        }
        ScrollSnap {
            active_surface: self.active_label.clone(),
            scroll_containers: count,
            max_scroll_offset: max_off,
        }
    }

    pub fn check_invariants(&self) -> Result<(), Failure> {
        // 1. Scroll offset finiteness & settled bounds check across all surfaces.
        for (id, s) in self.desktop.surfaces() {
            for (&key, &off) in &s.interaction.scroll_offsets {
                if !off.is_finite() {
                    return Err(Failure::assert(
                        "scroll-offset-nan",
                        format!(
                            "surface {:?} ({}) scroll container {key:?} has non-finite offset {off}",
                            id, s.spec.namespace
                        ),
                    ));
                }
            }
            if !s.interaction.is_scroll_animating() {
                for (key, m) in &s.frame.scroll_metrics {
                    let max_y = (m.content_h - m.viewport_h).max(0.0);
                    if !m.offset_y.is_finite() || m.offset_y < -1.0 || m.offset_y > max_y + 1.0 {
                        return Err(Failure::assert(
                            "scroll-offset-out-of-bounds",
                            format!(
                                "surface {:?} ({}) scroll container {key:?} settled at offset_y={:.1} outside [0, {max_y:.1}]",
                                id, s.spec.namespace, m.offset_y
                            ),
                        ));
                    }
                }
            }
        }
        // 2. Universal desktop geometry & pointer/focus hygiene invariants.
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

pub struct ScrollSimHost;

impl Host for ScrollSimHost {
    type App = ScrollSimApp;
    type Action = ScrollAction;
    type Reply = String;
    type Snap = ScrollSnap;

    fn open(&self, _ctx: &HostCtx) -> Result<ScrollSimApp, Failure> {
        Ok(ScrollSimApp::new())
    }

    fn act(
        &self,
        app: &mut ScrollSimApp,
        action: ScrollAction,
        _ctx: &HostCtx,
    ) -> Result<String, Failure> {
        app.apply(action)
    }

    fn observe(&self, app: &ScrollSimApp, _ctx: &HostCtx) -> Option<ScrollSnap> {
        Some(app.snapshot())
    }
}

pub struct ScrollSimTest;

impl Test for ScrollSimTest {
    type State = ();
    type Action = ScrollAction;

    fn info(&self) -> TestInfo {
        TestInfo {
            id: "scroll-and-input".to_owned(),
            description: Some(
                "Scroll bounds, overscroll/momentum settling, keyboard scroll-into-view, and text input fuzzing"
                    .to_owned(),
            ),
            max_steps: Some(35),
            hosts: vec!["scroll".to_owned()],
            ..TestInfo::default()
        }
    }

    fn hosts(&self) -> Hosts {
        Hosts::new().host("scroll", ScrollSimHost)
    }

    fn state(&self) {}

    fn choices(&self, w: &World<'_, Self::State>) -> Vec<Choice<ScrollAction>> {
        let step = w.step;
        vec![
            Choice::exact(ScrollAction::OpenSurface(ScrollSurface::LauncherApps)),
            Choice::exact(ScrollAction::OpenSurface(ScrollSurface::Settings(step))),
            Choice::exact(ScrollAction::OpenSurface(ScrollSurface::SystemMonitor)),
            Choice::exact(ScrollAction::OpenSurface(ScrollSurface::Notifications)),
            Choice::exact(ScrollAction::OpenSurface(ScrollSurface::Clipboard)),
            Choice::exact(ScrollAction::OpenSurface(ScrollSurface::Wallpapers)),
            Choice::exact(ScrollAction::WheelScroll { delta: 4 }),
            Choice::exact(ScrollAction::WheelScroll { delta: 18 }),
            Choice::exact(ScrollAction::WheelScroll { delta: -4 }),
            Choice::exact(ScrollAction::WheelScroll { delta: -18 }),
            Choice::exact(ScrollAction::KeyNav((step % 4) as u8)),
            Choice::exact(ScrollAction::TypeChar('a')),
            Choice::exact(ScrollAction::TypeChar('3')),
            Choice::exact(ScrollAction::Backspace),
            Choice::exact(ScrollAction::AdvanceMs(16)),
            Choice::exact(ScrollAction::AdvanceMs(120)),
            Choice::exact(ScrollAction::SettleAndCheckCalm),
        ]
    }

    fn act(&self, w: &mut World<'_, Self::State>, action: ScrollAction) -> Result<(), Failure> {
        w.send("scroll", action);
        Ok(())
    }

    fn check(&self, w: &World<'_, Self::State>) -> Result<(), Failure> {
        let app = w.app::<ScrollSimApp>("scroll");
        app.check_invariants()
    }
}
