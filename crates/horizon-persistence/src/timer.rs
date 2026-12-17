use crate::PayloadKind;
use crate::{DirtyTracker, RegionStore};
use horizon_blockentity::{encode_region_snapshot, BlockEntity};
use horizon_core::RegionId;
use std::sync::Arc;
use std::time::{Duration, Instant};

/// Source of the current entities for a region. In production this runs on the
/// owning region's thread and returns an owned snapshot; the timer never holds
/// a region lock across an `await`.
pub trait RegionSnapshotSource: Send + Sync {
    fn snapshot(&self, region: RegionId) -> Vec<BlockEntity>;
}

/// Supplies an owned opaque payload for a region.
///
/// Implementations own the region handoff: the bytes must be captured on the
/// owning region's execution context, before this synchronous callback returns.
/// The timer holds no region lock and performs no await while the callback runs.
pub trait RegionPayloadSource: Send + Sync {
    /// `None` means there is currently no payload to persist for this region.
    fn payload(&self, region: RegionId) -> Result<Option<(PayloadKind, Vec<u8>)>, String>;
}

struct EntityPayloadSource {
    source: Arc<dyn RegionSnapshotSource>,
}

impl RegionPayloadSource for EntityPayloadSource {
    fn payload(&self, region: RegionId) -> Result<Option<(PayloadKind, Vec<u8>)>, String> {
        let entities = self.source.snapshot(region);
        let bytes = horizon_nbt::to_bytes(&encode_region_snapshot(&entities));
        Ok(Some((PayloadKind::BlockEntities, bytes)))
    }
}

#[derive(Debug, Default)]
pub struct SaveReport {
    pub written: Vec<RegionId>,
    pub skipped: Vec<RegionId>,
    pub failed: Vec<(RegionId, String)>,
    pub dirty_at_start: usize,
    pub elapsed: Duration,
}

impl SaveReport {
    pub fn succeeded(&self) -> usize {
        self.written.len()
    }
}

/// Periodic per-region save loop.
pub struct SaveTimer {
    store: Arc<RegionStore>,
    tracker: Arc<DirtyTracker>,
    source: Arc<dyn RegionPayloadSource>,
    interval: Duration,
}

impl SaveTimer {
    pub fn new(
        store: Arc<RegionStore>,
        tracker: Arc<DirtyTracker>,
        source: Arc<dyn RegionSnapshotSource>,
        interval: Duration,
    ) -> Self {
        let source = Arc::new(EntityPayloadSource { source });
        Self::new_payload(store, tracker, source, interval)
    }

    /// Builds a timer over opaque region payloads. `new` remains available as
    /// the block-entity compatibility adapter.
    pub fn new_payload(
        store: Arc<RegionStore>,
        tracker: Arc<DirtyTracker>,
        source: Arc<dyn RegionPayloadSource>,
        interval: Duration,
    ) -> Self {
        Self {
            store,
            tracker,
            source,
            interval,
        }
    }

    /// Saves every dirty region once. Writes happen on the blocking pool.
    /// A region is cleared only if its generation did not change while the
    /// write was in flight.
    pub async fn save_dirty_once(&self) -> SaveReport {
        let started = Instant::now();
        let dirty = self.tracker.take_dirty();
        let mut report = SaveReport {
            dirty_at_start: dirty.len(),
            ..SaveReport::default()
        };

        for (region, generation) in dirty {
            let source_result = self.source.payload(region);
            let (kind, payload) = match source_result {
                Ok(Some(payload)) => payload,
                Ok(None) => {
                    self.tracker.clear_if(region, generation);
                    report.skipped.push(region);
                    continue;
                }
                Err(error) => {
                    report.failed.push((region, error));
                    continue;
                }
            };
            let store = Arc::clone(&self.store);
            let result =
                tokio::task::spawn_blocking(move || store.save_payload(region, kind, payload))
                    .await
                    .map_err(|error| error.to_string())
                    .and_then(|result| result.map_err(|error| error.to_string()));

            match result {
                Ok(_path) => {
                    self.tracker.clear_if(region, generation);
                    report.written.push(region);
                }
                Err(error) => report.failed.push((region, error)),
            }
        }
        report.elapsed = started.elapsed();
        report
    }

    pub fn interval(&self) -> Duration {
        self.interval
    }

    /// Runs until `shutdown` becomes true (or the sender is dropped), then
    /// performs a final save of all dirty regions.
    pub async fn run<F>(self, mut shutdown: tokio::sync::watch::Receiver<bool>, mut on_report: F)
    where
        F: FnMut(&SaveReport) + Send,
    {
        let mut ticker = tokio::time::interval(self.interval);
        ticker.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
        loop {
            tokio::select! {
                _ = ticker.tick() => {
                    let report = self.save_dirty_once().await;
                    on_report(&report);
                }
                changed = shutdown.changed() => {
                    if changed.is_err() || *shutdown.borrow() {
                        break;
                    }
                }
            }
        }
        let report = self.save_dirty_once().await;
        on_report(&report);
    }
}
