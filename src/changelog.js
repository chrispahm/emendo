// What's new: the changes users notice, newest first, shown under
// "What's new" in the settings. Add an entry with each release. Texts are in
// English and German; other UI languages show the English ones. `icon` is a
// key of NEWS_ICONS (settings.js).
//
// A version newer than the running app is not shown (but is in dev builds),
// so entries can be written before the release.

export const CHANGELOG = [
  {
    version: "0.2.8",
    date: "2026-12-10",
    items: [
      {
        icon: "globe",
        title: { en: "All languages of the EU", de: "Alle Sprachen der EU" },
        text: {
          en: "Choose the languages you write in under General. LanguageTool checks texts in them, translations go into every official EU language, and rewrites keep the language of the text.",
          de: "Unter Allgemein wählst du die Sprachen deiner Texte. LanguageTool prüft Texte in diesen Sprachen, Übersetzungen gehen in jede Amtssprache der EU, und Umformulierungen bleiben in der Sprache des Textes.",
        },
      },
      {
        icon: "chat",
        title: { en: "The interface in 24 languages", de: "Die Oberfläche in 24 Sprachen" },
        text: {
          en: "Settings, cards and the menu are available in all official languages of the EU.",
          de: "Einstellungen, Karten und Menü gibt es in allen Amtssprachen der EU.",
        },
      },
      {
        icon: "book",
        title: { en: "What's new and About Emendo", de: "Neuigkeiten und Über Emendo" },
        text: {
          en: "The settings show what changed in each version, the version you have, and links to the source code and to report a problem.",
          de: "Die Einstellungen zeigen, was sich in jeder Version geändert hat, welche Version du hast, und verlinken den Quellcode und die Fehlermeldungen.",
        },
      },
      {
        icon: "check",
        title: { en: "Better corrections from LanguageTool", de: "Bessere Korrekturen von LanguageTool" },
        text: {
          en: "The model now chooses among all of LanguageTool's suggestions the one that fits the sentence, and no longer \"corrects\" der, die or das where they stand for er, sie or es.",
          de: "Das Modell wählt jetzt unter allen Vorschlägen von LanguageTool den, der in den Satz passt, und „korrigiert“ der, die oder das nicht mehr, wo sie für er, sie oder es stehen.",
        },
      },
    ],
  },
  {
    version: "0.2.7",
    date: "2026-12-09",
    items: [
      {
        icon: "doc",
        title: { en: "Steadier underlines in Word", de: "Ruhigere Unterstreichungen in Word" },
        text: {
          en: "Underlines in Word no longer flicker while you scroll and type, and suggestions can be applied in Word for the web.",
          de: "Unterstreichungen in Word flackern beim Scrollen und Tippen nicht mehr, und Vorschläge lassen sich auch in Word im Browser übernehmen.",
        },
      },
      {
        icon: "wand",
        title: { en: "Rewrites keep the text's language", de: "Umformulierungen bleiben in der Sprache des Textes" },
        text: {
          en: "An English text stays English when you rephrase it from a German interface.",
          de: "Ein englischer Text bleibt englisch, auch wenn du ihn aus der deutschen Oberfläche umformulierst.",
        },
      },
    ],
  },
  {
    version: "0.2.6",
    date: "2026-12-08",
    items: [
      {
        icon: "sparkle",
        title: { en: "Compose", de: "Verfassen" },
        text: {
          en: "Select a note such as “accept briefly, ask for the agenda”: Compose writes the text it asks for, with the rest of the field as context.",
          de: "Markiere eine Notiz wie „kurz zusagen, nach der Tagesordnung fragen“: Verfassen schreibt den Text dazu, mit dem Rest des Feldes als Kontext.",
        },
      },
      {
        icon: "keyboard",
        title: { en: "Long replacements on macOS", de: "Lange Ersetzungen unter macOS" },
        text: {
          en: "Long replacements are pasted instead of typed, so they arrive at once.",
          de: "Lange Ersetzungen werden eingefügt statt getippt und sind sofort da.",
        },
      },
    ],
  },
  {
    version: "0.2.5",
    date: "2026-12-08",
    items: [
      {
        icon: "doc",
        title: { en: "Google Docs", de: "Google Docs" },
        text: {
          en: "With the browser extension, Emendo checks and underlines text in Google Docs, in Chrome, Edge and Firefox, on macOS and Windows.",
          de: "Mit der Browser-Erweiterung prüft und unterstreicht Emendo Texte in Google Docs, in Chrome, Edge und Firefox, unter macOS und Windows.",
        },
      },
    ],
  },
  {
    version: "0.2.4",
    date: "2026-12-04",
    items: [
      {
        icon: "check",
        title: { en: "Leave out single suggestions", de: "Einzelne Vorschläge auslassen" },
        text: {
          en: "In Improve, click a change to leave it out; the rest is applied.",
          de: "Klicke bei Verbessern auf eine Änderung, um sie auszulassen; der Rest wird übernommen.",
        },
      },
    ],
  },
  {
    version: "0.2.3",
    date: "2026-12-04",
    items: [
      {
        icon: "again",
        title: { en: "Check again", de: "Neu prüfen" },
        text: {
          en: "Accepted text is checked again where it can still be wrong, and “Check again” checks a selection from scratch.",
          de: "Übernommener Text wird erneut geprüft, wo er noch falsch sein kann, und „Neu prüfen“ prüft eine Auswahl von vorn.",
        },
      },
      {
        icon: "chat",
        title: { en: "Names in your language", de: "Namen in deiner Sprache" },
        text: {
          en: "The built-in categories and rewrite modes are named in the language of the interface.",
          de: "Die eingebauten Kategorien und Umformulierungen heißen so wie in der Sprache der Oberfläche.",
        },
      },
    ],
  },
  {
    version: "0.2.2",
    date: "2026-12-03",
    items: [
      {
        icon: "download",
        title: { en: "Check for updates", de: "Nach Updates suchen" },
        text: {
          en: "The settings show your version and look for a newer one when you ask.",
          de: "Die Einstellungen zeigen deine Version und suchen auf Wunsch nach einer neueren.",
        },
      },
      {
        icon: "wand",
        title: { en: "Rewrites keep paragraphs", de: "Umformulierungen behalten Absätze" },
        text: {
          en: "A rewrite keeps the paragraph breaks of the selection.",
          de: "Eine Umformulierung behält die Absätze der Auswahl.",
        },
      },
    ],
  },
  {
    version: "0.2.1",
    date: "2026-12-03",
    items: [
      {
        icon: "quote",
        title: { en: "German quotation marks", de: "Deutsche Anführungszeichen" },
        text: {
          en: "A quote opened with „ and closed with \" or ” is flagged, even across a full stop.",
          de: "Ein mit „ geöffnetes und mit \" oder ” geschlossenes Zitat wird markiert, auch über einen Punkt hinweg.",
        },
      },
      {
        icon: "check",
        title: { en: "No doubled words", de: "Keine doppelten Wörter" },
        text: {
          en: "Suggestions that would double a word are dropped.",
          de: "Vorschläge, die ein Wort verdoppeln würden, fallen weg.",
        },
      },
    ],
  },
];

/** Compares two versions such as "0.2.10" and "0.2.9" (negative: `a` is older). */
export function compareVersions(a, b) {
  const parts = (version) => String(version).split(/[.+-]/).slice(0, 3).map((part) => Number.parseInt(part, 10) || 0);
  const [x, y] = [parts(a), parts(b)];
  for (let index = 0; index < 3; index++) {
    if (x[index] !== y[index]) return (x[index] ?? 0) - (y[index] ?? 0);
  }
  return 0;
}

/**
 * The releases to show: not newer than the running version, except in a
 * dev build (or when the version is unknown).
 *
 * @param {{ version?: string, dev?: boolean } | null} info `app_version`'s answer
 */
export function releasesFor(info, changelog = CHANGELOG) {
  if (!info?.version || info.dev) return changelog;
  return changelog.filter((release) => compareVersions(release.version, info.version) <= 0);
}

/** An entry's text in `language`, else in English. */
export function localized(texts, language) {
  return texts?.[language] ?? texts?.en ?? "";
}

/**
 * When a release came out, as the "What's new" page says it: "Today",
 * "5 days ago" within a week, else the date ("2 Dec", with the year when it
 * is not this year's).
 *
 * @param {string} date "YYYY-MM-DD"
 * @param {string} language
 * @param {Date} [now]
 */
export function releaseDate(date, language, now = new Date()) {
  const [year, month, day] = date.split("-").map(Number);
  const then = new Date(year, month - 1, day);
  const today = new Date(now.getFullYear(), now.getMonth(), now.getDate());
  const days = Math.round((today - then) / 86_400_000);
  if (days >= 0 && days < 7) {
    // A heading: "Heute", not "heute".
    const text = new Intl.RelativeTimeFormat(language, { numeric: "auto" }).format(-days, "day");
    return text.charAt(0).toLocaleUpperCase(language) + text.slice(1);
  }
  const options = { day: "numeric", month: "short", ...(year === now.getFullYear() ? {} : { year: "numeric" }) };
  return then.toLocaleDateString(language, options);
}
