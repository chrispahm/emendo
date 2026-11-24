//! The low-level mouse hook, the Windows counterpart of the macOS event tap:
//! it notes scrolling and dragging (Word reports the old positions of its
//! text until scrolling ends, so motion is detected from the input itself)
//! and takes clicks on the selection handle away from the app below, whose
//! selection the click would otherwise drop.

use std::{
    sync::{Mutex, PoisonError},
    thread,
};

use windows::Win32::{
    Foundation::{LPARAM, LRESULT, WPARAM},
    System::LibraryLoader::GetModuleHandleW,
    UI::WindowsAndMessaging::{
        CallNextHookEx, DispatchMessageW, GetMessageW, SetWindowsHookExW, TranslateMessage, HC_ACTION, MSG,
        MSLLHOOKSTRUCT, WH_MOUSE_LL, WM_LBUTTONDOWN, WM_LBUTTONUP, WM_MOUSEHWHEEL, WM_MOUSEMOVE, WM_MOUSEWHEEL,
    },
};

use super::scale;
use crate::platform::Rect;

/// What the hook knows, in logical units like every `Rect`.
#[derive(Debug, Default)]
struct Watch {
    /// The selection handle on screen.
    target: Option<Rect>,
    /// The handle was clicked; taken by the hover tracker.
    clicked: bool,
    /// The button-up of a swallowed button-down is swallowed too.
    swallow_up: bool,
    left_down: bool,
    /// Time (ms since the epoch) and position of the last scroll or drag.
    last_motion: Option<(u64, f64, f64)>,
}

/// What a mouse message is to the hook.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Input {
    LeftDown,
    LeftUp,
    Move,
    Wheel,
}

impl Watch {
    /// Notes `input` at `(x, y)`; `true`: the app below must not get it.
    fn note(&mut self, input: Input, x: f64, y: f64, now: u64) -> bool {
        match input {
            Input::LeftDown => {
                if self.target.is_some_and(|rect| contains(&rect, x, y)) {
                    self.clicked = true;
                    self.swallow_up = true;
                    return true;
                }
                self.left_down = true;
            }
            Input::LeftUp => {
                self.left_down = false;
                if std::mem::take(&mut self.swallow_up) {
                    return true;
                }
            }
            Input::Wheel => self.last_motion = Some((now, x, y)),
            Input::Move if self.left_down => self.last_motion = Some((now, x, y)),
            Input::Move => {}
        }
        false
    }

    /// Milliseconds since the last scroll or drag inside `area` but not
    /// inside `except` (the open card, which lies over the field).
    fn motion_age(&self, area: &Rect, except: Option<&Rect>, now: u64) -> Option<u64> {
        let (at, x, y) = self.last_motion?;
        (contains(area, x, y) && !except.is_some_and(|rect| contains(rect, x, y))).then(|| now.saturating_sub(at))
    }
}

fn contains(rect: &Rect, x: f64, y: f64) -> bool {
    x >= rect.x && x <= rect.right() && y >= rect.y && y <= rect.bottom()
}

static WATCH: Mutex<Watch> =
    Mutex::new(Watch { target: None, clicked: false, swallow_up: false, left_down: false, last_motion: None });

fn watch() -> std::sync::MutexGuard<'static, Watch> {
    WATCH.lock().unwrap_or_else(PoisonError::into_inner)
}

fn now_millis() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_millis() as u64)
}

/// Runs for every mouse event on the desktop, so it only takes a lock.
/// Windows drops a hook that is too slow (`LowLevelHooksTimeout`).
unsafe extern "system" fn hook(code: i32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    if code == HC_ACTION as i32 {
        let input = match wparam.0 as u32 {
            WM_LBUTTONDOWN => Some(Input::LeftDown),
            WM_LBUTTONUP => Some(Input::LeftUp),
            WM_MOUSEMOVE => Some(Input::Move),
            WM_MOUSEWHEEL | WM_MOUSEHWHEEL => Some(Input::Wheel),
            _ => None,
        };
        if let Some(input) = input {
            let info = &*(lparam.0 as *const MSLLHOOKSTRUCT);
            let s = scale();
            if watch().note(input, info.pt.x as f64 / s, info.pt.y as f64 / s, now_millis()) {
                return LRESULT(1);
            }
        }
    }
    CallNextHookEx(None, code, wparam, lparam)
}

/// Installs the hook on a thread of its own, whose message loop Windows
/// calls it from.
pub fn start_scroll_watch() {
    thread::spawn(|| unsafe {
        let module = GetModuleHandleW(None).ok();
        match SetWindowsHookExW(WH_MOUSE_LL, Some(hook), module.map(Into::into), 0) {
            Ok(_) => log!("[emendo] scroll-watch started"),
            Err(error) => {
                log!("[emendo] scroll-watch unavailable error={}", crate::telemetry::scrub::short_error(&error));
                crate::telemetry::error("adapter", crate::telemetry::class::OTHER, &[("site", serde_json::json!("scroll-watch-unavailable"))]);
                return;
            }
        }
        let mut message = MSG::default();
        while GetMessageW(&mut message, None, 0, 0).as_bool() {
            let _ = TranslateMessage(&message);
            DispatchMessageW(&message);
        }
    });
}

pub fn set_click_target(rect: Option<Rect>) {
    watch().target = rect;
}

/// Whether the handle was clicked since the last call.
pub fn take_handle_click() -> bool {
    std::mem::take(&mut watch().clicked)
}

pub fn millis_since_scroll_in(area: &Rect, except: Option<&Rect>) -> Option<u64> {
    watch().motion_age(area, except, now_millis())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rect(x: f64, y: f64, width: f64, height: f64) -> Rect {
        Rect { x, y, width, height }
    }

    #[test]
    fn a_click_on_the_handle_is_taken_with_its_button_up() {
        let mut watch = Watch { target: Some(rect(10.0, 10.0, 20.0, 20.0)), ..Watch::default() };
        assert!(watch.note(Input::LeftDown, 15.0, 15.0, 0));
        assert!(watch.clicked);
        assert!(watch.note(Input::LeftUp, 50.0, 50.0, 1), "the up goes with its down, wherever it is");
        assert!(!watch.note(Input::LeftUp, 15.0, 15.0, 2), "only once");
    }

    #[test]
    fn other_clicks_reach_the_app() {
        let mut watch = Watch { target: Some(rect(10.0, 10.0, 20.0, 20.0)), ..Watch::default() };
        assert!(!watch.note(Input::LeftDown, 40.0, 15.0, 0));
        assert!(!watch.note(Input::LeftUp, 40.0, 15.0, 1));
        assert!(!watch.clicked);
        let mut without = Watch::default();
        assert!(!without.note(Input::LeftDown, 15.0, 15.0, 0));
    }

    #[test]
    fn scrolling_and_dragging_count_as_motion_moving_does_not() {
        let field = rect(0.0, 0.0, 100.0, 100.0);
        let mut watch = Watch::default();
        watch.note(Input::Move, 50.0, 50.0, 10);
        assert_eq!(watch.motion_age(&field, None, 20), None);
        watch.note(Input::Wheel, 50.0, 50.0, 100);
        assert_eq!(watch.motion_age(&field, None, 130), Some(30));
        watch.note(Input::LeftDown, 50.0, 50.0, 200);
        watch.note(Input::Move, 60.0, 50.0, 210);
        assert_eq!(watch.motion_age(&field, None, 215), Some(5));
        watch.note(Input::LeftUp, 60.0, 50.0, 220);
        watch.note(Input::Move, 70.0, 50.0, 300);
        assert_eq!(watch.motion_age(&field, None, 300), Some(90), "moving after the drag is not motion");
    }

    #[test]
    fn motion_counts_only_in_the_field_outside_the_card() {
        let field = rect(0.0, 0.0, 100.0, 100.0);
        let card = rect(40.0, 40.0, 30.0, 30.0);
        let mut watch = Watch::default();
        watch.note(Input::Wheel, 150.0, 50.0, 100);
        assert_eq!(watch.motion_age(&field, None, 100), None);
        watch.note(Input::Wheel, 50.0, 50.0, 100);
        assert_eq!(watch.motion_age(&field, Some(&card), 100), None);
        assert_eq!(watch.motion_age(&field, None, 100), Some(0));
    }
}
