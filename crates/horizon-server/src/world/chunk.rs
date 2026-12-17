//! Chunk columns and the protocol-763 `Chunk Data and Update Light` payload.
//!
//! ```text
//! VarInt packet id      from `horizon_ui::proto::clientbound::CHUNK_DATA`
//! Int chunk x, Int z
//! NBT heightmaps        network NBT: four packed long arrays
//! VarInt size, bytes    one section per 16 blocks of column height
//! VarInt count          block entities: packed XZ (u8), Y (Short), type, NBT
//! Boolean trust edges   } see [`crate::world::light`]
//! 4 x BitSet, arrays    }
//! ```
//!
//! The section count is **not on the wire**: a 763 client derives it from the
//! height of the dimension in its registry, so the decoder is given a
//! [`ColumnLayout`] and the encoder writes exactly `layout.section_count()`
//! sections. [`ColumnLayout::OVERWORLD`] is the real overworld column
//! (min_y = -64, 24 sections), which is what the Join Game dimension must declare
//! for a client to read these packets.
//!
//! The block-entity `type` is a registry id this module deliberately does not
//! interpret: the vanilla block-entity-type mapping arrives with the
//! block-entity adapters (I3), and inventing a number here would ship bytes a
//! client resolves to the wrong block entity. The encoder is id-agnostic, and the
//! data compound is written verbatim — adding the `id`/`x`/`y`/`z` keys a client
//! expects is the block-entity adapter's job.

use super::heightmap::Heightmaps;
use super::light::LightData;
use super::palette::PalettePolicy;
use super::reader::Reader;
use super::section::{ChunkSection, SECTION_EDGE};
use super::WorldError;
use crate::net::state::ClientboundId;
use horizon_core::wire::VarInt;
use horizon_nbt::{NamedTag, NbtTag};

/// The highest number of sections a column layout may declare.
pub const MAX_SECTIONS: usize = 512;

/// A column's vertical extent: `min_y` and a height that is a multiple of 16.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ColumnLayout {
    /// Lowest block y, a multiple of 16.
    pub min_y: i32,
    /// Column height in blocks, a multiple of 16.
    pub height: i32,
}

impl ColumnLayout {
    /// The vanilla overworld column: y -64..=319, 24 sections, 26 light
    /// sections.
    pub const OVERWORLD: Self = Self {
        min_y: -64,
        height: 384,
    };

    /// Validates and builds a layout.
    pub fn new(min_y: i32, height: i32) -> Result<Self, WorldError> {
        let bad = WorldError::BadLayout { min_y, height };
        if height <= 0
            || height % SECTION_EDGE as i32 != 0
            || height as usize / SECTION_EDGE > MAX_SECTIONS
        {
            return Err(bad);
        }
        if min_y.rem_euclid(SECTION_EDGE as i32) != 0 {
            return Err(bad);
        }
        if i64::from(min_y) + i64::from(height) - 1 > i64::from(i16::MAX)
            || min_y < i32::from(i16::MIN)
        {
            return Err(bad);
        }
        Ok(Self { min_y, height })
    }

    /// Block sections in the column.
    pub const fn section_count(&self) -> usize {
        self.height as usize / SECTION_EDGE
    }

    /// Light sections: the block sections plus one below and one above.
    pub const fn light_section_count(&self) -> usize {
        self.section_count() + 2
    }

    /// Highest block y in the column.
    pub const fn max_y(&self) -> i32 {
        self.min_y + self.height - 1
    }

    /// Light section index for a block section index.
    pub const fn light_index(&self, section: usize) -> usize {
        section + 1
    }
}

/// One block entity in the chunk packet's block-entity array.
#[derive(Debug, Clone, PartialEq)]
pub struct BlockEntity {
    /// Packed chunk-relative X and Z: `x | z << 4`.
    pub packed_xz: u8,
    /// Absolute block y.
    pub y: i16,
    /// Block-entity type id, opaque to this codec (see the module docs).
    pub kind: i32,
    /// The block entity's data compound, written as a network NBT tag.
    pub data: NbtTag,
}

impl BlockEntity {
    /// Builds an entry, validating the chunk-relative coordinates and the y
    /// range.
    pub fn new(x: u8, z: u8, y: i32, kind: i32, data: NbtTag) -> Result<Self, WorldError> {
        if x as usize >= SECTION_EDGE
            || z as usize >= SECTION_EDGE
            || y < i32::from(i16::MIN)
            || y > i32::from(i16::MAX)
        {
            return Err(WorldError::OutOfBounds {
                x: i32::from(x),
                y,
                z: i32::from(z),
            });
        }
        Ok(Self {
            packed_xz: x | (z << 4),
            y: y as i16,
            kind,
            data,
        })
    }

    /// Chunk-relative x.
    pub const fn x(&self) -> u8 {
        self.packed_xz & 0x0F
    }

    /// Chunk-relative z.
    pub const fn z(&self) -> u8 {
        self.packed_xz >> 4
    }
}

/// A whole chunk column: sections, block entities and light.
#[derive(Debug, Clone, PartialEq)]
pub struct ChunkColumn {
    /// Chunk x.
    pub x: i32,
    /// Chunk z.
    pub z: i32,
    /// Vertical extent this column was built for.
    pub layout: ColumnLayout,
    sections: Vec<ChunkSection>,
    block_entities: Vec<BlockEntity>,
    light: LightData,
}

impl ChunkColumn {
    /// An all-air column with no light data.
    pub fn new(x: i32, z: i32, layout: ColumnLayout) -> Self {
        Self {
            x,
            z,
            layout,
            sections: vec![ChunkSection::empty(); layout.section_count()],
            block_entities: Vec::new(),
            light: LightData::dark(layout.light_section_count()),
        }
    }

    /// The block sections, lowest first.
    pub fn sections(&self) -> &[ChunkSection] {
        &self.sections
    }

    /// The block sections, lowest first, for building a column.
    pub fn sections_mut(&mut self) -> &mut [ChunkSection] {
        &mut self.sections
    }

    /// One section by index (0 = the bottom of the column).
    pub fn section(&self, index: usize) -> Option<&ChunkSection> {
        self.sections.get(index)
    }

    /// One section by index, mutably.
    pub fn section_mut(&mut self, index: usize) -> Option<&mut ChunkSection> {
        self.sections.get_mut(index)
    }

    /// Block entities in packet order.
    pub fn block_entities(&self) -> &[BlockEntity] {
        &self.block_entities
    }

    /// Block entities for region-owner updates.
    pub fn block_entities_mut(&mut self) -> &mut [BlockEntity] {
        &mut self.block_entities
    }

    /// Appends a block entity.
    pub fn push_block_entity(&mut self, entity: BlockEntity) {
        self.block_entities.push(entity);
    }

    /// The column's light.
    pub fn light(&self) -> &LightData {
        &self.light
    }

    /// The column's light, mutably.
    pub fn light_mut(&mut self) -> &mut LightData {
        &mut self.light
    }

    /// Heightmaps recomputed from the current sections.
    pub fn heightmaps(&self) -> Heightmaps {
        Heightmaps::from_sections(&self.sections)
    }

    /// Chunk-relative x/z and absolute y -> section index and local y.
    fn split(&self, x: i32, y: i32, z: i32) -> Result<(usize, usize), WorldError> {
        if !(0..SECTION_EDGE as i32).contains(&x)
            || !(0..SECTION_EDGE as i32).contains(&z)
            || y < self.layout.min_y
            || y > self.layout.max_y()
        {
            return Err(WorldError::OutOfBounds { x, y, z });
        }
        let relative = (y - self.layout.min_y) as usize;
        Ok((relative / SECTION_EDGE, relative % SECTION_EDGE))
    }

    /// Reads a block state at a chunk-relative x/z and an absolute y.
    pub fn block_at(&self, x: i32, y: i32, z: i32) -> Result<u32, WorldError> {
        let (section, local) = self.split(x, y, z)?;
        Ok(self.sections[section].get(x as usize, local, z as usize))
    }

    /// Writes a block state at a chunk-relative x/z and an absolute y.
    pub fn set_block(&mut self, x: i32, y: i32, z: i32, id: u32) -> Result<(), WorldError> {
        let (section, local) = self.split(x, y, z)?;
        self.sections[section].set(x as usize, local, z as usize, id);
        Ok(())
    }

    /// Sets the single biome id of one section.
    pub fn set_biome(&mut self, section: usize, biome: u32) -> Result<(), WorldError> {
        match self.sections.get_mut(section) {
            Some(section) => {
                section.set_biome(biome);
                Ok(())
            }
            None => Err(WorldError::SectionCount {
                expected: self.sections.len(),
                actual: section,
            }),
        }
    }

    fn check_sections(&self, count: usize) -> Result<(), WorldError> {
        if count != self.sections.len() {
            return Err(WorldError::SectionCount {
                expected: self.sections.len(),
                actual: count,
            });
        }
        Ok(())
    }
}

/// Encodes a whole `Chunk Data and Update Light` payload: the packet id from the
/// UI crate's table, then the body.
pub fn encode_chunk_data(id: ClientboundId, chunk: &ChunkColumn) -> Result<Vec<u8>, WorldError> {
    let mut out = Vec::with_capacity(16 * 1024);
    VarInt::new(id.0).write_to(&mut out);
    write_body(chunk, None, &mut out)?;
    Ok(out)
}

/// Encodes only the body, with [`PalettePolicy::Auto`] for every section.
pub fn encode_chunk_data_body(chunk: &ChunkColumn) -> Result<Vec<u8>, WorldError> {
    let mut out = Vec::new();
    write_body(chunk, None, &mut out)?;
    Ok(out)
}

/// Encodes only the body with one explicit palette policy per section.
///
/// The world-model golden uses this to pin a wire form `Auto` would never pick
/// (Horizon's registry cannot overflow an 8-bit palette). Callers encoding a
/// client stream also pass their policy set explicitly. `policies` must have
/// one entry per section.
pub fn encode_chunk_data_body_with(
    chunk: &ChunkColumn,
    policies: &[PalettePolicy],
) -> Result<Vec<u8>, WorldError> {
    let mut out = Vec::new();
    write_body(chunk, Some(policies), &mut out)?;
    Ok(out)
}

/// Decodes a payload produced by [`encode_chunk_data`], verifying the packet id,
/// the heightmaps, the non-air counts and the light masks.
pub fn decode_chunk_data(
    id: ClientboundId,
    layout: ColumnLayout,
    payload: &[u8],
) -> Result<ChunkColumn, WorldError> {
    let mut reader = Reader::new(payload);
    let packet_id = reader.var_int()?;
    if packet_id != id.0 {
        return Err(WorldError::WrongPacketId {
            expected: id.0,
            actual: packet_id,
        });
    }
    let x = reader.i32()?;
    let z = reader.i32()?;
    let received = read_heightmaps(&mut reader, layout.height)?;

    let size = reader.var_int()?;
    if size < 0 {
        return Err(WorldError::NegativeLength {
            field: "section data size",
            value: size,
        });
    }
    let data = reader.take(size as usize)?;
    let mut sections_reader = Reader::new(data);
    let mut sections = Vec::with_capacity(layout.section_count());
    for _ in 0..layout.section_count() {
        sections.push(ChunkSection::read(&mut sections_reader)?);
    }
    sections_reader.finish()?;

    let mut column = ChunkColumn {
        x,
        z,
        layout,
        sections,
        block_entities: Vec::new(),
        light: LightData::dark(layout.light_section_count()),
    };
    if column.heightmaps() != received {
        return Err(WorldError::HeightmapMismatch);
    }

    // The count is bounded by the remaining input, not by an allocation: each
    // entry needs at least five bytes, and a hostile huge count fails on the
    // first read.
    let entities = reader.var_int()?;
    if entities < 0 {
        return Err(WorldError::NegativeLength {
            field: "block entity count",
            value: entities,
        });
    }
    for _ in 0..entities {
        let packed_xz = reader.u8()?;
        let y = reader.i16()?;
        let kind = reader.var_int()?;
        let data = read_nbt(&mut reader)?;
        column.block_entities.push(BlockEntity {
            packed_xz,
            y,
            kind,
            data,
        });
    }
    column.light = LightData::read(&mut reader, layout.light_section_count())?;
    reader.finish()?;
    Ok(column)
}

fn write_body(
    chunk: &ChunkColumn,
    policies: Option<&[PalettePolicy]>,
    out: &mut Vec<u8>,
) -> Result<(), WorldError> {
    if let Some(policies) = policies {
        chunk.check_sections(policies.len())?;
    }
    out.extend_from_slice(&chunk.x.to_be_bytes());
    out.extend_from_slice(&chunk.z.to_be_bytes());
    let heightmaps = chunk.heightmaps();
    let tag = heightmaps.to_nbt(chunk.layout.height);
    out.extend_from_slice(&horizon_nbt::to_bytes(&NamedTag::root(tag)));

    let mut data = Vec::new();
    for (index, section) in chunk.sections.iter().enumerate() {
        let policy = policies.map_or(PalettePolicy::Auto, |policies| policies[index]);
        section.write(policy, &mut data)?;
    }
    VarInt::new(data.len() as i32).write_to(out);
    out.extend_from_slice(&data);

    VarInt::new(chunk.block_entities.len() as i32).write_to(out);
    for entity in &chunk.block_entities {
        out.push(entity.packed_xz);
        out.extend_from_slice(&entity.y.to_be_bytes());
        VarInt::new(entity.kind).write_to(out);
        out.extend_from_slice(&horizon_nbt::to_bytes(&NamedTag::root(entity.data.clone())));
    }
    chunk.light.write(out)
}

fn read_heightmaps(reader: &mut Reader<'_>, height: i32) -> Result<Heightmaps, WorldError> {
    let tag = read_nbt(reader)?;
    Heightmaps::from_nbt(&tag, height)
}

fn read_nbt(reader: &mut Reader<'_>) -> Result<NbtTag, WorldError> {
    let mut cursor = std::io::Cursor::new(reader.rest());
    let named =
        horizon_nbt::read_named(&mut cursor).map_err(|error| WorldError::Nbt(error.to_string()))?;
    let consumed = cursor.position() as usize;
    reader.advance(consumed)?;
    if !named.name.is_empty() {
        return Err(WorldError::Nbt(format!(
            "root tag has a name ({:?}), expected the unnamed network form",
            named.name
        )));
    }
    Ok(named.tag)
}
