// Fetch Google's ranked catalog and pin the font bytes used by the WebKit comparison.
// Usage: node fetch.mjs CACHE_DIRECTORY [COUNT | BASELINE.json]
import fs from "node:fs/promises";
import path from "node:path";
import { createHash } from "node:crypto";
const dir = path.resolve(process.argv[2]);
const arg = process.argv[3] ?? "260";
const baseline = /^\d+$/.test(arg) ? undefined : JSON.parse(await fs.readFile(arg, "utf8"));
const count = baseline ? baseline.results.length : Number(arg);
await fs.mkdir(dir, { recursive: true });
async function fetchBytes(url) {
  for (let attempt = 1; ; attempt++) {
    try {
      const r = await fetch(url, { signal: AbortSignal.timeout(45000) });
      if (!r.ok) throw Error(r.status + " " + url);
      return Buffer.from(await r.arrayBuffer());
    } catch (error) {
      if (attempt === 3) throw error;
      await new Promise((resolve) => setTimeout(resolve, 500 * attempt));
    }
  }
}
async function rankedFamilies() {
  const catalog = (await fetchBytes("https://fonts.google.com/metadata/fonts")).toString();
  return JSON.parse(catalog.slice(catalog.indexOf("{")))
    .familyMetadataList.sort((a, b) => a.popularity - b.popularity || (a.family < b.family ? -1 : 1))
    .slice(0, count);
}
const rows = baseline?.results ?? (await rankedFamilies());
const manifest = [];
let next = 0;
async function worker() {
  while (next < rows.length) {
    const index = next++;
    if (baseline) {
      const { family, popularity, weight, sample, url, sha256 } = rows[index];
      if (new URL(url).origin !== "https://fonts.gstatic.com") throw Error("Unexpected font origin");
      const bytes = await fetchBytes(url);
      if (createHash("sha256").update(bytes).digest("hex") !== sha256)
        throw Error("Font bytes changed: " + family);
      await fs.writeFile(path.join(dir, sha256), bytes);
      manifest[index] = { family, popularity, weight, sample, url, sha256 };
      continue;
    }
    const { family, popularity, fonts } = rows[index];
    const weights = Object.keys(fonts)
      .filter((x) => /^\d+$/.test(x))
      .map(Number);
    const weight = weights.sort((a, b) => Math.abs(a - 400) - Math.abs(b - 400) || a - b)[0];
    const sample = family === "Noto Color Emoji" ? "🐈" : "AV office Cat Care & Rescue 0123";
    const cssUrl = new URL("https://fonts.googleapis.com/css2");
    cssUrl.searchParams.set("family", family + ":wght@" + weight);
    const css = (await fetchBytes(cssUrl)).toString();
    const blocks = css.split("@font-face").filter((s) => s.includes("url("));
    const block =
      blocks.find((s) => /U\+0000-00FF/i.test(s)) ??
      blocks.find((s) => !s.includes("unicode-range")) ??
      blocks.find((s) => /1f408/i.test(s) || (family === "Noto Color Emoji" && s.includes("1f400"))) ??
      blocks.at(-1);
    const url = block?.match(/url\(([^)]+)\)/)?.[1];
    if (!url?.startsWith("https://fonts.gstatic.com/")) throw Error("Missing font URL for " + family);
    const bytes = await fetchBytes(url);
    const sha256 = createHash("sha256").update(bytes).digest("hex");
    await fs.writeFile(path.join(dir, sha256), bytes);
    manifest[index] = { family, popularity, weight, sample, url, sha256 };
  }
}
await Promise.all(Array.from({ length: 6 }, worker));
await fs.writeFile(path.join(dir, "manifest.json"), JSON.stringify(manifest, null, 2) + "\n");
console.log("Fetched", manifest.length, "ranked families");
