//! One 16³ chunk section: block states, the non-air count and the uniform biome.
//!
//! Wire layout inside a protocol-763 chunk payload:
//!
//! ```text
//! block count  Short (u16, big endian)  non-air block count, 0..=4096
//! block states Paletted Container       4096 entries, see [`palette`]
//! biomes       Paletted Container       64 entries
//! ```
//!
//! The block index order is vanilla's `(y << 8) | (z << 4) | x`. The biome
//! container is written as a single value: this slice has no worldgen, so a
//! section is one biome. Three-dimensional biome sampling is a later milestone;
//! the format does not change when it lands, and a decoded container that is not
//! uniform is accepted with its first entry taken as the section's biome — a
//! legal 763 packet must not be refused just because this slice cannot represent
//! it yet. The block-state container, by contrast, is checked exactly (see
//! [`ChunkSection::read`]).
//!
//! A *canonical empty section* is a single-value air palette (0 bits, value 0)
//! with no data array and a block count of 0 — that is what
//! [`ChunkSection::empty`] encodes to, and what [`ChunkSection::is_canonical_empty`]
//! recognises.

use super::palette::{self, PalettePolicy, BIOMES, BLOCK_STATES};
use super::reader::Reader;
use super::registry::AIR;
use super::WorldError;

/// Section edge length in blocks.
pub const SECTION_EDGE: usize = 16;
/// Blocks in one section.
pub const SECTION_BLOCKS: usize = SECTION_EDGE * SECTION_EDGE * SECTION_EDGE;

/// A 16×16×16 block section plus its (uniform) biome id.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChunkSection {
    blocks: Vec<u32>,
    biome: u32,
}

impl ChunkSection {
    /// An all-air section with biome id 0. See [`Self::is_canonical_empty`].
    pub fn empty() -> Self {
        Self {
            blocks: vec![AIR; SECTION_BLOCKS],
            biome: 0,
        }
    }

    /// Builds a section from exactly [`SECTION_BLOCKS`] block state ids.
    pub fn from_blocks(blocks: Vec<u32>, biome: u32) -> Result<Self, WorldError> {
        if blocks.len() != SECTION_BLOCKS {
            return Err(WorldError::EntryCount {
                container: "section blocks",
                expected: SECTION_BLOCKS,
                actual: blocks.len(),
            });
        }
        Ok(Self { blocks, biome })
    }

    /// All 4096 block state ids in wire order.
    pub fn blocks(&self) -> &[u32] {
        &self.blocks
    }

    /// The section's single biome id.
    pub const fn biome(&self) -> u32 {
        self.biome
    }

    /// Sets the section's single biome id.
    pub fn set_biome(&mut self, biome: u32) {
        self.biome = biome;
    }

    /// Index of a local coordinate. Coordinates are caller-computed, so a
    /// coordinate outside `0..16` panics like any slice index; nothing on the
    /// network path reaches these accessors unvalidated.
    pub const fn index(x: usize, y: usize, z: usize) -> usize {
        (y << 8) | (z << 4) | x
    }

    /// Block state at a local coordinate.
    pub fn get(&self, x: usize, y: usize, z: usize) -> u32 {
        self.blocks[Self::index(x, y, z)]
    }

    /// Replaces the block state at a local coordinate.
    pub fn set(&mut self, x: usize, y: usize, z: usize, id: u32) {
        self.blocks[Self::index(x, y, z)] = id;
    }

    /// Number of non-air blocks, which is the count the wire carries.
    pub fn non_air(&self) -> u16 {
        self.blocks.iter().filter(|id| **id != AIR).count() as u16
    }

    /// True when this is the canonical empty section: all air, nothing else.
    pub fn is_canonical_empty(&self) -> bool {
        self.non_air() == 0
    }

    /// Encodes the section, appending `block count | block states | biomes`.
    pub fn write(&self, policy: PalettePolicy, out: &mut Vec<u8>) -> Result<(), WorldError> {
        out.extend_from_slice(&self.non_air().to_be_bytes());
        palette::encode(&self.blocks, BLOCK_STATES, policy, out)?;
        palette::encode(
            &vec![self.biome; BIOMES.entries],
            BIOMES,
            PalettePolicy::Auto,
            out,
        )
    }

    /// Decodes one section, checking the declared non-air count against the
    /// block states it actually carries.
    pub(crate) fn read(reader: &mut Reader<'_>) -> Result<Self, WorldError> {
        let declared = reader.u16()?;
        let blocks = palette::decode(reader, BLOCK_STATES)?;
        let biome_values = palette::decode(reader, BIOMES)?;
        let biome = biome_values.first().copied().unwrap_or(0);
        debug_assert!(biome_values.iter().all(|value| *value == biome));
        let section = Self { blocks, biome };
        let actual = section.non_air();
        if declared != actual {
            return Err(WorldError::NonAirMismatch { declared, actual });
        }
        Ok(section)
    }

    /// Encodes a whole section to its own byte string (tests and goldens).
    pub fn to_bytes(&self, policy: PalettePolicy) -> Result<Vec<u8>, WorldError> {
        let mut out = Vec::new();
        self.write(policy, &mut out)?;
        Ok(out)
    }

    /// Decodes a whole section from its own byte string, rejecting trailing
    /// bytes.
    pub fn from_bytes(bytes: &[u8]) -> Result<Self, WorldError> {
        let mut reader = Reader::new(bytes);
        let section = Self::read(&mut reader)?;
        reader.finish()?;
        Ok(section)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::world::registry;

    #[test]
    fn index_order_is_y_then_z_then_x() {
        assert_eq!(ChunkSection::index(0, 0, 0), 0);
        assert_eq!(ChunkSection::index(1, 0, 0), 1);
        assert_eq!(ChunkSection::index(0, 0, 1), 16);
        assert_eq!(ChunkSection::index(0, 1, 0), 256);
        assert_eq!(ChunkSection::index(15, 15, 15), SECTION_BLOCKS - 1);
    }

    #[test]
    fn canonical_empty_section_is_a_single_air_palette() {
        let section = ChunkSection::empty();
        assert!(section.is_canonical_empty());
        assert_eq!(section.non_air(), 0);
        let bytes = section.to_bytes(PalettePolicy::Auto).expect("encode");
        assert_eq!(
            bytes,
            vec![0x00; 8],
            "count 0, 0 bits + air + no data, biome 0 single value + no data"
        );
        assert_eq!(ChunkSection::from_bytes(&bytes), Ok(section));
    }

    #[test]
    fn non_air_count_and_palette_modes_round_trip() {
        let mut blocks = vec![registry::AIR; SECTION_BLOCKS];
        blocks[0] = registry::STONE;
        blocks[1] = registry::IRON_ORE;
        blocks[SECTION_BLOCKS - 1] = registry::STONE;
        let mut section = ChunkSection::from_blocks(blocks, 1).expect("4096 blocks");
        section.set(2, 3, 4, registry::GLASS);
        assert_eq!(section.get(2, 3, 4), registry::GLASS);
        assert_eq!(section.non_air(), 4);
        for policy in [
            PalettePolicy::Auto,
            PalettePolicy::Indirect { bits: 6 },
            PalettePolicy::Direct { bits: 9 },
            PalettePolicy::Direct { bits: 15 },
        ] {
            let bytes = section.to_bytes(policy).expect("encode");
            assert_eq!(
                ChunkSection::from_bytes(&bytes),
                Ok(section.clone()),
                "round trip with {policy:?}"
            );
        }
    }

    #[test]
    fn a_section_from_the_wrong_number_of_blocks_is_refused() {
        assert!(matches!(
            ChunkSection::from_blocks(vec![0; 4095], 0),
            Err(WorldError::EntryCount {
                container: "section blocks",
                expected: 4096,
                actual: 4095
            })
        ));
    }

    #[test]
    fn a_wrong_non_air_count_is_refused() {
        let section = ChunkSection::empty();
        let mut bytes = section.to_bytes(PalettePolicy::Auto).expect("encode");
        bytes[1] = 1;
        assert_eq!(
            ChunkSection::from_bytes(&bytes),
            Err(WorldError::NonAirMismatch {
                declared: 1,
                actual: 0
            })
        );
    }
}
