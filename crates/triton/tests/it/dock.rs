//! Dock integration tests: autohide reveal/hide, Gaussian bell-curve hover
//! magnification, pin/unpin/reorder, launch/focus/cycle, and 0fps at rest.

use std::time::Duration;

use triton::testing::{
    DOCK_HIDE_DELAY, DOCK_REVEAL_DELAY_DEFAULT, DockMode, NiriAction, SurfaceRole,
};
use triton::{BackendMode, ShellMessage, SurfaceId, TritonShell};
use triton_engine::{AppCommand, HeadlessSession, PointerButton, ShellApp};

fn dock_surface(app: &TritonShell) -> (SurfaceId, triton_engine::SurfaceSpec) {
    app.surfaces()
        .into_iter()
        .find(|(id, _)| id.role == SurfaceRole::Dock)
        .expect("dock surface mounted")
}

#[test]
fn bell_curve_magnifies_hovered_icon_and_neighbors_then_settles_to_zero_fps() {
    let mut app = TritonShell::new(BackendMode::Fake);
    app.state_mut().prefs.dock_mode = DockMode::Pinned;
    let mut session = HeadlessSession::<ShellMessage>::new((1920.0, 340.0), 1.0);

    let (id, spec) = dock_surface(&app);
    session.render_surface(&mut app, id, spec.sizing);

    // Rest state: all icons at 1.0x and settled (0fps).
    let rest_w = session
        .hit_rect("dock-item-eDP-1-org.gnome.Nautilus")
        .expect("nautilus slot")
        .w;
    assert!((rest_w - triton::metric::dock::SLOT).abs() < 0.5);
    assert!(!session.is_animating());

    // Hover the middle pinned icon (Nautilus, index 2 of 5).
    session
        .hover_key("dock-item-eDP-1-org.gnome.Nautilus")
        .expect("hover nautilus");
    // Render a few frames over 400ms so the spring settles.
    for _ in 0..8 {
        session.advance(Duration::from_millis(50));
        session.render_surface(&mut app, id, spec.sizing);
    }

    let center_w = session
        .hit_rect("dock-item-eDP-1-org.gnome.Nautilus")
        .expect("center slot")
        .w;
    let neighbor_w = session
        .hit_rect("dock-item-eDP-1-com.mitchellh.ghostty")
        .expect("neighbor slot")
        .w;
    let outer_w = session
        .hit_rect("dock-item-eDP-1-firefox")
        .expect("outer slot")
        .w;

    assert!(
        center_w > neighbor_w && neighbor_w > outer_w && outer_w > rest_w,
        "expected bell curve: center={center_w} > neighbor={neighbor_w} > outer={outer_w} > rest={rest_w}"
    );

    // Exercise the real press -> reorder capture -> release path over several frames.
    let icon = "dock-item-eDP-1-org.gnome.Nautilus";
    let rect = session.hit_rect(icon).unwrap();
    let (x, y) = (rect.x + rect.w / 2.0, rect.y + rect.h / 2.0);
    for event in [
        triton_engine::InputEvent::PointerDown { x, y, button: 272 },
        triton_engine::InputEvent::PointerUp { x, y, button: 272 },
    ] {
        for msg in session.dispatch(&event) {
            app.update(id, msg, session.now());
        }
        for _ in 0..6 {
            session.advance(Duration::from_millis(40));
            session.render_surface(&mut app, id, spec.sizing);
            assert!(session.hit_rect(icon).unwrap().w > center_w * 0.95);
        }
    }
    for msg in session.click_key(icon, PointerButton::Secondary).unwrap() {
        app.update(id, msg, session.now());
    }
    session.render_surface(&mut app, id, spec.sizing);
    session.hover_key("dock-menu-unpin").unwrap();
    for _ in 0..10 {
        session.advance(Duration::from_millis(50));
        session.render_surface(&mut app, id, spec.sizing);
    }
    assert!(session.hit_rect(icon).unwrap().w > center_w * 0.95);
    for msg in session.dispatch(&triton_engine::InputEvent::KeyDown {
        key: triton_engine::Key::Escape,
        utf8: None,
        modifiers: Default::default(),
    }) {
        app.update(id, msg, session.now());
    }

    // Leave the surface: icons spring back to 1.0x and settle at 0fps.
    session.pointer_leave(&mut app, id);
    for _ in 0..12 {
        session.advance(Duration::from_millis(60));
        session.render_surface(&mut app, id, spec.sizing);
    }

    let settled_w = session
        .hit_rect("dock-item-eDP-1-org.gnome.Nautilus")
        .expect("settled slot")
        .w;
    assert!((settled_w - rest_w).abs() < 0.5, "settled_w = {settled_w}");
    assert!(!session.is_animating(), "dock must rest at 0fps");
}

#[test]
fn dock_clicks_launch_focus_and_context_menu_pins_and_unpins() {
    let mut app = TritonShell::new(BackendMode::Fake);
    app.state_mut().prefs.dock_mode = DockMode::Pinned;
    let mut session = HeadlessSession::<ShellMessage>::new((1920.0, 340.0), 1.0);

    let (id, spec) = dock_surface(&app);
    session.render_surface(&mut app, id, spec.sizing);

    // Left-click pinned idle Firefox -> Spawn.
    let msgs = session
        .tap_key("dock-item-eDP-1-firefox")
        .expect("click firefox");
    for msg in msgs {
        app.update(id, msg, session.now());
    }
    assert!(
        app.sent_actions().iter().any(
            |a| matches!(a, NiriAction::Spawn(cmd) if cmd.first().is_some_and(|c| c == "firefox"))
        ),
        "expected Spawn(firefox), got {:?}",
        app.sent_actions()
    );

    // Left-click running Geary -> FocusWindow(20).
    let msgs = session
        .tap_key("dock-item-eDP-1-org.gnome.Geary")
        .expect("click geary");
    for msg in msgs {
        app.update(id, msg, session.now());
    }
    assert!(
        app.sent_actions().contains(&NiriAction::FocusWindow(20)),
        "expected FocusWindow(20)"
    );

    // Right-click unpinned running triton.dev (no desktop entry) -> Pin must NOT be offered.
    let msgs = session
        .click_key("dock-item-eDP-1-triton.dev", PointerButton::Secondary)
        .expect("right-click triton.dev");
    for msg in msgs {
        app.update(id, msg, session.now());
    }
    session.render_surface(&mut app, id, spec.sizing);
    assert!(
        session.hit_rect("dock-menu-pin").is_none(),
        "unresolved app without a desktop entry should not offer Pin to Dock"
    );

    assert_eq!(
        dock_surface(&app).1.keyboard,
        triton_engine::SurfaceKeyboard::Exclusive
    );
    for msg in session.dispatch(&triton_engine::InputEvent::KeyDown {
        key: triton_engine::Key::Escape,
        utf8: None,
        modifiers: Default::default(),
    }) {
        app.update(id, msg, session.now());
    }
    session.render_surface(&mut app, id, spec.sizing);
    assert!(session.hit_rect("dock-context-menu").is_none());
    assert_eq!(
        dock_surface(&app).1.keyboard,
        triton_engine::SurfaceKeyboard::None
    );

    // Add a running unpinned app with a valid desktop entry (Calculator) -> Pin works.
    app.state_mut().windows.push(triton::testing::WindowInfo {
        id: 30,
        title: "Calculator".into(),
        app_id: Some("org.gnome.Calculator".into()),
        workspace_id: Some(1),
        is_focused: false,
        is_urgent: false,
        is_floating: false,
        covers_bar: true,
        focused_at: 5,
    });
    session.render_surface(&mut app, id, spec.sizing);
    let msgs = session
        .click_key(
            "dock-item-eDP-1-org.gnome.Calculator",
            PointerButton::Secondary,
        )
        .expect("right-click calculator");
    for msg in msgs {
        app.update(id, msg, session.now());
    }
    session.render_surface(&mut app, id, spec.sizing);
    let msgs = session.tap_key("dock-menu-pin").expect("click pin");
    for msg in msgs {
        app.update(id, msg, session.now());
    }
    assert!(app.state().dock_pins.is_pinned("org.gnome.Calculator"));
}

#[test]
fn drag_reorder_uses_origin_index_and_never_overshoots() {
    let mut app = TritonShell::new(BackendMode::Fake);
    app.state_mut().prefs.dock_mode = DockMode::Pinned;
    let (id, _) = dock_surface(&app);
    let now = std::time::Instant::now();

    // Pinned order starts as: [firefox, ghostty, Nautilus, Geary].
    app.update(
        id,
        ShellMessage::Dock(triton::testing::DockMsg::DragStart {
            app_id: "firefox".into(),
            origin_index: 0,
        }),
        now,
    );
    // Repeated motion events at +1 slot must keep firefox at index 1, never overshooting.
    for _ in 0..5 {
        app.update(
            id,
            ShellMessage::Dock(triton::testing::DockMsg::DragMove(1)),
            now,
        );
    }
    app.update(
        id,
        ShellMessage::Dock(triton::testing::DockMsg::DragEnd),
        now,
    );
    assert_eq!(
        app.state().dock_pins.pinned,
        vec![
            "com.mitchellh.ghostty",
            "firefox",
            "org.gnome.Nautilus",
            "org.gnome.Geary",
        ]
    );
}

#[test]
fn closing_unpinned_app_clears_open_menu_and_releases_autohide_hold() {
    let mut app = TritonShell::new(BackendMode::Fake);
    let mut session = HeadlessSession::<ShellMessage>::new((1920.0, 340.0), 1.0);
    let (id, spec) = dock_surface(&app);
    session.render_surface(&mut app, id, spec.sizing);

    // Reveal the Autohide dock and open a context menu on unpinned triton.dev.
    let cmds = session.pointer_enter(&mut app, id, (960.0, 339.0));
    let reveal_tag = cmds
        .iter()
        .find_map(|c| match c {
            AppCommand::ScheduleTimer { tag, .. } => Some(*tag),
            _ => None,
        })
        .expect("reveal timer");
    session.advance(DOCK_REVEAL_DELAY_DEFAULT + Duration::from_millis(20));
    let _ = app.on_timer(reveal_tag, session.now());
    session.advance(Duration::from_millis(300));
    session.render_surface(&mut app, id, spec.sizing);

    let msgs = session
        .click_key("dock-item-eDP-1-triton.dev", PointerButton::Secondary)
        .expect("right-click triton.dev");
    for msg in msgs {
        app.update(id, msg, session.now());
    }
    // Pointer leaves while menu is open -> dock stays held open.
    let cmds = session.pointer_leave(&mut app, id);
    assert!(
        !cmds
            .iter()
            .any(|c| matches!(c, AppCommand::ScheduleTimer { .. })),
        "held dock should not schedule hide while menu is open"
    );

    // Now triton.dev exits while another window (Geary) stays on workspace 1.
    app.state_mut().windows.retain(|w| w.id != 10);
    app.state_mut().windows[0].workspace_id = Some(1);
    let cmds = app.update(id, ShellMessage::None, session.now());
    let hide_tag = cmds
        .iter()
        .find_map(|c| match c {
            AppCommand::ScheduleTimer { tag, .. } => Some(*tag),
            _ => None,
        })
        .expect("clearing stale menu must schedule hide timer");
    session.advance(DOCK_HIDE_DELAY + Duration::from_millis(20));
    let _ = app.on_timer(hide_tag, session.now());
    session.advance(Duration::from_millis(300));
    session.render_surface(&mut app, id, spec.sizing);
    assert!(
        session.hit_rect("dock-item-eDP-1-firefox").is_none(),
        "dock must retract once stale menu hold is released"
    );
}

#[test]
fn autohide_dock_reveals_on_bottom_edge_and_hides_on_leave() {
    let mut app = TritonShell::new(BackendMode::Fake);
    let mut session = HeadlessSession::<ShellMessage>::new((1920.0, 340.0), 1.0);

    let (id, spec) = dock_surface(&app);
    session.render_surface(&mut app, id, spec.sizing);

    // Workspace 1 has a window in fake_dev(), so dock starts hidden.
    let cmds = session.pointer_enter(&mut app, id, (960.0, 339.0));
    let reveal_tag = cmds
        .iter()
        .find_map(|c| match c {
            AppCommand::ScheduleTimer { tag, .. } => Some(*tag),
            _ => None,
        })
        .expect("reveal timer scheduled");
    session.advance(DOCK_REVEAL_DELAY_DEFAULT + Duration::from_millis(20));
    let _ = app.on_timer(reveal_tag, session.now());
    session.advance(Duration::from_millis(300));
    session.render_surface(&mut app, id, spec.sizing);
    assert!(
        session.hit_rect("dock-item-eDP-1-firefox").is_some(),
        "dock should be revealed after bottom-edge hover"
    );

    // Pointer leaves -> hides after DOCK_HIDE_DELAY.
    let cmds = session.pointer_leave(&mut app, id);
    let hide_tag = cmds
        .iter()
        .find_map(|c| match c {
            AppCommand::ScheduleTimer { tag, .. } => Some(*tag),
            _ => None,
        })
        .expect("hide timer scheduled");
    session.advance(DOCK_HIDE_DELAY + Duration::from_millis(20));
    let _ = app.on_timer(hide_tag, session.now());
    session.advance(Duration::from_millis(300));
    session.render_surface(&mut app, id, spec.sizing);
    assert!(
        session.hit_rect("dock-item-eDP-1-firefox").is_none(),
        "dock should retract after pointer leave"
    );
    assert!(!app.is_animating(id, session.now()));
}

#[test]
#[ignore = "reads host desktop apps and icon theme to render visual preview PNGs"]
fn real_icons_visual_preview() {
    use std::path::Path;
    use std::sync::Arc;
    use triton_design::color::{Color, Variant};
    use triton_engine::{HeadlessRenderer, ImageData, Rgba};
    use triton_services::{apps, icons};

    let installed = apps::scan();
    let theme = icons::Theme::current();
    // Pick up to 6 recognizable installed apps that resolve to a real icon file.
    let mut picked = Vec::new();
    for app in &installed {
        let Some(icon_name) = app.icon.as_deref() else {
            continue;
        };
        if let Some(path) = theme.lookup(icon_name, 128)
            && let Some(data) = decode_icon_file(&path, 128)
        {
            picked.push((app.clone(), icon_name.to_owned(), data));
            if picked.len() >= 6 {
                break;
            }
        }
    }
    assert!(
        !picked.is_empty(),
        "expected at least one host app with a decodable icon"
    );

    let out_dir = Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .unwrap()
        .parent()
        .unwrap()
        .join("target/snap-dock-real");
    std::fs::create_dir_all(&out_dir).unwrap();

    let mut renderer = HeadlessRenderer::new().expect("headless renderer");

    for (variant, vname, backdrop) in [
        (Variant::Dark, "dark", Rgba::from_rgb(0.11, 0.13, 0.17)),
        (Variant::Light, "light", Rgba::from_rgb(0.84, 0.86, 0.90)),
    ] {
        let mut app = TritonShell::new(BackendMode::Fake);
        app.state_mut().prefs.dock_mode = DockMode::Pinned;
        let scheme = triton::testing::scheme_from_seed(Color::from_rgb8(0x3B, 0x82, 0xF6), variant);
        app.state_mut().theme = triton_kit::Theme { scheme, variant };
        app.state_mut().apps = Arc::new(picked.iter().map(|(a, _, _)| a.clone()).collect());
        let pin_ids: Vec<String> = picked
            .iter()
            .take(picked.len().saturating_sub(1).max(1))
            .map(|(a, _, _)| a.id.clone())
            .collect();
        app.state_mut().dock_pins = triton::dock_pins::DockPins::from_list(pin_ids);
        // Mark the 2nd pinned app as running and the last app as unpinned + focused.
        let mut windows = Vec::new();
        if let Some((a, _, _)) = picked.get(1) {
            windows.push(triton::testing::WindowInfo {
                id: 20,
                title: a.name.clone(),
                app_id: Some(a.id.clone()),
                workspace_id: Some(1),
                is_focused: false,
                is_urgent: false,
                is_floating: false,
                covers_bar: true,
                focused_at: 10,
            });
        }
        if let Some((a, _, _)) = picked.last() {
            windows.push(triton::testing::WindowInfo {
                id: 10,
                title: a.name.clone(),
                app_id: Some(a.id.clone()),
                workspace_id: Some(1),
                is_focused: true,
                is_urgent: false,
                is_floating: false,
                covers_bar: true,
                focused_at: 20,
            });
        }
        app.state_mut().windows = windows;
        for (_, icon_name, data) in &picked {
            app.state_mut().pictures.put(
                triton::testing::PictureKey::Icon(icon_name.clone()),
                ImageData::from_rgba(data.width, data.height, data.rgba.clone()).unwrap(),
            );
        }

        let mut session = HeadlessSession::<ShellMessage>::new((1920.0, 340.0), 1.75);
        let (id, spec) = dock_surface(&app);
        session.render_surface(&mut app, id, spec.sizing);
        renderer
            .snap_png_with_backdrop(
                &mut session,
                backdrop,
                out_dir.join(format!("dock-{vname}-rest.png")),
            )
            .expect("snap rest");

        // Now hover the middle app to capture the Gaussian bell-curve magnification + tooltip!
        let mid_id = &picked[picked.len() / 2].0.id;
        session
            .hover_key(&format!("dock-item-eDP-1-{mid_id}"))
            .expect("hover mid");
        for _ in 0..10 {
            session.advance(Duration::from_millis(45));
            session.render_surface(&mut app, id, spec.sizing);
        }
        renderer
            .snap_png_with_backdrop(
                &mut session,
                backdrop,
                out_dir.join(format!("dock-{vname}-hover.png")),
            )
            .expect("snap hover");
    }
}

fn decode_icon_file(path: &std::path::Path, side: u32) -> Option<triton_engine::ImageData> {
    let bytes = std::fs::read(path).ok()?;
    if path.extension().and_then(|e| e.to_str()) == Some("svg") {
        let tree = resvg::usvg::Tree::from_data(&bytes, &resvg::usvg::Options::default()).ok()?;
        let mut pixmap = resvg::tiny_skia::Pixmap::new(side, side)?;
        let size = tree.size();
        let scale = (side as f32 / size.width()).min(side as f32 / size.height());
        let tx = (side as f32 - size.width() * scale) * 0.5;
        let ty = (side as f32 - size.height() * scale) * 0.5;
        let transform =
            resvg::tiny_skia::Transform::from_scale(scale, scale).post_translate(tx, ty);
        resvg::render(&tree, transform, &mut pixmap.as_mut());
        let mut rgba = pixmap.take();
        for px in rgba.as_chunks_mut::<4>().0 {
            let a = px[3];
            if a > 0 && a < 255 {
                let f = 255.0 / f32::from(a);
                px[0] = (f32::from(px[0]) * f).round().min(255.0) as u8;
                px[1] = (f32::from(px[1]) * f).round().min(255.0) as u8;
                px[2] = (f32::from(px[2]) * f).round().min(255.0) as u8;
            }
        }
        return triton_engine::ImageData::from_rgba(side, side, rgba);
    }
    let img = image::load_from_memory(&bytes).ok()?.to_rgba8();
    let (w, h) = img.dimensions();
    triton_engine::ImageData::from_rgba(w, h, img.into_raw())
}

#[test]
fn dock_stays_interactive_and_dismisses_open_panel() {
    let mut app = TritonShell::new(BackendMode::Fake);
    app.state_mut().prefs.dock_mode = DockMode::Pinned;
    let mut panel_session = HeadlessSession::<ShellMessage>::new((1920.0, 1080.0), 1.0);

    // Open the Launcher panel.
    let bar_id = app
        .surfaces()
        .into_iter()
        .find(|(id, _)| id.role == SurfaceRole::Bar)
        .expect("bar surface")
        .0;
    app.update(bar_id, ShellMessage::LauncherClicked, panel_session.now());
    assert!(
        app.state().panel.as_ref().is_some_and(|p| p.is_open()),
        "launcher should be open"
    );

    // Render the Launcher panel and check its actual hit targets:
    // - center-bottom (dock pill) must NOT hit the panel backdrop (passes through to Dock)
    // - far-left bottom (beside the dock pill) MUST hit the panel backdrop (never leaks to apps)
    let (launcher_id, launcher_spec) = app
        .surfaces()
        .into_iter()
        .find(|(id, _)| matches!(id.role, SurfaceRole::Panel(_)))
        .expect("launcher panel surface");
    assert!(
        launcher_spec.shaped_input,
        "launcher overlay should use shaped_input to leave the dock interactive"
    );
    let click_at = |s: &mut HeadlessSession<ShellMessage>, x: f32, y: f32| {
        let mut msgs = s.dispatch(&triton_engine::InputEvent::PointerDown { x, y, button: 272 });
        msgs.extend(s.dispatch(&triton_engine::InputEvent::PointerUp { x, y, button: 272 }));
        msgs
    };
    panel_session.render_surface(&mut app, launcher_id, launcher_spec.sizing);
    assert!(
        click_at(&mut panel_session, 960.0, 1050.0).is_empty(),
        "dock pill center must pass through the launcher panel"
    );
    assert_eq!(
        click_at(&mut panel_session, 40.0, 1050.0),
        vec![ShellMessage::DismissPanel],
        "space beside the pinned dock pill must stay covered by the dismiss backdrop"
    );

    // In hidden Autohide mode, only the 8px bottom reveal strip passes through;
    // clicking 24px above the bottom must still hit the panel dismiss backdrop.
    app.state_mut().prefs.dock_mode = DockMode::Autohide;
    panel_session.render_surface(&mut app, launcher_id, launcher_spec.sizing);
    assert!(
        click_at(&mut panel_session, 960.0, 1076.0).is_empty(),
        "8px bottom autohide reveal strip must pass through"
    );
    assert_eq!(
        click_at(&mut panel_session, 960.0, 1056.0),
        vec![ShellMessage::DismissPanel],
        "area above the 8px autohide reveal strip must remain covered by the dismiss backdrop"
    );

    // Restore Pinned mode and verify clicking a dock app activates it and dismisses the panel.
    app.state_mut().prefs.dock_mode = DockMode::Pinned;
    let (dock_id, dock_spec) = dock_surface(&app);
    let mut dock_session = HeadlessSession::<ShellMessage>::new((1920.0, 340.0), 1.0);
    dock_session.render_surface(&mut app, dock_id, dock_spec.sizing);
    let msgs = dock_session
        .tap_key("dock-item-eDP-1-org.gnome.Geary")
        .expect("click geary on dock");
    for msg in msgs {
        app.update(dock_id, msg, dock_session.now());
    }
    assert!(
        app.sent_actions().contains(&NiriAction::FocusWindow(20)),
        "dock click should focus Geary"
    );
    assert!(
        app.state().panel.as_ref().is_none_or(|p| !p.is_open()),
        "dock activation should dismiss the open launcher panel"
    );
}
