// Compare compiled, outlined XSVG with real SVG text painted by WebKit, using
// identical bytes, family, font size and baseline. No post-render alignment.
import assert from "node:assert/strict";
import fs from "node:fs/promises";
import os from "node:os";
import { execFileSync } from "node:child_process";
import path from "node:path";
import { fileURLToPath } from "node:url";
import { createHash } from "node:crypto";
import { build } from "vite";
import { PNG } from "pngjs";
import { compile } from "../../packages/xsvg-compile/dist/index.js";
import { parseFont } from "@visioncortex/xsvg-fonts/load";
const { webkit } = await import(process.env.PLAYWRIGHT_MODULE ?? "playwright");
const root = fileURLToPath(new URL("../../", import.meta.url));
const corpus = path.resolve(process.argv[2]);
const output = path.resolve(process.argv[3]);
const entries = JSON.parse(await fs.readFile(path.join(corpus, "manifest.json"), "utf8"));
assert.ok(entries.length >= 250 && new Set(entries.map((e) => e.family)).size === entries.length);
const scratch = await fs.mkdtemp(path.join(os.tmpdir(), "xsvg-parity-"));
const browser = await webkit.launch();
const results = [];
const size = 64,
  x = 96,
  baseline = 146,
  height = 224;
const minOverlap = 0.95,
  maxAdvanceDifference = 1,
  minEdgeCoverage = 0.99;
try {
  const entry = path.join(scratch, "viewer.mjs");
  await fs.writeFile(
    entry,
    "export {compileXsvg,initFromBytes,registerOutlineFont} from " +
      JSON.stringify(path.join(root, "packages/xsvg-viewer/dist/index.js")),
  );
  const [bundle] = await build({
    configFile: false,
    publicDir: false,
    logLevel: "error",
    build: {
      write: false,
      lib: { entry, formats: ["iife"], name: "viewer" },
      rollupOptions: { output: { inlineDynamicImports: true } },
    },
  });
  const wasm = await fs.readFile(path.join(root, "packages/xsvg-viewer/pkg/xsvg_wasm_bg.wasm"));
  const page = await browser.newPage({ viewport: { width: 4096, height: height * 6 }, deviceScaleFactor: 1 });
  await page.setContent(
    "<style>*{margin:0}svg{display:block;background:white;color:black}</style><main></main>",
  );
  await page.addScriptTag({ content: bundle.output.find((c) => c.type === "chunk").code });
  await page.evaluate(
    (b64) => viewer.initFromBytes(Uint8Array.from(atob(b64), (c) => c.charCodeAt(0))),
    wasm.toString("base64"),
  );
  for (const [i, entry] of entries.entries()) {
    const { family, weight, sample, sha256 } = entry;
    const bytes = await fs.readFile(path.join(corpus, sha256));
    assert.equal(createHash("sha256").update(bytes).digest("hex"), sha256);
    const dir = path.join(scratch, String(i));
    await fs.mkdir(dir);
    await fs.writeFile(path.join(dir, "font.ttf"), bytes);
    const alias = "Parity" + i;
    const source =
      '<svg xmlns="http://www.w3.org/2000/svg" xmlns:x="https://xsvg.visioncortex.org">' +
      '<text x:outline="true" x="' +
      x +
      '" y="' +
      baseline +
      '" font-family="' +
      alias +
      '" font-size="' +
      size +
      '">' +
      sample.replaceAll("&", "&amp;") +
      "</text></svg>";
    try {
      const font = parseFont(bytes);
      const missing = [...new Set([...sample])].filter((c) => !font.glyphForCodePoint(c.codePointAt(0)).id);
      assert.deepEqual(missing, [], "font lacks sample characters: " + missing.join(""));
      const advance = (font.layout(sample).advanceWidth * size) / font.unitsPerEm;
      const namedSource = source.replace(
        'font-family="' + alias + '"',
        'font-family="' + family.replaceAll("&", "&amp;").replaceAll('"', "&quot;") + '"',
      );
      const nodeSvg = compile(namedSource, { fontDir: dir });
      const nativeSvg = execFileSync(
        process.env.XSVG_CLI ?? path.join(root, "target/release/xsvg"),
        ["--fonts", dir, "-"],
        { input: namedSource, encoding: "utf8" },
      );
      const metrics = await page.evaluate(
        async ({ alias, source, sample, size, x, baseline, height, advance, nodeSvg, nativeSvg, b64 }) => {
          const url = URL.createObjectURL(new Blob([Uint8Array.from(atob(b64), (c) => c.charCodeAt(0))]));
          try {
            await viewer.registerOutlineFont(alias, url);
          } finally {
            URL.revokeObjectURL(url);
          }
          const face = [...document.fonts].find((f) => f.family === alias);
          if (face?.status !== "loaded") throw Error("reference font failed to load");
          const ns = "http://www.w3.org/2000/svg";
          const paths = (xml) =>
            [...new DOMParser().parseFromString(xml, "image/svg+xml").querySelectorAll("path")].map((p) =>
              p.getAttribute("d"),
            );
          const viewerPaths = paths(await viewer.compileXsvg(source));
          const hostAgreement = JSON.stringify(paths(nodeSvg)) === JSON.stringify(viewerPaths);
          const width = Math.ceil(advance + 2 * x + 96);
          const svg = document.createElementNS(ns, "svg");
          svg.setAttribute("viewBox", `0 0 ${width} ${3 * height}`);
          svg.setAttribute("width", String(width * 2));
          svg.setAttribute("height", String(height * 6));
          const live = document.createElementNS(ns, "text");
          for (const [name, value] of Object.entries({
            x,
            y: baseline,
            "font-family": alias,
            "font-size": size,
          }))
            live.setAttribute(name, String(value));
          live.textContent = sample;
          svg.append(live);
          for (const [row, contours] of [viewerPaths, paths(nativeSvg)].entries())
            for (const d of contours) {
              const p = document.createElementNS(ns, "path");
              p.setAttribute("d", d);
              p.setAttribute("transform", `translate(0 ${height * (row + 1)})`);
              svg.append(p);
            }
          document.querySelector("main").replaceChildren(svg);
          const ctx = document.createElement("canvas").getContext("2d");
          ctx.font = getComputedStyle(live).font;
          ctx.fontKerning = "normal";
          return {
            width: width * 2,
            browserAdvance: ctx.measureText(sample).width,
            svgTextLength: live.getComputedTextLength(),
            hostAgreement,
            outlined: viewerPaths.some(Boolean),
          };
        },
        {
          alias,
          source,
          sample,
          size,
          x,
          baseline,
          height,
          advance,
          nodeSvg,
          nativeSvg,
          b64: bytes.toString("base64"),
        },
      );
      const png = PNG.sync.read(await page.locator("svg").screenshot({ animations: "disabled" }));
      assert.equal(png.width, metrics.width);
      assert.equal(png.height, height * 6);
      const js = compareInk(png, 1),
        native = compareInk(png, 2);
      const delta = Math.abs(advance - metrics.browserAdvance);
      results.push({
        ...entry,
        hostAgreement: metrics.hostAgreement,
        outlined: metrics.outlined && js.ink > 0,
        js,
        native,
        advanceDifference: delta,
        svgTextLength: metrics.svgTextLength,
        strict: metrics.hostAgreement && js.iou >= minOverlap && delta <= maxAdvanceDifference,
        pass: metrics.hostAgreement && js.edgeCoverage >= minEdgeCoverage && delta <= maxAdvanceDifference,
      });
    } catch (e) {
      results.push({ ...entry, pass: false, error: String(e) });
    }
    if ((i + 1) % 50 === 0) console.log("Compared", i + 1, "families");
  }
  const report = {
    browser: "WebKit " + browser.version(),
    platform: process.platform,
    arch: process.arch,
    size,
    rasterScale: 2,
    minOverlap,
    minEdgeCoverage,
    maxAdvanceDifference,
    results,
  };
  await fs.writeFile(output, JSON.stringify(report, null, 2) + "\n");
  const failures = results.filter((r) => !r.pass);
  console.log(
    results.length - failures.length,
    "/",
    results.length,
    "passed;",
    failures.length,
    "outside tolerance.",
  );
  for (const r of failures)
    console.log(
      r.family,
      r.error ??
        `IoU=${r.js.iou.toFixed(4)}, width delta=${r.advanceDifference.toFixed(2)}, hosts agree=${r.hostAgreement}`,
    );
  if (process.argv[4]) {
    const prior = JSON.parse(await fs.readFile(process.argv[4], "utf8"));
    assert.equal(prior.browser, report.browser, "use the recorded WebKit version for baseline comparison");
    assert.equal(prior.platform, report.platform);
    assert.equal(prior.arch, report.arch);
    assert.deepEqual(
      results.map((r) => r.sha256),
      prior.results.map((r) => r.sha256),
      "font corpus changed",
    );
    for (const [i, r] of results.entries()) {
      const expected = prior.results[i];
      assert.ok(!r.error && r.hostAgreement, r.family + " failed to compile consistently");
      assert.ok(!expected.pass || r.pass, r.family + " newly outside tolerance");
      for (const host of ["js", "native"]) {
        assert.ok(
          r[host].iou >= expected[host].iou - 0.005,
          r.family + " " + host + " ink overlap regressed",
        );
        assert.ok(
          r[host].edgeCoverage >= expected[host].edgeCoverage - 0.002,
          r.family + " " + host + " contour coverage regressed",
        );
      }
      assert.ok(r.advanceDifference <= expected.advanceDifference + 0.1, r.family + " advance regressed");
    }
    console.log("No regressions against the pinned corpus.");
  } else if (failures.length) process.exitCode = 1;
} finally {
  await browser.close();
  await fs.rm(scratch, { recursive: true, force: true });
}

// Ink-weighted IoU keeps rasterizer differences visible. Also count binary ink
// agreement within one CSS pixel (two device pixels) in BOTH directions.
function compareInk(png, row) {
  const w = png.width,
    h = png.height / 3,
    n = w * h;
  const masks = [new Uint8Array(n), new Uint8Array(n)];
  let intersection = 0,
    union = 0,
    refInk = 0,
    outInk = 0;
  for (let i = 0; i < n; i++) {
    const a = i * 4,
      b = (i + n * row) * 4;
    const ink = (p) => 255 - Math.min(png.data[p], png.data[p + 1], png.data[p + 2]);
    const ref = ink(a),
      out = ink(b);
    intersection += Math.min(ref, out);
    union += Math.max(ref, out);
    if (ref >= 128) {
      masks[0][i] = 1;
      refInk++;
    }
    if (out >= 128) {
      masks[1][i] = 1;
      outInk++;
    }
    if (ref || out)
      assert.ok(
        i % w > 2 && i % w < w - 3 && i > w * 2 && i < n - 2 * w,
        "sample touches screenshot boundary",
      );
  }
  assert.ok(refInk, "blank native SVG reference");
  function matched(mask, other) {
    let count = 0;
    for (let i = 0; i < n; i++)
      if (mask[i]) {
        if (other[i]) {
          count++;
          continue;
        }
        search: for (let y = -2; y <= 2; y++)
          for (let x = -2; x <= 2; x++) {
            if (x * x + y * y <= 4 && other[i + y * w + x]) {
              count++;
              break search;
            }
          }
      }
    return count;
  }
  return {
    iou: intersection / union,
    ink: outInk,
    edgeCoverage: outInk
      ? Math.min(matched(masks[0], masks[1]) / refInk, matched(masks[1], masks[0]) / outInk)
      : 0,
  };
}
