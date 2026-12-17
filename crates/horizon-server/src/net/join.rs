//! Join Game and the two play-state bootstrap packets (I2b).
//!
//! Protocol 763 `Login (Join Game)` — id from
//! `horizon_ui::proto::clientbound::JOIN_GAME`, never written down here:
//!
//! ```text
//! Int entity id
//! Boolean hardcore
//! Unsigned Byte gamemode            (1 = creative for the test server)
//! Byte previous gamemode            (-1 = none)
//! Array<Identifier> world names     (VarInt count, then one `minecraft:overworld`)
//! NBT registry codec                (unnamed root: dimension_type + worldgen/biome)
//! Identifier dimension type         `minecraft:overworld`
//! Identifier world name             `minecraft:overworld`
//! Long hashed seed                  0
//! VarInt max players
//! VarInt view distance              2
//! VarInt simulation distance        2
//! Boolean reduced debug info        false
//! Boolean enable respawn screen     true
//! Boolean is debug                  false
//! Boolean is flat                   false
//! Boolean has death location        false
//! VarInt portal cooldown            0
//! ```
//!
//! The registry codec carries two registries: `minecraft:dimension_type` with
//! the one overworld entry the chunk column's `ColumnLayout::OVERWORLD` needs
//! (min_y -64, height 384) and `minecraft:worldgen/biome` where **index 0 is
//! `minecraft:the_void` and index 1 is `minecraft:plains`** — the fixture's
//! sections carry biome index [`fixture::TEST_BIOME`] (1), so that index must be
//! a real biome. The biome elements hold the 1.20.1 climate settings and effects
//! (the fields the client's network biome codec reads).
//!
//! The other two packets are the rest of the handshake a 763 client needs before
//! it can render a chunk:
//!
//! ```text
//! Set Center Chunk          VarInt chunk x, VarInt chunk z
//! Synchronize Player Position
//!   Double x, y, z; Float yaw, pitch; Byte flags; VarInt teleport id
//! ```
//!
//! Both layouts are pinned byte for byte by a unit test (and by
//! `tests/join_state.rs`): 763's Set Center Chunk is two VarInts — an `Int` x
//! would leave three trailing bytes in the frame — and Synchronize Player
//! Position is seven fields, with no dismount boolean (that field is newer than
//! 763).
//!
//! The client echoes the teleport id on `serverbound::CONFIRM_TELEPORTATION`;
//! the play loop accepts that echo (it is what completes the teleport).
//!
//! [`fixture::TEST_BIOME`]: crate::world::fixture::TEST_BIOME

use crate::net::state::ClientboundId;
use horizon_core::wire::{write_string, VarInt, WireError};
use horizon_nbt::{NamedTag, NbtTag};

/// Entity id the server gives the joining player.
///
/// There is no entity registry until I3, so every session uses this id; nothing
/// in I2b references another entity, so a shared id is observable but harmless.
pub const PLAYER_ENTITY_ID: i32 = 1;
/// Creative mode: the test server has no survival rules yet.
pub const GAMEMODE_CREATIVE: u8 = 1;
/// `previous gamemode` sentinel: the player has no previous game mode.
pub const PREVIOUS_GAMEMODE_NONE: i8 = -1;
/// The dimension identifier the codec declares and the payload names.
pub const OVERWORLD: &str = "minecraft:overworld";
/// View distance the server announces (2 chunks).
pub const VIEW_DISTANCE: i32 = 2;
/// Simulation distance the server announces.
pub const SIMULATION_DISTANCE: i32 = 2;
/// Teleport id of the bootstrap `Synchronize Player Position`.
pub const TELEPORT_ID: i32 = 1;
/// Where the player spawns (block centre, above the fixture column).
pub const SPAWN_X: f64 = 8.5;
/// Spawn y: above the fixture's highest block (y 46).
pub const SPAWN_Y: f64 = 100.0;
/// Spawn z.
pub const SPAWN_Z: f64 = 8.5;

/// One `Join Game` payload's variable fields plus the pinned constants.
#[derive(Debug, Clone, PartialEq)]
pub struct JoinGame {
    pub entity_id: i32,
    pub hardcore: bool,
    pub gamemode: u8,
    pub previous_gamemode: i8,
    pub world_names: Vec<String>,
    pub dimension_type: String,
    pub world_name: String,
    pub hashed_seed: i64,
    pub max_players: i32,
    pub view_distance: i32,
    pub simulation_distance: i32,
    pub reduced_debug: bool,
    pub enable_respawn_screen: bool,
    pub is_debug: bool,
    pub is_flat: bool,
    pub has_death_location: bool,
    pub portal_cooldown: i32,
}

impl JoinGame {
    /// The I2b join: creative, one overworld, no death location, 2-chunk view.
    pub fn server(max_players: i32) -> Self {
        Self {
            entity_id: PLAYER_ENTITY_ID,
            hardcore: false,
            gamemode: GAMEMODE_CREATIVE,
            previous_gamemode: PREVIOUS_GAMEMODE_NONE,
            world_names: vec![OVERWORLD.to_string()],
            dimension_type: OVERWORLD.to_string(),
            world_name: OVERWORLD.to_string(),
            hashed_seed: 0,
            max_players,
            view_distance: VIEW_DISTANCE,
            simulation_distance: SIMULATION_DISTANCE,
            reduced_debug: false,
            enable_respawn_screen: true,
            is_debug: false,
            is_flat: false,
            has_death_location: false,
            portal_cooldown: 0,
        }
    }
}

/// The bootstrap `Synchronize Player Position` fields (protocol 763: seven
/// fields, no dismount boolean).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PlayerPosition {
    pub x: f64,
    pub y: f64,
    pub z: f64,
    pub yaw: f32,
    pub pitch: f32,
    pub flags: u8,
    pub teleport_id: i32,
}

impl PlayerPosition {
    /// The I2b spawn teleport (relative flags 0, teleport id 1).
    pub const fn spawn() -> Self {
        Self {
            x: SPAWN_X,
            y: SPAWN_Y,
            z: SPAWN_Z,
            yaw: 0.0,
            pitch: 0.0,
            flags: 0,
            teleport_id: TELEPORT_ID,
        }
    }
}

/// Encodes the `Join Game` body (everything after the packet id).
pub fn encode_join_game_body(join: &JoinGame) -> Result<Vec<u8>, WireError> {
    let mut out = Vec::with_capacity(2048);
    out.extend_from_slice(&join.entity_id.to_be_bytes());
    out.push(join.hardcore as u8);
    out.push(join.gamemode);
    out.push(join.previous_gamemode as u8);
    VarInt::new(join.world_names.len() as i32).write_to(&mut out);
    for name in &join.world_names {
        write_string(&mut out, name)?;
    }
    out.extend_from_slice(&horizon_nbt::to_bytes(&NamedTag::root(dimension_codec())));
    write_string(&mut out, &join.dimension_type)?;
    write_string(&mut out, &join.world_name)?;
    out.extend_from_slice(&join.hashed_seed.to_be_bytes());
    VarInt::new(join.max_players).write_to(&mut out);
    VarInt::new(join.view_distance).write_to(&mut out);
    VarInt::new(join.simulation_distance).write_to(&mut out);
    out.push(join.reduced_debug as u8);
    out.push(join.enable_respawn_screen as u8);
    out.push(join.is_debug as u8);
    out.push(join.is_flat as u8);
    out.push(join.has_death_location as u8);
    VarInt::new(join.portal_cooldown).write_to(&mut out);
    Ok(out)
}

/// Encodes a whole `Join Game` payload: the UI table's id, then the body.
pub fn encode_join_game(id: ClientboundId, join: &JoinGame) -> Result<Vec<u8>, WireError> {
    let body = encode_join_game_body(join)?;
    let mut out = Vec::with_capacity(body.len() + 5);
    VarInt::new(id.0).write_to(&mut out);
    out.extend_from_slice(&body);
    Ok(out)
}

/// Encodes the `Set Center Chunk` body: `VarInt chunk x, VarInt chunk z`.
///
/// 763 calls it "Update View Position" and both coordinates are VarInts; writing
/// x as an `Int` leaves three trailing bytes a client would have to skip.
pub fn encode_set_center_chunk_body(x: i32, z: i32) -> Vec<u8> {
    let mut out = Vec::with_capacity(10);
    VarInt::new(x).write_to(&mut out);
    VarInt::new(z).write_to(&mut out);
    out
}

/// Encodes the `Synchronize Player Position` body (34 bytes for teleport id 1).
pub fn encode_player_position_body(position: &PlayerPosition) -> Vec<u8> {
    let mut out = Vec::with_capacity(34);
    out.extend_from_slice(&position.x.to_be_bytes());
    out.extend_from_slice(&position.y.to_be_bytes());
    out.extend_from_slice(&position.z.to_be_bytes());
    out.extend_from_slice(&position.yaw.to_be_bytes());
    out.extend_from_slice(&position.pitch.to_be_bytes());
    out.push(position.flags);
    VarInt::new(position.teleport_id).write_to(&mut out);
    out
}

/// Biome index of `minecraft:the_void` in the codec (unused by the fixture).
pub const BIOME_THE_VOID: i32 = 0;
/// Biome index of `minecraft:plains` — the index `fixture::TEST_BIOME` uses.
pub const BIOME_PLAINS: i32 = 1;

/// The registry codec the `Join Game` packet carries, as an unnamed root tag.
///
/// `minecraft:dimension_type` declares one `minecraft:overworld` entry matching
/// the fixture column (`min_y` -64, `height` 384). `minecraft:worldgen/biome`
/// declares `the_void` at index 0 and `plains` at index 1, so a chunk section
/// whose biome container carries value 1 (the fixture's `TEST_BIOME`) resolves
/// to plains.
pub fn dimension_codec() -> NbtTag {
    NbtTag::compound([
        (
            "minecraft:dimension_type",
            registry("minecraft:dimension_type", vec![overworld_dimension_type()]),
        ),
        (
            "minecraft:worldgen/biome",
            registry(
                "minecraft:worldgen/biome",
                vec![
                    biome_entry(
                        "minecraft:the_void",
                        BIOME_THE_VOID,
                        // Vanilla the_void: no precipitation, neutral climate.
                        BiomeClimate {
                            temperature: 0.5,
                            downfall: 0.5,
                            has_precipitation: false,
                            sky_color: 8_103_167,
                            fog_color: 12_638_463,
                            water_color: 4_159_204,
                            water_fog_color: 329_011,
                        },
                    ),
                    biome_entry(
                        "minecraft:plains",
                        BIOME_PLAINS,
                        // Vanilla plains: rain, temperate.
                        BiomeClimate {
                            temperature: 0.8,
                            downfall: 0.4,
                            has_precipitation: true,
                            sky_color: 7_907_327,
                            fog_color: 12_638_463,
                            water_color: 4_159_204,
                            water_fog_color: 329_011,
                        },
                    ),
                ],
            ),
        ),
    ])
}

/// One registry: `{ type: <kind>, value: [entries...] }`.
fn registry(kind: &str, values: Vec<NbtTag>) -> NbtTag {
    NbtTag::compound([
        ("type", NbtTag::String(kind.to_string())),
        ("value", NbtTag::List(values)),
    ])
}

/// One registry entry: `{ name, id, element }`.
fn entry(name: &str, id: i32, element: NbtTag) -> NbtTag {
    NbtTag::compound([
        ("name", NbtTag::String(name.to_string())),
        ("id", NbtTag::Int(id)),
        ("element", element),
    ])
}

/// The one dimension type the fixture column needs.
fn overworld_dimension_type() -> NbtTag {
    entry(
        OVERWORLD,
        0,
        NbtTag::compound([
            ("piglin_safe", NbtTag::Byte(0)),
            ("natural", NbtTag::Byte(1)),
            ("ambient_light", NbtTag::Float(0.0)),
            (
                "infiniburn",
                NbtTag::String("#minecraft:infiniburn_overworld".into()),
            ),
            ("respawn_anchor_works", NbtTag::Byte(0)),
            ("has_skylight", NbtTag::Byte(1)),
            ("bed_works", NbtTag::Byte(1)),
            ("effects", NbtTag::String(OVERWORLD.into())),
            ("has_raids", NbtTag::Byte(1)),
            // The real overworld column: the chunk packet carries 24 sections.
            ("min_y", NbtTag::Int(-64)),
            ("height", NbtTag::Int(384)),
            ("logical_height", NbtTag::Int(384)),
            ("coordinate_scale", NbtTag::Double(1.0)),
            ("ultrawarm", NbtTag::Byte(0)),
            ("has_ceiling", NbtTag::Byte(0)),
            ("monster_spawn_block_light_limit", NbtTag::Int(0)),
            // A constant IntProvider: no extra spawn light.
            ("monster_spawn_light_level", NbtTag::Int(0)),
        ]),
    )
}

/// The climate settings and effects a 1.20.1 client reads for a biome.
struct BiomeClimate {
    temperature: f32,
    downfall: f32,
    has_precipitation: bool,
    sky_color: i32,
    fog_color: i32,
    water_color: i32,
    water_fog_color: i32,
}

/// One `minecraft:worldgen/biome` entry.
fn biome_entry(name: &str, id: i32, climate: BiomeClimate) -> NbtTag {
    entry(
        name,
        id,
        NbtTag::compound([
            ("temperature", NbtTag::Float(climate.temperature)),
            ("downfall", NbtTag::Float(climate.downfall)),
            (
                "has_precipitation",
                NbtTag::Byte(climate.has_precipitation as i8),
            ),
            (
                "effects",
                NbtTag::compound([
                    ("sky_color", NbtTag::Int(climate.sky_color)),
                    ("fog_color", NbtTag::Int(climate.fog_color)),
                    ("water_color", NbtTag::Int(climate.water_color)),
                    ("water_fog_color", NbtTag::Int(climate.water_fog_color)),
                ]),
            ),
        ]),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::world::fixture;
    use horizon_core::wire::read_string;

    /// A minimal sequential reader over a Join Game body. It asserts rather than
    /// returns, so any layout drift panics with the field that moved.
    struct Fields<'a> {
        bytes: &'a [u8],
        pos: usize,
    }

    impl<'a> Fields<'a> {
        fn new(bytes: &'a [u8]) -> Self {
            Self { bytes, pos: 0 }
        }

        fn take(&mut self, count: usize) -> &'a [u8] {
            assert!(
                self.bytes.len() - self.pos >= count,
                "truncated at {}: {count} bytes needed, {} left",
                self.pos,
                self.bytes.len() - self.pos
            );
            let slice = &self.bytes[self.pos..self.pos + count];
            self.pos += count;
            slice
        }

        fn int(&mut self) -> i32 {
            let bytes = self.take(4);
            i32::from_be_bytes([bytes[0], bytes[1], bytes[2], bytes[3]])
        }

        fn long(&mut self) -> i64 {
            let mut array = [0u8; 8];
            array.copy_from_slice(self.take(8));
            i64::from_be_bytes(array)
        }

        fn float(&mut self) -> f32 {
            let mut array = [0u8; 4];
            array.copy_from_slice(self.take(4));
            f32::from_be_bytes(array)
        }

        fn double(&mut self) -> f64 {
            let mut array = [0u8; 8];
            array.copy_from_slice(self.take(8));
            f64::from_be_bytes(array)
        }

        fn byte(&mut self) -> u8 {
            self.take(1)[0]
        }

        fn var_int(&mut self) -> i32 {
            let (value, used) = VarInt::read_from(&self.bytes[self.pos..]).expect("valid VarInt");
            self.pos += used;
            value.value()
        }

        fn string(&mut self) -> String {
            let (value, used) = read_string(&self.bytes[self.pos..]).expect("valid string");
            self.pos += used;
            value
        }

        /// Reads the NBT codec, leaving the cursor after it.
        fn nbt(&mut self) -> NamedTag {
            let mut cursor = std::io::Cursor::new(&self.bytes[self.pos..]);
            let named = horizon_nbt::read_named(&mut cursor).expect("network NBT");
            self.pos += cursor.position() as usize;
            named
        }
    }

    #[test]
    fn join_game_body_pins_the_763_field_order() {
        let join = JoinGame::server(20);
        let body = encode_join_game_body(&join).expect("encode");
        let mut fields = Fields::new(&body);

        assert_eq!(fields.int(), PLAYER_ENTITY_ID, "entity id");
        assert_eq!(fields.byte(), 0, "hardcore");
        assert_eq!(fields.byte(), GAMEMODE_CREATIVE, "gamemode");
        assert_eq!(fields.byte() as i8, PREVIOUS_GAMEMODE_NONE, "previous");
        assert_eq!(fields.var_int(), 1, "one world name");
        assert_eq!(fields.string(), OVERWORLD, "world name element");

        // The registry codec is one unnamed compound tag; parse it back.
        let codec = fields.nbt();
        assert_eq!(codec.name, "", "the network codec root is unnamed");
        let registries = codec.tag.as_compound().expect("codec is a compound");
        assert_eq!(
            registries.keys().cloned().collect::<Vec<_>>(),
            vec![
                "minecraft:dimension_type".to_string(),
                "minecraft:worldgen/biome".to_string()
            ],
            "exactly the two registries, in the encoder's order"
        );

        assert_eq!(fields.string(), OVERWORLD, "dimension type");
        assert_eq!(fields.string(), OVERWORLD, "world name");
        assert_eq!(fields.long(), 0, "hashed seed");
        assert_eq!(fields.var_int(), 20, "max players");
        assert_eq!(fields.var_int(), VIEW_DISTANCE, "view distance");
        assert_eq!(fields.var_int(), SIMULATION_DISTANCE, "simulation distance");
        assert_eq!(fields.byte(), 0, "reduced debug");
        assert_eq!(fields.byte(), 1, "enable respawn screen");
        assert_eq!(fields.byte(), 0, "is debug");
        assert_eq!(fields.byte(), 0, "is flat");
        assert_eq!(fields.byte(), 0, "has death location");
        assert_eq!(fields.var_int(), 0, "portal cooldown");
        assert_eq!(fields.pos, body.len(), "no trailing bytes");

        // The whole payload is the UI table's id followed by this body.
        let payload = encode_join_game(ClientboundId(horizon_ui::clientbound::JOIN_GAME), &join)
            .expect("encode");
        assert_eq!(payload.len(), body.len() + 1);
        // Pinned so a codec change cannot silently resize the first play packet:
        // 1014-byte body + a one-byte `0x28` id. Reported in the I2b PR body.
        assert_eq!(body.len(), 1014, "Join Game body length");
        assert_eq!(payload.len(), 1015, "Join Game payload length");
    }

    #[test]
    fn the_codec_declares_the_overworld_and_two_biomes_in_order() {
        let codec = dimension_codec();
        let root = codec.as_compound().expect("codec is a compound");

        // dimension_type: one entry named minecraft:overworld, id 0, with the
        // real overworld column extent so the 24-section chunk packet parses.
        let dimension = root
            .get("minecraft:dimension_type")
            .expect("dimension registry");
        assert_eq!(dimension.get_str("type"), Some("minecraft:dimension_type"));
        assert_eq!(dimension.get_i32("id"), None, "the id lives on the entry");
        let entries = dimension.get_list("value").expect("dimension values");
        assert_eq!(entries.len(), 1, "exactly one dimension");
        let dimension_entry = &entries[0];
        assert_eq!(dimension_entry.get_str("name"), Some(OVERWORLD));
        assert_eq!(dimension_entry.get_i32("id"), Some(0));
        let element = dimension_entry.get("element").expect("dimension element");
        assert_eq!(element.get_i32("min_y"), Some(-64));
        assert_eq!(element.get_i32("height"), Some(384));
        assert_eq!(element.get_i32("logical_height"), Some(384));
        assert_eq!(element.get_str("effects"), Some(OVERWORLD));
        assert_eq!(element.get_i8("has_skylight"), Some(1));
        assert_eq!(
            element.get_str("infiniburn"),
            Some("#minecraft:infiniburn_overworld")
        );

        // worldgen/biome: the_void at index 0, plains at index 1.
        let biomes = root
            .get("minecraft:worldgen/biome")
            .expect("biome registry");
        assert_eq!(biomes.get_str("type"), Some("minecraft:worldgen/biome"));
        let entries = biomes.get_list("value").expect("biome values");
        assert_eq!(entries.len(), 2, "two biomes");
        assert!(
            entries
                .iter()
                .all(|entry| matches!(entry, NbtTag::Compound(_))),
            "a homogeneous list of compounds"
        );

        let the_void = &entries[BIOME_THE_VOID as usize];
        assert_eq!(the_void.get_str("name"), Some("minecraft:the_void"));
        assert_eq!(the_void.get_i32("id"), Some(BIOME_THE_VOID));
        let void_element = the_void.get("element").expect("biome element");
        assert_eq!(
            void_element.get_i8("has_precipitation"),
            Some(0),
            "the_void has no precipitation"
        );

        let plains = &entries[BIOME_PLAINS as usize];
        assert_eq!(plains.get_str("name"), Some("minecraft:plains"));
        assert_eq!(plains.get_i32("id"), Some(BIOME_PLAINS));
        let plains_element = plains.get("element").expect("biome element");
        assert_eq!(plains_element.get_i8("has_precipitation"), Some(1));
        assert_eq!(
            plains_element
                .get_compound("effects")
                .and_then(|effects| effects.get("sky_color").cloned()),
            Some(NbtTag::Int(7_907_327))
        );
        assert!(
            matches!(plains_element.get("temperature"), Some(NbtTag::Float(_))),
            "temperature is a Float"
        );
        assert_eq!(
            plains_element
                .get_compound("effects")
                .and_then(|effects| effects.get("fog_color").cloned()),
            Some(NbtTag::Int(12_638_463)),
            "a plains fog colour the client resolves"
        );

        // The fixture's biome index must be a declared biome: index 1 = plains.
        assert_eq!(BIOME_PLAINS as u32, fixture::TEST_BIOME);
        assert_ne!(
            BIOME_THE_VOID as u32,
            fixture::TEST_BIOME,
            "the fixture must not land on the_void by accident"
        );
    }

    #[test]
    fn the_bootstrap_packets_pin_their_layouts() {
        // Set Center Chunk is two VarInts: one byte of chunk x and one of chunk z
        // for the fixture's (0, 0). An Int x would be five body bytes.
        let center = encode_set_center_chunk_body(fixture::TEST_CHUNK_X, fixture::TEST_CHUNK_Z);
        assert_eq!(center, vec![0x00, 0x00], "two one-byte VarInts");
        let mut fields = Fields::new(&center);
        assert_eq!(fields.var_int(), 0, "chunk x is a VarInt");
        assert_eq!(fields.var_int(), 0, "chunk z is a VarInt");
        assert_eq!(fields.pos, center.len());
        // Two coordinates beyond the one-byte range still use the VarInt form.
        let far = encode_set_center_chunk_body(1000, -7);
        assert_eq!(far, vec![0xE8, 0x07, 0xF9, 0xFF, 0xFF, 0xFF, 0x0F]);

        // Synchronize Player Position: seven fields, 34 body bytes, no dismount
        // boolean (763 has none).
        let position = PlayerPosition::spawn();
        let body = encode_player_position_body(&position);
        assert_eq!(body.len(), 34, "34-byte body");
        let mut fields = Fields::new(&body);
        assert_eq!(fields.double(), 8.5, "x");
        assert_eq!(fields.double(), 100.0, "y");
        assert_eq!(fields.double(), 8.5, "z");
        assert_eq!(fields.float(), 0.0, "yaw");
        assert_eq!(fields.float(), 0.0, "pitch");
        assert_eq!(fields.byte(), 0, "relative flags");
        assert_eq!(fields.var_int(), TELEPORT_ID, "teleport id");
        assert_eq!(fields.pos, body.len(), "no trailing bytes, no field 8");
    }
}
