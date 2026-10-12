// Paragraph-based checking engine. Runs in the main window.
//
// Texts are split into paragraphs; results are cached by paragraph text, so
// an edit only re-checks the paragraph that changed. The paragraph at the
// caret is checked first. Small fields are checked completely; long documents
// only at the caret until the user asks for the whole document. All offsets
// are UTF-16 (JavaScript string indices = Accessibility API units).
import { invoke } from "./bridge.js";

/** Fields up to this length are checked completely without being asked. */
const AUTO_CHECK_LIMIT = 10_000;
/** Consecutive paragraphs are sent together up to this size… */
const CHUNK_CHARS = 1_500;
const CHUNK_PARAGRAPHS = 8;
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

// Keep in sync with is_paragraph_separator() in src-tauri/src/platform/macos.rs.
const SEPARATORS = new Set(["\n", "\r", "\u0007", "\u000c", " "]);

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

/** Headings, numbers and empty table cells are not worth a request. */
function isCheckable(text) {
  return /\p{L}{2,}.*\s.*\p{L}{2,}/u.test(text);
}

function containsCaret(paragraph, caret) {
  return caret != null && caret >= paragraph.start && caret <= paragraph.start + paragraph.text.length;
}

export function createChecker({ debounceMs, onChange }) {
  const cache = new Map(); // paragraph text -> issues with paragraph-relative offsets
  const pending = new Set();
  const failed = new Set();
  // Paragraphs of a batch that failed (e.g. the model's answer was cut off)
  // are retried one by one before giving up on them.
  const solo = new Set();
  // Suggestions the user dismissed, keyed by paragraph text and span, so they
  // stay dismissed when the paragraph moves.
  const ignored = new Set();
  const ignoreKey = (paragraphText, issue) => `${paragraphText}\u0000${issue.start}:${issue.end}:${issue.replacement}`;
  const docs = new Map(); // field key -> state, most recently used last
  let doc = null;
  let timer = null;
  let inflight = 0;
  let lastError = null;
  let retryTimer = null;

  /** Clears the failure marks and tries the failed paragraphs again. */
  function retry() {
    clearTimeout(retryTimer);
    retryTimer = null;
    failed.clear();
    solo.clear();
    pump();
  }

  function remember(text, issues) {
    cache.delete(text);
    cache.set(text, issues);
    if (cache.size > CACHE_LIMIT) cache.delete(cache.keys().next().value);
  }

  /** Focus left the field; its state is kept for when the user comes back. */
  function reset() {
    doc = null;
    clearTimeout(timer);
    timer = null;
  }

  /** Paragraphs that should be checked now, in priority order. */
  function scope() {
    if (!doc) return [];
    const checkAll = doc.wholeDocument || (doc.full && doc.length <= AUTO_CHECK_LIMIT);
    return checkAll ? doc.paragraphs : doc.paragraphs.filter((p) => containsCaret(p, doc.caret));
  }

  function wanted(paragraph) {
    return isCheckable(paragraph.text) && !cache.has(paragraph.text) && !pending.has(paragraph.text) && !failed.has(paragraph.text);
  }

  /** Next batch: the first wanted paragraph (caret first, then onwards) plus its wanted neighbours. */
  function nextGroup() {
    const paragraphs = scope();
    const caretIndex = Math.max(0, paragraphs.findIndex((p) => containsCaret(p, doc.caret)));
    const order = [...paragraphs.keys()].map((i) => (caretIndex + i) % paragraphs.length);
    for (const first of order) {
      if (!wanted(paragraphs[first])) continue;
      const group = [paragraphs[first]];
      if (solo.has(paragraphs[first].text)) return group;
      let size = paragraphs[first].text.length;
      for (let i = first + 1; i < paragraphs.length && group.length < CHUNK_PARAGRAPHS; i++) {
        const next = paragraphs[i];
        if (!isCheckable(next.text)) continue;
        if (!wanted(next) || solo.has(next.text) || size + next.text.length > CHUNK_CHARS) break;
        group.push(next);
        size += next.text.length;
      }
      return group;
    }
    return null;
  }

  async function checkGroup(group) {
    const texts = [...new Set(group.map((p) => p.text))];
    const result = await invoke("check_text", { text: texts.join(JOINER) });
    let offset = 0;
    const bounds = texts.map((text) => {
      const range = [offset, offset + text.length];
      offset += text.length + JOINER.length;
      return range;
    });
    const perText = texts.map(() => []);
    for (const issue of result.issues || []) {
      const index = bounds.findIndex(([start, end]) => issue.start >= start && issue.end <= end);
      if (index < 0) continue; // spans two paragraphs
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
      inflight++;
      group.forEach((p) => pending.add(p.text));
      checkGroup(group)
        .then(() => {
          lastError = null;
          clearTimeout(retryTimer);
          retryTimer = null;
        })
        .catch((error) => {
          console.warn("[emendo] check failed", error);
          if (group.length > 1) {
            group.forEach((p) => solo.add(p.text));
          } else {
            lastError = String(error);
            failed.add(group[0].text);
            if (!retryTimer) retryTimer = setTimeout(retry, RETRY_MS);
          }
        })
        .finally(() => {
          inflight--;
          group.forEach((p) => pending.delete(p.text));
          onChange();
          pump();
        });
    }
    onChange();
  }

  /** Large fields only report the caret paragraph: splice it into what we know. */
  function mergeParagraph(paragraph, delta) {
    const oldEnd = paragraph.start + Math.max(0, paragraph.text.length - delta);
    doc.paragraphs = doc.paragraphs
      .filter((p) => p.start < paragraph.start || p.start > oldEnd)
      .map((p) => (p.start > oldEnd ? { ...p, start: p.start + delta } : p));
    doc.paragraphs.push(paragraph);
    doc.paragraphs.sort((a, b) => a.start - b.start);
  }

  return {
    reset,

    /** A new snapshot of the focused field from the native monitor. */
    update(snapshot) {
      const key = `${snapshot.pid}:${snapshot.window}:${snapshot.role}`;
      if (!doc || doc.key !== key) {
        doc = docs.get(key) ?? { key, paragraphs: [], length: snapshot.length, wholeDocument: false };
        docs.delete(key);
        docs.set(key, doc);
        if (docs.size > REMEMBERED_FIELDS) docs.delete(docs.keys().next().value);
      }
      const delta = snapshot.length - doc.length;
      doc.length = snapshot.length;
      doc.caret = snapshot.caret ?? doc.caret;
      doc.full = snapshot.text != null;
      if (doc.full) doc.paragraphs = splitParagraphs(snapshot.text);
      else if (snapshot.paragraph) mergeParagraph(snapshot.paragraph, delta);
      failed.clear();
      // Check after the user paused typing; cached results show right away.
      clearTimeout(timer);
      timer = setTimeout(pump, debounceMs());
      onChange();
    },

    /** Reads the whole document and queues every paragraph. */
    async checkWholeDocument() {
      if (!doc) return;
      const key = doc.key;
      const text = await invoke("read_field_text");
      if (!doc || doc.key !== key) return;
      doc.paragraphs = splitParagraphs(text);
      doc.length = text.length;
      doc.wholeDocument = true;
      pump();
    },

    /** The overlay applied a fix: record the new paragraph text and its remaining issues. */
    applied({ segmentStart, oldText, newText, remaining }) {
      remember(newText, remaining);
      if (!doc) return;
      const delta = newText.length - oldText.length;
      doc.paragraphs = doc.paragraphs.map((p) => {
        if (p.start === segmentStart && p.text === oldText) return { start: p.start, text: newText };
        return p.start > segmentStart ? { ...p, start: p.start + delta } : p;
      });
      doc.length += delta;
      onChange();
    },

    retry,

    /** The user dismissed a suggestion. */
    ignore({ segmentText, start, end, replacement }) {
      ignored.add(ignoreKey(segmentText, { start, end, replacement }));
      onChange();
    },

    /** Drops all results, e.g. after the category prompts changed. */
    clearCache() {
      cache.clear();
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
      for (const paragraph of doc.paragraphs) {
        for (const issue of cache.get(paragraph.text) || []) {
          if (ignored.has(ignoreKey(paragraph.text, issue))) continue;
          issues.push({
            ...issue,
            key: `${paragraph.start}:${issue.start}:${issue.end}`,
            segmentStart: paragraph.start,
            segmentText: paragraph.text,
          });
        }
      }
      // Suggestions at the caret first, then in document order.
      const atCaret = (issue) => (containsCaret({ start: issue.segmentStart, text: issue.segmentText }, doc.caret) ? 0 : 1);
      issues.sort((a, b) => atCaret(a) - atCaret(b) || a.segmentStart + a.start - (b.segmentStart + b.start));
      const checkable = scope().filter((p) => isCheckable(p.text));
      const done = checkable.filter((p) => cache.has(p.text)).length;
      // Paragraphs we should have checked but could not: the field is not
      // "clean", it is unchecked.
      const failedCount = checkable.filter((p) => failed.has(p.text) && !cache.has(p.text)).length;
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
      return { paragraphs: doc?.paragraphs.length ?? 0, cached: cache.size, pending: pending.size, inflight };
    },
  };
}
