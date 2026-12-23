//! Headless `tree_json()`, `audit.rs`, WCAG contrast, and interactive focus /
//! overlay invariant tests for `triton-demo` (Phase 3 · #110).

use std::time::Duration;

use triton_demo::data::DataMode;
use triton_demo::pages::DemoPage;
use triton_demo::pages::navigation::NavDemoPage;
use triton_demo::theme_seeds::SeedPreset;
use triton_demo::{DemoAlert, DemoApp, DemoMsg, DemoState, WidthPreview};
use triton_design::color::{Color, Variant};
use triton_design::shape::Density;
use triton_engine::ui::{InputEvent, NodeKey};
use triton_engine::{HeadlessSession, Key, Modifiers, audit};

/// Advance virtual time and render until animations settle.
fn settle(app: &DemoApp, session: &mut HeadlessSession<DemoMsg>, steps: usize) {
    for _ in 0..steps {
        let _ = session.render(|ctx| app.build_view(ctx));
        session.advance(Duration::from_millis(16));
    }
    let _ = session.render(|ctx| app.build_view(ctx));
}

fn dispatch_all(app: &mut DemoApp, session: &mut HeadlessSession<DemoMsg>, msgs: Vec<DemoMsg>) {
    for msg in msgs {
        app.handle_msg(msg, session.now());
    }
    let _ = session.render(|ctx| app.build_view(ctx));
}

fn key_down(key: Key, modifiers: Modifiers) -> InputEvent {
    InputEvent::KeyDown {
        key,
        utf8: None,
        modifiers,
    }
}

fn relative_luminance(c: Color) -> f32 {
    let lin = |v: f32| {
        if v <= 0.04045 {
            v / 12.92
        } else {
            ((v + 0.055) / 1.055).powf(2.4)
        }
    };
    0.2126 * lin(c.r) + 0.7152 * lin(c.g) + 0.0722 * lin(c.b)
}

fn contrast_ratio(a: Color, b: Color) -> f32 {
    let la = relative_luminance(a);
    let lb = relative_luminance(b);
    let (hi, lo) = if la >= lb { (la, lb) } else { (lb, la) };
    (hi + 0.05) / (lo + 0.05)
}

/// Every page × {Dark, Light} × {Default, Compact} × {Normal, WorstCase}
/// passes universal frame physics laws (bounds, overflow, hit targets, no
/// overlapping text) and settles to zero idle frame churn.
#[test]
fn all_pages_variants_densities_and_datasets_pass_audit_and_calm_at_rest() {
    let (w, h) = (1180.0_f32, 780.0_f32);
    let mut violations = Vec::new();

    for variant in [Variant::Dark, Variant::Light] {
        for density in [Density::Default, Density::Compact] {
            for data_mode in [DataMode::Normal, DataMode::WorstCase] {
                for page in DemoPage::ALL {
                    let mut state = DemoState::new();
                    state.page = page;
                    state.variant = variant;
                    state.density = density;
                    state.data_mode = data_mode;
                    let app = DemoApp::with_state(state);

                    let mut session = HeadlessSession::new((w, h), 1.0);
                    session.set_window_tiled(true);
                    settle(&app, &mut session, 50);

                    if session.is_animating() {
                        violations.push(format!(
                            "{page:?}/{variant:?}/{density:?}/{data_mode:?}: still animating at rest"
                        ));
                    }

                    for v in audit::check_all(session.frame(), w) {
                        violations.push(format!(
                            "{page:?}/{variant:?}/{density:?}/{data_mode:?}: {v}"
                        ));
                    }
                }
            }
        }
    }

    assert!(
        violations.is_empty(),
        "triton-demo audit violations:\n  - {}",
        violations.join("\n  - ")
    );
}

/// Responsive breakpoints (Expanded with Inspector, Medium, Compact) pass
/// frame physics laws across every page, and SplitView collapses cleanly on Compact.
#[test]
fn responsive_breakpoints_and_inspector_pass_audit() {
    let sizes = [
        ("expanded+inspector", 1280.0_f32, 800.0_f32, true),
        ("medium", 840.0_f32, 680.0_f32, false),
        ("compact", 520.0_f32, 720.0_f32, false),
    ];
    let mut violations = Vec::new();

    for (label, w, h, inspector) in sizes {
        for page in DemoPage::ALL {
            let mut state = DemoState::new();
            state.page = page;
            state.show_inspector = inspector;
            let app = DemoApp::with_state(state);

            let mut session = HeadlessSession::new((w, h), 1.0);
            session.set_window_tiled(true);
            settle(&app, &mut session, 45);

            for v in audit::check_all(session.frame(), w) {
                violations.push(format!("{label}/{page:?}: {v}"));
            }

            let inspector_key = NodeKey::named("demo-inspector-pane");
            let has_inspector = session.hit_rect_key(inspector_key).is_some();
            if inspector {
                assert!(
                    has_inspector,
                    "Expanded SplitView with show_inspector=true must render inspector on {page:?}"
                );
            } else {
                assert!(
                    !has_inspector,
                    "Inspector must be hidden on {label}/{page:?}"
                );
            }
        }
    }

    assert!(
        violations.is_empty(),
        "responsive breakpoint audit violations:\n  - {}",
        violations.join("\n  - ")
    );
}

/// Every page produces valid `tree_json()` with finite non-negative rects,
/// visible text nodes, and expected semantic roles.
#[test]
fn tree_json_emits_valid_semantic_structure_for_every_page() {
    for page in DemoPage::ALL {
        let mut state = DemoState::new();
        state.page = page;
        let app = DemoApp::with_state(state);

        let mut session = HeadlessSession::new((1180.0, 780.0), 1.0);
        settle(&app, &mut session, 20);

        let raw = session.tree_json();
        let doc: serde_json::Value = serde_json::from_str(&raw)
            .unwrap_or_else(|e| panic!("{page:?} emitted invalid tree_json: {e}"));
        let nodes = doc["nodes"]
            .as_array()
            .unwrap_or_else(|| panic!("{page:?} missing nodes array"));
        assert!(!nodes.is_empty(), "{page:?} tree_json has zero nodes");

        for node in nodes {
            let r = &node["rect"];
            let x = r["x"].as_f64().unwrap_or(f64::NAN);
            let y = r["y"].as_f64().unwrap_or(f64::NAN);
            let w = r["w"].as_f64().unwrap_or(f64::NAN);
            let h = r["h"].as_f64().unwrap_or(f64::NAN);
            assert!(
                x.is_finite() && y.is_finite() && w >= 0.0 && h >= 0.0,
                "{page:?} emitted degenerate rect in tree_json: {r}"
            );
        }

        let has_labeled_text = nodes
            .iter()
            .any(|n| n["kind"].get("text").and_then(|t| t.as_str()).is_some());
        assert!(
            has_labeled_text,
            "{page:?} tree_json contains no text nodes"
        );

        let has_button_role = nodes.iter().any(|n| n["role"].as_str() == Some("button"));
        assert!(
            has_button_role,
            "{page:?} tree_json should expose semantic button roles"
        );
        if page == DemoPage::Collections {
            let has_group_role = nodes.iter().any(|n| n["role"].as_str() == Some("group"));
            let has_log_role = nodes.iter().any(|n| n["role"].as_str() == Some("log"));
            assert!(
                has_group_role && has_log_role,
                "Collections tree_json should expose card group and console log roles"
            );
        }
    }
}

/// Live `WidthPreview::Compact` drives real `SizeClass::Compact` responsive
/// collapse (e.g. CardGrid stacks to 1 column and inspector hides even on a
/// wide host window).
#[test]
fn width_preview_compact_drives_real_responsive_size_class() {
    let mut state = DemoState::new();
    state.page = DemoPage::Collections;
    state.show_inspector = true;
    state.width_preview = WidthPreview::Expanded;
    let mut app = DemoApp::with_state(state);

    let mut session = HeadlessSession::new((1280.0, 800.0), 1.0);
    session.set_window_tiled(true);
    settle(&app, &mut session, 15);
    assert!(
        session
            .hit_rect_key(NodeKey::named("demo-inspector-pane"))
            .is_some(),
        "Expanded preview should show inspector"
    );

    app.handle_msg(
        DemoMsg::SetWidthPreview(WidthPreview::Compact),
        session.now(),
    );
    settle(&app, &mut session, 15);
    assert!(
        session
            .hit_rect_key(NodeKey::named("demo-inspector-pane"))
            .is_none(),
        "Compact preview must hide the Expanded-only inspector"
    );
    let hits = audit::check_all(session.frame(), 1280.0);
    assert!(
        hits.is_empty(),
        "Compact preview must pass layout audit: {hits:?}"
    );
}

/// Every dynamic wallpaper seed preset × {Dark, Light} satisfies WCAG AA
/// contrast measured directly against its immediate parent surface container.
#[test]
fn all_wallpaper_seed_presets_meet_wcag_aa_on_immediate_surfaces() {
    for preset in SeedPreset::ALL {
        for variant in [Variant::Dark, Variant::Light] {
            let s = preset.theme(variant).scheme;
            let text_pairs = [
                ("on_surface / surface", s.on_surface, s.surface),
                (
                    "on_surface / surface_container_low",
                    s.on_surface,
                    s.surface_container_low,
                ),
                (
                    "on_surface / surface_container",
                    s.on_surface,
                    s.surface_container,
                ),
                (
                    "on_surface_variant / surface_container",
                    s.on_surface_variant,
                    s.surface_container,
                ),
                ("on_primary / primary", s.on_primary, s.primary),
                (
                    "on_primary_container / primary_container",
                    s.on_primary_container,
                    s.primary_container,
                ),
                (
                    "on_secondary_container / secondary_container",
                    s.on_secondary_container,
                    s.secondary_container,
                ),
                (
                    "on_error_container / error_container",
                    s.on_error_container,
                    s.error_container,
                ),
            ];
            for (pair_name, fg, bg) in text_pairs {
                let ratio = contrast_ratio(fg, bg);
                assert!(
                    ratio >= 4.5,
                    "{preset:?}/{variant:?} {pair_name} contrast {ratio:.2}:1 < 4.5:1"
                );
            }
        }
    }
}

/// Reduced motion settles rapidly with zero idle frame churn on every page.
#[test]
fn reduced_motion_settles_quietly_across_all_pages() {
    for page in DemoPage::ALL {
        let mut state = DemoState::new();
        state.page = page;
        let app = DemoApp::with_state(state);

        let mut session = HeadlessSession::new((1180.0, 780.0), 1.0);
        session.set_reduce_motion(true);
        settle(&app, &mut session, 20);
        assert!(
            !session.is_animating(),
            "{page:?} must be calm at rest under reduce_motion"
        );
    }
}

/// NavigationView pushes sub-pages and pops cleanly on `Alt+Left` and `Esc`.
#[test]
fn navigation_view_pushes_and_pops_via_keyboard() {
    let mut state = DemoState::new();
    state.page = DemoPage::Navigation;
    let mut app = DemoApp::with_state(state);
    let mut session = HeadlessSession::new((1180.0, 780.0), 1.0);
    settle(&app, &mut session, 10);

    assert_eq!(app.state.nav_stack.depth(), 1);
    app.handle_msg(
        DemoMsg::NavPush(NavDemoPage::WorkspaceProfile),
        session.now(),
    );
    app.handle_msg(DemoMsg::NavPush(NavDemoPage::NetworkPolicy), session.now());
    let _ = session.render(|ctx| app.build_view(ctx));
    assert_eq!(app.state.nav_stack.depth(), 3);

    // Alt+Left pops one level.
    let alt = Modifiers {
        alt: true,
        ..Modifiers::default()
    };
    let msgs = session.dispatch(&key_down(Key::Left, alt));
    dispatch_all(&mut app, &mut session, msgs);
    assert_eq!(app.state.nav_stack.depth(), 2);

    // Esc pops back to root.
    let msgs = session.dispatch(&key_down(Key::Escape, Modifiers::default()));
    dispatch_all(&mut app, &mut session, msgs);
    assert_eq!(app.state.nav_stack.depth(), 1);
}

/// ComboRow opens its anchored popover and selects via keyboard arrows + Enter,
/// ExpanderRow toggles nested rows via `WidgetStateStore`, and ActionRow
/// hover-revealed secondary actions remain visible when moving onto a child button.
#[test]
fn preferences_rows_combo_expander_and_hover_actions_work_end_to_end() {
    let mut state = DemoState::new();
    state.page = DemoPage::Preferences;
    let mut app = DemoApp::with_state(state);
    let mut session = HeadlessSession::new((1180.0, 780.0), 1.0);
    settle(&app, &mut session, 15);

    // 1. Hover ActionRow -> hover-revealed copy button appears; moving onto the
    //    copy button keeps it visible (`is_hovered_within`).
    let action_key = NodeKey::named("demo-pref-action");
    let copy_key = NodeKey::named("demo-pref-hover-copy");
    assert!(
        session.hit_rect_key(copy_key).is_none(),
        "hover actions must stay hidden at rest"
    );
    let row_rect = session.hit_rect_key(action_key).expect("ActionRow rect");
    let _ = session.dispatch(&InputEvent::PointerMove {
        x: row_rect.x + 40.0,
        y: row_rect.y + row_rect.h * 0.5,
    });
    let _ = session.render(|ctx| app.build_view(ctx));
    let copy_rect = session
        .hit_rect_key(copy_key)
        .expect("hover action must appear when row is hovered");
    let _ = session.dispatch(&InputEvent::PointerMove {
        x: copy_rect.x + copy_rect.w * 0.5,
        y: copy_rect.y + copy_rect.h * 0.5,
    });
    let _ = session.render(|ctx| app.build_view(ctx));
    assert!(
        session.hit_rect_key(copy_key).is_some(),
        "hover action must stay visible while pointer is over the child action button"
    );

    // 2. Click ComboRow to open popover, Down + Enter to pick option 1.
    let combo_key = NodeKey::named("demo-pref-combo-renderer");
    let msgs = session.tap_node(combo_key).expect("tap ComboRow");
    dispatch_all(&mut app, &mut session, msgs);
    assert!(
        !session.frame().overlays.is_empty(),
        "ComboRow popover overlay should mount on click"
    );

    let _ = session.dispatch(&key_down(Key::Down, Modifiers::default()));
    let _ = session.render(|ctx| app.build_view(ctx));
    let msgs = session.dispatch(&key_down(Key::Enter, Modifiers::default()));
    dispatch_all(&mut app, &mut session, msgs);
    assert_eq!(app.state.pref_renderer_idx, 1);
    assert!(
        session.frame().overlays.is_empty(),
        "ComboRow popover overlay should close after selecting an option"
    );

    // 3. Click ExpanderRow header to reveal nested rows.
    let exp_key = NodeKey::named("demo-pref-expander");
    let nested_key = NodeKey::named("demo-pref-nested-vrr");
    assert!(session.hit_rect_key(nested_key).is_none());
    let msgs = session
        .tap_node(exp_key.child("header"))
        .expect("tap ExpanderRow header");
    dispatch_all(&mut app, &mut session, msgs);
    assert!(
        session.hit_rect_key(nested_key).is_some(),
        "ExpanderRow must reveal nested rows when expanded"
    );
}

/// CardGrid keeps quick actions hidden at rest and reveals its frosted Glass
/// pill on hover (`progressive disclosure`).
#[test]
fn card_grid_progressive_disclosure_reveals_quick_actions_on_hover() {
    let mut state = DemoState::new();
    state.page = DemoPage::Collections;
    let app = DemoApp::with_state(state);
    let mut session = HeadlessSession::new((1180.0, 780.0), 1.0);
    settle(&app, &mut session, 15);

    let card_key = NodeKey::named("demo-card-mercury-dev");
    let run_action_key = card_key.child("run");
    assert!(
        session.hit_rect_key(run_action_key).is_none(),
        "CardGrid quick-action button must be hidden at rest"
    );

    let rect = session.hit_rect_key(card_key).expect("CollectionCard rect");
    let _ = session.dispatch(&InputEvent::PointerMove {
        x: rect.x + rect.w * 0.5,
        y: rect.y + 40.0,
    });
    let _ = session.render(|ctx| app.build_view(ctx));
    assert!(
        session.hit_rect_key(run_action_key).is_some(),
        "CardGrid quick-action button must reveal on hover"
    );
}

/// AlertDialog mounts in modal overlay and dismisses on `Esc`; ToastOverlay
/// displays queued toasts without stealing focus; Tab traversal activates `:focus-visible`.
#[test]
fn overlays_modal_esc_toast_and_keyboard_focus_visible_work() {
    let mut state = DemoState::new();
    state.page = DemoPage::Overlays;
    let mut app = DemoApp::with_state(state);
    let mut session = HeadlessSession::new((1180.0, 780.0), 1.0);
    settle(&app, &mut session, 15);

    // Tab activates keyboard focus-visible.
    let _ = session.dispatch(&key_down(Key::Tab, Modifiers::default()));
    let _ = session.render(|ctx| app.build_view(ctx));
    let focused_before = session.interaction().focused;
    assert!(
        focused_before.is_some(),
        "Tab must focus an interactive control"
    );

    // Pushing a toast must not steal focus.
    app.handle_msg(
        DemoMsg::undo_toast("Background export complete"),
        session.now(),
    );
    let _ = session.render(|ctx| app.build_view(ctx));
    assert_eq!(
        session.interaction().focused,
        focused_before,
        "ToastOverlay must never steal keyboard focus"
    );

    // Opening AlertDialog mounts modal and dismisses on Esc.
    app.handle_msg(DemoMsg::OpenAlert(DemoAlert::Destructive), session.now());
    let _ = session.render(|ctx| app.build_view(ctx));
    assert!(
        session
            .hit_rect_key(NodeKey::named("demo-alert-dialog"))
            .is_some(),
        "AlertDialog must mount when active"
    );

    let msgs = session.dispatch(&key_down(Key::Escape, Modifiers::default()));
    dispatch_all(&mut app, &mut session, msgs);
    assert!(
        app.state.alert.is_none(),
        "AlertDialog must dismiss on Escape"
    );
}

/// ApplicationWindow toggles fullscreen via `F11` without app boilerplate.
#[test]
fn application_window_f11_shortcut_toggles_fullscreen() {
    let app = DemoApp::new();
    let mut session = HeadlessSession::new((1180.0, 780.0), 1.0);
    settle(&app, &mut session, 10);

    assert!(!session.window_fullscreen());
    let _ = session.dispatch(&key_down(Key::F11, Modifiers::default()));
    let _ = session.render(|ctx| app.build_view(ctx));
    assert!(
        session.window_fullscreen(),
        "ApplicationWindow must handle F11 fullscreen toggle automatically"
    );
}
