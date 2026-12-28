//! End-to-end integration tests for `org.freedesktop.portal.Settings`,
//! `org.freedesktop.portal.OpenURI`, and `org.freedesktop.Application` over a
//! real private `dbus-daemon`.

use std::collections::HashMap;
use std::sync::mpsc;

use triton_services::{Command, Event, PortalColorScheme, PortalSetting};
use zbus::object_server::SignalEmitter;
use zbus::{Fd, OwnedObjectPath, OwnedVariant, Variant, interface};

use crate::common::{Bus, WAIT, start};

struct FakeSettings;

#[interface(name = "org.freedesktop.portal.Settings")]
impl FakeSettings {
    fn read_one(&self, namespace: &str, key: &str) -> zbus::fdo::Result<OwnedVariant> {
        let val = match (namespace, key) {
            ("org.gnome.desktop.interface", "clock-format") => Variant::from("12h"),
            ("org.freedesktop.appearance", "color-scheme") => Variant::from(1u32),
            ("org.freedesktop.appearance", "reduced-motion") => Variant::from(1u32),
            _ => {
                return Err(zbus::fdo::Error::Failed("not found".into()));
            }
        };
        val.try_to_owned()
            .map_err(|e| zbus::fdo::Error::Failed(e.to_string()))
    }

    #[zbus(signal)]
    async fn setting_changed(
        emitter: &SignalEmitter<'_>,
        namespace: &str,
        key: &str,
        value: Variant<'_>,
    ) -> zbus::Result<()>;
}

struct FakeOpenUri {
    calls: mpsc::Sender<String>,
}

#[interface(name = "org.freedesktop.portal.OpenURI")]
impl FakeOpenUri {
    #[zbus(name = "OpenURI")]
    fn open_uri(
        &self,
        _parent: &str,
        uri: &str,
        _opts: HashMap<String, OwnedVariant>,
    ) -> zbus::fdo::Result<OwnedObjectPath> {
        let _ = self.calls.send(format!("uri:{uri}"));
        Ok(
            OwnedObjectPath::try_from("/org/freedesktop/portal/desktop/request/1/uri")
                .expect("uri path"),
        )
    }

    fn open_directory(
        &self,
        _parent: &str,
        _fd: Fd<'_>,
        _opts: HashMap<String, OwnedVariant>,
    ) -> zbus::fdo::Result<OwnedObjectPath> {
        let _ = self.calls.send("dir".to_owned());
        Ok(
            OwnedObjectPath::try_from("/org/freedesktop/portal/desktop/request/1/dir")
                .expect("dir path"),
        )
    }

    fn open_file(
        &self,
        _parent: &str,
        _fd: Fd<'_>,
        _opts: HashMap<String, OwnedVariant>,
    ) -> zbus::fdo::Result<OwnedObjectPath> {
        let _ = self.calls.send("file".to_owned());
        Ok(
            OwnedObjectPath::try_from("/org/freedesktop/portal/desktop/request/1/file")
                .expect("file path"),
        )
    }
}

struct FakeApp {
    calls: mpsc::Sender<String>,
}

#[interface(name = "org.freedesktop.Application")]
impl FakeApp {
    fn activate(&self, platform_data: HashMap<String, OwnedVariant>) {
        let token = platform_data
            .get("activation-token")
            .and_then(|v| String::try_from(v.clone()).ok())
            .unwrap_or_default();
        let _ = self.calls.send(format!("activate:{token}"));
    }

    fn activate_action(
        &self,
        action: &str,
        _params: Vec<OwnedVariant>,
        _platform_data: HashMap<String, OwnedVariant>,
    ) {
        let _ = self.calls.send(format!("action:{action}"));
    }
}

#[test]
fn portal_settings_open_uri_and_dbus_app_activation_work_end_to_end() {
    let Some(bus) = Bus::start() else { return };
    let rt = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(1)
        .enable_all()
        .build()
        .expect("runtime");

    let (open_tx, open_rx) = mpsc::channel();
    let (app_tx, app_rx) = mpsc::channel();

    let conn = rt.block_on(async {
        zbus::connection::Builder::address(bus.address.as_str())
            .name("org.freedesktop.portal.Desktop")
            .name("org.example.DemoApp")
            .serve_at("/org/freedesktop/portal/desktop", FakeSettings)
            .serve_at(
                "/org/freedesktop/portal/desktop",
                FakeOpenUri { calls: open_tx },
            )
            .serve_at("/org/example/DemoApp", FakeApp { calls: app_tx })
            .build()
            .await
            .expect("connect")
    });

    let (handle, mut events) = start(bus.config());

    // 1. Initial ReadOne from org.freedesktop.portal.Settings
    events.until_event("initial clock-format", |ev| {
        *ev == Event::PortalSetting(PortalSetting::ClockFormat(true))
    });
    events.until_event("initial color-scheme", |ev| {
        *ev == Event::PortalSetting(PortalSetting::ColorScheme(PortalColorScheme::Dark))
    });
    events.until_event("initial reduced-motion", |ev| {
        *ev == Event::PortalSetting(PortalSetting::ReducedMotion(true))
    });

    // 2. Live SettingChanged signal (24h clock format)
    rt.block_on(async {
        let iface_ref = conn
            .object_server()
            .interface::<_, FakeSettings>("/org/freedesktop/portal/desktop")
            .await
            .expect("iface");
        FakeSettings::setting_changed(
            iface_ref.signal_emitter(),
            "org.gnome.desktop.interface",
            "enable-animations",
            Variant::from(true),
        )
        .await
        .expect("emit legacy setting");
        FakeSettings::setting_changed(
            iface_ref.signal_emitter(),
            "org.gnome.desktop.interface",
            "clock-format",
            Variant::from("24h"),
        )
        .await
        .expect("emit");
    });

    events.until_event("live clock-format SettingChanged received", |ev| {
        assert_ne!(
            *ev,
            Event::PortalSetting(PortalSetting::ReducedMotion(false))
        );
        *ev == Event::PortalSetting(PortalSetting::ClockFormat(false))
    });

    // 3. org.freedesktop.portal.OpenURI for URI, directory, and file
    let dir = tempfile::tempdir().expect("tempdir");
    let file = dir.path().join("shot.png");
    std::fs::write(&file, b"png").expect("write");

    handle.send(Command::OpenPath("https://example.com".to_owned()));
    handle.send(Command::RevealFile(file.clone()));
    handle.send(Command::OpenPath(file.display().to_string()));

    let mut opened = vec![
        open_rx.recv_timeout(WAIT).expect("open 1"),
        open_rx.recv_timeout(WAIT).expect("open 2"),
        open_rx.recv_timeout(WAIT).expect("open 3"),
    ];
    opened.sort();
    assert_eq!(opened, ["dir", "file", "uri:https://example.com"]);

    // 4. Direct org.freedesktop.Application activation (no gapplication CLI)
    handle.send(Command::ActivateApp {
        id: "org.example.DemoApp".to_owned(),
        action: None,
        activation_token: Some("tok-live-42".to_owned()),
    });
    handle.send(Command::ActivateApp {
        id: "org.example.DemoApp".to_owned(),
        action: Some("new-window".to_owned()),
        activation_token: None,
    });

    let mut activated = vec![
        app_rx.recv_timeout(WAIT).expect("activate 1"),
        app_rx.recv_timeout(WAIT).expect("activate 2"),
    ];
    activated.sort();
    assert_eq!(activated, ["action:new-window", "activate:tok-live-42"]);
}
