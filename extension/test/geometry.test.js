// The geometry of text drawn on Google Docs' canvases (extension/src/geometry.js):
// from a fillText call to a box in canvas pixels, and from there to the screen.
import { test } from "node:test";
import assert from "node:assert/strict";
import "../src/geometry.js";

const { textBox, boxOf, overlaps, toViewport } = globalThis.emendoDocsGeometry;
const IDENTITY = { a: 1, b: 0, c: 0, d: 1, e: 0, f: 0 };
const RUN = { x: 100, y: 50, width: 40, ascent: 12, descent: 4 };

test("textBox puts a left-aligned run from its x and around its baseline", () => {
  assert.deepEqual(textBox(RUN, IDENTITY), { left: 100, top: 38, width: 40, height: 16 });
});

test("textBox follows textAlign and direction", () => {
  assert.equal(textBox({ ...RUN, align: "center" }, IDENTITY).left, 80);
  assert.equal(textBox({ ...RUN, align: "right" }, IDENTITY).left, 60);
  assert.equal(textBox({ ...RUN, align: "end" }, IDENTITY).left, 60);
  assert.equal(textBox({ ...RUN, align: "start", direction: "rtl" }, IDENTITY).left, 60);
  assert.equal(textBox({ ...RUN, align: "end", direction: "rtl" }, IDENTITY).left, 100);
});

test("textBox applies the context's transform (Docs scales by devicePixelRatio and translates per tile)", () => {
  const matrix = { a: 2, b: 0, c: 0, d: 2, e: 10, f: 20 };
  assert.deepEqual(textBox(RUN, matrix), { left: 210, top: 96, width: 80, height: 32 });
});

test("boxOf of a mirrored matrix still has a positive size", () => {
  const flipped = { a: -1, b: 0, c: 0, d: 1, e: 200, f: 0 };
  assert.deepEqual(boxOf(flipped, 10, 0, 30, 5), { left: 160, top: 0, width: 30, height: 5 });
});

test("overlaps ignores neighbours that only touch within the inset", () => {
  const word = { left: 0, top: 0, width: 50, height: 16 };
  const next = { left: 49.5, top: 0, width: 30, height: 16 };
  assert.equal(overlaps(word, next), true);
  assert.equal(overlaps(word, next, 1), false);
  assert.equal(overlaps(word, { left: 10, top: 0, width: 30, height: 16 }, 1), true);
  assert.equal(overlaps(word, { left: 0, top: 30, width: 50, height: 16 }, 1), false);
});

test("toViewport scales canvas pixels to the canvas's CSS box", () => {
  const canvasRect = { left: 300, top: 120, width: 800, height: 400 };
  const box = { left: 200, top: 100, width: 80, height: 32 };
  assert.deepEqual(toViewport(box, canvasRect, 1600, 800), { left: 400, top: 170, width: 40, height: 16 });
});
