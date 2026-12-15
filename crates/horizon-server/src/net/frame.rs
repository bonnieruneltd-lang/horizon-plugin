//! Server-owned packet framing (ADR-0001 §5).
//!
//! A frame is a `VarInt` length prefix followed by the payload. Two limits are
//! enforced **before any allocation**:
//!
//! - the length prefix uses the 3-byte (21-bit) form protocol 763 writes;
//! - the payload length is capped by [`MAX_FRAME_LEN`] and by the caller's
//!   per-state cap, whichever is smaller.
//!
//! Compressed frames (after `Set Compression`) keep the same length prefix and
//! add an inner `VarInt(uncompressed_length)`; [`crate::net::compression`]
//! enforces that inner cap before allocating the output buffer.
//!
//! A malformed frame closes the connection with an error; it never panics and
//! never grows a buffer past the cap.

use crate::net::compression::{self, CompressionError};
use horizon_core::wire::{VarInt, WireError};
use std::io;
use thiserror::Error;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;

/// Largest accepted/emitted payload: the 21-bit length field (2^21 - 1).
pub const MAX_FRAME_LEN: usize = 2_097_151;
/// Protocol 763 writes the frame length as at most three bytes.
pub const MAX_LENGTH_PREFIX_BYTES: usize = 3;

/// A framing failure. Every variant is reachable from untrusted bytes.
#[derive(Debug, Error)]
pub enum FrameError {
    #[error("frame length prefix is longer than 3 bytes")]
    LengthPrefixTooLong,
    #[error("negative frame length {0}")]
    NegativeLength(i32),
    #[error("frame length {length} exceeds the {max}-byte cap")]
    TooLarge { length: usize, max: usize },
    #[error("connection closed while reading a frame")]
    Truncated,
    #[error("wire error: {0}")]
    Wire(#[from] WireError),
    #[error(transparent)]
    Compression(#[from] CompressionError),
    #[error("frame io error: {0}")]
    Io(#[from] io::Error),
}

/// Encodes `payload` with its length prefix, refusing an oversized frame before
/// allocating the output buffer.
pub fn encode_frame(payload: &[u8]) -> Result<Vec<u8>, FrameError> {
    if payload.len() > MAX_FRAME_LEN {
        return Err(FrameError::TooLarge {
            length: payload.len(),
            max: MAX_FRAME_LEN,
        });
    }
    let prefix = VarInt::new(payload.len() as i32);
    let mut out = Vec::with_capacity(prefix.encoded_len() + payload.len());
    prefix.write_to(&mut out);
    out.extend_from_slice(payload);
    Ok(out)
}

/// Decodes a length prefix from the start of `input`, returning the payload
/// length and the prefix width. Reads at most [`MAX_LENGTH_PREFIX_BYTES`].
pub fn decode_length_prefix(input: &[u8]) -> Result<(usize, usize), FrameError> {
    let window = &input[..input.len().min(MAX_LENGTH_PREFIX_BYTES)];
    let (length, consumed) = VarInt::read_from(window).map_err(|error| match error {
        // Three continuation bytes: the peer used more than the 21-bit form.
        WireError::Truncated { .. } if input.len() >= MAX_LENGTH_PREFIX_BYTES => {
            FrameError::LengthPrefixTooLong
        }
        other => FrameError::Wire(other),
    })?;
    let length = length.value();
    if length < 0 {
        return Err(FrameError::NegativeLength(length));
    }
    let length = length as usize;
    if length > MAX_FRAME_LEN {
        return Err(FrameError::TooLarge {
            length,
            max: MAX_FRAME_LEN,
        });
    }
    Ok((length, consumed))
}

/// Reads one frame, enforcing `max_len` (and the hard cap) before allocating.
pub async fn read_frame(stream: &mut TcpStream, max_len: usize) -> Result<Vec<u8>, FrameError> {
    read_frame_compressed(stream, max_len, None).await
}

/// Reads one frame in either wire format.
///
/// `compression = None` is the pre-`Set Compression` wire (I0). `Some(threshold)`
/// is the post-`Set Compression` wire: the frame payload carries a
/// `VarInt(uncompressed_length)` plus either the raw packet (`0`) or a zlib
/// stream. [`crate::net::compression`] enforces the decompressed-size cap
/// before it allocates, so a compression bomb costs at most `max_len` bytes.
pub async fn read_frame_compressed(
    stream: &mut TcpStream,
    max_len: usize,
    compression: Option<i32>,
) -> Result<Vec<u8>, FrameError> {
    let cap = max_len.min(MAX_FRAME_LEN);
    let mut prefix = [0u8; MAX_LENGTH_PREFIX_BYTES];
    let mut filled = 0usize;
    loop {
        let mut byte = [0u8; 1];
        stream.read_exact(&mut byte).await.map_err(map_eof)?;
        prefix[filled] = byte[0];
        filled += 1;
        if byte[0] & 0x80 == 0 {
            break;
        }
        if filled == MAX_LENGTH_PREFIX_BYTES {
            return Err(FrameError::LengthPrefixTooLong);
        }
    }
    let (length, _) = decode_length_prefix(&prefix[..filled])?;
    if length > cap {
        return Err(FrameError::TooLarge { length, max: cap });
    }
    let mut payload = vec![0u8; length];
    stream.read_exact(&mut payload).await.map_err(map_eof)?;
    Ok(compression::decode_payload(&payload, cap, compression)?)
}

/// Writes one frame in either wire format and flushes it.
///
/// The uncompressed form is what I0 wrote byte for byte; the compressed form is
/// `VarInt(uncompressed_length) || zlib`, or `VarInt(0) || packet` when the
/// packet is below the negotiated threshold.
pub async fn write_frame_compressed(
    stream: &mut TcpStream,
    payload: &[u8],
    compression: Option<i32>,
) -> Result<(), FrameError> {
    let encoded = compression::encode_payload(payload, compression)?;
    let framed = encode_frame(&encoded)?;
    stream.write_all(&framed).await?;
    stream.flush().await?;
    Ok(())
}

/// Writes one frame (length prefix + payload) and flushes it.
pub async fn write_frame(stream: &mut TcpStream, payload: &[u8]) -> Result<(), FrameError> {
    write_frame_compressed(stream, payload, None).await
}

fn map_eof(error: io::Error) -> FrameError {
    if error.kind() == io::ErrorKind::UnexpectedEof {
        FrameError::Truncated
    } else {
        FrameError::Io(error)
    }
}
