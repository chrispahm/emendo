// The official languages of the EU, as the settings offer them for "the
// languages of your texts" (`text_languages`). The same list, with the words
// that tell them apart, is src-tauri/src/languages.rs. Pure, tested with
// `npm test`.

/** Code, and whether LanguageTool checks the language. */
export const EU_LANGUAGES = [
  ["bg", false],
  ["cs", false],
  ["da", true],
  ["de", true],
  ["el", true],
  ["en", true],
  ["es", true],
  ["et", false],
  ["fi", false],
  ["fr", true],
  ["ga", true],
  ["hr", false],
  ["hu", false],
  ["it", true],
  ["lt", false],
  ["lv", false],
  ["mt", false],
  ["nl", true],
  ["pl", true],
  ["pt", true],
  ["ro", true],
  ["sk", true],
  ["sl", true],
  ["sv", true],
].map(([code, languagetool]) => ({ code, languagetool }));

/** The languages a new configuration writes in. */
export const DEFAULT_TEXT_LANGUAGES = ["de", "en"];

/**
 * Languages that close a quote opened with „ with ” (Polish, Romanian,
 * Hungarian, Croatian, Dutch): there the local rule for German quotes
 * (quotes.js) would flag correct text.
 */
const CLOSING_QUOTE_RIGHT = ["hr", "hu", "nl", "pl", "ro"];

/** Whether the rule for German closing quotes may report, given the user's languages. */
export function germanQuotesApply(textLanguages) {
  const languages = textLanguages?.length ? textLanguages : DEFAULT_TEXT_LANGUAGES;
  return languages.includes("de") && !languages.some((code) => CLOSING_QUOTE_RIGHT.includes(code));
}

/**
 * The languages for the settings, by their name in `uiLanguage`.
 *
 * @param {string} uiLanguage
 * @returns {Array<{ code: string, name: string, languagetool: boolean }>}
 */
export function languagesByName(uiLanguage) {
  const names = new Intl.DisplayNames([uiLanguage], { type: "language" });
  const named = EU_LANGUAGES.map((language) => ({ ...language, name: names.of(language.code) || language.code }));
  return named.sort((a, b) => a.name.localeCompare(b.name, uiLanguage));
}
