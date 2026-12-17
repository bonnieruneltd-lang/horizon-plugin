mod common;

use common::{assert_bytes_eq, fixture_hex, write_config, ServerProcess};
use horizon_core::RegionId;
use horizon_persistence::{atomic_write, read_exact_file, PayloadKind, SaveTimer};
use horizon_server::world::fixture;
use horizon_server::world::palette::PalettePolicy;
use horizon_server::world::store::{decode_columns, encode_columns, ChunkStore};
use horizon_server::world::vanilla::encode_client_chunk_body;
use std::collections::BTreeMap;
use std::process::{Command, Stdio};
use std::sync::Arc;
use std::time::{Duration, Instant};

fn client_body(column: &horizon_server::world::chunk::ChunkColumn) -> Vec<u8> {
    let policies = vec![PalettePolicy::Auto; column.layout.section_count()];
    encode_client_chunk_body(column, &policies).expect("client payload encodes")
}

async fn save_dirty(world: &Arc<ChunkStore>) {
    let timer = SaveTimer::new_payload(
        world.persistence(),
        world.dirty_tracker(),
        world.clone(),
        Duration::from_secs(60),
    );
    let report = timer.save_dirty_once().await;
    assert!(
        report.failed.is_empty(),
        "region payload save failed: {:?}",
        report.failed
    );
}

#[tokio::test]
async fn changed_column_survives_drop_reload_and_client_encoding() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("regions");
    let world = Arc::new(ChunkStore::open(&root, [RegionId(0)]).unwrap());
    let mut expected = world
        .get(RegionId(0), 0, 0)
        .unwrap()
        .expect("fixture column");
    expected
        .set_block(2, -60, 3, horizon_server::world::registry::GLASS)
        .unwrap();
    world
        .set_block(
            RegionId(0),
            (0, 0),
            (2, -60, 3),
            horizon_server::world::registry::GLASS,
        )
        .unwrap();
    let expected_client_bytes = client_body(&expected);
    let expected_storage_bytes = encode_columns(&BTreeMap::from([((0, 0), expected.clone())]))
        .expect("column payload encodes");
    save_dirty(&world).await;
    drop(world);

    let restarted = ChunkStore::open(&root, [RegionId(0)]).unwrap();
    let actual = restarted
        .get(RegionId(0), 0, 0)
        .unwrap()
        .expect("persisted column");
    assert_eq!(actual, expected);
    assert_eq!(
        encode_columns(&BTreeMap::from([((0, 0), actual.clone())])).unwrap(),
        expected_storage_bytes
    );
    assert_eq!(client_body(&actual), expected_client_bytes);
    assert_eq!(
        actual.block_at(2, -60, 3).unwrap(),
        horizon_server::world::registry::GLASS
    );
}

#[tokio::test]
async fn unmodified_fixture_round_trips_to_the_pinned_client_golden() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("regions");
    let world = Arc::new(ChunkStore::open(&root, [RegionId(0)]).unwrap());
    let fixture_column = fixture::column();
    let golden_client_body = fixture_hex("chunk/client_column_0_0");

    save_dirty(&world).await;
    drop(world);

    let restarted = ChunkStore::open(&root, [RegionId(0)]).unwrap();
    let loaded = restarted
        .get(RegionId(0), 0, 0)
        .unwrap()
        .expect("fixture column loaded");
    assert_eq!(loaded, fixture_column);
    assert_bytes_eq(
        &client_body(&loaded),
        &golden_client_body,
        "fixture client column after region-store round trip",
    );
}

#[tokio::test]
async fn truncated_or_corrupt_region_refuses_start_and_leftover_temp_recovers_committed_state() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("regions");
    let world = Arc::new(ChunkStore::open(&root, [RegionId(0)]).unwrap());
    save_dirty(&world).await;
    drop(world);

    let store = horizon_persistence::RegionStore::new(&root);
    let committed = read_exact_file(&store.path(RegionId(0))).unwrap();
    let mut corrupt = committed.clone();
    let last = corrupt.len() - 1;
    corrupt[last] ^= 1;
    atomic_write(&store.path(RegionId(0)), &corrupt).unwrap();
    assert!(ChunkStore::open(&root, [RegionId(0)]).is_err());

    atomic_write(&store.path(RegionId(0)), &committed).unwrap();
    let truncated = &committed[..committed.len() - 3];
    atomic_write(&store.path(RegionId(0)), truncated).unwrap();
    assert!(ChunkStore::open(&root, [RegionId(0)]).is_err());

    atomic_write(&store.path(RegionId(0)), &committed).unwrap();
    std::fs::write(
        root.join(".region-0.dat.tmp-crashed-writer"),
        &committed[..committed.len() / 2],
    )
    .unwrap();
    let recovered = ChunkStore::open(&root, [RegionId(0)]).unwrap();
    assert_eq!(recovered.recovered_temp_files(), 1);
    assert_eq!(
        recovered.get(RegionId(0), 0, 0).unwrap().unwrap(),
        fixture::column()
    );
    assert!(!root.join(".region-0.dat.tmp-crashed-writer").exists());
}

#[test]
fn column_payload_has_a_version_and_refuses_truncation() {
    let columns = BTreeMap::from([((0, 0), fixture::column())]);
    let encoded = encode_columns(&columns).unwrap();
    assert_eq!(decode_columns(&encoded).unwrap(), columns);
    assert!(decode_columns(&encoded[..encoded.len() - 1]).is_err());
    let mut unknown_version = encoded;
    unknown_version[4..8].copy_from_slice(&99u32.to_le_bytes());
    assert!(decode_columns(&unknown_version).is_err());
}

/// Child process body used by the SIGKILL test. It mutates only in memory and
/// signals readiness before waiting, leaving a deterministic dirty window.
#[test]
fn kill_test_child_mutates_then_waits_for_parent() {
    let Ok(root) = std::env::var("HORIZON_CRASH_CHILD_ROOT") else {
        return;
    };
    let ready = std::env::var("HORIZON_CRASH_CHILD_READY").expect("ready path");
    let world = ChunkStore::open(root, [RegionId(0)]).expect("child loads committed world");
    world
        .set_block(
            RegionId(0),
            (0, 0),
            (4, -60, 4),
            horizon_server::world::registry::GLASS,
        )
        .expect("child mutates chunk");
    std::fs::write(ready, b"dirty").expect("write child readiness");
    std::thread::sleep(Duration::from_secs(120));
}

#[tokio::test]
async fn sigkill_before_atomic_save_recovers_last_committed_column_and_binary_rebinds() {
    use std::net::TcpListener;

    let dir = tempfile::tempdir().unwrap();
    let config_path = write_config(dir.path(), |rules| {
        let listener = TcpListener::bind("127.0.0.1:0").expect("choose available port");
        rules.server.port = listener.local_addr().unwrap().port();
        drop(listener);
        rules.server.bind = "127.0.0.1".to_string();
        rules.server.region_ids = vec![0];
    });
    let root = dir.path().join("world/regions");
    let initial = Arc::new(ChunkStore::open(&root, [RegionId(0)]).unwrap());
    save_dirty(&initial).await;
    let committed_column = initial.get(RegionId(0), 0, 0).unwrap().unwrap();
    let committed_client_bytes = client_body(&committed_column);
    drop(initial);

    let ready = dir.path().join("child-ready");
    let mut child = Command::new(std::env::current_exe().unwrap())
        .args([
            "--exact",
            "kill_test_child_mutates_then_waits_for_parent",
            "--nocapture",
        ])
        .env("HORIZON_CRASH_CHILD_ROOT", &root)
        .env("HORIZON_CRASH_CHILD_READY", &ready)
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .expect("spawn dirty-window child");
    let deadline = Instant::now() + Duration::from_secs(10);
    while !ready.exists() && Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(10));
    }
    assert!(
        ready.exists(),
        "child did not report a dirty in-memory mutation"
    );
    child.kill().expect("send kill -9");
    let status = child.wait().expect("wait killed child");
    #[cfg(unix)]
    {
        use std::os::unix::process::ExitStatusExt;
        assert_eq!(status.signal(), Some(9), "child must die from SIGKILL");
    }
    #[cfg(not(unix))]
    assert!(!status.success(), "child must be forcibly terminated");

    let recovered = ChunkStore::open(&root, [RegionId(0)]).unwrap();
    let recovered_column = recovered.get(RegionId(0), 0, 0).unwrap().unwrap();
    assert_eq!(recovered_column, committed_column);
    assert_eq!(client_body(&recovered_column), committed_client_bytes);
    drop(recovered);

    let config_string = config_path.to_str().expect("config path is UTF-8");
    let mut server = ServerProcess::spawn(None, &["--config", config_string]);
    let listening = server.listen_addr();
    assert_eq!(listening.port(), read_server_port(&config_path));
    let status = std::net::TcpStream::connect(listening).expect("restarted binary binds");
    drop(status);
    assert!(server.signal("TERM"), "send SIGTERM to restarted server");
    let exit = server.wait_exit(Duration::from_secs(10));
    assert!(exit.success(), "server exits cleanly after restart: {exit}");

    let entity_kind = PayloadKind::Chunks;
    assert_eq!(
        horizon_persistence::RegionStore::new(&root)
            .load_payload(RegionId(0))
            .unwrap()
            .unwrap()
            .kind,
        entity_kind
    );
}

fn read_server_port(config_path: &std::path::Path) -> u16 {
    let text = std::fs::read_to_string(config_path).expect("read config");
    let parsed: toml::Value = toml::from_str(&text).expect("parse config");
    parsed["server"]["port"]
        .as_integer()
        .expect("server port")
        .try_into()
        .expect("port fits u16")
}
