# Windows adapter: UI Automation

**Status:** research done, design proposed; steps 1 and 2 of section 5 implemented except Word (`platform/windows.rs`, see the plan in `docs/superpowers/plans/2026-11-09-windows-adapter.md`)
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

The same document **editable** (2026-11-09, x64 machine, editing enabled; no `OPH Previewer Window` above `OpusApp`) behaves identically: `GetText` capped at 65,000 units for every `n` and every start, all 704 paragraphs walked in 975 ms (200,336 units, longest paragraph 2,997), reads of 50 paragraphs per call 1,635 units short (198,701 in 23 ms), the same cut before the table-of-contents page-number field, no pair of adjacent paragraphs reading differently, `GetVisibleRanges` one range per visible paragraph, `RangeFromPoint` `E_FAIL` between pages. The caret comes from `TextPattern2.GetCaretRange` (offset and a 1×17 rectangle, the same as the degenerate selection).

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
11. **Typing replacements** with `SendInput` and `KEYEVENTF_UNICODE` (VK_PACKET) reached RichEdit, Notepad, Chromium and Word. In Word (editable 69-page document, 2026-11-09) selecting a bold word with `Select()` and typing over it kept the formatting, and one Ctrl+Z undid exactly the replacement. In the same document `Move(Character, 3760)` from the start ended away from the word (at `sbedin…`), and the length-measured correction (section 3) found it in 3 steps. Implemented this way in `windows/replace.rs` (plan, step 3), with `EM_REPLACESEL` for classic edit controls; verified in Notepad, Edge, Word and an Outlook mail (2026-11-10).
12. **Word is much simpler than on macOS.** The tree is `OpusApp` window → `_WwF` → `_WwB` → `_WwG` (Document, the focused element), with one `Custom` element per page (`UIA_AutomationId_Word_Page_n`) holding an `Edit` "Body". The `_WwG` document range covers the **whole document** at once: none of the macOS workarounds are needed (no lazily built layout area, no `AXValue` cut at 250 characters, no caret only in the current page's text piece, no meaningless frames). The caret comes from `TextPattern2`, and selections may be multiple (`SupportedTextSelection_Multiple`; use the first). Word has no `ValuePattern`; editability shows in the text attribute `IsReadOnly` (40015, `false` here) and the MSAA state (`0x100004`, no read-only bit). Even unlicensed (Word in "Nicht lizenziertes Produkt" mode) the document could be read, selected and typed into. The page elements' own text patterns return only the page header (87 units per page), so they are no shortcut to the body text. Searching Word's whole UIA tree for the document (`FindAll`/`FindFirst` by class name) took 3.7 s and twice ran into UIA's timeout (`0x800705B4`); the monitor never searches anyway (it asks for the focused element), and tools find the largest visible `_WwG` window and call `ElementFromHandle` on it.
13. **Word and RTF `\uN` escapes:** in an `.rtf` whose non-ASCII characters were written as `\uN?` escapes, `GetText` ended each paragraph at its first such character (the rest, paragraph mark included, was missing), while the bounds still covered it. The same text in a `.docx` read correctly. Probably the same kind of cut as in 14.
14. **Word's `GetText` is unreliable for large ranges** (69-page document): it never returns more than 65,000 units, and a range over several paragraphs can end early without any error. In the table of contents, a 5-paragraph range stopped right before a page-number field (`…Vorgehensweise⇥`), dropping the field, the paragraph mark and everything after it; summed over the document, multi-paragraph reads came out 1,635 units (0.8 %) short. Every single paragraph and every pair of adjacent paragraphs read exactly like its parts, and the paragraphs tile the document without gaps or overlaps. So Word is read **one paragraph at a time** (as the macOS adapter reads Word in chunks), and offsets come from summed paragraph lengths (section 3). A chunk whose length differs from the sum of its paragraphs is the signal that a read was cut.
15. **Protected View** (`OPH Previewer Window` above `OpusApp`): the document is fully readable, but the text attribute `IsReadOnly` (40015) is `true` and `IsTextEditPatternAvailable` is `false`, while the MSAA state shows no read-only bit. The text attribute is the signal to use: such a document is skipped like read-only text on macOS. The keys go to whatever has the keyboard focus, so the overlay must not take activation, and the adapter checks the focus before typing, as `replace_via_typing()` does.

16. **Non-activating windows with Tauri** (found while implementing): tao rewrites `GWL_EXSTYLE` from its own flags on every show/hide (dropping `WS_EX_NOACTIVATE`) and shows with `SW_SHOW`. And a click into a WebView2 page can activate its top-level window regardless of `WS_EX_NOACTIVATE`/`MA_NOACTIVATE`, because WebView2's own child window answers `WM_MOUSEACTIVATE`. The adapter subclasses the panels (section 5) and hands the activation back to the user's window after such a click.

17. **Word's ranges follow edits** (editable 69-page document, 2026-11-09, `scripts/uia-probe/word-follow.ps1`): kept ranges of the caret's paragraph, of paragraphs −2, +1 and +5 and a degenerate range at the start of +5 were read again after typing "Emendo " at the start of the caret's paragraph, after an Enter there, and after Ctrl+Z.
    - Ranges after the edit keep their text and extent; the text between kept ranges grows by exactly the typed length (1,133 → 1,140 → 1,141 units). The degenerate range stays at the start of its paragraph.
    - Text typed at the start of a kept paragraph range becomes part of it (`Emendo Fehlre⏎`). After the Enter the kept range spans both halves (`Emendo ⏎Fehlre⏎`), so a split shows as a paragraph mark inside an entry.
    - One Ctrl+Z undid the typing and the Enter together, and every kept range was back at its old extent.
    - So the paragraph table can be **patched instead of rebuilt**: keep each paragraph's UIA range, re-read only entries whose text changed, split an entry that now contains a paragraph mark, and shift later offsets by the length difference. Implemented this way (`windows/paragraphs.rs`): typing, Enter, deleting across a paragraph mark and undoing them were followed without a rebuild, and the table then matched a fresh walk (2026-11-10, plan step 2). How Word moves a kept range when its paragraph mark is deleted was not looked at directly; the table re-walks from any entry whose marks changed or whose start is no longer a paragraph start, which covers either behaviour.
    - The keys of the first run never arrived although Word was in front and `SendInput` reported no error; they were sent about 300 ms after `AppActivate` and `Select()`. With 800 ms they arrived. Typing therefore checks the text afterwards (as `replace_via_typing()` does).

18. **Word's other text areas** (same document, 2026-11-09, caret placed by hand, read with `probe.ps1` and small scratch tools):

    | Area | Focused element (`GetFocusedElement`) | Text and caret |
    |---|---|---|
    | Footnote | `Edit` "Fußnotenbereich", child of the page element (`Custom` "2-Seite"), no window handle, empty class name | only that page's footnotes (386 units); offsets count from its start; `TextPattern2` caret and rectangles. A footnote number (` 2`) is one `Character` unit less than its text, so moves need the length correction |
    | Footer (header the same way) | `Edit` "Fußzeile -Abschnitt 1-", child of the page element | only its own text (`2⏎`, a page-number field); own offsets, caret |
    | Text box | `Image` (50006) "Textfeld 2", child of the page body (`Edit` "58-Seiteninhalt"); MSAA state `0x300006` | own text (`Test test`), selection with a 1-px caret rectangle, `RangeFromPoint`; **no `TextPattern2`** |
    | Comment (modern comments) | **not reported**: `GetFocusedElement` returns the `_WwG` document with `HasKeyboardFocus` false, no selection and a caret without rectangle | the field is a `NetUIElement` subtree below the page: `Custom` "Sidetrack" → "gehostete Steuerung" → `NetUIHWNDElement` → comment card. A reply being written is `Edit` "Antworten" (`cardEditor_…`), `ValuePattern` not read-only, text, caret and word rectangles. A posted comment is `Edit` "Kommentarinhalt" (`postEditor_…`), readable but `ValuePattern.IsReadOnly` true. Found only with `FindFirst(Descendants, HasKeyboardFocus = true)` from the `OpusApp` element: 130–142 ms; from the `_WwG` element it finds nothing |
    | Track changes | `_WwG` as usual | **deleted text stays in the text**: after deleting "einbezogen" and typing "test " the paragraph grew from 1,604 to 1,609 units; the deleted word still reads, has a rectangle, and has no strikethrough attribute. Runs carry `AnnotationTypes` (40031): `TrackChanges` 60005 with `InsertionChange` 60011 or `DeletionChange` 60012 |

    - The same attribute also marks text with a comment (`Comment` 60003) and **Word's own spelling errors** (`SpellingError` 60001, e.g. "Legehennenhaltung", "test"). Iterating a paragraph by `TextUnit_Format` runs (clipped to the paragraph) covered it exactly (run lengths summed to the paragraph length).
    - Consequences for the adapter: footnotes, headers/footers and text boxes are small separate fields that the generic UIA path can already read (the `_WwG` skip doesn't catch them; the text box needs the selection fallback for the caret). Comments need an extra lookup when the focused element is a `_WwG` without keyboard focus. Tracked deletions must be cut out of the text that is checked (runs with `DeletionChange`), with offsets mapped back, or the paragraph is skipped. Done that way since 2026-11-11 (finding 20).
    - Activating Word by process ID (`WScript.Shell.AppActivate(pid)`) once brought Word's floating "Layoutoptionen" button window to the front instead of the document; activating by window title worked.

19. **The apps that matter at the institute** (2026-11-10, Office LTSC 2024 16.0.17932, Webex 46.10, Firefox 159, Chrome 157; caret placed by hand, read with `probe.ps1` and scratch tools). Edge: section 2.

    | App | Focused element | Text, caret, bounds | For the adapter |
    |---|---|---|---|
    | Outlook (classic; the new Outlook is not installed) | compose body: `_WwG` Document "Unbenannte Nachricht" in `rctrl_renwnd32` | like Word: text, `TextPattern2` caret, rectangles, `RangeFromPoint` | the `_WwG` skip **skipped every Outlook mail**; since 2026-11-10 they are read through Word's paragraph table (verified in a mail). The last paragraph of a mail has no paragraph mark, and text typed after it lies outside its kept range, so the caret's entry takes the fresh paragraph range |
    | PowerPoint | `Pane` (aid 1071, `mdiClass`) with `HasKeyboardFocus` false and no `TextPattern`; no element below it has keyboard focus, its only child is a `TitleBar`; MSAA on `mdiClass` has no children (checked with the caret visibly in a title placeholder) | **nothing through UIA or MSAA.** The COM object model has it: `GetActiveObject("PowerPoint.Application").ActiveWindow.Selection` (type 3 = text), `ShapeRange(1).TextFrame.TextRange` (text, 15 chars), `Selection.TextRange.Start` (caret, 1-based), `Words(n).BoundLeft/Top/Width/Height` in points, `ActiveWindow.PointsToScreenPixelsX/Y` → screen pixels (matched the screenshot) | needs its own COM path (an `Office` field kind); replacing through it (undo) is not measured |
    | Webex | `Edit` `TextInputBox` (Qt), `ValuePattern` writable | text, caret offset (`TextPattern2`), word rectangles; `Character` = UTF-16. **The caret has no rectangle** (neither caret range nor degenerate selection) | works through the generic path; at the end of the text there is no next character, so `caret_bounds` now takes the previous character's right edge (fixed 2026-11-10) |
    | Firefox | textarea / contenteditable: `Edit` / `Group` (Gecko), writable | text, caret, selection and rectangles **after a real click** (with only `autofocus` both were empty). contenteditable joins `<p>` paragraphs without a separator (`Test.Zweite`), the paragraph unit still splits them; `Character` = code points in a textarea, UTF-16 in contenteditable. In a **cross-origin iframe** (MDN demo) the focus was first reported on the iframe's Document, later on the textarea, but **never with a caret or selection** | generic path; fields in cross-origin iframes get no caret (status dot only, no "check around the caret") |
    | Chrome | `Edit` in the iframe (MDN demo) directly | text, selection (no rectangle at the end of the text), word rectangles; no `TextPattern2` (as Edge). The first query found nothing: Chromium builds its tree after the first client request | generic path; same end-of-text fallback as Webex. Past the last character Chrome has one more, invisible character with a 1×1 rectangle outside the field (at x 306 for a field at 751), which the old "next character" step took as the caret; `caret_bounds` now ignores rectangles lower than 2 px |

    - Probing hints: activating by title failed for Webex (Qt); by process ID it worked. Qt also reports `HasKeyboardFocus` on the field's containers, so `FindFirst(HasKeyboardFocus)` returns the outermost one; take `GetFocusedElement` when it has a `TextPattern`. Firefox's `GetSelection` on a document returned an empty array, on a field without caret too.

20. **Typing and reading with track changes on** (2026-11-11, the 69-page copy with "Änderungen nachverfolgen" on, 113 revisions, view "Alle Markups"):
    - Selecting with `Select()` and typing works as usual, but Word keeps the overwritten text as a tracked deletion, which `GetText` still returns: selecting "lt" in "halten" and typing "b" reads "haltben", a whole word typed over reads "haltenhaben", and Delete on a selection changes nothing in the text read. So a replacement looks rejected unless the deleted text is left out of what is compared.
    - `AnnotationTypes` (40031) on a whole paragraph returns every annotation type in it as an array (never "mixed"), 0.6 ms per paragraph: whether it contains `DeletionChange` (60012) is known with one call. 17 of 705 paragraphs did.
    - In those, `TextUnit_Format` runs (clipped to the paragraph) separate deleted text exactly, deleted paragraph marks and single letters ("In-O[o]vo") included; about 3 ms per run, 48 ms per paragraph. Their lengths add up to the paragraph, but a **footnote mark is a run of its own whose `GetText` is empty**, so the walk must step over empty runs instead of stopping.
    - A deletion can move without changing the raw text or the paragraph's annotation types (the last "e" of "endete" deleted, then the middle one instead): the paragraph being edited is read afresh, others are compared by raw text and types.
    - Not measured: whether deleted text is still in `GetText` with the view set to "Einfaches Markup". Format changes (60014, seen 8 times) are not treated as deletions.
    - **Moved text cannot be told apart (2026-11-11):** a sentence moved with track changes (cut and pasted into another paragraph, shown green: double strikethrough where it was, double underline where it is) reads at both places, and both runs carry the same `AnnotationTypes` (`TrackChanges` 60005, `MoveChange` 60013). Strikethrough (40026) reads 0 at both, underline (40024) is not supported, and `AnnotationObjects` (40032) gives one element at both, named "Nachverfolgte Änderungen ausblenden." with no annotation type name or author. So moved text stays in the checked text at both places (the offsets are right; the old place is checked once more). Telling them apart would need Word's object model (`Revision.Type` `wdRevisionMovedFrom`).

21. **PowerPoint's object model** (2026-11-12, PowerPoint 16.0 of Office LTSC 2024; a windowless presentation of its own, `Presentations.Add(0)`, closed unsaved, plus the user's open window read only):
    - The focused element is a `Pane` whose `ClassName` is **empty**; its `NativeWindowHandle` is the `mdiClass` window (its Win32 class tells it apart).
    - **No ROT needed:** `AccessibleObjectFromWindow(mdiClass, OBJID_NATIVEOM, IID_IDispatch)` returns that window's `DocumentWindow` (its `Caption` is the file name). The other PowerPoint windows (command bars, `RICHEDIT60W`) answer it with objects that have no `Caption`. `GetActiveObject` works too, but Office registers in the ROT only after it first loses the focus, and it gives only the active window.
    - `Window.Selection.Type` 3 = text; `Selection.TextRange` is the caret (`Start` 1-based, `Length` 0) or the selection; its `Parent` is the `TextFrame`, whose `Parent` is the `Shape` (`Left`/`Top`/`Width`/`Height` in points). A table cell's shape has no `Id` and the right `Left`/`Top`. `ActivePane.ViewType` 1 = the slide pane (9 is the whole window in normal view).
    - Offsets are **UTF-16 units**: "ab😊cd" has `Length` 6, `Characters(3,2)` is the emoji and `Characters(4,1)` returns the whole pair. Paragraphs end in `\r`, a line break is `\v` (0x0B).
    - `Characters(s,l).Lines()` is **cut to the range**: a range across three lines gives three lines, the first starting at the range's first character, with `BoundLeft/Top/Width/Height` (points) of exactly that part. An empty range has no bounds (empty values). `Window.PointsToScreenPixelsX/Y` turns points into screen pixels (matched a screenshot on 2026-11-10).
    - Setting `Text` on `Characters(s,l)` replaces the part and **keeps its formatting** (bold kept over "XYZ" written into a bold word); `Characters(s,0).Text = …` inserts, `.Text = ""` deletes. A whole-text range taken before the edit reads the new text.
    - Not measured yet: undo of such edits, table cell text bounds in a real window (in the windowless one they came relative to the cell: 7.2, 0), the notes pane, and speed per call in a large deck.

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
- **Word:** whether deleted text also stays in the text with the view set to "Einfaches Markup" (finding 18 measured it while deleted text was shown). Reading the long document is measured both in Protected View and editable (same results); a typed replacement keeps formatting and undoes in one step (finding 11).
- Mixed-DPI multi-monitor setups.
- Whether UIA text-changed events are reliable enough in Chromium to replace part of the polling.
