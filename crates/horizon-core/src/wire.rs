//! Public payload codec primitives for protocol 763 (ADR-0001 §5).
//!
//! This is the single source of truth for `VarInt`/`VarLong` and bounded
//! protocol strings. It deliberately performs **no I/O**: no `tokio`, no
//! `std::net`, no sockets. Framing (length prefix, maximum frame size, socket
//! buffers) lives in `horizon_server::net::frame`, which re-exports these types
//! so the plan's "`net` has VarInt" reading still holds.
//!
//! Every reader is bounded and allocation-free before its length check: a
//! malformed `VarInt` can never panic and can never make a caller allocate more
//! than the configured cap.
//!
//! ```
//! use horizon_core::wire::{read_string, write_string, VarInt};
//!
//! let (value, used) = VarInt::read_from(&[0x80, 0x01]).expect("two-byte VarInt");
//! assert_eq!((value.value(), used), (128, 2));
//!
//! let mut out = Vec::new();
//! write_string(&mut out, "localhost").expect("short string");
//! let (text, _) = read_string(&out).expect("round trip");
//! assert_eq!(text, "localhost");
//! ```

use thiserror::Error;

/// Maximum VarInt width on the wire (32-bit payload in 7-bit groups).
pub const MAX_VARINT_BYTES: usize = 5;
/// Maximum VarLong width on the wire (64-bit payload in 7-bit groups).
pub const MAX_VARLONG_BYTES: usize = 10;
/// Documented maximum for a protocol string field (`String (32767)`).
pub const MAX_STRING_BYTES: usize = 32_767;

/// A rejected payload field. Every variant is reachable from untrusted input
/// and none of them panics.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Error)]
pub enum WireError {
    #[error("VarInt/VarLong truncated: {available} bytes available, {needed} needed")]
    Truncated { needed: usize, available: usize },
    #[error("VarInt is longer than 5 bytes or overflows i32")]
    VarIntTooLong,
    #[error("VarLong is longer than 10 bytes or overflows i64")]
    VarLongTooLong,
    #[error("string length {len} exceeds the {max}-byte cap")]
    StringTooLong { len: usize, max: usize },
    #[error("negative string length {0}")]
    NegativeStringLength(i32),
    #[error("string is not valid UTF-8")]
    InvalidUtf8,
}

/// A protocol `VarInt`: a 32-bit value in at most five 7-bit groups.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct VarInt(pub i32);

impl VarInt {
    /// Wire width limit.
    pub const MAX_BYTES: usize = MAX_VARINT_BYTES;

    pub const fn new(value: i32) -> Self {
        Self(value)
    }

    pub const fn value(self) -> i32 {
        self.0
    }

    /// Number of bytes [`Self::write_to`] appends, 1..=5.
    pub const fn encoded_len(self) -> usize {
        let mut remaining = self.0 as u32;
        let mut len = 1;
        while remaining >= 0x80 {
            remaining >>= 7;
            len += 1;
        }
        len
    }

    pub fn write_to(self, out: &mut Vec<u8>) {
        let mut remaining = self.0 as u32;
        loop {
            if remaining < 0x80 {
                out.push(remaining as u8);
                return;
            }
            out.push(((remaining & 0x7F) as u8) | 0x80);
            remaining >>= 7;
        }
    }

    pub fn to_bytes(self) -> Vec<u8> {
        let mut out = Vec::with_capacity(self.encoded_len());
        self.write_to(&mut out);
        out
    }

    /// Reads a VarInt, returning the value and the number of bytes consumed.
    ///
    /// Rejects a continuation bit in the fifth byte (more than five bytes) and a
    /// fifth byte that would overflow `i32`, both before touching the rest of
    /// the buffer.
    pub fn read_from(input: &[u8]) -> Result<(Self, usize), WireError> {
        let mut result = 0u32;
        for index in 0..Self::MAX_BYTES {
            let byte = match input.get(index) {
                Some(byte) => *byte,
                None => {
                    return Err(WireError::Truncated {
                        needed: Self::MAX_BYTES,
                        available: input.len(),
                    })
                }
            };
            if index == Self::MAX_BYTES - 1 && byte & 0xF0 != 0 {
                // Continuation bit or bits 32..34 set: not a 32-bit VarInt.
                return Err(WireError::VarIntTooLong);
            }
            result |= u32::from(byte & 0x7F) << (7 * index);
            if byte & 0x80 == 0 {
                return Ok((Self(result as i32), index + 1));
            }
        }
        Err(WireError::VarIntTooLong)
    }
}

impl From<i32> for VarInt {
    fn from(value: i32) -> Self {
        Self(value)
    }
}

impl From<VarInt> for i32 {
    fn from(value: VarInt) -> Self {
        value.0
    }
}

/// A protocol `VarLong`: a 64-bit value in at most ten 7-bit groups.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct VarLong(pub i64);

impl VarLong {
    /// Wire width limit.
    pub const MAX_BYTES: usize = MAX_VARLONG_BYTES;

    pub const fn new(value: i64) -> Self {
        Self(value)
    }

    pub const fn value(self) -> i64 {
        self.0
    }

    /// Number of bytes [`Self::write_to`] appends, 1..=10.
    pub const fn encoded_len(self) -> usize {
        let mut remaining = self.0 as u64;
        let mut len = 1;
        while remaining >= 0x80 {
            remaining >>= 7;
            len += 1;
        }
        len
    }

    pub fn write_to(self, out: &mut Vec<u8>) {
        let mut remaining = self.0 as u64;
        loop {
            if remaining < 0x80 {
                out.push(remaining as u8);
                return;
            }
            out.push(((remaining & 0x7F) as u8) | 0x80);
            remaining >>= 7;
        }
    }

    pub fn to_bytes(self) -> Vec<u8> {
        let mut out = Vec::with_capacity(self.encoded_len());
        self.write_to(&mut out);
        out
    }

    /// Reads a VarLong, returning the value and the number of bytes consumed.
    ///
    /// Rejects a continuation bit in the tenth byte and any tenth byte that
    /// would overflow `i64`.
    pub fn read_from(input: &[u8]) -> Result<(Self, usize), WireError> {
        let mut result = 0u64;
        for index in 0..Self::MAX_BYTES {
            let byte = match input.get(index) {
                Some(byte) => *byte,
                None => {
                    return Err(WireError::Truncated {
                        needed: Self::MAX_BYTES,
                        available: input.len(),
                    })
                }
            };
            if index == Self::MAX_BYTES - 1 && byte > 0x01 {
                // Continuation bit or bits 64..70 set: not a 64-bit VarLong.
                return Err(WireError::VarLongTooLong);
            }
            result |= u64::from(byte & 0x7F) << (7 * index);
            if byte & 0x80 == 0 {
                return Ok((Self(result as i64), index + 1));
            }
        }
        Err(WireError::VarLongTooLong)
    }
}

impl From<i64> for VarLong {
    fn from(value: i64) -> Self {
        Self(value)
    }
}

impl From<VarLong> for i64 {
    fn from(value: VarLong) -> Self {
        value.0
    }
}

/// Reads a protocol string with the documented 32767-byte cap.
///
/// The length is validated **before** the payload slice is taken, so a hostile
/// length cannot drive an allocation larger than the cap.
pub fn read_string(input: &[u8]) -> Result<(String, usize), WireError> {
    read_string_with_limit(input, MAX_STRING_BYTES)
}

/// Reads a protocol string with a tighter caller-supplied cap (for example a
/// 255-byte handshake host).
pub fn read_string_with_limit(input: &[u8], max: usize) -> Result<(String, usize), WireError> {
    let (length, prefix) = VarInt::read_from(input)?;
    let length = length.value();
    if length < 0 {
        return Err(WireError::NegativeStringLength(length));
    }
    let length = length as usize;
    if length > max {
        return Err(WireError::StringTooLong { len: length, max });
    }
    let available = input.len().saturating_sub(prefix);
    if available < length {
        return Err(WireError::Truncated {
            needed: length,
            available,
        });
    }
    let bytes = &input[prefix..prefix + length];
    let text = std::str::from_utf8(bytes)
        .map_err(|_| WireError::InvalidUtf8)?
        .to_string();
    Ok((text, prefix + length))
}

/// Writes a protocol string with the documented 32767-byte cap.
pub fn write_string(out: &mut Vec<u8>, value: &str) -> Result<(), WireError> {
    write_string_with_limit(out, value, MAX_STRING_BYTES)
}

/// Writes a protocol string with a tighter caller-supplied cap.
pub fn write_string_with_limit(
    out: &mut Vec<u8>,
    value: &str,
    max: usize,
) -> Result<(), WireError> {
    let bytes = value.as_bytes();
    if bytes.len() > max {
        return Err(WireError::StringTooLong {
            len: bytes.len(),
            max,
        });
    }
    VarInt::new(bytes.len() as i32).write_to(out);
    out.extend_from_slice(bytes);
    Ok(())
}
