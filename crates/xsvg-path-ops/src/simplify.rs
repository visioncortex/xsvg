// Curve fitting adapted from VTracer.
// Copyright (c) 2024 TSANG, Hao Fung
//
// Permission is hereby granted, free of charge, to any
// person obtaining a copy of this software and associated
// documentation files (the "Software"), to deal in the
// Software without restriction, including without
// limitation the rights to use, copy, modify, merge,
// publish, distribute, sublicense, and/or sell copies of
// the Software, and to permit persons to whom the Software
// is furnished to do so, subject to the following
// conditions:
//
// The above copyright notice and this permission notice
// shall be included in all copies or substantial portions
// of the Software.
//
// THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF
// ANY KIND, EXPRESS OR IMPLIED, INCLUDING BUT NOT LIMITED
// TO THE WARRANTIES OF MERCHANTABILITY, FITNESS FOR A
// PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT
// SHALL THE AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY
// CLAIM, DAMAGES OR OTHER LIABILITY, WHETHER IN AN ACTION
// OF CONTRACT, TORT OR OTHERWISE, ARISING FROM, OUT OF OR
// IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER
// DEALINGS IN THE SOFTWARE.

use flo_curves::bezier::{fit_curve_cubic, Curve};
use flo_curves::Coord2;
use kurbo::{BezPath, PathEl, Point};

struct SimplifyCurves {
    tolerance: f64,
    corner_threshold: f64,
}

/// Returns the simplified path data and the total number of anchors removed.
///
/// Refit consecutive cubic segments using VTracer's corner-preserving pass.
/// Returns None when no anchors can be removed. Arcs require explicit
/// conversion to cubic curves first, to avoid approximating them on parse.
pub fn simplify_path(d: &str, tolerance: f64) -> Option<(String, usize)> {
    if !tolerance.is_finite() || tolerance <= 0.0 || d.contains(['a', 'A']) {
        return None;
    }
    let path = BezPath::from_svg(d).ok()?;
    let pass = SimplifyCurves {
        tolerance,
        corner_threshold: std::f64::consts::FRAC_PI_3,
    };
    let mut result = BezPath::new();
    let mut removed = 0;
    let mut start = Point::ZERO;
    let mut current = start;
    let mut elements = path.elements().iter().copied().peekable();
    while let Some(el) = elements.next() {
        match el {
            PathEl::CurveTo(a, b, end) => {
                let mut chain = vec![[current, a, b, end]];
                current = end;
                while let Some(PathEl::CurveTo(a, b, end)) = elements.peek().copied() {
                    elements.next();
                    chain.push([current, a, b, end]);
                    current = end;
                }
                let closed = matches!(result.elements().last(), Some(PathEl::MoveTo(_)))
                    && current == start
                    && elements.peek() == Some(&PathEl::ClosePath)
                    && matches!(elements.clone().nth(1), None | Some(PathEl::MoveTo(_)));
                let count = chain.len();
                let fitted = pass.simplify_chain(chain, closed);
                removed += count - fitted.len();
                if closed {
                    start = fitted[0][0];
                    result.pop();
                    result.move_to(start);
                }
                for [_, a, b, end] in fitted {
                    result.curve_to(a, b, end);
                }
                continue;
            }
            PathEl::MoveTo(p) => {
                start = p;
                current = p;
            }
            PathEl::LineTo(p) | PathEl::QuadTo(_, p) => current = p,
            PathEl::ClosePath => current = start,
        }
        result.push(el);
    }
    (removed > 0).then(|| (result.to_svg(), removed))
}
impl SimplifyCurves {
    fn simplify_chain(&self, mut chain: Vec<[Point; 4]>, closed: bool) -> Vec<[Point; 4]> {
        if self.tolerance <= 0.0 || chain.len() < 2 {
            return chain;
        }

        let mut seam = 0;
        if closed {
            // The re-fit pins run endpoints, so a ring needs a seam. Put it at
            // the sharpest junction (wraparound included): a corner the fit
            // would keep anyway, or the least-smooth anchor when the ring has
            // none, so any residual tangent break lands where it hides best.
            let angles: Vec<f64> = (0..chain.len())
                .map(|k| {
                    let prev = if k == 0 { chain.len() - 1 } else { k - 1 };
                    break_angle(&chain[prev], &chain[k])
                })
                .collect();
            seam = angles
                .iter()
                .enumerate()
                .max_by(|a, b| a.1.partial_cmp(b.1).unwrap_or(std::cmp::Ordering::Equal))
                .map(|(i, _)| i)
                .unwrap_or(0);
            chain.rotate_left(seam);
        }

        // Cut into smooth runs at corner anchors (chain ends are always cuts).
        let mut cuts: Vec<usize> = vec![0];
        for i in 1..chain.len() {
            if break_angle(&chain[i - 1], &chain[i]) >= self.corner_threshold {
                cuts.push(i);
            }
        }
        cuts.push(chain.len());

        let mut out: Vec<[Point; 4]> = Vec::with_capacity(chain.len());
        for w in cuts.windows(2) {
            let run = &chain[w[0]..w[1]];
            if run.len() < 2 {
                out.extend_from_slice(run);
                continue;
            }
            match refit_run(run, self.tolerance) {
                Some(refit) if refit.len() < run.len() => out.extend(refit),
                _ => out.extend_from_slice(run),
            }
        }
        if out.len() == chain.len() {
            chain.rotate_right(seam);
            return chain;
        }
        out
    }
}

/// Schneider-fit one smooth run: sample it, then `fit_curve_cubic` with the
/// run's own end tangents (`end_tangent` points backward, per its contract).
/// The recursion splits at sample points, so consecutive fitted cubics share
/// endpoints exactly; the outer endpoints are pinned to the run's, bit for
/// bit. Returns `None` for degenerate (point-like) runs.
fn refit_run(run: &[[Point; 4]], tolerance: f64) -> Option<Vec<[Point; 4]>> {
    let start_tan = tangent_out(run.first()?)?;
    let end_tan = tangent_in(run.last()?)?;
    let samples: Vec<Coord2> = sample_run(run, tolerance)
        .into_iter()
        .map(|p| Coord2(p.x, p.y))
        .collect();

    let fitted: Vec<Curve<Coord2>> = fit_curve_cubic(
        &samples,
        &Coord2(start_tan.0, start_tan.1),
        &Coord2(-end_tan.0, -end_tan.1),
        tolerance,
    );
    if fitted.is_empty() {
        return None;
    }

    let pt = |c: Coord2| Point { x: c.0, y: c.1 };
    let mut out: Vec<[Point; 4]> = fitted
        .into_iter()
        .map(|c| {
            [
                pt(c.start_point),
                pt(c.control_points.0),
                pt(c.control_points.1),
                pt(c.end_point),
            ]
        })
        .collect();
    out.first_mut()?[0] = run[0][0];
    out.last_mut()?[3] = run[run.len() - 1][3];
    Some(out)
}

fn dist(a: Point, b: Point) -> f64 {
    ((a.x - b.x).powi(2) + (a.y - b.y).powi(2)).sqrt()
}

/// Unit direction a→b, or `None` when the points (nearly) coincide.
fn dir(a: Point, b: Point) -> Option<(f64, f64)> {
    let (dx, dy) = (b.x - a.x, b.y - a.y);
    let len = (dx * dx + dy * dy).sqrt();
    if len < 1e-9 {
        None
    } else {
        Some((dx / len, dy / len))
    }
}

/// Tangent arriving at a cubic's end: the last distinct control point wins.
fn tangent_in(c: &[Point; 4]) -> Option<(f64, f64)> {
    dir(c[2], c[3])
        .or_else(|| dir(c[1], c[3]))
        .or_else(|| dir(c[0], c[3]))
}

/// Tangent leaving a cubic's start: the first distinct control point wins.
fn tangent_out(c: &[Point; 4]) -> Option<(f64, f64)> {
    dir(c[0], c[1])
        .or_else(|| dir(c[0], c[2]))
        .or_else(|| dir(c[0], c[3]))
}

/// Turn angle at the junction of two consecutive cubics. A fully degenerate
/// (point-like) neighbour counts as a corner so it is never smoothed across.
fn break_angle(prev: &[Point; 4], next: &[Point; 4]) -> f64 {
    match (tangent_in(prev), tangent_out(next)) {
        (Some(a), Some(b)) => (a.0 * b.0 + a.1 * b.1).clamp(-1.0, 1.0).acos(),
        _ => std::f64::consts::PI,
    }
}

fn cubic_at(c: &[Point; 4], t: f64) -> Point {
    let u = 1.0 - t;
    let (b0, b1, b2, b3) = (u * u * u, 3.0 * u * u * t, 3.0 * u * t * t, t * t * t);
    Point {
        x: b0 * c[0].x + b1 * c[1].x + b2 * c[2].x + b3 * c[3].x,
        y: b0 * c[0].y + b1 * c[1].y + b2 * c[2].y + b3 * c[3].y,
    }
}

/// Sample a run of cubics at roughly 1 px spacing (by control-polygon length),
/// tighter when the tolerance is sub-pixel — the fit measures its error at
/// the samples, so their spacing is the fidelity guard. The first and last
/// samples are the run's endpoints, exactly: `cubic_at` with `t = 1` returns
/// `c[3]` bit for bit.
fn sample_run(run: &[[Point; 4]], tolerance: f64) -> Vec<Point> {
    let spacing = tolerance.clamp(0.25, 1.0);
    let mut samples = vec![run[0][0]];
    for c in run {
        let len = dist(c[0], c[1]) + dist(c[1], c[2]) + dist(c[2], c[3]);
        let n = ((len / spacing).ceil() as usize).clamp(1, 512);
        for k in 1..=n {
            samples.push(cubic_at(c, k as f64 / n as f64));
        }
    }
    samples
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn reduces_smooth_run_and_preserves_corner_and_other_contours() {
        let d = "m1 1 c1 0 2 0 3 0 s2 0 3 0 v8 z M20 20 Q21 25 25 20";
        let (data, removed) = simplify_path(d, 2.5).unwrap();
        assert_eq!(removed, 1);
        let p = BezPath::from_svg(&data).unwrap();
        assert!(
            matches!(p.elements(), [PathEl::MoveTo(_),PathEl::CurveTo(_,_,end),PathEl::LineTo(_),PathEl::ClosePath,PathEl::MoveTo(_),PathEl::QuadTo(_,_) ] if *end == Point::new(7.,1.))
        );
    }
    #[test]
    fn sharp_junction_and_polyline_are_unchanged() {
        assert!(simplify_path("M0 0 C2 0 4 0 6 0 C6 2 6 4 6 6", 2.5).is_none());
        assert!(simplify_path("M0 0 L5 0 L10 0", 2.5).is_none());
    }
}
