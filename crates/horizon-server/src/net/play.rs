//! Play state (I1): keep-alive and disconnect.
//!
//! I1 carries exactly two packets in each direction after the login state
//! machine hands the connection over:
//!
//! ```text
//! clientbound Keep Alive     VarInt(id) || Long(keep_alive_id)
//! serverbound Keep Alive     VarInt(id) || Long(keep_alive_id)   (echoed)
//! clientbound Disconnect     VarInt(id) || String(reason JSON)
//! ```
//!
//! **No packet-id numbers appear here.** Play-state ids are read from
//! `horizon_ui::proto::{clientbound, serverbound}` (the single id table) and
//! passed in as [`ClientboundId`]/[`ServerboundId`], so the server cannot drift
//! from the UI crate's table.
//!
//! The world payloads (Join Game, chunks, position) belong to I2; until then a
//! client that logs in sees keep-alives and nothing else, which is a documented
//! I1 gap rather than a half-sent world.

use crate::net::state::{ClientboundId, ServerboundId};
use horizon_core::wire::{VarInt, WireError};
use thiserror::Error;

/// Largest play-state frame the server reads in I1.
///
/// The only serverbound play packet I1 accepts is a keep-alive echo (9 bytes),
/// so 32 KiB is generous. I2 raises this together with the world payloads it
/// starts to accept, and the decompressed-size cap follows the same value.
pub const MAX_PLAY_FRAME: usize = 32 * 1024;

/// Encodes a clientbound keep-alive body for the given play-state id.
pub fn encode_keep_alive(id: ClientboundId, payload: i64) -> Vec<u8> {
    let mut out = Vec::with_capacity(9);
    VarInt::new(id.0).write_to(&mut out);
    out.extend_from_slice(&payload.to_be_bytes());
    out
}

/// Decodes a serverbound keep-alive echo, checking the id and the exact length.
pub fn decode_keep_alive(id: ServerboundId, payload: &[u8]) -> Result<i64, PlayError> {
    let (packet_id, offset) = VarInt::read_from(payload)?;
    if packet_id.value() != id.0 {
        return Err(PlayError::UnknownPacketId {
            state: "play",
            id: packet_id.value(),
        });
    }
    let available = payload.len() - offset;
    if available != 8 {
        return Err(PlayError::BadLength {
            packet: "keep alive",
            expected: 8,
            actual: available,
        });
    }
    let mut bytes = [0u8; 8];
    bytes.copy_from_slice(&payload[offset..offset + 8]);
    Ok(i64::from_be_bytes(bytes))
}

/// A rejected play payload. Every variant is reachable from untrusted bytes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Error)]
pub enum PlayError {
    #[error("packet id {id:#04x} is not a packet I1 accepts in state {state}")]
    UnknownPacketId { state: &'static str, id: i32 },
    #[error("{packet} payload has {actual} bytes, expected {expected}")]
    BadLength {
        packet: &'static str,
        expected: usize,
        actual: usize,
    },
    #[error(transparent)]
    Wire(#[from] WireError),
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keep_alive_round_trips_and_pins_the_layout() {
        // The ids come from the UI table, so this test cannot pin a number no
        // client will send. The documented values themselves are pinned once, in
        // `tests/codec_goldens.rs`.
        let clientbound = ClientboundId(horizon_ui::clientbound::KEEP_ALIVE);
        let serverbound = ServerboundId(horizon_ui::serverbound::KEEP_ALIVE);
        let bytes = encode_keep_alive(clientbound, 0x0102_0304_0506_0708);
        assert_eq!(bytes.len(), 9, "one VarInt id plus the long");
        assert_eq!(bytes[0], horizon_ui::clientbound::KEEP_ALIVE as u8);
        assert_eq!(
            &bytes[1..],
            &0x0102_0304_0506_0708i64.to_be_bytes(),
            "the long is big-endian"
        );
        // The echo has the same shape with the serverbound id.
        let mut echo = VarInt::new(horizon_ui::serverbound::KEEP_ALIVE).to_bytes();
        echo.extend_from_slice(&0x0102_0304_0506_0708i64.to_be_bytes());
        assert_eq!(
            decode_keep_alive(serverbound, &echo),
            Ok(0x0102_0304_0506_0708)
        );
    }

    #[test]
    fn keep_alive_rejects_wrong_id_and_wrong_length() {
        let serverbound = ServerboundId(horizon_ui::serverbound::KEEP_ALIVE);
        // The play pong id is a different packet in the same state and
        // direction: a useful "wrong id that is still legal play" probe.
        let wrong = horizon_ui::serverbound::PONG;
        let mut wrong_id = VarInt::new(wrong).to_bytes();
        wrong_id.extend_from_slice(&1i64.to_be_bytes());
        assert_eq!(
            decode_keep_alive(serverbound, &wrong_id),
            Err(PlayError::UnknownPacketId {
                state: "play",
                id: wrong
            })
        );

        let mut short = VarInt::new(horizon_ui::serverbound::KEEP_ALIVE).to_bytes();
        short.extend_from_slice(&[0u8; 7]);
        assert_eq!(
            decode_keep_alive(serverbound, &short),
            Err(PlayError::BadLength {
                packet: "keep alive",
                expected: 8,
                actual: 7
            })
        );
        assert!(matches!(
            decode_keep_alive(serverbound, &[]),
            Err(PlayError::Wire(WireError::Truncated { .. }))
        ));
    }
}
