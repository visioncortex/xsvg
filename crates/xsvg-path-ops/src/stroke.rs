use flo_curves::bezier::{fit_curve_cubic, Curve};
use flo_curves::Coord2;
use std::fmt::Write;

/// Fit an open sampled stroke in its own coordinate system. Adjacent chunks
/// share both a sample and a tangent so long strokes join smoothly.
pub fn fit_stroke(xy: &[f64], tolerance: f64) -> Option<String> {
    if !xy.len().is_multiple_of(2) || !tolerance.is_finite() || tolerance <= 0.0 {
        return None;
    }
    let mut points = Vec::with_capacity(xy.len() / 2);
    for pair in xy.chunks_exact(2) {
        let p = Coord2(pair[0], pair[1]);
        if !p.0.is_finite() || !p.1.is_finite() {
            return None;
        }
        if points.last() != Some(&p) {
            points.push(p);
        }
    }
    if points.len() < 2 {
        return None;
    }
    let tangent = |i: usize| {
        let before = points[i.saturating_sub(1)];
        let after = points[(i + 1).min(points.len() - 1)];
        let mut v = (after.0 - before.0, after.1 - before.1);
        if v == (0.0, 0.0) {
            v = (after.0 - points[i].0, after.1 - points[i].1);
        }
        let length = v.0.hypot(v.1);
        Coord2(v.0 / length, v.1 / length)
    };
    let mut d = format!("M{} {}", points[0].0, points[0].1);
    for start in (0..points.len() - 1).step_by(128) {
        let end = (start + 128).min(points.len() - 1);
        let t = tangent(end);
        let curves: Vec<Curve<Coord2>> = fit_curve_cubic(
            &points[start..=end],
            &tangent(start),
            &Coord2(-t.0, -t.1),
            tolerance,
        );
        for curve in curves {
            let (a, b) = curve.control_points;
            let c = curve.end_point;
            if ![a.0, a.1, b.0, b.1, c.0, c.1].iter().all(|x| x.is_finite()) {
                return None;
            }
            write!(d, " C{} {} {} {} {} {}", a.0, a.1, b.0, b.1, c.0, c.1).ok()?;
        }
    }
    Some(d)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn stroke_preserves_endpoints_and_reduces_samples() {
        let xy: Vec<_> = (0..260).flat_map(|i| [i as f64, 0.0]).collect();
        let result = fit_stroke(&xy, 1.0).unwrap();
        assert!(result.starts_with("M0 0 C") && result.ends_with(" 259 0"));
        assert!(result.matches('C').count() < 10);
        assert_eq!(fit_stroke(&[1., 2., 1., 2.], 1.), None);
        assert_eq!(fit_stroke(&[1., 2., 3.], 1.), None);
    }
}
