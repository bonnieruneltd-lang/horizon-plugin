//! An independent **zlib / DEFLATE decompressor** (RFC 1950 + RFC 1951).
//!
//! Protocol 763 compresses every clientbound frame whose payload reaches the
//! `Set Compression` threshold, so a join/stream probe that cannot inflate
//! cannot read the Join Game codec or a chunk. The probe is std-only on
//! purpose - a third-party inflater would hide a server-side framing mistake
//! behind a lenient library - so the decoder is written here from the RFCs:
//!
//! ```text
//! zlib   0x78 0x9c header (CM=8, CINFO<=7, FCHECK, no preset dictionary)
//!        DEFLATE blocks, then a big-endian Adler-32 of the output
//! block  BFINAL (1 bit), BTYPE (2 bits): 00 stored, 01 fixed, 10 dynamic
//! huffman codes are canonical, bit-reversed on the wire, packed LSB-first
//! ```
//!
//! Every allocation is bounded by the announced uncompressed size, and the
//! announced size itself is refused above [`MAX_OUTPUT`] before anything is
//! allocated - the same rule the server has to apply, checked from the client
//! side. The Adler-32 is verified, so a decompressor that produces the right
//! *length* of wrong bytes still fails.

use std::fmt;

/// Largest decompressed payload the probe will accept: the protocol-763 21-bit
/// frame maximum. A server announcing more is broken or hostile.
pub const MAX_OUTPUT: usize = 2_097_151;

/// A decompression failure. All variants are reachable from untrusted bytes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum InflateError {
    /// The input ended inside a block, code or the checksum.
    Truncated,
    /// A zlib header field is not the documented value.
    BadHeader(&'static str),
    /// A block type of 3 is reserved/illegal.
    BadBlockType(u8),
    /// A canonical Huffman code set is over-subscribed.
    OverSubscribed(&'static str),
    /// A bit pattern that no code in the set matches.
    BadCode(&'static str),
    /// A stored block whose LEN/NLEN do not complement.
    BadStoredLength { len: u16, nlen: u16 },
    /// A length symbol outside 257..=285 or a distance symbol above 29.
    BadSymbol { what: &'static str, symbol: u16 },
    /// A back-reference before the start of the output.
    BadDistance { distance: usize, produced: usize },
    /// The output would exceed the announced size or [`MAX_OUTPUT`].
    OutputOverflow { cap: usize },
    /// The number of bytes produced is not the announced size.
    SizeMismatch { expected: usize, actual: usize },
    /// The zlib Adler-32 does not match the decompressed bytes.
    Adler32 { expected: u32, actual: u32 },
    /// Bytes after the Adler-32.
    TrailingBytes(usize),
}

impl fmt::Display for InflateError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Truncated => write!(f, "truncated zlib stream"),
            Self::BadHeader(what) => write!(f, "bad zlib header: {what}"),
            Self::BadBlockType(kind) => write!(f, "reserved DEFLATE block type {kind}"),
            Self::OverSubscribed(what) => write!(f, "over-subscribed Huffman code set: {what}"),
            Self::BadCode(what) => write!(f, "invalid Huffman code in the {what} set"),
            Self::BadStoredLength { len, nlen } => write!(
                f,
                "stored block LEN {len:#06x} / NLEN {nlen:#06x} are not complements"
            ),
            Self::BadSymbol { what, symbol } => write!(f, "invalid {what} symbol {symbol}"),
            Self::BadDistance { distance, produced } => write!(
                f,
                "back-reference distance {distance} with only {produced} bytes produced"
            ),
            Self::OutputOverflow { cap } => {
                write!(f, "decompressed output would exceed the {cap}-byte cap")
            }
            Self::SizeMismatch { expected, actual } => {
                write!(f, "produced {actual} bytes, the frame announced {expected}")
            }
            Self::Adler32 { expected, actual } => write!(
                f,
                "Adler-32 mismatch: stream {expected:#010x}, body {actual:#010x}"
            ),
            Self::TrailingBytes(count) => write!(f, "{count} trailing bytes after the zlib stream"),
        }
    }
}

impl std::error::Error for InflateError {}

/// Adler-32 (RFC 1950 section 8): `s1 = 1 + sum(bytes)`, `s2 = sum(s1_i)`, mod 65521.
pub fn adler32(bytes: &[u8]) -> u32 {
    const MOD: u32 = 65_521;
    let mut s1: u32 = 1;
    let mut s2: u32 = 0;
    for chunk in bytes.chunks(5_552) {
        for &byte in chunk {
            s1 += u32::from(byte);
            s2 += s1;
        }
        s1 %= MOD;
        s2 %= MOD;
    }
    (s2 << 16) | s1
}

/// Inflates one complete zlib stream that must produce exactly `expected_len`
/// bytes, and nothing after its Adler-32.
pub fn zlib_decompress(input: &[u8], expected_len: usize) -> Result<Vec<u8>, InflateError> {
    if expected_len > MAX_OUTPUT {
        return Err(InflateError::OutputOverflow { cap: MAX_OUTPUT });
    }
    if input.len() < 6 {
        // Shortest possible stream: 2 header bytes, a block, 4 Adler bytes.
        return Err(InflateError::Truncated);
    }
    let cmf = input[0];
    let flg = input[1];
    if cmf & 0x0f != 8 {
        return Err(InflateError::BadHeader(
            "compression method is not 8 (DEFLATE)",
        ));
    }
    if (cmf >> 4) + 8 > 15 {
        return Err(InflateError::BadHeader("window size above 32 KiB"));
    }
    if ((u32::from(cmf) << 8) | u32::from(flg)) % 31 != 0 {
        return Err(InflateError::BadHeader(
            "FCHECK does not make the header a multiple of 31",
        ));
    }
    if flg & 0x20 != 0 {
        return Err(InflateError::BadHeader(
            "preset dictionary is not supported in play",
        ));
    }

    let mut reader = BitReader::new(&input[2..]);
    let mut out = Vec::with_capacity(expected_len.min(64 * 1024));
    inflate_blocks(&mut reader, &mut out, expected_len)?;
    reader.align();
    let checksum = reader.read_aligned(4)?;
    let expected = u32::from_be_bytes([checksum[0], checksum[1], checksum[2], checksum[3]]);
    let actual = adler32(&out);
    if expected != actual {
        return Err(InflateError::Adler32 { expected, actual });
    }
    if reader.remaining() != 0 {
        return Err(InflateError::TrailingBytes(reader.remaining()));
    }
    if out.len() != expected_len {
        return Err(InflateError::SizeMismatch {
            expected: expected_len,
            actual: out.len(),
        });
    }
    Ok(out)
}

/// LSB-first bit reader over the DEFLATE payload.
struct BitReader<'a> {
    data: &'a [u8],
    byte: usize,
    bit: u8,
}

impl<'a> BitReader<'a> {
    fn new(data: &'a [u8]) -> Self {
        Self {
            data,
            byte: 0,
            bit: 0,
        }
    }

    fn remaining(&self) -> usize {
        self.data.len().saturating_sub(self.byte)
    }

    /// Reads `count` bits (at most 16) LSB-first into the low bits of a `u32`.
    fn bits(&mut self, count: u8) -> Result<u32, InflateError> {
        let mut value = 0u32;
        for index in 0..count {
            if self.byte >= self.data.len() {
                return Err(InflateError::Truncated);
            }
            let bit = (self.data[self.byte] >> self.bit) & 1;
            value |= u32::from(bit) << index;
            self.bit += 1;
            if self.bit == 8 {
                self.bit = 0;
                self.byte += 1;
            }
        }
        Ok(value)
    }

    fn align(&mut self) {
        if self.bit != 0 {
            self.bit = 0;
            self.byte += 1;
        }
    }

    /// Reads whole bytes; only legal on a byte boundary.
    fn read_aligned(&mut self, count: usize) -> Result<&'a [u8], InflateError> {
        if self.bit != 0 {
            return Err(InflateError::Truncated);
        }
        if self.remaining() < count {
            return Err(InflateError::Truncated);
        }
        let slice = &self.data[self.byte..self.byte + count];
        self.byte += count;
        Ok(slice)
    }
}

/// A canonical Huffman code set: `counts[len]` codes of that length, and the
/// symbols ordered by (length, code) so decoding is a linear walk.
struct Huffman {
    counts: [u16; 16],
    symbols: Vec<u16>,
}

impl Huffman {
    fn from_lengths(lengths: &[u8], what: &'static str) -> Result<Self, InflateError> {
        let mut counts = [0u16; 16];
        for &length in lengths {
            if length > 15 {
                return Err(InflateError::BadCode(what));
            }
            counts[usize::from(length)] += 1;
        }
        counts[0] = 0;
        // Over-subscription check: a canonical set of these lengths must fit
        // in the code space (left never negative).
        let mut left: i32 = 1;
        for count in counts.iter().skip(1) {
            left <<= 1;
            left -= i32::from(*count);
            if left < 0 {
                return Err(InflateError::OverSubscribed(what));
            }
        }
        let mut offsets = [0u16; 16];
        let mut total = 0u16;
        for length in 1..16 {
            offsets[length] = total;
            total += counts[length];
        }
        let mut symbols = vec![0u16; usize::from(total)];
        for (symbol, &length) in lengths.iter().enumerate() {
            if length != 0 {
                let slot = &mut offsets[usize::from(length)];
                symbols[usize::from(*slot)] = symbol as u16;
                *slot += 1;
            }
        }
        Ok(Self { counts, symbols })
    }

    fn empty() -> Self {
        Self {
            counts: [0; 16],
            symbols: Vec::new(),
        }
    }

    fn decode(&self, reader: &mut BitReader<'_>, what: &'static str) -> Result<u16, InflateError> {
        let mut code: i32 = 0;
        let mut first: i32 = 0;
        let mut index: i32 = 0;
        for length in 1..=15 {
            code |= reader.bits(1)? as i32;
            let count = i32::from(self.counts[length]);
            if code - first < count {
                return Ok(self.symbols[(index + code - first) as usize]);
            }
            index += count;
            first = (first + count) << 1;
            code <<= 1;
        }
        Err(InflateError::BadCode(what))
    }
}

/// RFC 1951 section 3.2.5 length codes 257..=285.
const LENGTH_BASE: [u16; 29] = [
    3, 4, 5, 6, 7, 8, 9, 10, 11, 13, 15, 17, 19, 23, 27, 31, 35, 43, 51, 59, 67, 83, 99, 115, 131,
    163, 195, 227, 258,
];
const LENGTH_EXTRA: [u8; 29] = [
    0, 0, 0, 0, 0, 0, 0, 0, 1, 1, 1, 1, 2, 2, 2, 2, 3, 3, 3, 3, 4, 4, 4, 4, 5, 5, 5, 5, 0,
];
/// RFC 1951 section 3.2.5 distance codes 0..=29 (30 and 31 do not exist).
const DISTANCE_BASE: [u16; 30] = [
    1, 2, 3, 4, 5, 7, 9, 13, 17, 25, 33, 49, 65, 97, 129, 193, 257, 385, 513, 769, 1025, 1537,
    2049, 3073, 4097, 6145, 8193, 12289, 16385, 24577,
];
const DISTANCE_EXTRA: [u8; 30] = [
    0, 0, 0, 0, 1, 1, 2, 2, 3, 3, 4, 4, 5, 5, 6, 6, 7, 7, 8, 8, 9, 9, 10, 10, 11, 11, 12, 12, 13,
    13,
];
/// Order the code-length code lengths are written in (RFC 1951 section 3.2.7).
const CODE_LENGTH_ORDER: [usize; 19] = [
    16, 17, 18, 0, 8, 7, 9, 6, 10, 5, 11, 4, 12, 3, 13, 2, 14, 1, 15,
];

fn inflate_blocks(
    reader: &mut BitReader<'_>,
    out: &mut Vec<u8>,
    cap: usize,
) -> Result<(), InflateError> {
    loop {
        let last = reader.bits(1)? == 1;
        let kind = reader.bits(2)? as u8;
        match kind {
            0 => inflate_stored(reader, out, cap)?,
            1 => {
                let literal = fixed_literal_codes()?;
                let distance = fixed_distance_codes()?;
                inflate_codes(reader, out, cap, &literal, &distance)?;
            }
            2 => {
                let (literal, distance) = dynamic_codes(reader)?;
                inflate_codes(reader, out, cap, &literal, &distance)?;
            }
            other => return Err(InflateError::BadBlockType(other)),
        }
        if last {
            return Ok(());
        }
    }
}

fn fixed_literal_codes() -> Result<Huffman, InflateError> {
    let mut lengths = [0u8; 288];
    lengths[0..=143].fill(8);
    lengths[144..=255].fill(9);
    lengths[256..=279].fill(7);
    lengths[280..=287].fill(8);
    Huffman::from_lengths(&lengths, "fixed literal/length")
}

fn fixed_distance_codes() -> Result<Huffman, InflateError> {
    Huffman::from_lengths(&[5u8; 32], "fixed distance")
}

fn dynamic_codes(reader: &mut BitReader<'_>) -> Result<(Huffman, Huffman), InflateError> {
    let literal_count = reader.bits(5)? as usize + 257;
    let distance_count = reader.bits(5)? as usize + 1;
    let code_length_count = reader.bits(4)? as usize + 4;
    if literal_count > 286 || distance_count > 30 {
        return Err(InflateError::BadCode("dynamic header counts"));
    }
    let mut code_lengths = [0u8; 19];
    for slot in CODE_LENGTH_ORDER.iter().take(code_length_count) {
        code_lengths[*slot] = reader.bits(3)? as u8;
    }
    let code_length_codes = Huffman::from_lengths(&code_lengths, "code-length")?;

    let mut lengths = vec![0u8; literal_count + distance_count];
    let mut index = 0usize;
    while index < lengths.len() {
        let symbol = code_length_codes.decode(reader, "code-length")?;
        match symbol {
            0..=15 => {
                lengths[index] = symbol as u8;
                index += 1;
            }
            16 => {
                if index == 0 {
                    return Err(InflateError::BadCode("repeat with no previous length"));
                }
                let previous = lengths[index - 1];
                let count = 3 + reader.bits(2)? as usize;
                fill_lengths(&mut lengths, &mut index, previous, count)?;
            }
            17 => {
                let count = 3 + reader.bits(3)? as usize;
                fill_lengths(&mut lengths, &mut index, 0, count)?;
            }
            18 => {
                let count = 11 + reader.bits(7)? as usize;
                fill_lengths(&mut lengths, &mut index, 0, count)?;
            }
            other => {
                return Err(InflateError::BadSymbol {
                    what: "code-length",
                    symbol: other,
                })
            }
        }
    }
    if lengths[256] == 0 {
        return Err(InflateError::BadCode(
            "literal set has no end-of-block code",
        ));
    }
    let literal = Huffman::from_lengths(&lengths[..literal_count], "literal/length")?;
    let distance = if lengths[literal_count..].iter().all(|length| *length == 0) {
        Huffman::empty()
    } else {
        Huffman::from_lengths(&lengths[literal_count..], "distance")?
    };
    Ok((literal, distance))
}

fn fill_lengths(
    lengths: &mut [u8],
    index: &mut usize,
    value: u8,
    count: usize,
) -> Result<(), InflateError> {
    let end = index
        .checked_add(count)
        .ok_or(InflateError::BadCode("code-length repeat length"))?;
    if end > lengths.len() {
        return Err(InflateError::BadCode("code-length repeat past the end"));
    }
    lengths[*index..end].fill(value);
    *index = end;
    Ok(())
}

fn inflate_stored(
    reader: &mut BitReader<'_>,
    out: &mut Vec<u8>,
    cap: usize,
) -> Result<(), InflateError> {
    reader.align();
    let header = reader.read_aligned(2)?;
    let length = u16::from_le_bytes([header[0], header[1]]);
    let header = reader.read_aligned(2)?;
    let complement = u16::from_le_bytes([header[0], header[1]]);
    if length != !complement {
        return Err(InflateError::BadStoredLength {
            len: length,
            nlen: complement,
        });
    }
    if out.len() + usize::from(length) > cap {
        return Err(InflateError::OutputOverflow { cap });
    }
    let body = reader.read_aligned(usize::from(length))?;
    out.extend_from_slice(body);
    Ok(())
}

fn inflate_codes(
    reader: &mut BitReader<'_>,
    out: &mut Vec<u8>,
    cap: usize,
    literal: &Huffman,
    distance: &Huffman,
) -> Result<(), InflateError> {
    loop {
        let symbol = literal.decode(reader, "literal/length")?;
        match symbol {
            0..=255 => {
                if out.len() + 1 > cap {
                    return Err(InflateError::OutputOverflow { cap });
                }
                out.push(symbol as u8);
            }
            256 => return Ok(()),
            257..=285 => {
                let slot = usize::from(symbol - 257);
                let length =
                    usize::from(LENGTH_BASE[slot]) + reader.bits(LENGTH_EXTRA[slot])? as usize;
                let distance_symbol = distance.decode(reader, "distance")?;
                if distance_symbol > 29 {
                    return Err(InflateError::BadSymbol {
                        what: "distance",
                        symbol: distance_symbol,
                    });
                }
                let slot = usize::from(distance_symbol);
                let back =
                    usize::from(DISTANCE_BASE[slot]) + reader.bits(DISTANCE_EXTRA[slot])? as usize;
                if back == 0 || back > out.len() {
                    return Err(InflateError::BadDistance {
                        distance: back,
                        produced: out.len(),
                    });
                }
                if out.len() + length > cap {
                    return Err(InflateError::OutputOverflow { cap });
                }
                let start = out.len() - back;
                for offset in 0..length {
                    let byte = out[start + offset];
                    out.push(byte);
                }
            }
            other => {
                return Err(InflateError::BadSymbol {
                    what: "literal/length",
                    symbol: other,
                })
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Fixture bytes produced once by a reference zlib (`zlib.compress`), so the
    /// decoder is checked against streams it did not write.
    fn hex(text: &str) -> Vec<u8> {
        assert_eq!(text.len() % 2, 0, "hex length");
        (0..text.len())
            .step_by(2)
            .map(|index| u8::from_str_radix(&text[index..index + 2], 16).expect("hex byte"))
            .collect()
    }

    fn dynamic_input() -> Vec<u8> {
        let words: Vec<&[u8]> = (0..300)
            .map(|index| {
                if index % 3 == 0 {
                    b"stone".as_slice()
                } else if index % 7 == 0 {
                    b"deepslate".as_slice()
                } else {
                    b"iron_ore".as_slice()
                }
            })
            .collect();
        words.join(&b' ')
    }

    fn runs_input() -> Vec<u8> {
        let mut out = vec![0xffu8; 4096];
        out.extend((0..=255u8).cycle().take(512));
        out
    }

    const RUNS_ZLIB: &str = concat!(
        "78dafbff7f148c8251300a46c1281805a360148c8251300a46c1281805c31d30303231",
        "b3b0b2b173707271f3f0f2f10b080a098b888a894b484a49cbc8cac92b282a29aba8aa",
        "a96b686a69ebe8eae91b181a199b989a995b585a59dbd8dad93b383a39bbb8bab97b78",
        "7a79fbf8faf9070406058784868547444645c7c4c6c527242625a7a4a6a567646665e",
        "7e4e6e5171416159794969557545655d7d4d6d537343635b7b4b6b577747675f7f4f6",
        "f54f983869f294a9d3a6cf98396bf69cb9f3e62f58b868f192a5cb96af58b96af59ab",
        "5ebd66fd8b869f396addbb6efd8b96bf79ebdfbf61f3878e8f091a3c78e9f3879eaf4",
        "99b3e7ce5fb878e9f295abd7aedfb879ebf69dbbf7ee3f78f8e8f193a7cf9ebf78f9",
        "eaf59bb7efde7ff8f8e9f397afdfbefff8f9ebf79fbfff46bcff01431aeff1"
    );

    #[test]
    fn stored_fixed_and_dynamic_blocks_decode_to_the_exact_bytes() {
        let stored = zlib_decompress(
            &hex("7801010f00f0ff48656c6c6f2c20686f72697a6f6e212b2a056b"),
            15,
        )
        .expect("stored block");
        assert_eq!(stored, b"Hello, horizon!");

        let fixed = zlib_decompress(&hex("78da4b4c4a4e8421001de00499"), 12).expect("fixed block");
        assert_eq!(fixed, b"abcabcabcabc");

        let empty = zlib_decompress(&hex("789c030000000001"), 0).expect("empty stream");
        assert!(empty.is_empty());

        let dynamic_bytes = hex(concat!(
            "78da2b2ec9cf4b55c82ccacf8bcf2f426214e3154f494d2d28ce492c215a039c8bd0",
            "594c96cda32e1d75e9a84b475d3aead251978eba74d4a543d8a5001788a812"
        ));
        let dynamic =
            zlib_decompress(&dynamic_bytes, dynamic_input().len()).expect("dynamic Huffman block");
        assert_eq!(dynamic, dynamic_input());

        let runs_out =
            zlib_decompress(&hex(RUNS_ZLIB), runs_input().len()).expect("length/distance codes");
        assert_eq!(
            runs_out,
            runs_input(),
            "4608 bytes across every code family"
        );
    }
}
