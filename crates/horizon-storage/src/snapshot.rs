use crate::error::MoveRefusal;
use crate::world::BlockKind;
use horizon_blockentity::{BlockEntity, BlockEntityKind};
use horizon_core::BlockPos;
use std::sync::Arc;

/// Block-entity kinds that the piston pipeline can move in this milestone.
pub const SUPPORTED_KINDS: [BlockEntityKind; 10] = [
    BlockEntityKind::Chest,
    BlockEntityKind::TrappedChest,
    BlockEntityKind::Barrel,
    BlockEntityKind::ShulkerBox,
    BlockEntityKind::Hopper,
    BlockEntityKind::Dropper,
    BlockEntityKind::Dispenser,
    BlockEntityKind::Furnace,
    BlockEntityKind::BlastFurnace,
    BlockEntityKind::Smoker,
];

pub const fn is_supported(kind: BlockEntityKind) -> bool {
    matches!(
        kind,
        BlockEntityKind::Chest
            | BlockEntityKind::TrappedChest
            | BlockEntityKind::Barrel
            | BlockEntityKind::ShulkerBox
            | BlockEntityKind::Hopper
            | BlockEntityKind::Dropper
            | BlockEntityKind::Dispenser
            | BlockEntityKind::Furnace
            | BlockEntityKind::BlastFurnace
            | BlockEntityKind::Smoker
    )
}

/// Immutable `Arc` snapshot of a container. The entity is kept whole, so
/// `restore` preserves every field (Items, CustomName, Lock, furnace timers,
/// hopper cooldown, dropper flag, shulker contents and unknown NBT). Capture
/// is a single `Arc` clone; no serialisation happens on the hot path.
#[derive(Debug, Clone)]
pub struct BlockEntitySnapshot {
    kind: BlockEntityKind,
    source: BlockPos,
    entity: Arc<BlockEntity>,
}

impl BlockEntitySnapshot {
    pub fn capture(entity: &BlockEntity) -> Result<Self, MoveRefusal> {
        if !is_supported(entity.kind) {
            return Err(MoveRefusal::UnsupportedBlockEntity { kind: entity.kind });
        }
        Ok(Self {
            kind: entity.kind,
            source: entity.pos,
            entity: Arc::new(entity.clone()),
        })
    }

    pub fn kind(&self) -> BlockEntityKind {
        self.kind
    }

    pub fn source(&self) -> BlockPos {
        self.source
    }

    pub fn entity(&self) -> &BlockEntity {
        &self.entity
    }

    /// Canonical NBT bytes for diagnostics and equality checks. This is not
    /// computed during capture, so the normal push path never pays for it.
    pub fn canonical_nbt(&self) -> Vec<u8> {
        self.entity.to_bytes()
    }

    /// Restores the exact snapshot at `destination`; only the position field
    /// changes, because the block entity now lives there.
    pub fn restore(&self, destination: BlockPos) -> BlockEntity {
        let mut entity = (*self.entity).clone();
        entity.pos = destination;
        entity
    }

    pub fn block_kind(&self) -> Option<BlockKind> {
        BlockKind::from_be_kind(self.kind)
    }

    pub fn stack_count(&self) -> usize {
        self.entity.items.len()
    }
}
