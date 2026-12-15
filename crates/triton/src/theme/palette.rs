//! Semantic palette export for whole-stack theming: writes
//! `$XDG_STATE_HOME/triton/palette.json` whenever the active scheme changes so
//! terminals, editors, prompts, and scripts can share Triton's live colours
//! without re-extracting from the wallpaper.

use std::path::{Path, PathBuf};

use serde::Serialize;
use triton_design::color::{Scheme, Variant};

use super::pipeline::hex6;
use super::terminal;
use crate::util::fs_util;

const FILE_NAME: &str = "palette.json";

#[derive(Serialize)]
struct PaletteExport {
    variant: &'static str,
    scheme: SchemeColors,
    terminal: TerminalColors,
}

#[derive(Serialize)]
struct SchemeColors {
    primary: String,
    on_primary: String,
    primary_container: String,
    on_primary_container: String,
    secondary: String,
    on_secondary: String,
    secondary_container: String,
    on_secondary_container: String,
    tertiary: String,
    on_tertiary: String,
    tertiary_container: String,
    on_tertiary_container: String,
    error: String,
    on_error: String,
    error_container: String,
    on_error_container: String,
    surface: String,
    surface_container_lowest: String,
    surface_container_low: String,
    surface_container: String,
    surface_container_high: String,
    surface_container_highest: String,
    on_surface: String,
    on_surface_variant: String,
    outline: String,
    outline_variant: String,
    signal_warn: String,
    signal_info: String,
}

#[derive(Serialize)]
struct TerminalColors {
    background: String,
    foreground: String,
    cursor: String,
    selection_background: String,
    selection_foreground: String,
    palette: Vec<String>,
}

/// Render the active [`Scheme`] and [`Variant`] as pretty-printed semantic JSON.
pub(crate) fn render(scheme: &Scheme, variant: Variant) -> String {
    let ansi = terminal::palette(scheme, variant)
        .into_iter()
        .map(hex6)
        .collect();
    let export = PaletteExport {
        variant: match variant {
            Variant::Dark => "dark",
            Variant::Light => "light",
        },
        scheme: SchemeColors {
            primary: hex6(scheme.primary),
            on_primary: hex6(scheme.on_primary),
            primary_container: hex6(scheme.primary_container),
            on_primary_container: hex6(scheme.on_primary_container),
            secondary: hex6(scheme.secondary),
            on_secondary: hex6(scheme.on_secondary),
            secondary_container: hex6(scheme.secondary_container),
            on_secondary_container: hex6(scheme.on_secondary_container),
            tertiary: hex6(scheme.tertiary),
            on_tertiary: hex6(scheme.on_tertiary),
            tertiary_container: hex6(scheme.tertiary_container),
            on_tertiary_container: hex6(scheme.on_tertiary_container),
            error: hex6(scheme.error),
            on_error: hex6(scheme.on_error),
            error_container: hex6(scheme.error_container),
            on_error_container: hex6(scheme.on_error_container),
            surface: hex6(scheme.surface),
            surface_container_lowest: hex6(scheme.surface_container_lowest),
            surface_container_low: hex6(scheme.surface_container_low),
            surface_container: hex6(scheme.surface_container),
            surface_container_high: hex6(scheme.surface_container_high),
            surface_container_highest: hex6(scheme.surface_container_highest),
            on_surface: hex6(scheme.on_surface),
            on_surface_variant: hex6(scheme.on_surface_variant),
            outline: hex6(scheme.outline),
            outline_variant: hex6(scheme.outline_variant),
            signal_warn: hex6(scheme.signal_warn),
            signal_info: hex6(scheme.signal_info),
        },
        terminal: TerminalColors {
            background: hex6(scheme.surface),
            foreground: hex6(scheme.on_surface),
            cursor: hex6(scheme.primary),
            selection_background: hex6(scheme.primary_container),
            selection_foreground: hex6(scheme.on_primary_container),
            palette: ansi,
        },
    };
    let mut json =
        serde_json::to_string_pretty(&export).expect("palette export is always serializable");
    json.push('\n');
    json
}

/// Atomically write `<state_root>/triton/palette.json` when its contents changed.
pub(crate) fn write(
    state_root: &Path,
    scheme: &Scheme,
    variant: Variant,
) -> Result<PathBuf, (&'static str, PathBuf, std::io::Error)> {
    let dest = state_root.join("triton").join(FILE_NAME);
    let text = render(scheme, variant);
    if std::fs::read_to_string(&dest).ok().as_deref() != Some(text.as_str()) {
        fs_util::atomic_write(&dest, &text, FILE_NAME)?;
    }
    Ok(dest)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn renders_all_scheme_and_terminal_tokens() {
        for (variant, expected) in [(Variant::Dark, "dark"), (Variant::Light, "light")] {
            let text = render(&Scheme::reference(variant), variant);
            let value: serde_json::Value = serde_json::from_str(&text).expect("valid json");
            assert_eq!(value["variant"], expected);
            let scheme = value["scheme"].as_object().expect("scheme object");
            assert_eq!(scheme.len(), 28);
            for (role, hex) in scheme {
                let s = hex.as_str().expect("hex string");
                assert!(
                    s.starts_with('#') && s.len() == 7,
                    "role {role} has invalid hex {s}"
                );
            }
            let terminal = value["terminal"].as_object().expect("terminal object");
            let ansi = terminal["palette"].as_array().expect("ansi palette");
            assert_eq!(ansi.len(), 16);
        }
    }

    #[test]
    fn writes_atomically_under_state_root() {
        use std::os::unix::fs::MetadataExt as _;

        let dir = tempfile::tempdir().expect("tempdir");
        let scheme = Scheme::reference(Variant::Dark);
        let path = write(dir.path(), &scheme, Variant::Dark).expect("write");
        assert_eq!(path, dir.path().join("triton/palette.json"));
        let first = std::fs::read_to_string(&path).expect("read");
        assert!(first.contains("\"variant\": \"dark\""));
        let ino_before = std::fs::metadata(&path).expect("meta before").ino();
        // Re-writing the same palette leaves the existing file untouched.
        write(dir.path(), &scheme, Variant::Dark).expect("idempotent write");
        let ino_after = std::fs::metadata(&path).expect("meta after").ino();
        assert_eq!(ino_before, ino_after);
    }

    #[test]
    fn round_trips_through_triton_kit_theme_parser() {
        for variant in [Variant::Dark, Variant::Light] {
            let scheme = Scheme::reference(variant);
            let json = render(&scheme, variant);
            let parsed = triton_kit::Theme::from_palette_json(&json)
                .expect("triton-kit should parse Triton palette.json");
            assert_eq!(parsed.variant, variant);
            assert_eq!(parsed.scheme.primary, scheme.primary);
            assert_eq!(parsed.scheme.surface, scheme.surface);
            assert_eq!(parsed.scheme.signal_warn, scheme.signal_warn);
            assert_eq!(parsed.scheme.signal_info, scheme.signal_info);
        }
    }
}
