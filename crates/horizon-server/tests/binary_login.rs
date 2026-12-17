//! I1 end to end through the **real `horizon-server` binary** (not the library):
//! login, compression handshake, keep-alive, timeout disconnect and a clean
//! SIGTERM shutdown.
//!
//! The binary is spawned with a temporary config on an ephemeral port and driven
//! with the independent protocol client from `tests/common`.

mod common;

use common::*;
use horizon_core::wire::VarInt;
use std::path::PathBuf;
use std::time::{Duration, Instant};

fn config(dir: &std::path::Path) -> PathBuf {
    write_config(dir, |rules| {
        rules.server.port = 0;
        rules.server.motd = "Horizon binary login test".to_string();
        rules.server.region_ids = vec![];
        rules.server.shutdown_drain_secs = 5;
        rules.server.compression_threshold = 256;
        // Compressed wall clock: one-second keep-alive, two-second timeout.
        rules.server.keep_alive_secs = 1;
        rules.server.keep_alive_timeout_secs = 2;
    })
}

/// Runs the login exchange through `Login Success`.
///
/// Protocol 763 has no `Login Acknowledged` (that is 1.20.2 / 764), so the client
/// is in play as soon as it reads `Login Success` and sends nothing back.
fn log_in(process: &ServerProcess) -> ProtocolClient {
    let addr = process.listen_addr();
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
    let set_compression = client.read_frame().expect("set compression");
    assert_eq!(set_compression[0], 0x03, "Set Compression id");
    client.enable_compression(256);
    let success = client.read_frame().expect("login success");
    assert_eq!(success[0], 0x02, "Login Success id");
    // I2b: the play bootstrap (Join Game, centre chunk, teleport, chunk data)
    // arrives before the first keep-alive. Check the order, do not skip it.
    for expected in [
        horizon_ui::clientbound::JOIN_GAME,
        horizon_ui::clientbound::SET_CENTER_CHUNK,
        horizon_ui::clientbound::PLAYER_POSITION,
        horizon_ui::clientbound::CHUNK_DATA,
    ] {
        let payload = client.read_frame().expect("play bootstrap packet");
        let (id, _) = VarInt::read_from(&payload).expect("packet id");
        assert_eq!(id.value(), expected, "play bootstrap order");
    }
    client
}

#[test]
fn binary_login_keep_alive_timeout_disconnect_and_clean_sigterm() {
    let dir = tempfile::tempdir().expect("tempdir");
    let path = config(dir.path());
    let mut process = ServerProcess::spawn(None, &["--config", path.to_str().expect("utf8 path")]);

    let mut client = log_in(&process);

    // The keep-alive must arrive one interval after entering play.
    let keep_alive = client.read_frame().expect("keep alive");
    assert_eq!(keep_alive.len(), 9, "id + one long");
    let (id, offset) = VarInt::read_from(&keep_alive).expect("keep-alive id");
    assert_eq!(
        id.value(),
        horizon_ui::clientbound::KEEP_ALIVE,
        "keep-alive id must be the UI table's play keep-alive"
    );
    assert_eq!(offset, 1, "a single-byte VarInt id");
    assert_eq!(
        keep_alive[1..],
        1i64.to_be_bytes(),
        "first keep-alive id is 1"
    );

    // Stay silent: the server must give up after the timeout and say why.
    let started = Instant::now();
    let disconnect = client
        .read_frame_or_eof()
        .expect("read disconnect")
        .expect("server must send a disconnect, not just close");
    assert!(
        started.elapsed() < Duration::from_secs(8),
        "timeout disconnect took {:?}; configured timeout is 2s",
        started.elapsed()
    );
    let (disconnect_id, reason) = decode_disconnect(&disconnect);
    assert_eq!(
        disconnect_id,
        horizon_ui::clientbound::DISCONNECT,
        "play disconnect id must be the UI table's play disconnect"
    );
    assert!(
        reason.contains("Timed out"),
        "reason must explain the timeout: {reason}"
    );
    assert!(
        client.closed(),
        "the connection closes after the disconnect"
    );

    // Evidence from the binary's own log, not just from the socket.
    let login_line = process.wait_for_line("login ok", Duration::from_secs(5));
    assert!(login_line.contains("name=Steve"), "{login_line}");
    process.wait_for_line("keep-alive timeout", Duration::from_secs(5));

    assert!(process.signal("TERM"), "SIGTERM delivered");
    let status = process.wait_exit(Duration::from_secs(15));
    assert_eq!(status.code(), Some(0), "clean shutdown exits 0");
}

#[test]
fn binary_refuses_an_unsupported_protocol_and_keeps_serving() {
    let dir = tempfile::tempdir().expect("tempdir");
    let path = config(dir.path());
    let mut process = ServerProcess::spawn(None, &["--config", path.to_str().expect("utf8 path")]);
    let addr = process.listen_addr();

    // Handshake with protocol 762: not 1.20.1.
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
    assert!(
        reason.contains("763"),
        "reason names the server version: {reason}"
    );
    assert!(
        reason.contains("762"),
        "reason names the client version: {reason}"
    );
    assert!(client.closed(), "the connection closes after the refusal");

    // The server is still healthy: an I0 status golden replay answers.
    let mut status = StatusClient::connect(addr).expect("connect");
    status
        .send_raw(&fixture_hex("handshake_status"))
        .expect("handshake");
    status
        .send_raw(&fixture_hex("status_request"))
        .expect("request");
    let (_, response) = status.read_frame().expect("status response");
    assert_eq!(response[0], 0x00, "status response id");
    assert!(decode_status_response(&response).is_ok());

    assert!(process.signal("TERM"));
    assert_eq!(process.wait_exit(Duration::from_secs(15)).code(), Some(0));
}

/// A client that closes its socket mid-play must be noticed **immediately**:
/// EOF is an event, the keep-alive timer is only a fallback.
///
/// This test is why the login line is written when `Login Success` goes out
/// rather than at session end. With one `login ok … ended=…` line, waiting for
/// `login ok` would burn the 2 s keep-alive timeout first and then report
/// `ended=keep-alive timeout` — the test would be measuring the timer, not the
/// close. Splitting the lines makes the assertion strict: the close must be seen
/// in well under the 2 s timeout, and the timeout must never appear at all.
#[test]
fn binary_closes_cleanly_when_the_play_client_hangs_up() {
    let dir = tempfile::tempdir().expect("tempdir");
    let path = config(dir.path());
    let mut process = ServerProcess::spawn(None, &["--config", path.to_str().expect("utf8 path")]);

    let client = log_in(&process);
    // Config is 1 s keep-alive / 2 s timeout; the login line lands before both.
    process.wait_for_line("login ok", Duration::from_secs(5));
    let dropped = Instant::now();
    drop(client);

    // No timeout disconnect, no panic: the play loop ends on EOF. The bound is
    // the point — 1 s is half the keep-alive timeout, so only an EOF-driven end
    // can satisfy it.
    let end_line = process.wait_for_line("session end", Duration::from_secs(5));
    let noticed = dropped.elapsed();
    assert!(
        end_line.contains("name=Steve"),
        "the end line names the player: {end_line}"
    );
    assert!(
        end_line.contains("ended=client closed"),
        "the server must notice EOF, not report a timer: {end_line}"
    );
    assert!(
        noticed < Duration::from_secs(1),
        "EOF noticed after {noticed:?}; the keep-alive timeout is 2s, so this bound \
         only holds if the close woke the loop: {end_line}"
    );
    assert!(
        !process.stdout_text().contains("ended=keep-alive timeout"),
        "the timeout fired on a client that closed first:\n{}",
        process.stdout_text()
    );

    assert!(process.signal("TERM"));
    let status = process.wait_exit(Duration::from_secs(15));
    assert_eq!(status.code(), Some(0));
    assert!(
        !process.stderr_text().contains("panicked"),
        "no panic on a clean client close: {}",
        process.stderr_text()
    );
}
