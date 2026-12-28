#![forbid(unsafe_code)]

//! XDG Desktop Portal file chooser (`org.freedesktop.portal.FileChooser`) over D-Bus.
//!
//! Spawns a one-shot current-thread tokio runtime on demand when a dialog is
//! opened, keeping idle CPU and background thread count at zero when no dialog
//! is active.

use std::collections::HashMap;
use std::fs::File;
use std::os::unix::ffi::OsStrExt as _;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

use futures_util::StreamExt as _;
use thiserror::Error;
use zbus::{Fd, OwnedObjectPath, OwnedVariant, Variant};

use crate::platform::{EventSender, parse_uri_list};

const PORTAL_BUS: &str = "org.freedesktop.portal.Desktop";
const PORTAL_PATH: &str = "/org/freedesktop/portal/desktop";
const FILE_CHOOSER_IFACE: &str = "org.freedesktop.portal.FileChooser";
const OPEN_URI_IFACE: &str = "org.freedesktop.portal.OpenURI";
const REQUEST_IFACE: &str = "org.freedesktop.portal.Request";

/// Glob-based file filter entry for [`FileDialogRequest`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FileFilter {
    /// Human-readable label shown in the portal dialog (e.g. `"Disk images"`).
    pub name: String,
    /// Glob patterns such as `["*.iso", "*.img", "*.qcow2"]`.
    pub patterns: Vec<String>,
}

impl FileFilter {
    /// Create a new glob filter with a display name and pattern list.
    pub fn new(
        name: impl Into<String>,
        patterns: impl IntoIterator<Item = impl Into<String>>,
    ) -> Self {
        Self {
            name: name.into(),
            patterns: patterns.into_iter().map(Into::into).collect(),
        }
    }
}

/// Parameters for an `org.freedesktop.portal.FileChooser.OpenFile` dialog.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct FileDialogRequest {
    /// Dialog window title.
    pub title: String,
    /// Pick directories instead of files (`directory: true`).
    pub directory: bool,
    /// Allow selecting more than one file or directory (`multiple: true`).
    pub multiple: bool,
    /// Optional accept button label override (e.g. `"Mount"` or `"Boot"`).
    pub accept_label: Option<String>,
    /// Optional list of file filters (ignored by portals when `directory == true`).
    pub filters: Vec<FileFilter>,
    /// Optional XDG portal `parent_window` identifier (e.g. `"wayland:<handle>"`
    /// exported via `xdg-foreign-v2`).
    pub parent_window: Option<String>,
}

impl FileDialogRequest {
    /// Create a file-picker request with `title`.
    pub fn open_file(title: impl Into<String>) -> Self {
        Self {
            title: title.into(),
            ..Self::default()
        }
    }

    /// Create a folder-picker request with `title`.
    pub fn pick_folder(title: impl Into<String>) -> Self {
        Self {
            title: title.into(),
            directory: true,
            ..Self::default()
        }
    }

    /// Allow multiple selection.
    #[must_use]
    pub fn multiple(mut self, yes: bool) -> Self {
        self.multiple = yes;
        self
    }

    /// Set a custom accept button label.
    #[must_use]
    pub fn accept_label(mut self, label: impl Into<String>) -> Self {
        self.accept_label = Some(label.into());
        self
    }

    /// Append a file filter.
    #[must_use]
    pub fn filter(mut self, filter: FileFilter) -> Self {
        self.filters.push(filter);
        self
    }

    /// Set the portal `parent_window` handle (e.g. `"wayland:<handle>"`).
    #[must_use]
    pub fn parent_window(mut self, handle: impl Into<String>) -> Self {
        self.parent_window = Some(handle.into());
        self
    }
}

/// Parameters for an `org.freedesktop.portal.FileChooser.SaveFile` dialog.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct SaveFileRequest {
    /// Dialog window title.
    pub title: String,
    /// Suggested default filename (e.g. `"report.txt"`).
    pub current_name: Option<String>,
    /// Suggested initial directory.
    pub current_folder: Option<PathBuf>,
    /// Optional accept button label override (e.g. `"Export"`).
    pub accept_label: Option<String>,
    /// Optional list of file filters.
    pub filters: Vec<FileFilter>,
    /// Optional XDG portal `parent_window` identifier (e.g. `"wayland:<handle>"`
    /// exported via `xdg-foreign-v2`).
    pub parent_window: Option<String>,
}

impl SaveFileRequest {
    /// Create a save-file request with `title`.
    pub fn new(title: impl Into<String>) -> Self {
        Self {
            title: title.into(),
            ..Self::default()
        }
    }

    /// Set the suggested filename.
    #[must_use]
    pub fn current_name(mut self, name: impl Into<String>) -> Self {
        self.current_name = Some(name.into());
        self
    }

    /// Set the suggested starting directory.
    #[must_use]
    pub fn current_folder(mut self, folder: impl Into<PathBuf>) -> Self {
        self.current_folder = Some(folder.into());
        self
    }

    /// Set a custom accept button label.
    #[must_use]
    pub fn accept_label(mut self, label: impl Into<String>) -> Self {
        self.accept_label = Some(label.into());
        self
    }

    /// Append a file filter.
    #[must_use]
    pub fn filter(mut self, filter: FileFilter) -> Self {
        self.filters.push(filter);
        self
    }

    /// Set the portal `parent_window` handle (e.g. `"wayland:<handle>"`).
    #[must_use]
    pub fn parent_window(mut self, handle: impl Into<String>) -> Self {
        self.parent_window = Some(handle.into());
        self
    }
}

/// Outcome error from [`open_file_dialog`].
#[derive(Debug, Error, Clone, PartialEq, Eq)]
pub enum PortalError {
    /// User cancelled the file chooser dialog.
    #[error("file dialog cancelled")]
    Cancelled,
    /// Dialog was closed without completing.
    #[error("file dialog closed")]
    Closed,
    /// D-Bus connection or portal call failed.
    #[error("portal D-Bus error: {0}")]
    Dbus(String),
    /// Could not create the one-shot async runtime or spawn the helper thread.
    #[error("portal runtime error: {0}")]
    Runtime(String),
}

/// Open a native XDG Desktop Portal file/folder chooser synchronously.
///
/// Blocks the calling thread until the user picks a file or cancels. For GUI
/// apps, prefer [`spawn_file_dialog`] so the Wayland event loop never blocks.
pub fn open_file_dialog(request: FileDialogRequest) -> Result<Vec<PathBuf>, PortalError> {
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_io()
        .enable_time()
        .build()
        .map_err(|e| PortalError::Runtime(e.to_string()))?;
    rt.block_on(open_file_dialog_async(request))
}

/// Run [`open_file_dialog`] on a one-shot background thread and deliver the
/// mapped result into a running `calloop` event loop via [`EventSender`].
pub fn spawn_file_dialog<E, F>(request: FileDialogRequest, sender: EventSender<E>, map: F)
where
    E: Send + 'static,
    F: FnOnce(Result<Vec<PathBuf>, PortalError>) -> E + Send + 'static,
{
    let err_sender = sender.clone();
    let shared_map = Arc::new(Mutex::new(Some(map)));
    let thread_map = Arc::clone(&shared_map);
    let spawned = std::thread::Builder::new()
        .name("triton-file-chooser".into())
        .spawn(move || {
            let res = open_file_dialog(request);
            if let Ok(mut guard) = thread_map.lock()
                && let Some(f) = guard.take()
            {
                let _ = sender.send(f(res));
            }
        });
    if let Err(err) = spawned {
        tracing::warn!(%err, "failed to spawn file chooser thread");
        if let Ok(mut guard) = shared_map.lock()
            && let Some(f) = guard.take()
        {
            let _ = err_sender.send(f(Err(PortalError::Runtime(err.to_string()))));
        }
    }
}

/// Open a native XDG Desktop Portal save-file chooser synchronously.
pub fn save_file_dialog(request: SaveFileRequest) -> Result<PathBuf, PortalError> {
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_io()
        .enable_time()
        .build()
        .map_err(|e| PortalError::Runtime(e.to_string()))?;
    rt.block_on(save_file_dialog_async(request))
}

/// Run [`save_file_dialog`] on a one-shot background thread and deliver the
/// mapped result via [`EventSender`].
pub fn spawn_save_file_dialog<E, F>(request: SaveFileRequest, sender: EventSender<E>, map: F)
where
    E: Send + 'static,
    F: FnOnce(Result<PathBuf, PortalError>) -> E + Send + 'static,
{
    spawn_portal_task("triton-save-file", sender, map, move || {
        save_file_dialog(request)
    });
}

/// Open a URI (e.g. `https://...` or `mailto:...`) via `org.freedesktop.portal.OpenURI`.
pub fn open_uri(uri: impl AsRef<str>) -> Result<(), PortalError> {
    open_uri_with_options(uri, None, None)
}

/// Open a URI via `org.freedesktop.portal.OpenURI`, optionally supplying an
/// `xdg-foreign-v2` `parent_window` handle and an `xdg-activation-v1` token.
pub fn open_uri_with_options(
    uri: impl AsRef<str>,
    parent_window: Option<String>,
    activation_token: Option<String>,
) -> Result<(), PortalError> {
    let uri = uri.as_ref().to_owned();
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_io()
        .enable_time()
        .build()
        .map_err(|e| PortalError::Runtime(e.to_string()))?;
    rt.block_on(open_uri_async(uri, parent_window, activation_token))
}

/// Run [`open_uri`] on a one-shot background thread and deliver the mapped
/// result via [`EventSender`].
pub fn spawn_open_uri<E, F>(uri: impl Into<String>, sender: EventSender<E>, map: F)
where
    E: Send + 'static,
    F: FnOnce(Result<(), PortalError>) -> E + Send + 'static,
{
    let uri = uri.into();
    spawn_portal_task("triton-open-uri", sender, map, move || open_uri(&uri));
}

/// Reveal a file or open a directory in the user's file manager via
/// `org.freedesktop.portal.OpenURI.OpenDirectory`.
pub fn open_directory(path: impl AsRef<Path>) -> Result<(), PortalError> {
    open_directory_with_options(path, None, None)
}

/// Open a directory via `org.freedesktop.portal.OpenURI.OpenDirectory`,
/// optionally supplying a `parent_window` handle and an `activation_token`.
pub fn open_directory_with_options(
    path: impl AsRef<Path>,
    parent_window: Option<String>,
    activation_token: Option<String>,
) -> Result<(), PortalError> {
    let path = path.as_ref().to_path_buf();
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_io()
        .enable_time()
        .build()
        .map_err(|e| PortalError::Runtime(e.to_string()))?;
    rt.block_on(open_directory_async(path, parent_window, activation_token))
}

/// Run [`open_directory`] on a one-shot background thread and deliver the
/// mapped result via [`EventSender`].
pub fn spawn_open_directory<E, F>(path: impl Into<PathBuf>, sender: EventSender<E>, map: F)
where
    E: Send + 'static,
    F: FnOnce(Result<(), PortalError>) -> E + Send + 'static,
{
    let path = path.into();
    spawn_portal_task("triton-open-dir", sender, map, move || {
        open_directory(&path)
    });
}

fn spawn_portal_task<T, E, F, W>(name: &str, sender: EventSender<E>, map: F, work: W)
where
    E: Send + 'static,
    F: FnOnce(Result<T, PortalError>) -> E + Send + 'static,
    W: FnOnce() -> Result<T, PortalError> + Send + 'static,
{
    let err_sender = sender.clone();
    let shared_map = Arc::new(Mutex::new(Some(map)));
    let thread_map = Arc::clone(&shared_map);
    let spawned = std::thread::Builder::new()
        .name(name.into())
        .spawn(move || {
            let res = work();
            if let Ok(mut guard) = thread_map.lock()
                && let Some(f) = guard.take()
            {
                let _ = sender.send(f(res));
            }
        });
    if let Err(err) = spawned {
        tracing::warn!(%err, thread = name, "failed to spawn portal thread");
        if let Ok(mut guard) = shared_map.lock()
            && let Some(f) = guard.take()
        {
            let _ = err_sender.send(f(Err(PortalError::Runtime(err.to_string()))));
        }
    }
}

fn build_save_portal_options<'a>(
    request: &'a SaveFileRequest,
    token: &'a str,
) -> HashMap<&'a str, Variant<'a>> {
    let mut opts: HashMap<&'a str, Variant<'a>> = HashMap::new();
    opts.insert("handle_token", Variant::from(token));
    if let Some(name) = &request.current_name {
        opts.insert("current_name", Variant::from(name.as_str()));
    }
    if let Some(folder) = &request.current_folder {
        // XDG portal spec requires a NUL-terminated byte array (`ay`) for `current_folder`.
        let mut bytes = folder.as_os_str().as_bytes().to_vec();
        if bytes.last() != Some(&0) {
            bytes.push(0);
        }
        opts.insert("current_folder", Variant::from(bytes));
    }
    if let Some(label) = &request.accept_label {
        opts.insert("accept_label", Variant::from(label.as_str()));
    }
    if !request.filters.is_empty() {
        let filters: Vec<(String, Vec<(u32, String)>)> = request
            .filters
            .iter()
            .map(|f| {
                let rules = f.patterns.iter().map(|p| (0u32, p.clone())).collect();
                (f.name.clone(), rules)
            })
            .collect();
        opts.insert("filters", Variant::from(filters));
    }
    opts
}

async fn save_file_dialog_async(request: SaveFileRequest) -> Result<PathBuf, PortalError> {
    let conn = zbus::Connection::session()
        .await
        .map_err(|e| PortalError::Dbus(e.to_string()))?;
    let unique_name = conn
        .unique_name()
        .ok_or_else(|| PortalError::Dbus("session bus connection has no unique name".into()))?
        .as_str()
        .to_owned();

    let token = next_handle_token();
    let expected_path = request_object_path(&unique_name, &token);

    let req_proxy = zbus::Proxy::new(&conn, PORTAL_BUS, expected_path.as_str(), REQUEST_IFACE)
        .await
        .map_err(|e| PortalError::Dbus(e.to_string()))?;
    let responses = req_proxy
        .receive_signal("Response")
        .await
        .map_err(|e| PortalError::Dbus(e.to_string()))?;

    let chooser_proxy = zbus::Proxy::new(&conn, PORTAL_BUS, PORTAL_PATH, FILE_CHOOSER_IFACE)
        .await
        .map_err(|e| PortalError::Dbus(e.to_string()))?;
    let options = build_save_portal_options(&request, &token);
    let parent = request.parent_window.as_deref().unwrap_or("");
    let actual_handle: OwnedObjectPath = chooser_proxy
        .call("SaveFile", &(parent, request.title.as_str(), options))
        .await
        .map_err(|e| PortalError::Dbus(e.to_string()))?;

    let mut active_responses = if actual_handle.as_str() == expected_path {
        responses
    } else {
        let actual_proxy =
            zbus::Proxy::new(&conn, PORTAL_BUS, actual_handle.as_str(), REQUEST_IFACE)
                .await
                .map_err(|e| PortalError::Dbus(e.to_string()))?;
        actual_proxy
            .receive_signal("Response")
            .await
            .map_err(|e| PortalError::Dbus(e.to_string()))?
    };

    let signal = active_responses.next().await.ok_or(PortalError::Closed)?;
    let (code, results): (u32, HashMap<String, OwnedVariant>) = signal
        .body()
        .deserialize()
        .map_err(|e| PortalError::Dbus(e.to_string()))?;

    let mut paths = decode_portal_response(code, &results)?;
    paths
        .drain(..)
        .next()
        .ok_or_else(|| PortalError::Dbus("save dialog returned no destination path".into()))
}

fn decode_portal_status(code: u32) -> Result<(), PortalError> {
    match code {
        0 => Ok(()),
        1 => Err(PortalError::Cancelled),
        other => Err(PortalError::Dbus(format!(
            "portal returned failure response code {other}"
        ))),
    }
}

async fn await_portal_status<F, Fut>(call: F) -> Result<(), PortalError>
where
    F: FnOnce(zbus::Connection, String) -> Fut,
    Fut: std::future::Future<Output = Result<OwnedObjectPath, PortalError>>,
{
    let conn = zbus::Connection::session()
        .await
        .map_err(|e| PortalError::Dbus(e.to_string()))?;
    let unique_name = conn
        .unique_name()
        .ok_or_else(|| PortalError::Dbus("session bus connection has no unique name".into()))?
        .as_str()
        .to_owned();

    let token = next_handle_token();
    let expected_path = request_object_path(&unique_name, &token);

    let req_proxy = zbus::Proxy::new(&conn, PORTAL_BUS, expected_path.as_str(), REQUEST_IFACE)
        .await
        .map_err(|e| PortalError::Dbus(e.to_string()))?;
    let responses = req_proxy
        .receive_signal("Response")
        .await
        .map_err(|e| PortalError::Dbus(e.to_string()))?;

    let actual_handle = call(conn.clone(), token).await?;

    let mut active_responses = if actual_handle.as_str() == expected_path {
        responses
    } else {
        let actual_proxy =
            zbus::Proxy::new(&conn, PORTAL_BUS, actual_handle.as_str(), REQUEST_IFACE)
                .await
                .map_err(|e| PortalError::Dbus(e.to_string()))?;
        actual_proxy
            .receive_signal("Response")
            .await
            .map_err(|e| PortalError::Dbus(e.to_string()))?
    };

    let signal = active_responses.next().await.ok_or(PortalError::Closed)?;
    let (code, _results): (u32, HashMap<String, OwnedVariant>) = signal
        .body()
        .deserialize()
        .map_err(|e| PortalError::Dbus(e.to_string()))?;

    decode_portal_status(code)
}

async fn open_uri_async(
    uri: String,
    parent_window: Option<String>,
    activation_token: Option<String>,
) -> Result<(), PortalError> {
    await_portal_status(move |conn, token| async move {
        let proxy = zbus::Proxy::new(&conn, PORTAL_BUS, PORTAL_PATH, OPEN_URI_IFACE)
            .await
            .map_err(|e| PortalError::Dbus(e.to_string()))?;
        let mut opts: HashMap<&str, Variant<'_>> = HashMap::new();
        opts.insert("handle_token", Variant::from(token.as_str()));
        if let Some(ref act) = activation_token
            && !act.is_empty()
        {
            opts.insert("activation_token", Variant::from(act.as_str()));
        }
        let parent = parent_window.as_deref().unwrap_or("");
        proxy
            .call("OpenURI", &(parent, uri.as_str(), opts))
            .await
            .map_err(|e| PortalError::Dbus(e.to_string()))
    })
    .await
}

async fn open_directory_async(
    path: PathBuf,
    parent_window: Option<String>,
    activation_token: Option<String>,
) -> Result<(), PortalError> {
    let file = File::open(&path).map_err(|e| PortalError::Runtime(e.to_string()))?;
    await_portal_status(move |conn, token| async move {
        let proxy = zbus::Proxy::new(&conn, PORTAL_BUS, PORTAL_PATH, OPEN_URI_IFACE)
            .await
            .map_err(|e| PortalError::Dbus(e.to_string()))?;
        let mut opts: HashMap<&str, Variant<'_>> = HashMap::new();
        opts.insert("handle_token", Variant::from(token.as_str()));
        if let Some(ref act) = activation_token
            && !act.is_empty()
        {
            opts.insert("activation_token", Variant::from(act.as_str()));
        }
        let parent = parent_window.as_deref().unwrap_or("");
        let fd = Fd::from(&file);
        proxy
            .call("OpenDirectory", &(parent, fd, opts))
            .await
            .map_err(|e| PortalError::Dbus(e.to_string()))
    })
    .await
}

fn next_handle_token() -> String {
    static SEQ: AtomicU64 = AtomicU64::new(1);
    let seq = SEQ.fetch_add(1, Ordering::Relaxed);
    format!("triton_fc_{}_{}", std::process::id(), seq)
}

fn request_object_path(unique_name: &str, token: &str) -> String {
    let sanitized = unique_name.trim_start_matches(':').replace('.', "_");
    format!("/org/freedesktop/portal/desktop/request/{sanitized}/{token}")
}

fn build_portal_options<'a>(
    request: &'a FileDialogRequest,
    token: &'a str,
) -> HashMap<&'a str, Variant<'a>> {
    let mut opts: HashMap<&'a str, Variant<'a>> = HashMap::new();
    opts.insert("handle_token", Variant::from(token));
    opts.insert("multiple", Variant::from(request.multiple));
    opts.insert("directory", Variant::from(request.directory));
    if let Some(label) = &request.accept_label {
        opts.insert("accept_label", Variant::from(label.as_str()));
    }
    if !request.filters.is_empty() && !request.directory {
        // Portal filter type `0` = glob pattern (e.g. "*.iso").
        let filters: Vec<(String, Vec<(u32, String)>)> = request
            .filters
            .iter()
            .map(|f| {
                let rules = f.patterns.iter().map(|p| (0u32, p.clone())).collect();
                (f.name.clone(), rules)
            })
            .collect();
        opts.insert("filters", Variant::from(filters));
    }
    opts
}

async fn open_file_dialog_async(request: FileDialogRequest) -> Result<Vec<PathBuf>, PortalError> {
    let conn = zbus::Connection::session()
        .await
        .map_err(|e| PortalError::Dbus(e.to_string()))?;
    let unique_name = conn
        .unique_name()
        .ok_or_else(|| PortalError::Dbus("session bus connection has no unique name".into()))?
        .as_str()
        .to_owned();

    let token = next_handle_token();
    let expected_path = request_object_path(&unique_name, &token);

    // Subscribe to `org.freedesktop.portal.Request::Response` before calling
    // `OpenFile` so a fast portal response can never race ahead of our listener.
    let req_proxy = zbus::Proxy::new(&conn, PORTAL_BUS, expected_path.as_str(), REQUEST_IFACE)
        .await
        .map_err(|e| PortalError::Dbus(e.to_string()))?;
    let responses = req_proxy
        .receive_signal("Response")
        .await
        .map_err(|e| PortalError::Dbus(e.to_string()))?;

    let chooser_proxy = zbus::Proxy::new(&conn, PORTAL_BUS, PORTAL_PATH, FILE_CHOOSER_IFACE)
        .await
        .map_err(|e| PortalError::Dbus(e.to_string()))?;
    let options = build_portal_options(&request, &token);
    let parent = request.parent_window.as_deref().unwrap_or("");
    let actual_handle: OwnedObjectPath = chooser_proxy
        .call("OpenFile", &(parent, request.title.as_str(), options))
        .await
        .map_err(|e| PortalError::Dbus(e.to_string()))?;

    // If a non-standard portal implementation ignored `handle_token` and
    // returned a different request object path, switch our listener to it.
    let mut active_responses = if actual_handle.as_str() == expected_path {
        responses
    } else {
        let actual_proxy =
            zbus::Proxy::new(&conn, PORTAL_BUS, actual_handle.as_str(), REQUEST_IFACE)
                .await
                .map_err(|e| PortalError::Dbus(e.to_string()))?;
        actual_proxy
            .receive_signal("Response")
            .await
            .map_err(|e| PortalError::Dbus(e.to_string()))?
    };

    let signal = active_responses.next().await.ok_or(PortalError::Closed)?;
    let (code, results): (u32, HashMap<String, OwnedVariant>) = signal
        .body()
        .deserialize()
        .map_err(|e| PortalError::Dbus(e.to_string()))?;

    decode_portal_response(code, &results)
}

fn decode_portal_response(
    code: u32,
    results: &HashMap<String, OwnedVariant>,
) -> Result<Vec<PathBuf>, PortalError> {
    match code {
        0 => {
            let uris_val = results
                .get("uris")
                .ok_or_else(|| PortalError::Dbus("portal response missing `uris`".into()))?;
            let uris: Vec<String> = <Vec<String>>::try_from(uris_val.clone()).map_err(|e| {
                PortalError::Dbus(format!("portal response `uris` has invalid type: {e}"))
            })?;
            let joined = uris.join("\n");
            Ok(parse_uri_list(&joined))
        }
        1 => Err(PortalError::Cancelled),
        _ => Err(PortalError::Closed),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn request_path_sanitizes_dbus_unique_name() {
        assert_eq!(
            request_object_path(":1.42", "triton_fc_100_1"),
            "/org/freedesktop/portal/desktop/request/1_42/triton_fc_100_1"
        );
    }

    #[test]
    fn builds_options_with_filters_for_files_and_skips_for_directories() {
        let file_req = FileDialogRequest::open_file("Select ISO")
            .accept_label("Boot")
            .filter(FileFilter::new("Disk images", ["*.iso", "*.img"]));
        let opts = build_portal_options(&file_req, "tok");
        assert!(opts.contains_key("filters"));
        assert!(opts.contains_key("accept_label"));

        let dir_req = FileDialogRequest::pick_folder("Share folder")
            .filter(FileFilter::new("Ignored", ["*.iso"]));
        let dir_opts = build_portal_options(&dir_req, "tok");
        assert!(!dir_opts.contains_key("filters"));
    }

    #[test]
    fn decodes_success_cancel_closed_and_malformed_responses() {
        let mut ok_map = HashMap::new();
        let uris: OwnedVariant = Variant::from(vec!["file:///tmp/mercury.iso".to_owned()])
            .try_to_owned()
            .unwrap();
        ok_map.insert("uris".to_owned(), uris);
        assert_eq!(
            decode_portal_response(0, &ok_map).unwrap(),
            vec![PathBuf::from("/tmp/mercury.iso")]
        );

        assert_eq!(
            decode_portal_response(1, &HashMap::new()),
            Err(PortalError::Cancelled)
        );
        assert_eq!(
            decode_portal_response(2, &HashMap::new()),
            Err(PortalError::Closed)
        );
        assert!(matches!(
            decode_portal_response(0, &HashMap::new()),
            Err(PortalError::Dbus(_))
        ));
    }

    #[test]
    fn builds_save_file_options_with_name_folder_and_filters() {
        let req = SaveFileRequest::new("Export Config")
            .current_name("triton.toml")
            .current_folder("/tmp/exports")
            .accept_label("Save")
            .filter(FileFilter::new("TOML", ["*.toml"]));
        let opts = build_save_portal_options(&req, "tok");
        assert!(opts.contains_key("handle_token"));
        assert!(opts.contains_key("current_name"));
        assert!(opts.contains_key("current_folder"));
        assert!(opts.contains_key("accept_label"));
        assert!(opts.contains_key("filters"));
    }

    #[test]
    fn decodes_open_uri_portal_status_codes() {
        assert_eq!(decode_portal_status(0), Ok(()));
        assert_eq!(decode_portal_status(1), Err(PortalError::Cancelled));
        assert!(matches!(decode_portal_status(2), Err(PortalError::Dbus(_))));
    }
}
