//! Process-level crash evidence for a region write that is observed while it is
//! still incomplete on disk.
//!
//! The observation is deterministic: the test watches the region directory and
//! only acts once the temp file exists with fewer bytes than a full payload,
//! which can only happen inside a write. It then sends SIGKILL directly (no
//! `kill(1)` fork/exec) and asserts the temp survived, which proves the kill
//! landed while the write was in flight. A window that cannot be caught is a
//! hard failure, never a skipped test.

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

/// Enough columns that one region write is ~2.4 MiB. Encoding a column costs
/// milliseconds, so a larger payload would make the test (and server startup)
/// take minutes; see the note in the review record about encode cost.
const COLUMN_COUNT: i32 = 200;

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
    let writer_prefix = ".region-0.dat.tmp-";
    fs::read_dir(regions)
        .ok()?
        .filter_map(Result::ok)
        .map(|entry| entry.path())
        .find(|path| {
            path.file_name()
                .and_then(|name| name.to_str())
                .and_then(|name| name.strip_prefix(writer_prefix))
                // Only the writer's own temp matches, never a stale marker we
                // planted ourselves: the suffix is `<pid>-<counter>`.
                .is_some_and(|suffix| {
                    let mut parts = suffix.split('-');
                    match (parts.next(), parts.next(), parts.next()) {
                        (Some(pid), Some(counter), None) => {
                            pid.parse::<u32>().is_ok() && counter.parse::<u32>().is_ok()
                        }
                        _ => false,
                    }
                })
        })
}

/// Waits until the temp file holds some bytes but fewer than a full payload,
/// i.e. the write is provably in flight, and returns its observed size.
fn observe_partial_write(
    regions: &Path,
    full_payload: usize,
    deadline: Duration,
) -> Option<(PathBuf, u64)> {
    let end = Instant::now() + deadline;
    while Instant::now() < end {
        if let Some(temp) = temp_for_region(regions) {
            let size = fs::metadata(&temp).map(|meta| meta.len()).unwrap_or(0);
            if size > 0 && (size as usize) < full_payload {
                return Some((temp, size));
            }
        }
        std::thread::sleep(Duration::from_micros(50));
    }
    None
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

fn shutdown_cleanly(mut process: ServerProcess) {
    assert!(process.signal("TERM"), "cleanly stop the server");
    assert_eq!(
        process.wait_exit(Duration::from_secs(30)).code(),
        Some(0),
        "server shuts down cleanly"
    );
}

/// Builds a committed region payload of `COLUMN_COUNT` fixture columns.
fn large_committed_payload(regions: &Path) -> (Vec<u8>, usize) {
    fs::create_dir_all(regions).expect("create region directory");
    let started = Instant::now();
    let columns: BTreeMap<(i32, i32), ChunkColumn> = (0..COLUMN_COUNT)
        .map(|x| {
            let mut column = fixture::column();
            column.x = x;
            ((x, 0), column)
        })
        .collect();
    let payload = encode_columns(&columns).expect("large region payload encodes");
    println!(
        "encoded {COLUMN_COUNT} columns into {} bytes in {:?}",
        payload.len(),
        started.elapsed()
    );
    let full_len = payload.len();
    let store = RegionStore::new(regions);
    store
        .save_payload(RegionId(0), PayloadKind::Chunks, payload)
        .expect("write prior committed payload");
    let baseline = read_exact_file(&store.path(RegionId(0))).expect("read prior commit");
    assert!(
        baseline.len() > 1024 * 1024,
        "the committed payload is large enough to expose a multi-millisecond write"
    );
    (baseline, full_len)
}

/// SIGKILL inside the recovery checkpoint of a large committed payload: the old
/// committed file must stay byte-identical, the interrupted temp must be visible
/// before and after the kill, and a restart must recover byte for byte.
/// Recreating a stale temp before each start makes the window repeatable.
#[test]
fn real_server_sigkill_inside_region_write_recovers_committed_payload_byte_for_byte() {
    let dir = tempfile::tempdir().expect("temporary world");
    let config = crash_config(dir.path());
    let config_arg = config.to_str().expect("UTF-8 config path").to_string();
    let regions = dir.path().join("world/regions");
    let (baseline, full_len) = large_committed_payload(&regions);
    let committed_path = regions.join("region-0.dat");

    // Reference client bytes from an undisturbed start of the same world.
    let clean = ServerProcess::spawn(None, &["--config", &config_arg]);
    let _addr = clean.listen_addr();
    let client_before = client_column_body(&clean);
    shutdown_cleanly(clean);
    assert_eq!(
        read_exact_file(&committed_path).expect("committed payload after clean run"),
        baseline,
        "a clean start leaves the committed payload byte-identical"
    );

    let mut caught_evidence = None;
    for attempt in 1..=12_u32 {
        let stale_temp = regions.join(format!(".region-0.dat.tmp-stale-{attempt}"));
        fs::write(&stale_temp, b"previous interrupted write").expect("create recovery marker");
        let mut process = ServerProcess::spawn(None, &["--config", &config_arg]);

        let Some((temp, partial_size)) =
            observe_partial_write(&regions, full_len, Duration::from_secs(60))
        else {
            let _ = process.kill_now();
            let _ = process.wait_exit(Duration::from_secs(10));
            continue;
        };
        // Kill before any large read: the only way to keep the write in flight is
        // to deliver SIGKILL immediately after observing the partial temp.
        let evidence = format!(
            "SIGKILL inside the region write (attempt {attempt}): temp={} partial_size={} full_payload={} rename=not-yet",
            temp.display(),
            partial_size,
            full_len
        );
        println!("{evidence}");
        process
            .kill_now()
            .expect("SIGKILL delivered to horizon-server");
        let status = process.wait_exit(Duration::from_secs(10));
        #[cfg(unix)]
        {
            use std::os::unix::process::ExitStatusExt;
            assert_eq!(status.signal(), Some(9), "{evidence}");
        }
        #[cfg(not(unix))]
        assert!(!status.success(), "{evidence}");
        if !temp.exists() {
            // The write finished before the kill landed; try the next window.
            continue;
        }
        assert_eq!(
            read_exact_file(&committed_path).expect("committed payload after the kill"),
            baseline,
            "the old committed payload is byte-identical after the kill"
        );

        let restarted = ServerProcess::spawn(None, &["--config", &config_arg]);
        let _addr = restarted.listen_addr();
        assert!(!stale_temp.exists(), "startup discards the stale marker");
        assert!(!temp.exists(), "startup discards the killed writer's temp");
        assert_eq!(
            read_exact_file(&committed_path).expect("committed payload after restart"),
            baseline,
            "the persisted payload is byte-identical after the crash"
        );
        assert_eq!(
            client_column_body(&restarted),
            client_before,
            "client-visible chunk bytes are byte-identical before and after the crash"
        );
        shutdown_cleanly(restarted);
        caught_evidence = Some(evidence);
        break;
    }
    assert!(
        caught_evidence.is_some(),
        "never caught a region write mid-flight in 12 attempts; hard failure, not a skip"
    );
}

/// SIGKILL before any region file was ever committed: the restart must treat the
/// region as absent, install the deterministic fixture and serve it cleanly.
#[test]
fn real_server_sigkill_before_first_commit_starts_with_the_fixture() {
    let dir = tempfile::tempdir().expect("temporary world");
    let config = crash_config(dir.path());
    let config_arg = config.to_str().expect("UTF-8 config path").to_string();
    let regions = dir.path().join("world/regions");

    let mut process = ServerProcess::spawn(None, &["--config", &config_arg]);
    let _addr = process.listen_addr();
    process
        .kill_now()
        .expect("SIGKILL the server before its first region commit");
    let status = process.wait_exit(Duration::from_secs(10));
    #[cfg(unix)]
    {
        use std::os::unix::process::ExitStatusExt;
        assert_eq!(status.signal(), Some(9));
    }
    #[cfg(not(unix))]
    assert!(!status.success());
    assert!(
        !regions.join("region-0.dat").exists(),
        "no commit exists after the kill"
    );

    let restarted = ServerProcess::spawn(None, &["--config", &config_arg]);
    let _addr = restarted.listen_addr();
    assert_eq!(
        client_column_body(&restarted),
        fixture_hex("chunk/client_column_0_0"),
        "a world with no commit yet starts with the deterministic fixture"
    );
    shutdown_cleanly(restarted);
}
