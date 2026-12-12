use horizon_core::RegionId;
use horizon_persistence::{encode_snapshot, RegionStore};
use std::io::{BufRead, BufReader};
use std::process::{Command, Stdio};
use std::time::Duration;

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

#[test]
fn kill_nine_during_save_never_corrupts_or_mixes_a_region() {
    for attempt in 0..3 {
        let dir = tempfile::tempdir().unwrap();
        let mut child = Command::new(env!("CARGO_BIN_EXE_save_probe"))
            .arg(dir.path())
            .stdout(Stdio::piped())
            .spawn()
            .expect("spawn save probe");
        let stdout = child.stdout.take().expect("probe stdout");
        let mut reader = BufReader::new(stdout);
        let mut line = String::new();
        reader.read_line(&mut line).expect("read ready line");
        assert_eq!(line.trim(), "ready", "probe failed to start");

        std::thread::sleep(Duration::from_millis(20 + attempt * 25));
        child.kill().expect("SIGKILL the probe");
        child.wait().expect("reap probe");

        let store = RegionStore::new(dir.path());
        let snapshot = store
            .load(RegionId(0))
            .expect("file after kill -9 must parse")
            .expect("file exists");
        assert_eq!(snapshot.entities.len(), 500);
        let marker = marker_of(&snapshot);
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

        // Restart: load, re-save, load again; bytes must be stable.
        let before = encode_snapshot(&snapshot);
        store.save(&snapshot).unwrap();
        let reloaded = store.load(RegionId(0)).unwrap().unwrap();
        assert_eq!(reloaded, snapshot);
        assert_eq!(encode_snapshot(&reloaded), before);
    }
}
