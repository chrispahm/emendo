// Fills in the GlitchTip settings the telemetry scripts need, for those not
// set in the environment: GLITCHTIP_URL, GLITCHTIP_ORG and GLITCHTIP_PROJECT
// from scripts/telemetry/.env.local (not committed: it names the internal
// host), GLITCHTIP_TOKEN from the macOS keychain (generic password, service
// "emendo-glitchtip"). The token is never printed.

import { execFileSync } from "node:child_process";
import { readFileSync } from "node:fs";
import { parseEnvFile } from "./lib.mjs";

const KEYCHAIN_SERVICE = "emendo-glitchtip";

export function loadGlitchTipEnv() {
  try {
    const local = parseEnvFile(readFileSync(new URL("./.env.local", import.meta.url), "utf8"));
    for (const [name, value] of Object.entries(local)) {
      if (!process.env[name]) process.env[name] = value;
    }
  } catch {
    // No local file: the environment alone has to do.
  }
  if (!process.env.GLITCHTIP_TOKEN && process.platform === "darwin") {
    try {
      const token = execFileSync("security", ["find-generic-password", "-s", KEYCHAIN_SERVICE, "-w"], {
        encoding: "utf8",
        stdio: ["ignore", "pipe", "ignore"],
      }).trim();
      if (token) process.env.GLITCHTIP_TOKEN = token;
    } catch {
      // Not in the keychain: reported as missing below.
    }
  }
}
