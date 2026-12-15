//! I1 login → play state machine over real loopback TCP (in-process server,
//! ephemeral port).
//!
//! The client here is the independent one from `tests/common` (`ProtocolClient`):
//! it builds and parses the compressed wire format itself, so these tests do not
//! merely echo the server's own codec back at it.
//!
//! Every test uses a real `TcpStream` against `Server::bind(port = 0)`.

mod common;

use common::*;
use std::net::SocketAddr;
use std::time::{Duration, Instant};

fn test_config(
    dir: &std::path::Path,
    keep_alive: u64,
    timeout: u64,
    threshold: i32,
) -> horizon_server::ServerConfig {
    load_config(dir, |rules| {
        rules.server.port = 0;
        rules.server.motd = "Horizon login test".to_string();
        rules.server.max_players = 20;
        rules.server.region_ids = vec![];
        rules.server.shutdown_drain_secs = 10;
        rules.server.compression_threshold = threshold;
        rules.server.keep_alive_secs = keep_alive;
        rules.server.keep_alive_timeout_secs = timeout;
    })
}

/// Opens a connection and completes handshake + login through `Login Success`.
///
/// Protocol 763 has no `Login Acknowledged`; the client is in play as soon as it
/// reads `Login Success`.
///
/// Returns the client (already compression-aware) and the `Login Success`
/// payload so callers can assert on the identity the server assigned.
fn log_in(addr: SocketAddr, name: &str, threshold: i32) -> (ProtocolClient, Vec<u8>) {
    let mut client = ProtocolClient::connect(addr).expect("connect");

    // Handshake (login), then Login Start. Both are uncompressed.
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

    // Set Compression, then the compressed wire format for everything after it.
    let set_compression = client.read_frame().expect("set compression");
    assert_eq!(
        set_compression,
        horizon_server::net::login::encode_set_compression(threshold),
        "the server must announce the configured threshold before Login Success"
    );
    client.enable_compression(threshold);
    let success = client.read_frame().expect("login success");

    (client, success)
}

/// Reads the four I2b play-bootstrap packets in wire order and confirms the
/// teleport, returning the packet ids.
///
/// I1 asserted "the first play packet is a keep-alive"; I2b legitimately puts the
/// world handshake in front of it. The bootstrap is *checked* here, not skipped:
/// a change to it fails every I1 test that logs in.
fn drain_bootstrap(client: &mut ProtocolClient) -> Vec<i32> {
    let mut ids = Vec::new();
    let mut teleport_id = None;
    for index in 0..4 {
        let payload = client.read_frame().expect("play bootstrap frame");
        let (id, _) = horizon_core::wire::VarInt::read_from(&payload).expect("packet id");
        ids.push(id.value());
        if index == 2 {
            // Synchronize Player Position: x, y, z (doubles), yaw, pitch
            // (floats), flags (byte), then the teleport id as a VarInt.
            let teleport_at = 1 + 8 * 3 + 4 * 2 + 1;
            let (teleport, _) =
                horizon_core::wire::VarInt::read_from(&payload[teleport_at..]).expect("teleport");
            teleport_id = Some(teleport.value());
        }
    }
    assert_eq!(
        ids,
        vec![
            horizon_ui::clientbound::JOIN_GAME,
            horizon_ui::clientbound::SET_CENTER_CHUNK,
            horizon_ui::clientbound::PLAYER_POSITION,
            horizon_ui::clientbound::CHUNK_DATA,
        ],
        "the I2b play bootstrap, in wire order"
    );
    let mut ack =
        horizon_core::wire::VarInt::new(horizon_ui::serverbound::CONFIRM_TELEPORTATION).to_bytes();
    horizon_core::wire::VarInt::new(teleport_id.expect("a teleport id")).write_to(&mut ack);
    client.send_frame(&ack).expect("confirm teleportation");
    ids
}

#[test]
fn login_reaches_play_with_compression_and_answers_a_keep_alive() {
    let dir = tempfile::tempdir().expect("tempdir");
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .build()
        .expect("runtime");
    let server = runtime.block_on(common::InProcessServer::start(test_config(
        dir.path(),
        1,
        5,
        256,
    )));
    let addr = server.addr();

    let (mut client, success) = log_in(addr, "Steve", 256);

    // Login Success: id, the offline UUID, the name, zero properties.
    let uuid = horizon_server::net::uuid::offline_uuid("Steve");
    let mut expected = vec![0x02];
    expected.extend_from_slice(&uuid);
    expected.push(5);
    expected.extend_from_slice(b"Steve");
    expected.push(0);
    assert_bytes_eq(&success, &expected, "Login Success payload");

    // The world handshake arrives before the first keep-alive; it is checked
    // here and the teleport confirmed, exactly as a client does.
    drain_bootstrap(&mut client);

    // The keep-alive is one interval away, carries the configured id and a
    // monotonically increasing long, and the answered session stays open.
    let first = expect_keep_alive(&mut client);
    assert_eq!(first, 1, "first keep-alive id");
    answer_keep_alive(&mut client, first);
    let second = expect_keep_alive(&mut client);
    assert_eq!(second, 2, "the next keep-alive uses the next id");
    answer_keep_alive(&mut client, second);

    drop(client);
    let report = runtime.block_on(server.shutdown()).expect("drain");
    assert_eq!(report.connections_aborted, 0, "no leaked connection task");
    assert_eq!(report.connections_accepted, 1);
}

#[test]
fn a_silent_client_is_disconnected_with_a_timeout_reason() {
    let dir = tempfile::tempdir().expect("tempdir");
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .build()
        .expect("runtime");
    let server = runtime.block_on(common::InProcessServer::start(test_config(
        dir.path(),
        1,
        1,
        256,
    )));
    let addr = server.addr();

    let (mut client, _) = log_in(addr, "Steve", 256);
    drain_bootstrap(&mut client);
    let id = expect_keep_alive(&mut client);
    assert_eq!(id, 1);

    // Do not answer: a play Disconnect must arrive, with a reason, then EOF.
    let started = Instant::now();
    let disconnect = client
        .read_frame_or_eof()
        .expect("read disconnect")
        .expect("server must send a disconnect");
    assert!(
        started.elapsed() < Duration::from_secs(5),
        "timeout took {:?} for a 1s timeout",
        started.elapsed()
    );
    let (disconnect_id, reason) = decode_disconnect(&disconnect);
    assert_eq!(
        disconnect_id,
        horizon_ui::clientbound::DISCONNECT,
        "the play disconnect id comes from the UI table"
    );
    assert!(reason.contains("Timed out"), "{reason}");
    assert!(client.closed());

    let report = runtime.block_on(server.shutdown()).expect("drain");
    assert_eq!(report.connections_aborted, 0);
}

#[test]
fn a_compressed_keep_alive_echo_is_accepted() {
    // Threshold 8: the 9-byte keep-alive echo is above it, so both directions
    // use the zlib form. This is the inbound decompression path over a socket.
    let dir = tempfile::tempdir().expect("tempdir");
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .build()
        .expect("runtime");
    let server = runtime.block_on(common::InProcessServer::start(test_config(
        dir.path(),
        1,
        5,
        8,
    )));
    let addr = server.addr();

    let (mut client, _) = log_in(addr, "Steve", 8);
    drain_bootstrap(&mut client);
    let first = expect_keep_alive(&mut client);
    answer_keep_alive(&mut client, first);
    let second = expect_keep_alive(&mut client);
    assert_eq!(second, first + 1, "the compressed echo was accepted");
    answer_keep_alive(&mut client, second);

    drop(client);
    let report = runtime.block_on(server.shutdown()).expect("drain");
    assert_eq!(report.connections_aborted, 0);
}

#[test]
fn an_unsupported_protocol_is_refused_with_a_reason_and_the_server_stays_up() {
    let dir = tempfile::tempdir().expect("tempdir");
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .build()
        .expect("runtime");
    let server = runtime.block_on(common::InProcessServer::start(test_config(
        dir.path(),
        1,
        5,
        256,
    )));
    let addr = server.addr();

    let handshake = horizon_server::net::handshake::Handshake {
        protocol: 762,
        server_address: "localhost".to_string(),
        server_port: 25565,
        next_state: horizon_server::net::handshake::NextState::Login,
    };
    let mut client = ProtocolClient::connect(addr).expect("connect");
    client
        .send_frame(&handshake.encode().expect("handshake"))
        .expect("send handshake");
    let disconnect = client.read_frame().expect("login disconnect");
    let (id, reason) = decode_disconnect(&disconnect);
    assert_eq!(id, 0x00, "login-state disconnect id");
    assert!(reason.contains("763"), "{reason}");
    assert!(reason.contains("762"), "{reason}");
    assert!(client.closed());

    // Health: the I0 status goldens still replay byte for byte.
    let mut status = common::StatusClient::connect(addr).expect("connect");
    status
        .send_raw(&fixture_hex("handshake_status"))
        .expect("handshake");
    status
        .send_raw(&fixture_hex("status_request"))
        .expect("request");
    let (_, response) = status.read_frame().expect("status response");
    // Health, not a golden replay: this config's motd/max differ from the
    // pinned status fixture, so check the same layout structurally.
    let (status_id, json) = decode_status_response(&response).expect("status response decodes");
    assert_eq!(status_id, 0x00);
    assert!(json.contains("\"max\":20"), "{json}");
    assert!(json.contains("Horizon login test"), "{json}");

    let report = runtime.block_on(server.shutdown()).expect("drain");
    assert_eq!(report.connections_aborted, 0);
}

#[test]
fn a_malformed_login_start_is_refused_with_a_reason() {
    let dir = tempfile::tempdir().expect("tempdir");
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .build()
        .expect("runtime");
    let server = runtime.block_on(common::InProcessServer::start(test_config(
        dir.path(),
        1,
        5,
        256,
    )));
    let addr = server.addr();

    for (case, payload) in [
        ("name too long", {
            let mut bytes = vec![0x00, 17];
            bytes.extend_from_slice(b"abcdefghijklmnopq");
            bytes
        }),
        ("name outside the grammar", {
            let mut bytes = vec![0x00, 4];
            bytes.extend_from_slice(b"a b\n");
            bytes
        }),
        ("uuid flag 2", {
            let mut bytes = vec![0x00, 5];
            bytes.extend_from_slice(b"Steve");
            bytes.push(2);
            bytes
        }),
    ] {
        let mut client = ProtocolClient::connect(addr).expect("connect");
        client
            .send_frame(&fixture_hex("handshake_login")[1..])
            .expect("handshake");
        client.send_frame(&payload).expect("login start");
        let disconnect = client.read_frame().expect("login disconnect");
        let (id, reason) = decode_disconnect(&disconnect);
        assert_eq!(id, 0x00, "{case}: login disconnect id");
        assert!(
            reason.contains("Login failed"),
            "{case}: reason must explain the refusal: {reason}"
        );
        assert!(client.closed(), "{case}: connection closes");
    }

    let report = runtime.block_on(server.shutdown()).expect("drain");
    assert_eq!(report.connections_aborted, 0);
}

#[test]
fn a_login_frame_above_the_cap_closes_without_touching_the_server() {
    let dir = tempfile::tempdir().expect("tempdir");
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .build()
        .expect("runtime");
    let server = runtime.block_on(common::InProcessServer::start(test_config(
        dir.path(),
        1,
        5,
        256,
    )));
    let addr = server.addr();

    // `MAX_LOGIN_FRAME` is 1024; declare 1025 (0x81 0x08) and send no body.
    let mut client = ProtocolClient::connect(addr).expect("connect");
    client.send_raw(&[0x81, 0x08]).ok();

    let mut sink = [0u8; 512];
    let mut closed = false;
    for _ in 0..50 {
        match std::io::Read::read(&mut client.stream, &mut sink) {
            Ok(0) | Err(_) => {
                closed = true;
                break;
            }
            Ok(_) => {}
        }
    }
    assert!(closed, "an oversized login frame must close the connection");

    // Health after the abuse.
    let mut status = common::StatusClient::connect(addr).expect("connect");
    status
        .send_raw(&fixture_hex("handshake_status"))
        .expect("handshake");
    status
        .send_raw(&fixture_hex("status_request"))
        .expect("request");
    let (_, response) = status.read_frame().expect("status response");
    assert_eq!(response[0], 0x00);

    let report = runtime.block_on(server.shutdown()).expect("drain");
    assert_eq!(report.connections_aborted, 0);
}

fn expect_keep_alive(client: &mut ProtocolClient) -> i64 {
    let payload = client.read_frame().expect("keep alive");
    let (id, offset) = horizon_core::wire::VarInt::read_from(&payload).expect("packet id");
    assert_eq!(
        payload.len() - offset,
        8,
        "keep alive carries exactly one long"
    );
    assert_eq!(
        id.value(),
        horizon_ui::clientbound::KEEP_ALIVE,
        "keep-alive id must come from the UI protocol table"
    );
    let mut bytes = [0u8; 8];
    bytes.copy_from_slice(&payload[offset..]);
    i64::from_be_bytes(bytes)
}

/// Echoes a keep-alive id back the way a client does.
fn answer_keep_alive(client: &mut ProtocolClient, id: i64) {
    let mut payload =
        horizon_core::wire::VarInt::new(horizon_ui::serverbound::KEEP_ALIVE).to_bytes();
    payload.extend_from_slice(&id.to_be_bytes());
    client.send_frame(&payload).expect("keep alive echo");
}

#[test]
fn the_connection_cap_still_holds_with_play_sessions() {
    let dir = tempfile::tempdir().expect("tempdir");
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .build()
        .expect("runtime");
    let config = load_config(dir.path(), |rules| {
        rules.server.port = 0;
        rules.server.region_ids = vec![];
        rules.server.max_connections = 1;
        rules.server.compression_threshold = 256;
        rules.server.keep_alive_secs = 5;
        rules.server.keep_alive_timeout_secs = 10;
    });
    let server = runtime.block_on(common::InProcessServer::start(config));
    let addr = server.addr();

    let (held, _) = log_in(addr, "Steve", 256);

    // The second connection is refused at accept time: it gets EOF without any
    // handshake being read.
    let mut second = ProtocolClient::connect(addr).expect("connect");
    second
        .stream
        .set_read_timeout(Some(Duration::from_secs(2)))
        .ok();
    let mut sink = [0u8; 64];
    let refused = !matches!(
        std::io::Read::read(&mut second.stream, &mut sink),
        Ok(n) if n > 0
    );
    assert!(refused, "the cap must refuse the second connection");
    drop(second);

    // After the held session closes, a status ping is served again.
    drop(held);
    std::thread::sleep(Duration::from_millis(100));
    let mut status = common::StatusClient::connect(addr).expect("connect");
    status
        .send_raw(&fixture_hex("handshake_status"))
        .expect("handshake");
    status
        .send_raw(&fixture_hex("status_request"))
        .expect("request");
    let (_, response) = status.read_frame().expect("status response");
    assert_eq!(response[0], 0x00);

    runtime.block_on(server.shutdown()).expect("drain");
}

#[test]
fn a_keep_alive_echo_with_nothing_outstanding_disconnects() {
    let dir = tempfile::tempdir().expect("tempdir");
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .build()
        .expect("runtime");
    let server = runtime.block_on(common::InProcessServer::start(test_config(
        dir.path(),
        30,
        60,
        256,
    )));
    let addr = server.addr();

    let (mut client, _) = log_in(addr, "Steve", 256);
    drain_bootstrap(&mut client);
    // No keep-alive has been sent yet (interval 30 s): an echo is a protocol
    // error and must be refused with a reason, not ignored.
    answer_keep_alive(&mut client, 7);
    let disconnect = client
        .read_frame_or_eof()
        .expect("read disconnect")
        .expect("server must send a disconnect");
    let (_, reason) = decode_disconnect(&disconnect);
    assert!(
        reason.contains("Unexpected keep-alive"),
        "reason must name the problem: {reason}"
    );

    let report = runtime.block_on(server.shutdown()).expect("drain");
    assert_eq!(report.connections_aborted, 0);
}

#[test]
fn a_client_that_sends_nothing_after_login_start_reaches_play() {
    // Regression for the S2 bug: protocol 763 has no `Login Acknowledged`, so a
    // client that says nothing after `Login Start` must still reach play. The
    // client here writes handshake + Login Start and then *never writes again*.
    let dir = tempfile::tempdir().expect("tempdir");
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .build()
        .expect("runtime");
    let server = runtime.block_on(common::InProcessServer::start(test_config(
        dir.path(),
        1,
        5,
        256,
    )));
    let addr = server.addr();

    let mut client = ProtocolClient::connect(addr).expect("connect");
    client
        .send_frame(&fixture_hex("handshake_login")[1..])
        .expect("handshake");
    let start = horizon_server::net::login::LoginStart {
        name: "Steve".to_string(),
        uuid: None,
    };
    client
        .send_frame(&start.encode().expect("login start"))
        .expect("login start");

    // Set Compression, Login Success, then the first play packet — with no
    // client frame in between.
    assert_eq!(
        client.read_frame().expect("set compression")[0],
        0x03,
        "Set Compression"
    );
    client.enable_compression(256);
    assert_eq!(
        client.read_frame().expect("login success")[0],
        0x02,
        "Login Success"
    );
    drain_bootstrap(&mut client);
    let first = expect_keep_alive(&mut client);
    assert_eq!(first, 1, "play started without any login acknowledgement");
    answer_keep_alive(&mut client, first);
    let second = expect_keep_alive(&mut client);
    assert_eq!(second, 2, "two keep-alives, still no login ack sent");

    drop(client);
    let report = runtime.block_on(server.shutdown()).expect("drain");
    assert_eq!(report.connections_aborted, 0);
}

#[test]
fn a_login_ack_from_a_1_20_2_client_is_an_unknown_play_packet() {
    // The 764 `Login Acknowledged` (serverbound 0x03) is not a 763 packet. If a
    // client sends it anyway it must be treated as an unknown *play* packet and
    // refused with a reason — never as a login requirement.
    let dir = tempfile::tempdir().expect("tempdir");
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .build()
        .expect("runtime");
    let server = runtime.block_on(common::InProcessServer::start(test_config(
        dir.path(),
        30,
        60,
        256,
    )));
    let addr = server.addr();

    let (mut client, _) = log_in(addr, "Steve", 256);
    drain_bootstrap(&mut client);
    client.send_frame(&[0x03]).expect("1.20.2 ack");
    let disconnect = client
        .read_frame_or_eof()
        .expect("read disconnect")
        .expect("server must send a disconnect");
    let (_, reason) = decode_disconnect(&disconnect);
    assert!(
        reason.contains("Unexpected packet 3 in play"),
        "the ack must be an unknown play packet, not a login step: {reason}"
    );

    let report = runtime.block_on(server.shutdown()).expect("drain");
    assert_eq!(report.connections_aborted, 0);
}
