//! zlib frame compression for protocol 763 (I1), with a decompressed-size cap
//! that is enforced **before** any allocation.
//!
//! After the server sends `Set Compression`, every frame payload is
//! `VarInt(data_length) || payload`, where
//!
//! - `data_length == 0` means the rest of the frame is the packet, uncompressed;
//! - `data_length > 0` means the rest of the frame is a zlib (RFC 1950) stream
//!   that inflates to exactly `data_length` bytes.
//!
//! Three bounds make a compression bomb harmless, in this order:
//!
//! 1. the **outer** frame length is capped by [`crate::net::frame::MAX_FRAME_LEN`]
//!    and the caller's per-state cap before the buffer is allocated;
//! 2. the declared `data_length` is checked against [`MAX_DECOMPRESSED_LEN`] and
//!    the caller's cap **before** the output buffer exists;
//! 3. the output buffer is exactly `data_length` bytes and the inflater is read
//!    into it; one extra byte is probed afterwards, so a stream that inflates
//!    past its declaration is rejected instead of growing.
//!
//! This module is pure: no socket, no `await`, no `tokio`. Socket reads stay in
//! [`crate::net::frame`] (ADR-0001 §5).

use crate::net::frame::MAX_FRAME_LEN;
use flate2::read::ZlibDecoder;
use flate2::write::ZlibEncoder;
use flate2::Compression as FlateLevel;
use horizon_core::wire::VarInt;
use std::io::{self, Read};
use thiserror::Error;

/// Hard cap for one decompressed frame (the 21-bit protocol 763 length field,
/// same value as [`MAX_FRAME_LEN`]). Nothing may allocate more than this for a
/// single inbound frame, whatever the peer declares.
pub const MAX_DECOMPRESSED_LEN: usize = MAX_FRAME_LEN;

/// `[server].compression_threshold = -1`: compression disabled (the I0 wire).
pub const DISABLED: i32 = -1;

/// A rejected compressed frame. Every variant is reachable from untrusted bytes
/// and none of them panics.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum CompressionError {
    #[error("compressed frame is missing its uncompressed-length prefix")]
    MissingPrefix,
    #[error("uncompressed-length prefix is not a valid VarInt: {0}")]
    MalformedPrefix(String),
    #[error("negative uncompressed length {0}")]
    NegativeLength(i32),
    #[error("frame declares {declared} uncompressed bytes, above the {max}-byte cap")]
    TooLarge { declared: usize, max: usize },
    #[error("frame declares {declared} uncompressed bytes, below the {threshold}-byte threshold")]
    BelowThreshold { declared: usize, threshold: i32 },
    #[error("zlib stream is corrupt: {0}")]
    Corrupt(String),
    #[error("zlib stream ended after {actual} bytes, {declared} were declared")]
    Short { actual: usize, declared: usize },
    #[error("zlib stream inflated past its declared {declared} bytes")]
    Overlong { declared: usize },
    #[error("deflate failed: {0}")]
    Deflate(String),
}

/// Maps `[server].compression_threshold` to the frame codec's mode.
///
/// `-1` is [`None`] (no compression); anything else is `Some(threshold)`.
pub fn mode(threshold: i32) -> Option<i32> {
    if threshold == DISABLED {
        None
    } else {
        Some(threshold)
    }
}

/// Encodes one packet payload for the compressed wire format.
///
/// Frames below the threshold, and empty payloads, use the `0`-length
/// (uncompressed) form, which is legal at every threshold. If deflating would
/// push the frame past [`MAX_FRAME_LEN`] (only possible for a payload within a
/// few bytes of the cap, where deflate cannot win), the uncompressed form is
/// used instead of failing the write.
pub fn encode_payload(
    payload: &[u8],
    compression: Option<i32>,
) -> Result<Vec<u8>, CompressionError> {
    let threshold = match compression {
        None => return Ok(payload.to_vec()),
        Some(threshold) => threshold,
    };
    if payload.is_empty() || payload.len() < threshold as usize {
        let mut out = Vec::with_capacity(VarInt::new(0).encoded_len() + payload.len());
        VarInt::new(0).write_to(&mut out);
        out.extend_from_slice(payload);
        return Ok(out);
    }
    let compressed = compress(payload)?;
    let mut out =
        Vec::with_capacity(VarInt::new(payload.len() as i32).encoded_len() + compressed.len());
    VarInt::new(payload.len() as i32).write_to(&mut out);
    out.extend_from_slice(&compressed);
    if out.len() > MAX_FRAME_LEN {
        let mut fallback = Vec::with_capacity(VarInt::new(0).encoded_len() + payload.len());
        VarInt::new(0).write_to(&mut fallback);
        fallback.extend_from_slice(payload);
        return Ok(fallback);
    }
    Ok(out)
}

/// Decodes one frame payload from the compressed wire format.
///
/// `max_len` is the caller's per-state cap; the effective decompression cap is
/// `min(max_len, MAX_DECOMPRESSED_LEN)` and it is applied to the *declared*
/// length before the output buffer is allocated.
pub fn decode_payload(
    payload: &[u8],
    max_len: usize,
    compression: Option<i32>,
) -> Result<Vec<u8>, CompressionError> {
    let threshold = match compression {
        None => return Ok(payload.to_vec()),
        Some(threshold) => threshold,
    };
    if payload.is_empty() {
        return Err(CompressionError::MissingPrefix);
    }
    let (declared, used) = VarInt::read_from(payload)
        .map_err(|error| CompressionError::MalformedPrefix(error.to_string()))?;
    let declared = declared.value();
    if declared < 0 {
        return Err(CompressionError::NegativeLength(declared));
    }
    if declared == 0 {
        return Ok(payload[used..].to_vec());
    }
    let declared = declared as usize;
    let cap = max_len.min(MAX_DECOMPRESSED_LEN);
    if declared > cap {
        return Err(CompressionError::TooLarge { declared, max: cap });
    }
    if declared < threshold as usize {
        // Vanilla parity: a compressed frame must declare at least the
        // threshold, otherwise the sender ignored the negotiated value.
        return Err(CompressionError::BelowThreshold {
            declared,
            threshold,
        });
    }
    decompress_bounded(&payload[used..], declared, cap)
}

/// Inflates `compressed` into exactly `declared` bytes, refusing to grow.
///
/// The output buffer is allocated at its final, already-validated size; the
/// stream is then read into it and probed once, so a stream that produces more
/// than it declared is an [`CompressionError::Overlong`] rather than an
/// unbounded allocation.
pub fn decompress_bounded(
    compressed: &[u8],
    declared: usize,
    max_len: usize,
) -> Result<Vec<u8>, CompressionError> {
    if declared > max_len.min(MAX_DECOMPRESSED_LEN) {
        return Err(CompressionError::TooLarge {
            declared,
            max: max_len.min(MAX_DECOMPRESSED_LEN),
        });
    }
    let mut out = vec![0u8; declared];
    let mut decoder = ZlibDecoder::new(compressed);
    let mut filled = 0usize;
    while filled < declared {
        match decoder.read(&mut out[filled..]) {
            Ok(0) => {
                return Err(CompressionError::Short {
                    actual: filled,
                    declared,
                })
            }
            Ok(read) => filled += read,
            Err(error) if error.kind() == io::ErrorKind::UnexpectedEof => {
                return Err(CompressionError::Short {
                    actual: filled,
                    declared,
                })
            }
            Err(error) => return Err(CompressionError::Corrupt(error.to_string())),
        }
    }
    let mut probe = [0u8; 1];
    match decoder.read(&mut probe) {
        Ok(0) => Ok(out),
        Ok(_) => Err(CompressionError::Overlong { declared }),
        Err(error) if error.kind() == io::ErrorKind::UnexpectedEof => Ok(out),
        Err(error) => Err(CompressionError::Corrupt(error.to_string())),
    }
}

/// Deflates `payload` into a zlib stream.
///
/// The output is bounded by the input: deflate never expands more than a few
/// bytes per 16 KiB block, and the caller's payload is already frame-capped.
pub fn compress(payload: &[u8]) -> Result<Vec<u8>, CompressionError> {
    let mut encoder = ZlibEncoder::new(Vec::new(), FlateLevel::default());
    std::io::copy(&mut &payload[..], &mut encoder)
        .map_err(|error| CompressionError::Deflate(error.to_string()))?;
    encoder
        .finish()
        .map_err(|error| CompressionError::Deflate(error.to_string()))
}

/// Encodes the `Set Compression` payload: one `VarInt` threshold.
pub fn encode_set_compression(threshold: i32) -> Vec<u8> {
    let mut out = Vec::with_capacity(VarInt::new(threshold).encoded_len() + 1);
    VarInt::new(crate::net::state::login::SET_COMPRESSION.0).write_to(&mut out);
    VarInt::new(threshold).write_to(&mut out);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trip_above_and_below_the_threshold() {
        let payload = vec![0x42u8; 4096];
        let encoded = encode_payload(&payload, Some(256)).expect("encode");
        // Declared length is the *uncompressed* size, then a zlib stream.
        let (declared, used) = VarInt::read_from(&encoded).expect("prefix");
        assert_eq!(declared.value(), 4096);
        assert_eq!(encoded[used], 0x78, "zlib header byte");
        assert_eq!(
            decode_payload(&encoded, 8192, Some(256)).expect("decode"),
            payload
        );

        // 32 bytes is below a 256-byte threshold: `0` prefix, raw payload.
        let small = vec![0x24u8; 32];
        let encoded = encode_payload(&small, Some(256)).expect("encode");
        assert_eq!(encoded[0], 0x00);
        assert_eq!(&encoded[1..], &small[..]);
        assert_eq!(
            decode_payload(&encoded, 8192, Some(256)).expect("decode"),
            small
        );
    }

    #[test]
    fn a_declared_length_above_the_cap_is_rejected_before_allocating() {
        // `VarInt(i32::MAX) || data`: the cap check must fire without touching
        // the 2 GiB the prefix claims.
        let mut bomb = Vec::new();
        VarInt::new(i32::MAX).write_to(&mut bomb);
        bomb.extend_from_slice(&[0x78, 0x9c, 0x03, 0x00]);
        assert_eq!(
            decode_payload(&bomb, 32 * 1024, Some(256)),
            Err(CompressionError::TooLarge {
                declared: i32::MAX as usize,
                max: 32 * 1024
            })
        );
    }

    #[test]
    fn a_stream_that_inflates_past_its_declaration_is_rejected() {
        // 64 KiB of zeros compresses to well under a kilobyte but declares 128.
        let expanded = compress(&vec![0u8; 64 * 1024]).expect("compress");
        assert!(expanded.len() < 1024, "bomb is small on the wire");
        let mut frame = Vec::new();
        VarInt::new(128).write_to(&mut frame);
        frame.extend_from_slice(&expanded);
        assert_eq!(
            decode_payload(&frame, 4096, Some(64)),
            Err(CompressionError::Overlong { declared: 128 })
        );
    }

    #[test]
    fn short_corrupt_and_below_threshold_streams_are_errors() {
        let mut short = Vec::new();
        VarInt::new(512).write_to(&mut short);
        short.extend_from_slice(&compress(b"only a few bytes").expect("compress"));
        match decode_payload(&short, 4096, Some(16)) {
            Err(CompressionError::Short { actual, declared }) => {
                assert_eq!(declared, 512);
                assert_eq!(actual, "only a few bytes".len());
            }
            other => panic!("expected Short, got {other:?}"),
        }

        let mut corrupt = Vec::new();
        VarInt::new(64).write_to(&mut corrupt);
        corrupt.extend_from_slice(&[0xff; 32]);
        assert!(matches!(
            decode_payload(&corrupt, 4096, Some(16)),
            Err(CompressionError::Corrupt(_))
        ));

        let mut below = Vec::new();
        VarInt::new(4).write_to(&mut below);
        below.extend_from_slice(&compress(b"abcd").expect("compress"));
        assert_eq!(
            decode_payload(&below, 4096, Some(256)),
            Err(CompressionError::BelowThreshold {
                declared: 4,
                threshold: 256
            })
        );
    }
}
