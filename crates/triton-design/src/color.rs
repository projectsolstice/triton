//! Color roles. The canvas derives them from the wallpaper (tonal-spot); these are
//! the canvas's reference scheme, used until the wallpaper pipeline produces one.

use crate::tokens;

/// RGBA color in straight (non-premultiplied) 0.0..=1.0 float channels.
#[must_use]
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Color {
    pub r: f32,
    pub g: f32,
    pub b: f32,
    pub a: f32,
}

impl Color {
    pub const TRANSPARENT: Self = Self::from_rgba(0.0, 0.0, 0.0, 0.0);
    pub const WHITE: Self = Self::from_rgb(1.0, 1.0, 1.0);
    pub const BLACK: Self = Self::from_rgb(0.0, 0.0, 0.0);

    pub const fn from_rgb(r: f32, g: f32, b: f32) -> Self {
        Self { r, g, b, a: 1.0 }
    }

    pub const fn from_rgba(r: f32, g: f32, b: f32, a: f32) -> Self {
        Self { r, g, b, a }
    }

    pub const fn from_rgb8(r: u8, g: u8, b: u8) -> Self {
        Self {
            r: r as f32 / 255.0,
            g: g as f32 / 255.0,
            b: b as f32 / 255.0,
            a: 1.0,
        }
    }

    pub const fn from_rgba8(r: u8, g: u8, b: u8, a: f32) -> Self {
        Self {
            r: r as f32 / 255.0,
            g: g as f32 / 255.0,
            b: b as f32 / 255.0,
            a,
        }
    }

    /// Parse `#RGB`, `#RGBA`, `#RRGGBB`, or `#RRGGBBAA` (leading/trailing whitespace trimmed).
    pub fn from_hex(s: &str) -> Option<Self> {
        let hex = s.trim().strip_prefix('#')?;
        let bytes = hex.as_bytes();
        let nibble = |b: u8| match b {
            b'0'..=b'9' => Some(b - b'0'),
            b'a'..=b'f' => Some(b - b'a' + 10),
            b'A'..=b'F' => Some(b - b'A' + 10),
            _ => None,
        };
        let byte_from_nibble = |b: u8| nibble(b).map(|n| n * 17);
        let byte_from_pair = |hi: u8, lo: u8| Some(nibble(hi)? * 16 + nibble(lo)?);
        let (r, g, b, a) = match *bytes {
            [r, g, b] => (
                byte_from_nibble(r)?,
                byte_from_nibble(g)?,
                byte_from_nibble(b)?,
                255,
            ),
            [r, g, b, a] => (
                byte_from_nibble(r)?,
                byte_from_nibble(g)?,
                byte_from_nibble(b)?,
                byte_from_nibble(a)?,
            ),
            [r1, r2, g1, g2, b1, b2] => (
                byte_from_pair(r1, r2)?,
                byte_from_pair(g1, g2)?,
                byte_from_pair(b1, b2)?,
                255,
            ),
            [r1, r2, g1, g2, b1, b2, a1, a2] => (
                byte_from_pair(r1, r2)?,
                byte_from_pair(g1, g2)?,
                byte_from_pair(b1, b2)?,
                byte_from_pair(a1, a2)?,
            ),
            _ => return None,
        };
        Some(Self::from_rgba8(r, g, b, f32::from(a) / 255.0))
    }

    pub const fn to_array(self) -> [f32; 4] {
        [self.r, self.g, self.b, self.a]
    }

    /// Multiply the existing opacity by `alpha`.
    pub const fn with_alpha(self, alpha: f32) -> Self {
        Self {
            a: self.a * alpha,
            ..self
        }
    }

    pub fn lerp(self, other: Self, t: f32) -> Self {
        let t = t.clamp(0.0, 1.0);
        Self {
            r: self.r + (other.r - self.r) * t,
            g: self.g + (other.g - self.g) * t,
            b: self.b + (other.b - self.b) * t,
            a: self.a + (other.a - self.a) * t,
        }
    }

    /// Composite `overlay` over `self` at `opacity`.
    pub fn over(self, overlay: Self, opacity: f32) -> Self {
        over(self, overlay, opacity)
    }
}

impl From<[f32; 4]> for Color {
    fn from([r, g, b, a]: [f32; 4]) -> Self {
        Self { r, g, b, a }
    }
}

/// Dark or light. The light scheme never dims the backdrop, and in it primary is for
/// fills only, never text on a material.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Variant {
    #[default]
    Dark,
    Light,
}

/// The 28 color roles of one scheme. Values for both schemes are in `tokens`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Scheme {
    pub primary: Color,
    pub on_primary: Color,
    pub primary_container: Color,
    pub on_primary_container: Color,
    pub secondary: Color,
    pub on_secondary: Color,
    pub secondary_container: Color,
    pub on_secondary_container: Color,
    pub tertiary: Color,
    pub on_tertiary: Color,
    pub tertiary_container: Color,
    pub on_tertiary_container: Color,
    pub error: Color,
    pub on_error: Color,
    pub error_container: Color,
    pub on_error_container: Color,
    pub surface: Color,
    pub surface_container_lowest: Color,
    pub surface_container_low: Color,
    pub surface_container: Color,
    pub surface_container_high: Color,
    pub surface_container_highest: Color,
    pub on_surface: Color,
    pub on_surface_variant: Color,
    pub outline: Color,
    pub outline_variant: Color,
    pub signal_warn: Color,
    pub signal_info: Color,
}

impl Scheme {
    pub const DARK: Scheme = tokens::DARK;
    pub const LIGHT: Scheme = tokens::LIGHT;

    pub const fn reference(variant: Variant) -> Scheme {
        match variant {
            Variant::Dark => Self::DARK,
            Variant::Light => Self::LIGHT,
        }
    }
}

/// Opacity of the state layer drawn over a control, and of disabled parts.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct StateLayer {
    pub hover: f32,
    pub focus: f32,
    pub press: f32,
    pub drag: f32,
    pub disabled_content: f32,
    pub disabled_container: f32,
}

pub const STATE_LAYER: StateLayer = tokens::STATE_LAYER;

/// Scrim behind the always-dark power menu.
pub const POWER_SCRIM: Color = Color::from_rgba(0.0, 0.0392, 0.1176, 0.6);

/// Flat backdrops behind headless `--snap` PNGs.
pub const SNAPSHOT_BACKDROP_DARK: Color = Color::from_rgba(0.11, 0.12, 0.15, 1.0);
pub const SNAPSHOT_BACKDROP_LIGHT: Color = Color::from_rgba(0.84, 0.86, 0.90, 1.0);

/// `color` over `base` at `opacity`, as a state layer is composited
/// (straight alpha, source over). Over an opaque base this tints the base;
/// over a see-through one it adds the layer's own colour, so a hover on a
/// transparent control is `color` at `opacity`, never a darkening.
pub fn over(base: Color, color: Color, opacity: f32) -> Color {
    let top = opacity.clamp(0.0, 1.0) * color.a;
    let under = base.a * (1.0 - top);
    let a = top + under;
    if a <= 0.0 {
        return Color { a: 0.0, ..base };
    }
    let mix = |t: f32, b: f32| (t * top + b * under) / a;
    Color {
        r: mix(color.r, base.r),
        g: mix(color.g, base.g),
        b: mix(color.b, base.b),
        a,
    }
}

/// sRGB channel (`0.0..=1.0`) to linear-light value.
fn srgb_to_linear(v: f32) -> f32 {
    if v <= 0.040_45 {
        v / 12.92
    } else {
        ((v + 0.055) / 1.055).powf(2.4)
    }
}

/// WCAG relative luminance of an opaque color.
pub fn luminance(c: Color) -> f32 {
    0.2126 * srgb_to_linear(c.r) + 0.7152 * srgb_to_linear(c.g) + 0.0722 * srgb_to_linear(c.b)
}

/// WCAG relative luminance of an opaque sRGB `u8` triple, backed by a
/// 256-entry sRGB-to-linear lookup table for fast per-pixel image scans.
pub fn luminance_rgb8(r: u8, g: u8, b: u8) -> f32 {
    static LUT: std::sync::OnceLock<[f32; 256]> = std::sync::OnceLock::new();
    let lut = LUT.get_or_init(|| std::array::from_fn(|i| srgb_to_linear(i as f32 / 255.0)));
    0.2126 * lut[usize::from(r)] + 0.7152 * lut[usize::from(g)] + 0.0722 * lut[usize::from(b)]
}

/// WCAG contrast ratio between two opaque colors (1 to 21).
pub fn contrast(a: Color, b: Color) -> f32 {
    let (la, lb) = (luminance(a), luminance(b));
    let (hi, lo) = if la > lb { (la, lb) } else { (lb, la) };
    (hi + 0.05) / (lo + 0.05)
}

#[cfg(test)]
mod tests {
    use super::Color;

    #[test]
    fn from_hex_parses_all_supported_lengths() {
        assert_eq!(Color::from_hex("#fff"), Some(Color::WHITE));
        assert_eq!(Color::from_hex("  #000  "), Some(Color::BLACK));
        assert_eq!(
            Color::from_hex("#f0a8"),
            Some(Color::from_rgba8(0xff, 0x00, 0xaa, 0x88 as f32 / 255.0))
        );
        assert_eq!(
            Color::from_hex("#112233"),
            Some(Color::from_rgb8(0x11, 0x22, 0x33))
        );
        assert_eq!(
            Color::from_hex("#1A2b3C80"),
            Some(Color::from_rgba8(0x1a, 0x2b, 0x3c, 0x80 as f32 / 255.0))
        );
    }

    #[test]
    fn from_hex_rejects_invalid_inputs() {
        for bad in [
            "",
            "#",
            "fff",
            "#1",
            "#12",
            "#12345",
            "#1234567",
            "#123456789",
            "#ggg",
        ] {
            assert_eq!(Color::from_hex(bad), None, "{bad:?}");
        }
    }
}
