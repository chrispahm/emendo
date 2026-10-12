// Segment-based checking engine. Runs in the main window.
//
// Texts are split into paragraphs, and long paragraphs into groups of
// sentences ("segments"). Results are cached per segment, so an edit only
// re-checks the segment that changed. The segment at the caret goes first, but
// only once the sentence being typed is finished (or typing paused). Small
// fields are checked completely; long documents only at the caret until the
// user asks for the whole document. All offsets are UTF-16 (JavaScript string
// indices = Accessibility API units).
import { invoke } from "./bridge.js";

/** Fields up to this length are checked completely without being asked. */
const AUTO_CHECK_LIMIT = 10_000;
/** Paragraphs longer than this are split into groups of sentences… */
const LONG_PARAGRAPH = 600;
/** …of about this size, so an edit re-checks only its own sentences. */
const SEGMENT_TARGET = 300;
/** Consecutive segments are sent together up to this size… */
const CHUNK_CHARS = 1_500;
const CHUNK_SEGMENTS = 8;
/** …and joined with a blank line, so the model sees them as separate. */
const JOINER = "\n\n";
const MAX_PARALLEL = 2;
const CACHE_LIMIT = 5_000;
/** Fields whose state (e.g. a whole-document check) survives switching apps. */
const REMEMBERED_FIELDS = 8;
/** Long documents: only underline suggestions this close to the caret. */
const UNDERLINE_WINDOW = 6_000;
/** While checks fail (e.g. the server is down), retry this often. */
const RETRY_MS = 15_000;
/** An unfinished sentence at the caret is checked after this much idle time. */
const CARET_IDLE_MS = 2_000;

// Keep in sync with is_paragraph_separator() in src-tauri/src/platform/macos.rs.
const SEPARATORS = new Set(["\n", "\r", "\u0007", "\u000c", " "]);
/** A sentence end followed by the start of the next sentence. */
const SENTENCE_BREAK = /[.!?…][)"'»«“”’]*\s+(?=[\p{Lu}\d„"(»«])/gu;
const SENTENCE_FINISHED = /[.!?…:;][)"'»«“”’]*\s*$/u;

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

export function splitSegments(text, offset = 0) {
  return splitParagraphs(text, offset).flatMap(splitLong);
}

/** Headings, numbers and empty table cells are not worth a request. */
function isCheckable(text) {
  return /\p{L}{2,}.*\s.*\p{L}{2,}/u.test(text);
}

function containsCaret(segment, caret) {
  return caret != null && caret >= segment.start && caret <= segment.start + segment.text.length;
}

/** Fast 53-bit string hash (cyrb53); cache keys never hold the text itself. */
function hash(text) {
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

export function createChecker({ debounceMs, onChange, onCacheChange = () => {} }) {
  // fingerprint:hash(segment text) -> issues with segment-relative offsets.
  // The fingerprint covers server, model and prompts, so results of another
  // configuration are never reused.
  const cache = new Map();
  let fingerprint = "";
  const keyOf = (text) => `${fingerprint}:${hash(text)}:${text.length}`;
  const pending = new Set();
  const failed = new Set();
  // Segments of a batch that failed (e.g. the model's answer was cut off)
  // are retried one by one before giving up on them.
  const solo = new Set();
  // Suggestions the user dismissed, keyed by segment text and span, so they
  // stay dismissed when the segment moves.
  const ignored = new Set();
  const ignoreKey = (text, issue) => `${keyOf(text)}:${issue.start}:${issue.end}:${issue.replacement}`;
  // Running requests: id -> { docKey, texts }, cancelled when their text is gone.
  const requests = new Map();
  let nextRequestId = 1;
  const docs = new Map(); // field key -> state, most recently used last
  let doc = null;
  let timer = null;
  let caretTimer = null;
  let inflight = 0;
  let lastError = null;
  let retryTimer = null;

  /** Clears the failure marks and tries the failed segments again. */
  function retry() {
    clearTimeout(retryTimer);
    retryTimer = null;
    failed.clear();
    solo.clear();
    pump();
  }

  const cached = (text) => cache.get(keyOf(text));

  function remember(text, issues) {
    const key = keyOf(text);
    cache.delete(key);
    cache.set(key, issues);
    if (cache.size > CACHE_LIMIT) cache.delete(cache.keys().next().value);
    onCacheChange();
  }

  /** Focus left the field; its state is kept for when the user comes back. */
  function reset() {
    doc = null;
    clearTimeout(timer);
    clearTimeout(caretTimer);
    timer = null;
  }

  /** Segments that should be checked now, in priority order. */
  function scope() {
    if (!doc) return [];
    const checkAll = doc.wholeDocument || (doc.full && doc.length <= AUTO_CHECK_LIMIT);
    return checkAll ? doc.segments : doc.segments.filter((s) => containsCaret(s, doc.caret));
  }

  /**
   * Typing at the end of an unfinished sentence: wait for the sentence to end
   * or for a pause, instead of checking half a sentence on every short stop.
   */
  function caretSegmentReady(segment) {
    if (!containsCaret(segment, doc.caret)) return true;
    const local = doc.caret - segment.start;
    const typingAtEnd = !segment.text.slice(local).trim();
    if (!typingAtEnd || SENTENCE_FINISHED.test(segment.text.slice(0, local))) return true;
    return Date.now() - (doc.editedAt ?? 0) >= CARET_IDLE_MS;
  }

  function wanted(segment) {
    return (
      isCheckable(segment.text) &&
      !cache.has(keyOf(segment.text)) &&
      !pending.has(segment.text) &&
      !failed.has(segment.text) &&
      caretSegmentReady(segment)
    );
  }

  /** Next batch: the first wanted segment (caret first, then onwards) plus its wanted neighbours. */
  function nextGroup() {
    const segments = scope();
    const caretIndex = Math.max(0, segments.findIndex((s) => containsCaret(s, doc.caret)));
    const order = [...segments.keys()].map((i) => (caretIndex + i) % segments.length);
    for (const first of order) {
      if (!wanted(segments[first])) continue;
      const group = [segments[first]];
      if (solo.has(segments[first].text)) return group;
      let size = segments[first].text.length;
      for (let i = first + 1; i < segments.length && group.length < CHUNK_SEGMENTS; i++) {
        const next = segments[i];
        if (!isCheckable(next.text)) continue;
        if (!wanted(next) || solo.has(next.text) || size + next.text.length > CHUNK_CHARS) break;
        group.push(next);
        size += next.text.length;
      }
      return group;
    }
    return null;
  }

  async function checkGroup(group, requestId) {
    const texts = [...new Set(group.map((s) => s.text))];
    const result = await invoke("check_text", { text: texts.join(JOINER), requestId });
    let offset = 0;
    const bounds = texts.map((text) => {
      const range = [offset, offset + text.length];
      offset += text.length + JOINER.length;
      return range;
    });
    const perText = texts.map(() => []);
    for (const issue of result.issues || []) {
      const index = bounds.findIndex(([start, end]) => issue.start >= start && issue.end <= end);
      if (index < 0) continue; // spans two segments
      const [start] = bounds[index];
      perText[index].push({ ...issue, start: issue.start - start, end: issue.end - start });
    }
    texts.forEach((text, i) => remember(text, perText[i]));
  }

  function pump() {
    timer = null;
    if (!doc) return;
    while (inflight < MAX_PARALLEL) {
      const group = nextGroup();
      if (!group) break;
      const requestId = nextRequestId++;
      requests.set(requestId, { docKey: doc.key, texts: group.map((s) => s.text) });
      inflight++;
      group.forEach((s) => pending.add(s.text));
      checkGroup(group, requestId)
        .then(() => {
          lastError = null;
          clearTimeout(retryTimer);
          retryTimer = null;
        })
        .catch((error) => {
          if (String(error) === "cancelled") return;
          console.warn("[emendo] check failed", error);
          if (group.length > 1) {
            group.forEach((s) => solo.add(s.text));
          } else {
            lastError = String(error);
            failed.add(group[0].text);
            if (!retryTimer) retryTimer = setTimeout(retry, RETRY_MS);
          }
        })
        .finally(() => {
          requests.delete(requestId);
          inflight--;
          group.forEach((s) => pending.delete(s.text));
          onChange();
          pump();
        });
    }
    scheduleCaretCheck();
    onChange();
  }

  /** Wakes the queue when an unfinished sentence at the caret has idled long enough. */
  function scheduleCaretCheck() {
    clearTimeout(caretTimer);
    const caretSegment = doc && scope().find((s) => containsCaret(s, doc.caret));
    if (!caretSegment || caretSegmentReady(caretSegment) || !isCheckable(caretSegment.text) || cached(caretSegment.text)) return;
    const wait = (doc.editedAt ?? 0) + CARET_IDLE_MS - Date.now();
    caretTimer = setTimeout(pump, Math.max(50, wait));
  }

  /** Cancels running requests whose text is no longer in the field. */
  function cancelObsolete() {
    const present = new Set(doc.segments.map((s) => s.text));
    for (const [id, request] of requests) {
      if (request.docKey !== doc.key || request.texts.some((text) => present.has(text))) continue;
      requests.delete(id);
      request.texts.forEach((text) => pending.delete(text));
      invoke("cancel_check", { requestId: id }).catch(() => {});
    }
  }

  /** Large fields only report the caret paragraph: splice its segments into what we know. */
  function mergeParagraph(paragraph, delta) {
    const oldEnd = paragraph.start + Math.max(0, paragraph.text.length - delta);
    doc.segments = doc.segments
      .filter((s) => s.start < paragraph.start || s.start > oldEnd)
      .map((s) => (s.start > oldEnd ? { ...s, start: s.start + delta } : s));
    doc.segments.push(...splitLong(paragraph));
    doc.segments.sort((a, b) => a.start - b.start);
  }

  return {
    reset,
    retry,

    /** Identifies server, model and prompts (see `prompt_fingerprint`). */
    setFingerprint(value) {
      fingerprint = value;
      onChange();
    },

    /** Persisted results: [key, issues] pairs from an earlier session. */
    load(entries) {
      for (const [key, issues] of entries) if (!cache.has(key)) cache.set(key, issues);
      onChange();
    },

    entries() {
      return [...cache].slice(-CACHE_LIMIT);
    },

    /** A new snapshot of the focused field from the native monitor. */
    update(snapshot) {
      const key = `${snapshot.pid}:${snapshot.window}:${snapshot.role}`;
      if (!doc || doc.key !== key) {
        doc = docs.get(key) ?? { key, segments: [], length: snapshot.length, wholeDocument: false };
        docs.delete(key);
        docs.set(key, doc);
        if (docs.size > REMEMBERED_FIELDS) docs.delete(docs.keys().next().value);
      }
      const delta = snapshot.length - doc.length;
      const previousText = doc.text;
      doc.length = snapshot.length;
      doc.caret = snapshot.caret ?? doc.caret;
      doc.full = snapshot.text != null;
      doc.text = snapshot.text ?? null;
      if (delta !== 0 || (doc.full && previousText !== doc.text)) doc.editedAt = Date.now();
      if (doc.full) doc.segments = splitSegments(snapshot.text);
      else if (snapshot.paragraph) mergeParagraph(snapshot.paragraph, delta);
      cancelObsolete();
      failed.clear();
      // Check after the user paused typing; cached results show right away.
      clearTimeout(timer);
      timer = setTimeout(pump, debounceMs());
      onChange();
    },

    /** Reads the whole document and queues every segment. */
    async checkWholeDocument() {
      if (!doc) return;
      const key = doc.key;
      const text = await invoke("read_field_text");
      if (!doc || doc.key !== key) return;
      doc.segments = splitSegments(text);
      doc.length = text.length;
      doc.wholeDocument = true;
      pump();
    },

    /** The overlay applied a fix: record the new segment text and its remaining issues. */
    applied({ segmentStart, oldText, newText, remaining }) {
      remember(newText, remaining);
      if (!doc) return;
      const delta = newText.length - oldText.length;
      doc.segments = doc.segments.map((s) => {
        if (s.start === segmentStart && s.text === oldText) return { start: s.start, text: newText };
        return s.start > segmentStart ? { ...s, start: s.start + delta } : s;
      });
      doc.length += delta;
      onChange();
    },

    /** The user dismissed a suggestion. */
    ignore({ segmentText, start, end, replacement }) {
      ignored.add(ignoreKey(segmentText, { start, end, replacement }));
      onChange();
    },

    /** Drops in-memory results; persisted ones of other configurations stay unused. */
    clearCache() {
      failed.clear();
      solo.clear();
      clearTimeout(timer);
      timer = setTimeout(pump, 0);
      onChange();
    },

    /** What the overlay shows. */
    view() {
      if (!doc) return null;
      const issues = [];
      for (const segment of doc.segments) {
        for (const issue of cached(segment.text) || []) {
          if (ignored.has(ignoreKey(segment.text, issue))) continue;
          issues.push({
            ...issue,
            key: `${segment.start}:${issue.start}:${issue.end}`,
            segmentStart: segment.start,
            segmentText: segment.text,
          });
        }
      }
      // Suggestions at the caret first, then in document order.
      const atCaret = (issue) => (containsCaret({ start: issue.segmentStart, text: issue.segmentText }, doc.caret) ? 0 : 1);
      issues.sort((a, b) => atCaret(a) - atCaret(b) || a.segmentStart + a.start - (b.segmentStart + b.start));
      const checkable = scope().filter((s) => isCheckable(s.text));
      const done = checkable.filter((s) => cached(s.text)).length;
      // Segments we should have checked but could not: the field is not
      // "clean", it is unchecked.
      const failedCount = checkable.filter((s) => failed.has(s.text) && !cached(s.text)).length;
      const nearCaret = (issue) => doc.full || doc.caret == null || Math.abs(issue.segmentStart + issue.start - doc.caret) < UNDERLINE_WINDOW;
      return {
        issues,
        underlines: issues.filter(nearCaret).map((issue) => ({
          key: issue.key,
          start: issue.segmentStart + issue.start,
          end: issue.segmentStart + issue.end,
          text: issue.segmentText.slice(issue.start, issue.end),
          category: issue.category,
        })),
        checking: pending.size > 0 || (timer !== null && checkable.some(wanted)),
        progress: doc.wholeDocument ? { done, total: checkable.length } : null,
        canCheckDocument: !doc.wholeDocument && !(doc.full && doc.length <= AUTO_CHECK_LIMIT),
        error: failedCount > 0 ? lastError : null,
        failedCount,
        hasText: doc.length > 0,
      };
    },

    stats() {
      return { segments: doc?.segments.length ?? 0, cached: cache.size, pending: pending.size, inflight };
    },
  };
}
