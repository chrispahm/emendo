import { emit, emitTo, invoke, listen, whenReady } from "./bridge.js";
import { getLanguage, setLanguage, t } from "./i18n.js";
import { SELECTION_KEY, closeRevision, endRewrite, onRewriteChange, onRewriteClick, onRewritePartial, openSelectionCard, renderRewriteCard, submitRevision, switchTab } from "./rewrite-card.js";
import { COMPOSE } from "./rewrite.js";
import { applyPlan, identityOf, outcomeIssue } from "./outcomes.js";
import { app, loadLanguage, state } from "./state.js";
import { report, reportFailure } from "./telemetry.js";
import { ICONS, escapeHtml } from "./ui.js";
import { REASONS, canOfferExample, exampleReport, wrongEntry } from "./wrong.js";

/** The card's word for a suggestion: the same identity the main window computes. */
const outcomeOf = (issue, outcome) => ({ identity: identityOf(outcomeIssue(issue)), outcome });

export const overlay = {
  expanded: false,
  // After a suggestion was applied or ignored, keep the card open a little
  // longer, so it does not vanish the moment the cursor leaves it.
  holdOpen: false,
  renderedSignature: "",
  listed: [],
  pointerInside: false,
  // Current card height while expanded (0 when collapsed).
  cardHeight: 0,
  busy: false,
  collapseTimer: null,
  // The underlined word whose card is open ({ key, rect }), if any.
  anchor: null,
  // Explanations fetched on demand: issue identity -> text ("" = none,
  // null = loading). Checks no longer include them; that made them ~3x faster.
  explanations: new Map(),
  // "issue": the card of one underlined word; "selection": the rewrite card
  // at the selection, whose state is `rw` (see openSelectionCard).
  kind: "issue",
  rw: null,
  // After "Ist falsch": the panel that asks why, in place of the suggestion
  // ({ issue, entry, identity, reason, offer, previewing, sent }), or null.
  feedback: null,
};

/**
 * The suggestion card of one underlined word. There is no badge in the field:
 * the card opens when the cursor rests on an underline, and its window exists
 * only while it is open.
 */
export function renderOverlay() {
  document.documentElement.classList.add("overlay-window");
  app.className = "overlay-root";
  app.dataset.mode = "collapsed";
  app.dataset.direction = "down";
  app.dataset.kind = "issue";
  app.innerHTML = `<section id="overlay-card" class="overlay-card" aria-live="polite"></section>`;
  const card = document.querySelector("#overlay-card");
  card.addEventListener("change", (event) => {
    if (overlay.kind === "selection") onRewriteChange(event);
    else if (event.target.classList.contains("example-check")) toggleExamplePreview(event.target.checked);
  });
  card.addEventListener("submit", (event) => {
    event.preventDefault();
    if (overlay.kind === "selection") submitRevision();
  });
  card.addEventListener("focusin", (event) => {
    // A click into the instruction field: let the panel take the keyboard.
    if (event.target.name === "instruction") void invoke("set_overlay_focus", { focus: true });
  });
  card.addEventListener("keydown", (event) => {
    if (event.key === "Escape" && overlay.kind === "selection") closeRevision();
    // The suggestions in Improve's text are toggles, not <button>s, so they wrap with the text.
    if ((event.key === "Enter" || event.key === " ") && event.target.classList.contains("rw-edit")) {
      event.preventDefault();
      onRewriteClick(event.target);
    }
  });
  card.addEventListener("click", (event) => {
    const button = event.target.closest("button, .rw-edit");
    if (!button || button.disabled) return;
    if (overlay.kind === "selection") {
      onRewriteClick(button);
      return;
    }
    if (button.classList.contains("replacement")) {
      void applyIssue(overlay.listed[Number(button.dataset.index)], button);
    } else if (button.classList.contains("ignore")) {
      ignoreIssue(overlay.listed[Number(button.dataset.index)]);
    } else if (button.classList.contains("wrong")) {
      markWrong(overlay.listed[Number(button.dataset.index)]);
    } else if (button.classList.contains("reason")) {
      setWrongReason(button.dataset.reason);
    } else if (button.classList.contains("wrong-undo")) {
      undoWrong();
    } else if (button.classList.contains("wrong-close")) {
      closeFeedback();
      renderOverlayState();
    } else if (button.classList.contains("example-cancel")) {
      toggleExamplePreview(false);
    } else if (button.classList.contains("example-send")) {
      sendExample();
    } else if (button.classList.contains("copy-fix")) {
      copyFix(overlay.listed[Number(button.dataset.index)], button);
    } else if (button.classList.contains("add-word")) {
      addToDictionary(overlay.listed[Number(button.dataset.index)]);
    }
  });
  // In Tauri, hover comes from the native cursor tracker ("overlay-pointer"),
  // because WebKit gets no mouse-moved events while the app is inactive. DOM
  // events still drive the browser mock.
  app.addEventListener("pointerenter", () => setOverlayPointer(true, "dom"));
  app.addEventListener("pointerleave", () => setOverlayPointer(false, "dom"));
  renderOverlayState();
}

function setOverlayPointer(inside, source) {
  if (import.meta.env.DEV) console.info("[emendo] pointer", inside ? "inside" : "outside", source, { holdOpen: overlay.holdOpen });
  overlay.pointerInside = inside;
  clearTimeout(overlay.collapseTimer);
  if (inside) {
    overlay.holdOpen = false;
  } else {
    // The rewrite card is bigger and further from its handle: give the
    // cursor more time, and keep it while an instruction is being typed.
    const delay = overlay.holdOpen || overlay.feedback ? 4000 : overlay.kind === "selection" ? 1200 : 350;
    overlay.collapseTimer = setTimeout(() => {
      // Compose takes a while and is asked for on purpose: it stays until
      // the selection changes (a click into the text) or it is accepted.
      if (!overlay.rw?.revising && overlay.rw?.tab !== COMPOSE) void setOverlayExpanded(false);
    }, delay);
  }
}

/**
 * Height the card needs for its content. Expanded, the card is stretched to
 * the window, so lift the stretch for one synchronous measurement (no paint
 * happens in between).
 */
function naturalCardHeight() {
  const card = document.querySelector("#overlay-card");
  card.classList.add("measuring");
  const height = card.offsetHeight;
  card.classList.remove("measuring");
  return height;
}

/**
 * Resizes the open card to its content without hiding it. While the cursor is
 * on the card it only grows: shrinking would pull the remaining suggestions
 * out from under the cursor (and, opening upwards, the card itself).
 */
export async function fitExpandedCard({ force = false } = {}) {
  if (!overlay.expanded || overlay.busy) return;
  const natural = naturalCardHeight();
  if (!force && overlay.pointerInside && natural <= overlay.cardHeight) return;
  overlay.cardHeight = natural;
  try {
    app.dataset.direction = await invoke("set_overlay_expanded", { expanded: true, cardHeight: natural, cardWidth: cardWidth(), anchor: overlay.anchor?.rect ?? null });
    if (import.meta.env.DEV) requestAnimationFrame(() => window.__devLayout?.());
  } catch (error) {
    console.warn("[emendo] overlay resize failed", error);
    reportFailure("overlay-resize", error);
  }
}

/** Width of the open card: the rewrite card is wider than a word's. */
function cardWidth() {
  return overlay.kind === "selection" ? parseFloat(getComputedStyle(app).getPropertyValue("--card-width")) : null;
}

export async function setOverlayExpanded(expanded) {
  if (overlay.expanded === expanded || overlay.busy || !state.overlay) return;
  if (!expanded) overlay.holdOpen = false;
  overlay.busy = true;
  overlay.expanded = expanded;
  const cardHeight = naturalCardHeight();
  overlay.cardHeight = expanded ? cardHeight : 0;
  // Hide everything while the native window resizes, so the content never
  // flashes at the old window position.
  app.dataset.mode = "resizing";
  try {
    const direction = await invoke("set_overlay_expanded", { expanded, cardHeight, cardWidth: cardWidth(), anchor: expanded ? overlay.anchor?.rect ?? null : null });
    app.dataset.direction = direction;
    console.info("[emendo] overlay", expanded ? "expanded" : "collapsed", { direction, cardHeight });
    if (expanded) requestExplanations(overlay.listed);
    if (import.meta.env.DEV && expanded) requestAnimationFrame(() => window.__devLayout?.());
  } catch (error) {
    console.warn("[emendo] overlay resize failed", error);
    reportFailure("overlay-resize", error);
    overlay.expanded = false;
  } finally {
    app.dataset.mode = overlay.expanded ? "expanded" : "collapsed";
    overlay.busy = false;
    if (!overlay.expanded && overlay.kind === "selection") endRewrite();
    if (!overlay.expanded) closeFeedback();
    if (!overlay.expanded && overlay.anchor) {
      overlay.anchor = null;
      renderOverlayState();
    }
  }
}

/**
 * The cursor rests on an underlined word (the native tracker waits until it
 * does): open the card for that suggestion.
 */
function onUnderlineHover(hover) {
  // The compose shortcut while the selection's card is open: switch to Compose.
  if (hover?.tab && overlay.rw && overlay.anchor?.key === hover.key) {
    switchTab(hover.tab);
    return;
  }
  if (!hover || overlay.anchor?.key === hover.key) return;
  const open = hover.key === SELECTION_KEY ? openSelectionCard : openAnchoredCard;
  open(hover).catch((error) => console.error("[emendo] anchored card failed", String(error)));
}

async function openAnchoredCard(hover) {
  if (overlay.busy || !state.overlay?.issues?.some((issue) => issue.key === hover.key)) return;
  // While typing an instruction, the rewrite card stays.
  if (overlay.rw?.revising) return;
  if (overlay.kind === "selection") endRewrite();
  closeFeedback();
  overlay.anchor = hover;
  renderOverlayState();
  if (overlay.expanded) await fitExpandedCard({ force: true });
  else await setOverlayExpanded(true);
}

function categoryLabel(id, categories = [], source) {
  const category = categories.find((c) => c.id === id);
  const color = category?.color || "var(--text-tertiary)";
  const via = source === "languagetool" ? `<span class="suggestion-source">LanguageTool</span>` : "";
  return `<div class="suggestion-meta"><span class="dot" style="--dot:${escapeHtml(color)}"></span>${escapeHtml(category?.name || id || t("category.fallback"))}${via}</div>`;
}

function issuesOf(data) {
  return data?.issues || [];
}

const explanationKey = (issue) => `${issue.segmentText}\u0000${issue.start}:${issue.end}:${issue.replacement}`;
/** At most this many explanations are requested at once (one request). */
const EXPLAIN_BATCH = 8;

/** Fetches explanations for the suggestions an open card shows. */
function requestExplanations(listed) {
  const missing = listed
    .filter((issue) => !issue.message && !overlay.explanations.has(explanationKey(issue)))
    .slice(0, EXPLAIN_BATCH);
  if (!missing.length) return;
  missing.forEach((issue) => overlay.explanations.set(explanationKey(issue), null));
  const items = missing.map((issue) => ({
    context: issue.segmentText,
    original: issue.segmentText.slice(issue.start, issue.end),
    replacement: issue.replacement ?? "",
  }));
  invoke("explain_issues", { items })
    .then((texts) => missing.forEach((issue, i) => overlay.explanations.set(explanationKey(issue), texts[i] || "")))
    .catch((error) => {
      console.warn("[emendo] explanations failed", error);
      missing.forEach((issue) => overlay.explanations.set(explanationKey(issue), ""));
    })
    .finally(() => {
      renderOverlayState();
      void fitExpandedCard();
    });
}

/** Hides a suggestion for good (until the paragraph changes). */
function ignoreIssue(issue) {
  state.overlay = { ...state.overlay, issues: state.overlay.issues.filter((other) => other !== issue) };
  overlay.holdOpen = true;
  renderOverlayState();
  // The record is resolved before the checker hears of the dismissal, so
  // the next observe cannot close it as edited or rechecked first.
  void emitTo("main", "issue-outcome", outcomeOf(issue, "ignored"));
  void emitTo("main", "issue-ignored", { segmentText: issue.segmentText, start: issue.start, end: issue.end, replacement: issue.replacement });
}

/** The word of a spelling finding is right: hide it everywhere, now and later. */
function addToDictionary(issue) {
  const word = issue.segmentText.slice(issue.start, issue.end);
  const sameWord = (other) => other.spelling && other.segmentText.slice(other.start, other.end) === word;
  // Every hidden spelling finding of the word closes as "dictionary".
  state.overlay.issues.filter(sameWord).forEach((other) => {
    void emitTo("main", "issue-outcome", outcomeOf(other, "dictionary"));
  });
  state.overlay = { ...state.overlay, issues: state.overlay.issues.filter((other) => !sameWord(other)) };
  overlay.holdOpen = true;
  renderOverlayState();
  invoke("add_to_dictionary", { word }).catch((error) => {
    console.warn("[emendo] adding to the dictionary failed", error);
    reportFailure("add-to-dictionary", error);
  });
}

/**
 * "Ist falsch": hides the suggestion for good (stored in the settings), and
 * asks — optionally — why. The outcome record waits for the answer
 * (`issue-holding`) until the panel closes.
 */
function markWrong(issue) {
  closeFeedback();
  const entry = wrongEntry(issue, new Date().toISOString());
  const identity = identityOf(outcomeIssue(issue));
  state.overlay = { ...state.overlay, issues: state.overlay.issues.filter((other) => other !== issue) };
  overlay.holdOpen = true;
  overlay.feedback = { issue, entry, identity, reason: null, offer: false, previewing: false, sent: false };
  void emitTo("main", "issue-holding", { identity, reason: null });
  invoke("mark_wrong", { entry }).catch((error) => {
    console.warn("[emendo] marking as wrong failed", error);
    reportFailure("mark-wrong", error);
  });
  renderOverlayState();
  void fitExpandedCard({ force: true });
  // The example is offered only when extended telemetry, which sends it
  // anyway, is off and there is a server to send it to.
  const feedback = overlay.feedback;
  Promise.all([invoke("get_telemetry_info"), invoke("get_config")])
    .then(([info, config]) => {
      if (overlay.feedback !== feedback) return;
      feedback.offer = canOfferExample({ url: info?.url, extended: Boolean(config?.telemetry_extended) });
      renderOverlayState();
      void fitExpandedCard({ force: true });
    })
    .catch(() => {});
}

/** A reason chip: picks it, or unpicks it when it was picked. */
function setWrongReason(reason) {
  const feedback = overlay.feedback;
  if (!feedback || !REASONS.includes(reason)) return;
  feedback.reason = feedback.reason === reason ? null : reason;
  feedback.entry = { ...feedback.entry, reason: feedback.reason };
  void emitTo("main", "issue-holding", { identity: feedback.identity, reason: feedback.reason });
  invoke("mark_wrong", { entry: feedback.entry }).catch((error) => reportFailure("mark-wrong", error));
  renderOverlayState();
}

/** "Rückgängig": the suggestion is back, as if it had never been marked. */
function undoWrong() {
  const feedback = overlay.feedback;
  if (!feedback) return;
  overlay.feedback = null;
  const { sentence, start, end, replacement } = feedback.entry;
  invoke("unmark_wrong", { sentence, start, end, replacement }).catch((error) => reportFailure("unmark-wrong", error));
  void emitTo("main", "issue-released", { identity: feedback.identity });
  if (!state.overlay.issues.some((other) => other.key === feedback.issue.key)) {
    state.overlay = { ...state.overlay, issues: [...state.overlay.issues, feedback.issue] };
  }
  renderOverlayState();
  void fitExpandedCard({ force: true });
}

/** The panel closes (✕, the card closes, another word): the outcome goes out with the reason. */
function closeFeedback() {
  const feedback = overlay.feedback;
  if (!feedback) return;
  overlay.feedback = null;
  void emitTo("main", "issue-outcome", { identity: feedback.identity, outcome: "wrong", extra: { reason: feedback.reason } });
}

function toggleExamplePreview(on) {
  if (!overlay.feedback) return;
  overlay.feedback.previewing = on;
  renderOverlayState();
  void fitExpandedCard({ force: true });
}

/** "Senden": the one example, exactly as the preview shows it. */
function sendExample() {
  const feedback = overlay.feedback;
  if (!feedback?.offer || !feedback.previewing) return;
  void report("wrong-suggestion-report", exampleReport(feedback.issue, feedback.reason));
  feedback.previewing = false;
  feedback.sent = true;
  renderOverlayState();
}

/** The panel after "Ist falsch". */
function feedbackHtml(feedback) {
  const { issue, reason, offer, previewing, sent } = feedback;
  // The preview shows every field the report carries.
  const report = exampleReport(issue, reason);
  const original = issue.segmentText.slice(issue.start, issue.end);
  const reasons = REASONS.map((value) => `<button class="reason" type="button" data-reason="${value}" aria-pressed="${value === reason}">${escapeHtml(t(`overlay.reason.${value}`))}</button>`).join("");
  const preview = previewing
    ? `<div class="example-preview">
        <div class="example-label">${escapeHtml(t("overlay.example.preview"))}</div>
        <div class="example-text">${escapeHtml(issue.segmentText.slice(0, issue.start))}<mark>${escapeHtml(original)}</mark>${escapeHtml(issue.segmentText.slice(issue.end))}</div>
        <div class="example-label">${escapeHtml(t("overlay.example.meta", { replacement: issue.replacement ?? "", reason: reason ? t(`overlay.reason.${reason}`) : "–", details: [report.category, report.source, report.rule].filter(Boolean).join(", ") }))}</div>
        <div class="example-actions">
          <button class="example-cancel" type="button">${escapeHtml(t("overlay.example.cancel"))}</button>
          <button class="example-send" type="button">${escapeHtml(t("overlay.example.submit"))}</button>
        </div>
      </div>`
    : "";
  const example = !offer
    ? ""
    : sent
      ? `<p class="example-sent">${escapeHtml(t("overlay.example.sent"))}</p>`
      : `<label class="example-toggle"><input class="example-check" type="checkbox"${previewing ? " checked" : ""} />${escapeHtml(t("overlay.example.send"))}</label>${preview}`;
  return `
    <div class="wrong-feedback">
      <div class="wrong-status"><span>${escapeHtml(t("overlay.wrong.done"))}</span><button class="wrong-undo" type="button">${escapeHtml(t("overlay.undo"))}</button></div>
      <div class="wrong-ask">
        <div class="wrong-ask-head"><span>${escapeHtml(t("overlay.wrong.why"))}</span><button class="wrong-close" type="button" aria-label="${escapeHtml(t("overlay.wrong.close"))}">✕</button></div>
        <div class="wrong-reasons">${reasons}</div>
        ${example}
      </div>
    </div>`;
}

export function renderOverlayState() {
  const card = document.querySelector("#overlay-card");
  const data = state.overlay;
  if (!card || !data) return;
  if (overlay.kind === "selection") {
    renderRewriteCard(card);
    return;
  }
  if (overlay.feedback) {
    const { issue, entry, identity, ...shown } = overlay.feedback;
    const signature = JSON.stringify({ feedback: shown, key: issue.key, language: getLanguage() });
    if (signature === overlay.renderedSignature) return;
    overlay.renderedSignature = signature;
    card.innerHTML = feedbackHtml(overlay.feedback);
    overlay.listed = [];
    return;
  }
  // Rebuilding the card between mouse-down and mouse-up swallows the click,
  // so only touch the DOM when something visible changed.
  const anchored = overlay.anchor && issuesOf(data).find((issue) => issue.key === overlay.anchor.key);
  if (overlay.anchor && !anchored) {
    // The suggestion was applied, ignored or re-checked away.
    overlay.anchor = null;
    if (overlay.expanded) void setOverlayExpanded(false);
  }
  const listed = anchored ? [anchored] : [];
  const explanations = listed.map((issue) => overlay.explanations.get(explanationKey(issue)));
  const signature = JSON.stringify({ listed, categories: data.categories, explanations, docsView: data.docsView, language: getLanguage() });
  if (signature === overlay.renderedSignature) return;
  overlay.renderedSignature = signature;
  card.innerHTML = `
    <ol class="suggestions">
      ${listed.map((issue, index) => {
        const original = issue.segmentText.slice(issue.start, issue.end);
        const message = issue.message || overlay.explanations.get(explanationKey(issue));
        return `
          <li class="suggestion">
            ${categoryLabel(issue.category, data.categories, issue.source)}
            ${issue.replacement != null ? `
              <div class="change">
                ${original.trim() ? `<del>${escapeHtml(original)}</del>${ICONS.arrow}` : ""}
                <button class="replacement" data-index="${index}" type="button" title="${escapeHtml(t("overlay.apply"))}">
                  ${issue.replacement ? `<ins>${escapeHtml(issue.replacement)}</ins>` : `<em>${escapeHtml(t("overlay.remove"))}</em>`}
                </button>
              </div>` : ""}
            ${message === null ? `<p class="explaining" aria-label="${escapeHtml(t("overlay.explaining"))}"></p>` : message ? `<p>${escapeHtml(message)}</p>` : ""}
            <div class="suggestion-actions">
              <button class="ignore" data-index="${index}" type="button">${escapeHtml(t("overlay.ignore"))}</button>
              <button class="wrong" data-index="${index}" type="button">${escapeHtml(t("overlay.wrong"))}</button>
              ${issue.spelling ? `<button class="add-word" data-index="${index}" type="button">${escapeHtml(t("overlay.add_word"))}</button>` : ""}
            </div>
          </li>`;
      }).join("")}
    </ol>`;
  overlay.listed = listed;
  // The card shows these suggestions now; the record may be seen more than
  // once (again when the explanation arrives) — `seen` only sets flags.
  for (const issue of listed) {
    void emitTo("main", "issue-seen", {
      identity: identityOf(outcomeIssue(issue)),
      explained: Boolean(issue.message || overlay.explanations.get(explanationKey(issue))),
    });
  }
  if (overlay.expanded && app.dataset.mode !== "resizing") requestExplanations(listed);
  if (import.meta.env.DEV) requestAnimationFrame(() => window.__devLayout?.());
}

/** Copies a suggestion the app does not take (Word for the web). */
function copyFix(issue, button) {
  invoke("copy_text", { text: issue.replacement }).then(() => {
    button.textContent = t("rewrite.copied");
  }).catch((error) => {
    console.warn("[emendo] copy failed", error);
    reportFailure("copy", error);
  });
}

/**
 * Applies one suggestion. The main window's checker gets the new paragraph
 * text with the remaining suggestions, so nothing has to be re-checked and
 * further suggestions can be applied right away.
 */
async function applyIssue(issue, button) {
  const docsView = state.overlay.docsView;
  if (docsView) button.disabled = true;
  // Most apps take the fix in well under 100 ms; Google Docs needs a few
  // hundred. Show that the click arrived once it takes noticeably long.
  const pending = setTimeout(() => button.classList.add("applying"), 120);
  const { newText, remaining, carried } = applyPlan(issue, state.overlay.issues);
  const { identity } = outcomeOf(issue, "applied");
  // Before the fix: apply_fix changes the field while it runs, and the main
  // window may see the new text before anything the card sends afterwards.
  // Marked as applying, the record closes as applied (and the paragraph's
  // other suggestions keep theirs) whichever comes first.
  await emitTo("main", "issue-applying", { identity, carried }).catch(() => {});
  try {
    await invoke("apply_fix", {
      segmentStart: issue.segmentStart,
      segmentText: issue.segmentText,
      start: issue.start,
      end: issue.end,
      replacement: issue.replacement,
      docsView,
    });
  } catch (error) {
    clearTimeout(pending);
    button.classList.remove("applying");
    console.warn("[emendo] apply_fix failed", error);
    void emitTo("main", "issue-apply-failed", { identity, carried });
    button.classList.add("failed");
    button.disabled = true;
    button.title = String(error);
    // Word for the web takes a fix only over a selection: say so, and offer
    // the text to copy.
    const wordWeb = String(error) === t("fix.word_web");
    if ((docsView || wordWeb) && button.isConnected) {
      const message = document.createElement("p");
      message.setAttribute("role", "alert");
      message.textContent = String(error);
      if (wordWeb && issue.replacement) {
        const copy = document.createElement("button");
        copy.type = "button";
        copy.className = "copy-fix";
        copy.dataset.index = button.dataset.index;
        copy.textContent = t("rewrite.copy");
        message.append(" ", copy);
      }
      button.closest(".change").after(message);
      void fitExpandedCard({ force: true });
    }
    return;
  }
  clearTimeout(pending);
  overlay.holdOpen = true;
  // Show the result immediately; the main window publishes the full state next.
  state.overlay = { ...state.overlay, issues: state.overlay.issues.filter((other) => other !== issue) };
  renderOverlayState();
  // Closes the record when the main window has not seen the new text yet.
  void emitTo("main", "issue-outcome", outcomeOf(issue, "applied"));
  void emitTo("main", "fix-applied", { segmentStart: issue.segmentStart, oldText: issue.segmentText, newText, remaining });
}

export async function initOverlay() {
  await Promise.all([
    listen("language-changed", ({ payload }) => {
      setLanguage(payload);
      renderOverlayState();
      void fitExpandedCard();
    }),
    listen("overlay-state", ({ payload }) => {
      state.overlay = payload;
      renderOverlayState();
      // Re-check while the card is open: fit it to the new content.
      void fitExpandedCard();
      void emit("overlay-rendered", { issueCount: payload.issues?.length || 0 });
    }),
    listen("overlay-pointer", ({ payload }) => setOverlayPointer(Boolean(payload), "native")),
    listen("underline-hover", ({ payload }) => onUnderlineHover(payload)),
    // The text scrolled or its window moved: a card at a word would be stale.
    listen("underlines-moving", () => {
      if (overlay.anchor && overlay.expanded) void setOverlayExpanded(false);
    }),
    listen("overlay-hidden", () => {
      closeFeedback();
      overlay.expanded = false;
      overlay.holdOpen = false;
      overlay.anchor = null;
      endRewrite();
      app.dataset.mode = "collapsed";
    }),
    listen("rewrite-partial", ({ payload }) => onRewritePartial(payload)),
    listen("overlay-direction", ({ payload }) => {
      app.dataset.direction = payload;
    }),
  ]);
  await whenReady();
  await loadLanguage();
  renderOverlayState();
  void emit("overlay-ready");
}

/** The click-through layer that draws underlines over the focused field. */
/** The click-through layer that draws underlines over the focused field. */
export function renderUnderlines() {
  document.documentElement.classList.add("underline-window");
  app.className = "underline-root";
  let marks = [];
  let hovered = null;
  const draw = () => {
    app.innerHTML = marks
      .map((mark) => `<div class="${mark.handle ? "handle" : "mark"}${mark.key === hovered ? " hovered" : ""}" style="left:${mark.x}px;top:${mark.y}px;width:${mark.width}px;height:${mark.height}px;--mark:${escapeHtml(mark.color)}"></div>`)
      .join("");
  };
  void listen("underline-marks", ({ payload }) => {
    marks = payload;
    if (import.meta.env.DEV) console.info("[emendo] underline marks", marks.map((m) => `${m.key}@${m.x},${m.y} ${m.width}x${m.height}`));
    draw();
  });
  // Event names are global across windows (listen() hears every window's
  // events), so this must not reuse the overlay's "underline-hover".
  // Hidden instantly while the text moves, faded back in once it is still.
  void listen("underline-visibility", ({ payload }) => {
    if (import.meta.env.DEV) console.info("[emendo] underlines", payload ? "shown" : "hidden (moving)");
    app.classList.toggle("moving", !payload);
  });
  void listen("underline-highlight", ({ payload }) => {
    hovered = payload;
    draw();
  });
}
