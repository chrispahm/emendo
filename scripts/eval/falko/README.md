# Falko cases

`cases.json` holds 248 sentences from 8 essays of the test split of the
Falko-MERLIN GEC corpus, each with its minimal correction (target hypothesis
ZH1) in `target`. 46 of them need no correction. Built and scored by
`../falko.mjs`:

```bash
node scripts/eval/falko.mjs build data/source/falko-id-ctok-zh1.txt.test --essays 8 > scripts/eval/falko/cases.json
EMENDO_EVAL_IN=scripts/eval/falko/cases.json EMENDO_EVAL_OUT=falko-answers.json \
  cargo test --manifest-path src-tauri/Cargo.toml --lib eval_requests -- --ignored
node scripts/eval/falko.mjs score scripts/eval/falko/cases.json falko-answers.json --list
```

The table comes from `data.tar.gz` of
<https://github.com/adrianeboyd/boyd-wnut2018/releases/tag/wnut2018>.

The writers are advanced learners of German, so the errors differ from those
of native speakers, and ZH1 corrects as little as possible (and not always
everything): other valid wordings count as misses plus false alarms, so read
the `--list` output before trusting the numbers.

## Source and licence

Falko (Fehlerannotiertes Lernerkorpus), Humboldt-Universität zu Berlin,
licensed under CC BY 3.0; the Falko-MERLIN GEC corpus by Adriane Boyd, *Using
Wikipedia Edits in Low Resource Grammatical Error Correction* (W-NUT 2018),
distributed under CC BY-SA 4.0. `cases.json` is a detokenized excerpt of it and
is shared under CC BY-SA 4.0 as well, separately from the app's licence.
