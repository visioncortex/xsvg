/// <reference types="vite/client" />

// Provided by the inlineWasm plugin in vite.embed.config.ts (the single-file build):
// the wasm-pack `.wasm` as a base64 string.
declare module "virtual:xsvg-wasm" {
  const wasmBase64: string;
  export default wasmBase64;
}
