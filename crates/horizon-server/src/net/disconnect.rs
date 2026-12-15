//! Disconnect packets and their reason components (I1).
//!
//! In protocol 763 both `login` and `play` carry the reason as a **chat
//! component**: a `String` whose body is the component JSON. A plain string
//! would be read as the component's serialised form and rejected by a client, so
//! the reason always goes through [`horizon_text::Component`] — the same tested
//! JSON writer the status MOTD uses.
//!
//! The reason is server-authored text. Player names are validated before they
//! reach a reason, and the component writer escapes `"`/`\`/control characters,
//! so a reason can never break out of the JSON string.

use crate::net::state::ClientboundId;
use horizon_core::wire::{write_string_with_limit, VarInt, WireError};
use thiserror::Error;

/// Documented cap for a chat component field (`Chat`).
pub const MAX_REASON_BYTES: usize = 262_144;

#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum DisconnectError {
    #[error(transparent)]
    Wire(#[from] WireError),
}

/// The reason JSON for `reason` (plain text, no interaction events).
pub fn reason_component(reason: &str) -> String {
    horizon_text::Component::plain(reason).to_json()
}

/// Encodes a disconnect payload: `VarInt(id) || String(reason JSON)`.
pub fn encode(id: ClientboundId, reason: &str) -> Result<Vec<u8>, DisconnectError> {
    let json = reason_component(reason);
    let id = VarInt::new(id.0);
    let mut out = Vec::with_capacity(id.encoded_len() + json.len() + 3);
    id.write_to(&mut out);
    write_string_with_limit(&mut out, &json, MAX_REASON_BYTES)?;
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::net::state::login;
    use horizon_core::wire::read_string;

    #[test]
    fn reasons_are_json_components_with_the_documented_id() {
        let payload = encode(login::DISCONNECT, "Timed out").expect("encode");
        let (id, offset) = VarInt::read_from(&payload).expect("id");
        assert_eq!(id.value(), 0x00);
        let (json, used) = read_string(&payload[offset..]).expect("reason string");
        assert_eq!(offset + used, payload.len(), "no trailing bytes");
        assert_eq!(json, "{\"text\":\"Timed out\"}");
    }

    #[test]
    fn quotes_and_control_characters_cannot_escape_the_reason_string() {
        let payload = encode(login::DISCONNECT, "bad \"name\"\nline").expect("encode");
        let (_, offset) = VarInt::read_from(&payload).expect("id");
        let (json, _) = read_string(&payload[offset..]).expect("reason string");
        assert!(json.contains("\\\"name\\\""), "quotes escaped: {json}");
        assert!(!json.contains('\n'), "newline escaped: {json}");
        assert!(json.starts_with("{\"text\":\""));
    }

    #[test]
    fn an_oversized_reason_is_refused_instead_of_truncated() {
        match encode(login::DISCONNECT, &"a".repeat(MAX_REASON_BYTES)) {
            Err(DisconnectError::Wire(WireError::StringTooLong { max, .. })) => {
                assert_eq!(max, MAX_REASON_BYTES)
            }
            other => panic!("expected StringTooLong, got {other:?}"),
        }
    }
}
