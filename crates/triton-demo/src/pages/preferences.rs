//! Preferences & Forms page: showcases `PreferencesPage`, `PreferencesGroup`,
//! and every typed Libadwaita row (`ActionRow` with hover-revealed secondary
//! actions, `SwitchRow`, `ComboRow`, `SpinRow`, `EntryRow`, `PasswordRow`,
//! `ExpanderRow` with nested sub-rows, `CheckRow`, `TextArea`, `SelectableText`).

use crate::pages::grounded_card;
use crate::{DemoMsg, DemoState};
use triton_design::icon::Icon;
use triton_design::shape::SPACE;
use triton_design::typography::TypeStyle;
use triton_engine::ViewContext;
use triton_engine::style::Edges;
use triton_engine::ui::{Element, text};
use triton_kit::{
    ActionRow, ButtonSize, ButtonTone, CheckRow, ComboRow, EntryRow, ExpanderRow, IconButton,
    PasswordRow, PreferencesGroup, PreferencesPage, SpinRow, SwitchRow, TextArea, Theme,
    action_row, check_row, combo_row, entry_row, expander_row, icon_button, password_row,
    preferences_group, preferences_page, selectable_text, spin_row, switch_row, text_area,
};

pub const RENDER_ENGINES: [&str; 4] = [
    "Vulkan · Low Latency",
    "OpenGL ES 3.2 · Compatible",
    "Software · Deterministic",
    "Auto (Hardware Preferred)",
];

pub fn view(state: &DemoState, theme: &Theme, ctx: &mut ViewContext<'_>) -> Element<DemoMsg> {
    let d = state.density;
    let mode = state.data_mode;
    let s = &theme.scheme;

    // 1. General toggles & pickers (ActionRow + hover actions, SwitchRow, ComboRow, SpinRow).
    let copy_btn = icon_button(
        theme,
        ctx.widgets(),
        IconButton::new("demo-pref-hover-copy", Icon::ContentCopy)
            .tone(ButtonTone::Text)
            .size(ButtonSize::S)
            .on_click(|| DemoMsg::toast("Copied profile identifier")),
    );
    let edit_btn = icon_button(
        theme,
        ctx.widgets(),
        IconButton::new("demo-pref-hover-edit", Icon::Edit)
            .tone(ButtonTone::Text)
            .size(ButtonSize::S)
            .on_click(|| DemoMsg::toast("Opened quick rename")),
    );

    let general_group = preferences_group(
        theme,
        PreferencesGroup::new()
            .title("Session & Display")
            .description("Connected 16px/4px squircle rows with 1px top specular rim and zero wireframe borders.")
            .density(d)
            .row(action_row(
                theme,
                ctx,
                ActionRow::new(
                    "demo-pref-action",
                    mode.pick(
                        "Active Display Profile",
                        "workstation-display-profile-4k-fractional-175-calibrated-srgb-icc-v2",
                    ),
                )
                .subtitle(mode.pick(
                    "Hover this row to reveal secondary quick actions",
                    "Hover this row to verify hover-revealed buttons stay stable while moving the pointer",
                ))
                .icon(Icon::Monitor)
                .hover_action(copy_btn)
                .hover_action(edit_btn)
                .activatable(true)
                .density(d)
                .on_click(|| DemoMsg::toast("Opened Display Profile")),
            ))
            .row(switch_row(
                theme,
                ctx,
                SwitchRow::new(
                    "demo-pref-switch-hdr",
                    mode.pick("Adaptive Wallpaper Tinting", "Adaptive Wallpaper Tinting & Real-Time Surface Luminance Extraction"),
                    state.pref_wallpaper_tint,
                    || DemoMsg::TogglePrefWallpaperTint,
                )
                .subtitle("Derives Mica and tonal surfaces from the active backdrop")
                .icon(Icon::Wallpaper)
                .density(d),
            ))
            .row(combo_row(
                theme,
                ctx,
                ComboRow::new(
                    "demo-pref-combo-renderer",
                    "Compositor Backend",
                    RENDER_ENGINES.iter().map(|s| (*s).to_owned()).collect(),
                    state.pref_renderer_idx,
                    DemoMsg::SetPrefRenderer,
                )
                .subtitle("Engine-anchored Glass popover with arrow-key & Esc navigation")
                .icon(Icon::GraphicsCard)
                .density(d),
            ))
            .row(spin_row(
                theme,
                ctx,
                SpinRow::new(
                    "demo-pref-spin-scale",
                    "Interface Scale",
                    state.pref_scale_pct,
                    100.0,
                    250.0,
                    DemoMsg::SetPrefScale,
                )
                .subtitle("Tabular Google Sans Flex readout — step with buttons or arrow keys")
                .icon(Icon::Contrast)
                .step(25.0)
                .suffix("%")
                .density(d),
            )),
    );

    // 2. Credentials & text entry (EntryRow, PasswordRow, ExpanderRow with nested rows).
    let entry_error = if state.pref_hostname.value.trim().is_empty() {
        Some("Hostname cannot be empty".to_owned())
    } else {
        None
    };
    let mut host_row = EntryRow::new(
        "demo-pref-entry-host",
        "Device Hostname",
        &state.pref_hostname,
        |ev| Some(DemoMsg::HostnameEvent(ev.clone())),
    )
    .placeholder("mercury-workstation")
    .icon(Icon::LaptopMac)
    .density(d);
    if let Some(err) = entry_error {
        host_row = host_row.error(err);
    }

    let pass_row = PasswordRow::new(
        "demo-pref-password",
        "Signing Passphrase",
        &state.pref_passphrase,
        |ev| Some(DemoMsg::PassphraseEvent(ev.clone())),
    )
    .placeholder("Enter passphrase…")
    .icon(Icon::Key)
    .density(d);

    let nested_vrr = switch_row(
        theme,
        ctx,
        SwitchRow::new(
            "demo-pref-nested-vrr",
            "Variable Refresh Rate",
            state.pref_vrr,
            || DemoMsg::TogglePrefVrr,
        )
        .subtitle("Synchronize output cadence to fullscreen applications")
        .density(d),
    );
    let nested_audit = check_row(
        CheckRow::new(
            "demo-pref-nested-audit",
            "Log Frame Timing Spikes",
            state.pref_frame_log,
            || DemoMsg::TogglePrefFrameLog,
        )
        .subtitle("Deferred diagnostic option using Checkbox instead of Switch")
        .density(d),
        theme,
        ctx.widgets(),
    );

    let expander = expander_row(
        theme,
        ctx,
        ExpanderRow::new("demo-pref-expander", "Advanced Compositor Tuning")
            .subtitle("Progressive disclosure — keeps rarely changed knobs out of primary view")
            .icon(Icon::Settings)
            .density(d)
            .child(nested_vrr)
            .child(nested_audit),
    );

    let identity_group = preferences_group(
        theme,
        PreferencesGroup::new()
            .title("Identity & Disclosure")
            .density(d)
            .row(entry_row(theme, ctx, host_row))
            .row(password_row(theme, ctx, pass_row))
            .row(expander),
    );

    // 3. Multi-line TextArea & SelectableText showcase.
    let notes_field = text_area(
        ctx,
        theme,
        &state.pref_notes,
        TextArea::new("demo-pref-notes", "Add release notes…")
            .min_height(92.0)
            .on_change(DemoMsg::NotesChanged),
    );
    let fingerprint = selectable_text(
        ctx,
        theme,
        "demo-pref-selectable",
        mode.pick(
            "SHA256:9f4b2c8e1d7a · mercury-workstation · Fedora bootc 43",
            "SHA256:9f4b2c8e1d7a00112233445566778899aabbccddeeff · ostree-image-signed:docker://ghcr.io/projectsolstice/mercury",
        ),
        TypeStyle::BODY_M,
        s.on_surface,
    );

    let notes_card = grounded_card(theme)
        .p(Edges::xy(14.0, 12.0))
        .gap(SPACE[2])
        .child(text("Notes (TextArea)", TypeStyle::LABEL_L, s.on_surface))
        .child(notes_field)
        .child(text(
            "Selectable System Fingerprint (SelectableText)",
            TypeStyle::LABEL_M,
            s.on_surface_variant,
        ))
        .child(fingerprint);

    preferences_page(
        theme,
        ctx,
        PreferencesPage::new("demo-scroll-preferences")
            .density(d)
            .group(general_group)
            .group(identity_group)
            .group(notes_card),
    )
}
