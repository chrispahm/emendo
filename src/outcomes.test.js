import { test } from "node:test";
import assert from "node:assert/strict";
import { hash } from "./segments.js";
import { createOutcomeTracker, identityOf, outcomeIssue } from "./outcomes.js";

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
