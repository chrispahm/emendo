// Selection geometry is in viewport pixels and offsets are in UTF-16.
(function (root) {
  const TOLERANCE = 1.5;
  const center = (rect) => rect.top + rect.height / 2;
  const onLine = (a, b) => Math.abs(center(a) - center(b)) < Math.min(a.height, b.height) / 2;
  const close = (a, b) => Math.abs(a - b) <= TOLERANCE;
  const hasRect = (rect) => rect && rect.width > 0 && rect.height > 0;
  const runEnd = (run) => run.start + run.text.length;
  const splitsCharacter = (text, offset) => /[\udc00-\udfff]/.test(text[offset] ?? "");
  const graphemes = new Intl.Segmenter(undefined, { granularity: "grapheme" });

  function canLocateRange(text, start, end) {
    const first = start === 0 ? 0 : text.lastIndexOf("\n", start - 1) + 1;
    const last = text.indexOf("\n", end);
    const paragraph = text.slice(first, last < 0 ? text.length : last);
    // Measured prefix widths assume left-to-right text. A visual box by
    // itself cannot identify the logical text inside a bidirectional run.
    if (/[\u0590-\u08ff\u200e\u200f\u202a-\u202e\u2066-\u2069\ufb1d-\ufdff\ufe70-\ufeff\u{10800}-\u{10fff}\u{1e800}-\u{1eeff}]/u.test(paragraph)) return false;
    const segments = graphemes.segment(paragraph);
    return [start - first, end - first].every((offset) =>
      offset === paragraph.length || segments.containing(offset)?.index === offset);
  }

  function runAtOffset(runs, offset, edge) {
    // At a wrap the same offset can be at the end of one line and the start
    // of the next. Use the line that contains the selected text.
    const matches = runs.filter((run) => run.start <= offset && offset <= runEnd(run));
    return edge === "end" ? matches[0] : matches.at(-1);
  }

  function offsetPosition(runs, offset, edge = "start") {
    const run = runAtOffset(runs, offset, edge);
    if (!hasRect(run?.rect) || splitsCharacter(run.text, offset - run.start)) return null;
    const x = run.xs[offset - run.start];
    return Number.isFinite(x) ? { x, y: center(run.rect) } : null;
  }

  function pointOffset(runs, { x, y }, edge = "caret") {
    let best = Infinity;
    let offset = null;
    for (const run of runs) {
      if (!hasRect(run.rect) || y < run.rect.top || y > run.rect.top + run.rect.height) continue;
      for (const [index, boundary] of run.xs.entries()) {
        if (splitsCharacter(run.text, index)) continue;
        if ((edge === "start" && index === run.text.length) || (edge === "end" && index === 0)) continue;
        const distance = Math.abs(boundary - x);
        const candidate = run.start + index;
        if (distance > TOLERANCE || distance > best) continue;
        if (distance === best && candidate !== offset) {
          offset = null;
        } else {
          best = distance;
          offset = candidate;
        }
      }
    }
    return offset;
  }

  function matchesCaret(runs, point, offset) {
    const run = runAtOffset(runs, offset, "start");
    const expected = offsetPosition(runs, offset);
    return Boolean(expected && point && close(point.x, expected.x)
      && point.y >= run.rect.top && point.y <= run.rect.top + run.rect.height
      && pointOffset(runs, point) === offset);
  }

  function selectionBoxes(runs, start, end) {
    const boxes = [];
    for (const run of runs) {
      const from = Math.max(start, run.start);
      const to = Math.min(end, runEnd(run));
      if (from >= to) continue;
      if (!hasRect(run.rect)) return null;
      const left = run.xs[from - run.start];
      const right = run.xs[to - run.start];
      if (!(right > left)) return null;
      const box = { left, right, top: run.rect.top, height: run.rect.height };
      // The range goes on past this run, so Docs also paints what separates
      // it from the next line: the space at a wrap or the paragraph mark.
      // Their width is not in the runs.
      if (end > runEnd(run)) box.open = true;
      boxes.push(box);
    }
    return lineBoxes(boxes);
  }

  function lineBoxes(boxes, continuous = false) {
    const lines = [];
    for (const box of [...boxes].sort((a, b) => center(a) - center(b))) {
      const line = lines.at(-1);
      if (line && onLine(line, box)) {
        if (box.right >= line.right) {
          if (box.open) line.open = true;
          else delete line.open;
        }
        const bottom = Math.max(line.top + line.height, box.top + box.height);
        line.left = Math.min(line.left, box.left);
        line.right = Math.max(line.right, box.right);
        line.top = Math.min(line.top, box.top);
        line.height = bottom - line.top;
        line.parts.push(box);
      } else {
        lines.push({ ...box, parts: [box] });
      }
    }
    if (continuous) {
      for (const { parts } of lines) {
        let right = parts[0].left;
        for (const part of parts.sort((a, b) => a.left - b.left)) {
          if (part.left > right + TOLERANCE) return null;
          right = Math.max(right, part.right);
        }
      }
    }
    return lines.map(({ parts, ...box }) => box);
  }

  // How far past the text the selection of a line may reach where it covers
  // the space at a wrap or the paragraph mark (measured live: 4 px and 7.9 px
  // for 11 pt Arial, whose line box is 17.6 px).
  const trailingWidth = (line) => line.height;

  /**
   * `trailing`: the selection may also cover what follows the last line's
   * text (a user's selection made by triple click or to the end of a line).
   * Never set when verifying a selection before writing into it.
   */
  function matchesSelection(actual, expected, trailing = false) {
    const lines = lineBoxes(actual, true);
    return Boolean(lines && lines.length === expected.length && lines.every((box, index) => {
      const wanted = expected[index];
      const open = wanted.open || (trailing && index === expected.length - 1);
      const right = open
        ? box.right >= wanted.right - TOLERANCE && box.right <= wanted.right + trailingWidth(wanted)
        : close(box.right, wanted.right);
      // Docs paints the selection taller than the text's line box (19.4 px
      // against 17.6 px for 11 pt Arial), so vertically it only has to sit
      // on the expected line; the horizontal edges carry the precision.
      return close(box.left, wanted.left) && right
        && Math.abs(center(box) - center(wanted)) < wanted.height / 2;
    }));
  }

  /** The end of the text on the line at `point`, when `point` is just past it. */
  function lineEndBefore(runs, { x, y }) {
    const line = runs.filter((run) => hasRect(run.rect) && y >= run.rect.top && y <= run.rect.top + run.rect.height);
    const last = line.reduce((a, b) => (b.rect.left + b.rect.width > a.rect.left + a.rect.width ? b : a), line[0]);
    if (!last) return null;
    const right = last.xs.at(-1);
    return x > right && x <= right + trailingWidth(last.rect) ? runEnd(last) : null;
  }

  function selectionRange(runs, boxes) {
    const lines = lineBoxes(boxes);
    if (!lines.length) return null;
    const first = lines[0];
    const last = lines.at(-1);
    const start = pointOffset(runs, { x: first.left, y: center(first) }, "start");
    const exact = pointOffset(runs, { x: last.right, y: center(last) }, "end");
    // A selection to the end of a line or paragraph also covers the space or
    // the paragraph mark after it; the range stops before them.
    const end = exact ?? lineEndBefore(runs, { x: last.right, y: center(last) });
    if (start === null || end === null || start >= end) return null;
    const expected = selectionBoxes(runs, start, end);
    return expected && matchesSelection(boxes, expected, exact === null) ? { start, end } : null;
  }

  function shiftCaret(caret, start, end, length) {
    if (caret === null || caret <= start) return caret;
    return caret >= end ? caret + length - (end - start) : start + length;
  }

  root.emendoDocsApply = { canLocateRange, offsetPosition, pointOffset, matchesCaret, selectionBoxes, matchesSelection, selectionRange, shiftCaret };
})(globalThis);
