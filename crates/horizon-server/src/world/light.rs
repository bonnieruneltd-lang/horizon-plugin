//! Chunk light, as the protocol-763 chunk packet carries it.
//!
//! ```text
//! trust edges        Boolean
//! sky light mask     BitSet  (VarInt long count, then longs, big endian)
//! block light mask   BitSet
//! empty sky mask     BitSet
//! empty block mask   BitSet
//! sky light arrays   VarInt count, then per set bit: VarInt(2048) + 2048 bytes
//! block light arrays VarInt count, then per set bit: VarInt(2048) + 2048 bytes
//! ```
//!
//! A bit at position `i` is **light section** `i`, and there are
//! `block sections + 2` of them: index 0 is the section below `min_y`, the block
//! sections follow, and the last index is the section above the build height.
//! A section's data array is 2048 bytes of nibbles (`0x21` means light 1 at the
//! even index and 2 at the odd one) in vanilla's `(y * 16 + z) * 16 + x` order.
//!
//! Masks are written minimally: trailing all-zero longs are trimmed, so an empty
//! mask is a zero-length bitset. A section with data must not also carry the
//! corresponding empty bit — the two masks are disjoint, and a packet that sets
//! both is refused.

use super::reader::Reader;
use super::WorldError;
use horizon_core::wire::VarInt;

/// Bytes of light data per light section (4096 nibbles).
pub const LIGHT_SECTION_BYTES: usize = 2048;

/// The light of one chunk column, indexed by light section.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LightData {
    trust_edges: bool,
    sky: Vec<Option<Vec<u8>>>,
    block: Vec<Option<Vec<u8>>>,
}

impl LightData {
    /// A column with no light data at all: every light section is in the empty
    /// masks. Legal, and what a fresh column starts as.
    pub fn dark(light_sections: usize) -> Self {
        Self {
            trust_edges: false,
            sky: vec![None; light_sections],
            block: vec![None; light_sections],
        }
    }

    /// Builds light data from per-section arrays, checking the section count and
    /// the 2048-byte array length.
    pub fn new(sky: Vec<Option<Vec<u8>>>, block: Vec<Option<Vec<u8>>>) -> Result<Self, WorldError> {
        if sky.len() != block.len() {
            return Err(WorldError::LightIndex {
                index: sky.len().max(block.len()),
                count: sky.len().min(block.len()),
            });
        }
        for array in sky.iter().chain(block.iter()).flatten() {
            if array.len() != LIGHT_SECTION_BYTES {
                return Err(WorldError::LightLength {
                    expected: LIGHT_SECTION_BYTES,
                    actual: array.len(),
                });
            }
        }
        Ok(Self {
            trust_edges: false,
            sky,
            block,
        })
    }

    /// The connected-culling "trust edges" flag.
    pub const fn trust_edges(&self) -> bool {
        self.trust_edges
    }

    /// Sets the connected-culling "trust edges" flag.
    pub fn set_trust_edges(&mut self, trust: bool) {
        self.trust_edges = trust;
    }

    /// Light sections in this column.
    pub fn sections(&self) -> usize {
        self.sky.len()
    }

    /// Sky light arrays, indexed by light section.
    pub fn sky(&self) -> &[Option<Vec<u8>>] {
        &self.sky
    }

    /// Block light arrays, indexed by light section.
    pub fn block(&self) -> &[Option<Vec<u8>>] {
        &self.block
    }

    /// Sets one sky light section.
    pub fn set_sky(&mut self, index: usize, array: Option<Vec<u8>>) -> Result<(), WorldError> {
        set_array(&mut self.sky, index, array)
    }

    /// Sets one block light section.
    pub fn set_block(&mut self, index: usize, array: Option<Vec<u8>>) -> Result<(), WorldError> {
        set_array(&mut self.block, index, array)
    }

    /// A 2048-byte array with every nibble set to `level`.
    pub fn uniform(level: u8) -> Vec<u8> {
        let level = level & 0x0F;
        vec![(level << 4) | level; LIGHT_SECTION_BYTES]
    }
}

fn set_array(
    arrays: &mut [Option<Vec<u8>>],
    index: usize,
    array: Option<Vec<u8>>,
) -> Result<(), WorldError> {
    if index >= arrays.len() {
        return Err(WorldError::LightIndex {
            index,
            count: arrays.len(),
        });
    }
    if let Some(value) = &array {
        if value.len() != LIGHT_SECTION_BYTES {
            return Err(WorldError::LightLength {
                expected: LIGHT_SECTION_BYTES,
                actual: value.len(),
            });
        }
    }
    arrays[index] = array;
    Ok(())
}

fn mask_longs(arrays: &[Option<Vec<u8>>], present: bool) -> Vec<i64> {
    let mut longs = vec![0i64; arrays.len().div_ceil(64)];
    for (index, array) in arrays.iter().enumerate() {
        if array.is_some() == present {
            longs[index / 64] |= 1i64 << (index % 64);
        }
    }
    while longs.last() == Some(&0) {
        longs.pop();
    }
    longs
}

fn write_mask(arrays: &[Option<Vec<u8>>], present: bool, out: &mut Vec<u8>) {
    let longs = mask_longs(arrays, present);
    VarInt::new(longs.len() as i32).write_to(out);
    for long in longs {
        out.extend_from_slice(&long.to_be_bytes());
    }
}

fn read_mask(reader: &mut Reader<'_>, sections: usize) -> Result<Vec<bool>, WorldError> {
    let max = sections.div_ceil(64);
    let declared = reader.var_int()?;
    if declared < 0 {
        return Err(WorldError::NegativeLength {
            field: "light mask length",
            value: declared,
        });
    }
    if declared as usize > max {
        return Err(WorldError::LightMaskLength {
            declared: declared as usize,
            max,
        });
    }
    let mut longs = Vec::with_capacity(declared as usize);
    for _ in 0..declared {
        longs.push(reader.i64()? as u64);
    }
    let mut bits = vec![false; sections];
    for (index, bit) in bits.iter_mut().enumerate() {
        let long = longs.get(index / 64).copied().unwrap_or(0);
        *bit = long & (1u64 << (index % 64)) != 0;
    }
    for index in sections..(declared as usize * 64) {
        let long = longs.get(index / 64).copied().unwrap_or(0);
        if long & (1u64 << (index % 64)) != 0 {
            return Err(WorldError::LightMaskBit {
                bit: index,
                count: sections,
            });
        }
    }
    Ok(bits)
}

fn write_arrays(arrays: &[Option<Vec<u8>>], out: &mut Vec<u8>) -> Result<(), WorldError> {
    let count = arrays.iter().flatten().count();
    VarInt::new(count as i32).write_to(out);
    for array in arrays.iter().flatten() {
        if array.len() != LIGHT_SECTION_BYTES {
            return Err(WorldError::LightLength {
                expected: LIGHT_SECTION_BYTES,
                actual: array.len(),
            });
        }
        VarInt::new(LIGHT_SECTION_BYTES as i32).write_to(out);
        out.extend_from_slice(array);
    }
    Ok(())
}

fn read_arrays(
    reader: &mut Reader<'_>,
    mask: &[bool],
    container: &'static str,
) -> Result<Vec<Option<Vec<u8>>>, WorldError> {
    let expected = mask.iter().filter(|present| **present).count();
    let declared = reader.var_int()?;
    if declared < 0 {
        return Err(WorldError::NegativeLength {
            field: "light array count",
            value: declared,
        });
    }
    if declared as usize != expected {
        return Err(WorldError::DataLength {
            container,
            expected,
            actual: declared as usize,
        });
    }
    let mut arrays = Vec::with_capacity(mask.len());
    for present in mask {
        if !*present {
            arrays.push(None);
            continue;
        }
        let length = reader.var_int()?;
        if length < 0 {
            return Err(WorldError::NegativeLength {
                field: "light array length",
                value: length,
            });
        }
        if length as usize != LIGHT_SECTION_BYTES {
            return Err(WorldError::LightLength {
                expected: LIGHT_SECTION_BYTES,
                actual: length as usize,
            });
        }
        arrays.push(Some(reader.take(LIGHT_SECTION_BYTES)?.to_vec()));
    }
    Ok(arrays)
}

impl LightData {
    /// Appends the light fields of a chunk payload.
    pub(crate) fn write(&self, out: &mut Vec<u8>) -> Result<(), WorldError> {
        out.push(u8::from(self.trust_edges));
        write_mask(&self.sky, true, out);
        write_mask(&self.block, true, out);
        write_mask(&self.sky, false, out);
        write_mask(&self.block, false, out);
        write_arrays(&self.sky, out)?;
        write_arrays(&self.block, out)
    }

    /// Reads the light fields of a chunk payload for a column with
    /// `light_sections` light sections.
    pub(crate) fn read(reader: &mut Reader<'_>, light_sections: usize) -> Result<Self, WorldError> {
        let trust_edges = reader.bool()?;
        let sky = read_mask(reader, light_sections)?;
        let block = read_mask(reader, light_sections)?;
        let empty_sky = read_mask(reader, light_sections)?;
        let empty_block = read_mask(reader, light_sections)?;
        for index in 0..light_sections {
            if (sky[index] && empty_sky[index]) || (block[index] && empty_block[index]) {
                return Err(WorldError::LightMaskOverlap { index });
            }
        }
        Ok(Self {
            trust_edges,
            sky: read_arrays(reader, &sky, "sky light arrays")?,
            block: read_arrays(reader, &block, "block light arrays")?,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn read(bytes: &[u8], sections: usize) -> Result<LightData, WorldError> {
        let mut reader = Reader::new(bytes);
        let light = LightData::read(&mut reader, sections)?;
        reader.finish()?;
        Ok(light)
    }

    #[test]
    fn a_dark_column_pins_the_mask_bytes() {
        let light = LightData::dark(2);
        let mut bytes = Vec::new();
        light.write(&mut bytes).expect("write");
        let mut expected = vec![
            0x00, // trust edges
            0x00, // sky light mask: zero longs
            0x00, // block light mask: zero longs
            0x01, // empty sky mask: one long
        ];
        expected.extend_from_slice(&3i64.to_be_bytes());
        expected.push(0x01); // empty block mask: one long
        expected.extend_from_slice(&3i64.to_be_bytes());
        expected.push(0x00); // no sky arrays
        expected.push(0x00); // no block arrays
        assert_eq!(bytes, expected);
        assert_eq!(read(&bytes, 2), Ok(light));
    }

    #[test]
    fn uniform_sky_light_round_trips_and_stays_disjoint() {
        let mut light = LightData::dark(3);
        light.set_trust_edges(true);
        light
            .set_sky(1, Some(LightData::uniform(15)))
            .expect("index 1");
        let mut bytes = Vec::new();
        light.write(&mut bytes).expect("write");
        assert_eq!(bytes[0], 1, "trust edges");
        assert_eq!(bytes[1], 1, "sky mask: one long");
        assert_eq!(
            i64::from_be_bytes(bytes[2..10].try_into().expect("8 bytes")),
            2,
            "sky mask sets light section 1"
        );
        assert_eq!(bytes[10], 0, "block mask: zero longs");
        assert_eq!(
            bytes.len(),
            1 + 9 + 1 + 9 + 9 + (1 + 2 + LIGHT_SECTION_BYTES) + 1,
            "trust, four masks, one sky array, no block arrays"
        );

        let decoded = read(&bytes, 3).expect("decode");
        assert_eq!(decoded, light);
        assert!(decoded.trust_edges());
        assert_eq!(decoded.sky()[0], None, "section 0 is in the empty mask");
        assert_eq!(
            decoded.sky()[1].as_ref().expect("array")[0],
            0xFF,
            "fifteen-fifteen nibbles"
        );
        assert!(decoded.block().iter().all(|array| array.is_none()));
    }

    #[test]
    fn hostile_light_is_refused() {
        /// `trust | sky | block | empty sky | empty block` prelude.
        fn prelude(longs: [Option<i64>; 4]) -> Vec<u8> {
            let mut bytes = vec![0x00];
            for value in longs {
                match value {
                    Some(long) => {
                        bytes.push(0x01);
                        bytes.extend_from_slice(&long.to_be_bytes());
                    }
                    None => bytes.push(0x00),
                }
            }
            bytes
        }

        // A mask bit outside the column's light sections.
        assert_eq!(
            read(&prelude([Some(1 << 5), None, None, None]), 2),
            Err(WorldError::LightMaskBit { bit: 5, count: 2 })
        );

        // The same section in a data mask and in an empty mask.
        assert_eq!(
            read(&prelude([Some(1), None, Some(1), None]), 1),
            Err(WorldError::LightMaskOverlap { index: 0 })
        );

        // A declared long count above what the column needs.
        assert_eq!(
            read(&[0x00, 0x02], 1),
            Err(WorldError::LightMaskLength {
                declared: 2,
                max: 1
            })
        );

        // An array shorter than 2048 bytes.
        let mut bytes = prelude([Some(1), None, None, Some(1)]);
        bytes.push(0x01); // one sky array
        bytes.extend_from_slice(&[0xff, 0x0f]); // VarInt 2047
        assert_eq!(
            read(&bytes, 1),
            Err(WorldError::LightLength {
                expected: LIGHT_SECTION_BYTES,
                actual: 2047
            })
        );

        // More arrays than mask bits.
        let mut bytes = prelude([Some(1), None, None, Some(1)]);
        bytes.push(0x02);
        assert_eq!(
            read(&bytes, 1),
            Err(WorldError::DataLength {
                container: "sky light arrays",
                expected: 1,
                actual: 2
            })
        );

        // A column whose masks are all empty still parses.
        let mut bytes = prelude([None, None, None, None]);
        bytes.extend_from_slice(&[0x00, 0x00]);
        assert!(read(&bytes, 1).is_ok());
        assert!(read(&[0x00, 0x01], 1).is_err(), "truncated long");
    }

    #[test]
    fn light_data_validates_its_own_shape() {
        let mut light = LightData::dark(2);
        assert_eq!(
            light.set_sky(2, None),
            Err(WorldError::LightIndex { index: 2, count: 2 })
        );
        assert_eq!(
            light.set_sky(0, Some(vec![0u8; 16])),
            Err(WorldError::LightLength {
                expected: LIGHT_SECTION_BYTES,
                actual: 16
            })
        );
        assert!(light.sky().iter().all(|array| array.is_none()));
        assert_eq!(
            LightData::new(vec![None; 2], vec![None; 3]),
            Err(WorldError::LightIndex { index: 3, count: 2 })
        );
        assert_eq!(
            LightData::new(vec![Some(vec![0u8; 16])], vec![None]),
            Err(WorldError::LightLength {
                expected: LIGHT_SECTION_BYTES,
                actual: 16
            })
        );
        assert_eq!(LightData::uniform(0x1F), vec![0xFF; LIGHT_SECTION_BYTES]);
        assert_eq!(LightData::uniform(0x0F), vec![0xFF; LIGHT_SECTION_BYTES]);
        assert_eq!(LightData::uniform(0x01), vec![0x11; LIGHT_SECTION_BYTES]);
    }
}
