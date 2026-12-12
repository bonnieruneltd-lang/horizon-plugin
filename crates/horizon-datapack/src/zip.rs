//! Minimal ZIP reader supporting STORE and DEFLATE entries, sufficient for
//! 1.20.1 datapack zips. Bounded by explicit size limits.

use flate2::read::DeflateDecoder;
use std::collections::BTreeMap;
use std::io::Read;
use std::path::Path;
use thiserror::Error;

const MAX_ENTRY: usize = 64 * 1024 * 1024;
const MAX_TOTAL: usize = 256 * 1024 * 1024;

#[derive(Debug, Error)]
pub enum ZipError {
    #[error("zip i/o error: {0}")]
    Io(#[from] std::io::Error),
    #[error("zip format error: {0}")]
    Format(String),
    #[error("zip entry too large")]
    TooLarge,
}

pub fn read_zip(path: &Path) -> Result<BTreeMap<String, Vec<u8>>, ZipError> {
    let bytes = std::fs::read(path)?;
    read_zip_bytes(&bytes)
}

pub fn read_zip_bytes(bytes: &[u8]) -> Result<BTreeMap<String, Vec<u8>>, ZipError> {
    let eocd = find_eocd(bytes)
        .ok_or_else(|| ZipError::Format("end-of-central-directory missing".into()))?;
    let count = read_u16(bytes, eocd + 10)? as usize;
    let central_offset = read_u32(bytes, eocd + 16)? as usize;
    let mut entries = BTreeMap::new();
    let mut total = 0usize;
    let mut cursor = central_offset;
    for _ in 0..count {
        if read_u32(bytes, cursor)? != 0x0201_4b50 {
            return Err(ZipError::Format("bad central directory signature".into()));
        }
        let method = read_u16(bytes, cursor + 10)?;
        let crc = read_u32(bytes, cursor + 16)?;
        let compressed = read_u32(bytes, cursor + 20)? as usize;
        let uncompressed = read_u32(bytes, cursor + 24)? as usize;
        let name_len = read_u16(bytes, cursor + 28)? as usize;
        let extra_len = read_u16(bytes, cursor + 30)? as usize;
        let comment_len = read_u16(bytes, cursor + 32)? as usize;
        let local_offset = read_u32(bytes, cursor + 42)? as usize;
        if uncompressed > MAX_ENTRY || total.saturating_add(uncompressed) > MAX_TOTAL {
            return Err(ZipError::TooLarge);
        }
        let name = std::str::from_utf8(
            bytes
                .get(cursor + 46..cursor + 46 + name_len)
                .ok_or_else(|| ZipError::Format("truncated name".into()))?,
        )
        .map_err(|_| ZipError::Format("non-utf8 name".into()))?
        .to_string();

        if read_u32(bytes, local_offset)? != 0x0403_4b50 {
            return Err(ZipError::Format("bad local header".into()));
        }
        let local_name = read_u16(bytes, local_offset + 26)? as usize;
        let local_extra = read_u16(bytes, local_offset + 28)? as usize;
        let data_start = local_offset + 30 + local_name + local_extra;
        let compressed_data = bytes
            .get(data_start..data_start + compressed)
            .ok_or_else(|| ZipError::Format("truncated payload".into()))?;
        let data = match method {
            0 => compressed_data.to_vec(),
            8 => {
                let mut decoder = DeflateDecoder::new(compressed_data);
                let mut out = Vec::with_capacity(uncompressed);
                decoder
                    .read_to_end(&mut out)
                    .map_err(|error| ZipError::Format(format!("deflate: {error}")))?;
                out
            }
            other => {
                return Err(ZipError::Format(format!(
                    "unsupported compression method {other}"
                )))
            }
        };
        if data.len() != uncompressed || crc32(&data) != crc {
            return Err(ZipError::Format(format!("crc/size mismatch for {name}")));
        }
        total += data.len();
        entries.insert(name, data);
        cursor += 46 + name_len + extra_len + comment_len;
    }
    Ok(entries)
}

fn find_eocd(bytes: &[u8]) -> Option<usize> {
    if bytes.len() < 22 {
        return None;
    }
    let start = bytes.len().saturating_sub(22 + 65_535);
    (start..=bytes.len() - 22)
        .rev()
        .find(|&index| read_u32(bytes, index).ok() == Some(0x0605_4b50))
}

fn read_u16(bytes: &[u8], offset: usize) -> Result<u16, ZipError> {
    let slice = bytes
        .get(offset..offset + 2)
        .ok_or_else(|| ZipError::Format("truncated u16".into()))?;
    Ok(u16::from_le_bytes([slice[0], slice[1]]))
}

fn read_u32(bytes: &[u8], offset: usize) -> Result<u32, ZipError> {
    let slice = bytes
        .get(offset..offset + 4)
        .ok_or_else(|| ZipError::Format("truncated u32".into()))?;
    Ok(u32::from_le_bytes([slice[0], slice[1], slice[2], slice[3]]))
}

pub(crate) fn crc32(data: &[u8]) -> u32 {
    let mut crc = 0xFFFF_FFFFu32;
    for byte in data {
        crc ^= u32::from(*byte);
        for _ in 0..8 {
            let mask = (crc & 1).wrapping_neg();
            crc = (crc >> 1) ^ (0xEDB8_8320 & mask);
        }
    }
    !crc
}
