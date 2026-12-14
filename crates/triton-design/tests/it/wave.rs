use triton_design::shape::Point;
use triton_design::wave::{self, LINEAR_AMPLITUDE};

#[test]
fn wavy_line_runs_its_length_within_its_amplitude() {
    let pts = wave::wavy_line(Point::new(10.0, 50.0), 80.0, LINEAR_AMPLITUDE, 40.0, 0.0);
    assert!((pts.first().map_or(0.0, |p| p.x) - 10.0).abs() < 1e-4);
    assert!((pts.last().map_or(0.0, |p| p.x) - 90.0).abs() < 1e-4);
    assert!(
        pts.iter()
            .all(|p| (p.y - 50.0).abs() <= LINEAR_AMPLITUDE + 1e-4)
    );
    assert!(
        pts.iter()
            .any(|p| (p.y - 50.0).abs() > LINEAR_AMPLITUDE * 0.9)
    );
}

#[test]
fn wavy_line_tapered_meets_centreline_at_trailing_end() {
    let pts = wave::wavy_line_tapered(
        Point::new(0.0, 20.0),
        120.0,
        LINEAR_AMPLITUDE,
        40.0,
        1.2,
        20.0,
    );
    let last = pts.last().expect("non-empty wave");
    assert!((last.x - 120.0).abs() < 1e-4);
    assert!(
        (last.y - 20.0).abs() < 1e-4,
        "trailing end tapers to centreline, got y={}",
        last.y
    );
    assert!(
        pts.iter()
            .any(|p| (p.y - 20.0).abs() > LINEAR_AMPLITUDE * 0.9),
        "interior still reaches full wave amplitude"
    );
}

#[test]
fn wavy_ring_starts_at_twelve_and_stays_near_its_radius() {
    let c = Point::new(17.0, 17.0);
    let pts = wave::wavy_ring(c, 34.0, 1.0, 0.0);
    let first = pts[0];
    assert!((first.x - 17.0).abs() < 1e-3 && first.y < 17.0);
    assert!(
        pts.iter()
            .all(|p| (p.distance(c) - 17.0).abs() <= 1.1 + 1e-3)
    );
}
