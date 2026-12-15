//! Compression-bomb allocation bound (I1).
//!
//! One test in this binary on purpose: the measurement is **process-wide peak
//! RSS**, so a second concurrent test would pollute it. The test pushes the two
//! bomb shapes through the exact function the server's frame reader calls
//! ([`horizon_server::net::compression::decode_payload`]) and then through a real
//! loopback connection, and asserts the observed peak never approaches the size
//! the bomb declares.
//!
//! Why peak RSS and not a counting allocator: the workspace rule keeps `unsafe`
//! confined to the voice Opus FFI, and a `GlobalAlloc` impl is `unsafe`. `/proc`
//! `VmHWM` is the peak resident set, which is a *coarser* but honest bound: if a
//! 2 GiB allocation had happened, the peak would show it.

mod common;

use common::{fixture_hex, load_config, InProcessServer, StatusClient};
use horizon_server::net::compression::{decode_payload, CompressionError, MAX_DECOMPRESSED_LEN};
use horizon_server::net::play::MAX_PLAY_FRAME;
use std::io::Read;
use std::net::SocketAddr;
use std::time::{Duration, Instant};

/// Reads `VmHWM` (peak resident set) in bytes from procfs.
fn peak_rss_bytes() -> Option<u64> {
    let status = std::fs::read_to_string("/proc/self/status").ok()?;
    for line in status.lines() {
        if let Some(rest) = line.strip_prefix("VmHWM:") {
            let kib: u64 = rest.trim().trim_end_matches(" kB").trim().parse().ok()?;
            return Some(kib * 1024);
        }
    }
    None
}

fn varint(value: i32) -> Vec<u8> {
    horizon_core::wire::VarInt::new(value).to_bytes()
}

/// Strips the `play` prelude (and the outer length prefix) from a corpus
/// fixture, leaving the frame payload that reaches `decode_payload`.
///
/// The prelude is `handshake(next_state=login)` + `Login Start`: protocol 763
/// has no `Login Acknowledged`, so play starts right after `Login Success`.
fn case_frame(bytes: &[u8]) -> Vec<u8> {
    let prelude = fixture_hex("handshake_login").len() + fixture_hex("login_start_steve").len();
    let case = &bytes[prelude..];
    let (length, used) =
        horizon_core::wire::VarInt::read_from(case).expect("case frame length prefix");
    let length = length.value() as usize;
    assert_eq!(
        case.len(),
        used + length,
        "corpus case is exactly one frame"
    );
    case[used..].to_vec()
}

/// Writes a corpus bomb frame after a valid login and requires the server to
/// close the connection without the peak moving.
fn replay_bomb(addr: SocketAddr, bytes: &[u8]) {
    let mut client = StatusClient::connect(addr).expect("connect");
    client.send_raw(bytes).expect("write corpus case");
    client
        .stream
        .set_read_timeout(Some(Duration::from_secs(2)))
        .ok();
    let mut sink = [0u8; 4096];
    let started = Instant::now();
    loop {
        match client.stream.read(&mut sink) {
            Ok(0) => break,
            Ok(_) => {}
            Err(_) => break,
        }
        assert!(
            started.elapsed() < Duration::from_secs(5),
            "server did not close the bomb connection"
        );
    }
}

#[test]
fn compression_bombs_never_allocate_their_declared_size() {
    let huge_declared = fixture_hex("fuzz/play__compression_bomb_huge_declared");
    let expanding = fixture_hex("fuzz/play__compression_bomb_expanding");

    // ---- codec path: the exact call net::frame makes -----------------------
    let before = peak_rss_bytes().expect("/proc/self/status has VmHWM");

    let huge = case_frame(&huge_declared);
    let (declared, used) = horizon_core::wire::VarInt::read_from(&huge).expect("prefix");
    assert_eq!(declared.value(), i32::MAX, "the bomb declares 2 GiB");
    let started = Instant::now();
    match decode_payload(&huge, MAX_PLAY_FRAME, Some(8)) {
        Err(CompressionError::TooLarge {
            declared: claimed,
            max,
        }) => {
            assert_eq!(claimed, i32::MAX as usize);
            assert_eq!(max, MAX_PLAY_FRAME, "cap is the play-state frame cap");
        }
        other => panic!("declared 2 GiB must be refused before allocating, got {other:?}"),
    }
    assert!(
        started.elapsed() < Duration::from_millis(50),
        "rejecting the declared size must not decompress anything"
    );
    assert_eq!(used, 5, "the declared length is a 5-byte VarInt");

    // A stream that inflates past its declaration is also bounded: the buffer is
    // exactly `declared` bytes plus one probe byte.
    let expanding = case_frame(&expanding);
    match decode_payload(&expanding, MAX_PLAY_FRAME, Some(8)) {
        Err(CompressionError::Overlong { declared }) => assert_eq!(declared, MAX_PLAY_FRAME),
        other => panic!("a stream past its declaration must be refused, got {other:?}"),
    }

    // The hard cap is independent of the caller's cap.
    let mut above_hard_cap = varint(MAX_DECOMPRESSED_LEN as i32 + 1);
    above_hard_cap.extend_from_slice(&[0x78, 0x9c, 0x03, 0x00]);
    assert!(matches!(
        decode_payload(&above_hard_cap, usize::MAX, Some(8)),
        Err(CompressionError::TooLarge { .. })
    ));

    let after_codec = peak_rss_bytes().expect("/proc/self/status has VmHWM");
    let codec_growth = after_codec.saturating_sub(before);
    assert!(
        codec_growth <= 4 * 1024 * 1024,
        "codec path grew peak RSS by {codec_growth} bytes for a 2 GiB declaration"
    );

    // ---- socket path: the same bytes through a real loopback connection ----
    let dir = tempfile::tempdir().expect("tempdir");
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .build()
        .expect("runtime");
    let config = load_config(dir.path(), |rules| {
        rules.server.port = 0;
        rules.server.compression_threshold = 8;
        rules.server.keep_alive_secs = 600;
        rules.server.keep_alive_timeout_secs = 600;
        rules.server.region_ids = vec![];
    });
    let server = runtime.block_on(InProcessServer::start(config));
    let addr = server.addr();

    let before_socket = peak_rss_bytes().expect("/proc/self/status has VmHWM");
    replay_bomb(addr, &huge_declared);
    replay_bomb(addr, &expanding);
    let after_socket = peak_rss_bytes().expect("/proc/self/status has VmHWM");
    let socket_growth = after_socket.saturating_sub(before_socket);
    assert!(
        socket_growth <= 8 * 1024 * 1024,
        "socket path grew peak RSS by {socket_growth} bytes for a 2 GiB declaration"
    );

    runtime.block_on(server.shutdown()).expect("drain");
}
