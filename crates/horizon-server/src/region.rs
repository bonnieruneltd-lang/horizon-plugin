//! Region scheduler set (ADR-0001 §3).
//!
//! Exactly **one** `horizon_region::Scheduler` per process, built by
//! [`crate::runtime`] from `[server].region_ids` and owned by `main` — never a
//! `static`. Each `RegionHandle` owns its queue behind its own mutex and only
//! that region's actor task drains it, so there is one write owner per
//! `RegionId` and no global mutable world state.
//!
//! I0 ships the set and the shutdown drain only: no tick loop, no save timer
//! (ADR-0001 §1). Region state and periodic ticks arrive with I2/I3; the drain
//! runs on this task and holds no lock across `await` because `run_tick` is
//! synchronous.

use horizon_core::RegionId;
use horizon_region::{RegionHandle, RegionMetrics, Scheduler, TickReport};
use std::time::{Duration, Instant};
use thiserror::Error;
use tokio::sync::watch;

/// Upper bound on ticks spent draining one region at shutdown. The per-region
/// queue is bounded and `run_tick` never schedules work for the current tick, so
/// a drain always terminates; this cap is a second belt.
pub const MAX_DRAIN_TICKS: usize = 1024;

#[derive(Debug, Error)]
pub enum RegionError {
    #[error("region actor task failed: {0}")]
    Task(String),
}

/// One region's queue handle plus the scheduler it posts through. Cloneable and
/// cheap; carries no world state in I0.
#[derive(Clone)]
pub struct RegionRuntime {
    id: RegionId,
    handle: RegionHandle,
    scheduler: Scheduler,
}

impl RegionRuntime {
    pub fn id(&self) -> RegionId {
        self.id
    }

    pub fn handle(&self) -> &RegionHandle {
        &self.handle
    }

    pub fn metrics(&self) -> RegionMetrics {
        self.handle.metrics()
    }

    pub fn queue_depth(&self) -> usize {
        self.handle.queue_depth()
    }

    /// Runs one tick of this region's queue. Synchronous by design: no lock is
    /// held across an `await` because there is no `await` inside.
    pub fn run_tick(&self) -> TickReport {
        self.handle.run_tick(self.scheduler.clone())
    }
}

/// What one region's actor task did before it returned.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RegionReport {
    pub region: RegionId,
    pub drained_tasks: usize,
    pub remaining: usize,
}

/// The single scheduler set for this process.
#[derive(Clone)]
pub struct RegionSet {
    scheduler: Scheduler,
    runtimes: Vec<RegionRuntime>,
    drain_deadline: Duration,
}

impl RegionSet {
    /// Builds the set for exactly the configured ids. No id is invented: an
    /// empty list is a legal (N = 0) set.
    pub fn build(ids: &[RegionId], max_queue_per_region: usize, drain_deadline: Duration) -> Self {
        let scheduler = Scheduler::new(ids.iter().copied(), max_queue_per_region);
        let runtimes = scheduler
            .region_ids()
            .filter_map(|id| {
                scheduler.region(id).map(|handle| RegionRuntime {
                    id,
                    handle: handle.clone(),
                    scheduler: scheduler.clone(),
                })
            })
            .collect();
        Self {
            scheduler,
            runtimes,
            drain_deadline,
        }
    }

    pub fn scheduler(&self) -> &Scheduler {
        &self.scheduler
    }

    pub fn ids(&self) -> Vec<RegionId> {
        self.runtimes.iter().map(|runtime| runtime.id).collect()
    }

    pub fn region(&self, id: RegionId) -> Option<&RegionRuntime> {
        self.runtimes.iter().find(|runtime| runtime.id == id)
    }

    pub fn len(&self) -> usize {
        self.runtimes.len()
    }

    pub fn is_empty(&self) -> bool {
        self.runtimes.is_empty()
    }

    /// Spawns one actor task per region and waits for every one of them.
    ///
    /// Each actor waits for the shutdown broadcast, then drains its **own**
    /// queue up to the drain deadline and reports what it did.
    pub async fn run(
        self,
        shutdown: watch::Receiver<bool>,
    ) -> Result<Vec<RegionReport>, RegionError> {
        let mut tasks = Vec::with_capacity(self.runtimes.len());
        for runtime in &self.runtimes {
            let runtime = runtime.clone();
            let mut shutdown = shutdown.clone();
            let deadline = self.drain_deadline;
            tasks.push(tokio::spawn(async move {
                region_actor(runtime, &mut shutdown, deadline).await
            }));
        }
        let mut reports = Vec::with_capacity(tasks.len());
        for task in tasks {
            let report = task
                .await
                .map_err(|error| RegionError::Task(error.to_string()))?;
            reports.push(report);
        }
        Ok(reports)
    }
}

/// One region actor. I0 has no tick loop (ADR-0001 §1): it waits for the
/// shutdown broadcast and then drains its queue.
async fn region_actor(
    runtime: RegionRuntime,
    shutdown: &mut watch::Receiver<bool>,
    deadline: Duration,
) -> RegionReport {
    while !*shutdown.borrow_and_update() {
        if shutdown.changed().await.is_err() {
            break;
        }
    }
    let started = Instant::now();
    let mut drained = 0usize;
    let mut remaining = runtime.queue_depth();
    for _ in 0..MAX_DRAIN_TICKS {
        if started.elapsed() >= deadline {
            break;
        }
        let report = runtime.run_tick();
        drained += report.executed;
        remaining = report.remaining;
        if report.executed == 0 && remaining == 0 {
            break;
        }
    }
    RegionReport {
        region: runtime.id,
        drained_tasks: drained,
        remaining,
    }
}
