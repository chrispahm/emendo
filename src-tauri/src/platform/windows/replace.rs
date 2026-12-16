//! Applying a suggestion (plan, step 4.3; spec, section 5 and finding 11).
//!
//! For a suggestion only what changes is written: the original and the
//! replacement are compared word by word, and each changed part (a hunk) is
//! replaced on its own, from the last to the first, so the offsets of the
//! earlier ones stay valid. Retyping a whole paragraph would take Word
//! seconds and lose the formatting, footnote marks and fields inside it.
//!
//! A rewrite (`Edit::whole`) replaces the selection as a whole, as on macOS:
//! undone in one step, and not dozens of typed parts that each have to read
//! back. Typed over, Word and Outlook keep a selected paragraph mark and
//! apply AutoCorrect, so outside classic edit controls it is pasted
//! (`clipboard`), with typing as the fallback.
//!
//! Each hunk is selected through UIA and checked to read the original text.
//! Then classic edit controls (Win32 `Edit`, RichEdit: Notepad) get
//! `EM_REPLACESEL`, which the system marshals across processes and which
//! is undoable; everything else (Word, Chromium, Firefox, Qt) gets the
//! replacement as typed keys (`SendInput`, `KEYEVENTF_UNICODE`), which keeps
//! Word's formatting and undoes in one step. Typed keys go wherever the
//! keyboard focus is, so the field's window must be in front and the field
//! focused first, and the result is read back before the caret is put back.
//!
//! Word for the web is different again: it ignores a selection made through
//! UIA, so a fix is pasted there over what the user has selected
//! (`replace_in_office_web`).
//!
//! All of it runs on the UIA thread (one job), so the monitor does not poll
//! the field while it changes.

use std::{
    thread,
    time::{Duration, Instant},
};

use windows::{
    core::PCWSTR,
    Win32::{
        Foundation::{HWND, LPARAM, WPARAM},
        UI::{
            Accessibility::{IUIAutomationTextRange, TextPatternRangeEndpoint_End, TextPatternRangeEndpoint_Start},
            Input::KeyboardAndMouse::{
                SendInput, INPUT, INPUT_0, INPUT_KEYBOARD, KEYBDINPUT, KEYBD_EVENT_FLAGS, KEYEVENTF_KEYUP,
                KEYEVENTF_UNICODE, VIRTUAL_KEY, VK_CONTROL, VK_DELETE, VK_RETURN, VK_TAB, VK_V,
            },
            WindowsAndMessaging::{
                GetClassNameW, GetForegroundWindow, IsWindow, SendMessageTimeoutW, SetForegroundWindow,
                SMTO_ABORTIFHUNG, WM_GETTEXT, WM_GETTEXTLENGTH,
            },
        },
    },
};

use super::clipboard;
use super::office;
use super::ranges::start_point;
use super::word::{self, WordText};
use super::{bstr_text, first_selection, offset_of, range_text, to_wide, Field, Located, Uia};
use crate::i18n::t;
use crate::platform::text::{delivery, is_office_web, mismatch, paste_over, reads_like, utf16_slice, Delivery};
use crate::platform::Fix;

/// `EM_REPLACESEL`.
const EM_REPLACESEL: u32 = 0x00C2;
/// Pause between checks while waiting for the app.
const STEP: Duration = Duration::from_millis(25);
/// Longest texts (in tokens) compared word by word; longer ones only lose
/// their common start and end.
const DIFF_LIMIT: usize = 2_000;
/// Checks (`STEP` apart) for Word for the web to show what was pasted.
const OFFICE_WEB_ATTEMPTS: usize = 100;

/// One suggestion: in the segment `segment` (UTF-16) at `segment_start`,
/// replace `start..end` (relative to the segment) by `replacement`.
#[derive(Clone)]
pub struct Edit {
    pub segment_start: usize,
    pub segment: Vec<u16>,
    pub start: usize,
    pub end: usize,
    pub replacement: String,
    /// A rewrite: `start..end` replaced in one step, not word by word.
    pub whole: bool,
}

/// One changed part: `start..end` of the text (UTF-16) becomes `text`.
#[derive(Debug, PartialEq)]
pub struct Hunk {
    pub start: usize,
    pub end: usize,
    pub text: Vec<u16>,
}

impl Edit {
    /// The changed parts as absolute offsets in the field, first to last.
    pub(super) fn hunks(&self) -> Vec<Hunk> {
        let replacement: Vec<u16> = self.replacement.encode_utf16().collect();
        let offset = self.segment_start + self.start;
        if self.whole {
            let same = self.segment[self.start..self.end] == replacement[..];
            return (!same)
                .then(|| Hunk { start: offset, end: self.segment_start + self.end, text: replacement })
                .into_iter()
                .collect();
        }
        hunks(&self.segment[self.start..self.end], &replacement)
            .into_iter()
            .map(|hunk| Hunk { start: hunk.start + offset, end: hunk.end + offset, ..hunk })
            .collect()
    }
}

/// How a character counts for the word-by-word comparison.
#[derive(PartialEq)]
enum Class {
    Word,
    Space,
    Other,
}

fn class(unit: u16) -> Class {
    match char::from_u32(unit as u32) {
        _ if (0xD800..0xE000).contains(&unit) => Class::Word,
        Some(ch) if ch.is_alphanumeric() || ch == '\'' || ch == '’' || ch == '-' => Class::Word,
        Some(' ' | '\t' | '\u{a0}' | '\u{202f}') => Class::Space,
        _ => Class::Other,
    }
}

/// Words, runs of spaces and single other characters (punctuation,
/// paragraph marks), as UTF-16 ranges.
fn tokens(text: &[u16]) -> Vec<(usize, usize)> {
    let mut tokens: Vec<(usize, usize)> = Vec::new();
    for (index, &unit) in text.iter().enumerate() {
        let kind = class(unit);
        match tokens.last_mut() {
            Some(last) if kind != Class::Other && class(text[last.0]) == kind => last.1 = index + 1,
            _ => tokens.push((index, index + 1)),
        }
    }
    tokens
}

/// Shrinks a hunk by what its old and new text have in common at the start
/// and the end ("alles" → "Alles" writes only "A"), without splitting a
/// surrogate pair.
fn trimmed(old: &[u16], start: usize, end: usize, new: &[u16]) -> Hunk {
    let (from, to) = (&old[start..end], new);
    let mut prefix = from.iter().zip(to).take_while(|(a, b)| a == b).count();
    while prefix > 0 && (0xD800..0xDC00).contains(&from[prefix - 1]) {
        prefix -= 1;
    }
    let mut suffix =
        from[prefix..].iter().rev().zip(to[prefix..].iter().rev()).take_while(|(a, b)| a == b).count();
    while suffix > 0 && (0xDC00..0xE000).contains(&from[from.len() - suffix]) {
        suffix -= 1;
    }
    Hunk { start: start + prefix, end: end - suffix, text: to[prefix..to.len() - suffix].to_vec() }
}

/// The changed parts that turn `old` into `new`, first to last, with offsets
/// in `old`: a longest common subsequence of tokens, each run of changed
/// tokens one hunk.
pub fn hunks(old: &[u16], new: &[u16]) -> Vec<Hunk> {
    if old == new {
        return Vec::new();
    }
    let (a, b) = (tokens(old), tokens(new));
    let token = |text: &[u16], (start, end): (usize, usize)| text[start..end].to_vec();
    let (a_text, b_text): (Vec<Vec<u16>>, Vec<Vec<u16>>) =
        (a.iter().map(|t| token(old, *t)).collect(), b.iter().map(|t| token(new, *t)).collect());
    if a.len() > DIFF_LIMIT || b.len() > DIFF_LIMIT {
        return vec![trimmed(old, 0, old.len(), new)];
    }
    // lengths[i][j]: common subsequence of a[i..] and b[j..].
    let width = b.len() + 1;
    let mut lengths = vec![0u16; (a.len() + 1) * width];
    for i in (0..a.len()).rev() {
        for j in (0..b.len()).rev() {
            lengths[i * width + j] = if a_text[i] == b_text[j] {
                lengths[(i + 1) * width + j + 1] + 1
            } else {
                lengths[(i + 1) * width + j].max(lengths[i * width + j + 1])
            };
        }
    }
    let position = |tokens: &[(usize, usize)], index: usize, length: usize| tokens.get(index).map_or(length, |t| t.0);
    let mut result = Vec::new();
    let (mut i, mut j) = (0, 0);
    let mut open: Option<(usize, usize)> = None;
    while i < a.len() || j < b.len() {
        if i < a.len() && j < b.len() && a_text[i] == b_text[j] {
            if let Some((from_a, from_b)) = open.take() {
                let (start, end) = (position(&a, from_a, old.len()), position(&a, i, old.len()));
                let text = &new[position(&b, from_b, new.len())..position(&b, j, new.len())];
                result.push(trimmed(old, start, end, text));
            }
            i += 1;
            j += 1;
            continue;
        }
        open.get_or_insert((i, j));
        if j < b.len() && (i == a.len() || lengths[i * width + j + 1] >= lengths[(i + 1) * width + j]) {
            j += 1;
        } else {
            i += 1;
        }
    }
    if let Some((from_a, from_b)) = open {
        let start = position(&a, from_a, old.len());
        result.push(trimmed(old, start, old.len(), &new[position(&b, from_b, new.len())..]));
    }
    result
}

/// Tries `check` up to `attempts` times, `STEP` apart.
fn soon(attempts: usize, mut check: impl FnMut() -> bool) -> bool {
    (0..attempts).any(|attempt| {
        if attempt > 0 {
            thread::sleep(STEP);
        }
        check()
    })
}

/// How long the app may take to show typed text: Word needs about a
/// millisecond per character.
fn typing_attempts(units: usize) -> usize {
    40 + units / 8
}

/// How long `replace` may take for a replacement of `units` UTF-16 units:
/// a rewrite may be pasted and then typed.
pub fn job_timeout(units: usize, whole: bool) -> Duration {
    let tries = if whole { 2 } else { 1 };
    Duration::from_secs(6) + STEP * (tries * typing_attempts(units)) as u32
}

/// Where a selection ends up after `span` (start, end) was replaced by
/// `inserted` units: unchanged before the span, shifted after it, at the end
/// of the replacement when it overlapped the span.
pub fn shift_selection(selection: (usize, usize), span: (usize, usize), inserted: usize) -> (usize, usize) {
    let (start, end) = selection;
    if end <= span.0 {
        selection
    } else if start >= span.1 {
        (start + inserted - (span.1 - span.0), end + inserted - (span.1 - span.0))
    } else {
        (span.0 + inserted, span.0 + inserted)
    }
}

/// `start..start + length` of the remembered field, read now (not from the
/// last poll). Word: the visible text (without tracked deletions) of the
/// paragraphs as they are now, from the one that holds `start`, which no edit
/// at or after `start` moves.
fn read_span(uia: &Uia, field: &Field, start: usize, length: usize) -> Option<String> {
    let document = unsafe { field.text.DocumentRange() }.ok()?;
    if field.word.is_some() {
        let provider = WordText { document: &document };
        return word::read_fresh(uia.word_table(field)?, &provider, start, length);
    }
    utf16_slice(&range_text(&document)?, start, length)
}

/// `start..start + length` of the field as it is now, or as much of it as
/// there is: for the log of a replacement that did not read back.
fn read_upto(uia: &Uia, field: &Field, start: usize, length: usize) -> Vec<u16> {
    let Ok(document) = (unsafe { field.text.DocumentRange() }) else {
        return Vec::new();
    };
    if field.word.is_some() {
        let provider = WordText { document: &document };
        return uia.word_table(field).map(|table| word::read_fresh_upto(table, &provider, start, length)).unwrap_or_default();
    }
    let units: Vec<u16> = range_text(&document).unwrap_or_default().encode_utf16().collect();
    units.get(start..).map(|rest| rest[..rest.len().min(length)].to_vec()).unwrap_or_default()
}

/// The selection of the field as UTF-16 offsets.
fn selection_offsets(uia: &Uia, field: &Field) -> Option<(usize, usize)> {
    let selection = first_selection(&field.text)?;
    let document = unsafe { field.text.DocumentRange() }.ok()?;
    if field.word.is_some() {
        let provider = WordText { document: &document };
        let table = uia.word_table(field)?;
        let start = table.offset_of(&provider, &start_point(&selection)?)?;
        let end = table.offset_of(&provider, &word::end_point(&selection)?)?;
        return Some((start, end));
    }
    Some((
        offset_of(&document, &selection, TextPatternRangeEndpoint_Start)?,
        offset_of(&document, &selection, TextPatternRangeEndpoint_End)?,
    ))
}

/// The point at `offset` after the edit. Word's table still has the text from
/// before it: before the segment it is right, from the segment's paragraph on
/// the paragraphs are read as they are now.
fn point_after(uia: &Uia, field: &Field, offset: usize, segment_start: usize) -> Option<IUIAutomationTextRange> {
    if field.word.is_none() {
        return Located::new(uia, field)?.point(offset);
    }
    let table = uia.word_table(field)?;
    let index = table.index_at(segment_start)?;
    if offset < table.start(index) {
        return word::point(table, offset);
    }
    let document = unsafe { field.text.DocumentRange() }.ok()?;
    word::point_fresh(table, &WordText { document: &document }, segment_start, offset)
}

/// The window handle of a classic edit control (Win32 `Edit`, RichEdit).
fn edit_window(field: &Field) -> Option<HWND> {
    let window = unsafe { field.element.CurrentNativeWindowHandle() }.ok().filter(|window| !window.is_invalid())?;
    let mut name = [0u16; 64];
    let length = unsafe { GetClassNameW(window, &mut name) } as usize;
    let class = String::from_utf16_lossy(&name[..length]).to_ascii_lowercase();
    (class == "edit" || class.starts_with("richedit")).then_some(window)
}

/// The text of a classic edit control as the control itself gives it: UI
/// Automation can lag behind a message (Explorer, renaming a file).
fn window_text(window: HWND) -> Option<String> {
    let ask = |message: u32, wparam: usize, lparam: isize| {
        let mut answer = 0usize;
        let sent = unsafe {
            SendMessageTimeoutW(window, message, WPARAM(wparam), LPARAM(lparam), SMTO_ABORTIFHUNG, 1000, Some(&mut answer))
        };
        (sent.0 != 0).then_some(answer)
    };
    let length = ask(WM_GETTEXTLENGTH, 0, 0)?;
    let mut buffer = vec![0u16; length + 1];
    let copied = ask(WM_GETTEXT, buffer.len(), buffer.as_mut_ptr() as isize)?;
    Some(String::from_utf16_lossy(&buffer[..copied.min(length)]))
}

fn key(virtual_key: VIRTUAL_KEY, scan: u16, flags: KEYBD_EVENT_FLAGS) -> INPUT {
    INPUT {
        r#type: INPUT_KEYBOARD,
        Anonymous: INPUT_0 { ki: KEYBDINPUT { wVk: virtual_key, wScan: scan, dwFlags: flags, time: 0, dwExtraInfo: 0 } },
    }
}

/// The key events that type `text` over the selection: Delete for nothing,
/// Enter and Tab as keys, everything else as Unicode characters.
pub fn key_events(text: &str) -> Vec<INPUT> {
    let press = |virtual_key: VIRTUAL_KEY| [key(virtual_key, 0, Default::default()), key(virtual_key, 0, KEYEVENTF_KEYUP)];
    if text.is_empty() {
        return press(VK_DELETE).to_vec();
    }
    let mut events = Vec::new();
    for unit in text.replace("\r\n", "\n").replace('\r', "\n").encode_utf16() {
        match unit {
            0x0A => events.extend(press(VK_RETURN)),
            0x09 => events.extend(press(VK_TAB)),
            _ => events.extend([
                key(VIRTUAL_KEY(0), unit, KEYEVENTF_UNICODE),
                key(VIRTUAL_KEY(0), unit, KEYEVENTF_UNICODE | KEYEVENTF_KEYUP),
            ]),
        }
    }
    events
}

/// Pastes `text` over the selection (Ctrl+V) and waits until `arrived`;
/// the clipboard is put back either way.
fn paste_text(text: &str, arrived: impl Fn() -> bool) -> bool {
    let Some(saved) = clipboard::save() else {
        return false;
    };
    let press = |virtual_key: VIRTUAL_KEY, flags: KEYBD_EVENT_FLAGS| key(virtual_key, 0, flags);
    let events = [
        press(VK_CONTROL, Default::default()),
        press(VK_V, Default::default()),
        press(VK_V, KEYEVENTF_KEYUP),
        press(VK_CONTROL, KEYEVENTF_KEYUP),
    ];
    let done = clipboard::put_text(text)
        && unsafe { SendInput(&events, std::mem::size_of::<INPUT>() as i32) } as usize == events.len()
        && arrived();
    // Only after the app has read it (or not taken it at all).
    clipboard::restore(saved);
    done
}

fn type_text(text: &str) -> bool {
    let events = key_events(text);
    let sent = unsafe { SendInput(&events, std::mem::size_of::<INPUT>() as i32) };
    sent as usize == events.len()
}

/// Brings the field's window to the front (a click on the card can have
/// activated the card) and waits until the field has the focus.
fn focus_field(uia: &Uia, field: &Field) -> bool {
    let window = HWND(field.window as *mut std::ffi::c_void);
    unsafe {
        if GetForegroundWindow() != window && IsWindow(Some(window)).as_bool() {
            let _ = SetForegroundWindow(window);
        }
    }
    soon(20, || {
        let front = unsafe { GetForegroundWindow() };
        // A Word comment's editor has the keyboard focus while the focused
        // element is the document (`comment_editor`).
        front == window
            && (unsafe { uia.automation.GetFocusedElement() }
                .and_then(|focused| unsafe { uia.automation.CompareElements(&focused, &field.element) })
                .is_ok_and(|same| same.as_bool())
                || unsafe { field.element.CurrentHasKeyboardFocus() }.is_ok_and(|focus| focus.as_bool()))
    })
}

/// Replaces one hunk, whose text is `original`, and waits until the segment
/// reads `expected` (the segment with this hunk and the later ones applied).
/// Returns how.
fn apply_hunk(
    uia: &Uia,
    field: &Field,
    segment_start: usize,
    hunk: &Hunk,
    original: &str,
    expected: &[u16],
    part: (usize, usize),
    paste: bool,
) -> Result<&'static str, String> {
    let located = Located::new(uia, field).ok_or_else(|| t("fix.not_found"))?;
    // Word: the texts compared leave out tracked deletions.
    let range = located
        .range(hunk.start, hunk.end)
        .filter(|range| located.text(range).as_deref() == Some(original))
        .ok_or_else(|| t("fix.not_found"))?;
    let selected = unsafe { range.Select() }.is_ok()
        && soon(8, || {
            first_selection(&field.text).and_then(|selection| located.text(&selection)).as_deref() == Some(original)
        });
    if !selected {
        return Err(t("fix.no_selection"));
    }
    let text = String::from_utf16_lossy(&hunk.text);
    let expected = String::from_utf16_lossy(expected);
    let expected_length = expected.encode_utf16().count();
    let arrived = |attempts| {
        soon(attempts, || read_span(uia, field, segment_start, expected_length).as_deref() == Some(expected.as_str()))
    };
    if let Some(window) = edit_window(field) {
        let wide = to_wide(&text);
        let before = window_text(window);
        let sent = unsafe {
            SendMessageTimeoutW(
                window,
                EM_REPLACESEL,
                WPARAM(1),
                LPARAM(PCWSTR(wide.as_ptr()).0 as isize),
                SMTO_ABORTIFHUNG,
                1000,
                None,
            )
        };
        if sent.0 != 0 && arrived(8) {
            return Ok("message");
        }
        // Typed only when the control itself says nothing was written: on top
        // of a message that did arrive, the replacement would be there twice.
        let after = window_text(window);
        match before.zip(after).map(|(before, after)| delivery(&before, &after, original, &text)) {
            Some(Delivery::Written) => {
                log!("[emendo] replace-message written, not read back yet");
                return Ok("message");
            }
            Some(Delivery::Other) => return Err(t("fix.changed_during")),
            Some(Delivery::Unchanged) if sent.0 != 0 => {}
            // Not answered in time: the message may still be handled later.
            _ => return Err(t("fix.timed_out")),
        }
    }
    let mut via = "typing";
    if paste && edit_window(field).is_none() {
        if paste_text(&text, || arrived(typing_attempts(hunk.text.len()))) {
            return Ok("pasted");
        }
        if read_span(uia, field, hunk.start, hunk.end - hunk.start).as_deref() == Some(original) {
            // Not taken (no paste there, or the clipboard was busy): typed.
            log!("[emendo] replace-paste-not-taken");
        } else {
            // Taken, but it reads differently: logged below.
            via = "paste";
        }
    }
    // The app handles the typed keys asynchronously.
    let typed = via == "typing" && type_text(&text);
    if typed && arrived(typing_attempts(hunk.text.len())) {
        return Ok("typed");
    }
    // Why the field did not end where expected: without any text — the
    // part, the lengths, where the first difference is and what kind of
    // character is there on each side (see `mismatch`). Read only as far as
    // the field goes: a read past its end gives nothing at all.
    let want: Vec<u16> = expected.encode_utf16().collect();
    let read = read_upto(uia, field, segment_start, want.len() + 40);
    log!(
        "[emendo] replace-mismatch via={via} typed={typed} part={}/{} old_len={} new_len={} expected_len={} read_len={} {}",
        part.0,
        part.1,
        hunk.end - hunk.start,
        hunk.text.len(),
        want.len(),
        read.len(),
        mismatch(&want, &read, hunk.start - segment_start)
    );
    Err(t("fix.rejected"))
}

/// Word ends paragraphs with a lone \r (a line break is \v): a rewrite's \n
/// breaks are written as Word's own.
fn word_breaks(edit: &Edit) -> Edit {
    Edit { replacement: edit.replacement.replace("\r\n", "\r").replace('\n', "\r"), ..edit.clone() }
}

/// Word and Outlook (`grid`: the document's `_WwG` window): the edits
/// (segments that do not overlap) through the object model (`office`), in
/// one undo step. It runs outside the UIA thread, whose queue Outlook's slow
/// answers to the monitor keep busy for seconds. `None` when the object model
/// does not take them: then nothing is written, and they are typed as
/// everywhere else (`replace`).
pub fn replace_in_word(grid: isize, edits: &[Edit]) -> Option<Result<(), String>> {
    let started = Instant::now();
    let edits: Vec<Edit> = edits.iter().map(word_breaks).collect();
    let hunks: Vec<Vec<Hunk>> = edits.iter().map(Edit::hunks).collect();
    let expected: Vec<Vec<u16>> = edits
        .iter()
        .zip(&hunks)
        .map(|(edit, hunks)| {
            let mut expected = edit.segment.clone();
            for hunk in hunks.iter().rev() {
                expected.splice(hunk.start - edit.segment_start..hunk.end - edit.segment_start, hunk.text.iter().copied());
            }
            expected
        })
        .collect();
    let changes: Vec<office::Change> = edits
        .iter()
        .zip(&hunks)
        .zip(&expected)
        .filter(|((_, hunks), _)| !hunks.is_empty())
        .map(|((edit, hunks), expected)| office::Change {
            segment_start: edit.segment_start,
            segment: &edit.segment,
            hunks,
            expected,
        })
        .collect();
    if changes.is_empty() {
        return None;
    }
    match office::replace(grid, &changes) {
        office::Outcome::Written { writes } => {
            log!(
                "[emendo] replace-object-model verified after {:?} segments={} parts={} writes={writes}",
                started.elapsed(),
                changes.len(),
                hunks.iter().map(Vec::len).sum::<usize>()
            );
            Some(Ok(()))
        }
        office::Outcome::Failed(error) => Some(Err(error)),
        office::Outcome::Unavailable(reason) => {
            log!("[emendo] replace-object-model unavailable reason={reason}");
            None
        }
    }
}

/// The suggestions of a selection as `fixPlan` (rewrite.js) orders them, per
/// segment back to front, each with its segment's text by then: one edit per
/// segment, from its text before to its text after. `None` when they do not
/// chain so or segments overlap.
pub fn segment_edits(fixes: &[Fix]) -> Option<Vec<Edit>> {
    let edit = |(segment_start, segment, now): (usize, Vec<u16>, Vec<u16>)| Edit {
        segment_start,
        start: 0,
        end: segment.len(),
        segment,
        replacement: String::from_utf16_lossy(&now),
        whole: false,
    };
    let mut edits = Vec::new();
    let mut current: Option<(usize, Vec<u16>, Vec<u16>)> = None;
    for fix in fixes {
        let text: Vec<u16> = fix.segment_text.encode_utf16().collect();
        let continues = current.as_ref().is_some_and(|(start, _, now)| *start == fix.segment_start && *now == text);
        if !continues {
            edits.extend(current.take().map(edit));
            current = Some((fix.segment_start, text.clone(), text));
        }
        let (_, _, now) = current.as_mut()?;
        if fix.start > fix.end || fix.end > now.len() {
            return None;
        }
        now.splice(fix.start..fix.end, fix.replacement.encode_utf16());
    }
    edits.extend(current.map(edit));
    let mut spans: Vec<(usize, usize)> = edits.iter().map(|edit| (edit.segment_start, edit.segment_start + edit.segment.len())).collect();
    spans.sort();
    spans.windows(2).all(|pair| pair[0].1 <= pair[1].0).then_some(edits)
}

/// Word for the web (`is_office_web`): the edits as one paste over the user's
/// own selection, which is never changed. Without a selection that holds them
/// nothing is written. `None` in any other field.
pub fn replace_in_office_web(uia: &Uia, edits: &[Edit]) -> Option<Result<(), String>> {
    if uia.slide.is_some() || uia.docs.is_some() {
        return None;
    }
    let field = uia.target.as_ref()?;
    is_office_web(&bstr_text(unsafe { field.element.CurrentAutomationId() })).then(|| paste_in_office_web(uia, field, edits))
}

fn paste_in_office_web(uia: &Uia, field: &Field, edits: &[Edit]) -> Result<(), String> {
    let started = Instant::now();
    let as_checked = |edit: &Edit| {
        read_span(uia, field, edit.segment_start, edit.segment.len()).is_some_and(|text| text.encode_utf16().eq(edit.segment.iter().copied()))
    };
    if !soon(12, || edits.iter().all(as_checked)) {
        return Err(t("fix.changed_before"));
    }
    let mut changes: Vec<(usize, usize, Vec<u16>)> =
        edits.iter().flat_map(Edit::hunks).map(|hunk| (hunk.start, hunk.end, hunk.text)).collect();
    if changes.is_empty() {
        return Ok(());
    }
    changes.sort();
    if !focus_field(uia, field) {
        return Err(t("fix.click_back"));
    }
    let read = || range_text(&unsafe { field.text.DocumentRange() }.ok()?);
    let before = read().ok_or_else(|| t("fix.field_gone"))?;
    let units: Vec<u16> = before.encode_utf16().collect();
    let Some(paste) = selection_offsets(uia, field).and_then(|selection| paste_over(&units, selection, &changes)) else {
        log!("[emendo] replace-office-web no fitting selection parts={}", changes.len());
        return Err(t("fix.word_web"));
    };
    if paste_text(&paste.text, || soon(OFFICE_WEB_ATTEMPTS, || read().is_some_and(|text| reads_like(&paste.expected, &text)))) {
        log!("[emendo] replace-office-web verified after {:?} parts={}", started.elapsed(), changes.len());
        return Ok(());
    }
    let now = read().unwrap_or_default();
    let (want, got): (Vec<u16>, Vec<u16>) = (paste.expected.encode_utf16().collect(), now.encode_utf16().collect());
    log!(
        "[emendo] replace-mismatch via=office-web parts={} expected_len={} read_len={} {}",
        changes.len(),
        want.len(),
        got.len(),
        mismatch(&want, &got, changes[0].0)
    );
    Err(t(if now == before { "fix.rejected" } else { "fix.changed_during" }))
}

pub fn replace(uia: &mut Uia, edit: &Edit) -> Result<(), String> {
    if let Some(slide) = &uia.slide {
        return super::powerpoint::replace(slide, edit);
    }
    if let Some(result) = replace_in_office_web(uia, std::slice::from_ref(edit)) {
        return result;
    }
    let started = Instant::now();
    let field = uia.target.as_ref().ok_or_else(|| t("fix.no_field"))?;
    unsafe { field.element.CurrentProcessId() }.map_err(|_| t("fix.field_gone"))?;
    let normalized;
    let edit = if field.word.is_some() {
        normalized = word_breaks(edit);
        &normalized
    } else {
        edit
    };
    let segment_text = String::from_utf16_lossy(&edit.segment);
    // Right after an edit (the previous suggestion), editors can briefly
    // report an intermediate text: read again for a moment.
    if !soon(12, || read_span(uia, field, edit.segment_start, edit.segment.len()).as_deref() == Some(&segment_text)) {
        return Err(t("fix.changed_before"));
    }
    let hunks = edit.hunks();
    if hunks.is_empty() {
        return Ok(());
    }
    if !focus_field(uia, field) {
        return Err(t("fix.click_back"));
    }
    let caret = selection_offsets(uia, field);
    let mut expected = edit.segment.clone();
    let mut how = "";
    for (done, hunk) in hunks.iter().rev().enumerate() {
        let (start, end) = (hunk.start - edit.segment_start, hunk.end - edit.segment_start);
        // Later hunks are applied already; this part still reads as checked.
        let original = String::from_utf16_lossy(&edit.segment[start..end]);
        expected.splice(start..end, hunk.text.iter().copied());
        how = apply_hunk(uia, field, edit.segment_start, hunk, &original, &expected, (done + 1, hunks.len()), edit.whole)?;
    }
    // Put the caret back where the user was (shifted by the length changes)
    // instead of after the last replaced part.
    if let Some(mut caret) = caret {
        for hunk in hunks.iter().rev() {
            caret = shift_selection(caret, (hunk.start, hunk.end), hunk.text.len());
        }
        let restored = point_after(uia, field, caret.0, edit.segment_start).and_then(|from| {
            let to = point_after(uia, field, caret.1, edit.segment_start)?;
            unsafe { from.MoveEndpointByRange(TextPatternRangeEndpoint_End, &to, TextPatternRangeEndpoint_Start) }.ok()?;
            unsafe { from.Select() }.ok()
        });
        if restored.is_none() {
            log!("[emendo] replace caret-not-restored");
        }
    }
    let written: usize = hunks.iter().map(|hunk| hunk.text.len()).sum();
    log!(
        "[emendo] replace-{how} verified after {:?} parts={} written={written} of {}",
        started.elapsed(),
        hunks.len(),
        edit.replacement.encode_utf16().count()
    );
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn units(text: &str) -> Vec<u16> {
        text.encode_utf16().collect()
    }

    /// Applies hunks (last first) to `old`.
    fn apply(old: &str, hunks: &[Hunk]) -> String {
        let mut text = units(old);
        for hunk in hunks.iter().rev() {
            text.splice(hunk.start..hunk.end, hunk.text.iter().copied());
        }
        String::from_utf16_lossy(&text)
    }

    fn check(old: &str, new: &str) -> Vec<(String, String)> {
        let found = hunks(&units(old), &units(new));
        assert_eq!(apply(old, &found), new, "hunks of {old:?} → {new:?}");
        let old = units(old);
        found
            .iter()
            .map(|hunk| (String::from_utf16_lossy(&old[hunk.start..hunk.end]), String::from_utf16_lossy(&hunk.text)))
            .collect()
    }

    fn pairs(list: &[(&str, &str)]) -> Vec<(String, String)> {
        list.iter().map(|(a, b)| (a.to_string(), b.to_string())).collect()
    }

    #[test]
    fn writes_only_what_changes() {
        assert_eq!(check("alles", "Alles"), pairs(&[("a", "A")]));
        // One hunk: the comma is right after the changed word.
        assert_eq!(check("moin alles klar bei dir?", "Moin, alles klar bei dir?"), pairs(&[("moin", "Moin,")]));
        assert_eq!(check("Das ist ein Tset.", "Das ist ein Test."), pairs(&[("se", "es")]));
        assert!(check("gleich", "gleich").is_empty());
    }

    #[test]
    fn rewritten_paragraphs_keep_their_unchanged_parts() {
        let old = "Der Anteil stieg in 2021 deutlich.\rIm Jahr 2024 sank er wieder, weil die Preise stiegen.";
        let new = "Der Anteil stieg 2021 deutlich.\rIm Jahr 2024 sank er wieder, da die Preise stiegen.";
        let found = check(old, new);
        assert_eq!(found.len(), 2);
        assert_eq!(found[0], ("in ".to_string(), "".to_string()));
        assert_eq!(found[1], ("weil".to_string(), "da".to_string()));
    }

    #[test]
    fn insertions_deletions_and_whole_replacements() {
        assert_eq!(check("ab", ""), pairs(&[("ab", "")]));
        assert_eq!(check("", "neu"), pairs(&[("", "neu")]));
        assert_eq!(check("eins drei", "eins zwei drei"), pairs(&[("", "zwei ")]));
        check("ganz anders", "völlig verschieden geschrieben");
    }

    #[test]
    fn study_paragraph() {
        let old = "Nach Angaben der AMI lag der Import-Anteil bei Öko-Eier in 2023/24 bei lediglich 13 Prozent. \
Ökologisch gehaltene Hennen halten an allen deutschen Legehennen einen Anteil von annähernd 14 Prozent (AMI 2025a).\r";
        let new = "Nach Angaben der AMI lag der Import-Anteil bei Öko-Eiern 2023/24 bei lediglich 13 Prozent. \
Ökologisch gehaltene Hennen haben an allen deutschen Legehennen einen Anteil von annähernd 14 Prozent (AMI 2025a).\r";
        assert_eq!(check(old, new), pairs(&[("", "n"), ("in ", ""), ("lt", "b")]));
    }

    #[test]
    fn surrogate_pairs_stay_whole() {
        // 😀 and 😃 share their first unit: it must not be left behind alone.
        let found = hunks(&units("ja 😀"), &units("ja 😃"));
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].end - found[0].start, 2);
        assert_eq!(apply("ja 😀", &found), "ja 😃");
    }

    #[test]
    fn edit_hunks_are_absolute() {
        let edit = Edit {
            segment_start: 100,
            segment: units("Das ist ein Tset."),
            start: 12,
            end: 16,
            replacement: "Test".into(),
            whole: false,
        };
        assert_eq!(edit.hunks(), vec![Hunk { start: 113, end: 115, text: units("es") }]);
    }

    #[test]
    fn a_rewrite_is_one_hunk_over_the_whole_span() {
        let edit = Edit {
            segment_start: 100,
            segment: units("Eins.\rZwei."),
            start: 0,
            end: 11,
            replacement: "Eins.\rZwei und drei.".into(),
            whole: true,
        };
        assert_eq!(edit.hunks(), vec![Hunk { start: 100, end: 111, text: units("Eins.\rZwei und drei.") }]);
        assert!(Edit { replacement: "Eins.\rZwei.".into(), ..edit }.hunks().is_empty());
    }

    #[test]
    fn fixes_become_one_edit_per_segment() {
        let fix = |segment_start: usize, segment_text: &str, start: usize, end: usize, replacement: &str| Fix {
            segment_start,
            segment_text: segment_text.into(),
            start,
            end,
            replacement: replacement.into(),
        };
        // As fixPlan lists them: the later segment first, each back to front.
        let fixes = [
            fix(200, "Ein Feler.", 4, 9, "Fehler"),
            fix(100, "Das ist gemacht weil die zeit fehlt.", 25, 29, "Zeit"),
            fix(100, "Das ist gemacht weil die Zeit fehlt.", 8, 20, "gemacht, weil"),
        ];
        let edits = segment_edits(&fixes).expect("they chain");
        assert_eq!(edits.len(), 2);
        assert_eq!((edits[0].segment_start, edits[0].replacement.as_str()), (200, "Ein Fehler."));
        assert_eq!(edits[1].segment, units("Das ist gemacht weil die zeit fehlt."));
        assert_eq!(edits[1].replacement, "Das ist gemacht, weil die Zeit fehlt.");
        assert_eq!((edits[1].start, edits[1].end, edits[1].whole), (0, 36, false));
        // A step whose text does not follow from the one before, or a range
        // outside its segment: not taken at once.
        assert!(segment_edits(&[fixes[1].clone(), fix(100, "Das ist gemacht weil die Zeit fehlt.", 5, 40, "x")]).is_none());
        let overlapping = [fix(100, "Ein Feler.", 4, 9, "Fehler"), fix(105, "Feler.", 0, 5, "Fehler")];
        assert!(segment_edits(&overlapping).is_none());
    }

    #[test]
    fn fixes_arrive_as_fix_plan_writes_them() {
        let steps: Vec<Fix> = serde_json::from_value(serde_json::json!([
            { "segmentStart": 200, "segmentText": "Ein Feler.", "start": 4, "end": 9, "replacement": "Fehler" }
        ]))
        .expect("camelCase steps");
        assert_eq!((steps[0].segment_start, steps[0].segment_text.as_str(), steps[0].end), (200, "Ein Feler.", 9));
    }

    #[test]
    fn selection_moves_with_the_edit() {
        // Before the span: unchanged.
        assert_eq!(shift_selection((2, 2), (5, 8), 1), (2, 2));
        // After it: shifted by the length change.
        assert_eq!(shift_selection((10, 12), (5, 8), 1), (8, 10));
        assert_eq!(shift_selection((10, 10), (5, 8), 6), (13, 13));
        // Overlapping: at the end of the replacement.
        assert_eq!(shift_selection((6, 9), (5, 8), 2), (7, 7));
    }

    fn events(events: &[INPUT]) -> Vec<(u16, u16, bool)> {
        events
            .iter()
            .map(|event| unsafe {
                let ki = event.Anonymous.ki;
                (ki.wVk.0, ki.wScan, ki.dwFlags.contains(KEYEVENTF_KEYUP))
            })
            .collect()
    }

    #[test]
    fn types_characters_and_keys() {
        assert_eq!(events(&key_events("")), [(VK_DELETE.0, 0, false), (VK_DELETE.0, 0, true)]);
        assert_eq!(events(&key_events("ä")), [(0, 0xE4, false), (0, 0xE4, true)]);
        // A surrogate pair is two Unicode events, Enter a key.
        let typed = events(&key_events("😀\r\n"));
        assert_eq!(typed.len(), 6);
        assert_eq!(typed[0], (0, 0xD83D, false));
        assert_eq!(typed[2], (0, 0xDE00, false));
        assert_eq!(typed[4], (VK_RETURN.0, 0, false));
    }
}
