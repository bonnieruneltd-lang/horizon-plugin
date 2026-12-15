//! Captured status-ping exchange over a real TCP socket (ADR-0001 I0 item 3)
//! and malformed-input handling against the running server (item 4).
//!
//! The client sends the committed hex fixtures byte for byte and the server's
//! bytes are compared to the committed response fixtures, so a drift in either
//! direction fails here rather than in a prose description.
//!
//! The status response is pinned as `tests/fixtures/status_response.hex` — the
//! full payload `VarInt(0x00) || VarInt(json.len()) || json` — with
//! `tests/fixtures/status_response.json` kept alongside for readability. The
//! payload is then *decoded* the way a vanilla client reads it (packet id, then
//! a bounded `String (32767)`, whole payload consumed), so the fixture pins the
//! documented layout instead of echoing whatever the encoder happens to emit.

mod common;

use common::*;
use horizon_core::wire::{VarInt, WireError, MAX_STRING_BYTES};
use horizon_server::net::status::{encode_status_response, StatusInfo};
use std::net::SocketAddr;
use std::time::{Duration, Instant};

struct Exchange {
    handshake: Vec<u8>,
    request: Vec<u8>,
    response_prefix: Vec<u8>,
    response_payload: Vec<u8>,
    ping: Vec<u8>,
    pong: Vec<u8>,
}

fn run_exchange(addr: SocketAddr) -> Exchange {
    let mut client = StatusClient::connect(addr).expect("connect");
    let handshake = fixture_hex("handshake_status");
    let request = fixture_hex("status_request");
    let ping = fixture_hex("status_ping");

    client.send_raw(&handshake).expect("send handshake");
    client.send_raw(&request).expect("send status request");
    let (response_prefix, response_payload) = client.read_frame().expect("status response");
    client.send_raw(&ping).expect("send ping");
    let (pong_prefix, pong_payload) = client.read_frame().expect("pong");
    let mut pong = pong_prefix;
    pong.extend_from_slice(&pong_payload);
    assert!(
        client.closed(),
        "server closes the connection after the pong"
    );

    Exchange {
        handshake,
        request,
        response_prefix,
        response_payload,
        ping,
        pong,
    }
}

fn test_config(dir: &std::path::Path) -> horizon_server::ServerConfig {
    load_config(dir, |rules| {
        rules.server.port = 0;
        rules.server.motd = "Horizon status test".to_string();
        rules.server.max_players = 7;
        rules.server.region_ids = vec![0, 1];
        rules.server.shutdown_drain_secs = 10;
    })
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn status_ping_matches_the_captured_golden_trace() {
    let dir = tempfile::tempdir().expect("tempdir");
    let server = InProcessServer::start(test_config(dir.path())).await;
    let addr = server.addr();
    let exchange = tokio::task::spawn_blocking(move || run_exchange(addr))
        .await
        .expect("exchange task");

    // Client → server: exactly the captured frames.
    assert_eq!(exchange.handshake, fixture_hex("handshake_status"));
    assert_eq!(exchange.request, fixture_hex("status_request"));
    assert_eq!(exchange.ping, fixture_hex("status_ping"));

    // Server → client: `VarInt(0x00) || VarInt(json.len()) || json`, pinned by
    // the committed fixture and decoded the way a vanilla client reads it.
    let json = fixture_text("status_response.json");
    assert_bytes_eq(
        &exchange.response_payload,
        &fixture_hex("status_response"),
        "status response payload drifted from the fixture",
    );
    assert_eq!(
        exchange.response_prefix,
        VarInt::new(exchange.response_payload.len() as i32).to_bytes(),
        "status response frame length prefix"
    );

    // A spec client reads id → bounded string and must consume the whole
    // payload; anything else means the length prefix and body disagree.
    let (id, decoded) =
        decode_status_response(&exchange.response_payload).unwrap_or_else(|error| {
            panic!(
                "status response is not `id || VarInt(len) || json`: {error}\npayload: {}",
                encode_hex(&exchange.response_payload)
            )
        });
    assert_eq!(id, 0x00, "status response packet id");
    assert_eq!(decoded, json, "status response JSON body");

    // Pong echoes the client's `long` (0x0102030405060708) verbatim.
    assert_eq!(exchange.pong, fixture_hex("status_pong"));
    assert_eq!(exchange.pong[1], 0x01);
    assert_eq!(&exchange.pong[2..], &PING_LONG.to_be_bytes());

    let parsed: serde_json::Value = serde_json::from_str(&decoded).expect("status JSON parses");
    assert_eq!(parsed["version"]["protocol"], 763);
    assert_eq!(parsed["version"]["name"], "1.20.1");
    assert_eq!(parsed["players"]["max"], 7);
    assert_eq!(parsed["players"]["online"], 0);
    assert_eq!(parsed["description"]["text"], "Horizon status test");
    assert_eq!(parsed["enforcesSecureChat"], false);

    let report = server.shutdown().await.expect("clean shutdown");
    assert_eq!(report.connections_accepted, 1);
    assert_eq!(report.connections_drained, 1);
    assert_eq!(report.connections_aborted, 0);
    assert_eq!(report.regions.len(), 2);
    assert_eq!(report.save_hook_runs, 1);
}

/// Connects, sends `bytes`, and asserts the server closes the connection rather
/// than hanging or answering.
fn assert_closed_after(addr: SocketAddr, bytes: &[u8]) {
    let mut client = StatusClient::connect(addr).expect("connect");
    client.send_raw(bytes).expect("send malformed bytes");
    assert!(
        client.closed(),
        "server should close the connection after {} malformed bytes",
        bytes.len()
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn malformed_input_closes_the_connection_and_keeps_the_server_serving() {
    let dir = tempfile::tempdir().expect("tempdir");
    let server = InProcessServer::start(test_config(dir.path())).await;
    let addr = server.addr();

    // Five-byte length prefix: protocol 763 writes at most three.
    assert_closed_after(addr, &[0xFF, 0xFF, 0xFF, 0xFF, 0x0F]);
    // Length 2 097 151 (the 21-bit cap) exceeds the handshake-state cap of 4 KiB,
    // so it is refused *before* the body buffer is allocated. The bound is the
    // discriminator: reading this with the 2 MiB frame cap (PROBE-0001) would
    // reserve the buffer and close only on the 5 s idle timeout.
    let started = Instant::now();
    assert_closed_after(addr, &[0xFF, 0xFF, 0x7F]);
    assert!(
        started.elapsed() < Duration::from_secs(1),
        "an over-cap handshake prefix must be refused before the body is awaited \
         (took {:?}; the idle timeout is 5s)",
        started.elapsed()
    );
    // Frame length 2 but a handshake body that stops after the packet id.
    assert_closed_after(addr, &[0x02, 0x00, 0x00]);
    // An empty frame is not a handshake.
    assert_closed_after(addr, &[0x00]);

    // A handshake followed by an unknown serverbound id in the status state.
    let mut unknown_id = fixture_hex("handshake_status");
    unknown_id.extend_from_slice(&[0x01, 0x07]);
    assert_closed_after(addr, &unknown_id);

    // A login handshake belongs to I1, and the status path must hand it over
    // rather than answer or refuse it: `Login Start` therefore draws the login
    // state's `Set Compression` — compression is on at the shipped threshold —
    // not a status response. (In I0 this connection was refused; I1 serves it.)
    let mut login = StatusClient::connect(addr).expect("connect");
    login
        .handshake(763, "localhost", 25565, 2)
        .expect("send login handshake");
    login
        .send_raw(&fixture_hex("login_start_steve"))
        .expect("send Login Start");
    let (_, set_compression) = login.read_frame().expect("login state answers");
    assert_eq!(
        i32::from(set_compression[0]),
        horizon_server::net::state::login::SET_COMPRESSION.0,
        "a login handshake is served by I1, not by the status path"
    );
    drop(login);

    // The server is still alive and still answers a clean exchange.
    let exchange = tokio::task::spawn_blocking(move || run_exchange(addr))
        .await
        .expect("exchange task");
    assert_eq!(exchange.pong[1], 0x01);

    let report = server.shutdown().await.expect("clean shutdown");
    // 5 malformed frames + 1 login session (served by I1) + 1 clean exchange.
    assert_eq!(report.connections_accepted, 7);
    assert_eq!(report.save_hook_runs, 1);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_idle_connection_is_drained_without_aborting() {
    let dir = tempfile::tempdir().expect("tempdir");
    let server = InProcessServer::start(test_config(dir.path())).await;
    let addr = server.addr();
    // Connect and say nothing: the status handler's idle timeout bounds it, so
    // the drain finishes without force-aborting the task.
    let idle = StatusClient::connect(addr).expect("connect");
    tokio::time::sleep(Duration::from_millis(50)).await;
    let report = server.shutdown().await.expect("clean shutdown");
    assert_eq!(report.connections_accepted, 1);
    assert_eq!(report.connections_aborted, 0);
    drop(idle);
}

#[test]
fn the_status_json_escapes_the_motd_instead_of_injecting_fields() {
    // A quote/brace in the motd must stay inside the description string; the
    // status payload is a chat component, not a place to splice JSON.
    let info = horizon_server::net::status::StatusInfo {
        version_name: "1.20.1".to_string(),
        protocol: horizon_ui::PROTOCOL_VERSION,
        max_players: 1,
        online: 0,
        motd: "a\",\"players\":{\"max\":99999}".to_string(),
    };
    let json = info.response_json();
    let parsed: serde_json::Value = serde_json::from_str(&json)
        .unwrap_or_else(|error| panic!("invalid status JSON: {error}\n{json}"));
    assert_eq!(parsed["players"]["max"], 1, "injected field must not win");
    assert!(
        parsed["description"]["text"]
            .as_str()
            .expect("description text")
            .contains("\",\"players\""),
        "motd text must be preserved verbatim inside the component"
    );
}

/// The `StatusInfo` the socket test configures, so the committed fixture, the
/// pure layout test and the live exchange all describe the same response.
fn fixture_info(motd: &str) -> StatusInfo {
    StatusInfo {
        version_name: "1.20.1".to_string(),
        protocol: horizon_ui::PROTOCOL_VERSION,
        max_players: 7,
        online: 0,
        motd: motd.to_string(),
    }
}

#[test]
fn status_response_payload_pins_the_documented_layout() {
    let json = fixture_text("status_response.json");
    let payload = encode_status_response(&fixture_info("Horizon status test")).expect("encode");

    // `VarInt(0x00) || VarInt(json.len()) || json`, written out from the
    // protocol 763 layout rather than copied from the encoder's output.
    let mut expected = Vec::new();
    expected.push(0x00);
    VarInt::new(json.len() as i32).write_to(&mut expected);
    expected.extend_from_slice(json.as_bytes());

    assert_bytes_eq(
        &payload,
        &expected,
        "documented `id || VarInt(length) || json` layout",
    );
    assert_bytes_eq(
        &payload,
        &fixture_hex("status_response"),
        "committed status_response.hex fixture",
    );

    // What a client sees first: id `0x00`, the two-byte length prefix for the
    // 159-byte body (`0x9f 0x01`), then `{` (`0x7b`). The old code put `0x7b`
    // right after the id, where a client reads it as "123-byte string".
    assert_eq!(
        &payload[..4],
        &[0x00, 0x9f, 0x01, 0x7b],
        "id, length prefix, then the opening brace"
    );
    assert_eq!(payload.len(), 3 + json.len());
    assert_eq!(decode_status_response(&payload), Ok((0x00, json)));
}

#[test]
fn a_status_response_without_the_string_length_is_rejected() {
    // Regression for the S1 bug: `0x00 || json` with no `String` length prefix.
    // A client reads the first body byte `{` (0x7b = 123) as the length, so the
    // body is truncated — the payload must never decode as a complete response.
    let json = fixture_text("status_response.json");
    let mut unprefixed = vec![0x00];
    unprefixed.extend_from_slice(json.as_bytes());

    let error = decode_status_response(&unprefixed)
        .expect_err("`0x00 || json` must not decode as a status response");
    assert!(
        error.contains("trailing bytes"),
        "expected a trailing-bytes rejection, got: {error}"
    );

    // The same body with its length prefix is accepted, so the test is about
    // the prefix and nothing else.
    let mut prefixed = vec![0x00];
    VarInt::new(json.len() as i32).write_to(&mut prefixed);
    prefixed.extend_from_slice(json.as_bytes());
    assert_eq!(decode_status_response(&prefixed), Ok((0x00, json)));
}

#[test]
fn an_oversized_status_json_is_refused_instead_of_truncated() {
    // `JSON Response` is `String (32767)`: a motd that pushes the body past the
    // documented cap is an error (the connection closes), never a silent
    // truncation and never an unbounded write.
    match encode_status_response(&fixture_info(&"a".repeat(MAX_STRING_BYTES))) {
        Err(WireError::StringTooLong { max, .. }) => assert_eq!(max, MAX_STRING_BYTES),
        Err(other) => panic!("unexpected error for an oversized body: {other}"),
        Ok(_) => panic!("a JSON body over the documented cap must not be encoded"),
    }

    // A motd that keeps the body inside the cap still round-trips.
    let info = fixture_info(&"a".repeat(1024));
    let json = info.response_json();
    let payload = encode_status_response(&info).expect("fits the cap");
    assert_eq!(decode_status_response(&payload), Ok((0x00, json.clone())));
    assert!(json.len() <= MAX_STRING_BYTES);
}
