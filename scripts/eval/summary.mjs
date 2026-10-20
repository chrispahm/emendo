// Sums up the answers of src-tauri/src/eval.rs: per sample text and mode, the
// average number of findings and in how many runs each expected (or unwanted)
// finding came up. --list also lists every finding with its count.
//
//   node scripts/eval/summary.mjs answers.json [--list]
import { readFileSync } from "node:fs";

const answers = JSON.parse(readFileSync(process.argv[2], "utf8"));
const list = process.argv.includes("--list");
const runs = Math.max(...answers.map((a) => a.run)) + 1;

// Name -> test of one finding. Names starting with "!" should not come up.
const checks = {
  "address-mixed": {
    "!list item capitalized": (i) => /^(im|in) /.test(i.original) && /^(Im|In) /.test(i.replacement),
    "kennst du → Sie": (i) => /kennst du/.test(i.original) && /Sie/.test(i.replacement),
    "dich → Sie": (i) => /\bdich\b/.test(i.original) && /Sie/.test(i.replacement),
    "Schreib → Schreiben Sie": (i) => /Schreib\b/.test(i.original) && /Sie/.test(i.replacement),
    "dir → Ihnen": (i) => /\bdir\b/.test(i.original) && /Ihnen/.test(i.replacement),
  },
  "address-slip": {
    "Könnten Sie → du": (i) => /Sie/.test(i.original) && /\bdu\b|Könntest/.test(i.replacement),
    "!list item capitalized": (i) => /^(die|eine) /.test(i.original) && /^(Die|Eine) /.test(i.replacement),
    "!capital after salutation": (i) => /^danke/.test(i.original) && /^Danke/.test(i.replacement),
  },
  "clean-letter": {
    "!list item capitalized": (i) => /^(den|die|eine) /.test(i.original) && /^(Den|Die|Eine) /.test(i.replacement),
    "!comma after closing": (i) => /Grüßen$/.test(i.original) && /Grüßen,/.test(i.replacement),
  },
  english: {
    "have went": (i) => /have went/.test(i.original) && !/have went/.test(i.replacement),
    "there measurements": (i) => /there/.test(i.original) && !/\bthere\b/.test(i.replacement),
    "!list item capitalized": (i) => /^(the|a) /.test(i.original) && /^(The|A) /.test(i.replacement),
  },
  grammar: {
    "dass → das": (i) => /dass hat/.test(i.original) && /das hat/.test(i.replacement),
    "werden → wird": (i) => /werden/.test(i.original) && /wird/.test(i.replacement),
    "das → dass": (i) => /das sich/.test(i.original) && /dass sich/.test(i.replacement),
  },
};

const errors = answers.filter((a) => a.error);
const ms = answers.map((a) => a.ms).sort((a, b) => a - b);
console.log(`${runs} runs, ${answers.length} requests, ${errors.length} errors, median ${ms[ms.length >> 1]} ms`);
for (const error of new Set(errors.map((a) => a.error))) console.log(`  error: ${error}`);
for (const text of [...new Set(answers.map((a) => a.id.split("/")[0]))].sort()) {
  for (const mode of ["solo", "grouped"]) {
    const mine = answers.filter((a) => a.id.startsWith(`${text}/${mode}/`));
    const perRun = Array.from({ length: runs }, (_, run) => mine.filter((a) => a.run === run).flatMap((a) => a.issues || []));
    const counts = Object.entries(checks[text] || {}).map(([name, test]) => `${name} ${perRun.filter((issues) => issues.some(test)).length}/${runs}`);
    const average = perRun.reduce((n, issues) => n + issues.length, 0) / runs;
    console.log(`${text} ${mode}: ${average.toFixed(1)} findings | ${counts.join(" | ")}`);
    if (!list) continue;
    const seen = new Map();
    for (const issue of perRun.flat()) {
      const key = `${JSON.stringify(issue.original)} → ${JSON.stringify(issue.replacement)} [${issue.category}]`;
      seen.set(key, (seen.get(key) || 0) + 1);
    }
    for (const [key, n] of [...seen].sort((a, b) => b[1] - a[1])) console.log(`    ${n}× ${key}`);
  }
}
