//! The card (overlay) and underline windows. They must never take the
//! activation (and with it the keyboard) from the app the user types in,
//! never appear in the taskbar or Alt+Tab, and the underlines stay below the
//! card.
//!
//! tao rewrites a window's extended styles whenever it shows or hides it and
//! shows it with `SW_SHOW`, which activates. So the windows are subclassed:
//! position changes never activate, clicks do not activate, and the styles
//! keep `WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW` whatever tao writes. All of
//! this runs on the main thread, which owns the windows.

use std::{
    ffi::c_void,
    sync::atomic::{AtomicBool, AtomicIsize, Ordering},
};

use windows::Win32::{
    Foundation::{HWND, LPARAM, LRESULT, WPARAM},
    UI::{
        Shell::{DefSubclassProc, SetWindowSubclass},
        WindowsAndMessaging::{
            GetForegroundWindow, GetWindowLongPtrW, IsWindow, SetForegroundWindow, SetWindowLongPtrW, SetWindowPos,
            GWL_EXSTYLE, HWND_TOPMOST, MA_NOACTIVATE, STYLESTRUCT, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE, SWP_NOZORDER,
            PostMessageW, WA_INACTIVE, WINDOWPOS, WM_ACTIVATE, WM_APP, WM_MOUSEACTIVATE, WM_STYLECHANGING, WM_WINDOWPOSCHANGING, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW,
        },
    },
};

/// The card's window, once `raise_panel_level` has named it.
static OVERLAY: AtomicIsize = AtomicIsize::new(0);
/// The card takes the keyboard (the rewrite card's instruction field).
static KEYABLE: AtomicBool = AtomicBool::new(false);
/// The window in front before the card took the keyboard; it gets it back.
static PREVIOUS_FOREGROUND: AtomicIsize = AtomicIsize::new(0);

/// Top-level window of the field the monitor remembers.
static TARGET_WINDOW: AtomicIsize = AtomicIsize::new(0);

const SUBCLASS_ID: usize = 0x454D_454E;
const WM_RETURN_ACTIVATION: u32 = WM_APP + 0x45;

/// The window the activation goes back to after a click on the card.
pub fn set_target_window(window: HWND) {
    TARGET_WINDOW.store(window.0 as isize, Ordering::Relaxed);
}

fn may_activate(window: HWND) -> bool {
    KEYABLE.load(Ordering::Relaxed) && window.0 as isize == OVERLAY.load(Ordering::Relaxed)
}

unsafe extern "system" fn panel_proc(
    window: HWND,
    message: u32,
    wparam: WPARAM,
    lparam: LPARAM,
    _id: usize,
    _data: usize,
) -> LRESULT {
    match message {
        WM_MOUSEACTIVATE if !may_activate(window) => return LRESULT(MA_NOACTIVATE as isize),
        // A click on the card's web content activates it anyway: WebView2's
        // own child window answers WM_MOUSEACTIVATE. Hand the activation back
        // to the user's window once the click has been delivered; otherwise
        // whichever window Windows picks gets it when the card hides.
        WM_ACTIVATE if wparam.0 & 0xFFFF != WA_INACTIVE as usize && !may_activate(window) => {
            let _ = PostMessageW(Some(window), WM_RETURN_ACTIVATION, WPARAM(0), LPARAM(0));
        }
        WM_RETURN_ACTIVATION => {
            let target = HWND(TARGET_WINDOW.load(Ordering::Relaxed) as *mut c_void);
            if !may_activate(window) && GetForegroundWindow() == window && IsWindow(Some(target)).as_bool() {
                let _ = SetForegroundWindow(target);
                log!("[emendo] panel-activated, focus back to the field's window");
            }
            return LRESULT(0);
        }
        WM_WINDOWPOSCHANGING => {
            let position = &mut *(lparam.0 as *mut WINDOWPOS);
            if !may_activate(window) {
                position.flags |= SWP_NOACTIVATE;
            }
            // The underlines are shown after the card: keep them just below it.
            let overlay = OVERLAY.load(Ordering::Relaxed);
            if overlay != 0 && window.0 as isize != overlay && !position.flags.contains(SWP_NOZORDER) {
                position.hwndInsertAfter = HWND(overlay as *mut c_void);
            }
        }
        WM_STYLECHANGING if wparam.0 as i32 == GWL_EXSTYLE.0 => {
            let style = &mut *(lparam.0 as *mut STYLESTRUCT);
            style.styleNew |= WS_EX_TOOLWINDOW.0;
            if !may_activate(window) {
                style.styleNew |= WS_EX_NOACTIVATE.0;
            }
        }
        _ => {}
    }
    DefSubclassProc(window, message, wparam, lparam)
}

fn set_ex_style(window: HWND, add: u32, remove: u32) {
    unsafe {
        let style = GetWindowLongPtrW(window, GWL_EXSTYLE) as u32;
        SetWindowLongPtrW(window, GWL_EXSTYLE, ((style | add) & !remove) as isize);
    }
}

pub fn make_overlay_panel(window: *mut c_void) {
    let window = HWND(window);
    if !unsafe { SetWindowSubclass(window, Some(panel_proc), SUBCLASS_ID, 0) }.as_bool() {
        log!("[emendo] panel-subclass-failed");
        crate::telemetry::error("adapter", crate::telemetry::class::OTHER, &[("site", serde_json::json!("panel-subclass-failed"))]);
    }
    set_ex_style(window, (WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW).0, 0);
}

/// Names the card's window (the underlines are kept below it) and puts it
/// on top of the other topmost windows.
pub fn raise_panel_level(window: *mut c_void) {
    OVERLAY.store(window as isize, Ordering::Relaxed);
    let _ = unsafe {
        SetWindowPos(HWND(window), Some(HWND_TOPMOST), 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE)
    };
}

/// Lets the card take the keyboard (the rewrite card's instruction field),
/// or gives it back to the window that had it.
pub fn set_overlay_keyable(window: *mut c_void, keyable: bool) {
    let window = HWND(window);
    if KEYABLE.swap(keyable, Ordering::Relaxed) == keyable {
        return;
    }
    unsafe {
        if keyable {
            PREVIOUS_FOREGROUND.store(GetForegroundWindow().0 as isize, Ordering::Relaxed);
            set_ex_style(window, 0, WS_EX_NOACTIVATE.0);
            let _ = SetForegroundWindow(window);
        } else {
            set_ex_style(window, WS_EX_NOACTIVATE.0, 0);
            let previous = HWND(PREVIOUS_FOREGROUND.swap(0, Ordering::Relaxed) as *mut c_void);
            if GetForegroundWindow() == window && IsWindow(Some(previous)).as_bool() {
                let _ = SetForegroundWindow(previous);
            }
        }
    }
    log!("[emendo] overlay-keyable {keyable}");
}

/// The cards use CSS shadows on Windows (no native material yet).
pub fn set_window_shadow(_window: *mut c_void) {}

/// Debug helper: the window's extended style.
pub fn overlay_panel_state(window: *mut c_void) -> String {
    let style = unsafe { GetWindowLongPtrW(HWND(window), GWL_EXSTYLE) } as u32;
    format!(
        "ex-style={style:#010x} noactivate={} keyable={}",
        style & WS_EX_NOACTIVATE.0 != 0,
        KEYABLE.load(Ordering::Relaxed)
    )
}
