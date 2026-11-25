# "Ist falsch" Feedback Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** A suggestion card gets an "Ist falsch" button. One click hides the suggestion for good and stores the case. The person can optionally give a reason and send the case. Later checks get the person's recent cases as counter-examples.

**Architecture:**
- **Storage:** Cases are stored per person in `AppConfig.wrong_suggestions`, like the dictionary, and are changed only through dedicated Tauri commands, the way shortcuts are. `save_config` keeps them.
- **Filtering:** The main window's checker hides stored cases by a sentence key that does not depend on the prompt fingerprint.
- **Counter-examples:** Rust adds the recent cases to the check message and the LanguageTool verify message, outside the fingerprint.
- **Telemetry:** The outcome tracker holds the record until the feedback panel closes, then reports the outcome `wrong` with its reason. An explicit report goes out as its own event class, which needs only a telemetry URL.

**Tech Stack:** Vanilla JS (ES modules, `node --test`), Rust/Tauri 2 (`cargo test`), sentry crate to GlitchTip, LanguageTool HTTP API.

**Spec:** `docs/superpowers/specs/2026-11-25-wrong-suggestion-feedback-design.md`

## Global Constraints

- **UI copy (de):**
  - Buttons: "Ist falsch", "Rückgängig"
  - Panel status: "Gemerkt – kommt hier nicht wieder", heading "Warum? (optional)"
  - Reasons: "War bereits richtig", "Korrektur macht's falsch", "Passt nicht zu meinem Stil"
  - Example checkbox: "Beispiel an die Entwicklung senden", preview buttons "Abbrechen" and "Senden"
  - Settings group: "Als falsch markiert", "Alle löschen"
  - Rule offer: "Regel {rule} wurde {count}× als falsch markiert – ausschalten?", and when off: "Regel {rule} ist aus"
- **Reason values:** `already_correct`, `makes_it_wrong`, `style`. A reason is optional (`null`).
- **New outcome:** `wrong`. "Ignorieren" stays `ignored` and keeps its in-memory behaviour.
- **Counter-examples:** at most 10, newest first, one per distinct `original → replacement` pair. Only when `learn_from_wrong` is on. They are not part of `prompt_fingerprint`.
- **Stored cases:** at most 200 (`WRONG_LIMIT`), oldest dropped. Marking the same case again (same sentence, span, replacement) updates it in place.
- **No automatic generalisation:** No rule is turned off and no pair is suppressed without the user's click. A rule is offered for turning off from 3 entries in distinct sentences. It is never offered for spelling findings (`spelling: true`).
- **The checkbox:** "Beispiel an die Entwicklung senden" is shown only when extended telemetry is off **and** an effective telemetry URL is set. Nothing is sent before "Senden".
- **Preset:** `wrong_suggestions` and `disabled_rules` are personal. `parse_preset` clears them, like `dictionary`.
- **The switch:** `learn_from_wrong` defaults to `cfg!(debug_assertions)`. The preset may set it.

## Review Focus

1. **Marking twice, or picking a reason after the click.** The same case is updated, never stored twice, and the newer reason wins. Tests: Task 1 `wrongKeyOf_is_stable` and Task 2 `upsert_wrong_replaces_same_case`.
2. **The same sentence in another paragraph or document.** It stays hidden, because the key is built from the sentence, not the paragraph. A changed sentence may show the suggestion again. Test: Task 1 `wrongKeyOf_same_sentence_other_paragraph`.
3. **The card closes or the app quits while the panel is open.** The outcome goes out exactly once as `wrong`, with the reason chosen so far, never as `unresolved`, `edited` or `rechecked`. Tests: Task 6 `held_record_is_not_closed_by_observe` and `flush_reports_held_record_as_wrong`.
4. **No telemetry URL.** The checkbox is hidden even with extended telemetry off, and Rust drops a report without a URL. Tests: Task 1 `canOfferExample` and Task 7 `user_report_needs_only_the_url`.
5. **Saving the settings while a card adds a case.** The case is not lost, because `save_config` keeps the stored list. Test: Task 2 `keep_personal_lists_keeps_current_marks`.

---

### Task 1: Pure helpers for wrong cases (`src/wrong.js`)

**Files:**
- Create: `src/wrong.js`, `src/wrong.test.js`

**Interfaces:**
- Consumes: `anchor(text, issue)` from `src/sentence-verdicts.js`, `hash(text)` from `src/segments.js`
- Produces:
  - `REASONS: readonly ["already_correct", "makes_it_wrong", "style"]`
  - `wrongEntry(viewIssue, nowIso: string) -> WrongSuggestion`. The fields are `{ sentence, start, end, original, replacement, reason: null, category, source: "llm"|"lt", rule, spelling, at }`, with `start`/`end` relative to `sentence`. `source` maps `"languagetool"` to `"lt"`, as in `outcomeIssue`.
  - `wrongKey({ sentence, start, end, replacement }) -> string`, built as `${hash(sentence)}:${sentence.length}:${start}:${end}:${replacement}`
  - `wrongKeyOf(segmentText, { start, end, replacement }) -> string`, which is `wrongKey` of `anchor(...)`
  - `canOfferExample({ url, extended }) -> boolean`
  - `exampleReport(viewIssue, reason) -> { segment, original, replacement, reason, category, source, rule }`
  - `ruleOffers(entries, disabledRules: string[]) -> Array<{ rule, count }>`

- [ ] **Step 1: Write the failing tests** in `src/wrong.test.js` (node:test, style of `outcomes.test.js`):
  - `wrongEntry_cuts_the_sentence`: segment `"Hallo Vera,\nwir sehen uns. Bis dann."`, issue `{start: 12, end: 15, replacement: "Wir", source: "llm", category: "correctness"}`. Expect `sentence === "Hallo Vera,\nwir sehen uns."` (whatever `splitSentences` gives; assert `entry.sentence.slice(entry.start, entry.end) === "wir"`), `original === "wir"` and `reason === null`.
  - `wrongKeyOf_is_stable`: the same segment and issue give the same key twice. A different replacement gives a different key.
  - `wrongKeyOf_same_sentence_other_paragraph`: `"Erster Satz. Das passt so."` and `"Anderer Anfang. Das passt so."`, each with the issue on "passt" (offsets in each), give equal keys.
  - `canOfferExample`:
    - `{url: "https://k@h/1", extended: false}` gives `true`
    - `{url: "", extended: false}` gives `false`
    - `{url: "  ", extended: false}` gives `false`
    - `{url: "https://k@h/1", extended: true}` gives `false`
  - `ruleOffers_counts_distinct_sentences_and_skips_spelling`:
    - Three `lt` entries with rule `COMMA_RULE` in three sentences give `[{rule: "COMMA_RULE", count: 3}]`.
    - The same with one sentence repeated gives `[]`.
    - Three entries with `spelling: true` and rule `GERMAN_SPELLER_RULE` give `[]`.
    - A rule listed in `disabledRules` gives `[]`.
  - `exampleReport_has_only_the_report_fields`: `Object.keys(...).sort()` equals `["category","original","reason","replacement","rule","segment","source"]`.
- [ ] **Step 2: Run** `node --test src/wrong.test.js`. Expected: FAIL (module not found).
- [ ] **Step 3: Implement** `src/wrong.js` with the signatures above.
- [ ] **Step 4: Run** `node --test src/wrong.test.js`. Expected: PASS.
- [ ] **Step 5: Commit** `feat: helpers for suggestions marked as wrong`

### Task 2: Storing cases in the config (Rust)

**Files:**
- Modify: `src-tauri/src/lib.rs`: `AppConfig` (~l.133), `Default` (~l.462), `parse_preset` (~l.1292), `save_config` (~l.1366), the command list (~l.3964), tests module
- Modify: `src/bridge.js`: mocks for the new commands, and `wrong_suggestions: []`, `disabled_rules: []`, `learn_from_wrong: true` in `get_config`

**Interfaces:**
- Produces:
  - `pub struct WrongSuggestion { sentence: String, start: usize, end: usize, original: String, replacement: String, reason: Option<String>, category: Option<String>, source: String, rule: Option<String>, spelling: bool, at: String }` (serde, all `#[serde(default)]` except the text fields)
  - `AppConfig` fields:
    - `#[serde(default)] wrong_suggestions: Vec<WrongSuggestion>`
    - `#[serde(default)] disabled_rules: Vec<String>`
    - `#[serde(default = "default_learn_from_wrong")] learn_from_wrong: bool`, where `default_learn_from_wrong()` returns `cfg!(debug_assertions)`
  - `const WRONG_LIMIT: usize = 200`
  - `fn upsert_wrong(list: &mut Vec<WrongSuggestion>, entry: WrongSuggestion)`. Same `(sentence, start, end, replacement)` replaces in place and moves to the end (newest). An unknown `reason` becomes `None`. Oldest entries are dropped beyond `WRONG_LIMIT`.
  - `fn keep_personal_lists(form: &mut AppConfig, current: &AppConfig)`, which copies `wrong_suggestions`, `disabled_rules` and `shortcuts` from `current`
  - Tauri commands, each writing the config and emitting `config-changed` to `"main"` like `add_to_dictionary`:
    - `mark_wrong(entry: WrongSuggestion)`
    - `unmark_wrong(sentence: String, start: usize, end: usize, replacement: String)`
    - `clear_wrong()`
    - `set_rule_disabled(rule: String, disabled: bool)`

- [ ] **Step 1: Write the failing tests** in the `lib.rs` tests module:
  - `upsert_wrong_replaces_same_case`: insert A (reason None), then A with `Some("style")`. Expect length 1 and reason `Some("style")`.
  - `upsert_wrong_drops_unknown_reason`: `Some("whatever")` is stored as `None`.
  - `upsert_wrong_caps_the_list`: 201 distinct inserts give length 200, and the first is gone.
  - `keep_personal_lists_keeps_current_marks`: a form with an empty list and a current config with one case. Afterwards the form has the one case.
  - Extend the existing preset test (~l.4284): a preset JSON with `wrong_suggestions` and `disabled_rules` parses to empty lists.
- [ ] **Step 2: Run** `cargo test --manifest-path src-tauri/Cargo.toml wrong`. Expected: FAIL (does not compile).
- [ ] **Step 3: Implement** the struct, fields, helpers and commands. In `save_config`, replace the shortcuts line with `keep_personal_lists(&mut config, &state.config.lock()...)`. Register the four commands.
- [ ] **Step 4: Run** `cargo test --manifest-path src-tauri/Cargo.toml`. Expected: PASS, with all existing tests green.
- [ ] **Step 5: Commit** `feat: store suggestions marked as wrong per person`

### Task 3: Counter-examples in the model's messages (Rust)

**Files:**
- Modify: `src-tauri/src/lib.rs`: `system_prompt` (~l.409), `check_message` (~l.2222), `check_text` (~l.2313), `VERIFY_PROMPT` / `verify_message` / `verify_findings` (~l.2874–2940), tests (`check_message_lists_known_issues_before_the_text` ~l.4538, `verify_message_numbers_the_findings` ~l.4564)
- Modify: `src-tauri/src/eval.rs` (call site of `check_message`)

**Interfaces:**
- Consumes: `WrongSuggestion`, `AppConfig.learn_from_wrong` (Task 2)
- Produces:
  - `fn counter_examples(config: &AppConfig) -> Vec<WrongSuggestion>`. It is empty when `!learn_from_wrong`, and otherwise newest first, unique by `(original, replacement)`, at most 10.
  - `fn counter_example_block(cases: &[WrongSuggestion]) -> String`. It is empty for no cases, and otherwise ends in `"\n\n"`.
  - `check_message(text, known, wrong: &[WrongSuggestion], before, after) -> String`
  - `verify_message(text, findings, wrong: &[WrongSuggestion]) -> String`

The block's exact copy (reason phrases: `already_correct` gives "the text was already correct", `makes_it_wrong` gives "the correction made it wrong", `style` gives "does not fit the user's style"; the sentence is cut to 200 chars):

```
The user marked these earlier suggestions as wrong. Do not make suggestions of the same kind:
1. In "Hallo Vera, wir sehen uns.": "wir" -> "Wir" (the text was already correct)
```

`system_prompt` gets one sentence after the spell-checker sentence: `The message may also list suggestions the user marked as wrong earlier: do not make suggestions of the same kind.` `VERIFY_PROMPT` gets: `Findings of the same kind as suggestions the user marked as wrong are not real errors.`

- [ ] **Step 1: Write the failing tests:**
  - `check_message_puts_counter_examples_first`: one case and one known issue. The message starts with "The user marked these earlier suggestions", contains `"wir" -> "Wir" (the text was already correct)`, has the block before "Already reported" and ends with `"Text:\nEin Satz."`.
  - `check_message_with_only_counter_examples_is_not_bare`: no known issues and no context, but one case. The message contains `"Text:\n"`.
  - Update the existing `check_message_lists_known_issues_before_the_text` to pass `&[]` (it must still equal the bare text).
  - `counter_examples_respects_switch_order_and_limit`:
    - `learn_from_wrong: false` gives empty.
    - 12 cases with distinct pairs give 10, newest (`at`) first.
    - Two cases with the same pair give 1.
  - `verify_message_lists_counter_examples`: one case puts the block before "Text:".
- [ ] **Step 2: Run** `cargo test --manifest-path src-tauri/Cargo.toml message`. Expected: FAIL.
- [ ] **Step 3: Implement.**
  - `check_text` and `verify_findings` pass `&counter_examples(&config)`.
  - `eval.rs` passes the cases read from `EMENDO_EVAL_WRONG` (a JSON array of `WrongSuggestion`, a path, empty when unset). The `learn_from_wrong` switch does not apply there.
  - Do **not** add the cases to `prompt_fingerprint_of`. The new system-prompt sentence changes the fingerprint once, which is intended.
- [ ] **Step 4: Run** `cargo test --manifest-path src-tauri/Cargo.toml`. Expected: PASS.
- [ ] **Step 5: Commit** `feat: show the model suggestions the user marked as wrong`

### Task 4: LanguageTool rules turned off by hand (Rust)

**Files:**
- Modify: `src-tauri/src/lib.rs`: `languagetool_request` (~l.2638), `languagetool_fingerprint_of` (~l.2695), tests

**Interfaces:**
- Consumes: `AppConfig.disabled_rules` (Task 2)
- Produces: `fn languagetool_form(config: &AppConfig, text: &str) -> Vec<(&'static str, String)>`, the form `languagetool_request` sends

- [ ] **Step 1: Write the failing tests:**
  - `languagetool_form_disables_rules`: `disabled_rules = ["A", "B"]` gives a `("disabledRules", "A,B")` pair. With an empty list there is no such pair.
  - `languagetool_fingerprint_covers_disabled_rules`: the fingerprint differs with and without `["A"]` (LanguageTool enabled with a URL).
- [ ] **Step 2: Run** `cargo test --manifest-path src-tauri/Cargo.toml languagetool_`. Expected: FAIL.
- [ ] **Step 3: Implement.** The fingerprint source gets the sorted, comma-joined rule list. A change re-checks with LanguageTool through the existing `setLanguageToolFingerprint` path.
- [ ] **Step 4: Run** `cargo test --manifest-path src-tauri/Cargo.toml`. Expected: PASS.
- [ ] **Step 5: Commit** `feat: turn off LanguageTool rules the user chose`

### Task 5: The checker hides stored cases

**Files:**
- Modify: `src/checker.js`: next to `ignored` (~l.117), `view()` (~l.672) and the returned API (~l.547)
- Modify: `src/monitor.js`: startup (~l.382, next to `setDictionary`) and the `config-changed` listener (~l.350)

**Interfaces:**
- Consumes: `wrongKeyOf` (Task 1), `config.wrong_suggestions` (Task 2)
- Produces: `checker.setWrong(entries: WrongSuggestion[])`, which replaces the set of keys (`wrongKey(entry)`) and calls `onChange()`

- [ ] **Step 1: Implement** `setWrong`. In `view()`, skip an issue when `wrongKeys.has(wrongKeyOf(segment.text, issue))`, next to the `ignored` check. In `monitor.js`, call `checker.setWrong(state.config.wrong_suggestions || [])` on start and on `config-changed`, and take `wrong_suggestions` and `disabled_rules` into `state.config` there. There is no checker unit test (the checker needs the bridge); the key is covered by Task 1.
- [ ] **Step 2: Run** `npm test`. Expected: PASS.
- [ ] **Step 3: Commit** `feat: hide suggestions marked as wrong across restarts`

### Task 6: The outcome tracker holds a record until the reason is in

**Files:**
- Modify: `src/outcomes.js` (`close`, `observe`, `resolve`, `flush`), `src/outcomes.test.js`
- Modify: `src/monitor.js`: listeners `issue-holding` and `issue-released`, and `issue-outcome` passes `payload.extra`

**Interfaces:**
- Produces:
  - `tracker.hold(identity, { reason = null } = {})`: the record is skipped by `observe`. Calling it again updates the reason (the latest call wins).
  - `tracker.release(identity)`: undoes `hold`.
  - `tracker.resolve(identity, outcome, extra = {})`: `extra` (e.g. `{ reason }`) is merged into the reported data.
  - `flush()` reports a held record as `wrong`, with its held `reason`.
  - Main-window events: `issue-holding {identity, reason}`, `issue-released {identity}`, `issue-outcome {identity, outcome, extra}`

- [ ] **Step 1: Write the failing tests** in `src/outcomes.test.js`:
  - `held_record_is_not_closed_by_observe`: open, `hold`, then `observe` without the issue gives no report.
  - `resolve_wrong_carries_the_reason`: `hold` then `resolve(id, "wrong", { reason: "style" })` gives one report with `outcome === "wrong"` and `reason === "style"`.
  - `flush_reports_held_record_as_wrong`: `hold(id, { reason: "already_correct" })` then `flush()` gives `outcome === "wrong"` and `reason === "already_correct"`.
  - `release_lets_observe_close_again`: `hold`, `release`, then `observe` without the issue gives `rechecked`.
- [ ] **Step 2: Run** `node --test src/outcomes.test.js`. Expected: FAIL.
- [ ] **Step 3: Implement**, and wire the three listeners in `monitor.js` with `state.outcomeTracker?.` (the tracker exists only with extended telemetry on).
- [ ] **Step 4: Run** `npm test`. Expected: PASS.
- [ ] **Step 5: Commit** `feat: report wrong suggestions with their reason`

### Task 7: The explicit report bypasses only the extended switch (Rust)

**Files:**
- Modify: `src-tauri/src/telemetry/filter.rs` (`EventClass`, `allowed`, the table test ~l.150)
- Modify: `src-tauri/src/telemetry/client.rs` (`gate_and_scrub` ~l.153, a new `pub fn user_report`, tests)
- Modify: `src-tauri/src/lib.rs` (`report_event` ~l.2142)

**Interfaces:**
- Produces:
  - `EventClass::UserReport`: allowed iff the URL is set. `gate_and_scrub` applies the rate limit (10 per kind per hour) to it as it does to `Error`.
  - `pub fn user_report(kind: &str, data: serde_json::Value)`: like `extended`, but tagged `kind` and classed `UserReport`.
  - `report_event("wrong-suggestion-report", data)`: keeps only the keys `segment, original, replacement, reason, category, source, rule`, with string or null values and `segment` cut to 2000 chars. Anything else is dropped, and a non-object is logged and dropped.

- [ ] **Step 1: Write the failing tests:**
  - `filter.rs` table: `UserReport` is allowed with the URL set for every combination of switches, and not allowed with an empty URL.
  - `client.rs`, `user_report_needs_only_the_url`: with consent `{url set, errors false, extended false}`, `user_report(...)` reaches the wire. With an empty URL it does not.
  - `lib.rs`, `report_event_keeps_only_report_fields`: data with an extra `"secret"` key and a numeric `reason`. The captured event has no `secret` and `reason` is null. Use the capture helper the existing `report_event_extended_kind_passes_the_data_through` test uses (client.rs ~l.885).
- [ ] **Step 2: Run** `cargo test --manifest-path src-tauri/Cargo.toml report`. Expected: FAIL.
- [ ] **Step 3: Implement.** In `gate_and_scrub`, the `kind` tag `"wrong-suggestion-report"` maps to `UserReport` before the Info-level check.
- [ ] **Step 4: Run** `cargo test --manifest-path src-tauri/Cargo.toml`. Expected: PASS, with the existing consent tests green.
- [ ] **Step 5: Commit** `feat: send one example the user chose to send`

### Task 8: The card: "Ist falsch", the feedback panel, undo and send

**Files:**
- Modify: `src/overlay.js` (click handler ~l.62, `renderOverlayState` ~l.258, new `markWrong` / `closeFeedback` / `undoWrong` / `sendExample` next to `ignoreIssue` ~l.230)
- Modify: `src/styles.css` (after `.ignore, .add-word` ~l.267)
- Modify: `src/locales/de.json`, `src/locales/en.json` (`overlay.wrong`, `overlay.wrong.done`, `overlay.undo`, `overlay.wrong.why`, `overlay.reason.already_correct`, `overlay.reason.makes_it_wrong`, `overlay.reason.style`, `overlay.example.send`, `overlay.example.preview`, `overlay.example.cancel`, `overlay.example.submit`)

**Interfaces:**
- Consumes: Task 1 (`wrongEntry`, `canOfferExample`, `exampleReport`, `REASONS`), Task 2 commands (`mark_wrong`, `unmark_wrong`), Task 6 events, `report` from `src/telemetry.js` with kind `wrong-suggestion-report`, the commands `get_telemetry_info` (`.url`) and `get_config` (`.telemetry_extended`)
- Produces: `overlay.feedback = { issue, entry, reason: null|string, offer: boolean, previewing: boolean, sent: boolean } | null`

Behaviour (the spec's "The card"; mock-up `.superpowers/brainstorm/*/content/feedback-card-v2.html`):
- **"Ist falsch"** (`button.wrong`, between Ignorieren and Zum Wörterbuch):
  - removes the issue from `state.overlay.issues`
  - sets `holdOpen`
  - `invoke("mark_wrong", { entry })`
  - emits `issue-holding`
  - sets `overlay.feedback`, with `offer` from `canOfferExample` (both invokes awaited; on failure `offer = false`)
  - renders the panel in place of the suggestion. The card must not collapse because the anchored issue vanished while `overlay.feedback` is set.
- **A reason chip:**
  - toggles `feedback.reason`
  - re-sends `mark_wrong` with the reason
  - emits `issue-holding` with the reason
- **"Rückgängig":**
  - `unmark_wrong`
  - emits `issue-released`
  - puts the issue back and clears `feedback`
- **✕, card hide, or another suggestion anchored:** `closeFeedback()` emits `issue-outcome {identity, outcome: "wrong", extra: {reason}}` once and clears `feedback`.
- **The checkbox (only when `offer`):** sets `previewing`, which shows `exampleReport` as text (paragraph with the span in `<mark>`, the suggestion, the reason).
  - "Senden" calls `report("wrong-suggestion-report", exampleReport(...))`, then sets `sent` and shows "Gesendet".
  - "Abbrechen" unticks it.
- **The mock bridge** (`src/bridge.js`): `get_telemetry_info` already honours `?consent=1`.

- [ ] **Step 1: Implement** the button, the panel, the handlers, the CSS (reuse the variables of `.suggestion-actions` and the chip look of the mock-up) and the locale keys.
- [ ] **Step 2: Run** `npm test`. Expected: PASS.
- [ ] **Step 3: Verify in the browser mock.**
  - Start the Vite dev server via `preview_start` and open the overlay mock with a suggestion, using `?consent=1`.
  - Click "Ist falsch". The panel shows the three chips and the checkbox.
  - Tick the checkbox. The preview shows the paragraph with the marked span.
  - Click "Rückgängig". The suggestion is back.
  - Without `?consent=1` there is no checkbox.
  - Take a screenshot.
- [ ] **Step 4: Commit** `feat: mark a suggestion as wrong on the card`

### Task 9: Settings group "Als falsch markiert" and the privacy text

**Files:**
- Modify: `src/settings.js` (markup after the dictionary group ~l.135, a new `renderWrongSuggestions()` next to `renderExcludedApps` ~l.794, a click handler like `.remove-excluded` ~l.242, calls where `renderDictionary` is called)
- Modify: `src/monitor.js` (`config-changed`: call `renderWrongSuggestions()`)
- Modify: `src/locales/de.json`, `src/locales/en.json` (`wrong.legend`, `wrong.hint`, `wrong.none`, `wrong.remove`, `wrong.clear`, `wrong.rule_offer`, `wrong.rule_off`, `wrong.rule_disable`, `wrong.rule_enable`, and one added sentence in `telemetry.privacy.body`)

**Interfaces:**
- Consumes: `ruleOffers` (Task 1), the commands `unmark_wrong`, `clear_wrong`, `set_rule_disabled` (Task 2)
- Produces: `export function renderWrongSuggestions()`

Rows:
- per entry: `original → replacement`, the reason label, the first 60 chars of the sentence, the date (`at`), and a remove button
- per `ruleOffers(...)` row: "Regel {rule} wurde {count}× als falsch markiert – ausschalten?" with a "Ausschalten" button
- per `disabled_rules` entry: "Regel {rule} ist aus" with "Wieder einschalten"
- "Alle löschen" when the list is not empty

Privacy sentence (de): `Ein einzelnes Beispiel, das du beim Markieren einer Korrektur als falsch ausdrücklich sendest (Absatz, Vorschlag und Grund), geht auch ohne erweiterte Telemetrie an denselben Server.` Add the same in English.

- [ ] **Step 1: Implement** the markup, the render function, the handlers and the locale keys.
- [ ] **Step 2: Run** `npm test`. Expected: PASS.
- [ ] **Step 3: Verify in the browser mock.** Open the settings page with mock config entries (add two `wrong_suggestions` and three `lt` entries of one rule to the `get_config` mock). The list shows, the rule offer shows, and remove and "Alle löschen" call the commands (check with `read_console_messages` or the mock). Take a screenshot.
- [ ] **Step 4: Commit** `feat: list and remove what Emendo learned in the settings`

### Task 10: Export wrong cases and reports for the eval

**Files:**
- Modify: `scripts/telemetry/lib.mjs` (`toCases` ~l.66), `scripts/telemetry/lib.test.mjs`

**Interfaces:**
- Produces: `toCases` also yields:
  - `telemetry/wrong/<n>` for `suggestion-outcome` with outcome `wrong`
  - `telemetry/report/<n>` for `wrong-suggestion-report` events (text from `segment`)
  - The note of both adds the reason when set: `… (category, source; reason)`.

- [ ] **Step 1: Write the failing test** `toCases keeps wrong outcomes and reports`: one `wrong` outcome with reason `style` and one report event give two cases with those ids, and the note contains `style`. The existing `toCases keeps ignored and edited only` is renamed and extended accordingly.
- [ ] **Step 2: Run** `node --test scripts/telemetry/lib.test.mjs`. Expected: FAIL.
- [ ] **Step 3: Implement.**
- [ ] **Step 4: Run** `npm test`. Expected: PASS.
- [ ] **Step 5: Commit** `feat: export wrong suggestions as eval cases`

### Task 11: Eval gate for the counter-examples

**Files:**
- Create: `scripts/eval/wrong-examples.json`: 5 `WrongSuggestion` objects, including `{"sentence": "Hallo Vera,\nwir sehen uns morgen.", "original": "wir", "replacement": "Wir", "reason": "already_correct", …}`, one "makes_it_wrong" (a comma moved into a correct sentence) and one "style" (a word replaced by a synonym)
- Modify: `scripts/eval/README.md`: how to run the gate

**Interfaces:**
- Consumes: `EMENDO_EVAL_WRONG` (Task 3)

- [ ] **Step 1: Write** `wrong-examples.json` and the README section.
- [ ] **Step 2: Run the eval twice** on the Falko cases and on `cases.json`, without and with `EMENDO_EVAL_WRONG=scripts/eval/wrong-examples.json`. Use the same `EMENDO_EVAL_TODAY` and `EMENDO_EVAL_RUNS=5`. Then run `node scripts/eval/falko.mjs score …` and `node scripts/eval/summary.mjs …`. This needs the model server, so run it in the background and note the result.
- [ ] **Step 3: Judge.**
  - **Pass:** Falko recall drops by at most 2 percentage points, and no expected (non-`!`) check in `summary.mjs` is hit in fewer runs than before.
  - **Record** the numbers in the README.
  - **Fail:** `learn_from_wrong` stays off in the preset, and the plan is still complete.
- [ ] **Step 4: Commit** `eval: gate for counter-examples`
