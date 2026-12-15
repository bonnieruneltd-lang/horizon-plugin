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
//! I0 implements `handshaking` → `status` only ([`state`], [`handshake`],
//! [`status`]). Login/play, compression and keep-alive are I1.

pub mod frame;
pub mod handshake;
pub mod state;
pub mod status;

pub use horizon_core::wire::{
    read_string, read_string_with_limit, write_string, write_string_with_limit, VarInt, VarLong,
    WireError, MAX_STRING_BYTES,
};
