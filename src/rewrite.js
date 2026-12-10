// The rewrite card at a selection: what "Improve" applies (the suggestions
// already found, no request), the word diff shown for the model's rewrites,
// and the target languages of a translation. Pure functions, tested with
// `npm test`.

import { doubledWords } from "./findings.js";
import { identityOf, outcomeIssue } from "./outcomes.js";

/** Longest selection (characters) the model is asked to rewrite. */
export const REWRITE_LIMIT = 5_000;

/** The built-in tab that applies the existing suggestions. */
export const IMPROVE = "improve";

/** Whether a selection deserves the handle: at least one word. */
export function isRewritable(text) {
  return /\p{L}{2,}/u.test(text || "");
}

/**
 * What the "Improve" shortcut works on in `field` (a field-update): the
 * selection, or without one the paragraph with the caret; `null` when
 * there is neither (or the selection is too long to have been read).
 */
export function improveTarget(field) {
  const range = field?.selection;
  if (range && range.end > range.start) {
    return field.selectedText == null ? null : { start: range.start, end: range.end, text: field.selectedText };
  }
  const paragraph = field?.paragraph;
  if (!paragraph?.text.trim()) return null;
  return { start: paragraph.start, end: paragraph.start + paragraph.text.length, text: paragraph.text };
}

/**
 * The suggestions "Improve" applies to `selection` ({ start, end, text } in
 * field offsets): those with a replacement that lie wholly inside it and
 * still match its text. Of overlapping ones (a word fix inside a rewritten
 * sentence) the smaller, more specific one wins. A suggestion that would
 * double a word together with those already taken ("das das") is left out.
 * Returns the edits relative to the selection, in text order, and the
 * improved text.
 */
export function improveSelection(selection, issues) {
  const candidates = [];
  for (const issue of issues) {
    if (issue.replacement == null) continue;
    const start = issue.segmentStart + issue.start - selection.start;
    const end = issue.segmentStart + issue.end - selection.start;
    if (start < 0 || end > selection.text.length) continue;
    if (selection.text.slice(start, end) !== issue.segmentText.slice(issue.start, issue.end)) continue;
    candidates.push({ issue, start, end, replacement: issue.replacement });
  }
  candidates.sort((a, b) => a.end - a.start - (b.end - b.start) || a.start - b.start);
  const edits = [];
  const doubled = doubledWords(selection.text);
  for (const edit of candidates) {
    if (edits.some((other) => edit.start < other.end && other.start < edit.end)) continue;
    if (doubledWords(applyEdits(selection.text, [...edits, edit])) > doubled) continue;
    edits.push(edit);
  }
  edits.sort((a, b) => a.start - b.start);
  return { edits, text: applyEdits(selection.text, edits) };
}

/** `text` with non-overlapping `edits` ({ start, end, replacement }) applied. */
export function applyEdits(text, edits) {
  let result = "";
  let at = 0;
  for (const edit of [...edits].sort((a, b) => a.start - b.start)) {
    result += text.slice(at, edit.start) + edit.replacement;
    at = edit.end;
  }
  return result + text.slice(at);
}

/**
 * How to apply the chosen suggestions one by one, so each replaces only its
 * own words (the formatting of the rest stays): back to front, so earlier
 * offsets stay valid, each with the text its segment has by then (the app
 * only replaces a segment that reads exactly so). `all` are the suggestions
 * shown, for what the checker keeps of each changed segment.
 *
 * `dismissed` are suggestions the user deselected in the card: they count
 * as ignored, so none is carried into the new text.
 *
 * Returns `steps` (arguments of `apply_fix`, in order), `segments` (one
 * `fix-applied` message per changed segment) and `outcomes`: the identities
 * of the fixes, for the outcome tracker's `applying`, the suggestions
 * carried into the new texts (see `applyPlan` in outcomes.js), the
 * identities of the dismissed ones (`ignored`), and where to ignore them
 * (`dismissed`, `issue-ignored` messages): in the text as it reads now and,
 * where a fix changes their segment, in its new text, so a re-check there
 * does not bring them back.
 */
export function fixPlan(chosen, all, dismissed = []) {
  const bySegment = new Map();
  for (const issue of chosen) {
    const id = `${issue.segmentStart}\u0000${issue.segmentText}`;
    if (!bySegment.has(id)) bySegment.set(id, []);
    bySegment.get(id).push(issue);
  }
  const steps = [];
  const segments = [];
  const carried = [];
  // Later segments first: replacing in them does not move earlier ones.
  const ordered = [...bySegment.values()].sort((a, b) => b[0].segmentStart - a[0].segmentStart);
  for (const fixes of ordered) {
    const { segmentStart, segmentText } = fixes[0];
    let text = segmentText;
    for (const fix of [...fixes].sort((a, b) => b.start - a.start)) {
      steps.push({ segmentStart, segmentText: text, start: fix.start, end: fix.end, replacement: fix.replacement });
      text = text.slice(0, fix.start) + fix.replacement + text.slice(fix.end);
    }
    const shift = (offset) => offset + fixes.filter((fix) => fix.end <= offset).reduce((sum, fix) => sum + fix.replacement.length - (fix.end - fix.start), 0);
    const survivors = all
      .filter((other) => other.segmentStart === segmentStart && other.segmentText === segmentText && !fixes.includes(other) && !dismissed.includes(other))
      .filter((other) => fixes.every((fix) => other.end <= fix.start || other.start >= fix.end));
    const remaining = survivors.map(({ segmentStart: _start, segmentText: _text, key: _key, ...other }) => ({ ...other, start: shift(other.start), end: shift(other.end) }));
    for (const other of survivors) {
      const start = shift(other.start);
      const end = shift(other.end);
      carried.push({
        from: identityOf(outcomeIssue(other)),
        to: identityOf(outcomeIssue({ ...other, segmentText: text, start, end })),
        segmentText: text,
        start,
        end,
      });
    }
    // Where the replacements ended up in the new text.
    const accepted = fixes.map((fix) => ({ start: shift(fix.start), end: shift(fix.start) + fix.replacement.length }));
    segments.push({ segmentStart, oldText: segmentText, newText: text, remaining, accepted });
  }
  const where = (issue, segmentText, start, end) => ({ segmentText, start, end, replacement: issue.replacement });
  const ignoredAt = dismissed.map((issue) => where(issue, issue.segmentText, issue.start, issue.end));
  for (const issue of dismissed) {
    const segment = segments.find((s) => s.segmentStart === issue.segmentStart && s.oldText === issue.segmentText);
    if (!segment) continue;
    const fixes = bySegment.get(`${issue.segmentStart}\u0000${issue.segmentText}`);
    if (!fixes.every((fix) => issue.end <= fix.start || issue.start >= fix.end)) continue;
    const delta = fixes.filter((fix) => fix.end <= issue.start).reduce((sum, fix) => sum + fix.replacement.length - (fix.end - fix.start), 0);
    ignoredAt.push(where(issue, segment.newText, issue.start + delta, issue.end + delta));
  }
  const identities = (issues) => issues.map((issue) => identityOf(outcomeIssue(issue)));
  return { steps, segments, outcomes: { applied: identities(chosen), carried, ignored: identities(dismissed), dismissed: ignoredAt } };
}

/** A paragraph break, with the spaces before it and blank lines after it. */
const SEPARATOR = /[ \t]*(?:\r\n|\r|\n)(?:[ \t]*(?:\r\n|\r|\n))*/g;

/** `text` as paragraphs and the breaks between them, and the breaks before and after them all. */
function paragraphsOf(text) {
  const parts = [];
  const breaks = [];
  let at = 0;
  for (const match of text.matchAll(SEPARATOR)) {
    parts.push(text.slice(at, match.index));
    breaks.push(match[0]);
    at = match.index + match[0].length;
  }
  parts.push(text.slice(at));
  const lead = parts[0] === "" && breaks.length ? (parts.shift(), breaks.shift()) : "";
  const trail = parts[parts.length - 1] === "" && breaks.length ? (parts.pop(), breaks.pop()) : "";
  return { lead, parts, breaks, trail };
}

/**
 * A model's rewrite of `original` (the selection) with the selection's
 * paragraph breaks: the model answers with \n, fields may hold \r (Word,
 * Outlook) or \r\n, and a break written differently does not read back as
 * written (on Windows, only the last paragraph got replaced). With as many
 * paragraphs as the selection, each break is the selection's own (a line
 * holding a space included); with another number, every line break is the
 * selection's kind. The breaks before the first and after the last
 * paragraph are the selection's. A selection of one line leaves the answer
 * as it is.
 *
 * @param {string} original the selected text
 * @param {string} output the model's answer
 * @returns {string}
 */
export function matchLineBreaks(original, output) {
  const kind = original.match(/\r\n|\r|\n/)?.[0];
  if (!kind || !output) return output;
  const before = paragraphsOf(original);
  const after = paragraphsOf(output);
  const breaks =
    after.parts.length === before.parts.length ? before.breaks : after.breaks.map((line) => line.replace(/\r\n|\r|\n/g, kind));
  return before.lead + after.parts.map((part, i) => (i ? breaks[i - 1] : "") + part).join("") + before.trail;
}

/** Words, the spaces between them and punctuation, as diff tokens. */
function tokens(text) {
  return text.match(/\s+|[\p{L}\p{N}\p{M}_'’-]+|./gsu) || [];
}

/**
 * Word diff from `before` to `after`: runs of { type: "same" | "del" | "ins",
 * text }. Long texts fall back to one replacement, as the table would be big.
 */
export function wordDiff(before, after) {
  const a = tokens(before);
  const b = tokens(after);
  if (a.length * b.length > 4_000_000) {
    return [before && { type: "del", text: before }, after && { type: "ins", text: after }].filter(Boolean);
  }
  // Longest common subsequence, filled from the end.
  const width = b.length + 1;
  const lcs = new Uint32Array((a.length + 1) * width);
  for (let i = a.length - 1; i >= 0; i--) {
    for (let j = b.length - 1; j >= 0; j--) {
      lcs[i * width + j] = a[i] === b[j] ? lcs[(i + 1) * width + j + 1] + 1 : Math.max(lcs[(i + 1) * width + j], lcs[i * width + j + 1]);
    }
  }
  const runs = [];
  const push = (type, text) => {
    const last = runs[runs.length - 1];
    if (last?.type === type) last.text += text;
    else runs.push({ type, text });
  };
  let i = 0;
  let j = 0;
  while (i < a.length && j < b.length) {
    if (a[i] === b[j]) {
      push("same", a[i]);
      i++;
      j++;
    } else if (lcs[(i + 1) * width + j] >= lcs[i * width + j + 1]) push("del", a[i++]);
    else push("ins", b[j++]);
  }
  while (i < a.length) push("del", a[i++]);
  while (j < b.length) push("ins", b[j++]);
  // A space alone between two changes reads better as part of them.
  for (let k = 1; k < runs.length - 1; k++) {
    if (runs[k].type === "same" && /^\s+$/.test(runs[k].text) && runs[k - 1].type !== "same" && runs[k + 1].type !== "same") {
      runs.splice(k, 1, { type: "del", text: runs[k].text }, { type: "ins", text: runs[k].text });
    }
  }
  return mergeRuns(runs);
}

/** Groups each stretch of changes as all deletions, then all insertions. */
function mergeRuns(runs) {
  const merged = [];
  let del = "";
  let ins = "";
  const flush = () => {
    if (del) merged.push({ type: "del", text: del });
    if (ins) merged.push({ type: "ins", text: ins });
    del = ins = "";
  };
  for (const run of runs) {
    if (run.type === "del") del += run.text;
    else if (run.type === "ins") ins += run.text;
    else {
      flush();
      merged.push(run);
    }
  }
  flush();
  return merged;
}

/**
 * The one outcome of a rewrite card session, by priority: applied (the fix was
 * written), then copied, then retried (another output replaced this one), then
 * closed. `null` when nothing was ever shown.
 */
export function rewriteOutcome(events) {
  if (!events?.includes("shown")) return null;
  for (const outcome of ["applied", "copied", "retried", "closed"]) {
    if (events.includes(outcome)) return outcome;
  }
  return null;
}

/** Target languages of a translation, as BCP 47 codes: the official languages of the EU (English in two variants), and Ukrainian. */
export const TARGET_LANGUAGES = ["bg", "cs", "da", "de", "el", "en-US", "en-GB", "es", "et", "fi", "fr", "ga", "hr", "hu", "it", "lt", "lv", "mt", "nl", "pl", "pt", "ro", "sk", "sl", "sv", "uk"];

/** A modes prompt asks for a target language when it says `{language}`. */
export const needsLanguage = (prompt) => prompt.includes("{language}");

/** The prompt with `{language}` replaced by the language's English name (for the model). */
export function fillLanguage(prompt, code) {
  const name = new Intl.DisplayNames(["en"], { type: "language" }).of(code) || code;
  return prompt.replaceAll("{language}", name);
}

const GERMAN = /\b(und|der|die|das|ist|nicht|ich|wir|sie|mit|auf|für|ein|eine|dass|wird|werden|auch|oder|zu|im|den|dem|des)\b|[äöüß]/giu;

/** Where a translation goes when none was chosen yet: German text to English, everything else to German. */
export function defaultTarget(text) {
  const words = (text.match(/\p{L}+/gu) || []).length;
  const german = (text.match(GERMAN) || []).length;
  return words && german / words > 0.08 ? "en-US" : "de";
}

/** The built-in tab that writes what the selection (a note) asks for. */
export const COMPOSE = "compose";

/** Where the note stands in the context (COMPOSE_MARKER in lib.rs). */
export const COMPOSE_MARKER = "[[NOTE]]";

/**
 * The field's text as the context of a note: the note itself replaced by
 * COMPOSE_MARKER, cut to `limit` characters around it (half before, half
 * after; what one side does not need the other gets; see get_compose_budget
 * in lib.rs). Returns { context, total, kept }: the characters of the field
 * besides the note, and how many of them were kept. `context` is `null`
 * when the field holds nothing besides the note, or the text read does not
 * have the note where the selection says (the field changed meanwhile, or
 * the text could not be read at its offsets): then the note is sent without
 * context, as a context with the wrong place marked would mislead.
 */
export function composeContext(fieldText, selection, limit) {
  const none = { context: null, total: 0, kept: 0 };
  if (!fieldText || !selection) return none;
  let start = selection.start;
  if (fieldText.slice(start, start + selection.text.length) !== selection.text) {
    // Offsets of the field and of the text read differ (line breaks, a
    // Docs page): take the note where it occurs, if only once.
    start = fieldText.indexOf(selection.text);
    if (start < 0 || fieldText.indexOf(selection.text, start + 1) >= 0) return none;
  }
  let before = fieldText.slice(0, start);
  let after = fieldText.slice(start + selection.text.length);
  const total = before.length + after.length;
  if (!before.trim() && !after.trim()) return none;
  if (limit <= 0) return { context: null, total, kept: 0 };
  const half = Math.floor(limit / 2);
  const keepBefore = Math.min(before.length, Math.max(half, limit - after.length));
  const keepAfter = Math.min(after.length, limit - keepBefore);
  before = (keepBefore < before.length ? "…" : "") + before.slice(before.length - keepBefore);
  after = after.slice(0, keepAfter) + (keepAfter < after.length ? "…" : "");
  return { context: before + COMPOSE_MARKER + after, total, kept: keepBefore + keepAfter };
}

/**
 * A composed text as it replaces the note: with the note's spaces and line
 * breaks before and after it, and with the field's kind of line break (the
 * model answers with \n; Word and Outlook hold \r). `fieldText` is the
 * field's text, for its kind of break when the note has none.
 */
export function composeText(note, output, fieldText = "") {
  const kind = note.match(/\r\n|\r|\n/)?.[0] || fieldText.match(/\r\n|\r|\n/)?.[0] || "\n";
  const lead = note.match(/^\s*/)[0];
  const trail = note.slice(lead.length).match(/\s*$/)[0];
  return lead + output.trim().replace(/\r\n|\r|\n/g, kind) + trail;
}
