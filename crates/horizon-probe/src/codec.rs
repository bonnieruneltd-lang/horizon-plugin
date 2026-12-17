//! Independent protocol-763 wire primitives.
//!
//! Written from the documented layout, not from the server's codec:
//!
//! - `VarInt`: little-endian base 128, seven payload bits per byte, bit `0x80`
//!   set means "one more byte", at most 5 bytes for a 32-bit value / 10 for a
//!   64-bit value. Bits beyond the width of the target are discarded, the same
//!   leniency a vanilla client has.
//! - `String (n)`: `VarInt` **byte** length (not character count) followed by
//!   `n` bytes of UTF-8.
//! - Frame: `VarInt` payload length followed by exactly that many payload bytes.
//!   Protocol 763's 21-bit length field makes a canonical prefix at most 3
//!   bytes; the reader here takes a bound as a parameter so a test can pin what
//!   the server accepts instead of assuming it.
//!
//! Every error names the failure; tests assert on the error, never on a panic.

use std::fmt;
use std::io::{self, Read};

/// Largest value a 21-bit protocol-763 frame length can express.
pub const MAX_FRAME_LEN: i32 = 2_097_151;

/// A decode failure. All of them are reachable from untrusted bytes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ProtoError {
    /// The peer closed cleanly before the first byte of a new frame.
    Eof,
    /// Fewer bytes than the encoding needs.
    Truncated { needed: usize, available: usize },
    /// More continuation bytes than the target width allows.
    VarIntTooLong { max: usize },
    /// A `String` length prefix is negative.
    NegativeLength(i32),
    /// A `String` length prefix exceeds the documented cap for the field.
    StringTooLong { len: usize, max: usize },
    /// A frame length exceeds the cap the caller allows.
    FrameTooLarge { len: usize, max: usize },
    /// A `String` body is not valid UTF-8.
    InvalidUtf8(String),
    /// Trailing bytes after a packet that must consume the whole payload.
    TrailingBytes(usize),
    /// A packet id that the state does not accept.
    UnexpectedPacketId { expected: i32, actual: i32 },
    /// The socket read deadline elapsed before the frame was complete. Kept
    /// distinct from [`ProtoError::Io`] because "nothing arrived yet" is a
    /// *result* every play-state loop has to branch on, not a transport error.
    Timeout,
    /// A socket error (reset, broken pipe).
    Io(String),
}

impl fmt::Display for ProtoError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Eof => write!(f, "peer closed the connection"),
            Self::Truncated { needed, available } => {
                write!(f, "truncated: needed {needed} bytes, {available} available")
            }
            Self::VarIntTooLong { max } => write!(f, "VarInt longer than {max} bytes"),
            Self::NegativeLength(len) => write!(f, "negative length prefix {len}"),
            Self::StringTooLong { len, max } => {
                write!(f, "string length {len} exceeds the {max}-byte cap")
            }
            Self::FrameTooLarge { len, max } => {
                write!(f, "frame length {len} exceeds the {max}-byte cap")
            }
            Self::InvalidUtf8(message) => write!(f, "invalid UTF-8 string: {message}"),
            Self::TrailingBytes(count) => write!(f, "{count} trailing bytes after the packet"),
            Self::UnexpectedPacketId { expected, actual } => {
                write!(
                    f,
                    "unexpected packet id {actual:#04x}, expected {expected:#04x}"
                )
            }
            Self::Timeout => write!(f, "read deadline elapsed before the frame was complete"),
            Self::Io(message) => write!(f, "socket error: {message}"),
        }
    }
}

impl std::error::Error for ProtoError {}

impl From<io::Error> for ProtoError {
    fn from(error: io::Error) -> Self {
        Self::Io(error.to_string())
    }
}

/// Encodes an `i32` as a protocol `VarInt`. Canonical (shortest) encoding.
pub fn varint(value: i32) -> Vec<u8> {
    let mut remaining = value as u32;
    let mut out = Vec::with_capacity(5);
    loop {
        if remaining & !0x7f == 0 {
            out.push(remaining as u8);
            return out;
        }
        out.push(((remaining & 0x7f) | 0x80) as u8);
        remaining >>= 7;
    }
}

/// Encodes an `i64` as a protocol `VarLong`. Canonical (shortest) encoding.
pub fn varlong(value: i64) -> Vec<u8> {
    let mut remaining = value as u64;
    let mut out = Vec::with_capacity(10);
    loop {
        if remaining & !0x7f == 0 {
            out.push(remaining as u8);
            return out;
        }
        out.push(((remaining & 0x7f) | 0x80) as u8);
        remaining >>= 7;
    }
}

/// Decodes one `VarInt`, returning `(value, bytes used)`.
pub fn read_varint(input: &[u8]) -> Result<(i32, usize), ProtoError> {
    let (value, used) = read_varint_bits(input, 5)?;
    Ok((value as u32 as i32, used))
}

/// Decodes one `VarLong`, returning `(value, bytes used)`.
pub fn read_varlong(input: &[u8]) -> Result<(i64, usize), ProtoError> {
    let (value, used) = read_varint_bits(input, 10)?;
    Ok((value as i64, used))
}

fn read_varint_bits(input: &[u8], max_bytes: usize) -> Result<(u64, usize), ProtoError> {
    let mut value: u64 = 0;
    let mut shift = 0;
    for (index, byte) in input.iter().take(max_bytes).enumerate() {
        value |= u64::from(byte & 0x7f) << shift;
        if byte & 0x80 == 0 {
            return Ok((value, index + 1));
        }
        shift += 7;
    }
    if input.len() >= max_bytes {
        return Err(ProtoError::VarIntTooLong { max: max_bytes });
    }
    Err(ProtoError::Truncated {
        needed: 1,
        available: input.len(),
    })
}

/// Reads a protocol `String (max_bytes)`, returning `(text, bytes used)`.
pub fn read_string(input: &[u8], max_bytes: usize) -> Result<(String, usize), ProtoError> {
    let (len, prefix_len) = read_varint(input)?;
    if len < 0 {
        return Err(ProtoError::NegativeLength(len));
    }
    let len = len as usize;
    if len > max_bytes {
        return Err(ProtoError::StringTooLong {
            len,
            max: max_bytes,
        });
    }
    let end = prefix_len + len;
    if input.len() < end {
        return Err(ProtoError::Truncated {
            needed: len,
            available: input.len() - prefix_len,
        });
    }
    let text = std::str::from_utf8(&input[prefix_len..end])
        .map_err(|error| ProtoError::InvalidUtf8(error.to_string()))?;
    Ok((text.to_string(), end))
}

/// Writes a protocol `String (max_bytes)`: `VarInt(byte length)` + UTF-8 bytes.
pub fn write_string(out: &mut Vec<u8>, text: &str, max_bytes: usize) -> Result<(), ProtoError> {
    if text.len() > max_bytes {
        return Err(ProtoError::StringTooLong {
            len: text.len(),
            max: max_bytes,
        });
    }
    out.extend_from_slice(&varint(text.len() as i32));
    out.extend_from_slice(text.as_bytes());
    Ok(())
}

/// One decoded frame.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Frame {
    /// The raw length-prefix bytes that were on the wire (canonical or not).
    pub prefix: Vec<u8>,
    /// The decoded payload length.
    pub length: i32,
    /// The payload itself; always exactly `length` bytes.
    pub payload: Vec<u8>,
}

/// Encodes a frame: `VarInt(len) || payload`.
pub fn frame(payload: &[u8]) -> Vec<u8> {
    let mut out = varint(payload.len() as i32);
    out.extend_from_slice(payload);
    out
}

/// Reads one frame from `reader`, accepting a length prefix of at most
/// `max_prefix_bytes` bytes.
///
/// The payload is allocated only after the length prefix decodes, so a hostile
/// peer that announces a huge frame costs the probe nothing either.
pub fn read_frame<R: Read>(reader: &mut R, max_prefix_bytes: usize) -> Result<Frame, ProtoError> {
    read_frame_with_cap(reader, max_prefix_bytes, MAX_FRAME_LEN as usize)
}

/// [`read_frame`] with an explicit payload cap, checked before allocation.
pub fn read_frame_with_cap<R: Read>(
    reader: &mut R,
    max_prefix_bytes: usize,
    max_payload: usize,
) -> Result<Frame, ProtoError> {
    let mut prefix: Vec<u8> = Vec::with_capacity(max_prefix_bytes);
    loop {
        let mut byte = [0u8; 1];
        match reader.read(&mut byte) {
            Ok(0) => {
                return Err(if prefix.is_empty() {
                    ProtoError::Eof
                } else {
                    ProtoError::Truncated {
                        needed: 1,
                        available: 0,
                    }
                });
            }
            Ok(_) => {}
            Err(error) if error.kind() == io::ErrorKind::Interrupted => continue,
            Err(error)
                if matches!(
                    error.kind(),
                    io::ErrorKind::WouldBlock | io::ErrorKind::TimedOut
                ) =>
            {
                return Err(ProtoError::Timeout);
            }
            Err(error) => return Err(ProtoError::Io(error.to_string())),
        }
        prefix.push(byte[0]);
        if byte[0] & 0x80 == 0 {
            break;
        }
        if prefix.len() == max_prefix_bytes {
            return Err(ProtoError::VarIntTooLong {
                max: max_prefix_bytes,
            });
        }
    }
    let (length, used) = read_varint(&prefix)?;
    if used != prefix.len() {
        return Err(ProtoError::TrailingBytes(prefix.len() - used));
    }
    if length < 0 {
        return Err(ProtoError::NegativeLength(length));
    }
    if length as usize > max_payload {
        return Err(ProtoError::FrameTooLarge {
            len: length as usize,
            max: max_payload,
        });
    }
    let mut payload = vec![0u8; length as usize];
    reader.read_exact(&mut payload).map_err(|error| {
        if error.kind() == io::ErrorKind::UnexpectedEof {
            ProtoError::Truncated {
                needed: length as usize,
                available: 0,
            }
        } else if matches!(
            error.kind(),
            io::ErrorKind::WouldBlock | io::ErrorKind::TimedOut
        ) {
            ProtoError::Timeout
        } else {
            ProtoError::Io(error.to_string())
        }
    })?;
    Ok(Frame {
        prefix,
        length,
        payload,
    })
}

/// Splits a packet payload into `(id, offset)`, the way every state handler does.
pub fn packet_id(payload: &[u8]) -> Result<(i32, usize), ProtoError> {
    read_varint(payload)
}

/// Checks a packet payload starts with `expected_id`, returning the body offset.
pub fn expect_packet(payload: &[u8], expected_id: i32) -> Result<usize, ProtoError> {
    let (id, offset) = packet_id(payload)?;
    if id != expected_id {
        return Err(ProtoError::UnexpectedPacketId {
            expected: expected_id,
            actual: id,
        });
    }
    Ok(offset)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn varint_edges_round_trip() {
        for value in [
            0,
            1,
            127,
            128,
            255,
            25565,
            2_097_151,
            i32::MAX,
            -1,
            i32::MIN,
        ] {
            let encoded = varint(value);
            assert!(encoded.len() <= 5, "{value} encoded in >5 bytes");
            let (decoded, used) = read_varint(&encoded).expect("decode");
            assert_eq!(decoded, value, "round trip {value}");
            assert_eq!(used, encoded.len(), "consumed every byte for {value}");
        }
    }

    #[test]
    fn varint_golden_bytes_are_the_documented_ones() {
        assert_eq!(varint(0), vec![0x00]);
        assert_eq!(varint(1), vec![0x01]);
        assert_eq!(varint(127), vec![0x7f]);
        assert_eq!(varint(128), vec![0x80, 0x01]);
        assert_eq!(varint(255), vec![0xff, 0x01]);
        assert_eq!(varint(25565), vec![0xdd, 0xc7, 0x01]);
        // -1 is the five-byte all-ones pattern.
        assert_eq!(varint(-1), vec![0xff, 0xff, 0xff, 0xff, 0x0f]);
    }

    #[test]
    fn varlong_widths() {
        for value in [0, 1, i64::MAX, i64::MIN, -1] {
            let encoded = varlong(value);
            assert!(encoded.len() <= 10);
            let (decoded, used) = read_varlong(&encoded).expect("decode");
            assert_eq!(decoded, value);
            assert_eq!(used, encoded.len());
        }
        assert_eq!(varlong(-1).len(), 10);
    }

    #[test]
    fn truncated_varint_is_an_error_not_a_panic() {
        assert_eq!(
            read_varint(&[0x80]),
            Err(ProtoError::Truncated {
                needed: 1,
                available: 1
            })
        );
        assert_eq!(
            read_varint(&[]),
            Err(ProtoError::Truncated {
                needed: 1,
                available: 0
            })
        );
    }

    #[test]
    fn five_continuation_bytes_is_too_long() {
        assert_eq!(
            read_varint(&[0x80, 0x80, 0x80, 0x80, 0x80]),
            Err(ProtoError::VarIntTooLong { max: 5 })
        );
    }

    #[test]
    fn string_length_is_a_byte_count_not_a_char_count() {
        let text = "\u{1f600}\u{4e16}"; // 4 + 3 bytes, 2 chars
        let mut out = Vec::new();
        write_string(&mut out, text, 32767).expect("encode");
        assert_eq!(&out[..1], &[7], "prefix is the UTF-8 byte length");
        let (decoded, used) = read_string(&out, 32767).expect("decode");
        assert_eq!(decoded, text);
        assert_eq!(used, out.len());
    }

    #[test]
    fn string_caps_and_utf8_are_enforced() {
        assert_eq!(
            read_string(&[0xff, 0xff, 0xff, 0xff, 0x0f], 255),
            Err(ProtoError::NegativeLength(-1))
        );
        assert!(matches!(
            read_string(&[0x02, 0xff, 0xfe], 255),
            Err(ProtoError::InvalidUtf8(_))
        ));
        assert_eq!(
            read_string(&[0x05, b'a'], 255),
            Err(ProtoError::Truncated {
                needed: 5,
                available: 1
            })
        );
        assert!(matches!(
            read_string(&[0xc8, 0x01], 199),
            Err(ProtoError::StringTooLong { len: 200, max: 199 })
        ));
        // Exactly at the cap is legal; one byte over is not.
        assert!(matches!(
            read_string(&[0xc8, 0x01], 200),
            Err(ProtoError::Truncated { .. })
        ));
    }

    #[test]
    fn frames_round_trip_and_bound_the_prefix() {
        let payload = b"hello".to_vec();
        let bytes = frame(&payload);
        assert_eq!(bytes, vec![0x05, b'h', b'e', b'l', b'l', b'o']);
        let mut cursor = bytes.as_slice();
        assert_eq!(
            read_frame(&mut cursor, 3).expect("frame"),
            Frame {
                prefix: vec![0x05],
                length: 5,
                payload
            }
        );

        let mut cursor: &[u8] = &[0x80, 0x80, 0x80, 0x01];
        assert_eq!(
            read_frame(&mut cursor, 3),
            Err(ProtoError::VarIntTooLong { max: 3 })
        );

        let mut cursor: &[u8] = &[];
        assert_eq!(read_frame(&mut cursor, 3), Err(ProtoError::Eof));
    }
}
