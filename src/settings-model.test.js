import { test } from "node:test";
import assert from "node:assert/strict";
import { createSaveQueue, detectOs, needsCacheReset, textOnAccent, validateField } from "./settings-model.js";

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

test("validateField accepts good values and rejects bad ones", () => {
  assert.equal(validateField("base_url", "http://localhost:8000/v1/"), null);
  assert.deepEqual(validateField("base_url", "localhost:8000"), { key: "validation.url" });
  assert.deepEqual(validateField("base_url", "ftp://host/"), { key: "validation.url" });
  assert.deepEqual(validateField("base_url", ""), { key: "validation.url" });
  assert.equal(validateField("languagetool_url", ""), null);
  assert.deepEqual(validateField("languagetool_url", "host:8010"), { key: "validation.url" });
  assert.deepEqual(validateField("debounce_ms", "150"), { key: "validation.range", params: { min: 200, max: 2000 } });
  assert.deepEqual(validateField("debounce_ms", "450.5"), { key: "validation.range", params: { min: 200, max: 2000 } });
  assert.equal(validateField("debounce_ms", "450"), null);
  assert.equal(validateField("temperature", "0.3"), null);
  assert.deepEqual(validateField("temperature", "1.5"), { key: "validation.range", params: { min: 0, max: 1 } });
  assert.deepEqual(validateField("temperature", ""), { key: "validation.range", params: { min: 0, max: 1 } });
  assert.equal(validateField("model", "anything"), null);
});

test("save queue runs one save at a time and drops superseded configs", async () => {
  const calls = [];
  let release;
  const save = (config) => {
    calls.push(config);
    return new Promise((resolve) => (release = () => resolve(config)));
  };
  const queue = createSaveQueue(save);
  const a = queue.push("a");
  const b = queue.push("b");
  const c = queue.push("c");
  assert.deepEqual(calls, ["a"]);
  release();
  assert.equal(await a, "a");
  await new Promise((resolve) => setTimeout(resolve));
  assert.deepEqual(calls, ["a", "c"]);
  release();
  assert.equal(await b, "c");
  assert.equal(await c, "c");
});

test("save queue passes a failed save to its caller and keeps going", async () => {
  const queue = createSaveQueue(async (config) => {
    if (config === "bad") throw new Error("disk full");
    return config;
  });
  await assert.rejects(queue.push("bad"), /disk full/);
  assert.equal(await queue.push("good"), "good");
});

test("cache is reset only when a fingerprint changed", () => {
  const f = { prompt: "p1", languagetool: "l1" };
  assert.equal(needsCacheReset(f, { ...f }), false);
  assert.equal(needsCacheReset(f, { ...f, prompt: "p2" }), true);
  assert.equal(needsCacheReset(f, { ...f, languagetool: "l2" }), true);
});
