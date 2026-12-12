use horizon_core::config::{GuiSpawnerSettings, RedstoneMode};
use serde::{Deserialize, Serialize};
use thiserror::Error;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Spawner {
    pub tier: String,
    pub progress: u32,
    pub buffer_items: u32,
    pub buffer_xp: u32,
    pub active: bool,
    pub powered: bool,
}

impl Spawner {
    pub fn new(tier: impl Into<String>) -> Self {
        Self {
            tier: tier.into(),
            progress: 0,
            buffer_items: 0,
            buffer_xp: 0,
            active: true,
            powered: false,
        }
    }

    pub fn tick(
        &mut self,
        ticks: u32,
        powered: bool,
        settings: &GuiSpawnerSettings,
    ) -> Result<SpawnerTick, SpawnerError> {
        if !settings.enabled {
            return Err(SpawnerError::Disabled);
        }
        let tier = settings
            .tiers
            .get(&self.tier)
            .ok_or_else(|| SpawnerError::UnknownTier(self.tier.clone()))?;
        self.powered = powered;
        self.active = match tier.redstone_mode {
            RedstoneMode::Ignore => true,
            RedstoneMode::Powered => powered,
            RedstoneMode::Unpowered => !powered,
        };

        let mut produced_items = 0u32;
        let mut produced_xp = 0u32;
        let mut cycles = 0u32;
        if self.active {
            self.progress = self.progress.saturating_add(ticks);
            let cap = tier.max_buffer.min(settings.buffer_capacity);
            while self.progress >= tier.interval_ticks {
                let items_full = self.buffer_items >= cap || tier.items_per_cycle == 0;
                let xp_full = self.buffer_xp >= cap || tier.xp_per_cycle == 0;
                if items_full && xp_full {
                    self.progress = tier.interval_ticks;
                    break;
                }
                self.progress -= tier.interval_ticks;
                cycles += 1;
                let items = tier.items_per_cycle.min(cap - self.buffer_items.min(cap));
                self.buffer_items += items;
                produced_items += items;
                if self.buffer_xp < cap {
                    let xp = tier.xp_per_cycle.min(cap - self.buffer_xp);
                    self.buffer_xp += xp;
                    produced_xp += xp;
                }
            }
        }

        Ok(SpawnerTick {
            items: produced_items,
            xp: produced_xp,
            cycles,
            buffer_items: self.buffer_items,
            buffer_xp: self.buffer_xp,
            active: self.active,
        })
    }

    pub fn collect_items(&mut self, amount: u32) -> u32 {
        let collected = amount.min(self.buffer_items);
        self.buffer_items -= collected;
        collected
    }

    pub fn collect_xp(&mut self, amount: u32) -> u32 {
        let collected = amount.min(self.buffer_xp);
        self.buffer_xp -= collected;
        collected
    }

    pub fn gui(&self, settings: &GuiSpawnerSettings) -> Result<SpawnerGui, SpawnerError> {
        let tier = settings
            .tiers
            .get(&self.tier)
            .ok_or_else(|| SpawnerError::UnknownTier(self.tier.clone()))?;
        Ok(SpawnerGui {
            tier: self.tier.clone(),
            progress_percent: (self.progress.min(tier.interval_ticks) * 100)
                .checked_div(tier.interval_ticks)
                .unwrap_or(0) as u8,
            buffer_items: self.buffer_items,
            buffer_xp: self.buffer_xp,
            active: self.active,
            redstone_mode: tier.redstone_mode,
            output_item: tier.item.clone(),
        })
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SpawnerTick {
    pub items: u32,
    pub xp: u32,
    pub cycles: u32,
    pub buffer_items: u32,
    pub buffer_xp: u32,
    pub active: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SpawnerGui {
    pub tier: String,
    pub progress_percent: u8,
    pub buffer_items: u32,
    pub buffer_xp: u32,
    pub active: bool,
    pub redstone_mode: RedstoneMode,
    pub output_item: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum SpawnerError {
    #[error("GUI spawners are disabled by config")]
    Disabled,
    #[error("unknown spawner tier `{0}`")]
    UnknownTier(String),
}
