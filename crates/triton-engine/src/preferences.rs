//! Desktop preferences shared by every window. Keep defaults usable without a portal.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum ColorPreference {
    #[default]
    System,
    Dark,
    Light,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WindowButton {
    Minimize,
    Maximize,
    Close,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ButtonLayout {
    pub left: [Option<WindowButton>; 3],
    pub right: [Option<WindowButton>; 3],
}

impl Default for ButtonLayout {
    fn default() -> Self {
        use WindowButton::*;
        Self {
            left: [None; 3],
            right: [Some(Minimize), Some(Maximize), Some(Close)],
        }
    }
}

impl ButtonLayout {
    /// Parse the desktop's colon-separated left and right titlebar groups.
    pub fn parse(value: &str) -> Option<Self> {
        let (left, right) = value.split_once(':')?;
        if right.contains(':') {
            return None;
        }
        let mut seen = [false; 3];
        let mut group = |text: &str| {
            let mut buttons = [None; 3];
            for (slot, button) in buttons.iter_mut().zip(text.split(',').filter_map(|name| {
                let button = match name.trim() {
                    "minimize" => WindowButton::Minimize,
                    "maximize" => WindowButton::Maximize,
                    "close" => WindowButton::Close,
                    _ => return None,
                };
                (!std::mem::replace(&mut seen[button as usize], true)).then_some(button)
            })) {
                *slot = Some(button);
            }
            buttons
        };
        Some(Self {
            left: group(left),
            right: group(right),
        })
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct DesktopPreferences {
    pub accent: Option<[u8; 3]>,
    pub high_contrast: bool,
    pub text_scale_percent: Option<u16>,
    pub font: Option<std::sync::Arc<str>>,
    pub monospace: Option<std::sync::Arc<str>>,
    pub color: ColorPreference,
    pub reduced_motion: bool,
    pub buttons: ButtonLayout,
}

#[cfg(feature = "portal")]
pub(crate) mod portal {
    use super::*;
    use futures_util::StreamExt;
    use std::collections::HashMap;
    use zbus::{OwnedVariant, Variant};
    const APPEARANCE: &str = "org.freedesktop.appearance";
    const WM: &str = "org.gnome.desktop.wm.preferences";
    const INTERFACE: &str = "org.gnome.desktop.interface";

    #[derive(Default)]
    struct Settings {
        prefs: DesktopPreferences,
        motion: Option<bool>,
        animations: Option<bool>,
    }

    impl Settings {
        fn update(&mut self, namespace: &str, key: &str, value: &Variant<'_>) {
            match (namespace, key) {
                (APPEARANCE, "accent-color") => {
                    if let Ok((r, g, b)) = <(f64, f64, f64)>::try_from(value.clone()) {
                        self.prefs.accent = [r, g, b]
                            .iter()
                            .all(|x| (0.0..=1.0).contains(x))
                            .then(|| [r, g, b].map(|x| (x * 255.).round() as u8));
                    }
                }
                (APPEARANCE, "contrast") => {
                    self.prefs.high_contrast = u32::try_from(value) == Ok(1)
                }
                (INTERFACE, "text-scaling-factor") => {
                    if let Ok(v) = f64::try_from(value)
                        && v.is_finite()
                        && v > 0.
                    {
                        self.prefs.text_scale_percent =
                            Some((v.clamp(0.5, 4.) * 100.).round() as u16);
                    }
                }
                (INTERFACE, "font-name" | "monospace-font-name") => {
                    if let Ok(name) = <&str>::try_from(value) {
                        let name = name.trim();
                        let family = name
                            .rsplit_once(' ')
                            .filter(|(_, n)| n.parse::<f32>().is_ok())
                            .map_or(name, |(f, _)| f);
                        let family = (!family.is_empty()).then(|| family.into());
                        if key == "font-name" {
                            self.prefs.font = family;
                        } else {
                            self.prefs.monospace = family;
                        }
                    }
                }
                (APPEARANCE, "color-scheme") => {
                    self.prefs.color = match u32::try_from(value) {
                        Ok(1) => ColorPreference::Dark,
                        Ok(2) => ColorPreference::Light,
                        Ok(0) => ColorPreference::System,
                        _ => return,
                    }
                }
                (APPEARANCE, "reduced-motion") => match u32::try_from(value) {
                    Ok(0) => self.motion = None,
                    Ok(1) => self.motion = Some(true),
                    _ => return,
                },
                (INTERFACE, "enable-animations") => self.animations = bool::try_from(value).ok(),
                (WM, "button-layout") => {
                    if let Ok(raw) = <&str>::try_from(value)
                        && let Some(buttons) = ButtonLayout::parse(raw)
                    {
                        self.prefs.buttons = buttons;
                    }
                }
                _ => return,
            }
            self.prefs.reduced_motion = self.motion.unwrap_or(self.animations == Some(false));
        }
    }

    async fn watch(tx: crate::EventSender<DesktopPreferences>) -> zbus::Result<()> {
        let conn = zbus::Connection::session().await?;
        let proxy = zbus::Proxy::new(
            &conn,
            "org.freedesktop.portal.Desktop",
            "/org/freedesktop/portal/desktop",
            "org.freedesktop.portal.Settings",
        )
        .await?;
        let mut changes = proxy.receive_signal("SettingChanged").await?;
        let mut settings = Settings::default();
        type Snapshot = HashMap<String, HashMap<String, OwnedVariant>>;
        let namespaces = vec![APPEARANCE, WM, INTERFACE];
        let snapshot: Snapshot = proxy.call("ReadAll", &(namespaces,)).await?;
        for (namespace, values) in snapshot {
            for (key, value) in values {
                settings.update(&namespace, &key, &Variant::from(value));
            }
        }
        let mut last = DesktopPreferences::default();
        loop {
            if settings.prefs != last {
                last = settings.prefs.clone();
                if tx.send(last.clone()).is_err() {
                    break;
                }
            }
            let Some(change) = changes.next().await else {
                break;
            };
            if let Ok((namespace, key, value)) = change
                .body()
                .deserialize::<(String, String, OwnedVariant)>()
            {
                settings.update(&namespace, &key, &Variant::from(value));
            }
        }
        Ok(())
    }

    pub(crate) fn start(
        tx: crate::EventSender<DesktopPreferences>,
    ) -> std::io::Result<tokio::sync::oneshot::Sender<()>> {
        let (stop, done) = tokio::sync::oneshot::channel();
        std::thread::Builder::new()
            .name("desktop-settings".into())
            .spawn(move || {
                let Ok(rt) = tokio::runtime::Builder::new_current_thread()
                    .enable_all()
                    .build()
                else {
                    return;
                };
                rt.block_on(async {
                    tokio::select! {
                        _ = done => (),
                        result = watch(tx) => if let Err(err) = result {
                            tracing::debug!(%err,"desktop settings unavailable");
                        }
                    }
                });
            })?;
        Ok(stop)
    }

    #[test]
    fn appearance_decodes_host_preferences() {
        let mut s = Settings::default();
        s.update(APPEARANCE, "accent-color", &Variant::from((0.0, 0.5, 1.0)));
        assert_eq!(s.prefs.accent, Some([0, 128, 255]));
        s.update(APPEARANCE, "accent-color", &Variant::from((-1., -1., -1.)));
        assert_eq!(s.prefs.accent, None);
        s.update(INTERFACE, "font-name", &Variant::from("Noto Sans 11"));
        assert_eq!(s.prefs.font.as_deref(), Some("Noto Sans"));
        s.update(INTERFACE, "text-scaling-factor", &Variant::from(1.25));
        assert_eq!(s.prefs.text_scale_percent, Some(125));
        s.update(APPEARANCE, "contrast", &Variant::from(1u32));
        assert!(s.prefs.high_contrast);
    }

    #[test]
    fn live_changes_and_reset() {
        let mut s = Settings::default();
        s.update(APPEARANCE, "color-scheme", &Variant::from(2u32));
        assert_eq!(s.prefs.color, ColorPreference::Light);
        s.update(APPEARANCE, "color-scheme", &Variant::from(0u32));
        s.update(APPEARANCE, "reduced-motion", &Variant::from(1u32));
        s.update(INTERFACE, "enable-animations", &Variant::from(true));
        assert!(s.prefs.reduced_motion);
        s.update(APPEARANCE, "reduced-motion", &Variant::from(0u32));
        assert_eq!(s.prefs, DesktopPreferences::default());
        s.update(
            WM,
            "button-layout",
            &Variant::from("close,close:appmenu,maximize,close"),
        );
        assert_eq!(
            s.prefs.buttons.left,
            [Some(WindowButton::Close), None, None]
        );
        assert_eq!(
            s.prefs.buttons.right,
            [Some(WindowButton::Maximize), None, None]
        );
    }
}

#[test]
fn font_scaling_updates_measurement_without_scaling_symbols() {
    let mut engine = crate::TextEngine::embedded_only();
    let spec = crate::FontSpec::ui(14.);
    let icon = crate::FontSpec {
        family: "Triton Symbols",
        ..spec
    };
    let measure = |engine: &mut crate::TextEngine, spec: &crate::FontSpec| {
        engine.measure("Test", spec, None).height
    };
    let before = measure(&mut engine, &spec);
    let glyph = measure(&mut engine, &icon);
    engine.set_desktop_fonts(&DesktopPreferences {
        text_scale_percent: Some(150),
        ..Default::default()
    });
    assert!(measure(&mut engine, &spec) > before * 1.4);
    assert_eq!(measure(&mut engine, &icon), glyph);
}
