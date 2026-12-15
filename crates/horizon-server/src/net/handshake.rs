//! Handshake packet (`handshaking` state) decode/encode.
//!
//! Fields, in order: protocol `VarInt`, server address `String (255)`, server
//! port `u16` big-endian, next-state `VarInt` (1 = status, 2 = login). The
//! decoder is strict: unknown ids, unknown next states and trailing bytes are
//! errors, and the host is capped at 255 bytes **before** the string is copied.

use crate::net::state::{handshaking, NEXT_STATE_LOGIN, NEXT_STATE_STATUS};
use horizon_core::wire::{read_string_with_limit, write_string_with_limit, VarInt, WireError};
use thiserror::Error;

/// Documented cap for the handshake server address (`String (255)`).
pub const HANDSHAKE_HOST_MAX_BYTES: usize = 255;

/// Largest handshake frame the server reads: 4 KiB.
///
/// A handshake is at most `id + protocol + 2 + 255 + 2 + next_state` = 266 bytes,
/// so 4 KiB is generous. The cap must be **per state**: reading the handshake
/// with the global 2 MiB [`crate::net::frame::MAX_FRAME_LEN`] lets a 3-byte
/// prefix (`ff ff 7f`) reserve 2 MiB of address space on every connection and
/// hold it for the whole handshake idle timeout (PROBE-0001).
pub const MAX_HANDSHAKE_FRAME: usize = 4_096;

/// The state the client asks for after the handshake.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NextState {
    Status,
    Login,
}

/// A decoded handshake.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Handshake {
    pub protocol: i32,
    pub server_address: String,
    pub server_port: u16,
    pub next_state: NextState,
}

#[derive(Debug, Error, PartialEq, Eq)]
pub enum HandshakeError {
    #[error("packet id {0:#04x} is not the handshaking packet")]
    UnexpectedPacketId(i32),
    #[error("handshake next state {0} is neither status (1) nor login (2)")]
    UnknownNextState(i32),
    #[error("handshake has {0} trailing bytes")]
    TrailingBytes(usize),
    #[error(transparent)]
    Wire(#[from] WireError),
}

impl Handshake {
    /// Decodes a full handshake payload (packet id + fields).
    pub fn decode(payload: &[u8]) -> Result<Self, HandshakeError> {
        let (id, mut offset) = VarInt::read_from(payload)?;
        if id.value() != handshaking::HANDSHAKE.0 {
            return Err(HandshakeError::UnexpectedPacketId(id.value()));
        }
        let (protocol, used) = VarInt::read_from(&payload[offset..])?;
        offset += used;
        let (server_address, used) =
            read_string_with_limit(&payload[offset..], HANDSHAKE_HOST_MAX_BYTES)?;
        offset += used;
        if payload.len() < offset + 2 {
            return Err(HandshakeError::Wire(WireError::Truncated {
                needed: 2,
                available: payload.len().saturating_sub(offset),
            }));
        }
        let server_port = u16::from_be_bytes([payload[offset], payload[offset + 1]]);
        offset += 2;
        let (next_state, used) = VarInt::read_from(&payload[offset..])?;
        offset += used;
        if offset != payload.len() {
            return Err(HandshakeError::TrailingBytes(payload.len() - offset));
        }
        let next_state = match next_state.value() {
            NEXT_STATE_STATUS => NextState::Status,
            NEXT_STATE_LOGIN => NextState::Login,
            other => return Err(HandshakeError::UnknownNextState(other)),
        };
        Ok(Self {
            protocol: protocol.value(),
            server_address,
            server_port,
            next_state,
        })
    }

    /// Encodes the payload (packet id + fields). Used by the status client in
    /// the integration tests and as a cross-check for the hex fixture.
    pub fn encode(&self) -> Result<Vec<u8>, WireError> {
        let mut out = Vec::new();
        VarInt::new(handshaking::HANDSHAKE.0).write_to(&mut out);
        VarInt::new(self.protocol).write_to(&mut out);
        write_string_with_limit(&mut out, &self.server_address, HANDSHAKE_HOST_MAX_BYTES)?;
        out.extend_from_slice(&self.server_port.to_be_bytes());
        let next_state = match self.next_state {
            NextState::Status => NEXT_STATE_STATUS,
            NextState::Login => NEXT_STATE_LOGIN,
        };
        VarInt::new(next_state).write_to(&mut out);
        Ok(out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::net::frame::MAX_FRAME_LEN;

    /// `id(1) + protocol(5) + host len(2) + host(255) + port(2) + next state(1)`.
    const LARGEST_LEGAL_HANDSHAKE: usize = 1 + 5 + 2 + HANDSHAKE_HOST_MAX_BYTES + 2 + 1;

    #[test]
    fn the_handshake_cap_fits_a_legal_handshake_and_not_a_hostile_one() {
        // Compile-time pins, deliberately: a constant that breaks the PROBE-0001
        // contract must fail the build, not a runtime test on one code path.
        const { assert!(LARGEST_LEGAL_HANDSHAKE == 266) };
        const { assert!(MAX_HANDSHAKE_FRAME > LARGEST_LEGAL_HANDSHAKE) };
        const {
            assert!(
                MAX_HANDSHAKE_FRAME < MAX_FRAME_LEN,
                "the handshake must not inherit the 2 MiB play cap: a `ff ff 7f` prefix \
                 would reserve 2 MiB per connection (PROBE-0001)"
            )
        };
    }
}
