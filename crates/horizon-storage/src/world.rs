use horizon_blockentity::{BlockEntity, BlockEntityKind};
use horizon_core::{region_of_block, BlockPos, Direction, RegionId};
use std::collections::{BTreeMap, BTreeSet};

/// The block kinds relevant to pushable storage. Anything else is represented
/// by `Solid` (a generic pushable full block) or `Immovable`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum BlockKind {
    Air,
    Solid,
    Replaceable,
    Immovable,
    Chest,
    TrappedChest,
    Barrel,
    ShulkerBox,
    Hopper,
    Dropper,
    Dispenser,
    Furnace,
    BlastFurnace,
    Smoker,
}

impl BlockKind {
    pub const fn is_replaceable(self) -> bool {
        matches!(self, BlockKind::Air | BlockKind::Replaceable)
    }

    pub const fn is_pushable(self) -> bool {
        !matches!(self, BlockKind::Air | BlockKind::Immovable)
    }

    pub const fn is_chest(self) -> bool {
        matches!(self, BlockKind::Chest | BlockKind::TrappedChest)
    }

    pub const fn is_container(self) -> bool {
        self.be_kind().is_some()
    }

    pub const fn be_kind(self) -> Option<BlockEntityKind> {
        Some(match self {
            BlockKind::Chest => BlockEntityKind::Chest,
            BlockKind::TrappedChest => BlockEntityKind::TrappedChest,
            BlockKind::Barrel => BlockEntityKind::Barrel,
            BlockKind::ShulkerBox => BlockEntityKind::ShulkerBox,
            BlockKind::Hopper => BlockEntityKind::Hopper,
            BlockKind::Dropper => BlockEntityKind::Dropper,
            BlockKind::Dispenser => BlockEntityKind::Dispenser,
            BlockKind::Furnace => BlockEntityKind::Furnace,
            BlockKind::BlastFurnace => BlockEntityKind::BlastFurnace,
            BlockKind::Smoker => BlockEntityKind::Smoker,
            _ => return None,
        })
    }

    pub const fn from_be_kind(kind: BlockEntityKind) -> Option<Self> {
        Some(match kind {
            BlockEntityKind::Chest => BlockKind::Chest,
            BlockEntityKind::TrappedChest => BlockKind::TrappedChest,
            BlockEntityKind::Barrel => BlockKind::Barrel,
            BlockEntityKind::ShulkerBox => BlockKind::ShulkerBox,
            BlockEntityKind::Hopper => BlockKind::Hopper,
            BlockEntityKind::Dropper => BlockKind::Dropper,
            BlockEntityKind::Dispenser => BlockKind::Dispenser,
            BlockEntityKind::Furnace => BlockKind::Furnace,
            BlockEntityKind::BlastFurnace => BlockKind::BlastFurnace,
            BlockEntityKind::Smoker => BlockKind::Smoker,
            _ => return None,
        })
    }
}

/// World access required by the piston move pipeline. All mutators are
/// infallible: validation guarantees they cannot fail, which keeps the move
/// atomic. Implementations must remove the block entity in `clear_block`.
///
/// For a cross-region move under `cross_region_move = "allow"`, the caller
/// must already own both region locks, acquired in ascending `RegionId` order,
/// and must not hold them across an `await`; the pipeline itself is synchronous.
pub trait PistonWorld {
    fn block(&self, pos: BlockPos) -> BlockKind;
    fn block_entity(&self, pos: BlockPos) -> Option<&BlockEntity>;
    fn region_of(&self, pos: BlockPos) -> RegionId;
    fn is_region_loaded(&self, region: RegionId) -> bool;

    /// Entities (minecarts, players, item frames) blocking a destination.
    fn has_blocking_entity(&self, _pos: BlockPos) -> bool {
        false
    }

    fn clear_block(&mut self, pos: BlockPos);
    fn place_block(&mut self, pos: BlockPos, kind: BlockKind);
    fn restore_block_entity(&mut self, pos: BlockPos, entity: BlockEntity);
    fn notify_neighbour(&mut self, pos: BlockPos, direction: Direction);
    fn mark_region_dirty(&mut self, region: RegionId);
}

/// Deterministic in-memory world used by the acceptance tests and benchmark.
/// Region boundaries are 512 blocks (32 chunks), as in `horizon-core`.
#[derive(Debug, Clone)]
pub struct MemoryWorld {
    regions_x: u32,
    blocks: BTreeMap<BlockPos, BlockKind>,
    entities: BTreeMap<BlockPos, BlockEntity>,
    loaded: BTreeSet<RegionId>,
    blocking_entities: BTreeSet<BlockPos>,
    notifications: Vec<(BlockPos, Direction)>,
    dirty: BTreeSet<RegionId>,
}

impl Default for MemoryWorld {
    fn default() -> Self {
        Self::new(8)
    }
}

impl MemoryWorld {
    pub fn new(regions_x: u32) -> Self {
        Self {
            regions_x,
            blocks: BTreeMap::new(),
            entities: BTreeMap::new(),
            loaded: BTreeSet::new(),
            blocking_entities: BTreeSet::new(),
            notifications: Vec::new(),
            dirty: BTreeSet::new(),
        }
    }

    pub fn load_region(&mut self, region: RegionId) {
        self.loaded.insert(region);
    }

    pub fn set_loaded(&mut self, region: RegionId, loaded: bool) {
        if loaded {
            self.loaded.insert(region);
        } else {
            self.loaded.remove(&region);
        }
    }

    pub fn set_block(&mut self, pos: BlockPos, kind: BlockKind) {
        self.blocks.insert(pos, kind);
    }

    /// Inserts a container block and its block entity. The block kind is
    /// derived from the entity kind; unsupported entity kinds are placed on a
    /// solid block so the pipeline can refuse them.
    pub fn insert_container(&mut self, pos: BlockPos, entity: BlockEntity) {
        let kind = BlockKind::from_be_kind(entity.kind).unwrap_or(BlockKind::Solid);
        self.blocks.insert(pos, kind);
        self.entities.insert(pos, entity);
    }

    pub fn add_blocking_entity(&mut self, pos: BlockPos) {
        self.blocking_entities.insert(pos);
    }

    pub fn entities(&self) -> &BTreeMap<BlockPos, BlockEntity> {
        &self.entities
    }

    pub fn blocks(&self) -> &BTreeMap<BlockPos, BlockKind> {
        &self.blocks
    }

    pub fn notifications(&self) -> &[(BlockPos, Direction)] {
        &self.notifications
    }

    pub fn dirty_regions(&self) -> Vec<RegionId> {
        self.dirty.iter().copied().collect()
    }

    pub fn entity_count(&self) -> usize {
        self.entities.len()
    }

    pub fn chest_count(&self) -> usize {
        self.blocks.values().filter(|kind| kind.is_chest()).count()
    }
}

impl PistonWorld for MemoryWorld {
    fn block(&self, pos: BlockPos) -> BlockKind {
        self.blocks.get(&pos).copied().unwrap_or(BlockKind::Air)
    }

    fn block_entity(&self, pos: BlockPos) -> Option<&BlockEntity> {
        self.entities.get(&pos)
    }

    fn region_of(&self, pos: BlockPos) -> RegionId {
        region_of_block(pos.x, pos.z, self.regions_x)
    }

    fn is_region_loaded(&self, region: RegionId) -> bool {
        self.loaded.contains(&region)
    }

    fn has_blocking_entity(&self, pos: BlockPos) -> bool {
        self.blocking_entities.contains(&pos)
    }

    fn clear_block(&mut self, pos: BlockPos) {
        self.blocks.remove(&pos);
        self.entities.remove(&pos);
    }

    fn place_block(&mut self, pos: BlockPos, kind: BlockKind) {
        self.blocks.insert(pos, kind);
        self.entities.remove(&pos);
    }

    fn restore_block_entity(&mut self, pos: BlockPos, entity: BlockEntity) {
        self.entities.insert(pos, entity);
    }

    fn notify_neighbour(&mut self, pos: BlockPos, direction: Direction) {
        self.notifications.push((pos, direction));
    }

    fn mark_region_dirty(&mut self, region: RegionId) {
        self.dirty.insert(region);
    }
}
