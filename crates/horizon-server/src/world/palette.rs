//! Paletted-container codec for protocol 763.
//!
//! The same format carries block states (4096 entries per section) and biomes
//! (64 entries per section), so the codec is parameterised by
//! [`ContainerLimits`] and validated against them:
//!
//! ```text
//! bits == 0            single value: VarInt(value), data array length 0
//! bits 4..=8 (block)   indirect:  VarInt(len), len x VarInt, VarInt(longs), longs
//! bits 1..=3 (biome)   indirect, same layout
//! bits 9..=15 (block)  direct:    VarInt(longs), longs (no palette on the wire)
//! bits 4..=6 (biome)   direct, same layout
//! ```
//!
//! Values are packed **without crossing a long boundary**: `64 / bits` entries
//! per long, value `i` at bit offset `(i % entries_per_long) * bits`, low bits
//! first. Vanilla's integer storage does the same, so a section with
//! `bits = 5` pays one unused bit in every long.
//!
//! Palettes are emitted in **first-seen order** (a hash map only accelerates the
//! lookup), so the encoder is deterministic: the same section always produces
//! the same bytes.

use super::reader::Reader;
use super::WorldError;
use horizon_core::wire::VarInt;
use std::collections::HashMap;

/// Container limits for the 4096-entry block-state container of a section.
pub const BLOCK_STATES: ContainerLimits = ContainerLimits {
    name: "block states",
    entries: 4096,
    min_indirect_bits: 4,
    max_indirect_bits: 8,
    max_bits: 15,
};

/// Container limits for the 64-entry biome container of a section.
pub const BIOMES: ContainerLimits = ContainerLimits {
    name: "biomes",
    entries: 64,
    min_indirect_bits: 1,
    max_indirect_bits: 3,
    max_bits: 6,
};

/// What a container is allowed to contain, and how wide its entries may be.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ContainerLimits {
    /// Container name used in every error message.
    pub name: &'static str,
    /// Fixed number of entries (`4096` for blocks, `64` for biomes).
    pub entries: usize,
    /// Narrowest legal indirect width (`4` for blocks, `1` for biomes).
    pub min_indirect_bits: u8,
    /// Widest legal indirect width; one more than this means "direct".
    pub max_indirect_bits: u8,
    /// Widest legal direct width.
    pub max_bits: u8,
}

impl ContainerLimits {
    /// True when `bits` selects an indirect palette.
    pub const fn is_indirect(&self, bits: u8) -> bool {
        bits >= self.min_indirect_bits && bits <= self.max_indirect_bits
    }

    /// True when `bits` selects the direct (global) form.
    pub const fn is_direct(&self, bits: u8) -> bool {
        bits > self.max_indirect_bits && bits <= self.max_bits
    }
}

/// How [`encode`] should choose the wire form.
///
/// [`PalettePolicy::Auto`] picks the smallest legal form: single value when every
/// entry is equal, an indirect palette whenever it fits, direct otherwise. Client
/// stream callers spell this policy at their call site.
///
/// The explicit variants exist because a *golden byte test* has to pin a form
/// the automatic rule would never choose (Horizon's registry has fewer than 257
/// states, so `Auto` can never pick a direct block-state container), and because
/// an explicit width is sometimes the honest description of an already-encoded
/// section. They are still validated: a width outside the container's range, a
/// palette that does not fit, or a value wider than the declared bits is
/// refused.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PalettePolicy {
    /// Smallest legal encoding of the values actually present.
    Auto,
    /// Force the indirect form at exactly `bits` (validated against the limits).
    Indirect {
        /// Bits per entry, inside `min_indirect_bits..=max_indirect_bits`.
        bits: u8,
    },
    /// Force the direct form at exactly `bits` (validated against the limits).
    Direct {
        /// Bits per entry, inside `max_indirect_bits + 1..=max_bits`.
        bits: u8,
    },
}

/// `ceil(log2(value))`, with `0` for `value <= 1`.
pub const fn ceil_log2(value: u32) -> u8 {
    let mut bits = 0u8;
    let mut remaining = value.saturating_sub(1);
    while remaining > 0 {
        remaining >>= 1;
        bits += 1;
    }
    bits
}

/// Entries that share one `i64` at `bits` per entry. `bits` must be 1..=64.
pub const fn entries_per_long(bits: u8) -> usize {
    64 / bits as usize
}

/// Number of longs a container of `entries` values occupies at `bits`.
pub const fn long_count(entries: usize, bits: u8) -> usize {
    let per_long = entries_per_long(bits);
    entries.div_ceil(per_long)
}

/// Encodes `values` as a paletted container, appending the wire bytes to `out`.
pub fn encode(
    values: &[u32],
    limits: ContainerLimits,
    policy: PalettePolicy,
    out: &mut Vec<u8>,
) -> Result<(), WorldError> {
    if values.len() != limits.entries {
        return Err(WorldError::EntryCount {
            container: limits.name,
            expected: limits.entries,
            actual: values.len(),
        });
    }
    match policy {
        PalettePolicy::Auto => encode_auto(values, limits, out),
        PalettePolicy::Indirect { bits } => {
            if !limits.is_indirect(bits) {
                return Err(WorldError::BitsPerEntry {
                    container: limits.name,
                    bits,
                    min_indirect: limits.min_indirect_bits,
                    max_bits: limits.max_bits,
                });
            }
            let (palette, index) = palette_of(values);
            write_indirect(values, &palette, &index, bits, limits, out)
        }
        PalettePolicy::Direct { bits } => {
            if !limits.is_direct(bits) {
                return Err(WorldError::BitsPerEntry {
                    container: limits.name,
                    bits,
                    min_indirect: limits.min_indirect_bits,
                    max_bits: limits.max_bits,
                });
            }
            write_direct(values, bits, limits, out)
        }
    }
}

/// Decodes one paletted container from the front of `bytes`, returning the
/// values and the number of bytes consumed.
pub fn decode_from(bytes: &[u8], limits: ContainerLimits) -> Result<(Vec<u32>, usize), WorldError> {
    let mut reader = Reader::new(bytes);
    let values = decode(&mut reader, limits)?;
    Ok((values, reader.position()))
}

fn encode_auto(
    values: &[u32],
    limits: ContainerLimits,
    out: &mut Vec<u8>,
) -> Result<(), WorldError> {
    let (palette, index) = palette_of(values);
    if palette.len() == 1 {
        let value = palette[0];
        if value > i32::MAX as u32 {
            return Err(WorldError::ValueTooLarge { value });
        }
        out.push(0);
        VarInt::new(value as i32).write_to(out);
        VarInt::new(0).write_to(out);
        return Ok(());
    }
    if palette.len() <= (1usize << limits.max_indirect_bits) {
        let bits = ceil_log2(palette.len() as u32).max(limits.min_indirect_bits);
        return write_indirect(values, &palette, &index, bits, limits, out);
    }
    let widest = values.iter().copied().max().unwrap_or(0);
    let bits = ceil_log2(widest.saturating_add(1)).max(limits.max_indirect_bits + 1);
    write_direct(values, bits, limits, out)
}

fn write_indirect(
    values: &[u32],
    palette: &[u32],
    index: &HashMap<u32, u32>,
    bits: u8,
    limits: ContainerLimits,
    out: &mut Vec<u8>,
) -> Result<(), WorldError> {
    if palette.is_empty() {
        return Err(WorldError::EmptyPalette {
            container: limits.name,
        });
    }
    if palette.len() > (1usize << bits) || palette.len() > limits.entries {
        return Err(WorldError::PaletteTooLong {
            container: limits.name,
            len: palette.len(),
            bits,
        });
    }
    out.push(bits);
    VarInt::new(palette.len() as i32).write_to(out);
    for entry in palette {
        if *entry > i32::MAX as u32 {
            return Err(WorldError::ValueTooLarge { value: *entry });
        }
        VarInt::new(*entry as i32).write_to(out);
    }
    let packed = pack_mapped(values, Some(index), bits);
    VarInt::new(packed.len() as i32).write_to(out);
    write_longs(&packed, out);
    Ok(())
}

fn write_direct(
    values: &[u32],
    bits: u8,
    limits: ContainerLimits,
    out: &mut Vec<u8>,
) -> Result<(), WorldError> {
    if bits > limits.max_bits {
        return Err(WorldError::ValueTooWide {
            value: values.iter().copied().max().unwrap_or(0),
            bits,
        });
    }
    let ceiling = 1u64 << bits;
    if let Some(value) = values
        .iter()
        .copied()
        .find(|value| u64::from(*value) >= ceiling)
    {
        return Err(WorldError::ValueTooWide { value, bits });
    }
    out.push(bits);
    let packed = pack_mapped(values, None, bits);
    VarInt::new(packed.len() as i32).write_to(out);
    write_longs(&packed, out);
    Ok(())
}

/// Packs values into longs without crossing a long boundary (direct values, no
/// palette translation). Shared with the heightmap arrays, which use the same
/// storage mechanism.
pub(crate) fn pack(values: &[u32], bits: u8) -> Vec<i64> {
    pack_mapped(values, None, bits)
}

fn palette_of(values: &[u32]) -> (Vec<u32>, HashMap<u32, u32>) {
    let mut palette = Vec::new();
    let mut index = HashMap::new();
    for value in values {
        if !index.contains_key(value) {
            index.insert(*value, palette.len() as u32);
            palette.push(*value);
        }
    }
    (palette, index)
}

/// Packs values into longs without crossing a long boundary. With a `map` each
/// value is first translated into its palette index.
fn pack_mapped(values: &[u32], map: Option<&HashMap<u32, u32>>, bits: u8) -> Vec<i64> {
    let per_long = entries_per_long(bits);
    let mut longs = vec![0i64; values.len().div_ceil(per_long)];
    for (position, value) in values.iter().enumerate() {
        let raw = match map {
            Some(map) => map.get(value).copied().unwrap_or_default(),
            None => *value,
        };
        let offset = (position % per_long) * bits as usize;
        longs[position / per_long] |= i64::from(raw) << offset;
    }
    longs
}

fn write_longs(longs: &[i64], out: &mut Vec<u8>) {
    out.reserve(longs.len() * 8);
    for long in longs {
        out.extend_from_slice(&long.to_be_bytes());
    }
}

pub(crate) fn decode(
    reader: &mut Reader<'_>,
    limits: ContainerLimits,
) -> Result<Vec<u32>, WorldError> {
    let bits = reader.u8()?;
    if bits == 0 {
        let value = reader.var_int()?;
        if value < 0 {
            return Err(WorldError::NegativePaletteEntry {
                container: limits.name,
                value,
            });
        }
        let longs = reader.var_int()?;
        if longs < 0 {
            return Err(WorldError::NegativeLength {
                field: "single-value data length",
                value: longs,
            });
        }
        if longs != 0 {
            return Err(WorldError::SingleValueData {
                container: limits.name,
                longs: longs as usize,
            });
        }
        return Ok(vec![value as u32; limits.entries]);
    }
    if limits.is_indirect(bits) {
        let len = reader.var_int()?;
        if len < 0 {
            return Err(WorldError::NegativeLength {
                field: "palette length",
                value: len,
            });
        }
        if len == 0 {
            return Err(WorldError::EmptyPalette {
                container: limits.name,
            });
        }
        let len = len as usize;
        if len > limits.entries || len > (1usize << bits) {
            return Err(WorldError::PaletteTooLong {
                container: limits.name,
                len,
                bits,
            });
        }
        let mut palette = Vec::with_capacity(len);
        for _ in 0..len {
            let entry = reader.var_int()?;
            if entry < 0 {
                return Err(WorldError::NegativePaletteEntry {
                    container: limits.name,
                    value: entry,
                });
            }
            palette.push(entry as u32);
        }
        let packed = read_longs(reader, limits, bits)?;
        let mut values = Vec::with_capacity(limits.entries);
        for index in unpack(&packed, bits, limits.entries) {
            let value = palette
                .get(index as usize)
                .ok_or(WorldError::PaletteIndex {
                    container: limits.name,
                    index,
                    len,
                })?;
            values.push(*value);
        }
        return Ok(values);
    }
    if limits.is_direct(bits) {
        let packed = read_longs(reader, limits, bits)?;
        return Ok(unpack(&packed, bits, limits.entries));
    }
    Err(WorldError::BitsPerEntry {
        container: limits.name,
        bits,
        min_indirect: limits.min_indirect_bits,
        max_bits: limits.max_bits,
    })
}

fn read_longs(
    reader: &mut Reader<'_>,
    limits: ContainerLimits,
    bits: u8,
) -> Result<Vec<i64>, WorldError> {
    let expected = long_count(limits.entries, bits);
    let declared = reader.var_int()?;
    if declared < 0 {
        return Err(WorldError::NegativeLength {
            field: "data array length",
            value: declared,
        });
    }
    if declared as usize != expected {
        return Err(WorldError::DataLength {
            container: limits.name,
            expected,
            actual: declared as usize,
        });
    }
    let mut longs = Vec::with_capacity(expected);
    for _ in 0..expected {
        longs.push(reader.i64()?);
    }
    Ok(longs)
}

/// Unpacks `entries` values from `longs`, low bits first, never crossing a long.
pub(crate) fn unpack(longs: &[i64], bits: u8, entries: usize) -> Vec<u32> {
    let per_long = entries_per_long(bits);
    let mask = if bits >= 32 {
        u64::from(u32::MAX)
    } else {
        (1u64 << bits) - 1
    };
    (0..entries)
        .map(|position| {
            let long = longs.get(position / per_long).copied().unwrap_or(0) as u64;
            let offset = (position % per_long) * bits as usize;
            ((long >> offset) & mask) as u32
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A deterministic spread over the whole `bits`-wide range, so a packer that
    /// crossed a long boundary or dropped a bit would mismatch immediately.
    fn pattern(bits: u8, entries: usize) -> Vec<u32> {
        let ceiling = 1u32 << bits;
        (0..entries)
            .map(|index| (index as u32 * 7 + 3) % ceiling)
            .collect()
    }

    #[test]
    fn ceil_log2_is_the_smallest_width() {
        let table: &[(u32, u8)] = &[
            (0, 0),
            (1, 0),
            (2, 1),
            (3, 2),
            (4, 2),
            (5, 3),
            (8, 3),
            (9, 4),
            (16, 4),
            (17, 5),
            (256, 8),
            (257, 9),
            (4096, 12),
            (32_768, 15),
        ];
        for (value, expected) in table {
            assert_eq!(ceil_log2(*value), *expected, "ceil_log2({value})");
            let width = 1u64 << expected;
            assert!(*value as u64 <= width, "{value} fits {expected} bits");
            if *expected > 0 {
                assert!(
                    *value as u64 > width / 2,
                    "{expected} is the *smallest* width for {value}"
                );
            }
        }
    }

    #[test]
    fn long_counts_match_the_documented_storage() {
        assert_eq!(entries_per_long(4), 16);
        assert_eq!(entries_per_long(5), 12);
        assert_eq!(entries_per_long(8), 8);
        assert_eq!(entries_per_long(9), 7);
        assert_eq!(entries_per_long(15), 4);
        assert_eq!(long_count(4096, 4), 256);
        assert_eq!(long_count(4096, 5), 342);
        assert_eq!(long_count(4096, 9), 586);
        assert_eq!(long_count(4096, 15), 1024);
        assert_eq!(long_count(64, 6), 7);
    }

    #[test]
    fn every_width_round_trips_without_crossing_a_long() {
        for bits in 1..=6u8 {
            let values = pattern(bits, 64);
            let policy = if bits <= BIOMES.max_indirect_bits {
                PalettePolicy::Indirect { bits }
            } else {
                PalettePolicy::Direct { bits }
            };
            let mut bytes = Vec::new();
            encode(&values, BIOMES, policy, &mut bytes)
                .unwrap_or_else(|error| panic!("biomes bits {bits}: {error}"));
            let (decoded, used) = decode_from(&bytes, BIOMES)
                .unwrap_or_else(|error| panic!("biomes bits {bits}: {error}"));
            assert_eq!(used, bytes.len(), "biomes bits {bits} consumed everything");
            assert_eq!(decoded, values, "biomes bits {bits} round trip");
        }
        for bits in 4..=15u8 {
            let values = pattern(bits, 4096);
            let policy = if bits <= BLOCK_STATES.max_indirect_bits {
                PalettePolicy::Indirect { bits }
            } else {
                PalettePolicy::Direct { bits }
            };
            let mut bytes = Vec::new();
            encode(&values, BLOCK_STATES, policy, &mut bytes)
                .unwrap_or_else(|error| panic!("blocks bits {bits}: {error}"));
            let (decoded, _) = decode_from(&bytes, BLOCK_STATES)
                .unwrap_or_else(|error| panic!("blocks bits {bits}: {error}"));
            assert_eq!(decoded, values, "blocks bits {bits} round trip");
        }
    }

    #[test]
    fn a_value_at_the_long_boundary_starts_a_fresh_long() {
        // bits = 5 shares 12 values per long, so value 12 is the first entry of
        // the second long and value 11 must occupy the *last* five bits of the
        // first one. A packer that straddled the boundary would leak part of
        // value 12 into long 0.
        let mut values = vec![0u32; 64];
        values[11] = 31;
        values[12] = 1;
        let mut bytes = Vec::new();
        encode(
            &values,
            BIOMES,
            PalettePolicy::Direct { bits: 5 },
            &mut bytes,
        )
        .expect("encode");
        assert_eq!(bytes[0], 5, "bits per entry");
        assert_eq!(bytes[1], long_count(64, 5) as u8, "long count VarInt");
        let first = i64::from_be_bytes(bytes[2..10].try_into().expect("8 bytes"));
        let second = i64::from_be_bytes(bytes[10..18].try_into().expect("8 bytes"));
        assert_eq!(first, 31i64 << 55, "value 11 is the top 5 bits of long 0");
        assert_eq!(second, 1, "value 12 starts long 1 at bit 0");
    }

    #[test]
    fn auto_picks_single_indirect_and_direct() {
        let mut bytes = Vec::new();
        encode(&[7u32; 4096], BLOCK_STATES, PalettePolicy::Auto, &mut bytes).expect("single");
        assert_eq!(bytes, vec![0, 7, 0], "single value: 0 bits, value, no data");

        let mut values = vec![0u32; 4096];
        values[5] = 9;
        let mut bytes = Vec::new();
        encode(&values, BLOCK_STATES, PalettePolicy::Auto, &mut bytes).expect("indirect");
        assert_eq!(bytes[0], 4, "two palette entries need the 4-bit minimum");
        assert_eq!(&bytes[1..4], &[2, 0, 9], "palette: air first, then id 9");

        let mut values = vec![0u32; 4096];
        for (index, value) in values.iter_mut().enumerate() {
            *value = (index % 300) as u32;
        }
        let mut bytes = Vec::new();
        encode(&values, BLOCK_STATES, PalettePolicy::Auto, &mut bytes).expect("direct");
        assert_eq!(
            bytes[0], 9,
            "300 distinct states overflow 8 bits, so 9-bit direct"
        );
        let (decoded, _) = decode_from(&bytes, BLOCK_STATES).expect("decode");
        assert_eq!(decoded, values);
    }

    #[test]
    fn hostile_containers_are_refused() {
        let refused = |bytes: &[u8]| decode_from(bytes, BLOCK_STATES).unwrap_err();
        assert!(matches!(
            refused(&[3, 1, 0, 0]),
            WorldError::BitsPerEntry { bits: 3, .. }
        ));
        assert!(matches!(
            refused(&[16, 0]),
            WorldError::BitsPerEntry { bits: 16, .. }
        ));
        assert!(matches!(refused(&[4, 0]), WorldError::EmptyPalette { .. }));
        assert!(matches!(
            refused(&[4, 17]),
            WorldError::PaletteTooLong { len: 17, .. }
        ));
        assert!(matches!(
            refused(&[0, 0, 1]),
            WorldError::SingleValueData { longs: 1, .. }
        ));
        assert!(matches!(
            refused(&[0, 0xff, 0xff, 0xff, 0xff, 0x0f, 0]),
            WorldError::NegativePaletteEntry {
                container: "block states",
                value: -1
            }
        ));

        // A data array one long short of what four bits per entry needs.
        let mut bytes = vec![4u8, 2, 0, 1, 0xff, 0x01];
        bytes.resize(bytes.len() + 8, 0);
        assert!(matches!(
            decode_from(&bytes, BLOCK_STATES),
            Err(WorldError::DataLength {
                expected: 256,
                actual: 255,
                ..
            })
        ));

        // A one-entry palette with index 1 in the data array.
        let mut bytes = vec![4u8, 1, 0, 0x80, 0x02];
        let mut longs = vec![0u8; 2048];
        longs[7] = 1;
        bytes.extend_from_slice(&longs);
        assert!(matches!(
            decode_from(&bytes, BLOCK_STATES),
            Err(WorldError::PaletteIndex {
                index: 1,
                len: 1,
                ..
            })
        ));

        // Truncation anywhere in the header is an error, not a panic.
        for length in 0..5 {
            assert!(decode_from(&vec![4u8, 1, 0, 0x80, 0x02][..length], BLOCK_STATES).is_err());
        }
    }

    #[test]
    fn writer_refuses_what_the_reader_refuses() {
        let mut out = Vec::new();
        assert!(matches!(
            encode(&[0u32; 4095], BLOCK_STATES, PalettePolicy::Auto, &mut out),
            Err(WorldError::EntryCount { .. })
        ));
        assert!(matches!(
            encode(
                &[0u32; 4096],
                BLOCK_STATES,
                PalettePolicy::Direct { bits: 8 },
                &mut out
            ),
            Err(WorldError::BitsPerEntry { bits: 8, .. })
        ));
        assert!(matches!(
            encode(
                &[0u32; 4096],
                BLOCK_STATES,
                PalettePolicy::Indirect { bits: 3 },
                &mut out
            ),
            Err(WorldError::BitsPerEntry { bits: 3, .. })
        ));
        let mut values = vec![0u32; 4096];
        values[0] = 512;
        assert!(matches!(
            encode(
                &values,
                BLOCK_STATES,
                PalettePolicy::Direct { bits: 9 },
                &mut out
            ),
            Err(WorldError::ValueTooWide {
                value: 512,
                bits: 9
            })
        ));
    }
}
