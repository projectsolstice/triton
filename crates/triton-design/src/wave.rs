//! The wave: Triton's identity shape, and the wavy progress indicators.
//!
//! The wave is identity only: the launcher button, avatars, album art, swatches and
//! loading. App and file icons sit in circles. Geometry is returned as points in
//! logical px; a canvas widget strokes or fills them.

use std::f32::consts::{PI, TAU};

use crate::shape::Point;
use crate::tokens;

/// Lobes on the wave outline.
pub const LOBES: u32 = tokens::WAVE_LOBES;

/// Wavy linear progress after Material 3: amplitude and the two wavelengths in
/// logical px, and the clear space between the wave and the track.
pub const LINEAR_AMPLITUDE: f32 = 3.0;
pub const LINEAR_WAVELENGTH: f32 = 40.0;
pub const INDETERMINATE_WAVELENGTH: f32 = 20.0;
pub const TRACK_GAP: f32 = 4.0;
/// Material 3 Expressive wave crest shaping power (< 1.0 rounds peaks/troughs).
pub const WAVE_POWER: f32 = 0.8;
/// Wavy circular progress: amplitude at a 34 px diameter. Scales with the diameter.
pub const CIRCULAR_AMPLITUDE_AT_34: f32 = 1.1;

/// Material 3 Expressive softened sine: rounder crests and troughs within `-1..=1`.
fn shaped_sin(angle: f32) -> f32 {
    let s = angle.sin();
    s.signum() * s.abs().powf(WAVE_POWER)
}

/// Smooth raised-cosine ramp from `0.0` at `u <= 0` to `1.0` at `u >= 1`.
fn smooth_ramp(u: f32) -> f32 {
    let u = u.clamp(0.0, 1.0);
    0.5 - 0.5 * (PI * u).cos()
}

/// A sine stroke from `start` running `length` px to the right, centred on
/// `start.y`. `phase` (radians) is the angle at `start`; moving it animates the
/// wave. A zero `amplitude` gives a straight line.
pub fn wavy_line(
    start: Point,
    length: f32,
    amplitude: f32,
    wavelength: f32,
    phase: f32,
) -> Vec<Point> {
    wavy_line_tapered(start, length, amplitude, wavelength, phase, 0.0)
}

/// Like [`wavy_line`], tapering amplitude smoothly to zero over the final
/// `taper_end` px so the stroke meets a handle or track gap on the centreline.
pub fn wavy_line_tapered(
    start: Point,
    length: f32,
    amplitude: f32,
    wavelength: f32,
    phase: f32,
    taper_end: f32,
) -> Vec<Point> {
    let length = length.max(0.0);
    let taper = taper_end.max(0.0).min(length * 0.5);
    // Two samples per px is smooth at any scale the shell uses.
    let steps = (length * 2.0).ceil().max(1.0) as usize;
    (0..=steps)
        .map(|i| {
            let x = length * i as f32 / steps as f32;
            let env = if taper > f32::EPSILON {
                smooth_ramp((length - x) / taper)
            } else {
                1.0
            };
            let y = amplitude * env * shaped_sin(TAU * x / wavelength + phase);
            Point::new(start.x + x, start.y + y)
        })
        .collect()
}

/// Wavy circular progress around `center`, starting at 12 o'clock and going
/// clockwise for `progress` of a turn, with [`LOBES`] lobes per full turn.
pub fn wavy_ring(center: Point, diameter: f32, progress: f32, phase: f32) -> Vec<Point> {
    let r = diameter / 2.0;
    let clamped = progress.clamp(0.0, 1.0);
    let fade = smooth_ramp(clamped / 0.08);
    let amp = CIRCULAR_AMPLITUDE_AT_34 * (diameter / 34.0) * fade;
    let sweep = TAU * clamped;
    let steps = (sweep * r).ceil().max(1.0) as usize;
    (0..=steps)
        .map(|i| {
            let a = sweep * i as f32 / steps as f32;
            let rr = r + amp * shaped_sin(LOBES as f32 * a + phase);
            let theta = a - PI / 2.0;
            Point::new(center.x + rr * theta.cos(), center.y + rr * theta.sin())
        })
        .collect()
}
