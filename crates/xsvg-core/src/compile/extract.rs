//! Standalone artboard extraction. Work in original document order and retain
//! authored XML slices (including namespace declarations, text and CDATA).
use super::{
    baked_refs, check_nesting_depth, session::parse_document, visible, MAX_NESTING_DEPTH, SVG_NS,
    XSVG_NS,
};
use roxmltree::Node;
use std::collections::{HashMap, HashSet};

/// Extract the selected authored artboards, identified by opening-tag byte
/// offsets. A root offset represents a plain SVG with no authored boards.
/// A supplied frame is in document coordinates and may come from host layout.
pub fn extract_artboards(
    source: &str,
    offsets: &[usize],
    frame: Option<[f64; 4]>,
    transparent: bool,
) -> Result<String, String> {
    if offsets.is_empty() {
        return Err("Select an artboard to export.".into());
    }
    if let Some([x, y, w, h]) = frame {
        if ![x, y, w, h].iter().all(|n| n.is_finite()) || w <= 0. || h <= 0. {
            return Err("Invalid export frame.".into());
        }
    }
    extract(source, Some(offsets), frame, transparent, true)
}

/// Trim unused definitions after lowering. A shape needed only to bake a
/// boolean or a mesh no longer needs to travel with the compiled output.
pub fn trim_svg_definitions(source: &str) -> Result<String, String> {
    extract(source, None, None, false, false)
}

/// Trim an authored document after an embedder has inlined linked drawings.
pub fn trim_xsvg_definitions(source: &str) -> Result<String, String> {
    extract(source, None, None, false, true)
}

fn board(n: Node) -> bool {
    n.parent_element() == Some(n.document().root_element())
        && n.has_tag_name((SVG_NS, "g"))
        && n.has_attribute((XSVG_NS, "artboard"))
}

fn extract(
    source: &str,
    offsets: Option<&[usize]>,
    frame: Option<[f64; 4]>,
    transparent: bool,
    authored: bool,
) -> Result<String, String> {
    check_nesting_depth(source, MAX_NESTING_DEPTH)?;
    let doc = parse_document(source).map_err(|e| e.to_string())?;
    let root = doc.root_element();
    let selected: HashSet<_> = offsets.unwrap_or_default().iter().copied().collect();
    let mut found = HashSet::new();
    let mut parked = HashSet::new();
    let mut ids = HashMap::new();
    let mut pending = Vec::new();
    for n in visible(root).filter(Node::is_element) {
        if let Some(id) = n.attribute("id") {
            ids.entry(id.to_owned()).or_insert(n.id());
        }
        if offsets.is_some() && (board(n) || n == root) {
            if selected.contains(&n.range().start) {
                found.insert(n.range().start);
            } else if board(n) {
                parked.insert(n.id());
            }
        }
        if n.has_tag_name((SVG_NS, "style"))
            || n.has_tag_name((XSVG_NS, "theme"))
            || n.has_tag_name((XSVG_NS, "import"))
        {
            pending.push((n, true));
        }
    }
    if selected != found {
        return Err("An export artboard is unavailable.".into());
    }
    // The root stands for a drawing with no boards. In one that has them it
    // would park every board and export nothing.
    if selected.contains(&root.range().start) && root.children().any(board) {
        return Err("Select an artboard to export.".into());
    }

    // Start with all artwork that can paint, plus document-wide declarations.
    // A dependency pulled from an omitted board stays under its ancestor tags.
    // Escaped CSS identifiers and externally supplied styles can refer to
    // arbitrary IDs. Preserve definitions conservatively in these documents.
    // An escape matters only where CSS names an ID: in a stylesheet, or in an
    // attribute holding a functional IRI. A backslash in a label does not.
    let opaque_css = visible(root).filter(Node::is_element).any(|n| {
        (n.has_tag_name((SVG_NS, "style"))
            && n.children().filter(Node::is_text).any(|t| {
                let text = t.text().unwrap_or_default();
                text.contains('\\') || text.to_ascii_lowercase().contains("@import")
            }))
            || n.attributes().any(|a| {
                a.value().contains('\\') && a.value().to_ascii_lowercase().contains("url(")
            })
    });
    if opaque_css {
        pending.extend(
            ids.values()
                .filter_map(|id| doc.get_node(*id))
                .map(|n| (n, true)),
        );
    }
    let mut paint = vec![root];
    while let Some(n) = paint.pop() {
        if n.has_tag_name((SVG_NS, "defs")) || parked.contains(&n.id()) {
            continue;
        }
        pending.push((n, false));
        if !n.has_tag_name((XSVG_NS, "doc")) {
            paint.extend(n.children().filter(Node::is_element));
        }
    }
    let mut kept = HashSet::new();
    let mut expanded = HashSet::new();
    while let Some((n, whole)) = pending.pop() {
        if whole && expanded.insert(n.id()) && !n.has_tag_name((XSVG_NS, "doc")) {
            pending.extend(
                n.children()
                    .filter(Node::is_element)
                    .filter(|child| !child.has_tag_name((SVG_NS, "defs")))
                    .map(|child| (child, true)),
            );
        }
        if !kept.insert(n.id()) {
            continue;
        }
        if let Some(parent) = n.parent_element() {
            pending.push((parent, false));
        }
        let mut follow = |id: &str| {
            if let Some(target) = ids.get(id).and_then(|id| doc.get_node(*id)) {
                pending.push((target, true));
            }
        };
        for a in n.attributes() {
            let value = a.value().trim();
            if a.name() == "href" {
                if let Some(id) = value.strip_prefix('#') {
                    follow(id);
                }
                if value.starts_with("data:") {
                    continue;
                }
            }
            if matches!(a.name(), "aria-labelledby" | "aria-describedby") {
                value.split_ascii_whitespace().for_each(&mut follow);
            }
            if matches!(a.name(), "begin" | "end") {
                for event in value.split(';') {
                    // `id.event`, perhaps with a clock offset after it
                    // (`btn.click+1.5s`): the ID ends at one of the dots
                    let event = event.trim();
                    for (dot, _) in event.match_indices('.') {
                        follow(&event[..dot]);
                    }
                }
            }
            css_refs(value, false, &mut follow);
        }
        if authored {
            for r in baked_refs(n, &ids) {
                follow(r.trim_start_matches('#'));
            }
        }
        if n.has_tag_name((SVG_NS, "style")) {
            for text in n.children().filter(Node::is_text) {
                css_refs(text.text().unwrap_or_default(), true, &mut follow);
            }
        }
    }

    let mut edits = Vec::new();
    let mut visit = vec![root];
    while let Some(n) = visit.pop() {
        let range = n.range();
        if !kept.contains(&n.id()) {
            edits.push((range, String::new()));
            continue;
        }
        // Editor metadata is opaque to the compiler. Copy it verbatim.
        if n.has_tag_name((XSVG_NS, "doc")) {
            continue;
        }
        if parked.contains(&n.id()) {
            // Use the group's own SVG prefix so its children keep their original namespace scope.
            let qname = source[range.start + 1..]
                .split([' ', '\t', '\n', '\r', '/', '>'])
                .next()
                .unwrap();
            let prefix = qname.strip_suffix('g').unwrap();
            // The prefix may be declared on the group itself, below the wrapper.
            let ns = if prefix.is_empty() {
                "xmlns".to_owned()
            } else {
                format!("xmlns:{}", prefix.trim_end_matches(':'))
            };
            edits.push((
                range.start..range.start,
                format!("<{prefix}defs {ns}=\"{SVG_NS}\">"),
            ));
            edits.push((range.end..range.end, format!("</{prefix}defs>")));
        }
        for a in n.attributes() {
            if a.namespace() == Some(XSVG_NS)
                && ((parked.contains(&n.id()) && matches!(a.name(), "artboard" | "frame" | "fill"))
                    || (transparent && selected.contains(&range.start) && a.name() == "fill"))
            {
                edits.push((a.range(), String::new()));
            }
        }
        visit.extend(n.children().filter(Node::is_element));
    }
    if let Some([x, y, w, h]) = frame {
        let insert = root.range().start
            + 1
            + source[root.range().start + 1..]
                .find([' ', '\t', '\n', '\r', '/', '>'])
                .unwrap();
        for (name, value) in [
            ("viewBox", format!("{x} {y} {w} {h}")),
            ("width", w.to_string()),
            ("height", h.to_string()),
        ] {
            if let Some(a) = root.attribute_node(name) {
                edits.push((a.range_value(), value));
            } else {
                edits.push((insert..insert, format!(" {name}=\"{value}\"")));
            }
        }
    }
    // At a shared sibling boundary a closing wrapper precedes the next
    // opening wrapper; both precede deletion of an adjacent unused sibling.
    edits.sort_by_key(|(r, s)| {
        (
            r.start,
            if s.starts_with("</") {
                0
            } else if r.is_empty() {
                1
            } else {
                2
            },
        )
    });
    let mut result = String::with_capacity(source.len().min(64 * 1024));
    let mut pos = 0;
    for (range, replacement) in edits {
        result.push_str(&source[pos..range.start]);
        result.push_str(&replacement);
        pos = range.end;
    }
    result.push_str(&source[pos..]);
    Ok(result)
}

// Functional IRIs also occur inside style attributes, stylesheet rules and
// theme values. A stylesheet's ID selectors are conservative dependencies.
fn css_refs(value: &str, stylesheet: bool, mut follow: impl FnMut(&str)) {
    let mut rest = value;
    while let Some(i) = rest.find(['u', 'U']) {
        rest = &rest[i + 1..];
        if !rest.get(..3).is_some_and(|s| s.eq_ignore_ascii_case("rl(")) {
            continue;
        }
        let Some((arg, tail)) = rest[3..].split_once(')') else {
            break;
        };
        if let Some(id) = arg.trim().trim_matches(['\'', '"']).strip_prefix('#') {
            follow(id);
        }
        rest = tail;
    }
    if stylesheet {
        for part in value.split('#').skip(1) {
            let end = part
                .find(|c: char| !(c.is_alphanumeric() || c == '_' || c == '-' || !c.is_ascii()))
                .unwrap_or(part.len());
            follow(&part[..end]);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const DOC: &str = r##"<svg xmlns="http://www.w3.org/2000/svg" xmlns:x="https://xsvg.visioncortex.org" viewBox="0 0 90 20">
      <x:doc><host id="spare"/></x:doc>
      <defs><linearGradient id="ink"/><g fill="url(#ink)"><pattern id="p"><rect/></pattern></g><linearGradient id="unused"/></defs>
      <g x:artboard="A" x:frame="0 0 30 20" x:fill="white"><rect fill="url(#p)"/><x:offset in="#target"/></g>
      <g x:artboard="B" x:frame="60 0 30 20" x:fill="blue"><g transform="translate(60)"><rect id="target"/><circle id="omit"/></g></g></svg>"##;

    #[test]
    fn source_closure_keeps_inherited_paint_and_external_operand() {
        let out = extract_artboards(
            DOC,
            &[DOC.find("<g x:artboard").unwrap()],
            Some([0., 0., 30., 20.]),
            true,
        )
        .unwrap();
        let doc = roxmltree::Document::parse(&out).unwrap();
        assert_eq!(doc.root_element().attribute("viewBox"), Some("0 0 30 20"));
        let target = doc
            .descendants()
            .find(|n| n.attribute("id") == Some("target"))
            .unwrap();
        assert_eq!(
            target.parent_element().unwrap().attribute("transform"),
            Some("translate(60)")
        );
        assert!(target.ancestors().any(|n| n.has_tag_name((SVG_NS, "defs"))));
        for id in ["ink", "p", "spare"] {
            assert!(doc.descendants().any(|n| n.attribute("id") == Some(id)));
        }
        for id in ["unused", "omit"] {
            assert!(!doc.descendants().any(|n| n.attribute("id") == Some(id)));
        }
        assert_eq!(
            doc.descendants()
                .filter(|n| n.has_attribute((XSVG_NS, "artboard")))
                .count(),
            1
        );
        assert!(!out.contains("x:fill="));
    }

    #[test]
    fn whole_selection_preserves_viewport_and_document_order() {
        let offsets: Vec<_> = DOC
            .rmatch_indices("<g x:artboard")
            .map(|(i, _)| i)
            .collect();
        let out = extract_artboards(DOC, &offsets, None, false).unwrap();
        assert_eq!(out, DOC.replace("<linearGradient id=\"unused\"/>", ""));
        assert!(extract_artboards(DOC, &[1], None, false).is_err());
        assert!(extract_artboards(DOC, &[], None, false).is_err());
        assert!(extract_artboards(DOC, &offsets, Some([0., 0., f64::NAN, 1.]), false).is_err());
        let small = extract_artboards(DOC, &offsets, Some([0., 0., 0.000001, 1.]), false).unwrap();
        assert!(small.contains("width=\"0.000001\""));
    }

    #[test]
    fn the_root_offset_is_refused_when_the_drawing_has_boards() {
        assert!(extract_artboards(DOC, &[0], None, false).is_err());
        let first = DOC.find("<g x:artboard").unwrap();
        assert!(extract_artboards(DOC, &[0, first], None, false).is_err());
        let plain = r##"<svg xmlns="http://www.w3.org/2000/svg"><defs><rect id="unused"/></defs><rect/></svg>"##;
        assert_eq!(
            extract_artboards(plain, &[0], None, false).unwrap(),
            plain.replace("<defs><rect id=\"unused\"/></defs>", "")
        );
    }

    #[test]
    fn only_a_css_escape_keeps_every_definition() {
        let doc = |label: &str, paint: &str| {
            format!(
                r##"<svg xmlns="http://www.w3.org/2000/svg" xmlns:x="https://xsvg.visioncortex.org"><g x:artboard="A"><text aria-label="{label}" fill="{paint}">hi</text></g><g x:artboard="B"><rect id="other"/></g></svg>"##
            )
        };
        let export = |src: &str| {
            extract_artboards(src, &[src.find("<g x:artboard").unwrap()], None, false).unwrap()
        };
        // a backslash in a label is not CSS: the omitted board stays out
        assert!(!export(&doc(r"a\b", "red")).contains("other"));
        // an escaped ID in a functional IRI could name anything
        assert!(export(&doc("a", r"url(#o\74her)")).contains("other"));
    }

    #[test]
    fn a_timing_event_with_an_offset_keeps_its_element() {
        let src = r##"<svg xmlns="http://www.w3.org/2000/svg"><defs><rect id="btn"/><rect id="a.b"/><rect id="unused"/></defs><animate begin="0.5s; btn.click+1.5s" end="a.b.end"/></svg>"##;
        let out = trim_svg_definitions(src).unwrap();
        assert!(out.contains("id=\"btn\"") && out.contains("id=\"a.b\""));
        assert!(!out.contains("unused"));
    }

    #[test]
    fn lowered_and_authored_dependencies_differ() {
        let src = r##"<svg xmlns="http://www.w3.org/2000/svg" xmlns:x="https://xsvg.visioncortex.org"><defs><path id="spine"/><rect id="box"/></defs><x:connector from="#box:right" to="#box:left"/><x:offset in="#spine"/></svg>"##;
        assert_eq!(trim_xsvg_definitions(src).unwrap(), src);
        assert!(!trim_svg_definitions(src).unwrap().contains("<defs>"));
    }
}
