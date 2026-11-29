//! Variable-width strokes (§7.10): a path whose stroke width changes along it,
//! lowered to the outline of the region it covers.
//!
//! The model is vstroke's forward pass. A skeleton polyline carries a radius
//! at every vertex, linear in arc length between them, and the stroke is the
//! union of one convex piece per segment plus a piece at every vertex:
//!
//! - **disc** (round joins): each segment is the convex hull of the discs at
//!   its two ends, so its sides are the discs' common tangents, and every
//!   vertex is a disc. Caps and joins are round by construction, and a width
//!   that grows faster than the path is long is simply the larger disc.
//! - **butt** (bevel or miter joins): each segment is the trapezoid between
//!   its two perpendicular cross-sections, with a join piece at each corner.
//!
//! A union of pieces cannot fold, however tightly the skeleton bends. Where
//! vstroke computes that union, this writes it as **one closed contour per
//! subpath, to be filled nonzero**: up one side of the skeleton and back down
//! the other, like any stroker, but with every piece the walk encloses wound
//! the same way round. A nonzero fill of a contour whose loops all wind alike
//! is the union of those loops, so the result is the stroke exactly, in time
//! linear in the path, with no boolean operation. The contour crosses itself
//! wherever pieces overlap; that is the fill rule's business.
//!
//! The care is all on the inside of a bend, where a stroker's outline runs
//! backwards. Walking a join piece backwards would subtract it, so there the
//! walk either skips it (when the two segments already cover it) or detours
//! through the vertex to take it the right way round.

use kurbo::{BezPath, PathEl, Point, Vec2};
use std::f64::consts::{PI, TAU};

/// How the two ends of an open subpath finish — SVG's `stroke-linecap`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum VCap {
    Butt,
    Round,
    Square,
}

/// How a corner is filled — SVG's `stroke-linejoin`. `Round` selects the disc
/// footprint, the others the butt footprint.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum VJoin {
    Round,
    Bevel,
    Miter,
}

/// The stroke's style: SVG's `stroke-linecap`, `stroke-linejoin` and
/// `stroke-miterlimit`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct VStrokeStyle {
    pub cap: VCap,
    pub join: VJoin,
    pub miter_limit: f64,
}

impl Default for VStrokeStyle {
    /// SVG's initial values.
    fn default() -> Self {
        Self {
            cap: VCap::Butt,
            join: VJoin::Miter,
            miter_limit: 4.0,
        }
    }
}

/// The most skeleton vertices one path may flatten to; past it the stroke is
/// declined rather than written as megabytes of outline.
const MAX_VERTICES: usize = 200_000;

/// One skeleton vertex: where it is and the stroke's half width there.
#[derive(Clone, Copy, Debug)]
struct Vertex {
    p: Point,
    r: f64,
}

/// One skeleton segment's piece: the directions from each end's centre to the
/// piece's corners on the left and right, as unit vectors (the same at both
/// ends), and its four corners.
#[derive(Clone, Copy, Debug)]
struct Piece {
    /// unit tangent
    t: Vec2,
    /// how far the sides lean back from the perpendicular, in radians: the
    /// left corner direction is the tangent turned by a quarter turn plus
    /// this, the right by as much the other way
    tilt: f64,
    /// one end's disc holds the other's: the piece is that disc alone, and
    /// its sides have no length
    swallowed: bool,
    left: Vec2,
    right: Vec2,
    /// corners: left at the start and end, right at the start and end
    la: Point,
    lb: Point,
    ra: Point,
    rb: Point,
    a: Point,
    b: Point,
}

/// The outline of the variable-width stroke of `d`, as path data to fill
/// **nonzero**: one closed contour per subpath.
///
/// `widths` are full stroke widths, one per anchor of `d` in order (the
/// point each subpath starts at, then the end of every segment; a closing
/// segment returns to an anchor already counted). The width runs linearly in
/// arc length between anchors. A list shorter than the anchors repeats its
/// last value, so one value is a constant width; negative widths are zero.
///
/// `None` when `d` does not parse, holds nothing to stroke, or is not finite;
/// `Some("")` when the stroke covers nothing.
pub fn vstroke_svg_path(
    d: &str,
    widths: &[f64],
    style: VStrokeStyle,
    tolerance: f64,
) -> Option<String> {
    contour_of(&Skeleton::parse(d)?, widths, style, tolerance)
}

/// The outline of the variable-width stroke of a polyline, as a path to fill
/// **nonzero**: one closed contour, its arcs as cubic Béziers within
/// `tolerance`. The same stroke as [`vstroke_svg_path`] draws, for a caller
/// that holds points and wants geometry: nothing is written as text or read
/// back, and coordinates are not rounded.
///
/// `widths` are full stroke widths, one per point; a list shorter than the
/// points repeats its last value, and negative widths are zero. A `closed`
/// polyline runs on from its last point to its first.
///
/// `None` when there is nothing to stroke or the input is not finite; an
/// empty path when the stroke covers nothing.
pub fn vstroke_polyline(
    points: &[Point],
    widths: &[f64],
    closed: bool,
    style: VStrokeStyle,
    tolerance: f64,
) -> Option<BezPath> {
    let finite = |v: &f64| v.is_finite();
    if points.is_empty()
        || points.len() > MAX_VERTICES
        || widths.is_empty()
        || !widths.iter().all(finite)
        || !points.iter().all(|p| p.x.is_finite() && p.y.is_finite())
    {
        return None;
    }
    let tolerance = if tolerance.is_finite() && tolerance > 0.0 {
        tolerance
    } else {
        0.1
    };
    let mut verts: Vec<Vertex> = points
        .iter()
        .enumerate()
        .map(|(i, &p)| Vertex {
            p,
            r: widths[i.min(widths.len() - 1)].max(0.0) * 0.5,
        })
        .collect();
    dedup(&mut verts, closed);
    let mut out = Writer::geometry(tolerance);
    outline(&verts, closed && verts.len() > 1, style, &mut out);
    out.ok.then(|| out.path.unwrap_or_default())
}

/// [`vstroke_svg_path`] of a skeleton already read.
fn contour_of(
    skeleton: &Skeleton,
    widths: &[f64],
    style: VStrokeStyle,
    tolerance: f64,
) -> Option<String> {
    let path = &skeleton.path;
    if widths.is_empty() || !widths.iter().all(|w| w.is_finite()) {
        return None;
    }
    let tolerance = if tolerance.is_finite() && tolerance > 0.0 {
        tolerance
    } else {
        0.1
    };
    // Precision is relative in the end: a drawing a billion units across is
    // not flattened to a fortieth of a unit, which would be millions of
    // points for nothing a renderer could show.
    let tolerance = tolerance.max(extent(path, widths) * 8e-7);
    let subpaths = skeletons(skeleton, widths, tolerance * 0.25)?;
    if subpaths.is_empty() {
        return None;
    }
    let mut out = Writer::new(tolerance);
    for (verts, closed) in &subpaths {
        outline(verts, *closed, style, &mut out);
    }
    out.finish()
}

/// The same stroke as [`vstroke_svg_path`], as a **clean outline** a person
/// can edit: the contour's overlaps resolved into simple loops (outer
/// boundaries and holes winding oppositely, so it fills alike under either
/// rule) and its smooth runs refit to cubic Béziers, corners kept sharp. What
/// *convert to path* writes; the render does not need it.
///
/// Within `tolerance` of the stroke rather than exact — the side of a stroke
/// along a curve is no Bézier to begin with. `None` and `Some("")` as there.
pub fn vstroke_outline_svg_path(
    d: &str,
    widths: &[f64],
    style: VStrokeStyle,
    tolerance: f64,
) -> Option<String> {
    use crate::boolean::{boolean_svg_paths, BoolOp, BoolOperand};
    let tolerance = if tolerance.is_finite() && tolerance > 0.0 {
        tolerance
    } else {
        0.1
    };
    // Worked in a frame of its own: moved to the origin and scaled so that the
    // tolerance is a tenth of a unit. The union and the refit compare
    // neighbouring points and carry thresholds of their own; far from the
    // origin, or at a scale of millions, those stop meaning anything (the
    // refit then overshoots, or does not finish).
    let mut skeleton = Skeleton::parse(d)?;
    let asked = tolerance.max(extent(&skeleton.path, widths) * 8e-6);
    let scale = 0.1 / asked;
    let home = {
        use kurbo::Shape;
        let bb = skeleton.path.bounding_box();
        if !bb.is_finite() || !scale.is_finite() || scale <= 0.0 {
            return None;
        }
        Vec2::new(bb.x0, bb.y0)
    };
    skeleton
        .path
        .apply_affine(kurbo::Affine::scale(scale) * kurbo::Affine::translate(-home));
    let widths: Vec<f64> = widths.iter().map(|w| w * scale).collect();
    // The union's work grows with how many times the contour crosses itself:
    // about its segments, once its arcs are flattened, times how deep the
    // pieces lie over one another. A wide stroke on a finely flattened curve
    // is thousands of pieces all overlapping, so past a budget the outline is
    // taken more coarsely — it is one fat shape there, with little for the
    // extra points to say.
    let mut tolerance = 0.1;
    let mut contour = None;
    for _ in 0..24 {
        let subpaths = skeletons(&skeleton, &widths, tolerance * 0.25 * 0.25)?;
        let candidate = contour_of(&skeleton, &widths, style, tolerance * 0.25)?;
        if candidate.is_empty() {
            return Some(candidate);
        }
        let mut segments = 0usize;
        kurbo::flatten(
            BezPath::from_svg(&candidate).ok()?,
            tolerance * 0.25,
            |_| segments += 1,
        );
        if segments as f64 * overlap_depth(&subpaths) <= UNION_BUDGET {
            contour = Some(candidate);
            break;
        }
        tolerance *= 2.0;
    }
    // a quarter of the tolerance each: the contour, its union, straightening
    // the sides, and the refit
    let contour = contour?;
    let operand = BoolOperand {
        paths: vec![&contour],
        even_odd: false,
    };
    // a contour with no area to it — a stroke thinner than the output's
    // precision — is a stroke that covers nothing
    let Some(simple) = boolean_svg_paths(&[operand], BoolOp::Union, tolerance * 0.25) else {
        return Some(String::new());
    };
    if simple.is_empty() {
        return Some(simple);
    }
    let polygons = straightened(&BezPath::from_svg(&simple).ok()?, tolerance * 0.25);
    if polygons.elements().is_empty() {
        return Some(String::new());
    }
    let mut fitted = {
        use kurbo::Shape;
        let poly = polygons.bounding_box();
        // A stroke only a few tolerances across has no curves worth fitting,
        // and features below the tolerance are where the fit does not finish.
        if poly.width().max(poly.height()) < tolerance * 20.0 {
            polygons
        } else {
            let fitted = fit_polygons(&polygons, tolerance * 0.25);
            // a fit is only taken if it stays where the polygons are
            let within = poly.inflate(tolerance, tolerance);
            let fit = fitted.bounding_box();
            if fit.is_finite() && fit.union(within) == within {
                fitted
            } else {
                polygons
            }
        }
    };
    fitted.apply_affine(kurbo::Affine::translate(home) * kurbo::Affine::scale(1.0 / scale));
    if !fitted.elements().iter().all(|el| match *el {
        PathEl::MoveTo(p) | PathEl::LineTo(p) => p.is_finite(),
        PathEl::QuadTo(a, p) => a.is_finite() && p.is_finite(),
        PathEl::CurveTo(a, b, p) => a.is_finite() && b.is_finite() && p.is_finite(),
        PathEl::ClosePath => true,
    }) {
        return None;
    }
    // (the serializer answers `None` for a path that rounds away to nothing)
    Some(crate::warp::serialize_compact(&fitted, asked).unwrap_or_default())
}

/// A turn sharper than this, in radians, is a corner the fit keeps (about
/// 14°, as the warp bake's refit); gentler ones are a curve's flattening.
const CORNER: f64 = 0.25;

/// `path`'s polygons with every smooth run of vertices refit to cubic
/// Béziers within `tolerance` of them, corners and straight sides kept.
///
/// A least-squares fit of its own (Schneider's, from *Graphics Gems*) and not
/// kurbo's simplify, which the warp bake uses: at the level that fits well
/// that one has an `unwrap` that fails on polygons like these and runs that
/// take seconds, and a panic is a trap in the wasm build; at its plain level
/// it leaves a flattened curve as the polyline it was. This one cannot
/// panic, splits at the worst point until it is within tolerance, and is
/// linear in the points but for that splitting.
fn fit_polygons(path: &BezPath, tolerance: f64) -> BezPath {
    let mut out = BezPath::new();
    let mut ring: Vec<Point> = Vec::new();
    let flush = |ring: &mut Vec<Point>, out: &mut BezPath| {
        let pts = std::mem::take(ring);
        if pts.len() >= 3 {
            fit_ring(&pts, tolerance, out);
        }
    };
    for el in path.elements() {
        match *el {
            PathEl::MoveTo(p) => {
                flush(&mut ring, &mut out);
                ring.push(p);
            }
            PathEl::LineTo(p) | PathEl::QuadTo(_, p) | PathEl::CurveTo(_, _, p) => ring.push(p),
            PathEl::ClosePath => flush(&mut ring, &mut out),
        }
    }
    flush(&mut ring, &mut out);
    out
}

/// One closed polygon, refit: cut at its corners into runs, each run a line
/// when it is two points and fitted curves otherwise.
fn fit_ring(pts: &[Point], tolerance: f64, out: &mut BezPath) {
    let n = pts.len();
    let dir = |a: Point, b: Point| {
        let d = b - a;
        let len = d.hypot();
        (len > 0.0).then(|| d / len)
    };
    // A vertex is a corner when it turns sharply, or when it turns at all
    // between sides too long to be a curve's flattening: a flattened curve
    // bows from its chords by about the tolerance, so a turn that would bow
    // many times that is two straight sides meeting at a shallow angle.
    let corner = |i: usize| {
        let (prev, next) = (pts[(i + n - 1) % n], pts[(i + 1) % n]);
        match (dir(prev, pts[i]), dir(pts[i], next)) {
            (Some(a), Some(b)) => {
                let angle = turn(a, b).abs();
                let longer = (pts[i] - prev).hypot().max((next - pts[i]).hypot());
                angle > CORNER || longer * angle / 4.0 > tolerance * 8.0
            }
            _ => true,
        }
    };
    // A side much longer than the steps either side of it is a straight side
    // between two flattened curves — the edge of a taper, say. It stays a
    // line, and the curves beside it leave along it.
    let side = |i: usize| (pts[(i + 1) % n] - pts[i]).hypot();
    let long = |i: usize| side(i) > 4.0 * side((i + n - 1) % n).max(side((i + 1) % n));
    // where runs end: true corners, and both ends of a long side; with the
    // direction a curve arriving there continues in, when it is no corner
    let mut breaks: Vec<(usize, Option<Vec2>)> = Vec::new();
    for i in 0..n {
        let (after, before) = (long(i), long((i + n - 1) % n));
        if corner(i) {
            breaks.push((i, None));
        } else if after {
            breaks.push((i, dir(pts[i], pts[(i + 1) % n])));
        } else if before {
            breaks.push((i, dir(pts[(i + n - 1) % n], pts[i])));
        }
    }
    // the tangent of the polygon through vertex `i`, for a ring with no break
    let through = |i: usize| dir(pts[(i + n - 1) % n], pts[(i + 1) % n]);
    out.move_to(pts[breaks.first().map_or(0, |b| b.0)]);
    let mut run: Vec<Point> = Vec::new();
    // one run of `steps` sides from vertex `from`, leaving along `t1` and
    // arriving along `t2` where those are given
    let mut emit =
        |from: usize, steps: usize, t1: Option<Vec2>, t2: Option<Vec2>, out: &mut BezPath| {
            if steps == 1 {
                out.line_to(pts[(from + 1) % n]);
                return;
            }
            // Evenly enough sampled for a fit to mean something: a curve through
            // sparse points can loop between them unseen.
            let mut lengths: Vec<f64> = (0..steps).map(|k| side((from + k) % n)).collect();
            lengths.sort_by(f64::total_cmp);
            let step = lengths[lengths.len() / 2].max(tolerance) * 3.0;
            run.clear();
            run.push(pts[from]);
            for k in 0..steps {
                let (a, b) = (pts[(from + k) % n], pts[(from + k + 1) % n]);
                let parts = ((b - a).hypot() / step).ceil().clamp(1.0, 64.0) as usize;
                for j in 1..=parts {
                    run.push(a + (b - a) * (j as f64 / parts as f64));
                }
            }
            let last = run.len() - 1;
            let t1 = t1.or_else(|| dir(run[0], run[1]));
            let t2 = t2.map(|t| -t).or_else(|| dir(run[last], run[last - 1]));
            match (t1, t2) {
                (Some(t1), Some(t2)) => fit_run(&run, t1, t2, tolerance, 0, out),
                _ => run[1..].iter().for_each(|p| out.line_to(*p)),
            }
        };
    if breaks.is_empty() {
        emit(0, n, through(0), through(0), out);
    } else {
        for (k, &(from, leave)) in breaks.iter().enumerate() {
            let (to, arrive) = breaks[(k + 1) % breaks.len()];
            let steps = if to > from { to - from } else { to + n - from };
            emit(from, steps, leave, arrive, out);
        }
    }
    out.close_path();
}

/// Fit `pts` (a smooth run, at least two points) with cubics leaving along
/// `t1` and arriving against `t2`, each within `tolerance` of the points:
/// one cubic by least squares, its parameters improved a few times, and split
/// at its worst point when that is not enough.
fn fit_run(pts: &[Point], t1: Vec2, t2: Vec2, tolerance: f64, depth: usize, out: &mut BezPath) {
    let last = pts.len() - 1;
    let chord = (pts[last] - pts[0]).hypot();
    if pts.len() == 2 || chord <= 0.0 && pts.len() < 4 {
        out.curve_to(
            pts[0] + t1 * (chord / 3.0),
            pts[last] + t2 * (chord / 3.0),
            pts[last],
        );
        return;
    }
    // chord-length parameters
    let mut u = vec![0.0f64; pts.len()];
    for i in 1..pts.len() {
        u[i] = u[i - 1] + (pts[i] - pts[i - 1]).hypot();
    }
    let total = u[last];
    if total <= 0.0 {
        out.line_to(pts[last]);
        return;
    }
    u.iter_mut().for_each(|v| *v /= total);

    let cubic = |u: &[f64]| -> [Point; 4] {
        // least squares for the two handle lengths
        let (mut c00, mut c01, mut c11, mut x0, mut x1) = (0.0, 0.0, 0.0, 0.0, 0.0);
        for (p, &t) in pts.iter().zip(u) {
            let s = 1.0 - t;
            let (b0, b1, b2, b3) = (s * s * s, 3.0 * s * s * t, 3.0 * s * t * t, t * t * t);
            let (a1, a2) = (t1 * b1, t2 * b2);
            c00 += a1.dot(a1);
            c01 += a1.dot(a2);
            c11 += a2.dot(a2);
            let rest = p.to_vec2() - pts[0].to_vec2() * (b0 + b1) - pts[last].to_vec2() * (b2 + b3);
            x0 += a1.dot(rest);
            x1 += a2.dot(rest);
        }
        let det = c00 * c11 - c01 * c01;
        let (mut l, mut r) = if det.abs() > 1e-12 * (c00 * c11).abs().max(1e-300) {
            ((x0 * c11 - x1 * c01) / det, (c00 * x1 - c01 * x0) / det)
        } else {
            (0.0, 0.0)
        };
        // a handle that came out backwards or vanishing: a third of the chord
        let floor = chord * 1e-6;
        if !(l.is_finite() && r.is_finite()) || l < floor || r < floor {
            l = chord / 3.0;
            r = chord / 3.0;
        }
        [pts[0], pts[0] + t1 * l, pts[last] + t2 * r, pts[last]]
    };
    let eval = |c: &[Point; 4], t: f64| -> Point {
        let s = 1.0 - t;
        (c[0].to_vec2() * (s * s * s)
            + c[1].to_vec2() * (3.0 * s * s * t)
            + c[2].to_vec2() * (3.0 * s * t * t)
            + c[3].to_vec2() * (t * t * t))
            .to_point()
    };
    // the worst miss, and the point it is at
    let worst = |c: &[Point; 4], u: &[f64]| -> (f64, usize) {
        let mut found = (0.0f64, pts.len() / 2);
        for i in 1..last {
            let miss = (eval(c, u[i]) - pts[i]).hypot();
            if miss > found.0 {
                found = (miss, i);
            }
        }
        found
    };
    let mut c = cubic(&u);
    let (mut miss, mut at) = worst(&c, &u);
    // closer parameters (one Newton step each) while the fit is near enough
    // for that to help
    for _ in 0..4 {
        if miss <= tolerance || miss > tolerance * 16.0 {
            break;
        }
        for i in 1..last {
            let t = u[i];
            let s = 1.0 - t;
            let d1 = (c[1] - c[0]) * (3.0 * s * s)
                + (c[2] - c[1]) * (6.0 * s * t)
                + (c[3] - c[2]) * (3.0 * t * t);
            let d2 = ((c[2] - c[1]) - (c[1] - c[0])) * (6.0 * s)
                + ((c[3] - c[2]) - (c[2] - c[1])) * (6.0 * t);
            let off = eval(&c, t) - pts[i];
            let den = d1.dot(d1) + off.dot(d2);
            if den.abs() > 1e-300 {
                let next = t - off.dot(d1) / den;
                if next.is_finite() {
                    u[i] = next.clamp(0.0, 1.0);
                }
            }
        }
        // parameters must still run forwards for the split below to mean anything
        if u.windows(2).any(|w| w[1] < w[0]) {
            break;
        }
        c = cubic(&u);
        (miss, at) = worst(&c, &u);
    }
    if miss <= tolerance || !miss.is_finite() || depth >= 32 || pts.len() <= 3 {
        if miss.is_finite() && miss <= tolerance {
            out.curve_to(c[1], c[2], c[3]);
        } else {
            // no curve fits: the points themselves
            pts[1..].iter().for_each(|p| out.line_to(*p));
        }
        return;
    }
    // split where it is worst, smooth through the split
    let at = at.clamp(1, last - 1);
    let through = pts[at + 1] - pts[at - 1];
    let len = through.hypot();
    if len <= 0.0 {
        pts[1..].iter().for_each(|p| out.line_to(*p));
        return;
    }
    let t = through / len;
    fit_run(&pts[..=at], t1, -t, tolerance, depth + 1, out);
    fit_run(&pts[at..], t, t2, tolerance, depth + 1, out);
}

/// The most the clean outline's union takes on before it coarsens: flattened
/// segments of the contour times [`overlap_depth`].
const UNION_BUDGET: f64 = 40_000.0;

/// About how deep the pieces of these skeletons lie over one another: their
/// total area over the area of the box they lie in, and at least one.
fn overlap_depth(subpaths: &[(Vec<Vertex>, bool)]) -> f64 {
    let mut covered = 0.0f64;
    let mut bb = kurbo::Rect::new(f64::MAX, f64::MAX, f64::MIN, f64::MIN);
    for (verts, closed) in subpaths {
        let n = verts.len();
        for (i, v) in verts.iter().enumerate() {
            bb = bb.union(kurbo::Rect::from_center_size(v.p, (2.0 * v.r, 2.0 * v.r)));
            covered += PI * v.r * v.r;
            if i + 1 < n || *closed {
                let w = verts[(i + 1) % n];
                covered += (w.p - v.p).hypot() * (v.r + w.r);
            }
        }
    }
    if bb.area() > 0.0 {
        (covered / bb.area()).max(1.0)
    } else {
        1.0
    }
}

/// How large the stroke is, roughly: the skeleton's box plus the widest width.
fn extent(path: &BezPath, widths: &[f64]) -> f64 {
    use kurbo::Shape;
    let bb = path.bounding_box();
    let widest = widths.iter().fold(0.0f64, |m, w| m.max(*w));
    let size = bb.width().hypot(bb.height()) + widest;
    if size.is_finite() {
        size
    } else {
        0.0
    }
}

/// `path`'s polygons without the vertices that lie along a straight side —
/// where the union cut a side at a crossing — so that a straight side is one
/// line to the refit, not a run of points to draw a curve through.
fn straightened(path: &BezPath, eps: f64) -> BezPath {
    let mut out = BezPath::new();
    let mut ring: Vec<Point> = Vec::new();
    let flush = |ring: &mut Vec<Point>, out: &mut BezPath| {
        let mut pts = std::mem::take(ring);
        // drop a vertex while it sits within `eps` of the line through its
        // neighbours, between them
        let mut changed = true;
        while changed && pts.len() > 3 {
            changed = false;
            let mut i = 0;
            while i < pts.len() && pts.len() > 3 {
                let n = pts.len();
                let (a, b, c) = (pts[(i + n - 1) % n], pts[i], pts[(i + 1) % n]);
                let ac = c - a;
                let len = ac.hypot();
                let along = (b - a).dot(ac);
                if len > 0.0
                    && ((b - a).cross(ac) / len).abs() <= eps
                    && along >= 0.0
                    && along <= len * len
                {
                    pts.remove(i);
                    changed = true;
                } else {
                    i += 1;
                }
            }
        }
        // a ring thinner than the tolerance all round is no region, and its
        // near-coincident points are what a curve fit stalls on
        let area: f64 = (0..pts.len())
            .map(|i| pts[i].to_vec2().cross(pts[(i + 1) % pts.len()].to_vec2()))
            .sum::<f64>()
            * 0.5;
        if pts.len() >= 3 && area.abs() > eps * eps {
            out.move_to(pts[0]);
            for p in &pts[1..] {
                out.line_to(*p);
            }
            out.close_path();
        }
    };
    for el in path.elements() {
        match *el {
            PathEl::MoveTo(p) => {
                flush(&mut ring, &mut out);
                ring.push(p);
            }
            PathEl::LineTo(p) => ring.push(p),
            PathEl::ClosePath => flush(&mut ring, &mut out),
            // the union writes polygons only
            PathEl::QuadTo(_, p) | PathEl::CurveTo(_, _, p) => ring.push(p),
        }
    }
    flush(&mut ring, &mut out);
    out
}

/// What an element of a skeleton's path is to the width list.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Mark {
    /// Ends at an anchor (or, for a `MoveTo`, is one) and takes a width; a
    /// `ClosePath` carries it too and takes none.
    Anchor,
    /// A cubic inside an arc command, which is one segment however many
    /// cubics it is drawn with.
    Inside,
    /// The `MoveTo` that drawing on after a `Z` implies: the anchor the closed
    /// subpath began at, already counted.
    Resume,
}

/// Path data read into a path together with what each element is to the
/// width list — which kurbo's own reader, splitting an arc into cubics and
/// adding a move after a `Z`, does not say.
struct Skeleton {
    path: BezPath,
    marks: Vec<Mark>,
}

impl Skeleton {
    fn push(&mut self, el: PathEl, mark: Mark) {
        self.path.push(el);
        self.marks.push(mark);
    }

    /// `None` for path data that does not parse; the grammar is SVG's.
    fn parse(d: &str) -> Option<Skeleton> {
        let mut lex = Lexer {
            data: d.as_bytes(),
            ix: 0,
        };
        let mut out = Skeleton {
            path: BezPath::new(),
            marks: Vec::new(),
        };
        let (mut last, mut first) = (Point::ORIGIN, Point::ORIGIN);
        let mut ctrl: Option<Point> = None;
        let mut resume = false;
        let mut cmd = 0u8;
        loop {
            lex.skip_ws();
            let Some(&c) = lex.data.get(lex.ix) else {
                break;
            };
            if c.is_ascii_alphabetic() {
                lex.ix += 1;
                cmd = c;
            } else if cmd == 0 || cmd == b'z' || cmd == b'Z' {
                return None;
            }
            let rel = cmd.is_ascii_lowercase();
            if !matches!(cmd, b'm' | b'M') {
                if out.marks.is_empty() {
                    return None;
                }
                if std::mem::take(&mut resume) && !matches!(cmd, b'z' | b'Z') {
                    out.push(PathEl::MoveTo(first), Mark::Resume);
                }
            }
            let point = |lex: &mut Lexer, last: Point| -> Option<Point> {
                let (x, y) = (lex.number()?, lex.number()?);
                Some(if rel {
                    last + Vec2::new(x, y)
                } else {
                    Point::new(x, y)
                })
            };
            let reflected = match ctrl {
                Some(c) => (2.0 * last.to_vec2() - c.to_vec2()).to_point(),
                None => last,
            };
            match cmd {
                b'm' | b'M' => {
                    resume = false;
                    let p = point(&mut lex, last)?;
                    out.push(PathEl::MoveTo(p), Mark::Anchor);
                    (last, first, ctrl) = (p, p, None);
                    // further pairs are lines
                    cmd = if rel { b'l' } else { b'L' };
                }
                b'l' | b'L' => {
                    let p = point(&mut lex, last)?;
                    out.push(PathEl::LineTo(p), Mark::Anchor);
                    (last, ctrl) = (p, None);
                }
                b'h' | b'H' => {
                    let x = lex.number()?;
                    let p = Point::new(if rel { last.x + x } else { x }, last.y);
                    out.push(PathEl::LineTo(p), Mark::Anchor);
                    (last, ctrl) = (p, None);
                }
                b'v' | b'V' => {
                    let y = lex.number()?;
                    let p = Point::new(last.x, if rel { last.y + y } else { y });
                    out.push(PathEl::LineTo(p), Mark::Anchor);
                    (last, ctrl) = (p, None);
                }
                b'q' | b'Q' | b't' | b'T' => {
                    let p1 = if matches!(cmd, b'q' | b'Q') {
                        point(&mut lex, last)?
                    } else {
                        reflected
                    };
                    let p = point(&mut lex, last)?;
                    out.push(PathEl::QuadTo(p1, p), Mark::Anchor);
                    (last, ctrl) = (p, Some(p1));
                }
                b'c' | b'C' | b's' | b'S' => {
                    let p1 = if matches!(cmd, b'c' | b'C') {
                        point(&mut lex, last)?
                    } else {
                        reflected
                    };
                    let p2 = point(&mut lex, last)?;
                    let p = point(&mut lex, last)?;
                    out.push(PathEl::CurveTo(p1, p2, p), Mark::Anchor);
                    (last, ctrl) = (p, Some(p2));
                }
                b'a' | b'A' => {
                    let radii = Vec2::new(lex.number()?, lex.number()?);
                    let x_rotation = lex.number()?.to_radians();
                    let (large_arc, sweep) = (lex.flag()?, lex.flag()?);
                    let p = point(&mut lex, last)?;
                    let arc = kurbo::Arc::from_svg_arc(&kurbo::SvgArc {
                        from: last,
                        to: p,
                        radii,
                        x_rotation,
                        large_arc,
                        sweep,
                    });
                    let mut cubics: Vec<PathEl> = Vec::new();
                    if let Some(arc) = arc {
                        arc.to_cubic_beziers(0.1, |p1, p2, p3| {
                            cubics.push(PathEl::CurveTo(p1, p2, p3));
                        });
                    }
                    // the last cubic ends where the command says, exactly
                    match cubics.pop() {
                        Some(PathEl::CurveTo(p1, p2, _)) => {
                            for el in cubics {
                                out.push(el, Mark::Inside);
                            }
                            out.push(PathEl::CurveTo(p1, p2, p), Mark::Anchor);
                        }
                        _ => out.push(PathEl::LineTo(p), Mark::Anchor),
                    }
                    (last, ctrl) = (p, None);
                }
                b'z' | b'Z' => {
                    out.push(PathEl::ClosePath, Mark::Anchor);
                    (last, ctrl) = (first, None);
                    resume = true;
                }
                _ => return None,
            }
        }
        Some(out)
    }
}

/// The numbers and flags of SVG path data.
struct Lexer<'a> {
    data: &'a [u8],
    ix: usize,
}

impl Lexer<'_> {
    fn skip_ws(&mut self) {
        while matches!(self.data.get(self.ix), Some(b' ' | 9 | 10 | 12 | 13)) {
            self.ix += 1;
        }
    }

    fn skip_sep(&mut self) {
        self.skip_ws();
        if self.data.get(self.ix) == Some(&b',') {
            self.ix += 1;
        }
    }

    fn digits(&mut self) -> usize {
        let from = self.ix;
        while self.data.get(self.ix).is_some_and(u8::is_ascii_digit) {
            self.ix += 1;
        }
        self.ix - from
    }

    /// A number and the separator after it.
    fn number(&mut self) -> Option<f64> {
        self.skip_ws();
        let start = self.ix;
        if matches!(self.data.get(self.ix), Some(b'-' | b'+')) {
            self.ix += 1;
        }
        let mut mantissa = self.digits();
        if self.data.get(self.ix) == Some(&b'.') {
            self.ix += 1;
            mantissa += self.digits();
        }
        if mantissa == 0 {
            return None;
        }
        if matches!(self.data.get(self.ix), Some(b'e' | b'E')) {
            let back = self.ix;
            self.ix += 1;
            if matches!(self.data.get(self.ix), Some(b'-' | b'+')) {
                self.ix += 1;
            }
            if self.digits() == 0 {
                // not an exponent after all
                self.ix = back;
            }
        }
        let value = std::str::from_utf8(&self.data[start..self.ix])
            .ok()?
            .parse()
            .ok()?;
        self.skip_sep();
        Some(value)
    }

    /// An arc's flag, a single `0` or `1`, and the separator after it.
    fn flag(&mut self) -> Option<bool> {
        self.skip_ws();
        let flag = match self.data.get(self.ix)? {
            b'0' => false,
            b'1' => true,
            _ => return None,
        };
        self.ix += 1;
        self.skip_sep();
        Some(flag)
    }
}

/// Flatten a skeleton into one polyline per subpath, each vertex with its
/// radius, and whether the subpath is closed.
fn skeletons(
    skeleton: &Skeleton,
    widths: &[f64],
    tolerance: f64,
) -> Option<Vec<(Vec<Vertex>, bool)>> {
    let radius = |anchor: usize| widths[anchor.min(widths.len() - 1)].max(0.0) * 0.5;
    let mut out: Vec<(Vec<Vertex>, bool)> = Vec::new();
    // the anchor index the next segment's end takes
    let mut next_anchor = 0usize;
    let mut start: Option<(Point, f64)> = None;
    let mut cur: Option<(Point, f64)> = None;
    let mut verts: Vec<Vertex> = Vec::new();
    let flush = |verts: &mut Vec<Vertex>, closed: bool, out: &mut Vec<(Vec<Vertex>, bool)>| {
        if !verts.is_empty() {
            out.push((std::mem::take(verts), closed));
        }
    };
    // one segment from the current point, ending with radius `rb`: one
    // element, or the several an arc was read as
    let segment = |verts: &mut Vec<Vertex>, from: (Point, f64), els: &[PathEl], rb: f64| -> bool {
        let mut pts: Vec<Point> = Vec::new();
        let run = std::iter::once(PathEl::MoveTo(from.0)).chain(els.iter().copied());
        kurbo::flatten(run, tolerance, |e| match e {
            PathEl::LineTo(p) => pts.push(p),
            PathEl::MoveTo(_) => {}
            _ => {}
        });
        let length: f64 = std::iter::once(from.0)
            .chain(pts.iter().copied())
            .zip(pts.iter().copied())
            .map(|(a, b)| (b - a).hypot())
            .sum();
        let mut s = 0.0;
        let mut prev = from.0;
        let last = pts.len().saturating_sub(1);
        for (i, p) in pts.into_iter().enumerate() {
            if !(p.x.is_finite() && p.y.is_finite()) {
                return false;
            }
            s += (p - prev).hypot();
            prev = p;
            // the end takes its anchor's radius exactly
            let r = if i == last || length <= 0.0 {
                rb
            } else {
                from.1 + (rb - from.1) * (s / length)
            };
            verts.push(Vertex { p, r });
        }
        true
    };
    let elements = skeleton.path.elements();
    // where the segment being gathered began: an arc is several elements
    let mut run = 0usize;
    for (i, el) in elements.iter().enumerate() {
        let mark = skeleton.marks[i];
        if mark == Mark::Inside {
            continue;
        }
        let els = &elements[run..=i];
        run = i + 1;
        match *el {
            // drawing on after a Z: a new subpath from the anchor the closed
            // one began at, with that anchor's width
            PathEl::MoveTo(_) if mark == Mark::Resume => {
                let first = start?;
                verts.push(Vertex {
                    p: first.0,
                    r: first.1,
                });
                cur = Some(first);
            }
            PathEl::MoveTo(p) => {
                flush(&mut verts, false, &mut out);
                if !(p.x.is_finite() && p.y.is_finite()) {
                    return None;
                }
                let r = radius(next_anchor);
                next_anchor += 1;
                verts.push(Vertex { p, r });
                start = Some((p, r));
                cur = start;
            }
            PathEl::LineTo(p) | PathEl::QuadTo(_, p) | PathEl::CurveTo(_, _, p) => {
                let from = cur?;
                let r = radius(next_anchor);
                next_anchor += 1;
                if !segment(&mut verts, from, els, r) {
                    return None;
                }
                cur = Some((p, r));
            }
            PathEl::ClosePath => {
                let (from, first) = (cur?, start?);
                let gap = (from.0 - first.0).hypot();
                if gap > 0.0 && gap <= tolerance && verts.len() > 2 {
                    // the path ends a hair short of where it began: a closing
                    // segment that short has no direction worth a cross-section,
                    // so the two ends share one anchor, half way between them
                    let mid = from.0.midpoint(first.0);
                    let last = verts.len() - 1;
                    verts[0].p = mid;
                    verts[last].p = mid;
                } else if gap > 0.0
                    && !segment(&mut verts, from, &[PathEl::LineTo(first.0)], first.1)
                {
                    return None;
                }
                flush(&mut verts, true, &mut out);
                cur = Some(first);
            }
        }
        if out.iter().map(|(v, _)| v.len()).sum::<usize>() + verts.len() > MAX_VERTICES {
            return None;
        }
    }
    flush(&mut verts, false, &mut out);
    for (verts, closed) in &mut out {
        dedup(verts, *closed);
    }
    Some(out)
}

/// Merge coincident neighbours, keeping the larger radius: a zero-length
/// segment has no direction.
fn dedup(verts: &mut Vec<Vertex>, closed: bool) {
    let mut kept: Vec<Vertex> = Vec::with_capacity(verts.len());
    for v in verts.iter() {
        match kept.last_mut() {
            Some(last) if (v.p - last.p).hypot() <= 1e-12 => last.r = last.r.max(v.r),
            _ => kept.push(*v),
        }
    }
    // a closed subpath's last vertex is its first again
    if closed && kept.len() > 1 {
        let (first, last) = (kept[0], kept[kept.len() - 1]);
        if (first.p - last.p).hypot() <= 1e-12 {
            kept[0].r = first.r.max(last.r);
            kept.pop();
        }
    }
    *verts = kept;
}

fn piece(a: Vertex, b: Vertex, disc: bool) -> Piece {
    let ab = b.p - a.p;
    let len = ab.hypot();
    let t = ab / len;
    let n = Vec2::new(-t.y, t.x);
    // the common tangents of the two discs: leaning back where the radius
    // grows, and pointing straight back once one disc holds the other
    let k = if disc {
        ((b.r - a.r) / len).clamp(-1.0, 1.0)
    } else {
        0.0
    };
    let c = (1.0 - k * k).max(0.0).sqrt();
    let (left, right) = (t * -k + n * c, t * -k - n * c);
    Piece {
        t,
        tilt: k.asin(),
        swallowed: disc && (b.r - a.r).abs() >= len,
        left,
        right,
        la: a.p + left * a.r,
        lb: b.p + left * b.r,
        ra: a.p + right * a.r,
        rb: b.p + right * b.r,
        a: a.p,
        b: b.p,
    }
}

/// Whether `p` is inside the convex quadrilateral `q` (its edge included),
/// whichever way it winds. A quadrilateral with no area holds nothing.
fn in_quad(q: [Point; 4], p: Point) -> bool {
    let mut area = 0.0;
    let (mut pos, mut neg) = (true, true);
    let scale = q
        .iter()
        .map(|v| (*v - q[0]).hypot())
        .fold(0.0f64, f64::max)
        .max(1e-300);
    for i in 0..4 {
        let (a, b) = (q[i], q[(i + 1) % 4]);
        area += a.x * b.y - b.x * a.y;
        let c = (b - a).cross(p - a) / scale;
        pos &= c >= -1e-9 * scale;
        neg &= c <= 1e-9 * scale;
    }
    area.abs() > 1e-12 * scale * scale && (pos || neg)
}

/// The path data being written: coordinates at three decimals, arcs as SVG
/// arcs, an arc too shallow to matter as a line.
struct Writer {
    d: String,
    tolerance: f64,
    ok: bool,
    /// where the last line began, while it can still be taken back
    last_line: Option<usize>,
    /// the contour as geometry in place of text, for [`vstroke_polyline`]
    path: Option<BezPath>,
}

impl Writer {
    fn new(tolerance: f64) -> Self {
        Self {
            d: String::new(),
            tolerance,
            ok: true,
            last_line: None,
            path: None,
        }
    }

    /// A writer that keeps the contour as a path and writes no text.
    fn geometry(tolerance: f64) -> Self {
        Self {
            path: Some(BezPath::new()),
            ..Self::new(tolerance)
        }
    }

    fn num(&mut self, v: f64) {
        if !v.is_finite() {
            self.ok = false;
            return;
        }
        let s = format!("{v:.3}");
        let s = s.trim_end_matches('0').trim_end_matches('.');
        self.d
            .push_str(if s == "-0" || s.is_empty() { "0" } else { s });
    }

    fn point(&mut self, cmd: char, p: Point) {
        if let Some(path) = &mut self.path {
            self.ok &= p.x.is_finite() && p.y.is_finite();
            path.push(if cmd == 'M' {
                PathEl::MoveTo(p)
            } else {
                PathEl::LineTo(p)
            });
            return;
        }
        self.d.push(cmd);
        self.num(p.x);
        self.d.push(' ');
        self.num(p.y);
    }

    fn move_to(&mut self, p: Point) {
        self.last_line = None;
        self.point('M', p);
    }

    fn line_to(&mut self, p: Point) {
        self.last_line = Some(match &self.path {
            Some(path) => path.elements().len(),
            None => self.d.len(),
        });
        self.point('L', p);
    }

    /// Move the end of the line just written to `p`. Returns `false`, having
    /// done nothing, when the last thing written was not a line.
    fn retarget(&mut self, p: Point) -> bool {
        let Some(at) = self.last_line else {
            return false;
        };
        match &mut self.path {
            Some(path) => path.truncate(at),
            None => self.d.truncate(at),
        }
        self.line_to(p);
        true
    }

    fn close(&mut self) {
        self.last_line = None;
        if let Some(path) = &mut self.path {
            path.push(PathEl::ClosePath);
            return;
        }
        self.d.push('Z');
    }

    /// The arc of the circle about `c` with radius `r` from `c + from·r`,
    /// where the walk stands, turning by `sweep` (up to a full turn) in the
    /// direction every loop of the contour winds: decreasing angle. Written
    /// in spans of at most a third of a turn, so no span's two ends can round
    /// to the same point.
    fn arc(&mut self, c: Point, r: f64, from: Vec2, sweep: f64) {
        let spans = (sweep / (TAU / 3.0)).ceil().max(1.0);
        let step = sweep / spans;
        // the gap between a span and its chord
        let flat = r * (1.0 - (step * 0.5).cos()) <= self.tolerance * 0.25;
        let start = from.atan2();
        self.last_line = None;
        for k in 1..=spans as usize {
            let end = c + Vec2::from_angle(start - step * k as f64) * r;
            if flat {
                self.point('L', end);
                continue;
            }
            if let Some(path) = &mut self.path {
                self.ok &= r.is_finite() && end.x.is_finite() && end.y.is_finite();
                let span = kurbo::Arc::new(c, (r, r), start - step * (k - 1) as f64, -step, 0.0);
                span.to_cubic_beziers(self.tolerance * 0.25, |p1, p2, p| {
                    path.push(PathEl::CurveTo(p1, p2, p))
                });
                continue;
            }
            self.d.push('A');
            self.num(r);
            self.d.push(' ');
            self.num(r);
            self.d.push_str(" 0 0 0 ");
            self.num(end.x);
            self.d.push(' ');
            self.num(end.y);
        }
    }

    fn finish(self) -> Option<String> {
        self.ok.then_some(self.d)
    }
}

/// The signed angle from `a` round to `b`, in (−π, π].
fn turn(a: Vec2, b: Vec2) -> f64 {
    a.cross(b).atan2(a.dot(b))
}

/// One side of a corner, from the walk's point of view.
struct Corner {
    /// the vertex and its radius
    c: Point,
    r: f64,
    /// directions from the vertex to where the walk arrives and leaves
    from: Vec2,
    to: Vec2,
    /// how far the walk turns round the vertex from the one to the other, in
    /// the direction the contour winds: positive on the outside of a bend,
    /// negative on the inside, where the walk runs backwards
    sweep: f64,
    /// both sides are tangent to the vertex's disc where they meet it
    tangent: bool,
    /// the walk's direction of travel along the side it arrives on and the
    /// side it leaves on (for a miter)
    arrive: Vec2,
    leave: Vec2,
    /// the half of each neighbouring piece on this side, as a quadrilateral:
    /// the one the walk arrives along and the one it leaves along
    before: [Point; 4],
    after: [Point; 4],
}

/// Walk one side of a corner: from `c + from·r`, where the walk stands, to
/// `c + to·r`, enclosing the join piece the right way round.
fn join(corner: &Corner, style: VStrokeStyle, out: &mut Writer) {
    let Corner {
        c,
        r,
        from,
        to,
        sweep,
        ..
    } = *corner;
    let (p, q) = (c + from * r, c + to * r);
    // Too small a step to matter: the walk goes straight on from where it
    // stands. Along a flattened curve that is every vertex, which is what
    // keeps the outline at one point per vertex and side.
    if (p - q).hypot() <= out.tolerance * 0.25 {
        return;
    }
    // A turn so slight that the join's arc is within tolerance of its chord
    // — every vertex of a flattened curve — takes one point for the corner,
    // half-way round, in place of the two. Only where both sides leave the
    // disc along its tangent, so sliding their ends round it moves nothing
    // else; and on the inside of the bend only where each neighbour holds the
    // other's corner, as below.
    let slight = style.join == VJoin::Round
        && sweep.abs() < 1.0
        && r * (1.0 - (sweep * 0.25).cos()) <= out.tolerance * 0.25
        && corner.tangent
        && (sweep > 0.0 || (in_quad(corner.before, q) && in_quad(corner.after, p)));
    if slight && out.retarget(c + (from + to).normalize() * r) {
        return;
    }
    if sweep > 0.0 {
        // the outside of the bend: the join piece, walked forwards
        join_shape(corner, p, q, style, out);
        return;
    }
    // The inside of the bend, where the join piece lies behind the walk. When
    // each neighbour holds the other's corner, the straight step across cuts
    // only through ground both pieces cover.
    if in_quad(corner.before, q) && in_quad(corner.after, p) {
        out.line_to(q);
        return;
    }
    // Otherwise go round it: in to the vertex, out to the far corner, back
    // along the join the way the contour winds, and in and out again.
    out.line_to(c);
    out.line_to(q);
    match style.join {
        VJoin::Round => out.arc(c, r, to, -sweep),
        VJoin::Bevel | VJoin::Miter => out.line_to(p),
    }
    out.line_to(c);
    out.line_to(q);
}

/// The join piece on the outside of a bend, from `p` to `q`.
fn join_shape(corner: &Corner, p: Point, q: Point, style: VStrokeStyle, out: &mut Writer) {
    match style.join {
        VJoin::Round => out.arc(corner.c, corner.r, corner.from, corner.sweep),
        VJoin::Bevel => out.line_to(q),
        VJoin::Miter => {
            // where the two sides meet when carried on: p + s·arrive = q − u·leave
            let (d1, d2) = (corner.arrive, corner.leave);
            let den = d1.cross(d2);
            let pq = q - p;
            if den.abs() > 1e-12 {
                let s = pq.cross(d2) / den;
                let u = d1.cross(pq) / den;
                let tip = p + d1 * s;
                if s >= 0.0
                    && u >= 0.0
                    && (tip - corner.c).hypot() <= style.miter_limit.max(1.0) * corner.r
                {
                    out.line_to(tip);
                }
            }
            out.line_to(q);
        }
    }
}

/// Finish an end of an open subpath: from `c + from·r` round the outside to
/// `c + to·r`, a turn of `sweep`, where `ahead` points away from the stroke.
#[allow(clippy::too_many_arguments)]
fn cap(
    c: Point,
    r: f64,
    from: Vec2,
    to: Vec2,
    sweep: f64,
    ahead: Vec2,
    style: VStrokeStyle,
    out: &mut Writer,
) {
    let q = c + to * r;
    if r <= 0.0 {
        out.line_to(q);
        return;
    }
    match style.cap {
        VCap::Butt => {}
        VCap::Round => {
            out.arc(c, r, from, sweep);
            return;
        }
        VCap::Square => {
            let n = Vec2::new(-ahead.y, ahead.x);
            // the side the walk arrives on first
            let first = if from.dot(n) >= 0.0 { n } else { -n };
            out.line_to(c + (first + ahead) * r);
            out.line_to(c + (ahead - first) * r);
        }
    }
    out.line_to(q);
}

/// A subpath with no length: SVG paints a dot for a round or square cap.
fn dot(v: Vertex, style: VStrokeStyle, out: &mut Writer) {
    if v.r <= 0.0 {
        return;
    }
    let (x, y) = (Vec2::new(1.0, 0.0), Vec2::new(0.0, 1.0));
    match style.cap {
        VCap::Butt => {}
        VCap::Round => {
            out.move_to(v.p + x * v.r);
            out.arc(v.p, v.r, x, TAU);
            out.close();
        }
        VCap::Square => {
            out.move_to(v.p + (x + y) * v.r);
            out.line_to(v.p + (x - y) * v.r);
            out.line_to(v.p - (x + y) * v.r);
            out.line_to(v.p + (y - x) * v.r);
            out.close();
        }
    }
}

/// Write the contour of one subpath.
fn outline(verts: &[Vertex], closed: bool, style: VStrokeStyle, out: &mut Writer) {
    let n = verts.len();
    if n == 0 || verts.iter().all(|v| v.r <= 0.0) {
        return;
    }
    if n == 1 {
        dot(verts[0], style, out);
        return;
    }
    let disc = style.join == VJoin::Round;
    let count = if closed { n } else { n - 1 };
    let pieces: Vec<Piece> = (0..count)
        .map(|i| piece(verts[i], verts[(i + 1) % n], disc))
        .collect();
    // the corner at the end of piece `i`, on the left going forwards
    let left = |i: usize, j: usize| {
        let (a, b) = (&pieces[i], &pieces[j]);
        let v = verts[(i + 1) % n];
        Corner {
            c: v.p,
            r: v.r,
            from: a.left,
            to: b.left,
            sweep: -turn(a.t, b.t) - (b.tilt - a.tilt),
            tangent: disc && !a.swallowed && !b.swallowed,
            arrive: a.lb - a.la,
            leave: b.lb - b.la,
            before: [a.a, a.la, a.lb, a.b],
            after: [b.a, b.la, b.lb, b.b],
        }
    };
    // the corner at the start of piece `j`, on the right going backwards
    let right = |j: usize, i: usize| {
        let (a, b) = (&pieces[j], &pieces[i]);
        let v = verts[j];
        Corner {
            c: v.p,
            r: v.r,
            from: a.right,
            to: b.right,
            // `a` is the later piece: the walk goes backwards
            sweep: turn(b.t, a.t) - (a.tilt - b.tilt),
            tangent: disc && !a.swallowed && !b.swallowed,
            arrive: a.ra - a.rb,
            leave: b.ra - b.rb,
            before: [a.a, a.ra, a.rb, a.b],
            after: [b.a, b.ra, b.rb, b.b],
        }
    };
    if closed {
        // All the way round on the left, across, and all the way back on the
        // right; the closing line undoes the crossing. It undoes it only if
        // the two run along the very same line, so the crossing is made half
        // way along the first piece, between the midpoints of its two sides,
        // where no join can move an end of it. (Crossing at the seam vertex
        // left a sliver unfilled whenever the join there merged its corner.)
        // The seam is then a vertex like any other.
        let first = &pieces[0];
        let (across_l, across_r) = (first.la.midpoint(first.lb), first.ra.midpoint(first.rb));
        out.move_to(across_l);
        for (i, piece) in pieces.iter().enumerate() {
            out.line_to(piece.lb);
            join(&left(i, (i + 1) % count), style, out);
        }
        out.line_to(across_l);
        out.line_to(across_r);
        out.line_to(first.ra);
        for j in (0..count).rev() {
            let k = (j + 1) % count;
            join(&right(k, j), style, out);
            out.line_to(if j > 0 { pieces[j].ra } else { across_r });
        }
    } else {
        out.move_to(pieces[0].la);
        for (i, piece) in pieces.iter().enumerate() {
            out.line_to(piece.lb);
            if i + 1 < count {
                join(&left(i, i + 1), style, out);
            }
        }
        let (first, last) = (&pieces[0], &pieces[count - 1]);
        cap(
            verts[n - 1].p,
            verts[n - 1].r,
            last.left,
            last.right,
            PI + 2.0 * last.tilt,
            last.t,
            style,
            out,
        );
        for j in (0..count).rev() {
            out.line_to(pieces[j].ra);
            if j > 0 {
                join(&right(j, j - 1), style, out);
            }
        }
        cap(
            verts[0].p,
            verts[0].r,
            first.right,
            first.left,
            PI - 2.0 * first.tilt,
            -first.t,
            style,
            out,
        );
    }
    out.close();
}

#[cfg(test)]
mod tests {
    use super::*;
    use kurbo::Shape;

    const ROUND: VStrokeStyle = VStrokeStyle {
        cap: VCap::Round,
        join: VJoin::Round,
        miter_limit: 4.0,
    };

    /// Whether the nonzero fill of `outline` holds `p`.
    fn filled(outline: &BezPath, p: Point) -> bool {
        outline.winding(p) != 0
    }

    /// Distance from `p` to the capsule between two discs, negative inside
    /// (the uneven capsule of vstroke's `signed_distance`).
    fn capsule(p: Point, a: Vertex, b: Vertex) -> f64 {
        let ab = b.p - a.p;
        let h = ab.hypot2();
        let k = a.r - b.r;
        if h <= k * k {
            return if a.r >= b.r {
                (p - a.p).hypot() - a.r
            } else {
                (p - b.p).hypot() - b.r
            };
        }
        let q = p - a.p;
        let (qx, qy) = ((q.cross(ab) / h).abs(), q.dot(ab) / h);
        let (cx, cy) = ((h - k * k).sqrt(), k);
        let (along, across, n) = (cx * qy - cy * qx, cx * qx + cy * qy, qx * qx + qy * qy);
        if along < 0.0 {
            (h * n).sqrt() - a.r
        } else if along > cx {
            (h * (n + 1.0 - 2.0 * qy)).sqrt() - b.r
        } else {
            across - a.r
        }
    }

    /// The exact signed distance to a disc stroke: the nearest capsule's.
    fn disc_distance(verts: &[Vertex], closed: bool, p: Point) -> f64 {
        let n = verts.len();
        let count = if closed { n } else { n - 1 };
        (0..count)
            .map(|i| capsule(p, verts[i], verts[(i + 1) % n]))
            .fold(f64::INFINITY, f64::min)
    }

    /// A tiny deterministic generator, so a failure names its case.
    struct Rng(u64);
    impl Rng {
        fn next(&mut self) -> f64 {
            self.0 ^= self.0 << 13;
            self.0 ^= self.0 >> 7;
            self.0 ^= self.0 << 17;
            (self.0 >> 11) as f64 / (1u64 << 53) as f64
        }
    }

    /// The round outline of a polyline must fill exactly the points within
    /// its radius: checked against the signed distance on a grid.
    fn check_disc(d: &str, widths: &[f64], label: &str) {
        let tolerance = 0.02;
        let out = vstroke_svg_path(d, widths, ROUND, tolerance).unwrap();
        let outline = BezPath::from_svg(&out).unwrap_or_else(|e| panic!("{label}: {e}: {out}"));
        assert_eq!(
            out.matches('M').count(),
            out.matches('Z').count(),
            "{label}: {out}"
        );
        let subpaths = skeletons(&Skeleton::parse(d).unwrap(), widths, tolerance * 0.25).unwrap();
        let bb = outline.bounding_box().inflate(3.0, 3.0);
        let steps = 48;
        for iy in 0..=steps {
            for ix in 0..=steps {
                // off the lattice the test paths sit on: a sample exactly on
                // an edge of the contour has no winding to read
                let p = Point::new(
                    bb.x0 + bb.width() * ix as f64 / steps as f64 + 0.001_234_5,
                    bb.y0 + bb.height() * iy as f64 / steps as f64 + 0.000_987_6,
                );
                let dist = subpaths
                    .iter()
                    .map(|(v, closed)| disc_distance(v, *closed, p))
                    .fold(f64::INFINITY, f64::min);
                // leave the boundary itself to rounding and arc tolerance
                if dist.abs() < 0.05 {
                    continue;
                }
                assert_eq!(
                    filled(&outline, p),
                    dist < 0.0,
                    "{label}: at {p:?}, distance {dist}\n{d}\n{widths:?}\n{out}"
                );
            }
        }
    }

    #[test]
    fn a_polyline_given_as_points_fills_exactly_its_discs() {
        let mut rng = Rng(0x51ed_270b_7f4a_7c15);
        for case in 0..60 {
            let n = 2 + (rng.next() * 9.0) as usize;
            let points: Vec<Point> = (0..n)
                .map(|_| Point::new(rng.next() * 60.0, rng.next() * 60.0))
                .collect();
            let widths: Vec<f64> = (0..n).map(|_| 0.5 + rng.next() * 14.0).collect();
            let closed = case % 3 == 0 && n > 2;
            let outline = vstroke_polyline(&points, &widths, closed, ROUND, 0.02).unwrap();
            let verts: Vec<Vertex> = points
                .iter()
                .zip(&widths)
                .map(|(&p, &w)| Vertex { p, r: w * 0.5 })
                .collect();
            let bb = outline.bounding_box().inflate(3.0, 3.0);
            for iy in 0..=40 {
                for ix in 0..=40 {
                    let p = Point::new(
                        bb.x0 + bb.width() * ix as f64 / 40.0 + 0.001_234_5,
                        bb.y0 + bb.height() * iy as f64 / 40.0 + 0.000_987_6,
                    );
                    let dist = disc_distance(&verts, closed, p);
                    if dist.abs() < 0.05 {
                        continue;
                    }
                    assert_eq!(
                        filled(&outline, p),
                        dist < 0.0,
                        "case {case} at {p:?}, distance {dist}"
                    );
                }
            }
        }
        // one point is a dot, and nothing to stroke is declined
        let dot = vstroke_polyline(&[Point::new(3.0, 4.0)], &[5.0], false, ROUND, 0.02).unwrap();
        assert!(filled(&dot, Point::new(4.0, 5.0)) && !filled(&dot, Point::new(6.0, 7.0)));
        assert!(vstroke_polyline(&[], &[1.0], false, ROUND, 0.1).is_none());
        assert!(
            vstroke_polyline(&[Point::new(f64::NAN, 0.0)], &[1.0], false, ROUND, 0.1).is_none()
        );
    }

    #[test]
    fn a_straight_taper_is_the_hull_of_its_two_discs() {
        let out = vstroke_svg_path("M0 0L100 0", &[20.0, 4.0], ROUND, 0.1).unwrap();
        assert_eq!(out.matches('M').count(), 1, "{out}");
        assert!(out.ends_with('Z') && out.contains('A'), "{out}");
        check_disc("M0 0L100 0", &[20.0, 4.0], "taper");
        check_disc("M0 0L100 0", &[4.0, 20.0], "flare");
        check_disc("M0 0L100 0", &[10.0], "constant");
        check_disc("M0 0L100 0", &[30.0, 0.0], "to a point");
    }

    #[test]
    fn a_width_growing_faster_than_the_path_is_the_larger_disc() {
        check_disc("M0 0L5 0", &[2.0, 60.0], "swallowed start");
        check_disc("M0 0L5 0L10 0", &[2.0, 60.0, 2.0], "swallowed both");
        check_disc("M0 0L3 0L6 4L9 0", &[40.0, 1.0, 40.0, 1.0], "blob");
    }

    #[test]
    fn bends_tighter_than_the_stroke_do_not_fold() {
        // a hairpin, a cusp, a spiral into its own stroke, a self-crossing
        check_disc("M0 0L60 0L0 6", &[20.0, 30.0, 20.0], "hairpin");
        check_disc("M0 0C100 100 0 100 100 0", &[30.0, 30.0], "cusp cubic");
        check_disc(
            "M0 0C40 0 40 30 20 30C5 30 5 12 20 12C28 12 28 22 20 22",
            &[4.0, 14.0, 26.0, 8.0],
            "spiral",
        );
        check_disc("M0 0L80 60L80 0L0 60", &[12.0, 24.0, 6.0, 18.0], "crossing");
        check_disc(
            "M0 0L40 0L40 0L80 0",
            &[8.0, 30.0, 30.0, 8.0],
            "repeat point",
        );
    }

    #[test]
    fn a_closed_path_is_one_contour_with_its_hole() {
        let d = "M0 0L100 0L100 80L0 80Z";
        let out = vstroke_svg_path(d, &[6.0, 20.0, 6.0, 20.0], ROUND, 0.1).unwrap();
        assert_eq!(out.matches('M').count(), 1, "{out}");
        check_disc(d, &[6.0, 20.0, 6.0, 20.0], "ring");
        let outline = BezPath::from_svg(&out).unwrap();
        assert!(!filled(&outline, Point::new(50.0, 40.0)), "the hole: {out}");
        // closed by a curve back to the start, and a second subpath after it
        check_disc(
            "M0 0C40 -40 80 40 60 60C40 80 -20 40 0 0ZM150 0L200 30",
            &[10.0, 24.0, 10.0, 6.0, 16.0],
            "closed curve and a tail",
        );
    }

    #[test]
    fn random_strokes_fill_exactly_their_discs() {
        let mut rng = Rng(0x9E37_79B9_7F4A_7C15);
        for case in 0..150 {
            let n = 2 + (rng.next() * 7.0) as usize;
            let scale = 5.0 + rng.next() * 120.0;
            let mut d = String::new();
            let mut widths = Vec::new();
            for i in 0..n {
                let (x, y) = (rng.next() * scale, rng.next() * scale);
                d.push_str(&format!("{}{x:.2} {y:.2}", if i == 0 { 'M' } else { 'L' }));
                widths.push((rng.next() * rng.next() * scale * 0.8 * 100.0).round() / 100.0);
            }
            if case % 4 == 0 && n > 2 {
                d.push('Z');
            }
            check_disc(&d, &widths, &format!("case {case}"));
        }
    }

    #[test]
    fn random_curves_fill_exactly_their_discs() {
        let mut rng = Rng(0xD1B5_4A32_D192_ED03);
        for case in 0..40 {
            let scale = 20.0 + rng.next() * 100.0;
            let mut d = format!("M{:.2} {:.2}", rng.next() * scale, rng.next() * scale);
            let mut widths = vec![rng.next() * scale * 0.4];
            for _ in 0..1 + (rng.next() * 3.0) as usize {
                let mut c = || format!("{:.2} {:.2}", rng.next() * scale, rng.next() * scale);
                d.push_str(&format!("C{} {} {}", c(), c(), c()));
                widths.push(rng.next() * scale * 0.4);
            }
            check_disc(&d, &widths, &format!("curve {case}"));
        }
    }

    /// The butt footprint's region, by definition: any segment's trapezoid,
    /// or (for a miter that fits or a bevel) the join on the outside.
    fn in_trapezoids(verts: &[Vertex], p: Point) -> bool {
        (0..verts.len() - 1).any(|i| {
            let s = piece(verts[i], verts[i + 1], false);
            in_quad([s.la, s.lb, s.rb, s.ra], p)
        })
    }

    #[test]
    fn butt_strokes_are_their_trapezoids_and_joins() {
        let style = |cap, join| VStrokeStyle {
            cap,
            join,
            miter_limit: 4.0,
        };
        let d = "M0 0L100 0L100 80";
        let widths = [10.0, 30.0, 6.0];
        let verts = skeletons(&Skeleton::parse(d).unwrap(), &widths, 0.01)
            .unwrap()
            .remove(0)
            .0;
        let bevel = vstroke_svg_path(d, &widths, style(VCap::Butt, VJoin::Bevel), 0.1).unwrap();
        let miter = vstroke_svg_path(d, &widths, style(VCap::Butt, VJoin::Miter), 0.1).unwrap();
        let square = vstroke_svg_path(d, &widths, style(VCap::Square, VJoin::Bevel), 0.1).unwrap();
        assert!(!bevel.contains('A') && !miter.contains('A'), "{bevel}");
        let (bevel, miter, square) = (
            BezPath::from_svg(&bevel).unwrap(),
            BezPath::from_svg(&miter).unwrap(),
            BezPath::from_svg(&square).unwrap(),
        );
        // every point of every trapezoid is filled, in each style
        let mut rng = Rng(7);
        for _ in 0..4000 {
            let p = Point::new(-30.0 + rng.next() * 170.0, -30.0 + rng.next() * 140.0);
            if in_trapezoids(&verts, p) {
                assert!(
                    filled(&bevel, p) && filled(&miter, p) && filled(&square, p),
                    "{p:?}"
                );
            }
        }
        // the corner's outside: the bevel cuts it, the miter reaches the tip
        let tip = Point::new(113.0, -13.0);
        assert!(!filled(&bevel, tip) && filled(&miter, tip));
        let cut = Point::new(104.0, -4.0);
        assert!(filled(&bevel, cut), "inside the bevel triangle");
        // butt caps stop at the ends; square caps run on by the half width
        assert!(!filled(&bevel, Point::new(-2.0, 0.0)));
        assert!(filled(&square, Point::new(-4.0, 0.0)) && !filled(&square, Point::new(-6.0, 0.0)));
        assert!(
            filled(&square, Point::new(100.0, 82.0)) && !filled(&bevel, Point::new(100.0, 82.0))
        );
        // past the limit a miter falls back to the bevel
        let sharp = "M0 0L100 0L0 10";
        let limited = vstroke_svg_path(sharp, &[10.0], style(VCap::Butt, VJoin::Miter), 0.1);
        let bevelled = vstroke_svg_path(sharp, &[10.0], style(VCap::Butt, VJoin::Bevel), 0.1);
        assert_eq!(limited, bevelled);
    }

    #[test]
    fn widths_pair_with_anchors_and_the_last_one_repeats() {
        // three anchors: the middle of a curve is not one
        let d = "M0 0C30 0 60 0 100 0L200 0";
        let out = vstroke_svg_path(d, &[2.0, 40.0, 2.0], ROUND, 0.02).unwrap();
        let outline = BezPath::from_svg(&out).unwrap();
        assert!(filled(&outline, Point::new(100.0, 19.0)), "{out}");
        assert!(
            !filled(&outline, Point::new(50.0, 14.0)),
            "linear, not early"
        );
        assert!(filled(&outline, Point::new(50.0, 9.0)));
        // a short list repeats its last width
        let short = vstroke_svg_path(d, &[2.0, 40.0], ROUND, 0.02).unwrap();
        let outline = BezPath::from_svg(&short).unwrap();
        assert!(filled(&outline, Point::new(190.0, 19.0)), "{short}");
        // negative widths are no width
        assert_eq!(
            vstroke_svg_path("M0 0L10 0", &[-4.0, -1.0], ROUND, 0.1).as_deref(),
            Some("")
        );
    }

    #[test]
    fn the_clean_outline_is_simple_curved_and_the_same_region() {
        let cases: [(&str, &[f64], VStrokeStyle); 4] = [
            ("M0 0C40 -60 80 60 140 0", &[4.0, 36.0], ROUND),
            // crosses itself: an outer loop and a hole
            ("M0 0L80 60L80 0L0 60", &[12.0, 24.0, 6.0, 18.0], ROUND),
            ("M0 0L100 0L100 80L0 80Z", &[6.0, 20.0, 6.0, 20.0], ROUND),
            (
                "M0 0L100 0L100 80",
                &[10.0, 30.0, 6.0],
                VStrokeStyle::default(),
            ),
        ];
        for (d, widths, style) in cases {
            let tolerance = 0.1;
            let raw =
                BezPath::from_svg(&vstroke_svg_path(d, widths, style, 0.02).unwrap()).unwrap();
            let clean = vstroke_outline_svg_path(d, widths, style, tolerance).unwrap();
            let outline = BezPath::from_svg(&clean).unwrap_or_else(|e| panic!("{e}: {clean}"));
            // every loop closed, and no arcs or self-overlap left: each point
            // is wound at most once
            assert_eq!(
                clean.matches(['M', 'm']).count(),
                clean.matches(['Z', 'z']).count(),
                "{clean}"
            );
            let bb = raw.bounding_box().inflate(2.0, 2.0);
            let mut differ = 0;
            for iy in 0..=60 {
                for ix in 0..=60 {
                    let p = Point::new(
                        bb.x0 + bb.width() * ix as f64 / 60.0 + 0.001_234_5,
                        bb.y0 + bb.height() * iy as f64 / 60.0 + 0.000_987_6,
                    );
                    let w = outline.winding(p);
                    assert!(w.abs() <= 1, "{d}: wound {w} at {p:?}: {clean}");
                    differ += usize::from((w != 0) != (raw.winding(p) != 0));
                }
            }
            // the same region, but for the samples within tolerance of its edge
            assert!(differ <= 12, "{d}: {differ} samples differ: {clean}");
        }
        // a curved stroke comes back as curves, shorter than its flattening
        let d = "M0 0C40 -60 80 60 140 0";
        let clean = vstroke_outline_svg_path(d, &[4.0, 36.0], ROUND, 0.1).unwrap();
        let raw = vstroke_svg_path(d, &[4.0, 36.0], ROUND, 0.1).unwrap();
        let curves = BezPath::from_svg(&clean)
            .unwrap()
            .elements()
            .iter()
            .filter(|el| matches!(el, PathEl::CurveTo(..)))
            .count();
        assert!((4..40).contains(&curves), "{curves}: {clean}");
        assert!(clean.len() < raw.len(), "{} vs {}", clean.len(), raw.len());
        // the self-crossing stroke has its hole as a loop of its own
        let crossing =
            vstroke_outline_svg_path("M0 0L80 60L80 0L0 60", &[12.0, 24.0, 6.0, 18.0], ROUND, 0.1)
                .unwrap();
        assert_eq!(crossing.matches(['M', 'm']).count(), 2, "{crossing}");
        assert_eq!(
            vstroke_outline_svg_path("M0 0L9 0", &[-1.0], ROUND, 0.1).as_deref(),
            Some("")
        );
    }

    #[test]
    fn dots_and_degenerate_input() {
        let round = vstroke_svg_path("M5 5", &[8.0], ROUND, 0.1).unwrap();
        let outline = BezPath::from_svg(&round).unwrap();
        assert!(filled(&outline, Point::new(8.0, 5.0)) && !filled(&outline, Point::new(9.5, 5.0)));
        let butt = vstroke_svg_path("M5 5", &[8.0], VStrokeStyle::default(), 0.1);
        assert_eq!(butt.as_deref(), Some(""));
        assert_eq!(vstroke_svg_path("not a path", &[1.0], ROUND, 0.1), None);
        assert_eq!(vstroke_svg_path("M0 0L1 1", &[], ROUND, 0.1), None);
        assert_eq!(vstroke_svg_path("M0 0L1 1", &[f64::NAN], ROUND, 0.1), None);
        assert_eq!(vstroke_svg_path("", &[1.0], ROUND, 0.1), None);
    }

    #[test]
    fn widths_run_on_across_subpaths_and_a_closing_segment_takes_none() {
        // the second subpath starts at the third width
        let out =
            vstroke_svg_path("M0 0L10 0M0 50L10 50", &[2.0, 2.0, 20.0, 20.0], ROUND, 0.02).unwrap();
        assert_eq!(out.matches('M').count(), 2, "{out}");
        let outline = BezPath::from_svg(&out).unwrap();
        assert!(!filled(&outline, Point::new(5.0, 4.0)) && filled(&outline, Point::new(5.0, 58.0)));
        // three anchors and a Z: the seam is the first anchor again, width 4
        let d = "M0 0L100 0L100 80Z";
        let out = vstroke_svg_path(d, &[4.0, 4.0, 30.0, 99.0], ROUND, 0.02).unwrap();
        let outline = BezPath::from_svg(&out).unwrap();
        assert!(filled(&outline, Point::new(100.0, 92.0)), "{out}");
        assert!(
            !filled(&outline, Point::new(-4.0, 0.0)),
            "the extra width is ignored: {out}"
        );
        check_disc(d, &[4.0, 4.0, 30.0], "seam");
        // a path that returns to its start without Z is open: two caps there
        check_disc(
            "M0 0L100 0L100 80L0 0",
            &[4.0, 4.0, 30.0, 16.0],
            "open return",
        );
    }

    /// The radius the skeleton of `d` carries at `p`, a point one of its
    /// vertices sits on.
    fn radius_at(d: &str, widths: &[f64], p: (f64, f64)) -> Vec<f64> {
        skeletons(&Skeleton::parse(d).unwrap(), widths, 0.01)
            .unwrap()
            .iter()
            .flat_map(|(verts, _)| verts.iter())
            .filter(|v| (v.p - Point::new(p.0, p.1)).hypot() < 1e-9)
            .map(|v| v.r)
            .collect()
    }

    #[test]
    fn an_arc_command_is_one_segment_and_takes_one_width() {
        // a half circle, which is drawn with more than one cubic
        let d = "M0 0A50 50 0 0 1 100 0L200 0";
        let widths = [2.0, 10.0, 40.0];
        assert_eq!(radius_at(d, &widths, (0.0, 0.0)), [1.0]);
        assert_eq!(radius_at(d, &widths, (100.0, 0.0)), [5.0]);
        assert_eq!(radius_at(d, &widths, (200.0, 0.0)), [20.0]);
        // and the width runs evenly along the whole arc: half way round, at
        // the top, it is half way between the two
        let (verts, _) = &skeletons(&Skeleton::parse(d).unwrap(), &widths, 0.001).unwrap()[0];
        let top = verts.iter().min_by(|a, b| a.p.y.total_cmp(&b.p.y)).unwrap();
        assert!(
            (top.p.y + 50.0).abs() < 0.01 && (top.r - 3.0).abs() < 0.01,
            "{top:?}"
        );
        // several arcs under one letter, flags run together, relative
        let d = "M0 0a50 50 0 0150 50 50 50 0 01-50 50l-30 0";
        assert_eq!(radius_at(d, &[2.0, 8.0, 20.0, 4.0], (50.0, 50.0)), [4.0]);
        assert_eq!(radius_at(d, &[2.0, 8.0, 20.0, 4.0], (0.0, 100.0)), [10.0]);
        assert_eq!(radius_at(d, &[2.0, 8.0, 20.0, 4.0], (-30.0, 100.0)), [2.0]);
    }

    #[test]
    fn drawing_on_after_a_close_starts_from_the_counted_anchor() {
        // the line after Z leaves the first anchor with its width and takes
        // the next width for its own end
        let d = "M0 0L40 0L40 40ZL-40 -40";
        let widths = [6.0, 10.0, 14.0, 30.0];
        assert_eq!(radius_at(d, &widths, (-40.0, -40.0)), [15.0]);
        assert_eq!(radius_at(d, &widths, (0.0, 0.0)), [3.0, 3.0]);
        // a closed subpath leaves nothing behind for the next one: no stray
        // dot at its start, which a square cap would draw as a square
        let d = "M0 0L40 0L40 40ZM100 0L140 0";
        let subpaths = skeletons(&Skeleton::parse(d).unwrap(), &[4.0], 0.01).unwrap();
        assert_eq!(subpaths.len(), 2);
        assert!(subpaths.iter().all(|(v, _)| v.len() > 1));
    }

    #[test]
    fn the_reader_takes_what_svg_path_data_allows() {
        for d in [
            "M0,0 10,0 10,10",
            "M0 0l1e1.5.5-3",
            "M 0 0 C 1 2 3 4 5 6 S 7 8 9 10 Q 1 1 2 2 T 3 3 H 4 V 5 Z",
            "m1 1zm2 2z",
        ] {
            let ours = Skeleton::parse(d).unwrap_or_else(|| panic!("{d}"));
            assert_eq!(
                ours.path.elements(),
                BezPath::from_svg(d).unwrap().elements(),
                "{d}"
            );
            assert_eq!(ours.marks.len(), ours.path.elements().len());
        }
        for d in [
            "",
            "L1 1",
            "M0 0L1",
            "M0 0X1 1",
            "M0 0A1 1 0 2 0 5 5",
            "M0 0Z1 1",
        ] {
            assert!(Skeleton::parse(d).is_none_or(|s| s.marks.is_empty()), "{d}");
        }
    }

    #[test]
    fn a_closed_curve_has_no_slit_at_its_seam() {
        // the contour crosses from one side to the other once and comes back
        // along the same line; when it came back along a slightly different
        // one, a sliver of the stroke by the seam was left unfilled
        for (d, join) in [
            (
                "M160 30C300 30 300 190 160 190C20 190 20 30 160 30Z",
                VJoin::Round,
            ),
            (
                "M160 30C300 30 300 190 160 190C20 190 20 30 160 30Z",
                VJoin::Miter,
            ),
            // ending a hair short of the start: one shared anchor, no notch
            (
                "M160 30C300 30 300 190 160 190C20 190 20 30 160 30.0004Z",
                VJoin::Miter,
            ),
            (
                "M160 30c140 0 140 160 0 160c-140 0-140-160 0-160z",
                VJoin::Bevel,
            ),
        ] {
            let style = VStrokeStyle {
                cap: VCap::Butt,
                join,
                miter_limit: 4.0,
            };
            let out = vstroke_svg_path(d, &[20.0], style, 0.1).unwrap();
            assert_eq!(out.matches('M').count(), 1, "{out}");
            let outline = BezPath::from_svg(&out).unwrap();
            // a fine lattice over the stroke's width around the seam, kept
            // clear of its two edges
            for ix in -200..=200 {
                for iy in -17..=17 {
                    let p = Point::new(
                        160.0 + ix as f64 * 0.0101 + 0.000_37,
                        30.0 + iy as f64 * 0.5 + 0.000_53,
                    );
                    assert!(filled(&outline, p), "{join:?}: hole at {p:?}\n{d}");
                }
            }
        }
    }

    #[test]
    fn arcs_quadratics_and_relative_commands_are_skeletons_too() {
        check_disc(
            "M0 0A50 50 0 0 1 100 0Q150 50 200 0",
            &[6.0, 30.0, 6.0],
            "arc and quad",
        );
        check_disc(
            "m10 10l40 0c20 0 20 30 0 30h-40v-30",
            &[4.0, 12.0, 20.0, 12.0, 4.0],
            "relative",
        );
        check_disc("M0 0H80V60H0Z", &[10.0, 2.0, 18.0, 2.0], "closed by z");
    }

    #[test]
    fn a_path_doubling_back_keeps_both_halves_of_its_turn() {
        // a turn of exactly half a circle: the end disc is whole
        check_disc("M0 0L50 0L0 0", &[10.0], "reversal");
        check_disc(
            "M0 0L50 0L10 0L60 0",
            &[6.0, 20.0, 6.0, 20.0],
            "zigzag on a line",
        );
        let bevel = VStrokeStyle {
            cap: VCap::Butt,
            join: VJoin::Bevel,
            miter_limit: 4.0,
        };
        let out = vstroke_svg_path("M0 0L50 0L0 0", &[10.0], bevel, 0.1).unwrap();
        let outline = BezPath::from_svg(&out).unwrap();
        assert!(
            filled(&outline, Point::new(25.0, 4.0)) && filled(&outline, Point::new(25.0, -4.0))
        );
        assert!(
            !filled(&outline, Point::new(53.0, 0.0)),
            "a bevel adds no cap: {out}"
        );
    }

    #[test]
    fn a_closed_butt_stroke_is_a_ring_of_trapezoids() {
        for join in [VJoin::Bevel, VJoin::Miter] {
            let style = VStrokeStyle {
                cap: VCap::Butt,
                join,
                miter_limit: 4.0,
            };
            let d = "M0 0L100 0L100 80L0 80Z";
            let widths = [6.0, 20.0, 6.0, 20.0];
            let out = vstroke_svg_path(d, &widths, style, 0.1).unwrap();
            assert_eq!((out.matches('M').count(), out.matches('Z').count()), (1, 1));
            assert!(!out.contains('A'), "{out}");
            let outline = BezPath::from_svg(&out).unwrap();
            let verts = skeletons(&Skeleton::parse(d).unwrap(), &widths, 0.01)
                .unwrap()
                .remove(0)
                .0;
            let mut rng = Rng(11);
            for _ in 0..3000 {
                let p = Point::new(-20.0 + rng.next() * 140.0, -20.0 + rng.next() * 120.0);
                let inside = (0..4).any(|i| {
                    let s = piece(verts[i], verts[(i + 1) % 4], false);
                    in_quad([s.la, s.lb, s.rb, s.ra], p)
                });
                if inside {
                    assert!(filled(&outline, p), "{join:?} {p:?}: {out}");
                }
                // nothing further out than a miter can reach
                let far = verts.iter().all(|v| (p - v.p).hypot() > 4.0 * 10.0)
                    && !(0.0..=100.0).contains(&p.x);
                assert!(!(far && filled(&outline, p)), "{join:?} {p:?}");
            }
            assert!(!filled(&outline, Point::new(50.0, 40.0)), "the hole");
            // the miter reaches the corner's tip, the bevel does not
            let tip = Point::new(108.5, -2.5);
            assert_eq!(
                filled(&outline, tip),
                join == VJoin::Miter,
                "{join:?}: {out}"
            );
        }
    }

    #[test]
    fn caps_on_a_round_joined_stroke() {
        let style = |cap| VStrokeStyle {
            cap,
            join: VJoin::Round,
            miter_limit: 4.0,
        };
        let d = "M0 0L60 0L60 60";
        let w = [20.0];
        let at = |cap, x, y| {
            let out = vstroke_svg_path(d, &w, style(cap), 0.05).unwrap();
            filled(&BezPath::from_svg(&out).unwrap(), Point::new(x, y))
        };
        // just past the start: only the round and square caps reach
        assert!(
            !at(VCap::Butt, -3.0, 0.0) && at(VCap::Round, -3.0, 0.0) && at(VCap::Square, -3.0, 0.0)
        );
        // the cap's corner: square only
        assert!(!at(VCap::Round, -8.5, 8.5) && at(VCap::Square, -8.5, 8.5));
        // the join is round whatever the cap
        for cap in [VCap::Butt, VCap::Round, VCap::Square] {
            assert!(at(cap, 66.0, -6.0) && !at(cap, 68.5, -8.5), "{cap:?}");
        }
    }

    #[test]
    fn tolerance_trades_points_for_accuracy() {
        let d = "M0 0C60 -90 120 90 200 0C260 -60 300 60 360 0";
        let w = [4.0, 44.0, 10.0];
        let (coarse, fine) = (
            vstroke_svg_path(d, &w, ROUND, 1.0).unwrap(),
            vstroke_svg_path(d, &w, ROUND, 0.02).unwrap(),
        );
        assert!(
            coarse.len() * 2 < fine.len(),
            "{} vs {}",
            coarse.len(),
            fine.len()
        );
        // the coarse outline is the fine one to within its tolerance
        let (a, b) = (
            BezPath::from_svg(&coarse).unwrap(),
            BezPath::from_svg(&fine).unwrap(),
        );
        let verts = &skeletons(&Skeleton::parse(d).unwrap(), &w, 0.002).unwrap()[0].0;
        let bb = b.bounding_box().inflate(4.0, 4.0);
        for iy in 0..=50 {
            for ix in 0..=120 {
                let p = Point::new(
                    bb.x0 + bb.width() * ix as f64 / 120.0 + 0.0123,
                    bb.y0 + bb.height() * iy as f64 / 50.0 + 0.0098,
                );
                if disc_distance(verts, false, p).abs() > 1.6 {
                    assert_eq!(filled(&a, p), filled(&b, p), "{p:?}");
                }
            }
        }
        // a nonsense tolerance falls back to a sane one
        assert!(vstroke_svg_path(d, &w, ROUND, f64::NAN).is_some());
        assert!(vstroke_svg_path(d, &w, ROUND, -1.0).is_some());
    }

    #[test]
    fn the_contour_grows_in_step_with_the_path() {
        // no boolean pass: twice the segments is about twice the output
        let zigzag = |n: usize| {
            let mut d = String::from("M0 0");
            for i in 1..=n {
                d.push_str(&format!("L{} {}", i * 10, if i % 2 == 0 { 0 } else { 8 }));
            }
            vstroke_svg_path(&d, &[6.0, 14.0], ROUND, 0.1)
                .unwrap()
                .len()
        };
        let (small, large) = (zigzag(200), zigzag(400));
        assert!(large < small * 5 / 2, "{small} then {large}");
    }

    #[test]
    fn extreme_coordinates_stay_finite() {
        for (d, w) in [
            (
                "M1e9 1e9L1000000100 1e9L1000000100 1000000080",
                vec![4.0, 20.0, 4.0],
            ),
            ("M0 0L1e-6 0L1e-6 1e-6", vec![1e-7, 4e-7, 1e-7]),
            ("M0 0L1e-9 0L50 0", vec![10.0, 300.0, 10.0]),
            ("M0 0L50 0", vec![1e12, 0.0]),
            ("M0 0C0 0 0 0 0 0L40 0", vec![8.0, 8.0, 8.0]),
        ] {
            for style in [ROUND, VStrokeStyle::default()] {
                let out = vstroke_svg_path(d, &w, style, 0.1).unwrap_or_else(|| panic!("{d}"));
                let outline = BezPath::from_svg(&out).unwrap_or_else(|e| panic!("{d}: {e}: {out}"));
                assert!(outline.bounding_box().is_finite(), "{d}: {out}");
                assert_eq!(out.matches('M').count(), out.matches('Z').count(), "{d}");
                let clean = vstroke_outline_svg_path(d, &w, style, 0.1);
                if let Some(c) = clean.filter(|c| !c.is_empty()) {
                    assert!(
                        BezPath::from_svg(&c).unwrap().bounding_box().is_finite(),
                        "{d}"
                    );
                }
            }
        }
    }

    #[test]
    fn straightening_drops_only_the_points_along_a_side() {
        let square = BezPath::from_svg("M0 0L5 0L10 0L10 10L10.001 5L0 10Z").unwrap();
        // (10.001, 5) doubles back along its side, so it is not between its neighbours
        let kept = straightened(&square, 0.01);
        let points = kept
            .elements()
            .iter()
            .filter(|e| matches!(e, PathEl::MoveTo(_) | PathEl::LineTo(_)))
            .count();
        assert_eq!(points, 5, "{}", kept.to_svg());
        let midpoints = BezPath::from_svg("M0 0L5 0L10 0L10 5L10 10L5 10L0 10L0 5Z").unwrap();
        assert_eq!(
            straightened(&midpoints, 0.01).to_svg(),
            "M0,0 L10,0 L10,10 L0,10 Z"
        );
        // a triangle is never thinned to nothing
        let thin = BezPath::from_svg("M0 0L5 0.001L10 0Z").unwrap();
        assert_eq!(straightened(&thin, 0.01).elements().len(), 4);
    }

    /// The points of a regular polygon with `n` sides.
    fn polygon(n: usize, r: f64) -> BezPath {
        let mut p = BezPath::new();
        for k in 0..n {
            let a = TAU * k as f64 / n as f64;
            let pt = Point::new(r * a.cos(), r * a.sin());
            if k == 0 {
                p.move_to(pt);
            } else {
                p.line_to(pt);
            }
        }
        p.close_path();
        p
    }

    fn curves_and_lines(p: &BezPath) -> (usize, usize) {
        let count = |want: fn(&PathEl) -> bool| p.elements().iter().filter(|e| want(e)).count();
        (
            count(|e| matches!(e, PathEl::CurveTo(..))),
            count(|e| matches!(e, PathEl::LineTo(..))),
        )
    }

    #[test]
    fn the_fit_turns_a_flattened_circle_into_a_few_curves() {
        // 96 sides, no corner anywhere: a handful of cubics, on the circle
        let fitted = fit_polygons(&polygon(96, 50.0), 0.05);
        let (curves, lines) = curves_and_lines(&fitted);
        assert!(
            (3..=12).contains(&curves) && lines == 0,
            "{}",
            fitted.to_svg()
        );
        for k in 0..200 {
            let a = TAU * k as f64 / 200.0;
            for (r, inside) in [(49.7, true), (50.3, false)] {
                let p = Point::new(r * a.cos(), r * a.sin());
                assert_eq!(fitted.winding(p) != 0, inside, "{p:?}: {}", fitted.to_svg());
            }
        }
        // a square is four corners: nothing to fit
        let (curves, lines) = curves_and_lines(&fit_polygons(&polygon(4, 50.0), 0.05));
        assert_eq!((curves, lines), (0, 4));
    }

    #[test]
    fn the_fit_keeps_straight_sides_that_meet_at_a_shallow_angle() {
        // Two long sides a few degrees apart are a corner, not a curve to
        // fit: a cubic through three such points bows well off them (the
        // inside of a square-capped taper once came out this way).
        let poly = BezPath::from_svg(
            "M35,65 L35,35 L50,35 L270,44 L276,50 L285,170 L285,185 L255,185 L255,170 L263.53,56.26 L50,65 Z",
        )
        .unwrap();
        let fitted = fit_polygons(&poly, 0.025);
        assert_eq!(curves_and_lines(&fitted).0, 0, "{}", fitted.to_svg());
        // a long straight side between two flattened arcs stays a line, and
        // the arcs become curves: a stadium
        let mut stadium = BezPath::new();
        stadium.move_to((0.0, -20.0));
        stadium.line_to((200.0, -20.0));
        for k in 1..48 {
            let a = -PI / 2.0 + PI * k as f64 / 48.0;
            stadium.line_to((200.0 + 20.0 * a.cos(), 20.0 * a.sin()));
        }
        stadium.line_to((200.0, 20.0));
        stadium.line_to((0.0, 20.0));
        for k in 1..48 {
            let a = PI / 2.0 + PI * k as f64 / 48.0;
            stadium.line_to((20.0 * a.cos(), 20.0 * a.sin()));
        }
        stadium.close_path();
        let fitted = fit_polygons(&stadium, 0.05);
        let (curves, lines) = curves_and_lines(&fitted);
        assert!(
            lines == 2 && (2..=10).contains(&curves),
            "{}",
            fitted.to_svg()
        );
        assert!(fitted.winding(Point::new(100.0, 19.8)) != 0);
        assert!(
            fitted.winding(Point::new(100.0, 20.2)) == 0,
            "{}",
            fitted.to_svg()
        );
    }

    #[test]
    fn the_fit_takes_whatever_polygon_it_is_given() {
        // degenerate rings come back as valid path data, never a panic
        for d in [
            "M0 0L0 0L0 0Z",
            "M0 0L1 0L2 0L3 0Z",
            "M0 0L1e-12 0L0 1e-12Z",
            "M0 0L10 0L10 0L10 10L0 10L0 10Z",
            "M0 0L5 5L0 0L5 5Z",
            "M0 0L10 0L5 1e-9Z",
        ] {
            let fitted = fit_polygons(&BezPath::from_svg(d).unwrap(), 0.05);
            assert!(
                fitted.bounding_box().is_finite(),
                "{d}: {}",
                fitted.to_svg()
            );
            assert!(BezPath::from_svg(&fitted.to_svg()).is_ok(), "{d}");
        }
        assert!(fit_polygons(&BezPath::new(), 0.05).elements().is_empty());
    }

    #[test]
    fn the_clean_outline_is_the_same_wherever_and_however_large_the_drawing_is() {
        // far from the origin and scaled a million-fold, the outline is the
        // one near the origin moved and scaled: its points in the same places
        let d = "M0 0C40 -60 80 60 140 0L140 60";
        let w = [4.0, 36.0, 10.0];
        let near =
            BezPath::from_svg(&vstroke_outline_svg_path(d, &w, ROUND, 0.1).unwrap()).unwrap();
        for (shift, scale) in [(1e7, 1.0), (0.0, 1e5), (-3e6, 250.0)] {
            let mut moved = BezPath::from_svg(d).unwrap();
            moved.apply_affine(
                kurbo::Affine::translate((shift, shift)) * kurbo::Affine::scale(scale),
            );
            let widths: Vec<f64> = w.iter().map(|v| v * scale).collect();
            let far =
                vstroke_outline_svg_path(&moved.to_svg(), &widths, ROUND, 0.1 * scale).unwrap();
            let far = BezPath::from_svg(&far).unwrap();
            let bb = near.bounding_box();
            for iy in 0..=30 {
                for ix in 0..=60 {
                    let p = Point::new(
                        bb.x0 + bb.width() * ix as f64 / 60.0 + 0.0123,
                        bb.y0 + bb.height() * iy as f64 / 30.0 + 0.0098,
                    );
                    let q = Point::new(p.x * scale + shift, p.y * scale + shift);
                    // but for the samples within a tolerance of the edge
                    let edge = [(0.3, 0.0), (-0.3, 0.0), (0.0, 0.3), (0.0, -0.3)]
                        .iter()
                        .any(|(dx, dy)| {
                            (near.winding(Point::new(p.x + dx, p.y + dy)) != 0)
                                != (near.winding(p) != 0)
                        });
                    if !edge {
                        assert_eq!(
                            near.winding(p) != 0,
                            far.winding(q) != 0,
                            "shift {shift} scale {scale} at {p:?}"
                        );
                    }
                }
            }
        }
    }

    #[test]
    fn a_wide_stroke_on_a_fine_curve_is_outlined_in_bounded_time() {
        // thousands of overlapping pieces: the union is budgeted, so this
        // returns promptly and still covers the stroke
        let d = "M0 0C3000 -9000 6000 9000 10000 0C12000 -5000 15000 5000 18000 0";
        let w = [200.0, 90000.0, 400.0];
        let started = std::time::Instant::now();
        let out = vstroke_outline_svg_path(d, &w, ROUND, 0.1).unwrap();
        assert!(started.elapsed().as_secs() < 20, "{:?}", started.elapsed());
        let outline = BezPath::from_svg(&out).unwrap();
        assert!(outline.winding(Point::new(10000.0, 0.0)) != 0);
        assert!(outline.winding(Point::new(10000.0, 40000.0)) != 0);
        assert!(outline.winding(Point::new(10000.0, 50000.0)) == 0, "{out}");
    }

    #[test]
    fn a_stroke_below_the_outputs_precision_outlines_to_nothing() {
        // a dot with a butt cap and a hairline thinner than a thousandth:
        // valid input, so an answer, and the answer is that nothing is covered
        let d = "M298.4 123.5ZM164.3 326.8H126";
        let out = vstroke_outline_svg_path(
            d,
            &[14.9, -52.6, 0.00036],
            VStrokeStyle {
                cap: VCap::Butt,
                join: VJoin::Round,
                miter_limit: 0.0,
            },
            0.02,
        );
        assert_eq!(out.as_deref(), Some(""));
    }
}
