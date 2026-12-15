//! Minimal operational log.
//!
//! The workspace has one reviewed dependency set; `tracing` is not in it and a
//! five-line logger does not justify a new external crate. I0 therefore emits
//! `LEVEL horizon-server: message` lines: INFO on stdout (operators and the
//! integration tests read it), WARN/ERROR on stderr.

/// Log target shown in every line.
pub const TARGET: &str = "horizon-server";

/// Informational line on stdout.
pub fn info(message: &str) {
    println!("INFO {TARGET}: {message}");
}

/// Warning line on stderr.
pub fn warn(message: &str) {
    eprintln!("WARN {TARGET}: {message}");
}

/// Error line on stderr.
pub fn error(message: &str) {
    eprintln!("ERROR {TARGET}: {message}");
}
