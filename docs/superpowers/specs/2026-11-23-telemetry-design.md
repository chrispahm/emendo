# Telemetry: error reports and opt-in suggestion feedback

**Status:** design, awaiting approval (revised 2026-11-23: opt-in for both switches, consent and erasure, GlitchTip under a sub-path)
**Date:** 2026-11-23

## Why

Emendo is about to go to its first colleagues (three, then more), and the first weeks will surface many bugs: fields that are not read, suggestions that do not apply, crashes in the platform adapters, slow or failing servers. Today a release build logs nowhere (`log!` writes to stderr, and only `scripts/dev-app.sh` redirects it to a file), so there is not even a file a user could send. The goal is that failures reach the developer on their own, in enough detail to fix them, without asking users for log files.

A second, temporary need: during the pilot, see what Emendo actually suggests and how people react to it (applied, ignored, corrected differently), to find suggestions that are wrong across the board and to improve the prompts. The colleagues are told, and they switch it on themselves.

## Goals

- Crashes, panics and failures of the checking pipeline and the platform adapters arrive in a self-hosted GlitchTip, with the steps that led there (the last log lines), the app version, the OS and the app the user was typing in.
- Abnormal exits that no panic hook sees (segfaults in `unsafe` FFI, a process killed by the user or the OS) are reported on the next start.
- Release builds keep a local, rotating log file.
- An opt-in **extended telemetry** also sends the checked text, the suggestions and what the user did with them, and rewrite inputs and outputs.
- A script exports the events from GlitchTip for analysis (rates per category, source and outcome) and as candidates for `scripts/eval/cases.json`.

## Non-goals

- Usage analytics (feature counts, daily active users, funnels).
- Native crash dumps (minidumps via Crashpad/Breakpad). The exit marker plus the log tail covers abnormal exits well enough for now.
- Offline queueing of events. An event that cannot be sent is dropped; the exit marker survives restarts on its own.
- Remote configuration (turning telemetry on from the server).

## Anti-goals: a failure even if it works

- **Any typed text leaving the machine while extended telemetry is off.** This includes log lines in breadcrumbs, error messages that echo server responses, window titles, document names and paths containing the user name.
- Extended telemetry switched on by anything other than the user's own tick: not by a preset, a default or an update.
- Telemetry that slows typing, checking or applying, or a telemetry failure that breaks the app. All sending is asynchronous and errors are swallowed and logged.
- A second place where data leaves the app (for example an SDK in the webviews).

## Constraints

- **Product promise:** the README says "text never leaves your infrastructure". The GlitchTip server is self-hosted by the organisation; extended telemetry is an explicit, visible exception the user chooses.
- **Server:** GlitchTip on the existing GitLab host (`git-bw.thuenen.de`, 88.198.49.12, apparently at Hetzner, so outside the institute network but reachable without VPN). The IT gives out no more `thuenen.de` subdomains, so it runs under the **sub-path `https://git-bw.thuenen.de/glitchtip/`**. GitLab is the Omnibus package; its nginx owns ports 80/443 and will proxy that path to GlitchTip on `127.0.0.1:8000`. Changes to `gitlab.rb` need `sudo` with a password: the developer runs those commands.
- **Legal:** consent under the GDPR and § 25 TDDDG (device access) for every user. For the institute's own staff also the BDSG rules on employee data and, because extended telemetry records reactions per install, the staff council's co-determination on technical systems suited to monitor behaviour or performance (§ 80 (1) no. 21 BPersVG).
- **GlitchTip speaks the Sentry ingestion API**, so the Rust `sentry` crate can talk to it with an ordinary DSN.
- **CSP:** the webviews may only connect to `'self'` and `ipc:` (`tauri.conf.json`). They report through Rust.
- **Pinned stack:** Tauri 2.3.1, `reqwest` 0.12 with rustls. The `sentry` crate version must use the same `reqwest`/rustls without pulling in OpenSSL or native-tls.
- **Settings model:** `AppConfig` fields use serde defaults; a preset (`src-tauri/preset/settings.json`, not in git) supplies the organisation's settings, minus the personal ones (`parse_preset`).
- **Both platforms:** macOS and Windows share everything except where the log and marker files live.

## Approaches

| | How | Trade-off |
|---|---|---|
| A | `sentry` in Rust and `@sentry/browser` in the webviews | Two places where data leaves the app, two places to keep text out; the CSP must open to an arbitrary, user-set host. |
| B | Own small client in Rust: build Sentry envelopes, POST them with the existing `reqwest`; the frontend reports via `invoke` | No new dependency and full control, but 400–600 lines of our own code for stack traces, rate limits and retries that an SDK already has. |
| **C (chosen)** | `sentry` crate in Rust only; the frontend reports via a new `report_event` command | One exit point and one filter (`before_send`); panics, breadcrumbs, release tags and background sending come with the SDK. Costs one dependency and a re-initialisation when the server URL changes. |

The developer chose **C**: fastest to useful reports, and only one place to guarantee that no text leaves the app unintentionally.

## Design

### Settings

Three new `AppConfig` fields:

| Field | Default | Meaning |
|---|---|---|
| `telemetry_url` | unset | GlitchTip DSN. Empty: nothing is sent, whatever the switches say. |
| `telemetry_errors` | `false` | Send error reports (no typed text). Active opt-in. |
| `telemetry_extended` | `false` | Also send text, suggestions and reactions. Active opt-in, independent of the first switch. |

- **Both switches are off by default and only the user turns them on** (decided by the developer, for data protection). They can be changed at any time in the settings; turning one off stops sending at once.
- The public release ships with an empty URL. The organisation's preset sets `telemetry_url`.
- *(My call.)* `telemetry_url` is organisation-managed. `load_config` uses the preset only when no `settings.json` exists, so without special handling, installs with saved settings would never get the URL. The field is therefore an `Option<String>`: while the saved settings do not contain it (`None`), the preset's value applies at every start. This also covers existing installs and a later DSN change. As soon as the user saves a value of their own (even an empty one), that value wins.
- `parse_preset` resets both switches to `false`, like the personal settings, so no preset, default or update can switch them on.
- The settings window gets a group "Telemetrie" on the *Diagnose* page:

```
Telemetrie
┌───────────────────────────────────────────────────────────┐
│ Server für Fehlerberichte   [https://…@git-bw.thuenen… ]  │
│ Fehlerberichte senden                               [ ]   │
│   Abstürze und Fehler, ohne getippten Text                │
│ Erweiterte Telemetrie                               [ ]   │
│   Sendet zusätzlich geprüfte Sätze, Vorschläge und ob     │
│   du sie übernommen hast – hilft, Emendo zu verbessern.   │
└───────────────────────────────────────────────────────────┘
```

  Both switches start unticked and are disabled while the URL is empty. Below them: the install ID, the button "Löschung meiner Daten beantragen" and a link to the privacy notice (see *Consent*). German and English strings go into `src/locales/*.json`.
- While extended telemetry is on, the tray menu shows a disabled item "Erweiterte Telemetrie aktiv" (English: "Extended telemetry on").
- Saving the settings re-initialises the telemetry client when the URL or a switch changed (`save_config`).

### Consent and data-subject rights

These follow the GDPR rules on consent (Art. 7), information (Art. 13) and erasure (Art. 17). They are not a legal assessment; the organisation's data protection officer confirms them (see *Open: approvals*).

- **Asking once (my call):** with both switches off by default, nobody would find them. So when a `telemetry_url` is set and the user has never answered, Emendo shows a one-time dialog after start:
  - two unticked checkboxes with the same texts as in the settings,
  - a link to the privacy notice,
  - buttons "Speichern" and "Nicht jetzt".

  "Nicht jetzt" counts as an answer, so the dialog does not return; the settings remain the way to change it. A new field `telemetry_asked: bool` records the answer.
- **Privacy notice:** a short text in the app (de/en), reachable from the dialog and the settings group. It covers the controller, purpose per switch, data categories, recipient and hosting (own server at Hetzner, Germany), retention, the right to withdraw at any time, erasure and access, and the right to complain to the supervisory authority. The wording comes from the data protection officer; the builder ships a draft with placeholders.
- **Withdrawal:** unticking a switch stops sending at once (Art. 7(3): as easy as giving consent).
- **Erasure request:** the settings group shows the install ID and a button "Löschung meiner Daten beantragen". It sends a `deletion-request` event (install ID only) to GlitchTip and confirms that the request was received. The developer deletes that install's events with `scripts/telemetry/delete.mjs --install <id>` (GlitchTip API) and must do so within one month (Art. 12(3)). Unticking a switch also offers the request. Whether GlitchTip's API can delete events by tag is checked in the server spike; if not, the fallback is a retention short enough that every event is gone within that month.
- **Retention:** 30 days for all events (my call; enough to fix bugs and evaluate the pilot).

### Identity

- A random install ID (UUID v4), created on first start in the app config directory, is sent as `user.id`. There are no names and no e-mail addresses. It is needed so that an erasure request can find a person's events; it is shown in the settings for the same reason.
- `send_default_pii` stays `false`, and the client sets no IP address. Whether GlitchTip stores the request IP is a server setting (see *Server*).

### Local log file

- `log!` also writes to `<app log dir>/emendo.log`, rotated at 5 MB with one previous file (`emendo.log.1`). The app log dir is Tauri's `app_log_dir()`: on macOS `~/Library/Logs/org.emendo.app/`, on Windows under `%LOCALAPPDATA%`. Dev builds keep writing to stderr as today; writing the file there as well is harmless.
- An in-memory ring buffer keeps the last 200 lines. They become the breadcrumbs of every error event.
- Before lines leave the machine, a scrubber replaces the user's home directory with `~`. *Contract:* log lines never contain typed text, window titles or document names. The audit (step 1 of the plan) checks every `log!` site; a known case is `platform/windows.rs:775` (`word-comment name=…`, a Word comment's author name), which is dropped or replaced by its length.

### Error reports (`telemetry_errors`)

Every event carries these tags and context: app version (`release`), OS and version, architecture, UI language, the focused app's identifier (bundle id on macOS, executable name on Windows; never the window title), field role, LanguageTool on/off, model name, prompt fingerprint (`prompt_fingerprint`), install ID.

| Event | Source | Level |
|---|---|---|
| Panic | `sentry` panic integration, alongside the existing `log_panics` hook | fatal |
| Abnormal exit | Exit marker (below) | fatal |
| Failure in the checking pipeline | Explicit `telemetry::error(kind, fields)` calls at the failure sites: non-2xx or unparsable model answers, timeouts, LanguageTool errors, `verify_findings` errors | error |
| Adapter failure | Same, at the `*-failed` sites: apply/replace failed, field unreadable, UIA unavailable, emit failures, overlay/material failures | error |
| Webview error | `error` and `unhandledrejection` in each webview, plus explicit `console.warn("[emendo] … failed")` sites, sent via `invoke("report_event")` | error |
| Dropped suggestion (`dropped-issues`: original not found) | Counts only | warning |

- **Grouping:** events are fingerprinted by `kind` (and the error class where there is one), so GlitchTip shows one issue per kind of failure with a count.
- **Rate limit:** at most 10 events of the same `kind` per hour per install. Further ones are counted, and the next event of that kind carries the number it stands for.
- **Error messages** *(my call)*: in error-only mode, no free-text error strings are sent, only structured fields: `kind`, HTTP status, error class (for example `timeout`, `connect`, `json`, `schema`), duration and byte counts. Server bodies and serde messages can quote the user's text: `chat_json_once` builds `"Backend returned {status}: {body}"`, and serde errors quote the offending value. Concretely:
  - **Rust:** the failure sites pass an error class, not the message.
  - **Webviews:** `report_event` takes `{ kind, class, status }` for errors and never `String(error)`. JS exceptions send their stack frames (file:line) and the error name, but not the message.
  - **Notification log:** the line at `lib.rs:3073` (`notify … body=`) no longer logs the body.
  - **Extended mode** additionally sends the full messages.
  - The "no text" test covers event bodies, messages and breadcrumbs.

**Exit marker:**
1. At start, Emendo writes `running.json` (version, start time, pid) into the app data dir.
2. A clean quit removes it; that is the tray's "Quit", OS logout and `RunEvent::Exit`.
3. If a start finds the file, it reports "unexpected exit" with the previous version, the uptime, and the last 200 lines of `emendo.log`, which still holds the previous run's tail. Then it writes its own marker.
4. Updates that restart the app remove the marker first.

### Extended telemetry (`telemetry_extended`)

Only when the switch is on (and a URL is set). These events have level `info`, are fingerprinted by `[kind, source, category, outcome]`, and are not rate-limited beyond the SDK's own limits.

**`suggestion-outcome`:** one event per suggestion that was underlined, sent when its life ends.

*What counts as one suggestion (my call):* results are cached per segment text, across fields and restarts. So a suggestion is identified, per app run, by the segment text (hash), span, replacement and source.
- Leaving the field does not end its life. When the cached suggestion comes back, it continues the same record.
- The record closes with `applied`, `ignored`, `dictionary` or `edited`. It also closes with `rechecked` if a new check of the unchanged text no longer contains it.
- Records still open when the app quits are sent as `unresolved` (best-effort).
- Tracking state is not persisted across restarts. A suggestion that comes back after a restart starts a new record. That is rare enough for the rates to remain meaningful.

- **Outcome**, one of:
  - `applied`: from the card or the shortcut.
  - `ignored`
  - `dictionary`: added to the dictionary.
  - `edited`: the user changed the text inside its span themselves.
  - `rechecked`: a new check of the unchanged text no longer contains it.
  - `unresolved`: still open when the app quit (sent best-effort).
- **Fields:**
  - the segment text and the context sent to the model (`contextOf`),
  - original, replacement, category, source (`llm`/`lt`) and LanguageTool rule,
  - the model's verdict on LanguageTool findings,
  - whether the card was opened and whether the explanation was shown,
  - milliseconds from underline to outcome,
  - the app identifier.
- For `edited`, also the segment text after the edit.

**`rewrite-outcome`:** one per rewrite card use. Fields: mode, input selection (with the context sent), output, and outcome (`applied`, `copied`, `closed`, or `retried` with another mode).

**`verify-verdict`:** LanguageTool findings the model rejected, with the sentence, rule and replacement. These are the candidates for wrong LanguageTool rules.

The outcome tracking lives in the frontend (`checker.js`, `overlay.js`, `monitor.js`, `rewrite-card.js`), which already knows each suggestion's lifecycle (`issue-ignored`, `apply_fix`, `mergeWindow`). It reports via `invoke("report_event", { kind, data })`. Rust drops the call unless extended telemetry is on, and attaches the common context.

### The single filter

All events pass one `before_send` in Rust:
- It drops everything while the URL is empty.
- It drops error events while `telemetry_errors` is off.
- It drops extended kinds while `telemetry_extended` is off.
- It applies the home-directory scrubber.

Unit tests pin this: with extended off, no event body or breadcrumb may contain a field from the extended schema.

### Server

- GlitchTip runs via `docker compose` on the GitLab host. It follows the official `compose.sample.yml` (postgres with `max_locks_per_transaction=512`, valkey, `glitchtip/glitchtip`, `SERVER_ROLE=all_in_one`), bound to `127.0.0.1:8000`, with data under `/srv/glitchtip`.
- **Sub-path:** `BASE_PATH=/glitchtip` and `GLITCHTIP_DOMAIN=https://git-bw.thuenen.de`. GitLab's nginx gets a `location ^~ /glitchtip/` in its own server block via `nginx['custom_gitlab_server_config']`, so GitLab's existing certificate covers it and no new DNS entry is needed.
  - GlitchTip documents `BASE_PATH` in one sentence only. Whether the proxy must keep or strip the prefix, and whether the web UI, the API and the ingestion endpoint all work under it, is unknown.
  - **Spike first:** run GlitchTip with a throwaway nginx container on the server, bound to localhost only, and test the UI, login, project creation, ingestion with a DSN containing the path (`https://<key>@git-bw.thuenen.de/glitchtip/<project>`, which the Sentry SDKs accept) and deletion via the API. Only then change `gitlab.rb`.
  - No GitLab user or group may be called `glitchtip`: the nginx location would hide it.
- Settings: open registration off after creating the developer's account, event retention 30 days (`GLITCHTIP_MAX_EVENT_LIFE_DAYS`), and no storage of client IPs if GlitchTip offers the switch.
- One organisation and one project "emendo". Its DSN goes into the preset.
- The developer runs the `sudo` steps (`gitlab.rb`, `gitlab-ctl reconfigure`); the rest is prepared as commands and files in `scripts/telemetry/server/`.

### Export script

`scripts/telemetry/export.mjs` (Node, no dependencies):
- It reads the events of the project through the GlitchTip API, using an API token from an environment variable, and writes `events.jsonl`.
- `--summary` prints outcome rates per source, category and LanguageTool rule.
- `--cases` writes `suggestion-outcome` events whose outcome is `ignored` or `edited` as candidates in the format of `scripts/eval/cases.json`, for review by hand.

## Testing

- **Rust unit tests:**
  - the filter matrix (URL empty/set × errors on/off × extended on/off × event kind),
  - preset stripping of `telemetry_extended`,
  - the exit-marker lifecycle,
  - log rotation and the ring buffer,
  - the home-directory scrubber,
  - the rate limit.
- **JS tests** (`node --test`): the outcome tracker turns lifecycle events into exactly one outcome per suggestion.
- **End to end:** a local GlitchTip in Docker. Check that a forced panic, a killed process (the next start reports it), a failing model URL, a JS error, and with extended on an applied, ignored and edited suggestion each arrive with the expected fields; and that with extended off, a capture of all requests (mitmproxy or GlitchTip's raw event JSON) contains none of the test sentence's words.

## Open: approvals (outside the code)

- **Data protection officer:** privacy notice text, entry in the record of processing activities (Art. 30), data processing agreement with Hetzner (Art. 28, possibly already in place for GitLab), and whether a data protection impact assessment (Art. 35) is needed for extended telemetry.
- **Staff council:** extended telemetry, probably also error reports, before rolling them out to staff. Consent by employees is only valid if it is truly voluntary; a feature that is off by default, can be withdrawn and brings no disadvantage supports that, but does not replace the co-determination.
- **Public release:** reports from people outside the institute are acceptable with the same opt-in (decided by the developer).

## Left to the builder

- The `sentry` crate version and features that fit the pinned `reqwest`/rustls.
- The exact list of failure sites after the log audit.
- How the outcome tracker identifies a suggestion across re-checks (the existing `key` of segment start plus span plus source is the likely candidate).
- The precise tray and settings layout within the existing components.
- The eval case format details for `--cases`.
