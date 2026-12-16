//! Windows adapter: UI Automation (UIA).
//!
//! All UIA objects live on one thread (the monitor, in the COM multithreaded
//! apartment): Microsoft's guidance is that a UIA client must not call UIA
//! from a thread that owns windows it may query. Other threads hand that
//! thread a job (`with_uia`) and wait for the answer.
//!
//! Coordinates: UIA and the cursor are in physical pixels, `lib.rs` lays out
//! in logical units. The adapter converts with the scale of the monitor the
//! remembered field is on (`use_scale_at`), everything with the same one, so
//! the cursor and the field stay comparable on any monitor. Windows are placed
//! in physical pixels again (`pixels_per_unit`).

mod panels;
mod paragraphs;
mod powerpoint;
mod ranges;
mod mouse;
mod clipboard;
mod docs;
mod office;
mod replace;
mod theme;
mod tray;
mod word;

pub use mouse::{millis_since_scroll_in, set_click_target, start_scroll_watch, take_handle_click};
pub use theme::{accent_color, set_start_at_login, watch_appearance};
pub use tray::tray_icon;

pub use panels::{make_overlay_panel, overlay_panel_state, raise_panel_level, set_overlay_keyable, set_window_shadow};
use ranges::{nearest, range_between, start_point, Anchor};

use std::{
    cell::RefCell,
    ffi::c_void,
    sync::{
        atomic::{AtomicBool, AtomicI32, AtomicU32, Ordering},
        mpsc, Arc, OnceLock,
    },
    thread,
    time::{Duration, Instant},
};

use tauri::{AppHandle, Emitter};
use windows::{
    core::{Interface, BSTR, PCWSTR, PWSTR},
    Win32::{
        Foundation::{CloseHandle, GlobalFree, HANDLE, HWND, POINT, RECT},
        Globalization::{GetUserPreferredUILanguages, MUI_LANGUAGE_NAME},
        Graphics::Gdi::{GetMonitorInfoW, MonitorFromRect, HMONITOR, MONITORINFO, MONITOR_DEFAULTTONEAREST},
        Storage::FileSystem::{GetFileVersionInfoSizeW, GetFileVersionInfoW, VerQueryValueW},
        System::{
            Com::{CoCreateInstance, CoInitializeEx, CLSCTX_INPROC_SERVER, COINIT_MULTITHREADED, SAFEARRAY},
            DataExchange::{CloseClipboard, EmptyClipboard, OpenClipboard, SetClipboardData},
            Memory::{GlobalAlloc, GlobalLock, GlobalUnlock, GMEM_MOVEABLE},
            Ole::{
                SafeArrayAccessData, SafeArrayDestroy, SafeArrayGetLBound, SafeArrayGetUBound, SafeArrayUnaccessData,
                CF_UNICODETEXT,
            },
            Threading::{OpenProcess, QueryFullProcessImageNameW, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION},
            Variant::{VariantClear, VARIANT, VT_BOOL},
        },
        UI::{
            HiDpi::{GetDpiForMonitor, GetDpiForSystem, MDT_EFFECTIVE_DPI},
            Shell::{Shell_NotifyIconW, NIF_INFO, NIIF_INFO, NIIF_RESPECT_QUIET_TIME, NIM_MODIFY, NOTIFYICONDATAW},
            Accessibility::{
                SetWinEventHook, CUIAutomation8, HWINEVENTHOOK, IUIAutomation, IUIAutomation2, IUIAutomationElement,
                IUIAutomationLegacyIAccessiblePattern, IUIAutomationTextPattern, IUIAutomationTextRange,
                IUIAutomationValuePattern, TextPatternRangeEndpoint, TextPatternRangeEndpoint_End,
                TextPatternRangeEndpoint_Start, TextUnit_Character, UIA_IsReadOnlyAttributeId,
                UIA_HasKeyboardFocusPropertyId, UIA_LegacyIAccessiblePatternId, UIA_TextPatternId, UIA_ValuePatternId,
                TreeScope_Descendants,
            },
            WindowsAndMessaging::{
                DispatchMessageW, FindWindowExW, GetAncestor, GetClassNameW, GetCursorPos, GetForegroundWindow,
                GetMessageW, GetWindowRect, GetWindowThreadProcessId, IsWindowVisible, TranslateMessage, EVENT_SYSTEM_FOREGROUND, GA_ROOT,
                MSG, WINEVENT_OUTOFCONTEXT, WINEVENT_SKIPOWNPROCESS,
            },
        },
    },
};

use super::apps::{app_status, is_blocked};
use super::text::{
    login_label, paragraph_around, relocate, utf16_slice, whole_paragraphs, FULL_TEXT_LIMIT, VISIBLE_LIMIT, VISIBLE_MARGIN,
};
use super::{AppStatus, FieldSnapshot, Fix, Rect, Segment, StatusDot, TextRange, SELECTION_LIMIT};
use crate::{docs_bridge::{self, DocsKey}, i18n::t};

/// How often the focused element is polled.
const POLL: Duration = Duration::from_millis(250);
/// A slice of building a Word table between polls: jobs wait at most this.
const BUILD_SLICE: Duration = Duration::from_millis(20);
/// How often open Word documents are looked for (`discover_word_documents`).
const DISCOVERY: Duration = Duration::from_secs(3);
/// How often a Word comment being written is searched for (`comment_editor`).
const COMMENT_SEARCH: Duration = Duration::from_secs(1);
/// UIA gives up on an app that does not answer within this time (a hung app
/// must not stall the monitor).
const UIA_TIMEOUT_MS: u32 = 500;
/// How long another thread waits for a job on the UIA thread.
const JOB_TIMEOUT: Duration = Duration::from_secs(3);
/// MSAA `STATE_SYSTEM_READONLY`.
const STATE_SYSTEM_READONLY: u32 = 0x40;

/// The UIA client and what the monitor remembers. Lives on the UIA thread.
struct Uia {
    automation: IUIAutomation,
    /// The last focused text field in another app. Clicking the overlay can
    /// move the focus to Emendo, so actions target this field instead of
    /// whatever is focused at click time.
    target: Option<Field>,
    docs: Option<docs::Target>,
    /// The span `probe_rect` watches (start, end) and the range of its first
    /// character: asked every 50 ms, so it is located once, not every time.
    probe: Option<((usize, usize), IUIAutomationTextRange)>,
    /// Paragraph tables of Word documents.
    documents: word::Documents,
    /// The Word comment being written, found by `comment_editor`, and when it
    /// was last searched for.
    comment: Option<IUIAutomationElement>,
    comment_search: Option<Instant>,
    /// PowerPoint: the text box last typed in (then `target` is `None`), and
    /// the document window's object with its window.
    slide: Option<powerpoint::Slide>,
    slide_document: Option<(isize, windows::Win32::System::Com::IDispatch)>,
}

struct Field {
    element: IUIAutomationElement,
    text: IUIAutomationTextPattern,
    /// Word: the document's window, which names its paragraph table.
    word: Option<isize>,
    /// Its top-level window (Chromium's elements have none of their own).
    window: isize,
}

impl Uia {
    /// The remembered field's paragraph table, when it is a Word document.
    fn word_table(&self, field: &Field) -> Option<&paragraphs::Paragraphs<IUIAutomationTextRange>> {
        self.documents.table(field.word?)
    }
}

thread_local! {
    static UIA: RefCell<Option<Uia>> = const { RefCell::new(None) };
}

type Job = Box<dyn FnOnce(&mut Uia) + Send>;

static JOBS: OnceLock<mpsc::Sender<Job>> = OnceLock::new();
static UIA_THREAD: OnceLock<thread::ThreadId> = OnceLock::new();

/// Runs `job` on the UIA thread and returns its answer; `None` when the
/// monitor is not running or the thread did not answer in time.
#[track_caller]
fn with_uia<T: Send + 'static>(job: impl FnOnce(&mut Uia) -> T + Send + 'static) -> Option<T> {
    with_uia_within(JOB_TIMEOUT, job)
}

/// `with_uia` for jobs that may take longer than `JOB_TIMEOUT`.
///
/// A job whose caller stopped waiting is skipped, not run late: callers that
/// ask again on a timer (the underline tracker) would otherwise fill the
/// queue with stale work in a slow app (Outlook), and the polls that read
/// the field would wait behind it for seconds.
#[track_caller]
fn with_uia_within<T: Send + 'static>(timeout: Duration, job: impl FnOnce(&mut Uia) -> T + Send + 'static) -> Option<T> {
    if UIA_THREAD.get() == Some(&thread::current().id()) {
        // Called from the monitor itself (one of its callbacks).
        return UIA.with(|uia| Some(job(uia.try_borrow_mut().ok()?.as_mut()?)));
    }
    let caller = std::panic::Location::caller();
    let abandoned = Arc::new(AtomicBool::new(false));
    let skipped = abandoned.clone();
    let queued = Instant::now();
    let (reply, answer) = mpsc::sync_channel(1);
    JOBS.get()?
        .send(Box::new(move |uia| {
            if skipped.load(Ordering::SeqCst) {
                return;
            }
            let started = Instant::now();
            let _ = reply.send(job(uia));
            let took = started.elapsed();
            if took >= SLOW_JOB {
                log!(
                    "[emendo] uia-job slow at {}:{} took={took:?} waited={:?}",
                    caller.file().rsplit(['/', '\\']).next().unwrap_or_default(),
                    caller.line(),
                    started - queued
                );
            }
        }))
        .ok()?;
    let answer = answer.recv_timeout(timeout).ok();
    if answer.is_none() {
        abandoned.store(true, Ordering::SeqCst);
        log!(
            "[emendo] uia-job timed out at {}:{} after {timeout:?}",
            caller.file().rsplit(['/', '\\']).next().unwrap_or_default(),
            caller.line()
        );
    }
    answer
}

/// Jobs that take at least this long are logged with their caller.
const SLOW_JOB: Duration = Duration::from_millis(400);
/// How long one round of laying out underlines may take (`locate_spans`).
const SPAN_BUDGET: Duration = Duration::from_millis(400);

/// Process of the remembered field, readable without the UIA thread.
static TARGET_PID: AtomicI32 = AtomicI32::new(0);

/// Process id of the app whose field is remembered.
pub fn target_pid() -> Option<i32> {
    Some(TARGET_PID.load(Ordering::Relaxed)).filter(|pid| *pid != 0)
}

/// Set by `resend_focused_field` to make the monitor emit the current field
/// again, e.g. after the frontend (re)loaded and lost its state.
static RESEND: AtomicBool = AtomicBool::new(false);

pub fn resend_focused_field() {
    RESEND.store(true, Ordering::Relaxed);
}

// ---------------------------------------------------------------------------
// Small conversions

/// DPI of the monitor the remembered field is on; 0 before the first field.
/// Read anew on every poll: monitors are plugged in, windows are moved, and
/// the system's DPI stays what it was when Emendo started.
static FIELD_DPI: AtomicU32 = AtomicU32::new(0);

/// Physical pixels per logical unit.
fn scale() -> f64 {
    let dpi = match FIELD_DPI.load(Ordering::Relaxed) {
        0 => unsafe { GetDpiForSystem() },
        dpi => dpi,
    };
    if dpi == 0 { 1.0 } else { dpi as f64 / 96.0 }
}

pub fn pixels_per_unit() -> Option<f64> {
    Some(scale())
}

/// The monitor that shows most of `area`, or the nearest one.
fn monitor_at(area: &RECT) -> HMONITOR {
    unsafe { MonitorFromRect(area, MONITOR_DEFAULTTONEAREST) }
}

/// From now on converts with the scale of the monitor that shows `bounds`
/// (the field, in physical pixels): the underline window covers the field, so
/// Windows draws it at that scale.
fn use_scale_at(bounds: &Rect) {
    let area = RECT {
        left: bounds.x as i32,
        top: bounds.y as i32,
        right: bounds.right() as i32,
        bottom: bounds.bottom() as i32,
    };
    let (mut dpi, mut dpi_y) = (0, 0);
    if unsafe { GetDpiForMonitor(monitor_at(&area), MDT_EFFECTIVE_DPI, &mut dpi, &mut dpi_y) }.is_err() || dpi == 0 {
        return;
    }
    let before = FIELD_DPI.swap(dpi, Ordering::Relaxed);
    if before != dpi {
        log!("[emendo] field-dpi {before} -> {dpi}");
    }
}

fn logical(rect: Rect) -> Rect {
    let s = scale();
    Rect { x: rect.x / s, y: rect.y / s, width: rect.width / s, height: rect.height / s }
}

fn rect_from(rect: RECT) -> Rect {
    Rect {
        x: rect.left as f64,
        y: rect.top as f64,
        width: (rect.right - rect.left) as f64,
        height: (rect.bottom - rect.top) as f64,
    }
}

fn to_wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain(Some(0)).collect()
}

fn bstr_text(value: windows::core::Result<BSTR>) -> String {
    value.map(|text| text.to_string()).unwrap_or_default()
}

/// Rectangles from `GetBoundingRectangles`: left, top, width, height, one
/// group of four per line.
fn rects_from_doubles(values: &[f64]) -> Vec<Rect> {
    values
        .chunks_exact(4)
        .map(|v| Rect { x: v[0], y: v[1], width: v[2], height: v[3] })
        .filter(|rect| rect.width >= 0.0 && rect.height > 0.0)
        .collect()
}

/// The doubles of a one-dimensional SAFEARRAY, which is destroyed.
unsafe fn take_doubles(array: *mut SAFEARRAY) -> Vec<f64> {
    if array.is_null() {
        return Vec::new();
    }
    let mut values = Vec::new();
    if let (Ok(lower), Ok(upper)) = (SafeArrayGetLBound(array, 1), SafeArrayGetUBound(array, 1)) {
        let mut data: *mut c_void = std::ptr::null_mut();
        if upper >= lower && SafeArrayAccessData(array, &mut data).is_ok() {
            let count = (upper - lower + 1) as usize;
            values.extend_from_slice(std::slice::from_raw_parts(data as *const f64, count));
            let _ = SafeArrayUnaccessData(array);
        }
    }
    let _ = SafeArrayDestroy(array);
    values
}

/// Whether a VARIANT is the boolean `true`; clears it.
unsafe fn take_bool(mut value: VARIANT) -> bool {
    let inner = &value.Anonymous.Anonymous;
    let result = inner.vt == VT_BOOL && inner.Anonymous.boolVal.0 != 0;
    let _ = VariantClear(&mut value);
    result
}

// ---------------------------------------------------------------------------
// Apps and windows

/// Whether Shift, Ctrl, Alt or a Windows key is held down right now (the
/// keys of a shortcut the user is still pressing). Typed replacements wait
/// for them: with Ctrl held, typed text would be shortcuts in the app.
pub fn modifiers_held() -> bool {
    use windows::Win32::UI::Input::KeyboardAndMouse::{GetAsyncKeyState, VK_CONTROL, VK_LWIN, VK_MENU, VK_RWIN, VK_SHIFT};
    [VK_SHIFT, VK_CONTROL, VK_MENU, VK_LWIN, VK_RWIN]
        .into_iter()
        .any(|key| unsafe { GetAsyncKeyState(key.0 as i32) } as u16 & 0x8000 != 0)
}

/// Process id of the window in front.
pub fn frontmost_pid() -> Option<i32> {
    let mut pid = 0u32;
    unsafe { GetWindowThreadProcessId(GetForegroundWindow(), Some(&mut pid)) };
    (pid != 0).then_some(pid as i32)
}

/// Window classes of the taskbar, its notification area and menus: clicking
/// Emendo's tray icon brings these to the front, which on macOS (menu bar)
/// never happens. They are not a place to type in, so they change nothing.
const SHELL_CLASSES: [&str; 6] = [
    "Shell_TrayWnd",
    "Shell_SecondaryTrayWnd",
    "NotifyIconOverflowWindow",
    "TopLevelWindowForOverflowXamlIsland",
    "Xaml_WindowedPopupClass",
    "#32768",
];

/// The Win32 class of a window.
fn window_class(window: HWND) -> String {
    let mut name = [0u16; 64];
    let length = unsafe { GetClassNameW(window, &mut name) } as usize;
    String::from_utf16_lossy(&name[..length])
}

/// Whether the window in front is the taskbar, the tray or a menu.
fn shell_in_front() -> bool {
    SHELL_CLASSES.contains(&window_class(unsafe { GetForegroundWindow() }).as_str())
}

/// Full path of a process's executable, NUL-terminated.
fn process_path(pid: i32) -> Option<Vec<u16>> {
    unsafe {
        let process = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid as u32).ok()?;
        let mut buffer = vec![0u16; 1024];
        let mut size = buffer.len() as u32;
        let result = QueryFullProcessImageNameW(process, PROCESS_NAME_WIN32, PWSTR(buffer.as_mut_ptr()), &mut size);
        let _ = CloseHandle(process);
        result.ok()?;
        buffer.truncate(size as usize);
        buffer.push(0);
        Some(buffer)
    }
}

/// The "FileDescription" of an executable's version resource ("Microsoft
/// Edge" for msedge.exe), the name Windows shows for it.
fn file_description(path: &[u16]) -> Option<String> {
    unsafe {
        let size = GetFileVersionInfoSizeW(PCWSTR(path.as_ptr()), None);
        if size == 0 {
            return None;
        }
        // u16 elements keep the block aligned for the reads below.
        let mut data = vec![0u16; size as usize / 2 + 1];
        GetFileVersionInfoW(PCWSTR(path.as_ptr()), None, size, data.as_mut_ptr().cast()).ok()?;
        let mut value: *mut c_void = std::ptr::null_mut();
        let mut length = 0u32;
        let translation = to_wide("\\VarFileInfo\\Translation");
        if !VerQueryValueW(data.as_ptr().cast(), PCWSTR(translation.as_ptr()), &mut value, &mut length).as_bool()
            || length < 4
        {
            return None;
        }
        let language = std::ptr::read_unaligned(value as *const u16);
        let code_page = std::ptr::read_unaligned((value as *const u16).add(1));
        let key = to_wide(&format!("\\StringFileInfo\\{language:04x}{code_page:04x}\\FileDescription"));
        if !VerQueryValueW(data.as_ptr().cast(), PCWSTR(key.as_ptr()), &mut value, &mut length).as_bool() || length == 0 {
            return None;
        }
        let units = std::slice::from_raw_parts(value as *const u16, length as usize);
        let name = String::from_utf16_lossy(units).trim_end_matches('\0').trim().to_string();
        (!name.is_empty()).then_some(name)
    }
}

/// Id (lower-case executable name, e.g. `notepad.exe`) and display name of
/// the app a process belongs to.
fn app_info(pid: i32) -> Option<(String, String)> {
    let path = process_path(pid)?;
    let full = String::from_utf16_lossy(&path[..path.len() - 1]);
    let file = full.rsplit(['\\', '/']).next()?.to_string();
    let name = file_description(&path).unwrap_or_else(|| file.trim_end_matches(".exe").to_string());
    Some((file.to_lowercase(), name))
}

fn window_rect(window: HWND) -> Option<Rect> {
    let mut rect = RECT::default();
    unsafe { GetWindowRect(window, &mut rect) }.ok()?;
    Some(rect_from(rect))
}

/// Global cursor position (logical units).
pub fn cursor_position() -> Option<(f64, f64)> {
    let mut point = POINT::default();
    unsafe { GetCursorPos(&mut point) }.ok()?;
    Some((point.x as f64 / scale(), point.y as f64 / scale()))
}

/// Work area (screen without the taskbar) of the monitor showing `rect`, all
/// in logical units.
pub fn display_bounds(rect: &Rect) -> Rect {
    let s = scale();
    let area = RECT {
        left: (rect.x * s) as i32,
        top: (rect.y * s) as i32,
        right: (rect.right() * s) as i32,
        bottom: (rect.bottom() * s) as i32,
    };
    unsafe {
        let monitor = monitor_at(&area);
        let mut info = MONITORINFO {
            cbSize: std::mem::size_of::<MONITORINFO>() as u32,
            ..Default::default()
        };
        if GetMonitorInfoW(monitor, &mut info).as_bool() {
            return logical(rect_from(info.rcWork));
        }
    }
    Rect { x: 0.0, y: 0.0, width: 1920.0, height: 1080.0 }
}

/// The user's preferred UI languages, most preferred first (e.g. "de-DE").
pub fn preferred_languages() -> Vec<String> {
    unsafe {
        let mut count = 0u32;
        let mut length = 0u32;
        if GetUserPreferredUILanguages(MUI_LANGUAGE_NAME, &mut count, None, &mut length).is_err() || length == 0 {
            return Vec::new();
        }
        let mut buffer = vec![0u16; length as usize];
        if GetUserPreferredUILanguages(MUI_LANGUAGE_NAME, &mut count, Some(PWSTR(buffer.as_mut_ptr())), &mut length)
            .is_err()
        {
            return Vec::new();
        }
        String::from_utf16_lossy(&buffer)
            .split('\0')
            .filter(|language| !language.is_empty())
            .map(String::from)
            .collect()
    }
}

pub fn copy_text(text: &str) -> Result<(), String> {
    let units = to_wide(text);
    unsafe {
        OpenClipboard(None).map_err(|error| error.to_string())?;
        let result = (|| -> windows::core::Result<()> {
            EmptyClipboard()?;
            let memory = GlobalAlloc(GMEM_MOVEABLE, units.len() * 2)?;
            let target = GlobalLock(memory) as *mut u16;
            if target.is_null() {
                let _ = GlobalFree(Some(memory));
                return Err(windows::core::Error::from_win32());
            }
            std::ptr::copy_nonoverlapping(units.as_ptr(), target, units.len());
            let _ = GlobalUnlock(memory);
            // The clipboard owns the memory once this succeeds.
            if let Err(error) = SetClipboardData(CF_UNICODETEXT.0 as u32, Some(HANDLE(memory.0))) {
                let _ = GlobalFree(Some(memory));
                return Err(error);
            }
            Ok(())
        })();
        let _ = CloseClipboard();
        result.map_err(|error| error.to_string())
    }
}

// ---------------------------------------------------------------------------
// Reading a field

/// Text of a range as UTF-16-correct `String`.
fn range_text(range: &IUIAutomationTextRange) -> Option<String> {
    let text = unsafe { range.GetText(-1) }.ok()?;
    Some(String::from_utf16_lossy(&text))
}

/// UTF-16 offset of an endpoint of `range`: the length of the text from the
/// document start up to it. Exact whatever a provider counts as a
/// "character" (spec, section 3).
fn offset_of(
    document: &IUIAutomationTextRange,
    range: &IUIAutomationTextRange,
    endpoint: TextPatternRangeEndpoint,
) -> Option<usize> {
    unsafe {
        let prefix = document.Clone().ok()?;
        prefix.MoveEndpointByRange(TextPatternRangeEndpoint_End, range, endpoint).ok()?;
        Some(prefix.GetText(-1).ok()?.len())
    }
}

fn range_rects(range: &IUIAutomationTextRange) -> Vec<Rect> {
    let Ok(array) = (unsafe { range.GetBoundingRectangles() }) else {
        return Vec::new();
    };
    rects_from_doubles(&unsafe { take_doubles(array) })
}

/// The caret's rectangle: the collapsed range at the selection start (Chromium
/// draws it 1 px wide), else the character after it, else (at the end of the
/// text, where Chrome and Webex give the collapsed range no rectangle) the
/// right edge of the character before it. Rectangles lower than a line are
/// ignored: past its last character Chrome has one more, invisible character
/// with a 1×1 rectangle outside the field.
fn caret_bounds(selection: &IUIAutomationTextRange) -> Option<Rect> {
    let line_high = |rects: Vec<Rect>| rects.into_iter().find(|rect| rect.height >= 2.0);
    unsafe {
        let caret = selection.Clone().ok()?;
        caret.MoveEndpointByRange(TextPatternRangeEndpoint_End, &caret, TextPatternRangeEndpoint_Start).ok()?;
        if let Some(rect) = line_high(range_rects(&caret)) {
            return Some(rect);
        }
        let next = caret.Clone().ok()?;
        if next.MoveEndpointByUnit(TextPatternRangeEndpoint_End, TextUnit_Character, 1).ok()? != 0 {
            if let Some(rect) = line_high(range_rects(&next)) {
                return Some(rect);
            }
        }
        if caret.MoveEndpointByUnit(TextPatternRangeEndpoint_Start, TextUnit_Character, -1).ok()? == 0 {
            return None;
        }
        let previous = range_rects(&caret).into_iter().filter(|rect| rect.height >= 2.0).last()?;
        Some(Rect { x: previous.right(), width: 1.0, ..previous })
    }
}

fn first_selection(pattern: &IUIAutomationTextPattern) -> Option<IUIAutomationTextRange> {
    unsafe {
        let ranges = pattern.GetSelection().ok()?;
        (ranges.Length().ok()? > 0).then(|| ranges.GetElement(0).ok()).flatten()
    }
}

/// Visible text as UTF-16 offsets: from the start of the first visible range
/// to the end of the last (Chromium returns one range per line).
fn visible_range(document: &IUIAutomationTextRange, pattern: &IUIAutomationTextPattern) -> Option<TextRange> {
    unsafe {
        let ranges = pattern.GetVisibleRanges().ok()?;
        let count = ranges.Length().ok()?;
        if count == 0 {
            return None;
        }
        let start = offset_of(document, &ranges.GetElement(0).ok()?, TextPatternRangeEndpoint_Start)?;
        let end = offset_of(document, &ranges.GetElement(count - 1).ok()?, TextPatternRangeEndpoint_End)?;
        (start <= end).then_some(TextRange { start, end })
    }
}

/// Text that cannot be edited, though it may look like a field: a read-only
/// value, Word's Protected View (text attribute `IsReadOnly`), a Chromium
/// page itself (MSAA read-only state).
fn is_read_only(element: &IUIAutomationElement, document: &IUIAutomationTextRange) -> bool {
    unsafe {
        let value = element.GetCurrentPatternAs::<IUIAutomationValuePattern>(UIA_ValuePatternId).ok();
        if let Some(value) = &value {
            if value.CurrentIsReadOnly().is_ok_and(|read_only| read_only.as_bool()) {
                return true;
            }
        }
        if document.GetAttributeValue(UIA_IsReadOnlyAttributeId).is_ok_and(|attribute| take_bool(attribute)) {
            return true;
        }
        value.is_none()
            && element
                .GetCurrentPatternAs::<IUIAutomationLegacyIAccessiblePattern>(UIA_LegacyIAccessiblePatternId)
                .and_then(|legacy| legacy.CurrentState())
                .is_ok_and(|state| state & STATE_SYSTEM_READONLY != 0)
    }
}

/// UIA control type ids.
const EDIT: i32 = 50004;
const COMBO_BOX: i32 = 50003;

fn role_name(control_type: i32) -> String {
    match control_type {
        50003 => "ComboBox".into(),
        50004 => "Edit".into(),
        50025 => "Custom".into(),
        50026 => "Group".into(),
        50030 => "Document".into(),
        50033 => "Pane".into(),
        other => format!("ControlType{other}"),
    }
}

/// Single-line fields for logging in (user name, e-mail, one-time code). Their
/// text is private and never prose worth checking, so it is not even read.
fn is_login_field(element: &IUIAutomationElement, control_type: i32) -> bool {
    if !matches!(control_type, EDIT | COMBO_BOX) {
        return false;
    }
    unsafe {
        [element.CurrentName(), element.CurrentAutomationId(), element.CurrentHelpText()]
            .into_iter()
            .map(bstr_text)
            .any(|label| login_label(&label))
    }
}

/// The top-level window of an element (Chromium's elements have no window
/// handle of their own; they belong to the window in front).
fn root_window(element: &IUIAutomationElement) -> HWND {
    unsafe {
        match element.CurrentNativeWindowHandle() {
            Ok(window) if !window.is_invalid() => GetAncestor(window, GA_ROOT),
            _ => GetForegroundWindow(),
        }
    }
}

/// The parts of a `FieldSnapshot` that come from reading the text.
struct Reading {
    length: usize,
    text: Option<String>,
    caret: Option<usize>,
    selection: Option<TextRange>,
    selected_text: Option<String>,
    paragraph: Option<Segment>,
    visible: Option<TextRange>,
    visible_text: Option<Segment>,
}

/// Reads a field whose whole text `GetText` returns; offsets per spec, section 3.
fn read_whole(
    document: &IUIAutomationTextRange,
    pattern: &IUIAutomationTextPattern,
    selected: Option<&IUIAutomationTextRange>,
) -> Option<Reading> {
    let all = range_text(document)?;
    let length = all.encode_utf16().count();
    // While the focus moves, Chromium can answer with the selection of
    // the next field (seen: caret 70 in a 52-unit textarea): an offset
    // beyond the text is not this field's.
    let within = |offset: &usize| *offset <= length;
    let caret = selected.and_then(|range| offset_of(document, range, TextPatternRangeEndpoint_Start)).filter(within);
    let selection_end = selected.and_then(|range| offset_of(document, range, TextPatternRangeEndpoint_End)).filter(within);
    let selection = caret
        .zip(selection_end)
        .filter(|(start, end)| end > start)
        .map(|(start, end)| TextRange { start, end });
    let selected_text = selection
        .filter(|range| range.end - range.start <= SELECTION_LIMIT)
        .and_then(|range| utf16_slice(&all, range.start, range.end - range.start));
    let visible = visible_range(document, pattern);
    let paragraph = caret.map(|caret| paragraph_around(&all, 0, caret));
    let (text, visible_text) = if length <= FULL_TEXT_LIMIT {
        (Some(all), None)
    } else {
        let visible_text = visible.and_then(|visible| {
            let start = visible.start.saturating_sub(VISIBLE_MARGIN);
            let end = (visible.end + VISIBLE_MARGIN).min(length).min(start + VISIBLE_LIMIT);
            let window = utf16_slice(&all, start, end.checked_sub(start)?)?;
            whole_paragraphs(&window, start, length)
        });
        (None, visible_text)
    };
    Some(Reading { length, text, caret, selection, selected_text, paragraph, visible, visible_text })
}

fn snapshot(element: &IUIAutomationElement, documents: &mut word::Documents) -> Option<(Field, FieldSnapshot)> {
    unsafe {
        if element.CurrentIsPassword().ok()?.as_bool() {
            return None;
        }
        let control_type = element.CurrentControlType().ok()?.0;
        // Fields without a TextPattern (WinForms) come with the EditMessages
        // model (plan, step 5).
        let pattern = element.GetCurrentPatternAs::<IUIAutomationTextPattern>(UIA_TextPatternId).ok()?;
        let document = pattern.DocumentRange().ok()?;
        if is_read_only(element, &document) || is_login_field(element, control_type) {
            return None;
        }
        let pid = element.CurrentProcessId().ok()?;
        let selected = first_selection(&pattern);
        // Word (and Outlook's editor) is read one paragraph at a time: its
        // GetText is capped and can be cut at fields (spec, finding 14).
        let word_window = (bstr_text(element.CurrentClassName()) == "_WwG")
            .then(|| element.CurrentNativeWindowHandle().ok())
            .flatten()
            .map(|window| window.0 as isize);
        let reading = match word_window {
            Some(window) => word::read(window, &pattern, &document, documents, selected.as_ref())?,
            None => read_whole(&document, &pattern, selected.as_ref())?,
        };
        let window = root_window(element);
        let element_rect = rect_from(element.CurrentBoundingRectangle().ok()?);
        // Chromium's element rectangles cover the whole content, however long.
        let bounds = window_rect(window)
            .and_then(|window| element_rect.intersect(&window))
            .unwrap_or(element_rect);
        use_scale_at(&bounds);
        let snapshot = FieldSnapshot {
            pid,
            window: window.0 as u64,
            docs_view: None,
            role: role_name(control_type),
            secure: false,
            own_process: pid == std::process::id() as i32,
            bounds: logical(bounds),
            caret_bounds: selected.as_ref().filter(|_| reading.caret.is_some()).and_then(caret_bounds).map(logical),
            length: reading.length,
            text: reading.text,
            caret: reading.caret,
            selection: reading.selection,
            selected_text: reading.selected_text,
            paragraph: reading.paragraph,
            visible: reading.visible,
            visible_text: reading.visible_text,
        };
        Some((Field { element: element.clone(), text: pattern, word: word_window, window: window.0 as isize }, snapshot))
    }
}

/// What one poll of the focused element found.
enum Focus {
    /// No text field (or one Emendo must not read).
    None,
    /// Focus is in one of Emendo's own windows (usually a click on the overlay).
    Own,
    Field(FieldSnapshot, Option<docs::Geometry>),
}

/// The `_WwG` window of each visible Word window (`OpusApp` › `_WwF` ›
/// `_WwB` › `_WwG`).
fn word_document_windows() -> Vec<HWND> {
    let class = |name: &str| to_wide(name);
    let (opus, frame, body, grid) = (class("OpusApp"), class("_WwF"), class("_WwB"), class("_WwG"));
    let child = |parent: HWND, name: &[u16]| unsafe { FindWindowExW(Some(parent), None, PCWSTR(name.as_ptr()), PCWSTR::null()).ok() };
    let mut windows = Vec::new();
    let mut after = None;
    while let Ok(top) = unsafe { FindWindowExW(None, after, PCWSTR(opus.as_ptr()), PCWSTR::null()) } {
        after = Some(top);
        if !unsafe { IsWindowVisible(top) }.as_bool() {
            continue;
        }
        if let Some(document) = child(top, &frame).and_then(|f| child(f, &body)).and_then(|b| child(b, &grid)) {
            windows.push(document);
        }
    }
    windows
}

/// Starts the tables of Word documents that are open but not focused, so a
/// long one is ready when the user gets to it: after Emendo starts (at login,
/// after an update) or when a document opens behind another app.
fn discover_word_documents(uia: &mut Uia) {
    for window in word_document_windows() {
        let key = window.0 as isize;
        if uia.documents.knows(key) {
            continue;
        }
        let document = unsafe {
            uia.automation.ElementFromHandle(window).ok().and_then(|element| {
                let pattern = element.GetCurrentPatternAs::<IUIAutomationTextPattern>(UIA_TextPatternId).ok()?;
                let range = pattern.DocumentRange().ok()?;
                // Protected View: never reported, so not worth reading.
                (!is_read_only(&element, &range)).then_some(range)
            })
        };
        if let Some(range) = document {
            uia.documents.adopt(key, &range);
        }
    }
}

/// Word's modern comments: while one is written, the focused element is the
/// `_WwG` document without keyboard focus, and the comment's editor is found
/// only by a search from the Word window (130–142 ms; spec, finding 18). So
/// the editor found is kept while it has the focus, and searched for again at
/// most once per `COMMENT_SEARCH`.
fn comment_editor(uia: &mut Uia, focused: &IUIAutomationElement) -> Option<IUIAutomationElement> {
    unsafe {
        if bstr_text(focused.CurrentClassName()) != "_WwG" || focused.CurrentHasKeyboardFocus().ok()?.as_bool() {
            uia.comment = None;
            return None;
        }
        if let Some(editor) = &uia.comment {
            if editor.CurrentHasKeyboardFocus().is_ok_and(|focus| focus.as_bool()) {
                return Some(editor.clone());
            }
            uia.comment = None;
        }
        if uia.comment_search.is_some_and(|at| at.elapsed() < COMMENT_SEARCH) {
            return None;
        }
        uia.comment_search = Some(Instant::now());
        let word = uia.automation.ElementFromHandle(root_window(focused)).ok()?;
        let condition = uia.automation.CreatePropertyCondition(UIA_HasKeyboardFocusPropertyId, &VARIANT::from(true)).ok()?;
        let editor = word.FindFirst(TreeScope_Descendants, &condition).ok()?;
        // A text field, not the document or a button of the comment card.
        editor.GetCurrentPatternAs::<IUIAutomationTextPattern>(UIA_TextPatternId).ok()?;
        if bstr_text(editor.CurrentClassName()) == "_WwG" {
            return None;
        }
        log!("[emendo] word-comment name_len={}", bstr_text(editor.CurrentName()).chars().count());
        uia.comment = Some(editor.clone());
        Some(editor)
    }
}

/// PowerPoint's document window, when it has the focus (its UIA element shows
/// no text and, though it is that window, an empty class name; spec, finding 19).
fn powerpoint_window(element: &IUIAutomationElement) -> Option<HWND> {
    let window = unsafe { element.CurrentNativeWindowHandle() }.ok().filter(|window| !window.is_invalid())?;
    (window_class(window) == "mdiClass").then_some(window)
}

fn poll_slide(uia: &mut Uia, window: HWND, pid: i32) -> Focus {
    let key = window.0 as isize;
    let document = match &uia.slide_document {
        Some((known, document)) if *known == key => document.clone(),
        _ => {
            let Some(document) = powerpoint::document_window(window) else {
                log!("[emendo] powerpoint-window missing");
                return Focus::None;
            };
            log!("[emendo] powerpoint-window found");
            uia.slide_document = Some((key, document.clone()));
            document
        }
    };
    let Some((mut slide, snapshot)) = powerpoint::snapshot(window, document, pid) else {
        return Focus::None;
    };
    if let Some(before) = uia.slide.take() {
        slide.follow(before);
    }
    TARGET_PID.store(snapshot.pid, Ordering::Relaxed);
    panels::set_target_window(HWND(snapshot.window as *mut c_void));
    uia.target = None;
    uia.docs = None;
    TARGET_WORD.store(0, Ordering::Relaxed);
    uia.probe = None;
    uia.slide = Some(slide);
    Focus::Field(snapshot, None)
}

fn poll_focus(uia: &mut Uia, own_pid: i32) -> Focus {
    let Ok(element) = (unsafe { uia.automation.GetFocusedElement() }) else {
        return Focus::None;
    };
    let element = comment_editor(uia, &element).unwrap_or(element);
    let Ok(pid) = (unsafe { element.CurrentProcessId() }) else {
        return Focus::None;
    };
    if pid == own_pid {
        return Focus::Own;
    }
    let app = app_info(pid);
    if app.as_ref().is_some_and(|(id, name)| is_blocked(id, name)) {
        return Focus::None;
    }
    if app.as_ref().is_some_and(|(id, _)| docs::is_browser(id)) {
        if let Some(doc) = docs_bridge::focused_document() {
            // The input iframe can expose a TextPattern with unrelated text.
            // While the bridge owns focus, only the rendered page can be a field.
            let window = unsafe { GetForegroundWindow() };
            let mut front_pid = 0;
            unsafe { GetWindowThreadProcessId(window, Some(&mut front_pid)) };
            if front_pid != pid as u32 {
                return Focus::None;
            }
            let Some((target, snapshot, geometry)) = docs::snapshot(&uia.automation, &element, window, doc, pid) else {
                return Focus::None;
            };
            TARGET_PID.store(pid, Ordering::Relaxed);
            TARGET_WORD.store(0, Ordering::Relaxed);
            // The snapshot's window is a tab identity, not a native HWND.
            panels::set_target_window(window);
            uia.target = None;
            uia.probe = None;
            uia.slide = None;
            uia.docs = Some(target);
            return Focus::Field(snapshot, Some(geometry));
        }
    }
    if let Some(window) = powerpoint_window(&element) {
        return poll_slide(uia, window, pid);
    }
    match snapshot(&element, &mut uia.documents) {
        Some((field, snapshot)) => {
            uia.slide = None;
            uia.docs = None;
            TARGET_PID.store(snapshot.pid, Ordering::Relaxed);
            panels::set_target_window(HWND(snapshot.window as *mut c_void));
            // A cached probe belongs to the field it was located in.
            let same_field = uia.target.as_ref().is_some_and(|old| {
                unsafe { uia.automation.CompareElements(&old.element, &element) }.is_ok_and(|same| same.as_bool())
            });
            if !same_field {
                uia.probe = None;
            }
            TARGET_WORD.store(field.word.unwrap_or(0), Ordering::Relaxed);
            uia.target = Some(field);
            note_rejected(None);
            Focus::Field(snapshot, None)
        }
        None => {
            note_rejected(rejection(&element, app.as_ref().map(|(id, _)| id.as_str())).as_deref());
            Focus::None
        }
    }
}

thread_local! {
    /// The rejection logged last (`note_rejected`).
    static LAST_REJECTION: std::cell::RefCell<Option<String>> = const { std::cell::RefCell::new(None) };
}

/// Logs why a focused element that looks like a place to type is no field,
/// once per element kind in a row: an app where Emendo does nothing (Word for
/// the web in Firefox, 2026-12-09) left no trace in the log. `None`: a field
/// was found, or the element is no candidate.
fn note_rejected(line: Option<&str>) {
    LAST_REJECTION.with(|last| {
        let mut last = last.borrow_mut();
        if last.as_deref() != line {
            if let Some(line) = line {
                log!("[emendo] field-rejected {line}");
            }
            *last = line.map(str::to_string);
        }
    });
}

/// Why `element` is no field, with what identifies its kind (never its text
/// or name: those can be the user's): app, control type, class, framework,
/// automation id and the patterns it offers. `None` for elements that are
/// clearly no place to type (buttons, menus, lists) and offer no text.
fn rejection(element: &IUIAutomationElement, app: Option<&str>) -> Option<String> {
    unsafe {
        let control_type = element.CurrentControlType().ok()?.0;
        let text = element.GetCurrentPatternAs::<IUIAutomationTextPattern>(UIA_TextPatternId).is_ok();
        let value = element.GetCurrentPatternAs::<IUIAutomationValuePattern>(UIA_ValuePatternId).is_ok();
        let typable = matches!(control_type, EDIT | COMBO_BOX | 50025 | 50026 | 50030 | 50033);
        if !typable && !text && !value {
            return None;
        }
        let reason = match element.CurrentIsPassword() {
            Ok(password) if password.as_bool() => "password",
            Err(_) => "no-password-state",
            Ok(_) => match element.GetCurrentPatternAs::<IUIAutomationTextPattern>(UIA_TextPatternId) {
                Err(_) => "no-text-pattern",
                Ok(pattern) => match pattern.DocumentRange() {
                    Err(_) => "no-document-range",
                    Ok(document) if is_read_only(element, &document) => "read-only",
                    Ok(_) if is_login_field(element, control_type) => "login-field",
                    Ok(_) => "not-readable",
                },
            },
        };
        let mut patterns = Vec::new();
        if text {
            patterns.push("Text");
        }
        if value {
            patterns.push("Value");
        }
        if element.GetCurrentPatternAs::<IUIAutomationLegacyIAccessiblePattern>(UIA_LegacyIAccessiblePatternId).is_ok() {
            patterns.push("Legacy");
        }
        Some(format!(
            "reason={reason} app={} role={} class={:?} framework={:?} id={:?} patterns={}",
            app.unwrap_or("?"),
            role_name(control_type),
            bstr_text(element.CurrentClassName()),
            bstr_text(element.CurrentFrameworkId()),
            bstr_text(element.CurrentAutomationId()),
            if patterns.is_empty() { "-".to_string() } else { patterns.join(",") }
        ))
    }
}

fn create_automation() -> windows::core::Result<IUIAutomation> {
    unsafe {
        CoInitializeEx(None, COINIT_MULTITHREADED).ok()?;
        let automation: IUIAutomation = CoCreateInstance(&CUIAutomation8, None, CLSCTX_INPROC_SERVER)?;
        if let Ok(automation) = automation.cast::<IUIAutomation2>() {
            let _ = automation.SetConnectionTimeout(UIA_TIMEOUT_MS);
            let _ = automation.SetTransactionTimeout(UIA_TIMEOUT_MS);
        }
        Ok(automation)
    }
}

fn rounded(rect: &Rect) -> [i64; 4] {
    [rect.x, rect.y, rect.width, rect.height].map(|v| v.round() as i64)
}

/// Polls the focused element. Text changes are emitted as `field-update` (the
/// frontend debounces and re-checks); pure geometry changes — scrolling,
/// moving or resizing the window — only call `on_geometry` so the overlay can
/// follow the field without another language check.
pub fn start_monitor(
    app: AppHandle,
    on_geometry: impl Fn(&FieldSnapshot) + Send + 'static,
    on_app: impl Fn(Option<AppStatus>) + Send + 'static,
) {
    thread::spawn(move || {
        let automation = match create_automation() {
            Ok(automation) => automation,
            Err(error) => {
                log!("[emendo] uia-unavailable error={}", crate::telemetry::scrub::short_error(&error));
                crate::telemetry::error("adapter", crate::telemetry::class::OTHER, &[("site", serde_json::json!("uia-unavailable"))]);
                return;
            }
        };
        UIA.with(|uia| *uia.borrow_mut() = Some(Uia {
            automation,
            target: None,
            docs: None,
            probe: None,
            documents: word::Documents::default(),
            comment: None,
            comment_search: None,
            slide: None,
            slide_document: None,
        }));
        let (sender, jobs) = mpsc::channel::<Job>();
        let _ = UIA_THREAD.set(thread::current().id());
        let _ = JOBS.set(sender);
        log!("[emendo] uia-monitor started");

        let own_pid = std::process::id() as i32;
        let mut last_app: Option<AppStatus> = None;
        // See the macOS monitor: what a change means for the checker.
        type TextKey = (i32, String, usize, Option<String>, Option<Segment>, Option<TextRange>, Option<TextRange>, Option<String>);
        let mut last_text: Option<TextKey> = None;
        let mut last_geometry = None;
        let mut last_docs = None;
        let mut had_field = false;
        let mut misses = 0;
        let mut next_discovery = Instant::now();
        loop {
            let next_poll = Instant::now() + POLL;
            let front = frontmost_pid();
            // Emendo itself and the taskbar (clicked to open the tray menu)
            // keep the user's app and field: the menu acts on them.
            let held = front == Some(own_pid) || shell_in_front();
            // The app in front drives the menu entries.
            if let Some(pid) = front.filter(|_| !held) {
                let status = app_info(pid).map(|(id, name)| app_status(&id, &name));
                if status != last_app {
                    last_app = status.clone();
                    on_app(status);
                }
            }
            if !held {
                if RESEND.swap(false, Ordering::Relaxed) {
                    last_text = None;
                }
                let polled = Instant::now();
                let focus = UIA.with(|uia| match uia.borrow_mut().as_mut() {
                    Some(uia) => {
                        let focus = poll_focus(uia, own_pid);
                        if matches!(focus, Focus::None) && uia.docs.take().is_some() {
                            TARGET_PID.store(0, Ordering::Relaxed);
                            panels::set_target_window(HWND::default());
                        }
                        focus
                    }
                    None => Focus::None,
                });
                if polled.elapsed() >= SLOW_JOB {
                    log!("[emendo] uia-poll slow took={:?}", polled.elapsed());
                }
                match focus {
                    Focus::Own => {}
                    Focus::Field(snapshot, docs_geometry) => {
                        let docs = docs_geometry.map(|_| snapshot.window);
                        let docs_changed = last_docs != docs;
                        last_docs = docs;
                        had_field = true;
                        misses = 0;
                        let text_key = (
                            snapshot.pid,
                            snapshot.role.clone(),
                            snapshot.length,
                            snapshot.text.clone(),
                            snapshot.paragraph.clone(),
                            snapshot.visible,
                            snapshot.selection,
                            snapshot.docs_view.clone(),
                        );
                        let geometry = (rounded(&snapshot.bounds), docs_geometry);
                        if docs_changed || last_text.as_ref() != Some(&text_key) {
                            last_text = Some(text_key);
                            if !docs_changed && docs.is_some() && last_geometry != Some(geometry) {
                                on_geometry(&snapshot);
                            }
                            last_geometry = Some(geometry);
                            log!(
                                "[emendo] field-update role={} length={} full={} paragraph={:?} visible={:?} visible-text={:?} bounds=({},{} {}x{}) caret={:?} caret-bounds={}",
                                snapshot.role,
                                snapshot.length,
                                snapshot.text.is_some(),
                                snapshot.paragraph.as_ref().map(|p| (p.start, p.text.encode_utf16().count())),
                                snapshot.visible.map(|v| (v.start, v.end)),
                                snapshot.visible_text.as_ref().map(|p| (p.start, p.text.encode_utf16().count())),
                                snapshot.bounds.x,
                                snapshot.bounds.y,
                                snapshot.bounds.width,
                                snapshot.bounds.height,
                                snapshot.caret,
                                snapshot.caret_bounds.is_some()
                            );
                            if let Err(error) = app.emit("field-update", snapshot) {
                                log!("[emendo] field-update-emit-failed error={}", crate::telemetry::scrub::short_error(&error));
                                crate::telemetry::error("adapter", crate::telemetry::class::OTHER, &[("site", serde_json::json!("field-update-emit-failed"))]);
                            }
                        } else if last_geometry != Some(geometry) {
                            last_geometry = Some(geometry);
                            on_geometry(&snapshot);
                        }
                    }
                    // A busy app sometimes fails a single query; only repeated
                    // misses count as focus loss.
                    Focus::None if last_docs.is_none() && had_field && misses < 2 => misses += 1,
                    Focus::None => {
                        last_docs = None;
                        last_text = None;
                        last_geometry = None;
                        if had_field {
                            had_field = false;
                            log!("[emendo] field-cleared");
                            if let Err(error) = app.emit("field-cleared", true) {
                                log!("[emendo] field-cleared-emit-failed error={}", crate::telemetry::scrub::short_error(&error));
                                crate::telemetry::error("adapter", crate::telemetry::class::OTHER, &[("site", serde_json::json!("field-cleared-emit-failed"))]);
                            }
                        }
                    }
                }
            }
            // Windows needs no permission for UI Automation.
            if let Err(error) = app.emit("accessibility-status", true) {
                log!("[emendo] accessibility-status-emit-failed error={}", crate::telemetry::scrub::short_error(&error));
                crate::telemetry::error("adapter", crate::telemetry::class::OTHER, &[("site", serde_json::json!("accessibility-status-emit-failed"))]);
            }
            if Instant::now() >= next_discovery {
                next_discovery = Instant::now() + DISCOVERY;
                UIA.with(|uia| {
                    if let Some(uia) = uia.borrow_mut().as_mut() {
                        discover_word_documents(uia);
                    }
                });
            }
            // Jobs from other threads until the next poll; while a Word table
            // is unfinished, it is built in slices in between.
            loop {
                let now = Instant::now();
                if now >= next_poll {
                    break;
                }
                let building = UIA.with(|uia| uia.borrow().as_ref().is_some_and(|uia| uia.documents.building()));
                let wait = if building { (next_poll - now).min(BUILD_SLICE) } else { next_poll - now };
                match jobs.recv_timeout(wait) {
                    Ok(job) => UIA.with(|uia| {
                        if let Some(uia) = uia.borrow_mut().as_mut() {
                            job(uia);
                        }
                    }),
                    Err(mpsc::RecvTimeoutError::Timeout) if building => UIA.with(|uia| {
                        if let Some(uia) = uia.borrow_mut().as_mut() {
                            let deadline = (Instant::now() + BUILD_SLICE).min(next_poll);
                            uia.documents.build_some(deadline);
                        }
                    }),
                    Err(mpsc::RecvTimeoutError::Timeout) => break,
                    Err(mpsc::RecvTimeoutError::Disconnected) => return,
                }
            }
        }
    });
}

/// Reads the whole text of the remembered field (for "check whole document").
pub fn read_target_text() -> Result<String, String> {
    with_uia(|uia| {
        if uia.docs.is_some() {
            return Err(t("fix.google_docs_rendered_only"));
        }
        if let Some(slide) = &uia.slide {
            return powerpoint::whole_text(slide).ok_or_else(|| t("fix.field_gone"));
        }
        let field = uia.target.as_ref().ok_or_else(|| t("fix.no_field"))?;
        // The element must still be there (its window may have closed).
        unsafe { field.element.CurrentProcessId() }.map_err(|_| t("fix.field_gone"))?;
        if field.word.is_some() {
            let table = uia.word_table(field).ok_or_else(|| t("fix.unreadable"))?;
            return Ok(String::from_utf16_lossy(&table.units()));
        }
        let document = unsafe { field.text.DocumentRange() }.map_err(|_| t("fix.field_gone"))?;
        range_text(&document).ok_or_else(|| t("fix.unreadable"))
    })
    .unwrap_or_else(|| Err(t("fix.unreadable")))
}

// ---------------------------------------------------------------------------
// Underlines

/// Texts longer than this (UTF-16) also get an anchor at the start of the
/// visible text, so ranges on screen are reached by short moves.
const VISIBLE_ANCHOR_FROM: usize = 5_000;

/// Points of known offset to move from: the start of the text and, for long
/// texts, the start of what is on screen (where the underlines are).
fn anchors(document: &IUIAutomationTextRange, pattern: &IUIAutomationTextPattern, length: usize) -> Vec<Anchor> {
    let mut anchors: Vec<Anchor> = start_point(document).map(|point| Anchor { offset: 0, point }).into_iter().collect();
    if length > VISIBLE_ANCHOR_FROM {
        let visible = unsafe { pattern.GetVisibleRanges() }
            .ok()
            .filter(|ranges| unsafe { ranges.Length() }.is_ok_and(|count| count > 0))
            .and_then(|ranges| unsafe { ranges.GetElement(0) }.ok());
        if let Some(first) = visible {
            let offset = offset_of(document, &first, TextPatternRangeEndpoint_Start);
            if let (Some(offset), Some(point)) = (offset, start_point(&first)) {
                anchors.push(Anchor { offset, point });
            }
        }
    }
    anchors
}

/// The text of the remembered field and points of known offset in it.
struct Located<'a> {
    units: Vec<u16>,
    anchors: Vec<Anchor>,
    /// Word: anchors come from the paragraph table.
    table: Option<&'a paragraphs::Paragraphs<IUIAutomationTextRange>>,
}

impl Located<'_> {
    fn new<'a>(uia: &'a Uia, field: &Field) -> Option<Located<'a>> {
        if let Some(window) = field.word {
            word::note_document(window);
            let table = uia.word_table(field)?;
            return Some(Located { units: table.units(), anchors: Vec::new(), table: Some(table) });
        }
        let document = unsafe { field.text.DocumentRange() }.ok()?;
        let units: Vec<u16> = range_text(&document)?.encode_utf16().collect();
        let anchors = anchors(&document, &field.text, units.len());
        Some(Located { units, anchors, table: None })
    }

    /// The range of `start..end`. Word: through the paragraph table, whose
    /// offsets leave out tracked deletions.
    fn range(&self, start: usize, end: usize) -> Option<IUIAutomationTextRange> {
        match self.table {
            Some(table) => word::range(table, start, end),
            None => range_between(nearest(&self.anchors, start)?, start, end),
        }
    }

    /// The point at `offset`.
    fn point(&self, offset: usize) -> Option<IUIAutomationTextRange> {
        match self.table {
            Some(table) => word::point(table, offset),
            None => ranges::point_at(nearest(&self.anchors, offset)?, offset),
        }
    }

    /// The text of `range` as offsets count it (Word: without tracked deletions).
    fn text(&self, range: &IUIAutomationTextRange) -> Option<String> {
        match self.table {
            Some(_) => word::visible_text(range),
            None => range_text(range),
        }
    }
}

/// The range of the first character of `range`.
fn first_character(range: &IUIAutomationTextRange) -> Option<IUIAutomationTextRange> {
    let character = start_point(range)?;
    unsafe { character.MoveEndpointByUnit(TextPatternRangeEndpoint_End, TextUnit_Character, 1) }.ok()?;
    Some(character)
}

fn locate_spans(uia: &mut Uia, spans: &[(usize, usize, String)], clip: &Rect) -> Vec<Vec<Rect>> {
    let empty = || vec![Vec::new(); spans.len()];
    if let Some(target) = &uia.docs {
        let Some((doc, web)) = target.current() else {
            return empty();
        };
        let spans: Vec<_> = spans.iter().map(|(start, end, text)| (*start, *end, text.as_str())).collect();
        return docs_bridge::span_rects(&doc, &web, &spans, clip);
    }
    if let Some(slide) = uia.slide.as_mut() {
        return powerpoint::span_rects(slide, spans, clip);
    }
    let Some(field) = &uia.target else { return empty() };
    let Some(located) = Located::new(uia, field) else { return empty() };
    let mut probe = None;
    // Outlook answers each question slowly after a change: past the budget
    // the rest wait for a later round, so the field's poll is not held up.
    // The first span (the selection, when there is one) is always laid out.
    let deadline = Instant::now() + SPAN_BUDGET;
    let rects = spans
        .iter()
        .enumerate()
        .map(|(index, (start, end, text))| {
            if end <= start || (index > 0 && Instant::now() >= deadline) {
                return Vec::new();
            }
            let Some(found) = relocate(&located.units, *start, text) else { return Vec::new() };
            let length = text.encode_utf16().count();
            let Some(range) = located.range(found, found + length) else {
                return Vec::new();
            };
            // Only a range that reads the expected text is used (spec, section 3).
            if located.text(&range).as_deref() != Some(text.as_str()) {
                return Vec::new();
            }
            let lines: Vec<Rect> = range_rects(&range).into_iter().map(logical).filter_map(|r| r.intersect(clip)).collect();
            if probe.is_none() && !lines.is_empty() {
                probe = first_character(&range).map(|character| ((*start, *end), character));
            }
            lines
        })
        .collect();
    if probe.is_some() {
        uia.probe = probe;
    }
    rects
}

/// Rectangles (one per line) for each `(start, end, expected text)` span of
/// the remembered field, limited to what is visible inside `clip`.
pub fn span_rects(spans: &[(usize, usize, &str)], clip: &Rect) -> Vec<Vec<Rect>> {
    let owned: Vec<(usize, usize, String)> = spans.iter().map(|&(start, end, text)| (start, end, text.to_string())).collect();
    let clip = *clip;
    with_uia(move |uia| locate_spans(uia, &owned, &clip)).unwrap_or_else(|| vec![Vec::new(); spans.len()])
}

/// Cheap motion probe: the screen rectangle of the first character of a span,
/// used to notice scrolling and window moves quickly. The range is located
/// once and then only asked for its rectangle.
pub fn probe_rect(start: usize, end: usize) -> Option<Rect> {
    with_uia(move |uia| {
        if let Some(target) = &uia.docs {
            let (doc, web) = target.current()?;
            return docs_bridge::probe_rect(&doc, &web, start, end);
        }
        if let Some(slide) = uia.slide.as_mut() {
            return powerpoint::probe_rect(slide, start, end);
        }
        let cached = uia.probe.as_ref().filter(|(key, _)| *key == (start, end)).map(|(_, range)| range.clone());
        let range = match cached {
            Some(range) => range,
            None => {
                let field = uia.target.as_ref()?;
                let range = first_character(&Located::new(uia, field)?.point(start)?)?;
                uia.probe = Some(((start, end), range.clone()));
                range
            }
        };
        range_rects(&range).into_iter().next().map(logical)
    })
    .flatten()
}

// ---------------------------------------------------------------------------
// Applying suggestions

/// Replaces `start..end` (UTF-16, relative to the segment) inside the segment
/// `segment_text`, which must currently sit at `segment_start` in the
/// remembered field. Nothing is written unless the segment is still exactly
/// as checked (`replace.rs`).
pub fn replace_range(
    segment_start: usize,
    segment_text: &str,
    start: usize,
    end: usize,
    replacement: &str,
    whole: bool,
) -> Result<(), String> {
    replace_range_for_view(segment_start, segment_text, start, end, replacement, whole, None)
}

pub(crate) fn replace_range_for_view(
    segment_start: usize,
    segment_text: &str,
    start: usize,
    end: usize,
    replacement: &str,
    whole: bool,
    view: Option<&str>,
) -> Result<(), String> {
    let (grid, docs) = edit_target(view)?;
    if let Some(key) = docs {
        return docs_bridge::replace_range_for_view(&key, view, segment_start, segment_text, start, end, replacement).map(|_| ());
    }
    let segment: Vec<u16> = segment_text.encode_utf16().collect();
    if start > end || end > segment.len() {
        return Err(t("fix.invalid_range"));
    }
    let edit = replace::Edit { segment_start, segment, start, end, replacement: replacement.to_string(), whole };
    // Word and Outlook: through the object model, without the UIA thread.
    if grid != 0 {
        let edits = [edit.clone()];
        if let Some(result) = in_com_thread(move || replace::replace_in_word(grid, &edits)).flatten() {
            return result;
        }
    }
    let timeout = replace::job_timeout(replacement.encode_utf16().count(), whole);
    // No answer in time: the app is slow, or the UIA thread is stuck. The job
    // may still finish, so this is not "the field is gone".
    let queued = std::time::Instant::now();
    with_uia_within(timeout, move |uia| {
        // Focus may have changed while the native edit waited in the queue.
        docs_bridge::check_view(uia.docs.is_some(), Some(""))?;
        log!("[emendo] replace-job started after {:?} in the queue", queued.elapsed());
        replace::replace(uia, &edit)
    })
    .unwrap_or_else(|| Err(t("fix.timed_out")))
}

/// The `_WwG` window of the remembered field when it is a Word or Outlook
/// document (0 otherwise), for what runs outside the UIA thread.
static TARGET_WORD: std::sync::atomic::AtomicIsize = std::sync::atomic::AtomicIsize::new(0);

fn edit_target(view: Option<&str>) -> Result<(isize, Option<DocsKey>), String> {
    let grid = TARGET_WORD.load(Ordering::Relaxed);
    // Word and Outlook's object model must remain independent of UIA.
    if grid != 0 && view.is_none_or(str::is_empty) {
        return Ok((grid, None));
    }
    let (grid, docs) = with_uia(|uia| {
        (TARGET_WORD.load(Ordering::Relaxed), uia.docs.as_ref().map(|target| target.key.clone()))
    }).ok_or_else(|| t("fix.timed_out"))?;
    docs_bridge::check_view(docs.is_some(), view)?;
    // The bridge may wait for Chrome's reply. Return just the key so the UIA
    // thread can keep polling and serving geometry while the caller waits.
    Ok((grid, docs))
}

/// Runs `job` on a thread of its own in the multithreaded apartment: calls
/// into Word's object model that must not wait in the UIA thread's queue.
fn in_com_thread<T: Send + 'static>(job: impl FnOnce() -> T + Send + 'static) -> Option<T> {
    thread::spawn(move || {
        let initialized = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) }.is_ok();
        let result = job();
        if initialized {
            unsafe { windows::Win32::System::Com::CoUninitialize() };
        }
        result
    })
    .join()
    .ok()
}

/// The suggestions of a selection (`fixPlan` in rewrite.js). Word and Outlook
/// take them at once: each segment's change in as few writes as its
/// formatting allows, all one undo step. Elsewhere, and where the object
/// model does not take them, one by one.
pub fn replace_fixes(fixes: &[Fix]) -> Result<(), String> {
    replace_fixes_for_view(fixes, None)
}

pub(crate) fn replace_fixes_for_view(fixes: &[Fix], view: Option<&str>) -> Result<(), String> {
    let (grid, docs) = edit_target(view)?;
    if let Some(key) = docs {
        return docs_bridge::replace_fixes_for_view(&key, fixes, view);
    }
    if grid != 0 {
        if let Some(edits) = replace::segment_edits(fixes) {
            if let Some(result) = in_com_thread(move || replace::replace_in_word(grid, &edits)).flatten() {
                return result;
            }
        }
    } else if let Some(edits) = replace::segment_edits(fixes) {
        // Word for the web: all at once, as the paste uses up the selection.
        let units = edits.iter().map(|edit| edit.replacement.encode_utf16().count()).sum();
        let pasted = with_uia_within(replace::job_timeout(units, true), move |uia| {
            if let Err(error) = docs_bridge::check_view(uia.docs.is_some(), Some("")) {
                return Some(Err(error));
            }
            replace::replace_in_office_web(uia, &edits)
        })
        .ok_or_else(|| t("fix.timed_out"))?;
        if let Some(result) = pasted {
            return result;
        }
    }
    fixes
        .iter()
        .try_for_each(|fix| replace_range_for_view(fix.segment_start, &fix.segment_text, fix.start, fix.end, &fix.replacement, false, Some("")))
}

// ---------------------------------------------------------------------------
// Not implemented yet (plan, step 4.4).

/// UI Automation needs no permission on Windows.
pub fn accessibility_status() -> bool {
    true
}
pub fn open_accessibility_settings() -> Result<(), String> {
    Ok(())
}
/// The dot is drawn into the tray icon (`tray_icon`).
pub fn set_status_dot(_dot: Option<StatusDot>) {}

/// The window of the tray-icon crate behind Emendo's tray icon.
fn tray_window() -> Option<HWND> {
    let class = to_wide("tray_icon_app");
    let own = std::process::id();
    let mut after = None;
    unsafe {
        while let Ok(window) = FindWindowExW(None, after, PCWSTR(class.as_ptr()), PCWSTR::null()) {
            let mut pid = 0u32;
            GetWindowThreadProcessId(window, Some(&mut pid));
            if pid == own {
                return Some(window);
            }
            after = Some(window);
        }
    }
    None
}

/// Copies `text` into a NUL-terminated field, cut to fit.
fn fill(field: &mut [u16], text: &str) {
    let units: Vec<u16> = text.encode_utf16().take(field.len() - 1).collect();
    field[..units.len()].copy_from_slice(&units);
    field[units.len()] = 0;
}

/// A balloon from Emendo's tray icon, which Windows 10 and later show as a
/// notification. Tauri does not expose the icon; the tray-icon crate numbers
/// its icons from 1, and only the right one accepts the change.
pub fn notify(title: &str, body: &str) {
    let Some(window) = tray_window() else {
        log!("[emendo] notify failed: no tray window");
        crate::telemetry::error("adapter", crate::telemetry::class::OTHER, &[("site", serde_json::json!("notify-failed"))]);
        return;
    };
    let mut data = NOTIFYICONDATAW {
        cbSize: std::mem::size_of::<NOTIFYICONDATAW>() as u32,
        hWnd: window,
        uFlags: NIF_INFO,
        dwInfoFlags: NIIF_INFO | NIIF_RESPECT_QUIET_TIME,
        ..Default::default()
    };
    fill(&mut data.szInfoTitle, title);
    fill(&mut data.szInfo, body);
    for id in 1..=8 {
        data.uID = id;
        if unsafe { Shell_NotifyIconW(NIM_MODIFY, &data) }.as_bool() {
            return;
        }
    }
    log!("[emendo] notify failed: tray icon not found");
    crate::telemetry::error("adapter", crate::telemetry::class::OTHER, &[("site", serde_json::json!("notify-failed"))]);
}
static ON_ACTIVATE: OnceLock<Box<dyn Fn(i32) + Send + Sync>> = OnceLock::new();

/// Called by Windows when another window comes to the front.
unsafe extern "system" fn foreground_changed(
    _hook: HWINEVENTHOOK,
    _event: u32,
    window: HWND,
    _object: i32,
    _child: i32,
    _thread: u32,
    _time: u32,
) {
    // The taskbar and menus are no switch (see `SHELL_CLASSES`).
    if SHELL_CLASSES.contains(&window_class(window).as_str()) {
        return;
    }
    let mut pid = 0u32;
    GetWindowThreadProcessId(window, Some(&mut pid));
    if let (true, Some(on_activate)) = (pid != 0, ON_ACTIVATE.get()) {
        on_activate(pid as i32);
    }
}

/// Calls `on_activate(pid)` whenever a window of another app comes to the
/// front, so marks over the previous app go at once instead of at the next
/// poll. Emendo's own windows are skipped.
pub fn watch_app_activation(on_activate: impl Fn(i32) + Send + Sync + 'static) {
    if ON_ACTIVATE.set(Box::new(on_activate)).is_err() {
        return;
    }
    // Out-of-context events arrive through the message loop of the thread
    // that set the hook.
    thread::spawn(|| unsafe {
        let hook = SetWinEventHook(
            EVENT_SYSTEM_FOREGROUND,
            EVENT_SYSTEM_FOREGROUND,
            None,
            Some(foreground_changed),
            0,
            0,
            WINEVENT_OUTOFCONTEXT | WINEVENT_SKIPOWNPROCESS,
        );
        if hook.is_invalid() {
            log!("[emendo] activation-watch unavailable");
            crate::telemetry::error("adapter", crate::telemetry::class::OTHER, &[("site", serde_json::json!("activation-watch-unavailable"))]);
            return;
        }
        log!("[emendo] activation-watch started");
        let mut message = MSG::default();
        while GetMessageW(&mut message, None, 0, 0).as_bool() {
            let _ = TranslateMessage(&message);
            DispatchMessageW(&message);
        }
    });
}

#[cfg(test)]
mod tests {
    use super::{rects_from_doubles, Rect};

    #[test]
    fn reads_one_rectangle_per_four_doubles() {
        let values = [10.0, 20.0, 30.0, 12.0, 10.0, 34.0, 8.0, 12.0, 99.0];
        assert_eq!(
            rects_from_doubles(&values),
            vec![
                Rect { x: 10.0, y: 20.0, width: 30.0, height: 12.0 },
                Rect { x: 10.0, y: 34.0, width: 8.0, height: 12.0 },
            ]
        );
        // A caret is a rectangle of width 0 (or 1); empty lines have no height.
        assert_eq!(rects_from_doubles(&[5.0, 6.0, 0.0, 14.0]).len(), 1);
        assert!(rects_from_doubles(&[5.0, 6.0, 0.0, 0.0]).is_empty());
    }
}
