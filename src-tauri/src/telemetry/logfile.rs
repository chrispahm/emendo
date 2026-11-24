//! The app's log file `emendo.log` (rotated to `emendo.log.1` at 5 MB) and
//! the ring of the last 200 lines, kept in memory so a report can send them
//! as breadcrumbs.

use std::collections::VecDeque;
use std::fs::{self, File, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard, OnceLock, PoisonError};

/// The log file and its rotated predecessor.
const LOG_NAME: &str = "emendo.log";
const ROTATED_LOG_NAME: &str = "emendo.log.1";

/// Rotate the file on the write that would grow it past this many bytes.
const MAX_LOG_BYTES: u64 = 5 * 1024 * 1024;

/// How many lines `recent()` keeps, oldest first.
const RING_CAPACITY: usize = 200;

/// The log state: the ring of recent lines and the open log file.
struct Log {
    /// The last lines, oldest first; full at `RING_CAPACITY`.
    ring: VecDeque<String>,
    dir: Option<PathBuf>,
    file: Option<File>,
    /// The current file's length in bytes; `0` while `file` is `None`.
    size: u64,
}

impl Log {
    fn new() -> Self {
        Log {
            ring: VecDeque::new(),
            dir: None,
            file: None,
            size: 0,
        }
    }

    /// Open `dir/emendo.log` for appending and flush the lines that were
    /// collected before this call. A second call does nothing.
    fn init(&mut self, dir: &Path) {
        if self.file.is_some() {
            return;
        }
        let _ = fs::create_dir_all(dir);
        let path = dir.join(LOG_NAME);
        let Ok(mut file) = OpenOptions::new().create(true).append(true).open(&path) else {
            eprintln!("[emendo] log-file-open-failed path={}", path.display());
            return;
        };
        for line in self.ring.iter() {
            if writeln!(file, "{line}").is_err() {
                eprintln!("[emendo] log-file-write-failed path={}", path.display());
                break;
            }
        }
        self.dir = Some(dir.to_path_buf());
        self.size = file.metadata().map(|meta| meta.len()).unwrap_or(0);
        self.file = Some(file);
    }

    /// Append a line to the log file and the ring. Before `init` the line
    /// only reaches the ring, which `init` then flushes to the file.
    fn write_line(&mut self, line: &str) {
        self.ring.push_back(line.to_string());
        if self.ring.len() > RING_CAPACITY {
            self.ring.pop_front();
        }
        if self.file.is_none() {
            return;
        }
        let bytes = line.len() as u64 + 1;
        if self.size + bytes > MAX_LOG_BYTES {
            self.rotate();
        }
        let Some(file) = self.file.as_mut() else {
            return;
        };
        match writeln!(file, "{line}") {
            Ok(()) => self.size += bytes,
            Err(error) => {
                eprintln!("[emendo] log-file-write-failed error={error}");
                self.file = None;
            }
        }
    }

    /// The last up-to-200 lines, oldest first.
    fn recent(&self) -> Vec<String> {
        self.ring.iter().cloned().collect()
    }

    /// Move the current file to `emendo.log.1` and start a new one. The
    /// predecessor is replaced, so there is never an `emendo.log.2`.
    fn rotate(&mut self) {
        let Some(dir) = self.dir.as_ref() else {
            return;
        };
        let current = dir.join(LOG_NAME);
        let rotated = dir.join(ROTATED_LOG_NAME);
        self.file = None;
        self.size = 0;
        let _ = fs::remove_file(&rotated);
        if fs::rename(&current, &rotated).is_err() {
            eprintln!("[emendo] log-rotate-failed path={}", current.display());
            return;
        }
        match OpenOptions::new().create(true).append(true).open(&current) {
            Ok(file) => self.file = Some(file),
            Err(error) => eprintln!(
                "[emendo] log-file-open-failed path={} error={error}",
                current.display()
            ),
        }
    }
}

static LOG: OnceLock<Mutex<Log>> = OnceLock::new();

/// The process-wide log state. A poisoned lock means the previous holder
/// panicked mid-write; take over its state instead of panicking a second
/// time, because `log!` also runs from the panic hook.
fn state() -> MutexGuard<'static, Log> {
    LOG.get_or_init(|| Mutex::new(Log::new())).lock().unwrap_or_else(PoisonError::into_inner)
}

/// Open `dir/emendo.log` on the process-wide log state.
pub fn init(dir: &Path) {
    state().init(dir);
}

/// Append a line to the process-wide log state.
pub fn write_line(line: &str) {
    state().write_line(line);
}

/// The last up-to-200 lines of the process-wide log state, oldest first.
pub fn recent() -> Vec<String> {
    state().recent()
}

/// The last `max` lines of `dir/emendo.log`, to be read before this run
/// writes to it. Missing or empty file: no lines.
pub fn previous_tail(dir: &Path, max: usize) -> Vec<String> {
    let Ok(content) = fs::read_to_string(dir.join(LOG_NAME)) else {
        return Vec::new();
    };
    content.lines().rev().take(max).collect::<Vec<_>>().into_iter().rev().map(String::from).collect()
}

/// The modification time of `dir/emendo.log` in seconds since the epoch —
/// the last line of the previous run, which is what the uptime is derived
/// from. Missing or unreadable: `None`.
pub fn previous_mtime(dir: &Path) -> Option<u64> {
    let modified = fs::metadata(dir.join(LOG_NAME)).ok()?.modified().ok()?;
    modified.duration_since(std::time::UNIX_EPOCH).ok().map(|d| d.as_secs())
}

#[cfg(test)]
mod tests {
    use super::{previous_mtime, previous_tail, Log, PathBuf};
    use std::fmt::Write;
    use std::sync::atomic::{AtomicUsize, Ordering};

    /// Each test drives its own `Log` in its own dir, so it never sees lines
    /// written by other tests; the counter keeps the dirs apart in a process.
    static TEST_DIR: AtomicUsize = AtomicUsize::new(0);

    fn fresh_dir() -> PathBuf {
        let n = TEST_DIR.fetch_add(1, Ordering::SeqCst);
        let dir = std::env::temp_dir().join(format!("emendo-logfile-test-{}-{n}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("create the test dir");
        dir
    }

    #[test]
    fn rotates_at_five_megabytes() {
        let mut log = Log::new();
        let dir = fresh_dir();
        log.init(&dir);
        let line = format!("line-{}", "x".repeat(4096));
        for _ in 0..1281 {
            log.write_line(&line);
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
        let mut log = Log::new();
        let dir = fresh_dir();
        log.init(&dir);
        for i in 1..=250 {
            log.write_line(&format!("line-{i}"));
        }
        let recent = log.recent();
        assert_eq!(recent.len(), 200, "the ring must keep 200 lines");
        assert_eq!(recent.first().map(String::as_str), Some("line-51"), "the oldest kept line must be line 51");
        assert_eq!(recent.last().map(String::as_str), Some("line-250"), "the newest kept line must be line 250");
    }

    #[test]
    fn lines_before_init_reach_the_file() {
        let mut log = Log::new();
        let dir = fresh_dir();
        log.write_line("[emendo] a line written before init");
        log.init(&dir);
        let content = std::fs::read_to_string(dir.join("emendo.log")).expect("emendo.log");
        assert!(
            content.contains("[emendo] a line written before init"),
            "the buffered line is not in the file: {content:?}"
        );
    }

    #[test]
    fn previous_tail_reads_the_last_lines() {
        let dir = fresh_dir();
        let mut content = String::new();
        for i in 1..=10 {
            writeln!(content, "line-{i}").expect("write to the String");
        }
        std::fs::write(dir.join("emendo.log"), content).expect("write emendo.log");
        assert_eq!(previous_tail(&dir, 3), vec!["line-8", "line-9", "line-10"]);
        assert_eq!(previous_tail(&fresh_dir(), 3), Vec::<String>::new());
    }

    #[test]
    fn previous_mtime_reads_the_file() {
        let dir = fresh_dir();
        assert_eq!(previous_mtime(&dir), None, "a missing file has no modification time");
        std::fs::write(dir.join("emendo.log"), "line").expect("write emendo.log");
        let mtime = previous_mtime(&dir).expect("the file has a modification time");
        let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_secs();
        assert!(mtime <= now && mtime > now - 60, "the mtime is the file's own: {mtime} (now {now})");
    }
}
