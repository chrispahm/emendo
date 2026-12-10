// The languages of the user's texts (src/languages.js).
import { test } from "node:test";
import assert from "node:assert/strict";
import { EU_LANGUAGES, germanQuotesApply, languagesByName } from "./languages.js";

test("all 24 official languages of the EU", () => {
  assert.equal(EU_LANGUAGES.length, 24);
  assert.equal(new Set(EU_LANGUAGES.map((language) => language.code)).size, 24);
});

test("they are listed by their name in the UI language", () => {
  const names = languagesByName("de").map((language) => language.name);
  assert.equal(names[0], "Bulgarisch");
  assert.ok(names.indexOf("Deutsch") < names.indexOf("Englisch"));
});

test("the German quote rule is off where „ closes with ”", () => {
  assert.equal(germanQuotesApply(["de", "en"]), true);
  assert.equal(germanQuotesApply(undefined), true, "the default languages");
  assert.equal(germanQuotesApply(["de", "pl"]), false);
  assert.equal(germanQuotesApply(["en", "fr"]), false, "no German");
});
