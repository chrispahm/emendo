// The local rules (src/quotes.js): German closing quotes, checked without a
// server.
import { test } from "node:test";
import assert from "node:assert/strict";
import { QUOTE_RULE, RULE_SOURCE, quoteIssues, withoutLocalQuotes } from "./quotes.js";

const spans = (text) => quoteIssues(text).map((issue) => [text.slice(issue.start, issue.end), issue.replacement]);

test("a German quote closed with a straight or English quote gets “", () => {
  // Screenshot 2 (Windows): LanguageTool misses this one, as the full stop
  // inside the quote ends its sentence.
  const title = 'Siehe „Die Landwirtschaft im Alpenraum. Entwicklungen seit 1980", S. 12.';
  assert.deepEqual(spans(title), [['"', "“"]]);
  assert.deepEqual(spans("Er sagte „Hallo” und ging."), [["”", "“"]]);
  const [issue] = quoteIssues(title);
  assert.equal(issue.start, title.indexOf('"'));
  assert.equal(issue.end, issue.start + 1);
  assert.equal(issue.original, '"');
  assert.equal(issue.category, "correctness");
  assert.equal(issue.source, RULE_SOURCE);
  assert.equal(issue.rule, QUOTE_RULE);
  assert.ok(issue.message);
});

test("every pair is checked on its own", () => {
  assert.deepEqual(spans('„Eins" und „Zwei“ und „Drei"'), [['"', "“"], ['"', "“"]]);
});

test("correct German quotes, English quotes and plain text are left alone", () => {
  assert.deepEqual(spans("Er sagte „Hallo“ und ging."), []);
  assert.deepEqual(spans('He said "hello" and “goodbye”.'), []);
  assert.deepEqual(spans("Kein Zitat hier."), []);
  // An opening quote without a closing one in the segment: nothing to fix.
  assert.deepEqual(spans("Er sagte „Hallo und ging."), []);
  // Two openings in a row: which one is wrong is not clear.
  assert.deepEqual(spans("„Eins „Zwei“"), []);
});

test("LanguageTool's fix of the same closing quote gives way to the local rule", () => {
  const text = 'Die Meldung „Service steht nicht zur Verfügung" ist eine Sackgasse.';
  const local = quoteIssues(text);
  const at = text.indexOf('"');
  const ltQuote = { start: at, end: at + 1, original: '"', replacement: "”", rule: "FALSCHES_ANFUEHRUNGSZEICHEN" };
  const ltSpelling = { start: 4, end: 11, original: "Meldung", replacement: "Meldungen", rule: "X" };
  assert.deepEqual(withoutLocalQuotes([ltQuote, ltSpelling], local), [ltSpelling]);
  // Without a local finding there, LanguageTool's quote fix stays.
  assert.deepEqual(withoutLocalQuotes([ltQuote], []), [ltQuote]);
  // A wider finding that only touches the quote is not a quote fix.
  const ltWide = { start: at - 10, end: at + 1, original: text.slice(at - 10, at + 1), replacement: "x" };
  assert.deepEqual(withoutLocalQuotes([ltWide], local), [ltWide]);
});
