//! Happy path, pinned byte by byte: the status response is
//! `id 0x00 || VarInt(byte length) || JSON`, and the pong is
//! `id 0x01 || i64 big-endian` echoing the client's `long`.
//!
//! A motd with multi-byte UTF-8 is deliberate: if the server wrote the string
//! length as a character count, an ASCII-only test would still pass.

use horizon_probe::client::{
    health_check, StatusClient, HEALTH_PING, NEXT_STATE_LOGIN, NEXT_STATE_STATUS, PING_REQUEST,
    PROTOCOL_763, STATUS_REQUEST,
};
use horizon_probe::codec;
use horizon_probe::harness::{ServerProcess, ServerSpec};
use horizon_probe::json::Value;
use std::net::SocketAddr;
use std::time::Duration;

const MOTD: &str = "Pr\u{fc}fstand \u{1f600} \"quoted\" \\back";
const PING_LONG: i64 = 0x0102_0304_0506_0708;

fn spec() -> ServerSpec {
    ServerSpec {
        motd: MOTD.to_string(),
        max_players: 7,
        ..ServerSpec::default()
    }
}

fn open_status(addr: SocketAddr, host: &str) -> StatusClient {
    let mut client = StatusClient::connect(addr).expect("connect");
    client
        .handshake(PROTOCOL_763, host, 25565, NEXT_STATE_STATUS)
        .expect("handshake");
    client.status_request().expect("status request");
    client
}

#[test]
fn status_response_is_id_then_varint_byte_length_then_json() {
    let mut server = ServerProcess::spawn("status-format", &spec());
    let mut client = open_status(server.addr(), "localhost");
    let response = client.read_status_response().expect("status response");

    assert_eq!(response.id, 0x00, "status response id");
    // The frame prefix must be the canonical VarInt of the payload length:
    // 1 id byte + VarInt(byte length) + that many JSON bytes.
    let json_prefix = codec::varint(response.json_bytes as i32);
    let payload_len = 1 + json_prefix.len() + response.json_bytes;
    assert_eq!(
        response.frame_prefix,
        codec::varint(payload_len as i32),
        "frame length prefix must be the canonical VarInt of the payload length"
    );

    let json = Value::parse(&response.json).expect("the status body is valid JSON");
    assert_eq!(
        json.get_path("version.protocol").and_then(|v| v.as_i64()),
        Some(763),
        "advertised protocol: {}",
        response.json
    );
    assert_eq!(
        json.get_path("version.name").and_then(|v| v.as_str()),
        Some("1.20.1"),
        "advertised version name: {}",
        response.json
    );
    assert_eq!(
        json.get_path("players.max").and_then(|v| v.as_u64()),
        Some(7),
        "players.max from config"
    );
    assert_eq!(
        json.get_path("players.online").and_then(|v| v.as_u64()),
        Some(0)
    );
    assert!(
        json.get_path("players.sample")
            .and_then(|v| v.as_array())
            .is_some(),
        "players.sample must be an array: {}",
        response.json
    );
    assert_eq!(
        json.get("description")
            .and_then(|d| d.component_text())
            .as_deref(),
        Some(MOTD),
        "the motd round-trips through the chat component: {}",
        response.json
    );
    assert!(json
        .get("enforcesSecureChat")
        .and_then(|v| v.as_bool())
        .is_some());

    // Ping and pong, then the server closes: the exchange is over.
    client.ping(PING_LONG).expect("ping");
    let pong = client.read_pong().expect("pong");
    assert_eq!(pong.id, 0x01);
    assert_eq!(pong.payload_bytes, PING_LONG.to_be_bytes());

    let close = client.wait_closed(Duration::from_secs(5));
    assert!(
        close.closed,
        "server must close after the pong (observed: {:?})",
        close
    );

    assert!(server.is_running(), "server survived a clean exchange");
    assert!(server.signal("TERM"));
    assert_eq!(
        server
            .wait_exit(Duration::from_secs(20))
            .and_then(|s| s.code()),
        Some(0)
    );
}

#[test]
fn pong_echoes_every_long_exactly() {
    let server = ServerProcess::spawn("pong-echo", &ServerSpec::default());
    for long in [
        0i64,
        1,
        -1,
        i64::MAX,
        i64::MIN,
        0x00ff_00ff_00ff_00ff,
        PING_LONG,
    ] {
        let mut client = open_status(server.addr(), "localhost");
        client
            .read_status_response()
            .unwrap_or_else(|error| panic!("status for {long:#x}: {error}"));
        client.ping(long).expect("ping");
        let pong = client
            .read_pong()
            .unwrap_or_else(|error| panic!("pong for {long:#x}: {error}"));
        assert_eq!(
            pong.payload_bytes,
            long.to_be_bytes(),
            "pong bytes for {long:#x}: got {:02x?}",
            pong.payload_bytes
        );
        assert_eq!(pong.payload, long);
    }
    assert!(
        health_check(server.addr()).is_ok(),
        "server healthy after the long sweep"
    );
}

fn handshake_wire(protocol: i32, host: &str, next_state: i32) -> Vec<u8> {
    let mut payload = codec::varint(0x00);
    payload.extend_from_slice(&codec::varint(protocol));
    codec::write_string(&mut payload, host, 255).expect("host");
    payload.extend_from_slice(&25565u16.to_be_bytes());
    payload.extend_from_slice(&codec::varint(next_state));
    codec::frame(&payload)
}

#[test]
fn pipelined_handshake_status_and_ping_in_one_write() {
    let server = ServerProcess::spawn("pipelined", &ServerSpec::default());
    let mut client = StatusClient::connect(server.addr()).expect("connect");

    let mut wire = handshake_wire(PROTOCOL_763, "localhost", NEXT_STATE_STATUS);
    wire.extend_from_slice(&codec::frame(&codec::varint(STATUS_REQUEST)));
    let mut ping = codec::varint(PING_REQUEST);
    ping.extend_from_slice(&PING_LONG.to_be_bytes());
    wire.extend_from_slice(&codec::frame(&ping));
    client.write_raw(&wire).expect("one write");

    let response = client.read_status_response().expect("status response");
    assert_eq!(response.id, 0x00);
    let pong = client.read_pong().expect("pong");
    assert_eq!(pong.payload_bytes, PING_LONG.to_be_bytes());
}

#[test]
fn status_exchange_survives_byte_at_a_time_fragmentation() {
    let server = ServerProcess::spawn("fragmented", &ServerSpec::default());
    let mut client = StatusClient::connect(server.addr()).expect("connect");

    let mut wire = handshake_wire(PROTOCOL_763, "localhost", NEXT_STATE_STATUS);
    wire.extend_from_slice(&codec::frame(&codec::varint(STATUS_REQUEST)));

    // One byte per write, including across the length prefix: the server must
    // wait for the rest of the frame instead of guessing.
    for byte in &wire {
        client.write_raw(&[*byte]).expect("single byte");
        std::thread::sleep(Duration::from_millis(1));
    }
    let response = client.read_status_response().expect("status response");
    assert!(
        Value::parse(&response.json).is_ok(),
        "fragmented exchange still returns valid JSON"
    );

    client.ping(PING_LONG).expect("ping");
    assert_eq!(
        client.read_pong().expect("pong").payload_bytes,
        PING_LONG.to_be_bytes()
    );
}

#[test]
fn client_may_hang_up_after_the_status_response() {
    let mut server = ServerProcess::spawn("hangup", &ServerSpec::default());
    let mut client = open_status(server.addr(), "localhost");
    let response = client.read_status_response().expect("status response");
    assert!(response.json_bytes > 0);
    drop(client);

    // The server treats it as a finished query, not an error, and stays up.
    server.wait_for_line("closed after the response", Duration::from_secs(5));
    assert!(
        health_check(server.addr()).is_ok(),
        "server healthy after a status-only client hung up"
    );
}

#[test]
fn handshake_next_state_login_gets_no_status_json() {
    // I0 serves handshake + status; login is a later milestone. Whatever the
    // server does with next_state = 2, it must not answer with a *status* body,
    // and it must not take the process down.
    let server = ServerProcess::spawn("next-state-login", &ServerSpec::default());
    let mut client = StatusClient::connect(server.addr()).expect("connect");
    client
        .handshake(PROTOCOL_763, "localhost", 25565, NEXT_STATE_LOGIN)
        .expect("handshake");
    let close = client.wait_closed(Duration::from_secs(8));
    if !close.trailing.is_empty() {
        let frame = codec::read_frame(&mut close.trailing.as_slice(), 3)
            .expect("an unrequested reply must still be a well-formed frame");
        let offset = codec::expect_packet(&frame.payload, 0x00).expect("id 0x00");
        let (json, _) = codec::read_string(&frame.payload[offset..], 32_767)
            .expect("the reply must be a string packet");
        let value = Value::parse(&json).expect("the reply is JSON (a login disconnect)");
        assert!(
            value.get_path("version.protocol").is_none(),
            "a login handshake must not be answered with a status body: {json}"
        );
    }
    assert!(
        health_check(server.addr()).is_ok(),
        "server healthy after a login handshake"
    );
}

#[test]
fn status_is_served_for_any_client_protocol_version() {
    // The handshake protocol field is informational for status: vanilla answers
    // so the server-list entry renders even for an old client. The advertised
    // protocol in the body is what decides compatibility, client-side.
    let server = ServerProcess::spawn("protocol-any", &ServerSpec::default());
    for protocol in [4i32, 47, 763, 9999] {
        let mut client = StatusClient::connect(server.addr()).expect("connect");
        client
            .handshake(protocol, "localhost", 25565, NEXT_STATE_STATUS)
            .expect("handshake");
        client.status_request().expect("status request");
        let response = client
            .read_status_response()
            .unwrap_or_else(|error| panic!("status after handshake protocol {protocol}: {error}"));
        let json = Value::parse(&response.json).expect("valid JSON");
        assert_eq!(
            json.get_path("version.protocol").and_then(|v| v.as_i64()),
            Some(763),
            "the response advertises the server protocol, not the client's"
        );
        client.ping(protocol as i64).expect("ping");
        assert_eq!(
            client.read_pong().expect("pong").payload,
            protocol as i64,
            "pong echoes a ping from a protocol-{protocol} handshake"
        );
    }
    assert_eq!(health_check(server.addr()).unwrap().1.payload, HEALTH_PING);
}

#[test]
fn an_unknown_next_state_is_refused_without_a_status_body() {
    let server = ServerProcess::spawn("next-state-other", &ServerSpec::default());
    let mut client = StatusClient::connect(server.addr()).expect("connect");
    client
        .handshake(PROTOCOL_763, "localhost", 25565, 3)
        .expect("handshake");
    let close = client.wait_closed(Duration::from_secs(3));
    assert!(
        close.closed,
        "next_state=3 must close the connection: {close:?}"
    );
    assert!(
        close.trailing.is_empty(),
        "no status body for an unknown next state, got {:02x?}",
        close.trailing
    );
    assert!(health_check(server.addr()).is_ok());
}
