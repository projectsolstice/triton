//! Native `tailscaled` LocalAPI client over its Unix socket.
//!
//! Talks plain HTTP/1.1 with `Host: local-tailscaled.sock` directly over
//! `/var/run/tailscale/tailscaled.sock` (no subprocesses). Watches the IPN bus
//! (`/localapi/v0/watch-ipn-bus`) for push notifications and debounces status
//! and preference reads. When `tailscaled` is not running, reports `None` and
//! backs off quietly.

use std::collections::HashMap;
use std::io;
use std::net::IpAddr;
use std::path::{Path, PathBuf};
use std::time::Duration;

use serde::{Deserialize, Serialize};
use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
use tokio::net::UnixStream;
use tokio::sync::mpsc;
use tracing::{debug, warn};

use crate::model::{
    Command, Event, Failure, Tailscale, TailscalePeer, TailscalePrefs, TailscaleState, Update,
};
use crate::runtime::{Backoff, Shown, Sink};

pub(crate) const DEFAULT_SOCKET: &str = "/var/run/tailscale/tailscaled.sock";
const FALLBACK_SOCKET: &str = "/run/tailscale/tailscaled.sock";
const LOCAL_API_HOST: &str = "local-tailscaled.sock";

/// `ipn.NotifyWatchOpt`: `InitialState | InitialPrefs | PeerChanges | PeerPatches`.
const WATCH_MASK: u64 = (1 << 1) | (1 << 2) | (1 << 12) | (1 << 15);
/// `ipn.State` value for `Running`.
const IPN_STATE_RUNNING: i32 = 6;

const RPC_TIMEOUT: Duration = Duration::from_secs(3);
const DEBOUNCE_WINDOW: Duration = Duration::from_millis(150);

#[derive(Debug)]
enum ApiError {
    Forbidden,
    Io(io::Error),
    Http(u16, String),
    Json(serde_json::Error),
}

impl From<io::Error> for ApiError {
    fn from(err: io::Error) -> Self {
        Self::Io(err)
    }
}

impl From<serde_json::Error> for ApiError {
    fn from(err: serde_json::Error) -> Self {
        Self::Json(err)
    }
}

impl std::fmt::Display for ApiError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Forbidden => f.write_str("access denied (not operator)"),
            Self::Io(err) => write!(f, "socket io: {err}"),
            Self::Http(code, msg) => write!(f, "http {code}: {msg}"),
            Self::Json(err) => write!(f, "json: {err}"),
        }
    }
}

/// Resolve the socket path, checking `/run/tailscale/tailscaled.sock` if the
/// default `/var/run` path does not exist.
fn resolve_socket(configured: &Path) -> PathBuf {
    if configured.exists() || configured != Path::new(DEFAULT_SOCKET) {
        return configured.to_path_buf();
    }
    let fallback = Path::new(FALLBACK_SOCKET);
    if fallback.exists() {
        fallback.to_path_buf()
    } else {
        configured.to_path_buf()
    }
}

/// Watch `tailscaled` and answer Tailscale commands until the channel closes.
pub(crate) async fn run(socket: PathBuf, mut commands: mpsc::Receiver<Command>, sink: Sink) {
    let mut shown = Shown::new(sink.clone(), Update::Tailscale);
    let mut backoff = Backoff::new(Duration::from_secs(1), Duration::from_secs(30));

    loop {
        let path = resolve_socket(&socket);
        match open_bus(&path).await {
            Ok(mut bus) => {
                backoff.reset();
                let mut auth_url: Option<String> = None;
                let mut denied = false;
                debug!(socket = %path.display(), "connected to tailscaled IPN bus");

                let mut dirty = true;
                let mut debounce = std::pin::pin!(tokio::time::sleep(Duration::ZERO));
                let mut debounce_armed = true;

                loop {
                    tokio::select! {
                        biased;
                        maybe_cmd = commands.recv() => {
                            let Some(cmd) = maybe_cmd else {
                                return;
                            };
                            match handle_command(&path, &cmd).await {
                                Ok(()) => {
                                    denied = false;
                                    dirty = true;
                                    debounce.as_mut().reset(tokio::time::Instant::now() + Duration::from_millis(40));
                                    debounce_armed = true;
                                }
                                Err(ApiError::Forbidden) => {
                                    denied = true;
                                    sink.event(Event::Failed(Failure::Tailscale));
                                    refresh(&path, &mut shown, auth_url.as_deref(), denied).await;
                                }
                                Err(err) => {
                                    warn!(%err, ?cmd, "tailscale command failed");
                                    sink.event(Event::Failed(Failure::Tailscale));
                                }
                            }
                        }
                        () = &mut debounce, if debounce_armed => {
                            debounce_armed = false;
                            if dirty {
                                dirty = false;
                                refresh(&path, &mut shown, auth_url.as_deref(), denied).await;
                            }
                        }
                        next = bus.next() => {
                            match next {
                                Ok(Some(notify)) => {
                                    if let Some(url) = notify.browse_to_url {
                                        auth_url = (!url.is_empty()).then_some(url);
                                    } else if notify.login_finished.is_some()
                                        || notify.state == Some(IPN_STATE_RUNNING)
                                    {
                                        auth_url = None;
                                    }
                                    dirty = true;
                                    if !debounce_armed {
                                        debounce.as_mut().reset(tokio::time::Instant::now() + DEBOUNCE_WINDOW);
                                        debounce_armed = true;
                                    }
                                }
                                Ok(None) => {
                                    debug!("tailscaled IPN bus closed");
                                    break;
                                }
                                Err(err) => {
                                    debug!(%err, "tailscaled IPN bus read ended");
                                    break;
                                }
                            }
                        }
                    }
                }
            }
            Err(err) => {
                debug!(%err, socket = %path.display(), "tailscaled unreachable");
                shown.show(None);
            }
        }

        let wait = backoff.take();
        let sleep = tokio::time::sleep(wait);
        tokio::pin!(sleep);
        loop {
            tokio::select! {
                () = &mut sleep => break,
                maybe_cmd = commands.recv() => {
                    let Some(_) = maybe_cmd else {
                        return;
                    };
                    sink.event(Event::Failed(Failure::Tailscale));
                }
            }
        }
    }
}

async fn refresh(
    socket: &Path,
    shown: &mut Shown<Option<Box<Tailscale>>>,
    auth_url: Option<&str>,
    denied: bool,
) {
    match fetch_state(socket, auth_url, denied).await {
        Ok(state) => shown.show(Some(Box::new(state))),
        Err(ApiError::Io(err)) => {
            debug!(%err, "tailscaled status fetch failed");
            shown.show(None);
        }
        Err(err) => {
            warn!(%err, "tailscaled status read error");
        }
    }
}

async fn fetch_state(
    socket: &Path,
    auth_url: Option<&str>,
    denied: bool,
) -> Result<Tailscale, ApiError> {
    let status: WireStatus = get_json(socket, "/localapi/v0/status").await?;
    let prefs: Option<WirePrefs> = get_json(socket, "/localapi/v0/prefs").await.ok();
    Ok(convert_state(
        status,
        prefs,
        auth_url,
        denied,
        current_user().as_deref(),
        is_root(),
    ))
}

async fn handle_command(socket: &Path, cmd: &Command) -> Result<(), ApiError> {
    match cmd {
        Command::SetTailscale(on) => {
            let patch = MaskedPrefs {
                want_running: Some(*on),
                want_running_set: Some(true),
                ..MaskedPrefs::default()
            };
            patch_prefs(socket, &patch).await
        }
        Command::SetTailscaleExitNode(id) => {
            let patch = MaskedPrefs {
                exit_node_id: Some(id.clone().unwrap_or_default()),
                exit_node_id_set: Some(true),
                exit_node_ip_set: Some(true),
                ..MaskedPrefs::default()
            };
            patch_prefs(socket, &patch).await
        }
        Command::SetTailscaleAllowLan(allow) => {
            let patch = MaskedPrefs {
                exit_node_allow_lan_access: Some(*allow),
                exit_node_allow_lan_access_set: Some(true),
                ..MaskedPrefs::default()
            };
            patch_prefs(socket, &patch).await
        }
        Command::SetTailscalePrefs(prefs) => {
            let patch = MaskedPrefs {
                corp_dns: Some(prefs.accept_dns),
                corp_dns_set: Some(true),
                route_all: Some(prefs.accept_routes),
                route_all_set: Some(true),
                shields_up: Some(prefs.shields_up),
                shields_up_set: Some(true),
                run_ssh: Some(prefs.run_ssh),
                run_ssh_set: Some(true),
                ..MaskedPrefs::default()
            };
            patch_prefs(socket, &patch).await
        }
        Command::TailscaleLogin => {
            send_empty(socket, "POST", "/localapi/v0/login-interactive").await
        }
        Command::TailscaleLogout => send_empty(socket, "POST", "/localapi/v0/logout").await,
        _ => Ok(()),
    }
}

async fn patch_prefs(socket: &Path, patch: &MaskedPrefs) -> Result<(), ApiError> {
    let body = serde_json::to_vec(patch)?;
    let _ = request(socket, "PATCH", "/localapi/v0/prefs", Some(&body)).await?;
    Ok(())
}

async fn send_empty(socket: &Path, method: &str, path: &str) -> Result<(), ApiError> {
    let _ = request(socket, method, path, None).await?;
    Ok(())
}

async fn get_json<T: for<'de> Deserialize<'de>>(socket: &Path, path: &str) -> Result<T, ApiError> {
    let body = request(socket, "GET", path, None).await?;
    Ok(serde_json::from_slice(&body)?)
}

async fn request(
    socket: &Path,
    method: &str,
    path: &str,
    body: Option<&[u8]>,
) -> Result<Vec<u8>, ApiError> {
    tokio::time::timeout(RPC_TIMEOUT, request_inner(socket, method, path, body))
        .await
        .map_err(|_| ApiError::Io(io::Error::new(io::ErrorKind::TimedOut, "localapi timeout")))?
}

async fn request_inner(
    socket: &Path,
    method: &str,
    path: &str,
    body: Option<&[u8]>,
) -> Result<Vec<u8>, ApiError> {
    let mut stream = UnixStream::connect(socket).await?;
    let payload = body.unwrap_or(&[]);
    let mut head = format!(
        "{method} {path} HTTP/1.1\r\nHost: {LOCAL_API_HOST}\r\nConnection: close\r\nContent-Length: {}\r\n",
        payload.len()
    );
    if !payload.is_empty() {
        head.push_str("Content-Type: application/json\r\n");
    }
    head.push_str("\r\n");
    stream.write_all(head.as_bytes()).await?;
    if !payload.is_empty() {
        stream.write_all(payload).await?;
    }
    stream.flush().await?;

    let mut reader = BufReader::new(stream);
    let response = read_response_head(&mut reader).await?;
    let data = read_body(&mut reader, &response).await?;

    if (200..300).contains(&response.status) {
        return Ok(data);
    }
    if response.status == 403 {
        return Err(ApiError::Forbidden);
    }
    Err(ApiError::Http(response.status, error_message(&data)))
}

struct ResponseHead {
    status: u16,
    chunked: bool,
    content_length: Option<usize>,
}

async fn read_response_head<R: AsyncBufReadExt + Unpin>(
    reader: &mut R,
) -> Result<ResponseHead, ApiError> {
    let mut status_line = String::new();
    let n = reader.read_line(&mut status_line).await?;
    if n == 0 {
        return Err(ApiError::Io(io::Error::new(
            io::ErrorKind::UnexpectedEof,
            "empty HTTP response",
        )));
    }
    let status = status_line
        .split_whitespace()
        .nth(1)
        .and_then(|s| s.parse::<u16>().ok())
        .ok_or_else(|| {
            ApiError::Io(io::Error::new(
                io::ErrorKind::InvalidData,
                format!("malformed status line: {}", status_line.trim()),
            ))
        })?;

    let mut chunked = false;
    let mut content_length = None;
    let mut line = String::new();
    loop {
        line.clear();
        let n = reader.read_line(&mut line).await?;
        if n == 0 || line == "\r\n" || line == "\n" {
            break;
        }
        if let Some((name, value)) = line.split_once(':') {
            let name = name.trim();
            let value = value.trim();
            if name.eq_ignore_ascii_case("transfer-encoding")
                && value.to_ascii_lowercase().contains("chunked")
            {
                chunked = true;
            } else if name.eq_ignore_ascii_case("content-length") {
                content_length = value.parse::<usize>().ok();
            }
        }
    }
    Ok(ResponseHead {
        status,
        chunked,
        content_length,
    })
}

async fn read_body<R: AsyncBufReadExt + Unpin>(
    reader: &mut R,
    head: &ResponseHead,
) -> Result<Vec<u8>, ApiError> {
    if head.chunked {
        let mut out = Vec::new();
        while let Some(chunk) = read_chunk(reader).await? {
            out.extend_from_slice(&chunk);
        }
        return Ok(out);
    }
    if let Some(len) = head.content_length {
        let mut buf = vec![0u8; len];
        reader.read_exact(&mut buf).await?;
        return Ok(buf);
    }
    let mut out = Vec::new();
    reader.read_to_end(&mut out).await?;
    Ok(out)
}

async fn read_chunk<R: AsyncBufReadExt + Unpin>(
    reader: &mut R,
) -> Result<Option<Vec<u8>>, ApiError> {
    let mut size_line = String::new();
    loop {
        size_line.clear();
        let n = reader.read_line(&mut size_line).await?;
        if n == 0 {
            return Ok(None);
        }
        let trimmed = size_line.trim();
        if !trimmed.is_empty() {
            let hex = trimmed.split(';').next().unwrap_or("");
            let len = usize::from_str_radix(hex, 16).map_err(|_| {
                ApiError::Io(io::Error::new(
                    io::ErrorKind::InvalidData,
                    format!("invalid chunk size: {trimmed}"),
                ))
            })?;
            if len == 0 {
                // Consume trailing headers/CRLF.
                let mut trailer = String::new();
                loop {
                    trailer.clear();
                    let m = reader.read_line(&mut trailer).await?;
                    if m == 0 || trailer == "\r\n" || trailer == "\n" {
                        break;
                    }
                }
                return Ok(None);
            }
            let mut data = vec![0u8; len];
            reader.read_exact(&mut data).await?;
            // Consume trailing CRLF after chunk payload.
            let mut crlf = [0u8; 2];
            let _ = reader.read_exact(&mut crlf).await?;
            return Ok(Some(data));
        }
    }
}

struct BusWatcher {
    reader: BufReader<UnixStream>,
    chunked: bool,
    buffer: Vec<u8>,
}

async fn open_bus(socket: &Path) -> Result<BusWatcher, ApiError> {
    let mut stream = UnixStream::connect(socket).await?;
    let req = format!(
        "GET /localapi/v0/watch-ipn-bus?mask={WATCH_MASK} HTTP/1.1\r\nHost: {LOCAL_API_HOST}\r\n\r\n"
    );
    stream.write_all(req.as_bytes()).await?;
    stream.flush().await?;

    let mut reader = BufReader::new(stream);
    let head = read_response_head(&mut reader).await?;
    if !(200..300).contains(&head.status) {
        let data = read_body(&mut reader, &head).await.unwrap_or_default();
        return if head.status == 403 {
            Err(ApiError::Forbidden)
        } else {
            Err(ApiError::Http(head.status, error_message(&data)))
        };
    }
    Ok(BusWatcher {
        reader,
        chunked: head.chunked,
        buffer: Vec::new(),
    })
}

impl BusWatcher {
    async fn next(&mut self) -> Result<Option<BusNotify>, ApiError> {
        loop {
            if let Some(item) = take_json_line(&mut self.buffer)? {
                return Ok(Some(item));
            }
            if self.chunked {
                let Some(chunk) = read_chunk(&mut self.reader).await? else {
                    return Ok(None);
                };
                self.buffer.extend_from_slice(&chunk);
            } else {
                let mut line = Vec::new();
                let n = self.reader.read_until(b'\n', &mut line).await?;
                if n == 0 {
                    if self.buffer.is_empty() {
                        return Ok(None);
                    }
                    let trimmed = std::mem::take(&mut self.buffer);
                    let s = String::from_utf8_lossy(&trimmed);
                    if s.trim().is_empty() {
                        return Ok(None);
                    }
                    return Ok(Some(serde_json::from_str(s.trim())?));
                }
                self.buffer.extend_from_slice(&line);
            }
        }
    }
}

fn take_json_line(buf: &mut Vec<u8>) -> Result<Option<BusNotify>, ApiError> {
    while let Some(pos) = buf.iter().position(|&b| b == b'\n') {
        let line: Vec<u8> = buf.drain(..=pos).collect();
        let trimmed = line
            .iter()
            .position(|b| !b.is_ascii_whitespace())
            .map(|start| &line[start..]);
        if let Some(slice) = trimmed
            && !slice.is_empty()
        {
            return Ok(Some(serde_json::from_slice(slice)?));
        }
    }
    Ok(None)
}

fn error_message(body: &[u8]) -> String {
    #[derive(Deserialize)]
    struct ErrBody {
        #[serde(rename = "Error", default)]
        error: String,
    }
    if let Ok(parsed) = serde_json::from_slice::<ErrBody>(body)
        && !parsed.error.is_empty()
    {
        return parsed.error;
    }
    String::from_utf8_lossy(body).trim().to_owned()
}

fn current_user() -> Option<String> {
    std::env::var("USER")
        .ok()
        .filter(|u| !u.is_empty())
        .or_else(|| std::env::var("LOGNAME").ok().filter(|u| !u.is_empty()))
}

fn is_root() -> bool {
    rustix::process::geteuid().is_root()
}

// ── Wire structs ─────────────────────────────────────────────────────────────

#[derive(Debug, Deserialize)]
struct BusNotify {
    #[serde(rename = "BrowseToURL", default)]
    browse_to_url: Option<String>,
    #[serde(rename = "LoginFinished", default)]
    login_finished: Option<serde_json::Value>,
    #[serde(rename = "State", default)]
    state: Option<i32>,
}

#[derive(Debug, Deserialize, Default)]
struct WireStatus {
    #[serde(rename = "BackendState", default)]
    backend_state: String,
    #[serde(rename = "CurrentTailnet", default)]
    current_tailnet: Option<WireTailnet>,
    #[serde(rename = "Self", default)]
    self_node: Option<WirePeer>,
    #[serde(rename = "Peer", default)]
    peer: Option<HashMap<String, WirePeer>>,
    #[serde(rename = "ExitNodeStatus", default)]
    exit_node_status: Option<WireExitNodeStatus>,
}

#[derive(Debug, Deserialize, Default)]
struct WireTailnet {
    #[serde(rename = "Name", default)]
    name: String,
    #[serde(rename = "MagicDNSSuffix", default)]
    magic_dns_suffix: String,
}

#[derive(Debug, Deserialize, Default)]
struct WireExitNodeStatus {
    #[serde(rename = "ID", default)]
    id: String,
}

#[derive(Debug, Deserialize, Default)]
struct WireLocation {
    #[serde(rename = "City", default)]
    city: String,
    #[serde(rename = "Country", default)]
    country: String,
}

#[derive(Debug, Deserialize, Default)]
struct WirePeer {
    #[serde(rename = "ID", default)]
    id: String,
    #[serde(rename = "HostName", default)]
    host_name: String,
    #[serde(rename = "DNSName", default)]
    dns_name: String,
    #[serde(rename = "OS", default)]
    os: String,
    #[serde(rename = "TailscaleIPs", default)]
    tailscale_ips: Option<Vec<String>>,
    #[serde(rename = "Online", default)]
    online: bool,
    #[serde(rename = "CurAddr", default)]
    cur_addr: String,
    #[serde(rename = "Relay", default)]
    relay: String,
    #[serde(rename = "LastSeen", default)]
    last_seen: Option<String>,
    #[serde(rename = "ExitNode", default)]
    exit_node: bool,
    #[serde(rename = "ExitNodeOption", default)]
    exit_node_option: bool,
    #[serde(rename = "Location", default)]
    location: Option<WireLocation>,
    #[serde(rename = "Tags", default)]
    tags: Option<Vec<String>>,
}

#[derive(Debug, Deserialize, Default)]
struct WirePrefs {
    #[serde(rename = "ExitNodeAllowLANAccess", default)]
    exit_node_allow_lan_access: bool,
    #[serde(rename = "RouteAll", default)]
    route_all: bool,
    #[serde(rename = "CorpDNS", default)]
    corp_dns: bool,
    #[serde(rename = "ShieldsUp", default)]
    shields_up: bool,
    #[serde(rename = "RunSSH", default)]
    run_ssh: bool,
    #[serde(rename = "OperatorUser", default)]
    operator_user: String,
}

#[derive(Debug, Serialize, Default)]
struct MaskedPrefs {
    #[serde(rename = "WantRunning", skip_serializing_if = "Option::is_none")]
    want_running: Option<bool>,
    #[serde(rename = "WantRunningSet", skip_serializing_if = "Option::is_none")]
    want_running_set: Option<bool>,
    #[serde(rename = "ExitNodeID", skip_serializing_if = "Option::is_none")]
    exit_node_id: Option<String>,
    #[serde(rename = "ExitNodeIDSet", skip_serializing_if = "Option::is_none")]
    exit_node_id_set: Option<bool>,
    #[serde(rename = "ExitNodeIPSet", skip_serializing_if = "Option::is_none")]
    exit_node_ip_set: Option<bool>,
    #[serde(
        rename = "ExitNodeAllowLANAccess",
        skip_serializing_if = "Option::is_none"
    )]
    exit_node_allow_lan_access: Option<bool>,
    #[serde(
        rename = "ExitNodeAllowLANAccessSet",
        skip_serializing_if = "Option::is_none"
    )]
    exit_node_allow_lan_access_set: Option<bool>,
    #[serde(rename = "RouteAll", skip_serializing_if = "Option::is_none")]
    route_all: Option<bool>,
    #[serde(rename = "RouteAllSet", skip_serializing_if = "Option::is_none")]
    route_all_set: Option<bool>,
    #[serde(rename = "CorpDNS", skip_serializing_if = "Option::is_none")]
    corp_dns: Option<bool>,
    #[serde(rename = "CorpDNSSet", skip_serializing_if = "Option::is_none")]
    corp_dns_set: Option<bool>,
    #[serde(rename = "ShieldsUp", skip_serializing_if = "Option::is_none")]
    shields_up: Option<bool>,
    #[serde(rename = "ShieldsUpSet", skip_serializing_if = "Option::is_none")]
    shields_up_set: Option<bool>,
    #[serde(rename = "RunSSH", skip_serializing_if = "Option::is_none")]
    run_ssh: Option<bool>,
    #[serde(rename = "RunSSHSet", skip_serializing_if = "Option::is_none")]
    run_ssh_set: Option<bool>,
}

fn convert_state(
    status: WireStatus,
    prefs: Option<WirePrefs>,
    auth_url: Option<&str>,
    denied: bool,
    user: Option<&str>,
    root: bool,
) -> Tailscale {
    let state = match status.backend_state.as_str() {
        "Running" => TailscaleState::Running,
        "Starting" => TailscaleState::Starting,
        "Stopped" => TailscaleState::Stopped,
        "NeedsLogin" => TailscaleState::NeedsLogin,
        "NeedsMachineAuth" => TailscaleState::NeedsMachineAuth,
        _ => TailscaleState::NoState,
    };

    let (tailnet, magic_dns_suffix) = status
        .current_tailnet
        .map_or_else(Default::default, |t| (t.name, t.magic_dns_suffix));

    let self_node = status.self_node.map(|mut p| {
        p.online = true;
        convert_peer(p)
    });

    let mut peers: Vec<TailscalePeer> = status
        .peer
        .unwrap_or_default()
        .into_values()
        .map(convert_peer)
        .collect();
    peers.sort_by(|a, b| {
        b.online
            .cmp(&a.online)
            .then_with(|| a.hostname.to_lowercase().cmp(&b.hostname.to_lowercase()))
    });

    let exit_node_id = status
        .exit_node_status
        .and_then(|s| (!s.id.is_empty()).then_some(s.id))
        .or_else(|| peers.iter().find(|p| p.exit_node).map(|p| p.id.clone()));

    let (allow_lan_access, ts_prefs, can_operate) = match prefs {
        Some(p) => {
            let can_op = !denied
                && (root
                    || (!p.operator_user.is_empty() && user == Some(p.operator_user.as_str())));
            (
                p.exit_node_allow_lan_access,
                TailscalePrefs {
                    accept_dns: p.corp_dns,
                    accept_routes: p.route_all,
                    shields_up: p.shields_up,
                    run_ssh: p.run_ssh,
                },
                can_op,
            )
        }
        None => (false, TailscalePrefs::default(), !denied && root),
    };

    Tailscale {
        state,
        tailnet,
        magic_dns_suffix,
        self_node,
        peers,
        exit_node_id,
        allow_lan_access,
        prefs: ts_prefs,
        can_operate,
        auth_url: auth_url.map(str::to_owned),
    }
}

fn convert_peer(p: WirePeer) -> TailscalePeer {
    let dns_name = p.dns_name.trim_end_matches('.').to_owned();
    let hostname = dns_name
        .split('.')
        .next()
        .filter(|s| !s.is_empty())
        .unwrap_or(&p.host_name)
        .to_owned();

    let mut ip = String::new();
    let mut ipv6 = String::new();
    for raw in p.tailscale_ips.unwrap_or_default() {
        match raw.parse::<IpAddr>() {
            Ok(IpAddr::V4(_)) if ip.is_empty() => ip = raw,
            Ok(IpAddr::V6(_)) if ipv6.is_empty() => ipv6 = raw,
            _ => {}
        }
    }

    let last_seen = p
        .last_seen
        .as_deref()
        .filter(|s| !s.is_empty() && !s.starts_with("0001-01-01"))
        .and_then(|s| s.parse::<jiff::Timestamp>().ok());

    let location = p
        .location
        .map(|loc| {
            if !loc.city.is_empty() {
                loc.city
            } else {
                loc.country
            }
        })
        .unwrap_or_default();

    TailscalePeer {
        id: p.id,
        hostname,
        dns_name,
        ip,
        ipv6,
        os: p.os,
        online: p.online,
        direct: !p.cur_addr.is_empty(),
        relay: p.relay,
        last_seen,
        exit_node: p.exit_node,
        exit_node_option: p.exit_node_option,
        location,
        latency_ms: None,
        tags: p.tags.unwrap_or_default(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::{Arc, Mutex};
    use tokio::net::UnixListener;

    #[test]
    fn converts_status_sorts_peers_and_checks_operator() {
        let status: WireStatus = serde_json::from_str(
            r#"{
                "BackendState": "Running",
                "CurrentTailnet": { "Name": "sid@", "MagicDNSSuffix": "tail1a2b3.ts.net" },
                "Self": {
                    "ID": "self1",
                    "HostName": "zenbook",
                    "DNSName": "zenbook.tail1a2b3.ts.net.",
                    "OS": "linux",
                    "TailscaleIPs": ["100.101.7.42", "fd7a::1"]
                },
                "Peer": {
                    "k1": {
                        "ID": "p-tower",
                        "HostName": "tower",
                        "DNSName": "tower.tail1a2b3.ts.net.",
                        "OS": "windows",
                        "TailscaleIPs": ["100.64.11.2"],
                        "Online": true,
                        "CurAddr": "192.168.1.5:41641",
                        "ExitNodeOption": true,
                        "Location": { "City": "Pune", "Country": "India" }
                    },
                    "k2": {
                        "ID": "p-ipad",
                        "HostName": "ipad",
                        "DNSName": "ipad.tail1a2b3.ts.net.",
                        "OS": "iOS",
                        "TailscaleIPs": ["100.91.18.5"],
                        "Online": false,
                        "LastSeen": "2025-10-15T07:41:00Z"
                    },
                    "k3": {
                        "ID": "p-home",
                        "HostName": "homeserver",
                        "DNSName": "homeserver.tail1a2b3.ts.net.",
                        "OS": "linux",
                        "TailscaleIPs": ["100.88.3.10"],
                        "Online": true,
                        "Relay": "blr",
                        "ExitNode": true,
                        "ExitNodeOption": true
                    }
                }
            }"#,
        )
        .unwrap();
        let prefs = WirePrefs {
            exit_node_allow_lan_access: true,
            corp_dns: true,
            route_all: false,
            shields_up: false,
            run_ssh: true,
            operator_user: "sid".to_owned(),
        };

        let ts = convert_state(status, Some(prefs), None, false, Some("sid"), false);
        assert_eq!(ts.state, TailscaleState::Running);
        assert_eq!(ts.tailnet, "sid@");
        assert!(ts.can_operate);
        assert!(ts.allow_lan_access);
        assert!(ts.prefs.accept_dns);
        assert!(ts.prefs.run_ssh);
        assert_eq!(ts.exit_node_id.as_deref(), Some("p-home"));
        assert_eq!(ts.online_count(), 2);

        // Online peers sorted alphabetically, then offline peers.
        let names: Vec<&str> = ts.peers.iter().map(|p| p.hostname.as_str()).collect();
        assert_eq!(names, vec!["homeserver", "tower", "ipad"]);
        assert!(!ts.peers[0].direct);
        assert_eq!(ts.peers[0].relay, "blr");
        assert!(ts.peers[1].direct);
        assert_eq!(ts.peers[1].location, "Pune");
        assert!(ts.peers[2].last_seen.is_some());

        // Different user without root cannot operate.
        let non_op = convert_state(
            WireStatus::default(),
            Some(WirePrefs {
                operator_user: "other".to_owned(),
                ..WirePrefs::default()
            }),
            None,
            false,
            Some("sid"),
            false,
        );
        assert!(!non_op.can_operate);
    }

    #[tokio::test]
    async fn localapi_roundtrip_over_unix_socket() {
        let dir = tempfile::tempdir().unwrap();
        let sock_path = dir.path().join("tailscaled.sock");
        let listener = UnixListener::bind(&sock_path).unwrap();
        let seen = Arc::new(Mutex::new(Vec::<(String, String)>::new()));
        let seen_srv = Arc::clone(&seen);

        let server = tokio::spawn(async move {
            for _ in 0..3 {
                let (mut stream, _) = listener.accept().await.unwrap();
                let mut reader = BufReader::new(&mut stream);
                let mut req_line = String::new();
                reader.read_line(&mut req_line).await.unwrap();
                let mut content_len = 0usize;
                let mut header = String::new();
                loop {
                    header.clear();
                    reader.read_line(&mut header).await.unwrap();
                    if header == "\r\n" || header == "\n" || header.is_empty() {
                        break;
                    }
                    if let Some((k, v)) = header.split_once(':')
                        && k.trim().eq_ignore_ascii_case("content-length")
                    {
                        content_len = v.trim().parse().unwrap_or(0);
                    }
                }
                let mut body = vec![0u8; content_len];
                if content_len > 0 {
                    reader.read_exact(&mut body).await.unwrap();
                }
                let body_str = String::from_utf8_lossy(&body).into_owned();
                seen_srv
                    .lock()
                    .unwrap()
                    .push((req_line.trim().to_owned(), body_str));

                let reply = if req_line.starts_with("GET /localapi/v0/status") {
                    let payload = r#"{"BackendState":"Running","CurrentTailnet":{"Name":"sid@"}}"#;
                    format!(
                        "HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n{:x}\r\n{payload}\r\n0\r\n\r\n",
                        payload.len()
                    )
                } else if req_line.starts_with("GET /localapi/v0/prefs") {
                    let payload = r#"{"ExitNodeAllowLANAccess":false,"OperatorUser":"sid"}"#;
                    format!(
                        "HTTP/1.1 200 OK\r\nContent-Length: {}\r\n\r\n{payload}",
                        payload.len()
                    )
                } else {
                    "HTTP/1.1 403 Forbidden\r\nContent-Length: 25\r\n\r\n{\"Error\":\"access denied\"}"
                        .to_owned()
                };
                let _ = stream.write_all(reply.as_bytes()).await;
            }
        });

        let state = fetch_state(&sock_path, None, false).await.unwrap();
        assert_eq!(state.state, TailscaleState::Running);
        assert_eq!(state.tailnet, "sid@");

        let err = handle_command(&sock_path, &Command::SetTailscale(false))
            .await
            .unwrap_err();
        assert!(matches!(err, ApiError::Forbidden));

        server.await.unwrap();
        let recorded = seen.lock().unwrap();
        assert_eq!(recorded.len(), 3);
        assert!(recorded[2].0.starts_with("PATCH /localapi/v0/prefs"));
        assert!(recorded[2].1.contains("\"WantRunning\":false"));
        assert!(recorded[2].1.contains("\"WantRunningSet\":true"));
    }
}
