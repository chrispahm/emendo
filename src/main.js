import { emit, emitTo, invoke, listen, mountOverlayMock, windowLabel } from "./bridge.js";
import { createChecker } from "./checker.js";
import { getLanguage, languageName, languages, setLanguage, t, translate } from "./i18n.js";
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
  documentState: "",
  // The language setting ("" = the system's) and what the system gives.
  language: { setting: "", system: "en" },
  // Translation key and parameters of each status, so a language switch
  // can show them anew.
  diagnostics: {
    field: ["status.field.waiting"],
    check: ["status.check.not_started"],
    overlay: ["status.overlay.hidden"],
    event: ["status.event.none"],
  },
  saveStatus: ["save.idle"],
};

function escapeHtml(value) {
  return String(value)
    .replaceAll("&", "&amp;")
    .replaceAll("<", "&lt;")
    .replaceAll(">", "&gt;")
    .replaceAll('"', "&quot;")
    .replaceAll("'", "&#039;");
}

function diagnosticError(error) {
  return String(error).replace(/\s+/g, " ").slice(0, 180);
}

function timestamp() {
  return new Date().toLocaleTimeString(getLanguage(), { hour: "2-digit", minute: "2-digit", second: "2-digit" });
}

/** Sets a status: a translation key, or a function returning the text (for composed ones). */
function setDiagnostic(name, key, params) {
  state.diagnostics[name] = [key, params];
  updateDiagnosticsUI();
}

function updateDiagnosticsUI() {
  for (const [name, [key, params]] of Object.entries(state.diagnostics)) {
    const node = document.querySelector(`#diagnostic-${name}`);
    if (node) node.textContent = typeof key === "function" ? key() : t(key, params);
  }
}

function setSaveStatus(key, params) {
  state.saveStatus = [key, params];
  const node = document.querySelector("#save-status");
  if (node) node.textContent = t(key, params);
}

function fieldSummary(field) {
  const bounds = field.bounds || {};
  const number = (value) => Math.round(Number(value) || 0);
  const mode = field.text != null ? t("status.field.full_text") : t("status.field.paragraph", { length: field.paragraph ? field.paragraph.text.length : "?" });
  return t("status.field.summary", {
    role: field.role || t("status.field.role_unknown"),
    length: field.length,
    mode,
    bounds: `${number(bounds.x)},${number(bounds.y)} ${number(bounds.width)}×${number(bounds.height)}`,
  });
}

function renderSettings() {
  app.innerHTML = `
    <main class="settings-shell">
      <section class="hero">
        <div class="eyebrow"><span class="live-dot"></span> <span data-i18n="settings.eyebrow"></span></div>
        <h1 data-i18n="settings.title"></h1>
        <p class="hero-copy" data-i18n="settings.intro"></p>
      </section>

      <section class="card permission-card">
        <div class="card-icon">⌁</div>
        <div class="card-content">
          <div class="card-heading-row">
            <div>
              <h2 data-i18n="permission.title"></h2>
              <p id="permission-copy" data-i18n="permission.checking"></p>
              <p id="process-path" class="process-path"></p>
            </div>
            <span id="permission-badge" class="badge" data-i18n="permission.badge.checking"></span>
          </div>
          <button id="permission-button" class="button secondary" data-i18n="permission.open_settings"></button>
        </div>
      </section>

      <section class="card">
        <div class="section-label" data-i18n="interface.label"></div>
        <label><span data-i18n="interface.language"></span><select id="language-select"></select></label>
      </section>

      <section class="card">
        <div class="section-label" data-i18n="backend.label"></div>
        <form id="config-form" class="config-form">
          <label><span data-i18n="backend.base_url"></span><input name="base_url" type="url" required /></label>
          <label><span data-i18n="backend.model"></span> <span class="muted" data-i18n="backend.model.hint"></span><input name="model" type="text" data-i18n-placeholder="backend.model.placeholder" /></label>
          <label><span data-i18n="backend.api_key"></span> <span class="muted" data-i18n="backend.api_key.hint"></span><input name="api_key" type="password" autocomplete="off" data-i18n-placeholder="backend.api_key.placeholder" /></label>
          <div class="form-row">
            <label><span data-i18n="backend.debounce"></span><input name="debounce_ms" type="number" min="200" max="2000" step="50" /></label>
            <label><span data-i18n="backend.temperature"></span><input name="temperature" type="number" min="0" max="1" step="0.1" /></label>
          </div>
          <fieldset class="categories">
            <legend><span data-i18n="languagetool.legend"></span> <span class="muted" data-i18n="languagetool.hint"></span></legend>
            <label class="toggle"><input name="languagetool_enabled" type="checkbox" /> <span data-i18n="languagetool.enable"></span></label>
            <label><span data-i18n="languagetool.url"></span> <span class="muted" data-i18n="languagetool.url.hint"></span><input name="languagetool_url" type="url" placeholder="http://localhost:8010" /></label>
            <label><span data-i18n="dictionary.label"></span> <span class="muted" data-i18n="dictionary.hint"></span><textarea name="dictionary" rows="4" spellcheck="false" placeholder="Thünen"></textarea></label>
          </fieldset>
          <fieldset class="categories">
            <legend><span data-i18n="categories.legend"></span> <span class="muted" data-i18n="categories.hint"></span></legend>
            <div id="category-list" class="category-list"></div>
            <button id="add-category" class="button secondary" type="button" data-i18n="categories.add"></button>
          </fieldset>
          <fieldset class="categories">
            <legend><span data-i18n="excluded.legend"></span> <span class="muted" data-i18n="excluded.hint"></span></legend>
            <div id="excluded-list" class="excluded-list"></div>
            <p class="muted" data-i18n="excluded.help"></p>
          </fieldset>
          <div class="form-footer">
            <p id="save-status" class="status-copy"></p>
            <button class="button primary" type="submit" data-i18n="save.button"></button>
          </div>
        </form>
      </section>

      <section class="card guide-card">
        <div>
          <div class="section-label" data-i18n="guide.label"></div>
          <h2 data-i18n="guide.title"></h2>
          <p data-i18n="guide.copy"></p>
        </div>
        <div class="shortcut">⌘ <span>+</span> <span data-i18n="guide.type"></span></div>
      </section>

      <section class="card diagnostics-card">
        <div class="section-label" data-i18n="diagnostics.label"></div>
        <h2 data-i18n="diagnostics.title"></h2>
        <p class="diagnostics-copy" data-i18n="diagnostics.copy"></p>
        <dl class="diagnostics-grid">
          <div><dt data-i18n="diagnostics.field"></dt><dd id="diagnostic-field"></dd></div>
          <div><dt data-i18n="diagnostics.event"></dt><dd id="diagnostic-event"></dd></div>
          <div><dt data-i18n="diagnostics.check"></dt><dd id="diagnostic-check"></dd></div>
          <div><dt data-i18n="diagnostics.overlay"></dt><dd id="diagnostic-overlay"></dd></div>
        </dl>
        <div class="diagnostics-actions">
          <button id="test-overlay-button" class="button secondary" type="button" data-i18n="diagnostics.test"></button>
          <span data-i18n="diagnostics.test.hint"></span>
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
  form.querySelector("#excluded-list").addEventListener("click", (event) => {
    const button = event.target.closest(".remove-excluded");
    if (!button) return;
    state.config.excluded_apps = (state.config.excluded_apps || []).filter((app) => app.bundle_id !== button.dataset.id);
    renderExcludedApps();
    setSaveStatus("save.pending");
  });
  form.querySelector("#add-category").addEventListener("click", () => {
    const list = document.querySelector("#category-list");
    list.insertAdjacentHTML("beforeend", categoryRow({ id: "", name: "", color: "#2f9e75", prompt: "", enabled: true }));
    translate(list.lastElementChild);
    list.lastElementChild.querySelector("[name=category-name]").focus();
  });
  form.querySelector("#category-list").addEventListener("click", (event) => {
    if (event.target.closest(".remove-category")) event.target.closest(".category-row").remove();
  });
  form.addEventListener("submit", saveSettings);
  document.querySelector("#language-select").addEventListener("change", (event) => void changeLanguage(event.target.value));
  document.querySelector("#permission-button").addEventListener("click", () => invoke("open_accessibility_settings"));
  document.querySelector("#test-overlay-button").addEventListener("click", testOverlay);
  void invoke("get_process_path").then((path) => {
    state.processPath = path;
    updateProcessPath();
  });
  translateSettings();
}

/** Puts the settings window into the current language, keeping what the user typed. */
function translateSettings() {
  translate(app);
  renderLanguageSelect();
  renderExcludedApps();
  updateProcessPath();
  updatePermissionUI();
  updateDiagnosticsUI();
  setSaveStatus(...state.saveStatus);
}

function renderLanguageSelect() {
  const select = document.querySelector("#language-select");
  if (!select) return;
  const options = [{ code: "", name: t("interface.system", { language: languageName(state.language.system) }) }, ...languages];
  select.innerHTML = options.map(({ code, name }) => `<option value="${escapeHtml(code)}">${escapeHtml(name)}</option>`).join("");
  select.value = state.language.setting;
}

async function changeLanguage(setting) {
  const previous = state.language.setting;
  // Before invoking: `language-changed` (to every window) may come first.
  state.language.setting = setting;
  try {
    await invoke("set_language", { language: setting });
  } catch (error) {
    state.language.setting = previous;
    setSaveStatus("save.failed", { error });
    renderLanguageSelect();
  }
}

function onLanguageChanged(code) {
  setLanguage(code);
  translateSettings();
}

function updateProcessPath() {
  const node = document.querySelector("#process-path");
  if (node && state.processPath) node.textContent = t("permission.process", { path: state.processPath });
}

async function testOverlay() {
  setDiagnostic("overlay", "status.overlay.test_sending");
  try {
    await invoke("show_overlay", {
      payload: {
        issues: [{
          key: "test",
          start: 0,
          end: 4,
          segmentStart: 0,
          segmentText: "Test overlay",
          message: t("diagnostics.test.message"),
          replacement: "Test",
          category: "debug",
        }],
        fieldBounds: { x: 120, y: 120, width: 360, height: 80 },
      },
    });
    // As if the cursor rested on the (fake) underlined word.
    await emitTo("overlay", "underline-hover", { key: "test", rect: { x: 130, y: 130, width: 40, height: 18 } });
    state.overlayVisible = true;
    setDiagnostic("overlay", "status.overlay.test_ok");
  } catch (error) {
    setDiagnostic("overlay", "status.overlay.test_failed", { error: diagnosticError(error) });
  }
}

function updatePermissionUI() {
  const badge = document.querySelector("#permission-badge");
  const copy = document.querySelector("#permission-copy");
  if (!badge || !copy) return;
  badge.textContent = t(state.accessibility ? "permission.badge.granted" : "permission.badge.missing");
  badge.className = `badge ${state.accessibility ? "success" : "warning"}`;
  copy.textContent = t(state.accessibility ? "permission.granted" : "permission.missing");
}

function categoryRow(category) {
  return `
    <div class="category-row" data-id="${escapeHtml(category.id)}">
      <div class="category-head">
        <input name="category-color" type="color" value="${escapeHtml(category.color)}" data-i18n-aria-label="category.color" />
        <input name="category-name" type="text" value="${escapeHtml(category.name)}" data-i18n-placeholder="category.name.placeholder" data-i18n-aria-label="category.name" />
        <label class="toggle"><input name="category-enabled" type="checkbox" ${category.enabled ? "checked" : ""} /> <span data-i18n="category.enabled"></span></label>
        <button class="remove-category" type="button" data-i18n-aria-label="category.remove" data-i18n-title="category.remove">×</button>
      </div>
      <textarea name="category-prompt" rows="2" data-i18n-placeholder="category.prompt.placeholder" data-i18n-aria-label="category.prompt">${escapeHtml(category.prompt)}</textarea>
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
          <button class="remove-excluded remove-category" type="button" data-id="${escapeHtml(app.bundle_id)}" aria-label="${escapeHtml(t("excluded.remove", { app: app.name }))}" title="${escapeHtml(t("excluded.remove.title"))}">×</button>
        </div>`).join("")
    : `<p class="muted">${escapeHtml(t("excluded.none"))}</p>`;
}

function renderDictionary() {
  const field = document.querySelector("#config-form")?.elements.dictionary;
  if (field) field.value = (state.config.dictionary || []).join("\n");
}

function renderCategories(categories) {
  const list = document.querySelector("#category-list");
  list.innerHTML = categories.map(categoryRow).join("");
  translate(list);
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
    // Switched right away by its own menu, not on saving.
    language: state.language.setting,
  };
  try {
    state.config = await invoke("save_config", { config: next });
    renderCategories(state.config.categories);
    renderDictionary();
    checker.setDictionary(state.config.dictionary || []);
    // Results of the old configuration no longer match the fingerprint.
    await refreshFingerprint();
    checker.clearCache();
    setSaveStatus("save.done");
  } catch (error) {
    setSaveStatus("save.failed", { error });
  }
}

const overlay = {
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
};

/**
 * The suggestion card of one underlined word. There is no badge in the field:
 * the card opens when the cursor rests on an underline, and its window exists
 * only while it is open.
 */
function renderOverlay() {
  document.documentElement.classList.add("overlay-window");
  app.className = "overlay-root";
  app.dataset.mode = "collapsed";
  app.dataset.direction = "down";
  app.innerHTML = `<section id="overlay-card" class="overlay-card" aria-live="polite"></section>`;
  document.querySelector("#overlay-card").addEventListener("click", (event) => {
    const button = event.target.closest("button");
    if (!button || button.disabled) return;
    if (button.classList.contains("replacement")) {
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
  if (!hover || overlay.anchor?.key === hover.key) return;
  openAnchoredCard(hover).catch((error) => console.error("[emendo] anchored card failed", String(error)));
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
  return `<div class="suggestion-meta"><span class="category-dot" style="background:${escapeHtml(color)}"></span>${escapeHtml(category?.name || id || t("category.fallback"))}${via}</div>`;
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

function renderOverlayState() {
  const card = document.querySelector("#overlay-card");
  const data = state.overlay;
  if (!card || !data) return;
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
  const signature = JSON.stringify({ listed, categories: data.categories, explanations, language: getLanguage() });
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
              <button class="replacement" data-index="${index}" type="button" title="${escapeHtml(t("overlay.apply"))}">
                ${original.trim() ? `<del>${escapeHtml(original)}</del>` : ""}
                <ins>${escapeHtml(issue.replacement) || `<em>${escapeHtml(t("overlay.remove"))}</em>`}</ins>
              </button>` : ""}
            ${message === null ? `<p class="explaining" aria-label="${escapeHtml(t("overlay.explaining"))}"></p>` : message ? `<p>${escapeHtml(message)}</p>` : ""}
            <div class="suggestion-actions">
              <button class="ignore" data-index="${index}" type="button">${escapeHtml(t("overlay.ignore"))}</button>
              ${issue.spelling ? `<button class="add-word" data-index="${index}" type="button">${escapeHtml(t("overlay.add_word"))}</button>` : ""}
            </div>
          </li>`;
      }).join("")}
    </ol>`;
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
  const payload = { ...overlayView, categories, fieldBounds: field.bounds };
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
    invoke("set_underlines", { spans }).catch((error) => console.warn("[emendo] set_underlines failed", error));
  }
}

/** `reason`: translation key of the status to show. */
async function hideOverlay(reason) {
  state.overlayVisible = false;
  state.lastUnderlines = "";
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
  const document = {
    canCheckDocument: Boolean(view?.canCheckDocument),
    progress: view?.progress ? [view.progress.done, view.progress.total] : null,
  };
  const signature = JSON.stringify(document);
  if (signature === state.documentState) return;
  state.documentState = signature;
  invoke("set_document_state", { document }).catch(() => {});
}

async function setPaused(paused) {
  state.paused = paused;
  if (paused) {
    publishDocumentState(null);
    checker.reset();
    await invoke("set_underlines", { spans: [] }).catch(() => {});
    await hideOverlay("status.overlay.paused");
  } else {
    void invoke("refresh_field");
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
}

async function initMain() {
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
    listen("check-document", () => {
      checker.checkWholeDocument().catch((error) => setDiagnostic("check", "status.check.read_failed", { error: diagnosticError(error) }));
    }),
    listen("check-partial", ({ payload }) => checker.partial(payload)),
    listen("fix-applied", ({ payload }) => checker.applied(payload)),
    listen("issue-ignored", ({ payload }) => checker.ignore(payload)),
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
    }),
    listen("overlay-ready", () => setDiagnostic("overlay", "status.overlay.ready")),
    listen("overlay-rendered", ({ payload }) => setDiagnostic("overlay", "status.overlay.rendered", { count: payload.issueCount || 0 })),
    listen("language-changed", ({ payload }) => onLanguageChanged(payload)),
  ];
  await Promise.all(listeners);
  await loadLanguage();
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

async function loadLanguage() {
  const { setting, resolved, system } = await invoke("get_language");
  state.language = { setting, system };
  setLanguage(resolved);
}

async function initOverlay() {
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
      overlay.expanded = false;
      overlay.holdOpen = false;
      overlay.anchor = null;
      app.dataset.mode = "collapsed";
    }),
    listen("overlay-direction", ({ payload }) => {
      app.dataset.direction = payload;
    }),
  ]);
  await loadLanguage();
  renderOverlayState();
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
