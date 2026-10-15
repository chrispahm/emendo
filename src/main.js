import { emit, emitTo, invoke, listen, mountOverlayMock, windowLabel } from "./bridge.js";
import { createChecker } from "./checker.js";
import { getLanguage, languageName, languages, setLanguage, t, translate } from "./i18n.js";
import { IMPROVE, REWRITE_LIMIT, TARGET_LANGUAGES, defaultTarget, fillLanguage, fixPlan, improveSelection, isRewritable, needsLanguage, wordDiff } from "./rewrite.js";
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
  lastHandle: "",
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
            <legend><span data-i18n="rewrite.legend"></span> <span class="muted" data-i18n="rewrite.hint"></span></legend>
            <p class="muted" data-i18n="rewrite.help"></p>
            <label><span data-i18n="rewrite.default_action"></span><select id="default-action"></select></label>
            <div id="mode-list" class="category-list"></div>
            <button id="add-mode" class="button secondary" type="button" data-i18n="rewrite.add"></button>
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
  renderModes(state.config.rewrite_modes || []);
  form.querySelector("#add-mode").addEventListener("click", () => {
    const list = document.querySelector("#mode-list");
    list.insertAdjacentHTML("beforeend", modeRow({ id: "", name: "", prompt: "", enabled: true }));
    translate(list.lastElementChild);
    list.lastElementChild.querySelector("[name=mode-name]").focus();
    renderDefaultAction();
  });
  form.querySelector("#mode-list").addEventListener("click", (event) => {
    if (!event.target.closest(".remove-mode")) return;
    event.target.closest(".category-row").remove();
    renderDefaultAction();
  });
  // The default action lists the modes as named and switched on right now.
  form.querySelector("#mode-list").addEventListener("input", () => renderDefaultAction());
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
  renderDefaultAction();
  renderExcludedApps();
  updateProcessPath();
  updatePermissionUI();
  updateDiagnosticsUI();
  setSaveStatus(...state.saveStatus);
}

/** Options of the default-action menu: Improve and the modes switched on in the form. */
function renderDefaultAction() {
  const select = document.querySelector("#default-action");
  if (!select) return;
  const chosen = select.value || state.config.default_action || IMPROVE;
  const rows = [...document.querySelectorAll("#mode-list .category-row")].filter((row) => row.querySelector("[name=mode-enabled]").checked);
  const options = [{ id: IMPROVE, name: t("rewrite.improve") }, ...rows.filter((row) => row.dataset.id).map((row) => ({ id: row.dataset.id, name: row.querySelector("[name=mode-name]").value.trim() || row.dataset.id }))];
  select.innerHTML = options.map(({ id, name }) => `<option value="${escapeHtml(id)}">${escapeHtml(name)}</option>`).join("");
  select.value = options.some((option) => option.id === chosen) ? chosen : IMPROVE;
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

function modeRow(mode) {
  return `
    <div class="category-row" data-id="${escapeHtml(mode.id)}">
      <div class="category-head">
        <input name="mode-name" type="text" value="${escapeHtml(mode.name)}" data-i18n-placeholder="mode.name.placeholder" data-i18n-aria-label="mode.name" />
        <label class="toggle"><input name="mode-enabled" type="checkbox" ${mode.enabled ? "checked" : ""} /> <span data-i18n="mode.enabled"></span></label>
        <button class="remove-mode remove-category" type="button" data-i18n-aria-label="mode.remove" data-i18n-title="mode.remove">×</button>
      </div>
      <textarea name="mode-prompt" rows="2" data-i18n-placeholder="mode.prompt.placeholder" data-i18n-aria-label="mode.prompt">${escapeHtml(mode.prompt)}</textarea>
    </div>`;
}

function renderModes(modes) {
  const list = document.querySelector("#mode-list");
  list.innerHTML = modes.map(modeRow).join("");
  translate(list);
  renderDefaultAction();
}

/** Rewrite modes from the form. New ones get an id derived from their name. */
function readModes(form) {
  const rows = [...form.querySelectorAll("#mode-list .category-row")];
  const taken = new Set([IMPROVE, ...rows.map((row) => row.dataset.id).filter(Boolean)]);
  return rows.map((row) => {
    const name = row.querySelector("[name=mode-name]").value.trim();
    let id = row.dataset.id;
    if (!id) {
      const base = slugify(name);
      id = base;
      for (let n = 2; taken.has(id); n++) id = `${base}-${n}`;
      taken.add(id);
    }
    return { id, name, prompt: row.querySelector("[name=mode-prompt]").value.trim(), enabled: row.querySelector("[name=mode-enabled]").checked };
  });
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
  const rows = [...form.querySelectorAll("#category-list .category-row")];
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
    rewrite_modes: readModes(form),
    default_action: document.querySelector("#default-action").value || IMPROVE,
    // Chosen in the rewrite card.
    translate_language: state.config.translate_language || "",
    // Managed in the list above and from the menu bar, not by form fields.
    excluded_apps: state.config.excluded_apps || [],
    // Switched right away by its own menu, not on saving.
    language: state.language.setting,
  };
  try {
    state.config = await invoke("save_config", { config: next });
    renderCategories(state.config.categories);
    renderModes(state.config.rewrite_modes || []);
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
  // "issue": the card of one underlined word; "selection": the rewrite card
  // at the selection, whose state is `rw` (see openSelectionCard).
  kind: "issue",
  rw: null,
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
  app.dataset.kind = "issue";
  app.innerHTML = `<section id="overlay-card" class="overlay-card" aria-live="polite"></section>`;
  const card = document.querySelector("#overlay-card");
  card.addEventListener("change", (event) => {
    if (overlay.kind === "selection") onRewriteChange(event);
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
  });
  card.addEventListener("click", (event) => {
    const button = event.target.closest("button");
    if (!button || button.disabled) return;
    if (overlay.kind === "selection") {
      onRewriteClick(button);
      return;
    }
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
    // The rewrite card is bigger and further from its handle: give the
    // cursor more time, and keep it while an instruction is being typed.
    const delay = overlay.holdOpen ? 4000 : overlay.kind === "selection" ? 1200 : 350;
    overlay.collapseTimer = setTimeout(() => {
      if (!overlay.rw?.revising) void setOverlayExpanded(false);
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
async function fitExpandedCard({ force = false } = {}) {
  if (!overlay.expanded || overlay.busy) return;
  const natural = naturalCardHeight();
  if (!force && overlay.pointerInside && natural <= overlay.cardHeight) return;
  overlay.cardHeight = natural;
  try {
    app.dataset.direction = await invoke("set_overlay_expanded", { expanded: true, cardHeight: natural, cardWidth: cardWidth(), anchor: overlay.anchor?.rect ?? null });
    if (import.meta.env.DEV) requestAnimationFrame(() => window.__devLayout?.());
  } catch (error) {
    console.warn("[emendo] overlay resize failed", error);
  }
}

/** Width of the open card: the rewrite card is wider than a word's. */
function cardWidth() {
  return overlay.kind === "selection" ? parseFloat(getComputedStyle(app).getPropertyValue("--card-width")) : null;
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
    const direction = await invoke("set_overlay_expanded", { expanded, cardHeight, cardWidth: cardWidth(), anchor: expanded ? overlay.anchor?.rect ?? null : null });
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
    if (!overlay.expanded && overlay.kind === "selection") endRewrite();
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
  const open = hover.key === SELECTION_KEY ? openSelectionCard : openAnchoredCard;
  open(hover).catch((error) => console.error("[emendo] anchored card failed", String(error)));
}

async function openAnchoredCard(hover) {
  if (overlay.busy || !state.overlay?.issues?.some((issue) => issue.key === hover.key)) return;
  // While typing an instruction, the rewrite card stays.
  if (overlay.rw?.revising) return;
  if (overlay.kind === "selection") endRewrite();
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
  if (overlay.kind === "selection") {
    renderRewriteCard(card);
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

/* ---------- Rewrite card at the selection ----------
   Hovering the handle left of a selection opens it. "Improve" shows the
   suggestions already found inside the selection and applies them without
   a request; the other tabs are the configured modes, answered by the model
   (streamed, cached per selection and mode). */

/** Hover key of the selection handle (SELECTION_KEY in lib.rs). */
const SELECTION_KEY = "selection";
/** Results key of a "Revise with AI" answer. */
const REVISION = "\u0000revision";
// Request ids of rewrites, apart from the checker's (both share cancel_check).
let nextRewriteId = 1_000_000_000;

const ICONS = {
  sparkle: `<svg viewBox="0 0 16 16" aria-hidden="true"><path d="M6 1.5l1.2 3.3L10.5 6 7.2 7.2 6 10.5 4.8 7.2 1.5 6l3.3-1.2zM12 9l.7 1.8 1.8.7-1.8.7L12 14l-.7-1.8-1.8-.7 1.8-.7z" fill="currentColor"/></svg>`,
  copy: `<svg viewBox="0 0 16 16" aria-hidden="true"><rect x="5" y="5" width="8.5" height="8.5" rx="2" fill="none" stroke="currentColor" stroke-width="1.4"/><path d="M3 10.5H2.8A1.3 1.3 0 0 1 1.5 9.2V2.8A1.3 1.3 0 0 1 2.8 1.5h6.4a1.3 1.3 0 0 1 1.3 1.3V3" fill="none" stroke="currentColor" stroke-width="1.4"/></svg>`,
  check: `<svg viewBox="0 0 16 16" aria-hidden="true"><path d="M3 8.5l3 3 7-7" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round"/></svg>`,
  again: `<svg viewBox="0 0 16 16" aria-hidden="true"><path d="M13 6.5A5.2 5.2 0 0 0 3.6 4.4M3 9.5a5.2 5.2 0 0 0 9.4 2.1" fill="none" stroke="currentColor" stroke-width="1.4" stroke-linecap="round"/><path d="M3.2 1.8v2.9h2.9M12.8 14.2v-2.9H9.9" fill="none" stroke="currentColor" stroke-width="1.4" stroke-linecap="round" stroke-linejoin="round"/></svg>`,
  options: `<svg viewBox="0 0 16 16" aria-hidden="true"><circle cx="3.5" cy="8" r="1.3" fill="currentColor"/><circle cx="8" cy="8" r="1.3" fill="currentColor"/><circle cx="12.5" cy="8" r="1.3" fill="currentColor"/></svg>`,
  back: `<svg viewBox="0 0 16 16" aria-hidden="true"><path d="M13 8H3.5M7.5 3.5L3 8l4.5 4.5" fill="none" stroke="currentColor" stroke-width="1.6" stroke-linecap="round" stroke-linejoin="round"/></svg>`,
  send: `<svg viewBox="0 0 16 16" aria-hidden="true"><path d="M8 13V3.5M3.5 8L8 3.5 12.5 8" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round"/></svg>`,
};

const rewriteModes = () => state.overlay?.rewrite?.modes || [];
const sameSelection = (a, b) => a && b && a.start === b.start && a.end === b.end && a.text === b.text;

async function openSelectionCard(hover) {
  const selection = state.overlay?.selection;
  if (overlay.busy || !selection) return;
  const rewrite = state.overlay.rewrite || {};
  const defaultTab = rewrite.defaultAction || IMPROVE;
  overlay.kind = "selection";
  app.dataset.kind = "selection";
  overlay.renderedSignature = "";
  overlay.anchor = hover;
  overlay.rw = {
    selection: { start: selection.start, end: selection.end, text: selection.text },
    tab: rewriteModes().some((mode) => mode.id === defaultTab) ? defaultTab : IMPROVE,
    // Answers of the model: results key -> { status, text, error, requestId }.
    results: new Map(),
    running: null,
    language: rewrite.translateLanguage || defaultTarget(selection.text),
    revising: false,
    revision: null,
    applying: false,
    error: null,
    copied: false,
  };
  renderOverlayState();
  if (overlay.expanded) await fitExpandedCard({ force: true });
  else await setOverlayExpanded(true);
  requestModeResult();
}

/** The card closed (or turned into a word's card): stop what it started. */
function endRewrite() {
  const rw = overlay.rw;
  if (!rw) return;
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

function requestRewrite(key, text, instruction, fresh) {
  const rw = overlay.rw;
  cancelRewrite();
  const requestId = nextRewriteId++;
  const entry = { status: "loading", text: "", requestId, base: text, instruction };
  rw.results.set(key, entry);
  rw.running = requestId;
  rw.error = null;
  refreshRewriteCard();
  invoke("rewrite_text", { text, instruction, requestId, fresh })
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

function onRewritePartial({ requestId, text }) {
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
 * nothing), "improve", "model" (a mode's or a revision's answer), "error"
 * or "unchanged"; `text` is the text Accept would write.
 */
function rewriteView(rw) {
  const original = rw.selection.text;
  const entry = rw.revision ? rw.results.get(REVISION) : rw.tab !== IMPROVE && currentMode(rw) ? rw.results.get(resultKey(rw, currentMode(rw))) : null;
  if (rw.revision || rw.tab !== IMPROVE) {
    const mode = currentMode(rw);
    const plain = !rw.revision && mode && needsLanguage(mode.prompt);
    const base = { title: rw.revision ? t("rewrite.revised", { instruction: rw.revision.instruction }) : "", plain, before: entry?.base ?? original };
    if (!entry || (entry.status === "loading" && !entry.text)) return { ...base, kind: "loading" };
    if (entry.status === "error") return { ...base, kind: "error", error: entry.error, final: entry.final };
    if (entry.status === "done" && entry.text.trim() === original.trim()) return { ...base, kind: "unchanged" };
    return { ...base, kind: "model", text: entry.text, streaming: entry.status === "loading" };
  }
  const coverage = state.overlay?.selection?.coverage;
  const { edits, text } = improveSelection(rw.selection, state.overlay?.issues || []);
  if (!edits.length) {
    if (coverage === "checking") return { kind: "loading", note: t("rewrite.checking") };
    return { kind: "clean", note: coverage === "failed" ? t("rewrite.unchecked") : t("rewrite.clean.hint") };
  }
  return { kind: "improve", title: t("rewrite.improve.title", { count: edits.length }), edits, text, note: coverage === "checking" ? t("rewrite.checking") : "" };
}

const diffHtml = (runs) => runs.map((run) => (run.type === "same" ? escapeHtml(run.text) : `<${run.type}>${escapeHtml(run.text)}</${run.type}>`)).join("");

/** The selection with each suggestion marked; only the words it changes are struck. */
function improveHtml(text, edits) {
  let html = "";
  let at = 0;
  for (const edit of edits) {
    html += escapeHtml(text.slice(at, edit.start)) + diffHtml(wordDiff(text.slice(edit.start, edit.end), edit.replacement));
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
    case "error":
      return `<p class="rw-error-text">${escapeHtml(t("rewrite.failed", { error: view.error }))}</p>${view.final ? "" : `<button class="rw-link" data-action="retry" type="button">${escapeHtml(t("rewrite.retry"))}</button>`}`;
    case "unchanged":
      return `${view.title ? `<div class="rw-title">${escapeHtml(view.title)}</div>` : ""}<p class="rw-note">${escapeHtml(t("rewrite.unchanged"))}</p>`;
    case "improve":
      return `<div class="rw-title">${escapeHtml(view.title)}</div><div class="rw-text">${improveHtml(rw.selection.text, view.edits)}</div>${view.note ? `<p class="rw-note">${escapeHtml(view.note)}</p>` : ""}`;
    default: {
      const text = view.plain ? escapeHtml(view.text) : rewriteHtml(view.before, view.text);
      return `${view.title ? `<div class="rw-title">${escapeHtml(view.title)}</div>` : ""}<div class="rw-text${view.streaming ? " streaming" : ""}">${text}</div>`;
    }
  }
}

function languageOptions(selected) {
  const names = new Intl.DisplayNames([getLanguage()], { type: "language", languageDisplay: "dialect" });
  return TARGET_LANGUAGES.map((code) => `<option value="${code}"${code === selected ? " selected" : ""}>${escapeHtml(names.of(code) || code)}</option>`).join("");
}

function renderRewriteCard(card) {
  const rw = overlay.rw;
  if (!rw) return;
  // The selection changed (or is gone): the card no longer fits it. While
  // fixes are applied it changes on purpose; the card closes after that, or
  // stays to show why applying failed.
  if (!rw.applying && !rw.error && !sameSelection(state.overlay?.selection, rw.selection)) {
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
  const ready = view.kind === "improve" || (view.kind === "model" && !view.streaming);
  const insert = !rw.revision && mode && needsLanguage(mode.prompt);
  const tabs = [{ id: IMPROVE, name: t("rewrite.improve") }, ...modes];
  card.querySelector(".rw-main").innerHTML = `
    <nav class="rw-tabs" role="tablist">
      ${tabs.map((tab) => `<button class="rw-tab" role="tab" type="button" data-action="tab" data-tab="${escapeHtml(tab.id)}" aria-selected="${tab.id === rw.tab}">${escapeHtml(tab.name)}</button>`).join("")}
      <label class="rw-more" hidden><span>${escapeHtml(t("rewrite.more"))}</span><select data-action="more" aria-label="${escapeHtml(t("rewrite.more"))}"></select></label>
    </nav>
    <div class="rw-body">
      <div class="rw-result" data-kind="${view.kind}">${rewriteBodyHtml(rw, view)}</div>
      ${rw.error ? `<p class="rw-error-text">${escapeHtml(rw.error)}</p>` : ""}
      <div class="rw-actions">
        ${view.kind === "clean" || view.kind === "error" ? "" : `<button class="rw-button primary" data-action="accept" type="button" ${ready && !rw.applying && !rw.stale ? "" : "disabled"}>${escapeHtml(t(insert ? "rewrite.insert" : "rewrite.accept"))}</button>`}
        ${rw.revising || view.kind === "clean" ? "" : `<button class="rw-button" data-action="revise" type="button" ${ready ? "" : "disabled"}>${ICONS.sparkle}${escapeHtml(t("rewrite.revise"))}</button>`}
        ${insert ? `<label class="rw-language"><select data-action="language" aria-label="${escapeHtml(t("rewrite.language"))}">${languageOptions(rw.language)}</select></label>` : ""}
        <span class="rw-spacer"></span>
        ${ready ? `<button class="rw-icon" data-action="copy" type="button" title="${escapeHtml(t(rw.copied ? "rewrite.copied" : "rewrite.copy"))}">${rw.copied ? ICONS.check : ICONS.copy}</button>` : ""}
        ${rw.revision || rw.tab !== IMPROVE ? `<button class="rw-icon" data-action="again" type="button" title="${escapeHtml(t("rewrite.again"))}" ${rw.running ? "disabled" : ""}>${ICONS.again}</button>` : ""}
        <label class="rw-icon rw-gear" title="${escapeHtml(t("rewrite.default_action"))}">${ICONS.options}<select data-action="default" aria-label="${escapeHtml(t("rewrite.default_action"))}"><optgroup label="${escapeHtml(t("rewrite.default_action"))}">
          ${tabs.map((tab) => `<option value="${escapeHtml(tab.id)}"${tab.id === defaultAction ? " selected" : ""}>${escapeHtml(tab.name)}</option>`).join("")}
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

function switchTab(tab) {
  const rw = overlay.rw;
  if (!rw || (rw.tab === tab && !rw.revision)) return;
  cancelRewrite();
  rw.tab = tab;
  rw.revision = null;
  rw.error = null;
  refreshRewriteCard();
  requestModeResult();
}

function onRewriteClick(button) {
  const rw = overlay.rw;
  if (!rw) return;
  switch (button.dataset.action) {
    case "tab":
      switchTab(button.dataset.tab);
      break;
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
        refreshRewriteCard();
        setTimeout(() => {
          rw.copied = false;
          if (overlay.rw === rw) refreshRewriteCard();
        }, 1500);
      }).catch((error) => console.warn("[emendo] copy failed", error));
      break;
    }
    case "again":
    case "retry":
      if (rw.revision) requestRewrite(REVISION, rw.results.get(REVISION)?.base ?? rw.selection.text, rw.revision.instruction, button.dataset.action === "again");
      else requestModeResult({ fresh: button.dataset.action === "again" });
      break;
  }
}

function onRewriteChange(event) {
  const rw = overlay.rw;
  const select = event.target;
  if (!rw || select.tagName !== "SELECT") return;
  if (select.dataset.action === "more" && select.value) switchTab(select.value);
  if (select.dataset.action === "language") {
    rw.language = select.value;
    void invoke("update_rewrite_settings", { translateLanguage: select.value }).catch((error) => console.warn("[emendo] saving the language failed", error));
    if (state.overlay.rewrite) state.overlay.rewrite.translateLanguage = select.value;
    refreshRewriteCard();
    requestModeResult();
  }
  if (select.dataset.action === "default") {
    void invoke("update_rewrite_settings", { defaultAction: select.value }).catch((error) => console.warn("[emendo] saving the default action failed", error));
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
function closeRevision() {
  const rw = overlay.rw;
  if (!rw) return;
  if (rw.revision) cancelRewrite();
  rw.revising = false;
  rw.revision = null;
  rw.results.delete(REVISION);
  document.querySelector(".rw-revise input")?.blur();
  void invoke("set_overlay_focus", { focus: false });
  refreshRewriteCard();
}

/** Revises what the card shows (or the selection) as the user typed. */
function submitRevision() {
  const rw = overlay.rw;
  const input = document.querySelector(".rw-revise input");
  const instruction = input?.value.trim();
  if (!rw || !instruction) return;
  const view = rewriteView(rw);
  const base = view.kind === "improve" || view.kind === "model" ? view.text : rw.selection.text;
  if (base.length > REWRITE_LIMIT) return;
  input.value = "";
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
      const { steps, segments } = fixPlan(view.edits.map((edit) => edit.issue), state.overlay.issues || []);
      for (const step of steps) await invoke("apply_fix", step);
      for (const segment of segments) void emitTo("main", "fix-applied", segment);
    } else {
      const { start, text } = rw.selection;
      await invoke("apply_fix", { segmentStart: start, segmentText: text, start: 0, end: text.length, replacement: view.text });
    }
  } catch (error) {
    console.warn("[emendo] applying the rewrite failed", error);
    rw.applying = false;
    rw.error = t("rewrite.apply_failed", { error: diagnosticError(error) });
    // What the card shows no longer matches the text: nothing to accept again.
    rw.stale = !sameSelection(state.overlay?.selection, rw.selection);
    refreshRewriteCard();
    return;
  }
  closeSelectionCard();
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
    selection: selection && { ...selection, coverage: checker.coverage(selection.start, selection.end) },
    rewrite,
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
    invoke("set_underlines", { spans }).catch((error) => console.warn("[emendo] set_underlines failed", error));
  }
  const handleSignature = JSON.stringify(selection);
  if (handleSignature !== state.lastHandle) {
    state.lastHandle = handleSignature;
    invoke("set_selection_handle", { selection }).catch((error) => console.warn("[emendo] set_selection_handle failed", error));
  }
}

/** The selected text of `field`, when it is worth rewriting (at least a word). */
function selectionOf(field) {
  const range = field?.selection;
  const text = field?.selectedText;
  if (!range || text == null || !isRewritable(text)) return null;
  return { start: range.start, end: range.end, text };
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
    await invoke("set_selection_handle", { selection: null }).catch(() => {});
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
  // A new selection alone changes nothing for the checker.
  schedulePublish();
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
    // The rewrite card's default action or target language changed there.
    listen("config-changed", ({ payload }) => {
      const { excluded_apps, dictionary, default_action, translate_language } = payload;
      state.config = { ...state.config, excluded_apps, dictionary, default_action, translate_language };
      renderExcludedApps();
      renderDictionary();
      const select = document.querySelector("#default-action");
      if (select) select.value = default_action;
      checker.setDictionary(dictionary || []);
      schedulePublish();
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
      endRewrite();
      app.dataset.mode = "collapsed";
    }),
    listen("rewrite-partial", ({ payload }) => onRewritePartial(payload)),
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

if (windowLabel === "overlay") {
  renderOverlay();
  void initOverlay().then(mountOverlayMock);
} else if (windowLabel === "underlines") {
  renderUnderlines();
} else {
  void initMain();
}
