import { emitTo, invoke } from "./bridge.js";
import { getLanguage, languageName, languages, setLanguage, t, translate } from "./i18n.js";
import { IMPROVE } from "./rewrite.js";
import { checker, refreshFingerprint, syncOutcomeTracker } from "./monitor.js";
import { app, state } from "./state.js";
import { PROVIDERS, baseUrlFor, createSaveQueue, listForSave, mergeWords, needsCacheReset, providerFor, telemetryUrlToSave, updateMessage, validateField, versionLabel } from "./settings-model.js";
import { formatShortcut, heldModifiers, recordShortcut } from "./shortcut.js";
import { reportFailure } from "./telemetry.js";
import { ICONS, diagnosticError, escapeHtml } from "./ui.js";
import { ruleOffers } from "./wrong.js";
import { localized, releaseDate, releasesFor } from "./changelog.js";
import { DEFAULT_TEXT_LANGUAGES, languagesByName } from "./languages.js";
import appIcon from "../src-tauri/icons/app-icon.svg?url";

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
  state.saveStatus = key ? [key, params] : null;
  const node = document.querySelector("#save-status");
  if (!node) return;
  node.textContent = key ? t(key, params) : "";
  node.classList.toggle("error", key === "save.failed");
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

const PAGES = [
  { id: "general", icon: "general" },
  { id: "model", icon: "model" },
  { id: "languagetool", icon: "text" },
  { id: "categories", icon: "tag" },
  { id: "rewrite", icon: "wand" },
  { id: "apps", icon: "apps" },
  { id: "diagnostics", icon: "pulse" },
];
/** At the bottom of the sidebar, above the version. */
const FOOTER_PAGES = [
  { id: "news", icon: "book" },
  { id: "about", icon: "info" },
];
/** All pages, in the order the arrow keys go through them. */
const NAV_PAGES = [...PAGES, ...FOOTER_PAGES];
const PAGE_KEY = "emendo.page";

const navItem = ({ id, icon }) => `
          <button class="nav-item" id="tab-${id}" role="tab" type="button" data-page="${id}" aria-controls="page-${id}" aria-selected="false" tabindex="-1">
            ${ICONS[icon]}<span data-i18n="nav.${id}"></span>${id === "general" ? `<span class="nav-alert" hidden></span>` : ""}
          </button>`;

const fieldError = (name) => `<p class="field-error" data-for="${name}" hidden></p>`;

// The telemetry URL field was edited in this window at least once: its value is
// then saved as-is — even an empty one — instead of the preset's.
let urlEdited = false;
// The consent dialog was answered (in this session): telemetry_asked saves as true.
let consentAnswered = false;

/** `app_version`'s answer, once it came: the version and commit. */
let versionInfo = null;

/** The version at the bottom of the sidebar, and "Nach Updates suchen" under it. */
function renderVersion() {
  const status = document.querySelector("#update-status");
  const button = document.querySelector("#check-updates");
  invoke("app_version")
    .then((info) => {
      versionInfo = info;
      renderVersionLabels();
      renderNews();
    })
    .catch((error) => console.warn("[emendo] reading the version failed", error));
  button.addEventListener("click", async () => {
    button.disabled = true;
    status.hidden = false;
    status.textContent = t("general.update.checking");
    let result;
    try {
      result = await invoke("check_updates");
    } catch (error) {
      console.warn("[emendo] checking for updates failed", error);
    }
    const { key, params } = updateMessage(result);
    status.textContent = t(key, params);
    // While the update installs, a second look makes no sense.
    button.disabled = result?.status === "updating";
  });
}

/** "Version 0.2.7" in the sidebar and on the About page; the commit in its tooltip. */
function renderVersionLabels() {
  if (!versionInfo) return;
  const text = t("about.version", { version: versionInfo.version });
  for (const node of document.querySelectorAll(".app-version")) {
    node.textContent = text;
    node.title = versionLabel(versionInfo);
  }
}

/** The "What's new" page: the releases up to the running one, newest first. */
function renderNews() {
  const root = document.querySelector("#news-list");
  if (!root) return;
  const language = getLanguage();
  const releases = releasesFor(versionInfo);
  root.innerHTML = releases
    .map(
      (release) => `
        <div class="news-head">
          <p class="group-caption">${escapeHtml(releaseDate(release.date, language))}</p>
          <span class="pill news-version${versionInfo && release.version === versionInfo.version ? " current" : ""}">${escapeHtml(release.version)}</span>
        </div>
        <div class="group">
          ${release.items
            .map(
              (item) => `
            <div class="row news-item">
              <span class="news-icon">${ICONS[item.icon] || ICONS.sparkle}</span>
              <span class="row-text"><span class="row-label">${escapeHtml(localized(item.title, language))}</span><span class="row-desc">${escapeHtml(localized(item.text, language))}</span></span>
            </div>`,
            )
            .join("")}
        </div>`,
    )
    .join("");
}

/** The checkboxes for the languages of the user's texts, named in the UI language. */
function renderTextLanguages() {
  const root = document.querySelector("#text-languages");
  if (!root) return;
  // Keep what is ticked on screen (a re-render after a language switch).
  const shown = root.querySelectorAll("input").length;
  const ticked = shown ? [...root.querySelectorAll("input:checked")].map((input) => input.value) : state.config.text_languages || DEFAULT_TEXT_LANGUAGES;
  root.innerHTML = languagesByName(getLanguage())
    .map(
      ({ code, name, languagetool }) => `
        <label class="language-chip">
          <input type="checkbox" name="text_languages" value="${code}"${ticked.includes(code) ? " checked" : ""} />
          <span>${escapeHtml(name)}${languagetool ? "" : `<span class="language-mark" title="${escapeHtml(t("text_languages.model_only"))}">*</span>`}</span>
        </label>`,
    )
    .join("");
}

/** The ticked languages; at least one stays ticked (see the change listener). */
function readTextLanguages(form) {
  const ticked = [...form.querySelectorAll('input[name="text_languages"]:checked')].map((input) => input.value);
  return ticked.length ? ticked : state.config.text_languages || DEFAULT_TEXT_LANGUAGES;
}

export function renderSettings() {
  document.documentElement.classList.add("settings-window");
  // Windows needs no permission for UI Automation, and has a taskbar icon
  // instead of a menu-bar one.
  const windows = document.documentElement.dataset.os === "windows";
  app.innerHTML = `
    <div class="settings">
      <div class="drag-strip" data-tauri-drag-region></div>
      <nav class="sidebar" role="tablist" aria-orientation="vertical">
        ${PAGES.map(navItem).join("")}
        <p id="save-status" class="save-status" role="status"></p>
        ${FOOTER_PAGES.map(navItem).join("")}
        <div class="sidebar-version">
          <span class="app-version"></span>
          <button id="check-updates" class="sidebar-link" type="button" data-i18n="general.check_updates"></button>
          <span id="update-status" class="update-status" role="status" hidden></span>
        </div>
      </nav>
      <form id="config-form" class="content" novalidate>
        <section class="page" id="page-general" role="tabpanel" aria-labelledby="tab-general" hidden>
          <h1 class="page-title" data-i18n="nav.general"></h1>
          <div class="group" ${windows ? "hidden" : ""}>
            <div class="row">
              <div class="row-text"><div class="row-label" data-i18n="permission.title"></div><div id="permission-copy" class="row-desc" data-i18n="permission.checking"></div></div>
              <span id="permission-badge" class="pill" data-i18n="permission.badge.checking"></span>
            </div>
            <div class="row" id="permission-action" hidden>
              <button id="permission-button" class="button" type="button" data-i18n="permission.open_settings"></button>
            </div>
          </div>
          <div class="group">
            <div class="row">
              <label class="row-text" for="language-select"><span class="row-label" data-i18n="interface.language"></span></label>
              <select id="language-select"></select>
            </div>
            <label class="row"><span class="row-text"><span class="row-label" data-i18n="general.start_at_login"></span><span class="row-desc" data-i18n="general.start_at_login.hint"></span></span><input name="start_at_login" type="checkbox" role="switch" /></label>
          </div>
          <p class="group-caption" data-i18n="text_languages.title"></p>
          <div class="group">
            <div class="row stacked">
              <span class="row-desc" data-i18n="text_languages.hint"></span>
              <div id="text-languages" class="language-chips" role="group" data-i18n-aria-label="text_languages.title"></div>
            </div>
          </div>
          <p class="group-caption" data-i18n="shortcuts.title"></p>
          <div class="group" id="shortcut-list">
            <div class="row shortcut-row" data-action="improve">
              <span class="row-text">
                <span class="row-label" id="shortcut-label-improve" data-i18n="shortcuts.improve"></span>
                <span class="row-desc" data-i18n="shortcuts.improve.hint"></span>
                <span class="shortcut-message" id="shortcut-message-improve" role="status"></span>
              </span>
              <button class="shortcut-reset" type="button" data-i18n="shortcuts.reset" hidden></button>
              <button class="button shortcut-field" type="button" aria-labelledby="shortcut-label-improve shortcut-keys-improve" aria-describedby="shortcut-message-improve"><span id="shortcut-keys-improve"></span></button>
            </div>
            <div class="row shortcut-row" data-action="compose">
              <span class="row-text">
                <span class="row-label" id="shortcut-label-compose" data-i18n="shortcuts.compose"></span>
                <span class="row-desc" data-i18n="shortcuts.compose.hint"></span>
                <span class="shortcut-message" id="shortcut-message-compose" role="status"></span>
              </span>
              <button class="shortcut-reset" type="button" data-i18n="shortcuts.reset" hidden></button>
              <button class="button shortcut-field" type="button" aria-labelledby="shortcut-label-compose shortcut-keys-compose" aria-describedby="shortcut-message-compose"><span id="shortcut-keys-compose"></span></button>
            </div>
          </div>
        </section>

        <section class="page" id="page-model" role="tabpanel" aria-labelledby="tab-model" hidden>
          <h1 class="page-title" data-i18n="nav.model"></h1>
          <div class="group">
            <div class="row">
              <label class="row-text" for="provider-select"><span class="row-label" data-i18n="backend.provider"></span></label>
              <select id="provider-select" name="provider"></select>
            </div>
            <label class="row stacked"><span class="row-label" data-i18n="backend.base_url"></span><input name="base_url" type="url" spellcheck="false" />${fieldError("base_url")}</label>
            <label class="row stacked"><span class="row-label" data-i18n="backend.model"></span><span class="row-desc" id="model-hint"></span><input name="model" type="text" spellcheck="false" list="model-options" autocomplete="off" /><datalist id="model-options"></datalist></label>
            <label class="row stacked"><span class="row-label" data-i18n="backend.api_key"></span><span class="row-desc" id="api-key-hint"></span><input name="api_key" type="password" autocomplete="off" data-i18n-placeholder="backend.api_key.placeholder" /></label>
          </div>
          <p class="group-note" id="provider-note" hidden></p>
          <div class="group">
            <label class="row"><span class="row-text"><span class="row-label" data-i18n="backend.debounce"></span>${fieldError("debounce_ms")}</span><input class="number" name="debounce_ms" type="number" min="200" max="2000" step="50" /></label>
            <label class="row"><span class="row-text"><span class="row-label" data-i18n="backend.temperature"></span>${fieldError("temperature")}</span><input class="number" name="temperature" type="number" min="0" max="1" step="0.1" /></label>
          </div>
          <div class="group">
            <label class="row stacked"><span class="row-label" data-i18n="backend.compose_context"></span><span class="row-desc" id="compose-context-hint"></span><input name="compose_context" type="number" min="0" step="1000" data-i18n-placeholder="backend.compose_context.placeholder" />${fieldError("compose_context")}</label>
          </div>
        </section>

        <section class="page" id="page-languagetool" role="tabpanel" aria-labelledby="tab-languagetool" hidden>
          <h1 class="page-title" data-i18n="nav.languagetool"></h1>
          <div class="group">
            <label class="row"><span class="row-text"><span class="row-label" data-i18n="languagetool.enable"></span><span class="row-desc" data-i18n="languagetool.hint"></span></span><input name="languagetool_enabled" type="checkbox" role="switch" /></label>
            <label class="row stacked"><span class="row-label" data-i18n="languagetool.url"></span><span class="row-desc" data-i18n="languagetool.url.hint"></span><input name="languagetool_url" type="url" spellcheck="false" placeholder="http://localhost:8010" />${fieldError("languagetool_url")}</label>
          </div>
          <div class="group">
            <label class="row stacked"><span class="row-label" data-i18n="dictionary.label"></span><span class="row-desc" data-i18n="dictionary.hint"></span><textarea name="dictionary" rows="5" spellcheck="false" placeholder="Thünen"></textarea></label>
          </div>
          <p class="group-caption"><span data-i18n="wrong.legend"></span> – <span data-i18n="wrong.hint"></span></p>
          <div id="wrong-list" class="group"></div>
        </section>

        <section class="page" id="page-categories" role="tabpanel" aria-labelledby="tab-categories" hidden>
          <h1 class="page-title" data-i18n="nav.categories"></h1>
          <p class="group-caption" data-i18n="categories.hint"></p>
          <div id="category-list" class="group list"></div>
          <p class="field-error list-error" data-for="category-list" hidden></p>
          <button id="add-category" class="button add" type="button" data-i18n="categories.add"></button>
        </section>

        <section class="page" id="page-rewrite" role="tabpanel" aria-labelledby="tab-rewrite" hidden>
          <h1 class="page-title" data-i18n="nav.rewrite"></h1>
          <div class="group">
            <div class="row">
              <label class="row-text" for="default-action"><span class="row-label" data-i18n="rewrite.default_action"></span></label>
              <select id="default-action" name="default_action"></select>
            </div>
          </div>
          <p class="group-caption" data-i18n="rewrite.help"></p>
          <div id="mode-list" class="group list"></div>
          <button id="add-mode" class="button add" type="button" data-i18n="rewrite.add"></button>
        </section>

        <section class="page" id="page-apps" role="tabpanel" aria-labelledby="tab-apps" hidden>
          <h1 class="page-title" data-i18n="nav.apps"></h1>
          <p class="group-caption" data-i18n="excluded.hint"></p>
          <div id="excluded-list" class="group"></div>
          <p class="group-note" data-i18n="${windows ? "excluded.help_windows" : "excluded.help"}"></p>
        </section>

        <section class="page" id="page-diagnostics" role="tabpanel" aria-labelledby="tab-diagnostics" hidden>
          <h1 class="page-title" data-i18n="nav.diagnostics"></h1>
          <p class="group-caption" data-i18n="diagnostics.copy"></p>
          <div class="group">
            <div class="row"><span class="row-label" data-i18n="diagnostics.field"></span><span id="diagnostic-field" class="row-value"></span></div>
            <div class="row"><span class="row-label" data-i18n="diagnostics.event"></span><span id="diagnostic-event" class="row-value"></span></div>
            <div class="row"><span class="row-label" data-i18n="diagnostics.check"></span><span id="diagnostic-check" class="row-value"></span></div>
            <div class="row"><span class="row-label" data-i18n="diagnostics.overlay"></span><span id="diagnostic-overlay" class="row-value"></span></div>
          </div>
          <div class="group">
            <div class="row">
              <span class="row-text"><span class="row-desc" data-i18n="diagnostics.test.hint"></span></span>
              <button id="test-overlay-button" class="button" type="button" data-i18n="diagnostics.test"></button>
            </div>
            <div class="row stacked"><span id="process-path" class="row-desc mono"></span></div>
          </div>
          <p class="group-note" data-i18n="diagnostics.quicktest"></p>
          <p class="group-caption" data-i18n="telemetry.title"></p>
          <div class="group">
            <label class="row stacked"><span class="row-label" data-i18n="telemetry.url"></span><input name="telemetry_url" type="url" spellcheck="false" placeholder="https://key@host/glitchtip/1" /></label>
            <label class="row"><span class="row-text"><span class="row-label" data-i18n="telemetry.errors"></span><span class="row-desc" data-i18n="telemetry.errors.hint"></span></span><input id="telemetry-errors" name="telemetry_errors" type="checkbox" role="switch" /></label>
            <label class="row"><span class="row-text"><span class="row-label" data-i18n="telemetry.extended"></span><span class="row-desc" data-i18n="telemetry.extended.hint"></span></span><input id="telemetry-extended" name="telemetry_extended" type="checkbox" role="switch" /></label>
            <div class="row"><span class="row-label" data-i18n="telemetry.install_id"></span><span id="telemetry-install-id" class="row-value mono"></span></div>
            <div class="row"><span class="row-text"><span id="telemetry-deletion-status" class="row-desc" role="status"></span></span><button id="telemetry-deletion" class="button" type="button" data-i18n="telemetry.deletion"></button></div>
            <details class="row privacy-details" id="telemetry-privacy-details">
              <summary data-i18n="telemetry.privacy"></summary>
              <div class="privacy-notice" id="telemetry-privacy"></div>
            </details>
          </div>
        </section>
        <section class="page" id="page-news" role="tabpanel" aria-labelledby="tab-news" hidden>
          <h1 class="page-title" data-i18n="nav.news"></h1>
          <div id="news-list"></div>
        </section>
        <section class="page" id="page-about" role="tabpanel" aria-labelledby="tab-about" hidden>
          <div class="about-head">
            <img class="about-icon" src="${appIcon}" alt="" width="72" height="72" />
            <div>
              <h1 class="about-name">Emendo</h1>
              <p class="about-version app-version"></p>
            </div>
          </div>
          <p class="about-tagline" data-i18n="about.tagline"></p>
          <div class="group">
            <div class="row">
              <span class="row-text"><span class="row-label" data-i18n="about.source"></span><span class="row-desc">github.com/chrispahm/emendo</span></span>
              <button class="button project-link" type="button" data-project-page="home">${ICONS.external}<span data-i18n="about.open"></span></button>
            </div>
            <div class="row">
              <span class="row-text"><span class="row-label" data-i18n="about.issues"></span><span class="row-desc" data-i18n="about.issues.hint"></span></span>
              <button class="button project-link" type="button" data-project-page="issues">${ICONS.external}<span data-i18n="about.open"></span></button>
            </div>
            <div class="row">
              <span class="row-text"><span class="row-label" data-i18n="about.releases"></span><span class="row-desc" data-i18n="about.releases.hint"></span></span>
              <button class="button project-link" type="button" data-project-page="releases">${ICONS.external}<span data-i18n="about.open"></span></button>
            </div>
          </div>
          <p class="group-caption" data-i18n="about.license"></p>
          <div class="group">
            <div class="row">
              <span class="row-text"><span class="row-label">European Union Public Licence 1.2 (EUPL-1.2)</span><span class="row-desc" data-i18n="about.license.hint"></span></span>
              <button class="button project-link" type="button" data-project-page="license">${ICONS.external}<span data-i18n="about.open"></span></button>
            </div>
          </div>
          <p class="about-copyright">© 2026 Christoph Pahmeyer</p>
        </section>
      </form>
    </div>
    <dialog id="consent-dialog" class="consent-dialog" aria-labelledby="consent-title">
      <h2 id="consent-title" class="consent-title" data-i18n="telemetry.consent.title"></h2>
      <label class="consent-row"><span class="consent-row-text"><span class="consent-row-label" data-i18n="telemetry.errors"></span><span class="consent-row-hint" data-i18n="telemetry.errors.hint"></span></span><input id="consent-errors" type="checkbox" role="switch" /></label>
      <label class="consent-row"><span class="consent-row-text"><span class="consent-row-label" data-i18n="telemetry.extended"></span><span class="consent-row-hint" data-i18n="telemetry.extended.hint"></span></span><input id="consent-extended" type="checkbox" role="switch" /></label>
      <button id="consent-privacy-toggle" class="consent-privacy-toggle" type="button" aria-expanded="false" data-i18n="telemetry.privacy"></button>
      <div id="consent-privacy" class="privacy-notice" hidden></div>
      <div class="consent-buttons">
        <button id="consent-later" class="button" type="button" data-i18n="telemetry.consent.later"></button>
        <button id="consent-save" class="button primary" type="button" data-i18n="telemetry.consent.save"></button>
      </div>
    </dialog>
  `;

  const form = document.querySelector("#config-form");
  renderProviderSelect();
  form.elements.base_url.value = state.config.base_url;
  form.elements.model.value = state.config.model;
  form.elements.api_key.value = state.config.api_key || "";
  form.elements.debounce_ms.value = state.config.debounce_ms;
  form.elements.temperature.value = state.config.temperature;
  form.elements.compose_context.value = state.config.compose_context ?? "";
  form.elements.languagetool_enabled.checked = Boolean(state.config.languagetool_enabled);
  form.elements.start_at_login.checked = state.config.start_at_login !== false;
  form.elements.languagetool_url.value = state.config.languagetool_url || "";
  // The telemetry URL shows the saved one, or the preset's while nothing was saved.
  form.elements.telemetry_url.value = state.config.telemetry_url ?? state.telemetry?.url ?? "";
  form.elements.telemetry_errors.checked = Boolean(state.config.telemetry_errors);
  form.elements.telemetry_extended.checked = Boolean(state.config.telemetry_extended);
  document.querySelector("#telemetry-install-id").textContent = state.telemetry?.install_id ?? "";
  renderVersion();
  renderTextLanguages();
  renderDictionary();
  renderWrongSuggestions();
  renderCategories(state.config.categories || []);
  renderModes(state.config.rewrite_modes || []);
  form.querySelector("#add-mode").addEventListener("click", () => {
    addRow(document.querySelector("#mode-list"), modeRow({ id: "", name: "", prompt: "", enabled: true }, { expanded: true }));
    renderDefaultAction();
  });
  // The default action lists the modes as named and switched on right now.
  wireList(form.querySelector("#mode-list"), renderDefaultAction);
  form.querySelector("#add-category").addEventListener("click", () => {
    addRow(document.querySelector("#category-list"), categoryRow({ id: "", name: "", color: "#2f9e75", prompt: "", enabled: true }, { expanded: true }));
  });
  wireList(form.querySelector("#category-list"));
  form.querySelector("#wrong-list").addEventListener("click", (event) => {
    const button = event.target.closest("button");
    if (!button) return;
    const fail = (error) => {
      console.warn("[emendo] changing what Emendo learned failed", error);
      reportFailure("wrong-list", error);
    };
    if (button.classList.contains("remove-wrong")) {
      const entry = (state.config.wrong_suggestions || [])[Number(button.dataset.index)];
      if (entry) invoke("unmark_wrong", { sentence: entry.sentence, start: entry.start, end: entry.end, replacement: entry.replacement }).catch(fail);
    } else if (button.classList.contains("clear-wrong")) {
      invoke("clear_wrong").catch(fail);
    } else if (button.classList.contains("rule-toggle")) {
      invoke("set_rule_disabled", { rule: button.dataset.rule, disabled: button.dataset.disable === "true" }).catch(fail);
    }
  });
  form.querySelector("#excluded-list").addEventListener("click", (event) => {
    const button = event.target.closest(".remove-excluded");
    if (!button) return;
    state.config.excluded_apps = (state.config.excluded_apps || []).filter((app) => app.bundle_id !== button.dataset.id);
    renderExcludedApps();
    scheduleSave();
  });
  // Runs before the form's change listener below, so the save carries the new URL.
  form.elements.provider.addEventListener("change", () => {
    form.elements.base_url.value = baseUrlFor(form.elements.provider.value, form.elements.base_url.value);
    showFieldError("base_url", null);
    form.elements.model.value = "";
    renderProviderHints();
    void refreshModels();
  });
  for (const name of ["base_url", "api_key"]) form.elements[name].addEventListener("change", () => void refreshModels());
  form.elements.model.addEventListener("change", () => void refreshComposeBudget());
  form.elements.compose_context.addEventListener("input", renderComposeHint);
  renderProviderHints();
  void refreshModels();
  // Auto-save: switches, menus and colours on change; text fields when they
  // lose focus or on Enter (both fire "change").
  form.addEventListener("change", (event) => {
    if (event.target.id === "language-select") return;
    scheduleSave();
  });
  form.addEventListener("input", (event) => {
    dirty = true;
    const error = form.querySelector(`.field-error[data-for="${event.target.name}"]`);
    if (error && !error.hidden) showFieldError(event.target.name, validateField(event.target.name, event.target.value));
  });
  form.addEventListener("submit", (event) => {
    event.preventDefault();
    scheduleSave();
  });
  // Closing or leaving the window while a field still has focus: keep the edit.
  const flush = () => {
    if (dirty) scheduleSave();
  };
  window.addEventListener("blur", flush);
  window.addEventListener("beforeunload", flush);
  document.addEventListener("visibilitychange", () => {
    if (document.hidden) flush();
  });
  const nav = document.querySelector(".sidebar");
  nav.addEventListener("click", (event) => {
    const item = event.target.closest(".nav-item");
    if (item) showPage(item.dataset.page);
  });
  nav.addEventListener("keydown", (event) => {
    if (event.key !== "ArrowDown" && event.key !== "ArrowUp") return;
    if (!event.target.closest(".nav-item")) return;
    event.preventDefault();
    const index = NAV_PAGES.findIndex(({ id }) => id === currentPage);
    const next = NAV_PAGES[(index + (event.key === "ArrowDown" ? 1 : NAV_PAGES.length - 1)) % NAV_PAGES.length].id;
    showPage(next);
    document.querySelector(`#tab-${next}`).focus();
  });
  document.querySelector("#language-select").addEventListener("change", (event) => void changeLanguage(event.target.value));
  for (const button of document.querySelectorAll(".project-link")) {
    button.addEventListener("click", () => {
      invoke("open_project_page", { page: button.dataset.projectPage }).catch((error) => console.warn("[emendo] opening the page failed", error));
    });
  }
  // The last language stays ticked: LanguageTool needs one to check in.
  form.querySelector("#text-languages").addEventListener("change", (event) => {
    if (!form.querySelector('input[name="text_languages"]:checked')) event.target.checked = true;
  });
  document.querySelector("#permission-button").addEventListener("click", () => invoke("open_accessibility_settings"));
  document.querySelector("#test-overlay-button").addEventListener("click", testOverlay);
  // Telemetry: the switches follow the shown URL; the first edit of the URL
  // makes its value the saved one from now on.
  const telemetryUrlField = form.elements.telemetry_url;
  telemetryUrlField.addEventListener("input", () => {
    urlEdited = true;
    updateTelemetryControls();
  });
  const deletionButton = document.querySelector("#telemetry-deletion");
  deletionButton.addEventListener("click", () => void requestDeletion(deletionButton));
  renderPrivacyNotice(document.getElementById("telemetry-privacy"));
  wireConsentDialog();
  updateTelemetryControls();
  wireShortcuts(document.querySelector("#shortcut-list"));
  void loadShortcuts();
  void invoke("get_process_path").then((path) => {
    state.processPath = path;
    updateProcessPath();
  });
  let page = "general";
  try {
    page = sessionStorage.getItem(PAGE_KEY) || page;
  } catch {}
  showPage(NAV_PAGES.some(({ id }) => id === page) ? page : "general");
  translateSettings();
  maybeShowConsent();
}

let currentPage = "general";

/** Shows one page. Pages are only hidden, never re-rendered, so edits and open editors stay. */
function showPage(id) {
  currentPage = id;
  for (const item of document.querySelectorAll(".nav-item")) {
    const selected = item.dataset.page === id;
    item.setAttribute("aria-selected", String(selected));
    item.tabIndex = selected ? 0 : -1;
  }
  for (const page of document.querySelectorAll(".page")) page.hidden = page.id !== `page-${id}`;
  try {
    sessionStorage.setItem(PAGE_KEY, id);
  } catch {}
}

/** The privacy notice, one escaped paragraph per part. */
function renderPrivacyNotice(root) {
  if (!root) return;
  root.replaceChildren();
  for (const paragraph of t("telemetry.privacy.body").split("\n\n")) {
    const p = document.createElement("p");
    p.textContent = paragraph;
    root.appendChild(p);
  }
}

/** Disables what a missing server would leave useless: the switches and the erasure request. */
function updateTelemetryControls() {
  const form = document.querySelector("#config-form");
  if (!form) return;
  const hasUrl = form.elements.telemetry_url.value.trim() !== "";
  form.elements.telemetry_errors.disabled = !hasUrl;
  form.elements.telemetry_extended.disabled = !hasUrl;
  const button = document.getElementById("telemetry-deletion");
  if (button) button.disabled = !hasUrl;
}

/** The one-click erasure request: the status line says what happened. */
async function requestDeletion(button) {
  const status = document.getElementById("telemetry-deletion-status");
  button.disabled = true;
  try {
    await invoke("request_deletion");
    status.textContent = t("telemetry.deletion.sent");
  } catch (error) {
    status.textContent = String(error);
  } finally {
    updateTelemetryControls();
  }
}

function wireConsentDialog() {
  const dialog = document.getElementById("consent-dialog");
  if (!dialog) return;
  const privacy = document.getElementById("consent-privacy");
  const toggle = document.getElementById("consent-privacy-toggle");
  toggle.addEventListener("click", () => {
    privacy.hidden = !privacy.hidden;
    toggle.setAttribute("aria-expanded", String(!privacy.hidden));
  });
  document.getElementById("consent-save").addEventListener("click", () => {
    const form = document.querySelector("#config-form");
    form.elements.telemetry_errors.checked = document.getElementById("consent-errors").checked;
    form.elements.telemetry_extended.checked = document.getElementById("consent-extended").checked;
    consentAnswered = true;
    dialog.close();
    updateTelemetryControls();
    void scheduleSave();
  });
  document.getElementById("consent-later").addEventListener("click", () => {
    consentAnswered = true;
    dialog.close();
    void scheduleSave();
  });
}

/** Opens the consent dialog with unticked switches and a fresh privacy notice. */
function openConsent() {
  const dialog = document.getElementById("consent-dialog");
  const switches = dialog.querySelectorAll("input[role=switch]");
  const hasUrl = document.querySelector("#config-form")?.elements.telemetry_url.value.trim() !== "";
  for (const switchInput of switches) {
    switchInput.checked = false;
    switchInput.disabled = !hasUrl;
  }
  const privacy = document.getElementById("consent-privacy");
  privacy.hidden = true;
  const toggle = document.getElementById("consent-privacy-toggle");
  toggle.setAttribute("aria-expanded", "false");
  renderPrivacyNotice(privacy);
  renderPrivacyNotice(document.getElementById("telemetry-privacy"));
  dialog.showModal();
}

/** Asks on a first run with an effective URL, or via ?consent=1 in the browser mock. */
function maybeShowConsent() {
  const forced = new URLSearchParams(location.search).get("consent") === "1";
  if (forced || (state.telemetry?.url && !state.config.telemetry_asked)) {
    openConsent();
  }
}

/** Puts the settings window into the current language, keeping what the user typed. */
function translateSettings() {
  translate(app);
  document.querySelectorAll(".list-row").forEach(updateSummary);
  renderLanguageSelect();
  renderTextLanguages();
  renderVersionLabels();
  renderNews();
  renderProviderSelect();
  renderProviderHints();
  renderComposeHint();
  renderDefaultAction();
  renderExcludedApps();
  renderShortcuts();
  updateProcessPath();
  updatePermissionUI();
  updateDiagnosticsUI();
  setSaveStatus(...(state.saveStatus || [null]));
  for (const node of document.querySelectorAll(".field-error:not([hidden])")) showFieldError(node.dataset.for, JSON.parse(node.dataset.error));
  renderPrivacyNotice(document.getElementById("telemetry-privacy"));
  renderPrivacyNotice(document.getElementById("consent-privacy"));
  updateTelemetryControls();
}

/** The provider menu, keeping the choice shown. */
function renderProviderSelect() {
  const select = document.querySelector("#provider-select");
  if (!select) return;
  const chosen = select.value || providerFor(state.config.provider).id;
  select.innerHTML = PROVIDERS.map(({ id, name }) => `<option value="${id}">${escapeHtml(name || t(`backend.provider.${id}`))}</option>`).join("");
  select.value = chosen;
}

/** What the server last listed under /models: null while unknown, else { models } or { error }. */
let modelList = null;

/** Hints under the model and API key fields and the note below them, for the chosen provider. */
function renderProviderHints() {
  const form = document.querySelector("#config-form");
  if (!form) return;
  const provider = providerFor(form.elements.provider.value);
  const hint = [t(provider.modelRequired ? "backend.model.required" : "backend.model.hint")];
  if (modelList?.models) hint.push(t("backend.model.found", { count: modelList.models.length }));
  if (modelList?.error) hint.push(t("backend.model.unavailable"));
  document.querySelector("#model-hint").textContent = hint.join(" · ");
  document.querySelector("#model-hint").title = modelList?.error || "";
  form.elements.model.placeholder = provider.modelRequired ? "" : t("backend.model.placeholder");
  document.querySelector("#api-key-hint").textContent = t(provider.cloud ? "backend.api_key.required" : "backend.api_key.hint");
  const note = document.querySelector("#provider-note");
  const text = provider.cloud ? t("backend.cloud_note", { provider: provider.name }) : provider.id === "ollama" ? t("backend.ollama_note") : "";
  note.textContent = text;
  note.hidden = !text;
}

/** Offers the models the server in the form lists as suggestions for the model field. */
let modelRequest = 0;
async function refreshModels() {
  const form = document.querySelector("#config-form");
  if (!form) return;
  const request = ++modelRequest;
  const baseUrl = form.elements.base_url.value.trim();
  let result;
  if (validateField("base_url", baseUrl)) {
    result = null;
  } else {
    try {
      result = { models: await invoke("list_models", { provider: form.elements.provider.value, baseUrl, apiKey: form.elements.api_key.value }) };
    } catch (error) {
      result = { error: String(error) };
    }
  }
  if (request !== modelRequest) return; // a newer request replaced this one
  modelList = result;
  document.querySelector("#model-options").innerHTML = (result?.models || []).map((id) => `<option value="${escapeHtml(id)}"></option>`).join("");
  renderProviderHints();
  void refreshComposeBudget();
}

/** What "Compose" would send automatically with the server and model in the form (see preview_compose_budget). */
let composeBudget = null;
let budgetRequest = 0;
async function refreshComposeBudget() {
  const form = document.querySelector("#config-form");
  if (!form) return;
  const request = ++budgetRequest;
  const baseUrl = form.elements.base_url.value.trim();
  let result = null;
  if (!validateField("base_url", baseUrl)) {
    try {
      result = await invoke("preview_compose_budget", { provider: form.elements.provider.value, baseUrl, apiKey: form.elements.api_key.value, model: form.elements.model.value });
    } catch (error) {
      console.warn("[emendo] the compose budget is unknown", error);
    }
  }
  if (request !== budgetRequest) return;
  composeBudget = result;
  renderComposeHint();
}

/** The hint under "Context for Compose": what Automatic means for this model, or that a number is set. */
function renderComposeHint() {
  const form = document.querySelector("#config-form");
  const hint = document.querySelector("#compose-context-hint");
  if (!form || !hint) return;
  const number = (value) => value.toLocaleString(getLanguage());
  const auto = composeBudget
    ? t(composeBudget.reported ? "backend.compose_context.reported" : "backend.compose_context.assumed", { chars: number(composeBudget.chars), tokens: number(composeBudget.window) })
    : t("backend.compose_context.unknown");
  hint.textContent = form.elements.compose_context.value.trim() === "" ? auto : t("backend.compose_context.manual", { auto: composeBudget ? number(composeBudget.chars) : t("backend.compose_context.placeholder") });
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
  if (!node || !state.processPath) return;
  node.textContent = t("permission.process", { path: state.processPath });
  node.title = state.processPath;
}

/* ---------- Keyboard shortcuts ----------
   Each one is a button showing its keys; clicking it records the next key
   combination. While recording, the registered shortcuts are let go
   (pause_shortcuts), so their keys reach this window. A shortcut is saved
   on its own (set_shortcut), not with the form: it is registered first, and
   one another app already has is refused. */

// As get_shortcuts reports them: { action, shortcut, default, error }.
let shortcuts = [];
// The shortcut being recorded: { action, button }.
let recording = null;
// What to say under a shortcut, by action: { key, params, error }.
const shortcutMessages = {};

const currentOs = () => document.documentElement.dataset.os;
const keyNames = () => ({ ctrl: t("shortcut.key.ctrl"), alt: t("shortcut.key.alt"), shift: t("shortcut.key.shift"), win: t("shortcut.key.win"), space: t("shortcut.key.space") });

async function loadShortcuts() {
  try {
    shortcuts = await invoke("get_shortcuts");
  } catch (error) {
    console.warn("[emendo] loading the shortcuts failed", error);
    reportFailure("loading-shortcuts", error);
  }
  renderShortcuts();
}

function renderShortcuts() {
  for (const row of document.querySelectorAll(".shortcut-row")) {
    const { action } = row.dataset;
    const info = shortcuts.find((item) => item.action === action);
    row.hidden = !info;
    if (!info) continue;
    const button = row.querySelector(".shortcut-field");
    const isRecording = recording?.action === action;
    button.classList.toggle("recording", isRecording);
    button.classList.toggle("off", !info.shortcut.keys && !isRecording);
    if (!isRecording) button.querySelector("span").textContent = formatShortcut(info.shortcut, currentOs(), keyNames()) || t("shortcuts.off");
    row.querySelector(".shortcut-reset").hidden = isRecording || info.shortcut.keys === info.default.keys;
    const message = shortcutMessages[action] || (info.error ? { text: info.error, error: true } : isRecording ? { key: "shortcuts.recording.hint" } : null);
    const node = row.querySelector(".shortcut-message");
    node.textContent = message ? message.text ?? t(message.key) : "";
    node.classList.toggle("error", Boolean(message?.error));
    button.setAttribute("aria-invalid", String(Boolean(message?.error)));
  }
}

function startRecording(button) {
  const { action } = button.closest(".shortcut-row").dataset;
  recording = { action, button };
  delete shortcutMessages[action];
  renderShortcuts();
  button.querySelector("span").textContent = t("shortcuts.recording");
  // WebKit (the app's webview) does not focus a button on click; the key
  // presses only reach it, and focusout only ends recording, once it has focus.
  button.focus();
  void invoke("pause_shortcuts", { paused: true }).catch(() => {});
}

function stopRecording() {
  if (!recording) return;
  recording = null;
  void invoke("pause_shortcuts", { paused: false }).catch(() => {});
  renderShortcuts();
}

/** Saves `shortcut` ({ keys, key }; null: the default) for `action`, then ends recording. */
async function saveShortcut(action, shortcut) {
  try {
    shortcuts = await invoke("set_shortcut", { action, shortcut });
    delete shortcutMessages[action];
  } catch (error) {
    shortcutMessages[action] = { text: String(error), error: true };
  }
  stopRecording();
}

function wireShortcuts(list) {
  list.addEventListener("click", (event) => {
    const reset = event.target.closest(".shortcut-reset");
    if (reset) {
      void saveShortcut(reset.closest(".shortcut-row").dataset.action, null);
      return;
    }
    const button = event.target.closest(".shortcut-field");
    if (button && !recording) startRecording(button);
  });
  list.addEventListener("focusout", (event) => {
    if (recording && event.target === recording.button) stopRecording();
  });
  // Leaving the window keeps the button focused: end recording, or every
  // shortcut would stay paused.
  window.addEventListener("blur", () => stopRecording());
  list.addEventListener("keydown", (event) => {
    if (!recording || event.target !== recording.button) return;
    const plain = !event.ctrlKey && !event.altKey && !event.metaKey && !event.shiftKey;
    // Tab still moves on (and ends recording).
    if (event.key === "Tab" && !event.ctrlKey && !event.altKey && !event.metaKey) return;
    event.preventDefault();
    event.stopPropagation();
    const { action, button } = recording;
    if (event.key === "Escape" && plain) return stopRecording();
    if ((event.key === "Backspace" || event.key === "Delete") && plain) return void saveShortcut(action, { keys: "", key: "" });
    const result = recordShortcut(event, currentOs());
    const label = button.querySelector("span");
    if (!result) {
      label.textContent = `${heldModifiers(event, currentOs(), keyNames())}…`;
    } else if (result.error) {
      shortcutMessages[action] = { key: result.error, error: true };
      renderShortcuts();
      label.textContent = t("shortcuts.recording");
    } else {
      void saveShortcut(action, result);
    }
  });
  list.addEventListener("keyup", (event) => {
    if (!recording || event.target !== recording.button) return;
    const held = heldModifiers(event, currentOs(), keyNames());
    recording.button.querySelector("span").textContent = held ? `${held}…` : t("shortcuts.recording");
  });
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
  badge.className = `pill ${state.accessibility ? "success" : "warning"}`;
  copy.textContent = t(state.accessibility ? "permission.granted" : "permission.missing");
  document.querySelector("#permission-action").hidden = state.accessibility;
  document.querySelector(".nav-alert").hidden = state.accessibility;
}

/**
 * One category or rewrite mode in its list: a summary line (colour dot,
 * name, prompt preview, switch) that opens an editor below it. Ids, names
 * and classes stay as readList expects them.
 */
function listRow(kind, item, { expanded = false } = {}) {
  const prefix = kind === "category" ? "category" : "mode";
  const dot = kind === "category" ? `<span class="dot" style="--dot:${escapeHtml(item.color)}"></span>` : "";
  const color = kind === "category"
    ? `<label class="editor-field color"><span data-i18n="category.color"></span><input name="category-color" type="color" value="${escapeHtml(item.color)}" /></label>`
    : "";
  return `
    <div class="list-row category-row" data-id="${escapeHtml(item.id)}">
      <div class="list-summary">
        <button class="list-toggle" type="button" aria-expanded="${expanded}">
          ${dot}
          <span class="list-text"><span class="list-name"></span><span class="list-preview"></span></span>
          <span class="chevron">${ICONS.chevron}</span>
        </button>
        <input name="${prefix}-enabled" type="checkbox" role="switch" ${item.enabled ? "checked" : ""} data-i18n-aria-label="${prefix}.enabled" />
      </div>
      <div class="list-editor"${expanded ? "" : " hidden"}>
        <label class="editor-field"><span data-i18n="${prefix}.name"></span><input name="${prefix}-name" type="text" value="${escapeHtml(item.name)}" data-i18n-placeholder="${prefix}.name.placeholder" /></label>
        ${color}
        <label class="editor-field"><span data-i18n="${prefix}.prompt"></span><textarea name="${prefix}-prompt" rows="3" data-i18n-placeholder="${prefix}.prompt.placeholder">${escapeHtml(item.prompt)}</textarea></label>
        <p class="field-error" hidden></p>
        <button class="remove remove-${prefix}${kind === "mode" ? " remove-category" : ""}" type="button" data-i18n="${prefix}.remove"></button>
      </div>
    </div>`;
}

const categoryRow = (category, options) => listRow("category", category, options);
const modeRow = (mode, options) => listRow("mode", mode, options);

/** Fills a row's summary line from its editor, as the user types. */
function updateSummary(row) {
  const kind = row.querySelector("[name=category-name]") ? "category" : "mode";
  const name = row.querySelector(`[name=${kind}-name]`).value.trim();
  const nameNode = row.querySelector(".list-name");
  nameNode.textContent = name || t(`${kind}.name.placeholder`);
  nameNode.classList.toggle("placeholder", !name);
  row.querySelector(".list-preview").textContent = row.querySelector(`[name=${kind}-prompt]`).value.trim();
  const color = row.querySelector("[name=category-color]");
  if (color) row.querySelector(".dot").style.setProperty("--dot", color.value);
}

/** Opens or closes a row's editor. */
function toggleRow(row, expanded = row.querySelector(".list-editor").hidden) {
  row.querySelector(".list-editor").hidden = !expanded;
  row.querySelector(".list-toggle").setAttribute("aria-expanded", String(expanded));
}

/** Appends a new, open row with its name field focused. */
function addRow(list, html) {
  list.insertAdjacentHTML("beforeend", html);
  const row = list.lastElementChild;
  translate(row);
  updateSummary(row);
  row.querySelector("input[type=text]").focus();
}

/** Clicks, typing and removal inside a category or mode list. */
function wireList(list, onChange = () => {}) {
  list.addEventListener("click", (event) => {
    const row = event.target.closest(".list-row");
    if (!row) return;
    if (event.target.closest(".list-toggle")) toggleRow(row);
    if (event.target.closest(".remove")) {
      row.remove();
      onChange();
      scheduleSave();
    }
  });
  list.addEventListener("input", (event) => {
    const row = event.target.closest(".list-row");
    if (row) updateSummary(row);
    onChange();
  });
}

function renderModes(modes) {
  const list = document.querySelector("#mode-list");
  list.innerHTML = modes.map((mode) => modeRow(mode)).join("");
  translate(list);
  list.querySelectorAll(".list-row").forEach(updateSummary);
  renderDefaultAction();
}

export function renderExcludedApps() {
  const list = document.querySelector("#excluded-list");
  if (!list) return;
  const apps = state.config.excluded_apps || [];
  list.innerHTML = apps.length
    ? apps.map((app) => `
        <div class="row">
          <span class="row-text"><span class="row-label">${escapeHtml(app.name)}</span><span class="row-desc mono">${escapeHtml(app.bundle_id)}</span></span>
          <button class="button remove-excluded" type="button" data-id="${escapeHtml(app.bundle_id)}" aria-label="${escapeHtml(t("excluded.remove", { app: app.name }))}">${escapeHtml(t("excluded.enable"))}</button>
        </div>`).join("")
    : `<div class="row"><span class="row-desc">${escapeHtml(t("excluded.none"))}</span></div>`;
}

/**
 * "Als falsch markiert": what Emendo learned from the cards, newest first,
 * each removable; LanguageTool rules marked often enough, offered for
 * turning off; and the rules turned off. The commands change the settings
 * file, and `config-changed` renders this again.
 */
export function renderWrongSuggestions() {
  const list = document.querySelector("#wrong-list");
  if (!list) return;
  const entries = state.config.wrong_suggestions || [];
  const disabled = state.config.disabled_rules || [];
  const rule = (name, text, label, disable) => `
    <div class="row">
      <span class="row-text"><span class="row-label">${escapeHtml(text)}</span></span>
      <button class="button rule-toggle" type="button" data-rule="${escapeHtml(name)}" data-disable="${disable}">${escapeHtml(label)}</button>
    </div>`;
  const offers = ruleOffers(entries, disabled).map(({ rule: name, count }) => rule(name, t("wrong.rule_offer", { rule: name, count }), t("wrong.rule_disable"), true));
  const off = disabled.map((name) => rule(name, t("wrong.rule_off", { rule: name }), t("wrong.rule_enable"), false));
  const rows = entries
    .map((entry, index) => ({ entry, index }))
    .reverse()
    .map(({ entry, index }) => {
      const sentence = entry.sentence.length > 60 ? `${entry.sentence.slice(0, 60)}…` : entry.sentence;
      const date = entry.at ? new Date(entry.at).toLocaleDateString() : "";
      const detail = [entry.reason ? t(`overlay.reason.${entry.reason}`) : null, `„${sentence}“`, date].filter(Boolean).join(" · ");
      return `
        <div class="row">
          <span class="row-text"><span class="row-label">${escapeHtml(entry.original)} → ${escapeHtml(entry.replacement)}</span><span class="row-desc">${escapeHtml(detail)}</span></span>
          <button class="button remove-wrong" type="button" data-index="${index}" aria-label="${escapeHtml(t("wrong.remove_label", { original: entry.original }))}">${escapeHtml(t("wrong.remove"))}</button>
        </div>`;
    });
  const clear = entries.length ? `<div class="row"><span class="row-text"></span><button class="button clear-wrong" type="button">${escapeHtml(t("wrong.clear"))}</button></div>` : "";
  list.innerHTML = [...offers, ...off, ...rows].join("") + clear || `<div class="row"><span class="row-desc">${escapeHtml(t("wrong.none"))}</span></div>`;
}

/** Whether the user is working in this field right now (its window has the focus too). */
export const isEditing = (field) => document.hasFocus() && document.activeElement === field;

// Words added from a card while the user was typing in the dictionary: kept
// out of the field (not under their cursor) and merged into the next save.
let addedWords = [];

export function renderDictionary() {
  const field = document.querySelector("#config-form")?.elements.dictionary;
  if (field && !isEditing(field)) field.value = (state.config.dictionary || []).join("\n");
}

/** The dictionary changed elsewhere (a card): show it, or keep the new words for the next save. */
export function noteDictionary(added) {
  const field = document.querySelector("#config-form")?.elements.dictionary;
  if (field && isEditing(field)) addedWords = mergeWords(addedWords, added);
  else renderDictionary();
}

function renderCategories(categories) {
  const list = document.querySelector("#category-list");
  list.innerHTML = categories.map((category) => categoryRow(category)).join("");
  translate(list);
  list.querySelectorAll(".list-row").forEach(updateSummary);
}

/**
 * Categories or rewrite modes as the list shows them, ready to save (see
 * listForSave). New rows that got an id keep it; rows being emptied say why.
 */
function readList(form, kind) {
  const list = form.querySelector(kind === "category" ? "#category-list" : "#mode-list");
  const rows = [...list.querySelectorAll(".list-row")];
  const read = (row) => ({
    id: row.dataset.id,
    name: row.querySelector(`[name=${kind}-name]`).value,
    ...(kind === "category" ? { color: row.querySelector("[name=category-color]").value } : {}),
    prompt: row.querySelector(`[name=${kind}-prompt]`).value,
    enabled: row.querySelector(`[name=${kind}-enabled]`).checked,
  });
  const saved = (kind === "category" ? state.config.categories : state.config.rewrite_modes) || [];
  const result = listForSave(rows.map(read), saved, kind === "category" ? { requireEnabled: true } : { reserved: [IMPROVE] });
  for (const [index, id] of result.assigned) rows[index].dataset.id = id;
  for (const row of rows) {
    const error = row.querySelector(".field-error");
    error.hidden = !result.incomplete.includes(row.dataset.id);
    error.textContent = error.hidden ? "" : t("validation.incomplete");
  }
  const listError = list.parentElement.querySelector(`.field-error[data-for="${kind}-list"]`);
  if (listError) {
    listError.hidden = !result.noneEnabled;
    listError.textContent = result.noneEnabled ? t("error.no_category") : "";
  }
  if (result.noneEnabled) {
    // The last switch cannot go off: show the saved state again.
    for (const row of rows) {
      const item = result.items.find((other) => other.id === row.dataset.id);
      if (item) row.querySelector(`[name=${kind}-enabled]`).checked = item.enabled;
    }
  }
  return result.items;
}

const saveQueue = createSaveQueue((config) => invoke("save_config", { config }));
// The form has edits that no save has read yet.
let dirty = false;
let savedTimer = null;

function showFieldError(name, error) {
  const node = document.querySelector(`.field-error[data-for="${name}"]`);
  if (!node) return;
  node.hidden = !error;
  node.textContent = error ? t(error.key, error.params) : "";
  node.dataset.error = JSON.stringify(error);
  document.querySelector(`#config-form [name="${name}"]`)?.setAttribute("aria-invalid", String(Boolean(error)));
}

/**
 * The configuration as the form shows it. A field that does not validate
 * keeps its saved value (and shows why), so the other fields still save.
 */
function readConfig(form) {
  const field = (name) => {
    const value = form.elements[name].value;
    const error = validateField(name, value);
    showFieldError(name, error);
    return error ? state.config[name] : value.trim();
  };
  const languagetoolUrl = field("languagetool_url") || "";
  let languagetoolEnabled = form.elements.languagetool_enabled.checked;
  if (languagetoolEnabled && !languagetoolUrl) {
    // Switched on without a server: ask for one before saving the switch.
    showFieldError("languagetool_url", { key: "validation.url" });
    languagetoolEnabled = Boolean(state.config.languagetool_enabled);
  }
  return {
    provider: form.elements.provider.value,
    base_url: field("base_url"),
    model: form.elements.model.value.trim(),
    api_key: form.elements.api_key.value,
    debounce_ms: Number(field("debounce_ms")),
    temperature: Number(field("temperature")),
    // Empty follows the model's context window.
    compose_context: (() => {
      const value = field("compose_context");
      return value === "" || value == null ? null : Number(value);
    })(),
    languagetool_enabled: languagetoolEnabled,
    languagetool_url: languagetoolUrl,
    text_languages: readTextLanguages(form),
    start_at_login: form.elements.start_at_login.checked,
    dictionary: mergeWords(form.elements.dictionary.value.split("\n"), addedWords),
    categories: readList(form, "category"),
    rewrite_modes: readList(form, "mode"),
    default_action: document.querySelector("#default-action").value || IMPROVE,
    // Chosen in the rewrite card.
    translate_language: state.config.translate_language || "",
    // Managed in the Apps list and from the menu bar, not by form fields.
    excluded_apps: state.config.excluded_apps || [],
    // Switched right away by its own menu.
    language: state.language.setting,
    // Telemetry: the URL is saved as-is once edited (even empty); untouched
    // means the saved value — null: the preset's applies at every start.
    telemetry_url: telemetryUrlToSave(urlEdited, form.elements.telemetry_url.value, state.config.telemetry_url ?? null),
    telemetry_errors: form.elements.telemetry_errors.checked,
    telemetry_extended: form.elements.telemetry_extended.checked,
    telemetry_asked: Boolean(state.config.telemetry_asked) || consentAnswered,
  };
}

/** Saves the whole form now; saves run one at a time (see createSaveQueue). */
export async function scheduleSave() {
  const form = document.querySelector("#config-form");
  if (!form) return;
  dirty = false;
  const config = readConfig(form);
  try {
    const saved = await saveQueue.push(config);
    state.config = saved;
    // The extended switch saved with the form creates or drops the tracker.
    syncOutcomeTracker();
    addedWords = addedWords.filter((word) => !(saved.dictionary || []).includes(word));
    renderDictionary();
    // New modes got their ids: offer them as the default action.
    renderDefaultAction();
    checker.setDictionary(saved.dictionary || []);
    checker.setLocalRules({ categories: saved.categories, disabledRules: saved.disabled_rules, textLanguages: saved.text_languages });
    const before = state.fingerprints;
    await refreshFingerprint();
    // Results of the old prompts no longer apply; a switch or the API key alone keeps them.
    if (needsCacheReset(before, state.fingerprints)) checker.clearCache();
    setSaveStatus("save.saved");
    clearTimeout(savedTimer);
    savedTimer = setTimeout(() => {
      if (state.saveStatus?.[0] === "save.saved") setSaveStatus(null);
    }, 2000);
  } catch (error) {
    clearTimeout(savedTimer);
    setSaveStatus("save.failed", { error });
  }
}
