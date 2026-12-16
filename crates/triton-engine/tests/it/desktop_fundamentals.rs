//! Integration tests for Phase 1 desktop-first engine fundamentals:
//! - #101: Keyed widget-local state store, unmount GC, scoped keys & local actions
//! - #102: Anchored overlay portal (popovers, tooltips, modals, flip/clamp, dismiss)
//! - #103: Keyboard focus traversal (Tab / Shift+Tab), focus trap + restore, :focus-visible & shortcuts
//! - #104: Scroll-edge state & responsive window signals (`SizeClass`, `window_focused`, `window_tiled`)
//! - #114: Clipboard paste routing & shaped glyph hit-testing
//! - #115: Per-element cursor shapes
//! - #116: Virtualized list & grid scrolling

use triton_engine::{
    CursorShape, FontSpec, HeadlessSession, InputEvent, Key, Modifiers, NodeKey, OverlayPlacement,
    OverlaySpec, Rgba, Shortcut, SizeClass, VirtualGrid, VirtualList, box_, col, text,
    virtual_grid, virtual_list, virtual_list_variable,
};

#[test]
fn widget_local_state_persists_mutates_and_gcs_on_unmount() {
    let mut session = HeadlessSession::<()>::new((300.0, 200.0), 1.0);
    let mut show_widget = true;

    let render_view = |show: bool, ctx: &mut triton_engine::ViewContext<'_>| {
        col().size(300.0, 200.0).child_opt(show.then(|| {
            ctx.scope("section", |ctx| {
                let k = ctx.key("counter");
                let count = *ctx.state::<u32>(k);
                box_()
                    .id(k)
                    .size(120.0, 40.0)
                    .bg(Rgba::WHITE)
                    .on_click_local(move |cx| {
                        cx.state.update::<u32, _>(k, |c| *c += 1);
                    })
                    .child(text(
                        format!("Count: {count}"),
                        FontSpec::ui(14.0),
                        Rgba::BLACK,
                    ))
            })
        }))
    };

    session.render(|ctx| render_view(show_widget, ctx));
    assert_eq!(session.widget_state().len(), 1);

    let key = NodeKey::named("section").child("counter");
    let rect = session.frame().rect_of(key).unwrap();
    session.dispatch(&InputEvent::PointerDown {
        x: rect.x + 10.0,
        y: rect.y + 10.0,
        button: 272,
    });
    session.dispatch(&InputEvent::PointerUp {
        x: rect.x + 10.0,
        y: rect.y + 10.0,
        button: 272,
    });
    session.render(|ctx| render_view(show_widget, ctx));
    assert_eq!(session.widget_state().peek::<u32>(key), Some(&1));

    // Unmount widget -> automatic GC on end_frame.
    show_widget = false;
    session.render(|ctx| render_view(show_widget, ctx));
    assert!(session.widget_state().is_empty());
}

#[test]
fn scoped_keys_prevent_collisions_across_sibling_sections() {
    let mut session = HeadlessSession::<()>::new((300.0, 200.0), 1.0);
    let mut k_a = NodeKey(0);
    let mut k_b = NodeKey(0);
    session.render(|ctx| {
        ctx.scope("alpha", |ctx| {
            k_a = ctx.key("toggle");
            *ctx.state::<bool>(k_a) = true;
        });
        ctx.scope("beta", |ctx| {
            k_b = ctx.key("toggle");
            *ctx.state::<bool>(k_b) = false;
        });
        box_()
    });
    assert_ne!(k_a, k_b);
    assert_eq!(session.widget_state().peek::<bool>(k_a), Some(&true));
    assert_eq!(session.widget_state().peek::<bool>(k_b), Some(&false));
}

#[test]
fn anchored_popover_flips_when_clipped_and_dismisses_on_outside_click_or_escape() {
    let mut session = HeadlessSession::<()>::new((300.0, 200.0), 1.0);
    let trigger_key = NodeKey::named("trigger");
    let open_key = NodeKey::named("popover-open");
    session.widget_state_mut().set(open_key, true);

    let view = |ctx: &mut triton_engine::ViewContext<'_>| {
        let open = *ctx.state::<bool>(open_key);
        let mut trigger = box_()
            .id(trigger_key)
            .absolute()
            .inset_xy(20.0, 160.0)
            .size(100.0, 32.0)
            .bg(Rgba::WHITE);
        if open {
            trigger = trigger.portal(
                OverlaySpec::popover(
                    OverlayPlacement::BottomStart,
                    box_().id("menu").size(120.0, 80.0).bg(Rgba::BLACK),
                )
                .on_dismiss_local(move |cx| cx.state.set(open_key, false)),
            );
        }
        box_().size(300.0, 200.0).child(trigger)
    };

    let frame = session.render(view);
    assert_eq!(frame.overlays.len(), 1);
    let ov_rect = frame.overlays[0].rect;
    // Trigger is at y=160..192 in a 200px viewport -> BottomStart would clip, so it flips above!
    assert!(
        ov_rect.y + ov_rect.h <= 160.0,
        "popover should flip above trigger, got {ov_rect:?}"
    );

    // Escape dismisses the popover via its local handler.
    session.send_key(Key::Escape, None);
    let frame = session.render(view);
    assert!(frame.overlays.is_empty());

    // Re-open and test outside-click dismissal.
    session.widget_state_mut().set(open_key, true);
    session.render(view);
    session.dispatch(&InputEvent::PointerDown {
        x: 280.0,
        y: 10.0,
        button: 272,
    });
    let frame = session.render(view);
    assert!(frame.overlays.is_empty());
}

#[test]
fn tab_traversal_focus_trap_restore_focus_visible_and_shortcuts() {
    #[derive(Debug, PartialEq)]
    enum Msg {
        QuickOpen,
    }

    let mut session = HeadlessSession::<Msg>::new((400.0, 300.0), 1.0);
    let mut modal_open = false;

    let build = |modal: bool| {
        let mut root = col()
            .size(400.0, 300.0)
            .shortcut(Shortcut::ctrl(Key::Char('k')), || Msg::QuickOpen)
            .child(
                box_()
                    .id("a")
                    .size(80.0, 32.0)
                    .focusable()
                    .focus_ring(2.0, Rgba::WHITE),
            )
            .child(box_().id("b").size(80.0, 32.0).focusable());
        if modal {
            root = root.modal_overlay(true, || {
                col()
                    .id("dialog")
                    .size(200.0, 120.0)
                    .child(box_().id("m1").size(80.0, 32.0).focusable())
                    .child(box_().id("m2").size(80.0, 32.0).focusable())
            });
        }
        root
    };

    session.render(|_| build(modal_open));
    // Tab moves focus to "a", then "b", setting :focus-visible.
    session.send_key(Key::Tab, None);
    assert_eq!(session.interaction().focused, Some(NodeKey::named("a")));
    assert!(session.interaction().is_focus_visible(NodeKey::named("a")));

    session.send_key(Key::Tab, None);
    assert_eq!(session.interaction().focused, Some(NodeKey::named("b")));

    // PointerDown clears :focus-visible.
    session.dispatch(&InputEvent::PointerDown {
        x: 10.0,
        y: 10.0,
        button: 272,
    });
    assert!(!session.interaction().last_input_was_keyboard);
    assert_eq!(session.interaction().focused, Some(NodeKey::named("a")));

    // Open modal -> focus traps inside m1..m2.
    modal_open = true;
    session.render(|_| build(modal_open));
    assert_eq!(session.interaction().focused, Some(NodeKey::named("m1")));
    session.send_key(Key::Tab, None);
    assert_eq!(session.interaction().focused, Some(NodeKey::named("m2")));
    // Wraps inside trap instead of escaping to "a" or "b".
    session.send_key(Key::Tab, None);
    assert_eq!(session.interaction().focused, Some(NodeKey::named("m1")));

    // Close modal -> focus automatically restores to "a".
    modal_open = false;
    session.render(|_| build(modal_open));
    assert_eq!(session.interaction().focused, Some(NodeKey::named("a")));

    // Declarative shortcut Ctrl+K fires Msg::QuickOpen.
    let msgs = session.dispatch(&InputEvent::KeyDown {
        key: Key::Char('k'),
        utf8: None,
        modifiers: Modifiers {
            ctrl: true,
            ..Default::default()
        },
    });
    assert_eq!(msgs, vec![Msg::QuickOpen]);
    assert_eq!(Shortcut::ctrl(Key::Char('k')).display_label(), "Ctrl+K");
}

#[test]
fn scroll_edge_state_window_signals_and_cursor_shapes() {
    let mut session = HeadlessSession::<()>::new((500.0, 200.0), 1.0);
    session.set_window_focused(false);
    session.set_window_tiled(true);

    let mut seen_signals = (SizeClass::Expanded, true, false);
    let build = |seen: &mut (SizeClass, bool, bool), ctx: &mut triton_engine::ViewContext<'_>| {
        *seen = (ctx.size_class(), ctx.window_focused, ctx.window_tiled);
        col()
            .id("scroller")
            .size(500.0, 100.0)
            .scroll_y()
            .children((0..10).map(|i| {
                box_()
                    .id(("item", i))
                    .size(500.0, 40.0)
                    .cursor(CursorShape::Pointer)
            }))
    };

    session.render(|ctx| build(&mut seen_signals, ctx));
    assert_eq!(seen_signals, (SizeClass::Compact, false, true));
    assert!(
        session
            .interaction()
            .is_scrolled_top(NodeKey::named("scroller"))
    );
    assert!(
        !session
            .interaction()
            .is_scrolled_bottom(NodeKey::named("scroller"))
    );

    // Hover resolves CursorShape::Pointer.
    session.dispatch(&InputEvent::PointerMove { x: 20.0, y: 20.0 });
    assert_eq!(session.interaction().cursor(), CursorShape::Pointer);

    // Scroll to bottom updates edge state.
    session.scroll_key("scroller", 400.0).unwrap();
    session.render(|ctx| build(&mut seen_signals, ctx));
    assert!(
        !session
            .interaction()
            .is_scrolled_top(NodeKey::named("scroller"))
    );
    assert!(
        session
            .interaction()
            .is_scrolled_bottom(NodeKey::named("scroller"))
    );

    // SizeClass breakpoints.
    assert_eq!(SizeClass::from_width(599), SizeClass::Compact);
    assert_eq!(SizeClass::from_width(600), SizeClass::Medium);
    assert_eq!(SizeClass::from_width(960), SizeClass::Expanded);
}

#[test]
fn virtual_list_and_grid_only_build_visible_window_for_ten_thousand_items() {
    let mut session = HeadlessSession::<()>::new((400.0, 200.0), 1.0);
    let mut built_count = 0usize;

    let render_vlist = |built: &mut usize, ctx: &mut triton_engine::ViewContext<'_>| {
        *built = 0;
        virtual_list(
            ctx,
            VirtualList::new("vlist", 10_000, 40.0)
                .overscan(2)
                .viewport_height(200.0),
            |i| {
                *built += 1;
                box_().id(("row", i)).w_full().h(40.0).child(text(
                    format!("Row {i}"),
                    FontSpec::ui(13.0),
                    Rgba::WHITE,
                ))
            },
        )
        .size(400.0, 200.0)
    };

    session.render(|ctx| render_vlist(&mut built_count, ctx));
    // 200/40 = 5 visible + 1 + 2 overscan = 8 items, nowhere near 10,000!
    assert!(
        built_count <= 12,
        "virtual_list should only build visible window, built {built_count}"
    );
    let metrics = session
        .interaction()
        .scroll_metrics(NodeKey::named("vlist"));
    assert!((metrics.content_h - 400_000.0).abs() < 2.0);

    // Scroll deep into the list (row 5000 = y 200_000) and verify visible range shifts.
    session
        .interaction_mut()
        .set_scroll_offset(NodeKey::named("vlist"), 200_000.0);
    let frame = session.render(|ctx| render_vlist(&mut built_count, ctx));
    assert!(frame.node_by_key(NodeKey::from_pair("row", 5000)).is_some());
    assert!(frame.node_by_key(NodeKey::from_pair("row", 0)).is_none());

    // Variable-height virtual list & virtual grid smoke test.
    let heights = vec![30.0, 60.0, 40.0, 50.0, 80.0];
    let mut var_built = 0usize;
    session.render(|ctx| {
        virtual_list_variable(ctx, "vvar", &heights, 4.0, 1, Some(100.0), |i| {
            var_built += 1;
            box_().id(("vrow", i)).w_full().h(heights[i])
        })
        .size(400.0, 100.0)
    });
    assert!(var_built > 0 && var_built <= heights.len());

    let mut grid_built = 0usize;
    session.render(|ctx| {
        virtual_grid(
            ctx,
            VirtualGrid::new("vgrid", 5_000, 4, 80.0)
                .gap(8.0, 8.0)
                .overscan_rows(1)
                .viewport_height(200.0),
            |i| {
                grid_built += 1;
                box_().id(("cell", i)).h(80.0)
            },
        )
        .size(400.0, 200.0)
    });
    assert!(
        grid_built <= 24,
        "virtual_grid should only build visible rows, built {grid_built}"
    );
}

#[test]
fn clipboard_paste_and_shaped_text_hit_testing() {
    let mut session = HeadlessSession::<()>::new((300.0, 100.0), 1.0);
    let key = NodeKey::named("editor");
    session.set_clipboard("world");

    let view = |ctx: &mut triton_engine::ViewContext<'_>| {
        let val = ctx.state_or(key, || String::from("hello ")).clone();
        box_()
            .id(key)
            .size(260.0, 40.0)
            .focusable()
            .on_key_local(move |ev, cx| match ev {
                InputEvent::KeyDown {
                    key: Key::Char('v'),
                    modifiers,
                    ..
                } if modifiers.ctrl => {
                    cx.request_paste();
                    true
                }
                InputEvent::Paste(s) => {
                    cx.state.update::<String, _>(key, |buf| buf.push_str(s));
                    cx.mark_dirty();
                    true
                }
                _ => false,
            })
            .child(text(val, FontSpec::ui(14.0), Rgba::WHITE))
    };

    session.render(view);
    session.interaction_mut().focused = Some(key);
    session.dispatch(&InputEvent::KeyDown {
        key: Key::Char('v'),
        utf8: None,
        modifiers: Modifiers {
            ctrl: true,
            ..Default::default()
        },
    });
    assert_eq!(
        session
            .widget_state()
            .peek::<String>(key)
            .map(String::as_str),
        Some("hello world")
    );

    // Shaped glyph hit-testing on TextEngine.
    let font = FontSpec::ui(14.0);
    let full_w = session.text_mut().measure_caret_x("hello world", 11, &font);
    let hit_start = session.text_mut().hit_test_x("hello world", 0.0, &font);
    let hit_end = session
        .text_mut()
        .hit_test_x("hello world", full_w + 10.0, &font);
    let hit_mid = session
        .text_mut()
        .hit_test_x("hello world", full_w * 0.5, &font);
    assert_eq!(hit_start, 0);
    assert_eq!(hit_end, 11);
    assert!(hit_mid > 0 && hit_mid < 11);
}
