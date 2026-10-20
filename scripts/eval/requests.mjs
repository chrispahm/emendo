// Builds check requests from the sample texts the way the checker does:
// every segment on its own (as after an edit) and consecutive segments
// grouped (as on the first check of a field), each with its context.
//
//   node scripts/eval/requests.mjs [--no-blocks] [--no-context] > requests.json
import { readdirSync, readFileSync } from "node:fs";
import { contextAround, splitSegments } from "../../src/segments.js";

const blocks = !process.argv.includes("--no-blocks");
const context = !process.argv.includes("--no-context");
const dir = new URL("./texts/", import.meta.url);
// Same as checker.js.
const isCheckable = (text) => /\p{L}{2,}[\s\S]*\s[\s\S]*\p{L}{2,}/u.test(text);
const CHUNK_CHARS = 1_500;
const CHUNK_SEGMENTS = 8;
const JOINER = "\n\n";

const requests = [];
for (const file of readdirSync(dir).filter((f) => f.endsWith(".txt")).sort()) {
  const name = file.replace(/\.txt$/, "");
  const text = readFileSync(new URL(file, dir), "utf8");
  const segments = splitSegments(text, 0, { blocks }).filter((s) => isCheckable(s.text));
  const around = (start, end) => (context ? contextAround(text, start, end) : { before: "", after: "" });
  segments.forEach((s, i) => requests.push({ id: `${name}/solo/${i}`, text: s.text, ...around(s.start, s.start + s.text.length) }));
  let group = [];
  const flush = () => {
    if (!group.length) return;
    const end = group.at(-1).start + group.at(-1).text.length;
    const id = `${name}/grouped/${group.map((s) => segments.indexOf(s)).join("+")}`;
    requests.push({ id, text: group.map((s) => s.text).join(JOINER), ...around(group[0].start, end) });
    group = [];
  };
  for (const segment of segments) {
    const size = group.reduce((n, s) => n + s.text.length, 0);
    if (group.length >= CHUNK_SEGMENTS || size + segment.text.length > CHUNK_CHARS) flush();
    group.push(segment);
  }
  flush();
}
console.log(JSON.stringify(requests, null, 1));
