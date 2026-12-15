//! Heightmaps, as the chunk packet carries them.
//!
//! The packet's `Heightmaps` field is a network NBT compound (unnamed root)
//! holding one `TAG_Long_Array` per heightmap type. Each array is 256 entries in
//! **the same packed storage as a paletted container**: it uses
//! `bits = ceil(log2(height + 1))` bits per entry, `64 / bits` entries per long,
//! and never crosses a long boundary.
//! Entry `x + z * 16` holds `y - min_y + 1`, with `0` meaning "no block in this
//! column".
//!
//! This slice computes one algorithm, the highest non-air block, and uses it for
//! all four documented types. `OCEAN_FLOOR` (which stops at fluids) and
//! `MOTION_BLOCKING_NO_LEAVES` (which ignores leaves) need per-block predicates
//! that arrive with worldgen; the wire shape will not change when they do. A
//! client only uses these for rendering, so a uniform answer is correct rather
//! than a placeholder that lies.

use super::palette::{self, ceil_log2};
use super::registry::AIR;
use super::section::ChunkSection;
use super::WorldError;
use horizon_nbt::NbtTag;
use std::collections::BTreeMap;

/// Heightmap edge length (`16` samples per side).
pub const HEIGHTMAP_SIDE: usize = 16;
/// Samples in one heightmap array.
pub const HEIGHTMAP_ENTRIES: usize = HEIGHTMAP_SIDE * HEIGHTMAP_SIDE;

/// Heightmap key for blocks that block motion (all solid blocks).
pub const MOTION_BLOCKING: &str = "MOTION_BLOCKING";
/// Heightmap key for motion-blocking blocks without leaves.
pub const MOTION_BLOCKING_NO_LEAVES: &str = "MOTION_BLOCKING_NO_LEAVES";
/// Heightmap key for the highest non-fluid block.
pub const OCEAN_FLOOR: &str = "OCEAN_FLOOR";
/// Heightmap key for the highest non-air block.
pub const WORLD_SURFACE: &str = "WORLD_SURFACE";

/// Every key this slice writes, in the order the NBT compound sorts them.
pub const KEYS: [&str; 4] = [
    MOTION_BLOCKING,
    MOTION_BLOCKING_NO_LEAVES,
    OCEAN_FLOOR,
    WORLD_SURFACE,
];

/// Bits per heightmap entry for a column of `height` blocks.
///
/// `height + 1` because `0` means "empty column": 384 blocks need 9 bits.
pub const fn bits_for_height(height: i32) -> u8 {
    ceil_log2(height as u32 + 1)
}

/// The four heightmaps of one chunk column.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Heightmaps {
    pub motion_blocking: Vec<u16>,
    pub motion_blocking_no_leaves: Vec<u16>,
    pub ocean_floor: Vec<u16>,
    pub world_surface: Vec<u16>,
}

impl Heightmaps {
    /// Computes every heightmap from the section data.
    ///
    /// Empty columns are `0` everywhere; see the module docs for why the four
    /// kinds agree in this slice. The value is `y - min_y + 1`, which is exactly
    /// the block's index inside the column, so the layout's `min_y` cancels out
    /// and this method needs nothing but the sections.
    pub fn from_sections(sections: &[ChunkSection]) -> Self {
        let mut values = vec![0u16; HEIGHTMAP_ENTRIES];
        let top = sections.len() * 16;
        for z in 0..HEIGHTMAP_SIDE {
            for x in 0..HEIGHTMAP_SIDE {
                let column = x + z * HEIGHTMAP_SIDE;
                let mut height = 0u16;
                for y in (0..top).rev() {
                    if sections[y / 16].get(x, y % 16, z) != AIR {
                        height = (y + 1) as u16;
                        break;
                    }
                }
                values[column] = height;
            }
        }
        Self {
            motion_blocking: values.clone(),
            motion_blocking_no_leaves: values.clone(),
            ocean_floor: values.clone(),
            world_surface: values,
        }
    }

    /// The array for one key, when the key is one of [`KEYS`].
    pub fn get(&self, key: &str) -> Option<&[u16]> {
        match key {
            MOTION_BLOCKING => Some(&self.motion_blocking),
            MOTION_BLOCKING_NO_LEAVES => Some(&self.motion_blocking_no_leaves),
            OCEAN_FLOOR => Some(&self.ocean_floor),
            WORLD_SURFACE => Some(&self.world_surface),
            _ => None,
        }
    }

    /// Encodes the compound the chunk packet carries.
    pub fn to_nbt(&self, height: i32) -> NbtTag {
        let bits = bits_for_height(height);
        let mut compound = BTreeMap::new();
        for key in KEYS {
            let values = self.get(key).expect("every KEYS entry resolves");
            let packed = values
                .iter()
                .map(|value| u32::from(*value))
                .collect::<Vec<_>>();
            compound.insert(
                key.to_string(),
                NbtTag::LongArray(palette::pack(&packed, bits)),
            );
        }
        NbtTag::Compound(compound)
    }

    /// Decodes the compound, checking the array lengths, the bit width and the
    /// value range against `height`.
    pub fn from_nbt(tag: &NbtTag, height: i32) -> Result<Self, WorldError> {
        let bits = bits_for_height(height);
        let expected_longs = palette::long_count(HEIGHTMAP_ENTRIES, bits);
        let mut arrays = Vec::with_capacity(KEYS.len());
        for key in KEYS {
            let longs = match tag.get(key) {
                Some(NbtTag::LongArray(longs)) => longs,
                Some(other) => {
                    return Err(WorldError::Heightmap {
                        name: key,
                        detail: format!("expected a long array, found tag {}", other.type_id()),
                    })
                }
                None => {
                    return Err(WorldError::Heightmap {
                        name: key,
                        detail: "missing".to_string(),
                    })
                }
            };
            if longs.len() != expected_longs {
                return Err(WorldError::Heightmap {
                    name: key,
                    detail: format!(
                        "{} longs at {bits} bits per entry, expected {expected_longs}",
                        longs.len()
                    ),
                });
            }
            let mut values = Vec::with_capacity(HEIGHTMAP_ENTRIES);
            for value in palette::unpack(longs, bits, HEIGHTMAP_ENTRIES) {
                if value > height as u32 {
                    return Err(WorldError::Heightmap {
                        name: key,
                        detail: format!("entry {value} exceeds a {height}-block column"),
                    });
                }
                values.push(value as u16);
            }
            arrays.push(values);
        }
        Ok(Self {
            motion_blocking: arrays[0].clone(),
            motion_blocking_no_leaves: arrays[1].clone(),
            ocean_floor: arrays[2].clone(),
            world_surface: arrays[3].clone(),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::world::registry::STONE;
    use crate::world::section::SECTION_BLOCKS;

    #[test]
    fn bits_follow_the_column_height() {
        assert_eq!(bits_for_height(16), 5);
        assert_eq!(bits_for_height(128), 8);
        assert_eq!(bits_for_height(384), 9);
        assert_eq!(palette::long_count(HEIGHTMAP_ENTRIES, 9), 37);
    }

    #[test]
    fn an_empty_column_has_zero_height_everywhere() {
        let sections = vec![ChunkSection::empty(); 2];
        let maps = Heightmaps::from_sections(&sections);
        for key in KEYS {
            assert_eq!(maps.get(key).expect("key").len(), HEIGHTMAP_ENTRIES);
            assert!(maps.get(key).expect("key").iter().all(|value| *value == 0));
        }
        assert!(maps.get("SOMETHING_ELSE").is_none());
    }

    #[test]
    fn the_highest_non_air_block_wins_and_round_trips_through_nbt() {
        let mut low = ChunkSection::empty();
        low.set(3, 4, 5, STONE);
        let mut high = ChunkSection::empty();
        high.set(3, 2, 5, STONE);
        let maps = Heightmaps::from_sections(&[low, high]);
        assert_eq!(
            maps.world_surface[3 + 5 * 16],
            19,
            "the block is at column index 18, so the height is 19"
        );
        assert_eq!(maps.world_surface[0], 0, "column (0, 0) is empty");

        let tag = maps.to_nbt(32);
        assert_eq!(tag.as_compound().expect("compound").len(), 4);
        assert_eq!(Heightmaps::from_nbt(&tag, 32), Ok(maps.clone()));

        // A four-bit-tall column cannot hold this heightmap.
        assert!(matches!(
            Heightmaps::from_nbt(&tag, 16),
            Err(WorldError::Heightmap { .. })
        ));
        // A missing key and a wrong tag type are both refused.
        let mut damaged = tag.clone();
        let compound = damaged.as_compound_mut().expect("compound");
        let removed = compound.remove(WORLD_SURFACE);
        assert!(removed.is_some());
        assert!(matches!(
            Heightmaps::from_nbt(&damaged, 32),
            Err(WorldError::Heightmap {
                name: WORLD_SURFACE,
                ..
            })
        ));
        let mut wrong_type = BTreeMap::new();
        wrong_type.insert(WORLD_SURFACE.to_string(), NbtTag::Int(0));
        assert!(matches!(
            Heightmaps::from_nbt(&NbtTag::Compound(wrong_type), 32),
            Err(WorldError::Heightmap { .. })
        ));
    }

    #[test]
    fn a_full_height_column_is_not_truncated() {
        let mut section = ChunkSection::empty();
        for index in 0..SECTION_BLOCKS {
            section.set(index % 16, (index / 256) % 16, (index / 16) % 16, STONE);
        }
        let maps = Heightmaps::from_sections(std::slice::from_ref(&section));
        assert_eq!(maps.world_surface, vec![16u16; HEIGHTMAP_ENTRIES]);
    }
}
