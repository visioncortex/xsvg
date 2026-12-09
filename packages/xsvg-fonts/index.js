const svgCommand = { moveTo: "M", lineTo: "L", quadraticCurveTo: "Q", bezierCurveTo: "C", closePath: "Z" };

/** Position shaped contours in SVG coordinates, including kerning and mark offsets. */
export function outlineOf(font, text, size, x, baseline, digits = 2) {
  if (!font) return "";
  const { glyphs, positions } = font.layout(text);
  const scale = size / font.unitsPerEm;
  const paths = [];
  for (const [i, glyph] of glyphs.entries()) {
    const pos = positions[i];
    // Font coordinates grow upwards. Both the contour and its shaping
    // offset need the same flip into SVG baseline coordinates.
    const path = glyph.path.transform(
      scale,
      0,
      0,
      -scale,
      x + pos.xOffset * scale,
      baseline - pos.yOffset * scale,
    );
    paths.push(
      digits === 2
        ? path.toSVG()
        : path.commands
            .map(
              ({ command, args }) =>
                svgCommand[command] + args.map((n) => Number(n.toFixed(digits))).join(" "),
            )
            .join(""),
    );
    x += pos.xAdvance * scale;
    baseline -= pos.yAdvance * scale;
  }
  return paths.join("");
}

export function advancesOf(font, text, size) {
  if (!font) return [];
  const run = font.layout(text);
  const scale = size / font.unitsPerEm;
  const chars = [...text];
  if (run.positions.length === chars.length) {
    let pen = 0;
    return run.positions.map((pos) => (pen += pos.xAdvance) * scale);
  }
  // The seam needs one stop per Unicode scalar, even inside a ligature.
  let prefix = "";
  return chars.map((ch) => {
    prefix += ch;
    return font.layout(prefix).advanceWidth * scale;
  });
}
