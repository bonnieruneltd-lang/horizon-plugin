use horizon_blockentity::{BlockEntity, BlockEntityKind, ItemStack};
use horizon_core::{BlockPos, RegionId};
use horizon_persistence::{
    DirtyTracker, PayloadKind, RegionPayloadSource, RegionSnapshotSource, RegionStore, SaveTimer,
};
use std::collections::BTreeMap;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, RwLock};
use std::time::Duration;

fn chest(index: i32, marker: i64) -> BlockEntity {
    let mut be = BlockEntity::new(BlockEntityKind::Chest, BlockPos::new(index, 64, 0));
    be.set_item(
        ItemStack::new(0, "minecraft:gold_ingot", 3).with_custom_data(
            horizon_nbt::NbtTag::compound([("marker", horizon_nbt::NbtTag::Long(marker))]),
        ),
    )
    .unwrap();
    be
}

struct Source {
    data: RwLock<BTreeMap<RegionId, Vec<BlockEntity>>>,
    calls: AtomicUsize,
}

impl Source {
    fn new(data: BTreeMap<RegionId, Vec<BlockEntity>>) -> Self {
        Self {
            data: RwLock::new(data),
            calls: AtomicUsize::new(0),
        }
    }
}

impl RegionSnapshotSource for Source {
    fn snapshot(&self, region: RegionId) -> Vec<BlockEntity> {
        self.calls.fetch_add(1, Ordering::SeqCst);
        self.data
            .read()
            .unwrap()
            .get(&region)
            .cloned()
            .unwrap_or_default()
    }
}

#[test]
fn dirty_generations_clear_only_when_unchanged() {
    let tracker = DirtyTracker::new();
    assert_eq!(tracker.mark(RegionId(2)), 1);
    assert_eq!(tracker.mark(RegionId(1)), 1);
    assert_eq!(tracker.mark(RegionId(2)), 2);
    assert_eq!(
        tracker.take_dirty(),
        vec![(RegionId(1), 1), (RegionId(2), 2)]
    );
    assert!(
        !tracker.clear_if(RegionId(2), 1),
        "stale generation must not clear"
    );
    assert!(tracker.is_dirty(RegionId(2)));
    assert!(tracker.clear_if(RegionId(2), 2));
    assert!(!tracker.is_dirty(RegionId(2)));
    assert_eq!(tracker.dirty_count(), 1);
    assert!(tracker.clear_if(RegionId(1), 1));
    assert_eq!(tracker.dirty_count(), 0);
    assert!(tracker.take_dirty().is_empty());
}

#[tokio::test]
async fn save_once_writes_dirty_regions_in_region_order_and_clears_them() {
    let dir = tempfile::tempdir().unwrap();
    let store = Arc::new(RegionStore::new(dir.path()));
    let tracker = Arc::new(DirtyTracker::new());
    let source = Arc::new(Source::new(BTreeMap::from([
        (RegionId(1), (0..10).map(|i| chest(i, 1)).collect()),
        (RegionId(2), (0..5).map(|i| chest(i, 2)).collect()),
    ])));
    let timer = SaveTimer::new(
        Arc::clone(&store),
        Arc::clone(&tracker),
        source.clone(),
        Duration::from_millis(10),
    );

    tracker.mark(RegionId(2));
    tracker.mark(RegionId(1));
    let report = timer.save_dirty_once().await;
    assert_eq!(report.written, vec![RegionId(1), RegionId(2)]);
    assert!(report.failed.is_empty());
    assert_eq!(report.dirty_at_start, 2);
    assert_eq!(tracker.dirty_count(), 0);

    assert_eq!(store.load(RegionId(1)).unwrap().unwrap().entities.len(), 10);
    assert_eq!(store.load(RegionId(2)).unwrap().unwrap().entities.len(), 5);

    let calls = source.calls.load(Ordering::SeqCst);
    let report = timer.save_dirty_once().await;
    assert!(report.written.is_empty());
    assert_eq!(source.calls.load(Ordering::SeqCst), calls);
}

struct RacySource {
    tracker: Arc<DirtyTracker>,
    mark_once: AtomicBool,
    entity: BlockEntity,
}

impl RegionSnapshotSource for RacySource {
    fn snapshot(&self, region: RegionId) -> Vec<BlockEntity> {
        if self.mark_once.swap(false, Ordering::SeqCst) {
            self.tracker.mark(region);
        }
        vec![self.entity.clone()]
    }
}

#[tokio::test]
async fn a_mutation_during_save_stays_dirty_for_the_next_cycle() {
    let dir = tempfile::tempdir().unwrap();
    let store = Arc::new(RegionStore::new(dir.path()));
    let tracker = Arc::new(DirtyTracker::new());
    let source = Arc::new(RacySource {
        tracker: Arc::clone(&tracker),
        mark_once: AtomicBool::new(true),
        entity: chest(0, 42),
    });
    let timer = SaveTimer::new(
        Arc::clone(&store),
        Arc::clone(&tracker),
        source,
        Duration::from_millis(10),
    );

    tracker.mark(RegionId(3));
    let report = timer.save_dirty_once().await;
    assert_eq!(report.written, vec![RegionId(3)]);
    assert!(tracker.is_dirty(RegionId(3)), "generation changed mid-save");

    let report = timer.save_dirty_once().await;
    assert_eq!(report.written, vec![RegionId(3)]);
    assert!(!tracker.is_dirty(RegionId(3)));
}

#[tokio::test]
async fn a_failed_write_keeps_the_region_dirty_for_retry() {
    let dir = tempfile::tempdir().unwrap();
    let blocked = dir.path().join("store");
    std::fs::write(&blocked, b"not a directory").unwrap();
    let store = Arc::new(RegionStore::new(&blocked));
    let tracker = Arc::new(DirtyTracker::new());
    let source = Arc::new(Source::new(BTreeMap::from([(
        RegionId(4),
        vec![chest(0, 7)],
    )])));
    let timer = SaveTimer::new(
        Arc::clone(&store),
        Arc::clone(&tracker),
        source,
        Duration::from_millis(10),
    );

    tracker.mark(RegionId(4));
    let report = timer.save_dirty_once().await;
    assert!(report.written.is_empty());
    assert_eq!(report.failed.len(), 1);
    assert!(tracker.is_dirty(RegionId(4)), "failed write must retry");

    std::fs::remove_file(&blocked).unwrap();
    let report = timer.save_dirty_once().await;
    assert_eq!(report.written, vec![RegionId(4)]);
    assert!(!tracker.is_dirty(RegionId(4)));
    assert!(store.load(RegionId(4)).unwrap().is_some());
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn run_loop_saves_on_the_interval_and_flushes_on_shutdown() {
    let dir = tempfile::tempdir().unwrap();
    let store = Arc::new(RegionStore::new(dir.path()));
    let tracker = Arc::new(DirtyTracker::new());
    let source = Arc::new(Source::new(BTreeMap::from([(
        RegionId(5),
        vec![chest(0, 9), chest(1, 9)],
    )])));
    let timer = SaveTimer::new(
        Arc::clone(&store),
        Arc::clone(&tracker),
        source,
        Duration::from_millis(10),
    );

    tracker.mark(RegionId(5));
    let (tx, rx) = tokio::sync::watch::channel(false);
    let handle = tokio::spawn(timer.run(rx, |_| {}));
    tokio::time::sleep(Duration::from_millis(40)).await;
    tx.send(true).unwrap();
    tokio::time::timeout(Duration::from_secs(2), handle)
        .await
        .expect("timer stops")
        .unwrap();

    assert_eq!(tracker.dirty_count(), 0);
    let loaded = store.load(RegionId(5)).unwrap().expect("saved on shutdown");
    assert_eq!(loaded.entities.len(), 2);
}

struct OpaqueSource(Option<Vec<u8>>);

impl RegionPayloadSource for OpaqueSource {
    fn payload(&self, _region: RegionId) -> Result<Option<(PayloadKind, Vec<u8>)>, String> {
        Ok(self.0.clone().map(|bytes| (PayloadKind::Chunks, bytes)))
    }
}

struct FailingSource;

impl RegionPayloadSource for FailingSource {
    fn payload(&self, _region: RegionId) -> Result<Option<(PayloadKind, Vec<u8>)>, String> {
        Err("snapshot serialization failed".to_string())
    }
}

#[tokio::test]
async fn payload_timer_persists_opaque_bytes_and_skips_absent_payloads() {
    let dir = tempfile::tempdir().unwrap();
    let store = Arc::new(RegionStore::new(dir.path()));
    let tracker = Arc::new(DirtyTracker::new());
    let timer = SaveTimer::new_payload(
        Arc::clone(&store),
        Arc::clone(&tracker),
        Arc::new(OpaqueSource(Some(vec![0, 4, 0xff, 9]))),
        Duration::from_millis(10),
    );
    tracker.mark(RegionId(11));
    let report = timer.save_dirty_once().await;
    assert_eq!(report.written, vec![RegionId(11)]);
    assert_eq!(
        store.load_payload(RegionId(11)).unwrap().unwrap().bytes,
        vec![0, 4, 0xff, 9]
    );

    let no_payload = SaveTimer::new_payload(
        Arc::clone(&store),
        Arc::clone(&tracker),
        Arc::new(OpaqueSource(None)),
        Duration::from_millis(10),
    );
    tracker.mark(RegionId(12));
    let report = no_payload.save_dirty_once().await;
    assert_eq!(report.skipped, vec![RegionId(12)]);
    assert!(!tracker.is_dirty(RegionId(12)));
    assert!(store.load_payload(RegionId(12)).unwrap().is_none());

    let failing = SaveTimer::new_payload(
        Arc::clone(&store),
        Arc::clone(&tracker),
        Arc::new(FailingSource),
        Duration::from_millis(10),
    );
    tracker.mark(RegionId(13));
    let report = failing.save_dirty_once().await;
    assert_eq!(report.failed.len(), 1);
    assert!(tracker.is_dirty(RegionId(13)));
    assert!(store.load_payload(RegionId(13)).unwrap().is_none());
}
