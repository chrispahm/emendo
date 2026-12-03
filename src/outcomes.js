// One outcome per underlined suggestion: while a suggestion stays
// underlined — across fields and re-checks — there is one open record for
// it, and exactly one "suggestion-outcome" is reported when its life ends
// (applied, ignored, wrong, dictionary, edited, rechecked; still open at quit:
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
 * @property {"llm"|"lt"|"rule"} [source] who found the issue; "llm" when missing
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
 * Who found a suggestion, in the tracker's words: "lt" for LanguageTool
 * ("languagetool" in the checker), "rule" for a local rule of Emendo's own
 * (quotes.js), "llm" for the model.
 *
 * @param {string | undefined} source the checker's source
 * @returns {"llm"|"lt"|"rule"}
 */
export function trackerSource(source) {
  if (source === "languagetool" || source === "lt") return "lt";
  return source === "rule" ? "rule" : "llm";
}

/**
 * One issue the checker's `view()` shows, as the tracker knows it — the one
 * mapping both windows use, so the card's events and the main window's
 * `observe` agree on every identity. The source in the tracker's words
 * (see `trackerSource`), and the verdict in the tracker's words too:
 * "pending" while the model has yet to judge a LanguageTool finding, "kept"
 * or "unjudged" after, `null` for a finding of the model's own or of a local
 * rule. `context` stays `null` (the context is not stored per
 * issue) and `app` stays `null` (Rust sends the focused app on every event).
 *
 * @param {Object} viewIssue an issue as `view()` reports it
 * @returns {Issue}
 */
export function outcomeIssue(viewIssue) {
  const source = trackerSource(viewIssue.source);
  const lt = source === "lt";
  return {
    segmentText: viewIssue.segmentText,
    segmentStart: viewIssue.segmentStart,
    start: viewIssue.start,
    end: viewIssue.end,
    replacement: viewIssue.replacement,
    category: viewIssue.category,
    source,
    rule: viewIssue.rule,
    verdict: lt ? (viewIssue.unverified ? "pending" : viewIssue.verdict ?? "unjudged") : null,
    context: null,
    app: null,
  };
}

/**
 * What applying `issue` does to its paragraph, worked out before the fix is
 * made: the new paragraph text, the other suggestions of the paragraph that
 * survive it (shifted behind the fix, in the checker's shape without the
 * segment fields), and for each of them its identity before and after — so
 * the tracker can carry their records over instead of closing them as
 * edited when the paragraph text changes. Suggestions overlapping the fix
 * do not survive it.
 *
 * @param {Object} issue the view issue being applied
 * @param {Object[]} issues the view issues the card knows
 * @returns {{ newText: string, remaining: Object[], carried: { from: string, to: string, segmentText: string, start: number, end: number }[] }}
 */
export function applyPlan(issue, issues) {
  const delta = issue.replacement.length - (issue.end - issue.start);
  const newText = issue.segmentText.slice(0, issue.start) + issue.replacement + issue.segmentText.slice(issue.end);
  const sameParagraph = (other) => other.segmentStart === issue.segmentStart && other.segmentText === issue.segmentText;
  const survivors = issues
    .filter((other) => other !== issue && sameParagraph(other))
    .filter((other) => other.end <= issue.start || other.start >= issue.end);
  const shifted = (other) => (other.start >= issue.end ? { ...other, start: other.start + delta, end: other.end + delta } : other);
  const remaining = survivors.map((other) => {
    const { segmentStart, segmentText, ...rest } = shifted(other);
    return rest;
  });
  const carried = survivors.map((other) => {
    const moved = { ...shifted(other), segmentText: newText };
    return {
      from: identityOf(outcomeIssue(other)),
      to: identityOf(outcomeIssue(moved)),
      segmentText: newText,
      start: moved.start,
      end: moved.end,
    };
  });
  return { newText, remaining, carried };
}

/** How long a record carried over by a fix waits for its new identity to
 * show up before it closes the usual way. */
const CARRY_WAIT_MS = 5_000;

const WORD_CHAR = /[\p{L}\p{N}]/u;

/**
 * Where the span `start..end` of `oldText` is in `newText`, the same
 * paragraph after the user typed: shifted when the change lies before it,
 * where it was when the change lies after it. `null` when the change
 * touches the span — inside it, or a letter or digit right next to it (the
 * word grew) — or the paragraph is another one altogether. The change is
 * the part between the common beginning and the common end of both texts.
 *
 * @param {string} oldText
 * @param {string} newText
 * @param {{ start: number, end: number }} span
 * @returns {{ start: number, end: number } | null}
 */
export function followEdit(oldText, newText, { start, end }) {
  const shortest = Math.min(oldText.length, newText.length);
  let prefix = 0;
  while (prefix < shortest && oldText[prefix] === newText[prefix]) prefix++;
  let suffix = 0;
  while (suffix < shortest - prefix && oldText[oldText.length - 1 - suffix] === newText[newText.length - 1 - suffix]) suffix++;
  const changeEnd = oldText.length - suffix;
  let shift;
  if (changeEnd <= start) shift = newText.length - oldText.length;
  else if (prefix >= end) shift = 0;
  else return null;
  const moved = { start: start + shift, end: end + shift };
  if (newText.slice(moved.start, moved.end) !== oldText.slice(start, end)) return null;
  // A neighbour may change, but not into (or out of) a letter or digit.
  const same = (before, after) => before === after || (!WORD_CHAR.test(before ?? "") && !WORD_CHAR.test(after ?? ""));
  if (!same(oldText[start - 1], newText[moved.start - 1]) || !same(oldText[end], newText[moved.end])) return null;
  return moved;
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
  /** old identity -> new identity of a record carried over by a fix, so the
   * card's later events, which may still use the old one, find it. */
  const aliases = new Map();

  /** The open record for `identity`, following carried-over identities. */
  const lookup = (identity) => {
    let current = identity;
    for (let hops = 0; hops < 32 && !records.has(current) && aliases.has(current); hops++) current = aliases.get(current);
    return [current, records.get(current)];
  };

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
      // Set by `applying` until the fix is made or fails.
      applying: false,
      // Set by `hold` while the card asks why the suggestion is wrong.
      held: null,
      move: null,
    });
  };

  /** Closes one record at most once and reports it; `report` may not throw back. */
  const close = (identity, record, outcome, editedText = null, extra = {}) => {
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
        ...extra,
      });
    } catch {
      // The record is closed whether or not the report got through.
    }
  };

  /** A fix moved the record's suggestion: same record, new paragraph and span. */
  const carry = (identity, record) => {
    const { to, segmentText, start, end } = record.move;
    records.delete(identity);
    record.move = null;
    Object.assign(record, { segmentText, start, end });
    records.set(to, record);
    aliases.set(identity, to);
  };

  return {
    /**
     * One check of one field: open a record for new suggestions, and close
     * the ones that vanished from this field — as `rechecked` when the
     * unchanged segment no longer contains the issue, as `edited` when the
     * user's edit touched its span (the segment's new text, when the caller
     * knows it, comes back via `segmentAt`). An edit elsewhere in the
     * segment moves the record along (`followEdit`) until the new text is
     * checked: the suggestion found there again keeps the record, else it
     * closes as `rechecked`. Records of another field stay open: leaving a
     * field does not end a suggestion.
     *
     * @param {Object} snapshot
     * @param {string} snapshot.fieldKey which field was checked
     * @param {Issue[]} snapshot.issues its current suggestions
     * @param {(text: string) => boolean} snapshot.hasSegment whether `text` is
     *   still a segment of the field
     * @param {((start: number) => (string | undefined))|undefined} snapshot.segmentAt
     *   the text of the segment now starting at the offset, when known
     * @param {((text: string) => boolean)|undefined} snapshot.isChecked whether
     *   the segment `text` has been checked (its suggestions are in); without
     *   it, every segment counts as checked
     */
    observe({ fieldKey, issues, hasSegment, segmentAt, isChecked }) {
      const present = new Set((issues ?? []).map(identityOf));
      for (const [identity, record] of [...records]) {
        if (record.fieldKey !== fieldKey || record.held) continue;
        if (present.has(identity)) {
          // Its own text is back (undo): forget where typing had moved it.
          if (record.move?.edit) record.move = null;
          continue;
        }
        // The fix being applied changed the paragraph: the card's "applied"
        // may still be on its way, the record closes as applied now.
        if (record.applying) {
          close(identity, record, "applied");
          continue;
        }
        if (record.move) {
          if (present.has(record.move.to)) {
            carry(identity, record);
            continue;
          }
          // The field may show the new text before the checker knows the
          // carried suggestion in it (fix-applied comes after the fix).
          if (!record.move.edit) {
            if (now() - record.move.at < CARRY_WAIT_MS) continue;
            record.move = null;
          }
        }
        // Where the suggestion is now: in its own paragraph, or in the one
        // the user's typing moved it to.
        const at = record.move ?? record;
        if (hasSegment?.(at.segmentText)) {
          // The paragraph is there without the suggestion: the check dropped
          // it — for a moved one, once the new text is checked at all.
          if (at === record || (isChecked?.(at.segmentText) ?? true)) close(identity, record, "rechecked");
          continue;
        }
        // The paragraph changed: an edit that touched the suggestion ends
        // it, any other moves it along until the check of the new text.
        const newText = segmentAt?.(record.segmentStart) ?? null;
        const span = newText == null ? null : followEdit(at.segmentText, newText, at);
        if (!span) {
          close(identity, record, "edited", newText);
          continue;
        }
        const to = identityOf({ ...record, segmentText: newText, ...span });
        record.move = { edit: true, to, segmentText: newText, ...span, at: now() };
        if (present.has(to)) carry(identity, record);
        else if (hasSegment?.(newText) && (isChecked?.(newText) ?? true)) close(identity, record, "rechecked");
      }
      for (const issue of issues ?? []) if (!records.has(identityOf(issue))) open(issue, fieldKey);
    },

    /**
     * The user closed the suggestion's life: `applied`, `ignored`,
     * `dictionary` or `wrong`; `extra` (e.g. `{ reason }`) goes into the report.
     */
    resolve(identity, outcome, extra = {}) {
      const [current, record] = lookup(identity);
      if (!record) return;
      close(current, record, outcome, null, extra);
    },

    /**
     * The card marked the suggestion as wrong and asks why: the record stays
     * open (no check closes it) until `resolve`, `release` or `flush`. Called
     * again when the user picks a reason.
     */
    hold(identity, { reason = null } = {}) {
      const [, record] = lookup(identity);
      if (record) record.held = { reason };
    },

    /** "Rückgängig" on the card: the suggestion is back, the record open as before. */
    release(identity) {
      const [, record] = lookup(identity);
      if (record) record.held = null;
    },

    /**
     * The card is about to apply the suggestion (before `apply_fix`, which
     * changes the field while it runs): when the paragraph changes, the
     * record closes as applied, and the `carried` suggestions (`applyPlan`)
     * keep their records under their new identities.
     */
    applying(identity, carried = []) {
      const [, record] = lookup(identity);
      if (record) record.applying = true;
      for (const move of carried) {
        const [, other] = lookup(move.from);
        if (other) other.move = { ...move, at: now() };
      }
    },

    /** The fix failed: the field is unchanged, the marks of `applying` go. */
    applyFailed(identity, carried = []) {
      const [, record] = lookup(identity);
      if (record) record.applying = false;
      for (const move of carried) {
        const [, other] = lookup(move.from);
        if (other) other.move = null;
      }
    },

    /** The card opened for the suggestion; `explained` when the explanation was shown too. */
    seen(identity, { explained = false } = {}) {
      const [, record] = lookup(identity);
      if (!record) return;
      record.cardOpened = true;
      if (explained) record.explained = true;
    },

    /** The app quits: every record still open is reported as `unresolved`. */
    flush() {
      for (const [identity, record] of [...records]) {
        if (record.held) close(identity, record, "wrong", null, { reason: record.held.reason });
        else close(identity, record, "unresolved");
      }
    },
  };
}
