//! Hostile length prefixes and malformed packets, one table, one real server.
//!
//! Every case is a fresh connection to the same `horizon-server` process. The
//! assertions are deliberately about *observable protocol facts*:
//!
//! - the connection is closed (EOF or reset) within a deadline;
//! - a hostile prefix that announces a big body is refused **without** the
//!   server waiting for that body (the deadline is shorter than the 5 s idle
//!   timeout, and the body is never sent);
//! - no clientbound bytes arrive when the server owes none;
//! - after every case the process is alive and still answers a full status ping.

use horizon_probe::client::{health_check, StatusClient, NEXT_STATE_STATUS, PROTOCOL_763};
use horizon_probe::codec;
use horizon_probe::harness::{ServerProcess, ServerSpec};
use std::net::SocketAddr;
use std::time::Duration;

/// What is sent before the abusive bytes.
#[derive(Clone, Copy)]
enum Setup {
    /// Nothing: the abuse is the first thing on the socket (`handshaking`).
    Raw,
    /// A valid handshake asking for `status`, no status request yet.
    Handshake,
    /// Handshake, status request, and the status response read to completion.
    HandshakeStatus,
}

struct Case {
    name: &'static str,
    setup: Setup,
    wire: Vec<u8>,
    /// The connection must be closed by then.
    max_close: Duration,
    /// It must not be closed before that (an idle-timeout case proves the
    /// server waited for a declared body instead of rejecting the prefix).
    min_close: Duration,
}

fn handshake_payload(host_over_255: bool) -> Vec<u8> {
    let mut payload = codec::varint(0x00);
    payload.extend_from_slice(&codec::varint(PROTOCOL_763));
    if host_over_255 {
        // `String (255)` cap: claim 300 bytes and provide them.
        codec::write_string(&mut payload, &"h".repeat(300), 4096).expect("host");
    } else {
        codec::write_string(&mut payload, "localhost", 255).expect("host");
    }
    payload.extend_from_slice(&25565u16.to_be_bytes());
    payload.extend_from_slice(&codec::varint(NEXT_STATE_STATUS));
    payload
}

fn case(
    name: &'static str,
    setup: Setup,
    wire: Vec<u8>,
    max_close: Duration,
    min_close: Duration,
) -> Case {
    Case {
        name,
        setup,
        wire,
        max_close,
        min_close,
    }
}

fn fast() -> Duration {
    Duration::from_secs(2)
}

fn never() -> Duration {
    Duration::ZERO
}

fn run(addr: SocketAddr, case: &Case) {
    let mut client = StatusClient::connect(addr)
        .unwrap_or_else(|error| panic!("{}: connect: {error}", case.name));
    match case.setup {
        Setup::Raw => {}
        Setup::Handshake => client
            .handshake(PROTOCOL_763, "localhost", 25565, NEXT_STATE_STATUS)
            .unwrap_or_else(|error| panic!("{}: handshake: {error}", case.name)),
        Setup::HandshakeStatus => {
            client
                .handshake(PROTOCOL_763, "localhost", 25565, NEXT_STATE_STATUS)
                .unwrap_or_else(|error| panic!("{}: handshake: {error}", case.name));
            client
                .status_request()
                .unwrap_or_else(|error| panic!("{}: status request: {error}", case.name));
            client.read_status_response().unwrap_or_else(|error| {
                panic!("{}: the legal status response: {error}", case.name)
            });
        }
    }
    client
        .write_raw(&case.wire)
        .unwrap_or_else(|error| panic!("{}: write abuse bytes: {error}", case.name));

    let close = client.wait_closed(case.max_close);
    assert!(
        close.closed,
        "{}: connection still open after {:?} (last_error {:?}, {} bytes received)",
        case.name,
        case.max_close,
        close.last_error,
        close.trailing.len()
    );
    assert!(
        close.closed_after >= case.min_close,
        "{}: closed after {:?}, expected the server to wait for the declared body first (>= {:?})",
        case.name,
        close.closed_after,
        case.min_close
    );
    assert!(
        close.trailing.is_empty(),
        "{}: server sent an unrequested reply: {:02x?}",
        case.name,
        close.trailing
    );
}

/// The hostile cases, in wire order.
fn cases() -> Vec<Case> {
    vec![
        // --- frame length prefix ------------------------------------------
        case(
            "overlong_varint_prefix_5_bytes",
            Setup::Raw,
            vec![0x80, 0x80, 0x80, 0x80, 0x01],
            fast(),
            never(),
        ),
        case(
            "overlong_varint_prefix_4_bytes",
            Setup::Raw,
            vec![0x80, 0x80, 0x80, 0x01],
            fast(),
            never(),
        ),
        case(
            "prefix_third_continuation_byte",
            Setup::Raw,
            vec![0x80, 0x80, 0x80],
            fast(),
            never(),
        ),
        // The two over-cap handshake prefixes are in their own test below,
        // because they currently reproduce PROBE-0001 and would keep the gate
        // red for a defect that belongs to the I1 handshake stage, not to the
        // I0 status path this table pins.
        case(
            "declared_length_4096_without_body",
            Setup::Raw,
            codec::varint(4_096),
            Duration::from_secs(8),
            Duration::from_secs(4),
        ),
        case(
            "declared_length_negative",
            Setup::Raw,
            vec![0xff, 0xff, 0xff, 0xff, 0x0f],
            fast(),
            never(),
        ),
        // --- zero length and truncation ------------------------------------
        case(
            "zero_length_frame_then_extra_bytes",
            Setup::Raw,
            vec![0x00, 0x00],
            fast(),
            never(),
        ),
        case(
            "truncated_frame_mid_payload",
            Setup::Raw,
            vec![0x05, 0x00, 0x01],
            Duration::from_secs(8),
            Duration::from_secs(4),
        ),
        // --- handshake content ---------------------------------------------
        case(
            "handshake_truncated_host",
            Setup::Raw,
            codec::frame(&[0x00, 0xfb, 0x05, 0x32, b'a', b'b', b'c']),
            fast(),
            never(),
        ),
        case(
            "handshake_host_over_255_bytes",
            Setup::Raw,
            codec::frame(&handshake_payload(true)),
            fast(),
            never(),
        ),
        case(
            "handshake_negative_host_length",
            Setup::Raw,
            codec::frame(&{
                let mut payload = codec::varint(0x00);
                payload.extend_from_slice(&codec::varint(PROTOCOL_763));
                payload.extend_from_slice(&[0xff, 0xff, 0xff, 0xff, 0x0f]);
                payload.extend_from_slice(&25565u16.to_be_bytes());
                payload.extend_from_slice(&codec::varint(NEXT_STATE_STATUS));
                payload
            }),
            fast(),
            never(),
        ),
        case(
            "handshake_invalid_utf8_host",
            Setup::Raw,
            codec::frame(&{
                let mut payload = codec::varint(0x00);
                payload.extend_from_slice(&codec::varint(PROTOCOL_763));
                payload.extend_from_slice(&[0x02, 0xff, 0xfe]);
                payload.extend_from_slice(&25565u16.to_be_bytes());
                payload.extend_from_slice(&codec::varint(NEXT_STATE_STATUS));
                payload
            }),
            fast(),
            never(),
        ),
        case(
            "handshake_with_trailing_byte",
            Setup::Raw,
            codec::frame(&{
                let mut payload = handshake_payload(false);
                payload.push(0x00);
                payload
            }),
            fast(),
            never(),
        ),
        case(
            "handshake_with_unknown_packet_id",
            Setup::Raw,
            codec::frame(&{
                let mut payload = codec::varint(0x07);
                payload.extend_from_slice(&codec::varint(PROTOCOL_763));
                codec::write_string(&mut payload, "localhost", 255).expect("host");
                payload.extend_from_slice(&25565u16.to_be_bytes());
                payload.extend_from_slice(&codec::varint(NEXT_STATE_STATUS));
                payload
            }),
            fast(),
            never(),
        ),
        // --- status state ---------------------------------------------------
        case(
            "status_request_with_trailing_bytes",
            Setup::Handshake,
            codec::frame(&[0x00, 0x41]),
            fast(),
            never(),
        ),
        case(
            "status_unknown_packet_id",
            Setup::Handshake,
            codec::frame(&codec::varint(0x7f)),
            fast(),
            never(),
        ),
        case(
            "ping_without_a_status_request",
            Setup::Handshake,
            codec::frame(&{
                let mut payload = codec::varint(0x01);
                payload.extend_from_slice(&0x0102_0304_0506_0708i64.to_be_bytes());
                payload
            }),
            fast(),
            never(),
        ),
        case(
            "status_request_twice",
            Setup::HandshakeStatus,
            codec::frame(&codec::varint(0x00)),
            fast(),
            never(),
        ),
        case(
            "ping_with_seven_byte_long",
            Setup::HandshakeStatus,
            codec::frame(&{
                let mut payload = codec::varint(0x01);
                payload.extend_from_slice(&[1, 2, 3, 4, 5, 6, 7]);
                payload
            }),
            fast(),
            never(),
        ),
        case(
            "ping_with_nine_byte_long",
            Setup::HandshakeStatus,
            codec::frame(&{
                let mut payload = codec::varint(0x01);
                payload.extend_from_slice(&[0u8; 9]);
                payload
            }),
            fast(),
            never(),
        ),
        case(
            "garbage_frame_after_handshake",
            Setup::Handshake,
            codec::frame(&[0xde, 0xad, 0xbe, 0xef, 0x00, 0x11, 0x22, 0x33, 0x44, 0x55]),
            fast(),
            never(),
        ),
    ]
}

#[test]
fn every_malformed_case_is_refused_and_the_server_stays_up() {
    let mut server = ServerProcess::spawn("malformed", &ServerSpec::default());
    let table = cases();
    assert!(table.len() >= 20, "the table must keep its coverage");
    for (index, case) in table.iter().enumerate() {
        run(server.addr(), case);
        assert!(
            server.is_running(),
            "server exited during case {index} ({})\nstderr:\n{}",
            case.name,
            server.stderr_text()
        );
        if index % 5 == 4 {
            health_check(server.addr()).unwrap_or_else(|error| {
                panic!("health check after case {index} ({}): {error}", case.name)
            });
        }
    }
    health_check(server.addr()).expect("healthy after the whole table");
    let stderr = server.stderr_text();
    assert!(
        !stderr.contains("panicked"),
        "no panic may reach the log:\n{stderr}"
    );
}

/// PROBE-0001 (S3, hardening): the `handshaking` stage must read its frame with a
/// handshake-sized cap, not the global 2 MiB one. A three-byte prefix (`ff ff 7f`)
/// otherwise makes the server reserve the whole announced body and wait for it
/// instead of refusing the frame, the way the `status` state does at 4096 bytes.
///
/// Fixed in I1 by reading the handshake with
/// `horizon_server::net::handshake::MAX_HANDSHAKE_FRAME` (4096) and rejecting a
/// declared length against it before `read_exact`; the body is never awaited, so
/// the close is prompt rather than at the 5 s handshake idle timeout.
///
/// Original measurement on the pre-fix tree (2026-12-15, `target/debug/horizon-server`,
/// protocol 763): 200 connections each sending only `ff ff 7f` grew VmSize by
/// ~401 MiB (200 x 2 MiB) and every one stayed open for the full 5 s handshake
/// idle timeout before the server closed it. RSS barely moved because the zeroed
/// buffer is lazily faulted; address space and connection time are the cost, and
/// a peer that does send the body makes RSS follow. `max_connections = 4096`
/// (the configured maximum) made that ~8 GiB of address space.
///
/// Reproduce: `cargo test -p horizon-probe --test malformed_frames probe_0001`
#[test]
fn probe_0001_oversized_handshake_length_is_refused_before_the_body() {
    let server = ServerProcess::spawn("probe-0001", &ServerSpec::default());
    for (name, wire) in [
        ("declared_length_2097151", vec![0xff, 0xff, 0x7f]),
        ("declared_length_4097", codec::varint(4_097)),
    ] {
        let mut client = StatusClient::connect(server.addr()).expect("connect");
        client
            .write_raw(&wire)
            .expect("write the length prefix only");
        let close = client.wait_closed(Duration::from_secs(2));
        assert!(
            close.closed,
            "PROBE-0001 {name}: a handshake frame announcing a body that is never \
             sent must be refused promptly, not held for the 5 s idle timeout \
             (prefix {:02x?}, still open after {:?})",
            wire, close.closed_after
        );
    }
    health_check(server.addr()).expect("server healthy after the over-cap prefixes");
}
