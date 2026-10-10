import { emit, emitTo, invoke, listen, mountOverlayMock, windowLabel } from "./bridge.js";
import { createChecker } from "./checker.js";
import "./styles.css";
import "./devlog.js";

const app = document.querySelector("#app");

const state = {
  config: null,
  accessibility: false,
  latestField: null,
  overlay: null,
  overlayVisible: false,
  publishTimer: null,
  lastPublished: "",
  diagnostics: {
    field: "Waiting for a focused text field",
    check: "Not started",
    overlay: "Hidden",
    event: "No field-update event received",
  },
};

function escapeHtml(value) {
  return String(value)
    .replaceAll("&", "&amp;")
    .replaceAll("<", "&lt;")
    .replaceAll(">", "&gt;")
    .replaceAll('"', "&quot;")
    .replaceAll("'", "&#039;");
}

function issueSummary(issues) {
  if (!issues.length) return "No issues found";
  return `${issues.length} issue${issues.length === 1 ? "" : "s"} found`;
}

function diagnosticError(error) {
  return String(error).replace(/\s+/g, " ").slice(0, 180);
}

function timestamp() {
  return new Date().toLocaleTimeString([], { hour: "2-digit", minute: "2-digit", second: "2-digit" });
}

function setDiagnostic(name, value) {
  state.diagnostics[name] = value;
  updateDiagnosticsUI();
}

function updateDiagnosticsUI() {
  for (const [name, value] of Object.entries(state.diagnostics)) {
    const node = document.querySelector(`#diagnostic-${name}`);
    if (node) node.textContent = value;
  }
}

function fieldSummary(field) {
  const bounds = field.bounds || {};
  const number = (value) => Math.round(Number(value) || 0);
  const mode = field.text != null ? "full text" : `paragraph ${field.paragraph ? field.paragraph.text.length : "?"} chars`;
  return `${field.role || "unknown role"} · ${field.length} chars · ${mode} · ${number(bounds.x)},${number(bounds.y)} ${number(bounds.width)}×${number(bounds.height)}`;
}

function renderSettings() {
  app.innerHTML = `
    <main class="settings-shell">
      <section class="hero">
        <div class="eyebrow"><span class="live-dot"></span> MACOS MVP</div>
        <h1>Write with a second pair of eyes.</h1>
        <p class="hero-copy">Emendo watches the focused text field, checks it after a short pause, and brings suggestions back to you in a small floating card.</p>
      </section>

      <section class="card permission-card">
        <div class="card-icon">⌁</div>
        <div class="card-content">
          <div class="card-heading-row">
            <div>
              <h2>Accessibility access</h2>
              <p id="permission-copy">Checking macOS permissions…</p>
              <p id="process-path" class="process-path"></p>
            </div>
            <span id="permission-badge" class="badge">Checking</span>
          </div>
          <button id="permission-button" class="button secondary">Open Accessibility Settings</button>
        </div>
      </section>

      <section class="card">
        <div class="section-label">LANGUAGE BACKEND</div>
        <form id="config-form" class="config-form">
          <label>OpenAI-compatible base URL<input name="base_url" type="url" required /></label>
          <label>Model ID <span class="muted">empty: use the server's first model</span><input name="model" type="text" placeholder="Automatic" /></label>
          <label>API key <span class="muted">optional for local or trusted endpoints</span><input name="api_key" type="password" autocomplete="off" placeholder="Not stored in logs" /></label>
          <div class="form-row">
            <label>Debounce (ms)<input name="debounce_ms" type="number" min="200" max="2000" step="50" /></label>
            <label>Temperature<input name="temperature" type="number" min="0" max="1" step="0.1" /></label>
          </div>
          <div class="form-footer">
            <p id="save-status" class="status-copy">Settings are saved locally.</p>
            <button class="button primary" type="submit">Save settings</button>
          </div>
        </form>
      </section>

      <section class="card guide-card">
        <div>
          <div class="section-label">QUICK TEST</div>
          <h2>Try it in any text field</h2>
          <p>After granting access, open Notes, TextEdit, or a browser text box and type a sentence with an error. Emendo will appear when the backend responds.</p>
        </div>
        <div class="shortcut">⌘ <span>+</span> type</div>
      </section>

      <section class="card diagnostics-card">
        <div class="section-label">DEBUG STATUS</div>
        <h2>Monitor pipeline</h2>
        <p class="diagnostics-copy">These statuses show where a check stops. Typed text is never displayed here.</p>
        <dl class="diagnostics-grid">
          <div><dt>Focused field</dt><dd id="diagnostic-field">Waiting</dd></div>
          <div><dt>Field event</dt><dd id="diagnostic-event">Waiting</dd></div>
          <div><dt>Language check</dt><dd id="diagnostic-check">Not started</dd></div>
          <div><dt>Floating card</dt><dd id="diagnostic-overlay">Hidden</dd></div>
        </dl>
        <div class="diagnostics-actions">
          <button id="test-overlay-button" class="button secondary" type="button">Test floating card</button>
          <span>Shows the badge for a fake field near the top-left of the screen.</span>
        </div>
      </section>
    </main>
  `;

  const form = document.querySelector("#config-form");
  form.elements.base_url.value = state.config.base_url;
  form.elements.model.value = state.config.model;
  form.elements.api_key.value = state.config.api_key || "";
  form.elements.debounce_ms.value = state.config.debounce_ms;
  form.elements.temperature.value = state.config.temperature;
  form.addEventListener("submit", saveSettings);
  document.querySelector("#permission-button").addEventListener("click", () => invoke("open_accessibility_settings"));
  document.querySelector("#test-overlay-button").addEventListener("click", testOverlay);
  void invoke("get_process_path").then((path) => {
    const processPath = document.querySelector("#process-path");
    if (processPath) processPath.textContent = `Current process: ${path}`;
  });
  updatePermissionUI();
  updateDiagnosticsUI();
}

async function testOverlay() {
  setDiagnostic("overlay", "Sending fixed-position test card");
  try {
    await invoke("show_overlay", {
      payload: {
        issues: [{
          start: 0,
          end: 4,
          segmentStart: 0,
          segmentText: "Test overlay",
          message: "This is an overlay rendering test.",
          replacement: "Test",
          category: "debug",
        }],
        fieldBounds: { x: 120, y: 120, width: 360, height: 80 },
      },
    });
    state.overlayVisible = true;
    setDiagnostic("overlay", "Fixed test request succeeded");
  } catch (error) {
    setDiagnostic("overlay", `Test failed: ${diagnosticError(error)}`);
  }
}

function updatePermissionUI() {
  const badge = document.querySelector("#permission-badge");
  const copy = document.querySelector("#permission-copy");
  if (!badge || !copy) return;
  badge.textContent = state.accessibility ? "Connected" : "Needs access";
  badge.className = `badge ${state.accessibility ? "success" : "warning"}`;
  copy.textContent = state.accessibility
    ? "Emendo can read and update focused text fields."
    : "macOS requires permission before another app's text can be inspected.";
}

async function saveSettings(event) {
  event.preventDefault();
  const form = event.currentTarget;
  const next = {
    base_url: form.elements.base_url.value.trim(),
    model: form.elements.model.value.trim(),
    api_key: form.elements.api_key.value,
    debounce_ms: Number(form.elements.debounce_ms.value),
    temperature: Number(form.elements.temperature.value),
  };
  try {
    state.config = await invoke("save_config", { config: next });
    document.querySelector("#save-status").textContent = "Saved. The monitor will use these settings on the next check.";
  } catch (error) {
    document.querySelector("#save-status").textContent = `Could not save: ${error}`;
  }
}

const overlay = {
  expanded: false,
  // After a suggestion was applied the card may shrink away from under the
  // cursor; keep it open so further suggestions can be accepted.
  holdOpen: false,
  renderedSignature: "",
  listed: [],
  pointerInside: false,
  // Current card height while expanded (0 when collapsed).
  cardHeight: 0,
  busy: false,
  collapseTimer: null,
  expandTimer: null,
};

function renderOverlay() {
  document.documentElement.classList.add("overlay-window");
  app.className = "overlay-root";
  app.dataset.mode = "collapsed";
  app.dataset.direction = "down";
  app.innerHTML = `
    <button id="overlay-badge" class="overlay-badge" type="button" aria-label="Show writing suggestions"></button>
    <section id="overlay-card" class="overlay-card" aria-live="polite"></section>
  `;
  const badge = document.querySelector("#overlay-badge");
  badge.addEventListener("click", () => void setOverlayExpanded(true));
  document.querySelector("#overlay-card").addEventListener("click", (event) => {
    const button = event.target.closest("button");
    if (!button || button.disabled) return;
    if (button.id === "check-document") {
      overlay.holdOpen = true;
      void emitTo("main", "check-document");
    } else if (button.classList.contains("replacement")) {
      void applyIssue(overlay.listed[Number(button.dataset.index)], button);
    }
  });
  // In Tauri, hover comes from the native cursor tracker ("overlay-pointer"),
  // because WebKit gets no mouse-moved events while the app is inactive. DOM
  // events still drive the browser mock.
  badge.addEventListener("pointerenter", () => setOverlayPointer(true, "dom"));
  app.addEventListener("pointerleave", () => setOverlayPointer(false, "dom"));
  renderOverlayState();
}

function setOverlayPointer(inside, source) {
  if (import.meta.env.DEV) console.info("[emendo] pointer", inside ? "inside" : "outside", source, { holdOpen: overlay.holdOpen });
  overlay.pointerInside = inside;
  clearTimeout(overlay.expandTimer);
  clearTimeout(overlay.collapseTimer);
  if (inside) {
    overlay.holdOpen = false;
    overlay.expandTimer = setTimeout(() => void setOverlayExpanded(true), 90);
  } else {
    overlay.collapseTimer = setTimeout(() => void setOverlayExpanded(false), overlay.holdOpen ? 4000 : 350);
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
async function fitExpandedCard() {
  if (!overlay.expanded || overlay.busy) return;
  const natural = naturalCardHeight();
  if (overlay.pointerInside && natural <= overlay.cardHeight) return;
  overlay.cardHeight = natural;
  try {
    app.dataset.direction = await invoke("set_overlay_expanded", { expanded: true, cardHeight: natural });
    if (import.meta.env.DEV) requestAnimationFrame(() => window.__devLayout?.());
  } catch (error) {
    console.warn("[emendo] overlay resize failed", error);
  }
}

async function setOverlayExpanded(expanded) {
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
    const direction = await invoke("set_overlay_expanded", { expanded, cardHeight });
    app.dataset.direction = direction;
    console.info("[emendo] overlay", expanded ? "expanded" : "collapsed", { direction, cardHeight });
    if (import.meta.env.DEV && expanded) requestAnimationFrame(() => window.__devLayout?.());
  } catch (error) {
    console.warn("[emendo] overlay resize failed", error);
    overlay.expanded = false;
  } finally {
    app.dataset.mode = overlay.expanded ? "expanded" : "collapsed";
    overlay.busy = false;
  }
}

/** Rendering hundreds of suggestions makes the card sluggish; show the first ones. */
const MAX_LISTED = 40;

function overlayTitle(data, issues) {
  if (data.progress && data.progress.done < data.progress.total) return `Checking document… ${data.progress.done}/${data.progress.total}`;
  if (issues.length) return issueSummary(issues).replace("issue", "suggestion").replace(" found", "");
  if (data.checking) return "Checking…";
  return "Looks good";
}

function renderOverlayState() {
  const badge = document.querySelector("#overlay-badge");
  const card = document.querySelector("#overlay-card");
  const data = state.overlay;
  if (!badge || !card || !data) return;
  // Rebuilding the card between mouse-down and mouse-up swallows the click,
  // so only touch the DOM when something visible changed.
  const { fieldBounds, ...visible } = data;
  const signature = JSON.stringify(visible);
  if (signature === overlay.renderedSignature) return;
  overlay.renderedSignature = signature;
  const issues = data.issues || [];
  app.dataset.tone = issues.length ? "issues" : "clean";
  app.dataset.checking = String(Boolean(data.checking));
  const badgeContent = issues.length ? String(issues.length) : "✓";
  badge.textContent = badgeContent;
  const listed = issues.slice(0, MAX_LISTED);
  card.innerHTML = `
    <header class="card-header">
      <span class="card-title">${escapeHtml(overlayTitle(data, issues))}</span>
      <span class="overlay-badge static" aria-hidden="true">${escapeHtml(badgeContent)}</span>
    </header>
    ${issues.length ? `
      <ol class="suggestions">
        ${listed.map((issue, index) => {
          const original = issue.segmentText.slice(issue.start, issue.end);
          return `
            <li class="suggestion">
              <div class="suggestion-meta">${escapeHtml(issue.category || "Writing")}</div>
              ${issue.replacement != null ? `
                <button class="replacement" data-index="${index}" type="button" title="Apply suggestion">
                  ${original.trim() ? `<del>${escapeHtml(original)}</del>` : ""}
                  <ins>${escapeHtml(issue.replacement) || "<em>remove</em>"}</ins>
                </button>` : ""}
              <p>${escapeHtml(issue.message)}</p>
            </li>`;
        }).join("")}
        ${issues.length > listed.length ? `<li class="card-more">+ ${issues.length - listed.length} more further on in the document</li>` : ""}
      </ol>` : `<p class="card-empty">${data.checking ? "Checking the text…" : "No issues found."}</p>`}
    ${data.error ? `<p class="card-error">${escapeHtml(data.error)}</p>` : ""}
    ${data.canCheckDocument ? `<footer class="card-footer"><button id="check-document" class="card-action" type="button">Check whole document</button></footer>` : ""}
  `;
  overlay.listed = listed;
  if (import.meta.env.DEV) requestAnimationFrame(() => window.__devLayout?.());
}

/**
 * Applies one suggestion. The main window's checker gets the new paragraph
 * text with the remaining suggestions, so nothing has to be re-checked and
 * further suggestions can be applied right away.
 */
async function applyIssue(issue, button) {
  try {
    await invoke("apply_fix", {
      segmentStart: issue.segmentStart,
      segmentText: issue.segmentText,
      start: issue.start,
      end: issue.end,
      replacement: issue.replacement,
    });
  } catch (error) {
    console.warn("[emendo] apply_fix failed", error);
    button.classList.add("failed");
    button.disabled = true;
    button.title = String(error);
    return;
  }
  const delta = issue.replacement.length - (issue.end - issue.start);
  const sameParagraph = (other) => other.segmentStart === issue.segmentStart && other.segmentText === issue.segmentText;
  const remaining = state.overlay.issues
    .filter((other) => other !== issue && sameParagraph(other))
    .filter((other) => other.end <= issue.start || other.start >= issue.end)
    .map(({ segmentStart, segmentText, ...other }) => (other.start >= issue.end ? { ...other, start: other.start + delta, end: other.end + delta } : other));
  const newText = issue.segmentText.slice(0, issue.start) + issue.replacement + issue.segmentText.slice(issue.end);
  overlay.holdOpen = true;
  // Show the result immediately; the main window publishes the full state next.
  state.overlay = { ...state.overlay, issues: state.overlay.issues.filter((other) => other !== issue) };
  renderOverlayState();
  void emitTo("main", "fix-applied", { segmentStart: issue.segmentStart, oldText: issue.segmentText, newText, remaining });
}

const checker = createChecker({
  debounceMs: () => state.config?.debounce_ms || 450,
  onChange: schedulePublish,
});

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
  const view = checker.view();
  const stats = checker.stats();
  setDiagnostic("check", view ? `${view.issues.length} issue(s) · ${stats.paragraphs} paragraphs · ${stats.pending} checking · ${stats.cached} cached${view.error ? ` · ${diagnosticError(view.error)}` : ""}` : "Waiting for a focused field");
  if (!field || !view || !view.hasText) {
    if (state.overlayVisible) await hideOverlay("Hidden (no text)");
    return;
  }
  const payload = { ...view, fieldBounds: field.bounds };
  const signature = JSON.stringify(payload);
  if (state.overlayVisible && signature === state.lastPublished) return;
  try {
    await invoke("show_overlay", { payload });
    state.overlayVisible = true;
    state.lastPublished = signature;
    setDiagnostic("overlay", `Showing ${view.issues.length} issue(s)`);
  } catch (error) {
    setDiagnostic("overlay", `Show failed: ${diagnosticError(error)}`);
  }
}

async function hideOverlay(reason) {
  state.overlayVisible = false;
  try {
    await invoke("hide_overlay");
    setDiagnostic("overlay", reason);
  } catch (error) {
    setDiagnostic("overlay", `Hide failed: ${diagnosticError(error)}`);
  }
}

function onFieldUpdate(field) {
  state.latestField = field;
  setDiagnostic("event", `Received at ${timestamp()}`);
  setDiagnostic("field", fieldSummary(field));
  if (field.secure || !field.length) {
    checker.reset();
    void hideOverlay(field.secure ? "Hidden (secure field)" : "Hidden (empty field)");
    return;
  }
  checker.update(field);
}

async function initMain() {
  const listeners = [
    listen("field-update", ({ payload }) => onFieldUpdate(payload)),
    listen("field-cleared", () => {
      state.latestField = null;
      checker.reset();
      setDiagnostic("field", "No eligible focused field");
      setDiagnostic("event", `Focus cleared at ${timestamp()}`);
      void hideOverlay("Hidden after focus change");
    }),
    listen("check-document", () => {
      checker.checkWholeDocument().catch((error) => setDiagnostic("check", `Reading document failed: ${diagnosticError(error)}`));
    }),
    listen("fix-applied", ({ payload }) => checker.applied(payload)),
    listen("accessibility-status", ({ payload }) => {
      state.accessibility = Boolean(payload);
      updatePermissionUI();
    }),
    listen("overlay-ready", () => setDiagnostic("overlay", "Webview ready")),
    listen("overlay-rendered", ({ payload }) => setDiagnostic("overlay", `Rendered ${payload.issueCount || 0} issue(s)`)),
  ];
  await Promise.all(listeners);
  state.config = await invoke("get_config");
  state.accessibility = await invoke("get_accessibility_status");
  renderSettings();
  // Start from a clean overlay and the field that is focused right now (also
  // after a dev hot reload, which wipes both windows' state).
  await invoke("hide_overlay");
  void invoke("refresh_field");
}

async function initOverlay() {
  await Promise.all([
    listen("overlay-state", ({ payload }) => {
      state.overlay = payload;
      renderOverlayState();
      // Re-check while the card is open: fit it to the new content.
      void fitExpandedCard();
      void emit("overlay-rendered", { issueCount: payload.issues?.length || 0 });
    }),
    listen("overlay-pointer", ({ payload }) => setOverlayPointer(Boolean(payload), "native")),
    listen("overlay-hidden", () => {
      overlay.expanded = false;
      overlay.holdOpen = false;
      app.dataset.mode = "collapsed";
    }),
    listen("overlay-direction", ({ payload }) => {
      app.dataset.direction = payload;
    }),
  ]);
  void emit("overlay-ready");
}

if (windowLabel === "overlay") {
  renderOverlay();
  void initOverlay().then(mountOverlayMock);
} else {
  void initMain();
}
