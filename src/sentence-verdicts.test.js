import { test } from "node:test";
import assert from "node:assert/strict";
import { anchor, createVerdicts, splitSentences } from "./sentence-verdicts.js";
import { rewrittenSegments } from "./segments.js";

const keyOf = (text) => `k:${text}`;
const spanOf = (text, part, replacement, category) => {
  const start = text.indexOf(part);
  return { start, end: start + part.length, replacement, category };
};

const first = "Der Bericht wurde von uns erstellt.";
const second = "Es ist im Rahmen der Durchführung der Maßnahme zu einer Verzögerung gekommen.";
const paragraph = `${first} ${second}`;
const typo = `${first.replace("Bericht", "Berricht")} ${second}`;

test("sentences are split without their trailing space", () => {
  const sentences = splitSentences(paragraph);
  assert.deepEqual(sentences.map((s) => paragraph.slice(s.start, s.end)), [first, second]);
  assert.deepEqual(splitSentences("  Nur ein Satz  "), [{ start: 2, end: 14 }]);
});

test("the first answer for a paragraph is shown as it is", () => {
  const verdicts = createVerdicts({ keyOf });
  const clarity = spanOf(paragraph, "im Rahmen der Durchführung der Maßnahme", "bei der Maßnahme", "clarity");
  const { issues, dropped } = verdicts.stabilize(paragraph, [clarity]);
  assert.deepEqual(issues, [clarity]);
  assert.equal(dropped, 0);
});

test("an unchanged sentence gets no new clarity suggestions", () => {
  const verdicts = createVerdicts({ keyOf });
  verdicts.stabilize(paragraph, []);
  const fix = spanOf(typo, "Berricht", "Bericht", "correctness");
  const clarity = spanOf(typo, "im Rahmen der Durchführung der Maßnahme", "bei der Maßnahme", "clarity");
  const { issues, dropped } = verdicts.stabilize(typo, [fix, clarity]);
  assert.deepEqual(issues, [fix]);
  assert.equal(dropped, 1);
});

test("the edited sentence is judged anew", () => {
  const verdicts = createVerdicts({ keyOf });
  verdicts.stabilize(paragraph, []);
  const passive = spanOf(typo, "Der Berricht wurde von uns erstellt", "Wir haben den Bericht erstellt", "clarity");
  assert.deepEqual(verdicts.stabilize(typo, [passive]).issues, [passive]);
});

test("new correctness findings in an unchanged sentence still show", () => {
  const verdicts = createVerdicts({ keyOf });
  verdicts.stabilize(paragraph, []);
  const grammar = spanOf(typo, "zu einer Verzögerung gekommen", "zu Verzögerungen gekommen", "correctness");
  assert.deepEqual(verdicts.stabilize(typo, [grammar]).issues, [grammar]);
});

test("new style findings in an unchanged sentence still show: tone depends on the other sentences", () => {
  const verdicts = createVerdicts({ keyOf });
  const before = "wir möchten dich gern einbeziehen. Die Oberfläche kennst du schon.";
  verdicts.stabilize(before, []);
  const after = "wir möchten Sie gern einbeziehen. Die Oberfläche kennst du schon.";
  const address = spanOf(after, "kennst du", "kennen Sie", "style");
  assert.deepEqual(verdicts.stabilize(after, [address]).issues, [address]);
});

test("an unchanged sentence keeps its earlier suggestion, even if the model drops or rewords it", () => {
  const verdicts = createVerdicts({ keyOf });
  verdicts.stabilize(paragraph, [spanOf(paragraph, "im Rahmen der Durchführung der Maßnahme", "bei der Maßnahme", "clarity")]);
  const reworded = spanOf(typo, "im Rahmen der Durchführung", "bei der Durchführung", "clarity");
  const expected = spanOf(typo, "im Rahmen der Durchführung der Maßnahme", "bei der Maßnahme", "clarity");
  assert.deepEqual(verdicts.stabilize(typo, []).issues, [expected]);
  assert.deepEqual(verdicts.stabilize(typo, [reworded]).issues, [expected]);
});

test("unchanged sentences are recognized in another paragraph layout", () => {
  const verdicts = createVerdicts({ keyOf });
  verdicts.stabilize(paragraph, []);
  const moved = `Vorweg ein neuer Satz. ${second}`;
  const clarity = spanOf(moved, "im Rahmen der Durchführung der Maßnahme", "bei der Maßnahme", "clarity");
  assert.deepEqual(verdicts.stabilize(moved, [clarity]).issues, []);
});

test("a suggestion spanning a changed sentence is judged anew", () => {
  const verdicts = createVerdicts({ keyOf });
  verdicts.stabilize(paragraph, []);
  const merge = { start: 0, end: typo.length, replacement: "Unser Bericht hat sich verzögert.", category: "clarity" };
  assert.deepEqual(verdicts.stabilize(typo, [merge]).issues, [merge]);
});

test("a suggestion spanning two sentences comes back only while both are unchanged", () => {
  const verdicts = createVerdicts({ keyOf });
  const merge = { start: 0, end: paragraph.length, replacement: "Unser Bericht hat sich verzögert.", category: "clarity" };
  verdicts.stabilize(paragraph, [merge]);
  const longer = `${paragraph} Ein dritter Satz.`;
  assert.deepEqual(verdicts.stabilize(longer, []).issues, [merge]);
  assert.deepEqual(verdicts.stabilize(typo, []).issues, []);
});

test("previews of a running check do not change what is remembered", () => {
  const verdicts = createVerdicts({ keyOf });
  const clarity = spanOf(paragraph, "im Rahmen der Durchführung der Maßnahme", "bei der Maßnahme", "clarity");
  assert.deepEqual(verdicts.stabilize(paragraph, [clarity], { store: false }).issues, [clarity]);
  assert.deepEqual(verdicts.stabilize(typo, []).issues, []);
});

test("remembered verdicts survive a restart", () => {
  const verdicts = createVerdicts({ keyOf });
  verdicts.stabilize(paragraph, []);
  const restarted = createVerdicts({ keyOf });
  restarted.load(verdicts.entries());
  const clarity = spanOf(typo, "im Rahmen der Durchführung der Maßnahme", "bei der Maßnahme", "clarity");
  assert.deepEqual(restarted.stabilize(typo, [clarity]).issues, []);
});

test("a suggestion is anchored to its sentence", () => {
  const issue = spanOf(paragraph, "Verzögerung", "Verspätung", "style");
  const { sentence, start, end } = anchor(paragraph, issue);
  assert.equal(sentence, second);
  assert.equal(second.slice(start, end), "Verzögerung");
});

test("an accepted sentence is not judged again, whatever the category", () => {
  const verdicts = createVerdicts({ keyOf });
  const accepted = "Die Prüfung ist nicht erfolgt, obwohl alles bereit war.";
  verdicts.accept(accepted);
  const text = `${first} ${accepted}`;
  const clarity = spanOf(text, "nicht erfolgt", "unterblieben", "clarity");
  const style = spanOf(text, "obwohl", "dennoch", "style");
  const correctness = spanOf(text, "alles", "allem", "correctness");
  const other = spanOf(text, "von uns", "durch uns", "clarity");
  const { issues } = verdicts.stabilize(text, [clarity, style, correctness, other]);
  assert.deepEqual(issues, [other]);
});

test("accepting only touches the sentences around the given ranges", () => {
  const verdicts = createVerdicts({ keyOf });
  verdicts.accept(paragraph, [{ start: 0, end: 5 }]);
  const clarity = spanOf(paragraph, "im Rahmen der Durchführung der Maßnahme", "bei der Maßnahme", "clarity");
  const { issues } = verdicts.stabilize(paragraph, [clarity]);
  assert.deepEqual(issues, [clarity]);
});

test("an accepted sentence stays accepted after its paragraph was checked again", () => {
  const verdicts = createVerdicts({ keyOf });
  verdicts.accept(first);
  verdicts.stabilize(paragraph, []);
  const clarity = spanOf(paragraph, "von uns", "durch uns", "clarity");
  assert.deepEqual(verdicts.stabilize(paragraph, [clarity]).issues, []);
});

test("accepted marks survive persisting", () => {
  const verdicts = createVerdicts({ keyOf });
  verdicts.accept(first);
  const loaded = createVerdicts({ keyOf });
  loaded.load(JSON.parse(JSON.stringify(verdicts.entries())));
  const clarity = spanOf(first, "von uns", "durch uns", "clarity");
  assert.deepEqual(loaded.stabilize(first, [clarity]).issues, []);
});

test("a rewrite of part of a sentence locks the sentence it ends up in", () => {
  // The user rewrote only the middle of a sentence: the rewrite itself is no
  // sentence, the field's sentence is the one to lock.
  const verdicts = createVerdicts({ keyOf });
  const old = "im Rahmen der Durchführung der Maßnahme";
  const rewritten = "bei der Maßnahme";
  const at = second.indexOf(old);
  const region = paragraph;
  const regionAt = first.length + 1 + at;
  for (const { text, range } of rewrittenSegments(region, regionAt, old.length, rewritten)) verdicts.accept(text, [range]);
  const text = paragraph.replace(old, rewritten);
  const correctness = spanOf(text, "Verzögerung", "Verzögerungen", "correctness");
  const untouched = spanOf(text, "von uns", "durch uns", "clarity");
  assert.deepEqual(verdicts.stabilize(text, [untouched, correctness]).issues, [untouched]);
});

test("a recheck forgets the verdicts of a text, accepted marks included", () => {
  const verdicts = createVerdicts({ keyOf });
  verdicts.accept(paragraph);
  verdicts.forget(paragraph);
  const correctness = spanOf(paragraph, "von uns", "durch uns", "correctness");
  const clarity = spanOf(paragraph, "im Rahmen der Durchführung der Maßnahme", "bei der Maßnahme", "clarity");
  assert.deepEqual(verdicts.stabilize(paragraph, [correctness, clarity]).issues, [correctness, clarity]);
});
