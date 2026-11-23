import { test } from "node:test";
import assert from "node:assert/strict";
import { formatShortcut, recordShortcut } from "./shortcut.js";

const press = (code, key, mods = {}) => ({ code, key, ctrlKey: false, altKey: false, shiftKey: false, metaKey: false, ...mods });

test("modifiers alone keep the recorder listening", () => {
  assert.equal(recordShortcut(press("ControlLeft", "Control", { ctrlKey: true }), "macos"), null);
  assert.equal(recordShortcut(press("AltRight", "Alt", { altKey: true, ctrlKey: true }), "windows"), null);
});

test("macOS: ⌃⌥E records the physical key and its label", () => {
  // ⌥E types € on a German Mac: the label comes from the code.
  assert.deepEqual(recordShortcut(press("KeyE", "€", { ctrlKey: true, altKey: true }), "macos"), { keys: "Control+Alt+KeyE", key: "E" });
  // A German keyboard's Z sits where KeyY is.
  assert.deepEqual(recordShortcut(press("KeyY", "z", { metaKey: true, shiftKey: true }), "macos"), { keys: "Shift+Super+KeyY", key: "Z" });
});

test("combinations that would get in the way of typing are refused", () => {
  assert.deepEqual(recordShortcut(press("KeyE", "€", { altKey: true }), "macos"), { error: "shortcut.error.modifier.macos" });
  assert.deepEqual(recordShortcut(press("KeyE", "E", { shiftKey: true }), "windows"), { error: "shortcut.error.modifier.windows" });
  assert.deepEqual(recordShortcut(press("KeyE", "€", { ctrlKey: true, altKey: true }), "windows"), { error: "shortcut.error.altgr" });
  assert.deepEqual(recordShortcut(press("Escape", "Escape", { ctrlKey: true }), "windows"), { error: "shortcut.error.key" });
});

test("Windows: Ctrl+Alt+Shift+E and an F-key alone are fine", () => {
  assert.deepEqual(recordShortcut(press("KeyE", "E", { ctrlKey: true, altKey: true, shiftKey: true }), "windows"), { keys: "Control+Alt+Shift+KeyE", key: "E" });
  assert.deepEqual(recordShortcut(press("F9", "F9"), "windows"), { keys: "F9", key: "F9" });
});

test("shortcuts read the way each OS writes them", () => {
  const names = { ctrl: "Strg", alt: "Alt", shift: "Umschalt", win: "Win", space: "Leertaste" };
  assert.equal(formatShortcut({ keys: "Control+Alt+KeyE", key: "E" }, "macos"), "⌃⌥E");
  assert.equal(formatShortcut({ keys: "Control+Alt+Shift+KeyE", key: "E" }, "windows", names), "Strg+Alt+Umschalt+E");
  assert.equal(formatShortcut({ keys: "Shift+Super+KeyY", key: "Z" }, "macos"), "⇧⌘Z");
  assert.equal(formatShortcut({ keys: "Control+Space", key: "" }, "windows", names), "Strg+Leertaste");
  assert.equal(formatShortcut({ keys: "", key: "" }, "macos"), "");
});
