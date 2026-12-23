//! Layout & Chrome page: `ToolbarView` (`Flat` / `Raised` / `FloatingHud`),
//! true 3-slot optical `HeaderBar`, `ViewSwitcher` + `ViewStack`, and `Clamp`.

use crate::pages::grounded_card;
use crate::{DemoMsg, DemoState};
use triton_design::icon::Icon;
use triton_design::material;
use triton_design::shape::{CORNER_SMOOTHING, RADII, SPACE};
use triton_design::typography::TypeStyle;
use triton_engine::ViewContext;
use triton_engine::style::{Edges, FontSpec};
use triton_engine::ui::{Element, NodeKey, box_, col, row, text};
use triton_kit::{
    ActionRow, Button, ButtonSize, ButtonTone, Clamp, HeaderBar, IconButton, PreferencesGroup,
    PreferencesPage, SegmentedItem, SegmentedStyle, SwitchRow, Theme, ToolbarStyle, ToolbarView,
    ViewStack, ViewSwitcher, ViewSwitcherItem, action_row, button, header_bar, icon_button,
    preferences_group, preferences_page, segmented, switch_row, toolbar_view, view_stack,
    view_switcher,
};

pub fn view(state: &DemoState, theme: &Theme, ctx: &mut ViewContext<'_>) -> Element<DemoMsg> {
    let s = &theme.scheme;
    let d = state.density;
    let mode = state.data_mode;

    // 1. Live embedded ToolbarView preview showing Flat / Raised / FloatingHud.
    let style_idx = match state.toolbar_preview_style {
        ToolbarStyle::Flat => 0,
        ToolbarStyle::Raised => 1,
        ToolbarStyle::FloatingHud => 2,
    };
    let style_seg = segmented(
        NodeKey::named("demo-chrome-style-seg"),
        SegmentedStyle::Standard,
        Some(style_idx),
        theme,
        vec![
            SegmentedItem::new()
                .label("Flat")
                .on_click(|| DemoMsg::SetToolbarStyle(ToolbarStyle::Flat)),
            SegmentedItem::new()
                .label("Raised")
                .on_click(|| DemoMsg::SetToolbarStyle(ToolbarStyle::Raised)),
            SegmentedItem::new()
                .label("Floating")
                .on_click(|| DemoMsg::SetToolbarStyle(ToolbarStyle::FloatingHud)),
        ],
    )
    .w(240.0)
    .flex_shrink(0.0);

    let preview_add = icon_button(
        theme,
        ctx.widgets(),
        IconButton::new("demo-preview-hb-add", Icon::Add)
            .tone(ButtonTone::Text)
            .size(ButtonSize::S)
            .on_click(|| DemoMsg::toast("Leading toolbar action clicked")),
    );

    let preview_hb = header_bar(
        theme,
        ctx,
        HeaderBar::new("demo-preview-hb")
            .density(d)
            .title(mode.pick(
                "Document Workspace",
                "ExtremelyLongWorkspaceTitleThatMustCenterOpticallyWithoutCollidingWithControls",
            ))
            .subtitle(mode.pick("Optical 3-slot centering", "subtitle-segment-01"))
            .draggable(false)
            .show_window_controls(true)
            .start(preview_add),
    );

    let preview_body = col()
        .w_full()
        .flex_1()
        .bg(s.surface)
        .p(Edges::xy(SPACE[3], SPACE[3]))
        .gap(SPACE[1])
        .items_center()
        .justify_center()
        .child(text(
            match state.toolbar_preview_style {
                ToolbarStyle::Flat if !state.toolbar_preview_scrolled => {
                    "Flat at rest — header stays borderless until content scrolls underneath"
                }
                ToolbarStyle::Flat => {
                    "Scrolled state — frosted Glass bar + calibrated 1px hairline appear"
                }
                ToolbarStyle::Raised => {
                    "Raised style — persistent subtle frosted separation above dense canvases"
                }
                ToolbarStyle::FloatingHud => {
                    "Floating HUD — pill bar floats cleanly over full-bleed media or VM viewports"
                }
            },
            TypeStyle::BODY_M,
            s.on_surface_variant,
        ))
        .child(
            text(
                "Empty header space supports CSD drag-to-move and double-click maximize in live windows.",
                TypeStyle::BODY_S,
                s.on_surface_variant,
            )
            .truncate(),
        );

    let effective_toolbar_style =
        if state.toolbar_preview_style == ToolbarStyle::Flat && state.toolbar_preview_scrolled {
            ToolbarStyle::Raised
        } else {
            state.toolbar_preview_style
        };

    let preview_window = box_()
        .w_full()
        .h(180.0)
        .rounded(RADII.md)
        .smoothing(CORNER_SMOOTHING)
        .bg(s.surface)
        .border(1.0, material::border(theme.variant))
        .shadow(material::card_shadow(theme.variant))
        .clip()
        .child(toolbar_view(
            theme,
            ctx,
            ToolbarView::new("demo-preview-toolbar", preview_body)
                .style(effective_toolbar_style)
                .top_bar(preview_hb),
        ));

    let toolbar_controls = preferences_group(
        theme,
        PreferencesGroup::new()
            .title("ToolbarView & HeaderBar")
            .description("True 3-slot optical centering with automatic scroll-under frosting.")
            .density(d)
            .row(action_row(
                theme,
                ctx,
                ActionRow::new("demo-chrome-style-row", "Toolbar Style")
                    .subtitle("Switch between Flat, Raised, and FloatingHud modes")
                    .icon(Icon::Toolbar)
                    .density(d)
                    .trailing(style_seg),
            ))
            .row(switch_row(
                theme,
                ctx,
                SwitchRow::new(
                    "demo-chrome-scrolled-row",
                    "Simulate Scrolled Content",
                    state.toolbar_preview_scrolled,
                    || DemoMsg::ToggleToolbarScrolled,
                )
                .subtitle("Triggers the frosted scroll-under Glass header + hairline")
                .icon(Icon::BlurOn)
                .density(d),
            )),
    );

    // 2. ViewSwitcher + ViewStack live example.
    let switcher = view_switcher(
        theme,
        ctx,
        ViewSwitcher::new(
            "demo-chrome-switcher",
            vec![
                ViewSwitcherItem::new(
                    "demo-chrome-tab-0",
                    "Design",
                    state.chrome_stack_tab == 0,
                    || DemoMsg::SetChromeTab(0),
                )
                .icon(Icon::Palette),
                ViewSwitcherItem::new(
                    "demo-chrome-tab-1",
                    "Layout",
                    state.chrome_stack_tab == 1,
                    || DemoMsg::SetChromeTab(1),
                )
                .icon(Icon::GridView),
                ViewSwitcherItem::new(
                    "demo-chrome-tab-2",
                    "Behavior",
                    state.chrome_stack_tab == 2,
                    || DemoMsg::SetChromeTab(2),
                )
                .icon(Icon::Bolt),
            ],
        )
        .density(d),
    );

    let stack_panel = view_stack(
        ViewStack::new("demo-chrome-stack", state.chrome_stack_tab)
            .page(
                0,
                stack_card(
                    "Optical Centering & Restraint",
                    "Symmetric flex side tracks keep titles dead-center on Medium and Expanded windows, then yield cleanly to inline layout on Compact widths.",
                    theme,
                ),
            )
            .page(
                1,
                stack_card(
                    "Clamp Reading Width (720px)",
                    "Forms and preference pages stay comfortably readable on ultrawide displays without drifting edge-to-edge or hardcoding magic pixel widths.",
                    theme,
                ),
            )
            .page(
                2,
                stack_card(
                    "Zero-Boilerplate Fullscreen & Shortcuts",
                    "ApplicationWindow wires F11 fullscreen, 0px tiled corners, Ctrl+Q / Ctrl+W close, and Esc modal dismissal once for every app.",
                    theme,
                ),
            ),
    );

    let switcher_block = col()
        .w_full()
        .gap(SPACE[2])
        .items_center()
        .child(switcher)
        .child(stack_panel);

    // 3. Clamp width comparison strip.
    let clamp_demo = col()
        .w_full()
        .gap(SPACE[1])
        .child(
            row()
                .w_full()
                .px(d.pad_x())
                .justify_between()
                .items_center()
                .child(text("Clamp Reading Width", TypeStyle::LABEL_L, s.on_surface))
                .child(text(
                    "540px narrow · 720px default",
                    FontSpec::from(TypeStyle::BODY_S).tabular(),
                    s.on_surface_variant,
                )),
        )
        .child(
            Clamp::new(
                row()
                    .w_full()
                    .p(Edges::xy(14.0, 12.0))
                    .rounded(RADII.md)
                    .smoothing(CORNER_SMOOTHING)
                    .bg(s.surface_container)
                    .top_highlight(material::surface_rim(theme.variant))
                    .items_center()
                    .justify_between()
                    .gap(SPACE[2])
                    .child(
                        col()
                            .flex_1()
                            .min_w(0.0)
                            .gap(2.0)
                            .child(text(
                                "Narrow Clamp (540px)",
                                TypeStyle::LABEL_M,
                                s.on_surface,
                            ))
                            .child(
                                text(
                                    "Ideal for focused onboarding forms, auth prompts, and single-column readers.",
                                    TypeStyle::BODY_S,
                                    s.on_surface_variant,
                                )
                                .text_wrap(),
                            ),
                    )
                    .child(button(
                        theme,
                        ctx.widgets(),
                        Button::new("demo-chrome-toggle-insp", if state.show_inspector { "Hide Inspector" } else { "Show Inspector" })
                            .tone(ButtonTone::Tonal)
                            .size(ButtonSize::S)
                            .on_click(|| DemoMsg::ToggleInspector),
                    )),
            )
            .max_width(540.0)
            .padding_x(0.0)
            .build(),
        );

    preferences_page(
        theme,
        ctx,
        PreferencesPage::new("demo-scroll-chrome")
            .density(d)
            .group(preview_window)
            .group(toolbar_controls)
            .group(switcher_block)
            .group(clamp_demo),
    )
}

fn stack_card<M>(title: &str, body: &str, theme: &Theme) -> Element<M> {
    let s = &theme.scheme;
    grounded_card(theme)
        .p(Edges::xy(16.0, 14.0))
        .gap(SPACE[0])
        .child(text(title, TypeStyle::TITLE_M, s.on_surface))
        .child(text(body, TypeStyle::BODY_M, s.on_surface_variant).text_wrap())
}
