//! The consent filter and the rate limit of the telemetry events: which
//! class of event may leave at all (the user's consent, read live) and how
//! many of one kind may leave within a rolling hour.

use std::collections::{HashMap, VecDeque};
use std::sync::{OnceLock, PoisonError, RwLock, RwLockReadGuard, RwLockWriteGuard};

/// The classes of telemetry event, as far as the user's consent is
/// concerned.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EventClass {
    /// Error reports: need the `telemetry_errors` switch.
    Error,
    /// Extended suggestion feedback: need the `telemetry_extended` switch,
    /// not the error one.
    Extended,
    /// The erasure request: sent to the server the user pointed at, no
    /// switch of its own.
    DeletionRequest,
    /// One example the user sends on purpose ("Ist falsch" on a card, then
    /// "Senden" after seeing what is sent): no switch of its own either.
    UserReport,
}

/// What the user consented to: where to send, and which switches are on.
#[derive(Debug, Clone)]
pub struct Consent {
    /// The GlitchTip DSN. Empty (or whitespace only): nothing is sent,
    /// whatever the switches say.
    pub url: String,
    /// Error reports are on.
    pub errors: bool,
    /// Extended suggestion feedback is on.
    pub extended: bool,
}

impl Default for Consent {
    fn default() -> Self {
        Consent {
            url: String::new(),
            errors: false,
            extended: false,
        }
    }
}

/// The process-wide consent: set when the settings are saved, read live for
/// every event, so unticking a switch stops the sending at once.
static CONSENT: OnceLock<RwLock<Consent>> = OnceLock::new();

/// The read side of the process-wide consent. A poisoned lock means the
/// previous holder panicked; take over its state instead of panicking a
/// second time, because a telemetry failure must never reach the user.
fn consent_read() -> RwLockReadGuard<'static, Consent> {
    CONSENT
        .get_or_init(|| RwLock::new(Consent::default()))
        .read()
        .unwrap_or_else(PoisonError::into_inner)
}

/// The write side of the process-wide consent.
fn consent_write() -> RwLockWriteGuard<'static, Consent> {
    CONSENT
        .get_or_init(|| RwLock::new(Consent::default()))
        .write()
        .unwrap_or_else(PoisonError::into_inner)
}

/// Set the process-wide consent.
pub fn set_consent(consent: Consent) {
    *consent_write() = consent;
}

/// The process-wide consent, to hand to `allowed`. A clone: the lock is
/// held only for the copy, so the sending never blocks on the settings.
pub fn current() -> Consent {
    consent_read().clone()
}

/// Whether events of `class` may be sent at all under `consent`. An empty
/// (or whitespace-only) url blocks every class.
pub fn allowed(consent: &Consent, class: EventClass) -> bool {
    let url_set = !consent.url.trim().is_empty();
    match class {
        EventClass::Error => url_set && consent.errors,
        EventClass::Extended => url_set && consent.extended,
        EventClass::DeletionRequest | EventClass::UserReport => url_set,
    }
}

/// How many events of one kind the rolling window holds.
const LIMIT: usize = 10;

/// The length of the rolling window, in seconds.
const WINDOW_SECS: u64 = 3600;

/// At most `LIMIT` events of one kind leave per rolling hour; the rest are
/// counted, and the next admitted event carries the number it stands for.
/// The kinds are independent.
#[derive(Default)]
pub struct RateLimit {
    /// The seconds-since-epoch timestamps of the admitted events per kind,
    /// oldest first; only the events inside the rolling hour are kept.
    admitted: HashMap<String, VecDeque<u64>>,
    /// The dropped events per kind, since the last admitted one.
    dropped: HashMap<String, u32>,
}

/// The verdict of `RateLimit::admit`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Admit {
    /// Send the event; `dropped_before` is the number of dropped events of
    /// this kind it stands for (usually 0).
    Send { dropped_before: u32 },
    /// Drop the event (and count it).
    Drop,
}

impl RateLimit {
    /// Whether the event of `kind` at `now_secs` may be sent: it may, when
    /// fewer than `LIMIT` events of that kind were admitted in the last
    /// `WINDOW_SECS` seconds.
    pub fn admit(&mut self, kind: &str, now_secs: u64) -> Admit {
        let admitted = self.admitted.entry(kind.to_string()).or_default();
        // An event leaves the window as soon as it is an hour old. A
        // timestamp ahead of `now_secs` stays in it: the rate limit then
        // errs on the safe side.
        while admitted
            .front()
            .is_some_and(|&oldest| now_secs.saturating_sub(oldest) >= WINDOW_SECS)
        {
            admitted.pop_front();
        }
        let dropped = self.dropped.entry(kind.to_string()).or_default();
        if admitted.len() < LIMIT {
            admitted.push_back(now_secs);
            let dropped_before = *dropped;
            *dropped = 0;
            Admit::Send { dropped_before }
        } else {
            *dropped += 1;
            Admit::Drop
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{allowed, current, set_consent, Admit, Consent, EventClass, RateLimit};

    /// url × errors × extended × class: all 32 combinations, the expected
    /// values pinned by hand.
    #[test]
    fn filter_matrix() {
        let table = [
            // Empty url: nothing is sent, whatever the switches say.
            ("", false, false, EventClass::Error, false),
            ("", false, false, EventClass::Extended, false),
            ("", false, false, EventClass::DeletionRequest, false),
            ("", false, true, EventClass::Error, false),
            ("", false, true, EventClass::Extended, false),
            ("", false, true, EventClass::DeletionRequest, false),
            ("", true, false, EventClass::Error, false),
            ("", true, false, EventClass::Extended, false),
            ("", true, false, EventClass::DeletionRequest, false),
            ("", true, true, EventClass::Error, false),
            ("", true, true, EventClass::Extended, false),
            ("", true, true, EventClass::DeletionRequest, false),
            // Set url: DeletionRequest passes, the others need their switch.
            ("x", false, false, EventClass::Error, false),
            ("x", false, false, EventClass::Extended, false),
            ("x", false, false, EventClass::DeletionRequest, true),
            ("x", false, true, EventClass::Error, false),
            ("x", false, true, EventClass::Extended, true),
            ("x", false, true, EventClass::DeletionRequest, true),
            ("x", true, false, EventClass::Error, true),
            ("x", true, false, EventClass::Extended, false),
            ("x", true, false, EventClass::DeletionRequest, true),
            ("x", true, true, EventClass::Error, true),
            ("x", true, true, EventClass::Extended, true),
            ("x", true, true, EventClass::DeletionRequest, true),
            // The example a user sends on purpose: the url alone, no switch.
            ("", false, false, EventClass::UserReport, false),
            ("", false, true, EventClass::UserReport, false),
            ("", true, false, EventClass::UserReport, false),
            ("", true, true, EventClass::UserReport, false),
            ("x", false, false, EventClass::UserReport, true),
            ("x", false, true, EventClass::UserReport, true),
            ("x", true, false, EventClass::UserReport, true),
            ("x", true, true, EventClass::UserReport, true),
        ];
        assert_eq!(table.len(), 32, "the table must cover all 32 combinations");
        for &(url, errors, extended, class, expected) in &table {
            let consent = Consent {
                url: url.to_string(),
                errors,
                extended,
            };
            assert_eq!(
                allowed(&consent, class),
                expected,
                "url={url:?} errors={errors} extended={extended} class={class:?}"
            );
        }
        // A url that is only whitespace is empty: nothing is sent.
        let consent = Consent {
            url: " \t\n ".to_string(),
            errors: true,
            extended: true,
        };
        for class in [
            EventClass::Error,
            EventClass::Extended,
            EventClass::DeletionRequest,
        ] {
            assert!(
                !allowed(&consent, class),
                "a whitespace-only url must block {class:?}"
            );
        }
    }

    /// Switching a box off stops the sending at once: the filter reads the
    /// live consent, not the one from init time.
    #[test]
    fn filter_reads_current_settings_after_change() {
        // The consent is process-wide and the tests run in parallel: take the
        // same lock the client tests hold, so the two cannot race.
        let _guard = crate::telemetry::TEST_LOCK
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        // Save the state the other tests expect and put it back afterwards.
        let saved = current();
        set_consent(Consent {
            url: "x".to_string(),
            errors: false,
            extended: true,
        });
        assert!(
            allowed(&current(), EventClass::Extended),
            "with extended on, the extended class must pass"
        );
        set_consent(Consent {
            url: "x".to_string(),
            errors: false,
            extended: false,
        });
        assert!(
            !allowed(&current(), EventClass::Extended),
            "with extended off again, the extended class must not pass"
        );
        set_consent(saved);
    }

    #[test]
    fn rate_limit_drops_the_eleventh_and_reports_the_count() {
        let mut limit = RateLimit::default();
        // The first ten events of the hour are sent.
        for _ in 0..10 {
            assert_eq!(limit.admit("model-error", 0), Admit::Send { dropped_before: 0 });
        }
        // The eleventh and further events of the hour are dropped.
        for _ in 0..3 {
            assert_eq!(limit.admit("model-error", 300), Admit::Drop);
        }
        // The kinds are independent: a different kind is still sent.
        assert_eq!(limit.admit("lt-error", 300), Admit::Send { dropped_before: 0 });
        // After the hour, the window is empty again, and the next event
        // carries the number of events it stands for.
        assert_eq!(
            limit.admit("model-error", 3600),
            Admit::Send { dropped_before: 3 }
        );
    }

    /// The window slides: an event falls out of it as soon as it is an hour
    /// old, and only the events inside the window are kept in memory.
    #[test]
    fn rate_limit_window_slides_and_memory_stays_bounded() {
        let mut limit = RateLimit::default();
        for t in 0..10u64 {
            assert_eq!(limit.admit("k", t), Admit::Send { dropped_before: 0 });
        }
        // 3599 seconds later all ten are still inside the window: dropped.
        assert_eq!(limit.admit("k", 3599), Admit::Drop);
        // One second later the event of second 0 has fallen out of the
        // window: the next event is sent, carrying the dropped count.
        assert_eq!(
            limit.admit("k", 3600),
            Admit::Send { dropped_before: 1 }
        );
        // Memory stays bounded: every hour the old timestamp is evicted, so
        // the kind never accumulates more than one.
        for hour in 0..4u64 {
            limit.admit("k", 20_000 + hour * 3600);
            assert_eq!(
                limit.admitted.get("k").map(|q| q.len()),
                Some(1),
                "only the timestamps inside the window may be kept"
            );
        }
    }
}
