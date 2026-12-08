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
  const SELECTION = ".kix-canvas-tile-selection svg rect";
  const CARET = ".kix-cursor-caret";
  const INTERVAL = 150;
  const CLICK_PAUSE = 600;
  const OVERLAY_FOCUS_GRACE = 250;
  const firefox = typeof cloneInto === "function";
  const runtime = firefox ? browser.runtime : chrome.runtime;
  const geometry = globalThis.emendoDocsGeometry;
  const { buildDocument, charPositions, paragraphsFromLines } = globalThis.emendoDocsDocument;
  const { canLocateRange, offsetPosition, pointOffset, matchesCaret, selectionBoxes, matchesSelection, selectionRange, shiftCaret } = globalThis.emendoDocsApply;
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
  let sentView;
  let overlayFocusGrace = false;
  let blurTimer;
  let applying;
  // The last click Docs saw (ours or the user's): two clicks within a few px
  // and CLICK_PAUSE ms count as a double click and select the whole word.
  let lastClick = null;
  // The caret to put back after an apply, done after the reply so that the
  // card does not wait for it; a following apply takes it over instead.
  let pendingRestore = null;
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
    runtime.sendMessage({ type: "mode", mode }).catch(() => {});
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
      // The port can close before the browser delivers the disconnect event.
      return false;
    }
  }

  function cancelBlur() {
    clearTimeout(blurTimer);
    blurTimer = undefined;
  }

  function blur() {
    cancelBlur();
    if (sentDoc) post({ type: "blur", doc: sentDoc });
    sentDoc = undefined;
    sentView = undefined;
    signature = undefined;
  }

  function windowBlur() {
    if (!overlayFocusGrace || hidden || document.hidden) {
      blur();
    } else if (blurTimer === undefined) {
      // The desktop card can activate briefly while delivering a click.
      // Delay discarding the view, but still require focus before editing.
      blurTimer = setTimeout(blur, OVERLAY_FOCUS_GRACE);
    }
  }

  function focusedDoc() {
    if (hidden || document.hidden || !document.hasFocus()) return null;
    return location.pathname.match(/^\/document\/d\/([^/]+)/)?.[1];
  }

  function readDocument(annotated, canvas = []) {
    const paragraphs = annotated.length ? annotated : paragraphsFromLines(canvas);
    return buildDocument(paragraphs.map((paragraph) => paragraph.map(measuredRun)));
  }

  function selectionRects() {
    return [...document.querySelectorAll(`${EDITOR} ${SELECTION}`)]
      .map((node) => node.getBoundingClientRect())
      .filter(({ height }) => height > 0)
      .map(({ left, right, top, height }) => ({ left, right, top, height }));
  }

  function caretPoint() {
    const rects = [...document.querySelectorAll(`${EDITOR} ${CARET}`)]
      .map((node) => node.getBoundingClientRect())
      .filter(({ height }) => height > 0);
    if (rects.length !== 1) return null;
    const { left, top, height } = rects[0];
    return { x: left, y: top + height / 2 };
  }

  function viewSignature({ text, runs }) {
    // The runs carry their positions, so a scroll that moves the text shows
    // here. A bare scroll event does not count: one during the collapse is the
    // likely reason the first live apply failed as "changed".
    return JSON.stringify([text, runs, innerWidth, innerHeight]);
  }

  function publish(force = false) {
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
    const doc = focusedDoc();
    if (!doc) {
      windowBlur();
      return;
    }
    cancelBlur();
    if (!port) return;
    if (sentDoc && sentDoc !== doc) blur();
    const snapshot = readDocument(found.length || !canvas.length ? annotated : [], canvas);
    const { text, runs } = snapshot;
    const viewport = { width: innerWidth, height: innerHeight };
    const boxes = found.length ? selectionRects() : [];
    const range = selectionRange(runs, boxes);
    const selection = range && canLocateRange(text, range.start, range.end) ? range : null;
    const point = found.length && !boxes.length ? caretPoint() : null;
    const offset = point ? pointOffset(runs, point) : null;
    const caret = offset !== null && canLocateRange(text, offset, offset) ? offset : null;
    const layout = viewSignature(snapshot);
    const next = JSON.stringify([selection, caret]);
    if (!force && sentView?.layout === layout && signature === next) return;
    // A view ID binds offsets to this rendering, even after a tab reload.
    const view = sentView?.layout === layout ? sentView.id : crypto.randomUUID();
    // The bridge identifies the document by ID. Keep the title in Chrome's
    // existing payload and omit it from the Firefox payload.
    const state = { type: "state", doc, ...(!firefox && { title: document.title }),
      text, runs, viewport, seq: ++seq, view, selection, caret };
    if (!post(state)) return;
    lastSent = performance.now();
    sentDoc = doc;
    signature = next;
    sentView = { id: view, layout };
  }

  function check() {
    timer = undefined;
    if (!applying) publish();
  }

  const pause = (ms) => new Promise((resolve) => setTimeout(resolve, ms));

  /** How long a click at `point` must wait so that Docs does not take it for a double click. */
  function doubleClickWait(point) {
    if (!lastClick || Math.hypot(point.x - lastClick.x, point.y - lastClick.y) > 8) return 0;
    return Math.max(0, CLICK_PAUSE - (performance.now() - lastClick.at));
  }

  function cancelRestore() {
    clearTimeout(pendingRestore?.timer);
    pendingRestore = null;
  }

  // The user's own clicks count for double clicks too, and any input of
  // theirs means the caret is theirs again.
  for (const type of ["pointerdown", "keydown"]) {
    window.addEventListener(type, (event) => {
      if (!event.isTrusted) return;
      if (type === "pointerdown") lastClick = { x: event.clientX, y: event.clientY, at: performance.now() };
      cancelRestore();
    }, true);
  }

  function editableTarget() {
    return document.querySelector(".docs-texteventtarget-iframe")
      ?.contentDocument?.querySelector("[contenteditable=true]");
  }

  function clickTarget(point) {
    if (!point) return null;
    const target = document.elementFromPoint(point.x, point.y);
    return target?.closest(EDITOR) ? target : null;
  }

  function dispatchEdit(action, target, point, value) {
    const options = { bubbles: true, cancelable: true };
    if (action === "collapse") {
      for (const type of ["keydown", "keyup"]) {
        target.dispatchEvent(new KeyboardEvent(type, { ...options, key: "ArrowLeft", code: "ArrowLeft", keyCode: 37, which: 37 }));
      }
    } else if (action === "click") {
      for (const type of ["mousedown", "mouseup", "click"]) {
        target.dispatchEvent(new MouseEvent(type, {
          ...options, view: window, clientX: point.x, clientY: point.y,
          button: 0, buttons: type === "mousedown" ? 1 : 0, detail: 1, shiftKey: value,
        }));
      }
      lastClick = { x: point.x, y: point.y, at: performance.now() };
    } else if (action === "paste") {
      if (firefox) {
        // A string crosses Xray wrappers. Dispatch synchronously so there is
        // no gap between verifying the selection and starting the paste.
        target.ownerDocument.defaultView.frameElement.dispatchEvent(
          new CustomEvent("emendo-docs-paste", { detail: value }),
        );
        return;
      }
      const data = new DataTransfer();
      data.setData("text/plain", value);
      target.dispatchEvent(new ClipboardEvent("paste", { ...options, clipboardData: data }));
    }
  }

  async function replace(message, connection, operation) {
    // Which check refused, for the console (no text): the numbers follow the
    // order of the checks below.
    const fail = (check, code) => {
      console.info(`[emendo] apply refused: ${code} (check ${check})`);
      return code;
    };
    const { doc, start, end, expected, replacement, view, deadline } = message;
    if (blurTimer !== undefined && !focusedDoc()) {
      // A click can reach the bridge before the card restores browser focus.
      // The normal blur timer bounds this wait and invalidates the view.
      while (blurTimer !== undefined && !focusedDoc() && port === connection && !operation.cancelled && Date.now() < deadline) {
        await pause(16);
      }
      if (port !== connection || operation.cancelled) return fail(1, "changed");
    }
    const snapshot = readDocument(fromAnnotated());
    if (doc !== sentDoc || doc !== focusedDoc() || sentView?.id !== view) return fail(1, "changed");
    if (!snapshot.runs.length) return fail(2, "offscreen");
    const { text, runs } = snapshot;
    const layout = viewSignature(snapshot);
    if (sentView?.layout !== layout || !Number.isInteger(start) || !Number.isInteger(end)
      || start < 0 || start > end || end > text.length || text.slice(start, end) !== expected) return fail(3, "changed");
    if (!canLocateRange(text, start, end)) return fail(4, "selection");

    const first = offsetPosition(runs, start);
    const last = offsetPosition(runs, end, "end");
    const insertion = start === end;
    const boxes = insertion ? [] : selectionBoxes(runs, start, end);
    if (!clickTarget(first) || (!insertion && !clickTarget(last)) || !boxes
      || boxes.some((box) => !clickTarget({ x: box.left, y: box.top + box.height / 2 })
        || !clickTarget({ x: box.right, y: box.top + box.height / 2 }))) return fail(5, "offscreen");
    if (!Number.isFinite(deadline) || Date.now() >= deadline) return fail(6, "timeout");
    if (expected === replacement) return null;
    const editable = editableTarget();
    if (!editable) return fail(7, "selection");

    // While a restore is pending the caret still sits after the previous
    // replacement; the caret to keep is the one that restore would set.
    const oldPoint = pendingRestore ? null : caretPoint();
    const oldCaret = pendingRestore && pendingRestore.doc === doc ? pendingRestore.offset
      : oldPoint ? pointOffset(runs, oldPoint) : null;
    cancelRestore();
    const input = new AbortController();
    let interrupted = false;
    for (const target of [window, editable.ownerDocument]) {
      for (const type of ["pointerdown", "keydown", "beforeinput"]) {
        target.addEventListener(type, (event) => {
          if (event.isTrusted) interrupted = true;
        }, { capture: true, signal: input.signal });
      }
    }
    const sameTarget = () => port === connection && sentDoc === doc && focusedDoc() === doc
      && editableTarget() === editable;
    const active = () => !interrupted && !operation.cancelled && sameTarget();
    const unchanged = () => active() && layout === viewSignature(readDocument(fromAnnotated()));
    try {
      // Clicking an existing selection can start a drag, so collapse it
      // first; a frame is enough for Docs to take the key.
      dispatchEdit("collapse", editable);
      await pause(Math.max(32, doubleClickWait(first)));
      if (!unchanged()) return fail(8, "changed");
      const firstTarget = clickTarget(first);
      if (!firstTarget) return fail(9, "offscreen");
      if (Date.now() >= deadline) return fail(10, "timeout");
      dispatchEdit("click", firstTarget, first, false);
      if (!insertion) {
        // Only short ranges (a character or two) need this wait.
        const wait = doubleClickWait(last);
        if (wait) await pause(wait);
        if (!unchanged()) return fail(11, "changed");
        const lastTarget = clickTarget(last);
        if (!lastTarget) return fail(12, "offscreen");
        if (Date.now() >= deadline) return fail(13, "timeout");
        dispatchEdit("click", lastTarget, last, true);
      }
      // Docs can paint the selection on the frame after the synthetic click.
      await pause(32);
      if (!unchanged()) return fail(14, "changed");
      const actual = selectionRects();
      const point = insertion ? caretPoint() : null;
      const range = insertion ? null : selectionRange(runs, actual);
      const verified = insertion
        ? !actual.length && matchesCaret(runs, point, start)
        : matchesSelection(actual, boxes) && range?.start === start && range.end === end;
      if (!verified) {
        dispatchEdit("collapse", editable);
        return fail(15, "selection");
      }
      if (Date.now() >= deadline) return fail(16, "timeout");
      dispatchEdit("paste", editable, null, replacement);

      // Matching only the inserted slice would confirm any deletion before
      // Docs had removed a single character.
      const nextText = text.slice(0, start) + replacement + text.slice(end);
      const until = Math.min(deadline, Date.now() + 1500);
      let updated;
      do {
        if (!sameTarget() || operation.cancelled) return fail(17, "timeout");
        updated = readDocument(fromAnnotated());
        if (updated.text === nextText) break;
        await pause(50);
      } while (Date.now() < until);
      if (updated.text !== nextText) return fail(18, "timeout");

      const restore = shiftCaret(oldCaret, start, end, replacement.length);
      if (restore !== null && restore !== start + replacement.length) {
        pendingRestore = { doc, offset: restore, text: nextText };
      }
      return null;
    } finally {
      input.abort();
    }
  }

  async function handleReplace(message, connection) {
    const reply = (error) => {
      if (port === connection) {
        post({ type: "replaced", id: message.id, request: message.request, ok: !error, ...(error && { error }) });
      }
    };
    if (applying) {
      reply("busy");
      return;
    }
    const operation = { request: message.request, cancelled: false };
    applying = operation;
    let error = "rejected";
    try {
      error = await replace(message, connection, operation);
    } catch {
      // Send a fixed code even if a DOM event constructor stops working.
    } finally {
      applying = undefined;
    }
    if (!error) {
      // Improve's next fix must read the new text as soon as the reply arrives.
      publish(true);
    } else {
      schedule();
    }
    reply(error);
    if (!error) scheduleRestore(connection);
  }

  /** Puts the caret back where the user had it, once Docs takes a click there as a single click. */
  function scheduleRestore(connection) {
    const restore = pendingRestore;
    if (!restore) return;
    const run = () => {
      if (pendingRestore !== restore) return;
      pendingRestore = null;
      if (applying || port !== connection || focusedDoc() !== restore.doc) return;
      const current = readDocument(fromAnnotated());
      const point = current.text === restore.text && canLocateRange(current.text, restore.offset, restore.offset)
        ? offsetPosition(current.runs, restore.offset) : null;
      const target = point && pointOffset(current.runs, point) === restore.offset && clickTarget(point);
      if (!target) return;
      const wait = doubleClickWait(point);
      if (wait) {
        pendingRestore = restore;
        restore.timer = setTimeout(run, wait);
        return;
      }
      dispatchEdit("click", target, point, false);
    };
    restore.timer = setTimeout(run, 0);
  }

  function schedule() {
    if (timer !== undefined) return;
    timer = setTimeout(check, Math.max(0, INTERVAL - (performance.now() - lastSent)));
  }

  function connect() {
    const current = runtime.connect({ name: "emendo-docs" });
    port = current;
    current.onMessage.addListener((message) => {
      if (message?.type === "replace") void handleReplace(message, current);
      if (message?.type === "cancel-replace" && applying?.request === message.request) applying.cancelled = true;
      if (message?.type === "resend") {
        overlayFocusGrace = message.overlayFocusGrace === true;
        if (!applying) publish(true);
      }
    });
    current.onDisconnect.addListener(() => {
      if (!firefox) void runtime.lastError;
      port = undefined;
      overlayFocusGrace = false;
      blur();
      setTimeout(connect, 1000);
    });
    schedule();
  }

  window.addEventListener("scroll", schedule, true);
  window.addEventListener("resize", schedule);
  window.addEventListener("focus", () => {
    cancelBlur();
    schedule();
  });
  window.addEventListener("blur", windowBlur);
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

  runtime.onMessage.addListener((message) => {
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

  // Firefox can finish the first canvas paint before document_idle.
  if (firefox) window.dispatchEvent(new Event("emendo-docs-probe-ready"));
  connect();
  setInterval(schedule, 1500);
})();
