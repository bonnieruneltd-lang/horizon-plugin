//! `horizon-probe` — an **independent** protocol-763 client used to attack the
//! real `horizon-server` binary.
//!
//! This crate exists to be able to disagree with the server. It is written from
//! the documented wire layout (protocol 763: little-endian base-128 `VarInt`
//! length prefixes, `String` = `VarInt` byte length + UTF-8, frame = length
//! prefix + payload, state-scoped packet ids) and it deliberately does **not**
//! depend on `horizon_core::wire`, `horizon_server::*` or `horizon_ui::proto`.
//! A shared codec would make "the test passed" mean "both copies make the same
//! mistake"; a second decoder is the point.
//!
//! Modules:
//!
//! - [`codec`] — `VarInt`/`VarLong`/`String`/frame readers and writers, plus the
//!   error vocabulary used by every assertion.
//! - [`json`] — a minimal JSON parser, so the status body is checked by an
//!   independent parser instead of by `serde_json` (a dependency the probe is
//!   not allowed to add) or by substring matching.
//! - [`client`] — the status-state conversation as a vanilla client plays it,
//!   plus the raw-byte escape hatches the attacks need.
//! - [`harness`] — spawn `horizon-server` with a generated config, learn its
//!   ephemeral port from the `LISTENING` line, and terminate it with a signal.
//!
//! Nothing here allocates an unbounded buffer: every reader is bounded by a
//! caller-supplied cap, because the probe is also the thing that proves the
//! server's caps hold.

#![forbid(unsafe_code)]

pub mod client;
pub mod codec;
pub mod harness;
pub mod inflate;
pub mod json;
pub mod nbt;
pub mod play;
