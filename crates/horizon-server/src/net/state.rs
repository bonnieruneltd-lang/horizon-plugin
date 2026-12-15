//! Connection states and the **state-scoped** packet-id tables (ADR-0001 §3/§6).
//!
//! A packet id only means something inside a state: `0x00` is the handshake in
//! `handshaking`, the status request in `status` serverbound, and the status
//! response in `status` clientbound. The constants are grouped per state and the
//! direction is carried by the type, so a call site cannot pass a clientbound id
//! where a serverbound one is expected. `tests/codec_goldens.rs` is the
//! authoritative numeric table; prose does not duplicate the numbers.

/// A serverbound (client → server) packet id.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct ServerboundId(pub i32);

/// A clientbound (server → client) packet id.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct ClientboundId(pub i32);

/// The protocol state a connection is in.
///
/// I0 implements `Handshaking` and `Status`; I1 adds `Login` and `Play`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ConnectionState {
    Handshaking,
    Status,
}

impl ConnectionState {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Handshaking => "handshaking",
            Self::Status => "status",
        }
    }
}

impl std::fmt::Display for ConnectionState {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.as_str())
    }
}

/// `handshaking` state.
pub mod handshaking {
    use super::ServerboundId;

    /// The one serverbound handshake packet.
    pub const HANDSHAKE: ServerboundId = ServerboundId(0x00);
}

/// `status` state. Two directions legitimately reuse `0x00` and `0x01`.
pub mod status {
    use super::{ClientboundId, ServerboundId};

    pub const STATUS_REQUEST: ServerboundId = ServerboundId(0x00);
    pub const PING_REQUEST: ServerboundId = ServerboundId(0x01);
    pub const STATUS_RESPONSE: ClientboundId = ClientboundId(0x00);
    pub const PONG_RESPONSE: ClientboundId = ClientboundId(0x01);
}

/// Handshake `next state` values for protocol 763.
pub const NEXT_STATE_STATUS: i32 = 1;
/// Handshake `next state` value for login. I1 owns that state machine.
pub const NEXT_STATE_LOGIN: i32 = 2;
