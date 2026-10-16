import { emitTo, invoke } from "./bridge.js";
import { languageName, languages, setLanguage, t, translate } from "./i18n.js";
import { IMPROVE } from "./rewrite.js";
import { checker, refreshFingerprint } from "./monitor.js";
import { app, state } from "./state.js";
import { diagnosticError, escapeHtml } from "./ui.js";

/** Sets a status: a translation key, or a function returning the text (for composed ones). */
export function setDiagnostic(name, key, params) {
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

export function fieldSummary(field) {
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

export function renderSettings() {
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

export function onLanguageChanged(code) {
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

export function updatePermissionUI() {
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

export function renderExcludedApps() {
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

export function renderDictionary() {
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
