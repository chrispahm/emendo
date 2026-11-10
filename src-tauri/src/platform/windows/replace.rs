//! Applying a suggestion (plan, step 4.3; spec, section 5 and finding 11).
//!
//! The span is selected through UIA and checked to read the original text.
//! Then classic edit controls (Win32 `Edit`, RichEdit: Notepad) get
//! `EM_REPLACESEL`, which the system marshals across processes and which
//! is undoable; everything else (Word, Chromium, Firefox, Qt) gets the
//! replacement as typed keys (`SendInput`, `KEYEVENTF_UNICODE`), which keeps
//! Word's formatting and undoes in one step. Typed keys go wherever the
//! keyboard focus is, so the field's window must be in front and the field
//! focused first, and the result is read back before the caret is put back.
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
            Accessibility::IUIAutomationTextRange,
            Input::KeyboardAndMouse::{
                SendInput, INPUT, INPUT_0, INPUT_KEYBOARD, KEYBDINPUT, KEYEVENTF_KEYUP, KEYEVENTF_UNICODE, VIRTUAL_KEY,
                VK_DELETE, VK_RETURN, VK_TAB,
            },
            WindowsAndMessaging::{
                GetClassNameW, GetForegroundWindow, IsWindow, SendMessageTimeoutW, SetForegroundWindow,
                SMTO_ABORTIFHUNG,
            },
        },
    },
};

use super::ranges::{point_at, range_between, start_point};
use super::word::{self, WordText};
use super::{first_selection, offset_of, range_text, to_wide, Field, Located, Uia};
use crate::i18n::t;
use crate::platform::text::utf16_slice;
use windows::Win32::UI::Accessibility::{TextPatternRangeEndpoint_End, TextPatternRangeEndpoint_Start};

/// `EM_REPLACESEL`.
const EM_REPLACESEL: u32 = 0x00C2;
/// Pause between checks while waiting for the app.
const STEP: Duration = Duration::from_millis(25);

/// One suggestion: in the segment `segment` (UTF-16) at `segment_start`,
/// replace `start..end` (relative to the segment) by `replacement`.
pub struct Edit {
    pub segment_start: usize,
    pub segment: Vec<u16>,
    pub start: usize,
    pub end: usize,
    pub replacement: String,
}

impl Edit {
    fn span(&self) -> (usize, usize) {
        (self.segment_start + self.start, self.segment_start + self.end)
    }
    fn original(&self) -> String {
        String::from_utf16_lossy(&self.segment[self.start..self.end])
    }
    fn inserted(&self) -> usize {
        self.replacement.encode_utf16().count()
    }
    fn new_segment(&self) -> String {
        let mut next = self.segment[..self.start].to_vec();
        next.extend(self.replacement.encode_utf16());
        next.extend_from_slice(&self.segment[self.end..]);
        String::from_utf16_lossy(&next)
    }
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
/// last poll). Word: from the start of the paragraph that contains `start`,
/// which no edit at or after `start` moves.
fn read_span(uia: &Uia, field: &Field, start: usize, length: usize) -> Option<String> {
    if field.word.is_some() {
        let anchor = word::anchor(uia.word_table(field)?, start)?;
        return range_text(&range_between(&anchor, start, start + length)?);
    }
    let document = unsafe { field.text.DocumentRange() }.ok()?;
    utf16_slice(&range_text(&document)?, start, length)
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

/// The point at `offset` after the edit. Word's table still has the offsets
/// from before it: a paragraph start after the replaced span has moved by the
/// length difference (its range followed the edit).
fn point_after(uia: &Uia, field: &Field, offset: usize, edit: &Edit) -> Option<IUIAutomationTextRange> {
    let (span_start, span_end) = edit.span();
    if field.word.is_none() {
        return point_at(&Located::new(uia, field)?.anchor(offset)?, offset);
    }
    let table = uia.word_table(field)?;
    let inserted = edit.inserted();
    let before = if offset <= span_start {
        offset
    } else if offset >= span_start + inserted {
        offset + (span_end - span_start) - inserted
    } else {
        span_start
    };
    let mut anchor = word::anchor(table, before)?;
    if anchor.offset > span_start {
        if anchor.offset >= span_end {
            anchor.offset = anchor.offset + inserted - (span_end - span_start);
        } else {
            anchor = word::anchor(table, span_start)?;
        }
    }
    point_at(&anchor, offset)
}

/// The window handle of a classic edit control (Win32 `Edit`, RichEdit).
fn edit_window(field: &Field) -> Option<HWND> {
    let window = unsafe { field.element.CurrentNativeWindowHandle() }.ok().filter(|window| !window.is_invalid())?;
    let mut name = [0u16; 64];
    let length = unsafe { GetClassNameW(window, &mut name) } as usize;
    let class = String::from_utf16_lossy(&name[..length]).to_ascii_lowercase();
    (class == "edit" || class.starts_with("richedit")).then_some(window)
}

fn key(virtual_key: VIRTUAL_KEY, scan: u16, flags: windows::Win32::UI::Input::KeyboardAndMouse::KEYBD_EVENT_FLAGS) -> INPUT {
    INPUT {
        r#type: INPUT_KEYBOARD,
        Anonymous: INPUT_0 { ki: KEYBDINPUT { wVk: virtual_key, wScan: scan, dwFlags: flags, time: 0, dwExtraInfo: 0 } },
    }
}

/// The key events that type `text` over the selection: Delete for nothing,
/// Enter and Tab as keys, everything else as Unicode characters.
pub fn key_events(text: &str) -> Vec<INPUT> {
    let press = |virtual_key: VIRTUAL_KEY| {
        [key(virtual_key, 0, Default::default()), key(virtual_key, 0, KEYEVENTF_KEYUP)]
    };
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
        front == window
            && unsafe { uia.automation.GetFocusedElement() }
                .and_then(|focused| unsafe { uia.automation.CompareElements(&focused, &field.element) })
                .is_ok_and(|same| same.as_bool())
    })
}

pub fn replace(uia: &mut Uia, edit: &Edit) -> Result<(), String> {
    let started = Instant::now();
    let field = uia.target.as_ref().ok_or_else(|| t("fix.no_field"))?;
    unsafe { field.element.CurrentProcessId() }.map_err(|_| t("fix.field_gone"))?;
    let segment_text = String::from_utf16_lossy(&edit.segment);
    // Right after an edit (the previous suggestion), editors can briefly
    // report an intermediate text: read again for a moment.
    if !soon(12, || read_span(uia, field, edit.segment_start, edit.segment.len()).as_deref() == Some(&segment_text)) {
        return Err(t("fix.changed_before"));
    }
    if !focus_field(uia, field) {
        return Err(t("fix.click_back"));
    }
    let caret = selection_offsets(uia, field);
    let (span_start, span_end) = edit.span();
    let original = edit.original();
    let span = Located::new(uia, field)
        .and_then(|located| range_between(&located.anchor(span_start)?, span_start, span_end))
        .filter(|range| range_text(range).as_deref() == Some(original.as_str()))
        .ok_or_else(|| t("fix.not_found"))?;
    let selected = unsafe { span.Select() }.is_ok()
        && soon(8, || {
            first_selection(&field.text).and_then(|selection| range_text(&selection)).as_deref() == Some(original.as_str())
        });
    if !selected {
        return Err(t("fix.no_selection"));
    }

    let new_segment = edit.new_segment();
    let new_length = new_segment.encode_utf16().count();
    let arrived = |attempts| {
        soon(attempts, || read_span(uia, field, edit.segment_start, new_length).as_deref() == Some(new_segment.as_str()))
    };
    let mut how = "typed";
    let mut done = false;
    if let Some(window) = edit_window(field) {
        let text = to_wide(&edit.replacement);
        let sent = unsafe {
            SendMessageTimeoutW(
                window,
                EM_REPLACESEL,
                WPARAM(1),
                LPARAM(PCWSTR(text.as_ptr()).0 as isize),
                SMTO_ABORTIFHUNG,
                1000,
                None,
            )
        };
        done = sent.0 != 0 && arrived(8);
        how = "message";
    }
    if !done {
        if how == "message" && read_span(uia, field, edit.segment_start, edit.segment.len()).as_deref() != Some(&segment_text) {
            return Err(t("fix.changed_during"));
        }
        // The app handles the typed keys asynchronously.
        done = type_text(&edit.replacement) && arrived(40);
        how = "typed";
    }
    if !done {
        return Err(t("fix.rejected"));
    }
    // Put the caret back where the user was (shifted by the length change)
    // instead of after the replaced span.
    if let Some(caret) = caret {
        let (start, end) = shift_selection(caret, (span_start, span_end), edit.inserted());
        let restored = point_after(uia, field, start, edit).and_then(|from| {
            let to = point_after(uia, field, end, edit)?;
            unsafe { from.MoveEndpointByRange(TextPatternRangeEndpoint_End, &to, TextPatternRangeEndpoint_Start) }.ok()?;
            unsafe { from.Select() }.ok()
        });
        if restored.is_none() {
            log!("[emendo] replace caret-not-restored");
        }
    }
    log!("[emendo] replace-{how} verified after {:?}", started.elapsed());
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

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

    fn units(events: &[INPUT]) -> Vec<(u16, u16, bool)> {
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
        assert_eq!(units(&key_events("")), [(VK_DELETE.0, 0, false), (VK_DELETE.0, 0, true)]);
        assert_eq!(units(&key_events("ä")), [(0, 0xE4, false), (0, 0xE4, true)]);
        // A surrogate pair is two Unicode events, Enter a key.
        let events = units(&key_events("😀\r\n"));
        assert_eq!(events.len(), 6);
        assert_eq!(events[0], (0, 0xD83D, false));
        assert_eq!(events[2], (0, 0xDE00, false));
        assert_eq!(events[4], (VK_RETURN.0, 0, false));
    }

    #[test]
    fn edit_builds_the_new_segment() {
        let edit = Edit {
            segment_start: 100,
            segment: "Das ist ein Tset.".encode_utf16().collect(),
            start: 12,
            end: 16,
            replacement: "Test".into(),
        };
        assert_eq!(edit.span(), (112, 116));
        assert_eq!(edit.original(), "Tset");
        assert_eq!(edit.new_segment(), "Das ist ein Test.");
    }
}
