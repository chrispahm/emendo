//! Pure text helpers shared by the platform adapters. All offsets are UTF-16
//! code units, the unit of the platform contract (and of JavaScript strings).

use super::Segment;

/// Fields up to this length (UTF-16) are read and sent whole; longer ones
/// only expose the paragraph around the caret until a full check is asked for.
pub const FULL_TEXT_LIMIT: usize = 50_000;
/// Large fields: text read beyond the visible range, so the paragraphs cut
/// by the screen edges are complete…
pub const VISIBLE_MARGIN: usize = 2_000;
/// …and at most this much (zoomed-out views can show many pages).
pub const VISIBLE_LIMIT: usize = 30_000;

pub fn is_paragraph_separator(unit: u16) -> bool {
    // \n, \r (Word paragraphs), \u{7} (Word table cell end), \u{c} (page
    // break), U+2029 paragraph separator.
    matches!(unit, 0x0A | 0x0D | 0x07 | 0x0C | 0x2029)
}

pub fn utf16_slice(text: &str, start: usize, length: usize) -> Option<String> {
    let units: Vec<u16> = text.encode_utf16().collect();
    let end = start.checked_add(length)?;
    (end <= units.len()).then(|| String::from_utf16_lossy(&units[start..end]))
}

/// The paragraph containing `caret`, from `window` (text starting at
/// `window_start` in the field). Offsets are UTF-16.
pub fn paragraph_around(window: &str, window_start: usize, caret: usize) -> Segment {
    let units: Vec<u16> = window.encode_utf16().collect();
    let local = caret.saturating_sub(window_start).min(units.len());
    let start = units[..local]
        .iter()
        .rposition(|&unit| is_paragraph_separator(unit))
        .map_or(0, |index| index + 1);
    let end = units[local..]
        .iter()
        .position(|&unit| is_paragraph_separator(unit))
        .map_or(units.len(), |index| local + index);
    Segment {
        start: window_start + start,
        text: String::from_utf16_lossy(&units[start..end]),
    }
}

/// The whole paragraphs of `window` (text starting at `window_start`): a
/// paragraph cut at either edge is dropped, unless that edge is the start or
/// end of the field. Offsets are UTF-16.
pub fn whole_paragraphs(window: &str, window_start: usize, field_length: usize) -> Option<Segment> {
    let units: Vec<u16> = window.encode_utf16().collect();
    let first = if window_start == 0 {
        0
    } else {
        units.iter().position(|&unit| is_paragraph_separator(unit))? + 1
    };
    let last = if window_start + units.len() >= field_length {
        units.len()
    } else {
        units.iter().rposition(|&unit| is_paragraph_separator(unit))?
    };
    (first < last).then(|| Segment {
        start: window_start + first,
        text: String::from_utf16_lossy(&units[first..last]),
    })
}

/// How far around its expected position a suggestion's text is searched for
/// when the field's text moved (UTF-16 units).
pub const RELOCATE_WINDOW: usize = 600;

/// Offset of the occurrence of `needle` in `window` (which starts at
/// `window_start`) closest to `expected`, in UTF-16 units.
pub fn nearest_occurrence(window: &str, window_start: usize, needle: &str, expected: usize) -> Option<usize> {
    if needle.is_empty() {
        return None;
    }
    window
        .match_indices(needle)
        .map(|(byte, _)| window_start + window[..byte].encode_utf16().count())
        .min_by_key(|start| start.abs_diff(expected))
}

/// Where `text` actually is in the field (`units`, its whole text): at
/// `start` if it still reads so, else the nearest occurrence around it.
/// Underlines must never land on other text.
#[cfg_attr(not(windows), allow(dead_code))] // macOS reads ranges instead (`locate`).
pub fn relocate(units: &[u16], start: usize, text: &str) -> Option<usize> {
    let needle: Vec<u16> = text.encode_utf16().collect();
    if needle.is_empty() {
        return None;
    }
    if units.get(start..start + needle.len()) == Some(&needle[..]) {
        return Some(start);
    }
    let from = start.saturating_sub(RELOCATE_WINDOW).min(units.len());
    let to = (start + needle.len() + RELOCATE_WINDOW).min(units.len());
    // A window edge inside an emoji becomes one U+FFFD: still one unit, so
    // the offsets stay right.
    let window = String::from_utf16_lossy(&units[from..to]);
    nearest_occurrence(&window, from, text, start)
}

/// Whether a field label, placeholder or id names a user name, e-mail address,
/// password or one-time code.
pub fn login_label(label: &str) -> bool {
    const PARTS: [&str; 15] = [
        "username", "user name", "user id", "userid", "benutzer", "email", "e-mail", "login", "log in",
        "sign in", "signin", "anmelde", "passw", "kennwort", "passcode",
    ];
    const CODES: [&str; 6] = ["one-time", "one_time", "verification code", "bestätigungscode", "sicherheitscode", "2fa"];
    const WORDS: [&str; 3] = ["pin", "otp", "tan"];
    let label = label.to_lowercase();
    PARTS.iter().chain(&CODES).any(|part| label.contains(part))
        || label.split(|c: char| !c.is_alphanumeric()).any(|word| WORDS.contains(&word))
}

/// Where the text read back from a field first differs from the text
/// expected after a replacement, for the log: the offset, the offset from
/// the start of the part just written (`part_start`), and what is there on
/// each side — "letter", "digit", "end", or the code point of anything else
/// (spaces, punctuation, paragraph marks), so the log names an AutoCorrect
/// quote or a lost paragraph mark without holding any of the user's text.
#[cfg_attr(not(windows), allow(dead_code))] // Windows reads back what it typed.
pub fn mismatch(expected: &[u16], read: &[u16], part_start: usize) -> String {
    let Some(at) = (0..expected.len().max(read.len())).find(|&i| expected.get(i) != read.get(i)) else {
        return "same".into();
    };
    let describe = |unit: Option<&u16>| match unit {
        None => "end".to_string(),
        Some(&unit) => match char::from_u32(u32::from(unit)) {
            Some(c) if c.is_alphabetic() => "letter".into(),
            Some(c) if c.is_numeric() => "digit".into(),
            _ => format!("U+{unit:04X}"),
        },
    };
    format!(
        "at={at} in_part={} expected={} got={}",
        at as i64 - part_start as i64,
        describe(expected.get(at)),
        describe(read.get(at))
    )
}

#[cfg(test)]
mod tests {
    use super::{login_label, mismatch, nearest_occurrence, paragraph_around, relocate, utf16_slice, whole_paragraphs};

    fn units(text: &str) -> Vec<u16> {
        text.encode_utf16().collect()
    }

    #[test]
    fn mismatch_names_where_and_what_differs_without_the_text() {
        // Word's AutoCorrect turned the typed apostrophe into ’.
        let line = mismatch(&units("Das ist Peter's Haus."), &units("Das ist Peter’s Haus."), 8);
        assert_eq!(line, "at=13 in_part=5 expected=U+0027 got=U+2019");
        // Letters and digits say only what they are.
        assert_eq!(mismatch(&units("Das ist gut."), &units("Das ist Gut."), 0), "at=8 in_part=8 expected=letter got=letter");
        assert_eq!(mismatch(&units("1980 bis 2020"), &units("1980 bis 2021"), 9), "at=12 in_part=3 expected=digit got=digit");
        // The field ends early, or holds more.
        assert_eq!(mismatch(&units("Ein Satz.\r"), &units("Ein Satz."), 0), "at=9 in_part=9 expected=U+000D got=end");
        assert_eq!(mismatch(&units("Ein Satz."), &units("Ein Satz. "), 0), "at=9 in_part=9 expected=end got=U+0020");
        // Before the part: negative.
        assert_eq!(mismatch(&units("ab"), &units("xb"), 1), "at=0 in_part=-1 expected=letter got=letter");
        assert_eq!(mismatch(&units("same"), &units("same"), 0), "same");
    }

    #[test]
    fn relocates_a_span_whose_text_moved() {
        let units: Vec<u16> = "Ein 😀 Fehlre hier, noch ein Fehlre.".encode_utf16().collect();
        // Still where it was.
        assert_eq!(relocate(&units, 7, "Fehlre"), Some(7));
        // Two units inserted before it: found again nearby.
        assert_eq!(relocate(&units, 5, "Fehlre"), Some(7));
        // The nearest of two occurrences.
        assert_eq!(relocate(&units, 27, "Fehlre"), Some(29));
        assert_eq!(relocate(&units, 7, "fehlt"), None);
        assert_eq!(relocate(&units, 100, "Fehlre"), Some(29));
        assert_eq!(relocate(&units, 7, ""), None);
    }

    #[test]
    fn relocates_to_the_nearest_occurrence() {
        let window = "das Haus und das Haus und das Haus";
        // Occurrences at 0, 13 and 26; the one closest to 15 is 13.
        assert_eq!(nearest_occurrence(window, 1000, "das Haus", 1015), Some(1013));
        assert_eq!(nearest_occurrence(window, 1000, "fehlt", 1015), None);
        assert_eq!(nearest_occurrence("😀 das", 0, "das", 0), Some(3));
    }

    #[test]
    fn recognises_login_labels() {
        for label in [
            "Email or phone",
            "E-Mail-Adresse",
            "login_field",
            "Benutzername",
            "Username",
            "Passwort",
            "Enter your PIN",
            "Bestätigungscode",
            "one-time-code",
            "Anmeldename",
        ] {
            assert!(login_label(label), "{label}");
        }
        for label in ["Message #general", "Betreff", "Subject", "Search", "Kommentar", "Spinning", "Shopping list"] {
            assert!(!login_label(label), "{label}");
        }
    }

    #[test]
    fn slices_by_utf16_offsets() {
        assert_eq!(utf16_slice("a😀b", 1, 2).as_deref(), Some("😀"));
        assert_eq!(utf16_slice("a😀b", 3, 1).as_deref(), Some("b"));
        assert_eq!(utf16_slice("abc", 2, 2), None);
    }

    #[test]
    fn finds_the_paragraph_around_the_caret() {
        let text = "Erster Absatz.\rZweiter Absatz hier.\rDritter.";
        let second = paragraph_around(text, 0, 20);
        assert_eq!((second.start, second.text.as_str()), (15, "Zweiter Absatz hier."));
        // Caret at the very end of a paragraph (just before the separator).
        assert_eq!(paragraph_around(text, 0, 35).text, "Zweiter Absatz hier.");
        assert_eq!(paragraph_around(text, 0, 0).text, "Erster Absatz.");
        assert_eq!(paragraph_around(text, 0, 44).text, "Dritter.");
    }

    #[test]
    fn paragraph_offsets_include_the_window_start_and_count_utf16() {
        // "😀" is two UTF-16 units; Word table cells end with \u{7}.
        let window = "a😀b\u{7}Zelle zwei\nnext";
        let cell = paragraph_around(window, 1000, 1007);
        assert_eq!((cell.start, cell.text.as_str()), (1005, "Zelle zwei"));
    }

    #[test]
    fn visible_window_keeps_only_whole_paragraphs() {
        // Cut at both edges: the partial first and last paragraphs go.
        let window = "ende.\rGanz 😀 drin.\rAuch drin.\ram Anf";
        let inner = whole_paragraphs(window, 500, 10_000).expect("whole paragraphs");
        assert_eq!((inner.start, inner.text.as_str()), (506, "Ganz 😀 drin.\rAuch drin."));
        // At the start and end of the field nothing is cut.
        let all = whole_paragraphs("Erster.\rZweiter", 0, 15).expect("whole field");
        assert_eq!((all.start, all.text.as_str()), (0, "Erster.\rZweiter"));
        // No separator inside a cut window: nothing whole to check.
        assert!(whole_paragraphs("mitten im Absatz", 100, 10_000).is_none());
    }
}
