//! Navigation page: interactive multi-level `NavigationView` drill-in stack
//! with automatic `HeaderBar` back button, `Alt+Left` / `Esc` / mouse-back pop,
//! and spring slide/fade transitions.

use crate::{DemoMsg, DemoState};
use triton_design::icon::Icon;
use triton_design::shape::SPACE;
use triton_design::typography::TypeStyle;
use triton_engine::ViewContext;
use triton_engine::style::FontSpec;
use triton_engine::ui::{Element, col, row, text};
use triton_kit::{
    ActionRow, Button, ButtonSize, ButtonTone, NavigationView, PreferencesGroup, PreferencesPage,
    StatusPage, StatusTone, Theme, action_row, button, navigation_view, preferences_group,
    preferences_page, status_page,
};

/// Pages pushed onto the demo's interactive [`triton_kit::NavigationStack`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NavDemoPage {
    Root,
    WorkspaceProfile,
    NetworkPolicy,
    FirewallSummary,
}

impl NavDemoPage {
    pub const fn title(self) -> &'static str {
        match self {
            Self::Root => "Navigation Stack",
            Self::WorkspaceProfile => "Workspace Profile",
            Self::NetworkPolicy => "Network Policy",
            Self::FirewallSummary => "Firewall Rules",
        }
    }

    pub const fn subtitle(self) -> &'static str {
        match self {
            Self::Root => "Level 1 of 4 · Click a row to push",
            Self::WorkspaceProfile => "Level 2 of 4 · Back, Esc, or Alt+Left to pop",
            Self::NetworkPolicy => "Level 3 of 4 · Deep drill-in hierarchy",
            Self::FirewallSummary => "Level 4 of 4 · Leaf detail view",
        }
    }
}

pub fn view(state: &DemoState, theme: &Theme, ctx: &mut ViewContext<'_>) -> Element<DemoMsg> {
    let d = state.density;
    let s = &theme.scheme;
    let current = *state.nav_stack.current();
    let depth = state.nav_stack.depth();
    let can_pop = state.nav_stack.can_pop();

    let breadcrumb = state
        .nav_stack
        .pages()
        .iter()
        .map(|p| p.title())
        .collect::<Vec<_>>()
        .join("  ›  ");

    let trail_strip = row()
        .w_full()
        .px(d.pad_x())
        .justify_between()
        .items_center()
        .gap(SPACE[2])
        .child(text(breadcrumb, TypeStyle::LABEL_M, s.on_surface_variant).truncate())
        .child(text(
            format!("Depth {depth}"),
            FontSpec::from(TypeStyle::LABEL_S).tabular(),
            s.primary,
        ));

    let body = match current {
        NavDemoPage::Root => preferences_page(
            theme,
            ctx,
            PreferencesPage::new("demo-nav-scroll-root")
                .density(d)
                .group(trail_strip)
                .group(preferences_group(
                    theme,
                    PreferencesGroup::new()
                        .title("Drill-in Hierarchy")
                        .description("NavigationView automatically renders the HeaderBar back button and binds Esc, Alt+Left, and mouse-back.")
                        .density(d)
                        .row(action_row(
                            theme,
                            ctx,
                            ActionRow::new("demo-nav-push-profile", "Workspace Profile")
                                .subtitle("Push level 2: display scaling, environment variables, and shell hooks")
                                .icon(Icon::DesktopWindows)
                                .activatable(true)
                                .density(d)
                                .on_click(|| DemoMsg::NavPush(NavDemoPage::WorkspaceProfile)),
                        ))
                        .row(action_row(
                            theme,
                            ctx,
                            ActionRow::new("demo-nav-push-network", "Network Policy")
                                .subtitle("Jump directly to level 3: egress rules and Tailscale routes")
                                .icon(Icon::Lan)
                                .activatable(true)
                                .density(d)
                                .on_click(|| DemoMsg::NavPush(NavDemoPage::NetworkPolicy)),
                        )),
                )),
        ),
        NavDemoPage::WorkspaceProfile => preferences_page(
            theme,
            ctx,
            PreferencesPage::new("demo-nav-scroll-profile")
                .density(d)
                .group(trail_strip)
                .group(preferences_group(
                    theme,
                    PreferencesGroup::new()
                        .title("Workspace Profile")
                        .description("Press Alt+Left, Esc, or the HeaderBar back arrow to return.")
                        .density(d)
                        .row(action_row(
                            theme,
                            ctx,
                            ActionRow::new("demo-nav-push-net-from-prof", "Network Policy")
                                .subtitle("Continue drilling into outbound routing and DNS")
                                .icon(Icon::Public)
                                .activatable(true)
                                .density(d)
                                .on_click(|| DemoMsg::NavPush(NavDemoPage::NetworkPolicy)),
                        ))
                        .row(action_row(
                            theme,
                            ctx,
                            ActionRow::new("demo-nav-pop-root-1", "Return to Root")
                                .subtitle("Pop one level back to Navigation Stack")
                                .icon(Icon::ArrowBack)
                                .density(d)
                                .on_click(|| DemoMsg::NavPop),
                        )),
                )),
        ),
        NavDemoPage::NetworkPolicy => preferences_page(
            theme,
            ctx,
            PreferencesPage::new("demo-nav-scroll-net")
                .density(d)
                .group(trail_strip)
                .group(preferences_group(
                    theme,
                    PreferencesGroup::new()
                        .title("Network Policy")
                        .density(d)
                        .row(action_row(
                            theme,
                            ctx,
                            ActionRow::new("demo-nav-push-fw", "Firewall Rules")
                                .subtitle("Inspect active ingress/egress posture")
                                .icon(Icon::VpnKey)
                                .activatable(true)
                                .density(d)
                                .on_click(|| DemoMsg::NavPush(NavDemoPage::FirewallSummary)),
                        )),
                )),
        ),
        NavDemoPage::FirewallSummary => col().w_full().flex_1().child(status_page(
            theme,
            StatusPage::new("All Egress Rules Verified")
                .icon(Icon::CheckCircle)
                .tone(StatusTone::Accent)
                .description("You reached the leaf detail view. Pop one level or jump straight back to the root of the stack.")
                .action(button(
                    theme,
                    ctx.widgets(),
                    Button::new("demo-nav-pop-one", "Back One Level")
                        .tone(ButtonTone::Tonal)
                        .size(ButtonSize::M)
                        .lead_icon(Icon::ArrowBack)
                        .on_click(|| DemoMsg::NavPop),
                ))
                .action(button(
                    theme,
                    ctx.widgets(),
                    Button::new("demo-nav-pop-all", "Return to Root")
                        .tone(ButtonTone::Filled)
                        .size(ButtonSize::M)
                        .on_click(|| DemoMsg::NavPopToRoot),
                )),
        )),
    };

    let mut nav = NavigationView::new("demo-nav-view", current.title(), depth, body, || {
        DemoMsg::NavPop
    })
    .subtitle(current.subtitle())
    .density(d)
    .show_window_controls(false);

    if can_pop {
        nav = nav.header_end(button(
            theme,
            ctx.widgets(),
            Button::new("demo-nav-reset", "Root")
                .tone(ButtonTone::Text)
                .size(ButtonSize::S)
                .on_click(|| DemoMsg::NavPopToRoot),
        ));
    }

    navigation_view(theme, ctx, nav)
}
