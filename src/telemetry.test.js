import { test } from "node:test";
import assert from "node:assert/strict";
import { classOf, sanitizeError } from "./telemetry-core.js";

test("sanitizeError drops the message", () => {
  const report = sanitizeError(new Error("Geheimer Satz"));
  assert.doesNotMatch(JSON.stringify(report), /Geheimer/);
  assert.equal(report.name, "Error");
  assert.ok(report.frames.length >= 1, "the frames are kept");
});

test("classOf maps known failures", () => {
  assert.equal(classOf("request timed out"), "timeout");
  assert.equal(classOf("Connection refused"), "connect");
  assert.equal(classOf("JSON parse error"), "json");
  assert.equal(classOf("json"), "json");
  assert.equal(classOf(new Error("request timed out")), "timeout");
  assert.equal(classOf("x"), "other");
});

test("frames keep the position without origin and query string", () => {
  const error = new Error("boom");
  error.stack = [
    "Error: boom",
    "    at work (tauri://localhost/src/overlay.js:12:34)",
    "    at wait (http://127.0.0.1:1420/src/bridge.js:3:7?v=9)",
    "    at main (file:///opt/app/main.js:1:1)",
    "    at <anonymous>:5:6",
    "    at something without a position",
  ].join("\n");
  const { name, frames } = sanitizeError(error);
  assert.equal(name, "Error");
  assert.deepEqual(frames, ["/src/overlay.js:12:34", "/src/bridge.js:3:7", "/opt/app/main.js:1:1", "<anonymous>:5:6"]);
});

test("WebKit stacks have no message line: every line is a frame", () => {
  const error = new Error("boom");
  error.stack = [
    "fitExpandedCard@tauri://localhost/assets/index-abc.js:12:345",
    "async*initOverlay@tauri://localhost/assets/index-abc.js:99:1",
    "@tauri://localhost/assets/index-abc.js:1:2",
  ].join("\n");
  const { name, frames } = sanitizeError(error);
  assert.equal(name, "Error");
  assert.deepEqual(frames, ["/assets/index-abc.js:12:345", "/assets/index-abc.js:99:1", "/assets/index-abc.js:1:2"]);
});

test("a message that looks like a position is not read into the frames", () => {
  const report = sanitizeError(new Error("see x.js:1:2 Geheimer"));
  assert.equal(report.name, "Error");
  assert.doesNotMatch(JSON.stringify(report), /Geheimer/);
  assert.doesNotMatch(JSON.stringify(report), /x\.js:1:2/);
});

test("frames are capped at twenty", () => {
  const error = new Error("boom");
  const lines = ["Error: boom"];
  for (let i = 1; i <= 25; i += 1) lines.push(`    at step${i} (http://localhost:1420/src/a.js:${i}:1)`);
  error.stack = lines.join("\n");
  const { frames } = sanitizeError(error);
  assert.equal(frames.length, 20, "at most 20 frames");
  assert.equal(frames[0], "/src/a.js:1:1");
  assert.equal(frames[19], "/src/a.js:20:1");
});

test("non-Error reasons become unknown without frames and without their value", () => {
  assert.deepEqual(sanitizeError("Geheimer Satz"), { name: "unknown", frames: [] });
  assert.deepEqual(sanitizeError(undefined), { name: "unknown", frames: [] });
  assert.deepEqual(sanitizeError(null), { name: "unknown", frames: [] });
  const object = sanitizeError({ detail: "Geheimer Satz" });
  assert.equal(object.name, "object", "the value's type names it");
  assert.doesNotMatch(JSON.stringify(object), /Geheimer/);
  assert.doesNotThrow(() => sanitizeError(Symbol("s")));
});
