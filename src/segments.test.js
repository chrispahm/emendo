import { test } from "node:test";
import assert from "node:assert/strict";
import { contextAround, contextFromSegments, joinLines, rewrittenSegments, splitParagraphs, splitSegments } from "./segments.js";

const mail = [
  "Hallo Frau Büttner,",
  "",
  "wir möchten Sie gern in den Test einbeziehen. Der Chat kann jetzt selbst nachschauen, und zwar",
  "",
  "- im Internet,",
  "- in unseren Stellungnahmen,",
  "- im Intranet.",
  "",
  "Viele Grüße",
  "Christoph",
].join("\n");

const texts = (segments) => segments.map((s) => s.text);

test("every segment is the text at its offset", () => {
  for (const blocks of [false, true]) {
    for (const segment of splitSegments(mail, 0, { blocks })) {
      assert.equal(mail.slice(segment.start, segment.start + segment.text.length), segment.text);
    }
  }
});

test("without blocks every line is a segment of its own", () => {
  assert.deepEqual(texts(splitSegments(mail)), mail.split("\n").filter(Boolean));
});

test("list items and short lines are joined, empty lines still separate", () => {
  assert.deepEqual(texts(splitSegments(mail, 0, { blocks: true })), [
    "Hallo Frau Büttner,",
    "wir möchten Sie gern in den Test einbeziehen. Der Chat kann jetzt selbst nachschauen, und zwar",
    "- im Internet,\n- in unseren Stellungnahmen,\n- im Intranet.",
    "Viele Grüße\nChristoph",
  ]);
});

test("a short line joins a long one, two long lines stay apart", () => {
  const long = "Dies ist ein langer Absatz, der deutlich mehr als achtzig Zeichen hat und deshalb für sich steht.";
  assert.deepEqual(texts(splitSegments(`Hallo Vera,\n${long}`, 0, { blocks: true })), [`Hallo Vera,\n${long}`]);
  assert.deepEqual(texts(splitSegments(`${long}\n${long}`, 0, { blocks: true })), [long, long]);
});

test("numbered items are list items, whatever their length", () => {
  const item = (n) => `${n}. Ein Listenpunkt, der so lang ist, dass er für sich allein keine kurze Zeile mehr wäre.`;
  const text = [item(1), item(2), item(3)].join("\n");
  assert.deepEqual(texts(splitSegments(text, 0, { blocks: true })), [text]);
});

test("blocks stop growing at the size of a long paragraph", () => {
  const lines = Array.from({ length: 40 }, (_, i) => `- Punkt ${i + 1} der Liste,`);
  const blocks = splitSegments(lines.join("\n"), 0, { blocks: true });
  assert.ok(blocks.length > 1);
  assert.ok(blocks.every((b) => b.text.length <= 600));
  assert.equal(blocks.map((b) => b.text).join("\n"), lines.join("\n"));
});

test("table cells, page breaks and Windows line ends", () => {
  assert.deepEqual(texts(splitSegments("Zelle eins\u0007Zelle zwei", 0, { blocks: true })), ["Zelle eins", "Zelle zwei"]);
  assert.deepEqual(texts(splitSegments("Seite eins\u000cSeite zwei", 0, { blocks: true })), ["Seite eins", "Seite zwei"]);
  assert.deepEqual(texts(splitSegments("- eins,\r\n- zwei", 0, { blocks: true })), ["- eins,\r\n- zwei"]);
});

test("joined lines keep offsets into a larger text", () => {
  const text = "Kopf\n\n- a b,\n- c d";
  const blocks = joinLines(text.slice(6), splitParagraphs(text.slice(6), 6), 6);
  assert.deepEqual(blocks, [{ start: 6, text: "- a b,\n- c d" }]);
});

test("the context is the text around the segment, separators included", () => {
  const start = mail.indexOf("- im Internet,");
  const end = mail.indexOf("Viele") - 2;
  const { before, after } = contextAround(mail, start, end);
  assert.equal(before, mail.slice(0, start));
  assert.ok(before.endsWith("und zwar\n\n"));
  assert.equal(after, "\n\nViele Grüße\nChristoph");
});

test("a long context is cut at whole lines", () => {
  const line = "Eine Zeile mit einigen Wörtern darin.";
  const text = Array.from({ length: 200 }, () => line).join("\n");
  const middle = text.length >> 1;
  const { before, after } = contextAround(text, middle, middle);
  assert.ok(before.length <= 2_000 && before.startsWith(line));
  assert.ok(after.length <= 1_000 && after.endsWith(line));
});

test("large fields get the known segments next to the checked ones as context", () => {
  const segments = [
    { start: 0, text: "Erster Absatz." },
    { start: 15, text: "Zweiter Absatz." },
    { start: 5_000, text: "Ferner Absatz." },
  ];
  assert.deepEqual(contextFromSegments(segments, 15, 30), { before: "Erster Absatz.\n", after: "\nFerner Absatz." });
  assert.deepEqual(contextFromSegments(segments.slice(0, 1), 0, 14), { before: "", after: "" });
});

test("a rewrite's segments are those of the text after it, with its range in each", () => {
  const region = "Erster Absatz bleibt.\nZweiter Absatz wird teils umformuliert, hier.";
  const old = "teils umformuliert";
  const at = region.indexOf(old);
  const parts = rewrittenSegments(region, at, old.length, "zum Teil neu\n\nund weiter");
  assert.deepEqual(parts.map((p) => p.text), ["Zweiter Absatz wird zum Teil neu", "und weiter, hier."]);
  assert.deepEqual(parts.map((p) => p.range), [{ start: 20, end: 32 }, { start: 0, end: 10 }]);
});
