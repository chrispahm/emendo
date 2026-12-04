// How a field's text is cut into the pieces the checker sends and caches
// ("segments"), and the text around them the model gets as context. All
// offsets are UTF-16 (JavaScript string indices = Accessibility API units).
import { SENTENCE_BREAK } from "./sentence-verdicts.js";

/** Paragraphs longer than this are split into groups of sentences… */
const LONG_PARAGRAPH = 600;
/** …of about this size, so an edit re-checks only its own sentences. */
const SEGMENT_TARGET = 300;
/**
 * Lines this short (a salutation, a list item, "Ihre Zugangsdaten:") are
 * checked together with the lines next to them: on their own the model took
 * the list item "- im Intranet," for a broken sentence and capitalized it,
 * while the same item checked with its neighbour was left alone.
 */
const SHORT_LINE = 80;
const LIST_ITEM = /^\s*(?:[-–—•*▪◦·]|\d{1,3}[.)]|[a-zA-Z][.)])\s/u;
/** A single line break, not an empty line, between two lines. */
const LINE_BREAK = /^(?:\r\n|[\n\r\u2029])$/u;
/** Text around a segment that the model gets to judge it in context. */
const CONTEXT_BEFORE = 2_000;
const CONTEXT_AFTER = 1_000;

// Keep in sync with is_paragraph_separator() in src-tauri/src/platform/macos.rs.
const SEPARATORS = new Set(["\n", "\r", "\u0007", "\u000c", "\u2029"]);

export function splitParagraphs(text, offset = 0) {
  const paragraphs = [];
  let start = 0;
  for (let i = 0; i <= text.length; i++) {
    if (i === text.length || SEPARATORS.has(text[i])) {
      if (i > start) paragraphs.push({ start: offset + start, text: text.slice(start, i) });
      start = i + 1;
    }
  }
  return paragraphs;
}

/** Splits a long paragraph into groups of whole sentences. */
export function splitLong(paragraph) {
  const { text } = paragraph;
  if (text.length <= LONG_PARAGRAPH) return [paragraph];
  const cuts = [...text.matchAll(SENTENCE_BREAK)].map((match) => match.index + match[0].length);
  const segments = [];
  let start = 0;
  for (const cut of [...cuts, text.length]) {
    if (cut - start >= SEGMENT_TARGET || cut === text.length) {
      if (cut > start) segments.push({ start: paragraph.start + start, text: text.slice(start, cut) });
      start = cut;
    }
  }
  return segments;
}

const joinable = (line, next) =>
  line.text.length <= SHORT_LINE || next.text.length <= SHORT_LINE || LIST_ITEM.test(line.text) || LIST_ITEM.test(next.text);

/**
 * Joins lines separated by a single line break into one block when one of
 * them is short or a list item, up to LONG_PARAGRAPH characters. Empty lines,
 * table cells and page breaks still separate.
 */
export function joinLines(text, paragraphs, offset = 0) {
  const blocks = [];
  let block = null;
  let last = null;
  for (const line of paragraphs) {
    const gap = last && text.slice(last.start + last.text.length - offset, line.start - offset);
    const end = line.start + line.text.length;
    if (block && LINE_BREAK.test(gap) && joinable(last, line) && end - block.start <= LONG_PARAGRAPH) {
      block.text = text.slice(block.start - offset, end - offset);
    } else {
      block = { start: line.start, text: line.text };
      blocks.push(block);
    }
    last = line;
  }
  return blocks;
}

/**
 * The segments of `text`. With `blocks`, short lines are joined (see
 * joinLines); only for whole texts, since large fields are merged paragraph
 * by paragraph (see checker.js).
 */
export function splitSegments(text, offset = 0, { blocks = false } = {}) {
  const paragraphs = splitParagraphs(text, offset);
  return (blocks ? joinLines(text, paragraphs, offset) : paragraphs).flatMap(splitLong);
}

/**
 * The segments of `text` after a rewrite replaced its `oldLength` characters
 * at `at` with `newText`: those the new text touches, each with the new
 * text's range in it. A rewrite of part of a sentence (or of several
 * paragraphs) is no sentence of its own: the checker locks the sentences it
 * ends up in (see checker.js `accepted`).
 */
export function rewrittenSegments(text, at, oldLength, newText, options) {
  const after = text.slice(0, at) + newText + text.slice(at + oldLength);
  const end = at + newText.length;
  return splitSegments(after, 0, options)
    .filter((segment) => segment.start <= end && at <= segment.start + segment.text.length)
    .map((segment) => ({
      text: segment.text,
      range: { start: Math.max(0, at - segment.start), end: Math.min(segment.text.length, end - segment.start) },
    }));
}

/**
 * The text before `start` and after `end` in `text`, at most CONTEXT_BEFORE
 * and CONTEXT_AFTER characters, cut at a line break (or else a space) so it
 * starts and ends with whole lines or words. The separators next to the
 * segment are kept: the model sees it in its place (see check_message).
 */
export function contextAround(text, start, end) {
  let before = text.slice(Math.max(0, start - CONTEXT_BEFORE), start);
  if (start > CONTEXT_BEFORE) before = before.slice(cleanStart(before));
  let after = text.slice(end, end + CONTEXT_AFTER);
  if (end + CONTEXT_AFTER < text.length) after = after.slice(0, cleanEnd(after));
  return { before, after };
}

function cleanStart(text) {
  const line = text.search(/[\n\r\u2029]/u);
  if (line >= 0) return line + 1;
  const space = text.indexOf(" ");
  return space >= 0 ? space + 1 : 0;
}

function cleanEnd(text) {
  const line = Math.max(text.lastIndexOf("\n"), text.lastIndexOf("\r"), text.lastIndexOf("\u2029"));
  if (line >= 0) return line;
  const space = text.lastIndexOf(" ");
  return space >= 0 ? space : text.length;
}

/**
 * Context for a field whose full text is unknown (large fields): the known
 * segments next to `start..end`, nearest first, up to the same limits.
 */
export function contextFromSegments(segments, start, end) {
  const before = [];
  let size = 0;
  for (const segment of [...segments].reverse()) {
    if (segment.start + segment.text.length > start) continue;
    if (size + segment.text.length > CONTEXT_BEFORE) break;
    before.unshift(segment.text);
    size += segment.text.length + 1;
  }
  const after = [];
  size = 0;
  for (const segment of segments) {
    if (segment.start < end) continue;
    if (size + segment.text.length > CONTEXT_AFTER) break;
    after.push(segment.text);
    size += segment.text.length + 1;
  }
  return { before: before.length ? `${before.join("\n")}\n` : "", after: after.length ? `\n${after.join("\n")}` : "" };
}

/** Fast 53-bit string hash (cyrb53); cache keys never hold the text itself. */
export function hash(text) {
  let h1 = 0xdeadbeef;
  let h2 = 0x41c6ce57;
  for (let i = 0; i < text.length; i++) {
    const ch = text.charCodeAt(i);
    h1 = Math.imul(h1 ^ ch, 2654435761);
    h2 = Math.imul(h2 ^ ch, 1597334677);
  }
  h1 = Math.imul(h1 ^ (h1 >>> 16), 2246822507) ^ Math.imul(h2 ^ (h2 >>> 13), 3266489909);
  h2 = Math.imul(h2 ^ (h2 >>> 16), 2246822507) ^ Math.imul(h1 ^ (h1 >>> 13), 3266489909);
  return (4294967296 * (2097151 & h2) + (h1 >>> 0)).toString(36);
}
