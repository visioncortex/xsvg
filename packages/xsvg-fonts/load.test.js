import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import test from "node:test";
import { outlineOf } from "./index.js";
import { parseFont } from "./load.js";

const fixture = name => readFileSync(new URL(`../../assets/fonts/${name}`, import.meta.url));
const outline = (bytes, style) => outlineOf(parseFont(bytes, { style }), "Stylus", 48, 0, 48);

test("static outlines reject synthesized bold and italic", () => {
  const bytes = fixture("Anton-Regular.ttf");
  assert.ok(outline(bytes, { weight: 400, italic: false }));
  assert.throws(() => outline(bytes, { weight: 700, italic: false }), /no bold outlines/);
  assert.throws(() => outline(bytes, { weight: 400, italic: true }), /no italic outlines/);
});

test("a real italic face and a variable weight produce their own contours", () => {
  const normal = fixture("Arimo[wght].ttf");
  const italic = fixture("Arimo-Italic[wght].ttf");
  const regular = outline(normal, { weight: 400, italic: false });
  const bold = outline(normal, { weight: 700, italic: false });
  assert.ok(regular && bold);
  assert.notEqual(bold, regular);
  assert.equal(bold, outlineOf(parseFont(normal, { variations: { wght: 700 } }), "Stylus", 48, 0, 48));
  assert.throws(() => outline(normal, { weight: 700, italic: true }), /no italic outlines/);
  assert.throws(() => outline(normal, { weight: 1000, italic: false }), /no bold outlines/);
  const boldItalic = outline(italic, { weight: 700, italic: true });
  assert.ok(boldItalic);
  assert.notEqual(boldItalic, bold);
});
