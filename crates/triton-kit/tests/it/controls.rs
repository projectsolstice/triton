//! Behavioral `DrawList` integration tests for triton-kit controls: `switch`
//! and `slider`. Everything is exercised through public APIs:
//! `layout_and_paint`, `BuiltFrame::dispatch_event`, and deterministic
//! `Animator::begin_frame`.

use std::time::{Duration, Instant};

use triton_design::shape::SIZE;
use triton_engine::TextEngine;
use triton_engine::anim::Animator;
use triton_engine::draw::{DrawBatch, DrawList, QuadInstance};
use triton_engine::image::ImageStore;
use triton_engine::ui::{
    BuiltFrame, Element, InputEvent, InteractionState, NodeKey, layout_and_paint,
};
use triton_kit::Theme;
use triton_kit::metric;
use triton_kit::{SliderMode, SliderOptions, slider, switch};

const EPS: f32 = 1e-3;
const TRACK_W: f32 = SIZE.switch.0;
const TRACK_H: f32 = SIZE.switch.1;
const THUMB_ON: f32 = metric::switch::THUMB_ON;
const THUMB_OFF: f32 = metric::switch::THUMB_OFF;
/// Thumb left edge when on: the centre sits in the right end cap.
const ON_X: f32 = TRACK_W - TRACK_H * 0.5 - THUMB_ON * 0.5;
/// A point inside the switch's hit target.
const MID: f32 = SIZE.hit_min * 0.5;

#[derive(Debug, Clone, PartialEq)]
enum Msg {
    Toggled,
    Changed(f32),
}

fn quads(dl: &DrawList) -> Vec<QuadInstance> {
    let mut out = Vec::new();
    for b in &dl.batches {
        if let DrawBatch::Quads { instances, .. } = b {
            out.extend(instances.iter().copied());
        }
    }
    out
}

fn glyph_count(dl: &DrawList) -> usize {
    dl.batches
        .iter()
        .map(|b| match b {
            DrawBatch::Glyphs { instances, .. } => instances.len(),
            _ => 0,
        })
        .sum()
}

/// First quad whose buffer-px size is within `tol` of `(w * scale, h * scale)`.
fn quad_sized(dl: &DrawList, w: f32, h: f32, scale: f32, tol: f32) -> Option<QuadInstance> {
    quads(dl)
        .into_iter()
        .find(|q| (q.dst[2] - w * scale).abs() <= tol && (q.dst[3] - h * scale).abs() <= tol)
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

// ── switch ──────────────────────────────────────────────────────────────────

#[allow(
    clippy::too_many_arguments,
    reason = "a test helper that builds one widget from every setting"
)]
fn switch_frame(
    checked: bool,
    disabled: bool,
    scale: f32,
    interaction: &InteractionState,
    anim: &mut Animator,
    text: &mut TextEngine,
    dl: &mut DrawList,
) -> BuiltFrame<Msg> {
    paint(
        switch(
            triton_kit::Switch {
                key: ("sw").into(),
                checked,
                disabled,
            },
            &Theme::dark(),
            triton_engine::WidgetContext { interaction, anim },
            || Msg::Toggled,
        ),
        (80.0, 60.0),
        scale,
        interaction,
        text,
        dl,
    )
}

#[test]
fn switch_click_toggles_and_thumb_springs_to_the_right() {
    let mut text = TextEngine::new();
    let mut interaction = InteractionState::default();
    let mut anim = Animator::new();
    let mut dl = DrawList::default();
    let t0 = Instant::now();

    anim.begin_frame(t0, false);
    let frame = switch_frame(
        false,
        false,
        1.0,
        &interaction,
        &mut anim,
        &mut text,
        &mut dl,
    );
    let msgs = click(&frame, &mut interaction, MID, MID);
    assert_eq!(msgs, vec![Msg::Toggled]);

    // App flips state; the next frames animate the thumb right while the track lerps.
    anim.begin_frame(t0 + Duration::from_millis(16), false);
    switch_frame(
        true,
        false,
        1.0,
        &interaction,
        &mut anim,
        &mut text,
        &mut dl,
    );
    let theme = Theme::dark();
    let mid = quad_sized(&dl, TRACK_W, TRACK_H, 1.0, 0.01).unwrap();
    assert_ne!(
        mid.fill,
        theme.scheme.primary.to_array(),
        "track still lerping"
    );

    anim.begin_frame(t0 + Duration::from_millis(60), false);
    switch_frame(
        true,
        false,
        1.0,
        &interaction,
        &mut anim,
        &mut text,
        &mut dl,
    );
    let in_flight: Vec<QuadInstance> = quads(&dl)
        .into_iter()
        .filter(|q| {
            // Snapped to whole pixels, so not quite square on the way.
            q.dst[2] > THUMB_OFF && q.dst[2] < THUMB_ON && (q.dst[2] - q.dst[3]).abs() <= 1.0
        })
        .collect();
    assert!(!in_flight.is_empty(), "thumb diameter mid-morph");

    anim.begin_frame(t0 + Duration::from_secs(3), false);
    switch_frame(
        true,
        false,
        1.0,
        &interaction,
        &mut anim,
        &mut text,
        &mut dl,
    );
    let thumb = quad_sized(&dl, THUMB_ON, THUMB_ON, 1.0, 0.01).expect("on thumb");
    assert!((thumb.dst[0] - ON_X).abs() < EPS, "thumb settled right");
    assert!(glyph_count(&dl) > 0, "check icon fades in when on");
}

#[test]
fn switch_disabled_suppresses_click_and_hover() {
    let mut text = TextEngine::new();
    let mut interaction = InteractionState::default();
    let mut anim = Animator::new();
    let mut dl = DrawList::default();
    anim.begin_frame(Instant::now(), false);

    let frame = switch_frame(true, true, 1.0, &interaction, &mut anim, &mut text, &mut dl);
    let msgs = click(&frame, &mut interaction, MID, MID);
    assert_eq!(msgs, Vec::<Msg>::new(), "disabled switch emits nothing");

    // Never a state-layer halo while disabled, even when hovered.
    let _ = frame.dispatch_event(
        &InputEvent::PointerMove { x: MID, y: MID },
        &mut interaction,
    );
    assert!(!interaction.is_hovered(NodeKey::named("sw")));
}

#[test]
fn switch_reduce_motion_fades_in_120ms() {
    let mut text = TextEngine::new();
    let interaction = InteractionState::default();
    let mut anim = Animator::new();
    let mut dl = DrawList::default();
    let t0 = Instant::now();

    anim.begin_frame(t0, true);
    switch_frame(
        false,
        false,
        1.0,
        &interaction,
        &mut anim,
        &mut text,
        &mut dl,
    );
    anim.begin_frame(t0 + Duration::from_millis(16), true);
    switch_frame(
        true,
        false,
        1.0,
        &interaction,
        &mut anim,
        &mut text,
        &mut dl,
    );
    // 120ms fade from the retarget completes by +200ms.
    anim.begin_frame(t0 + Duration::from_millis(200), true);
    switch_frame(
        true,
        false,
        1.0,
        &interaction,
        &mut anim,
        &mut text,
        &mut dl,
    );
    let thumb = quad_sized(&dl, THUMB_ON, THUMB_ON, 1.0, 0.01).expect("on thumb");
    assert!(
        (thumb.dst[0] - ON_X).abs() < EPS,
        "reduce-motion thumb reaches rest, x={}",
        thumb.dst[0]
    );
}

#[test]
fn switch_hovers_thumb_state_layer() {
    let mut text = TextEngine::new();
    let mut interaction = InteractionState::default();
    let mut anim = Animator::new();
    let mut dl = DrawList::default();
    let t0 = Instant::now();

    anim.begin_frame(t0, false);
    let frame = switch_frame(
        false,
        false,
        1.0,
        &interaction,
        &mut anim,
        &mut text,
        &mut dl,
    );
    let _ = frame.dispatch_event(
        &InputEvent::PointerMove { x: MID, y: MID },
        &mut interaction,
    );
    assert!(interaction.is_hovered(NodeKey::named("sw")));

    // Retarget registers at +50ms; the effects spring has faded in by +260ms.
    anim.begin_frame(t0 + Duration::from_millis(50), false);
    switch_frame(
        false,
        false,
        1.0,
        &interaction,
        &mut anim,
        &mut text,
        &mut dl,
    );
    anim.begin_frame(t0 + Duration::from_millis(260), false);
    switch_frame(
        false,
        false,
        1.0,
        &interaction,
        &mut anim,
        &mut text,
        &mut dl,
    );
    let halo = quad_sized(&dl, SIZE.hit_min, SIZE.hit_min, 1.0, 0.01).expect("state halo");
    assert!(
        halo.fill[3] > 0.05,
        "hover halo has alpha: {}",
        halo.fill[3]
    );
}

// ── slider ───────────────────────────────────────────────────────────────────

const SLIDER_W: f32 = 200.0;
const HANDLE_W: f32 = SIZE.slider_handle.0;
const HANDLE_H: f32 = SIZE.slider_handle.1;

#[allow(
    clippy::too_many_arguments,
    reason = "a test helper that builds one widget from every setting"
)]
fn slider_frame(
    value: f32,
    options: SliderOptions,
    theme: &Theme,
    scale: f32,
    interaction: &InteractionState,
    anim: &mut Animator,
    text: &mut TextEngine,
    dl: &mut DrawList,
) -> BuiltFrame<Msg> {
    paint(
        slider(
            triton_kit::Slider::new("sld", value, SLIDER_W).options(options),
            theme,
            triton_engine::WidgetContext { interaction, anim },
            Msg::Changed,
        ),
        (SLIDER_W, 60.0),
        scale,
        interaction,
        text,
        dl,
    )
}

fn drag_from(
    frame: &BuiltFrame<Msg>,
    interaction: &mut InteractionState,
    from: (f32, f32),
    to: (f32, f32),
) -> Vec<Msg> {
    let mut msgs = Vec::new();
    msgs.extend(
        frame
            .dispatch_event(
                &InputEvent::PointerDown {
                    x: from.0,
                    y: from.1,
                    button: 272,
                },
                interaction,
            )
            .0,
    );
    msgs.extend(
        frame
            .dispatch_event(&InputEvent::PointerMove { x: to.0, y: to.1 }, interaction)
            .0,
    );
    msgs
}

#[test]
fn slider_continuous_click_to_seek_and_drag_capture() {
    let mut text = TextEngine::new();
    let mut interaction = InteractionState::default();
    let mut anim = Animator::new();
    let mut dl = DrawList::default();
    let theme = Theme::dark();
    let t0 = Instant::now();

    anim.begin_frame(t0, false);
    let frame = slider_frame(
        0.3,
        SliderOptions::default(),
        &theme,
        1.0,
        &interaction,
        &mut anim,
        &mut text,
        &mut dl,
    );

    // Click-to-seek: PointerDown emits a drag message at the exact fraction.
    let (down, _) = frame.dispatch_event(
        &InputEvent::PointerDown {
            x: 0.7 * SLIDER_W,
            y: 22.0,
            button: 272,
        },
        &mut interaction,
    );
    assert_eq!(down, vec![Msg::Changed(0.7)]);

    // Drag keeps tracking way outside the horizontal bounds, clamped.
    let (mv, _) = frame.dispatch_event(
        &InputEvent::PointerMove {
            x: SLIDER_W + 80.0,
            y: 200.0,
        },
        &mut interaction,
    );
    assert_eq!(mv, vec![Msg::Changed(1.0)]);
    assert!(interaction.is_dragging(NodeKey::named("sld")));

    // While dragging the handle tracks the value 1:1 (no spring lag).
    anim.begin_frame(t0 + Duration::from_millis(16), false);
    let _frame = slider_frame(
        0.7,
        SliderOptions::default(),
        &theme,
        1.0,
        &interaction,
        &mut anim,
        &mut text,
        &mut dl,
    );
    let handle = quad_sized(&dl, HANDLE_W, HANDLE_H, 1.0, 0.01).expect("handle");
    assert!(
        (handle.dst[0] - (0.7 * SLIDER_W - 2.0)).abs() < EPS,
        "handle center at 70%: {}",
        handle.dst[0]
    );
}

#[test]
fn slider_stepped_snaps_on_click_and_drag() {
    let mut text = TextEngine::new();
    let mut interaction = InteractionState::default();
    let mut anim = Animator::new();
    let mut dl = DrawList::default();
    let theme = Theme::dark();
    anim.begin_frame(Instant::now(), false);

    let opts = SliderOptions {
        mode: SliderMode::Stepped { steps: 4 },
        ..SliderOptions::default()
    };
    let frame = slider_frame(
        0.5,
        opts,
        &theme,
        1.0,
        &interaction,
        &mut anim,
        &mut text,
        &mut dl,
    );

    // Snap on click-to-seek and on drag.
    let msgs = drag_from(
        &frame,
        &mut interaction,
        (0.62 * SLIDER_W, 22.0),
        (0.66 * SLIDER_W, 40.0),
    );
    assert_eq!(msgs[0], Msg::Changed(0.5), "0.62 snaps to .5");
    assert_eq!(msgs[1], Msg::Changed(0.75), "0.66 snaps to .75");
}

#[test]
fn slider_handle_springs_on_programmatic_change_and_tracks_light_theme() {
    let mut text = TextEngine::new();
    let interaction = InteractionState::default();
    let mut anim = Animator::new();
    let mut dl = DrawList::default();
    let theme = Theme::light();
    let t0 = Instant::now();

    anim.begin_frame(t0, false);
    slider_frame(
        0.3,
        SliderOptions::default(),
        &theme,
        1.75,
        &interaction,
        &mut anim,
        &mut text,
        &mut dl,
    );
    let at_rest = quad_sized(&dl, HANDLE_W, HANDLE_H, 1.75, 0.02).expect("handle");
    assert!(
        (at_rest.dst[0] - (0.3 * SLIDER_W - 2.0) * 1.75).abs() < 0.05,
        "rests at 30% @1.75x"
    );

    // Programmatic change: retarget registers at +16ms, mid-flight at +120ms.
    anim.begin_frame(t0 + Duration::from_millis(16), false);
    slider_frame(
        0.8,
        SliderOptions::default(),
        &theme,
        1.75,
        &interaction,
        &mut anim,
        &mut text,
        &mut dl,
    );
    anim.begin_frame(t0 + Duration::from_millis(120), false);
    slider_frame(
        0.8,
        SliderOptions::default(),
        &theme,
        1.75,
        &interaction,
        &mut anim,
        &mut text,
        &mut dl,
    );
    let mid = quad_sized(&dl, HANDLE_W, HANDLE_H, 1.75, 0.02).expect("handle");
    let lo = (0.3 * SLIDER_W - 2.0) * 1.75;
    let hi = (0.8 * SLIDER_W - 2.0) * 1.75;
    assert!(
        mid.dst[0] > lo && mid.dst[0] < hi,
        "handle mid-flight: {} in {}..{}",
        mid.dst[0],
        lo,
        hi
    );
}

#[test]
fn switch_row_and_check_row_have_single_focus_stop_and_toggle_focused_row() {
    use triton_engine::HeadlessSession;
    use triton_engine::ui::{Key, Modifiers, col};
    use triton_kit::{CheckRow, SwitchRow, check_row, switch_row};

    let theme = Theme::dark();
    let mut session: HeadlessSession<usize> = HeadlessSession::new((400.0, 300.0), 1.0);
    let render_rows = |s: &mut HeadlessSession<usize>| {
        s.render(|ctx| {
            let sw1 = switch_row(
                &theme,
                ctx,
                SwitchRow::new(NodeKey::named("sw-row-1"), "First switch", false, || 1),
            );
            let sw2 = switch_row(
                &theme,
                ctx,
                SwitchRow::new(NodeKey::named("sw-row-2"), "Second switch", false, || 2),
            );
            let ck1 = check_row(
                CheckRow::new(NodeKey::named("ck-row-1"), "First check", false, || 3),
                &theme,
                ctx.widgets(),
            );
            let ck2 = check_row(
                CheckRow::new(NodeKey::named("ck-row-2"), "Second check", false, || 4),
                &theme,
                ctx.widgets(),
            );
            col().w_full().child(sw1).child(sw2).child(ck1).child(ck2)
        });
    };

    render_rows(&mut session);
    let tab = InputEvent::KeyDown {
        key: Key::Tab,
        utf8: None,
        modifiers: Modifiers::default(),
    };
    let space = InputEvent::KeyDown {
        key: Key::Space,
        utf8: None,
        modifiers: Modifiers::default(),
    };
    let enter = InputEvent::KeyDown {
        key: Key::Enter,
        utf8: None,
        modifiers: Modifiers::default(),
    };

    // 4 rows => exactly 4 Tab stops, and Space/Enter activates only the focused row.
    let expected = [
        (NodeKey::named("sw-row-1"), 1, &space),
        (NodeKey::named("sw-row-2"), 2, &enter),
        (NodeKey::named("ck-row-1"), 3, &space),
        (NodeKey::named("ck-row-2"), 4, &enter),
    ];
    for (expected_key, expected_msg, activate) in expected {
        let _ = session.dispatch(&tab);
        assert_eq!(
            session.interaction().focused,
            Some(expected_key),
            "each SwitchRow/CheckRow must have a single Tab focus stop"
        );
        let msgs = session.dispatch(activate);
        assert_eq!(
            msgs,
            vec![expected_msg],
            "keyboard activation must toggle only the focused row"
        );
    }
}
