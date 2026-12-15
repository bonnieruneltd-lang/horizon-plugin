//! Replays the **I0 golden byte traces** unchanged (I1 acceptance: "replays of
//! the I0 golden byte traces (I1 does not recreate them)").
//!
//! The fixtures are read from `tests/fixtures/*.hex` exactly as I0 committed
//! them; nothing here regenerates or rewrites them. The assertions are on the
//! bytes the server puts on the wire, so a state-machine change that perturbs
//! status (or the compression threshold leaking into status) fails here.

mod common;

use common::*;
use std::net::SocketAddr;
use std::time::Duration;

/// One full status conversation, byte for byte from the I0 fixtures.
fn replay(addr: SocketAddr) -> (Vec<u8>, Vec<u8>) {
    let mut client = StatusClient::connect(addr).expect("connect");
    client
        .send_raw(&fixture_hex("handshake_status"))
        .expect("handshake");
    client
        .send_raw(&fixture_hex("status_request"))
        .expect("status request");
    let (_, response) = client.read_frame().expect("status response");
    client.send_raw(&fixture_hex("status_ping")).expect("ping");
    let (prefix, payload) = client.read_frame().expect("pong");
    let mut pong = prefix;
    pong.extend_from_slice(&payload);
    assert!(client.closed(), "the server closes after the pong");
    (response, pong)
}

fn config(dir: &std::path::Path) -> horizon_server::ServerConfig {
    load_config(dir, |rules| {
        rules.server.port = 0;
        rules.server.motd = "Horizon status test".to_string();
        rules.server.max_players = 7;
        rules.server.region_ids = vec![0, 1];
        rules.server.shutdown_drain_secs = 10;
        // I1 defaults, explicitly: status must not be affected by compression.
        rules.server.compression_threshold = 256;
        rules.server.keep_alive_secs = 15;
        rules.server.keep_alive_timeout_secs = 30;
    })
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn i0_status_goldens_replay_unchanged() {
    let dir = tempfile::tempdir().expect("tempdir");
    let server = InProcessServer::start(config(dir.path())).await;
    let addr = server.addr();
    let (response, pong) = tokio::task::spawn_blocking(move || replay(addr))
        .await
        .expect("replay");
    server.shutdown().await.expect("shutdown");

    assert_bytes_eq(
        &response,
        &fixture_hex("status_response"),
        "status response no longer matches the I0 golden",
    );
    assert_bytes_eq(
        &pong,
        &fixture_hex("status_pong"),
        "pong no longer matches the I0 golden",
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn i0_status_goldens_replay_unchanged_after_a_login_attempt() {
    let dir = tempfile::tempdir().expect("tempdir");
    let server = InProcessServer::start(config(dir.path())).await;
    let addr = server.addr();

    // A login attempt on the same server first: handshake(next=login) plus a
    // valid Login Start, then hang up. Whatever I1 answers, it must not disturb
    // the status path or leave a task behind.
    tokio::task::spawn_blocking(move || {
        let mut login = StatusClient::connect(addr).expect("connect");
        login
            .send_raw(&fixture_hex("handshake_login"))
            .expect("login handshake");
        login
            .send_raw(&fixture_hex("login_start_steve"))
            .expect("login start");
        std::thread::sleep(Duration::from_millis(50));
    })
    .await
    .expect("login task");

    let addr = server.addr();
    let (response, pong) = tokio::task::spawn_blocking(move || replay(addr))
        .await
        .expect("replay");
    let report = server.shutdown().await.expect("shutdown");

    assert_bytes_eq(
        &response,
        &fixture_hex("status_response"),
        "status response drifted after a login attempt",
    );
    assert_bytes_eq(
        &pong,
        &fixture_hex("status_pong"),
        "pong drifted after a login attempt",
    );
    assert_eq!(report.connections_aborted, 0, "no connection task leaked");
}

#[test]
fn the_i0_goldens_are_still_the_committed_bytes() {
    // A cheap guard against someone "fixing" the goldens instead of the code:
    // the ping fixture echoes the documented long, and the response fixture is
    // the JSON fixture with the documented `id || VarInt(len)` prefix.
    let ping = fixture_hex("status_ping");
    assert_eq!(
        ping,
        [0x09, 0x01, 0x01, 0x02, 0x03, 0x04, 0x05, 0x06, 0x07, 0x08]
    );
    let pong = fixture_hex("status_pong");
    assert_eq!(
        pong,
        [0x09, 0x01, 0x01, 0x02, 0x03, 0x04, 0x05, 0x06, 0x07, 0x08]
    );

    let json = fixture_text("status_response.json");
    let mut expected = vec![0x00];
    horizon_core::wire::VarInt::new(json.len() as i32).write_to(&mut expected);
    expected.extend_from_slice(json.as_bytes());
    assert_bytes_eq(
        &fixture_hex("status_response"),
        &expected,
        "status_response.hex is not id + VarInt(len) + status_response.json",
    );
}
