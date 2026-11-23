//! Coons patches — the SVG 2 / Inkscape `<meshgradient>` primitive: a quad
//! whose four edges are **cubic Béziers**, with one color per corner. The
//! interior is the standard Coons surface (the bilinear blend of the four
//! boundary curves minus the bilinear corner blend), and color interpolates
//! bilinearly from the corners (SVG 2's default) or, for `type="bicubic"`, as
//! a bicubic Hermite surface through them whose slopes come from the
//! neighbouring nodes ([`smooth_colors`]).
//!
//! A patch tessellates into the straight-quad [`Mesh`](crate::mesh::Mesh) —
//! polycurve → points — so the whole render→refit lowering pipeline applies
//! unchanged. Adjacent patches share edge curves (the SVG 2 inheritance
//! rules), so tessellating both sides at the same density lands the same
//! boundary points; a quantized dedup map makes them the *same vertices*, and
//! matching corner colors then join the patches into one smooth region.

use crate::color::LinRgb;
use crate::mesh::Mesh;
use std::collections::HashMap;

/// Evaluate a cubic Bézier at `t`.
pub fn cubic(p: [(f32, f32); 4], t: f32) -> (f32, f32) {
    let s = 1.0 - t;
    let (a, b, c, d) = (s * s * s, 3.0 * s * s * t, 3.0 * s * t * t, t * t * t);
    (
        a * p[0].0 + b * p[1].0 + c * p[2].0 + d * p[3].0,
        a * p[0].1 + b * p[1].1 + c * p[2].1 + d * p[3].1,
    )
}

/// One Coons patch. Edges are stored **clockwise from the top-left corner**,
/// each as 4 cubic control points in walking order:
/// `top TL→TR, right TR→BR, bottom BR→BL, left BL→TL`.
/// Colors are the corner colors `[TL, TR, BR, BL]` (linear-light).
#[derive(Clone, Copy, Debug)]
pub struct CoonsPatch {
    pub edges: [[(f32, f32); 4]; 4],
    pub colors: [LinRgb; 4],
    /// per-corner straight alpha [TL, TR, BR, BL] — SVG 2 `stop-opacity`
    pub alpha: [f32; 4],
    /// SVG 2 `type="bicubic"`: the color's slopes at each corner
    /// `[TL, TR, BR, BL]`, which make the blend a bicubic Hermite surface.
    /// Neighbouring patches share their nodes' slopes, so the color runs
    /// smoothly (C¹) across every seam. `None` blends bilinearly. Set for a
    /// whole grid of patches by [`smooth_colors`].
    pub smooth: Option<[NodeSlopes; 4]>,
}

/// The slopes of a mesh's color at one node, per channel `[r, g, b, alpha]`
/// and per unit of the patch parameter: across (`du`), down (`dv`), and the
/// twist — how the across-slope changes going down (`duv`).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct NodeSlopes {
    pub du: [f32; 4],
    pub dv: [f32; 4],
    pub duv: [f32; 4],
}

/// The cubic Hermite basis at `t`: the weights of the two end values, and of
/// the two end slopes. Exact at 0 and 1, so a patch's edge takes nothing from
/// the far side and both patches on a seam compute the same colors.
fn hermite(t: f32) -> ([f32; 2], [f32; 2]) {
    let s = 1.0 - t;
    (
        [(1.0 + 2.0 * t) * s * s, t * t * (3.0 - 2.0 * t)],
        [t * s * s, -(t * t * s)],
    )
}

/// The slope at each node of a line of node values, one parameter unit apart
/// — what makes the cubic Hermite curve through them smooth without ringing.
///
/// An inner node takes half the difference of its two neighbours, held to
/// three times the smaller step either side, and zero where the node is a
/// peak or a trough: the curve never leaves the range of the two nodes it
/// runs between. An end node takes the slope that leaves its span a parabola,
/// held the same way. Two nodes alone are a straight ramp.
pub fn line_slopes(p: &[f32]) -> Vec<f32> {
    // `slope`, held to the same direction as the step `d` and to 3×|d| — the
    // bound under which a Hermite span stays monotone
    fn held(slope: f32, d: f32) -> f32 {
        if slope * d <= 0.0 {
            0.0
        } else {
            slope.abs().min(3.0 * d.abs()).copysign(d)
        }
    }
    let n = p.len();
    let mut m = vec![0.0f32; n];
    if n < 2 {
        return m;
    }
    for i in 1..n - 1 {
        let (a, b) = (p[i] - p[i - 1], p[i + 1] - p[i]);
        m[i] = held(held(0.5 * (a + b), a), b);
    }
    let (first, last) = (p[1] - p[0], p[n - 1] - p[n - 2]);
    if n == 2 {
        return vec![first; 2];
    }
    m[0] = held(2.0 * first - m[1], first);
    m[n - 1] = held(2.0 * last - m[n - 2], last);
    m
}

/// [`line_slopes`] along every row of a grid of node values, per channel.
fn slopes_across(g: &[Vec<[f32; 4]>]) -> Vec<Vec<[f32; 4]>> {
    g.iter()
        .map(|row| {
            let mut out = vec![[0.0f32; 4]; row.len()];
            for c in 0..4 {
                let line: Vec<f32> = row.iter().map(|v| v[c]).collect();
                for (o, m) in out.iter_mut().zip(line_slopes(&line)) {
                    o[c] = m;
                }
            }
            out
        })
        .collect()
}

/// [`line_slopes`] down every column of a grid of node values, per channel. A
/// column runs from the first row for as long as the rows reach it.
fn slopes_down(g: &[Vec<[f32; 4]>]) -> Vec<Vec<[f32; 4]>> {
    let mut out: Vec<Vec<[f32; 4]>> = g.iter().map(|row| vec![[0.0; 4]; row.len()]).collect();
    let width = g.iter().map(Vec::len).max().unwrap_or(0);
    for i in 0..width {
        let run = g.iter().take_while(|row| row.len() > i).count();
        for c in 0..4 {
            let line: Vec<f32> = g[..run].iter().map(|row| row[i][c]).collect();
            for (j, m) in line_slopes(&line).into_iter().enumerate() {
                out[j][i][c] = m;
            }
        }
    }
    out
}

/// Make a grid of patches blend as SVG 2 `type="bicubic"`: give every patch
/// its corners' slopes, taken from the colors of the neighbouring nodes.
///
/// `rows` is the mesh as `<meshrow>`s of `<meshpatch>`es, neighbours sharing
/// their corner colors. Along each mesh line the color becomes the smooth
/// curve [`line_slopes`] describes, in whatever space the patches' colors are
/// in; a node's twist is that same rule run over the slopes, the mean of the
/// two ways round, so a mesh and its transpose blend alike. A mesh line with
/// only its two end nodes stays a straight ramp, so a lone patch is bilinear.
pub fn smooth_colors(rows: &mut [Vec<CoonsPatch>]) {
    // node (j, i) is the top-left corner of patch (j, i), wherever a patch
    // touches it
    let reach = |j: usize| rows.get(j).map_or(0, Vec::len);
    let mut nodes: Vec<Vec<[f32; 4]>> = Vec::with_capacity(rows.len() + 1);
    for j in 0..=rows.len() {
        let above = if j > 0 { reach(j - 1) } else { 0 };
        let len = reach(j).max(above);
        if len == 0 {
            break;
        }
        let corner = |jj: usize, ii: usize, k: usize| {
            let p = &rows[jj][ii];
            [p.colors[k].r, p.colors[k].g, p.colors[k].b, p.alpha[k]]
        };
        nodes.push(
            (0..=len)
                .map(|i| {
                    if i < reach(j) {
                        corner(j, i, 0) // its TL
                    } else if i > 0 && i - 1 < reach(j) {
                        corner(j, i - 1, 1) // the TR of the patch to its left
                    } else if i < above {
                        corner(j - 1, i, 3) // the BL of the patch above
                    } else {
                        corner(j - 1, i - 1, 2) // the BR of the patch up-left
                    }
                })
                .collect(),
        );
    }
    let du = slopes_across(&nodes);
    let dv = slopes_down(&nodes);
    let (du_down, dv_across) = (slopes_down(&du), slopes_across(&dv));
    let at = |j: usize, i: usize| NodeSlopes {
        du: du[j][i],
        dv: dv[j][i],
        duv: std::array::from_fn(|c| 0.5 * (du_down[j][i][c] + dv_across[j][i][c])),
    };
    for (j, row) in rows.iter_mut().enumerate() {
        for (i, p) in row.iter_mut().enumerate() {
            p.smooth = Some([at(j, i), at(j, i + 1), at(j + 1, i + 1), at(j + 1, i)]);
        }
    }
}

impl CoonsPatch {
    /// The Coons surface point at patch-local `(u, v)` (`u` rightward, `v`
    /// downward, both in [0,1]).
    pub fn point(&self, u: f32, v: f32) -> (f32, f32) {
        let t = cubic(self.edges[0], u); // top, TL→TR
        let r = cubic(self.edges[1], v); // right, TR→BR
        let b = cubic(self.edges[2], 1.0 - u); // bottom stored BR→BL
        let l = cubic(self.edges[3], 1.0 - v); // left stored BL→TL
        let tl = self.edges[0][0];
        let tr = self.edges[1][0];
        let br = self.edges[2][0];
        let bl = self.edges[3][0];
        let blend = |e: f32, f: f32, g: f32, h: f32| (1.0 - v) * e + v * f + (1.0 - u) * g + u * h;
        let corner = |cx: fn((f32, f32)) -> f32| {
            (1.0 - u) * (1.0 - v) * cx(tl)
                + u * (1.0 - v) * cx(tr)
                + u * v * cx(br)
                + (1.0 - u) * v * cx(bl)
        };
        (
            blend(t.0, b.0, l.0, r.0) - corner(|p| p.0),
            blend(t.1, b.1, l.1, r.1) - corner(|p| p.1),
        )
    }

    /// Color and alpha `[r, g, b, alpha]` at `(u, v)`: the bilinear blend of
    /// the corners, or the bicubic Hermite surface through them when the
    /// patch is [`Self::smooth`], held to [0, 1].
    fn rgba(&self, u: f32, v: f32) -> [f32; 4] {
        let corner = |k: usize| {
            let c = self.colors[k];
            [c.r, c.g, c.b, self.alpha[k]]
        };
        let Some(slopes) = &self.smooth else {
            let (tl, tr, br, bl) = (corner(0), corner(1), corner(2), corner(3));
            return std::array::from_fn(|c| {
                let top = tl[c] + (tr[c] - tl[c]) * u;
                let bottom = bl[c] + (br[c] - bl[c]) * u;
                top + (bottom - top) * v
            });
        };
        let ((fu, su), (fv, sv)) = (hermite(u), hermite(v));
        let mut out = [0.0f32; 4];
        // corner (a, b): a = 0 left / 1 right, b = 0 top / 1 bottom
        for (a, b, k) in [(0, 0, 0), (0, 1, 3), (1, 0, 1), (1, 1, 2)] {
            let (f, s) = (corner(k), &slopes[k]);
            for c in 0..4 {
                out[c] += fu[a] * fv[b] * f[c]
                    + su[a] * fv[b] * s.du[c]
                    + fu[a] * sv[b] * s.dv[c]
                    + su[a] * sv[b] * s.duv[c];
            }
        }
        out.map(|x| x.clamp(0.0, 1.0))
    }

    /// Corner-color interpolation at `(u, v)` — bilinear, or bicubic when the
    /// patch is [`Self::smooth`] (`type="bicubic"`).
    pub fn color(&self, u: f32, v: f32) -> LinRgb {
        let [r, g, b, _] = self.rgba(u, v);
        LinRgb { r, g, b }
    }

    /// Corner-alpha interpolation at `(u, v)` (the same blend as
    /// [`Self::color`]).
    pub fn alpha_at(&self, u: f32, v: f32) -> f32 {
        self.rgba(u, v)[3]
    }

    /// Tessellate into `n × n` straight quads appended to `mesh`, deduplicating
    /// vertices through `dedup` (position quantized to 1e-3) so adjacent
    /// patches sharing an edge curve share the mesh vertices too.
    pub fn tessellate_into(&self, mesh: &mut Mesh, n: usize, dedup: &mut HashMap<(i64, i64), u32>) {
        let n = n.max(1);
        let vid = |mesh: &mut Mesh, dedup: &mut HashMap<(i64, i64), u32>, x: f32, y: f32| -> u32 {
            let key = ((x * 1000.0).round() as i64, (y * 1000.0).round() as i64);
            *dedup.entry(key).or_insert_with(|| mesh.add_vertex(x, y))
        };
        let mut ids = vec![0u32; (n + 1) * (n + 1)];
        for j in 0..=n {
            for i in 0..=n {
                let (x, y) = self.point(i as f32 / n as f32, j as f32 / n as f32);
                ids[j * (n + 1) + i] = vid(mesh, dedup, x, y);
            }
        }
        for j in 0..n {
            for i in 0..n {
                let uv = |i: usize, j: usize| (i as f32 / n as f32, j as f32 / n as f32);
                let c = |(u, v): (f32, f32)| self.color(u, v);
                let a = |(u, v): (f32, f32)| self.alpha_at(u, v);
                mesh.add_quad_a(
                    [
                        ids[j * (n + 1) + i],
                        ids[j * (n + 1) + i + 1],
                        ids[(j + 1) * (n + 1) + i + 1],
                        ids[(j + 1) * (n + 1) + i],
                    ],
                    [
                        c(uv(i, j)),
                        c(uv(i + 1, j)),
                        c(uv(i + 1, j + 1)),
                        c(uv(i, j + 1)),
                    ],
                    [
                        a(uv(i, j)),
                        a(uv(i + 1, j)),
                        a(uv(i + 1, j + 1)),
                        a(uv(i, j + 1)),
                    ],
                );
            }
        }
    }
}

/// A straight edge from `a` to `b` as a cubic (controls at the third points).
pub fn line_edge(a: (f32, f32), b: (f32, f32)) -> [(f32, f32); 4] {
    let lerp = |t: f32| (a.0 + (b.0 - a.0) * t, a.1 + (b.1 - a.1) * t);
    [a, lerp(1.0 / 3.0), lerp(2.0 / 3.0), b]
}

/// Reverse an edge (for the SVG 2 inheritance rules: a shared edge is the
/// neighbour's edge walked backwards).
pub fn reverse_edge(e: [(f32, f32); 4]) -> [(f32, f32); 4] {
    [e[3], e[2], e[1], e[0]]
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::color::RgbColor;

    fn lin(r: u8, g: u8, b: u8) -> LinRgb {
        RgbColor::new(r, g, b).to_linear()
    }

    fn flat_patch(w: f32, h: f32) -> CoonsPatch {
        let (tl, tr, br, bl) = ((0.0, 0.0), (w, 0.0), (w, h), (0.0, h));
        CoonsPatch {
            edges: [
                line_edge(tl, tr),
                line_edge(tr, br),
                line_edge(br, bl),
                line_edge(bl, tl),
            ],
            colors: [
                lin(255, 0, 0),
                lin(0, 255, 0),
                lin(0, 0, 255),
                lin(255, 255, 0),
            ],
            alpha: [1.0; 4],
            smooth: None,
        }
    }

    #[test]
    fn flat_patch_is_the_bilinear_quad() {
        let p = flat_patch(100.0, 50.0);
        for &(u, v) in &[(0.0, 0.0), (1.0, 0.0), (0.5, 0.5), (0.25, 0.75), (1.0, 1.0)] {
            let (x, y) = p.point(u, v);
            assert!((x - 100.0 * u).abs() < 1e-3, "u={u} v={v}: x={x}");
            assert!((y - 50.0 * v).abs() < 1e-3, "u={u} v={v}: y={y}");
        }
    }

    #[test]
    fn curved_edge_bulges_the_surface() {
        // top edge bows upward: interior points near the top must lift above
        // the chord, and the mid-top point matches the cubic itself
        let mut p = flat_patch(100.0, 50.0);
        p.edges[0] = [(0.0, 0.0), (33.0, -30.0), (67.0, -30.0), (100.0, 0.0)];
        let (top_x, top_y) = p.point(0.5, 0.0);
        let on_curve = cubic(p.edges[0], 0.5);
        assert!((top_x - on_curve.0).abs() < 1e-3 && (top_y - on_curve.1).abs() < 1e-3);
        assert!(top_y < -10.0, "bulge: {top_y}");
        // corners never move
        assert_eq!(p.point(0.0, 0.0), (0.0, 0.0));
        assert_eq!(p.point(1.0, 1.0), (100.0, 50.0));
    }

    /// A grid of flat unit patches, `nodes[j][i]` the gray at node (j, i).
    fn gray_grid(nodes: &[&[f32]]) -> Vec<Vec<CoonsPatch>> {
        let at = |j: usize, i: usize| LinRgb::new(nodes[j][i], nodes[j][i], nodes[j][i]);
        (0..nodes.len() - 1)
            .map(|j| {
                (0..nodes[j].len() - 1)
                    .map(|i| {
                        let (x, y) = (i as f32, j as f32);
                        let (tl, tr, br, bl) =
                            ((x, y), (x + 1.0, y), (x + 1.0, y + 1.0), (x, y + 1.0));
                        CoonsPatch {
                            edges: [
                                line_edge(tl, tr),
                                line_edge(tr, br),
                                line_edge(br, bl),
                                line_edge(bl, tl),
                            ],
                            colors: [at(j, i), at(j, i + 1), at(j + 1, i + 1), at(j + 1, i)],
                            alpha: [1.0; 4],
                            smooth: None,
                        }
                    })
                    .collect()
            })
            .collect()
    }

    #[test]
    fn a_lines_slopes_follow_its_neighbours() {
        // a peak is level, and the end beside it leaves its span a parabola
        assert_eq!(line_slopes(&[0.0, 1.0, 0.0]), [2.0, 0.0, -2.0]);
        // an even ramp keeps its slope from end to end
        assert_eq!(line_slopes(&[0.0, 0.25, 0.5, 0.75]), [0.25; 4]);
        // two nodes alone are a straight ramp; one has no slope
        assert_eq!(line_slopes(&[0.2, 0.7]), [0.5, 0.5]);
        assert_eq!(line_slopes(&[0.2]), [0.0]);
        assert!(line_slopes(&[]).is_empty());
        // a step: the nodes on a level run stay level, so nothing rings
        assert_eq!(line_slopes(&[0.0, 0.0, 1.0, 1.0]), [0.0; 4]);
        // a slope is held to three times the smaller step beside it
        let m = line_slopes(&[0.0, 0.01, 1.0]);
        assert!((m[1] - 0.03).abs() < 1e-6, "{m:?}");
    }

    #[test]
    fn a_smooth_curve_stays_between_its_nodes() {
        // every span of a Hermite curve with these slopes is monotone
        let lines: [&[f32]; 4] = [
            &[0.0, 0.0, 1.0, 1.0],
            &[0.0, 0.01, 1.0, 0.99, 0.2],
            &[1.0, 0.0, 0.5, 0.5, 0.9, 0.1],
            &[0.3, 0.9],
        ];
        for line in lines {
            let m = line_slopes(line);
            for k in 0..line.len() - 1 {
                let (lo, hi) = (line[k].min(line[k + 1]), line[k].max(line[k + 1]));
                for step in 0..=20 {
                    let (f, s) = hermite(step as f32 / 20.0);
                    let y = f[0] * line[k] + f[1] * line[k + 1] + s[0] * m[k] + s[1] * m[k + 1];
                    assert!(y >= lo - 1e-5 && y <= hi + 1e-5, "{line:?} span {k}: {y}");
                }
            }
        }
    }

    #[test]
    fn a_lone_patch_blends_the_same_smooth_or_not() {
        let plain = flat_patch(100.0, 50.0);
        let mut rows = vec![vec![plain]];
        smooth_colors(&mut rows);
        let smooth = rows[0][0];
        assert!(smooth.smooth.is_some());
        for &(u, v) in &[(0.0, 0.0), (0.3, 0.0), (0.5, 0.5), (0.25, 0.75), (1.0, 1.0)] {
            let (a, b) = (plain.color(u, v), smooth.color(u, v));
            for (x, y) in [(a.r, b.r), (a.g, b.g), (a.b, b.b)] {
                assert!((x - y).abs() < 1e-5, "({u}, {v}): {a:?} vs {b:?}");
            }
        }
    }

    #[test]
    fn a_bright_node_spreads_as_a_parabola() {
        // two patches side by side, one white node in the middle of the top:
        // the white is (1 − s²)(1 − t), s the distance from the node and t
        // the distance down — bilinear gives (1 − s)(1 − t)
        let mut rows = gray_grid(&[&[0.0, 1.0, 0.0], &[0.0, 0.0, 0.0]]);
        smooth_colors(&mut rows);
        for &(s, t) in &[
            (0.3f32, 0.02f32),
            (0.3, 0.1),
            (0.6, 0.02),
            (0.6, 0.3),
            (0.0, 0.3),
        ] {
            let want = (1.0 - s * s) * (1.0 - t);
            let (left, right) = (rows[0][0].color(1.0 - s, t).r, rows[0][1].color(s, t).r);
            assert!((left - want).abs() < 1e-5, "({s}, {t}): {left} vs {want}");
            assert!((right - want).abs() < 1e-5, "({s}, {t}): {right} vs {want}");
        }
    }

    #[test]
    fn smooth_patches_agree_along_every_seam() {
        let mut rows = gray_grid(&[
            &[0.1, 0.9, 0.3, 0.6],
            &[0.8, 0.2, 0.7, 0.0],
            &[0.4, 1.0, 0.5, 0.9],
        ]);
        smooth_colors(&mut rows);
        for j in 0..2 {
            for i in 0..3 {
                for step in 0..=8 {
                    let t = step as f32 / 8.0;
                    if i + 1 < 3 {
                        let (a, b) = (rows[j][i].color(1.0, t), rows[j][i + 1].color(0.0, t));
                        assert_eq!(a, b, "seam right of ({j}, {i}) at {t}");
                    }
                    if j + 1 < 2 {
                        let (a, b) = (rows[j][i].color(t, 1.0), rows[j + 1][i].color(t, 0.0));
                        assert_eq!(a, b, "seam under ({j}, {i}) at {t}");
                    }
                }
            }
        }
        // and the color has no crease there: the slope across a seam is the
        // same on both sides
        let h = 1e-3;
        let (a, b) = (&rows[0][0], &rows[0][1]);
        let before = (a.color(1.0, 0.4).r - a.color(1.0 - h, 0.4).r) / h;
        let after = (b.color(h, 0.4).r - b.color(0.0, 0.4).r) / h;
        assert!((before - after).abs() < 0.02, "{before} vs {after}");
    }

    #[test]
    fn a_mesh_and_its_transpose_blend_alike() {
        let nodes: [&[f32]; 3] = [&[0.1, 0.9, 0.3], &[0.8, 0.2, 0.7], &[0.4, 1.0, 0.5]];
        let flipped: Vec<Vec<f32>> = (0..3)
            .map(|i| (0..3).map(|j| nodes[j][i]).collect())
            .collect();
        let flipped: Vec<&[f32]> = flipped.iter().map(Vec::as_slice).collect();
        let (mut a, mut b) = (gray_grid(&nodes), gray_grid(&flipped));
        smooth_colors(&mut a);
        smooth_colors(&mut b);
        for j in 0..2 {
            for i in 0..2 {
                for &(u, v) in &[(0.2f32, 0.7f32), (0.5, 0.5), (0.9, 0.1)] {
                    let (x, y) = (a[j][i].color(u, v).r, b[i][j].color(v, u).r);
                    assert!((x - y).abs() < 1e-5, "({j}, {i}) at ({u}, {v}): {x} vs {y}");
                }
            }
        }
    }

    #[test]
    fn a_shorter_row_still_takes_its_slopes() {
        // three patches over two: every patch gets slopes, and the last
        // column's line simply ends a row early
        let mut rows = gray_grid(&[&[0.0, 1.0, 0.0, 1.0], &[0.5, 0.5, 0.5, 0.5]]);
        let mut second = gray_grid(&[&[0.5, 0.5, 0.5], &[1.0, 0.0, 1.0]]);
        for p in &mut second[0] {
            for e in &mut p.edges {
                for pt in e.iter_mut() {
                    pt.1 += 1.0;
                }
            }
        }
        rows.push(second.remove(0));
        smooth_colors(&mut rows);
        assert!(rows.iter().flatten().all(|p| p.smooth.is_some()));
        let c = rows[0][2].color(1.0, 0.5).r;
        assert!((c - 0.75).abs() < 1e-5, "a two-node line is a ramp: {c}");
    }

    #[test]
    fn tessellation_dedups_shared_edges_between_patches() {
        // two flat patches side by side sharing the vertical edge; the second
        // stores the shared edge REVERSED (the inheritance convention)
        let a = flat_patch(10.0, 10.0);
        let shared = a.edges[1]; // TR→BR of a = left edge of b walked BL→TL reversed
        let (tr, br) = ((20.0, 0.0), (20.0, 10.0));
        let b = CoonsPatch {
            edges: [
                line_edge((10.0, 0.0), tr),
                line_edge(tr, br),
                line_edge(br, (10.0, 10.0)),
                reverse_edge(shared),
            ],
            colors: a.colors,
            alpha: [1.0; 4],
            smooth: None,
        };
        let mut mesh = Mesh::default();
        let mut dedup = HashMap::new();
        a.tessellate_into(&mut mesh, 4, &mut dedup);
        b.tessellate_into(&mut mesh, 4, &mut dedup);
        // 2 patches × 5×5 grids sharing one 5-vertex column
        assert_eq!(mesh.verts.len(), 25 + 25 - 5);
        assert_eq!(mesh.faces.len(), 32);
    }
}
