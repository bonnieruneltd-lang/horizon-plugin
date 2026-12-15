//! Status state: `status request → JSON response`, then
//! `ping request → pong` echoing the client's `long` verbatim (ADR-0001 §6:
//! I0 owns handshake + status).
//!
//! The exchange is a fixed two-step conversation:
//!
//! 1. `handshaking` handshake with next state `status`;
//! 2. `status` status request, answered with the JSON;
//! 3. `status` ping request, answered with the same 8-byte `long`.
//!
//! A client may hang up after step 2 (vanilla does when it only wants the
//! server list entry); that is reported as [`StatusOutcome::ClosedWithoutPing`],
//! not as an error.
//!
//! Status Response payload (protocol 763), in this exact order:
//!
//! ```text
//! VarInt   packet id      0x00
//! String   JSON Response  (32767) = VarInt byte length + UTF-8 bytes
//! ```
//!
//! The string length prefix is not optional: a client that reads the first JSON
//! byte as the length truncates the body. [`encode_status_response`] writes it
//! through `horizon_core::wire::write_string`, and
//! `tests/fixtures/status_response.hex` pins the whole payload.

use crate::net::frame::{self, FrameError};
use crate::net::handshake::{Handshake, HandshakeError, NextState};
use crate::net::state::{status, ConnectionState};
use horizon_core::wire::{write_string, VarInt, WireError};
use serde::Serialize;
use std::sync::Arc;
use std::time::Duration;
use thiserror::Error;
use tokio::net::TcpStream;

/// Cap for an inbound status-state frame. The handshake is at most ~271 bytes
/// with a 255-byte host, so 4 KiB is generous and still bounds a hostile client.
///
/// This is a *read* cap only. The outbound status response is bounded by the
/// documented `JSON Response: String (32767)` instead, which
/// [`encode_status_response`] enforces.
pub const MAX_STATUS_FRAME: usize = 4_096;
/// Idle read timeout: a client that connects and says nothing must not hold a
/// connection task forever.
pub const STATUS_IDLE_TIMEOUT: Duration = Duration::from_secs(5);

/// Everything the status JSON needs, resolved once at startup.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StatusInfo {
    pub version_name: String,
    pub protocol: i32,
    pub max_players: u32,
    pub online: u32,
    pub motd: String,
}

impl StatusInfo {
    /// Builds the view model from the loaded config. The protocol number comes
    /// from the UI crate's protocol table, not from a second copy here.
    pub fn from_config(config: &crate::config::ServerConfig) -> Self {
        Self {
            version_name: config.rules.meta.minecraft_version.clone(),
            protocol: horizon_ui::PROTOCOL_VERSION,
            max_players: config.max_players,
            online: 0,
            motd: config.motd.clone(),
        }
    }

    /// The exact JSON body of the status response. Field order is the struct
    /// order; `tests/fixtures/status_response.json` is hand-authored and pinned,
    /// and `tests/fixtures/status_response.hex` is the same text with the
    /// documented `id + length` prefix.
    pub fn response_json(&self) -> String {
        let response = StatusResponse {
            version: StatusVersion {
                name: &self.version_name,
                protocol: self.protocol,
            },
            players: StatusPlayers {
                max: self.max_players,
                online: self.online,
                sample: Vec::new(),
            },
            description: description_value(&self.motd),
            enforces_secure_chat: false,
        };
        // This shape is always serialisable; an empty object keeps the "no
        // panic" rule if serde ever refuses.
        serde_json::to_string(&response).unwrap_or_else(|_| String::from("{}"))
    }
}

#[derive(Serialize)]
struct StatusResponse<'a> {
    version: StatusVersion<'a>,
    players: StatusPlayers,
    description: serde_json::Value,
    #[serde(rename = "enforcesSecureChat")]
    enforces_secure_chat: bool,
}

#[derive(Serialize)]
struct StatusVersion<'a> {
    name: &'a str,
    protocol: i32,
}

#[derive(Serialize)]
struct StatusPlayers {
    max: u32,
    online: u32,
    sample: Vec<serde_json::Value>,
}

/// Escapes the motd through the tested `horizon-text` JSON writer instead of a
/// hand-rolled string escape.
fn description_value(motd: &str) -> serde_json::Value {
    let json = horizon_text::Component::plain(motd).to_json();
    serde_json::from_str(&json).unwrap_or_else(|_| serde_json::Value::String(motd.to_string()))
}

/// How a status conversation ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StatusOutcome {
    /// Client pinged; the server echoed `payload` in the pong.
    Pinged { payload: i64 },
    /// Client read the status response and hung up before pinging.
    ClosedWithoutPing,
    /// Client asked for `login`; I1 owns that state machine, so the connection
    /// closes after the handshake instead of pretending to serve it.
    LoginNotSupported,
}

#[derive(Debug, Error)]
pub enum StatusError {
    #[error("status exchange timed out after {0:?}")]
    Timeout(Duration),
    #[error("unexpected packet id {id:#04x} in state {state}")]
    UnexpectedPacket { state: &'static str, id: i32 },
    #[error("packet payload has {actual} bytes, expected {expected}")]
    BadLength { expected: usize, actual: usize },
    #[error(transparent)]
    Frame(#[from] FrameError),
    #[error(transparent)]
    Wire(#[from] WireError),
    #[error(transparent)]
    Handshake(#[from] HandshakeError),
}

/// Serves one status connection and closes it (I0 one-call API).
///
/// Every read is bounded by [`MAX_STATUS_FRAME`] and by
/// [`STATUS_IDLE_TIMEOUT`], so a silent or hostile peer costs one bounded
/// buffer and at most one idle timeout.
pub async fn serve_connection(
    mut stream: TcpStream,
    info: Arc<StatusInfo>,
) -> Result<StatusOutcome, StatusError> {
    let payload = read_bounded(&mut stream).await?;
    let handshake = Handshake::decode(&payload)?;
    serve_after_handshake(stream, &handshake, info).await
}

/// Plays one `status` conversation after the handshake has already been read.
///
/// Split out in I1 so [`crate::net::connection`] can dispatch on
/// `handshake.next_state` without reading the handshake twice. The I0 wrapper
/// [`serve_connection`] keeps the original one-call API.
pub async fn serve_after_handshake(
    mut stream: TcpStream,
    handshake: &Handshake,
    info: Arc<StatusInfo>,
) -> Result<StatusOutcome, StatusError> {
    stream.set_nodelay(true).ok();
    if handshake.next_state == NextState::Login {
        return Ok(StatusOutcome::LoginNotSupported);
    }

    let payload = read_bounded(&mut stream).await?;
    let (id, offset) = VarInt::read_from(&payload)?;
    if id.value() != status::STATUS_REQUEST.0 {
        return Err(StatusError::UnexpectedPacket {
            state: ConnectionState::Status.as_str(),
            id: id.value(),
        });
    }
    if payload.len() != offset {
        return Err(StatusError::BadLength {
            expected: offset,
            actual: payload.len(),
        });
    }
    let response = encode_status_response(&info)?;
    frame::write_frame(&mut stream, &response).await?;

    let payload = match read_bounded(&mut stream).await {
        Ok(payload) => payload,
        Err(StatusError::Frame(FrameError::Truncated)) => {
            return Ok(StatusOutcome::ClosedWithoutPing)
        }
        Err(error) => return Err(error),
    };
    let (id, offset) = VarInt::read_from(&payload)?;
    if id.value() != status::PING_REQUEST.0 {
        return Err(StatusError::UnexpectedPacket {
            state: ConnectionState::Status.as_str(),
            id: id.value(),
        });
    }
    if payload.len() != offset + 8 {
        return Err(StatusError::BadLength {
            expected: offset + 8,
            actual: payload.len(),
        });
    }
    let mut bytes = [0u8; 8];
    bytes.copy_from_slice(&payload[offset..offset + 8]);
    let ping = i64::from_be_bytes(bytes);

    let mut pong = Vec::with_capacity(9);
    VarInt::new(status::PONG_RESPONSE.0).write_to(&mut pong);
    pong.extend_from_slice(&ping.to_be_bytes());
    frame::write_frame(&mut stream, &pong).await?;

    Ok(StatusOutcome::Pinged { payload: ping })
}

async fn read_bounded(stream: &mut TcpStream) -> Result<Vec<u8>, StatusError> {
    match tokio::time::timeout(
        STATUS_IDLE_TIMEOUT,
        frame::read_frame(stream, MAX_STATUS_FRAME),
    )
    .await
    {
        Ok(result) => Ok(result?),
        Err(_) => Err(StatusError::Timeout(STATUS_IDLE_TIMEOUT)),
    }
}

/// Encodes a serverbound status request payload (test/client helper).
pub fn encode_status_request() -> Vec<u8> {
    VarInt::new(status::STATUS_REQUEST.0).to_bytes()
}

/// Encodes the clientbound status response payload:
/// `VarInt(0x00)` packet id, then `JSON Response: String (32767)` — a `VarInt`
/// byte length followed by the UTF-8 JSON bytes.
///
/// The length prefix comes from `horizon_core::wire::write_string`, so the
/// documented 32767-byte cap is enforced here rather than implied by the frame
/// cap: a motd long enough to push the JSON past the cap yields
/// [`WireError::StringTooLong`] and the connection is closed, instead of sending
/// a body a vanilla client would reject.
///
/// `tests/fixtures/status_response.hex` pins the resulting bytes.
pub fn encode_status_response(info: &StatusInfo) -> Result<Vec<u8>, WireError> {
    let json = info.response_json();
    let id = VarInt::new(status::STATUS_RESPONSE.0);
    let length = VarInt::new(json.len() as i32);
    let mut payload = Vec::with_capacity(id.encoded_len() + length.encoded_len() + json.len());
    id.write_to(&mut payload);
    write_string(&mut payload, &json)?;
    Ok(payload)
}

/// Encodes a serverbound ping payload with the given `long` (client helper).
pub fn encode_ping(payload: i64) -> Vec<u8> {
    let mut out = Vec::with_capacity(9);
    VarInt::new(status::PING_REQUEST.0).write_to(&mut out);
    out.extend_from_slice(&payload.to_be_bytes());
    out
}
