// The tests of the pure part of the telemetry scripts: the event items of
// the GlitchTip events API (one per row of events.jsonl) are turned into the
// summary and the review cases. No server, no fetch, no environment.
import { test } from "node:test";
import assert from "node:assert/strict";
import { eventKind, nextLink, nextPage, parseEnvFile, summarize, toCases } from "./lib.mjs";

/// One GlitchTip event item: the tags carry the kind, the `context` is the
/// event's extra, i.e. the Emendo payload it was sent with.
const outcomeEvent = ({ outcome, source = "llm", category = "style", rule = null, segment = "Ein Satz.", original = "a", replacement = "A", kind = "suggestion-outcome" }) => ({
  id: "evt",
  eventID: "eventID",
  tags: [{ key: "kind", value: kind }],
  context: { outcome, source, category, rule, segment, original, replacement },
});

test("eventKind reads the kind tag", () => {
  assert.equal(eventKind(outcomeEvent({ outcome: "ignored" })), "suggestion-outcome");
  assert.equal(eventKind({ tags: [{ key: "user.id", value: "id" }] }), null);
  assert.equal(eventKind({}), null);
});

test("summarize counts outcomes per source and category", () => {
  const rows = summarize([
    outcomeEvent({ outcome: "ignored" }),
    outcomeEvent({ outcome: "ignored" }),
    outcomeEvent({ outcome: "applied" }),
  ]);
  assert.deepEqual(rows, [
    { source: "llm", category: "style", rule: null, outcome: "ignored", count: 2, share: 0.67 },
    { source: "llm", category: "style", rule: null, outcome: "applied", count: 1, share: 0.33 },
  ]);
});

test("summarize groups by source, category, rule and ignores the other kinds", () => {
  const rows = summarize([
    outcomeEvent({ outcome: "ignored", source: "lt", category: "grammar", rule: "R1" }),
    outcomeEvent({ outcome: "ignored", source: "lt", category: "grammar", rule: "R1" }),
    outcomeEvent({ outcome: "applied", source: "lt", category: "grammar", rule: "R1" }),
    outcomeEvent({ outcome: "ignored", source: "lt", category: "grammar", rule: "R2" }),
    outcomeEvent({ outcome: "ignored", source: "llm" }),
    outcomeEvent({ outcome: "ignored", source: "llm", kind: "error" }),
  ]);
  assert.deepEqual(rows, [
    { source: "llm", category: "style", rule: null, outcome: "ignored", count: 1, share: 1 },
    { source: "lt", category: "grammar", rule: "R1", outcome: "ignored", count: 2, share: 0.67 },
    { source: "lt", category: "grammar", rule: "R1", outcome: "applied", count: 1, share: 0.33 },
    { source: "lt", category: "grammar", rule: "R2", outcome: "ignored", count: 1, share: 1 },
  ]);
});

test("summarize is empty without suggestion-outcome events", () => {
  assert.deepEqual(summarize([]), []);
  assert.deepEqual(summarize([outcomeEvent({ outcome: "ignored", kind: "error" })]), []);
});

test("toCases keeps wrong outcomes and reports", () => {
  const events = [
    { ...outcomeEvent({ outcome: "wrong", segment: "Hallo Vera, wir.", original: "wir", replacement: "Wir", category: "correctness" }), context: { outcome: "wrong", reason: "style", source: "llm", category: "correctness", segment: "Hallo Vera, wir.", original: "wir", replacement: "Wir" } },
    { id: "evt", eventID: "eventID", tags: [{ key: "kind", value: "wrong-suggestion-report" }], context: { segment: "Ein Satz.", original: "Ein", replacement: "Kein", reason: null, category: "style", source: "lt" } },
    outcomeEvent({ outcome: "wrong", segment: "Ohne Grund.", original: "x", replacement: "y" }),
  ];
  assert.deepEqual(toCases(events), [
    { id: "telemetry/wrong/0", text: "Hallo Vera, wir.", known: [], note: "wir → Wir (correctness, llm; style)" },
    { id: "telemetry/report/0", text: "Ein Satz.", known: [], note: "Ein → Kein (style, lt)" },
    { id: "telemetry/wrong/1", text: "Ohne Grund.", known: [], note: "x → y (style, llm)" },
  ]);
});

test("toCases keeps ignored and edited only", () => {
  const events = [
    outcomeEvent({ outcome: "applied", segment: "Angewendet.", original: "a", replacement: "A" }),
    outcomeEvent({ outcome: "ignored", segment: "Ignoriert.", original: "b", replacement: "B" }),
    outcomeEvent({ outcome: "edited", segment: "Geaendert.", original: "c", replacement: "C", source: "lt", category: "grammar", rule: "UPPERCASE" }),
    outcomeEvent({ outcome: "ignored", segment: "Auch ignoriert.", original: "d", replacement: "D", category: "spelling" }),
    outcomeEvent({ outcome: "ignored", kind: "error" }),
  ];
  assert.deepEqual(toCases(events), [
    { id: "telemetry/ignored/0", text: "Ignoriert.", known: [], note: "b → B (style, llm)" },
    { id: "telemetry/edited/0", text: "Geaendert.", known: [], note: "c → C (grammar, lt)" },
    { id: "telemetry/ignored/1", text: "Auch ignoriert.", known: [], note: "d → D (spelling, llm)" },
  ]);
});

test("nextLink returns the next-page URL with the cursor", () => {
  const header = '<https://host/glitchtip/api/0/projects/org/proj/events/?cursor=abc>; rel="next"; results="true"; cursor="abc"';
  assert.equal(nextLink(header), "https://host/glitchtip/api/0/projects/org/proj/events/?cursor=abc");
});

test("nextLink is null without a results next link", () => {
  assert.equal(nextLink(null), null);
  assert.equal(nextLink(""), null);
  assert.equal(nextLink('<https://host/prev>; rel="prev"; results="true"; cursor="abc"'), null);
  assert.equal(nextLink('<https://host/next>; rel="next"; results="false"'), null);
  assert.equal(nextLink('<https://host/prev>; rel="prev", <https://host/next>; rel="next"; results="true"'), "https://host/next");
});

test("nextPage keeps the current URL and its path prefix, taking only the cursor", () => {
  // GlitchTip 6.2.6 behind a path prefix: the links lack /glitchtip, and the
  // header comes wrapped as a Python set.
  const header = `{'<https://host/api/0/projects/org/proj/events/>; rel="previous"; results="false", <https://host/api/0/projects/org/proj/events/?cursor=cD0x%3D>; rel="next"; results="true"; cursor="cD0x="'}`;
  const current = "https://host/glitchtip/api/0/projects/org/proj/events/?query=a";
  assert.equal(String(nextPage(current, header)), "https://host/glitchtip/api/0/projects/org/proj/events/?query=a&cursor=cD0x%3D");
  assert.equal(String(nextPage("https://host/glitchtip/x/?cursor=old", '<https://host/x/?cursor=new>; rel="next"; results="true"')), "https://host/glitchtip/x/?cursor=new");
  assert.equal(nextPage(current, '<https://host/x/>; rel="next"; results="false"'), null);
  assert.equal(nextPage(current, '<https://host/x/>; rel="next"; results="true"'), null, "no cursor, no next page");
});

test("parseEnvFile reads KEY=VALUE lines and skips comments and blanks", () => {
  const text = "# GlitchTip\nGLITCHTIP_URL=https://host.example/glitchtip\n\n  GLITCHTIP_ORG = org \nGLITCHTIP_PROJECT=\"emendo\"\nexport GLITCHTIP_X='y'\nnot a line\n";
  assert.deepEqual(parseEnvFile(text), {
    GLITCHTIP_URL: "https://host.example/glitchtip",
    GLITCHTIP_ORG: "org",
    GLITCHTIP_PROJECT: "emendo",
    GLITCHTIP_X: "y",
  });
  assert.deepEqual(parseEnvFile(""), {});
});
