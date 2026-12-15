//! Login state (I1): `Login Start` → `Set Compression` → `Login Success` →
//! **play**.
//!
//! Protocol 763 has no `Login Acknowledged` (that is 1.20.2 / protocol 764): the
//! client leaves the login state the instant it receives `Login Success` and
//! sends nothing back in login. The server therefore enters play directly after
//! writing `Login Success`; waiting for an ack would time out a vanilla 1.20.1
//! client forever.
//!
//! Horizon is **offline-mode** (no session server, no encryption): the login is
//! a name and an optional client-supplied UUID, and the server answers the
//! optional UUID with the vanilla derivation
//! [`crate::net::uuid::offline_uuid`]. `Encryption Request`/`Response` ids are
//! reserved and refused rather than silently ignored.
//!
//! `Login Start` layout (protocol 763):
//!
//! ```text
//! VarInt   packet id       0x00
//! String   name            (16) — [A-Za-z0-9_]{1,16}
//! Boolean  has player uuid
//! UUID     player uuid     present only when the flag is 1
//! ```
//!
//! Reading chosen where the specification is silent: a `Login Start` whose
//! payload ends right after the name is accepted as "no UUID" (some clients
//! omit the flag entirely), while **trailing** bytes after the UUID are an
//! error. Vanilla 1.20.1 always writes the flag, so this only widens
//! compatibility by one field and never lets junk through.
//!
//! `Login Success` layout:
//!
//! ```text
//! VarInt   packet id       0x02
//! UUID     player uuid     16 bytes
//! String   username        (16)
//! VarInt   properties      0 — offline mode carries no profile properties
//! ```

use crate::net::disconnect;
use crate::net::state::login;
use crate::net::uuid::offline_uuid;
use horizon_core::wire::{read_string_with_limit, write_string_with_limit, VarInt, WireError};
use std::time::Duration;
use thiserror::Error;

/// `String (16)`: the documented player-name cap.
pub const LOGIN_NAME_MAX_BYTES: usize = 16;
/// Largest login-state frame the server reads. `Login Start` is at most 40
/// bytes (`id + 1 + 16 + 1 + 16`), so 1 KiB is generous and still bounds a
/// hostile peer.
pub const MAX_LOGIN_FRAME: usize = 1_024;
/// Idle timeout waiting for `Login Start`.
pub const LOGIN_IDLE_TIMEOUT: Duration = Duration::from_secs(30);

/// A decoded `Login Start`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LoginStart {
    /// The requested name, already validated.
    pub name: String,
    /// The UUID the client claims, if it sent one. Unverified in offline mode;
    /// the server always uses [`Self::resolved_uuid`].
    pub uuid: Option<[u8; 16]>,
}

impl LoginStart {
    /// The UUID this login is assigned: always the offline-mode derivation.
    pub fn resolved_uuid(&self) -> [u8; 16] {
        offline_uuid(&self.name)
    }

    /// Decodes a full `Login Start` payload (packet id + fields).
    pub fn decode(payload: &[u8]) -> Result<Self, LoginError> {
        let (id, mut offset) = VarInt::read_from(payload)?;
        if id.value() != login::LOGIN_START.0 {
            return Err(LoginError::UnexpectedPacketId {
                state: "login",
                id: id.value(),
            });
        }
        let (name, used) = read_string_with_limit(&payload[offset..], LOGIN_NAME_MAX_BYTES)?;
        offset += used;
        validate_name(&name)?;
        let mut uuid = None;
        if payload.len() > offset {
            let flag = payload[offset];
            offset += 1;
            match flag {
                0 => {}
                1 => {
                    let available = payload.len().saturating_sub(offset);
                    if available < 16 {
                        return Err(LoginError::TruncatedUuid { available });
                    }
                    let mut bytes = [0u8; 16];
                    bytes.copy_from_slice(&payload[offset..offset + 16]);
                    offset += 16;
                    uuid = Some(bytes);
                }
                other => return Err(LoginError::InvalidUuidFlag(other)),
            }
        }
        if offset != payload.len() {
            return Err(LoginError::TrailingBytes(payload.len() - offset));
        }
        Ok(Self { name, uuid })
    }

    /// Encodes the payload. Used by the spec client in the integration tests.
    pub fn encode(&self) -> Result<Vec<u8>, LoginError> {
        let mut out = Vec::with_capacity(2 + self.name.len() + 17);
        VarInt::new(login::LOGIN_START.0).write_to(&mut out);
        write_string_with_limit(&mut out, &self.name, LOGIN_NAME_MAX_BYTES)?;
        match self.uuid {
            None => out.push(0),
            Some(uuid) => {
                out.push(1);
                out.extend_from_slice(&uuid);
            }
        }
        Ok(out)
    }
}

/// Enforces the documented player-name grammar: `[A-Za-z0-9_]{1,16}`.
///
/// Names are hashed into the offline UUID and printed in logs and disconnect
/// reasons, so anything outside that set (control characters, spaces, markup,
/// path separators) is refused at the door.
pub fn validate_name(name: &str) -> Result<(), LoginError> {
    if name.is_empty() {
        return Err(LoginError::InvalidName("name is empty".into()));
    }
    if name.len() > LOGIN_NAME_MAX_BYTES {
        return Err(LoginError::InvalidName(format!(
            "name is {} bytes, above the {LOGIN_NAME_MAX_BYTES}-byte cap",
            name.len()
        )));
    }
    if let Some(character) = name
        .chars()
        .find(|character| !(character.is_ascii_alphanumeric() || *character == '_'))
    {
        return Err(LoginError::InvalidName(format!(
            "character {character:?} is outside [A-Za-z0-9_]"
        )));
    }
    Ok(())
}

/// Encodes `Login Success` for an offline-mode player: no profile properties.
pub fn encode_login_success(uuid: &[u8; 16], name: &str) -> Result<Vec<u8>, LoginError> {
    validate_name(name)?;
    let mut out = Vec::with_capacity(20 + name.len());
    VarInt::new(login::SUCCESS.0).write_to(&mut out);
    out.extend_from_slice(uuid);
    write_string_with_limit(&mut out, name, LOGIN_NAME_MAX_BYTES)?;
    VarInt::new(0).write_to(&mut out);
    Ok(out)
}

/// Encodes a login-state `Disconnect` carrying `reason` as a chat component.
pub fn encode_disconnect(reason: &str) -> Result<Vec<u8>, LoginError> {
    disconnect::encode(login::DISCONNECT, reason).map_err(LoginError::Disconnect)
}

/// Encodes `Set Compression` (login clientbound `0x03`).
pub fn encode_set_compression(threshold: i32) -> Vec<u8> {
    crate::net::compression::encode_set_compression(threshold)
}

/// A rejected login payload. Every variant is reachable from untrusted bytes.
#[derive(Debug, Error, PartialEq, Eq)]
pub enum LoginError {
    #[error("unexpected packet id {id:#04x} in state {state}")]
    UnexpectedPacketId { state: &'static str, id: i32 },
    #[error("name {0:?} is not a legal player name")]
    InvalidName(String),
    #[error("uuid flag {0} is neither 0 nor 1")]
    InvalidUuidFlag(u8),
    #[error("uuid flag is set but only {available} of 16 uuid bytes arrived")]
    TruncatedUuid { available: usize },
    #[error("login start has {0} trailing bytes")]
    TrailingBytes(usize),
    #[error(transparent)]
    Wire(#[from] WireError),
    #[error(transparent)]
    Disconnect(#[from] disconnect::DisconnectError),
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::net::uuid::format_uuid;

    #[test]
    fn login_start_round_trips_with_and_without_a_uuid() {
        let with_uuid = LoginStart {
            name: "Steve".to_string(),
            uuid: Some([0x11; 16]),
        };
        assert_eq!(
            LoginStart::decode(&with_uuid.encode().unwrap()),
            Ok(with_uuid)
        );

        let without = LoginStart {
            name: "Alex_99".to_string(),
            uuid: None,
        };
        let payload = without.encode().unwrap();
        assert_eq!(LoginStart::decode(&payload), Ok(without.clone()));

        // A payload that stops right after the name is read as "no UUID".
        let mut name_only = Vec::new();
        VarInt::new(login::LOGIN_START.0).write_to(&mut name_only);
        write_string_with_limit(&mut name_only, "Alex", 16).unwrap();
        assert_eq!(
            LoginStart::decode(&name_only),
            Ok(LoginStart {
                name: "Alex".to_string(),
                uuid: None
            })
        );
    }

    #[test]
    fn login_start_rejects_every_documented_malformation() {
        // Not Login Start.
        assert!(matches!(
            LoginStart::decode(&[0x01, 0x00]),
            Err(LoginError::UnexpectedPacketId { id: 0x01, .. })
        ));
        // Empty name.
        assert!(matches!(
            LoginStart::decode(&[0x00, 0x00]),
            Err(LoginError::InvalidName(_))
        ));
        // 17-byte name.
        let mut long = vec![0x00, 17];
        long.extend_from_slice(b"abcdefghijklmnopq");
        assert!(matches!(
            LoginStart::decode(&long),
            Err(LoginError::Wire(WireError::StringTooLong { len: 17, .. }))
        ));
        // Name outside the grammar.
        let mut bad = vec![0x00, 4];
        bad.extend_from_slice(b"a b\n");
        assert!(matches!(
            LoginStart::decode(&bad),
            Err(LoginError::InvalidName(_))
        ));
        // UUID flag 2.
        let mut flag = vec![0x00, 5];
        flag.extend_from_slice(b"Steve");
        flag.push(2);
        assert_eq!(
            LoginStart::decode(&flag),
            Err(LoginError::InvalidUuidFlag(2))
        );
        // UUID flag set, 15 bytes follow.
        let mut short = vec![0x00, 5];
        short.extend_from_slice(b"Steve");
        short.push(1);
        short.extend_from_slice(&[0u8; 15]);
        assert_eq!(
            LoginStart::decode(&short),
            Err(LoginError::TruncatedUuid { available: 15 })
        );
        // Trailing byte after the uuid.
        let mut trailing = vec![0x00, 5];
        trailing.extend_from_slice(b"Steve");
        trailing.push(1);
        trailing.extend_from_slice(&[0u8; 16]);
        trailing.push(0x00);
        assert_eq!(
            LoginStart::decode(&trailing),
            Err(LoginError::TrailingBytes(1))
        );
        // Invalid UTF-8 in the name.
        let utf8 = vec![0x00, 2, 0xc3, 0x28];
        assert!(matches!(
            LoginStart::decode(&utf8),
            Err(LoginError::Wire(WireError::InvalidUtf8))
        ));
    }

    #[test]
    fn login_success_pins_the_offline_layout() {
        let uuid = offline_uuid("Steve");
        let payload = encode_login_success(&uuid, "Steve").expect("encode");
        assert_eq!(payload[0], 0x02);
        assert_eq!(&payload[1..17], &uuid);
        assert_eq!(payload[17], 5, "name length");
        assert_eq!(&payload[18..23], b"Steve");
        assert_eq!(payload[23], 0, "no profile properties");
        assert_eq!(payload.len(), 24);
        assert_eq!(format_uuid(&uuid), "5627dd98-e6be-3c21-b8a8-e92344183641");

        assert!(matches!(
            encode_login_success(&uuid, "not a name"),
            Err(LoginError::InvalidName(_))
        ));
    }
}
