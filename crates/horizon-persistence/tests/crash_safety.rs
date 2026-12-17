//! Crash evidence for the persistence store: a region file must never be
//! partial or mixed, whether the writer is killed blindly or killed inside an
//! observed, provably incomplete write.

use horizon_core::RegionId;
use horizon_persistence::{encode_snapshot, read_exact_file, PayloadKind, RegionStore};
use std::fs;
use std::io::{BufRead, BufReader};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

/// Large enough that write + fsync is far longer than the time needed to send
/// SIGKILL, so a kill observed mid-write provably lands inside the write.
const PAYLOAD_BYTES: usize = 48 * 1024 * 1024;

fn marker_of(snapshot: &horizon_persistence::Snapshot) -> i64 {
    let first = &snapshot.entities[0];
    first
        .extra
        .get("Marker")
        .and_then(|tag| match tag {
            horizon_nbt::NbtTag::Long(value) => Some(*value),
            _ => None,
        })
        .expect("probe writes Marker")
}

/// Every entity in the reloaded snapshot must carry one iteration's marker.
fn assert_single_iteration(snapshot: &horizon_persistence::Snapshot) {
    assert_eq!(snapshot.entities.len(), 500);
    let marker = marker_of(snapshot);
    for entity in &snapshot.entities {
        let value = entity.extra.get("Marker").and_then(|tag| match tag {
            horizon_nbt::NbtTag::Long(value) => Some(*value),
            _ => None,
        });
        assert_eq!(value, Some(marker), "snapshot mixed two save iterations");
        let item = entity.item(0).expect("item survived the crash");
        assert_eq!(
            item.custom_data().and_then(|data| data.get_i64("iter")),
            Some(marker),
            "item NBT mixed with another iteration"
        );
    }
}

fn wait_ready(child: &mut Child) {
    let stdout = child.stdout.take().expect("probe stdout");
    let mut reader = BufReader::new(stdout);
    let mut line = String::new();
    reader.read_line(&mut line).expect("read ready line");
    assert_eq!(line.trim(), "ready", "probe failed to start");
}

fn spawn_probe(dir: &Path, env: &[(&str, String)]) -> Child {
    let mut command = Command::new(env!("CARGO_BIN_EXE_save_probe"));
    command.arg(dir).stdout(Stdio::piped());
    for (key, value) in env {
        command.env(key, value);
    }
    command.spawn().expect("spawn save probe")
}

/// A temp file belonging to an in-flight `atomic_write`.
fn temp_file(regions: &Path) -> Option<PathBuf> {
    fs::read_dir(regions)
        .ok()?
        .filter_map(Result::ok)
        .map(|entry| entry.path())
        .find(|path| {
            path.file_name()
                .and_then(|name| name.to_str())
                .is_some_and(|name| name.contains(".tmp-"))
        })
}

#[test]
fn kill_nine_during_save_never_corrupts_or_mixes_a_region() {
    for attempt in 0..3 {
        let dir = tempfile::tempdir().unwrap();
        let mut child = spawn_probe(dir.path(), &[]);
        wait_ready(&mut child);
        std::thread::sleep(Duration::from_millis(20 + attempt * 25));
        child.kill().expect("SIGKILL the probe");
        child.wait().expect("reap probe");

        let store = RegionStore::new(dir.path());
        // A crash may leave a temp behind; the committed path is authoritative and
        // must always be a complete payload.
        let _ = store.discard_leftover_temps(RegionId(0));
        let snapshot = store
            .load(RegionId(0))
            .expect("file after kill -9 must parse")
            .expect("file exists");
        assert_single_iteration(&snapshot);

        // Restart: load, re-save, load again; bytes must be stable.
        let before = encode_snapshot(&snapshot);
        store.save(&snapshot).unwrap();
        let reloaded = store.load(RegionId(0)).unwrap().unwrap();
        assert_eq!(reloaded, snapshot);
        assert_eq!(encode_snapshot(&reloaded), before);
    }
}

/// Kills the writer only after a temp file has been observed holding *fewer* bytes
/// than a complete payload, which is only possible while the write is in flight.
/// Afterwards both the leftover temp and the committed payload are checked.
#[test]
fn kill_nine_observed_inside_a_replacement_write_never_exposes_a_partial_region() {
    let dir = tempfile::tempdir().unwrap();
    let regions = dir.path();
    let mut child = spawn_probe(
        regions,
        &[
            ("PROBE_MODE", "payload".to_string()),
            ("PROBE_BYTES", PAYLOAD_BYTES.to_string()),
        ],
    );
    wait_ready(&mut child);
    let committed = regions.join("region-0.dat");
    assert!(committed.exists(), "the first iteration is committed");

    let deadline = Instant::now() + Duration::from_secs(60);
    let mut caught: Option<(PathBuf, u64)> = None;
    let mut observations = 0_u32;
    while Instant::now() < deadline {
        if let Some(temp) = temp_file(regions) {
            let size = fs::metadata(&temp).map(|meta| meta.len()).unwrap_or(0);
            if size > 0 && (size as usize) < PAYLOAD_BYTES {
                observations += 1;
                caught = Some((temp, size));
                break;
            }
        }
        std::thread::sleep(Duration::from_micros(50));
    }

    let (temp, partial_size) = caught.unwrap_or_else(|| {
        let _ = child.kill();
        let _ = child.wait();
        panic!(
            "never observed a partial temp beside the committed region; \
             hard failure, not a skip (observations={observations})"
        );
    });
    println!(
        "kill -9 issued inside a replacement write: temp={} partial_size={} full_payload={}",
        temp.display(),
        partial_size,
        PAYLOAD_BYTES
    );

    child.kill().expect("SIGKILL the writer mid-write");
    child.wait().expect("reap probe");

    let surviving = temp_file(regions);
    assert!(
        surviving.is_some(),
        "the interrupted temp is still on disk after the kill, proving the write was in flight"
    );
    let committed_before_discard = read_exact_file(&committed).expect("read committed file");
    assert!(
        committed_before_discard.len() > PAYLOAD_BYTES,
        "the committed file is a full framed payload, never a partial write"
    );

    let store = RegionStore::new(regions);
    let discarded = store
        .discard_leftover_temps(RegionId(0))
        .expect("leftover temp detection");
    assert!(
        discarded >= 1,
        "the killed write's temp is detected as a leftover"
    );
    assert!(
        temp_file(regions).is_none(),
        "leftover temp removal is complete"
    );

    let payload = store
        .load_payload(RegionId(0))
        .expect("committed payload after crash parses")
        .expect("committed payload exists");
    assert_eq!(payload.kind, PayloadKind::Chunks);
    assert_eq!(
        payload.bytes.len(),
        PAYLOAD_BYTES,
        "the committed payload is a complete iteration, never a partial write"
    );
    let first = payload.bytes[0];
    assert!(first != 0, "the committed iteration carries its marker");
    assert!(
        payload.bytes.iter().all(|byte| *byte == first),
        "the committed payload is exactly one iteration, not a mix of two"
    );
}
