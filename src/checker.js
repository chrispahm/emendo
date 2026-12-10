// Segment-based checking engine. Runs in the main window.
//
// Texts are split into paragraphs (short lines such as list items joined
// into blocks), and long paragraphs into groups of sentences ("segments").
// Results are cached per segment, so an edit only re-checks the segment that
// changed. The segment at the caret goes first, but only once the sentence
// being typed is finished (or typing paused), then the text on screen. Small
// fields are checked completely; long documents at the caret and where the
// user scrolls to, until the user asks for the whole document. Each request
// carries the text around its segments, so the model judges them in context
// (see segments.js). LanguageTool, being cheap, checks whole documents
// whenever their text is known. All offsets are UTF-16 (JavaScript string
// indices = Accessibility API units).
import { invoke } from "./bridge.js";
import { doublesWord, settleFindings as settle } from "./findings.js";
import { anchor, createVerdicts } from "./sentence-verdicts.js";
import { germanQuotesApply } from "./languages.js";
import { quoteIssues, QUOTE_RULE, RULE_SOURCE, withoutLocalQuotes } from "./quotes.js";
import { capitalizesContinuation } from "./sentence-start.js";
import { contextAround, contextFromSegments, hash, rewrittenSegments, splitLong, splitSegments } from "./segments.js";
import { wrongKey, wrongKeyOf } from "./wrong.js";

/** Fields up to this length are checked completely without being asked. */
const AUTO_CHECK_LIMIT = 10_000;
/** Consecutive segments are sent together up to this size… */
const CHUNK_CHARS = 1_500;
const CHUNK_SEGMENTS = 8;
/** …and joined with a blank line, so the model sees them as separate. */
const JOINER = "\n\n";
/** The server batches parallel requests: 4 gave 99 tokens/s, 2 gave 70, 1 gave 39. */
const MAX_PARALLEL = 4;
const CACHE_LIMIT = 5_000;
/** Fields whose state (e.g. a whole-document check) survives switching apps. */
const REMEMBERED_FIELDS = 8;
/** Long documents: only underline suggestions this close to the caret… */
const UNDERLINE_WINDOW = 6_000;
/**
 * …or, when the app reports what is on screen, this close to it: text just
 * outside the screen is checked and underlined too, so scrolling a little
 * finds it ready.
 */
const VISIBLE_MARGIN = 1_500;
/** While checks fail (e.g. the server is down), retry this often. */
const RETRY_MS = 15_000;
/** An unfinished sentence at the caret is checked after this much idle time. */
const CARET_IDLE_MS = 2_000;
/**
 * LanguageTool (optional) answers in ~25 ms, so it gets its own queue that
 * runs ahead of the model's. Each segment is a request of its own: LanguageTool
 * detects one language per request, and documents mix German and English
 * paragraphs. Its results are cached separately and merged with the model's in
 * view().
 */
const LT_PARALLEL = 4;
/** After a failed LanguageTool request, wait this long before the next. */
const LT_RETRY_MS = 30_000;
const LT_SOURCE = "languagetool";
/**
 * LanguageTool misfires often: its spell checker does not know most names,
 * and its rules ignore the context ("Hi" in "Hi Vera," as Catalan). Its
 * findings are shown only after the model has said which of them are real
 * errors (one short request per segment, under a second).
 */
const VERIFY_PARALLEL = 2;

const SENTENCE_FINISHED = /[.!?…:;][)"'»«“”’]*\s*$/u;

/** Headings, numbers and empty table cells are not worth a request. */
function isCheckable(text) {
  return /\p{L}{2,}[\s\S]*\s[\s\S]*\p{L}{2,}/u.test(text);
}

const overlaps = (a, b) => a.start < b.end && b.start < a.end;

/** Splits issues of texts joined with JOINER back into per-text lists with text-relative offsets. */
function splitIssues(texts, issues) {
  let offset = 0;
  const bounds = texts.map((text) => {
    const range = [offset, offset + text.length];
    offset += text.length + JOINER.length;
    return range;
  });
  const perText = texts.map(() => []);
  for (const issue of issues || []) {
    const index = bounds.findIndex(([start, end]) => issue.start >= start && issue.end <= end);
    if (index < 0) continue; // spans two segments
    const [start] = bounds[index];
    perText[index].push({ ...issue, start: issue.start - start, end: issue.end - start });
  }
  return perText;
}

function containsCaret(segment, caret) {
  return caret != null && caret >= segment.start && caret <= segment.start + segment.text.length;
}

export function createChecker({
  debounceMs,
  onChange,
  onCacheChange = () => {},
  /** The LanguageTool findings the model rejected, one call per settle. */
  onVerdicts = () => {},
}) {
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
  // Earlier verdicts of unchanged sentences (see sentence-verdicts.js); their
  // keys are told apart from segment keys in the persisted results by "s:".
  const verdicts = createVerdicts({ keyOf: (text) => `s:${keyOf(text)}` });
  // Suggestions the user dismissed, keyed by sentence text and span, so they
  // stay dismissed when the sentence moves or another one changes.
  const ignored = new Set();
  const ignoreKey = (text, issue) => {
    const { sentence, start, end } = anchor(text, issue);
    return `${keyOf(sentence)}:${start}:${end}:${issue.replacement}`;
  };
  // Suggestions the user marked as wrong ("Ist falsch"), kept across
  // restarts: keys of `wrongKey`, which do not depend on server or prompts.
  let wrongKeys = new Set();
  // Running requests: id -> { docKey, texts }, cancelled when their text is gone.
  const requests = new Map();
  // Suggestions of running requests, by segment text, shown until the answer is complete.
  const partials = new Map();
  let nextRequestId = 1;
  const docs = new Map(); // field key -> state, most recently used last
  let doc = null;
  let timer = null;
  let caretTimer = null;
  let inflight = 0;
  let lastError = null;
  let retryTimer = null;
  // LanguageTool: empty fingerprint = turned off.
  let ltFingerprint = "";
  const ltCache = new Map();
  const ltKey = (text) => `${ltFingerprint}:${hash(text)}:${text.length}`;
  const ltPending = new Set();
  // LanguageTool results that were carried over from the text before a fix
  // (see applied): shown until LanguageTool has checked the new text, since
  // a fix can make a new error ("en ,wobei" -> "en,wobei").
  const ltStale = new Set();
  let ltInflight = 0;
  let ltPausedUntil = 0;
  let ltError = null;
  let ltRetryTimer = null;
  // Words the user knows to be right: LanguageTool's spelling findings for
  // them are left out.
  let dictionary = new Set();
  // Whether the local rules (quotes.js) report, see setLocalRules.
  let localRules = false;
  /** LanguageTool's findings, including those the model has yet to judge. */
  const ltFindings = (text) => {
    const issues = ltFingerprint ? ltCache.get(ltKey(text)) : undefined;
    return issues && issues.filter((issue) => !(issue.spelling && dictionary.has(text.slice(issue.start, issue.end))));
  };
  /** LanguageTool's findings to show. */
  const ltCached = (text) => ltFindings(text)?.filter((issue) => !issue.unverified);
  // Segment texts whose findings the model is judging.
  const verifyPending = new Set();
  let verifyInflight = 0;

  /** Clears the failure marks and tries the failed segments again. */
  function retry() {
    clearTimeout(retryTimer);
    retryTimer = null;
    failed.clear();
    solo.clear();
    ltPausedUntil = 0;
    pump();
  }

  const cached = (text) => cache.get(keyOf(text));
  // Keys of cached answers the sentence verdicts have seen.
  const adopted = new Set();

  function remember(text, issues) {
    const key = keyOf(text);
    cache.delete(key);
    cache.set(key, issues);
    adopted.add(key);
    if (cache.size > CACHE_LIMIT) {
      const oldest = cache.keys().next().value;
      cache.delete(oldest);
      adopted.delete(oldest);
    }
    onCacheChange();
  }

  /**
   * Cached answers (of earlier sessions, too) are lined up with the sentence
   * verdicts before anything is re-checked: their sentences get a verdict of
   * their own, and a sentence that already has one keeps it. Else a paragraph
   * that came from the cache had no verdicts, and the first edit in it
   * brought the very suggestions for its other sentences this should prevent.
   */
  function adoptCached() {
    for (const { text } of doc.segments) {
      const key = keyOf(text);
      const issues = cache.get(key);
      if (!issues || adopted.has(key)) continue;
      const result = verdicts.stabilize(text, issues);
      if (result.dropped || result.restored) remember(text, result.issues);
      adopted.add(key);
    }
  }

  /** The model's answer for segment `text`, with unchanged sentences keeping their earlier verdict. */
  function stabilized(text, issues) {
    const result = verdicts.stabilize(text, issues);
    if (result.dropped && import.meta.env?.DEV) console.info("[emendo] kept earlier verdicts of unchanged sentences", { dropped: result.dropped, restored: result.restored });
    return result.issues;
  }

  function rememberLt(text, issues) {
    if (!ltFingerprint) return;
    const key = ltKey(text);
    ltStale.delete(key);
    ltCache.delete(key);
    ltCache.set(key, issues);
    if (ltCache.size > CACHE_LIMIT) ltCache.delete(ltCache.keys().next().value);
  }

  /**
   * The field's text in `from..to`: read, or for large fields put together
   * from the known segments, with the selection's `oldText` at `start` and
   * line breaks between.
   */
  function regionText(from, to, start, oldText) {
    if (doc.text != null) return doc.text.slice(from, to);
    const chars = Array.from({ length: to - from }, (_, i) => {
      const at = from + i;
      return at >= start && at < start + oldText.length ? oldText[at - start] : "\n";
    });
    for (const segment of doc.segments) {
      for (let i = 0; i < segment.text.length; i++) {
        const at = segment.start + i;
        if (at >= from && at < to) chars[at - from] = segment.text[i];
      }
    }
    return chars.join("");
  }

  /** Focus left the field; its state is kept for when the user comes back. */
  function reset() {
    doc = null;
    clearTimeout(timer);
    clearTimeout(caretTimer);
    timer = null;
  }

  /** Whether a span overlaps the text on screen (widened by `margin`). */
  function onScreen(start, end, margin = VISIBLE_MARGIN) {
    const visible = doc.visible;
    return visible != null && start < visible.end + margin && end > visible.start - margin;
  }

  const segmentOnScreen = (segment) => onScreen(segment.start, segment.start + segment.text.length);

  /** Segments the model should check now: all of small fields, else the caret's and those on screen. */
  function scope() {
    if (!doc) return [];
    const checkAll = doc.wholeDocument || (doc.full && doc.length <= AUTO_CHECK_LIMIT);
    return checkAll ? doc.segments : doc.segments.filter((s) => containsCaret(s, doc.caret) || segmentOnScreen(s));
  }

  /** LanguageTool is cheap: it checks every segment whose text is known. */
  function ltScope() {
    return doc.full || doc.wholeDocument ? doc.segments : scope();
  }

  /** Indices into `segments` in check order: the caret's, those on screen, those near it, then onwards from the caret. */
  function checkOrder(segments) {
    const caretIndex = Math.max(0, segments.findIndex((s) => containsCaret(s, doc.caret)));
    const rank = (segment) => {
      if (containsCaret(segment, doc.caret)) return 0;
      if (onScreen(segment.start, segment.start + segment.text.length, 0)) return 1;
      return segmentOnScreen(segment) ? 2 : 3;
    };
    return [...segments.keys()]
      .map((i) => (caretIndex + i) % segments.length)
      .sort((a, b) => rank(segments[a]) - rank(segments[b]));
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

  /**
   * The model is told what LanguageTool found (so it does not spend time
   * repeating it): wait for LanguageTool, unless it is off or failing.
   */
  const ltSettled = (text) => !ltFingerprint || Date.now() < ltPausedUntil || ltCache.has(ltKey(text));

  function wanted(segment) {
    return (
      isCheckable(segment.text) &&
      !cache.has(keyOf(segment.text)) &&
      !pending.has(segment.text) &&
      !failed.has(segment.text) &&
      caretSegmentReady(segment) &&
      ltSettled(segment.text)
    );
  }

  /** Next batch: the first wanted segment (see checkOrder) plus its wanted neighbours. */
  function nextGroup() {
    const segments = scope();
    for (const first of checkOrder(segments)) {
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

  /** LanguageTool's findings in `texts`, which the model need not report again. */
  function knownIssues(texts) {
    return texts.flatMap((text) =>
      (ltFindings(text) || []).map((issue) => ({ original: text.slice(issue.start, issue.end), replacement: issue.replacement ?? "" })),
    );
  }

  /** The text around a group: from the field's text, or for large fields from the segments known. */
  function contextOf(group) {
    const start = group[0].start;
    const end = group.at(-1).start + group.at(-1).text.length;
    return doc.text != null ? contextAround(doc.text, start, end) : contextFromSegments(doc.segments, start, end);
  }

  async function checkGroup(group, requestId) {
    const texts = [...new Set(group.map((s) => s.text))];
    const { before, after } = contextOf(group);
    const result = await invoke("check_text", { text: texts.join(JOINER), requestId, known: knownIssues(texts), before, after });
    const perText = splitIssues(texts, result.issues);
    texts.forEach((text, i) => remember(text, stabilized(text, perText[i])));
  }

  function ltWanted(segment) {
    return (
      isCheckable(segment.text) &&
      (!ltCache.has(ltKey(segment.text)) || ltStale.has(ltKey(segment.text))) &&
      !ltPending.has(segment.text) &&
      caretSegmentReady(segment)
    );
  }

  /** Next segment text for LanguageTool (see checkOrder). */
  function nextLtText() {
    const segments = ltScope();
    for (const index of checkOrder(segments)) {
      if (ltWanted(segments[index])) return segments[index].text;
    }
    return null;
  }

  function pumpLt() {
    if (!doc || !ltFingerprint || Date.now() < ltPausedUntil) return;
    while (ltInflight < LT_PARALLEL) {
      const text = nextLtText();
      if (text == null) break;
      const fingerprintAtStart = ltFingerprint;
      ltInflight++;
      ltPending.add(text);
      invoke("check_languagetool", { text })
        .then((result) => {
          ltError = null;
          if (ltFingerprint !== fingerprintAtStart) return;
          // Findings carried over from before a fix keep the model's verdict.
          const earlier = ltStale.has(ltKey(text)) ? ltCache.get(ltKey(text)) || [] : [];
          const same = (a, b) => a.start === b.start && a.end === b.end && a.rule === b.rule && (a.replacement ?? "") === (b.replacement ?? "");
          rememberLt(
            text,
            (result.issues || []).map((issue) => earlier.find((old) => !old.unverified && same(old, issue)) || { ...issue, source: LT_SOURCE, unverified: true }),
          );
        })
        .catch((error) => {
          console.warn("[emendo] LanguageTool check failed", error);
          ltError = String(error);
          ltPausedUntil = Date.now() + LT_RETRY_MS;
          clearTimeout(ltRetryTimer);
          ltRetryTimer = setTimeout(pumpLt, LT_RETRY_MS);
        })
        .finally(() => {
          ltInflight--;
          ltPending.delete(text);
          onChange();
          // The model may have been waiting for this result (see ltSettled);
          // a pending debounce timer pumps by itself.
          if (timer === null) pump();
          else {
            pumpLt();
            pumpVerify();
          }
        });
    }
  }

  /** Next segment text with findings to judge (see checkOrder). */
  function nextVerifyText() {
    const segments = ltScope();
    for (const index of checkOrder(segments)) {
      const text = segments[index].text;
      if (!verifyPending.has(text) && ltFindings(text)?.some((issue) => issue.unverified)) return text;
    }
    return null;
  }

  function pumpVerify() {
    if (!doc || !ltFingerprint) return;
    while (verifyInflight < VERIFY_PARALLEL) {
      const text = nextVerifyText();
      if (text == null) break;
      const key = ltKey(text);
      const unjudged = ltFindings(text).filter((issue) => issue.unverified);
      verifyInflight++;
      verifyPending.add(text);
      const findings = unjudged.map((issue) => ({
        original: text.slice(issue.start, issue.end),
        replacement: issue.replacement ?? "",
        alternatives: issue.alternatives ?? [],
        message: issue.message ?? "",
        rule: issue.rule ?? "",
        spelling: !!issue.spelling,
      }));
      invoke("verify_findings", { text, findings })
        .then((verdicts) => settleFindings(key, text, unjudged, verdicts))
        .catch((error) => {
          // Without a verdict, show them as LanguageTool reported them.
          console.warn("[emendo] verification of LanguageTool findings failed", error);
          settleFindings(key, text, unjudged, []);
        })
        .finally(() => {
          verifyInflight--;
          verifyPending.delete(text);
          onChange();
          pumpVerify();
        });
    }
  }

  /**
   * Drops the findings the model found wrong; the others are shown, with
   * its correction if it has one. The rejected findings are reported to
   * `onVerdicts` — the candidates for wrong LanguageTool rules.
   */
  function settleFindings(key, text, judged, verdicts) {
    const issues = ltCache.get(key);
    if (!issues) return;
    const { issues: settled, rejected } = settle(text, issues, judged, verdicts);
    ltCache.set(key, settled);
    if (rejected.length) onVerdicts(rejected);
  }

  function pump() {
    timer = null;
    if (!doc) return;
    pumpLt();
    pumpVerify();
    while (inflight < MAX_PARALLEL) {
      const group = nextGroup();
      if (!group) break;
      const requestId = nextRequestId++;
      requests.set(requestId, { docKey: doc.key, texts: [...new Set(group.map((s) => s.text))] });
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
          group.forEach((s) => {
            pending.delete(s.text);
            partials.delete(s.text);
          });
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
    if (!caretSegment || caretSegmentReady(caretSegment) || !isCheckable(caretSegment.text)) return;
    if (cached(caretSegment.text) && (!ltFingerprint || ltCached(caretSegment.text))) return;
    const wait = (doc.editedAt ?? 0) + CARET_IDLE_MS - Date.now();
    caretTimer = setTimeout(pump, Math.max(50, wait));
  }

  /** Cancels running requests whose text is no longer in the field. */
  function cancelObsolete() {
    const present = new Set(doc.segments.map((s) => s.text));
    for (const [id, request] of requests) {
      if (request.docKey !== doc.key || request.texts.some((text) => present.has(text))) continue;
      requests.delete(id);
      request.texts.forEach((text) => {
        pending.delete(text);
        partials.delete(text);
      });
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

  /** Large fields: replace what we know about the paragraphs on screen (offsets are current). */
  function mergeWindow(window) {
    const end = window.start + window.text.length;
    doc.segments = doc.segments.filter((s) => s.start + s.text.length <= window.start || s.start >= end);
    doc.segments.push(...splitSegments(window.text, window.start));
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

    /** Identifies the LanguageTool server and categories; empty turns it off. */
    setLanguageToolFingerprint(value) {
      if (value === ltFingerprint) return;
      ltFingerprint = value;
      ltCache.clear();
      ltStale.clear();
      ltPausedUntil = 0;
      ltError = null;
      clearTimeout(timer);
      timer = setTimeout(pump, 0);
      onChange();
    },

    /**
     * Whether the local rules (quotes.js) report: when "correctness" is on,
     * their rule is not among the turned-off ones (`config.categories`,
     * `config.disabled_rules`) and the user writes German but no language
     * that closes „ with ” (`config.text_languages`).
     */
    setLocalRules({ categories, disabledRules, textLanguages }) {
      const enabled =
        (categories || []).some((category) => category.enabled && category.id === "correctness") &&
        !(disabledRules || []).includes(QUOTE_RULE) &&
        germanQuotesApply(textLanguages);
      if (enabled === localRules) return;
      localRules = enabled;
      onChange();
    },

    /** Words whose spelling findings are not shown. */
    setDictionary(words) {
      dictionary = new Set(words);
      onChange();
    },

    /** Suggestions the user marked as wrong (`config.wrong_suggestions`): not shown. */
    setWrong(entries) {
      wrongKeys = new Set((entries || []).map(wrongKey));
      onChange();
    },

    /** Persisted results: [key, issues] pairs from an earlier session. */
    load(entries) {
      verdicts.load(entries.filter(([key]) => key.startsWith("s:")));
      for (const [key, issues] of entries) if (!key.startsWith("s:") && !cache.has(key)) cache.set(key, issues);
      onChange();
    },

    entries() {
      return [...cache, ...verdicts.entries()];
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
      doc.visible = snapshot.visible ?? null;
      if (delta !== 0 || (doc.full && previousText !== doc.text)) doc.editedAt = Date.now();
      // Short lines are joined only when the whole text is known: large
      // fields are merged paragraph by paragraph (mergeParagraph).
      if (doc.full) doc.segments = splitSegments(snapshot.text, 0, { blocks: true });
      else {
        if (snapshot.paragraph) mergeParagraph(snapshot.paragraph, delta);
        if (snapshot.visibleText) mergeWindow(snapshot.visibleText);
      }
      adoptCached();
      cancelObsolete();
      failed.clear();
      // Check after the user paused typing; cached results show right away.
      clearTimeout(timer);
      timer = setTimeout(pump, debounceMs());
      onChange();
    },

    /** Reads the whole document and queues every segment. */
    /** Whether the check started (there is a field and it is still the same). */
    async checkWholeDocument() {
      if (!doc) return false;
      const key = doc.key;
      const text = await invoke("read_field_text");
      if (!doc || doc.key !== key) return false;
      doc.segments = splitSegments(text);
      doc.length = text.length;
      doc.wholeDocument = true;
      adoptCached();
      pump();
      return true;
    },

    /** The overlay applied a fix: record the new segment text and its remaining issues. */
    applied({ segmentStart, oldText, newText, remaining, accepted }) {
      // The local rules' findings are made anew in view(), not cached.
      remember(newText, stabilized(newText, remaining.filter((issue) => issue.source !== LT_SOURCE && issue.source !== RULE_SOURCE)));
      verdicts.accept(newText, accepted);
      rememberLt(newText, remaining.filter((issue) => issue.source === LT_SOURCE));
      if (ltFingerprint) ltStale.add(ltKey(newText));
      if (!doc) return;
      const delta = newText.length - oldText.length;
      doc.segments = doc.segments.map((s) => {
        if (s.start === segmentStart && s.text === oldText) return { start: s.start, text: newText };
        return s.start > segmentStart ? { ...s, start: s.start + delta } : s;
      });
      doc.length += delta;
      onChange();
    },

    /**
     * The user took `newText` over from a rewrite of the field's `oldText` at
     * `start`: the model does not judge it again. A rewrite of part of a
     * sentence locks the sentence it ends up in, which the rewrite alone is
     * not. LanguageTool and the local rules still check it.
     */
    accepted({ start, oldText, newText }) {
      verdicts.accept(newText);
      if (!doc || start == null || oldText == null) return;
      const end = start + oldText.length;
      const touched = doc.segments.filter((s) => s.start <= end && start <= s.start + s.text.length);
      if (!touched.length) return;
      const from = Math.min(start, touched[0].start);
      const to = Math.max(end, touched.at(-1).start + touched.at(-1).text.length);
      const region = regionText(from, to, start, oldText);
      if (region.slice(start - from, end - from) !== oldText) return;
      for (const { text, range } of rewrittenSegments(region, start - from, oldText.length, newText, { blocks: doc.full })) {
        verdicts.accept(text, [range]);
      }
    },

    /**
     * "Check again" in the card: the segments in `start..end` are checked
     * anew by the model and LanguageTool, without the verdicts they had
     * (accepted sentences included).
     */
    recheck(start, end) {
      if (!doc) return;
      for (const segment of doc.segments.filter((s) => s.start <= end && start <= s.start + s.text.length)) {
        const key = keyOf(segment.text);
        cache.delete(key);
        adopted.delete(key);
        partials.delete(segment.text);
        failed.delete(segment.text);
        solo.delete(segment.text);
        ltCache.delete(ltKey(segment.text));
        ltStale.delete(ltKey(segment.text));
        verdicts.forget(segment.text);
      }
      onCacheChange();
      clearTimeout(timer);
      timer = setTimeout(pump, 0);
      onChange();
    },

    /** Suggestions a running check has streamed so far (`check-partial`). */
    partial({ requestId, issues }) {
      const request = requests.get(requestId);
      if (!request) return;
      const perText = splitIssues(request.texts, issues);
      request.texts.forEach((text, i) => {
        if (!cache.has(keyOf(text))) partials.set(text, verdicts.stabilize(text, perText[i], { store: false }).issues);
      });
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
      ltCache.clear();
      ltStale.clear();
      ltPausedUntil = 0;
      clearTimeout(timer);
      timer = setTimeout(pump, 0);
      onChange();
    },

    /** What the overlay shows. */
    view() {
      if (!doc) return null;
      const issues = [];
      for (const [index, segment] of doc.segments.entries()) {
        // LanguageTool's findings win over the model's for the same span and
        // category: they arrive first and stay put when the model answers.
        const previous = doc.segments[index - 1];
        const fromLt = (ltCached(segment.text) || []).filter((issue) => !capitalizesContinuation(issue, segment, previous));
        const duplicate = (issue, other) => overlaps(issue, other) && (other.category === issue.category || other.replacement === issue.replacement);
        // The local rules' findings are certain: a closing quote they fix
        // is theirs, not LanguageTool's (`withoutLocalQuotes`). Other spans
        // LanguageTool flags stay LanguageTool's; the model comes last.
        const quotes = localRules ? quoteIssues(segment.text) : [];
        const lt = withoutLocalQuotes(fromLt, quotes);
        const local = quotes.filter((issue) => !lt.some((other) => overlaps(issue, other)));
        const answer = cached(segment.text) || partials.get(segment.text) || [];
        const model = answer.filter((issue) => ![...lt, ...local].some((other) => duplicate(issue, other)));
        for (const issue of [...lt, ...local, ...model]) {
          if (ignored.has(ignoreKey(segment.text, issue))) continue;
          if (wrongKeys.size && wrongKeys.has(wrongKeyOf(segment.text, issue))) continue;
          // "hope know" → "hope this" in front of "this": wrong whoever made it.
          if (doublesWord(segment.text, issue)) continue;
          issues.push({
            ...issue,
            key: `${segment.start}:${issue.start}:${issue.end}${issue.source === LT_SOURCE ? ":lt" : issue.source === RULE_SOURCE ? ":rule" : ""}`,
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
      // Each underline costs the app a bounds query per refresh: only those on
      // screen when the app says what that is, else those near the caret.
      const underlined = (issue) => {
        const start = issue.segmentStart + issue.start;
        if (doc.visible) return onScreen(start, issue.segmentStart + issue.end);
        return doc.full || doc.caret == null || Math.abs(start - doc.caret) < UNDERLINE_WINDOW;
      };
      return {
        issues,
        underlines: issues.filter(underlined).map((issue) => ({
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

    /**
     * Whether the suggestions for the field's `start..end` are all in, for
     * the rewrite card's "Improve": "done", "checking", or "failed" (part of
     * it could not be checked).
     */
    coverage(start, end) {
      if (!doc) return "failed";
      const inside = doc.segments.filter((s) => isCheckable(s.text) && s.start < end && start < s.start + s.text.length);
      if (inside.some((s) => !cached(s.text) && failed.has(s.text))) return "failed";
      const ltOpen = (text) => ltFingerprint && Date.now() >= ltPausedUntil && (!ltCache.has(ltKey(text)) || ltStale.has(ltKey(text)));
      if (inside.some((s) => !cached(s.text) || ltOpen(s.text) || verifyPending.has(s.text))) return "checking";
      return "done";
    },

    /**
     * Whether `text` is still one of the field's segments: the outcome
     * tracker asks, to tell "rechecked" from "edited" apart.
     */
    hasSegment(text) {
      return doc?.segments.some((segment) => segment.text === text) ?? false;
    },

    /**
     * Whether the segment `text` has been checked: the model's answer is in,
     * and LanguageTool's findings (when it is on) are in and judged. The
     * outcome tracker asks, to tell a suggestion the check dropped from one
     * not checked again yet.
     */
    isChecked(text) {
      if (!cached(text)) return false;
      const ltOpen = ltFingerprint && Date.now() >= ltPausedUntil && (!ltCache.has(ltKey(text)) || ltStale.has(ltKey(text)));
      return !ltOpen && !verifyPending.has(text);
    },

    /** The text of the segment now starting at `start`, when there is one. */
    segmentAt(start) {
      return doc?.segments.find((segment) => segment.start === start)?.text ?? null;
    },

    stats() {
      return {
        segments: doc?.segments.length ?? 0,
        cached: cache.size,
        pending: pending.size,
        inflight,
        languageTool: ltFingerprint ? { cached: ltCache.size, pending: ltPending.size, verifying: verifyPending.size, error: ltError } : null,
      };
    },
  };
}
