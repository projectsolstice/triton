//! What the shell asks of the desktop around it: GNOME's settings, event
//! sounds, opening files, and the locale's units. The shell decides what
//! and when; this does it, off the UI thread.

use std::collections::HashMap;
use std::fs::File;
use std::path::PathBuf;
use std::process::Stdio;

use tokio::sync::mpsc;
use tracing::{debug, warn};
use triton_portal::Target;
use zbus::{Connection, Proxy, Variant};

use crate::model::{Command, Event};
use crate::runtime::Sink;
use crate::{gsettings, sounds};

const APP_IFACE: &str = "org.freedesktop.Application";

fn is_uri(target: &str) -> bool {
    target.contains("://") || target.starts_with("mailto:")
}

/// Convert a desktop app id (`org.gnome.Nautilus`) to its D-Bus object path
/// (`/org/gnome/Nautilus`) per the Desktop Entry specification.
fn app_object_path(id: &str) -> String {
    let mut path = String::with_capacity(id.len() + 1);
    path.push('/');
    for ch in id.chars() {
        match ch {
            '.' => path.push('/'),
            '-' => path.push('_'),
            c => path.push(c),
        }
    }
    path
}

async fn session_conn(address: Option<&str>) -> zbus::Result<Connection> {
    match address {
        Some(addr) => zbus::connection::Builder::address(addr).build().await,
        None => Connection::session().await,
    }
}

enum Open {
    Path(String),
    Reveal(PathBuf),
}

async fn open_via_portal(request: &Open, session_bus: Option<&str>) -> zbus::Result<()> {
    let conn = session_conn(session_bus).await?;
    let file;
    let target = match request {
        Open::Path(uri) if is_uri(uri) => Target::Uri(uri),
        Open::Path(path) => {
            file = File::open(path)?;
            Target::File(&file)
        }
        Open::Reveal(path) => {
            file = File::open(path)?;
            Target::Reveal(&file)
        }
    };
    triton_portal::open(&conn, target, "", HashMap::new()).await?;
    Ok(())
}

async fn open_path(request: Open, session_bus: Option<String>) {
    if let Err(err) = open_via_portal(&request, session_bus.as_deref()).await {
        let target = match request {
            Open::Path(path) => PathBuf::from(path),
            Open::Reveal(mut path) => {
                path.pop();
                path
            }
        };
        debug!(%err, ?target, "OpenURI portal unavailable; falling back to xdg-open");
        let opened = tokio::process::Command::new("xdg-open")
            .arg(&target)
            .stdin(Stdio::null())
            .spawn();
        match opened {
            Ok(mut child) => {
                let _ = child.wait().await;
            }
            Err(err) => warn!(%err, ?target, "cannot open"),
        }
    }
}

async fn activate_app(
    id: String,
    action: Option<String>,
    activation_token: Option<String>,
    session_bus: Option<String>,
) {
    let result: zbus::Result<()> = async {
        let conn = session_conn(session_bus.as_deref()).await?;
        let path = app_object_path(&id);
        let proxy = Proxy::new(&conn, id.as_str(), path.as_str(), APP_IFACE).await?;
        let mut platform_data: HashMap<&str, Variant<'_>> = HashMap::new();
        if let Some(token) = activation_token.as_deref() {
            platform_data.insert("desktop-startup-id", Variant::from(token));
            platform_data.insert("activation-token", Variant::from(token));
        }
        if let Some(action) = action.as_deref() {
            let params: Vec<Variant<'_>> = Vec::new();
            proxy
                .call::<_, _, ()>("ActivateAction", &(action, params, platform_data))
                .await?;
        } else {
            proxy
                .call::<_, _, ()>("Activate", &(platform_data,))
                .await?;
        }
        Ok(())
    }
    .await;
    if let Err(err) = result {
        debug!(%err, id, ?action, "org.freedesktop.Application activation failed; falling back to gapplication");
        let mut cmd = tokio::process::Command::new("gapplication");
        if let Some(action) = action {
            cmd.args(["action", &id, &action]);
        } else {
            cmd.args(["launch", &id]);
        }
        if let Some(token) = activation_token {
            cmd.env("XDG_ACTIVATION_TOKEN", token);
        }
        match cmd.stdin(Stdio::null()).spawn() {
            Ok(mut child) => {
                let _ = child.wait().await;
            }
            Err(err) => warn!(%err, id, "cannot activate application"),
        }
    }
}

/// Triton's metric/US units choice follows the territory of the formats
/// locale. Honor the category override even when the UI language differs.
fn imperial(locale: Option<&str>) -> bool {
    let session;
    let code = if let Some(code) = locale.filter(|s| !s.is_empty()) {
        code
    } else {
        session = ["LC_ALL", "LC_MEASUREMENT", "LANG"]
            .into_iter()
            .filter_map(|key| std::env::var(key).ok())
            .find(|v| !v.is_empty());
        session.as_deref().unwrap_or("C")
    };
    uses_us_units(code)
}

fn uses_us_units(code: &str) -> bool {
    code.split(['.', '@'])
        .next()
        .unwrap_or_default()
        .split(['_', '-'])
        .skip(1)
        .find(|part| part.len() == 2 || part.len() == 3 && part.bytes().all(|b| b.is_ascii_digit()))
        .is_some_and(|region| region.eq_ignore_ascii_case("US") || region == "840")
}

#[test]
fn units_follow_territory_instead_of_language() {
    for code in ["en_US.UTF-8", "es_US.utf8", "yi_US@foo", "en-Latn-US"] {
        assert!(uses_us_units(code));
    }
    for code in [
        "C",
        "POSIX",
        "en_GB.UTF-8",
        "en_IE",
        "de_DE",
        "es_PR",
        "en_GB@US",
    ] {
        assert!(!uses_us_units(code));
    }
}

pub(crate) async fn run(
    session_bus: Option<String>,
    mut commands: mpsc::Receiver<Command>,
    sink: Sink,
) {
    while let Some(command) = commands.recv().await {
        match command {
            // In order: a later value of a key wins.
            Command::SetDesktopSetting { schema, key, value } => {
                if let Err(err) = gsettings::set(&schema, &key, &value).await {
                    let msg = err.to_string();
                    if msg.contains("No such key") || msg.contains("No such schema") {
                        debug!(%err, schema, key, "desktop setting schema/key unavailable");
                    } else {
                        warn!(%err, schema, key, "cannot change a desktop setting");
                    }
                }
            }
            Command::PlaySound { sound, volume } => {
                tokio::spawn(sounds::play(sound, volume));
            }
            Command::OpenPath(path) => {
                tokio::spawn(open_path(Open::Path(path), session_bus.clone()));
            }
            Command::RevealFile(path) => {
                tokio::spawn(open_path(Open::Reveal(path), session_bus.clone()));
            }
            Command::ActivateApp {
                id,
                action,
                activation_token,
            } => {
                tokio::spawn(activate_app(
                    id,
                    action,
                    activation_token,
                    session_bus.clone(),
                ));
            }
            Command::ReadMeasurement(locale) => {
                sink.event(Event::Imperial(imperial(locale.as_deref())));
            }
            other => debug!(?other, "not a desktop command"),
        }
    }
}
