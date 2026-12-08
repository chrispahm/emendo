# Emendo for Google Docs (browser extension)

Google Docs draws a document on a canvas. The text is not in the DOM, so
Emendo cannot read it through the accessibility APIs it uses everywhere else,
and it has no positions to draw underlines at. This extension gets the text and
its positions from the page.

The focused Docs tab sends the rendered text and UTF-16 character positions to
the extension's background script. The browser starts Emendo in relay mode
through the `org.emendo.docs` native messaging host. The relay passes messages
to the running app on localhost, where Emendo checks the text and draws underlines.

## How it reads the text

1. **Annotated canvas (the way to stay).** If `window._docs_annotate_canvas_by_ext`
   holds the ID of an extension on Google's allowlist, Docs also renders the
   text as DOM elements (SVG rects with the text in `aria-label`) at its
   positions. Grammarly and LanguageTool work this way. Chromium's reading
   mode does too:
   [`gdocs_script.js`](https://chromium.googlesource.com/chromium/src/+/main/chrome/browser/resources/reading_mode_gdocs_helper/gdocs_script.js).
   `src/annotate.js` sets the flag to this extension's ID; until Google has
   put the ID on the allowlist, Docs ignores it.
2. **Canvas drawing calls (fallback).** `src/canvas-hook.js` watches
   `fillText` and `clearRect` on the page's canvases and keeps the text runs
   with their boxes. This works without Google, but depends on how Docs draws
   and can break with any change on Google's side.

The probe (`src/probe.js`) tells which of the two delivers text. The icon's
badge shows it:

| Badge | Meaning |
|---|---|
| **A** (green) | Annotated canvas: Docs supplies text and positions. |
| **C** (orange) | Fallback: text and underline positions from canvas drawing calls. |
| **–** (grey) | No text found (yet). |

A click on the icon outlines every text run found, green or orange by
source; hover an outline to see its text. The console of the document
logs a line `[emendo] Google Docs: …` whenever the mode changes.

## Applying suggestions

The app verifies the checked segment against the tab's latest text
and sends the replacement range in UTF-16. The probe checks the view and text
again, collapses the old selection, and clicks the new endpoints. A click
inside an old selection can start a drag and leave the wrong text selected.
The probe compares Docs' own selection rectangles, or the caret for an
insertion, with the expected positions before sending a single plain-text
paste. Apply, Improve, and the selection handle require the annotated canvas
and visible, verifiable geometry. With badge **C**, Emendo can underline
findings but refuses Apply.

Docs' selection also covers what separates a line from the next: the space
at a wrap and the paragraph mark, whose widths are not in the annotated text.
Where the range goes on to the next line, the line's selection may reach
that far past the text. A user's selection read for the state (which gets the
app's selection handle) may also end there, after a triple click for
instance; the range then stops before the space or mark. The check before a
paste never allows that at the end of the range.

The probe confirms the change in the annotated text, restores the caret
when it can, and publishes fresh state before acknowledging success. Improve
sends one paste per suggestion, back to front, and stops on the first error.

The isolated content script drives the edit. In Firefox it asks a page-world
script to dispatch the paste so Docs can read the synthetic clipboard data.
To check the edit in a document with badge **A**, apply a suggestion and use
Cmd+Z on macOS or Ctrl+Z on Windows to undo the paste. For Improve, select
text with several findings and check the result and undo history.

## Loading it for development

1. Start the development build of Emendo so it registers the native host.
   On macOS, grant Emendo Accessibility access and open your browser once
   before starting Emendo so the browser's profile directory exists.
2. **Chrome:** Open `chrome://extensions`, enable *Developer mode*, then
   choose the `extension` folder with *Load unpacked*.

   **Firefox 128 or later (including Developer Edition and Nightly):** Run
   `npm run extension:pack`. Open `about:debugging#/runtime/this-firefox`,
   click *Load Temporary Add-on*, and choose
   `dist/emendo-docs-firefox-<version>.xpi`. You can also extract the XPI
   and select its `manifest.json`. To test changes, repack and reload the
   add-on, or use *Reload* after updating the extracted copy.
3. Open and focus a document on `docs.google.com`. Firefox normally grants
   site access on installation. If access is off, open Firefox's Extensions
   menu on the Docs tab, allow Emendo to run on this site, and reload the tab.
4. With checking enabled for the browser, findings appear as underlines.
   Firefox is expected to show **C** until Google enables the annotated
   canvas for the add-on. After reloading either extension, reload the
   document tab too.

### Native host and logs

| Browser | macOS manifest | Windows manifest |
|---|---|---|
| Firefox | `~/Library/Application Support/Mozilla/NativeMessagingHosts/org.emendo.docs.json` | `%APPDATA%\org.emendo.app\NativeMessagingHosts\org.emendo.docs.firefox.json` |
| Chrome, Chromium, Edge, Brave | `~/Library/Application Support/<browser>/NativeMessagingHosts/org.emendo.docs.json` | `%APPDATA%\org.emendo.app\NativeMessagingHosts\org.emendo.docs.json` |

On Windows, Firefox reads the manifest path from the default value of
`HKCU\Software\Mozilla\NativeMessagingHosts\org.emendo.docs`. Chromium-based
browsers use their respective vendor keys.

The app log is `~/Library/Logs/org.emendo.app/emendo.log` on macOS and
`%LOCALAPPDATA%\org.emendo.app\logs\emendo.log` on Windows. Look for
`docs-listening` at startup and `docs-connected` after opening a Docs tab.
`docs-host-registration-failed` reports a registration failure count.
`docs-listen-failed` means the bridge could not start.

## The extension's ID

Google's allowlist is keyed by the extension's ID, so the ID must be the
same on every machine. `"key"` in `manifest.json` is the public key of the
Chrome Web Store item; with it, an unpacked copy has the store's ID,
`allcnekmkplkecpfodaledkmclilpaem`. Firefox uses `docs@emendo.org`, set in the
Firefox manifest fragment. `npm run extension:pack` writes three archives to
`dist/`. Each omits the development key, tests, and README.

| Archive | Use |
|---|---|
| `emendo-docs-<version>.zip` | Chrome Web Store |
| `emendo-docs-firefox-<version>.xpi` | Temporary loading in Firefox 128 and later |
| `emendo-docs-firefox-amo-<version>.xpi` | Firefox Add-ons. Requires Firefox 140 for the built-in consent prompt covering Docs content sent to Emendo. |

Docs may render the annotated canvas for the extension's publisher account
before the ID is on the allowlist. Check with another Google account to confirm
that Google has enabled it for everyone.

## Tests

`npm test` runs the extension’s document, geometry, and selection tests with the app’s tests.
