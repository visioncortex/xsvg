import type { Font } from "./index.js";
export function parseFont(bytes: Uint8Array, options?: {
  index?: number;
  variations?: Record<string, number>;
  /** Require real contours for this CSS style and set its weight, italic and slant coordinates. */
  style?: { weight: number; italic: boolean };
}): Font;
