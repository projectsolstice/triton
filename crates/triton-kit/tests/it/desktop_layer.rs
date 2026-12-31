//! Integration tests for Phase 2 desktop-first Libadwaita-class `triton-kit`
//! primitives:
//! - #105: `HeaderBar`, `ToolbarView`, `Clamp`, `ViewSwitcher`
//! - #108: `Tooltip`, `Checkbox`/`CheckRow`, `StatusPage`, `ToastOverlay`/`ToastQueue`, `AlertDialog`
//! - #107: `PreferencesPage`, `PreferencesGroup`, `ActionRow`, `SwitchRow`, `ComboRow`,
//!   `SpinRow`, `EntryRow`, `PasswordRow`, `ExpanderRow`
//! - #106: `SplitView`, `NavigationStack`, `NavigationView`
//! - #113: `ApplicationWindow`, `LiveThemeWatcher`, `ApplicationHost`

use std::time::{Duration, Instant};

use triton_design::icon::Icon;
use triton_engine::{
    AppCommand, DesktopApp, DesktopWindow, HeadlessSession, InputEvent, Key, Modifiers, NodeKey,
    OverlayLayer, PointerButton, ResizeEdge, ViewContext, WindowSpec, box_, col, text,
};
use triton_kit::{
    ActionRow, AlertAction, AlertDialog, ApplicationHost, ApplicationWindow, Button, ButtonTone,
    CardGrid, CheckRow, CheckState, Checkbox, Clamp, CollectionCard, ComboRow, Density, EntryRow,
    ExpanderRow, FullscreenChrome, HeaderBar, IconButton, LiveThemeWatcher, NavigationStack,
    NavigationView, PasswordRow, PreferencesGroup, PreferencesPage, SpinRow, SplitNavItem,
    SplitSidebarEntry, SplitView, StatusPage, StatusTone, SwitchRow, TOOLTIP_OPEN_DELAY,
    TextInputState, Theme, Toast, ToastQueue, ToolbarStyle, ToolbarView, Tooltip, TritonApp,
    ViewStack, ViewSwitcher, ViewSwitcherItem, action_row, application_window, area_chart, button,
    card_grid, check_row, checkbox, clamp, combo_row, entry_row, expander_row, header_bar,
    icon_button, navigation_view, password_row, preferences_group, preferences_page, spin_row,
    split_view, status_page, switch_row, toolbar_view, view_stack, view_switcher,
    with_alert_dialog, with_toast_overlay, with_tooltip,
};

#[derive(Debug, Clone, PartialEq)]
enum Msg {
    SelectTab(usize),
    ToggleCheck,
    ToggleSwitch,
    PickCombo(usize),
    SpinChanged(f64),
    ActionClicked,
    HoverActionClicked,
    PopNav,
    DismissAlert,
    ConfirmAlert,
    DismissToast,
    OpenPrefs,
    NavBack,
    InputEv,
}

fn click_node<M: 'static>(session: &mut HeadlessSession<M>, key: NodeKey) -> Vec<M> {
    let r = session
        .frame()
        .rect_of(key)
        .unwrap_or_else(|| panic!("expected rect for {key:?}"));
    let (x, y) = (r.x + r.w * 0.5, r.y + r.h * 0.5);
    let mut msgs = session.dispatch(&InputEvent::PointerMove { x, y });
    msgs.extend(session.dispatch(&InputEvent::PointerDown {
        x,
        y,
        button: PointerButton::BTN_LEFT,
    }));
    msgs.extend(session.dispatch(&InputEvent::PointerUp {
        x,
        y,
        button: PointerButton::BTN_LEFT,
    }));
    msgs
}

fn hover_node<M: 'static>(session: &mut HeadlessSession<M>, key: NodeKey) -> Vec<M> {
    let r = session
        .frame()
        .rect_of(key)
        .unwrap_or_else(|| panic!("expected rect for {key:?}"));
    session.dispatch(&InputEvent::PointerMove {
        x: r.x + r.w * 0.5,
        y: r.y + r.h * 0.5,
    })
}

fn press_key<M: 'static>(session: &mut HeadlessSession<M>, key: Key) -> Vec<M> {
    session.dispatch(&InputEvent::KeyDown {
        key,
        utf8: None,
        modifiers: Modifiers::default(),
    })
}

// ── #105: HeaderBar, ToolbarView, Clamp, ViewSwitcher ────────────────────────

#[test]
fn header_bar_true_centers_title_with_asymmetric_slots_and_drives_csd_controls() {
    let theme = Theme::dark();
    let mut session = HeadlessSession::<Msg>::new((1000.0, 600.0), 1.0);
    let hb_key = NodeKey::named("hb");
    let title_key = NodeKey::named("hb-title");

    session.render(|ctx: &mut ViewContext<'_>| {
        header_bar(
            &theme,
            ctx,
            HeaderBar::new(hb_key)
                .start(box_().size(180.0, 28.0)) // intentionally wide left slot
                .center(box_().id(title_key).size(100.0, 20.0))
                .show_window_controls(true),
        )
    });

    let title_rect = session.frame().rect_of(title_key).expect("title rect");
    let center_x = title_rect.x + title_rect.w * 0.5;
    assert!(
        (center_x - 500.0).abs() <= 1.0,
        "HeaderBar center slot should be optically centered at 500px regardless of asymmetric start slot, got {center_x}"
    );

    // CSD window controls should trigger EngineActions with zero app Msg boilerplate.
    assert!(!session.window_maximized());
    click_node(&mut session, hb_key.child("win-max"));
    assert!(session.window_maximized());

    click_node(&mut session, hb_key.child("win-min"));
    assert_eq!(session.minimize_requests(), 1);

    assert!(!session.close_requested());
    click_node(&mut session, hb_key.child("win-close"));
    assert!(session.close_requested());
}

#[test]
fn clamp_caps_reading_width_and_centers_content() {
    let mut session = HeadlessSession::<Msg>::new((1280.0, 720.0), 1.0);
    let inner = NodeKey::named("clamp-inner");
    session.render(|_| clamp(box_().id(inner).w_full().h(100.0)));

    let r = session.frame().rect_of(inner).expect("clamped child rect");
    assert!(
        (r.w - 720.0).abs() <= 1.0,
        "Clamp should cap width to 720px, got {}",
        r.w
    );
    let center_x = r.x + r.w * 0.5;
    assert!(
        (center_x - 640.0).abs() <= 1.0,
        "Clamp should center horizontally at 640px, got {center_x}"
    );

    // Custom max_width.
    let inner2 = NodeKey::named("clamp-narrow");
    session.render(|_| {
        Clamp::new(box_().id(inner2).w_full().h(50.0))
            .max_width(500.0)
            .build()
    });
    let r2 = session.frame().rect_of(inner2).expect("narrow clamp rect");
    assert!((r2.w - 500.0).abs() <= 1.0);
}

#[test]
fn toolbar_view_auto_hides_in_fullscreen_and_reveals_on_top_hover() {
    let theme = Theme::dark();
    let mut session = HeadlessSession::<Msg>::new((1000.0, 600.0), 1.0);
    let tb_key = NodeKey::named("tb");
    let hb_key = NodeKey::named("tb-hb");

    let build = |ctx: &mut ViewContext<'_>| {
        let top = header_bar(
            &theme,
            ctx,
            HeaderBar::new(hb_key)
                .title("Viewer")
                .show_window_controls(false),
        );
        toolbar_view(
            &theme,
            ctx,
            ToolbarView::new(tb_key, box_().w_full().h_full())
                .style(ToolbarStyle::Flat)
                .fullscreen_chrome(FullscreenChrome::AutoHide)
                .top_bar(top),
        )
    };

    // Normal window: HeaderBar is visible.
    session.render(build);
    assert!(session.frame().rect_of(hb_key).is_some());

    // Enter fullscreen: HeaderBar hides and reveal strip mounts.
    session.set_window_fullscreen(true);
    session.render(build);
    assert!(session.frame().rect_of(hb_key).is_none());
    assert!(session.frame().rect_of(tb_key.child("fs-reveal")).is_some());

    // Hover top edge: HeaderBar reveals.
    hover_node(&mut session, tb_key.child("fs-reveal"));
    session.render(build);
    assert!(session.frame().rect_of(hb_key).is_some());
}

#[test]
fn view_switcher_selects_tabs_on_click() {
    let theme = Theme::dark();
    let mut session = HeadlessSession::<Msg>::new((900.0, 400.0), 1.0);
    let sw_key = NodeKey::named("vs");
    let tab0 = NodeKey::named("tab-0");
    let tab1 = NodeKey::named("tab-1");

    session.render(|ctx| {
        view_switcher(
            &theme,
            ctx,
            ViewSwitcher::new(
                sw_key,
                vec![
                    ViewSwitcherItem::new(tab0, "General", true, || Msg::SelectTab(0))
                        .icon(Icon::Settings),
                    ViewSwitcherItem::new(tab1, "Network", false, || Msg::SelectTab(1))
                        .icon(Icon::Wifi)
                        .badge(2),
                ],
            ),
        )
    });

    let msgs = click_node(&mut session, tab1);
    assert_eq!(msgs, vec![Msg::SelectTab(1)]);
}

// ── #108: Tooltip, Checkbox, StatusPage, ToastOverlay, AlertDialog ───────────

#[test]
fn tooltip_delays_first_hover_and_hands_off_instantly_to_adjacent_control() {
    let theme = Theme::dark();
    let mut session = HeadlessSession::<Msg>::new((800.0, 400.0), 1.0);
    let k1 = NodeKey::named("tip-1");
    let k2 = NodeKey::named("tip-2");

    let build = |ctx: &mut ViewContext<'_>| {
        let b1 = with_tooltip(
            box_().id(k1).size(80.0, 32.0).input_opaque(),
            k1,
            Tooltip::new("First action").shortcut("Ctrl+1"),
            &theme,
            ctx,
        );
        let b2 = with_tooltip(
            box_().id(k2).size(80.0, 32.0).input_opaque(),
            k2,
            Tooltip::new("Second action").shortcut("Ctrl+2"),
            &theme,
            ctx,
        );
        col().gap(8.0).child(b1).child(b2)
    };

    session.render(build);
    assert!(session.frame().overlays.is_empty());

    // Hover first control: cold hover does NOT open immediately, and schedules
    // a one-shot idle redraw deadline at TOOLTIP_OPEN_DELAY.
    hover_node(&mut session, k1);
    session.render(build);
    assert!(session.frame().overlays.is_empty());
    assert!(
        session.scheduled_redraw().is_some(),
        "Tooltip must schedule a one-shot wakeup on an idle desktop"
    );

    // Advance past TOOLTIP_OPEN_DELAY using ONLY idle-time redraw flush (no forced render).
    let woke =
        session.advance_and_flush_redraws(TOOLTIP_OPEN_DELAY + Duration::from_millis(10), build);
    assert!(woke, "Idle redraw timer must fire at tooltip deadline");
    assert_eq!(session.frame().overlays.len(), 1);
    assert_eq!(session.frame().overlays[0].layer, OverlayLayer::Tooltip);

    // Move immediately to second control: 0ms warm handoff!
    hover_node(&mut session, k2);
    session.render(build);
    assert_eq!(
        session.frame().overlays.len(),
        1,
        "Adjacent tooltip should open in 0ms via warm handoff"
    );
}

#[test]
fn checkbox_and_check_row_toggle_and_respect_disabled() {
    let theme = Theme::dark();
    let mut session = HeadlessSession::<Msg>::new((600.0, 400.0), 1.0);
    let cb_key = NodeKey::named("cb");
    let cb_dis = NodeKey::named("cb-dis");
    let cr_key = NodeKey::named("cr");

    session.render(|ctx| {
        col()
            .gap(8.0)
            .child(checkbox(
                Checkbox {
                    key: cb_key,
                    state: CheckState::Unchecked,
                    disabled: false,
                },
                &theme,
                ctx.widgets(),
                || Msg::ToggleCheck,
            ))
            .child(checkbox(
                Checkbox {
                    key: cb_dis,
                    state: CheckState::Indeterminate,
                    disabled: true,
                },
                &theme,
                ctx.widgets(),
                || Msg::ToggleCheck,
            ))
            .child(check_row(
                CheckRow::new(cr_key, "Enable telemetry", true, || Msg::ToggleCheck)
                    .subtitle("Deferred until Apply"),
                &theme,
                ctx.widgets(),
            ))
    });

    assert_eq!(click_node(&mut session, cb_key), vec![Msg::ToggleCheck]);
    assert!(click_node(&mut session, cb_dis).is_empty());
    assert_eq!(click_node(&mut session, cr_key), vec![Msg::ToggleCheck]);
}

#[test]
fn status_page_toast_queue_and_alert_dialog_work_end_to_end() {
    let theme = Theme::dark();
    let mut session = HeadlessSession::<Msg>::new((900.0, 600.0), 1.0);
    let now = Instant::now();

    // ToastQueue FIFO + hover-pause + auto-dismiss.
    let mut queue = ToastQueue::<Msg>::new();
    let id1 = queue.push(Toast::new("Saved", now).timeout(Duration::from_secs(2)));
    let _id2 = queue.push(Toast::new("Synced", now).timeout(Duration::from_secs(2)));
    assert_eq!(queue.current().map(|t| t.id), Some(id1));

    // Pause at +1s, advance to +5s: still alive while paused.
    queue.set_hovered(true, now + Duration::from_secs(1));
    assert!(!queue.tick(now + Duration::from_secs(5)));
    assert_eq!(queue.len(), 2);

    // Resume at +5s, tick at +6.5s: first toast expires, second becomes current.
    queue.set_hovered(false, now + Duration::from_secs(5));
    assert!(queue.tick(now + Duration::from_millis(6500)));
    assert_eq!(queue.len(), 1);

    // Render StatusPage + ToastOverlay + AlertDialog together.
    let alert_key = NodeKey::named("alert");
    let cancel_key = NodeKey::named("alert-cancel");
    let confirm_key = NodeKey::named("alert-confirm");

    session.render(|ctx| {
        let page = status_page(
            &theme,
            StatusPage::new("No virtual machines")
                .icon(Icon::DesktopWindows)
                .tone(StatusTone::Accent)
                .description("Create a virtual machine to get started.")
                .action(button(
                    &theme,
                    ctx.widgets(),
                    Button {
                        key: NodeKey::named("sp-create"),
                        label: "New VM".into(),
                        tone: ButtonTone::Filled,
                        on_click: Some((|| Msg::ActionClicked).into()),
                        ..Button::default()
                    },
                )),
        );
        let with_toasts = with_toast_overlay(
            page,
            NodeKey::named("toasts"),
            &queue,
            Some((|| Msg::DismissToast).into()),
            &theme,
            ctx,
        );
        with_alert_dialog(
            with_toasts,
            true,
            AlertDialog::new(alert_key, "Delete snapshot?")
                .icon(Icon::Delete)
                .body("This action cannot be undone.")
                .action(AlertAction::cancel(cancel_key, "Cancel", || {
                    Msg::DismissAlert
                }))
                .action(AlertAction::destructive(confirm_key, "Delete", || {
                    Msg::ConfirmAlert
                }))
                .on_dismiss(|| Msg::DismissAlert),
            &theme,
            ctx,
        )
    });

    // Both Toast and Modal overlays are active in Pass 2.
    assert!(
        session
            .frame()
            .overlays
            .iter()
            .any(|o| o.layer == OverlayLayer::Toast)
    );
    assert!(
        session
            .frame()
            .overlays
            .iter()
            .any(|o| o.layer == OverlayLayer::Modal)
    );

    // Pressing Esc dismisses the modal AlertDialog.
    let esc_msgs = press_key(&mut session, Key::Escape);
    assert_eq!(esc_msgs, vec![Msg::DismissAlert]);
}

// ── #107: PreferencesGroup & all 7 typed rows ────────────────────────────────

#[test]
fn preferences_group_and_all_typed_rows_work_with_widget_local_state() {
    let theme = Theme::dark();
    let mut session = HeadlessSession::<Msg>::new((900.0, 800.0), 1.0);
    let action_key = NodeKey::named("row-action");
    let hover_act_key = NodeKey::named("row-hover-act");
    let switch_key = NodeKey::named("row-switch");
    let combo_key = NodeKey::named("row-combo");
    let spin_key = NodeKey::named("row-spin");
    let entry_key = NodeKey::named("row-entry");
    let pass_key = NodeKey::named("row-pass");
    let exp_key = NodeKey::named("row-exp");
    let exp_child_key = NodeKey::named("row-exp-child");

    let entry_state = TextInputState::new("triton-desktop");
    let pass_state = TextInputState::new("secret");

    let build = |ctx: &mut ViewContext<'_>| {
        let hover_btn = button(
            &theme,
            ctx.widgets(),
            Button {
                key: hover_act_key,
                label: "Reset".into(),
                tone: ButtonTone::Text,
                on_click: Some((|| Msg::HoverActionClicked).into()),
                ..Button::default()
            },
        );
        let g = preferences_group(
            &theme,
            PreferencesGroup::new()
                .title("Display & Input")
                .description("Desktop preferences")
                .row(action_row(
                    &theme,
                    ctx,
                    ActionRow::new(action_key, "Theme")
                        .subtitle("Balanced Futura")
                        .icon(Icon::Palette)
                        .activatable(true)
                        .hover_action(hover_btn)
                        .on_click(|| Msg::ActionClicked),
                ))
                .row(switch_row(
                    &theme,
                    ctx,
                    SwitchRow::new(switch_key, "Night Light", true, || Msg::ToggleSwitch)
                        .subtitle("Warm display temperature"),
                ))
                .row(combo_row(
                    &theme,
                    ctx,
                    ComboRow::new(
                        combo_key,
                        "Refresh Rate",
                        vec!["60 Hz".into(), "120 Hz".into(), "144 Hz".into()],
                        0,
                        Msg::PickCombo,
                    ),
                ))
                .row(spin_row(
                    &theme,
                    ctx,
                    SpinRow::new(spin_key, "Scale", 100.0, 100.0, 200.0, Msg::SpinChanged)
                        .step(25.0)
                        .suffix("%"),
                ))
                .row(entry_row(
                    &theme,
                    ctx,
                    EntryRow::new(entry_key, "Hostname", &entry_state, |_| Some(Msg::InputEv))
                        .placeholder("host"),
                ))
                .row(password_row(
                    &theme,
                    ctx,
                    PasswordRow::new(pass_key, "Passphrase", &pass_state, |_| Some(Msg::InputEv)),
                ))
                .row(expander_row(
                    &theme,
                    ctx,
                    ExpanderRow::new(exp_key, "Advanced")
                        .child(box_().id(exp_child_key).w_full().h(32.0)),
                )),
        );

        preferences_page(
            &theme,
            ctx,
            PreferencesPage::new(NodeKey::named("prefs-page"))
                .density(Density::Default)
                .group(g),
        )
    };

    session.render(build);

    // Hover action is hidden at rest, revealed on hover.
    assert!(session.frame().rect_of(hover_act_key).is_none());
    hover_node(&mut session, action_key);
    session.render(build);
    assert!(session.frame().rect_of(hover_act_key).is_some());

    // ActionRow & SwitchRow click.
    assert_eq!(
        click_node(&mut session, action_key),
        vec![Msg::ActionClicked]
    );
    assert_eq!(
        click_node(&mut session, switch_key),
        vec![Msg::ToggleSwitch]
    );

    // SpinRow increment emits 125.0; decrement at min (100.0) is disabled.
    assert_eq!(
        click_node(&mut session, spin_key.child("inc")),
        vec![Msg::SpinChanged(125.0)]
    );
    assert!(click_node(&mut session, spin_key.child("dec")).is_empty());

    // ComboRow opens engine-anchored Glass popover with zero app state, selects option 1.
    assert!(session.frame().overlays.is_empty());
    click_node(&mut session, combo_key);
    session.render(build);
    assert_eq!(session.frame().overlays.len(), 1);
    assert_eq!(session.frame().overlays[0].layer, OverlayLayer::Popover);
    assert!(press_key(&mut session, Key::Escape).is_empty());
    session.render(build);
    assert!(session.frame().overlays.is_empty());
    press_key(&mut session, Key::Enter);
    session.render(build);
    let pick_msgs = click_node(&mut session, combo_key.child(("opt", 1usize)));
    assert_eq!(pick_msgs, vec![Msg::PickCombo(1)]);
    session.render(build);
    assert!(session.frame().overlays.is_empty());

    // ExpanderRow starts collapsed and expands on click via WidgetStateStore.
    assert!(session.frame().rect_of(exp_child_key).is_none());
    click_node(&mut session, exp_key.child("header"));
    session.render(build);
    assert!(session.frame().rect_of(exp_child_key).is_some());
}

// ── #106: SplitView & NavigationView ─────────────────────────────────────────

#[test]
fn split_view_adapts_across_expanded_medium_and_compact_breakpoints() {
    let theme = Theme::dark();
    let split_key = NodeKey::named("split");
    let nav0 = NodeKey::named("nav-0");
    let body_key = NodeKey::named("split-body");
    let insp_key = NodeKey::named("split-insp");

    let build = |ctx: &mut ViewContext<'_>| {
        split_view(
            &theme,
            ctx,
            SplitView::new(
                split_key,
                vec![
                    SplitSidebarEntry::Section("SYSTEM".into()),
                    SplitSidebarEntry::Nav(
                        SplitNavItem::new(nav0, "Overview", true, || Msg::SelectTab(0))
                            .icon(Icon::Home),
                    ),
                ],
                box_().id(body_key).w_full().h_full(),
            )
            .inspector(box_().id(insp_key).w_full().h_full()),
        )
    };

    // Expanded (1280px): sidebar + content + inspector all visible.
    let mut session = HeadlessSession::<Msg>::new((1280.0, 720.0), 1.0);
    session.render(build);
    assert!(
        session
            .frame()
            .rect_of(split_key.child("sidebar"))
            .is_some()
    );
    assert!(session.frame().rect_of(body_key).is_some());
    assert!(session.frame().rect_of(insp_key).is_some());

    // Medium (800px): sidebar + content visible, inspector hidden.
    session.set_size((800.0, 720.0));
    session.render(build);
    assert!(
        session
            .frame()
            .rect_of(split_key.child("sidebar"))
            .is_some()
    );
    assert!(session.frame().rect_of(body_key).is_some());
    assert!(session.frame().rect_of(insp_key).is_none());

    // Compact (500px): collapses to sidebar first, drills into content on click, Esc returns.
    session.set_size((500.0, 720.0));
    session.render(build);
    assert!(
        session
            .frame()
            .rect_of(split_key.child("sidebar"))
            .is_some()
    );
    assert!(session.frame().rect_of(body_key).is_none());

    click_node(&mut session, nav0);
    session.render(build);
    assert!(
        session
            .frame()
            .rect_of(split_key.child("sidebar"))
            .is_none()
    );
    assert!(session.frame().rect_of(body_key).is_some());

    press_key(&mut session, Key::Escape);
    session.render(build);
    assert!(
        session
            .frame()
            .rect_of(split_key.child("sidebar"))
            .is_some()
    );
    assert!(session.frame().rect_of(body_key).is_none());
}

#[test]
fn navigation_stack_and_navigation_view_support_back_button_alt_left_esc_and_mouse_back() {
    let mut stack = NavigationStack::new("Root");
    assert_eq!(stack.depth(), 1);
    assert!(!stack.can_pop());
    assert_eq!(stack.pop(), None);

    stack.push("Details");
    stack.push("Advanced");
    assert_eq!(stack.depth(), 3);
    assert!(stack.can_pop());
    assert_eq!(*stack.current(), "Advanced");
    assert_eq!(stack.pop(), Some("Advanced"));
    assert_eq!(stack.pop_to_root(), 1);
    assert_eq!(*stack.current(), "Root");

    let theme = Theme::dark();
    let mut session = HeadlessSession::<Msg>::new((900.0, 600.0), 1.0);
    let nav_key = NodeKey::named("nav");

    session.render(|ctx| {
        navigation_view(
            &theme,
            ctx,
            NavigationView::new(
                nav_key,
                "Details",
                2,
                box_().w_full().h_full().child(text(
                    "Detail body",
                    triton_design::typography::TypeStyle::BODY_M,
                    theme.scheme.on_surface,
                )),
                || Msg::PopNav,
            ),
        )
    });

    // Automatic HeaderBar back button pops.
    assert_eq!(
        click_node(&mut session, nav_key.child("back")),
        vec![Msg::PopNav]
    );

    // Esc pops.
    assert_eq!(press_key(&mut session, Key::Escape), vec![Msg::PopNav]);

    // Alt+Left pops.
    let alt = Modifiers {
        alt: true,
        ..Modifiers::default()
    };
    let alt_msgs = session.dispatch(&InputEvent::KeyDown {
        key: Key::Left,
        utf8: None,
        modifiers: alt,
    });
    assert_eq!(alt_msgs, vec![Msg::PopNav]);

    // Mouse Back button (BTN_SIDE) pops.
    let _ = session.dispatch(&InputEvent::PointerDown {
        x: 400.0,
        y: 300.0,
        button: PointerButton::BTN_SIDE,
    });
    let mouse_msgs = session.dispatch(&InputEvent::PointerUp {
        x: 400.0,
        y: 300.0,
        button: PointerButton::BTN_SIDE,
    });
    assert_eq!(mouse_msgs, vec![Msg::PopNav]);
}

// ── #113: ApplicationWindow & LiveThemeWatcher ───────────────────────────────

#[test]
fn application_window_handles_shortcuts_fullscreen_and_tiled_resize_handles() {
    let theme = Theme::dark();
    let mut session = HeadlessSession::<Msg>::new((1000.0, 700.0), 1.0);
    let win_key = NodeKey::named("app-win");

    let build = |ctx: &mut ViewContext<'_>, allow_fs: bool| {
        assert_eq!(
            ctx.client_window_controls().is_some(),
            !ctx.window_tiled && !ctx.window_fullscreen
        );
        application_window(
            &theme,
            ctx,
            ApplicationWindow::new(win_key, box_().w_full().h_full())
                .allow_fullscreen_shortcut(allow_fs)
                .on_back(|| Msg::NavBack)
                .on_preferences(|| Msg::OpenPrefs),
        )
    };

    // Floating window mounts the resize-handles overlay alongside content.
    let root_el = build(
        &mut ViewContext {
            now: Instant::now(),
            logical_size: (1000, 700),
            scale: 1.0,
            window_focused: true,
            window_tiled: false,
            window_fullscreen: false,
            window_maximized: false,
            interaction: &triton_engine::InteractionState::default(),
            state: &mut triton_engine::WidgetStateStore::new(),
            scope: None,
            text: &mut triton_engine::TextEngine::new(),
            anim: &mut triton_engine::Animator::new(),
            images: &triton_engine::ImageStore::new(),
        },
        true,
    );
    assert_eq!(root_el.children.len(), 2);

    let tiled_el = build(
        &mut ViewContext {
            now: Instant::now(),
            logical_size: (1000, 700),
            scale: 1.0,
            window_focused: true,
            window_tiled: true,
            window_fullscreen: false,
            window_maximized: false,
            interaction: &triton_engine::InteractionState::default(),
            state: &mut triton_engine::WidgetStateStore::new(),
            scope: None,
            text: &mut triton_engine::TextEngine::new(),
            anim: &mut triton_engine::Animator::new(),
            images: &triton_engine::ImageStore::new(),
        },
        true,
    );
    // Tiled window omits floating resize handles.
    assert_eq!(tiled_el.children.len(), 1);

    // F11 toggles fullscreen.
    session.render(|ctx| build(ctx, true));
    assert!(!session.window_fullscreen());
    press_key(&mut session, Key::F11);
    assert!(session.window_fullscreen());

    // Opting out of F11 leaves fullscreen untouched.
    session.render(|ctx| build(ctx, false));
    press_key(&mut session, Key::F11);
    assert!(session.window_fullscreen());

    // Ctrl+, triggers preferences hook.
    let ctrl = Modifiers {
        ctrl: true,
        ..Modifiers::default()
    };
    let prefs_msgs = session.dispatch(&InputEvent::KeyDown {
        key: Key::Char(','),
        utf8: Some(",".into()),
        modifiers: ctrl,
    });
    assert_eq!(prefs_msgs, vec![Msg::OpenPrefs]);

    // Ctrl+Q requests closing the window.
    assert!(!session.close_requested());
    let _ = session.dispatch(&InputEvent::KeyDown {
        key: Key::Char('q'),
        utf8: Some("q".into()),
        modifiers: ctrl,
    });
    assert!(session.close_requested());
}

#[test]
fn live_theme_watcher_reloads_palette_and_reduce_motion_from_disk() {
    let path =
        std::env::temp_dir().join(format!("triton-phase2-palette-{}.json", std::process::id()));
    let write_palette = |variant: &str, reduce_motion: bool| {
        let json = format!(
            r##"{{
  "variant": "{variant}",
  "reduce_motion": {reduce_motion},
  "scheme": {{
    "primary": "#99ccff",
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
        );
        std::fs::write(&path, json).expect("write palette");
    };

    write_palette("dark", false);
    let mut watcher = LiveThemeWatcher::from_path(path.clone());
    assert_eq!(watcher.theme().variant, triton_design::color::Variant::Dark);
    assert!(!watcher.reduce_motion());

    let light = triton_engine::DesktopPreferences {
        color: triton_engine::ColorPreference::Light,
        ..Default::default()
    };
    assert_eq!(watcher.for_desktop(light.clone()), *watcher.theme());
    std::fs::remove_file(&path).unwrap();
    assert!(watcher.poll());
    assert_eq!(watcher.for_desktop(light.clone()), Theme::light());

    write_palette("light", true);
    assert!(watcher.poll());
    assert_eq!(
        watcher.theme().variant,
        triton_design::color::Variant::Light
    );
    assert!(watcher.reduce_motion());

    let _ = std::fs::remove_file(&path);
}

// ── Review regression & spec coverage tests ──────────────────────────────────

#[test]
fn header_bar_prevents_center_overlap_and_double_click_uses_event_time() {
    let theme = Theme::dark();
    let mut session = HeadlessSession::<Msg>::new((680.0, 400.0), 1.0);
    let hb_key = NodeKey::named("hb-narrow");
    let start_key = NodeKey::named("hb-start");
    let center_key = NodeKey::named("hb-center");

    session.render(|ctx| {
        header_bar(
            &theme,
            ctx,
            HeaderBar::new(hb_key)
                .start(box_().id(start_key).size(140.0, 28.0))
                .center(box_().id(center_key).size(300.0, 20.0))
                .show_window_controls(true),
        )
    });

    let start_r = session.frame().rect_of(start_key).expect("start rect");
    let center_r = session.frame().rect_of(center_key).expect("center rect");
    let min_btn_r = session
        .frame()
        .rect_of(hb_key.child("win-min"))
        .expect("win-min rect");
    assert!(
        center_r.x >= start_r.x + start_r.w - 0.5,
        "center ({}) must not overlap start slot ({})",
        center_r.x,
        start_r.x + start_r.w
    );
    assert!(
        center_r.x + center_r.w <= min_btn_r.x + 0.5,
        "center right ({}) must not overlap end controls ({})",
        center_r.x + center_r.w,
        min_btn_r.x
    );

    // Two slow clicks WITHOUT an intervening render must NOT maximize.
    let bar_r = session.frame().rect_of(hb_key).expect("bar rect");
    let (cx, cy) = (bar_r.x + bar_r.w * 0.5, bar_r.y + bar_r.h * 0.5);
    session.dispatch(&InputEvent::PointerDown {
        x: cx,
        y: cy,
        button: PointerButton::BTN_RIGHT,
    });
    assert_eq!(
        session.window_menu_requests(),
        &[(cx.round() as i32, cy.round() as i32)]
    );
    session.dispatch(&InputEvent::PointerUp {
        x: cx,
        y: cy,
        button: PointerButton::BTN_RIGHT,
    });
    assert_eq!(session.move_requests(), 0);
    let click_at = |s: &mut HeadlessSession<Msg>| {
        s.dispatch(&InputEvent::PointerMove { x: cx, y: cy });
        s.dispatch(&InputEvent::PointerDown {
            x: cx,
            y: cy,
            button: PointerButton::BTN_LEFT,
        });
        s.dispatch(&InputEvent::PointerUp {
            x: cx,
            y: cy,
            button: PointerButton::BTN_LEFT,
        });
    };
    click_at(&mut session);
    session.advance(Duration::from_secs(2));
    click_at(&mut session);
    assert!(
        !session.window_maximized(),
        "Two clicks 2s apart without an intervening render must not trigger double-click maximize"
    );

    // Two rapid clicks within 100ms DO maximize.
    session.advance(Duration::from_millis(100));
    click_at(&mut session);
    assert!(session.window_maximized());
}

#[test]
fn floating_hud_fullscreen_reveals_hides_on_leave_and_resets_on_exit() {
    let theme = Theme::dark();
    let mut session = HeadlessSession::<Msg>::new((1000.0, 600.0), 1.0);
    let tb_key = NodeKey::named("hud-tb");
    let hb_key = NodeKey::named("hud-hb");

    let build = |ctx: &mut ViewContext<'_>| {
        let top = header_bar(
            &theme,
            ctx,
            HeaderBar::new(hb_key)
                .title("VM Viewport")
                .show_window_controls(false),
        );
        toolbar_view(
            &theme,
            ctx,
            ToolbarView::new(tb_key, box_().w_full().h_full())
                .style(ToolbarStyle::FloatingHud)
                .fullscreen_chrome(FullscreenChrome::AutoHide)
                .top_bar(top),
        )
    };

    session.set_window_fullscreen(true);
    session.render(build);
    assert!(session.frame().rect_of(hb_key).is_none());

    // Hover reveal strip -> HUD appears.
    hover_node(&mut session, tb_key.child("fs-reveal"));
    session.render(build);
    assert!(session.frame().rect_of(hb_key).is_some());

    // Hover HUD then move pointer away to bottom -> HUD hides again!
    hover_node(&mut session, hb_key);
    session.dispatch(&InputEvent::PointerMove { x: 500.0, y: 500.0 });
    session.render(build);
    assert!(
        session.frame().rect_of(hb_key).is_none(),
        "FloatingHud must hide again after pointer leaves revealed bar"
    );

    // Reveal again, exit fullscreen, re-enter fullscreen -> state reset to hidden.
    hover_node(&mut session, tb_key.child("fs-reveal"));
    session.render(build);
    assert!(session.frame().rect_of(hb_key).is_some());
    session.set_window_fullscreen(false);
    session.render(build);
    session.set_window_fullscreen(true);
    session.render(build);
    assert!(session.frame().rect_of(hb_key).is_none());
}

#[test]
fn view_stack_renders_active_keyed_page() {
    let mut session = HeadlessSession::<Msg>::new((800.0, 600.0), 1.0);
    let stack_key = NodeKey::named("v-stack");
    let p0 = NodeKey::named("page-0");
    let p1 = NodeKey::named("page-1");

    session.render(|_| {
        view_stack(
            ViewStack::new(stack_key, "network")
                .page("general", box_().id(p0).w_full().h_full())
                .page("network", box_().id(p1).w_full().h_full()),
        )
    });
    assert!(session.frame().rect_of(p0).is_none());
    assert!(session.frame().rect_of(p1).is_some());
}

#[test]
fn navigation_view_transition_progresses_to_visible_on_depth_change() {
    let theme = Theme::dark();
    let mut session = HeadlessSession::<Msg>::new((900.0, 600.0), 1.0);
    let nav_key = NodeKey::named("nav-anim");

    let build = |ctx: &mut ViewContext<'_>, depth: usize| {
        navigation_view(
            &theme,
            ctx,
            NavigationView::new(
                nav_key,
                format!("Depth {depth}"),
                depth,
                box_().w_full().h_full(),
                || Msg::PopNav,
            ),
        )
    };

    // Depth 1 initial render (at rest).
    session.render(|ctx| build(ctx, 1));
    assert!(!session.is_animating());

    // Push to depth 2: starts spring transition (animating).
    session.render(|ctx| build(ctx, 2));
    assert!(
        session.is_animating(),
        "Depth change must start a spring transition"
    );

    // Advance time across frames: spring must progress and settle (not stay stuck at 0).
    for _ in 0..40 {
        session.advance(Duration::from_millis(16));
        session.render(|ctx| build(ctx, 2));
    }
    assert!(
        !session.is_animating(),
        "NavigationView transition must advance and settle to visible instead of resetting every render"
    );
}

#[test]
fn split_view_supports_keyboard_navigation_and_controlled_compact_back() {
    let theme = Theme::dark();
    let mut session = HeadlessSession::<Msg>::new((1000.0, 600.0), 1.0);
    let split_key = NodeKey::named("split-kb");
    let nav0 = NodeKey::named("kb-nav-0");
    let nav1 = NodeKey::named("kb-nav-1");

    let build_expanded = |ctx: &mut ViewContext<'_>| {
        split_view(
            &theme,
            ctx,
            SplitView::new(
                split_key,
                vec![
                    SplitSidebarEntry::Section("GENERAL".into()),
                    SplitSidebarEntry::Nav(SplitNavItem::new(nav0, "One", true, || {
                        Msg::SelectTab(0)
                    })),
                    SplitSidebarEntry::Nav(SplitNavItem::new(nav1, "Two", false, || {
                        Msg::SelectTab(1)
                    })),
                ],
                box_().w_full().h_full(),
            ),
        )
    };

    session.render(build_expanded);
    session.interaction_mut().focused = Some(nav0);
    press_key(&mut session, Key::Down);
    assert_eq!(
        session.interaction().focused,
        Some(nav1),
        "Down arrow in SplitView sidebar must move focus to next nav item"
    );
    press_key(&mut session, Key::Up);
    assert_eq!(session.interaction().focused, Some(nav0));

    // Controlled Compact mode fires on_compact_back on Escape.
    session.set_size((500.0, 600.0));
    session.render(|ctx| {
        split_view(
            &theme,
            ctx,
            SplitView::new(split_key, vec![], box_().w_full().h_full())
                .compact_show_content(Some(true))
                .on_compact_back(|| Msg::NavBack),
        )
    });
    assert_eq!(press_key(&mut session, Key::Escape), vec![Msg::NavBack]);
}

#[test]
fn long_combo_opens_on_selection_and_wraps_with_the_keyboard() {
    let theme = Theme::dark();
    let mut session = HeadlessSession::<Msg>::new((360.0, 220.0), 1.0);
    let key = NodeKey::named("long-combo");
    let build = |ctx: &mut ViewContext<'_>| {
        let options = (0..30).map(|i| format!("Option {i}")).collect::<Vec<_>>();
        col().w_full().child(combo_row(
            &theme,
            ctx,
            ComboRow::new(key, "Choice", options, 29, Msg::PickCombo),
        ))
    };
    session.render(build);
    click_node(&mut session, key);
    session.render(build);
    let selected = session
        .frame()
        .rect_of(key.child(("opt", 29usize)))
        .unwrap();
    assert!(selected.y >= 0.0 && selected.y + selected.h <= 220.0);
    press_key(&mut session, Key::Down);
    session.render(build);
    let first = session.frame().rect_of(key.child(("opt", 0usize))).unwrap();
    assert!(first.y >= 0.0 && first.y + first.h <= 220.0);
    assert_eq!(press_key(&mut session, Key::Enter), vec![Msg::PickCombo(0)]);
}

#[test]
fn empty_combo_row_and_invalid_spin_bounds_are_safe() {
    let theme = Theme::dark();
    let mut session = HeadlessSession::<Msg>::new((800.0, 400.0), 1.0);
    let combo_key = NodeKey::named("empty-combo");
    let spin_key = NodeKey::named("bad-spin");

    let build = |ctx: &mut ViewContext<'_>| {
        col()
            .child(combo_row(
                &theme,
                ctx,
                ComboRow::new(combo_key, "Empty", Vec::<String>::new(), 0, Msg::PickCombo),
            ))
            .child(spin_row(
                &theme,
                ctx,
                SpinRow::new(
                    spin_key,
                    "Reversed",
                    f64::NAN,
                    100.0,
                    10.0,
                    Msg::SpinChanged,
                ),
            ))
    };

    session.render(build);
    assert!(click_node(&mut session, combo_key).is_empty());
    session.render(build);
    assert!(
        session.frame().overlays.is_empty(),
        "Empty ComboRow must not open popover"
    );
    assert!(press_key(&mut session, Key::Enter).is_empty());
}

#[test]
fn toast_overlay_promotes_next_toast_on_dismiss_and_auto_expires_on_idle() {
    let theme = Theme::dark();
    let mut session = HeadlessSession::<Msg>::new((900.0, 600.0), 1.0);
    let toast_key = NodeKey::named("auto-toasts");
    let now = session.now();
    let mut queue = ToastQueue::<Msg>::new();
    let id1 = queue.push(Toast::new("First", now).timeout(Duration::from_secs(2)));
    let id2 = queue.push(Toast::new("Second", now).timeout(Duration::from_secs(2)));

    let build = |ctx: &mut ViewContext<'_>| {
        with_toast_overlay(
            box_().w_full().h_full(),
            toast_key,
            &queue,
            None,
            &theme,
            ctx,
        )
    };

    // First toast is visible and schedules an idle wakeup.
    session.render(build);
    assert!(
        session
            .frame()
            .rect_of(toast_key.child(("pill", id1)))
            .is_some()
    );
    assert!(session.scheduled_redraw().is_some());

    // Closing first toast without an app callback immediately promotes second toast!
    click_node(&mut session, toast_key.child(("close", id1)));
    session.render(build);
    assert!(
        session
            .frame()
            .rect_of(toast_key.child(("pill", id1)))
            .is_none()
    );
    assert!(
        session
            .frame()
            .rect_of(toast_key.child(("pill", id2)))
            .is_some(),
        "Dismissing front toast must promote the next queued toast immediately"
    );

    // Advancing past timeout via idle redraw flush expires the second toast automatically.
    let woke = session.advance_and_flush_redraws(Duration::from_secs(3), build);
    assert!(woke);
    assert!(session.frame().overlays.is_empty());
}

#[test]
fn alert_dialog_without_on_dismiss_closes_locally_on_escape() {
    let theme = Theme::dark();
    let mut session = HeadlessSession::<Msg>::new((900.0, 600.0), 1.0);
    let dlg_key = NodeKey::named("local-alert");

    let build = |ctx: &mut ViewContext<'_>| {
        with_alert_dialog(
            box_().w_full().h_full(),
            true,
            AlertDialog::new(dlg_key, "Heads up").body("Press Esc to close."),
            &theme,
            ctx,
        )
    };

    session.render(build);
    assert_eq!(session.frame().overlays.len(), 1);
    press_key(&mut session, Key::Escape);
    session.render(build);
    assert!(
        session.frame().overlays.is_empty(),
        "AlertDialog with on_dismiss: None must still close locally on Escape"
    );
}

#[test]
fn application_window_resize_edges_and_live_config_reduce_motion_and_host_defaults() {
    let theme = Theme::dark();
    let mut session = HeadlessSession::<Msg>::new((1000.0, 700.0), 1.0);
    let win_key = NodeKey::named("resize-win");

    session.render(|ctx| {
        application_window(
            &theme,
            ctx,
            ApplicationWindow::new(win_key, box_().w_full().h_full()),
        )
    });

    // Pointer down on bottom-right corner triggers ResizeEdge::BottomRight.
    let br = session
        .frame()
        .rect_of(win_key.child("resize-br"))
        .expect("bottom-right resize handle");
    session.dispatch(&InputEvent::PointerDown {
        x: br.x + br.w * 0.5,
        y: br.y + br.h * 0.5,
        button: PointerButton::BTN_LEFT,
    });
    assert_eq!(session.resize_requests(), &[ResizeEdge::BottomRight]);

    // Ctrl+W closes window.
    let ctrl = Modifiers {
        ctrl: true,
        ..Modifiers::default()
    };
    session.dispatch(&InputEvent::KeyDown {
        key: Key::Char('w'),
        utf8: Some("w".into()),
        modifiers: ctrl,
    });
    assert!(session.close_requested());

    // LiveThemeWatcher reads reduce_motion from real Triton config.json (`appearance.reduce_motion`).
    let cfg_path =
        std::env::temp_dir().join(format!("triton-phase2-config-{}.json", std::process::id()));
    std::fs::write(&cfg_path, r#"{"appearance": {"reduce_motion": false}}"#).expect("write config");
    let mut watcher = LiveThemeWatcher::from_paths(None, Some(cfg_path.clone()));
    assert!(!watcher.reduce_motion());
    std::fs::write(&cfg_path, r#"{"appearance": {"reduce_motion": true}}"#).expect("update config");
    assert!(watcher.poll());
    assert!(watcher.reduce_motion());
    let _ = std::fs::remove_file(&cfg_path);

    // ApplicationHost schedules NO polling timers on_start (0% idle CPU) and
    // automatically wraps TritonApp::view in ApplicationWindow.
    struct MinimalApp;
    impl TritonApp for MinimalApp {
        type Message = Msg;
        type Timer = ();
        fn window(&self) -> (WindowSpec, (u32, u32)) {
            (WindowSpec::default(), (800, 600))
        }
        fn view(&self, _theme: &Theme, _ctx: &mut ViewContext<'_>) -> triton_engine::Element<Msg> {
            box_().id(NodeKey::named("minimal-body")).w_full().h_full()
        }
        fn update(
            &mut self,
            _msg: Msg,
            _now: Instant,
        ) -> Vec<AppCommand<DesktopWindow, Self::Timer>> {
            Vec::new()
        }
    }

    let mut host =
        ApplicationHost::with_watcher(MinimalApp, LiveThemeWatcher::from_paths(None, None));
    let start_cmds = host.on_start(Instant::now());
    assert!(
        !start_cmds
            .iter()
            .any(|c| matches!(c, AppCommand::ScheduleTimer { .. })),
        "ApplicationHost must not schedule unconditional polling timers"
    );

    let mut host_session = HeadlessSession::<Msg>::new((800.0, 600.0), 1.0);
    host_session.render(|ctx| host.view(ctx));
    assert!(
        host_session
            .frame()
            .rect_of(NodeKey::named("triton-app-window"))
            .is_some(),
        "ApplicationHost must install default ApplicationWindow wrapper automatically"
    );
}

#[test]
fn card_grid_adapts_columns_and_reveals_hover_quick_actions() {
    let theme = Theme::dark();
    let card_a = NodeKey::named("cg-a");
    let card_b = NodeKey::named("cg-b");
    let card_c = NodeKey::named("cg-c");

    let build = |ctx: &mut ViewContext<'_>| {
        let act = icon_button(
            &theme,
            ctx.widgets(),
            IconButton::new(card_a.child("act"), Icon::PlayArrow)
                .on_click(|| Msg::HoverActionClicked),
        );
        card_grid(
            &theme,
            ctx,
            CardGrid::new(
                "test-card-grid",
                vec![
                    CollectionCard::new(card_a, "Mercury")
                        .subtitle("Workstation")
                        .hover_action(act)
                        .on_click(|| Msg::ActionClicked),
                    CollectionCard::new(card_b, "Kuiper"),
                    CollectionCard::new(card_c, "Solstice"),
                ],
            ),
        )
    };

    // Expanded width puts all 3 cards on one horizontal row.
    let mut session = HeadlessSession::<Msg>::new((1100.0, 600.0), 1.0);
    session.render(build);
    let ra = session.frame().rect_of(card_a).expect("card_a");
    let rc = session.frame().rect_of(card_c).expect("card_c");
    assert!(
        (ra.y - rc.y).abs() < 1.0,
        "3 cards should sit in one row on Expanded"
    );
    assert!(
        session.frame().rect_of(card_a.child("act")).is_none(),
        "quick actions must stay hidden at rest"
    );

    // Hovering card_a reveals quick-actions pill, and moving pointer onto the
    // child action button keeps it visible.
    session.dispatch(&InputEvent::PointerMove {
        x: ra.x + 20.0,
        y: ra.y + 20.0,
    });
    session.render(build);
    let act_rect = session
        .frame()
        .rect_of(card_a.child("act"))
        .expect("hover action button visible");
    session.dispatch(&InputEvent::PointerMove {
        x: act_rect.x + act_rect.w * 0.5,
        y: act_rect.y + act_rect.h * 0.5,
    });
    session.render(build);
    assert!(
        session.frame().rect_of(card_a.child("act")).is_some(),
        "quick action must remain visible while hovered"
    );

    // Move pointer away and verify keyboard focus-within keeps the revealed
    // child action mounted and activatable via Enter.
    session.dispatch(&InputEvent::PointerLeave);
    session.render(build);
    assert!(session.frame().rect_of(card_a.child("act")).is_none());
    session.interaction_mut().focused = Some(card_a);
    session.render(build);
    assert!(
        session.frame().rect_of(card_a.child("act")).is_some(),
        "focusing card_a must reveal its quick action"
    );
    press_key(&mut session, Key::Tab);
    session.render(build);
    assert_eq!(session.interaction().focused, Some(card_a.child("act")));
    assert!(
        session.frame().rect_of(card_a.child("act")).is_some(),
        "tabbing into revealed child must preserve disclosure (is_focused_within)"
    );
    assert_eq!(
        press_key(&mut session, Key::Enter),
        vec![Msg::HoverActionClicked]
    );

    // Compact width stacks cards vertically (1 column).
    session.set_size((500.0, 800.0));
    session.render(build);
    let ra_c = session.frame().rect_of(card_a).expect("card_a compact");
    let rb_c = session.frame().rect_of(card_b).expect("card_b compact");
    assert!(
        rb_c.y > ra_c.y + ra_c.h * 0.5,
        "cards should stack into 1 column on Compact"
    );
}

#[test]
fn header_bar_end_controls_never_overlap_long_center_subtitle() {
    let theme = Theme::dark();
    let mut session = HeadlessSession::<Msg>::new((660.0, 200.0), 1.0);
    let hb_key = NodeKey::named("tight-hb");

    session.render(|ctx| {
        let b1 = icon_button(
            &theme,
            ctx.widgets(),
            IconButton::new("hb-e1", Icon::DarkMode).on_click(|| Msg::ActionClicked),
        );
        let b2 = icon_button(
            &theme,
            ctx.widgets(),
            IconButton::new("hb-e2", Icon::Warning).on_click(|| Msg::ActionClicked),
        );
        let b3 = icon_button(
            &theme,
            ctx.widgets(),
            IconButton::new("hb-e3", Icon::Info).on_click(|| Msg::ActionClicked),
        );
        header_bar(
            &theme,
            ctx,
            HeaderBar::new(hb_key)
                .title("Overview")
                .subtitle("Balanced Futura Desktop · Living Reference")
                .end(b1)
                .end(b2)
                .end(b3),
        )
    });

    let end_btn = session
        .frame()
        .rect_of(NodeKey::named("hb-e1"))
        .expect("leading end control");
    let sub_node = session
        .frame()
        .nodes
        .iter()
        .find(|n| matches!(&n.kind, triton_engine::NodeKind::Text(t) if t.contains("Balanced")))
        .expect("subtitle text node");
    assert!(
        sub_node.rect.x + sub_node.rect.w <= end_btn.x + 1.0,
        "HeaderBar subtitle ({:.1}..{:.1}) must never overlap end controls starting at {:.1}",
        sub_node.rect.x,
        sub_node.rect.x + sub_node.rect.w,
        end_btn.x
    );
}

#[test]
fn area_chart_stretches_across_full_container_width() {
    let theme = Theme::dark();
    let mut session = HeadlessSession::<Msg>::new((600.0, 200.0), 1.0);
    let data = [0.2_f32, 0.4, 0.6, 0.5, 0.8, 0.7, 0.9, 0.4, 0.3, 0.5];

    let host_key = NodeKey::named("chart-host");
    session.render(|_ctx| {
        box_().id(host_key).w(500.0).h(80.0).child(area_chart(
            &data,
            10,
            80.0,
            theme.scheme.primary,
        ))
    });

    let host_rect = session.frame().rect_of(host_key).expect("chart host rect");
    let max_path_w = session
        .frame()
        .nodes
        .iter()
        .filter(|n| matches!(n.kind, triton_engine::NodeKind::Path))
        .map(|n| n.rect.w)
        .fold(0.0_f32, f32::max);
    assert!(
        (max_path_w - host_rect.w).abs() <= 1.0,
        "area_chart path ({max_path_w:.1}px) must match host width ({:.1}px)",
        host_rect.w
    );
}

#[test]
fn watcher_notifies_when_palette_directory_appears() {
    use triton_engine::{ColorPreference, DesktopPreferences};
    let light = DesktopPreferences {
        color: ColorPreference::Light,
        ..Default::default()
    };
    let root = std::env::temp_dir().join(format!("triton-live-{}", std::process::id()));
    std::fs::create_dir_all(&root).unwrap();
    let path = root.join("triton/palette.json");
    let mut watcher = LiveThemeWatcher::from_path(path.clone());
    assert_eq!(watcher.for_desktop(light.clone()), Theme::light());
    assert_eq!(
        LiveThemeWatcher::fixed(Theme::dark(), false).for_desktop(light.clone()),
        Theme::dark()
    );
    let (tx, rx) = std::sync::mpsc::channel();
    watcher.subscribe(move || tx.send(()).is_ok()).unwrap();
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    let next = root.join("palette.tmp");
    std::fs::write(&next, "{}").unwrap();
    std::fs::rename(&next, &path).unwrap();
    rx.recv_timeout(std::time::Duration::from_secs(3)).unwrap();
    watcher.poll();
    assert_eq!(watcher.for_desktop(light.clone()), Theme::light());
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
#[ignore = "run inside a Flatpak with read access to an exported host palette"]
fn flatpak_uses_host_palette_and_reloads_atomic_updates() {
    let home = std::path::PathBuf::from(std::env::var_os("HOME").unwrap());
    assert!(std::env::var_os("FLATPAK_ID").is_some());
    let path = Theme::palette_path().unwrap();
    let expected = std::env::var_os("HOST_XDG_STATE_HOME")
        .map(std::path::PathBuf::from)
        .unwrap_or_else(|| home.join(".local/state"))
        .join("triton/palette.json");
    assert_eq!(path, expected);
    let raw = std::fs::read_to_string(&path).unwrap();
    let exported = Theme::from_palette_json(&raw).unwrap();
    assert_eq!(*LiveThemeWatcher::new().theme(), exported);
    println!(
        "Loaded {} with primary {:?}",
        path.display(),
        exported.scheme.primary
    );

    // Exercise the same watcher with a private copy. Never change host preferences.
    let tmp = std::env::temp_dir().join(format!("palette-check-{}", std::process::id()));
    std::fs::create_dir(&tmp).unwrap();
    let copy = tmp.join("palette.json");
    std::fs::write(&copy, &raw).unwrap();
    let mut watcher = LiveThemeWatcher::from_path(copy.clone());
    let (tx, rx) = std::sync::mpsc::channel();
    watcher.subscribe(move || tx.send(()).is_ok()).unwrap();
    let mut json: serde_json::Value = serde_json::from_str(&raw).unwrap();
    json["variant"] = (if json["variant"] == "dark" {
        "light"
    } else {
        "dark"
    })
    .into();
    std::fs::write(tmp.join("incoming"), json.to_string()).unwrap();
    std::fs::rename(tmp.join("incoming"), copy).unwrap();
    rx.recv_timeout(std::time::Duration::from_secs(3)).unwrap();
    assert!(watcher.poll());
    assert_ne!(watcher.theme().variant, exported.variant);
    std::fs::remove_dir_all(tmp).unwrap();
}

#[test]
fn desktop_accents_keep_readable_foregrounds() {
    use triton_design::color::contrast;
    for color in [
        triton_engine::ColorPreference::Light,
        triton_engine::ColorPreference::Dark,
    ] {
        let theme = LiveThemeWatcher::from_paths(None, None).for_desktop(
            triton_engine::DesktopPreferences {
                color,
                accent: Some([126, 126, 126]),
                high_contrast: true,
                ..Default::default()
            },
        );
        let s = theme.scheme;
        assert!(contrast(s.primary, s.surface) >= 7.);
        assert!(contrast(s.on_primary, s.primary) >= 7.);
        assert!(contrast(s.on_surface, s.surface) >= 20.);
    }
}
