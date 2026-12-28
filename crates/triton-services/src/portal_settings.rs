//! Read and watch `org.freedesktop.portal.Settings` on the session bus so
//! Triton stays in sync with the desktop's clock format, color scheme, and
//! reduced-motion preferences.

use futures_util::StreamExt;
use tracing::debug;
use zbus::{Connection, OwnedVariant, Proxy, Variant};

use crate::model::{Event, PortalColorScheme, PortalSetting};
use crate::runtime::Sink;

const BUS: &str = "org.freedesktop.portal.Desktop";
const PATH: &str = "/org/freedesktop/portal/desktop";
const IFACE: &str = "org.freedesktop.portal.Settings";

const APPEARANCE_NS: &str = "org.freedesktop.appearance";
const GNOME_INTERFACE_NS: &str = "org.gnome.desktop.interface";

/// Peel any nested `Variant::Variant` wrappers (`Read` returns `v(v)` while
/// `ReadOne` and `SettingChanged` return `v`).
fn unwrap_value<'a>(mut value: &'a Variant<'a>) -> &'a Variant<'a> {
    while let Variant::Variant(inner) = value {
        value = inner;
    }
    value
}

fn decode_setting(namespace: &str, key: &str, value: &Variant<'_>) -> Option<PortalSetting> {
    let inner = unwrap_value(value);
    match (namespace, key) {
        (GNOME_INTERFACE_NS, "clock-format") => {
            let text = <&str>::try_from(inner).ok()?;
            match text {
                "12h" => Some(PortalSetting::ClockFormat(true)),
                "24h" => Some(PortalSetting::ClockFormat(false)),
                _ => None,
            }
        }
        (APPEARANCE_NS, "color-scheme") => {
            let code = u32::try_from(inner).ok()?;
            Some(PortalSetting::ColorScheme(match code {
                1 => PortalColorScheme::Dark,
                2 => PortalColorScheme::Light,
                _ => return None,
            }))
        }
        (APPEARANCE_NS, "reduced-motion") => {
            let code = u32::try_from(inner).ok()?;
            Some(PortalSetting::ReducedMotion(code == 1))
        }
        (GNOME_INTERFACE_NS, "enable-animations") => {
            let enabled = bool::try_from(inner).ok()?;
            Some(PortalSetting::ReducedMotion(!enabled))
        }
        _ => None,
    }
}

async fn read_one(proxy: &Proxy<'_>, namespace: &str, key: &str) -> Option<OwnedVariant> {
    if let Ok(val) = proxy
        .call::<_, _, OwnedVariant>("ReadOne", &(namespace, key))
        .await
    {
        return Some(val);
    }
    proxy
        .call::<_, _, OwnedVariant>("Read", &(namespace, key))
        .await
        .ok()
}

/// Read initial portal settings and watch `SettingChanged` until the session
/// bus closes.
pub(crate) async fn run(conn: Connection, sink: Sink) {
    let Ok(proxy) = Proxy::new(&conn, BUS, PATH, IFACE).await else {
        return;
    };

    // Subscribe before reading initial values so no change is missed in between.
    let mut signals = match proxy.receive_signal("SettingChanged").await {
        Ok(stream) => stream,
        Err(err) => {
            debug!(%err, "org.freedesktop.portal.Settings unavailable");
            return;
        }
    };

    let mut has_reduced_motion = false;
    for (namespace, key) in [
        (GNOME_INTERFACE_NS, "clock-format"),
        (APPEARANCE_NS, "color-scheme"),
        (APPEARANCE_NS, "reduced-motion"),
        (GNOME_INTERFACE_NS, "enable-animations"),
    ] {
        if key == "enable-animations" && has_reduced_motion {
            continue;
        }
        if let Some(val) = read_one(&proxy, namespace, key).await
            && let Some(setting) = decode_setting(namespace, key, &Variant::from(val))
        {
            has_reduced_motion |= key == "reduced-motion";
            sink.event(Event::PortalSetting(setting));
        }
    }

    while let Some(signal) = signals.next().await {
        let Ok((namespace, key, value)) = signal
            .body()
            .deserialize::<(String, String, OwnedVariant)>()
        else {
            continue;
        };
        // Some portals expose both settings. Once the standard key is
        // available, legacy animation changes must not override it.
        if has_reduced_motion && key == "enable-animations" {
            continue;
        }
        if let Some(setting) = decode_setting(&namespace, &key, &Variant::from(value)) {
            has_reduced_motion |= key == "reduced-motion";
            sink.event(Event::PortalSetting(setting));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn decodes_clock_format_color_scheme_and_reduced_motion() {
        assert_eq!(
            decode_setting(GNOME_INTERFACE_NS, "clock-format", &Variant::from("12h")),
            Some(PortalSetting::ClockFormat(true))
        );
        assert_eq!(
            decode_setting(GNOME_INTERFACE_NS, "clock-format", &Variant::from("24h")),
            Some(PortalSetting::ClockFormat(false))
        );
        assert_eq!(
            decode_setting(APPEARANCE_NS, "color-scheme", &Variant::from(1u32)),
            Some(PortalSetting::ColorScheme(PortalColorScheme::Dark))
        );
        assert_eq!(
            decode_setting(APPEARANCE_NS, "reduced-motion", &Variant::from(1u32)),
            Some(PortalSetting::ReducedMotion(true))
        );
        assert_eq!(
            decode_setting(
                GNOME_INTERFACE_NS,
                "enable-animations",
                &Variant::from(false)
            ),
            Some(PortalSetting::ReducedMotion(true))
        );
    }

    #[test]
    fn unwraps_nested_variant_from_legacy_read() {
        let nested = Variant::Variant(Box::new(Variant::from("12h")));
        assert_eq!(
            decode_setting(GNOME_INTERFACE_NS, "clock-format", &nested),
            Some(PortalSetting::ClockFormat(true))
        );
    }
}
