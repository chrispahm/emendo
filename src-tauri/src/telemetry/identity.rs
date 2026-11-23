//! The install ID: one UUID v4 per install, kept in `install-id` in the app's
//! config directory, so that this install's reports can be told apart and an
//! erasure request can find its events. No names, no e-mail addresses.

use std::fs;
use std::path::Path;

/// The file in the config directory that holds the install ID.
const INSTALL_ID_FILE: &str = "install-id";

/// The install ID: the contents of `dir/install-id` (trimmed), or a new
/// UUID v4 that is written there on first use. `dir` is the app config
/// directory and is created if it is missing; when the file cannot be
/// written, the empty string, so the telemetry goes on without an install
/// ID and the failure never reaches the user.
pub fn install_id(dir: &Path) -> String {
    let path = dir.join(INSTALL_ID_FILE);
    if let Ok(content) = fs::read_to_string(&path) {
        let id = content.trim();
        if !id.is_empty() {
            return id.to_string();
        }
    }
    let id = uuid::Uuid::new_v4().to_string();
    match fs::create_dir_all(dir).and_then(|()| fs::write(&path, &id)) {
        Ok(()) => id,
        Err(error) => {
            log!("[emendo] install-id-write-failed error={}", crate::telemetry::scrub::short_error(&error));
            String::new()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::install_id;
    use std::sync::atomic::{AtomicUsize, Ordering};

    /// Each test gets its own directory, so parallel tests never see each
    /// other's install ID.
    static TEST_DIR: AtomicUsize = AtomicUsize::new(0);

    fn fresh_dir() -> std::path::PathBuf {
        let n = TEST_DIR.fetch_add(1, Ordering::SeqCst);
        let dir = std::env::temp_dir().join(format!("emendo-identity-test-{}-{n}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("create the test dir");
        dir
    }

    #[test]
    fn install_id_is_stable() {
        let dir = fresh_dir();
        let first = install_id(&dir);
        let second = install_id(&dir);
        assert_eq!(first, second, "two calls must give the same install ID");
        let content = std::fs::read_to_string(dir.join("install-id")).expect("the install-id file");
        assert_eq!(content.len(), 36, "the file holds the 36-character UUID");
    }

    #[test]
    fn install_id_is_empty_when_it_cannot_be_written() {
        // A file where the directory must be: the install-id file cannot be
        // created, and the ID is empty rather than an error.
        let blocker = fresh_dir().join("install-id");
        std::fs::write(&blocker, "a file, not a directory").expect("write the blocker");
        assert_eq!(install_id(&blocker.join("inner")), "");
    }
}
