use crate::{BlockEntity, BlockEntityKind, ItemStack};
use horizon_nbt::{NamedTag, NbtTag};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct KindInfo {
    pub kind: BlockEntityKind,
    pub numeric_id: u16,
    pub nbt_id: &'static str,
    pub slots: usize,
    pub container: bool,
}

/// Static registry of block-entity kinds with stable numeric and NBT ids.
///
/// The numeric id is what Horizon persists; the NBT id is what 1.20.1 writes.
/// Stable ids are append-only and covered by a golden test.
pub struct BlockEntityRegistry;

impl BlockEntityRegistry {
    pub const fn info(kind: BlockEntityKind) -> KindInfo {
        KindInfo {
            kind,
            numeric_id: kind.numeric(),
            nbt_id: kind.nbt_id(),
            slots: kind.slot_count(),
            container: kind.has_items(),
        }
    }

    pub fn all() -> impl Iterator<Item = KindInfo> {
        BlockEntityKind::ALL.into_iter().map(Self::info)
    }

    pub fn by_numeric(id: u16) -> Option<KindInfo> {
        BlockEntityKind::from_numeric(id).ok().map(Self::info)
    }

    pub fn by_nbt_id(id: &str) -> Option<KindInfo> {
        BlockEntityKind::from_nbt_id(id).ok().map(Self::info)
    }

    pub fn encode(entity: &BlockEntity) -> Vec<u8> {
        entity.to_bytes()
    }

    pub fn decode(bytes: &[u8]) -> Result<BlockEntity, crate::BeError> {
        BlockEntity::from_bytes(bytes)
    }

    pub fn decode_many<'a>(
        blobs: impl IntoIterator<Item = &'a [u8]>,
    ) -> Result<Vec<BlockEntity>, crate::BeError> {
        blobs.into_iter().map(Self::decode).collect()
    }

    /// Builds a canonical empty container, useful for spawners and tests.
    pub fn empty(kind: BlockEntityKind, pos: horizon_core::BlockPos) -> BlockEntity {
        BlockEntity::new(kind, pos)
    }
}

/// Serialises a set of block entities as one NBT list, sorted by position.
/// Used by the per-region save store and by the KILL -9 probe.
pub fn encode_region_snapshot(entities: &[BlockEntity]) -> NamedTag {
    let mut sorted: Vec<&BlockEntity> = entities.iter().collect();
    sorted.sort_by(|a, b| a.pos.cmp(&b.pos).then_with(|| a.kind.cmp(&b.kind)));
    let list = sorted
        .into_iter()
        .map(|entity| entity.to_nbt().tag)
        .collect::<Vec<_>>();
    NamedTag::root(NbtTag::compound([
        ("format", NbtTag::Int(1)),
        ("block_entities", NbtTag::List(list)),
    ]))
}

pub fn decode_region_snapshot(named: &NamedTag) -> Result<Vec<BlockEntity>, crate::BeError> {
    let list = named
        .tag
        .get_list("block_entities")
        .ok_or(crate::BeError::MissingField("block_entities"))?;
    list.iter()
        .map(|tag| BlockEntity::from_nbt(&NamedTag::root(tag.clone())))
        .collect()
}

/// Round-trips an item through its NBT form; used by inventory/chest transfer.
pub fn round_trip_item(item: &ItemStack) -> Result<ItemStack, crate::BeError> {
    ItemStack::from_nbt(&item.to_nbt())
}
