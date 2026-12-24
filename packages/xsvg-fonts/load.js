import { create } from "fontkit";

/** Load a single face. Collections need an explicit face selection by the host. */
export function parseFont(bytes, { index, variations, style } = {}) {
  let font = create(bytes);
  if (font.type === "TTC" && index !== undefined) font = font.fonts[index];
  if (typeof font?.layout !== "function") throw new Error("Expected a single font face");
  if (style) variations = { ...variations, ...styleVariations(font, style) };
  if (variations && Object.keys(variations).some(axis => axis in font.variationAxes)) {
    font = font.getVariation(variations);
  }
  // fontkit 2.0.4 reads a ten-byte glyf header for the control box even
  // when loca says the glyph occupies zero bytes. At the end of glyf that
  // can throw (e.g. IBM Plex Mono's space). Preserve the normal hmtx advance.
  if (font.directory.tables.glyf && font.type !== "WOFF2") {
    const getGlyph = font.getGlyph;
    const offsets = font.loca.offsets;
    font.getGlyph = function (id, characters) {
      const glyph = getGlyph.call(this, id, characters);
      if (glyph?.type === "TTF" && offsets[id] === offsets[id + 1]) glyph._getCBox = emptyBox;
      return glyph;
    };
  }
  return font;
}

// A browser can synthesize bold and italic. Permanent outlines require a real face
// or an axis that covers the requested style before fontkit clamps the coordinates.
function styleVariations(font, { weight, italic }) {
  const os2 = font["OS/2"];
  const axes = font.variationAxes;
  const covers = (axis, value) => axes[axis] && axes[axis].min <= value && value <= axes[axis].max;
  if (weight >= 600 && (os2?.usWeightClass ?? 400) < 600 && !covers("wght", weight)) {
    throw new Error("Font has no bold outlines for the requested weight");
  }
  const slant = italic ? -14 : 0;
  if (italic && !os2?.fsSelection.italic && !os2?.fsSelection.oblique && !font.post?.italicAngle
      && !covers("ital", 1) && !covers("slnt", slant)) {
    throw new Error("Font has no italic outlines for the requested style");
  }
  return { wght: weight, ital: italic ? 1 : 0, slnt: slant };
}

const zero = Object.freeze({ minX: 0, minY: 0, maxX: 0, maxY: 0, width: 0, height: 0 });
const emptyBox = () => zero;
