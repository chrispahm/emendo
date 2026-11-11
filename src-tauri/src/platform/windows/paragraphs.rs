//! Word's paragraph table (spec, section 3 and findings 14, 17 and 18).
//!
//! Word cannot be read as one text: `GetText` stops at 65,000 units and a
//! range over several paragraphs can end early (at fields) without an error.
//! Single paragraphs always read exactly, and kept ranges follow edits. So the
//! document is kept as a table of its paragraphs: each entry holds the
//! paragraph's range and its text, and an entry's offset is the sum of the
//! lengths before it.
//!
//! Tracked deletions ("Änderungen nachverfolgen") stay in Word's text, struck
//! through. They are not part of the text that is checked: each paragraph's
//! `Text` knows its deleted parts, offsets count only the visible text, and
//! `to_raw`/`to_visible` translate within a paragraph.
//!
//! The table is generic over the provider (`Provider`), so its logic is tested
//! here against a fake document; `word.rs` implements it with UIA ranges.
//!
//! Keeping the table current: an entry whose text changed but still has the
//! same paragraph marks is updated in place. One whose marks changed (Enter
//! splits a kept range, deleting a mark merges two) is "re-walked": the
//! paragraphs are read again from its start until the walk reaches the start
//! of a later entry, and the entries in between are replaced.

use std::cmp::Ordering;
use std::time::Instant;

use crate::platform::text::is_paragraph_separator;

/// A re-walk that reads more paragraphs than this gives up (the caller
/// rebuilds the table): the edit was not local.
const REWALK_LIMIT: usize = 200;

/// A paragraph's text as Word has it, and what of it is shown.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Text {
    /// The text as `GetText` returns it, tracked deletions included.
    pub raw: Vec<u16>,
    /// The annotation types Word reports for the paragraph: while they and
    /// `raw` stay the same, so do the deletions.
    pub marks: Vec<i32>,
    /// Tracked deletions: ranges of `raw`, in order.
    pub deleted: Vec<(usize, usize)>,
    /// `raw` without the deletions: the text that is checked.
    pub visible: Vec<u16>,
}

impl Text {
    pub fn new(raw: Vec<u16>, marks: Vec<i32>, deleted: Vec<(usize, usize)>) -> Self {
        let mut kept: Vec<(usize, usize)> = Vec::new();
        for (start, end) in deleted {
            let from = kept.last().map_or(0, |last| last.1);
            if start >= from && start < end && end <= raw.len() {
                kept.push((start, end));
            }
        }
        let mut visible = Vec::with_capacity(raw.len());
        let mut at = 0;
        for &(start, end) in &kept {
            visible.extend_from_slice(&raw[at..start]);
            at = end;
        }
        visible.extend_from_slice(&raw[at..]);
        Self { raw, marks, deleted: kept, visible }
    }

    /// A text without tracked changes.
    #[cfg(test)]
    pub fn plain(raw: Vec<u16>) -> Self {
        Self::new(raw, Vec::new(), Vec::new())
    }

    /// Length of the visible text.
    pub fn len(&self) -> usize {
        self.visible.len()
    }

    /// The visible offset of raw offset `raw` (inside a deletion: where the
    /// deletion is).
    pub fn to_visible(&self, raw: usize) -> usize {
        let raw = raw.min(self.raw.len());
        let hidden: usize = self.deleted.iter().map(|&(start, end)| raw.clamp(start, end) - start).sum();
        raw - hidden
    }

    /// The raw offset of visible offset `visible`. Where a deletion sits at
    /// that point, the offset before it, or after it with `skip_deleted` (the
    /// start of a span skips deleted text, its end stops before it).
    pub fn to_raw(&self, visible: usize, skip_deleted: bool) -> usize {
        let (mut raw_at, mut shown) = (0, 0);
        for &(start, end) in &self.deleted {
            let before = start - raw_at;
            if visible < shown + before || (visible == shown + before && !skip_deleted) {
                return raw_at + (visible - shown);
            }
            shown += before;
            raw_at = end;
        }
        (raw_at + visible.saturating_sub(shown)).min(self.raw.len())
    }
}

/// What the table needs from a text provider.
pub trait Provider {
    type Range: Clone;
    /// The first paragraph of the document.
    fn first(&self) -> Option<Self::Range>;
    /// The paragraph that contains the start of `at`.
    fn paragraph(&self, at: &Self::Range) -> Option<Self::Range>;
    /// The paragraph after `paragraph`; `None` at the end of the document.
    fn next(&self, paragraph: &Self::Range) -> Option<Self::Range>;
    /// The text of `range`. `previous` is what was read there before: when
    /// the raw text and the marks are unchanged, its deletions can be reused.
    fn read(&self, range: &Self::Range, previous: Option<&Text>) -> Option<Text>;
    /// The order of the start of `a` and the start of `b`.
    fn compare_starts(&self, a: &Self::Range, b: &Self::Range) -> Option<Ordering>;
    /// Number of raw UTF-16 units from the start of `paragraph` to the start of `point`.
    fn prefix_len(&self, paragraph: &Self::Range, point: &Self::Range) -> Option<usize>;
}

pub struct Entry<R> {
    pub range: R,
    pub text: Text,
}

pub struct Paragraphs<R> {
    entries: Vec<Entry<R>>,
    /// `starts[i]` is the offset of entry `i`; one more element holds the total.
    starts: Vec<usize>,
    /// While the table is being built: the next paragraph to read.
    next: Option<R>,
    complete: bool,
    /// Where the next background check (`sweep`) continues.
    sweep_at: usize,
}

/// Whether two texts of the same paragraph have the same paragraph marks:
/// then an edit changed only the text inside it.
fn same_shape(old: &[u16], new: &[u16]) -> bool {
    let marks = |text: &[u16]| text.iter().filter(|unit| is_paragraph_separator(**unit)).count();
    let ends_with_mark = |text: &[u16]| text.last().is_some_and(|unit| is_paragraph_separator(*unit));
    !new.is_empty() && marks(old) == marks(new) && ends_with_mark(old) == ends_with_mark(new)
}

impl<R: Clone> Paragraphs<R> {
    /// An empty table that `build` fills from the start of the document.
    pub fn new<P: Provider<Range = R>>(provider: &P) -> Self {
        Self { entries: Vec::new(), starts: vec![0], next: provider.first(), complete: false, sweep_at: 0 }
    }

    /// Reads paragraphs until the table is complete or `deadline` has passed.
    /// Returns whether the table is complete; `None` when a read failed.
    pub fn build<P: Provider<Range = R>>(&mut self, provider: &P, deadline: Instant) -> Option<bool> {
        while let Some(paragraph) = self.next.take() {
            let text = provider.read(&paragraph, None)?;
            self.next = provider.next(&paragraph);
            self.starts.push(self.total() + text.len());
            self.entries.push(Entry { range: paragraph, text });
            if Instant::now() >= deadline {
                break;
            }
        }
        self.complete = self.next.is_none();
        Some(self.complete)
    }

    pub fn is_complete(&self) -> bool {
        self.complete
    }

    pub fn count(&self) -> usize {
        self.entries.len()
    }

    pub fn entry(&self, index: usize) -> &Entry<R> {
        &self.entries[index]
    }

    pub fn start(&self, index: usize) -> usize {
        self.starts[index]
    }

    /// Length of the document in UTF-16 units.
    pub fn total(&self) -> usize {
        *self.starts.last().unwrap_or(&0)
    }

    /// The entry containing `offset` (the last one for the end of the text).
    pub fn index_at(&self, offset: usize) -> Option<usize> {
        if self.entries.is_empty() || offset > self.total() {
            return None;
        }
        let after = self.starts[..self.entries.len()].partition_point(|start| *start <= offset);
        Some(after.saturating_sub(1))
    }

    /// The entry containing the start of `point`: the last one starting at
    /// or before it.
    pub fn index_of<P: Provider<Range = R>>(&self, provider: &P, point: &R) -> Option<usize> {
        let (mut low, mut high) = (0, self.entries.len());
        while low < high {
            let middle = (low + high) / 2;
            if provider.compare_starts(&self.entries[middle].range, point)? == Ordering::Greater {
                high = middle;
            } else {
                low = middle + 1;
            }
        }
        low.checked_sub(1)
    }

    /// UTF-16 offset (in the visible text) of the start of `point`.
    pub fn offset_of<P: Provider<Range = R>>(&self, provider: &P, point: &R) -> Option<usize> {
        let index = self.index_of(provider, point)?;
        let local = provider.prefix_len(&self.entries[index].range, point)?;
        Some(self.starts[index] + self.entries[index].text.to_visible(local))
    }

    /// The text from `start` to `end` (UTF-16 offsets).
    pub fn slice(&self, start: usize, end: usize) -> Vec<u16> {
        let (Some(first), Some(last)) = (self.index_at(start), self.index_at(end)) else {
            return Vec::new();
        };
        let mut units = Vec::with_capacity(end.saturating_sub(start));
        for index in first..=last {
            let text = &self.entries[index].text.visible;
            let from = start.saturating_sub(self.starts[index]).min(text.len());
            let to = end.saturating_sub(self.starts[index]).min(text.len());
            units.extend_from_slice(&text[from..to.max(from)]);
        }
        units
    }

    /// The whole text.
    pub fn units(&self) -> Vec<u16> {
        self.slice(0, self.total())
    }

    fn recount(&mut self, from: usize) {
        self.starts.truncate(from + 1);
        for index in from..self.entries.len() {
            let next = self.starts[index] + self.entries[index].text.len();
            self.starts.push(next);
        }
    }

    /// Reads entry `index` again and brings the table in line with it.
    /// Returns whether anything changed; `None` when the table can no longer
    /// be trusted (rebuild it).
    pub fn refresh<P: Provider<Range = R>>(&mut self, provider: &P, index: usize) -> Option<bool> {
        self.refresh_entry(provider, index, true)
    }

    /// `refresh`; `reuse` lets the provider keep the deletions it found
    /// before when the raw text and the marks are unchanged. That misses a
    /// deletion that moved within the paragraph ("endete" with the last "e"
    /// deleted, then the middle one instead): the caret's paragraph, where
    /// such edits happen, is read without it.
    fn refresh_entry<P: Provider<Range = R>>(&mut self, provider: &P, index: usize, reuse: bool) -> Option<bool> {
        let entry = self.entries.get(index)?;
        let text = provider.read(&entry.range, reuse.then_some(&entry.text))?;
        if text == entry.text {
            return Some(false);
        }
        if same_shape(&entry.text.raw, &text.raw) {
            self.entries[index].text = text;
            self.recount(index);
        } else {
            self.rewalk(provider, index)?;
        }
        Some(true)
    }

    /// Checks that the paragraph containing `point` is the entry the table
    /// has for it (its start was not moved by an edit that merged paragraphs)
    /// and that the entry's text is current. The entry takes the fresh
    /// paragraph range: text typed at the end of the document (after the last
    /// paragraph, which has no mark in Outlook) lies outside the kept range.
    pub fn refresh_at<P: Provider<Range = R>>(&mut self, provider: &P, point: &R) -> Option<bool> {
        let index = self.index_of(provider, point)?;
        let paragraph = provider.paragraph(point)?;
        if provider.compare_starts(&paragraph, &self.entries[index].range)? != Ordering::Equal {
            self.rewalk(provider, index)?;
            return Some(true);
        }
        self.entries[index].range = paragraph;
        self.refresh_entry(provider, index, false)
    }

    /// Reads the paragraphs again from entry `from` until the walk reaches
    /// the start of a later entry, and replaces the entries in between.
    fn rewalk<P: Provider<Range = R>>(&mut self, provider: &P, mut from: usize) -> Option<()> {
        // An entry whose start is no longer a paragraph start was merged into
        // the paragraph before it: start the walk there.
        let mut paragraph = provider.paragraph(&self.entries[from].range)?;
        while from > 0 && provider.compare_starts(&paragraph, &self.entries[from].range)? == Ordering::Less {
            from -= 1;
            paragraph = provider.paragraph(&self.entries[from].range)?;
        }
        let count = self.entries.len();
        let mut fresh = Vec::new();
        let mut passed = from;
        loop {
            let text = provider.read(&paragraph, None)?;
            let next = provider.next(&paragraph);
            fresh.push(Entry { range: paragraph, text });
            let Some(next) = next else {
                passed = count;
                break;
            };
            // Entries starting before the next paragraph were part of what
            // was just read.
            let mut order = Ordering::Less;
            while passed < count {
                order = provider.compare_starts(&self.entries[passed].range, &next)?;
                if order != Ordering::Less {
                    break;
                }
                passed += 1;
            }
            if passed < count && order == Ordering::Equal {
                break;
            }
            if passed == count && self.next.is_some() {
                // Reached what the build has not read yet: it continues there.
                self.next = Some(next);
                break;
            }
            if fresh.len() >= REWALK_LIMIT {
                return None;
            }
            paragraph = next;
        }
        self.entries.splice(from..passed, fresh);
        self.recount(from);
        self.sweep_at = self.sweep_at.min(self.entries.len());
        Some(())
    }

    /// Checks entries in turn until `deadline`, for edits that happen away
    /// from the caret and the screen (replace all, undo).
    pub fn sweep<P: Provider<Range = R>>(&mut self, provider: &P, deadline: Instant) -> Option<()> {
        for _ in 0..self.entries.len() {
            if Instant::now() >= deadline {
                break;
            }
            if self.sweep_at >= self.entries.len() {
                self.sweep_at = 0;
            }
            self.refresh(provider, self.sweep_at)?;
            self.sweep_at += 1;
        }
        Some(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::RefCell;
    use std::time::Duration;

    /// A document whose ranges follow edits, like Word's: a range is a pair of
    /// ids of markers that edits move.
    struct Fake {
        text: RefCell<Vec<u16>>,
        markers: RefCell<Vec<usize>>,
        /// Reads without a previous text to reuse.
        fresh_reads: std::cell::Cell<usize>,
    }

    #[derive(Clone, Debug)]
    struct Span(usize, usize);

    impl Fake {
        fn new(text: &str) -> Self {
            Self { text: RefCell::new(text.encode_utf16().collect()), markers: RefCell::new(Vec::new()), fresh_reads: Default::default() }
        }
        fn mark(&self, at: usize) -> usize {
            self.markers.borrow_mut().push(at);
            self.markers.borrow().len() - 1
        }
        fn span(&self, start: usize, end: usize) -> Span {
            Span(self.mark(start), self.mark(end))
        }
        fn at(&self, marker: usize) -> usize {
            self.markers.borrow()[marker]
        }
        fn point(&self, at: usize) -> Span {
            self.span(at, at)
        }
        /// Replaces `start..end` with `with`. Markers inside the replaced text
        /// move to its start, markers at `start` stay before the new text:
        /// text typed at a paragraph start becomes part of that paragraph, as
        /// in Word (spec, finding 17).
        fn edit(&self, start: usize, end: usize, with: &str) {
            let with: Vec<u16> = with.encode_utf16().collect();
            self.text.borrow_mut().splice(start..end, with.iter().copied());
            for marker in self.markers.borrow_mut().iter_mut() {
                if *marker > end {
                    *marker = *marker - (end - start) + with.len();
                } else if *marker > start {
                    *marker = start;
                }
            }
        }
        fn paragraph_bounds(&self, at: usize) -> (usize, usize) {
            let text = self.text.borrow();
            let at = at.min(text.len().saturating_sub(1));
            let start = text[..at].iter().rposition(|u| is_paragraph_separator(*u)).map_or(0, |i| i + 1);
            let end = text[at..].iter().position(|u| is_paragraph_separator(*u)).map_or(text.len(), |i| at + i + 1);
            (start, end)
        }
    }

    impl Provider for Fake {
        type Range = Span;
        fn first(&self) -> Option<Span> {
            self.paragraph(&self.point(0))
        }
        fn paragraph(&self, at: &Span) -> Option<Span> {
            let (start, end) = self.paragraph_bounds(self.at(at.0));
            Some(self.span(start, end))
        }
        fn next(&self, paragraph: &Span) -> Option<Span> {
            let end = self.at(paragraph.1);
            (end < self.text.borrow().len()).then(|| self.paragraph(&self.point(end))).flatten()
        }
        /// `~` stands for a tracked deletion: one deleted unit each.
        fn read(&self, range: &Span, previous: Option<&Text>) -> Option<Text> {
            if previous.is_none() {
                self.fresh_reads.set(self.fresh_reads.get() + 1);
            }
            let (start, end) = (self.at(range.0), self.at(range.1));
            let raw = self.text.borrow()[start..end.max(start)].to_vec();
            let mut deleted: Vec<(usize, usize)> = Vec::new();
            for (index, unit) in raw.iter().enumerate() {
                if *unit == u16::from(b'~') {
                    match deleted.last_mut() {
                        Some(last) if last.1 == index => last.1 = index + 1,
                        _ => deleted.push((index, index + 1)),
                    }
                }
            }
            let marks = if deleted.is_empty() { Vec::new() } else { vec![60012] };
            Some(Text::new(raw, marks, deleted))
        }
        fn compare_starts(&self, a: &Span, b: &Span) -> Option<Ordering> {
            Some(self.at(a.0).cmp(&self.at(b.0)))
        }
        fn prefix_len(&self, paragraph: &Span, point: &Span) -> Option<usize> {
            Some(self.at(point.0).saturating_sub(self.at(paragraph.0)))
        }
    }

    fn later() -> Instant {
        Instant::now() + Duration::from_secs(60)
    }

    fn built(fake: &Fake) -> Paragraphs<Span> {
        let mut table = Paragraphs::new(fake);
        assert_eq!(table.build(fake, later()), Some(true));
        table
    }

    fn texts(table: &Paragraphs<Span>) -> Vec<String> {
        (0..table.count()).map(|i| String::from_utf16_lossy(&table.entry(i).text.raw)).collect()
    }

    /// Every entry's start is right and the table reads like the document
    /// without its deletions.
    fn assert_consistent(fake: &Fake, table: &Paragraphs<Span>) {
        let shown = |text: &[u16]| String::from_utf16_lossy(text).replace('~', "");
        assert_eq!(String::from_utf16_lossy(&table.units()), shown(&fake.text.borrow()));
        for index in 0..table.count() {
            let raw_start = fake.at(table.entry(index).range.0);
            assert_eq!(shown(&fake.text.borrow()[..raw_start]).encode_utf16().count(), table.start(index), "start of entry {index}");
        }
    }

    #[test]
    fn the_caret_paragraph_is_read_afresh() {
        // A deletion can move within a paragraph without changing its raw
        // text or its marks: the caret's paragraph must not reuse old ones.
        let fake = Fake::new("Eins.\rZwei.\r");
        let mut table = built(&fake);
        let before = fake.fresh_reads.get();
        assert_eq!(table.refresh(&fake, 1), Some(false));
        assert_eq!(fake.fresh_reads.get(), before, "elsewhere the old deletions may be reused");
        assert_eq!(table.refresh_at(&fake, &fake.point(8)), Some(false));
        assert_eq!(fake.fresh_reads.get(), before + 1);
    }

    #[test]
    fn tracked_deletions_are_not_counted() {
        let fake = Fake::new("Eins ~~~zwei.\rDrei~~.\r");
        let table = built(&fake);
        assert_eq!(texts(&table), ["Eins ~~~zwei.\r", "Drei~~.\r"]);
        assert_eq!(String::from_utf16_lossy(&table.units()), "Eins zwei.\rDrei.\r");
        assert_eq!(table.start(1), 11);
        assert_consistent(&fake, &table);
        // A point after the deletion: raw 9 is visible 6.
        assert_eq!(table.offset_of(&fake, &fake.point(9)), Some(6));
        // Inside the deletion: where the deletion is.
        assert_eq!(table.offset_of(&fake, &fake.point(6)), Some(5));
    }

    #[test]
    fn text_translates_between_raw_and_visible() {
        let units = |s: &str| s.encode_utf16().collect::<Vec<u16>>();
        // "ab[cd]ef[g]h": c, d and g are deleted.
        let text = Text::new(units("abcdefgh"), vec![60012], vec![(2, 4), (6, 7)]);
        assert_eq!(String::from_utf16_lossy(&text.visible), "abefh");
        assert_eq!(text.len(), 5);
        assert_eq!((0..=8).map(|raw| text.to_visible(raw)).collect::<Vec<_>>(), [0, 1, 2, 2, 2, 3, 4, 4, 5]);
        // At a deletion: before it, or after it when skipping.
        assert_eq!(text.to_raw(2, false), 2);
        assert_eq!(text.to_raw(2, true), 4);
        assert_eq!(text.to_raw(3, true), 5);
        assert_eq!(text.to_raw(4, false), 6);
        assert_eq!(text.to_raw(4, true), 7);
        assert_eq!(text.to_raw(5, false), 8);
        // Without deletions both are the same.
        let plain = Text::plain(units("abc"));
        assert_eq!((plain.to_raw(2, true), plain.to_visible(2)), (2, 2));
        // Overlapping or out-of-range deletions are dropped.
        assert_eq!(Text::new(units("abc"), vec![], vec![(1, 2), (1, 3), (2, 9)]).deleted, [(1, 2)]);
    }

    #[test]
    fn builds_offsets_from_paragraph_lengths() {
        let fake = Fake::new("Eins.\rZwei zwei.\r\rDrei.\r");
        let table = built(&fake);
        assert_eq!(texts(&table), ["Eins.\r", "Zwei zwei.\r", "\r", "Drei.\r"]);
        assert_eq!((0..4).map(|i| table.start(i)).collect::<Vec<_>>(), [0, 6, 17, 18]);
        assert_eq!(table.total(), 24);
        assert_consistent(&fake, &table);
    }

    #[test]
    fn builds_in_steps() {
        let fake = Fake::new("a\rb\rc\r");
        let mut table = Paragraphs::new(&fake);
        // A deadline in the past still reads one paragraph per call.
        assert_eq!(table.build(&fake, Instant::now()), Some(false));
        assert_eq!(table.count(), 1);
        assert_eq!(table.build(&fake, later()), Some(true));
        assert_eq!(table.count(), 3);
    }

    #[test]
    fn maps_offsets_and_points() {
        let fake = Fake::new("Eins.\rZwei zwei.\rDrei.\r");
        let table = built(&fake);
        assert_eq!(table.index_at(0), Some(0));
        assert_eq!(table.index_at(5), Some(0));
        assert_eq!(table.index_at(6), Some(1));
        assert_eq!(table.index_at(23), Some(2));
        assert_eq!(table.index_at(24), None);
        let point = fake.point(9);
        assert_eq!(table.index_of(&fake, &point), Some(1));
        assert_eq!(table.offset_of(&fake, &point), Some(9));
        assert_eq!(table.offset_of(&fake, &fake.point(0)), Some(0));
        assert_eq!(table.offset_of(&fake, &fake.point(23)), Some(23));
        assert_eq!(String::from_utf16_lossy(&table.slice(3, 10)), "s.\rZwei");
    }

    #[test]
    fn typing_inside_a_paragraph_shifts_later_offsets() {
        let fake = Fake::new("Eins.\rZwei.\rDrei.\r");
        let mut table = built(&fake);
        fake.edit(8, 8, "XYZ");
        assert_eq!(table.refresh(&fake, 1), Some(true));
        assert_eq!(texts(&table), ["Eins.\r", "ZwXYZei.\r", "Drei.\r"]);
        assert_eq!(table.start(2), 15);
        assert_consistent(&fake, &table);
        assert_eq!(table.refresh(&fake, 1), Some(false));
    }

    #[test]
    fn enter_splits_an_entry() {
        let fake = Fake::new("Eins.\rZwei drei.\rVier.\r");
        let mut table = built(&fake);
        fake.edit(10, 11, "\r");
        assert_eq!(table.refresh(&fake, 1), Some(true));
        assert_eq!(texts(&table), ["Eins.\r", "Zwei\r", "drei.\r", "Vier.\r"]);
        assert_consistent(&fake, &table);
    }

    #[test]
    fn deleting_a_paragraph_mark_merges_entries() {
        let fake = Fake::new("Eins.\rZwei.\rDrei.\rVier.\r");
        let mut table = built(&fake);
        // Delete the mark after "Zwei.": entry 1 no longer ends with a mark.
        fake.edit(11, 12, "");
        assert_eq!(table.refresh(&fake, 1), Some(true));
        assert_eq!(texts(&table), ["Eins.\r", "Zwei.Drei.\r", "Vier.\r"]);
        assert_consistent(&fake, &table);
    }

    #[test]
    fn typing_at_the_end_of_the_document() {
        // Outlook: the last paragraph has no mark, and text typed after it
        // is outside its kept range.
        let fake = Fake::new("Hallo,\rLG\rMa");
        let mut table = built(&fake);
        fake.edit(12, 12, "x");
        assert_eq!(table.refresh(&fake, 2), Some(false), "the kept range does not see the new text");
        let caret = fake.point(13);
        assert_eq!(table.refresh_at(&fake, &caret), Some(true));
        assert_eq!(texts(&table), ["Hallo,\r", "LG\r", "Max"]);
        assert_consistent(&fake, &table);
    }

    #[test]
    fn a_merge_seen_from_the_later_paragraph() {
        let fake = Fake::new("Eins.\rZwei.\rDrei.\rVier.\r");
        let mut table = built(&fake);
        fake.edit(11, 12, "");
        // Entry 2 ("Drei.") still reads the same, but its start is no
        // longer a paragraph start.
        let caret = fake.point(13);
        assert_eq!(table.refresh_at(&fake, &caret), Some(true));
        assert_eq!(texts(&table), ["Eins.\r", "Zwei.Drei.\r", "Vier.\r"]);
        assert_consistent(&fake, &table);
    }

    #[test]
    fn deleting_whole_paragraphs() {
        let fake = Fake::new("Eins.\rZwei.\rDrei.\rVier.\r");
        let mut table = built(&fake);
        fake.edit(6, 18, "");
        assert_eq!(table.refresh(&fake, 1), Some(true));
        assert_eq!(texts(&table), ["Eins.\r", "Vier.\r"]);
        assert_consistent(&fake, &table);
    }

    #[test]
    fn deleting_across_marks_into_the_last_paragraph() {
        let fake = Fake::new("Eins.\rZwei.\rDrei.\r");
        let mut table = built(&fake);
        fake.edit(3, 15, "");
        assert_eq!(table.refresh(&fake, 0), Some(true));
        assert_eq!(texts(&table), ["Eini.\r"]);
        assert_consistent(&fake, &table);
    }

    #[test]
    fn sweep_finds_edits_elsewhere() {
        let fake = Fake::new("Eins.\rZwei.\rDrei.\rVier.\r");
        let mut table = built(&fake);
        fake.edit(19, 19, "Neu ");
        fake.edit(0, 0, "Vorne ");
        assert_eq!(table.sweep(&fake, later()), Some(()));
        assert_eq!(texts(&table), ["Vorne Eins.\r", "Zwei.\r", "Drei.\r", "VNeu ier.\r"]);
        assert_consistent(&fake, &table);
    }

    #[test]
    fn same_shape_needs_the_same_marks() {
        let units = |s: &str| s.encode_utf16().collect::<Vec<u16>>();
        assert!(same_shape(&units("ab\r"), &units("abc\r")));
        assert!(!same_shape(&units("ab\r"), &units("a\rb\r")));
        assert!(!same_shape(&units("ab\r"), &units("ab")));
        assert!(!same_shape(&units("ab\r"), &units("")));
        // The last paragraph of a field may have no mark.
        assert!(same_shape(&units("ab"), &units("abc")));
    }
}
