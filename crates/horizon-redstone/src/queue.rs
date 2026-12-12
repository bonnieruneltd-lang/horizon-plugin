use crate::block::Block;
use horizon_core::config::BoundaryPolicy;
use horizon_core::{region_of_block, BlockPos, Direction};
use std::collections::{BTreeMap, BTreeSet};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PushResult {
    Inserted,
    Duplicate,
    Spilled,
}

/// Vanilla-ordered dedupe queue with depth cap, budget and spill.
#[derive(Debug)]
pub struct UpdateQueue {
    entries: BTreeMap<(u32, u64), BlockPos>,
    seen: BTreeSet<BlockPos>,
    next_sequence: u64,
    budget: u64,
    depth_cap: u32,
    spilled: Vec<(u32, BlockPos)>,
    dispatched: u64,
    deduped: u64,
    spilled_count: u64,
    max_depth: u32,
    depth_limit_hits: u64,
    regions_x: Option<u32>,
    boundary_policy: BoundaryPolicy,
    deferred: Vec<(u32, BlockPos)>,
    denied: u64,
}

impl UpdateQueue {
    pub fn new(budget: u64, depth_cap: u32) -> Self {
        Self {
            entries: BTreeMap::new(),
            seen: BTreeSet::new(),
            next_sequence: 0,
            budget,
            depth_cap,
            spilled: Vec::new(),
            dispatched: 0,
            deduped: 0,
            spilled_count: 0,
            max_depth: 0,
            depth_limit_hits: 0,
            regions_x: None,
            boundary_policy: BoundaryPolicy::Defer,
            deferred: Vec::new(),
            denied: 0,
        }
    }

    /// Enables region-boundary handling for queue expansion.
    pub fn with_boundary(mut self, regions_x: u32, policy: BoundaryPolicy) -> Self {
        self.regions_x = Some(regions_x);
        self.boundary_policy = policy;
        self
    }

    pub fn push(&mut self, pos: BlockPos, depth: u32) -> PushResult {
        let mut depth = depth;
        if depth > self.depth_cap {
            depth = self.depth_cap;
            self.depth_limit_hits += 1;
        }
        self.max_depth = self.max_depth.max(depth);
        if !self.seen.insert(pos) {
            self.deduped += 1;
            return PushResult::Duplicate;
        }
        if self.entries.len() as u64 >= self.budget {
            self.spilled.push((depth, pos));
            self.spilled_count += 1;
            return PushResult::Spilled;
        }
        self.entries.insert((depth, self.next_sequence), pos);
        self.next_sequence += 1;
        PushResult::Inserted
    }

    pub fn pop(&mut self) -> Option<(BlockPos, u32)> {
        let (key, pos) = self.entries.pop_first()?;
        self.dispatched += 1;
        Some((pos, key.0))
    }

    pub fn len(&self) -> usize {
        self.entries.len()
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    pub fn take_spilled(&mut self) -> Vec<(u32, BlockPos)> {
        std::mem::take(&mut self.spilled)
    }

    pub fn spilled_count(&self) -> u64 {
        self.spilled_count
    }

    pub fn dispatched(&self) -> u64 {
        self.dispatched
    }

    pub fn deduped(&self) -> u64 {
        self.deduped
    }

    pub fn max_depth(&self) -> u32 {
        self.max_depth
    }

    pub fn depth_limit_hits(&self) -> u64 {
        self.depth_limit_hits
    }

    pub fn take_deferred(&mut self) -> Vec<(u32, BlockPos)> {
        std::mem::take(&mut self.deferred)
    }

    pub fn denied(&self) -> u64 {
        self.denied
    }

    /// Drains the queue, expanding through connected dust in vanilla order
    /// (N, E, S, W, DOWN, UP). Returns every dispatched position in order.
    pub fn drain_dust(&mut self, blocks: &BTreeMap<BlockPos, Block>) -> Vec<BlockPos> {
        let mut dispatched = Vec::new();
        while let Some((pos, depth)) = self.pop() {
            dispatched.push(pos);
            if depth >= self.depth_cap {
                continue;
            }
            for direction in Direction::EXPANSION_ORDER {
                let neighbour = pos.offset(direction);
                if !blocks.get(&neighbour).is_some_and(Block::is_dust) {
                    continue;
                }
                if let Some(regions_x) = self.regions_x {
                    let source = region_of_block(pos.x, pos.z, regions_x);
                    let target = region_of_block(neighbour.x, neighbour.z, regions_x);
                    if source != target {
                        match self.boundary_policy {
                            BoundaryPolicy::Lock => {}
                            BoundaryPolicy::Defer => {
                                if self.seen.insert(neighbour) {
                                    self.deferred.push((depth + 1, neighbour));
                                }
                                continue;
                            }
                            BoundaryPolicy::Deny => {
                                self.denied += 1;
                                self.seen.insert(neighbour);
                                continue;
                            }
                        }
                    }
                }
                self.push(neighbour, depth + 1);
            }
        }
        dispatched
    }
}
