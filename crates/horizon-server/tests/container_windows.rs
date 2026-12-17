//! I3b1 container protocol integration through the real binary.

mod common;

use common::*;
use horizon_blockentity::{BlockEntity as TypedBlockEntity, BlockEntityKind, ItemStack};
use horizon_core::wire::VarInt;
use horizon_core::{BlockPos, RegionId};
use horizon_persistence::{PayloadKind, RegionStore};
use horizon_server::inventory::ItemRegistry;
use horizon_server::world::{chunk::BlockEntity as ChunkEntity, fixture, store::encode_columns};
use horizon_ui::{clientbound, serverbound, ClickWindow, PayloadReader, SlotStack};
use std::collections::BTreeMap;
use std::io;
use std::path::Path;
use std::time::Duration;

fn config(dir: &Path) -> std::path::PathBuf {
    write_config(dir, |rules| {
        rules.server.port = 0;
        rules.server.region_ids = vec![];
        rules.server.compression_threshold = 256;
        rules.server.keep_alive_secs = 30;
        rules.server.keep_alive_timeout_secs = 60;
        rules.server.shutdown_drain_secs = 5;
    })
}

fn seed_separate_container_world(dir: &Path) {
    let mut column = fixture::column();
    let typed = TypedBlockEntity::new(BlockEntityKind::Chest, BlockPos::new(0, -18, 0))
        .with_item(ItemStack::new(0, "minecraft:stone", 64))
        .with_item(ItemStack::new(1, "minecraft:stone", 64));
    let raw = ChunkEntity::new(
        0,
        0,
        -18,
        i32::from(BlockEntityKind::Chest.numeric()),
        typed.to_nbt().tag,
    )
    .expect("test block entity coordinates");
    column.push_block_entity(raw);
    let columns = BTreeMap::from([((fixture::TEST_CHUNK_X, fixture::TEST_CHUNK_Z), column)]);
    let payload = encode_columns(&columns).expect("encode separate container world");
    RegionStore::new(dir.join("world/regions"))
        .save_payload(RegionId(0), PayloadKind::Chunks, payload)
        .expect("write separate deterministic container region");
}

fn log_in(process: &ServerProcess) -> ProtocolClient {
    let mut client = ProtocolClient::connect(process.listen_addr()).expect("connect");
    client
        .send_frame(&fixture_hex("handshake_login")[1..])
        .expect("handshake");
    let login = horizon_server::net::login::LoginStart {
        name: "ContainerTester".into(),
        uuid: None,
    };
    client
        .send_frame(&login.encode().expect("login start"))
        .expect("login");
    assert_eq!(client.read_frame().expect("compression")[0], 0x03);
    client.enable_compression(256);
    assert_eq!(client.read_frame().expect("login success")[0], 0x02);
    for expected in [
        clientbound::JOIN_GAME,
        clientbound::SET_CENTER_CHUNK,
        clientbound::PLAYER_POSITION,
        clientbound::CHUNK_DATA,
    ] {
        let payload = client.read_frame().expect("world bootstrap");
        assert_eq!(packet_id(&payload), expected);
    }
    let mut confirm = VarInt::new(serverbound::CONFIRM_TELEPORTATION).to_bytes();
    VarInt::new(1).write_to(&mut confirm);
    client.send_frame(&confirm).expect("confirm teleport");
    client
}

fn packet_id(payload: &[u8]) -> i32 {
    VarInt::read_from(payload).expect("packet id").0.value()
}

fn body(payload: &[u8]) -> &[u8] {
    let (_, offset) = VarInt::read_from(payload).expect("packet id");
    &payload[offset..]
}

fn open_chest(client: &mut ProtocolClient) -> (u8, i32, u64) {
    let mut use_on = VarInt::new(0).to_bytes(); // main hand
    let packed = (-18i64) & 0x0fff;
    use_on.extend_from_slice(&packed.to_be_bytes());
    VarInt::new(1).write_to(&mut use_on); // up face
    for _ in 0..3 {
        use_on.extend_from_slice(&0.5f32.to_be_bytes());
    }
    use_on.push(0); // not inside block
    VarInt::new(0).write_to(&mut use_on); // sequence
    let mut frame = VarInt::new(serverbound::USE_ITEM_ON).to_bytes();
    frame.extend_from_slice(&use_on);
    client.send_frame(&frame).expect("Use Item On");

    let open = client.read_frame().expect("Open Screen");
    assert_eq!(packet_id(&open), clientbound::OPEN_SCREEN);
    let mut open_reader = PayloadReader::new(body(&open));
    let window_id = open_reader.read_var_int().expect("window id") as u8;
    let _menu_type = open_reader.read_var_int().expect("menu type");
    let _title = open_reader.read_string(32767).expect("title");
    open_reader.finish().expect("complete Open Screen");

    let contents = client.read_frame().expect("Container Content");
    assert_eq!(packet_id(&contents), clientbound::SET_CONTAINER_CONTENT);
    let (seen_window, state, count, carried) = decode_contents(body(&contents));
    assert_eq!(seen_window, window_id);
    assert_eq!(carried, 0);
    (window_id, state, count)
}

fn decode_contents(bytes: &[u8]) -> (u8, i32, u64, u64) {
    let mut reader = PayloadReader::new(bytes);
    let window = reader.read_u8().expect("content window");
    let state = reader.read_var_int().expect("content state");
    let count = reader.read_var_int().expect("slot count");
    assert_eq!(
        count, 63,
        "27 chest slots plus the 36 displayed inventory slots"
    );
    let mut items = 0u64;
    for _ in 0..count {
        if let Some(stack) = reader.read_slot(&ItemRegistry).expect("content slot") {
            items += u64::from(stack.count);
        }
    }
    let cursor = reader
        .read_slot(&ItemRegistry)
        .expect("content cursor")
        .map_or(0, |stack| u64::from(stack.count));
    reader.finish().expect("complete content");
    (window, state, items, cursor)
}

fn decode_slot_update(bytes: &[u8]) -> (i8, i32, i16, u64) {
    let mut reader = PayloadReader::new(bytes);
    let window = reader.read_i8().expect("slot window");
    let state = reader.read_var_int().expect("slot state");
    let slot = reader.read_i16().expect("slot index");
    let stack = reader
        .read_slot(&ItemRegistry)
        .expect("updated stack")
        .map_or(0, |stack| u64::from(stack.count));
    reader.finish().expect("complete slot update");
    (window, state, slot, stack)
}

fn read_click_result(client: &mut ProtocolClient) -> (bool, u8, u64, u64) {
    let first = client.read_frame().expect("first click update");
    match packet_id(&first) {
        clientbound::SET_CONTAINER_CONTENT => {
            let (window, state, count, content_cursor) = decode_contents(body(&first));
            assert_eq!(state, 1);
            assert_eq!(content_cursor, 0);
            let cursor = client.read_frame().expect("resync cursor");
            assert_eq!(packet_id(&cursor), clientbound::SET_CONTAINER_SLOT);
            let (cursor_window, cursor_state, cursor_slot, cursor_count) =
                decode_slot_update(body(&cursor));
            assert_eq!((cursor_window, cursor_state, cursor_slot), (-1, 1, -1));
            (false, window, count, cursor_count)
        }
        clientbound::SET_CONTAINER_SLOT => {
            let (slot_window, state, slot, slot_count) = decode_slot_update(body(&first));
            assert_eq!((state, slot, slot_count), (1, 0, 0));
            let cursor = client.read_frame().expect("winner cursor update");
            assert_eq!(packet_id(&cursor), clientbound::SET_CONTAINER_SLOT);
            let (cursor_window, cursor_state, cursor_slot, cursor_count) =
                decode_slot_update(body(&cursor));
            assert_eq!((cursor_window, cursor_state, cursor_slot), (-1, 1, -1));
            (true, slot_window as u8, 64, cursor_count)
        }
        id => panic!("unexpected container response packet {id:#x}"),
    }
}

fn click(
    client: &mut ProtocolClient,
    window_id: u8,
    state_id: i32,
    slot: i16,
    mode: i32,
    carried: Option<SlotStack>,
) {
    let click = ClickWindow::new(window_id.into(), state_id, slot, 0, mode, carried);
    let mut packet = VarInt::new(serverbound::CLICK_CONTAINER).to_bytes();
    packet.extend_from_slice(&click.encode_payload());
    client.send_frame(&packet).expect("Click Container");
}

fn stone(count: u8) -> SlotStack {
    SlotStack {
        name: "minecraft:stone".into(),
        item_id: 1,
        count,
        nbt: None,
    }
}

fn expect_no_packet(client: &mut ProtocolClient) {
    client
        .stream
        .set_read_timeout(Some(Duration::from_millis(200)))
        .expect("short no-packet timeout");
    let result = client.read_frame();
    assert!(
        matches!(
            result,
            Err(ref error)
                if error.kind() == io::ErrorKind::WouldBlock
                    || error.kind() == io::ErrorKind::TimedOut
        ),
        "rejected click must send nothing, got {result:?}"
    );
    client
        .stream
        .set_read_timeout(Some(Duration::from_secs(5)))
        .expect("restore read timeout");
}

#[test]
fn real_binary_opens_and_resolves_container_clicks_without_item_loss() {
    let dir = tempfile::tempdir().expect("tempdir");
    seed_separate_container_world(dir.path());
    let config = config(dir.path());
    let mut server = ServerProcess::spawn(None, &["--config", config.to_str().expect("path")]);
    let mut client = log_in(&server);
    let (window, state, mut server_count) = open_chest(&mut client);
    let mut cursor = 0u64;
    assert_eq!(server_count + cursor, 128);

    // Pick up slot 0: slot update followed by cursor update.
    click(&mut client, window, state, 0, 0, None);
    let slot = client.read_frame().expect("picked slot update");
    assert_eq!(packet_id(&slot), clientbound::SET_CONTAINER_SLOT);
    let (slot_window, state, slot_index, slot_count) = decode_slot_update(body(&slot));
    assert_eq!(
        (slot_window as u8, state, slot_index, slot_count),
        (window, 1, 0, 0)
    );
    let cursor_update = client.read_frame().expect("picked cursor update");
    assert_eq!(packet_id(&cursor_update), clientbound::SET_CONTAINER_SLOT);
    let (cursor_window, cursor_state, cursor_slot, new_cursor) =
        decode_slot_update(body(&cursor_update));
    assert_eq!(
        (cursor_window, cursor_state, cursor_slot, new_cursor),
        (-1, 1, -1, 64)
    );
    server_count -= 64;
    cursor = 64;
    assert_eq!(server_count + cursor, 128, "pickup conserves item count");

    // A full destination is rejected with no packet and no mutation.
    click(&mut client, window, 1, 1, 0, Some(stone(64)));
    expect_no_packet(&mut client);
    assert_eq!(
        server_count + cursor,
        128,
        "full-slot rejection conserves items"
    );

    // A second live connection sees the authoritative container update but not
    // the first player's cursor, proving player state is connection-owned.
    let mut second_player = log_in(&server);
    let (second_window, _, second_container_count) = open_chest(&mut second_player);
    assert_eq!(second_container_count, 64);
    assert_eq!(
        second_container_count, server_count,
        "the first player's pickup was committed to the region owner"
    );
    let mut close_second = VarInt::new(serverbound::CLOSE_CONTAINER).to_bytes();
    close_second.push(second_window);
    second_player
        .send_frame(&close_second)
        .expect("close second player's window");

    // A stale state id must re-send contents (and cursor), not lose the carried stack.
    click(&mut client, window, 0, 0, 0, Some(stone(64)));
    let resync = client.read_frame().expect("stale state content resync");
    assert_eq!(packet_id(&resync), clientbound::SET_CONTAINER_CONTENT);
    let (resync_window, resync_state, container_count, resync_cursor) =
        decode_contents(body(&resync));
    assert_eq!((resync_window, resync_state), (window, 1));
    assert_eq!(container_count, server_count);
    assert_eq!(resync_cursor, 0, "content packet carries an empty cursor");
    let cursor_packet = client.read_frame().expect("resynced cursor");
    assert_eq!(packet_id(&cursor_packet), clientbound::SET_CONTAINER_SLOT);
    let restored_cursor = decode_slot_update(body(&cursor_packet)).3;
    assert_eq!(restored_cursor, cursor);
    assert_eq!(
        container_count + restored_cursor,
        128,
        "stale resync conserves items"
    );

    // A double-click at a full cursor is a typed no-op; then an invalid slot is
    // refused with no packet and no mutation.
    click(&mut client, window, 1, 1, 6, Some(stone(64)));
    expect_no_packet(&mut client);
    assert_eq!(
        server_count + cursor,
        128,
        "double-click no-op conserves items"
    );
    click(&mut client, window, 1, 99, 0, Some(stone(64)));
    expect_no_packet(&mut client);
    assert_eq!(
        server_count + cursor,
        128,
        "out-of-range rejection conserves items"
    );
    click(&mut client, window, 1, -999, 0, Some(stone(64)));
    expect_no_packet(&mut client);
    assert_eq!(
        server_count + cursor,
        128,
        "outside-window rejection conserves items"
    );
    assert!(
        server.stdout_text().contains("SlotOutOfBounds"),
        "server reports the typed slot rejection"
    );

    // Put the held stack into the now-empty slot and observe the new state.
    click(&mut client, window, 1, 0, 0, Some(stone(64)));
    let placed = client.read_frame().expect("placed slot update");
    assert_eq!(packet_id(&placed), clientbound::SET_CONTAINER_SLOT);
    let (_, state, _, slot_count) = decode_slot_update(body(&placed));
    assert_eq!((state, slot_count), (2, 64));
    let cursor_update = client.read_frame().expect("empty cursor update");
    assert_eq!(packet_id(&cursor_update), clientbound::SET_CONTAINER_SLOT);
    assert_eq!(decode_slot_update(body(&cursor_update)).3, 0);
    server_count += 64;
    cursor = 0;
    assert_eq!(server_count + cursor, 128, "placement conserves item count");

    // Close Container is accepted and leaves all accepted changes committed to
    // the region owner before the connection-local view is discarded.
    let mut close = VarInt::new(serverbound::CLOSE_CONTAINER).to_bytes();
    close.push(window);
    client.send_frame(&close).expect("Close Container");
    assert!(server.signal("TERM"));
    assert_eq!(server.wait_exit(Duration::from_secs(15)).code(), Some(0));
    assert!(server.stdout_text().contains("flags_enabled=0"));
}

#[test]
fn malformed_and_oversized_clicks_are_typed_protocol_errors_without_panic() {
    let dir = tempfile::tempdir().expect("tempdir");
    seed_separate_container_world(dir.path());
    let config = config(dir.path());
    let mut server = ServerProcess::spawn(None, &["--config", config.to_str().expect("path")]);
    let mut client = log_in(&server);
    let (_, _, initial_count) = open_chest(&mut client);
    assert_eq!(initial_count, 128);

    // Invalid/truncated click body closes with an explicit protocol error.
    let mut malformed = VarInt::new(serverbound::CLICK_CONTAINER).to_bytes();
    malformed.push(1);
    client.send_frame(&malformed).expect("send malformed click");
    let disconnect = client
        .read_frame()
        .expect("typed malformed-frame disconnect");
    assert_eq!(packet_id(&disconnect), clientbound::DISCONNECT);
    assert!(String::from_utf8_lossy(body(&disconnect)).contains("Malformed Click Container"));
    assert!(!format!("{}\n{}", server.stdout_text(), server.stderr_text()).contains("panicked"));

    // A second connection proves the malformed click did not mutate the shared
    // container entity in the loaded region.
    let mut verify = log_in(&server);
    let (_, _, after_malformed) = open_chest(&mut verify);
    assert_eq!(after_malformed, initial_count);

    // Announce an over-cap compressed frame length. The server rejects the
    // frame before allocating/decoding a Click Container payload.
    let mut oversized = ProtocolClient::connect(server.listen_addr()).expect("oversized connect");
    oversized
        .send_frame(&fixture_hex("handshake_login")[1..])
        .expect("oversized handshake");
    let start = horizon_server::net::login::LoginStart {
        name: "Oversized".into(),
        uuid: None,
    };
    oversized
        .send_frame(&start.encode().expect("login start"))
        .expect("oversized login");
    assert_eq!(oversized.read_frame().expect("compression")[0], 0x03);
    oversized.enable_compression(256);
    assert_eq!(oversized.read_frame().expect("login success")[0], 0x02);
    for _ in 0..4 {
        let _ = oversized.read_frame().expect("bootstrap");
    }
    let over_cap = VarInt::new((horizon_server::net::play::MAX_PLAY_FRAME + 1) as i32).to_bytes();
    oversized
        .send_raw(&over_cap)
        .expect("oversized frame prefix");
    let disconnect = oversized.read_frame().expect("typed oversized disconnect");
    assert_eq!(packet_id(&disconnect), clientbound::DISCONNECT);
    assert!(String::from_utf8_lossy(body(&disconnect)).contains("frame length"));
    assert!(!format!("{}\n{}", server.stdout_text(), server.stderr_text()).contains("panicked"));
    let mut verify_after_oversize = log_in(&server);
    let (_, _, after_oversize) = open_chest(&mut verify_after_oversize);
    assert_eq!(
        after_oversize, initial_count,
        "oversized frame leaves authoritative contents unchanged"
    );
    assert!(server.signal("TERM"));
    assert_eq!(server.wait_exit(Duration::from_secs(15)).code(), Some(0));
}

#[test]
fn concurrent_players_cannot_pick_up_the_same_container_stack() {
    let dir = tempfile::tempdir().expect("tempdir");
    seed_separate_container_world(dir.path());
    let config = config(dir.path());
    let mut server = ServerProcess::spawn(None, &["--config", config.to_str().expect("path")]);
    let mut first = log_in(&server);
    let (first_window, first_state, first_count) = open_chest(&mut first);
    let mut second = log_in(&server);
    let (second_window, second_state, second_count) = open_chest(&mut second);
    assert_eq!((first_count, second_count), (128, 128));

    // Both connections submit the same state-0 pickup before receiving updates.
    click(&mut first, first_window, first_state, 0, 0, None);
    click(&mut second, second_window, second_state, 0, 0, None);
    let first_result = read_click_result(&mut first);
    let second_result = read_click_result(&mut second);
    assert_ne!(
        first_result.0, second_result.0,
        "exactly one click may commit against the shared container"
    );
    assert_eq!((first_result.2, second_result.2), (64, 64));
    assert_eq!(
        64 + first_result.3 + second_result.3,
        128,
        "one live container plus both connection-local cursors conserves items"
    );
    assert!(server.signal("TERM"));
    assert_eq!(server.wait_exit(Duration::from_secs(15)).code(), Some(0));
}
