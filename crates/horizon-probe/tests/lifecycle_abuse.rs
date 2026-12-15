//! Shutdown after abuse: the process must still exit 0 on `SIGTERM`, log no
//! panic, release the port, and drain (or abort) the connections it holds.
//!
//! Every case first abuses the server the way the other suites do, then sends a
//! real `SIGTERM` (`kill -TERM`, as an operator would) and checks the exit code,
//! the shutdown summary and the socket.

use horizon_probe::client::{health_check, StatusClient, NEXT_STATE_STATUS, PROTOCOL_763};
use horizon_probe::codec;
use horizon_probe::harness::{ServerProcess, ServerSpec};
use std::net::SocketAddr;
use std::time::Duration;

/// One malformed connection, cycling through the interesting families.
fn abuse(addr: SocketAddr, kind: usize) {
    let mut client = StatusClient::connect(addr).expect("connect for abuse");
    let wire: Vec<u8> = match kind % 6 {
        // Overlong VarInt prefix.
        0 => vec![0x80, 0x80, 0x80, 0x80, 0x01],
        // Announced length with no body.
        1 => vec![0xff, 0xff, 0x7f],
        // Zero-length frame followed by another byte.
        2 => vec![0x00, 0x00],
        // Truncated handshake frame.
        3 => vec![0x08, 0x00, 0xfb, 0x05, 0x05, b'a'],
        // A valid handshake then random bytes in the status state.
        4 => {
            let mut wire = codec::frame(&{
                let mut payload = codec::varint(0x00);
                payload.extend_from_slice(&codec::varint(PROTOCOL_763));
                codec::write_string(&mut payload, "localhost", 255).expect("host");
                payload.extend_from_slice(&25565u16.to_be_bytes());
                payload.extend_from_slice(&codec::varint(NEXT_STATE_STATUS));
                payload
            });
            wire.extend_from_slice(&[0x02, 0xde, 0xad]);
            wire
        }
        // A handshake that asks for a state that does not exist.
        _ => codec::frame(&{
            let mut payload = codec::varint(0x00);
            payload.extend_from_slice(&codec::varint(PROTOCOL_763));
            codec::write_string(&mut payload, "localhost", 255).expect("host");
            payload.extend_from_slice(&25565u16.to_be_bytes());
            payload.extend_from_slice(&codec::varint(9));
            payload
        }),
    };
    let _ = client.write_raw(&wire);
    let _ = client.wait_closed(Duration::from_millis(300));
}

/// Reads `key=123` out of a log line.
fn field(line: &str, key: &str) -> Option<u64> {
    line.split_whitespace()
        .find_map(|token| token.strip_prefix(key)?.strip_prefix('='))
        .and_then(|value| value.parse().ok())
}

fn assert_no_panic(server: &ServerProcess) {
    let logs = format!(
        "{}\n{}",
        server.stdout_lines().join("\n"),
        server.stderr_text()
    );
    assert!(
        !logs.contains("panicked") && !logs.contains("RUST_BACKTRACE"),
        "a panic reached the log:\n{logs}"
    );
}

#[test]
fn sigterm_after_abuse_exits_zero_and_releases_the_port() {
    let mut server = ServerProcess::spawn(
        "sigterm-abuse",
        &ServerSpec {
            shutdown_drain_secs: 1,
            ..ServerSpec::default()
        },
    );
    let addr = server.addr();

    for kind in 0..12 {
        abuse(addr, kind);
    }
    assert!(
        server.is_running(),
        "server alive after 12 malformed connections"
    );
    // Still fully functional before the signal: abuse must not have wedged it.
    health_check(addr).expect("healthy after abuse, before the signal");

    assert!(server.signal("TERM"), "kill -TERM must reach the server");
    let status = server
        .wait_exit(Duration::from_secs(15))
        .expect("SIGTERM must end the process within the drain window");
    assert_eq!(status.code(), Some(0), "clean shutdown exits 0");

    let stdout = server.stdout_lines().join("\n");
    assert!(
        stdout.contains("shutdown complete"),
        "the shutdown summary must be logged:\n{stdout}"
    );
    assert!(
        stdout.contains("save hook: no-op"),
        "the save hook runs exactly once on the way out:\n{stdout}"
    );
    assert_no_panic(&server);

    // The listening socket is gone: the same address can be bound again.
    let listener = std::net::TcpListener::bind(addr)
        .unwrap_or_else(|error| panic!("port {addr} was not released: {error}"));
    drop(listener);
}

#[test]
fn sigterm_with_idle_connections_drains_them_and_accounts_for_every_one() {
    let mut server = ServerProcess::spawn(
        "sigterm-idle",
        &ServerSpec {
            shutdown_drain_secs: 1,
            ..ServerSpec::default()
        },
    );
    let addr = server.addr();

    let mut idle = Vec::new();
    for _ in 0..4 {
        idle.push(StatusClient::connect(addr).expect("idle connection"));
    }
    // Let the accept loop take all four before the signal.
    std::thread::sleep(Duration::from_millis(300));

    assert!(server.signal("TERM"));
    let status = server
        .wait_exit(Duration::from_secs(15))
        .expect("a 1 s drain must finish the process");
    assert_eq!(status.code(), Some(0));

    let summary = server
        .stdout_lines()
        .into_iter()
        .find(|line| line.contains("shutdown complete"))
        .expect("shutdown summary line");
    let accepted = field(&summary, "accepted").expect("accepted count");
    let drained = field(&summary, "drained").expect("drained count");
    let aborted = field(&summary, "aborted").expect("aborted count");
    assert_eq!(
        accepted, 4,
        "every idle connection is accounted for: {summary}"
    );
    assert_eq!(
        drained + aborted,
        4,
        "each accepted connection is either drained or aborted: {summary}"
    );
    assert_eq!(field(&summary, "save_hook_runs"), Some(1), "{summary}");
    assert_no_panic(&server);
    drop(idle);
}

#[test]
fn sigterm_with_an_open_connection_is_prompt_and_exits_zero() {
    // A shutdown must never hang on a connection that is still open. On this
    // tree the connection task watches the shutdown broadcast, so the drain
    // finishes immediately; the contract under test is the bound, not the
    // mechanism.
    let mut server = ServerProcess::spawn(
        "sigterm-open-conn",
        &ServerSpec {
            shutdown_drain_secs: 10,
            ..ServerSpec::default()
        },
    );
    let addr = server.addr();
    let _idle = StatusClient::connect(addr).expect("idle connection");
    std::thread::sleep(Duration::from_millis(300));

    let signalled = std::time::Instant::now();
    assert!(server.signal("TERM"));
    let status = server
        .wait_exit(Duration::from_secs(15))
        .expect("the process must exit once the drain ends");
    assert_eq!(status.code(), Some(0), "clean shutdown exits 0");
    assert!(
        signalled.elapsed() < Duration::from_secs(12),
        "exit took {:?}, longer than the 10 s drain window plus margin",
        signalled.elapsed()
    );
    let summary = server
        .stdout_lines()
        .into_iter()
        .find(|line| line.contains("shutdown complete"))
        .expect("shutdown summary line");
    assert_eq!(field(&summary, "accepted"), Some(1), "{summary}");
    assert_no_panic(&server);
}

#[test]
fn a_second_sigterm_never_leaves_the_process_running_or_panicking() {
    // Exit code 2 is documented for a second signal during the drain. Whether
    // the drain is still open when the second signal lands depends on how
    // quickly the connection tasks observe the shutdown, so this test pins the
    // *invariant* instead of the race: the process exits within the window,
    // with one of the two documented codes, and logs the matching line.
    let mut server = ServerProcess::spawn(
        "sigterm-twice",
        &ServerSpec {
            shutdown_drain_secs: 10,
            ..ServerSpec::default()
        },
    );
    let addr = server.addr();
    let _idle = StatusClient::connect(addr).expect("idle connection");
    std::thread::sleep(Duration::from_millis(300));

    assert!(server.signal("TERM"));
    server.wait_for_line("stopping accepts", Duration::from_secs(5));
    // A second signal is only meaningful while the drain is running; send it
    // only if the process is still there.
    let second_sent = server.is_running() && server.signal("TERM");

    let status = server
        .wait_exit(Duration::from_secs(15))
        .expect("the process must exit within the drain window");
    let code = status.code();
    let logs = format!(
        "{}
{}",
        server.stdout_lines().join(
            "
"
        ),
        server.stderr_text()
    );
    match code {
        Some(0) => assert!(
            logs.contains("shutdown complete"),
            "exit 0 must come with the shutdown summary:
{logs}"
        ),
        Some(2) => assert!(
            second_sent && logs.contains("forcing immediate exit"),
            "exit 2 must come from a second signal and say so:
{logs}"
        ),
        other => panic!(
            "undocumented exit code {other:?} (second signal sent: {second_sent})
{logs}"
        ),
    }
    assert_no_panic(&server);
    let _ = std::net::TcpListener::bind(addr).expect("port released");
}
