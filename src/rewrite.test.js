import { test } from "node:test";
import assert from "node:assert/strict";
import { identityOf, outcomeIssue } from "./outcomes.js";
import { COMPOSE_MARKER, applyEdits, composeContext, composeText, defaultTarget, fillLanguage, fixPlan, improveSelection, improveTarget, isRewritable, matchLineBreaks, rewriteOutcome, wordDiff } from "./rewrite.js";

const TEXT = "Ich habe das gestern gemacht weil ich zeit hatte. Das Ergebniss war gut.";
const issue = (start, end, replacement, extra = {}) => ({ segmentStart: 100, segmentText: TEXT, start, end, replacement, ...extra });

test("improve applies the suggestions inside the selection only", () => {
  const issues = [issue(21, 33, "gemacht, weil"), issue(38, 42, "Zeit"), issue(54, 63, "Ergebnis")];
  // The first sentence, at field offset 100.
  const selection = { start: 100, end: 149, text: TEXT.slice(0, 49) };
  const { edits, text } = improveSelection(selection, issues);
  assert.deepEqual(edits.map((e) => e.replacement), ["gemacht, weil", "Zeit"]);
  assert.equal(text, "Ich habe das gestern gemacht, weil ich Zeit hatte.");
});

test("improve prefers the smaller of overlapping suggestions and skips stale ones", () => {
  const issues = [
    issue(50, 72, "Das Ergebnis ist gut."),
    issue(54, 63, "Ergebnis"),
    // Its text is no longer what the selection reads.
    { ...issue(0, 3, "Wir"), segmentText: "Wir habe" },
    issue(13, 20, null),
  ];
  const selection = { start: 100, end: 100 + TEXT.length, text: TEXT };
  const { edits, text } = improveSelection(selection, issues);
  assert.deepEqual(edits.map((e) => e.replacement), ["Ergebnis"]);
  assert.equal(text, TEXT.replace("Ergebniss", "Ergebnis"));
});

test("edits apply in text order whatever order they come in", () => {
  assert.equal(applyEdits("a b c", [{ start: 4, end: 5, replacement: "C" }, { start: 0, end: 1, replacement: "A" }]), "A b C");
});

test("fix plan goes back to front with the segment as it reads by then", () => {
  const second = { segmentStart: 200, segmentText: "Zwei Fehlr.", start: 5, end: 10, replacement: "Fehler", key: "k" };
  const fixes = [issue(21, 33, "gemacht, weil"), issue(38, 42, "Zeit"), second];
  const untouched = issue(54, 63, "Ergebnis");
  const { steps, segments } = fixPlan(fixes, [...fixes, untouched]);
  assert.deepEqual(steps.map((s) => [s.segmentStart, s.start, s.replacement]), [[200, 5, "Fehler"], [100, 38, "Zeit"], [100, 21, "gemacht, weil"]]);
  assert.equal(steps[1].segmentText, TEXT);
  assert.equal(steps[2].segmentText, TEXT.replace("zeit", "Zeit"));
  const first = segments.find((s) => s.segmentStart === 100);
  assert.equal(first.newText, "Ich habe das gestern gemacht, weil ich Zeit hatte. Das Ergebniss war gut.");
  // The untouched suggestion moved by the comma.
  assert.deepEqual(first.remaining.map((r) => [r.start, r.end]), [[55, 64]]);
  assert.equal(first.newText.slice(55, 64), "Ergebniss");
  assert.equal("segmentText" in first.remaining[0], false);
  // The accepted ranges point at the replacements in the new text.
  assert.deepEqual(first.accepted.map((r) => first.newText.slice(r.start, r.end)).sort(), ["Zeit", "gemacht, weil"]);
});

test("fix plan names the outcome records: the fixes as applied, the untouched suggestion carried to the new text", () => {
  const fixes = [issue(21, 33, "gemacht, weil"), issue(38, 42, "Zeit")];
  const untouched = issue(54, 63, "Ergebnis");
  const { segments, outcomes } = fixPlan(fixes, [...fixes, untouched]);
  assert.deepEqual(outcomes.applied, fixes.map((fix) => identityOf(outcomeIssue(fix))));
  const { newText } = segments[0];
  assert.deepEqual(outcomes.carried, [{
    from: identityOf(outcomeIssue(untouched)),
    to: identityOf(outcomeIssue({ ...untouched, segmentText: newText, start: 55, end: 64 })),
    segmentText: newText,
    start: 55,
    end: 64,
  }]);
});

test("fix plan ignores the deselected suggestions where they end up, and carries none of them", () => {
  const fixes = [issue(38, 42, "Zeit")];
  const deselected = [issue(21, 33, "gemacht, weil"), issue(54, 63, "Ergebnis"), { segmentStart: 200, segmentText: "Zwei Fehlr.", start: 5, end: 10, replacement: "Fehler" }];
  const { steps, segments, outcomes } = fixPlan(fixes, [...fixes, ...deselected], deselected);
  assert.deepEqual(steps.map((s) => s.replacement), ["Zeit"]);
  const [first] = segments;
  assert.deepEqual(first.remaining, []);
  assert.deepEqual(outcomes.carried, []);
  assert.deepEqual(outcomes.ignored, deselected.map((other) => identityOf(outcomeIssue(other))));
  // Before the fix, where they are now, and in the segment's new text.
  const where = (d) => [d.segmentText.slice(d.start, d.end), d.replacement];
  const changed = outcomes.dismissed.filter((d) => d.segmentText === first.newText);
  assert.deepEqual(changed.map(where), [["gemacht weil", "gemacht, weil"], ["Ergebniss", "Ergebnis"]]);
  const untouched = outcomes.dismissed.filter((d) => d.segmentText === "Zwei Fehlr.");
  assert.deepEqual(untouched.map(where), [["Fehlr", "Fehler"]]);
  // Also in the text as it reads now, should applying fail.
  assert.equal(outcomes.dismissed.filter((d) => d.segmentText === TEXT).length, 2);
});

test("word diff marks changed words and keeps the rest", () => {
  assert.deepEqual(wordDiff("Der Author ist da.", "Der Autor ist da."), [
    { type: "same", text: "Der " },
    { type: "del", text: "Author" },
    { type: "ins", text: "Autor" },
    { type: "same", text: " ist da." },
  ]);
  const runs = wordDiff("eins zwei drei", "eins vier fünf drei");
  assert.equal(runs.filter((r) => r.type !== "ins").map((r) => r.text).join(""), "eins zwei drei");
  assert.equal(runs.filter((r) => r.type !== "del").map((r) => r.text).join(""), "eins vier fünf drei");
});

test("selections need a word to get a handle", () => {
  assert.equal(isRewritable("  "), false);
  assert.equal(isRewritable("."), false);
  assert.equal(isRewritable("Zeit"), true);
});

test("translations go to English from German, else to German", () => {
  assert.equal(defaultTarget("Ich wollte testen, ob die Aufnahme transkribiert wird."), "en-US");
  assert.equal(defaultTarget("I wanted to test whether it works."), "de");
  assert.equal(fillLanguage("Translate into {language}.", "en-US"), "Translate into American English.");
});

test("the improve shortcut works on the selection, else on the caret's paragraph", () => {
  const paragraph = { start: 100, text: TEXT };
  assert.deepEqual(improveTarget({ selection: { start: 104, end: 108 }, selectedText: "habe", paragraph }), { start: 104, end: 108, text: "habe" });
  assert.deepEqual(improveTarget({ selection: { start: 104, end: 104 }, selectedText: "", paragraph }), { start: 100, end: 100 + TEXT.length, text: TEXT });
  assert.deepEqual(improveTarget({ paragraph }), { start: 100, end: 100 + TEXT.length, text: TEXT });
  // Too long to be read, or nothing to work on.
  assert.equal(improveTarget({ selection: { start: 0, end: 30_000 }, selectedText: null, paragraph }), null);
  assert.equal(improveTarget({ paragraph: { start: 0, text: "  \n" } }), null);
  assert.equal(improveTarget(null), null);
});

test("rewrite outcome ranks applied, then copied, then retried, then closed", () => {
  assert.equal(rewriteOutcome(["shown", "copied", "closed"]), "copied");
  assert.equal(rewriteOutcome(["shown", "closed"]), "closed");
  assert.equal(rewriteOutcome(["shown", "applied"]), "applied");
  assert.equal(rewriteOutcome(["shown", "retried"]), "retried");
  assert.equal(rewriteOutcome(["shown", "copied", "retried"]), "copied");
  assert.equal(rewriteOutcome(["shown", "copied", "applied"]), "applied");
});

test("rewrite outcome is null when nothing was shown", () => {
  assert.equal(rewriteOutcome(["closed"]), null);
  assert.equal(rewriteOutcome([]), null);
});

test("improve skips a suggestion that doubles a word together with another", () => {
  // Each is fine alone; together they read "das das".
  const text = "Er sagt dass es das Ergebnis ist.";
  const at = (word) => text.indexOf(word);
  const issues = [
    { segmentStart: 0, segmentText: text, start: at("dass"), end: at("dass") + 4, replacement: "das" },
    { segmentStart: 0, segmentText: text, start: at("es"), end: at("es") + 3, replacement: "" },
  ];
  const { edits, text: improved } = improveSelection({ start: 0, end: text.length, text }, issues);
  assert.equal(edits.length, 1);
  assert.doesNotMatch(improved, /das das/);
});

test("a rewrite keeps the selection's paragraph breaks when it has as many paragraphs", () => {
  // Windows (Telemetry): the field separates paragraphs with \r (and a
  // line holding a space), the model answers with \n. Written as is, the
  // first paragraph break did not read back as typed, and only the last
  // paragraph got replaced.
  const original = "Dear Ms. Example, \r \rThank you for the update.\r \rI added the statement.\r\rKind regards,\rAlex\r";
  const answer = "Dear Ms. Example,\n\nThank you for updating it.\n\nI have added the statement.\n\nBest regards,\nAlex";
  assert.equal(
    matchLineBreaks(original, answer),
    "Dear Ms. Example, \r \rThank you for updating it.\r \rI have added the statement.\r\rBest regards,\rAlex\r",
  );
  assert.equal(matchLineBreaks("One.\r \rTwo.\r", "One, rephrased.\nTwo, rephrased."), "One, rephrased.\r \rTwo, rephrased.\r");
});

test("a rewrite with another number of paragraphs takes the selection's line break", () => {
  assert.equal(matchLineBreaks("A.\rB.\r", "A.\n\nB.\nC."), "A.\r\rB.\rC.\r");
  assert.equal(matchLineBreaks("A.\r\nB.", "A, B and C.\nD."), "A, B and C.\r\nD.");
  assert.equal(matchLineBreaks("A.\nB.", "A.\r\nB.\r\nC."), "A.\nB.\nC.");
});

test("a rewrite of a single line is written as the model gave it", () => {
  assert.equal(matchLineBreaks("Nur ein Satz.", "Ein Satz.\nUnd noch einer."), "Ein Satz.\nUnd noch einer.");
  assert.equal(matchLineBreaks("Nur ein Satz.", "Ein Satz."), "Ein Satz.");
  assert.equal(matchLineBreaks("A.\rB.", ""), "");
});

test("composeContext marks the note's place in the field's text", () => {
  const text = "Hallo Vera,\n\nkurz zusagen, Agenda erfragen\n\nViele Grüße\n\n> Am Montag schrieb Vera: Passt Dienstag?";
  const note = "kurz zusagen, Agenda erfragen";
  const start = text.indexOf(note);
  const result = composeContext(text, { start, end: start + note.length, text: note }, 10_000);
  assert.equal(result.context, `Hallo Vera,\n\n${COMPOSE_MARKER}\n\nViele Grüße\n\n> Am Montag schrieb Vera: Passt Dienstag?`);
  assert.equal(result.total, text.length - note.length);
  assert.equal(result.kept, result.total);
});

test("composeContext finds a note whose offsets do not match, but only a unique one", () => {
  assert.equal(composeContext("Intro\r\nantworte bitte", { start: 5, end: 19, text: "antworte bitte" }, 100).context, `Intro\r\n${COMPOSE_MARKER}`);
  assert.equal(composeContext("ja ja", { start: 9, end: 11, text: "ja" }, 100).context, null);
});

test("composeContext gives nothing when the note is all there is, or no context is wanted", () => {
  assert.deepEqual(composeContext("  schreib was\n", { start: 2, end: 12, text: "schreib was" }, 100), { context: null, total: 0, kept: 0 });
  assert.deepEqual(composeContext("", { start: 0, end: 3, text: "abc" }, 100), { context: null, total: 0, kept: 0 });
  assert.deepEqual(composeContext("Hallo\nabc", { start: 6, end: 9, text: "abc" }, 0), { context: null, total: 6, kept: 0 });
});

test("composeContext cuts long text around the note, giving one side's spare room to the other", () => {
  const after = "x".repeat(100);
  const text = "ab" + "NOTE" + after;
  // Two characters before: the other eight of the limit go after.
  assert.deepEqual(composeContext(text, { start: 2, end: 6, text: "NOTE" }, 10), { context: `ab${COMPOSE_MARKER}${"x".repeat(8)}…`, total: 102, kept: 10 });
  const long = "y".repeat(50) + "NOTE" + after;
  assert.equal(composeContext(long, { start: 50, end: 54, text: "NOTE" }, 10).context, `…${"y".repeat(5)}${COMPOSE_MARKER}${"x".repeat(5)}…`);
});

test("composeText keeps the note's surrounding breaks and the field's kind of break", () => {
  assert.equal(composeText("notiz\r", "Erster Absatz.\n\nZweiter.", ""), "Erster Absatz.\r\rZweiter.\r");
  assert.equal(composeText(" notiz", "\nText\nmehr\n", "a\r\nb"), " Text\r\nmehr");
  assert.equal(composeText("notiz", "Text\nmehr"), "Text\nmehr");
});
