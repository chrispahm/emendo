import { test } from "node:test";
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { runInNewContext } from "node:vm";

test("the Firefox probe can request canvas runs drawn before it started", () => {
  const events = new Map();
  const frames = [];
  const messages = [];
  class Canvas {
    isConnected = true;
    dataset = {};
    width = 100;
    height = 100;
  }
  class Context {
    canvas = new Canvas();
    fillText() {}
    measureText() {
      return { width: 20, fontBoundingBoxAscent: 8, fontBoundingBoxDescent: 2 };
    }
    getTransform() {
      return { a: 1, b: 0, c: 0, d: 1, e: 0, f: 0 };
    }
  }
  const page = {
    HTMLCanvasElement: Canvas,
    CanvasRenderingContext2D: Context,
    requestAnimationFrame: (frame) => frames.push(frame),
    location: { origin: "https://docs.google.com" },
    window: {
      addEventListener: (type, handler) => events.set(type, handler),
      postMessage: (message) => messages.push(message),
    },
  };
  for (const script of ["geometry", "canvas-hook"]) {
    runInNewContext(readFileSync(new URL(`../src/${script}.js`, import.meta.url), "utf8"), page);
  }
  new Context().fillText("sample", 4, 12);
  frames.shift()();
  assert.equal(messages.length, 1);
  assert.equal(messages[0].runs[0].text, "sample");

  events.get("emendo-docs-probe-ready")();
  frames.shift()();
  assert.deepEqual(messages, [messages[0], messages[0]]);
});
