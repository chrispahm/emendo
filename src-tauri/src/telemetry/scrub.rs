//! Scrubbing applied to log lines before they are sent anywhere.

/// Replace this machine's home directory with `~` (log lines contain paths).
#[allow(dead_code)] // Called by the report sending, added in a follow-up task.
pub fn home(text: &str) -> String {
    let Some(home) = home_dir() else {
        return text.to_string();
    };
    home_with(text, &home)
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
    use super::home_with;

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
}
