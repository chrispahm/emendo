import { emitTo, invoke } from "./bridge.js";
import { getLanguage, t } from "./i18n.js";
import { COMPOSE, IMPROVE, REWRITE_LIMIT, TARGET_LANGUAGES, applyEdits, composeContext, composeText, defaultTarget, fillLanguage, fixPlan, improveSelection, matchLineBreaks, needsLanguage, rewriteOutcome, wordDiff } from "./rewrite.js";
import { identityOf, outcomeIssue } from "./outcomes.js";
import { fitExpandedCard, overlay, renderOverlayState, setOverlayExpanded } from "./overlay.js";
import { app, state } from "./state.js";
import { report, reportFailure } from "./telemetry.js";
import { ICONS, diagnosticError, escapeHtml } from "./ui.js";

/* ---------- Rewrite card at the selection ----------
   Hovering the handle left of a selection opens it. "Improve" shows the
   suggestions already found inside the selection and applies them without
   a request; a click on one leaves it out, and Accept ignores those left out. "Compose" takes the selection as a note of what to write and
   sends the field's text along as context; the other tabs are the configured modes, answered by the model
   (streamed, cached per selection and mode). */

/** Hover key of the selection handle (SELECTION_KEY in lib.rs). */
export const SELECTION_KEY = "selection";
/** Results key of a "Revise with AI" answer. */
const REVISION = "\u0000revision";
/** Results key of Compose's answer. */
const COMPOSED = "\u0000compose";
// Request ids of rewrites, apart from the checker's (both share cancel_check).
let nextRewriteId = 1_000_000_000;


const rewriteModes = () => state.overlay?.rewrite?.modes || [];
const sameSelection = (a, b) => a && b && a.start === b.start && a.end === b.end && a.text === b.text;

/**
 * The output currently shown: one record per ready output of the current
 * mode, opened the first time renderRewriteCard renders it. Improve recomputed
 * as more checks come in keeps its record — the text is updated in place, not
 * a new output. `events` starts with "shown".
 */
function trackReadyOutput(rw, view) {
  const mode = rw.revision ? "revision" : rw.tab;
  const input = view.kind === "improve" ? rw.selection.text : view.before;
  if (rw.outcome?.mode === mode) {
    if (rw.outcome.output !== view.text) rw.outcome.output = view.text;
    return;
  }
  rw.outcome = { mode, input, output: view.text, events: ["shown"] };
}

/**
 * Sends the shown output's record as a `rewrite-outcome`, at most once, then
 * drops it. The decision is made at report time: extended telemetry must be
 * on for the event to leave. The outcome is `null` when nothing was shown,
 * and a `null` outcome is never sent.
 */
function reportOutcome(rw) {
  const record = rw.outcome;
  rw.outcome = null;
  if (!record) return;
  const outcome = rewriteOutcome(record.events);
  if (!outcome) return;
  if (!state.overlay?.telemetryExtended) return;
  report("rewrite-outcome", { mode: record.mode, input: record.input, context: null, output: record.output, outcome });
}

/** Pushes `event` into the shown output's record and reports it. */
function reportOutcomeWith(rw, event) {
  if (!rw.outcome) return;
  rw.outcome.events.push(event);
  reportOutcome(rw);
}

export async function openSelectionCard(hover) {
  const selection = state.overlay?.selection;
  if (overlay.busy || !selection) return;
  const rewrite = state.overlay.rewrite || {};
  // The compose shortcut opens the card on Compose.
  const defaultTab = hover?.tab === COMPOSE ? COMPOSE : rewrite.defaultAction || IMPROVE;
  overlay.kind = "selection";
  app.dataset.kind = "selection";
  overlay.renderedSignature = "";
  overlay.anchor = hover;
  overlay.rw = {
    selection: { start: selection.start, end: selection.end, text: selection.text },
    docsView: state.overlay.docsView,
    tab: defaultTab === COMPOSE || rewriteModes().some((mode) => mode.id === defaultTab) ? defaultTab : IMPROVE,
    // Answers of the model: results key -> { status, text, error, requestId }.
    results: new Map(),
    running: null,
    language: rewrite.translateLanguage || defaultTarget(selection.text),
    // Compose: the field's text, read once per card ({ text } or { text: null } when unreadable).
    field: null,
    revising: false,
    revision: null,
    applying: false,
    error: null,
    copied: false,
    // Improve's suggestions the user left out (identities): ignored on Accept.
    deselected: new Set(),
    // Record of the output currently shown (see trackReadyOutput), null when
    // nothing was shown for this session or the record was reported.
    outcome: null,
  };
  renderOverlayState();
  if (overlay.expanded) await fitExpandedCard({ force: true });
  else await setOverlayExpanded(true);
  requestModeResult();
}

/** The card closed (or turned into a word's card): stop what it started. */
export function endRewrite() {
  const rw = overlay.rw;
  if (!rw) return;
  reportOutcomeWith(rw, "closed");
  cancelRewrite();
  if (rw.revising) void invoke("set_overlay_focus", { focus: false });
  overlay.rw = null;
  overlay.kind = "issue";
  app.dataset.kind = "issue";
  overlay.renderedSignature = "";
}

function closeSelectionCard() {
  if (overlay.rw) overlay.rw.revising = false;
  void setOverlayExpanded(false);
}

const currentMode = (rw) => rewriteModes().find((mode) => mode.id === rw.tab);
const resultKey = (rw, mode) => `${mode.id}\u0000${needsLanguage(mode.prompt) ? rw.language : ""}\u0000${mode.prompt}`;

function cancelRewrite() {
  const rw = overlay.rw;
  if (!rw?.running) return;
  invoke("cancel_check", { requestId: rw.running }).catch(() => {});
  rw.running = null;
}

/** Asks the model for the current tab's rewrite, unless it has it. */
function requestModeResult({ fresh = false } = {}) {
  const rw = overlay.rw;
  if (rw?.tab === COMPOSE && !rw.revision) {
    requestCompose(fresh);
    return;
  }
  const mode = rw && rw.tab !== IMPROVE && !rw.revision && currentMode(rw);
  if (!mode) return;
  const key = resultKey(rw, mode);
  const known = rw.results.get(key);
  if (known && known.status !== "error" && !fresh) return;
  if (rw.selection.text.length > REWRITE_LIMIT) {
    rw.results.set(key, { status: "error", error: t("rewrite.too_long", { max: REWRITE_LIMIT.toLocaleString(getLanguage()) }), final: true });
    refreshRewriteCard();
    return;
  }
  const instruction = needsLanguage(mode.prompt) ? fillLanguage(mode.prompt, rw.language) : mode.prompt;
  requestRewrite(key, rw.selection.text, instruction, fresh);
}

/** Asks the model to write what the selection (a note) says, with the field's text as context. */
function requestCompose(fresh) {
  const rw = overlay.rw;
  const known = rw.results.get(COMPOSED);
  if (known && known.status !== "error" && !fresh) return;
  if (rw.selection.text.length > REWRITE_LIMIT) {
    rw.results.set(COMPOSED, { status: "error", error: t("rewrite.too_long", { max: REWRITE_LIMIT.toLocaleString(getLanguage()) }), final: true });
    refreshRewriteCard();
    return;
  }
  requestRewrite(COMPOSED, rw.selection.text, "", fresh, (requestId) => Promise.all([fieldText(rw), composeBudget(rw)]).then(([text, budget]) => {
    if (rw.running !== requestId) throw "cancelled";
    rw.fieldText = text || "";
    const { context, total, kept } = composeContext(text, rw.selection, budget?.chars ?? 0);
    const entry = rw.results.get(COMPOSED);
    // What the card says it went by: the field's text (maybe cut), none
    // wanted, nothing besides the note, or nothing readable.
    if (entry?.requestId === requestId) {
      entry.context = context ? (kept < total ? "cut" : "used") : text == null ? "unreadable" : total ? "off" : "none";
      entry.contextSize = { kept, total, manual: Boolean(budget?.manual) };
    }
    return invoke("compose_text", { note: rw.selection.text, context, requestId, fresh });
  }));
}

/**
 * How many characters of context the model takes (see get_compose_budget in
 * lib.rs): read once per card. Without an answer, a cautious amount.
 */
async function composeBudget(rw) {
  if (!rw.budget) {
    rw.budget = invoke("get_compose_budget", { noteChars: rw.selection.text.length }).catch((error) => {
      console.warn("[emendo] the compose budget is unknown", error);
      return { chars: 16_000, manual: false };
    });
  }
  return rw.budget;
}

/** The field's whole text (read once per card); null when it cannot be read. */
async function fieldText(rw) {
  if (!rw.field) {
    rw.field = invoke("read_field_text").catch((error) => {
      console.warn("[emendo] reading the field for compose failed", error);
      return null;
    });
  }
  return rw.field;
}

/**
 * Starts a model request for results key `key`; `call` makes it (given the
 * request id), by default a rewrite of `text` as `instruction` says.
 */
function requestRewrite(key, text, instruction, fresh, call = (requestId) => invoke("rewrite_text", { text, instruction, requestId, fresh })) {
  const rw = overlay.rw;
  cancelRewrite();
  const requestId = nextRewriteId++;
  const entry = { status: "loading", text: "", requestId, base: text, instruction };
  rw.results.set(key, entry);
  rw.running = requestId;
  rw.error = null;
  refreshRewriteCard();
  call(requestId)
    .then((answer) => Object.assign(entry, { status: "done", text: answer }))
    .catch((error) => {
      // Cancelled (another tab, the card closed): asked again when needed.
      if (String(error) === "cancelled") {
        if (rw.results.get(key) === entry) rw.results.delete(key);
      } else {
        Object.assign(entry, { status: "error", error: diagnosticError(error) });
      }
    })
    .finally(() => {
      if (rw.running === requestId) rw.running = null;
      if (overlay.rw === rw) refreshRewriteCard();
    });
}

export function onRewritePartial({ requestId, text }) {
  const rw = overlay.rw;
  if (!rw || rw.running !== requestId) return;
  const entry = [...rw.results.values()].find((other) => other.requestId === requestId);
  if (!entry || entry.status !== "loading") return;
  entry.text = text;
  refreshRewriteCard();
}

function refreshRewriteCard() {
  renderOverlayState();
  void fitExpandedCard();
}

/**
 * What the card shows: `kind` is "loading", "clean" (Improve found
 * nothing), "unchecked" (it could not check), "improve", "model" (a mode's or a revision's answer), "error"
 * or "unchanged"; `text` is the text Accept would write.
 */
function rewriteView(rw) {
  const original = rw.selection.text;
  const composing = rw.tab === COMPOSE && !rw.revision;
  const entry = rw.revision
    ? rw.results.get(REVISION)
    : composing
      ? rw.results.get(COMPOSED)
      : rw.tab !== IMPROVE && currentMode(rw) ? rw.results.get(resultKey(rw, currentMode(rw))) : null;
  if (rw.revision || rw.tab !== IMPROVE) {
    const mode = currentMode(rw);
    // A translation or a composed text is new text: shown as it is, not as a diff.
    const plain = composing || (!rw.revision && mode && needsLanguage(mode.prompt));
    const base = { title: rw.revision ? t("rewrite.revised", { instruction: rw.revision.instruction }) : "", plain, before: entry?.base ?? original };
    if (!entry || (entry.status === "loading" && !entry.text)) return { ...base, kind: "loading", note: composing ? t("rewrite.compose.loading") : undefined };
    if (entry.status === "error") return { ...base, kind: "error", error: entry.error, final: entry.final };
    if (composing) {
      const size = entry.contextSize || {};
      const number = (value) => value.toLocaleString(getLanguage());
      const note = entry.status === "done" && entry.context
        ? t(`rewrite.compose.context.${entry.context === "cut" && size.manual ? "cut_manual" : entry.context}`, { kept: number(size.kept || 0), total: number(size.total || 0) })
        : undefined;
      return { ...base, kind: "model", text: composeText(original, entry.text, rw.fieldText), streaming: entry.status === "loading", note };
    }
    // With the selection's paragraph breaks: the card's diff shows only
    // what changed, and Accept writes breaks the field reads back as written.
    const text = matchLineBreaks(original, entry.text);
    if (entry.status === "done" && text.trim() === original.trim()) return { ...base, kind: "unchanged" };
    return { ...base, kind: "model", text, streaming: entry.status === "loading" };
  }
  const coverage = state.overlay?.selection?.coverage;
  const { edits, text } = improveSelection(rw.selection, state.overlay?.issues || []);
  if (!edits.length) {
    if (coverage === "checking") return { kind: "loading", note: t("rewrite.checking") };
    if (coverage === "failed") return { kind: "unchecked", note: t("rewrite.unchecked") };
    return { kind: "clean", note: t("rewrite.clean.hint") };
  }
  const marked = edits.map((edit) => ({ ...edit, off: rw.deselected.has(editIdentity(edit)) }));
  const chosen = marked.filter((edit) => !edit.off);
  const title = !chosen.length
    ? t("rewrite.improve.none")
    : chosen.length < edits.length
      ? t("rewrite.improve.some", { count: chosen.length, total: edits.length })
      : t("rewrite.improve.title", { count: edits.length });
  const note = coverage === "checking" ? t("rewrite.checking") : coverage === "failed" ? t("rewrite.unchecked") : t("rewrite.toggle.hint");
  return { kind: "improve", title, edits: marked, text: chosen.length === edits.length ? text : applyEdits(rw.selection.text, chosen), note };
}

const editIdentity = (edit) => identityOf(outcomeIssue(edit.issue));

const diffHtml = (runs) => runs.map((run) => (run.type === "same" ? escapeHtml(run.text) : `<${run.type}>${escapeHtml(run.text)}</${run.type}>`)).join("");

/** A left-out suggestion: the words stay as they are, the suggestion is crossed out. */
const skippedHtml = (runs) => runs.map((run) => (run.type === "same" ? escapeHtml(run.text) : run.type === "del" ? `<span class="kept">${escapeHtml(run.text)}</span>` : `<s>${escapeHtml(run.text)}</s>`)).join("");

/**
 * The selection with each suggestion marked; only the words it changes are
 * struck. Each suggestion is a toggle: a click leaves it out or takes it back.
 */
function improveHtml(text, edits) {
  let html = "";
  let at = 0;
  for (const [index, edit] of edits.entries()) {
    const runs = wordDiff(text.slice(edit.start, edit.end), edit.replacement);
    const label = t(edit.off ? "rewrite.toggle.on" : "rewrite.toggle.off");
    html += escapeHtml(text.slice(at, edit.start))
      + `<span class="rw-edit" role="button" tabindex="0" data-action="toggle" data-index="${index}" aria-pressed="${!edit.off}" title="${escapeHtml(label)}">${edit.off ? skippedHtml(runs) : diffHtml(runs)}</span>`;
    at = edit.end;
  }
  return html + escapeHtml(text.slice(at));
}

/**
 * A rewrite as a diff against `before`, or as plain text when most of it is
 * new (a diff of a rephrased sentence is mostly strike-through and hard to read).
 */
function rewriteHtml(before, after) {
  const runs = wordDiff(before, after);
  const kept = runs.filter((run) => run.type === "same").reduce((sum, run) => sum + run.text.trim().length, 0);
  return kept >= 0.5 * Math.max(before.trim().length, after.trim().length) ? diffHtml(runs) : escapeHtml(after);
}

const skeleton = `<div class="rw-skeleton" aria-hidden="true"><span></span><span></span><span></span></div>`;

function rewriteBodyHtml(rw, view) {
  switch (view.kind) {
    case "loading":
      return `${view.title ? `<div class="rw-title">${escapeHtml(view.title)}</div>` : ""}${skeleton}${view.note ? `<p class="rw-note">${escapeHtml(view.note)}</p>` : ""}`;
    case "clean":
      return `<div class="rw-clean">${ICONS.check}<div><div class="rw-title">${escapeHtml(t("rewrite.clean.title"))}</div><p class="rw-note">${escapeHtml(view.note)}</p></div></div>`;
    case "unchecked":
      return `<div class="rw-title">${escapeHtml(t("rewrite.unchecked.title"))}</div><p class="rw-note">${escapeHtml(view.note)}</p>`;
    case "error":
      return `<p class="rw-error-text">${escapeHtml(t("rewrite.failed", { error: view.error }))}</p>${view.final ? "" : `<button class="rw-link" data-action="retry" type="button">${escapeHtml(t("rewrite.retry"))}</button>`}`;
    case "unchanged":
      return `${view.title ? `<div class="rw-title">${escapeHtml(view.title)}</div>` : ""}<p class="rw-note">${escapeHtml(t("rewrite.unchanged"))}</p>`;
    case "improve":
      return `<div class="rw-title">${escapeHtml(view.title)}</div><div class="rw-text">${improveHtml(rw.selection.text, view.edits)}</div>${view.note ? `<p class="rw-note">${escapeHtml(view.note)}</p>` : ""}`;
    default: {
      const text = view.plain ? escapeHtml(view.text) : rewriteHtml(view.before, view.text);
      return `${view.title ? `<div class="rw-title">${escapeHtml(view.title)}</div>` : ""}<div class="rw-text${view.streaming ? " streaming" : ""}">${text}</div>${view.note ? `<p class="rw-note">${escapeHtml(view.note)}</p>` : ""}`;
    }
  }
}

function languageOptions(selected) {
  const names = new Intl.DisplayNames([getLanguage()], { type: "language", languageDisplay: "dialect" });
  return TARGET_LANGUAGES.map((code) => ({ code, name: names.of(code) || code }))
    .sort((a, b) => a.name.localeCompare(b.name, getLanguage()))
    .map(({ code, name }) => `<option value="${code}"${code === selected ? " selected" : ""}>${escapeHtml(name)}</option>`)
    .join("");
}

export function renderRewriteCard(card) {
  const rw = overlay.rw;
  if (!rw) return;
  // The selection changed (or is gone): the card no longer fits it. While
  // fixes are applied it changes on purpose; the card closes after that, or
  // stays to show why applying failed.
  if (!rw.applying && !rw.error
    && (state.overlay?.docsView !== rw.docsView || !sameSelection(state.overlay?.selection, rw.selection))) {
    if (overlay.expanded) closeSelectionCard();
    return;
  }
  if (!card.querySelector(".rw")) {
    card.innerHTML = `
      <div class="rw">
        <div class="rw-main"></div>
        <form class="rw-revise" hidden>
          <button class="rw-icon" data-action="back" type="button">${ICONS.back}</button>
          <input name="instruction" type="text" autocomplete="off" spellcheck="false" />
          <button class="rw-send" type="submit">${ICONS.send}</button>
        </form>
      </div>`;
  }
  const view = rewriteView(rw);
  const ready = view.kind === "improve" || (view.kind === "model" && !view.streaming);
  if (ready) trackReadyOutput(rw, view);
  const modes = rewriteModes();
  const mode = currentMode(rw);
  const defaultAction = state.overlay?.rewrite?.defaultAction || IMPROVE;
  const signature = JSON.stringify({ view, tab: rw.tab, modes, language: rw.language, revising: rw.revising, applying: rw.applying, error: rw.error, stale: rw.stale, copied: rw.copied, defaultAction, ui: getLanguage() });
  const form = card.querySelector(".rw-revise");
  form.hidden = !rw.revising;
  form.elements.instruction.placeholder = t("rewrite.revise.placeholder");
  form.querySelector("[data-action=back]").title = t("rewrite.revise.back");
  form.querySelector(".rw-send").title = t("rewrite.revise.send");
  if (signature === overlay.renderedSignature) return;
  overlay.renderedSignature = signature;
  const insert = !rw.revision && mode && needsLanguage(mode.prompt);
  const composing = !rw.revision && rw.tab === COMPOSE;
  // Every suggestion left out: Accept ignores them all.
  const acceptLabel = insert || composing ? "rewrite.insert" : view.kind === "improve" && view.edits.every((edit) => edit.off) ? "overlay.ignore" : "rewrite.accept";
  const tabs = [{ id: IMPROVE, name: t("rewrite.improve") }, { id: COMPOSE, name: t("rewrite.compose") }, ...modes];
  card.querySelector(".rw-main").innerHTML = `
    <nav class="rw-tabs" role="tablist">
      ${tabs.map((tab) => `<button class="rw-tab" role="tab" type="button" data-action="tab" data-tab="${escapeHtml(tab.id)}" aria-selected="${tab.id === rw.tab}">${escapeHtml(tab.name)}</button>`).join("")}
      <label class="rw-more" hidden><span>${escapeHtml(t("rewrite.more"))}</span><select data-action="more" aria-label="${escapeHtml(t("rewrite.more"))}"></select></label>
    </nav>
    <div class="rw-body">
      <div class="rw-result" data-kind="${view.kind}">${rewriteBodyHtml(rw, view)}</div>
      ${rw.error ? `<p class="rw-error-text">${escapeHtml(rw.error)}</p>` : ""}
      <div class="rw-actions">
        ${view.kind === "clean" || view.kind === "unchecked" || view.kind === "error" ? "" : `<button class="rw-button primary" data-action="accept" type="button" ${ready && !rw.applying && !rw.stale ? "" : "disabled"}>${escapeHtml(t(acceptLabel))}</button>`}
        ${rw.revising ? "" : `<button class="rw-button" data-action="revise" type="button" ${ready || view.kind === "clean" || view.kind === "unchecked" ? "" : "disabled"}>${ICONS.sparkle}${escapeHtml(t("rewrite.revise"))}</button>`}
        ${insert ? `<label class="rw-language"><select data-action="language" aria-label="${escapeHtml(t("rewrite.language"))}">${languageOptions(rw.language)}</select></label>` : ""}
        <span class="rw-spacer"></span>
        ${ready ? `<button class="rw-icon" data-action="copy" type="button" title="${escapeHtml(t(rw.copied ? "rewrite.copied" : "rewrite.copy"))}">${rw.copied ? ICONS.check : ICONS.copy}</button>` : ""}
        ${rw.revision || rw.tab !== IMPROVE ? `<button class="rw-icon" data-action="again" type="button" title="${escapeHtml(t("rewrite.again"))}" ${rw.running ? "disabled" : ""}>${ICONS.again}</button>` : `<button class="rw-icon" data-action="recheck" type="button" title="${escapeHtml(t("rewrite.recheck"))}" ${view.kind === "loading" ? "disabled" : ""}>${ICONS.again}</button>`}
        <label class="rw-icon rw-gear" title="${escapeHtml(t("rewrite.default_action"))}">${ICONS.options}<select data-action="default" aria-label="${escapeHtml(t("rewrite.default_action"))}"><optgroup label="${escapeHtml(t("rewrite.default_action"))}">
          ${tabs.filter((tab) => tab.id !== COMPOSE).map((tab) => `<option value="${escapeHtml(tab.id)}"${tab.id === defaultAction ? " selected" : ""}>${escapeHtml(tab.name)}</option>`).join("")}
        </optgroup></select></label>
      </div>
    </div>`;
  fitTabs(card, rw);
  if (import.meta.env.DEV) requestAnimationFrame(() => window.__devLayout?.());
}

/** Tabs that do not fit move into the "More" menu (never Improve or the open one). */
function fitTabs(card, rw) {
  const nav = card.querySelector(".rw-tabs");
  const more = nav.querySelector(".rw-more");
  const tabs = [...nav.querySelectorAll(".rw-tab")];
  const hidden = [];
  const overflows = () => nav.scrollWidth > nav.clientWidth + 1;
  if (!overflows()) return;
  more.hidden = false;
  for (const tab of tabs.slice(1).reverse()) {
    if (!overflows()) break;
    if (tab.dataset.tab === rw.tab) continue;
    tab.hidden = true;
    hidden.unshift(tab);
  }
  more.querySelector("select").innerHTML = `<option value="" selected disabled>${escapeHtml(t("rewrite.more"))}</option>` + hidden.map((tab) => `<option value="${escapeHtml(tab.dataset.tab)}">${escapeHtml(tab.textContent)}</option>`).join("");
}

export function switchTab(tab) {
  const rw = overlay.rw;
  if (!rw || (rw.tab === tab && !rw.revision)) return;
  reportOutcomeWith(rw, "retried");
  cancelRewrite();
  rw.tab = tab;
  rw.revision = null;
  rw.error = null;
  refreshRewriteCard();
  requestModeResult();
}

export function onRewriteClick(button) {
  const rw = overlay.rw;
  if (!rw) return;
  switch (button.dataset.action) {
    case "tab":
      switchTab(button.dataset.tab);
      break;
    case "toggle": {
      const edit = rewriteView(rw).edits?.[Number(button.dataset.index)];
      if (!edit || rw.applying) break;
      const identity = editIdentity(edit);
      if (!rw.deselected.delete(identity)) rw.deselected.add(identity);
      refreshRewriteCard();
      break;
    }
    case "accept":
      void acceptRewrite();
      break;
    case "revise":
      openRevision();
      break;
    case "back":
      closeRevision();
      break;
    case "copy": {
      const view = rewriteView(rw);
      invoke("copy_text", { text: view.text }).then(() => {
        rw.copied = true;
        if (rw.outcome) rw.outcome.events.push("copied");
        refreshRewriteCard();
        setTimeout(() => {
          rw.copied = false;
          if (overlay.rw === rw) refreshRewriteCard();
        }, 1500);
      }).catch((error) => {
        console.warn("[emendo] copy failed", error);
        reportFailure("copy", error);
      });
      break;
    }
    case "recheck": {
      // Improve shows what the checker found: check the selection anew,
      // without what it remembered (also not the lock on accepted text).
      const { start, text } = rw.selection;
      void emitTo("main", "recheck-selection", { start, end: start + text.length });
      break;
    }
    case "again":
    case "retry":
      if (button.dataset.action === "again") reportOutcomeWith(rw, "retried");
      if (rw.revision) requestRewrite(REVISION, rw.results.get(REVISION)?.base ?? rw.selection.text, rw.revision.instruction, button.dataset.action === "again");
      else requestModeResult({ fresh: button.dataset.action === "again" });
      break;
  }
}

export function onRewriteChange(event) {
  const rw = overlay.rw;
  const select = event.target;
  if (!rw || select.tagName !== "SELECT") return;
  if (select.dataset.action === "more" && select.value) switchTab(select.value);
  if (select.dataset.action === "language") {
    rw.language = select.value;
    void invoke("update_rewrite_settings", { translateLanguage: select.value }).catch((error) => {
      console.warn("[emendo] saving the language failed", error);
      reportFailure("update-rewrite-settings", error);
    });
    if (state.overlay.rewrite) state.overlay.rewrite.translateLanguage = select.value;
    reportOutcomeWith(rw, "retried");
    refreshRewriteCard();
    requestModeResult();
  }
  if (select.dataset.action === "default") {
    void invoke("update_rewrite_settings", { defaultAction: select.value }).catch((error) => {
      console.warn("[emendo] saving the default action failed", error);
      reportFailure("update-rewrite-settings", error);
    });
    if (state.overlay.rewrite) state.overlay.rewrite.defaultAction = select.value;
    refreshRewriteCard();
  }
}

function openRevision() {
  const rw = overlay.rw;
  rw.revising = true;
  refreshRewriteCard();
  // The panel has to become key window before the field can take keys.
  void invoke("set_overlay_focus", { focus: true }).then(() => document.querySelector(".rw-revise input")?.focus());
}

/** Leaves "Revise with AI": back to the tab's own result, keyboard back to the app. */
export function closeRevision() {
  const rw = overlay.rw;
  if (!rw) return;
  if (rw.revision) {
    reportOutcomeWith(rw, "closed");
    cancelRewrite();
  }
  rw.revising = false;
  rw.revision = null;
  rw.results.delete(REVISION);
  document.querySelector(".rw-revise input")?.blur();
  void invoke("set_overlay_focus", { focus: false });
  refreshRewriteCard();
}

/** Revises what the card shows (or the selection) as the user typed. */
export function submitRevision() {
  const rw = overlay.rw;
  const input = document.querySelector(".rw-revise input");
  const instruction = input?.value.trim();
  if (!rw || !instruction) return;
  const view = rewriteView(rw);
  const base = view.kind === "improve" || view.kind === "model" ? view.text : rw.selection.text;
  if (base.length > REWRITE_LIMIT) return;
  input.value = "";
  reportOutcomeWith(rw, "retried");
  rw.revision = { instruction };
  requestRewrite(REVISION, base, instruction, false);
}

/**
 * Writes the card's text into the app. Improve applies each suggestion on
 * its own (back to front), so the formatting of the words around stays and
 * the checker learns the new text without a re-check; a model's rewrite
 * replaces the whole selection.
 */
async function acceptRewrite() {
  const rw = overlay.rw;
  const view = rewriteView(rw);
  if (!(view.kind === "improve" || (view.kind === "model" && !view.streaming))) return;
  rw.applying = true;
  rw.error = null;
  refreshRewriteCard();
  try {
    // Typed replacements go where the keyboard is: give it back to the app.
    if (rw.revising) {
      rw.revising = false;
      await invoke("set_overlay_focus", { focus: false });
    }
    if (view.kind === "improve") {
      const chosen = view.edits.filter((edit) => !edit.off).map((edit) => edit.issue);
      const left = view.edits.filter((edit) => edit.off).map((edit) => edit.issue);
      const { steps, segments, outcomes } = fixPlan(chosen, state.overlay.issues || [], left);
      // Left out counts as ignored, without asking for each: resolved before
      // the fixes change the text, as the card's Ignore does (see ignoreIssue
      // in overlay.js), so no observe closes them as edited first.
      for (const identity of outcomes.ignored) await emitTo("main", "issue-outcome", { identity, outcome: "ignored" }).catch(() => {});
      for (const where of outcomes.dismissed) await emitTo("main", "issue-ignored", where).catch(() => {});
      // Marked before the fixes, as the card does (see applyIssue in overlay.js).
      for (const [index, identity] of outcomes.applied.entries()) {
        await emitTo("main", "issue-applying", { identity, carried: index === 0 ? outcomes.carried : [] }).catch(() => {});
      }
      if (steps.length) {
        // In one call: Word and Outlook on Windows write them at once, undone in one step.
        try {
          await invoke("apply_fixes", { steps, docsView: rw.docsView });
        } catch (error) {
          for (const identity of outcomes.applied) void emitTo("main", "issue-apply-failed", { identity, carried: outcomes.carried });
          throw error;
        }
      }
      for (const identity of outcomes.applied) void emitTo("main", "issue-outcome", { identity, outcome: "applied" });
      for (const segment of segments) void emitTo("main", "fix-applied", segment);
      if (!steps.length) {
        // Nothing written: the card's text is what the field still reads.
        reportOutcomeWith(rw, "closed");
        closeSelectionCard();
        return;
      }
    } else {
      const { start, text } = rw.selection;
      // As a whole, undone in one step: on Windows not word by word.
      await invoke("apply_fix", { segmentStart: start, segmentText: text, start: 0, end: text.length, replacement: view.text, whole: true, docsView: rw.docsView });
      void emitTo("main", "rewrite-accepted", { start, oldText: text, newText: view.text });
    }
  } catch (error) {
    console.warn("[emendo] applying the rewrite failed", error);
    reportFailure("apply-rewrite", error);
    rw.applying = false;
    rw.error = t("rewrite.apply_failed", { error: diagnosticError(error) });
    // What the card shows no longer matches the text: nothing to accept again.
    rw.stale = state.overlay?.docsView !== rw.docsView || !sameSelection(state.overlay?.selection, rw.selection);
    // The error line makes the card taller: fit it even with the cursor inside.
    renderOverlayState();
    void fitExpandedCard({ force: true });
    return;
  }
  reportOutcomeWith(rw, "applied");
  closeSelectionCard();
}
