// UI strings. Each language is one JSON file in ./locales, shared with the
// menu bar (src-tauri/src/i18n.rs); English fills in missing keys. A value
// is a string with `{name}` placeholders, or plural forms by
// Intl.PluralRules category ({ "one": …, "other": … }) chosen by `count`.
const modules = import.meta.glob("./locales/*.json", { eager: true, import: "default" });
const tables = Object.fromEntries(Object.entries(modules).map(([path, table]) => [path.match(/([\w-]+)\.json$/)[1], table]));

const FALLBACK = "en";
let current = FALLBACK;

/** Available languages: code and the language's own name. */
export const languages = Object.keys(tables)
  .map((code) => ({ code, name: tables[code]["language.name"] || code }))
  .sort((a, b) => a.name.localeCompare(b.name));

export function setLanguage(code) {
  current = tables[code] ? code : FALLBACK;
  document.documentElement.lang = current;
}

export function getLanguage() {
  return current;
}

export function languageName(code) {
  return tables[code]?.["language.name"] || code;
}

export function t(key, params = {}) {
  let value = tables[current]?.[key] ?? tables[FALLBACK][key] ?? key;
  if (typeof value === "object") value = value[new Intl.PluralRules(current).select(params.count)] ?? value.other;
  return value.replace(/\{(\w+)\}/g, (match, name) => (name in params ? String(params[name]) : match));
}

/**
 * Fills in the static strings of `root`: the text of elements with
 * `data-i18n`, and the attribute of elements with `data-i18n-<attribute>`.
 * Translating in place keeps whatever the user typed into a form.
 */
export function translate(root) {
  for (const node of root.querySelectorAll("[data-i18n]")) node.textContent = t(node.dataset.i18n);
  for (const attribute of ["placeholder", "title", "aria-label"]) {
    for (const node of root.querySelectorAll(`[data-i18n-${attribute}]`)) {
      node.setAttribute(attribute, t(node.getAttribute(`data-i18n-${attribute}`)));
    }
  }
}
