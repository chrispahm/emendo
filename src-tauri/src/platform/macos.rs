use std::{
    ffi::c_void,
    process::Command,
    ptr,
    sync::{
        atomic::{AtomicBool, AtomicI32, Ordering},
        Mutex, MutexGuard, OnceLock, PoisonError,
    },
    thread,
    time::Duration,
};

use core_foundation::{
    array::CFArray,
    base::{CFRelease, CFRetain, CFType, CFTypeRef, TCFType},
    boolean::CFBoolean,
    dictionary::{CFDictionary, CFDictionaryRef},
    number::CFNumber,
    string::{CFString, CFStringGetCharacters, CFStringGetLength, CFStringRef},
    url::CFURL,
};
use objc2::{
    msg_send,
    runtime::{AnyClass, AnyObject, Bool, ClassBuilder, Sel},
    sel,
};
use tauri::{AppHandle, Emitter};

use crate::docs_bridge::{self, DocsDocument, DocsKey};
use crate::i18n::{t, tf};

use super::apps::{app_status, is_blocked};
use super::text::{
    login_label, nearest_occurrence, paragraph_around, utf16_slice, whole_paragraphs, FULL_TEXT_LIMIT, RELOCATE_WINDOW,
    VISIBLE_LIMIT, VISIBLE_MARGIN,
};
use super::{AppStatus, FieldSnapshot, Rect, Segment, StatusDot, TextRange, SELECTION_LIMIT};

type AXUIElementRef = *const c_void;
type AXValueRef = *const c_void;
type AXError = i32;
type AXValueType = u32;
type CGDirectDisplayID = u32;

const K_AX_ERROR_SUCCESS: AXError = 0;
const K_AX_VALUE_CGPOINT_TYPE: AXValueType = 1;
const K_AX_VALUE_CGSIZE_TYPE: AXValueType = 2;
const K_AX_VALUE_CGRECT_TYPE: AXValueType = 3;
const K_AX_VALUE_CF_RANGE_TYPE: AXValueType = 4;
const AX_SECURE_TEXT_FIELD_ROLE: &str = "AXSecureTextField";
/// Room left for the menu bar when clamping the overlay to a display. Core
/// Graphics reports full display bounds, not NSScreen's visibleFrame.
const MENU_BAR_HEIGHT: f64 = 40.0;

#[repr(C)]
#[derive(Clone, Copy, Default)]
struct CGPoint {
    x: f64,
    y: f64,
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
struct CGSize {
    width: f64,
    height: f64,
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
struct CGRect {
    origin: CGPoint,
    size: CGSize,
}

unsafe impl objc2::encode::Encode for CGPoint {
    const ENCODING: objc2::encode::Encoding =
        objc2::encode::Encoding::Struct("CGPoint", &[f64::ENCODING, f64::ENCODING]);
}

unsafe impl objc2::encode::Encode for CGSize {
    const ENCODING: objc2::encode::Encoding =
        objc2::encode::Encoding::Struct("CGSize", &[f64::ENCODING, f64::ENCODING]);
}

unsafe impl objc2::encode::Encode for CGRect {
    const ENCODING: objc2::encode::Encoding =
        objc2::encode::Encoding::Struct("CGRect", &[CGPoint::ENCODING, CGSize::ENCODING]);
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
struct CFRange {
    location: isize,
    length: isize,
}

#[link(name = "ApplicationServices", kind = "framework")]
extern "C" {
    fn AXIsProcessTrusted() -> bool;
    fn AXIsProcessTrustedWithOptions(options: CFDictionaryRef) -> bool;
    fn AXUIElementCreateSystemWide() -> AXUIElementRef;
    fn AXUIElementCreateApplication(pid: i32) -> AXUIElementRef;
    fn AXUIElementGetPid(element: AXUIElementRef, pid: *mut i32) -> AXError;
    fn AXUIElementCopyParameterizedAttributeValue(
        element: AXUIElementRef,
        attribute: CFStringRef,
        parameter: CFTypeRef,
        value: *mut CFTypeRef,
    ) -> AXError;
    fn AXUIElementCopyAttributeValue(
        element: AXUIElementRef,
        attribute: CFStringRef,
        value: *mut CFTypeRef,
    ) -> AXError;
    fn AXUIElementSetAttributeValue(
        element: AXUIElementRef,
        attribute: CFStringRef,
        value: CFTypeRef,
    ) -> AXError;
    fn AXValueGetValue(value: AXValueRef, type_: AXValueType, value_ptr: *mut c_void) -> bool;
    fn AXValueCreate(type_: AXValueType, value_ptr: *const c_void) -> AXValueRef;
    fn AXValueGetTypeID() -> core_foundation::base::CFTypeID;
    fn AXUIElementIsAttributeSettable(
        element: AXUIElementRef,
        attribute: CFStringRef,
        settable: *mut u8,
    ) -> AXError;
    fn AXTextMarkerRangeCopyStartMarker(range: CFTypeRef) -> CFTypeRef;
    fn AXUIElementPerformAction(element: AXUIElementRef, action: CFStringRef) -> AXError;
}

#[link(name = "CoreFoundation", kind = "framework")]
extern "C" {
    fn CFEqual(a: CFTypeRef, b: CFTypeRef) -> u8;
    fn CFHash(value: CFTypeRef) -> usize;
    fn CFGetTypeID(value: CFTypeRef) -> core_foundation::base::CFTypeID;
    fn CFLocaleCopyPreferredLanguages() -> CFTypeRef;
}

#[link(name = "CoreGraphics", kind = "framework")]
extern "C" {
    fn CGGetDisplaysWithPoint(
        point: CGPoint,
        max_displays: u32,
        displays: *mut CGDirectDisplayID,
        matching_display_count: *mut u32,
    ) -> i32;
    fn CGMainDisplayID() -> CGDirectDisplayID;
    fn CGDisplayBounds(display: CGDirectDisplayID) -> CGRect;
    fn CGEventCreate(source: CFTypeRef) -> CFTypeRef;
    fn CGEventGetLocation(event: CFTypeRef) -> CGPoint;
    fn CGEventCreateKeyboardEvent(source: CFTypeRef, keycode: u16, key_down: bool) -> CFTypeRef;
    fn CGEventKeyboardSetUnicodeString(event: CFTypeRef, length: usize, string: *const u16);
    fn CGEventPostToPid(pid: i32, event: CFTypeRef);
    fn CGEventSetFlags(event: CFTypeRef, flags: u64);
    fn CGEventTapCreate(
        tap: u32,
        place: u32,
        options: u32,
        events_of_interest: u64,
        callback: extern "C" fn(*const c_void, u32, CFTypeRef, *mut c_void) -> CFTypeRef,
        user_info: *mut c_void,
    ) -> CFTypeRef;
    fn CGEventTapEnable(tap: CFTypeRef, enable: bool);
    fn CGEventSourceFlagsState(state_id: i32) -> u64;
}

#[link(name = "CoreFoundation", kind = "framework")]
extern "C" {
    fn CFMachPortCreateRunLoopSource(allocator: CFTypeRef, port: CFTypeRef, order: isize) -> CFTypeRef;
    fn CFRunLoopGetCurrent() -> CFTypeRef;
    fn CFRunLoopAddSource(run_loop: CFTypeRef, source: CFTypeRef, mode: CFStringRef);
    fn CFRunLoopRun();
    static kCFRunLoopCommonModes: CFStringRef;
}

const NS_WINDOW_STYLE_MASK_NONACTIVATING_PANEL: usize = 1 << 7;
const NS_WINDOW_COLLECTION_BEHAVIOR_CAN_JOIN_ALL_SPACES: usize = 1 << 0;
const NS_WINDOW_COLLECTION_BEHAVIOR_FULL_SCREEN_AUXILIARY: usize = 1 << 8;

/// Whether the overlay panel may become key window: only while the rewrite
/// card's instruction field is being typed into.
static OVERLAY_KEYABLE: AtomicBool = AtomicBool::new(false);

/// NSPanel subclass for the overlay that never becomes main window, and key
/// window only while `OVERLAY_KEYABLE` is set.
fn overlay_panel_class() -> &'static AnyClass {
    static CLASS: OnceLock<&'static AnyClass> = OnceLock::new();
    CLASS.get_or_init(|| {
        extern "C-unwind" fn no(_this: &AnyObject, _sel: Sel) -> Bool {
            Bool::NO
        }
        extern "C-unwind" fn keyable(_this: &AnyObject, _sel: Sel) -> Bool {
            Bool::new(OVERLAY_KEYABLE.load(Ordering::Relaxed))
        }
        let superclass = AnyClass::get(c"NSPanel").expect("NSPanel is part of AppKit");
        let mut builder = ClassBuilder::new(c"EmendoOverlayPanel", superclass)
            .expect("overlay panel class is registered once");
        unsafe {
            builder.add_method(sel!(canBecomeKeyWindow), keyable as extern "C-unwind" fn(_, _) -> _);
            builder.add_method(sel!(canBecomeMainWindow), no as extern "C-unwind" fn(_, _) -> _);
        }
        builder.register()
    })
}

/// Turns the overlay's NSWindow into a non-activating NSPanel, so clicking a
/// suggestion neither activates Emendo (which would raise the settings
/// window) nor takes keyboard focus from the field the user is typing in.
///
/// tao's `TaoWindow` class only overrides methods and declares no instance
/// variables, so swapping the object's class to an NSPanel subclass is safe
/// (the same technique the tauri-nspanel plugin uses). Must run on the main
/// thread.
pub fn make_overlay_panel(ns_window: *mut c_void) {
    let window = ns_window.cast::<AnyObject>();
    if window.is_null() {
        return;
    }
    unsafe {
        objc2::ffi::object_setClass(window, overlay_panel_class());
        let window = &*window;
        let style_mask: usize = msg_send![window, styleMask];
        let _: () = msg_send![
            window,
            setStyleMask: style_mask | NS_WINDOW_STYLE_MASK_NONACTIVATING_PANEL
        ];
        // Setting the style bit after the window exists does not reach the
        // window server, so clicks would still activate Emendo. This
        // private AppKit call sets the window server's prevents-activation
        // tag directly; skip it if a future macOS drops the method.
        let prevents_activation = sel!(_setPreventsActivation:);
        let responds: bool = msg_send![window, respondsToSelector: prevents_activation];
        if responds {
            let _: () = msg_send![window, _setPreventsActivation: true];
        }
        // NSPanel hides itself whenever its app deactivates by default, and
        // Emendo is (by design) never the active app while it is shown.
        let _: () = msg_send![window, setHidesOnDeactivate: false];
        // No setFloatingPanel: it would lower the level that `alwaysOnTop`
        // already set.
        let behavior: usize = msg_send![window, collectionBehavior];
        let _: () = msg_send![
            window,
            setCollectionBehavior: behavior
                | NS_WINDOW_COLLECTION_BEHAVIOR_CAN_JOIN_ALL_SPACES
                | NS_WINDOW_COLLECTION_BEHAVIOR_FULL_SCREEN_AUXILIARY
        ];
    }
    log!("[emendo] overlay converted to non-activating panel");
}

/// Gives a borderless, transparent window the system's shadow, recomputed for
/// its current size and shape (the material's rounded corners). Must run on
/// the main thread.
pub fn set_window_shadow(ns_window: *mut c_void) {
    let Some(window) = (unsafe { ns_window.cast::<AnyObject>().as_ref() }) else { return };
    unsafe {
        let _: () = msg_send![window, setHasShadow: true];
        let _: () = msg_send![window, invalidateShadow];
    }
}

/// Lets the overlay panel take keyboard input (and makes it key) or gives it
/// up again. Being non-activating, the panel takes the keyboard without
/// activating Emendo: the user's app stays in front and keeps its selection.
/// Must run on the main thread.
pub fn set_overlay_keyable(ns_window: *mut c_void, keyable: bool) {
    let window = ns_window.cast::<AnyObject>();
    if window.is_null() {
        return;
    }
    OVERLAY_KEYABLE.store(keyable, Ordering::Relaxed);
    unsafe {
        let window = &*window;
        if keyable {
            let _: () = msg_send![window, makeKeyWindow];
        } else {
            let is_key: bool = msg_send![window, isKeyWindow];
            if is_key {
                let _: () = msg_send![window, resignKeyWindow];
            }
        }
    }
    log!("[emendo] overlay-keyable {keyable}");
}

/// Puts `text` on the general pasteboard.
pub fn copy_text(text: &str) -> Result<(), String> {
    use std::io::Write;
    let mut child = Command::new("/usr/bin/pbcopy")
        .stdin(std::process::Stdio::piped())
        .spawn()
        .map_err(|e| e.to_string())?;
    child
        .stdin
        .take()
        .ok_or("pbcopy has no input")?
        .write_all(text.as_bytes())
        .map_err(|e| e.to_string())?;
    child.wait().map_err(|e| e.to_string())?;
    Ok(())
}

/// Puts a panel one level above the other `alwaysOnTop` windows, so the
/// suggestion card stays above the underline panel, which is shown (and so
/// ordered to the front) after it. Must run on the main thread.
pub fn raise_panel_level(ns_window: *mut c_void) {
    let window = ns_window.cast::<AnyObject>();
    if window.is_null() {
        return;
    }
    unsafe {
        let window = &*window;
        let level: isize = msg_send![window, level];
        let _: () = msg_send![window, setLevel: level + 1];
    }
}

/// Debug helper: whether the overlay still has the non-activating style.
pub fn overlay_panel_state(ns_window: *mut c_void) -> String {
    let window = ns_window.cast::<AnyObject>();
    if window.is_null() {
        return "no window".into();
    }
    unsafe {
        let window = &*window;
        let style_mask: usize = msg_send![window, styleMask];
        let class_name = window.class().name().to_string_lossy().into_owned();
        format!(
            "class={class_name} nonactivating={}",
            style_mask & NS_WINDOW_STYLE_MASK_NONACTIVATING_PANEL != 0
        )
    }
}

/// Side of the status dot on the menu-bar icon, in points.
const STATUS_DOT_SIZE: f64 = 6.0;
/// Half the side of the menu-bar icon (18 pt, see assets/tray-icon.png).
const STATUS_ICON_HALF: f64 = 9.0;
const NS_BOX_CUSTOM: usize = 4;
const NS_NO_TITLE: usize = 0;
/// NSViewMinXMargin | NSViewMaxXMargin | NSViewMinYMargin | NSViewMaxYMargin.
const NS_VIEW_FLEXIBLE_MARGINS: usize = 1 | 4 | 8 | 32;

/// The dot on the menu-bar icon (an NSBox in the status item's button).
static STATUS_DOT_VIEW: Mutex<usize> = Mutex::new(0);

/// The status item's button. Tauri does not expose the NSStatusItem, but its
/// button lives in an `NSStatusBarWindow` of this app, and Emendo has just
/// one status item.
unsafe fn status_bar_button() -> Option<&'static AnyObject> {
    unsafe fn find(view: &AnyObject, button_class: &AnyClass) -> Option<&'static AnyObject> {
        let is_button: bool = msg_send![view, isKindOfClass: button_class];
        if is_button {
            return Some(&*(view as *const AnyObject));
        }
        let subviews: *mut AnyObject = msg_send![view, subviews];
        let subviews = subviews.as_ref()?;
        let count: usize = msg_send![subviews, count];
        (0..count).find_map(|index| {
            let child: *mut AnyObject = msg_send![subviews, objectAtIndex: index];
            child.as_ref().and_then(|child| find(child, button_class))
        })
    }
    let button_class = AnyClass::get(c"NSStatusBarButton")?;
    let app: *mut AnyObject = msg_send![AnyClass::get(c"NSApplication")?, sharedApplication];
    let windows: *mut AnyObject = msg_send![app.as_ref()?, windows];
    let windows = windows.as_ref()?;
    let count: usize = msg_send![windows, count];
    (0..count).find_map(|index| {
        let window: *mut AnyObject = msg_send![windows, objectAtIndex: index];
        let window = window.as_ref()?;
        if !window.class().name().to_string_lossy().contains("StatusBarWindow") {
            return None;
        }
        let content: *mut AnyObject = msg_send![window, contentView];
        find(content.as_ref()?, button_class)
    })
}

/// The dot view, created in the top-right corner of the icon on first use.
unsafe fn status_dot_view() -> Option<&'static AnyObject> {
    let mut stored = STATUS_DOT_VIEW.lock().unwrap_or_else(PoisonError::into_inner);
    if let Some(view) = (*stored as *const AnyObject).as_ref() {
        return Some(view);
    }
    let button = status_bar_button()?;
    let bounds: CGRect = msg_send![button, bounds];
    let flipped: bool = msg_send![button, isFlipped];
    let mid_x = bounds.origin.x + bounds.size.width / 2.0;
    let mid_y = bounds.origin.y + bounds.size.height / 2.0;
    // The icon's top edge, minus a hair so the dot does not touch the bar.
    let top = if flipped {
        mid_y - STATUS_ICON_HALF + 1.0
    } else {
        mid_y + STATUS_ICON_HALF - 1.0 - STATUS_DOT_SIZE
    };
    let frame = CGRect {
        origin: CGPoint {
            x: mid_x + STATUS_ICON_HALF - STATUS_DOT_SIZE,
            y: top,
        },
        size: CGSize {
            width: STATUS_DOT_SIZE,
            height: STATUS_DOT_SIZE,
        },
    };
    let view: *mut AnyObject = msg_send![AnyClass::get(c"NSBox")?, alloc];
    let view: *mut AnyObject = msg_send![view, initWithFrame: frame];
    let view = view.as_ref()?;
    let _: () = msg_send![view, setBoxType: NS_BOX_CUSTOM];
    let _: () = msg_send![view, setTitlePosition: NS_NO_TITLE];
    let _: () = msg_send![view, setBorderWidth: 0.0f64];
    let _: () = msg_send![view, setCornerRadius: STATUS_DOT_SIZE / 2.0];
    let _: () = msg_send![view, setAutoresizingMask: NS_VIEW_FLEXIBLE_MARGINS];
    let _: () = msg_send![view, setHidden: true];
    let _: () = msg_send![button, addSubview: view];
    // Kept for the app's lifetime (the +1 from alloc is never released).
    *stored = view as *const AnyObject as usize;
    Some(view)
}

/// Starts the running app at login through a LaunchAgent in the user's
/// library, or no longer (untested: written on Windows).
pub fn set_start_at_login(enabled: bool) -> Result<(), String> {
    let home = std::env::var_os("HOME").ok_or("HOME is not set")?;
    let agent = std::path::Path::new(&home).join("Library/LaunchAgents/org.emendo.app.plist");
    if !enabled {
        return match std::fs::remove_file(&agent) {
            Err(error) if error.kind() != std::io::ErrorKind::NotFound => Err(error.to_string()),
            _ => Ok(()),
        };
    }
    let exe = std::env::current_exe().map_err(|error| error.to_string())?;
    let escaped = exe.display().to_string().replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;");
    let plist = format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n\
         <!DOCTYPE plist PUBLIC \"-//Apple//DTD PLIST 1.0//EN\" \"http://www.apple.com/DTDs/PropertyList-1.0.dtd\">\n\
         <plist version=\"1.0\">\n<dict>\n\
         \t<key>Label</key>\n\t<string>org.emendo.app</string>\n\
         \t<key>ProgramArguments</key>\n\t<array>\n\t\t<string>{escaped}</string>\n\t</array>\n\
         \t<key>RunAtLoad</key>\n\t<true/>\n\
         \t<key>ProcessType</key>\n\t<string>Interactive</string>\n\
         </dict>\n</plist>\n"
    );
    if let Some(dir) = agent.parent() {
        std::fs::create_dir_all(dir).map_err(|error| error.to_string())?;
    }
    std::fs::write(&agent, plist).map_err(|error| error.to_string())
}

/// The menu bar tints the template icon itself, and the dot is a view over
/// it (`set_status_dot`).
pub fn tray_icon(_template: &[u8], _template_size: u32, _dot: Option<StatusDot>) -> Option<(Vec<u8>, u32)> {
    None
}

/// A notification in the notification centre. Through AppleScript: the
/// UserNotifications framework needs a signed app bundle and a permission
/// prompt, `display notification` neither (it shows as Script Editor's).
pub fn notify(title: &str, body: &str) {
    let (title, body) = (title.to_string(), body.to_string());
    std::thread::spawn(move || {
        let status = std::process::Command::new("/usr/bin/osascript")
            .args(["-e", "on run argv", "-e", "display notification (item 2 of argv) with title (item 1 of argv)", "-e", "end run"])
            .args([&title, &body])
            .status();
        if !status.as_ref().is_ok_and(|status| status.success()) {
            // Exit code or a local OS error; never the notification text.
            let detail = match &status {
                Ok(exit) => format!("exit-code={}", exit.code().map_or_else(|| "?".into(), |code| code.to_string())),
                Err(error) => crate::telemetry::scrub::short_error(error),
            };
            log!("[emendo] notify failed status={detail}");
            crate::telemetry::error("adapter", crate::telemetry::class::OTHER, &[("site", serde_json::json!("notify-failed"))]);
        }
    });
}

/// Shows a green or red dot on the menu-bar icon, or none. The icon itself
/// stays a template image that macOS tints for light and dark menu bars;
/// only the dot is coloured. Must run on the main thread.
pub fn set_status_dot(dot: Option<StatusDot>) {
    unsafe {
        let Some(view) = status_dot_view() else {
            log!("[emendo] status dot: menu-bar button not found");
            return;
        };
        let Some(dot) = dot else {
            let _: () = msg_send![view, setHidden: true];
            return;
        };
        let Some(colors) = AnyClass::get(c"NSColor") else { return };
        let color: *mut AnyObject = match dot {
            StatusDot::Green => msg_send![colors, systemGreenColor],
            StatusDot::Red => msg_send![colors, systemRedColor],
        };
        let _: () = msg_send![view, setFillColor: color];
        let _: () = msg_send![view, setHidden: false];
    }
}

static ON_ACTIVATE: OnceLock<Box<dyn Fn(i32) + Send + Sync>> = OnceLock::new();

/// Calls `on_activate(pid)` on the main thread whenever an app becomes the
/// active one. macOS posts this as the switch begins, before the app's
/// windows are drawn in front, so marks over the previous app can go before
/// the user sees them linger. Must be called on the main thread (the
/// notification arrives on its run loop).
pub fn watch_app_activation(on_activate: impl Fn(i32) + Send + Sync + 'static) {
    if ON_ACTIVATE.set(Box::new(on_activate)).is_err() {
        return;
    }
    extern "C-unwind" fn activated(_this: &AnyObject, _sel: Sel, notification: *mut AnyObject) {
        let pid = objc2::rc::autoreleasepool(|_| unsafe {
            let key = CFString::from_static_string("NSWorkspaceApplicationKey");
            let info: *mut AnyObject = msg_send![notification.as_ref()?, userInfo];
            let app: *mut AnyObject =
                msg_send![info.as_ref()?, objectForKey: key.as_concrete_TypeRef().cast::<AnyObject>()];
            let pid: i32 = msg_send![app.as_ref()?, processIdentifier];
            Some(pid)
        });
        if let (Some(pid), Some(on_activate)) = (pid, ON_ACTIVATE.get()) {
            on_activate(pid);
        }
    }
    let Some(superclass) = AnyClass::get(c"NSObject") else { return };
    let Some(mut builder) = ClassBuilder::new(c"EmendoActivationObserver", superclass) else {
        return;
    };
    unsafe {
        builder.add_method(sel!(activated:), activated as extern "C-unwind" fn(_, _, _));
    }
    let class = builder.register();
    objc2::rc::autoreleasepool(|_| unsafe {
        // Never released: it observes for the lifetime of the app.
        let observer: *mut AnyObject = msg_send![class, new];
        let Some(workspace) = AnyClass::get(c"NSWorkspace") else { return };
        let workspace: *mut AnyObject = msg_send![workspace, sharedWorkspace];
        let Some(workspace) = workspace.as_ref() else { return };
        let center: *mut AnyObject = msg_send![workspace, notificationCenter];
        let Some(center) = center.as_ref() else { return };
        let name = CFString::from_static_string("NSWorkspaceDidActivateApplicationNotification");
        let _: () = msg_send![
            center,
            addObserver: observer,
            selector: sel!(activated:),
            name: name.as_concrete_TypeRef().cast::<AnyObject>(),
            object: ptr::null::<AnyObject>()
        ];
    });
    log!("[emendo] app-activation watch started");
}

/// The system accent colour as sRGB components, or `None` if AppKit cannot
/// convert it. Must run on the main thread.
pub fn accent_color() -> Option<(f64, f64, f64)> {
    objc2::rc::autoreleasepool(|_| unsafe {
        let accent: *mut AnyObject = msg_send![AnyClass::get(c"NSColor")?, controlAccentColor];
        let srgb: *mut AnyObject = msg_send![AnyClass::get(c"NSColorSpace")?, sRGBColorSpace];
        let rgb: *mut AnyObject = msg_send![accent.as_ref()?, colorUsingColorSpace: srgb];
        let rgb = rgb.as_ref()?;
        let red: f64 = msg_send![rgb, redComponent];
        let green: f64 = msg_send![rgb, greenComponent];
        let blue: f64 = msg_send![rgb, blueComponent];
        Some((red, green, blue))
    })
}

static ON_APPEARANCE: OnceLock<Box<dyn Fn() + Send + Sync>> = OnceLock::new();

/// Calls `on_change` on the main thread whenever the system colours change,
/// which includes the accent colour picked in System Settings. Must be
/// called on the main thread.
pub fn watch_appearance(on_change: impl Fn() + Send + Sync + 'static) {
    if ON_APPEARANCE.set(Box::new(on_change)).is_err() {
        return;
    }
    extern "C-unwind" fn changed(_this: &AnyObject, _sel: Sel, _notification: *mut AnyObject) {
        if let Some(on_change) = ON_APPEARANCE.get() {
            on_change();
        }
    }
    let Some(superclass) = AnyClass::get(c"NSObject") else { return };
    let Some(mut builder) = ClassBuilder::new(c"EmendoAppearanceObserver", superclass) else {
        return;
    };
    unsafe {
        builder.add_method(sel!(changed:), changed as extern "C-unwind" fn(_, _, _));
    }
    let class = builder.register();
    objc2::rc::autoreleasepool(|_| unsafe {
        // Never released: it observes for the lifetime of the app.
        let observer: *mut AnyObject = msg_send![class, new];
        let Some(centers) = AnyClass::get(c"NSNotificationCenter") else { return };
        let center: *mut AnyObject = msg_send![centers, defaultCenter];
        let Some(center) = center.as_ref() else { return };
        let name = CFString::from_static_string("NSSystemColorsDidChangeNotification");
        let _: () = msg_send![
            center,
            addObserver: observer,
            selector: sel!(changed:),
            name: name.as_concrete_TypeRef().cast::<AnyObject>(),
            object: ptr::null::<AnyObject>()
        ];
    });
    log!("[emendo] appearance watch started");
}

/// Owned (retained) AXUIElement reference, released on drop.
struct AxElement(AXUIElementRef);

// AXUIElement references are CFTypes and may be used from any thread.
unsafe impl Send for AxElement {}

impl Drop for AxElement {
    fn drop(&mut self) {
        unsafe { CFRelease(self.0) }
    }
}

impl AxElement {
    fn pid(&self) -> Option<i32> {
        let mut pid = 0;
        (unsafe { AXUIElementGetPid(self.0, &mut pid) } == K_AX_ERROR_SUCCESS).then_some(pid)
    }

    /// A string attribute. Other value types (an AXValue of a slider is a
    /// number) yield None: treating them as CFString raises an Objective-C
    /// exception, which aborts the whole app.
    fn string(&self, attribute: &'static str) -> Option<String> {
        self.value(attribute)?
            .downcast::<CFString>()
            .map(|text| lossy_string(&text))
    }

    fn rect(&self) -> Option<Rect> {
        element_rect(self.0)
    }

    fn child(&self, attribute: &'static str) -> Option<AxElement> {
        attr(self.0, attribute).map(AxElement)
    }

    fn is_settable(&self, attribute: &'static str) -> bool {
        let attribute = CFString::from_static_string(attribute);
        let mut settable = 0u8;
        unsafe {
            AXUIElementIsAttributeSettable(self.0, attribute.as_concrete_TypeRef(), &mut settable)
                == K_AX_ERROR_SUCCESS
                && settable != 0
        }
    }

    fn has(&self, attribute: &'static str) -> bool {
        attr(self.0, attribute)
            .map(|value| unsafe { CFRelease(value) })
            .is_some()
    }

    fn value(&self, attribute: &'static str) -> Option<CFType> {
        attr(self.0, attribute).map(|value| unsafe { CFType::wrap_under_create_rule(value) })
    }

    fn param(&self, attribute: &'static str, parameter: CFTypeRef) -> Option<CFType> {
        let attribute = CFString::from_static_string(attribute);
        let mut value: CFTypeRef = ptr::null();
        let error = unsafe {
            AXUIElementCopyParameterizedAttributeValue(
                self.0,
                attribute.as_concrete_TypeRef(),
                parameter,
                &mut value,
            )
        };
        (error == K_AX_ERROR_SUCCESS && !value.is_null())
            .then(|| unsafe { CFType::wrap_under_create_rule(value) })
    }

    fn is_same(&self, other: &AxElement) -> bool {
        unsafe { CFEqual(self.0, other.0) != 0 }
    }

    fn set(&self, attribute: &'static str, value: CFTypeRef) -> AXError {
        let attribute = CFString::from_static_string(attribute);
        unsafe { AXUIElementSetAttributeValue(self.0, attribute.as_concrete_TypeRef(), value) }
    }
}

/// The last focused text element in another app. Clicking the overlay can
/// activate Emendo and move system focus away, so replacements target
/// this element instead of whatever is focused at click time.
static TARGET: Mutex<Option<AxElement>> = Mutex::new(None);

/// The remembered element. A panic while the lock was held must not take the
/// field monitor down with it, so a poisoned lock is used as it is.
fn target() -> MutexGuard<'static, Option<AxElement>> {
    TARGET.lock().unwrap_or_else(PoisonError::into_inner)
}

// Docs ranges belong to the annotated page, so AX text editing must never
// fall back to the hidden input or to a previously focused AX text field.
struct DocsTarget {
    key: DocsKey,
    web_area: AxElement,
}

impl DocsTarget {
    fn current(&self) -> Option<(DocsDocument, Rect)> {
        let doc = docs_bridge::focused_document().filter(|doc| doc.key == self.key)?;
        Some((doc, self.web_area.rect()?))
    }
}

static DOCS_TARGET: Mutex<Option<DocsTarget>> = Mutex::new(None);

fn docs_target() -> MutexGuard<'static, Option<DocsTarget>> {
    DOCS_TARGET.lock().unwrap_or_else(PoisonError::into_inner)
}

pub(crate) fn replace_fixes_for_view(fixes: &[super::Fix], view: Option<&str>) -> Result<(), String> {
    let key = docs_target().as_ref().map(|target| target.key.clone());
    docs_bridge::check_view(key.is_some(), view)?;
    if let Some(key) = &key {
        return docs_bridge::replace_fixes_for_view(key, fixes, view);
    }
    fixes.iter().try_for_each(|fix| {
        replace_range_for_view(fix.segment_start, &fix.segment_text, fix.start, fix.end, &fix.replacement, false, Some(""))
    })
}

fn is_firefox(bundle: &str) -> bool {
    matches!(bundle, "org.mozilla.firefox" | "org.mozilla.firefoxdeveloperedition" | "org.mozilla.nightly")
}

fn docs_snapshot(
    element: &AxElement,
    front_pid: Option<i32>,
    doc: DocsDocument,
    bundle: &str,
) -> Option<(FieldSnapshot, DocsTarget, (u64, [i64; 4]))> {
    let pid = element.pid()?;
    if front_pid != Some(pid) {
        return None;
    }
    let firefox = is_firefox(bundle);
    if !firefox && !matches!(
        bundle,
        "com.google.Chrome" | "com.google.Chrome.beta" | "com.google.Chrome.canary"
            | "org.chromium.Chromium" | "com.microsoft.edgemac" | "com.brave.Browser"
    ) {
        return None;
    }

    // Both browsers expose the iframe and the page as web areas. Firefox
    // can also report the web area itself while the iframe takes focus.
    let mut web_area = (firefox && element.string("AXRole").as_deref() == Some("AXWebArea"))
        .then(|| AxElement(unsafe { CFRetain(element.0) }));
    let mut ancestor = element.child("AXParent");
    while let Some(current) = ancestor {
        let role = current.string("AXRole");
        if role.as_deref() == Some("AXWindow") {
            break;
        }
        ancestor = current.child("AXParent").filter(|parent| !parent.is_same(&current));
        if role.as_deref() == Some("AXWebArea") {
            web_area = Some(current);
        }
    }
    let web_area = web_area?;
    let url = web_area.string("AXURL").or_else(|| {
        web_area.value("AXURL")?.downcast::<CFURL>().map(|url| url.get_string().to_string())
    });
    // Blur and the AX focus change come through different channels.
    if !docs_bridge::matches_url(url.as_deref(), &doc.key.doc) {
        return None;
    }
    let web = web_area.rect()?;
    let mut field = docs_bridge::snapshot(&doc, &web, pid);
    if let Some(offset) = field.selection.map(|range| range.start).or(field.caret) {
        field.paragraph = field.text.as_deref().map(|text| paragraph_around(text, 0, offset));
    }
    Some((field, DocsTarget { key: doc.key, web_area }, (doc.layout_version, rounded(&web))))
}

/// Process of the remembered element, readable without waiting for the
/// `TARGET` lock (held during slow AX calls into a busy app).
static TARGET_PID: AtomicI32 = AtomicI32::new(0);

/// Process id of the app whose field is remembered.
pub fn target_pid() -> Option<i32> {
    Some(TARGET_PID.load(Ordering::Relaxed)).filter(|pid| *pid != 0)
}

/// Set by `resend_focused_field` to make the monitor emit the current field
/// again, e.g. after the frontend (re)loaded and lost its state.
static RESEND: AtomicBool = AtomicBool::new(false);

fn ns_string(value: *mut AnyObject) -> Option<String> {
    let value = unsafe { value.as_ref()? };
    let utf8: *const std::ffi::c_char = unsafe { msg_send![value, UTF8String] };
    (!utf8.is_null()).then(|| unsafe { std::ffi::CStr::from_ptr(utf8) }.to_string_lossy().into_owned())
}

/// Bundle id and display name of a running app.
fn app_info(pid: i32) -> Option<(String, String)> {
    objc2::rc::autoreleasepool(|_| unsafe {
        let class = AnyClass::get(c"NSRunningApplication")?;
        let app: *mut AnyObject = msg_send![class, runningApplicationWithProcessIdentifier: pid];
        let app = app.as_ref()?;
        let bundle: *mut AnyObject = msg_send![app, bundleIdentifier];
        let name: *mut AnyObject = msg_send![app, localizedName];
        let bundle = ns_string(bundle)?;
        Some((bundle.clone(), ns_string(name).unwrap_or(bundle)))
    })
}

/// Whether Emendo is off in the app with `pid` (excluded or snoozed). Text of
/// such apps is never read.
fn app_blocked(pid: i32) -> bool {
    app_info(pid).is_some_and(|(bundle, name)| is_blocked(&bundle, &name))
}

/// Windows (pid, window hash) already searched for lazily built documents.
static WOKEN: Mutex<Vec<(i32, usize)>> = Mutex::new(Vec::new());

/// Apps already asked to expose their web content to accessibility clients.
static EXPOSED: Mutex<Vec<i32>> = Mutex::new(Vec::new());

pub fn resend_focused_field() {
    RESEND.store(true, Ordering::Relaxed);
}

fn attr(element: AXUIElementRef, attribute: &'static str) -> Option<CFTypeRef> {
    let attribute = CFString::from_static_string(attribute);
    unsafe {
        let mut value: CFTypeRef = ptr::null();
        if AXUIElementCopyAttributeValue(element, attribute.as_concrete_TypeRef(), &mut value)
            == K_AX_ERROR_SUCCESS
            && !value.is_null()
        {
            Some(value)
        } else {
            None
        }
    }
}

fn ax_value<T: Default>(value: CFTypeRef, kind: AXValueType) -> Option<T> {
    // Apps may answer geometry attributes with other types; only read AXValues.
    if unsafe { CFGetTypeID(value) != AXValueGetTypeID() } {
        return None;
    }
    let mut result = T::default();
    unsafe { AXValueGetValue(value as AXValueRef, kind, (&mut result as *mut T).cast()) }
        .then_some(result)
}

fn ax_value_attribute<T: Default>(
    element: AXUIElementRef,
    attribute: &'static str,
    kind: AXValueType,
) -> Option<T> {
    let value = attr(element, attribute)?;
    let result = ax_value(value, kind);
    unsafe { CFRelease(value) };
    result
}

fn element_rect(element: AXUIElementRef) -> Option<Rect> {
    let origin: CGPoint = ax_value_attribute(element, "AXPosition", K_AX_VALUE_CGPOINT_TYPE)?;
    let size: CGSize = ax_value_attribute(element, "AXSize", K_AX_VALUE_CGSIZE_TYPE)?;
    (size.width > 0.0 && size.height > 0.0).then_some(Rect {
        x: origin.x,
        y: origin.y,
        width: size.width,
        height: size.height,
    })
}

fn bounds_for_range(element: AXUIElementRef, range: CFRange) -> Option<Rect> {
    let parameter = unsafe {
        AXValueCreate(
            K_AX_VALUE_CF_RANGE_TYPE,
            (&range as *const CFRange).cast(),
        )
    };
    if parameter.is_null() {
        return None;
    }
    let attribute = CFString::from_static_string("AXBoundsForRange");
    let mut value: CFTypeRef = ptr::null();
    let error = unsafe {
        let error = AXUIElementCopyParameterizedAttributeValue(
            element,
            attribute.as_concrete_TypeRef(),
            parameter as CFTypeRef,
            &mut value,
        );
        CFRelease(parameter as CFTypeRef);
        error
    };
    if error != K_AX_ERROR_SUCCESS || value.is_null() {
        return None;
    }
    let bounds: Option<CGRect> = ax_value(value, K_AX_VALUE_CGRECT_TYPE);
    unsafe { CFRelease(value) };
    bounds
        .filter(|bounds| bounds.size.width > 0.0 && bounds.size.height > 0.0)
        .map(|bounds| Rect {
            x: bounds.origin.x,
            y: bounds.origin.y,
            width: bounds.size.width,
            height: bounds.size.height,
        })
}

fn is_caret_sized(bounds: Rect) -> bool {
    bounds.width <= 500.0 && bounds.height <= 100.0
}

fn caret_bounds(element: AXUIElementRef) -> Option<Rect> {
    let selected: CFRange =
        ax_value_attribute(element, "AXSelectedTextRange", K_AX_VALUE_CF_RANGE_TYPE)?;
    let mut candidates = Vec::with_capacity(3);
    candidates.push(selected);

    // Several native editors report a valid zero-length selection but do not
    // return useful bounds for that range. A one-character range adjacent to
    // the insertion point gives us the line's actual screen rectangle.
    if selected.length == 0 {
        if selected.location > 0 {
            candidates.push(CFRange {
                location: selected.location - 1,
                length: 1,
            });
        }
        candidates.push(CFRange {
            location: selected.location,
            length: 1,
        });
    }

    candidates
        .into_iter()
        .filter_map(|range| bounds_for_range(element, range))
        .find(|bounds| is_caret_sized(*bounds))
}

/// Text views often report their full content height (e.g. TextEdit's
/// AXTextArea grows with the document, Word's spans every page), so clip the
/// element to its nearest enclosing scroll view and its window to get the
/// part the user can actually see.
fn visible_rect(element: &AxElement, rect: Rect) -> Rect {
    let mut visible = rect;
    let mut ancestor = element.child("AXParent");
    for _ in 0..8 {
        let Some(current) = ancestor else { break };
        if current.string("AXRole").as_deref() == Some("AXScrollArea") {
            if let Some(viewport) = current.rect() {
                // Word reports meaningless frames for its text (far above the
                // screen); anchor to the visible viewport instead.
                visible = visible.intersect(&viewport).unwrap_or(viewport);
            }
            break;
        }
        ancestor = current.child("AXParent");
    }
    let window = element
        .child("AXWindow")
        .or_else(|| element.child("AXTopLevelUIElement"));
    if let Some(clipped) = window.and_then(|w| w.rect()).and_then(|r| visible.intersect(&r)) {
        visible = clipped;
    }
    visible
}

/// Bounds of the display containing the center of `rect`, minus the menu bar.
pub fn display_bounds(rect: &Rect) -> Rect {
    let center = CGPoint {
        x: rect.x + rect.width / 2.0,
        y: rect.y + rect.height / 2.0,
    };
    let mut display: CGDirectDisplayID = 0;
    let mut count = 0;
    let found = unsafe { CGGetDisplaysWithPoint(center, 1, &mut display, &mut count) } == 0
        && count > 0;
    if !found {
        display = unsafe { CGMainDisplayID() };
    }
    let bounds = unsafe { CGDisplayBounds(display) };
    Rect {
        x: bounds.origin.x,
        y: bounds.origin.y + MENU_BAR_HEIGHT,
        width: bounds.size.width,
        height: bounds.size.height - MENU_BAR_HEIGHT,
    }
}

/// How a field exposes its text. All offsets are UTF-16 code units, the unit
/// of the Accessibility API (and of JavaScript strings).
#[derive(Debug, Clone, Copy, PartialEq)]
enum TextModel {
    /// AppKit-style: complete `AXValue` plus `AXSelectedTextRange`/`AXSelectedText`.
    Value,
    /// WebKit editors (Apple Mail's compose body, contenteditable): `AXValue`
    /// is empty; text and selection are only reachable through text markers.
    Markers,
    /// Large documents whose `AXValue` is truncated (Microsoft Word returns
    /// the first 250 characters); read piecewise with `AXStringForRange`.
    Ranged,
}

/// Text read around the caret to find its paragraph in large fields.
const PARAGRAPH_WINDOW: usize = 6_000;
const RANGE_CHUNK: usize = 20_000;

/// Total length (UTF-16) the field reports, if it does.
fn character_count(element: &AxElement) -> Option<usize> {
    let count = element.value("AXNumberOfCharacters")?.downcast::<CFNumber>()?.to_i64()?;
    usize::try_from(count).ok()
}

/// Whether `text` (read from AXValue) is the field's complete content.
fn is_complete_value(element: &AxElement, text: &str) -> bool {
    character_count(element).is_none_or(|count| count == text.encode_utf16().count())
}

/// The text of a CFString, read as UTF-16. A range that ends inside an
/// emoji leaves half a surrogate pair, which `CFString::to_string` panics on;
/// here it becomes U+FFFD, which keeps the UTF-16 length (and so all offsets).
fn lossy_string(text: &CFString) -> String {
    let string = text.as_concrete_TypeRef();
    let length = unsafe { CFStringGetLength(string) };
    let mut units = vec![0u16; length.max(0) as usize];
    let whole = core_foundation::base::CFRange { location: 0, length };
    unsafe { CFStringGetCharacters(string, whole, units.as_mut_ptr()) };
    String::from_utf16_lossy(&units)
}

fn string_for_range(element: &AxElement, start: usize, length: usize) -> Option<String> {
    let range = CFRange {
        location: start as isize,
        length: length as isize,
    };
    let value = unsafe { AXValueCreate(K_AX_VALUE_CF_RANGE_TYPE, (&range as *const CFRange).cast()) };
    if value.is_null() {
        return None;
    }
    let value = unsafe { CFType::wrap_under_create_rule(value as CFTypeRef) };
    element
        .param("AXStringForRange", value.as_CFTypeRef())?
        .downcast::<CFString>()
        .map(|text| lossy_string(&text))
}

fn text_model(element: &AxElement) -> Option<TextModel> {
    let value = element.string("AXValue");
    match value.as_deref() {
        Some(text) if !is_complete_value(element, text) => {
            // A truncated value must never be treated as the whole text:
            // writing it back would delete everything that was not read.
            string_for_range(element, 0, 1).map(|_| TextModel::Ranged)
        }
        Some(text) if !text.is_empty() => Some(TextModel::Value),
        _ if (element.is_settable("AXValue") || element.has("AXEditableAncestor"))
            && marker_text(element).is_some() =>
        {
            Some(TextModel::Markers)
        }
        Some(_) => Some(TextModel::Value),
        None => None,
    }
}

fn field_length(element: &AxElement, model: TextModel) -> Option<usize> {
    match model {
        TextModel::Value => element.string("AXValue").map(|text| text.encode_utf16().count()),
        TextModel::Markers => marker_text(element).map(|text| text.encode_utf16().count()),
        TextModel::Ranged => character_count(element),
    }
}

fn read_range(element: &AxElement, model: TextModel, start: usize, length: usize) -> Option<String> {
    match model {
        TextModel::Value => utf16_slice(&element.string("AXValue")?, start, length),
        TextModel::Markers => {
            let markers = marker_range(element, start as isize, (start + length) as isize)?;
            marker_string(element, &markers)
        }
        TextModel::Ranged => {
            let mut text = String::new();
            let mut offset = start;
            while offset < start + length {
                let chunk = RANGE_CHUNK.min(start + length - offset);
                text.push_str(&string_for_range(element, offset, chunk)?);
                offset += chunk;
            }
            Some(text)
        }
    }
}

fn read_all(element: &AxElement, model: TextModel) -> Option<String> {
    match model {
        TextModel::Value => element.string("AXValue"),
        TextModel::Markers => marker_text(element),
        TextModel::Ranged => read_range(element, model, 0, character_count(element)?),
    }
}

fn valid_selection(element: &AxElement) -> Option<CFRange> {
    let range: CFRange = ax_value_attribute(element.0, "AXSelectedTextRange", K_AX_VALUE_CF_RANGE_TYPE)?;
    (0..=i32::MAX as isize).contains(&range.location).then_some(range)
}

/// Index (into AXSharedTextUIElements) of the piece that held the caret last.
static CARET_PIECE: Mutex<usize> = Mutex::new(0);

/// Word splits a document into one text element per page/column that share
/// one text storage (AXSharedTextUIElements). Only the piece containing the
/// caret reports the selection (in whole-document offsets); the focused piece
/// answers NSNotFound otherwise. Probe the piece that had the caret last,
/// then its neighbours, instead of all of them (~10 ms each).
fn shared_selection(element: &AxElement) -> Option<CFRange> {
    let pieces = element.value("AXSharedTextUIElements")?.downcast::<CFArray>()?;
    let count = pieces.len() as usize;
    let mut last = CARET_PIECE.lock().ok()?;
    let start = (*last).min(count.saturating_sub(1));
    for distance in 0..count {
        for index in [start + distance, start.wrapping_sub(distance)] {
            if index >= count || (distance == 0 && index != start) {
                continue;
            }
            let piece = pieces.get(index as isize)?;
            let piece = AxElement(unsafe { CFRetain(*piece) });
            if let Some(range) = valid_selection(&piece) {
                *last = index;
                return Some(range);
            }
        }
    }
    None
}

/// Current selection (UTF-16).
fn selection(element: &AxElement, model: TextModel) -> Option<CFRange> {
    match model {
        TextModel::Markers => marker_selection(element),
        TextModel::Value => valid_selection(element),
        TextModel::Ranged => valid_selection(element).or_else(|| shared_selection(element)),
    }
}

/// The character (UTF-16 offset) at a screen point.
fn index_at(element: &AxElement, x: f64, y: f64) -> Option<usize> {
    let point = CGPoint { x, y };
    let value = unsafe { AXValueCreate(K_AX_VALUE_CGPOINT_TYPE, (&point as *const CGPoint).cast()) };
    if value.is_null() {
        return None;
    }
    let value = unsafe { CFType::wrap_under_create_rule(value as CFTypeRef) };
    let range: CFRange = ax_value(
        element.param("AXRangeForPosition", value.as_CFTypeRef())?.as_CFTypeRef(),
        K_AX_VALUE_CF_RANGE_TYPE,
    )?;
    usize::try_from(range.location).ok()
}

/// The text shown within `bounds` (the field's visible part): the characters
/// at its left and right edges, sampled at several heights — a point in the
/// gap between two Word pages answers the end of the page above, so the
/// corners alone can miss most of the screen. Word answers this across pages,
/// while its `AXVisibleCharacterRange` covers whole pages.
fn visible_range(element: &AxElement, model: TextModel, bounds: &Rect, length: usize) -> Option<TextRange> {
    if model == TextModel::Markers || bounds.width < 8.0 || bounds.height < 8.0 {
        return None;
    }
    let rows = 5;
    let indices: Vec<usize> = (0..rows)
        .flat_map(|row| {
            let y = bounds.y + 4.0 + (bounds.height - 8.0) * row as f64 / (rows - 1) as f64;
            [bounds.x + 4.0, bounds.right() - 4.0].map(|x| (x, y))
        })
        .filter_map(|(x, y)| index_at(element, x, y))
        .collect();
    let start = *indices.iter().min()?;
    let end = (*indices.iter().max()?).min(length);
    (start <= end).then_some(TextRange { start, end })
}

/// Large fields: the whole paragraphs on screen, read with a margin.
fn visible_paragraphs(element: &AxElement, model: TextModel, visible: TextRange, length: usize) -> Option<Segment> {
    let start = visible.start.saturating_sub(VISIBLE_MARGIN);
    let end = (visible.end + VISIBLE_MARGIN).min(length).min(start + VISIBLE_LIMIT);
    let window = read_range(element, model, start, end.checked_sub(start)?)?;
    whole_paragraphs(&window, start, length)
}

fn marker_string(element: &AxElement, range: &CFType) -> Option<String> {
    element
        .param("AXStringForTextMarkerRange", range.as_CFTypeRef())?
        .downcast::<CFString>()
        .map(|text| lossy_string(&text))
}

fn marker_text(element: &AxElement) -> Option<String> {
    let whole = element.param("AXTextMarkerRangeForUIElement", element.0)?;
    marker_string(element, &whole)
}

/// Text-marker range for UTF-16 offsets `start..end` of the element's text.
fn marker_range(element: &AxElement, start: isize, end: isize) -> Option<CFType> {
    let marker = |index: isize| {
        element.param(
            "AXTextMarkerForIndex",
            CFNumber::from(index as i64).as_CFTypeRef(),
        )
    };
    let pair = CFArray::from_CFTypes(&[marker(start)?, marker(end)?]);
    element.param(
        "AXTextMarkerRangeForUnorderedTextMarkers",
        pair.as_CFTypeRef(),
    )
}

fn marker_number(element: &AxElement, attribute: &'static str, parameter: CFTypeRef) -> Option<isize> {
    let number = element.param(attribute, parameter)?.downcast::<CFNumber>()?.to_i64()?;
    // WebKit answers NSNotFound for markers it cannot place.
    (0..=i32::MAX as i64).contains(&number).then_some(number as isize)
}

/// Current selection of a marker-based field as UTF-16 offsets.
fn marker_selection(element: &AxElement) -> Option<CFRange> {
    let selection = element.value("AXSelectedTextMarkerRange")?;
    let start = unsafe { AXTextMarkerRangeCopyStartMarker(selection.as_CFTypeRef()) };
    if start.is_null() {
        return None;
    }
    let start = unsafe { CFType::wrap_under_create_rule(start) };
    Some(CFRange {
        location: marker_number(element, "AXIndexForTextMarker", start.as_CFTypeRef())?,
        length: marker_number(element, "AXLengthForTextMarkerRange", selection.as_CFTypeRef())?,
    })
}

fn set_marker_selection(element: &AxElement, range: CFRange) -> bool {
    marker_range(element, range.location, range.location + range.length).is_some_and(|markers| {
        element.set("AXSelectedTextMarkerRange", markers.as_CFTypeRef()) == K_AX_ERROR_SUCCESS
    })
}

/// Types `text` into the app with `pid`, replacing its current selection.
/// Used for WebKit editors, which do not allow setting AXSelectedText.
fn type_text(pid: i32, text: &str) {
    const DELETE_KEY: u16 = 51;
    let post = |keycode: u16, units: &[u16]| {
        for key_down in [true, false] {
            unsafe {
                let event = CGEventCreateKeyboardEvent(ptr::null(), keycode, key_down);
                if event.is_null() {
                    continue;
                }
                if !units.is_empty() {
                    CGEventKeyboardSetUnicodeString(event, units.len(), units.as_ptr());
                }
                CGEventPostToPid(pid, event);
                CFRelease(event);
            }
        }
    };
    if text.is_empty() {
        post(DELETE_KEY, &[]);
        return;
    }
    // Keyboard events carry at most ~20 UTF-16 units; chunk on char
    // boundaries so surrogate pairs stay together.
    let mut chunk: Vec<u16> = Vec::new();
    for ch in text.chars() {
        if chunk.len() + ch.len_utf16() > 16 {
            post(0, &chunk);
            chunk.clear();
        }
        let mut buffer = [0u16; 2];
        chunk.extend_from_slice(ch.encode_utf16(&mut buffer));
    }
    post(0, &chunk);
}

/// Replacements at least this long are pasted rather than typed: Mail
/// applied some of the ~90 events of a typed 1,400-character reply out of
/// order, scrambling it. A paste is one step, also for undo.
const PASTE_MIN_CHARS: usize = 120;

/// An NSString for `string` (CFString is toll-free bridged).
fn cf_as_ns(string: &CFString) -> &AnyObject {
    unsafe { &*(string.as_concrete_TypeRef() as *const AnyObject) }
}

fn general_pasteboard() -> Option<objc2::rc::Retained<AnyObject>> {
    let class = AnyClass::get(c"NSPasteboard")?;
    unsafe { msg_send![class, generalPasteboard] }
}

/// What the general pasteboard held: each item's data for each of its types.
struct SavedPasteboard {
    items: Vec<Vec<(objc2::rc::Retained<AnyObject>, objc2::rc::Retained<AnyObject>)>>,
    /// The pasteboard's change count once our text was on it.
    change_count: isize,
}

fn save_pasteboard(pasteboard: &AnyObject) -> SavedPasteboard {
    use objc2::rc::Retained;
    let mut saved = Vec::new();
    unsafe {
        let items: Option<Retained<AnyObject>> = msg_send![pasteboard, pasteboardItems];
        if let Some(items) = items {
            let count: usize = msg_send![&*items, count];
            for index in 0..count {
                let item: Retained<AnyObject> = msg_send![&*items, objectAtIndex: index];
                let types: Option<Retained<AnyObject>> = msg_send![&*item, types];
                let Some(types) = types else { continue };
                let type_count: usize = msg_send![&*types, count];
                let mut entries = Vec::new();
                for type_index in 0..type_count {
                    let kind: Retained<AnyObject> = msg_send![&*types, objectAtIndex: type_index];
                    let data: Option<Retained<AnyObject>> = msg_send![&*item, dataForType: &*kind];
                    if let Some(data) = data {
                        entries.push((kind, data));
                    }
                }
                saved.push(entries);
            }
        }
    }
    SavedPasteboard { items: saved, change_count: 0 }
}

/// Puts `saved` back, unless something else was copied meanwhile (the
/// change count moved on): that is the user's now.
fn restore_pasteboard(pasteboard: &AnyObject, saved: SavedPasteboard) {
    use objc2::rc::Retained;
    let (Some(item_class), Some(array_class)) = (AnyClass::get(c"NSPasteboardItem"), AnyClass::get(c"NSMutableArray")) else {
        return;
    };
    unsafe {
        let now: isize = msg_send![pasteboard, changeCount];
        if now != saved.change_count {
            log!("[emendo] paste: the pasteboard changed meanwhile, not restored");
            return;
        }
        let _: isize = msg_send![pasteboard, clearContents];
        if saved.items.is_empty() {
            return;
        }
        let objects: Retained<AnyObject> = msg_send![array_class, array];
        for entries in &saved.items {
            let item: Retained<AnyObject> = msg_send![item_class, new];
            for (kind, data) in entries {
                let _: Bool = msg_send![&*item, setData: &**data, forType: &**kind];
            }
            let _: () = msg_send![&*objects, addObject: &*item];
        }
        let _: Bool = msg_send![pasteboard, writeObjects: &*objects];
    }
}

/// The items of a menu-bar menu or menu (their `AXChildren`).
fn ax_children(element: &AxElement) -> Vec<AxElement> {
    element
        .value("AXChildren")
        .and_then(|children| children.downcast::<CFArray>())
        .map(|children| children.iter().map(|child| AxElement(unsafe { CFRetain(*child) })).collect())
        .unwrap_or_default()
}

/// Presses the app's own Paste menu item (⌘V with no other modifier, found
/// by its shortcut, so in any language and keyboard layout). Mail ignored a
/// ⌘V sent as a key event; the menu item is what ⌘V would choose anyway.
/// Whether the item was found and pressed.
fn press_paste_menu(pid: i32) -> bool {
    let app = AxElement(unsafe { AXUIElementCreateApplication(pid) });
    let Some(menu_bar) = app.child("AXMenuBar") else { return false };
    let is_paste = |item: &AxElement| {
        let key = item.string("AXMenuItemCmdChar").unwrap_or_default();
        let modifiers = item
            .value("AXMenuItemCmdModifiers")
            .and_then(|value| value.downcast::<CFNumber>())
            .and_then(|number| number.to_i64());
        // Modifiers 0: ⌘ alone (⌥⇧⌘V is "Paste and Match Style"). Not
        // asked: AXEnabled, which stays at its last validation (TextEdit
        // reported Paste disabled while text was selected); the app
        // validates the item when it is pressed.
        key.eq_ignore_ascii_case("v") && modifiers == Some(0)
    };
    for title in ax_children(&menu_bar) {
        for menu in ax_children(&title) {
            if let Some(item) = ax_children(&menu).into_iter().find(is_paste) {
                let action = CFString::from_static_string("AXPress");
                let error = unsafe { AXUIElementPerformAction(item.0, action.as_concrete_TypeRef()) };
                log!("[emendo] paste: menu item pressed error={error}");
                return error == K_AX_ERROR_SUCCESS;
            }
        }
    }
    log!("[emendo] paste: no Paste menu item");
    false
}

/// Puts `text` on the general pasteboard, marked transient and concealed
/// (nspasteboard.org: clipboard managers do not record it), and pastes it
/// into the app with `pid` (⌘V). Returns what the pasteboard held before,
/// to restore once the text arrived; `None` (nothing changed) when the
/// pasteboard is not available.
fn paste_text(pid: i32, text: &str) -> Option<SavedPasteboard> {
    use objc2::rc::Retained;
    const V_KEY: u16 = 9;
    const COMMAND_FLAG: u64 = 0x0010_0000;
    let pasteboard = general_pasteboard()?;
    let item_class = AnyClass::get(c"NSPasteboardItem")?;
    let array_class = AnyClass::get(c"NSMutableArray")?;
    let data_class = AnyClass::get(c"NSData")?;
    let mut saved = save_pasteboard(&pasteboard);
    unsafe {
        let item: Retained<AnyObject> = msg_send![item_class, new];
        let string = CFString::new(text);
        let plain = CFString::from_static_string("public.utf8-plain-text");
        let _: Bool = msg_send![&*item, setString: cf_as_ns(&string), forType: cf_as_ns(&plain)];
        let empty: Retained<AnyObject> = msg_send![data_class, data];
        for marker in ["org.nspasteboard.TransientType", "org.nspasteboard.ConcealedType", "org.nspasteboard.AutoGeneratedType"] {
            let marker = CFString::new(marker);
            let _: Bool = msg_send![&*item, setData: &*empty, forType: cf_as_ns(&marker)];
        }
        let objects: Retained<AnyObject> = msg_send![array_class, array];
        let _: () = msg_send![&*objects, addObject: &*item];
        let _: isize = msg_send![&*pasteboard, clearContents];
        let written: Bool = msg_send![&*pasteboard, writeObjects: &*objects];
        if !written.as_bool() {
            restore_pasteboard(&pasteboard, saved);
            return None;
        }
        saved.change_count = msg_send![&*pasteboard, changeCount];
        if press_paste_menu(pid) {
            return Some(saved);
        }
        // No menu to press (some apps have none): ⌘V as a key event.
        for key_down in [true, false] {
            let event = CGEventCreateKeyboardEvent(ptr::null(), V_KEY, key_down);
            if event.is_null() {
                continue;
            }
            let v = [u16::from(b'v')];
            CGEventKeyboardSetUnicodeString(event, 1, v.as_ptr());
            CGEventSetFlags(event, COMMAND_FLAG);
            CGEventPostToPid(pid, event);
            CFRelease(event);
        }
    }
    Some(saved)
}

fn is_text_role(role: &str) -> bool {
    matches!(
        role,
        "AXTextField" | "AXTextArea" | "AXComboBox" | "AXSearchField" | "AXWebArea"
    )
}

/// Whether Shift, Control, Option or Command is held down right now (the
/// keys of a shortcut the user is still pressing). Typed replacements wait
/// for them: ⌥ with a typed Delete would delete a word.
pub fn modifiers_held() -> bool {
    const HID_SYSTEM_STATE: i32 = 1;
    const SHIFT: u64 = 0x0002_0000;
    const CONTROL: u64 = 0x0004_0000;
    const OPTION: u64 = 0x0008_0000;
    const COMMAND: u64 = 0x0010_0000;
    unsafe { CGEventSourceFlagsState(HID_SYSTEM_STATE) & (SHIFT | CONTROL | OPTION | COMMAND) != 0 }
}

/// Global cursor position in the same top-left-origin space as AX bounds.
/// WebKit gets no mouse-moved events while Emendo is inactive (which is
/// always the case while the user types elsewhere), so hover is tracked here.
pub fn cursor_position() -> Option<(f64, f64)> {
    unsafe {
        let event = CGEventCreate(ptr::null());
        if event.is_null() {
            return None;
        }
        let location = CGEventGetLocation(event);
        CFRelease(event);
        Some((location.x, location.y))
    }
}

/// Process id of the active app according to NSWorkspace.
pub fn frontmost_pid() -> Option<i32> {
    objc2::rc::autoreleasepool(|_| unsafe {
        let workspace: *mut AnyObject = msg_send![AnyClass::get(c"NSWorkspace")?, sharedWorkspace];
        let app: *mut AnyObject = msg_send![workspace.as_ref()?, frontmostApplication];
        let pid: i32 = msg_send![app.as_ref()?, processIdentifier];
        Some(pid)
    })
}

/// True while Emendo itself is the active app. The user's field keeps its
/// state in that case.
fn own_app_is_frontmost() -> bool {
    frontmost_pid() == Some(std::process::id() as i32)
}

fn focused_element() -> Option<AxElement> {
    if !accessibility_status() {
        return None;
    }
    let system = unsafe { AXUIElementCreateSystemWide() };
    if system.is_null() {
        return None;
    }
    if let Some(focused) = AxElement(system).child("AXFocusedUIElement") {
        return Some(focused);
    }
    // The system-wide element sometimes stops answering (seen after unlocking
    // the screen) while the apps themselves still do; ask the active app.
    let app = unsafe { AXUIElementCreateApplication(frontmost_pid()?) };
    if app.is_null() {
        return None;
    }
    AxElement(app).child("AXFocusedUIElement")
}

/// Microsoft Word builds the accessibility elements of a document only once
/// a client asks the document's `AXLayoutArea` for its children. Until then
/// the focus sits on a container and no text is exposed, so for every window
/// whose focus is not a text field, find its layout areas once and ask.
fn wake_lazy_documents(focused: &AxElement) {
    let Some(window) = focused.child("AXWindow") else {
        return;
    };
    let key = (focused.pid().unwrap_or_default(), unsafe { CFHash(window.0) });
    {
        let Ok(mut woken) = WOKEN.lock() else { return };
        if woken.contains(&key) {
            return;
        }
        woken.push(key);
        if woken.len() > 64 {
            woken.remove(0);
        }
    }
    // Breadth-first, bounded, skipping chrome that never holds documents.
    let mut queue = std::collections::VecDeque::from([(window, 0)]);
    let mut visited = 0;
    while let Some((element, depth)) = queue.pop_front() {
        visited += 1;
        if visited > 300 {
            break;
        }
        let role = element.string("AXRole").unwrap_or_default();
        if role == "AXLayoutArea" {
            let count = element
                .value("AXChildren")
                .and_then(|children| children.downcast::<CFArray>())
                .map_or(0, |children| children.len());
            log!("[emendo] woke lazy document layout-area children={count}");
            continue;
        }
        if depth >= 8 || matches!(role.as_str(), "AXToolbar" | "AXTabGroup" | "AXMenuBar" | "AXButton" | "AXStaticText") {
            continue;
        }
        if let Some(children) = element.value("AXChildren").and_then(|c| c.downcast::<CFArray>()) {
            for child in children.iter() {
                queue.push_back((AxElement(unsafe { CFRetain(*child) }), depth + 1));
            }
        }
    }
}

/// Electron apps build the accessibility tree of their web content only for a
/// client that sets `AXManualAccessibility` on the app (since Electron 44 /
/// Chromium 152 a plain query no longer turns it on). Without it the window
/// holds a dozen bare containers and nothing has focus. Asked once per process;
/// apps that do not know the attribute just refuse it.
fn expose_web_content(pid: i32) {
    {
        let Ok(mut exposed) = EXPOSED.lock() else { return };
        if exposed.contains(&pid) {
            return;
        }
        exposed.push(pid);
        if exposed.len() > 64 {
            exposed.remove(0);
        }
    }
    let app = unsafe { AXUIElementCreateApplication(pid) };
    if app.is_null() {
        return;
    }
    let app = AxElement(app);
    if app.has("AXManualAccessibility") {
        let result = app.set("AXManualAccessibility", CFBoolean::true_value().as_CFTypeRef());
        log!("[emendo] exposed web content pid={pid} result={result}");
    }
}

/// Single-line fields for logging in (user name, e-mail, one-time code). Their
/// text is private and never prose worth checking, so it is not even read.
fn is_login_field(element: &AxElement, role: &str) -> bool {
    if !matches!(role, "AXTextField" | "AXComboBox") {
        return false;
    }
    let attributes = ["AXDescription", "AXPlaceholderValue", "AXTitle", "AXIdentifier", "AXDOMIdentifier"];
    let title = element.child("AXTitleUIElement").and_then(|title| title.string("AXValue"));
    attributes
        .iter()
        .filter_map(|attribute| element.string(attribute))
        .chain(title)
        .any(|label| login_label(&label))
}

fn snapshot(element: &AxElement) -> Option<FieldSnapshot> {
    let role = element.string("AXRole")?;
    // Password fields are AXTextFields with this subrole (in browsers too).
    let secure = role == AX_SECURE_TEXT_FIELD_ROLE
        || element.string("AXSubrole").as_deref() == Some(AX_SECURE_TEXT_FIELD_ROLE);
    // Some apps (Electron) report a text selection on buttons and links too.
    let control = matches!(
        role.as_str(),
        "AXButton" | "AXLink" | "AXRadioButton" | "AXCheckBox" | "AXMenuItem" | "AXMenuButton"
            | "AXPopUpButton" | "AXSlider" | "AXTab" | "AXImage" | "AXStaticText"
    );
    let exposes_editable_range = !control && element.has("AXSelectedTextRange");
    // Selectable but read-only text, e.g. sent messages in Webex or a message
    // shown in Mail: the same roles as fields, but the value cannot be set.
    // Editable web content says so through AXEditableAncestor instead.
    let read_only = !element.is_settable("AXValue") && !element.has("AXEditableAncestor");
    if secure
        || read_only
        || (!is_text_role(&role) && !exposes_editable_range)
        || is_login_field(element, &role)
    {
        return None;
    }
    let rect = element.rect().unwrap_or_default();
    let bounds = visible_rect(element, rect);
    let model = text_model(element);
    let length = model.and_then(|model| field_length(element, model)).unwrap_or(0);
    let selected = model.and_then(|model| selection(element, model));
    let caret = selected.map(|range| range.location as usize);
    let selection = selected
        .filter(|range| range.length > 0)
        .map(|range| TextRange {
            start: range.location as usize,
            end: (range.location + range.length) as usize,
        });
    let selected_text = match (model, selection) {
        (Some(model), Some(range)) if range.end - range.start <= SELECTION_LIMIT => {
            read_range(element, model, range.start, range.end - range.start)
        }
        _ => None,
    };
    let (text, paragraph) = match model {
        Some(model) if length <= FULL_TEXT_LIMIT => {
            let text = read_all(element, model);
            let paragraph = text
                .as_deref()
                .zip(caret)
                .map(|(text, caret)| paragraph_around(text, 0, caret));
            (text, paragraph)
        }
        Some(model) => {
            let paragraph = caret.and_then(|caret| {
                let start = caret.saturating_sub(PARAGRAPH_WINDOW / 2);
                let window = read_range(element, model, start, PARAGRAPH_WINDOW.min(length - start))?;
                Some(paragraph_around(&window, start, caret))
            });
            (None, paragraph)
        }
        None => (Some(String::new()), None),
    };
    let visible = model.and_then(|model| visible_range(element, model, &bounds, length));
    let visible_text = match (model, visible) {
        (Some(model), Some(visible)) if text.is_none() => visible_paragraphs(element, model, visible, length),
        _ => None,
    };
    let window = element
        .child("AXWindow")
        .map_or(0, |window| unsafe { CFHash(window.0) } as u64);
    Some(FieldSnapshot {
        docs_view: None,
        pid: element.pid().unwrap_or_default(),
        window,
        own_process: element.pid() == Some(std::process::id() as i32),
        bounds,
        caret_bounds: caret_bounds(element.0),
        role,
        secure,
        length,
        text,
        caret,
        selection,
        selected_text,
        paragraph,
        visible,
        visible_text,
    })
}

pub fn accessibility_status() -> bool {
    unsafe { AXIsProcessTrusted() }
}

pub fn request_accessibility_prompt() -> bool {
    let key = CFString::from_static_string("AXTrustedCheckOptionPrompt");
    let value = CFBoolean::true_value();
    let options = CFDictionary::from_CFType_pairs(&[(key, value)]);
    unsafe { AXIsProcessTrustedWithOptions(options.as_concrete_TypeRef()) }
}

/// The user's preferred languages, most preferred first (e.g. "de-DE").
pub fn preferred_languages() -> Vec<String> {
    let languages = unsafe { CFLocaleCopyPreferredLanguages() };
    if languages.is_null() {
        return Vec::new();
    }
    let languages = unsafe { CFArray::<CFString>::wrap_under_create_rule(languages as _) };
    languages.iter().map(|language| language.to_string()).collect()
}

pub fn open_accessibility_settings() -> Result<(), String> {
    let _ = request_accessibility_prompt();
    Command::new("open")
        .arg("x-apple.systempreferences:com.apple.preference.security?Privacy_Accessibility")
        .spawn()
        .map(|_| ())
        .map_err(|e| tf("error.open_accessibility_settings", &[("error", &e.to_string())]))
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
        let own_pid = std::process::id() as i32;
        let mut last_app: Option<AppStatus> = None;
        // What a change means for the checker: the text (or, for large
        // fields, the caret paragraph) and the length. Caret moves inside the
        // same paragraph are not reported.
        // The visible range counts too: what scrolls into view gets checked.
        // So does the selection, for the rewrite card (the checker ignores it).
        type TextKey = (i32, String, usize, Option<String>, Option<Segment>, Option<TextRange>, Option<TextRange>, Option<String>);
        let mut last_text: Option<TextKey> = None;
        let mut last_geometry = None;
        let mut last_docs = None;
        let mut last_trusted: Option<bool> = None;
        let mut had_field = false;
        // Apps under load (e.g. Mail while it processes typed text) sometimes
        // fail a single AX query; only treat repeated misses as focus loss.
        let mut misses = 0;
        loop {
            // The app in front (not Emendo itself: clicking the menu-bar icon
            // keeps the user's app in front) drives the menu entries.
            if let Some(pid) = frontmost_pid().filter(|pid| *pid != own_pid) {
                let status = app_info(pid).map(|(bundle, name)| app_status(&bundle, &name));
                if status != last_app {
                    last_app = status.clone();
                    on_app(status);
                }
            }
            if own_app_is_frontmost() {
                thread::sleep(Duration::from_millis(250));
                continue;
            }
            if RESEND.swap(false, Ordering::Relaxed) {
                last_text = None;
            }
            // In apps the user turned Emendo off in, not even the text is read.
            let front_pid = frontmost_pid().filter(|pid| !app_blocked(*pid));
            if let Some(pid) = front_pid {
                expose_web_content(pid);
            }
            let focused = focused_element().filter(|element| !element.pid().is_some_and(app_blocked));
            let mut docs = None;
            let mut docs_geometry = None;
            let current = focused.as_ref().and_then(|element| {
                let browser_doc = docs_bridge::focused_document().and_then(|doc| {
                    let (bundle, _) = app_info(front_pid?)?;
                    Some((bundle, doc))
                });
                // Firefox can expose the hidden Docs input as an editable AX
                // field. The bridge's ranges belong to the rendered page.
                let firefox = browser_doc.as_ref().is_some_and(|(bundle, _)| is_firefox(bundle));
                if !firefox {
                    if let Some(field) = snapshot(element) {
                        return Some(field);
                    }
                }
                let candidate = browser_doc
                    .and_then(|(bundle, doc)| docs_snapshot(element, front_pid, doc, &bundle));
                if let Some((field, target, geometry)) = candidate {
                    docs = Some(target);
                    docs_geometry = Some(geometry);
                    return Some(field);
                }
                let field = firefox.then(|| snapshot(element)).flatten();
                if field.is_none() {
                    wake_lazy_documents(element);
                }
                field
            });
            match (focused, current) {
                // Focus moved into one of our own windows (usually a click on
                // the overlay). Keep the overlay and the remembered target.
                (_, Some(snapshot)) if snapshot.own_process => {}
                (Some(element), Some(snapshot)) => {
                    had_field = true;
                    misses = 0;
                    TARGET_PID.store(snapshot.pid, Ordering::Relaxed);
                    let docs_key = docs.as_ref().map(|target| target.key.clone());
                    {
                        let mut docs_target = docs_target();
                        *target() = docs.is_none().then_some(element);
                        *docs_target = docs;
                    }
                    let geometry = (rounded(&snapshot.bounds), docs_geometry);
                    let docs_changed = last_docs != docs_key;
                    last_docs = docs_key;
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
                    if docs_changed || last_text.as_ref() != Some(&text_key) {
                        last_text = Some(text_key);
                        if !docs_changed && snapshot.docs_view.is_some() && last_geometry != Some(geometry) {
                            on_geometry(&snapshot);
                        }
                        last_geometry = Some(geometry);
                        log!(
                            "[emendo] field-update role={} length={} full={} paragraph={:?} visible={:?} visible-text={:?} bounds=({},{} {}x{}) caret={}",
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
                _ if last_docs.is_none() && had_field && misses < 2 => misses += 1,
                _ => {
                    if last_docs.take().is_some() {
                        *docs_target() = None;
                        TARGET_PID.store(0, Ordering::Relaxed);
                    }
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
            let trusted = accessibility_status();
            if last_trusted != Some(trusted) {
                log!("[emendo] accessibility-trusted={trusted}");
                last_trusted = Some(trusted);
            }
            if let Err(error) = app.emit("accessibility-status", trusted) {
                log!("[emendo] accessibility-status-emit-failed error={}", crate::telemetry::scrub::short_error(&error));
                crate::telemetry::error("adapter", crate::telemetry::class::OTHER, &[("site", serde_json::json!("accessibility-status-emit-failed"))]);
            }
            thread::sleep(Duration::from_millis(250));
        }
    });
}

fn set_selection(element: &AxElement, range: CFRange) -> bool {
    let value = unsafe { AXValueCreate(K_AX_VALUE_CF_RANGE_TYPE, (&range as *const CFRange).cast()) };
    if value.is_null() {
        return false;
    }
    let result = element.set("AXSelectedTextRange", value as CFTypeRef);
    unsafe { CFRelease(value as CFTypeRef) };
    result == K_AX_ERROR_SUCCESS
}

/// Where a selection ends up after `span` is replaced by `inserted` UTF-16
/// units: unchanged before the span, shifted after it, collapsed to the end of
/// the replacement when it overlapped the span.
fn shift_selection(selection: CFRange, span: CFRange, inserted: isize) -> CFRange {
    let span_end = span.location + span.length;
    let selection_end = selection.location + selection.length;
    if selection_end <= span.location {
        selection
    } else if selection.location >= span_end {
        CFRange {
            location: selection.location + inserted - span.length,
            length: selection.length,
        }
    } else {
        CFRange {
            location: span.location + inserted,
            length: 0,
        }
    }
}

/// Replaces `start..end` (UTF-16, relative to the segment) inside the segment
/// `segment_text`, which must currently sit at `segment_start` in the field.
/// Nothing is written unless the segment is still exactly as checked.
/// Replaces `start..end` of the segment with `replacement`, always as a
/// whole (`_whole`: Windows otherwise writes only the changed words).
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
    _whole: bool,
    view: Option<&str>,
) -> Result<(), String> {
    let docs = docs_target();
    docs_bridge::check_view(docs.is_some(), view)?;
    if let Some(key) = docs.as_ref().map(|target| target.key.clone()) {
        drop(docs);
        return docs_bridge::replace_range_for_view(&key, view, segment_start, segment_text, start, end, replacement).map(|_| ());
    }
    let segment: Vec<u16> = segment_text.encode_utf16().collect();
    if start > end || end > segment.len() {
        return Err(t("fix.invalid_range"));
    }
    if !accessibility_status() {
        return Err(t("fix.no_accessibility"));
    }
    let target = target();
    drop(docs);
    let element = target.as_ref().ok_or_else(|| t("fix.no_field"))?;
    let model = text_model(element).ok_or_else(|| t("fix.field_gone"))?;
    // Right after an edit (the previous suggestion of a rewrite card's
    // Improve), Chromium editors briefly report an intermediate text: read
    // again for a moment before giving up.
    let reads_as_checked = || read_range(element, model, segment_start, segment.len()).as_deref() == Some(segment_text);
    let settled = (0..12).any(|attempt| {
        if attempt > 0 {
            thread::sleep(Duration::from_millis(25));
        }
        reads_as_checked()
    });
    if !settled {
        return Err(t("fix.changed_before"));
    }
    let replacement_units: Vec<u16> = replacement.encode_utf16().collect();
    let mut next = segment[..start].to_vec();
    next.extend_from_slice(&replacement_units);
    next.extend_from_slice(&segment[end..]);
    let edit = Edit {
        span: CFRange {
            location: (segment_start + start) as isize,
            length: (end - start) as isize,
        },
        original: String::from_utf16_lossy(&segment[start..end]),
        replacement,
        inserted: replacement_units.len() as isize,
        segment_start,
        old_segment: segment_text,
        new_segment: String::from_utf16_lossy(&next),
    };

    // Make sure the user's app is active (normally it never stopped being:
    // the overlay is a non-activating panel).
    let pid = element.pid().ok_or_else(|| t("fix.app_gone"))?;
    let app = AxElement(unsafe { AXUIElementCreateApplication(pid) });
    app.set("AXFrontmost", CFBoolean::true_value().as_CFTypeRef());

    let dom_id = element.string("AXDOMIdentifier");
    let office_web = dom_id.as_deref() == Some(OFFICE_WEB_EDITOR);
    let result = match model {
        // Word exposes short documents whole in AXValue, but AXSelectedText
        // is read-only there and it ignores AXValue writes while reporting
        // success: type into it like into the editors below.
        TextModel::Value if writes_selected_text(element.is_settable("AXSelectedText"), dom_id.as_deref()) => {
            replace_via_value(element, &edit)
        }
        _ => replace_via_typing(element, model, pid, &edit),
    };
    if office_web && result.is_ok() {
        // Word for the web takes back what it did not see typed a moment
        // after the field shows it: only text still there counts.
        thread::sleep(OFFICE_WEB_SETTLE);
        if !edit.segment_reads(element, model, &edit.new_segment) {
            log!("[emendo] replace office-web taken back after {:?}", OFFICE_WEB_SETTLE);
            return Err(t("fix.rejected"));
        }
    }
    result
}

/// The editing surface of Word for the web (`AXDOMIdentifier`), in any
/// browser and on SharePoint as on OneDrive.
const OFFICE_WEB_EDITOR: &str = "WACViewPanel_EditingElement";

/// How long Word for the web may take to undo an edit it did not make itself:
/// 0.8 s in the log of 2026-12-09.
const OFFICE_WEB_SETTLE: Duration = Duration::from_millis(1_200);

/// Whether a replacement is written into AXSelectedText (else typed). Word
/// for the web lets the browser change its text that way, shows the change
/// and restores its own text 0.8 s later, briefly in the browser's default
/// font: the replacement looked done and was gone (2026-12-09). Typed keys go
/// through its own editing, as the user's do.
fn writes_selected_text(settable: bool, dom_id: Option<&str>) -> bool {
    settable && dom_id != Some(OFFICE_WEB_EDITOR)
}

struct Edit<'a> {
    /// Absolute span in the field (UTF-16).
    span: CFRange,
    original: String,
    replacement: &'a str,
    inserted: isize,
    segment_start: usize,
    old_segment: &'a str,
    new_segment: String,
}

impl Edit<'_> {
    fn segment_reads(&self, element: &AxElement, model: TextModel, expected: &str) -> bool {
        read_range(element, model, self.segment_start, expected.encode_utf16().count()).as_deref()
            == Some(expected)
    }

    /// `segment_reads`, giving the app time to take the edit: Chromium
    /// editors apply it asynchronously, the longer the field the later.
    fn segment_reads_soon(&self, element: &AxElement, model: TextModel, expected: &str) -> bool {
        (0..20).any(|attempt| {
            if attempt > 0 {
                thread::sleep(Duration::from_millis(25));
            }
            self.segment_reads(element, model, expected)
        })
    }
}

fn replace_via_value(element: &AxElement, edit: &Edit) -> Result<(), String> {
    let caret = selection(element, TextModel::Value);

    // Preferred path: select the span and replace only the selection. This
    // keeps rich-text formatting and the app's undo stack intact.
    if set_selection(element, edit.span) {
        let replacement_value = CFString::new(edit.replacement);
        element.set(
            "AXSelectedText",
            replacement_value.as_concrete_TypeRef() as CFTypeRef,
        );
    }
    if edit.segment_reads_soon(element, TextModel::Value, &edit.new_segment) {
        // Put the caret back where the user was typing (shifted by the
        // length change) instead of after the replaced span.
        if let Some(caret) = caret {
            set_selection(element, shift_selection(caret, edit.span, edit.inserted));
        }
        return Ok(());
    }
    if !edit.segment_reads(element, TextModel::Value, edit.old_segment) {
        return Err(t("fix.changed_during"));
    }
    // Fallback: the app ignored the selection edit; write the whole value.
    // Only safe when AXValue really is the whole content — otherwise writing
    // it back would delete everything that was not read.
    let current = element.string("AXValue").ok_or_else(|| t("fix.field_gone"))?;
    if !is_complete_value(element, &current) {
        return Err(t("fix.not_replaceable"));
    }
    let mut units: Vec<u16> = current.encode_utf16().collect();
    let (from, to) = (
        edit.span.location as usize,
        (edit.span.location + edit.span.length) as usize,
    );
    units.splice(from..to, edit.replacement.encode_utf16());
    let value = CFString::new(&String::from_utf16_lossy(&units));
    match element.set("AXValue", value.as_concrete_TypeRef() as CFTypeRef) {
        // Some apps answer success without changing anything.
        K_AX_ERROR_SUCCESS if edit.segment_reads_soon(element, TextModel::Value, &edit.new_segment) => Ok(()),
        K_AX_ERROR_SUCCESS => Err(t("fix.rejected")),
        error => Err(format!("macOS rejected the text replacement (AX error {error})")),
    }
}

/// Fields that do not let us set the selected text (WebKit, Word): select the
/// span, then type the replacement into the app. Every step is verified,
/// because typed keys go wherever the keyboard focus is.
fn replace_via_typing(element: &AxElement, model: TextModel, pid: i32, edit: &Edit) -> Result<(), String> {
    let started = std::time::Instant::now();
    // If the app was just re-activated, focus returns asynchronously.
    let focused = (0..12).any(|attempt| {
        if attempt > 0 {
            thread::sleep(Duration::from_millis(25));
        }
        focused_element().is_some_and(|focused| focused.is_same(element))
    });
    if !focused {
        return Err(t("fix.click_back"));
    }
    let caret = selection(element, model);
    let span_end = edit.span.location + edit.span.length;
    if read_range(element, model, edit.span.location as usize, edit.span.length as usize).as_deref()
        != Some(edit.original.as_str())
    {
        return Err(t("fix.not_found"));
    }
    let selected = match model {
        TextModel::Markers => marker_range(element, edit.span.location, span_end).is_some_and(|markers| {
            element.set("AXSelectedTextMarkerRange", markers.as_CFTypeRef()) == K_AX_ERROR_SUCCESS
        }),
        _ => set_selection(element, edit.span),
    };
    if !selected {
        return Err(t("fix.no_selection"));
    }
    // Long text is pasted (one step); short text typed, which leaves the
    // pasteboard alone.
    // Pasteboard objects are autoreleased: drained here, not at thread exit.
    let pasted = if edit.replacement.chars().count() >= PASTE_MIN_CHARS {
        objc2::rc::autoreleasepool(|_| paste_text(pid, edit.replacement))
    } else {
        None
    };
    let how = if pasted.is_some() { "pasted" } else { "typed" };
    if pasted.is_none() {
        type_text(pid, edit.replacement);
    }
    // The app handles the events asynchronously, the more the longer:
    // Mail took over two seconds for a typed reply of 1,400 characters
    // (16 per event), so the wait grows with the text (at most 15 s).
    let polls = if pasted.is_some() { typing_polls("") * 2 } else { typing_polls(edit.replacement) };
    let verified = (0..polls).position(|_| {
        thread::sleep(Duration::from_millis(25));
        edit.segment_reads(element, model, &edit.new_segment)
    });
    // The app has read the pasteboard once the text arrived (or never will).
    if let Some(saved) = pasted {
        objc2::rc::autoreleasepool(|_| {
            if let Some(pasteboard) = general_pasteboard() {
                restore_pasteboard(&pasteboard, saved);
            }
        });
    }
    let Some(attempt) = verified else {
        log!("[emendo] replace-{how} not verified after {:?}", started.elapsed());
        return Err(t("fix.rejected"));
    };
    if let Some(caret) = caret {
        let caret = shift_selection(caret, edit.span, edit.inserted);
        match model {
            TextModel::Markers => set_marker_selection(element, caret),
            _ => set_selection(element, caret),
        };
    }
    log!("[emendo] replace-{how} verified after {:?} ({} polls)", started.elapsed(), attempt + 1);
    Ok(())
}

/// How many 25 ms polls to wait for typed text to arrive: one second, plus
/// one poll per 8 characters typed, at most 15 seconds.
fn typing_polls(text: &str) -> usize {
    (40 + text.chars().count() / 8).min(600)
}

fn cg_rect_value(value: CFType) -> Option<Rect> {
    let bounds: CGRect = ax_value(value.as_CFTypeRef(), K_AX_VALUE_CGRECT_TYPE)?;
    Some(Rect {
        x: bounds.origin.x,
        y: bounds.origin.y,
        width: bounds.size.width,
        height: bounds.size.height,
    })
}

/// Screen bounds of `start..end` (UTF-16). For multi-line ranges the apps
/// return one rectangle around all lines.
fn range_bounds(element: &AxElement, model: TextModel, start: usize, end: usize) -> Option<Rect> {
    let bounds = match model {
        TextModel::Markers => {
            let markers = marker_range(element, start as isize, end as isize)?;
            cg_rect_value(element.param("AXBoundsForTextMarkerRange", markers.as_CFTypeRef())?)?
        }
        _ => bounds_for_range(
            element.0,
            CFRange {
                location: start as isize,
                length: (end - start) as isize,
            },
        )
        .or_else(|| leaf_range_bounds(element, start, end))?,
    };
    // Word answers 1×1 rectangles for text outside the visible pages.
    (bounds.width >= 2.0 && bounds.height >= 4.0).then_some(bounds)
}

/// The text leaves of a web editor, with their UTF-16 range in its text.
struct TextLeaves {
    editor: AxElement,
    text: String,
    leaves: Vec<(AxElement, usize, usize)>,
}

/// Leaves of the last editor asked about; rebuilt when its text changes.
static TEXT_LEAVES: Mutex<Option<TextLeaves>> = Mutex::new(None);

/// UTF-16 ranges of `pieces` found in order in `text` (pieces not found,
/// such as list bullets, are skipped).
fn piece_ranges(text: &str, pieces: &[String]) -> Vec<Option<(usize, usize)>> {
    let (mut byte, mut unit) = (0, 0);
    pieces
        .iter()
        .map(|piece| {
            if piece.is_empty() {
                return None;
            }
            let found = byte + text[byte..].find(piece.as_str())?;
            let start = unit + text[byte..found].encode_utf16().count();
            let end = start + piece.encode_utf16().count();
            (byte, unit) = (found + piece.len(), end);
            Some((start, end))
        })
        .collect()
}

fn text_leaves(editor: &AxElement) -> Option<TextLeaves> {
    let text = editor.string("AXValue")?;
    let mut leaves = Vec::new();
    let mut stack = vec![AxElement(unsafe { CFRetain(editor.0) })];
    let mut visited = 0;
    while let Some(element) = stack.pop() {
        visited += 1;
        if visited > 2_000 {
            break;
        }
        if element.string("AXRole").as_deref() == Some("AXStaticText") {
            leaves.push(element);
            continue;
        }
        if let Some(children) = element.value("AXChildren").and_then(|c| c.downcast::<CFArray>()) {
            // Reversed, so the stack yields them in document order.
            for child in children.iter().collect::<Vec<_>>().into_iter().rev() {
                stack.push(AxElement(unsafe { CFRetain(*child) }));
            }
        }
    }
    let pieces: Vec<String> = leaves.iter().map(|leaf| leaf.string("AXValue").unwrap_or_default()).collect();
    let leaves = leaves
        .into_iter()
        .zip(piece_ranges(&text, &pieces))
        .filter_map(|(leaf, range)| range.map(|(start, end)| (leaf, start, end)))
        .collect();
    Some(TextLeaves {
        editor: AxElement(unsafe { CFRetain(editor.0) }),
        text,
        leaves,
    })
}

/// Chromium (Chrome and Electron apps such as Slack or Claude) answers
/// AXBoundsForRange on a rich-text editor with an empty rectangle, but its
/// text leaves (one AXStaticText per run of text) answer it for their own
/// text. Measures `start..end` of the editor's text piece by piece there.
fn leaf_range_bounds(element: &AxElement, start: usize, end: usize) -> Option<Rect> {
    if !element.has("AXEditableAncestor") {
        return None;
    }
    let mut cache = TEXT_LEAVES.lock().ok()?;
    let fresh = cache.as_ref().is_some_and(|cached| {
        cached.editor.is_same(element) && element.string("AXValue").as_deref() == Some(cached.text.as_str())
    });
    if !fresh {
        *cache = text_leaves(element);
    }
    let pieces = &cache.as_ref()?.leaves;
    pieces
        .iter()
        .filter(|(_, from, to)| *from < end && *to > start)
        .filter_map(|(leaf, from, to)| {
            let local = start.max(*from) - from;
            let length = end.min(*to) - from - local;
            bounds_for_range(
                leaf.0,
                CFRange {
                    location: local as isize,
                    length: length as isize,
                },
            )
        })
        .reduce(|whole, piece| whole.union(&piece))
}

/// One rectangle per line the range covers.
fn line_rects(element: &AxElement, model: TextModel, start: usize, end: usize) -> Vec<Rect> {
    let Some(whole) = range_bounds(element, model, start, end) else {
        return Vec::new();
    };
    let single_line = range_bounds(element, model, start, (start + 1).min(end))
        .is_none_or(|first| whole.height <= first.height * 1.6);
    if single_line {
        return vec![whole];
    }
    // Spans several lines: measure word by word and merge per line.
    let Some(text) = read_range(element, model, start, end - start) else {
        return vec![whole];
    };
    let units: Vec<u16> = text.encode_utf16().collect();
    let mut lines: Vec<Rect> = Vec::new();
    let mut word_start = None;
    for index in 0..=units.len() {
        let is_space = index == units.len() || char::from_u32(units[index] as u32).is_some_and(char::is_whitespace);
        match (is_space, word_start) {
            (false, None) => word_start = Some(index),
            (true, Some(from)) => {
                word_start = None;
                let Some(word) = range_bounds(element, model, start + from, start + index) else { continue };
                match lines.iter_mut().find(|line| (line.y - word.y).abs() < word.height / 2.0) {
                    Some(line) => {
                        let right = line.right().max(word.right());
                        let bottom = line.bottom().max(word.bottom());
                        line.x = line.x.min(word.x);
                        line.y = line.y.min(word.y);
                        line.width = right - line.x;
                        line.height = bottom - line.y;
                    }
                    None => lines.push(word),
                }
            }
            _ => {}
        }
    }
    lines
}


/// Where `text` actually is: at `start` if it still reads so, else the
/// nearest occurrence around it. Underlines must never land on other text.
fn locate(element: &AxElement, model: TextModel, start: usize, text: &str) -> Option<usize> {
    let length = text.encode_utf16().count();
    if read_range(element, model, start, length).as_deref() == Some(text) {
        return Some(start);
    }
    let from = start.saturating_sub(RELOCATE_WINDOW);
    let total = field_length(element, model)?;
    let to = (start + length + RELOCATE_WINDOW).min(total);
    let window = read_range(element, model, from, to.checked_sub(from)?)?;
    nearest_occurrence(&window, from, text, start)
}

/// Rectangles (one per line) for each `(start, end, expected text)` span of
/// the remembered field, limited to what is visible inside `clip`.
pub fn span_rects(spans: &[(usize, usize, &str)], clip: &Rect) -> Vec<Vec<Rect>> {
    let docs = docs_target();
    if let Some(target) = docs.as_ref() {
        let Some((doc, web)) = target.current() else {
            return vec![Vec::new(); spans.len()];
        };
        return docs_bridge::span_rects(&doc, &web, spans, clip);
    }
    let target = target();
    drop(docs);
    let Some(element) = target.as_ref() else {
        return Vec::new();
    };
    let Some(model) = text_model(element) else {
        return Vec::new();
    };
    spans
        .iter()
        .map(|&(start, end, text)| {
            if end <= start {
                return Vec::new();
            }
            let Some(found) = locate(element, model, start, text) else {
                return Vec::new();
            };
            line_rects(element, model, found, found + (end - start))
                .into_iter()
                .filter_map(|rect| rect.intersect(clip))
                .collect()
        })
        .collect()
}

/// The selection handle on screen: a click there opens the rewrite card
/// instead of reaching the app below (which would drop the selection).
static CLICK_TARGET: Mutex<Option<Rect>> = Mutex::new(None);
/// The handle was clicked; taken by the hover tracker.
static HANDLE_CLICKED: AtomicBool = AtomicBool::new(false);
/// The mouse-up that belongs to a swallowed mouse-down is swallowed too.
static SWALLOW_UP: AtomicBool = AtomicBool::new(false);

pub fn set_click_target(rect: Option<Rect>) {
    if let Ok(mut target) = CLICK_TARGET.lock() {
        *target = rect;
    }
}

/// Whether the handle was clicked since the last call.
pub fn take_handle_click() -> bool {
    HANDLE_CLICKED.swap(false, Ordering::Relaxed)
}

/// Time (ms since the epoch) and position of the last scroll-wheel or
/// mouse-drag event anywhere on screen.
static LAST_SCROLL: Mutex<(u64, f64, f64)> = Mutex::new((0, 0.0, 0.0));
/// The event tap, re-enabled if macOS disables it after a slow callback.
static SCROLL_TAP: std::sync::atomic::AtomicPtr<c_void> = std::sync::atomic::AtomicPtr::new(ptr::null_mut());

fn now_millis() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_millis() as u64)
}

extern "C" fn scroll_tap_callback(_proxy: *const c_void, kind: u32, event: CFTypeRef, _info: *mut c_void) -> CFTypeRef {
    const TAP_DISABLED_BY_TIMEOUT: u32 = 0xFFFF_FFFE;
    const TAP_DISABLED_BY_USER_INPUT: u32 = 0xFFFF_FFFF;
    if kind == TAP_DISABLED_BY_TIMEOUT || kind == TAP_DISABLED_BY_USER_INPUT {
        let tap = SCROLL_TAP.load(Ordering::Relaxed);
        if !tap.is_null() {
            unsafe { CGEventTapEnable(tap, true) };
        }
        return event;
    }
    const LEFT_MOUSE_DOWN: u32 = 1;
    const LEFT_MOUSE_UP: u32 = 2;
    let location = unsafe { CGEventGetLocation(event) };
    match kind {
        LEFT_MOUSE_DOWN => {
            let on_handle = CLICK_TARGET.lock().ok().and_then(|target| *target).is_some_and(|rect| {
                location.x >= rect.x && location.x <= rect.right() && location.y >= rect.y && location.y <= rect.bottom()
            });
            if on_handle {
                HANDLE_CLICKED.store(true, Ordering::Relaxed);
                SWALLOW_UP.store(true, Ordering::Relaxed);
                return ptr::null();
            }
        }
        LEFT_MOUSE_UP if SWALLOW_UP.swap(false, Ordering::Relaxed) => return ptr::null(),
        LEFT_MOUSE_UP => {}
        _ => {
            if let Ok(mut last) = LAST_SCROLL.lock() {
                *last = (now_millis(), location.x, location.y);
            }
        }
    }
    event
}

/// Watches scroll-wheel and mouse-drag events (nothing is changed or
/// delayed), and mouse clicks, of which only a click on the selection handle
/// is taken away from the app below. Word does not update the positions it reports for
/// its text until scrolling has ended, so motion has to be detected from the
/// input itself to hide underlines while the text moves.
pub fn start_scroll_watch() {
    thread::spawn(|| unsafe {
        const SESSION_TAP: u32 = 1;
        const HEAD_INSERT: u32 = 0;
        const DEFAULT: u32 = 0;
        const LISTEN_ONLY: u32 = 1;
        // scrollWheel, leftMouseDragged; leftMouseDown/Up only to catch
        // clicks on the selection handle, which needs a tap that may drop
        // events. Without one, the handle still opens on hover.
        const MASK: u64 = (1 << 22) | (1 << 6) | (1 << 1) | (1 << 2);
        let mut tap = CGEventTapCreate(SESSION_TAP, HEAD_INSERT, DEFAULT, MASK, scroll_tap_callback, ptr::null_mut());
        if tap.is_null() {
            log!("[emendo] click-watch unavailable, watching scrolling only");
            crate::telemetry::error("adapter", crate::telemetry::class::OTHER, &[("site", serde_json::json!("click-watch-unavailable"))]);
            tap = CGEventTapCreate(SESSION_TAP, HEAD_INSERT, LISTEN_ONLY, MASK, scroll_tap_callback, ptr::null_mut());
        }
        if tap.is_null() {
            log!("[emendo] scroll-watch unavailable (event tap refused)");
            crate::telemetry::error("adapter", crate::telemetry::class::OTHER, &[("site", serde_json::json!("scroll-watch-unavailable"))]);
            return;
        }
        SCROLL_TAP.store(tap as *mut c_void, Ordering::Relaxed);
        let source = CFMachPortCreateRunLoopSource(ptr::null(), tap, 0);
        CFRunLoopAddSource(CFRunLoopGetCurrent(), source, kCFRunLoopCommonModes);
        CGEventTapEnable(tap, true);
        log!("[emendo] scroll-watch started");
        CFRunLoopRun();
    });
}

/// Milliseconds since the last scroll or drag inside `area` but not inside
/// `except` (the open card, which lies over the field), if any.
pub fn millis_since_scroll_in(area: &Rect, except: Option<&Rect>) -> Option<u64> {
    let (at, x, y) = *LAST_SCROLL.lock().ok()?;
    let within = |rect: &Rect| x >= rect.x && x <= rect.right() && y >= rect.y && y <= rect.bottom();
    (at > 0 && within(area) && !except.is_some_and(within)).then(|| now_millis().saturating_sub(at))
}

/// Cheap motion probe: the screen rectangle of the first character of a span
/// (one AX call), used to notice scrolling and window moves quickly.
pub fn probe_rect(start: usize, end: usize) -> Option<Rect> {
    let docs = docs_target();
    if let Some(target) = docs.as_ref() {
        let (doc, web) = target.current()?;
        return docs_bridge::probe_rect(&doc, &web, start, end);
    }
    let target = target();
    drop(docs);
    let element = target.as_ref()?;
    let model = text_model(element)?;
    range_bounds(element, model, start, (start + 1).min(end))
}

/// Reads the whole text of the remembered field (for "check whole document").
pub fn read_target_text() -> Result<String, String> {
    let docs = docs_target();
    if docs.is_some() {
        return Err(t("fix.google_docs_rendered_only"));
    }
    let target = target();
    drop(docs);
    let element = target.as_ref().ok_or_else(|| t("fix.no_field"))?;
    let model = text_model(element).ok_or_else(|| t("fix.field_gone"))?;
    read_all(element, model).ok_or_else(|| t("fix.unreadable"))
}

#[cfg(test)]
mod tests {
    #[test]
    fn word_for_the_web_is_typed_into() {
        assert!(writes_selected_text(true, None));
        assert!(writes_selected_text(true, Some("comment-box")));
        assert!(!writes_selected_text(true, Some(OFFICE_WEB_EDITOR)), "Word for the web takes it back");
        assert!(!writes_selected_text(false, None));
    }


    /// Pastes into a running app (its frontmost text field's selection) and
    /// restores the pasteboard, as a replacement does:
    /// `EMENDO_PASTE_PID=<pid> cargo test paste_into_app -- --ignored --nocapture`.
    #[test]
    #[ignore = "pastes into a running app"]
    fn paste_into_app() {
        let pid: i32 = std::env::var("EMENDO_PASTE_PID").expect("EMENDO_PASTE_PID").parse().unwrap();
        println!("trusted={}", unsafe { super::AXIsProcessTrusted() });
        // As replace_range_for_view does: the app in front.
        let app = super::AxElement(unsafe { super::AXUIElementCreateApplication(pid) });
        app.set("AXFrontmost", core_foundation::boolean::CFBoolean::true_value().as_CFTypeRef());
        std::thread::sleep(std::time::Duration::from_millis(300));
        let saved = objc2::rc::autoreleasepool(|_| super::paste_text(pid, "Eingefügt von Emendo.\n\nZweiter Absatz."));
        let saved = saved.expect("pasteboard");
        std::thread::sleep(std::time::Duration::from_secs(1));
        objc2::rc::autoreleasepool(|_| super::restore_pasteboard(&super::general_pasteboard().unwrap(), saved));
    }

    #[test]
    fn typing_waits_longer_for_longer_text() {
        assert_eq!(typing_polls("kurz"), 40);
        assert_eq!(typing_polls(&"x".repeat(1400)), 215);
        assert_eq!(typing_polls(&"x".repeat(100_000)), 600);
    }
    use super::{is_firefox, lossy_string, piece_ranges, shift_selection, typing_polls, writes_selected_text, CFRange, OFFICE_WEB_EDITOR};
    use core_foundation::{
        base::{kCFAllocatorDefault, TCFType},
        string::{CFString, CFStringCreateWithCharacters},
    };

    #[test]
    fn recognizes_firefox_channels_by_bundle() {
        for bundle in ["org.mozilla.firefox", "org.mozilla.firefoxdeveloperedition", "org.mozilla.nightly"] {
            assert!(is_firefox(bundle));
        }
        assert!(!is_firefox("org.mozilla.firefox.helper"));
        assert!(!is_firefox("com.google.Chrome"));
    }

    #[test]
    fn maps_text_leaves_to_editor_offsets_in_order() {
        // A Chromium editor: paragraphs joined by \n, a bold run as its own
        // leaf, a list bullet that is not part of the text, a repeated word.
        let text = "Habe 😀 ein live Dashboard.\n• Punkt Punkt";
        let pieces = ["Habe 😀 ein ", "live Dashboard", ".", "• ", "Punkt", " ", "Punkt", ""].map(String::from);
        assert_eq!(
            piece_ranges(text, &pieces),
            vec![
                Some((0, 12)),
                Some((12, 26)),
                Some((26, 27)),
                Some((28, 30)),
                Some((30, 35)),
                Some((35, 36)),
                Some((36, 41)),
                None
            ]
        );
        assert_eq!(piece_ranges("abc", &["x".into(), "b".into()]), vec![None, Some((1, 2))]);
    }

    #[test]
    fn reads_a_string_cut_through_an_emoji_without_panicking() {
        // "a" plus the first half of 😀: what a range ending mid-emoji returns.
        let units = [0x61u16, 0xD83D];
        let text = unsafe {
            CFString::wrap_under_create_rule(CFStringCreateWithCharacters(
                kCFAllocatorDefault,
                units.as_ptr(),
                units.len() as isize,
            ))
        };
        assert_eq!(lossy_string(&text), "a\u{FFFD}");
    }

    fn range(location: isize, length: isize) -> (isize, isize) {
        let r = shift_selection(CFRange { location, length }, CFRange { location: 10, length: 4 }, 6);
        (r.location, r.length)
    }

    #[test]
    fn keeps_caret_before_shifts_after_and_collapses_inside_replaced_span() {
        assert_eq!(range(3, 0), (3, 0));
        assert_eq!(range(10, 0), (10, 0));
        assert_eq!(range(14, 0), (16, 0));
        assert_eq!(range(20, 2), (22, 2));
        assert_eq!(range(12, 0), (16, 0));
    }

}
