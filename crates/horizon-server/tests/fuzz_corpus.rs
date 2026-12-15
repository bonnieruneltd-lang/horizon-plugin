//! I1 fuzz corpus replay (beyond the I0 goldens).
//!
//! Every `tests/fixtures/fuzz/*.hex` file is the complete client → server byte
//! stream from connect (see `tests/fixtures/fuzz/README.md` for the case table).
//! Each case must:
//!
//! 1. close the connection within a bounded time — no stall, no hang;
//! 2. leave the server healthy: an I0 status golden replay right afterwards
//!    still answers with the committed bytes;
//! 3. never take the process down (a panic inside the connection task would show
//!    up as the health check failing, and a crash would kill the test process).
//!
//! The precise allocation bound for the two compression bombs is measured in
//! `tests/compression_bomb.rs`, which runs alone in its own binary so its
//! process-wide peak RSS reading is not polluted by a concurrent test.

mod common;

use common::*;
use std::io::Read;
use std::net::{Shutdown, SocketAddr};
use std::path::PathBuf;
use std::time::{Duration, Instant};

fn corpus_dir() -> PathBuf {
    fixture_dir().join("fuzz")
}

/// Every corpus case: file name (without `.hex`) and its bytes.
fn corpus() -> Vec<(String, Vec<u8>)> {
    let mut cases = Vec::new();
    for entry in std::fs::read_dir(corpus_dir()).expect("read the fuzz corpus") {
        let path = entry.expect("corpus entry").path();
        if path.extension().is_some_and(|extension| extension == "hex") {
            let name = path
                .file_stem()
                .and_then(|stem| stem.to_str())
                .expect("case name")
                .to_string();
            let text = std::fs::read_to_string(&path).expect("read case");
            cases.push((name, decode_hex(text.trim())));
        }
    }
    cases.sort_by(|a, b| a.0.cmp(&b.0));
    cases
}

fn test_config(dir: &std::path::Path) -> horizon_server::ServerConfig {
    load_config(dir, |rules| {
        rules.server.port = 0;
        rules.server.motd = "Horizon status test".to_string();
        rules.server.max_players = 7;
        rules.server.region_ids = vec![];
        rules.server.shutdown_drain_secs = 10;
        // Compression is on at a low threshold so the corpus exercises both the
        // compressed and the uncompressed frame shapes.
        rules.server.compression_threshold = 8;
        // Long keep-alive times: the corpus must fail on the bytes it attacks,
        // not because a keep-alive timeout fired mid-case.
        rules.server.keep_alive_secs = 600;
        rules.server.keep_alive_timeout_secs = 3600;
    })
}

/// Replays the I0 status goldens and returns whether the bytes still match.
fn status_goldens_match(addr: SocketAddr) -> bool {
    let mut client = match StatusClient::connect(addr) {
        Ok(client) => client,
        Err(error) => panic!("status replay could not connect: {error}"),
    };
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
    response == fixture_hex("status_response") && pong == fixture_hex("status_pong")
}

/// Feeds one case and returns how many bytes the server sent back before it
/// closed, or `Err` when it never closed.
fn run_case(addr: SocketAddr, bytes: &[u8]) -> Result<usize, String> {
    let mut client = StatusClient::connect(addr).map_err(|error| error.to_string())?;
    client
        .stream
        .set_read_timeout(Some(Duration::from_secs(3)))
        .expect("read timeout");
    // The server may close before the whole case is written (that is the point
    // of most cases), so a write error is not a failure.
    let _ = client.send_raw(bytes);
    let _ = client.stream.shutdown(Shutdown::Write);

    let mut sink = [0u8; 4096];
    let mut total = 0usize;
    let started = Instant::now();
    loop {
        match client.stream.read(&mut sink) {
            Ok(0) => return Ok(total),
            Ok(read) => total += read,
            Err(error)
                if matches!(
                    error.kind(),
                    std::io::ErrorKind::ConnectionReset
                        | std::io::ErrorKind::ConnectionAborted
                        | std::io::ErrorKind::BrokenPipe
                        | std::io::ErrorKind::UnexpectedEof
                ) =>
            {
                return Ok(total)
            }
            Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => {
                return Err(format!(
                    "server did not close within {:?} (read timeout)",
                    started.elapsed()
                ))
            }
            Err(error) => return Err(error.to_string()),
        }
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn every_fuzz_case_closes_without_killing_the_server() {
    let cases = corpus();
    assert!(
        cases.len() >= 35,
        "the corpus must stay at least 35 cases, found {}",
        cases.len()
    );

    let dir = tempfile::tempdir().expect("tempdir");
    let server = InProcessServer::start(test_config(dir.path())).await;
    let addr = server.addr();

    // The server answers the I0 goldens before the corpus, so a later failure
    // is attributable to the cases.
    assert!(
        tokio::task::spawn_blocking(move || status_goldens_match(addr))
            .await
            .expect("status task"),
        "status goldens must match before the corpus runs"
    );

    let mut bytes_back = 0usize;
    let started = Instant::now();
    for (name, bytes) in cases {
        let addr = server.addr();
        let outcome = tokio::task::spawn_blocking(move || run_case(addr, &bytes))
            .await
            .expect("case task");
        match outcome {
            Ok(read) => bytes_back += read,
            Err(error) => panic!("fuzz case {name} was not rejected cleanly: {error}"),
        }
        // Health after every case: a panic in the connection task, a poisoned
        // runtime or a leaked accept loop shows up here.
        let addr = server.addr();
        let healthy = tokio::task::spawn_blocking(move || status_goldens_match(addr))
            .await
            .expect("health task");
        assert!(healthy, "server stopped serving status after case {name}");
    }
    let elapsed = started.elapsed();
    assert!(
        elapsed < Duration::from_secs(60),
        "corpus took {elapsed:?}; a case is stalling"
    );

    let report = server.shutdown().await.expect("clean drain");
    assert_eq!(report.connections_aborted, 0, "no connection task leaked");
    assert!(
        bytes_back < 1024 * 1024,
        "the corpus should not make the server stream data: {bytes_back} bytes back"
    );
}

#[test]
fn every_case_is_documented_and_bounded() {
    let cases = corpus();
    let readme = std::fs::read_to_string(corpus_dir().join("README.md")).expect("corpus README");
    for (name, bytes) in &cases {
        assert!(
            readme.contains(name),
            "case {name} is missing from the corpus README table"
        );
        assert!(
            bytes.len() <= 512,
            "case {name} is {} bytes; the corpus pins small hostile frames",
            bytes.len()
        );
    }
    for state in ["handshaking__", "status__", "login__", "play__"] {
        assert!(
            cases.iter().any(|(name, _)| name.starts_with(state)),
            "the corpus has no {state} cases"
        );
    }
}
