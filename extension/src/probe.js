// Isolated world, document_idle: finds out how this document's text can be
// read, tells the service worker (which shows it on the icon's badge), and on
// request outlines the text found, to check the geometry by eye.
//
//   annotated  Docs renders the annotated canvas: the text is in the DOM.
//   canvas     only the fallback of src/canvas-hook.js delivers text.
//   none       neither (yet).
//
(() => {
  const HOOK = "emendo-docs-hook";
  const EDITOR = ".kix-appview-editor";
  const PARAGRAPH = 'svg g[role="paragraph"][data-section-type="body"]';
  const INTERVAL = 150;
  const geometry = globalThis.emendoDocsGeometry;
  const { buildDocument, charPositions, paragraphsFromLines } = globalThis.emendoDocsDocument;
  const measure = document.createElement("canvas").getContext("2d");
  /** data-emendo-canvas id → { pixelWidth, pixelHeight, runs } */
  const canvasRuns = new Map();
  let mode = null;
  let outlines = null;
  let editor;
  let port;
  let timer;
  let lastSent = -Infinity;
  let signature;
  let sentDoc;
  let seq = 0;
  let hidden = false;
  const observer = new MutationObserver(schedule);

  window.addEventListener("message", (event) => {
    const data = event.data;
    if (event.source !== window || data?.source !== HOOK || data.type !== "runs") return;
    canvasRuns.set(data.canvas, data);
    schedule();
  });

  function fromAnnotated() {
    const paragraphs = [...document.querySelectorAll(`${EDITOR} ${PARAGRAPH}`)].map((paragraph) =>
      [...paragraph.querySelectorAll("rect[aria-label]")].map((rect) => {
        const { left, top, width, height } = rect.getBoundingClientRect();
        return {
          text: rect.getAttribute("aria-label"),
          rect: { left, top, width, height },
          font: rect.getAttribute("data-font-css"),
          source: "annotated",
        };
      }),
    );
    // A blank paragraph without a rect has no position to sort by.
    const positioned = paragraphs.filter((runs) => runs.length).sort(([a], [b]) =>
      a.rect.top - b.rect.top || a.rect.left - b.rect.left,
    );
    let index = 0;
    return paragraphs.map((runs) => runs.length ? positioned[index++] : runs);
  }

  function fromCanvas() {
    const out = [];
    for (const [id, entry] of canvasRuns) {
      const canvas = document.querySelector(`canvas[data-emendo-canvas="${id}"]`);
      if (!canvas) {
        canvasRuns.delete(id);
        continue;
      }
      const canvasRect = canvas.getBoundingClientRect();
      for (const run of entry.runs) {
        out.push({ text: run.text, rect: geometry.toViewport(run.box, canvasRect, entry.pixelWidth, entry.pixelHeight), font: run.font, source: "canvas" });
      }
    }
    return out;
  }

  function textRuns() {
    const annotated = fromAnnotated().flat();
    return annotated.length ? annotated : fromCanvas();
  }

  function showMode(found) {
    const next = found.length ? found[0].source : "none";
    if (next === mode) return;
    mode = next;
    console.info(`[emendo] Google Docs: ${mode}, ${found.length} text runs on screen`);
    chrome.runtime.sendMessage({ type: "mode", mode }).catch(() => {});
  }

  function measuredRun({ text, rect, font }) {
    const round = (value) => Math.round(value * 10) / 10;
    if (measure) measure.font = font || "10px sans-serif";
    return {
      text,
      rect: { left: round(rect.left), top: round(rect.top), width: round(rect.width), height: round(rect.height) },
      xs: charPositions(text, rect.left, rect.width, (prefix) => measure?.measureText(prefix).width ?? 0).map(round),
    };
  }

  function post(message) {
    if (!port) return false;
    try {
      port.postMessage(message);
      return true;
    } catch {
      // The port can close before Chrome delivers the disconnect event.
      return false;
    }
  }

  function blur() {
    if (sentDoc) post({ type: "blur", doc: sentDoc });
    sentDoc = undefined;
    signature = undefined;
  }

  function check() {
    timer = undefined;
    const currentEditor = document.querySelector(EDITOR);
    if (editor !== currentEditor) {
      observer.disconnect();
      editor = currentEditor;
      if (editor) observer.observe(editor, { childList: true, subtree: true, attributes: true });
    }
    const annotated = fromAnnotated();
    const found = annotated.flat();
    const canvas = found.length ? [] : fromCanvas();
    showMode(found.length ? found : canvas);
    const doc = location.pathname.match(/^\/document\/d\/([^/]+)/)?.[1];
    if (!doc || hidden || document.hidden || !document.hasFocus()) {
      blur();
      return;
    }
    if (!port) return;
    if (sentDoc && sentDoc !== doc) blur();
    const paragraphs = found.length || (annotated.length && !canvas.length) ? annotated : paragraphsFromLines(canvas);
    const { text, runs } = buildDocument(paragraphs.map((paragraph) => paragraph.map(measuredRun)));
    const viewport = { width: innerWidth, height: innerHeight };
    const next = JSON.stringify([doc, text, runs, viewport]);
    if (signature === next) return;
    if (!post({ type: "state", doc, title: document.title, text, runs, viewport, seq: ++seq })) return;
    lastSent = performance.now();
    sentDoc = doc;
    signature = next;
  }

  function schedule() {
    if (timer !== undefined) return;
    timer = setTimeout(check, Math.max(0, INTERVAL - (performance.now() - lastSent)));
  }

  function connect() {
    const current = chrome.runtime.connect({ name: "emendo-docs" });
    port = current;
    current.onMessage.addListener((message) => {
      if (message?.type !== "resend") return;
      signature = undefined;
      schedule();
    });
    current.onDisconnect.addListener(() => {
      void chrome.runtime.lastError;
      port = undefined;
      blur();
      setTimeout(connect, 1000);
    });
    schedule();
  }

  window.addEventListener("scroll", schedule, true);
  window.addEventListener("resize", schedule);
  window.addEventListener("focus", schedule);
  window.addEventListener("blur", blur);
  window.addEventListener("pagehide", () => {
    hidden = true;
    blur();
  });
  window.addEventListener("pageshow", () => {
    hidden = false;
    schedule();
  });
  document.addEventListener("visibilitychange", () => {
    if (document.hidden) blur();
    else schedule();
  });

  function drawOutlines() {
    if (!outlines) return;
    const frame = document.createDocumentFragment();
    for (const run of textRuns()) {
      const box = document.createElement("div");
      box.title = run.text;
      box.style.cssText =
        `position:fixed;left:${run.rect.left}px;top:${run.rect.top}px;width:${run.rect.width}px;height:${run.rect.height}px;` +
        `box-sizing:border-box;border:1px solid ${run.source === "annotated" ? "#2e7d32" : "#ef6c00"};pointer-events:none`;
      frame.append(box);
    }
    outlines.replaceChildren(frame);
    requestAnimationFrame(drawOutlines);
  }

  chrome.runtime.onMessage.addListener((message) => {
    if (message?.type !== "toggle-outlines") return;
    if (outlines) {
      outlines.remove();
      outlines = null;
      return;
    }
    outlines = document.createElement("div");
    outlines.style.cssText = "position:fixed;inset:0;pointer-events:none;z-index:2147483647";
    document.documentElement.append(outlines);
    drawOutlines();
  });

  connect();
  setInterval(schedule, 1500);
})();
