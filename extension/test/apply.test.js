import { test } from "node:test";
import assert from "node:assert/strict";
import "../src/apply.js";

const { canLocateRange, offsetPosition, pointOffset, matchesCaret, selectionBoxes, matchesSelection, selectionRange, shiftCaret } = globalThis.emendoDocsApply;
const run = (start, text, left, top) => ({
  start,
  text,
  rect: { left, top, width: text.length * 5, height: 10 },
  xs: Array.from({ length: text.length + 1 }, (_, index) => left + index * 5),
});

test("maps UTF-16 offsets to positions, using the selected side of a wrap", () => {
  const runs = [run(0, "a😀", 20, 10), run(3, "bc", 20, 25), run(6, "d", 20, 50)];
  assert.deepEqual(offsetPosition(runs, 3), { x: 20, y: 30 });
  assert.deepEqual(offsetPosition(runs, 3, "end"), { x: 35, y: 15 });
  assert.equal(offsetPosition(runs, 2), null);
  assert.equal(offsetPosition(runs, 8), null);
  assert.equal(offsetPosition([{ ...runs[0], rect: null }], 1), null);
});

test("maps a caret to the closest character boundary on its own line", () => {
  const runs = [run(0, "a😀", 20, 10), run(3, "bc", 20, 25)];
  assert.equal(pointOffset(runs, { x: 24, y: 15 }), 1);
  assert.equal(pointOffset(runs, { x: 24, y: 30 }), 4);
  assert.equal(pointOffset(runs, { x: 30, y: 15 }), null);
  assert.equal(pointOffset(runs, { x: 24, y: 21 }), null);
  assert.equal(pointOffset([{ ...runs[1], xs: [20, 22, 24] }], { x: 21, y: 30 }), null);
});

test("refuses ambiguous positions in bidirectional text or inside a grapheme", () => {
  assert.equal(canLocateRange("ä bc", 1, 3), false);
  assert.equal(canLocateRange("ä bc", 2, 4), true);
  assert.equal(canLocateRange("abc אב", 0, 3), false);
  assert.equal(canLocateRange("אב\nabc", 3, 5), true);
});

test("verifies the insertion caret on the intended line at a wrap", () => {
  const runs = [run(0, "a", 15, 10), run(1, "bc", 20, 25)];
  assert.equal(matchesCaret(runs, { x: 20, y: 15 }, 1), false);
  assert.equal(matchesCaret(runs, { x: 21.5, y: 30 }, 1), true);
  assert.equal(matchesCaret(runs, { x: 21.6, y: 30 }, 1), false);
});

test("builds one selection box per line across styled runs and a wrap", () => {
  const runs = [run(0, "abc", 20, 10), run(3, "de", 35, 10), run(6, "fgh", 20, 25)];
  const boxes = [
    { left: 25, right: 45, top: 10, height: 10, open: true },
    { left: 20, right: 30, top: 25, height: 10 },
  ];
  assert.deepEqual(selectionBoxes(runs, 1, 8), boxes);
  assert.deepEqual(selectionRange(runs, boxes), { start: 1, end: 8 });
  assert.equal(selectionBoxes([...runs, { ...run(9, "x", 20, 40), rect: null }], 1, 10), null);
});

test("checks all edges and lines, allowing rounding and joining pieces on one line", () => {
  const first = { left: 25, right: 45, top: 10, height: 10 };
  const second = { left: 20, right: 30, top: 25, height: 10 };
  const expected = [first, second];
  assert.equal(matchesSelection([second, { ...first, right: 35 }, { ...first, left: 35, right: 46 }], expected), true);
  assert.equal(matchesSelection([second, { ...first, right: 33 }, { ...first, left: 36 }], expected), false);
  assert.equal(matchesSelection([{ ...first, left: 23 }, second], expected), false);
  // Docs' selection is taller than the line box of the text (measured live:
  // 19.4 px against 17.6 px) but on the same line.
  assert.equal(matchesSelection([first, { ...second, top: 24.7, height: 12 }], expected), true);
  assert.equal(matchesSelection([first, { ...second, top: 31 }], expected), false);
  assert.equal(matchesSelection([first], expected), false);
  assert.equal(matchesSelection([first, second, { ...second, top: 40 }], expected), false);
});

test("reads a selection that covers the space at a wrap and the paragraph mark", () => {
  // Measured live in Docs (11 pt Arial): the lines end at 1560.6 and 1082.2,
  // the selection paints 4 px more at the wrap and 7.9 px for the mark.
  const runs = [run(0, "abcd", 1540.6, 241.9), run(5, "efgh", 960, 261.3), run(10, "ij", 1072.2, 280.7)];
  const selected = (right, top) => ({ left: 960, right, top, height: 19.4 });
  const wrap = [{ ...selected(1564.6, 241), left: 1545.6 }, selected(975, 260.4)];
  assert.deepEqual(selectionRange(runs, wrap), { start: 1, end: 8 });
  const paragraph = [{ ...selected(1564.6, 241), left: 1540.6 }, selected(984, 260.4), { ...selected(1090.1, 279.8), left: 1072.2 }];
  assert.deepEqual(selectionRange(runs, paragraph), { start: 0, end: 12 });
  // Before writing, the last line has to end at the text.
  assert.equal(matchesSelection(paragraph, selectionBoxes(runs, 0, 12)), false);
  assert.equal(matchesSelection(wrap, selectionBoxes(runs, 1, 8)), true);
  // Not further than a mark could reach, and not short of the text.
  assert.equal(selectionRange(runs, [{ ...selected(1100, 279.8), left: 1072.2 }]), null);
  assert.equal(selectionRange(runs, [{ ...selected(1564.6, 241), left: 1545.6 }, selected(984, 260.4), { ...selected(1079, 279.8), left: 1072.2 }]), null);
  assert.equal(matchesSelection([{ ...wrap[0], right: 1559 }, wrap[1]], selectionBoxes(runs, 1, 8)), false);
});

test("shifts a saved caret by the replacement length in UTF-16", () => {
  assert.equal(shiftCaret(null, 3, 5, 0), null);
  assert.equal(shiftCaret(2, 3, 5, 0), 2);
  assert.equal(shiftCaret(4, 3, 5, 3), 6);
  assert.equal(shiftCaret(5, 3, 5, 0), 3);
  assert.equal(shiftCaret(6, 3, 5, 0), 4);
  assert.equal(shiftCaret(6, 3, 3, "😀".length), 8);
});
