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
  lastUnderlines: "",
  paused: false,
  serverError: null,
  trayStatus: "",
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
          <fieldset class="categories">
            <legend>LanguageTool <span class="muted">optional — fast rule-based spelling and grammar check (German, English) alongside the model</span></legend>
            <label class="toggle"><input name="languagetool_enabled" type="checkbox" /> Use LanguageTool</label>
            <label>Server URL <span class="muted">e.g. http://host:8010</span><input name="languagetool_url" type="url" placeholder="http://localhost:8010" /></label>
            <label>Dictionary <span class="muted">one word per line — names and terms LanguageTool should not flag as misspelled</span><textarea name="dictionary" rows="4" spellcheck="false" placeholder="Thünen"></textarea></label>
          </fieldset>
          <fieldset class="categories">
            <legend>Categories <span class="muted">what the model checks for — each prompt is sent to the model</span></legend>
            <div id="category-list" class="category-list"></div>
            <button id="add-category" class="button secondary" type="button">Add category</button>
          </fieldset>
          <fieldset class="categories">
            <legend>Excluded apps <span class="muted">Emendo never reads text in these apps</span></legend>
            <div id="excluded-list" class="excluded-list"></div>
            <p class="muted">To turn Emendo off in another app, open that app and choose “Turn Off Emendo in …” from the menu-bar icon.</p>
          </fieldset>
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
  form.elements.languagetool_enabled.checked = Boolean(state.config.languagetool_enabled);
  form.elements.languagetool_url.value = state.config.languagetool_url || "";
  renderDictionary();
  renderCategories(state.config.categories || []);
  renderExcludedApps();
  form.querySelector("#excluded-list").addEventListener("click", (event) => {
    const button = event.target.closest(".remove-excluded");
    if (!button) return;
    state.config.excluded_apps = (state.config.excluded_apps || []).filter((app) => app.bundle_id !== button.dataset.id);
    renderExcludedApps();
    document.querySelector("#save-status").textContent = "Save settings to apply.";
  });
  form.querySelector("#add-category").addEventListener("click", () => {
    const list = document.querySelector("#category-list");
    list.insertAdjacentHTML("beforeend", categoryRow({ id: "", name: "", color: "#2f9e75", prompt: "", enabled: true }));
    list.lastElementChild.querySelector("[name=category-name]").focus();
  });
  form.querySelector("#category-list").addEventListener("click", (event) => {
    if (event.target.closest(".remove-category")) event.target.closest(".category-row").remove();
  });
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

function categoryRow(category) {
  return `
    <div class="category-row" data-id="${escapeHtml(category.id)}">
      <div class="category-head">
        <input name="category-color" type="color" value="${escapeHtml(category.color)}" aria-label="Colour" />
        <input name="category-name" type="text" value="${escapeHtml(category.name)}" placeholder="Name, e.g. Inclusive language" aria-label="Name" />
        <label class="toggle"><input name="category-enabled" type="checkbox" ${category.enabled ? "checked" : ""} /> On</label>
        <button class="remove-category" type="button" aria-label="Remove category" title="Remove category">×</button>
      </div>
      <textarea name="category-prompt" rows="2" placeholder="What should the model flag in this category?" aria-label="Prompt">${escapeHtml(category.prompt)}</textarea>
    </div>`;
}

function renderExcludedApps() {
  const list = document.querySelector("#excluded-list");
  if (!list) return;
  const apps = state.config.excluded_apps || [];
  list.innerHTML = apps.length
    ? apps.map((app) => `
        <div class="excluded-row">
          <span class="excluded-name">${escapeHtml(app.name)}</span>
          <span class="excluded-id">${escapeHtml(app.bundle_id)}</span>
          <button class="remove-excluded remove-category" type="button" data-id="${escapeHtml(app.bundle_id)}" aria-label="Turn Emendo back on in ${escapeHtml(app.name)}" title="Turn Emendo back on">×</button>
        </div>`).join("")
    : `<p class="muted">No apps excluded.</p>`;
}

function renderDictionary() {
  const field = document.querySelector("#config-form")?.elements.dictionary;
  if (field) field.value = (state.config.dictionary || []).join("\n");
}

function renderCategories(categories) {
  document.querySelector("#category-list").innerHTML = categories.map(categoryRow).join("");
}

function slugify(name) {
  return name.toLowerCase().replace(/ß/g, "ss").normalize("NFKD").replace(/[\u0300-\u036f]/g, "").replace(/[^a-z0-9]+/g, "-").replace(/^-+|-+$/g, "") || "category";
}

/** Categories from the form. New ones get an id derived from their name. */
function readCategories(form) {
  const rows = [...form.querySelectorAll(".category-row")];
  const taken = new Set(rows.map((row) => row.dataset.id).filter(Boolean));
  return rows.map((row) => {
    const name = row.querySelector("[name=category-name]").value.trim();
    let id = row.dataset.id;
    if (!id) {
      const base = slugify(name);
      id = base;
      for (let n = 2; taken.has(id); n++) id = `${base}-${n}`;
      taken.add(id);
    }
    return {
      id,
      name,
      color: row.querySelector("[name=category-color]").value,
      prompt: row.querySelector("[name=category-prompt]").value.trim(),
      enabled: row.querySelector("[name=category-enabled]").checked,
    };
  });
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
    languagetool_enabled: form.elements.languagetool_enabled.checked,
    languagetool_url: form.elements.languagetool_url.value.trim(),
    dictionary: form.elements.dictionary.value.split("\n"),
    categories: readCategories(form),
    // Managed in the list above and from the menu bar, not by form fields.
    excluded_apps: state.config.excluded_apps || [],
  };
  try {
    state.config = await invoke("save_config", { config: next });
    renderCategories(state.config.categories);
    renderDictionary();
    checker.setDictionary(state.config.dictionary || []);
    // Results of the old configuration no longer match the fingerprint.
    await refreshFingerprint();
    checker.clearCache();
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
  // The underlined word whose card is open ({ key, rect }), if any.
  anchor: null,
  // Explanations fetched on demand: issue identity -> text ("" = none,
  // null = loading). Checks no longer include them; that made them ~3x faster.
  explanations: new Map(),
  anchorTimer: null,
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
    if (button.id === "retry-check") {
      overlay.holdOpen = true;
      void emitTo("main", "retry-check");
    } else if (button.id === "check-document") {
      overlay.holdOpen = true;
      void emitTo("main", "check-document");
    } else if (button.classList.contains("replacement")) {
      void applyIssue(overlay.listed[Number(button.dataset.index)], button);
    } else if (button.classList.contains("ignore")) {
      ignoreIssue(overlay.listed[Number(button.dataset.index)]);
    } else if (button.classList.contains("add-word")) {
      addToDictionary(overlay.listed[Number(button.dataset.index)]);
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
async function fitExpandedCard({ force = false } = {}) {
  if (!overlay.expanded || overlay.busy) return;
  const natural = naturalCardHeight();
  if (!force && overlay.pointerInside && natural <= overlay.cardHeight) return;
  overlay.cardHeight = natural;
  try {
    app.dataset.direction = await invoke("set_overlay_expanded", { expanded: true, cardHeight: natural, anchor: overlay.anchor?.rect ?? null });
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
    const direction = await invoke("set_overlay_expanded", { expanded, cardHeight, anchor: expanded ? overlay.anchor?.rect ?? null : null });
    app.dataset.direction = direction;
    console.info("[emendo] overlay", expanded ? "expanded" : "collapsed", { direction, cardHeight });
    if (expanded) requestExplanations(overlay.listed);
    if (import.meta.env.DEV && expanded) requestAnimationFrame(() => window.__devLayout?.());
  } catch (error) {
    console.warn("[emendo] overlay resize failed", error);
    overlay.expanded = false;
  } finally {
    app.dataset.mode = overlay.expanded ? "expanded" : "collapsed";
    overlay.busy = false;
    if (!overlay.expanded && overlay.anchor) {
      // Back to the badge: the next expansion shows the full list again.
      overlay.anchor = null;
      renderOverlayState();
    }
  }
}

/** The cursor rests on an underlined word: open the card for that suggestion. */
function onUnderlineHover(hover) {
  clearTimeout(overlay.anchorTimer);
  if (!hover || overlay.anchor?.key === hover.key) return;
  if (overlay.expanded && !overlay.anchor) return; // the full list is open
  overlay.anchorTimer = setTimeout(() => {
    openAnchoredCard(hover).catch((error) => console.error("[emendo] anchored card failed", String(error)));
  }, 250);
}

async function openAnchoredCard(hover) {
  if (overlay.busy || !state.overlay?.issues?.some((issue) => issue.key === hover.key)) return;
  overlay.anchor = hover;
  renderOverlayState();
  if (overlay.expanded) await fitExpandedCard({ force: true });
  else await setOverlayExpanded(true);
}

function categoryLabel(id, categories = [], source) {
  const category = categories.find((c) => c.id === id);
  const color = category?.color || "#8ba69f";
  const via = source === "languagetool" ? `<span class="suggestion-source">LanguageTool</span>` : "";
  return `<div class="suggestion-meta"><span class="category-dot" style="background:${escapeHtml(color)}"></span>${escapeHtml(category?.name || id || "Writing")}${via}</div>`;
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
  void emitTo("main", "issue-ignored", { segmentText: issue.segmentText, start: issue.start, end: issue.end, replacement: issue.replacement });
}

/** The word of a spelling finding is right: hide it everywhere, now and later. */
function addToDictionary(issue) {
  const word = issue.segmentText.slice(issue.start, issue.end);
  const sameWord = (other) => other.spelling && other.segmentText.slice(other.start, other.end) === word;
  state.overlay = { ...state.overlay, issues: state.overlay.issues.filter((other) => !sameWord(other)) };
  overlay.holdOpen = true;
  renderOverlayState();
  invoke("add_to_dictionary", { word }).catch((error) => console.warn("[emendo] adding to the dictionary failed", error));
}

/** Rendering hundreds of suggestions makes the card sluggish; show the first ones. */
const MAX_LISTED = 40;

/** A user-facing description of a failed check. */
function describeError(error) {
  if (/request failed|error sending request|could not list the server|connection/i.test(error)) {
    return { title: "Language server not reachable", detail: "Emendo could not connect to the language model. Check that the server is running and that the base URL in the settings is correct." };
  }
  if (/token budget/i.test(error)) return { title: "Check incomplete", detail: error };
  return { title: "Check failed", detail: error };
}

function overlayTitle(data, issues) {
  if (data.progress && data.progress.done < data.progress.total) return `Checking document… ${data.progress.done}/${data.progress.total}`;
  if (data.error && !issues.length) return describeError(data.error).title;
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
  let anchored = overlay.anchor && issuesOf(data).find((issue) => issue.key === overlay.anchor.key);
  if (overlay.anchor && !anchored) {
    // The suggestion was applied, ignored or re-checked away.
    overlay.anchor = null;
    if (overlay.expanded) void setOverlayExpanded(false);
  }
  app.dataset.anchored = String(Boolean(anchored));
  const { fieldBounds, ...visible } = data;
  const explanations = issuesOf(data).slice(0, MAX_LISTED).map((issue) => overlay.explanations.get(explanationKey(issue)));
  const signature = JSON.stringify({ visible, anchor: anchored?.key, explanations });
  if (signature === overlay.renderedSignature) return;
  overlay.renderedSignature = signature;
  const issues = data.issues || [];
  const failed = Boolean(data.error);
  app.dataset.tone = issues.length ? "issues" : failed ? "error" : "clean";
  app.dataset.checking = String(Boolean(data.checking));
  const badgeContent = issues.length ? String(issues.length) : failed ? "!" : "✓";
  badge.textContent = badgeContent;
  const listed = anchored ? [anchored] : issues.slice(0, MAX_LISTED);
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
              ${categoryLabel(issue.category, data.categories, issue.source)}
              ${issue.replacement != null ? `
                <button class="replacement" data-index="${index}" type="button" title="Apply suggestion">
                  ${original.trim() ? `<del>${escapeHtml(original)}</del>` : ""}
                  <ins>${escapeHtml(issue.replacement) || "<em>remove</em>"}</ins>
                </button>` : ""}
              ${(() => {
                const message = issue.message || overlay.explanations.get(explanationKey(issue));
                if (message === null) return `<p class="explaining" aria-label="Loading explanation"></p>`;
                return message ? `<p>${escapeHtml(message)}</p>` : "";
              })()}
              <div class="suggestion-actions">
                <button class="ignore" data-index="${index}" type="button">Ignore</button>
                ${issue.spelling ? `<button class="add-word" data-index="${index}" type="button">Add to dictionary</button>` : ""}
              </div>
            </li>`;
        }).join("")}
        ${issues.length > listed.length ? `<li class="card-more">+ ${issues.length - listed.length} more further on in the document</li>` : ""}
      </ol>` : failed ? "" : `<p class="card-empty">${data.checking ? "Checking the text…" : "No issues found."}</p>`}
    ${failed ? `
      <div class="card-error">
        ${issues.length ? `<strong>${escapeHtml(describeError(data.error).title)}</strong>` : ""}
        <p>${escapeHtml(describeError(data.error).detail)}</p>
        <button id="retry-check" class="card-action" type="button">${data.checking ? "Retrying…" : "Retry now"}</button>
      </div>` : ""}
    ${data.canCheckDocument ? `<footer class="card-footer"><button id="check-document" class="card-action" type="button">Check whole document</button></footer>` : ""}
  `;
  overlay.listed = listed;
  if (overlay.expanded && app.dataset.mode !== "resizing") requestExplanations(listed);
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
  onCacheChange: scheduleCacheSave,
});

/** Persists results (debounced), so reopening a document costs no requests. */
function scheduleCacheSave() {
  clearTimeout(state.cacheSaveTimer);
  state.cacheSaveTimer = setTimeout(() => {
    invoke("save_result_cache", { data: JSON.stringify(checker.entries()) }).catch((error) => console.warn("[emendo] saving results failed", error));
  }, 10_000);
}

async function refreshFingerprint() {
  checker.setFingerprint(await invoke("prompt_fingerprint"));
  checker.setLanguageToolFingerprint(await invoke("languagetool_fingerprint"));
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
  if (view) {
    state.serverError = view.error && /request failed|error sending request|could not list the server|connection/i.test(view.error) ? view.error : null;
    updateTrayStatus();
  }
  const stats = checker.stats();
  const lt = stats.languageTool;
  const ltStatus = lt ? ` · LanguageTool ${lt.error ? `failed: ${diagnosticError(lt.error)}` : `${lt.pending} checking · ${lt.verifying} judging words · ${lt.cached} cached`}` : "";
  setDiagnostic("check", view ? `${view.issues.length} issue(s) · ${stats.segments} segments · ${stats.pending} checking · ${stats.cached} cached${view.error ? ` · ${diagnosticError(view.error)}` : ""}${ltStatus}` : "Waiting for a focused field");
  if (!field || !view || !view.hasText) {
    if (state.overlayVisible) await hideOverlay("Hidden (no text)");
    return;
  }
  const categories = state.config?.categories || [];
  const colorOf = (id) => categories.find((c) => c.id === id)?.color || "#8ba69f";
  const { underlines, ...overlayView } = view;
  const spans = underlines.map((span) => ({ key: span.key, start: span.start, end: span.end, text: span.text, color: colorOf(span.category) }));
  const payload = { ...overlayView, categories, fieldBounds: field.bounds };
  const signature = JSON.stringify(payload);
  if (!state.overlayVisible || signature !== state.lastPublished) {
    try {
      await invoke("show_overlay", { payload });
      state.overlayVisible = true;
      state.lastPublished = signature;
      setDiagnostic("overlay", `Showing ${view.issues.length} issue(s)`);
    } catch (error) {
      setDiagnostic("overlay", `Show failed: ${diagnosticError(error)}`);
    }
  }
  // After show_overlay: the underlines are laid out over the field it
  // stored, which would otherwise still be the previous field (another app).
  const spanSignature = JSON.stringify(spans);
  if (spanSignature !== state.lastUnderlines) {
    state.lastUnderlines = spanSignature;
    invoke("set_underlines", { spans }).catch((error) => console.warn("[emendo] set_underlines failed", error));
  }
}

async function hideOverlay(reason) {
  state.overlayVisible = false;
  state.lastUnderlines = "";
  try {
    await invoke("hide_overlay");
    setDiagnostic("overlay", reason);
  } catch (error) {
    setDiagnostic("overlay", `Hide failed: ${diagnosticError(error)}`);
  }
}

/** The status line of the menu-bar menu. */
function updateTrayStatus() {
  const text = state.paused
    ? "Checking paused"
    : !state.accessibility
      ? "Needs Accessibility access"
      : state.serverError
        ? "Language server not reachable"
        : "Checking as you type";
  if (text === state.trayStatus) return;
  state.trayStatus = text;
  invoke("set_tray_status", { text }).catch(() => {});
}

async function setPaused(paused) {
  state.paused = paused;
  updateTrayStatus();
  if (paused) {
    checker.reset();
    await invoke("set_underlines", { spans: [] }).catch(() => {});
    await hideOverlay("Paused");
  } else {
    void invoke("refresh_field");
  }
}

function onFieldUpdate(field) {
  state.latestField = field;
  if (state.paused) return;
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
    listen("check-partial", ({ payload }) => checker.partial(payload)),
    listen("fix-applied", ({ payload }) => checker.applied(payload)),
    listen("issue-ignored", ({ payload }) => checker.ignore(payload)),
    listen("retry-check", () => checker.retry()),
    // Excluded apps changed from the menu bar, or a word was added to the
    // dictionary from a suggestion card.
    listen("config-changed", ({ payload }) => {
      state.config = { ...state.config, excluded_apps: payload.excluded_apps, dictionary: payload.dictionary };
      renderExcludedApps();
      renderDictionary();
      checker.setDictionary(payload.dictionary || []);
    }),
    listen("pause-changed", ({ payload }) => void setPaused(Boolean(payload))),
    listen("accessibility-status", ({ payload }) => {
      state.accessibility = Boolean(payload);
      updatePermissionUI();
      updateTrayStatus();
    }),
    listen("overlay-ready", () => setDiagnostic("overlay", "Webview ready")),
    listen("overlay-rendered", ({ payload }) => setDiagnostic("overlay", `Rendered ${payload.issueCount || 0} issue(s)`)),
  ];
  await Promise.all(listeners);
  state.config = await invoke("get_config");
  checker.setDictionary(state.config.dictionary || []);
  state.accessibility = await invoke("get_accessibility_status");
  renderSettings();
  await refreshFingerprint();
  try {
    checker.load(JSON.parse(await invoke("load_result_cache")));
  } catch (error) {
    console.warn("[emendo] loading results failed", error);
  }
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
    listen("underline-hover", ({ payload }) => onUnderlineHover(payload)),
    // The text scrolled or its window moved: a card at a word would be stale.
    listen("underlines-moving", () => {
      if (overlay.anchor && overlay.expanded) void setOverlayExpanded(false);
    }),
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

/** The click-through layer that draws underlines over the focused field. */
function renderUnderlines() {
  document.documentElement.classList.add("underline-window");
  app.className = "underline-root";
  let marks = [];
  let hovered = null;
  const draw = () => {
    app.innerHTML = marks
      .map((mark) => `<div class="mark${mark.key === hovered ? " hovered" : ""}" style="left:${mark.x}px;top:${mark.y}px;width:${mark.width}px;height:${mark.height}px;--mark:${escapeHtml(mark.color)}"></div>`)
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

if (windowLabel === "overlay") {
  renderOverlay();
  void initOverlay().then(mountOverlayMock);
} else if (windowLabel === "underlines") {
  renderUnderlines();
} else {
  void initMain();
}
