//! Scrubbing applied to log lines before they are sent anywhere.

/// Replace this machine's home directory with `~` (log lines contain paths).
#[allow(dead_code)] // Called by the report sending, added in a follow-up task.
pub fn home(text: &str) -> String {
    let Some(home) = home_dir() else {
        return text.to_string();
    };
    home_with(text, &home)
}

/// A class word for a remote or user-derived error (timeout, connect, status,
/// decode, json, error). The message itself is read in memory here and never
/// logged or sent anywhere.
pub fn error_class(e: &dyn std::fmt::Display) -> &'static str {
    let text = e.to_string().to_ascii_lowercase();
    if text.contains("timeout") || text.contains("timed out") {
        "timeout"
    } else if text.contains("status") {
        "status"
    } else if text.contains("json")
        || text.contains("serde")
        || text.contains("invalid type")
        || text.contains("invalid value")
        || text.contains("unexpected token")
        || text.contains("expected value")
        || text.contains("missing field")
    {
        "json"
    } else if text.contains("connect")
        || text.contains("sending")
        || text.contains("dns")
        || text.contains("network")
        || text.contains("connection")
    {
        "connect"
    } else if text.contains("decod") || text.contains("deserial") || text.contains("parse") {
        "decode"
    } else {
        "error"
    }
}

/// The first line of an error's message, at most 200 characters.
/// Only for local errors (OS/file errors, window/material/Tauri errors,
/// shortcut registration): an error string that can carry remote or
/// user-derived text is not logged at all (the caller logs a status and a
/// class word instead).
pub fn short_error(e: &dyn std::fmt::Display) -> String {
    let text = e.to_string();
    let first_line = text.lines().next().unwrap_or("");
    first_line.chars().take(200).collect()
}

/// `$HOME` on Unix, `%USERPROFILE%` on Windows.
fn home_dir() -> Option<String> {
    #[cfg(windows)]
    {
        std::env::var("USERPROFILE").ok()
    }
    #[cfg(not(windows))]
    {
        std::env::var("HOME").ok()
    }
}

/// `home` with the home directory supplied, so the behaviour is testable
/// without touching the environment.
fn home_with(text: &str, home: &str) -> String {
    if home.is_empty() {
        return text.to_string();
    }
    let mut result = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(found) = rest.find(home) {
        // A path separator (or the end) closes the match, so `/Users/alice`
        // does not match inside `/Users/alice2`.
        let after = &rest[found + home.len()..];
        let ends_path = after.is_empty() || matches!(after.as_bytes()[0], b'/' | b'\\');
        result.push_str(&rest[..found]);
        if ends_path {
            result.push('~');
        } else {
            result.push_str(home);
        }
        rest = after;
    }
    result.push_str(rest);
    result
}

#[cfg(test)]
mod tests {
    use super::{error_class, home_with, short_error};

    #[test]
    fn home_dir_becomes_tilde() {
        // HOME is /Users/alice on macOS:
        assert_eq!(home_with("/Users/alice/x", "/Users/alice"), "~/x");
        // USERPROFILE is C:\Users\alice on Windows:
        assert_eq!(home_with(r"C:\Users\alice\x", r"C:\Users\alice"), r"~\x");
        // The home directory can also appear in the middle of a line:
        assert_eq!(home_with("opened /Users/alice/Documents/note.md", "/Users/alice"), "opened ~/Documents/note.md");
        // A directory that merely starts with it is left alone:
        assert_eq!(home_with("/Users/alice2/x", "/Users/alice"), "/Users/alice2/x");
    }

    #[test]
    fn error_class_names_the_failure_without_the_message() {
        // The message is never logged: only the class word is.
        assert_eq!(error_class(&"error sending request for url (https://example.com)"), "connect");
        assert_eq!(error_class(&"request timed out"), "timeout");
        assert_eq!(error_class(&"server returned an error status (404 Not Found)"), "status");
        assert_eq!(error_class(&"invalid type: string at line 1 column 5"), "json");
        assert_eq!(error_class(&"error decoding response body"), "decode");
        assert_eq!(error_class(&"something unexpected"), "error");
        assert_eq!(error_class(&""), "error");
    }

    #[test]
    fn short_error_keeps_first_line_and_200_chars() {
        // Only the first line survives.
        assert_eq!(short_error(&"first line\nsecond line with much more"), "first line");
        // At most 200 characters, even a long single line.
        assert_eq!(short_error(&"x".repeat(500)), "x".repeat(200));
        // 200 characters, not 200 bytes: multi-byte characters count once.
        assert_eq!(short_error(&"é".repeat(300)), "é".repeat(200));
        // An empty message stays empty.
        assert_eq!(short_error(&""), "");
        // A short message is untouched.
        assert_eq!(short_error(&"a short one"), "a short one");
    }
}
