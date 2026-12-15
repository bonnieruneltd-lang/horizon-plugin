//! Protocol 763 networking.
//!
//! ADR-0001 §5 separates two seams:
//!
//! - **Payload codec** — `horizon_core::wire` (public, single source of truth),
//!   re-exported here so `net` still owns the VarInt vocabulary the plan names.
//! - **Framing** — [`frame`] owns the length prefix, [`frame::MAX_FRAME_LEN`] and
//!   the socket reads; it is private to this crate and never exposes a socket to
//!   the UI crate.
//!
//! I0 implemented `handshaking` → `status` ([`state`], [`handshake`], [`status`]).
//! I1 adds `login` → `play`, zlib compression ([`compression`]), disconnects
//! ([`disconnect`]) and offline-mode UUIDs ([`uuid`]). I2b adds the play
//! handshake payloads ([`join`]: Join Game, Set Center Chunk, Synchronize Player
//! Position), the bounded per-connection outbound queue ([`outbound`]) and the
//! serverbound teleport confirmation ([`play`]).
//!
//! State-scoped ids: login-state ids are [`state::login`]; play-state ids are
//! read from `horizon_ui::proto::{clientbound, serverbound}` and are not
//! duplicated here.

pub mod compression;
pub mod connection;
pub mod disconnect;
pub mod frame;
pub mod handshake;
pub mod join;
pub mod login;
pub mod outbound;
pub mod play;
pub mod state;
pub mod status;
pub mod uuid;

pub use horizon_core::wire::{
    read_string, read_string_with_limit, write_string, write_string_with_limit, VarInt, VarLong,
    WireError, MAX_STRING_BYTES,
};
