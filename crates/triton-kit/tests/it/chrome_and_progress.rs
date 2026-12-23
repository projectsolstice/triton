//! Headless `DrawList` integration tests for triton-kit chrome and progress
//! components. Focused on behavioral contracts: click dispatch, wavy progress
//! and ring geometry/animation, level meter animation, Animator epoch behavior,
//! wavy slider drag/seek/flattening, and `reduce_motion` settling.

use std::time::{Duration, Instant};

use triton_design::shape::SIZE;
use triton_engine::TextEngine;
use triton_engine::anim::Animator;
use triton_engine::draw::{DrawBatch, DrawList, KIND_CAPSULE, KIND_FILL, QuadInstance};
use triton_engine::image::ImageStore;
use triton_engine::ui::{
    BuiltFrame, ClickHandler, Element, InputEvent, InteractionState, box_, layout_and_paint,
};
use triton_kit::Theme;
use triton_kit::metric;
use triton_kit::{
    PillStatus, Progress, WavySlider, level_meter, overflow_pill, status_pill, wavy_progress,
    wavy_ring, wavy_slider,
};

const EPS: f32 = 1e-3;

#[derive(Debug, Clone, PartialEq)]
enum Msg {
    Open,
    Seek(f32),
}

fn fill_is(q: &QuadInstance, color: [f32; 4]) -> bool {
    q.fill
        .iter()
        .zip(color.iter())
        .all(|(a, b)| (a - b).abs() <= EPS)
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

fn capsules(dl: &DrawList) -> Vec<QuadInstance> {
    quads(dl)
        .into_iter()
        .filter(|q| q.misc[0] == KIND_CAPSULE)
        .collect()
}

fn capsules_or_fills(dl: &DrawList) -> Vec<QuadInstance> {
    quads(dl)
        .into_iter()
        .filter(|q| q.misc[0] == KIND_FILL || q.misc[0] == KIND_CAPSULE)
        .collect()
}

// ── status_pill & overflow_pill click dispatch ───────────────────────────────

#[test]
fn status_pill_click_dispatches() {
    let mut text = TextEngine::new();
    let mut dl = DrawList::default();
    let mut anim = Animator::new();
    let mut interaction = InteractionState::default();
    let theme = Theme::dark();
    anim.begin_frame(Instant::now(), false);

    let frame = paint(
        status_pill(
            triton_kit::StatusPill {
                key: ("stat").into(),
                status: PillStatus::Urgent,
            },
            &theme,
            &mut anim,
            Some(ClickHandler::new(|| Msg::Open)),
            [box_().w(80.0).h(20.0)],
        ),
        (200.0, 60.0),
        1.0,
        &interaction,
        &mut text,
        &mut dl,
    );
    frame.dispatch_event(
        &InputEvent::PointerDown {
            x: 10.0,
            y: 22.0,
            button: 272,
        },
        &mut interaction,
    );
    let (msgs, _) = frame.dispatch_event(
        &InputEvent::PointerUp {
            x: 10.0,
            y: 22.0,
            button: 272,
        },
        &mut interaction,
    );
    assert_eq!(msgs, vec![Msg::Open]);
}

#[test]
fn overflow_pill_shows_icon_count_and_clicks() {
    let mut text = TextEngine::new();
    let mut dl = DrawList::default();
    let mut interaction = InteractionState::default();
    let theme = Theme::dark();

    let frame = paint(
        overflow_pill("more", 7, &theme, || Msg::Open),
        (200.0, 60.0),
        1.0,
        &interaction,
        &mut text,
        &mut dl,
    );
    // Icon glyph + "7 more" text glyphs.
    assert!(glyph_count(&dl) >= 6, "icon + '7 more' glyphs");

    frame.dispatch_event(
        &InputEvent::PointerDown {
            x: 20.0,
            y: 20.0,
            button: 272,
        },
        &mut interaction,
    );
    let (msgs, _) = frame.dispatch_event(
        &InputEvent::PointerUp {
            x: 20.0,
            y: 20.0,
            button: 272,
        },
        &mut interaction,
    );
    assert_eq!(msgs, vec![Msg::Open]);
}

// ── wavy_progress ────────────────────────────────────────────────────────────

#[test]
fn wavy_progress_keeps_the_track_clear_of_the_wave() {
    let mut text = TextEngine::new();
    let mut anim = Animator::new();
    let theme = Theme::dark();
    let t0 = Instant::now();
    let rail = theme.scheme.secondary_container.to_array();
    let primary = theme.scheme.primary.to_array();

    for scale in [1.0_f32, 1.75] {
        let mut dl = DrawList::default();
        anim.begin_frame(t0, false);
        paint::<Msg>(
            wavy_progress(
                "dl",
                200.0,
                4.0,
                Progress::Determinate(0.5),
                &theme,
                &mut anim,
            ),
            (300.0, 40.0),
            scale,
            &InteractionState::default(),
            &mut text,
            &mut dl,
        );
        let caps = capsules(&dl);
        let track: Vec<_> = caps.iter().filter(|q| fill_is(q, rail)).collect();
        // The wave, and the stop dot at the far end of the track.
        let (stop, played): (Vec<&QuadInstance>, Vec<&QuadInstance>) = caps
            .iter()
            .filter(|q| fill_is(q, primary))
            .partition(|q| q.dst[0] > 150.0 * scale);
        assert_eq!((track.len(), stop.len()), (1, 1));
        assert!(played.len() > 20, "wave tessellates: {}", played.len());
        let played_end = played
            .iter()
            .map(|q| q.dst[0] + q.dst[2])
            .fold(0f32, f32::max);
        assert!(
            track[0].dst[0] >= played_end,
            "no overlap: {played_end} then {}",
            track[0].dst[0]
        );
    }
}

#[test]
fn wavy_progress_complete_renders_flat_line() {
    let mut text = TextEngine::new();
    let mut anim = Animator::new();
    let theme = Theme::dark();
    anim.begin_frame(Instant::now(), false);
    let mut dl = DrawList::default();
    paint::<Msg>(
        wavy_progress(
            "dl",
            200.0,
            4.0,
            Progress::Determinate(1.0),
            &theme,
            &mut anim,
        ),
        (300.0, 40.0),
        1.0,
        &InteractionState::default(),
        &mut text,
        &mut dl,
    );
    let primary = theme.scheme.primary.to_array();
    let played: Vec<_> = capsules(&dl)
        .into_iter()
        .filter(|q| fill_is(q, primary))
        .collect();
    assert_eq!(played.len(), 1, "complete = single flat capsule");
    assert!(played[0].dst[2] >= 200.0, "flat line spans width");
}

#[test]
fn wavy_progress_indeterminate_travels_and_freezes_under_reduce_motion() {
    let mut text = TextEngine::new();
    let mut anim = Animator::new();
    let theme = Theme::dark();
    let t0 = Instant::now();
    let primary = theme.scheme.primary.to_array();

    let played_min_x = |dl: &DrawList| -> f32 {
        capsules(dl)
            .into_iter()
            .filter(|q| fill_is(q, primary))
            .map(|q| q.dst[0])
            .fold(f32::MAX, f32::min)
    };

    let mut xs = Vec::new();
    for ms in [0u64, 400, 800] {
        let mut dl = DrawList::default();
        anim.begin_frame(t0 + Duration::from_millis(ms), false);
        paint::<Msg>(
            wavy_progress(
                "wait",
                200.0,
                4.0,
                Progress::Indeterminate,
                &theme,
                &mut anim,
            ),
            (300.0, 40.0),
            1.0,
            &InteractionState::default(),
            &mut text,
            &mut dl,
        );
        xs.push(played_min_x(&dl));
    }
    assert!(
        (xs[0] - xs[1]).abs() > EPS || (xs[1] - xs[2]).abs() > EPS,
        "indeterminate window travels: {xs:?}"
    );

    // reduce_motion: position is static between frames.
    let mut rm_xs = Vec::new();
    for ms in [2000u64, 2400] {
        let mut dl = DrawList::default();
        anim.begin_frame(t0 + Duration::from_millis(ms), true);
        paint::<Msg>(
            wavy_progress(
                "wait",
                200.0,
                4.0,
                Progress::Indeterminate,
                &theme,
                &mut anim,
            ),
            (300.0, 40.0),
            1.0,
            &InteractionState::default(),
            &mut text,
            &mut dl,
        );
        rm_xs.push(played_min_x(&dl));
    }
    assert!(
        (rm_xs[0] - rm_xs[1]).abs() < EPS,
        "reduce_motion holds a static gentle indicator"
    );
}

// ── wavy_ring ────────────────────────────────────────────────────────────────

#[test]
fn wavy_ring_drains_clockwise_from_top() {
    let mut text = TextEngine::new();
    let mut anim = Animator::new();
    let theme = Theme::dark();
    let primary = theme.scheme.primary.to_array();
    let t0 = Instant::now();

    for scale in [1.0_f32, 1.75] {
        let mut counts = Vec::new();
        for (i, progress) in [1.0f32, 0.5, 0.25].iter().enumerate() {
            let mut dl = DrawList::default();
            anim.begin_frame(t0 + Duration::from_millis(i as u64 * 100), false);
            paint::<Msg>(
                wavy_ring(96.0, 4.0, *progress, &theme, &mut anim),
                (120.0, 120.0),
                scale,
                &InteractionState::default(),
                &mut text,
                &mut dl,
            );
            let caps = capsules(&dl);
            assert_eq!(
                caps.iter().any(|q| !fill_is(q, primary)),
                *progress < 1.0,
                "the track covers only what has drained"
            );
            counts.push(caps.iter().filter(|q| fill_is(q, primary)).count());
        }
        assert!(
            counts[0] > counts[1] && counts[1] > counts[2],
            "arc length shrinks as countdown drains: {counts:?} at {scale}x"
        );

        // Drain start sits at 12 o'clock: topmost played capsule near top center.
        let mut dl = DrawList::default();
        anim.begin_frame(t0, false);
        paint::<Msg>(
            wavy_ring(96.0, 4.0, 0.35, &theme, &mut anim),
            (120.0, 120.0),
            scale,
            &InteractionState::default(),
            &mut text,
            &mut dl,
        );
        let top = capsules(&dl)
            .into_iter()
            .filter(|q| fill_is(q, primary))
            .map(|q| q.dst[1])
            .fold(f32::MAX, f32::min);
        assert!(top < 30.0 * scale, "drain starts near 12 o'clock: {top}");
    }
}

// ── level_meter ──────────────────────────────────────────────────────────────

#[test]
fn level_meter_playing_animates_and_freezes_under_reduce_motion() {
    let mut text = TextEngine::new();
    let mut anim = Animator::new();
    let theme = Theme::dark();
    let t0 = Instant::now();

    let heights =
        |dl: &DrawList| -> Vec<f32> { capsules_or_fills(dl).iter().map(|q| q.dst[1]).collect() };

    let mut frames = Vec::new();
    for ms in [0u64, 250, 500] {
        let mut dl = DrawList::default();
        anim.begin_frame(t0 + Duration::from_millis(ms), false);
        paint::<Msg>(
            level_meter("eq", (24.0, 16.0), &theme, &mut anim),
            (80.0, 40.0),
            1.0,
            &InteractionState::default(),
            &mut text,
            &mut dl,
        );
        frames.push(heights(&dl));
    }
    assert!(
        frames[0] != frames[1] || frames[1] != frames[2],
        "playing animates: {frames:?}"
    );

    // First reduced frame retargets the springs onto the static gentle state;
    // later frames are settled and identical.
    for ms in [2000u64, 2200, 2500] {
        let mut dl = DrawList::default();
        anim.begin_frame(t0 + Duration::from_millis(ms), true);
        paint::<Msg>(
            level_meter("eq", (24.0, 16.0), &theme, &mut anim),
            (80.0, 40.0),
            1.0,
            &InteractionState::default(),
            &mut text,
            &mut dl,
        );
    }
    let mut rm = Vec::new();
    for ms in [2500u64, 2750] {
        let mut dl = DrawList::default();
        anim.begin_frame(t0 + Duration::from_millis(ms), true);
        paint::<Msg>(
            level_meter("eq", (24.0, 16.0), &theme, &mut anim),
            (80.0, 40.0),
            1.0,
            &InteractionState::default(),
            &mut text,
            &mut dl,
        );
        rm.push(heights(&dl));
    }
    assert_eq!(rm[0], rm[1], "reduce_motion holds gentle static bars");
}

// ── clock-driven continuous frames ───────────────────────────────────────────

#[test]
fn clock_driven_indicators_drive_is_animating() {
    let mut text = TextEngine::new();
    let mut anim = Animator::new();
    let theme = Theme::dark();
    let interaction = InteractionState::default();
    let t0 = Instant::now();
    let mut dl = DrawList::default();

    // Active clock-driven indicators keep `is_animating` true so the host
    // repaints every frame — no app-level workaround needed.
    anim.begin_frame(t0, false);
    paint::<Msg>(
        wavy_progress("p", 200.0, 4.0, Progress::Indeterminate, &theme, &mut anim),
        (300.0, 40.0),
        1.0,
        &interaction,
        &mut text,
        &mut dl,
    );
    assert!(anim.is_animating(), "indeterminate progress animates");

    anim.begin_frame(t0 + Duration::from_millis(16), false);
    paint::<Msg>(
        wavy_ring(96.0, 4.0, 0.5, &theme, &mut anim),
        (120.0, 120.0),
        1.0,
        &interaction,
        &mut text,
        &mut dl,
    );
    assert!(anim.is_animating(), "draining ring animates");

    anim.begin_frame(t0 + Duration::from_millis(32), false);
    paint::<Msg>(
        level_meter("eq", (24.0, 16.0), &theme, &mut anim),
        (80.0, 40.0),
        1.0,
        &interaction,
        &mut text,
        &mut dl,
    );
    assert!(anim.is_animating(), "playing meter animates");

    // A completed ring requests nothing.
    anim.begin_frame(t0 + Duration::from_millis(48), false);
    paint::<Msg>(
        wavy_ring(96.0, 4.0, 0.0, &theme, &mut anim),
        (120.0, 120.0),
        1.0,
        &interaction,
        &mut text,
        &mut dl,
    );
    assert!(!anim.is_animating(), "empty ring is static");

    // Under reduce_motion the same indicators go static: run enough frames for
    // the meter's 120ms fade to settle, then nothing requests repaint.
    anim.begin_frame(t0 + Duration::from_millis(64), true);
    paint::<Msg>(
        wavy_progress("p", 200.0, 4.0, Progress::Indeterminate, &theme, &mut anim),
        (300.0, 40.0),
        1.0,
        &interaction,
        &mut text,
        &mut dl,
    );
    assert!(
        !anim.is_animating(),
        "reduce_motion freezes the indeterminate bar"
    );

    for ms in [80u64, 300, 500] {
        anim.begin_frame(t0 + Duration::from_millis(ms), true);
        paint::<Msg>(
            level_meter("eq", (24.0, 16.0), &theme, &mut anim),
            (80.0, 40.0),
            1.0,
            &interaction,
            &mut text,
            &mut dl,
        );
    }
    assert!(
        !anim.is_animating(),
        "reduce_motion settles the meter to static bars"
    );
}

#[test]
fn clock_uses_animator_epoch_so_prewarm_timestamps_are_deterministic() {
    // `elapsed_secs` anchors on the FIRST begin_frame; a frame timestamped
    // before that epoch saturates to 0 rather than panicking or drifting —
    // headless callers can rewind the clock freely.
    let mut text = TextEngine::new();
    let mut anim = Animator::new();
    let theme = Theme::dark();
    let interaction = InteractionState::default();
    let mut dl = DrawList::default();
    let epoch = Instant::now() + Duration::from_secs(60);

    anim.begin_frame(epoch, false);
    assert!(anim.elapsed_secs().abs() < EPS);
    anim.begin_frame(
        epoch
            .checked_sub(Duration::from_secs(30))
            .expect("epoch is +60s"),
        false,
    );
    assert!(
        anim.elapsed_secs().abs() < EPS,
        "pre-epoch timestamp saturates to 0: {}",
        anim.elapsed_secs()
    );
    // Painting at that timestamp still produces a deterministic frame.
    paint::<Msg>(
        wavy_progress("p", 200.0, 4.0, Progress::Indeterminate, &theme, &mut anim),
        (300.0, 40.0),
        1.0,
        &interaction,
        &mut text,
        &mut dl,
    );
    assert!(anim.is_animating());
}

// ── wavy_slider ──────────────────────────────────────────────────────────────

struct WavySliderFixture {
    key: &'static str,
    width: f32,
    stroke: f32,
    text: TextEngine,
    anim: Animator,
    interaction: InteractionState,
    theme: Theme,
    t0: Instant,
}

impl WavySliderFixture {
    fn new(key: &'static str, width: f32) -> Self {
        Self {
            key,
            width,
            stroke: metric::toast::PROGRESS_STROKE,
            text: TextEngine::new(),
            anim: Animator::new(),
            interaction: InteractionState::default(),
            theme: Theme::dark(),
            t0: Instant::now(),
        }
    }

    fn handle_height(&self) -> f32 {
        (self.stroke * 5.0).min(SIZE.hit_min.max(self.stroke * 5.0))
    }

    fn handle_cx(&self, value: f32) -> f32 {
        let min_cx = self.stroke * 0.5;
        let max_cx = self.width - self.stroke * 0.5;
        min_cx + (max_cx - min_cx) * value.clamp(0.0, 1.0)
    }

    fn step(
        &mut self,
        ms: u64,
        reduce_motion: bool,
        value: f32,
        waving: bool,
    ) -> (BuiltFrame<Msg>, DrawList) {
        let mut dl = DrawList::default();
        self.anim
            .begin_frame(self.t0 + Duration::from_millis(ms), reduce_motion);
        let frame = paint(
            wavy_slider(
                WavySlider::new(self.key, value, self.width)
                    .stroke(self.stroke)
                    .waving(waving),
                &self.theme,
                triton_engine::WidgetContext {
                    interaction: &self.interaction,
                    anim: &mut self.anim,
                },
                Msg::Seek,
            ),
            (self.width + SIZE.hit_min, SIZE.hit_min * 2.0),
            1.0,
            &self.interaction,
            &mut self.text,
            &mut dl,
        );
        self.anim.end_frame();
        (frame, dl)
    }

    fn active_capsules(&self, dl: &DrawList, value: f32) -> Vec<QuadInstance> {
        let primary = self.theme.scheme.primary.to_array();
        let cutoff = self.handle_cx(value);
        capsules(dl)
            .into_iter()
            .filter(|q| fill_is(q, primary) && q.dst[0] < cutoff)
            .collect()
    }
}

#[test]
fn wavy_slider_waves_when_playing_and_flattens_at_rest_when_paused() {
    let mut fx = WavySliderFixture::new("ws", 200.0);

    // Playing: active track tessellates into a travelling wave and keeps animating.
    let (_, dl) = fx.step(0, false, 0.5, true);
    let played_playing = fx.active_capsules(&dl, 0.5);
    assert!(
        played_playing.len() > 20,
        "playing slider draws a tessellated wave, got {}",
        played_playing.len()
    );
    assert!(fx.anim.is_animating(), "playing slider requests frames");

    // Pause: wave flattens smoothly to a single flat capsule and settles to 0 fps.
    let mut dl = DrawList::default();
    for ms in [100u64, 400, 1200, 2000] {
        (_, dl) = fx.step(ms, false, 0.5, false);
    }
    let played_paused = fx.active_capsules(&dl, 0.5);
    assert_eq!(
        played_paused.len(),
        1,
        "paused slider settles to a single flat capsule"
    );
    assert!(
        !fx.anim.is_animating(),
        "settled paused slider consumes 0 fps"
    );
}

#[test]
fn wavy_slider_drag_seeks_narrows_handle_and_flattens_wave() {
    let mut fx = WavySliderFixture::new("ws-drag", 200.0);
    let primary = fx.theme.scheme.primary.to_array();
    let mid_y = SIZE.hit_min * 0.5;

    let (frame, _) = fx.step(0, false, 0.5, true);

    // Grabbing the resting handle at either endpoint preserves its exact value.
    let (at_zero, _) = frame.dispatch_event(
        &InputEvent::PointerDown {
            x: fx.handle_cx(0.0),
            y: mid_y,
            button: 272,
        },
        &mut fx.interaction,
    );
    assert!(
        matches!(at_zero.as_slice(), [Msg::Seek(v)] if v.abs() < EPS),
        "grabbing 0.0 endpoint emits 0.0, got {at_zero:?}"
    );
    frame.dispatch_event(
        &InputEvent::PointerUp {
            x: fx.handle_cx(0.0),
            y: mid_y,
            button: 272,
        },
        &mut fx.interaction,
    );

    // Pointer down at 75% starts drag and emits exact inverse value.
    let target = 0.75;
    let (msgs, _) = frame.dispatch_event(
        &InputEvent::PointerDown {
            x: fx.handle_cx(target),
            y: mid_y,
            button: 272,
        },
        &mut fx.interaction,
    );
    assert!(
        matches!(msgs.as_slice(), [Msg::Seek(v)] if (*v - target).abs() < EPS),
        "pointer down seeks to {target}, got {msgs:?}"
    );

    // While held/dragging, handle narrows toward stroke/2 and wave flattens.
    let mut dl = DrawList::default();
    for ms in [50u64, 200, 1200] {
        (_, dl) = fx.step(ms, false, target, true);
    }
    let handle_h = fx.handle_height();
    let handle = quads(&dl)
        .into_iter()
        .find(|q| {
            q.misc[0] == KIND_FILL
                && fill_is(q, primary)
                && q.dst[3] >= handle_h - 1.0
                && q.dst[3] <= handle_h + 2.5
        })
        .expect("handle quad present");
    assert!(
        handle.dst[2] < fx.stroke * 0.75,
        "handle narrows on press/drag ({}px -> {}px), got {}px",
        fx.stroke,
        fx.stroke * 0.625,
        handle.dst[2]
    );
    let played = fx.active_capsules(&dl, target);
    assert_eq!(played.len(), 1, "wave flattens while scrubbing");
}

#[test]
fn wavy_slider_under_reduce_motion_never_requests_continuous_frames() {
    let mut fx = WavySliderFixture::new("ws-rm", 200.0);
    for ms in [0u64, 200, 500] {
        fx.step(ms, true, 0.5, true);
    }
    assert!(
        !fx.anim.is_animating(),
        "reduce_motion settles wavy_slider to 0 fps even while playing"
    );
}
