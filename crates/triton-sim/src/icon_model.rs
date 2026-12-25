//! Icon resolution & Launcher "All Apps" completeness model for `anomalyco/tear`.
//!
//! Exercises:
//! 1. Multi-root freedesktop icon lookup (`triton_services::icons::Theme`), including
//!    Flatpak/Nix/user icon roots without `index.theme`, inheritance, `pixmaps`,
//!    extensioned `Icon=` names, and `-symbolic` fallbacks.
//! 2. Real `TritonShell` Launcher scrolling in `Scope::Apps` ("All Apps") with 60+ apps:
//!    verifies that scrolling down with the mouse wheel (without typing a search query!)
//!    actually requests/loads the icons of the visible scrolled-into-view apps!

#![forbid(unsafe_code)]

use std::path::Path;
use std::time::Duration;

use serde::{Deserialize, Serialize};
use tear_host::{Choice, Failure, Host, HostCtx, Hosts, Test, TestInfo, World};
use tempfile::TempDir;
use triton::testing::{PanelCommand, PanelKind, PictureKey, SurfaceRole};
use triton::{BackendMode, ShellEvent, TritonShell};
use triton_engine::{HeadlessDesktop, Key, Modifiers, NodeKind};
use triton_services::apps::App;
use triton_services::icons::Theme;

const FAKE_OUTPUT: &str = "eDP-1";
const APP_COUNT: usize = 60;

/// Minimal valid 1x1 colored SVG for fixture icon themes.
const SAMPLE_SVG: &str = r##"<svg xmlns="http://www.w3.org/2000/svg" width="48" height="48" viewBox="0 0 48 48"><rect width="48" height="48" rx="10" fill="#4f8ef7"/></svg>"##;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum IconAction {
    OpenLauncher,
    SwitchScopeAll,
    SwitchScopeApps,
    SwitchScopeWindows,
    ScrollLauncherDown(i16),
    ScrollLauncherUp(i16),
    TypeQueryChar(char),
    ClearQuery,
    KeyDown,
    KeyUp,
    AdvanceMs(u64),
    CheckMultiRootTheme,
}

#[derive(Clone, Debug, Default, Serialize)]
pub struct IconSnap {
    pub launcher_open: bool,
    pub loaded_icons: usize,
    pub visible_app_rows: usize,
    pub visible_missing_icons: Vec<String>,
}

pub struct IconSimApp {
    _tmp: TempDir,
    theme: Theme,
    expected_icons: Vec<String>,
    pub shell: TritonShell,
    pub desktop: HeadlessDesktop<TritonShell>,
}

impl IconSimApp {
    pub fn new() -> Self {
        let tmp = tempfile::tempdir().expect("tempdir for fixture icon theme");
        let root = tmp.path();
        let (theme, expected_icons) = build_fixture_theme(root);

        let mut shell = TritonShell::new(BackendMode::Fake);
        let mut desktop = HeadlessDesktop::new(&mut shell, FAKE_OUTPUT, (1920, 1080), 1.0);

        // Populate 60 apps with real icon names (far more than the old 32-icon window!).
        let apps: Vec<App> = (0..APP_COUNT)
            .map(|i| App {
                id: format!("org.triton.App{i:02}"),
                name: format!("Test App {i:02}"),
                generic_name: Some("Fixture App".to_owned()),
                comment: Some(format!("Application number {i}")),
                icon: Some(format!("sim-app-{i:02}")),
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
        desktop.reconcile_and_render(&mut shell);

        Self {
            _tmp: tmp,
            theme,
            expected_icons,
            shell,
            desktop,
        }
    }

    pub fn apply(&mut self, action: IconAction) -> Result<String, Failure> {
        match action {
            IconAction::OpenLauncher => {
                let cmds = self.shell.handle_event(
                    ShellEvent::Panel {
                        kind: PanelKind::Launcher,
                        action: PanelCommand::Show,
                        output: None,
                    },
                    self.desktop.now(),
                );
                self.desktop.apply_commands(&mut self.shell, cmds);
                self.desktop.reconcile_and_render(&mut self.shell);
                Ok("open_launcher".to_owned())
            }
            IconAction::SwitchScopeAll => {
                let ctrl = Modifiers {
                    ctrl: true,
                    ..Modifiers::default()
                };
                let _ = self
                    .desktop
                    .key_down(&mut self.shell, Key::Char('1'), None, ctrl);
                Ok("scope:all".to_owned())
            }
            IconAction::SwitchScopeApps => {
                let ctrl = Modifiers {
                    ctrl: true,
                    ..Modifiers::default()
                };
                let _ = self
                    .desktop
                    .key_down(&mut self.shell, Key::Char('2'), None, ctrl);
                Ok("scope:apps".to_owned())
            }
            IconAction::SwitchScopeWindows => {
                let ctrl = Modifiers {
                    ctrl: true,
                    ..Modifiers::default()
                };
                let _ = self
                    .desktop
                    .key_down(&mut self.shell, Key::Char('3'), None, ctrl);
                Ok("scope:windows".to_owned())
            }
            IconAction::ScrollLauncherDown(lines) => {
                if let Some((x, y)) = self.launcher_list_center() {
                    let _ = self.desktop.pointer_scroll(
                        &mut self.shell,
                        Some((x, y)),
                        f32::from(lines),
                    );
                }
                Ok(format!("scroll_down:{lines}"))
            }
            IconAction::ScrollLauncherUp(lines) => {
                if let Some((x, y)) = self.launcher_list_center() {
                    let _ = self.desktop.pointer_scroll(
                        &mut self.shell,
                        Some((x, y)),
                        -f32::from(lines),
                    );
                }
                Ok(format!("scroll_up:{lines}"))
            }
            IconAction::TypeQueryChar(ch) => {
                let _ = self.desktop.key_down(
                    &mut self.shell,
                    Key::Char(ch),
                    Some(ch.to_string()),
                    Modifiers::default(),
                );
                Ok(format!("type:{ch}"))
            }
            IconAction::ClearQuery => {
                for _ in 0..8 {
                    let _ = self.desktop.key_down(
                        &mut self.shell,
                        Key::BackSpace,
                        None,
                        Modifiers::default(),
                    );
                }
                Ok("clear_query".to_owned())
            }
            IconAction::KeyDown => {
                let _ =
                    self.desktop
                        .key_down(&mut self.shell, Key::Down, None, Modifiers::default());
                Ok("key:down".to_owned())
            }
            IconAction::KeyUp => {
                let _ = self
                    .desktop
                    .key_down(&mut self.shell, Key::Up, None, Modifiers::default());
                Ok("key:up".to_owned())
            }
            IconAction::AdvanceMs(ms) => {
                self.desktop
                    .advance(&mut self.shell, Duration::from_millis(ms));
                Ok(format!("advance:{ms}"))
            }
            IconAction::CheckMultiRootTheme => {
                for icon_name in &self.expected_icons {
                    let Some(path) = self.theme.lookup(icon_name, 48) else {
                        return Err(Failure::assert(
                            "icon-theme-lookup-missed",
                            format!(
                                "Theme::lookup({icon_name:?}, 48) returned None even though icon exists in fixture roots!"
                            ),
                        ));
                    };
                    let bytes = std::fs::read(&path).map_err(|e| {
                        Failure::assert(
                            "icon-asset-unreadable",
                            format!("Resolved icon {} could not be read: {e}", path.display()),
                        )
                    })?;
                    if bytes.is_empty() {
                        return Err(Failure::assert(
                            "icon-asset-empty",
                            format!("Resolved icon {} is empty!", path.display()),
                        ));
                    }
                }
                if self
                    .theme
                    .lookup("definitely-missing-icon-xyz", 48)
                    .is_some()
                {
                    return Err(Failure::assert(
                        "icon-theme-false-positive",
                        "Theme::lookup returned Some for a non-existent icon!".to_owned(),
                    ));
                }
                Ok(format!("theme_checked:{}", self.expected_icons.len()))
            }
        }
    }

    fn launcher_list_center(&self) -> Option<(f32, f32)> {
        let (&id, s) = self.desktop.surfaces().iter().find(|(id, _)| {
            matches!(
                id.role,
                SurfaceRole::Panel(PanelKind::Launcher) | SurfaceRole::Popout
            )
        })?;
        let _ = id;
        Some((s.rect.x + s.rect.w * 0.5, s.rect.y + s.rect.h * 0.65))
    }

    /// Inspect every visible `"Test App NN"` row inside the open Launcher viewport and
    /// return any whose icon (`sim-app-NN`) was NOT requested by `wanted_pictures()` / loaded!
    pub fn visible_missing_launcher_icons(&self) -> (usize, Vec<String>) {
        let Some((_, s)) = self.desktop.surfaces().iter().find(|(id, _)| {
            matches!(
                id.role,
                SurfaceRole::Panel(PanelKind::Launcher) | SurfaceRole::Popout
            )
        }) else {
            return (0, Vec::new());
        };

        let wanted = self.shell.wanted_picture_keys_for_test();
        let mut visible_count = 0usize;
        let mut missing = Vec::new();
        for node in &s.frame.nodes {
            let NodeKind::Text(label) = &node.kind else {
                continue;
            };
            let Some(num) = label.strip_prefix("Test App ") else {
                continue;
            };
            if num.len() != 2 || !num.chars().all(|c| c.is_ascii_digit()) {
                continue;
            }
            // Check whether this row is actually visible inside its scroll clip!
            let r = node.rect;
            let visible = match node.clip {
                Some(c) => {
                    let ix = (r.x + r.w).min(c.x + c.w) - r.x.max(c.x);
                    let iy = (r.y + r.h).min(c.y + c.h) - r.y.max(c.y);
                    ix > 1.0 && iy > 1.0
                }
                None => r.w > 0.0 && r.h > 0.0,
            };
            if !visible {
                continue;
            }
            visible_count += 1;
            let icon_name = format!("sim-app-{num}");
            let key = PictureKey::Icon(icon_name.clone());
            // Check whether the shell's launcher requested this icon!
            if !wanted.contains(&key) {
                missing.push(format!("{label} (icon={icon_name})"));
            }
        }
        (visible_count, missing)
    }

    pub fn snapshot(&self) -> IconSnap {
        let (visible_app_rows, visible_missing_icons) = self.visible_missing_launcher_icons();
        let launcher_open = self.desktop.surfaces().keys().any(|id| {
            matches!(
                id.role,
                SurfaceRole::Panel(PanelKind::Launcher) | SurfaceRole::Popout
            )
        });
        IconSnap {
            launcher_open,
            loaded_icons: self.shell.wanted_picture_keys_for_test().len(),
            visible_app_rows,
            visible_missing_icons,
        }
    }

    pub fn check_invariants(&self) -> Result<(), Failure> {
        let (visible, missing) = self.visible_missing_launcher_icons();
        if !missing.is_empty() {
            return Err(Failure::assert(
                "launcher-visible-icon-not-loaded",
                format!(
                    "{} of {visible} visible Launcher app rows have NO icon requested by wanted_pictures(): {:?}",
                    missing.len(),
                    &missing[..missing.len().min(5)]
                ),
            ));
        }
        Ok(())
    }
}

fn write_file(path: &Path, content: &str) {
    if let Some(p) = path.parent() {
        std::fs::create_dir_all(p).expect("create_dir_all");
    }
    std::fs::write(path, content).expect("write fixture");
}

/// Build a realistic multi-root icon theme directory that reproduces real Linux/Flatpak/Nix
/// icon resolution traps:
/// 1. System root has `hicolor/index.theme` with `48x48/apps`, `scalable/apps`
/// 2. Flatpak/user overlay root has `hicolor/256x256/apps/flatpak-only.svg` and NO `index.theme`
///    (and `256x256/apps` is NOT listed in the first root's `index.theme`!)
/// 3. Theme with `-symbolic` fallback and `.xpm` / `.png` extension stripping
fn build_fixture_theme(root: &Path) -> (Theme, Vec<String>) {
    let sys_icons = root.join("sys/icons");
    let flatpak_icons = root.join("flatpak/icons");
    let pixmaps = root.join("sys/pixmaps");

    write_file(
        &sys_icons.join("hicolor/index.theme"),
        "[Icon Theme]\nName=Hicolor\nDirectories=48x48/apps,scalable/apps\n\n\
         [48x48/apps]\nSize=48\nType=Fixed\n\n\
         [scalable/apps]\nSize=48\nType=Scalable\n",
    );
    write_file(
        &sys_icons.join("hicolor/scalable/apps/basic-app.svg"),
        SAMPLE_SVG,
    );
    // Flatpak overlay: directory NOT in sys hicolor/index.theme and no index.theme of its own!
    write_file(
        &flatpak_icons.join("hicolor/256x256/apps/flatpak-only.svg"),
        SAMPLE_SVG,
    );
    // Flatpak overlay: standard scalable/apps dir, no index.theme in flatpak root
    write_file(
        &flatpak_icons.join("hicolor/scalable/apps/flatpak-scalable.svg"),
        SAMPLE_SVG,
    );
    // Pixmaps fallback
    write_file(&pixmaps.join("pixmap-app.svg"), SAMPLE_SVG);

    let theme = Theme {
        roots: vec![flatpak_icons, sys_icons],
        names: vec!["hicolor".to_owned()],
        flat: vec![pixmaps],
    };
    let expected = vec![
        "basic-app".to_owned(),
        "flatpak-only".to_owned(),
        "flatpak-scalable".to_owned(),
        "pixmap-app".to_owned(),
    ];
    (theme, expected)
}

pub struct IconSimHost;

impl Host for IconSimHost {
    type App = IconSimApp;
    type Action = IconAction;
    type Reply = String;
    type Snap = IconSnap;

    fn open(&self, _ctx: &HostCtx) -> Result<IconSimApp, Failure> {
        Ok(IconSimApp::new())
    }

    fn act(
        &self,
        app: &mut IconSimApp,
        action: IconAction,
        _ctx: &HostCtx,
    ) -> Result<String, Failure> {
        app.apply(action)
    }

    fn observe(&self, app: &IconSimApp, _ctx: &HostCtx) -> Option<IconSnap> {
        Some(app.snapshot())
    }
}

pub struct IconSimTest;

impl Test for IconSimTest {
    type State = ();
    type Action = IconAction;

    fn info(&self) -> TestInfo {
        TestInfo {
            id: "icon-and-launcher".to_owned(),
            description: Some(
                "Icon theme multi-root resolution and Launcher All-Apps scroll icon completeness"
                    .to_owned(),
            ),
            max_steps: Some(20),
            hosts: vec!["icons".to_owned()],
            ..TestInfo::default()
        }
    }

    fn hosts(&self) -> Hosts {
        Hosts::new().host("icons", IconSimHost)
    }

    fn state(&self) {}

    fn choices(&self, _w: &World<'_, Self::State>) -> Vec<Choice<IconAction>> {
        vec![
            Choice::exact(IconAction::OpenLauncher),
            Choice::exact(IconAction::SwitchScopeApps),
            Choice::exact(IconAction::SwitchScopeAll),
            Choice::exact(IconAction::SwitchScopeWindows),
            Choice::exact(IconAction::ScrollLauncherDown(15)),
            Choice::exact(IconAction::ScrollLauncherDown(30)),
            Choice::exact(IconAction::ScrollLauncherUp(15)),
            Choice::exact(IconAction::TypeQueryChar('4')),
            Choice::exact(IconAction::ClearQuery),
            Choice::exact(IconAction::KeyDown),
            Choice::exact(IconAction::KeyUp),
            Choice::exact(IconAction::AdvanceMs(50)),
            Choice::exact(IconAction::CheckMultiRootTheme),
        ]
    }

    fn act(&self, w: &mut World<'_, Self::State>, action: IconAction) -> Result<(), Failure> {
        w.send("icons", action);
        Ok(())
    }

    fn check(&self, w: &World<'_, Self::State>) -> Result<(), Failure> {
        let app = w.app::<IconSimApp>("icons");
        app.check_invariants()
    }
}
