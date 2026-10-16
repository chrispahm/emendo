import { test } from "node:test";
import assert from "node:assert/strict";
import { detectOs, textOnAccent } from "./settings-model.js";

test("detectOs reads the user agent and honours the override", () => {
  assert.equal(detectOs("Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7) AppleWebKit/605.1.15"), "macos");
  assert.equal(detectOs("Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 Edg/120"), "windows");
  assert.equal(detectOs("Mozilla/5.0 (Macintosh)", "windows"), "windows");
  assert.equal(detectOs("Mozilla/5.0 (Windows NT 10.0)", "bogus"), "windows");
});

test("textOnAccent keeps text readable on light and dark accents", () => {
  assert.equal(textOnAccent("#007aff"), "#ffffff"); // macOS blue
  assert.equal(textOnAccent("#2f9e75"), "#ffffff"); // fallback green
  assert.equal(textOnAccent("#ffc600"), "#000000"); // macOS yellow
  assert.equal(textOnAccent("#8c8c8c"), "#ffffff"); // graphite, as macOS draws it
  assert.equal(textOnAccent("#a0a0a0"), "#000000"); // too pale for white
});
