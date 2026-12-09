import { readdirSync, readFileSync } from "node:fs";
import { extname, join } from "node:path";
import { parseFont } from "@visioncortex/xsvg-fonts/load";
import type { Font } from "@visioncortex/xsvg-fonts";
export { advancesOf } from "@visioncortex/xsvg-fonts";
export type { Font } from "@visioncortex/xsvg-fonts";

/** Exact named faces with role fallbacks for generic CSS families. */
export interface FontDb {
  resolve(family: string, style: string, weight?: string): Font | undefined;
}

/** Load every `.ttf`/`.otf` in `dir`, indexing named faces and retaining a fallback per role. Unreadable/unparseable files are skipped. */
export function loadFontDir(dir: string): FontDb {
  const named = new Map<string, Font[]>();
  let display: Font | undefined;
  let sans: Font | undefined;
  let sansItalic: Font | undefined;
  for (const name of readdirSync(dir)) {
    const ext = extname(name).toLowerCase();
    if (ext !== ".ttf" && ext !== ".otf") continue;
    let font: Font;
    try {
      const buf = readFileSync(join(dir, name));
      font = parseFont(buf);
    } catch {
      continue;
    }
    const fam = (font.getName("preferredFamily") || font.familyName || "").toLowerCase();
    const faces = named.get(fam) ?? [];
    faces.push(font);
    named.set(fam, faces);
    if (fam.includes("anton")) display ??= font;
    else if (font["OS/2"]?.fsSelection.italic ?? !!font.italicAngle) sansItalic ??= font;
    else sans ??= font;
  }
  return {
    resolve(family: string, style: string, weight?: string): Font | undefined {
      const fam = family.toLowerCase();
      const italic = /italic|oblique/.test(style.toLowerCase());
      const faces = named.get(fam);
      if (faces?.length) {
        const matchingStyle = faces.filter(
          (f) => (f["OS/2"]?.fsSelection.italic ?? !!f.italicAngle) === italic,
        );
        const candidates = matchingStyle.length ? matchingStyle : faces;
        const target = weight === "bold" ? 700 : Number(weight) || 400;
        const distance = (f: Font) => Math.abs((f["OS/2"]?.usWeightClass ?? 400) - target);
        return candidates.reduce((best, f) => (distance(f) < distance(best) ? f : best));
      }
      if (fam.includes("anton")) return display ?? sans;
      if (italic) return sansItalic ?? sans;
      return sans;
    },
  };
}

/** An empty db (no fonts): text falls back to default metrics and stays live `<text>`. */
export const EMPTY_FONTS: FontDb = { resolve: () => undefined };
