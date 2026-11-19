//! Apps the user turned Emendo off in, shared by the platform adapters. An
//! app is identified by its bundle id on macOS and its executable name
//! (`notepad.exe`) on Windows.

use std::sync::Mutex;

use super::AppStatus;

/// Apps the user turned Emendo off in, from the settings.
static EXCLUDED: Mutex<Vec<String>> = Mutex::new(Vec::new());
/// Apps turned off temporarily: (id, until seconds since the epoch).
static SNOOZED: Mutex<Vec<(String, u64)>> = Mutex::new(Vec::new());

fn now_seconds() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}

pub fn set_excluded_apps(bundle_ids: Vec<String>) {
    if let Ok(mut excluded) = EXCLUDED.lock() {
        *excluded = bundle_ids;
    }
}

pub fn snooze_app(bundle_id: &str, seconds: u64) {
    if let Ok(mut snoozed) = SNOOZED.lock() {
        snoozed.retain(|(id, _)| id != bundle_id);
        snoozed.push((bundle_id.to_string(), now_seconds() + seconds));
    }
}

pub fn unsnooze_app(bundle_id: &str) {
    if let Ok(mut snoozed) = SNOOZED.lock() {
        snoozed.retain(|(id, _)| id != bundle_id);
    }
}

pub fn app_status(bundle_id: &str, name: &str) -> AppStatus {
    let now = now_seconds();
    let snoozed_until = SNOOZED.lock().ok().and_then(|mut snoozed| {
        snoozed.retain(|(_, until)| *until > now);
        snoozed.iter().find(|(id, _)| id == bundle_id).map(|(_, until)| *until)
    });
    AppStatus {
        bundle_id: bundle_id.to_string(),
        name: name.to_string(),
        excluded: EXCLUDED.lock().is_ok_and(|excluded| excluded.iter().any(|id| id == bundle_id)),
        snoozed_until,
    }
}

/// Whether Emendo is off in this app (excluded or snoozed).
pub fn is_blocked(bundle_id: &str, name: &str) -> bool {
    let status = app_status(bundle_id, name);
    status.excluded || status.snoozed_until.is_some()
}
