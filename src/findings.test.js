// The settle of LanguageTool's findings (src/findings.js): the pure core of
// the checker's settleFindings, with no bridge, so the verdicts it reports
// can be tested in node.
import { test } from "node:test";
import assert from "node:assert/strict";
import { doubledWords, doublesWord, settleFindings } from "./findings.js";

const TEXT = "The results are good.";
const spanOf = (word) => ({ start: TEXT.indexOf(word), end: TEXT.indexOf(word) + word.length });
const finding = (word, over = {}) => ({
  ...spanOf(word),
  replacement: "result",
  rule: "TYPO_MULTI_CHAR",
  spelling: true,
  unverified: true,
  ...over,
});

test("onVerdicts reports rejected LanguageTool findings", () => {
  // Judged ok: true — the text is right as written, the model rejected the
  // finding — and one judged ok: false, which is kept.
  const rejectedFinding = finding("results");
  const keptFinding = finding("good", { replacement: "Gut", rule: "GERMAN_NAME" });
  const { issues, rejected } = settleFindings(TEXT, [rejectedFinding, keptFinding], [rejectedFinding, keptFinding], [
    { ok: true },
    { ok: false },
  ]);
  // Exactly one entry: the rejected finding's segment, rule and replacement
  // (the ones LanguageTool had).
  assert.equal(rejected.length, 1, "one entry per finding the model rejected");
  assert.deepEqual(rejected[0], {
    segment: TEXT,
    rule: "TYPO_MULTI_CHAR",
    original: "results",
    replacement: "result",
  });
  // The rejected finding is dropped; the kept one stays, judged.
  assert.deepEqual(issues.map(({ start, end }) => [start, end]), [
    [spanOf("good").start, spanOf("good").end],
  ]);
  assert.equal(issues[0].verdict, "kept", "the model judged it a real error");
  assert.equal(issues[0].unverified, undefined);
});

test("a kept finding without a verdict is unjudged, a waiting one stays pending", () => {
  const kept = finding("results");
  const waiting = finding("good", { replacement: "Gut" });
  // The verification failed: the judged finding is shown without a verdict.
  const { issues } = settleFindings(TEXT, [kept, waiting], [kept], []);
  assert.equal(issues[0].verdict, "unjudged", "no verdict: verification failed");
  assert.equal(issues[1].verdict, "pending", "still awaiting the model's verdict");
  assert.equal(issues[1].unverified, true, "it is judged again on the next round");
});

test("the model's correction replaces the finding's replacement only when it differs", () => {
  const judged = finding("results");
  const { issues } = settleFindings(TEXT, [judged], [judged], [{ ok: false, replacement: "Results" }]);
  assert.equal(issues[0].replacement, "Results", "the model's correction wins");
  assert.equal(issues[0].verdict, "kept");
  const again = finding("results");
  const { issues: unchanged } = settleFindings(TEXT, [again], [again], [{ ok: false, replacement: "results" }]);
  assert.equal(unchanged[0].replacement, "result", "a correction equal to the text keeps the finding's own");
});

test("a rejected finding without rule or replacement reports null for both", () => {
  const dropped = { ...spanOf("good"), unverified: true };
  const { rejected } = settleFindings(TEXT, [dropped], [dropped], [{ ok: true }]);
  assert.deepEqual(rejected, [{ segment: TEXT, rule: null, original: "good", replacement: null }]);
});

test("a suggestion that doubles a word is caught, a doubling already there is not", () => {
  // Telemetry, Windows: LanguageTool's MISSING_TO_BEFORE_A_VERB turned
  // "hope know" into "hope this" in front of "this".
  const text = "I hope know this fits.";
  assert.equal(doublesWord(text, { start: 2, end: 11, replacement: "hope this" }), true);
  assert.equal(doublesWord(text, { start: 7, end: 11, replacement: "this" }), true);
  assert.equal(doublesWord(text, { start: 7, end: 12, replacement: "" }), false, "deleting the stray word is fine");
  assert.equal(doublesWord("I hope know This fits.", { start: 7, end: 11, replacement: "this" }), true, "case does not matter");
  // At the end of the replacement, too.
  assert.equal(doublesWord("Wir haben das Ergebnis.", { start: 0, end: 3, replacement: "Wir haben" }), true);
  // Words that only start alike, and doublings the text already had.
  assert.equal(doublesWord("I hope know thistle.", { start: 7, end: 11, replacement: "this" }), false);
  assert.equal(doublesWord("Er had had eine Idee.", { start: 11, end: 15, replacement: "einen" }), false);
  assert.equal(doublesWord("Das ist das, das ich meine.", { start: 0, end: 3, replacement: "Dies" }), false);
  // Without a replacement nothing is applied.
  assert.equal(doublesWord(text, { start: 2, end: 6, replacement: null }), false);
});

test("doubledWords counts adjacent repeated words", () => {
  assert.equal(doubledWords("I hope this this fits."), 1);
  assert.equal(doubledWords("Das, das ist es."), 0);
  assert.equal(doubledWords("Er had had Zeit und und Geld."), 2);
  assert.equal(doubledWords("Die Diebe"), 0);
});
