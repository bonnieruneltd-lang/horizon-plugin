//! Join and chunk streaming, checked from the wire (milestone I2b).
//!
//! This suite checks the client-path contract from ADR-0002 against the streamed
//! protocol-763 bytes. It independently decodes the body; it does not read the
//! server's client golden or call its encoder. The expectation:
//! after `Login Success` in play the server sends, in this order,
//!
//! ```text
//! 0x28 Join Game              entity id, hardcore, gamemode, world names,
//!                             dimension codec NBT, dimension type, world name,
//!                             hashed seed, max players, view/simulation
//!                             distance, four booleans, death location,
//!                             portal cooldown
//! 0x4E Set Center Chunk       VarInt x, VarInt z
//! 0x3C Synchronize Position   x, y, z, yaw, pitch, flags, teleport id 1
//! 0x24 Chunk Data             chunk (0, 0), 24 sections, light arrays
//! ```
//!
//! The probe answers Confirm Teleportation 0x00 with the teleport id and echo
//! Keep Alive 0x12, exactly as a vanilla client does, so a server that waits for
//! the confirmation before streaming is not penalised.
//!
//! **If I2b is not on the tree yet** every play packet is a keep-alive and the
//! test prints a SKIP naming the missing milestone instead of failing the gate;
//! the moment a Join Game appears the full assertions run. Set
//! `HORIZON_PROBE_REQUIRE_I2B=1` (or run the ignored test) to make absence a
//! failure, which is what the lead runs after the merge.

use horizon_probe::client::{health_check, PROTOCOL_763};
use horizon_probe::codec::ProtoError;
use horizon_probe::harness::{ServerProcess, ServerSpec};
use horizon_probe::nbt::{self, TAG_LONG_ARRAY};
use horizon_probe::play::{
    self, ChunkColumn, JoinGame, Packet, PlayClient, PlayError, Position, Reader,
    LIGHT_SECTION_BYTES, PLAY_CHUNK_DATA, PLAY_DISCONNECT, PLAY_JOIN_GAME, PLAY_KEEP_ALIVE,
    PLAY_SET_CENTER_CHUNK, PLAY_SYNC_PLAYER_POSITION,
};
use std::time::{Duration, Instant};

/// The name the probe logs in with; it appears in the server's own log line.
const PROBE_NAME: &str = "ProbeI2b";
/// The payload threshold this suite configures, so "big packets are compressed"
/// is a fact the test can state.
const THRESHOLD: i32 = 256;
/// How long the whole four-packet join may take at `keep_alive_secs = 1`.
const JOIN_DEADLINE: Duration = Duration::from_secs(8);
/// Overworld column from the documented dimension type: y -64..320.
const OVERWORLD_MIN_Y: f64 = -64.0;
const OVERWORLD_MAX_Y: f64 = 320.0;
/// Sections in that column, and light sections (`sections + 2`).
const OVERWORLD_SECTIONS: usize = 24;
const OVERWORLD_LIGHT_SECTIONS: usize = OVERWORLD_SECTIONS + 2;

fn spec() -> ServerSpec {
    ServerSpec {
        compression_threshold: THRESHOLD,
        keep_alive_secs: 1,
        keep_alive_timeout_secs: 3,
        ..ServerSpec::default()
    }
}

fn enabled() -> bool {
    std::env::var_os("HORIZON_PROBE_REQUIRE_I2B").is_some()
}

/// Everything the join sequence carried, decoded.
#[derive(Debug)]
struct Trace {
    order: Vec<i32>,
    join: JoinGame,
    join_compressed: bool,
    center: (i32, i32),
    position: Position,
    chunk: ChunkColumn,
    chunk_body: Vec<u8>,
    chunk_compressed: bool,
    keep_alives: usize,
}

/// Either the stream stopped at keep-alives (I2b absent) or the join arrived.
enum Outcome {
    Absent { seen: Vec<i32>, keep_alives: usize },
    Complete(Box<Trace>),
}

/// Wraps a decode failure with the packet id and the bytes that failed, so a
/// bug report does not need a second run to find the offending field.
fn payload_error(packet: &Packet, error: PlayError) -> PlayError {
    let mut hex = String::new();
    for byte in packet.body.iter().take(48) {
        hex.push_str(&format!("{byte:02x}"));
    }
    PlayError::InvalidField {
        field: "play packet payload",
        detail: format!(
            "id {:#04x}, {} payload bytes, compressed={}: {error}; body[..{}]={}{}",
            packet.id,
            packet.payload_length,
            packet.compressed,
            packet.body.len().min(48),
            hex,
            if packet.body.len() > 48 { "..." } else { "" }
        ),
    }
}

fn decode_keep_alive(body: &[u8]) -> Result<i64, PlayError> {
    let mut reader = Reader::new(body);
    let id = reader.i64()?;
    reader.finish("Keep Alive")?;
    Ok(id)
}

fn decode_center(body: &[u8]) -> Result<(i32, i32), PlayError> {
    let mut reader = Reader::new(body);
    let x = reader.varint()?;
    let z = reader.varint()?;
    reader.finish("Set Center Chunk")?;
    Ok((x, z))
}

/// Reads play packets until the four join packets arrived in order, echoing
/// keep-alives and confirming the teleport as they arrive.
fn drive(client: &mut PlayClient, deadline: Duration) -> Result<Outcome, PlayError> {
    let expected = [
        PLAY_JOIN_GAME,
        PLAY_SET_CENTER_CHUNK,
        PLAY_SYNC_PLAYER_POSITION,
        PLAY_CHUNK_DATA,
    ];
    let started = Instant::now();
    let mut stage = 0usize;
    let mut order: Vec<i32> = Vec::new();
    let mut keep_alives = 0usize;
    let mut join: Option<(JoinGame, bool)> = None;
    let mut center: Option<(i32, i32)> = None;
    let mut position: Option<Position> = None;
    let mut chunk: Option<(ChunkColumn, Vec<u8>, bool)> = None;

    loop {
        let remaining = deadline.saturating_sub(started.elapsed());
        if remaining.is_zero() {
            if stage == 0 {
                return Ok(Outcome::Absent {
                    seen: order,
                    keep_alives,
                });
            }
            return Err(PlayError::InvalidField {
                field: "join stream",
                detail: format!(
                    "stopped after {stage} of 4 required packets (saw {order:?}, {keep_alives} keep-alives)"
                ),
            });
        }
        client.set_read_timeout(remaining.min(Duration::from_millis(500)))?;
        let packet = match client.next_packet() {
            Ok(packet) => packet,
            Err(PlayError::Proto(ProtoError::Timeout)) => continue,
            Err(error) => return Err(error),
        };
        match packet.id {
            PLAY_KEEP_ALIVE => {
                client.reply_keep_alive(decode_keep_alive(&packet.body)?)?;
                keep_alives += 1;
                continue;
            }
            PLAY_DISCONNECT => {
                return Err(PlayError::PlayDisconnect(play::disconnect_reason(
                    &packet.body,
                )?))
            }
            actual => {
                let required = expected.get(stage).copied().unwrap_or(-1);
                if actual != required {
                    return Err(PlayError::InvalidField {
                        field: "play packet order",
                        detail: format!(
                            "packet {actual:#04x} arrived where {required:#04x} was required (saw {order:?})"
                        ),
                    });
                }
            }
        }
        order.push(packet.id);
        match packet.id {
            PLAY_JOIN_GAME => {
                let decoded = JoinGame::decode(&packet.body, packet.payload_length)
                    .map_err(|error| payload_error(&packet, error))?;
                join = Some((decoded, packet.compressed));
            }
            PLAY_SET_CENTER_CHUNK => {
                center = Some(
                    decode_center(&packet.body).map_err(|error| payload_error(&packet, error))?,
                )
            }
            PLAY_SYNC_PLAYER_POSITION => {
                let decoded = Position::decode(&packet.body, packet.payload_length)
                    .map_err(|error| payload_error(&packet, error))?;
                // A vanilla client confirms immediately; do the same before
                // reading the chunk, so a server that waits for it still
                // streams.
                client.confirm_teleportation(decoded.teleport_id)?;
                position = Some(decoded);
            }
            PLAY_CHUNK_DATA => {
                let decoded = ChunkColumn::decode(&packet.body, packet.payload_length)
                    .map_err(|error| payload_error(&packet, error))?;
                chunk = Some((decoded, packet.body, packet.compressed));
            }
            _ => unreachable!("only the four required ids reach this match"),
        }
        stage += 1;
        if stage == expected.len() {
            let (join, join_compressed) = join.expect("Join Game decoded");
            let (chunk, chunk_body, chunk_compressed) = chunk.expect("Chunk Data decoded");
            return Ok(Outcome::Complete(Box::new(Trace {
                order,
                join,
                join_compressed,
                center: center.expect("Set Center Chunk decoded"),
                position: position.expect("position decoded"),
                chunk,
                chunk_body,
                chunk_compressed,
                keep_alives,
            })));
        }
    }
}

/// The assertions on a complete join. Every number here comes from the wire or
/// from the documented 763 layout for the overworld dimension type.
fn assert_join(trace: &Trace) {
    assert_eq!(
        trace.order,
        vec![
            PLAY_JOIN_GAME,
            PLAY_SET_CENTER_CHUNK,
            PLAY_SYNC_PLAYER_POSITION,
            PLAY_CHUNK_DATA
        ],
        "the four packets must arrive in the documented order"
    );

    let join = &trace.join;
    assert!(
        join.entity_id != 0,
        "entity id 0 is not a player entity id: {join:?}"
    );
    assert!(
        join.payload_length >= THRESHOLD as usize,
        "the Join Game codec is far bigger than {THRESHOLD} bytes, so the packet must be compressed: {}",
        join.payload_length
    );
    assert!(trace.join_compressed, "Join Game arrived uncompressed");
    assert_eq!(
        join.dimension_type, "minecraft:overworld",
        "the chunk below is a full 384-block column, so the declared dimension must be the overworld: {join:?}"
    );
    assert!(
        join.world_names.contains(&join.world_name),
        "the active world must be declared in the world list: {join:?}"
    );
    assert_eq!(
        join.codec.root_tag("minecraft:dimension_type"),
        Some(nbt::TAG_COMPOUND),
        "the codec must declare the dimension type registry, it declares {:?}",
        join.codec.names()
    );
    assert_eq!(
        join.codec.root_tag("minecraft:worldgen/biome"),
        Some(nbt::TAG_COMPOUND),
        "the codec must declare the biome registry, it declares {:?}",
        join.codec.names()
    );
    assert!(
        join.codec.max_depth <= nbt::MAX_DEPTH,
        "codec nesting {} exceeds the bound",
        join.codec.max_depth
    );
    assert!(
        join.death_dimension.is_none(),
        "a fresh login has no death location: {join:?}"
    );

    assert_eq!(
        trace.center,
        (0, 0),
        "the center chunk of the fixture column"
    );

    let position = &trace.position;
    assert_eq!(position.teleport_id, 1, "the first teleport id is 1");
    assert_eq!(
        position.flags, 0,
        "the initial teleport is absolute; flags {:#04x}",
        position.flags
    );
    assert_eq!(
        (position.chunk_x(), position.chunk_z()),
        (0, 0),
        "the player is teleported into the center chunk: {position:?}"
    );
    assert!(
        position.x.is_finite() && position.y.is_finite() && position.z.is_finite(),
        "position must be finite: {position:?}"
    );
    assert!(
        (OVERWORLD_MIN_Y..=OVERWORLD_MAX_Y).contains(&position.y),
        "y {} is outside the declared overworld column {OVERWORLD_MIN_Y}..={OVERWORLD_MAX_Y}",
        position.y
    );

    let chunk = &trace.chunk;
    assert_eq!((chunk.x, chunk.z), (0, 0), "the center chunk's column");
    assert!(trace.chunk_compressed, "Chunk Data arrived uncompressed");
    assert_eq!(
        chunk.payload_length,
        trace.chunk_body.len() + 1,
        "the declared uncompressed packet length includes exactly its one-byte id"
    );
    assert!(
        chunk.payload_length >= THRESHOLD as usize,
        "Chunk Data exceeds the configured compression threshold"
    );
    assert_eq!(
        chunk.section_count(),
        OVERWORLD_SECTIONS,
        "a 384-block column is {OVERWORLD_SECTIONS} sections"
    );
    assert_eq!(
        chunk.heightmaps.names().len(),
        4,
        "four heightmaps: {:?}",
        chunk.heightmaps.names()
    );
    for name in [
        "MOTION_BLOCKING",
        "MOTION_BLOCKING_NO_LEAVES",
        "OCEAN_FLOOR",
        "WORLD_SURFACE",
    ] {
        assert_eq!(
            chunk.heightmaps.root_tag(name),
            Some(TAG_LONG_ARRAY),
            "heightmap {name} is a long array: {:?}",
            chunk.heightmaps.names()
        );
        // 256 entries of y - min_y + 1 for a 384-tall column need 9 bits:
        // floor(64 / 9) = 7 per long, so ceil(256 / 7) = 37 longs.
        assert_eq!(
            chunk.heightmaps.root_count(name),
            Some(37),
            "heightmap {name} long count"
        );
    }
    assert_fixture_heightmaps(chunk);
    assert!(
        chunk.block_entities.is_empty(),
        "the fixture column carries no block entities: {:?}",
        chunk.block_entities
    );
    assert!(chunk.trust_edges, "the fixture column trusts edges");
}

/// The fixture's mapped states preserve its only air pattern: in section 2,
/// block index `i % 12 == 0` is air and all other mapped ids are non-air. Every
/// heightmap therefore has height 47 or 48, with the top block missing exactly
/// where `(x + 4*z) % 12 == 0`.
fn assert_fixture_heightmaps(chunk: &ChunkColumn) {
    let expected: Vec<u16> = (0..256)
        .map(|column| {
            let x = column % 16;
            let z = column / 16;
            if (x + 4 * z) % 12 == 0 {
                47
            } else {
                48
            }
        })
        .collect();
    let names = [
        "MOTION_BLOCKING",
        "MOTION_BLOCKING_NO_LEAVES",
        "OCEAN_FLOOR",
        "WORLD_SURFACE",
    ];
    let mut reference: Option<Vec<u16>> = None;
    for name in names {
        let longs = chunk
            .heightmaps
            .root_long_array(name)
            .unwrap_or_else(|| panic!("heightmap {name} values are available"));
        let decoded: Vec<u16> = (0..256)
            .map(|index| {
                let word = longs[index / 7] as u64;
                ((word >> ((index % 7) * 9)) & 0x1ff) as u16
            })
            .collect();
        assert_eq!(
            decoded, expected,
            "heightmap {name} matches the mapped fixture's non-air columns"
        );
        if let Some(reference) = &reference {
            assert_eq!(
                &decoded, reference,
                "heightmap {name} agrees with its peers"
            );
        } else {
            reference = Some(decoded);
        }
    }
}

/// The chunk contents: section palettes, non-air counts and light sizes.
fn assert_chunk_sections(trace: &Trace) {
    let chunk = &trace.chunk;
    // Pinned vanilla 763 block-state ids for the twelve states in the fixture.
    // These are protocol registry ids, not Horizon's dense 0..=11 state ids.
    const VANILLA_BLOCK_STATE_IDS: &[i32] = &[0, 1, 9, 10, 15, 79, 80, 125, 127, 519, 535, 22_450];

    // Section 0: one stone state everywhere -> single-value palette, 1 = stone
    // in the vanilla 763 block-state registry, all 4096 positions non-air.
    let section = &chunk.sections[0];
    assert_eq!(section.block.bits, 0, "section 0 is single-valued");
    assert_eq!(
        section.block.single_value(),
        Some(1),
        "section 0's single state must be vanilla stone (1)"
    );
    assert!(
        section.block.longs.is_empty(),
        "single value has no data longs"
    );
    assert_eq!(section.non_air, 4096, "section 0 is full of stone");
    assert_eq!(section.block.non_air(), 4096);

    // Section 1: a three-entry indirect palette at 4 bits per entry.
    let section = &chunk.sections[1];
    assert_eq!(
        section.block.bits, 4,
        "section 1 uses a 4-bit indirect palette"
    );
    let palette = section
        .block
        .palette
        .as_ref()
        .expect("an indirect palette is on the wire");
    assert!(
        (2..=16).contains(&palette.len()),
        "indirect palette of {} entries does not fit 4 bits with a second entry",
        palette.len()
    );
    assert_eq!(
        section.block.longs.len(),
        256,
        "4096 entries at 16 per long"
    );
    assert_eq!(
        section.block.palette.as_deref(),
        Some(&[125, 1, 22_450][..]),
        "first-seen palette order is iron ore, stone, deepslate"
    );
    assert_eq!(section.non_air, 4096, "section 1 is solid");
    assert_eq!(section.block.non_air(), 4096);

    // Section 2: twelve mapped states fit an indirect 4-bit palette under Auto.
    let section = &chunk.sections[2];
    assert_eq!(
        section.block.bits, 4,
        "section 2 uses the smallest legal indirect width"
    );
    assert!(
        section.block.palette.is_some(),
        "an indirect container carries its mapped palette"
    );
    assert_eq!(
        section.block.palette.as_deref(),
        Some(&[0, 1, 22_450, 125, 127, 10, 9, 79, 15, 519, 80, 535][..]),
        "section 2's first-seen palette is the mapped 0..=11 state sequence"
    );
    assert_eq!(
        section.block.longs.len(),
        256,
        "4096 entries at 16 per long"
    );
    assert_eq!(
        section.non_air,
        (4096 - 4096_usize.div_ceil(12)) as i16,
        "one air state in every twelve fixture positions"
    );
    assert_eq!(usize::from(section.non_air as u16), section.block.non_air());
    for (index, value) in [0, 1, 22_450, 125, 127, 10, 9, 79, 15, 519, 80, 535]
        .into_iter()
        .enumerate()
    {
        assert_eq!(
            section.block.state(index),
            value,
            "section 2 mapped block at fixture index {index}"
        );
    }

    // Sections 3..23: canonical empty sections (single air, no data array).
    for (index, section) in chunk.sections.iter().enumerate().skip(3) {
        assert_eq!(section.non_air, 0, "section {index} is empty");
        assert_eq!(section.block.bits, 0, "section {index} single-valued");
        assert_eq!(
            section.block.single_value(),
            Some(0),
            "section {index} is air"
        );
        assert!(section.block.longs.is_empty());
    }

    // Every decoded palette value on the wire belongs to the separately pinned
    // vanilla mapping table. Dense Horizon registry ids such as 2, 3, 4, 5, 6,
    // 7, 8, and 11 are rejected unless they independently occur in that table.
    for (index, section) in chunk.sections.iter().enumerate() {
        let palette = section
            .block
            .palette
            .as_ref()
            .expect("indirect or single-value blocks have a palette");
        for value in palette {
            assert!(
                VANILLA_BLOCK_STATE_IDS.contains(value),
                "section {index} leaks unmapped block-state id {value} onto the wire"
            );
        }
        for position in 0..section.block.values.len() {
            let state = i32::from(section.block.state(position));
            assert!(
                VANILLA_BLOCK_STATE_IDS.contains(&state),
                "section {index} block {position} has non-vanilla state id {state}"
            );
        }
    }

    // One biome across the whole column, canonically single-valued, and the
    // same registry index everywhere (the Join Game codec declares the order).
    let biome = chunk.sections[0]
        .biome
        .single_value()
        .expect("the uniform column is a single-valued biome container");
    assert!(
        (0..=255).contains(&biome),
        "biome index {biome} is not a small dynamic-registry index"
    );
    for (index, section) in chunk.sections.iter().enumerate() {
        assert_eq!(
            section.biome.single_value(),
            Some(biome),
            "section {index} biome"
        );
    }
}

/// Light masks and arrays: documented sizes, disjoint data/empty masks.
fn assert_light(trace: &Trace) {
    let chunk = &trace.chunk;
    assert_eq!(
        chunk.sky_mask.iter().collect::<Vec<_>>(),
        vec![1, 2, 3],
        "fixture sky light is present in light sections 1..=3"
    );
    assert_eq!(
        chunk.empty_sky_mask.iter().collect::<Vec<_>>(),
        std::iter::once(0)
            .chain(4..OVERWORLD_LIGHT_SECTIONS)
            .collect::<Vec<_>>(),
        "all other fixture sky sections are explicitly empty"
    );
    assert!(
        chunk.block_mask.iter().next().is_none(),
        "fixture has no block light"
    );
    assert_eq!(
        chunk.empty_block_mask.iter().collect::<Vec<_>>(),
        (0..OVERWORLD_LIGHT_SECTIONS).collect::<Vec<_>>(),
        "every fixture block-light section is empty"
    );
    for (name, mask) in [
        ("sky", &chunk.sky_mask),
        ("block", &chunk.block_mask),
        ("empty sky", &chunk.empty_sky_mask),
        ("empty block", &chunk.empty_block_mask),
    ] {
        assert!(
            mask.highest().map_or(true, |bit| bit < OVERWORLD_LIGHT_SECTIONS),
            "{name} mask sets a bit at or above the {OVERWORLD_LIGHT_SECTIONS} light sections: {:?}",
            mask.highest()
        );
        assert!(
            mask.longs.len() <= 1,
            "{name} mask needs at most one long for {OVERWORLD_LIGHT_SECTIONS} bits, it carries {}",
            mask.longs.len()
        );
    }
    for bit in chunk.sky_mask.iter() {
        assert!(
            !chunk.empty_sky_mask.contains(bit),
            "sky light section {bit} is both lit and marked empty"
        );
    }
    for bit in chunk.block_mask.iter() {
        assert!(
            !chunk.empty_block_mask.contains(bit),
            "block light section {bit} is both lit and marked empty"
        );
    }
    assert_eq!(
        chunk.sky_light.len(),
        chunk.sky_mask.count(),
        "one sky array per set sky bit"
    );
    assert_eq!(
        chunk.block_light.len(),
        chunk.block_mask.count(),
        "one block array per set block bit"
    );
    for array in chunk.sky_light.iter().chain(chunk.block_light.iter()) {
        assert_eq!(
            array.len(),
            LIGHT_SECTION_BYTES,
            "every light array is {LIGHT_SECTION_BYTES} bytes (4096 nibbles)"
        );
    }
    assert!(
        !chunk.sky_light.is_empty(),
        "the fixture column has sky light; all-empty light means the server sent nothing"
    );
    assert!(
        chunk
            .sky_light
            .iter()
            .all(|array| array.iter().all(|byte| *byte == 0xff)),
        "fixture sky light is uniformly level 15"
    );
    assert!(
        chunk.block_light.is_empty(),
        "fixture has no block-light arrays"
    );
}

/// Echoes keep-alives until `within` expires, failing on any other packet.
fn echo_keep_alives(client: &mut PlayClient, within: Duration) -> Result<usize, PlayError> {
    let deadline = Instant::now() + within;
    let mut echoed = 0usize;
    loop {
        let remaining = deadline.saturating_duration_since(Instant::now());
        if remaining.is_zero() {
            return Ok(echoed);
        }
        client.set_read_timeout(remaining.min(Duration::from_millis(500)))?;
        match client.next_packet() {
            Ok(packet) if packet.id == PLAY_KEEP_ALIVE => {
                client.reply_keep_alive(decode_keep_alive(&packet.body)?)?;
                echoed += 1;
            }
            Ok(packet) if packet.id == PLAY_DISCONNECT => {
                return Err(PlayError::PlayDisconnect(play::disconnect_reason(
                    &packet.body,
                )?))
            }
            Ok(packet) => {
                return Err(PlayError::InvalidField {
                    field: "post-join stream",
                    detail: format!("unexpected packet {:#04x} after the chunk", packet.id),
                })
            }
            Err(PlayError::Proto(ProtoError::Timeout)) => continue,
            Err(error) => return Err(error),
        }
    }
}

fn assert_no_panic(server: &ServerProcess) {
    let logs = format!(
        "{}\n{}",
        server.stdout_lines().join("\n"),
        server.stderr_text()
    );
    assert!(
        !logs.contains("panicked"),
        "a panic reached the log:\n{logs}"
    );
}

#[test]
fn join_streams_the_fixture_column_in_order() {
    let server = ServerProcess::spawn("join-stream", &spec());
    let mut client = PlayClient::login(server.addr(), PROBE_NAME)
        .expect("login (I1) must work before the join can be checked");
    assert_eq!(client.login_info().name, PROBE_NAME);
    assert_eq!(
        client.login_info().uuid_text().len(),
        36,
        "dashed UUID text"
    );
    assert_eq!(
        client.compression_threshold(),
        Some(THRESHOLD),
        "the config's Set Compression threshold"
    );

    let started = Instant::now();
    let outcome = drive(&mut client, JOIN_DEADLINE).expect("drive the join sequence");
    let trace = match outcome {
        Outcome::Complete(trace) => trace,
        Outcome::Absent { seen, keep_alives } => {
            let message = format!(
                "SKIP: I2b (join + streaming) is not on the tree: after Login Success the server \
                 sent {keep_alives} keep-alive(s) and no Join Game (ids seen: {seen:?}). \
                 Re-run with HORIZON_PROBE_REQUIRE_I2B=1 after the milestone merges."
            );
            assert!(!enabled(), "{message}");
            eprintln!("{message}");
            assert_no_panic(&server);
            assert!(
                health_check(server.addr()).is_ok(),
                "the server must stay healthy after a join-less login"
            );
            return;
        }
    };
    eprintln!(
        "join in {:?}: {:?}, {} keep-alives before the chunk",
        started.elapsed(),
        trace.order,
        trace.keep_alives
    );

    assert_join(&trace);
    assert_chunk_sections(&trace);
    assert_light(&trace);

    // A second, fresh login must not perturb palette order or packed data.
    let mut second_client =
        PlayClient::login(server.addr(), "ProbeI2bAgain").expect("second independent login");
    let second_trace =
        match drive(&mut second_client, JOIN_DEADLINE).expect("drive the second join sequence") {
            Outcome::Complete(trace) => trace,
            Outcome::Absent { seen, keep_alives } => {
                panic!("second connection got no join: {keep_alives} keep-alive(s), ids {seen:?}")
            }
        };
    assert_join(&second_trace);
    assert_chunk_sections(&second_trace);
    assert_light(&second_trace);
    assert_eq!(
        second_trace.chunk_body, trace.chunk_body,
        "fresh connections receive byte-identical Chunk Data bodies"
    );
    drop(second_client);

    // Keep-alives must keep coming on a streamed session: the server drops a
    // client that stops answering, and the probe proves both directions here.
    // This also rejects any second/unexpected chunk after the one decoded above.
    let echoed = echo_keep_alives(&mut client, Duration::from_secs(6)).expect("keep-alive echo");
    assert!(
        echoed >= 1,
        "no keep-alive within 6 s at keep_alive_secs = 1: the streamed session is unmonitored \
         (or the play loop stopped sending after the join)"
    );
    eprintln!("echoed {echoed} keep-alive(s) after the chunk");

    // And the connection is still open: no disconnect, no EOF.
    client
        .set_read_timeout(Duration::from_millis(1200))
        .expect("read timeout");
    match client.next_packet() {
        Err(PlayError::Proto(ProtoError::Timeout)) => {}
        Ok(packet) if packet.id == PLAY_KEEP_ALIVE => {
            client
                .reply_keep_alive(decode_keep_alive(&packet.body).expect("keep-alive"))
                .expect("keep-alive echo");
        }
        Ok(packet) => panic!("unexpected packet {:#04x} after the chunk", packet.id),
        Err(error) => panic!("the server closed the joined session: {error}"),
    }

    assert_no_panic(&server);
    let login_line = server
        .stdout_lines()
        .into_iter()
        .find(|line| line.contains("login ok") && line.contains(PROBE_NAME));
    assert!(
        login_line.is_some(),
        "the server must log the login of {PROBE_NAME}:\n{}",
        server.stdout_lines().join("\n")
    );
    assert!(
        health_check(server.addr()).is_ok(),
        "the server must still serve status during a live session"
    );
}

#[test]
#[ignore = "requires I2b (join + streaming); the lead runs this after the merge"]
fn join_game_must_be_present_after_login() {
    // The same flow, but absence is a failure rather than a skip, so the
    // milestone cannot be reported as "green" without a real Join Game.
    let server = ServerProcess::spawn("join-required", &spec());
    let mut client = PlayClient::login(server.addr(), PROBE_NAME).expect("login must work (I1)");
    let outcome = drive(&mut client, JOIN_DEADLINE).expect("drive the join sequence");
    match outcome {
        Outcome::Complete(trace) => {
            assert_join(&trace);
            assert_chunk_sections(&trace);
            assert_light(&trace);
        }
        Outcome::Absent { seen, keep_alives } => panic!(
            "I2b (join + streaming) is missing: {keep_alives} keep-alive(s) and no Join Game \
             (ids seen: {seen:?}). Protocol {PROTOCOL_763} login works, the play join does not."
        ),
    }
}

#[test]
#[ignore = "diagnostic: dumps the play bootstrap (id, length, body hex) and prints decode results, no wire assertions"]
fn wire_dump_of_the_play_bootstrap() {
    let server = ServerProcess::spawn("join-dump", &spec());
    let mut client = PlayClient::login(server.addr(), PROBE_NAME).expect("login (I1)");
    client
        .set_read_timeout(Duration::from_millis(500))
        .expect("read timeout");
    let deadline = Instant::now() + Duration::from_secs(8);
    let mut seen = 0usize;
    while Instant::now() < deadline && seen < 8 {
        match client.next_packet() {
            Ok(packet) => {
                seen += 1;
                let mut hex = String::new();
                for byte in packet.body.iter().take(32) {
                    hex.push_str(&format!("{byte:02x}"));
                }
                eprintln!(
                    "packet {:#04x}: payload={} body={} compressed={} body[..{}]={}",
                    packet.id,
                    packet.payload_length,
                    packet.body.len(),
                    packet.compressed,
                    packet.body.len().min(32),
                    hex
                );
                match packet.id {
                    PLAY_JOIN_GAME => eprintln!(
                        "  Join Game: {:?}",
                        JoinGame::decode(&packet.body, packet.payload_length).map(|join| (
                            join.entity_id,
                            join.gamemode,
                            join.dimension_type,
                            join.world_name,
                            join.view_distance,
                            join.codec.names().join(",")
                        ))
                    ),
                    PLAY_SET_CENTER_CHUNK => {
                        eprintln!("  Set Center Chunk: {:?}", decode_center(&packet.body))
                    }
                    PLAY_SYNC_PLAYER_POSITION => eprintln!(
                        "  Position: {:?}",
                        Position::decode(&packet.body, packet.payload_length)
                    ),
                    PLAY_CHUNK_DATA => {
                        match ChunkColumn::decode(&packet.body, packet.payload_length) {
                            Ok(chunk) => {
                                eprintln!(
                                "  Chunk Data: x={} z={} sections={} trust_edges={} sky_mask={:?} block_mask={:?} empty_sky={:?} empty_block={:?} sky_arrays={} block_arrays={} heightmaps={:?}",
                                chunk.x, chunk.z, chunk.section_count(), chunk.trust_edges,
                                chunk.sky_mask.iter().collect::<Vec<_>>(),
                                chunk.block_mask.iter().collect::<Vec<_>>(),
                                chunk.empty_sky_mask.iter().collect::<Vec<_>>(),
                                chunk.empty_block_mask.iter().collect::<Vec<_>>(),
                                chunk.sky_light.len(), chunk.block_light.len(),
                                chunk.heightmaps.root_keys
                            );
                                for (index, section) in chunk.sections.iter().enumerate() {
                                    eprintln!(
                                    "    section {index}: non_air={} block bits={} palette={:?} longs={} state0={} biome bits={} biome={:?}",
                                    section.non_air, section.block.bits, section.block.palette,
                                    section.block.longs.len(), section.block.state(0),
                                    section.biome.bits, section.biome.single_value()
                                );
                                }
                                for (index, array) in chunk.sky_light.iter().enumerate() {
                                    eprintln!(
                                        "    sky array {index}: {} bytes first={:#04x}",
                                        array.len(),
                                        array[0]
                                    );
                                }
                            }
                            Err(error) => eprintln!("  Chunk Data: ERR {error}"),
                        }
                    }
                    PLAY_KEEP_ALIVE => {
                        let _ = client.reply_keep_alive(decode_keep_alive(&packet.body).unwrap());
                    }
                    _ => {}
                }
            }
            Err(error) => eprintln!("  read: {error}"),
        }
    }
    assert_no_panic(&server);
}
