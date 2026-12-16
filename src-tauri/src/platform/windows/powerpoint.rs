//! PowerPoint: slide text through its object model. UIA and MSAA show nothing
//! of a text box being edited (spec, finding 19), but the document window
//! (`mdiClass`) hands out its `DocumentWindow` object (`OBJID_NATIVEOM`), whose
//! `Selection` is the text box with the caret. Offsets are UTF-16 units, as
//! everywhere in Emendo; PowerPoint counts them from 1 (spec, finding 21).

use std::ptr::null_mut;
use std::time::Instant;

use windows::{
    core::{Interface, GUID, PCWSTR},
    Win32::{
        Foundation::HWND,
        Globalization::LOCALE_USER_DEFAULT,
        System::{
            Com::{IDispatch, DISPATCH_FLAGS, DISPATCH_METHOD, DISPATCH_PROPERTYGET, DISPATCH_PROPERTYPUT, DISPPARAMS},
            Ole::DISPID_PROPERTYPUT,
            Variant::{VARIANT, VT_BSTR},
        },
        UI::{Accessibility::AccessibleObjectFromWindow, WindowsAndMessaging::OBJID_NATIVEOM},
    },
};

use super::replace::Edit;
use crate::platform::text::{paragraph_around, relocate, utf16_slice, FULL_TEXT_LIMIT};
use super::{logical, to_wide, use_scale_at, window_rect, FieldSnapshot, Rect, TextRange, SELECTION_LIMIT};
use crate::i18n::t;
use windows::Win32::UI::WindowsAndMessaging::{GetAncestor, GA_ROOT};

/// `PpSelectionType.ppSelectionText`.
const SELECTION_TEXT: i32 = 3;
/// `PpViewType.ppViewSlide`: the slide pane (not notes, outline or thumbnails).
const VIEW_SLIDE: i32 = 1;

type Result<T> = windows::core::Result<T>;

// ---------------------------------------------------------------------------
// Late binding

fn invoke(object: &IDispatch, name: &str, flags: DISPATCH_FLAGS, args: &[VARIANT]) -> Result<VARIANT> {
    let wide = to_wide(name);
    let names = [PCWSTR(wide.as_ptr())];
    let mut id = 0;
    unsafe { object.GetIDsOfNames(&GUID::zeroed(), names.as_ptr(), 1, LOCALE_USER_DEFAULT, &mut id)? };
    // DISPPARAMS takes the arguments last to first.
    let mut reversed: Vec<VARIANT> = args.iter().rev().cloned().collect();
    let mut named = DISPID_PROPERTYPUT;
    let put = flags == DISPATCH_PROPERTYPUT;
    let params = DISPPARAMS {
        rgvarg: if reversed.is_empty() { null_mut() } else { reversed.as_mut_ptr() },
        rgdispidNamedArgs: if put { &mut named } else { null_mut() },
        cArgs: reversed.len() as u32,
        cNamedArgs: put as u32,
    };
    let mut result = VARIANT::default();
    unsafe { object.Invoke(id, &GUID::zeroed(), LOCALE_USER_DEFAULT, flags, &params, Some(&mut result), None, None)? };
    Ok(result)
}

/// A property or a method with arguments.
pub(super) fn get(object: &IDispatch, name: &str, args: &[VARIANT]) -> Result<VARIANT> {
    invoke(object, name, DISPATCH_PROPERTYGET | DISPATCH_METHOD, args)
}

pub(super) fn put(object: &IDispatch, name: &str, value: VARIANT) -> Result<()> {
    invoke(object, name, DISPATCH_PROPERTYPUT, &[value]).map(drop)
}

pub(super) fn object(object: &IDispatch, name: &str) -> Result<IDispatch> {
    IDispatch::try_from(&get(object, name, &[])?)
}

pub(super) fn int(object: &IDispatch, name: &str) -> Result<i32> {
    i32::try_from(&get(object, name, &[])?)
}

pub(super) fn float(object: &IDispatch, name: &str) -> Result<f64> {
    f64::try_from(&get(object, name, &[])?)
}

pub(super) fn text(object: &IDispatch) -> Result<String> {
    let value = get(object, "Text", &[])?;
    if value.vt() != VT_BSTR {
        return Ok(String::new());
    }
    Ok(unsafe { value.Anonymous.Anonymous.Anonymous.bstrVal.to_string() })
}

/// `TextRange.Characters(start, length)`, with `start` 0-based.
fn characters(range: &IDispatch, start: usize, length: usize) -> Result<IDispatch> {
    let value = get(range, "Characters", &[VARIANT::from(start as i32 + 1), VARIANT::from(length as i32)])?;
    IDispatch::try_from(&value)
}

// ---------------------------------------------------------------------------
// The text box being edited

/// The text box the user last typed in.
pub struct Slide {
    /// The `DocumentWindow`, which converts points to screen pixels.
    window: IDispatch,
    /// The text box's `TextFrame`; its `TextRange` is asked fresh each time.
    frame: IDispatch,
    /// The span `probe_rect` watches and the range of its first character.
    probe: Option<((usize, usize), IDispatch)>,
    /// The document window and the shape's place on the slide (points):
    /// the same text box while they stay.
    pub key: (isize, [i64; 4]),
}

impl Slide {
    /// Keeps the probe of the same text box read before.
    pub fn follow(&mut self, before: Slide) {
        if before.key == self.key {
            self.probe = before.probe;
        }
    }

    fn range(&self) -> Result<IDispatch> {
        object(&self.frame, "TextRange")
    }

    fn units(&self) -> Option<Vec<u16>> {
        Some(text(&self.range().ok()?).ok()?.encode_utf16().collect())
    }

    /// A rectangle in points (slide coordinates) in screen pixels.
    fn on_screen(&self, left: f64, top: f64, width: f64, height: f64) -> Option<Rect> {
        let x = |points: f64| i32::try_from(&get(&self.window, "PointsToScreenPixelsX", &[VARIANT::from(points)]).ok()?).ok();
        let y = |points: f64| i32::try_from(&get(&self.window, "PointsToScreenPixelsY", &[VARIANT::from(points)]).ok()?).ok();
        let (x0, y0, x1, y1) = (x(left)?, y(top)?, x(left + width)?, y(top + height)?);
        Some(Rect { x: x0 as f64, y: y0 as f64, width: (x1 - x0) as f64, height: (y1 - y0) as f64 })
    }

    /// The bounds of a text range or shape (`Bound*` or `Left`/`Top`/…).
    fn bounds(&self, of: &IDispatch, names: [&str; 4]) -> Option<Rect> {
        let [left, top, width, height] = names.map(|name| float(of, name).ok());
        self.on_screen(left?, top?, width?, height?).filter(|rect| rect.height > 0.0)
    }

    fn text_bounds(&self, range: &IDispatch) -> Option<Rect> {
        self.bounds(range, ["BoundLeft", "BoundTop", "BoundWidth", "BoundHeight"])
    }

    /// One rectangle per line of `range` (PowerPoint cuts `Lines` to the range).
    fn line_rects(&self, range: &IDispatch) -> Vec<Rect> {
        let count = object(range, "Lines").and_then(|lines| int(&lines, "Count")).ok();
        match count {
            Some(1) | None => self.text_bounds(range).into_iter().collect(),
            Some(count) => (1..=count)
                .filter_map(|line| {
                    let value = get(range, "Lines", &[VARIANT::from(line), VARIANT::from(1)]).ok()?;
                    self.text_bounds(&IDispatch::try_from(&value).ok()?)
                })
                .collect(),
        }
    }
}

/// The document window's object, for an element of class `mdiClass`.
pub fn document_window(window: HWND) -> Option<IDispatch> {
    let mut pointer = null_mut();
    unsafe { AccessibleObjectFromWindow(window, OBJID_NATIVEOM.0 as u32, &IDispatch::IID, &mut pointer) }.ok()?;
    (!pointer.is_null()).then(|| unsafe { IDispatch::from_raw(pointer) })
}

/// Reads the text box with the caret in the slide pane of `window`.
pub fn snapshot(window: HWND, document: IDispatch, pid: i32) -> Option<(Slide, FieldSnapshot)> {
    let started = Instant::now();
    let view = int(&object(&document, "ActivePane").ok()?, "ViewType").ok()?;
    if view != VIEW_SLIDE {
        return None;
    }
    let selection = object(&document, "Selection").ok()?;
    if int(&selection, "Type").ok()? != SELECTION_TEXT {
        return None;
    }
    let selected = object(&selection, "TextRange").ok()?;
    // TextRange › TextFrame › Shape (a table cell's shape too).
    let frame = object(&selected, "Parent").ok()?;
    let shape = object(&frame, "Parent").ok()?;
    let place = ["Left", "Top", "Width", "Height"].map(|name| float(&shape, name).ok());
    let key = (window.0 as isize, place.map(|points| points.map_or(-1, |points| (points * 100.0).round() as i64)));
    let slide = Slide { window: document, frame, probe: None, key };
    let all = text(&slide.range().ok()?).ok()?;
    let length = all.encode_utf16().count();
    let caret = usize::try_from(int(&selected, "Start").ok()? - 1).ok().filter(|caret| *caret <= length)?;
    let selected_length = usize::try_from(int(&selected, "Length").ok()?).ok()?;
    let selection = (selected_length > 0 && caret + selected_length <= length)
        .then_some(TextRange { start: caret, end: caret + selected_length });
    let selected_text = selection
        .filter(|range| range.end - range.start <= SELECTION_LIMIT)
        .and_then(|range| utf16_slice(&all, range.start, range.end - range.start));
    let pane = window_rect(window)?;
    let [left, top, width, height] = place;
    let bounds = (|| slide.on_screen(left?, top?, width?, height?))()
        .and_then(|shape| shape.intersect(&pane))
        .unwrap_or(pane);
    use_scale_at(&bounds);
    let caret_bounds = caret_bounds(&slide, caret, length);
    let paragraph = Some(paragraph_around(&all, 0, caret));
    let root = unsafe { GetAncestor(window, GA_ROOT) };
    let snapshot = FieldSnapshot {
        pid,
        window: root.0 as u64,
        docs_view: None,
        role: "PowerPoint".into(),
        secure: false,
        own_process: false,
        bounds: logical(bounds),
        caret_bounds: caret_bounds.map(logical),
        length,
        text: (length <= FULL_TEXT_LIMIT).then_some(all),
        caret: Some(caret),
        selection,
        selected_text,
        paragraph,
        visible: None,
        visible_text: None,
    };
    let elapsed = started.elapsed();
    if elapsed.as_millis() > 100 {
        log!("[emendo] powerpoint-read slow {elapsed:?} length={length}");
    }
    Some((slide, snapshot))
}

/// The character after the caret, else the right edge of the one before it
/// (an empty range has no bounds).
fn caret_bounds(slide: &Slide, caret: usize, length: usize) -> Option<Rect> {
    let range = slide.range().ok()?;
    if caret < length {
        if let Some(rect) = slide.text_bounds(&characters(&range, caret, 1).ok()?) {
            return Some(Rect { width: 1.0, ..rect });
        }
    }
    let previous = slide.text_bounds(&characters(&range, caret.checked_sub(1)?, 1).ok()?)?;
    Some(Rect { x: previous.right(), width: 1.0, ..previous })
}

/// The whole text of the text box ("check whole document").
pub fn whole_text(slide: &Slide) -> Option<String> {
    text(&slide.range().ok()?).ok()
}

/// Rectangles for each `(start, end, expected text)` span, within `clip`.
pub fn span_rects(slide: &mut Slide, spans: &[(usize, usize, String)], clip: &Rect) -> Vec<Vec<Rect>> {
    let (Some(units), Ok(range)) = (slide.units(), slide.range()) else {
        return vec![Vec::new(); spans.len()];
    };
    let mut probe = None;
    let rects = spans
        .iter()
        .map(|(start, end, expected)| {
            if end <= start {
                return Vec::new();
            }
            let Some(found) = relocate(&units, *start, expected) else { return Vec::new() };
            let Ok(part) = characters(&range, found, expected.encode_utf16().count()) else { return Vec::new() };
            if text(&part).ok().as_deref() != Some(expected.as_str()) {
                return Vec::new();
            }
            let lines: Vec<Rect> = slide.line_rects(&part).into_iter().map(logical).filter_map(|r| r.intersect(clip)).collect();
            if probe.is_none() && !lines.is_empty() {
                probe = characters(&range, found, 1).ok().map(|first| ((*start, *end), first));
            }
            lines
        })
        .collect();
    if probe.is_some() {
        slide.probe = probe;
    }
    rects
}

/// The rectangle of the first character of a span (see `probe_rect`).
pub fn probe_rect(slide: &mut Slide, start: usize, end: usize) -> Option<Rect> {
    let cached = slide.probe.as_ref().filter(|(key, _)| *key == (start, end)).map(|(_, range)| range.clone());
    let first = match cached {
        Some(first) => first,
        None => {
            let first = characters(&slide.range().ok()?, start, 1).ok()?;
            slide.probe = Some(((start, end), first.clone()));
            first
        }
    };
    slide.text_bounds(&first).map(logical)
}

/// Writes the changed parts through `TextRange.Text`, which keeps the
/// formatting of what it replaces (spec, finding 21), then checks the result.
pub fn replace(slide: &Slide, edit: &Edit) -> std::result::Result<(), String> {
    let started = Instant::now();
    let range = slide.range().map_err(|_| t("fix.field_gone"))?;
    let units = slide.units().ok_or_else(|| t("fix.field_gone"))?;
    let segment = edit.segment_start..edit.segment_start + edit.segment.len();
    if units.get(segment.clone()) != Some(&edit.segment[..]) {
        return Err(t("fix.changed_before"));
    }
    let hunks = edit.hunks();
    if hunks.is_empty() {
        return Ok(());
    }
    let caret = object(&slide.window, "Selection")
        .ok()
        .filter(|selection| int(selection, "Type").ok() == Some(SELECTION_TEXT))
        .and_then(|selection| object(&selection, "TextRange").ok())
        .and_then(|selected| Some((int(&selected, "Start").ok()? - 1, int(&selected, "Length").ok()?)));
    let mut expected = units.clone();
    for hunk in hunks.iter().rev() {
        let part = characters(&range, hunk.start, hunk.end - hunk.start).map_err(|_| t("fix.field_gone"))?;
        put(&part, "Text", VARIANT::from(String::from_utf16_lossy(&hunk.text).as_str())).map_err(|error| {
            log!("[emendo] powerpoint-replace failed error={}", crate::telemetry::scrub::short_error(&error));
            crate::telemetry::error("adapter", crate::telemetry::class::OTHER, &[("site", serde_json::json!("powerpoint-replace-failed"))]);
            t("fix.rejected")
        })?;
        expected.splice(hunk.start..hunk.end, hunk.text.iter().copied());
    }
    if slide.units().as_ref() != Some(&expected) {
        log!("[emendo] powerpoint-replace mismatch");
        return Err(t("fix.rejected"));
    }
    // The caret back where the user was, shifted by the length changes.
    if let Some((start, length)) = caret.and_then(|(start, length)| Some((usize::try_from(start).ok()?, usize::try_from(length).ok()?))) {
        let mut kept = (start, start + length);
        for hunk in hunks.iter().rev() {
            kept = super::replace::shift_selection(kept, (hunk.start, hunk.end), hunk.text.len());
        }
        let restored = slide
            .range()
            .and_then(|range| characters(&range, kept.0, kept.1 - kept.0))
            .and_then(|part| get(&part, "Select", &[]).map(drop));
        if restored.is_err() {
            log!("[emendo] replace caret-not-restored");
        }
    }
    log!("[emendo] replace-powerpoint verified after {:?} parts={}", started.elapsed(), hunks.len());
    Ok(())
}
