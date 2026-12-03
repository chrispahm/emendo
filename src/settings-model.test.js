import { test } from "node:test";
import assert from "node:assert/strict";
import { baseUrlFor, createSaveQueue, detectOs, providerFor, listForSave, mergeWords, needsCacheReset, readableOn, textOnAccent, telemetryUrlToSave, validateField, updateMessage, versionLabel } from "./settings-model.js";

test("telemetry url stays null until edited", () => {
  assert.equal(telemetryUrlToSave(false, "x"), null);
  assert.equal(telemetryUrlToSave(true, ""), "");
  assert.equal(telemetryUrlToSave(true, "https://k@h/glitchtip/1"), "https://k@h/glitchtip/1");
  assert.equal(telemetryUrlToSave(false, "x", "https://k@h/glitchtip/2"), "https://k@h/glitchtip/2");
  assert.equal(telemetryUrlToSave(true, "  https://k@h/glitchtip/3  "), "https://k@h/glitchtip/3");
});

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

test("mergeWords keeps the typed lines and adds words that arrived meanwhile", () => {
  assert.deepEqual(mergeWords(["Thünen", "Pahm"], ["Plankl"]), ["Thünen", "Pahm", "Plankl"]);
  assert.deepEqual(mergeWords(["Thünen", "Plankl"], ["Plankl"]), ["Thünen", "Plankl"]);
  assert.deepEqual(mergeWords(["Thünen"], []), ["Thünen"]);
});

const saved = [
  { id: "correctness", name: "Correctness", color: "#e5484d", prompt: "Errors.", enabled: true },
  { id: "clarity", name: "Clarity", color: "#3e7bfa", prompt: "Hard text.", enabled: true },
];

test("listForSave keeps the saved version of an existing row that is being emptied", () => {
  const rows = [{ ...saved[0], prompt: "" }, saved[1]];
  const { items, incomplete } = listForSave(rows, saved);
  assert.deepEqual(items, saved);
  assert.deepEqual(incomplete, ["correctness"]);
});

test("listForSave leaves out new rows until complete and gives them a free id", () => {
  const half = { id: "", name: "Clarity", color: "#000000", prompt: "", enabled: true };
  assert.deepEqual(listForSave([...saved, half], saved).items.map((c) => c.id), ["correctness", "clarity"]);
  const full = { ...half, prompt: "Another." };
  // "clarity" is taken even while that row is being edited.
  const rows = [saved[0], { ...saved[1], prompt: "" }, full];
  assert.deepEqual(listForSave(rows, saved).items.map((c) => c.id), ["correctness", "clarity", "clarity-2"]);
  assert.deepEqual(listForSave([full], [], { reserved: ["clarity"] }).items.map((c) => c.id), ["clarity-2"]);
});

test("listForSave keeps one category switched on", () => {
  const rows = saved.map((c) => ({ ...c, enabled: false }));
  const { items, noneEnabled } = listForSave(rows, saved, { requireEnabled: true });
  assert.equal(noneEnabled, true);
  assert.deepEqual(items.map((c) => c.enabled), [true, true]);
  assert.equal(listForSave(rows, saved).noneEnabled, false);
});

test("readableOn darkens or lightens an accent until text in it is readable", () => {
  const contrast = (a, b) => {
    const l = (hex) => [1, 3, 5].map((i) => parseInt(hex.slice(i, i + 2), 16) / 255).map((c) => (c <= 0.04045 ? c / 12.92 : ((c + 0.055) / 1.055) ** 2.4)).reduce((sum, c, i) => sum + c * [0.2126, 0.7152, 0.0722][i], 0);
    const [x, y] = [l(a), l(b)].sort((m, n) => n - m);
    return (x + 0.05) / (y + 0.05);
  };
  for (const accent of ["#ffc600", "#8c8c8c", "#007aff", "#2f9e75"]) {
    assert.ok(contrast(readableOn(accent, "#ffffff"), "#ffffff") >= 4.5, accent);
    assert.ok(contrast(readableOn(accent, "#2a2a2c"), "#2a2a2c") >= 4.5, accent);
  }
  assert.equal(readableOn("#1a7f45", "#ffffff"), "#1a7f45"); // already readable: unchanged
});

test("listForSave reports which new row got which id", () => {
  const rows = [saved[0], { id: "", name: "Ton", color: "#000000", prompt: "Ton.", enabled: true }];
  assert.deepEqual(listForSave(rows, saved).assigned, [[1, "ton"]]);
});

test("providers fill in their base URL; a custom server keeps the one entered", () => {
  assert.equal(baseUrlFor("ollama", "http://localhost:8000/v1/"), "http://localhost:11434/v1/");
  assert.equal(baseUrlFor("custom", "http://localhost:11434/v1/"), "http://localhost:11434/v1/");
  assert.equal(providerFor("someday").id, "custom");
  assert.equal(providerFor(undefined).id, "custom");
  assert.equal(providerFor("openai").cloud, true);
});

test("versionLabel shows the version with the commit, and marks dev builds", () => {
  assert.equal(versionLabel({ version: "0.2.1", commit: "8e947d9", dev: false }), "0.2.1 (8e947d9)");
  assert.equal(versionLabel({ version: "0.2.1", commit: "8e947d9", dev: true }), "0.2.1 (8e947d9, dev)");
  assert.equal(versionLabel({ version: "0.2.1", commit: "", dev: false }), "0.2.1");
  assert.equal(versionLabel({ version: "0.2.1", commit: "", dev: true }), "0.2.1 (dev)");
  assert.equal(versionLabel(null), "");
});

test("updateMessage names the translation key and its parameters per result", () => {
  assert.deepEqual(updateMessage({ status: "none" }), { key: "general.update.none", params: {} });
  assert.deepEqual(updateMessage({ status: "updating", version: "0.2.2" }), { key: "general.update.updating", params: { version: "0.2.2" } });
  assert.deepEqual(updateMessage({ status: "dev" }), { key: "general.update.dev", params: {} });
  assert.deepEqual(updateMessage({ status: "failed" }), { key: "general.update.failed", params: {} });
  assert.deepEqual(updateMessage(undefined), { key: "general.update.failed", params: {} }, "anything else counts as failed");
});
