// The settle of LanguageTool's findings, and the doubled-word check every
// suggestion passes: the pure core of what the checker's settleFindings does
// with a segment's cached findings and the model's verdicts. No bridge here,
// so it stays testable in node: the checker stores `issues` in its cache and
// reports `rejected` through `onVerdicts`.
/**
 * Settles one segment's cached LanguageTool findings with the model's
 * verdicts: the findings the model found wrong are dropped (the text is
 * right as written), the others are shown, with the model's correction when
 * it has one.
 *
 * @param {string} text the segment the findings were found in
 * @param {object[]} issues the cached findings (`start`/`end` into `text`)
 * @param {object[]} judged the findings this round was judged for (a subset
 *   of `issues`, by reference)
 * @param {object[]} verdicts the model's verdicts, aligned with `judged`
 *   (shorter when the verification failed)
 * @returns {{ issues: object[], rejected: Array<{ segment: string, rule: string | null, original: string, replacement: string | null }> }}
 *   `issues` is the new list for the cache: the kept findings, stamped with
 *   their verdict — "kept" when the model judged them, "unjudged" without a
 *   verdict, "pending" while the model has yet to judge them. `rejected` are
 *   the findings the model dropped, as the `verify-verdict` report knows
 *   them (rule and replacement as LanguageTool had them, `null` when
 *   missing).
 */
export function settleFindings(text, issues, judged, verdicts) {
  const settled = [];
  const rejected = [];
  for (const issue of issues || []) {
    const index = (judged || []).indexOf(issue);
    if (index < 0) {
      // Judged earlier, or still awaiting the verdict: only the latter
      // gets the stamp, a settled finding keeps its verdict.
      settled.push(issue.unverified && !issue.verdict ? { ...issue, verdict: "pending" } : issue);
      continue;
    }
    const verdict = verdicts?.[index];
    if (verdict?.ok) {
      // The text is right as written: drop the finding and report it.
      rejected.push({
        segment: text,
        rule: issue.rule ?? null,
        original: text.slice(issue.start, issue.end),
        replacement: issue.replacement ?? null,
      });
      continue;
    }
    const { unverified, ...shown } = issue;
    shown.verdict = verdict ? "kept" : "unjudged";
    const replacement = verdict?.replacement?.trim();
    settled.push(
      replacement && replacement !== text.slice(issue.start, issue.end) ? { ...shown, replacement } : shown,
    );
  }
  return { issues: settled, rejected };
}

/** A word repeated right after itself ("this this"), in any case. */
const DOUBLED = /(?<![\p{L}\p{N}])(\p{L}+)\s+\1(?![\p{L}\p{N}])/giu;

/**
 * How many words in `text` follow themselves ("this this"; "das, das" is
 * not one).
 *
 * @param {string} text
 * @returns {number}
 */
export function doubledWords(text) {
  return (String(text ?? "").match(DOUBLED) || []).length;
}

/**
 * Whether applying `issue` (`start`/`end` into `text`, `replacement`) would
 * leave a word doubled that was not doubled before: "hope know" → "hope
 * this" in front of "this fits". Such a suggestion is wrong whoever made it,
 * and the checker does not show it. A doubling the text already has ("had
 * had") does not count.
 *
 * @param {string} text the segment
 * @param {{ start: number, end: number, replacement?: string | null }} issue
 * @returns {boolean}
 */
export function doublesWord(text, issue) {
  if (issue?.replacement == null) return false;
  const after = text.slice(0, issue.start) + issue.replacement + text.slice(issue.end);
  return doubledWords(after) > doubledWords(text);
}
