//! The exit marker: a tiny `running.json` in the app data directory that a
//! run leaves behind while it is alive and removes on a clean exit. A start
//! that finds one has found a run that did not quit cleanly, so it reports
//! an unexpected exit.

use std::fs;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::telemetry::scrub::short_error;

/// The marker file, inside the app data directory.
const MARKER_FILE: &str = "running.json";

/// The previous run, as the marker describes it. A corrupt marker reads as
/// a previous run with version "unknown", started 0, pid 0.
#[derive(Debug, Clone, PartialEq)]
pub struct PreviousRun {
    pub version: String,
    pub started: u64,
    pub pid: u32,
}

/// The JSON the marker file holds, written atomically.
#[derive(Debug, Serialize, Deserialize)]
struct Marker {
    version: String,
    started: u64,
    pid: u32,
}

impl Marker {
    fn new(version: &str, now_secs: u64) -> Self {
        Marker {
            version: version.to_string(),
            started: now_secs,
            pid: std::process::id(),
        }
    }

    fn to_previous(self) -> PreviousRun {
        PreviousRun {
            version: self.version,
            started: self.started,
            pid: self.pid,
        }
    }
}

fn marker_path(dir: &Path) -> PathBuf {
    dir.join(MARKER_FILE)
}

/// The stand-in for a marker that exists but cannot be read or understood:
/// the previous run happened, and nothing about it is known.
fn unknown_previous() -> PreviousRun {
    PreviousRun {
        version: "unknown".to_string(),
        started: 0,
        pid: 0,
    }
}

/// The previous run the marker describes, `None` when there is no marker at
/// all — a clean start, or the first ever. A read or parse failure is logged
/// and counts as the unknown previous run.
fn read_marker(path: &Path) -> Option<PreviousRun> {
    let content = match fs::read_to_string(path) {
        Ok(content) => content,
        Err(error) => {
            if error.kind() == std::io::ErrorKind::NotFound {
                return None;
            }
            log!("[emendo] marker-read-failed error={}", short_error(&error));
            return Some(unknown_previous());
        }
    };
    match serde_json::from_str::<Marker>(&content) {
        Ok(marker) => Some(marker.to_previous()),
        Err(error) => {
            log!("[emendo] marker-read-failed error={}", short_error(&error));
            Some(unknown_previous())
        }
    }
}

/// Writes this run's marker: a sibling temporary file, renamed into place, so
/// no reader can ever see a torn one. Best effort — the failure is logged by
/// the caller and never reaches the user or aborts start.
fn write_marker(dir: &Path, version: &str, now_secs: u64) -> Result<(), String> {
    fs::create_dir_all(dir).map_err(|error| error.to_string())?;
    let json = serde_json::to_string_pretty(&Marker::new(version, now_secs)).map_err(|error| error.to_string())?;
    let tmp = dir.join(format!(".{MARKER_FILE}.tmp.{}", std::process::id()));
    fs::write(&tmp, json).map_err(|error| error.to_string())?;
    fs::rename(&tmp, marker_path(dir)).map_err(|error| error.to_string())
}

/// Returns the marker left behind by the previous run (or the unknown one for
/// a corrupt marker), then writes this run's marker over it.
pub fn start(dir: &Path, version: &str, now_secs: u64) -> Option<PreviousRun> {
    let previous = read_marker(&marker_path(dir));
    if let Err(error) = write_marker(dir, version, now_secs) {
        log!("[emendo] marker-write-failed error={}", short_error(&error));
    }
    previous
}

/// Removes the marker: a clean quit, or an update that restarts the app.
/// Neither a missing marker nor a removal failure reaches the user.
pub fn clean_exit(dir: &Path) {
    if let Err(error) = fs::remove_file(marker_path(dir)) {
        if error.kind() != std::io::ErrorKind::NotFound {
            log!("[emendo] marker-clean-failed error={}", short_error(&error));
        }
    }
}


#[cfg(test)]
mod tests {
    use super::{clean_exit, start, PreviousRun, MARKER_FILE};
    use crate::telemetry::TEST_LOCK;
    use std::sync::atomic::{AtomicUsize, Ordering};

    /// Each test drives its own directory, so parallel tests never see each
    /// other's markers.
    static TEST_DIR: AtomicUsize = AtomicUsize::new(0);

    fn fresh_dir() -> std::path::PathBuf {
        let n = TEST_DIR.fetch_add(1, Ordering::SeqCst);
        let dir = std::env::temp_dir().join(format!("emendo-marker-test-{}-{}", std::process::id(), n));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("create the test dir");
        dir
    }

    /// The marker tests log into the shared ring: hold the client tests' lock
    /// too, so a line from here can never land inside another test's
    /// breadcrumbs.
    fn locked() -> std::sync::MutexGuard<'static, ()> {
        TEST_LOCK.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    #[test]
    fn fresh_start_has_no_previous_run() {
        let _guard = locked();
        let dir = fresh_dir();
        assert_eq!(start(&dir, "0.1.0", 1_000), None);
        // The new marker is written even for a fresh start.
        let content = std::fs::read_to_string(dir.join(MARKER_FILE)).expect("the new marker is written");
        let marker: serde_json::Value = serde_json::from_str(&content).expect("the marker parses");
        assert_eq!(marker["version"], "0.1.0");
        assert_eq!(marker["started"], 1_000);
        assert_eq!(marker["pid"], std::process::id());
    }

    #[test]
    fn left_marker_is_reported_once() {
        let _guard = locked();
        let dir = fresh_dir();
        assert_eq!(start(&dir, "0.1.0", 1_000), None);
        let previous = start(&dir, "0.2.0", 2_000).expect("the second call sees the marker left behind");
        assert_eq!(previous.version, "0.1.0");
        assert_eq!(previous.started, 1_000);
        assert_eq!(previous.pid, std::process::id());
        // A clean exit removes the marker: the third call starts fresh.
        clean_exit(&dir);
        assert_eq!(start(&dir, "0.2.0", 3_000), None);
    }

    #[test]
    fn corrupt_marker_counts_as_previous_run_with_unknown_version() {
        let _guard = locked();
        let dir = fresh_dir();
        std::fs::write(dir.join(MARKER_FILE), "not json").expect("write a corrupt marker");
        let previous = start(&dir, "0.1.0", 1_000).expect("a corrupt marker is a previous run");
        assert_eq!(
            previous,
            PreviousRun { version: "unknown".to_string(), started: 0, pid: 0 }
        );
        // The stand-in does not survive: this run's own marker is written.
        let content = std::fs::read_to_string(dir.join(MARKER_FILE)).expect("the marker is written");
        let marker: serde_json::Value = serde_json::from_str(&content).expect("the marker parses");
        assert_eq!(marker["version"], "0.1.0");
    }
}
