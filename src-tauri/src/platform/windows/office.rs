//! Word and Outlook: writing replacements through Word's object model.
//!
//! The document's `_WwG` window hands out its Word `Window` object
//! (`OBJID_NATIVEOM`), as PowerPoint's does. `Document.Range(start, end)`
//! counts UTF-16 units from 0 like the text Emendo reads through UIA, as long
//! as nothing hidden (field codes, tracked deletions) lies before the segment:
//! each segment is read once and compared, and when one differs the caller
//! types instead.
//!
//! A change is written with `Range.Text` assignments. Word replaces a selected
//! paragraph mark like any other character (typed keys leave it in Outlook),
//! applies no AutoCorrect, needs neither the keyboard focus nor the clipboard,
//! and gives the new text the formatting of the text it replaces. All
//! assignments go into one undo record (`UndoRecord`), so one Ctrl+Z takes back
//! the whole change, the suggestions of a selection included: they come here
//! together.
//!
//! Outlook's editor answers every call that follows a change about 150 ms late
//! (Word: about 10 ms), however small the change; before the first change a
//! call takes under a millisecond. So everything is read and checked first;
//! the changed words of a paragraph are then written in one assignment where
//! the text from the first to the last looks the same throughout (one each
//! otherwise), and each segment is read once at the end.

use std::time::Instant;

use windows::{
    core::BSTR,
    Win32::{
        Foundation::HWND,
        System::{Com::IDispatch, Variant::VARIANT},
    },
};

use super::powerpoint::{document_window, float, get, int, object, put, text};
use super::replace::Hunk;
use crate::i18n::t;

/// The name of the undo entry in Word's Edit › Undo list.
const UNDO_NAME: &str = "Emendo";

/// `wdUndefined`: a property that differs within a range.
const UNDEFINED: f64 = 9_999_999.0;

/// What would be lost if text holding it were written over in one piece.
const KEPT: [&str; 8] = ["Hyperlinks", "Fields", "InlineShapes", "Comments", "Footnotes", "Endnotes", "Bookmarks", "ContentControls"];

/// Character formatting that a single assignment would make uniform.
const FONT: [&str; 12] = [
    "Size",
    "Bold",
    "Italic",
    "Underline",
    "Color",
    "StrikeThrough",
    "DoubleStrikeThrough",
    "Superscript",
    "Subscript",
    "Hidden",
    "SmallCaps",
    "AllCaps",
];

/// The Word `Document` of a `_WwG` window.
fn document(grid: isize) -> Option<IDispatch> {
    let window = document_window(HWND(grid as *mut std::ffi::c_void))?;
    object(&window, "Document").ok()
}

/// Whether the document of `grid` holds tracked changes; `None` without an
/// object model.
pub fn has_revisions(grid: isize) -> Option<bool> {
    let document = document(grid)?;
    Some(int(&object(&document, "Revisions").ok()?, "Count").ok()? > 0)
}

/// `Document.Range(start, end)`, in UTF-16 units from 0.
fn range(document: &IDispatch, start: usize, end: usize) -> windows::core::Result<IDispatch> {
    IDispatch::try_from(&get(document, "Range", &[VARIANT::from(start as i32), VARIANT::from(end as i32)])?)
}

fn units(range: &IDispatch) -> Option<Vec<u16>> {
    Some(text(range).ok()?.encode_utf16().collect())
}

fn flag(object: &IDispatch, name: &str) -> Option<bool> {
    bool::try_from(&get(object, name, &[]).ok()?).ok()
}

/// The application's `UndoRecord`.
fn undo_record(document: &IDispatch) -> Option<IDispatch> {
    object(&object(document, "Application").ok()?, "UndoRecord").ok()
}

/// Opens this change's undo record: whether it is open. One left open (a run
/// that did not finish) is closed first, so this change is a step of its own.
fn start_record(undo: Option<&IDispatch>) -> bool {
    let Some(undo) = undo else {
        return false;
    };
    if flag(undo, "IsRecordingCustomRecord") == Some(true) {
        log!("[emendo] replace-object-model closing an undo record left open");
        end_record(undo);
    }
    get(undo, "StartCustomRecord", &[VARIANT::from(UNDO_NAME)]).is_ok()
}

fn end_record(undo: &IDispatch) {
    let _ = get(undo, "EndCustomRecord", &[]);
}

/// Ends a paragraph, a table cell, a line or a page.
fn is_break(unit: u16) -> bool {
    matches!(unit, 0x0D | 0x07 | 0x0B | 0x0C)
}

/// Whether `start..end` can be written over in one piece: its characters are
/// formatted alike and it holds nothing an assignment would drop.
fn uniform(document: &IDispatch, start: usize, end: usize) -> bool {
    let Ok(span) = range(document, start, end) else {
        return false;
    };
    let Ok(font) = object(&span, "Font") else {
        return false;
    };
    let empty = |name: &str| object(&span, name).and_then(|items| int(&items, "Count")).is_ok_and(|count| count == 0);
    let defined = |object: &IDispatch, name: &str| float(object, name).is_ok_and(|value| value != UNDEFINED);
    KEPT.into_iter().all(empty)
        && get(&font, "Name", &[]).ok().and_then(|name| BSTR::try_from(&name).ok()).is_some_and(|name| !name.is_empty())
        && FONT.into_iter().all(|name| defined(&font, name))
        && ["HighlightColorIndex", "LanguageID"].into_iter().all(|name| defined(&span, name))
}

/// One segment to change: it reads `segment` at `segment_start` and is to
/// read `expected`; `hunks` (absolute offsets, first to last) are the changed
/// parts.
pub struct Change<'a> {
    pub segment_start: usize,
    pub segment: &'a [u16],
    pub hunks: &'a [Hunk],
    pub expected: &'a [u16],
}

/// One assignment: `start..end` becomes `text`.
struct Write {
    start: usize,
    end: usize,
    text: Vec<u16>,
}

/// The assignments for `change`: the hunks of a paragraph as one where
/// `merge` and the text from the first to the last is `uniform`.
fn writes(document: &IDispatch, change: &Change, merge: bool) -> Vec<Write> {
    let old = |start: usize, end: usize| &change.segment[start - change.segment_start..end - change.segment_start];
    let plain = |hunk: &Hunk| !old(hunk.start, hunk.end).iter().chain(&hunk.text).copied().any(is_break);
    // Runs of hunks with no break in or between them.
    let mut runs: Vec<Vec<&Hunk>> = Vec::new();
    for hunk in change.hunks {
        let joins = runs.last().and_then(|run| run.last()).is_some_and(|last| {
            plain(last) && plain(hunk) && !old(last.end, hunk.start).iter().copied().any(is_break)
        });
        match runs.last_mut() {
            Some(run) if joins => run.push(hunk),
            _ => runs.push(vec![hunk]),
        }
    }
    // A run that is not uniform (a bold word, a link) is halved until its
    // pieces are, or single hunks.
    fn split(document: &IDispatch, run: &[&Hunk], old: &dyn Fn(usize, usize) -> Vec<u16>, merge: bool, result: &mut Vec<Write>) {
        let (first, last) = (run[0], run[run.len() - 1]);
        if run.len() == 1 || !merge {
            result.extend(run.iter().map(|hunk| Write { start: hunk.start, end: hunk.end, text: hunk.text.clone() }));
        } else if uniform(document, first.start, last.end) {
            let mut text = Vec::new();
            for (index, hunk) in run.iter().enumerate() {
                text.extend_from_slice(&hunk.text);
                if let Some(next) = run.get(index + 1) {
                    text.extend(old(hunk.end, next.start));
                }
            }
            result.push(Write { start: first.start, end: last.end, text });
        } else {
            let (before, after) = run.split_at(run.len() / 2);
            split(document, before, old, merge, result);
            split(document, after, old, merge, result);
        }
    }
    let mut result = Vec::new();
    for run in runs {
        split(document, &run, &|start, end| old(start, end).to_vec(), merge, &mut result);
    }
    result
}

/// How a replacement through the object model ended.
pub enum Outcome {
    /// Written and read back.
    Written { writes: usize },
    /// Nothing written: no object model, or it does not count a segment as
    /// UIA does. The caller types instead.
    Unavailable(&'static str),
    /// Something was written, but a segment does not read as expected.
    Failed(String),
}

/// Writes `changes` (segments that do not overlap) into the document of
/// `grid`, as one undo step.
pub fn replace(grid: isize, changes: &[Change]) -> Outcome {
    let started = Instant::now();
    let Some(document) = document(grid) else {
        return Outcome::Unavailable("no-object-model");
    };
    let found = started.elapsed();
    for change in changes {
        let Ok(span) = range(&document, change.segment_start, change.segment_start + change.segment.len()) else {
            return Outcome::Unavailable("no-range");
        };
        if units(&span).as_deref() != Some(change.segment) {
            // Hidden text before the segment, or a field inside it.
            return Outcome::Unavailable("offsets-differ");
        }
    }
    let checked = started.elapsed();
    // Tracked changes: only the changed words are marked as changed.
    let merge = flag(&document, "TrackRevisions") == Some(false);
    let mut writes: Vec<Write> = changes.iter().flat_map(|change| writes(&document, change, merge)).collect();
    // Last to first: earlier offsets stay valid.
    writes.sort_by(|a, b| b.start.cmp(&a.start));
    let planned = started.elapsed();
    let undo = undo_record(&document);
    let recording = start_record(undo.as_ref());
    let mut written = 0;
    for write in &writes {
        let part = range(&document, write.start, write.end);
        if !part.is_ok_and(|part| put(&part, "Text", VARIANT::from(BSTR::from_wide(&write.text))).is_ok()) {
            break;
        }
        written += 1;
    }
    let wrote = started.elapsed();
    if recording {
        end_record(undo.as_ref().expect("recording"));
    }
    let failure = if written < writes.len() {
        Some("write")
    } else {
        // Each segment where it is now: moved by the changes before it.
        let moved = |change: &Change| -> usize {
            let shift: isize = changes
                .iter()
                .filter(|other| other.segment_start < change.segment_start)
                .map(|other| other.expected.len() as isize - other.segment.len() as isize)
                .sum();
            (change.segment_start as isize + shift) as usize
        };
        let reads = |change: &&Change| {
            let start = moved(change);
            range(&document, start, start + change.expected.len()).ok().and_then(|span| units(&span)).as_deref()
                == Some(change.expected)
        };
        (!changes.iter().all(|change| reads(&change))).then_some("read-back")
    };
    log!(
        "[emendo] replace-object-model timing document={found:?} check={:?} plan={:?} write={:?} read={:?} segments={} parts={} writes={} undo={recording}",
        checked - found,
        planned - checked,
        wrote - planned,
        started.elapsed() - wrote,
        changes.len(),
        changes.iter().map(|change| change.hunks.len()).sum::<usize>(),
        writes.len(),
    );
    match failure {
        None => Outcome::Written { writes: writes.len() },
        // Nothing changed yet (a protected document, say): typed instead.
        Some(_) if written == 0 => Outcome::Unavailable("not-writable"),
        Some(reason) => {
            log!("[emendo] replace-object-model failed reason={reason} written={written} of {}", writes.len());
            Outcome::Failed(t("fix.rejected"))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::platform::windows::replace::{replace_in_word, segment_edits, Edit};
    use crate::platform::Fix;

    fn whole_text(document: &IDispatch) -> Vec<u16> {
        units(&object(document, "Content").unwrap()).unwrap()
    }

    fn undo_once(document: &IDispatch) {
        get(document, "Undo", &[VARIANT::from(1)]).unwrap();
    }

    /// The suggestions as `fixPlan` lists them: back to front, each with the
    /// segment's text by then.
    fn plan(segment_start: usize, text: &str, pairs: &[(&str, &str)]) -> Vec<Fix> {
        let units: Vec<u16> = text.encode_utf16().collect();
        let mut found: Vec<(usize, usize, &str)> = pairs
            .iter()
            .filter_map(|(old, new)| {
                let at = text.find(old)?;
                let start = text[..at].encode_utf16().count();
                Some((start, start + old.encode_utf16().count(), *new))
            })
            .collect();
        found.sort_by(|a, b| b.0.cmp(&a.0));
        let mut now = units;
        found
            .into_iter()
            .map(|(start, end, new)| {
                let fix = Fix {
                    segment_start,
                    segment_text: String::from_utf16_lossy(&now),
                    start,
                    end,
                    replacement: new.to_string(),
                };
                now.splice(start..end, new.encode_utf16());
                fix
            })
            .collect()
    }

    /// Against a live Word or Outlook document: `EMENDO_LIVE_GRID` is its
    /// `_WwG` window (decimal). Applies suggestions to its last paragraph as
    /// "Verbessern" does, then rewrites it as three paragraphs, each in one
    /// undo step.
    /// `cargo test --release --lib live_word -- --ignored --nocapture`
    #[test]
    #[ignore]
    fn live_word() {
        let grid: isize = std::env::var("EMENDO_LIVE_GRID").expect("EMENDO_LIVE_GRID").parse().unwrap();
        unsafe {
            let _ = windows::Win32::System::Com::CoInitializeEx(None, windows::Win32::System::Com::COINIT_MULTITHREADED);
        }
        let document = document(grid).expect("object model");
        let original = whole_text(&document);
        let text = String::from_utf16_lossy(&original);
        // The last paragraph, without its mark.
        let body = text.trim_end_matches('\r');
        let start = body.rfind('\r').map_or(0, |at| at + 1);
        let paragraph = &body[start..];
        let segment_start = body[..start].encode_utf16().count();
        let fixes = plan(
            segment_start,
            paragraph,
            &[
                ("abgenomen ,", "abgenommen,"),
                ("fur ", "für "),
                ("Rükgang", "Rückgang"),
                ("Länder deutlich", "Ländern deutlich"),
                (" ,was", ", was"),
                ("einschrenkt", "einschränkt"),
                ("ausserdem", "außerdem"),
                ("verläsliche", "verlässliche"),
                ("Flache", "Fläche"),
            ],
        );
        assert!(!fixes.is_empty(), "the test paragraph has no known errors");
        let edits = segment_edits(&fixes).expect("the fixes chain");
        assert_eq!(edits.len(), 1);
        let corrected = edits[0].replacement.clone();
        let started = Instant::now();
        let result = replace_in_word(grid, &edits);
        println!("improve: {} fixes, result={:?} in {:?}", fixes.len(), result.as_ref().map(|r| r.is_ok()), started.elapsed());
        assert!(matches!(result, Some(Ok(()))));
        let after = String::from_utf16_lossy(&whole_text(&document));
        assert!(after.contains(&corrected), "corrected paragraph not found");
        // EMENDO_LIVE_BOLD: a word set in bold between two fixes stays bold,
        // and only it.
        if let Ok(word) = std::env::var("EMENDO_LIVE_BOLD") {
            let at = after.find(&format!(" {word} ")).expect("bold word") + 1;
            let start = after[..at].encode_utf16().count();
            let end = start + word.encode_utf16().count();
            let bold = |start: usize, end: usize| float(&object(&range(&document, start, end).unwrap(), "Font").unwrap(), "Bold").unwrap();
            assert_eq!((bold(start - 1, start), bold(start, end), bold(end, end + 1)), (0.0, -1.0, 0.0), "the bold word moved");
            println!("improve: '{word}' still bold, its neighbours not");
        }
        undo_once(&document);
        assert_eq!(whole_text(&document), original, "one Undo did not restore the original");
        println!("improve: one Undo restored the original");

        let rewrite = "Erster neuer Absatz.\nZweiter neuer Absatz.\nDritter neuer Absatz.";
        let segment: Vec<u16> = paragraph.encode_utf16().collect();
        let edit = Edit { segment_start, start: 0, end: segment.len(), segment, replacement: rewrite.to_string(), whole: true };
        let started = Instant::now();
        let result = replace_in_word(grid, &[edit]);
        println!("rewrite: result={:?} in {:?}", result.as_ref().map(|r| r.is_ok()), started.elapsed());
        assert!(matches!(result, Some(Ok(()))));
        let after = String::from_utf16_lossy(&whole_text(&document));
        assert!(after.contains("Erster neuer Absatz.\rZweiter neuer Absatz.\rDritter neuer Absatz."));
        undo_once(&document);
        assert_eq!(whole_text(&document), original, "one Undo did not restore the original");
        println!("rewrite: one Undo restored the original");
    }
}