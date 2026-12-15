//! The status-state conversation as a client plays it, plus the raw handles the
//! attacks need.
//!
//! The happy path is fixed by the documented exchange:
//!
//! 1. `handshaking` handshake:
//!    `VarInt(0x00) || VarInt(protocol) || String(host) || u16(port) || VarInt(next_state)`;
//! 2. `status` request: `VarInt(0x00)`;
//! 3. clientbound status response: `VarInt(0x00) || String(32767) JSON`;
//! 4. `status` ping: `VarInt(0x01) || i64 BE`;
//! 5. clientbound pong: `VarInt(0x01) || i64 BE` echoing the ping verbatim.
//!
//! Everything is blocking `std::net`; the tests that need concurrency spawn
//! threads or drive several clients from a tokio task.

use crate::codec::{self, Frame, ProtoError};
use std::io::{Read, Write};
use std::net::{Shutdown, SocketAddr, TcpStream};
use std::time::{Duration, Instant};

/// The protocol this probe speaks.
pub const PROTOCOL_763: i32 = 763;
/// Handshake `next state` for status.
pub const NEXT_STATE_STATUS: i32 = 1;
/// Handshake `next state` for login.
pub const NEXT_STATE_LOGIN: i32 = 2;
/// Serverbound `status` packet ids.
pub const STATUS_REQUEST: i32 = 0x00;
pub const PING_REQUEST: i32 = 0x01;
/// Clientbound `status` packet ids.
pub const STATUS_RESPONSE: i32 = 0x00;
pub const PONG_RESPONSE: i32 = 0x01;
/// Documented cap for the status JSON: `String (32767)`.
pub const MAX_STATUS_JSON: usize = 32_767;
/// Documented canonical width of a 21-bit frame length prefix.
pub const MAX_PREFIX_BYTES: usize = 3;
/// Cap the probe applies to a clientbound frame before allocating it.
pub const MAX_CLIENTBOUND_FRAME: usize = 65_536;
/// The `long` used by the post-abuse health check.
pub const HEALTH_PING: i64 = 0x484f_5249_5a4f_4e31; // "HORIZON1"

/// A decoded clientbound status response.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StatusResponse {
    /// Packet id, always `0x00` in `status`.
    pub id: i32,
    /// The raw length-prefix bytes of the carrying frame.
    pub frame_prefix: Vec<u8>,
    /// The decoded JSON text.
    pub json: String,
    /// JSON length in UTF-8 bytes (what the string prefix must say).
    pub json_bytes: usize,
}

/// A decoded clientbound pong.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Pong {
    /// Packet id, always `0x01` in `status`.
    pub id: i32,
    /// The echoed `long`.
    pub payload: i64,
    /// The echoed bytes exactly as they arrived.
    pub payload_bytes: [u8; 8],
}

/// What happened when a connection was expected to be closed by the server.
#[derive(Debug, Clone)]
pub struct CloseObservation {
    /// True when the peer closed (or reset) the connection before the deadline.
    pub closed: bool,
    /// How long that took, measured from the call.
    pub closed_after: Duration,
    /// Any bytes the server sent before closing (a status response it owed us,
    /// or an unrequested one).
    pub trailing: Vec<u8>,
    /// The last socket error, if the close came as a reset rather than EOF.
    pub last_error: Option<String>,
}

/// One status connection.
pub struct StatusClient {
    stream: TcpStream,
}

impl StatusClient {
    /// Connects with a bounded connect timeout.
    pub fn connect(addr: SocketAddr) -> Result<Self, ProtoError> {
        let stream = TcpStream::connect_timeout(&addr, Duration::from_secs(5))
            .map_err(|error| ProtoError::Io(format!("connect {addr}: {error}")))?;
        stream
            .set_nodelay(true)
            .map_err(|error| ProtoError::Io(error.to_string()))?;
        stream
            .set_read_timeout(Some(Duration::from_secs(10)))
            .map_err(|error| ProtoError::Io(error.to_string()))?;
        stream
            .set_write_timeout(Some(Duration::from_secs(10)))
            .map_err(|error| ProtoError::Io(error.to_string()))?;
        Ok(Self { stream })
    }

    pub fn set_read_timeout(&self, timeout: Duration) -> Result<(), ProtoError> {
        self.stream
            .set_read_timeout(Some(timeout))
            .map_err(|error| ProtoError::Io(error.to_string()))
    }

    /// Writes raw bytes (attacks) and flushes them.
    pub fn write_raw(&mut self, bytes: &[u8]) -> Result<(), ProtoError> {
        self.stream
            .write_all(bytes)
            .and_then(|()| self.stream.flush())
            .map_err(|error| ProtoError::Io(error.to_string()))
    }

    /// Sends a framed payload.
    pub fn write_packet(&mut self, payload: &[u8]) -> Result<(), ProtoError> {
        self.write_raw(&codec::frame(payload))
    }

    /// Sends the `handshaking` handshake with the documented field order.
    pub fn handshake(
        &mut self,
        protocol: i32,
        host: &str,
        port: u16,
        next_state: i32,
    ) -> Result<(), ProtoError> {
        let mut payload = codec::varint(0x00);
        payload.extend_from_slice(&codec::varint(protocol));
        codec::write_string(&mut payload, host, 255)?;
        payload.extend_from_slice(&port.to_be_bytes());
        payload.extend_from_slice(&codec::varint(next_state));
        self.write_packet(&payload)
    }

    /// Sends the `status` request (`0x00`, no body).
    pub fn status_request(&mut self) -> Result<(), ProtoError> {
        self.write_packet(&codec::varint(STATUS_REQUEST))
    }

    /// Sends a ping with the given `long`.
    pub fn ping(&mut self, payload: i64) -> Result<(), ProtoError> {
        let mut bytes = codec::varint(PING_REQUEST);
        bytes.extend_from_slice(&payload.to_be_bytes());
        self.write_packet(&bytes)
    }

    /// Half-closes the write side (a vanilla client's "I am done sending").
    pub fn shutdown_write(&mut self) -> Result<(), ProtoError> {
        self.stream
            .shutdown(Shutdown::Write)
            .map_err(|error| ProtoError::Io(error.to_string()))
    }

    /// Reads one clientbound frame with the probe's own caps.
    pub fn read_frame(&mut self) -> Result<Frame, ProtoError> {
        codec::read_frame_with_cap(&mut self.stream, MAX_PREFIX_BYTES, MAX_CLIENTBOUND_FRAME)
    }

    /// Reads and fully validates a status response:
    /// `id 0x00 || VarInt(byte length) || JSON`, nothing after the JSON.
    pub fn read_status_response(&mut self) -> Result<StatusResponse, ProtoError> {
        let frame = self.read_frame()?;
        let offset = codec::expect_packet(&frame.payload, STATUS_RESPONSE)?;
        let (json, used) = codec::read_string(&frame.payload[offset..], MAX_STATUS_JSON)?;
        let consumed = offset + used;
        if consumed != frame.payload.len() {
            return Err(ProtoError::TrailingBytes(frame.payload.len() - consumed));
        }
        let json_bytes = json.len();
        Ok(StatusResponse {
            id: STATUS_RESPONSE,
            frame_prefix: frame.prefix,
            json,
            json_bytes,
        })
    }

    /// Reads and fully validates a pong: `id 0x01 || i64 BE`, nothing after it.
    pub fn read_pong(&mut self) -> Result<Pong, ProtoError> {
        let frame = self.read_frame()?;
        let offset = codec::expect_packet(&frame.payload, PONG_RESPONSE)?;
        if frame.payload.len() != offset + 8 {
            return Err(ProtoError::Truncated {
                needed: 8,
                available: frame.payload.len().saturating_sub(offset),
            });
        }
        let mut payload_bytes = [0u8; 8];
        payload_bytes.copy_from_slice(&frame.payload[offset..offset + 8]);
        Ok(Pong {
            id: PONG_RESPONSE,
            payload: i64::from_be_bytes(payload_bytes),
            payload_bytes,
        })
    }

    /// The whole documented exchange, with a caller-chosen ping value.
    pub fn exchange(
        &mut self,
        host: &str,
        ping: i64,
    ) -> Result<(StatusResponse, Pong), ProtoError> {
        self.handshake(PROTOCOL_763, host, 25565, NEXT_STATE_STATUS)?;
        self.status_request()?;
        let response = self.read_status_response()?;
        self.ping(ping)?;
        let pong = self.read_pong()?;
        Ok((response, pong))
    }

    /// Reads until the peer closes, a byte budget is exhausted, or `within`
    /// elapses. Never panics: a timeout is a *result*, not an error.
    pub fn wait_closed(&mut self, within: Duration) -> CloseObservation {
        let started = Instant::now();
        let mut trailing: Vec<u8> = Vec::new();
        let last_error = None;
        if let Err(error) = self.stream.set_read_timeout(Some(within)) {
            return CloseObservation {
                closed: false,
                closed_after: started.elapsed(),
                trailing,
                last_error: Some(error.to_string()),
            };
        }
        let mut buffer = [0u8; 4096];
        loop {
            match self.stream.read(&mut buffer) {
                Ok(0) => {
                    return CloseObservation {
                        closed: true,
                        closed_after: started.elapsed(),
                        trailing,
                        last_error,
                    };
                }
                Ok(read) => {
                    if trailing.len() < 65_536 {
                        trailing.extend_from_slice(&buffer[..read]);
                    }
                }
                Err(error) if error.kind() == std::io::ErrorKind::Interrupted => continue,
                Err(error)
                    if matches!(
                        error.kind(),
                        std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut
                    ) =>
                {
                    return CloseObservation {
                        closed: false,
                        closed_after: started.elapsed(),
                        trailing,
                        last_error: Some(format!("still open after {within:?}")),
                    };
                }
                Err(error) => {
                    // A reset is still a closed connection.
                    return CloseObservation {
                        closed: true,
                        closed_after: started.elapsed(),
                        trailing,
                        last_error: Some(error.to_string()),
                    };
                }
            }
        }
    }
}

/// Post-abuse oracle: a fresh connection must complete the whole documented
/// exchange and echo exactly `HEALTH_PING`. Every attack test ends with this.
pub fn health_check(addr: SocketAddr) -> Result<(StatusResponse, Pong), String> {
    let mut client = StatusClient::connect(addr).map_err(|error| error.to_string())?;
    let (response, pong) = client
        .exchange("localhost", HEALTH_PING)
        .map_err(|error| error.to_string())?;
    if pong.payload != HEALTH_PING {
        return Err(format!(
            "pong echoed {:#x}, expected {HEALTH_PING:#x}",
            pong.payload
        ));
    }
    Ok((response, pong))
}
