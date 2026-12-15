//! The Horizon block-state registry (protocol-763 slice).
//!
//! One documented, append-only table: a stable numeric id maps to a namespaced
//! name and a minimal sorted property list, and the same table answers the
//! reverse lookup. [`AIR`] is id 0, because a protocol-763 block count counts
//! exactly the entries whose id is not 0 and a canonical empty section is a
//! single-value air palette.
//!
//! **These ids are Horizon's, not vanilla's.** A client resolves chunk
//! container values in *its* block-state registry, so the Horizon id → vanilla
//! 763 state id mapping is a separate adapter (I2b/I3). Nothing in this module
//! claims a vanilla number; adding one is a reviewed protocol change with a
//! source, not a guess.
//!
//! The table holds the blocks the deterministic test chunk uses plus two
//! property-carrying states, so the property column is exercised rather than
//! assumed. Ids are permanent: a block is appended, never renumbered, and the
//! pinned table test in `tests/chunk_goldens.rs` fails on any edit.

use super::WorldError;

/// Horizon id of `minecraft:air`.
pub const AIR: u32 = 0;
/// Horizon id of `minecraft:stone`.
pub const STONE: u32 = 1;
/// Horizon id of `minecraft:deepslate`.
pub const DEEPSLATE: u32 = 2;
/// Horizon id of `minecraft:iron_ore`.
pub const IRON_ORE: u32 = 3;
/// Horizon id of `minecraft:coal_ore`.
pub const COAL_ORE: u32 = 4;
/// Horizon id of `minecraft:dirt`.
pub const DIRT: u32 = 5;
/// Horizon id of `minecraft:grass_block[snowy=false]`.
pub const GRASS_BLOCK: u32 = 6;
/// Horizon id of `minecraft:bedrock`.
pub const BEDROCK: u32 = 7;
/// Horizon id of `minecraft:oak_planks`.
pub const OAK_PLANKS: u32 = 8;
/// Horizon id of `minecraft:glass`.
pub const GLASS: u32 = 9;
/// Horizon id of `minecraft:water[level=0]`.
pub const WATER: u32 = 10;
/// Horizon id of `minecraft:sandstone`.
pub const SANDSTONE: u32 = 11;

/// One block state: a stable id, a namespaced name and its property list.
///
/// `properties` is sorted by key so the table is canonical; most blocks have no
/// properties, and only the ones whose default vanilla state carries a property
/// list one here ([`GRASS_BLOCK`], [`WATER`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct BlockState {
    /// Horizon registry id; dense from 0, append-only.
    pub id: u32,
    /// Namespaced block name, `minecraft:`-prefixed, always lower case.
    pub name: &'static str,
    /// Minimal property list, sorted by key.
    pub properties: &'static [(&'static str, &'static str)],
}

impl BlockState {
    pub const fn new(
        id: u32,
        name: &'static str,
        properties: &'static [(&'static str, &'static str)],
    ) -> Self {
        Self {
            id,
            name,
            properties,
        }
    }

    /// True for air, whose id is [`AIR`]. Vanilla's `cave_air` and `void_air`
    /// are *separate* blocks with their own ids; this slice registers only
    /// `minecraft:air`, so "id 0" and "air" are the same set here.
    pub const fn is_air(&self) -> bool {
        self.id == AIR
    }
}

/// The pinned table. Ids are indices; see the module docs for the rules.
pub const STATES: &[BlockState] = &[
    BlockState::new(AIR, "minecraft:air", &[]),
    BlockState::new(STONE, "minecraft:stone", &[]),
    BlockState::new(DEEPSLATE, "minecraft:deepslate", &[]),
    BlockState::new(IRON_ORE, "minecraft:iron_ore", &[]),
    BlockState::new(COAL_ORE, "minecraft:coal_ore", &[]),
    BlockState::new(DIRT, "minecraft:dirt", &[]),
    BlockState::new(GRASS_BLOCK, "minecraft:grass_block", &[("snowy", "false")]),
    BlockState::new(BEDROCK, "minecraft:bedrock", &[]),
    BlockState::new(OAK_PLANKS, "minecraft:oak_planks", &[]),
    BlockState::new(GLASS, "minecraft:glass", &[]),
    BlockState::new(WATER, "minecraft:water", &[("level", "0")]),
    BlockState::new(SANDSTONE, "minecraft:sandstone", &[]),
];

/// The registry, as a value. Immutable and cheap to copy: it is a reference to
/// the pinned table, never a global lock.
#[derive(Debug, Clone, Copy)]
pub struct BlockRegistry {
    states: &'static [BlockState],
}

impl BlockRegistry {
    /// The protocol-763 registry slice this server ships.
    pub const fn protocol_763() -> Self {
        Self { states: STATES }
    }

    /// Builds a registry over a custom table (used by tests that need an
    /// out-of-table id, never by the server).
    pub const fn over(states: &'static [BlockState]) -> Self {
        Self { states }
    }

    /// Every entry in id order.
    pub const fn states(&self) -> &'static [BlockState] {
        self.states
    }

    /// Id -> state. An unknown id is `None`, never a panic.
    pub fn by_id(&self, id: u32) -> Option<&'static BlockState> {
        self.states.get(id as usize).filter(|state| state.id == id)
    }

    /// Name -> state, exact and case-sensitive (`minecraft:stone`).
    pub fn by_name(&self, name: &str) -> Option<&'static BlockState> {
        self.states.iter().find(|state| state.name == name)
    }

    /// Id -> state, with the error variant the chunk codecs use.
    pub fn require(&self, id: u32) -> Result<&'static BlockState, WorldError> {
        self.by_id(id).ok_or(WorldError::UnknownBlock { id })
    }

    /// `minecraft:air`, id 0.
    pub fn air(&self) -> &'static BlockState {
        &self.states[AIR as usize]
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn table_is_dense_unique_and_both_way() {
        let registry = BlockRegistry::protocol_763();
        assert_eq!(registry.states().len(), 12);
        for (index, state) in registry.states().iter().enumerate() {
            assert_eq!(state.id as usize, index, "ids are dense indices");
            assert_eq!(registry.by_id(state.id), Some(state));
            assert_eq!(registry.by_name(state.name), Some(state));
            assert_eq!(
                state.name,
                state.name.to_lowercase(),
                "names are lower case"
            );
            assert!(state.name.starts_with("minecraft:"));
            assert!(
                state
                    .properties
                    .windows(2)
                    .all(|pair| pair[0].0 < pair[1].0),
                "{} properties are sorted by key",
                state.name
            );
        }
        assert_eq!(registry.air().name, "minecraft:air");
        assert_eq!(registry.air().id, AIR);
        assert!(registry.by_id(12).is_none());
        assert!(registry.by_id(u32::MAX).is_none());
        assert!(registry.by_name("minecraft:netherite_block").is_none());
        assert!(registry.by_name("STONE").is_none(), "case-sensitive");
        assert!(matches!(
            registry.require(99),
            Err(WorldError::UnknownBlock { id: 99 })
        ));
        assert!(registry.by_id(AIR).expect("air").is_air());
        assert!(!registry.by_id(STONE).expect("stone").is_air());
    }

    #[test]
    fn property_lists_are_the_minimal_vanilla_defaults() {
        let registry = BlockRegistry::protocol_763();
        let grass = registry.by_id(GRASS_BLOCK).expect("grass block");
        assert_eq!(grass.name, "minecraft:grass_block");
        assert_eq!(grass.properties, &[("snowy", "false")]);
        let water = registry.by_id(WATER).expect("water");
        assert_eq!(water.name, "minecraft:water");
        assert_eq!(water.properties, &[("level", "0")]);
        assert!(registry.by_id(STONE).expect("stone").properties.is_empty());
    }
}
