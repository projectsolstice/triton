//! Client for Mercury's privileged live installer and first-boot helpers.

use std::path::Path;
use std::process::Stdio;

use serde::Deserialize;
use tokio::io::{AsyncBufReadExt as _, AsyncWriteExt as _, BufReader};
use tokio::process::{Child, Command};

use crate::Secret;

const INSTALL: &str = "/usr/libexec/mercury/mercury-install";
const OOBE_FINISH: &str = "/usr/libexec/mercury/mercury-oobe-finish";
pub const HANDOFF_PATH: &str = "/etc/mercury/install-handoff.json";

#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
pub struct InstallHandoff {
    #[serde(default)]
    pub installed_from_live: bool,
    #[serde(default)]
    pub encrypted: bool,
    #[serde(default)]
    pub wifi_profiles_copied: usize,
    #[serde(default)]
    pub hostname: Option<String>,
}

pub fn read_handoff() -> Option<InstallHandoff> {
    read_handoff_from(Path::new(HANDOFF_PATH))
}

pub fn read_handoff_from(path: &Path) -> Option<InstallHandoff> {
    let text = std::fs::read_to_string(path).ok()?;
    serde_json::from_str(&text).ok()
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct PartitionInfo {
    pub path: String,
    pub size_bytes: u64,
    pub fstype: Option<String>,
    pub label: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct DiskInfo {
    pub path: String,
    pub name: String,
    #[serde(default)]
    pub diskseq: Option<u64>,
    pub model: String,
    pub serial: String,
    pub size_bytes: u64,
    pub removable: bool,
    pub transport: String,
    pub rotational: bool,
    pub partitions: Vec<PartitionInfo>,
}

#[derive(Debug, Clone)]
pub struct InstallRequest {
    pub disk: String,
    pub expect_diskseq: Option<u64>,
    pub hostname: Option<String>,
    pub encrypt: bool,
    pub recovery_key: bool,
    pub passphrase: Option<Secret>,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(tag = "event", rename_all = "snake_case")]
pub enum InstallEvent {
    Stage {
        stage: String,
        percent: u8,
        message: String,
        #[serde(default)]
        written_bytes: Option<u64>,
    },
    #[serde(skip_deserializing)]
    Log {
        line: String,
    },
    Complete {
        disk: String,
        encrypted: bool,
        wifi_profiles_copied: usize,
        #[serde(default)]
        recovery_key: Option<String>,
    },
    Error {
        stage: String,
        message: String,
    },
}

#[derive(Debug, Clone)]
pub struct OobeFinishRequest {
    pub enroll_tpm2: bool,
    pub tpm2_pcrs: Option<String>,
    pub luks_passphrase: Option<Secret>,
    pub enroll_secure_boot: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct OobeFinishResult {
    pub marker: String,
    pub tpm2_enrolled_devices: Vec<String>,
    pub secure_boot_enrolled: bool,
    #[serde(default)]
    pub secure_boot_status: Option<String>,
}

impl OobeFinishResult {
    /// True when Secure Boot MOK enrollment was queued and requires
    /// confirmation in MokManager on the next restart.
    pub fn needs_secure_boot_reboot(&self) -> bool {
        match self.secure_boot_status.as_deref() {
            Some("pending_reboot") => true,
            Some("enrolled") | Some("skipped") => false,
            _ => self.secure_boot_enrolled,
        }
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct SystemCapabilities {
    pub has_tpm2: bool,
    pub has_luks_root: bool,
    pub is_uefi: bool,
    pub secure_boot_enabled: bool,
}

#[derive(Deserialize)]
#[serde(untagged)]
enum DiskReply {
    Listed { disks: Vec<DiskInfo> },
    Failed { event: DiskError, message: String },
}

#[derive(Deserialize)]
#[serde(rename_all = "snake_case")]
enum DiskError {
    Error,
}

pub fn parse_disks_json(json: &str) -> Result<Vec<DiskInfo>, String> {
    match serde_json::from_str(json).map_err(json_error)? {
        DiskReply::Listed { disks } => Ok(disks),
        DiskReply::Failed {
            event: DiskError::Error,
            message,
        } => Err(message),
    }
}

pub fn parse_install_event(line: &str) -> Result<InstallEvent, String> {
    serde_json::from_str(line).map_err(json_error)
}

#[derive(Deserialize)]
#[serde(tag = "status", rename_all = "snake_case")]
enum OobeReply {
    Complete(OobeFinishResult),
    Error { message: String },
}

pub fn parse_oobe_finish_json(json: &str) -> Result<OobeFinishResult, String> {
    match serde_json::from_str(json).map_err(json_error)? {
        OobeReply::Complete(result) => Ok(result),
        OobeReply::Error { message } => Err(message),
    }
}

fn json_error(err: serde_json::Error) -> String {
    format!("invalid Mercury helper response: {err}")
}

fn privileged(program: &str) -> Command {
    let mut cmd = if rustix::process::geteuid().is_root() {
        Command::new(program)
    } else {
        let mut cmd = Command::new("pkexec");
        cmd.arg(program);
        cmd
    };
    cmd.env("LC_ALL", "C");
    cmd
}

pub async fn list_disks() -> Result<Vec<DiskInfo>, String> {
    let output = privileged(INSTALL)
        .args(["list-disks", "--json"])
        .output()
        .await
        .map_err(|err| format!("could not list installation disks: {err}"))?;
    let stdout = String::from_utf8_lossy(&output.stdout);
    let disks = parse_disks_json(&stdout);
    if output.status.success() {
        disks
    } else if let Err(message) = disks
        && !stdout.trim().is_empty()
    {
        Err(message)
    } else {
        Err(failed("disk listing", &output))
    }
}

fn failed(operation: &str, output: &std::process::Output) -> String {
    let stderr = String::from_utf8_lossy(&output.stderr);
    if stderr.trim().is_empty() {
        format!("Mercury {operation} failed ({})", output.status)
    } else {
        format!("Mercury {operation} failed: {}", stderr.trim())
    }
}

fn passphrase_input(cmd: &mut Command, passphrase: Option<&Secret>) -> Result<(), String> {
    let Some(passphrase) = passphrase else {
        cmd.stdin(Stdio::null());
        return Ok(());
    };
    if passphrase.expose().is_empty() || passphrase.expose().ends_with('\r') {
        return Err("passphrase must be nonempty and cannot end with a carriage return".into());
    }
    cmd.args(["--passphrase-fd", "0"]).stdin(Stdio::piped());
    Ok(())
}

async fn write_passphrase(child: &mut Child, passphrase: Option<&Secret>) -> Result<(), String> {
    if let Some(passphrase) = passphrase {
        let mut stdin = child
            .stdin
            .take()
            .ok_or("Mercury passphrase input unavailable")?;
        stdin
            .write_all(passphrase.expose().as_bytes())
            .await
            .map_err(|err| format!("could not send Mercury passphrase: {err}"))?;
        stdin
            .write_all(b"\n")
            .await
            .map_err(|err| format!("could not finish sending Mercury passphrase: {err}"))?;
    }
    Ok(())
}

pub async fn run_install(
    req: InstallRequest,
    mut on_event: impl FnMut(InstallEvent) + Send,
) -> Result<(), String> {
    let mut cmd = privileged(INSTALL);
    cmd.args(["run", "--json", "--disk", &req.disk])
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    if let Some(seq) = req.expect_diskseq {
        cmd.arg("--expect-diskseq").arg(seq.to_string());
    }
    if let Some(hostname) = &req.hostname {
        cmd.arg("--hostname").arg(hostname);
    }
    let passphrase = if req.encrypt {
        cmd.arg("--encrypt");
        if req.recovery_key {
            cmd.arg("--recovery-key");
        }
        Some(
            req.passphrase
                .as_ref()
                .ok_or("encryption requires a passphrase")?,
        )
    } else {
        None
    };
    passphrase_input(&mut cmd, passphrase)?;

    let mut child = cmd
        .spawn()
        .map_err(|err| format!("could not start Mercury installer: {err}"))?;
    let stdout = child
        .stdout
        .take()
        .ok_or("Mercury installer output unavailable")?;
    let stderr = child
        .stderr
        .take()
        .ok_or("Mercury installer log stream unavailable")?;
    let mut out_lines = BufReader::new(stdout).lines();
    let mut err_lines = BufReader::new(stderr).lines();
    let input_error = write_passphrase(&mut child, passphrase).await.err();
    let mut helper_error = None;
    let mut protocol_error = None;
    let mut complete = false;
    let mut stderr_tail: Vec<String> = Vec::new();
    let mut out_done = false;
    let mut err_done = false;
    while !out_done || !err_done {
        tokio::select! {
            line = out_lines.next_line(), if !out_done => match line {
                Ok(Some(line)) => match parse_install_event(&line) {
                    Ok(event) => {
                        match &event {
                            InstallEvent::Complete { .. } => complete = true,
                            InstallEvent::Error { stage, message } => {
                                helper_error = Some(format!("{stage}: {message}"));
                            }
                            InstallEvent::Stage { .. } | InstallEvent::Log { .. } => {}
                        }
                        on_event(event);
                    }
                    Err(err) => {
                        protocol_error.get_or_insert(err);
                    }
                },
                Ok(None) => out_done = true,
                Err(err) => {
                    protocol_error = Some(format!("could not read Mercury installer output: {err}"));
                    out_done = true;
                }
            },
            line = err_lines.next_line(), if !err_done => match line {
                Ok(Some(line)) => {
                    let trimmed = line.trim();
                    if !trimmed.is_empty() {
                        if stderr_tail.len() >= 12 {
                            stderr_tail.remove(0);
                        }
                        stderr_tail.push(trimmed.to_owned());
                        on_event(InstallEvent::Log { line: trimmed.to_owned() });
                    }
                }
                Ok(None) | Err(_) => err_done = true,
            },
        }
    }
    let status = child
        .wait()
        .await
        .map_err(|err| format!("could not wait for Mercury installer: {err}"))?;
    let stderr = stderr_tail.join("\n");
    if let Some(err) = helper_error.or(input_error).or(protocol_error) {
        Err(err)
    } else if !status.success() {
        if stderr.is_empty() {
            Err(format!("Mercury installer failed ({status})"))
        } else {
            Err(format!("Mercury installer failed: {stderr}"))
        }
    } else if !complete {
        Err("Mercury installer exited without a completion event".into())
    } else {
        Ok(())
    }
}

pub async fn finish_oobe(req: OobeFinishRequest) -> Result<OobeFinishResult, String> {
    let mut cmd = privileged(OOBE_FINISH);
    cmd.arg("--json")
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let passphrase = if req.enroll_tpm2 {
        cmd.arg("--enroll-tpm2");
        if let Some(pcrs) = &req.tpm2_pcrs {
            cmd.arg("--tpm2-pcrs").arg(pcrs);
        }
        req.luks_passphrase.as_ref()
    } else {
        None
    };
    if req.enroll_secure_boot {
        cmd.arg("--enroll-secure-boot");
    }
    passphrase_input(&mut cmd, passphrase)?;
    let mut child = cmd
        .spawn()
        .map_err(|err| format!("could not start Mercury first-boot helper: {err}"))?;
    let input_error = write_passphrase(&mut child, passphrase).await.err();
    let output = child
        .wait_with_output()
        .await
        .map_err(|err| format!("could not wait for Mercury first-boot helper: {err}"))?;
    let stdout = String::from_utf8_lossy(&output.stdout);
    let result = parse_oobe_finish_json(&stdout);
    if let Err(message) = &result
        && !stdout.trim().is_empty()
    {
        return Err(message.clone());
    }
    if let Some(err) = input_error {
        return Err(err);
    }
    if output.status.success() {
        result
    } else {
        Err(failed("first-boot setup", &output))
    }
}

/// Read UEFI SecureBoot directly from efivarfs (4-byte attributes + 1-byte value).
fn read_secure_boot_efivar() -> Option<bool> {
    let data =
        std::fs::read("/sys/firmware/efi/efivars/SecureBoot-8be4df61-93ca-11d2-aa0d-00e098032b8c")
            .ok()?;
    data.get(4).map(|&b| b == 1)
}

pub async fn probe_capabilities() -> SystemCapabilities {
    let luks = Command::new("lsblk")
        .args(["-nrpo", "FSTYPE"])
        .env("LC_ALL", "C")
        .output()
        .await;
    let reports = |output: std::io::Result<std::process::Output>, value: &str| {
        output.is_ok_and(|output| {
            output.status.success()
                && String::from_utf8_lossy(&output.stdout)
                    .lines()
                    .any(|line| line.trim() == value)
        })
    };
    let secure_boot_enabled = match read_secure_boot_efivar() {
        Some(enabled) => enabled,
        None => reports(
            Command::new("mokutil")
                .arg("--sb-state")
                .env("LC_ALL", "C")
                .output()
                .await,
            "SecureBoot enabled",
        ),
    };
    SystemCapabilities {
        has_tpm2: Path::new("/dev/tpmrm0").exists(),
        has_luks_root: reports(luks, "crypto_LUKS"),
        is_uefi: Path::new("/sys/firmware/efi").is_dir(),
        secure_boot_enabled,
    }
}

/// Run [`list_disks`] on the shared setup runtime.
pub fn list_disks_blocking() -> Result<Vec<DiskInfo>, String> {
    crate::runtime::block_on(list_disks())
        .map_err(|err| format!("failed to start async runtime: {err}"))?
}

/// Run [`run_install`] on the shared setup runtime.
pub fn run_install_blocking(
    req: InstallRequest,
    on_event: impl FnMut(InstallEvent) + Send,
) -> Result<(), String> {
    crate::runtime::block_on(run_install(req, on_event))
        .map_err(|err| format!("failed to start async runtime: {err}"))?
}

/// Run [`finish_oobe`] on the shared setup runtime.
pub fn finish_oobe_blocking(req: OobeFinishRequest) -> Result<OobeFinishResult, String> {
    crate::runtime::block_on(finish_oobe(req))
        .map_err(|err| format!("failed to start async runtime: {err}"))?
}

/// Run [`probe_capabilities`] on the shared setup runtime.
pub fn probe_capabilities_blocking() -> SystemCapabilities {
    crate::runtime::block_on(probe_capabilities()).unwrap_or_default()
}

/// Set the static hostname via `org.freedesktop.hostname1` over D-Bus
/// (allowed for `greeter` during OOBE).
pub async fn set_hostname(hostname: &str) -> Result<(), String> {
    let conn = zbus::Connection::system()
        .await
        .map_err(|err| format!("could not connect to system bus: {err}"))?;
    crate::dbus::call::<_, ()>(
        &conn,
        "org.freedesktop.hostname1",
        "/org/freedesktop/hostname1",
        "org.freedesktop.hostname1",
        "SetStaticHostname",
        &(hostname, true),
    )
    .await
    .map_err(|err| format!("hostname update failed: {err}"))
}

/// Run [`set_hostname`] on the shared setup runtime.
pub fn set_hostname_blocking(hostname: &str) -> Result<(), String> {
    crate::runtime::block_on(set_hostname(hostname))
        .map_err(|err| format!("failed to start async runtime: {err}"))?
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_disk_envelope_and_nullable_partition_metadata() {
        let disks = parse_disks_json(r#"{"disks":[{
            "path":"/dev/nvme0n1","name":"nvme0n1","model":"NVMe SSD","serial":"",
            "size_bytes":1000204886016,"removable":false,"transport":"nvme","rotational":false,
            "partitions":[{"path":"/dev/nvme0n1p1","size_bytes":272629760,"fstype":"vfat","label":null}]
        }]}"#).expect("disk response");
        let disk = &disks[0];
        assert_eq!(disk.size_bytes, 1_000_204_886_016);
        assert_eq!(disk.transport, "nvme");
        assert_eq!(
            disk.partitions,
            [PartitionInfo {
                path: "/dev/nvme0n1p1".into(),
                size_bytes: 272_629_760,
                fstype: Some("vfat".into()),
                label: None,
            }]
        );
        assert_eq!(parse_disks_json(r#"{"disks":[]}"#), Ok(vec![]));
        assert_eq!(
            parse_disks_json(r#"{"event":"error","stage":"list-disks","message":"lsblk failed"}"#),
            Err("lsblk failed".into()),
        );
        assert!(parse_disks_json("[]").is_err());
        assert!(parse_disks_json(r#"{"disks":[{"path":"/dev/sda"}]}"#).is_err());
    }

    #[test]
    fn parses_all_three_install_events() {
        assert_eq!(
            parse_install_event(
                r#"{"event":"stage","stage":"install","percent":50,"message":"Installing"}"#
            ),
            Ok(InstallEvent::Stage {
                stage: "install".into(),
                percent: 50,
                message: "Installing".into(),
                written_bytes: None,
            }),
        );
        assert_eq!(
            parse_install_event(
                r#"{"event":"complete","percent":100,"disk":"/dev/vda","encrypted":false,
                "esp_part":"/dev/vda1","root_part":"/dev/vda2","luks_uuid":null,"root_uuid":"test",
                "target_imgref":"registry.example/mercury:latest","wifi_profiles_copied":2}"#
            ),
            Ok(InstallEvent::Complete {
                disk: "/dev/vda".into(),
                encrypted: false,
                wifi_profiles_copied: 2,
                recovery_key: None,
            }),
        );
        assert_eq!(
            parse_install_event(
                r#"{"event":"complete","percent":100,"disk":"/dev/vda","encrypted":true,
                "esp_part":"/dev/vda1","root_part":"/dev/vda2","luks_uuid":"u","root_uuid":"test",
                "target_imgref":"registry.example/mercury:latest","wifi_profiles_copied":1,
                "recovery_key":"AAAA-BBBB-CCCC-DDDD-EEEE-FFFF-2222-3333"}"#
            ),
            Ok(InstallEvent::Complete {
                disk: "/dev/vda".into(),
                encrypted: true,
                wifi_profiles_copied: 1,
                recovery_key: Some("AAAA-BBBB-CCCC-DDDD-EEEE-FFFF-2222-3333".into()),
            }),
        );
        assert_eq!(
            parse_install_event(
                r#"{"event":"error","stage":"partition","message":"disk is in use"}"#
            ),
            Ok(InstallEvent::Error {
                stage: "partition".into(),
                message: "disk is in use".into()
            }),
        );
        assert!(parse_install_event(r#"{"event":"unexpected"}"#).is_err());
        assert!(
            parse_install_event(
                r#"{"event":"stage","stage":"install","percent":256,"message":"too high"}"#
            )
            .is_err()
        );
        assert!(parse_install_event("not JSON").is_err());
    }

    #[test]
    fn parses_oobe_success_and_error_responses() {
        assert_eq!(
            parse_oobe_finish_json(
                r#"{"status":"complete","marker":"/var/lib/mercury/oobe-complete",
                "tpm2_enrolled_devices":["/dev/vda2"],"secure_boot_enrolled":true}"#
            ),
            Ok(OobeFinishResult {
                marker: "/var/lib/mercury/oobe-complete".into(),
                tpm2_enrolled_devices: vec!["/dev/vda2".into()],
                secure_boot_enrolled: true,
                secure_boot_status: None,
            }),
        );
        let pending = parse_oobe_finish_json(
            r#"{"status":"complete","marker":"/var/lib/mercury/oobe-complete",
            "tpm2_enrolled_devices":[],"secure_boot_enrolled":false,
            "secure_boot_status":"pending_reboot"}"#,
        )
        .expect("pending_reboot response");
        assert!(pending.needs_secure_boot_reboot());
        let enrolled = parse_oobe_finish_json(
            r#"{"status":"complete","marker":"/var/lib/mercury/oobe-complete",
            "tpm2_enrolled_devices":[],"secure_boot_enrolled":true,
            "secure_boot_status":"enrolled"}"#,
        )
        .expect("enrolled response");
        assert!(!enrolled.needs_secure_boot_reboot());
        assert_eq!(
            parse_oobe_finish_json(
                r#"{"status":"error","message":"OOBE is not active on this boot"}"#
            ),
            Err("OOBE is not active on this boot".into()),
        );
        assert!(parse_oobe_finish_json(r#"{"status":"complete"}"#).is_err());
        assert!(parse_oobe_finish_json(r#"{"status":"pending","marker":"/somewhere"}"#).is_err());
    }
}
