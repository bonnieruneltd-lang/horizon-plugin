//! The **play-state client**: login, compressed framing, and independent
//! decoders for the packets a 763 client needs in order to join and see a
//! chunk.
//!
//! Everything here is written from the documented protocol-763 layout, not
//! from the server's modules:
//!
//! ```text
//! handshake          id 0x00 | VarInt proto | String host | u16 port | VarInt next_state
//! Login Start        id 0x00 | String(16) name | Boolean has_uuid [ | UUID ]
//! Set Compression    id 0x03 | VarInt threshold
//! Login Success      id 0x02 | UUID | String(16) name | VarInt properties
//! compressed frame   VarInt(packet length) | VarInt(data length) | data
//!                    data length 0 means "the packet is uncompressed"
//! ```
//!
//! The play decoders enforce exact payload consumption, so a server that pads a
//! packet or writes a field in the wrong order fails the probe instead of
//! silently shifting every later field.
//!
//! Framing is strict in both directions: after `Set Compression` a frame whose
//! payload is at or above the threshold must arrive compressed, and the
//! uncompressed size the frame announces is validated against what the inflater
//! produced. The probe never compresses (it is std-only), so it writes the
//! documented "data length 0 = uncompressed" form, which every payload it sends
//! is small enough for.

use crate::client::PROTOCOL_763;
use crate::codec::{self, Frame, ProtoError};
use crate::inflate::{self, InflateError};
use crate::nbt::{self, NbtError, NbtSummary};
use std::fmt;
use std::io::Write;
use std::net::{SocketAddr, TcpStream};
use std::time::Duration;

/// Handshake `next state` for login.
pub const NEXT_STATE_LOGIN: i32 = 2;

/// Login state: clientbound ids.
pub const LOGIN_DISCONNECT: i32 = 0x00;
pub const LOGIN_SUCCESS: i32 = 0x02;
pub const SET_COMPRESSION: i32 = 0x03;
/// Login state: serverbound `Login Start`.
pub const LOGIN_START: i32 = 0x00;

/// Play state: clientbound ids from the documented 763 table.
pub const PLAY_JOIN_GAME: i32 = 0x28;
pub const PLAY_SET_CENTER_CHUNK: i32 = 0x4E;
pub const PLAY_SYNC_PLAYER_POSITION: i32 = 0x3C;
pub const PLAY_CHUNK_DATA: i32 = 0x24;
pub const PLAY_KEEP_ALIVE: i32 = 0x23;
pub const PLAY_DISCONNECT: i32 = 0x1A;

/// Play state: serverbound ids.
pub const PLAY_CONFIRM_TELEPORTATION: i32 = 0x00;
pub const PLAY_SERVERBOUND_KEEP_ALIVE: i32 = 0x12;

/// Largest clientbound play frame the probe will read (the protocol's 21-bit
/// maximum). Chunk data plus a dimension codec needs far less.
pub const MAX_PLAY_FRAME: usize = codec::MAX_FRAME_LEN as usize;
/// `Chat` (disconnect reason) is `String (262144)`.
pub const MAX_TEXT: usize = 262_144;
/// Identifiers (`String (32767)`).
pub const MAX_IDENTIFIER: usize = 32_767;
/// `Login Start` name length.
pub const MAX_NAME: usize = 16;
/// Every light array is 4096 nibbles.
pub const LIGHT_SECTION_BYTES: usize = 2048;
/// Entries in one paletted container (16 cubed).
pub const SECTION_ENTRIES: usize = 4096;

/// A play-state failure. Decoders report the field, never a panic.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PlayError {
    /// Framing or primitive decode error.
    Proto(ProtoError),
    /// NBT structure error.
    Nbt(NbtError),
    /// Decompression error.
    Inflate(InflateError),
    /// A login-state packet was not the one the flow requires.
    UnexpectedLoginPacket { expected: i32, actual: i32 },
    /// The server disconnected during login, with the reason text it sent.
    LoginDisconnect(String),
    /// The server disconnected in play, with the reason text it sent.
    PlayDisconnect(String),
    /// A field does not hold a legal value.
    InvalidField { field: &'static str, detail: String },
    /// A frame carried bytes after the decoded packet.
    TrailingBytes { packet: &'static str, count: usize },
    /// The probe cannot write this payload: it cannot zlib-compress and the
    /// server's threshold would require it.
    NeedsCompression { payload: usize, threshold: i32 },
}

impl fmt::Display for PlayError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Proto(error) => write!(f, "{error}"),
            Self::Nbt(error) => write!(f, "{error}"),
            Self::Inflate(error) => write!(f, "{error}"),
            Self::UnexpectedLoginPacket { expected, actual } => write!(
                f,
                "login packet {actual:#04x} arrived where {expected:#04x} was required"
            ),
            Self::LoginDisconnect(reason) => write!(f, "login disconnected: {reason}"),
            Self::PlayDisconnect(reason) => write!(f, "play disconnected: {reason}"),
            Self::InvalidField { field, detail } => write!(f, "{field}: {detail}"),
            Self::TrailingBytes { packet, count } => {
                write!(f, "{count} trailing bytes after {packet}")
            }
            Self::NeedsCompression { payload, threshold } => write!(
                f,
                "cannot send a {payload}-byte payload with threshold {threshold}: \
                 the probe has no compressor"
            ),
        }
    }
}

impl std::error::Error for PlayError {}

impl From<ProtoError> for PlayError {
    fn from(error: ProtoError) -> Self {
        Self::Proto(error)
    }
}

impl From<NbtError> for PlayError {
    fn from(error: NbtError) -> Self {
        Self::Nbt(error)
    }
}

impl From<InflateError> for PlayError {
    fn from(error: InflateError) -> Self {
        Self::Inflate(error)
    }
}

fn invalid(field: &'static str, detail: impl Into<String>) -> PlayError {
    PlayError::InvalidField {
        field,
        detail: detail.into(),
    }
}

/// A bounds-checked cursor over one packet payload or field group.
pub struct Reader<'a> {
    buf: &'a [u8],
    pos: usize,
}

impl<'a> Reader<'a> {
    pub fn new(buf: &'a [u8]) -> Self {
        Self { buf, pos: 0 }
    }

    pub fn remaining(&self) -> usize {
        self.buf.len() - self.pos
    }

    pub fn position(&self) -> usize {
        self.pos
    }

    pub fn take(&mut self, count: usize) -> Result<&'a [u8], PlayError> {
        if self.remaining() < count {
            return Err(ProtoError::Truncated {
                needed: count,
                available: self.remaining(),
            }
            .into());
        }
        let slice = &self.buf[self.pos..self.pos + count];
        self.pos += count;
        Ok(slice)
    }

    /// Requires the payload to be fully consumed.
    pub fn finish(&self, packet: &'static str) -> Result<(), PlayError> {
        if self.remaining() != 0 {
            return Err(PlayError::TrailingBytes {
                packet,
                count: self.remaining(),
            });
        }
        Ok(())
    }

    pub fn u8(&mut self) -> Result<u8, PlayError> {
        Ok(self.take(1)?[0])
    }

    pub fn i8(&mut self) -> Result<i8, PlayError> {
        Ok(self.u8()? as i8)
    }

    pub fn u16(&mut self) -> Result<u16, PlayError> {
        let bytes = self.take(2)?;
        Ok(u16::from_be_bytes([bytes[0], bytes[1]]))
    }

    pub fn i16(&mut self) -> Result<i16, PlayError> {
        Ok(self.u16()? as i16)
    }

    pub fn i32(&mut self) -> Result<i32, PlayError> {
        let bytes = self.take(4)?;
        Ok(i32::from_be_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]))
    }

    pub fn i64(&mut self) -> Result<i64, PlayError> {
        let bytes = self.take(8)?;
        let mut array = [0u8; 8];
        array.copy_from_slice(bytes);
        Ok(i64::from_be_bytes(array))
    }

    pub fn u64(&mut self) -> Result<u64, PlayError> {
        Ok(self.i64()? as u64)
    }

    pub fn f32(&mut self) -> Result<f32, PlayError> {
        Ok(f32::from_be_bytes(self.i32()?.to_be_bytes()))
    }

    pub fn f64(&mut self) -> Result<f64, PlayError> {
        Ok(f64::from_be_bytes(self.i64()?.to_be_bytes()))
    }

    /// A protocol `Boolean`: `0x00` or `0x01`, nothing else.
    pub fn bool(&mut self) -> Result<bool, PlayError> {
        match self.u8()? {
            0 => Ok(false),
            1 => Ok(true),
            other => Err(invalid("boolean", format!("{other} is not 0 or 1"))),
        }
    }

    pub fn varint(&mut self) -> Result<i32, PlayError> {
        let (value, used) = codec::read_varint(&self.buf[self.pos..])?;
        self.pos += used;
        Ok(value)
    }

    pub fn varlong(&mut self) -> Result<i64, PlayError> {
        let (value, used) = codec::read_varlong(&self.buf[self.pos..])?;
        self.pos += used;
        Ok(value)
    }

    pub fn string(&mut self, max: usize) -> Result<String, PlayError> {
        let (text, used) = codec::read_string(&self.buf[self.pos..], max)?;
        self.pos += used;
        Ok(text)
    }

    pub fn uuid(&mut self) -> Result<[u8; 16], PlayError> {
        let mut uuid = [0u8; 16];
        uuid.copy_from_slice(self.take(16)?);
        Ok(uuid)
    }

    /// Skips one network NBT value and reports its bounded summary.
    pub fn nbt(&mut self) -> Result<NbtSummary, PlayError> {
        let summary = nbt::skip_prefix(&self.buf[self.pos..])?;
        self.pos += summary.consumed;
        Ok(summary)
    }
}

/// One clientbound play packet: id, body after the id, and how it arrived.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Packet {
    /// Packet id (VarInt, state-scoped).
    pub id: i32,
    /// Payload after the id, exactly as the frame carried it.
    pub body: Vec<u8>,
    /// Uncompressed payload length including the id byte(s).
    pub payload_length: usize,
    /// True when the frame carried a zlib stream for this packet.
    pub compressed: bool,
}

/// A decoded `Join Game` (0x28). Field order is the documented 763 order.
#[derive(Debug, Clone, PartialEq)]
pub struct JoinGame {
    pub entity_id: i32,
    pub hardcore: bool,
    pub gamemode: u8,
    pub previous_gamemode: i8,
    pub world_names: Vec<String>,
    /// Summary of the dimension codec: keys and depth, no tree.
    pub codec: NbtSummary,
    pub dimension_type: String,
    pub world_name: String,
    pub hashed_seed: i64,
    pub max_players: i32,
    pub view_distance: i32,
    pub simulation_distance: i32,
    pub reduced_debug_info: bool,
    pub enable_respawn_screen: bool,
    pub is_debug: bool,
    pub is_flat: bool,
    pub death_dimension: Option<String>,
    pub death_position: Option<i64>,
    pub portal_cooldown: i32,
    /// Bytes the whole payload (id included) occupied on the wire.
    pub payload_length: usize,
}

impl JoinGame {
    /// Decodes the payload **after** the packet id and requires it to end
    /// exactly there.
    pub fn decode(body: &[u8], payload_length: usize) -> Result<Self, PlayError> {
        let mut reader = Reader::new(body);
        let entity_id = reader.i32()?;
        let hardcore = reader.bool()?;
        let gamemode = reader.u8()?;
        if gamemode > 3 {
            return Err(invalid("gamemode", format!("{gamemode} is not 0..=3")));
        }
        let previous_gamemode = reader.i8()?;
        if !(-1..=3).contains(&previous_gamemode) {
            return Err(invalid(
                "previous gamemode",
                format!("{previous_gamemode} is not -1..=3"),
            ));
        }
        let world_count = reader.varint()?;
        if !(1..=64).contains(&world_count) {
            return Err(invalid(
                "world names",
                format!("{world_count} entries is not 1..=64"),
            ));
        }
        let mut world_names = Vec::with_capacity(world_count as usize);
        for _ in 0..world_count {
            world_names.push(reader.string(MAX_IDENTIFIER)?);
        }
        let codec = reader.nbt()?;
        let dimension_type = reader.string(MAX_IDENTIFIER)?;
        let world_name = reader.string(MAX_IDENTIFIER)?;
        if !world_names.contains(&world_name) {
            return Err(invalid(
                "world name",
                format!("{world_name:?} is not in the declared world list {world_names:?}"),
            ));
        }
        let hashed_seed = reader.i64()?;
        let max_players = reader.varint()?;
        if max_players < 0 {
            return Err(invalid("max players", format!("{max_players} is negative")));
        }
        let view_distance = reader.varint()?;
        if !(2..=32).contains(&view_distance) {
            return Err(invalid(
                "view distance",
                format!("{view_distance} is not 2..=32"),
            ));
        }
        let simulation_distance = reader.varint()?;
        if !(2..=32).contains(&simulation_distance) {
            return Err(invalid(
                "simulation distance",
                format!("{simulation_distance} is not 2..=32"),
            ));
        }
        let reduced_debug_info = reader.bool()?;
        let enable_respawn_screen = reader.bool()?;
        let is_debug = reader.bool()?;
        let is_flat = reader.bool()?;
        let has_death_location = reader.bool()?;
        let (death_dimension, death_position) = if has_death_location {
            let dimension = reader.string(MAX_IDENTIFIER)?;
            let position = reader.i64()?;
            (Some(dimension), Some(position))
        } else {
            (None, None)
        };
        let portal_cooldown = reader.varint()?;
        if portal_cooldown < 0 {
            return Err(invalid(
                "portal cooldown",
                format!("{portal_cooldown} is negative"),
            ));
        }
        reader.finish("Join Game")?;
        Ok(Self {
            entity_id,
            hardcore,
            gamemode,
            previous_gamemode,
            world_names,
            codec,
            dimension_type,
            world_name,
            hashed_seed,
            max_players,
            view_distance,
            simulation_distance,
            reduced_debug_info,
            enable_respawn_screen,
            is_debug,
            is_flat,
            death_dimension,
            death_position,
            portal_cooldown,
            payload_length,
        })
    }
}

/// A decoded `Synchronize Player Position` (0x3C).
#[derive(Debug, Clone, PartialEq)]
pub struct Position {
    pub x: f64,
    pub y: f64,
    pub z: f64,
    pub yaw: f32,
    pub pitch: f32,
    /// Bitfield: 0x01 relative x, 0x02 y, 0x04 z, 0x08 yaw, 0x10 pitch.
    pub flags: u8,
    pub teleport_id: i32,
    pub payload_length: usize,
}

impl Position {
    pub fn decode(body: &[u8], payload_length: usize) -> Result<Self, PlayError> {
        let mut reader = Reader::new(body);
        let x = reader.f64()?;
        let y = reader.f64()?;
        let z = reader.f64()?;
        let yaw = reader.f32()?;
        let pitch = reader.f32()?;
        let flags = reader.u8()?;
        if flags & !0x1f != 0 {
            return Err(invalid(
                "teleport flags",
                format!("{flags:#04x} sets bits above 0x10"),
            ));
        }
        let teleport_id = reader.varint()?;
        reader.finish("Synchronize Player Position")?;
        Ok(Self {
            x,
            y,
            z,
            yaw,
            pitch,
            flags,
            teleport_id,
            payload_length,
        })
    }

    /// The chunk this position falls in, floored the way the protocol floors.
    pub fn chunk_x(&self) -> i32 {
        (self.x / 16.0).floor() as i32
    }

    pub fn chunk_z(&self) -> i32 {
        (self.z / 16.0).floor() as i32
    }
}

/// A set of bits written as `VarInt(long count) | big-endian longs`.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct BitSet {
    pub longs: Vec<u64>,
}

impl BitSet {
    /// Number of set bits.
    pub fn count(&self) -> usize {
        self.longs
            .iter()
            .map(|long| long.count_ones() as usize)
            .sum()
    }

    /// Highest set bit, if any.
    pub fn highest(&self) -> Option<usize> {
        self.longs
            .iter()
            .enumerate()
            .rev()
            .find_map(|(index, long)| {
                (*long != 0).then(|| index * 64 + (63 - long.leading_zeros() as usize))
            })
    }

    pub fn contains(&self, bit: usize) -> bool {
        self.longs
            .get(bit / 64)
            .is_some_and(|long| long & (1u64 << (bit % 64)) != 0)
    }

    /// Indices of the set bits, ascending.
    pub fn iter(&self) -> impl Iterator<Item = usize> + '_ {
        (0..self.longs.len() * 64).filter(move |bit| self.contains(*bit))
    }
}

fn decode_bitset(reader: &mut Reader<'_>, what: &'static str) -> Result<BitSet, PlayError> {
    let count = reader.varint()?;
    if !(0..=4).contains(&count) {
        return Err(invalid(what, format!("{count} longs is not 0..=4")));
    }
    let mut longs = Vec::with_capacity(count as usize);
    for _ in 0..count {
        longs.push(reader.u64()?);
    }
    Ok(BitSet { longs })
}

/// One paletted container (block states or biomes) from a chunk section.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PaletteContainer {
    /// Bits per entry: 0 single-valued, 4..=8 indirect, 9..=15 direct.
    pub bits: u8,
    /// The indirect/single palette; `None` for a direct container.
    pub palette: Option<Vec<i32>>,
    /// The packed data words exactly as they arrived.
    pub longs: Vec<u64>,
    /// Unpacked entries, 4096 of them.
    pub values: Vec<u16>,
}

impl PaletteContainer {
    /// The block-state (or biome) id at `index`, resolving the palette.
    pub fn state(&self, index: usize) -> u16 {
        let value = self.values[index];
        match &self.palette {
            Some(palette) if self.bits != 0 => palette[usize::from(value)] as u16,
            Some(palette) => palette[0] as u16,
            None => value,
        }
    }

    /// The single value of a single-valued container.
    pub fn single_value(&self) -> Option<i32> {
        (self.bits == 0).then(|| self.palette.as_ref().expect("single has a palette")[0])
    }

    /// Number of entries whose state id is not air (id 0).
    pub fn non_air(&self) -> usize {
        (0..self.values.len())
            .filter(|index| self.state(*index) != 0)
            .count()
    }
}

/// One 16-cubed section: non-air count, block states, biomes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Section {
    pub non_air: i16,
    pub block: PaletteContainer,
    pub biome: PaletteContainer,
}

/// One block entity entry: packed xz, y, type id, NBT payload summary.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BlockEntity {
    pub packed_xz: u8,
    pub y: i16,
    pub kind: i32,
    pub data: NbtSummary,
}

/// A decoded `Chunk Data and Update Light` (0x24) payload.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChunkColumn {
    pub x: i32,
    pub z: i32,
    pub heightmaps: NbtSummary,
    pub sections: Vec<Section>,
    pub block_entities: Vec<BlockEntity>,
    pub trust_edges: bool,
    pub sky_mask: BitSet,
    pub block_mask: BitSet,
    pub empty_sky_mask: BitSet,
    pub empty_block_mask: BitSet,
    /// One 2048-byte array per set bit of `sky_mask`, ascending.
    pub sky_light: Vec<Vec<u8>>,
    /// One 2048-byte array per set bit of `block_mask`, ascending.
    pub block_light: Vec<Vec<u8>>,
    pub payload_length: usize,
}

impl ChunkColumn {
    /// Decodes the payload after the packet id and requires exact consumption.
    ///
    /// The section count is **not on the wire**: the data array is decoded until
    /// it is exhausted, which is how a 763 client learns the column height. The
    /// non-air count of every section is cross-checked against the decoded block
    /// states.
    pub fn decode(body: &[u8], payload_length: usize) -> Result<Self, PlayError> {
        let mut reader = Reader::new(body);
        let x = reader.i32()?;
        let z = reader.i32()?;
        let heightmaps = reader.nbt()?;
        let size = reader.varint()?;
        if size < 0 {
            return Err(invalid("section data size", format!("{size} is negative")));
        }
        let data = reader.take(size as usize)?;
        let mut data_reader = Reader::new(data);
        let mut sections = Vec::new();
        while data_reader.remaining() > 0 {
            let index = sections.len();
            let section = decode_section(&mut data_reader, index)?;
            sections.push(section);
        }
        let entity_count = reader.varint()?;
        if !(0..=65_536).contains(&entity_count) {
            return Err(invalid(
                "block entity count",
                format!("{entity_count} is not 0..=65536"),
            ));
        }
        let mut block_entities = Vec::with_capacity(entity_count as usize);
        for _ in 0..entity_count {
            let packed_xz = reader.u8()?;
            let y = reader.i16()?;
            let kind = reader.varint()?;
            let data = reader.nbt()?;
            block_entities.push(BlockEntity {
                packed_xz,
                y,
                kind,
                data,
            });
        }
        let trust_edges = reader.bool()?;
        let sky_mask = decode_bitset(&mut reader, "sky light mask")?;
        let block_mask = decode_bitset(&mut reader, "block light mask")?;
        let empty_sky_mask = decode_bitset(&mut reader, "empty sky mask")?;
        let empty_block_mask = decode_bitset(&mut reader, "empty block mask")?;
        let sky_light = decode_light_arrays(&mut reader, &sky_mask, "sky light arrays")?;
        let block_light = decode_light_arrays(&mut reader, &block_mask, "block light arrays")?;
        reader.finish("Chunk Data")?;
        Ok(Self {
            x,
            z,
            heightmaps,
            sections,
            block_entities,
            trust_edges,
            sky_mask,
            block_mask,
            empty_sky_mask,
            empty_block_mask,
            sky_light,
            block_light,
            payload_length,
        })
    }

    /// Number of sections the column carries.
    pub fn section_count(&self) -> usize {
        self.sections.len()
    }
}

fn packed_long_count(bits: u8) -> usize {
    let per_long = 64 / usize::from(bits);
    SECTION_ENTRIES.div_ceil(per_long)
}

fn decode_section(reader: &mut Reader<'_>, index: usize) -> Result<Section, PlayError> {
    let non_air = reader.i16()?;
    let block = decode_palette(reader, "block states", "block")?;
    let biome = decode_palette(reader, "biomes", "biome")?;
    if non_air < 0 {
        return Err(invalid(
            "section non-air count",
            format!("section {index} declares {non_air}"),
        ));
    }
    let counted = block.non_air();
    if usize::from(non_air as u16) != counted {
        return Err(invalid(
            "section non-air count",
            format!(
                "section {index} declares {non_air} non-air blocks but its block states hold {counted}"
            ),
        ));
    }
    Ok(Section {
        non_air,
        block,
        biome,
    })
}

fn check_palette_value(value: i32, field: &'static str) -> Result<(), PlayError> {
    if !(0..=i32::from(u16::MAX)).contains(&value) {
        return Err(invalid(
            field,
            format!("palette value {value} is not a 16-bit id"),
        ));
    }
    Ok(())
}

fn decode_palette(
    reader: &mut Reader<'_>,
    what: &'static str,
    field: &'static str,
) -> Result<PaletteContainer, PlayError> {
    let bits = reader.u8()?;
    if bits > 15 {
        return Err(invalid(
            field,
            format!("{what}: {bits} bits per entry is above 15"),
        ));
    }
    let (palette, expected_longs) = match bits {
        0 => {
            let value = reader.varint()?;
            check_palette_value(value, field)?;
            (Some(vec![value]), 0)
        }
        1..=8 => {
            let count = reader.varint()?;
            let ceiling = 1i32 << bits;
            if count < 1 || count > ceiling {
                return Err(invalid(
                    field,
                    format!("{what}: palette length {count} is not 1..={ceiling}"),
                ));
            }
            let mut palette = Vec::with_capacity(count as usize);
            for _ in 0..count {
                let value = reader.varint()?;
                check_palette_value(value, field)?;
                palette.push(value);
            }
            (Some(palette), packed_long_count(bits))
        }
        _ => (None, packed_long_count(bits)),
    };

    let declared = reader.varint()?;
    if declared < 0 || declared as usize != expected_longs {
        return Err(invalid(
            field,
            format!(
                "{what}: {declared} data longs for {bits} bits per entry, expected {expected_longs}"
            ),
        ));
    }
    let mut longs = Vec::with_capacity(expected_longs);
    for _ in 0..expected_longs {
        longs.push(reader.u64()?);
    }

    let mut values = vec![0u16; SECTION_ENTRIES];
    if bits == 0 {
        let single = palette.as_ref().expect("single-valued palette")[0];
        values.fill(single as u16);
    } else {
        let per_long = 64usize / usize::from(bits);
        let mask = (1u64 << bits) - 1;
        for (index, slot) in values.iter_mut().enumerate() {
            let word = longs[index / per_long];
            let shift = (index % per_long) * usize::from(bits);
            let value = ((word >> shift) & mask) as u16;
            if let Some(palette) = &palette {
                if usize::from(value) >= palette.len() {
                    return Err(invalid(
                        field,
                        format!(
                            "{what}: entry {index} uses palette slot {value} of {}",
                            palette.len()
                        ),
                    ));
                }
            }
            *slot = value;
        }
    }
    Ok(PaletteContainer {
        bits,
        palette,
        longs,
        values,
    })
}

fn decode_light_arrays(
    reader: &mut Reader<'_>,
    mask: &BitSet,
    what: &'static str,
) -> Result<Vec<Vec<u8>>, PlayError> {
    let count = reader.varint()?;
    if count < 0 || count as usize != mask.count() {
        return Err(invalid(
            what,
            format!("{count} arrays for a mask with {} set bits", mask.count()),
        ));
    }
    let mut arrays = Vec::with_capacity(count as usize);
    for _ in 0..count {
        let length = reader.varint()?;
        if length as usize != LIGHT_SECTION_BYTES {
            return Err(invalid(
                what,
                format!("array length {length}, expected {LIGHT_SECTION_BYTES}"),
            ));
        }
        arrays.push(reader.take(LIGHT_SECTION_BYTES)?.to_vec());
    }
    Ok(arrays)
}

/// What `Login Success` said about the session.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LoginOutcome {
    pub uuid: [u8; 16],
    pub name: String,
    /// The threshold from `Set Compression`, if the server sent one.
    pub compression_threshold: Option<i32>,
}

impl LoginOutcome {
    /// The UUID as the canonical dashed text form.
    pub fn uuid_text(&self) -> String {
        let hex: String = self.uuid.iter().map(|byte| format!("{byte:02x}")).collect();
        format!(
            "{}-{}-{}-{}-{}",
            &hex[0..8],
            &hex[8..12],
            &hex[12..16],
            &hex[16..20],
            &hex[20..32]
        )
    }
}

/// A logged-in client in the play state.
pub struct PlayClient {
    stream: TcpStream,
    compression_threshold: Option<i32>,
    login: LoginOutcome,
}

impl PlayClient {
    pub fn login_info(&self) -> &LoginOutcome {
        &self.login
    }

    pub fn compression_threshold(&self) -> Option<i32> {
        self.compression_threshold
    }

    pub fn set_read_timeout(&self, timeout: Duration) -> Result<(), PlayError> {
        self.stream
            .set_read_timeout(Some(timeout))
            .map_err(|error| ProtoError::Io(error.to_string()).into())
    }
}

impl PlayClient {
    /// Reads the next clientbound packet, unwrapping the compressed frame
    /// format when `Set Compression` was sent.
    pub fn next_packet(&mut self) -> Result<Packet, PlayError> {
        let frame = self.read_frame()?;
        match self.compression_threshold {
            None => {
                let (id, used) = codec::packet_id(&frame.payload)?;
                Ok(Packet {
                    id,
                    body: frame.payload[used..].to_vec(),
                    payload_length: frame.payload.len(),
                    compressed: false,
                })
            }
            Some(threshold) => {
                let (data_length, used) = codec::read_varint(&frame.payload)?;
                if data_length < 0 {
                    return Err(invalid(
                        "compressed frame",
                        format!("data length {data_length} is negative"),
                    ));
                }
                let rest = &frame.payload[used..];
                if data_length == 0 {
                    let (id, id_used) = codec::packet_id(rest)?;
                    if threshold > 0 && rest.len() >= threshold as usize {
                        return Err(invalid(
                            "compressed frame",
                            format!(
                                "{} bytes arrived uncompressed at threshold {threshold}",
                                rest.len()
                            ),
                        ));
                    }
                    return Ok(Packet {
                        id,
                        body: rest[id_used..].to_vec(),
                        payload_length: rest.len(),
                        compressed: false,
                    });
                }
                if data_length as usize > MAX_PLAY_FRAME {
                    return Err(invalid(
                        "compressed frame",
                        format!("data length {data_length} is above the frame cap"),
                    ));
                }
                if threshold > 0 && (data_length as usize) < threshold as usize {
                    return Err(invalid(
                        "compressed frame",
                        format!("{data_length} bytes compressed below threshold {threshold}"),
                    ));
                }
                let inflated = inflate::zlib_decompress(rest, data_length as usize)?;
                let (id, id_used) = codec::packet_id(&inflated)?;
                Ok(Packet {
                    id,
                    body: inflated[id_used..].to_vec(),
                    payload_length: inflated.len(),
                    compressed: true,
                })
            }
        }
    }

    fn read_frame(&mut self) -> Result<Frame, PlayError> {
        Ok(codec::read_frame_with_cap(
            &mut self.stream,
            3,
            MAX_PLAY_FRAME,
        )?)
    }

    fn write_payload(&mut self, payload: &[u8]) -> Result<(), PlayError> {
        match self.compression_threshold {
            None => self.write_framed(payload),
            Some(threshold) => {
                if threshold > 0 && payload.len() >= threshold as usize {
                    return Err(PlayError::NeedsCompression {
                        payload: payload.len(),
                        threshold,
                    });
                }
                let mut framed = codec::varint(0);
                framed.extend_from_slice(payload);
                self.write_framed(&framed)
            }
        }
    }

    fn write_framed(&mut self, payload: &[u8]) -> Result<(), PlayError> {
        let bytes = codec::frame(payload);
        self.stream
            .write_all(&bytes)
            .and_then(|()| self.stream.flush())
            .map_err(|error| ProtoError::Io(error.to_string()).into())
    }

    /// Sends one packet with `id` and `body`.
    pub fn send(&mut self, id: i32, body: &[u8]) -> Result<(), PlayError> {
        let mut payload = codec::varint(id);
        payload.extend_from_slice(body);
        self.write_payload(&payload)
    }

    /// `Confirm Teleportation` (serverbound 0x00) with the id from 0x3C.
    pub fn confirm_teleportation(&mut self, teleport_id: i32) -> Result<(), PlayError> {
        self.send(PLAY_CONFIRM_TELEPORTATION, &codec::varint(teleport_id))
    }

    /// `Keep Alive` (serverbound 0x12) echoing the clientbound `long`.
    pub fn reply_keep_alive(&mut self, id: i64) -> Result<(), PlayError> {
        self.send(PLAY_SERVERBOUND_KEEP_ALIVE, &id.to_be_bytes())
    }
}

impl PlayClient {
    /// Runs the documented login flow: handshake(next_state=2), `Login Start`,
    /// `Set Compression` (optional), `Login Success`. Any other packet is a
    /// failure, and a disconnect is reported with the server's reason text.
    pub fn login(addr: SocketAddr, name: &str) -> Result<Self, PlayError> {
        if name.is_empty() || name.len() > MAX_NAME {
            return Err(invalid(
                "login name",
                format!("{name:?} is not 1..={MAX_NAME} bytes"),
            ));
        }
        let stream = TcpStream::connect_timeout(&addr, Duration::from_secs(5))
            .map_err(|error| ProtoError::Io(format!("connect {addr}: {error}")))?;
        stream
            .set_nodelay(true)
            .map_err(|error| ProtoError::Io(error.to_string()))?;
        stream
            .set_read_timeout(Some(Duration::from_secs(10)))
            .map_err(|error| ProtoError::Io(error.to_string()))?;
        stream
            .set_write_timeout(Some(Duration::from_secs(10)))
            .map_err(|error| ProtoError::Io(error.to_string()))?;
        let mut client = Self {
            stream,
            compression_threshold: None,
            login: LoginOutcome {
                uuid: [0u8; 16],
                name: name.to_string(),
                compression_threshold: None,
            },
        };

        let mut handshake = codec::varint(0x00);
        handshake.extend_from_slice(&codec::varint(PROTOCOL_763));
        codec::write_string(&mut handshake, "localhost", 255)?;
        handshake.extend_from_slice(&25565u16.to_be_bytes());
        handshake.extend_from_slice(&codec::varint(NEXT_STATE_LOGIN));
        client.write_payload(&handshake)?;

        let mut start = codec::varint(LOGIN_START);
        codec::write_string(&mut start, name, MAX_NAME)?;
        start.push(0x00); // has_uuid = false: 763 allows the name-only form
        client.write_payload(&start)?;

        let first = client.next_packet()?;
        match first.id {
            SET_COMPRESSION => {
                let mut reader = Reader::new(&first.body);
                let threshold = reader.varint()?;
                reader.finish("Set Compression")?;
                if !(0..=codec::MAX_FRAME_LEN).contains(&threshold) {
                    return Err(invalid(
                        "compression threshold",
                        format!("{threshold} is not 0..={}", codec::MAX_FRAME_LEN),
                    ));
                }
                client.compression_threshold = Some(threshold);
                let second = client.next_packet()?;
                match second.id {
                    LOGIN_SUCCESS => client.login = decode_login_success(&second)?,
                    LOGIN_DISCONNECT => {
                        return Err(PlayError::LoginDisconnect(disconnect_reason(&second.body)?))
                    }
                    actual => {
                        return Err(PlayError::UnexpectedLoginPacket {
                            expected: LOGIN_SUCCESS,
                            actual,
                        })
                    }
                }
            }
            LOGIN_SUCCESS => client.login = decode_login_success(&first)?,
            LOGIN_DISCONNECT => {
                return Err(PlayError::LoginDisconnect(disconnect_reason(&first.body)?))
            }
            actual => {
                return Err(PlayError::UnexpectedLoginPacket {
                    expected: SET_COMPRESSION,
                    actual,
                })
            }
        }
        client.login.compression_threshold = client.compression_threshold;
        Ok(client)
    }
}

fn decode_login_success(packet: &Packet) -> Result<LoginOutcome, PlayError> {
    let mut reader = Reader::new(&packet.body);
    let uuid = reader.uuid()?;
    let name = reader.string(MAX_NAME)?;
    let properties = reader.varint()?;
    if !(0..=1024).contains(&properties) {
        return Err(invalid(
            "login properties",
            format!("{properties} is not 0..=1024"),
        ));
    }
    for _ in 0..properties {
        let _name = reader.string(MAX_IDENTIFIER)?;
        let _value = reader.string(MAX_IDENTIFIER)?;
        if reader.bool()? {
            let _signature = reader.string(MAX_IDENTIFIER)?;
        }
    }
    reader.finish("Login Success")?;
    Ok(LoginOutcome {
        uuid,
        name,
        compression_threshold: None,
    })
}

/// Decodes a disconnect reason, which is a chat-component JSON string in 763.
pub fn disconnect_reason(body: &[u8]) -> Result<String, PlayError> {
    let mut reader = Reader::new(body);
    let reason = reader.string(MAX_TEXT)?;
    reader.finish("Disconnect")?;
    Ok(reason)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn put_name(out: &mut Vec<u8>, text: &str) {
        out.extend_from_slice(&(text.len() as u16).to_be_bytes());
        out.extend_from_slice(text.as_bytes());
    }

    /// A codec-shaped compound: two registry keys a 763 client must find.
    fn codec_nbt() -> Vec<u8> {
        let mut out = vec![0x0a, 0x00, 0x00];
        for key in ["minecraft:dimension_type", "minecraft:worldgen/biome"] {
            out.push(0x0a);
            put_name(&mut out, key);
            out.push(0x00);
        }
        out.push(0x00);
        out
    }

    fn join_game_body() -> Vec<u8> {
        join_game_body_with_distances(10, 8)
    }

    fn join_game_body_with_distances(view: i32, simulation: i32) -> Vec<u8> {
        let mut out = Vec::new();
        out.extend_from_slice(&7i32.to_be_bytes());
        out.push(0); // hardcore
        out.push(0); // gamemode survival
        out.push(0xff); // previous gamemode -1
        out.extend_from_slice(&codec::varint(1));
        codec::write_string(&mut out, "minecraft:overworld", MAX_IDENTIFIER).unwrap();
        out.extend_from_slice(&codec_nbt());
        codec::write_string(&mut out, "minecraft:overworld", MAX_IDENTIFIER).unwrap();
        codec::write_string(&mut out, "minecraft:overworld", MAX_IDENTIFIER).unwrap();
        out.extend_from_slice(&0x0102_0304_0506_0708i64.to_be_bytes());
        out.extend_from_slice(&codec::varint(20));
        out.extend_from_slice(&codec::varint(view));
        out.extend_from_slice(&codec::varint(simulation));
        out.extend_from_slice(&[0, 1, 0, 0]);
        out.push(0); // no death location
        out.extend_from_slice(&codec::varint(0));
        out
    }

    #[test]
    fn join_game_fields_decode_in_the_documented_order() {
        let body = join_game_body();
        let join = JoinGame::decode(&body, body.len() + 1).expect("join game");
        assert_eq!(join.entity_id, 7);
        assert!(!join.hardcore);
        assert_eq!(join.gamemode, 0);
        assert_eq!(join.previous_gamemode, -1);
        assert_eq!(join.world_names, vec!["minecraft:overworld".to_string()]);
        assert_eq!(join.codec.root_tag("minecraft:dimension_type"), Some(0x0a));
        assert_eq!(join.codec.root_tag("minecraft:worldgen/biome"), Some(0x0a));
        assert_eq!(join.dimension_type, "minecraft:overworld");
        assert_eq!(join.hashed_seed, 0x0102_0304_0506_0708);
        assert_eq!(join.max_players, 20);
        assert_eq!(join.view_distance, 10);
        assert_eq!(join.simulation_distance, 8);
        assert!(!join.reduced_debug_info);
        assert!(join.enable_respawn_screen);
        assert!(!join.is_debug);
        assert!(!join.is_flat);
        assert_eq!(join.death_dimension, None);
        assert_eq!(join.portal_cooldown, 0);
        assert_eq!(join.payload_length, body.len() + 1);
    }

    #[test]
    fn join_game_refuses_trailing_bytes_and_illegal_distances() {
        let mut body = join_game_body();
        body.push(0);
        assert_eq!(
            JoinGame::decode(&body, body.len()),
            Err(PlayError::TrailingBytes {
                packet: "Join Game",
                count: 1
            })
        );

        // View distance below the documented 2..=32 floor.
        let body = join_game_body_with_distances(1, 8);
        assert!(matches!(
            JoinGame::decode(&body, body.len()),
            Err(PlayError::InvalidField {
                field: "view distance",
                ..
            })
        ));

        // Simulation distance above the documented ceiling.
        let body = join_game_body_with_distances(10, 33);
        assert!(matches!(
            JoinGame::decode(&body, body.len()),
            Err(PlayError::InvalidField {
                field: "simulation distance",
                ..
            })
        ));
    }

    fn position_body() -> Vec<u8> {
        let mut out = Vec::new();
        out.extend_from_slice(&8.5f64.to_be_bytes());
        out.extend_from_slice(&64.0f64.to_be_bytes());
        out.extend_from_slice(&(-3.25f64).to_be_bytes());
        out.extend_from_slice(&90.0f32.to_be_bytes());
        out.extend_from_slice(&(-10.0f32).to_be_bytes());
        out.push(0);
        out.extend_from_slice(&codec::varint(1));
        out
    }

    #[test]
    fn position_fields_and_teleport_id_decode() {
        let body = position_body();
        let position = Position::decode(&body, body.len() + 1).expect("position");
        assert_eq!(position.x, 8.5);
        assert_eq!(position.y, 64.0);
        assert_eq!(position.z, -3.25);
        assert_eq!(position.yaw, 90.0);
        assert_eq!(position.pitch, -10.0);
        assert_eq!(position.flags, 0);
        assert_eq!(position.teleport_id, 1);
        assert_eq!(position.chunk_x(), 0);
        assert_eq!(position.chunk_z(), -1);

        let mut with_flag = body.clone();
        with_flag[32] = 0x20; // a flag bit above 0x10
        assert!(matches!(
            Position::decode(&with_flag, with_flag.len()),
            Err(PlayError::InvalidField { .. })
        ));
    }

    /// One single-value section, no block entities, one sky array.
    fn chunk_body(non_air: i16) -> Vec<u8> {
        let mut out = Vec::new();
        out.extend_from_slice(&0i32.to_be_bytes());
        out.extend_from_slice(&0i32.to_be_bytes());
        out.push(0x0a);
        out.extend_from_slice(&[0, 0]);
        out.push(0x0c);
        put_name(&mut out, "MOTION_BLOCKING");
        out.extend_from_slice(&1i32.to_be_bytes());
        out.extend_from_slice(&0u64.to_be_bytes());
        out.push(0x00);
        let mut data = Vec::new();
        data.extend_from_slice(&non_air.to_be_bytes());
        data.push(0);
        data.extend_from_slice(&codec::varint(1));
        data.extend_from_slice(&codec::varint(0));
        data.push(0);
        data.extend_from_slice(&codec::varint(0));
        data.extend_from_slice(&codec::varint(0));
        out.extend_from_slice(&codec::varint(data.len() as i32));
        out.extend_from_slice(&data);
        out.extend_from_slice(&codec::varint(0));
        out.push(1);
        out.extend_from_slice(&codec::varint(1));
        out.extend_from_slice(&2u64.to_be_bytes());
        out.extend_from_slice(&codec::varint(0));
        out.extend_from_slice(&codec::varint(0));
        out.extend_from_slice(&codec::varint(1));
        out.extend_from_slice(&1u64.to_be_bytes());
        out.extend_from_slice(&codec::varint(1));
        out.extend_from_slice(&codec::varint(2048));
        out.extend(std::iter::repeat(0x21).take(2048));
        out.extend_from_slice(&codec::varint(0));
        out
    }

    #[test]
    fn chunk_single_value_section_decodes_and_is_cross_checked() {
        let body = chunk_body(4096);
        let column = ChunkColumn::decode(&body, body.len() + 1).expect("chunk");
        assert_eq!((column.x, column.z), (0, 0));
        assert_eq!(column.section_count(), 1);
        let section = &column.sections[0];
        assert_eq!(section.non_air, 4096);
        assert_eq!(section.block.bits, 0);
        assert_eq!(section.block.single_value(), Some(1));
        assert_eq!(section.block.non_air(), 4096);
        assert_eq!(section.biome.single_value(), Some(0));
        assert!(column.block_entities.is_empty());
        assert!(column.trust_edges);
        assert_eq!(column.sky_mask.count(), 1);
        assert!(column.sky_mask.contains(1));
        assert_eq!(column.sky_mask.highest(), Some(1));
        assert_eq!(column.sky_light.len(), 1);
        assert_eq!(column.sky_light[0].len(), 2048);
        assert_eq!(column.sky_light[0][0], 0x21);
        assert!(column.block_mask.longs.is_empty());
        assert!(column.empty_sky_mask.longs.is_empty());
        assert!(column.empty_block_mask.contains(0));
        assert_eq!(column.heightmaps.root_tag("MOTION_BLOCKING"), Some(0x0c));
    }

    #[test]
    fn a_non_air_count_that_disagrees_with_the_states_is_refused() {
        let body = chunk_body(1);
        assert!(matches!(
            ChunkColumn::decode(&body, body.len()),
            Err(PlayError::InvalidField {
                field: "section non-air count",
                ..
            })
        ));
    }

    #[test]
    fn indirect_and_direct_containers_unpack_the_documented_bit_order() {
        // 4-bit indirect, palette [3, 7], entry 0 selects slot 1.
        let mut data = Vec::new();
        data.push(4);
        data.extend_from_slice(&codec::varint(2));
        data.extend_from_slice(&codec::varint(3));
        data.extend_from_slice(&codec::varint(7));
        data.extend_from_slice(&codec::varint(256));
        for index in 0..256u64 {
            data.extend_from_slice(&(if index == 0 { 1u64 } else { 0 }).to_be_bytes());
        }
        let mut reader = Reader::new(&data);
        let container = decode_palette(&mut reader, "block states", "block").expect("indirect");
        assert_eq!(container.bits, 4);
        assert_eq!(container.longs.len(), 256);
        assert_eq!(container.state(0), 7);
        assert_eq!(container.state(1), 3);
        assert_eq!(container.non_air(), 4096);
        assert_eq!(reader.remaining(), 0);

        // 9-bit direct: entry 0 = 5, entry 1 = 300, everything else 0.
        let mut data = Vec::new();
        data.push(9);
        data.extend_from_slice(&codec::varint(586));
        let mut longs = vec![0u64; 586];
        longs[0] = 5 | (300u64 << 9);
        for long in &longs {
            data.extend_from_slice(&long.to_be_bytes());
        }
        let mut reader = Reader::new(&data);
        let container = decode_palette(&mut reader, "block states", "block").expect("direct");
        assert_eq!(container.bits, 9);
        assert_eq!(container.palette, None);
        assert_eq!(container.longs.len(), 586);
        assert_eq!(container.values[0], 5);
        assert_eq!(container.values[1], 300);
        assert_eq!(container.state(1), 300);
        assert_eq!(container.non_air(), 2);
        assert_eq!(reader.remaining(), 0);
    }

    #[test]
    fn illegal_palette_and_data_lengths_are_refused() {
        // A palette longer than 2^bits.
        let mut data = vec![4];
        data.extend_from_slice(&codec::varint(20));
        let mut reader = Reader::new(&data);
        assert!(matches!(
            decode_palette(&mut reader, "block states", "block"),
            Err(PlayError::InvalidField { .. })
        ));

        // A data-long count that does not match the documented packing.
        let mut data = vec![4];
        data.extend_from_slice(&codec::varint(2));
        data.extend_from_slice(&codec::varint(3));
        data.extend_from_slice(&codec::varint(7));
        data.extend_from_slice(&codec::varint(255));
        let mut reader = Reader::new(&data);
        assert!(matches!(
            decode_palette(&mut reader, "block states", "block"),
            Err(PlayError::InvalidField { .. })
        ));
    }

    #[test]
    fn reader_booleans_are_strict() {
        let mut reader = Reader::new(&[2]);
        assert!(matches!(reader.bool(), Err(PlayError::InvalidField { .. })));
        let mut reader = Reader::new(&[1]);
        assert!(reader.bool().expect("boolean 1"));
    }
}
