# Importer requirements — what the file-format importers need from xsvg

> Written from the Illustrator EPS importer in `~/xsvg-importers`, which reads Illustrator's own
> data out of an EPS and writes xsvg source. Each item below is something the
> source format has that xsvg cannot yet say, or says differently. Evidence is from comparing
> imports against Ghostscript renders of 1,285 licensed EPS files; "differs" means the share of the
> picture that differs beyond a colour shift. Normative rules belong in
> [Specification.md](Specification.md); this file is the request list.

## Summary

| # | Need | Where it lands | Why it matters | Priority |
|---|---|---|---|---|
| 1 | Blend mesh corner colours in sRGB, by default | `<meshgradient>` and `<x:mesh>` (§8.2); done in `836678a` | Illustrator meshes used as masks come out too open; cloud meshes too bright | High |
| 2 | A patch side made of several curves | `<meshgradient>` stop `path` | 28 of 66 mesh files; without it one file needs 494,000 patches | High |
| 3 | A group whose children's blend modes reach the artwork beneath it | a new attribute on `<g>` | The importer has to rewrite the author's group opacity onto each child | Medium |
| 4 | Colour identity: CMYK values and swatch names | new attributes on `<x:color>` tokens (§4.1) | Read by the importer, then thrown away on writing | Medium |
| 5 | Gradient midpoints | a new attribute on `<stop>` | Kept in appearance only, as an extra stop | Low |
| 6 | Locked layers | `x:locked` beside `x:hidden` (§5.1) | Read, not written | Low |
| 7 | Knockout groups | undecided | In 93 files; effect on the picture not measured | Unknown |
| 8 | Mesh colour that runs smoothly through the nodes | `type="bicubic"` on `<meshgradient>` (§8.2) | Highlights in a sparse mesh come out narrow and creased | Done in the compiler at `e55278d`; the importer does not write it yet |

One earlier request is already met at `477a5e7`: a mesh-filled shape now keeps `mix-blend-mode`
and `opacity` from its `style`. The importer no longer wraps each mesh in a `<g>` to carry them:
it writes the mask, clip, opacity and blend mode on the mesh-filled path itself, and the renders
are unchanged.

## 1. Blend mesh corner colours in sRGB

**The source.** Illustrator blends between the corners of a mesh patch in the document's own
colour space, which is gamma-encoded. So does SVG 2: `color-interpolation` applies to gradients
and its initial value is `sRGB`. Inkscape, the one tool that authors `<meshgradient>`, renders
them the same way.

**Before `836678a`.** §8.2 said colour interpolates "in linear-light RGB", and the
`<meshgradient>` lowering inherited that: every stop colour was converted to linear light before
anything blended. A one-patch probe, black down the left side and white down the right, rendered
188/255 at the centre. The source gives 128.

**Effect.** Illustrator files fade a mesh by masking it with a grey copy of itself. A mask value
half-way between black and white should let half through; it lets 74% through. Clouds built this
way come out larger and flatter. Cutting every patch 2 by 2 in the importer, so less of the blend
is left to the compiler, took one file from 12.2% differing to 4.6% and another from 1.7% to 0.9%.
That confirms the cause; it is not a fix, because it quadruples the patch count and still leaves
the error inside each smaller patch.

**Decided, and implemented in `836678a`.** `<meshgradient>` and `<x:mesh>` follow SVG 2: they blend in sRGB by default. An attribute overrides
it, and the importer writes that attribute wherever a source needs something else.

- `color-interpolation` on `<meshgradient>`, as an attribute or in `style`, with SVG's values:
  `sRGB` (the default) and `linearRGB` (how it compiled before).
- The same attribute and default on `<x:mesh>`: one rule for every mesh, matching every other
  gradient. Existing `<x:mesh>` documents darken in the mid-tones; one that wants the old result
  adds `color-interpolation="linearRGB"`.
- In `sRGB` mode the blend is bilinear on the encoded values, at both places it happens: when a
  Coons patch is tessellated into quads, and inside each quad when the mesh is rasterized for
  fitting. `stop-opacity` and `#rrggbbaa` alpha blend as they do now.

This changes how existing `<meshgradient>` documents compile: mid-tones between a dark and a
light corner come out darker, as Inkscape draws them. A document that wants the old result adds
`color-interpolation="linearRGB"`.

**Check.** `importer-samples/mesh-srgb-probe.xsvg` renders 128 ± 2 at the centre as written and
188 ± 2 with `color-interpolation="linearRGB"` added, through `xsvg --no-plugins` and `resvg`. It
renders 129 since `836678a`. The same holds when the mesh is the only child of a luminance
`<mask>`.

**Measured after the change.** The importer needed no change: it writes plain `<meshgradient>`
and takes the default. Re-scoring the corpus moved only the 66 mesh files, and not all the same
way:

| | Before | After |
|---|---|---|
| Files within 1% differing | 1,231 | 1,229 |
| Files within 5% differing | 1,272 | 1,274 |
| Mesh files better by more than 0.1 point | | 10 |
| Mesh files worse by more than 0.1 point | | 11 |

The files built on masked meshes improved as predicted (the two cloud files went from 1.7% to
0.8% and from 2.8% to 2.0%; two neon signs dropped under 5%). The files that got worse are not
evidence against sRGB. In the simplest of them the reference's three colour channels agree to
within 0.02 on how far each pixel is between the two corner colours, which only happens when the
blend is on the encoded values. They got worse because linear light had been hiding a second
difference, which is item 8.

## 2. A patch side made of several curves

**The source.** A side of an Illustrator mesh patch runs from one corner to the next, and may
carry anchor points in between: the side is then several cubic curves end to end. 28 of the 66
corpus files with meshes use this. The hand-shaped wisps of a painted cloud are these anchors.

**Today.** A `<stop>`'s `path` is one `c`/`C`/`l`/`L` segment (`parse_stop_edge`), as SVG 2
defines it. The importer therefore cuts each patch where its anchors fall, so every side is one
curve again. A cut has to run right across the mesh to keep it a grid, and anchors on different
sides rarely line up, so cuts multiply:

| Files | Patches after cutting |
|---|---|
| 26 of 28 | up to 4 times the original |
| 1 | 21 times (496 → 10,396), compiles in about 6 s |
| 1 | 438 times (1,128 → 493,698, a 101 MB source file) |

The importer caps a mesh at 4,096 patches and otherwise leaves the anchors out, reporting it. In
the worst file 20 of 34 meshes hit the cap, and it still takes 34 s to compile. The cut mesh is
also no longer the mesh the author drew.

**Asked.** Let a stop's `path` hold more than one segment:

```xml
<stop path="C 10 0 20 5 30 0 C 40 -5 50 0 60 0" stop-color="#fff"/>
```

- Each segment takes an equal share of the side's 0..1 parameter. A side with three segments has
  its joints at 1/3 and 2/3.
- The patch is the same Coons blend of its four sides as now; only the sides are longer curves.
- Inheritance is unchanged: a patch after the first takes its shared side, whole, from its
  neighbour.
- Tessellation density per patch axis (8/12/20 by profile) should be per segment, or at least
  not fall below the joint count, so no anchor is skipped.
- An approximation is acceptable. The outline should follow the sides as written; how the
  interior is spread between them need not match the importer's cut exactly, and equal shares
  per segment is itself a guess (below).
- One segment per stop keeps meaning exactly what it means today.

This is an xsvg extension of the SVG 2 dialect. A plain SVG 2 reader would reject the path; no
browser renders `<meshgradient>` anyway, so nothing that works today stops working.

**Caveat.** How Illustrator spaces the parameter along a multi-curve side is not published. Equal
shares per segment is the importer's assumption. Of the 28 files it moved seven closer to the
Ghostscript render by more than 0.1 points (for example 9.5% → 3.4% and 1.6% → 0.2%) and none
further away by that much, but arc length was not tested as an alternative.

**Check.** Each sample below, in the multi-segment form, renders like its cut form, which
compiles today. See [Samples](#samples).

## 3. A group whose children's blend modes reach the artwork beneath it

**The source.** In Illustrator and PDF a group is not isolated unless marked so. A screen-blended
shape inside a group at 30% opacity, or inside a masked or clipped group, still blends with what
lies under the group. The group's opacity then scales the result.

**Today.** SVG composites a group with `opacity`, `mask` or `clip-path` on its own first, so the
child blends with nothing and a screen-blended black shape stays black. There is no way to write
the source's meaning, so the importer rewrites the structure: it moves the group's clip, mask and
opacity onto each child. Doing so, together with a mask fix made in the same pass, took 22 files
closer to the reference by more than half a point (one from 47% differing to 0%). But the source
no longer has the author's "this group is at 30%".

**Asked.** An attribute on `<g>` that says the group does not isolate its children's blending,
with the compiler doing the rewriting. Suggested spelling: `x:isolation="none"`, alongside CSS's
`isolation: auto | isolate`.

Lowering, which is what the importer does now:

- `clip-path` moves to each child, intersected with the child's own. This is exact.
- `opacity` multiplies into each child's, and `mask` is applied to each child (nested with the
  child's own mask). This is exact for one child or for children that do not overlap, and
  slightly off where blended children overlap.
- It is badly off where plain (normal-blend) children overlap: three opaque shapes stacked in a
  50% group would show 87% coverage instead of 50%. Moving opacity down unconditionally took one
  corpus file from 0.65% differing to 2.9%. So when any child is plain, the group keeps its
  `opacity` and `mask` and stays isolated; only the clip moves.
- A group with a blend mode of its own is composited as a unit and is left alone.

The reverse case exists too: 11 corpus files mark a group isolated. Those need nothing new; the
importer writes `style="isolation:isolate"`.

**Check.** A black-to-orange radial gradient with `mix-blend-mode:screen` inside
`<g opacity="0.3" x:isolation="none">` over a blue rectangle lightens the blue and darkens
nothing.

## 4. Colour identity

**The source.** A CMYK document stores inks only. An RGB document stores both the RGB value and
the CMYK it was made from. Either can name a swatch (a spot or global colour) with a tint.

**Today.** The importer's model carries all three (`rgb`, `cmyk`, `name`) and writes only the RGB
hex, because xsvg has nowhere to put the rest. A CMYK document's colours are converted with plain
arithmetic through a replaceable converter; the original inks are lost on writing, so a better
conversion cannot be applied later and print values cannot be recovered.

**Decided.** Colour identity goes through the design tokens of §4.1, not onto each paint. A
swatch becomes a token, every use references it with `var(name)`, and recolouring the token
recolours every use, which is what a global colour is in the source.

**Asked.** Three optional attributes on `<x:color>`, authoring metadata like the token itself:

```xml
<x:theme>
  <x:color name="brand-red" value="#e4002b" cmyk="0 0.93 0.79 0" label="PANTONE 185 C" spot="true"/>
</x:theme>
<path d="…" fill="var(brand-red)"/>
```

- `cmyk`: the source inks, four numbers in 0..1. `value` stays the sRGB colour that renders.
- `label`: the swatch name as the source spells it. Source names have spaces and brackets,
  which are unsafe inside `var(…)`, so the importer makes `name` a slug and keeps the original
  here.
- `spot`: true for a spot colour, absent for a process colour.

Nothing changes in how a token resolves; the compiler ignores the three.

**Still to settle.**

- **Tints.** The source paints with "60% of this swatch". A token has one value. The simplest
  form is a token per tint that names its parent (`of="brand-red" tint="0.6"`, with its own
  `value`), so the link survives without the compiler computing anything.
- **Colours with no swatch.** In a CMYK document most colours are plain inks with no name. To
  keep their inks under this scheme the importer would make one token per distinct colour, named
  from its inks (`c0-m93-y79-k0`). The alternative is to keep inks for named swatches only and
  write unnamed colours as bare hex. The first keeps everything and fills the theme with tokens
  nobody chose; the importer will do the first unless told otherwise.

## 5. Gradient midpoints

**The source.** Between each pair of stops Illustrator keeps a midpoint: where the blend is
half-way, as a percentage of the span, 50 by default.

**Today.** SVG has no such thing. The importer writes an extra stop at the midpoint with the
half-way colour, so the picture is close but the gradient has stops the author never made. The
shape of Illustrator's curve through the midpoint is not published; the extra stop makes it two
straight pieces.

**Asked.** `x:midpoint="0.3"` on a `<stop>`, meaning where the blend towards the *next* stop is
half-way, lowered to the extra stop the importer writes today. Low priority: it is about editing,
not appearance.

## 6. Locked layers

`x:hidden` exists (§5.1) and the importer uses it. The source also locks layers. `x:locked` as
authoring metadata, stripped on compile, would let that survive. The importer reads the flag and
drops it today.

## 7. Knockout groups

93 corpus files turn knockout on at least once (426 times in all): each child replaces, rather
than composites over, the children before it. SVG has no equivalent and the importer ignores the
flag. Nothing in the comparison points at it as a cause of a visible difference, but it was not
measured on its own. Listed so it is not forgotten; no request yet.

## 8. Mesh colour that runs smoothly through the nodes

**Standing.** The compiler implements the request below as of `e55278d`: `type="bicubic"` is the
Hermite blend with slopes from the neighbouring nodes, and the probe sample passes. The importer
does not write `type="bicubic"` yet and the corpus has not been re-scored with it. Until then
mesh shading stays an accepted difference, and the importer's checks leave it out when they look
for structural faults.

**The source.** Illustrator does not blend a patch's four corner colours bilinearly. Along each
mesh line the colour is a smooth curve through the nodes, so a bright node spreads further than a
straight ramp and there is no crease where two patches meet.

**Evidence.** One corpus file has the simplest mesh there is: two patches side by side, every
node blue except one white node in the middle of the top side. Illustrator rasterizes meshes
itself when it writes the EPS print stream, so the reference render is Illustrator's own result.
Writing `s` for the distance from the white node along the top side (0 to 1 across one patch) and
`t` for the distance down, the share of white in the reference is

| `s`, `t` | Reference | `(1 − s)(1 − t)`, bilinear | `(1 − s²)(1 − t)` |
|---|---|---|---|
| 0.3, 0.02 | 0.89 | 0.69 | 0.89 |
| 0.3, 0.10 | 0.82 | 0.63 | 0.82 |
| 0.6, 0.02 | 0.63 | 0.39 | 0.63 |
| 0.6, 0.30 | 0.46 | 0.28 | 0.45 |
| 0.0, 0.30 | 0.70 | 0.70 | 0.70 |

Across, where the white node has a neighbour on each side, the ramp is `1 − s²`: flat at the
white node and steepest at the blue one. Down, where the line has only its two end nodes, it is a
straight ramp. That is what a cubic Hermite curve gives when each node's slope is half the
difference between its two neighbours (zero at a peak), and an end node takes the slope that
leaves its span a parabola. This reading rests on that one file; a mesh with inner nodes in both
directions has not been checked.

**Before `e55278d`.** §8.2 accepted `type="bicubic"` and approximated it by easing `(u, v)` with
smoothstep inside each patch. That forced a zero slope at every node, which is right at a peak
and wrong everywhere else. Adding `type="bicubic"` to every imported mesh made 2 of 59 mesh files
better and 9 worse, so the importer did not write it.

**Asked for.** `type="bicubic"` to mean a Hermite blend of the corner colours with slopes taken
from the neighbouring nodes, as above, in the mesh's `color-interpolation` space. The importer
would then write `type="bicubic"` on every Illustrator mesh.

**If not.** The importer can approximate it by cutting every patch into smaller ones and
computing the colour at each new corner itself, at several times the patch count and with the
mesh no longer the one the author drew.

**Check.** `importer-samples/mesh-smooth-probe.xsvg` holds two patches side by side, blue down
the left and right sides and white down the side they share, so the colour depends only on `s`.
Half-way across the left patch (x = 50) the pixel should be three quarters white: red 197 ± 3.
It rendered 140 as bilinear and with the old `bicubic`. A quarter of the way across (x = 25) it
should be 124, and three quarters (x = 75) 240. Since `e55278d` it renders 122, 198 and 240 at
`balanced`.

## Samples

Hand-made, in [`importer-samples/`](importer-samples/). None of it is corpus artwork.

| File | For | Compiles today |
|---|---|---|
| `mesh-srgb-probe.xsvg` | Item 1: one patch, black to white | Yes; centre is 129 since `836678a` (was 188) |
| `mesh-smooth-probe.xsvg` | Item 8: two patches, blue, white, blue | Yes; red at x = 50 is 198 since `e55278d` (was 140) |
| `mesh-side-peak.xsvg` | Item 2: one patch, one side with a single anchor | No: multi-segment `path` |
| `mesh-side-peak.cut.xsvg` | The same mesh cut by the importer into 2 patches | Yes |
| `mesh-side-cloud.xsvg` | Item 2: 3 by 2 patches, 0 to 4 anchors a side, none lined up | No |
| `mesh-side-cloud.cut.xsvg` | The same mesh cut by the importer into 180 patches | Yes |
| `group-blend-through.xsvg` | Item 3: screen-blended rays in a 30% group | Yes, but the rays darken the blue |
| `group-blend-through.lowered.xsvg` | What it should compile to | Yes; the rays lighten the blue |

The `.cut` files are what the importer writes today from a synthetic Illustrator file holding
the same mesh, so they show the equal-shares reading of item 2. The outline of each multi-segment
file was checked against the render of its cut form and agrees to within edge anti-aliasing.

Real examples exist but are licensed artwork and stay out of git: the 28 corpus files with
anchored sides are listed in `~/xsvg-importers/out/anchor-files.txt`, and
`python3 scripts/compare.py --sheets --list out/anchor-files.txt` in that repository regenerates
each one's cut `.xsvg` and Ghostscript reference render under `out/compare/`.

## Not xsvg's to fix

These are importer work and need nothing from the compiler: live text (xsvg's text elements in §6
are the target), pattern fills, embedded raster images, inverted opacity masks, the radial
gradient highlight (`fx`/`fy`), and a profile-based CMYK conversion.

## Compile cost seen along the way

Dense meshes are the only place compile time showed up. For scale, timing the whole import,
compile and render of one file: 40,330 patches took about 13 s and 72,000 about 100 s.
`--quality` made no real difference to accuracy on the worst file (mean error 5.7 / 5.5 / 5.5 of
255 for fast / balanced / highest, before `836678a`), so the remaining error there was items 1
and 2 and not the fit. Item 2 removes the need for most of
those patches.
