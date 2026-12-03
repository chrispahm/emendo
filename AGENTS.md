# Notes for agents

## Telemetry (GlitchTip)

Error reports and, with consent, suggestion outcomes go to a self-hosted
GlitchTip (see `scripts/telemetry/server/README.md`). To read them:

```bash
node scripts/telemetry/export.mjs --summary --cases cases.json
```

The scripts take `GLITCHTIP_URL`, `GLITCHTIP_ORG`, `GLITCHTIP_PROJECT` and
`GLITCHTIP_TOKEN` from the environment. What is missing there comes from:

- `scripts/telemetry/.env.local` — URL, organization and project. Not
  committed, because it names the internal host; copy it from a colleague or
  write it yourself (`KEY=VALUE` lines).
- the macOS keychain — the API token, a generic password with the service
  `emendo-glitchtip`. Create the token in GlitchTip under *Profile → Auth
  Tokens* (scope `event:read`; `delete.mjs` also needs `event:admin`) and
  store it so it never lands in the shell history:

  ```bash
  security add-generic-password -s emendo-glitchtip -a "$USER" -w
  ```

  (`-w` without a value asks for the token.)

Never print the token or put it into a URL. `events.jsonl` holds users' text:
keep it out of the repository and delete it after the analysis.

The local log of the app is `~/Library/Logs/org.emendo.app/emendo.log`
(macOS); it has the details GlitchTip does not (field geometry, marks).
