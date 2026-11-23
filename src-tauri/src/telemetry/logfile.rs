//! The app's log file `emendo.log` (rotated to `emendo.log.1` at 5 MB) and
//! the ring of the last 200 lines, kept in memory so a report can send them
//! as breadcrumbs.

use std::collections::VecDeque;
use std::fs::{self, File, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};

/// The log file and its rotated predecessor.
const LOG_NAME: &str = "emendo.log";
const ROTATED_LOG_NAME: &str = "emendo.log.1";

/// Rotate the file on the write that would grow it past this many bytes.
const MAX_LOG_BYTES: u64 = 5 * 1024 * 1024;

/// How many lines `recent()` keeps, oldest first.
const RING_CAPACITY: usize = 200;

struct Log {
    /// The last lines, oldest first; full at `RING_CAPACITY`.
    ring: VecDeque<String>,
    dir: Option<PathBuf>,
    file: Option<File>,
    /// The current file's length in bytes; `0` while `file` is `None`.
    size: u64,
}

static LOG: OnceLock<Mutex<Log>> = OnceLock::new();

fn state() -> &'static Mutex<Log> {
    LOG.get_or_init(|| {
        Mutex::new(Log {
            ring: VecDeque::new(),
            dir: None,
            file: None,
            size: 0,
        })
    })
}

/// Open `dir/emendo.log` for appending and flush the lines that were
/// collected before this call. A second call does nothing.
pub fn init(dir: &Path) {
    let mut state = state().lock().expect("log state mutex poisoned");
    if state.file.is_some() {
        return;
    }
    let _ = fs::create_dir_all(dir);
    let path = dir.join(LOG_NAME);
    let Ok(mut file) = OpenOptions::new().create(true).append(true).open(&path) else {
        eprintln!("[emendo] log-file-open-failed path={}", path.display());
        return;
    };
    for line in state.ring.iter() {
        if writeln!(file, "{line}").is_err() {
            eprintln!("[emendo] log-file-write-failed path={}", path.display());
            break;
        }
    }
    state.dir = Some(dir.to_path_buf());
    state.size = file.metadata().map(|meta| meta.len()).unwrap_or(0);
    state.file = Some(file);
}

/// Append a line to the log file and the ring. Before `init` the line only
/// reaches the ring, which `init` then flushes to the file.
pub fn write_line(line: &str) {
    let mut state = state().lock().expect("log state mutex poisoned");
    state.ring.push_back(line.to_string());
    if state.ring.len() > RING_CAPACITY {
        state.ring.pop_front();
    }
    if state.file.is_none() {
        return;
    }
    let bytes = line.len() as u64 + 1;
    if state.size + bytes > MAX_LOG_BYTES {
        rotate(&mut state);
    }
    let Some(file) = state.file.as_mut() else {
        return;
    };
    match writeln!(file, "{line}") {
        Ok(()) => state.size += bytes,
        Err(error) => {
            eprintln!("[emendo] log-file-write-failed error={error}");
            state.file = None;
        }
    }
}

/// The last up-to-200 lines, oldest first.
#[allow(dead_code)] // Called by the report sending, added in a follow-up task.
pub fn recent() -> Vec<String> {
    let state = state().lock().expect("log state mutex poisoned");
    state.ring.iter().cloned().collect()
}

/// The last `max` lines of `dir/emendo.log`, to be read before this run
/// writes to it. Missing or empty file: no lines.
#[allow(dead_code)] // Called by the report sending, added in a follow-up task.
pub fn previous_tail(dir: &Path, max: usize) -> Vec<String> {
    let Ok(content) = fs::read_to_string(dir.join(LOG_NAME)) else {
        return Vec::new();
    };
    content.lines().rev().take(max).collect::<Vec<_>>().into_iter().rev().map(String::from).collect()
}

/// Move the current file to `emendo.log.1` and start a new one. The
/// predecessor is replaced, so there is never an `emendo.log.2`.
fn rotate(state: &mut Log) {
    let Some(dir) = state.dir.as_ref() else {
        return;
    };
    let current = dir.join(LOG_NAME);
    let rotated = dir.join(ROTATED_LOG_NAME);
    state.file = None;
    state.size = 0;
    let _ = fs::remove_file(&rotated);
    if fs::rename(&current, &rotated).is_err() {
        eprintln!("[emendo] log-rotate-failed path={}", current.display());
        return;
    }
    match OpenOptions::new().create(true).append(true).open(&current) {
        Ok(file) => state.file = Some(file),
        Err(error) => eprintln!(
            "[emendo] log-file-open-failed path={} error={error}",
            current.display()
        ),
    }
}

#[cfg(test)]
mod tests {
    use super::{init, previous_tail, recent, write_line, Log, PathBuf, state};
    use std::fmt::Write;
    use std::sync::atomic::{AtomicUsize, Ordering};

    /// All the tests share the process-wide log state, so they run one at a
    /// time and each starts from a clean one.
    static TEST_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

    static TEST_DIR: AtomicUsize = AtomicUsize::new(0);

    fn fresh_dir() -> PathBuf {
        let n = TEST_DIR.fetch_add(1, Ordering::SeqCst);
        let dir = std::env::temp_dir().join(format!("emendo-logfile-test-{}-{n}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("create the test dir");
        dir
    }

    fn reset_state() {
        let mut state = state().lock().expect("log state mutex poisoned");
        *state = Log {
            ring: std::collections::VecDeque::new(),
            dir: None,
            file: None,
            size: 0,
        };
    }

    #[test]
    fn rotates_at_five_megabytes() {
        let _guard = TEST_LOCK.lock().expect("test lock poisoned");
        reset_state();
        let dir = fresh_dir();
        init(&dir);
        let line = format!("line-{}", "x".repeat(4096));
        for _ in 0..1281 {
            write_line(&line);
        }
        let current = dir.join("emendo.log");
        let rotated = dir.join("emendo.log.1");
        let doubled = dir.join("emendo.log.2");
        assert!(rotated.exists(), "emendo.log.1 is missing after writing past 5 MB");
        assert!(!doubled.exists(), "emendo.log.2 must not exist");
        let current_len = std::fs::metadata(&current).expect("emendo.log").len();
        let rotated_len = std::fs::metadata(&rotated).expect("emendo.log.1").len();
        assert!(
            rotated_len <= 5 * 1024 * 1024,
            "the rotated file is {rotated_len} bytes, more than 5 MB"
        );
        assert!(
            current_len < rotated_len,
            "the new emendo.log ({current_len} bytes) should be smaller than the rotated one ({rotated_len} bytes)"
        );
    }

    #[test]
    fn ring_keeps_last_200_lines() {
        let _guard = TEST_LOCK.lock().expect("test lock poisoned");
        reset_state();
        let dir = fresh_dir();
        init(&dir);
        for i in 1..=250 {
            write_line(&format!("line-{i}"));
        }
        let recent = recent();
        assert_eq!(recent.len(), 200, "the ring must keep 200 lines");
        assert_eq!(recent.first().map(String::as_str), Some("line-51"), "the oldest kept line must be line 51");
        assert_eq!(recent.last().map(String::as_str), Some("line-250"), "the newest kept line must be line 250");
    }

    #[test]
    fn lines_before_init_reach_the_file() {
        let _guard = TEST_LOCK.lock().expect("test lock poisoned");
        reset_state();
        let dir = fresh_dir();
        write_line("[emendo] a line written before init");
        init(&dir);
        let content = std::fs::read_to_string(dir.join("emendo.log")).expect("emendo.log");
        assert!(
            content.contains("[emendo] a line written before init"),
            "the buffered line is not in the file: {content:?}"
        );
    }

    #[test]
    fn previous_tail_reads_the_last_lines() {
        let _guard = TEST_LOCK.lock().expect("test lock poisoned");
        let dir = fresh_dir();
        let mut content = String::new();
        for i in 1..=10 {
            writeln!(content, "line-{i}").expect("write to the String");
        }
        std::fs::write(dir.join("emendo.log"), content).expect("write emendo.log");
        assert_eq!(previous_tail(&dir, 3), vec!["line-8", "line-9", "line-10"]);
        assert_eq!(previous_tail(&fresh_dir(), 3), Vec::<String>::new());
    }
}
