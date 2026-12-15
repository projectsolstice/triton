//! Remind once per deployment, without equating build time with staging time.
use std::collections::HashMap;
use std::path::Path;
use std::time::Duration;

use jiff::Timestamp;
use serde_json::Value;
use tokio::process::Command;
use zbus::OwnedVariant;

use super::{PATH, Server};

const DAY: i64 = 86_400;
const POLL_INTERVAL: Duration = Duration::from_secs(3600);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Notice {
    icon: &'static str,
    summary: &'static str,
    body: &'static str,
    critical: bool,
}

fn reminder(
    status: &Value,
    previous: &str,
    now: i64,
    reboot_locked: bool,
) -> Option<(String, Option<Notice>)> {
    if let Some(staged) = status.get("staged").filter(|v| !v.is_null()) {
        let id = staged["image"]["imageDigest"].as_str()?;
        let (last, since) = previous.split_once(' ').unwrap_or_default();
        if last != id {
            return Some((format!("{id} {now}"), None));
        }
        if reboot_locked || now - since.parse::<i64>().ok()? < 7 * DAY {
            return None;
        }
        return Some((
            format!("{id} sent"),
            Some(Notice {
                icon: "system-software-update",
                summary: "System update ready",
                body: "Restart to apply the staged system update.",
                critical: false,
            }),
        ));
    }
    let booted = &status["booted"]["image"];
    if let (Some(id), Some(built)) = (
        booted["imageDigest"].as_str(),
        booted["timestamp"]
            .as_str()
            .and_then(|ts| ts.parse::<Timestamp>().ok()),
    ) {
        let key = format!("booted {id}");
        if now - built.as_second() >= 14 * DAY && previous != key {
            return Some((
                key,
                Some(Notice {
                    icon: "dialog-warning",
                    summary: "Check for system updates",
                    body: "This system image is over two weeks old and no update is staged.",
                    critical: true,
                }),
            ));
        }
    }
    (!previous.is_empty() && !previous.starts_with("booted ")).then(|| (String::new(), None))
}

async fn write_atomic(file: &Path, state: &str) -> std::io::Result<()> {
    let tmp = file.with_extension("tmp");
    tokio::fs::write(&tmp, state).await?;
    tokio::fs::rename(&tmp, file).await
}

async fn check(
    conn: &zbus::Connection,
    file: &Path,
) -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
    let result = Command::new("/usr/bin/bootc")
        .args(["status", "--json"])
        .output()
        .await?;
    if !result.status.success() {
        return Err("bootc status failed".into());
    }
    let data: Value = serde_json::from_slice(&result.stdout)?;
    let previous = match tokio::fs::read_to_string(file).await {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => String::new(),
        other => other?,
    };
    let reboot_locked = crate::session::reboot_lock_async().await.is_some();
    if let Some((state, notice)) = reminder(
        &data["status"],
        &previous,
        Timestamp::now().as_second(),
        reboot_locked,
    ) {
        if let Some(notice) = notice {
            let mut hints: HashMap<String, OwnedVariant> = HashMap::new();
            if notice.critical {
                hints.insert("urgency".into(), 2u8.into());
            }
            let interface = conn.object_server().interface::<_, Server>(PATH).await?;
            interface.get().await.notify(
                "System".into(),
                0,
                notice.icon.into(),
                notice.summary.into(),
                notice.body.into(),
                Vec::new(),
                hints,
                -1,
            );
        }
        write_atomic(file, &state).await?;
    }
    Ok(())
}

fn should_check(last_check: Option<i64>, now: i64) -> bool {
    last_check.is_none_or(|prev| now - prev >= DAY)
}

pub(super) async fn run(conn: zbus::Connection) {
    if !Path::new("/usr/bin/bootc").exists() || Path::new("/run/mercury/live-mode").exists() {
        return;
    }
    let Some(dir) = crate::xdg::state_home().map(|p| p.join("triton")) else {
        return;
    };
    if tokio::fs::create_dir_all(&dir).await.is_err() {
        return;
    }
    let file = dir.join("system-update");
    tokio::time::sleep(Duration::from_secs(600)).await;
    let mut last_check = None;
    loop {
        let now = Timestamp::now().as_second();
        if should_check(last_check, now) {
            if let Err(err) = check(&conn, &file).await {
                tracing::debug!(%err, "cannot check system updates");
            }
            last_check = Some(now);
        }
        tokio::time::sleep(POLL_INTERVAL).await;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn staged_age_starts_at_first_observation() {
        let status = json!({"staged":{"image":{"imageDigest":"sha256:a"}}});
        let (state, note) = reminder(&status, "", 100 * DAY, false).unwrap();
        assert!(note.is_none());
        assert!(reminder(&status, &state, 106 * DAY, false).is_none());
        let (sent, note) = reminder(&status, &state, 107 * DAY, false).unwrap();
        let note = note.unwrap();
        assert_eq!(note.icon, "system-software-update");
        assert!(!note.critical);
        assert!(reminder(&status, &sent, 108 * DAY, false).is_none());
    }

    #[test]
    fn staged_reminder_waits_for_reboot_lock_to_clear() {
        let status = json!({"staged":{"image":{"imageDigest":"sha256:a"}}});
        let (state, note) = reminder(&status, "", 100 * DAY, true).unwrap();
        assert!(note.is_none());
        assert!(reminder(&status, &state, 107 * DAY, true).is_none());
        let (_, note) = reminder(&status, &state, 107 * DAY, false).unwrap();
        assert_eq!(note.unwrap().summary, "System update ready");
    }

    #[test]
    fn stale_warning_needs_a_timestamp_and_is_sent_once() {
        let mut status = json!({"booted":{"image":{"imageDigest":"sha256:a"}}});
        assert!(reminder(&status, "", 15 * DAY, false).is_none());
        status["booted"]["image"]["timestamp"] = json!("1970-01-01T00:00:00Z");
        let (sent, note) = reminder(&status, "", 15 * DAY, false).unwrap();
        let note = note.unwrap();
        assert_eq!(note.icon, "dialog-warning");
        assert!(note.critical);
        assert!(reminder(&status, &sent, 16 * DAY, false).is_none());
    }

    #[test]
    fn clears_staged_state_without_booted_timestamp() {
        let status = json!({"booted":{"image":{"imageDigest":"sha256:a"}}});
        let (cleared, note) = reminder(&status, "sha512:old 100", 15 * DAY, false).unwrap();
        assert!(cleared.is_empty());
        assert!(note.is_none());
        assert!(reminder(&status, "booted sha256:a", 15 * DAY, false).is_none());
    }

    #[test]
    fn wall_clock_check_runs_daily_across_suspend() {
        assert!(should_check(None, 100 * DAY));
        assert!(!should_check(Some(100 * DAY), 100 * DAY + 3600));
        assert!(should_check(Some(100 * DAY), 101 * DAY));
    }
}
