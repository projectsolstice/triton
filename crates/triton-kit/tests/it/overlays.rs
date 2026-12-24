//! Headless behavioral integration tests for triton-kit overlay components:
//! `menu`, `toast_card`.

use std::time::Instant;
use triton_engine::ui::ClickHandler;

use triton_engine::TextEngine;
use triton_engine::anim::Animator;
use triton_engine::draw::DrawList;
use triton_engine::image::ImageStore;
use triton_engine::style::Rgba;
use triton_engine::ui::{
    BuiltFrame, Element, InputEvent, InteractionState, Key, Modifiers, NodeKey, WidgetStateStore,
    box_, layout_and_paint,
};
use triton_kit::Theme;
use triton_kit::metric;
use triton_kit::{
    Button, Menu, MenuEntry, MenuItem, ToastCard, menu, toast_card, with_context_menu,
};

const EPS: f32 = 1e-3;

#[derive(Debug, Clone, PartialEq)]
enum Msg {
    Activate(&'static str),
    Dismiss,
    Action(&'static str),
    Under,
}

fn paint<M>(
    root: Element<M>,
    size: (f32, f32),
    scale: f32,
    interaction: &InteractionState,
    text: &mut TextEngine,
    dl: &mut DrawList,
) -> BuiltFrame<M> {
    layout_and_paint(
        root,
        (Some(size.0), Some(size.1)),
        scale,
        interaction,
        text,
        &ImageStore::new(),
        dl,
    )
}

fn click(frame: &BuiltFrame<Msg>, interaction: &mut InteractionState, x: f32, y: f32) -> Vec<Msg> {
    frame.dispatch_event(&InputEvent::PointerDown { x, y, button: 272 }, interaction);
    frame
        .dispatch_event(&InputEvent::PointerUp { x, y, button: 272 }, interaction)
        .0
}

fn hit_rect<M>(frame: &BuiltFrame<M>, key: NodeKey) -> triton_engine::style::Rect {
    frame
        .hits
        .iter()
        .find(|h| h.key == Some(key))
        .unwrap_or_else(|| panic!("hit for {key:?}"))
        .rect
}

fn item(key: &str, label: &str) -> MenuItem<Msg> {
    MenuItem {
        key: NodeKey::named(key),
        label: label.to_owned(),
        ..MenuItem::default()
    }
}

// ── menu ─────────────────────────────────────────────────────────────────────

#[test]
fn menu_item_click_activates_and_disabled_suppresses() {
    let mut text = TextEngine::new();
    let mut dl = DrawList::default();
    let mut interaction = InteractionState::default();
    let theme = Theme::dark();

    let spec = Menu {
        key: NodeKey::named("ctx"),
        width: 260.0,
        entries: vec![
            MenuEntry::Item(MenuItem {
                on_click: Some(ClickHandler::new(|| Msg::Activate("open"))),
                ..item("open", "Open")
            }),
            MenuEntry::Item(MenuItem {
                disabled: true,
                on_click: Some(ClickHandler::new(|| Msg::Activate("locked"))),
                ..item("locked", "Locked")
            }),
        ],
    };
    let frame = paint(
        menu(&theme, spec),
        (400.0, 300.0),
        1.0,
        &interaction,
        &mut text,
        &mut dl,
    );

    let r = hit_rect(&frame, NodeKey::named("open"));
    assert_eq!(
        click(&frame, &mut interaction, r.x + r.w * 0.5, r.y + r.h * 0.5),
        vec![Msg::Activate("open")]
    );

    // The disabled row is inert (shows NotAllowed cursor and emits no click).
    assert!(
        frame
            .hits
            .iter()
            .filter(|h| h.key == Some(NodeKey::named("locked")))
            .all(|h| h.on_click.is_none()
                && h.cursor == Some(triton_engine::CursorShape::NotAllowed)),
        "disabled row has no click handler and shows NotAllowed cursor"
    );
    assert!(
        click(&frame, &mut interaction, 130.0, 76.0).is_empty(),
        "disabled item emits no click"
    );
}

#[test]
fn menu_input_opaque_blocks_clicks_on_padded_area() {
    let mut text = TextEngine::new();
    let mut dl = DrawList::default();
    let mut interaction = InteractionState::default();
    let theme = Theme::dark();

    let root = box_()
        .w(400.0)
        .h(300.0)
        .child(
            box_()
                .absolute()
                .inset_all(0.0)
                .id(NodeKey::named("under"))
                .bg(Rgba::from_rgba(0.2, 0.4, 0.8, 1.0))
                .on_click(|| Msg::Under),
        )
        .child(
            menu(
                &theme,
                Menu {
                    key: NodeKey::named("ctx"),
                    width: 200.0,
                    entries: vec![MenuEntry::Item(item("open", "Open"))],
                },
            )
            .absolute()
            .inset_xy(20.0, 20.0),
        );
    let frame = paint(root, (400.0, 300.0), 1.0, &interaction, &mut text, &mut dl);

    // A click landing on the menu's padding (inside the panel, outside every
    // row) must not fall through to the button painted underneath.
    assert!(
        click(&frame, &mut interaction, 30.0, 22.0).is_empty(),
        "menu padding swallows the click"
    );
    // Outside the panel the underlying button still receives clicks.
    assert_eq!(
        click(&frame, &mut interaction, 10.0, 10.0),
        vec![Msg::Under]
    );
}

// ── toast_card ───────────────────────────────────────────────────────────────

fn standard_toast(key: &str) -> ToastCard<Msg> {
    ToastCard {
        key: NodeKey::named(key),
        width: 360.0,
        title: Some("Mia".to_owned()),
        timestamp: Some("now".to_owned()),
        body: Some("Thinking ramen at 1, you in?".to_owned()),
        ..ToastCard::default()
    }
}

#[test]
fn toast_action_dismiss_and_activate_route_distinct_messages() {
    let mut text = TextEngine::new();
    let mut anim = Animator::new();
    let theme = Theme::dark();
    anim.begin_frame(Instant::now(), false);
    let mut dl = DrawList::default();
    let mut interaction = InteractionState::default();
    let spec = ToastCard {
        actions: vec![Button {
            key: NodeKey::named("reply"),
            label: "Reply".to_owned(),
            on_click: Some(ClickHandler::new(|| Msg::Action("reply"))),
            ..Default::default()
        }],
        on_dismiss: Some(ClickHandler::new(|| Msg::Dismiss)),
        on_activate: Some(ClickHandler::new(|| Msg::Activate("toast"))),
        ..standard_toast("toast")
    };
    let frame = paint::<Msg>(
        toast_card(&theme, &InteractionState::default(), &mut anim, spec),
        (420.0, 200.0),
        1.0,
        &interaction,
        &mut text,
        &mut dl,
    );

    // Action button: only its own message.
    let a = hit_rect(&frame, NodeKey::named("reply"));
    assert_eq!(
        click(&frame, &mut interaction, a.x + a.w * 0.5, a.y + a.h * 0.5),
        vec![Msg::Action("reply")]
    );

    // Dismiss (the only interactive hit that small): `on_dismiss` fires and
    // the card's `on_activate` must NOT.
    let d = frame
        .hits
        .iter()
        .find(|h| (h.rect.h - metric::toast::DISMISS).abs() < EPS && h.on_click.is_some())
        .expect("dismiss button hit")
        .rect;
    assert_eq!(
        click(&frame, &mut interaction, d.x + d.w * 0.5, d.y + d.h * 0.5),
        vec![Msg::Dismiss],
        "dismiss emits on_dismiss only"
    );

    // Card body (its own hit rect, padding corner avoids all children):
    // `on_activate` fires.
    let c = hit_rect(&frame, NodeKey::named("toast"));
    assert_eq!(
        click(&frame, &mut interaction, c.x + 4.0, c.y + c.h * 0.5),
        vec![Msg::Activate("toast")]
    );
}

#[test]
fn a_toast_stays_hovered_over_dismiss_and_action_children() {
    let mut text = TextEngine::new();
    let mut anim = Animator::new();
    let theme = Theme::dark();
    anim.begin_frame(Instant::now(), false);
    let mut dl = DrawList::default();
    let mut interaction = InteractionState::default();
    let key = NodeKey::named("toast");
    let spec = ToastCard {
        actions: vec![Button {
            key: NodeKey::named("reply"),
            label: "Reply".to_owned(),
            on_click: Some(ClickHandler::new(|| Msg::Action("reply"))),
            ..Default::default()
        }],
        on_dismiss: Some(ClickHandler::new(|| Msg::Dismiss)),
        ..standard_toast("toast")
    };
    let frame = paint::<Msg>(
        toast_card(&theme, &InteractionState::default(), &mut anim, spec),
        (420.0, 200.0),
        1.0,
        &interaction,
        &mut text,
        &mut dl,
    );

    assert!(!interaction.is_hovered_within(key));

    // Over the card body → hovered within.
    let c = hit_rect(&frame, key);
    frame.dispatch_event(
        &InputEvent::PointerMove {
            x: c.x + 4.0,
            y: c.y + c.h * 0.5,
        },
        &mut interaction,
    );
    assert!(interaction.is_hovered_within(key), "over card body");

    // Over the dismiss button → still within the toast (timer stays paused).
    let d = frame
        .hits
        .iter()
        .find(|h| (h.rect.h - metric::toast::DISMISS).abs() < EPS && h.on_click.is_some())
        .expect("dismiss button hit")
        .rect;
    frame.dispatch_event(
        &InputEvent::PointerMove {
            x: d.x + d.w * 0.5,
            y: d.y + d.h * 0.5,
        },
        &mut interaction,
    );
    assert!(interaction.is_hovered_within(key), "over dismiss button");

    // Over an action button → still within.
    let a = hit_rect(&frame, NodeKey::named("reply"));
    frame.dispatch_event(
        &InputEvent::PointerMove {
            x: a.x + a.w * 0.5,
            y: a.y + a.h * 0.5,
        },
        &mut interaction,
    );
    assert!(interaction.is_hovered_within(key), "over action button");

    // Outside the card rect → cleared.
    frame.dispatch_event(
        &InputEvent::PointerMove {
            x: c.x + c.w + 20.0,
            y: c.y + c.h + 20.0,
        },
        &mut interaction,
    );
    assert!(!interaction.is_hovered_within(key), "outside the card");
}

#[test]
fn menu_arrow_keys_navigate_and_skip_disabled_and_separators() {
    let mut text = TextEngine::new();
    let mut dl = DrawList::default();
    let mut interaction = InteractionState::default();
    let mut state = WidgetStateStore::default();
    let theme = Theme::dark();

    let spec = Menu {
        key: NodeKey::named("nav-menu"),
        width: 220.0,
        entries: vec![
            MenuEntry::Item(MenuItem {
                shortcut: Some("Enter".into()),
                on_click: Some(ClickHandler::new(|| Msg::Activate("first"))),
                ..item("first", "First")
            }),
            MenuEntry::Item(MenuItem {
                disabled: true,
                on_click: Some(ClickHandler::new(|| Msg::Activate("disabled"))),
                ..item("disabled", "Disabled")
            }),
            MenuEntry::Separator,
            MenuEntry::Item(MenuItem {
                on_click: Some(ClickHandler::new(|| Msg::Activate("second"))),
                ..item("second", "Second")
            }),
            MenuEntry::Item(MenuItem {
                on_click: Some(ClickHandler::new(|| Msg::Activate("third"))),
                ..item("third", "Third")
            }),
        ],
    };
    let frame = paint(
        menu(&theme, spec),
        (400.0, 300.0),
        1.0,
        &interaction,
        &mut text,
        &mut dl,
    );

    interaction.focused = Some(NodeKey::named("first"));
    let press = |key: Key, interaction: &mut InteractionState, state: &mut WidgetStateStore| {
        frame.dispatch_event_with_state(
            &InputEvent::KeyDown {
                key,
                utf8: None,
                modifiers: Modifiers::default(),
            },
            interaction,
            state,
        )
    };

    // Down skips disabled + separator -> second.
    press(Key::Down, &mut interaction, &mut state);
    assert_eq!(interaction.focused, Some(NodeKey::named("second")));

    // End jumps to last enabled item -> third.
    press(Key::End, &mut interaction, &mut state);
    assert_eq!(interaction.focused, Some(NodeKey::named("third")));

    // Down wraps around -> first.
    press(Key::Down, &mut interaction, &mut state);
    assert_eq!(interaction.focused, Some(NodeKey::named("first")));

    // Up wraps backwards -> third.
    press(Key::Up, &mut interaction, &mut state);
    assert_eq!(interaction.focused, Some(NodeKey::named("third")));

    // Home jumps to first.
    press(Key::Home, &mut interaction, &mut state);
    assert_eq!(interaction.focused, Some(NodeKey::named("first")));

    // Enter activates focused item.
    let res = press(Key::Enter, &mut interaction, &mut state);
    assert_eq!(res.messages, vec![Msg::Activate("first")]);
}

#[test]
fn with_context_menu_opens_on_secondary_click_activates_and_auto_closes() {
    let mut text = TextEngine::new();
    let mut dl = DrawList::default();
    let mut interaction = InteractionState::default();
    let mut state = WidgetStateStore::default();
    let theme = Theme::dark();

    let build = |state: &WidgetStateStore| {
        let trigger = box_()
            .id(NodeKey::named("target"))
            .size(160.0, 44.0)
            .on_click(|| Msg::Under);
        with_context_menu(
            trigger,
            NodeKey::named("target-ctx"),
            200.0,
            vec![
                MenuEntry::Item(MenuItem {
                    shortcut: Some("Ctrl+P".into()),
                    on_click: Some(ClickHandler::new(|| Msg::Activate("pin"))),
                    ..item("pin", "Pin to Dock")
                }),
                MenuEntry::Separator,
                MenuEntry::Item(MenuItem {
                    danger: true,
                    on_click: Some(ClickHandler::new(|| Msg::Activate("del"))),
                    ..item("del", "Delete")
                }),
            ],
            state,
            &theme,
        )
    };

    let frame = paint(
        build(&state),
        (500.0, 400.0),
        1.0,
        &interaction,
        &mut text,
        &mut dl,
    );
    assert!(
        frame.overlays.is_empty(),
        "context menu is closed initially"
    );

    // Secondary (right) click opens the menu at the pointer position.
    let res = frame.dispatch_event_with_state(
        &InputEvent::PointerDown {
            x: 40.0,
            y: 20.0,
            button: 273,
        },
        &mut interaction,
        &mut state,
    );
    assert!(res.dirty);

    let frame = paint(
        build(&state),
        (500.0, 400.0),
        1.0,
        &interaction,
        &mut text,
        &mut dl,
    );
    state.end_frame_with_mounted(&frame.mounted_keys);
    assert_eq!(frame.overlays.len(), 1, "context menu overlay is open");

    // A subsequent redraw (e.g. pointer hover) must keep the menu open across GC.
    frame.dispatch_event_with_state(
        &InputEvent::PointerMove { x: 45.0, y: 25.0 },
        &mut interaction,
        &mut state,
    );
    let frame = paint(
        build(&state),
        (500.0, 400.0),
        1.0,
        &interaction,
        &mut text,
        &mut dl,
    );
    state.end_frame_with_mounted(&frame.mounted_keys);
    assert_eq!(
        frame.overlays.len(),
        1,
        "context menu must survive widget-state GC across redraws"
    );

    // Clicking an item emits its message and auto-closes the menu.
    let r = hit_rect(&frame, NodeKey::named("pin"));
    frame.dispatch_event_with_state(
        &InputEvent::PointerDown {
            x: r.x + r.w * 0.5,
            y: r.y + r.h * 0.5,
            button: 272,
        },
        &mut interaction,
        &mut state,
    );
    let res = frame.dispatch_event_with_state(
        &InputEvent::PointerUp {
            x: r.x + r.w * 0.5,
            y: r.y + r.h * 0.5,
            button: 272,
        },
        &mut interaction,
        &mut state,
    );
    assert_eq!(res.messages, vec![Msg::Activate("pin")]);

    let frame = paint(
        build(&state),
        (500.0, 400.0),
        1.0,
        &interaction,
        &mut text,
        &mut dl,
    );
    state.end_frame_with_mounted(&frame.mounted_keys);
    assert!(
        frame.overlays.is_empty(),
        "context menu auto-closed after activating an item"
    );
}

#[test]
fn secondary_click_switches_context_menu_and_never_swallows_parent_primary_click() {
    let mut text = TextEngine::new();
    let mut dl = DrawList::default();
    let mut interaction = InteractionState::default();
    let mut state = WidgetStateStore::default();
    let theme = Theme::dark();

    let build = |state: &WidgetStateStore| {
        let child_a = with_context_menu(
            box_().id(NodeKey::named("item-a")).size(120.0, 40.0),
            NodeKey::named("ctx-a"),
            metric::menu::WIDTH,
            vec![MenuEntry::Item(MenuItem {
                on_click: Some(ClickHandler::new(|| Msg::Activate("a"))),
                ..item("act-a", "Action A")
            })],
            state,
            &theme,
        );
        let child_b = with_context_menu(
            box_().id(NodeKey::named("item-b")).size(120.0, 40.0),
            NodeKey::named("ctx-b"),
            metric::menu::WIDTH,
            vec![MenuEntry::Item(MenuItem {
                on_click: Some(ClickHandler::new(|| Msg::Activate("b"))),
                ..item("act-b", "Action B")
            })],
            state,
            &theme,
        );
        triton_engine::ui::col()
            .id(NodeKey::named("parent"))
            .size(200.0, 260.0)
            .gap(160.0)
            .on_click(|| Msg::Under)
            .child(child_a)
            .child(child_b)
    };

    // 1. Primary-clicking a context-menu-only child must fall through to the clickable parent.
    let frame = paint(
        build(&state),
        (500.0, 400.0),
        1.0,
        &interaction,
        &mut text,
        &mut dl,
    );
    state.end_frame_with_mounted(&frame.mounted_keys);
    let ra = hit_rect(&frame, NodeKey::named("item-a"));
    assert_eq!(
        click(&frame, &mut interaction, ra.x + 10.0, ra.y + 10.0),
        vec![Msg::Under],
        "context-menu-only child must not swallow parent's primary click"
    );

    // 2. Right-clicking item A opens menu A; right-clicking item B switches to menu B in ONE click.
    frame.dispatch_event_with_state(
        &InputEvent::PointerDown {
            x: ra.x + 10.0,
            y: ra.y + 10.0,
            button: 273,
        },
        &mut interaction,
        &mut state,
    );
    let frame = paint(
        build(&state),
        (500.0, 400.0),
        1.0,
        &interaction,
        &mut text,
        &mut dl,
    );
    state.end_frame_with_mounted(&frame.mounted_keys);
    assert!(
        frame
            .hits
            .iter()
            .any(|h| h.key == Some(NodeKey::named("act-a"))),
        "menu A should be open"
    );

    let rb = hit_rect(&frame, NodeKey::named("item-b"));
    frame.dispatch_event_with_state(
        &InputEvent::PointerDown {
            x: rb.x + 10.0,
            y: rb.y + 10.0,
            button: 273,
        },
        &mut interaction,
        &mut state,
    );
    let frame = paint(
        build(&state),
        (500.0, 400.0),
        1.0,
        &interaction,
        &mut text,
        &mut dl,
    );
    state.end_frame_with_mounted(&frame.mounted_keys);
    assert!(
        frame
            .hits
            .iter()
            .all(|h| h.key != Some(NodeKey::named("act-a"))),
        "menu A should be closed"
    );
    assert!(
        frame
            .hits
            .iter()
            .any(|h| h.key == Some(NodeKey::named("act-b"))),
        "menu B should open in a single right-click"
    );
}

// Enumerate shortest traces first so a failure prints a minimal reproducer.
// Every prefix is checked, including the frame between press and release.
#[derive(Clone, Copy, Debug)]
enum Gesture {
    Tap,
    TapWithRedraw,
    Context,
    Escape,
    ReleaseOnly,
    LeaveDuringPress,
}

#[test]
fn overlay_gesture_model() {
    use Gesture::*;
    use triton_engine::{HeadlessSession, ViewContext, col};
    use triton_kit::{ComboRow, combo_row};

    let theme = Theme::dark();
    let combo = NodeKey::named("choice");
    let build = |ctx: &mut ViewContext<'_>| {
        col()
            .w_full()
            .child(combo_row(
                &theme,
                ctx,
                ComboRow::new(
                    combo,
                    "Choice",
                    vec!["First".into(), "Second".into()],
                    0,
                    |_| Msg::Under,
                ),
            ))
            .child(with_context_menu(
                box_()
                    .id("target")
                    .size(100.0, 44.0)
                    .on_click(|| Msg::Under),
                NodeKey::named("context"),
                160.0,
                vec![MenuEntry::Item(MenuItem {
                    on_click: Some(ClickHandler::new(|| Msg::Under)),
                    ..item("action", "Action")
                })],
                ctx.state,
                &theme,
            ))
    };
    let mut session = HeadlessSession::<Msg>::new((500.0, 400.0), 1.0);
    let escape = InputEvent::KeyDown {
        key: Key::Escape,
        utf8: None,
        modifiers: Modifiers::default(),
    };
    let actions = [
        Tap,
        TapWithRedraw,
        Context,
        Escape,
        ReleaseOnly,
        LeaveDuringPress,
    ];
    let depth = std::env::var("TRITON_GESTURE_DEPTH").map_or(3, |s| s.parse::<usize>().unwrap());
    triton_engine::headless::explore_gestures(&actions, depth, |trace| {
        *session.interaction_mut() = InteractionState::default();
        *session.widget_state_mut() = WidgetStateStore::new();
        session.render(build);
        let mut open = false;
        for &action in trace {
            let rect = session.hit_rect_key(combo).unwrap();
            let (x, y) = (rect.x + 8.0, rect.y + rect.h / 2.0);
            let messages = match action {
                Escape => {
                    open = false;
                    session.dispatch(&escape)
                }
                Context => {
                    open = true;
                    session
                        .click_key("target", triton_engine::PointerButton::Secondary)
                        .unwrap()
                }
                Tap | TapWithRedraw | LeaveDuringPress | ReleaseOnly => {
                    let mut messages = Vec::new();
                    if !matches!(action, ReleaseOnly) {
                        messages.extend(session.dispatch(&InputEvent::PointerDown {
                            x,
                            y,
                            button: 272,
                        }));
                        let was_open = open;
                        open = false;
                        if !matches!(action, Tap) {
                            session.render(build);
                            assert!(session.frame().overlays.is_empty(), "after down: {trace:?}");
                        }
                        if matches!(action, LeaveDuringPress) {
                            session.dispatch(&InputEvent::PointerLeave);
                        } else {
                            open = !was_open;
                        }
                    }
                    messages.extend(session.dispatch(&InputEvent::PointerUp { x, y, button: 272 }));
                    messages
                }
            };
            assert!(messages.is_empty(), "{trace:?}: {messages:?}");
            session.render(build);
            assert_eq!(
                session.frame().overlays.len(),
                usize::from(open),
                "{trace:?}"
            );
        }
    });
}
