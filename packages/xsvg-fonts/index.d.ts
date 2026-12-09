interface GlyphPath {
  transform(a: number, b: number, c: number, d: number, e: number, f: number): GlyphPath;
  toSVG(): string;
  commands: { command: string; args: number[] }[];
}
export interface Font {
  getName(key: string): string | undefined;
  familyName: string;
  unitsPerEm: number;
  ascent: number;
  descent: number;
  capHeight: number;
  xHeight: number;
  underlinePosition: number;
  underlineThickness: number;
  italicAngle: number;
  "OS/2"?: {
    fsSelection: { italic: boolean };
    usWeightClass: number;
    yStrikeoutSize: number;
    yStrikeoutPosition: number;
  };
  glyphForCodePoint(code: number): { id: number; bbox: { maxY: number }; advanceWidth: number };
  layout(text: string): {
    glyphs: { path: GlyphPath }[];
    positions: { xAdvance: number; yAdvance: number; xOffset: number; yOffset: number }[];
    advanceWidth: number;
  };
}
export function outlineOf(
  font: Font | undefined,
  text: string,
  size: number,
  x: number,
  baseline: number,
  digits?: number,
): string;
export function advancesOf(font: Font | undefined, text: string, size: number): number[];
