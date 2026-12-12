use crate::world::{is_leaves, is_log, neighbours, GameplayWorld};
use horizon_core::config::LeafDecaySettings;
use horizon_core::{BlockPos, RegionId};
use std::collections::{BTreeMap, VecDeque};

/// Leaves to remove at `at_tick`. The plan is region-local: it only contains
/// positions in `region`, and applying it re-checks each position.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LeafDecayPlan {
    pub region: RegionId,
    pub at_tick: u64,
    pub leaves: Vec<BlockPos>,
}

impl LeafDecayPlan {
    pub fn is_empty(&self) -> bool {
        self.leaves.is_empty()
    }
}

/// Plans decay after a log break. Leaves within `max_distance` of any remaining
/// log persist; unreached natural leaves decay after `decay_delay_ticks`.
/// Player-placed leaves always persist.
pub fn plan_leaf_decay(
    world: &impl GameplayWorld,
    broken_log: BlockPos,
    cfg: &LeafDecaySettings,
) -> LeafDecayPlan {
    let region = world.region_of(broken_log);
    let mut plan = LeafDecayPlan {
        region,
        at_tick: world.current_tick(),
        leaves: Vec::new(),
    };
    if !cfg.enabled {
        return plan;
    }
    plan.at_tick = world.current_tick().saturating_add(cfg.decay_delay_ticks);

    let radius = i32::from(cfg.max_distance);
    // Logs may sit outside the broken log's immediate neighbourhood yet still
    // support a leaf inside it, so seed from a wider scan while only planning
    // candidates in the affected radius.
    let scan = radius * 2;
    let min = broken_log.offset_by(-scan, -scan, -scan);
    let max = broken_log.offset_by(scan, scan, scan);
    let mut logs = Vec::new();
    let mut candidates = Vec::new();
    for (pos, id) in world.blocks_in_box(region, min, max) {
        if pos != broken_log && is_log(id) {
            logs.push(pos);
        }
        if (pos.x - broken_log.x).abs() <= radius
            && (pos.y - broken_log.y).abs() <= radius
            && (pos.z - broken_log.z).abs() <= radius
            && is_leaves(id)
        {
            candidates.push(pos);
        }
    }

    // Distance from the nearest remaining log, propagated through leaves.
    let mut distance: BTreeMap<BlockPos, u8> = BTreeMap::new();
    let mut queue: VecDeque<BlockPos> = VecDeque::new();
    for log in logs {
        distance.insert(log, 0);
        queue.push_back(log);
    }
    while let Some(pos) = queue.pop_front() {
        let current = distance[&pos];
        if current >= cfg.max_distance {
            continue;
        }
        for neighbour in neighbours(pos) {
            if world.region_of(neighbour) != region || distance.contains_key(&neighbour) {
                continue;
            }
            if world.block_at(neighbour).is_some_and(is_leaves) {
                distance.insert(neighbour, current + 1);
                queue.push_back(neighbour);
            }
        }
    }

    candidates.sort_unstable();
    for leaf in candidates {
        if !world.is_player_placed(leaf) && !distance.contains_key(&leaf) {
            plan.leaves.push(leaf);
        }
    }
    plan
}

/// Applies a planned decay once its tick has arrived. Returns how many leaves
/// were removed. Positions that changed since planning are skipped.
pub fn apply_leaf_decay(world: &mut impl GameplayWorld, plan: &LeafDecayPlan) -> usize {
    if world.current_tick() < plan.at_tick {
        return 0;
    }
    let mut removed = 0;
    for leaf in &plan.leaves {
        if world.region_of(*leaf) != plan.region {
            continue;
        }
        if world.block_at(*leaf).is_some_and(is_leaves) && !world.is_player_placed(*leaf) {
            world.set_block(*leaf, None);
            removed += 1;
        }
    }
    removed
}
