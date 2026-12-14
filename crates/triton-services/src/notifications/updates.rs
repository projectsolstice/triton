//! Remind once per deployment, without equating build time with staging time.
use std::path::Path;
use std::time::Duration;

use jiff::Timestamp;
use serde_json::Value;
use tokio::process::Command;

use super::{PATH, Server};

const DAY: i64 = 86_400;
type Message = (&'static str, &'static str);

fn reminder(status: &Value, previous: &str, now: i64) -> Option<(String, Option<Message>)> {
    if let Some(staged) = status.get("staged").filter(|v| !v.is_null()) {
        let id = staged["image"]["imageDigest"].as_str()?;
        let (last, since) = previous.split_once(' ').unwrap_or_default();
        if last != id {
            return Some((format!("{id} {now}"), None));
        }
        if now - since.parse::<i64>().ok()? < 7 * DAY {
            return None;
        }
        return Some((
            format!("{id} sent"),
            Some((
                "System update ready",
                "Restart to apply the staged system update.",
            )),
        ));
    }
    let booted = &status["booted"]["image"];
    let id = booted["imageDigest"].as_str()?;
    let built = booted["timestamp"].as_str()?.parse::<Timestamp>().ok()?;
    let key = format!("booted {id}");
    if now - built.as_second() >= 14 * DAY && previous != key {
        return Some((
            key,
            Some((
                "Check for system updates",
                "This system image is over two weeks old and no update is staged.",
            )),
        ));
    }
    (previous.starts_with("sha256:")).then(|| (String::new(), None))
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
    if let Some((state, message)) =
        reminder(&data["status"], &previous, Timestamp::now().as_second())
    {
        if let Some((summary, body)) = message {
            let interface = conn.object_server().interface::<_, Server>(PATH).await?;
            interface.get().await.notify(
                "System".into(),
                0,
                "system-software-update".into(),
                summary.into(),
                body.into(),
                Vec::new(),
                Default::default(),
                -1,
            );
        }
        tokio::fs::write(file, state).await?;
    }
    Ok(())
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
    loop {
        if let Err(err) = check(&conn, &file).await {
            tracing::debug!(%err, "cannot check system updates");
        }
        tokio::time::sleep(Duration::from_secs(86400)).await;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    #[test]
    fn staged_age_starts_at_first_observation() {
        let status = json!({"staged":{"image":{"imageDigest":"sha256:a"}}});
        let (state, note) = reminder(&status, "", 100 * DAY).unwrap();
        assert!(note.is_none());
        assert!(reminder(&status, &state, 106 * DAY).is_none());
        let (sent, note) = reminder(&status, &state, 107 * DAY).unwrap();
        assert!(note.is_some());
        assert!(reminder(&status, &sent, 108 * DAY).is_none());
    }
    #[test]
    fn stale_warning_needs_a_timestamp_and_is_sent_once() {
        let mut status = json!({"booted":{"image":{"imageDigest":"sha256:a"}}});
        assert!(reminder(&status, "", 15 * DAY).is_none());
        status["booted"]["image"]["timestamp"] = json!("1970-01-01T00:00:00Z");
        let (sent, note) = reminder(&status, "", 15 * DAY).unwrap();
        assert!(note.is_some());
        assert!(reminder(&status, &sent, 16 * DAY).is_none());
    }
}
