//! Play state: keep-alive, teleport confirmation and disconnect (I1 + I2b).
//!
//! ```text
//! clientbound Keep Alive     VarInt(id) || Long(keep_alive_id)
//! serverbound Keep Alive     VarInt(id) || Long(keep_alive_id)   (echoed)
//! serverbound Confirm Teleportation
//!                            VarInt(id) || VarInt(teleport_id)
//! clientbound Disconnect     VarInt(id) || String(reason JSON)
//! ```
//!
//! **No packet-id numbers appear here.** Play-state ids are read from
//! `horizon_ui::proto::{clientbound, serverbound}` (the single id table) and
//! passed in as [`ClientboundId`]/[`ServerboundId`], so the server cannot drift
//! from the UI crate's table.
//!
//! `Confirm Teleportation` (I2b) is the client's echo of the
//! `Synchronize Player Position` the join handshake sends; a teleport is only
//! complete once the echo arrives. Every other serverbound id is
//! [`PlayError::UnknownPacketId`] carrying the id, so the play loop can name it
//! in the disconnect reason.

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

/// A serverbound play packet this server understands (I2b).
///
/// Protocol 763 play has many serverbound packets; I2b accepts exactly the two
/// it can honour, and every other id is an error that names the id.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ServerboundPlay {
    /// The echo of a clientbound keep-alive.
    KeepAlive(i64),
    /// The echo of a clientbound `Synchronize Player Position`.
    ConfirmTeleportation(i32),
}

/// Decodes one serverbound play payload against the ids from the UI table.
///
/// Only these two packets are accepted; anything else is
/// [`PlayError::UnknownPacketId`] with the id the peer sent, so the disconnect
/// reason can name it.
pub fn decode_serverbound(
    keep_alive: ServerboundId,
    confirm_teleportation: ServerboundId,
    payload: &[u8],
) -> Result<ServerboundPlay, PlayError> {
    let (packet_id, _) = VarInt::read_from(payload)?;
    if packet_id.value() == keep_alive.0 {
        return decode_keep_alive(keep_alive, payload).map(ServerboundPlay::KeepAlive);
    }
    if packet_id.value() == confirm_teleportation.0 {
        return decode_confirm_teleportation(confirm_teleportation, payload)
            .map(ServerboundPlay::ConfirmTeleportation);
    }
    Err(PlayError::UnknownPacketId {
        state: "play",
        id: packet_id.value(),
    })
}

/// Decodes a serverbound `Confirm Teleportation`: `VarInt(id) || VarInt(teleport)`.
pub fn decode_confirm_teleportation(id: ServerboundId, payload: &[u8]) -> Result<i32, PlayError> {
    let (packet_id, offset) = VarInt::read_from(payload)?;
    if packet_id.value() != id.0 {
        return Err(PlayError::UnknownPacketId {
            state: "play",
            id: packet_id.value(),
        });
    }
    let (teleport_id, used) = VarInt::read_from(&payload[offset..])?;
    if payload.len() != offset + used {
        return Err(PlayError::BadLength {
            packet: "confirm teleportation",
            expected: offset + used,
            actual: payload.len(),
        });
    }
    Ok(teleport_id.value())
}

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

    #[test]
    fn serverbound_play_accepts_keep_alive_and_confirm_teleportation() {
        let keep_alive = ServerboundId(horizon_ui::serverbound::KEEP_ALIVE);
        let confirm = ServerboundId(horizon_ui::serverbound::CONFIRM_TELEPORTATION);

        let mut echo = VarInt::new(keep_alive.0).to_bytes();
        echo.extend_from_slice(&7i64.to_be_bytes());
        assert_eq!(
            decode_serverbound(keep_alive, confirm, &echo),
            Ok(ServerboundPlay::KeepAlive(7))
        );

        let mut ack = VarInt::new(confirm.0).to_bytes();
        VarInt::new(1).write_to(&mut ack);
        assert_eq!(
            decode_serverbound(keep_alive, confirm, &ack),
            Ok(ServerboundPlay::ConfirmTeleportation(1))
        );

        // The 764 `Login Acknowledged` id (0x03) is not a 763 play packet, and
        // the error carries the id so the disconnect can name it.
        assert_eq!(
            decode_serverbound(keep_alive, confirm, &[0x03]),
            Err(PlayError::UnknownPacketId {
                state: "play",
                id: 0x03
            })
        );

        // A confirm with trailing bytes is refused rather than truncated, and a
        // confirm with no teleport id is a wire error — never teleport id 0.
        let mut long = VarInt::new(confirm.0).to_bytes();
        VarInt::new(1).write_to(&mut long);
        long.push(0);
        assert!(matches!(
            decode_serverbound(keep_alive, confirm, &long),
            Err(PlayError::BadLength {
                packet: "confirm teleportation",
                expected: 2,
                actual: 3
            })
        ));
        let truncated = VarInt::new(confirm.0).to_bytes();
        assert!(matches!(
            decode_serverbound(keep_alive, confirm, &truncated),
            Err(PlayError::Wire(WireError::Truncated { .. }))
        ));
    }
}
