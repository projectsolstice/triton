//! Desktop application lifecycle helpers (Phase 5 · #117):
//! - [`SingleInstance`] / [`SingleInstanceGuard`]: Unix-socket single-instance
//!   coordination that forwards CLI arguments and `XDG_ACTIVATION_TOKEN` from
//!   secondary launches to the already-running primary process with 0% idle CPU.
//! - [`WindowStateStore`] / [`WindowGeometry`]: persistent per-window logical
//!   size & maximized state (`$XDG_STATE_HOME/<app_id>/windows.json`) that
//!   restores cleanly on floating compositors and respects tiling compositors
//!   by skipping tiled/fullscreen geometry writes.

use std::collections::BTreeMap;
use std::fs;
use std::io::{BufRead as _, BufReader, ErrorKind, Write as _};
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use super::app::EventSender;

/// Sanitize an `app_id` (e.g. `"org.projectsolstice.Crucible"`) into a safe
/// filename component for sockets and state directories.
fn sanitize_app_id(app_id: &str) -> String {
    let cleaned: String = app_id
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_') {
                c
            } else {
                '_'
            }
        })
        .collect();
    if cleaned.is_empty() {
        "triton-app".to_string()
    } else {
        cleaned
    }
}

/// Payload sent by a secondary launch to the running primary instance.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ActivationPayload {
    /// Command-line arguments (typically `std::env::args().skip(1)`).
    pub args: Vec<String>,
    /// Optional `XDG_ACTIVATION_TOKEN` from the launching environment so the
    /// primary instance can focus/raise its window via `AppCommand::ActivateSurface`.
    pub activation_token: Option<String>,
}

impl ActivationPayload {
    /// Capture current process arguments (excluding argv[0]) and `XDG_ACTIVATION_TOKEN`.
    pub fn from_env() -> Self {
        let args = std::env::args().skip(1).collect();
        let activation_token = std::env::var("XDG_ACTIVATION_TOKEN")
            .ok()
            .filter(|t| !t.trim().is_empty());
        Self {
            args,
            activation_token,
        }
    }

    fn to_json_line(&self) -> String {
        let value = serde_json::json!({
            "args": self.args,
            "activation_token": self.activation_token,
        });
        let mut line = value.to_string();
        line.push('\n');
        line
    }

    fn from_json_line(line: &str) -> Option<Self> {
        let value: serde_json::Value = serde_json::from_str(line.trim()).ok()?;
        let args = value
            .get("args")
            .and_then(|v| v.as_array())
            .map(|arr| {
                arr.iter()
                    .filter_map(|item| item.as_str().map(str::to_owned))
                    .collect()
            })
            .unwrap_or_default();
        let activation_token = value
            .get("activation_token")
            .and_then(|v| v.as_str())
            .filter(|s| !s.is_empty())
            .map(str::to_owned);
        Some(Self {
            args,
            activation_token,
        })
    }
}

/// Outcome of attempting to acquire a [`SingleInstance`] lock.
#[derive(Debug)]
pub enum SingleInstanceOutcome {
    /// This process is the primary instance. Keep the guard alive for the
    /// lifetime of the app; call [`SingleInstanceGuard::spawn_listener`] to
    /// receive activation payloads from future launches.
    Primary(SingleInstanceGuard),
    /// Another instance is already running and received our activation payload.
    /// The caller should exit cleanly.
    ForwardedToExisting,
}

/// Holds the single-instance Unix socket and its exclusive lock file until dropped.
#[derive(Debug)]
pub struct SingleInstanceGuard {
    socket_path: PathBuf,
    _lock_file: fs::File,
    listener: Option<UnixListener>,
    stop: Arc<AtomicBool>,
}

impl SingleInstanceGuard {
    /// Path to the bound single-instance Unix socket.
    pub fn socket_path(&self) -> &Path {
        &self.socket_path
    }

    /// Spawn a background acceptor thread that blocks in `accept()` (0% idle CPU)
    /// and forwards each secondary launch's [`ActivationPayload`] into `sender`.
    pub fn spawn_listener(&mut self, sender: EventSender<ActivationPayload>) {
        let Some(listener) = self.listener.take() else {
            return;
        };
        let stop = Arc::clone(&self.stop);
        let _ = std::thread::Builder::new()
            .name("triton-single-instance".into())
            .spawn(move || {
                for incoming in listener.incoming() {
                    if stop.load(Ordering::Acquire) {
                        break;
                    }
                    let Ok(stream) = incoming else {
                        if stop.load(Ordering::Acquire) {
                            break;
                        }
                        continue;
                    };
                    let _ = stream.set_read_timeout(Some(Duration::from_millis(500)));
                    let mut reader = BufReader::new(stream);
                    let mut line = String::new();
                    if reader.read_line(&mut line).is_ok()
                        && let Some(payload) = ActivationPayload::from_json_line(&line)
                    {
                        let _ = sender.send(payload);
                    }
                }
            });
    }
}

impl Drop for SingleInstanceGuard {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Release);
        // Poke the blocking accept() loop if a listener thread was spawned.
        let _ = UnixStream::connect(&self.socket_path);
        let _ = fs::remove_file(&self.socket_path);
        // Do NOT remove the lock file: unlinking an flock'd file creates a
        // race where two processes lock different inodes.
    }
}

fn forward_payload(socket_path: &Path, payload: &ActivationPayload) -> std::io::Result<()> {
    let mut stream = UnixStream::connect(socket_path)?;
    stream.set_write_timeout(Some(Duration::from_millis(500)))?;
    let line = payload.to_json_line();
    stream.write_all(line.as_bytes())?;
    stream.flush()
}

/// Single-instance coordinator backed by a per-user Unix domain socket.
pub struct SingleInstance;

impl SingleInstance {
    /// Default socket path for `app_id` under `$XDG_RUNTIME_DIR` (falling back
    /// to `/tmp`).
    pub fn default_socket_path(app_id: &str) -> PathBuf {
        let safe = sanitize_app_id(app_id);
        let dir = std::env::var_os("XDG_RUNTIME_DIR")
            .filter(|v| !v.is_empty())
            .map(PathBuf::from)
            .unwrap_or_else(std::env::temp_dir);
        dir.join(format!("triton-app-{safe}.sock"))
    }

    /// Acquire the single-instance socket for `app_id`, forwarding
    /// [`ActivationPayload::from_env()`] if another instance is already running.
    pub fn acquire(app_id: &str) -> std::io::Result<SingleInstanceOutcome> {
        Self::acquire_at(
            Self::default_socket_path(app_id),
            ActivationPayload::from_env(),
        )
    }

    /// Acquire at an explicit socket path with a custom [`ActivationPayload`]
    /// (useful for tests and custom CLI argument forwarding).
    ///
    /// Uses an exclusive OS file lock on `<socket_path>.lock` to prevent two
    /// concurrent launches from racing to unlink/bind the same socket.
    pub fn acquire_at(
        socket_path: PathBuf,
        payload: ActivationPayload,
    ) -> std::io::Result<SingleInstanceOutcome> {
        if let Some(parent) = socket_path.parent() {
            fs::create_dir_all(parent)?;
        }
        let lock_path = socket_path.with_extension("sock.lock");
        let lock_file = fs::OpenOptions::new()
            .create(true)
            .read(true)
            .write(true)
            .truncate(false)
            .open(&lock_path)?;

        match lock_file.try_lock() {
            Ok(()) => {
                // We hold the exclusive lock: any existing socket file is stale.
                if socket_path.exists() {
                    let _ = fs::remove_file(&socket_path);
                }
                let listener = UnixListener::bind(&socket_path)?;
                Ok(SingleInstanceOutcome::Primary(SingleInstanceGuard {
                    socket_path,
                    _lock_file: lock_file,
                    listener: Some(listener),
                    stop: Arc::new(AtomicBool::new(false)),
                }))
            }
            Err(fs::TryLockError::WouldBlock) => {
                // Another instance holds the lock; wait briefly if it is still
                // between locking and binding, then forward the payload.
                let mut last_err = None;
                for _ in 0..5 {
                    match forward_payload(&socket_path, &payload) {
                        Ok(()) => return Ok(SingleInstanceOutcome::ForwardedToExisting),
                        Err(e)
                            if matches!(
                                e.kind(),
                                ErrorKind::NotFound | ErrorKind::ConnectionRefused
                            ) =>
                        {
                            last_err = Some(e);
                            std::thread::yield_now();
                        }
                        Err(e) => return Err(e),
                    }
                }
                Err(last_err.unwrap_or_else(|| {
                    std::io::Error::new(
                        ErrorKind::ConnectionRefused,
                        "existing primary instance did not bind single-instance socket",
                    )
                }))
            }
            Err(fs::TryLockError::Error(err)) => Err(err),
        }
    }
}

// ── Window state persistence ─────────────────────────────────────────────────

/// Persisted logical geometry and state for one desktop window.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct WindowGeometry {
    pub width: u32,
    pub height: u32,
    pub maximized: bool,
}

impl WindowGeometry {
    /// Clamp dimensions to at least `min_size` (and at least `1×1`).
    #[must_use]
    pub fn clamped(self, min_size: Option<(u32, u32)>) -> Self {
        let (min_w, min_h) = min_size.unwrap_or((1, 1));
        Self {
            width: self.width.max(min_w.max(1)),
            height: self.height.max(min_h.max(1)),
            maximized: self.maximized,
        }
    }
}

/// Per-application window state store (`$XDG_STATE_HOME/<app_id>/windows.json`).
///
/// Designed for both floating and tiling Wayland compositors:
/// - Floating sizes are recorded and restored across restarts.
/// - Tiled and fullscreen sizes are ignored on [`Self::record`] so tiling
///   compositors (like Niri) never overwrite the user's preferred floating size.
#[derive(Debug, Clone)]
pub struct WindowStateStore {
    path: Option<PathBuf>,
    entries: BTreeMap<String, WindowGeometry>,
    dirty: bool,
}

impl WindowStateStore {
    /// Default state file path for `app_id`: `$XDG_STATE_HOME/<app_id>/windows.json`.
    pub fn default_path(app_id: &str) -> Option<PathBuf> {
        let base = std::env::var_os("XDG_STATE_HOME")
            .filter(|v| !v.is_empty())
            .map(PathBuf::from)
            .or_else(|| {
                std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".local").join("state"))
            })?;
        Some(base.join(sanitize_app_id(app_id)).join("windows.json"))
    }

    /// Open (and load if present) the default window state store for `app_id`.
    pub fn for_app(app_id: &str) -> Self {
        match Self::default_path(app_id) {
            Some(path) => Self::from_path(path),
            None => Self {
                path: None,
                entries: BTreeMap::new(),
                dirty: false,
            },
        }
    }

    /// Open (and load if present) a window state store at an explicit path.
    pub fn from_path(path: PathBuf) -> Self {
        let mut store = Self {
            path: Some(path),
            entries: BTreeMap::new(),
            dirty: false,
        };
        store.reload();
        store
    }

    fn reload(&mut self) {
        let Some(path) = &self.path else {
            return;
        };
        let Ok(raw) = fs::read_to_string(path) else {
            return;
        };
        let Ok(serde_json::Value::Object(map)) = serde_json::from_str(&raw) else {
            return;
        };
        self.entries.clear();
        for (k, v) in map {
            let Some(w) = v.get("width").and_then(|n| n.as_u64()) else {
                continue;
            };
            let Some(h) = v.get("height").and_then(|n| n.as_u64()) else {
                continue;
            };
            let (Ok(width), Ok(height)) = (u32::try_from(w), u32::try_from(h)) else {
                continue;
            };
            if width == 0 || height == 0 {
                continue;
            }
            let maximized = v
                .get("maximized")
                .and_then(|b| b.as_bool())
                .unwrap_or(false);
            self.entries.insert(
                k,
                WindowGeometry {
                    width,
                    height,
                    maximized,
                },
            );
        }
    }

    /// Look up the last saved geometry for `window_key`, clamped to `min_size`.
    pub fn get(&self, window_key: &str, min_size: Option<(u32, u32)>) -> Option<WindowGeometry> {
        self.entries
            .get(window_key)
            .copied()
            .map(|g| g.clamped(min_size))
    }

    /// Look up the last saved logical `(width, height)` or return `fallback`.
    pub fn initial_size(
        &self,
        window_key: &str,
        fallback: (u32, u32),
        min_size: Option<(u32, u32)>,
    ) -> (u32, u32) {
        self.get(window_key, min_size)
            .map_or(fallback, |g| (g.width, g.height))
    }

    /// Record a window's current state. Skips updating dimensions when `tiled`
    /// or `fullscreen` is true so tiling compositors do not clobber floating
    /// dimensions.
    pub fn record(
        &mut self,
        window_key: impl Into<String>,
        logical_size: (u32, u32),
        tiled: bool,
        fullscreen: bool,
        maximized: bool,
    ) {
        if tiled || fullscreen || logical_size.0 == 0 || logical_size.1 == 0 {
            return;
        }
        let key = window_key.into();
        let next = if maximized {
            // Preserve the last floating size when maximized if we already have one.
            let prev = self.entries.get(&key).copied();
            WindowGeometry {
                width: prev.map_or(logical_size.0, |p| p.width),
                height: prev.map_or(logical_size.1, |p| p.height),
                maximized: true,
            }
        } else {
            WindowGeometry {
                width: logical_size.0,
                height: logical_size.1,
                maximized: false,
            }
        };
        if self.entries.get(&key) != Some(&next) {
            self.entries.insert(key, next);
            self.dirty = true;
        }
    }

    /// Atomically persist any changes to disk. No-op when clean or unbacked.
    pub fn save(&mut self) -> std::io::Result<()> {
        if !self.dirty {
            return Ok(());
        }
        let Some(path) = &self.path else {
            return Ok(());
        };
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)?;
        }
        let mut obj = serde_json::Map::new();
        for (k, g) in &self.entries {
            obj.insert(
                k.clone(),
                serde_json::json!({
                    "width": g.width,
                    "height": g.height,
                    "maximized": g.maximized,
                }),
            );
        }
        let body = serde_json::to_string_pretty(&serde_json::Value::Object(obj))
            .map_err(std::io::Error::other)?;
        let tmp = path.with_extension("json.tmp");
        fs::write(&tmp, body)?;
        fs::rename(&tmp, path)?;
        self.dirty = false;
        Ok(())
    }
}

/// A nonzero configure dimension is authoritative. For axes left to the
/// client, fit the remembered size to the compositor's current work area.
pub(super) fn fit_window(
    size: (u32, u32),
    bounds: Option<(u32, u32)>,
    min: Option<(u32, u32)>,
) -> (u32, u32) {
    let (bw, bh) = bounds.unwrap_or_default();
    let (mw, mh) = min.unwrap_or((1, 1));
    let fit = |value: u32, limit: u32, floor: u32| {
        let value = if limit == 0 { value } else { value.min(limit) };
        value.max(floor).max(1)
    };
    (fit(size.0, bw, mw), fit(size.1, bh, mh))
}

/// Track the normal size independently of compositor-managed geometry.
/// No file writes during interactive resize. Merge on close so sibling windows
/// in the same app can close in either order.
pub(super) struct SavedWindow {
    path: PathBuf,
    key: &'static str,
    pub geometry: WindowGeometry,
    changed: bool,
    client_sized: bool,
}

impl SavedWindow {
    pub fn open(
        app_id: &str,
        key: &'static str,
        fallback: (u32, u32),
        min: Option<(u32, u32)>,
    ) -> Option<Self> {
        if matches!(app_id, "" | "." | "..") {
            return None;
        }
        let path = WindowStateStore::default_path(app_id)?;
        Some(Self::load(path, key, fallback, min))
    }

    fn load(
        path: PathBuf,
        key: &'static str,
        fallback: (u32, u32),
        min: Option<(u32, u32)>,
    ) -> Self {
        let geometry = WindowStateStore::from_path(path.clone())
            .get(key, min)
            .filter(|g| g.width <= 16384 && g.height <= 16384)
            .unwrap_or_else(|| {
                WindowGeometry {
                    width: fallback.0,
                    height: fallback.1,
                    maximized: false,
                }
                .clamped(min)
            });
        Self {
            path,
            key,
            geometry,
            changed: false,
            client_sized: false,
        }
    }

    /// A compositor may assign the entire initial size without advertising
    /// tiled edges. Wait for a client-sized configure or an interactive resize
    /// before accepting that session's normal dimensions as a user preference.
    pub fn allow_client_size(&mut self) {
        self.client_sized = true;
    }

    pub fn configure(&mut self, size: (u32, u32), tiled: bool, fullscreen: bool, maximized: bool) {
        if tiled || fullscreen {
            return;
        }
        let before = self.geometry;
        if !maximized && self.client_sized {
            (self.geometry.width, self.geometry.height) = size;
        }
        self.geometry.maximized = maximized;
        self.changed |= self.geometry != before;
    }

    pub fn save(&self) -> std::io::Result<()> {
        if self.changed {
            let mut store = WindowStateStore::from_path(self.path.clone());
            store.entries.insert(self.key.to_owned(), self.geometry);
            store.dirty = true;
            store.save()?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::event_channel;

    #[test]
    fn single_instance_forwards_secondary_launch_payload() {
        let dir = std::env::temp_dir().join(format!("triton-si-test-{}", std::process::id()));
        let _ = fs::create_dir_all(&dir);
        let sock = dir.join("test.sock");
        let _ = fs::remove_file(&sock);

        let primary = SingleInstance::acquire_at(
            sock.clone(),
            ActivationPayload {
                args: vec!["--first".into()],
                activation_token: None,
            },
        )
        .expect("acquire primary");

        let mut guard = match primary {
            SingleInstanceOutcome::Primary(g) => g,
            SingleInstanceOutcome::ForwardedToExisting => panic!("expected Primary"),
        };

        let (tx, rx) = event_channel();
        guard.spawn_listener(tx);

        let secondary = SingleInstance::acquire_at(
            sock.clone(),
            ActivationPayload {
                args: vec!["vm://arch".into()],
                activation_token: Some("tok-123".into()),
            },
        )
        .expect("acquire secondary");
        assert!(matches!(
            secondary,
            SingleInstanceOutcome::ForwardedToExisting
        ));

        let mut event_loop: smithay_client_toolkit::reexports::calloop::EventLoop<
            '_,
            Option<ActivationPayload>,
        > = smithay_client_toolkit::reexports::calloop::EventLoop::try_new().expect("event loop");
        event_loop
            .handle()
            .insert_source(rx.rx, |ev, (), out: &mut Option<ActivationPayload>| {
                if let smithay_client_toolkit::reexports::calloop::channel::Event::Msg(payload) = ev
                {
                    *out = Some(payload);
                }
            })
            .expect("insert channel");

        let mut received: Option<ActivationPayload> = None;
        for _ in 0..5 {
            if received.is_some() {
                break;
            }
            let _ = event_loop.dispatch(Some(Duration::from_millis(200)), &mut received);
        }
        assert_eq!(
            received,
            Some(ActivationPayload {
                args: vec!["vm://arch".into()],
                activation_token: Some("tok-123".into()),
            })
        );

        drop(guard);
        assert!(!sock.exists());
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn fit_restored_geometry_to_new_work_area() {
        assert_eq!(fit_window((1280, 1600), Some((0, 900)), None), (1280, 900));
        assert_eq!(
            fit_window((990, 810), Some((650, 700)), Some((760, 520))),
            (760, 700)
        );
    }

    #[test]
    fn saving_sibling_windows_preserves_floating_size_and_maximize() {
        let dir = std::env::temp_dir().join(format!("triton-geometry-{}", std::process::id()));
        let path = dir.join("windows.json");
        let mut main = SavedWindow::load(path.clone(), "main", (900, 600), None);
        let mut tools = SavedWindow::load(path.clone(), "tools", (600, 500), None);
        main.configure((1800, 1100), false, false, false);
        assert_eq!(main.geometry.width, 900);
        main.allow_client_size();
        tools.allow_client_size();
        main.configure((1200, 800), false, false, false);
        main.configure((1920, 1080), false, false, true);
        main.configure((2560, 1440), false, true, false);
        tools.configure((720, 640), false, false, false);
        tools.configure((960, 1080), true, false, false);
        assert!(!path.exists());
        main.save().unwrap();
        tools.save().unwrap();
        let main = SavedWindow::load(path.clone(), "main", (900, 600), None);
        assert_eq!(
            main.geometry,
            WindowGeometry {
                width: 1200,
                height: 800,
                maximized: true
            }
        );
        let tools = SavedWindow::load(path, "tools", (600, 500), Some((800, 400)));
        assert_eq!(
            tools.geometry,
            WindowGeometry {
                width: 800,
                height: 640,
                maximized: false
            }
        );
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn window_state_store_persists_floating_and_ignores_tiled() {
        let dir = std::env::temp_dir().join(format!("triton-ws-test-{}", std::process::id()));
        let path = dir.join("windows.json");
        let _ = fs::remove_file(&path);

        let mut store = WindowStateStore::from_path(path.clone());
        store.record("main", (1280, 820), false, false, false);
        // Tiled / fullscreen sizes must not overwrite floating geometry.
        store.record("main", (960, 1080), true, false, false);
        store.record("main", (1920, 1080), false, true, false);
        // Maximized preserves floating dimensions while setting maximized = true.
        store.record("main", (1920, 1040), false, false, true);
        store.save().expect("save");

        let reloaded = WindowStateStore::from_path(path.clone());
        let geom = reloaded.get("main", Some((640, 480))).expect("reloaded");
        assert_eq!(
            geom,
            WindowGeometry {
                width: 1280,
                height: 820,
                maximized: true,
            }
        );
        assert_eq!(
            reloaded.initial_size("main", (800, 600), Some((1400, 480))),
            (1400, 820)
        );
        assert_eq!(
            reloaded.initial_size("missing", (800, 600), None),
            (800, 600)
        );

        let _ = fs::remove_dir_all(&dir);
    }
}
