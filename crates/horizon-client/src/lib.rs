//! Headless protocol-763 client for real-server acceptance checks.
//!
//! This client speaks the documented 1.20.1 wire layouts over TCP, validates
//! frame and compression limits before allocation, and keeps protocol failures
//! typed so malformed servers cannot turn into hangs or panics.

#![forbid(unsafe_code)]

use flate2::read::ZlibDecoder;
use horizon_core::wire::{read_string_with_limit, write_string_with_limit, VarInt, WireError};
use horizon_nbt::{read_named, NbtTag};
use horizon_ui::{clientbound, serverbound};
use serde_json::Value;
use std::io::{self, Cursor, Read, Write};
use std::net::{Shutdown, SocketAddr, TcpStream, ToSocketAddrs};
use std::time::{Duration, Instant};
use thiserror::Error;

pub const PROTOCOL_763: i32 = 763;
pub const MAX_FRAME_LEN: usize = 2_097_151;
const MAX_STATUS_JSON: usize = 32_767;
const MAX_LOGIN_NAME: usize = 16;
const MAX_NBT_BYTES: usize = 2_097_151;
const OVERWORLD_MIN_Y: i32 = -64;
const OVERWORLD_HEIGHT: i32 = 384;

#[derive(Debug, Error)]
pub enum ClientError {
    #[error("socket I/O: {0}")]
    Io(#[from] io::Error),
    #[error("wire field: {0}")]
    Wire(#[from] WireError),
    #[error("protocol error in {field}: {detail}")]
    Protocol { field: &'static str, detail: String },
    #[error("server disconnected during login: {0}")]
    LoginDisconnect(String),
    #[error("server disconnected during play: {0}")]
    PlayDisconnect(String),
    #[error("deadline expired while waiting for {0}")]
    Timeout(&'static str),
    #[error("unexpected packet {actual:#x}; expected {expected:#x} in {state}")]
    UnexpectedPacket {
        state: &'static str,
        expected: i32,
        actual: i32,
    },
}

#[derive(Debug, Clone)]
pub struct Packet {
    pub id: i32,
    pub body: Vec<u8>,
    pub payload_len: usize,
    pub compressed: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Status {
    pub json: String,
    pub version_name: String,
    pub protocol: i64,
    pub online: i64,
    pub max: i64,
    pub description: String,
    pub ping_ms: u128,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Position {
    pub x: f64,
    pub y: f64,
    pub z: f64,
    pub yaw: f32,
    pub pitch: f32,
    pub flags: u8,
    pub teleport_id: i32,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Section {
    pub non_air: i16,
    pub block_bits: u8,
    pub block_palette: Vec<u32>,
    pub block_states: Vec<u32>,
    pub biome_bits: u8,
    pub biome_palette: Vec<u32>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DecodedColumn {
    pub x: i32,
    pub z: i32,
    pub min_y: i32,
    pub height: i32,
    pub sections: Vec<Section>,
    pub block_entities: usize,
    pub checksum_fnv1a64: String,
    pub body_bytes: usize,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Event {
    JoinGame { entity_id: i32, world: String },
    CenterChunk { x: i32, z: i32 },
    Position(Position),
    Column(DecodedColumn),
    KeepAliveAnswered { id: i64, elapsed_ms: u128 },
    Disconnected(String),
}

/// Applications may observe decoded protocol events without taking ownership of
/// the socket or implementing the framing state machine.
pub trait EventHandler {
    fn on_event(&mut self, _event: &Event) {}
}

#[derive(Default)]
pub struct NoopHandler;
impl EventHandler for NoopHandler {}

pub struct Session {
    stream: TcpStream,
    compression: Option<i32>,
    pub username: String,
    pub uuid: [u8; 16],
    pub joined: bool,
    pub keep_alives_answered: usize,
    pub disconnect_reason: Option<String>,
}

impl Session {
    pub fn connect<A: ToSocketAddrs>(address: A, timeout: Duration) -> Result<Self, ClientError> {
        let addr = address
            .to_socket_addrs()?
            .next()
            .ok_or_else(|| malformed("connect address", "resolved to no socket addresses"))?;
        let stream = TcpStream::connect_timeout(&addr, timeout)?;
        stream.set_nodelay(true)?;
        stream.set_read_timeout(Some(timeout))?;
        stream.set_write_timeout(Some(timeout))?;
        Ok(Self {
            stream,
            compression: None,
            username: String::new(),
            uuid: [0; 16],
            joined: false,
            keep_alives_answered: 0,
            disconnect_reason: None,
        })
    }

    pub fn set_read_timeout(&self, timeout: Duration) -> Result<(), ClientError> {
        self.stream.set_read_timeout(Some(timeout))?;
        Ok(())
    }

    pub fn compression_threshold(&self) -> Option<i32> {
        self.compression
    }

    pub fn status_ping(
        address: SocketAddr,
        hostname: &str,
        timeout: Duration,
    ) -> Result<Status, ClientError> {
        let mut client = Self::connect(address, timeout)?;
        client.handshake(hostname, address.port(), 1)?;
        client.send_packet(0, &[], None)?;
        let packet = client.read_packet(None)?;
        if packet.id != 0 {
            return Err(unexpected("status", 0, packet.id));
        }
        let (json, used) = read_string_with_limit(&packet.body, MAX_STATUS_JSON)?;
        ensure_consumed("Status Response JSON", used, packet.body.len())?;
        let value: Value = serde_json::from_str(&json)
            .map_err(|error| malformed("Status Response JSON", error.to_string()))?;
        let ping_value = 0x484f_5249_5a4f_4e31i64;
        let ping_started = Instant::now();
        client.send_packet(1, &ping_value.to_be_bytes(), None)?;
        let pong = client.read_packet(None)?;
        if pong.id != 1 || pong.body.len() != 8 {
            return Err(malformed(
                "Pong",
                format!(
                    "expected id 1 with 8 bytes, received id {} and {} bytes",
                    pong.id,
                    pong.body.len()
                ),
            ));
        }
        let echoed = i64::from_be_bytes(
            pong.body[..8]
                .try_into()
                .map_err(|_| malformed("Pong payload", "expected exactly eight bytes"))?,
        );
        if echoed != ping_value {
            return Err(malformed(
                "Pong payload",
                format!("echoed {echoed:#x}, expected {ping_value:#x}"),
            ));
        }
        let version_name = value
            .pointer("/version/name")
            .and_then(Value::as_str)
            .ok_or_else(|| malformed("Status Response version.name", "missing or not a string"))?;
        let protocol = value
            .pointer("/version/protocol")
            .and_then(Value::as_i64)
            .ok_or_else(|| {
                malformed(
                    "Status Response version.protocol",
                    "missing or not an integer",
                )
            })?;
        let online = value
            .pointer("/players/online")
            .and_then(Value::as_i64)
            .ok_or_else(|| {
                malformed(
                    "Status Response players.online",
                    "missing or not an integer",
                )
            })?;
        let max = value
            .pointer("/players/max")
            .and_then(Value::as_i64)
            .ok_or_else(|| malformed("Status Response players.max", "missing or not an integer"))?;
        let description = value
            .get("description")
            .ok_or_else(|| malformed("Status Response description", "missing"))?;
        let status = Status {
            json,
            version_name: version_name.to_owned(),
            protocol,
            online,
            max,
            description: match description {
                Value::String(text) => text.clone(),
                other => other.to_string(),
            },
            ping_ms: ping_started.elapsed().as_millis(),
        };
        Ok(status)
    }

    pub fn login(
        address: SocketAddr,
        hostname: &str,
        username: &str,
        timeout: Duration,
    ) -> Result<Self, ClientError> {
        if username.is_empty() || username.len() > MAX_LOGIN_NAME {
            return Err(malformed(
                "Login Start username",
                format!(
                    "expected 1..={MAX_LOGIN_NAME} UTF-8 bytes, got {}",
                    username.len()
                ),
            ));
        }
        let mut client = Self::connect(address, timeout)?;
        client.handshake(hostname, address.port(), 2)?;
        let mut start = Vec::new();
        VarInt(0).write_to(&mut start);
        write_string_with_limit(&mut start, username, MAX_LOGIN_NAME)?;
        start.push(0); // Optional profile UUID is absent in offline mode.
        client.send_payload(&start, None)?;
        let first = client.read_packet(None)?;
        let success = if first.id == 3 {
            let (threshold, used) = VarInt::read_from(&first.body)
                .map_err(|error| malformed("Set Compression threshold", error.to_string()))?;
            ensure_consumed("Set Compression", used, first.body.len())?;
            if threshold.value() < 0 || threshold.value() as usize > MAX_FRAME_LEN {
                return Err(malformed(
                    "Set Compression threshold",
                    format!("{} is outside 0..={MAX_FRAME_LEN}", threshold.value()),
                ));
            }
            client.compression = Some(threshold.value());
            client.read_packet(client.compression)?
        } else {
            first
        };
        if success.id == 0 {
            return Err(ClientError::LoginDisconnect(decode_component_reason(
                &success.body,
            )?));
        }
        if success.id != 2 {
            return Err(unexpected("login", 2, success.id));
        }
        let mut reader = Reader::new(&success.body);
        let uuid = reader.uuid("Login Success UUID")?;
        let name = reader.string("Login Success username", MAX_LOGIN_NAME)?;
        let count = reader.varint("Login Success properties")?;
        if !(0..=1024).contains(&count) {
            return Err(malformed(
                "Login Success properties",
                format!("count {count} outside 0..=1024"),
            ));
        }
        for index in 0..count {
            let _ = reader
                .string("Login Success property name", 32767)
                .map_err(|e| malformed("Login Success property name", e.to_string()))?;
            let _ = reader
                .string("Login Success property value", 32767)
                .map_err(|e| malformed("Login Success property value", e.to_string()))?;
            let signed = reader.boolean("Login Success property signature flag")?;
            if signed {
                let _ = reader.string("Login Success property signature", 32767)?;
            }
            if index >= 1024 {
                return Err(malformed(
                    "Login Success properties",
                    "property cap exceeded",
                ));
            }
        }
        reader.finish("Login Success")?;
        if name != username {
            return Err(malformed(
                "Login Success username",
                format!("server returned {name:?}, expected {username:?}"),
            ));
        }
        client.username = name;
        client.uuid = uuid;
        Ok(client)
    }

    pub fn join<H: EventHandler>(
        &mut self,
        deadline: Duration,
        handler: &mut H,
    ) -> Result<Vec<DecodedColumn>, ClientError> {
        let started = Instant::now();
        let mut columns = Vec::new();
        let mut stage = 0usize;
        let expected = [
            clientbound::JOIN_GAME,
            clientbound::SET_CENTER_CHUNK,
            clientbound::PLAYER_POSITION,
            clientbound::CHUNK_DATA,
        ];
        while stage < expected.len() {
            let remaining = deadline.saturating_sub(started.elapsed());
            if remaining.is_zero() {
                return Err(ClientError::Timeout(
                    "Join Game, Set Center Chunk, Synchronize Player Position and Chunk Data",
                ));
            }
            self.stream.set_read_timeout(Some(remaining))?;
            let packet = self.read_packet(self.compression)?;
            match packet.id {
                id if id == clientbound::KEEP_ALIVE => {
                    let keep = read_i64_exact(&packet.body, "Keep Alive")?;
                    let t = Instant::now();
                    self.send_packet(
                        serverbound::KEEP_ALIVE,
                        &keep.to_be_bytes(),
                        self.compression,
                    )?;
                    self.keep_alives_answered += 1;
                    handler.on_event(&Event::KeepAliveAnswered {
                        id: keep,
                        elapsed_ms: t.elapsed().as_millis(),
                    });
                }
                id if id == clientbound::DISCONNECT => {
                    let reason = decode_component_reason(&packet.body)?;
                    self.disconnect_reason = Some(reason.clone());
                    handler.on_event(&Event::Disconnected(reason.clone()));
                    return Err(ClientError::PlayDisconnect(reason));
                }
                id if id == clientbound::JOIN_GAME => {
                    if packet.id != expected[stage] {
                        return Err(malformed(
                            "join stream packet order",
                            format!(
                                "Join Game arrived at stage {stage}, expected packet {:#x}",
                                expected[stage]
                            ),
                        ));
                    }
                    let (entity_id, world) = decode_join_game(&packet.body)?;
                    handler.on_event(&Event::JoinGame { entity_id, world });
                    stage += 1;
                }
                id if id == clientbound::SET_CENTER_CHUNK => {
                    if packet.id != expected[stage] {
                        return Err(malformed(
                            "join stream packet order",
                            format!(
                                "Set Center Chunk arrived at stage {stage}, expected packet {:#x}",
                                expected[stage]
                            ),
                        ));
                    }
                    let mut reader = Reader::new(&packet.body);
                    let x = reader.varint("Set Center Chunk x")?;
                    let z = reader.varint("Set Center Chunk z")?;
                    reader.finish("Set Center Chunk")?;
                    handler.on_event(&Event::CenterChunk { x, z });
                    stage += 1;
                }
                id if id == clientbound::PLAYER_POSITION => {
                    if packet.id != expected[stage] {
                        return Err(malformed("join stream packet order", format!("Synchronize Player Position arrived at stage {stage}, expected packet {:#x}", expected[stage])));
                    }
                    let position = decode_position(&packet.body)?;
                    let mut ack = Vec::new();
                    VarInt(position.teleport_id).write_to(&mut ack);
                    self.send_packet(serverbound::CONFIRM_TELEPORTATION, &ack, self.compression)?;
                    handler.on_event(&Event::Position(position));
                    stage += 1;
                }
                id if id == clientbound::CHUNK_DATA => {
                    if packet.id != expected[stage] {
                        return Err(malformed(
                            "join stream packet order",
                            format!(
                                "Chunk Data arrived at stage {stage}, expected packet {:#x}",
                                expected[stage]
                            ),
                        ));
                    }
                    let column = decode_column(&packet.body)?;
                    handler.on_event(&Event::Column(column.clone()));
                    columns.push(column);
                    stage += 1;
                }
                actual => {
                    return Err(malformed(
                        "join stream packet order",
                        format!("unexpected packet {actual:#x} before bootstrap completed"),
                    ))
                }
            }
        }
        self.joined = true;
        Ok(columns)
    }

    pub fn send_chat(&mut self, message: &str) -> Result<(), ClientError> {
        if message.len() > 256 {
            return Err(malformed("Chat Message", "message exceeds 256 UTF-8 bytes"));
        }
        let mut body = Vec::new();
        write_string_with_limit(&mut body, message, 256)?;
        body.extend_from_slice(&0i64.to_be_bytes()); // timestamp
        body.extend_from_slice(&0i64.to_be_bytes()); // salt
        body.push(0); // optional signature absent
        body.push(0); // last-seen message count
        body.extend_from_slice(&[0; 3]); // acknowledgement bitset
        self.send_packet(serverbound::CHAT_MESSAGE, &body, self.compression)
    }

    pub fn send_command(&mut self, command: &str) -> Result<(), ClientError> {
        if command.is_empty() || command.len() > 256 {
            return Err(malformed(
                "Chat Command",
                format!("expected 1..=256 UTF-8 bytes, got {}", command.len()),
            ));
        }
        let mut body = Vec::new();
        write_string_with_limit(&mut body, command, 256)?;
        body.extend_from_slice(&0i64.to_be_bytes()); // timestamp
        body.extend_from_slice(&0i64.to_be_bytes()); // salt
        body.push(0); // argument signature count
        body.push(0); // signed preview not set
        body.push(0); // last-seen message count
        body.extend_from_slice(&[0; 3]); // acknowledgement bitset
        self.send_packet(0x04, &body, self.compression)
    }

    pub fn wait_for_keep_alive<H: EventHandler>(
        &mut self,
        deadline: Duration,
        handler: &mut H,
    ) -> Result<usize, ClientError> {
        let started = Instant::now();
        let initial = self.keep_alives_answered;
        while started.elapsed() < deadline {
            self.stream
                .set_read_timeout(Some(deadline.saturating_sub(started.elapsed())))?;
            match self.read_packet(self.compression) {
                Ok(packet) if packet.id == clientbound::KEEP_ALIVE => {
                    let id = read_i64_exact(&packet.body, "Keep Alive")?;
                    let before = Instant::now();
                    self.send_packet(serverbound::KEEP_ALIVE, &id.to_be_bytes(), self.compression)?;
                    self.keep_alives_answered += 1;
                    handler.on_event(&Event::KeepAliveAnswered {
                        id,
                        elapsed_ms: before.elapsed().as_millis(),
                    });
                }
                Ok(packet) if packet.id == clientbound::DISCONNECT => {
                    let reason = decode_component_reason(&packet.body)?;
                    self.disconnect_reason = Some(reason.clone());
                    handler.on_event(&Event::Disconnected(reason.clone()));
                    return Err(ClientError::PlayDisconnect(reason));
                }
                Ok(packet) => {
                    return Err(malformed(
                        "post-join play stream",
                        format!("unexpected packet {:#x}", packet.id),
                    ))
                }
                Err(ClientError::Timeout(_)) => break,
                Err(error) => return Err(error),
            }
        }
        Ok(self.keep_alives_answered - initial)
    }

    pub fn disconnect(&mut self, timeout: Duration) -> Result<(), ClientError> {
        self.stream.shutdown(Shutdown::Write)?;
        self.stream.set_read_timeout(Some(timeout))?;
        let mut byte = [0u8; 1];
        match self.stream.read(&mut byte) {
            Ok(0) => Ok(()),
            Ok(_) => Err(malformed(
                "disconnect",
                "server sent unexpected bytes after client shutdown",
            )),
            Err(error)
                if matches!(
                    error.kind(),
                    io::ErrorKind::WouldBlock | io::ErrorKind::TimedOut
                ) =>
            {
                Err(ClientError::Timeout("server close after client disconnect"))
            }
            Err(error) => Err(ClientError::Io(error)),
        }
    }

    fn handshake(&mut self, hostname: &str, port: u16, next_state: i32) -> Result<(), ClientError> {
        let mut payload = Vec::new();
        VarInt(0).write_to(&mut payload);
        VarInt(PROTOCOL_763).write_to(&mut payload);
        write_string_with_limit(&mut payload, hostname, 255)?;
        payload.extend_from_slice(&port.to_be_bytes());
        VarInt(next_state).write_to(&mut payload);
        self.send_payload(&payload, None)
    }

    fn send_packet(
        &mut self,
        id: i32,
        body: &[u8],
        compression: Option<i32>,
    ) -> Result<(), ClientError> {
        let mut payload = Vec::new();
        VarInt(id).write_to(&mut payload);
        payload.extend_from_slice(body);
        self.send_payload(&payload, compression)
    }

    fn send_payload(
        &mut self,
        payload: &[u8],
        compression: Option<i32>,
    ) -> Result<(), ClientError> {
        let encoded = match compression {
            None => payload.to_vec(),
            Some(threshold) if payload.len() < threshold as usize => {
                let mut out = VarInt(0).to_bytes();
                out.extend_from_slice(payload);
                out
            }
            Some(_) => {
                let mut encoder =
                    flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::default());
                encoder.write_all(payload)?;
                let compressed = encoder.finish()?;
                let mut out = VarInt(payload.len() as i32).to_bytes();
                out.extend_from_slice(&compressed);
                out
            }
        };
        let mut frame = VarInt(encoded.len() as i32).to_bytes();
        frame.extend_from_slice(&encoded);
        self.stream.write_all(&frame)?;
        self.stream.flush()?;
        Ok(())
    }

    fn read_packet(&mut self, compression: Option<i32>) -> Result<Packet, ClientError> {
        let raw = read_frame(&mut self.stream)?;
        let (payload, compressed) = match compression {
            None => (raw, false),
            Some(threshold) => {
                let (declared, used) = VarInt::read_from(&raw).map_err(|error| {
                    malformed(
                        "compressed frame uncompressed-length prefix",
                        error.to_string(),
                    )
                })?;
                let declared = declared.value();
                if declared < 0 {
                    return Err(malformed(
                        "compressed frame uncompressed-length prefix",
                        format!("negative length {declared}"),
                    ));
                }
                if declared == 0 {
                    let payload = raw[used..].to_vec();
                    if threshold > 0 && payload.len() >= threshold as usize {
                        return Err(malformed(
                            "compressed frame",
                            format!(
                                "{} bytes arrived uncompressed at threshold {threshold}",
                                payload.len()
                            ),
                        ));
                    }
                    (payload, false)
                } else {
                    let declared = declared as usize;
                    if declared > MAX_FRAME_LEN {
                        return Err(malformed(
                            "compressed frame",
                            format!("declared length {declared} exceeds {MAX_FRAME_LEN}"),
                        ));
                    }
                    if threshold > 0 && declared < threshold as usize {
                        return Err(malformed(
                            "compressed frame",
                            format!("declared length {declared} is below threshold {threshold}"),
                        ));
                    }
                    let mut decoder = ZlibDecoder::new(&raw[used..]);
                    let mut output = vec![0u8; declared];
                    decoder.read_exact(&mut output).map_err(|e| {
                        malformed(
                            "zlib stream",
                            format!("failed before producing declared {declared} bytes: {e}"),
                        )
                    })?;
                    let mut probe = [0u8; 1];
                    if decoder
                        .read(&mut probe)
                        .map_err(|e| malformed("zlib stream", e.to_string()))?
                        != 0
                    {
                        return Err(malformed(
                            "zlib stream",
                            format!("inflated beyond declared {declared} bytes"),
                        ));
                    }
                    (output, true)
                }
            }
        };
        let (id, used) = VarInt::read_from(&payload)
            .map_err(|error| malformed("packet id", error.to_string()))?;
        Ok(Packet {
            id: id.value(),
            payload_len: payload.len(),
            body: payload[used..].to_vec(),
            compressed,
        })
    }
}

fn read_frame(stream: &mut TcpStream) -> Result<Vec<u8>, ClientError> {
    let mut prefix = Vec::with_capacity(3);
    loop {
        let mut byte = [0];
        stream.read_exact(&mut byte).map_err(|error| {
            if matches!(
                error.kind(),
                io::ErrorKind::WouldBlock | io::ErrorKind::TimedOut
            ) {
                ClientError::Timeout("frame")
            } else {
                ClientError::Io(error)
            }
        })?;
        prefix.push(byte[0]);
        if byte[0] & 0x80 == 0 {
            break;
        }
        if prefix.len() >= 3 {
            return Err(malformed(
                "frame length VarInt",
                "continuation exceeds three-byte 21-bit prefix",
            ));
        }
    }
    let (length, used) = VarInt::read_from(&prefix)
        .map_err(|error| malformed("frame length VarInt", error.to_string()))?;
    if used != prefix.len() {
        return Err(malformed("frame length VarInt", "trailing prefix bytes"));
    }
    if length.value() < 0 || length.value() as usize > MAX_FRAME_LEN {
        return Err(malformed(
            "frame length",
            format!("{} outside 0..={MAX_FRAME_LEN}", length.value()),
        ));
    }
    let mut payload = vec![0; length.value() as usize];
    stream.read_exact(&mut payload).map_err(|error| {
        if error.kind() == io::ErrorKind::UnexpectedEof {
            malformed(
                "frame payload",
                format!("truncated: expected {} bytes", payload.len()),
            )
        } else if matches!(
            error.kind(),
            io::ErrorKind::WouldBlock | io::ErrorKind::TimedOut
        ) {
            ClientError::Timeout("frame payload")
        } else {
            ClientError::Io(error)
        }
    })?;
    Ok(payload)
}

struct Reader<'a> {
    bytes: &'a [u8],
    pos: usize,
}

impl<'a> Reader<'a> {
    fn new(bytes: &'a [u8]) -> Self {
        Self { bytes, pos: 0 }
    }
    fn take(&mut self, n: usize, field: &'static str) -> Result<&'a [u8], ClientError> {
        let end = self
            .pos
            .checked_add(n)
            .ok_or_else(|| malformed(field, "length overflow"))?;
        if end > self.bytes.len() {
            return Err(malformed(
                field,
                format!(
                    "truncated: needed {n} bytes, {} remain",
                    self.bytes.len().saturating_sub(self.pos)
                ),
            ));
        }
        let out = &self.bytes[self.pos..end];
        self.pos = end;
        Ok(out)
    }
    fn u8(&mut self, field: &'static str) -> Result<u8, ClientError> {
        Ok(self.take(1, field)?[0])
    }
    fn boolean(&mut self, field: &'static str) -> Result<bool, ClientError> {
        match self.u8(field)? {
            0 => Ok(false),
            1 => Ok(true),
            v => Err(malformed(
                field,
                format!("boolean byte {v:#x} is not 0 or 1"),
            )),
        }
    }
    fn i16(&mut self, field: &'static str) -> Result<i16, ClientError> {
        Ok(i16::from_be_bytes(
            self.take(2, field)?
                .try_into()
                .map_err(|_| malformed(field, "expected two bytes"))?,
        ))
    }
    fn i32(&mut self, field: &'static str) -> Result<i32, ClientError> {
        Ok(i32::from_be_bytes(
            self.take(4, field)?
                .try_into()
                .map_err(|_| malformed(field, "expected four bytes"))?,
        ))
    }
    fn i64(&mut self, field: &'static str) -> Result<i64, ClientError> {
        Ok(i64::from_be_bytes(
            self.take(8, field)?
                .try_into()
                .map_err(|_| malformed(field, "expected eight bytes"))?,
        ))
    }
    fn f32(&mut self, field: &'static str) -> Result<f32, ClientError> {
        Ok(f32::from_bits(u32::from_be_bytes(
            self.take(4, field)?
                .try_into()
                .map_err(|_| malformed(field, "expected four bytes"))?,
        )))
    }
    fn f64(&mut self, field: &'static str) -> Result<f64, ClientError> {
        Ok(f64::from_bits(u64::from_be_bytes(
            self.take(8, field)?
                .try_into()
                .map_err(|_| malformed(field, "expected eight bytes"))?,
        )))
    }
    fn varint(&mut self, field: &'static str) -> Result<i32, ClientError> {
        let (v, used) = VarInt::read_from(&self.bytes[self.pos..])
            .map_err(|e| malformed(field, e.to_string()))?;
        self.pos += used;
        Ok(v.value())
    }
    fn string(&mut self, field: &'static str, max: usize) -> Result<String, ClientError> {
        let (text, used) = read_string_with_limit(&self.bytes[self.pos..], max)
            .map_err(|e| malformed(field, e.to_string()))?;
        self.pos += used;
        Ok(text)
    }
    fn uuid(&mut self, field: &'static str) -> Result<[u8; 16], ClientError> {
        self.take(16, field)?
            .try_into()
            .map_err(|_| malformed(field, "expected 16 bytes"))
    }
    fn finish(&self, field: &'static str) -> Result<(), ClientError> {
        ensure_consumed(field, self.pos, self.bytes.len())
    }
}

fn decode_join_game(body: &[u8]) -> Result<(i32, String), ClientError> {
    let mut r = Reader::new(body);
    let entity = r.i32("Join Game entity id")?;
    let _hardcore = r.boolean("Join Game hardcore")?;
    let _gamemode = r.u8("Join Game gamemode")?;
    let _previous = r.u8("Join Game previous gamemode")?;
    let worlds = r.varint("Join Game world count")?;
    if !(1..=64).contains(&worlds) {
        return Err(malformed(
            "Join Game world count",
            format!("{worlds} outside 1..=64"),
        ));
    }
    let mut world_names = Vec::with_capacity(worlds as usize);
    for _ in 0..worlds {
        world_names.push(r.string("Join Game world name", 32767)?);
    }
    // Codec NBT; skip one bounded unnamed root compound using the shared NBT reader.
    let codec = read_nbt(&body[r.pos..], "Join Game dimension codec")?;
    r.pos += codec.1;
    let dimension_type = r.string("Join Game dimension type", 32767)?;
    let world = r.string("Join Game world name", 32767)?;
    let _seed = r.i64("Join Game hashed seed")?;
    let _max_players = r.varint("Join Game max players")?;
    let view_distance = r.varint("Join Game view distance")?;
    let _simulation_distance = r.varint("Join Game simulation distance")?;
    let _reduced_debug = r.boolean("Join Game reduced debug")?;
    let _respawn_screen = r.boolean("Join Game respawn screen")?;
    let _limited_crafting = r.boolean("Join Game limited crafting")?;
    let _debug = r.boolean("Join Game debug")?;
    let has_death_location = r.boolean("Join Game death location flag")?;
    if has_death_location {
        let _ = r.string("Join Game death dimension", 32767)?;
        let _ = r.i64("Join Game death position")?;
    }
    let _portal_cooldown = r.varint("Join Game portal cooldown")?;
    r.finish("Join Game")?;
    if dimension_type != "minecraft:overworld" {
        return Err(malformed(
            "Join Game dimension type",
            format!("expected minecraft:overworld, got {dimension_type:?}"),
        ));
    }
    if !world_names.contains(&world) {
        return Err(malformed(
            "Join Game active world",
            format!("{world:?} is absent from declared worlds {world_names:?}"),
        ));
    }
    if !(2..=32).contains(&view_distance) {
        return Err(malformed(
            "Join Game view distance",
            format!("{view_distance} outside 2..=32"),
        ));
    }
    Ok((entity, world))
}

fn decode_position(body: &[u8]) -> Result<Position, ClientError> {
    let mut r = Reader::new(body);
    let position = Position {
        x: r.f64("Synchronize Player Position x")?,
        y: r.f64("Synchronize Player Position y")?,
        z: r.f64("Synchronize Player Position z")?,
        yaw: r.f32("Synchronize Player Position yaw")?,
        pitch: r.f32("Synchronize Player Position pitch")?,
        flags: r.u8("Synchronize Player Position flags")?,
        teleport_id: r.varint("Synchronize Player Position teleport id")?,
    };
    r.finish("Synchronize Player Position")?;
    if !position.x.is_finite()
        || !position.y.is_finite()
        || !position.z.is_finite()
        || !position.yaw.is_finite()
        || !position.pitch.is_finite()
    {
        return Err(malformed(
            "Synchronize Player Position",
            "coordinates and rotation must be finite",
        ));
    }
    if position.flags & !0x1f != 0 {
        return Err(malformed(
            "Synchronize Player Position flags",
            format!("{:#x} sets unknown flag bits", position.flags),
        ));
    }
    Ok(position)
}

fn decode_column(body: &[u8]) -> Result<DecodedColumn, ClientError> {
    let mut r = Reader::new(body);
    let x = r.i32("Chunk Data x")?;
    let z = r.i32("Chunk Data z")?;
    let (heightmaps, nbt_len) = read_nbt(&body[r.pos..], "Chunk Data heightmaps")?;
    r.pos += nbt_len;
    if !matches!(heightmaps.tag, NbtTag::Compound(_)) {
        return Err(malformed("Chunk Data heightmaps", "root is not a compound"));
    }
    let section_len = r.varint("Chunk Data section-data length")?;
    if section_len < 0 || section_len as usize > body.len().saturating_sub(r.pos) {
        return Err(malformed(
            "Chunk Data section-data length",
            format!("{section_len} does not fit remaining payload"),
        ));
    }
    let section_bytes = r.take(section_len as usize, "Chunk Data section data")?;
    let mut sections = SectionReader::new(section_bytes);
    let mut decoded_sections = Vec::with_capacity(24);
    for index in 0..24 {
        let non_air = sections.i16("Chunk Section non-air count")?;
        let block = sections.palette_container(4096, 4, 8, 15, "block states")?;
        let biome = sections.palette_container(64, 1, 3, 6, "biomes")?;
        if !(0..=4096).contains(&non_air) {
            return Err(malformed(
                "Chunk Section non-air count",
                format!("section {index} count {non_air} outside 0..=4096"),
            ));
        }
        decoded_sections.push(Section {
            non_air,
            block_bits: block.0,
            block_palette: block.1,
            block_states: block.2,
            biome_bits: biome.0,
            biome_palette: biome.1,
        });
    }
    sections.finish("Chunk Data section data")?;
    let entities = r.varint("Chunk Data block-entity count")?;
    if !(0..=4096).contains(&entities) {
        return Err(malformed(
            "Chunk Data block-entity count",
            format!("{entities} outside 0..=4096"),
        ));
    }
    for _ in 0..entities {
        let _packed_xz = r.u8("Chunk Data block-entity packed XZ")?;
        let _y = r.i16("Chunk Data block-entity Y")?;
        let _type = r.varint("Chunk Data block-entity type")?;
        let (_, len) = read_nbt(&body[r.pos..], "Chunk Data block-entity NBT")?;
        r.pos += len;
    }
    let _trust_edges = r.boolean("Chunk Data trust edges")?;
    let light_sections = 26usize;
    for name in [
        "sky light mask",
        "block light mask",
        "empty sky light mask",
        "empty block light mask",
    ] {
        let count = r.varint("Chunk Data light mask long count")?;
        if !(0..=1).contains(&count) {
            return Err(malformed(
                "Chunk Data light mask",
                format!("{name} has {count} longs; 26 sections require at most one"),
            ));
        }
        let mut highest = None;
        for _ in 0..count {
            let value = r.i64("Chunk Data light mask long")? as u64;
            if value >> light_sections != 0 {
                return Err(malformed(
                    "Chunk Data light mask",
                    format!("{name} sets a bit beyond {light_sections} light sections"),
                ));
            }
            highest = Some(value);
        }
        let _ = highest;
    }
    for name in ["sky light arrays", "block light arrays"] {
        let count = r.varint("Chunk Data light array count")?;
        if !(0..=26).contains(&count) {
            return Err(malformed(
                "Chunk Data light array count",
                format!("{name} count {count} outside 0..=26"),
            ));
        }
        for _ in 0..count {
            let length = r.varint("Chunk Data light array length")?;
            if length != 2048 {
                return Err(malformed(
                    "Chunk Data light array length",
                    format!("{name} array length {length}, expected 2048"),
                ));
            }
            let _ = r.take(length as usize, "Chunk Data light array")?;
        }
    }
    r.finish("Chunk Data and Update Light")?;
    let checksum = fnv1a64(body);
    Ok(DecodedColumn {
        x,
        z,
        min_y: OVERWORLD_MIN_Y,
        height: OVERWORLD_HEIGHT,
        sections: decoded_sections,
        block_entities: entities as usize,
        checksum_fnv1a64: format!("{checksum:016x}"),
        body_bytes: body.len(),
    })
}

struct SectionReader<'a> {
    reader: Reader<'a>,
}
impl<'a> SectionReader<'a> {
    fn new(bytes: &'a [u8]) -> Self {
        Self {
            reader: Reader::new(bytes),
        }
    }
    fn i16(&mut self, field: &'static str) -> Result<i16, ClientError> {
        self.reader.i16(field)
    }
    fn finish(&self, field: &'static str) -> Result<(), ClientError> {
        self.reader.finish(field)
    }
    fn palette_container(
        &mut self,
        entries: usize,
        min_bits: u8,
        indirect_max: u8,
        global_bits: u8,
        field: &'static str,
    ) -> Result<(u8, Vec<u32>, Vec<u32>), ClientError> {
        let bits = self.reader.u8("Paletted Container bits")?;
        let (palette, global) = if bits == 0 {
            (
                vec![self.reader.varint("Paletted Container single value")? as u32],
                false,
            )
        } else if bits >= min_bits && bits <= indirect_max {
            let count = self.reader.varint("Paletted Container palette length")?;
            if count <= 0 || count as usize > (1usize << bits) {
                return Err(malformed(
                    "Paletted Container palette length",
                    format!("{field} palette count {count} cannot fit {bits} bits"),
                ));
            }
            let mut palette = Vec::with_capacity(count as usize);
            for _ in 0..count {
                let id = self.reader.varint("Paletted Container palette entry")?;
                if id < 0 {
                    return Err(malformed(
                        "Paletted Container palette entry",
                        format!("negative id {id}"),
                    ));
                }
                palette.push(id as u32);
            }
            (palette, false)
        } else if bits == global_bits {
            (Vec::new(), true)
        } else {
            return Err(malformed(
                "Paletted Container bits",
                format!("{field} has illegal width {bits}"),
            ));
        };
        let words = self.reader.varint("Paletted Container data long count")?;
        let expected = if bits == 0 {
            0
        } else {
            entries.div_ceil(64 / usize::from(bits))
        };
        if words < 0 || words as usize != expected {
            return Err(malformed("Paletted Container data long count", format!("{field} has {words} longs, expected {expected} for bits={bits} entries={entries}")));
        }
        let mut packed = Vec::with_capacity(words as usize);
        for _ in 0..words {
            packed.push(self.reader.i64("Paletted Container packed data")? as u64);
        }
        let mut values = Vec::with_capacity(entries);
        if bits == 0 {
            values.resize(entries, palette[0]);
        } else {
            let per_long = 64 / usize::from(bits);
            let mask = (1u64 << bits) - 1;
            for index in 0..entries {
                let value = ((packed[index / per_long] >> ((index % per_long) * usize::from(bits)))
                    & mask) as u32;
                if global {
                    values.push(value);
                } else {
                    values.push(*palette.get(value as usize).ok_or_else(|| {
                        malformed(
                            "Paletted Container packed index",
                            format!(
                                "{field} index {value} outside {} palette entries",
                                palette.len()
                            ),
                        )
                    })?);
                }
            }
        }
        Ok((bits, palette, values))
    }
}

fn read_nbt(
    bytes: &[u8],
    field: &'static str,
) -> Result<(horizon_nbt::NamedTag, usize), ClientError> {
    if bytes.len() > MAX_NBT_BYTES {
        return Err(malformed(
            field,
            format!("NBT payload exceeds {MAX_NBT_BYTES} byte cap"),
        ));
    }
    let mut cursor = Cursor::new(bytes);
    let tag = read_named(&mut cursor).map_err(|e| malformed(field, e.to_string()))?;
    let used = usize::try_from(cursor.position())
        .map_err(|_| malformed(field, "consumed byte count overflow"))?;
    if used == 0 || used > bytes.len() {
        return Err(malformed(field, "invalid consumed length"));
    }
    Ok((tag, used))
}

fn decode_component_reason(body: &[u8]) -> Result<String, ClientError> {
    let (text, used) = read_string_with_limit(body, 262_144)?;
    ensure_consumed("Disconnect reason", used, body.len())?;
    let value: Value = serde_json::from_str(&text)
        .map_err(|e| malformed("Disconnect reason JSON", e.to_string()))?;
    Ok(value
        .get("text")
        .and_then(Value::as_str)
        .map(str::to_owned)
        .unwrap_or(text))
}

fn read_i64_exact(body: &[u8], field: &'static str) -> Result<i64, ClientError> {
    if body.len() != 8 {
        return Err(malformed(
            field,
            format!("expected 8 bytes, received {}", body.len()),
        ));
    }
    Ok(i64::from_be_bytes(
        body.try_into()
            .map_err(|_| malformed(field, "expected 8 bytes"))?,
    ))
}

fn ensure_consumed(field: &'static str, used: usize, total: usize) -> Result<(), ClientError> {
    if used != total {
        return Err(malformed(
            field,
            format!("{} trailing bytes", total.saturating_sub(used)),
        ));
    }
    Ok(())
}
fn malformed(field: &'static str, detail: impl Into<String>) -> ClientError {
    ClientError::Protocol {
        field,
        detail: detail.into(),
    }
}
fn unexpected(state: &'static str, expected: i32, actual: i32) -> ClientError {
    ClientError::UnexpectedPacket {
        state,
        expected,
        actual,
    }
}
fn fnv1a64(bytes: &[u8]) -> u64 {
    let mut hash = 0xcbf2_9ce4_8422_2325u64;
    for byte in bytes {
        hash ^= u64::from(*byte);
        hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
    }
    hash
}
