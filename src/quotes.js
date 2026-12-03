// Local rules: findings Emendo makes itself, without LanguageTool or the
// model, because they are certain and cost nothing. The checker merges them
// with the others in view(). Pure, tested with `npm test`.

/** The source of a local rule's finding, in the checker's and the tracker's words. */
export const RULE_SOURCE = "rule";

/** A German quote („…) closed with " or ” instead of “. */
export const QUOTE_RULE = "EMENDO_DE_CLOSING_QUOTE";

const DOUBLE_QUOTES = /[„“”"]/g;

/**
 * The German quotes in `text` that are closed with a straight (") or an
 * English closing quote (”): each such closing quote, to be replaced with
 * “. LanguageTool's rule for this works per sentence and misses a quote
 * with a full stop inside („Alpenraum. Entwicklungen seit 1980"); this
 * looks at the next double quote after each „ in the whole segment. When
 * that is another „, which of them is wrong is unclear, and nothing is
 * reported.
 *
 * @param {string} text a segment
 * @returns {Array<{ start: number, end: number, original: string, replacement: string, category: string, message: string, source: string, rule: string }>}
 *   with offsets into `text`
 */
export function quoteIssues(text) {
  const issues = [];
  let open = false;
  for (const match of String(text ?? "").matchAll(DOUBLE_QUOTES)) {
    const quote = match[0];
    if (quote === "„") {
      open = true;
      continue;
    }
    if (!open) continue;
    open = false;
    if (quote === "“") continue;
    issues.push({
      start: match.index,
      end: match.index + 1,
      original: quote,
      replacement: "“",
      category: "correctness",
      message: "Ein mit „ geöffnetes Zitat endet mit “.",
      source: RULE_SOURCE,
      rule: QUOTE_RULE,
    });
  }
  return issues;
}
