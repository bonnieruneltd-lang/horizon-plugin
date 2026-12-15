//! Signal handling and the graceful shutdown contract (ADR-0001 §4).
//!
//! Sequence: `SIGTERM`/`SIGINT` → stop accepting (the accept loop drops the
//! `TcpListener`) → broadcast the shutdown watch → drain in-flight connections
//! and region queues up to `[server].shutdown_drain_secs` → run the save hook
//! (a no-op in I0: nothing is written under `data/**`) → exit 0.
//!
//! A **second** signal during the drain forces an immediate exit with code
//! [`FORCED_EXIT_CODE`]. It cannot double-save: the save hook runs exactly once
//! at the end of the drain, and the forced exit happens before a second drain
//! could start. It does not panic and runs no task after the signal.

use tokio::sync::mpsc;
use tokio::task::JoinHandle;

/// Exit code for a second signal during the drain (ADR-0001 §4).
pub const FORCED_EXIT_CODE: i32 = 2;

/// One observed termination signal.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SignalEvent {
    /// The first signal: begin the graceful shutdown.
    First(&'static str),
    /// Any later signal: force the immediate exit.
    Repeated { count: u8, name: &'static str },
}

/// Installs the signal handlers and reports each signal in order.
///
/// Returns the event receiver and the bridge task. The bridge ends when the
/// receiver is dropped, so shutdown leaves no task behind.
pub fn watch_signals() -> (mpsc::UnboundedReceiver<SignalEvent>, JoinHandle<()>) {
    let (events, receiver) = mpsc::unbounded_channel();
    (receiver, spawn_signal_bridge(events))
}

#[cfg(unix)]
fn spawn_signal_bridge(events: mpsc::UnboundedSender<SignalEvent>) -> JoinHandle<()> {
    tokio::spawn(async move {
        use tokio::signal::unix::{signal, SignalKind};
        let mut terminate = match signal(SignalKind::terminate()) {
            Ok(stream) => stream,
            Err(_) => return,
        };
        let mut interrupt = match signal(SignalKind::interrupt()) {
            Ok(stream) => stream,
            Err(_) => return,
        };
        let mut count: u8 = 0;
        loop {
            let name = tokio::select! {
                _ = terminate.recv() => "SIGTERM",
                _ = interrupt.recv() => "SIGINT",
            };
            count = count.saturating_add(1);
            let event = classify(count, name);
            if events.send(event).is_err() {
                return;
            }
        }
    })
}

#[cfg(not(unix))]
fn spawn_signal_bridge(events: mpsc::UnboundedSender<SignalEvent>) -> JoinHandle<()> {
    tokio::spawn(async move {
        let mut count: u8 = 0;
        loop {
            if tokio::signal::ctrl_c().await.is_err() {
                return;
            }
            count = count.saturating_add(1);
            let event = classify(count, "CTRL_C");
            if events.send(event).is_err() {
                return;
            }
        }
    })
}

fn classify(count: u8, name: &'static str) -> SignalEvent {
    if count == 1 {
        SignalEvent::First(name)
    } else {
        SignalEvent::Repeated { count, name }
    }
}
