// The document and its UTF-16 offsets are shared with the native adapter.
(function (root) {
  function sameLine(a, b) {
    const center = ({ top, height }) => top + height / 2;
    return Math.abs(center(a) - center(b)) <= Math.max(a.height, b.height) / 2;
  }

  function buildDocument(paragraphs) {
    let text = "";
    const runs = [];
    for (const [index, paragraph] of paragraphs.entries()) {
      if (index) text += "\n";
      let previous;
      for (const run of paragraph) {
        if (!run.text) continue;
        if (previous && !sameLine(previous.rect, run.rect) && !/[\s-]$/.test(previous.text) && !/^\s/.test(run.text)) {
          text += " ";
        }
        runs.push({ start: text.length, text: run.text, rect: run.rect, xs: run.xs });
        text += run.text;
        previous = run;
      }
    }
    return { text, runs };
  }

  function charPositions(text, left, width, measure) {
    if (!text.length) return [left];
    const full = measure(text);
    const xs = [left];
    for (let i = 1; i < text.length; i++) {
      xs.push(left + width * (full ? measure(text.slice(0, i)) / full : i / text.length));
    }
    xs.push(left + width);
    return xs;
  }

  function paragraphsFromLines(runs) {
    const sorted = [...runs].sort((a, b) => a.rect.top - b.rect.top || a.rect.left - b.rect.left);
    const lines = [];
    for (const run of sorted) {
      const line = lines.at(-1);
      if (line && sameLine(line[0].rect, run.rect)) line.push(run);
      else lines.push([run]);
    }
    const paragraphs = [];
    let previous;
    for (const line of lines) {
      const rect = line[0].rect;
      if (!previous || rect.top - previous.top > 1.5 * Math.max(rect.height, previous.height)) {
        paragraphs.push([]);
      }
      line.sort((a, b) => a.rect.left - b.rect.left);
      paragraphs.at(-1).push(...line);
      previous = rect;
    }
    return paragraphs;
  }

  root.emendoDocsDocument = { buildDocument, charPositions, paragraphsFromLines };
})(globalThis);
