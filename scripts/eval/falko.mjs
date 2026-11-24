// Falko learner sentences with their minimal correction (target hypothesis
// ZH1) as eval cases, and their scoring against what the model suggested.
//
//   node scripts/eval/falko.mjs build falko-id-ctok-zh1.txt.test [--essays 8] > scripts/eval/falko/cases.json
//   node scripts/eval/falko.mjs score scripts/eval/falko/cases.json answers.json [--category correctness] [--list]
//
// The input of build is a table of the Falko-MERLIN GEC corpus (Boyd 2018,
// data/source/ in github.com/adrianeboyd/boyd-wnut2018): essay id, tokenized
// original, tokenized correction. Each sentence becomes one request with the
// rest of its essay as context; cases.json goes to eval.rs as EMENDO_EVAL_IN
// as it is (it ignores the extra fields).
//
// score applies each run's suggestions to the sentence and compares the token
// edits that result with the correction's: an edit counts only if it covers
// the same tokens and puts in the same ones (like ERRANT without error types),
// punctuation and word-for-word replacements counting one by one. It also
// reports the scores by how many edits a sentence needs. The correction is
// minimal, so a valid other wording counts as a miss plus a false alarm;
// --list shows them to judge by hand.
import { readFileSync } from "node:fs";
import { contextAround } from "../../src/segments.js";

const [command, ...args] = process.argv.slice(2);
const option = (name, fallback) => {
  const i = args.indexOf(name);
  return i >= 0 ? args[i + 1] : fallback;
};

// Joins the corpus tokens back into running text.
function detokenize(tokenized) {
  let out = "";
  let quoteOpen = false;
  let glueNext = true;
  const tokens = tokenized.split(/\s+/).filter(Boolean);
  const closing = /^([,.;:!?)\]%]|\.\.\.|…)$/;
  tokens.forEach((token, i) => {
    let glue = glueNext || closing.test(token);
    glueNext = /^[(\[„‚]$/.test(token);
    if (token === '"') {
      // A quote may open or close in another sentence of the essay.
      const closes = quoteOpen || (i > 0 && (i === tokens.length - 1 || closing.test(tokens[i + 1])));
      if (closes) glue = true;
      else glueNext = true;
      quoteOpen = !closes;
    }
    out += (glue ? "" : " ") + token;
  });
  return out;
}

// Words (with inner hyphens and apostrophes), numbers, single other characters.
const tokenize = (text) => text.match(/[\p{L}\p{M}\p{N}]+(?:['’\-][\p{L}\p{M}\p{N}]+)*|\.\.\.|\S/gu) || [];

const isPunct = (token) => /^[^\p{L}\p{M}\p{N}]+$/u.test(token);

// One run of differences, split so that fixing a part of it counts: the
// punctuation at either end becomes an edit of its own (a misspelt word and
// the missing comma after it are two fixes), and a run that replaces as many
// tokens as it removes becomes one edit per token.
function split(start, from, to) {
  const edge = (tokens, fromEnd) => {
    let n = 0;
    while (n < tokens.length && isPunct(tokens[fromEnd ? tokens.length - 1 - n : n])) n++;
    return n;
  };
  const [lf, lt] = [edge(from, false), edge(to, false)];
  const [tf, tt] = [Math.min(edge(from, true), from.length - lf), Math.min(edge(to, true), to.length - lt)];
  const parts = [
    { at: start, from: from.slice(0, lf), to: to.slice(0, lt) },
    { at: start + lf, from: from.slice(lf, from.length - tf), to: to.slice(lt, to.length - tt) },
    { at: start + from.length - tf, from: from.slice(from.length - tf), to: to.slice(to.length - tt) },
  ];
  return parts.flatMap((p) =>
    p.from.length === p.to.length
      ? p.from.map((token, k) => ({ at: p.at + k, from: [token], to: [p.to[k]] })).filter((e) => e.from[0] !== e.to[0])
      : [p],
  );
}

// Token edits from a to b: each run of differences on an LCS alignment, split.
function edits(a, b) {
  const n = a.length, m = b.length;
  const lcs = Array.from({ length: n + 1 }, () => new Uint16Array(m + 1));
  for (let i = n - 1; i >= 0; i--)
    for (let j = m - 1; j >= 0; j--) lcs[i][j] = a[i] === b[j] ? lcs[i + 1][j + 1] + 1 : Math.max(lcs[i + 1][j], lcs[i][j + 1]);
  const out = [];
  let i = 0, j = 0, open = null;
  const close = () => {
    if (open) out.push({ ...open, to: b.slice(open.j, j).join(" "), end: i });
    open = null;
  };
  while (i < n || j < m) {
    if (i < n && j < m && a[i] === b[j]) {
      close();
      i++, j++;
      continue;
    }
    open ||= { start: i, j, from: null };
    if (j < m && (i === n || lcs[i][j + 1] >= lcs[i + 1][j])) j++;
    else i++;
  }
  close();
  return out
    .flatMap(({ start, end, to }) => split(start, a.slice(start, end), to ? to.split(" ") : []))
    .map((e) => ({ start: e.at, end: e.at + e.from.length, from: e.from.join(" "), to: e.to.join(" ") }));
}

// Same as checker.js: the app does not check shorter texts.
const isCheckable = (text) => /\p{L}{2,}[\s\S]*\s[\s\S]*\p{L}{2,}/u.test(text);

const key = (e) => `${e.start}:${e.end}:${e.to}`;

function build() {
  const essays = new Map();
  for (const line of readFileSync(args[0], "utf8").split("\n")) {
    const [essay, original, corrected] = line.split("\t");
    if (!corrected || !original.trim()) continue;
    if (!essays.has(essay)) essays.set(essay, []);
    essays.get(essay).push({ text: detokenize(original), target: detokenize(corrected) });
  }
  // Evenly spread over the essays (the order mixes the subcorpora).
  const names = [...essays.keys()];
  const wanted = Math.min(Number(option("--essays", 8)), names.length);
  const chosen = Array.from({ length: wanted }, (_, k) => names[Math.floor((k * names.length) / wanted)]);
  const cases = [];
  for (const essay of chosen) {
    const sentences = essays.get(essay);
    const full = sentences.map((s) => s.text).join(" ");
    let start = 0;
    sentences.forEach((s, i) => {
      const { before, after } = contextAround(full, start, start + s.text.length);
      start += s.text.length + 1;
      if (!isCheckable(s.text)) return;
      const short = essay.split("/").pop().replace(/_L2v2\.4$/, "");
      cases.push({ id: `falko-${short}/solo/${i}`, text: s.text, before, after, target: s.target, essay });
    });
  }
  console.log(JSON.stringify(cases, null, 1));
}

// The sentence with a run's suggestions applied (they never overlap).
function applied(text, issues) {
  let out = "", at = 0;
  for (const issue of [...issues].sort((x, y) => x.start - y.start)) {
    if (issue.replacement == null || issue.start < at) continue;
    out += text.slice(at, issue.start) + issue.replacement;
    at = issue.end;
  }
  return out + text.slice(at);
}

function score() {
  const cases = JSON.parse(readFileSync(args[0], "utf8"));
  const answers = JSON.parse(readFileSync(args[1], "utf8"));
  const list = args.includes("--list");
  // The correction only fixes errors: --category correctness leaves out the
  // clarity and style suggestions, which it would count as false alarms.
  const only = option("--category");
  const runs = Math.max(...answers.map((a) => a.run)) + 1;
  const byId = new Map(cases.map((c) => [c.id, { ...c, gold: edits(tokenize(c.text), tokenize(c.target)) }]));
  const total = { tp: 0, fp: 0, fn: 0, cleanAlarms: 0, clean: 0, exact: 0, answered: 0 };
  // By how much the correction changes: long learner sentences are closer to
  // rewriting than to checking.
  const buckets = [
    { name: "0 edits", max: 0 },
    { name: "1–2 edits", max: 2 },
    { name: "3–5 edits", max: 5 },
    { name: "6+ edits", max: Infinity },
  ].map((b) => ({ ...b, tp: 0, fp: 0, fn: 0, answered: 0 }));
  const perCase = new Map();
  for (const answer of answers) {
    const c = byId.get(answer.id);
    if (!c || !answer.issues) continue;
    const issues = only ? answer.issues.filter((i) => i.category === only) : answer.issues;
    const hyp = edits(tokenize(c.text), tokenize(applied(c.text, issues)));
    const gold = new Set(c.gold.map(key));
    const hit = hyp.filter((e) => gold.has(key(e)));
    const bucket = buckets.find((b) => c.gold.length <= b.max);
    for (const t of [total, bucket]) {
      t.tp += hit.length;
      t.fp += hyp.length - hit.length;
      t.fn += c.gold.length - hit.length;
      t.answered++;
    }
    if (!c.gold.length) {
      total.clean++;
      if (hyp.length) total.cleanAlarms++;
    }
    if (hyp.length === hit.length && hit.length === c.gold.length) total.exact++;
    const seen = perCase.get(c.id) || { hits: new Map(), extra: new Map() };
    for (const e of hyp) {
      const bucket = gold.has(key(e)) ? seen.hits : seen.extra;
      const label = `${JSON.stringify(e.from)} → ${JSON.stringify(e.to)}`;
      bucket.set(label, (bucket.get(label) || 0) + 1);
    }
    perCase.set(c.id, seen);
  }
  const errors = answers.filter((a) => a.error).length;
  const pct = (x) => `${(100 * x).toFixed(1)} %`;
  const scores = ({ tp, fp, fn }) => {
    const p = tp / (tp + fp || 1);
    const r = tp / (tp + fn || 1);
    const f05 = (1.25 * p * r) / (0.25 * p + r || 1);
    return `precision ${pct(p)} | recall ${pct(r)} | F0.5 ${pct(f05)} (tp ${tp}, fp ${fp}, fn ${fn})`;
  };
  console.log(`${byId.size} sentences × ${runs} runs, ${total.answered} answers, ${errors} errors`);
  console.log(scores(total));
  for (const b of buckets.filter((b) => b.answered))
    console.log(`  ${b.name}: ${b.answered / runs} sentences | ${b.max ? scores(b) : `false alarms ${b.fp}`}`);
  console.log(`exactly the correction: ${pct(total.exact / (total.answered || 1))} of answers`);
  console.log(`sentences without errors: ${total.clean / runs} per run, changed in ${pct(total.cleanAlarms / (total.clean || 1))} of answers`);
  if (!list) return;
  for (const [id, c] of byId) {
    const seen = perCase.get(id) || { hits: new Map(), extra: new Map() };
    const missed = c.gold.filter((e) => !seen.hits.has(`${JSON.stringify(e.from)} → ${JSON.stringify(e.to)}`));
    if (!missed.length && !seen.extra.size) continue;
    console.log(`\n${id}: ${c.text}`);
    if (c.target !== c.text) console.log(`  correction: ${c.target}`);
    for (const [label, n] of seen.hits) console.log(`  ✓ ${n}/${runs} ${label}`);
    for (const e of missed) console.log(`  ✗ missed ${JSON.stringify(e.from)} → ${JSON.stringify(e.to)}`);
    for (const [label, n] of [...seen.extra].sort((x, y) => y[1] - x[1])) console.log(`  + ${n}/${runs} ${label}`);
  }
}

if (command === "build") build();
else if (command === "score") score();
else {
  console.error("usage: falko.mjs build <falko-id-ctok-zh1 table> [--essays N] | score <cases.json> <answers.json> [--list]");
  process.exit(1);
}
