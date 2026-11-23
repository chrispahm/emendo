# Telemetry Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Opt-in error reports and opt-in extended suggestion feedback from Emendo to a self-hosted GlitchTip under `https://git-bw.thuenen.de/glitchtip/`. Release builds also keep a rotating local log, and abnormal exits are reported on the next start.

**Architecture:**
- A new Rust module `telemetry` owns everything that leaves the machine: log file and ring buffer, scrubber, consent filter, rate limit, exit marker and the `sentry` client.
- The webviews report through one Tauri command, `report_event`; the CSP stays closed.
- The suggestion-outcome tracker is pure JS in the main window, fed by the checker and the overlay's events.

**Tech Stack:** Rust (Tauri 2.3.1, `sentry` 0.46 with rustls over the existing `reqwest` 0.12), vanilla JS with `node --test`, GlitchTip 6 in Docker behind GitLab Omnibus nginx, Node scripts without dependencies.

**Spec:** `docs/superpowers/specs/2026-11-23-telemetry-design.md`

## Global Constraints

- Both switches default to `false`, and only the user turns them on. `parse_preset` resets `telemetry_errors`, `telemetry_extended` and `telemetry_asked`.
- With `telemetry_url` empty, nothing is sent, whatever the switches say.
- Error-only mode never sends free text from servers, serde or JS error messages. It sends only `kind`, error class, HTTP status, durations, byte counts and stack frames (file:line).
- Log lines (and so breadcrumbs) never contain typed text, window titles or document names. The home directory is replaced by `~` before anything is sent.
- The window title is never sent. The app identifier is the bundle id (macOS) or the executable name (Windows).
- All sending is asynchronous. A telemetry failure is logged and swallowed and never reaches the user.
- Rate limit: at most 10 events of one `kind` per hour per install, for error events only.
- Ring buffer: 200 lines. Log file `emendo.log`, rotated at 5 MB to `emendo.log.1`.
- Retention 30 days (`GLITCHTIP_MAX_EVENT_LIFE_DAYS=30`).
- `sentry` must stay at a version whose `rust-version` is ≤ the toolchain in use (local rustc 1.85.0; `sentry` 0.49 needs 1.89, 0.46.2 needs 1.81). There must be exactly one `reqwest` 0.12 and no OpenSSL or native-tls in the tree.
- UI copy in German and English (`src/locales/de.json`, `src/locales/en.json`), using the exact strings below where given.
- No GitLab user or group named `glitchtip`.

## Review Focus

1. **Server unreachable or DSN malformed** (typo in the settings, server down, offline laptop): the app checks text as usual, no dialog or tray error appears, and a log line says why. → Task 5 test `invalid_dsn_disables_client_without_panic`.
2. **Switching a box off while events are queued:** nothing more is sent after the save returns. The filter reads the live settings, not the ones from init time. → Task 4 test `filter_reads_current_settings_after_change`.
3. **A server error body quoting the user's text** (`Backend returned 400: … <text> …`, a serde error quoting the value) while only error reports are on: neither the event nor its breadcrumbs contain it. → Task 7 test `error_event_carries_class_not_message`.
4. **Quit right after applying a suggestion:** the applied outcome is sent once, and it is not overwritten by an `unresolved` from the flush. → Task 9 test `resolved_record_is_not_flushed_again`.
5. **A suggestion that comes back from the cache in another field or after leaving and returning:** it continues one record and is not reported as `rechecked` or `edited` when the field merely changed. → Task 9 test `leaving_the_field_keeps_records_open`.

---

### Task 1: Log file, ring buffer and scrubber

**Files:**
- Create: `src-tauri/src/telemetry/mod.rs`, `src-tauri/src/telemetry/logfile.rs`, `src-tauri/src/telemetry/scrub.rs`
- Modify: `src-tauri/src/lib.rs:14-18` (the `log!` macro), `src-tauri/src/lib.rs` `run()`/`.setup` (call `logfile::init`)

**Interfaces:**
- Produces:
  - `telemetry::logfile::init(dir: &Path)`: opens `dir/emendo.log` in append mode and flushes the lines buffered before init.
  - `telemetry::logfile::write_line(line: &str)`: appends to the file and the ring.
  - `telemetry::logfile::recent() -> Vec<String>`: up to 200, oldest first.
  - `telemetry::logfile::previous_tail(dir: &Path, max: usize) -> Vec<String>`: the last `max` lines of `emendo.log`, read before this run writes to it.
  - `telemetry::scrub::home(text: &str) -> String`
- `log!` keeps its format (`"{timestamp} {message}"`). It still calls `eprintln!` and then `$crate::telemetry::logfile::write_line`.

- [ ] **Step 1: Write the failing tests** in `logfile.rs`/`scrub.rs` `#[cfg(test)]`, using a temp dir under `std::env::temp_dir()`:
  - `rotates_at_five_megabytes`: writing past 5 × 1024 × 1024 bytes leaves `emendo.log.1` and a smaller `emendo.log`, with no `.2`.
  - `ring_keeps_last_200_lines`: after 250 writes, `recent().len() == 200`, the first entry is line 51 and the last is line 250.
  - `lines_before_init_reach_the_file`: a line written before `init` is in the file afterwards.
  - `previous_tail_reads_the_last_lines`
  - `home_dir_becomes_tilde`: `/Users/alice/x` → `~/x` when HOME is `/Users/alice`, and `C:\Users\alice\x` → `~\x` when USERPROFILE is `C:\Users\alice`. Pass the home dir as a parameter of an inner `fn home_with(text, home)` so the test does not touch the environment.
- [ ] **Step 2: Run them to see them fail.** Run `cd src-tauri && cargo test telemetry::`. Expected: they fail to compile, because the module is missing.
- [ ] **Step 3: Implement.** The ring is a `Mutex<VecDeque<String>>` in a `static` (`OnceLock`). The file handle sits in the same mutex. Rotation renames on the write that crosses the limit. Call `init(&app.path().app_log_dir()?)` at the top of `.setup`.
- [ ] **Step 4: Check it passes.** Run `cargo test telemetry::`. Expected: PASS. Then run `scripts/dev-app.sh`; afterwards `~/Library/Logs/org.emendo.app.dev/emendo.log` exists and grows. The exact directory comes from `app_log_dir()`: print it once and note it in the README section of Task 13.
- [ ] **Step 5: Commit.** `git commit -m "Keep a rotating log file and the last 200 lines in memory"`

### Task 2: Log audit (no text in log lines)

**Files:**
- Modify: `src-tauri/src/lib.rs` (`notify` logging near line 3073), `src-tauri/src/platform/windows.rs:775`, and any other `log!` site found by the audit

**Interfaces:** none new.

- [ ] **Step 1: List every `log!` site with a `{…}` argument.** Run `grep -rn 'log!(' src-tauri/src | grep '{'`. Mark each argument that can hold typed text, a window title, a document name, a person's name, a server response body or a serde message.
- [ ] **Step 2: Fix the marked sites:**
  - `notify title={title:?} body={body:?}` → `notify title_len={} body_len={}`
  - `word-comment name={:?}` → `word-comment name_len={}`
  - error values from servers (`error={error}` where `error` can carry a body) stay in the log only when they are passed as an error class (Task 7). Until then, cut them to their first line and 200 characters with a helper `fn short_error(e: &dyn Display) -> String` in `telemetry/scrub.rs`.
- [ ] **Step 3: Add the test** `short_error_keeps_first_line_and_200_chars` in `scrub.rs`.
- [ ] **Step 4: Verify.** Run `cargo test` (expected: PASS) and repeat the grep from step 1. Expected: no marked argument is left. Record the audited list in the commit message.
- [ ] **Step 5: Commit.** `git commit -m "Keep typed text, names and server bodies out of the log"`

### Task 3: Settings fields, preset, install ID

**Files:**
- Modify: `src-tauri/src/lib.rs`: `AppConfig` (~line 118), `impl Default` (~370), `parse_preset` (~1192), `load_config` (~1212), `save_config` (~1232)
- Create: `src-tauri/src/telemetry/identity.rs`

**Interfaces:**
- New `AppConfig` fields, all `#[serde(default)]`:
  - `telemetry_url: Option<String>`
  - `telemetry_errors: bool`
  - `telemetry_extended: bool`
  - `telemetry_asked: bool`
- Produces:
  - `fn effective_telemetry_url(saved: &AppConfig, preset: Option<&AppConfig>) -> String`: the saved value when `Some`, else the preset's, else `""`. Trimmed.
  - `telemetry::identity::install_id(dir: &Path) -> String`: reads `dir/install-id`, or creates it with a UUID v4. Use the `uuid` crate (`v4` feature) if it is not already in the tree; check with `cargo tree -i uuid`.
  - `#[tauri::command] fn get_telemetry_info(app) -> TelemetryInfo { install_id: String, url: String }`: for the settings page.

- [ ] **Step 1: Write the failing tests** in `lib.rs` `mod tests`:
  - `preset_cannot_switch_telemetry_on`: a preset with `"telemetry_errors":true,"telemetry_extended":true,"telemetry_asked":true,"telemetry_url":"https://k@h/glitchtip/1"` parses to all three `false`, with `telemetry_url == Some("https://k@h/glitchtip/1")`.
  - `missing_url_falls_back_to_preset`: saved `None` and preset `Some("a")` → `"a"`.
  - `saved_empty_url_wins_over_preset`: saved `Some("")` and preset `Some("a")` → `""`.
  - `telemetry_defaults_are_off`: `AppConfig::default()` has both switches `false`, `asked` `false` and url `None`.
  - In `identity.rs`: `install_id_is_stable` (two calls give the same value; the file holds 36 chars).
- [ ] **Step 2: Run them to see them fail.** Run `cargo test preset_cannot` and the others. Expected: they fail to compile.
- [ ] **Step 3: Implement the fields and the functions.** `save_config` keeps `telemetry_url: None` as `None` (the form sends `null` when the user has never typed in the field).
- [ ] **Step 4: Check it passes.** Run `cargo test`. Expected: PASS, including the existing preset tests.
- [ ] **Step 5: Commit.** `git commit -m "Add opt-in telemetry settings and an install ID"`

### Task 4: Consent filter and rate limit

**Files:**
- Create: `src-tauri/src/telemetry/filter.rs`

**Interfaces:**
- Produces:
  - `pub enum EventClass { Error, Extended, DeletionRequest }`
  - `pub struct Consent { pub url: String, pub errors: bool, pub extended: bool }`, set and read through `telemetry::filter::set_consent(Consent)` and `current() -> Consent` (a global `RwLock`).
  - `pub fn allowed(consent: &Consent, class: EventClass) -> bool`
    - `DeletionRequest` is allowed whenever the url is non-empty.
    - `Error` needs `errors`.
    - `Extended` needs `extended`. It does not need `errors`.
  - `pub struct RateLimit` with `fn admit(&mut self, kind: &str, now_secs: u64) -> Admit`, where `enum Admit { Send { dropped_before: u32 }, Drop }`. It allows 10 per kind per rolling hour.

- [ ] **Step 1: Write the failing tests:**
  - `filter_matrix`: url `""`/`"x"` × errors × extended × each class, checked against the rules above (24 assertions in a loop over a table).
  - `filter_reads_current_settings_after_change`: `set_consent` with extended on, then off → `allowed(&current(), Extended) == false`.
  - `rate_limit_drops_the_eleventh_and_reports_the_count`: 10 × `Send{0}`, then 3 × `Drop`; after the hour, `Send { dropped_before: 3 }`.
- [ ] **Step 2: Run them to see them fail.** Run `cargo test telemetry::filter`. Expected: they fail to compile.
- [ ] **Step 3: Implement.**
- [ ] **Step 4: Check it passes.** Run `cargo test telemetry::filter`. Expected: PASS.
- [ ] **Step 5: Commit.** `git commit -m "Gate every telemetry event on the user's consent"`

### Task 5: The sentry client

**Files:**
- Modify: `src-tauri/Cargo.toml`
- Create: `src-tauri/src/telemetry/client.rs`
- Modify: `src-tauri/src/lib.rs`: `.setup`, `save_config`, `log_panics`

**Interfaces:**
- Consumes: `filter::{allowed, current, set_consent, RateLimit}`, `logfile::recent`, `scrub::home`, `identity::install_id`.
- Produces:
  - `telemetry::configure(consent: Consent, install_id: &str, release: &str)`: closes any previous client. When the url is empty or invalid, the client stays off and a line is logged.
  - `telemetry::set_tag(key: &str, value: &str)`, with keys `app`, `field_role`, `languagetool`, `model`, `prompt`, `ui_language`.
  - `telemetry::error(kind: &str, class: &str, fields: &[(&str, serde_json::Value)])`
  - `telemetry::extended(kind: &str, data: serde_json::Value)`
  - `telemetry::deletion_request() -> bool`: true when it was sent.
- Cargo: `sentry = { version = "0.46", default-features = false, features = ["backtrace", "contexts", "panic", "reqwest", "rustls"] }`, and under `[dev-dependencies]` the same crate with `features = ["test"]`.

**Event shape:**
- Errors and extended events use level `error` or `info` respectively and carry `tags.kind`.
- The fingerprint is `[kind, class]` for errors and `[kind, data.source, data.category, data.outcome]` for extended events, with missing parts dropped.
- `user.id` is the install ID and there is no IP.
- Breadcrumbs are `recent()` passed through `scrub::home`, for errors only. Extended events get no breadcrumbs.
- Every send goes through `allowed(&current(), class)` and, for errors, the `RateLimit`. `before_send` applies `scrub::home` to the message and to the string values of `extra`.

- [ ] **Step 1: Check the dependency.** Run `cargo tree -i reqwest` and `cargo tree -i openssl-sys`. Expected: one `reqwest v0.12.x`, and the `openssl-sys` command reports that the package was not found. If the `rustls` feature has another name in 0.46, use the one `cargo info sentry@0.46` lists, keeping native-tls out.
- [ ] **Step 2: Write the failing tests** with `sentry::test::with_captured_events`:
  - `error_event_has_tags_breadcrumbs_and_no_ip`: after three `log!` lines, `error("model-request", "timeout", &[("status", json!(0))])` → one event with `tags.kind == "model-request"`, ≥ 3 breadcrumbs, `user.id` set and `user.ip_address` none.
  - `extended_is_dropped_when_off`: consent with errors on and extended off → `extended("suggestion-outcome", json!({"segment":"Geheimer Satz"}))` captures nothing.
  - `error_breadcrumbs_never_contain_extended_fields`: after an extended event with `"Geheimer Satz"` while extended is on, switching extended off and sending an error → no string in the captured error contains `Geheimer`.
  - `invalid_dsn_disables_client_without_panic`: `configure` with url `"not a dsn"` does not panic, and a following `error(...)` captures nothing.
  - `panic_is_captured`: `std::panic::catch_unwind` of a `panic!("boom")` inside `with_captured_events` → one event with level fatal.
- [ ] **Step 3: Run them to see them fail.** Run `cargo test telemetry::client`. Expected: they fail to compile.
- [ ] **Step 4: Implement.**
  - Hold the `ClientInitGuard` in a global `Mutex<Option<_>>`; `configure` drops the old guard with a 2 s flush.
  - Wire it in `.setup`: after `load_config`, call `configure` with the effective URL from Task 3, and `set_tag("ui_language", …)`.
  - Wire it in `save_config`: after the write, call `configure` again when url or switches changed. Also refresh the tags `languagetool`, `model` and `prompt` (the value `prompt_fingerprint` computes; factor that into a plain `fn prompt_fingerprint_of(config: &AppConfig) -> String`).
  - In `update_app_items`: `set_tag("app", &status.bundle_id)` (empty when there is no app in front).
  - In the field-update path (`follow_field`'s caller in `.setup`): `set_tag("field_role", &field.role)`.
  - `log_panics` keeps its log line. The sentry panic integration captures the panic afterwards.
- [ ] **Step 5: Check it passes.** Run `cargo test`. Expected: PASS.
- [ ] **Step 6: Commit.** `git commit -m "Send consented events to GlitchTip through the sentry client"`

### Task 6: Exit marker

**Files:**
- Create: `src-tauri/src/telemetry/marker.rs`
- Modify: `src-tauri/src/lib.rs`:
  - `run()`: change `.run(tauri::generate_context!())` into `.build(...)?.run(|app, event| …)` to see `RunEvent::Exit`.
  - the tray `"quit"` arm,
  - `check_for_update`: before `download_and_install`.

**Interfaces:**
- Produces:
  - `marker::start(dir: &Path, version: &str, now_secs: u64) -> Option<PreviousRun>`: returns the previous marker if one was left behind, then writes the new one.
  - `marker::clean_exit(dir: &Path)`
  - `pub struct PreviousRun { pub version: String, pub started: u64, pub pid: u32 }`
- In `.setup`:
  - The marker sits in `app_data_dir()/running.json`.
  - If `start` returns `Some(prev)`, call `telemetry::error("unexpected-exit", "exit", &[("previous_version", …), ("uptime_s", now - prev.started)])`, with `previous_tail(log_dir, 200)` (scrubbed) as breadcrumbs instead of `recent()`. Add a variant `error_with_breadcrumbs(kind, class, fields, lines: Vec<String>)` in `client.rs`.
  - Read the tail **before** `logfile::init` writes the first line of this run.

- [ ] **Step 1: Write the failing tests:**
  - `fresh_start_has_no_previous_run`
  - `left_marker_is_reported_once`: `start` twice without `clean_exit` gives `Some` on the second call, and a third call after `clean_exit` gives `None`.
  - `corrupt_marker_counts_as_previous_run_with_unknown_version`
- [ ] **Step 2: Run them to see them fail.** Run `cargo test telemetry::marker`. Expected: they fail to compile.
- [ ] **Step 3: Implement it and wire it in.** `clean_exit` runs on `RunEvent::Exit`, in the `"quit"` arm before `app.exit(0)`, and right before `download_and_install`.
- [ ] **Step 4: Verify.**
  - Run `cargo test` (expected: PASS).
  - In the dev app with a local GlitchTip (Task 13) or with telemetry off: start it, `kill -9` its pid, start it again. The log then shows `[emendo] unexpected-exit previous_version=…`. Quitting via the tray and starting again shows no such line.
- [ ] **Step 5: Commit.** `git commit -m "Report runs that ended without a clean quit"`

### Task 7: Error reports at the failure sites

**Files:**
- Create: `src-tauri/src/telemetry/class.rs`
- Modify: `src-tauri/src/lib.rs`:
  - model requests (`chat_json_once` ~1771 and its callers), `check_languagetool`, `verify_findings`, `apply_fix`, `rewrite_text`,
  - the `*-failed` log sites from Task 2: `overlay-follow-failed`, `overlay-panel-failed`, `card-material-failed`, `sidebar-material-failed`, `shortcut-register failed`, `update check failed`/`update failed`.
- Modify: `src-tauri/src/platform/macos.rs`, `src-tauri/src/platform/windows.rs` and `windows/*.rs`: the `*-failed`/`unavailable` sites (`field-update-emit-failed`, `uia-unavailable`, `powerpoint-replace failed`, …).

**Interfaces:**
- Produces:
  - `class::of_reqwest(e: &reqwest::Error) -> &'static str`: one of `timeout`, `connect`, `status`, `decode`, `request`.
  - `class::of_status(code: u16) -> String`: `"http-4xx"`/`"http-5xx"`.
  - `class::JSON = "json"`, `class::SCHEMA = "schema"`, `class::OTHER = "other"`.
- Kinds: `model-request`, `languagetool-request`, `verify-request`, `rewrite-request`, `apply-fix`, `adapter`, `overlay`, `shortcut`, `update`, and `dropped-issues` (class `not-found`, field `count`, sent at level `warning`: add a `level` parameter to an internal `send` used by `error`).
  - Fields: `status` (number), `ms`, `bytes`, `app` (from the tag) and, for `adapter`, `site` (the log site name, e.g. `"uia-unavailable"`).
  - The error string itself is never a field.

- [ ] **Step 1: Write the failing tests:**
  - `error_event_carries_class_not_message`: simulate a model call failing with body `Backend returned 400: {"detail":"Der Geheimsatz"}` (factor the reporting into `fn report_backend_failure(status: Option<u16>, err: &str, ms: u64)` and call it directly). Under `with_captured_events`, no string in the event or its breadcrumbs contains `Geheimsatz`, and `tags.kind == "model-request"` and `extra.status == 400`.
  - `classifies_status_codes`: 404 → `http-4xx`, 503 → `http-5xx`.
- [ ] **Step 2: Run them to see them fail.** Run `cargo test error_event_carries`. Expected: they fail to compile.
- [ ] **Step 3: Implement and wire in.** At each site, add one `telemetry::error(kind, class, fields)` next to the existing `log!`. Keep the `log!` (cut with `short_error` from Task 2).
- [ ] **Step 4: Check it passes.** Run `cargo test`. Expected: PASS. In the dev app with telemetry on and the model URL set to `http://127.0.0.1:9/v1/`, one `model-request`/`connect` event arrives, at most 10 per hour.
- [ ] **Step 5: Commit.** `git commit -m "Report failures of servers, adapters and windows as error classes"`

### Task 8: `report_event` and webview error reporting

**Files:**
- Modify: `src-tauri/src/lib.rs`: a new command `report_event`, registered in `invoke_handler`
- Create: `src/telemetry.js`, `src/telemetry.test.js`
- Modify: `src/main.js` (call `installErrorReporting()` once per window), the `console.warn("[emendo] … failed", error)` sites in `src/overlay.js`, `src/monitor.js`, `src/rewrite-card.js` and `src/settings.js`

**Interfaces:**
- Rust: `#[tauri::command] fn report_event(kind: String, data: serde_json::Value)`.
  - Allowed kinds: `webview-error` and `webview-failure` (class `Error`); `suggestion-outcome`, `rewrite-outcome` and `verify-verdict` (class `Extended`).
  - Unknown kinds are dropped with a log line.
  - Errors go to `telemetry::error(kind, data.class or "other", …)`; extended kinds go to `telemetry::extended`.
- JS:
  - `export function sanitizeError(error) -> { name: string, frames: string[] }`: frames are `file:line:col` from `error.stack`, with query strings and the origin stripped, at most 20. The message is never included.
  - `export function reportFailure(kind, error)`: `invoke("report_event", { kind: "webview-failure", data: { site: kind, class: classOf(error), window } })`. `classOf` maps strings that contain `timed out`/`timeout` → `timeout`, `connect`/`refused` → `connect` and `JSON` → `json`, else `other`. It inspects the string locally; the string itself is never sent.
  - `export function report(kind, data)`: a thin wrapper around `invoke("report_event", …)` that swallows rejections.
  - `export function installErrorReporting()`: `error`/`unhandledrejection` → `webview-error` with `{ window, ...sanitizeError(e) }`.

- [ ] **Step 1: Write the failing tests** in `src/telemetry.test.js`:
  - `sanitizeError drops the message`: `new Error("Geheimer Satz")` → JSON without `Geheimer`, `name == "Error"` and `frames.length ≥ 1`.
  - `classOf maps known failures`: `"request timed out"` → `timeout`, `"Connection refused"` → `connect`, `"x"` → `other`.
- [ ] **Step 2: Run them to see them fail.** Run `npm test`. Expected: FAIL, the module is missing.
- [ ] **Step 3: Implement.** Replace each `console.warn("[emendo] X failed", error)` with a `console.warn` that has the same text plus `reportFailure("X", error)`. Keep the `console.warn` for dev logs.
- [ ] **Step 4: Check it passes.** Run `npm test` and `cargo test`. Expected: PASS.
- [ ] **Step 5: Commit.** `git commit -m "Report webview errors through Rust without their messages"`

### Task 9: Suggestion-outcome tracker (pure)

**Files:**
- Create: `src/outcomes.js`, `src/outcomes.test.js`

**Interfaces:**
- `export function identityOf(issue) -> string`: `${hash(issue.segmentText)}:${issue.start}:${issue.end}:${issue.replacement}:${issue.source ?? "llm"}`. Use the same FNV hash as `hash` in `checker.js`; move it into an exported helper in `src/segments.js` if it is not exported yet.
- `export function createOutcomeTracker({ report, now })`, returning:
  - `observe({ fieldKey: string, issues: Issue[], hasSegment: (text) => boolean })`
    - New identities open records (`seenAt = now()`, `fieldKey`).
    - Open records missing from `issues`:
      - if `fieldKey` equals the record's `fieldKey` and `hasSegment(record.segmentText)` → close `rechecked`;
      - if `fieldKey` is the same and the segment is gone → close `edited` with `editedText` = the text of the issue segment now starting at the record's `segmentStart`. The caller passes it as `segmentAt(start)` on the same object; when it is missing, `editedText` is `null`.
      - if `fieldKey` differs, keep the record open.
  - `resolve(identity, outcome)`, with outcome one of `applied`, `ignored`, `dictionary`.
  - `seen(identity, { explained: boolean })`: marks `cardOpened`, and `explained` when true.
  - `flush()`: closes every open record as `unresolved`.
- On close: `report("suggestion-outcome", { outcome, segment, context, original, replacement, category, source, rule, verdict, card_opened, explained, ms, app, edited_text })`. `original = segmentText.slice(start, end)`, and `ms = now() - seenAt`.

- [ ] **Step 1: Write the failing tests:**
  - `applied_closes_once`
  - `resolved_record_is_not_flushed_again`: resolve `applied`, then `flush()` → exactly one report, and its outcome is `applied`.
  - `leaving_the_field_keeps_records_open`: observe in field A, then in field B without the issue, then in A with the issue again → no report; then `flush()` → one `unresolved`.
  - `recheck_without_the_issue_closes_rechecked`
  - `edit_inside_the_span_closes_edited_with_new_text`
  - `seen_marks_card_and_explanation`
- [ ] **Step 2: Run them to see them fail.** Run `npm test`. Expected: FAIL.
- [ ] **Step 3: Implement.**
- [ ] **Step 4: Check it passes.** Run `npm test`. Expected: PASS.
- [ ] **Step 5: Commit.** `git commit -m "Track one outcome per underlined suggestion"`

### Task 10: Wire outcomes, verify verdicts and the quit flush

**Files:**
- Modify: `src/monitor.js`, `src/checker.js`, `src/overlay.js`, `src-tauri/src/lib.rs` (the quit flush)

**Interfaces:**
- Consumes: `createOutcomeTracker` and `identityOf` (Task 9), `report` (Task 8).
- `checker.js` gains:
  - `hasSegment(text) -> boolean`
  - `segmentAt(start) -> string | null`
  - an `onVerdicts(rejected: Array<{ segment, rule, original, replacement }>)` callback option, called from `settleFindings` for the findings the model rejected.
- `overlay.js`:
  - `applyIssue`, `ignoreIssue` and `addToDictionary` also `emitTo("main", "issue-outcome", { identity, outcome })`.
  - Opening a card emits `issue-seen` with `{ identity, explained }` for each issue shown, where `explained` is true once its explanation has rendered.
- `monitor.js`:
  - It holds the tracker only while `state.config.telemetry_extended` is true. It is created and destroyed on `config-changed`; destroying it drops open records without reporting.
  - It calls `observe` at the end of `publishOverlay` with `fieldKey = ${field.pid}:${field.window}:${field.role}`.
  - It listens to `issue-outcome`/`issue-seen` and passes `onVerdicts` → `report("verify-verdict", …)`.
- Quit:
  - The tray `"quit"` arm emits `telemetry-flush` to `main` and exits after the main window calls a new command `telemetry_flushed`, or after 500 ms.
  - `monitor.js` answers `telemetry-flush` with `tracker?.flush()` and then `invoke("telemetry_flushed")`.
  - Rust uses a `tokio::sync::oneshot` or a `Condvar` with a timeout.

- [ ] **Step 1: Write the failing test** in `src/checker.test.js`, creating the file if needed: `onVerdicts reports rejected LanguageTool findings`. It feeds `settleFindings` through the public API with one finding judged `ok:false` and expects one call with the segment and rule.
- [ ] **Step 2: Run it to see it fail.** Run `npm test`. Expected: FAIL.
- [ ] **Step 3: Implement the wiring.**
- [ ] **Step 4: Verify.**
  - Run `npm test` and `cargo test`. Expected: PASS.
  - In the dev app with extended telemetry on and a local GlitchTip: apply one suggestion, ignore one, and correct the word of a third by hand. Three `suggestion-outcome` events arrive with outcomes `applied`, `ignored` and `edited`. Then quit via the tray. The open ones arrive as `unresolved` within 500 ms.
- [ ] **Step 5: Commit.** `git commit -m "Report suggestion outcomes and rejected LanguageTool findings"`

### Task 11: Rewrite outcomes

**Files:**
- Modify: `src/rewrite-card.js`

**Interfaces:**
- Consumes: `report` (Task 8), and a flag the overlay already gets via `config-changed`/its payload. Add `telemetryExtended: boolean` to the overlay payload in `monitor.js`.
- On each end of a rewrite card session: `report("rewrite-outcome", { mode, input, context, output, outcome })`.
  - `outcome` is one of `applied` (the existing `fix-applied`/`rewrite-accepted` path), `copied` (`copy_text`), `closed` (`closeSelectionCard`/`closeRevision` without either) or `retried` (another mode chosen after an output was shown; reported for the replaced output).

- [ ] **Step 1: Factor and test.** Move the outcome decision into a pure `export function rewriteOutcome(events: string[]) -> string` and test it in `src/rewrite.test.js`. `["shown","copied","closed"]` gives `copied`, `["shown","closed"]` gives `closed`, and `["shown","applied"]` gives `applied`.
- [ ] **Step 2: Run it to see it fail.** Run `npm test`. Expected: FAIL.
- [ ] **Step 3: Implement and wire.** Report only when `telemetryExtended` is true.
- [ ] **Step 4: Check it passes.** Run `npm test`. Expected: PASS.
- [ ] **Step 5: Commit.** `git commit -m "Report how rewrite suggestions end"`

### Task 12: Settings group, consent dialog, privacy notice, tray item, erasure request

**Files:**
- Modify: `src/settings.js`:
  - the Diagnose page (~line 143),
  - form fill (~184),
  - form collect (~679–693),
  - a consent dialog.
- Modify: `src/locales/de.json`, `src/locales/en.json`, `src/styles.css` (only if the existing row styles do not cover the dialog)
- Modify: `src-tauri/src/lib.rs`:
  - the `Tray` struct and `build_tray` (a new disabled item `telemetry` after `status`),
  - a new command `request_deletion`,
  - in `.setup`: show the settings window with `?consent=1` when the effective URL is non-empty and `telemetry_asked` is false.

**Interfaces:**
- Consumes: `get_telemetry_info` (Task 3), `telemetry::deletion_request` (Task 5).
- `#[tauri::command] fn request_deletion() -> Result<(), String>`: an error (`t("telemetry.deletion.failed")`) when it was not sent.
- Form fields:
  - `telemetry_url` (text): saved as `null` while the user has not edited it and the value equals the preset's URL.
  - `telemetry_errors` and `telemetry_extended` (`role="switch"`): disabled while the URL is empty.
  - Saving the consent dialog sets `telemetry_asked: true`, and so does "Nicht jetzt".
- The tray item `telemetry` is visible only while extended is on. Its text is `t("tray.telemetry_extended")`. It is updated in `save_config`.

**Copy (de / en):**
- `telemetry.title`: "Telemetrie" / "Telemetry"
- `telemetry.url`: "Server für Fehlerberichte" / "Error report server"
- `telemetry.errors`: "Fehlerberichte senden" / "Send error reports"
- `telemetry.errors.hint`: "Abstürze und Fehler, ohne getippten Text" / "Crashes and errors, without typed text"
- `telemetry.extended`: "Erweiterte Telemetrie" / "Extended telemetry"
- `telemetry.extended.hint`: "Sendet zusätzlich geprüfte Sätze, Vorschläge und ob du sie übernommen hast – hilft, Emendo zu verbessern." / "Also sends checked sentences, suggestions and whether you accepted them – helps improve Emendo."
- `telemetry.install_id`: "Installations-ID" / "Installation ID"
- `telemetry.deletion`: "Löschung meiner Daten beantragen" / "Request deletion of my data"
- `telemetry.deletion.sent`: "Antrag gesendet. Deine Daten werden innerhalb eines Monats gelöscht." / "Request sent. Your data will be deleted within a month."
- `telemetry.deletion.failed`: "Der Antrag konnte nicht gesendet werden. Bitte später erneut versuchen." / "The request could not be sent. Please try again later."
- `telemetry.privacy`: "Datenschutzhinweis" / "Privacy notice"
- `telemetry.consent.title`: "Emendo verbessern?" / "Help improve Emendo?"
- `telemetry.consent.save`: "Speichern" / "Save"
- `telemetry.consent.later`: "Nicht jetzt" / "Not now"
- `tray.telemetry_extended`: "Erweiterte Telemetrie aktiv" / "Extended telemetry on"
- `telemetry.privacy.body`: a draft privacy notice. It names the controller `[Verantwortliche Stelle]`, the purpose per switch, the data categories (from the spec), the recipient (own server at Hetzner, Germany), retention of 30 days, withdrawal at any time in the settings, erasure and access via the button or `[Kontakt Datenschutz]`, and complaint to the supervisory authority `[Aufsichtsbehörde]`. Keep the bracketed placeholders for the data protection officer to fill in.

- [ ] **Step 1: Write the failing test** in `src/settings-model.test.js`: `telemetry url stays null until edited`. Factor this into `export function telemetryUrlToSave(edited: boolean, value: string) -> string | null` in `settings-model.js`: `false,"x"` gives `null`, `true,""` gives `""`, and `true,"https://k@h/glitchtip/1"` gives the value.
- [ ] **Step 2: Run it to see it fail.** Run `npm test`. Expected: FAIL.
- [ ] **Step 3: Implement the UI, the dialog, the tray item and the command.**
- [ ] **Step 4: Verify.**
  - Run `npm test` and `cargo test`. Expected: PASS.
  - Check `http://127.0.0.1:1420/?window=main&lang=de` and `?window=main&consent=1` in the browser mock. Extend the mock in `bridge.js` with `get_telemetry_info` and `request_deletion`. Both switches are unticked, and the switches are disabled with an empty URL.
  - In the dev app with a preset URL and a fresh config dir, the dialog appears once. After "Nicht jetzt" it does not come back on restart.
- [ ] **Step 5: Commit.** `git commit -m "Ask for telemetry consent and offer erasure in the settings"`

### Task 13: GlitchTip server under `/glitchtip` (spike, then production)

**Files:**
- Create: `scripts/telemetry/server/compose.yml`, `scripts/telemetry/server/.env.example`, `scripts/telemetry/server/spike-nginx.conf`, `scripts/telemetry/server/gitlab.rb.snippet`, `scripts/telemetry/server/README.md`

**Interfaces:**
- Produces: a DSN of the form `https://<key>@git-bw.thuenen.de/glitchtip/<project_id>`, which goes into the preset (`EMENDO_PRESET` secret and the local `src-tauri/preset/settings.json`) as `telemetry_url`. It also produces the documented answer to "can events be deleted by install ID?", which Task 14 uses.

**Files to write:**
- `compose.yml` follows the official sample: `postgres:18` with `command: -c max_locks_per_transaction=512`, `valkey/valkey:9`, `glitchtip/glitchtip:6` with `SERVER_ROLE=all_in_one`, ports `127.0.0.1:8000:8000` and volumes under `/srv/glitchtip`.
- `.env.example`:
  - `SECRET_KEY=`
  - `GLITCHTIP_DOMAIN=https://git-bw.thuenen.de`
  - `BASE_PATH=/glitchtip`
  - `GLITCHTIP_MAX_EVENT_LIFE_DAYS=30`
  - `ENABLE_USER_REGISTRATION=false` (open registration is turned off after creating the developer's account)

- [ ] **Step 1: Spike on the server, localhost only.** No `sudo` is needed: the user is in the `docker` group. Start compose plus a throwaway `nginx:alpine` on `127.0.0.1:8099` with `spike-nginx.conf` (`location ^~ /glitchtip/ { proxy_pass http://127.0.0.1:8000; }`). Try the prefix both kept and stripped. Through `ssh -L 8099:127.0.0.1:8099 gitlab`, check:
  - **UI:** `http://127.0.0.1:8099/glitchtip/` loads, login works, and creating an organisation and the project `emendo` works.
  - **Ingestion:** `sentry-cli send-event` or a `curl` envelope POST to `/glitchtip/api/<id>/envelope/` with the DSN shows up in the UI.
  - **Deletion:** find out how to delete the events of one `user.id` through the API, and write the endpoint or the absence of one into the README.

  Record which proxy variant works. If no variant serves the UI, stop and report to the developer; that is the decision point for another hosting path.
- [ ] **Step 2: Production nginx.** Write `gitlab.rb.snippet` (`nginx['custom_gitlab_server_config'] = "location ^~ /glitchtip/ { … }"`) with the variant from step 1, plus proxy headers (`Host`, `X-Forwarded-Proto`, `X-Forwarded-For`) and `client_max_body_size 20m`. The **developer** applies it with `sudo` (`/etc/gitlab/gitlab.rb`, `sudo gitlab-ctl reconfigure`). Remove the spike nginx container.
- [ ] **Step 3: Verify.** `curl -sI https://git-bw.thuenen.de/glitchtip/` → 200 or 302 to the login. `curl -sI https://git-bw.thuenen.de/` is still GitLab. Send a test event with the DSN and see it in the UI.
- [ ] **Step 4: Write `README.md`.** It covers setup, backup (`docker compose exec postgres pg_dump`), update and the deletion answer. Note the log dir from Task 1. Then commit: `git commit -m "Run GlitchTip under /glitchtip on the GitLab host"`

### Task 14: Export and deletion scripts

**Files:**
- Create: `scripts/telemetry/export.mjs`, `scripts/telemetry/delete.mjs`, `scripts/telemetry/lib.mjs`, `scripts/telemetry/lib.test.mjs`
- Modify: `package.json` `test` script to include `scripts/telemetry/*.test.mjs`

**Interfaces:**
- Environment: `GLITCHTIP_URL` (e.g. `https://git-bw.thuenen.de/glitchtip`), `GLITCHTIP_TOKEN`, `GLITCHTIP_ORG`, `GLITCHTIP_PROJECT`.
- `lib.mjs`:
  - `export function summarize(events) -> Array<{ source, category, rule, outcome, count, share }>`
  - `export function toCases(events) -> Array<{ id, text, known: [] , note }>`: in the `scripts/eval/cases.json` format, from `suggestion-outcome` events with outcome `ignored` or `edited`. `id` is `telemetry/<outcome>/<n>`, `text` is the segment, `known` is empty, and `note` is `"<original> → <replacement> (<category>, <source>)"` for review by hand.
- `export.mjs [--summary] [--cases out.json]`: pages through the project's events and writes `events.jsonl`.
- `delete.mjs --install <id>`: deletes with the method found in Task 13, or prints the fallback ("events expire after 30 days; no API deletion available") and exits with code 2.

- [ ] **Step 1: Write the failing tests:**
  - `summarize counts outcomes per source and category`: 3 events (2 `ignored` llm/style, 1 `applied` llm/style) → one row with `share` 0.67 for `ignored`.
  - `toCases keeps ignored and edited only`
- [ ] **Step 2: Run them to see them fail.** Run `npm test`. Expected: FAIL.
- [ ] **Step 3: Implement.**
- [ ] **Step 4: Verify.** Run `npm test` (expected: PASS). Against the server from Task 13, `node scripts/telemetry/export.mjs --summary` prints the test events.
- [ ] **Step 5: Commit.** `git commit -m "Export telemetry for analysis and delete it per install"`

### Task 15: End-to-end check

**Files:** none new. Fix whatever this turns up in the task that owns the code.

- [ ] **Step 1: Prepare.** Build the dev app with `src-tauri/preset/settings.json` containing the production DSN, and start it with a fresh config dir (move `~/Library/Application Support/org.emendo.app.dev` aside). The consent dialog appears with nothing ticked.
- [ ] **Step 2: Errors only.** Tick only "Fehlerberichte senden".
  - Trigger a model failure: point the URL at port 9. One `model-request` event arrives.
  - Trigger a JS error: run `window.__devThrow` from devtools, or add a temporary button. One `webview-error` event arrives.
  - Run `kill -9` and restart. One `unexpected-exit` event arrives with breadcrumbs.
  - Type the sentence `Das Ergebniss des Geheimprojekts war gut.` and let it be checked. In GlitchTip's raw JSON of every event, search for `Geheimprojekt`: no match.
- [ ] **Step 3: Extended on.** Apply, ignore and hand-edit one suggestion each, use the rewrite card once, then quit via the tray. The `suggestion-outcome` events (`applied`, `ignored`, `edited`, `unresolved`) and one `rewrite-outcome` arrive, and the tray shows "Erweiterte Telemetrie aktiv" while it is on.
- [ ] **Step 4: Withdraw and erase.** Untick both boxes and trigger the model failure again: nothing arrives. Press "Löschung meiner Daten beantragen": a `deletion-request` arrives. Run `delete.mjs --install <id>`: the events are gone, or the fallback message is printed.
- [ ] **Step 5: Run all tests.** Run `npm test`, `cargo test` and `npm run build`. Expected: all PASS.
- [ ] **Step 6: Commit** any fixes, then report the results to the developer.
