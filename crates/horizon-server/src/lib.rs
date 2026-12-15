//! Horizon dedicated server for Minecraft 1.20.1 (protocol 763).
//!
//! **I0 slice:** strict config load, one tokio multi-thread runtime, one region
//! scheduler set (one actor task per `RegionId`), graceful SIGTERM/SIGINT
//! shutdown, and the handshake/status exchange with the ping/pong `long` echo.
//!
//! **I1 slice:** the login → play state machine (offline-mode UUID derivation,
//! `Set Compression`, `Login Success`, `Login Acknowledged`), zlib frame
//! compression with a decompressed-size cap enforced before allocation,
//! keep-alive with a bounded timeout, and disconnects that carry a reason
//! component. Play carries only the connection-layer packets: no world payload
//! (Join Game, chunks) until I2.
//!
//! Module layout follows ADR-0001 §1: `config`, `runtime`, `region`,
//! `shutdown`, `net::{frame, state, handshake, status, login, play, compression,
//! disconnect, uuid, connection}` have behaviour; [`world`], [`adapters`] and
//! [`ops`] are documented empty placeholders.
//!
//! Invariants this crate must keep: no global mutable world state (the region
//! set is built by [`runtime`] and owned by `main`), one write owner per region,
//! no lock held across `await`, and every packet length bounded before
//! allocation. `horizon-core` owns the payload codec ([`horizon_core::wire`]);
//! this crate owns framing and sockets. Play-state packet ids come from
//! `horizon_ui::proto`; login-state ids live in [`net::state::login`].

pub mod adapters;
pub mod config;
pub mod logging;
pub mod net;
pub mod ops;
pub mod region;
pub mod runtime;
pub mod shutdown;
pub mod world;

pub use config::{load, resolve_config_path, Cli, CliCommand, ConfigError, ServerConfig};
pub use runtime::{Server, ServerError, ShutdownReport};
