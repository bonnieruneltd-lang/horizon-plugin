//! I2b over real loopback TCP: the play handshake (Join Game), the chunk
//! stream, keep-alive and the bounded outbound queue.
//!
//! Every test drives a real `TcpStream` against `Server::bind(port = 0)` with the
//! independent client from `tests/common` (it builds the compressed wire format
//! itself). The Join Game body and the chunk payload are then parsed by code in
//! this file: the chunk by the I2a `spec` reader, which is a second
//! implementation of the documented format, not the server's decoder.
//!
//! The assertions are the protocol's, not the encoder's: the biome list must have
//! `the_void` at index 0 and `plains` at index 1 (the fixture's `TEST_BIOME`), the
//! dimension type must be the real overworld column, and the section palettes
//! must carry **vanilla 763 ids** (`stone = 1` in section 0).

mod common;

#[allow(dead_code)]
mod spec;

use common::*;
use horizon_core::wire::{read_string, VarInt};
use horizon_nbt::NbtTag;
use horizon_server::net::status::StatusInfo;
use horizon_server::world::registry::BlockRegistry;
use horizon_server::world::{fixture, vanilla};
use horizon_ui::{clientbound, serverbound};
use std::net::SocketAddr;
use std::path::Path;

fn test_config(
    dir: &Path,
    keep_alive: u64,
    timeout: u64,
    threshold: i32,
) -> horizon_server::ServerConfig {
    load_config(dir, |rules| {
        rules.server.port = 0;
        rules.server.motd = "Horizon join test".to_string();
        rules.server.max_players = 20;
        rules.server.region_ids = vec![];
        rules.server.shutdown_drain_secs = 10;
        rules.server.compression_threshold = threshold;
        rules.server.keep_alive_secs = keep_alive;
        rules.server.keep_alive_timeout_secs = timeout;
    })
}

/// Handshake + login through `Login Success`, leaving the client in play with the
/// negotiated compression. Protocol 763 has no `Login Acknowledged`.
fn log_in(addr: SocketAddr, name: &str, threshold: i32) -> ProtocolClient {
    let mut client = ProtocolClient::connect(addr).expect("connect");
    client
        .send_frame(&fixture_hex("handshake_login")[1..])
        .expect("handshake");
    let start = horizon_server::net::login::LoginStart {
        name: name.to_string(),
        uuid: None,
    };
    client
        .send_frame(&start.encode().expect("login start encodes"))
        .expect("login start");
    let set_compression = client.read_frame().expect("set compression");
    assert_eq!(
        set_compression,
        horizon_server::net::login::encode_set_compression(threshold)
    );
    client.enable_compression(threshold);
    let success = client.read_frame().expect("login success");
    assert_eq!(success[0], 0x02, "Login Success id");
    client
}

/// Sequential reads over one payload, asserting rather than returning.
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

    fn u8(&mut self) -> u8 {
        self.take(1)[0]
    }

    fn i8(&mut self) -> i8 {
        self.u8() as i8
    }

    fn bool(&mut self) -> bool {
        self.u8() != 0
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

    fn nbt(&mut self) -> NbtTag {
        let mut cursor = std::io::Cursor::new(&self.bytes[self.pos..]);
        let named = horizon_nbt::read_named(&mut cursor).expect("network NBT");
        self.pos += cursor.position() as usize;
        assert_eq!(named.name, "", "network NBT roots are unnamed");
        named.tag
    }
}

/// Reads one frame and asserts its packet id.
fn expect_frame(client: &mut ProtocolClient, expected: i32, label: &str) -> Vec<u8> {
    let payload = client
        .read_frame()
        .unwrap_or_else(|error| panic!("{label}: read frame: {error}"));
    let (id, _) = VarInt::read_from(&payload).expect("packet id");
    assert_eq!(id.value(), expected, "{label}: packet id");
    payload
}

#[test]
fn join_streams_the_fixture_world_then_answers_keep_alive() {
    let dir = tempfile::tempdir().expect("tempdir");
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .build()
        .expect("runtime");
    let server = runtime.block_on(InProcessServer::start(test_config(dir.path(), 1, 5, 256)));
    let addr = server.addr();

    let mut client = log_in(addr, "Steve", 256);

    // ---- 1. Join Game -------------------------------------------------------
    let payload = expect_frame(&mut client, clientbound::JOIN_GAME, "join game");
    let mut fields = Fields::new(&payload);
    assert_eq!(fields.var_int(), clientbound::JOIN_GAME, "Join Game id");
    assert_eq!(
        fields.int(),
        horizon_server::net::join::PLAYER_ENTITY_ID,
        "entity id"
    );
    assert!(!fields.bool(), "not hardcore");
    assert_eq!(fields.u8(), 1, "creative");
    assert_eq!(fields.i8(), -1, "previous gamemode is none");
    assert_eq!(fields.var_int(), 1, "one world name");
    assert_eq!(fields.string(), "minecraft:overworld", "world name element");

    // The registry codec: two biomes, the fixture's index resolves to plains.
    let codec = fields.nbt();
    let root = codec.as_compound().expect("codec is a compound");
    let biomes = root
        .get("minecraft:worldgen/biome")
        .expect("biome registry")
        .get_list("value")
        .expect("biome values");
    assert_eq!(biomes.len(), 2, "two biomes");
    assert_eq!(biomes[0].get_str("name"), Some("minecraft:the_void"));
    assert_eq!(biomes[0].get_i32("id"), Some(0), "the_void is index 0");
    assert_eq!(biomes[1].get_str("name"), Some("minecraft:plains"));
    assert_eq!(
        biomes[1].get_i32("id"),
        Some(fixture::TEST_BIOME as i32),
        "the fixture's biome index is plains"
    );
    let dimensions = root
        .get("minecraft:dimension_type")
        .expect("dimension registry")
        .get_list("value")
        .expect("dimension values");
    assert_eq!(dimensions.len(), 1, "one dimension");
    assert_eq!(dimensions[0].get_str("name"), Some("minecraft:overworld"));
    let element = dimensions[0].get("element").expect("dimension element");
    assert_eq!(element.get_i32("min_y"), Some(-64), "min_y");
    assert_eq!(element.get_i32("height"), Some(384), "height");
    assert_eq!(
        element.get_i32("logical_height"),
        Some(384),
        "logical height"
    );

    assert_eq!(
        fields.string(),
        "minecraft:overworld",
        "dimension type identifier"
    );
    assert_eq!(fields.string(), "minecraft:overworld", "world name");
    assert_eq!(fields.long(), 0, "hashed seed");
    assert_eq!(fields.var_int(), 20, "max players from config");
    assert_eq!(fields.var_int(), 2, "view distance");
    assert_eq!(fields.var_int(), 2, "simulation distance");
    assert!(!fields.bool(), "reduced debug info");
    assert!(fields.bool(), "enable respawn screen");
    assert!(!fields.bool(), "not debug");
    assert!(!fields.bool(), "not flat");
    assert!(!fields.bool(), "no death location");
    assert_eq!(fields.var_int(), 0, "portal cooldown");
    assert_eq!(
        fields.pos,
        payload.len(),
        "no trailing bytes after Join Game"
    );
    // Reported in the I2b PR body: 1014-byte body plus the one-byte `0x28` id.
    assert_eq!(payload.len(), 1_015, "pinned Join Game payload length");

    // ---- 2. Set Center Chunk ------------------------------------------------
    let center = expect_frame(&mut client, clientbound::SET_CENTER_CHUNK, "centre chunk");
    // 763's Update View Position: two VarInts, so three payload bytes for the
    // fixture's chunk (0, 0) — not an Int plus a VarInt.
    assert_eq!(center.len(), 3, "id + two one-byte VarInts");
    assert_eq!(&center[1..], &[0x00, 0x00], "chunk (0, 0) body");
    let mut fields = Fields::new(&center);
    assert_eq!(fields.var_int(), clientbound::SET_CENTER_CHUNK);
    assert_eq!(fields.var_int(), fixture::TEST_CHUNK_X, "chunk x");
    assert_eq!(fields.var_int(), fixture::TEST_CHUNK_Z, "chunk z");
    assert_eq!(fields.pos, center.len(), "no trailing bytes");

    // ---- 3. Synchronize Player Position ------------------------------------
    let position = expect_frame(&mut client, clientbound::PLAYER_POSITION, "player position");
    // Seven fields: 34 body bytes, no dismount boolean in 763.
    assert_eq!(position.len(), 35, "id + 34-byte body");
    let mut fields = Fields::new(&position);
    assert_eq!(fields.var_int(), clientbound::PLAYER_POSITION);
    assert_eq!(fields.double(), 8.5, "x");
    assert_eq!(fields.double(), 100.0, "y");
    assert_eq!(fields.double(), 8.5, "z");
    assert_eq!(fields.float(), 0.0, "yaw");
    assert_eq!(fields.float(), 0.0, "pitch");
    assert_eq!(fields.u8(), 0, "relative flags");
    let teleport_id = fields.var_int();
    assert_eq!(teleport_id, 1, "teleport id");
    assert_eq!(fields.pos, position.len(), "no eighth field");

    // The client confirms the teleport: accepted, not an unknown packet.
    let mut ack = VarInt::new(serverbound::CONFIRM_TELEPORTATION).to_bytes();
    VarInt::new(teleport_id).write_to(&mut ack);
    client.send_frame(&ack).expect("confirm teleportation");

    // ---- 4. Chunk Data and Update Light ------------------------------------
    let chunk = expect_frame(&mut client, clientbound::CHUNK_DATA, "chunk data");
    let decoded = spec::chunk(&chunk, clientbound::CHUNK_DATA, 9);
    assert_eq!(
        &chunk[1..],
        fixture_hex("chunk/client_column_0_0"),
        "socket body is byte-identical to the translated client-path golden"
    );
    assert_eq!((decoded.x, decoded.z), (0, 0), "the fixture column");
    assert_eq!(
        decoded.sections.len(),
        fixture::layout().section_count(),
        "24 sections, derived from the declared dimension height"
    );
    assert_eq!(decoded.heightmaps.len(), 4, "four heightmaps");
    assert!(decoded.block_entities.is_empty(), "no block entities yet");
    assert!(decoded.light.trust_edges, "trust edges");

    // Section 0 is all stone: the *vanilla* state id 1, not Horizon's 1.
    let stone = &decoded.sections[0];
    assert_eq!(stone.non_air, 4096);
    assert_eq!(
        stone.states.palette,
        vec![1],
        "section 0 is a single vanilla stone state"
    );
    assert_eq!(stone.states.long_count, 0, "single value has no data longs");
    assert!(
        stone.states.values.iter().all(|value| *value == 1),
        "every block is stone = 1"
    );
    assert_eq!(
        stone.biomes.values,
        vec![fixture::TEST_BIOME; 64],
        "biome index 1 (plains) in every cell"
    );

    // Section 1: iron ore / stone / deepslate as 125 / 1 / 22450.
    let mixed = &decoded.sections[1];
    assert_eq!(mixed.non_air, 4096);
    assert_eq!(
        mixed.states.palette,
        vec![125, 1, 22_450],
        "first-seen order: iron ore, stone, deepslate"
    );
    assert_eq!(mixed.states.bits, 4, "section 1 is indirect at 4 bits");
    assert_eq!(mixed.states.long_count, 256, "16 entries per long");
    assert_eq!(mixed.states.values[0], 125, "index 0 is iron ore");
    assert_eq!(mixed.states.values[1], 1, "index 1 is stone");
    assert_eq!(mixed.states.values[13], 22_450, "index 13 is deepslate");

    // Section 2 holds every registered state, so every vanilla id appears.
    let varied = &decoded.sections[2];
    assert_eq!(
        varied.states.bits, 4,
        "12 distinct translated states fit a 4-bit indirect palette"
    );
    assert_eq!(varied.states.long_count, 256, "16 entries per long");
    assert_eq!(
        varied.states.palette.len(),
        12,
        "all mapped ids are present"
    );
    let mut palette = varied.states.palette.clone();
    palette.sort_unstable();
    assert_eq!(
        palette,
        vec![0, 1, 9, 10, 15, 79, 80, 125, 127, 519, 535, 22_450],
        "the full mapped palette"
    );
    assert_eq!(
        &varied.states.values[..12],
        &[0, 1, 22_450, 125, 127, 10, 9, 79, 15, 519, 80, 535],
        "the first twelve blocks are Horizon ids 0..=11, mapped"
    );

    for (index, section) in decoded.sections[3..].iter().enumerate() {
        assert_eq!(section.non_air, 0, "section {} is empty", index + 3);
        assert_eq!(
            section.states.bits,
            0,
            "section {} is single-valued",
            index + 3
        );
        assert_eq!(section.states.palette, vec![0], "air");
        assert_eq!(
            section.states.long_count,
            0,
            "section {} has no data array",
            index + 3
        );
    }

    // ---- 5. Keep-alive still works after the world ------------------------
    let keep_alive = expect_frame(&mut client, clientbound::KEEP_ALIVE, "keep alive");
    let mut fields = Fields::new(&keep_alive);
    assert_eq!(fields.var_int(), clientbound::KEEP_ALIVE);
    let first = fields.long();
    assert_eq!(first, 1, "first keep-alive");
    let mut echo = VarInt::new(serverbound::KEEP_ALIVE).to_bytes();
    echo.extend_from_slice(&first.to_be_bytes());
    client.send_frame(&echo).expect("keep alive echo");

    let next = expect_frame(&mut client, clientbound::KEEP_ALIVE, "second keep alive");
    let mut fields = Fields::new(&next);
    assert_eq!(fields.var_int(), clientbound::KEEP_ALIVE);
    assert_eq!(fields.long(), first + 1, "the echo was accepted");

    drop(client);
    let report = runtime.block_on(server.shutdown()).expect("drain");
    assert_eq!(report.connections_aborted, 0, "no leaked connection task");
    assert_eq!(report.connections_accepted, 1);
}

#[test]
fn a_wrong_teleport_id_is_refused_with_a_reason() {
    let dir = tempfile::tempdir().expect("tempdir");
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .build()
        .expect("runtime");
    let server = runtime.block_on(InProcessServer::start(test_config(dir.path(), 30, 60, 256)));
    let addr = server.addr();

    let mut client = log_in(addr, "Steve", 256);
    // Read past the bootstrap without confirming teleport 1.
    let mut ids = Vec::new();
    for _ in 0..4 {
        let payload = client.read_frame().expect("bootstrap frame");
        let (id, _) = VarInt::read_from(&payload).expect("packet id");
        ids.push(id.value());
    }
    assert_eq!(
        ids,
        vec![
            clientbound::JOIN_GAME,
            clientbound::SET_CENTER_CHUNK,
            clientbound::PLAYER_POSITION,
            clientbound::CHUNK_DATA,
        ],
        "the bootstrap is complete but unconfirmed"
    );

    let mut ack = VarInt::new(serverbound::CONFIRM_TELEPORTATION).to_bytes();
    VarInt::new(99).write_to(&mut ack);
    client.send_frame(&ack).expect("wrong teleport id");

    let disconnect = client
        .read_frame_or_eof()
        .expect("read disconnect")
        .expect("the server must send a disconnect");
    let (id, reason) = decode_disconnect(&disconnect);
    assert_eq!(id, clientbound::DISCONNECT, "play disconnect id");
    assert!(
        reason.contains("Teleport id mismatch: expected 1, got 99"),
        "{reason}"
    );

    drop(client);
    let report = runtime.block_on(server.shutdown()).expect("drain");
    assert_eq!(report.connections_aborted, 0);
}

#[test]
fn every_registry_entry_has_a_vanilla_763_state_id() {
    // The brief's registry data, pinned row by row: air 0, stone 1, dirt 10,
    // grass_block 9, oak_planks 15, bedrock 79, water 80, iron_ore 125,
    // coal_ore 127, glass 519, sandstone 535, deepslate 22450 (axis=y).
    let expected: &[(u32, u32)] = &[
        (0, 0),
        (1, 1),
        (2, 22_450),
        (3, 125),
        (4, 127),
        (5, 10),
        (6, 9),
        (7, 79),
        (8, 15),
        (9, 519),
        (10, 80),
        (11, 535),
    ];
    let registry = BlockRegistry::protocol_763();
    assert_eq!(
        registry.states().len(),
        expected.len(),
        "the mapping table covers every registered state"
    );
    assert_eq!(
        vanilla::VANILLA_STATE_IDS,
        expected,
        "the mapping table is the pinned one"
    );
    for (state, (horizon, vanilla)) in registry.states().iter().zip(expected) {
        assert_eq!(state.id, *horizon);
        assert_eq!(
            vanilla::vanilla_state(state.id),
            Ok(*vanilla),
            "{} has a vanilla 763 state id",
            state.name
        );
    }
    // A missing mapping is refused, never sent as air.
    assert!(matches!(
        vanilla::vanilla_state(12),
        Err(horizon_server::world::WorldError::NoVanillaMapping { id: 12 })
    ));
}

/// A `ConnectionContext` for a config, built the way `runtime` builds it.
fn session_context(
    config: &horizon_server::ServerConfig,
    outbound_depth: Option<usize>,
) -> horizon_server::net::connection::ConnectionContext {
    let status = std::sync::Arc::new(StatusInfo::from_config(config));
    let context = horizon_server::net::connection::ConnectionContext::from_config(config, status);
    match outbound_depth {
        Some(depth) => context.with_outbound_depth(depth),
        None => context,
    }
}

#[test]
fn a_full_outbound_queue_disconnects_instead_of_growing() {
    use horizon_server::net::connection::SessionEnd;

    let dir = tempfile::tempdir().expect("tempdir");
    let config = test_config(dir.path(), 30, 60, 256);
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .build()
        .expect("runtime");
    let listener = runtime
        .block_on(tokio::net::TcpListener::bind("127.0.0.1:0"))
        .expect("bind ephemeral port");
    let addr = listener.local_addr().expect("local addr");
    // Depth 2 cannot hold the four-packet bootstrap: the third packet is refused.
    let context = session_context(&config, Some(2));

    let client = std::thread::spawn(move || {
        let mut client = ProtocolClient::connect(addr).expect("connect");
        let mut ids = Vec::new();
        for _ in 0..2 {
            let payload = client.read_frame().expect("bootstrap frame");
            let (id, _) = VarInt::read_from(&payload).expect("packet id");
            ids.push(id.value());
        }
        let disconnect = client
            .read_frame_or_eof()
            .expect("read after the queue overflow")
            .expect("the server must send a disconnect, not just close");
        (ids, decode_disconnect(&disconnect), client.closed())
    });

    let end = runtime.block_on(async {
        let (mut stream, _) = listener.accept().await.expect("accept");
        let (_sender, mut shutdown) = tokio::sync::watch::channel(false);
        horizon_server::net::connection::play_session(
            &mut stream,
            &context,
            None,
            &mut shutdown,
            None,
        )
        .await
    });

    let (ids, (disconnect_id, reason), closed) = client.join().expect("client thread");
    assert_eq!(
        end.expect("session"),
        SessionEnd::OutboundOverflow {
            id: clientbound::PLAYER_POSITION
        },
        "the refused packet ends the session"
    );
    assert_eq!(
        ids,
        vec![clientbound::JOIN_GAME, clientbound::SET_CENTER_CHUNK],
        "only the two packets that fitted were written"
    );
    assert_eq!(disconnect_id, clientbound::DISCONNECT, "play disconnect id");
    assert!(
        reason.contains("Outbound queue"),
        "the reason names the cause: {reason}"
    );
    assert!(closed, "the connection closes after the disconnect");
}

#[test]
fn an_adapter_packet_is_drained_from_the_outbound_channel() {
    use horizon_server::net::outbound::{outbound_channel, Outbound};
    use horizon_server::net::state::ClientboundId;

    let dir = tempfile::tempdir().expect("tempdir");
    let config = test_config(dir.path(), 30, 60, 256);
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .build()
        .expect("runtime");
    let listener = runtime
        .block_on(tokio::net::TcpListener::bind("127.0.0.1:0"))
        .expect("bind ephemeral port");
    let addr = listener.local_addr().expect("local addr");
    let context = session_context(&config, None);

    // A future region adapter's send path: bounded, non-blocking, no lock. The
    // packet is queued before the session starts and must be drained after the
    // bootstrap, on the session's own select loop.
    let (sender, receiver) = outbound_channel(4);
    sender
        .send(Outbound::new(
            ClientboundId(clientbound::SET_CENTER_CHUNK),
            horizon_server::net::join::encode_set_center_chunk_body(4, -3),
        ))
        .expect("the adapter's packet fits the channel");

    let client = std::thread::spawn(move || {
        let mut client = ProtocolClient::connect(addr).expect("connect");
        let mut frames = Vec::new();
        for _ in 0..5 {
            let payload = client.read_frame().expect("frame");
            let (id, _) = VarInt::read_from(&payload).expect("packet id");
            frames.push((id.value(), payload));
        }
        frames
    });

    let end = runtime.block_on(async {
        let (mut stream, _) = listener.accept().await.expect("accept");
        let (_sender, mut shutdown) = tokio::sync::watch::channel(false);
        horizon_server::net::connection::play_session(
            &mut stream,
            &context,
            None,
            &mut shutdown,
            Some(receiver),
        )
        .await
    });

    let frames = client.join().expect("client thread");
    let ids: Vec<i32> = frames.iter().map(|(id, _)| *id).collect();
    assert_eq!(
        ids,
        vec![
            clientbound::JOIN_GAME,
            clientbound::SET_CENTER_CHUNK,
            clientbound::PLAYER_POSITION,
            clientbound::CHUNK_DATA,
            clientbound::SET_CENTER_CHUNK,
        ],
        "bootstrap first, then the adapter's packet from the channel"
    );
    let mut fields = Fields::new(&frames[4].1);
    assert_eq!(fields.var_int(), clientbound::SET_CENTER_CHUNK);
    assert_eq!(fields.var_int(), 4, "the adapter's chunk x");
    assert_eq!(fields.var_int(), -3, "the adapter's chunk z");
    assert_eq!(fields.pos, frames[4].1.len());

    // The client dropped after reading its frames, so the session ends on EOF.
    assert_eq!(
        end.expect("session"),
        horizon_server::net::connection::SessionEnd::ClientClosed
    );
}
