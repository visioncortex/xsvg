# xsvg Specification

> **Status: draft, best-effort, evolving.** This is the normative reference for the xsvg language and
> how the compiler lowers it to a static SVG subset. It grows as features land. Companion docs:
> [Syntax.md](Syntax.md) (design narrative & examples), [Plan.md](Plan.md) (architecture & roadmap),
> [Typography.md](Typography.md) (typesetting capability catalog), [Transform.md](Transform.md)
> (geometry-transform capability catalog), [Research.md](Research.md) (prior art).
>
> Conformance keywords **MUST / SHOULD / MAY** are used in the RFC 2119 sense, loosely. Each section
> is tagged **[implemented]**, **[spec'd]** (rules defined, not yet built), or **[planned]** (sketch
> only). A status table is in [Appendix A](#appendix-a--feature-status).

## 1. Overview

xsvg is an XML interchange format — a **graceful-degradation superset of SVG** — that a compiler
lowers to a **static SVG subset** renderable in any SVG engine. The win should cost one tag-swap or
one attribute, and nothing added can break the file. Design rationale is in [Syntax.md](Syntax.md).

## 2. Namespaces & the prefix policy [implemented]

| Namespace | URI |
|---|---|
| SVG | `http://www.w3.org/2000/svg` |
| xsvg extensions | `https://xsvg.visioncortex.org` (conventional prefix `x:`) |

The document root MAY be `<svg>` (with `xmlns:x` declared) or `<xsvg>` (an alias the compiler treats
as `<svg>`). Naming rules:

| Kind | Rule |
|---|---|
| A name SVG/CSS already defines | use it **unprefixed**, with SVG/CSS semantics (`inline-size`, `text-align`, `<textArea>`, `text-overflow`) |
| A new attribute on a standard element | **`x:`-prefixed** (`x:fit`, `x:width-profile`) |
| A new element | **`x:`-prefixed** (`<x:textbox>`, `<x:offset>`, `<x:mesh>`, `<x:boolean>`) |
| Attributes inside an `x:` element | **unprefixed** (the element disambiguates) |

## 3. Degradation contract [implemented]

| Input | Plain SVG viewer | xsvg compiler |
|---|---|---|
| Unknown attribute on a known element | ignores it (element still renders) | applies it |
| Unknown element (`x:` or a revived-but-unsupported SVG element like `<textArea>`) | skips it (content not rendered) | lowers it to the SVG subset |
| Everything else | renders normally | passes through |

A document MUST remain well-formed SVG/XML; the compiler MUST NOT require anything a plain SVG viewer
would reject.

## 4. Processing model [implemented]

```
parse → resolve → lower (quality-parameterized) → emit SVG subset
```

Lowering that needs **font metrics** obtains them through a host-supplied *measurer*: a function
returning, for a string at a size, its advance width and the font's vertical metrics
(`ascent`, `descent`, `cap_height`, `x_height`). In v0 the browser supplies this via canvas
`measureText`; defaults approximate `ascent 0.8em, descent 0.2em, cap_height 0.7em, x_height 0.5em`.
Architecture: [Plan.md §1](Plan.md).

Shape geometry for region flow (§6.10) is obtained through a parallel *shaper* seam: it rasterizes a
filled path into coarse per-row inside-spans. In v0 the browser supplies it (`getBBox` +
`isPointInFill`); a pure-Rust backend can slot in behind the same trait later.

**Reference resolution (normative).** The `in="#id"` attribute (`<x:textbox>` §6.10, `<x:textpath>`
§6.13, `<x:warp field="bend">` §7.3) and `<use href>` operands inside `<x:boolean>` (§7.4) resolve
to geometry by target kind:

- A **plain SVG shape** (`rect`, `path`, `circle`, `ellipse`, `line`, `polygon`, `polyline`)
  contributes its own source geometry.
- A **plain `<g>`** contributes the union of its shape descendants; transforms compose down the
  tree and nested `x:` elements resolve as below. (Children with no geometry — text, `<defs>`,
  live `<use>` — are skipped, not fatal.)
- An **`x:` element** contributes its **compiled output**: the target is lowered as if in place and
  every `<path d>` it emits is concatenated into one (possibly multi-subpath) region. Referenced
  **text auto-outlines**: the resolution pass forces `outline="true"` semantics so a referenced
  textbox contributes its glyph geometry (while itself still rendering live). Output containing a
  path under `fill-rule="evenodd"` is **resolved through the boolean engine** so the borrowed
  region equals the *painted* region. Features therefore chain by reference — a textbox can flow
  inside a boolean union, type can be set on the spine an `x:warp` emitted, and a
  `path → x:warp → x:textpath` chain re-derives end-to-end from one edit (the incremental
  `dependents` scan is a transitive closure over these edges — [Incremental.md](Incremental.md)).
- The target's **own `transform` is honored** — borrowed geometry lands where the user sees the
  target, not where its untransformed source is. A transform **nested deeper** in an `x:` target's
  output (e.g. on a warp's child) cannot be honored by the flat harvest and degrades with a marker
  instead of silently mis-placing geometry.
- A **reference cycle** (the target is already being resolved somewhere up the chain) is a
  degradation, not an error: the cyclic edge resolves to nothing and the referrer falls back exactly
  as for a missing target (§3) — compilation always terminates.
- **Chain depth is bounded** (v0: 32 links). Element nesting is capped at 512 (§4 *Robustness*),
  but reference chains run between *siblings*, so they get their own, lower cap — each link
  recurses through a full emitter, and totality must hold on wasm's small stack. A deeper chain
  degrades at the cap. Within one compile, **context-free resolutions are memoized** (a target
  referenced N times lowers once) and total resolutions are **fuel-bounded** (v0: 65 536) — the
  depth cap bounds how deep a resolution tree goes, the fuel how wide, so cycle-poisoned fan-out
  (which the memo must not cache) exhausts fuel instead of time.
- Every failed resolution emits a marker (§3) **naming the reason** — target not found, no path
  geometry, chain too deep, budget exhausted, nested transform — so a blank chain is diagnosable
  from the output alone.

*Approximation note.* A referenced `x:` output is already flattened and quantized at the profile
tolerance (§7.1), and the consumer approximates again — each link compounds roughly one tolerance
of error. Negligible at `balanced`; on deep chains at `fast`, prefer a tighter profile.

**Robustness (normative).** Compilation is total on well-formed input: degenerate geometry
(zero/negative width, height, padding, or `font-size`), degenerate spacing (negative
`letter-spacing`/`word-spacing`), and pathological measurer output (non-finite or negative advances)
must never panic and must never emit `NaN`/`inf` coordinates — they collapse to empty or zero-sized
output instead. **Element nesting is bounded** at a fixed depth (v0: 512); deeper input is rejected
with an error rather than risking a parser stack overflow. Malformed XML returns an error.

### 4.1 Theming — design tokens [implemented]

`<x:theme>` declares a document's **design tokens** — the brand palette and type scale every slide
tool is built around — resolved at **compile time** so the output is plain SVG with no variables to
resolve live.

```xml
<x:theme>
  <x:color name="accent" value="#6366f1"/>
  <x:font  name="title" font-family="Georgia" font-size="40" font-weight="800" line-height="1.05"/>
</x:theme>
<text x:font="title" fill="var(accent)">Themed</text>
```

- **Color tokens** — `<x:color name value>`. Referenced from **any paint attribute** (`fill`,
  `stroke`, `stop-color`, `marker-fill`, gradient stops, …) as **`var(name)`** or
  **`var(name, fallback)`** (CSS-variable syntax; a leading `--` is optional). Resolution runs over
  every emitted attribute value, so it also reaches standard SVG elements and mesh stops. An unknown
  token uses its fallback, else is left verbatim (renders as the property's initial value, like a
  dangling CSS variable).
- **Font tokens** — `<x:font name font-family font-size font-weight font-style line-height
  letter-spacing word-spacing>`, a named CSS-`font`-shorthand-like bundle. Applied by
  **`x:font="name"`** on any element: the token's properties are written onto that element's
  output, so plain `<text>` beneath a `<g x:font>` (or the root) inherits them in the browser as
  SVG always has. On a text element it is an **overridable base**: the element's own `font-*`
  attributes win over the token; unset ones fall to the token, then to the built-in defaults.
- **Font resolution for compiled text.** Compiled text (`<x:textbox>`, `<x:list>`, `<x:table>`,
  `<x:textpath>`, `<textArea>`) is laid out at compile time, so the compiler resolves its
  `font-family` ahead of the browser, by the rule the cascade would apply: the element's own
  `font-family`, else its own token's, else the nearest ancestor's (attribute, then token) up to
  the document root, else `sans-serif`. It measures in that family and writes it on the output, so
  what renders is what was measured. Every other font property (`font-size`, `font-weight`,
  `font-style`, `line-height`, `letter-spacing`, `word-spacing`) is the element's own — attribute,
  then token, then the built-in default; ancestors are never consulted, so nothing above a box can
  reflow it. A `font-family` on the root `<svg>` is therefore the document's typeface in one
  place; a root token's other properties reach plain text through the browser and compiled text
  not at all. Resolution stays within one document: a linked file resolves against its own root.
  A value counts only when it is valid for its property — a positive `font-size` or
  `line-height`, `normal` or a number of user units for the spacings (§6.8), a known `text-transform` — else
  resolution falls through to the next source, as CSS ignores an invalid declaration. An editor
  asks for the resolved values, and where each came from, through the session's queries
  ([Incremental.md](Incremental.md) §10) rather than re-deriving them.

`<x:theme>` itself compiles to nothing (definitions), and `x:font` is stripped on emit — so an
uncompiled document degrades cleanly (§3): a plain viewer just sees whatever literal fills/fonts the
author also set, or the defaults. Tokens are loaded once per compile; forward references work (a
`var()` may precede its `<x:theme>`).

### 4.2 Cross-file links — `<use href="file.svg">` [implemented]

A `<use>` whose `href` points at **another file** — anything that isn't a bare same-document
`#fragment` — is a **compile-time link**: the referenced document is compiled and its output is
**baked into** the target. Author a `logo.xsvg` once and reuse it everywhere; the emitted SVG stays
self-contained (no dependence on the browser's spotty external-`<use>` support).

```xml
<use href="logo.xsvg" x="20" y="20" width="120"/>       <!-- whole file  -->
<use href="logo.xsvg#icon" x="0" y="0" width="24"/>     <!-- one element by id -->
```

- **Whole file** → the dependency's root children are inlined under a **viewport `<g>`** (§5.3)
  whose transform folds the frame `x y width height` and the fit of the dependency's `viewBox`
  into it, clipped to the frame. `width`/`height` default to the dependency's intrinsic size. The
  `<use>`'s `preserveAspectRatio` decides the fit: the default (`xMidYMid meet`) letterboxes the
  drawing inside the frame; `none` stretches it to the frame — what an editor's free resize of a
  linked drawing means. The `<use>`'s own `transform`, `opacity`, `filter` and paint ride the
  group as they would on any element.
- **By id** (`#icon`) → just that compiled element, placed by `x`/`y` and (if `width`/`height` given)
  uniformly scaled to that size against the **element's own extent** — a declared one (a nested
  `<svg>`'s viewBox, or explicit `width`/`height`), else its drawn geometry's bounding box. So
  `logo.xsvg#icon` at `width="24"` makes the icon 24, independent of the whole file's size.
  That bounding box unions the subtree's shapes (`<path>`, `<rect>`, `<circle>`, …), `<image>`
  boxes, nested `<svg>` viewports (which clip, so the viewport *is* the extent), and the targets
  of same-document `<use href="#id">` references (offset by their `x`/`y`, with a cycle guard).
  It honours `transform` — attribute or `style="transform:…"` — and adds each shape's stroke
  half-width, since a stroke straddles the outline. Definition-only subtrees (`<defs>`,
  `<clipPath>`, `<symbol>`, gradients, …) and `display:none` elements are skipped. **v0 limits:**
  `<text>` is not measured (no font metrics at this stage), markers and filter effects can still
  extend past the box, and `clip-path`/`mask` are not intersected in.
- The dependency is itself compiled first, so it may use `x:` elements and its own `<use href>`
  links. The graph forms a **DAG**: a **cycle** (a file linking back to an ancestor) degrades with a
  marker (§3), as do a missing/unreadable dependency and links nested past a fixed depth (v0: 16).
- A same-document `<use href="#id">` is **not** a link — it stays a live SVG reference (§5).

**Resolution is a platform seam, and discovery is lazy.** Dependencies are discovered by the
compiler alone, the moment it reaches a link — there is no pre-scan and no materialized dependency
graph anywhere (the graph exists only implicitly: discovered edges plus the cycle stack). The host
resolves the `href` (relative to the referrer), enforces its own security model, and hands the
compiler the dependency's source:

- **CLI / Node** read from disk, relative to the source file's directory — synchronous, on demand,
  a single compile pass.
- **Hosts with async I/O** (browser `fetch`, an editor-extension RPC) can't answer the synchronous
  compiler mid-call, so they converge in **rounds**: compile, let the resolver record which
  canonical keys were missing, load exactly those, and re-run — bounded by the link-depth cap.
  Intermediate rounds are cheap *probes* (stub platform seams, fast quality, output discarded);
  discovery is structural, so probes find the same links as a full compile. Misses are cached by
  canonical key (a diamond `A→B→D, A→C→D` fetches `D` once) with failures remembered as tombstones.
  The final round's resolver still records misses, so correctness never depends on probe fidelity.
- In the **browser**, the default loader is **same-origin** `fetch` — a **cross-origin** `href`
  fails CORS and that `<use>` simply degrades. The referring file is the base, so relative hrefs
  resolve against it. Embedders can substitute a sync resolver (bundled deps, one pass) or an async
  `key`/`fetch` loader (see the viewer package's `DepLoader`).

Links are **baked references** like §4: editing a dependency re-emits its dependents.

### 4.3 Extensions — `<x:import>` [implemented]

`<x:import>` binds an **XML namespace** to a compiled **generator module**, so a document can use
elements the compiler knows nothing about. Design rationale, ABI, and the extension tiers:
[Extensibility.md](Extensibility.md).

```xml
<x:import ns="https://example.com/clipart" src="clipart.wasm" integrity="sha256-…"/>
<clip:arrow xmlns:clip="https://example.com/clipart" x1="10" y1="40" x2="160" y2="40"/>
```

- **`ns`** (required) — the namespace URI to bind. **`src`** (required) — the module, resolved like
  a cross-file `href` (§4.2); the CLI and Node hosts accept **local paths only**. **`integrity`**
  (optional) — an SRI-style `sha256-…` hash checked before the module runs; the browser host
  refuses a cross-origin `src` without one. The same hash spelling (padded base64) satisfies
  every host.
- Like `<x:theme>`, it is a **definition**: collected before serialization, emits nothing, and may
  appear anywhere (forward references work).
- **The core namespace can never be bound** — a module must not be able to shadow a built-in — and
  **a namespace binds once**; a conflicting second binding degrades with a marker (first wins).
- An element in a bound namespace is lowered by its module. A **foreign namespace that is not
  bound** still drops as editor metadata (§2), so `<x:import>` is what turns unknown markup into an
  extension point rather than noise.
- Generator output is **re-parsed and re-emitted by the compiler**, so it is confined to the same
  static subset as document content (§9) no matter what a module returns; it may itself contain
  `x:` elements, which lower normally. Elements in generator namespaces do not nest inside
  generator output.
- Attributes reach the generator with theme `var()` tokens (§4.1) already resolved. `id`,
  `transform`, and `in` are reserved by the compiler: `in="#id"` resolves to geometry (§4) and is
  passed as a path, while `id`/`transform` land on the emitted wrapper so the element stays
  referenceable and placeable.
- Elements whose module declares them **containers** have their children compiled first and handed
  over as markup plus measured boxes, so a generator can size itself to what it wraps.
- **Totality holds throughout** (§3): a module that fails to load, is missing, declines an element,
  or returns malformed markup degrades that element with a marker naming the reason.
- Imports are read from the **entry document**; a linked dependency's own imports are not visible,
  and plugin elements inside it degrade.
- A plugin element is a **baked reference** like §4 in both directions: its `in="#id"` re-emits it
  when the target changes, and editing an `<x:import>` re-emits every element in that namespace.

### 4.4 Document settings — `<x:doc>` [implemented]

`<x:doc>` is the one place for **an editor's document-level settings** — things a tool needs to
keep with the file and the compiler has no business rendering: artboard defaults and their
arrangement, a page size for print, whatever an editor adds next. The compiler **drops the element
and its whole subtree**, silently: no marker, no validation, no vocabulary of its own. Its content
is the tool's, in the `x:` namespace by convention (so an uncompiled viewer skips it with its
subtree, §3) and documented by the tool that writes it.

```xml
<x:doc>
  <x:artboards width="720" height="405" fill="#ffffff" columns="4" gap="120 60"/>
</x:doc>
```

One per document, a top-level child, first by convention (like `<x:theme>`); a tool ignores later
ones. The compiler makes no promise about any child element here — `<x:artboards>` above is the
xsvg-kit editor's (`docs/Slides.md` in that repository), and a second tool may keep its own child
beside it.

**The compiler never reads inside `<x:doc>`.** That is the whole guarantee, and it covers every
pass, not just rendering: an `id` inside the island does not exist to the compiler (it can be
neither referenced nor shadow a real element's), an `<x:theme>` or `<x:import>` inside it binds
nothing, an `<x:textbox>` inside it has no text layout or caret stops, and an edit inside it
compiles to nothing and invalidates nothing ([Incremental.md](Incremental.md) §7) — an editor may
skip the render outright. A tool may therefore give its island any structure it likes, ids
included, with one constraint that is XML's rather than xsvg's: the island is parsed by the same
parser as the document, so every prefix it uses must be declared (staying in `x:` avoids the
question), it cannot hold raw `<` or `&` in text, and a malformed island fails the whole file. It is
not a CDATA blob. A nested `<x:doc>` is dropped the same way.

## 5. Graphics elements (reused SVG) [implemented]

`<g>`, `<path>`, basic shapes, gradients, `transform`, `fill`/`stroke` are normalized or passed
through. Defined lowerings:

- **`<rect>`** with no `rx`/`ry` → `<path>`; rounded rects pass through unchanged.
- **`<clipPath>`** accepts editable xsvg graphics as source children. Compiled
  groups are flattened to legal SVG clip shapes with composed transforms and
  inherited text/winding properties. Text boxes use glyph outlines when the
  font seam can supply them, otherwise positioned SVG text. An `<x:mesh>` uses
  the exact outline of its faces (both grid and indexed syntax), without rasterization;
  colours and alpha do not change its clipping geometry. Images contribute their
  rectangular viewports. Referenced groups expand with cycle/depth/fuel guards;
  the expanded copies carry no `id`. A plain SVG shape's `fill-rule` is dropped
  (SVG ignores it in a clip; write `clip-rule`), while an xsvg shape's
  `fill-rule` is its geometry and becomes `clip-rule`. A wrapper's `class` is
  merged onto the shapes it held. A wrapper's own `clip-path` keeps applying in
  the wrapper's user space: where a shape's transform differs, the referenced
  clip is re-emitted as a derived `<clipPath id="{clip id}-clip{n}">` with the
  change of space, chained through `clip-path` to intersect nested clips.
  This changes compiled output only: the authored objects remain intact for editing.

**Passthrough (normative).** Any element in the **SVG namespace** the compiler doesn't recognize —
filters, gradients, masks, markers, `foreignObject`, future or unknown elements — passes through
**verbatim** (re-escaped), with all attributes and children, recursively. Namespace normalization:
`xlink:*` attributes modernize to the unprefixed SVG 2 form (`xlink:href` → `href`; no xlink xmlns
is declared); `xml:*` keeps its reserved prefix (`xml:space`, `xml:lang`); **foreign-namespace
elements and attributes** (editor metadata such as `sodipodi:`/`inkscape:`) are **dropped** —
elements with a marker comment, attributes silently — since they cannot be re-emitted faithfully.
**Static-subset enforcement (Plan R6, shipped):** `<script>`, `<animate>`, `<animateMotion>`,
`<animateTransform>`, `<set>`, and `<discard>` are **dropped with markers** — they cannot exist
in the §9 output contract — and `on*` event attributes strip silently.

### 5.1 Layers — compile-time z-order [implemented]

SVG has no layers, only document order (§ painter's algorithm). xsvg adds **compile-time
restacking** the degradation-safe way — as `x:`-prefixed attributes on a plain `<g>` (§2), exactly
the shape of Inkscape's `inkscape:groupmode="layer"`. A layered file is **valid SVG that renders
in any plain viewer** (in document order); the compiler reorders and strips the metadata.

```xml
<g x:layer="foreground" x:label="Badge" x:order="10"> … </g>   <!-- floats in front -->
<g x:label="Card"> … </g>                                       <!-- content band, stays put -->
<g x:layer="background"> … </g>                                 <!-- sinks behind -->
```

| Attribute | Meaning |
|---|---|
| `x:layer` | z-band: **`background`** sinks (−1), **`foreground`** floats (+1), any other value is the content band (0) |
| `x:order` | within-band z-key (number, default 0); also works standalone as a plain z-index on any sibling |
| `x:layer-key` | optional shared logical-layer identity across artboards; authoring metadata, stripped |
| `x:label` | human name — authoring metadata, stripped |
| `x:hidden` | any value but `false` → the element and its subtree **compile to nothing** (the eyeball toggle) |

**Model (normative).** Within a parent, direct children stable-sort by the key
`(band, x:order, document-index)`. Loose (non-layer) content is band 0 / order 0, so it keeps its
document position and only bucketed or explicitly-ordered elements move. Restacking triggers when
any direct child carries `x:layer` or `x:order`; in a restacked container, insignificant
whitespace text nodes are dropped. The `x:` attributes are stripped on emit (a layer becomes a
plain `<g>`), so the output carries no trace of the layering. Because `<x:layer>` as an *element*
would hide its content in an uncompiled viewer (§3 skips unknown elements with their subtree), the
**attribute-on-`<g>` form is the primitive** — it never degrades to empty.

**Shared layer identity.** A nonempty `x:layer-key` on a layer group associates it
with other layer groups carrying the same case-sensitive key in this document.
Editors may use this identity to rename, show/hide or reorder every instance in
one operation, writing `x:label`, `x:hidden`, `x:layer` and `x:order` on the groups.
The key is independent of the display label and is not an SVG `id`: it may repeat,
is not a reference target, and does not require duplicate IDs. Absent or blank
keys leave layers independent. Leading and trailing whitespace is ignored by
editors when comparing keys. Keys are scoped to one document, not the entire
bundle of referenced drawings.

The compiler does **not** merge groups, move objects between artboards, or infer
one instance's properties from another. Each instance retains its local parent,
transform, visibility and ordering; mismatched authored values remain meaningful.
`x:layer-key` is stripped from rendered SVG just like the other layer metadata.
An editor can represent a logical layer missing on an artboard without creating
an empty group until needed.

### 5.2 Artboards — named slide frames [implemented]

An artboard is a `<g x:artboard="Label">` — a named region, like an Illustrator artboard or a
slide. Degradation-safe the same way as layers (§5.1): it compiles to a plain `<g>` (renders
normally in any viewer) carrying **`data-xsvg-artboard="Label"`**, so tools can enumerate, frame,
and page through them. An optional `x:frame="x y w h"` sets an explicit slide rectangle (content
may bleed past it) and is echoed as **`data-xsvg-frame`**; without it, tools fall back to the
group's bounding box. An optional `x:fill` paints the frame: it lowers to a `<rect>` of the
frame as the group's **first child**, under everything the slide draws — the backdrop an author
would otherwise write by hand, repeating the frame. `x:frame` is in document space and the group's
children are in its own, so the rect is the frame mapped through the inverse of every transform
from the root down to the group: a `translate` (how a slide is normally placed) just shifts the
coordinates; anything else rides on the rect as a `transform="matrix(…)"`. `x:fill` is a paint
(`var()` tokens resolve); a `<meshgradient>` backdrop still needs an authored `<rect>`, since
meshes compile per shape (§8.2). Without a valid `x:frame` there is nothing to paint, and the
fill degrades to a marker.

| Attribute | Meaning |
|---|---|
| `x:artboard` | marks the group as an artboard; the value is its name |
| `x:frame` | optional explicit frame `x y w h` (else the group's bbox) |
| `x:fill` | optional backdrop paint for the frame, lowered to a first-child `<rect>` |

**Tooling.** The bundled tools treat artboards as **slides**: the standalone preview shows a
`‹ ›` nav with a slide counter when a document has multiple artboards, paging by reframing the SVG
`viewBox` to each frame (deep-linkable with a 1-based `#n` URL hash); the interactive viewer
**zooms to the first artboard** on load. Both read
the frames from the emitted `data-` attributes (`web/src/core/artboards.ts`). The compiler itself
only tags and passes through — artboards do not reorder or clip content.

### 5.3 Nested viewports — a nested `<svg>` lowers to a clipped `<g>` [implemented]

A nested `<svg>` is the **authoring form of a viewport**: a frame `x y width height` in its
parent's user space, a `viewBox` it shows there, a `preserveAspectRatio` saying how, and
`overflow` saying whether it clips. It is plain SVG, so an uncompiled document still renders the
viewport — a cropped picture is a nested `<svg>` whose `viewBox` is the visible fraction of a
unit image. **The compiled output holds no nested `<svg>`.** Engines disagree about one: WebKit
ignores a `transform` on a nested `<svg>`, so a rotated crop sat unrotated there while Chromium
drew it right. Every viewport lowers to the one form every engine draws alike:

```xml
<svg x="20" y="20" width="120" height="80" viewBox="0.25 0.1 0.5 0.5" preserveAspectRatio="none"
     transform="rotate(10 80 60)"><image width="1" height="1" preserveAspectRatio="none" href="p.png"/></svg>

<clipPath id="x-vp-K"><rect x="0.25" y="0.1" width="0.5" height="0.5"/></clipPath>
<g transform="rotate(10 80 60) translate(20 20) scale(240 160) translate(-0.25 -0.1)"
   clip-path="url(#x-vp-K)" data-xsvg-viewport="0.25 0.1 0.5 0.5"><image …/></g>
```

**Lowering (normative).** One `<g>` per viewport, keyed as the element:

- **`transform`** = the element's own, then `translate(x+ax y+ay) scale(sx sy) translate(−vx −vy)`:
  the frame's position and the `viewBox` fit of SVG 2 §8.2 — `none` scales each axis to the
  frame; `meet`/`slice` one scale (the smaller / the larger) with the `xMin|Mid|Max` share of the
  slack as the offset `ax ay`. No `viewBox`: no scaling. Identity parts are left out.
- **`clip-path`** = the frame mapped back into content space, `(vx − ax/sx, vy − ay/sy, w/sx,
  h/sy)` — for a crop, the `viewBox` itself — as a `<clipPath>` def emitted immediately before
  the element (self-contained per fragment, id `x-vp-<key>` like a filter's). Omitted under
  `overflow="visible"` (`auto` is `visible` on a viewport).
- **Rounded corners — `x:corners`.** A viewport takes `x:corners` and `x:corner-style` exactly
  as a `<rect>` does (§5.4): its frame is the rectangle, anchors 0–3 clockwise from the top-left,
  a radius in the units of `width` and `height`. The clip is then the frame's outline with those
  corners drawn, a `<path>` in place of the `<rect>` under the same `x-vp-<key>` id. Because the
  corners are the frame's while the clip stands in content space, the path is written in the
  frame's units and carries the fit undone as its own `transform` — `translate(vx vy)
  scale(1/sx 1/sy) translate(−(x+ax) −(y+ay))`, to full precision — so a radius of 16 is a
  circle of 16 however the picture inside is stretched. The `<g>`, its transform and
  `data-xsvg-viewport` (still the frame's box) are unchanged. Corners that draw nothing leave the
  plain rect; a viewport that does not clip, or one kept as `<svg>`, has none.

  ```xml
  <svg x="20" y="20" width="120" height="80" viewBox="0.25 0.1 0.5 0.5"
       preserveAspectRatio="none" x:corners="16">…</svg>

  <clipPath id="x-vp-K"><path transform="translate(0.25 0.1) scale(0.00416666666667 0.00625) translate(-20 -20)"
     d="M36 20 L124 20 A16 16 0 0 1 140 36 L140 84 A16 16 0 0 1 124 100 L36 100 A16 16 0 0 1 20 84 L20 36 A16 16 0 0 1 36 20 Z"/></clipPath>
  ```
- **`data-xsvg-viewport="x y w h"`** = that same rect. `getBBox` of a clipped group is its
  unclipped content, so an editor reads the frame here and maps it through the element's own CTM.
- **Sizes**: a percentage or a missing `width`/`height` (initial value 100 %) resolves against
  the enclosing viewport's extent — its `viewBox`, else its frame, the root's `viewBox` or numeric
  size at the top. The other presentation attributes (`opacity`, `fill`, `id`, …) copy onto the
  `<g>`; `x y width height viewBox preserveAspectRatio transform overflow` are spent.
- **Frame-space effects.** A `filter`, `mask` or `clip-path` on the viewport acts on the *frame*
  (a drop shadow is so many frame units, not fractions of a unit picture), so it goes on a
  wrapper `<g transform="own translate(x y)">` around the content `<g>`, which then carries the
  fit alone. A filter list lowers per §8 with the frame as its exact region.
- **Children** copy through as a group's do (§5.1 restacking included).

**Kept as `<svg>`, marked.** Two cases keep the viewport element, with a `<!-- xsvg: nested
<svg> kept: … -->` marker and the element's `transform` **hoisted onto a wrapping `<g>`**, so
no nested `<svg>` in any output carries a `transform`: (1) a viewport whose `id` a
same-document `<use width|height>` targets — `width`/`height` on a `<use>` resize an `<svg>`
target and are ignored on a `<g>`; (2) a frame that cannot be resolved here — a percentage under
a root sized by its window, or a non-positive size. A `<use>` deep-clones its target, `transform`
included, so an instance of a kept viewport would lose the hoisted transform: every
same-document `<use>` of one takes it on, conjugated by its own placement —
`Tu · translate(x y) · T · translate(−x −y)` as a `matrix(…)` — and draws unchanged.

**Measuring.** A by-id link's extent (§4.2) and every bbox the compiler takes of its own output
read a lowered viewport as its frame: the marker rect through the `<g>`'s transform, never the
unclipped content. The whole-file form of a cross-file `<use>` (§4.2) is this lowering with the
dependency's root children as content.

### 5.4 Corners — `x:corners` [implemented]

A design tool's *live corner*: pick a sharp anchor and bridge it with an arc, and the shape stays
what it was — a rect, a polygon, a path with that corner rounded — rather than becoming six
segments. In xsvg it is an attribute, because a radius is a design property, not geometry: it can
be a theme token, an agent can write "round the top corners to 8" as one attribute, and the shape
stays legible as "a rect, radius 8 on two corners". Uncompiled, the document renders sharp (§3).

```xml
<rect x="20" y="20" width="200" height="120" x:corners="24"/>              <!-- every corner -->
<path d="M0 0 L100 0 L100 50 L0 50 Z" x:corners="0:8 1:var(radius-md)"/>   <!-- anchors 0 and 1 -->
<polygon points="0,0 100,0 50,86.6" x:corners="10" x:corner-style="chamfer"/>
<rect width="100" height="60" x:corners="12" x:corner-style="round 1:inverted"/> <!-- a style per anchor -->
```

**Attributes.** `x:corners` on `<path>`, `<rect>`, `<polygon>` and `<polyline>` — and on a nested
`<svg>`, where it rounds the viewport's clip (§5.3): one radius for
every corner, or `anchor:radius` pairs (whitespace or comma separated) for some; a radius is a
length or a `var()` token; a pair wins over the single value at its anchor. `x:corner-style` is
`round` (the default), `chamfer` or `inverted`, in the same shape: one style for every corner,
or `anchor:style` pairs for some (`x:corner-style="chamfer 0:round"`), a pair winning at its
anchor and an unknown style dropped. A style at an anchor with no radius draws nothing. On a `<rect>` the corners
replace `rx`/`ry`. The `index:value` shape is the convention for every `x:` list value that keys
some entries by index: `:` is reserved as the pair glue (it means nothing else inside an SVG
attribute value, where `#` is a colour or a fragment), so one parser reads them all.

**Anchors (normative).** The on-curve points of the element's path in order, subpaths
concatenated, index 0 the first `M`. On a closed subpath the end of a segment that lands on the
subpath's start is folded into anchor 0 and the `Z` segment is a segment like any other, so
anchor 0 is a corner between the closing segment and the first — the closed form every compiled
contour has (§6.12), so an editor that folds that way counts the same anchors. A `<rect>` numbers
0–3 clockwise from its top-left; a `<polygon>` by its points; a `<polyline>` is open, and its
two ends have no corner. An unclosed path is open, its first and last anchors ends.

**Geometry (normative).** At a corner anchor P between an incoming and an outgoing segment with
interior angle θ (from their tangents at P; collinear tangents make no corner), a radius r trims
each side by `d = r / tan(θ/2)` along its arc length and draws the corner between the trim
points: `round`, the circular arc of radius r tangent to both (`A r r 0 0 s`, exact); `chamfer`,
the straight line; `inverted`, the same arc with its centre mirrored across the chord, bulging
toward P. **Limit (Illustrator's):** the trims on a segment never exceed its length. A lone corner
may take a whole segment — a square with one corner at its side length is a quarter circle; two
corners asking for more than the segment between them are scaled by `L / (d_a + d_b)` to share it
(equal radii meet at the middle). A corner's one trim serves both its sides, so it takes the
tightest of its two segments; the drawn radius is then `d·tan(θ/2)`. A segment its corners
consume entirely is left out. A curved adjoining segment is trimmed at the arc length, keeping
the rest of the curve. The closing corner of a closed subpath ends on the subpath's start, then
`Z`; a closing chamfer is the `Z` itself.

**Where it applies.** In the element's geometry, so every consumer sees the rounding: the
serializer (the element lowers to a `<path>` with its other attributes kept, `x:corners` and
`x:corner-style` spent), `in="#id"` references, booleans, offsets and warps. `to_path`
([Incremental.md](Incremental.md) §11) keeps the corners live on the path it writes — and turns a
`<rect rx>` into `x:corners` — as Illustrator's convert-to-path does; `to_spline` bakes them. The
session's `corners(offset)`
query reports each corner as drawn — anchor, requested and effective radius, whether it was
limited, the trim points and the centre — for an editor's corner widget (§10 there).

## 6. Text

### 6.1 Common layout primitives [implemented]

**Where each typography property applies (normative).** One rule, then the table that spells it
out: the **type block** — `font-family`, `font-size`, `font-weight`, `font-style`, `line-height`,
`letter-spacing`, `word-spacing`, `text-transform`, and `fill` — is taken by every text element and
by every block inside one (a paragraph, a list item, a cell, a row, a column), each over its
container; the **layout** properties belong to the thing that lays text out, and a block takes only
the ones that are its own to decide. The compiler's `describe` manifest declares exactly this per
element (Extensibility.md §11), and a panel should read it rather than keep a table of its own.

| | `<x:textbox>` | `<text>` | `<textArea>` | `<x:textpath>` | `<x:list>` | `<x:li>` | `<x:table>` | `<x:tr>` `<x:col>` | `<x:td>` `<x:th>` | `<x:p>` | `<tspan>` |
|---|---|---|---|---|---|---|---|---|---|---|---|
| type block (`font-*`, `line-height`, spacing, `text-transform`) | ✓ | ✓ | ✓ | ✓ | ✓ | ✓ | ✓ | ✓ | ✓ | ✓ | `font-*`, `text-transform` |
| `fill` | ✓ | ✓ | ✓ | ✓ | ✓ | ✓ | ✓ | ✓ | ✓ | ✓ | ✓ |
| `x:font` token | ✓ | ✓ | ✓ | ✓ | ✓ | ✓ | ✓ | ✓ | ✓ | ✓ | — |
| horizontal alignment | `align` | `text-anchor` | `text-align` | `align` (along the path) | — (items start-aligned) | — | `align` | `align` | `align` | `align` | — |
| vertical alignment | `valign` | — | `display-align` | — | `valign` | — | `valign` | `valign` | `valign` | — | — |
| `direction` | ✓ | (renderer's) | — | — | ✓ | ✓ | ✓ | ✓ | ✓ | ✓ | — |
| `text-indent` | ✓ | — | — | — | — | — (the gutter) | — | — | — | ✓ | — |
| `space-before` / `space-after` | — | — | — | — | `item-spacing` | — | — | — | — | ✓ | — |
| `paragraph-spacing` | ✓ | — | — | — | — | — | — | — | — | — | — |
| `padding` | ✓ | — | — | — | — | — | `cell-padding` | — | — | — | — |
| `fit` / `fit-min` | ✓ | — | — | — | — | — | — | — | — | — | — |
| overflow | `text-overflow`, `overflow` | — | `overflow` | — | — | — | — | — | — | — | — |
| outlining | `outline` | `x:outline` | `x:outline` | (always baked) | `outline` | — | `outline` | — | — | — | — |
| `x:border-*` | ✓ | ✓ | ✓ | ✓ | — | — | — | — | — | — | ✓ |
| `text-decoration`, `x:highlight`, `baseline-shift` | — | — | — | — | — | — | — | — | — | — | ✓ |
| glyph stretch | `glyph-x-scale` | `x:glyph-x-scale` | `x:glyph-x-scale` | — | — | — | — | — | — | — | — |

A cell's properties resolve cell › row › column › table (§6.15); a paragraph's and an item's over
their box or list (§6.14, §6.16); a run's over its element (§6.11). A `<x:tr>`'s or `<x:col>`'s
`bg` and a cell's `bg` are backgrounds, not type, and are listed in §6.15.

- **Measurement.** Words are measured once at the base size; trial sizes scale widths linearly.
- **Wrapping.** Greedy (first-fit): break only at whitespace. A token wider than the available width
  is placed alone (it overflows; see §6.6). No automatic hyphenation in v0.
- **Fitting** (shrink-to-fit, `<x:textbox>` only). Binary-search the font size in
  `[fit-min, font-size]` for the largest whose wrapped block fits the box height — and whose widest
  unbreakable word fits the content width (a lone long token is the only line greedy wrap lets
  overflow; a shrink box shrinks it in rather than spilling). Re-wrap each trial. In paragraph mode
  (§6.16) the search runs on the whole BLOCK's scale: every paragraph's size, the paragraph gaps,
  and first-line indents shrink together (a zoom), `fit-min` flooring the box's base size with
  per-paragraph overrides scaling proportionally.

### 6.2 `<text>` and `inline-size` — Rung 1 [implemented]

Point `<text>` passes through. With **`inline-size="W"`**, the text wraps to width `W` and flows
downward; the **first line's baseline is at `y`** (the SVG `<text>` convention), and subsequent
baselines step by `line-height · font-size` (default `line-height` = 1.2). Horizontal alignment uses
the inherited `text-anchor`.

### 6.3 `<textArea>` — Rung 2, SVG Tiny 1.2 subset [implemented]

Flowed text in a region, per the SVG Tiny 1.2 Recommendation.

| Property / attr | Values | Initial | Effect |
|---|---|---|---|
| `x`, `y` | length | 0 | region corner |
| `width`, `height` | length \| `auto` | `auto` | `width:auto` ⇒ no wrap; `height:auto` ⇒ grow (no clip) |
| `text-align` | `start` \| `end` \| `center` \| `justify` | `start` | inline alignment (`justify` extends Tiny 1.2 — §6.9) |
| `display-align` | `auto` \| `before` \| `center` \| `after` | `auto` (= `before`) | block alignment |
| `line-increment` | `auto` \| `<number>` | `auto` | line-box height; `auto` = 1.1 × font-size |
| `overflow` | `hidden` \| `visible` | `hidden` | `visible` renders every line past an explicit `height` (§6.6) |

**Layout.** Wrap to the width (or not, if `auto`). Baselines **step by `line-increment`** (the SVG Tiny
1.2 line-box height). `display-align` then positions the **cap-height ink band** (§6.5) —
`before`=cap-top at the top edge, `center`=band centred, `after`=band bottom at the bottom edge — so
centred text is optically centred, not biased low by the em box. With an explicit `height`, lines whose
**baseline** falls outside the region are **not rendered** (clipped; see §6.6).

**`<tbreak/>`** [implemented] — a forced line break, per SVG Tiny 1.2. Each `<tbreak/>` child ends the
current line and starts a new one; wrapping resumes independently on each side. Consecutive breaks
produce blank lines. The same element works inside `<x:textbox>` — plain or within an `<x:p>` —
where every line, wrapped or forced, steps by the same `font-size × line-height` advance. In a
`<textArea>` the step is `line-increment`; when that is `auto`, an authored `line-height` drives it
(`size × line-height`), else the SVG Tiny default (1.1 × size).

**Not yet implemented:** `xml:space="preserve"`, full UAX #14 line-breaking (we break on
whitespace), `editable`.

### 6.4 `<x:textbox>` — Rung 3, xsvg box [implemented]

Box text with diagram ergonomics. Shares `<textArea>`'s cap-height vertical model, differing in line
spacing (`line-height` vs `line-increment`) and keyword (`valign` vs `display-align`); see §6.5.

| Attr | Values | Default | Effect |
|---|---|---|---|
| `x`,`y`,`width`,`height` | length | — | box geometry (ignored when `in` is set) |
| `in` | `#id` | — | bind to a referenced shape (§6.10) |
| `padding` | length | 0 | uniform content inset |
| `align` | `start` \| `center` \| `end` \| `justify` | `start` | horizontal alignment (§6.9) |
| `valign` | `top` \| `middle` \| `bottom` | `top` | vertical alignment |
| `fit` | `none` \| `shrink` | `none` | shrink-to-fit (§6.1) |
| `transform` | SVG transform list | — | passes through to the element the box lowers to (the `<text>`, or the paragraph `<g>`): glyphs are laid out in the box's own user space, so rotating or scaling the box is this transform, as on a raw `<text>` |
| `fit-min` | length | 6 | font-size floor for `shrink` |
| `overflow` | `hidden` \| `visible` | `hidden` | `visible` renders every line, none cropped at the box (§6.6) |
| `line-height` | number | 1.2 | line advance multiplier |
| `text-indent` | length | 0 | first-line indent — the first line wraps to `width − indent` and is placed that far in from the start edge; **negative outdents** (a hanging first line). Applies to `start`/`justify` alignment |
| `direction` | `ltr` \| `rtl` | `ltr` | paragraph direction. Under `rtl` the `start` edge is the RIGHT edge (so `align="start"` right-aligns, `end` left-aligns, the indent insets from the right) and the emitted `<text>` carries `direction="rtl"`, leaving the glyph order of each line's logical string to the renderer's bidi algorithm (wrapping is on logical words either way). An `<x:p>` may set its own (§6.16). **v0:** lists and tables stay left-to-right; inline bidi is the renderer's (deterministic bidi is the Typography roadmap's) |

**An empty box has a first line.** With no text, the box lays one blank line where typing would
start — placed by `align`/`valign` exactly as a one-line text would be — and emits its `<text>` with
that one empty `<tspan x y>`. An empty `<x:p>` lays its blank line on the row it owns (§6.16), an
empty region-bound box (§6.10) in the first band with a span, an empty `<text inline-size>` at
its `x`/`y`, an empty `<x:li>` at its text column on the row it owns (§6.14, standalone or in a
box), and an empty `<x:td>`/`<x:th>` where its alignment would place one line (§6.15). Outlined
(§6.12), a blank line is nothing. So the empty element measures where its text will appear instead of at the origin, and
the layout seam (Incremental.md §6) reports the line for a caret to sit on.

### 6.5 Vertical alignment model (normative) [implemented]

Both box elements align on the **cap-height band** — the region from the first line's **cap-top** to
the last line's **baseline + descent** — positioning it optically rather than centring the em box
(which would sit low, since ascent > cap-height). They differ only in **line spacing** and the
keyword: `<textArea>` steps by `line-increment` and takes `display-align` (`before`/`center`/`after`);
`<x:textbox>` steps by `line-height · font-size` and takes `valign` (`top`/`middle`/`bottom`).

**Baseline-stability invariant (both):** alignment reserves the *font's* descent (a constant), not
the per-string ink. Therefore a descender-free and a descender-bearing label in the same box land on
the **same baseline** — descenders fill the reserved descent rather than shifting the text. This MUST
hold for every alignment.

### 6.6 Overflow & truncation — `text-overflow` [implemented]

Applies to box-bound text (`<textArea>`, `<x:textbox>`); not to point text or `inline-size` flow.

- **`text-overflow`** : `clip` *(initial)* | `ellipsis`. Unprefixed (CSS/SVG 2 name). `clip` is the
  default and reproduces SVG Tiny 1.2 behavior.
- **`overflow`** : `hidden` *(initial for these elements)* | `visible`. Unprefixed (CSS/SVG name).
  CSS's initial value is `visible`; a box crops by default, as SVG's UA stylesheet hides overflow on
  the viewport elements. Under **`visible`** nothing is cropped: every line renders where layout
  placed it — the block keeps its `valign` / `display-align` placement, so middle-aligned overflow
  spills both ways and bottom-aligned overflow spills upward, and nothing moves when cropping is
  lifted — and `text-overflow` has nothing to act on, block or inline (no ellipsis), as CSS's
  `text-overflow` acts only on clipped content. Curved region flow (§6.10) continues past the
  shape at its bounding-box width. The box itself is unchanged: its frame, `data-xsvg-frame`, and
  `fit` (which still runs first). In **editor output** (the source map on) each piece of a line
  that `hidden` would have dropped — its `<tspan>`, its outline `<path>`, its highlight and
  decoration rects, a list item's marker — carries **`data-xsvg-overflow="1"`**, so an editor
  can draw it differently (a ghost while the box is edited) without the document saying so;
  `text_layout` reports the same lines with `overflow: true`. An exported document carries no
  stamp, and the attribute itself is never copied to the output.

**Overflow axes.** *Block:* more wrapped lines than fit the content height. *Inline:* a line wider
than the content width (an unbreakable token).

**Order.** Resolve font size (apply `fit` first) → wrap → compute the fitting line count `C` (lines
whose **baseline** lies within the content height; `C` = all if height is `auto`) → apply
`text-overflow`. A line is counted by its baseline (block position), not its full ink band — so a
line whose cap-top or descent merely grazes the edge (e.g. a lone line in a box a hair shorter than
the type's ink band) **renders and visually overflows rather than vanishing**; only a baseline past
the box is genuine block overflow.

- **`clip`** — render lines `0 … C−1`; drop the rest. Inline overflow (and the ink of a grazing
  line) renders past the box (a clip path MAY be emitted at higher quality).
- **`ellipsis`** — render `0 … C−1`; if lines were dropped, the **last rendered line** is ellipsized;
  any rendered line wider than the content width is ellipsized. If `C = 0`, render nothing.

**Fit vs. truncate (not contradictory — sequential).** `fit` and truncation answer two different
questions: *should the font adapt to the box?* and *what becomes of whatever still overflows?*
`fit="shrink"` reduces *how much* overflows by shrinking the font, but only down to the `fit-min`
legibility floor; `text-overflow` then handles the residual at that floor. So truncation fires
**only when fit bottoms out at `fit-min` and the text still doesn't fit** — with no floor (or a
generous one) fit wins and nothing is truncated; with no `fit`, `text-overflow` acts at the authored
size. `text-overflow` is a single, general overflow control, independent of fitting.

**Ellipsizing a line** (`line`, `max_width`, marker `E` = `…` U+2026):
1. If `width(E) > max_width`, render nothing.
2. Strip trailing whitespace, then trim trailing **characters** until `width(line + E) ≤ max_width`
   (re-stripping exposed whitespace), so the result reads `word…` not `word …`.
3. If `line` is emptied, render just `E`.
4. Emit `line + E`.

Trimming is by character (CSS-like). v0 truncates at the **inline end** only; the marker is a single
`…` glyph. A future `x:ellipsis` MAY allow a custom marker.

| Edge case | Result |
|---|---|
| empty / whitespace-only | nothing |
| box too short for one line (`C=0`) | nothing |
| box narrower than `…` | nothing |
| text fits | no marker (== `clip`) |
| line trims to empty before `…` fits | just `…` |

**Differs from CSS/SVG 2:** one property covers **both** block (multi-line, like `-webkit-line-clamp`)
and inline overflow; implemented by emitting `<tspan>`s, so it renders without SVG-2 support.

### 6.7 Glyph width scaling — `x:glyph-x-scale` [implemented]

A purely **visual** horizontal scale on rendered glyphs. Applies to all three text front-ends:
unprefixed `glyph-x-scale` on `<x:textbox>`; `x:`-prefixed `x:glyph-x-scale` on plain-SVG `<text
inline-size>` and `<textArea>` (the prefix policy of §3 — a new attribute on a reused SVG element is
namespaced).

| Attr | Values | Initial | Effect |
|---|---|---|---|
| `glyph-x-scale` | `<number>` | `1` | multiply each line's advance width by this factor |

**Lowering.** Per emitted line, the compiler measures the natural advance `w`, then emits
`textLength="w · scale" lengthAdjust="spacingAndGlyphs"` on the `<tspan>`. Renderers stretch/compress
the glyphs and inter-glyph spacing to hit that length. **Layout is unchanged** — wrapping, fitting and
overflow all run at the natural width; only the final rendered glyphs are scaled. A value of `1` (the
initial) emits nothing. Empty lines are left untouched. When combined with `letter-spacing` (§6.8),
the `textLength` target is computed from the letter-spaced advance so the two compose.

### 6.8 Letter & word spacing — `letter-spacing`, `word-spacing` [implemented]

CSS/SVG tracking: uniform extra space between grapheme clusters (`letter-spacing`) and at each
inter-word gap (`word-spacing`), on every text element (unprefixed — both are existing SVG/CSS
names, §3).

| Attr | Values | Initial | Effect |
|---|---|---|---|
| `letter-spacing` | `normal` \| `<number>` | `normal` (= 0) | extra advance added per inter-grapheme gap |
| `word-spacing` | `normal` \| `<number>` | `normal` (= 0) | extra advance added per inter-word space |

**Values (normative).** A number of user units, negative allowed (`px` may be written; it is the
same unit), or `normal`. Nothing else is a value: a relative unit (`0.2em`, `10%`) or a `var()`
reference is invalid and, as §4.1 rules for every type property, the cascade falls through to
the next source — it is never read as its leading number, and on text the compiler lays out it
is not copied to the output either, so what renders is what was measured. Font-relative tracking would contradict the model below; a shared tracking value
is an `<x:font>` token's `letter-spacing` (§4.1), which is how every type property takes a theme
value. (`var()` names a *colour* token, and resolves where a paint or a geometry length such as
`x:corners` is read — never in the type block.)

**Model (normative).** Both are **absolute lengths** in user units — they do *not* scale with
`font-size` (so under shrink-to-fit the spacing stays put while glyphs shrink), matching CSS/SVG. They
are **additive on top of kerning**, not a replacement: the font's pair kerning stays in the glyph
advances (whatever the measurer models — real for canvas, none for the test fixtures) and the spacing
is layered over it. The rendered advance of a run of *n* grapheme clusters containing *s* inter-word
spaces is:

```
advance = kerned_advance(run) + (n − 1) × letter-spacing + s × word-spacing
```

**Layout-aware.** This spaced advance — not the raw glyph advance — drives wrapping, shrink-to-fit,
ellipsis truncation and alignment, so tracked text breaks and fits correctly. The attributes are then
emitted on the output `<text>` (or forwarded on a passed-through `<text inline-size>`); the renderer
reproduces exactly the width layout assumed. `normal` and `0` emit nothing. Counts use code points in
v0 (grapheme-cluster segmentation is a future refinement; wrapped lines join words with a single
space, so the inter-word count is exact); `font-kerning` is left at the renderer default (`normal`).

### 6.9 Justification — `text-align="justify"` / `align="justify"` [implemented]

Full-justify on the box front-ends (`<textArea>` via `text-align`, `<x:textbox>` via `align`). The
value `justify` extends the SVG Tiny 1.2 `text-align` vocabulary with the CSS/SVG 2 value (§3).

**Model (normative).** After wrapping, a line is **justified** — stretched to the content width — iff
**all** of:
- alignment is `justify` and the box has a **positive, known content width** (auto-width `<textArea>`
  has no target, so it degrades to `start`);
- it is **not** the last line of its paragraph (the last line, and the last line before each
  `<tbreak/>`, stay ragged — normal typographic convention);
- it contains **more than one word** (a lone word has nothing to stretch between).

An ellipsized line (§6.6) is never justified. Justified lines anchor at the **start** edge.

**Lowering.** A justified line's slack — the content width less the line's natural advance, every
run measured in its own style — is shared equally by its **spaces**: the line's `<tspan>` carries
`word-spacing="<authored word-spacing + slack per space>"`, which its runs inherit, and nothing else
changes (glyph shapes and letter gaps are untouched — contrast `glyph-x-scale`, §6.7). On a line
that would carry both, justification wins. A line that is exactly full carries no attribute. This is
what typesetting does, and it keeps text decorations whole: a `textLength`-stretched line (the v0
lowering) had its underline and strike-through drawn per glyph with the stretched gaps bare, a
dashed line. The layout seam reports each line's effective per-space advance
([Incremental.md](Incremental.md) §6), so a caret on a justified line is exact prefix math.

### 6.10 Shape binding & region flow — `<x:textbox in="#id">` [implemented]

Binds a textbox to a referenced shape instead of its own `x/y/width/height`.

- **`in="#id"`** resolves to any element in the document. A missing target renders nothing (a comment
  marker is emitted).
- If the target is a **`rect`**, the textbox uses its box and the rectangular model of §6.4/§6.5 —
  `fit`, `valign`, `padding`, `align` all apply. This is the common "label a box" case.
- **Any other fillable shape** (`path`, `circle`, `ellipse`, `polygon`, `polyline`) → text is flowed
  **inside the actual filled outline** (the Vision's *fit-text-in-polygon*): each line is wrapped to
  the shape's inside width *at that height*, so a triangle's lines shorten toward its apex and a
  circle's bulge across the middle.
- An **`x:` element** target contributes its **compiled output** (§4 *Reference resolution*) — text
  flows inside e.g. a `<x:boolean>` union's merged silhouette.

**Geometry seam (normative architecture).** Region geometry is obtained through a host-supplied
*shaper* — the geometric analog of the *measurer* (§4). The shaper rasterizes a filled path into a
coarse table of per-row inside-spans `[left, right]`; the pure layout then flows text into that table
(intersecting spans across each line box so glyphs never cross the outline). In v0 the browser is the
shaper — curve flattening, bounds, and inside-testing are deferred to `getBBox` + `isPointInFill` — and
native tests replay browser-generated raster fixtures. A pure-Rust shaper (flatten + scanline) is a
later backend behind the same seam.

**Alignment.** `align` (`start`/`center`/`end`) positions each line within its own span. `valign`
(`top`/`middle`/`bottom`) positions the flowed block within the region's vertical extent: a first pass
sizes the block, then the flow re-runs from a shifted start (so each line still gets the span at its
final height — a middle-aligned block in a diamond straddles the widest band). The shift clamps to 0
when the block is taller than the region, so it never drops words top-alignment wouldn't.

**v0 scope.** No **shrink-to-fit** in region mode (rect fast-path only). `text-overflow` clips at the
region's bottom and can ellipsize the last line. Vertical resolution is coarse (row height ≈
font-size ⁄ 3). Any outline whose every horizontal slice is a **single run** flows correctly —
including vertical-pinch concavities like an hourglass (lines just narrow at the waist). A row that
splits into **two runs** (a donut, a horizontal bowtie, a `U`) collapses to its outer
`[leftmost, rightmost]` span, so text bridges the gap — v0 has no multi-span rows. A word wider than a
line's span still overflows the outline (the usual lone-word rule) unless `text-overflow="ellipsis"`
trims it.

### 6.11 Styled runs — `<tspan>` [implemented]

Inline styling inside `<textArea>` and `<x:textbox>`: a child `<tspan>` is a **run** whose text
shares the surrounding paragraph but overrides its paint/style. This reuses SVG's own inline-span
element (§3, reuse-unprefixed) — the same `<tspan>` the compiler emits, now also read on input.

| Overridable on a run | Notes |
|---|---|
| `fill` | per-run colour |
| `font-weight`, `font-style` | e.g. bold / italic words |
| `font-family` | per-run typeface |
| `text-decoration` | `underline` / `line-through`, or both — paint-only; **baked** as a `<rect>` per run per line in the run's colour behind the text (renderers draw SVG decorations per glyph under `letter-spacing` or `textLength` and leave the gaps bare), spanning exactly the measured advance; position and thickness are the font's own lines where the measurer has them, else where its underscore sits, else a tenth of an em down and 0.06 em thick, the strike centred at half the x-height. `overline` is ignored. |
| `font-size` | per-run size: a length in user units, or `%` / `em` **of the paragraph's size** (nested runs resolve against the paragraph, not the enclosing run) |
| `baseline-shift` | `super` / `sub` / a length or percentage — a raised or lowered run (super/subscript with a smaller `font-size`), emitted verbatim |
| `href` | a hyperlink: the run lowers to an SVG `<a href>` around its text (paint overrides nest a `<tspan>` inside it); an authored `<a>` child of the box reads the same way. Authored, so it passes verbatim like every authored URL ([Sandbox.md](Sandbox.md) §1) |
| `x:highlight` | a background colour behind the run (the highlighter). SVG text has no background, so it **bakes to a `<rect>` per run per line before the `<text>`**: the run's advance (in its own style, stretched with a justified line) by the em box of its size (ascent above, descent below the baseline), moved with the run's `baseline-shift` (a length exactly; `super`/`sub`/`%` by Chromium's measured model, ± half the em box and % of the run's size, so another renderer may set a sub/superscript slightly apart from its box). Under `direction="rtl"` highlights lay leftward from the start edge in logical order, which is right for right-to-left text; **mixed bidi is not handled in v0**: an embedded left-to-right word or number is reordered by the renderer and its highlight lands on the wrong glyphs. Plain output is untouched |
| `x:border-width` / `x:border-color` / `x:border-opacity` | the run's own border (§6.17), lowered on its `<tspan>`; each attribute the run leaves out is taken from the enclosing `<tspan>`, else from the nearest bordered container — the box around a paragraph, item or cell included — so a run naming only a colour keeps the box's width |

**Model (normative).** Runs affect a word's **advance** (weight/style/family/size change glyph
widths), so each word is measured in its own run style and wrapping stays correct; a run boundary
may fall mid-word (two pieces, no break between them). An inter-word space belongs to a run only when
the words on **both** sides share that run's style; at a style boundary it is base-styled — so an
underline ends at its run's last glyph and continues between two underlined words (the
word-processor convention). **Mixed sizes step each line by its own tallest run**: a line's size is
the largest run size on it (the paragraph size for a blank line), its advance is that size ×
`line-height`, and the block's cap band runs from the first line's cap-top (at *its* size) through
every following line's own advance to the last line's descent (at *its* size) — so a line holding a
larger word stands taller and its neighbours keep their spacing, exactly as a word processor lays
mixed type. Inter-word spaces are measured at the size of the run they sit in, as the renderer draws them, so a line of large type wraps where it would actually overflow. Uniform sizes reduce to the classic constant step. `fit="shrink"` scales run sizes with
the base and sums the per-line heights. Runs share the paragraph's `letter-spacing` and
`word-spacing`; `baseline-shift` never changes a line's metrics. Nested `<tspan>`s compose (inner
wins). `<tbreak/>` still breaks across runs.

**Lowering.** Each output line is one positioning `<tspan x y>` (which also carries any justify /
`glyph-x-scale` `textLength`); within it, base-styled text is emitted bare and each run becomes a
nested `<tspan>` carrying only the attributes that differ from the base `<text>`. So a plain paragraph
emits exactly as before (no nested spans). Ellipsis truncates from the last run inward.

**Where.** Styled runs apply on every laid-out text front-end: `<textArea>`, `<x:textbox>` (incl.
`in="#rect"`, its paragraphs and lists), curved-shape region flow (§6.10), and `<text inline-size>`
(each `<tbreak/>` starting a new flow one advance below the last); `<x:list>` items and `<x:table>`
cells; and — paint only — `<x:textpath>` (§6.13) and outlined text (§6.12). Highlights and
decorations bake behind `<text inline-size>` as behind a box.

**v0 limits.** A `<textArea>` measures runs at their sizes but steps by `line-increment` regardless (SVG
Tiny semantics), and curved region flow samples its rows at the base line height; only `<x:textbox>`
(and its paragraphs) steps mixed sizes per line. A run's hand-written `stroke*` is not lowered — its
border is the run-level stroke.

### 6.12 Create outlines — `outline="true"` [implemented]

Turn a text element's glyphs into vector `<path>` geometry at compile time ("Create Outlines" in
Illustrator terms). Set `outline="true"` on `<x:textbox>`, `<x:list>` or `<x:table>`, or the
prefixed `x:outline="true"` on the plain SVG `<text>` and the reused `<textArea>` (§2). Layout is unchanged — outlining is a purely **emit-time** transform applied
after wrapping, fitting, and alignment have run.

**Model (normative).** Each laid-out line is traced from its text at the element's **base style** and
emitted as a `<path>` inside a single `<g>` that carries the element's paint — `fill` plus any
`stroke*` / `paint-order` (so an outline can be filled, stroked as a keyline, or both). Outlining is
**all-or-nothing per element with graceful fallback**: if the backend cannot outline *every* line
(e.g. the font's bytes are unavailable), the element falls back to live `<text>` unchanged — so an
outline request never breaks a drawing, it only upgrades it when the font is present. Lines are
anchored by their measured width (`text-anchor` start/middle/end resolved to an `x` origin), matching
the live-text placement.

**The seam.** Outlines come from a platform `GlyphOutliner` (parallel to the `Measurer`/`Shaper`
seams of §4): given a run, its style, size, and baseline origin, it returns a path `d` or `None`. The
browser adapter backs it with [fontkit](https://github.com/foliojs/fontkit) and therefore needs the font's
**bytes** — the host application registers fonts by family (a family with no registered font ⇒ live
`<text>`). Arbitrary installed system fonts are not outlinable this way.

**Fonts by name (reference app).** So a source needn't ship font bytes, the web app resolves a
`font-family="-x-google-<Name>"` marker by fetching that family from Google Fonts once (css2 →
woff2 → decompressed to sfnt by a vendored decoder), then (a) registering it with the outliner and
(b) adding it to the document via `FontFace` so **live `<text>` and canvas metrics** use the real face
too — not only the outlined `<path>`. The marker is stripped to the bare family before compile, so a
resolution failure degrades to the normal live-`<text>` fallback. This is app-level font provisioning,
not part of the interchange format.

**Why.** The drawing then carries the **true display face as geometry** — it renders identically
anywhere, with no font install or `@font-face` embed, at the cost of selectable text (a hidden `<text>`
layer for searchability is future work, §G). This is also the prerequisite for the *text-as-vector-art*
effects of the remaining pillars (§7): geometry warp/envelope and mesh-fill applied to glyph outlines.

**Paint runs.** A run's **paint** — its `fill` and its border (§6.11, §6.17) — does apply: a line
holding a painted run is traced run by run, each piece at its pen position in the whole line (the
line's own advances, so kerning across a run boundary is kept and the pieces sit where one trace
would), one `<path>` per piece carrying the paint it overrides. With a border in play — the
element's or a run's — the pieces paint in **two layers**, every border and then every fill (the
order a single path gives), so a run's border never covers its neighbour's glyphs. Whitespace-only
runs draw nothing. A warp (§7.3) bends the pieces like any other path.

**v0 limits.** Outline mode uses the base style per line: per-run **typography** (§6.11 weight,
style, family, size), `justify` (§6.9), `glyph-x-scale` (§6.7), and `letter-spacing`/`word-spacing`
(§6.8) do not apply to the traced path, and curved-shape region flow (§6.10) keeps its own per-line
placement.

**Runs.** A run that paints (its fill, its border) or sets its own type (a weight, a slant, a face, a size) is traced as its own piece in its own style, the pen advanced by that style's width. A line with `letter-spacing`, `word-spacing` or justify slack is traced glyph by glyph at the pens the live text is laid by (the kerned advance, the tracking after every glyph, the word gap and the slack after each space); a `glyph-x-scale` stretches the traced line from its left edge as the live `textLength` does. **Where it applies (2026-10).** Every text front-end the compiler lays out: a textbox in single
flow, in paragraph mode (each paragraph and list item traced in its own style, generated markers
with them) and bound to a shape, `<textArea>` and `<text inline-size>` (`x:outline="true"`), a
standalone `<x:list>` (every item's lines and every generated number or text marker; a drawn
bullet stays the shape it is), an `<x:table>` (every cell's lines; the cell boxes and rules stay
rects), and the deforming text-on-path effects; `follow` and `stair` are live by design and have no outline form.
**Point text** — a plain `<text>` — is traced on `x:outline="true"` or when forced: each pen
position a path in the font the chunk composes from the `<text>` down, in its own paint (a
`<tspan>`'s `fill`, its border), the `text-anchor` applied over each SVG text chunk (the run from
an absolute `x`/`y`); per-glyph `x`/`y`/`dx`/`dy` lists, `rotate`, `textLength`, `baseline-shift`
and a `<textPath>` child are refused rather than mis-traced, and the element stays live. A run's
highlight and decoration bake as rects beside the paths as they do beside live text. Outlining
stays all-or-nothing per element, silent in a render; an editor that needs the answer asks
`to_path` ([Incremental.md](Incremental.md) §11), which also converts a basic shape to its `<path>`.
Every contour comes out **closed** (`Z`) whichever outliner traced it — opentype.js draws a
line back to the start instead of closing, which a fill hides and a path editor does not — so a
converted glyph is a closed shape to the editor's tools. Pinned by `npm run check:outline`: live
and outlined text render to the same pixels through resvg.

### 6.13 Text on a path — `<x:textpath>` [implemented: skew, rainbow]

Bind a text run to an open path: the run is laid out on a straight baseline, **outlined** (§6.12), and
its geometry **warped onto the path**. This is a **specialization of the geometry-transform pipeline
(§7)** — the outlined run is the source geometry, and the reference path derives the **field** (§7.2)
that the §7.1 bake applies — and it mirrors Illustrator's *Type on a Path* effects. The `effect`
attribute just **selects the field**: **skew** = the *displacement* field (§6.13.1); **rainbow** =
the *path-follow* field (§6.13.2); **stair** = the displacement field applied **per-glyph** instead
of per-point, on live `<text>` (§6.13.3).

Letter and word spacing (§6.8) apply along the baseline before the path effect.
Alignment and caret positions use the spaced advance. The live `follow` effect
carries the spacing onto its SVG `<text>` element.

**Surface.**
```xml
<path id="wave" d="M0,40 C60,0 140,80 200,40" fill="none"/>
<x:textpath in="#wave" effect="skew" font-family="-x-google-Anton" font-size="32" fill="#111">rides the wave</x:textpath>
```
- **`in="#id"`** *(required)* — the reference path (an open `<path>` / `<line>` / `<polyline>`, or an
  `x:` element whose **compiled output** supplies the path — §4 *Reference resolution*). Like
  `<x:textbox in="#shape">` and `clipPath`, only its **geometry** is used; its own paint is ignored.
- **`effect`** — `skew` *(default; §6.13.1)* | `rainbow` *(§6.13.2)* | `stair` *(§6.13.3)* |
  `ribbon` *(§6.13.4)* | `follow` *(§6.13.5)*.
- **`baseline-shift`** — length, default `0`: offsets the run's baseline from the path along the
  **local normal** — positive lifts the text above the path, matching SVG `baseline-shift`
  semantics. Applies to every effect (under skew, where the normal is not computed, it is a plain
  vertical lift). Two runs on the same path with opposite shifts sit above and below it.
- **`align`** — `start` *(default)* | `middle` | `end`: where the run sits within the path's
  **extent** — its x-extent under skew, its **arc length** under rainbow. The slack
  (`extent − run width`) may be negative (a run longer than the path); `middle`/`end` then shift
  before the path's start, symmetric with the past-the-end overshoot.
- **`start`** — an absolute head-start (user units) added after `align`: x units under skew, arc
  length under rainbow (default `0`).
- Standard text attributes apply: `font-*`, `fill`, `stroke*` (the emitted outline carries them, §6.12),
  `letter-spacing`, `word-spacing`, the border (§6.17) on every effect, `text-transform` (§6.18).
- **Paint runs.** A `<tspan>` may repaint part of the run: its `fill` and its border
  (`x:border-width` / `x:border-color` / `x:border-opacity`, each inherited from the enclosing
  `<tspan>` or the element when the run does not set it). Paint only — the run's **typography** stays
  the element's (`font-*` and `font-size` on a `<tspan>` are ignored), since paint moves no glyph: the
  run is shaped and placed exactly as without runs. Outlined effects trace each painted stretch at its
  pen position in the whole string (kerning across the boundary kept) and bend it by the same field,
  one `<path>` per stretch; with a border in play the pieces paint in **two layers**, every border and
  then every fill, so a run's border never covers its neighbour's glyphs. Live effects (`follow`,
  `stair`, the straight fallback) write the stretches as `<tspan>`s carrying their paint.
- **Single line only** — a path is a 1-D track, so `inline-size`/wrapping do not apply; a run longer than
  the path's x-extent is clipped at the end.

**Model (normative).** The run is shaped on a flat baseline (`y = 0`, advancing in `x` from `start`),
producing glyph outlines (§6.12). Let **`f(x)`** be the reference path's **height profile** — its `y`
at horizontal position `x`. The compiler samples `f` from the path; the path **SHOULD be single-valued
in `x`**, and where it is not, the first (topmost) `y` at that `x` is used.

**6.13.1 Skew — 1-D vertical displacement [implemented].** The §7.2 **displacement** field: every outline
point maps

> `(x, y) → (x, y + f(x) − baseline-shift)`

so glyphs stay **upright**, vertical strokes stay vertical, and horizontal edges tilt by the local slope
`f'(x)` — the vertical **shear** Illustrator calls *Skew*. There is **no arc-length reparameterization
and no normal offset**, hence no generic path-offsetting — the cheapest field. It runs through the §7.1
bake unchanged (flatten → displace → refit), emitted as one `<path>` per run inside a
`<g fill=… stroke=…>` (exactly as §6.12); the flatten tolerance is the graded quality knob.

**6.13.2 Rainbow — arc-length follow + deform [implemented].** The §7.2 **path-follow** field:
reparameterize by arc length (text-`x` → distance `s` along the path) and map every outline point

> `(x, y) → P(s) + (y − baseline-shift)·N(s)`,  `s = x`

where `P(s)` is the path point at arc length `s` and **`N(s)` is the unit normal — the tangent rotated
+90° in the y-down coordinate system** (for a left→right path `N` points down, so ascenders rise above
the curve and positive `baseline-shift` lifts the run off it). This both rotates *and* deforms glyphs
along the curve: each point is mapped independently, so strokes compress on the inside of a bend and
stretch on the outside. Unlike skew there is **no single-valued-in-`x` restriction** — loops and
vertical segments are fine. **Beyond either end** of the path the frame extends **straight along the
end tangent**, so a run longer than the path continues rather than bunching at the endpoint. **The
bake is native** (§7.1, in `xsvg-core`): the reference path flattens into an arc-length frame, and
the outlined run — the browser supplies only the glyph geometry and its advance width — runs the
standard pipeline with the quality-graded **text tolerance** (0.1 / 0.025 / 0.005 — glyphs are
judged at reading distance, so text bakes tighter than shapes) and adaptive subdivision. For a
*non-deforming* follow, use `effect="follow"` (§6.13.5).

**6.13.3 Stair Step — per-glyph steps, live text [implemented].** The authorable stepped baseline:
glyphs stay upright and **undeformed**; each is absolutely positioned via per-glyph `x`/`y` lists —
`x` from kerned prefix advances plus the §6.8 spacing gaps (honoring `align`/`start`), `y =
f(x_glyph) − baseline-shift` sampled from the **native height profile**. Because it lowers to live
`<text>` (never the outliner), it **needs no font bytes**, stays selectable, and uses the live
face — the one path effect available everywhere (only the *measurer* is required).

**6.13.4 3D Ribbon — normal-offset heights [implemented].** Skew's complement: the baseline rides
the height profile exactly as §6.13.1, but glyph heights offset along the profile's **normal**
instead of straight up —

> `(x, y) → (x, f(x)) + (y − baseline-shift)·N(x)`

with `N(x)` the profile's unit normal. Vertical strokes tilt perpendicular to the path while
horizontal strokes stay parallel to it — the twisting-ribbon look. Like skew (and unlike rainbow)
there is no arc-length reparameterization; the path is read as a height field, single-valued in `x`.

**How the three warping effects relate** — same skeleton, two independent choices:

| effect | glyph advance measured… | glyph "up" points… | consequence |
|---|---|---|---|
| skew | along **x** | straight up | upright letters; x-extent preserved |
| ribbon | along **x** | along the **normal** | letters lean with the slope; x-extent preserved, but glyphs stretch by `√(1+f′²)` along steep sections |
| rainbow | along **arc length** | along the **normal** | letters rotate rigidly, constant width/spacing on any curve; the run consumes arc length, not x |

**6.13.5 Follow — SVG's native `<textPath>` [implemented].** The *non-deforming* follow: lowers to
live `<text><textPath href="#id">`, so glyphs stay undeformed and the text stays **selectable** —
the renderer does the following. `align`/`start` compile to `startOffset` (resolved against the
path's arc length and the measured run width); `baseline-shift` is forwarded as the presentation
attribute. Needs no font bytes; the trade-off is renderer-dependent glyph placement and no §7
warping — it is the one effect whose output uses `<textPath>` rather than baked geometry.

**Degradation [implemented].** The warping effects need the glyph outliner (§6.12). If it is
unavailable (no font bytes), the **height-profile effects (skew, ribbon) degrade to the stair-step
lowering** (§6.13.3) — same field, per-glyph instead of per-point. Rainbow, or a run whose height
profile can't be sampled, degrades to a straight `<text>` at the element's `x`/`y` — the document
never breaks.

**v0 limits.** Single line; base style per run (per-run `<tspan>` styling, `justify`, `glyph-x-scale`
do not apply, as §6.12); for skew the path is treated as a height field (single-valued in `x`). The
run width used by `align` matches the geometry being placed: the outline advance for warped runs (no
letter/word-spacing, §6.12), the spacing-inclusive advance for the stepped fallback. The
non-deforming follow is `effect="follow"` (§6.13.5), SVG's own `<textPath>`.

### 6.14 Lists — `<x:list>` / `<x:li>` [implemented]

A `<x:list>` is a vertical stack of `<x:li>` items, each flowed and wrapped like a mini
`<x:textbox>` but with a **hanging indent**: the marker sits in the gutter and continuation lines
align to the text column, not back under the marker. It is the ordered/unordered list SVG never
got, and lowers to a `<g>` of drawn bullet shapes, one plain `<text>` of generated
number/character markers, and **one `<text>` of positioned `<tspan>`s per item** — live and
selectable, with each item's `<text>` source-mapped to its `<x:li>` (like table cells and
paragraphs) so editors can address every item's rendered glyphs individually. An item is a **run
leaf** like a textbox: inline `<tspan>` runs (§6.11, mixed sizes included — every line steps by its
own largest run, the first line of an item included, so a large run opening an item pushes the
item down instead of rising into the one above; the list's top and bottom edges follow its first
and last lines' sizes) render styled, and `<tbreak/>` forces a line within the bullet.

```xml
<x:list x="40" y="80" width="300" list="bullet" font-size="14" item-spacing="5">
  <x:li>Top-level item that wraps under its own text column</x:li>
  <x:li indent="1">A nested item — one indent step in</x:li>
  <x:li indent="2">Deeper still</x:li>
</x:list>
```

| Attribute (on `<x:list>`) | Values | Meaning |
|---|---|---|
| `list` | `bullet` *(default)* / `number` / `none` | marker style for the whole list (an `<x:li>` may override its own) |
| `marker` | `disc` / `circle` / `square` / `dash`, or any literal string | force a marker: a named **drawn shape**, else a literal text marker (`▸`, `—`, `★`, …); overrides the `list` cycle |
| `marker-size` | number (default `1`) | scale factor on the drawn bullet shapes |
| `marker-fill` | color (default = `fill`) | marker color (shapes and number/character markers) |
| `x` `y` `width` | length | the block's left edge, **top**, and content width; or take them from `in="#rect"`'s bbox |
| `in` | `#id` | bind geometry to a referenced shape's bounding box (a baked reference, §4); also supplies the height for `valign` |
| `valign` | `top` *(default)* / `middle` / `bottom` | vertical placement within the height (from `in="#rect"` or an explicit `height`) |
| `indent` | length (default `1.5em`) | the per-level indent step |
| `marker-gap` | length (default `0.5em`) | gap between the marker and the text column |
| `item-spacing` | length (default `0.35em`) | extra vertical gap between items |
| `font-*`, `line-height`, `letter-spacing`, `word-spacing`, `fill` | as §6.1 | base style for every item; an `<x:li>` may set any of them over the list (the type block of §6.1), and its own `direction` |
| `transform` | SVG transform list | passes through to the `<g>` the list lowers to, as on a table (§6.15) |

Each **`<x:li>`** is one item; `indent="N"` sets its **nesting level** (0 = top). Every level steps
the text column right by `indent` and **cycles the marker**. Bullet markers are **drawn shapes**, not
font glyphs (so they don't vary by font, and are optically balanced): a filled **disc**, a hollow
**ring**, then a filled **square**, repeating every three levels. The shapes are **area-compensated** —
the square's side is `r·√π` so its area equals the disc's (its diagonal stays inside the disc's
diameter), and the ring's outer diameter is enlarged ~12% since a hollow mark reads lighter than a
filled one. Numbers cycle decimal → lower-alpha → lower-roman and keep an **outline counter per
level**, restarted whenever nesting pops back to a shallower level (so `1. 2. a. b. 3.`), right-aligned
into the gutter so `1.` and `10.` share a column edge. An `<x:li marker="…">` (or `marker` on the
list) overrides with a named shape or a literal character, and an `<x:li font-size="…">` overrides
just that item's size (a smaller sub-point) — it inherits the list's size and line-height otherwise,
and its marker scales to match. `direction` on the list, or on an item over it, is §6.4's: under
`rtl` the item's text starts from the right edge of its column (the marker gutter stays on the
left). An empty item still advances one line and lays its blank line there (§6.4); `list="none"` suppresses the
marker but keeps the indent.

**v0 limits.** One style per item beyond `font-size` (inline `<tspan>` fill/weight styling is not yet applied inside an item); no
shrink-to-fit or height clipping — the list flows from `valign` within the height but doesn't shrink
to fit it; number/roman/character markers are live text (the glyphs must exist in the font), while
bullet shapes are drawn and font-independent.

### 6.15 Tables — `<x:table>` / `<x:tr>` / `<x:td>` / `<x:th>` [implemented]

A `<x:table>` is a grid of `<x:tr>` rows of `<x:td>` (body) / `<x:th>` (header) cells. It follows the
**presentation-table model** — the one Google Slides/Draw and Canva use, and deliberately *not*
HTML's auto-layout: **column widths are author-set, row heights grow to fit content.** Each cell
wraps its text to its column width (the §6.4 area layout) and the tallest cell sets the row's height.
It bakes to plain `<rect>`s (cell backgrounds + grid) plus positioned `<text>` — no live table needed.

```xml
<x:table x="28" y="60" width="664" cols="150 * 2*" cell-padding="10" header-fill="#eef2ff">
  <x:col font-weight="600"/>
  <x:tr><x:th>Feature</x:th><x:th>What it does</x:th></x:tr>
  <x:tr><x:td>Text layout</x:td><x:td>wraps, fits, justifies — this cell grows the row</x:td></x:tr>
</x:table>
```

| Attribute (on `<x:table>`) | Values | Meaning |
|---|---|---|
| `x` `y` `width` | length | top-left and total width; or take them from `in="#rect"` |
| `cols` | list | per-column width: a **length** (fixed) or a **flex weight** (`*` = 1, `2*` = 2). Flex columns split what remains after the fixed ones; a missing/blank column is flex-1, so no `cols` gives even columns |
| `cell-padding` | length (8) | inset inside every cell |
| `row-min-height` | length (0) | floor for a row's computed height |
| `direction` | `ltr` *(default)* / `rtl` | the cells' paragraph direction (§6.4), resolved cell › row › column › table like `align` |
| `stroke` / `stroke-width` | color / length | grid line color and width (`0` = no lines) |
| `cell-fill` / `header-fill` | color | default background for `<x:td>` / `<x:th>` cells |
| `stripe` | color | zebra background for every other **body** row (rows with no header cell); the first data row is unstriped |
| `fill`, `align`, `valign`, `font-*` | as §6.1 | default text color, alignment, and style for all cells |
| `transform` | SVG transform list | passes through to the `<g>` the table lowers to: cells are laid out in the table's own user space, so rotating or scaling the table is this transform, as on a textbox (§6.4) |

`<x:th>` cells default to **bold** and the `header-fill` background. The same cell properties —
`align` / `valign` / `fill` (text color) / `bg` (background) / `font-*` (family/size/weight/style/
line-height — a per-cell font-size also grows its row) — may be set at three levels: on an
**`<x:col>`** child (one per column, in order, before the rows — HTML's `<col>`; a column's
defaults, so a bold first column is one element, not an attribute on every cell), on an
**`<x:tr>`** (the row's defaults — a header row's tint or weight), and on the cell. A property
resolves **cell › row › column › header default › table**. Background precedence within a level
is `bg` › header › stripe › `cell-fill`. An editor that inserts a row or column therefore creates
plain cells and the look holds. The table **auto-heights** to its content (rows stack top-down).
Each cell compiles to its own `<g>` carrying the source range of its `<x:td>`/`<x:th>` — so a viewer's
inspector resolves a click to the individual **cell**, not the whole table.

A cell is a **run leaf** like a textbox: inline `<tspan>` runs (§6.11, mixed sizes included) render
styled and `<tbreak/>` forces a line — the row grows to the cell's cap band (first line's cap-top to
last line's descent, each at its own size).

**v0 limits.** No `colspan`/`rowspan` (merged cells) and no **content-driven column widths** — columns
are author-set, exactly as the presentation tools do; both are deliberate scope choices, not
oversights.

### 6.16 Paragraphs — `<x:p>` [implemented]

A `<x:textbox>` whose children are `<x:p>` elements (and `<x:list>` blocks, below) flows them as **separate paragraphs**, stacked
top-down inside the box with vertical gaps — the multi-paragraph body real documents need, rather
than one endless run. Each paragraph wraps to the content width and carries its own alignment,
indent, style, and spacing.

```xml
<x:textbox x="40" y="60" width="384" height="360" font-size="14" paragraph-spacing="14">
  <x:p font-size="22" font-weight="800" space-after="6">A heading paragraph</x:p>
  <x:p text-indent="22">A body paragraph, led in by a first-line indent…</x:p>
  <x:p align="justify">…and a justified one, keeping the paragraph gap above it.</x:p>
</x:textbox>
```

| Attribute | On | Meaning |
|---|---|---|
| `paragraph-spacing` | `<x:textbox>` | default gap after each paragraph (its `space-after` default). Unset, it is **0.35 × font-size** — the same default rhythm lists use for `item-spacing` — so paragraphs read as paragraphs while a `<tbreak/>` line stays at the bare advance; author `0` for line-tight stacking |
| `space-before` / `space-after` | `<x:p>` | extra gap above / below this paragraph (`space-after` defaults to `paragraph-spacing`) |
| `direction` | `<x:p>` | this paragraph's direction (`ltr` / `rtl`), overriding the box's (§6.4) |
| `align` | `<x:p>` | per-paragraph alignment (else the box's) |
| `text-indent` | `<x:p>` | first-line indent (§6.6), per paragraph; defaults to zero even when the box sets an indent for its own single flow |
| `font-*`, `letter-spacing`, `word-spacing`, `fill` | `<x:p>` | per-paragraph style over the box defaults (the spacing shrinks with the size under `fit="shrink"`) |

**Lists inside a textbox.** A `<x:list>` may stand among the paragraphs as a block of the same
stack: its items flow as paragraphs with the list's gutter — each `<x:li>` laid out on the text
column `(indent + 1) × indent-step` in from the content edge (the list's `indent`, default
1.5em), its marker drawn in the gutter `marker-gap` before that column, with the list's
`item-spacing` between items and the paragraph gaps around the list — under the box's
shrink-to-fit, `valign` and padding like any paragraph. The list's placement attributes (`x`,
`y`, `width`, `height`, `in`) are ignored inside a box; its `list`, `marker*`, `indent`,
`item-spacing`, `font-*` and `fill` apply. So one box holds a heading, bullets and a closing
paragraph, the way a presentation text box does; the standalone `<x:list>` (§6.14) remains for a
list placed on its own.

```xml
<x:textbox x="40" y="60" width="384" height="240" font-size="14" fit="shrink">
  <x:p font-weight="800">Agenda</x:p>
  <x:list list="bullet"><x:li>Where we are</x:li><x:li indent="1">the numbers</x:li></x:list>
  <x:p>Questions after.</x:p>
</x:textbox>
```

Paragraphs stack by **baseline advance** (the editor convention): a paragraph's first baseline sits
one line advance — its own `font-size × line-height` — below the previous paragraph's last
baseline, plus `space-after` of the first and `space-before` of the second (default gap 0.35em, so
an Enter reads as a paragraph and a `<tbreak/>` as a plain line). A paragraph break is
therefore never tighter than a wrapped line, and an **empty `<x:p>` owns one blank row** (it emits
no glyphs but takes its line advance — the blank line an editor's double-Enter produces). The
whole stacked block is then placed by the box's `valign` (top/middle/bottom), and lines whose
baseline leaves the box are clipped, and `text-overflow` (§6.6) then applies across the block:
under `ellipsis` the last line that renders — in whichever paragraph it falls, including when a
later paragraph was dropped whole — is ellipsized, as is any line wider than its paragraph. Each
`<x:p>` compiles to its own `<text>` carrying its source
range (a click resolves to the paragraph); `<tspan>` runs inside a paragraph keep their styling,
and a `<tbreak/>` forces a line break **within** the paragraph at the same line advance.
`fit="shrink"` applies to the whole block (§6.1: the scale is searched, so all paragraphs shrink
together). Textbox borders (§6.17) and raw SVG strokes apply to the glyphs in every paragraph
in both live text and create-outlines (§6.12) output. Paragraph layout applies to rectangular
boxes, including `in="#rect"`. A curved `in="#shape"` region flows the text as one block.

### 6.17 Bordered text — `x:border-width` / `x:border-color` [implemented]

A **bordered-text effect**: an outline that hugs each glyph, sitting *behind* the fill so it never
thins the letters. It is a convenience over SVG's own text `stroke` — the trick a designer would
otherwise hand-tune (double the stroke, push it behind the fill, round the joins) is applied for you.

```xml
<x:textbox x="20" y="20" width="520" height="104" font-size="92" align="center"
           fill="#ffffff" x:border-width="4" x:border-color="#1e1b4b">BORDERED</x:textbox>
```

| Attribute | On | Meaning |
|---|---|---|
| `x:border-width` | any xsvg text element | width **visible outside** each glyph (default `3` when only `border-color` is set) |
| `x:border-color` | any xsvg text element | border paint (default `#000000` when only `border-width` is set); accepts a `var(--token)` |
| `x:border-opacity` | any xsvg text element | optional border opacity |
| `x:border-offset` | `<x:textbox>` | Two signed lengths, horizontal then vertical, in local user units, `px`, or `em` of the fitted paragraph. Positive values move the border right and down. Default `0 0`. |

For example, `x:border-color="navy" x:border-offset="0 0.1em"` paints the border a tenth of an em below the glyphs. The fill, wrapping, baselines and caret positions stay in place. Both lengths must be valid. An invalid pair or an offset without a textbox border has no effect.

It compiles to `stroke` / `stroke-width` / `paint-order="stroke"` / `stroke-linejoin="round"` on the
emitted `<text>` (or on the outlined `<g>` under create-outlines, §6.12). The emitted `stroke-width`
is **doubled**, because a centered stroke is half-hidden by the fill — so `x:border-width="4"` shows
`4` units of border. Applies to `<x:textbox>`, `<x:textpath>` (§6.13), `<textArea>`, outlined text
(§6.12), and plain SVG `<text>`, `<tspan>` and `<textPath>` — where it is paint only, so it needs
nothing of the text's positioning (a run's own border is its `<tspan>`'s). With `x:border-*`
present the border **is** the stroke: hand-written `stroke*` and `paint-order` attributes on that
element are not emitted. Without it they pass through unchanged.

These are **declared** parameters (`describe()` reports them on `<x:textbox>` and `<x:textpath>`),
so an editing host offers them like any other. They carry their namespace in the declaration:
they are `border-width` *in the xsvg namespace*, and a host spells them with whatever prefix the
document binds — see docs/Extensibility.md §10.3.

### 6.18 Case — `text-transform` [implemented]

CSS's `text-transform`, its case-mapping subset: the text **renders** in capitals (or small
letters) whatever case it was typed in. The source keeps what the author wrote, so the editable
value never changes; turning it off brings the typed case back. Unprefixed — an existing CSS name (§3).

| Attr | Values | Initial | Effect |
|---|---|---|---|
| `text-transform` | `none` \| `uppercase` \| `lowercase` | `none` | the case every character renders in |

**Where.** On every text element the compiler lays out or emits — `<x:textbox>`, `<x:p>`,
`<x:list>` / `<x:li>`, `<x:table>` (and its cells through the cell › row › column › table
cascade, §6.15), `<x:textpath>`, `<text inline-size>`, `<textArea>`, plain `<text>` — and on a
`<tspan>` run; an `<x:font>` token may carry it (§4.1), so an *eyebrow* style can be one token.
Inside a text element it cascades like the font properties do (box › paragraph › run, list ›
item, `<text>` › `<tspan>`; `none` switches it back off); across elements it does not — like every
font property but the family (§4.1), it is the text element's own, and a `<g text-transform>`
does nothing.

**Baked before layout (normative).** The compiler applies the mapping to each run's characters
*before* it measures them, so wrapping, shrink-to-fit, ellipsis, justification, decorations,
outlines (§6.12, §6.13) and the editor seams (`text_layout`, `caret_stops`, `measure_textbox`)
all see the glyphs that render. The output carries the mapped characters and **no**
`text-transform` attribute — SVG has no such presentation attribute, and a renderer that applied
one after layout would draw text wider than it was measured.

**One character to one character (normative).** Every rendered character is the mapping of
exactly one source character, so a caret offset in the source is the same offset in the output.
A character whose full Unicode case mapping is several characters keeps its own form (`ﬁ`, `ŉ`),
with one exception: `ß` capitalizes to `ẞ` (U+1E9E), where CSS would write `SS`. Mapping uses
Unicode's default casing; language-sensitive rules (Turkish dotted *i*) are not applied.
`capitalize` and the other CSS values are not in the subset: an unknown value is ignored, so the
text keeps the case it inherits.

## 7. Geometry transforms — a generic deformation pipeline [implemented: first slice]

Pillar 2. SVG's `transform` is **affine-only** (`matrix` has an implicit `[0 0 1]` row), so perspective,
warp, and envelope distortions **cannot ride on vector geometry** — xsvg **bakes** them into deformed
paths. The design is deliberately **generic**: one pipeline, a library of pluggable **fields**, and thin
front-ends. Text on a path (§6.13) is *one* front-end; skew / rainbow are *just field functions*.
Grounded in [Research.md §7](Research.md); the capability catalog (Illustrator parity: warp presets,
perspective, envelopes) and build order are in [Transform.md](Transform.md).

### 7.1 The bake (normative) [implemented]

Every geometry transform is the same three steps, parameterized only by a field `D` and a tolerance:

> **flatten → map → refit.** **Flatten** each source path to a polyline within a Hausdorff `tolerance`;
> **map** every vertex through the field `D`; **refit** the mapped polyline to cubic `<path>` segments
> (or emit the polyline directly at low quality).

Bézier curves are affine-invariant, so *affine* `D` may be applied to control points directly — but a
**non-affine `D` must go through flatten→map→refit** (mapping only control points is wrong; error grows
with segment span × field nonlinearity). The **`tolerance` is the graded quality knob**: kurbo's flatten
gives segment count ∝ `tolerance`⁻½, so tightening it trades path size for fidelity. This is the *only*
approximation step; the emitted `<path>` is exact SVG.

**The v1 implementation** (kurbo-backed, in `xsvg-core`, natively tested) runs all three steps.
Chords — including straight source segments and implicit closing edges — are **subdivided
adaptively**: a segment splits while any mapped probe (mid + quarter points) deviates from the
mapped chord *segment* by more than `tolerance` (depth-capped), so long straight edges curve
smoothly under a nonlinear field while line-preserving fields (perspective) emit zero waste. The
**refit** step is implemented at the API level (kurbo's corner-aware simplify, natively tested)
but **disabled in the lowering**: on dense, quantized glyph outlines kurbo 0.13's fitter overshoots
— producing notched edges and hairline slivers — and its optimizing level dominates compile time
(its subdivision level degrades badly on reversed runs). Until a robust fitter lands, **every
profile emits the tolerance-graded polyline** (`M`/`L`/`Z`) — shapes at 1.0 / 0.1 / 0.02 user
units for `fast`/`balanced`/`highest`, glyph runs tighter at 0.1 / 0.025 / 0.005 — which
stays within tolerance of the true mapped geometry by construction. Baked path data serializes
**compactly**: coordinates quantize to a decimal grid (1 decimal at `fast`-shape tolerances, 3 at
the tightest text tolerances, else 2), and everything after each subpath start is emitted as
**relative commands with implicit
repetition** (`M12,80l.6,-.4 .7,-.3…z`); deltas are computed on the grid in integer units, so
rounding never accumulates. This trims dense glyph runs by ~25% at zero geometric risk.

### 7.2 Deformation fields [skew shipped-first]

A **field** is a pure map `D : ℝ² → ℝ²` (a point in source space → output space); a field may precompute
state (e.g. an arc-length table) but exposes only per-point evaluation to the bake. The catalog — all
interchangeable under §7.1:

| Field | `D(x, y)` | Notes |
|---|---|---|
| **displacement** *(skew, §6.13.1)* | `(x, y + f(x))` | 1-D vertical shift by a height profile `f`; the cheapest field — no arc-length, no offset. **First to ship.** |
| **path-follow** *(rainbow, §6.13.2)* | `P(s) + y·N(s)`, `s = arclen⁻¹(x)` | follow + normal offset ⇒ glyphs deform; arc-length frame + normal offset. **Shipped, native** (§6.13.2) |
| **envelope preset** | analytic (arc / arch / flag / wave / fisheye / twist …) | Illustrator Envelope-Distort presets over the source bbox. **All 15 shipped** (§7.3); full catalog in [Transform.md §B](Transform.md) |
| **perspective** | homography `((ax+cy+e)/(gx+hy+1), (bx+dy+f)/(gx+hy+1))` | 8-DOF projective; SVG can't express it on vectors. **Shipped** (§7.3, `corners`-solved), plus **free** (bilinear) and the distortion-slider taper |
| **FFD** | trivariate/bivariate Bézier lattice (Sederberg-Parry) | editable cage/grid |
| **MLS** | weighted handle map (Schaefer et al.), `w_i = 1/\|p_i−v\|^{2α}` | move-a-few-handles warp |

### 7.3 `<x:warp>` — generic front-end [implemented: presets + perspective]

Wrap arbitrary child geometry (shapes, `<path>`, outlined text) and apply a field non-destructively;
the children stay editable in the source, the compiler emits the baked `<path>`s inside a `<g>`
carrying the element's paint and `transform` (affine, so it composes after the bake for free).

```xml
<x:warp field="flag" bend="60">
  <rect x="0" y="0" width="240" height="80" fill="#14532d"/>
  <x:textbox x="0" y="0" width="240" height="80" align="center" valign="middle" outline="true">WAVING</x:textbox>
</x:warp>
```

| Attr | Values | Initial | Effect |
|---|---|---|---|
| `field` | all 15 Make-with-Warp presets — `arc` \| `arc-lower` \| `arc-upper` \| `arch` \| `bulge` \| `shell-lower` \| `shell-upper` \| `flag` \| `wave` \| `fish` \| `rise` \| `fisheye` \| `inflate` \| `squeeze` \| `twist` — plus `perspective` \| `free` \| `bend` \| `roughen` | — | selects the field |
| `bend` | number, −100…100 (%) | `0` | preset strength; clamped; for displacement presets positive bows **up** (`axis="h"`) / **right** (`axis="v"`) |
| `axis` | `h` \| `v` | `h` | the bend axis (Illustrator's Horizontal/Vertical); applies to the displacement family and `squeeze` — the radial/rotational presets are symmetric and ignore it |
| `corners` | 8 numbers `"x0,y0 x1,y1 x2,y2 x3,y3"` | — | the target corners — **TL TR BR BL** — for `perspective` / `free`; required by both |
| `distort-h`, `distort-v` | number, −100…100 (%) | `0` | Illustrator's Distortion sliders: a projective **taper composed after** the field |
| `in` | `#id` | — | the spine path for `bend`; required by it (like `<x:textpath in>`, only its geometry is used; an `x:` target resolves to its compiled output — §4) |
| `align`, `start` | as §6.13 | `start`, `0` | place the `bend` envelope along the spine's arc length |
| `detail` | number > 0 | `10` | `roughen` ridge frequency — ridges per 100 user units |

**Model (normative).** Children first lower to pure `<path>` geometry: basic shapes convert (sharp
`<rect>`, `<circle>`, `<ellipse>`, `<polygon>`, `<polyline>`, and `<path>` as-is); xsvg text elements
participate through their **outlined** form (`outline="true"`, §6.12; `<x:textpath>` output); nested
`<x:warp>`s bake **innermost-first**. The **pre-warp union bbox** of that geometry is the envelope
frame: it normalizes points to `(u, v) ∈ [−1, 1]²` (`u` along the bend axis) and sets the amplitude
**`A = bend · L/4`** (`L` = the frame's bend-axis extent), so a preset scales with the art it warps.
The **displacement** profiles: **arch** `Δ = A(1−u²)` · **flag** `Δ = A·sin(πu)` · **rise** `Δ = A·u`
· **wave** `Δ = A·sin(πu − (π/4)(v+1))`. The **2-D families** evaluate over the whole frame, with
`r̂ = √((nx²+ny²)/2)` the corner-normalized radius (1 at the corners, so **corners stay pinned**):
**fisheye** radial magnify `s = 1 + b(1−r̂²)²` (negative bend = pincushion) · **inflate** per-axis
bulge `sx = 1+(b/2)(1−ny²)`, `sy = 1+(b/2)(1−nx²)` · **squeeze** waist pinch
`u′ = u·(1−(b/2)(1−v²))` (negative = barrel) · **twist** angle-true swirl `θ = b·(π/2)·(1−r̂²)²`.
The fisheye/twist profiles are **eased** (squared, so the gradient also vanishes at the pinned
corners): the fields are fold-free at every bend — outlines never self-cross into corner slivers.
The **scale family** rescales the cross-axis coordinate by a profile of `u` about an anchor:
**bulge** `v′ = v·s`, `s = 1+(b/2)(1−u²)` (midline) · **arc-lower / arc-upper** pin one edge and
apply the same `s` from it (the free edge arcs at its center) · **shell-lower / shell-upper** pin
one edge with the *inverted* profile `s = 1+(b/2)u²` (the free edge's corners flare, its center
stays) · **fish** `v′ = v·s`, `s = 1+(b/2)(1−u²−(1+u)²/4)` (neutral nose, bulged body, tail pinched
to `1−b/2`). **Arc** is the one polar field: the box bends into an annular sector spanning
`Θ = bend·π` (a semicircle at 100%) — the midline becomes an arc of radius `R = L/Θ` (its length is
preserved), perpendicular lines become radii, and the envelope relocates (no pinned corners).
Every path then runs the §7.1 bake at the profile tolerance.

**Spine and noise fields.** `field="bend"` (Inkscape's *LPE Bend*) flows the children along a
referenced spine: the envelope's bend-axis extent maps to arc length (placed by `align`/`start`,
exactly the §6.13 semantics), and its cross axis to a normal offset — the envelope's vertical
midline rides the spine; past either end the spine extends straight. It is the §6.13.2 path-follow
field generalized to arbitrary geometry. `field="roughen"` (Illustrator Effect ▸ Roughen) jitters
every outline point by smooth 2-D value noise: amplitude `|bend| · min(hw, hh)/4` at 100%,
wavelength `100/detail`. The noise lattice is **seeded deterministically** — the same input always
compiles to the same output (§4).

**Corner-driven fields.** `field="perspective"` solves the **8-DOF homography** taking the envelope
frame's corners to the authored `corners` (a Gauss-eliminated DLT over the normalized frame;
precomputed once). Straight lines stay straight — and because the bake's error metric is distance to
the mapped **chord segment**, already-straight output is *not* subdivided. A singular corner
configuration (e.g. collinear targets) degrades like an unknown field. Near the map's horizon line
the denominator is clamped, so extreme quads stay bounded (§4). `field="free"` is the cheaper
4-corner **bilinear blend** (AI Free Distort): edges shear rather than converge, no straightness
promise. **`distort-h` / `distort-v`** compose a center-anchored projective taper *after* any field:
offsets from the frame center divide by `w = 1 − (dh/2)·nx − (dv/2)·ny` (clamped away from zero) —
positive `distort-h` grows the right side, positive `distort-v` the bottom.

**Degradation (normative).** A child that cannot become path geometry (live `<text>`, `<line>`,
`<image>`, `<use>`) is **skipped with a marker comment** — a warp MUST NOT
silently emit unwarped content. Basic shapes convert directly, including a **rounded `<rect>`**
(its `rx`/`ry` corners lower to an arc path). An unknown or absent `field`, or no usable geometry, emits the
children **unwarped behind a marker**. A path that fails to bake keeps its original geometry, and
non-finite coordinates never reach the output (§4).

**v1 limits.** A `<g>` child whose subtree still contains non-path geometry is skipped whole; text
must be outlined to participate.

### 7.4 `<x:boolean>` — live path algebra [implemented: v1]

Pathfinder-style boolean operations over filled regions ([Plan.md §2.5](Plan.md): a *cross-cutting*
capability). The children stay editable in the source; the compiler emits the combined region as
one plain `<path>`.

```xml
<x:boolean op="subtract" fill="#1d4ed8">
  <rect x="40" y="40" width="280" height="90"/>
  <x:textbox x="40" y="40" width="280" height="90" align="center" valign="middle"
             outline="true">PUNCH</x:textbox>
</x:boolean>
```

| Attr | Values | Initial | Effect |
|---|---|---|---|
| `op` | `union` \| `intersect` \| `subtract` \| `exclude` | `union` | the operation; `exclude` = XOR |
| paint attrs | `fill`, `stroke*`, `opacity`, `transform`, … | — | the **result's** paint — per-child paint is ignored (a boolean yields one region) |

**Model (normative).** Each element child is one **operand**, lowered to path geometry exactly like
`<x:warp>` children (§7.3): basic shapes convert, text participates through its outlined form,
nested `x:` elements compose (a boolean can wrap a warp and vice versa). Each operand is resolved
as a region under **its own `fill-rule`** (default `nonzero`) — this also resolves
self-intersections — then the op folds over the operands: `union` / `intersect` / `exclude` are
symmetric; **`subtract` removes every later operand from the first** (document order is
back-to-front, so this is Illustrator's *Minus Front*). Operands **flatten at the profile
tolerance** (the §7.1 graded-approximation contract); the ops themselves are **integer-exact and
deterministic**. The result's contours carry deterministic opposite windings for holes, so it
renders identically under either fill rule.

**Operands by reference (normative).** A `<use href="#id">` child is an operand that **borrows**
the target's geometry per §4 *Reference resolution* (a plain shape's source geometry; a group's
descendants; an `x:` element's compiled output) **without consuming it** — the target keeps
rendering wherever it is. This is the derived-shape form: a venn lens over circles that still draw
themselves, a plate punched by a union that is also its own artwork. The `<use>` element's own
`transform` and its `x`/`y` offset both apply (composed in SVG's order), so one motif can be
stamped at several placements and fused. The operand's `fill-rule` is read from the `<use>`
element itself; legacy `xlink:href` is accepted. A `<use>` that cannot resolve is skipped with a
marker naming the reason (§4). (Everywhere outside `<x:boolean>`, `<use>` remains an untouched
live SVG reference — §5.)

> **Binding time (normative).** This `<use>` is resolved **at compile time** — it borrows a
> snapshot of the target's geometry, unlike SVG's own `<use>`, which is a *live* clone the browser
> keeps in sync. CSS/SMIL animation, script mutation, or any later change to the target does **not**
> update geometry derived from it; re-compile to re-derive. The same holds for every `in="#id"`
> reference (§4).

**Degradation (normative).** A child that cannot become path geometry is skipped with a marker —
never silently dropped from the algebra. An unknown `op` emits the children **un-combined behind a
marker**. A legitimately **empty result** (e.g. a disjoint `intersect`) emits an empty `<g>`; an
element with no usable geometry at all emits only a marker. Plain viewers skip the subtree (§3).

**Stroke expansion.** A plain-shape operand's **stroke ink joins its region** (Illustrator
expands strokes before Pathfinder): the stroke is converted to fill geometry via kurbo's
stroke-to-fill, honoring `stroke-width`, `stroke-linecap`, `stroke-linejoin`, and
**`stroke-dasharray`/`stroke-dashoffset`**. An **evenodd** operand pre-resolves its fill
(evenodd) ∪ stroke (nonzero) through a nested union so the mixed fill rules never meet. Limit:
`<use>`/nested-`x:` operands stay geometry-only.

**v1 limits.** No multi-output Pathfinder modes (Divide/Trim/Merge).
Backend: [`i_overlay`](https://crates.io/crates/i_overlay) behind a swappable seam. The seam's
other side is the `xsvg-path-ops` crate: an editor's convert-to-path of an `<x:boolean>` hands the
same operands (`boolean_operands`, [Incremental.md](Incremental.md) §11) to it, and it combines
them on their curves with [`linesweeper`](https://crates.io/crates/linesweeper), so the written path
keeps every Bézier the operation did not cut; the compiled render stays on the flattened,
integer-exact algebra, and the core never links the curve engine.

### 7.5 Remaining pillars & deferred

- **Pillar 3 — paint & pixels** [implemented]. Pixel adjustments (§8) and `<x:mesh>` mesh
  gradients with cracks, feathering and smooth-interior T-junctions (§8.2), plus SVG 2
  `<meshgradient>` fills ([Paint.md](Paint.md) has the account). Deferred: `.qmesh` import,
  which belongs to vtracer's exporter.
- **Variable-width strokes** [implemented] are §7.10: an attribute on a path, `x:w`, in place of
  the `<x:vstroke>` element once planned (research retained in [Research.md §1](Research.md)).

### 7.6 Connectors — routed lines between elements [implemented]

A `<x:connector from="#a" to="#b">` is a line bound to two elements — the diagramming primitive
Google Draw has and SVG lacks. It resolves each endpoint to a **bounding box** (any referenceable
element per §4 — a shape, a group, or an `x:` element's compiled output), computes a route, and
lowers to a plain `<path>` carrying the connector's own stroke.

```xml
<rect id="a" .../> <rect id="b" .../>
<x:connector from="#a" to="#b" route="x-major" arrow="end" stroke="#475569" stroke-width="2"/>
```

**Endpoints (normative).** `from` and `to` each take one of:

- **`#id`** — reference an element; the connector attaches where the route meets that element's
  bounding box (the center-to-center ray for `straight`, the route's axis edge otherwise).
- **`#id:anchor`** — the same reference, but force which of the box's 9 connection points to
  attach to: an **edge midpoint** (`left` | `right` | `top` | `bottom`), a **corner**
  (`left-top`, `right-bottom`, … — one horizontal + one vertical token, either order), or
  `center`. For `curve`, the tangent leaves the anchor tilted toward the other end (so a
  same-side pair reads as a leaf, not a half-circle). (A trailing `:<anchor>` keyword is
  reserved for this; any other `:` is part of the id.) An anchor on a **plain shape** is
  placed on the shape in its own frame and mapped through its `transform`: on a rotated
  or skewed shape the edge midpoint or corner turns with it (no edge of the shape lies on
  its axis-aligned bounds), and on an `ellipse` / `circle` the anchors lie on the
  **circumference** — the four axis points and the four diagonals at 45°, where a box's
  corners would float off the curve (Slides' eight). An unanchored end keeps the bounds
  (the centre ray clipped at them), as do groups and `x:` elements, which harvest as
  document-space geometry.

A raw coordinate is given instead via **`from-point="x,y"` / `to-point="x,y"`** — the endpoint is
an exact point (a zero-size box), needing no target element. If both a reference (`from`/`to`) and
a point are supplied for the same end, the **reference wins**.

| Attribute | Values | Route |
|---|---|---|
| `route` | `straight` *(default)* | direct line, endpoints clipped to each box's edge along the center-to-center ray |
| | `x-major` | orthogonal rail, **horizontal-first** — exits the facing side, elbows at the horizontal midpoint (H–V–H). Flips to a 4-turn detour when the exits don't face each other with room (see below) |
| | `y-major` | orthogonal rail, **vertical-first** — exits top/bottom, elbows at the vertical midpoint (V–H–V); same flip |
| | `curve` | a cubic bowing out by `bulge`, each end leaving its anchor tilted toward the other (a same-side pair reads as a leaf, not a half-circle). When the far endpoint sits *behind* the exit (the same flip the rails make), it instead becomes a **rounded elbow** — the rail path with filleted corners — so it routes around and still meets each edge along its normal, rather than a single cubic cutting across the boxes |
| `arrow` | `end` *(default)* / `start` / `both` / `none` | a filled triangle (tinted to the stroke) at the chosen ends |
| `arrow-size` | length (default `max(3.5·stroke-width, 7)`) | the arrowhead height |
| `bulge` | length (default `44`) | how far a `curve` bows out — a **fixed** amount, not scaled by the endpoint distance (clamped down only for links shorter than the bulge) |

**Rail flip (normative).** An orthogonal rail's 2-turn Z only works when the two exits face each
other with room to cross between them — e.g. `a:right → b:left` with `b`'s left edge to the right of
`a`'s right edge. When they don't (the edges coincide, `b` sits back past `a`'s exit, or two same-side
anchors face the same way), a mid-split would double the line back through its own box. The rail then
**flips to a 4-turn detour**: it stubs straight out of each box, then crosses over on a line that
clears both boxes — midway between them when they don't overlap on the minor axis, otherwise around
the nearer far side. (This mirrors how Google Docs/Slides route elbow connectors.) The `curve` route
follows the same decision: facing-with-room draws one smooth cubic, and the flipped case draws that
detour as a **rounded elbow** (filleted corners).

**Baked reference (normative).** The route is recomputed from the endpoints' boxes, so a connector
is a compile-time reference like `in="#id"`: moving or resizing an endpoint re-emits the connector
(the incremental `dependents` scan covers both `from` and `to` — [Incremental.md](Incremental.md)).
A missing or non-geometry endpoint degrades with a marker (§3).

The arrowhead is a **computed triangle**, not an SVG `<marker>`: its tip sits exactly on the
endpoint (no overshoot into the box) and its size is a plain attribute (`arrow-size`). The base
midpoint is found by walking **the actual route back from the tip until the straight-line (chord)
distance equals `arrow-size`** — for a curve that point lies *on the curve*, so the triangle's base
sits on the stroke and its axis matches the visible exit angle (not the control-handle tangent).
The drawn line is then **trimmed to that base** (the cubic is split with de Casteljau; straight and
orthogonal segments are shortened by `arrow-size`), so the stroke never protrudes past the sharp
tip regardless of its width.

### 7.7 Inset / outset — `<x:offset>` [implemented]

`<x:offset in="#id" distance="d">` grows (positive `distance`) or shrinks (negative) a referenced
region by a **Minkowski offset** — the "Offset Path" (Illustrator) / "Inset & Outset" (Inkscape)
operation SVG never got. Like `<x:boolean>` / `<x:connector>` it is a **baked reference**: `in`
resolves to the target's compiled geometry (a shape, a group, or an `x:` element's output —
referenced text auto-outlines, §4), so editing the target re-emits the offset. It lowers to one
plain `<path>`.

```xml
<x:offset in="#logo" distance="6" join="round"/>    <!-- outset 6 -->
<x:offset in="#logo" distance="-4" join="miter"/>   <!-- inset 4 -->
```

| Attribute | Values | Meaning |
|---|---|---|
| `in` | `#id` | the region to offset (baked reference, §4) |
| `distance` | length | **+** outsets (grows), **−** insets (shrinks) |
| `join` | `round` *(default)* / `miter` / `bevel` | corner style — `round` is the true disc offset, `miter` keeps corners sharp (to the limit), `bevel` cuts them flat |
| `miter-limit` | number (default `4`) | miter → bevel fallback threshold |
| `fill-rule` | `nonzero` *(default)* / `evenodd` | how the region's contours combine before offsetting |

**How (normative).** No new dependency — it composes the two robust primitives already here. The
region's boundary is **stroked** by `2·|distance|` (kurbo, at the §7.1 tolerance) into a band that
reaches `distance` to each side; a **union** (outset) or **difference** (inset) of that band with the
region (the §7.4 i_overlay engine) yields the result, and the boolean pass also cleans up the
offset's self-overlaps at concave corners. Curves flatten at the profile tolerance, exactly as
`<x:boolean>`. An inset larger than the region's half-thickness legitimately empties (an empty
`<g>`); a missing or non-geometry reference degrades with a marker (§3). Stacking several
`<x:offset>` at increasing distances builds concentric rings and sticker halos.

### 7.8 Pie / donut charts — `<x:pie>` [implemented]

`<x:pie>` is a **chart coordinate primitive**, not a charting library: it maps values to sectors so
you draw the marks, and it bakes to plain `<path>`s. A pie is a ring of `<x:slice>` children, each
with **three independent channels** — angle, radius, and radial offset — which is what lets one
primitive express a pie, a donut, an emphasized slice, and a polar-area (Nightingale rose) chart.

```xml
<x:pie cx="140" cy="140" r="90" start="-90" gap="1.5" inner-radius="0">
  <x:slice value="40" grow="1.12" explode="16"/>   <!-- fatter AND popped out -->
  <x:slice value="25"/>
  <x:slice value="35"/>
</x:pie>
```

| Attribute | On | Meaning |
|---|---|---|
| `cx` `cy` `r` | `<x:pie>` | center and base radius |
| `start` | `<x:pie>` | first slice's start angle in degrees (default `-90` = top; clockwise) |
| `gap` | `<x:pie>` | degrees of padding inset between slices (proportions unchanged) |
| `inner-radius` | `<x:pie>` | hole radius → donut (annular sectors) |
| `stroke` / `stroke-width` | either | slice border (per-slice overrides the pie) |
| `value` | `<x:slice>` | **angle** = this slice's share of the total (default `1` → equal angles) |
| `r` / `grow` | `<x:slice>` | **radius** — an absolute outer radius, or a factor on the pie `r` |
| `explode` | `<x:slice>` | **offset** — push the slice out along its bisector by this distance |
| `fill` | `<x:slice>` | color; a categorical palette cycles when omitted |

An exploded slice is the same sector drawn about a translated apex (`center + explode·(cos, sin)` of
the bisector), so explode and radius compose freely. A slice thinner than `gap` is dropped; a slice
spanning the full circle emits a circle/ring (avoiding SVG's degenerate 360° arc). Each `<x:slice>`
compiles to its own `<g>` carrying its source range. **Polar-area / rose** falls out with no extra
feature: omit `value` (equal angles) and drive each slice's `r` from the datum. **v0 limits:** linear
value→angle only, no labels/legends (draw those yourself), and radius maps to length not area — for
perceptually honest area encoding scale `r` by `√value` yourself.

### 7.9 Plots — `<x:plot>` (bars & lines) [implemented]

`<x:plot>` is a **linear data coordinate frame** — the cartesian counterpart to `<x:pie>`. It maps a
data domain onto a pixel box (y inverted, so larger is up) and **keeps stroke/marker sizes in
pixels** — unlike a `<g transform>`, which would stretch a 2px line into a slab. You express marks in
*data* units; the compiler bakes them to plain shapes.

```xml
<x:plot x="90" y="92" width="270" height="220" y-domain="0 100" y-ticks="5">
  <x:bars fill="#6366f1" gap="0.35" radius="3">
    <x:bar value="45" label="Q1"/>
    <x:bar value="90" label="Q4" fill="#0ea5e9"/>
  </x:bars>
</x:plot>

<x:plot x="450" y="92" width="240" height="220" x-domain="0 6" y-domain="20 25" y-ticks="5">
  <x:line points="0,21.2 1,22 2,23.4 3,22.6" stroke="#0ea5e9" marker="dot" area="#0ea5e9"/>
</x:plot>
```

| Attribute | On | Meaning |
|---|---|---|
| `x` `y` `width` `height` | `<x:plot>` | the pixel box (or take it from `in="#rect"`) |
| `x-domain` / `y-domain` | `<x:plot>` | `"lo hi"` data range, or `auto`/absent → the marks' extent (bars include a 0 baseline) |
| `y-ticks` | `<x:plot>` | draw N+1 horizontal gridlines with value labels |
| `grid-color` / `grid-width` | `<x:plot>` | gridline color and stroke width |
| `label-fill` / `label-size` | `<x:plot>` | axis-label color and size |
| `fill` `gap` `radius` | `<x:bars>` | bar color, inter-bar gap (fraction of the band), corner radius |
| `value` `label` `fill` | `<x:bar>` | height (mapped, bottom-aligned), an x-axis label, per-bar color |
| `points` | `<x:line>` | `"x,y …"` data points → mapped polyline |
| `stroke` / `stroke-width` | `<x:line>` | line color and width |
| `marker` / `marker-size` / `marker-fill` | `<x:line>` | `marker` (any value) drops dots at each point; size and color (default = `stroke`) |
| `area` | `<x:line>` | `"#color"` fills under the line to the baseline |

Bars spread evenly across the width and are always bottom-aligned (base at the domain floor). Lines
map each point through both scales. Each `<x:bar>` / `<x:line>` maps to its own source range. **v0
limits:** linear scales only (no log/time/ordinal), a single y-axis, and axis rendering is minimal
(y-gridlines + labels, bar labels) — richer axes/legends you compose yourself. It's a *coordinate
system*, not a charting library.

### 7.10 Variable-width strokes — `x:w` [implemented]

`x:w` on a `<path>`, `<line>`, `<polyline>` or `<polygon>` gives its stroke a width that varies
along it. The compiler lowers the stroke to one plain `<path>`, the outline of the region the
stroke covers, filled with the stroke's paint. A plain SVG viewer ignores the attribute and draws
the ordinary constant `stroke-width`, so the source degrades to a visible stroke.

```xml
<path d="M20 40 C120 -10 180 110 300 40" x:w="2 30"
      fill="none" stroke="#1657b5" stroke-linecap="round" stroke-linejoin="round"/>
```

| Attribute | Values | Meaning |
|---|---|---|
| `x:w` | numbers, separated by spaces or commas | full stroke widths in user units, one per anchor; a design token (§4.1) resolves first |
| `stroke-linejoin` | `round` / `bevel` / `miter` *(initial)* | the footprint and the corners, below |
| `stroke-linecap` | `butt` *(initial)* / `round` / `square` | the two ends of an open subpath |
| `stroke-miterlimit` | number *(initial `4`)* | how far a miter may reach before it becomes a bevel |

The three stroke properties are read as SVG reads them: from the element's `style`, its
attributes, or an ancestor. `stroke-width` plays no part once `x:w` is read.

#### Widths and anchors (normative)

An **anchor** is a point the path is drawn through: the point each subpath starts at, then the
end point of every segment, in document order. Widths pair with anchors one to one.

- One command segment is one segment, whatever its shape: a line, `H` or `V`, a curve, or an arc
  each end at one anchor. For a `<line>`, `<polyline>` or `<polygon>` the anchors are its points.
- A closing segment (`Z`, or the last side of a `<polygon>`) returns to the subpath's first
  anchor and adds none. It runs from the last anchor's width to the first anchor's width.
- A subpath that ends within the flattening tolerance of its start and then closes has no
  closing segment: the two ends share one anchor, half way between them, with the wider of their
  two widths.
- Drawing on after a `Z` without an `M` starts a new subpath at that same first anchor, with its
  width, and adds none.
- Between two anchors the width changes **linearly in arc length** along the segment.
- A list shorter than the anchors repeats its last value, so a single value is a constant width.
  Extra values are ignored. A negative width is zero.
- A list holding anything that is not a number is not read: the element is emitted with its
  authored stroke and a marker comment (§3).

#### The stroke's region (normative)

Half the width is the **radius** at each point of the path. The stroke is the union of a
**footprint** placed at every point of the path and sized by the radius there. Because it is a
union, the stroke can only add area: a bend tighter than the stroke is wide fills its own inside,
and a path that crosses itself simply overlaps.

`stroke-linejoin` chooses the footprint:

| `stroke-linejoin` | Footprint | The region |
|---|---|---|
| `round` | a disc | Every point within the local radius of the path, up to the caps. Along a straight taper the sides are the two end discs' common tangents. Where the width grows by more than the distance travelled, the larger disc covers the smaller one and the region there is just the larger disc. Corners are round. |
| `bevel`, `miter` | a line across the path, perpendicular to it | For each straight piece, the trapezoid between its two end cross-sections. On the outside of each corner, SVG's join: the bevel triangle, or for `miter` the two sides carried on until they meet. A miter whose tip is further from the corner than `stroke-miterlimit` times the radius is drawn as a bevel. |

`stroke-linecap` finishes each end of an open subpath, under either footprint: `butt` cuts the
stroke straight across at the end point, `round` adds a half disc and `square` extends the stroke
by the radius. A subpath with no length is a dot (a disc for `round`, a square for `square`) and
nothing for `butt`.

#### Lowering

Curves are flattened at the quality profile's tolerance, or at about a millionth of the drawing's
extent if that is coarser. Each subpath then becomes **one closed contour** (`M … Z`) of lines
and circular arcs, to be filled **nonzero**.

The contour runs along one side of the path and back along the other, and it crosses itself
wherever the stroke overlaps itself. Every loop of the contour winds the same way, so the nonzero
fill of the contour is exactly the union of its loops. No boolean operation runs, the cost is
linear in the path, and the result is exact for the flattened path.

What is emitted depends on the element's fill:

- **`fill="none"`**: one `<path>` carrying the element's identity (`id`, `class`, `transform`,
  `opacity`, …), with `fill` set to the stroke's paint, `fill-opacity` to its `stroke-opacity`,
  `fill-rule="nonzero"` and `stroke="none"`.
- **Any other fill**, including none stated (SVG's black): a `<g>` carrying the identity, holding
  the element's own path with its fill and `stroke="none"`, then the stroke's outline as above.
  The stroke is always on top; `paint-order` is not consulted.

Because the stroke is one fill, a translucent stroke has even opacity where it overlaps itself,
as a real SVG stroke does.

Other cases:

- An element with no stroke, or `stroke="none"`, is emitted as authored.
- A stroke painted with a mesh (§8.2) takes this contour as its region.
- A clip, and a reference from `<x:boolean>` or `<x:offset>`, take the path's own geometry, as
  they do for any stroked path.

#### Convert to path

The render's contour is made for filling, not for editing. *Convert to path*
(docs/Incremental.md §11) writes the same markup as source, with the stroke as a **clean
outline**:

- the contour's overlaps are resolved into simple loops, and a hole is a loop of its own;
- smooth runs are refit to cubic Béziers, and straight sides and corners are kept.

The conversion removes `x:w` and the stroke properties, keeps the tokens in paints and keeps the
editor's own `x:` attributes. It is one-way: the widths are gone, as glyphs are from outlined
text. The outline is within the quality tolerance of the stroke, not exact.

Two limits keep the conversion bounded:

- Precision is relative for a very large drawing: never finer than about a hundred-thousandth of
  the stroke's extent.
- A stroke whose pieces overlap heavily (a width many times the path's length, on a finely curved
  path) is outlined at a coarser tolerance.

A stroke too thin to survive the output's three decimals converts to an empty outline. An element
with `x:w` but no stroke converts as the plain shape it is and keeps its widths.

#### Not yet

- `stroke-dasharray`, markers, `vector-effect` and `paint-order` are ignored on a variable-width
  stroke.
- A gradient stroke with `objectBoundingBox` units spans the outline's box, not the path's.
- A plain stroke on an element whose *fill* is a mesh keeps its constant width.

## 8. Pixel adjustments — CSS filter functions [implemented]

The first slice of Pillar 3 (*paint & pixels* — capability catalog: [Paint.md](Paint.md)). The
author writes the **standard `filter` attribute with CSS function syntax** — the form browsers
already render live, so an uncompiled document degrades perfectly (§3) — and the compiler lowers
it to an equivalent **`<filter>` element graph** so the static subset (§9) gets the same pixels.

```xml
<use href="#photo" filter="brightness(1.1) contrast(1.2) -x-curve(0 0, .3 .15, .7 .9, 1 1)"/>
```

**Vocabulary.** `brightness()`, `contrast()`, `saturate()`, `grayscale()`, `sepia()`,
`invert()`, `opacity()` (number or percentage; the 0–1 family clamps like CSS), `hue-rotate()`
(degrees), **`blur(r)`** and **`drop-shadow(dx dy [r] [#color])`** (user units; these two *bleed* — on a
plain shape the `<filter>` region is computed **exactly** as a `userSpaceOnUse` box grown by 3σ
per blur, the shadow offset, and half the stroke width; on unmeasurable content such as groups it
falls back to ±50% of the bbox), the xsvg extension
**`-x-levels(black white [gamma])`** (Photoshop *Levels*: remap the input range, then gamma),
plus **`-x-curve(x0 y0, x1 y1, …)`** — a Photoshop-style tone curve
through control points in [0, 1]² (≥ 2 points, x strictly increasing), interpolated
**monotone-cubically** (no overshoot) and sampled into a `feComponentTransfer` lookup table.
`-x-curve-r/-g/-b/-a` target a single channel. Like other `-x-` vocabulary (§6's
`-x-google-…` fonts), an unsupporting browser ignores the whole declaration and renders the
element unfiltered — degradation, not breakage.

**Lowering (normative).** Each filtered element gets its own `<filter>` definition emitted
immediately before it (self-contained per fragment — [Incremental.md](Incremental.md)), with:
`color-interpolation-filters="sRGB"` (the CSS shorthands are specified in sRGB; SVG's linearRGB
default is the classic mismatch bug), a region of −10 % / 120 % (so strokes outside the fill bbox
survive; the v1 vocabulary is pointwise, so nothing bleeds further), one primitive per function
**in authored order**, and the numeric mappings the Filter Effects spec defines for each shorthand
— lowered output matches live browser rendering. The element's `filter` attribute is rewritten to
`url(#…)`.

**On text.** The same lowering applies to every text element the compiler emits — `<text>`,
`<text inline-size>`, `<textArea>`, `<x:textbox>` (single flow, paragraphs, `in=` regions,
outlined) and `<x:textpath>` (every effect). The filter feeds the glyph alpha, so each glyph
casts its own shadow — the slide-tool look — with no per-glyph markup. An element that compiles
to one `<text>` carries `filter="url(#…)"` itself; one that compiles to several (a textbox's
paragraphs, list markers, baked decorations, outline paths) gets one `<g filter="url(#…)">`
around everything glyph-like — one filter surface, not one per element. **Highlights
(`x:highlight`) stay outside the group**, drawn before it: a highlight is a background, and a
background that casts a shadow reads as a sticker, not as text. The region is `userSpaceOnUse`
from where the glyphs land — the laid-out lines' extents and em boxes for flowed text, an
estimate from pen positions and measured advances for a live `<text>` (`x`/`y` reset the pen,
`dx`/`dy` nudge it, the text-anchor shifts the chunk), the path's bbox grown by two ems for live
text on a path, the baked path for outlined text — padded by an em all round because the
renderer's font need not be the measurer's, then grown by the spill exactly as a shape's is.
Text without a `filter` compiles byte-for-byte as before.

**What passes through untouched:** `filter="url(#…)"` references, `none`, and any list the parser
declines — an unknown function or an invalid argument — mirroring CSS's
whole-declaration-invalid rule; browsers still honor those live.

### 8.2 Mesh gradients — `<x:mesh>` [implemented: v1]

The Pillar 3 headline: **corner colors on a quad-dominant mesh**, the representation SVG never got
(SVG 2's `<meshgradient>` was dropped by every browser). Engine: the workspace `gradient` crate
(extracted from vtracer's quadmesh/gradient work).

```xml
<x:mesh points="0,0 120,0 240,10  0,90 120,80 240,100">
  <x:face v="0 1 4 3" fill="#e11 #fa0 #3b7 #06c"/>
  <x:face v="1 2 5 4" fill="#fa0 #ff5 #09f #3b7"/>
  <x:face v="3 4 5"   fill="#06c #3b7 #09f"/>
</x:mesh>
```

**Model (normative).** The `points` attribute holds the shared vertices in SVG's own
`<polygon points>` syntax (`x,y` pairs, comma or whitespace separated); each `<x:face v="…">` names 3 or 4 CCW vertex indices and the same number
of corner colors in `fill` (`#rgb`/`#rrggbb`, or with **alpha** as `#rgba`/`#rrggbbaa` — per-corner
transparency is **feathering**; one color replicates to all corners). Quad corners
map to local `(u,v)` as `0→(0,0) 1→(1,0) 2→(1,1) 3→(0,1)`; color interpolates bilinearly
(inverse-bilinear for non-rectangular quads), barycentrically for triangles, in the space SVG's
**`color-interpolation`** names: **sRGB** by default (and for `auto`) — the encoded values blend,
as SVG gradients, PDF shadings and design tools blend — or **linear light** for `linearRGB`. It is
inherited, read as an attribute or a `style` declaration, and applies to `<meshgradient>` alike,
there at tessellation too. An edge shared by two faces is **smooth** iff both agree on the color *and alpha* at each shared
endpoint — a mismatch is a **crack**, a hard discontinuity; a *region* is a maximal set of faces
connected through smooth edges. Cracks need no extra markup: they fall out of the colors.

**Grid sugar.** The smooth common case needs no indices: `<x:mesh x y width height cols rows
fill="…"/>` lays a `cols×rows`-cell grid over the box, with `fill` holding the
`(cols+1)·(rows+1)` **vertex** colors row-major — per-vertex colors are smooth by construction
(one region), and the form desugars to exactly the indexed mesh (pinned by test). Cracks and
irregular geometry use the indexed form. A malformed grid (wrong color count, `cols`/`rows`
outside 1..64, non-positive extent) degrades with a marker.

**Lowering (normative): render → refit.** (1) The mesh is rasterized in memory at a
profile-graded resolution (fast/balanced/highest → 64/128/384 px across the long axis, and at
least 24/32/48 px across the short one), in the mesh's blend space, with per-pixel region labels. (2) Each region is refit with a **seam-free
shared-vertex grid field** — one global least squares per region, grown (up to 10/24/48 per axis
by profile) until the sRGB residual passes the profile tolerance (4/1.5/0.5 RMSE), with the
grid's aspect set by the **field's measured directional variation** (Σ|∂/∂x| vs Σ|∂/∂y|), so a
wide region with vertical structure spends its texels on rows instead of stretching a coarse
column grid — and serialized as a **tiny PNG** (`(gx+1)×(gy+1)` texels, often 2×2, ~40 bytes base64)
placed so its **texel centers land exactly on the grid vertices**: the image spans `n·s/(n−1)` of
the region's bbox span `s`, offset by half a texel-interval — the renderer's own smooth bilinear
image filter then interpolates the exact tensor-product basis of the fitted field. Fitting happens
in the encoded (sRGB) domain because that is the space image samplers interpolate in. A texel the
region does not reach — a corner of the bounding box of a region that is not a rectangle — **continues
the colour of the region's nearest edge**, so nothing foreign is blended in at the rim of the clip. Each region
is clipped by the **exact union of its face polygons** (nonzero), written as that union's outline —
the edges two faces of a region share cancel, so a finely tessellated mesh costs its rim, not its
area — so cracks stay geometry-sharp at
any zoom; a region whose fit collapses to a constant emits a plain `<path fill>` (with `fill-opacity` when
translucent). **Feathering**: alpha is a fourth fitted channel — a region carrying any
transparency serializes an **RGBA** PNG (fully opaque regions stay RGB), so soft fades ride the
same texel-aligned reconstruction. Degradations (bad indices, color-count mismatch, degenerate
extent) skip with markers (§3).

**T-junctions** are supported on cracks (each side clips independently) **and inside smooth
regions**: a hanging node whose color+alpha matches the coarse edge's interpolation at that point
joins the faces into one region (a mismatch is a crack, as always).

**v1 limits.** `image-rendering` must remain default (smooth) for the reconstruction to hold;
alpha interpolates in straight (unpremultiplied) form — a steep alpha cliff against a strongly
different color can fringe slightly at extreme zoom (measured to be the *better* side of the
trade: fitting premultiplied loses at every grid size — [Bench.md](Bench.md) §2).

#### A mesh as a paint — `fill="url(#mesh)"`, `stroke="url(#mesh)"` [implemented]

An `<x:mesh>` is also a **paint**: an element may name it as its fill, its stroke, or both,
exactly as it would name a gradient.

```xml
<defs>
  <x:mesh id="glow" points="0,0 200,0 200,120 0,120">
    <x:face v="0 1 2 3" fill="#e11 #fa0 #3b7 #06c"/>
  </x:mesh>
  <x:mesh id="rim" units="objectBoundingBox" points="0,0 1,0 1,1 0,1">
    <x:face v="0 1 2 3" fill="#fff #222 #fff #222"/>
  </x:mesh>
</defs>
<path d="M20,10 C80,-20 160,40 180,100 L30,110 Z" fill="url(#glow)" stroke="url(#rim)" stroke-width="6"/>
```

**What takes it (normative).** Every element with geometry of its own whose `fill` and `stroke`
are ordinary paints:

| element | the geometry a mesh paints |
|---|---|
| `<path>`, `<rect>`, `<circle>`, `<ellipse>`, `<polygon>`, `<polyline>`, `<line>` | the shape (with its `x:corners`, §5.4) |
| `<x:boolean>`, `<x:offset>` | the result — one outline, as `in="#id"` reads it |
| `<text>`, `<x:textbox>`, `<x:textpath>` | the glyph outlines (§6.12) — the text is outlined, not live |

`<x:connector>` (whose stroke is a parameter and whose arrowheads are filled with it), the chart
and table elements (whose `fill` is not one paint), an `<x:warp>`'s children (which lower to
warped paths, and a texture cannot be warped), `<image>` and `<use>` are not painted by a mesh;
a reference there is left as written.

**Lowering (normative).** The element becomes a `<g>` that carries its identity and everything
that is not paint — `id`, `class`, `transform`, `opacity`, `clip-path`, `mask`, `filter`,
`mix-blend-mode`, `isolation`, `display`, `visibility` (and, for a basic shape, any attribute that
is not its geometry). A `style` attribute is split the same way: its paint declarations stay with
the paint, the rest go on the `<g>`. Inside, in paint order:

- a **fill** that is a mesh → the mesh's own paint (the regions, textures and clips it emits
  where it is drawn) inside a `<clipPath>` of the element's geometry, with `clip-rule` from the
  shape's `fill-rule`;
- a **stroke** that is a mesh → the mesh's paint inside a `<clipPath>` of the **stroke
  outline**: the geometry stroked to fill geometry under `stroke-width`, `stroke-linecap`,
  `stroke-linejoin`, `stroke-miterlimit`, `stroke-dasharray` and `stroke-dashoffset`, at the
  profile's shape tolerance (§7);
- whatever paint is **left** — a plain fill or stroke, markers — on one `<path>` of the
  geometry, the lowered paint written `none`. With nothing left there is no path.

`paint-order` decides which goes under (the stroke, when it is named before the fill).
`fill-opacity` and `stroke-opacity` become the `opacity` of their piece. `fill`, `stroke` and the
`stroke-*` properties are read as **presentation attributes, inherited** from ancestors as SVG
inherits them — so `<g fill="url(#mesh)">` paints every shape below it that does not set its
own — except that an `x:` text element's `fill` is its own (unset is black, §6). They are not
read from `style`. A paint value may be quoted and may carry a fallback (`url("#m") #888`); the
fallback is unused once the mesh is lowered.

- **Coordinates.** By default (`units="userSpaceOnUse"`) the mesh's `points` (or
  `x`/`y`/`width`/`height`) are read in the **user space of the element it paints**. With
  **`units="objectBoundingBox"`** they are fractions of that element's **fill bounding box**
  (`0,0` its top-left, `1,1` its bottom-right) — for a stroke too, as in SVG — so one mesh fits
  every shape it paints. Either way the mesh's own `transform` applies first, which is the part
  `gradientTransform` plays for a gradient; nothing above the mesh applies, since like every
  paint server where it sits in the tree places nothing. `units` says nothing where the mesh
  is drawn in place.
- **Where the mesh stands.** In `<defs>` it is a definition and paints only through its
  references; anywhere else it is also drawn in place. One mesh may paint any number of elements.
- **Baked.** The reference is resolved at compile time, so the `dependents` scan reports every
  element a mesh paints — through its own attribute or an inherited one — when the mesh is
  edited, as for `in=`. Forward references work.
- **Geometry, not paint.** Where an element is read for its geometry — a boolean operand, a
  reference target, a `<clipPath>` child, convert-to-path — a mesh paint is not lowered; the
  reference stays as written.
- **Degradation.** Each paint degrades on its own, with a marker, and leaves the other lowered;
  a paint left as written names an element that is not a paint server and paints nothing:
  a mesh with nothing usable (no valid face, a malformed grid); bounding-box units on an element
  whose box has no width or no height (SVG's rule: such a paint is no paint); text with no
  outliner, or with a run that sets a `fill`/`stroke` of its own (one mesh over every glyph
  would repaint it); a stroke with `vector-effect="non-scaling-stroke"` (its width is not in
  user space); a dash pattern that would outline into more than 20 000 dashes. A stroke of no
  width paints nothing and leaves no reference.

**A mesh on its own — swatches.** `CompileSession::mesh_swatch(offset)` compiles one mesh
definition (`<x:mesh>` or `<meshgradient>`) into a standalone SVG of its paint: `viewBox` the
mesh's bounds, under the mesh's own `transform` / `gradientTransform` and nothing else
(bounding-box units stay the unit square they are written in). A swatch is the mesh **as a fill
of that box**, not as the shape it is: the whole box is painted, the mesh's colours continuing
past its outline, so a mesh without a crack is one unclipped image. Only the far side of a crack
keeps a clip, its id derived from the mesh's content so several swatches can share a DOM. `mesh_definitions()` lists the definitions in document
order. This is what an editor shows in a palette; the swatch carries a `key` that changes
exactly when the picture does.

**Fits are kept.** Fitting is a pure function of the mesh and the quality profile, and a
platform may keep fits between compiles (`Platform::with_mesh_cache`, docs/Compile Session.md
§5). Output is byte-identical with or without.

**Fitting a sliver.** A mesh more elongated than 256:1 is fitted with its long axis squeezed to
that ratio and the result stretched back — the fit raster gives the short axis a minimum of rows,
which would otherwise cost the long axis pixels without limit. The map is affine, so the field
is the same one; meshes of ordinary proportions are fitted exactly as before.

An SVG 2 `<meshgradient>` is the same kind of paint, in the one dialect that authors it:

#### SVG 2 / Inkscape `<meshgradient>` compatibility [implemented: v1]

Inkscape is the only major tool that *authors* SVG 2 mesh gradients, and no browser renders them —
xsvg compiles them. A shape whose `fill` references a `<meshgradient>` lowers through the same
pipeline: each Coons patch (four cubic edges, four corner colors) **tessellates into the
straight-quad mesh** (polycurve → points, at a profile-graded density of 8/12/20 cells per patch
axis), and from there it is the paint an `<x:mesh>` is — fill or stroke, on the same elements,
by the same lowering. Dialect
coverage: `meshrow`/`meshpatch`/`stop` with one `c`/`C`/`l`/`L` edge per stop, `stop-color` as an
attribute or inside `style` (hex, alpha forms included) with **`stop-opacity`** honored
(feathering), the standard edge/corner **inheritance** (a patch after the
first inherits its left edge reversed from its neighbour, later rows inherit top edges from
above), `gradientTransform`, **`gradientUnits="objectBoundingBox"`** (patch coordinates in the
shape's unit bbox), and **`type="bicubic"`** — the colour is a bicubic Hermite surface through
the corner colours instead of their bilinear blend, in the mesh's blend space. Along each mesh
line it is the cubic Hermite curve through the nodes, one parameter unit per patch, with these
slopes: an inner node takes half the difference of its two neighbours, held to three times the
smaller step either side and to zero at a peak or a trough, so the colour never leaves the range
of the two nodes it runs between; an end node takes the slope that leaves its span a parabola,
held the same way; a line with only its two end nodes is a straight ramp, so a lone patch is
bilinear. A node's twist is the same rule run over the slopes (the mean of the across-slopes
taken down and the down-slopes taken across). Neighbouring patches share their nodes' slopes, so
the colour is C¹ across every seam: a bright node spreads as `1 − s²` rather than `1 − s`, and
there is no crease where patches meet. Adjacent patches join smoothly by
construction (shared edges tessellate to shared vertices with matching colors). The reference is
**compile-time baked**, so the incremental `dependents` scan treats `fill="url(#mesh)"` and
`stroke="url(#mesh)"` like an `in=` edge. The `<meshgradient>` element itself is a **definition the compiler consumes**: like
`<x:theme>` it emits nothing, wherever it stands, so the output carries the lowered paint and not
the patches it was lowered from (§9). An unparseable dialect leaves the shape as authored with a
marker; its reference then names nothing and paints nothing — exactly what it painted in a
browser, where the element is not a paint server.

## 9. Lowering target [implemented]

Output is the **static SVG subset** (resvg's scope): no script, animation, events, or `meshgradient`.
Text lowers to `<text>`/`<tspan>` in v0 (browser-shaped), or to outlined `<path>` on demand (§6.12).
Enforced by the §5 deny list (script/animation elements drop with markers; `on*` attributes strip).

## Appendix A — Feature status

| Feature | Status |
|---|---|
| Namespaces, prefix policy, degradation contract | implemented |
| `<rect>` → `<path>` | implemented |
| Layers — `x:layer` (background/foreground) + `x:order`/`x:label`/`x:hidden` compile-time z-order (§5.1) | implemented |
| Artboards — `x:artboard`/`x:frame` named slide frames (`data-xsvg-artboard`); preview slide nav + viewer zoom-to-first (§5.2) | implemented |
| `<text inline-size>` wrap flow | implemented |
| `<textArea>` (text-align, display-align, line-increment, auto sizing, clip) | implemented |
| `<tbreak/>` forced line break | implemented |
| `<x:textbox>` (align, valign, padding, fit) + cap-height centering | implemented |
| Real browser font metrics (ascent, descent, cap-height, x-height) | implemented |
| `text-overflow` (clip default; **ellipsis**) | implemented |
| `glyph-x-scale` (visual glyph width scaling via `textLength`) | implemented |
| `letter-spacing` / `word-spacing` (layout-aware tracking, kerning-preserving) | implemented |
| `text-align="justify"` / `align="justify"` (greedy full-justify via `textLength`) | implemented |
| `<x:textbox in="#shape">` binding (rect box + region flow into curved outlines) | implemented |
| Styled runs (`<tspan>` per-run fill / weight / style / family in flowed text) | implemented |
| Create outlines (`outline="true"` → glyphs as `<path>` via the `GlyphOutliner` seam, live-text fallback) | implemented |
| Text on a path — `<x:textpath>` **skew** variant (outline → vertical-displacement warp → `<path>`) | implemented |
| Text on a path — `<x:textpath>` **rainbow** variant (arc-length follow + deform) | implemented |
| Text on a path — `baseline-shift` (offset the run along the local normal) | implemented |
| Text on a path — `align` / `start` run placement | implemented |
| Text on a path — `stair` effect (authorable *Stair Step*, also skew's no-font degradation) | implemented |
| Text on a path — **native bake** (kurbo arc-length frame; §7.1 graded tolerance; browser supplies only glyphs + advance) | implemented |
| Text on a path — `ribbon` (normal-offset heights) and `follow` (native `<textPath>`, live + selectable) | implemented |
| `<x:warp field="bend" in="#spine">` — flow arbitrary geometry along a path (align/start placement) | implemented |
| `<x:warp field="roughen">` — deterministic seeded-noise jitter (`bend` amplitude, `detail` frequency) | implemented |
| `<x:boolean op="union\|intersect\|subtract\|exclude">` — Pathfinder path algebra (i_overlay backend, integer-exact) | implemented |
| Composition by reference — `in="#id"` on an `x:` target resolves its **compiled output**; cycles degrade (§4) | implemented |
| Connectors — `<x:connector from to route arrow>` routed lines (straight/x-major/y-major/curve), baked references (§7.6) | implemented |
| Inset / outset — `<x:offset in distance join>` Minkowski grow/shrink (stroke⊕boolean, round/miter/bevel), baked reference (§7.7) | implemented |
| Pie / donut charts — `<x:pie>`/`<x:slice>` per-slice angle (value), radius (r/grow), explode; donut + polar-area from one primitive (§7.8) | implemented |
| Plots — `<x:plot>` linear data frame (x/y domains → pixels, sizes stay in px) with `<x:bars>`/`<x:line>` marks + gridlines (§7.9) | implemented |
| Lists — `<x:list list="bullet\|number\|none">` / `<x:li indent="N">` hanging-indent items, cycling markers, outline counters (§6.14) | implemented |
| Document settings — `<x:doc>` holds an editor's own document-level settings, dropped whole at compile (§4.4) | implemented |
| Theming — `<x:theme>` compile-time color tokens (`var(name)` in any paint) + font tokens (`x:font` overridable base), degrade-safe (§4.1) | implemented |
| Tables — `<x:table>`/`<x:tr>`/`<x:td>`/`<x:th>` author-set columns + content-driven row heights (Slides/Canva model), baked to rects + text (§6.15) | implemented |
| Paragraphs — `<x:p>` in `<x:textbox>`: stacked paragraphs with `space-before`/`after`, per-paragraph align/indent/style (§6.16) | implemented |
| `<x:boolean>` operands by reference — `<use href>` children borrow geometry without consuming it (full `transform` + `x`/`y`) | implemented |
| Reference resolution hardening — target `transform` honored, group targets, evenodd resolve, referenced-text auto-outline, fuel bound, reasoned markers (§4) | implemented |
| Pixel adjustments — CSS filter functions lowered to `<filter>` graphs (sRGB, ordered primitives); `-x-curve` tone curves (§8) | implemented |
| Pixel adjustments — `blur()` / `drop-shadow()` (exact userSpaceOnUse regions on shapes and text) + `-x-levels()` | implemented |
| `<x:mesh>` — quad/tri mesh gradients with cracks; render→refit lowering to texel-aligned tiny PNGs (§8.2) | implemented |
| `<x:mesh cols rows fill>` grid sugar — vertex-color grids without indices (§8.2) | implemented |
| SVG 2 / Inkscape `<meshgradient>` fills — Coons patches tessellated through the mesh pipeline (§8.2) | implemented |
| `<x:mesh>` / `<meshgradient>` as a paint — `fill="url(#mesh)"` and `stroke="url(#mesh)"` on shapes, `<x:boolean>`, `<x:offset>` and outlined text, inherited like any paint (§8.2) | implemented |
| `<x:mesh units="objectBoundingBox">` — a paint in fractions of the painted element's box (§8.2) | implemented |
| `<x:mesh>` — per-corner alpha / feathering (`#rrggbbaa`, `stop-opacity`, RGBA texel PNGs) | implemented |
| `<x:mesh>` — smooth-interior T-junctions (color-consistent hanging nodes join regions) | implemented |
| SVG 2 `<meshgradient>` — `objectBoundingBox` units + `type="bicubic"` (Hermite, slopes from the neighbouring nodes) | implemented |
| `<x:boolean>` — stroke expansion incl. dashes; evenodd operands pre-resolve fill ∪ stroke | implemented |
| Mesh grid fits — banded conjugate-gradient solver (fidelity-identical, no dense-solve cliff — [Bench.md](Bench.md)) | implemented |
| Static-subset enforcement — script/animation elements dropped, `on*` attributes stripped (Plan R6) | implemented |
| `<x:mesh>` — `.qmesh` binary import (belongs to vtracer's exporter; indexed syntax is its 1:1 target) | deferred |
| `<x:warp>` front-end — all 15 Make-with-Warp presets (displacement · scale · polar · radial · rotational families) over shapes, paths, outlined text | implemented |
| `<x:warp>` — **perspective** (corners-solved homography), **free** distort (bilinear), `distort-h`/`distort-v` slider taper | implemented |
| Geometry bake — kurbo flatten → map with adaptive subdivision, quality-graded tolerance | implemented |
| Geometry bake — cubic refit | implemented at the API, **disabled in lowering** (kurbo fitter overshoots on glyph-density input) |
| Geometry bake — compact path serialization (quantized grid, relative + implicit repetition, drift-free) | implemented |
| Nested viewports — a nested `<svg>` lowers to a clipped, fitted `<g>`; the root stays `<svg>` (§5.3) | implemented |
| Corners — `x:corners` radii and `x:corner-style` (round · chamfer · inverted), each for every corner or by anchor; exact arcs, segment-length limit, live on every geometry consumer (§5.4) | implemented |
| Typography matrix — the type block on every text element and block, `x:font` tokens included; layout properties on the element that lays out; declared per element in the `describe` manifest (§6.1) | implemented |
| `direction` — on `<x:textbox>`, `<x:p>`, `<x:list>`/`<x:li>` and `<x:table>` with its rows, columns and cells (§6.4) | implemented |
| Empty flows — every empty box, paragraph, item, cell and wrapped `<text>` lays one blank line (§6.4) | implemented |
| `overflow="visible"` — every line renders past the box, stamped for an editor (§6.6) | implemented |
| Create outlines — `outline` on `<x:textbox>`, `<x:list>`, `<x:table>`; `x:outline` on `<text>` (point and `inline-size`) and `<textArea>`; all-or-nothing with live fallback (§6.12) | implemented |
| Case — `text-transform` baked into the characters on every text element, block and run (§6.18) | implemented |
| Convert to path — `to_path` / `to_spline` for text elements, lists, tables, shapes, booleans, offsets, warps, connectors and groups ([Incremental.md](Incremental.md) §11); a boolean's curves kept by `xsvg-path-ops` | implemented |
| `xml:space=preserve`, UAX #14, `editable` | not implemented |
| Right-to-left lists with a mirrored marker gutter (`direction="rtl"` moves the text, not the gutter) | not implemented |
| `to_path` of `<x:pie>`, `<x:plot>`, `<x:mesh>` and plugin elements | not implemented |
| Relative units (`em`, `%`) and `var()` in `letter-spacing` / `word-spacing` (§6.8) | not supported by design |
| `x:w` variable-width strokes — the stroke lowered to one filled outline (§7.10) | implemented |
| Per-run outlines; hidden selectable-text layer; concrete SVG-subset list; WebGPU renderer | planned |
