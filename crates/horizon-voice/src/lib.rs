//! Phase 6 voice: a standalone UDP service with a client-mod handshake,
//! proximity/group routing and an Opus encode/decode boundary.
//!
//! This crate deliberately has no dependency on the server tick, region
//! scheduler or gameplay crates: the voice process is isolated.

mod jitter;
mod opus;
mod protocol;
mod server;

pub use jitter::{JitterBuffer, JitterFrame};
pub use opus::{OpusCodec, OpusError};
pub use protocol::{Packet, ProtocolError, VoiceErrorCode};
pub use server::{ClientInfo, Outbound, VoiceMetrics, VoiceServer};
