// Page world, document_start: asks Google Docs for its annotated canvas.
//
// Docs draws the document on a canvas. When window._docs_annotate_canvas_by_ext
// holds the ID of an extension on Google's allowlist, it also renders the text
// as DOM elements with their positions (see extension/README.md). Without the
// allowlist the flag does nothing, and src/canvas-hook.js is the fallback.
//
// The flag is a getter rather than a value: whether src/extension-id.js (the
// isolated world) has run yet does not matter, as long as it has when Docs
// reads the flag during its start-up.
(() => {
  const FLAG = "_docs_annotate_canvas_by_ext";
  // Another extension asked first (Grammarly, LanguageTool…): its ID stands.
  if (Object.prototype.hasOwnProperty.call(window, FLAG)) return;
  Object.defineProperty(window, FLAG, {
    configurable: true,
    enumerable: true,
    get: () => document.documentElement?.dataset.emendoExtensionId,
    // One set later (by another extension) replaces ours instead of failing.
    set(value) {
      Object.defineProperty(window, FLAG, { value, writable: true, configurable: true, enumerable: true });
    },
  });
})();
