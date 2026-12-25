//! Adversarial Dock & Shell-Wide Context Menu model for `anomalyco/tear`.
//!
//! Specifically targets the nastiest real desktop UX bugs:
//! - Opening a context menu on a dock icon shifting/glitching dock icons
//! - Context menus blocking clicks on other icons, panels, or desktop windows behind
//! - Clicking outside a context menu failing to dismiss it
//! - Right-clicking icon B while icon A's menu is open
//! - Pressing Escape failing to dismiss an open menu
//! - Clicking a menu item failing to close the menu
//! - Stale shaped-input regions blocking passthrough clicks to app windows after menu close

#![forbid(unsafe_code)]

use std::collections::HashMap;
use std::time::Duration;

use serde::{Deserialize, Serialize};
use tear_host::{Choice, Failure, Host, HostCtx, Hosts, Test, TestInfo, World};
use triton::testing::{DockMode, PanelCommand, PanelKind, SurfaceRole};
use triton::{BackendMode, ShellEvent, TritonShell};
use triton_engine::{HeadlessDesktop, Key, Modifiers, NodeKey, PointerButton, PointerTarget, Rect};

const FAKE_OUTPUT: &str = "eDP-1";

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum MenuAction {
    HoverDockIcon(usize),
    /// Right-click a dock icon and assert sibling/icon rects do NOT shift on menu open!
    RightClickDockIcon(usize),
    LeftClickDockIcon(usize),
    /// Click a menu item inside the currently open context menu.
    ClickMenuItem(usize),
    /// Click empty desktop area while a menu may or may not be open.
    ClickDesktop {
        x: u16,
        y: u16,
    },
    /// Click right above the dock pill (must pass through to Desktop when no menu is open!).
    ClickAboveDockPill,
    /// Open a panel (Launcher / Clipboard / Notifications / Wallpapers) and right-click a row.
    OpenPanel(u8),
    RightClickPanelItem(usize),
    PressEscape,
    PressDown,
    PressEnter,
    PointerLeaveOutput,
    AdvanceMs(u64),
}

#[derive(Clone, Debug, Default, Serialize)]
pub struct MenuSnap {
    pub dock_menu_open: bool,
    pub dock_icon_count: usize,
    pub panel_open: Option<String>,
    pub overlay_nodes: usize,
    pub desktop_clicks: usize,
}

pub struct MenuSimApp {
    pub shell: TritonShell,
    pub desktop: HeadlessDesktop<TritonShell>,
}

impl MenuSimApp {
    pub fn new() -> Self {
        let mut shell = TritonShell::new(BackendMode::Fake);
        shell.state_mut().prefs.dock_mode = DockMode::Pinned;
        let mut desktop = HeadlessDesktop::new(&mut shell, FAKE_OUTPUT, (1920, 1080), 1.0);
        let _ = desktop.settle(&mut shell, 600);
        Self { shell, desktop }
    }

    fn dock_surface_id(&self) -> Option<triton::SurfaceId> {
        self.desktop
            .surfaces()
            .keys()
            .copied()
            .find(|id| id.role == SurfaceRole::Dock)
    }

    /// Collect all dock icon rects `(NodeKey, global Rect)` sorted left-to-right.
    fn dock_icon_rects(&self) -> Vec<(NodeKey, Rect)> {
        let Some(dock_id) = self.dock_surface_id() else {
            return Vec::new();
        };
        let Some(s) = self.desktop.surface(dock_id) else {
            return Vec::new();
        };
        // Dock icons are the interactive nodes inside the dock pill (approx 40..90px square).
        // We identify them via their stable `dock-item-*` keys from `dock_pins` + running apps.
        let mut items: Vec<(NodeKey, Rect)> = Vec::new();
        for node in &s.frame.nodes {
            if let Some(key) = node.key
                && (node.flags.hoverable || node.flags.captures_input)
                && node.rect.w >= 32.0
                && node.rect.h >= 32.0
                && node.rect.w <= 120.0
                && node.rect.h <= 140.0
                && node.rect.y + node.rect.h >= s.rect.h - 40.0
            {
                items.push((
                    key,
                    Rect::new(
                        s.rect.x + node.rect.x,
                        s.rect.y + node.rect.y,
                        node.rect.w,
                        node.rect.h,
                    ),
                ));
            }
        }
        items.sort_by(|a, b| a.1.x.total_cmp(&b.1.x));
        items
    }

    fn dock_menu_open(&self) -> bool {
        // Check if any overlay/menu item is mounted on the Dock surface (y < pill top).
        let Some(dock_id) = self.dock_surface_id() else {
            return false;
        };
        let Some(s) = self.desktop.surface(dock_id) else {
            return false;
        };
        // A dock context menu renders interactive menu items well above the dock pill (height ~70px from bottom).
        s.frame.nodes.iter().any(|n| {
            n.key.is_some()
                && (n.flags.hoverable || n.flags.captures_input)
                && n.opacity > 0.01
                && n.rect.w >= 80.0
                && n.rect.h >= 24.0
                && n.rect.y + n.rect.h < s.rect.h - 80.0
        })
    }

    fn dock_menu_items(&self) -> Vec<(NodeKey, Rect)> {
        let Some(dock_id) = self.dock_surface_id() else {
            return Vec::new();
        };
        let Some(s) = self.desktop.surface(dock_id) else {
            return Vec::new();
        };
        let mut out: Vec<(NodeKey, Rect)> = s
            .frame
            .nodes
            .iter()
            .filter_map(|n| {
                let key = n.key?;
                if (n.flags.hoverable || n.flags.captures_input)
                    && n.opacity > 0.01
                    && n.rect.w >= 80.0
                    && n.rect.h >= 24.0
                    && n.rect.h <= 56.0
                    && n.rect.y + n.rect.h < s.rect.h - 80.0
                {
                    Some((
                        key,
                        Rect::new(s.rect.x + n.rect.x, s.rect.y + n.rect.y, n.rect.w, n.rect.h),
                    ))
                } else {
                    None
                }
            })
            .collect();
        out.sort_by(|a, b| a.1.y.total_cmp(&b.1.y));
        out
    }

    pub fn apply(&mut self, action: MenuAction) -> Result<String, Failure> {
        match action {
            MenuAction::HoverDockIcon(idx) => {
                let icons = self.dock_icon_rects();
                if icons.is_empty() {
                    return Ok("hover_dock:none".to_owned());
                }
                let (key, r) = icons[idx % icons.len()];
                let _ =
                    self.desktop
                        .pointer_move(&mut self.shell, r.x + r.w * 0.5, r.y + r.h * 0.5);
                // Let magnification settle so we hover like a real user before clicking!
                self.desktop
                    .advance(&mut self.shell, Duration::from_millis(240));
                Ok(format!("hover_dock:{key:?}"))
            }
            MenuAction::RightClickDockIcon(idx) => {
                let was_menu_open = self.dock_menu_open();
                let overlay_panel_open = self.desktop.surfaces().values().any(|s| {
                    s.retiring.is_none() && s.spec.layer == triton_engine::SurfaceLayer::Overlay
                });
                let icons = self.dock_icon_rects();
                if icons.is_empty() {
                    return Ok("rclick_dock:none".to_owned());
                }
                let (key, r) = icons[idx % icons.len()];
                let (gx, gy) = (r.x + r.w * 0.5, r.y + r.h * 0.5);

                // First hover the icon and let magnification settle (just like a real user
                // moving the mouse onto a dock icon and right-clicking it!).
                let _ = self.desktop.pointer_move(&mut self.shell, gx, gy);
                self.desktop
                    .advance(&mut self.shell, Duration::from_millis(320));

                // Re-measure all dock icons AFTER hover settled, right BEFORE right-click!
                let before: HashMap<NodeKey, Rect> = self.dock_icon_rects().into_iter().collect();

                // Now right-click at the EXACT stationary cursor position (gx, gy)!
                let _ =
                    self.desktop
                        .pointer_click(&mut self.shell, gx, gy, PointerButton::Secondary);

                if was_menu_open || overlay_panel_open {
                    // When an overlay panel (e.g. Wallpapers/Launcher) sits above the Dock,
                    // or another dock menu is already open, clicking outside either switches
                    // the menu or hits the overlay backdrop.
                    self.desktop
                        .advance(&mut self.shell, Duration::from_millis(16));
                    return Ok(format!("rclick_dock_overlay:{key:?}"));
                }

                // Opening a fresh menu from hover: check immediately AND after 16ms & 200ms
                // that dock icons do NOT shift/glitch!
                for delay_ms in [0u64, 16, 200] {
                    if delay_ms > 0 {
                        self.desktop
                            .advance(&mut self.shell, Duration::from_millis(delay_ms));
                    }
                    let after: HashMap<NodeKey, Rect> =
                        self.dock_icon_rects().into_iter().collect();
                    for (&icon_key, &old_r) in &before {
                        if let Some(&new_r) = after.get(&icon_key) {
                            let dx = (new_r.x - old_r.x).abs();
                            let dy = (new_r.y - old_r.y).abs();
                            let dw = (new_r.w - old_r.w).abs();
                            if dx > 1.5 || dy > 1.5 || dw > 1.5 {
                                return Err(Failure::assert(
                                    "dock-menu-open-shifted-icons",
                                    format!(
                                        "Opening dock context menu on {key:?} shifted dock icon \
                                         {icon_key:?} at +{delay_ms}ms: \
                                         before=({:.1},{:.1} {:.1}x{:.1}) -> \
                                         after=({:.1},{:.1} {:.1}x{:.1}) \
                                         (dx={dx:.1}, dy={dy:.1}, dw={dw:.1})",
                                        old_r.x,
                                        old_r.y,
                                        old_r.w,
                                        old_r.h,
                                        new_r.x,
                                        new_r.y,
                                        new_r.w,
                                        new_r.h
                                    ),
                                ));
                            }
                        }
                    }
                }

                // Also verify the context menu actually opened if our click landed on a dock icon!
                let still_over_icon = before
                    .values()
                    .any(|r| gx >= r.x && gx <= r.x + r.w && gy >= r.y && gy <= r.y + r.h);
                if still_over_icon && !self.dock_menu_open() {
                    return Err(Failure::assert(
                        "dock-menu-failed-to-open",
                        format!(
                            "Right-clicking dock icon {key:?} at ({gx:.1},{gy:.1}) did not open a context menu!"
                        ),
                    ));
                }

                Ok(format!("rclick_dock:{key:?}"))
            }
            MenuAction::LeftClickDockIcon(idx) => {
                let icons = self.dock_icon_rects();
                if icons.is_empty() {
                    return Ok("lclick_dock:none".to_owned());
                }
                let (key, r) = icons[idx % icons.len()];
                let (gx, gy) = (r.x + r.w * 0.5, r.y + r.h * 0.5);
                let (_, violations) = self.desktop.checked_stationary_click(
                    &mut self.shell,
                    gx,
                    gy,
                    PointerButton::Primary,
                    2.0,
                );
                if !violations.is_empty() {
                    return Err(Failure::assert(
                        "click-target-jumped",
                        violations[0].to_string(),
                    ));
                }
                Ok(format!("lclick_dock:{key:?}"))
            }
            MenuAction::ClickMenuItem(idx) => {
                let items = self.dock_menu_items();
                if items.is_empty() {
                    return Ok("menu_item:none".to_owned());
                }
                let (key, r) = items[idx % items.len()];
                let (gx, gy) = (r.x + r.w * 0.5, r.y + r.h * 0.5);
                let _ = self
                    .desktop
                    .pointer_click(&mut self.shell, gx, gy, PointerButton::Primary);
                self.desktop
                    .advance(&mut self.shell, Duration::from_millis(16));
                if self.dock_menu_open() {
                    return Err(Failure::assert(
                        "menu-stayed-open-after-item-click",
                        format!(
                            "Dock context menu remained open after clicking menu item {key:?} at ({gx:.1},{gy:.1})"
                        ),
                    ));
                }
                Ok(format!("menu_item:{key:?}"))
            }
            MenuAction::ClickDesktop { x, y } => {
                let was_open = self.dock_menu_open();
                let target = self.desktop.pointer_click(
                    &mut self.shell,
                    f32::from(x),
                    f32::from(y),
                    PointerButton::Primary,
                );
                self.desktop
                    .advance(&mut self.shell, Duration::from_millis(16));
                if was_open && self.dock_menu_open() {
                    return Err(Failure::assert(
                        "menu-not-dismissed-by-outside-click",
                        format!(
                            "Dock context menu stayed open after clicking outside at ({x},{y}) (target={target:?})"
                        ),
                    ));
                }
                Ok(format!("desktop_click:({x},{y})->{target:?}"))
            }
            MenuAction::ClickAboveDockPill => {
                let menu_open = self.dock_menu_open();
                let panel_open = self.shell.state().panel.is_some();
                let target = self.desktop.pointer_click(
                    &mut self.shell,
                    960.0,
                    920.0,
                    PointerButton::Primary,
                );
                let passed_through = matches!(target, PointerTarget::Desktop)
                    || matches!(target, PointerTarget::Surface(id) if id.role == SurfaceRole::Background);
                if !menu_open && !panel_open && !passed_through {
                    return Err(Failure::assert(
                        "dock-blocked-passthrough-click",
                        format!(
                            "Click above dock pill at (960,920) with no menu/panel open was \
                             swallowed by {target:?} instead of passing through to Desktop/Background!"
                        ),
                    ));
                }
                Ok(format!("above_dock:{target:?}"))
            }
            MenuAction::OpenPanel(which) => {
                let kind = match which % 4 {
                    0 => PanelKind::Launcher,
                    1 => PanelKind::Clipboard,
                    2 => PanelKind::Notifications,
                    _ => PanelKind::Wallpapers,
                };
                let cmds = self.shell.handle_event(
                    ShellEvent::Panel {
                        kind,
                        action: PanelCommand::Toggle,
                        output: None,
                    },
                    self.desktop.now(),
                );
                self.desktop.apply_commands(&mut self.shell, cmds);
                self.desktop.reconcile_and_render(&mut self.shell);
                self.desktop
                    .advance(&mut self.shell, Duration::from_millis(200));
                Ok(format!("panel:{kind:?}"))
            }
            MenuAction::RightClickPanelItem(idx) => {
                let targets: Vec<_> = self
                    .desktop
                    .interactive_targets_global()
                    .into_iter()
                    .filter(|(id, _, _)| {
                        id.role != SurfaceRole::Dock && id.role != SurfaceRole::Bar
                    })
                    .collect();
                if targets.is_empty() {
                    return Ok("rclick_panel:none".to_owned());
                }
                let (id, key, r) = targets[idx % targets.len()];
                let _ = self.desktop.pointer_click(
                    &mut self.shell,
                    r.x + r.w * 0.5,
                    r.y + r.h * 0.5,
                    PointerButton::Secondary,
                );
                Ok(format!("rclick_panel:{:?}:{key:?}", id.role))
            }
            MenuAction::PressEscape => {
                let was_dock_menu = self.dock_menu_open();
                let _ =
                    self.desktop
                        .key_down(&mut self.shell, Key::Escape, None, Modifiers::default());
                self.desktop
                    .advance(&mut self.shell, Duration::from_millis(16));
                if was_dock_menu && self.dock_menu_open() {
                    return Err(Failure::assert(
                        "menu-not-dismissed-by-escape",
                        "Dock context menu stayed open after pressing Escape!",
                    ));
                }
                Ok("escape".to_owned())
            }
            MenuAction::PressDown => {
                let _ =
                    self.desktop
                        .key_down(&mut self.shell, Key::Down, None, Modifiers::default());
                Ok("down".to_owned())
            }
            MenuAction::PressEnter => {
                let _ =
                    self.desktop
                        .key_down(&mut self.shell, Key::Enter, None, Modifiers::default());
                Ok("enter".to_owned())
            }
            MenuAction::PointerLeaveOutput => {
                self.desktop.pointer_leave_output(&mut self.shell);
                Ok("leave".to_owned())
            }
            MenuAction::AdvanceMs(ms) => {
                self.desktop
                    .advance(&mut self.shell, Duration::from_millis(ms));
                Ok(format!("advance:{ms}ms"))
            }
        }
    }

    pub fn snapshot(&self) -> MenuSnap {
        MenuSnap {
            dock_menu_open: self.dock_menu_open(),
            dock_icon_count: self.dock_icon_rects().len(),
            panel_open: self
                .shell
                .state()
                .panel
                .as_ref()
                .map(|p| format!("{:?}", p.kind())),
            overlay_nodes: self.dock_menu_items().len(),
            desktop_clicks: self.desktop.desktop_clicks().len(),
        }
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

pub struct MenuSimHost;

impl Host for MenuSimHost {
    type App = MenuSimApp;
    type Action = MenuAction;
    type Reply = String;
    type Snap = MenuSnap;

    fn open(&self, _ctx: &HostCtx) -> Result<MenuSimApp, Failure> {
        Ok(MenuSimApp::new())
    }

    fn act(
        &self,
        app: &mut MenuSimApp,
        action: MenuAction,
        _ctx: &HostCtx,
    ) -> Result<String, Failure> {
        app.apply(action)
    }

    fn observe(&self, app: &MenuSimApp, _ctx: &HostCtx) -> Option<MenuSnap> {
        Some(app.snapshot())
    }
}

pub struct MenuSimTest;

impl Test for MenuSimTest {
    type State = ();
    type Action = MenuAction;

    fn info(&self) -> TestInfo {
        TestInfo {
            id: "dock-and-menus".to_owned(),
            description: Some(
                "Dock icon stability, context menu open/dismiss/click-blocking, and passthrough fuzzing"
                    .to_owned(),
            ),
            max_steps: Some(30),
            hosts: vec!["menus".to_owned()],
            ..TestInfo::default()
        }
    }

    fn hosts(&self) -> Hosts {
        Hosts::new().host("menus", MenuSimHost)
    }

    fn state(&self) {}

    fn choices(&self, w: &World<'_, Self::State>) -> Vec<Choice<MenuAction>> {
        let step = w.step;
        vec![
            Choice::exact(MenuAction::HoverDockIcon(step % 6)),
            Choice::exact(MenuAction::RightClickDockIcon(step % 6)),
            Choice::exact(MenuAction::RightClickDockIcon((step + 2) % 6)),
            Choice::exact(MenuAction::LeftClickDockIcon(step % 6)),
            Choice::exact(MenuAction::ClickMenuItem(step % 4)),
            Choice::exact(MenuAction::ClickDesktop { x: 400, y: 400 }),
            Choice::exact(MenuAction::ClickAboveDockPill),
            Choice::exact(MenuAction::OpenPanel((step % 4) as u8)),
            Choice::exact(MenuAction::RightClickPanelItem(step)),
            Choice::exact(MenuAction::PressEscape),
            Choice::exact(MenuAction::PressDown),
            Choice::exact(MenuAction::PressEnter),
            Choice::exact(MenuAction::PointerLeaveOutput),
            Choice::exact(MenuAction::AdvanceMs(16)),
            Choice::exact(MenuAction::AdvanceMs(200)),
        ]
    }

    fn act(&self, w: &mut World<'_, Self::State>, action: MenuAction) -> Result<(), Failure> {
        w.send("menus", action);
        Ok(())
    }

    fn check(&self, w: &World<'_, Self::State>) -> Result<(), Failure> {
        let app = w.app::<MenuSimApp>("menus");
        app.check_invariants()
    }
}
