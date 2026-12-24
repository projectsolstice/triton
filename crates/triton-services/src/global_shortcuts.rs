//! The `org.gnome.Settings.GlobalShortcutsProvider` D-Bus service.
//!
//! Niri implements `org.gnome.Shell.GrabAccelerators` and `xdg-desktop-portal-gnome`
//! bridges apps' `org.freedesktop.portal.GlobalShortcuts` calls to niri, asking
//! `org.gnome.Settings.GlobalShortcutsProvider` (normally `gnome-control-center`)
//! to prompt the user, edit triggers, and persist bindings.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use futures_util::StreamExt as _;
use tokio::sync::{mpsc, oneshot};
use tracing::{debug, info, warn};
use zbus::fdo::{self, RequestNameFlags, RequestNameReply};
use zbus::message::Header;
use zbus::proxy::MethodFlags;
use zbus::{
    Connection, MatchRule, MessageStream, OwnedVariant, Proxy, Variant, interface, message,
};

use crate::model::{
    Command, GlobalShortcut, GlobalShortcutApp, GlobalShortcutPrompt, GlobalShortcutPromptKind,
    GlobalShortcutsState, Update,
};
use crate::runtime::Sink;
use crate::{dbus, lock, xdg};

const PROVIDER_NAME: &str = "org.gnome.Settings.GlobalShortcutsProvider";
const PROVIDER_PATH: &str = "/org/gnome/Settings/GlobalShortcutsProvider";
const PORTAL_NAME: &str = "org.freedesktop.impl.portal.desktop.gnome";
const REBIND_PATH: &str = "/org/gnome/globalshortcuts";
const REBIND_IFACE: &str = "org.gnome.GlobalShortcutsRebind";
const SHELL_NAME: &str = "org.gnome.Shell";
const SHELL_PATH: &str = "/org/gnome/Shell";

/// Upper bound on untrusted display text and opaque IDs from portal callers.
const MAX_TEXT: usize = 256;
/// Maximum time a pending portal prompt waits before being cleaned up.
const PROMPT_TIMEOUT: Duration = Duration::from_secs(300);

/// One shortcut tuple on the D-Bus wire: `(id, options)`.
type WireShortcut = (String, HashMap<String, OwnedVariant>);

fn truncate_display(mut text: String) -> String {
    if text.len() > MAX_TEXT {
        let mut end = MAX_TEXT;
        while !text.is_char_boundary(end) {
            end -= 1;
        }
        text.truncate(end);
        text.push('…');
    }
    text
}

/// Default persistence path: `$XDG_CONFIG_HOME/triton/global-shortcuts.json`.
pub(crate) fn default_store_path() -> Option<PathBuf> {
    xdg::config_home().map(|dir| dir.join("triton").join("global-shortcuts.json"))
}

fn gnome_modifier_token(modifier: &str) -> Option<&'static str> {
    match modifier.to_ascii_lowercase().as_str() {
        "ctrl" | "control" => Some("<Control>"),
        "shift" => Some("<Shift>"),
        "alt" | "mod1" => Some("<Alt>"),
        "super" | "mod" | "mod4" | "win" | "meta" | "logo" => Some("<Super>"),
        "mod3" => Some("<Mod3>"),
        "mod5" => Some("<Mod5>"),
        _ => None,
    }
}

/// Convert Triton/niri key syntax (e.g. `Super+Shift+A`, `Mod+Ctrl+m`, `Ctrl++`,
/// or modifier-only `Ctrl+Shift`) into GNOME's `<Super><Shift>A` accelerator format.
pub(crate) fn to_gnome_accelerator(trigger: &str) -> Option<String> {
    let (modifiers, key) = split_trigger(trigger);
    if key.is_empty() {
        return None;
    }

    let mut out = String::new();
    for modifier in modifiers {
        out.push_str(gnome_modifier_token(modifier)?);
    }
    if let Some(mod_token) = gnome_modifier_token(key) {
        out.push_str(mod_token);
    } else {
        out.push_str(key);
    }
    Some(out)
}

/// Convert GNOME's `<Control><Shift>a` accelerator format into Triton/niri
/// trigger syntax (`Ctrl+Shift+a`). `<mod2>` (NumLock) is ignored because
/// xdp-gnome emits it and niri does not bind it; any other unknown `<modifier>`
/// invalidates the accelerator rather than stripping it. Modifier-only
/// accelerators such as `<Control><Shift>` are preserved.
pub(crate) fn from_gnome_accelerator(accelerator: &str) -> Option<String> {
    let mut parts: Vec<&str> = Vec::new();
    let mut rest = accelerator.trim();

    while let Some(after_open) = rest.strip_prefix('<') {
        let end = after_open.find('>')?;
        let token = &after_open[..end];
        match token.to_ascii_lowercase().as_str() {
            "control" | "ctrl" | "ctl" | "primary" => parts.push("Ctrl"),
            "shift" | "shft" => parts.push("Shift"),
            "alt" | "mod1" => parts.push("Alt"),
            "super" | "mod4" | "meta" => parts.push("Super"),
            "mod3" => parts.push("Mod3"),
            "mod5" => parts.push("Mod5"),
            // xdp-gnome sends NumLock as <mod2>, which niri does not bind.
            "mod2" => {}
            _ => return None,
        }
        rest = &after_open[end + 1..];
    }

    if rest.is_empty() {
        if parts.is_empty() {
            return None;
        }
        return Some(parts.join("+"));
    }
    parts.push(rest);
    Some(parts.join("+"))
}

fn split_trigger(trigger: &str) -> (Vec<&str>, &str) {
    let trigger = trigger.trim();
    if let Some(prefix) = trigger.strip_suffix("++") {
        let mods = prefix.split('+').filter(|s| !s.is_empty()).collect();
        return (mods, "plus");
    }
    if trigger == "+" {
        return (Vec::new(), "plus");
    }
    let mut parts: Vec<&str> = trigger.split('+').collect();
    let key = parts.pop().unwrap_or("");
    (parts, key)
}

pub(crate) fn clean_triggers(triggers: Vec<String>) -> Vec<String> {
    let mut cleaned = Vec::with_capacity(triggers.len());
    for trigger in triggers {
        let trimmed = trigger.trim();
        if trimmed.is_empty() || cleaned.iter().any(|t: &String| t == trimmed) {
            continue;
        }
        cleaned.push(trimmed.to_owned());
    }
    cleaned
}

/// Pure helper shared by the real manager and the fake backend.
pub(crate) fn apply_edits(
    offer: &[GlobalShortcut],
    edits: &[(String, Vec<String>)],
) -> Vec<GlobalShortcut> {
    offer
        .iter()
        .map(|shortcut| {
            let mut out = shortcut.clone();
            if let Some((_, triggers)) = edits.iter().find(|(id, _)| id == &shortcut.id) {
                out.triggers = clean_triggers(triggers.clone());
            }
            out
        })
        .collect()
}

/// Pure helper shared by the real manager and the fake backend.
pub(crate) fn upsert_app(
    apps: &mut Vec<GlobalShortcutApp>,
    app_id: &str,
    shortcuts: Vec<GlobalShortcut>,
) {
    if let Some(app) = apps.iter_mut().find(|a| a.app_id == app_id) {
        app.shortcuts = shortcuts;
    } else {
        apps.push(GlobalShortcutApp {
            app_id: app_id.to_owned(),
            shortcuts,
        });
    }
}

/// Pure helper shared by the real manager and the fake backend.
pub(crate) fn set_triggers_in(
    apps: &mut [GlobalShortcutApp],
    app_id: &str,
    shortcut_id: &str,
    triggers: Vec<String>,
) -> Option<GlobalShortcutApp> {
    let app = apps.iter_mut().find(|a| a.app_id == app_id)?;
    let shortcut = app.shortcuts.iter_mut().find(|s| s.id == shortcut_id)?;
    shortcut.triggers = clean_triggers(triggers);
    Some(app.clone())
}

/// Pure helper shared by the real manager and the fake backend.
pub(crate) fn remove_app_in(apps: &mut Vec<GlobalShortcutApp>, app_id: &str) -> bool {
    let Some(pos) = apps.iter().position(|a| a.app_id == app_id) else {
        return false;
    };
    apps.remove(pos);
    true
}

#[derive(serde::Serialize, serde::Deserialize, Default)]
struct StoreFile {
    #[serde(default)]
    apps: Vec<GlobalShortcutApp>,
}

fn load_apps(path: &Path) -> Vec<GlobalShortcutApp> {
    let data = match std::fs::read_to_string(path) {
        Ok(data) => data,
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => return Vec::new(),
        Err(err) => {
            warn!(%err, path = %path.display(), "global shortcuts store unreadable");
            return Vec::new();
        }
    };
    match serde_json::from_str::<StoreFile>(&data) {
        Ok(file) => file.apps,
        Err(err) => {
            warn!(%err, path = %path.display(), "global shortcuts store malformed");
            Vec::new()
        }
    }
}

fn save_apps(path: &Path, apps: &[GlobalShortcutApp]) {
    let Some(parent) = path.parent() else {
        return;
    };
    if let Err(err) = std::fs::create_dir_all(parent) {
        warn!(%err, path = %parent.display(), "could not create global shortcuts directory");
        return;
    }
    let Ok(json) = serde_json::to_string_pretty(&StoreFile {
        apps: apps.to_vec(),
    }) else {
        return;
    };
    let mut tmp = match tempfile::NamedTempFile::new_in(parent) {
        Ok(tmp) => tmp,
        Err(err) => {
            warn!(%err, "could not create temporary global shortcuts file");
            return;
        }
    };
    use std::io::Write as _;
    if let Err(err) = tmp.write_all(json.as_bytes()) {
        warn!(%err, "could not write global shortcuts store");
        return;
    }
    if let Err(err) = tmp.persist(path) {
        warn!(%err, path = %path.display(), "could not persist global shortcuts store");
    }
}

struct PendingPrompt {
    prompt: GlobalShortcutPrompt,
    answer: oneshot::Sender<Option<Vec<GlobalShortcut>>>,
}

enum PromptDecision {
    Ready(Vec<GlobalShortcut>),
    Wait(u64, oneshot::Receiver<Option<Vec<GlobalShortcut>>>),
}

struct ManagerInner {
    available: bool,
    store_path: Option<PathBuf>,
    apps: Vec<GlobalShortcutApp>,
    pending: Vec<PendingPrompt>,
    next_token: u64,
}

impl ManagerInner {
    fn snapshot(&self) -> GlobalShortcutsState {
        GlobalShortcutsState {
            available: self.available,
            apps: self.apps.clone(),
            prompt: self.pending.first().map(|p| p.prompt.clone()),
        }
    }

    fn persist(&self) {
        if let Some(path) = &self.store_path {
            save_apps(path, &self.apps);
        }
    }

    fn take_pending(&mut self, token: u64) -> Option<PendingPrompt> {
        let pos = self.pending.iter().position(|p| p.prompt.token == token)?;
        Some(self.pending.remove(pos))
    }

    fn enqueue(
        &mut self,
        kind: GlobalShortcutPromptKind,
        app_id: &str,
        shortcuts: Vec<GlobalShortcut>,
    ) -> (u64, oneshot::Receiver<Option<Vec<GlobalShortcut>>>) {
        // Supersede any stale prompt for the same app.
        let mut stale = Vec::new();
        let mut i = 0;
        while i < self.pending.len() {
            if self.pending[i].prompt.app_id == app_id {
                stale.push(self.pending.remove(i));
            } else {
                i += 1;
            }
        }
        for item in stale {
            let _ = item.answer.send(None);
        }

        self.next_token = self.next_token.wrapping_add(1).max(1);
        let token = self.next_token;
        let (tx, rx) = oneshot::channel();
        self.pending.push(PendingPrompt {
            prompt: GlobalShortcutPrompt {
                token,
                kind,
                app_id: app_id.to_owned(),
                shortcuts,
            },
            answer: tx,
        });
        (token, rx)
    }
}

#[derive(Clone)]
struct Manager {
    inner: Arc<Mutex<ManagerInner>>,
    sink: Sink,
}

impl Manager {
    fn new(store_path: Option<PathBuf>, sink: Sink) -> Self {
        let apps = store_path.as_deref().map(load_apps).unwrap_or_default();
        Self {
            inner: Arc::new(Mutex::new(ManagerInner {
                available: false,
                store_path,
                apps,
                pending: Vec::new(),
                next_token: 0,
            })),
            sink,
        }
    }

    fn set_available(&self, available: bool) {
        let state = {
            let mut inner = lock(&self.inner);
            inner.available = available;
            inner.snapshot()
        };
        self.sink.update(Update::GlobalShortcuts(state));
    }

    fn bind(&self, app_id: &str, requested: Vec<GlobalShortcut>) -> PromptDecision {
        let (decision, update) = {
            let mut inner = lock(&self.inner);
            let saved = inner
                .apps
                .iter()
                .find(|a| a.app_id == app_id)
                .map(|a| a.shortcuts.as_slice())
                .unwrap_or(&[]);
            let (offer, has_new) = merge_requested(saved, requested);
            if has_new {
                let (token, rx) = inner.enqueue(GlobalShortcutPromptKind::Bind, app_id, offer);
                (PromptDecision::Wait(token, rx), Some(inner.snapshot()))
            } else {
                let changed = saved != offer.as_slice();
                if changed {
                    upsert_app(&mut inner.apps, app_id, offer.clone());
                    inner.persist();
                }
                (
                    PromptDecision::Ready(offer),
                    changed.then(|| inner.snapshot()),
                )
            }
        };
        if let Some(state) = update {
            self.sink.update(Update::GlobalShortcuts(state));
        }
        decision
    }

    fn configure(&self, app_id: &str) -> PromptDecision {
        let (decision, update) = {
            let mut inner = lock(&self.inner);
            let saved = inner
                .apps
                .iter()
                .find(|a| a.app_id == app_id)
                .map(|a| a.shortcuts.clone())
                .unwrap_or_default();
            if saved.is_empty() {
                (PromptDecision::Ready(Vec::new()), None)
            } else {
                let (token, rx) = inner.enqueue(GlobalShortcutPromptKind::Configure, app_id, saved);
                (PromptDecision::Wait(token, rx), Some(inner.snapshot()))
            }
        };
        if let Some(state) = update {
            self.sink.update(Update::GlobalShortcuts(state));
        }
        decision
    }

    fn submit(&self, token: u64, edits: Vec<(String, Vec<String>)>) {
        let (pending, state) = {
            let mut inner = lock(&self.inner);
            let Some(pending) = inner.take_pending(token) else {
                return;
            };
            let shortcuts = apply_edits(&pending.prompt.shortcuts, &edits);
            upsert_app(&mut inner.apps, &pending.prompt.app_id, shortcuts.clone());
            inner.persist();
            ((pending.answer, shortcuts), inner.snapshot())
        };
        let _ = pending.0.send(Some(pending.1));
        self.sink.update(Update::GlobalShortcuts(state));
    }

    fn cancel(&self, token: u64) {
        let (answer, state) = {
            let mut inner = lock(&self.inner);
            let Some(pending) = inner.take_pending(token) else {
                return;
            };
            (pending.answer, inner.snapshot())
        };
        let _ = answer.send(None);
        self.sink.update(Update::GlobalShortcuts(state));
    }

    fn drop_pending(&self, token: u64) {
        let state = {
            let mut inner = lock(&self.inner);
            if inner.take_pending(token).is_none() {
                return;
            }
            inner.snapshot()
        };
        self.sink.update(Update::GlobalShortcuts(state));
    }

    fn set_triggers(
        &self,
        app_id: &str,
        shortcut_id: &str,
        triggers: Vec<String>,
    ) -> Option<GlobalShortcutApp> {
        let (rebind, state) = {
            let mut inner = lock(&self.inner);
            let updated = set_triggers_in(&mut inner.apps, app_id, shortcut_id, triggers)?;
            inner.persist();
            (updated, inner.snapshot())
        };
        self.sink.update(Update::GlobalShortcuts(state));
        Some(rebind)
    }

    fn remove_app(&self, app_id: &str) -> bool {
        let state = {
            let mut inner = lock(&self.inner);
            if !remove_app_in(&mut inner.apps, app_id) {
                return false;
            }
            inner.persist();
            inner.snapshot()
        };
        self.sink.update(Update::GlobalShortcuts(state));
        true
    }
}

fn merge_requested(
    saved: &[GlobalShortcut],
    requested: Vec<GlobalShortcut>,
) -> (Vec<GlobalShortcut>, bool) {
    let mut offer = Vec::with_capacity(requested.len());
    let mut has_new = false;
    for mut shortcut in requested {
        shortcut.preferred = shortcut.triggers.clone();
        if let Some(known) = saved.iter().find(|k| k.id == shortcut.id) {
            shortcut.triggers = known.triggers.clone();
        } else {
            has_new = true;
        }
        offer.push(shortcut);
    }
    (offer, has_new)
}

fn decode_requested(wire: Vec<WireShortcut>) -> fdo::Result<Vec<GlobalShortcut>> {
    let mut out = Vec::with_capacity(wire.len());
    for (id, options) in wire {
        if id.is_empty() {
            continue;
        }
        if id.len() > MAX_TEXT {
            return Err(fdo::Error::InvalidArgs("shortcut id too long".to_owned()));
        }
        let description = options
            .get("description")
            .and_then(|v| v.downcast_ref::<&str>().ok())
            .map(|s| truncate_display(s.to_owned()))
            .unwrap_or_default();
        let triggers = decode_preferred_triggers(&options);
        out.push(GlobalShortcut {
            id,
            description,
            triggers,
            preferred: Vec::new(),
        });
    }
    Ok(out)
}

fn decode_preferred_triggers(options: &HashMap<String, OwnedVariant>) -> Vec<String> {
    let Some(val) = options.get("preferred_trigger") else {
        return Vec::new();
    };
    let raw: Vec<String> = if let Ok(list) = Vec::<String>::try_from(val.clone()) {
        list
    } else if let Ok(single) = val.downcast_ref::<&str>() {
        vec![single.to_owned()]
    } else {
        Vec::new()
    };
    let mut triggers = Vec::with_capacity(raw.len());
    for accel in raw {
        if let Some(trigger) = from_gnome_accelerator(&accel)
            && !triggers.contains(&trigger)
        {
            triggers.push(trigger);
        }
    }
    triggers
}

fn encode_wire(shortcuts: &[GlobalShortcut]) -> Vec<WireShortcut> {
    shortcuts
        .iter()
        .map(|shortcut| {
            let accelerators: Vec<String> = shortcut
                .triggers
                .iter()
                .filter_map(|t| {
                    let converted = to_gnome_accelerator(t);
                    if converted.is_none() {
                        warn!(
                            id = %shortcut.id,
                            trigger = %t,
                            "global shortcut trigger has no GNOME accelerator form"
                        );
                    }
                    converted
                })
                .collect();
            let mut options = HashMap::new();
            if let Ok(val) = OwnedVariant::try_from(Variant::from(accelerators)) {
                options.insert("shortcuts".to_owned(), val);
            }
            if !shortcut.description.is_empty()
                && let Ok(val) =
                    OwnedVariant::try_from(Variant::from(shortcut.description.as_str()))
            {
                options.insert("description".to_owned(), val);
            }
            (shortcut.id.clone(), options)
        })
        .collect()
}

/// Drop guard that cleans up a pending prompt if the D-Bus call is cancelled.
struct PendingGuard {
    manager: Manager,
    token: Option<u64>,
}

impl PendingGuard {
    fn new(manager: Manager, token: u64) -> Self {
        Self {
            manager,
            token: Some(token),
        }
    }

    fn disarm(&mut self) {
        self.token = None;
    }
}

impl Drop for PendingGuard {
    fn drop(&mut self) {
        if let Some(token) = self.token.take() {
            self.manager.drop_pending(token);
        }
    }
}

/// Verify that `hdr.sender()` is the current owner of `org.freedesktop.impl.portal.desktop.gnome`.
async fn verify_portal_sender(conn: &Connection, hdr: &Header<'_>) -> fdo::Result<String> {
    let sender = hdr
        .sender()
        .ok_or_else(|| fdo::Error::AccessDenied("missing D-Bus sender".to_owned()))?
        .to_string();
    let owner = dbus::call::<_, String>(
        conn,
        "org.freedesktop.DBus",
        "/org/freedesktop/DBus",
        "org.freedesktop.DBus",
        "GetNameOwner",
        &(PORTAL_NAME,),
    )
    .await
    .map_err(|_| fdo::Error::AccessDenied("portal backend not active".to_owned()))?;
    if sender != owner {
        warn!(%sender, %owner, "rejected GlobalShortcutsProvider call from non-portal sender");
        return Err(fdo::Error::AccessDenied(
            "only xdg-desktop-portal-gnome may call GlobalShortcutsProvider".to_owned(),
        ));
    }
    Ok(sender)
}

/// Resolves when `sender` disappears from the session bus.
async fn wait_for_sender_gone(conn: &Connection, sender: &str) {
    let Ok(rule) = MatchRule::builder()
        .msg_type(message::Type::Signal)
        .sender("org.freedesktop.DBus")
        .member("NameOwnerChanged")
        .arg(0, sender)
        .arg(2, "")
        .build()
    else {
        std::future::pending::<()>().await;
        return;
    };
    let Ok(mut stream) = MessageStream::for_match_rule(rule, conn, None).await else {
        std::future::pending::<()>().await;
        return;
    };
    let _ = stream.next().await;
}

struct Provider {
    conn: Connection,
    manager: Manager,
}

impl Provider {
    async fn resolve_decision(
        &self,
        sender: &str,
        decision: PromptDecision,
    ) -> fdo::Result<Vec<WireShortcut>> {
        match decision {
            PromptDecision::Ready(shortcuts) => Ok(encode_wire(&shortcuts)),
            PromptDecision::Wait(token, rx) => {
                let mut guard = PendingGuard::new(self.manager.clone(), token);
                let answer = tokio::select! {
                    res = rx => res.ok().flatten(),
                    _ = wait_for_sender_gone(&self.conn, sender) => {
                        debug!(%sender, token, "portal sender disappeared; cancelling prompt");
                        None
                    }
                    _ = tokio::time::sleep(PROMPT_TIMEOUT) => {
                        debug!(token, "global shortcuts prompt timed out");
                        None
                    }
                };
                if answer.is_some() {
                    guard.disarm();
                } else {
                    drop(guard);
                }
                match answer {
                    Some(shortcuts) => Ok(encode_wire(&shortcuts)),
                    None => Err(fdo::Error::AccessDenied(
                        "global shortcuts request denied".to_owned(),
                    )),
                }
            }
        }
    }
}

#[interface(name = "org.gnome.Settings.GlobalShortcutsProvider")]
impl Provider {
    async fn bind_shortcuts(
        &self,
        #[zbus(header)] hdr: Header<'_>,
        app_id: String,
        _parent_window: String,
        shortcuts: Vec<WireShortcut>,
    ) -> fdo::Result<Vec<WireShortcut>> {
        let sender = verify_portal_sender(&self.conn, &hdr).await?;
        if app_id.is_empty() || app_id.len() > MAX_TEXT {
            return Err(fdo::Error::InvalidArgs("invalid app id".to_owned()));
        }
        let requested = decode_requested(shortcuts)?;
        let decision = self.manager.bind(&app_id, requested);
        self.resolve_decision(&sender, decision).await
    }

    async fn configure_shortcuts(
        &self,
        #[zbus(header)] hdr: Header<'_>,
        app_id: String,
        _parent_window: String,
    ) -> fdo::Result<Vec<WireShortcut>> {
        let sender = verify_portal_sender(&self.conn, &hdr).await?;
        if app_id.is_empty() || app_id.len() > MAX_TEXT {
            return Err(fdo::Error::InvalidArgs("invalid app id".to_owned()));
        }
        let decision = self.manager.configure(&app_id);
        self.resolve_decision(&sender, decision).await
    }
}

/// Check whether the running compositor exposes `org.gnome.Shell.GrabAccelerators`.
async fn compositor_grabs_accelerators(conn: &Connection) -> bool {
    let xml = match dbus::call::<_, String>(
        conn,
        SHELL_NAME,
        SHELL_PATH,
        "org.freedesktop.DBus.Introspectable",
        "Introspect",
        &(),
    )
    .await
    {
        Ok(xml) => xml,
        Err(err) => {
            debug!(%err, "org.gnome.Shell introspection unavailable");
            return false;
        }
    };
    xml.contains("name=\"GrabAccelerators\"")
}

async fn try_activate_provider(conn: &Connection, manager: &Manager) -> bool {
    if !compositor_grabs_accelerators(conn).await {
        return false;
    }
    if let Err(err) = conn
        .object_server()
        .at(
            PROVIDER_PATH,
            Provider {
                conn: conn.clone(),
                manager: manager.clone(),
            },
        )
        .await
    {
        warn!(%err, "could not export GlobalShortcutsProvider");
        return false;
    }
    match conn
        .request_name_with_flags(PROVIDER_NAME, RequestNameFlags::empty())
        .await
    {
        Ok(RequestNameReply::InQueue) => {
            info!("{PROVIDER_NAME} is owned by another process; queued to take over when it exits");
            true
        }
        Ok(_) => {
            debug!("claimed {PROVIDER_NAME}");
            true
        }
        Err(err) => {
            warn!(%err, "could not claim {PROVIDER_NAME}");
            false
        }
    }
}

async fn rebind_shortcuts(conn: &Connection, app_id: &str, shortcuts: &[GlobalShortcut]) {
    let wire = encode_wire(shortcuts);
    let proxy = match Proxy::new(conn, PORTAL_NAME, REBIND_PATH, REBIND_IFACE).await {
        Ok(proxy) => proxy,
        Err(err) => {
            debug!(%err, app_id, "could not build GlobalShortcutsRebind proxy");
            return;
        }
    };
    if let Err(err) = proxy
        .call_with_flags::<_, _, ()>(
            "RebindShortcuts",
            MethodFlags::NO_AUTO_START,
            &(app_id, wire),
        )
        .await
    {
        debug!(%err, app_id, "GlobalShortcutsRebind.RebindShortcuts skipped");
    }
}

async fn handle_command(conn: &Connection, manager: &Manager, command: Command) {
    match command {
        Command::GlobalShortcutsSubmit { token, edits } => {
            manager.submit(token, edits);
        }
        Command::GlobalShortcutsCancel(token) => {
            manager.cancel(token);
        }
        Command::GlobalShortcutsSetTriggers {
            app_id,
            shortcut_id,
            triggers,
        } => {
            if let Some(updated) = manager.set_triggers(&app_id, &shortcut_id, triggers) {
                rebind_shortcuts(conn, &updated.app_id, &updated.shortcuts).await;
            }
        }
        Command::GlobalShortcutsRemoveApp(app_id) => {
            if manager.remove_app(&app_id) {
                rebind_shortcuts(conn, &app_id, &[]).await;
            }
        }
        other => debug!(?other, "not a global shortcuts command"),
    }
}

/// Serve `org.gnome.Settings.GlobalShortcutsProvider` on the session bus and
/// handle commands from the shell and Settings.
///
/// If the compositor is not yet exposing `org.gnome.Shell.GrabAccelerators` at
/// startup, keeps handling local Settings edits and watches `org.gnome.Shell`
/// name-owner changes so the provider activates automatically once niri is ready.
pub(crate) async fn run(
    conn: Connection,
    store_path: Option<PathBuf>,
    mut rx: mpsc::Receiver<Command>,
    sink: Sink,
) {
    let manager = Manager::new(store_path, sink);
    let mut active = try_activate_provider(&conn, &manager).await;
    if !active {
        info!(
            "compositor does not expose org.gnome.Shell.GrabAccelerators yet; waiting for {SHELL_NAME}"
        );
    }
    manager.set_available(active);

    let mut shell_watch = if active {
        None
    } else {
        dbus::arrivals(&conn, SHELL_NAME).await.ok()
    };

    loop {
        if active {
            let Some(command) = rx.recv().await else {
                break;
            };
            handle_command(&conn, &manager, command).await;
        } else {
            tokio::select! {
                cmd = rx.recv() => {
                    let Some(command) = cmd else {
                        break;
                    };
                    handle_command(&conn, &manager, command).await;
                }
                _ = async {
                    if let Some(stream) = shell_watch.as_mut() {
                        stream.next().await
                    } else {
                        std::future::pending().await
                    }
                } => {
                    if try_activate_provider(&conn, &manager).await {
                        active = true;
                        shell_watch = None;
                        manager.set_available(true);
                    }
                }
            }
        }
    }

    if active {
        let _ = conn.release_name(PROVIDER_NAME).await;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::Event;

    fn test_sink() -> (Sink, Arc<Mutex<Vec<GlobalShortcutsState>>>) {
        let states = Arc::new(Mutex::new(Vec::new()));
        let captured = states.clone();
        let sink = Sink::new(Arc::new(move |event| {
            if let Event::Update(Update::GlobalShortcuts(state)) = event {
                lock(&captured).push(state);
            }
        }));
        (sink, states)
    }

    #[test]
    fn accelerator_round_trips_and_special_cases() {
        assert_eq!(
            to_gnome_accelerator("Super+Shift+A").as_deref(),
            Some("<Super><Shift>A")
        );
        assert_eq!(
            to_gnome_accelerator("Mod+Ctrl+m").as_deref(),
            Some("<Super><Control>m")
        );
        assert_eq!(
            to_gnome_accelerator("Ctrl++").as_deref(),
            Some("<Control>plus")
        );
        assert_eq!(to_gnome_accelerator("+").as_deref(), Some("plus"));
        assert_eq!(to_gnome_accelerator("F5").as_deref(), Some("F5"));
        assert_eq!(
            to_gnome_accelerator("Ctrl+Shift").as_deref(),
            Some("<Control><Shift>")
        );
        assert_eq!(to_gnome_accelerator("Bogus+a"), None);

        assert_eq!(
            from_gnome_accelerator("<Control><Shift>a").as_deref(),
            Some("Ctrl+Shift+a")
        );
        // <Mod2> (NumLock) is ignored; unknown modifiers invalidate the trigger.
        assert_eq!(
            from_gnome_accelerator("<Primary><Mod2><Alt>F12").as_deref(),
            Some("Ctrl+Alt+F12")
        );
        assert_eq!(from_gnome_accelerator("<Hyper>a"), None);
        assert_eq!(from_gnome_accelerator("<Unknown>F1"), None);
        // Modifier-only accelerators are preserved (niri supports them).
        assert_eq!(
            from_gnome_accelerator("<Control><Shift>").as_deref(),
            Some("Ctrl+Shift")
        );
        assert_eq!(from_gnome_accelerator("<Super>").as_deref(), Some("Super"));
        assert_eq!(from_gnome_accelerator("<Mod2>"), None);
    }

    #[test]
    fn decode_rejects_oversized_shortcut_id_and_preserves_multiple_preferred() {
        let oversized = vec![("x".repeat(MAX_TEXT + 1), HashMap::new())];
        assert!(decode_requested(oversized).is_err());

        let mut opts = HashMap::new();
        opts.insert(
            "preferred_trigger".to_owned(),
            OwnedVariant::try_from(Variant::from(vec![
                "<Control>a".to_owned(),
                "<Alt>b".to_owned(),
            ]))
            .expect("variant"),
        );
        let decoded = decode_requested(vec![("multi".to_owned(), opts)]).expect("valid");
        assert_eq!(decoded[0].id, "multi");
        assert_eq!(decoded[0].triggers, vec!["Ctrl+a", "Alt+b"]);
    }

    #[tokio::test]
    async fn bind_prompts_for_new_and_reuses_saved_without_prompting() {
        let dir = tempfile::tempdir().expect("tempdir");
        let store = dir.path().join("global-shortcuts.json");
        let (sink, states) = test_sink();
        let mgr = Manager::new(Some(store.clone()), sink);
        mgr.set_available(true);

        let req = vec![GlobalShortcut {
            id: "mute".to_owned(),
            description: "Toggle Mute".to_owned(),
            triggers: vec!["Ctrl+Shift+M".to_owned()],
            preferred: Vec::new(),
        }];

        let (token, rx) = match mgr.bind("com.discordapp.Discord", req.clone()) {
            PromptDecision::Wait(token, rx) => (token, rx),
            PromptDecision::Ready(_) => panic!("expected prompt for new shortcut"),
        };

        {
            let guard = lock(&states);
            let last = guard.last().expect("state published");
            let prompt = last.prompt.as_ref().expect("active prompt");
            assert_eq!(prompt.token, token);
            assert_eq!(prompt.kind, GlobalShortcutPromptKind::Bind);
            assert_eq!(prompt.app_id, "com.discordapp.Discord");
        }

        mgr.submit(token, vec![("mute".to_owned(), vec!["Super+M".to_owned()])]);
        let answer = rx.await.expect("answered").expect("approved");
        assert_eq!(answer.len(), 1);
        assert_eq!(answer[0].triggers, vec!["Super+M"]);
        assert_eq!(answer[0].preferred, vec!["Ctrl+Shift+M"]);

        // Re-binding the same shortcut ID returns saved triggers without prompting.
        match mgr.bind("com.discordapp.Discord", req) {
            PromptDecision::Ready(shortcuts) => {
                assert_eq!(shortcuts[0].triggers, vec!["Super+M"]);
            }
            PromptDecision::Wait(..) => panic!("should not re-prompt for known shortcut"),
        }

        // Reloading from disk preserves saved apps.
        let reloaded = load_apps(&store);
        assert_eq!(reloaded.len(), 1);
        assert_eq!(reloaded[0].app_id, "com.discordapp.Discord");
        assert_eq!(reloaded[0].shortcuts[0].triggers, vec!["Super+M"]);
    }

    #[tokio::test]
    async fn cancel_configure_set_triggers_and_remove_app() {
        let dir = tempfile::tempdir().expect("tempdir");
        let store = dir.path().join("global-shortcuts.json");
        let (sink, _states) = test_sink();
        let mgr = Manager::new(Some(store.clone()), sink);
        mgr.set_available(true);

        let req = vec![GlobalShortcut {
            id: "ptt".to_owned(),
            description: "Push to Talk".to_owned(),
            triggers: vec!["F13".to_owned()],
            preferred: Vec::new(),
        }];
        let (token, rx) = match mgr.bind("app.obs", req.clone()) {
            PromptDecision::Wait(t, rx) => (t, rx),
            PromptDecision::Ready(_) => panic!("expected wait"),
        };
        mgr.cancel(token);
        assert_eq!(rx.await.expect("channel"), None);

        // Bind again and approve.
        let (token, rx) = match mgr.bind("app.obs", req) {
            PromptDecision::Wait(t, rx) => (t, rx),
            PromptDecision::Ready(_) => panic!("expected wait"),
        };
        mgr.submit(token, Vec::new());
        let approved = rx.await.expect("channel").expect("approved");
        assert_eq!(approved[0].triggers, vec!["F13"]);

        // Configure prompts with saved shortcuts.
        let (cfg_token, cfg_rx) = match mgr.configure("app.obs") {
            PromptDecision::Wait(t, rx) => (t, rx),
            PromptDecision::Ready(_) => panic!("expected configure prompt"),
        };
        mgr.submit(
            cfg_token,
            vec![("ptt".to_owned(), vec!["Alt+P".to_owned()])],
        );
        let configured = cfg_rx.await.expect("channel").expect("configured");
        assert_eq!(configured[0].triggers, vec!["Alt+P"]);

        // Direct edit & removal.
        let updated = mgr
            .set_triggers("app.obs", "ptt", vec!["Ctrl+P".to_owned()])
            .expect("updated");
        assert_eq!(updated.shortcuts[0].triggers, vec!["Ctrl+P"]);
        assert!(mgr.remove_app("app.obs"));
        assert!(load_apps(&store).is_empty());
    }
}
