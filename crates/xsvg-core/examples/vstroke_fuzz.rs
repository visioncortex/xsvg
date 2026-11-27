//! A seeded fuzz of the variable-width stroker (`xsvg_core::vstroke`,
//! Specification §7.10). Run by hand:
//!
//! ```text
//! cargo run --release -p xsvg-core --example vstroke_fuzz -- --count 200000
//! cargo run --release -p xsvg-core --example vstroke_fuzz -- --seed 4389 --count 1 --show
//! ```
//!
//! `--seed N` is the first case (default 1), `--count N` how many (default
//! 20000), `--budget-secs N` stops early (default 300), `--mem-mib N` caps
//! the process's heap (default 1024), `--out DIR` is where failing cases are
//! written (default `target/vstroke-fuzz`), `--show` prints each case and its
//! output, `--stages` times each stage of the clean outline for the first
//! case (to see where a hang is). Case `seed` is the same case on every run
//! and machine.
//!
//! The claim under test is **validity, not looks**: any valid path, any list
//! of finite widths and any style must come back as valid path data of sane
//! size, from both the render's contour and convert-to-path's clean outline.
//! Each is a `kind` in the report:
//!
//! | kind | meaning |
//! |---|---|
//! | `panic` | the stroker panicked |
//! | `hang` | no answer within 20 s (the run stops there: the case is printed) |
//! | `oom` | the heap passed `--mem-mib` (the run aborts: the case is printed) |
//! | `declined` | `None` for input that is valid and of ordinary size |
//! | `unparseable` | the output is not path data |
//! | `non-finite` | a coordinate that is not a number |
//! | `open` | a contour that is not closed (`M` and `Z` counts differ) |
//! | `runaway` | geometry further from the skeleton than any cap or miter reaches |
//! | `bloated` | far more output than the path has vertices to account for |
//! | `slow` | over 2 s (reported, not a failure) |
//!
//! Whether the outline is the *right* region is the unit tests' job (checked
//! against the exact distance field) and the render check's
//! (`npm run check:vstroke`).

use std::alloc::{GlobalAlloc, Layout, System};
use std::fmt::Write as _;
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::mpsc;
use std::time::{Duration, Instant};
use xsvg_core::kurbo::{BezPath, PathEl, Rect, Shape};
use xsvg_core::{vstroke_outline_svg_path, vstroke_svg_path, VCap, VJoin, VStrokeStyle};

/// The heap, counted: past the cap the process says which case it was on and
/// aborts, rather than taking the machine's memory with it.
struct Capped;
static IN_USE: AtomicUsize = AtomicUsize::new(0);
static CAP: AtomicUsize = AtomicUsize::new(usize::MAX);
static CURRENT_SEED: AtomicU64 = AtomicU64::new(0);

unsafe impl GlobalAlloc for Capped {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        let now = IN_USE.fetch_add(layout.size(), Ordering::Relaxed) + layout.size();
        if now > CAP.load(Ordering::Relaxed) {
            // no allocation from here on: a fixed message, then abort
            let seed = CURRENT_SEED.load(Ordering::Relaxed);
            let mut digits = [0u8; 20];
            let mut at = digits.len();
            let mut n = seed;
            loop {
                at -= 1;
                digits[at] = b'0' + (n % 10) as u8;
                n /= 10;
                if n == 0 {
                    break;
                }
            }
            use std::io::Write;
            let mut err = std::io::stderr();
            let _ = err.write_all(b"vstroke-fuzz: oom - heap passed --mem-mib on seed ");
            let _ = err.write_all(&digits[at..]);
            let _ = err.write_all(b"\n");
            std::process::abort();
        }
        unsafe { System.alloc(layout) }
    }
    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        IN_USE.fetch_sub(layout.size(), Ordering::Relaxed);
        unsafe { System.dealloc(ptr, layout) }
    }
}

#[global_allocator]
static HEAP: Capped = Capped;

static LAST_PANIC: std::sync::Mutex<String> = std::sync::Mutex::new(String::new());

struct Rng(u64);
impl Rng {
    fn new(seed: u64) -> Self {
        Self(seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) ^ 0xD1B5_4A32_D192_ED03)
    }
    fn u64(&mut self) -> u64 {
        // splitmix64
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }
    fn unit(&mut self) -> f64 {
        (self.u64() >> 11) as f64 / (1u64 << 53) as f64
    }
    fn below(&mut self, n: usize) -> usize {
        (self.u64() % n as u64) as usize
    }
    fn chance(&mut self, p: f64) -> bool {
        self.unit() < p
    }
}

struct Case {
    d: String,
    widths: Vec<f64>,
    style: VStrokeStyle,
    tolerance: f64,
}

impl Case {
    fn describe(&self) -> String {
        format!(
            "d=\"{}\"\nwidths={:?}\nstyle={:?}\ntolerance={}",
            self.d, self.widths, self.style, self.tolerance
        )
    }
}

fn num(v: f64) -> String {
    let s = format!("{v:.6}");
    let s = s.trim_end_matches('0').trim_end_matches('.');
    if s.is_empty() || s == "-" || s == "-0" {
        "0".to_string()
    } else {
        s.to_string()
    }
}

/// One valid path with its widths: every command SVG has, absolute and
/// relative, several subpaths, at ordinary, tiny, huge and far-off scales,
/// salted with the degenerate — repeated points, zero-length curves, straight
/// reversals, widths of zero and widths far larger than the path.
fn case(seed: u64) -> Case {
    let mut r = Rng::new(seed);
    let scale = match r.below(10) {
        0 => 1e-4,
        1 => 0.05,
        2 => 1e4,
        3 => 1e7,
        _ => 10.0 + r.unit() * 400.0,
    };
    let origin = match r.below(8) {
        0 => 1e6,
        1 => -1e8,
        _ => 0.0,
    };
    // a small lattice some of the time, so points coincide and line up
    let snap = r.chance(0.3);
    let coord = |r: &mut Rng| {
        let v = if snap {
            r.below(5) as f64 / 4.0
        } else {
            r.unit()
        };
        origin + v * scale
    };
    let mut d = String::new();
    let mut anchors = 0usize;
    for _ in 0..1 + r.below(3) {
        let (mut cx, mut cy) = (coord(&mut r), coord(&mut r));
        let _ = write!(d, "M{} {}", num(cx), num(cy));
        anchors += 1;
        for _ in 0..r.below(9) {
            let rel = r.chance(0.3);
            // a point as the command writes it, and where it is
            let pt = |r: &mut Rng, cx: f64, cy: f64| {
                let (x, y) = if r.chance(0.08) {
                    (cx, cy) // the same point again
                } else {
                    (coord(r), coord(r))
                };
                if rel {
                    (x - cx, y - cy, x, y)
                } else {
                    (x, y, x, y)
                }
            };
            let letter = |c: char| if rel { c.to_ascii_lowercase() } else { c };
            match r.below(10) {
                0..=2 => {
                    let p = pt(&mut r, cx, cy);
                    let _ = write!(d, "{}{} {}", letter('L'), num(p.0), num(p.1));
                    (cx, cy) = (p.2, p.3);
                }
                3 => {
                    let p = pt(&mut r, cx, cy);
                    let _ = write!(d, "{}{}", letter('H'), num(p.0));
                    cx = p.2;
                }
                4 => {
                    let p = pt(&mut r, cx, cy);
                    let _ = write!(d, "{}{}", letter('V'), num(p.1));
                    cy = p.3;
                }
                5 | 6 => {
                    let (a, b, p) = (pt(&mut r, cx, cy), pt(&mut r, cx, cy), pt(&mut r, cx, cy));
                    let _ = write!(
                        d,
                        "{}{} {} {} {} {} {}",
                        letter('C'),
                        num(a.0),
                        num(a.1),
                        num(b.0),
                        num(b.1),
                        num(p.0),
                        num(p.1)
                    );
                    (cx, cy) = (p.2, p.3);
                }
                7 => {
                    let (a, p) = (pt(&mut r, cx, cy), pt(&mut r, cx, cy));
                    if r.chance(0.4) {
                        let _ = write!(d, "{}{} {}", letter('T'), num(p.0), num(p.1));
                    } else {
                        let _ = write!(
                            d,
                            "{}{} {} {} {}",
                            letter('Q'),
                            num(a.0),
                            num(a.1),
                            num(p.0),
                            num(p.1)
                        );
                    }
                    (cx, cy) = (p.2, p.3);
                }
                8 => {
                    let p = pt(&mut r, cx, cy);
                    let (rx, ry) = (r.unit() * scale, r.unit() * scale * r.unit());
                    let _ = write!(
                        d,
                        "{}{} {} {} {} {} {} {}",
                        letter('A'),
                        num(rx),
                        num(ry),
                        num(r.unit() * 360.0),
                        r.below(2),
                        r.below(2),
                        num(p.0),
                        num(p.1)
                    );
                    (cx, cy) = (p.2, p.3);
                }
                _ => {
                    let (b, p) = (pt(&mut r, cx, cy), pt(&mut r, cx, cy));
                    let _ = write!(
                        d,
                        "{}{} {} {} {}",
                        letter('S'),
                        num(b.0),
                        num(b.1),
                        num(p.0),
                        num(p.1)
                    );
                    (cx, cy) = (p.2, p.3);
                }
            }
            anchors += 1;
        }
        if r.chance(0.3) {
            d.push(if r.chance(0.5) { 'Z' } else { 'z' });
        }
    }
    let count = match r.below(5) {
        0 => 1,
        1 => anchors + r.below(4),
        2 => 1 + r.below(anchors),
        _ => anchors,
    };
    let widths = (0..count)
        .map(|_| match r.below(12) {
            0 => 0.0,
            1 => -r.unit() * scale,
            2 => scale * 50.0 * r.unit(),
            3 => scale * 1e-6,
            _ => scale * 0.3 * r.unit() * r.unit(),
        })
        .collect();
    let style = VStrokeStyle {
        cap: [VCap::Butt, VCap::Round, VCap::Square][r.below(3)],
        join: [VJoin::Round, VJoin::Round, VJoin::Bevel, VJoin::Miter][r.below(4)],
        miter_limit: [1.0, 4.0, 10.0, 0.0, 100.0][r.below(5)],
    };
    Case {
        d,
        widths,
        style,
        tolerance: [1.0, 0.1, 0.02][r.below(3)],
    }
}

/// What is wrong with `out` as a stroke, if anything: `kind: detail`.
fn fault(out: &str, reach: Rect, vertices: usize) -> Option<String> {
    if out.is_empty() {
        return None; // a stroke that covers nothing
    }
    let path = match BezPath::from_svg(out) {
        Ok(p) => p,
        Err(e) => return Some(format!("unparseable: {e}")),
    };
    let finite = path.elements().iter().all(|el| match *el {
        PathEl::MoveTo(p) | PathEl::LineTo(p) => p.is_finite(),
        PathEl::QuadTo(a, p) => a.is_finite() && p.is_finite(),
        PathEl::CurveTo(a, b, p) => a.is_finite() && b.is_finite() && p.is_finite(),
        PathEl::ClosePath => true,
    });
    if !finite || out.contains("NaN") || out.contains("inf") {
        return Some("non-finite: a coordinate is not a number".into());
    }
    let (m, z) = (
        out.matches(['M', 'm']).count(),
        out.matches(['Z', 'z']).count(),
    );
    if m != z {
        return Some(format!("open: {m} M, {z} Z"));
    }
    let bb = path.bounding_box();
    if !bb.is_finite() || bb.union(reach) != reach {
        return Some(format!("runaway: {bb:?} outside {reach:?}"));
    }
    // a handful of commands per vertex and side, and the arcs of a join
    let allowance = 4096 + vertices * 600;
    if out.len() > allowance {
        return Some(format!(
            "bloated: {} bytes for about {vertices} vertices",
            out.len()
        ));
    }
    None
}

/// Everything wrong with one case, as `(kind, detail)`.
fn check(case: &Case) -> Vec<(String, String)> {
    let mut found = Vec::new();
    let Ok(skeleton) = BezPath::from_svg(&case.d) else {
        found.push(("generator".into(), "the case is not a valid path".into()));
        return found;
    };
    // How far the stroke can reach: the skeleton's box, out by the widest
    // half width times the longest miter or the corner of a square cap, plus
    // the tolerance and the output's rounding.
    // (every point the path names: its curves lie within their controls)
    let mut hull = Rect::new(f64::MAX, f64::MAX, f64::MIN, f64::MIN);
    for el in skeleton.elements() {
        let mut grow = |p: xsvg_core::kurbo::Point| hull = hull.union_pt(p);
        match *el {
            PathEl::MoveTo(p) | PathEl::LineTo(p) => grow(p),
            PathEl::QuadTo(a, p) => {
                grow(a);
                grow(p)
            }
            PathEl::CurveTo(a, b, p) => {
                grow(a);
                grow(b);
                grow(p)
            }
            PathEl::ClosePath => {}
        }
    }
    let widest = case.widths.iter().fold(0.0f64, |m, w| m.max(*w)) * 0.5;
    let size = hull.width().hypot(hull.height()) + widest * 2.0;
    let slack = widest * case.style.miter_limit.max(1.5) + case.tolerance + size * 1e-4 + 0.01;
    let reach = hull.inflate(slack, slack);
    // about how many vertices the flattened skeleton can have
    let per_curve = (size / case.tolerance).max(1.0).sqrt() as usize + 8;
    let vertices = skeleton.elements().len() * per_curve;
    // Valid input of ordinary size must be answered. Output is written to
    // three decimals, so a skeleton under a unit across, or a stroke thinner
    // than the tolerance, may honestly come to nothing.
    let span = hull.width().hypot(hull.height());
    let anchors = skeleton
        .elements()
        .iter()
        .filter(|el| !matches!(el, PathEl::ClosePath))
        .count();
    let used = &case.widths[..case.widths.len().min(anchors.max(1))];
    let ordinary =
        (1.0..1e6).contains(&span) && size < 1e6 && used.iter().any(|w| *w >= case.tolerance * 4.0);

    type Stroker = fn(&str, &[f64], VStrokeStyle, f64) -> Option<String>;
    let passes: [(&str, Stroker); 2] = [
        ("contour", vstroke_svg_path),
        ("outline", vstroke_outline_svg_path),
    ];
    for (name, stroker) in passes {
        let started = Instant::now();
        let result =
            std::panic::catch_unwind(|| stroker(&case.d, &case.widths, case.style, case.tolerance));
        let took = started.elapsed();
        match result {
            Err(_) => {
                let said = LAST_PANIC.lock().map(|m| m.clone()).unwrap_or_default();
                found.push(("panic".into(), format!("{name}: {said}")))
            }
            Ok(None) if ordinary => found.push(("declined".into(), name.into())),
            Ok(None) => {}
            Ok(Some(out)) => {
                if let Some(why) = fault(&out, reach, vertices) {
                    let (kind, detail) = why.split_once(": ").unwrap_or((&why, ""));
                    found.push((kind.to_string(), format!("{name}: {detail}")));
                }
            }
        }
        if took > Duration::from_secs(2) {
            found.push(("slow".into(), format!("{name}: {took:?}")));
        }
    }
    found
}

/// Time each stage of the clean outline for `case`, printing as it goes, so
/// a stage that never returns is the last one named.
fn stages(case: &Case) {
    use std::io::Write;
    use xsvg_core::{boolean_svg_paths, BoolOp, BoolOperand};
    let started = Instant::now();
    let mark = |what: &str| {
        println!("{:>10.1?}  {what}", started.elapsed());
        let _ = std::io::stdout().flush();
    };
    mark("start");
    let contour = vstroke_svg_path(&case.d, &case.widths, case.style, case.tolerance);
    mark(&format!(
        "render contour: {:?} bytes",
        contour.as_ref().map(String::len)
    ));
    // the clean outline's own steps, in the frame it works in: at the origin,
    // scaled so its tolerance is a tenth of a unit, a quarter to each step
    let Ok(mut skeleton) = BezPath::from_svg(&case.d) else {
        return;
    };
    let bb = skeleton.bounding_box();
    let widest = case.widths.iter().fold(0.0f64, |m, w| m.max(*w));
    let asked = case
        .tolerance
        .max((bb.width().hypot(bb.height()) + widest) * 8e-6);
    let scale = 0.1 / asked;
    skeleton.apply_affine(
        xsvg_core::kurbo::Affine::scale(scale)
            * xsvg_core::kurbo::Affine::translate((-bb.x0, -bb.y0)),
    );
    let widths: Vec<f64> = case.widths.iter().map(|w| w * scale).collect();
    let tolerance = 0.1;
    mark(&format!("working scale {scale}"));
    let contour = vstroke_svg_path(&skeleton.to_svg(), &widths, case.style, tolerance * 0.25);
    mark(&format!(
        "contour at a quarter of the tolerance: {:?} bytes",
        contour.as_ref().map(String::len)
    ));
    let Some(contour) = contour.filter(|c| !c.is_empty()) else {
        return;
    };
    let operand = BoolOperand {
        paths: vec![&contour],
        even_odd: false,
    };
    let simple = boolean_svg_paths(&[operand], BoolOp::Union, tolerance * 0.25);
    mark(&format!(
        "union: {:?} bytes",
        simple.as_ref().map(String::len)
    ));
    let Some(polygons) = simple.and_then(|s| BezPath::from_svg(&s).ok()) else {
        return;
    };
    mark(&format!("polygons: {} elements", polygons.elements().len()));
    let fitted = xsvg_core::refit(&polygons, tolerance * 0.25);
    mark(&format!("refit: {} elements", fitted.elements().len()));
    let outline = vstroke_outline_svg_path(&case.d, &case.widths, case.style, case.tolerance);
    mark(&format!(
        "clean outline: {:?} bytes",
        outline.as_ref().map(String::len)
    ));
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let value = |flag: &str| {
        args.iter()
            .position(|a| a == flag)
            .and_then(|i| args.get(i + 1))
            .cloned()
    };
    let number =
        |flag: &str, default: u64| value(flag).and_then(|v| v.parse().ok()).unwrap_or(default);
    let seed = number("--seed", 1);
    let count = number("--count", 20_000);
    let budget = Duration::from_secs(number("--budget-secs", 300));
    let out_dir = value("--out").unwrap_or_else(|| "target/vstroke-fuzz".into());
    let show = args.iter().any(|a| a == "--show");

    // a panic is a finding, not the end of the run: its message is kept for
    // the report instead of printed
    std::panic::set_hook(Box::new(|info| {
        if let Ok(mut slot) = LAST_PANIC.lock() {
            *slot = info.to_string().replace('\n', " ");
        }
    }));
    std::fs::create_dir_all(&out_dir).expect("the output directory");
    CAP.store(
        (number("--mem-mib", 1024) as usize).saturating_mul(1 << 20),
        Ordering::Relaxed,
    );

    if args.iter().any(|a| a == "--stages") {
        CURRENT_SEED.store(seed, Ordering::Relaxed);
        let c = case(seed);
        println!("seed {seed}\n{}", c.describe());
        let (done, wait) = mpsc::channel::<()>();
        std::thread::spawn(move || {
            stages(&c);
            let _ = done.send(());
        });
        if wait
            .recv_timeout(budget.min(Duration::from_secs(30)))
            .is_err()
        {
            println!("vstroke-fuzz: the stage after the last one named did not return");
            std::process::exit(2);
        }
        return;
    }

    // the cases run on a worker so that one that never returns is caught
    let (tx, rx) = mpsc::channel::<Vec<(String, String)>>();
    let (ask, next) = mpsc::channel::<u64>();
    std::thread::spawn(move || {
        while let Ok(s) = next.recv() {
            if tx.send(check(&case(s))).is_err() {
                break;
            }
        }
    });

    let started = Instant::now();
    let mut tally: std::collections::BTreeMap<String, (u64, u64)> = Default::default();
    let mut ran = 0u64;
    for s in seed..seed.saturating_add(count) {
        if started.elapsed() > budget {
            break;
        }
        CURRENT_SEED.store(s, Ordering::Relaxed);
        ask.send(s).expect("the worker");
        let Ok(found) = rx.recv_timeout(Duration::from_secs(20)) else {
            let text = format!("seed {s}: hang\n{}\n", case(s).describe());
            let _ = std::fs::write(format!("{out_dir}/{s}.txt"), &text);
            println!("{text}vstroke-fuzz: case {s} did not return within 20 s — stopped");
            std::process::exit(2);
        };
        ran += 1;
        if show {
            let c = case(s);
            println!("seed {s}\n{}", c.describe());
            println!(
                "contour: {:?}",
                vstroke_svg_path(&c.d, &c.widths, c.style, c.tolerance)
            );
            println!(
                "outline: {:?}",
                vstroke_outline_svg_path(&c.d, &c.widths, c.style, c.tolerance)
            );
        }
        if !found.is_empty() {
            let mut text = format!("seed {s}\n{}\n", case(s).describe());
            for (kind, detail) in &found {
                let _ = writeln!(text, "{kind}: {detail}");
                tally.entry(kind.clone()).or_insert((0, s)).0 += 1;
            }
            let _ = std::fs::write(format!("{out_dir}/{s}.txt"), text);
        }
    }
    let failures: u64 = tally
        .iter()
        .filter(|(kind, _)| kind.as_str() != "slow")
        .map(|(_, (n, _))| n)
        .sum();
    for (kind, (n, first)) in &tally {
        println!("{kind:>12}: {n}  (first: seed {first})");
    }
    println!(
        "vstroke-fuzz: {ran} cases from seed {seed} in {:.1?}, {failures} failing{}",
        started.elapsed(),
        if tally.is_empty() {
            String::new()
        } else {
            format!(" — see {out_dir}/")
        }
    );
    if failures > 0 {
        std::process::exit(1);
    }
}
