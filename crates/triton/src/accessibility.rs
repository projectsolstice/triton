//! The Accessibility page's settings, kept where GNOME keeps them so that
//! applications follow: high contrast, large text, scrollbars, the text
//! cursor, the double-click delay, and the screen reader (GNOME
//! `panels/universal-access/`). Activating windows on hover is niri's
//! `focus-follows-mouse`, kept with the input settings.

/// What GNOME's settings hold.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct A11y {
    pub high_contrast: bool,
    /// Text a quarter bigger, as GNOME's Large Text.
    pub large_text: bool,
    /// Scrollbars always shown rather than over the content.
    pub scrollbars: bool,
    pub cursor_blink: bool,
    /// Milliseconds.
    pub double_click: u32,
    pub screen_reader: bool,
    /// Orca is installed.
    pub has_orca: bool,
}

impl Default for A11y {
    fn default() -> Self {
        Self {
            high_contrast: false,
            large_text: false,
            scrollbars: false,
            cursor_blink: true,
            double_click: 400,
            screen_reader: false,
            has_orca: false,
        }
    }
}

/// The double-click delays offered, in milliseconds.
pub const DOUBLE_CLICKS: [u32; 4] = [250, 400, 600, 900];

const LARGE_TEXT: f64 = 1.25;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Change {
    HighContrast(bool),
    LargeText(bool),
    Scrollbars(bool),
    CursorBlink(bool),
    DoubleClick(u32),
    ScreenReader(bool),
}

impl A11y {
    #[must_use]
    pub const fn with(mut self, change: Change) -> Self {
        match change {
            Change::HighContrast(on) => self.high_contrast = on,
            Change::LargeText(on) => self.large_text = on,
            Change::Scrollbars(on) => self.scrollbars = on,
            Change::CursorBlink(on) => self.cursor_blink = on,
            Change::DoubleClick(ms) => self.double_click = ms,
            Change::ScreenReader(on) => self.screen_reader = on,
        }
        self
    }

    /// Read GNOME's settings. Blocking: call it off the UI thread.
    /// Batches reads via `gsettings list-recursively` per schema instead of
    /// spawning one subprocess per key.
    #[expect(
        clippy::disallowed_methods,
        reason = "called off the UI thread when the Accessibility page opens"
    )]
    pub fn read() -> Self {
        let held = Self::default();
        let list = |schema: &str| -> std::collections::HashMap<String, String> {
            let out = std::process::Command::new("gsettings")
                .args(["list-recursively", schema])
                .stdin(std::process::Stdio::null())
                .stderr(std::process::Stdio::null())
                .output()
                .ok()
                .filter(|o| o.status.success());
            let mut map = std::collections::HashMap::new();
            if let Some(o) = out {
                for line in String::from_utf8_lossy(&o.stdout).lines() {
                    let mut parts = line.splitn(3, ' ');
                    if let (Some(_s), Some(k), Some(v)) = (parts.next(), parts.next(), parts.next())
                    {
                        map.insert(k.to_owned(), v.trim().to_owned());
                    }
                }
            }
            map
        };
        let iface = list(INTERFACE);
        let iface_a11y = list(INTERFACE_A11Y);
        let mouse = list(MOUSE);
        let apps = list(APPLICATIONS);
        let flag = |map: &std::collections::HashMap<String, String>, key: &str, default: bool| {
            map.get(key).map_or(default, |v| v == "true")
        };
        Self {
            high_contrast: flag(&iface_a11y, "high-contrast", held.high_contrast),
            large_text: iface
                .get("text-scaling-factor")
                .and_then(|v| v.parse::<f64>().ok())
                .is_some_and(|f| f > 1.0),
            scrollbars: !flag(&iface, "overlay-scrolling", !held.scrollbars),
            cursor_blink: flag(&iface, "cursor-blink", held.cursor_blink),
            double_click: mouse
                .get("double-click")
                .and_then(|v| v.trim_start_matches("int32 ").parse().ok())
                .unwrap_or(held.double_click),
            screen_reader: flag(&apps, "screen-reader-enabled", held.screen_reader),
            has_orca: std::env::var_os("PATH").is_some_and(|path| {
                std::env::split_paths(&path).any(|dir| dir.join("orca").is_file())
            }),
        }
    }
}

pub const INTERFACE: &str = "org.gnome.desktop.interface";
const INTERFACE_A11Y: &str = "org.gnome.desktop.a11y.interface";
const MOUSE: &str = "org.gnome.desktop.peripherals.mouse";
const APPLICATIONS: &str = "org.gnome.desktop.a11y.applications";

/// The schema, key and value `change` writes.
pub fn setting(change: Change) -> (&'static str, &'static str, String) {
    match change {
        Change::HighContrast(on) => (INTERFACE_A11Y, "high-contrast", on.to_string()),
        Change::LargeText(on) => (
            INTERFACE,
            "text-scaling-factor",
            if on { LARGE_TEXT } else { 1.0 }.to_string(),
        ),
        Change::Scrollbars(on) => (INTERFACE, "overlay-scrolling", (!on).to_string()),
        Change::CursorBlink(on) => (INTERFACE, "cursor-blink", on.to_string()),
        Change::DoubleClick(ms) => (MOUSE, "double-click", ms.to_string()),
        Change::ScreenReader(on) => (APPLICATIONS, "screen-reader-enabled", on.to_string()),
    }
}

/// Start the screen reader. Orca follows its key and quits by itself.
pub fn screen_reader() {
    crate::util::run::detached("triton-orca", "orca", ["--replace"]);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn changes_land_in_gnomes_keys() {
        assert_eq!(
            setting(Change::LargeText(true)),
            (INTERFACE, "text-scaling-factor", "1.25".to_owned())
        );
        assert_eq!(
            setting(Change::Scrollbars(true)).2,
            "false",
            "always shown is overlay scrolling off"
        );
        let a11y = A11y::default().with(Change::DoubleClick(600));
        assert_eq!(a11y.double_click, 600);
    }
}
