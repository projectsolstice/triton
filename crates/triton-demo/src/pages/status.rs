//! Status & Empty States page: `StatusPage` across Neutral, Accent, and Error
//! tones plus `loading_state`, switched via `ViewSwitcher`.

use crate::{DemoAlert, DemoMsg, DemoState};
use triton_design::icon::Icon;
use triton_design::material;
use triton_design::shape::{CORNER_SMOOTHING, RADII, SPACE};
use triton_engine::ViewContext;
use triton_engine::style::Edges;
use triton_engine::ui::{Element, col};
use triton_kit::{
    Button, ButtonTone, Clamp, StatusPage, StatusTone, Theme, ViewSwitcher, ViewSwitcherItem,
    button, loading_state, status_page, view_switcher,
};

pub fn view(state: &DemoState, theme: &Theme, ctx: &mut ViewContext<'_>) -> Element<DemoMsg> {
    let s = &theme.scheme;
    let d = state.density;
    let mode = state.data_mode;

    let switcher = view_switcher(
        theme,
        ctx,
        ViewSwitcher::new(
            "demo-status-switcher",
            vec![
                ViewSwitcherItem::new(
                    "demo-status-tab-0",
                    "Neutral",
                    state.status_tab == 0,
                    || DemoMsg::SetStatusTab(0),
                )
                .icon(Icon::FolderOpen),
                ViewSwitcherItem::new("demo-status-tab-1", "Accent", state.status_tab == 1, || {
                    DemoMsg::SetStatusTab(1)
                })
                .icon(Icon::CloudDone),
                ViewSwitcherItem::new("demo-status-tab-2", "Error", state.status_tab == 2, || {
                    DemoMsg::SetStatusTab(2)
                })
                .icon(Icon::Error),
                ViewSwitcherItem::new(
                    "demo-status-tab-3",
                    "Loading",
                    state.status_tab == 3,
                    || DemoMsg::SetStatusTab(3),
                )
                .icon(Icon::ProgressActivity),
            ],
        )
        .density(d),
    );

    let stage = match state.status_tab {
        0 => status_page(
            theme,
            StatusPage::new(mode.pick(
                "No Workspaces Yet",
                "No Configured Workspaces Found in /var/home/sid/.local/share/triton/workspaces",
            ))
            .icon(Icon::FolderOpen)
            .tone(StatusTone::Neutral)
            .description(mode.pick(
                "Create a sandboxed environment to start building, testing, and snapshotting your desktop setup.",
                "Create a sandboxed environment to verify wrapped multi-line descriptions stay centered and balanced inside the 380px optical column.",
            ))
            .action(button(
                theme,
                ctx.widgets(),
                Button::new("demo-status-create", "New Workspace")
                    .tone(ButtonTone::Filled)
                    .lead_icon(Icon::Add)
                    .on_click(|| DemoMsg::toast("Created new workspace")),
            ))
            .action(button(
                theme,
                ctx.widgets(),
                Button::new("demo-status-import", "Import…")
                    .tone(ButtonTone::Tonal)
                    .on_click(|| DemoMsg::toast("Opened import flow")),
            )),
        ),
        1 => status_page(
            theme,
            StatusPage::new("System Image Up to Date")
                .icon(Icon::CloudDone)
                .tone(StatusTone::Accent)
                .description("Mercury OS 43.20261223 is verified, signed, and running cleanly with zero staged updates.")
                .action(button(
                    theme,
                    ctx.widgets(),
                    Button::new("demo-status-check", "Check Again")
                        .tone(ButtonTone::Tonal)
                        .lead_icon(Icon::Sync)
                        .on_click(|| DemoMsg::toast("Image verified — no updates")),
                )),
        ),
        2 => status_page(
            theme,
            StatusPage::new("Connection Interrupted")
                .icon(Icon::Error)
                .tone(StatusTone::Error)
                .description("Could not reach the remote build cache at registry.projectsolstice.org. Check your Tailscale route and retry.")
                .action(button(
                    theme,
                    ctx.widgets(),
                    Button::new("demo-status-retry", "Retry Connection")
                        .tone(ButtonTone::Filled)
                        .lead_icon(Icon::RestartAlt)
                        .on_click(|| DemoMsg::toast("Reconnecting…")),
                ))
                .action(button(
                    theme,
                    ctx.widgets(),
                    Button::new("demo-status-reset-net", "Reset Route")
                        .tone(ButtonTone::Destructive)
                        .on_click(|| DemoMsg::OpenAlert(DemoAlert::Destructive)),
                )),
        ),
        _ => loading_state("Synchronizing package metadata…", theme, ctx.anim),
    };

    col()
        .w_full()
        .flex_1()
        .p(Edges::all(SPACE[3]))
        .gap(SPACE[3])
        .items_center()
        .child(switcher)
        .child(
            Clamp::new(
                col()
                    .w_full()
                    .min_h(360.0)
                    .rounded(RADII.lg)
                    .smoothing(CORNER_SMOOTHING)
                    .bg(s.surface_container)
                    .top_highlight(material::surface_rim(theme.variant))
                    .shadow(material::card_shadow(theme.variant))
                    .child(stage),
            )
            .padding_x(0.0)
            .build(),
        )
}
