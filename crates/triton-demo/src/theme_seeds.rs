//! Curated dynamic wallpaper seed palettes for `triton-demo`.
//!
//! Uses `material_colors::scheme::variant::SchemeTonalSpot` with the same
//! 28-role mapping as Triton's wallpaper theme pipeline so every widget can be
//! verified under realistic dynamic wallpaper tints in both Dark and Light
//! schemes.

use material_colors::color::Rgb;
use material_colors::hct::Hct;
use material_colors::scheme::variant::SchemeTonalSpot;
use triton_design::color::{Color, Scheme, Variant};
use triton_kit::Theme;

/// Curated desktop wallpaper seed presets (restrained, grown-up palettes).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum SeedPreset {
    /// Triton's default balanced cobalt-blue reference scheme.
    #[default]
    CobaltDusk,
    /// Muted alpine pine / mineral sage green.
    AlpineSage,
    /// Warm architectural terracotta & sandstone.
    Terracotta,
    /// Cool architectural slate & steel.
    NordicSlate,
    /// Deep twilight violet.
    Amethyst,
}

impl SeedPreset {
    pub const ALL: [Self; 5] = [
        Self::CobaltDusk,
        Self::AlpineSage,
        Self::Terracotta,
        Self::NordicSlate,
        Self::Amethyst,
    ];

    pub const fn label(self) -> &'static str {
        match self {
            Self::CobaltDusk => "Cobalt Dusk",
            Self::AlpineSage => "Alpine Sage",
            Self::Terracotta => "Terracotta",
            Self::NordicSlate => "Nordic Slate",
            Self::Amethyst => "Amethyst",
        }
    }

    pub const fn short_label(self) -> &'static str {
        match self {
            Self::CobaltDusk => "Cobalt",
            Self::AlpineSage => "Sage",
            Self::Terracotta => "Terra",
            Self::NordicSlate => "Slate",
            Self::Amethyst => "Violet",
        }
    }

    pub const fn slug(self) -> &'static str {
        match self {
            Self::CobaltDusk => "cobalt",
            Self::AlpineSage => "sage",
            Self::Terracotta => "terracotta",
            Self::NordicSlate => "slate",
            Self::Amethyst => "amethyst",
        }
    }

    pub fn from_slug(s: &str) -> Option<Self> {
        match s.to_ascii_lowercase().as_str() {
            "cobalt" | "default" => Some(Self::CobaltDusk),
            "sage" | "alpine" | "green" => Some(Self::AlpineSage),
            "terracotta" | "terra" | "warm" => Some(Self::Terracotta),
            "slate" | "nordic" | "steel" => Some(Self::NordicSlate),
            "amethyst" | "violet" | "purple" => Some(Self::Amethyst),
            _ => None,
        }
    }

    /// Source seed RGB used to derive the Material 3 tonal-spot palette.
    pub const fn seed_color(self) -> Color {
        match self {
            Self::CobaltDusk => Color::from_rgb8(0x3B, 0x6B, 0xC4),
            Self::AlpineSage => Color::from_rgb8(0x3E, 0x7A, 0x63),
            Self::Terracotta => Color::from_rgb8(0xB3, 0x5C, 0x3E),
            Self::NordicSlate => Color::from_rgb8(0x52, 0x66, 0x7A),
            Self::Amethyst => Color::from_rgb8(0x7B, 0x5B, 0xA8),
        }
    }

    /// Build the [`Theme`] for this preset and [`Variant`].
    pub fn theme(self, variant: Variant) -> Theme {
        let scheme = match self {
            Self::CobaltDusk => Scheme::reference(variant),
            _ => scheme_from_seed(self.seed_color(), variant),
        };
        Theme { scheme, variant }
    }
}

/// Derive a full 28-role Material 3 [`Scheme`] from a wallpaper seed color.
pub fn scheme_from_seed(seed: Color, variant: Variant) -> Scheme {
    let is_dark = matches!(variant, Variant::Dark);
    let hct = Hct::new(color_to_rgb(seed));
    let dynamic = SchemeTonalSpot::new(hct, is_dark, None).scheme;
    let reference = Scheme::reference(variant);

    Scheme {
        primary: rgb_to_color(dynamic.primary()),
        on_primary: rgb_to_color(dynamic.on_primary()),
        primary_container: rgb_to_color(dynamic.primary_container()),
        on_primary_container: rgb_to_color(dynamic.on_primary_container()),
        secondary: rgb_to_color(dynamic.secondary()),
        on_secondary: rgb_to_color(dynamic.on_secondary()),
        secondary_container: rgb_to_color(dynamic.secondary_container()),
        on_secondary_container: rgb_to_color(dynamic.on_secondary_container()),
        tertiary: rgb_to_color(dynamic.tertiary()),
        on_tertiary: rgb_to_color(dynamic.on_tertiary()),
        tertiary_container: rgb_to_color(dynamic.tertiary_container()),
        on_tertiary_container: rgb_to_color(dynamic.on_tertiary_container()),
        error: rgb_to_color(dynamic.error()),
        on_error: rgb_to_color(dynamic.on_error()),
        error_container: rgb_to_color(dynamic.error_container()),
        on_error_container: rgb_to_color(dynamic.on_error_container()),
        surface: rgb_to_color(dynamic.surface()),
        surface_container_lowest: rgb_to_color(dynamic.surface_container_lowest()),
        surface_container_low: rgb_to_color(dynamic.surface_container_low()),
        surface_container: rgb_to_color(dynamic.surface_container()),
        surface_container_high: rgb_to_color(dynamic.surface_container_high()),
        surface_container_highest: rgb_to_color(dynamic.surface_container_highest()),
        on_surface: rgb_to_color(dynamic.on_surface()),
        on_surface_variant: rgb_to_color(dynamic.on_surface_variant()),
        outline: rgb_to_color(dynamic.outline()),
        outline_variant: rgb_to_color(dynamic.outline_variant()),
        signal_warn: reference.signal_warn,
        signal_info: reference.signal_info,
    }
}

fn color_to_rgb(c: Color) -> Rgb {
    Rgb {
        red: (c.r.clamp(0.0, 1.0) * 255.0).round() as u8,
        green: (c.g.clamp(0.0, 1.0) * 255.0).round() as u8,
        blue: (c.b.clamp(0.0, 1.0) * 255.0).round() as u8,
    }
}

fn rgb_to_color(c: Rgb) -> Color {
    Color::from_rgb8(c.red, c.green, c.blue)
}
