# Windows adapter: UI Automation

**Status:** research done, design proposed; step 1 of section 5 implemented (`platform/windows.rs`, see the plan in `docs/superpowers/plans/2026-11-09-windows-adapter.md`)
**Date:** 2026-11-06

## Goal

Make Emendo work on Windows with the same frontend and the same platform contract (`src-tauri/src/platform/mod.rs`): read the focused field, underline suggestions on their words, apply a suggestion in place, rewrite a selection. This document records how Windows exposes text to other processes, what was measured on a real machine, and how `platform/windows.rs` should use it.

Measured on Windows 11 Home 10.0.26300 (ARM64, 96 DPI, 1024×768) with Notepad 11.2402 (RichEdit), Microsoft Edge (Chromium), the Claude desktop app (Electron), a WinForms TextBox and RichTextBox, and a plain Win32 `EDIT`; on 2026-11-08 also Word for Microsoft 365 16.0.17928 (unlicensed, 1512×906), with a generated test `.docx`. Classic Outlook, Teams and Chrome were not installed and are untested (see *Open points*). The probe that produced every number below is in `scripts/uia-probe/` (`probe.ps1` for any field, `word-long.ps1 -Title …` for long Word documents; both only read, unless `probe.ps1` gets `-Replace`). On 2026-11-09 a real 69-page Word document was measured too.

## 1. How Windows exposes the tree

**One client API: UI Automation (UIA).** A client creates `CUIAutomation8` (COM, `UIAutomationCore.dll`) and gets `IUIAutomation`. Under it, three kinds of providers answer:

| Provider | Who | What a client sees |
|---|---|---|
| Native UIA | Chromium (Edge, Chrome, Electron, WebView2), WinUI/XAML, WPF, Word, RichEdit (Notepad uses `RichEditD2DPT`) | full patterns, incl. `TextPattern` |
| UIA's built-in proxies | Win32 common controls (`EDIT`, `RichEdit20W`, …) when the app does not answer `WM_GETOBJECT` itself | `TextPattern`, `TextPattern2`, `ValuePattern` |
| MSAA bridged to UIA | apps that answer with their own `IAccessible`, e.g. .NET Framework WinForms | `ValuePattern` + `LegacyIAccessible` only, **no `TextPattern`** |

The tree is one desktop root → top-level windows → elements. Each element has `ControlType` (Edit, Document, Group, …), `ClassName` (Chromium passes the HTML `class` attribute through, e.g. `tiptap ProseMirror`), `FrameworkId` (`Win32`, `WinForm`, `Chrome`, `XAML`, …), `AutomationId` (HTML `id` in Chromium), `ProcessId`, `NativeWindowHandle` (0 for Chromium's virtual elements), `IsPassword`, `HasKeyboardFocus`, `BoundingRectangle`.

Text lives in **patterns**, not attributes:

- `TextPattern`: `DocumentRange`, `GetSelection()`, `GetVisibleRanges()`, `RangeFromPoint()`. Ranges (`IUIAutomationTextRange`) are opaque: `GetText`, `Move`/`MoveEndpointByUnit` (Character, Word, Line, Paragraph, …), `MoveEndpointByRange`, `CompareEndpoints`, `ExpandToEnclosingUnit`, `GetBoundingRectangles` (one rectangle per line), `Select()`, `FindText`.
- `TextPattern2`: `GetCaretRange()` (Win32 Edit/RichEdit, Notepad, Word; **not** Chromium).
- `ValuePattern`: `Value`, `IsReadOnly`, `SetValue` (replaces everything, loses undo).

**There are no character offsets anywhere in UIA.** Everything Emendo does in UTF-16 offsets has to be translated through ranges (section 3).

### Mapping from the macOS adapter

| macOS (`platform/macos.rs`) | Windows |
|---|---|
| `AXFocusedUIElement` (system-wide, then frontmost app) | `IUIAutomation::GetFocusedElement` |
| `AXRole` / `AXSubrole` = `AXSecureTextField` | `ControlType` / `IsPassword` |
| settable `AXValue`, `AXEditableAncestor` (read-only check) | `ValuePattern.IsReadOnly`; without `ValuePattern` (contenteditable): MSAA state lacks `STATE_SYSTEM_READONLY` (0x40) |
| `AXValue`, `AXNumberOfCharacters`, `AXStringForRange` | `DocumentRange.GetText(-1)`, or `GetText` of a sub-range (Word: per paragraph, 4.14) |
| `AXSelectedTextRange` | `GetSelection()[0]` → offsets (section 3) |
| caret bounds | `TextPattern2.GetCaretRange`; else the degenerate selection range's rectangle; else the next character's |
| `AXBoundsForRange`, text-marker bounds, Chromium text leaves | `range.GetBoundingRectangles()` — already one rectangle per line, in every app tested |
| `AXRangeForPosition` at the field edges | `GetVisibleRanges()` (union), `RangeFromPoint()` |
| `AXWindow` hash | the top-level window's `NativeWindowHandle` |
| `AXManualAccessibility` (Electron) | not needed; one query wakes Chromium (section 4.6) |
| `AXSelectedText` = replacement | no UIA equivalent: `Select()` + typed keys, or `EM_REPLACESEL` for Win32 edits |
| `AXIsProcessTrusted` | no permission exists; elevated windows are unreachable instead (4.9) |

## 2. Measurements

Sample text `Hallo Welt 😀 Test.⏎Zweite Zeile mit Fehlre und äöü.` (an emoji outside the BMP, a line break, umlauts). "Offset → range" means `Move(Character, n)` from the document start with `n` the UTF-16 offset.

| | Win32 RichEdit (WinForms RichTextBox) | Notepad (RichEditD2DPT) | Plain Win32 `EDIT` | WinForms TextBox | Edge `<textarea>`, `<input>` | Edge `contenteditable` | Electron (Claude, ProseMirror) | Word (`.docx`) |
|---|---|---|---|---|---|---|---|---|
| Control type | Document | Document | Document | Edit | Edit | Group | Edit | Document (`_WwG`) |
| `TextPattern` | ✔ | ✔ | ✔ | **✘** (Value only) | ✔ | ✔ | ✔ | ✔ (no `ValuePattern`) |
| `TextPattern2` (caret) | ✔ | ✔ | ✔ | – | ✘ | ✘ | ✘ | ✔ |
| Line break in text | `\r` | `\r` | `\r\n` | `\r\n` | `\n` | `\n` per `<p>` | `\n` | `\r`; table cell end `\a` (U+0007) |
| `Character` unit = | UTF-16 unit | UTF-16 unit | code point, `\r\n` = 1 | – | code point | code point | (Chromium) | code point |
| Offset → range direct | ✔ | ✔ | off by 1 per emoji / CRLF | – | off by 1 per emoji | off by 1 per emoji | (Chromium) | off by 1 per emoji |
| Offset → range with correction (3.) | ✔ | ✔ | ✔ | – | ✔ | ✔ | (Chromium) | ✔ |
| `FindText` | ✔ | ✔ | ✔ | – | **wrong after an emoji** | **wrong after an emoji** | (Chromium) | ✔ |
| Word bounds | ✔ | ✔ | ✔ | – | ✔ | ✔ | (Chromium) | ✔ |
| Off-screen range bounds | – | none | – | – | – | none | – | none |
| `Select()` + `SendInput` replace | ✔ | ✔ | ✘ in the test host¹ | – | ✔ | ✔ | not tried | ✔ (even unlicensed) |
| `EM_SETSEL` + `EM_REPLACESEL` | – | – | ✔, undoable | – | – | – | – | – |

¹ The typed keys did not arrive in a raw `EDIT` created inside a WinForms window, while `EM_REPLACESEL` worked. Probably an artefact of the test host; either way every typed replacement must be verified (the macOS adapter already does).

**Speed on a 105,677-character document** (750 paragraphs; target word at the very end):

| | Notepad | Edge `contenteditable` |
|---|---|---|
| `GetText(-1)` whole document | 7 ms | 18 ms |
| `Move(Character, 105659)` from the start | 5 ms | **1,025 ms** |
| Offset of a range end (text length from the start) | 2 ms | 34 ms |
| `GetVisibleRanges()` | 1 range | 23 ranges (one per line), union [0, 1539) |

Word, on a 16,918-character `.docx` (6 pages): `GetText(-1)` of the whole document 1 ms, `Move(Character, 16910)` from the start **190 ms**, offset of a range end 1 ms, walking all 127 paragraphs with `ExpandToEnclosingUnit(Paragraph)` 188 ms.

**Word, real document** (a 69-page study, 200,336 UTF-16 units, 704 paragraphs, 48 table cells, a table of contents; opened in Protected View; read only):

| | |
|---|---|
| `GetText(-1)` / `GetText(n)` of the whole document | **always 65,000 units**, whatever `n`, also from any start (3–7 ms) |
| Walk all paragraphs (`Move(Paragraph, 1)` + `ExpandToEnclosingUnit` + `GetText`) | 950–1,316 ms (≈1.4 ms per paragraph), 200,336 units |
| `Move(Paragraph, 700)` | 2 ms |
| `Move(Page, 1)` ×69 | 62 ms |
| `Move(Character, n)` | ≈13 µs per character (60,000: 777 ms) |
| Offset 64,800 from the start (move + correction) | 899 ms |
| `GetVisibleRanges()` | 23 ranges in 1 ms (one per visible paragraph) |
| Bounds of 50 consecutive words | 79 ms |
| Bounds of a 125-unit paragraph | 2 line rectangles, 7 ms |
| `RangeFromPoint` on text / outside the page | 3–6 ms / `E_FAIL` |

Chromium's and Word's ranges are fine for local moves but cost about 10 µs per character for long ones; RichEdit is fast either way.

## 3. Offsets: the one hard problem

Emendo's checker, cache and suggestions are all UTF-16 offsets. UIA has none, and providers disagree on what a `Character` is. The reliable translation, verified in every app above:

- **Range → offset:** clone the document range, move its end to the range's endpoint (`MoveEndpointByRange`), take `GetText(-1).Length`. Exact by construction, because it counts the text itself.
- **Offset → range:** `Move(Character, n)` from an anchor whose offset is known, measure the real offset as above, `Move` again by the difference, repeat until it is exact (one step in RichEdit, two after emojis in Chromium; give up after ~6). Same for the end. Never trust `FindText` (Chromium) or a raw character count.
- **Anchors instead of the document start:** in Chromium and Word a move costs about 10 µs per character, so long moves are slow. Keep the range of each segment that was read (the caret's paragraph, the visible paragraphs: `ExpandToEnclosingUnit(Paragraph)`) together with its offset, and move from the nearest anchor. Then underlining a suggestion is a move of a few hundred characters. Drop anchors whenever the text changes.
- **Word needs its own reading (section 4.14):** `GetText` stops at 65,000 units and can drop the rest of a multi-paragraph range, so "text length from the start" is wrong there. Word's offsets come from a paragraph table instead: one entry per paragraph (its range and its start offset, the sum of the lengths before), built by walking paragraphs (≈1.4 ms each, so in the background for long documents) and updated when a read paragraph changes length. Offset → range is then `Move(Paragraph)` to the entry (fast) plus a short corrected character move inside the paragraph; range → offset is the entry's start plus the text length from the paragraph start.
- **Verify before use**, as on macOS: a range is only used for an underline or a replacement after `GetText` returns exactly the expected text (`locate()` already does this for relocated suggestions).
- Line breaks differ (`\r`, `\r\n`, `\n`, Word's `\a` after table cells); `is_paragraph_separator` already accepts all of them. With `\r\n` an empty segment sits between the two units, which the segmenter has to skip.

## 4. Other findings and pitfalls

1. **WinForms / MSAA-only fields** (seen: .NET Framework `TextBox`) have no `TextPattern`. If the element has a window handle of an edit class, use window messages, which the system marshals across processes: `WM_GETTEXT`, `EM_GETSEL`, `EM_POSFROMCHAR` (+ `ClientToScreen`), `EM_SETSEL` + `EM_REPLACESEL` (undoable, verified). Otherwise treat the field as unsupported (like apps without bounds on macOS).
2. **Chromium has no caret pattern.** The degenerate selection range has a 1-px rectangle where the caret is (not at position 0 of an `<input>`; then measure the next character).
3. **Chromium element rectangles cover the whole content** (a long `contenteditable` was 39,055 px tall). Clip to the window and the nearest scrolling ancestor (`ScrollPattern`), like `visible_rect()` does with `AXScrollArea`.
4. **Passwords:** `IsPassword` is true for `<input type=password>` and native password boxes; Chromium's text there is `••••`. The login-label heuristics (`is_login_field`) carry over with `Name`, `AutomationId`, `HelpText`.
5. **Read-only text:** the Chromium root `Document` reports MSAA state `0x100044` (read-only bit set), the editor `0x100004`. Non-editable text must stay unchecked, as on macOS.
6. **Chromium builds its tree lazily.** A `FindAll` before any focus query saw only the browser UI (3 elements); after `GetFocusedElement` the page content was there (12). Electron is presumably the same (not observed: the Claude app's tree was already built when probed). So: when a Chromium window comes to the front, ask for the focused element once and retry on the next poll, instead of concluding there is no field. No `AXManualAccessibility` counterpart is needed.
7. **Bounds are physical pixels** in virtual-screen coordinates (multi-monitor origin can be negative). The platform `Rect` is "logical points" today; on Windows the adapter should stay in physical pixels and convert per monitor where `lib.rs` positions windows (mixed-DPI setups otherwise drift). Not testable on this single 96-DPI screen.
8. **Process identity:** `notepad.exe` is a stub that starts the Store app under another PID; always take the PID from the element. The excluded-apps list keys on bundle IDs; on Windows use the executable name (`notepad.exe`, `WindowsTerminal.exe`), or the AUMID for packaged apps.
9. **Elevated windows** (administrator terminals, installers) are unreachable from a normal-integrity process (UIPI): UIA calls fail and typed keys are dropped. Treat them as "no field". The probe itself ran elevated, so this was not observed here. Reaching them needs `uiAccess=true` (signed, installed under Program Files); not worth it.
10. **Threading and hangs:** UIA client calls belong on a dedicated MTA thread, never on the Tauri main thread (Microsoft's guidance: a client must not call UIA from a thread that owns windows it may query, or it can deadlock). A hung target app blocks calls: set `IUIAutomation2::ConnectionTimeout`/`TransactionTimeout` (e.g. 500 ms) and skip own PIDs before calling.
11. **Typing replacements** with `SendInput` and `KEYEVENTF_UNICODE` (VK_PACKET) reached RichEdit, Notepad, Chromium and Word (undo not checked yet).
12. **Word is much simpler than on macOS.** The tree is `OpusApp` window → `_WwF` → `_WwB` → `_WwG` (Document, the focused element), with one `Custom` element per page (`UIA_AutomationId_Word_Page_n`) holding an `Edit` "Body". The `_WwG` document range covers the **whole document** at once: none of the macOS workarounds are needed (no lazily built layout area, no `AXValue` cut at 250 characters, no caret only in the current page's text piece, no meaningless frames). The caret comes from `TextPattern2`, and selections may be multiple (`SupportedTextSelection_Multiple`; use the first). Word has no `ValuePattern`; editability shows in the text attribute `IsReadOnly` (40015, `false` here) and the MSAA state (`0x100004`, no read-only bit). Even unlicensed (Word in "Nicht lizenziertes Produkt" mode) the document could be read, selected and typed into. The page elements' own text patterns return only the page header (87 units per page), so they are no shortcut to the body text. Searching Word's whole UIA tree for the document (`FindAll`/`FindFirst` by class name) took 3.7 s and twice ran into UIA's timeout (`0x800705B4`); the monitor never searches anyway (it asks for the focused element), and tools find the largest visible `_WwG` window and call `ElementFromHandle` on it.
13. **Word and RTF `\uN` escapes:** in an `.rtf` whose non-ASCII characters were written as `\uN?` escapes, `GetText` ended each paragraph at its first such character (the rest, paragraph mark included, was missing), while the bounds still covered it. The same text in a `.docx` read correctly. Probably the same kind of cut as in 14.
14. **Word's `GetText` is unreliable for large ranges** (69-page document): it never returns more than 65,000 units, and a range over several paragraphs can end early without any error. In the table of contents, a 5-paragraph range stopped right before a page-number field (`…Vorgehensweise⇥`), dropping the field, the paragraph mark and everything after it; summed over the document, multi-paragraph reads came out 1,635 units (0.8 %) short. Every single paragraph and every pair of adjacent paragraphs read exactly like its parts, and the paragraphs tile the document without gaps or overlaps. So Word is read **one paragraph at a time** (as the macOS adapter reads Word in chunks), and offsets come from summed paragraph lengths (section 3). A chunk whose length differs from the sum of its paragraphs is the signal that a read was cut.
15. **Protected View** (`OPH Previewer Window` above `OpusApp`): the document is fully readable, but the text attribute `IsReadOnly` (40015) is `true` and `IsTextEditPatternAvailable` is `false`, while the MSAA state shows no read-only bit. The text attribute is the signal to use: such a document is skipped like read-only text on macOS. The keys go to whatever has the keyboard focus, so the overlay must not take activation, and the adapter checks the focus before typing, as `replace_via_typing()` does.

## 5. Proposed design for `platform/windows.rs`

Same public functions as `macos.rs`, same events and snapshot (`FieldSnapshot` stays unchanged).

**Dependencies:** the `windows` crate (Microsoft's bindings) under `[target.'cfg(windows)'.dependencies]`, features `Win32_UI_Accessibility`, `Win32_System_Com`, `Win32_UI_WindowsAndMessaging`, `Win32_UI_Input_KeyboardAndMouse`, `Win32_Graphics_Gdi`, `Win32_Graphics_Dwm`, `Win32_UI_HiDpi`, `UI_ViewManagement` (accent colour). Raw bindings rather than a wrapper crate, matching the macOS adapter.

**Text models** (like `TextModel` on macOS):

| Model | When | Read | Bounds | Replace |
|---|---|---|---|---|
| `Uia` | element has `TextPattern` | `GetText` on ranges; offsets per section 3 | `GetBoundingRectangles` | `Select()`, check the selection reads the original, then `EM_REPLACESEL` if it is a Win32 edit window, else typed keys; verify; put the caret back with `Select()` on a degenerate range |
| `UiaParagraphs` | Word (`_WwG`), and any provider whose whole-document read is capped or cut | one paragraph per `GetText`; offsets from the paragraph table (section 3) | `GetBoundingRectangles` | as `Uia` |
| `EditMessages` | Win32 edit window without `TextPattern` (WinForms) | `WM_GETTEXT`, `EM_GETSEL` | `EM_POSFROMCHAR` | `EM_SETSEL` + `EM_REPLACESEL` |
| none | only `ValuePattern` | – | – | unsupported (no underlines) |

**Monitor:** the existing 250 ms poll of the focused element, on its own MTA thread with timeouts. `FieldSnapshot` mapping: `window` = top-level HWND, `text` via `GetText(-1)` up to `FULL_TEXT_LIMIT`, else the caret paragraph (`ExpandToEnclosingUnit(Paragraph)` around the caret) and the visible paragraphs (union of `GetVisibleRanges`). A UIA focus-changed event handler can be added later to react faster; polling stays the source of truth, because events are inconsistent across providers.

**Rest of the platform surface:**

| Function | Windows |
|---|---|
| `make_overlay_panel`, `raise_panel_level` | `WS_EX_NOACTIVATE \| WS_EX_TOOLWINDOW \| WS_EX_TOPMOST`; show with `SW_SHOWNOACTIVATE` |
| `set_overlay_keyable` | drop `WS_EX_NOACTIVATE` while the instruction field is in use (the target app is then deactivated; the remembered element and range survive) |
| underline layer | `set_ignore_cursor_events(true)` (already in `lib.rs`) = `WS_EX_TRANSPARENT \| WS_EX_LAYERED` |
| `start_scroll_watch`, `set_click_target`, `take_handle_click`, `millis_since_scroll_in` | `WH_MOUSE_LL` hook (wheel, drags, swallowing the click on the selection handle) |
| `watch_app_activation` | `SetWinEventHook(EVENT_SYSTEM_FOREGROUND)` |
| `frontmost_pid`, `cursor_position`, `display_bounds` | `GetForegroundWindow`/`GetWindowThreadProcessId`, `GetCursorPos`, `MonitorFromRect`/`GetMonitorInfo` (work area) |
| `accent_color`, `watch_appearance` | `UISettings.GetColorValue(Accent)`, `WM_SETTINGCHANGE` "ImmersiveColorSet" |
| `set_status_dot` | no view to add to a tray icon: switch between pre-rendered icons with the dot |
| `accessibility_status`, `request_accessibility_prompt`, `open_accessibility_settings` | always true / no-op; the settings page hides the permission section |
| `preferred_languages` | `GetUserPreferredUILanguages` |
| `copy_text` | clipboard (`OpenClipboard`/`SetClipboardData`) |
| card material | `Effect::Acrylic` or `Mica` instead of `Popover`/`Sidebar` |

**Order of work:**

1. Adapter skeleton behind `cfg(windows)`, monitor + `FieldSnapshot` for `Uia` fields (Notepad, Edge) → checks run, no underlines yet.
2. Offset mapping with anchors, the `UiaParagraphs` model for Word, `span_rects`, `probe_rect`, overlay window styles → underlines and cards.
3. `replace_range` (typed keys + `EM_REPLACESEL`), caret restore → suggestions apply.
4. Mouse hook, foreground hook, tray dot, accent, Acrylic → feature parity.
5. `EditMessages` model, DPI conversion, timeouts and elevated windows hardened; installer (`tauri build` → MSI/NSIS, code signing).

## Open points

- **Classic Outlook (Word's editor), new Outlook and Teams (WebView2), Chrome, Firefox** were not installed: run `scripts/uia-probe/probe.ps1` in each before relying on them.
- **Word:** whether paragraph ranges follow edits (so the paragraph table can be updated instead of rebuilt), comments, footnotes, headers, text boxes and track changes, and whether a typed replacement keeps Word's undo and formatting. The long document was measured in Protected View only, so its typing and caret behaviour while editing are untested.
- Mixed-DPI multi-monitor setups.
- Whether UIA text-changed events are reliable enough in Chromium to replace part of the polling.
