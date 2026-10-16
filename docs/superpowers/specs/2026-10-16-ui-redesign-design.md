# UI redesign

**Status:** approved design, ready for an implementation plan
**Date:** 2026-10-16

## Goal

Replace the current UI (dark-only, gradient background, hero text, uppercase eyebrows, hand-picked hex colours everywhere) with a plain, modern UI that

- follows the OS colour scheme (light/dark) by default,
- feels native on macOS now and on Windows later, without a second design,
- keeps every existing behaviour of the floating cards (geometry, hover, non-activating panel, apply/ignore, rewrite modes).

The menu-bar icon stays as it is. The underline colours stay the categories' colours.

## Decisions

| Topic | Decision |
|---|---|
| Settings structure | Sidebar with pages, grouped form rows (like macOS System Settings / Windows 11 Settings) |
| Cross-platform | One shared design; a thin per-OS token layer (`html[data-os]`) swaps font, sizes, radii |
| Accent | System accent colour, read natively; Emendo green as fallback |
| Card material | Native translucent material via Tauri `set_effects` (macOS `Popover`, later Windows `Acrylic`) |
| Debug panel | Own sidebar page *Diagnose* |
| Saving | Auto-save; the *Save settings* button goes away |
| Tech | Vanilla JS + CSS custom properties, no framework, no Tailwind; `main.js` is split into modules |

## 1. Visual system (`src/styles.css`)

The stylesheet is rewritten around semantic tokens. No component rule uses a literal colour; only the token blocks do.

**Token groups** (all on `:root`):

- Surfaces: `--window-bg`, `--sidebar-bg` (transparent where a native material is behind it), `--group-bg`, `--card-bg` (transparent over material), `--control-bg`, `--hover-bg`, `--selected-bg`
- Text: `--text`, `--text-secondary`, `--text-tertiary`, `--text-on-accent`
- Lines: `--separator`, `--control-border`
- Roles: `--accent` (+ `--accent-hover`, `--accent-soft` as a `color-mix` wash), `--success`, `--success-soft`, `--danger`, `--danger-soft`, `--warning`
- Shape and type: `--font`, `--font-mono`, `--fs-body`, `--fs-small`, `--fs-title`, `--radius-control`, `--radius-group`, `--radius-card`, `--focus-ring`

**Light and dark:** light values on `:root`, dark values in `@media (prefers-color-scheme: dark)`. WKWebView follows the app's effective appearance, which follows the system. Text pairs meet WCAG AA in both.

**OS layer:** `main.js` sets `document.documentElement.dataset.os` to `macos` or `windows` from `navigator.userAgent` (overridable with `?os=` in the browser mock). Only tokens differ:

| Token | macOS | Windows |
|---|---|---|
| `--font` | `-apple-system, system-ui` (SF Pro) | `"Segoe UI Variable Text", "Segoe UI", system-ui` |
| `--fs-body` / `--fs-small` | 13px / 11px | 14px / 12px |
| `--radius-control` / `--radius-group` / `--radius-card` | 6 / 10 / 12px | 4 / 8 / 8px |

**Accent:** a native command `get_accent_color` returns the system accent as `#rrggbb` (macOS: `NSColor.controlAccentColor` in sRGB; other platforms: `None` for now). The frontend sets `--accent` on `:root`; without a value it stays the fallback green (`#2f9e75` light, `#5dcaa5` dark). macOS posts `NSSystemColorsDidChangeNotification` when the user changes it; the native side emits `accent-changed` to all windows. `--accent-hover`/`--accent-soft` derive from `--accent` with `color-mix`.

**Removed:** radial gradient, hero (title, intro, *MACOS MVP* eyebrow), uppercase letter-spaced labels, box shadows on in-window elements, `translateY` hover jumps, Avenir Next.

**Motion:** state changes ≤150 ms ease-out; card entrance is an opacity fade only (the window itself is native). All motion off under `prefers-reduced-motion: reduce`.

**Focus:** every interactive element gets a visible `:focus-visible` ring in `--accent`.

**Icons:** a small set of inline SVG icons (stroke, 16px, `currentColor`) in `src/ui.js`, next to the card's existing ones. No icon font, no emoji, no `⌁`.

## 2. Settings window

### Window

- `tauri.conf.json`, window `main`: `titleBarStyle: "Overlay"`, `hiddenTitle: true`, `width: 720`, `height: 540`, `minWidth: 620`, `minHeight: 440`. The sidebar runs up under the traffic lights; a 52px drag region (`data-tauri-drag-region`) spans the top of the window.
- On macOS the window gets the `Sidebar` effect via `set_effects` at startup; the sidebar is transparent, the content pane paints `--window-bg`. (Windows later: `Mica`.)
- The window title stays as configured (*Emendo Settings*); it is hidden in the window but used by Mission Control.

### Layout

```
┌─────────────┬──────────────────────────────────┐
│ ● ● ●       │                                  │
│ Allgemein ● │ Allgemein                        │
│ Sprachmodell│ ┌──────────────────────────────┐ │
│ LanguageTool│ │ Label            [control]   │ │
│ Kategorien  │ │ description                  │ │
│ Umformulieren ├──────────────────────────────┤ │
│ Apps        │ │ …                            │ │
│ Diagnose    │ └──────────────────────────────┘ │
└─────────────┴──────────────────────────────────┘
```

- Sidebar 190px: icon + label per page; the selected page has `--selected-bg`. Arrow keys move between pages. The current page is kept in memory (and in `sessionStorage` for the dev reload); the window opens on *Allgemein*.
- A small red dot on *Allgemein* while Accessibility access is missing. (Server-error dots on other pages are left for later.)
- Content pane: page title (`--fs-title`, 600 weight), then **groups**: a rounded box (`--group-bg`, `--separator` hairlines between rows). A **row** has a label (and optional one-line description in `--text-secondary`) on the left and its control on the right; wide controls (URL, textarea, prompt) sit below the label at full width. Optional group caption above and footnote below in `--text-secondary`.
- Controls are restyled native elements: text inputs, `select` (with chevron), checkboxes rendered as switches (`role="switch"`), buttons (one primary per page at most; most are secondary). Native `<input type="color">` is shown as a round swatch.

### Pages and their content

| Page | Groups and rows |
|---|---|
| **Allgemein** | *Accessibility*: status pill (Aktiv / Zugriff nötig / Wird geprüft) and, only while missing, the explanation plus button *Bedienungshilfen öffnen*. *Sprache*: UI language select. |
| **Sprachmodell** | Base URL; model ID (placeholder *Automatisch*, description "leer: erstes Modell des Servers"); API key; *Verzögerung (ms)* and *Temperatur* as two rows. |
| **LanguageTool** | Switch *LanguageTool verwenden* with description; server URL (disabled look while off); *Wörterbuch* textarea with description. |
| **Kategorien** | List group: one row per category (colour dot, name, one-line prompt preview, switch, disclosure chevron). Clicking the row expands an inline editor below it: name, colour swatch, prompt textarea, *Kategorie entfernen* (danger text button). *+ Kategorie hinzufügen* below the group adds an expanded row with the name focused. |
| **Umformulieren** | *Standardaktion* select; help text; list of modes exactly like categories (no colour). *+ Modus hinzufügen*. |
| **Apps** | List of excluded apps (name, bundle id in `--text-tertiary`, *Wieder einschalten* button); empty state text; footnote on how to exclude an app from the menu bar. |
| **Diagnose** | Process path (monospace, selectable, ellipsis in the middle); the four status rows (Aktives Feld, Feld-Ereignis, Sprachprüfung, Schwebende Karte) with live values; *Schwebende Karte testen* with its hint and the quick-test hint ("in TextEdit einen Satz mit Fehler tippen"). |

The old *Schnelltest* card disappears as a card; its text becomes the Diagnose footnote.

### Auto-save

- **When:** switches, selects, colour and list removals save immediately; text fields, textareas and number fields save on `change` (blur or Enter). A newly added category/mode is saved once its name is non-empty.
- **Validation before saving:** base URL and LanguageTool URL must parse as `http(s)` URLs; debounce 200–2000; temperature 0–1. An invalid field gets an inline error under it (`--danger`), keeps the typed value and is not saved; other fields still save.
- **What is saved:** the whole config, built as today in `saveSettings` (`save_config`). Saves are serialised (one in flight, the latest pending one follows), so fast toggles cannot reorder.
- **No re-render while editing:** after a save, lists are re-rendered only when the saved config differs from what the form shows (e.g. a new id was assigned), and focus and expanded rows are kept.
- **Cache:** `refreshFingerprint()` and `checker.clearCache()` run only when the prompt fingerprint or LanguageTool fingerprint actually changed, not on every save (otherwise toggling the UI would clear results).
- **Feedback:** a quiet status at the bottom of the sidebar: *Gesichert* for 2 s after a successful save, or the error (*Sichern fehlgeschlagen: …*) until the next successful save. No modal, no toast.
- `save.button`, `save.idle`, `save.pending` and `save.done` are removed from the locales; new keys cover the sidebar labels, the status text, validation messages and the reworded rows.

## 3. Floating cards

### Window and material

- The overlay window stays a non-activating `NSPanel` (`make_overlay_panel`).
- At startup the overlay gets `set_effects` with `Popover` (state `Active`, so it does not dim while Emendo is inactive, which it always is) and `radius` = `--radius-card`. The page background and `.overlay-card` background become transparent; a 0.5px inner hairline (`--separator`) remains.
- **Geometry change:** the window becomes exactly the card. `WINDOW_PAD` (10px transparent shadow margin) goes to 0 and the native window shadow is turned on (`setHasShadow: true`, `invalidateShadow` after each resize). The hover tolerance that reused `WINDOW_PAD` in `contains(&w, x, y, WINDOW_PAD)` gets its own constant `HOVER_SLOP = 10.0`, so moving from the word to the card behaves as before. `--pad` in CSS goes to 0. Unit tests in `lib.rs` are updated to the new constants.
- **Fallback:** if the material or shadow looks wrong on a panel (e.g. no shadow on a transparent non-activating panel, or flicker on resize), the cards use an opaque `--card-bg` and the CSS shadow with the old pad, behind one `const NATIVE_MATERIAL: bool` in `lib.rs` and a `data-material` attribute in CSS. The decision is made during implementation with screenshots in light and dark.
- Card text colours use the same tokens as settings, so the card follows light/dark like the material does.

### Suggestion card (hover over an underline, 320px)

Per suggestion (several are separated by a hairline):

1. **Meta line:** category colour dot (8px) + category name in `--fs-small`, `--text-secondary`, sentence case; *· LanguageTool* in `--text-tertiary` when that is the source.
2. **Change:** the original in `--text-tertiary` with strikethrough, an arrow, then the replacement as the click target: a button with `--success-soft` background and `--success` text, weight 600. Hover: stronger background. Deletion-only suggestions show the original struck through and the button says *entfernen*. Failed apply: `--danger-soft` with `not-allowed` cursor, as today.
3. **Explanation** in `--text-secondary`, 1.45 line height; the loading shimmer is a neutral `--hover-bg` bar.
4. **Footer:** *Ignorieren* and, for spelling, *Zum Wörterbuch hinzufügen* as small text buttons in `--text-secondary`, hover `--text`.

### Rewrite card (at a selection, 520px)

- **Tabs:** text tabs in `--text-secondary`; the selected one is `--text` with a 2px `--accent` underline. Overflow into *Mehr ▾* as today (native select).
- **Body:** result text in `--fs-body + 1px`, 1.55 line height, selectable. Diffs: deletions `--danger` with strikethrough, insertions `--success` on `--success-soft`. The left border bar goes away. Streaming caret in `--accent`. Skeleton in `--hover-bg`.
- **States:** clean (check icon in a `--success` circle + title + note), error (`--danger` text + *Erneut versuchen* link), unchanged, checking; same logic as today.
- **Actions:** *Übernehmen*/*Einfügen* as the single primary button (`--accent`, `--text-on-accent`); *Mit KI überarbeiten* secondary (hairline border); target-language select secondary; right side icon buttons (copy, regenerate, default-action ⋯) in `--text-secondary` with `--hover-bg`.
- **Revise field:** an inline input row with `--control-bg`, `--control-border`, accent focus ring; send button in `--accent`.

### Underline layer

- Marks stay in category colours; the hover tint stays `color-mix` of the mark colour.
- The selection **handle** uses `--accent` (hover: `--accent-hover`) with a white chevron; the underline window listens to `accent-changed` too.

## 4. Code structure

`src/main.js` (1,489 lines) is split by window, without changing logic:

| File | Contents |
|---|---|
| `main.js` | Window routing (`?window=`/Tauri label), `data-os`, accent, i18n bootstrap, dev mock entry |
| `ui.js` | `escapeHtml`, icons, small DOM helpers shared by windows |
| `settings.js` | Settings window: sidebar, pages, auto-save, diagnostics view |
| `monitor.js` | The main window's checking pipeline: field events, `createChecker`, publishing overlay state (today lines ~1200–1489) |
| `overlay.js` | Overlay window: expand/collapse, sizing, suggestion card |
| `rewrite-card.js` | Rewrite card rendering and actions |

`checker.js`, `rewrite.js`, `bridge.js`, `i18n.js`, `devlog.js` stay. The main (settings) window keeps hosting the checker: it is loaded even while hidden.

Native changes (Rust): `get_accent_color` command and `accent-changed` event (`platform/macos.rs`, stub in `platform/mod.rs`), `set_effects` for `main` and `overlay` at startup, window shadow and `WINDOW_PAD`/`HOVER_SLOP` in `lib.rs`, window config in `tauri.conf.json`.

## 5. Out of scope

- Menu-bar icon and menu.
- Windows platform adapter; only the tokens and effect choice for Windows are prepared.
- A frontend framework or Tailwind (to be decided separately if the settings grow).
- New settings or features; every setting that exists today stays, none is added.

## 6. Testing and acceptance

- `npm test`, `npm run build`, `cargo test --manifest-path src-tauri/Cargo.toml` pass; the locale key test passes for `en` and `de`.
- Browser mocks, each in light and dark, English and German: `?window=main` (every page), `?window=overlay`, `&anchor=2`, `&dir=up`, `&selection=1`, `&tab=translate`, `&checking=1`; `&os=windows` once per window to check the token layer.
- Real app via `npm run dev:app`: settings window with sidebar under the traffic lights and sidebar material; suggestion card and rewrite card over TextEdit and Mail in light and dark, with material, shadow and correct position below and above the word; changing the macOS accent colour updates the settings, the card and the handle without a restart.
- Auto-save: toggling a category saves it and keeps the cache; editing a prompt saves on blur and clears the cache; an invalid base URL shows an inline error and is not saved; the language switch still re-renders all windows.
- Screenshots of each surface in light and dark are attached to the final summary.
