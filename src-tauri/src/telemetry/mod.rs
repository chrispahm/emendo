//! Telemetry plumbing: the rotating log file, the ring of recent log lines,
//! the scrubbing applied before sending, the consent filter and the rate
//! limit, and the sentry client everything is sent through.
pub mod class;
pub mod client;
pub mod filter;
pub mod identity;
pub mod logfile;
pub mod marker;
pub mod scrub;

#[cfg(test)]
pub(crate) static TEST_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

pub use client::{configure, deletion_request, error, error_with_breadcrumbs, extended, flush, set_tag, warning};
