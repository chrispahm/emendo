# Emendo

**The in-house editor.** Spelling, grammar and style suggestions in any app — powered by your own LLM, so text never leaves your infrastructure.

Emendo is for organisations where cloud writing assistants such as Grammarly are not allowed for data-protection reasons, but an on-premise LLM with an OpenAI-compatible API (vLLM, SGLang, Ollama, …) is available — companies, public authorities, research institutes. It is an early prototype and meant to become open source.

The shell is Tauri; the shared frontend owns settings, the checking logic and the floating suggestion card (one module per window: `settings.js`, `monitor.js`, `overlay.js`, `rewrite-card.js`), while each OS supplies an accessibility adapter behind the Rust platform boundary. macOS is implemented; Windows is in progress.

## Run the macOS MVP

```bash
npm install
npm run dev:app
```

`scripts/dev-app.sh` is the fast dev loop:

- starts Vite on `:1420` (if it isn't running) — both windows load the UI from it, so **frontend edits hot-reload** without rebuilding;
- builds the Rust binary in Tauri dev mode (incremental, a few seconds);
- wraps it in `~/Library/Developer/Emendo/Emendo Dev.app` (outside iCloud-synced folders, whose file provider breaks code signing) and **signs it with your Apple Development certificate** (override with `APPLE_SIGNING_IDENTITY`);
- relaunches it via LaunchServices and writes native logs to `~/Library/Logs/Emendo/dev.log`.

Re-run it after Rust changes; `npm run dev:app:stop` quits the app and the Vite server it started.

In dev mode the webviews' `console.info/warn/error`, uncaught errors and pointer-downs are mirrored to `src-tauri/target.nosync/dev-app/webview.log` (via `src/devlog.js` and a small Vite middleware), next to the native log — handy when the overlay is hard to inspect with devtools.

### Accessibility permission (one-time)

macOS ties the Accessibility grant to the app's code signature. Ad-hoc signed builds (what `tauri dev`/`tauri build` produce without a certificate) are identified by their binary hash, so every rebuild looked like a new app and lost the permission. The dev bundle is signed with a stable identity instead, so the grant survives rebuilds:

1. Run `npm run dev:app` once.
2. **System Settings → Privacy & Security → Accessibility** → `+` → `⌘⇧G` → `~/Library/Developer/Emendo/Emendo Dev.app`, and enable it.

Keep the bundle identifier (`org.emendo.app.dev`) and the signing identity unchanged, or macOS will ask again.

### Release build (DMG)

```bash
npm run release
```

`scripts/release.sh` builds the release app outside iCloud (`~/Library/Developer/Emendo/release`), signs it with the first "Developer ID Application" identity, has Tauri notarize the app and then notarizes and staples the DMG. It needs the app-specific password of the Apple ID in the keychain, once:

```bash
security add-generic-password -a "<apple-id>" -s emendo-notarize -w
```

The release app has the bundle identifier `org.emendo.app`, so it needs its own Accessibility grant, separate from the dev app.

On GitHub, `.github/workflows/release.yml` runs the same script when `main` carries a version (`src-tauri/tauri.conf.json`) that has no `v<version>` tag yet, and publishes the DMG as a release. Bump the version to release; other pushes only run the version check. The workflow needs the secrets `APPLE_CERTIFICATE` (base64 of the Developer ID `.p12`), `APPLE_CERTIFICATE_PASSWORD`, `APPLE_ID` and `APPLE_PASSWORD` (app-specific password).

### Iterating on the overlay in a browser

With Vite running, open the overlay with mock data and no Tauri/Accessibility involved:

- `http://127.0.0.1:1420/?window=overlay` — the card of an underlined word on a fake field (`&anchor=2` for another suggestion)
- `…&dir=up` — card opening upwards
- `…&selection=1` — the rewrite card at a selection (`&tab=translate` opens another tab first, `&checking=1` while the selection is still being checked)
- `http://127.0.0.1:1420/?window=main` — settings window
- `…&lang=de` — either window in German
- `…&os=windows` — with the Windows design tokens
- `…&accent=%23ffc600` — with a given system accent colour

### Build folder and iCloud

`~/Documents` is synced by iCloud Drive, which created `foo 2.rlib` conflict copies in Cargo's `target/` and caused the "crate … required to be available in rlib format" errors. `.cargo/config.toml` therefore points Cargo at `src-tauri/target.nosync` (iCloud ignores `*.nosync`). The old `src-tauri/target/` can be deleted.

## Overlay behaviour

There is no badge in the text field: suggestions show up only as underlines (see below), and resting the cursor on one for 250 ms opens a suggestion card next to the word, below it or above when there is no room, clamped to the display. The overlay window exists only while a card is open and is exactly the card, so it never blocks clicks on the app underneath. The dwell is timed by the native hover tracker, because the overlay's webview is hidden in between and WebKit throttles timers in hidden pages. All geometry lives in `overlay_frame()` and `anchored_frame()` in `src-tauri/src/lib.rs` (unit-tested); the CSS variables in `src/styles.css` mirror its constants. The card sits on the native popover material (`set_effects` at startup) and casts the window's own shadow (`set_window_shadow()` after each resize), so the window has no transparent margin (`WINDOW_PAD` is 0). `NATIVE_MATERIAL = false` in `lib.rs` switches back to an opaque card with a CSS shadow inside a 10 px margin; the frontend learns which from `get_appearance`.

The overlay window is converted into a non-activating `NSPanel` at startup (`make_overlay_panel()` in `platform/macos.rs`), so clicking a suggestion neither activates Emendo nor raises the settings window, and keyboard focus stays in the field you are typing in. Applying a suggestion selects the span and replaces only the selection (formatting and ⌘Z keep working) and then restores your caret.

WebKit editors such as Apple Mail's compose body expose no text through `AXValue`; Emendo reads them through text markers and applies a suggestion by selecting the span via markers and typing the replacement into that app (after checking the field still has focus and the selected text matches). When macOS's system-wide accessibility element stops reporting focus (seen after unlocking the screen), the monitor asks the frontmost app directly.

Hover is tracked natively (Rust polls the global cursor position while the overlay is visible), because WebKit receives no mouse-moved events while Emendo is not the active app — which is always the case while you type elsewhere. The field monitor follows the field when it scrolls or its window moves (without re-running the language check), ignores Emendo's own windows, and remembers the target element, so applying a suggestion still works after a click on the overlay moved focus.

## Rewrite card at a selection

Selecting text (at least one word) puts a handle left of the paragraph the selection starts in (so it covers no text, as Grammarly's does), as tall as the selection's lines on screen; when the paragraph starts above or left of the visible part (a scrolled field), the field's edge stands in for it; resting the cursor on it, or clicking it, opens the **rewrite card**, like Grammarly's. The handle lies in the click-through underline layer, so the event tap takes a click on it away from the app below (which would drop the selection) and opens the card instead. The monitor reports the selection with every field update (`selection`/`selectedText` in `FieldSnapshot`, read for selections up to 20,000 characters); the handle is drawn in the underline layer and hit-tested by the same native hover tracker as the underlines (`handle_rect()` in `lib.rs`), so it disappears while the text moves and comes back with the marks.

- **Improve** (built in) shows the selection with the suggestions already found inside it (LanguageTool's and the model's; of overlapping ones the smaller wins) and applies them with **Accept** — no request. Each suggestion is replaced on its own, back to front (Chromium editors report an intermediate text for a moment after each edit, so the check before the next one reads again for up to 300 ms), so the formatting of the words around it stays; the checker is told the new text (`fix-applied`), so nothing is re-checked. While the selection is still being checked the card says so; without suggestions it says the text is well-written.
- The other tabs are **rewrite modes**: each has a name and an instruction sent to the model (`rewrite_text` in `lib.rs`, plain-text answer, streamed as `rewrite-partial`, cancelled when you switch tabs or the card closes). Answers are kept per selection and mode; ↻ asks again with more variation. Small rewrites are shown as a word diff, rewrites that change most of the text as plain text. **Accept** replaces the whole selection (up to 5,000 characters).
- A mode whose instruction contains `{language}` (the default *Translate*) gets a target-language menu, and its button says **Insert**. The language last chosen is remembered; until then German text goes to English and everything else to German.
- **Revise with AI** opens a field for your own instruction, applied to the version the card shows. Only while you type in it the overlay panel becomes key window (`set_overlay_keyable()` in `platform/macos.rs`); it stays non-activating, so the app you write in stays in front with its selection.
- The ⋯ menu sets the **default action**, the tab the card opens with. Modes (in the order they are listed, which is the order of the tabs), their instructions and the default action are edited in the settings (*Rewrite*); defaults are *Rephrase*, *Translate*, *Shorten*, *Friendly* and *Formal*, created in the UI language.

The pure parts (what Improve applies, the order of the replacements, the diff, the target language) live in `src/rewrite.js` and are tested with `npm test`.

## Menu bar

Emendo is a menu-bar app (no Dock icon, `LSUIElement`). A dot on the icon tells at a glance whether it works in the app in front:

- **green** — Emendo checks in this app and the language model's server answers (and LanguageTool's, if turned on);
- **red** — something keeps it from working: no Accessibility access, the language server (or LanguageTool) is not reachable or answers with an error;
- **no dot** — Emendo is off in this app (excluded or turned off for an hour), checking is paused, or the server has not been reached yet after a start or a settings change.

The status is worked out natively (`tray_view()` in `lib.rs`, unit-tested) from the outcome of every model and LanguageTool request. When nothing was checked for a minute, or every 15 s while a server is unreachable, Emendo asks the server whether it still answers (`GET /models`, LanguageTool's `/v2/languages`), so the dot turns red when the server goes down while you are not typing and green again when it is back. A probe only clears connection errors; an error from a real request (e.g. an unknown model) stays until a request succeeds. The icon stays a template image that macOS tints for light and dark menu bars; the dot is a small view added to the status item's button. The tooltip names the error.

The menu shows the current state as text (checking, document progress, paused, off in this app, missing Accessibility access, server not reachable) and offers *Check Whole Document* (for long documents of which only the part on screen is checked), *Pause/Resume Checking*, *Turn Off Emendo in <app>* (permanently, or *for 1 Hour*) for the app in front, *Settings…* and *Quit Emendo*. Excluded apps are listed in the settings; Emendo never reads text in them. Terminals, code editors and password managers are excluded by default. Closing the settings window only hides it. On a start without Accessibility access the settings open automatically.

## Look and settings window

The UI follows the system: light or dark (`prefers-color-scheme`), the system accent colour (`get_appearance` reads `NSColor.controlAccentColor`; `appearance-changed` follows a change in System Settings; text on the accent turns dark when white would be unreadable), and per-OS design tokens (`html[data-os]`: font, sizes, radii for macOS and, prepared, Windows). All colours are tokens at the top of `src/styles.css`; component rules use only the tokens.

The settings window has a sidebar (General, Language model, LanguageTool, Categories, Rewrite, Apps, Diagnostics) on the sidebar material, with the title bar hidden. Changes save by themselves: switches, menus and colours at once, text fields when they lose focus or on Enter, and an edited field also when the window is closed. A field that does not validate (URLs, debounce, temperature) shows why and keeps its saved value; categories and modes are saved once they have a name and a prompt. Saves run one at a time, and cached results are dropped only when the prompts or the LanguageTool setup actually changed. The pure parts (validation, save queue, cache decision, OS detection, text on the accent) live in `src/settings-model.js` and are tested with `npm test`.

## Languages

The UI (settings, suggestion card, menu bar) is in English and German. By default it follows the system's preferred languages (first one Emendo has, else English); the settings window has a language menu that switches all windows and the menu bar at once. All strings live in one JSON file per language in `src/locales/`, which both the frontend (`src/i18n.js`) and the native side (`src-tauri/src/i18n.rs`, menu bar and error messages) read; missing keys fall back to English. A value is a string with `{name}` placeholders, or plural forms by `Intl.PluralRules` category (`{"one": …, "other": …}`, frontend only).

To add a language: copy `src/locales/en.json` to `src/locales/<code>.json`, translate it, and add the file to `LOCALES` in `src-tauri/src/i18n.rs` (the frontend picks it up by itself). A unit test checks that every language has exactly the keys of `en.json`.

New configurations get the default categories named and described in the UI language; existing categories are the user's and stay as they are.

## Categories and underlines

What the model checks for is configured as **categories** in the settings window: each has a name, a colour, a prompt that is sent to the model, and an on/off switch. The defaults are *Correctness* (red), *Clarity* (blue, may rewrite whole sentences) and *Style & tone* (purple); custom categories can be added. Changing them clears the result cache.

Suggestions are underlined in the category's colour directly in the app you type in. A second click-through, non-activating panel lies over the visible part of the field; the native side asks the app for the screen rectangle of each suggestion (`AXBoundsForRange`, or `AXBoundsForTextMarkerRange` in WebKit), splits multi-line spans into one rectangle per line, and keeps them on their words: one probe rectangle is checked every 50 ms, and as soon as the text moves (scrolling, window drag, app switch) the marks disappear, coming back about 150 ms after the movement stops. Word keeps reporting the old positions until scrolling has ended, so scrolling is also detected from the input itself: an event tap records the time and position of scroll-wheel and mouse-drag events (no keys; it also sees clicks, but only takes away a click on the selection handle, see below), and scrolling over the field hides the marks. Resting the cursor on an underline opens the card for just that suggestion next to the word, with *Ignore* to dismiss it. Chromium-based apps (Chrome, Slack, Claude and other Electron apps) answer `AXBoundsForRange` on a rich-text editor with an empty rectangle, so there the range is measured on the editor's text leaves (`AXStaticText`), which do answer it. Electron apps (since Electron 44) build the accessibility tree of their content only when asked: Emendo sets `AXManualAccessibility` once on each app that comes to the front; without it a Claude or Slack window has no focused element at all. When another app becomes active the marks are removed right away from macOS's activation notification, before its windows come to the front. Read-only text that looks like a field (sent messages in Webex, a message shown in Mail) is not checked: its value cannot be set. Verified to match the apps' own word positions in TextEdit, Mail, Word and Chrome; apps that report no usable bounds simply get no underlines (and so no suggestions).

## Speed

Measured against Gemma on vLLM, almost all of a check's time is spent generating the answer (time to first token ~0.07 s thanks to prefix caching, then ~40 tokens/s). Emendo therefore keeps answers short and avoids requests:

- Answers are constrained by a JSON schema (`response_format`, guided decoding in vLLM/SGLang; servers without it are detected and asked without) and contain no explanations. Explanations are fetched on demand when a card shows a suggestion, several in one request. For a 5-paragraph sample this cut a check from 9.9 s / 395 tokens to 3.2 s / 126 tokens.
- Answers are streamed: each suggestion is shown as soon as the model has written its JSON object (`complete_issues()` in `lib.rs` reads the finished objects of the growing answer), so the first suggestions of a batch appear after ~0.7 s instead of when the whole answer is done. Servers that do not stream are read as before.
- With LanguageTool on, the model waits for its findings (~70 ms) and is told not to repeat them. Without that, 60–100 % of the model's suggestions repeated LanguageTool's spelling and grammar findings; with the list, answers were less than half as long (four 1,500-character samples: 10.2 s → 4.7 s on average).
- Up to 4 requests run in parallel: the server batches them, so a single request still generates ~40 tokens/s while the total grows (1 request: 39 tokens/s, 2: 70, 4: 99). Bigger batches would not help: the answer grows with the text, and fewer, longer requests use less of that parallelism.
- The sentence being typed at the caret is checked only once it ends (., !, ?, …) or typing pauses for 2 s; running checks whose text changed are cancelled, which also stops generation on the server.
- Long paragraphs are split into groups of sentences, so an edit re-checks only its own sentences.
- Results are cached per segment under a fingerprint of server, model and prompts, and persisted in `~/Library/Caches/org.emendo.app/results.json` (keys are hashes; values hold only the flagged snippets and suggestions).

## Checking long texts

Text is checked paragraph by paragraph (`src/checker.js`, in the main window):

- Short lines separated by a single line break (a salutation, list items, an address block, "Viele Grüße / Christoph") are joined into one block of up to 600 characters (`src/segments.js`); empty lines, table cells and page breaks still separate. Checked on their own, list items were taken for broken sentences: of three items "- im Internet," "- im Intranet," …, the one that happened to be sent alone came back capitalized, the others not. Only whole texts are joined this way; large fields are merged paragraph by paragraph.
- Each request carries the text around its paragraphs (up to 2,000 characters before and 1,000 after, cut at whole lines): the message shows that document with the text to check marked `⟦…⟧`, then the text itself (`check_message()` in `lib.rs`). The model judges the text by it — the form of address, names, the list it belongs to — but reports only what is in the text. Without it a "Sie" in a mail that says "du" went unnoticed whenever its paragraph was checked alone. Input costs little (prefix caching, see *Speed*); the context does not change the cache key, so a paragraph is not re-checked when only its neighbours change. A placeholder such as `[TEXT]` on a line of its own instead of the text in its place brought false capitals after "Hi Jonas," and a comma after "Mit freundlichen Grüßen"; the system prompt also names these letter conventions.
- Results are cached by paragraph text, so an edit only re-checks the paragraph that changed; applying a suggestion seeds the cache with the remaining suggestions, so nothing is re-checked.
- An edit still re-checks the whole paragraph, and the model, given a slightly different text, often found something new in sentences that had been fine (a typo in one sentence brought a *Clarity* suggestion for its neighbour). So the model's verdict is also remembered per sentence (`src/sentence-verdicts.js`): an unchanged sentence keeps the *Clarity* suggestions it had, or none. *Correctness* findings stay open, so a real error the first check missed still shows up, and so do *Style* findings: whether a sentence's tone fits depends on the others (after "wir möchten dich" became "wir möchten Sie", the unchanged "kennst du schon" was a new finding, and holding it back hid the mixed address). Answers from the result cache (also of earlier sessions) count as verdicts too: they are lined up with them before an edit re-checks anything, else a paragraph that came from the cache had none to keep. Dismissed suggestions are remembered per sentence too. The verdicts are persisted with the results (keys starting with `s:`); the dev log notes when one held back a new finding.
- The paragraph at the caret goes first, then the text on screen. Consecutive unchecked paragraphs are batched (up to ~1,500 characters, 4 requests in parallel); a batch that fails is retried paragraph by paragraph.
- Fields up to 10,000 characters are checked completely. In longer documents the model checks the caret's paragraph and the text on screen (plus ~1,500 characters around it), following the user as they scroll; **Check Whole Document** in the menu-bar menu reads the full text once and queues every paragraph. LanguageTool, if enabled, checks every paragraph whose text is known (whole fields up to 50,000 characters), since that takes only seconds.
- What is on screen comes from `AXRangeForPosition` at the left and right edges of the field's visible part, sampled at five heights (a point in the gap between two Word pages answers the end of the page above). Word answers it across pages in under a millisecond; its `AXVisibleCharacterRange` only gives whole pages. Underlines are limited to the text on screen, since each costs the app a bounds query on every refresh.
- State is kept per field (app, window, role), so switching apps does not lose a whole-document check.

The native monitor (`platform/macos.rs`) knows three ways apps expose text, all in UTF-16 offsets:

| Model | Apps | Read | Replace |
|---|---|---|---|
| `Value` | AppKit (TextEdit, Notes, …) | `AXValue` | select + `AXSelectedText` |
| `Markers` | WebKit (Mail compose) | text markers | select via markers + typed keys |
| `Ranged` | Word | `AXNumberOfCharacters` + `AXStringForRange` | select range + typed keys |

Fields longer than 50,000 characters only report the paragraph around the caret and the whole paragraphs on screen (read with a 2,000-character margin) on each poll. Word builds the accessibility elements of a document lazily, only after a client asks the document's `AXLayoutArea` for its children; until then the focus sits on a container and no text is exposed (seen after every Word start, e.g. following an update). The monitor therefore asks once per window whose focus is not a text field. Word also truncates `AXValue` to 250 characters, reports the caret only on the text piece of the current page (`AXSharedTextUIElements`), and gives meaningless frames, so the underline layer is clipped to the document's scroll view. A replacement is only written after the paragraph reads exactly as it was checked.

Measured on a 26-page Word document (104,000 characters): an edit sends one request with the edited paragraph; a whole-document check takes 92 requests and about 45 s against Qwen3.8-27B.

## Debug field detection and the floating card

The settings window's **Diagnostics** page shows the monitor's status. Its stages mean:

- **Focused field** and **Field event** update when macOS returns an eligible text element.
- **Language check** shows the debounce, backend response, issue count, or the exact failure.
- **Floating card** shows the requested screen position and whether the overlay webview rendered the event.

The Terminal output intentionally logs only roles, character counts, coordinates, HTTP status, and issue counts—not the text itself. Lines beginning with `[emendo]` identify the same stages in the native monitor and backend/overlay commands.

Follow the native log with `tail -f ~/Library/Logs/Emendo/dev.log`.

The default backend is `http://localhost:8000/v1/` (the default port of vLLM and SGLang). With the model ID left empty, Emendo uses the first model the server lists under `/v1/models`. Emendo connects to the language model and LanguageTool directly and ignores proxy settings (`HTTP_PROXY`/`HTTPS_PROXY`, the system proxy): the servers are expected in the organisation's own network, which a proxy configured for the internet often cannot reach.

Both are editable in the app. The app sends a debounced OpenAI-compatible `POST /chat/completions` request and expects a JSON issue list where each issue quotes the `original` text span (with a little context) and its `replacement`. LLMs cannot count characters reliably — the model's own offsets were 3–6 characters off — so `resolve_issues()` in `lib.rs` locates each `original` in the text itself and drops issues it cannot find instead of applying them at a wrong position. Requests send `chat_template_kwargs: {"enable_thinking": false}` (vLLM/SGLang): with thinking enabled, Qwen3-style models spent the whole token budget reasoning on longer texts, returned no JSON and were ~5× slower.

## LanguageTool (optional)

Next to the model, Emendo can ask a [LanguageTool](https://languagetool.org) server (settings → *LanguageTool*, off by default, URL e.g. `http://host:8010`). Its rule-based spelling and grammar check answers in ~25 ms per paragraph instead of the model's seconds, so its suggestions appear first; the model's arrive later and add what rules cannot see (clarity, style, context).

- `check_languagetool` in `lib.rs` posts to `/v2/check` with `language=auto`, `preferredVariants=de-DE,en-US` and `preferredLanguages=de,en` (without it, short paragraphs such as *Hi Vera,* were detected as Catalan). LanguageTool reports UTF-16 offsets, like the Accessibility API, and its messages are shown as the explanation, so these suggestions need no explanation request. Style findings go to the *style* category, everything else to *correctness*; findings of a disabled category, and findings without a replacement, are left out.
- The checker sends **one request per segment** (LanguageTool detects one language per request, and documents mix German and English paragraphs), up to 4 in parallel, and caches the results separately from the model's (in memory only).
- Where a model suggestion overlaps a LanguageTool finding of the same category, the LanguageTool finding wins: it was shown first and does not move when the model answers. Suggestions of other categories (e.g. a clarity rewrite of the whole sentence) are kept.
- **Judged by the model:** LanguageTool misfires often. Its spell checker does not know most names (it suggests *Typen* for *Thünen*, *Lahmerer* for *Pahmeyer*; the model judged 137 of 149 flagged words right as written), and its rules ignore the context (on its own, *Hi Vera,* was detected as Catalan and *Hi* corrected to *Hi ha*). So all of its findings are held back until the model has judged them in context: `verify_findings` sends the segment and its findings (passage, suggestion, LanguageTool's explanation, or *unknown word* for `issueType` `misspelling`), and the model answers per finding whether the text is right as written or which correction fits. Wrong findings are dropped, the others shown, with the model's correction where LanguageTool's does not fit (*Thnünen-Institut* → *Thünen-Institut*, not *Tannen-Institut*). This takes about 0.5 s per segment (2 in parallel), while the model's own check takes 1–2 s. If the request fails, the findings are shown as LanguageTool reported them. The main check is still told about all of them, so it does not repeat them. The log names each finding's LanguageTool rule (`languagetool … rules=`) and which rules the model rejected or kept (`verify-findings … rejected= kept=`), to find rules worth turning off.
- **Spelling findings** (`spelling: true`) also get an **Add to dictionary** button in the card; words in the dictionary (settings → *LanguageTool* → *Dictionary*, one per line, case-sensitive) are filtered out in the checker, so adding one hides it everywhere at once without a new request. Grammar and style findings about the word stay; the model is not told about the dictionary.
- If LanguageTool cannot be reached, checks continue with the model alone and LanguageTool is retried after 30 s; the debug panel shows the error.

Server setup (Docker, image `erikvl87/languagetool`, with the German and English [n-gram data](https://languagetool.org/download/ngram-data/) for confusions such as *das/dass* or *their/there*):

```bash
docker run -d --name languagetool --restart unless-stopped -p 8010:8010 \
  -v "$HOME/languagetool/ngrams:/ngrams:ro" \
  -e Java_Xms=1g -e Java_Xmx=6g \
  -e langtool_languageModel=/ngrams \
  -e langtool_pipelineCaching=true -e langtool_pipelinePrewarming=true \
  -e langtool_maxPipelinePoolSize=200 -e langtool_pipelineExpireTimeInSeconds=86400 \
  erikvl87/languagetool:latest
```

`pipelineCaching` matters: without it the server builds a new pipeline for every request, and German checks took ~460 ms each because the German speller reloads its word lists. The server has no authentication; expose it only inside a trusted network.

## Current scope

- macOS Accessibility monitoring via `AXUIElement` polling
- secure text fields excluded
- debounced, cached paragraph-level checks; whole-document check on demand
- underlines in the app + a suggestion card at the hovered word; status dot on the menu-bar icon
- accept-and-replace via the selection (keeps formatting and undo), falling back to a whole-field update
- configurable endpoint, model, API key, debounce, and temperature
- shared Tauri shell ready for the Windows UI Automation adapter

Windows builds and starts (`npm run tauri dev`; tested with the GNU toolchain). Its adapter (`src-tauri/src/platform/windows.rs`, UI Automation) monitors the focused field, underlines suggestions and shows their cards (verified in Notepad and Edge), but suggestions cannot be applied yet; Word documents are skipped. Where the Windows work stands and what comes next: `docs/superpowers/plans/2026-11-09-windows-adapter.md`. The adapter keeps the frontend event and command contract unchanged; the pure text and app helpers both adapters share are in `src-tauri/src/platform/text.rs` and `apps.rs`. How Windows exposes text, what was measured in Notepad, Word, Edge, Electron and Win32 controls, and the proposed adapter are in `docs/superpowers/specs/2026-11-06-windows-ui-automation.md`; `scripts/uia-probe/probe.ps1` shows what any field exposes (`powershell -File scripts\uia-probe\probe.ps1` with the field focused).

## Validation

```bash
npm test
npm run build
cargo check --manifest-path src-tauri/Cargo.toml
cargo test --manifest-path src-tauri/Cargo.toml -- --list
npm run tauri build -- --debug
```

To see how a change to the prompts or the segmentation affects the model's answers, `scripts/eval/` sends the sample texts in `scripts/eval/texts/` to the configured server with the app's own prompts (`src-tauri/src/eval.rs`, an ignored test), each request several times, and counts expected and unwanted findings. `--no-blocks` and `--no-context` build the requests without joined lines or without context, for comparison:

```bash
node scripts/eval/requests.mjs > /tmp/requests.json
EMENDO_EVAL_IN=/tmp/requests.json EMENDO_EVAL_OUT=/tmp/answers.json EMENDO_EVAL_RUNS=8 \
  cargo test --manifest-path src-tauri/Cargo.toml --lib eval_requests -- --ignored
node scripts/eval/summary.mjs /tmp/answers.json --list
```

Suggestions marked as wrong ("Ist falsch" on the card) go to the model as counter-examples while `learn_from_wrong` is on. They must not make it miss real errors. Before a preset turns the switch on for colleagues, run the Falko cases and `cases.json` twice, the second time with `EMENDO_EVAL_WRONG=scripts/eval/wrong-examples.json`, using the same `EMENDO_EVAL_TODAY` and `EMENDO_EVAL_RUNS=5`. The set includes "wir → Wir" after a salutation marked as already correct, so `chat-period` shows whether a real sentence start is still reported.

- **Pass:** Falko recall (`falko.mjs score`) drops by at most 2 percentage points, and no expected (non-`!`) check in `summary.mjs` comes up in fewer runs than without the examples.
- **Fail:** `learn_from_wrong` stays off.

Result on 2026-11-25 (5 runs, the configured server): Falko recall 47.0 % without and 46.6 % with the examples (precision 48.3 % / 47.7 %). Every expected `cases.json` check came up as often as before, `chat-period` "wir → Wir" 5/5 in both. Passed. The synthetic examples did not reduce false alarms on Falko's clean sentences (41.3 % changed in both), which was expected: they do not resemble those texts. The benefit has to come from a person's own marks.

```bash
# cargo runs the test in src-tauri/: give the files as absolute paths.
EMENDO_EVAL_IN=$PWD/scripts/eval/falko/cases.json EMENDO_EVAL_OUT=/tmp/falko-wrong.json EMENDO_EVAL_TODAY=2026-11-25 \
  EMENDO_EVAL_WRONG=$PWD/scripts/eval/wrong-examples.json \
  cargo test --manifest-path src-tauri/Cargo.toml --lib eval_requests -- --ignored
node scripts/eval/falko.mjs score scripts/eval/falko/cases.json /tmp/falko-wrong.json
```

## License

Emendo is licensed under the [European Union Public Licence v. 1.2](LICENSE) (EUPL-1.2), an OSI-approved copyleft licence available in all official EU languages and compatible with GPL, LGPL, MPL and others.
