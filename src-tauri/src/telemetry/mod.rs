//! Telemetry plumbing that works without a server: the rotating log file,
//! the ring of recent log lines and the scrubbing applied before sending.
pub mod filter;
pub mod identity;
pub mod logfile;
pub mod scrub;
