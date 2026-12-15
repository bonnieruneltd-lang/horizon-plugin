//! Horizon dedicated server for Minecraft 1.20.1 (protocol 763).
//!
//! **I0 slice only:** strict config load, one tokio multi-thread runtime, one
//! region scheduler set (one actor task per `RegionId`), graceful
//! SIGTERM/SIGINT shutdown, and the handshake/status exchange with the
//! ping/pong `long` echo.
//!
//! Module layout follows ADR-0001 §1: `config`, `runtime`, `region`,
//! `shutdown`, `net::{frame, state, handshake, status}` have behaviour in I0;
//! [`world`], [`adapters`] and [`ops`] are documented empty placeholders.
//!
//! Invariants this crate must keep: no global mutable world state (the region
//! set is built by [`runtime`] and owned by `main`), one write owner per region,
//! no lock held across `await`, and every packet length bounded before
//! allocation. `horizon-core` owns the payload codec ([`horizon_core::wire`]);
//! this crate owns framing and sockets.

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
