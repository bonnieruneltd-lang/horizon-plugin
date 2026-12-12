use thiserror::Error;

#[derive(Debug, Error)]
pub enum BeError {
    #[error("unknown stable block-entity type id {0}")]
    UnknownNumericId(u16),
    #[error("unknown block-entity id `{0}`")]
    UnknownBlockEntityId(String),
    #[error("missing required NBT field `{0}`")]
    MissingField(&'static str),
    #[error("wrong NBT type for `{0}`")]
    WrongType(&'static str),
    #[error("item count must be in 1..=127, got {0}")]
    InvalidCount(i32),
    #[error("slot {slot} out of range for {kind:?} (capacity {capacity})")]
    SlotOutOfRange {
        slot: u8,
        capacity: usize,
        kind: crate::BlockEntityKind,
    },
    #[error("nbt error: {0}")]
    Nbt(#[from] horizon_nbt::NbtError),
    #[error("block entity id mismatch: expected {expected}, got {got}")]
    KindMismatch { expected: String, got: String },
    #[error("duplicate slot {0} in Items list")]
    DuplicateSlot(u8),
}
