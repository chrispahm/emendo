#!/usr/bin/env node
// Deletes the telemetry of one install from GlitchTip.
//
// GlitchTip has no API that deletes single events, so the install is
// deleted through its issues: the deletion below deletes the issues whose
// user.id tag is the install ID — and every event that belongs to them.
// That deletes exactly this install's events and no other install's,
// because the install ID is the last part of the fingerprint of every
// event (gate_and_scrub in src-tauri/src/telemetry/client.rs): an issue
// groups the events of one install only. The exactness of the deletion
// rests on that one-install-per-issue rule. When the server has no such
// deletion (404/405/501) or cannot be reached, nothing is deleted and the
// events expire after the retention instead.
//
// Usage: node scripts/telemetry/delete.mjs --install <id>
// Needs GLITCHTIP_URL, GLITCHTIP_TOKEN, GLITCHTIP_ORG and
// GLITCHTIP_PROJECT in the environment.

const args = process.argv.slice(2);
const installIndex = args.indexOf("--install");
const install = installIndex !== -1 ? args[installIndex + 1] : null;
if (installIndex === -1 || !install) {
  console.error("delete.mjs: --install <id> is required: node scripts/telemetry/delete.mjs --install <id>");
  process.exit(1);
}
if (!/^[0-9a-fA-F]{8}-[0-9a-fA-F]{4}-[0-9a-fA-F]{4}-[0-9a-fA-F]{4}-[0-9a-fA-F]{12}$/.test(install)) {
  console.error(`delete.mjs: --install is not a UUID: ${install}`);
  process.exit(1);
}

const REQUIRED = ["GLITCHTIP_URL", "GLITCHTIP_TOKEN", "GLITCHTIP_ORG", "GLITCHTIP_PROJECT"];
const missing = REQUIRED.filter((name) => !process.env[name]);
if (missing.length > 0) {
  console.error(`delete.mjs: missing environment variable${missing.length > 1 ? "s" : ""}: ${missing.join(", ")}`);
  process.exit(1);
}

// The answer when the deletion cannot be made: the retention ends the
// events instead.
const FALLBACK = "events expire after 30 days; no API deletion available";

// The instance may live under a path prefix (e.g. /glitchtip); the API
// paths are appended to it, so the base gets a trailing slash.
const base = new URL(process.env.GLITCHTIP_URL);
if (!base.pathname.endsWith("/")) base.pathname += "/";
const token = process.env.GLITCHTIP_TOKEN;
const org = process.env.GLITCHTIP_ORG;
const project = process.env.GLITCHTIP_PROJECT;
// The token goes in the Authorization header only, never into a URL or a
// printed line.
const auth = { Authorization: `Bearer ${token}` };

async function main() {
  // The deletion filter needs the numeric project id, the events URL works
  // with the slug: read the id once from the project.
  const projectUrl = new URL(`api/0/projects/${encodeURIComponent(org)}/${encodeURIComponent(project)}/`, base);
  let resolved;
  try {
    const response = await fetch(projectUrl, { headers: auth });
    if (!response.ok) {
      console.error(`delete.mjs: resolving the project answered ${response.status} ${response.statusText}`);
      process.exit(1);
    }
    resolved = await response.json();
  } catch (error) {
    // A network error: the deletion could not be made, the retention
    // ends the events instead.
    console.error(`delete.mjs: the project cannot be resolved: ${error?.message ?? error}`);
    console.log(FALLBACK);
    process.exit(2);
  }
  if (resolved?.id == null) {
    console.error("delete.mjs: the project has no id");
    process.exit(1);
  }

  const deleteUrl = new URL(`api/0/organizations/${encodeURIComponent(org)}/issues/`, base);
  deleteUrl.searchParams.set("query", `user.id:${install}`);
  deleteUrl.searchParams.set("project", String(resolved.id));
  console.log(`DELETE ${deleteUrl}`);

  let response;
  try {
    response = await fetch(deleteUrl, { method: "DELETE", headers: auth });
  } catch (error) {
    console.error(`delete.mjs: the deletion request failed: ${error?.message ?? error}`);
    console.log(FALLBACK);
    process.exit(2);
  }
  let shown;
  const body = await response.text();
  try {
    shown = JSON.stringify(JSON.parse(body));
  } catch {
    shown = body.length > 200 ? `${body.slice(0, 200)}…` : body;
  }
  console.log(`answer: ${response.status} ${response.statusText} ${shown}`.trimEnd());
  if (response.ok) process.exit(0);
  if ([404, 405, 501].includes(response.status)) {
    console.log(FALLBACK);
    process.exit(2);
  }
  process.exit(1);
}

await main();
