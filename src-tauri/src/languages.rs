//! The 24 official languages of the European Union, and which of them a
//! text is in. LanguageTool's own detection takes short texts and lists of
//! names for the wrong language ("Hi Vera," for Catalan, German lists of
//! place names for Dutch), so Emendo names the language itself where the
//! text says so clearly, and the rewrite tells the model which one it is.
//!
//! The detection counts short function words and letters. A word or letter
//! counts only for a language that is the only one among the candidates to
//! have it: "die" is German and Dutch, so it says nothing when both are
//! candidates, but settles German against English.

/// One language: its code, its English name (for the model), its code for
/// LanguageTool (`None`: LanguageTool does not check it), its frequent short
/// words and its letters beyond a–z.
#[derive(Debug, PartialEq, Eq)]
pub struct Language {
    pub code: &'static str,
    pub name: &'static str,
    pub languagetool: Option<&'static str>,
    words: &'static [&'static str],
    letters: &'static str,
}

const GREEK: &str = "αβγδεζηθικλμνξοπρστυφχψωάέήίόύώςϊϋΐΰ";
const CYRILLIC: &str = "абвгдежзийклмнопрстуфхцчшщъьюя";

/// The official languages of the EU, by code.
pub const EU: &[Language] = &[
    Language {
        code: "bg",
        name: "Bulgarian",
        languagetool: None,
        words: &["и", "на", "в", "да", "се", "е", "за", "от", "с", "че", "не", "по", "са", "като", "това", "но", "или", "той", "тя", "ще", "който", "която", "които", "към", "до", "при", "беше", "със"],
        letters: CYRILLIC,
    },
    Language {
        code: "cs",
        name: "Czech",
        languagetool: None,
        words: &["a", "v", "se", "na", "je", "že", "to", "s", "z", "do", "o", "jako", "ale", "pro", "jsou", "by", "být", "který", "která", "které", "také", "není", "jeho", "její", "on", "k", "po", "od", "tak", "ve", "ze"],
        letters: "áčďéěíňóřšťúůýž",
    },
    Language {
        code: "da",
        name: "Danish",
        languagetool: Some("da-DK"),
        words: &["og", "at", "det", "er", "en", "et", "til", "på", "for", "med", "ikke", "den", "de", "som", "har", "af", "jeg", "vi", "kan", "mit", "dem", "fra", "eller", "men", "også", "være", "blev", "skal", "vil", "i", "om"],
        letters: "æøå",
    },
    Language {
        code: "de",
        name: "German",
        languagetool: Some("de-DE"),
        words: &[
            "der", "die", "das", "und", "ist", "nicht", "ich", "wir", "sie", "mit", "auf", "für", "ein", "eine", "einen", "dem",
            "den", "des", "dass", "wird", "werden", "wurde", "auch", "oder", "zu", "im", "nur", "bei", "von", "aus", "nach", "wie",
            "als", "sind", "hat", "haben", "noch", "sich", "aber", "wenn", "kann", "können", "über", "zum", "zur", "durch", "es",
        ],
        letters: "äöüß",
    },
    Language {
        code: "el",
        name: "Greek",
        languagetool: Some("el-GR"),
        words: &["και", "το", "η", "ο", "του", "της", "των", "να", "σε", "με", "για", "από", "που", "είναι", "δεν", "θα", "τα", "οι", "στο", "στην", "ένα", "μια", "ότι", "αυτό"],
        letters: GREEK,
    },
    Language {
        code: "en",
        name: "English",
        languagetool: Some("en-US"),
        words: &[
            "the", "and", "is", "are", "were", "not", "with", "for", "this", "that", "these", "those", "you", "we", "they",
            "it", "of", "to", "on", "at", "by", "from", "as", "be", "have", "has", "would", "can", "could", "should", "or",
            "but", "if", "which", "what", "there", "their", "our", "your", "thanks",
        ],
        letters: "",
    },
    Language {
        code: "es",
        name: "Spanish",
        languagetool: Some("es"),
        words: &["el", "los", "las", "del", "y", "es", "está", "son", "una", "un", "que", "por", "para", "con", "se", "no", "pero", "como", "más", "su", "sus", "al", "lo", "muy", "también", "este", "esta", "hay", "de", "en", "la", "le"],
        letters: "áéíñóúü",
    },
    Language {
        code: "et",
        name: "Estonian",
        languagetool: None,
        words: &["ja", "on", "ei", "see", "et", "oli", "mis", "kui", "aga", "ka", "või", "ta", "nad", "me", "oma", "selle", "siis", "ole", "olla", "ning", "nii", "veel", "kes", "mida", "seda", "juba"],
        letters: "äöõüšž",
    },
    Language {
        code: "fi",
        name: "Finnish",
        languagetool: None,
        words: &["ja", "on", "ei", "se", "että", "oli", "ovat", "mutta", "kun", "niin", "myös", "tai", "jos", "joka", "mikä", "sen", "hän", "me", "he", "olla", "kuin", "vain", "jo", "nyt", "tämä", "siitä", "jota", "ole", "voi", "mukaan"],
        letters: "äöå",
    },
    Language {
        code: "fr",
        name: "French",
        languagetool: Some("fr"),
        words: &["le", "la", "les", "des", "du", "et", "est", "une", "un", "que", "qui", "pas", "pour", "dans", "avec", "sur", "ce", "cette", "sont", "nous", "vous", "il", "elle", "au", "aux", "mais", "été", "être", "ne", "se", "en", "de", "son"],
        letters: "àâæçèéêëîïôœùûÿ",
    },
    Language {
        code: "ga",
        name: "Irish",
        languagetool: Some("ga-IE"),
        words: &["agus", "an", "na", "is", "ar", "le", "ag", "i", "ní", "go", "sé", "sí", "tá", "bhí", "atá", "seo", "sin", "don", "chun", "leis", "mar", "ach", "nó", "ó", "faoi", "aon"],
        letters: "áéíóú",
    },
    Language {
        code: "hr",
        name: "Croatian",
        languagetool: None,
        words: &["i", "je", "u", "na", "da", "se", "za", "su", "to", "od", "s", "ne", "kao", "ali", "bi", "biti", "koji", "koja", "koje", "po", "iz", "o", "k", "te", "ili", "sam", "on", "što", "jer", "ovo", "ovaj", "ova", "nije", "smo", "će"],
        letters: "čćđšž",
    },
    Language {
        code: "hu",
        name: "Hungarian",
        languagetool: None,
        words: &["a", "az", "és", "hogy", "nem", "egy", "is", "van", "meg", "de", "mint", "csak", "már", "ez", "azt", "ezt", "volt", "vagy", "még", "be", "ki", "fel", "kell", "lesz", "mert", "sem"],
        letters: "áéíóöőúüű",
    },
    Language {
        code: "it",
        name: "Italian",
        languagetool: Some("it"),
        words: &["il", "lo", "gli", "la", "le", "di", "del", "della", "che", "è", "e", "non", "per", "con", "una", "un", "sono", "anche", "ma", "come", "più", "questo", "questa", "nel", "nella", "alla", "al", "dei", "delle", "si", "ci", "ha", "hanno", "no", "su", "qui"],
        letters: "àèéìòù",
    },
    Language {
        code: "lt",
        name: "Lithuanian",
        languagetool: None,
        words: &["ir", "yra", "kad", "su", "iš", "į", "ar", "bet", "kaip", "tai", "jis", "ji", "buvo", "būti", "nuo", "už", "apie", "kuris", "taip", "dar", "mes", "jūs", "jo", "jos", "tik", "prie", "per", "ne", "o"],
        letters: "ąčęėįšųūž",
    },
    Language {
        code: "lv",
        name: "Latvian",
        languagetool: None,
        words: &["un", "ir", "ar", "uz", "par", "no", "kas", "ka", "bet", "arī", "vai", "tas", "tā", "nav", "lai", "to", "pie", "kā", "šo", "šī", "viņš", "mēs", "jūs", "būt", "bija", "tikai", "līdz"],
        letters: "āčēģīķļņšūž",
    },
    Language {
        code: "mt",
        name: "Maltese",
        languagetool: None,
        words: &["il", "u", "li", "ta", "fil", "tal", "għal", "minn", "huwa", "hija", "kien", "jew", "biex", "ma", "mhux", "dan", "din", "dawn", "ukoll", "fuq", "bħala", "imma", "jkun", "għandu"],
        letters: "ċġħżàèìòù",
    },
    Language {
        code: "nl",
        name: "Dutch",
        languagetool: Some("nl"),
        words: &["de", "het", "een", "en", "van", "is", "dat", "die", "niet", "op", "te", "met", "voor", "zijn", "wordt", "worden", "werden", "ook", "als", "maar", "er", "aan", "bij", "om", "naar", "nog", "wel", "dan", "wie", "den", "ik", "we", "ze", "hij", "deze", "dit", "in"],
        letters: "",
    },
    Language {
        code: "pl",
        name: "Polish",
        languagetool: Some("pl-PL"),
        words: &["i", "w", "z", "na", "nie", "się", "jest", "że", "to", "do", "o", "jak", "ale", "od", "po", "przez", "dla", "są", "być", "tak", "czy", "który", "która", "które", "oraz", "jego", "jej", "by", "on", "we", "ze", "tym", "tego"],
        letters: "ąćęłńóśźż",
    },
    Language {
        code: "pt",
        name: "Portuguese",
        languagetool: Some("pt-PT"),
        words: &["o", "os", "as", "da", "do", "dos", "das", "e", "é", "não", "um", "uma", "com", "em", "por", "para", "que", "se", "mais", "mas", "ao", "na", "no", "também", "são", "está", "foi", "ser", "isso", "este", "esta", "à", "de"],
        letters: "áâãàçéêíóôõú",
    },
    Language {
        code: "ro",
        name: "Romanian",
        languagetool: Some("ro-RO"),
        words: &["și", "şi", "în", "de", "la", "cu", "pe", "care", "este", "sunt", "un", "o", "nu", "să", "din", "pentru", "mai", "ce", "se", "a", "al", "ale", "lui", "are", "au", "fost", "dar", "sau", "prin", "această", "acest"],
        letters: "ăâîșțşţ",
    },
    Language {
        code: "sk",
        name: "Slovak",
        languagetool: Some("sk-SK"),
        words: &["a", "v", "sa", "na", "je", "že", "to", "s", "z", "do", "o", "ako", "ale", "pre", "sú", "by", "byť", "ktorý", "ktorá", "ktoré", "tiež", "nie", "jeho", "jej", "on", "k", "po", "od", "tak", "vo", "zo", "toto", "tento", "táto", "alebo", "však"],
        letters: "áäčďéíĺľňóôŕšťúýž",
    },
    Language {
        code: "sl",
        name: "Slovenian",
        languagetool: Some("sl-SI"),
        words: &["in", "je", "v", "na", "da", "se", "z", "s", "za", "so", "ki", "to", "pa", "ne", "tudi", "kot", "ali", "bi", "biti", "po", "od", "do", "o", "k", "iz", "pri", "ter", "sem", "ga", "on", "ni", "lahko", "bo", "tega"],
        letters: "čšž",
    },
    Language {
        code: "sv",
        name: "Swedish",
        languagetool: Some("sv"),
        words: &["och", "att", "det", "är", "en", "ett", "i", "på", "för", "med", "inte", "den", "de", "som", "har", "av", "jag", "vi", "kan", "till", "om", "men", "också", "var", "från", "eller", "dem", "sig", "ska", "vara"],
        letters: "åäö",
    },
];

/// The languages a new configuration writes in (the ones Emendo knew first).
pub const DEFAULT: &[&str] = &["de", "en"];

/// The EU language with this code ("de", "de-DE", "pt_PT").
pub fn by_code(code: &str) -> Option<&'static Language> {
    let base = code.split(['-', '_']).next().unwrap_or_default().to_lowercase();
    EU.iter().find(|language| language.code == base)
}

/// The languages for these codes, in the order of `EU`; unknown codes are
/// left out.
pub fn of(codes: &[String]) -> Vec<&'static Language> {
    EU.iter().filter(|language| codes.iter().any(|code| by_code(code).is_some_and(|other| other.code == language.code))).collect()
}

/// How a detection decides.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Margin {
    /// Most hints, more than any other language (at least one).
    Plurality,
    /// At least two hints, three times as many as any other language.
    Clear,
}

/// The language of `text` among `candidates`, when its words and letters say
/// so (see `Margin`); else `None`. A word in capitals ("AT 73-16") is a
/// code, not a word.
pub fn detect(text: &str, candidates: &[&'static Language], margin: Margin) -> Option<&'static Language> {
    let mut counts = vec![0usize; candidates.len()];
    for word in text.split(|c: char| !c.is_alphabetic()).filter(|word| !word.is_empty()) {
        if word.chars().count() > 1 && word.chars().all(char::is_uppercase) {
            continue;
        }
        let word = word.to_lowercase();
        let has_word: Vec<bool> = candidates.iter().map(|language| language.words.contains(&word.as_str())).collect();
        let only_word = has_word.iter().filter(|has| **has).count() == 1;
        for (index, language) in candidates.iter().enumerate() {
            let by_word = only_word && has_word[index];
            let by_letter = word.chars().any(|letter| {
                language.letters.contains(letter) && candidates.iter().enumerate().all(|(other, them)| other == index || !them.letters.contains(letter))
            });
            counts[index] += (by_word || by_letter) as usize;
        }
    }
    let (best, &most) = counts.iter().enumerate().max_by_key(|(_, count)| **count)?;
    let second = counts.iter().enumerate().filter(|(index, _)| *index != best).map(|(_, count)| *count).max().unwrap_or(0);
    let decided = match margin {
        Margin::Plurality => most > second,
        Margin::Clear => most >= 2 && most >= 3 * second,
    };
    decided.then(|| candidates[best])
}

#[cfg(test)]
mod tests {
    use super::*;

    fn all() -> Vec<&'static Language> {
        EU.iter().collect()
    }

    fn clear(text: &str) -> Option<&'static str> {
        detect(text, &all(), Margin::Clear).map(|language| language.code)
    }

    #[test]
    fn every_language_is_there_once() {
        assert_eq!(EU.len(), 24);
        for language in EU {
            assert_eq!(EU.iter().filter(|other| other.code == language.code).count(), 1, "{}", language.code);
            assert_eq!(by_code(language.code).map(|other| other.code), Some(language.code));
        }
        assert_eq!(by_code("pt_PT").map(|language| language.code), Some("pt"));
        assert_eq!(by_code("DE-at").map(|language| language.code), Some("de"));
        assert!(by_code("ca").is_none());
    }

    #[test]
    fn tells_the_languages_apart() {
        let samples = [
            ("bg", "Това е кратък текст, който се използва за проверка на езика и на правописа."),
            ("cs", "Tohle je krátký text, který se používá pro kontrolu jazyka, a není to nic složitého."),
            ("da", "Det er en kort tekst, som vi bruger til at teste sproget, og den er ikke lang."),
            ("de", "Das ist ein kurzer Text, der für die Prüfung der Sprache verwendet wird."),
            ("el", "Αυτό είναι ένα σύντομο κείμενο που χρησιμοποιείται για τον έλεγχο της γλώσσας."),
            ("en", "This is a short text that we use to check the language of the document."),
            ("es", "Este es un texto corto que se usa para comprobar el idioma y la ortografía."),
            ("et", "See on lühike tekst, mida kasutatakse keele kontrollimiseks, ja see ei ole pikk."),
            ("fi", "Tämä on lyhyt teksti, jota käytetään kielen tarkistamiseen, ja se ei ole pitkä."),
            ("fr", "Ceci est un court texte qui est utilisé pour vérifier la langue et le style."),
            ("ga", "Is téacs gearr é seo agus tá sé in úsáid chun an teanga a sheiceáil."),
            ("hr", "Ovo je kratak tekst koji se koristi za provjeru jezika i nije dugačak."),
            ("hu", "Ez egy rövid szöveg, amelyet a nyelv ellenőrzésére használunk, és nem hosszú."),
            ("it", "Questo è un breve testo che viene usato per controllare la lingua e lo stile."),
            ("lt", "Tai yra trumpas tekstas, kuris naudojamas kalbai patikrinti, ir jis nėra ilgas."),
            ("lv", "Tas ir īss teksts, ko izmanto valodas pārbaudei, un tas nav garš."),
            ("mt", "Dan huwa test qasir li jintuża biex tiġi ċċekkjata l-lingwa, u mhux twil."),
            ("nl", "Dit is een korte tekst die wordt gebruikt om de taal te controleren en het is niet lang."),
            ("pl", "To jest krótki tekst, który jest używany do sprawdzania języka i nie jest długi."),
            ("pt", "Este é um texto curto que é usado para verificar a língua e não é longo."),
            ("ro", "Acesta este un text scurt care este folosit pentru a verifica limba și nu este lung."),
            ("sk", "Toto je krátky text, ktorý sa používa na kontrolu jazyka, a nie je dlhý."),
            ("sl", "To je kratko besedilo, ki ga lahko uporabimo za preverjanje jezika, in ni dolgo."),
            ("sv", "Det här är en kort text som används för att kontrollera språket och den är inte lång."),
        ];
        let wrong: Vec<_> = samples.iter().filter(|(code, text)| clear(text) != Some(*code)).map(|(code, text)| (*code, clear(text), *text)).collect();
        assert!(wrong.is_empty(), "{wrong:#?}");
    }

    #[test]
    fn says_nothing_without_a_clear_hint() {
        assert_eq!(clear("Hallo"), None);
        assert_eq!(clear("AT 73-16, AT 73-18"), None);
        assert_eq!(clear("Please do so until December."), None);
    }

    #[test]
    fn a_word_of_two_candidates_counts_for_neither() {
        let dutch_german = of(&["de".into(), "nl".into()]);
        // "die" is German and Dutch: alone it settles nothing between them.
        assert_eq!(detect("die", &dutch_german, Margin::Plurality), None);
        let german_english = of(&["de".into(), "en".into()]);
        assert_eq!(detect("die", &german_english, Margin::Plurality).map(|language| language.code), Some("de"));
    }
}
