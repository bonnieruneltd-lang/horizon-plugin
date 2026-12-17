//! World model for protocol 763 (**I2a**): block registry, 16³ palette
//! sections, chunk columns and the `Chunk Data and Update Light` payload.
//!
//! This slice is deliberately socket-free: it turns a world model into the exact
//! bytes a 763 client parses and back again. Join Game, chunk streaming and
//! movement are **I2b**; nothing here opens a connection, spawns a task or
//! touches a region.
//!
//! ```text
//! registry  id (= air 0) -> name + minimal properties, both-way lookup
//! palette   protocol-763 paletted container: single (0 bits), indirect
//!           (4..=8 bits), direct (9..=15 bits); bit-packed longs that never
//!           cross a long boundary
//! section   one 16³ block section + its uniform biome container
//! heightmap MOTION_BLOCKING / MOTION_BLOCKING_NO_LEAVES / OCEAN_FLOOR /
//!           WORLD_SURFACE as the
//!           packed long arrays the chunk packet carries as NBT
//! light     trust edges, the four bitsets and the 2048-byte nibble arrays
//! chunk     x/z, heightmaps, sections, block entities, light -> Chunk Data
//! ```
//!
//! ## What the ids in here are, and are not
//!
//! [`registry::BlockState`] ids are **Horizon's** stable registry ids, not
//! vanilla's global block-state ids. A 763 client resolves every value in a
//! paletted container against its own block-state registry, so a chunk encoded
//! with Horizon ids is byte-correct but renders wrong blocks. [`vanilla`] is the
//! one-way `Horizon id -> vanilla 763 state id` adapter used only on the
//! client-encode path (`vanilla::client_column`); the world model, the codec and
//! the I2a golden byte traces keep Horizon ids. A missing mapping is an error.
//! Biomes are positions in the *dynamic* biome registry the Join Game packet
//! declares, so I2b declares the fixture's biome at the index
//! [`fixture::TEST_BIOME`] uses.
//!
//! ## Invariants
//!
//! - No global mutable state: a [`chunk::ChunkColumn`] is owned by whoever
//!   builds it, and the registry is an immutable table.
//! - Every decoder is bounded and allocation-free before its length check: a
//!   hostile bits-per-entry, palette length, data-array length or light mask is
//!   refused with an error, never a panic and never a remote OOM.
//! - Encoders are deterministic: palette order is first-seen, compounds are
//!   `BTreeMap`-ordered, so the same column always produces the same bytes.

mod reader;

pub mod chunk;
pub mod fixture;
pub mod heightmap;
pub mod light;
pub mod palette;
pub mod player_inventory;
pub mod registry;
pub mod section;
pub mod store;
pub mod vanilla;

use horizon_core::wire::WireError;
use thiserror::Error;

/// A rejected world-model or chunk-payload field.
///
/// Every variant is reachable from untrusted bytes except the writer-side ones
/// named in their docs; none of them panics.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum WorldError {
    #[error("{container}: bits per entry {bits} is not 0 or in {min_indirect}..={max_bits}")]
    BitsPerEntry {
        container: &'static str,
        bits: u8,
        min_indirect: u8,
        max_bits: u8,
    },
    #[error("{container}: {len}-entry palette does not fit {bits} bits per entry")]
    PaletteTooLong {
        container: &'static str,
        len: usize,
        bits: u8,
    },
    #[error("{container}: palette is empty")]
    EmptyPalette { container: &'static str },
    #[error("{container}: palette entry {value} is negative")]
    NegativePaletteEntry { container: &'static str, value: i32 },
    #[error("{container}: data array has {actual} longs, expected {expected}")]
    DataLength {
        container: &'static str,
        expected: usize,
        actual: usize,
    },
    #[error("{container}: value {index} is outside the {len}-entry palette")]
    PaletteIndex {
        container: &'static str,
        index: u32,
        len: usize,
    },
    #[error("{container}: single-value container carries {longs} longs, expected 0")]
    SingleValueData {
        container: &'static str,
        longs: usize,
    },
    #[error("{container}: {actual} entries, expected {expected}")]
    EntryCount {
        container: &'static str,
        expected: usize,
        actual: usize,
    },
    #[error("block state id {value} does not fit {bits} bits per entry")]
    ValueTooWide { value: u32, bits: u8 },
    #[error("block state id {value} does not fit a protocol VarInt")]
    ValueTooLarge { value: u32 },
    #[error("section declares {declared} non-air blocks but holds {actual}")]
    NonAirMismatch { declared: u16, actual: u16 },
    #[error("column layout min_y {min_y} / height {height} is not a 16-aligned column")]
    BadLayout { min_y: i32, height: i32 },
    #[error("column has {actual} sections, layout needs {expected}")]
    SectionCount { expected: usize, actual: usize },
    #[error("{x}/{y}/{z} is outside the column")]
    OutOfBounds { x: i32, y: i32, z: i32 },
    #[error("light section index {index} is outside the {count}-section light array")]
    LightIndex { index: usize, count: usize },
    #[error("light array is {actual} bytes, expected {expected}")]
    LightLength { expected: usize, actual: usize },
    #[error("light mask sets bit {bit}, outside the {count}-section light array")]
    LightMaskBit { bit: usize, count: usize },
    #[error("light section {index} is in both a light mask and an empty mask")]
    LightMaskOverlap { index: usize },
    #[error("light mask declares {declared} longs, more than the {max} the column needs")]
    LightMaskLength { declared: usize, max: usize },
    #[error("heightmap {name}: {detail}")]
    Heightmap { name: &'static str, detail: String },
    #[error("heightmap in the chunk packet does not match the encoded sections")]
    HeightmapMismatch,
    #[error("chunk packet id {actual:#04x} is not the expected {expected:#04x}")]
    WrongPacketId { expected: i32, actual: i32 },
    #[error("{field}: declared length {value} is negative")]
    NegativeLength { field: &'static str, value: i32 },
    #[error("block id {id} is not in the registry")]
    UnknownBlock { id: u32 },
    #[error("block id {id} has no vanilla 763 state mapping (refusing to send air)")]
    NoVanillaMapping { id: u32 },
    #[error("payload is truncated: {needed} bytes needed, {available} available")]
    Truncated { needed: usize, available: usize },
    #[error("{0} trailing bytes after the chunk data payload")]
    TrailingBytes(usize),
    #[error("NBT: {0}")]
    Nbt(String),
    #[error(transparent)]
    Wire(#[from] WireError),
}
