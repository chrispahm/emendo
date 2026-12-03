//! The sentry client: one client per effective configuration, with every
//! event gated by the consent filter. The client is bound once (in `setup`)
//! and re-initialised on every settings save that changes the URL or a
//! switch.

use std::borrow::Cow;
use std::collections::BTreeMap;
use std::sync::{Arc, Mutex, MutexGuard, OnceLock, PoisonError};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use serde_json::json;
use sentry::protocol::{Breadcrumb, Event, Level, Map, Values, User};
use sentry::types::{random_uuid, Dsn, Uuid};

use crate::telemetry::filter::{allowed, current, set_consent, Admit, Consent, EventClass, RateLimit};
use crate::telemetry::logfile;
use crate::telemetry::scrub;

/// The guard of the bound client. Kept alive so the events are drained on
/// shutdown; `configure` drops the old one with the flush timeout.
static GUARD: OnceLock<Mutex<Option<sentry::ClientInitGuard>>> = OnceLock::new();

/// The install ID of this install, sent as `user.id`.
static INSTALL_ID: OnceLock<Mutex<Option<String>>> = OnceLock::new();

/// The persistent tags, written through `set_tag` and merged into every event
/// this client builds.
static TAGS: OnceLock<Mutex<BTreeMap<String, String>>> = OnceLock::new();

/// The process-wide rate limit of error events: one limit per install, not
/// per client, so it survives `configure`.
static RATE_LIMIT: OnceLock<Mutex<RateLimit>> = OnceLock::new();

/// The injectable test clock; see `set_now_for_tests`.
#[cfg(test)]
static TEST_NOW: OnceLock<Mutex<Option<u64>>> = OnceLock::new();

fn guard() -> MutexGuard<'static, Option<sentry::ClientInitGuard>> {
    GUARD.get_or_init(|| Mutex::new(None)).lock().unwrap_or_else(PoisonError::into_inner)
}

fn install_id_slot() -> MutexGuard<'static, Option<String>> {
    INSTALL_ID.get_or_init(|| Mutex::new(None)).lock().unwrap_or_else(PoisonError::into_inner)
}

fn tags_slot() -> MutexGuard<'static, BTreeMap<String, String>> {
    TAGS.get_or_init(|| Mutex::new(BTreeMap::new())).lock().unwrap_or_else(PoisonError::into_inner)
}

fn rate_limit_slot() -> MutexGuard<'static, RateLimit> {
    RATE_LIMIT.get_or_init(|| Mutex::new(RateLimit::default())).lock().unwrap_or_else(PoisonError::into_inner)
}

fn now_secs() -> u64 {
    #[cfg(test)]
    if let Some(secs) = *TEST_NOW.get_or_init(|| Mutex::new(None)).lock().unwrap_or_else(PoisonError::into_inner) {
        return secs;
    }
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or_default()
}

/// The user the event carries: the install ID, or no user at all.
fn user() -> Option<User> {
    let id = install_id_slot().clone().unwrap_or_default();
    if id.trim().is_empty() {
        None
    } else {
        Some(User {
            id: Some(id),
            ..Default::default()
        })
    }
}

/// The persistent tags, merged into the event; `kind` (set per event) wins.
fn event_tags(kind: &str) -> Map<String, String> {
    let mut tags: Map<String, String> = tags_slot().clone().into();
    tags.insert("kind".to_string(), kind.to_string());
    tags
}

/// The breadcrumbs from the given lines, home-scrubbed.
fn breadcrumbs_from(lines: Vec<String>) -> Values<Breadcrumb> {
    lines
        .into_iter()
        .map(|line| Breadcrumb {
            timestamp: SystemTime::now(),
            ty: "default".to_string(),
            category: None,
            level: Level::Info,
            message: Some(scrub::home(&line)),
            data: Map::default(),
        })
        .collect()
}

/// The breadcrumbs the error carries: the recent log lines, home-scrubbed.
fn recent_breadcrumbs() -> Values<Breadcrumb> {
    breadcrumbs_from(logfile::recent())
}

/// `{kind, class}` for an error.
fn error_fingerprint(kind: &str, class: &str) -> Cow<'static, [Cow<'static, str>]> {
    Cow::Owned(vec![Cow::Owned(kind.to_string()), Cow::Owned(class.to_string())])
}

/// `{kind, source, category, outcome}` for an extended event, missing parts
/// dropped.
fn extended_fingerprint(kind: &str, data: &serde_json::Value) -> Cow<'static, [Cow<'static, str>]> {
    let mut parts = vec![Cow::Owned(kind.to_string())];
    if let Some(object) = data.as_object() {
        for key in ["source", "category", "outcome"] {
            if let Some(part) = object.get(key).and_then(|value| value.as_str()) {
                parts.push(Cow::Owned(part.to_string()));
            }
        }
    }
    Cow::Owned(parts)
}

/// The event's title in GlitchTip, made from its fingerprint parts only —
/// `kind: class` or `kind: source/category/outcome` — so it carries nothing
/// the fingerprint does not (no free text). Without it, every issue is
/// "<untitled>".
fn title(fingerprint: &[Cow<'static, str>]) -> Option<String> {
    let (kind, rest) = fingerprint.split_first()?;
    if rest.is_empty() {
        return Some(kind.to_string());
    }
    let rest: Vec<&str> = rest.iter().map(|part| part.as_ref()).collect();
    Some(format!("{kind}: {}", rest.join("/")))
}

fn scrub_value(value: &mut serde_json::Value) {
    match value {
        serde_json::Value::String(text) => *text = scrub::home(text),
        serde_json::Value::Array(items) => items.iter_mut().for_each(scrub_value),
        serde_json::Value::Object(object) => object.values_mut().for_each(scrub_value),
        _ => {}
    }
}

fn scrub_extra(extra: &mut Map<String, serde_json::Value>) {
    for value in extra.values_mut() {
        scrub_value(value);
    }
}

/// The single gate, applied by `before_send` to every event (SDK-captured
/// panics included): the consent filter, the error rate limit, the current
/// persistent tags, the privacy scrub, the no-host/no-IP rule, and the install ID as the last part of
/// every fingerprint.
fn gate_and_scrub(mut event: Event<'static>) -> Option<Event<'static>> {
    let class = match event.tags.get("kind").map(String::as_str) {
        Some("deletion-request") => EventClass::DeletionRequest,
        Some(USER_REPORT_KIND) => EventClass::UserReport,
        _ if event.level == Level::Info => EventClass::Extended,
        _ => EventClass::Error,
    };
    let consent = current();
    // An unparsable URL sends nothing either, however the switches say.
    if consent.url.trim().parse::<Dsn>().is_err() || !allowed(&consent, class) {
        return None;
    }
    if class == EventClass::Error || class == EventClass::UserReport {
        let kind = event.tags.get("kind").cloned().unwrap_or_default();
        let mut limit = rate_limit_slot();
        match limit.admit(&kind, now_secs()) {
            Admit::Drop => return None,
            Admit::Send { dropped_before } => {
                if dropped_before > 0 {
                    event.extra.insert("dropped_before".to_string(), json!(dropped_before));
                }
            }
        }
        // The SDK's own events (panics) carry no breadcrumbs: give them the
        // recent log lines, the same way `error` does. An event built by this
        // module carries its own breadcrumbs — or none on purpose.
        if !event.tags.contains_key("kind") && event.breadcrumbs.is_empty() {
            event.breadcrumbs = recent_breadcrumbs();
        }
    }
    // The persistent tags as set_tag last wrote them, over the scope's:
    // sentry keeps a scope per thread, copied when the thread first sends,
    // and the scope's tags win over the event's. A thread that sends rarely
    // would otherwise report the app it saw first (on Windows, the monitor
    // thread sets `app`, other threads send).
    for (key, value) in tags_slot().clone() {
        event.tags.insert(key, value);
    }
    // Scrub the message and the string values of extra.
    if let Some(message) = &mut event.message {
        *message = scrub::home(message);
    }
    scrub_extra(&mut event.extra);
    // The panic message never leaves the machine without extended feedback.
    let extended = current().extended;
    for exception in event.exception.iter_mut() {
        if extended {
            if let Some(value) = &mut exception.value {
                *value = scrub::home(value);
            }
        } else {
            exception.value = Some("(panic message removed)".to_string());
        }
    }
    // The example a user sends on purpose carries what its preview showed
    // (and the install ID, for erasure): no app, model or device details.
    if class == EventClass::UserReport {
        event.tags.retain(|key, _| key == "kind");
        event.contexts.clear();
    }
    // No host, no IP.
    event.server_name = None;
    if let Some(user) = &mut event.user {
        user.ip_address = None;
    }
    // Every event of one install must stay in issues of that install alone:
    // deleting an install's issues (by its user.id tag) then deletes its
    // events and no other install's. The install ID is the last part of
    // every fingerprint; an event without one of its own gets the SDK
    // default marker first. With an empty install ID nothing is appended.
    let install_id = install_id_slot().clone().unwrap_or_default();
    if !install_id.trim().is_empty() {
        let mut parts: Vec<Cow<'static, str>> = event.fingerprint.iter().cloned().collect();
        if parts.is_empty() {
            parts.push(Cow::Owned("{{ default }}".to_string()));
        }
        parts.push(Cow::Owned(install_id));
        event.fingerprint = Cow::Owned(parts);
    }
    Some(event)
}

/// The options the client is built from: the given DSN, the release, no
/// default PII, no server name, and the gate in `before_send`. Shared with
/// the tests so they exercise the same configuration.
fn client_options(dsn: Dsn, release: &str) -> sentry::ClientOptions {
    let mut options = sentry::ClientOptions {
        dsn: Some(dsn),
        release: Some(Cow::Owned(release.to_string())),
        send_default_pii: false,
        server_name: None,
        shutdown_timeout: Duration::from_secs(2),
        ..Default::default()
    };
    options.before_send = Some(Arc::new(gate_and_scrub));
    options
}

/// Binds (or re-binds) the client. The old client is dropped first, with the
/// flush timeout. An empty or unparsable URL keeps the client off and logs a
/// line — a telemetry failure never reaches the user.
pub fn configure(consent: Consent, install_id: &str, release: &str) {
    // In tests the real client is never created (see below), so this is a
    // no-op there; it never runs while unwinding from a test panic.
    let _old = guard().take();
    set_consent(consent.clone());
    *install_id_slot() = Some(install_id.to_string());

    let url = consent.url.trim();
    if url.is_empty() {
        log!("[emendo] telemetry-client-disabled reason=empty-url");
        return;
    }
    let Ok(dsn) = url.parse::<Dsn>() else {
        log!("[emendo] telemetry-client-disabled reason=invalid-url");
        return;
    };
    #[cfg(not(test))]
    {
        let options = client_options(dsn, release);
        let new_guard = sentry::init(options);
        sentry::configure_scope(|scope| {
            scope.set_user(if install_id.trim().is_empty() {
                None
            } else {
                Some(User {
                    id: Some(install_id.to_string()),
                    ..Default::default()
                })
            });
            // A re-bind must not drop the tags set through set_tag.
            for (key, value) in tags_slot().clone() {
                scope.set_tag(&key, &value);
            }
        });
        *guard() = Some(new_guard);
    }
    #[cfg(test)]
    let _ = dsn;
}

/// Sets a persistent tag (`app`, `field_role`, `languagetool`, `model`,
/// `prompt`, `ui_language`) for every event this client builds, and on the
/// scope for SDK-captured events.
pub fn set_tag(key: &str, value: &str) {
    tags_slot().insert(key.to_string(), value.to_string());
    sentry::configure_scope(|scope| {
        scope.set_tag(key, value);
    });
}

/// The event every `error` sends: level error, `tags.kind`, the `{kind,
/// class}` fingerprint, the given breadcrumbs, the fields as extra. The
/// breadcrumb source is the only difference between the two `error`s.
fn error_event(kind: &str, class: &str, fields: &[(&str, serde_json::Value)], breadcrumbs: Values<Breadcrumb>, level: Level) -> Event<'static> {
    let mut extra: Map<String, serde_json::Value> = Map::default();
    for (key, value) in fields {
        extra.insert(key.to_string(), value.clone());
    }
    let fingerprint = error_fingerprint(kind, class);
    Event {
        event_id: random_uuid(),
        level,
        message: title(&fingerprint),
        fingerprint,
        tags: event_tags(kind),
        breadcrumbs,
        extra,
        user: user(),
        ..Default::default()
    }
}

/// Sends one of the error-class events: the kind's level is `Error` or
/// `Warning` (the consent switch and the rate limit see both as the Error
/// class — only the Info level is the extended class).
fn send_event(kind: &str, class: &str, fields: &[(&str, serde_json::Value)], breadcrumbs: Values<Breadcrumb>, level: Level) {
    let _ = sentry::capture_event(error_event(kind, class, fields, breadcrumbs, level));
}

/// Sends an error event: level error, `tags.kind`, `{kind, class}` fingerprint,
/// the recent log lines as breadcrumbs, the fields as extra.
pub fn error(kind: &str, class: &str, fields: &[(&str, serde_json::Value)]) {
    send_event(kind, class, fields, recent_breadcrumbs(), Level::Error);
}

/// Sends an error event, with the caller's lines as the breadcrumbs instead of
/// the recent log lines (the previous run's tail, for the unexpected-exit
/// report). The lines get `scrub::home`, the same as the recent lines do.
pub fn error_with_breadcrumbs(kind: &str, class: &str, fields: &[(&str, serde_json::Value)], lines: Vec<String>) {
    send_event(kind, class, fields, breadcrumbs_from(lines), Level::Error);
}

/// Sends a warning-level event: the same class, fingerprint, gate and rate
/// limit as an error event (only the level differs) — the level the brief
/// wants for `dropped-issues`.
pub fn warning(kind: &str, class: &str, fields: &[(&str, serde_json::Value)]) {
    send_event(kind, class, fields, recent_breadcrumbs(), Level::Warning);
}

/// Sends an extended event: level info, `tags.kind`,
/// `{kind, source, category, outcome}` fingerprint (missing parts dropped),
/// the data as extra. No breadcrumbs.
pub fn extended(kind: &str, data: serde_json::Value) {
    let _ = sentry::capture_event(extended_event(kind, &data));
}

/// The kind of the example a user sends on purpose.
pub const USER_REPORT_KIND: &str = "wrong-suggestion-report";

/// Sends the example a user chose to send: built like an extended event,
/// but classed `UserReport` by its kind, so only the URL is needed — and
/// rate-limited like an error.
pub fn user_report(kind: &str, data: serde_json::Value) {
    let _ = sentry::capture_event(extended_event(kind, &data));
}

/// The event `extended` sends.
fn extended_event(kind: &str, data: &serde_json::Value) -> Event<'static> {
    let mut extra: Map<String, serde_json::Value> = Map::default();
    if let serde_json::Value::Object(object) = data {
        for (key, value) in object {
            extra.insert(key.clone(), value.clone());
        }
    }
    let fingerprint = extended_fingerprint(kind, data);
    Event {
        event_id: random_uuid(),
        level: Level::Info,
        message: title(&fingerprint),
        fingerprint,
        tags: event_tags(kind),
        extra,
        user: user(),
        ..Default::default()
    }
}

/// Drains the client's queue: the queued events are sent, waiting up to
/// `timeout` at most. A no-op without a client (telemetry off or unparsable
/// URL).
pub fn flush(timeout: Duration) {
    if let Some(client) = sentry::Hub::current().client() {
        client.flush(Some(timeout));
    }
}

/// Sends the erasure request: install ID only, no switch of its own. Returns
/// whether it was sent.
pub fn deletion_request() -> bool {
    let event = Event {
        event_id: random_uuid(),
        level: Level::Info,
        tags: event_tags("deletion-request"),
        user: user(),
        ..Default::default()
    };
    sentry::capture_event(event) != Uuid::nil()
}

#[cfg(test)]
pub(crate) fn reset_rate_limit_for_tests() {
    *rate_limit_slot() = RateLimit::default();
}

#[cfg(test)]
pub(crate) fn set_now_for_tests(secs: u64) {
    *TEST_NOW.get_or_init(|| Mutex::new(None)).lock().unwrap_or_else(PoisonError::into_inner) = Some(secs);
}

#[cfg(test)]
pub(crate) fn clear_now_for_tests() {
    *TEST_NOW.get_or_init(|| Mutex::new(None)).lock().unwrap_or_else(PoisonError::into_inner) = None;
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::telemetry::filter::set_consent;
    use crate::telemetry::TEST_LOCK;
    use serde_json::json;
    use sentry::protocol::Level;
    use sentry::test::with_captured_events_options;

    /// The URL of the GlitchTip server used in the tests. No event ever
    /// leaves the machine in a test: the capture swaps the transport.
    const TEST_URL: &str = "https://key@git.example.org/glitchtip/1";

    /// The consent a test needs: the URL set, the switches as given.
    fn consent(errors: bool, extended: bool) -> Consent {
        Consent {
            url: TEST_URL.to_string(),
            errors,
            extended,
        }
    }

    /// The consent with no URL: nothing is sent.
    fn consent_off() -> Consent {
        Consent {
            url: String::new(),
            errors: false,
            extended: false,
        }
    }

    /// The test lock, held for the whole test so the process-wide state
    /// (consent, the bound hub, the rate limit, the log ring) is not shared
    /// with other client tests.
    fn locked() -> MutexGuard<'static, ()> {
        TEST_LOCK.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// The options a test client is built from: the same as production's,
    /// with the default integrations applied by the test helper manually
    /// (it does not call `apply_defaults`).
    fn test_options() -> sentry::ClientOptions {
        let mut options = client_options(TEST_URL.parse().expect("the test DSN parses"), "0.1.0");
        options.environment = Some(Cow::Owned("test".to_string()));
        let mut options = sentry::apply_defaults(options);
        options.http_proxy = None;
        options.https_proxy = None;
        options
    }

    /// Run `f` with events captured (never sent) and return the captured
    /// events. The helper binds a fresh client on a temporary hub for the
    /// duration of `f`, so the test never sends to the real server.
    fn captured(f: impl FnOnce()) -> Vec<Event<'static>> {
        with_captured_events_options(f, test_options())
    }

    /// Leave the client off again, whatever happens.
    struct ClientOff;
    impl Drop for ClientOff {
        fn drop(&mut self) {
            configure(consent_off(), "", "");
        }
    }

    /// An extended event's data, with the JSON built by hand so the tests do
    /// not need to spell out the object syntax.
    fn suggestion_data(outcome: &str) -> serde_json::Value {
        let mut data = serde_json::Map::new();
        data.insert("segment".to_string(), json!("Geheimer Satz"));
        data.insert("source".to_string(), json!("llm"));
        data.insert("category".to_string(), json!("spelling"));
        data.insert("outcome".to_string(), json!(outcome));
        serde_json::Value::Object(data)
    }

    #[test]
    fn error_event_has_tags_breadcrumbs_and_no_ip() {
        let _guard = locked();
        let _off = ClientOff;
        reset_rate_limit_for_tests();
        configure(consent(true, false), "test-install-id", "0.1.0");
        log!("[emendo] the first line");
        log!("[emendo] the second line");
        log!("[emendo] the third line");
        let events = captured(|| {
            error("model-request", "timeout", &[("status", json!(0))]);
        });
        assert_eq!(events.len(), 1, "exactly one event, captured: {events:?}");
        let event = &events[0];
        assert_eq!(event.level, Level::Error);
        assert_eq!(event.tags.get("kind").map(String::as_str), Some("model-request"));
        let messages: Vec<&str> = event.breadcrumbs.iter().filter_map(|b| b.message.as_deref()).collect();
        assert!(messages.len() >= 3, "at least three breadcrumbs, got {}", messages.len());
        let last_three = &messages[messages.len() - 3..];
        assert!(last_three[0].ends_with("[emendo] the first line"), "last 3: {last_three:?}");
        assert!(last_three[1].ends_with("[emendo] the second line"), "last 3: {last_three:?}");
        assert!(last_three[2].ends_with("[emendo] the third line"), "last 3: {last_three:?}");
        assert_eq!(
            event.fingerprint.iter().map(|part| part.as_ref()).collect::<Vec<_>>(),
            vec!["model-request", "timeout", "test-install-id"],
            "the fingerprint is kind and class, the install ID last"
        );
        let user = event.user.as_ref().expect("the event carries a user");
        assert_eq!(user.id.as_deref(), Some("test-install-id"));
        assert!(user.ip_address.is_none(), "no IP address may be sent");
    }

    #[test]
    fn extended_is_dropped_when_off() {
        let _guard = locked();
        let _off = ClientOff;
        reset_rate_limit_for_tests();
        configure(consent(true, false), "test-install-id", "0.1.0");
        let events = captured(|| {
            extended("suggestion-outcome", suggestion_data("applied"));
        });
        assert!(events.is_empty(), "an extended event must not pass while extended is off: {events:?}");
    }

    #[test]
    fn error_breadcrumbs_never_contain_extended_fields() {
        let _guard = locked();
        let _off = ClientOff;
        reset_rate_limit_for_tests();
        configure(consent(true, true), "test-install-id", "0.1.0");
        let extended_events = captured(|| {
            extended("suggestion-outcome", suggestion_data("ignored"));
        });
        assert_eq!(extended_events.len(), 1, "the extended event must reach the wire while extended is on");
        // Turning the switch off stops the sending at once.
        set_consent(consent(true, false));
        let events = captured(|| {
            error("model-request", "timeout", &[("status", json!(0))]);
        });
        assert_eq!(events.len(), 1, "exactly one error event, captured: {events:?}");
        let text = format!("{:?}", events[0]);
        assert!(!text.contains("Geheimer"), "the error leaked extended fields: {text}");
    }

    #[test]
    fn invalid_dsn_disables_client_without_panic() {
        let _guard = locked();
        let _off = ClientOff;
        reset_rate_limit_for_tests();
        configure(
            Consent {
                url: "not a dsn".to_string(),
                errors: true,
                extended: true,
            },
            "test-install-id",
            "0.1.0",
        );
        let events = captured(|| {
            error("model-request", "timeout", &[("status", json!(0))]);
        });
        assert!(events.is_empty(), "a broken DSN must not send: {events:?}");
    }

    #[test]
    fn panic_is_captured() {
        let _guard = locked();
        let _off = ClientOff;
        reset_rate_limit_for_tests();
        configure(consent(true, false), "test-install-id", "0.1.0");
        let events = captured(|| {
            let result = std::panic::catch_unwind(|| panic!("boom"));
            assert!(result.is_err(), "the panic must unwind");
        });
        assert_eq!(events.len(), 1, "the panic must be captured: {events:?}");
        assert_eq!(events[0].level, Level::Fatal, "a panic is fatal");
    }

    #[test]
    fn sdk_event_without_a_fingerprint_gets_the_default_and_the_install_id() {
        let _guard = locked();
        let _off = ClientOff;
        reset_rate_limit_for_tests();
        configure(consent(true, false), "test-install-id", "0.1.0");
        let events = captured(|| {
            let _ = std::panic::catch_unwind(|| panic!("boom"));
        });
        assert_eq!(events.len(), 1, "the panic must be captured: {events:?}");
        assert_eq!(
            events[0].fingerprint.iter().map(|part| part.as_ref()).collect::<Vec<_>>(),
            vec!["{{ default }}", "test-install-id"],
            "an event without a fingerprint of its own gets the default and the install ID"
        );
    }

    #[test]
    fn captured_panic_carries_the_recent_log_lines() {
        let _guard = locked();
        let _off = ClientOff;
        reset_rate_limit_for_tests();
        configure(consent(true, false), "test-install-id", "0.1.0");
        log!("[emendo] the line right before the panic");
        let events = captured(|| {
            let _ = std::panic::catch_unwind(|| panic!("boom"));
        });
        assert_eq!(events.len(), 1, "the panic must be captured: {events:?}");
        let messages: Vec<&str> = events[0].breadcrumbs.iter().filter_map(|b| b.message.as_deref()).collect();
        assert!(
            messages.iter().any(|m| m.ends_with("[emendo] the line right before the panic")),
            "the panic must carry the line logged just before it: {messages:?}"
        );
    }

    #[test]
    fn error_with_breadcrumbs_sends_the_given_lines_as_breadcrumbs() {
        let _guard = locked();
        let _off = ClientOff;
        reset_rate_limit_for_tests();
        configure(consent(true, false), "test-install-id", "0.1.0");
        let events = captured(|| {
            error_with_breadcrumbs(
                "unexpected-exit",
                "exit",
                &[("previous_version", json!("0.1.0"))],
                vec!["first line".to_string(), "second line".to_string()],
            );
        });
        assert_eq!(events.len(), 1, "captured: {events:?}");
        assert_eq!(events[0].tags.get("kind").map(String::as_str), Some("unexpected-exit"));
        let messages: Vec<&str> = events[0].breadcrumbs.iter().filter_map(|b| b.message.as_deref()).collect();
        assert_eq!(messages, vec!["first line", "second line"], "the breadcrumbs are the given lines, in order");
    }

    #[test]
    fn panic_message_is_never_sent_with_errors_only() {
        let _guard = locked();
        let _off = ClientOff;
        reset_rate_limit_for_tests();
        configure(consent(true, false), "test-install-id", "0.1.0");
        let events = captured(|| {
            let _ = std::panic::catch_unwind(|| panic!("secret {}", "Geheimer Satz"));
        });
        assert_eq!(events.len(), 1, "the panic must be captured: {events:?}");
        let text = format!("{:?}", events[0]);
        assert!(!text.contains("Geheimer"), "the event must not carry the panic message: {text}");
    }

    #[test]
    fn panic_is_gated_when_errors_are_off() {
        let _guard = locked();
        let _off = ClientOff;
        reset_rate_limit_for_tests();
        configure(consent(false, false), "test-install-id", "0.1.0");
        let events = captured(|| {
            let _ = std::panic::catch_unwind(|| panic!("boom"));
        });
        assert!(
            events.is_empty(),
            "a panic captured by the SDK must pass the same gate: {events:?}"
        );
    }

    #[test]
    fn sub_path_dsn_parses_and_keeps_the_prefix_for_the_envelope_url() {
        let dsn = "https://key@git.example.org/glitchtip/1"
            .parse::<Dsn>()
            .expect("the sub-path DSN parses");
        let envelope_url = dsn.envelope_api_url();
        assert!(
            envelope_url.as_str().starts_with("https://git.example.org/glitchtip/"),
            "the envelope URL keeps the /glitchtip/ prefix: {envelope_url}"
        );
    }

    #[test]
    fn deletion_request_is_sent_with_the_url_set_and_both_switches_off() {
        let _guard = locked();
        let _off = ClientOff;
        reset_rate_limit_for_tests();
        configure(consent(false, false), "test-install-id", "0.1.0");
        let events = captured(|| {
            assert!(deletion_request(), "the deletion request must be sent");
        });
        assert_eq!(events.len(), 1, "the deletion request must reach the wire: {events:?}");
        let event = &events[0];
        assert_eq!(event.tags.get("kind").map(String::as_str), Some("deletion-request"));
        let user = event.user.as_ref().expect("the deletion request carries the install ID");
        assert_eq!(user.id.as_deref(), Some("test-install-id"));
        assert!(user.ip_address.is_none(), "no IP address may be sent");
    }

    #[test]
    fn deletion_request_is_not_sent_when_the_url_is_empty() {
        let _guard = locked();
        let _off = ClientOff;
        reset_rate_limit_for_tests();
        configure(consent_off(), "", "");
        let events = captured(|| {
            assert!(!deletion_request(), "nothing is sent without a URL");
        });
        assert!(events.is_empty(), "captured: {events:?}");
    }

    #[test]
    fn dropped_before_is_sent_with_the_event_after_rate_limit_drops() {
        let _guard = locked();
        let _off = ClientOff;
        reset_rate_limit_for_tests();
        configure(consent(true, false), "test-install-id", "0.1.0");
        set_now_for_tests(1_000_000);
        for _ in 0..10 {
            let events = captured(|| error("model-request", "timeout", &[]));
            assert_eq!(events.len(), 1, "the first ten of the hour are sent");
        }
        for _ in 0..2 {
            let events = captured(|| error("model-request", "timeout", &[]));
            assert!(events.is_empty(), "the eleventh and further events of the hour are dropped");
        }
        set_now_for_tests(1_000_000 + 3601);
        let events = captured(|| error("model-request", "timeout", &[]));
        assert_eq!(events.len(), 1, "the next event after the hour is sent: {events:?}");
        assert_eq!(
            events[0].extra.get("dropped_before").and_then(|v| v.as_u64()),
            Some(2),
            "the event carries the number of events it stands for"
        );
        clear_now_for_tests();
    }

    #[test]
    fn events_are_titled_from_their_fingerprint_parts_only() {
        let error = error_event("model-request", "timeout", &[], Values::new(), Level::Error);
        assert_eq!(error.message.as_deref(), Some("model-request: timeout"));
        let outcome = extended_event(
            "suggestion-outcome",
            &serde_json::json!({ "source": "lt", "category": "correctness", "outcome": "applied", "segment": "Der Geheimsatz" }),
        );
        assert_eq!(outcome.message.as_deref(), Some("suggestion-outcome: lt/correctness/applied"));
        let bare = extended_event("verify-verdict", &serde_json::json!({ "original": "Der Geheimsatz" }));
        assert_eq!(bare.message.as_deref(), Some("verify-verdict"), "no parts, just the kind; never the text");
    }

    #[test]
    fn error_event_carries_class_not_message() {
        let _guard = locked();
        let _off = ClientOff;
        reset_rate_limit_for_tests();
        configure(consent(true, false), "test-install-id", "0.1.0");
        let events = captured(|| {
            crate::report_backend_failure(
                Some(400),
                "Backend returned 400: {\"detail\":\"Der Geheimsatz\"}",
                42,
            );
        });
        assert_eq!(events.len(), 1, "the event must be sent: {events:?}");
        let event = &events[0];
        assert_eq!(
            event.tags.get("kind").map(String::as_str),
            Some("model-request"),
            "the event is the model-request kind: {event:?}"
        );
        assert_eq!(
            event.extra.get("status").and_then(|v| v.as_u64()),
            Some(400),
            "the HTTP status goes in the event: {event:?}"
        );
        let text = format!("{event:?}");
        assert!(
            !text.contains("Geheimsatz"),
            "the event or its breadcrumbs must never carry the server body: {text}"
        );
    }

    #[test]
    fn report_event_error_kind_keeps_only_the_allowed_keys() {
        let _guard = locked();
        let _off = ClientOff;
        reset_rate_limit_for_tests();
        configure(consent(true, false), "test-install-id", "0.1.0");
        let events = captured(|| {
            crate::report_event(
                "webview-error".to_string(),
                json!({
                    "window": "overlay",
                    "name": "TypeError",
                    "frames": ["http://127.0.0.1:1420/src/overlay.js:12:34"],
                    "message": "Geheimer Satz",
                    "stack": "Error: Geheimer Satz",
                }),
            );
        });
        assert_eq!(events.len(), 1, "the event must be sent: {events:?}");
        let event = &events[0];
        assert_eq!(event.tags.get("kind").map(String::as_str), Some("webview-error"));
        assert_eq!(event.extra.get("window").and_then(|v| v.as_str()), Some("overlay"));
        assert_eq!(event.extra.get("name").and_then(|v| v.as_str()), Some("TypeError"));
        assert_eq!(
            event.extra.get("frames").and_then(|v| v.as_array()),
            Some(&vec![json!("http://127.0.0.1:1420/src/overlay.js:12:34")]),
            "the frames are kept: {event:?}"
        );
        // Without a class of its own the error's name becomes the class, so
        // different JS errors become different issues.
        assert_eq!(
            event.fingerprint.iter().map(|part| part.as_ref()).collect::<Vec<_>>(),
            vec!["webview-error", "TypeError", "test-install-id"],
            "the fingerprint is the kind and the error's name, the install ID last"
        );
        let text = format!("{event:?}");
        assert!(
            !text.contains("Geheimer"),
            "an extra key like the message never reaches the event: {text}"
        );
    }

    #[test]
    fn report_event_failure_kind_keeps_site_class_and_window() {
        let _guard = locked();
        let _off = ClientOff;
        reset_rate_limit_for_tests();
        configure(consent(true, false), "test-install-id", "0.1.0");
        let events = captured(|| {
            crate::report_event(
                "webview-failure".to_string(),
                json!({
                    "site": "overlay-resize",
                    "class": "timeout",
                    "window": "overlay",
                    "message": "Geheimer Satz",
                }),
            );
        });
        assert_eq!(events.len(), 1, "the event must be sent: {events:?}");
        let event = &events[0];
        assert_eq!(event.tags.get("kind").map(String::as_str), Some("webview-failure"));
        assert_eq!(event.extra.get("site").and_then(|v| v.as_str()), Some("overlay-resize"));
        assert_eq!(event.extra.get("class").and_then(|v| v.as_str()), Some("timeout"));
        assert_eq!(event.extra.get("window").and_then(|v| v.as_str()), Some("overlay"));
        assert_eq!(
            event.fingerprint.iter().map(|part| part.as_ref()).collect::<Vec<_>>(),
            vec!["webview-failure", "timeout", "test-install-id"],
            "the fingerprint is the kind and the class, the install ID last"
        );
        assert!(!format!("{event:?}").contains("Geheimer"));
        // Words that do not match (spaces, over 60 characters) are dropped,
        // and without a valid class or name the class is "other".
        let too_long = "x".repeat(61);
        let events = captured(|| {
            crate::report_event(
                "webview-failure".to_string(),
                json!({ "site": "a site with spaces", "class": too_long }),
            );
        });
        assert_eq!(events.len(), 1, "the event still goes out: {events:?}");
        let event = &events[0];
        assert!(event.extra.get("site").is_none(), "an invalid word is dropped: {event:?}");
        assert!(event.extra.get("class").is_none(), "an invalid word is dropped: {event:?}");
        assert_eq!(
            event.fingerprint.iter().map(|part| part.as_ref()).collect::<Vec<_>>(),
            vec!["webview-failure", "other", "test-install-id"],
            "without a valid class or name the class is other, the install ID last"
        );
    }

    #[test]
    fn report_event_unknown_kind_is_dropped() {
        let _guard = locked();
        let _off = ClientOff;
        reset_rate_limit_for_tests();
        // Both switches on: the kind alone keeps the event out.
        configure(consent(true, true), "test-install-id", "0.1.0");
        for kind in ["bogus-kind", "bad kind with spaces and a message: Geheimer Satz"] {
            let events = captured(|| {
                crate::report_event(kind.to_string(), json!({ "message": "Geheimer Satz" }));
            });
            assert!(events.is_empty(), "an unknown kind is dropped: {events:?}");
        }
        // A non-object payload is dropped for the error kinds as well.
        let events = captured(|| {
            crate::report_event("webview-error".to_string(), json!("Geheimer Satz"));
        });
        assert!(events.is_empty(), "a non-object payload is dropped: {events:?}");
    }

    #[test]
    fn report_event_extended_kind_passes_the_data_through() {
        let _guard = locked();
        let _off = ClientOff;
        reset_rate_limit_for_tests();
        configure(consent(false, true), "test-install-id", "0.1.0");
        let events = captured(|| {
            crate::report_event("suggestion-outcome".to_string(), suggestion_data("applied"));
        });
        assert_eq!(events.len(), 1, "the extended event must pass the command: {events:?}");
        let event = &events[0];
        assert_eq!(event.tags.get("kind").map(String::as_str), Some("suggestion-outcome"));
        assert_eq!(event.extra.get("segment").and_then(|v| v.as_str()), Some("Geheimer Satz"));
        assert_eq!(event.extra.get("outcome").and_then(|v| v.as_str()), Some("applied"));
        // A non-object payload is dropped.
        let events = captured(|| {
            crate::report_event("suggestion-outcome".to_string(), json!("Geheimer Satz"));
        });
        assert!(events.is_empty(), "a non-object payload is dropped: {events:?}");
        // The consent filter still applies to the command's events.
        set_consent(consent(true, false));
        let events = captured(|| {
            crate::report_event("suggestion-outcome".to_string(), suggestion_data("ignored"));
        });
        assert!(events.is_empty(), "the extended switch still gates the command: {events:?}");
    }

    #[test]
    fn user_report_needs_only_the_url() {
        let _guard = locked();
        let _off = ClientOff;
        reset_rate_limit_for_tests();
        configure(consent(false, false), "test-install-id", "0.1.0");
        let events = captured(|| user_report("wrong-suggestion-report", json!({ "segment": "Geheimer Satz" })));
        assert_eq!(events.len(), 1, "the example goes out with both switches off: {events:?}");
        assert_eq!(events[0].tags.get("kind").map(String::as_str), Some("wrong-suggestion-report"));
        assert_eq!(events[0].extra.get("segment").and_then(|v| v.as_str()), Some("Geheimer Satz"));
        configure(consent_off(), "test-install-id", "0.1.0");
        let events = captured(|| user_report("wrong-suggestion-report", json!({ "segment": "Geheimer Satz" })));
        assert!(events.is_empty(), "no url, nothing sent: {events:?}");
    }

    #[test]
    fn a_tag_set_on_another_thread_wins_over_this_threads_scope() {
        let _guard = locked();
        let _off = ClientOff;
        reset_rate_limit_for_tests();
        configure(consent(true, false), "test-install-id", "0.1.0");
        // Windows: the monitor thread sets `app` on every app switch, events
        // go out from other threads, whose scope (a copy per thread) still
        // has the app they saw first.
        let events = captured(|| {
            set_tag("app", "webex");
            std::thread::spawn(|| set_tag("app", "winword")).join().expect("the tag thread ends");
            error("model-request", "timeout", &[]);
        });
        tags_slot().remove("app");
        assert_eq!(events.len(), 1, "{events:?}");
        assert_eq!(events[0].tags.get("app").map(String::as_str), Some("winword"), "{:?}", events[0].tags);
        assert_eq!(events[0].tags.get("kind").map(String::as_str), Some("model-request"));
    }

    #[test]
    fn user_report_carries_only_its_kind_tag() {
        let _guard = locked();
        let _off = ClientOff;
        reset_rate_limit_for_tests();
        configure(consent(false, false), "test-install-id", "0.1.0");
        set_tag("app", "com.apple.mail");
        set_tag("model", "m");
        let events = captured(|| user_report(USER_REPORT_KIND, json!({ "segment": "Ein Satz." })));
        tags_slot().remove("app");
        tags_slot().remove("model");
        assert_eq!(events.len(), 1, "{events:?}");
        let keys: Vec<&String> = events[0].tags.keys().collect();
        assert_eq!(keys, ["kind"], "no app, model or other tag beside the previewed fields: {:?}", events[0].tags);
        assert!(events[0].contexts.is_empty(), "no device or OS context: {:?}", events[0].contexts);
    }

    #[test]
    fn report_event_keeps_only_report_fields() {
        let _guard = locked();
        let _off = ClientOff;
        reset_rate_limit_for_tests();
        configure(consent(false, false), "test-install-id", "0.1.0");
        let events = captured(|| {
            crate::report_event(
                "wrong-suggestion-report".to_string(),
                json!({ "segment": "Hallo Vera, wir.", "original": "wir", "replacement": "Wir", "reason": 3, "secret": "x", "category": "correctness", "source": "llm", "rule": null }),
            );
        });
        assert_eq!(events.len(), 1, "{events:?}");
        let extra = &events[0].extra;
        assert!(!extra.contains_key("secret"), "unknown keys are dropped: {extra:?}");
        assert!(extra.get("reason").is_some_and(|v| v.is_null()), "a non-string value becomes null: {extra:?}");
        assert_eq!(extra.get("original").and_then(|v| v.as_str()), Some("wir"));
        // The extended kinds stay gated by their switch.
        let events = captured(|| crate::report_event("suggestion-outcome".to_string(), suggestion_data("wrong")));
        assert!(events.is_empty(), "{events:?}");
    }

    #[test]
    fn warning_is_a_warning_level_event_gated_like_an_error_event() {
        let _guard = locked();
        let _off = ClientOff;
        reset_rate_limit_for_tests();
        // The extended switch alone must not admit it: the warning is an
        // Error-class event (like every kind but the deletion request).
        configure(consent(false, true), "test-install-id", "0.1.0");
        let events = captured(|| warning("dropped-issues", "not-found", &[("count", json!(3))]));
        assert!(events.is_empty(), "the warning must not go out on the extended switch alone: {events:?}");
        configure(consent(true, false), "test-install-id", "0.1.0");
        let events = captured(|| warning("dropped-issues", "not-found", &[("count", json!(3))]));
        assert_eq!(events.len(), 1, "the warning goes out with the errors switch on: {events:?}");
        let event = &events[0];
        assert_eq!(event.level, Level::Warning, "the warning level is warning: {event:?}");
        assert_eq!(event.tags.get("kind").map(String::as_str), Some("dropped-issues"));
        assert_eq!(event.extra.get("count").and_then(|v| v.as_u64()), Some(3));
    }
}
