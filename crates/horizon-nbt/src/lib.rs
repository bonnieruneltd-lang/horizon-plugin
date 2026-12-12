//! Binary NBT codec for Minecraft 1.20.1 (Java edition).
//!
//! Clean-room implementation of the documented NBT format: big-endian
//! numeric payloads, Java *modified* UTF-8 strings, and deterministic
//! compound ordering (BTreeMap) so that re-encoding a decoded value is
//! byte-stable. Unknown fields survive a decode/encode round trip.

mod codec;
mod error;
mod tag;

pub use codec::{from_bytes, read_gzip, read_named, to_bytes, write_gzip, write_named};
pub use error::NbtError;
pub use tag::{NamedTag, NbtTag, TAG_COMPOUND, TAG_END};
