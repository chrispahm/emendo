// LanguageTool checks each paragraph on its own (see checker.js), so it takes
// every paragraph start for a sentence start. Given the paragraph before, it
// knows better: after "Liebe Kolleginnen," or a list's "folgende Punkte:" the
// next paragraph goes on in lower case. This applies its rule ourselves.

/** Paragraphs this far apart have only separators (or empty lines) between them. */
const MAX_GAP = 4;
/** Like LanguageTool: a paragraph ending this way is continued by the next. */
const UNFINISHED = /[,:;]\s*$/u;

/**
 * Whether `issue` (offsets relative to `segment`) only capitalizes the first
 * word of a paragraph that continues `previous`, the segment before it.
 */
export function capitalizesContinuation(issue, segment, previous) {
  if (issue.start !== 0 || !previous) return false;
  const original = segment.text.slice(issue.start, issue.end);
  if (!original || issue.replacement !== original[0].toUpperCase() + original.slice(1)) return false;
  const gap = segment.start - (previous.start + previous.text.length);
  return gap >= 0 && gap <= MAX_GAP && UNFINISHED.test(previous.text);
}
