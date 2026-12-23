//! GTK 4 / libadwaita and GTK 3 stylesheets generated from Triton's live
//! Material 3 Futura [`Scheme`] and [`Variant`].
//!
//! Keeps styling durable and toolkit-native — semantic palette tokens,
//! libadwaita 1.6+ CSS custom properties (`--window-radius`, opaque grounded
//! sidebar, true Triton surface ladder), and navigation selection/backdrop
//! colors — without reconstructing widget internals or altering app layout.

use triton_design::color::{Color, Scheme, Variant};
use triton_design::material::{self, ShadowToken};
use triton_design::shape::RADII;

use crate::theme::pipeline::hex6;

pub(super) const GENERATED_CSS_HEADER: &str =
    "/* Written by triton. Changes here are overwritten on theme/wallpaper updates. */\n";

/// Shared semantic color mapping derived once from `(Scheme, Variant)` so
/// legacy `@define-color`, libadwaita 1.6+ `:root` variables, and GTK 3
/// overrides can never drift out of sync.
struct GtkPalette {
    accent_bg: String,
    accent_fg: String,
    accent_text: String,
    destructive_bg: String,
    destructive_fg: String,
    destructive_text: String,
    warning_bg: String,
    warning_fg: String,
    warning_text: String,
    success_bg: String,
    success_fg: String,
    success_text: String,
    canvas_bg: String,
    surface_low: String,
    card_bg: String,
    raised_bg: String,
    fg: String,
    fg_muted: String,
    outline_variant: String,
    primary_container: String,
    on_primary_container: String,
    border: String,
    shade: String,
    scrollbar_outline: String,
}

impl GtkPalette {
    fn from_scheme(scheme: &Scheme, variant: Variant) -> Self {
        let accent_text = match variant {
            Variant::Dark => scheme.primary,
            Variant::Light => scheme.on_primary_container,
        };
        let warning_fg = match variant {
            Variant::Dark => scheme.surface,
            Variant::Light => scheme.on_surface,
        };
        // `signal_warn` is high-luminance amber, which meets WCAG AA on dark
        // surfaces but drops below 2:1 on light surfaces; use `tertiary` for
        // standalone warning text in light mode.
        let warning_text = match variant {
            Variant::Dark => scheme.signal_warn,
            Variant::Light => scheme.tertiary,
        };
        let success_text = match variant {
            Variant::Dark => scheme.tertiary,
            Variant::Light => scheme.on_tertiary_container,
        };
        let shade = rgba_css(match variant {
            Variant::Dark => Color::BLACK.with_alpha(0.36),
            Variant::Light => Color::BLACK.with_alpha(0.08),
        });
        let scrollbar_outline = rgba_css(
            scheme
                .outline_variant
                .with_alpha(ShadowToken::RAISED.color.a),
        );

        Self {
            accent_bg: hex6(scheme.primary),
            accent_fg: hex6(scheme.on_primary),
            accent_text: hex6(accent_text),
            destructive_bg: hex6(scheme.error_container),
            destructive_fg: hex6(scheme.on_error_container),
            destructive_text: hex6(scheme.error),
            warning_bg: hex6(scheme.signal_warn),
            warning_fg: hex6(warning_fg),
            warning_text: hex6(warning_text),
            success_bg: hex6(scheme.tertiary),
            success_fg: hex6(scheme.on_tertiary),
            success_text: hex6(success_text),
            canvas_bg: hex6(scheme.surface),
            surface_low: hex6(scheme.surface_container_low),
            card_bg: hex6(scheme.surface_container),
            raised_bg: hex6(scheme.surface_container_high),
            fg: hex6(scheme.on_surface),
            fg_muted: hex6(scheme.on_surface_variant),
            outline_variant: hex6(scheme.outline_variant),
            primary_container: hex6(scheme.primary_container),
            on_primary_container: hex6(scheme.on_primary_container),
            border: rgba_css(material::border(variant)),
            shade,
            scrollbar_outline,
        }
    }
}

/// Render the GTK 4 / libadwaita 1.6+ stylesheet from a [`Scheme`] and [`Variant`].
///
/// Palette tokens, `:root` custom properties (including `--window-radius` from
/// `triton-design`), and navigation-sidebar selection/backdrop colors only —
/// never layout, spacing, or internal widget-tree overrides.
pub fn render_gtk4_css(scheme: &Scheme, variant: Variant) -> String {
    let p = GtkPalette::from_scheme(scheme, variant);
    let window_radius = RADII.lg as u32;

    format!(
        "{GENERATED_CSS_HEADER}\
@define-color accent_bg_color {accent_bg};
@define-color accent_fg_color {accent_fg};
@define-color accent_color {accent_text};
@define-color destructive_bg_color {destructive_bg};
@define-color destructive_fg_color {destructive_fg};
@define-color destructive_color {destructive_text};
@define-color warning_bg_color {warning_bg};
@define-color warning_fg_color {warning_fg};
@define-color warning_color {warning_text};
@define-color success_bg_color {success_bg};
@define-color success_fg_color {success_fg};
@define-color success_color {success_text};
@define-color window_bg_color {canvas_bg};
@define-color window_fg_color {fg};
@define-color view_bg_color {canvas_bg};
@define-color view_fg_color {fg};
@define-color headerbar_bg_color {canvas_bg};
@define-color headerbar_fg_color {fg};
@define-color headerbar_border_color {border};
@define-color headerbar_backdrop_color {canvas_bg};
@define-color headerbar_shade_color {shade};
@define-color card_bg_color {card_bg};
@define-color card_fg_color {fg};
@define-color card_shade_color {shade};
@define-color dialog_bg_color {card_bg};
@define-color dialog_fg_color {fg};
@define-color popover_bg_color {raised_bg};
@define-color popover_fg_color {fg};
@define-color sidebar_bg_color {surface_low};
@define-color sidebar_fg_color {fg};
@define-color sidebar_backdrop_color {surface_low};
@define-color sidebar_border_color {border};
@define-color secondary_sidebar_bg_color {surface_low};
@define-color secondary_sidebar_fg_color {fg};
@define-color shade_color {shade};
@define-color scrollbar_outline_color {scrollbar_outline};

:root {{
  --accent-bg-color: {accent_bg};
  --accent-fg-color: {accent_fg};
  --accent-color: {accent_text};
  --destructive-bg-color: {destructive_bg};
  --destructive-fg-color: {destructive_fg};
  --destructive-color: {destructive_text};
  --warning-bg-color: {warning_bg};
  --warning-fg-color: {warning_fg};
  --warning-color: {warning_text};
  --success-bg-color: {success_bg};
  --success-fg-color: {success_fg};
  --success-color: {success_text};
  --window-bg-color: {canvas_bg};
  --window-fg-color: {fg};
  --view-bg-color: {canvas_bg};
  --view-fg-color: {fg};
  --headerbar-bg-color: {canvas_bg};
  --headerbar-fg-color: {fg};
  --headerbar-border-color: {border};
  --headerbar-backdrop-color: {canvas_bg};
  --headerbar-shade-color: {shade};
  --card-bg-color: {card_bg};
  --card-fg-color: {fg};
  --card-shade-color: {shade};
  --dialog-bg-color: {card_bg};
  --dialog-fg-color: {fg};
  --popover-bg-color: {raised_bg};
  --popover-fg-color: {fg};
  --sidebar-bg-color: {surface_low};
  --sidebar-fg-color: {fg};
  --sidebar-backdrop-color: {surface_low};
  --sidebar-border-color: {border};
  --sidebar-shade-color: {shade};
  --secondary-sidebar-bg-color: {surface_low};
  --secondary-sidebar-fg-color: {fg};
  --secondary-sidebar-backdrop-color: {surface_low};
  --shade-color: {shade};
  --scrollbar-outline-color: {scrollbar_outline};
  --window-radius: {window_radius}px;
}}

.navigation-sidebar row:selected,
.navigation-sidebar child:selected {{
  background-color: {primary_container};
  color: {on_primary_container};
}}

.navigation-sidebar row:selected:backdrop,
.navigation-sidebar child:selected:backdrop {{
  background-color: {raised_bg};
  color: {fg};
}}
",
        accent_bg = p.accent_bg,
        accent_fg = p.accent_fg,
        accent_text = p.accent_text,
        destructive_bg = p.destructive_bg,
        destructive_fg = p.destructive_fg,
        destructive_text = p.destructive_text,
        warning_bg = p.warning_bg,
        warning_fg = p.warning_fg,
        warning_text = p.warning_text,
        success_bg = p.success_bg,
        success_fg = p.success_fg,
        success_text = p.success_text,
        canvas_bg = p.canvas_bg,
        surface_low = p.surface_low,
        card_bg = p.card_bg,
        raised_bg = p.raised_bg,
        fg = p.fg,
        border = p.border,
        shade = p.shade,
        scrollbar_outline = p.scrollbar_outline,
        primary_container = p.primary_container,
        on_primary_container = p.on_primary_container,
    )
}

/// Render pure `@define-color` GTK 3 overrides from a [`Scheme`] and [`Variant`].
///
/// Covers standard Adwaita GTK 3 tokens (`theme_*`, `borders`, `insensitive_*`)
/// and shared `adw-gtk3` named colors without touching widget layout or
/// geometry, keeping legacy GTK 3 apps safe.
pub fn render_gtk3_css(scheme: &Scheme, variant: Variant) -> String {
    let p = GtkPalette::from_scheme(scheme, variant);

    format!(
        "{GENERATED_CSS_HEADER}\
@define-color theme_fg_color {fg};
@define-color theme_bg_color {canvas_bg};
@define-color theme_base_color {surface_low};
@define-color theme_text_color {fg};
@define-color theme_selected_bg_color {accent_bg};
@define-color theme_selected_fg_color {accent_fg};
@define-color insensitive_bg_color {card_bg};
@define-color insensitive_fg_color {fg_muted};
@define-color insensitive_base_color {surface_low};
@define-color theme_unfocused_fg_color {fg_muted};
@define-color theme_unfocused_bg_color {canvas_bg};
@define-color theme_unfocused_base_color {surface_low};
@define-color theme_unfocused_text_color {fg_muted};
@define-color theme_unfocused_selected_bg_color {raised_bg};
@define-color theme_unfocused_selected_fg_color {fg};
@define-color borders {outline_variant};
@define-color unfocused_borders {outline_variant};
@define-color warning_color {warning_text};
@define-color error_color {destructive_text};
@define-color success_color {success_text};
@define-color accent_bg_color {accent_bg};
@define-color accent_fg_color {accent_fg};
@define-color accent_color {accent_text};
@define-color destructive_bg_color {destructive_bg};
@define-color destructive_fg_color {destructive_fg};
@define-color destructive_color {destructive_text};
@define-color window_bg_color {canvas_bg};
@define-color window_fg_color {fg};
@define-color view_bg_color {surface_low};
@define-color view_fg_color {fg};
@define-color headerbar_bg_color {canvas_bg};
@define-color headerbar_fg_color {fg};
@define-color card_bg_color {card_bg};
@define-color card_fg_color {fg};
@define-color popover_bg_color {raised_bg};
@define-color popover_fg_color {fg};
@define-color sidebar_bg_color {surface_low};
@define-color sidebar_fg_color {fg};
",
        accent_bg = p.accent_bg,
        accent_fg = p.accent_fg,
        accent_text = p.accent_text,
        destructive_bg = p.destructive_bg,
        destructive_fg = p.destructive_fg,
        destructive_text = p.destructive_text,
        warning_text = p.warning_text,
        success_text = p.success_text,
        canvas_bg = p.canvas_bg,
        surface_low = p.surface_low,
        card_bg = p.card_bg,
        raised_bg = p.raised_bg,
        fg = p.fg,
        fg_muted = p.fg_muted,
        outline_variant = p.outline_variant,
    )
}

fn rgba_css(c: Color) -> String {
    format!(
        "rgba({}, {}, {}, {:.2})",
        channel_u8(c.r),
        channel_u8(c.g),
        channel_u8(c.b),
        c.a.clamp(0.0, 1.0),
    )
}

fn channel_u8(v: f32) -> u8 {
    (v.clamp(0.0, 1.0) * 255.0).round() as u8
}
