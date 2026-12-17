//! Horizon id → vanilla 763 block-state id mapping (I2b).
//!
//! [`registry`] ids are Horizon's internal, world-facing ids (dense, stable,
//! append-only). A 763 client does not know them: it resolves every value in a
//! paletted container against *its* global block-state registry. This module is
//! the one-way adapter used **only when a chunk payload is encoded for a
//! client**:
//!
//! ```text
//! world (Horizon ids) --client_column--> client column (vanilla ids)
//!                     --encode_client_chunk_body--> Chunk Data body
//! ```
//!
//! The table is pinned by a unit test and by the documented 1.20.1 (763)
//! registry data supplied with the I2b brief: air 0, stone 1, dirt 10,
//! grass_block 9 (snowy=false is the default state), oak_planks 15, bedrock 79,
//! water 80 (`level=0`), iron_ore 125, coal_ore 127, glass 519, sandstone 535,
//! deepslate 22450 (`axis=y`, inside 22449..=22451).
//!
//! **A missing mapping is an error** ([`WorldError::NoVanillaMapping`]), never a
//! silent 0: an unmapped state would otherwise become air on the client and
//! quietly delete blocks. Nothing in the world model changes — the I2a golden
//! byte traces still pin Horizon ids; only the client-facing copy is translated.
//! Translation does not choose or alter palette policies: callers provide one
//! policy per section, and the client path uses `Auto` at the join call site.
//!
//! Biomes are *not* translated here: their ids are indices into the dynamic
//! biome registry the Join Game packet declares, and [`super::fixture`] already
//! uses the index the join payload puts `minecraft:plains` at.

use super::chunk::ChunkColumn;
use super::palette::PalettePolicy;
use super::registry;
use super::section::ChunkSection;
use super::WorldError;

/// `(Horizon id, vanilla 763 block-state id)` for every registered state.
///
/// Sorted by Horizon id. Appending a registry state means appending a row here;
/// registry coverage is asserted by `tests/join_state.rs`.
pub const VANILLA_STATE_IDS: &[(u32, u32)] = &[
    (registry::AIR, 0),
    (registry::STONE, 1),
    (registry::DEEPSLATE, 22450),
    (registry::IRON_ORE, 125),
    (registry::COAL_ORE, 127),
    (registry::DIRT, 10),
    (registry::GRASS_BLOCK, 9),
    (registry::BEDROCK, 79),
    (registry::OAK_PLANKS, 15),
    (registry::GLASS, 519),
    (registry::WATER, 80),
    (registry::SANDSTONE, 535),
];

/// The vanilla 763 global block-state id for a Horizon registry id.
///
/// An id outside [`VANILLA_STATE_IDS`] is refused, so no client ever receives a
/// guessed state id (see the module docs).
pub fn vanilla_state(horizon_id: u32) -> Result<u32, WorldError> {
    VANILLA_STATE_IDS
        .iter()
        .find(|(horizon, _)| *horizon == horizon_id)
        .map(|(_, vanilla)| *vanilla)
        .ok_or(WorldError::NoVanillaMapping { id: horizon_id })
}

/// A copy of `column` whose block states are vanilla 763 ids, ready to encode
/// for a client.
///
/// Light is copied verbatim (light levels do not depend on the id numbering) and
/// the non-air count is recomputed from the mapped values, so a mapping onto
/// vanilla air (none exist today) would still produce a consistent count.
/// Heightmaps are recomputed from the mapped sections by the encoder, as always.
///
/// `policies` is the caller's wire contract, not a translation hint. Its length
/// must match the column's section count; no policy is selected or changed here.
pub fn client_column(
    column: &ChunkColumn,
    policies: &[PalettePolicy],
) -> Result<ChunkColumn, WorldError> {
    if policies.len() != column.sections().len() {
        return Err(WorldError::SectionCount {
            expected: column.sections().len(),
            actual: policies.len(),
        });
    }
    let mut client = ChunkColumn::new(column.x, column.z, column.layout);
    *client.light_mut() = column.light().clone();
    for (index, section) in column.sections().iter().enumerate() {
        let blocks = section
            .blocks()
            .iter()
            .map(|id| vanilla_state(*id))
            .collect::<Result<Vec<u32>, WorldError>>()?;
        client.sections_mut()[index] = ChunkSection::from_blocks(blocks, section.biome())?;
    }
    Ok(client)
}

/// Encodes the `Chunk Data and Update Light` **body** for a client: the column
/// with vanilla block-state ids and the caller-provided palette policies.
pub fn encode_client_chunk_body(
    column: &ChunkColumn,
    policies: &[PalettePolicy],
) -> Result<Vec<u8>, WorldError> {
    let client = client_column(column, policies)?;
    super::chunk::encode_chunk_data_body_with(&client, policies)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::world::fixture;

    fn client_policies() -> Vec<PalettePolicy> {
        vec![PalettePolicy::Auto; fixture::layout().section_count()]
    }

    #[test]
    fn the_vanilla_763_state_ids_are_pinned() {
        // Every number here is documented 1.20.1 registry data, not a guess; a
        // change to it is a reviewed protocol change.
        let expected: &[(u32, u32)] = &[
            (registry::AIR, 0),
            (registry::STONE, 1),
            (registry::DEEPSLATE, 22450),
            (registry::IRON_ORE, 125),
            (registry::COAL_ORE, 127),
            (registry::DIRT, 10),
            (registry::GRASS_BLOCK, 9),
            (registry::BEDROCK, 79),
            (registry::OAK_PLANKS, 15),
            (registry::GLASS, 519),
            (registry::WATER, 80),
            (registry::SANDSTONE, 535),
        ];
        assert_eq!(VANILLA_STATE_IDS, expected);
        for (horizon, vanilla) in expected {
            assert_eq!(vanilla_state(*horizon), Ok(*vanilla));
        }
        // Deepslate has three states (axis=x/y/z) at 22449..=22451; y is 22450.
        assert_eq!(vanilla_state(registry::DEEPSLATE), Ok(22450));
    }

    #[test]
    fn a_missing_mapping_is_an_error_not_air() {
        assert_eq!(
            vanilla_state(12),
            Err(WorldError::NoVanillaMapping { id: 12 })
        );
        assert_eq!(
            vanilla_state(u32::MAX),
            Err(WorldError::NoVanillaMapping { id: u32::MAX })
        );
        // A world id the registry never issued is refused while copying, so an
        // unmapped block cannot reach a client as air.
        let mut column = fixture::column();
        let mut blocks = column.sections()[0].blocks().to_vec();
        blocks[0] = 99;
        column.sections_mut()[0] =
            ChunkSection::from_blocks(blocks, fixture::TEST_BIOME).expect("4096 blocks");
        assert_eq!(
            client_column(&column, &client_policies()),
            Err(WorldError::NoVanillaMapping { id: 99 })
        );
    }

    #[test]
    fn the_client_column_carries_vanilla_ids_and_keeps_light() {
        let world = fixture::column();
        let policies = client_policies();
        let client = client_column(&world, &policies).expect("every fixture block is mapped");

        // Section 0 is all stone: vanilla 1.
        assert!(client.sections()[0].blocks().iter().all(|id| *id == 1));
        // Section 1 is iron ore / stone / deepslate: 125 / 1 / 22450.
        assert_eq!(client.sections()[1].blocks()[0], 125);
        assert_eq!(client.sections()[1].blocks()[1], 1);
        assert_eq!(client.sections()[1].blocks()[13], 22450);
        // The random section holds every registry state, so it holds every
        // mapped value.
        let values: Vec<u32> = client.sections()[2]
            .blocks()
            .iter()
            .copied()
            .take(12)
            .collect();
        assert_eq!(
            values,
            vec![0, 1, 22450, 125, 127, 10, 9, 79, 15, 519, 80, 535]
        );
        // Light and biome indices are untouched.
        assert_eq!(client.light(), world.light());
        assert!(client
            .sections()
            .iter()
            .all(|section| section.biome() == fixture::TEST_BIOME));
        assert_eq!(client.sections()[0].non_air(), 4096);

        // A mapped section round-trips through the I2a decoder with vanilla
        // values, so the wire format did not change — only the numbers did.
        let bytes = client.sections()[0]
            .to_bytes(PalettePolicy::Auto)
            .expect("encode");
        assert_eq!(
            ChunkSection::from_bytes(&bytes),
            Ok(client.sections()[0].clone())
        );
    }

    #[test]
    fn the_client_policy_set_must_match_the_column() {
        assert_eq!(
            client_column(&fixture::column(), &[PalettePolicy::Auto]),
            Err(WorldError::SectionCount {
                expected: fixture::layout().section_count(),
                actual: 1,
            })
        );
    }
}
