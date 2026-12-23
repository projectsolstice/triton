//! `triton installer`: Mercury's Live ISO installer window.
//!
//! Runs as a focused centered xdg-shell window inside the live Mercury session
//! and drives `/usr/libexec/mercury/mercury-install --json` through
//! `triton_services::mercury`. Supports `--mock` to exercise the complete
//! flow locally without touching real disks.

mod view;

use std::collections::VecDeque;
use std::io::Write as _;
use std::process::{Command as StdCommand, Stdio};
use std::thread;
use std::time::{Duration, Instant};

use thiserror::Error;
use triton_engine::{
    AppCommand, Element, EngineError, EventSender, Key, NodeKey, ShellApp, SurfaceSpec,
    ViewContext, WindowSpec, event_channel, run_with_events,
};
use triton_kit::{TextInputState, Theme};
use triton_services::Secret;
use triton_services::fake::mercury::{MOCK_RECOVERY_KEY, mock_disks, mock_install_stages};
use triton_services::mercury::{self, DiskInfo, InstallEvent, InstallRequest};

use crate::keys::KeyPress;
use crate::session::{PowerAction, setup};

/// Desktop-file id of the installer window, for window rules and launcher matching.
pub const APP_ID: &str = "org.triton.Installer";
pub(crate) const WINDOW_SIZE: (u32, u32) = (640, 700);
const MIN_WINDOW_SIZE: (u32, u32) = (540, 560);
const MIN_PASSPHRASE_LEN: usize = 4;
const MAX_LOG_LINES: usize = 120;

#[derive(Debug, Clone, Default, PartialEq, Eq, clap::Args)]
pub struct InstallerOptions {
    /// Use simulated disks and a dry-run install without touching real storage.
    #[arg(long)]
    pub mock: bool,
}

#[derive(Debug, Error)]
pub enum InstallerError {
    #[error(transparent)]
    Engine(#[from] EngineError),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Step {
    Welcome,
    Disk,
    Encryption,
    Confirm,
    Progress,
    RecoveryKey {
        disk: String,
        wifi_profiles_copied: usize,
        recovery_key: String,
    },
    Complete {
        disk: String,
        encrypted: bool,
        wifi_profiles_copied: usize,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FocusField {
    Passphrase,
    Confirm,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum InstallerMsg {
    Key(KeyPress),
    PassphraseKey(KeyPress),
    ConfirmKey(KeyPress),
    SelectDisk(usize),
    RefreshDisks,
    ToggleEncrypt,
    ToggleReveal,
    ToggleLogs,
    CopyRecoveryKey,
    Back,
    Next,
    StartInstall,
    AcknowledgeRecoveryKey,
    Close,
    Restart,
}

#[derive(Debug)]
pub enum InstallerEvent {
    DisksLoaded(Result<Vec<DiskInfo>, String>),
    InstallProgress(InstallEvent),
    InstallFinished(Result<(), String>),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct MockTick;

type Commands = Vec<AppCommand<u32, MockTick>>;
type DiskLoader = Box<dyn FnMut()>;
type InstallRunner = Box<dyn FnMut(InstallRequest)>;

pub struct InstallerApp {
    pub(super) mock: bool,
    pub(super) os_name: String,
    pub(super) step: Step,
    pub(super) disks: Vec<DiskInfo>,
    pub(super) selected_disk: Option<usize>,
    pub(super) loading_disks: bool,
    pub(super) encrypt: bool,
    pub(super) passphrase: TextInputState,
    pub(super) confirm: TextInputState,
    pub(super) revealed: bool,
    pub(super) focus: FocusField,
    pub(super) stage: String,
    pub(super) percent: u8,
    pub(super) status_message: String,
    pub(super) installing: bool,
    pub(super) show_logs: bool,
    pub(super) logs: VecDeque<String>,
    pub(super) copied_key: bool,
    mock_queue: VecDeque<InstallEvent>,
    pub(super) error: Option<String>,
    pub(super) theme: Theme,
    load_disks: DiskLoader,
    run_install: InstallRunner,
}

impl std::fmt::Debug for InstallerApp {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("InstallerApp")
            .field("mock", &self.mock)
            .field("step", &self.step)
            .field("disks", &self.disks.len())
            .field("encrypt", &self.encrypt)
            .finish_non_exhaustive()
    }
}

pub(super) fn passphrase_key() -> NodeKey {
    NodeKey::named("installer-passphrase")
}

pub(super) fn confirm_key() -> NodeKey {
    NodeKey::named("installer-confirm")
}

impl InstallerApp {
    pub fn new(mock: bool, load_disks: DiskLoader, run_install: InstallRunner) -> Self {
        let theme = setup::load_theme();
        Self {
            mock,
            os_name: setup::os_name(mock),
            step: Step::Welcome,
            disks: Vec::new(),
            selected_disk: None,
            loading_disks: true,
            encrypt: false,
            passphrase: TextInputState::new_sensitive(),
            confirm: TextInputState::new_sensitive(),
            revealed: false,
            focus: FocusField::Passphrase,
            stage: String::new(),
            percent: 0,
            status_message: "Preparing installation…".to_owned(),
            installing: false,
            show_logs: false,
            logs: VecDeque::new(),
            copied_key: false,
            mock_queue: VecDeque::new(),
            error: None,
            theme,
            load_disks,
            run_install,
        }
    }

    /// Pre-populated sample for headless snapshots (`--snap --surface installer`).
    pub fn sample() -> Self {
        Self::sample_at(None)
    }

    /// Pre-populated sample at a specific step (`welcome`, `disk`, `encryption`,
    /// `confirm`, `progress`, `recovery`, or `complete`) for multi-step visual
    /// verification.
    pub fn sample_at(step: Option<&str>) -> Self {
        let mut app = Self::new(true, Box::new(|| {}), Box::new(|_| {}));
        app.disks = mock_disks();
        app.selected_disk = Some(0);
        app.loading_disks = false;
        match step {
            Some("disk") => {
                app.step = Step::Disk;
            }
            Some("encryption") => {
                app.step = Step::Encryption;
                app.encrypt = true;
                app.passphrase = TextInputState::new("correct-horse-9");
                app.confirm = TextInputState::new("correct-horse-9");
            }
            Some("confirm") => {
                app.step = Step::Confirm;
                app.encrypt = true;
                app.passphrase = TextInputState::new("correct-horse-9");
                app.confirm = TextInputState::new("correct-horse-9");
            }
            Some("progress") => {
                app.step = Step::Progress;
                app.encrypt = true;
                app.installing = true;
                app.stage = "install".to_owned();
                app.percent = 68;
                app.status_message = "Writing the system · 1,280 MiB on disk".to_owned();
                app.logs
                    .push_back("bootc: deploying oci:/run/initramfs/live/mercury-oci".into());
                app.logs
                    .push_back("bootc: writing composefs objects (1,280 MiB)".into());
            }
            Some("recovery") => {
                app.encrypt = true;
                app.percent = 100;
                app.step = Step::RecoveryKey {
                    disk: "/dev/nvme0n1".to_owned(),
                    wifi_profiles_copied: 1,
                    recovery_key: MOCK_RECOVERY_KEY.to_owned(),
                };
            }
            Some("complete") => {
                app.encrypt = true;
                app.percent = 100;
                app.step = Step::Complete {
                    disk: "/dev/nvme0n1".to_owned(),
                    encrypted: true,
                    wifi_profiles_copied: 1,
                };
            }
            _ => {
                app.step = Step::Welcome;
            }
        }
        app
    }

    pub fn selected(&self) -> Option<&DiskInfo> {
        self.selected_disk.and_then(|idx| self.disks.get(idx))
    }

    pub fn passphrase_issue(&self) -> Option<&'static str> {
        if !self.encrypt {
            return None;
        }
        if self.passphrase.value.len() < MIN_PASSPHRASE_LEN {
            return Some("Passphrase must be at least 4 characters.");
        }
        if self.passphrase.value.ends_with('\r') {
            return Some("Passphrase cannot end with a carriage return.");
        }
        if self.passphrase.value != self.confirm.value {
            return Some("Passphrases do not match.");
        }
        None
    }

    pub fn can_continue_disk(&self) -> bool {
        !self.loading_disks && self.selected().is_some()
    }

    pub fn can_continue_encryption(&self) -> bool {
        self.passphrase_issue().is_none()
    }

    pub fn can_start_install(&self) -> bool {
        self.selected().is_some() && self.passphrase_issue().is_none()
    }

    fn focus_cmd(&self) -> Commands {
        let target = match self.step {
            Step::Encryption if self.encrypt => Some(match self.focus {
                FocusField::Confirm => confirm_key(),
                FocusField::Passphrase => passphrase_key(),
            }),
            _ => None,
        };
        target.map_or_else(Vec::new, |key| vec![AppCommand::Focus(0, key)])
    }

    fn push_log(&mut self, line: String) {
        if self.logs.len() >= MAX_LOG_LINES {
            self.logs.pop_front();
        }
        self.logs.push_back(line);
    }

    fn scroll_logs_tail_cmd() -> AppCommand<u32, MockTick> {
        AppCommand::ScrollIntoView(
            0,
            triton_kit::ConsoleView::tail_key(NodeKey::named("installer-logs")),
        )
    }

    fn begin_install(&mut self) -> Commands {
        let Some(disk) = self.selected().cloned() else {
            return Vec::new();
        };
        if let Some(issue) = self.passphrase_issue() {
            self.error = Some(issue.to_owned());
            return Vec::new();
        }
        let passphrase = if self.encrypt {
            Some(Secret::new(self.passphrase.value.clone()))
        } else {
            None
        };
        self.error = None;
        self.step = Step::Progress;
        self.installing = true;
        self.show_logs = false;
        self.logs.clear();
        self.stage = "validate".to_owned();
        self.percent = 0;
        self.status_message = format!("Starting installation on {}…", disk.path);
        if self.mock {
            self.mock_queue = mock_install_stages()
                .into_iter()
                .filter(|ev| {
                    self.encrypt
                        || !matches!(ev, InstallEvent::Stage { stage, .. } if stage == "encrypt")
                })
                .map(|ev| match ev {
                    InstallEvent::Stage {
                        stage,
                        percent,
                        message: _,
                        written_bytes,
                    } if stage == "partition" => InstallEvent::Stage {
                        stage,
                        percent,
                        message: format!("Partitioning {}", disk.path),
                        written_bytes,
                    },
                    InstallEvent::Complete {
                        wifi_profiles_copied,
                        recovery_key,
                        ..
                    } => InstallEvent::Complete {
                        disk: disk.path.clone(),
                        encrypted: self.encrypt,
                        wifi_profiles_copied,
                        recovery_key: if self.encrypt { recovery_key } else { None },
                    },
                    other => other,
                })
                .collect();
            return vec![AppCommand::ScheduleTimer {
                tag: MockTick,
                delay: Duration::from_millis(280),
            }];
        }
        (self.run_install)(InstallRequest {
            disk: disk.path,
            expect_diskseq: disk.diskseq,
            hostname: None,
            encrypt: self.encrypt,
            recovery_key: self.encrypt,
            passphrase,
        });
        Vec::new()
    }

    pub fn handle_event(&mut self, event: InstallerEvent, _now: Instant) -> Commands {
        let mut scroll_tail = false;
        match event {
            InstallerEvent::DisksLoaded(Ok(disks)) => {
                self.loading_disks = false;
                self.error = None;
                self.disks = disks;
                if self.disks.is_empty() {
                    self.selected_disk = None;
                } else if self.selected_disk.is_none_or(|i| i >= self.disks.len()) {
                    self.selected_disk = Some(0);
                }
            }
            InstallerEvent::DisksLoaded(Err(err)) => {
                self.loading_disks = false;
                self.error = Some(err);
            }
            InstallerEvent::InstallProgress(ev) => match ev {
                InstallEvent::Stage {
                    stage,
                    percent,
                    message,
                    ..
                } => {
                    self.stage = stage;
                    self.percent = percent.min(100);
                    self.push_log(format!("[{:3}%] {message}", self.percent));
                    scroll_tail = self.show_logs;
                    self.status_message = message;
                }
                InstallEvent::Log { line } => {
                    self.push_log(line);
                    scroll_tail = self.show_logs;
                }
                InstallEvent::Complete {
                    disk,
                    encrypted,
                    wifi_profiles_copied,
                    recovery_key,
                } => {
                    self.installing = false;
                    self.percent = 100;
                    self.copied_key = false;
                    if let Some(key) = recovery_key.filter(|k| !k.is_empty()) {
                        self.step = Step::RecoveryKey {
                            disk,
                            wifi_profiles_copied,
                            recovery_key: key,
                        };
                    } else {
                        self.step = Step::Complete {
                            disk,
                            encrypted,
                            wifi_profiles_copied,
                        };
                    }
                }
                InstallEvent::Error { stage, message } => {
                    self.installing = false;
                    if !self.show_logs {
                        self.show_logs = true;
                        scroll_tail = true;
                    }
                    self.error = Some(format!("{stage}: {message}"));
                }
            },
            InstallerEvent::InstallFinished(Ok(())) => {
                self.installing = false;
            }
            InstallerEvent::InstallFinished(Err(err)) => {
                self.installing = false;
                if self.error.is_none() {
                    if !self.show_logs {
                        self.show_logs = true;
                        scroll_tail = true;
                    }
                    self.error = Some(err);
                }
            }
        }
        let mut cmds = Vec::new();
        if scroll_tail {
            cmds.push(Self::scroll_logs_tail_cmd());
        }
        cmds.push(AppCommand::RedrawAll);
        cmds
    }
}

fn copy_to_clipboard(text: &str) {
    if let Ok(mut child) = StdCommand::new("wl-copy")
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        && let Some(mut stdin) = child.stdin.take()
    {
        let _ = stdin.write_all(text.as_bytes());
    }
}

impl ShellApp for InstallerApp {
    type SurfaceId = u32;
    type Message = InstallerMsg;
    type Timer = MockTick;

    fn surfaces(&self) -> Vec<(u32, SurfaceSpec)> {
        vec![(
            0,
            SurfaceSpec::window(
                WindowSpec {
                    title: format!("Install {}", self.os_name),
                    app_id: APP_ID.to_owned(),
                    min_size: Some(MIN_WINDOW_SIZE),
                },
                WINDOW_SIZE,
            ),
        )]
    }

    fn view(&self, _id: u32, ctx: &mut ViewContext<'_>) -> Element<InstallerMsg> {
        view::screen(self, ctx)
    }

    fn update(&mut self, _id: u32, msg: InstallerMsg, _now: Instant) -> Commands {
        let mut refocus = false;
        let mut extra = Vec::new();
        match msg {
            InstallerMsg::Key(press) => {
                if press.key == Key::Escape {
                    match self.step {
                        Step::Disk => {
                            self.step = Step::Welcome;
                            self.error = None;
                        }
                        Step::Encryption => {
                            self.step = Step::Disk;
                            self.error = None;
                        }
                        Step::Confirm => {
                            self.step = Step::Encryption;
                            self.error = None;
                            refocus = true;
                        }
                        _ => {}
                    }
                } else if press.key == Key::Enter {
                    match self.step {
                        Step::Welcome => {
                            self.step = Step::Disk;
                            self.error = None;
                        }
                        Step::Disk if self.can_continue_disk() => {
                            self.step = Step::Encryption;
                            self.error = None;
                            refocus = true;
                        }
                        Step::Encryption if !self.encrypt && self.can_continue_encryption() => {
                            self.step = Step::Confirm;
                            self.error = None;
                        }
                        Step::Complete { .. } => {
                            PowerAction::Restart.run(self.mock);
                            if self.mock {
                                return vec![AppCommand::Quit];
                            }
                        }
                        _ => {}
                    }
                }
            }
            InstallerMsg::PassphraseKey(press) => {
                if press.key == Key::Tab || press.key == Key::Enter {
                    self.focus = FocusField::Confirm;
                    refocus = true;
                } else {
                    self.passphrase.apply_key(&press.to_event());
                    self.error = None;
                }
            }
            InstallerMsg::ConfirmKey(press) => {
                if press.key == Key::Tab {
                    self.focus = FocusField::Passphrase;
                    refocus = true;
                } else if press.key == Key::Enter && self.can_continue_encryption() {
                    self.step = Step::Confirm;
                    self.error = None;
                } else {
                    self.confirm.apply_key(&press.to_event());
                    self.error = None;
                }
            }
            InstallerMsg::SelectDisk(idx) => {
                if idx < self.disks.len() {
                    self.selected_disk = Some(idx);
                    self.error = None;
                }
            }
            InstallerMsg::RefreshDisks => {
                self.loading_disks = true;
                self.error = None;
                (self.load_disks)();
            }
            InstallerMsg::ToggleEncrypt => {
                self.encrypt = !self.encrypt;
                self.error = None;
                if self.encrypt {
                    self.focus = FocusField::Passphrase;
                    refocus = true;
                }
            }
            InstallerMsg::ToggleReveal => {
                self.revealed = !self.revealed;
            }
            InstallerMsg::ToggleLogs => {
                self.show_logs = !self.show_logs;
                if self.show_logs {
                    extra.push(Self::scroll_logs_tail_cmd());
                }
            }
            InstallerMsg::CopyRecoveryKey => {
                if let Step::RecoveryKey { recovery_key, .. } = &self.step {
                    if !self.mock {
                        copy_to_clipboard(recovery_key);
                    }
                    self.copied_key = true;
                }
            }
            InstallerMsg::Back => match self.step {
                Step::Disk => {
                    self.step = Step::Welcome;
                    self.error = None;
                }
                Step::Encryption => {
                    self.step = Step::Disk;
                    self.error = None;
                }
                Step::Confirm => {
                    self.step = Step::Encryption;
                    self.error = None;
                    refocus = true;
                }
                Step::Progress if !self.installing => {
                    self.step = Step::Confirm;
                    self.error = None;
                }
                _ => {}
            },
            InstallerMsg::Next => match self.step {
                Step::Welcome => {
                    self.step = Step::Disk;
                    self.error = None;
                }
                Step::Disk if self.can_continue_disk() => {
                    self.step = Step::Encryption;
                    self.error = None;
                    refocus = true;
                }
                Step::Encryption if self.can_continue_encryption() => {
                    self.step = Step::Confirm;
                    self.error = None;
                }
                _ => {}
            },
            InstallerMsg::StartInstall => {
                if matches!(self.step, Step::Confirm) && self.can_start_install() {
                    extra = self.begin_install();
                }
            }
            InstallerMsg::AcknowledgeRecoveryKey => {
                if let Step::RecoveryKey {
                    disk,
                    wifi_profiles_copied,
                    ..
                } = &self.step
                {
                    self.step = Step::Complete {
                        disk: disk.clone(),
                        encrypted: true,
                        wifi_profiles_copied: *wifi_profiles_copied,
                    };
                }
            }
            InstallerMsg::Close => {
                if !self.installing {
                    return vec![AppCommand::Quit];
                }
            }
            InstallerMsg::Restart => {
                PowerAction::Restart.run(self.mock);
                if self.mock {
                    return vec![AppCommand::Quit];
                }
            }
        }
        let mut cmds = if refocus {
            self.focus_cmd()
        } else {
            Vec::new()
        };
        cmds.extend(extra);
        cmds.push(AppCommand::RedrawAll);
        cmds
    }

    fn is_animating(&self, _id: u32, _now: Instant) -> bool {
        self.installing || self.loading_disks
    }

    fn on_start(&mut self, _now: Instant) -> Commands {
        (self.load_disks)();
        Vec::new()
    }

    fn on_close_requested(&mut self, _id: u32, _now: Instant) -> Commands {
        if self.installing {
            Vec::new()
        } else {
            vec![AppCommand::Quit]
        }
    }

    fn on_timer(&mut self, _: MockTick, now: Instant) -> Commands {
        let Some(ev) = self.mock_queue.pop_front() else {
            return Vec::new();
        };
        let mut cmds = self.handle_event(InstallerEvent::InstallProgress(ev), now);
        if !self.mock_queue.is_empty() {
            cmds.push(AppCommand::ScheduleTimer {
                tag: MockTick,
                delay: Duration::from_millis(280),
            });
        }
        cmds
    }
}

fn spawn_disk_loader(mock: bool, tx: EventSender<InstallerEvent>) -> DiskLoader {
    Box::new(move || {
        let tx = tx.clone();
        thread::spawn(move || {
            let result = if mock {
                Ok(mock_disks())
            } else {
                mercury::list_disks_blocking()
            };
            let _ = tx.send(InstallerEvent::DisksLoaded(result));
        });
    })
}

fn spawn_install_runner(tx: EventSender<InstallerEvent>) -> InstallRunner {
    Box::new(move |req: InstallRequest| {
        let tx = tx.clone();
        thread::spawn(move || {
            let progress_tx = tx.clone();
            let result = mercury::run_install_blocking(req, move |ev| {
                let _ = progress_tx.send(InstallerEvent::InstallProgress(ev));
            });
            let _ = tx.send(InstallerEvent::InstallFinished(result));
        });
    })
}

/// Launch the Live ISO installer window.
pub fn run(options: &InstallerOptions) -> Result<(), InstallerError> {
    let (tx, rx) = event_channel::<InstallerEvent>();
    let loader = spawn_disk_loader(options.mock, tx.clone());
    let runner = if options.mock {
        Box::new(|_| {})
    } else {
        spawn_install_runner(tx)
    };
    let app = InstallerApp::new(options.mock, loader, runner);
    run_with_events(app, rx, InstallerApp::handle_event)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn validates_encryption_passphrase_and_steps() {
        let mut app = InstallerApp::sample();
        let now = Instant::now();
        assert_eq!(app.step, Step::Welcome);

        app.update(0, InstallerMsg::Next, now);
        assert_eq!(app.step, Step::Disk);
        assert!(app.can_continue_disk());

        app.update(0, InstallerMsg::Next, now);
        assert_eq!(app.step, Step::Encryption);

        app.encrypt = true;
        assert!(app.passphrase_issue().is_some());
        assert!(!app.can_continue_encryption());

        app.passphrase = TextInputState::new("correct-horse");
        app.confirm = TextInputState::new("wrong-horse");
        assert_eq!(app.passphrase_issue(), Some("Passphrases do not match."));

        app.confirm = TextInputState::new("correct-horse");
        assert_eq!(app.passphrase_issue(), None);
        assert!(app.can_continue_encryption());

        app.update(0, InstallerMsg::Next, now);
        assert_eq!(app.step, Step::Confirm);
        assert!(app.can_start_install());
    }

    #[test]
    fn advances_through_progress_and_recovery_key_to_complete() {
        let mut app = InstallerApp::sample_at(Some("progress"));
        let now = Instant::now();
        app.handle_event(
            InstallerEvent::InstallProgress(InstallEvent::Stage {
                stage: "install".into(),
                percent: 72,
                message: "Writing the system · 1,280 MiB on disk".into(),
                written_bytes: Some(1280 * 1024 * 1024),
            }),
            now,
        );
        assert_eq!(app.percent, 72);
        assert_eq!(app.stage, "install");

        app.handle_event(
            InstallerEvent::InstallProgress(InstallEvent::Complete {
                disk: "/dev/nvme0n1".into(),
                encrypted: true,
                wifi_profiles_copied: 1,
                recovery_key: Some(MOCK_RECOVERY_KEY.into()),
            }),
            now,
        );
        assert_eq!(
            app.step,
            Step::RecoveryKey {
                disk: "/dev/nvme0n1".into(),
                wifi_profiles_copied: 1,
                recovery_key: MOCK_RECOVERY_KEY.into(),
            }
        );

        app.update(0, InstallerMsg::AcknowledgeRecoveryKey, now);
        assert_eq!(
            app.step,
            Step::Complete {
                disk: "/dev/nvme0n1".into(),
                encrypted: true,
                wifi_profiles_copied: 1,
            }
        );
    }

    #[test]
    fn closes_when_idle_and_blocks_close_while_installing() {
        let mut app = InstallerApp::sample();
        let now = Instant::now();
        assert_eq!(app.surfaces().len(), 1);
        assert!(app.on_close_requested(0, now).contains(&AppCommand::Quit));
        assert!(
            app.update(0, InstallerMsg::Close, now)
                .contains(&AppCommand::Quit)
        );

        app.installing = true;
        assert!(app.on_close_requested(0, now).is_empty());
        assert!(
            !app.update(0, InstallerMsg::Close, now)
                .contains(&AppCommand::Quit)
        );
    }
}
