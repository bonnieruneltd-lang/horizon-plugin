//! Process-level crash evidence for a write that is observed before rename.

mod common;

use common::{fixture_hex, write_config, ProtocolClient, ServerProcess};
use horizon_core::wire::VarInt;
use horizon_core::RegionId;
use horizon_persistence::{read_exact_file, PayloadKind, RegionStore};
use horizon_server::world::chunk::ChunkColumn;
use horizon_server::world::fixture;
use horizon_server::world::store::encode_columns;
use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

fn crash_config(dir: &Path) -> PathBuf {
    write_config(dir, |rules| {
        rules.server.port = 0;
        rules.server.worker_threads = 2;
        rules.server.region_ids = vec![0];
        rules.foundation.save.interval_secs = 1;
        rules.server.compression_threshold = 256;
        rules.server.keep_alive_secs = 1;
        rules.server.keep_alive_timeout_secs = 2;
    })
}

fn temp_for_region(regions: &Path) -> Option<PathBuf> {
    fs::read_dir(regions)
        .ok()?
        .filter_map(Result::ok)
        .map(|entry| entry.path())
        .find(|path| {
            path.file_name()
                .and_then(|name| name.to_str())
                .is_some_and(|name| name.starts_with(".region-0.dat.tmp-"))
        })
}

fn wait_for_first_write_window(regions: &Path, process: &ServerProcess) -> (PathBuf, u64) {
    let committed = regions.join("region-0.dat");
    let deadline = Instant::now() + Duration::from_secs(30);
    while Instant::now() < deadline {
        if let Some(temp) = temp_for_region(regions) {
            let size = fs::metadata(&temp)
                .unwrap_or_else(|error| panic!("metadata for {}: {error}", temp.display()))
                .len();
            if size > 0 && !committed.exists() {
                assert!(
                    process.signal("STOP"),
                    "SIGSTOP the writer after observing its non-empty temp"
                );
                let stopped_size = fs::metadata(&temp)
                    .unwrap_or_else(|error| panic!("temp vanished before stop: {error}"))
                    .len();
                assert!(
                    stopped_size > 0 && !committed.exists(),
                    "writer completed rename before SIGSTOP; it was not caught mid-write"
                );
                return (temp, stopped_size);
            }
        }
        std::thread::yield_now();
    }
    panic!(
        "did not observe a non-empty temp with no committed region before deadline; \
         this is a hard failure, not a skipped crash test\nstdout:\n{}\nstderr:\n{}",
        process.stdout_text(),
        process.stderr_text()
    );
}

fn wait_for_replacement_write_window(
    regions: &Path,
    committed_before: &[u8],
    process: &ServerProcess,
) -> (PathBuf, u64) {
    let committed = regions.join("region-0.dat");
    let deadline = Instant::now() + Duration::from_secs(30);
    while Instant::now() < deadline {
        if let Some(temp) = temp_for_region(regions) {
            let size = fs::metadata(&temp)
                .unwrap_or_else(|error| panic!("metadata for {}: {error}", temp.display()))
                .len();
            if size > 0 {
                assert!(
                    process.signal("STOP"),
                    "SIGSTOP the writer after observing its non-empty replacement temp"
                );
                let stopped_size = fs::metadata(&temp)
                    .unwrap_or_else(|error| {
                        panic!("replacement temp vanished before stop: {error}")
                    })
                    .len();
                assert!(
                    stopped_size > 0,
                    "writer completed rename before SIGSTOP; it was not caught mid-write"
                );
                assert!(
                    committed.exists(),
                    "replacement rename has not happened while stopped"
                );
                assert_eq!(
                    read_exact_file(&committed).expect("read prior committed file"),
                    committed_before,
                    "old committed bytes remain untouched before rename"
                );
                return (temp, stopped_size);
            }
        }
        std::thread::yield_now();
    }
    panic!(
        "did not observe a non-empty replacement temp before deadline; hard failure\n\
         stdout:\n{}\nstderr:\n{}",
        process.stdout_text(),
        process.stderr_text()
    );
}

fn client_column_body(process: &ServerProcess) -> Vec<u8> {
    let mut client =
        ProtocolClient::connect(process.listen_addr()).expect("connect to restarted server");
    client
        .send_frame(&fixture_hex("handshake_login")[1..])
        .expect("login handshake");
    let login_start = horizon_server::net::login::LoginStart {
        name: "CrashProbe".to_string(),
        uuid: None,
    };
    client
        .send_frame(&login_start.encode().expect("login start encodes"))
        .expect("login start");
    let set_compression = client.read_frame().expect("set compression");
    assert_eq!(set_compression[0], 0x03, "Set Compression packet");
    client.enable_compression(256);
    let login_success = client.read_frame().expect("login success");
    assert_eq!(login_success[0], 0x02, "Login Success packet");

    let mut chunk_body = None;
    for expected in [
        horizon_ui::clientbound::JOIN_GAME,
        horizon_ui::clientbound::SET_CENTER_CHUNK,
        horizon_ui::clientbound::PLAYER_POSITION,
        horizon_ui::clientbound::CHUNK_DATA,
    ] {
        let payload = client.read_frame().expect("play bootstrap packet");
        let (id, offset) = VarInt::read_from(&payload).expect("packet id");
        assert_eq!(id.value(), expected, "play bootstrap packet order");
        if expected == horizon_ui::clientbound::CHUNK_DATA {
            chunk_body = Some(payload[offset..].to_vec());
        }
    }
    chunk_body.expect("client-visible chunk body")
}

#[test]
fn real_server_sigkill_during_first_region_write_discards_temp_and_serves_fixture() {
    let dir = tempfile::tempdir().expect("temporary world");
    let config = crash_config(dir.path());
    let regions = dir.path().join("world/regions");
    let mut process = ServerProcess::spawn(
        None,
        &["--config", config.to_str().expect("UTF-8 config path")],
    );

    let (temp, size_at_kill) = wait_for_first_write_window(&regions, &process);
    assert!(
        !regions.join("region-0.dat").exists(),
        "rename has not happened while the temp is non-empty"
    );
    let evidence = format!(
        "SIGKILL landed mid-write: temp={} size_at_kill={} committed=absent rename=not-yet",
        temp.display(),
        size_at_kill
    );
    println!("{evidence}");
    assert!(
        process.signal("KILL"),
        "SIGKILL delivered to horizon-server"
    );
    let status = process.wait_exit(Duration::from_secs(10));
    #[cfg(unix)]
    {
        use std::os::unix::process::ExitStatusExt;
        assert_eq!(status.signal(), Some(9), "{evidence}");
    }
    #[cfg(not(unix))]
    assert!(!status.success(), "{evidence}");
    assert!(
        !regions.join("region-0.dat").exists(),
        "no commit was renamed into place before SIGKILL"
    );
    assert!(temp.exists(), "the interrupted temp remains for recovery");

    let mut restarted = ServerProcess::spawn(
        None,
        &["--config", config.to_str().expect("UTF-8 config path")],
    );
    let _addr = restarted.listen_addr();
    assert!(
        !temp.exists(),
        "startup discards the interrupted temporary region file"
    );
    let served = client_column_body(&restarted);
    assert_eq!(
        served,
        fixture_hex("chunk/client_column_0_0"),
        "after recovery the real binary serves the complete deterministic fixture"
    );

    assert!(restarted.signal("TERM"), "cleanly stop restarted binary");
    assert_eq!(
        restarted.wait_exit(Duration::from_secs(15)).code(),
        Some(0),
        "restarted server shuts down cleanly"
    );
}

#[test]
fn real_server_sigkill_during_replacement_recovers_old_payload_and_client_bytes() {
    let dir = tempfile::tempdir().expect("temporary world");
    let config = crash_config(dir.path());
    let regions = dir.path().join("world/regions");
    fs::create_dir_all(&regions).expect("create region directory");

    // A large, valid region payload makes the normal file write long enough to
    // observe without sleeps in production code. The test fixture column stays
    // at (0, 0), which the real binary sends to the client.
    let columns: BTreeMap<(i32, i32), ChunkColumn> = (0..5_000)
        .map(|x| {
            let mut column = fixture::column();
            column.x = x;
            ((x, 0), column)
        })
        .collect();
    let old_payload = encode_columns(&columns).expect("large region payload encodes");
    let store = RegionStore::new(&regions);
    store
        .save_payload(RegionId(0), PayloadKind::Chunks, old_payload)
        .expect("write prior committed payload");
    let committed_path = store.path(RegionId(0));
    let committed_before = read_exact_file(&committed_path).expect("read prior commit");
    assert!(
        committed_before.len() > 8 * 1024 * 1024,
        "multi-column payload is large enough to expose an in-flight write"
    );
    let stale_temp = regions.join(".region-0.dat.tmp-before-restart");
    fs::write(&stale_temp, b"previous interrupted write").expect("create recovery marker");

    let mut process = ServerProcess::spawn(
        None,
        &["--config", config.to_str().expect("UTF-8 config path")],
    );
    let _addr = process.listen_addr();
    let client_before = client_column_body(&process);
    let (temp, size_at_kill) =
        wait_for_replacement_write_window(&regions, &committed_before, &process);
    let evidence = format!(
        "SIGKILL landed mid-replacement: temp={} size_at_kill={} \
         committed_size={} committed_checksum={:016x} rename=not-yet",
        temp.display(),
        size_at_kill,
        committed_before.len(),
        checksum(&committed_before)
    );
    println!("{evidence}");
    assert!(
        process.signal("KILL"),
        "SIGKILL delivered to horizon-server"
    );
    let status = process.wait_exit(Duration::from_secs(10));
    #[cfg(unix)]
    {
        use std::os::unix::process::ExitStatusExt;
        assert_eq!(status.signal(), Some(9), "{evidence}");
    }
    #[cfg(not(unix))]
    assert!(!status.success(), "{evidence}");
    assert_eq!(
        read_exact_file(&committed_path).expect("old committed bytes after kill"),
        committed_before,
        "SIGKILL left the old committed payload byte-identical"
    );

    let mut restarted = ServerProcess::spawn(
        None,
        &["--config", config.to_str().expect("UTF-8 config path")],
    );
    let _addr = restarted.listen_addr();
    assert!(
        !stale_temp.exists(),
        "startup discarded the old temp marker"
    );
    assert!(!temp.exists(), "startup discarded the killed writer's temp");
    let committed_after =
        read_exact_file(&committed_path).expect("committed payload after restart");
    assert_eq!(
        checksum(&committed_after),
        checksum(&committed_before),
        "persisted payload checksum is unchanged after restart"
    );
    assert_eq!(
        committed_after, committed_before,
        "persisted payload is byte-identical after restart"
    );
    assert_eq!(
        client_column_body(&restarted),
        client_before,
        "client-visible chunk bytes are byte-identical before and after crash"
    );
    assert!(restarted.signal("TERM"), "cleanly stop restarted binary");
    assert_eq!(restarted.wait_exit(Duration::from_secs(20)).code(), Some(0));
}

fn checksum(bytes: &[u8]) -> u64 {
    bytes.iter().fold(0xcbf2_9ce4_8422_2325, |hash, byte| {
        (hash ^ u64::from(*byte)).wrapping_mul(0x0000_0100_0000_01b3)
    })
}
