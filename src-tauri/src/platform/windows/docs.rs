use windows::Win32::{
    Foundation::HWND,
    UI::Accessibility::{
        IUIAutomation, IUIAutomationElement, IUIAutomationLegacyIAccessiblePattern,
        IUIAutomationValuePattern, UIA_DocumentControlTypeId, UIA_LegacyIAccessiblePatternId,
        UIA_PaneControlTypeId, UIA_ValuePatternId, UIA_CONTROLTYPE_ID,
    },
};

use crate::docs_bridge::{self, DocsDocument, DocsKey};

use super::{bstr_text, logical, paragraph_around, rect_from, rounded, use_scale_at, FieldSnapshot, Rect};

pub(super) struct Target {
    pub key: DocsKey,
    web_area: IUIAutomationElement,
}

impl Target {
    pub fn current(&self) -> Option<(DocsDocument, Rect)> {
        let doc = docs_bridge::focused_document().filter(|doc| doc.key == self.key)?;
        Some((doc, web_rect(&self.web_area)?))
    }
}

pub(super) type Geometry = (u64, [i64; 4]);

pub(super) fn is_browser(executable: &str) -> bool {
    // app_info supplies the lower-case executable name. Chrome channels all
    // use chrome.exe, and the other browsers also share names across channels.
    matches!(
        executable,
        "chrome.exe" | "chromium.exe" | "msedge.exe" | "brave.exe" | "firefox.exe"
    )
}

/// Smallest width and height, in physical pixels, of an element that can be
/// the page. Docs' hidden input iframe is one pixel high.
const MIN_PAGE_SIZE: f64 = 8.0;

/// An ancestor of the focused element that can be the page.
struct Candidate<T> {
    kind: UIA_CONTROLTYPE_ID,
    /// Whether it carries this document's URL.
    has_url: bool,
    bounds: Rect,
    element: T,
}

/// The page's own document among the focused element's ancestors (innermost
/// first): the outermost one with this document's URL, else the outermost
/// Document. Chromium exposes the hidden input iframe and the page as
/// Documents, both with the URL. Firefox exposes the page as a Pane with the
/// URL, so there the only Document is the input iframe. That iframe sits
/// about 10 000 px above the page and is one pixel high, so neither rule takes
/// an element that is that thin or lies outside the browser window: without a
/// usable element there is no Docs field rather than a wrong one.
fn page_document<T>(ancestors: impl IntoIterator<Item = Candidate<T>>, window: &Rect) -> Option<T> {
    let mut with_url = None;
    let mut document = None;
    for candidate in ancestors {
        let bounds = &candidate.bounds;
        if bounds.width < MIN_PAGE_SIZE
            || bounds.height < MIN_PAGE_SIZE
            || bounds.intersect(window).is_none()
        {
            continue;
        }
        if candidate.has_url {
            with_url = Some(candidate.element);
        } else if candidate.kind == UIA_DocumentControlTypeId {
            document = Some(candidate.element);
        }
    }
    with_url.or(document)
}

fn web_area(
    automation: &IUIAutomation,
    focused: &IUIAutomationElement,
    window: HWND,
    doc: &str,
) -> Option<IUIAutomationElement> {
    unsafe {
        // Stop at this browser window so another document above it cannot win.
        let walker = automation.RawViewWalker().ok()?;
        let mut current = focused.clone();
        let mut candidates = Vec::new();
        for _ in 0..64 {
            let kind = current.CurrentControlType().ok()?;
            if current.CurrentNativeWindowHandle().ok() == Some(window) {
                let window = rect_from(current.CurrentBoundingRectangle().ok()?);
                return page_document(candidates, &window);
            }
            let parent = walker.GetParentElement(&current).ok()?;
            if kind == UIA_DocumentControlTypeId || kind == UIA_PaneControlTypeId {
                if let Ok(bounds) = current.CurrentBoundingRectangle() {
                    let has_url =
                        url(&current).is_some_and(|url| docs_bridge::matches_url(Some(&url), doc));
                    candidates.push(Candidate {
                        kind,
                        has_url,
                        bounds: rect_from(bounds),
                        element: current,
                    });
                }
            }
            current = parent;
        }
    }
    None
}

fn url(element: &IUIAutomationElement) -> Option<String> {
    unsafe {
        let value = element
            .GetCurrentPatternAs::<IUIAutomationValuePattern>(UIA_ValuePatternId)
            .map(|pattern| bstr_text(pattern.CurrentValue()))
            .unwrap_or_default();
        if !value.is_empty() {
            return Some(value);
        }
        // Firefox's MSAA-backed UIA tree can expose the document URL here.
        let legacy = element
            .GetCurrentPatternAs::<IUIAutomationLegacyIAccessiblePattern>(
                UIA_LegacyIAccessiblePatternId,
            )
            .ok()?;
        let value = bstr_text(legacy.CurrentValue());
        (!value.is_empty()).then_some(value)
    }
}

fn web_rect(element: &IUIAutomationElement) -> Option<Rect> {
    // UIA gives physical pixels. The bridge maps the CSS viewport onto this
    // logical rectangle so its marks share the overlay's coordinate space.
    let rect = rect_from(unsafe { element.CurrentBoundingRectangle() }.ok()?);
    if rect.width <= 0.0 || rect.height <= 0.0 {
        return None;
    }
    use_scale_at(&rect);
    Some(logical(rect))
}

pub(super) fn snapshot(
    automation: &IUIAutomation,
    focused: &IUIAutomationElement,
    window: HWND,
    doc: DocsDocument,
    pid: i32,
) -> Option<(Target, FieldSnapshot, Geometry)> {
    let web_area = web_area(automation, focused, window, &doc.key.doc)?;
    // The URL guards against a tab switch racing the extension's blur.
    // Providers without either value pattern leave focus up to the bridge.
    if !docs_bridge::matches_url(url(&web_area).as_deref(), &doc.key.doc) {
        return None;
    }
    let web = web_rect(&web_area)?;
    let mut field = docs_bridge::snapshot(&doc, &web, pid);
    if let Some(offset) = field.selection.map(|range| range.start).or(field.caret) {
        field.paragraph = field
            .text
            .as_deref()
            .map(|text| paragraph_around(text, 0, offset));
    }
    let geometry = (doc.layout_version, rounded(&web));
    Some((
        Target {
            key: doc.key,
            web_area,
        },
        field,
        geometry,
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn recognizes_supported_browser_executables() {
        for executable in ["chrome.exe", "chromium.exe", "msedge.exe", "brave.exe", "firefox.exe"] {
            assert!(is_browser(executable));
        }
        for executable in [
            "msedgewebview2.exe",
            "chromedriver.exe",
            "notchrome.exe",
        ] {
            assert!(!is_browser(executable));
        }
    }

    const WINDOW: Rect = rect(0.0, 0.0, 1512.0, 896.0);
    /// Docs' hidden input iframe, as Chrome and Firefox report it.
    const INPUT_IFRAME: Rect = rect(0.0, -9915.0, 625.0, 1.0);
    const PAGE: Rect = rect(0.0, 85.0, 1512.0, 561.0);
    const TAB: Rect = rect(0.0, 84.0, 1512.0, 812.0);

    const fn rect(x: f64, y: f64, width: f64, height: f64) -> Rect {
        Rect {
            x,
            y,
            width,
            height,
        }
    }

    fn candidate(
        kind: UIA_CONTROLTYPE_ID,
        has_url: bool,
        bounds: Rect,
        element: &'static str,
    ) -> Candidate<&'static str> {
        Candidate {
            kind,
            has_url,
            bounds,
            element,
        }
    }

    #[test]
    fn uses_the_chromium_page_document_outside_the_hidden_input_iframe() {
        // Chromium: the iframe and the page are Documents with the URL. The
        // outermost one is the page, wherever the iframe is.
        for iframe in [INPUT_IFRAME, rect(0.0, 85.0, 625.0, 18.0)] {
            assert_eq!(
                page_document(
                    [
                        candidate(UIA_DocumentControlTypeId, true, iframe, "iframe"),
                        candidate(UIA_DocumentControlTypeId, true, PAGE, "page"),
                        candidate(UIA_PaneControlTypeId, false, TAB, "browser pane"),
                    ],
                    &WINDOW,
                ),
                Some("page"),
            );
        }
        // A provider without URLs still gets the outermost Document.
        assert_eq!(
            page_document(
                [
                    candidate(UIA_DocumentControlTypeId, false, INPUT_IFRAME, "iframe"),
                    candidate(UIA_DocumentControlTypeId, false, PAGE, "page"),
                ],
                &WINDOW,
            ),
            Some("page"),
        );
        assert_eq!(
            page_document(
                [candidate(UIA_PaneControlTypeId, false, TAB, "toolbar")],
                &WINDOW
            ),
            None
        );
    }

    #[test]
    fn uses_the_firefox_page_pane_not_the_offscreen_input_iframe() {
        // Firefox: only the input iframe is a Document. The page is a Pane
        // with the URL, above the iframe element's own Pane.
        assert_eq!(
            page_document(
                [
                    candidate(UIA_DocumentControlTypeId, true, INPUT_IFRAME, "iframe"),
                    candidate(UIA_PaneControlTypeId, false, INPUT_IFRAME, "iframe element"),
                    candidate(UIA_PaneControlTypeId, true, PAGE, "page"),
                    candidate(UIA_PaneControlTypeId, false, TAB, "tab"),
                ],
                &WINDOW,
            ),
            Some("page"),
        );
    }

    #[test]
    fn finds_no_page_when_only_a_thin_or_offscreen_document_is_left() {
        // Firefox without URLs: the only Document is the input iframe.
        assert_eq!(
            page_document(
                [
                    candidate(UIA_DocumentControlTypeId, false, INPUT_IFRAME, "iframe"),
                    candidate(UIA_PaneControlTypeId, false, PAGE, "page"),
                ],
                &WINDOW,
            ),
            None,
        );
        // Not even a URL makes a thin or off-screen element the page.
        for bounds in [
            INPUT_IFRAME,
            rect(0.0, 85.0, 1512.0, 1.0),
            rect(0.0, 85.0, 2.0, 561.0),
            rect(0.0, -900.0, 1512.0, 561.0),
            rect(1600.0, 85.0, 1512.0, 561.0),
        ] {
            assert_eq!(
                page_document(
                    [candidate(UIA_DocumentControlTypeId, true, bounds, "iframe")],
                    &WINDOW,
                ),
                None,
            );
        }
    }
}
