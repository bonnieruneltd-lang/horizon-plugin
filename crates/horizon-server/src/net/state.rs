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
/// I0 implemented `Handshaking` and `Status`; I1 adds `Login` and `Play`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ConnectionState {
    Handshaking,
    Status,
    Login,
    Play,
}

impl ConnectionState {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Handshaking => "handshaking",
            Self::Status => "status",
            Self::Login => "login",
            Self::Play => "play",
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

/// `login` state. Ids are state-scoped: `0x00` is `Disconnect` clientbound and
/// `Login Start` serverbound.
///
/// Login framing is ours: the lead developer's I1 contract keeps login-state ids
/// in `net` and reserves `horizon_ui::proto` for play-state payloads. Play-state
/// ids (keep-alive, play disconnect) are read from `horizon_ui::proto` and are
/// deliberately **not** duplicated here.
pub mod login {
    use super::{ClientboundId, ServerboundId};

    /// Clientbound `Disconnect` (reason: chat component JSON).
    pub const DISCONNECT: ClientboundId = ClientboundId(0x00);
    /// Clientbound `Encryption Request`. Never sent: Horizon is offline-mode
    /// only in I1, so the id is reserved and not produced.
    pub const ENCRYPTION_REQUEST: ClientboundId = ClientboundId(0x01);
    /// Clientbound `Login Success`.
    pub const SUCCESS: ClientboundId = ClientboundId(0x02);
    /// Clientbound `Set Compression`.
    pub const SET_COMPRESSION: ClientboundId = ClientboundId(0x03);
    /// Clientbound `Login Plugin Request`. Reserved, not produced.
    pub const PLUGIN_REQUEST: ClientboundId = ClientboundId(0x04);

    /// Serverbound `Login Start`: name `String (16)`, optional UUID.
    pub const LOGIN_START: ServerboundId = ServerboundId(0x00);
    /// Serverbound `Encryption Response`. Reserved, refused.
    pub const ENCRYPTION_RESPONSE: ServerboundId = ServerboundId(0x01);
    /// Serverbound `Login Plugin Response`. Reserved, refused.
    pub const PLUGIN_RESPONSE: ServerboundId = ServerboundId(0x02);
}

// Deliberately absent: `Login Acknowledged`. Protocol 764 (1.20.2) added that
// packet with the configuration state; protocol 763 has no login-state packet
// after `Login Success`, so the server must enter play the moment it writes
// `Login Success`. Do not add it back to this table.

/// Handshake `next state` values for protocol 763.
pub const NEXT_STATE_STATUS: i32 = 1;
/// Handshake `next state` value for login (I1 owns that state machine).
pub const NEXT_STATE_LOGIN: i32 = 2;
