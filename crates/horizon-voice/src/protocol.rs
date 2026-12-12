use thiserror::Error;

pub const MAGIC: u32 = 0x485A_5643; // "HZVC"
pub const MAX_PAYLOAD: usize = 1_200;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum VoiceErrorCode {
    UnsupportedVersion = 1,
    Unauthorized = 2,
    ServerFull = 3,
    NotAuthenticated = 4,
    Malformed = 5,
    Disabled = 6,
    Timeout = 7,
}

impl VoiceErrorCode {
    fn from_u8(value: u8) -> Option<Self> {
        Some(match value {
            1 => Self::UnsupportedVersion,
            2 => Self::Unauthorized,
            3 => Self::ServerFull,
            4 => Self::NotAuthenticated,
            5 => Self::Malformed,
            6 => Self::Disabled,
            7 => Self::Timeout,
            _ => return None,
        })
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum Packet {
    Hello {
        player_id: u64,
        token: u64,
        x: f32,
        y: f32,
        z: f32,
        group: u32,
        capabilities: u32,
    },
    Welcome {
        session: u64,
        sample_rate: u32,
        frame_ms: u16,
        bitrate: u32,
    },
    Position {
        session: u64,
        x: f32,
        y: f32,
        z: f32,
        group: u32,
    },
    Voice {
        session: u64,
        sequence: u32,
        timestamp_ms: u32,
        group: u32,
        payload: Vec<u8>,
    },
    Ping {
        nonce: u32,
    },
    Pong {
        nonce: u32,
    },
    Bye {
        session: u64,
    },
    Error {
        code: VoiceErrorCode,
    },
}

#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum ProtocolError {
    #[error("packet too short")]
    TooShort,
    #[error("bad voice magic")]
    BadMagic,
    #[error("unsupported voice protocol version {got}, expected {expected}")]
    UnsupportedVersion { got: u16, expected: u16 },
    #[error("unknown packet kind {0}")]
    UnknownKind(u8),
    #[error("voice payload too large")]
    TooLarge,
    #[error("malformed voice packet: {0}")]
    Malformed(&'static str),
}

impl Packet {
    pub fn encode(&self, version: u16) -> Vec<u8> {
        let mut out = Vec::with_capacity(64);
        put_u32(&mut out, MAGIC);
        put_u16(&mut out, version);
        out.push(self.kind());
        match self {
            Packet::Hello {
                player_id,
                token,
                x,
                y,
                z,
                group,
                capabilities,
            } => {
                put_u64(&mut out, *player_id);
                put_u64(&mut out, *token);
                put_f32(&mut out, *x);
                put_f32(&mut out, *y);
                put_f32(&mut out, *z);
                put_u32(&mut out, *group);
                put_u32(&mut out, *capabilities);
            }
            Packet::Welcome {
                session,
                sample_rate,
                frame_ms,
                bitrate,
            } => {
                put_u64(&mut out, *session);
                put_u32(&mut out, *sample_rate);
                put_u16(&mut out, *frame_ms);
                put_u32(&mut out, *bitrate);
            }
            Packet::Position {
                session,
                x,
                y,
                z,
                group,
            } => {
                put_u64(&mut out, *session);
                put_f32(&mut out, *x);
                put_f32(&mut out, *y);
                put_f32(&mut out, *z);
                put_u32(&mut out, *group);
            }
            Packet::Voice {
                session,
                sequence,
                timestamp_ms,
                group,
                payload,
            } => {
                put_u64(&mut out, *session);
                put_u32(&mut out, *sequence);
                put_u32(&mut out, *timestamp_ms);
                put_u32(&mut out, *group);
                put_u16(&mut out, payload.len() as u16);
                out.extend_from_slice(payload);
            }
            Packet::Ping { nonce } | Packet::Pong { nonce } => put_u32(&mut out, *nonce),
            Packet::Bye { session } => put_u64(&mut out, *session),
            Packet::Error { code } => out.push(*code as u8),
        }
        out
    }

    pub fn decode(bytes: &[u8], expected_version: u16) -> Result<Self, ProtocolError> {
        let mut reader = Reader::new(bytes);
        if reader.u32()? != MAGIC {
            return Err(ProtocolError::BadMagic);
        }
        let version = reader.u16()?;
        if version != expected_version {
            return Err(ProtocolError::UnsupportedVersion {
                got: version,
                expected: expected_version,
            });
        }
        let kind = reader.u8()?;
        let packet = match kind {
            1 => Packet::Hello {
                player_id: reader.u64()?,
                token: reader.u64()?,
                x: reader.f32()?,
                y: reader.f32()?,
                z: reader.f32()?,
                group: reader.u32()?,
                capabilities: reader.u32()?,
            },
            2 => Packet::Welcome {
                session: reader.u64()?,
                sample_rate: reader.u32()?,
                frame_ms: reader.u16()?,
                bitrate: reader.u32()?,
            },
            3 => Packet::Position {
                session: reader.u64()?,
                x: reader.f32()?,
                y: reader.f32()?,
                z: reader.f32()?,
                group: reader.u32()?,
            },
            4 => {
                let session = reader.u64()?;
                let sequence = reader.u32()?;
                let timestamp_ms = reader.u32()?;
                let group = reader.u32()?;
                let length = reader.u16()? as usize;
                if length > MAX_PAYLOAD {
                    return Err(ProtocolError::TooLarge);
                }
                Packet::Voice {
                    session,
                    sequence,
                    timestamp_ms,
                    group,
                    payload: reader.bytes(length)?.to_vec(),
                }
            }
            5 => Packet::Ping {
                nonce: reader.u32()?,
            },
            6 => Packet::Pong {
                nonce: reader.u32()?,
            },
            7 => Packet::Bye {
                session: reader.u64()?,
            },
            8 => Packet::Error {
                code: VoiceErrorCode::from_u8(reader.u8()?)
                    .ok_or(ProtocolError::Malformed("unknown error code"))?,
            },
            other => return Err(ProtocolError::UnknownKind(other)),
        };
        if !reader.is_done() {
            return Err(ProtocolError::Malformed("trailing bytes"));
        }
        Ok(packet)
    }

    fn kind(&self) -> u8 {
        match self {
            Packet::Hello { .. } => 1,
            Packet::Welcome { .. } => 2,
            Packet::Position { .. } => 3,
            Packet::Voice { .. } => 4,
            Packet::Ping { .. } => 5,
            Packet::Pong { .. } => 6,
            Packet::Bye { .. } => 7,
            Packet::Error { .. } => 8,
        }
    }
}

struct Reader<'a> {
    bytes: &'a [u8],
    offset: usize,
}

impl<'a> Reader<'a> {
    fn new(bytes: &'a [u8]) -> Self {
        Self { bytes, offset: 0 }
    }

    fn bytes(&mut self, length: usize) -> Result<&'a [u8], ProtocolError> {
        let slice = self
            .bytes
            .get(self.offset..self.offset + length)
            .ok_or(ProtocolError::TooShort)?;
        self.offset += length;
        Ok(slice)
    }

    fn u8(&mut self) -> Result<u8, ProtocolError> {
        Ok(self.bytes(1)?[0])
    }

    fn u16(&mut self) -> Result<u16, ProtocolError> {
        let bytes = self.bytes(2)?;
        Ok(u16::from_be_bytes([bytes[0], bytes[1]]))
    }

    fn u32(&mut self) -> Result<u32, ProtocolError> {
        let bytes = self.bytes(4)?;
        Ok(u32::from_be_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]))
    }

    fn u64(&mut self) -> Result<u64, ProtocolError> {
        let bytes = self.bytes(8)?;
        Ok(u64::from_be_bytes([
            bytes[0], bytes[1], bytes[2], bytes[3], bytes[4], bytes[5], bytes[6], bytes[7],
        ]))
    }

    fn f32(&mut self) -> Result<f32, ProtocolError> {
        Ok(f32::from_bits(self.u32()?))
    }

    fn is_done(&self) -> bool {
        self.offset == self.bytes.len()
    }
}

fn put_u16(out: &mut Vec<u8>, value: u16) {
    out.extend_from_slice(&value.to_be_bytes());
}

fn put_u32(out: &mut Vec<u8>, value: u32) {
    out.extend_from_slice(&value.to_be_bytes());
}

fn put_u64(out: &mut Vec<u8>, value: u64) {
    out.extend_from_slice(&value.to_be_bytes());
}

fn put_f32(out: &mut Vec<u8>, value: f32) {
    put_u32(out, value.to_bits());
}
