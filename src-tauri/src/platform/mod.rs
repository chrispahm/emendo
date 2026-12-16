use serde::{Deserialize, Serialize};

/// Screen rectangle in global logical points, origin at the top-left of the
/// primary display (the coordinate space macOS Accessibility uses). Windows
/// has no such space across monitors with different scaling: there it is
/// physical pixels divided by the scale of the field's monitor
/// (`pixels_per_unit`).
#[derive(Debug, Clone, Copy, Default, PartialEq, Deserialize, Serialize)]
pub struct Rect {
    pub x: f64,
    pub y: f64,
    pub width: f64,
    pub height: f64,
}

impl Rect {
    pub fn right(&self) -> f64 {
        self.x + self.width
    }
    pub fn bottom(&self) -> f64 {
        self.y + self.height
    }
    pub fn union(&self, other: &Rect) -> Rect {
        let x = self.x.min(other.x);
        let y = self.y.min(other.y);
        Rect {
            x,
            y,
            width: self.right().max(other.right()) - x,
            height: self.bottom().max(other.bottom()) - y,
        }
    }
    pub fn intersect(&self, other: &Rect) -> Option<Rect> {
        let x = self.x.max(other.x);
        let y = self.y.max(other.y);
        let right = self.right().min(other.right());
        let bottom = self.bottom().min(other.bottom());
        (right > x && bottom > y).then(|| Rect {
            x,
            y,
            width: right - x,
            height: bottom - y,
        })
    }
}

/// A range of a field's text in UTF-16 offsets, `end` exclusive.
#[derive(Debug, Clone, Copy, PartialEq, Serialize)]
#[cfg_attr(any(target_os = "macos", windows), derive(serde::Deserialize))]
pub struct TextRange {
    pub start: usize,
    pub end: usize,
}

/// A piece of a field's text: `text` starts at UTF-16 offset `start`.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Segment {
    pub start: usize,
    pub text: String,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct FieldSnapshot {
    pub pid: i32,
    /// Identifies the field's window (hash of its AX element), so two
    /// documents of the same app keep separate checker state.
    pub window: u64,
    /// The rendered Docs view owns the offsets, even when two pages have the same text.
    #[cfg(any(target_os = "macos", windows))]
    #[serde(skip_serializing_if = "Option::is_none")]
    pub docs_view: Option<String>,
    pub role: String,
    pub secure: bool,
    pub own_process: bool,
    /// The part of the field that is actually visible on screen (clipped to
    /// its window and scroll view). The suggestion badge is anchored here.
    pub bounds: Rect,
    /// Bounds of the character at the insertion point, when the app exposes it.
    pub caret_bounds: Option<Rect>,
    /// Total length in UTF-16 code units.
    pub length: usize,
    /// The whole text, for fields small enough to send on every change.
    pub text: Option<String>,
    /// Caret position (UTF-16), when known.
    pub caret: Option<usize>,
    /// The selected range, when text is selected (not just a caret).
    pub selection: Option<TextRange>,
    /// The selected text, for selections up to `SELECTION_LIMIT` units.
    pub selected_text: Option<String>,
    /// The paragraph containing the caret.
    pub paragraph: Option<Segment>,
    /// The text shown on screen, when the app can tell. Checks follow it, so
    /// scrolling through a long document checks what comes into view.
    pub visible: Option<TextRange>,
    /// Large fields (no `text`): the whole paragraphs around `visible`.
    pub visible_text: Option<Segment>,
}

/// Longest selection (UTF-16 units) whose text is read for the rewrite card.
pub const SELECTION_LIMIT: usize = 20_000;

/// The app in front, for the menu-bar entries "Turn off Emendo in …".
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct AppStatus {
    pub bundle_id: String,
    pub name: String,
    pub excluded: bool,
    /// Seconds since the Unix epoch until which Emendo is off in this app.
    pub snoozed_until: Option<u64>,
}

/// The dot on the menu-bar icon: Emendo works in the app in front (green), or
/// something keeps it from working (red).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StatusDot {
    Green,
    Red,
}

#[cfg(any(target_os = "macos", windows))]
mod apps;
#[cfg(any(target_os = "macos", windows))]
pub use apps::{set_excluded_apps, snooze_app, unsnooze_app};
#[cfg(any(target_os = "macos", windows))]
mod text;

#[cfg(target_os = "macos")]
mod macos;
#[cfg(target_os = "macos")]
pub use macos::*;

/// Physical pixels per unit of a `Rect`, where windows must be placed in
/// pixels. macOS places them in points.
#[cfg(not(windows))]
pub fn pixels_per_unit() -> Option<f64> {
    None
}

#[cfg(windows)]
mod windows;
#[cfg(windows)]
pub use self::windows::*;

/// One suggestion of a selection, as `fixPlan` (rewrite.js) lists them:
/// `start..end` of the segment at `segment_start`, which reads
/// `segment_text` by then, becomes `replacement`.
#[derive(Debug, Clone, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Fix {
    pub segment_start: usize,
    pub segment_text: String,
    pub start: usize,
    pub end: usize,
    pub replacement: String,
}

/// The suggestions of a selection, one by one (Windows: `windows::replace_fixes`
/// writes them at once into Word and Outlook).
#[cfg(not(windows))]
pub fn replace_fixes(fixes: &[Fix]) -> Result<(), String> {
    #[cfg(target_os = "macos")]
    return macos::replace_fixes_for_view(fixes, None);
    #[cfg(not(target_os = "macos"))]
    fixes
        .iter()
        .try_for_each(|fix| replace_range(fix.segment_start, &fix.segment_text, fix.start, fix.end, &fix.replacement, false))
}

#[cfg(not(any(target_os = "macos", windows)))]
mod unsupported {
    use super::*;
    use tauri::AppHandle;

    pub fn accessibility_status() -> bool {
        false
    }
    pub fn request_accessibility_prompt() -> bool {
        false
    }
    pub fn preferred_languages() -> Vec<String> {
        std::env::var("LANG").into_iter().collect()
    }
    pub fn open_accessibility_settings() -> Result<(), String> {
        Err("Accessibility monitoring is not implemented for this platform yet".into())
    }
    pub fn start_monitor(
        _app: AppHandle,
        _on_geometry: impl Fn(&FieldSnapshot) + Send + 'static,
        _on_app: impl Fn(Option<AppStatus>) + Send + 'static,
    ) {
    }
    pub fn set_excluded_apps(_bundle_ids: Vec<String>) {}
    pub fn snooze_app(_bundle_id: &str, _seconds: u64) {}
    pub fn unsnooze_app(_bundle_id: &str) {}
    pub fn make_overlay_panel(_ns_window: *mut std::ffi::c_void) {}
    pub fn set_overlay_keyable(_ns_window: *mut std::ffi::c_void, _keyable: bool) {}
    pub fn set_window_shadow(_ns_window: *mut std::ffi::c_void) {}
    pub fn copy_text(_text: &str) -> Result<(), String> {
        Err("Copying is not implemented for this platform yet".into())
    }
    pub fn set_status_dot(_dot: Option<StatusDot>) {}
    pub fn tray_icon(_template: &[u8], _template_size: u32, _dot: Option<StatusDot>) -> Option<(Vec<u8>, u32)> {
        None
    }
    pub fn notify(_title: &str, _body: &str) {}
    pub fn set_start_at_login(_enabled: bool) -> Result<(), String> {
        Ok(())
    }
    pub fn resend_focused_field() {}
    pub fn overlay_panel_state(_ns_window: *mut std::ffi::c_void) -> String {
        String::new()
    }
    pub fn cursor_position() -> Option<(f64, f64)> {
        None
    }
    pub fn display_bounds(_rect: &Rect) -> Rect {
        Rect {
            x: 0.0,
            y: 0.0,
            width: 1920.0,
            height: 1080.0,
        }
    }
    pub fn replace_range(
        _segment_start: usize,
        _segment_text: &str,
        _start: usize,
        _end: usize,
        _replacement: &str,
        _whole: bool,
    ) -> Result<(), String> {
        Err("Text replacement is not implemented for this platform yet".into())
    }
    pub fn span_rects(_spans: &[(usize, usize, &str)], _clip: &Rect) -> Vec<Vec<Rect>> {
        Vec::new()
    }
    pub fn start_scroll_watch() {}
    pub fn set_click_target(_rect: Option<Rect>) {}
    pub fn take_handle_click() -> bool {
        false
    }
    pub fn raise_panel_level(_ns_window: *mut std::ffi::c_void) {}
    pub fn watch_app_activation(_on_activate: impl Fn(i32) + Send + Sync + 'static) {}
    pub fn accent_color() -> Option<(f64, f64, f64)> {
        None
    }
    pub fn watch_appearance(_on_change: impl Fn() + Send + Sync + 'static) {}
    pub fn target_pid() -> Option<i32> {
        None
    }
    pub fn millis_since_scroll_in(_area: &Rect, _except: Option<&Rect>) -> Option<u64> {
        None
    }
    pub fn probe_rect(_start: usize, _end: usize) -> Option<Rect> {
        None
    }
    pub fn modifiers_held() -> bool {
        false
    }
    pub fn frontmost_pid() -> Option<i32> {
        None
    }
    pub fn read_target_text() -> Result<String, String> {
        Err("Reading text is not implemented for this platform yet".into())
    }
}
#[cfg(not(any(target_os = "macos", windows)))]
pub use unsupported::*;
