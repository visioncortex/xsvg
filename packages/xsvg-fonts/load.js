import { create } from "fontkit";

/** Load a single face. Collections need an explicit face selection by the host. */
export function parseFont(bytes) {
  const font = create(bytes);
  if (typeof font.layout !== "function") throw new Error("Expected a single font face");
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

const zero = Object.freeze({ minX: 0, minY: 0, maxX: 0, maxY: 0, width: 0, height: 0 });
const emptyBox = () => zero;
