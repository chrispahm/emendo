// The pure part of the telemetry scripts: a GlitchTip event item (a row of
// events.jsonl) is turned into summary rows and review cases. No fetch, no
// process and no environment — export.mjs and delete.mjs own the server
// calls.

/// The kind of a GlitchTip event item: the value of its `kind` tag, or null
/// when the item carries no such tag.
export function eventKind(event) {
  for (const tag of event?.tags ?? []) {
    if (tag?.key === "kind") return tag.value ?? null;
  }
  return null;
}

/// The payload of a GlitchTip event item: its `context`, the event's extra,
/// i.e. the payload Emendo sent it with. A missing or non-object context is
/// the empty payload.
function payloadOf(event) {
  const context = event?.context;
  return context !== null && typeof context === "object" ? context : {};
}

/// One row of the summary: the `suggestion-outcome` events grouped by
/// source, category, rule and outcome (a missing part is null), with the
/// group's total and the row's share of its (source, category, rule) group,
/// rounded to two decimals. The rows are sorted by source, category, rule,
/// then by count descending.
export function summarize(events) {
  const rows = new Map();
  const totals = new Map();
  for (const event of events ?? []) {
    if (eventKind(event) !== "suggestion-outcome") continue;
    const payload = payloadOf(event);
    const source = payload.source ?? null;
    const category = payload.category ?? null;
    const rule = payload.rule ?? null;
    const outcome = payload.outcome ?? null;
    const groupKey = `${source ?? ""}\u0000${category ?? ""}\u0000${rule ?? ""}`;
    totals.set(groupKey, (totals.get(groupKey) ?? 0) + 1);
    const rowKey = `${groupKey}\u0000${outcome ?? ""}`;
    const row = rows.get(rowKey) ?? { source, category, rule, outcome, count: 0, share: 0 };
    row.count += 1;
    rows.set(rowKey, row);
  }
  for (const row of rows.values()) {
    const total = totals.get(`${row.source ?? ""}\u0000${row.category ?? ""}\u0000${row.rule ?? ""}`) ?? 0;
    row.share = total === 0 ? 0 : Math.round((row.count / total) * 100) / 100;
  }
  const part = (row, key) => String(row[key] ?? "");
  const keys = ["source", "category", "rule"];
  return [...rows.values()].sort((a, b) => {
    for (const key of keys) {
      const x = part(a, key);
      const y = part(b, key);
      if (x !== y) return x < y ? -1 : 1;
    }
    return b.count - a.count;
  });
}

/// The review cases in the scripts/eval/cases.json format: one case per
/// `suggestion-outcome` event with the outcome "ignored", "edited" or
/// "wrong", and one per `wrong-suggestion-report` (an example a user sent
/// on purpose, as "report"), in input order, numbered from 0 per outcome.
/// `known` stays empty and the `note` carries original, replacement,
/// category and source — and the reason the user gave — for a check by hand.
export function toCases(events) {
  const counters = {};
  const cases = [];
  for (const event of events ?? []) {
    const kind = eventKind(event);
    const payload = payloadOf(event);
    let outcome;
    if (kind === "wrong-suggestion-report") outcome = "report";
    else if (kind === "suggestion-outcome" && ["ignored", "edited", "wrong"].includes(payload.outcome)) outcome = payload.outcome;
    else continue;
    const n = counters[outcome] ?? 0;
    counters[outcome] = n + 1;
    const reason = payload.reason ? `; ${payload.reason}` : "";
    cases.push({
      id: `telemetry/${outcome}/${n}`,
      text: payload.segment ?? "",
      known: [],
      note: `${payload.original ?? ""} → ${payload.replacement ?? ""} (${payload.category ?? ""}, ${payload.source ?? ""}${reason})`,
    });
  }
  return cases;
}

/// The URL of the next page in a `Link` response header, or null when the
/// header holds no link with `rel="next"` and `results="true"`: the cursor
/// pagination of the events API stops there.
export function nextLink(linkHeader) {
  if (typeof linkHeader !== "string" || linkHeader.trim() === "") return null;
  for (const segment of linkHeader.split(/,(?=\s*<)/)) {
    const url = segment.match(/^\s*<([^>]*)>/);
    if (!url) continue;
    const params = segment.slice(url[0].length);
    if (paramValue(params, "rel") !== "next") continue;
    if (paramValue(params, "results") === "true") return url[1];
  }
  return null;
}

/**
 * The URL of the next page: `current` with the next link's cursor. Only the
 * cursor is taken from the link, because GlitchTip builds its links without
 * the path prefix the instance lives under (/glitchtip).
 *
 * @param {string | URL} current the URL of the page just fetched
 * @param {string | null} linkHeader its `Link` response header
 * @returns {URL | null}
 */
export function nextPage(current, linkHeader) {
  const next = nextLink(linkHeader);
  if (!next) return null;
  let cursor;
  try {
    cursor = new URL(next, String(current)).searchParams.get("cursor");
  } catch {
    return null;
  }
  if (!cursor) return null;
  const url = new URL(String(current));
  url.searchParams.set("cursor", cursor);
  return url;
}

/// The value of one `; name=value` (or `; name="value"`) parameter.
function paramValue(params, name) {
  const match = params.match(new RegExp(`;\\s*${name}\\s*=\\s*"?([^",]+)"?`));
  return match ? match[1] : null;
}

/**
 * The variables of a local env file (scripts/telemetry/.env.local): one
 * `KEY=VALUE` per line, an optional leading `export`, values optionally in
 * single or double quotes. Blank lines, `#` comments and other lines are
 * skipped.
 *
 * @param {string} text the file's content
 * @returns {Record<string, string>}
 */
export function parseEnvFile(text) {
  const vars = {};
  for (const line of String(text ?? "").split(/\r?\n/)) {
    const match = line.match(/^\s*(?:export\s+)?([A-Za-z_][A-Za-z0-9_]*)\s*=\s*(.*?)\s*$/);
    if (!match) continue;
    let value = match[2];
    const quoted = value.match(/^(["'])(.*)\1$/);
    if (quoted) value = quoted[2];
    vars[match[1]] = value;
  }
  return vars;
}
