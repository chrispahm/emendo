import { test } from "node:test";
import assert from "node:assert/strict";
import { canOfferExample, exampleReport, REASONS, ruleOffers, wrongEntry, wrongKey, wrongKeyOf } from "./wrong.js";

const SEGMENT = "Hallo Vera,\nwir sehen uns. Bis dann.";
const issue = (over = {}) => ({
  segmentText: SEGMENT,
  segmentStart: 0,
  start: 12,
  end: 15,
  replacement: "Wir",
  source: "llm",
  category: "correctness",
  ...over,
});

test("REASONS are the three fixed values", () => {
  assert.deepEqual([...REASONS], ["already_correct", "makes_it_wrong", "style"]);
});

test("wrongEntry_cuts_the_sentence", () => {
  const entry = wrongEntry(issue(), "2026-11-25T10:00:00Z");
  assert.ok(entry.sentence.includes("wir sehen uns."));
  assert.ok(!entry.sentence.includes("Bis dann"));
  assert.equal(entry.sentence.slice(entry.start, entry.end), "wir");
  assert.equal(entry.original, "wir");
  assert.equal(entry.replacement, "Wir");
  assert.equal(entry.reason, null);
  assert.equal(entry.source, "llm");
  assert.equal(entry.spelling, false);
  assert.equal(entry.at, "2026-11-25T10:00:00Z");
});

test("wrongEntry maps LanguageTool to lt and keeps rule and spelling", () => {
  const entry = wrongEntry(issue({ source: "languagetool", rule: "GERMAN_SPELLER_RULE", spelling: true }), "t");
  assert.equal(entry.source, "lt");
  assert.equal(entry.rule, "GERMAN_SPELLER_RULE");
  assert.equal(entry.spelling, true);
});

test("wrong entries and examples keep a local rule's source", () => {
  assert.equal(wrongEntry(issue({ source: "rule", rule: "EMENDO_DE_CLOSING_QUOTE" }), "t").source, "rule");
  assert.equal(exampleReport(issue({ source: "rule" }), null).source, "rule");
  assert.equal(exampleReport(issue({ source: "lt" }), null).source, "lt");
  assert.equal(exampleReport(issue(), null).source, "llm");
});

test("wrongKeyOf_is_stable", () => {
  const a = wrongKeyOf(SEGMENT, issue());
  assert.equal(wrongKeyOf(SEGMENT, issue()), a);
  assert.notEqual(wrongKeyOf(SEGMENT, issue({ replacement: "WIR" })), a);
  assert.equal(wrongKey(wrongEntry(issue(), "t")), a, "the stored entry gives the same key as the view issue");
});

test("wrongKeyOf_same_sentence_other_paragraph", () => {
  const one = "Erster Satz. Das passt so.";
  const two = "Anderer Anfang hier. Das passt so.";
  const at = (text) => ({ start: text.indexOf("passt"), end: text.indexOf("passt") + 5, replacement: "geht" });
  assert.equal(wrongKeyOf(one, at(one)), wrongKeyOf(two, at(two)));
});

test("canOfferExample", () => {
  assert.equal(canOfferExample({ url: "https://k@h/1", extended: false }), true);
  assert.equal(canOfferExample({ url: "", extended: false }), false);
  assert.equal(canOfferExample({ url: "  ", extended: false }), false);
  assert.equal(canOfferExample({ url: null, extended: false }), false);
  assert.equal(canOfferExample({ url: "https://k@h/1", extended: true }), false);
});

test("ruleOffers_counts_distinct_sentences_and_skips_spelling", () => {
  const lt = (sentence, over = {}) => ({ sentence, start: 0, end: 1, original: "a", replacement: "b", source: "lt", rule: "COMMA_RULE", spelling: false, ...over });
  assert.deepEqual(ruleOffers([lt("Eins."), lt("Zwei."), lt("Drei.")], []), [{ rule: "COMMA_RULE", count: 3 }]);
  assert.deepEqual(ruleOffers([lt("Eins."), lt("Eins.", { start: 2, end: 3 }), lt("Drei.")], []), []);
  const speller = (s) => lt(s, { rule: "GERMAN_SPELLER_RULE", spelling: true });
  assert.deepEqual(ruleOffers([speller("Eins."), speller("Zwei."), speller("Drei.")], []), []);
  assert.deepEqual(ruleOffers([lt("Eins."), lt("Zwei."), lt("Drei.")], ["COMMA_RULE"]), []);
  assert.deepEqual(ruleOffers([lt("Eins.", { source: "llm" }), lt("Zwei.", { source: "llm" }), lt("Drei.", { source: "llm" })], []), []);
});

test("exampleReport_has_only_the_report_fields", () => {
  const report = exampleReport(issue({ rule: "X" }), "style");
  assert.deepEqual(Object.keys(report).sort(), ["category", "original", "reason", "replacement", "rule", "segment", "source"]);
  assert.equal(report.segment, SEGMENT);
  assert.equal(report.original, "wir");
  assert.equal(report.reason, "style");
});

test("wrongEntry keeps the whole original of a suggestion across a sentence break", () => {
  const segmentText = "Die Daten liegen vor. Und wir werten sie aus.";
  const start = segmentText.indexOf("vor. Und");
  const viewIssue = { segmentText, start, end: start + "vor. Und".length, replacement: "vor, und", source: "llm" };
  const entry = wrongEntry(viewIssue, "t");
  assert.equal(entry.original, "vor. Und", "the model must see the pair the user rejected");
  assert.equal(wrongKey(entry), wrongKeyOf(segmentText, viewIssue), "the key is unchanged");
});
