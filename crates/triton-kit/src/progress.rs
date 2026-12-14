//! Progress and level indicators: [`wavy_progress`] (linear determinate +
//! indeterminate waiting), [`wavy_ring`] (circular countdown drain), and
//! [`level_meter`] (3-bar audio equalizer).
//!
//! All strokes are round-capped SDF capsules via [`triton_engine::polyline`]
//! over the `triton_design::wave` geometry; every animated quantity derives
//! from the [`Animator`] clock or an `Animator` spring, so `reduce_motion`
//! degrades to the standard 120ms fades and static indicators globally.

use std::f32::consts::{FRAC_PI_2, PI, TAU};

use crate::Theme;
use crate::control::{SliderSurface, drag_handoff_px, state_layer_alpha};
use crate::metric;
use triton_design::color::STATE_LAYER;
use triton_design::motion::{Easing, Spring};
use triton_design::shape::{Point, SIZE};
use triton_design::wave::{
    self, CIRCULAR_AMPLITUDE_AT_34, INDETERMINATE_WAVELENGTH, LINEAR_AMPLITUDE, LINEAR_WAVELENGTH,
    TRACK_GAP,
};
use triton_engine::anim::Animator;
use triton_engine::style::{Corners, Rgba, SubtreeTransform};
use triton_engine::ui::{Element, NodeKey, box_, polyline, row};

/// The wave travels one wavelength a second (rad/s).
const PHASE_SPEED: f32 = TAU;
/// Indeterminate window: breathes between 26% and 40% of the track every 1.6s.
const INDETERMINATE_WINDOW_MIN: f32 = 0.26;
const INDETERMINATE_WINDOW_BREATH: f32 = 0.14;
const INDETERMINATE_PERIOD: f32 = 1.6;

/// Fill mode for [`wavy_progress`].
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Progress {
    /// Determinate fill `0.0..=1.0`. The wave lies flat up to a tenth and
    /// from 95%.
    Determinate(f32),
    /// Waiting: a wavy window travels the track while work is pending
    /// (static gentle centered wave under `reduce_motion`).
    Indeterminate,
}

/// The two colours of an indicator and the box it is stroked in.
#[derive(Clone, Copy)]
struct Line {
    width: f32,
    height: f32,
    stroke: f32,
    active: Rgba,
    track: Rgba,
}

impl Line {
    fn new(width: f32, stroke: f32, height: f32, theme: &Theme) -> Self {
        Self {
            width,
            height: height.max(LINEAR_AMPLITUDE.mul_add(2.0, stroke + 2.0)),
            stroke,
            active: theme.scheme.primary,
            track: theme.scheme.secondary_container,
        }
    }

    fn with_track(mut self, track: Rgba) -> Self {
        self.track = track;
        self
    }

    fn root<M>(self) -> Element<M> {
        box_().w(self.width).h(self.height).clip()
    }

    fn stroked<M>(self, points: Vec<Point>, color: Rgba) -> Element<M> {
        polyline(points, self.stroke, color)
            .size(self.width, self.height)
            .absolute()
            .inset_xy(0.0, 0.0)
    }

    /// A flat run whose round ends reach exactly `from` and `to`.
    fn flat<M>(self, from: f32, to: f32, color: Rgba) -> Option<Element<M>> {
        let (a, b) = self.centres(from, to)?;
        let cy = self.height * 0.5;
        let mut points = vec![Point::new(a, cy)];
        if b > a {
            points.push(Point::new(b, cy));
        }
        Some(self.stroked(points, color))
    }

    /// The same for the active part, as a wave optionally tapered to the
    /// centreline over `taper_end` px at its trailing edge.
    fn wave<M>(
        self,
        from: f32,
        to: f32,
        amplitude: f32,
        wavelength: f32,
        phase: f32,
        taper_end: f32,
    ) -> Option<Element<M>> {
        if amplitude <= 0.01 {
            return self.flat(from, to, self.active);
        }
        let (a, b) = self.centres(from, to)?;
        // The phase is tied to the box, so a moving start does not slide the wave.
        let points = wave::wavy_line_tapered(
            Point::new(a, self.height * 0.5),
            b - a,
            amplitude,
            wavelength,
            phase + TAU * a / wavelength,
            taper_end,
        );
        Some(self.stroked(points, self.active))
    }

    /// Stroke centres for a run showing between `from` and `to`: a dot when it
    /// is shorter than the stroke, nothing when there is no run.
    fn centres(self, from: f32, to: f32) -> Option<(f32, f32)> {
        (to - from > f32::EPSILON).then(|| {
            let a = from + self.stroke * 0.5;
            (a, (to - self.stroke * 0.5).max(a))
        })
    }

    /// The track from `from` to the end, with the dot that marks where it ends.
    fn rest<M>(self, from: f32, root: Element<M>) -> Element<M> {
        let end = self.width;
        if end - from < self.stroke {
            return root;
        }
        let root = root.child_opt(self.flat(from, end, self.track));
        let stop = end - from > self.stroke + TRACK_GAP;
        root.child_opt(
            stop.then(|| self.flat(end - self.stroke, end, self.active))
                .flatten(),
        )
    }
}

/// The wave's angle now, still under `reduce_motion`.
fn phase(anim: &Animator) -> f32 {
    if anim.reduce_motion() {
        0.0
    } else {
        anim.elapsed_secs() * PHASE_SPEED
    }
}

/// Spring the wave amplitude up or down. Does not request continuous frames on
/// its own: determinate bars and flattened paused sliders rest at 0fps, and
/// only active playback or indeterminate loading drives a continuous clock.
fn amplitude(key: NodeKey, visible: bool, spring: Spring, anim: &mut Animator) -> f32 {
    let share = anim.spring(
        key.child("amplitude"),
        if visible { 1.0 } else { 0.0 },
        spring,
    );
    LINEAR_AMPLITUDE * share.clamp(0.0, 1.0)
}

/// Phase tied to a normalized `0.0..=1.0` value so the wave ripples smoothly
/// while the value changes and rests cleanly at 0fps once settled.
fn value_phase(value: f32, anim: &Animator) -> f32 {
    if anim.reduce_motion() {
        0.0
    } else {
        value * TAU * 2.0
    }
}

/// Material 3's wavy linear progress: the done part is a travelling wave in
/// `primary`, then a clear gap, then the flat `secondary_container` track with a
/// stop dot at its end. The two never overlap.
///
/// Determinate progress is spring-smoothed through `anim` (`key`-derived
/// channel). [`Progress::Indeterminate`] travels an eased breathing window along
/// the track, or holds a still centred wave under `reduce_motion`.
pub fn wavy_progress<M>(
    key: impl Into<NodeKey>,
    width: f32,
    stroke: f32,
    progress: Progress,
    theme: &Theme,
    anim: &mut Animator,
) -> Element<M> {
    let key = key.into();
    let line = Line::new(width, stroke, 0.0, theme);
    match progress {
        Progress::Determinate(target) => {
            let p = anim
                .spring(
                    key.child("progress"),
                    target.clamp(0.0, 1.0),
                    Spring::EFFECTS,
                )
                .clamp(0.0, 1.0);
            let waving = target > 0.1 && target < 0.95;
            let amp = amplitude(key, waving, Spring::SPATIAL, anim);
            let head = width * p;
            let angle = value_phase(p, anim);
            let root = line.root().child_opt(line.wave(
                0.0,
                head,
                amp,
                LINEAR_WAVELENGTH,
                angle,
                LINEAR_WAVELENGTH * 0.5,
            ));
            if p >= 1.0 - f32::EPSILON {
                root
            } else {
                // The gap opens with the first of the progress.
                let from = if head > 0.0 {
                    head.max(stroke) + head.min(TRACK_GAP)
                } else {
                    0.0
                };
                line.rest(from, root)
            }
        }
        Progress::Indeterminate => {
            anim.request_continuous_frame();
            let (window, x) = if anim.reduce_motion() {
                let w = width * (INDETERMINATE_WINDOW_MIN + INDETERMINATE_WINDOW_BREATH * 0.5);
                (w, (width - w) * 0.5)
            } else {
                let raw = (anim.elapsed_secs() / INDETERMINATE_PERIOD).fract();
                let eased = Easing::STANDARD.eval(raw);
                let breath = (PI * raw).sin();
                let w = width * (INDETERMINATE_WINDOW_MIN + INDETERMINATE_WINDOW_BREATH * breath);
                (w, (width + w).mul_add(eased, -w))
            };
            let (from, to) = (x.max(0.0), (x + window).min(width));
            line.root()
                .child_opt(line.flat(0.0, from - TRACK_GAP, line.track))
                .child_opt(line.wave(
                    from,
                    to,
                    LINEAR_AMPLITUDE,
                    INDETERMINATE_WAVELENGTH,
                    phase(anim),
                    0.0,
                ))
                .child_opt(line.flat(to + TRACK_GAP, width, line.track))
        }
    }
}

/// Configuration for [`wavy_slider`].
#[derive(Debug, Clone, Copy)]
pub struct WavySlider {
    pub key: NodeKey,
    pub width: f32,
    pub stroke: f32,
    pub value: f32,
    /// Active playback / live progress: true raises a travelling wave; false
    /// smoothly flattens the active track to a straight line (M3E rule).
    pub waving: bool,
    /// Inactive-track tone (`Standard` or `OnGlass`).
    pub surface: SliderSurface,
    /// When `false`, renders as a read-only scrubber with no drag or hover halo.
    pub seekable: bool,
}

impl WavySlider {
    pub fn new(key: impl Into<NodeKey>, value: f32, width: f32) -> Self {
        Self {
            key: key.into(),
            width,
            stroke: metric::toast::PROGRESS_STROKE,
            value,
            waving: false,
            surface: SliderSurface::Standard,
            seekable: true,
        }
    }

    pub fn stroke(mut self, stroke: f32) -> Self {
        self.stroke = stroke;
        self
    }

    pub fn waving(mut self, waving: bool) -> Self {
        self.waving = waving;
        self
    }

    pub fn surface(mut self, surface: SliderSurface) -> Self {
        self.surface = surface;
        self
    }

    pub fn seekable(mut self, seekable: bool) -> Self {
        self.seekable = seekable;
        self
    }
}

/// Material 3 Expressive wavy slider (Android `SquigglyProgress` + M3E handle):
///
/// - **Playing (`waving` and not held):** the active track is a travelling
///   softened wave (`power = 0.8`) that tapers cleanly to the centreline before
///   the handle gap.
/// - **Paused or actively scrubbed:** the wave smoothly flattens into a crisp
///   straight line with zero phase jump and rests at **0 fps** once settled.
/// - **Handle:** upright pill that narrows from `stroke` to `stroke * 0.5` on
///   press/drag (`Spring::SPATIAL_EXPRESSIVE_FAST`) with a soft state-layer
///   halo, 1:1 pointer tracking during drag, and spring handoff on release.
pub fn wavy_slider<M: 'static>(
    spec: WavySlider,
    theme: &Theme,
    ctx: triton_engine::WidgetContext<'_>,
    on_change: impl Fn(f32) -> M + 'static,
) -> Element<M> {
    let triton_engine::WidgetContext { interaction, anim } = ctx;
    let WavySlider {
        key,
        width,
        stroke,
        value,
        waving,
        surface,
        seekable,
    } = spec;
    let total_w = width.max(SIZE.hit_min);
    let height = SIZE.hit_min.max(stroke * 4.5);
    let handle_h = (stroke * 4.5).min(height);
    let handle_rest_w = stroke;

    let inactive_col = match surface {
        SliderSurface::Standard => theme.scheme.secondary_container,
        SliderSurface::OnGlass => theme.scheme.on_surface.with_alpha(STATE_LAYER.drag),
    };
    let line = Line::new(total_w, stroke, height, theme).with_track(inactive_col);

    let clamped = value.clamp(0.0, 1.0);
    let pressed = seekable && interaction.is_pressed(key);
    let dragging = seekable && interaction.is_dragging(key);
    let active_press = pressed || dragging;

    let min_cx = handle_rest_w * 0.5;
    let max_cx = (total_w - handle_rest_w * 0.5).max(min_cx);
    let target_cx = (min_cx + (max_cx - min_cx) * clamped).clamp(min_cx, max_cx);

    let handle_cx = drag_handoff_px(key, dragging, target_cx, anim);

    // M3E handle pinch: narrows 4px → 2px on press/drag.
    let target_hw = if active_press {
        (handle_rest_w * 0.5).max(2.0)
    } else {
        handle_rest_w
    };
    let handle_w = anim
        .spring(
            key.child("handle-w"),
            target_hw,
            Spring::SPATIAL_EXPRESSIVE_FAST,
        )
        .clamp(1.5, handle_rest_w * 1.25);

    // M3E wave rule: wavy only while actively playing and not being scrubbed.
    // Amplitude is a shape property, so it uses a critically damped SPATIAL
    // spring (HIG Foundations §5). While flattening (amp > 0.01), keep
    // advancing phase smoothly so pausing or grabbing never causes a phase
    // jump; once flat, settle to 0 fps.
    let active_wave = waving && !active_press && clamped > 0.02;
    let amp = amplitude(key, active_wave, Spring::SPATIAL_SLOW, anim);
    let angle = if (active_wave || amp > 0.01) && !anim.reduce_motion() {
        anim.request_continuous_frame();
        phase(anim)
    } else {
        0.0
    };

    let halo_a = state_layer_alpha(key, !seekable, interaction, anim);
    let halo = (halo_a > 0.004).then(|| {
        box_()
            .absolute()
            .inset_xy(
                handle_cx - SIZE.hit_min * 0.5,
                (line.height - SIZE.hit_min) * 0.5,
            )
            .size(SIZE.hit_min, SIZE.hit_min)
            .rounded(Corners::all(SIZE.hit_min * 0.5))
            .smoothing(0.0)
            .bg(line.active.with_alpha(halo_a))
    });

    let left_end = handle_cx - handle_w * 0.5 - TRACK_GAP;
    let right_start = handle_cx + handle_w * 0.5 + TRACK_GAP;

    let mut root = box_().id(key).size(total_w, line.height);
    if seekable {
        root = root.on_drag_gesture(move |event| {
            matches!(
                event.phase,
                triton_engine::DragPhase::Start | triton_engine::DragPhase::Move
            )
            .then(|| {
                let (px, rect) = (event.pos.0, event.rect);
                // Exact inverse of the inset handle centre range [min_cx, max_cx].
                let inset = handle_rest_w * 0.5;
                let span = (rect.w - handle_rest_w).max(1.0);
                on_change(((px - (rect.x + inset)) / span).clamp(0.0, 1.0))
            })
        });
    }

    let root = root.child_opt(halo).child_opt(line.wave(
        0.0,
        left_end,
        amp,
        LINEAR_WAVELENGTH,
        angle,
        LINEAR_WAVELENGTH * 0.5,
    ));
    line.rest(right_start, root).child(
        box_()
            .size(handle_w, handle_h)
            .pill(handle_w)
            .bg(line.active)
            .absolute()
            .inset_xy(handle_cx - handle_w * 0.5, (line.height - handle_h) * 0.5),
    )
}

/// Points of a flat arc from `from` to `to` (radians clockwise from 12
/// o'clock): one segment a pixel.
fn arc_points(center: Point, r: f32, from: f32, to: f32) -> Vec<Point> {
    let segs = ((to - from) * r).ceil().max(1.0) as usize;
    (0..=segs)
        .map(|i| {
            let a = from + (to - from) * i as f32 / segs as f32 - FRAC_PI_2;
            Point::new(center.x + r * a.cos(), center.y + r * a.sin())
        })
        .collect()
}

/// Wavy circular countdown drain (`triton-design` `wave::wavy_ring`):
/// `progress` of a turn remains, sweeping clockwise from 12 o'clock — the
/// Power/Record/Clipboard sensitive-TTL indicator. Lobes ripple while the
/// ring is non-trivial and freeze under `reduce_motion`. The track covers only
/// the rest of the turn, a gap away from the wave at both ends.
///
/// `diameter` is the element box; the wave radius is shrunk so lobes and the
/// `stroke` cap stay inside it.
pub fn wavy_ring<M>(
    diameter: f32,
    stroke: f32,
    progress: f32,
    theme: &Theme,
    anim: &mut Animator,
) -> Element<M> {
    let center = Point::new(diameter * 0.5, diameter * 0.5);
    // wave_r + amp + stroke/2 <= diameter/2, amp = 1.1px at a 34px diameter.
    let wave_r =
        (diameter - stroke).max(0.0) * 0.5 / CIRCULAR_AMPLITUDE_AT_34.mul_add(2.0 / 17.0, 1.0);
    // Lobes ripple while the ring is non-trivial.
    if !anim.reduce_motion() && progress > f32::EPSILON && progress < 1.0 {
        anim.request_continuous_frame();
    }
    let stroked = |points, color| {
        polyline(points, stroke, color)
            .size(diameter, diameter)
            .absolute()
            .inset_xy(0.0, 0.0)
    };
    let sweep = TAU * progress.clamp(0.0, 1.0);
    // Round ends eat half a stroke each from the space between two centres.
    let gap = (TRACK_GAP + stroke) / wave_r.max(1.0);
    let (from, to) = if progress > f32::EPSILON {
        (sweep + gap, TAU - gap)
    } else {
        (0.0, TAU)
    };

    let mut root = box_().size(diameter, diameter).clip();
    if progress < 1.0 && to > from {
        root = root.child(stroked(
            arc_points(center, wave_r, from, to),
            theme.scheme.secondary_container,
        ));
    }
    if progress > f32::EPSILON {
        root = root.child(stroked(
            wave::wavy_ring(center, wave_r * 2.0, progress, phase(anim)),
            theme.scheme.primary,
        ));
    }
    root
}

/// 3-bar animated audio equalizer: rounded vertical `primary` bars anchored
/// to the bottom edge, heights spring-smoothed through `anim` per bar
/// (`key`-derived channels) — for the media pill's live-level indicator.
pub fn level_meter<M>(
    key: impl Into<NodeKey>,

    size: (f32, f32),
    theme: &Theme,
    anim: &mut Animator,
) -> Element<M> {
    let key = key.into();
    let (w, h) = size;
    let gap = 3.0;
    let bar_w = ((w - 2.0 * gap) / 3.0).max(2.0);
    let targets = if anim.reduce_motion() {
        [0.4, 0.65, 0.5]
    } else {
        anim.request_continuous_frame();
        let t = anim.elapsed_secs();
        [0.3, 1.0, 2.0].map(|i| 0.3 + 0.55 * (0.5 + 0.5 * (t * (2.4 + i * 1.1) + i * 2.1).sin()))
    };

    let fill = theme.scheme.primary;
    row()
        .w(w)
        .h(h)
        .gap(gap)
        .items_end()
        .children(targets.iter().enumerate().map(|(i, &target)| {
            let target_h = (h * target).clamp(h * 0.15, h);
            let bh = anim.spring_px(key.child(("level bar", i)), target_h, Spring::EFFECTS);
            box_().w(bar_w).h(h).clip().child(
                box_()
                    .w(bar_w)
                    .h(h)
                    .pill(bar_w)
                    .bg(fill)
                    .transform(SubtreeTransform::translation(0.0, h - bh)),
            )
        }))
}

/// A [`wavy_ring`] that turns while something is on its way: `field.busy_share`
/// of the ring, `field.busy_turns` turns a second. Asks for frames as it turns.
pub(crate) fn turning_ring<M>(diameter: f32, theme: &Theme, anim: &mut Animator) -> Element<M> {
    // The partial ring already requests frames while motion is enabled.
    let turn = if anim.reduce_motion() {
        0.0
    } else {
        anim.elapsed_secs() * TAU * metric::field::BUSY_TURNS
    };
    wavy_ring(
        diameter,
        metric::field::BUSY_STROKE,
        metric::field::BUSY_SHARE,
        theme,
        anim,
    )
    .transform(SubtreeTransform::rotation(turn % TAU))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{Duration, Instant};

    #[test]
    fn busy_ring_stays_still_on_unrelated_repaints_under_reduced_motion() {
        let mut anim = Animator::new();
        let start = Instant::now();
        let theme = Theme::dark();
        anim.begin_frame(start, false);
        let _ = turning_ring::<()>(24.0, &theme, &mut anim);
        assert!(anim.is_animating());
        anim.end_frame();
        for ms in [125, 375] {
            anim.begin_frame(start + Duration::from_millis(ms), true);
            let ring = turning_ring::<()>(24.0, &theme, &mut anim);
            assert!(ring.visual.transform.rotate.abs() < f32::EPSILON);
            assert!(!anim.is_animating());
            anim.end_frame();
        }
    }
}
