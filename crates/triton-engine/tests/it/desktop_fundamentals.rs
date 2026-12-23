//! Integration tests for Phase 1 desktop-first engine fundamentals:
//! - #101: Keyed widget-local state store, unmount GC, scoped keys & local actions
//! - #102: Anchored overlay portal (popovers, tooltips, modals, flip/clamp, dismiss)
//! - #103: Keyboard focus traversal (Tab / Shift+Tab), focus trap + restore, :focus-visible & shortcuts
//! - #104: Scroll-edge state & responsive window signals (`SizeClass`, `window_focused`, `window_tiled`)
//! - #114: Clipboard paste routing & shaped glyph hit-testing
//! - #115: Per-element cursor shapes
//! - #116: Virtualized list & grid scrolling

use triton_engine::{
    CursorShape, FontSpec, HeadlessSession, InputEvent, Key, Modifiers, NodeKey, OverlayLayer,
    OverlayPlacement, OverlaySpec, Rgba, Shortcut, SizeClass, VirtualGrid, VirtualList,
    VirtualScrollState, box_, col, text, virtual_grid, virtual_list, virtual_list_variable,
    virtual_scroll_to_index,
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
    let mut unmounted = NodeKey(0);
    session.render(|ctx| {
        ctx.scope("alpha", |ctx| {
            k_a = ctx.key("toggle");
            *ctx.state::<bool>(k_a) = true;
        });
        ctx.scope("beta", |ctx| {
            k_b = ctx.key("toggle");
            *ctx.state::<bool>(k_b) = false;
        });
        // Accessed during view() but never mounted on any element -> GC'd!
        unmounted = NodeKey::named("never-mounted");
        *ctx.state::<u32>(unmounted) = 99;
        col().child(box_().id(k_a)).child(box_().id(k_b))
    });
    assert_ne!(k_a, k_b);
    assert_eq!(session.widget_state().peek::<bool>(k_a), Some(&true));
    assert_eq!(session.widget_state().peek::<bool>(k_b), Some(&false));
    assert_eq!(session.widget_state().peek::<u32>(unmounted), None);

    // Mounted-but-unread: next frame skips reading k_a, but k_a stays mounted -> retained!
    session.render(|_ctx| col().child(box_().id(k_a)).child(box_().id(k_b)));
    assert_eq!(session.widget_state().peek::<bool>(k_a), Some(&true));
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

    // Shaped hit_map & selection_rects on multibyte Unicode + wrapped text.
    let unicode = "héllo 世界\nsecond line";
    let hit_map = session.text_mut().hit_map(unicode, &font, Some(80.0));
    let u_pos = hit_map.hit_test(20.0, 2.0);
    assert!(unicode.is_char_boundary(u_pos));
    let rects = session
        .text_mut()
        .selection_rects(unicode, 0..unicode.len(), &font, Some(80.0));
    assert!(
        rects.len() >= 2,
        "multiline/wrapped selection should produce multiple line rects"
    );
}

#[test]
fn unfocused_local_editors_do_not_steal_typing_and_empty_trap_isolates_background() {
    let mut session = HeadlessSession::<&'static str>::new((400.0, 300.0), 1.0);
    let ed_a = NodeKey::named("ed-a");
    let ed_b = NodeKey::named("ed-b");

    let view =
        |modal_open: bool, ctx: &mut triton_engine::ViewContext<'_>| {
            let _ = ctx.state_or(ed_a, String::new);
            let _ = ctx.state_or(ed_b, String::new);
            let mut root =
                col()
                    .size(400.0, 300.0)
                    .shortcut(Shortcut::ctrl(Key::Char('k')), || "bg-shortcut")
                    .child(box_().id(ed_a).size(200.0, 40.0).focusable().on_key_local(
                        move |ev, cx| {
                            if let InputEvent::KeyDown { utf8: Some(s), .. } = ev {
                                cx.state.update::<String, _>(ed_a, |v| v.push_str(s));
                                return true;
                            }
                            false
                        },
                    ))
                    .child(box_().id(ed_b).size(200.0, 40.0).focusable().on_key_local(
                        move |ev, cx| {
                            if let InputEvent::KeyDown { utf8: Some(s), .. } = ev {
                                cx.state.update::<String, _>(ed_b, |v| v.push_str(s));
                                return true;
                            }
                            false
                        },
                    ));
            if modal_open {
                // Empty focus trap (no focusable children inside modal).
                root = root.portal(OverlaySpec::modal(
                    box_().id("empty-modal").size(160.0, 80.0),
                ));
            }
            root
        };

    // Nothing focused -> typing must NOT modify either editor!
    session.render(|ctx| view(false, ctx));
    session.dispatch(&InputEvent::KeyDown {
        key: Key::Char('x'),
        utf8: Some("x".into()),
        modifiers: Modifiers::default(),
    });
    assert_eq!(
        session
            .widget_state()
            .peek::<String>(ed_a)
            .map(String::as_str),
        Some("")
    );
    assert_eq!(
        session
            .widget_state()
            .peek::<String>(ed_b)
            .map(String::as_str),
        Some("")
    );

    // Focus ed_a -> typing only modifies ed_a, never ed_b.
    session.interaction_mut().focused = Some(ed_a);
    session.dispatch(&InputEvent::KeyDown {
        key: Key::Char('a'),
        utf8: Some("a".into()),
        modifiers: Modifiers::default(),
    });
    assert_eq!(
        session
            .widget_state()
            .peek::<String>(ed_a)
            .map(String::as_str),
        Some("a")
    );
    assert_eq!(
        session
            .widget_state()
            .peek::<String>(ed_b)
            .map(String::as_str),
        Some("")
    );

    // Open empty modal trap -> external focus must be cleared and background shortcut blocked!
    session.render(|ctx| view(true, ctx));
    assert_eq!(session.interaction().focused, None);
    let msgs = session.dispatch(&InputEvent::KeyDown {
        key: Key::Char('k'),
        utf8: None,
        modifiers: Modifiers {
            ctrl: true,
            ..Default::default()
        },
    });
    assert!(
        msgs.is_empty(),
        "background shortcut must not fire under modal trap"
    );

    // Closing empty modal restores focus to ed_a.
    session.render(|ctx| view(false, ctx));
    assert_eq!(session.interaction().focused, Some(ed_a));
}

#[test]
fn nested_overlays_preserve_global_layer_order_and_clamp_oversized_content() {
    let mut session = HeadlessSession::<()>::new((300.0, 200.0), 1.0);
    let frame = session.render(|_ctx| {
        let nested_popover = box_().id("nested-pop").size(60.0, 40.0);
        let outer_popover = box_()
            .id("outer-pop")
            .size(80.0, 50.0)
            .portal(OverlaySpec::popover(
                OverlayPlacement::RightStart,
                nested_popover,
            ));
        let oversized_modal = box_().id("huge-modal").size(900.0, 700.0);
        box_()
            .id("root")
            .size(300.0, 200.0)
            .portal(OverlaySpec::popover(
                OverlayPlacement::BottomStart,
                outer_popover,
            ))
            .portal(OverlaySpec::modal(oversized_modal))
    });

    // Global layer order: both Popovers (layer 0) must precede Modal (layer 1).
    let layers: Vec<OverlayLayer> = frame.overlays.iter().map(|o| o.layer).collect();
    assert_eq!(
        layers,
        vec![
            OverlayLayer::Popover,
            OverlayLayer::Popover,
            OverlayLayer::Modal
        ]
    );
    // Oversized modal must be clamped inside the 300x200 viewport (margin 24 => max 252x152).
    let modal = frame.overlays.last().unwrap();
    assert!(modal.rect.w <= 252.1 && modal.rect.h <= 152.1);
}

#[test]
fn virtual_list_gap_invariant_shrinking_and_reveal() {
    // Exact gap accounting at start, middle, and end.
    let spec = VirtualList::new("vl", 100, 30.0)
        .gap(10.0)
        .overscan(1)
        .viewport_height(120.0);
    let expected_total = spec.total_height();
    for scroll_y in [0.0, 500.0, 2000.0, expected_total, expected_total + 5000.0] {
        let (range, top, bottom) = spec.visible_window(scroll_y, 120.0);
        assert!(
            !range.is_empty(),
            "visible range must not be empty at scroll_y={scroll_y}"
        );
        let k = range.len();
        let win_h = k as f32 * 30.0 + (k - 1) as f32 * 10.0;
        assert!(
            ((top + win_h + bottom) - expected_total).abs() < 0.01,
            "total height invariant violated at scroll_y={scroll_y}: {} != {}",
            top + win_h + bottom,
            expected_total
        );
    }

    // Shrinking item_count below stale scroll offset must clamp and render items (never blank).
    let mut session = HeadlessSession::<()>::new((300.0, 120.0), 1.0);
    let key = NodeKey::named("shrink-list");
    session.interaction_mut().set_scroll_offset(key, 10_000.0);
    let mut built = 0usize;
    session.render(|ctx| {
        virtual_list(
            ctx,
            VirtualList::new(key, 5, 30.0)
                .gap(6.0)
                .viewport_height(120.0),
            |i| {
                built += 1;
                box_().id(("srow", i)).w_full().h(30.0)
            },
        )
        .size(300.0, 120.0)
    });
    assert!(
        built > 0,
        "shrunk list must still render items instead of blank"
    );

    // Offscreen reveal via virtual_scroll_to_index & keyboard navigation.
    let nav_key = NodeKey::named("nav-list");
    virtual_scroll_to_index(session.widget_state_mut(), nav_key, 500);
    let frame = session.render(|ctx| {
        virtual_list(
            ctx,
            VirtualList::new(nav_key, 1_000, 40.0).viewport_height(120.0),
            |i| box_().id(("nrow", i)).w_full().h(40.0),
        )
        .size(300.0, 120.0)
    });
    assert!(frame.node_by_key(NodeKey::from_pair("nrow", 500)).is_some());

    // Keyboard End jumps to last item (999).
    session.interaction_mut().focused = Some(nav_key);
    session.dispatch(&InputEvent::KeyDown {
        key: Key::End,
        utf8: None,
        modifiers: Modifiers::default(),
    });
    assert_eq!(
        session
            .widget_state()
            .peek::<VirtualScrollState>(nav_key)
            .and_then(|s| s.active_index),
        Some(999)
    );

    // Variable-height list with 1,000 items only builds visible window via O(log N) binary search.
    let big_heights: Vec<f32> = (0..1_000).map(|i| 30.0 + (i % 5) as f32 * 10.0).collect();
    let mut var_built = 0usize;
    session.render(|ctx| {
        virtual_list_variable(ctx, "big-vvar", &big_heights, 4.0, 2, Some(120.0), |i| {
            var_built += 1;
            box_().id(("bvrow", i)).w_full().h(big_heights[i])
        })
        .size(300.0, 120.0)
    });
    assert!(
        var_built <= 12,
        "1000-item variable list should only build visible window, built {var_built}"
    );

    // Offscreen reveal via virtual_scroll_to_index works on variable-height lists
    // and persists the scroll offset into subsequent frames.
    let vvar_key = NodeKey::named("big-vvar");
    virtual_scroll_to_index(session.widget_state_mut(), vvar_key, 600);
    let frame = session.render(|ctx| {
        virtual_list_variable(ctx, vvar_key, &big_heights, 4.0, 2, Some(120.0), |i| {
            box_().id(("bvrow", i)).w_full().h(big_heights[i])
        })
        .size(300.0, 120.0)
    });
    assert!(
        frame
            .node_by_key(NodeKey::from_pair("bvrow", 600))
            .is_some(),
        "virtual_scroll_to_index should materialize target item 600"
    );
    let frame_next = session.render(|ctx| {
        virtual_list_variable(ctx, vvar_key, &big_heights, 4.0, 2, Some(120.0), |i| {
            box_().id(("bvrow", i)).w_full().h(big_heights[i])
        })
        .size(300.0, 120.0)
    });
    assert!(
        frame_next
            .node_by_key(NodeKey::from_pair("bvrow", 600))
            .is_some(),
        "revealed scroll offset should persist into the next frame"
    );
}
