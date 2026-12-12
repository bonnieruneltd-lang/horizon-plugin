use crate::block::Block;
use crate::comparator::{self, ComparatorMode, ComparatorSettings};
use crate::networks::WireNets;
use crate::queue::UpdateQueue;
use horizon_core::{BlockPos, Direction};
use std::collections::{BTreeMap, BTreeSet, VecDeque};

#[derive(Debug, Clone, Default)]
pub struct EngineMetrics {
    pub ticks: u64,
    pub steps: u64,
    pub dispatches: u64,
    pub deduped: u64,
    pub spilled: u64,
    pub max_queue_depth: usize,
    pub network_rebuilds: u64,
    pub boundary_deferred: u64,
    pub boundary_denied: u64,
    pub hotspot: BTreeMap<BlockPos, u64>,
}

pub trait RedstoneEngine {
    fn set_block(&mut self, pos: BlockPos, block: Block);
    fn block(&self, pos: BlockPos) -> Block;
    fn tick(&mut self);
    fn tick_count(&self) -> u64;
    fn metrics(&self) -> &EngineMetrics;
    fn blocks(&self) -> &BTreeMap<BlockPos, Block>;
    fn hotspots(&self, limit: usize) -> Vec<(BlockPos, u64)>;
}

struct State {
    blocks: BTreeMap<BlockPos, Block>,
    devices: BTreeSet<BlockPos>,
    tick: u64,
    metrics: EngineMetrics,
    depth_cap: u32,
    comparators: ComparatorSettings,
}

impl State {
    fn new(depth_cap: u32) -> Self {
        Self {
            blocks: BTreeMap::new(),
            devices: BTreeSet::new(),
            tick: 0,
            metrics: EngineMetrics::default(),
            depth_cap,
            comparators: ComparatorSettings::default(),
        }
    }

    fn is_device_block(&self, block: &Block) -> bool {
        block.is_device() && (self.comparators.enabled || !block.is_comparator())
    }

    /// Turns comparator semantics on or off and rebuilds the device index, so a
    /// disabled comparator is treated exactly like a solid block.
    fn set_comparators(&mut self, settings: ComparatorSettings) {
        self.comparators = settings;
        let devices: BTreeSet<BlockPos> = self
            .blocks
            .iter()
            .filter(|(_, block)| self.is_device_block(block))
            .map(|(pos, _)| *pos)
            .collect();
        self.devices = devices;
    }

    fn set_block(&mut self, pos: BlockPos, block: Block) -> bool {
        let old = self.blocks.insert(pos, block.clone());
        if self.is_device_block(&block) {
            self.devices.insert(pos);
        } else {
            self.devices.remove(&pos);
        }
        old.is_some_and(|old| old.is_dust()) != block.is_dust()
    }

    fn process_due(&mut self, positions: &[BlockPos]) -> Vec<BlockPos> {
        let mut changed = Vec::new();
        for pos in positions {
            let tick = self.tick;
            let Some(block) = self.blocks.get(pos).cloned() else {
                continue;
            };
            match block {
                Block::Repeater {
                    facing,
                    delay,
                    powered,
                    pending: Some((due, target)),
                } if due <= tick => {
                    self.blocks.insert(
                        *pos,
                        Block::Repeater {
                            facing,
                            delay,
                            powered: target,
                            pending: None,
                        },
                    );
                    if target != powered {
                        changed.push(*pos);
                    }
                }
                Block::Repeater { .. } => {}
                Block::Comparator {
                    facing,
                    mode,
                    powered,
                    pending: Some((due, target)),
                } if due <= tick && self.comparators.enabled => {
                    self.blocks.insert(
                        *pos,
                        Block::Comparator {
                            facing,
                            mode,
                            powered: target,
                            pending: None,
                        },
                    );
                    if target != powered {
                        changed.push(*pos);
                    }
                }
                Block::Comparator { .. } => {}
                Block::Observer {
                    facing,
                    pulse_until,
                    pending,
                    last_front,
                } => {
                    if let Some(due) = pending {
                        if due <= tick {
                            self.blocks.insert(
                                *pos,
                                Block::Observer {
                                    facing,
                                    pulse_until: tick + 1,
                                    pending: None,
                                    last_front,
                                },
                            );
                            changed.push(*pos);
                        } else if pulse_until != 0 && pulse_until <= tick {
                            self.blocks.insert(
                                *pos,
                                Block::Observer {
                                    facing,
                                    pulse_until: 0,
                                    pending,
                                    last_front,
                                },
                            );
                            changed.push(*pos);
                        }
                    } else if pulse_until != 0 && pulse_until <= tick {
                        self.blocks.insert(
                            *pos,
                            Block::Observer {
                                facing,
                                pulse_until: 0,
                                pending,
                                last_front,
                            },
                        );
                        changed.push(*pos);
                    }
                }
                _ => {}
            }
        }
        changed
    }

    fn update_devices(&mut self, positions: &[BlockPos]) -> Vec<BlockPos> {
        let mut changed = Vec::new();
        for pos in positions {
            let Some(block) = self.blocks.get(pos).cloned() else {
                continue;
            };
            match block {
                Block::Torch { lit, input } => {
                    let input_power = self.input_power(pos.offset(input));
                    let next = input_power == 0;
                    if next != lit {
                        self.blocks.insert(*pos, Block::Torch { lit: next, input });
                        changed.push(*pos);
                    }
                }
                Block::Repeater {
                    facing,
                    delay,
                    powered,
                    pending,
                } => {
                    if pending.is_none() {
                        let input = self.input_power(pos.offset(facing.opposite())) > 0;
                        if input != powered {
                            self.blocks.insert(
                                *pos,
                                Block::Repeater {
                                    facing,
                                    delay,
                                    powered,
                                    pending: Some((self.tick + u64::from(delay.max(1)), input)),
                                },
                            );
                        }
                    }
                }
                Block::Observer {
                    facing,
                    pulse_until,
                    pending,
                    last_front,
                } => {
                    if pulse_until != 0 && pulse_until <= self.tick {
                        self.blocks.insert(
                            *pos,
                            Block::Observer {
                                facing,
                                pulse_until: 0,
                                pending,
                                last_front,
                            },
                        );
                        changed.push(*pos);
                    }
                    let front = self
                        .blocks
                        .get(&pos.offset(facing))
                        .cloned()
                        .unwrap_or(Block::Air)
                        .signature();
                    if last_front != Some(front) {
                        self.blocks.insert(
                            *pos,
                            Block::Observer {
                                facing,
                                pulse_until,
                                pending: pending.or(Some(self.tick + 1)),
                                last_front: Some(front),
                            },
                        );
                    }
                }
                Block::Comparator {
                    facing,
                    mode,
                    powered,
                    pending: None,
                } if self.comparators.enabled => {
                    let target = self.comparator_output(*pos, facing, mode, 0) > 0;
                    if target != powered {
                        self.blocks.insert(
                            *pos,
                            Block::Comparator {
                                facing,
                                mode,
                                powered,
                                pending: Some((self.tick + comparator::DELAY_TICKS, target)),
                            },
                        );
                    }
                }
                _ => {}
            }
        }
        changed
    }

    fn input_power(&self, pos: BlockPos) -> u8 {
        self.input_power_at(pos, 0)
    }

    /// Strength arriving at `pos` from the block model. Comparators are read
    /// recursively (their analogue output is derived from live inputs), bounded
    /// by `comparator::MAX_READ_DEPTH` so feedback loops terminate.
    fn input_power_at(&self, pos: BlockPos, depth: u8) -> u8 {
        match self.blocks.get(&pos) {
            Some(Block::Dust { power }) => *power,
            Some(Block::Lever { on: true }) => 15,
            Some(Block::Comparator {
                facing,
                mode,
                powered: true,
                ..
            }) if self.comparators.enabled && depth < comparator::MAX_READ_DEPTH => {
                self.comparator_output(pos, *facing, *mode, depth + 1)
            }
            _ => 0,
        }
    }

    /// Signal strength a comparator at `pos` emits, from its live inputs:
    /// rear input plus the strongest of the two side inputs.
    fn comparator_output(
        &self,
        pos: BlockPos,
        facing: Direction,
        mode: ComparatorMode,
        depth: u8,
    ) -> u8 {
        let rear = self.input_power_at(pos.offset(facing.opposite()), depth);
        let [left, right] = comparator::sides(facing);
        let side = self
            .input_power_at(pos.offset(left), depth)
            .max(self.input_power_at(pos.offset(right), depth));
        comparator::output(mode, rear, side)
    }

    fn source_positions(&self) -> Vec<BlockPos> {
        self.devices.iter().copied().collect()
    }

    /// Dust positions a block drives, with the strength it seeds them at.
    fn emitted_dust(&self, pos: BlockPos, block: &Block) -> Vec<(BlockPos, u8)> {
        let mut out = Vec::new();
        match block {
            Block::Lever { on: true } => {
                out.extend(Direction::EXPANSION_ORDER.map(|dir| (pos.offset(dir), 15)));
            }
            Block::Torch { lit: true, input } => {
                out.extend(
                    Direction::EXPANSION_ORDER
                        .into_iter()
                        .filter(|dir| dir != input)
                        .map(|dir| (pos.offset(dir), 15)),
                );
            }
            Block::Repeater {
                facing,
                powered: true,
                ..
            } => out.push((pos.offset(*facing), 15)),
            Block::Observer {
                facing,
                pulse_until,
                ..
            } if *pulse_until > self.tick => out.push((pos.offset(facing.opposite()), 15)),
            Block::Comparator {
                facing,
                mode,
                powered: true,
                ..
            } if self.comparators.enabled => {
                let strength = self.comparator_output(pos, *facing, *mode, 0);
                if strength > 0 {
                    out.push((pos.offset(*facing), strength));
                }
            }
            _ => {}
        }
        out
    }

    fn recompute_dust(
        &mut self,
        sources: &[BlockPos],
        scope: Option<&BTreeSet<BlockPos>>,
    ) -> Vec<BlockPos> {
        let mut power: BTreeMap<BlockPos, u8> = BTreeMap::new();
        for source in sources {
            let Some(block) = self.blocks.get(source).cloned() else {
                continue;
            };
            for (candidate, strength) in self.emitted_dust(*source, &block) {
                if strength == 0 {
                    continue;
                }
                if !self.blocks.get(&candidate).is_some_and(Block::is_dust) {
                    continue;
                }
                if scope.is_some_and(|scope| !scope.contains(&candidate)) {
                    continue;
                }
                power
                    .entry(candidate)
                    .and_modify(|value| *value = (*value).max(strength))
                    .or_insert(strength);
            }
        }
        let mut queue: VecDeque<BlockPos> = power.keys().copied().collect();
        while let Some(pos) = queue.pop_front() {
            let current = power.get(&pos).copied().unwrap_or(0);
            if current <= 1 {
                continue;
            }
            for direction in Direction::EXPANSION_ORDER {
                let neighbour = pos.offset(direction);
                if !self.blocks.get(&neighbour).is_some_and(Block::is_dust) {
                    continue;
                }
                if scope.is_some_and(|scope| !scope.contains(&neighbour)) {
                    continue;
                }
                let next = current - 1;
                if next > power.get(&neighbour).copied().unwrap_or(0) {
                    power.insert(neighbour, next);
                    queue.push_back(neighbour);
                }
            }
        }

        let targets: Vec<BlockPos> = match scope {
            Some(scope) => scope.iter().copied().collect(),
            None => self
                .blocks
                .iter()
                .filter(|(_, block)| block.is_dust())
                .map(|(pos, _)| *pos)
                .collect(),
        };
        self.metrics.steps = self.metrics.steps.saturating_add(targets.len() as u64);
        let mut changed = Vec::new();
        for pos in targets {
            let next = power.get(&pos).copied().unwrap_or(0).min(15);
            let old = match self.blocks.get(&pos) {
                Some(Block::Dust { power }) => *power,
                _ => continue,
            };
            if old != next {
                self.blocks.insert(pos, Block::dust(next));
                changed.push(pos);
            }
            *self.metrics.hotspot.entry(pos).or_insert(0) += 1;
        }
        changed
    }
}

pub struct ReferenceEngine {
    state: State,
}

impl ReferenceEngine {
    pub fn new(depth_cap: u32) -> Self {
        Self {
            state: State::new(depth_cap),
        }
    }

    /// Enables or disables comparator semantics (disabled by default).
    pub fn with_comparators(mut self, settings: ComparatorSettings) -> Self {
        self.state.set_comparators(settings);
        self
    }

    pub fn from_config(settings: &horizon_core::config::Redstone) -> Self {
        Self::new(settings.update_depth)
    }
}

impl RedstoneEngine for ReferenceEngine {
    fn set_block(&mut self, pos: BlockPos, block: Block) {
        self.state.set_block(pos, block);
    }

    fn block(&self, pos: BlockPos) -> Block {
        self.state.blocks.get(&pos).cloned().unwrap_or(Block::Air)
    }

    fn tick(&mut self) {
        self.state.tick += 1;
        self.state.metrics.ticks += 1;
        let all: Vec<BlockPos> = self.state.blocks.keys().copied().collect();
        // Reference scans every block for due events, devices and sources, and
        // every wire every tick.
        self.state.metrics.steps = self
            .state
            .metrics
            .steps
            .saturating_add(all.len() as u64 * 3);
        let mut changed = self.state.process_due(&all);
        changed.extend(self.state.update_devices(&all));
        let sources = all;
        self.state.recompute_dust(&sources, None);
    }

    fn tick_count(&self) -> u64 {
        self.state.tick
    }

    fn metrics(&self) -> &EngineMetrics {
        &self.state.metrics
    }

    fn blocks(&self) -> &BTreeMap<BlockPos, Block> {
        &self.state.blocks
    }

    fn hotspots(&self, limit: usize) -> Vec<(BlockPos, u64)> {
        hotspot(&self.state.metrics, limit)
    }
}

pub struct FastEngine {
    state: State,
    nets: WireNets,
    pending: Vec<BlockPos>,
    spilled: Vec<(u32, BlockPos)>,
    deferred: Vec<(u32, BlockPos)>,
    initial: bool,
    budget: u64,
    regions_x: Option<u32>,
    boundary_policy: horizon_core::config::BoundaryPolicy,
}

impl FastEngine {
    pub fn new(budget: u64, depth_cap: u32) -> Self {
        Self {
            state: State::new(depth_cap),
            nets: WireNets::new(),
            pending: Vec::new(),
            spilled: Vec::new(),
            deferred: Vec::new(),
            initial: true,
            budget: budget.max(1),
            regions_x: None,
            boundary_policy: horizon_core::config::BoundaryPolicy::Defer,
        }
    }

    /// Enables region-boundary handling for generated updates.
    pub fn with_boundary(
        mut self,
        regions_x: u32,
        policy: horizon_core::config::BoundaryPolicy,
    ) -> Self {
        self.regions_x = Some(regions_x);
        self.boundary_policy = policy;
        self.nets.set_regions(regions_x);
        self
    }

    /// Enables or disables comparator semantics (disabled by default).
    pub fn with_comparators(mut self, settings: ComparatorSettings) -> Self {
        self.state.set_comparators(settings);
        self
    }

    pub fn net_count(&self) -> usize {
        self.nets.net_count()
    }

    /// Dust networks read by an enabled comparator (rear and sides, plus the
    /// output side, which is harmless and simpler). Recomputed every tick so a
    /// pure strength change is seen on the same tick as the reference engine.
    fn comparator_adjacent_nets(&self) -> BTreeSet<u32> {
        let mut nets = BTreeSet::new();
        if !self.state.comparators.enabled {
            return nets;
        }
        for pos in &self.state.devices {
            if !matches!(self.state.blocks.get(pos), Some(Block::Comparator { .. })) {
                continue;
            }
            for direction in Direction::EXPANSION_ORDER {
                let neighbour = pos.offset(direction);
                if self
                    .state
                    .blocks
                    .get(&neighbour)
                    .is_some_and(Block::is_dust)
                {
                    if let Some(net) = self.nets.net_for(neighbour) {
                        nets.insert(net);
                    }
                }
            }
        }
        nets
    }

    pub fn from_config(settings: &horizon_core::config::Redstone) -> Self {
        Self::new(settings.per_region_tick_budget, settings.update_depth)
    }
}

impl RedstoneEngine for FastEngine {
    fn set_block(&mut self, pos: BlockPos, block: Block) {
        if self.state.set_block(pos, block) {
            self.nets.mark_topology_dirty();
        }
        self.pending.push(pos);
    }

    fn block(&self, pos: BlockPos) -> Block {
        self.state.blocks.get(&pos).cloned().unwrap_or(Block::Air)
    }

    fn tick(&mut self) {
        self.state.tick += 1;
        self.state.metrics.ticks += 1;

        let devices: Vec<BlockPos> = self.state.devices.iter().copied().collect();
        self.state.metrics.steps = self
            .state
            .metrics
            .steps
            .saturating_add(devices.len() as u64 * 2);

        let mut changed = self.state.process_due(&devices);
        changed.extend(self.state.update_devices(&devices));
        self.nets.ensure(&self.state.blocks);

        let mut queue = UpdateQueue::new(self.budget, self.state.depth_cap);
        if let Some(regions_x) = self.regions_x {
            queue = queue.with_boundary(regions_x, self.boundary_policy);
        }
        let spilled = std::mem::take(&mut self.spilled);
        for (depth, pos) in spilled {
            queue.push(pos, depth);
        }
        for (depth, pos) in std::mem::take(&mut self.deferred) {
            queue.push(pos, depth);
        }
        for pos in self.pending.drain(..).chain(changed) {
            queue.push(pos, 0);
        }

        let dirty_nets: BTreeSet<u32> = if self.initial {
            (0..self.nets.net_count() as u32).collect()
        } else {
            let dispatched = queue.drain_dust(&self.state.blocks);
            self.deferred = queue.take_deferred();
            self.state.metrics.boundary_deferred = self
                .state
                .metrics
                .boundary_deferred
                .saturating_add(self.deferred.len() as u64);
            self.state.metrics.boundary_denied = self
                .state
                .metrics
                .boundary_denied
                .saturating_add(queue.denied());
            let mut dirty = self.nets.nets_for(dispatched, &self.state.blocks);
            // A comparator's analogue output is derived from live inputs, so a
            // strength change can happen without any latch/dispatch. Recompute
            // every dust net adjacent to a comparator each tick (a small, bounded
            // set) so both engines read the same committed inputs at every tick.
            dirty.extend(self.comparator_adjacent_nets());
            dirty
        };
        self.state.metrics.dispatches = self
            .state
            .metrics
            .dispatches
            .saturating_add(queue.dispatched());
        self.state.metrics.deduped = self.state.metrics.deduped.saturating_add(queue.deduped());
        self.state.metrics.spilled = self
            .state
            .metrics
            .spilled
            .saturating_add(queue.spilled_count());
        self.state.metrics.max_queue_depth = self.state.metrics.max_queue_depth.max(queue.len());

        if !dirty_nets.is_empty() {
            let mut scope: BTreeSet<BlockPos> = BTreeSet::new();
            for net in &dirty_nets {
                scope.extend(self.nets.positions(*net).iter().copied());
            }
            let sources = self.state.source_positions();
            self.state.metrics.steps = self
                .state
                .metrics
                .steps
                .saturating_add(sources.len() as u64);
            self.state.recompute_dust(&sources, Some(&scope));
        }
        self.spilled = queue.take_spilled();
        self.initial = false;
        self.state.metrics.network_rebuilds = self.nets.rebuilds();
    }

    fn tick_count(&self) -> u64 {
        self.state.tick
    }

    fn metrics(&self) -> &EngineMetrics {
        &self.state.metrics
    }

    fn blocks(&self) -> &BTreeMap<BlockPos, Block> {
        &self.state.blocks
    }

    fn hotspots(&self, limit: usize) -> Vec<(BlockPos, u64)> {
        hotspot(&self.state.metrics, limit)
    }
}

fn hotspot(metrics: &EngineMetrics, limit: usize) -> Vec<(BlockPos, u64)> {
    let mut entries: Vec<(BlockPos, u64)> = metrics
        .hotspot
        .iter()
        .map(|(pos, count)| (*pos, *count))
        .collect();
    entries.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
    entries.truncate(limit);
    entries
}
