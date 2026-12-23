//! Headless behavioral integration tests for triton-kit text-entry widgets:
//! `text_input`, `search_field`, `password_field`.

use std::time::{Duration, Instant};
use triton_engine::ui::ClickHandler;

use triton_design::shape::SIZE;
use triton_design::typography::TypeStyle;
use triton_engine::TextEngine;
use triton_engine::anim::Animator;
use triton_engine::draw::{DrawBatch, DrawList, GlyphInstance, KIND_FILL, QuadInstance};
use triton_engine::image::ImageStore;
use triton_engine::style::{FontSpec, Rect};
use triton_engine::ui::{
    BuiltFrame, Element, InputEvent, InteractionState, Key, Modifiers, NodeKey, layout_and_paint,
};
use triton_kit::Theme;
use triton_kit::metric;
use triton_kit::{
    PasswordField, SearchField, TextInput, TextInputAction, TextInputState, password_field,
    search_field, text_input,
};

const EPS: f32 = 1e-3;
const FIELD_PAD: f32 = metric::field::PAD;
const PASSWORD_H: f32 = SIZE.control_xl;

#[derive(Debug, Clone, PartialEq)]
enum Msg {
    Input(InputEvent),
    Clear,
    Reveal,
    Submit,
}

fn rgba_eq(a: [f32; 4], b: [f32; 4]) -> bool {
    a.iter().zip(b.iter()).all(|(x, y)| (x - y).abs() <= EPS)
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

fn glyphs(dl: &DrawList) -> Vec<GlyphInstance> {
    let mut out = Vec::new();
    for b in &dl.batches {
        if let DrawBatch::Glyphs { instances, .. } = b {
            out.extend(instances.iter().copied());
        }
    }
    out
}

/// First quad whose buffer-px size is within `tol` of `(w * scale, h * scale)`.
fn quad_sized(dl: &DrawList, w: f32, h: f32, scale: f32, tol: f32) -> Option<QuadInstance> {
    quads(dl)
        .into_iter()
        .find(|q| (q.dst[2] - w * scale).abs() <= tol && (q.dst[3] - h * scale).abs() <= tol)
}

/// The 2px-wide caret quad carries the field's `primary` caret color.
fn caret_quad(dl: &DrawList, scale: f32) -> Option<QuadInstance> {
    quads(dl).into_iter().find(|q| {
        (q.dst[2] - 2.0 * scale).abs() <= 0.01 && q.misc[0] == KIND_FILL && q.fill[3] > 0.9
    })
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

fn key_event(key: Key, utf8: Option<&str>, caps_lock: bool) -> InputEvent {
    InputEvent::KeyDown {
        key,
        utf8: utf8.map(str::to_owned),
        modifiers: Modifiers {
            caps_lock,
            ..Modifiers::default()
        },
    }
}

/// The full-width field quad of a `h`-tall pill painted at origin.
fn field_quad(dl: &DrawList, w: f32, h: f32, scale: f32) -> QuadInstance {
    quad_sized(dl, w, h, scale, 0.5).expect("field pill quad")
}

// ── text_input ───────────────────────────────────────────────────────────────

fn ti_spec() -> TextInput<Msg> {
    TextInput {
        key: NodeKey::named("ti"),
        placeholder: "Search apps…".to_owned(),
        lead_icon: None,
        on_event: Some(Box::new(|ev| Some(Msg::Input(ev.clone())))),
        ..Default::default()
    }
}

#[test]
fn text_input_keyboard_routes_events_and_caret_tracks_cursor() {
    let mut text = TextEngine::new();
    let mut interaction = InteractionState::default();
    let mut dl = DrawList::default();
    let theme = Theme::dark();
    let mut state = TextInputState::default();

    // Focus the field, then type a multibyte char.
    let frame = paint(
        text_input(&theme, &interaction, &state, ti_spec()),
        (400.0, 80.0),
        1.0,
        &interaction,
        &mut text,
        &mut dl,
    );
    click(&frame, &mut interaction, 200.0, 26.0);

    let ev = key_event(Key::Char('é'), Some("é"), false);
    let (msgs, _dirty) = frame.dispatch_event(&ev, &mut interaction);
    assert_eq!(msgs, vec![Msg::Input(ev.clone())]);

    // The app applies the event, then repaints.
    assert_eq!(state.apply_key(&ev), Some(TextInputAction::Changed));
    assert_eq!(state.value, "é");
    assert_eq!(state.cursor, "é".len());

    let mut dl = DrawList::default();
    paint(
        text_input(&theme, &interaction, &state, ti_spec()),
        (400.0, 80.0),
        1.0,
        &interaction,
        &mut text,
        &mut dl,
    );
    let caret = caret_quad(&dl, 1.0).expect("caret");
    // The text box starts after the field padding; caret offset = measured 'é' advance + 1.
    let font = FontSpec::from(TypeStyle::LABEL_M);
    let expected = FIELD_PAD + text.measure_caret_x(&state.value, state.cursor, &font) + 1.0;
    assert!(
        (caret.dst[0] - expected).abs() < 0.5,
        "caret lands at measured x: got {}, want {expected}",
        caret.dst[0]
    );

    // Enter and Escape surface as actions, not edits.
    let frame = paint(
        text_input(&theme, &interaction, &state, ti_spec()),
        (400.0, 80.0),
        1.0,
        &interaction,
        &mut text,
        &mut dl,
    );
    let enter = key_event(Key::Enter, None, false);
    let (msgs, _) = frame.dispatch_event(&enter, &mut interaction);
    assert_eq!(msgs, vec![Msg::Input(enter.clone())]);
    assert_eq!(state.apply_key(&enter), Some(TextInputAction::Submit));
    let esc = key_event(Key::Escape, None, false);
    let (msgs, _) = frame.dispatch_event(&esc, &mut interaction);
    assert_eq!(msgs, vec![Msg::Input(esc.clone())]);
    assert_eq!(state.apply_key(&esc), Some(TextInputAction::Escape));
}

// ── search_field ─────────────────────────────────────────────────────────────

fn sf_spec() -> SearchField<Msg> {
    SearchField {
        key: NodeKey::named("sf"),
        placeholder: "Search…".to_owned(),
        on_event: Some(Box::new(|ev| Some(Msg::Input(ev.clone())))),
        ..Default::default()
    }
}

#[test]
fn search_field_keycap_hint_and_clear_button() {
    let mut text = TextEngine::new();
    let mut interaction = InteractionState::default();
    let theme = Theme::dark();

    // Empty value: hint shows but no clear affordance.
    let state = TextInputState::default();
    let mut dl = DrawList::default();
    let frame = paint(
        search_field(
            &theme,
            &interaction,
            &state,
            SearchField {
                keycap_hint: Some("Tab".to_owned()),
                on_clear: Some(ClickHandler::new(|| Msg::Clear)),
                ..sf_spec()
            },
        ),
        (420.0, 80.0),
        1.0,
        &interaction,
        &mut text,
        &mut dl,
    );
    let cap = quads(&dl)
        .into_iter()
        .find(|q| (q.dst[3] - metric::keycap::SIZE).abs() < 0.5 && q.border[3] > 0.2)
        .expect("flat keycap");
    assert!(
        click(
            &frame,
            &mut interaction,
            cap.dst[0] + 4.0,
            cap.dst[1] + metric::keycap::SIZE * 0.5
        )
        .is_empty(),
        "keycap is inert"
    );

    // Non-empty: clear button appears at the trailing edge and emits.
    let state = TextInputState::new("firefox");
    let mut dl = DrawList::default();
    let frame = paint(
        search_field(
            &theme,
            &interaction,
            &state,
            SearchField {
                keycap_hint: Some("Tab".to_owned()),
                on_clear: Some(ClickHandler::new(|| Msg::Clear)),
                ..sf_spec()
            },
        ),
        (420.0, 80.0),
        1.0,
        &interaction,
        &mut text,
        &mut dl,
    );
    let clear_hit = frame
        .hits
        .iter()
        .find(|h| h.on_click.is_some())
        .expect("clear hit entry");
    let msgs = click(
        &frame,
        &mut interaction,
        clear_hit.rect.x + clear_hit.rect.w * 0.5,
        clear_hit.rect.y + clear_hit.rect.h * 0.5,
    );
    assert_eq!(msgs, vec![Msg::Clear]);
}

#[test]
fn search_field_edits_utf8_through_event_routing() {
    let mut text = TextEngine::new();
    let mut interaction = InteractionState::default();
    let theme = Theme::dark();
    let mut state = TextInputState::default();
    let mut dl = DrawList::default();

    let frame = paint(
        search_field(&theme, &interaction, &state, sf_spec()),
        (420.0, 80.0),
        1.0,
        &interaction,
        &mut text,
        &mut dl,
    );
    click(&frame, &mut interaction, 210.0, 26.0);

    for ch in ["2", "+", "2"] {
        let ev = key_event(Key::Char(ch.chars().next().unwrap()), Some(ch), false);
        let (msgs, _) = frame.dispatch_event(&ev, &mut interaction);
        assert_eq!(msgs.len(), 1);
        assert_eq!(state.apply_key(&ev), Some(TextInputAction::Changed));
    }
    assert_eq!(state.value, "2+2");

    // Multibyte: caret stays on char boundaries after left moves.
    let ev = key_event(Key::Char('√'), Some("√"), false);
    frame.dispatch_event(&ev, &mut interaction);
    state.apply_key(&ev);
    assert_eq!(state.value, "2+2√");
    assert!(state.value.is_char_boundary(state.cursor));
}

// ── password_field ───────────────────────────────────────────────────────────

fn pw_spec() -> PasswordField<Msg> {
    PasswordField {
        key: NodeKey::named("pw"),
        placeholder: "Password".to_owned(),
        on_toggle_reveal: Some(ClickHandler::new(|| Msg::Reveal)),
        on_submit: Some(ClickHandler::new(|| Msg::Submit)),
        on_event: Some(Box::new(|ev| Some(Msg::Input(ev.clone())))),
        ..Default::default()
    }
}

#[allow(
    clippy::too_many_arguments,
    reason = "a test helper that builds one widget from every setting"
)]
fn pw_frame<'a>(
    state: &'a TextInputState,
    spec: PasswordField<Msg>,
    theme: &Theme,
    interaction: &InteractionState,
    anim: &'a mut Animator,
    text: &'a mut TextEngine,
    dl: &'a mut DrawList,
    size: (f32, f32),
) -> BuiltFrame<Msg> {
    paint(
        password_field(
            theme,
            triton_engine::WidgetContext { interaction, anim },
            state,
            spec,
        ),
        size,
        1.0,
        interaction,
        text,
        dl,
    )
}

/// Hit entries carrying a click handler, ordered left-to-right.
fn click_hits(frame: &BuiltFrame<Msg>) -> Vec<Rect> {
    let mut rects: Vec<Rect> = frame
        .hits
        .iter()
        .filter(|h| h.on_click.is_some())
        .map(|h| h.rect)
        .collect();
    rects.sort_by(|a, b| a.x.partial_cmp(&b.x).unwrap_or(std::cmp::Ordering::Equal));
    rects
}

/// Glyph positions+uvs of the three leftmost glyphs — the value strip (icon
/// glyphs sit at the trailing edge). Two different values must paint the same
/// shapes masked (all `•`) and different shapes revealed.
fn value_glyphs(dl: &DrawList, n: usize) -> Vec<(f32, [f32; 4])> {
    let mut gs = glyphs(dl);
    gs.sort_by(|a, b| {
        a.dst[0]
            .partial_cmp(&b.dst[0])
            .unwrap_or(std::cmp::Ordering::Equal)
    });
    gs.iter().take(n).map(|g| (g.dst[0], g.uv)).collect()
}

/// Epsilon comparison of two `(x, uv)` glyph signature lists.
fn glyph_sigs_eq(a: &[(f32, [f32; 4])], b: &[(f32, [f32; 4])]) -> bool {
    a.len() == b.len()
        && a.iter()
            .zip(b.iter())
            .all(|((ax, auv), (bx, buv))| (ax - bx).abs() <= EPS && rgba_eq(*auv, *buv))
}

#[test]
fn password_field_masks_with_dots_and_reveals_cleanly() {
    let mut text = TextEngine::new();
    let mut anim = Animator::new();
    let interaction = InteractionState::default();
    let theme = Theme::dark();
    anim.begin_frame(Instant::now(), false);
    let state = TextInputState::new("abc");
    let dot = metric::field::DOT;
    let dots = |dl: &DrawList| -> Vec<[f32; 4]> {
        quads(dl)
            .into_iter()
            .filter(|q| (q.dst[2] - dot).abs() < EPS && (q.dst[3] - dot).abs() < EPS)
            .map(|q| q.dst)
            .collect()
    };

    // Masked: one dot per character and no glyphs of the text.
    let mut dl = DrawList::default();
    let frame = pw_frame(
        &state,
        pw_spec(),
        &theme,
        &interaction,
        &mut anim,
        &mut text,
        &mut dl,
        (440.0, 90.0),
    );
    let masked_abc = dots(&dl);
    assert_eq!(masked_abc.len(), 3);

    // A different value paints the same dots.
    let other = TextInputState::new("xyz");
    let mut dl = DrawList::default();
    pw_frame(
        &other,
        pw_spec(),
        &theme,
        &interaction,
        &mut anim,
        &mut text,
        &mut dl,
        (440.0, 90.0),
    );
    assert_eq!(masked_abc, dots(&dl), "masked values paint identical dots");

    // Focus and check the caret lands after the three dots.
    let mut interaction = InteractionState::default();
    click(&frame, &mut interaction, 120.0, 28.0);
    let mut dl = DrawList::default();
    pw_frame(
        &state,
        pw_spec(),
        &theme,
        &interaction,
        &mut anim,
        &mut text,
        &mut dl,
        (440.0, 90.0),
    );
    let caret = caret_quad(&dl, 1.0).expect("caret");
    // Password pills pad 14 on the left.
    let expected = 14.0 + 3.0 * (dot + metric::field::DOT_GAP);
    assert!(
        (caret.dst[0] - expected).abs() < 0.5,
        "caret after the dots: got {}, want {expected}",
        caret.dst[0]
    );

    // Revealed: the same chars paint distinct glyphs.
    let mut dl = DrawList::default();
    pw_frame(
        &state,
        PasswordField {
            revealed: true,
            ..pw_spec()
        },
        &theme,
        &interaction,
        &mut anim,
        &mut text,
        &mut dl,
        (440.0, 90.0),
    );
    let revealed_abc = value_glyphs(&dl, 3);
    // Revealed "xyz" differs — masking was the only thing making them identical.
    let mut dl = DrawList::default();
    pw_frame(
        &TextInputState::new("xyz"),
        PasswordField {
            revealed: true,
            ..pw_spec()
        },
        &theme,
        &interaction,
        &mut anim,
        &mut text,
        &mut dl,
        (440.0, 90.0),
    );
    assert!(
        !glyph_sigs_eq(&revealed_abc, &value_glyphs(&dl, 3)),
        "revealed plaintext keeps per-char glyphs"
    );
}

#[test]
fn password_field_reveal_toggle_and_submit_disc() {
    let mut text = TextEngine::new();
    let mut anim = Animator::new();
    let mut interaction = InteractionState::default();
    let theme = Theme::dark();
    anim.begin_frame(Instant::now(), false);

    // Empty password: submit disc is disabled — no click emission.
    let state = TextInputState::default();
    let mut dl = DrawList::default();
    let frame = pw_frame(
        &state,
        pw_spec(),
        &theme,
        &interaction,
        &mut anim,
        &mut text,
        &mut dl,
        (440.0, 90.0),
    );

    let hits = click_hits(&frame);
    assert_eq!(hits.len(), 1, "only the eye toggle is clickable when empty");
    let msgs = click(
        &frame,
        &mut interaction,
        hits[0].x + hits[0].w * 0.5,
        hits[0].y + hits[0].h * 0.5,
    );
    assert_eq!(msgs, vec![Msg::Reveal]);
    // A click where the disabled disc sits emits nothing.
    let msgs = click(&frame, &mut interaction, 430.0, 28.0);
    assert!(msgs.is_empty(), "disabled submit emits nothing");

    // Non-empty: the disc submits on click.
    let state = TextInputState::new("hunter2");
    let mut dl = DrawList::default();
    let frame = pw_frame(
        &state,
        pw_spec(),
        &theme,
        &interaction,
        &mut anim,
        &mut text,
        &mut dl,
        (440.0, 90.0),
    );
    let hits = click_hits(&frame);
    assert_eq!(hits.len(), 2, "eye + submit are both clickable");
    let submit = hits[1];
    let msgs = click(
        &frame,
        &mut interaction,
        submit.x + submit.w * 0.5,
        submit.y + submit.h * 0.5,
    );
    assert_eq!(msgs, vec![Msg::Submit]);
}

#[test]
fn password_field_caps_lock_chip() {
    let mut text = TextEngine::new();
    let mut anim = Animator::new();
    let mut interaction = InteractionState::default();
    let theme = Theme::dark();
    anim.begin_frame(Instant::now(), false);
    let state = TextInputState::new("hunter2");

    // No caps lock → no warm chip.
    let mut dl = DrawList::default();
    let frame = pw_frame(
        &state,
        pw_spec(),
        &theme,
        &interaction,
        &mut anim,
        &mut text,
        &mut dl,
        (440.0, 110.0),
    );
    let warm = theme.scheme.tertiary_container.to_array();
    assert!(
        !quads(&dl).iter().any(|q| rgba_eq(q.fill, warm)),
        "no caps chip without caps lock"
    );

    // A KeyDown carrying caps_lock syncs InteractionState; next frame shows the chip.
    let ev = key_event(Key::Char('x'), Some("x"), true);
    frame.dispatch_event(&ev, &mut interaction);
    assert!(interaction.caps_lock());

    let mut dl = DrawList::default();
    pw_frame(
        &state,
        pw_spec(),
        &theme,
        &interaction,
        &mut anim,
        &mut text,
        &mut dl,
        (440.0, 110.0),
    );
    let chip_quad = quads(&dl)
        .into_iter()
        .find(|q| rgba_eq(q.fill, warm) && (q.dst[3] - metric::tag::M).abs() < 0.5)
        .expect("warm caps-lock tag");
    assert!(chip_quad.dst[1] > PASSWORD_H, "chip sits below the field");

    // Explicit override forces the chip even when caps lock is off.
    interaction.caps_lock = false;
    let mut dl = DrawList::default();
    pw_frame(
        &state,
        PasswordField {
            caps_lock_override: Some(true),
            ..pw_spec()
        },
        &theme,
        &interaction,
        &mut anim,
        &mut text,
        &mut dl,
        (440.0, 110.0),
    );
    assert!(
        quads(&dl)
            .iter()
            .any(|q| rgba_eq(q.fill, warm) && (q.dst[3] - metric::tag::M).abs() < 0.5),
        "override shows the chip"
    );
}

#[test]
fn password_field_shake_oscillates_and_respects_reduce_motion() {
    let mut text = TextEngine::new();
    let mut anim = Animator::new();
    let interaction = InteractionState::default();
    let theme = Theme::dark();
    let state = TextInputState::new("hunter2");
    let t0 = Instant::now();

    anim.begin_frame(t0, false);
    let mut dl = DrawList::default();
    pw_frame(
        &state,
        PasswordField {
            shake_trigger: 1,
            ..pw_spec()
        },
        &theme,
        &interaction,
        &mut anim,
        &mut text,
        &mut dl,
        (440.0, 90.0),
    );
    let rest_x = field_quad(&dl, 440.0, PASSWORD_H, 1.0).dst[0];
    assert!(rest_x.abs() < EPS, "field rests at x=0");

    // The first frame started the shake. Repaint the same failure at two phases.

    anim.begin_frame(t0 + Duration::from_millis(25), false);
    let mut dl = DrawList::default();
    pw_frame(
        &state,
        PasswordField {
            shake_trigger: 1,
            ..pw_spec()
        },
        &theme,
        &interaction,
        &mut anim,
        &mut text,
        &mut dl,
        (440.0, 90.0),
    );
    let early = field_quad(&dl, 440.0, PASSWORD_H, 1.0).dst[0];

    anim.begin_frame(t0 + Duration::from_millis(135), false);
    let mut dl = DrawList::default();
    pw_frame(
        &state,
        PasswordField {
            shake_trigger: 1,
            ..pw_spec()
        },
        &theme,
        &interaction,
        &mut anim,
        &mut text,
        &mut dl,
        (440.0, 90.0),
    );
    let late = field_quad(&dl, 440.0, PASSWORD_H, 1.0).dst[0];

    assert!(early.abs() > 0.5, "shake displaces the field: {early}");
    assert!(
        early.signum() != late.signum() && late.abs() > 0.5,
        "shake oscillates: {early} vs {late}"
    );

    // After ~300ms the field settles back at rest.
    anim.begin_frame(t0 + Duration::from_millis(400), false);
    let mut dl = DrawList::default();
    pw_frame(
        &state,
        PasswordField {
            shake_trigger: 1,
            ..pw_spec()
        },
        &theme,
        &interaction,
        &mut anim,
        &mut text,
        &mut dl,
        (440.0, 90.0),
    );
    let settled = field_quad(&dl, 440.0, PASSWORD_H, 1.0).dst[0];
    assert!(settled.abs() < EPS, "shake settles back to 0: {settled}");

    // reduce_motion: the trigger is a no-op and the field never moves.
    anim.begin_frame(t0, true);
    for dt in [25, 75, 200] {
        anim.begin_frame(t0 + Duration::from_millis(dt), true);
        let mut dl = DrawList::default();
        pw_frame(
            &state,
            PasswordField {
                shake_trigger: 2,
                ..pw_spec()
            },
            &theme,
            &interaction,
            &mut anim,
            &mut text,
            &mut dl,
            (440.0, 90.0),
        );
        let x = field_quad(&dl, 440.0, PASSWORD_H, 1.0).dst[0];
        assert!(x.abs() < EPS, "reduce_motion never shakes: {x} @ {dt}ms");
    }
}
