// Isolated world, document_start. The page's own world (src/annotate.js) has
// no chrome.runtime, so the extension's ID is handed over through an
// attribute of <html>, which both worlds share.
document.documentElement.dataset.emendoExtensionId = chrome.runtime.id;
