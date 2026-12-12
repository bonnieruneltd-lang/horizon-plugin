use crate::world::BlockKind;
use horizon_blockentity::BlockEntityKind;
use horizon_core::{BlockPos, RegionId};
use thiserror::Error;

/// Why a piston move was refused. A refusal is returned before any world
/// mutation, so the source chest and every stack are untouched.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum MoveRefusal {
    #[error("pushable storage is disabled by config")]
    Disabled,
    #[error("sticky piston pull is disabled by config")]
    StickyPullDenied,
    #[error("push chain exceeds the configured maximum of {max}")]
    ChainTooLong { max: usize },
    #[error("destination {pos} is occupied by a non-replaceable block")]
    OccupiedDestination { pos: BlockPos },
    #[error("destination {pos} is blocked by an entity")]
    BlockedByEntity { pos: BlockPos },
    #[error("container at {pos} has no block entity")]
    MissingBlockEntity { pos: BlockPos },
    #[error("block/entity kind mismatch at {pos}: block {block:?}, entity {entity:?}")]
    BlockEntityKindMismatch {
        pos: BlockPos,
        block: BlockKind,
        entity: BlockEntityKind,
    },
    #[error("block entity kind {kind:?} cannot be snapshotted")]
    UnsupportedBlockEntity { kind: BlockEntityKind },
    #[error("double chest half at {pos} would be split from its partner at {partner}")]
    MissingDoubleChestHalf { pos: BlockPos, partner: BlockPos },
    #[error("cross-region move from {source_region} to {destination} denied")]
    CrossRegionDenied {
        source_region: RegionId,
        destination: RegionId,
    },
    #[error("destination region {region} is not loaded")]
    UnloadedDestination { region: RegionId },
    #[error("push chain spans more than one foreign region: {regions:?}")]
    MultipleForeignRegions { regions: Vec<RegionId> },
    #[error("source block at {pos} changed while the move was deferred")]
    SourceChanged { pos: BlockPos },
}
