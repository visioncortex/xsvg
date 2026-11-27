// Checks that a variable-width stroke (Specification.md §7.10) draws the region
// its definition says, in both forms the compiler writes it.
//
// The ground truth is a pixel mask worked out here, independently of the
// compiler and with no outline at all: a pixel is ink when its centre lies in
// some piece of the stroke — for round joins, within the local radius of the
// skeleton (the hull of the two discs at a segment's ends); for bevel and miter
// joins, in a segment's trapezoid, a join or a cap. That is the model's
// definition read off point by point, the slow way.
//
// Against it, rendered through resvg:
//   - the compiled output: the self-crossing contour, filled nonzero;
//   - convert to path (`--to-path`), compiled: the clean outline refit to curves.
//
// Both must be ink wherever the mask is ink beyond a margin of its edge, and
// blank wherever it is blank beyond that margin. The margin covers antialiasing,
// the flattening tolerance and, for the refit outline, the fit's tolerance.
//
//   npm run check:vstroke      (needs `resvg` on PATH and a release CLI build)

import { execFileSync, spawnSync } from "node:child_process";
import { mkdtempSync, readFileSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { PNG } from "pngjs";

if (spawnSync("resvg", ["--version"]).status !== 0) {
  console.log("vstroke-raster: skipped — resvg not on PATH (cargo install resvg)");
  process.exit(0);
}

const tmp = mkdtempSync(join(tmpdir(), "xsvg-vstroke-"));
const [W, H, ZOOM] = [320, 220, 2];
// pixels of the edge left unjudged, in device pixels: the polyline is exact
// but for antialiasing and flattening; the outline is also within the fit
const MARGIN = { compiled: 1.5, outlined: 2.5 };

// ── the cases ────────────────────────────────────────────────────────────────
// `d` uses M, L, C and Z with absolute coordinates only: this file reads it itself.
const cases = {
  "taper-round": { d: "M20 60 C100 0 180 140 300 60", w: [2, 34], cap: "round", join: "round" },
  "profile-round": { d: "M20 110 C80 30 120 190 170 110 C220 30 260 190 300 110", w: [1, 26, 4], cap: "round", join: "round" },
  "hairpin-round": { d: "M30 40 L250 60 L40 80", w: [10, 44, 10], cap: "round", join: "round" },
  "cusp-round": { d: "M40 40 C300 200 20 200 280 40", w: [30, 30], cap: "round", join: "round" },
  "crossing-round": { d: "M30 30 L290 190 L290 30 L30 190", w: [10, 30, 6, 22], cap: "round", join: "round" },
  "ring-round": { d: "M60 40 L260 40 L260 180 L60 180 Z", w: [6, 30, 6, 30], cap: "round", join: "round" },
  "closed-curve-round": { d: "M160 30 C300 30 300 190 160 190 C20 190 20 30 160 30 Z", w: [4, 30], cap: "round", join: "round" },
  "blob-round": { d: "M150 100 L160 100 L170 110", w: [8, 150, 8], cap: "round", join: "round" },
  "to-a-point-round": { d: "M30 110 C120 20 200 200 290 110", w: [40, 0], cap: "round", join: "round" },
  "polyline-bevel": { d: "M30 180 L110 40 L170 170 L290 60", w: [8, 30, 12, 26], cap: "butt", join: "bevel" },
  "polygon-miter": { d: "M60 40 L260 60 L230 180 L80 160 Z", w: [6, 24, 10, 20], cap: "butt", join: "miter" },
  "sharp-miter-limited": { d: "M30 60 L280 80 L40 110", w: [14, 14, 14], cap: "butt", join: "miter" },
  "square-bevel": { d: "M50 50 L270 50 L270 170", w: [30, 12, 30], cap: "square", join: "bevel" },
  "curve-miter": { d: "M30 170 C100 20 220 20 290 170", w: [6, 36], cap: "butt", join: "miter" },
};

// ── the mask ─────────────────────────────────────────────────────────────────
const sub = (a, b) => [a[0] - b[0], a[1] - b[1]];
const add = (a, b) => [a[0] + b[0], a[1] + b[1]];
const mul = (a, k) => [a[0] * k, a[1] * k];
const dot = (a, b) => a[0] * b[0] + a[1] * b[1];
const cross = (a, b) => a[0] * b[1] - a[1] * b[0];
const len = (a) => Math.hypot(a[0], a[1]);

// `d` as subpaths of [point, radius], the radius linear in arc length between
// anchors, curves sampled far more finely than the compiler flattens them
function skeletons(d, widths) {
  const tokens = d.match(/[MLCZ]|-?[\d.]+/g);
  const out = [];
  let anchor = 0;
  const radius = () => Math.max(widths[Math.min(anchor++, widths.length - 1)], 0) / 2;
  let cur = null;
  let i = 0;
  const num = () => parseFloat(tokens[i++]);
  const run = (points, rb) => {
    const sp = out[out.length - 1];
    const from = sp.verts[sp.verts.length - 1];
    let total = 0;
    let prev = from.p;
    for (const p of points) { total += len(sub(p, prev)); prev = p; }
    let s = 0;
    prev = from.p;
    for (const p of points) {
      s += len(sub(p, prev));
      prev = p;
      sp.verts.push({ p, r: total > 0 ? from.r + (rb - from.r) * (s / total) : rb });
    }
  };
  while (i < tokens.length) {
    const cmd = tokens[i++];
    if (cmd === "M") {
      cur = [num(), num()];
      out.push({ verts: [{ p: cur, r: radius() }], closed: false });
    } else if (cmd === "L") {
      const p = [num(), num()];
      run([p], radius());
      cur = p;
    } else if (cmd === "C") {
      const [a, b, p] = [[num(), num()], [num(), num()], [num(), num()]];
      const pts = [];
      const N = 400;
      for (let k = 1; k <= N; k++) {
        const t = k / N, s = 1 - t;
        pts.push(add(add(mul(cur, s * s * s), mul(a, 3 * s * s * t)), add(mul(b, 3 * s * t * t), mul(p, t * t * t))));
      }
      run(pts, radius());
      cur = p;
    } else if (cmd === "Z") {
      const sp = out[out.length - 1];
      const first = sp.verts[0];
      if (len(sub(cur, first.p)) > 0) run([first.p], first.r);
      // the first vertex again; where the path came back to it under another
      // width, the seam is the wider of the two
      first.r = Math.max(first.r, sp.verts.pop().r);
      sp.closed = true;
      cur = first.p;
    }
  }
  // coincident neighbours have no direction
  for (const sp of out) sp.verts = sp.verts.filter((v, k) => k === 0 || len(sub(v.p, sp.verts[k - 1].p)) > 1e-9);
  return out;
}

// inside the hull of two discs (Inigo Quilez's uneven capsule, sign only)
function inCapsule(p, a, b) {
  const ab = sub(b.p, a.p);
  const h = dot(ab, ab);
  const k = a.r - b.r;
  if (h <= k * k) return a.r >= b.r ? len(sub(p, a.p)) <= a.r : len(sub(p, b.p)) <= b.r;
  const q = sub(p, a.p);
  const qx = Math.abs(cross(q, ab)) / h;
  const qy = dot(q, ab) / h;
  const cx = Math.sqrt(h - k * k);
  const along = cx * qy - k * qx;
  if (along < 0) return Math.sqrt(h * (qx * qx + qy * qy)) <= a.r;
  if (along > cx) return Math.sqrt(h * (qx * qx + qy * qy + 1 - 2 * qy)) <= b.r;
  return cx * qx + k * qy <= a.r;
}

// inside a convex polygon, whichever way it winds
function inConvex(p, poly) {
  let pos = true, neg = true;
  for (let k = 0; k < poly.length; k++) {
    const c = cross(sub(poly[(k + 1) % poly.length], poly[k]), sub(p, poly[k]));
    pos &&= c >= -1e-9;
    neg &&= c <= 1e-9;
  }
  return pos || neg;
}

// the convex pieces of a butt-footprint stroke: trapezoids, joins, caps
function buttPieces(sp, cap, join, miterLimit = 4) {
  const { verts, closed } = sp;
  const n = verts.length;
  const pieces = [];
  if (n < 2) return pieces;
  const count = closed ? n : n - 1;
  const seg = (k) => {
    const [a, b] = [verts[k], verts[(k + 1) % n]];
    const t = mul(sub(b.p, a.p), 1 / len(sub(b.p, a.p)));
    return { a, b, t, nrm: [-t[1], t[0]] };
  };
  const segs = Array.from({ length: count }, (_, k) => seg(k));
  for (const s of segs) {
    pieces.push([add(s.a.p, mul(s.nrm, s.a.r)), add(s.b.p, mul(s.nrm, s.b.r)), sub(s.b.p, mul(s.nrm, s.b.r)), sub(s.a.p, mul(s.nrm, s.a.r))]);
  }
  for (let k = 0; k < count; k++) {
    if (!closed && k === count - 1) break;
    const [s1, s2] = [segs[k], segs[(k + 1) % count]];
    const v = s1.b;
    if (v.r <= 0) continue;
    for (const side of [1, -1]) {
      const [p, q] = [add(v.p, mul(s1.nrm, side * v.r)), add(v.p, mul(s2.nrm, side * v.r))];
      pieces.push([v.p, p, q]); // the bevel, both sides
      if (join !== "miter") continue;
      // where the two sides meet when carried on, if within the limit
      const d1 = sub(p, add(s1.a.p, mul(s1.nrm, side * s1.a.r)));
      const d2 = sub(add(s2.b.p, mul(s2.nrm, side * s2.b.r)), q);
      const den = cross(d1, d2);
      if (Math.abs(den) < 1e-12) continue;
      const pq = sub(q, p);
      const s = cross(pq, d2) / den;
      const u = cross(d1, pq) / den;
      const tip = add(p, mul(d1, s));
      if (s >= 0 && u >= 0 && len(sub(tip, v.p)) <= miterLimit * v.r) pieces.push([v.p, p, tip, q]);
    }
  }
  if (!closed && cap === "square") {
    for (const [v, s, sign] of [[verts[0], segs[0], -1], [verts[n - 1], segs[count - 1], 1]]) {
      const out = mul(s.t, sign * v.r);
      const [l, r] = [add(v.p, mul(s.nrm, v.r)), sub(v.p, mul(s.nrm, v.r))];
      pieces.push([l, add(l, out), add(r, out), r]);
    }
  }
  return pieces;
}

// one byte per device pixel: 1 where the pixel's centre is ink
function mask({ d, w, cap, join }) {
  const sps = skeletons(d, w);
  const [mw, mh] = [W * ZOOM, H * ZOOM];
  const out = new Uint8Array(mw * mh);
  const paint = (x0, y0, x1, y1, inside) => {
    const [ax, bx] = [Math.max(0, Math.floor(x0 * ZOOM)), Math.min(mw - 1, Math.ceil(x1 * ZOOM))];
    const [ay, by] = [Math.max(0, Math.floor(y0 * ZOOM)), Math.min(mh - 1, Math.ceil(y1 * ZOOM))];
    for (let y = ay; y <= by; y++) {
      for (let x = ax; x <= bx; x++) {
        if (!out[y * mw + x] && inside([(x + 0.5) / ZOOM, (y + 0.5) / ZOOM])) out[y * mw + x] = 1;
      }
    }
  };
  for (const sp of sps) {
    if (join === "round") {
      const n = sp.verts.length;
      const count = sp.closed ? n : n - 1;
      for (let k = 0; k < Math.max(count, 1); k++) {
        const [a, b] = [sp.verts[k], sp.verts[(k + 1) % n]];
        const r = Math.max(a.r, b.r);
        paint(Math.min(a.p[0], b.p[0]) - r, Math.min(a.p[1], b.p[1]) - r, Math.max(a.p[0], b.p[0]) + r, Math.max(a.p[1], b.p[1]) + r, (p) => inCapsule(p, a, b));
      }
    } else {
      for (const poly of buttPieces(sp, cap, join)) {
        const xs = poly.map((p) => p[0]), ys = poly.map((p) => p[1]);
        paint(Math.min(...xs), Math.min(...ys), Math.max(...xs), Math.max(...ys), (p) => inConvex(p, poly));
      }
    }
  }
  return out;
}

// the mask grown or shrunk by `r` pixels: 1 where every (shrunk) or any
// (grown) pixel within `r` is ink
function spread(src, r, grow) {
  const [mw, mh] = [W * ZOOM, H * ZOOM];
  const reach = Math.ceil(r);
  const out = new Uint8Array(mw * mh);
  for (let y = 0; y < mh; y++) {
    for (let x = 0; x < mw; x++) {
      let hit = grow ? 0 : 1;
      for (let dy = -reach; dy <= reach && hit === (grow ? 0 : 1); dy++) {
        for (let dx = -reach; dx <= reach; dx++) {
          if (dx * dx + dy * dy > r * r) continue;
          const [xx, yy] = [x + dx, y + dy];
          const v = xx < 0 || yy < 0 || xx >= mw || yy >= mh ? 0 : src[yy * mw + xx];
          if (grow ? v : !v) { hit = grow ? 1 : 0; break; }
        }
      }
      out[y * mw + x] = hit;
    }
  }
  return out;
}

// ── the renders ──────────────────────────────────────────────────────────────
const page = ({ d, w, cap, join }) =>
  `<svg xmlns="http://www.w3.org/2000/svg" xmlns:x="https://xsvg.visioncortex.org" viewBox="0 0 ${W} ${H}" width="${W}" height="${H}"><rect width="${W}" height="${H}" fill="#fff"/><path d="${d}" x:w="${w.join(" ")}" fill="none" stroke="#000" stroke-linecap="${cap}" stroke-linejoin="${join}"/></svg>`;

function cli(args, source, name) {
  const file = join(tmp, `${name}.xsvg`);
  writeFileSync(file, source);
  return execFileSync("./target/release/xsvg", [...args, file], { encoding: "utf8" });
}
// ink per device pixel, 0…1, of a compiled document
function render(svg, name) {
  const file = join(tmp, `${name}.svg`);
  writeFileSync(file, svg);
  execFileSync("resvg", ["--zoom", String(ZOOM), file, join(tmp, `${name}.png`)]);
  const png = PNG.sync.read(readFileSync(join(tmp, `${name}.png`)));
  const ink = new Float32Array(png.width * png.height);
  for (let k = 0; k < ink.length; k++) ink[k] = 1 - png.data[k * 4] / 255;
  return ink;
}

let failed = 0;
for (const [name, c] of Object.entries(cases)) {
  const source = page(c);
  const truth = mask(c);
  const forms = {
    compiled: cli(["--no-plugins"], source, name),
    outlined: cli(["--no-plugins"], cli(["--no-plugins", "--to-path", String(Buffer.byteLength(source.slice(0, source.indexOf("<path"))))], source, name), `${name}-outlined`),
  };
  const report = [];
  for (const [form, svg] of Object.entries(forms)) {
    if (svg.includes("x:w=") || svg.includes("<!-- xsvg")) {
      report.push(`${form}: not lowered`);
      failed++;
      continue;
    }
    const ink = render(svg, `${name}-${form}`);
    const [sure, maybe] = [spread(truth, MARGIN[form], false), spread(truth, MARGIN[form], true)];
    let missing = 0, extra = 0, area = 0;
    for (let k = 0; k < ink.length; k++) {
      area += truth[k];
      if (sure[k] && ink[k] < 0.5) missing++;
      if (!maybe[k] && ink[k] >= 0.5) extra++;
    }
    const ok = missing === 0 && extra === 0 && area > 0;
    if (!ok) {
      failed++;
      // what went where: black agreed, red missing, blue extra
      const diff = new PNG({ width: W * ZOOM, height: H * ZOOM });
      for (let k = 0; k < ink.length; k++) {
        const [m, e] = [sure[k] && ink[k] < 0.5, !maybe[k] && ink[k] >= 0.5];
        const rgb = m ? [220, 30, 30] : e ? [30, 60, 220] : truth[k] ? [0, 0, 0] : [255, 255, 255];
        diff.data.set([...rgb, 255], k * 4);
      }
      writeFileSync(join(tmp, `${name}-${form}-diff.png`), PNG.sync.write(diff));
    }
    report.push(`${form} ${ok ? "✓" : `✗ ${missing} px missing, ${extra} px extra — ${tmp}/${name}-${form}-diff.png`}`);
  }
  // the outline is curves where the stroke is curved, and one layer deep
  const d = forms.outlined.match(/fill-rule="nonzero"[^>]* d="([^"]+)"/)?.[1] ?? "";
  if (/[Aa]/.test(d)) {
    report.push("outlined: arcs left in the clean outline");
    failed++;
  }
  console.log(`${report.every((r) => r.includes("✓")) ? "✓" : "✗"} ${name}: ${report.join("; ")}`);
}

if (failed) {
  console.log(`vstroke-raster: ${failed} check(s) failed`);
  process.exit(1);
}
console.log(`vstroke-raster: ${Object.keys(cases).length} strokes match their pixel mask, compiled and outlined`);
