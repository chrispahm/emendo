//! Word documents (and Outlook mails, which use Word's editor): read through
//! the paragraph table (`paragraphs.rs`), one paragraph per `GetText`.
//!
//! The table of a document is built when it first has the focus, in steps
//! of `BUILD_BUDGET` per poll (about 1.4 ms per paragraph: a second for 70
//! pages), and between polls in slices while the monitor waits, also when
//! the document has lost the focus or was found open (`Documents::adopt`).
//! Until it is complete the document is not reported. Each poll then
//! re-reads the caret's paragraph and the paragraphs on screen, and a few more
//! in turn (`SWEEP_BUDGET`), and patches the table where they changed.
//!
//! Tracked deletions: `AnnotationTypes` of a whole paragraph lists every
//! annotation in it (0.6 ms); only a paragraph that contains a
//! `DeletionChange` is gone through by format runs (about 3 ms per run), which
//! separate the deleted text exactly (2026-11-11, 17 of 705 paragraphs).
//!
//! When the types vary across a paragraph (Outlook's own spelling and
//! grammar marks do that on every flagged word), whether it holds a deletion
//! is not known from them. Such a paragraph is only gone through when the
//! document has tracked changes at all (`note_document`, asked through the
//! object model): Outlook answers slowly after every change, and the runs of
//! a paragraph full of flagged words took seconds per poll and per underline
//! (2026-12-03).

use std::cell::{Cell, RefCell};
use std::cmp::Ordering;
use std::collections::HashMap;
use std::ffi::c_void;
use std::time::{Duration, Instant};

use windows::Win32::{
    System::{
        Com::SAFEARRAY,
        Ole::{SafeArrayAccessData, SafeArrayGetLBound, SafeArrayGetUBound, SafeArrayUnaccessData},
        Variant::{VariantClear, VT_ARRAY, VT_EMPTY, VT_I4},
    },
    UI::Accessibility::{
        IUIAutomationTextPattern, IUIAutomationTextRange, TextPatternRangeEndpoint_End, TextPatternRangeEndpoint_Start,
        TextUnit_Format, TextUnit_Paragraph, UIA_AnnotationTypesAttributeId,
    },
};

use super::paragraphs::{Paragraphs, Provider, Text};
use super::ranges::{point_at, range_between, start_point, Anchor};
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
/// UIA's `AnnotationType_DeletionChange`: a tracked deletion.
const DELETION_CHANGE: i32 = 60012;
/// Format runs gone through in one paragraph at most.
const RUN_LIMIT: usize = 2_000;
/// Paragraphs read after an edit to find a text or a point at most.
const FRESH_LIMIT: usize = 50;

pub type Table = Paragraphs<IUIAutomationTextRange>;

/// How long a document's answer to "any tracked changes?" is kept.
const REVISIONS_KEPT: Duration = Duration::from_secs(2);
/// The marks of a paragraph whose mixed annotation types were not gone
/// through: never equal to real ones, so it is read fully once the document
/// has tracked changes.
const UNCHECKED: i32 = -2;

thread_local! {
    /// Per `_WwG` window: when it was asked and whether it has no tracked changes.
    static REVISIONS: RefCell<HashMap<isize, (Instant, bool)>> = RefCell::new(HashMap::new());
    /// The document read now has no tracked changes (`note_document`).
    static WITHOUT_REVISIONS: Cell<bool> = const { Cell::new(false) };
}

/// Before reading the document of `window`: whether its paragraphs with
/// mixed annotation types must be gone through for deletions.
pub fn note_document(window: isize) {
    let without = REVISIONS.with(|cache| {
        let mut cache = cache.borrow_mut();
        match cache.get(&window) {
            Some((asked, without)) if asked.elapsed() < REVISIONS_KEPT => *without,
            _ => {
                let without = super::office::has_revisions(window) == Some(false);
                cache.insert(window, (Instant::now(), without));
                without
            }
        }
    });
    WITHOUT_REVISIONS.with(|flag| flag.set(without));
}

/// The ints of a one-dimensional SAFEARRAY (owned by its VARIANT).
unsafe fn ints(array: *mut SAFEARRAY) -> Vec<i32> {
    let mut values = Vec::new();
    if array.is_null() {
        return values;
    }
    if let (Ok(lower), Ok(upper)) = (SafeArrayGetLBound(array, 1), SafeArrayGetUBound(array, 1)) {
        let mut data: *mut c_void = std::ptr::null_mut();
        if upper >= lower && SafeArrayAccessData(array, &mut data).is_ok() {
            values.extend_from_slice(std::slice::from_raw_parts(data as *const i32, (upper - lower + 1) as usize));
            let _ = SafeArrayUnaccessData(array);
        }
    }
    values
}

/// The annotation types of `range`; `None` when they vary across it (or
/// cannot be read).
fn annotation_types(range: &IUIAutomationTextRange) -> Option<Vec<i32>> {
    unsafe {
        let mut value = range.GetAttributeValue(UIA_AnnotationTypesAttributeId).ok()?;
        let inner = &value.Anonymous.Anonymous;
        let types = if inner.vt == VT_EMPTY {
            Some(Vec::new())
        } else if inner.vt.0 == VT_ARRAY.0 | VT_I4.0 {
            Some(ints(inner.Anonymous.parray))
        } else {
            None
        };
        let _ = VariantClear(&mut value);
        types
    }
}

/// The tracked deletions in `range` (raw offsets), found by format runs.
/// `None` when the runs do not add up to the text.
fn deleted_runs(range: &IUIAutomationTextRange, length: usize) -> Option<Vec<(usize, usize)>> {
    let mut point = start_point(range)?;
    let mut at = 0;
    let mut deleted: Vec<(usize, usize)> = Vec::new();
    for _ in 0..RUN_LIMIT {
        unsafe {
            if point.CompareEndpoints(TextPatternRangeEndpoint_Start, range, TextPatternRangeEndpoint_End).ok()? >= 0 {
                break;
            }
            let run = point.Clone().ok()?;
            if run.MoveEndpointByUnit(TextPatternRangeEndpoint_End, TextUnit_Format, 1).ok()? == 0 {
                break;
            }
            if run.CompareEndpoints(TextPatternRangeEndpoint_End, range, TextPatternRangeEndpoint_End).ok()? > 0 {
                run.MoveEndpointByRange(TextPatternRangeEndpoint_End, range, TextPatternRangeEndpoint_End).ok()?;
            }
            // A run must move on; it may have no text (a footnote mark is a
            // run of its own whose GetText is empty, 2026-11-11).
            if run.CompareEndpoints(TextPatternRangeEndpoint_End, &point, TextPatternRangeEndpoint_Start).ok()? <= 0 {
                break;
            }
            let run_length = run.GetText(-1).ok()?.len();
            if run_length > 0 && annotation_types(&run).is_some_and(|types| types.contains(&DELETION_CHANGE)) {
                match deleted.last_mut() {
                    Some(last) if last.1 == at => last.1 = at + run_length,
                    _ => deleted.push((at, at + run_length)),
                }
            }
            at += run_length;
            point = end_point(&run)?;
        }
    }
    (at == length).then_some(deleted)
}

/// The text of `range` with its tracked deletions. `previous`: see
/// `Provider::read`.
pub fn read_text(range: &IUIAutomationTextRange, previous: Option<&Text>) -> Option<Text> {
    let raw = unsafe { range.GetText(-1) }.ok()?.to_vec();
    let types = annotation_types(range);
    // Mixed types get a mark of their own, so a change to them is noticed.
    let has_deletion = types.as_ref().is_none_or(|types| types.contains(&DELETION_CHANGE));
    if types.is_none() && WITHOUT_REVISIONS.with(Cell::get) {
        return Some(Text::new(raw, vec![UNCHECKED], Vec::new()));
    }
    let marks = types.unwrap_or_else(|| vec![-1]);
    if !has_deletion {
        return Some(Text::new(raw, marks, Vec::new()));
    }
    if let Some(previous) = previous.filter(|previous| previous.raw == raw && previous.marks == marks) {
        return Some(previous.clone());
    }
    let deleted = deleted_runs(range, raw.len()).unwrap_or_else(|| {
        log!("[emendo] word-deletions runs do not add up to the text");
        Vec::new()
    });
    Some(Text::new(raw, marks, deleted))
}

/// The text of `range` without its tracked deletions.
pub fn visible_text(range: &IUIAutomationTextRange) -> Option<String> {
    Some(String::from_utf16_lossy(&read_text(range, None)?.visible))
}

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

    fn read(&self, range: &IUIAutomationTextRange, previous: Option<&Text>) -> Option<Text> {
        read_text(range, previous)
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
    /// The whole document, for building its table between polls.
    range: IUIAutomationTextRange,
}

impl Document {
    fn new(window: isize, range: &IUIAutomationTextRange) -> Self {
        let table = Paragraphs::new(&WordText { document: range });
        Document { window, table, started: Instant::now(), range: range.clone() }
    }

    /// Builds the table until `deadline`: whether it is complete, `None` when
    /// a read failed.
    fn build(&mut self, deadline: Instant) -> Option<bool> {
        note_document(self.window);
        let range = self.range.clone();
        let complete = self.table.build(&WordText { document: &range }, deadline)?;
        if complete {
            log!(
                "[emendo] word-table built paragraphs={} length={} ms={}",
                self.table.count(),
                self.table.total(),
                self.started.elapsed().as_millis()
            );
        }
        Some(complete)
    }
}

/// The tables of the most recently focused Word documents, newest first,
/// then those of documents found open (`adopt`).
#[derive(Default)]
pub struct Documents(Vec<Document>);

impl Documents {
    /// The complete table of a document, if there is one.
    pub fn table(&self, window: isize) -> Option<&Table> {
        self.0.iter().find(|document| document.window == window).map(|document| &document.table).filter(|table| table.is_complete())
    }

    pub fn knows(&self, window: isize) -> bool {
        self.0.iter().any(|document| document.window == window)
    }

    /// Whether a table is still being built.
    pub fn building(&self) -> bool {
        self.0.iter().any(|document| !document.table.is_complete())
    }

    /// Builds the first unfinished table until `deadline`. Runs between polls,
    /// so a long document is ready sooner and also while it is not in front;
    /// one that can no longer be read is dropped.
    pub fn build_some(&mut self, deadline: Instant) {
        let Some(index) = self.0.iter().position(|document| !document.table.is_complete()) else { return };
        if self.0[index].build(deadline).is_none() {
            log!("[emendo] word-table dropped (not readable)");
            self.0.remove(index);
        }
    }

    /// Starts the table of a document that is open but not focused, behind
    /// the focused ones and only while there is room for it.
    pub fn adopt(&mut self, window: isize, range: &IUIAutomationTextRange) {
        if !self.knows(window) && self.0.len() < KEPT_DOCUMENTS {
            log!("[emendo] word-table adopted window={window:#x}");
            self.0.push(Document::new(window, range));
        }
    }

    fn take(&mut self, window: isize, range: &IUIAutomationTextRange) -> Document {
        match self.0.iter().position(|document| document.window == window) {
            Some(index) => {
                let mut document = self.0.remove(index);
                document.range = range.clone();
                document
            }
            None => Document::new(window, range),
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

fn text_of(units: &[u16]) -> String {
    String::from_utf16_lossy(units)
}

/// Reads a Word document. `None` while its table is being built. The
/// paragraphs at the caret and on screen (and a few others) are brought up
/// to date first; a failure there means the table can no longer be trusted.
pub fn read(
    window: isize,
    pattern: &IUIAutomationTextPattern,
    document_range: &IUIAutomationTextRange,
    documents: &mut Documents,
    selected: Option<&IUIAutomationTextRange>,
) -> Option<Reading> {
    let started = Instant::now();
    let mut phases: Vec<(&str, Duration)> = Vec::new();
    let mut lap = Instant::now();
    let mut mark = |name: &'static str, phases: &mut Vec<(&str, Duration)>| {
        phases.push((name, lap.elapsed()));
        lap = Instant::now();
    };
    note_document(window);
    mark("note", &mut phases);
    let provider = WordText { document: document_range };
    let mut document = documents.take(window, document_range);
    let reading = (|| {
        if !document.table.is_complete() {
            let built = document.build(Instant::now() + BUILD_BUDGET);
            mark("build", &mut phases);
            match built {
                Some(true) => {}
                Some(false) => return Some(None),
                None => return None,
            }
        }
        let caret_point = selected.and_then(start_point);
        let visible = visible_ranges(pattern);
        mark("visible", &mut phases);
        if let Some(caret) = caret_point.as_ref() {
            document.table.refresh_at(&provider, caret)?;
        }
        mark("caret", &mut phases);
        for range in &visible {
            let index = document.table.index_of(&provider, range)?;
            document.table.refresh(&provider, index)?;
        }
        mark("on-screen", &mut phases);
        document.table.sweep(&provider, Instant::now() + SWEEP_BUDGET)?;
        mark("sweep", &mut phases);
        let parts = snapshot_parts(&document.table, &provider, caret_point.as_ref(), selected, &visible);
        mark("parts", &mut phases);
        Some(Some(parts))
    })();
    if started.elapsed() >= Duration::from_millis(400) {
        let phases: Vec<String> = phases.iter().map(|(name, took)| format!("{name}={}ms", took.as_millis())).collect();
        log!("[emendo] word-read slow took={}ms {}", started.elapsed().as_millis(), phases.join(" "));
    }
    match reading {
        Some(reading) => {
            documents.put(document);
            reading
        }
        None => {
            // A read failed or an edit could not be followed: start over.
            log!("[emendo] word-table rebuilt");
            documents.put(Document::new(window, document_range));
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
        Some(paragraph_around(&text_of(&table.entry(index).text.visible), table.start(index), caret))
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

/// The range of visible offsets `start..end`: translated into raw offsets
/// from the start of the paragraph that holds `start` (tracked deletions at
/// the start are skipped, at the end left out) and moved to from there.
pub fn range(table: &Table, start: usize, end: usize) -> Option<IUIAutomationTextRange> {
    let first = table.index_at(start)?;
    let mut last = table.index_at(end)?;
    if end > start && last > first && table.start(last) == end {
        last -= 1;
    }
    let raw_start = table.entry(first).text.to_raw(start - table.start(first), true);
    let before_last: usize = (first..last).map(|index| table.entry(index).text.raw.len()).sum();
    let raw_end = before_last + table.entry(last).text.to_raw(end - table.start(last), false);
    let anchor = Anchor { offset: 0, point: start_point(&table.entry(first).range)? };
    range_between(&anchor, raw_start, raw_end.max(raw_start))
}

/// The point at visible offset `offset` (after tracked deletions there).
pub fn point(table: &Table, offset: usize) -> Option<IUIAutomationTextRange> {
    let index = table.index_at(offset)?;
    let raw = table.entry(index).text.to_raw(offset - table.start(index), true);
    point_at(&Anchor { offset: 0, point: start_point(&table.entry(index).range)? }, raw)
}

/// Walks the paragraphs as they are now, from the one that held `from`
/// before an edit (its start and everything before it unchanged), and calls
/// `visit` with each paragraph, its text and its visible offset until it
/// answers.
fn walk_fresh<T>(
    table: &Table,
    provider: &WordText,
    from: usize,
    mut visit: impl FnMut(&IUIAutomationTextRange, &Text, usize) -> Option<T>,
) -> Option<T> {
    let index = table.index_at(from)?;
    let mut position = table.start(index);
    let mut paragraph = provider.paragraph(&table.entry(index).range)?;
    for _ in 0..FRESH_LIMIT {
        let text = provider.read(&paragraph, None)?;
        if let Some(found) = visit(&paragraph, &text, position) {
            return Some(found);
        }
        position += text.len();
        paragraph = provider.next(&paragraph)?;
    }
    None
}

/// The visible text from `start`, up to `length` units, as it is now, and
/// whether the text went on as far as `start + length`.
fn read_units(table: &Table, provider: &WordText, start: usize, length: usize) -> (Vec<u16>, bool) {
    let end = start + length;
    let mut units = Vec::with_capacity(length);
    let complete = walk_fresh(table, provider, start, |_, text, position| {
        let from = start.saturating_sub(position).min(text.len());
        let to = end.saturating_sub(position).min(text.len());
        units.extend_from_slice(&text.visible[from..to.max(from)]);
        (position + text.len() >= end).then_some(())
    })
    .is_some();
    (units, complete)
}

/// The visible text `start..start + length` as it is now, after edits at or
/// after `start` that the table has not seen yet.
pub fn read_fresh(table: &Table, provider: &WordText, start: usize, length: usize) -> Option<String> {
    let (units, complete) = read_units(table, provider, start, length);
    complete.then(|| String::from_utf16_lossy(&units))
}

/// Like `read_fresh`, but what there is when the text ends before `start +
/// length`: for the log of a replacement that did not read back.
pub fn read_fresh_upto(table: &Table, provider: &WordText, start: usize, length: usize) -> Vec<u16> {
    read_units(table, provider, start, length).0
}

/// The point at visible offset `offset` as the text is now, after edits at
/// or after `from` that the table has not seen yet.
pub fn point_fresh(table: &Table, provider: &WordText, from: usize, offset: usize) -> Option<IUIAutomationTextRange> {
    walk_fresh(table, provider, from, |paragraph, text, position| {
        if offset > position + text.len() {
            return None;
        }
        let raw = text.to_raw(offset.saturating_sub(position), true);
        Some(point_at(&Anchor { offset: 0, point: start_point(paragraph)? }, raw))
    })?
}
