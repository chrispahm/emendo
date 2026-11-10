//! Word documents (and Outlook mails, which use Word's editor): read through
//! the paragraph table (`paragraphs.rs`), one paragraph per `GetText`.
//!
//! The table of a document is built when it first has the focus, in steps
//! of `BUILD_BUDGET` per poll (about 1.4 ms per paragraph: a second for 70
//! pages). Until it is complete the document is not reported. Each poll then
//! re-reads the caret's paragraph and the paragraphs on screen, and a few more
//! in turn (`SWEEP_BUDGET`), and patches the table where they changed.

use std::cmp::Ordering;
use std::time::{Duration, Instant};

use windows::Win32::UI::Accessibility::{
    IUIAutomationTextPattern, IUIAutomationTextRange, TextPatternRangeEndpoint_End, TextPatternRangeEndpoint_Start,
    TextUnit_Paragraph,
};

use super::paragraphs::{Paragraphs, Provider};
use super::ranges::{start_point, Anchor};
use super::Reading;
use crate::platform::text::{paragraph_around, whole_paragraphs, FULL_TEXT_LIMIT, VISIBLE_LIMIT, VISIBLE_MARGIN};
use crate::platform::{TextRange, SELECTION_LIMIT};

/// Time per poll for building a table.
const BUILD_BUDGET: Duration = Duration::from_millis(100);
/// Time per poll for checking paragraphs away from the caret and the screen.
const SWEEP_BUDGET: Duration = Duration::from_millis(5);
/// Tables kept for documents that lost the focus, so switching between
/// documents does not rebuild them.
const KEPT_DOCUMENTS: usize = 4;

type Table = Paragraphs<IUIAutomationTextRange>;

/// The UIA side of the paragraph table.
pub struct WordText<'a> {
    pub document: &'a IUIAutomationTextRange,
}

impl Provider for WordText<'_> {
    type Range = IUIAutomationTextRange;

    fn first(&self) -> Option<IUIAutomationTextRange> {
        self.paragraph(self.document)
    }

    fn paragraph(&self, at: &IUIAutomationTextRange) -> Option<IUIAutomationTextRange> {
        let paragraph = start_point(at)?;
        unsafe { paragraph.ExpandToEnclosingUnit(TextUnit_Paragraph) }.ok()?;
        Some(paragraph)
    }

    fn next(&self, paragraph: &IUIAutomationTextRange) -> Option<IUIAutomationTextRange> {
        // As measured (spec, section 2): move a point by one paragraph and
        // expand it; at the end the move stops or lands in the same paragraph.
        let point = start_point(paragraph)?;
        if unsafe { point.Move(TextUnit_Paragraph, 1) }.ok()? == 0 {
            return None;
        }
        let next = self.paragraph(&point)?;
        (self.compare_starts(&next, paragraph)? == Ordering::Greater).then_some(next)
    }

    fn read(&self, range: &IUIAutomationTextRange) -> Option<Vec<u16>> {
        Some(unsafe { range.GetText(-1) }.ok()?.to_vec())
    }

    fn compare_starts(&self, a: &IUIAutomationTextRange, b: &IUIAutomationTextRange) -> Option<Ordering> {
        let order = unsafe { a.CompareEndpoints(TextPatternRangeEndpoint_Start, b, TextPatternRangeEndpoint_Start) }.ok()?;
        Some(order.cmp(&0))
    }

    fn prefix_len(&self, paragraph: &IUIAutomationTextRange, point: &IUIAutomationTextRange) -> Option<usize> {
        if self.compare_starts(point, paragraph)? != Ordering::Greater {
            return Some(0);
        }
        unsafe {
            let prefix = paragraph.Clone().ok()?;
            prefix.MoveEndpointByRange(TextPatternRangeEndpoint_End, point, TextPatternRangeEndpoint_Start).ok()?;
            Some(prefix.GetText(-1).ok()?.len())
        }
    }
}

struct Document {
    /// The `_WwG` window, which identifies the document.
    window: isize,
    table: Table,
    started: Instant,
}

/// The tables of the most recently focused Word documents, newest first.
#[derive(Default)]
pub struct Documents(Vec<Document>);

impl Documents {
    /// The complete table of a document, if there is one.
    pub fn table(&self, window: isize) -> Option<&Table> {
        self.0.iter().find(|document| document.window == window).map(|document| &document.table).filter(|table| table.is_complete())
    }

    fn take(&mut self, window: isize, provider: &WordText) -> Document {
        match self.0.iter().position(|document| document.window == window) {
            Some(index) => self.0.remove(index),
            None => Document { window, table: Paragraphs::new(provider), started: Instant::now() },
        }
    }

    fn put(&mut self, document: Document) {
        self.0.insert(0, document);
        self.0.truncate(KEPT_DOCUMENTS);
    }
}

/// The point at the end of `range`.
pub fn end_point(range: &IUIAutomationTextRange) -> Option<IUIAutomationTextRange> {
    unsafe {
        let point = range.Clone().ok()?;
        point.MoveEndpointByRange(TextPatternRangeEndpoint_Start, &point, TextPatternRangeEndpoint_End).ok()?;
        Some(point)
    }
}

fn visible_ranges(pattern: &IUIAutomationTextPattern) -> Vec<IUIAutomationTextRange> {
    unsafe {
        let Ok(ranges) = pattern.GetVisibleRanges() else { return Vec::new() };
        let count = ranges.Length().unwrap_or(0);
        (0..count).filter_map(|index| ranges.GetElement(index).ok()).collect()
    }
}

/// Brings the paragraphs at the caret and on screen (and a few others) up to
/// date. `None`: the table can no longer be trusted.
fn refresh(
    table: &mut Table,
    provider: &WordText,
    caret: Option<&IUIAutomationTextRange>,
    visible: &[IUIAutomationTextRange],
) -> Option<()> {
    if let Some(caret) = caret {
        table.refresh_at(provider, caret)?;
    }
    for range in visible {
        let index = table.index_of(provider, range)?;
        table.refresh(provider, index)?;
    }
    table.sweep(provider, Instant::now() + SWEEP_BUDGET)
}

fn text_of(units: &[u16]) -> String {
    String::from_utf16_lossy(units)
}

/// Reads a Word document. `None` while its table is being built.
pub fn read(
    window: isize,
    pattern: &IUIAutomationTextPattern,
    document_range: &IUIAutomationTextRange,
    documents: &mut Documents,
    selected: Option<&IUIAutomationTextRange>,
) -> Option<Reading> {
    let provider = WordText { document: document_range };
    let mut document = documents.take(window, &provider);
    let reading = (|| {
        if !document.table.is_complete() {
            let complete = document.table.build(&provider, Instant::now() + BUILD_BUDGET);
            match complete {
                Some(true) => log!(
                    "[emendo] word-table built paragraphs={} length={} ms={}",
                    document.table.count(),
                    document.table.total(),
                    document.started.elapsed().as_millis()
                ),
                Some(false) => return Some(None),
                None => return None,
            }
        }
        let caret_point = selected.and_then(start_point);
        let visible = visible_ranges(pattern);
        refresh(&mut document.table, &provider, caret_point.as_ref(), &visible)?;
        Some(Some(snapshot_parts(&document.table, &provider, caret_point.as_ref(), selected, &visible)))
    })();
    match reading {
        Some(reading) => {
            documents.put(document);
            reading
        }
        None => {
            // A read failed or an edit could not be followed: start over.
            log!("[emendo] word-table rebuilt");
            documents.put(Document { window, table: Paragraphs::new(&provider), started: Instant::now() });
            None
        }
    }
}

fn snapshot_parts(
    table: &Table,
    provider: &WordText,
    caret_point: Option<&IUIAutomationTextRange>,
    selected: Option<&IUIAutomationTextRange>,
    visible_ranges: &[IUIAutomationTextRange],
) -> Reading {
    let length = table.total();
    let caret = caret_point.and_then(|point| table.offset_of(provider, point));
    let selection_end = selected.and_then(end_point).and_then(|point| table.offset_of(provider, &point));
    let selection = caret
        .zip(selection_end)
        .filter(|(start, end)| end > start)
        .map(|(start, end)| TextRange { start, end });
    let selected_text = selection
        .filter(|range| range.end - range.start <= SELECTION_LIMIT)
        .map(|range| text_of(&table.slice(range.start, range.end)));
    let paragraph = caret.and_then(|caret| {
        let index = table.index_at(caret)?;
        Some(paragraph_around(&text_of(&table.entry(index).text), table.start(index), caret))
    });
    let visible = (|| {
        let first = visible_ranges.first()?;
        let start = table.offset_of(provider, first)?;
        let end = table.offset_of(provider, &end_point(visible_ranges.last()?)?)?;
        (start <= end).then_some(TextRange { start, end })
    })();
    let (text, visible_text) = if length <= FULL_TEXT_LIMIT {
        (Some(text_of(&table.units())), None)
    } else {
        let visible_text = visible.and_then(|visible| {
            let start = visible.start.saturating_sub(VISIBLE_MARGIN);
            let end = (visible.end + VISIBLE_MARGIN).min(length).min(start + VISIBLE_LIMIT);
            whole_paragraphs(&text_of(&table.slice(start, end)), start, length)
        });
        (None, visible_text)
    };
    Reading { length, text, caret, selection, selected_text, paragraph, visible, visible_text }
}

/// A point of known offset near `offset`: the start of its paragraph.
pub fn anchor(table: &Table, offset: usize) -> Option<Anchor> {
    let index = table.index_at(offset)?;
    Some(Anchor { offset: table.start(index), point: start_point(&table.entry(index).range)? })
}
