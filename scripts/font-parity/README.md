# Glyph extraction against WebKit

The corpus contains the first 260 families in Google's Fonts catalog ordered by its numeric popularity rank, with ties sorted by family name. The [recorded results](../../reports/font-parity-webkit.json) include each family, rank, weight, sample, download URL, and SHA-256. Font binaries stay outside the repository.

On December 9, 2026, the XSVG viewer and Node compiler produced identical path data on all 260 cases, including one case where both lacked an outline. The sample uses a regular face and includes a kerning pair, a potential ligature, spaces, punctuation and numerals. Noto Color Emoji uses a cat glyph. This corpus measures these specific runs. It does not certify the other glyphs, scripts, styles or axes of a family.

## Results

WebKit 26.0 on Apple silicon painted real SVG text and the compiler-generated contours at the same baseline, at 64 CSS pixels with two raster pixels per CSS pixel. Both used the same downloaded font. The reference loads under a unique family alias, and the check rejects missing sample glyphs, an unloaded face, a blank reference or clipped ink. Node and the viewer run through their public compiler entry points; the native CLI compiles the same point text from the same font.

| Measurement | Result |
| --- | ---: |
| Identical viewer and Node path data | 260 / 260 |
| Families producing visible monochrome paths | 259 / 260 |
| JS contours within the edge and advance tolerances | 257 / 260 |
| Native CLI contours within the edge tolerance | 258 / 260 |
| JS contours with at least 95% raw ink overlap and within the advance tolerance | 13 / 260 |
| Median raw JS ink overlap | 91.1% |

The edge check requires at least 99% of ink pixels in **each** mask to lie within one CSS pixel of ink in the other. Advance error must be at most one CSS pixel across the whole run, relative to WebKit's kerned Canvas measurement. The report separately records SVG computed text length, which in WebKit can differ from its painted ligatures. Raw overlap is the sum of per-pixel minimum ink divided by the sum of maximum ink. Text and filled SVG paths use different rasterization in WebKit. All masks retain their original coordinates.

- **Caveat** had 93.82% edge coverage with fontkit and 100% with the native CLI. The contextual substitutions differ. Fontkit's advance differed from WebKit's by 1.09 CSS pixels.
- **Merriweather Sans** had 98.96% edge coverage with either engine. The fontkit advance differed by 1.28 CSS pixels.
- **Noto Color Emoji** painted the cat in WebKit. The monochrome outline interface produced no ink for its color glyph.
- **Oswald** had 100% edge coverage, and its run advance agreed within 0.001 CSS pixels.

## Reproduce

Use Playwright 1.57.0 with its WebKit build for the recorded comparison. Install Playwright separately or point `PLAYWRIGHT_MODULE` at its ESM entry. From the XSVG checkout:

```sh
npm ci
npm run wasm:build
npm run wasm:node
npm -w @visioncortex/xsvg-viewer run build
npm -w @visioncortex/xsvg-compile run build
cargo build --release -p xsvg-cli
node scripts/font-parity/fetch.mjs /tmp/xsvg-fonts reports/font-parity-webkit.json
npm run check:font-parity -- /tmp/xsvg-fonts /tmp/xsvg-font-results.json reports/font-parity-webkit.json
```

The pinned run verifies the font hashes and checks each family's geometry and advance against its recorded baseline. To survey a new popularity snapshot, pass a count to the fetch script and omit the baseline from the check command. In that mode the check writes all results and exits nonzero if any family misses the edge or advance tolerances.
