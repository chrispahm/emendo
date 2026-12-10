import { invoke, listen, whenReady } from "./bridge.js";
import { createChecker } from "./checker.js";
import { t } from "./i18n.js";
import { createOutcomeTracker, outcomeIssue } from "./outcomes.js";
import { IMPROVE, fixPlan, improveSelection, improveTarget, isRewritable } from "./rewrite.js";
import { fieldSummary, isEditing, noteDictionary, onLanguageChanged, renderExcludedApps, renderSettings, renderWrongSuggestions, setDiagnostic, updatePermissionUI } from "./settings.js";
import { loadLanguage, state } from "./state.js";
import { report, reportFailure } from "./telemetry.js";
import { diagnosticError, timestamp } from "./ui.js";

export const checker = createChecker({
  debounceMs: () => state.config?.debounce_ms || 450,
  onChange: schedulePublish,
  onCacheChange: scheduleCacheSave,
  // One verify-verdict report per finding the model rejected; only while the
  // outcome tracker exists (extended telemetry on).
  onVerdicts: (rejected) => {
    if (!state.outcomeTracker) return;
    rejected.forEach((entry) => report("verify-verdict", entry));
  },
});

/**
 * The outcome tracker lives only while extended telemetry is on: it is
 * created when the switch is on and no tracker exists yet, and dropped —
 * open records discarded, nothing reported — when the switch is off.
 */
export function syncOutcomeTracker() {
  if (state.config?.telemetry_extended) {
    state.outcomeTracker ??= createOutcomeTracker({ report, now: Date.now });
  } else {
    state.outcomeTracker = null;
  }
}

/** Persists results (debounced), so reopening a document costs no requests. */
function scheduleCacheSave() {
  clearTimeout(state.cacheSaveTimer);
  state.cacheSaveTimer = setTimeout(() => {
    invoke("save_result_cache", { data: JSON.stringify(checker.entries()) }).catch((error) => {
      console.warn("[emendo] saving results failed", error);
      reportFailure("saving-results", error);
    });
  }, 10_000);
}

export async function refreshFingerprint() {
  const [prompt, languagetool] = await Promise.all([invoke("prompt_fingerprint"), invoke("languagetool_fingerprint")]);
  state.fingerprints = { prompt, languagetool };
  checker.setFingerprint(prompt);
  checker.setLanguageToolFingerprint(languagetool);
  // Once seen on Windows (2026-11-11): LanguageTool not asked and the rewrite
  // modes in English for one session; this shows which side had what.
  console.info("[emendo] fingerprints", {
    languagetool: Boolean(languagetool),
    modes: (state.config?.rewrite_modes || []).map((mode) => mode.name).join(","),
  });
}

/** Coalesces checker updates into one overlay update per animation-ish tick. */
function schedulePublish() {
  if (state.publishTimer) return;
  state.publishTimer = setTimeout(() => {
    state.publishTimer = null;
    void publishOverlay();
  }, 30);
}

async function publishOverlay() {
  const field = state.latestField;
  const view = state.paused ? null : checker.view();
  publishDocumentState(field && view?.hasText ? view : null);
  const stats = checker.stats();
  const lt = stats.languageTool;
  setDiagnostic("check", view ? () => [
    t("status.check.summary", { issues: t("status.check.issues", { count: view.issues.length }), segments: stats.segments, pending: stats.pending, cached: stats.cached }),
    view.error && diagnosticError(view.error),
    lt && (lt.error ? t("status.check.languagetool_failed", { error: diagnosticError(lt.error) }) : t("status.check.languagetool", lt)),
  ].filter(Boolean).join(" · ") : "status.check.waiting");
  if (!field || !view || !view.hasText) {
    if (state.overlayVisible) await hideOverlay("status.overlay.hidden_no_text");
    return;
  }
  const categories = state.config?.categories || [];
  const colorOf = (id) => categories.find((c) => c.id === id)?.color || "#8ba69f";
  const { underlines, ...overlayView } = view;
  const spans = underlines.map((span) => ({ key: span.key, start: span.start, end: span.end, text: span.text, color: colorOf(span.category) }));
  const selection = selectionOf(field);
  const rewrite = {
    modes: (state.config?.rewrite_modes || []).filter((mode) => mode.enabled),
    defaultAction: state.config?.default_action || IMPROVE,
    translateLanguage: state.config?.translate_language || "",
  };
  const payload = {
    ...overlayView,
    categories,
    fieldBounds: field.bounds,
    docsView: field.docsView ?? "",
    selection: selection && { ...selection, coverage: checker.coverage(selection.start, selection.end) },
    rewrite,
    // Reported by the rewrite card only while extended telemetry is on.
    telemetryExtended: Boolean(state.config?.telemetry_extended),
  };
  const signature = JSON.stringify(payload);
  if (!state.overlayVisible || signature !== state.lastPublished) {
    try {
      await invoke("show_overlay", { payload });
      state.overlayVisible = true;
      state.lastPublished = signature;
      setDiagnostic("overlay", "status.overlay.showing", { count: view.issues.length });
    } catch (error) {
      setDiagnostic("overlay", "status.overlay.show_failed", { error: diagnosticError(error) });
    }
  }
  // After show_overlay: the underlines are laid out over the field it
  // stored, which would otherwise still be the previous field (another app).
  const spanSignature = JSON.stringify(spans);
  if (spanSignature !== state.lastUnderlines) {
    state.lastUnderlines = spanSignature;
    invoke("set_underlines", { spans }).catch((error) => {
      console.warn("[emendo] set_underlines failed", error);
      reportFailure("set-underlines", error);
    });
  }
  const handleSignature = JSON.stringify(selection);
  if (handleSignature !== state.lastHandle) {
    state.lastHandle = handleSignature;
    invoke("set_selection_handle", { selection }).catch((error) => {
      console.warn("[emendo] set_selection_handle failed", error);
      reportFailure("set-selection-handle", error);
    });
  }
  // The tracker keeps one open record per underlined suggestion: records
  // close here when a suggestion leaves the field, and a new record opens
  // for every new one. `field` and `view` are set when the function reaches
  // this point (it returned early without them).
  if (state.outcomeTracker) {
    state.outcomeTracker.observe({
      fieldKey: `${field.pid}:${field.window}:${field.role}`,
      issues: view.issues.map(outcomeIssue),
      hasSegment: checker.hasSegment,
      segmentAt: checker.segmentAt,
      isChecked: checker.isChecked,
    });
  }
}

/** The selected text of `field`, when it is worth rewriting (at least a word). */
function selectionOf(field) {
  const range = field?.selection;
  const text = field?.selectedText;
  if (!range || text == null || !isRewritable(text)) return null;
  return { start: range.start, end: range.end, text, lead: paragraphLead(field.paragraph, range.start) };
}

/**
 * The first characters of the paragraph the selection starts in, when it
 * starts after them: the handle sits left of the paragraph, not of the
 * selection, so it covers no text (as Grammarly's does).
 */
function paragraphLead(paragraph, selectionStart) {
  if (!paragraph || paragraph.start >= selectionStart) return null;
  const before = paragraph.text.slice(0, selectionStart - paragraph.start);
  if (!before) return null;
  return { start: paragraph.start, text: Array.from(before).slice(0, 8).join("") };
}

/** `reason`: translation key of the status to show. */
async function hideOverlay(reason) {
  state.overlayVisible = false;
  state.lastUnderlines = "";
  state.lastHandle = "";
  try {
    await invoke("hide_overlay");
    setDiagnostic("overlay", reason);
  } catch (error) {
    setDiagnostic("overlay", "status.overlay.hide_failed", { error: diagnosticError(error) });
  }
}

/**
 * Tells the menu bar whether "Check Whole Document" applies and how far it
 * got; the menu bar works out the rest of its status itself.
 */
function publishDocumentState(view) {
  const finished = Boolean(view?.progress && view.progress.done >= view.progress.total && !view.checking);
  const document = {
    canCheckDocument: Boolean(view?.canCheckDocument),
    progress: view?.progress ? [view.progress.done, view.progress.total] : null,
    checked: finished ? documentFindings(view) : null,
  };
  // The user asked from the menu and may not be looking at it any more.
  if (finished && state.documentRequested) {
    state.documentRequested = false;
    const body = view.failedCount > 0 ? document.checked : t("notify.document_checked", { issues: document.checked });
    invoke("notify", { title: "Emendo", body }).catch(() => {});
  }
  const signature = JSON.stringify(document);
  if (signature === state.documentState) return;
  state.documentState = signature;
  invoke("set_document_state", { document }).catch(() => {});
}

/** What a whole-document check found: "37 Hinweise", and what it could not check. */
function documentFindings(view) {
  const issues = t("status.check.issues", { count: view.issues.length });
  return view.failedCount > 0 ? t("notify.document_unchecked", { issues, count: view.failedCount }) : issues;
}

async function setPaused(paused) {
  state.paused = paused;
  if (paused) {
    publishDocumentState(null);
    checker.reset();
    await invoke("set_underlines", { spans: [] }).catch(() => {});
    await invoke("set_selection_handle", { selection: null }).catch(() => {});
    await hideOverlay("status.overlay.paused");
  } else {
    void invoke("refresh_field");
  }
}

/** Marks the fixes of a `fixPlan` as being applied, with the carried suggestions. */
function markApplying({ applied, carried }) {
  applied.forEach((identity, index) => state.outcomeTracker?.applying(identity, index === 0 ? carried : []));
}

/** Longest wait for the check of the shortcut's text before giving up. */
const SHORTCUT_WAIT_MS = 30_000;
let improving = false;

/**
 * The "Improve" shortcut: applies every suggestion in the selection (or the
 * caret's paragraph) as the rewrite card's Improve does, without the card.
 * It waits for a check still running there; what it cannot do it says in a
 * notification, as the user is looking at their text, not at Emendo.
 */
async function improveByShortcut() {
  if (improving) return;
  const say = (key, params) => invoke("notify", { title: "Emendo", body: t(key, params) }).catch(() => {});
  if (state.paused) return say("shortcut.paused");
  const field = state.latestField;
  const target = field && !field.secure ? improveTarget(field) : null;
  if (!target) return say("shortcut.no_text");
  improving = true;
  try {
    let coverage = checker.coverage(target.start, target.end);
    for (const started = Date.now(); coverage === "checking" && Date.now() - started < SHORTCUT_WAIT_MS; ) {
      await new Promise((resolve) => setTimeout(resolve, 100));
      coverage = checker.coverage(target.start, target.end);
    }
    const issues = checker.view()?.issues || [];
    const { edits } = improveSelection(target, issues);
    console.info("[emendo] improve shortcut", { length: target.text.length, coverage, edits: edits.length });
    if (!edits.length) {
      return say(coverage === "done" ? "shortcut.clean" : coverage === "failed" ? "rewrite.unchecked" : "shortcut.timeout");
    }
    const { steps, segments, outcomes } = fixPlan(edits.map((edit) => edit.issue), issues);
    // Marked before the fixes, as the card does (see applyIssue in overlay.js).
    markApplying(outcomes);
    // In one call: Word and Outlook on Windows write them at once, undone in one step.
    try {
      await invoke("apply_fixes", { steps, docsView: field.docsView ?? "" });
    } catch (error) {
      for (const identity of outcomes.applied) state.outcomeTracker?.applyFailed(identity, outcomes.carried);
      throw error;
    }
    for (const segment of segments) checker.applied(segment);
    for (const identity of outcomes.applied) state.outcomeTracker?.resolve(identity, "applied");
    if (coverage !== "done") say("shortcut.applied_partial", { count: edits.length });
  } catch (error) {
    console.warn("[emendo] improve shortcut failed", error);
    reportFailure("improve-shortcut", error);
    say("rewrite.apply_failed", { error: diagnosticError(error) });
  } finally {
    improving = false;
  }
}

function onFieldUpdate(field) {
  state.latestField = field;
  if (state.paused) return;
  setDiagnostic("event", "status.event.received", { time: timestamp() });
  setDiagnostic("field", () => fieldSummary(field));
  if (field.secure || !field.length) {
    checker.reset();
    void hideOverlay(field.secure ? "status.overlay.hidden_secure" : "status.overlay.hidden_empty");
    return;
  }
  checker.update(field);
  // A new selection alone changes nothing for the checker.
  schedulePublish();
}

export async function initMain() {
  const listeners = [
    listen("field-update", ({ payload }) => onFieldUpdate(payload)),
    listen("field-cleared", () => {
      state.latestField = null;
      checker.reset();
      publishDocumentState(null);
      setDiagnostic("field", "status.field.none");
      setDiagnostic("event", "status.event.focus_cleared", { time: timestamp() });
      void hideOverlay("status.overlay.hidden_focus");
    }),
    listen("check-document", async () => {
      try {
        state.documentRequested = await checker.checkWholeDocument();
      } catch (error) {
        setDiagnostic("check", "status.check.read_failed", { error: diagnosticError(error) });
        invoke("notify", { title: "Emendo", body: t("notify.document_failed", { error: diagnosticError(error) }) }).catch(() => {});
      }
    }),
    listen("check-partial", ({ payload }) => checker.partial(payload)),
    listen("fix-applied", ({ payload }) => checker.applied(payload)),
    listen("rewrite-accepted", ({ payload }) => checker.accepted(payload)),
    listen("recheck-selection", ({ payload }) => checker.recheck(payload.start, payload.end)),
    listen("issue-ignored", ({ payload }) => checker.ignore(payload)),
    // The card closed a suggestion's life (applied, ignored, dictionary, wrong):
    // resolve the record before the next observe could close it as
    // edited or rechecked.
    listen("issue-outcome", ({ payload }) => {
      state.outcomeTracker?.resolve(payload.identity, payload.outcome, payload.extra);
    }),
    // "Ist falsch": the card asks why, the record waits for the answer.
    listen("issue-holding", ({ payload }) => {
      state.outcomeTracker?.hold(payload.identity, { reason: payload.reason ?? null });
    }),
    listen("issue-released", ({ payload }) => {
      state.outcomeTracker?.release(payload.identity);
    }),
    // The card is about to apply a fix (see applyIssue in overlay.js).
    listen("issue-applying", ({ payload }) => {
      state.outcomeTracker?.applying(payload.identity, payload.carried);
    }),
    listen("issue-apply-failed", ({ payload }) => {
      state.outcomeTracker?.applyFailed(payload.identity, payload.carried);
    }),
    // The card showed a suggestion; `seen` only sets flags, so it may fire
    // again when the explanation arrives.
    listen("issue-seen", ({ payload }) => {
      state.outcomeTracker?.seen(payload.identity, { explained: Boolean(payload.explained) });
    }),
    // The quit flush: report every record still open as unresolved, then
    // signal Rust that the quit may go on to the Sentry flush. The signal
    // must go out whether the flush did its work or not, so the quit does
    // not wait out its 500 ms.
    listen("telemetry-flush", async () => {
      try {
        state.outcomeTracker?.flush();
      } finally {
        invoke("telemetry_flushed").catch(() => {});
      }
    }),
    // Excluded apps changed from the menu bar, a word was added to the
    // dictionary or a suggestion marked as wrong on a card, or a rule was
    // turned off in the settings.
    // The rewrite card's default action or target language changed there.
    listen("config-changed", ({ payload }) => {
      // The payload is the full configuration: the parts the main window
      // keeps in its own state are copied over, all the rest stays.
      const { excluded_apps, dictionary, default_action, translate_language, telemetry_extended, wrong_suggestions, disabled_rules, categories, text_languages } = payload;
      const added = (dictionary || []).filter((word) => !(state.config.dictionary || []).includes(word));
      const rulesChanged = (disabled_rules || []).join(",") !== (state.config.disabled_rules || []).join(",");
      state.config = { ...state.config, excluded_apps, dictionary, default_action, translate_language, telemetry_extended, wrong_suggestions, disabled_rules };
      syncOutcomeTracker();
      renderExcludedApps();
      renderWrongSuggestions();
      noteDictionary(added);
      const select = document.querySelector("#default-action");
      if (select && !isEditing(select)) select.value = default_action;
      checker.setDictionary(dictionary || []);
      checker.setWrong(wrong_suggestions || []);
      checker.setLocalRules({ categories, disabledRules: disabled_rules, textLanguages: text_languages });
      // LanguageTool's fingerprint covers the turned-off rules: re-check.
      if (rulesChanged) void refreshFingerprint();
      schedulePublish();
    }),
    listen("pause-changed", ({ payload }) => void setPaused(Boolean(payload))),
    listen("shortcut", ({ payload }) => {
      if (payload === "improve") void improveByShortcut();
      // Compose opens the card at the selection (lib.rs); here only without one.
      if (payload === "compose") {
        const key = state.paused ? "shortcut.paused" : "shortcut.compose.no_selection";
        void invoke("notify", { title: "Emendo", body: t(key) }).catch(() => {});
      }
    }),
    listen("accessibility-status", ({ payload }) => {
      state.accessibility = Boolean(payload);
      updatePermissionUI();
    }),
    listen("overlay-ready", () => setDiagnostic("overlay", "status.overlay.ready")),
    listen("overlay-rendered", ({ payload }) => setDiagnostic("overlay", "status.overlay.rendered", { count: payload.issueCount || 0 })),
    listen("language-changed", ({ payload }) => onLanguageChanged(payload)),
  ];
  await Promise.all(listeners);
  await whenReady();
  await loadLanguage();
  state.config = await invoke("get_config");
  try {
    state.telemetry = await invoke("get_telemetry_info");
  } catch (error) {
    console.warn("[emendo] loading the telemetry info failed", error);
  }
  syncOutcomeTracker();
  checker.setDictionary(state.config.dictionary || []);
  checker.setWrong(state.config.wrong_suggestions || []);
  checker.setLocalRules({ categories: state.config.categories, disabledRules: state.config.disabled_rules, textLanguages: state.config.text_languages });
  state.accessibility = await invoke("get_accessibility_status");
  renderSettings();
  await refreshFingerprint();
  try {
    checker.load(JSON.parse(await invoke("load_result_cache")));
  } catch (error) {
    console.warn("[emendo] loading results failed", error);
    reportFailure("loading-results", error);
  }
  // Start from a clean overlay and the field that is focused right now (also
  // after a dev hot reload, which wipes both windows' state).
  await invoke("hide_overlay");
  void invoke("refresh_field");
}
