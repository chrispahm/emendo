# Emendo for Google Docs (browser extension)

Google Docs draws a document on a canvas. The text is not in the DOM, so
Emendo cannot read it through the accessibility APIs it uses everywhere else,
and it has no positions to draw underlines at. This extension gets the text and
its positions from the page.

The focused Docs tab sends the rendered text and UTF-16 character positions to
the service worker. Chrome starts Emendo in relay mode through the
`org.emendo.docs` native messaging host. The relay passes messages to the
running app on localhost, where Emendo checks the text and draws underlines.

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
| **C** (orange) | Fallback: text from the canvas drawing calls. |
| **–** (grey) | No text found (yet). |

A click on the icon outlines every text run found, green or orange by
source; hover an outline to see its text. The console of the document
logs a line `[emendo] Google Docs: …` whenever the mode changes.

The selector for the annotated elements (`ANNOTATED` in `src/probe.js`)
finds the text in a live document: on the publisher's account the badge
shows **A** and the outlines sit on the words (December 2026).

## Loading it for development

1. Open `chrome://extensions`, turn on *Developer mode*.
2. *Load unpacked* → choose this `extension` folder.
3. Start Emendo on macOS with Accessibility access. On startup it registers the
   native host for compatible browsers whose profile directory exists.
4. Open and focus a document on `docs.google.com`. With checking enabled for
   the browser, findings appear as underlines. Look for `docs-` lines in
   `~/Library/Logs/org.emendo.app/emendo.log` to confirm the connection.
5. After changing the extension, click the reload arrow on its card and
   reload the document tab.

## The extension's ID

Google's allowlist is keyed by the extension's ID, so the ID must be the
same on every machine. `"key"` in `manifest.json` is the public key of the
Chrome Web Store item; with it, an unpacked copy has the store's ID,
`allcnekmkplkecpfodaledkmclilpaem`. `npm run extension:pack` writes the zip
for the store to `dist/` and leaves `key` out, as the store refuses it.

Docs may render the annotated canvas for the extension's publisher account
before the ID is on the allowlist. A badge **A** there proves the
selector, not the allowlist: check with another Google account.

## Tests

`npm test` runs the extension’s geometry and document tests with the app’s tests.
