// One outcome per underlined suggestion: while a suggestion stays
// underlined — across fields and re-checks — there is one open record for
// it, and exactly one "suggestion-outcome" is reported when its life ends
// (applied, ignored, dictionary, edited, rechecked; still open at quit:
// unresolved). Pure: `report` and `now` are injected, so there is no
// bridge, no timer and no window in this module.
import { hash } from "./segments.js";

/**
 * A suggestion as the checker's `view()` reports it: `start` and `end` are
 * offsets inside `segmentText` (so `original = segmentText.slice(start,
 * end)`), and `segmentStart` is the segment's offset in the focused field.
 *
 * @typedef {Object} Issue
 * @property {string} segmentText the full text of the segment the issue was found in
 * @property {number} segmentStart offset of the segment in the field
 * @property {number} start offset of the span inside `segmentText`
 * @property {number} end offset of the span inside `segmentText`
 * @property {string} replacement the suggested replacement for the span
 * @property {string} [category] the issue's category, e.g. "spelling"
 * @property {"llm"|"lt"} [source] who found the issue; "llm" when missing
 * @property {string} [rule] the LanguageTool rule (for "lt" findings)
 * @property {string} [verdict] the model's verdict on the finding
 * @property {{before: string, after: string}} [context] the context sent to the model
 * @property {string} [app] the focused app's identifier
 */

/**
 * Identifies a suggestion for the duration of one app run: the hash of its
 * segment text (so the identity never holds the text itself), the span, the
 * replacement and the source. A cached suggestion keeps its identity across
 * fields and re-checks.
 *
 * @param {Issue} issue
 * @returns {string}
 */
export function identityOf(issue) {
  return `${hash(issue.segmentText)}:${issue.start}:${issue.end}:${issue.replacement}:${issue.source ?? "llm"}`;
}

/**
 * One issue the checker's `view()` shows, as the tracker knows it — the one
 * mapping both windows use, so the card's events and the main window's
 * `observe` agree on every identity. The source in the tracker's words
 * ("languagetool" → "lt", the model's own "llm"), and the verdict in the
 * tracker's words too: "pending" while the model has yet to judge a
 * LanguageTool finding, "kept" or "unjudged" after, `null` for a finding of
 * the model's own. `context` stays `null` (the context is not stored per
 * issue) and `app` stays `null` (Rust sends the focused app on every event).
 *
 * @param {Object} viewIssue an issue as `view()` reports it
 * @returns {Issue}
 */
export function outcomeIssue(viewIssue) {
  const lt = viewIssue.source === "languagetool";
  return {
    segmentText: viewIssue.segmentText,
    segmentStart: viewIssue.segmentStart,
    start: viewIssue.start,
    end: viewIssue.end,
    replacement: viewIssue.replacement,
    category: viewIssue.category,
    source: lt ? "lt" : "llm",
    rule: viewIssue.rule,
    verdict: lt ? (viewIssue.unverified ? "pending" : viewIssue.verdict ?? "unjudged") : null,
    context: null,
    app: null,
  };
}

/**
 * Tracks one open record per underlined suggestion and reports each
 * suggestion's one outcome.
 *
 * @param {Object} options
 * @param {(kind: string, data: object) => unknown} options.report receives one
 *   "suggestion-outcome" per close; when it throws, that is swallowed — a
 *   telemetry failure never reaches the user, and the record is closed anyway.
 * @param {() => number} options.now milliseconds
 */
export function createOutcomeTracker({ report, now }) {
  /** identity -> open record. Closed records are dropped, so an identity that
   * comes back later opens a new record. */
  const records = new Map();

  const open = (issue, fieldKey) => {
    records.set(identityOf(issue), {
      fieldKey,
      seenAt: now(),
      segmentText: issue.segmentText,
      segmentStart: issue.segmentStart,
      start: issue.start,
      end: issue.end,
      replacement: issue.replacement,
      category: issue.category ?? null,
      source: issue.source ?? "llm",
      rule: issue.rule ?? null,
      verdict: issue.verdict ?? null,
      context: issue.context ?? null,
      app: issue.app ?? null,
      cardOpened: false,
      explained: false,
    });
  };

  /** Closes one record at most once and reports it; `report` may not throw back. */
  const close = (identity, record, outcome, editedText = null) => {
    records.delete(identity);
    try {
      report("suggestion-outcome", {
        outcome,
        segment: record.segmentText,
        context: record.context,
        original: record.segmentText.slice(record.start, record.end),
        replacement: record.replacement ?? null,
        category: record.category,
        source: record.source,
        rule: record.rule,
        verdict: record.verdict,
        card_opened: record.cardOpened,
        explained: record.explained,
        ms: now() - record.seenAt,
        app: record.app,
        edited_text: editedText,
      });
    } catch {
      // The record is closed whether or not the report got through.
    }
  };

  return {
    /**
     * One check of one field: open a record for new suggestions, and close
     * the ones that vanished from this field — as `rechecked` when the
     * unchanged segment no longer contains the issue, as `edited` when the
     * segment has changed (its new text, when the caller knows it, comes
     * back via `segmentAt`). Records of another field stay open: leaving a
     * field does not end a suggestion.
     *
     * @param {Object} snapshot
     * @param {string} snapshot.fieldKey which field was checked
     * @param {Issue[]} snapshot.issues its current suggestions
     * @param {(text: string) => boolean} snapshot.hasSegment whether `text` is
     *   still a segment of the field
     * @param {((start: number) => (string | undefined))|undefined} snapshot.segmentAt
     *   the text of the segment now starting at the offset, when known
     */
    observe({ fieldKey, issues, hasSegment, segmentAt }) {
      const present = new Set((issues ?? []).map(identityOf));
      for (const [identity, record] of [...records]) {
        if (present.has(identity) || record.fieldKey !== fieldKey) continue;
        if (hasSegment?.(record.segmentText)) close(identity, record, "rechecked");
        else close(identity, record, "edited", segmentAt?.(record.segmentStart) ?? null);
      }
      for (const issue of issues ?? []) if (!records.has(identityOf(issue))) open(issue, fieldKey);
    },

    /** The user closed the suggestion's life: `applied`, `ignored` or `dictionary`. */
    resolve(identity, outcome) {
      const record = records.get(identity);
      if (!record) return;
      close(identity, record, outcome);
    },

    /** The card opened for the suggestion; `explained` when the explanation was shown too. */
    seen(identity, { explained = false } = {}) {
      const record = records.get(identity);
      if (!record) return;
      record.cardOpened = true;
      if (explained) record.explained = true;
    },

    /** The app quits: every record still open is reported as `unresolved`. */
    flush() {
      for (const [identity, record] of [...records]) close(identity, record, "unresolved");
    },
  };
}
