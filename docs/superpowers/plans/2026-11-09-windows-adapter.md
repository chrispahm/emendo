# Windows adapter: handoff and plan

> **For the next session:** read `docs/superpowers/specs/2026-11-06-windows-ui-automation.md` first; it holds every measurement and the design. This file says where the work stands, how to set up a Windows machine, what to measure there before writing code, and in which order to build the adapter.

**Goal:** Emendo on Windows with the same frontend and platform contract (`src-tauri/src/platform/mod.rs`), using UI Automation (UIA).

**Branch:** `feature/windows-adapter`

## State on 2026-11-09

- **Done:** research on a Windows 11 ARM64 machine without Rust/Node: UIA measured in Notepad, Edge, Electron (Claude app), Win32 `EDIT`/RichEdit, WinForms, and Word 16.0.17928 (unlicensed; a generated `.docx` and a real 69-page document in Protected View). Results and design: the spec above. Probe tools: `scripts/uia-probe/`.
- **Done (step 0, second machine, Windows 11 x64, non-elevated):** the project builds and runs on Windows with the GNU toolchain (see section 2): `npm test` (52) and `cargo test` (44, 1 ignored) pass; `npm run tauri dev` opens the settings window and creates the tray icon.
- **Done (step 4.1):** `platform/windows.rs` monitors the focused field and sends `field-update`/`field-cleared` like macOS; checks run in Notepad and Edge. Details and what was verified: section 4.
- **Done (step 4.2):** underlines and cards in Notepad and Edge, and in Word and Outlook mails through the paragraph table (2026-11-10). Details: section 4.
- **Done (step 4.3):** applying suggestions in Notepad, Edge, Word and Outlook (2026-11-10); Chrome, Firefox and Webex, and the rewrite card's instruction field (2026-11-11).
- **Done (2026-11-11):** "Check Whole Document" from the tray in the 69-page Word copy, with feedback (see the notes for testing).
- **Not done:** comments and moved text in Word, PowerPoint through its COM object model, hooks/tray dot/accent (4.4), WinForms fields. Not yet built with MSVC. **The macOS build is unverified since the shared helpers moved** (`platform/text.rs`, `platform/apps.rs`; a cross-check from Windows fails on Objective-C build scripts): run `cargo test` on a Mac.
- **Key decisions so far** (details in the spec):
  - UTF-16 offsets stay the contract; UIA ranges are translated by measuring text length and correcting (`Character` units differ per provider: UTF-16 in RichEdit, code points in Chromium, Word and the Win32 `EDIT` proxy).
  - Word gets its own model (`UiaParagraphs`): its `GetText` caps at 65,000 units and can cut multi-paragraph ranges at fields, so Word is read one paragraph at a time with a paragraph table of start offsets.
  - Chromium and Word: long `Move(Character)` is slow (≈10–13 µs per character) → move from paragraph anchors.
  - Replace: `Select()` the range, verify the selection's text, then `EM_REPLACESEL` (Win32 edits) or `SendInput` with `KEYEVENTF_UNICODE`; verify the result, as on macOS.
  - Skip read-only text: `ValuePattern.IsReadOnly`, text attribute `IsReadOnly` (Word Protected View), MSAA read-only bit (Chromium documents).

## 1. Set up the new machine

1. Git, Node 22 (`.nvmrc`), and the Tauri prerequisites for Windows: Rust via rustup (MSVC toolchain), Visual Studio 2022 Build Tools with *Desktop development with C++* (MSVC + Windows SDK). WebView2 ships with Windows 11.

   **Without administrator rights** (how the second machine is set up): scoop with `rustup-gnu` (Rust's `x86_64-pc-windows-gnu` toolchain) and `mingw` (GCC, `ld`, `windres`), Node via fnm (`fnm install 22`). scoop sets `RUSTUP_HOME`/`CARGO_HOME` for the user; a terminal opened before the install does not see them yet. The GNU build differs from MSVC in two ways the code now handles (section 2) and links slowly (a few minutes for the first test binary); `WebView2Loader.dll` is copied next to the binary by tauri-build and has to ship with it.
2. Clone, check out `feature/windows-adapter`, then:

   ```bash
   npm install
   npm test
   cargo test --manifest-path src-tauri/Cargo.toml
   ```

3. Run the app with `npm run tauri dev` (`scripts/dev-app.sh` and `scripts/release.sh` are macOS-only).
4. Work from a **non-elevated** terminal: an elevated Emendo or probe can reach elevated windows that a normal Emendo cannot (UIPI), which falsifies results. The first machine's probes all ran elevated.

## 2. Make the existing code build on Windows (step 0)

**Done.** What it took:

- `native_window()` in `lib.rs` yields the native handle (`ns_window()` on macOS, `hwnd()` on Windows) as `*mut c_void`; the `platform::…(handle)` signatures stay.
- `local_tm()` wraps `localtime_r` / `localtime_s` (Windows has no `localtime_r`).
- `NATIVE_MATERIAL` is `cfg!(target_os = "macos")`: Windows uses the opaque cards with the CSS shadow margin the frontend already had (`data-material="opaque"`). Later: `Acrylic` (card) and `Mica` (settings). The card-frame test exists for both layouts.
- Tray: the macOS template image is black; Windows shows the app icon until there are light/dark variants with the status dot (step 4).
- `crate-type = ["rlib"]`: the template's `staticlib`/`cdylib` are for mobile, and the `cdylib` does not link with GNU `ld` ("export ordinal too large").
- `build.rs` embeds the Common Controls v6 manifest (`src-tauri/windows/`) into every binary via `embed-resource`: tauri-build only links it into the app, and test binaries then die with `STATUS_ENTRYPOINT_NOT_FOUND` (`TaskDialogIndirect`).

Seen while running: the settings window still shows macOS wording ("macOS requires permission…", "Open Accessibility Settings"); the General page needs Windows texts once the adapter reports its state.

## 3. Measure Office on the new machine (before writing the Word code)

Use **copies** of real documents. `probe.ps1` only reads unless it gets `-Select`/`-Replace`; `-Replace` types into the field. Record the results in the spec (section 2 tables, section 4, *Open points*).

| What | How |
|---|---|
| Word, editable long document (no Protected View) | **Done 2026-11-09:** same as in Protected View (spec, section 2) |
| Typed replacement keeps undo and formatting | **Done 2026-11-09:** yes, one Ctrl+Z (spec, finding 11). `probe.ps1 -Replace` now refuses to type when another app is in front |
| Do paragraph ranges follow edits? | **Done 2026-11-09:** yes for insertions and splits, so the paragraph table is patched (spec, finding 17). Tool: `scripts\uia-probe\word-follow.ps1 -Title "<title>"` in a copy (types "Emendo " and Enter at the caret paragraph's start, then undoes) |
| Comments, footnotes, headers, text boxes, track changes | **Done 2026-11-09** (spec, finding 18): footnotes, footers and text boxes are separate small fields; comments are not the focused element (search for keyboard focus, ≈140 ms); tracked deletions stay in the text and must be cut out |
| The apps that matter at the institute: Outlook, PowerPoint, Webex, Firefox, Chrome, Edge | **Done 2026-11-10** (spec, finding 19): Outlook = Word (`_WwG`, skipped until the paragraph model exists); PowerPoint exposes slide text only through its COM object model; Webex, Firefox and Chrome work through the generic path (caret rectangle at the end of the text fixed in `caret_bounds`; Firefox: no caret in cross-origin iframes) |
| Mixed DPI | if two monitors with different scaling: bounds of a word on each (`probe.ps1`) vs. its position on screen |
| Elevated windows | non-elevated `probe.ps1` with an administrator terminal in front |

## 4. Build the adapter

Order from the spec, section 5:

1. **Done.** `platform/windows.rs` behind `cfg(windows)` (`windows` 0.60, the version Tauri already uses), monitor thread (MTA, UIA timeouts), `FieldSnapshot` for `Uia` fields → checks run in Notepad and Edge.
   - All UIA objects live on the monitor thread; other threads run jobs there through `with_uia()` (used by `read_target_text`, and by everything in steps 2–3).
   - Text is read whole (`GetText(-1)`) on every poll, offsets of the selection and the visible ranges by measuring the text up to them. Fine for Notepad; for long Chromium documents this costs ≈35 ms per offset (spec, section 2), to be replaced by anchors in step 2.
   - Shared, unit-tested on both platforms: `platform/text.rs` (paragraph helpers, login labels, `nearest_occurrence`) and `platform/apps.rs` (excluded/snoozed apps; on Windows the id is the lower-case executable name, the name the file description, e.g. "Microsoft Edge").
   - Implemented besides the monitor: `frontmost_pid`, `cursor_position`, `display_bounds` (work area), `preferred_languages`, `copy_text`, `read_target_text` (untested: needs the tray's "check document"). `accessibility_status` is always true.
   - Verified 2026-11-09 (x64, non-elevated) with `Hallo Welt 😀 Test.⏎Zweite Zeile mit Fehlre und äöü.`: Notepad (Document, length 53 with `\r`), Edge `<textarea>` (Edit, 52) and `contenteditable` (Group, 52): length, caret paragraph, visible range, caret bounds, and selecting line 2 gave `(20, 52)` everywhere (after the emoji, which Chromium counts as one character). Login field (`aria-label` "E-Mail-Adresse") and password field are not read. A 130,227-unit Notepad document takes the large-field path (caret paragraph, visible paragraphs) correctly.
   - Word documents (`_WwG`) were skipped until the paragraph model existed (step 2).
2. Offset mapping with anchors and the `UiaParagraphs` model for Word, `span_rects`, `probe_rect`, overlay window styles (`WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW | WS_EX_TOPMOST`) → underlines and cards. **Done** (2026-11-09, Word 2026-11-10):
   - Word (`_WwG`, so also Outlook's editor): `windows/paragraphs.rs` is the paragraph table, generic over its provider and unit-tested against a fake document whose ranges follow edits (typing, Enter, deleting a mark, deleting paragraphs, edits found by the sweep). An entry whose text changed with the same paragraph marks is updated; one whose marks changed is re-walked from its start until the walk meets the start of a later entry. `windows/word.rs` implements it with UIA ranges and builds the table 100 ms per poll (the document is reported once it is complete), then refreshes the caret's paragraph, the visible paragraphs and, in turn, 5 ms of others per poll. Underlines, the probe and "check document" take their offsets and text from the table.
   - Verified 2026-11-10 in the editable 69-page copy: 705 paragraphs, 200,348 units, built in 3.9 s; underlines around offset 20,000 sit under their words. Typing, Enter in a paragraph, deleting across a paragraph mark and undoing all of it moved the underlines below correctly and never needed a rebuild; afterwards the table matched a fresh walk (705 paragraphs, 200,348 units).
   - Verified 2026-11-10 in a new Outlook mail (HTML): underlines sit under their words, the full text is sent. The mail's last paragraph has no mark, and text typed after it was outside the kept range (Emendo had 99 units, the mail 102): the caret's entry now takes the fresh paragraph range on every poll (test `typing_at_the_end_of_the_document`). Afterwards typing at the end, Enter and a new last line matched a fresh walk (6 paragraphs, 115 units).
   - Tracked deletions (2026-11-11; spec, finding 20): each entry keeps Word's raw text, the paragraph's annotation types and its deleted ranges, and offsets count only the visible text (`Text::to_raw`/`to_visible`, tested). A paragraph whose `AnnotationTypes` contain `DeletionChange` is gone through by format runs; the deletions found are reused while the raw text and the types stay the same, except in the caret's paragraph, which is read afresh every poll (a deletion that moved from the last "e" of "endete" to the middle one changed neither). In the copy (track changes on, 113 revisions): 17 paragraphs with deletions, 2,052 deleted units left out, the table built in 5–6.6 s.
   - Not done in Word: comments are not found (they need the `HasKeyboardFocus` search), moved text (`MoveChange`) is not handled.
   - Background building (2026-11-11): each kept document holds its document range, and while a table is unfinished the monitor builds it in 20 ms slices between polls (jobs wait at most one slice), also when the document is not in front. Every 3 s `discover_word_documents` looks for the `_WwG` window of each visible Word window (`OpusApp` › `_WwF` › `_WwB` › `_WwG`) and adopts the ones it does not know yet (not Protected View; while there is room among the kept tables). Verified: right after Emendo started, with Word open behind another app, the 69-page copy was adopted at once and built in 8.1 s without ever being focused.
   - `windows/ranges.rs`: offset → range by moving a point by the difference and measuring the text between it and an anchor, repeated until exact. Anchors: the text start, and for texts over 5,000 units the start of the visible text (so moves on screen are short). A span's range is used only if it reads the expected text; `relocate()` (`text.rs`, tested) finds text that moved, as `locate()` does on macOS.
   - `probe_rect` (every 50 ms) locates its character once and caches the range; `span_rects` refreshes the cache, a new field drops it.
   - Rectangles are converted to logical units with the system scale factor (`GetDpiForSystem`); tested only at 96 DPI.
   - `windows/panels.rs`: tao rewrites the extended styles on every show/hide and shows with `SW_SHOW` (activating), so the card and underline windows are subclassed: `WM_WINDOWPOSCHANGING` adds `SWP_NOACTIVATE`, `WM_STYLECHANGING` keeps `WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW`, the underline window is inserted right below the card. A click on the card still activated it once (`WM_ACTIVATE`, `WA_CLICKACTIVE`: WebView2's child window answers `WM_MOUSEACTIVATE` itself), and when the card then hid, Windows gave the activation to another app (Edge instead of Notepad). The card now hands the activation back to the field's top-level window (posted after the click).
   - `set_overlay_keyable` drops `WS_EX_NOACTIVATE` and brings the card to the front while its instruction field is used, and gives the foreground back afterwards (verified 2026-11-11: typing lands in the field, Enter sends the instruction).
   - Verified: Edge `<textarea>` and Notepad (130,227 units, word in the last paragraph, visible-text anchor): the mark sits exactly under the word (Notepad: just under its own spell-check line); scrolling away hides it, scrolling back shows it in place; hovering opens the card below the word; clicking "Fehler" (3× in 3 rounds) or "Ignorieren" keeps Notepad in front; the ignored mark disappears.
   - Seen once: right after "Ignorieren" a periodic refresh that had read the old suggestions finished and drew the mark again, until the next refresh 200 ms later. A race in `refresh_underlines` (`lib.rs`), more likely on Windows because `span_rects` waits for the UIA thread.
3. `replace_range` (typed keys / `EM_REPLACESEL`), caret restore → suggestions apply. **Done** (2026-11-10):
   - `windows/replace.rs`, one job on the UIA thread: the segment must read as checked (12 tries, 25 ms apart); the field's top-level window (remembered with the field, since Chromium's elements have none) is brought to the front and the field must have the focus, because a click on the card can activate the card; the span is located from an anchor, must read the original, is selected with `Select()`, and the selection must read the original too. Classic edit controls (window class `Edit` or `RichEdit*`, e.g. Notepad) get `EM_REPLACESEL` (undoable; `SendMessageTimeout`, so a hung app does not block), everything else typed keys (`SendInput` with `KEYEVENTF_UNICODE`; Delete for an empty replacement, Enter and Tab as keys). The segment must then read as expected (up to 40 × 25 ms) before the caret is put back, shifted by the length change. Word: reads and the caret go through the paragraph table; anchors after the replaced span are shifted by the length difference until the next poll patches the table.
   - Verified 2026-11-10: Notepad (`EM_REPLACESEL`, 45 ms), Edge textarea (typed, 103 ms), the 69-page Word copy and an Outlook mail (typed, 63–92 ms): the word is replaced, the caret goes back, Ctrl+Z undoes exactly the replacement, Word keeps the formatting and the underlines below stay in place.
   - Only what changes is written (2026-11-11): original and replacement are compared word by word (longest common subsequence of tokens) and each changed part is replaced on its own, last to first, trimmed to the differing characters ("Tset" → "Test" types "es" over "se"). A rewritten paragraph was retyped whole before, which took Word over a second (reported as "not accepted" although the text arrived) and would lose formatting, footnote marks and fields inside it. The wait after typing grows with the typed length.
   - With track changes on, Word keeps overwritten text as a tracked deletion: reads after typing compare the visible text (`word::read_fresh`), so a tracked replacement counts as done and stays visible as a revision. Verified 2026-11-11 in the copy, several parts in one paragraph included. A failed check writes `replace-mismatch` with the expected and the read text around the first difference to the log.
   - Webex: applying works (2026-11-10), Chrome and Firefox too, single suggestions and "Improve" (2026-11-11). Not done: Word's AutoCorrect could change typed text (not seen yet).
4. Mouse hook (`WH_MOUSE_LL`), foreground hook, tray dot as icon variants, accent colour, window materials → parity with macOS.
   - Tray dot **done** (2026-11-11): `windows/tray.rs` draws the icon from the macOS template (black + alpha, 36 px), scaled by area to `SM_CXSMICON`, in black on a light taskbar and white on a dark one (`SystemUsesLightTheme`), with the green or red dot in the top-right corner and a transparent ring around it. The status loop in `lib.rs` draws it every 500 ms and sets it when the pixels change, so a theme or scale change shows at once. Verified on the taskbar (green, paused without a dot).
   - Mouse hook **done** (2026-11-11): `windows/mouse.rs`, a `WH_MOUSE_LL` hook on a thread of its own, notes wheel and drag positions (logical units) for `millis_since_scroll_in`, and swallows a button-down on the selection handle (with its button-up), so the click opens the rewrite card and the app keeps its selection. The decisions are a plain struct, unit-tested. Verified in the Word copy (click on the handle, scrolling).
   - Found with it: "Mit KI überarbeiten" closed the card at once. The card takes the foreground for its instruction field, which the underline tracker took for an app switch (motion) and closed the card. Emendo in front no longer counts as a switch there.
   - Foreground hook **done** (2026-11-11): `watch_app_activation` sets a `SetWinEventHook(EVENT_SYSTEM_FOREGROUND)` (out of context, own process skipped, taskbar and menus skipped) on a thread with a message loop, so marks over the previous app go at once.
   - Accent and appearance **done** (2026-11-11): `windows/theme.rs` reads the accent from `HKCU\…\DWM\AccentColor` (0xAABBGGRR) and watches that key and `Themes\Personalize` with `RegNotifyChangeKeyValue`, which sends `appearance-changed`. WebView2 follows light and dark by itself. Verified: the accent and a switch to dark mode show at once.
   - Window material **done** (2026-11-11): the settings window gets Mica behind its sidebar (`SETTINGS_MATERIAL`; `get_appearance` answers per window, and `appearance-changed` makes each window ask again). The cards stay opaque (`NATIVE_MATERIAL` is macOS only): Windows draws its backdrops on active windows, and a card never is one. Verified.
   - Settings texts (2026-11-11): no permission section on Windows, the excluded-apps hint names the taskbar icon, and the tray menu shows no shortcuts (a tray menu answers none).
   - **Step 4 is done.**
5. `EditMessages` model (WinForms), per-monitor DPI conversion, hung apps, elevated windows; installer (MSI/NSIS, signing).
   - Installer (2026-11-11): an NSIS setup per user (`installMode: currentUser`, German and English, WebView2 bootstrapper only if missing), built by `scripts/release-windows.ps1` into `%LOCALAPPDATA%\emendo-release` (not under `%LOCALAPPDATA%\Emendo`, the install folder; 6.3 MB, unsigned, so SmartScreen may warn: there is no certificate). Two things the script works around: the bundler's HTTP client fails through the institute proxy when it fetches the NSIS tools (so the script drops `HTTP(S)_PROXY`; GitHub answers directly), and a GNU build loads `WebView2Loader.dll`, which the bundler does not install (the script copies the one of `webview2-com-sys` to `src-tauri/windows/` and adds it as a resource). Verified: installs without administrator rights, starts from the Start menu, checks in Word, uninstalls.
   - Start at login (2026-11-11): the setting `start_at_login` (on by default, a switch on the General page) writes the user's `Run` value on Windows and a LaunchAgent on macOS (untested), applied at every start of a release build (dev builds skip it); the uninstaller removes the `Run` value (`windows/installer-hooks.nsh`). Verified on Windows: listed under Startup apps, starts after logging in, gone when switched off.
   - Server defaults (2026-11-11): a fresh install uses the institute's model server and LanguageTool (`DEFAULT_BASE_URL`, `DEFAULT_LANGUAGETOOL_URL`); the model stays empty (the first one the server lists).
   - Updates (2026-11-11, prepared): `tauri-plugin-updater` 2.8.1 (works with Tauri 2.3.1). At every start of a release build `check_for_update` reads `latest.json` of the newest release of github.com/chrispahm/emendo and, if it names a newer version whose signature verifies against `plugins.updater.pubkey`, notifies, installs it passively and restarts. The private update key and its password are in `%USERPROFILE%\.tauri\emendo-updater.{key,password}` on the Windows machine (back them up: without the key no installed copy accepts an update). `release-windows.ps1` signs the installer (`createUpdaterArtifacts`, only there, so `release.sh` still builds without the key) and writes `latest.json`; publish both as assets of the release `v<version>`. Not tested end to end: the repository is private (the check gets 404), and it needs a second, newer release. macOS: `release.sh` does not yet produce the `.app.tar.gz` and its entry in `latest.json`.

Keep the pure parts (offset correction, paragraph table, the line merging) free of COM so they can be unit-tested with `cargo test` like the macOS helpers.

## Notes for testing

- 2026-11-09, with the in-house servers (vLLM model, LanguageTool) in `%APPDATA%\org.emendo.app\settings.json`: in the Edge textarea LanguageTool found "Fehlre", the verification kept it, and `set-underlines` got the right range (37–43). Drawing it is step 4.2.
- **Proxy (fixed):** reqwest used `HTTP_PROXY`/`HTTPS_PROXY` from the environment (and, on macOS, the system proxy), without the exceptions Windows' PAC file makes for in-house addresses. With the institute proxy set, the servers timed out ("Sprachserver nicht erreichbar"), on this machine and on a colleague's Mac. Since then `http_client()` in `lib.rs` always connects directly (`no_proxy()`); verified with the proxy variables set. Someone who can only reach their server through a proxy would need a setting for it (not built).

- **Working on a network drive (P:):** Vite's file watcher crashed with `ECONNRESET` (start it with `CHOKIDAR_USEPOLLING=true`), `tauri dev` did not notice changed Rust files, and the first build took minutes. Building into a folder on C: helps (`CARGO_TARGET_DIR=C:\Users\<user>\emendo-target` overrides `.cargo/config.toml`'s `target.nosync`, which is there for iCloud on macOS); a checkout on C: avoids all three.
- **The tray menu and the taskbar (2026-11-11):** clicking the tray icon brings the taskbar (explorer.exe) to the front, which on macOS (menu bar) never happens: Emendo dropped the field, the menu offered "Turn Off Emendo in Windows Explorer" and "Check Whole Document" stayed disabled. The monitor now holds the app and field while the taskbar, the tray overflow or a menu is in front (`SHELL_CLASSES`). After a restart a long Word document is a field only once its table is built (≈7 s with Word in front), so the entry stays disabled until then.
- **Whole-document feedback (2026-11-11):** the check ran but showed nothing unless the menu was open during it. Now the status line reads "Document checked · N issues" afterwards, and a notification reports the result or a read failure (Windows: a balloon of the tray icon, found through the tray-icon crate's window class `tray_icon_app`, since Tauri does not expose it; macOS: `osascript display notification`, untested). Verified on Windows: "Dokument geprüft: 504 Hinweise".
- **Seen once, not explained (2026-11-11):** for one dev session (started 09:17, after two quick restarts by `tauri dev`) LanguageTool was never asked and the rewrite card showed the modes in English ("Rephrase", …), although Windows' first UI language is de-DE, LanguageTool is on in `settings.json` and its server answered. The sessions before and after were normal, and only one Emendo process ran. Both sides now log what they start with: `[emendo] config language=… system=… modes=… languagetool=…` (dev log) and `[emendo] fingerprints {languagetool, modes}` (`webview.log`). If it comes back, compare the two lines.

## Notes for the tools

- PowerShell's built-in `System.Windows.Automation` uses its own proxies and showed Win32 fields as `Pane` without patterns; the probe uses the native COM API instead, through an interop DLL it generates into `%TEMP%\emendo-uia-probe` (no SDK, Python or Rust needed).
- In PowerShell, `R` is an alias of `Invoke-History`; don't name helper functions `R`.
- `notepad.exe` is a stub: the window belongs to another PID. Take PIDs from the element.
- Searching Word's whole UIA tree takes seconds and can time out; `word-long.ps1` goes through the largest visible `_WwG` window instead.
