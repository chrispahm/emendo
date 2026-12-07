// Pure geometry of text drawn on a canvas, shared by the page world
// (src/canvas-hook.js) and the isolated world (src/probe.js). A classic script,
// because content scripts cannot be modules: it puts its functions on
// globalThis.emendoDocsGeometry (also when node imports it for the tests).
(function (root) {
  /** The point x, y moved by a canvas matrix (a DOMMatrix or { a, b, c, d, e, f }). */
  function apply(m, x, y) {
    return { x: m.a * x + m.c * y + m.e, y: m.b * x + m.d * y + m.f };
  }

  /** Bounding box, in canvas pixels, of the rectangle x, y, w, h drawn with matrix m. */
  function boxOf(m, x, y, w, h) {
    const corners = [apply(m, x, y), apply(m, x + w, y), apply(m, x, y + h), apply(m, x + w, y + h)];
    const xs = corners.map((p) => p.x);
    const ys = corners.map((p) => p.y);
    const left = Math.min(...xs);
    const top = Math.min(...ys);
    return { left, top, width: Math.max(...xs) - left, height: Math.max(...ys) - top };
  }

  /**
   * Box, in canvas pixels, of a fillText(text, x, y) call. width, ascent and
   * descent come from measureText (font box, not ink box, so that every run of
   * a line gets the same height); align and direction from the context.
   */
  function textBox({ x, y, width, ascent, descent, align = "start", direction = "ltr" }, m) {
    const rtl = direction === "rtl";
    let start = x;
    if (align === "center") start = x - width / 2;
    else if (align === "right" || (align === "end" && !rtl) || (align === "start" && rtl)) start = x - width;
    return boxOf(m, start, y - ascent, width, ascent + descent);
  }

  /** Whether two boxes overlap by more than inset on both axes. */
  function overlaps(a, b, inset = 0) {
    return (
      a.left + inset < b.left + b.width &&
      b.left + inset < a.left + a.width &&
      a.top + inset < b.top + b.height &&
      b.top + inset < a.top + a.height
    );
  }

  /**
   * A box in canvas pixels, placed on screen: canvasRect is the canvas's
   * getBoundingClientRect(), pixelWidth and pixelHeight its width and height
   * attributes (larger than its CSS size on HiDPI screens).
   */
  function toViewport(box, canvasRect, pixelWidth, pixelHeight) {
    const sx = pixelWidth ? canvasRect.width / pixelWidth : 1;
    const sy = pixelHeight ? canvasRect.height / pixelHeight : 1;
    return {
      left: canvasRect.left + box.left * sx,
      top: canvasRect.top + box.top * sy,
      width: box.width * sx,
      height: box.height * sy,
    };
  }

  root.emendoDocsGeometry = { apply, boxOf, textBox, overlaps, toViewport };
})(globalThis);
