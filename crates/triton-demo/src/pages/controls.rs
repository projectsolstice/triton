//! Buttons & Controls page: state matrix across tones, sizes, optical
//! asymmetric icon padding, switches, tri-state checkboxes, chips, sliders,
//! and sculptural M3E wave progress controls.

use crate::pages::grounded_card;
use crate::{DemoAlert, DemoMsg, DemoState};
use triton_design::icon::Icon;
use triton_design::shape::SPACE;
use triton_design::typography::TypeStyle;
use triton_engine::ViewContext;
use triton_engine::style::{Edges, FontSpec};
use triton_engine::ui::{Element, NodeKey, col, row, text};
use triton_kit::{
    Button, ButtonSize, ButtonTone, CheckState, Checkbox, Chip, ChipKind, IconButton,
    PreferencesPage, Progress, SegmentedItem, SegmentedStyle, Slider, Switch, Theme, WavySlider,
    button, checkbox, chip, icon_button, preferences_page, segmented, slider, switch,
    wavy_progress, wavy_ring, wavy_slider,
};

pub fn view(state: &DemoState, theme: &Theme, ctx: &mut ViewContext<'_>) -> Element<DemoMsg> {
    let s = &theme.scheme;
    let d = state.density;
    let mode = state.data_mode;

    // 1. Button emphasis & optical padding matrix.
    let btn_tones = row()
        .w_full()
        .gap(SPACE[1])
        .items_center()
        .child(button(
            theme,
            ctx.widgets(),
            Button::new("demo-btn-filled", mode.pick("Primary", "Commit Changes"))
                .tone(ButtonTone::Filled)
                .lead_icon(Icon::Check)
                .on_click(|| DemoMsg::toast("Primary Filled action")),
        ))
        .child(button(
            theme,
            ctx.widgets(),
            Button::new("demo-btn-tonal", "Tonal")
                .tone(ButtonTone::Tonal)
                .lead_icon(Icon::Add)
                .on_click(|| DemoMsg::toast("Secondary Tonal action")),
        ))
        .child(button(
            theme,
            ctx.widgets(),
            Button::new("demo-btn-outlined", "Outlined")
                .tone(ButtonTone::Outlined)
                .on_click(|| DemoMsg::toast("Outlined action")),
        ))
        .child(button(
            theme,
            ctx.widgets(),
            Button::new("demo-btn-text", "Text")
                .tone(ButtonTone::Text)
                .on_click(|| DemoMsg::toast("Low-emphasis Text action")),
        ))
        .child(button(
            theme,
            ctx.widgets(),
            Button::new("demo-btn-destructive", "Delete")
                .tone(ButtonTone::Destructive)
                .lead_icon(Icon::Delete)
                .on_click(|| DemoMsg::OpenAlert(DemoAlert::Destructive)),
        ));

    let btn_states = row()
        .w_full()
        .gap(SPACE[1])
        .items_center()
        .child(button(
            theme,
            ctx.widgets(),
            Button::new("demo-btn-small", "Small")
                .tone(ButtonTone::Tonal)
                .size(ButtonSize::S)
                .trail_icon(Icon::ChevronRight)
                .on_click(|| DemoMsg::toast("Small button clicked")),
        ))
        .child(button(
            theme,
            ctx.widgets(),
            Button::new("demo-btn-disabled", "Disabled")
                .tone(ButtonTone::Filled)
                .disabled(true),
        ))
        .child(icon_button(
            theme,
            ctx.widgets(),
            IconButton::new("demo-ibtn-star", Icon::Star)
                .toggled(state.ctrl_starred)
                .tone(ButtonTone::Neutral)
                .size(ButtonSize::M)
                .on_click(|| DemoMsg::ToggleCtrlStarred),
        ))
        .child(icon_button(
            theme,
            ctx.widgets(),
            IconButton::new("demo-ibtn-pin", Icon::PushPin)
                .toggled(state.ctrl_pinned)
                .tone(ButtonTone::Tonal)
                .size(ButtonSize::M)
                .on_click(|| DemoMsg::ToggleCtrlPinned),
        ))
        .child(icon_button(
            theme,
            ctx.widgets(),
            IconButton::new("demo-ibtn-disabled", Icon::Lock)
                .tone(ButtonTone::Neutral)
                .size(ButtonSize::M)
                .disabled(true),
        ));

    let buttons_card = surface_card(
        "Buttons & Icon Controls",
        "Pill-to-10px press morphs (PRESS_SCALE = 0.97), asymmetric icon optical padding, and strict single-Filled emphasis.",
        col()
            .w_full()
            .gap(SPACE[2])
            .child(btn_tones)
            .child(btn_states),
        theme,
    );

    // 2. Selection controls: Switch, Tri-state Checkbox, Chips, Segmented.
    let checks = row()
        .w_full()
        .gap(SPACE[3])
        .items_center()
        .child(labeled_inline(
            "Switch",
            switch(
                Switch {
                    key: NodeKey::named("demo-ctrl-switch"),
                    checked: state.ctrl_switch,
                    disabled: false,
                },
                theme,
                ctx.widgets(),
                || DemoMsg::ToggleCtrlSwitch,
            ),
            theme,
        ))
        .child(labeled_inline(
            match state.ctrl_check {
                CheckState::Unchecked => "Unchecked",
                CheckState::Checked => "Checked",
                CheckState::Indeterminate => "Indeterminate",
            },
            checkbox(
                Checkbox {
                    key: NodeKey::named("demo-ctrl-checkbox"),
                    state: state.ctrl_check,
                    disabled: false,
                },
                theme,
                ctx.widgets(),
                || DemoMsg::CycleCtrlCheck,
            ),
            theme,
        ))
        .child(labeled_inline(
            "Disabled",
            checkbox(
                Checkbox {
                    key: NodeKey::named("demo-ctrl-checkbox-dis"),
                    state: CheckState::Checked,
                    disabled: true,
                },
                theme,
                ctx.widgets(),
                || DemoMsg::Noop,
            ),
            theme,
        ));

    let chips_row = row()
        .w_full()
        .gap(SPACE[1])
        .items_center()
        .child(chip(
            theme,
            Chip {
                key: NodeKey::named("demo-chip-tree"),
                label: "Tree view".to_owned(),
                kind: ChipKind::Filter,
                selected: state.ctrl_chip_tree,
                icon: Some(Icon::AccountTree),
                on_click: Some((|| DemoMsg::ToggleChipTree).into()),
            },
        ))
        .child(chip(
            theme,
            Chip {
                key: NodeKey::named("demo-chip-all"),
                label: "All users".to_owned(),
                kind: ChipKind::Filter,
                selected: state.ctrl_chip_all,
                icon: Some(Icon::Person),
                on_click: Some((|| DemoMsg::ToggleChipAll).into()),
            },
        ))
        .child(
            segmented(
                NodeKey::named("demo-ctrl-seg"),
                SegmentedStyle::Standard,
                Some(state.ctrl_seg_idx),
                theme,
                vec![
                    SegmentedItem::new()
                        .label("Calm")
                        .on_click(|| DemoMsg::SetCtrlSeg(0)),
                    SegmentedItem::new()
                        .label("Balanced")
                        .on_click(|| DemoMsg::SetCtrlSeg(1)),
                    SegmentedItem::new()
                        .label("Dense")
                        .on_click(|| DemoMsg::SetCtrlSeg(2)),
                ],
            )
            .w(264.0)
            .flex_shrink(0.0),
        );

    let selection_card = surface_card(
        "Selection Controls",
        "Switches apply immediately; checkboxes represent multi-select or deferred-save choices.",
        col().w_full().gap(SPACE[2]).child(checks).child(chips_row),
        theme,
    );

    // 3. Sliders & M3E sculptural Wave progress (static 0fps at rest!).
    let slider_pct = format!("{:.0}%", state.ctrl_slider * 100.0);
    let wavy_pct = format!("{:.0}%", state.ctrl_wavy * 100.0);

    let slider_row = row()
        .w_full()
        .gap(SPACE[2])
        .items_center()
        .child(
            col()
                .w(110.0)
                .flex_shrink(0.0)
                .child(text("Standard", TypeStyle::LABEL_M, s.on_surface))
                .child(text(
                    slider_pct,
                    FontSpec::from(TypeStyle::BODY_S).tabular(),
                    s.on_surface_variant,
                )),
        )
        .child(slider(
            Slider::new(NodeKey::named("demo-ctrl-slider"), state.ctrl_slider, 240.0),
            theme,
            ctx.widgets(),
            DemoMsg::SetCtrlSlider,
        ));

    let wavy_row = row()
        .w_full()
        .gap(SPACE[2])
        .items_center()
        .child(
            col()
                .w(110.0)
                .flex_shrink(0.0)
                .child(text("Wavy Slider", TypeStyle::LABEL_M, s.on_surface))
                .child(text(
                    wavy_pct,
                    FontSpec::from(TypeStyle::BODY_S).tabular(),
                    s.on_surface_variant,
                )),
        )
        .child(wavy_slider(
            WavySlider::new(NodeKey::named("demo-ctrl-wavy"), state.ctrl_wavy, 240.0),
            theme,
            ctx.widgets(),
            DemoMsg::SetCtrlWavy,
        ));

    let progress_row = row()
        .w_full()
        .gap(SPACE[3])
        .items_center()
        .child(
            col()
                .flex_1()
                .min_w(0.0)
                .gap(SPACE[0])
                .child(text(
                    "Static Sculptural Wave (0 fps at rest)",
                    TypeStyle::BODY_S,
                    s.on_surface_variant,
                ))
                .child(wavy_progress(
                    NodeKey::named("demo-ctrl-wave-bar"),
                    260.0,
                    6.0,
                    Progress::Determinate(state.ctrl_slider),
                    theme,
                    ctx.anim,
                )),
        )
        .child(wavy_ring(36.0, 3.0, 1.0, theme, ctx.anim));

    let sliders_card = surface_card(
        "Continuous & Progress Controls",
        "Tabular Google Sans Flex readouts paired with calm M3E wave geometry.",
        col()
            .w_full()
            .gap(SPACE[2])
            .child(slider_row)
            .child(wavy_row)
            .child(progress_row),
        theme,
    );

    preferences_page(
        theme,
        ctx,
        PreferencesPage::new("demo-scroll-controls")
            .density(d)
            .group(buttons_card)
            .group(selection_card)
            .group(sliders_card),
    )
}

fn surface_card<M>(title: &str, description: &str, body: Element<M>, theme: &Theme) -> Element<M> {
    let s = &theme.scheme;
    col()
        .w_full()
        .gap(SPACE[1])
        .child(
            col()
                .w_full()
                .px(14.0)
                .gap(2.0)
                .child(text(title, TypeStyle::LABEL_L, s.on_surface))
                .child(text(description, TypeStyle::BODY_S, s.on_surface_variant).text_wrap()),
        )
        .child(grounded_card(theme).p(Edges::xy(16.0, 14.0)).child(body))
}

fn labeled_inline<M>(label: &str, control: Element<M>, theme: &Theme) -> Element<M> {
    row()
        .items_center()
        .gap(SPACE[1])
        .child(control)
        .child(text(label, TypeStyle::BODY_M, theme.scheme.on_surface))
}
