// Suggestions the user marked as wrong ("Ist falsch" on the card): the
// stored case, the key that hides it again, and what the card and the
// settings offer for it. Pure: no bridge, no window.
import { hash } from "./segments.js";
import { anchor } from "./sentence-verdicts.js";

/** The optional reasons, as the card offers them and telemetry reports them. */
export const REASONS = Object.freeze(["already_correct", "makes_it_wrong", "style"]);

/** From this many marks in different sentences a LanguageTool rule is offered for turning off. */
const RULE_OFFER_MIN = 3;

/**
 * @typedef {Object} WrongSuggestion
 * @property {string} sentence the sentence the span is in
 * @property {number} start offset of the span in `sentence`
 * @property {number} end
 * @property {string} original
 * @property {string} replacement
 * @property {string|null} reason one of REASONS, or null
 * @property {string|null} category
 * @property {"llm"|"lt"} source
 * @property {string|null} rule the LanguageTool rule
 * @property {boolean} spelling a spelling finding
 * @property {string} at when it was marked (ISO time)
 */

/**
 * The case to store for a suggestion as the checker's `view()` shows it.
 *
 * @param {Object} viewIssue
 * @param {string} nowIso
 * @returns {WrongSuggestion}
 */
export function wrongEntry(viewIssue, nowIso) {
  const { sentence, start, end } = anchor(viewIssue.segmentText, viewIssue);
  return {
    sentence,
    start,
    end,
    // From the segment: a suggestion may reach past its sentence's end.
    original: viewIssue.segmentText.slice(viewIssue.start, viewIssue.end),
    replacement: viewIssue.replacement ?? "",
    reason: null,
    category: viewIssue.category ?? null,
    source: viewIssue.source === "languagetool" ? "lt" : "llm",
    rule: viewIssue.rule ?? null,
    spelling: Boolean(viewIssue.spelling),
    at: nowIso,
  };
}

/** Identifies a stored case independently of server, model and prompts. */
export function wrongKey({ sentence, start, end, replacement }) {
  return `${hash(sentence)}:${sentence.length}:${start}:${end}:${replacement ?? ""}`;
}

/** The key of a suggestion at `start`–`end` of a segment's text. */
export function wrongKeyOf(segmentText, issue) {
  return wrongKey({ ...anchor(segmentText, issue), replacement: issue.replacement });
}

/**
 * Whether the card offers to send the case on purpose: only when extended
 * telemetry (which sends it anyway) is off and there is a server to send to.
 */
export function canOfferExample({ url, extended }) {
  return !extended && typeof url === "string" && url.trim() !== "";
}

/** The fields an example the user sends on purpose carries, as the preview shows them. */
export function exampleReport(viewIssue, reason) {
  return {
    segment: viewIssue.segmentText,
    original: viewIssue.segmentText.slice(viewIssue.start, viewIssue.end),
    replacement: viewIssue.replacement ?? null,
    reason: reason ?? null,
    category: viewIssue.category ?? null,
    source: viewIssue.source === "languagetool" || viewIssue.source === "lt" ? "lt" : "llm",
    rule: viewIssue.rule ?? null,
  };
}

/**
 * LanguageTool rules the settings offer to turn off: marked wrong in at
 * least RULE_OFFER_MIN different sentences, never for spelling findings,
 * not already off.
 *
 * @param {WrongSuggestion[]} entries
 * @param {string[]} disabledRules
 * @returns {Array<{rule: string, count: number}>}
 */
export function ruleOffers(entries, disabledRules) {
  const off = new Set(disabledRules ?? []);
  const sentences = new Map();
  const spelling = new Set();
  for (const entry of entries ?? []) {
    if (entry.source !== "lt" || !entry.rule) continue;
    if (entry.spelling) spelling.add(entry.rule);
    if (!sentences.has(entry.rule)) sentences.set(entry.rule, new Set());
    sentences.get(entry.rule).add(entry.sentence);
  }
  return [...sentences]
    .filter(([rule, seen]) => seen.size >= RULE_OFFER_MIN && !spelling.has(rule) && !off.has(rule))
    .map(([rule, seen]) => ({ rule, count: seen.size }));
}
