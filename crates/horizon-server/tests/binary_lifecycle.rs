//! The I0 proof list against the real `horizon-server` binary (ADR-0001 I0
//! items 1, 2, 3, 8): invalid-config exit codes, config logging, a status ping
//! over TCP, SIGTERM drain, second-signal exit 2, port release, and cwd
//! independence.

mod common;

use common::*;
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

fn config_for(dir: &Path, drain_secs: u64) -> PathBuf {
    write_config(dir, |rules| {
        rules.server.port = 0;
        rules.server.worker_threads = 2;
        rules.server.region_ids = vec![0, 1];
        rules.server.shutdown_drain_secs = drain_secs;
        rules.server.motd = "Horizon status test".to_string();
        rules.server.max_players = 7;
    })
}

fn spawn_with_config(config: &Path) -> ServerProcess {
    ServerProcess::spawn(
        None,
        &["--config", config.to_str().expect("utf-8 config path")],
    )
}

fn data_dir_entries() -> Vec<String> {
    let dir = workspace_root().join("data");
    let mut entries: Vec<String> = std::fs::read_dir(&dir)
        .expect("data dir")
        .flatten()
        .map(|entry| entry.file_name().to_string_lossy().to_string())
        .collect();
    entries.sort();
    entries
}

#[test]
fn invalid_config_exits_nonzero_naming_the_file_and_the_field() {
    let dir = tempfile::tempdir().expect("tempdir");
    let valid = config_for(dir.path(), 5);
    let text = std::fs::read_to_string(&valid)
        .expect("read config")
        .replace("[server]\n", "[server]\nbogus_server_key = true\n");
    assert!(text.contains("bogus_server_key"));
    let broken = dir.path().join("broken.toml");
    std::fs::write(&broken, text).expect("write broken config");

    let mut process = spawn_with_config(&broken);
    let status = process.wait_exit(Duration::from_secs(20));
    assert_eq!(status.code(), Some(1), "invalid config exits 1");
    let stderr = process.stderr_text();
    assert!(
        stderr.contains(&broken.display().to_string()),
        "stderr names the file: {stderr}"
    );
    assert!(
        stderr.contains("bogus_server_key"),
        "stderr names the field: {stderr}"
    );
    assert!(!stderr.contains("panicked"), "no panic: {stderr}");
    assert_eq!(process.count_lines("LISTENING"), 0, "nothing was bound");
}

#[test]
fn a_missing_config_exits_nonzero_naming_the_path() {
    let missing = "/nonexistent/horizon/i0/rules.toml";
    let mut process = ServerProcess::spawn(None, &["--config", missing]);
    let status = process.wait_exit(Duration::from_secs(20));
    assert_eq!(status.code(), Some(1));
    let stderr = process.stderr_text();
    assert!(stderr.contains(missing), "stderr names the path: {stderr}");
    assert!(!stderr.contains("panicked"));
}

#[test]
fn refuses_to_start_when_a_region_file_exceeds_the_size_limit() {
    let dir = tempfile::tempdir().expect("tempdir");
    let config = config_for(dir.path(), 5);
    let regions = dir.path().join("world/regions");
    std::fs::create_dir_all(&regions).expect("create regions directory");
    let oversized =
        std::fs::File::create(regions.join("region-0.dat")).expect("create sparse file");
    oversized
        .set_len(horizon_persistence::MAX_REGION_FILE_BYTES + 1)
        .expect("make sparse file exceed the cap");
    drop(oversized);

    let mut process = spawn_with_config(&config);
    let status = process.wait_exit(Duration::from_secs(20));
    assert_eq!(status.code(), Some(1), "oversized world refuses startup");
    let stderr = process.stderr_text();
    assert!(
        stderr.contains("too large")
            && stderr.contains(&horizon_persistence::MAX_REGION_FILE_BYTES.to_string()),
        "startup names the oversized region and configured cap: {stderr}"
    );
    assert_eq!(process.count_lines("LISTENING"), 0, "no listener is opened");
}

#[test]
fn corrupt_later_region_refuses_binary_startup_before_listening() {
    let dir = tempfile::tempdir().expect("tempdir");
    let config = config_for(dir.path(), 5);
    let regions = dir.path().join("world/regions");
    std::fs::create_dir_all(&regions).expect("create regions directory");
    std::fs::write(regions.join("region-1.dat"), b"not a valid region payload")
        .expect("corrupt only the later region");

    let mut process = spawn_with_config(&config);
    let status = process.wait_exit(Duration::from_secs(20));
    assert_eq!(status.code(), Some(1), "corrupt world refuses startup");
    let stderr = process.stderr_text();
    assert!(
        stderr.contains("corrupt") && stderr.contains("region"),
        "startup reports the corrupt region: {stderr}"
    );
    assert_eq!(
        process.count_lines("LISTENING"),
        0,
        "the listener is not opened after later-region corruption"
    );
}

#[test]
fn a_bad_argument_exits_two_with_usage() {
    let mut process = ServerProcess::spawn(None, &["--nope"]);
    let status = process.wait_exit(Duration::from_secs(20));
    assert_eq!(status.code(), Some(2), "CLI misuse exits 2");
    let stderr = process.stderr_text();
    assert!(stderr.contains("unknown argument --nope"), "{stderr}");
    assert!(stderr.contains("usage: horizon-server"), "{stderr}");
}

#[test]
fn starts_binds_logs_the_loaded_config_and_answers_a_status_ping() {
    let dir = tempfile::tempdir().expect("tempdir");
    let config = config_for(dir.path(), 5);
    let data_before = data_dir_entries();
    let mut process = spawn_with_config(&config);

    let line = process.wait_for_line("config path=", Duration::from_secs(20));
    assert!(line.contains("protocol=763"), "{line}");
    assert!(line.contains("flags_enabled=0"), "{line}");
    assert!(line.contains("regions=2"), "{line}");
    assert!(line.contains("workers=2"), "{line}");
    process.wait_for_line("feature flags: none enabled", Duration::from_secs(20));
    let addr = process.listen_addr();

    let mut client = StatusClient::connect(addr).expect("connect");
    client
        .send_raw(&fixture_hex("handshake_status"))
        .expect("handshake");
    client
        .send_raw(&fixture_hex("status_request"))
        .expect("status request");
    let (_, response) = client.read_frame().expect("status response");
    assert_bytes_eq(
        &response,
        &fixture_hex("status_response"),
        "status response payload from the real binary",
    );
    let (id, json) = decode_status_response(&response).unwrap_or_else(|error| {
        panic!("status response is not `id || VarInt(len) || json`: {error}")
    });
    assert_eq!(id, 0x00, "status response packet id");
    let parsed: serde_json::Value = serde_json::from_str(&json).expect("JSON");
    assert_eq!(parsed["version"]["protocol"], 763);
    assert_eq!(parsed["players"]["max"], 7);
    assert_eq!(parsed["description"]["text"], "Horizon status test");

    client.send_raw(&fixture_hex("status_ping")).expect("ping");
    let (_, pong) = client.read_frame().expect("pong");
    assert_eq!(pong, &fixture_hex("status_pong")[1..]);
    assert!(client.closed(), "server closes after the pong");
    drop(client);

    assert!(process.signal("TERM"), "SIGTERM delivered");
    let status = process.wait_exit(Duration::from_secs(20));
    assert_eq!(
        status.code(),
        Some(0),
        "clean shutdown exits 0\nstdout:\n{}\nstderr:\n{}",
        process.stdout_text(),
        process.stderr_text()
    );
    assert_eq!(
        process.count_lines("save hook: no-op after region flush complete"),
        1,
        "the save hook runs exactly once"
    );
    assert_eq!(process.count_lines("shutdown complete"), 1);
    assert!(!process.stderr_text().contains("panicked"));
    assert_eq!(
        data_dir_entries(),
        data_before,
        "I0 writes nothing under data/**"
    );

    // The port is released once the process exits.
    let rebound = TcpListener::bind(addr).expect("port released");
    drop(rebound);
}

#[test]
fn sigterm_drains_an_in_flight_status_ping_and_stops_accepting() {
    let dir = tempfile::tempdir().expect("tempdir");
    let config = config_for(dir.path(), 30);
    let mut process = spawn_with_config(&config);
    let addr: SocketAddr = process.listen_addr();

    // Open an exchange and stop after the handshake.
    let mut client = StatusClient::connect(addr).expect("connect");
    client
        .send_raw(&fixture_hex("handshake_status"))
        .expect("handshake");
    std::thread::sleep(Duration::from_millis(50));

    assert!(process.signal("TERM"), "SIGTERM delivered");
    std::thread::sleep(Duration::from_millis(300));
    assert!(
        TcpStream::connect(addr).is_err(),
        "after the first signal no new connection is accepted"
    );

    // The in-flight exchange still completes and closes cleanly.
    client
        .send_raw(&fixture_hex("status_request"))
        .expect("status request");
    let (_, response) = client.read_frame().expect("drained status response");
    assert_bytes_eq(
        &response,
        &fixture_hex("status_response"),
        "drained status response payload",
    );
    let (id, _) = decode_status_response(&response).expect("drained status response decodes");
    assert_eq!(id, 0x00, "drained status response packet id");
    client.send_raw(&fixture_hex("status_ping")).expect("ping");
    let (_, pong) = client.read_frame().expect("drained pong");
    assert_eq!(pong, &fixture_hex("status_pong")[1..]);
    assert!(client.closed(), "drained connection closes cleanly");
    drop(client);

    let status = process.wait_exit(Duration::from_secs(30));
    assert_eq!(
        status.code(),
        Some(0),
        "in-flight drain exits 0\nstderr:\n{}",
        process.stderr_text()
    );
    assert_eq!(
        process.count_lines("save hook: no-op after region flush complete"),
        1
    );
    assert!(!process.stderr_text().contains("panicked"));
}

#[test]
fn a_second_signal_during_the_drain_exits_two_without_double_saving() {
    let dir = tempfile::tempdir().expect("tempdir");
    let config = config_for(dir.path(), 30);
    let mut process = spawn_with_config(&config);
    let addr = process.listen_addr();

    // An idle connection keeps the drain open, so the second signal lands
    // *during* the drain deterministically.
    let idle = StatusClient::connect(addr).expect("connect");
    std::thread::sleep(Duration::from_millis(100));
    assert!(process.signal("TERM"), "first SIGTERM delivered");
    std::thread::sleep(Duration::from_millis(300));

    let started = Instant::now();
    assert!(process.signal("TERM"), "second SIGTERM delivered");
    let status = process.wait_exit(Duration::from_secs(10));
    assert!(
        started.elapsed() < Duration::from_secs(5),
        "a second signal exits promptly, took {:?}",
        started.elapsed()
    );
    assert_eq!(status.code(), Some(2), "second signal forces exit 2");
    let stderr = process.stderr_text();
    assert!(
        stderr.contains("forcing immediate exit"),
        "stderr explains the forced exit: {stderr}"
    );
    assert!(!stderr.contains("panicked"), "{stderr}");
    assert_eq!(
        process.count_lines("save hook: no-op after region flush complete"),
        0,
        "the forced exit happens before the save hook, never twice"
    );
    drop(idle);
}

#[test]
fn a_redundant_signal_after_a_clean_exit_does_not_save_twice() {
    let dir = tempfile::tempdir().expect("tempdir");
    let config = config_for(dir.path(), 5);
    let mut process = spawn_with_config(&config);
    let _addr = process.listen_addr();
    assert!(process.signal("TERM"));
    assert_eq!(process.wait_exit(Duration::from_secs(20)).code(), Some(0));
    // The process is gone and reaped, so a second signal cannot reach it.
    assert!(
        !process.signal("TERM"),
        "kill must fail once the process has exited"
    );
    assert_eq!(
        process.count_lines("save hook: no-op after region flush complete"),
        1,
        "exactly one save across the whole lifetime"
    );
}

#[test]
fn the_same_command_resolves_the_config_from_a_different_cwd() {
    let workspace = workspace_root();
    let anchored = workspace.join("target").join("i0-cwd-test.toml");
    std::fs::create_dir_all(anchored.parent().expect("parent")).expect("mkdir target");
    let mut rules = horizon_core::WorldRules::shipped().expect("shipped config");
    rules.server.port = 0;
    rules.server.worker_threads = 2;
    rules.server.region_ids = vec![0];
    rules.server.shutdown_drain_secs = 5;
    std::fs::write(&anchored, rules.to_toml()).expect("write anchored config");

    let relative = "target/i0-cwd-test.toml";
    let expected = anchored.canonicalize().expect("anchored config exists");
    let other_dir = std::env::temp_dir();
    for cwd in [workspace.as_path(), other_dir.as_path()] {
        let mut process = ServerProcess::spawn(Some(cwd), &["--config", relative]);
        let line = process.wait_for_line("config path=", Duration::from_secs(20));
        let logged = line
            .split_once("config path=")
            .expect("config path field")
            .1
            .split_once(" protocol=")
            .expect("path ends before protocol")
            .0;
        let logged_path = Path::new(logged);
        let resolved = if logged_path.is_absolute() {
            logged_path.to_path_buf()
        } else {
            cwd.join(logged_path)
        };
        let resolved = resolved
            .canonicalize()
            .unwrap_or_else(|error| panic!("resolve {logged:?} from {}: {error}", cwd.display()));
        assert_eq!(
            resolved,
            expected,
            "cwd {} must resolve the same config file, got: {line}",
            cwd.display()
        );
        let _addr = process.listen_addr();
        assert!(process.signal("TERM"));
        assert_eq!(
            process.wait_exit(Duration::from_secs(20)).code(),
            Some(0),
            "cwd {} shutdown\nstderr:\n{}",
            cwd.display(),
            process.stderr_text()
        );
    }
    let _ = std::fs::remove_file(&anchored);
}

#[test]
fn help_and_version_exit_zero_without_binding() {
    for (argument, expected) in [
        ("--help", "usage: horizon-server"),
        ("-V", "horizon-server "),
    ] {
        let mut process = ServerProcess::spawn(None, &[argument]);
        assert_eq!(process.wait_exit(Duration::from_secs(20)).code(), Some(0));
        assert!(
            process.stdout_text().contains(expected),
            "{argument} prints {expected:?}: {}",
            process.stdout_text()
        );
        assert_eq!(process.count_lines("LISTENING"), 0);
    }
}
