#!/usr/bin/env node
// Exports the events of one GlitchTip project for analysis: it pages
// through the events API (newest first, the cursor in the Link response
// header) and writes events.jsonl — one event per line — to the current
// directory. --summary prints the summary as a table, --cases out.json
// writes the review cases. The token is only sent as the Authorization
// header and is never printed.
//
// Usage: node scripts/telemetry/export.mjs [--summary] [--cases out.json]
// Needs GLITCHTIP_URL, GLITCHTIP_TOKEN, GLITCHTIP_ORG and
// GLITCHTIP_PROJECT: from the environment, else from .env.local and the
// keychain (see env.mjs and AGENTS.md).

import { writeFileSync } from "node:fs";
import { loadGlitchTipEnv } from "./env.mjs";
import { nextPage, summarize, toCases } from "./lib.mjs";

const args = process.argv.slice(2);
const summary = args.includes("--summary");
const casesIndex = args.indexOf("--cases");
const casesPath = casesIndex !== -1 ? args[casesIndex + 1] : null;
if (casesIndex !== -1 && !casesPath) {
  console.error("export.mjs: --cases needs a file name: node scripts/telemetry/export.mjs [--summary] [--cases out.json]");
  process.exit(1);
}

loadGlitchTipEnv();
const REQUIRED = ["GLITCHTIP_URL", "GLITCHTIP_TOKEN", "GLITCHTIP_ORG", "GLITCHTIP_PROJECT"];
const missing = REQUIRED.filter((name) => !process.env[name]);
if (missing.length > 0) {
  console.error(`export.mjs: missing environment variable${missing.length > 1 ? "s" : ""}: ${missing.join(", ")}`);
  process.exit(1);
}

// The instance may live under a path prefix (e.g. /glitchtip); the API
// paths are appended to it, so the base gets a trailing slash.
const base = new URL(process.env.GLITCHTIP_URL);
if (!base.pathname.endsWith("/")) base.pathname += "/";
const token = process.env.GLITCHTIP_TOKEN;
const org = process.env.GLITCHTIP_ORG;
const project = process.env.GLITCHTIP_PROJECT;

/// One page of the events API: the token goes in the Authorization header
/// only, never into a URL or a printed line.
async function fetchPage(url) {
  const response = await fetch(url, { headers: { Authorization: `Bearer ${token}` } });
  if (!response.ok) throw new Error(`the events API answered ${response.status} ${response.statusText}`);
  return response;
}

try {
  let url = new URL(`api/0/projects/${encodeURIComponent(org)}/${encodeURIComponent(project)}/events/`, base);
  const events = [];
  for (;;) {
    const response = await fetchPage(url);
    events.push(...(await response.json()));
    const next = nextPage(url, response.headers.get("link"));
    if (!next) break;
    url = next;
  }

  const jsonl = events.map((event) => JSON.stringify(event)).join("\n");
  writeFileSync("events.jsonl", events.length > 0 ? `${jsonl}\n` : "");
  console.log(`events: ${events.length} in events.jsonl`);

  if (summary) console.table(summarize(events));
  if (casesPath) {
    const cases = toCases(events);
    writeFileSync(casesPath, `${JSON.stringify(cases, null, 2)}\n`);
    console.log(`cases: ${cases.length} in ${casesPath}`);
  }
} catch (error) {
  console.error(`export.mjs: ${error?.message ?? error}`);
  process.exit(1);
}
