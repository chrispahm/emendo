//! UI strings in several languages. The tables are the JSON files the
//! frontend uses too (src/locales), so a language is one file for both.
//! Values are plain strings with `{name}` placeholders; plural forms
//! (`{"one": …, "other": …}`) are used by the frontend only.

use std::{
    collections::HashMap,
    sync::{
        atomic::{AtomicUsize, Ordering},
        OnceLock,
    },
};

/// Language codes and their strings. The first is the fallback for missing
/// keys. A new language: add src/locales/<code>.json and a line here.
const LOCALES: &[(&str, &str)] = &[
    ("en", include_str!("../../src/locales/en.json")),
    ("de", include_str!("../../src/locales/de.json")),
    ("bg", include_str!("../../src/locales/bg.json")),
    ("cs", include_str!("../../src/locales/cs.json")),
    ("da", include_str!("../../src/locales/da.json")),
    ("el", include_str!("../../src/locales/el.json")),
    ("es", include_str!("../../src/locales/es.json")),
    ("et", include_str!("../../src/locales/et.json")),
    ("fi", include_str!("../../src/locales/fi.json")),
    ("fr", include_str!("../../src/locales/fr.json")),
    ("ga", include_str!("../../src/locales/ga.json")),
    ("hr", include_str!("../../src/locales/hr.json")),
    ("hu", include_str!("../../src/locales/hu.json")),
    ("it", include_str!("../../src/locales/it.json")),
    ("lt", include_str!("../../src/locales/lt.json")),
    ("lv", include_str!("../../src/locales/lv.json")),
    ("mt", include_str!("../../src/locales/mt.json")),
    ("nl", include_str!("../../src/locales/nl.json")),
    ("pl", include_str!("../../src/locales/pl.json")),
    ("pt", include_str!("../../src/locales/pt.json")),
    ("ro", include_str!("../../src/locales/ro.json")),
    ("sk", include_str!("../../src/locales/sk.json")),
    ("sl", include_str!("../../src/locales/sl.json")),
    ("sv", include_str!("../../src/locales/sv.json")),
];

/// Index into LOCALES of the language the UI uses.
static CURRENT: AtomicUsize = AtomicUsize::new(0);

fn tables() -> &'static [HashMap<String, String>] {
    static TABLES: OnceLock<Vec<HashMap<String, String>>> = OnceLock::new();
    TABLES.get_or_init(|| {
        LOCALES
            .iter()
            .map(|(code, json)| {
                let values: HashMap<String, serde_json::Value> =
                    serde_json::from_str(json).unwrap_or_else(|e| panic!("src/locales/{code}.json: {e}"));
                values
                    .into_iter()
                    .filter_map(|(key, value)| Some((key, value.as_str()?.to_string())))
                    .collect()
            })
            .collect()
    })
}

/// The supported language for a code such as "de", "de-DE" or "de_AT".
pub fn supported(code: &str) -> Option<&'static str> {
    let base = code.split(['-', '_']).next().unwrap_or_default().to_lowercase();
    LOCALES.iter().map(|(code, _)| *code).find(|code| *code == base)
}

/// The language to use for a setting: the chosen one, or for "" (the
/// default) the first of the system's preferred languages Emendo has.
pub fn resolve(setting: &str) -> &'static str {
    supported(setting)
        .or_else(|| crate::platform::preferred_languages().iter().find_map(|code| supported(code)))
        .unwrap_or(LOCALES[0].0)
}

pub fn set_language(code: &str) {
    let index = LOCALES.iter().position(|(other, _)| *other == code).unwrap_or(0);
    CURRENT.store(index, Ordering::Relaxed);
}

pub fn language() -> &'static str {
    LOCALES[CURRENT.load(Ordering::Relaxed)].0
}

/// The string for `key` in the current language (English if it has none).
pub fn t(key: &str) -> String {
    let tables = tables();
    tables[CURRENT.load(Ordering::Relaxed)]
        .get(key)
        .or_else(|| tables[0].get(key))
        .cloned()
        .unwrap_or_else(|| key.to_string())
}

/// The string for `key` in the language `code` (English if it has none).
pub fn t_in(code: &str, key: &str) -> String {
    let tables = tables();
    let index = LOCALES.iter().position(|(other, _)| *other == code).unwrap_or(0);
    tables[index].get(key).or_else(|| tables[0].get(key)).cloned().unwrap_or_else(|| key.to_string())
}

/// Whether `value` is what one of the languages has for `key`: a built-in
/// name the user has not changed.
pub fn is_translation(key: &str, value: &str) -> bool {
    tables().iter().any(|table| table.get(key).is_some_and(|text| text == value))
}

/// `t` with its `{name}` placeholders filled in.
pub fn tf(key: &str, args: &[(&str, &str)]) -> String {
    args.iter()
        .fold(t(key), |text, (name, value)| text.replace(&format!("{{{name}}}"), value))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_language_has_every_key() {
        let english: HashMap<String, serde_json::Value> = serde_json::from_str(LOCALES[0].1).unwrap();
        for (code, json) in &LOCALES[1..] {
            let other: HashMap<String, serde_json::Value> = serde_json::from_str(json).unwrap();
            let mut missing: Vec<_> = english.keys().filter(|key| !other.contains_key(*key)).collect();
            missing.sort();
            assert!(missing.is_empty(), "{code}.json lacks {missing:?}");
            let mut extra: Vec<_> = other.keys().filter(|key| !english.contains_key(*key)).collect();
            extra.sort();
            assert!(extra.is_empty(), "{code}.json has keys en.json lacks: {extra:?}");
        }
    }

    #[test]
    fn every_locale_file_is_listed() {
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../src/locales");
        let mut files: Vec<String> = std::fs::read_dir(dir)
            .unwrap()
            .filter_map(|entry| entry.ok()?.file_name().to_str()?.strip_suffix(".json").map(str::to_string))
            .collect();
        files.sort();
        let mut listed: Vec<String> = LOCALES.iter().map(|(code, _)| code.to_string()).collect();
        listed.sort();
        assert_eq!(files, listed);
    }

    #[test]
    fn matches_regional_codes() {
        assert_eq!(supported("de-DE"), Some("de"));
        assert_eq!(supported("de_AT"), Some("de"));
        assert_eq!(supported("EN"), Some("en"));
        assert_eq!(supported("fr-FR"), Some("fr"));
        assert_eq!(supported("pt_BR"), Some("pt"));
        assert_eq!(supported("ja-JP"), None);
        assert_eq!(supported(""), None);
    }

    #[test]
    fn fills_in_placeholders() {
        assert_eq!(tf("tray.status.checking_document", &[("done", "3"), ("total", "10")]), "Checking document… 3/10");
        assert_eq!(t("no.such.key"), "no.such.key");
    }
}
