// Inline the private @visioncortex/xsvg-fonts workspace package into dist/.
//
// tsc compiles file by file and keeps every import as written, so the compiled
// output would import @visioncortex/xsvg-fonts, a package that is never
// published. This copies its files to dist/xsvg-fonts/ and points the compiled
// .js and .d.ts imports at the copy; at runtime the package then needs only
// fontkit, its own dependency. Run after tsc (the build script does).

import { copyFileSync, mkdirSync, readFileSync, readdirSync, writeFileSync } from "node:fs";

const shared = new URL("../../xsvg-fonts/", import.meta.url);
const dist = new URL("../dist/", import.meta.url);
const copy = new URL("xsvg-fonts/", dist);

mkdirSync(copy, { recursive: true });
for (const f of ["index.js", "index.d.ts", "load.js", "load.d.ts"]) {
  copyFileSync(new URL(f, shared), new URL(f, copy));
}

const left = [];
for (const f of readdirSync(dist)) {
  if (!/\.(js|d\.ts)$/.test(f)) continue;
  const path = new URL(f, dist);
  const before = readFileSync(path, "utf8");
  const after = before
    .replace(/(["'])@visioncortex\/xsvg-fonts\/load\1/g, "$1./xsvg-fonts/load.js$1")
    .replace(/(["'])@visioncortex\/xsvg-fonts\1/g, "$1./xsvg-fonts/index.js$1");
  if (after !== before) writeFileSync(path, after);
  if (after.includes("@visioncortex/xsvg-fonts")) left.push(f);
}
if (left.length) {
  console.error(`inline-fonts: still importing @visioncortex/xsvg-fonts: ${left.join(", ")}`);
  process.exit(1);
}
console.log("inline-fonts: @visioncortex/xsvg-fonts inlined into dist/xsvg-fonts/");
