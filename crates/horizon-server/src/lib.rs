//! Horizon dedicated server for Minecraft 1.20.1 (protocol 763).
//!
//! **I0 slice:** strict config load, one tokio multi-thread runtime, one region
//! scheduler set (one actor task per `RegionId`), graceful SIGTERM/SIGINT
//! shutdown, and the handshake/status exchange with the ping/pong `long` echo.
//!
//! **I1 slice:** the login → play state machine (offline-mode UUID derivation,
//! `Set Compression`, `Login Success`), zlib frame compression with a
//! decompressed-size cap enforced before allocation, keep-alive with a bounded
//! timeout, and disconnects that carry a reason component.
//!
//! **I2a slice:** the world model — the block registry, 16³ palette sections, the
//! chunk column (sections, heightmaps, block entities, light) and the
//! protocol-763 `Chunk Data and Update Light` payload in
//! [`world::chunk::encode_chunk_data`], plus the deterministic test chunk in
//! [`world::fixture`].
//!
//! **I2b slice (join + streaming):** after `Login Success` the play loop enqueues
//! and drains the world handshake — `Join Game` with a `horizon-nbt` registry
//! codec (one overworld dimension; `the_void` at biome index 0 and `plains` at
//! index 1, the index [`world::fixture::TEST_BIOME`] carries), `Set Center
//! Chunk`, `Synchronize Player Position`, and one `Chunk Data` for the fixture
//! column encoded with **vanilla 763 block-state ids** through
//! [`world::vanilla`] (a missing mapping is an error, never air). The client's
//! `Confirm Teleportation` is accepted, keep-alive is unchanged, and every
//! world/data packet travels a bounded per-connection [`net::outbound`] queue
//! whose overflow closes the session with a reason. The chunk is a static
//! fixture: worldgen, chunk load/unload and real region streaming are I3+.
//!
//! Module layout follows ADR-0001 §1: `config`, `runtime`, `region`,
//! `shutdown`, `net::{frame, state, handshake, status, login, play, compression,
//! disconnect, uuid, connection}` and `world::{registry, palette, section,
//! heightmap, light, chunk, fixture}` have behaviour; [`adapters`] and [`ops`]
//! are documented empty placeholders.
//!
//! Invariants this crate must keep: no global mutable world state (the region
//! set is built by [`runtime`] and owned by `main`), one write owner per region,
//! no lock held across `await`, and every packet length bounded before
//! allocation. `horizon-core` owns the payload codec ([`horizon_core::wire`]);
//! this crate owns framing and sockets. Play-state packet ids come from
//! `horizon_ui::proto`; login-state ids live in [`net::state::login`].

pub mod adapters;
pub mod config;
pub mod inventory;
pub mod logging;
pub mod net;
pub mod ops;
pub mod region;
pub mod runtime;
pub mod shutdown;
pub mod world;

pub use config::{load, resolve_config_path, Cli, CliCommand, ConfigError, ServerConfig};
pub use runtime::{Server, ServerError, ShutdownReport};
