//! The error classes every failure site reports: the class words for a
//! failure, shared by the model calls, the languagetool request, the adapters
//! and the windows. The error string itself is never logged or sent; only
//! the class word is.

/// The class word for a JSON parse failure of a server's answer.
pub const JSON: &str = "json";
/// The class word for an answer that does not match the expected schema.
pub const SCHEMA: &str = "schema";
/// The class word for a local failure that has no other class.
pub const OTHER: &str = "other";

/// A class word for a reqwest error (the five classes the brief names).
/// Needs a live error, so there is no unit test for it: a reqwest error
/// cannot be constructed without a request.
pub fn of_reqwest(e: &reqwest::Error) -> &'static str {
    if e.is_timeout() {
        "timeout"
    } else if e.is_connect() {
        "connect"
    } else if e.is_status() {
        "status"
    } else if e.is_decode() {
        "decode"
    } else {
        "request"
    }
}

/// A class word for an HTTP status code ("http-4xx", "http-5xx").
/// Anything else keeps the class words the brief does not name: "http-other".
pub fn of_status(code: u16) -> String {
    match code {
        400..=499 => "http-4xx".to_string(),
        500..=599 => "http-5xx".to_string(),
        _ => "http-other".to_string(),
    }
}

/// A class word for an error string, read in memory here and never logged or
/// sent anywhere. The message is never included in the event.
pub fn of_message(e: &dyn std::fmt::Display) -> &'static str {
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

#[cfg(test)]
mod tests {
    use super::{of_message, of_status, JSON, SCHEMA, OTHER};

    #[test]
    fn classifies_status_codes() {
        assert_eq!(of_status(404), "http-4xx");
        assert_eq!(of_status(503), "http-5xx");
        assert_eq!(of_status(302), "http-other");
    }

    #[test]
    fn of_message_names_the_failure_without_the_message() {
        // The message is never logged: only the class word is.
        assert_eq!(of_message(&"error sending request for url (https://example.com)"), "connect");
        assert_eq!(of_message(&"request timed out"), "timeout");
        assert_eq!(of_message(&"server returned an error status (404 Not Found)"), "status");
        assert_eq!(of_message(&"invalid type: string at line 1 column 5"), "json");
        assert_eq!(of_message(&"error decoding response body"), "decode");
        assert_eq!(of_message(&"something unexpected"), "error");
        assert_eq!(of_message(&""), "error");
    }

    #[test]
    fn constants_are_the_brief_words() {
        assert_eq!(JSON, "json");
        assert_eq!(SCHEMA, "schema");
        assert_eq!(OTHER, "other");
    }
}
