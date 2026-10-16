# UI Redesign Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Replace Emendo's dark-only UI with a plain, token-based UI that follows the system's light/dark mode and accent colour: a sidebar settings window with auto-save, restyled suggestion and rewrite cards on native material.

**Architecture:** `src/main.js` is first split into per-window modules without behaviour changes. A new `styles.css` defines semantic tokens (light/dark, `html[data-os]`, `html[data-material]`), and every surface is restyled against them. Pure logic (OS detection, accent contrast, field validation, save queue, cache-reset decision) lives in `src/settings-model.js` and is unit-tested; Rust gets an appearance command/event and the native window effects.

**Tech Stack:** Vanilla JS (ES modules, Vite 7), CSS custom properties, Tauri 2.3.1 (`set_effects`), objc2 0.6, `node --test`, `cargo test`.

**Spec:** `docs/superpowers/specs/2026-10-16-ui-redesign-design.md`

## Global Constraints

- No framework, no Tailwind, no new npm or crate dependencies.
- No component CSS rule contains a literal colour; colours live only in the token blocks (`:root`, the dark media query, `[data-os]`, `[data-material]`). Category colours arrive inline as `--mark`/`--dot` from data.
- Tokens: `--window-bg --sidebar-bg --group-bg --card-bg --control-bg --hover-bg --selected-bg --text --text-secondary --text-tertiary --text-on-accent --separator --control-border --accent --accent-hover --accent-soft --success --success-soft --danger --danger-soft --warning --font --font-mono --fs-body --fs-small --fs-title --radius-control --radius-group --radius-card --focus-ring`.
- OS tokens: macOS `--font: -apple-system, system-ui`, 13px/11px, radii 6/10/12px; Windows `--font: "Segoe UI Variable Text", "Segoe UI", system-ui`, 14px/12px, radii 4/8/8px.
- Accent fallback `#2f9e75` (light) / `#5dcaa5` (dark). One primary (accent-filled) button per view at most.
- Motion ≤150 ms ease-out, opacity only for the card entrance; none under `prefers-reduced-motion: reduce`. Every interactive element has a `:focus-visible` ring in `--accent`.
- Copy is sentence case; no uppercase letter-spaced labels. Every new string exists in both `src/locales/en.json` and `src/locales/de.json` (the Rust key test enforces equal key sets).
- Card geometry stays: `CARD_WIDTH` 320, rewrite card 520 (`--card-width`), `CARD_MAX_HEIGHT` 440, `ANCHOR_GAP` 6, `SCREEN_MARGIN` 4.
- Deviation from the spec's naming, decided here: the spec's `get_accent_color` + `accent-changed` become `get_appearance` → `{ accent: string|null, nativeMaterial: bool }` + event `appearance-changed` (same payload), so the frontend also learns whether the native-material fallback is active.
- Commit after every task; messages in the repo's style (imperative sentence, no prefix).

## Review Focus

1. **Settings window hidden with an edited, still-focused field** (close button or ⌘W): the user expects the edit to be kept. → Task 5 flushes on window `blur` and `beforeunload`; browser check in Task 5.
2. **`config-changed` from the menu bar or a card while the user is typing in the dictionary textarea**: the typed text must survive. → Task 5: re-render skips a focused field; browser check in Task 5.
3. **Pale system accent (yellow, graphite) with white button text**: unreadable primary button. → Task 2: `textOnAccent(hex)` picks dark or light text; unit test.
4. **Page switch while a category prompt is being edited**: the edit must save, and the expanded editor must still be there when the user comes back. → Pages are hidden, never re-rendered (Task 5/6); browser check in Task 6.
5. **Moving the cursor from the word to the card across the gap after `WINDOW_PAD` became 0**: the card must not close. → Task 8: `HOVER_SLOP` unit test.

---

### Task 1: Split `main.js` into modules (no behaviour change)

**Files:**
- Create: `src/state.js`, `src/ui.js`, `src/settings.js`, `src/monitor.js`, `src/overlay.js`, `src/rewrite-card.js`
- Modify: `src/main.js` (becomes the router, ~40 lines)

**Interfaces:**
- Produces:
  - `state.js`: `export const state` (the object at `main.js:10-33`, unchanged), `export const app = document.querySelector("#app")`.
  - `ui.js`: `escapeHtml(value)`, `ICONS` (moved from `main.js:787`), `diagnosticError(error)`, `timestamp()`.
  - `settings.js`: `renderSettings()`, `translateSettings()`, `onLanguageChanged(code)`, `renderExcludedApps()`, `renderDictionary()`, `updatePermissionUI()`, `setDiagnostic(name, key, params)`, `updateDiagnosticsUI()`, `setSaveStatus(key, params)` and everything else from `main.js:44-458`.
  - `monitor.js`: `initMain()`, `loadLanguage()`, `checker`, `refreshFingerprint()`, `schedulePublish()` and the rest of `main.js:1204-1414`.
  - `overlay.js`: `renderOverlay()`, `initOverlay()`, `fitExpandedCard()`, `renderOverlayState()`, `overlay` (state object), and the suggestion-card code `main.js:459-780`; `renderUnderlines()` (`main.js:1454-1480`).
  - `rewrite-card.js`: `openSelectionCard`, `closeSelectionCard`, `endRewrite`, `renderRewriteCard`, `onRewriteClick`, `onRewriteChange`, `submitRevision`, `closeRevision`, `onRewritePartial` (`main.js:781-1202`).
  - `main.js`: imports `./styles.css`, `./devlog.js`; routes by `windowLabel` exactly as `main.js:1482-1489`.
- Circular imports between `overlay.js` and `rewrite-card.js` are fine in ES modules as long as no top-level code calls across them; keep it that way.

- [ ] **Step 1: Record the before-state.** With Vite running (`npm run dev` if `curl -s -o /dev/null -w "%{http_code}" http://127.0.0.1:1420/` is not 200), screenshot `?window=main`, `?window=overlay`, `?window=overlay&selection=1`, `?window=overlay&selection=1&tab=translate` in the built-in browser.
- [ ] **Step 2: Move the code** into the files above, cutting and pasting whole functions; fix imports only. Do not rename or reformat.
- [ ] **Step 3: Verify.** Run `npm test && npm run build`. Expected: tests pass, build has no warnings about missing exports. Reload the four mock URLs: no console errors (`read_console_messages`), screenshots identical to Step 1; click a tab, the replacement button and *Ignore* in the mocks.
- [ ] **Step 4: Commit** — `git commit -am "Split main.js into one module per window"` (plus `git add` of the new files).

---

### Task 2: Tokens, OS layer and accent handling in the frontend

**Files:**
- Create: `src/settings-model.js`, `src/settings-model.test.js`
- Modify: `src/styles.css` (token blocks, base, underline layer), `src/main.js`, `src/bridge.js` (mock `get_appearance`, `?os=`, `?accent=` doc comment)

**Interfaces:**
- Produces (in `settings-model.js`, pure, no DOM):
  - `detectOs(userAgent: string, override?: string|null) -> "macos"|"windows"` — override wins when it is one of the two; `"Windows"` in the UA → windows; everything else → macos.
  - `textOnAccent(hex: string) -> "#000000"|"#ffffff"` — WCAG relative luminance; returns black when black has the higher contrast ratio against `hex`.
- Produces (in `ui.js`, so every window module can import it without a cycle): `applyAppearance({ accent, nativeMaterial })` — sets `--accent` and `--text-on-accent` inline on `documentElement` when `accent` is a `#rrggbb` string, removes both otherwise; sets `documentElement.dataset.material = nativeMaterial ? "native" : "opaque"`. Called at startup with `await invoke("get_appearance")` and on `listen("appearance-changed")` in every window. `dataset.os = detectOs(navigator.userAgent, params.get("os"))` is set before the first render.

- [ ] **Step 1: Write failing tests** in `src/settings-model.test.js`:

```js
test("detectOs reads the user agent and honours the override", () => {
  assert.equal(detectOs("Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7) AppleWebKit/605.1.15"), "macos");
  assert.equal(detectOs("Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 Edg/120"), "windows");
  assert.equal(detectOs("Mozilla/5.0 (Macintosh)", "windows"), "windows");
  assert.equal(detectOs("Mozilla/5.0 (Windows NT 10.0)", "bogus"), "windows");
});

test("textOnAccent keeps text readable on light and dark accents", () => {
  assert.equal(textOnAccent("#007aff"), "#ffffff"); // macOS blue
  assert.equal(textOnAccent("#2f9e75"), "#ffffff"); // fallback green
  assert.equal(textOnAccent("#ffc600"), "#000000"); // macOS yellow
  assert.equal(textOnAccent("#8c8c8c"), "#000000"); // graphite
});
```

- [ ] **Step 2: Run** `npm test` — expected FAIL (module not found).
- [ ] **Step 3: Implement** `detectOs` and `textOnAccent` in `src/settings-model.js`.
- [ ] **Step 4: Run** `npm test` — expected PASS.
- [ ] **Step 5: Write the token layer** at the top of `src/styles.css`: light tokens on `:root`, dark in `@media (prefers-color-scheme: dark)`, OS values under `html[data-os="windows"]` (macOS values are the default), `html[data-material="native"]` sets `--sidebar-bg` and `--card-bg` to `transparent`. `--accent-hover: color-mix(in srgb, var(--accent) 85%, var(--text))`, `--accent-soft: color-mix(in srgb, var(--accent) 14%, transparent)`, `--focus-ring: 0 0 0 3px color-mix(in srgb, var(--accent) 40%, transparent)`. Base: `body { font: var(--fs-body)/1.4 var(--font); color: var(--text); background: var(--window-bg); }`, the reduced-motion block, `:focus-visible { outline: none; box-shadow: var(--focus-ring); }`. Remove the old `:root` colours, the gradient and Avenir Next. Choose concrete light/dark values so `--text`/`--text-secondary` on `--window-bg` and `--group-bg` reach ≥4.5:1 (check with the browser's contrast in the screenshot step or by computing).
- [ ] **Step 6: Underline layer** — `.handle` uses `background-color: var(--accent)` (hover `var(--accent-hover)`), chevron stroke from `--text-on-accent` (swap the data-URI chevron for an inline `::after` mask or a CSS border chevron so it can take the colour). The underline window gets the accent through the call in `main.js`; no extra code there.
- [ ] **Step 7: Mock** — `get_appearance: () => ({ accent: params.get("accent"), nativeMaterial: false })`; document `?os=windows` and `?accent=%23ffc600` in the bridge header comment.
- [ ] **Step 8: Verify** — `npm test && npm run build`; open `?window=main` in light and dark (`resize_window` colorScheme) and `&os=windows`: `getComputedStyle(document.documentElement).getPropertyValue("--fs-body")` is `13px` / `14px`. The pages still render (old component rules now look off — that is expected until Tasks 5–7).
- [ ] **Step 9: Commit** — "Add design tokens, the OS layer and accent handling".

---

### Task 3: Native appearance command and change event

**Files:**
- Modify: `src-tauri/src/platform/macos.rs`, `src-tauri/src/platform/mod.rs`, `src-tauri/src/lib.rs`

**Interfaces:**
- Produces:
  - `platform::accent_color() -> Option<(f64, f64, f64)>` — macOS: `NSColor.controlAccentColor` converted with `colorUsingColorSpace: NSColorSpace.sRGBColorSpace`, components 0–1; must run on the main thread (call via `app.run_on_main_thread` + channel, as other main-thread platform calls in `lib.rs` do). Unsupported: `None`.
  - `platform::watch_appearance(on_change: impl Fn() + Send + Sync + 'static)` — macOS: observes `NSSystemColorsDidChangeNotification` on `NSNotificationCenter.defaultCenter` with a registered `EmendoAppearanceObserver` class, same pattern as `watch_app_activation` (`macos.rs:427`). Unsupported: no-op.
  - `lib.rs`: `fn hex_color(r: f64, g: f64, b: f64) -> String` (`#rrggbb`, each channel `(c.clamp(0,1) * 255).round()`); `const NATIVE_MATERIAL: bool = true;`; `#[derive(Serialize)] #[serde(rename_all = "camelCase")] struct Appearance { accent: Option<String>, native_material: bool }`; command `get_appearance(app) -> Appearance` registered in `generate_handler!`; in `setup`, `watch_appearance` emits `appearance-changed` with a fresh `Appearance` to all windows (`app.emit`).

- [ ] **Step 1: Write the failing test** in the `lib.rs` test module:

```rust
#[test]
fn hex_color_rounds_and_clamps() {
    assert_eq!(hex_color(0.0, 0.478, 1.0), "#007aff");
    assert_eq!(hex_color(1.2, -0.1, 0.5), "#ff0080");
}
```

- [ ] **Step 2: Run** `cargo test --manifest-path src-tauri/Cargo.toml hex_color` — expected FAIL (not defined).
- [ ] **Step 3: Implement** `hex_color`, `Appearance`, `get_appearance`, the two platform functions and the `setup` wiring.
- [ ] **Step 4: Run** `cargo test --manifest-path src-tauri/Cargo.toml` — expected all PASS; `cargo check` clean.
- [ ] **Step 5: Verify in the app** — `npm run dev:app`; in the settings webview the accent is the system one (`--accent` on `<html>` in `webview.log` via a temporary `console.info`, removed before commit). Change *System Settings → Appearance → Accent colour*: the value updates without restart (`tail ~/Library/Logs/Emendo/dev.log` shows no errors).
- [ ] **Step 6: Commit** — "Read the system accent colour and follow its changes".

---

### Task 4: Settings model — validation, save queue, cache decision

**Files:**
- Modify: `src/settings-model.js`, `src/settings-model.test.js`

**Interfaces:**
- Produces:
  - `validateField(name: string, value: string) -> null | { key: string, params?: object }` — `base_url` and `languagetool_url`: must parse with `new URL` and have protocol `http:`/`https:` (`languagetool_url` may be empty) → else `{ key: "validation.url" }`; `debounce_ms`: integer 200–2000 → else `{ key: "validation.range", params: { min: 200, max: 2000 } }`; `temperature`: number 0–1 → else `{ key: "validation.range", params: { min: 0, max: 1 } }`; any other name → `null`.
  - `createSaveQueue(save: (config) => Promise<any>) -> { push(config): Promise<any> }` — at most one `save` in flight; a `push` while one runs replaces any queued config and resolves with the result of the save that carried it (or of the later one that superseded it). Rejections propagate to the matching promise.
  - `needsCacheReset(before: { prompt: string, languagetool: string }, after: same) -> boolean` — true if either fingerprint differs.

- [ ] **Step 1: Write failing tests**:

```js
test("validateField accepts good values and rejects bad ones", () => {
  assert.equal(validateField("base_url", "http://localhost:8000/v1/"), null);
  assert.deepEqual(validateField("base_url", "localhost:8000"), { key: "validation.url" });
  assert.deepEqual(validateField("base_url", "ftp://host/"), { key: "validation.url" });
  assert.equal(validateField("languagetool_url", ""), null);
  assert.deepEqual(validateField("debounce_ms", "150"), { key: "validation.range", params: { min: 200, max: 2000 } });
  assert.equal(validateField("temperature", "0.3"), null);
  assert.deepEqual(validateField("temperature", "1.5"), { key: "validation.range", params: { min: 0, max: 1 } });
  assert.equal(validateField("model", "anything"), null);
});

test("save queue runs one save at a time and drops superseded configs", async () => {
  const calls = [];
  let release;
  const save = (config) => { calls.push(config); return new Promise((r) => (release = () => r(config))); };
  const queue = createSaveQueue(save);
  const a = queue.push("a"), b = queue.push("b"), c = queue.push("c");
  assert.deepEqual(calls, ["a"]);
  release(); assert.equal(await a, "a");
  await Promise.resolve(); assert.deepEqual(calls, ["a", "c"]);
  release(); assert.equal(await b, "c"); assert.equal(await c, "c");
});

test("cache is reset only when a fingerprint changed", () => {
  const f = { prompt: "p1", languagetool: "l1" };
  assert.equal(needsCacheReset(f, { ...f }), false);
  assert.equal(needsCacheReset(f, { ...f, prompt: "p2" }), true);
  assert.equal(needsCacheReset(f, { ...f, languagetool: "l2" }), true);
});
```

- [ ] **Step 2: Run** `npm test` — expected FAIL.
- [ ] **Step 3: Implement** the three functions.
- [ ] **Step 4: Run** `npm test` — expected PASS.
- [ ] **Step 5: Commit** — "Add validation, a save queue and the cache decision for auto-save".

---

### Task 5: Settings window shell, simple pages and auto-save

**Files:**
- Modify: `src/settings.js`, `src/monitor.js` (fingerprint/cache after save), `src/styles.css` (settings section), `src/locales/en.json`, `src/locales/de.json`, `src-tauri/tauri.conf.json`, `src-tauri/src/lib.rs` (sidebar effect)

**Interfaces:**
- Consumes: `validateField`, `createSaveQueue`, `needsCacheReset` (Task 4); `applyAppearance`, `data-material` (Task 2).
- Produces (in `settings.js`, used by Task 6):
  - Markup contract: `<div class="settings"><nav class="sidebar" role="tablist">…<p class="save-status" id="save-status"></p></nav><main class="content">` with one `<section class="page" id="page-<id>" role="tabpanel" hidden>` per page; ids `general model languagetool categories rewrite apps diagnostics`. Groups: `<div class="group">` of `<div class="row">` (`.row-label` + `.row-desc` on the left, control on the right) or `<div class="row stacked">` for full-width controls; `.group-caption` above, `.group-note` below; field errors in `<p class="field-error" data-for="<name>">`.
  - `showPage(id: string)` — toggles `hidden`/`aria-selected`, never re-renders; keeps the id in `sessionStorage("emendo.page")` (wrapped in try/catch).
  - `scheduleSave()` — reads the whole config as `saveSettings` does today (minus `event`), skips fields whose `validateField` fails (keeping their previous `state.config` value and showing `.field-error`), and pushes it to the save queue. On success: `state.config = saved`; status *Gesichert* (`save.saved`) for 2 s; then `await refreshFingerprint()` and `checker.clearCache()` only if `needsCacheReset` (export `currentFingerprints()` from `monitor.js` returning `{ prompt, languagetool }`). On failure: `save.failed` stays until the next success.
- Window config (`tauri.conf.json`, `main`): `"titleBarStyle": "Overlay"`, `"hiddenTitle": true`, `"transparent": true`, `width 720`, `height 540`, `minWidth 620`, `minHeight 440`. In `setup`, when `NATIVE_MATERIAL`, `main.set_effects(EffectsBuilder::new().effect(Effect::Sidebar).state(EffectState::FollowsWindowActiveState).build())`.

- [ ] **Step 1: Locales** — add to both files (German values in parentheses): `nav.general` General (Allgemein), `nav.model` Language model (Sprachmodell), `nav.languagetool` LanguageTool, `nav.categories` Categories (Kategorien), `nav.rewrite` Rewrite (Umformulieren), `nav.apps` Apps, `nav.diagnostics` Diagnostics (Diagnose), `save.saved` Saved (Gesichert), `validation.url` Enter an http or https address. (Gib eine http- oder https-Adresse ein.), `validation.range` Enter a value from {min} to {max}. (Gib einen Wert von {min} bis {max} ein.), `excluded.enable` Turn on again (Wieder einschalten), `permission.badge.granted` → Active (Aktiv), `diagnostics.quicktest` ← the text of `guide.copy`. Remove `settings.eyebrow settings.title settings.intro interface.label backend.label guide.label guide.title guide.copy guide.type diagnostics.label save.button save.idle save.pending save.done` — first `grep -rn` each in `src-tauri/src` and `src`; keep any the native side uses. Run `cargo test --manifest-path src-tauri/Cargo.toml locale` — expected PASS.
- [ ] **Step 2: Markup** — rewrite `renderSettings()` with the sidebar (inline SVG icons added to `ICONS` in `ui.js`: `general model text tag wand apps pulse`) and the pages *Allgemein, Sprachmodell, LanguageTool, Apps, Diagnose* per the spec table (§2 "Pages and their content"). Categories and Umformulieren pages render their existing lists for now (Task 6 restyles them). Remove the hero, the guide card and the save button. A 52px `data-tauri-drag-region` strip at the top of `.settings`. Sidebar keyboard: ArrowUp/ArrowDown move between `role="tab"` buttons and call `showPage`. Red dot `.nav-alert` on *Allgemein* while `!state.accessibility` (in `updatePermissionUI`).
- [ ] **Step 3: Auto-save wiring** — listen on the settings root: `change` from inputs/selects/textareas/checkboxes → `scheduleSave()`; `input` on a field with a visible `.field-error` re-validates and clears it. Window `blur` and `beforeunload`: if `document.activeElement` is a text field whose value differs from `state.config`, call `scheduleSave()` (Review Focus 1). Excluded-app *Wieder einschalten* removes the app and saves.
- [ ] **Step 4: Focus-safe re-render** — `renderDictionary()` and the `config-changed` handler in `monitor.js` skip writing a field that is `document.activeElement` (Review Focus 2).
- [ ] **Step 5: CSS** — settings section of `styles.css`: `.settings` grid `190px 1fr`, full height; `.sidebar` background `--sidebar-bg`, nav items 28px high, `--radius-control`, selected `--selected-bg`; `.content` background `--window-bg`, padding 24px, scrolls; page title `--fs-title` weight 600; `.group` `--group-bg`, `--radius-group`, 0.5px `--separator` border, rows separated by hairlines, row padding 10px 12px; inputs/selects/textarea `--control-bg`, 0.5px `--control-border`, `--radius-control`, focus `--focus-ring`; checkboxes with `role="switch"` styled as 30×18 switches (on: `--accent`); `.button` secondary (hairline) and `.button.primary` (`--accent`/`--text-on-accent`); `.process-path` monospace, `direction: rtl; text-align: left` for a middle-style ellipsis; `.field-error` `--danger` `--fs-small`. Long names and ids ellipsize.
- [ ] **Step 6: Native window** — `tauri.conf.json` and the `set_effects` call (`use tauri::window::{Effect, EffectState, EffectsBuilder};`). Under `data-material="native"` the `html, body` of the main window are transparent; under `opaque` the sidebar paints `--sidebar-bg`.
- [ ] **Step 7: Verify in the browser** — `?window=main` and `&lang=de`, light and dark, `&os=windows`: every page renders, arrows switch pages. With `javascript_tool`: set the base URL to `localhost`, dispatch `change` → `.field-error` shows, `save_config` not called (wrap the mock to count calls); fix it → saved, status *Gesichert*. Type into the dictionary, then emit the mock `config-changed` → the typed text stays. Focus the model field, type, dispatch `window` `blur` → saved. Screenshot each page in light and dark.
- [ ] **Step 8: Verify in the app** — `npm run dev:app`: sidebar under the traffic lights with material, window drags by the top strip, toggling LanguageTool saves (re-open settings: value kept).
- [ ] **Step 9: Commit** — "Rebuild the settings window with a sidebar and auto-save".

---

### Task 6: Category and rewrite-mode lists with inline editors

**Files:**
- Modify: `src/settings.js` (`categoryRow`, `modeRow`, `renderCategories`, `renderModes`, `readCategories`, `readModes`, `renderDefaultAction`), `src/styles.css`, locales if a label is missing

**Interfaces:**
- Consumes: markup contract and `scheduleSave()` from Task 5.
- Produces: a list row `<div class="list-row" data-id>` with `.list-summary` (button, `aria-expanded`; contains dot `style="--dot:<color>"` for categories, name, one-line prompt preview, switch) and `.list-editor` (`hidden` unless expanded): name input, colour swatch (`input[type=color]` styled round, categories only), prompt textarea, *Kategorie entfernen*/*Modus entfernen* danger text button. `readCategories`/`readModes` keep their output shape; rows with an empty name are left out of the saved config.

- [ ] **Step 1: Rows** — rewrite `categoryRow`/`modeRow` to the structure above; the switch is outside the summary button (a click on it does not toggle the editor). Expanded state survives saves: `renderCategories`/`renderModes` run only on first render and when the saved list differs by ids (new id assigned) — then they restore `aria-expanded` and focus by `data-id`/field name.
- [ ] **Step 2: Add** — *+ Kategorie hinzufügen* / *+ Modus hinzufügen* below the group append an expanded row with the name input focused; it is saved by the first `change` with a non-empty name. Remove → row removed, `scheduleSave()`. *Standardaktion* select on the Umformulieren page as the first group; `renderDefaultAction()` unchanged in logic.
- [ ] **Step 3: CSS** — list rows like `.row`, chevron rotates 90° when expanded (150 ms, none under reduced motion), editor indented under the summary, swatch 22px round with `--separator` ring.
- [ ] **Step 4: Verify in the browser** — expand *Korrektheit*, edit its prompt, click *Apps* in the sidebar, click back: prompt saved (mock call count +1), editor still expanded (Review Focus 4). Add a category, type a name, blur → saved with a slug id; the row stays expanded. Toggle a switch → saved, editor not toggled. Remove a mode → disappears from *Standardaktion*. Light, dark, `de`.
- [ ] **Step 5: Commit** — "Edit categories and rewrite modes inline in lists".

---

### Task 7: Restyle the suggestion card and the rewrite card

**Files:**
- Modify: `src/overlay.js` (`categoryLabel`, `renderOverlayState` markup), `src/rewrite-card.js` (`renderRewriteCard`, `rewriteBodyHtml` markup), `src/styles.css` (card sections)

**Interfaces:**
- Consumes: tokens (Task 2). No logic changes; class names used by click handlers (`.replacement`, `.ignore`, `.add-word`, `data-action=…`) stay.

- [ ] **Step 1: Suggestion card** — per spec §3: meta line (dot with `--dot`, category name `--fs-small` `--text-secondary`, *· LanguageTool* `--text-tertiary`); change row = `<del>` original in `--text-tertiary` + `ICONS.arrow` (new 16px stroke arrow in `ui.js`) + `.replacement` button (`--success-soft`/`--success`, weight 600, hover stronger via `color-mix`); deletion-only shows `t("overlay.remove")`; `.replacement.failed` `--danger-soft`; explanation `--text-secondary` line-height 1.45; shimmer on `--hover-bg`; footer with *Ignorieren* / *Zum Wörterbuch hinzufügen* as text buttons. Suggestions separated by `--separator` hairlines. Card: `--card-bg`, `--radius-card`, 0.5px `--separator` inner border; entrance = opacity 0→1 over 120 ms (drop the `translateY` keyframes).
- [ ] **Step 2: Rewrite card** — tabs `--text-secondary`, selected `--text` + 2px `--accent` underline; remove `.rw-result` left border; diffs `del` `--danger` struck, `ins` `--success` on `--success-soft`; streaming caret `--accent`; clean state check in a `--success` circle; *Übernehmen*/*Einfügen* the only primary (`--accent`/`--text-on-accent`); *Mit KI überarbeiten*, language select: hairline secondary; icon buttons `--text-secondary` with `--hover-bg`; revise row `--control-bg` + `--control-border`, send button `--accent`.
- [ ] **Step 3: Verify in the browser** — all overlay mock URLs (`?window=overlay`, `&anchor=1`, `&anchor=2`, `&dir=up`, `&selection=1`, `&tab=translate`, `&checking=1`) in light and dark, `en`/`de`, plus `&accent=%23ffc600`: primary button text dark (Review Focus 3). Click replacement, *Ignore*, each tab, revise → send, copy: no console errors. `grep -nE "#[0-9a-fA-F]{3,8}|rgba?\(" src/styles.css` shows hits only inside token blocks.
- [ ] **Step 4: Commit** — "Restyle the suggestion and rewrite cards on the design tokens".

---

### Task 8: Native material and shadow for the cards

**Files:**
- Modify: `src-tauri/src/lib.rs` (`WINDOW_PAD`, `HOVER_SLOP`, hover tracker, `set_overlay_expanded`, `setup`, tests), `src-tauri/src/platform/macos.rs` + `mod.rs` (`set_window_shadow`), `src-tauri/tauri.conf.json` (overlay `shadow`), `src/styles.css` (`--pad`, card under `data-material`)

**Interfaces:**
- Consumes: `NATIVE_MATERIAL`, `get_appearance` (Task 3); `data-material` (Task 2).
- Produces:
  - `const WINDOW_PAD: f64 = if NATIVE_MATERIAL { 0.0 } else { 10.0 };` and `const HOVER_SLOP: f64 = 10.0;` used in the hover tracker instead of `WINDOW_PAD` (`lib.rs:573`).
  - `platform::set_window_shadow(ns_window: *mut c_void)` — `setHasShadow: true` then `invalidateShadow`; main thread; unsupported no-op. Called after every resize in `set_overlay_expanded`.
  - In `setup`, when `NATIVE_MATERIAL`: overlay `set_effects(EffectsBuilder::new().effect(Effect::Popover).state(EffectState::Active).radius(12.0).build())`.
  - CSS: `--pad: 0px` under `html[data-material="native"]`, `10px` otherwise; under `opaque` the card keeps `--card-bg` opaque and gets a CSS shadow (token `--card-shadow`, in the token blocks).

- [ ] **Step 1: Write the failing test** (add to the `lib.rs` tests; update the existing `anchored_frame` tests to use the constants rather than literals):

```rust
#[test]
fn hover_slop_bridges_the_gap_between_word_and_card() {
    let word = Rect { x: 100.0, y: 100.0, width: 40.0, height: 16.0 };
    let card = anchored_frame(&word, CARD_WIDTH, 150.0, &SCREEN).window;
    // A point in the gap below the word, above the card.
    let in_gap = (110.0, word.bottom() + ANCHOR_GAP / 2.0);
    assert!(contains(&card, in_gap.0, in_gap.1, HOVER_SLOP));
    assert!(!contains(&card, in_gap.0, card.y - HOVER_SLOP - 1.0, HOVER_SLOP));
}
```

- [ ] **Step 2: Run** `cargo test --manifest-path src-tauri/Cargo.toml hover_slop` — expected FAIL (`HOVER_SLOP` not defined).
- [ ] **Step 3: Implement** the constants, the tracker change, `set_window_shadow`, the effect in `setup`, the CSS.
- [ ] **Step 4: Run** `cargo test --manifest-path src-tauri/Cargo.toml` — expected all PASS.
- [ ] **Step 5: Verify in the app** — `npm run dev:app`; in TextEdit and Mail, light and dark: hover an underline → card on material with native shadow and rounded corners, below the word and (near the screen bottom) above it; moving to the card keeps it open; selection → rewrite card resizes between tabs without shadow artefacts. Screenshot each (`mcp__computer-use__*` or `screencapture`).
- [ ] **Step 6: Decide the fallback** — if the shadow is missing, clipped, or flickers on resize, set `NATIVE_MATERIAL = false`, re-run Step 4–5 and note the reason in the commit message.
- [ ] **Step 7: Commit** — "Put the cards on native material with the window shadow".

---

### Task 9: README and final verification

**Files:**
- Modify: `README.md` (sections *Iterating on the overlay in a browser*, *Overlay behaviour*, *Languages* where the settings layout or `WINDOW_PAD` is described)

- [ ] **Step 1: README** — document `?os=windows`, `?accent=`, the sidebar settings with auto-save, `get_appearance`/`appearance-changed`, `NATIVE_MATERIAL`/`HOVER_SLOP`, and `src/settings-model.js` in the validation list.
- [ ] **Step 2: Run the spec's validation list** — `npm test`, `npm run build`, `cargo check --manifest-path src-tauri/Cargo.toml`, `cargo test --manifest-path src-tauri/Cargo.toml`. Expected: all pass.
- [ ] **Step 3: Acceptance pass** — spec §6 end to end in the real app, including changing the macOS accent colour with the settings and a card open, and switching the UI language with an expanded category editor.
- [ ] **Step 4: Commit** — "Document the redesigned UI".
