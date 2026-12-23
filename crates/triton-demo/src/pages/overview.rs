//! Overview page: editorial Balanced Futura introduction, 3-up telemetry hero
//! strip (`Jost` numerals + `Google Sans Flex` `.tabular()` sublabels), live
//! studio controls, and quick navigation into every primitive group.

use crate::data::DataMode;
use crate::pages::{DemoPage, grounded_card};
use crate::theme_seeds::SeedPreset;
use crate::{DemoMsg, DemoState, WidthPreview};
use triton_design::color::Variant;
use triton_design::icon::Icon;
use triton_design::shape::{Density, SPACE};
use triton_design::typography::TypeStyle;
use triton_engine::style::{Edges, FontSpec};
use triton_engine::ui::{Element, NodeKey, col, row, text};
use triton_engine::{SizeClass, ViewContext};
use triton_kit::{
    ActionRow, Button, ButtonSize, ButtonTone, ComboRow, PreferencesGroup, PreferencesPage,
    SegmentedItem, SegmentedStyle, SwitchRow, Theme, action_row, button, combo_row,
    preferences_group, preferences_page, segmented, switch_row,
};

pub fn view(state: &DemoState, theme: &Theme, ctx: &mut ViewContext<'_>) -> Element<DemoMsg> {
    let s = &theme.scheme;
    let d = state.density;
    let mode = state.data_mode;

    let heading = col()
        .w_full()
        .px(d.pad_x())
        .gap(SPACE[0])
        .child(
            text(
                mode.pick(
                    "Balanced Futura Desktop",
                    "Balanced Futura Desktop — Reference Specification & Stress Verification Harness",
                ),
                TypeStyle::HEADLINE_L,
                s.on_surface,
            )
            .truncate(),
        )
        .child(
            text(
                mode.pick(
                    "Libadwaita window structure paired with Material 3 tonal warmth, wallpaper-tinted Mica chrome, and disciplined desktop craft.",
                    "Stress-testing long unbreakable strings, high-density telemetry, dark/light contrast, and responsive breakpoints across every triton-kit desktop primitive without layout overflow.",
                ),
                TypeStyle::BODY_M,
                s.on_surface_variant,
            )
            .text_wrap(),
        );

    // 3-up studio telemetry strip (Jost hero numerals + Google Sans Flex tabular labels).
    let active_size = format!("{}×{}", ctx.logical_size.0, ctx.logical_size.1);
    let size_label = match ctx.size_class() {
        SizeClass::Compact => "Compact (< 640px)",
        SizeClass::Medium => "Medium (640–1023px)",
        SizeClass::Expanded => "Expanded (≥ 1024px)",
    };
    let density_spec = match d {
        Density::Default => "48px row · 44px bar",
        Density::Compact => "38px row · 38px bar",
    };

    let metrics = if ctx.size_class() == SizeClass::Compact {
        col()
            .w_full()
            .gap(SPACE[1])
            .child(metric_card("Viewport", &active_size, size_label, theme))
            .child(metric_card(
                "Density",
                match d {
                    Density::Default => "Default",
                    Density::Compact => "Compact",
                },
                density_spec,
                theme,
            ))
            .child(metric_card(
                "Palette",
                state.seed.short_label(),
                match state.variant {
                    Variant::Dark => "Dark · 90/9/1 accent",
                    Variant::Light => "Light · 90/9/1 accent",
                },
                theme,
            ))
    } else {
        row()
            .w_full()
            .gap(SPACE[2])
            .child(col().flex_1().min_w(0.0).child(metric_card(
                "Viewport",
                &active_size,
                size_label,
                theme,
            )))
            .child(col().flex_1().min_w(0.0).child(metric_card(
                "Density",
                match d {
                    Density::Default => "Default",
                    Density::Compact => "Compact",
                },
                density_spec,
                theme,
            )))
            .child(col().flex_1().min_w(0.0).child(metric_card(
                "Palette",
                state.seed.short_label(),
                match state.variant {
                    Variant::Dark => "Dark · 90/9/1 accent",
                    Variant::Light => "Light · 90/9/1 accent",
                },
                theme,
            )))
    };

    // Live studio environment controls (compact trailing controls + ComboRows so
    // row titles and subtitles always breathe and 90/9/1 accent discipline holds).
    let variant_seg = segmented(
        NodeKey::named("demo-variant-seg"),
        SegmentedStyle::Standard,
        Some(usize::from(state.variant == Variant::Light)),
        theme,
        vec![
            SegmentedItem::new()
                .label("Dark")
                .on_click(|| DemoMsg::SetVariant(Variant::Dark)),
            SegmentedItem::new()
                .label("Light")
                .on_click(|| DemoMsg::SetVariant(Variant::Light)),
        ],
    )
    .w(148.0)
    .flex_shrink(0.0);

    let seed_idx = SeedPreset::ALL
        .iter()
        .position(|p| *p == state.seed)
        .unwrap_or(0);
    let seed_options: Vec<String> = SeedPreset::ALL
        .into_iter()
        .map(|p| p.label().to_owned())
        .collect();

    let density_seg = segmented(
        NodeKey::named("demo-density-seg"),
        SegmentedStyle::Standard,
        Some(usize::from(d == Density::Compact)),
        theme,
        vec![
            SegmentedItem::new()
                .label("Default")
                .on_click(|| DemoMsg::SetDensity(Density::Default)),
            SegmentedItem::new()
                .label("Compact")
                .on_click(|| DemoMsg::SetDensity(Density::Compact)),
        ],
    )
    .w(172.0)
    .flex_shrink(0.0);

    let width_idx = WidthPreview::ALL
        .iter()
        .position(|w| *w == state.width_preview)
        .unwrap_or(0);
    let width_options = vec![
        "Auto (Window Width)".to_owned(),
        "Expanded (Full Canvas)".to_owned(),
        "Medium (720 px)".to_owned(),
        "Compact (420 px)".to_owned(),
    ];

    let data_seg = segmented(
        NodeKey::named("demo-data-seg"),
        SegmentedStyle::Standard,
        Some(usize::from(mode == DataMode::WorstCase)),
        theme,
        vec![
            SegmentedItem::new()
                .label("Curated")
                .on_click(|| DemoMsg::SetDataMode(DataMode::Normal)),
            SegmentedItem::new()
                .label("Worst")
                .on_click(|| DemoMsg::SetDataMode(DataMode::WorstCase)),
        ],
    )
    .w(164.0)
    .flex_shrink(0.0);

    let studio_group = preferences_group(
        theme,
        PreferencesGroup::new()
            .title("Live Environment")
            .description("Switch scheme, dynamic wallpaper seed, density, viewport width, and worst-case copy in real time.")
            .density(d)
            .row(action_row(
                theme,
                ctx,
                ActionRow::new("demo-row-scheme", "Color Scheme")
                    .subtitle("Distinct Dark and Light tonal surface ladders")
                    .icon(Icon::Contrast)
                    .density(d)
                    .trailing(variant_seg),
            ))
            .row(combo_row(
                theme,
                ctx,
                ComboRow::new(
                    "demo-row-seed",
                    "Wallpaper Seed",
                    seed_options,
                    seed_idx,
                    |i| DemoMsg::SetSeed(SeedPreset::ALL[i.min(SeedPreset::ALL.len() - 1)]),
                )
                .subtitle("Derives a full 28-role Material 3 tonal-spot scheme")
                .icon(Icon::Palette)
                .density(d),
            ))
            .row(action_row(
                theme,
                ctx,
                ActionRow::new("demo-row-density", "Density Tier")
                    .subtitle("Default for forms; Compact for data-dense surfaces")
                    .icon(Icon::Tune)
                    .density(d)
                    .trailing(density_seg),
            ))
            .row(combo_row(
                theme,
                ctx,
                ComboRow::new(
                    "demo-row-width",
                    "Viewport Frame",
                    width_options,
                    width_idx,
                    |i| {
                        DemoMsg::SetWidthPreview(
                            WidthPreview::ALL[i.min(WidthPreview::ALL.len() - 1)],
                        )
                    },
                )
                .subtitle("Preview responsive Expanded, Medium, and Compact widths")
                .icon(Icon::Monitor)
                .density(d),
            ))
            .row(action_row(
                theme,
                ctx,
                ActionRow::new("demo-row-data", "Copy Dataset")
                    .subtitle("Stress-test truncation, long identifiers, and missing subtitles")
                    .icon(Icon::Notes)
                    .density(d)
                    .trailing(data_seg),
            ))
            .row(switch_row(
                theme,
                ctx,
                SwitchRow::new(
                    "demo-row-inspector",
                    "Show Token Inspector",
                    state.show_inspector,
                    || DemoMsg::ToggleInspector,
                )
                .subtitle("Dock a trailing inspector pane on Expanded windows")
                .icon(Icon::Info)
                .density(d),
            )),
    );

    // Quick-jump directory into the gallery's chapters.
    let jump_rows = [
        (
            DemoPage::Chrome,
            "HeaderBar, ToolbarView, ViewSwitcher & Clamp",
        ),
        (
            DemoPage::Preferences,
            "PreferencesGroup, ActionRow, SwitchRow, ComboRow, SpinRow & ExpanderRow",
        ),
        (
            DemoPage::Collections,
            "CardGrid progressive disclosure, dense tables, virtual_list & console_view",
        ),
        (
            DemoPage::Overlays,
            "Tooltip warm handoff, PopoverMenu, ToastOverlay & AlertDialog",
        ),
    ];
    let mut chapter_group = PreferencesGroup::new()
        .title("Explore Primitives")
        .description("Each chapter isolates a triton-kit family with interactive state and keyboard navigation.")
        .density(d)
        .header_suffix(button(
            theme,
            ctx.widgets(),
            Button::new("demo-overview-toast", "Test Toast")
                .tone(ButtonTone::Tonal)
                .size(ButtonSize::S)
                .lead_icon(Icon::Notifications)
                .on_click(|| DemoMsg::undo_toast("Balanced Futura studio ready")),
        ));

    for (page, desc) in jump_rows {
        chapter_group = chapter_group.row(action_row(
            theme,
            ctx,
            ActionRow::new(format!("demo-jump-{}", page.slug()), page.title())
                .subtitle(desc)
                .icon(page.icon())
                .activatable(true)
                .density(d)
                .on_click(move || DemoMsg::SelectPage(page)),
        ));
    }

    preferences_page(
        theme,
        ctx,
        PreferencesPage::new("demo-scroll-overview")
            .density(d)
            .group(heading)
            .group(metrics)
            .group(studio_group)
            .group(preferences_group(theme, chapter_group)),
    )
}

fn metric_card<M>(label: &str, value: &str, sub: &str, theme: &Theme) -> Element<M> {
    let s = &theme.scheme;
    grounded_card(theme)
        .p(Edges::xy(14.0, 12.0))
        .gap(2.0)
        .child(text(label, TypeStyle::LABEL_S, s.on_surface_variant).truncate())
        .child(
            text(
                value,
                FontSpec::from(TypeStyle::TITLE_L).tabular(),
                s.on_surface,
            )
            .truncate(),
        )
        .child(
            text(
                sub,
                FontSpec::from(TypeStyle::BODY_S).tabular(),
                s.on_surface_variant,
            )
            .truncate(),
        )
}
