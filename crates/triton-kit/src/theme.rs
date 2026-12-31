//! The theme a view is built with, and applying a Triton material to an
//! element. These are Material 3 Futura decisions, so they live here; the
//! engine only knows fills, highlights, borders and blur.

use std::env;
use std::fs;
use std::path::{Path, PathBuf};

use triton_design::color::{Color, STATE_LAYER, Scheme, Variant};
use triton_design::material::{self, Material};
use triton_engine::{Element, Rgba};

const TRITON_PALETTE_DIR: &str = "triton";
const TRITON_PALETTE_FILE: &str = "palette.json";

/// Active theme bundle passed down during view construction.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Theme {
    pub scheme: Scheme,
    pub variant: Variant,
}

// Flatpak redirects XDG directories into the app's private storage. Read
// only from host paths already visible under the sandbox's filesystem grants.
pub(crate) fn desktop_dir(key: &str, fallback: &str) -> Option<PathBuf> {
    let flatpak = env::var_os("FLATPAK_ID").is_some();
    let variable = if flatpak {
        format!("HOST_{key}")
    } else {
        key.to_owned()
    };
    desktop_root(
        env::var_os(variable).map(PathBuf::from),
        env::var_os("HOME").map(PathBuf::from),
        fallback,
    )
}

fn desktop_root(root: Option<PathBuf>, home: Option<PathBuf>, fallback: &str) -> Option<PathBuf> {
    root.filter(|v| v.is_absolute())
        .or_else(|| home.filter(|v| v.is_absolute()).map(|h| h.join(fallback)))
}

impl Default for Theme {
    fn default() -> Self {
        Self::dark()
    }
}

impl Theme {
    pub const fn dark() -> Self {
        Self {
            scheme: Scheme::DARK,
            variant: Variant::Dark,
        }
    }

    pub const fn light() -> Self {
        Self {
            scheme: Scheme::LIGHT,
            variant: Variant::Light,
        }
    }

    /// Resolve the path to Triton's live semantic palette export
    /// (`$XDG_STATE_HOME/triton/palette.json`, falling back to
    /// `$HOME/.local/state/triton/palette.json`).
    pub fn palette_path() -> Option<PathBuf> {
        Some(
            desktop_dir("XDG_STATE_HOME", ".local/state")?
                .join(TRITON_PALETTE_DIR)
                .join(TRITON_PALETTE_FILE),
        )
    }

    /// Load the active Triton system theme from [`Self::palette_path()`],
    /// falling back to [`Self::dark()`] when Triton has not exported a palette.
    pub fn load_system() -> Self {
        Self::palette_path()
            .and_then(|path| Self::load_from_path(&path))
            .unwrap_or_else(Self::dark)
    }

    /// Load a Triton `palette.json` file at `path`.
    pub fn load_from_path(path: &Path) -> Option<Self> {
        let raw = fs::read_to_string(path).ok()?;
        Self::from_palette_json(&raw)
    }

    /// Parse Triton's `palette.json` payload into a [`Theme`].
    pub fn from_palette_json(json: &str) -> Option<Self> {
        let root: serde_json::Value = serde_json::from_str(json).ok()?;
        let variant = match root.get("variant")?.as_str()? {
            "light" => Variant::Light,
            "dark" => Variant::Dark,
            _ => return None,
        };
        let s = root.get("scheme")?.as_object()?;
        let role = |name: &str| parse_hex6(s.get(name)?.as_str()?);
        let scheme = Scheme {
            primary: role("primary")?,
            on_primary: role("on_primary")?,
            primary_container: role("primary_container")?,
            on_primary_container: role("on_primary_container")?,
            secondary: role("secondary")?,
            on_secondary: role("on_secondary")?,
            secondary_container: role("secondary_container")?,
            on_secondary_container: role("on_secondary_container")?,
            tertiary: role("tertiary")?,
            on_tertiary: role("on_tertiary")?,
            tertiary_container: role("tertiary_container")?,
            on_tertiary_container: role("on_tertiary_container")?,
            error: role("error")?,
            on_error: role("on_error")?,
            error_container: role("error_container")?,
            on_error_container: role("on_error_container")?,
            surface: role("surface")?,
            surface_container_lowest: role("surface_container_lowest")?,
            surface_container_low: role("surface_container_low")?,
            surface_container: role("surface_container")?,
            surface_container_high: role("surface_container_high")?,
            surface_container_highest: role("surface_container_highest")?,
            on_surface: role("on_surface")?,
            on_surface_variant: role("on_surface_variant")?,
            outline: role("outline")?,
            outline_variant: role("outline_variant")?,
            signal_warn: role("signal_warn")?,
            signal_info: role("signal_info")?,
        };
        Some(Self { scheme, variant })
    }

    /// Fill color for a Triton material (`Solid`, `Mica`, `Glass`, `Thick`).
    pub fn material_fill(&self, material: Material) -> Rgba {
        material.fill(&self.scheme, self.variant)
    }

    /// 1px inner top highlight for `Glass` and `Thick` materials.
    pub fn material_highlight(&self, material: Material) -> Option<Rgba> {
        material.floats().then(|| material::highlight(self.variant))
    }

    /// Standard subtle outer/inner hairline outline for floating surfaces.
    pub fn material_border(&self, material: Material) -> Option<Rgba> {
        material.floats().then(|| material::border(self.variant))
    }

    /// Veil fill for controls sitting on Glass or Thick Glass.
    pub fn veil(&self) -> Rgba {
        material::veil(self.variant)
    }

    /// Emphasized veil fill (hover / pressed).
    pub fn veil_hi(&self) -> Rgba {
        material::veil_hi(self.variant)
    }
}

/// Applying a Triton material to an [`Element`].
pub trait MaterialExt {
    /// Apply a Triton design material (`Solid`, `Mica`, `Glass`, `Thick`):
    /// its fill tint, top highlight and hairline border, and compositor blur
    /// where the material has one.
    #[must_use]
    fn material(self, material: Material, theme: &Theme) -> Self;
}

impl<M> MaterialExt for Element<M> {
    fn material(self, material: Material, theme: &Theme) -> Self {
        let mut element = self.bg(theme.material_fill(material));
        if let Some(highlight) = theme.material_highlight(material) {
            element = element.top_highlight(highlight);
        }
        if let Some(border) = theme.material_border(material) {
            element = element.border(1.0, border);
        }
        if material.spec(theme.variant).is_some() {
            element = element.blur_behind();
        }
        element
    }
}

/// The hover and press state layers of a control (M3): its `ink` laid over
/// its `fill` at [`STATE_LAYER`]'s hover and press opacities. Every clickable
/// fill in the kit and shell goes through this, so they all react alike; a
/// `fill` may be see-through (`Rgba::TRANSPARENT` for a bare control).
pub trait StateLayerExt {
    #[must_use]
    fn state_layers(self, fill: Rgba, ink: Rgba) -> Self;
}

impl<M> StateLayerExt for Element<M> {
    fn state_layers(self, fill: Rgba, ink: Rgba) -> Self {
        self.hover_bg(fill.over(ink, STATE_LAYER.hover))
            .press_bg(fill.over(ink, STATE_LAYER.press))
    }
}

/// Composable micro-interaction helpers on any [`Element`] backed by
/// [`triton_engine::Animator`]'s `phase` primitive.
pub trait MotionExt: Sized {
    /// Continuously rotate this element while `active` is `true` at
    /// [`triton_design::motion::CYCLE_PERIOD`], coasting smoothly to complete
    /// its current 360° turn when `active` stops. Settles to 0 fps at rest.
    fn cycle_rotate(
        self,
        key: impl Into<triton_engine::ui::NodeKey>,
        active: bool,
        anim: &mut triton_engine::anim::Animator,
    ) -> Self;
}

impl<M> MotionExt for Element<M> {
    fn cycle_rotate(
        self,
        key: impl Into<triton_engine::ui::NodeKey>,
        active: bool,
        anim: &mut triton_engine::anim::Animator,
    ) -> Self {
        let angle = anim.phase(
            key,
            active,
            triton_design::motion::CYCLE_PERIOD,
            triton_design::motion::Spring::SPATIAL,
        ) * std::f32::consts::TAU;
        if angle.abs() > 1e-4 {
            self.transform(triton_engine::style::SubtreeTransform::rotation(angle))
        } else {
            self
        }
    }
}

fn parse_hex6(hex: &str) -> Option<Color> {
    let raw = hex.strip_prefix('#')?;
    if raw.len() != 6 || !raw.is_ascii() {
        return None;
    }
    let r = u8::from_str_radix(&raw[0..2], 16).ok()?;
    let g = u8::from_str_radix(&raw[2..4], 16).ok()?;
    let b = u8::from_str_radix(&raw[4..6], 16).ok()?;
    Some(Color::from_rgb8(r, g, b))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_palette_json(variant: &str, primary: &str) -> String {
        format!(
            r##"{{
  "variant": "{variant}",
  "scheme": {{
    "primary": "{primary}",
    "on_primary": "#003355",
    "primary_container": "#004a77",
    "on_primary_container": "#cce5ff",
    "secondary": "#b8c8d8",
    "on_secondary": "#233240",
    "secondary_container": "#394857",
    "on_secondary_container": "#d4e4f4",
    "tertiary": "#d0c0e8",
    "on_tertiary": "#362b4a",
    "tertiary_container": "#4d4162",
    "on_tertiary_container": "#ecdcff",
    "error": "#ffb4ab",
    "on_error": "#690005",
    "error_container": "#93000a",
    "on_error_container": "#ffdad6",
    "surface": "#111318",
    "surface_container_lowest": "#0c0e13",
    "surface_container_low": "#191c20",
    "surface_container": "#1d2024",
    "surface_container_high": "#282a2f",
    "surface_container_highest": "#33353a",
    "on_surface": "#e2e2e9",
    "on_surface_variant": "#c3c6cf",
    "outline": "#8d9199",
    "outline_variant": "#43474e",
    "signal_warn": "#f4c462",
    "signal_info": "#7dc4ff"
  }}
}}"##
        )
    }

    #[test]
    fn parses_palette_json_for_dark_and_light() {
        let dark = Theme::from_palette_json(&sample_palette_json("dark", "#99ccff")).unwrap();
        assert_eq!(dark.variant, Variant::Dark);
        assert_eq!(dark.scheme.primary, Color::from_rgb8(0x99, 0xcc, 0xff));
        assert_eq!(dark.scheme.surface, Color::from_rgb8(0x11, 0x13, 0x18));

        let light = Theme::from_palette_json(&sample_palette_json("light", "#1155aa")).unwrap();
        assert_eq!(light.variant, Variant::Light);
        assert_eq!(light.scheme.primary, Color::from_rgb8(0x11, 0x55, 0xaa));
    }

    #[test]
    fn rejects_invalid_variant_or_hex_without_panicking() {
        assert!(Theme::from_palette_json(&sample_palette_json("sepia", "#99ccff")).is_none());
        assert!(Theme::from_palette_json(&sample_palette_json("dark", "99ccff")).is_none());
        assert!(Theme::from_palette_json(&sample_palette_json("dark", "#ééé")).is_none());
        assert!(Theme::from_palette_json("{}").is_none());
    }
}
