//! Golden byte tests for the I2a world model (registry, palette sections, chunk
//! column, Chunk Data payload).
//!
//! **No socket, no server process.** Everything here is bytes in, bytes out.
//!
//! The expected bytes are the documented protocol-763 layout, not the encoder's
//! own output: every case below either writes its expectation out by hand or
//! compares against a committed fixture under `tests/fixtures/chunk/` that is
//! frozen in review. The full-chunk test additionally parses the fixture with a
//! second, independent reader in [`spec`], written from the format description,
//! so the encoder is not its own oracle.
//!
//! Frozen fixtures are regenerated only with
//! `HORIZON_BLESS=1 cargo test -p horizon-server --test chunk_goldens`; a change
//! to those bytes is a reviewed protocol change, so the blessing run has to be
//! justified in the PR.

mod common;

mod spec;

use common::{assert_bytes_eq, decode_hex, encode_hex, fixture_dir};
use horizon_nbt::NbtTag;
use horizon_server::net::state::ClientboundId;
use horizon_server::world::chunk::{
    decode_chunk_data, encode_chunk_data, encode_chunk_data_body, encode_chunk_data_body_with,
    BlockEntity, ChunkColumn, ColumnLayout,
};
use horizon_server::world::fixture;
use horizon_server::world::palette::{self, PalettePolicy, BIOMES, BLOCK_STATES};
use horizon_server::world::registry::{self, BlockRegistry, BlockState};
use horizon_server::world::section::{ChunkSection, SECTION_BLOCKS};
use horizon_server::world::vanilla;
use horizon_server::world::WorldError;
use horizon_ui::clientbound;

/// The clientbound id under test, read from the UI crate's single id table.
fn chunk_id() -> ClientboundId {
    ClientboundId(clientbound::CHUNK_DATA)
}

/// Compares `actual` with the frozen fixture `chunk/<name>.hex`, or rewrites it
/// when `HORIZON_BLESS=1` is set.
fn frozen(name: &str, actual: &[u8]) -> Vec<u8> {
    let path = fixture_dir().join(format!("chunk/{name}.hex"));
    let text = format!("{}\n", encode_hex(actual));
    if std::env::var_os("HORIZON_BLESS").is_some() {
        std::fs::create_dir_all(path.parent().expect("fixture directory")).expect("fixture dir");
        std::fs::write(&path, text).expect("write fixture");
        eprintln!("blessed {}", path.display());
        return actual.to_vec();
    }
    let frozen = std::fs::read_to_string(&path).unwrap_or_else(|error| {
        panic!(
            "read {}: {error}; regenerate with HORIZON_BLESS=1",
            path.display()
        )
    });
    let expected = decode_hex(frozen.trim());
    assert_bytes_eq(actual, &expected, name);
    expected
}

/// One pinned registry row: `(id, name, sorted properties)`.
type PinnedRow = (u32, &'static str, &'static [(&'static str, &'static str)]);

#[test]
fn the_registry_table_is_pinned() {
    let expected: &[PinnedRow] = &[
        (0, "minecraft:air", &[]),
        (1, "minecraft:stone", &[]),
        (2, "minecraft:deepslate", &[]),
        (3, "minecraft:iron_ore", &[]),
        (4, "minecraft:coal_ore", &[]),
        (5, "minecraft:dirt", &[]),
        (6, "minecraft:grass_block", &[("snowy", "false")]),
        (7, "minecraft:bedrock", &[]),
        (8, "minecraft:oak_planks", &[]),
        (9, "minecraft:glass", &[]),
        (10, "minecraft:water", &[("level", "0")]),
        (11, "minecraft:sandstone", &[]),
    ];
    let registry = BlockRegistry::protocol_763();
    assert_eq!(registry.states().len(), expected.len());
    for (state, (id, name, properties)) in registry.states().iter().zip(expected) {
        assert_eq!(state.id, *id);
        assert_eq!(state.name, *name);
        assert_eq!(state.properties, *properties);
        assert_eq!(registry.by_id(*id), Some(state));
        assert_eq!(registry.by_name(name), Some(state));
    }
    assert_eq!(
        registry::AIR,
        0,
        "air is id 0: the block count counts non-zero"
    );
    assert!(registry.air().is_air());
    assert!(BlockState::new(0, "minecraft:air", &[]).is_air());
}

#[test]
fn one_golden_per_palette_mode() {
    // 1. Single value: block count 4096, 0 bits, palette value stone (1), no data
    //    array, then the single-value biome container (0 bits, biome 1, no data).
    let single = fixture::single_value_section();
    let single_bytes = single.to_bytes(PalettePolicy::Auto).expect("encode");
    assert_eq!(
        encode_hex(&single_bytes),
        "1000000100000100",
        "single-value section bytes"
    );
    frozen("section_single", &single_bytes);
    assert_eq!(ChunkSection::from_bytes(&single_bytes), Ok(single));

    // 2. Indirect: block count 4096, 4 bits, a three-entry palette in first-seen
    //    order (iron ore, stone, deepslate) and 256 packed longs.
    let indirect = fixture::indirect_section();
    let indirect_bytes = indirect.to_bytes(PalettePolicy::Auto).expect("encode");
    assert_eq!(
        &encode_hex(&indirect_bytes)[..18],
        "100004030301028002",
        "count | bits 4 | palette len 3 | iron ore | stone | deepslate | 256 longs"
    );
    assert_eq!(
        indirect_bytes.len(),
        2 + 1 + 1 + 3 + 2 + palette::long_count(SECTION_BLOCKS, 4) * 8 + 3
    );
    frozen("section_indirect", &indirect_bytes);
    assert_eq!(ChunkSection::from_bytes(&indirect_bytes), Ok(indirect));

    // 3. Direct: block count 3754, 9 bits, no palette on the wire, 586 longs.
    let direct = fixture::direct_section();
    let direct_bytes = direct
        .to_bytes(PalettePolicy::Direct { bits: 9 })
        .expect("encode");
    assert_eq!(
        &encode_hex(&direct_bytes)[..10],
        "0eaa09ca04",
        "count 3754 | bits 9 | 586 longs"
    );
    assert_eq!(
        direct_bytes.len(),
        2 + 1 + 2 + palette::long_count(SECTION_BLOCKS, 9) * 8 + 3
    );
    frozen("section_direct", &direct_bytes);
    assert_eq!(ChunkSection::from_bytes(&direct_bytes), Ok(direct));

    // 4. Canonical empty: count 0, single-value air, no data array, biome 0.
    let empty = ChunkSection::empty();
    let empty_bytes = empty.to_bytes(PalettePolicy::Auto).expect("encode");
    assert_eq!(encode_hex(&empty_bytes), "0000000000000000");
    assert!(empty.is_canonical_empty());
    frozen("section_empty", &empty_bytes);
    assert_eq!(ChunkSection::from_bytes(&empty_bytes), Ok(empty));

    // The four modes really are four different wire forms.
    let bits: Vec<u8> = [&single_bytes, &indirect_bytes, &direct_bytes, &empty_bytes]
        .iter()
        .map(|bytes| bytes[2])
        .collect();
    assert_eq!(bits, vec![0, 4, 9, 0], "bits per entry per golden");
    assert_eq!(BIOMES.entries, 64, "biome container is 64 entries");
    assert_eq!(BLOCK_STATES.entries, SECTION_BLOCKS);
}

#[test]
fn the_full_chunk_golden_parses_with_an_independent_reader() {
    let column = fixture::column();
    let body = encode_chunk_data_body_with(&column, &fixture::policies()).expect("encode body");
    let golden = frozen("column_0_0", &body);

    // The packet is the UI table's id followed by the body. This world-model
    // encoder defaults to Auto; the client stream has a separate golden below.
    let payload = encode_chunk_data(chunk_id(), &column).expect("encode payload");
    assert_eq!(
        payload[0],
        clientbound::CHUNK_DATA as u8,
        "the id comes from the UI table and is a one-byte VarInt"
    );
    assert_bytes_eq(
        &payload[1..],
        &encode_chunk_data_body(&column).expect("encode Auto body"),
        "payload body follows the id",
    );
    let mut pinned = vec![clientbound::CHUNK_DATA as u8];
    pinned.extend_from_slice(&golden);

    // A second implementation, written from the format description, reads the
    // frozen bytes.
    let parsed = spec::chunk(&pinned, clientbound::CHUNK_DATA, 9);
    assert_eq!(
        (parsed.x, parsed.z),
        (fixture::TEST_CHUNK_X, fixture::TEST_CHUNK_Z)
    );
    assert_eq!(
        parsed.sections.len(),
        column.sections().len(),
        "the reader derives the section count from the data array, not from us"
    );
    for (index, section) in parsed.sections.iter().enumerate() {
        assert_eq!(
            section.non_air,
            column.sections()[index].non_air(),
            "section {index} block count"
        );
        assert_eq!(
            section.states.values,
            column.sections()[index].blocks(),
            "section {index} block states"
        );
        assert_eq!(
            section.biomes.values,
            vec![fixture::TEST_BIOME; 64],
            "section {index} biome"
        );
    }
    assert_eq!(parsed.sections[0].states.bits, 0);
    assert_eq!(parsed.sections[0].states.palette, vec![registry::STONE]);
    assert_eq!(parsed.sections[1].states.bits, 4);
    assert_eq!(
        parsed.sections[1].states.palette,
        vec![registry::IRON_ORE, registry::STONE, registry::DEEPSLATE]
    );
    assert_eq!(parsed.sections[2].states.bits, 9);
    assert!(
        parsed.sections[2].states.palette.is_empty(),
        "the direct form has no palette on the wire"
    );
    assert!(parsed.sections[3..]
        .iter()
        .all(|section| section.non_air == 0 && section.states.bits == 0));

    let heightmaps = column.heightmaps();
    assert_eq!(parsed.heightmaps.len(), 4);
    for (key, values) in &parsed.heightmaps {
        let expected: Vec<u32> = heightmaps
            .get(key)
            .expect("the fixture writes every key")
            .iter()
            .map(|value| u32::from(*value))
            .collect();
        assert_eq!(values, &expected, "heightmap {key}");
    }

    assert!(parsed.block_entities.is_empty(), "the fixture has none");
    let light = &parsed.light;
    assert!(light.trust_edges);
    let expected_sky: Vec<bool> = (0..26).map(|index| (1..=3).contains(&index)).collect();
    assert_eq!(light.sky_mask, expected_sky);
    assert!(light.block_mask.iter().all(|present| !present));
    assert_eq!(
        light.empty_sky_mask.iter().filter(|bit| **bit).count(),
        23,
        "every light section without sky data"
    );
    assert!(light.empty_block_mask.iter().all(|bit| *bit));
    assert_eq!(light.sky.iter().flatten().count(), 3);
    assert!(light
        .sky
        .iter()
        .flatten()
        .all(|array| array.iter().all(|byte| *byte == 0xFF)));
    assert_eq!(light.block.iter().flatten().count(), 0);
}

#[test]
fn the_client_column_golden_pins_translated_vanilla_ids_with_auto_policies() {
    // This is the CLIENT byte stream: ids are translated to vanilla 763 values,
    // unlike the world-model golden above, which pins Horizon ids.
    let column = fixture::column();
    let policies = vec![PalettePolicy::Auto; fixture::layout().section_count()];
    let translated = vanilla::client_column(&column, &policies).expect("translate fixture");
    let body = vanilla::encode_client_chunk_body(&column, &policies).expect("encode client body");
    assert_eq!(
        body,
        encode_chunk_data_body_with(&translated, &policies).expect("encode translated body"),
        "the client encoder forwards the explicit Auto policy set"
    );
    let golden = frozen("client_column_0_0", &body);

    let mut payload = vec![clientbound::CHUNK_DATA as u8];
    payload.extend_from_slice(&golden);
    let parsed = spec::chunk(&payload, clientbound::CHUNK_DATA, 9);
    assert_eq!(parsed.sections[0].states.bits, 0);
    assert_eq!(parsed.sections[0].states.palette, vec![1]);
    assert_eq!(parsed.sections[1].states.bits, 4);
    assert_eq!(parsed.sections[1].states.palette.len(), 3);
    assert_eq!(parsed.sections[1].states.long_count, 256);
    assert_eq!(parsed.sections[2].states.bits, 4);
    assert_eq!(parsed.sections[2].states.palette.len(), 12);
    assert_eq!(parsed.sections[2].states.long_count, 256);
}

#[test]
fn a_chunk_round_trips_and_reloads_byte_identically() {
    let column = fixture::column();
    let policies = fixture::policies();
    let payload = encode_chunk_data(chunk_id(), &column).expect("encode");

    // Unload: parse the payload back into a model.
    let reloaded = decode_chunk_data(chunk_id(), fixture::layout(), &payload).expect("decode");
    assert_eq!(reloaded, column, "the model survives the wire");
    assert_eq!(reloaded.heightmaps(), column.heightmaps());

    // Reload: write it out again. Not one byte may move.
    let rewritten = encode_chunk_data(chunk_id(), &reloaded).expect("re-encode");
    assert_bytes_eq(&rewritten, &payload, "unload/reload is byte-identical");
    assert_bytes_eq(
        &encode_chunk_data_body_with(&reloaded, &policies).expect("re-encode body"),
        &encode_chunk_data_body_with(&column, &policies).expect("encode body"),
        "unload/reload is byte-identical with the pinned policies",
    );

    // A change and its inverse are byte-invisible: the encoder is a pure
    // function of the model, with no residual state between writes.
    let original = reloaded.block_at(4, -17, 7).expect("in bounds");
    assert_ne!(original, registry::GLASS);
    let mut mutated = reloaded.clone();
    mutated
        .set_block(4, -17, 7, registry::GLASS)
        .expect("in bounds");
    let changed = encode_chunk_data(chunk_id(), &mutated).expect("encode");
    assert_ne!(changed, payload, "a block change must change the bytes");
    mutated.set_block(4, -17, 7, original).expect("in bounds");
    assert_eq!(mutated, column);
    assert_bytes_eq(
        &encode_chunk_data(chunk_id(), &mutated).expect("encode"),
        &payload,
        "restoring the block restores the bytes",
    );
}

#[test]
fn a_block_entity_pins_its_layout() {
    let layout = ColumnLayout::new(-64, 32).expect("two-section layout");
    let bare = ChunkColumn::new(0, 0, layout);
    let mut with_entity = bare.clone();
    let entity = BlockEntity::new(
        1,
        2,
        -33,
        7,
        NbtTag::compound([("Text1", NbtTag::String("hi".to_string()))]),
    )
    .expect("block entity");
    assert_eq!((entity.x(), entity.z()), (1, 2));
    with_entity.push_block_entity(entity);

    let bare_body = encode_chunk_data_body(&bare).expect("encode");
    let body = encode_chunk_data_body(&with_entity).expect("encode");
    let shared = bare_body
        .iter()
        .zip(&body)
        .take_while(|(left, right)| left == right)
        .count();
    assert_eq!(bare_body[shared], 0x00, "no block entities");
    assert_eq!(body[shared], 0x01, "one block entity");

    // packed XZ 0x21, y = -33, type 7, then the unnamed NBT compound
    // {Text1: "hi"} written the network way.
    let mut expected = vec![0x01, 0x21, 0xff, 0xdf, 0x07];
    expected.extend(decode_hex("0a000008000554657874310002686900"));
    assert_bytes_eq(
        &body[shared..shared + expected.len()],
        &expected,
        "block entity entry",
    );

    let payload = encode_chunk_data(chunk_id(), &with_entity).expect("encode");
    let decoded = decode_chunk_data(chunk_id(), layout, &payload).expect("decode");
    assert_eq!(decoded, with_entity);
    assert_eq!(decoded.block_entities(), with_entity.block_entities());

    // Coordinates outside the section and y outside a short are refused.
    assert!(matches!(
        BlockEntity::new(16, 0, 0, 0, NbtTag::empty_compound()),
        Err(WorldError::OutOfBounds { x: 16, .. })
    ));
    assert!(matches!(
        BlockEntity::new(0, 0, i32::from(i16::MAX) + 1, 0, NbtTag::empty_compound()),
        Err(WorldError::OutOfBounds { .. })
    ));
}

#[test]
fn hostile_chunk_payloads_are_refused() {
    let layout = ColumnLayout::new(-64, 32).expect("two-section layout");
    let mut column = ChunkColumn::new(3, -4, layout);
    column
        .set_block(0, -64, 0, registry::STONE)
        .expect("in bounds");
    let payload = encode_chunk_data(chunk_id(), &column).expect("encode");

    // A payload for a different packet id.
    assert_eq!(
        decode_chunk_data(ClientboundId(clientbound::KEEP_ALIVE), layout, &payload),
        Err(WorldError::WrongPacketId {
            expected: clientbound::KEEP_ALIVE,
            actual: clientbound::CHUNK_DATA
        })
    );

    // Every truncation is refused, never a panic.
    for length in 0..payload.len() {
        assert!(
            decode_chunk_data(chunk_id(), layout, &payload[..length]).is_err(),
            "a {length}-byte prefix was accepted"
        );
    }

    // A trailing byte.
    let mut longer = payload.clone();
    longer.push(0x00);
    assert_eq!(
        decode_chunk_data(chunk_id(), layout, &longer),
        Err(WorldError::TrailingBytes(1))
    );

    // The heightmap block is checked against the sections it describes: flipping
    // the low bit of the first packed entry claims a block that is not there.
    let heightmaps = column.heightmaps();
    let nbt = horizon_nbt::to_bytes(&horizon_nbt::NamedTag::root(
        heightmaps.to_nbt(layout.height),
    ));
    // 1-byte id, x and z, the root compound tag (type + empty name), then the
    // first array's tag, name and length, then its packed longs.
    let first_heightmap_value = 1 + 4 + 4 + 3 + 1 + 2 + "MOTION_BLOCKING".len() + 4;
    assert!(first_heightmap_value < 9 + nbt.len());
    let mut tampered = payload.clone();
    tampered[first_heightmap_value] ^= 0x01;
    assert_eq!(
        decode_chunk_data(chunk_id(), layout, &tampered),
        Err(WorldError::HeightmapMismatch)
    );

    // A payload with more sections than the decoder's layout expects.
    assert!(decode_chunk_data(
        chunk_id(),
        ColumnLayout::new(0, 16).expect("layout"),
        &payload
    )
    .is_err());

    // A one-section column, so the section offsets below are exact.
    let small_layout = ColumnLayout::new(0, 16).expect("one section");
    let small = ChunkColumn::new(0, 0, small_layout);
    let small_payload = encode_chunk_data(chunk_id(), &small).expect("encode");
    let small_nbt =
        horizon_nbt::to_bytes(&horizon_nbt::NamedTag::root(small.heightmaps().to_nbt(16)));
    assert_eq!(small_payload[9..9 + small_nbt.len()], small_nbt[..]);
    let data_offset = 9 + small_nbt.len();
    assert_eq!(
        small_payload[data_offset], 0x08,
        "eight bytes of section data"
    );
    let section = data_offset + 1;
    assert_eq!(&small_payload[section..section + 2], &[0, 0], "count 0");

    // A hostile bits-per-entry in the section's block container.
    let mut hostile_bits = small_payload.clone();
    hostile_bits[section + 2] = 16;
    assert!(matches!(
        decode_chunk_data(chunk_id(), small_layout, &hostile_bits),
        Err(WorldError::BitsPerEntry { bits: 16, .. })
    ));

    // A hostile data-array size claims more bytes than the payload holds.
    let mut hostile_size = small_payload.clone();
    hostile_size[data_offset] = 0x7f;
    assert!(matches!(
        decode_chunk_data(chunk_id(), small_layout, &hostile_size),
        Err(WorldError::Truncated { .. })
    ));

    // A policy per section must match the section count.
    assert_eq!(
        encode_chunk_data_body_with(&small, &[PalettePolicy::Auto; 2]),
        Err(WorldError::SectionCount {
            expected: 1,
            actual: 2
        })
    );
}

#[test]
fn the_column_layout_is_validated() {
    assert_eq!(ColumnLayout::OVERWORLD.section_count(), 24);
    assert_eq!(ColumnLayout::OVERWORLD.light_section_count(), 26);
    assert_eq!(ColumnLayout::OVERWORLD.max_y(), 319);
    assert_eq!(ColumnLayout::OVERWORLD.light_index(0), 1);
    assert_eq!(
        ColumnLayout::new(-64, 384).expect("overworld"),
        ColumnLayout::OVERWORLD
    );
    for (min_y, height) in [
        (0i32, 0i32),
        (0, -16),
        (1, 16),
        (0, 24),
        (-64, 16 * 513),
        (i32::from(i16::MIN) - 16, 16),
    ] {
        assert!(
            ColumnLayout::new(min_y, height).is_err(),
            "{min_y}/{height} was accepted"
        );
    }
    // The tallest accepted column, and why the next one is not: 512 sections.
    assert!(ColumnLayout::new(0, 16 * 512).is_ok());
    assert!(ColumnLayout::new(0, 16 * 513).is_err());
}
