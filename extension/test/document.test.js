import { test } from "node:test";
import assert from "node:assert/strict";
import "../src/document.js";

const { buildDocument, charPositions, paragraphsFromLines } = globalThis.emendoDocsDocument;
const run = (text, top, left = 0) => ({
  text,
  rect: { top, left, width: text.length * 5, height: 10 },
  xs: Array.from({ length: text.length + 1 }, (_, i) => left + i * 5),
});

test("joins styled runs and wrapped lines, preserving blank paragraphs and UTF-16 offsets", () => {
  const first = run("😀", 10);
  const bold = run("Hello", 12, 10);
  const wrapped = run("world", 22);
  const last = run("Bye", 60);
  assert.deepEqual(buildDocument([[first, bold, wrapped], [], [last], []]), {
    text: "😀Hello world\n\nBye\n",
    runs: [
      { start: 0, ...first },
      { start: 2, ...bold },
      { start: 8, ...wrapped },
      { start: 15, ...last },
    ],
  });
});

test("adds no wrap space beside whitespace or after a hyphen", () => {
  const paragraph = [run("a-", 0), run("b ", 12), run("c", 24), run(" d", 36)];
  assert.equal(buildDocument([paragraph]).text, "a-b c d");
  assert.deepEqual(buildDocument([[], []]), { text: "\n", runs: [] });
});

test("scales prefix widths to the run box and keeps UTF-16 positions", () => {
  const widths = { "\ud83d": 3, "😀": 8, "😀i": 10 };
  assert.deepEqual(charPositions("😀i", 100, 20, (prefix) => widths[prefix]), [100, 106, 116, 120]);
});

test("spreads zero-width measurements evenly and handles empty runs", () => {
  assert.deepEqual(charPositions("abc", 10, 9, () => 0), [10, 13, 16, 19]);
  assert.deepEqual(charPositions("", 10, 0, () => 0), [10]);
});

test("groups canvas runs into ordered lines and splits at larger line gaps", () => {
  const left = run("a", 11, 0);
  const right = run("b", 10, 5);
  const next = run("c", 25);
  const later = run("d", 41);
  assert.deepEqual(paragraphsFromLines([later, next, right, left]), [[left, right, next], [later]]);
  assert.deepEqual(paragraphsFromLines([]), []);
});
