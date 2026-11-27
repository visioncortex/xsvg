//! Variable-width strokes (§7.10): `x:w` on a path lowers the stroke to the
//! outline of what it covers ([`crate::vstroke`]), painted as a fill.

use super::mesh::{push_attr, split_style, PAINT_ATTRS, SHAPE_GEOMETRY};
use super::*;
use crate::vstroke::{vstroke_outline_svg_path, vstroke_svg_path, VCap, VJoin, VStrokeStyle};

const UNREADABLE: &str = "<!-- xsvg: x:w needs a list of widths; stroke left as authored -->";
const NO_OUTLINE: &str = "<!-- xsvg: x:w stroke could not be outlined; left as authored -->";

/// The elements whose anchors a width list can pair with.
fn bears_widths(node: roxmltree::Node) -> bool {
    node.tag_name().namespace() == Some(SVG_NS)
        && matches!(
            node.tag_name().name(),
            "path" | "line" | "polyline" | "polygon"
        )
}

/// A paint property as the element sees it: its own `style` declaration, its
/// own attribute, or the nearest ancestor's.
fn paint_prop<'a>(node: roxmltree::Node<'a, 'a>, name: &str) -> Option<&'a str> {
    node.ancestors()
        .filter(|n| n.is_element())
        .find_map(|n| super::refs::style_decl(n, name).or_else(|| n.attribute(name)))
}

/// The width list of an element that carries `x:w`: `None` without the
/// attribute, `Some(None)` when it does not read as widths.
fn width_list(node: roxmltree::Node, ctx: &Ctx) -> Option<Option<Vec<f64>>> {
    if !bears_widths(node) {
        return None;
    }
    let spec = ctx.resolve_var(node.attribute((XSVG_NS, "w"))?);
    let tokens: Vec<&str> = spec
        .split(|c: char| c == ',' || c.is_whitespace())
        .filter(|t| !t.is_empty())
        .collect();
    let widths: Vec<f64> = tokens
        .iter()
        .filter_map(|t| t.parse::<f64>().ok().filter(|v| v.is_finite()))
        .collect();
    Some((!widths.is_empty() && widths.len() == tokens.len()).then_some(widths))
}

/// The outline of `node`'s variable-width stroke along `d`, under its
/// `stroke-linecap`, `stroke-linejoin` and `stroke-miterlimit`: path data to
/// fill nonzero. `None` when the element has no `x:w`; `Some(Err)` is the
/// marker for a stroke that could not be outlined.
pub(super) fn variable_stroke(
    node: roxmltree::Node,
    d: &str,
    ctx: &Ctx,
) -> Option<Result<String, &'static str>> {
    stroke_outline(node, d, false, ctx)
}

/// [`variable_stroke`], or with `clean` the outline a person can edit: simple
/// loops refit to curves, where the render's contour crosses itself.
fn stroke_outline(
    node: roxmltree::Node,
    d: &str,
    clean: bool,
    ctx: &Ctx,
) -> Option<Result<String, &'static str>> {
    let Some(widths) = width_list(node, ctx)? else {
        return Some(Err(UNREADABLE));
    };
    let prop = |name: &str| paint_prop(node, name).map(|v| ctx.resolve_var(v).trim().to_string());
    let style = VStrokeStyle {
        cap: match prop("stroke-linecap").as_deref() {
            Some("round") => VCap::Round,
            Some("square") => VCap::Square,
            _ => VCap::Butt,
        },
        join: match prop("stroke-linejoin").as_deref() {
            Some("round") => VJoin::Round,
            Some("bevel") => VJoin::Bevel,
            _ => VJoin::Miter,
        },
        miter_limit: prop("stroke-miterlimit")
            .and_then(|v| parse_num(&v))
            .filter(|v| v.is_finite())
            .unwrap_or(4.0),
    };
    let tolerance = ctx.quality.tolerance();
    let outline = if clean {
        vstroke_outline_svg_path(d, &widths, style, tolerance)
    } else {
        vstroke_svg_path(d, &widths, style, tolerance)
    };
    Some(outline.ok_or(NO_OUTLINE))
}

/// The element's own geometry as path data, a polyline left open.
fn skeleton_d(node: roxmltree::Node, ctx: &Ctx) -> Option<String> {
    let mut d = shape_to_path_d(node, ctx)?;
    if node.tag_name().name() == "polyline" && corner_spec(node, ctx.theme).is_none() {
        if let Some(open) = d.strip_suffix('Z') {
            d = open.trim_end().to_string();
        }
    }
    Some(d)
}

/// Lower a stroked element that carries `x:w`: its fill, if it has one, as
/// the path it was, and over it the stroke's outline filled with the stroke's
/// paint. Returns `false`, having written at most a marker, when there is
/// nothing to lower and the element should be emitted as authored.
pub(super) fn emit_vstroke(node: roxmltree::Node, out: &mut String, ctx: &Ctx) -> bool {
    // a harvest wants the path's own geometry, a clip ignores strokes, and
    // `to_path` writes source: only the element it converts is outlined
    if ctx.clip_geometry.get() || ctx.paint_live.get() || ctx.to_path.get() {
        return false;
    }
    lower(node, out, false, ctx)
}

/// Convert to path (docs/Incremental.md §11) for an element with a
/// variable-width stroke: the same markup as the render's, as source — paints
/// with their tokens, the editor's own `x:` attributes kept — and the stroke
/// as its clean outline, `x:w` and the stroke properties spent. `false` when
/// the element has no such stroke and converts as the shape it is.
pub(super) fn emit_vstroke_as_path(node: roxmltree::Node, out: &mut String, ctx: &Ctx) -> bool {
    lower(node, out, true, ctx)
}

fn lower(node: roxmltree::Node, out: &mut String, as_source: bool, ctx: &Ctx) -> bool {
    if !bears_widths(node) || node.attribute((XSVG_NS, "w")).is_none() {
        return false;
    }
    let prop = |name: &str| paint_prop(node, name).map(|v| ctx.resolve_var(v).trim().to_string());
    let Some(stroke) = prop("stroke").filter(|v| v != "none") else {
        return false; // no stroke to vary
    };
    let Some(shape_d) = skeleton_d(node, ctx) else {
        return false;
    };
    let outline = match stroke_outline(node, &shape_d, as_source, ctx) {
        Some(Ok(d)) => d,
        Some(Err(why)) => {
            // source takes no markers: the element converts as its shape
            if !as_source {
                out.push_str(why);
            }
            return false;
        }
        None => return false,
    };
    // a stroke that covers nothing has no outline to convert to: the element
    // converts as the shape it is
    if as_source && outline.is_empty() {
        return false;
    }
    let fill = prop("fill");
    let has_fill = fill.as_deref() != Some("none");

    // source keeps its `filter` as written; a render lowers it
    let filter = if as_source {
        node.attribute("filter")
            .map(|f| {
                let mut attr = String::new();
                push_attr(&mut attr, "filter", f);
                attr
            })
            .unwrap_or_default()
    } else {
        effect_attr(node, out, ctx, || {
            svg_path_bbox(if outline.is_empty() {
                &shape_d
            } else {
                &outline
            })
        })
    };
    let (_, group_style) = split_style(node.attribute("style").unwrap_or(""));
    let open = |out: &mut String, tag: &str| {
        out.push('<');
        out.push_str(tag);
        let mut skip = [SHAPE_GEOMETRY, PAINT_ATTRS].concat();
        skip.extend(["filter", "style"]);
        copy_attrs(node, out, &skip, ctx);
        if !group_style.is_empty() {
            push_attr(out, "style", &ctx.resolve_var(&group_style));
        }
        if as_source {
            // the editor's own attributes; the widths and the corners are
            // spent on the outline
            for a in node.attributes().filter(|a| {
                a.namespace() == Some(XSVG_NS)
                    && !matches!(a.name(), "w" | "corners" | "corner-style")
            }) {
                push_attr(out, &format!("x:{}", a.name()), a.value());
            }
        } else {
            out.push_str(&ctx.carry_x(node));
        }
        out.push_str(&filter);
        out.push_str(&pos_attr(node, ctx));
    };
    // the stroke, as the fill it now is: its own paint and opacity, nonzero
    // whatever the element's fill rule, and no stroke of its own
    let stroke_paint = |out: &mut String| {
        push_attr(out, "fill", &stroke);
        match prop("stroke-opacity") {
            Some(o) => push_attr(out, "fill-opacity", &o),
            None if prop("fill-opacity").is_some() => push_attr(out, "fill-opacity", "1"),
            None => {}
        }
        out.push_str(" fill-rule=\"nonzero\" stroke=\"none\"");
        out.push_str(&format!(" d=\"{outline}\"/>"));
    };
    if !has_fill {
        open(out, "path");
        stroke_paint(out);
        return true;
    }
    open(out, "g");
    out.push_str("><path");
    for name in ["fill", "fill-opacity", "fill-rule"] {
        if let Some(v) = prop(name) {
            push_attr(out, name, &v);
        }
    }
    out.push_str(&format!(" stroke=\"none\" d=\"{shape_d}\"/>"));
    if !outline.is_empty() {
        out.push_str("<path");
        stroke_paint(out);
    }
    out.push_str("</g>");
    true
}
