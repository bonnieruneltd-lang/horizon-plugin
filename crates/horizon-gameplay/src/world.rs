use horizon_core::{region_of_block, BlockPos, Direction, RegionId};
use std::collections::BTreeMap;

/// Block access for gameplay rules. `None` is air. Region queries let every
/// search stop at a region boundary, so a rule never mutates another region.
pub trait GameplayWorld {
    fn block_at(&self, pos: BlockPos) -> Option<&str>;
    fn set_block(&mut self, pos: BlockPos, block: Option<&str>);
    /// Non-air blocks in an inclusive box, restricted to `region`. Implementations
    /// should use their storage index rather than probing every coordinate.
    fn blocks_in_box(
        &self,
        region: RegionId,
        min: BlockPos,
        max: BlockPos,
    ) -> Vec<(BlockPos, &str)>;
    fn is_player_placed(&self, _pos: BlockPos) -> bool {
        false
    }
    fn set_player_placed(&mut self, _pos: BlockPos, _player_placed: bool) {}
    fn region_of(&self, pos: BlockPos) -> RegionId;
    fn is_region_loaded(&self, region: RegionId) -> bool;
    fn current_tick(&self) -> u64;
}

/// Deterministic headless world used by the unit/integration tests and the
/// benchmark harness. Region boundaries are 512 blocks (32 chunks).
#[derive(Debug, Clone)]
pub struct TestWorld {
    regions_x: u32,
    blocks: BTreeMap<BlockPos, WorldBlock>,
    loaded: std::collections::BTreeSet<RegionId>,
    tick: u64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WorldBlock {
    pub id: String,
    pub player_placed: bool,
}

impl Default for TestWorld {
    fn default() -> Self {
        Self::new(8)
    }
}

impl TestWorld {
    pub fn new(regions_x: u32) -> Self {
        Self {
            regions_x,
            blocks: BTreeMap::new(),
            loaded: std::collections::BTreeSet::new(),
            tick: 0,
        }
    }

    pub fn load_region(&mut self, region: RegionId) {
        self.loaded.insert(region);
    }

    pub fn set(&mut self, pos: BlockPos, id: impl Into<String>) {
        self.blocks.insert(
            pos,
            WorldBlock {
                id: id.into(),
                player_placed: false,
            },
        );
    }

    pub fn set_player_placed_block(&mut self, pos: BlockPos, id: impl Into<String>) {
        self.blocks.insert(
            pos,
            WorldBlock {
                id: id.into(),
                player_placed: true,
            },
        );
    }

    pub fn remove(&mut self, pos: BlockPos) {
        self.blocks.remove(&pos);
    }

    pub fn get(&self, pos: BlockPos) -> Option<&str> {
        self.blocks.get(&pos).map(|block| block.id.as_str())
    }

    pub fn blocks(&self) -> &BTreeMap<BlockPos, WorldBlock> {
        &self.blocks
    }

    pub fn set_tick(&mut self, tick: u64) {
        self.tick = tick;
    }

    pub fn count(&self, id: &str) -> usize {
        self.blocks.values().filter(|block| block.id == id).count()
    }

    pub fn player_placed_count(&self) -> usize {
        self.blocks
            .values()
            .filter(|block| block.player_placed)
            .count()
    }
}

impl GameplayWorld for TestWorld {
    fn block_at(&self, pos: BlockPos) -> Option<&str> {
        self.get(pos)
    }

    fn set_block(&mut self, pos: BlockPos, block: Option<&str>) {
        match block {
            Some(id) => self.set(pos, id),
            None => self.remove(pos),
        }
    }

    fn is_player_placed(&self, pos: BlockPos) -> bool {
        self.blocks
            .get(&pos)
            .is_some_and(|block| block.player_placed)
    }

    fn blocks_in_box(
        &self,
        region: RegionId,
        min: BlockPos,
        max: BlockPos,
    ) -> Vec<(BlockPos, &str)> {
        self.blocks
            .range(min..=max)
            .filter(|(pos, _)| self.region_of(**pos) == region)
            .map(|(pos, block)| (*pos, block.id.as_str()))
            .collect()
    }

    fn set_player_placed(&mut self, pos: BlockPos, player_placed: bool) {
        if let Some(block) = self.blocks.get_mut(&pos) {
            block.player_placed = player_placed;
        }
    }

    fn region_of(&self, pos: BlockPos) -> RegionId {
        region_of_block(pos.x, pos.z, self.regions_x)
    }

    fn is_region_loaded(&self, region: RegionId) -> bool {
        self.loaded.contains(&region)
    }

    fn current_tick(&self) -> u64 {
        self.tick
    }
}

pub fn is_log(id: &str) -> bool {
    let id = id.strip_prefix("minecraft:").unwrap_or(id);
    id.ends_with("_log") || id.ends_with("_wood") || id.ends_with("_stem")
}

pub fn is_leaves(id: &str) -> bool {
    let id = id.strip_prefix("minecraft:").unwrap_or(id);
    id.ends_with("_leaves")
}

/// Face neighbours in vanilla expansion order: N, E, S, W, DOWN, UP.
pub(crate) fn neighbours(pos: BlockPos) -> [BlockPos; 6] {
    Direction::EXPANSION_ORDER.map(|direction| pos.offset(direction))
}
