//! UTF-16 offsets ↔ UI Automation text ranges (spec, section 3).
//!
//! UIA has no offsets, and providers disagree on what a `Character` is
//! (UTF-16 units in RichEdit, code points in Chromium, `\r\n` as one in the
//! Win32 `EDIT` proxy). So a point is moved by the difference and then
//! measured by the length of the text between it and a point whose offset is
//! known, repeating until it is exact. Moves cost about 10 µs per character
//! in Chromium, so they start from the nearest known point (an anchor).

use windows::Win32::UI::Accessibility::{
    IUIAutomationTextRange, TextPatternRangeEndpoint_End, TextPatternRangeEndpoint_Start, TextUnit_Character,
};

/// A point in the text (a degenerate range) at a known UTF-16 offset.
#[derive(Clone)]
pub struct Anchor {
    pub offset: usize,
    pub point: IUIAutomationTextRange,
}

/// The point at the start of `range`.
pub fn start_point(range: &IUIAutomationTextRange) -> Option<IUIAutomationTextRange> {
    unsafe {
        let point = range.Clone().ok()?;
        point.MoveEndpointByRange(TextPatternRangeEndpoint_End, &point, TextPatternRangeEndpoint_Start).ok()?;
        Some(point)
    }
}

/// Signed number of UTF-16 units from point `from` to point `to`.
fn distance(from: &IUIAutomationTextRange, to: &IUIAutomationTextRange) -> Option<isize> {
    unsafe {
        let order = from.CompareEndpoints(TextPatternRangeEndpoint_Start, to, TextPatternRangeEndpoint_Start).ok()?;
        let (first, second) = if order <= 0 { (from, to) } else { (to, from) };
        let between = first.Clone().ok()?;
        between.MoveEndpointByRange(TextPatternRangeEndpoint_End, second, TextPatternRangeEndpoint_Start).ok()?;
        let length = between.GetText(-1).ok()?.len() as isize;
        Some(if order <= 0 { length } else { -length })
    }
}

/// The point at UTF-16 `offset`, reached from `anchor`. `None` when the
/// provider cannot get there exactly (e.g. an offset inside a `\r\n` the
/// provider counts as one character).
pub fn point_at(anchor: &Anchor, offset: usize) -> Option<IUIAutomationTextRange> {
    let point = start_point(&anchor.point)?;
    let mut at = anchor.offset as isize;
    for _ in 0..8 {
        let difference = offset as isize - at;
        if difference == 0 {
            return Some(point);
        }
        let moved = unsafe { point.Move(TextUnit_Character, i32::try_from(difference).ok()?) }.ok()?;
        if moved == 0 {
            return None;
        }
        at = anchor.offset as isize + distance(&anchor.point, &point)?;
    }
    None
}

/// The range of UTF-16 offsets `start..end`.
pub fn range_between(anchor: &Anchor, start: usize, end: usize) -> Option<IUIAutomationTextRange> {
    let from = point_at(anchor, start)?;
    let to = point_at(&Anchor { offset: start, point: from.clone() }, end)?;
    unsafe {
        let range = from.Clone().ok()?;
        range.MoveEndpointByRange(TextPatternRangeEndpoint_End, &to, TextPatternRangeEndpoint_Start).ok()?;
        Some(range)
    }
}

/// The anchor closest to `offset`.
pub fn nearest(anchors: &[Anchor], offset: usize) -> Option<&Anchor> {
    anchors.iter().min_by_key(|anchor| anchor.offset.abs_diff(offset))
}
