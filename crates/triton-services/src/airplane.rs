//! Airplane mode: every radio the kernel's rfkill switches know, blocked or
//! not. Talks directly to `/dev/rfkill` (8-byte `rfkill_event` structs) for
//! watching and toggling, and reads `/sys/class/rfkill` for the full state.

use std::fs::{File, OpenOptions};
use std::io::{self, Read, Write};
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};

use tokio::io::Interest;
use tokio::io::unix::AsyncFd;
use tokio::sync::mpsc;
use tracing::warn;

use crate::model::{Command, Event, Failure, Update};
use crate::runtime::Sink;

/// `linux/rfkill.h` `struct rfkill_event` size (u32 idx, u8 type, op, soft, hard).
const EVENT_LEN: usize = 8;
const RFKILL_TYPE_ALL: u8 = 0;
const RFKILL_OP_CHANGE_ALL: u8 = 3;
/// `O_NONBLOCK` on Linux (x86_64 and aarch64 both use `0x800` / `0o4000`).
const O_NONBLOCK: i32 = 0o4000;

/// `None` without a radio. On once each of them is blocked, by software or by a
/// switch on the machine.
fn read(root: &Path) -> Option<bool> {
    let blocked = |radio: &Path, file| {
        std::fs::read_to_string(radio.join(file)).is_ok_and(|value| value.trim() == "1")
    };
    let radios: Vec<PathBuf> = std::fs::read_dir(root)
        .ok()?
        .filter_map(|entry| entry.ok().map(|entry| entry.path()))
        .collect();
    (!radios.is_empty()).then(|| {
        radios
            .iter()
            .all(|radio| blocked(radio, "soft") || blocked(radio, "hard"))
    })
}

/// Non-blocking `/dev/rfkill` watcher.
struct Watch(AsyncFd<File>);

fn watch(device: &Path) -> io::Result<Watch> {
    let file = OpenOptions::new()
        .read(true)
        .custom_flags(O_NONBLOCK)
        .open(device)?;
    #[expect(
        deprecated,
        reason = "the replacement is unsafe; File does not swap its descriptor"
    )]
    let fd = AsyncFd::with_interest(file, Interest::READABLE)?;
    Ok(Watch(fd))
}

/// The next kernel rfkill event; `None` once the descriptor closes or errors.
async fn next_event(watch: &mut Option<Watch>) -> Option<()> {
    let Some(watch) = watch else {
        return std::future::pending().await;
    };
    let mut buf = [0_u8; EVENT_LEN * 8];
    loop {
        let mut guard = watch.0.readable().await.ok()?;
        match guard.try_io(|inner| inner.get_ref().read(&mut buf)) {
            Ok(Ok(0)) => return None,
            Ok(Ok(_)) => return Some(()),
            Ok(Err(_)) => return None,
            Err(_would_block) => continue,
        }
    }
}

fn change_all_event(on: bool) -> [u8; EVENT_LEN] {
    [
        0,
        0,
        0,
        0, // idx (ignored for CHANGE_ALL)
        RFKILL_TYPE_ALL,
        RFKILL_OP_CHANGE_ALL,
        u8::from(on),
        0, // hard (ignored)
    ]
}

async fn set(device: &Path, on: bool) -> io::Result<()> {
    let path = device.to_path_buf();
    let payload = change_all_event(on);
    tokio::task::spawn_blocking(move || {
        let mut file = OpenOptions::new().write(true).open(&path)?;
        file.write_all(&payload)
    })
    .await
    .map_err(io::Error::other)?
}

pub(crate) async fn run(
    device: PathBuf,
    root: PathBuf,
    mut commands: mpsc::Receiver<Command>,
    sink: Sink,
) {
    let mut watching = watch(&device)
        .inspect_err(|err| warn!(%err, "cannot watch the radios"))
        .ok();
    let mut shown = crate::runtime::Shown::new(sink.clone(), Update::Airplane);
    shown.show(read(&root));
    loop {
        tokio::select! {
            event = next_event(&mut watching) => {
                if event.is_none() {
                    warn!("rfkill watch ended; radio changes are no longer followed");
                    watching = None;
                }
            }
            command = commands.recv() => {
                let Some(command) = command else { return };
                if let Command::SetAirplane(on) = command
                    && let Err(err) = set(&device, on).await
                {
                    warn!(%err, "airplane mode was not changed");
                    sink.event(Event::Failed(Failure::Airplane));
                }
            }
        }
        shown.show(read(&root));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn airplane_mode_is_every_radio_blocked() {
        let root = std::env::temp_dir().join(format!("triton-rfkill-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        assert_eq!(read(&root), None, "no rfkill at all");
        std::fs::create_dir_all(&root).expect("root");
        assert_eq!(read(&root), None, "no radios");

        let radio = |name: &str, soft: &str, hard: &str| {
            let dir = root.join(name);
            std::fs::create_dir_all(&dir).expect("radio");
            std::fs::write(dir.join("soft"), soft).expect("soft");
            std::fs::write(dir.join("hard"), hard).expect("hard");
        };
        radio("rfkill0", "1\n", "0\n");
        radio("rfkill1", "0\n", "0\n");
        assert_eq!(read(&root), Some(false), "one is still on");
        radio("rfkill1", "0\n", "1\n");
        assert_eq!(read(&root), Some(true), "a hardware switch counts");
        std::fs::remove_dir_all(&root).expect("clean up");
    }

    #[tokio::test]
    async fn set_writes_rfkill_change_all_event() {
        let dir = tempfile::tempdir().expect("tempdir");
        let dev = dir.path().join("rfkill");
        std::fs::write(&dev, b"").expect("file");
        set(&dev, true).await.expect("block");
        assert_eq!(
            std::fs::read(&dev).expect("read"),
            [0, 0, 0, 0, RFKILL_TYPE_ALL, RFKILL_OP_CHANGE_ALL, 1, 0]
        );
        std::fs::write(&dev, b"").expect("truncate");
        set(&dev, false).await.expect("unblock");
        assert_eq!(
            std::fs::read(&dev).expect("read"),
            [0, 0, 0, 0, RFKILL_TYPE_ALL, RFKILL_OP_CHANGE_ALL, 0, 0]
        );
    }
}
