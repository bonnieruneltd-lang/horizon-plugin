use crate::network::{NetworkError, NetworkItem, RoutingMode, StorageNetwork};
use horizon_core::config::AutoMineSettings;
use horizon_core::{region_of_block, BlockPos, RegionId};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
use thiserror::Error;

/// World access required by auto-mines.
pub trait MineWorld {
    fn block_at(&self, pos: BlockPos) -> Option<&str>;
    fn set_block(&mut self, pos: BlockPos, block: Option<&str>);
    fn drops_for(&self, block: &str) -> Vec<NetworkItem>;
    fn region_of(&self, pos: BlockPos) -> RegionId;
    fn is_region_loaded(&self, region: RegionId) -> bool;
}

#[derive(Debug, Clone)]
pub struct TestMineWorld {
    regions_x: u32,
    blocks: BTreeMap<BlockPos, String>,
    drops: BTreeMap<String, Vec<NetworkItem>>,
    loaded: BTreeSet<RegionId>,
}

impl Default for TestMineWorld {
    fn default() -> Self {
        Self::new(8)
    }
}

impl TestMineWorld {
    pub fn new(regions_x: u32) -> Self {
        Self {
            regions_x,
            blocks: BTreeMap::new(),
            drops: BTreeMap::new(),
            loaded: BTreeSet::new(),
        }
    }

    pub fn load_region(&mut self, region: RegionId) {
        self.loaded.insert(region);
    }

    pub fn set_block(&mut self, pos: BlockPos, id: impl Into<String>) {
        self.blocks.insert(pos, id.into());
    }

    pub fn set_drops(&mut self, id: impl Into<String>, drops: Vec<NetworkItem>) {
        self.drops.insert(id.into(), drops);
    }

    pub fn block_count(&self) -> usize {
        self.blocks.len()
    }

    pub fn block_at_pos(&self, pos: BlockPos) -> Option<&str> {
        self.blocks.get(&pos).map(String::as_str)
    }
}

impl MineWorld for TestMineWorld {
    fn block_at(&self, pos: BlockPos) -> Option<&str> {
        self.blocks.get(&pos).map(String::as_str)
    }

    fn set_block(&mut self, pos: BlockPos, block: Option<&str>) {
        match block {
            Some(id) => {
                self.blocks.insert(pos, id.to_string());
            }
            None => {
                self.blocks.remove(&pos);
            }
        }
    }

    fn drops_for(&self, block: &str) -> Vec<NetworkItem> {
        self.drops.get(block).cloned().unwrap_or_default()
    }

    fn region_of(&self, pos: BlockPos) -> RegionId {
        region_of_block(pos.x, pos.z, self.regions_x)
    }

    fn is_region_loaded(&self, region: RegionId) -> bool {
        self.loaded.contains(&region)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AutoMineDefinition {
    pub id: String,
    pub min: BlockPos,
    pub max: BlockPos,
    pub region: RegionId,
    pub interval_ticks: u32,
    pub blocks_per_cycle: u32,
}

impl AutoMineDefinition {
    pub fn validate(&self) -> Result<(), AutoMineError> {
        if self.id.is_empty()
            || self.interval_ticks == 0
            || self.blocks_per_cycle == 0
            || self.min.x > self.max.x
            || self.min.y > self.max.y
            || self.min.z > self.max.z
        {
            return Err(AutoMineError::InvalidDefinition);
        }
        Ok(())
    }

    fn volume(&self) -> u64 {
        let dx = (self.max.x - self.min.x + 1) as u32;
        let dy = (self.max.y - self.min.y + 1) as u32;
        let dz = (self.max.z - self.min.z + 1) as u32;
        u64::from(dx)
            .saturating_mul(u64::from(dy))
            .saturating_mul(u64::from(dz))
    }

    fn pos_at(&self, index: u64) -> BlockPos {
        let dx = u64::from((self.max.x - self.min.x + 1) as u32);
        let dy = u64::from((self.max.y - self.min.y + 1) as u32);
        let x = index % dx;
        let y = (index / dx) % dy;
        let z = index / (dx * dy);
        BlockPos::new(
            self.min.x + x as i32,
            self.min.y + y as i32,
            self.min.z + z as i32,
        )
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AutoMine {
    pub definition: AutoMineDefinition,
    pub progress: u32,
    pub scan_index: u64,
    pub pending: Vec<NetworkItem>,
    pub mined_total: u64,
}

impl AutoMine {
    pub fn new(definition: AutoMineDefinition) -> Result<Self, AutoMineError> {
        definition.validate()?;
        Ok(Self {
            definition,
            progress: 0,
            scan_index: 0,
            pending: Vec::new(),
            mined_total: 0,
        })
    }

    pub fn tick(
        &mut self,
        ticks: u32,
        world: &mut impl MineWorld,
        network: &mut StorageNetwork,
        grants: &BTreeSet<String>,
        settings: &AutoMineSettings,
    ) -> Result<MineTick, AutoMineError> {
        if !settings.enabled {
            return Err(AutoMineError::Disabled);
        }
        if !has_permission(grants, &settings.permission) {
            return Err(AutoMineError::NoPermission);
        }
        self.progress = self.progress.saturating_add(ticks);
        if self.progress < self.definition.interval_ticks {
            return Ok(MineTick {
                pending: self.pending_count(),
                ..MineTick::default()
            });
        }
        self.progress -= self.definition.interval_ticks;

        // Flush backlog before mining more: a full network never loses items
        // and never duplicates them.
        let mut routed = self.flush_pending(network)?;
        if !self.pending.is_empty() {
            return Ok(MineTick {
                mined: 0,
                routed,
                pending: self.pending_count(),
                cycles: 1,
            });
        }

        let volume = self.definition.volume();
        let mut mined = 0u32;
        let mut scanned = 0u64;
        while mined < self.definition.blocks_per_cycle && scanned < volume {
            let index = self.scan_index % volume;
            self.scan_index = (self.scan_index + 1) % volume;
            scanned += 1;
            let pos = self.definition.pos_at(index);
            if world.region_of(pos) != self.definition.region
                || !world.is_region_loaded(self.definition.region)
            {
                continue;
            }
            let Some(block) = world.block_at(pos).map(str::to_string) else {
                continue;
            };
            world.set_block(pos, None);
            mined += 1;
            self.mined_total += 1;
            for drop in world.drops_for(&block) {
                let outcome = network.insert(drop.clone(), RoutingMode::Auto)?;
                routed += outcome.inserted;
                if outcome.remaining > 0 {
                    self.pending.push(NetworkItem {
                        id: drop.id,
                        count: outcome.remaining,
                        nbt: drop.nbt,
                    });
                }
            }
        }

        Ok(MineTick {
            mined,
            routed,
            pending: self.pending_count(),
            cycles: 1,
        })
    }

    fn flush_pending(&mut self, network: &mut StorageNetwork) -> Result<u32, NetworkError> {
        let mut still = Vec::new();
        let mut routed = 0u32;
        for item in self.pending.drain(..) {
            let outcome = network.insert(item.clone(), RoutingMode::Auto)?;
            routed += outcome.inserted;
            if outcome.remaining > 0 {
                still.push(NetworkItem {
                    id: item.id,
                    count: outcome.remaining,
                    nbt: item.nbt,
                });
            }
        }
        self.pending = still;
        Ok(routed)
    }

    fn pending_count(&self) -> u32 {
        self.pending.iter().map(|item| item.count).sum()
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct MineTick {
    pub mined: u32,
    pub routed: u32,
    pub pending: u32,
    pub cycles: u32,
}

#[derive(Debug, Error)]
pub enum AutoMineError {
    #[error("auto-mines are disabled by config")]
    Disabled,
    #[error("player lacks the auto-mine permission")]
    NoPermission,
    #[error("invalid auto-mine definition")]
    InvalidDefinition,
    #[error(transparent)]
    Network(#[from] NetworkError),
}

fn has_permission(grants: &BTreeSet<String>, node: &str) -> bool {
    if node.is_empty() {
        return true;
    }
    grants.iter().any(|granted| {
        granted == "*"
            || granted == node
            || granted
                .strip_suffix(".*")
                .is_some_and(|prefix| node.starts_with(&format!("{prefix}.")))
    })
}
