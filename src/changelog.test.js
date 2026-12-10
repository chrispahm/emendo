// What's new (src/changelog.js): which releases show, and their dates.
import { test } from "node:test";
import assert from "node:assert/strict";
import { CHANGELOG, compareVersions, localized, releaseDate, releasesFor } from "./changelog.js";

test("versions compare by number, not by text", () => {
  assert.ok(compareVersions("0.2.10", "0.2.9") > 0);
  assert.ok(compareVersions("0.2.7", "0.2.8") < 0);
  assert.equal(compareVersions("1.0.0", "1.0"), 0);
});

test("releases newer than the app are hidden, except in dev builds", () => {
  const changelog = [{ version: "0.3.0" }, { version: "0.2.8" }, { version: "0.2.7" }];
  assert.deepEqual(releasesFor({ version: "0.2.8", dev: false }, changelog).map((r) => r.version), ["0.2.8", "0.2.7"]);
  assert.equal(releasesFor({ version: "0.2.8", dev: true }, changelog).length, 3);
  assert.equal(releasesFor(null, changelog).length, 3);
});

test("the changelog is newest first, and every entry has an English text", () => {
  for (let index = 1; index < CHANGELOG.length; index++) {
    assert.ok(compareVersions(CHANGELOG[index - 1].version, CHANGELOG[index].version) > 0, CHANGELOG[index].version);
  }
  for (const release of CHANGELOG) {
    assert.match(release.date, /^\d{4}-\d{2}-\d{2}$/);
    for (const item of release.items) assert.ok(item.title.en && item.text.en && item.icon, release.version);
  }
});

test("texts fall back to English", () => {
  assert.equal(localized({ en: "New", de: "Neu" }, "de"), "Neu");
  assert.equal(localized({ en: "New", de: "Neu" }, "fr"), "New");
});

test("a release within the week says how long ago, older ones their date", () => {
  const now = new Date(2026, 11, 9, 15);
  assert.equal(releaseDate("2026-12-09", "de", now), "Heute");
  assert.equal(releaseDate("2026-12-08", "en", now), "Yesterday");
  assert.equal(releaseDate("2026-12-04", "de", now), "Vor 5 Tagen");
  assert.equal(releaseDate("2026-12-02", "de", now), "2. Dez.");
  assert.equal(releaseDate("2025-12-02", "en", now), "Dec 2, 2025");
});
