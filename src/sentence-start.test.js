import { test } from "node:test";
import assert from "node:assert/strict";
import { capitalizesContinuation } from "./sentence-start.js";

const salutation = { start: 0, text: "Liebe Betriebsbegleiter," };
const body = { start: 26, text: "vielen Dank für die Unterstützung." };
const capital = { start: 0, end: 6, replacement: "Vielen" };

test("a paragraph after a salutation may start in lower case", () => {
  assert.equal(capitalizesContinuation(capital, body, salutation), true);
});

test("so may list items after a colon or semicolon", () => {
  const intro = { start: 0, text: "Die Präsentation enthält folgende TOPs:" };
  const item = { start: 40, text: "aktuelle Situation im Betrieb" };
  const fix = { start: 0, end: 8, replacement: "Aktuelle" };
  assert.equal(capitalizesContinuation(fix, item, intro), true);
  assert.equal(capitalizesContinuation(fix, item, { ...intro, text: intro.text.replace(":", ";") }), true);
});

test("after a finished sentence the capital stays", () => {
  assert.equal(capitalizesContinuation(capital, body, { start: 0, text: "Das ist gut.", }), false);
  assert.equal(capitalizesContinuation(capital, body, { start: 0, text: "Hallo zusammen" }), false);
});

test("the first paragraph, or one after unknown text, keeps the capital", () => {
  assert.equal(capitalizesContinuation(capital, body, undefined), false);
  assert.equal(capitalizesContinuation(capital, { ...body, start: 500 }, salutation), false);
});

test("only the capital at the paragraph start is affected", () => {
  assert.equal(capitalizesContinuation({ start: 7, end: 11, replacement: "Dank" }, body, salutation), false);
  assert.equal(capitalizesContinuation({ start: 0, end: 6, replacement: "Vielem" }, body, salutation), false);
});
