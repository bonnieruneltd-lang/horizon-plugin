//! 1.20.1 block-entity registry and NBT codec.
//!
//! Every container type has a stable numeric id and a byte-stable NBT codec.
//! Unknown fields and unknown item-level fields are preserved so that a
//! save/load/restart cycle cannot mutate stacks.

mod container;
mod error;
mod item;
mod kind;
mod registry;

pub use container::{BlockEntity, BrewingState, FurnaceState};
pub use error::BeError;
pub use item::ItemStack;
pub use kind::BlockEntityKind;
pub use registry::{
    decode_region_snapshot, encode_region_snapshot, round_trip_item, BlockEntityRegistry, KindInfo,
};
