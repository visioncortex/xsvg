import { loadFontDir as loadFaces } from "./fonts.js";
import { outlineOf, type Font as Face } from "@visioncortex/xsvg-fonts";

export interface Font {
  unitsPerEm: number;
  ascender: number;
  descender: number;
  tables: {
    os2?: {
      sCapHeight?: number;
      sxHeight?: number;
      fsSelection?: number;
      yStrikeoutSize?: number;
      yStrikeoutPosition?: number;
    };
    head?: { macStyle?: number };
    post?: { underlinePosition?: number; underlineThickness?: number };
  };
  names: { fontFamily?: Record<string, string>; preferredFamily?: Record<string, string> };
  getAdvanceWidth(text: string, fontSize: number): number;
  charToGlyph(char: string): { index: number; getBoundingBox(): { y2: number } };
  /** Visits each shaped glyph with its pen x; returns the run's advance. */
  forEachGlyph(
    t: string,
    x: number,
    y: number,
    size: number,
    options: undefined,
    cb: (glyph: unknown, x: number) => void,
  ): number;
  getPath(text: string, x: number, y: number, fontSize: number): { toPathData(digits?: number): string };
}

export interface FontDb {
  resolve(family: string, style: string): Font | undefined;
}

// Keep the public font-directory helpers available to existing Node callers.
function publicFace(face: Face): Font {
  const scale = (size: number) => size / face.unitsPerEm;
  const os2 = face["OS/2"];
  return {
    unitsPerEm: face.unitsPerEm,
    ascender: face.ascent,
    descender: face.descent,
    names: {
      fontFamily: { en: face.familyName },
      preferredFamily: { en: face.getName("preferredFamily") || face.familyName },
    },
    tables: {
      os2: {
        sCapHeight: face.capHeight,
        sxHeight: face.xHeight,
        fsSelection: os2?.fsSelection.italic ? 1 : 0,
        yStrikeoutSize: os2?.yStrikeoutSize,
        yStrikeoutPosition: os2?.yStrikeoutPosition,
      },
      post: { underlinePosition: face.underlinePosition, underlineThickness: face.underlineThickness },
    },
    getAdvanceWidth: (text, size) => face.layout(text).advanceWidth * scale(size),
    charToGlyph(char) {
      const glyph = face.glyphForCodePoint(char.codePointAt(0) ?? 0);
      return {
        index: glyph.id,
        getBoundingBox: () => ({ y2: glyph.bbox.maxY }),
        advanceWidth: glyph.advanceWidth,
      };
    },
    getPath: (text, x, y, size) => ({
      toPathData: (digits = 2) => outlineOf(face, text, size, x, y, digits),
    }),
    forEachGlyph(text, x, _y, size, _options, cb) {
      const run = face.layout(text);
      for (const [i, glyph] of run.glyphs.entries()) {
        cb(glyph, x);
        x += run.positions[i].xAdvance * scale(size);
      }
      return x;
    },
  };
}

export function loadFontDir(dir: string): FontDb {
  const faces = loadFaces(dir);
  const wrappers = new WeakMap<Face, Font>();
  return {
    resolve(family, style) {
      const face = faces.resolve(family, style);
      if (!face) return undefined;
      const wrapper = wrappers.get(face) ?? publicFace(face);
      wrappers.set(face, wrapper);
      return wrapper;
    },
  };
}
