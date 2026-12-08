// Page world, document_start: the fallback while Google has not put this
// extension on the allowlist of the annotated canvas. It watches the calls with
// which Docs draws text on its canvases and keeps, per canvas, the text runs
// and their boxes in canvas pixels. Once per frame it posts the runs of the
// canvases that changed to src/probe.js (isolated world), which places them on
// screen.
//
// This depends on how Docs draws, which Google can change at any time; it is a
// stopgap, not the way to stay. Every hook calls Docs' own function first and
// swallows its own errors, so a failure here never breaks the document.
(() => {
  const SOURCE = "emendo-docs-hook";
  const geometry = globalThis.emendoDocsGeometry;
  const proto = CanvasRenderingContext2D.prototype;
  /** canvas element → [{ text, box, font }] */
  const runs = new Map();
  const dirty = new Set();
  let nextId = 1;
  let scheduled = false;

  const onScreen = (canvas) => canvas instanceof HTMLCanvasElement && canvas.isConnected;

  function runsOf(canvas) {
    let list = runs.get(canvas);
    if (!list) {
      list = [];
      runs.set(canvas, list);
      // Lets the isolated world find the canvas a message is about.
      canvas.dataset.emendoCanvas = String(nextId++);
    }
    return list;
  }

  /** Drops the runs that box covers: Docs drew over them, or cleared them. */
  function forget(list, box) {
    for (let i = list.length - 1; i >= 0; i--) {
      if (geometry.overlaps(list[i].box, box, 1)) list.splice(i, 1);
    }
  }

  function changed(canvas) {
    dirty.add(canvas);
    if (scheduled) return;
    scheduled = true;
    requestAnimationFrame(flush);
  }

  function flush() {
    scheduled = false;
    for (const canvas of dirty) {
      if (!canvas.isConnected) {
        runs.delete(canvas);
        continue;
      }
      window.postMessage(
        {
          source: SOURCE,
          type: "runs",
          canvas: canvas.dataset.emendoCanvas,
          pixelWidth: canvas.width,
          pixelHeight: canvas.height,
          runs: runs.get(canvas) ?? [],
        },
        location.origin,
      );
    }
    dirty.clear();
  }

  window.addEventListener("emendo-docs-probe-ready", () => {
    for (const canvas of runs.keys()) changed(canvas);
  });

  function drew(ctx, text, x, y) {
    const canvas = ctx.canvas;
    if (!onScreen(canvas) || !text.trim()) return;
    const metrics = ctx.measureText(text);
    const box = geometry.textBox(
      {
        x,
        y,
        width: metrics.width,
        ascent: metrics.fontBoundingBoxAscent,
        descent: metrics.fontBoundingBoxDescent,
        align: ctx.textAlign,
        direction: ctx.direction,
      },
      ctx.getTransform(),
    );
    const list = runsOf(canvas);
    forget(list, box);
    list.push({ text, box, font: ctx.font });
    changed(canvas);
  }

  function cleared(ctx, x, y, w, h) {
    const canvas = ctx.canvas;
    const list = onScreen(canvas) && runs.get(canvas);
    if (!list || !list.length) return;
    forget(list, geometry.boxOf(ctx.getTransform(), x, y, w, h));
    changed(canvas);
  }

  const fillText = proto.fillText;
  proto.fillText = function (text, x, y, maxWidth) {
    const result = fillText.apply(this, arguments);
    try {
      drew(this, String(text), x, y);
    } catch {}
    return result;
  };

  const clearRect = proto.clearRect;
  proto.clearRect = function (x, y, w, h) {
    const result = clearRect.apply(this, arguments);
    try {
      cleared(this, x, y, w, h);
    } catch {}
    return result;
  };
})();
