#![forbid(unsafe_code)]

//! XDG Desktop Portal file chooser (`org.freedesktop.portal.FileChooser`) over D-Bus.
//!
//! Spawns a one-shot current-thread tokio runtime on demand when a dialog is
//! opened, keeping idle CPU and background thread count at zero when no dialog
//! is active.

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

use futures_util::StreamExt as _;
use thiserror::Error;
use zbus::{OwnedObjectPath, OwnedVariant, Variant};

use crate::platform::{EventSender, parse_uri_list};

const PORTAL_BUS: &str = "org.freedesktop.portal.Desktop";
const PORTAL_PATH: &str = "/org/freedesktop/portal/desktop";
const FILE_CHOOSER_IFACE: &str = "org.freedesktop.portal.FileChooser";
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
    if let Err(err) = std::thread::Builder::new()
        .name("triton-file-chooser".into())
        .spawn(move || {
            let res = open_file_dialog(request);
            let _ = sender.send(map(res));
        })
    {
        tracing::warn!(%err, "failed to spawn file chooser thread");
    }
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
    let mut responses = req_proxy
        .receive_signal("Response")
        .await
        .map_err(|e| PortalError::Dbus(e.to_string()))?;

    let chooser_proxy = zbus::Proxy::new(&conn, PORTAL_BUS, PORTAL_PATH, FILE_CHOOSER_IFACE)
        .await
        .map_err(|e| PortalError::Dbus(e.to_string()))?;
    let options = build_portal_options(&request, &token);
    let _handle: OwnedObjectPath = chooser_proxy
        .call("OpenFile", &("", request.title.as_str(), options))
        .await
        .map_err(|e| PortalError::Dbus(e.to_string()))?;

    let signal = responses.next().await.ok_or(PortalError::Closed)?;
    let (code, results): (u32, HashMap<String, OwnedVariant>) = signal
        .body()
        .deserialize()
        .map_err(|e| PortalError::Dbus(e.to_string()))?;

    match code {
        0 => {
            let uris: Vec<String> = results
                .get("uris")
                .and_then(|v| <Vec<String>>::try_from(v.clone()).ok())
                .unwrap_or_default();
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
}
