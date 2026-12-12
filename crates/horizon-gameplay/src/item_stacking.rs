use horizon_core::config::ItemStackingSettings;
use horizon_core::{BlockPos, RegionId};
use horizon_nbt::NbtTag;
use std::collections::BTreeMap;

#[derive(Debug, Clone, PartialEq)]
pub struct DroppedStack {
    pub item_id: String,
    pub tag: Option<NbtTag>,
    pub count: u32,
}

impl DroppedStack {
    pub fn new(item_id: impl Into<String>, count: u32) -> Self {
        Self {
            item_id: item_id.into(),
            tag: None,
            count,
        }
    }

    pub fn with_tag(mut self, tag: NbtTag) -> Self {
        self.tag = Some(tag);
        self
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct DroppedItem {
    pub id: u64,
    pub stack: DroppedStack,
    pub pos: BlockPos,
    pub region: RegionId,
    pub owner: Option<String>,
    pub spawned_tick: u64,
    pub despawn_tick: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct SpawnResult {
    pub merged: Vec<u64>,
    pub new_ids: Vec<u64>,
    pub remaining: u32,
}

/// Per-region dropped-item store. Merging only considers items in the same
/// region, so two regions can never share a stack. Merge order is deterministic:
/// nearest first, then lowest entity id.
#[derive(Debug, Default)]
pub struct ItemStacker {
    drops: BTreeMap<u64, DroppedItem>,
    next_id: u64,
}

impl ItemStacker {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn len(&self) -> usize {
        self.drops.len()
    }

    pub fn is_empty(&self) -> bool {
        self.drops.is_empty()
    }

    pub fn get(&self, id: u64) -> Option<&DroppedItem> {
        self.drops.get(&id)
    }

    pub fn drops(&self) -> impl Iterator<Item = &DroppedItem> {
        self.drops.values()
    }

    pub fn spawn(
        &mut self,
        stack: DroppedStack,
        pos: BlockPos,
        region: RegionId,
        owner: Option<&str>,
        tick: u64,
        cfg: &ItemStackingSettings,
    ) -> SpawnResult {
        let mut remaining = stack.count;
        let mut result = SpawnResult::default();
        if remaining == 0 {
            return result;
        }

        if cfg.enabled {
            let radius_squared = cfg.merge_radius * cfg.merge_radius;
            let mut candidates: Vec<(f64, u64)> = self
                .drops
                .values()
                .filter(|drop| {
                    drop.region == region
                        && drop.stack.item_id == stack.item_id
                        && drop.stack.tag == stack.tag
                        && (!cfg.merge_same_owner_only || drop.owner.as_deref() == owner)
                        && distance_squared(drop.pos, pos) <= radius_squared
                        && drop.stack.count < cfg.max_stack
                })
                .map(|drop| (distance_squared(drop.pos, pos), drop.id))
                .collect();
            candidates.sort_by(|a, b| {
                a.0.partial_cmp(&b.0)
                    .unwrap_or(std::cmp::Ordering::Equal)
                    .then_with(|| a.1.cmp(&b.1))
            });
            for (_, id) in candidates {
                if remaining == 0 {
                    break;
                }
                let drop = self.drops.get_mut(&id).expect("candidate exists");
                let space = cfg.max_stack.saturating_sub(drop.stack.count);
                let moved = space.min(remaining);
                if moved == 0 {
                    continue;
                }
                drop.stack.count += moved;
                remaining -= moved;
                result.merged.push(id);
            }
        }

        while remaining > 0 {
            let count = remaining.min(cfg.max_stack);
            remaining -= count;
            let id = self.next_id;
            self.next_id += 1;
            let drop = DroppedItem {
                id,
                stack: DroppedStack {
                    item_id: stack.item_id.clone(),
                    tag: stack.tag.clone(),
                    count,
                },
                pos,
                region,
                owner: owner.map(str::to_string),
                spawned_tick: tick,
                despawn_tick: tick.saturating_add(cfg.despawn_ticks),
            };
            self.drops.insert(id, drop);
            result.new_ids.push(id);
        }
        result.remaining = remaining;
        result
    }

    /// Removes and returns items whose despawn age has been reached.
    pub fn tick(&mut self, now: u64) -> Vec<DroppedItem> {
        let expired: Vec<u64> = self
            .drops
            .values()
            .filter(|drop| drop.despawn_tick <= now)
            .map(|drop| drop.id)
            .collect();
        let mut removed = Vec::with_capacity(expired.len());
        for id in expired {
            if let Some(drop) = self.drops.remove(&id) {
                removed.push(drop);
            }
        }
        removed
    }

    pub fn remove(&mut self, id: u64) -> Option<DroppedItem> {
        self.drops.remove(&id)
    }
}

pub struct Pickup {
    pub stack: DroppedStack,
    pub ids: Vec<u64>,
}

impl ItemStacker {
    /// Hopper-style pickup: merges matching drops within `radius` into one
    /// stack, removing only whole drops that fit under `limit` so nothing is
    /// lost. Nearest-first, then entity id.
    pub fn pickup(
        &mut self,
        pos: BlockPos,
        radius: f64,
        region: RegionId,
        item_id: &str,
        tag: Option<&NbtTag>,
        limit: u32,
    ) -> Option<Pickup> {
        let radius_squared = radius * radius;
        let mut candidates: Vec<(f64, u64)> = self
            .drops
            .values()
            .filter(|drop| {
                drop.region == region
                    && drop.stack.item_id == item_id
                    && drop.stack.tag.as_ref() == tag
                    && distance_squared(drop.pos, pos) <= radius_squared
            })
            .map(|drop| (distance_squared(drop.pos, pos), drop.id))
            .collect();
        candidates.sort_by(|a, b| {
            a.0.partial_cmp(&b.0)
                .unwrap_or(std::cmp::Ordering::Equal)
                .then_with(|| a.1.cmp(&b.1))
        });

        let mut ids = Vec::new();
        let mut count = 0u32;
        for (_, id) in candidates {
            let drop = self.drops.get(&id).expect("candidate exists");
            if count + drop.stack.count > limit {
                continue;
            }
            count += drop.stack.count;
            ids.push(id);
            if count == limit {
                break;
            }
        }
        if ids.is_empty() {
            return None;
        }
        for id in &ids {
            self.drops.remove(id);
        }
        Some(Pickup {
            stack: DroppedStack {
                item_id: item_id.to_string(),
                tag: tag.cloned(),
                count,
            },
            ids,
        })
    }
}

fn distance_squared(a: BlockPos, b: BlockPos) -> f64 {
    let dx = f64::from(a.x - b.x);
    let dy = f64::from(a.y - b.y);
    let dz = f64::from(a.z - b.z);
    dx * dx + dy * dy + dz * dz
}
