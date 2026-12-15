//! Concurrency: 100 simultaneous clients, the configured connection limit, and
//! the idle timeout.
//!
//! Three separate claims, each with its own oracle:
//!
//! 1. 100 concurrent exchanges all succeed and every pong echoes *its own*
//!    `long` — a shared or interleaved response buffer would show up as
//!    cross-talk, which no single-client test can detect.
//! 2. `max_connections` is honoured: connections above it are refused (closed,
//!    not served, not left hanging), the refusal is logged, and releasing the
//!    permits restores service — which is also the permit-leak check.
//! 3. A silent connection and a half-read prefix are both closed at the idle
//!    timeout, and the permits they held come back.

use horizon_probe::client::{health_check, StatusClient, NEXT_STATE_STATUS, PROTOCOL_763};
use horizon_probe::harness::{ServerProcess, ServerSpec};
use horizon_probe::json::Value;
use std::net::SocketAddr;
use std::time::{Duration, Instant};

/// Opens a status conversation and returns the status body length.
fn status_json_bytes(addr: SocketAddr, label: usize) -> Result<usize, String> {
    let mut client =
        StatusClient::connect(addr).map_err(|error| format!("client {label}: {error}"))?;
    let (response, _pong) = client
        .exchange("localhost", 0x0100_0000_0000_0000i64 ^ label as i64)
        .map_err(|error| format!("client {label}: {error}"))?;
    Ok(response.json_bytes)
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn one_hundred_concurrent_status_pings_all_echo_their_own_long() {
    let mut server = ServerProcess::spawn(
        "burst-100",
        &ServerSpec {
            max_connections: 128,
            ..ServerSpec::default()
        },
    );
    let addr = server.addr();

    let mut tasks = tokio::task::JoinSet::new();
    for index in 0..100i64 {
        tasks.spawn_blocking(move || {
            let long = 0x0100_0000_0000_0000i64 ^ index;
            let mut client = StatusClient::connect(addr)
                .map_err(|error| format!("client {index}: {error}"))?;
            let (response, pong) = client
                .exchange("localhost", long)
                .map_err(|error| format!("client {index}: {error}"))?;
            if pong.payload != long {
                return Err(format!(
                    "client {index}: pong echoed {:#x}, expected {long:#x} (concurrent responses crossed)",
                    pong.payload
                ));
            }
            let json = Value::parse(&response.json)
                .map_err(|error| format!("client {index}: invalid JSON: {error}"))?;
            let protocol = json
                .get_path("version.protocol")
                .and_then(|value| value.as_i64());
            if protocol != Some(763) {
                return Err(format!(
                    "client {index}: advertised protocol {protocol:?}, expected 763"
                ));
            }
            Ok::<i64, String>(long)
        });
    }

    let mut completed = 0usize;
    while let Some(joined) = tasks.join_next().await {
        match joined {
            Ok(Ok(_long)) => completed += 1,
            Ok(Err(message)) => panic!("{message}"),
            Err(error) => panic!("a burst task failed: {error}"),
        }
    }
    assert_eq!(completed, 100, "all 100 concurrent exchanges must complete");

    assert!(
        server.is_running(),
        "server survived a 100-connection burst"
    );
    health_check(addr).expect("a normal client is still served after the burst");
}

#[test]
fn a_burst_over_max_connections_is_refused_and_the_server_recovers() {
    // max_connections is 8: eight silent connections hold every permit.
    let mut server = ServerProcess::spawn(
        "burst-over-limit",
        &ServerSpec {
            max_connections: 8,
            shutdown_drain_secs: 1,
            ..ServerSpec::default()
        },
    );
    let addr = server.addr();

    let mut holders = Vec::new();
    for _ in 0..8 {
        holders.push(StatusClient::connect(addr).expect("connect within the limit"));
    }
    // Give the accept loop time to take all eight: the permit is taken in the
    // accept arm, before any byte is read.
    std::thread::sleep(Duration::from_millis(300));

    let mut refused = 0usize;
    for attempt in 0..32 {
        let mut client = StatusClient::connect(addr)
            .unwrap_or_else(|error| panic!("attempt {attempt}: connect: {error}"));
        let _ = client.handshake(PROTOCOL_763, "localhost", 25565, NEXT_STATE_STATUS);
        let close = client.wait_closed(Duration::from_secs(2));
        assert!(
            close.closed,
            "attempt {attempt}: a connection over max_connections=8 must be refused promptly, \
             still open after {:?}",
            close.closed_after
        );
        assert!(
            close.trailing.is_empty(),
            "attempt {attempt}: over-limit connection was served anyway: {:02x?}",
            close.trailing
        );
        refused += 1;
    }
    assert_eq!(refused, 32, "every over-limit connection is accounted for");
    server.wait_for_stderr_line("refused: max_connections=8 reached", Duration::from_secs(5));

    // Releasing the holders must release the permits: this is the leak check.
    drop(holders);
    let deadline = Instant::now() + Duration::from_secs(5);
    let mut recovered = false;
    while Instant::now() < deadline {
        if health_check(addr).is_ok() {
            recovered = true;
            break;
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    assert!(
        recovered,
        "permits were not released after the holders closed: the server stopped serving"
    );
    assert!(server.is_running(), "server survived the over-limit burst");
}

#[test]
fn idle_connections_are_closed_at_the_idle_timeout_and_do_not_leak() {
    // Four permits, and both flavours of "client stopped talking": nothing at
    // all, and a length prefix cut in the middle of a VarInt.
    let mut server = ServerProcess::spawn(
        "idle-timeout",
        &ServerSpec {
            max_connections: 4,
            ..ServerSpec::default()
        },
    );
    let addr = server.addr();

    let silent = std::thread::spawn(move || {
        let mut client = StatusClient::connect(addr).expect("connect");
        client.wait_closed(Duration::from_secs(9))
    });
    let half_prefix = std::thread::spawn(move || {
        let mut client = StatusClient::connect(addr).expect("connect");
        // One byte of a length prefix, continuation bit set: the server must
        // wait for more, then give up on the idle timeout.
        client.write_raw(&[0x80]).expect("partial prefix");
        client.wait_closed(Duration::from_secs(9))
    });

    for (label, handle) in [("silent", silent), ("half_prefix", half_prefix)] {
        let close = handle.join().expect("idle thread did not panic");
        assert!(
            close.closed,
            "{label}: connection still open after 9 s, the idle timeout is 5 s"
        );
        assert!(
            close.closed_after >= Duration::from_secs(4),
            "{label}: closed after {:?}, before the 5 s idle timeout",
            close.closed_after
        );
        assert!(
            close.trailing.is_empty(),
            "{label}: server sent bytes nobody asked for: {:02x?}",
            close.trailing
        );
    }

    // Both permits must be back: four fresh exchanges have to succeed.
    for label in 0..4 {
        status_json_bytes(addr, label)
            .unwrap_or_else(|error| panic!("after the idle timeouts: {error}"));
    }
    assert!(server.is_running(), "server survived the idle timeouts");
}
