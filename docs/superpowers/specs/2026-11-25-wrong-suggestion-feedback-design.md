# "Ist falsch": telling Emendo a suggestion is wrong

**Status:** design, awaiting approval
**Date:** 2026-11-25

## Why

Emendo still makes suggestions that are wrong, and today a user can only "Ignorieren" them: the suggestion disappears until the app quits (the `ignored` set in `src/checker.js` is in memory only), nothing is learned, and the developer only sees `outcome: "ignored"`, which mixes "right, but not here" with "wrong".

The wrong suggestions seen so far:

1. In longer paragraphs and e-mails, the model capitalizes the sentence after a salutation ("Hallo Vera, wir …" → "Wir"), although the system prompt says not to.
2. The model suggests changes to sentences that are already fine.
3. After a suggestion was applied, the model sometimes suggests something new for the same sentence.

The user wants it to be **very easy to say "this correction is wrong"**, and optionally why, so that (a) Emendo stops making that kind of suggestion for this person, and (b) the developer learns which suggestions are wrong across the board and can improve prompts, presets and the eval.

## Goals

- One click on the card marks a suggestion as wrong, hides it and remembers it, across restarts.
- An optional reason, from three fixed choices, with no typing.
- Emendo learns beyond the exact sentence: the person's recent "wrong" cases are shown to the model as counter-examples on every check and on the model's second look at LanguageTool findings.
- The developer gets the case: with extended telemetry on, automatically in the outcome event; with it off, only when the user explicitly sends one example after seeing exactly what is sent.
- The person can see and delete what Emendo has learned.

## Non-goals

- Free-text reasons.
- Rules in the system prompt derived from the feedback (organisation-wide or personal). The developer decides later, from the collected data, whether to change the default prompt or the preset.
- Fixing case 1 (capitalization after a salutation) and case 3 (new suggestions after an applied fix) as bugs. They are real and should be fixed for everyone, but separately; see "Related work".
- Sharing learned cases between people or syncing them.
- Changing what "Ignorieren" does.

## Anti-goals: a failure even if it works

- **Marking as wrong takes more than one click** when the user does not want to say more.
- **Typed text leaves the machine without the user seeing it** while extended telemetry is off. The "send example" path is a deliberate, narrow exception to the telemetry design's anti-goal ("any typed text leaving the machine while extended telemetry is off"): it sends one case, shown in full first, on an explicit click, and nothing else.
- **Emendo goes quiet on real errors** because the counter-examples make the model too cautious. This must be measurable in the eval before it ships to colleagues.
- **A learned pattern hides real errors everywhere** (e.g. "wir → Wir" suppressed at genuine sentence starts, every "das → dass" hidden after two harmless marks, or spell checking turned off because two names were marked). This is why nothing is generalised automatically without the model.
- **Every new mark invalidates the whole result cache.**

## Constraints from the code today

- The card (`src/overlay.js`, `renderOverlayState`) has an action row: "Ignorieren" and, for spelling findings, "Zum Wörterbuch hinzufügen". `ignoreIssue` closes the outcome record and emits `issue-ignored` to the main window's checker.
- The dictionary is the model for per-person learned data: stored in `settings.json` (`AppConfig.dictionary`), not taken from a preset (`parse_preset` clears it), editable in the settings, filtered without the model (`checker.js`, `setDictionary`).
- The result cache is keyed by `prompt_fingerprint` (server, model, prompts) plus the segment text. Anything in the system prompt changes the fingerprint and drops all cached results.
- `suggestion-outcome` already carries the segment text, context, original, replacement, category, source, rule and verdict (`src/outcomes.js`, `close`). With extended telemetry on, the case is therefore already sent; only the reason is missing.
- Extended telemetry's consent text already covers "die Vorschläge, ob du sie übernommen, ignoriert oder selbst geändert hast". Error reports alone promise "ohne getippten Text".
- LanguageTool findings are already re-judged by the model (`verify_findings`, `VERIFY_PROMPT`).

## Approaches considered

1. **Fixed patterns only.** Persist the exact case; turn off a LanguageTool rule after repeated marks; suppress repeated identical pairs. Reliable, free, cache-friendly, but does nothing for "the sentence was already fine", since those sentences differ every time.
2. **Fixed patterns plus counter-examples in the check request** *(chosen)*. As 1, and every check also gets the person's most recent "wrong" cases as examples of suggestions not to make. The model generalises from them, including its general over-eagerness, which is the most common complaint. The examples go into the user message, not the system prompt, so a new mark does not invalidate the cache. Costs some tokens per check and risks a too-cautious model, which the eval has to measure.
3. **Fixed patterns plus a second look at similar findings.** Before a finding is shown, ask the model whether it is the same kind as a stored case. Leaves the check untouched and only costs when a similar case exists, but needs a notion of "similar", which is hard to pin down for "the sentence was already fine".

The user picked 2 because the worst case, suggestions for sentences that are fine, is model over-eagerness, which examples address and fixed patterns do not.

The design review then showed that the automatic fixed patterns of 1 and 2 hide real errors: LanguageTool reports every unknown word under one rule (`GERMAN_SPELLER_RULE`), so "turn a rule off after two marks" can switch off spell checking, and broad rules (sentence-start capitals, commas) have the same problem; "suppress an identical pair after two marks" hides context-dependent errors such as "das → dass", "seid → seit" or "Sie → du". The user decided to **drop both automatic patterns**: only the exact marked case is filtered without the model, everything else is learned through the counter-examples, and a LanguageTool rule is turned off only by hand in the settings.

## Design

### The card

The action row gets a second button next to "Ignorieren":

```
● Korrektheit · KI
wir → [Wir]
Ignorieren   Ist falsch   Zum Wörterbuch hinzufügen
```

"Ist falsch" immediately hides the suggestion, stores the case and replaces the suggestion in the card with a small feedback panel; the card stays open while it is shown (as `holdOpen` does today):

```
Gemerkt – kommt hier nicht wieder          Rückgängig
┌──────────────────────────────────────────────────┐
│ Warum? (optional)                              ✕ │
│ (War bereits richtig) (Korrektur macht's falsch) │
│ (Passt nicht zu meinem Stil)                     │
│ ☐ Beispiel an die Entwicklung senden             │  ← only when extended telemetry is off
└──────────────────────────────────────────────────┘
```

- Reasons are single-choice chips; choosing one again unselects it. Telemetry values: `already_correct`, `makes_it_wrong`, `style`.
- "Rückgängig" removes the stored case and shows the suggestion again.
- The panel closes with ✕, when the card closes, or when the user moves on to another suggestion. Doing nothing after the click is complete feedback without a reason.
- **"Beispiel an die Entwicklung senden"** is shown only when extended telemetry is off **and** a telemetry server is configured. Ticking it expands a preview of exactly what will be sent (the paragraph with the span marked, the suggestion, the reason) with "Abbrechen" and "Senden". Nothing is sent before "Senden". With extended telemetry on, the checkbox is not shown: the case goes out in the outcome event anyway.

Mock-ups: `.superpowers/brainstorm/*/content/feedback-card-v2.html`.

### What is stored

A new per-person list in `AppConfig`, next to `dictionary` and handled like it (not taken from a preset, kept on preset updates): `wrong_suggestions`, each entry

- `sentence`: the sentence the span is in (not the whole paragraph), plus the span's offsets in it
- `original`, `replacement`
- `reason` (optional), `category`, `source` (`llm`/`lt`), `rule` (for LanguageTool)
- `at`: when it was marked

Capped at a fixed number of entries (oldest dropped). Marking the same case again updates it instead of adding a duplicate.

### How it is used

**a) The exact case.** A marked suggestion stays hidden for this sentence, across restarts: the same key the in-memory `ignored` set uses (sentence + span + replacement), but built from the stored list on start.

"Ist falsch" on a spelling finding works the same way: it hides that case only. Hiding the word everywhere stays the job of "Zum Wörterbuch hinzufügen".

Nothing else is filtered without the model: no rule is turned off and no pair is suppressed automatically (see "Approaches considered").

**b) Counter-examples for the model.** `check_text` gets the person's most recent N cases (N≈10, newest first, one per distinct pair) and adds them to the user message, after the date and before the known findings, roughly:

> The user marked these earlier suggestions as wrong. Do not make suggestions of the same kind:
> 1. "…sentence…": "wir" -> "Wir" (already correct)

They are **not** part of the system prompt and **not** part of `prompt_fingerprint`, so a new mark does not drop the cache. Cached results from before a mark stay until their text changes; the exact case is filtered by (a) anyway. The same examples are added to the LanguageTool verification message (`verify_message`), so the model's second look at LanguageTool findings learns too.

### Telemetry

- "Ist falsch" closes the outcome record with a new outcome **`wrong`** (not `ignored`), with an optional `reason`. Because the reason can be chosen after the click, the event is sent when the feedback panel closes, not on the click; "Rückgängig" before that sends nothing and reopens the record.
- Extended telemetry on: that event is the whole report (it already carries the text).
- Extended telemetry off and "Senden" clicked: one event of a new kind (e.g. `wrong-suggestion-report`) with exactly the previewed fields, sent regardless of the extended switch. Error-report-only users get nothing else extra.
- The privacy notice (`telemetry.privacy.body`) gets a sentence on the single example a user sends on purpose.
- `scripts/telemetry/export.mjs` includes `wrong` outcomes and reports, so they can become eval cases.

### Settings

Below the dictionary, a group **"Als falsch markiert"**: one row per entry (`original → replacement`, reason, a short piece of the sentence, date), each with a delete button; plus "Alle löschen". Deleting an entry brings the suggestion back and removes it from the counter-examples.

**Turning off a LanguageTool rule by hand.** When entries for the same LanguageTool rule add up (three or more), the group shows one row per such rule: "Regel X wurde 3× als falsch markiert – ausschalten?" with a button. Only a click turns the rule off for this person (a new per-person list of disabled rule IDs, passed to LanguageTool as `disabledRules`); the row then reads "Regel X ist aus" and can be turned back on. The spell-checking rules (`GERMAN_SPELLER_RULE` and the other languages' speller rules) are never offered.

### The eval and the switch

*(Builder's details settled by the designer, see "Calls made in writing this up".)*

- The counter-examples hang on a configuration switch (`AppConfig`, e.g. `learn_from_wrong`, default on in development builds). Storing, filtering the exact case, the settings list and telemetry work regardless of it.
- Before the switch is on in a build for colleagues, the eval runs on the existing cases twice, without and with a fixed eval set of counter-examples kept next to the cases (e.g. `scripts/eval/wrong-examples.json`). That set deliberately includes "wir → Wir (already correct)" after a salutation, so the existing real sentence-start cases (such as `chat-period`) show whether real errors are still reported.
- **Pass:** the share of real errors found drops by at most 2 percentage points. **Fail:** the feature ships with the switch off; "Ist falsch" still hides, stores and reports.
- The LanguageTool verification step is not part of the gate in the first version: the eval (`src-tauri/src/eval.rs`) only runs `check_text` today.

## Left to the builder

- Exact N for counter-examples, the cap on stored entries, the wording of the counter-example block, and how sentences are cut (`splitSentences` in `sentence-verdicts.js` is the obvious choice).
- The event name for the explicit report and how it bypasses the extended switch inside `telemetry/client.rs`.
- How "Rückgängig" and the deferred outcome interact with the existing outcome tracker (`outcomes.js`), as long as each suggestion still closes exactly once.
- Layout details of the feedback panel and the settings group within the existing styles.
- German and English strings for all new UI text (`src/locales`).

## Calls made in writing this up

Not discussed with the user; the designer's choices, open to correction:

- The three reasons and their telemetry values; chips are single-choice.
- The outcome is sent when the feedback panel closes, not on the click, so the reason can follow.
- "Senden" sends one event regardless of the extended switch; the privacy notice gets a sentence about it.
- Only the sentence (not the paragraph) is stored per case; the list is capped.
- Counter-examples go into the user message, outside `prompt_fingerprint`, and also into the LanguageTool verification message.
- The manual LanguageTool rule switch appears from three marks of the same rule and never for speller rules.
- The eval gate (2 percentage points, fixed eval set including "wir → Wir") and the switch for counter-examples.

## Related work (separate)

- **Capitalization after a salutation, for model findings.** `sentence-start.js` only guards LanguageTool across paragraphs. A deterministic filter for model findings inside a segment (a line ending in a comma, then a capitalization of the next word) fixes case 1 for everyone.
- **New suggestions after an applied fix.** Sentences taken over from a suggestion should not be judged again (`sentence-verdicts.js`). When it still happens it is a bug; it can also be counted automatically in telemetry without asking anyone.
