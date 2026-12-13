//! The brightness of external monitors, over DDC/CI through `ddcutil`. It is
//! slow, so monitors are looked for only when asked, and a level once set is
//! taken to hold.

use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::time::Duration;

use tokio::sync::mpsc;
use tracing::{debug, warn};

use crate::model::{Command, Monitor, Update};
use crate::model::{Event, Failure};
use crate::runtime::{Sink, drain_latest};

/// VCP feature 0x10 is brightness.
const BRIGHTNESS: &str = "10";
const DETECT_TIMEOUT: Duration = Duration::from_secs(10);
const VCP_TIMEOUT: Duration = Duration::from_secs(5);

struct Found {
    monitor: Monitor,
    /// What the monitor calls full brightness.
    max: u32,
}

async fn ddcutil(program: &Path, args: &[&str], limit: Duration) -> std::io::Result<String> {
    let mut cmd = tokio::process::Command::new(program);
    cmd.args(args)
        .env("LC_ALL", "C")
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .kill_on_drop(true);
    let out = tokio::time::timeout(limit, cmd.output())
        .await
        .map_err(|_| std::io::Error::new(std::io::ErrorKind::TimedOut, "ddcutil timed out"))??;
    if out.status.success() {
        Ok(String::from_utf8_lossy(&out.stdout).into_owned())
    } else {
        Err(std::io::Error::other(format!("ddcutil: {}", out.status)))
    }
}

/// The I2C bus and name of each display `ddcutil detect --brief` can talk to.
fn parse_detect(text: &str) -> Vec<(u8, String)> {
    let mut found = Vec::new();
    // A block starts at the margin; "Invalid display" ones are left out.
    let mut usable = false;
    let mut bus = None;
    for line in text.lines() {
        if !line.starts_with(char::is_whitespace) {
            usable = line.starts_with("Display ");
            bus = None;
            continue;
        }
        if !usable {
            continue;
        }
        let Some((key, value)) = line.trim().split_once(':') else {
            continue;
        };
        let value = value.trim();
        match key {
            "I2C bus" => bus = value.rsplit('-').next().and_then(|n| n.parse().ok()),
            "Monitor" => {
                if let Some(bus) = bus.take() {
                    // Maker, model, serial.
                    let model = value.split(':').nth(1).filter(|m| !m.is_empty());
                    found.push((bus, model.unwrap_or("Monitor").to_owned()));
                }
            }
            _ => {}
        }
    }
    found
}

/// Current and highest from `VCP 10 C 50 100`.
fn parse_level(text: &str) -> Option<(u32, u32)> {
    let mut words = text.split_whitespace().skip_while(|w| *w != "VCP").skip(3);
    let current = words.next()?.parse().ok()?;
    let max = words.next()?.parse().ok().filter(|max| *max > 0)?;
    Some((current, max))
}

async fn detect(program: &Path) -> Vec<Found> {
    let listed = match ddcutil(program, &["detect", "--brief"], DETECT_TIMEOUT).await {
        Ok(text) => parse_detect(&text),
        Err(err) => {
            debug!(%err, "no monitors over DDC");
            return Vec::new();
        }
    };
    let mut found = Vec::new();
    for (bus, name) in listed {
        let number = bus.to_string();
        let level = ddcutil(
            program,
            &["--bus", &number, "getvcp", BRIGHTNESS, "--brief"],
            VCP_TIMEOUT,
        )
        .await;
        let Some((current, max)) = level.ok().as_deref().and_then(parse_level) else {
            continue;
        };
        let percent = u8::try_from((current.min(max) * 100 + max / 2) / max).unwrap_or(100);
        found.push(Found {
            monitor: Monitor { bus, name, percent },
            max,
        });
    }
    found
}

fn publish(found: &[Found], sink: &Sink) {
    let monitors = found.iter().map(|f| f.monitor.clone()).collect();
    sink.update(Update::Monitors(monitors));
}

pub(crate) async fn run(program: PathBuf, mut commands: mpsc::Receiver<Command>, sink: Sink) {
    let mut found: Vec<Found> = Vec::new();
    while let Some(command) = commands.recv().await {
        for command in drain_latest(command, &mut commands) {
            match command {
                Command::DetectMonitors => found = detect(&program).await,
                Command::SetMonitorBrightness(bus, percent) => {
                    let Some(held) = found.iter_mut().find(|f| f.monitor.bus == bus) else {
                        continue;
                    };
                    let percent = percent.min(100);
                    let raw = (u32::from(percent) * held.max + 50) / 100;
                    let (bus, raw) = (bus.to_string(), raw.to_string());
                    let args = ["--bus", &bus, "setvcp", BRIGHTNESS, &raw];
                    match ddcutil(&program, &args, VCP_TIMEOUT).await {
                        Ok(_) => held.monitor.percent = percent,
                        Err(err) => {
                            warn!(%err, "cannot set the monitor's brightness");
                            sink.event(Event::Failed(Failure::Brightness));
                        }
                    }
                }
                _ => {}
            }
        }
        publish(&found, &sink);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_usable_displays_and_their_level() {
        let text = "Invalid display\n   I2C bus:          /dev/i2c-2\n   Monitor:          SDC::\n\n\
                    Display 1\n   I2C bus:          /dev/i2c-5\n   DRM connector:    card1-DP-1\n   \
                    Monitor:          DEL:DELL U2720Q:AB12\n";
        assert_eq!(parse_detect(text), [(5, "DELL U2720Q".to_owned())]);
        assert_eq!(parse_level("VCP 10 C 50 100\n"), Some((50, 100)));
        assert_eq!(parse_level("VCP 10 ERR\n"), None);
    }
}
