// The model judges whole segments (see checker.js), so a typo in one sentence
// re-checks its neighbours too, and the model, given a slightly different
// text, often finds something new in them: a paragraph that was fine gets a
// clarity suggestion for a sentence the user never touched. This remembers
// the model's verdict per sentence: an unchanged sentence keeps the clarity
// suggestions it had (none, if it had none). Correctness findings stay open,
// so a real error the model missed the first time still shows up, and so do
// style findings: whether a sentence's tone fits depends on the others (after
// "Hallo Frau Büttner, wir möchten Sie…" an unchanged "kennst du schon" is
// wrong, though it was fine while the mail said "dich").
//
// A sentence the user took over from a suggestion (or a rewrite) is marked
// as accepted: the model proposed it, so it must not judge it again and
// suggest the next change, or the old wording back.

/** A sentence end followed by the start of the next sentence. */
export const SENTENCE_BREAK = /[.!?…][)"'»«“”’]*\s+(?=[\p{Lu}\d„"(»«])/gu;
/** Categories whose new findings in unchanged sentences are shown anyway. */
const OPEN_CATEGORIES = new Set(["correctness", "style"]);
const LIMIT = 15_000;

/** The sentences of `text`, without surrounding white space (offsets into `text`). */
export function splitSentences(text) {
  const cuts = [0, ...[...text.matchAll(SENTENCE_BREAK)].map((match) => match.index + match[0].length), text.length];
  const sentences = [];
  for (let i = 0; i + 1 < cuts.length; i++) {
    const part = text.slice(cuts[i], cuts[i + 1]);
    const start = cuts[i] + (part.length - part.trimStart().length);
    const end = cuts[i] + part.trimEnd().length;
    if (end > start) sentences.push({ start, end });
  }
  return sentences;
}

/** The sentence an issue starts in (white space before a sentence counts as its own). */
function ownerIndex(sentences, offset) {
  let index = 0;
  while (index + 1 < sentences.length && sentences[index + 1].start <= offset) index++;
  return index;
}

/** The sentence an issue starts in, and the issue's offsets relative to it. */
export function anchor(text, issue) {
  const sentences = splitSentences(text);
  if (!sentences.length) return { sentence: text, start: issue.start, end: issue.end };
  const { start, end } = sentences[ownerIndex(sentences, issue.start)];
  return { sentence: text.slice(start, end), start: issue.start - start, end: issue.end - start };
}

/** Verdict entry that marks a sentence the user accepted; it is no suggestion. */
const ACCEPTED = { accepted: true };
const isAccepted = (entry) => Boolean(entry?.some((issue) => issue.accepted));
const frozen = (issue) => !OPEN_CATEGORIES.has(issue.category);
const sameSuggestion = (a, b) => a.start < b.end && b.start < a.end && a.category === b.category;

/** `keyOf(text)` gives the cache key of a text (it covers model and prompts). */
export function createVerdicts({ keyOf }) {
  // Sentence key -> the clarity suggestions shown for it, with
  // offsets relative to the sentence and the key of the text they replace.
  const verdicts = new Map();

  function remember(key, issues) {
    verdicts.delete(key);
    verdicts.set(key, issues);
    if (verdicts.size > LIMIT) verdicts.delete(verdicts.keys().next().value);
  }

  return {
    /**
     * The model's answer for segment `text`, with clarity findings in
     * sentences it judged before replaced by its earlier verdict.
     * `store: false` for previews of a running check.
     */
    stabilize(text, issues, { store = true } = {}) {
      const sentences = splitSentences(text).map((s) => {
        const key = keyOf(text.slice(s.start, s.end));
        return { ...s, key, earlier: verdicts.get(key) };
      });
      const touched = (issue) => sentences.filter((s) => issue.start < s.end && s.start < issue.end);
      const judged = (issue) => {
        const spanned = touched(issue);
        return spanned.length > 0 && spanned.every((s) => s.earlier);
      };
      const accepted = (issue) => {
        const spanned = touched(issue);
        return spanned.length > 0 && spanned.every((s) => isAccepted(s.earlier));
      };
      const kept = issues.filter((issue) => !accepted(issue) && (!frozen(issue) || !judged(issue)));
      const restored = sentences.flatMap((s) =>
        (s.earlier || []).filter((issue) => !issue.accepted).flatMap(({ check, ...issue }) => {
          const shifted = { ...issue, start: s.start + issue.start, end: s.start + issue.end };
          const intact = shifted.end <= text.length && keyOf(text.slice(shifted.start, shifted.end)) === check && judged(shifted);
          return intact && !kept.some((other) => sameSuggestion(other, shifted)) ? [shifted] : [];
        }),
      );
      const result = [...kept, ...restored].sort((a, b) => a.start - b.start);
      if (store && sentences.length) {
        const own = sentences.map(() => []);
        for (const issue of result.filter(frozen)) {
          const index = ownerIndex(sentences, issue.start);
          const { start } = sentences[index];
          own[index].push({ ...issue, start: issue.start - start, end: issue.end - start, check: keyOf(text.slice(issue.start, issue.end)) });
        }
        sentences.forEach((s, i) => remember(s.key, isAccepted(s.earlier) ? [ACCEPTED, ...own[i]] : own[i]));
      }
      return { issues: result, dropped: issues.length - kept.length, restored: restored.length };
    },

    /**
     * The user took `text` over from a suggestion: its sentences (only those
     * touching `ranges`, if given) are not judged by the model again.
     */
    accept(text, ranges) {
      for (const s of splitSentences(text)) {
        if (ranges && !ranges.some((r) => r.start <= s.end && s.start <= r.end)) continue;
        const key = keyOf(text.slice(s.start, s.end));
        remember(key, [ACCEPTED, ...(verdicts.get(key) || []).filter((issue) => !issue.accepted)]);
      }
    },

    /** The user asked for a fresh check of `text`: its sentences lose their verdicts, accepted marks included. */
    forget(text) {
      for (const s of splitSentences(text)) verdicts.delete(keyOf(text.slice(s.start, s.end)));
    },

    /** [key, issues] pairs, for persisting. */
    entries() {
      return [...verdicts];
    },

    load(entries) {
      for (const [key, issues] of entries) if (!verdicts.has(key)) remember(key, issues);
    },
  };
}
