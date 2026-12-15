//! The deterministic test chunk: one column, no randomness, no worldgen.
//!
//! Frozen by `tests/chunk_goldens.rs`, which pins one golden byte string per
//! palette mode and one for the whole payload. Every value here is a documented
//! constant, so the fixture is a specification rather than a snapshot of
//! whatever the encoder happened to do.
//!
//! Geometry is the real overworld column ([`ColumnLayout::OVERWORLD`]: y -64..320,
//! 24 sections, 26 light sections) so I2b can declare a vanilla dimension without
//! inventing one, and so the cost of 21 empty sections (~6 bytes each) is part of
//! what the golden pins.
//!
//! ```text
//! section 0  y -64 .. -49   all stone            single-value palette, 0 bits
//! section 1  y -48 .. -33   iron/deepslate/stone indirect palette, 4 bits
//! section 2  y -32 .. -17   (i % 12)             direct palette, 9 bits
//! sections 3..23            air                  canonical empty sections
//! sky light  15 in light sections 1..=3, none elsewhere
//! ```
//!
//! Section 2 needs an explicit [`PalettePolicy::Direct`] because Horizon's
//! registry has twelve states: [`PalettePolicy::Auto`] would use a four-bit
//! indirect palette. That is the point of the override — the golden proves the
//! nine-bit packing a real registry eventually forces, without inventing 300
//! block states just to trigger it.
//!
//! There is **no block entity** in this column on purpose: the block-entity type
//! id needs the vanilla block-entity registry mapping (I3), and a fixture that
//! shipped a guessed id would be a lie the client renders. The codec itself is
//! covered by a synthetic entry in the golden tests.
//!
//! [`TEST_BIOME`] is a position in the *dynamic* biome registry the Join Game
//! packet will declare (I2b), not a vanilla global id: the server picks the
//! order, so the join payload must put this biome at this index.

use super::chunk::{ChunkColumn, ColumnLayout};
use super::light::LightData;
use super::palette::PalettePolicy;
use super::registry::{self, STONE};
use super::section::{ChunkSection, SECTION_BLOCKS};

/// Chunk x of the fixture column.
pub const TEST_CHUNK_X: i32 = 0;
/// Chunk z of the fixture column.
pub const TEST_CHUNK_Z: i32 = 0;
/// Biome index the fixture sections use; see the module docs.
pub const TEST_BIOME: u32 = 1;
/// Sky light level the fixture fills into light sections 1..=3.
pub const SKY_LIGHT: u8 = 15;
/// Sections that carry blocks (the rest are canonical empty sections).
pub const POPULATED_SECTIONS: usize = 3;

/// The fixture's column layout: the vanilla overworld column.
pub const fn layout() -> ColumnLayout {
    ColumnLayout::OVERWORLD
}

/// Section 0: all stone, so the section is a single-value palette with a
/// non-air value and a block count of 4096.
pub fn single_value_section() -> ChunkSection {
    ChunkSection::from_blocks(vec![STONE; SECTION_BLOCKS], TEST_BIOME).expect("4096 stone blocks")
}

/// Section 1: stone with deepslate every thirteenth block and iron ore every
/// ninety-seventh, so the palette is `[iron_ore, stone, deepslate]` in first-seen
/// order and needs four bits.
pub fn indirect_section() -> ChunkSection {
    let blocks = (0..SECTION_BLOCKS)
        .map(|index| match index {
            index if index % 97 == 0 => registry::IRON_ORE,
            index if index % 13 == 0 => registry::DEEPSLATE,
            _ => STONE,
        })
        .collect();
    ChunkSection::from_blocks(blocks, TEST_BIOME).expect("4096 blocks")
}

/// Section 2: block state `i % 12` at index `i`, so it holds every registered
/// state and needs nine bits when written direct.
pub fn direct_section() -> ChunkSection {
    let blocks = (0..SECTION_BLOCKS)
        .map(|index| (index % 12) as u32)
        .collect();
    ChunkSection::from_blocks(blocks, TEST_BIOME).expect("4096 blocks")
}

/// The palette policy per section this fixture pins: automatic everywhere
/// except section 2, which is forced direct at nine bits.
pub fn policies() -> Vec<PalettePolicy> {
    let mut policies = vec![PalettePolicy::Auto; layout().section_count()];
    policies[2] = PalettePolicy::Direct { bits: 9 };
    policies
}

/// The fixture column.
pub fn column() -> ChunkColumn {
    let mut column = ChunkColumn::new(TEST_CHUNK_X, TEST_CHUNK_Z, layout());
    for section in column.sections_mut() {
        section.set_biome(TEST_BIOME);
    }
    let sections = column.sections_mut();
    sections[0] = single_value_section();
    sections[1] = indirect_section();
    sections[2] = direct_section();

    let light = column.light_mut();
    light.set_trust_edges(true);
    for section in 0..POPULATED_SECTIONS {
        let index = layout().light_index(section);
        light
            .set_sky(index, Some(LightData::uniform(SKY_LIGHT)))
            .expect("light sections exist for populated block sections");
    }
    column
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_fixture_is_what_its_docs_say() {
        let column = column();
        assert_eq!(column.sections().len(), 24);
        assert_eq!(column.light().sections(), 26);
        assert!(column.light().trust_edges());
        assert_eq!(column.sections()[0].non_air(), 4096);
        assert!(column.sections()[0].blocks().iter().all(|id| *id == STONE));
        assert_eq!(column.sections()[1].non_air(), 4096);
        assert_eq!(
            column.sections()[1].blocks()[0],
            registry::IRON_ORE,
            "index 0 is a multiple of 97"
        );
        assert_eq!(column.sections()[1].blocks()[1], STONE);
        assert_eq!(column.sections()[1].blocks()[13], registry::DEEPSLATE);
        for section in POPULATED_SECTIONS..24 {
            assert!(
                column.sections()[section].is_canonical_empty(),
                "section {section} is a canonical empty section"
            );
        }
        assert!(column.sections().iter().all(|s| s.biome() == TEST_BIOME));
        assert_eq!(column.block_entities().len(), 0);
        // Column (0, 0): the top block of section 2 is at local y 14 (y 15 is
        // air because 3840 % 12 == 0), so the height is 32 + 14 + 1.
        assert_eq!(column.heightmaps().world_surface[0], 47);
        assert_eq!(column.light().sky().iter().flatten().count(), 3);
        assert_eq!(column.light().block().iter().flatten().count(), 0);
        assert_eq!(column.light().sky()[0], None, "below the column");
        assert_eq!(column.light().sky()[4], None, "above the populated part");
        assert_eq!(
            column.sections()[2].non_air() as usize,
            (0..SECTION_BLOCKS).filter(|index| index % 12 != 0).count(),
            "section 2 has one air block in twelve"
        );
    }
}
