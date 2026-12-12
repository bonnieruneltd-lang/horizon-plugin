//! Regionised scheduling primitives.
//!
//! Each region owns its queue behind its own mutex; there is no global
//! mutable queue. Cross-region work is posted into the target region's queue
//! and runs at that region's next tick. Locks covering several regions are
//! acquired in ascending `RegionId` order (see [`RegionLocks`]).

use horizon_core::RegionId;
use std::cmp::Ordering;
use std::collections::{BTreeMap, BinaryHeap, HashMap};
use std::sync::{Arc, Mutex, MutexGuard};

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum TaskPriority {
    High = 0,
    Normal = 1,
    Low = 2,
}

pub type TaskFn = Box<dyn FnOnce(&mut RegionCtx) + Send + 'static>;

struct Task {
    due_tick: u64,
    priority: TaskPriority,
    seq: u64,
    run: TaskFn,
}

impl PartialEq for Task {
    fn eq(&self, other: &Self) -> bool {
        self.due_tick == other.due_tick && self.priority == other.priority && self.seq == other.seq
    }
}
impl Eq for Task {}
impl PartialOrd for Task {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}
impl Ord for Task {
    fn cmp(&self, other: &Self) -> Ordering {
        // BinaryHeap is a max-heap; invert so lower keys pop first.
        other
            .due_tick
            .cmp(&self.due_tick)
            .then_with(|| other.priority.cmp(&self.priority))
            .then_with(|| other.seq.cmp(&self.seq))
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct RegionMetrics {
    pub posted: u64,
    pub executed: u64,
    pub rejected: u64,
    pub max_queue_depth: usize,
    pub ticks: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Backpressure {
    pub region: RegionId,
    pub depth: usize,
    pub max: usize,
}

impl std::fmt::Display for Backpressure {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "region {} queue full: depth {} >= max {}",
            self.region, self.depth, self.max
        )
    }
}

impl std::error::Error for Backpressure {}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TickReport {
    pub region: RegionId,
    pub tick: u64,
    pub executed: usize,
    pub remaining: usize,
}

struct RegionInner {
    tick: u64,
    heap: BinaryHeap<Task>,
    metrics: RegionMetrics,
    next_seq: u64,
}

/// Handle to one region's queue. Cloneable; all access is behind the region's
/// own lock.
#[derive(Clone)]
pub struct RegionHandle {
    id: RegionId,
    max_queue: usize,
    inner: Arc<Mutex<RegionInner>>,
}

impl RegionHandle {
    pub fn new(id: RegionId, max_queue: usize) -> Self {
        Self {
            id,
            max_queue: max_queue.max(1),
            inner: Arc::new(Mutex::new(RegionInner {
                tick: 0,
                heap: BinaryHeap::new(),
                metrics: RegionMetrics::default(),
                next_seq: 0,
            })),
        }
    }

    pub fn id(&self) -> RegionId {
        self.id
    }

    pub fn current_tick(&self) -> u64 {
        self.lock().tick
    }

    pub fn metrics(&self) -> RegionMetrics {
        self.lock().metrics
    }

    pub fn queue_depth(&self) -> usize {
        self.lock().heap.len()
    }

    /// Posts a task to run after `delay_ticks` (0 = next tick).
    pub fn post(
        &self,
        delay_ticks: u64,
        priority: TaskPriority,
        task: impl FnOnce(&mut RegionCtx) + Send + 'static,
    ) -> Result<u64, Backpressure> {
        let mut inner = self.lock();
        let depth = inner.heap.len();
        if depth >= self.max_queue {
            inner.metrics.rejected += 1;
            return Err(Backpressure {
                region: self.id,
                depth,
                max: self.max_queue,
            });
        }
        let due_tick = inner.tick + 1 + delay_ticks;
        let seq = inner.next_seq;
        inner.next_seq += 1;
        inner.heap.push(Task {
            due_tick,
            priority,
            seq,
            run: Box::new(task),
        });
        inner.metrics.posted += 1;
        inner.metrics.max_queue_depth = inner.metrics.max_queue_depth.max(inner.heap.len());
        Ok(seq)
    }

    /// Runs everything due at the region's next tick. Tasks posted during this
    /// call are scheduled for a later tick, so a tick always terminates.
    pub fn run_tick(&self, scheduler: Scheduler) -> TickReport {
        let mut inner = self.lock();
        inner.tick += 1;
        let tick = inner.tick;
        let mut due = Vec::new();
        while inner.heap.peek().is_some_and(|task| task.due_tick <= tick) {
            due.push(inner.heap.pop().expect("peeked"));
        }
        due.sort_by(|a, b| {
            a.due_tick
                .cmp(&b.due_tick)
                .then_with(|| a.priority.cmp(&b.priority))
                .then_with(|| a.seq.cmp(&b.seq))
        });
        let executed = due.len();
        inner.metrics.executed += executed as u64;
        inner.metrics.ticks += 1;
        let remaining = inner.heap.len();
        drop(inner);

        for task in due {
            let mut ctx = RegionCtx {
                region: self.id,
                tick,
                scheduler: scheduler.clone(),
            };
            (task.run)(&mut ctx);
        }
        TickReport {
            region: self.id,
            tick,
            executed,
            remaining,
        }
    }

    fn lock(&self) -> MutexGuard<'_, RegionInner> {
        self.inner.lock().expect("region queue poisoned")
    }
}

/// Context handed to a running task. Allows posting to any region, including
/// its own, without holding the current region's queue lock.
#[derive(Clone)]
pub struct RegionCtx {
    pub region: RegionId,
    pub tick: u64,
    scheduler: Scheduler,
}

impl RegionCtx {
    pub fn post(
        &self,
        target: RegionId,
        delay_ticks: u64,
        priority: TaskPriority,
        task: impl FnOnce(&mut RegionCtx) + Send + 'static,
    ) -> Result<u64, Backpressure> {
        self.scheduler
            .region(target)
            .ok_or(Backpressure {
                region: target,
                depth: 0,
                max: 0,
            })?
            .post(delay_ticks, priority, task)
    }

    pub fn post_local(
        &self,
        delay_ticks: u64,
        task: impl FnOnce(&mut RegionCtx) + Send + 'static,
    ) -> Result<u64, Backpressure> {
        self.post(self.region, delay_ticks, TaskPriority::Normal, task)
    }
}

/// A fixed set of region handles. Cheap to clone; contains no mutable state of
/// its own.
#[derive(Clone)]
pub struct Scheduler {
    regions: Arc<BTreeMap<RegionId, RegionHandle>>,
}

impl Scheduler {
    pub fn new(
        region_ids: impl IntoIterator<Item = RegionId>,
        max_queue_per_region: usize,
    ) -> Self {
        let regions = region_ids
            .into_iter()
            .map(|id| (id, RegionHandle::new(id, max_queue_per_region)))
            .collect();
        Self {
            regions: Arc::new(regions),
        }
    }

    pub fn region(&self, id: RegionId) -> Option<&RegionHandle> {
        self.regions.get(&id)
    }

    pub fn region_ids(&self) -> impl Iterator<Item = RegionId> + '_ {
        self.regions.keys().copied()
    }

    pub fn post(
        &self,
        region: RegionId,
        delay_ticks: u64,
        priority: TaskPriority,
        task: impl FnOnce(&mut RegionCtx) + Send + 'static,
    ) -> Result<u64, Backpressure> {
        self.region(region)
            .ok_or(Backpressure {
                region,
                depth: 0,
                max: 0,
            })?
            .post(delay_ticks, priority, task)
    }

    pub fn run_tick(&self, region: RegionId) -> Option<TickReport> {
        self.region(region)
            .map(|handle| handle.run_tick(self.clone()))
    }

    pub fn metrics(&self) -> BTreeMap<RegionId, RegionMetrics> {
        self.regions
            .iter()
            .map(|(id, handle)| (*id, handle.metrics()))
            .collect()
    }
}

/// A set of per-region values whose locks must be taken in ascending
/// `RegionId` order. `with_two` enforces that ordering internally, so callers
/// cannot accidentally deadlock.
pub struct RegionLocks<T> {
    locks: BTreeMap<RegionId, Mutex<T>>,
}

impl<T> RegionLocks<T> {
    pub fn new(ids: impl IntoIterator<Item = RegionId>, make: impl Fn(RegionId) -> T) -> Self {
        Self {
            locks: ids
                .into_iter()
                .map(|id| (id, Mutex::new(make(id))))
                .collect(),
        }
    }

    pub fn with_one<R>(&self, region: RegionId, f: impl FnOnce(&mut T) -> R) -> Option<R> {
        let mut guard = self
            .locks
            .get(&region)?
            .lock()
            .expect("region lock poisoned");
        Some(f(&mut guard))
    }

    /// Locks two regions in ascending id order. Returns `None` if a region is
    /// unknown or the ids are equal (a same-region path must use `with_one`).
    pub fn with_two<R>(
        &self,
        a: RegionId,
        b: RegionId,
        f: impl FnOnce(RegionId, &mut T, RegionId, &mut T) -> R,
    ) -> Option<R> {
        if a == b {
            return None;
        }
        let (first, second) = if a < b { (a, b) } else { (b, a) };
        let mut first_guard = self
            .locks
            .get(&first)?
            .lock()
            .expect("region lock poisoned");
        let mut second_guard = self
            .locks
            .get(&second)?
            .lock()
            .expect("region lock poisoned");
        Some(f(first, &mut first_guard, second, &mut second_guard))
    }

    pub fn with_regions<R>(
        &self,
        regions: &[RegionId],
        f: impl FnOnce(&mut [(&RegionId, &mut T)]) -> R,
    ) -> Option<R> {
        let mut sorted: Vec<RegionId> = regions.to_vec();
        sorted.sort_unstable();
        sorted.dedup();
        let mut guards = Vec::with_capacity(sorted.len());
        for id in &sorted {
            guards.push((
                id,
                self.locks.get(id)?.lock().expect("region lock poisoned"),
            ));
        }
        let mut refs: Vec<(&RegionId, &mut T)> = guards
            .iter_mut()
            .map(|(id, guard)| (&**id, &mut **guard))
            .collect();
        Some(f(&mut refs))
    }

    pub fn ids(&self) -> impl Iterator<Item = RegionId> + '_ {
        self.locks.keys().copied()
    }
}

/// Runs every region for `ticks` ticks, region order, and returns executed
/// counts. Test/benchmark helper.
pub fn run_ticks(scheduler: &Scheduler, ticks: u64) -> HashMap<RegionId, u64> {
    for _ in 0..ticks {
        for id in scheduler.region_ids() {
            scheduler.run_tick(id);
        }
    }
    scheduler
        .metrics()
        .into_iter()
        .map(|(id, metrics)| (id, metrics.executed))
        .collect()
}
