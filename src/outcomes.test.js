import { test } from "node:test";
import assert from "node:assert/strict";
import { hash } from "./segments.js";
import { applyPlan, createOutcomeTracker, followEdit, identityOf, outcomeIssue } from "./outcomes.js";

const SEGMENT = "Der Chat kann jetzt selbst nachschauen.";
const issue = (over = {}) => ({
  segmentText: SEGMENT,
  segmentStart: 10,
  start: 4,
  end: 13,
  replacement: "Kann",
  source: "llm",
  ...over,
});

/** One tracker with a recording fake for `report`. */
function tracked(now = () => 0) {
  const calls = [];
  const tracker = createOutcomeTracker({ report: (kind, data) => calls.push({ kind, data }), now });
  return { tracker, calls };
}

/** A tracker with an advancing clock. */
function clocked(start = 1_000) {
  let t = start;
  const calls = [];
  const tracker = createOutcomeTracker({ report: (kind, data) => calls.push({ kind, data }), now: () => t });
  return { tracker, calls, tick: (ms) => (t += ms) };
}

test("identityOf is the hash of the segment, the span, the replacement and the source", () => {
  assert.equal(identityOf(issue()), `${hash(SEGMENT)}:4:13:Kann:llm`);
  assert.equal(identityOf(issue({ source: "lt" })), `${hash(SEGMENT)}:4:13:Kann:lt`);
  assert.notEqual(identityOf(issue({ start: 5 })), identityOf(issue()));
  assert.notEqual(identityOf(issue({ replacement: "x" })), identityOf(issue()));
});

test("the close report carries exactly the documented keys and values", () => {
  const { tracker, calls } = tracked();
  const i = issue({
    category: "spelling",
    rule: "GERMAN_NAME",
    verdict: "real error",
    context: { before: "…", after: "…" },
    app: "com.apple.TextEdit",
  });
  tracker.observe({ fieldKey: "a", issues: [i], hasSegment: () => true });
  tracker.seen(identityOf(i));
  tracker.resolve(identityOf(i), "dictionary");
  assert.equal(calls.length, 1);
  assert.equal(calls[0].kind, "suggestion-outcome");
  assert.deepEqual(calls[0].data, {
    outcome: "dictionary",
    segment: SEGMENT,
    context: { before: "…", after: "…" },
    original: "Chat kann",
    replacement: "Kann",
    category: "spelling",
    source: "llm",
    rule: "GERMAN_NAME",
    verdict: "real error",
    card_opened: true,
    explained: false,
    ms: 0,
    app: "com.apple.TextEdit",
    edited_text: null,
  });
});

test("missing optional fields are reported as null, source defaults to llm", () => {
  const { tracker, calls } = tracked();
  const i = { segmentText: SEGMENT, segmentStart: 10, start: 4, end: 13, replacement: "Kann" };
  tracker.observe({ fieldKey: "a", issues: [i], hasSegment: () => true });
  tracker.resolve(identityOf(i), "ignored");
  const { data } = calls[0];
  assert.equal(data.source, "llm");
  assert.equal(data.category, null);
  assert.equal(data.rule, null);
  assert.equal(data.verdict, null);
  assert.equal(data.context, null);
  assert.equal(data.app, null);
});

test("ms counts the milliseconds from when the record opened", () => {
  const { tracker, calls, tick } = clocked();
  const i = issue();
  tracker.observe({ fieldKey: "a", issues: [i], hasSegment: () => true });
  tick(1234);
  tracker.resolve(identityOf(i), "applied");
  assert.equal(calls[0].data.ms, 1234);
});

test("applied_closes_once", () => {
  const { tracker, calls } = tracked();
  const i = issue();
  const identity = identityOf(i);
  tracker.observe({ fieldKey: "a", issues: [i], hasSegment: () => true });
  tracker.resolve(identity, "applied");
  assert.equal(calls.length, 1);
  assert.equal(calls[0].data.outcome, "applied");
  // Nothing else may close it again.
  tracker.resolve(identity, "ignored");
  tracker.observe({ fieldKey: "a", issues: [], hasSegment: () => false });
  tracker.flush();
  assert.equal(calls.length, 1);
});

test("resolved_record_is_not_flushed_again", () => {
  const { tracker, calls } = tracked();
  const i = issue();
  tracker.observe({ fieldKey: "a", issues: [i], hasSegment: () => true });
  tracker.resolve(identityOf(i), "applied");
  tracker.flush();
  assert.equal(calls.length, 1, "exactly one report");
  assert.equal(calls[0].data.outcome, "applied", "the resolved outcome, not unresolved");
});

test("leaving_the_field_keeps_records_open", () => {
  const { tracker, calls } = tracked();
  const i = issue();
  tracker.observe({ fieldKey: "a", issues: [i], hasSegment: () => true });
  tracker.observe({ fieldKey: "b", issues: [], hasSegment: () => false });
  assert.equal(calls.length, 0, "leaving the field reports nothing");
  tracker.observe({ fieldKey: "a", issues: [i], hasSegment: () => true });
  assert.equal(calls.length, 0, "coming back continues the same record");
  tracker.flush();
  assert.equal(calls.length, 1);
  assert.equal(calls[0].data.outcome, "unresolved");
});

test("recheck_without_the_issue_closes_rechecked", () => {
  const { tracker, calls } = tracked();
  const i = issue();
  tracker.observe({ fieldKey: "a", issues: [i], hasSegment: () => true });
  // The segment is unchanged but a new check no longer contains the issue.
  tracker.observe({ fieldKey: "a", issues: [], hasSegment: (text) => text === SEGMENT });
  assert.equal(calls.length, 1);
  assert.equal(calls[0].data.outcome, "rechecked");
  assert.equal(calls[0].data.edited_text, null);
  assert.equal(calls[0].data.original, "Chat kann");
});

test("edit_inside_the_span_closes_edited_with_new_text", () => {
  const { tracker, calls } = tracked();
  const i = issue();
  tracker.observe({ fieldKey: "a", issues: [i], hasSegment: () => true });
  const edited = "Der Chat koht jetzt selbst nachschauen.";
  tracker.observe({
    fieldKey: "a",
    issues: [],
    hasSegment: (text) => text !== SEGMENT,
    segmentAt: (start) => (start === i.segmentStart ? edited : undefined),
  });
  assert.equal(calls.length, 1);
  const { data } = calls[0];
  assert.equal(data.outcome, "edited");
  assert.equal(data.edited_text, edited);
  assert.equal(data.segment, SEGMENT, "the pre-edit segment text stays the segment");
});

test("an edit without segmentAt reports edited_text null", () => {
  const { tracker, calls } = tracked();
  const i = issue();
  tracker.observe({ fieldKey: "a", issues: [i], hasSegment: () => true });
  tracker.observe({ fieldKey: "a", issues: [], hasSegment: () => false });
  assert.equal(calls[0].data.outcome, "edited");
  assert.equal(calls[0].data.edited_text, null);
});

test("seen_marks_card_and_explanation", () => {
  const { tracker, calls } = tracked();
  const i = issue();
  const identity = identityOf(i);
  tracker.observe({ fieldKey: "a", issues: [i], hasSegment: () => true });
  tracker.seen(identity, { explained: true });
  tracker.resolve(identity, "ignored");
  assert.equal(calls[0].data.card_opened, true);
  assert.equal(calls[0].data.explained, true);
  // seen on a closed record is a no-op
  tracker.seen(identity, { explained: true });
  assert.equal(calls.length, 1);
});

test("opening the card without an explanation marks only card_opened", () => {
  const { tracker, calls } = tracked();
  const i = issue();
  tracker.observe({ fieldKey: "a", issues: [i], hasSegment: () => true });
  tracker.seen(identityOf(i), {});
  tracker.flush();
  assert.equal(calls[0].data.card_opened, true);
  assert.equal(calls[0].data.explained, false);
});

test("an identity that comes back after its record closed opens a new record", () => {
  const { tracker, calls } = tracked();
  const i = issue();
  tracker.observe({ fieldKey: "a", issues: [i], hasSegment: () => true });
  tracker.resolve(identityOf(i), "applied");
  tracker.observe({ fieldKey: "a", issues: [i], hasSegment: () => true });
  assert.equal(calls.length, 1, "observing it again reports nothing");
  tracker.flush();
  assert.equal(calls.length, 2);
  assert.equal(calls[1].data.outcome, "unresolved");
});

test("flush closes every open record as unresolved, once", () => {
  const { tracker, calls } = tracked();
  tracker.observe({ fieldKey: "a", issues: [issue(), issue({ start: 20, end: 23 })], hasSegment: () => true });
  tracker.flush();
  assert.equal(calls.length, 2);
  assert.deepEqual(calls.map(({ data }) => data.outcome).sort(), ["unresolved", "unresolved"]);
  tracker.flush();
  assert.equal(calls.length, 2, "a second flush reports nothing");
});

test("a throwing report is swallowed and the record is closed anyway", () => {
  const calls = [];
  let broken = true;
  const tracker = createOutcomeTracker({
    report: (kind, data) => {
      if (broken) {
        broken = false;
        throw new Error("telemetry is down");
      }
      calls.push(data);
    },
    now: () => 0,
  });
  const i = issue();
  tracker.observe({ fieldKey: "a", issues: [i], hasSegment: () => true });
  assert.doesNotThrow(() => tracker.resolve(identityOf(i), "applied"));
  assert.equal(calls.length, 0, "the failed report went nowhere");
  // The record is closed anyway: nothing else may report it.
  tracker.observe({ fieldKey: "a", issues: [], hasSegment: () => false });
  tracker.flush();
  assert.equal(calls.length, 0, "no second attempt for a closed record");
});

test("outcomeIssue maps the view's source and verdict to the tracker's words", () => {
  const view = (over = {}) => ({
    segmentText: SEGMENT,
    segmentStart: 10,
    start: 4,
    end: 13,
    replacement: "Kann",
    ...over,
  });
  // A finding of the model: "llm", no verdict, no rule.
  assert.deepEqual(outcomeIssue(view({ category: "spelling" })), {
    segmentText: SEGMENT,
    segmentStart: 10,
    start: 4,
    end: 13,
    replacement: "Kann",
    category: "spelling",
    source: "llm",
    rule: undefined,
    verdict: null,
    context: null,
    app: null,
  });
  // A local rule's finding: "rule", with its rule, no verdict (the model
  // does not judge it).
  const local = outcomeIssue(view({ source: "rule", rule: "EMENDO_DE_CLOSING_QUOTE" }));
  assert.equal(local.source, "rule");
  assert.equal(local.rule, "EMENDO_DE_CLOSING_QUOTE");
  assert.equal(local.verdict, null);
  // A LanguageTool finding: "lt", with its rule and the stamped verdict.
  const lt = outcomeIssue(view({ source: "languagetool", rule: "TYPO", verdict: "kept" }));
  assert.equal(lt.source, "lt");
  assert.equal(lt.rule, "TYPO");
  assert.equal(lt.verdict, "kept");
  // Still awaiting the model's verdict: "pending"…
  assert.equal(
    outcomeIssue(view({ source: "languagetool", rule: "TYPO", unverified: true, verdict: "pending" })).verdict,
    "pending",
  );
  // …and without any verdict (verification failed): "unjudged".
  assert.equal(outcomeIssue(view({ source: "languagetool", rule: "TYPO" })).verdict, "unjudged");
  // The card and the main window compute the same identity.
  assert.equal(identityOf(outcomeIssue(view({ source: "languagetool" }))), `${hash(SEGMENT)}:4:13:Kann:lt`);
});

// The sequence of a real run: three LanguageTool findings in one
// paragraph, the card applies one. `apply_fix` takes about half a second,
// and the main window sees the changed field before the card's "applied".
const PARA = "ok die app läuft, habe auch schon eine verbesserungen angenommen";
const lt = (start, end, replacement) => ({ segmentText: PARA, segmentStart: 0, start, end, replacement, source: "languagetool", verdict: "kept" });
const okFix = lt(0, 2, "Ok");
const appFix = lt(7, 10, "App");
const nounFix = lt(39, 53, "Verbesserungen");
const AFTER = "ok die app läuft, habe auch schon eine Verbesserungen angenommen";
const after = (view) => ({ ...view, segmentText: AFTER });

test("applyPlan gives the new text, the remaining issues shifted, and their identities before and after", () => {
  const longer = lt(0, 2, "Okay");
  const plan = applyPlan(longer, [longer, appFix, nounFix, { ...appFix, segmentStart: 99 }]);
  assert.equal(plan.newText, "Okay die app läuft, habe auch schon eine verbesserungen angenommen");
  assert.deepEqual(plan.remaining.map(({ start, end }) => [start, end]), [[9, 12], [41, 55]], "shifted by the longer replacement; other paragraphs are left out");
  assert.ok(plan.remaining.every((issue) => !("segmentText" in issue) && !("segmentStart" in issue)), "the checker's shape");
  assert.deepEqual(plan.carried[0], {
    from: identityOf(outcomeIssue(appFix)),
    to: identityOf(outcomeIssue({ ...appFix, segmentText: plan.newText, start: 9, end: 12 })),
    segmentText: plan.newText,
    start: 9,
    end: 12,
  });
  // An overlapping issue is not carried: the fix removed its span.
  assert.equal(applyPlan(nounFix, [nounFix, lt(45, 50, "x")]).carried.length, 0);
});

test("a fix the main window sees before the card's applied closes as applied", () => {
  const { tracker, calls } = tracked();
  const views = [okFix, appFix, nounFix];
  tracker.observe({ fieldKey: "a", issues: views.map(outcomeIssue), hasSegment: (text) => text === PARA });
  const plan = applyPlan(nounFix, views);
  tracker.applying(identityOf(outcomeIssue(nounFix)), plan.carried);
  // The field changed; the card's "applied" is still on its way.
  tracker.observe({ fieldKey: "a", issues: [after(okFix), after(appFix)].map(outcomeIssue), hasSegment: (text) => text === AFTER, segmentAt: () => AFTER });
  assert.deepEqual(calls.map((c) => [c.data.original, c.data.outcome]), [["verbesserungen", "applied"]]);
  assert.equal(calls[0].data.edited_text, null);
  tracker.resolve(identityOf(outcomeIssue(nounFix)), "applied");
  assert.equal(calls.length, 1, "the late applied finds the record closed");
});

test("the other suggestions of the paragraph keep their record across a fix", () => {
  const { tracker, calls, tick } = clocked();
  const views = [okFix, appFix, nounFix];
  tracker.observe({ fieldKey: "a", issues: views.map(outcomeIssue), hasSegment: (text) => text === PARA });
  tick(4_000);
  const plan = applyPlan(nounFix, views);
  tracker.applying(identityOf(outcomeIssue(nounFix)), plan.carried);
  // The field changed before the checker knows the carried suggestions in
  // the new text: the view has none of them yet.
  tracker.observe({ fieldKey: "a", issues: [], hasSegment: (text) => text === AFTER, segmentAt: () => AFTER });
  tracker.resolve(identityOf(outcomeIssue(nounFix)), "applied");
  // fix-applied reached the checker: the carried suggestions are back.
  tracker.observe({ fieldKey: "a", issues: [after(okFix), after(appFix)].map(outcomeIssue), hasSegment: (text) => text === AFTER, segmentAt: () => AFTER });
  tick(1_000);
  // The card still knows "app" by its old identity: the record answers to it.
  tracker.resolve(identityOf(outcomeIssue(appFix)), "applied");
  tracker.flush();
  assert.deepEqual(
    calls.map((c) => [c.data.original, c.data.outcome, c.data.segment, c.data.ms]),
    [
      ["verbesserungen", "applied", PARA, 4_000],
      ["app", "applied", AFTER, 5_000],
      ["ok", "unresolved", AFTER, 5_000],
    ],
    "one report per suggestion; the carried ones keep their start time and report the paragraph they ended in",
  );
});

test("the carried records survive an observe that comes before the field changed", () => {
  const { tracker, calls } = tracked();
  const views = [okFix, appFix, nounFix];
  tracker.observe({ fieldKey: "a", issues: views.map(outcomeIssue), hasSegment: (text) => text === PARA });
  tracker.applying(identityOf(outcomeIssue(nounFix)), applyPlan(nounFix, views).carried);
  tracker.observe({ fieldKey: "a", issues: views.map(outcomeIssue), hasSegment: (text) => text === PARA });
  assert.equal(calls.length, 0, "nothing closes while the old text is still there");
  tracker.observe({ fieldKey: "a", issues: [after(okFix), after(appFix)].map(outcomeIssue), hasSegment: (text) => text === AFTER });
  tracker.flush();
  assert.deepEqual(calls.map((c) => c.data.outcome), ["applied", "unresolved", "unresolved"]);
});

test("a failed fix clears the marks: a later edit closes as edited", () => {
  const { tracker, calls } = tracked();
  const views = [okFix, appFix, nounFix];
  tracker.observe({ fieldKey: "a", issues: views.map(outcomeIssue), hasSegment: (text) => text === PARA });
  const plan = applyPlan(nounFix, views);
  tracker.applying(identityOf(outcomeIssue(nounFix)), plan.carried);
  tracker.applyFailed(identityOf(outcomeIssue(nounFix)), plan.carried);
  tracker.observe({ fieldKey: "a", issues: [after(okFix), after(appFix)].map(outcomeIssue), hasSegment: (text) => text === AFTER });
  assert.deepEqual(calls.map((c) => [c.data.original, c.data.outcome]), [["ok", "edited"], ["app", "edited"], ["verbesserungen", "edited"]]);
});

test("a carried record that never shows up again closes as rechecked after the wait", () => {
  const { tracker, calls, tick } = clocked();
  const views = [okFix, appFix, nounFix];
  tracker.observe({ fieldKey: "a", issues: views.map(outcomeIssue), hasSegment: (text) => text === PARA });
  tracker.applying(identityOf(outcomeIssue(nounFix)), applyPlan(nounFix, views).carried);
  tracker.observe({ fieldKey: "a", issues: [], hasSegment: (text) => text === AFTER, segmentAt: () => AFTER });
  assert.deepEqual(calls.map((c) => c.data.outcome), ["applied"], "the carried ones wait");
  tick(6_000);
  // The fix did not touch them, and the new paragraph was checked without
  // them: the check dropped them.
  tracker.observe({ fieldKey: "a", issues: [], hasSegment: (text) => text === AFTER, segmentAt: () => AFTER });
  assert.deepEqual(calls.map((c) => [c.data.original, c.data.outcome]), [["verbesserungen", "applied"], ["ok", "rechecked"], ["app", "rechecked"]]);
});

test("followEdit finds the span in the edited paragraph unless the edit touched it", () => {
  const span = { start: 4, end: 13 }; // "Chat kann" in SEGMENT
  // Before the span: shifted.
  assert.deepEqual(followEdit(SEGMENT, `Ja. ${SEGMENT}`, span), { start: 8, end: 17 });
  // After it: where it was.
  assert.deepEqual(followEdit(SEGMENT, SEGMENT.replace(".", "!"), span), span);
  assert.deepEqual(followEdit(SEGMENT, SEGMENT.replace(" selbst", ""), span), span);
  // A space or punctuation right next to it does not touch it.
  assert.deepEqual(followEdit("Der Chat kann", "Der Chat kann ", span), span);
  // Inside it, or a letter right next to it (the word grew): touched.
  assert.equal(followEdit(SEGMENT, SEGMENT.replace("kann", "koht"), span), null);
  assert.equal(followEdit(SEGMENT, SEGMENT.replace("Der Chat", "Der sChat"), span), null);
  assert.equal(followEdit(SEGMENT, SEGMENT.replace("kann", "kannst"), span), null);
  // Another paragraph altogether.
  assert.equal(followEdit(SEGMENT, "Ganz anders.", span), null);
});

test("an edit elsewhere in the paragraph keeps the record: it follows the suggestion", () => {
  const { tracker, calls } = tracked();
  // Telemetry, Windows: deleting the doubled "this" closed the suggestion
  // for the name as edited, though nobody touched it.
  const before = "I hope this this fits the plan of Estrada-Florez.";
  const after = "I hope this fits the plan of Estrada-Florez.";
  const name = issue({ segmentText: before, start: before.indexOf("Estrada"), end: before.length - 1, replacement: "Estrada-Flórez" });
  tracker.observe({ fieldKey: "a", issues: [name], hasSegment: (text) => text === before });
  // The paragraph changed; its new text is not checked yet.
  const checking = { fieldKey: "a", issues: [], hasSegment: (text) => text === after, segmentAt: () => after, isChecked: () => false };
  tracker.observe(checking);
  tracker.observe(checking);
  assert.equal(calls.length, 0, "the record waits for the check of the new text");
  // The check brings the suggestion back at its new place.
  const moved = { ...name, segmentText: after, start: after.indexOf("Estrada"), end: after.length - 1 };
  tracker.observe({ ...checking, issues: [moved], isChecked: () => true });
  assert.equal(calls.length, 0, "the same record, no outcome");
  tracker.resolve(identityOf(name), "applied");
  assert.deepEqual(calls.map((c) => [c.data.outcome, c.data.original, c.data.segment]), [["applied", "Estrada-Florez", after]]);
});

test("a record follows several edits before the check comes", () => {
  const { tracker, calls } = tracked();
  const i = issue();
  tracker.observe({ fieldKey: "a", issues: [i], hasSegment: (text) => text === SEGMENT });
  const one = `J ${SEGMENT}`;
  const two = `Ja ${SEGMENT}`;
  tracker.observe({ fieldKey: "a", issues: [], hasSegment: (text) => text === one, segmentAt: () => one, isChecked: () => false });
  tracker.observe({ fieldKey: "a", issues: [], hasSegment: (text) => text === two, segmentAt: () => two, isChecked: () => false });
  tracker.observe({ fieldKey: "a", issues: [{ ...i, segmentText: two, start: 7, end: 16 }], hasSegment: (text) => text === two, isChecked: () => true });
  tracker.flush();
  assert.deepEqual(calls.map((c) => [c.data.outcome, c.data.original, c.data.segment]), [["unresolved", "Chat kann", two]]);
});

test("an edit elsewhere whose check drops the suggestion closes it as rechecked", () => {
  const { tracker, calls } = tracked();
  const i = issue();
  tracker.observe({ fieldKey: "a", issues: [i], hasSegment: (text) => text === SEGMENT });
  const changed = SEGMENT.replace(".", "!");
  tracker.observe({ fieldKey: "a", issues: [], hasSegment: (text) => text === changed, segmentAt: () => changed, isChecked: () => false });
  assert.equal(calls.length, 0);
  tracker.observe({ fieldKey: "a", issues: [], hasSegment: (text) => text === changed, segmentAt: () => changed, isChecked: () => true });
  assert.deepEqual(calls.map((c) => [c.data.outcome, c.data.segment]), [["rechecked", SEGMENT]]);
});

test("an edit after the record moved closes it as edited when it touches the span", () => {
  const { tracker, calls } = tracked();
  const i = issue();
  tracker.observe({ fieldKey: "a", issues: [i], hasSegment: (text) => text === SEGMENT });
  const moved = `Ja. ${SEGMENT}`;
  const touched = moved.replace("kann", "kan");
  tracker.observe({ fieldKey: "a", issues: [], hasSegment: (text) => text === moved, segmentAt: () => moved, isChecked: () => false });
  tracker.observe({ fieldKey: "a", issues: [], hasSegment: (text) => text === touched, segmentAt: () => touched, isChecked: () => false });
  assert.deepEqual(calls.map((c) => [c.data.outcome, c.data.edited_text]), [["edited", touched]]);
});

test("held_record_is_not_closed_by_observe", () => {
  const { tracker, calls } = tracked();
  const i = issue();
  tracker.observe({ fieldKey: "a", issues: [i], hasSegment: () => true });
  tracker.hold(identityOf(i));
  // The card hid the suggestion: the next check no longer has it.
  tracker.observe({ fieldKey: "a", issues: [], hasSegment: () => true });
  assert.equal(calls.length, 0);
});

test("resolve_wrong_carries_the_reason", () => {
  const { tracker, calls } = tracked();
  const i = issue();
  tracker.observe({ fieldKey: "a", issues: [i], hasSegment: () => true });
  tracker.hold(identityOf(i));
  tracker.resolve(identityOf(i), "wrong", { reason: "style" });
  assert.equal(calls.length, 1);
  assert.equal(calls[0].data.outcome, "wrong");
  assert.equal(calls[0].data.reason, "style");
});

test("flush_reports_held_record_as_wrong", () => {
  const { tracker, calls } = tracked();
  const i = issue();
  tracker.observe({ fieldKey: "a", issues: [i], hasSegment: () => true });
  tracker.hold(identityOf(i));
  tracker.hold(identityOf(i), { reason: "already_correct" });
  tracker.flush();
  assert.equal(calls.length, 1);
  assert.equal(calls[0].data.outcome, "wrong");
  assert.equal(calls[0].data.reason, "already_correct");
});

test("release_lets_observe_close_again", () => {
  const { tracker, calls } = tracked();
  const i = issue();
  tracker.observe({ fieldKey: "a", issues: [i], hasSegment: () => true });
  tracker.hold(identityOf(i));
  tracker.release(identityOf(i));
  tracker.observe({ fieldKey: "a", issues: [], hasSegment: () => true });
  assert.equal(calls.length, 1);
  assert.equal(calls[0].data.outcome, "rechecked");
  assert.equal("reason" in calls[0].data, false, "only wrong outcomes carry a reason");
});

test("undoing the edit drops the move: a later edit is followed from the old text", () => {
  const { tracker, calls } = tracked();
  const i = issue();
  tracker.observe({ fieldKey: "a", issues: [i], hasSegment: (text) => text === SEGMENT });
  const typed = `Ja. ${SEGMENT}`;
  tracker.observe({ fieldKey: "a", issues: [], hasSegment: (text) => text === typed, segmentAt: () => typed, isChecked: () => false });
  // Undo: the old text and its suggestion are back.
  tracker.observe({ fieldKey: "a", issues: [i], hasSegment: (text) => text === SEGMENT });
  // Now an edit after the span; checked without the suggestion.
  const later = SEGMENT.replace(".", "!");
  tracker.observe({ fieldKey: "a", issues: [], hasSegment: (text) => text === later, segmentAt: () => later, isChecked: () => true });
  assert.deepEqual(calls.map((c) => c.data.outcome), ["rechecked"]);
});
